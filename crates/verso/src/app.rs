//! The app: owns the canvas and the screen stack, turns gestures and timers
//! into redraws, and works out which parts of the display to refresh.
//!
//! App-wide overlays draw in fixed z-order over the active screen: `TopDrawer`,
//! queued startup `Notice`s (rollback, what's new, untested model), `UsbPrompt`,
//! `ExitPrompt` (only with Confirm before exiting on) and `Toast`. `fast_debt` queues areas last refreshed with
//! `RefreshMode::Fast` (1-bit DU) for an automatic `Ui` pass once the finger
//! lifts. Live orientation changes save screens via `prepare_orientation`, drop
//! the old stack so workers stop cleanly, and rebuild from `RelayoutState`.

use std::time::{Duration, Instant};

use crate::geom::Rect;
use crate::gfx::{Canvas, HAlign, IconRenderer, TextRenderer};
use crate::platform::{
    Battery, DarkRefresh, DeviceInfo, Frontlight, KeyAction, LightRange, Orientation, RefreshMode, SleepRefusal,
    TextInput, Update,
};
use crate::screens::prompts::{ExitChoice, ExitPrompt};
use crate::screens::top_drawer::{DrawerWorker, TopDrawer};
use crate::screens::untested::UntestedSheet;
use crate::screens::update::{RollbackSheet, WhatsNewSheet};
use crate::screens::{Action, EventCx, RelayoutState, Screen, SleepArt};
use crate::store::SleepBackground;
use crate::ui::damage::{self, FrameDiff};
use crate::ui::gesture::Gesture;
use crate::ui::theme::{INK2, PAPER, Theme};
use crate::ui::widget::DrawCx;
use crate::ui::widgets::Toast;

mod drawer;
pub use drawer::Services;

const DARK_SWITCH_WAIT: Duration = Duration::from_millis(500);

/// A sheet shown once over whatever screen is open, until OK.
pub enum Notice {
    /// Why the launcher went back to this version.
    Rollback(Box<RollbackSheet>),
    /// What changed since the version before an update.
    WhatsNew(Box<WhatsNewSheet>),
    /// This Kindle model hasn't been tested yet.
    Untested(Box<UntestedSheet>),
}

impl Notice {
    fn draw(&mut self, cx: &mut DrawCx) {
        match self {
            Self::Rollback(sheet) => sheet.draw(cx),
            Self::WhatsNew(sheet) => sheet.draw(cx),
            Self::Untested(sheet) => sheet.draw(cx),
        }
    }

    /// True when dismissed.
    fn on_gesture(&mut self, g: &Gesture) -> bool {
        match self {
            Self::Rollback(sheet) => sheet.on_gesture(g),
            Self::WhatsNew(sheet) => sheet.on_gesture(g),
            Self::Untested(sheet) => sheet.on_gesture(g),
        }
    }
}

pub struct App {
    canvas: Canvas,
    text: TextRenderer,
    icons: IconRenderer,
    theme: Theme,
    diff: FrameDiff,
    stack: Vec<Box<dyn Screen>>,
    toast: Option<Toast>,
    /// Where the toast was drawn last.
    toast_rect: Rect,
    /// The current touch started on the toast.
    toast_touch: bool,
    /// Refreshes asked for regardless of what changed.
    forced: Vec<Update>,
    /// Areas last refreshed with `Fast` (black and white only). They get a
    /// clean `Ui` refresh once the finger lifts, even if nothing changed.
    fast_debt: Vec<Rect>,
    /// The canvas a screen keeps (`keeps_canvas`) was drawn over by an
    /// overlay or the sleep screen, so it no longer shows the kept frame.
    kept_dirty: bool,
    touch_down: bool,
    needs_redraw: bool,
    asleep: bool,
    exit: bool,
    exit_prompt: Option<ExitPrompt>,
    /// The exit code a screen asked for (`Action::ExitWith`).
    exit_code: Option<i32>,
    /// Startup notices, one at a time, over any screen.
    notices: std::collections::VecDeque<Notice>,
    stop_ssh_on_exit: bool,
    pub frontlight: Option<Frontlight>,
    light_request: Option<Frontlight>,
    /// The light sliders' top step on this model.
    light_range: LightRange,
    pub battery: Option<Battery>,
    usb_prompt: Option<Box<dyn Screen>>,
    usb_connected: bool,
    wake_cleanup: Option<Instant>,
    dark_pending: Option<(bool, Instant)>,
    dark_refresh_request: Option<DarkRefresh>,
    /// Auto-rotate is on (and the device has the sensor).
    auto_rotate: bool,
    /// Auto-rotate switched, for the platform.
    auto_rotate_request: Option<bool>,
    orientation: Orientation,
    /// A screen asked to turn the display; see `prepare_orientation`.
    orientation_request: Option<Orientation>,
    /// A saved interface font to apply; see `prepare_rebuild`.
    ui_font_request: Option<Option<crate::store::UiFont>>,
    /// Auto-rotate's latest turn, waiting while a finger is down or a book
    /// is being laid out.
    turn: Option<Orientation>,
    /// The save before the pending turn failed (and was shown): no retry
    /// until the next touch ends or a new turn is asked for.
    relayout_blocked: bool,
    services: Option<Services>,
    /// The quick-settings drawer while it's open, over the top screen and
    /// under the prompts and toasts.
    drawer: Option<TopDrawer>,
    /// Switches Wi-Fi and SSH for the drawer; made when it first opens and
    /// kept, so a switch finishes (and its result is kept) after it closes.
    net: Option<DrawerWorker>,
    /// `NetState::finished` when the claimed SSH name was last checked.
    net_seen: u64,
    /// The drawer's Sleep tile, for the platform (`take_sleep_request`).
    sleep_request: bool,
    /// A problem report the drawer's Report tile is building.
    report: Option<crate::report::Building>,
}

impl App {
    pub fn new(info: &DeviceInfo, theme: Theme, screen: Box<dyn Screen>) -> Self {
        let canvas = Canvas::with_mode(info.width, info.height, info.color);
        Self {
            diff: FrameDiff::new(&canvas),
            canvas,
            text: TextRenderer::new(),
            icons: IconRenderer::default(),
            theme,
            stack: vec![screen],
            toast: None,
            toast_rect: Rect::default(),
            toast_touch: false,
            forced: Vec::new(),
            fast_debt: Vec::new(),
            kept_dirty: false,
            touch_down: false,
            needs_redraw: true,
            asleep: false,
            exit: false,
            exit_prompt: None,
            exit_code: None,
            notices: Default::default(),
            stop_ssh_on_exit: false,
            frontlight: None,
            light_request: None,
            light_range: LightRange::default(),
            battery: None,
            usb_prompt: None,
            usb_connected: false,
            wake_cleanup: None,
            dark_pending: None,
            dark_refresh_request: None,
            auto_rotate: false,
            auto_rotate_request: None,
            orientation: Orientation::Portrait,
            orientation_request: None,
            ui_font_request: None,
            turn: None,
            relayout_blocked: false,
            services: None,
            drawer: None,
            net: None,
            net_seen: 0,
            sleep_request: false,
            report: None,
        }
    }

    /// Gives the app what the Top Drawer needs. Without it the drawer stays closed.
    pub fn set_services(&mut self, services: Services) {
        self.services = Some(services);
    }

    /// The orientation the canvas is drawn in (set at startup or by `relayout`).
    pub fn set_orientation(&mut self, orientation: Orientation) {
        self.orientation = orientation;
    }

    /// Draws the interface in `font` instead of Inter (`None`); false when
    /// its file can't be read and Inter stays, which the store notes for
    /// Settings → Display. Call before screens measure text: at startup
    /// (after `set_services`), before the first frame, or in `prepare_rebuild`.
    pub fn set_ui_font(&mut self, font: Option<&crate::store::UiFont>) -> bool {
        let loaded = self.text.set_ui_font(font.map(|f| (f.name.as_str(), f.file.as_path())));
        if let Some(services) = &self.services {
            services.store.set_ui_font_failed(!loaded);
        }
        loaded
    }

    /// Sets whether the canvas copies out inverted for dark mode.
    pub fn set_dark(&mut self, dark: bool) {
        self.dark_pending = None;
        self.canvas.set_dark(dark);
    }

    fn dark_mode(&self) -> bool {
        self.dark_pending.map_or(self.canvas.is_dark(), |(dark, _)| dark)
    }

    fn commit_dark_switch(&mut self, dark: bool) {
        self.dark_pending = None;
        self.canvas.set_dark(dark);
        self.refresh_all(RefreshMode::Full);
    }

    /// Tells every screen about a saved dark mode switch, and shows it once
    /// the top one has re-rendered.
    fn switch_dark(&mut self, dark: bool) {
        let mut cx = EventCx {
            theme: &self.theme,
            screen: self.canvas.bounds(),
            now: Instant::now(),
            battery: self.battery,
            toast: &mut self.toast,
            forced: &mut self.forced,
            needs_redraw: &mut self.needs_redraw,
            dark,
        };
        for screen in &mut self.stack {
            screen.set_dark(dark, &mut cx);
        }
        if self.stack.last().is_some_and(|s| s.waiting_for_dark()) {
            self.dark_pending = Some((dark, Instant::now() + DARK_SWITCH_WAIT));
        } else {
            self.commit_dark_switch(dark);
        }
    }

    fn finish_dark_wait_if_ready(&mut self) {
        if let Some((dark, _)) = self.dark_pending
            && !self.stack.last().is_some_and(|s| s.waiting_for_dark())
        {
            self.commit_dark_switch(dark);
        }
    }

    /// Auto-rotate is on at startup (the platform was told already).
    pub fn set_auto_rotate(&mut self, on: bool) {
        self.auto_rotate = on;
    }

    /// Auto-rotate says the device is held another way. The turn waits
    /// while a finger is down, while a screen says no (see
    /// [`Screen::can_auto_turn`]) and while the exit prompt or a notice is
    /// up; the latest one wins, and turning back cancels it.
    pub fn on_turned(&mut self, orientation: Orientation) {
        if self.auto_rotate {
            self.relayout_blocked = false;
            self.turn = (orientation != self.orientation).then_some(orientation);
        }
    }

    /// Saves the screens before handing the pending orientation to the
    /// platform, with what they showed so `relayout` can rebuild the same.
    /// A failed save leaves the request pending, and it's tried again only
    /// after the next touch or a new turn, not on every loop iteration.
    pub fn prepare_orientation(&mut self) -> Option<(Orientation, RelayoutState)> {
        if self.relayout_blocked {
            return None;
        }
        let orientation = match (self.orientation_request, self.turn) {
            (Some(o), _) => o,
            (None, Some(o)) if self.can_auto_turn() => o,
            _ => return None,
        };
        let state = self.relayout_state();
        if !self.prepare_relayout() {
            self.relayout_blocked = true;
            return None;
        }
        (self.orientation_request, self.turn) = (None, None);
        Some((orientation, state))
    }

    /// Saves the screens and applies a saved interface font (a screen
    /// returned `Action::UiFont`), with what they showed so `rebuild` can
    /// build the same in the new font. A failed save leaves it pending like
    /// `prepare_orientation`.
    pub fn prepare_rebuild(&mut self) -> Option<RelayoutState> {
        if self.relayout_blocked || self.ui_font_request.is_none() {
            return None;
        }
        let state = self.relayout_state();
        if !self.prepare_relayout() {
            self.relayout_blocked = true;
            return None;
        }
        let font = self.ui_font_request.take()?;
        self.set_ui_font(font.as_ref());
        Some(state)
    }

    /// A held auto-rotate turn may happen now. The exit prompt and notices
    /// aren't rebuilt, so they'd keep the old layout; the USB prompt is.
    fn can_auto_turn(&self) -> bool {
        !self.touch_down
            && self.exit_prompt.is_none()
            && self.notices.is_empty()
            && self.stack.iter().all(|s| s.can_auto_turn())
    }

    /// Saves auto-rotate's switch. Off saves the current orientation as the
    /// manual one, so the screen stays where it is.
    fn switch_auto_rotate(&mut self, on: bool) -> bool {
        let Some(services) = &self.services else { return false };
        let orientation = self.orientation;
        let saved = services.store.update_settings(|s| {
            s.auto_rotate = on;
            if !on {
                s.orientation = orientation;
            }
        });
        if let Err(e) = saved {
            log::error!("saving auto-rotate: {e:#}");
            self.toast = Some(Toast::new("Couldn't save auto-rotate", None, Instant::now()));
            self.needs_redraw = true;
            return false;
        }
        self.auto_rotate_changed(on);
        true
    }

    /// Auto-rotate went on or off (saved already).
    fn auto_rotate_changed(&mut self, on: bool) {
        if self.auto_rotate != on {
            self.auto_rotate = on;
            self.auto_rotate_request = Some(on);
        }
        self.turn = None;
    }

    /// An arrow chose this orientation (saved already, with auto-rotate
    /// off): auto-rotate stops, and the screen turns unless it's there.
    fn lock_orientation(&mut self, orientation: Orientation) {
        self.auto_rotate_changed(false);
        if orientation != self.orientation {
            self.relayout_blocked = false;
            self.orientation_request = Some(orientation);
        }
    }

    /// What the screens show, bottom to top.
    pub fn relayout_state(&self) -> RelayoutState {
        let mut state = RelayoutState::default();
        for s in &self.stack {
            s.relayout_state(&mut state);
        }
        state
    }

    /// Saves every screen like a normal exit, before a relayout. On failure
    /// the error is shown and the screens stay as they are.
    fn prepare_relayout(&mut self) -> bool {
        if let Some((dark, _)) = self.dark_pending.take() {
            self.commit_dark_switch(dark);
        }
        self.on_gesture(Gesture::Cancel(crate::geom::Point::default()));
        self.close_drawer();
        for s in &mut self.stack {
            if let Err(e) = s.on_quit() {
                log::error!("before turning the screen: {e:#}");
                self.toast = Some(Toast::new(e.to_string(), None, Instant::now()));
                self.needs_redraw = true;
                return false;
            }
        }
        true
    }

    /// Replaces the screens with ones built for a new screen size (after
    /// `prepare_orientation`, whose `RelayoutState` says what to rebuild).
    /// The old screens are dropped first, so their workers stop before the
    /// new ones start.
    pub fn relayout(
        &mut self,
        info: &DeviceInfo,
        orientation: Orientation,
        build: impl FnOnce(&Theme, Rect) -> Vec<Box<dyn Screen>>,
    ) {
        self.stack.clear();
        self.drawer = None;
        self.orientation = orientation;
        let dark = self.dark_mode();
        self.dark_pending = None;
        self.canvas = Canvas::with_mode(info.width, info.height, info.color);
        self.canvas.set_dark(dark);
        self.diff = FrameDiff::new(&self.canvas);
        let stack = build(&self.theme, self.canvas.bounds());
        self.replace_stack(stack);
    }

    /// Replaces the screens with ones built at the same size in the new
    /// interface font (after `prepare_rebuild`). The open book's reader is
    /// taken from the old screens and handed to `build`, so the book isn't
    /// laid out again; the rest are dropped first, as in `relayout`.
    pub fn rebuild(
        &mut self,
        build: impl FnOnce(&Theme, Rect, Option<crate::screens::books::KeptReader>) -> Vec<Box<dyn Screen>>,
    ) {
        let kept = self.stack.iter_mut().find_map(|s| s.take_reader());
        self.stack.clear();
        self.drawer = None;
        let stack = build(&self.theme, self.canvas.bounds(), kept);
        self.replace_stack(stack);
    }

    /// The tail of `relayout` and `rebuild`: the new screens, a fresh USB
    /// prompt and a full refresh.
    fn replace_stack(&mut self, stack: Vec<Box<dyn Screen>>) {
        self.stack = stack;
        assert!(!self.stack.is_empty(), "relayout needs at least one screen");
        if self.usb_prompt.is_some() {
            self.usb_prompt =
                Some(Box::new(crate::screens::prompts::UsbPrompt::new(&self.theme, self.canvas.bounds())));
        }
        self.toast_touch = false;
        self.touch_down = false;
        self.refresh_all(RefreshMode::Full);
    }

    /// What the last frame showed on top, for the log.
    pub fn screen_name(&self) -> &'static str {
        if self.exit_prompt.is_some() {
            "ExitPrompt"
        } else if let Some(prompt) = &self.usb_prompt {
            prompt.name()
        } else if let Some(notice) = self.notices.front() {
            match notice {
                Notice::Rollback(_) => "RollbackNotice",
                Notice::WhatsNew(_) => "WhatsNewNotice",
                Notice::Untested(_) => "UntestedNotice",
            }
        } else if self.drawer.is_some() {
            "TopDrawer"
        } else {
            self.stack.last().map_or("", |s| s.name())
        }
    }

    pub fn canvas(&self) -> &Canvas {
        &self.canvas
    }

    pub fn wants_exit(&self) -> bool {
        self.exit
    }

    /// The process exit code: 0, or what a screen asked the launcher for.
    pub fn exit_code(&self) -> i32 {
        self.exit_code.unwrap_or(0)
    }

    /// Opens a screen over the current one (first-time setup at startup).
    pub fn push_screen(&mut self, screen: Box<dyn Screen>) {
        self.apply(Action::Push(screen));
    }

    /// Shows why the launcher went back to this version, over whatever
    /// screen is open, until OK.
    pub fn show_rollback(&mut self, sheet: RollbackSheet) {
        self.show_notice(Notice::Rollback(Box::new(sheet)));
    }

    /// Queues a sheet shown once over whatever screen is open, after the
    /// ones already queued.
    pub fn show_notice(&mut self, notice: Notice) {
        self.notices.push_back(notice);
        self.needs_redraw = true;
    }

    /// The model's light range, for the Top Drawer's sliders.
    pub fn set_light_range(&mut self, range: LightRange) {
        self.light_range = range;
    }

    /// User-requested exits ask first only with Confirm before exiting on:
    /// what to do with a running SSH server, or else just to confirm. System
    /// shutdown/recovery and headless capture completion bypass this prompt.
    pub fn request_exit(&mut self) {
        self.ask_exit(false);
    }

    /// `asked`: the reader already chose to exit (the USB prompt), so only a
    /// running SSH server is asked about.
    fn ask_exit(&mut self, asked: bool) {
        if self.exit_prompt.is_some() {
            return;
        }
        let services = self.services.as_ref();
        let confirm = services.is_some_and(|s| s.store.settings().confirm_exit);
        let ssh = confirm && services.is_some_and(|s| s.net.ssh_status().running);
        if confirm && (ssh || !asked) {
            self.show_exit_prompt(ssh);
        } else {
            self.exit = true;
        }
    }

    fn show_exit_prompt(&mut self, ssh: bool) {
        self.on_gesture(Gesture::Cancel(crate::geom::Point::default()));
        self.toast = None;
        self.toast_touch = false;
        self.exit_prompt = Some(ExitPrompt::new(&self.theme, self.canvas.bounds(), ssh));
        self.needs_redraw = true;
    }

    /// Refreshes the whole display in the next frame (first frame, wake).
    pub fn refresh_all(&mut self, mode: RefreshMode) {
        if mode == RefreshMode::Full {
            // A full refresh also satisfies queued layout refreshes and press cleanup.
            self.forced.clear();
            self.fast_debt.clear();
        }
        self.forced.push(Update { rect: self.canvas.bounds(), mode });
        self.needs_redraw = true;
    }

    /// Draws a new frame if anything changed, and returns the display updates.
    pub fn frame(&mut self) -> Vec<Update> {
        if self.asleep || self.dark_pending.is_some() || !self.needs_redraw {
            return Vec::new();
        }
        self.needs_redraw = false;

        let mut forced = std::mem::take(&mut self.forced);
        if !self.touch_down {
            forced.extend(self.fast_debt.drain(..).map(|rect| Update { rect, mode: RefreshMode::Ui }));
        }
        let bounds = self.canvas.bounds();
        let keeps = self.stack.last().is_some_and(|s| s.keeps_canvas());
        let overlays = self.drawer.is_some()
            || !self.notices.is_empty()
            || self.usb_prompt.is_some()
            || self.exit_prompt.is_some()
            || self.toast.is_some();
        // Nothing draws over a kept canvas, so diffing it would find nothing:
        // only forced refreshes (a pressed cover's cleanup) go out.
        if keeps && !overlays && !self.kept_dirty {
            let updates = damage::plan(&damage::Tiles::clean(bounds), bounds, &[], RefreshMode::Ui, &forced);
            self.remember_fast_debt(&updates);
            log::trace!("frame: canvas kept, {} update(s)", updates.len());
            return updates;
        }
        // Check before drawing whether forced refreshes already guarantee a
        // full-screen bypass. DrawCx::hint only emits Fast or Ui, so any
        // full-screen forced refresh >= Ui with no stronger local forced rect
        // skips diffing and does not need diff.prev materialized beforehand.
        let bypass_mode = forced
            .iter()
            .filter(|u| u.rect == bounds)
            .map(|u| u.mode)
            .max()
            .filter(|&mode| mode >= RefreshMode::Ui && forced.iter().all(|u| u.mode <= mode));
        let sync_time = if bypass_mode.is_none() {
            let sync_started = Instant::now();
            self.diff.sync_baseline(&self.canvas);
            sync_started.elapsed()
        } else {
            Duration::ZERO
        };

        let draw_started = Instant::now();
        // A kept canvas an overlay or the sleep screen drew over can't show
        // the kept frame again: it goes blank until the screen draws.
        if !self.stack.last().is_some_and(|s| s.fills_canvas()) || keeps && !overlays {
            self.canvas.fill(PAPER);
        }
        self.kept_dirty = keeps && overlays;
        let mut hints = Vec::new();
        {
            let mut cx = DrawCx::new(&mut self.canvas, &mut self.text, &mut self.icons, &self.theme, &mut hints);
            cx.battery = self.battery;
            if let Some(screen) = self.stack.last_mut() {
                screen.draw(&mut cx);
            }
            if let Some(drawer) = &mut self.drawer {
                drawer.draw(&mut cx);
            }
            if let Some(notice) = self.notices.front_mut() {
                notice.draw(&mut cx);
            }
            if let Some(prompt) = &mut self.usb_prompt {
                prompt.draw(&mut cx);
            }
            if let Some(prompt) = &self.exit_prompt {
                prompt.draw(&mut cx);
            }
            if let Some(toast) = &self.toast {
                self.toast_rect = toast.draw(&mut cx);
            }
        }
        let drawn = draw_started.elapsed();

        let diff_started = Instant::now();
        // A known full-screen refresh already covers all changed pixels. Keep
        // its strongest mode (including wake/periodic flashes) and defer the
        // baseline copy until a partial frame actually needs to diff.
        let updates = if let Some(mode) = bypass_mode {
            let strongest = hints.iter().map(|u| u.mode).max().unwrap_or(mode).max(mode);
            self.diff.mark_canvas_as_baseline();
            vec![Update { rect: bounds, mode: strongest }]
        } else {
            // Pixels covered by a forced flash (Clean or Full) will be sent to the panel
            // with the strongest mode anyway: tile diffing neither reads them
            // (most of a grid-only library frame's diff time) nor emits a
            // redundant Ui update along unaligned edges of the forced rect.
            let flashed: Vec<Rect> = forced.iter().filter(|u| u.mode >= RefreshMode::Clean).map(|u| u.rect).collect();
            let mut tiles = self.diff.changed_outside(&self.canvas, &flashed);
            self.diff.binarize_fast(&mut self.canvas, &mut tiles, &hints, RefreshMode::Ui);
            let updates = damage::plan(&tiles, bounds, &hints, RefreshMode::Ui, &forced);
            self.diff.commit(&self.canvas, &tiles);
            updates
        };
        let diffed = sync_time + diff_started.elapsed();
        self.remember_fast_debt(&updates);
        log::trace!("frame: drawn in {drawn:?}, diffed in {diffed:?}, {} update(s)", updates.len());
        updates
    }

    /// `Fast` updates leave debt that gets a `Ui` pass once the finger lifts.
    /// Overlapping debt (a dragged slider thumb) is kept as one area.
    fn remember_fast_debt(&mut self, updates: &[Update]) {
        for u in updates.iter().filter(|u| u.mode == RefreshMode::Fast) {
            let mut rect = u.rect;
            while let Some(i) = self.fast_debt.iter().position(|d| d.intersect(&rect).is_some()) {
                rect = rect.union(&self.fast_debt.swap_remove(i));
            }
            self.fast_debt.push(rect);
        }
    }

    pub fn begin_batch(&mut self) {
        if !self.asleep
            && let Some(screen) = self.stack.last_mut()
        {
            screen.begin_batch();
        }
    }

    pub fn finish_batch(&mut self) {
        if self.asleep {
            return;
        }
        self.with_screen(|screen, cx| {
            screen.finish_batch(cx);
            Action::None
        });
    }

    pub fn on_gesture(&mut self, g: Gesture) {
        if self.asleep {
            return;
        }
        if matches!(g, Gesture::Down(_)) {
            self.touch_down = true;
            self.toast_touch = self.toast.is_some() && self.toast_rect.contains(g.pos());
        } else if g.ends_touch() {
            self.touch_down = false;
            self.relayout_blocked = false;
            // Fast pressed/drag feedback needs a grayscale cleanup even when
            // the release itself changes no pixels.
            self.needs_redraw |= !self.fast_debt.is_empty();
        }
        if let Some(mut prompt) = self.exit_prompt.take() {
            let choice = prompt.on_gesture(&g);
            self.needs_redraw = true;
            match choice {
                Some(ExitChoice::Cancel) => {}
                Some(ExitChoice::Exit) => self.exit = true,
                Some(ExitChoice::StopSsh) => {
                    self.exit = true;
                    self.stop_ssh_on_exit = true;
                    prompt.set_stopping(true);
                    self.exit_prompt = Some(prompt);
                }
                None => self.exit_prompt = Some(prompt),
            }
            return;
        }
        if let Some(mut prompt) = self.usb_prompt.take() {
            let mut action = Action::None;
            self.with_screen(|_, cx| {
                action = prompt.on_gesture(g, cx);
                Action::None
            });
            match action {
                Action::Exit => self.ask_exit(true),
                Action::Pop => self.needs_redraw = true,
                _ => self.usb_prompt = Some(prompt),
            }
            return;
        }
        if let Some(notice) = self.notices.front_mut() {
            if g.ends_touch() || matches!(g, Gesture::Down(_)) {
                self.needs_redraw = true;
            }
            if notice.on_gesture(&g) {
                self.notices.pop_front();
                self.on_background();
            }
            return;
        }
        if self.toast_touch {
            // Touches on the toast only dismiss it.
            if g.ends_touch() {
                self.toast_touch = false;
                if matches!(g, Gesture::Tap(_)) {
                    self.toast = None;
                    self.needs_redraw = true;
                }
            }
            return;
        }
        if self.drawer_takes(g) {
            return;
        }
        self.with_screen(|screen, cx| screen.on_gesture(g, cx));
    }

    /// A page-turn button (`button`: the device's own, not a remote's).
    /// Prompts, notices and the Top Drawer ignore it; the screen below them
    /// decides what it means.
    pub fn on_key(&mut self, key: KeyAction, button: bool) {
        if self.asleep
            || self.exit_prompt.is_some()
            || self.usb_prompt.is_some()
            || !self.notices.is_empty()
            || self.drawer.is_some()
            || self.touch_down
        {
            return;
        }
        let swap = button && self.services.as_ref().is_some_and(|s| s.store.settings().swap_page_buttons);
        let key = if swap { key.reversed() } else { key };
        self.with_screen(|screen, cx| screen.on_key(key, cx));
    }

    pub fn on_text_input(&mut self, input: &TextInput) -> bool {
        if self.asleep {
            return false;
        }
        if self.exit_prompt.is_some() {
            if matches!(input, TextInput::Dismiss) {
                self.exit_prompt = None;
                self.needs_redraw = true;
            }
            return true;
        }
        if self.usb_prompt.is_some() {
            if matches!(input, TextInput::Dismiss) {
                self.usb_prompt = None;
                self.needs_redraw = true;
            }
            return true;
        }
        if self.drawer.is_some() {
            if matches!(input, TextInput::Dismiss) {
                self.close_drawer();
            }
            return true;
        }
        let mut consumed = false;
        self.with_screen(|screen, cx| {
            consumed = screen.on_text_input(input, cx);
            Action::None
        });
        self.needs_redraw |= consumed;
        consumed
    }

    /// The next time `on_tick` should run, if any.
    pub fn deadline(&self) -> Option<Instant> {
        if self.asleep {
            return None;
        }
        let screen = self.stack.last().and_then(|s| s.deadline());
        let idle = self.stack.last().filter(|s| s.has_idle_work()).map(|_| Instant::now());
        let drawer = self.drawer.as_ref().and_then(TopDrawer::deadline);
        let dark = self.dark_pending.map(|(_, due)| due);
        [screen, idle, drawer, self.toast.as_ref().map(|t| t.until), self.wake_cleanup, dark]
            .into_iter()
            .flatten()
            .min()
    }

    pub fn on_tick(&mut self, now: Instant) {
        if self.asleep {
            return;
        }
        // A pending redraw (usually input) is presented before more layout.
        if !self.needs_redraw
            && let Some(screen) = self.stack.last_mut().filter(|s| s.has_idle_work())
        {
            self.needs_redraw |= screen.on_idle(&mut self.text);
        }
        if self.wake_cleanup.is_some_and(|due| now >= due) {
            self.wake_cleanup = None;
            // The panel's bottom tenth, wherever it is on the canvas.
            let (cw, ch) = (self.canvas.width() as i32, self.canvas.height() as i32);
            let (pw, ph) = self.orientation.screen_size(cw as u32, ch as u32);
            let height = (ph as i32).div_euclid(10) + 1;
            let strip = Rect::new(0, ph as i32 - height, pw as i32, height);
            let rect = self.orientation.panel_to_canvas(strip, cw, ch);
            self.forced.push(Update { rect, mode: RefreshMode::Ui });
            self.needs_redraw = true;
        }
        if self.toast.as_ref().is_some_and(|t| now >= t.until) {
            self.toast = None;
            self.needs_redraw = true;
        }
        self.drawer_tick(now);
        if let Some((dark, due)) = self.dark_pending
            && (now >= due || !self.stack.last().is_some_and(|s| s.waiting_for_dark()))
        {
            self.commit_dark_switch(dark);
        }
        if self.stack.last().and_then(|s| s.deadline()).is_some_and(|d| now >= d) {
            self.with_screen(|screen, cx| screen.on_tick(cx));
        }
    }

    pub fn busy(&self) -> bool {
        self.dark_pending.is_some()
            || self.report.is_some()
            || self.stack.last().is_some_and(|s| s.busy())
            || self.net.as_ref().is_some_and(DrawerWorker::busy)
    }

    pub fn has_pending_work(&self) -> bool {
        !self.asleep && self.stack.last().is_some_and(|s| s.has_pending_work())
    }

    pub fn run_pending_work(&mut self) {
        self.needs_redraw = true;
        self.with_screen(|screen, cx| screen.run_pending_work(cx));
    }

    pub fn on_background(&mut self) {
        // Asleep, nothing is picked up: a finished report's toast would run
        // out unseen. `on_wake` calls this right after clearing `asleep`, so
        // a report that finished meanwhile shows its toast on waking.
        if self.asleep {
            return;
        }
        self.sync_drawer();
        self.finish_report();
        self.with_screen(|screen, cx| {
            screen.on_background(cx);
            Action::None
        });
        self.finish_dark_wait_if_ready();
    }
    /// True once after a frame that showed a page turn.
    pub fn take_page_turn(&mut self) -> bool {
        self.stack.last_mut().is_some_and(|s| s.take_page_turn())
    }

    pub fn after_present(&mut self) {
        let covered = self.drawer.is_some()
            || self.exit_prompt.is_some()
            || self.usb_prompt.is_some()
            || !self.notices.is_empty();
        if let Some(s) = self.stack.last_mut() {
            s.set_covered(covered);
            s.after_present();
        }
    }
    /// Refuse a normal exit if durable saves failed, so the error remains
    /// visible and the reader can retry rather than silently losing its place.
    pub fn on_quit(&mut self) -> bool {
        if let Some(e) = self.stack.iter_mut().find_map(|s| s.on_quit().err()) {
            log::error!("exit: {e:#}");
            self.refuse_exit(e.to_string());
            return false;
        }
        // Save first: a failed save must keep both the app and SSH available.
        if std::mem::take(&mut self.stop_ssh_on_exit)
            && let Err(e) = crate::platform::ssh::stop()
        {
            log::error!("stopping SSH on exit: {e:#}");
            self.refuse_exit("Couldn't stop SSH. Try again or choose Exit.".into());
            return false;
        }
        true
    }

    /// Undoes everything a confirmed exit set, whichever step refused it.
    fn refuse_exit(&mut self, message: String) {
        self.toast = Some(Toast::new(message, None, Instant::now()));
        self.exit = false;
        // A launcher code left behind would turn a later plain exit into it.
        self.exit_code = None;
        self.stop_ssh_on_exit = false;
        // Screens that were waiting to exit stop waiting, so input is read again.
        self.stack.iter_mut().for_each(|s| s.exit_refused());
        if let Some(prompt) = &mut self.exit_prompt {
            prompt.set_stopping(false);
        }
        self.needs_redraw = true;
    }
    pub fn light_request(&mut self) -> Option<Frontlight> {
        self.light_request.take()
    }

    pub fn dark_refresh_request(&mut self) -> Option<DarkRefresh> {
        self.dark_refresh_request.take()
    }

    pub fn auto_rotate_request(&mut self) -> Option<bool> {
        self.auto_rotate_request.take()
    }

    /// True once after the Sleep tile: the platform should put the device
    /// to sleep (`Platform::request_sleep`).
    pub fn take_sleep_request(&mut self) -> bool {
        std::mem::take(&mut self.sleep_request)
    }

    /// The device didn't go to sleep when the Sleep tile asked.
    pub fn on_sleep_refused(&mut self, why: SleepRefusal) {
        let downloading = self.services.as_ref().is_some_and(|s| s.store.updates().keeping_awake());
        let message = match why {
            SleepRefusal::KeptAwake if downloading => "Can't sleep while an update downloads",
            SleepRefusal::KeptAwake => "Can't sleep while Keep awake is on",
            SleepRefusal::Failed => "Couldn't put the Kindle to sleep",
        };
        self.toast = Some(Toast::new(message, None, Instant::now()));
        self.needs_redraw = true;
    }

    /// The drawer's problem report, once built: a toast names the file, in
    /// `verso/reports/` (the path doesn't fit a 6" toast).
    fn finish_report(&mut self) {
        let Some(result) = self.report.as_ref().and_then(crate::report::Building::finished) else { return };
        self.report = None;
        let message = match result {
            Ok(filename) => format!("Report saved: {filename}"),
            Err(e) => {
                log::error!("creating problem report: {e:#}");
                "Couldn't create problem report".to_owned()
            }
        };
        self.toast = Some(Toast::new(message, None, Instant::now()));
        self.needs_redraw = true;
    }

    pub fn on_sleep(&mut self) {
        // Cancel captures before dropping raw touch state, including overlays.
        self.on_gesture(Gesture::Cancel(crate::geom::Point::default()));
        self.close_drawer();
        if let Some((dark, _)) = self.dark_pending.take() {
            self.canvas.set_dark(dark);
        }
        for s in &mut self.stack {
            s.on_sleep();
        }
        if let Some(services) = &self.services {
            services.wifi.sleep();
        }
        self.asleep = true;
        self.touch_down = false;
        // Waking reads the sensor again.
        self.turn = None;
        self.wake_cleanup = None;
    }

    /// Draws the sleep screen. Verso always draws its own: handing the
    /// screen to Amazon's sleep screen showed Amazon's UI for a moment,
    /// which looked like Verso had crashed.
    pub fn draw_sleep_screen(&mut self) {
        // The cover stays portrait, like Amazon's sleep screen, and stands
        // up the way the device is held: unturned on a portrait canvas, and a
        // quarter turn on a landscape one, which the display stands upright
        // on the panel (`Landscape`) or upside down (`LandscapeFlipped`).
        let (cover_w, cover_h) = self.orientation.screen_size(self.canvas.width(), self.canvas.height());
        let art = self.stack.iter_mut().rev().find_map(|s| s.sleep_art(cover_w, cover_h));
        let bounds = self.canvas.bounds();
        match art {
            Some(SleepArt::Picture(picture, background)) => {
                // White and black as the panel shows them. Transparent keeps
                // the awake frame, still on the canvas, under the picture.
                let flip = if self.canvas.is_dark() { 0xff } else { 0 };
                match background {
                    SleepBackground::Transparent => {}
                    SleepBackground::White => self.canvas.fill(0xff ^ flip),
                    SleepBackground::Black => self.canvas.fill(flip),
                }
                let picture = if self.orientation.is_landscape() { picture.rotate90() } else { picture };
                picture.draw(&mut self.canvas, bounds);
            }
            Some(SleepArt::Cover(cover)) => {
                self.canvas.fill(PAPER);
                // Canvas pixel (x, y) shows cover pixel (y, w - 1 - x).
                let cover = if self.orientation.is_landscape() { cover.rotate90() } else { cover };
                cover.blit(&mut self.canvas, bounds);
            }
            Some(SleepArt::Title { title, authors }) => {
                self.canvas.fill(PAPER);
                self.draw_sleep_title(&title, &authors);
            }
            None => {
                self.canvas.fill(PAPER);
                self.draw_sleep_title("Verso", "");
            }
        }
        self.diff.mark_canvas_as_baseline();
        self.kept_dirty = true;
    }

    /// The sleep screen is on the panel.
    pub fn after_sleep_present(&mut self) {
        for s in &mut self.stack {
            s.after_sleep_present();
        }
    }

    /// The title and authors, centred on the page as it is held.
    fn draw_sleep_title(&mut self, title: &str, authors: &str) {
        let t = &self.theme;
        let bounds = self.canvas.bounds();
        let w = bounds.w - 2 * t.mm(12.0);
        let (title_style, authors_style) = (t.title, t.body.gray(INK2));
        let mut height = |s: &str, style| self.text.measure(s, style, Some(w as f32)).1.ceil() as i32;
        let title_h = height(title, title_style);
        let gap = if authors.is_empty() { 0 } else { t.mm(4.0) };
        let authors_h = if authors.is_empty() { 0 } else { height(authors, authors_style) };
        let top = bounds.y + (bounds.h - title_h - gap - authors_h).max(0) / 2;
        let x = bounds.x + (bounds.w - w) / 2;
        let mut hints = Vec::new();
        let mut cx = DrawCx::new(&mut self.canvas, &mut self.text, &mut self.icons, t, &mut hints);
        cx.paragraph(title, title_style, Rect::new(x, top, w, title_h), HAlign::Center);
        if !authors.is_empty() {
            cx.paragraph(authors, authors_style, Rect::new(x, top + title_h + gap, w, authors_h), HAlign::Center);
        }
    }

    pub fn set_battery(&mut self, battery: Option<Battery>) {
        if self.battery != battery {
            self.battery = battery;
            self.needs_redraw = true;
        }
    }

    /// Delivers an asynchronous startup frontlight reading without overwriting
    /// a value already set by the user.
    pub fn set_initial_frontlight(&mut self, light: Option<Frontlight>) {
        if self.frontlight.is_none()
            && let Some(light) = light
        {
            self.frontlight = Some(light);
            if let Some(drawer) = &mut self.drawer
                && drawer.set_frontlight(&self.theme, light)
            {
                self.needs_redraw = true;
            }
            self.on_background();
        }
    }

    /// Returns true when connection state changes, so the caller can discard
    /// the raw gesture that may have started before this modal appeared/closed.
    pub fn on_usb(&mut self, connected: bool) -> bool {
        if connected == self.usb_connected {
            return false;
        }
        self.usb_connected = connected;
        if !self.asleep {
            self.on_gesture(Gesture::Cancel(crate::geom::Point::default()));
        }
        self.usb_prompt = connected.then(|| {
            Box::new(crate::screens::prompts::UsbPrompt::new(&self.theme, self.canvas.bounds())) as Box<dyn Screen>
        });
        self.needs_redraw = true;
        true
    }

    pub fn schedule_wake_cleanup(&mut self) {
        if !self.asleep {
            self.wake_cleanup = Some(Instant::now() + Duration::from_millis(1500));
        }
    }

    pub fn on_wake(&mut self) {
        self.asleep = false;
        let now = Instant::now();
        for s in &mut self.stack {
            s.on_wake(now);
        }
        self.on_background();
        // Sleep turned Wi-Fi off and its holds stopped counting; a running SSH
        // server holds it again, so the Kindle can still be reached.
        if let Some(services) = &self.services {
            services.wifi.keep(crate::platform::ssh::SSH_HOLD, services.net.ssh_status().running);
        }
        self.refresh_all(RefreshMode::Full);
        // Use a bounded cleanup on every wake; firmware hibernation detection is
        // inconsistent on PW6, and this avoids reading Amazon's private state.
        self.schedule_wake_cleanup();
    }

    /// A screen is about to go on top of the current one.
    fn cover_top(&mut self) {
        if let Some(screen) = self.stack.last_mut() {
            screen.set_covered(true);
        }
    }

    fn with_screen(&mut self, f: impl FnOnce(&mut dyn Screen, &mut EventCx) -> Action) {
        let dark = self.dark_mode();
        let Some(screen) = self.stack.last_mut() else { return };
        let mut cx = EventCx {
            theme: &self.theme,
            screen: self.canvas.bounds(),
            now: Instant::now(),
            battery: self.battery,
            toast: &mut self.toast,
            forced: &mut self.forced,
            needs_redraw: &mut self.needs_redraw,
            dark,
        };
        let action = f(screen.as_mut(), &mut cx);
        self.apply(action);
    }

    fn apply(&mut self, action: Action) {
        match action {
            Action::None => {}
            Action::Push(screen) => {
                self.cover_top();
                self.stack.push(screen);
                self.needs_redraw = true;
            }
            Action::PushAll(screens) => {
                self.cover_top();
                self.stack.extend(screens);
                self.needs_redraw = true;
            }
            Action::Pop => {
                self.needs_redraw = true;
                if self.stack.len() == 1 {
                    self.request_exit();
                } else {
                    self.stack.pop();
                    self.with_screen(|screen, cx| {
                        screen.on_return(cx);
                        Action::None
                    });
                    self.on_background();
                }
            }
            Action::Exit => self.request_exit(),
            Action::ExitWith(code) => {
                self.exit = true;
                self.exit_code = Some(code);
            }
            Action::Orientation(o) => self.lock_orientation(o),
            Action::DarkMode(dark) => self.switch_dark(dark),
            Action::DarkRefresh(dark) => {
                self.dark_refresh_request = Some(dark);
                if self.dark_mode() {
                    self.refresh_all(RefreshMode::Full);
                }
            }
            Action::AutoRotate(on) => self.auto_rotate_changed(on),
            Action::UiFont(font) => {
                self.relayout_blocked = false;
                self.ui_font_request = Some(font);
            }
            Action::OpenTopDrawer => self.open_drawer(),
        }
        self.finish_dark_wait_if_ready();
    }
}

#[cfg(test)]
mod tests {
    use super::drawer::tests::drawer_app;
    pub(super) use super::*;
    use crate::geom::Point;
    use std::{cell::Cell, rc::Rc};
    #[test]
    fn failed_exit_keeps_the_app_and_error_visible_for_retry() {
        struct FailsOnce(bool);
        impl Screen for FailsOnce {
            fn draw(&mut self, _: &mut DrawCx) {}
            fn on_gesture(&mut self, _: Gesture, _: &mut EventCx) -> Action {
                Action::None
            }
            fn on_quit(&mut self) -> anyhow::Result<()> {
                anyhow::ensure!(std::mem::replace(&mut self.0, true), "Couldn't save your place");
                Ok(())
            }
        }
        let info =
            DeviceInfo { name: "test".into(), width: 600, height: 800, dpi: 150, color: crate::gfx::ColorMode::Gray8 };
        let mut app = App::new(&info, Theme::for_dpi(150), Box::new(FailsOnce(false)));
        app.frame();
        app.exit = true;
        assert!(!app.on_quit());
        assert!(!app.wants_exit());
        assert!(app.toast.is_some());
        assert!(!app.frame().is_empty());
        assert!(app.on_quit());
    }
    #[test]
    fn refused_exit_from_pending_work_does_not_loop_without_input() {
        struct Leaving(bool);
        impl Screen for Leaving {
            fn draw(&mut self, _: &mut DrawCx) {}
            fn on_gesture(&mut self, _: Gesture, _: &mut EventCx) -> Action {
                Action::None
            }
            fn has_pending_work(&self) -> bool {
                self.0
            }
            fn run_pending_work(&mut self, _: &mut EventCx) -> Action {
                Action::ExitWith(86)
            }
            fn exit_refused(&mut self) {
                self.0 = false;
            }
            fn on_quit(&mut self) -> anyhow::Result<()> {
                anyhow::bail!("Couldn't save your place")
            }
        }
        let info =
            DeviceInfo { name: "test".into(), width: 600, height: 800, dpi: 150, color: crate::gfx::ColorMode::Gray8 };
        let mut app = App::new(&info, Theme::for_dpi(150), Box::new(Leaving(true)));
        app.frame();
        assert!(app.has_pending_work());
        app.run_pending_work();
        assert!(app.wants_exit());
        assert!(!app.on_quit());
        assert!(!app.wants_exit() && !app.has_pending_work(), "the main loop reaches next_event again");
        assert_eq!(app.exit_code(), 0, "no stale launcher code");
    }
    struct BookScreen {
        touches: Rc<Cell<usize>>,
        backgrounds: Rc<Cell<usize>>,
        saves: Rc<Cell<usize>>,
        cover: bool,
    }
    impl Screen for BookScreen {
        fn draw(&mut self, cx: &mut DrawCx) {
            cx.canvas.fill(51);
        }
        fn on_gesture(&mut self, g: Gesture, _: &mut EventCx) -> Action {
            if matches!(g, Gesture::Tap(_)) {
                self.touches.set(self.touches.get() + 1);
            }
            Action::None
        }
        fn on_background(&mut self, _: &mut EventCx) {
            self.backgrounds.set(self.backgrounds.get() + 1);
        }
        fn after_present(&mut self) {
            self.saves.set(self.saves.get() + 1);
        }
        fn sleep_art(&mut self, width: u32, height: u32) -> Option<SleepArt> {
            self.cover.then(|| {
                SleepArt::Cover(crate::library::covers::CoverImage::Gray(image::GrayImage::from_pixel(
                    width,
                    height,
                    image::Luma([119]),
                )))
            })
        }
    }
    fn book_app(cover: bool) -> App {
        let info =
            DeviceInfo { name: "test".into(), width: 600, height: 800, dpi: 150, color: crate::gfx::ColorMode::Gray8 };
        App::new(
            &info,
            Theme::for_dpi(150),
            Box::new(BookScreen {
                touches: Rc::new(Cell::new(0)),
                backgrounds: Rc::new(Cell::new(0)),
                saves: Rc::new(Cell::new(0)),
                cover,
            }),
        )
    }
    pub(super) fn tap(app: &mut App, p: crate::geom::Point) {
        app.on_gesture(Gesture::Down(p));
        app.on_gesture(Gesture::Tap(p));
    }

    #[test]
    fn ssh_exit_dialog_captures_input_and_dismissal_cancels_exit() {
        let mut app = book_app(false);
        app.frame();
        app.show_exit_prompt(true);
        assert!(!app.wants_exit());
        assert!(!app.frame().is_empty());
        // Background work and persistence keep running under the modal.
        app.on_background();
        app.after_present();
        assert!(app.on_text_input(&TextInput::Insert("q".into())));
        assert!(!app.wants_exit());
        // Close button, outside tap, and Escape each cancel the exit.
        let close = crate::geom::Point::new(
            600 - app.theme.margin - app.theme.mm(2.0),
            800 - app.theme.mm(63.0) + app.theme.mm(6.5),
        );
        for p in [close, crate::geom::Point::new(300, 100)] {
            tap(&mut app, p);
            assert!(app.exit_prompt.is_none());
            assert!(!app.wants_exit());
            app.show_exit_prompt(true);
        }
        app.on_sleep();
        app.on_wake();
        assert!(app.exit_prompt.is_some());
        assert!(app.on_text_input(&TextInput::Dismiss));
        assert!(app.exit_prompt.is_none());
        assert!(!app.wants_exit());
        app.show_exit_prompt(true);
        let exit = crate::geom::Point::new(300, 800 - app.theme.mm(12.0) + app.theme.button_h / 2);
        tap(&mut app, exit);
        assert!(app.wants_exit());
        assert!(!app.stop_ssh_on_exit);
        assert!(app.on_quit());
    }

    #[test]
    fn stop_ssh_exit_saves_first_and_keeps_the_dialog_on_save_failure() {
        struct SavesOnce(bool);
        impl Screen for SavesOnce {
            fn draw(&mut self, _: &mut DrawCx) {}
            fn on_gesture(&mut self, _: Gesture, _: &mut EventCx) -> Action {
                Action::None
            }
            fn on_quit(&mut self) -> anyhow::Result<()> {
                anyhow::ensure!(std::mem::replace(&mut self.0, true), "Couldn't save your place");
                Ok(())
            }
        }
        let mut app = book_app(false);
        app.stack = vec![Box::new(SavesOnce(false))];
        app.show_exit_prompt(true);
        let stop = crate::geom::Point::new(300, 800 - app.theme.mm(24.0) + app.theme.button_h / 2);
        tap(&mut app, stop);
        assert!(app.wants_exit() && app.stop_ssh_on_exit);
        assert!(!app.frame().is_empty(), "show Stopping SSH before the save and stop");
        assert!(!app.on_quit());
        assert!(!app.wants_exit() && !app.stop_ssh_on_exit);
        assert!(app.exit_prompt.is_some());
        // Retrying the same choice is enabled after a failed save.
        tap(&mut app, stop);
        assert!(app.wants_exit() && app.stop_ssh_on_exit);
        assert!(app.on_quit());
        assert!(!app.stop_ssh_on_exit);
    }

    #[test]
    fn full_updates_keep_flash_strength_and_do_not_swallow_stronger_local_updates() {
        let mut app = book_app(false);
        let bounds = app.canvas.bounds();
        app.refresh_all(RefreshMode::Page);
        app.forced.push(Update { rect: bounds, mode: RefreshMode::Full });
        app.forced.push(Update { rect: Rect::new(0, 0, 16, 16), mode: RefreshMode::Ui });
        assert_eq!(app.frame(), vec![Update { rect: bounds, mode: RefreshMode::Full }]);
        assert!(app.diff.is_baseline_deferred());
        app.refresh_all(RefreshMode::Page);
        let local = Update { rect: Rect::new(0, 0, 16, 16), mode: RefreshMode::Full };
        app.forced.push(local);
        assert_eq!(app.frame(), vec![Update { rect: bounds, mode: RefreshMode::Page }, local]);
        assert!(!app.diff.is_baseline_deferred());
        assert!(!app.diff.changed(&app.canvas).any());
    }

    #[test]
    fn back_to_back_full_screen_frames_defer_baseline_until_partial_frame() {
        struct PageScreen {
            bg: Rc<Cell<u8>>,
            dot: Rc<Cell<bool>>,
            kept: Rc<Cell<bool>>,
        }
        impl Screen for PageScreen {
            fn fills_canvas(&self) -> bool {
                true
            }
            fn keeps_canvas(&self) -> bool {
                self.kept.get()
            }
            fn draw(&mut self, cx: &mut DrawCx) {
                // Like a book opening: drawing leaves the kept canvas.
                if self.kept.get() {
                    return;
                }
                cx.canvas.fill(self.bg.get());
                if self.dot.get() {
                    cx.fill(Rect::new(20, 20, 4, 4), 0);
                }
            }
            fn on_gesture(&mut self, _: Gesture, _: &mut EventCx) -> Action {
                Action::None
            }
        }
        let bg = Rc::new(Cell::new(240u8));
        let dot = Rc::new(Cell::new(false));
        let kept = Rc::new(Cell::new(false));
        let info =
            DeviceInfo { name: "test".into(), width: 600, height: 800, dpi: 150, color: crate::gfx::ColorMode::Gray8 };
        let screen = PageScreen { bg: bg.clone(), dot: dot.clone(), kept: kept.clone() };
        let mut app = App::new(&info, Theme::for_dpi(150), Box::new(screen));
        let initial_copies = app.diff.full_copies();
        // Multiple full-screen Page/Full frames copy `prev` 0 times.
        for (value, mode) in [(220, RefreshMode::Page), (200, RefreshMode::Page), (180, RefreshMode::Full)] {
            bg.set(value);
            app.refresh_all(mode);
            assert_eq!(app.frame(), vec![Update { rect: app.canvas.bounds(), mode }]);
            assert!(app.diff.is_baseline_deferred());
        }
        assert_eq!(app.diff.full_copies(), initial_copies, "back-to-back full frames never copy prev");
        // A screen keeping the canvas (a book opening) is neither drawn nor diffed.
        kept.set(true);
        bg.set(0);
        app.needs_redraw = true;
        assert!(app.frame().is_empty());
        let cleanup = Update { rect: Rect::new(0, 0, 16, 16), mode: RefreshMode::Ui };
        app.forced.push(cleanup);
        app.needs_redraw = true;
        assert_eq!(app.frame(), vec![cleanup], "forced refreshes still go out");
        assert_eq!((app.canvas.raw()[0], app.diff.full_copies()), (180, initial_copies));
        kept.set(false);
        bg.set(180);
        // A partial frame right after syncs once and diffs accurately against bg = 180.
        dot.set(true);
        app.needs_redraw = true;
        assert_eq!(app.frame(), vec![Update { rect: Rect::new(16, 16, 16, 16), mode: RefreshMode::Ui }]);
        assert!(!app.diff.is_baseline_deferred());
        assert_eq!(app.diff.full_copies(), initial_copies + 1);
        // Removing the dot diffs accurately back to bg = 180.
        dot.set(false);
        app.needs_redraw = true;
        assert_eq!(app.frame(), vec![Update { rect: Rect::new(16, 16, 16, 16), mode: RefreshMode::Ui }]);
        assert_eq!(app.diff.full_copies(), initial_copies + 1);
        // A toast drawn over a kept canvas doesn't stay once it's gone, nor
        // does the sleep screen after waking.
        kept.set(true);
        let px = |app: &App, p: Point| app.canvas.raw()[(p.y * app.canvas.width() as i32 + p.x) as usize];
        app.with_screen(|_, cx| {
            cx.toast("Saved", None);
            Action::None
        });
        assert!(!app.frame().is_empty());
        let toast = app.toast_rect.center();
        assert_ne!(px(&app, toast), 180);
        app.toast = None;
        app.needs_redraw = true;
        assert!(!app.frame().is_empty());
        assert_eq!(px(&app, toast), PAPER);
        app.canvas.fill(180);
        app.on_sleep();
        app.draw_sleep_screen();
        app.on_wake();
        let center = app.canvas.bounds().center();
        assert_eq!(app.frame(), vec![Update { rect: app.canvas.bounds(), mode: RefreshMode::Full }]);
        assert!((0..app.canvas.width() as i32).all(|x| px(&app, Point::new(x, center.y)) == PAPER));
    }

    #[test]
    fn non_visual_on_tick_does_not_schedule_a_redraw() {
        let ticks = Rc::new(Cell::new(0));
        let info =
            DeviceInfo { name: "test".into(), width: 600, height: 800, dpi: 150, color: crate::gfx::ColorMode::Gray8 };
        let screen = TimedScreen { ticks: ticks.clone(), backgrounds: Rc::new(Cell::new(0)), due: Instant::now() };
        let mut app = App::new(&info, Theme::for_dpi(150), Box::new(screen));
        app.frame();
        assert!(!app.needs_redraw);
        app.on_tick(Instant::now());
        assert_eq!(ticks.get(), 1);
        assert!(!app.needs_redraw, "non-visual tick must not redraw");
        assert!(app.frame().is_empty());
    }

    #[test]
    fn partial_full_refresh_drops_inner_fast_debt_and_orders_outer_cleanup_first() {
        let mut app = book_app(false);
        app.frame();
        let grid = Rect::new(20, 30, 200, 150);
        let inner = Rect::new(40, 50, 32, 32);
        let outer = Rect::new(20, 220, 48, 32);
        app.fast_debt.push(inner);
        app.fast_debt.push(outer);
        app.forced.push(Update { rect: grid, mode: RefreshMode::Full });
        app.needs_redraw = true;
        let updates = app.frame();
        assert_eq!(
            updates,
            vec![Update { rect: outer, mode: RefreshMode::Ui }, Update { rect: grid, mode: RefreshMode::Full }]
        );
        assert!(!app.diff.changed(&app.canvas).any());
    }

    #[test]
    fn unchanged_gestures_and_background_wakeups_do_not_draw() {
        let mut app = book_app(false);
        app.frame();
        let p = crate::geom::Point::new(500, 400);
        for g in [Gesture::Down(p), Gesture::Move(p), Gesture::Cancel(p), Gesture::Tap(p)] {
            app.on_gesture(g);
            assert!(!app.needs_redraw);
            assert!(app.frame().is_empty());
        }
        app.on_background();
        assert!(!app.needs_redraw);
        app.with_screen(|_, cx| {
            cx.redraw();
            Action::None
        });
        assert!(app.needs_redraw);
        app.frame();
        app.with_screen(|_, cx| {
            cx.refresh(Rect::new(0, 0, 20, 20), RefreshMode::Ui);
            Action::None
        });
        assert_eq!(app.frame(), vec![Update { rect: Rect::new(0, 0, 20, 20), mode: RefreshMode::Ui }]);
    }
    #[test]
    fn touch_release_cleans_fast_debt_without_a_screen_change() {
        let mut app = book_app(false);
        app.frame();
        let p = crate::geom::Point::new(300, 400);
        let rect = Rect::new(0, 0, 20, 20);
        app.on_gesture(Gesture::Down(p));
        app.fast_debt.push(rect);
        app.on_gesture(Gesture::Move(p));
        assert!(app.frame().is_empty());
        app.on_gesture(Gesture::End(p));
        assert_eq!(app.frame(), vec![Update { rect, mode: RefreshMode::Ui }]);
        assert!(app.fast_debt.is_empty());
    }
    #[test]
    fn toasts_invalidate_on_show_dismiss_and_expiry() {
        let mut app = book_app(false);
        app.frame();
        let show = |app: &mut App| {
            app.with_screen(|_, cx| {
                cx.toast("Saved", None);
                Action::None
            });
            assert!(!app.frame().is_empty());
        };
        show(&mut app);
        let p = app.toast_rect.center();
        app.on_gesture(Gesture::Down(p));
        assert!(!app.needs_redraw);
        app.on_gesture(Gesture::Tap(p));
        assert!(app.toast.is_none());
        assert!(!app.frame().is_empty());
        show(&mut app);
        app.on_tick(app.toast.as_ref().unwrap().until);
        assert!(app.toast.is_none());
        assert!(!app.frame().is_empty());
    }
    #[test]
    fn usb_controls_keep_immediate_press_and_cancel_feedback() {
        let mut app = book_app(false);
        app.frame();
        app.on_usb(true);
        app.frame();
        let p = crate::geom::Point::new(300, 800 - app.theme.mm(12.0) + app.theme.button_h / 2);
        app.on_gesture(Gesture::Down(p));
        assert!(app.frame().iter().any(|u| u.mode == RefreshMode::Fast));
        app.on_gesture(Gesture::Cancel(p));
        assert!(app.frame().iter().any(|u| u.mode == RefreshMode::Ui));
        assert!(app.usb_prompt.is_some());
        app.on_gesture(Gesture::Down(p));
        app.frame();
        app.on_gesture(Gesture::Tap(p));
        assert!(!app.frame().is_empty());
        assert!(app.usb_prompt.is_none());
    }
    #[test]
    fn stack_changes_invalidate_without_a_screen_request() {
        let mut app = book_app(false);
        app.frame();
        app.with_screen(|_, _| {
            Action::Push(Box::new(TimedScreen {
                ticks: Rc::new(Cell::new(0)),
                backgrounds: Rc::new(Cell::new(0)),
                due: Instant::now() + Duration::from_secs(60),
            }))
        });
        assert!(app.needs_redraw);
        assert!(!app.frame().is_empty());
        app.with_screen(|_, _| Action::Pop);
        assert!(app.needs_redraw);
        assert!(!app.frame().is_empty());
    }
    #[test]
    fn sleep_screens_do_not_replace_the_awake_frame_and_coverless_books_get_a_title() {
        let mut app = book_app(true);
        app.frame();
        app.on_sleep();
        app.draw_sleep_screen();
        assert_eq!(app.canvas.gray_data()[0], 119);
        assert!(app.frame().is_empty());
        app.on_wake();
        assert_eq!(app.frame(), vec![Update { rect: app.canvas.bounds(), mode: RefreshMode::Full }]);
        assert_eq!(app.canvas.gray_data()[0], 51);
        // Without art, Verso's own title page: paper with text on it.
        let mut coverless = book_app(false);
        coverless.draw_sleep_screen();
        let pixels = coverless.canvas.gray_data();
        assert_eq!(pixels[0], PAPER);
        assert!(pixels.iter().any(|&p| p < 0x80), "the title is drawn");
    }
    #[test]
    fn sleep_pictures_show_their_background_through_see_through_pixels() {
        struct Pictured(SleepBackground);
        impl Screen for Pictured {
            fn draw(&mut self, _: &mut DrawCx) {}
            fn on_gesture(&mut self, _: Gesture, _: &mut EventCx) -> Action {
                Action::None
            }
            fn sleep_art(&mut self, width: u32, height: u32) -> Option<SleepArt> {
                // Pixel 0 see-through, pixel 1 half a 100 gray (50 on black), the rest opaque 100.
                let mut image = image::GrayImage::from_pixel(width, height, image::Luma([100]));
                let mut alpha = image::GrayImage::from_pixel(width, height, image::Luma([255]));
                image.as_mut()[..2].copy_from_slice(&[0, 50]);
                alpha.as_mut()[..2].copy_from_slice(&[0, 128]);
                let image = crate::library::covers::CoverImage::Gray(image);
                Some(SleepArt::Picture(crate::library::sleep::Picture { image, alpha: Some(alpha) }, self.0))
            }
        }
        let info =
            DeviceInfo { name: "test".into(), width: 600, height: 800, dpi: 150, color: crate::gfx::ColorMode::Gray8 };
        // What the panel shows at pixels 0, 1 and 2, over an awake frame of 200.
        for (background, dark, panel) in [
            (SleepBackground::Transparent, false, [200, 150, 100]),
            (SleepBackground::Transparent, true, [55, 77, 100]),
            (SleepBackground::White, false, [255, 177, 100]),
            (SleepBackground::White, true, [255, 177, 100]),
            (SleepBackground::Black, true, [0, 50, 100]),
        ] {
            let mut app = App::new(&info, Theme::for_dpi(150), Box::new(Pictured(background)));
            app.canvas.fill(200);
            app.canvas.set_dark(dark);
            app.draw_sleep_screen();
            let flip = if dark { 0xff } else { 0 };
            let shown: Vec<u8> = app.canvas.gray_data()[..3].iter().map(|&p| p ^ flip).collect();
            assert_eq!(shown, panel, "{background:?} dark {dark}");
        }
    }
    #[test]
    fn landscape_sleep_cover_is_drawn_turned_so_it_stands_upright() {
        struct Marked;
        impl Screen for Marked {
            fn draw(&mut self, _: &mut DrawCx) {}
            fn on_gesture(&mut self, _: Gesture, _: &mut EventCx) -> Action {
                Action::None
            }
            fn sleep_art(&mut self, width: u32, height: u32) -> Option<SleepArt> {
                assert_eq!((width, height), (600, 800), "covers are made for the portrait panel");
                let mut cover = image::GrayImage::from_pixel(width, height, image::Luma([119]));
                cover.put_pixel(0, 0, image::Luma([0]));
                Some(SleepArt::Cover(crate::library::covers::CoverImage::Gray(cover)))
            }
        }
        let info =
            DeviceInfo { name: "test".into(), width: 800, height: 600, dpi: 150, color: crate::gfx::ColorMode::Gray8 };
        // The marked corner is the cover's top left as the device is held:
        // the panel's top left, or its bottom right upside down.
        for orientation in Orientation::ALL {
            let (w, h) = orientation.screen_size(600, 800);
            let info = DeviceInfo { width: w, height: h, ..info.clone() };
            let mut app = App::new(&info, Theme::for_dpi(150), Box::new(Marked));
            app.set_orientation(orientation);
            app.draw_sleep_screen();
            let mut panel = vec![255u8; 600 * 800];
            let scratch = &mut crate::gfx::RotateScratch::default();
            app.canvas.copy_gray_oriented(app.canvas.bounds(), orientation, &mut panel, 600, scratch, false);
            let (corner, next) = if orientation.is_flipped() { (600 * 800 - 1, 600 * 800 - 2) } else { (0, 1) };
            assert_eq!((panel[corner], panel[next]), (0, 119), "{orientation:?}");
        }

        // Dark mode keeps sleep covers identical after panel inversion, with black margins intact.
        for orientation in [Orientation::Portrait, Orientation::Landscape] {
            for mode in [crate::gfx::ColorMode::Gray8, crate::gfx::ColorMode::Color32] {
                let (w, h) = orientation.screen_size(600, 800);
                struct ColorMarked;
                impl Screen for ColorMarked {
                    fn draw(&mut self, _: &mut DrawCx) {}
                    fn on_gesture(&mut self, _: Gesture, _: &mut EventCx) -> Action {
                        Action::None
                    }
                    fn sleep_art(&mut self, width: u32, height: u32) -> Option<SleepArt> {
                        let mut img = image::RgbImage::from_pixel(width, height, image::Rgb([0, 0, 0]));
                        img.put_pixel(10, 20, image::Rgb([40, 130, 210]));
                        Some(SleepArt::Cover(crate::library::covers::CoverImage::Rgb(img)))
                    }
                }
                let info = DeviceInfo { name: "test".into(), width: w, height: h, dpi: 150, color: mode };
                let screen_light: Box<dyn Screen> =
                    if mode == crate::gfx::ColorMode::Gray8 { Box::new(Marked) } else { Box::new(ColorMarked) };
                let screen_dark: Box<dyn Screen> =
                    if mode == crate::gfx::ColorMode::Gray8 { Box::new(Marked) } else { Box::new(ColorMarked) };
                let mut light_app = App::new(&info, Theme::for_dpi(150), screen_light);
                let mut dark_app = App::new(&info, Theme::for_dpi(150), screen_dark);
                light_app.set_orientation(orientation);
                dark_app.set_orientation(orientation);
                dark_app.set_dark(true);
                light_app.draw_sleep_screen();
                dark_app.draw_sleep_screen();

                let bpp = light_app.canvas.bytes_per_pixel();
                let read_panel = |app: &App, invert: bool| {
                    let mut out = vec![9u8; 600 * 800 * bpp];
                    let (bounds, scratch) = (app.canvas.bounds(), &mut crate::gfx::RotateScratch::default());
                    match mode {
                        crate::gfx::ColorMode::Gray8 => {
                            app.canvas.copy_gray_oriented(bounds, orientation, &mut out, 600, scratch, invert)
                        }
                        crate::gfx::ColorMode::Color32 => {
                            app.canvas.copy_rgba_oriented(bounds, orientation, &mut out, 600, scratch, invert, false)
                        }
                    };
                    out
                };
                let fb_l = read_panel(&light_app, false);
                let fb_d = read_panel(&dark_app, true);
                assert_eq!(fb_d, fb_l, "sleep cover {orientation:?} {mode:?}");
                assert_eq!(fb_d[0], 0, "black margin stays black ({orientation:?} {mode:?})");
            }
        }
    }

    #[test]
    fn turning_the_screen_saves_and_rebuilds_the_screens_at_the_new_size() {
        struct Turns(Rc<Cell<usize>>);
        impl Screen for Turns {
            fn draw(&mut self, _: &mut DrawCx) {}
            fn on_gesture(&mut self, g: Gesture, _: &mut EventCx) -> Action {
                if matches!(g, Gesture::Tap(_)) { Action::Orientation(Orientation::Landscape) } else { Action::None }
            }
            fn on_quit(&mut self) -> anyhow::Result<()> {
                self.0.set(self.0.get() + 1);
                Ok(())
            }
        }
        let saves = Rc::new(Cell::new(0));
        let info =
            DeviceInfo { name: "test".into(), width: 600, height: 800, dpi: 150, color: crate::gfx::ColorMode::Gray8 };
        let mut app = App::new(&info, Theme::for_dpi(150), Box::new(Turns(saves.clone())));
        app.frame();
        tap(&mut app, crate::geom::Point::new(300, 400));
        assert_eq!(app.prepare_orientation(), Some((Orientation::Landscape, RelayoutState::default())));
        assert!(app.prepare_orientation().is_none());
        assert_eq!(saves.get(), 1, "positions are saved before the screens are rebuilt");
        let turned = DeviceInfo { width: 800, height: 600, ..info };
        app.relayout(&turned, Orientation::Landscape, |_, rect| {
            assert_eq!(rect, Rect::new(0, 0, 800, 600));
            vec![Box::new(Turns(saves.clone())), Box::new(Turns(saves.clone()))]
        });
        assert_eq!(app.stack.len(), 2);
        assert_eq!(app.canvas.bounds(), Rect::new(0, 0, 800, 600));
        assert_eq!(app.frame(), vec![Update { rect: Rect::new(0, 0, 800, 600), mode: RefreshMode::Full }]);
    }

    #[test]
    fn an_interface_font_change_saves_and_rebuilds_the_screens_at_the_same_size() {
        struct Picks(Rc<Cell<usize>>);
        impl Screen for Picks {
            fn draw(&mut self, _: &mut DrawCx) {}
            fn on_gesture(&mut self, g: Gesture, _: &mut EventCx) -> Action {
                if matches!(g, Gesture::Tap(_)) { Action::UiFont(None) } else { Action::None }
            }
            fn on_quit(&mut self) -> anyhow::Result<()> {
                self.0.set(self.0.get() + 1);
                Ok(())
            }
        }
        let saves = Rc::new(Cell::new(0));
        let info =
            DeviceInfo { name: "test".into(), width: 600, height: 800, dpi: 150, color: crate::gfx::ColorMode::Gray8 };
        let mut app = App::new(&info, Theme::for_dpi(150), Box::new(Picks(saves.clone())));
        app.frame();
        tap(&mut app, crate::geom::Point::new(300, 400));
        assert_eq!(app.prepare_orientation(), None, "the screen doesn't turn");
        assert_eq!(app.prepare_rebuild(), Some(RelayoutState::default()));
        assert!(app.prepare_rebuild().is_none());
        assert_eq!(saves.get(), 1, "positions are saved before the screens are rebuilt");
        app.rebuild(|_, rect, kept| {
            assert_eq!(rect, Rect::new(0, 0, 600, 800));
            assert!(kept.is_none(), "no book open");
            vec![Box::new(Picks(saves.clone()))]
        });
        assert_eq!(app.frame(), vec![Update { rect: Rect::new(0, 0, 600, 800), mode: RefreshMode::Full }]);
    }

    #[test]
    fn a_color_device_draws_on_a_color_canvas_through_relayout() {
        struct Square;
        impl Screen for Square {
            fn draw(&mut self, cx: &mut DrawCx) {
                cx.canvas.fill_rect(Rect::new(0, 0, 40, 40), 0);
            }
            fn on_gesture(&mut self, _: Gesture, _: &mut EventCx) -> Action {
                Action::None
            }
        }
        use crate::gfx::ColorMode::Color32;
        let info = DeviceInfo { name: "test".into(), width: 600, height: 800, dpi: 150, color: Color32 };
        let mut app = App::new(&info, Theme::for_dpi(150), Box::new(Square));
        app.set_dark(true);
        assert_eq!(app.canvas.mode(), Color32);
        assert!(app.canvas.is_dark());
        assert!(!app.frame().is_empty());
        assert_eq!(app.canvas.raw()[..4], [0, 0, 0, 255]);
        app.relayout(&DeviceInfo { width: 800, height: 600, ..info }, Orientation::Landscape, |_, _| {
            vec![Box::new(Square)]
        });
        assert_eq!((app.canvas.mode(), app.canvas.raw().len()), (Color32, 800 * 600 * 4));
        assert!(app.canvas.is_dark(), "dark polarity carries across relayout");
        assert_eq!(app.frame(), vec![Update { rect: Rect::new(0, 0, 800, 600), mode: RefreshMode::Full }]);
    }

    #[test]
    fn failed_relayout_save_keeps_orientation_pending_until_retry_succeeds() {
        struct FailsOnce(bool);
        impl Screen for FailsOnce {
            fn draw(&mut self, _: &mut DrawCx) {}
            fn on_gesture(&mut self, _: Gesture, _: &mut EventCx) -> Action {
                Action::None
            }
            fn on_quit(&mut self) -> anyhow::Result<()> {
                anyhow::ensure!(std::mem::replace(&mut self.0, true), "Couldn't save your place");
                Ok(())
            }
        }
        let info =
            DeviceInfo { name: "test".into(), width: 600, height: 800, dpi: 150, color: crate::gfx::ColorMode::Gray8 };
        let mut app = App::new(&info, Theme::for_dpi(150), Box::new(FailsOnce(false)));
        app.orientation_request = Some(Orientation::Landscape);
        app.frame();

        assert!(app.prepare_orientation().is_none());
        assert_eq!(app.orientation_request, Some(Orientation::Landscape));
        assert_eq!(app.orientation, Orientation::Portrait);
        assert_eq!(app.canvas.bounds(), Rect::new(0, 0, 600, 800));
        assert!(app.toast.is_some());
        assert!(!app.frame().is_empty(), "the save error must be visible");
        assert!(app.prepare_orientation().is_none(), "no retry until the next touch ends");
        app.on_gesture(Gesture::Cancel(crate::geom::Point::default()));
        assert_eq!(app.prepare_orientation().map(|(o, _)| o), Some(Orientation::Landscape));
        assert!(app.prepare_orientation().is_none(), "a successful preparation consumes the request once");
    }

    #[test]
    fn late_wake_cleanup_rewrites_unchanged_pixels_and_cancels_on_resleep() {
        let mut app = book_app(false);
        app.frame();
        app.on_sleep();
        app.on_wake();
        app.frame();
        let due = app.wake_cleanup.unwrap();
        app.on_tick(due);
        assert_eq!(app.frame(), vec![Update { rect: Rect::new(0, 719, 600, 81), mode: RefreshMode::Ui }]);
        assert!(app.wake_cleanup.is_none());
        app.on_sleep();
        app.on_wake();
        app.on_sleep();
        app.schedule_wake_cleanup();
        assert!(app.deadline().is_none());
        assert!(app.wake_cleanup.is_none());
    }
    #[test]
    fn wake_cleanup_targets_the_panel_bottom() {
        for (orientation, strip) in [
            (Orientation::Portrait, Rect::new(0, 719, 600, 81)),
            (Orientation::Landscape, Rect::new(0, 0, 81, 600)),
            (Orientation::PortraitFlipped, Rect::new(0, 0, 600, 81)),
            (Orientation::LandscapeFlipped, Rect::new(719, 0, 81, 600)),
        ] {
            let (width, height) = orientation.screen_size(600, 800);
            let info = DeviceInfo { name: "test".into(), width, height, dpi: 150, color: crate::gfx::ColorMode::Gray8 };
            let mut app = App::new(
                &info,
                Theme::for_dpi(150),
                Box::new(BookScreen {
                    touches: Rc::new(Cell::new(0)),
                    backgrounds: Rc::new(Cell::new(0)),
                    saves: Rc::new(Cell::new(0)),
                    cover: false,
                }),
            );
            app.set_orientation(orientation);
            app.frame();
            app.on_sleep();
            app.on_wake();
            app.frame();
            app.on_tick(app.wake_cleanup.unwrap());
            assert_eq!(app.frame(), vec![Update { rect: strip, mode: RefreshMode::Ui }], "{orientation:?}");
        }
    }
    #[test]
    fn usb_is_modal_but_keeps_worker_results_and_saves_running() {
        let touches = Rc::new(Cell::new(0));
        let backgrounds = Rc::new(Cell::new(0));
        let saves = Rc::new(Cell::new(0));
        let info =
            DeviceInfo { name: "test".into(), width: 600, height: 800, dpi: 150, color: crate::gfx::ColorMode::Gray8 };
        let mut app = App::new(
            &info,
            Theme::for_dpi(150),
            Box::new(BookScreen {
                touches: touches.clone(),
                backgrounds: backgrounds.clone(),
                saves: saves.clone(),
                cover: false,
            }),
        );
        app.on_usb(true);
        app.on_background();
        app.frame();
        app.after_present();
        assert_eq!(backgrounds.get(), 1);
        assert_eq!(saves.get(), 1);
        let p = crate::geom::Point::new(300, 400);
        app.on_gesture(Gesture::Down(p));
        app.on_gesture(Gesture::Tap(p)); // outside the sheet: dismiss, no page turn
        assert_eq!(touches.get(), 0);
        assert!(app.usb_prompt.is_none());
        app.on_usb(true); // duplicates must not reopen a dismissed prompt
        assert!(app.usb_prompt.is_none());
        app.on_usb(false);
        app.on_sleep();
        app.on_usb(true);
        assert!(app.frame().is_empty());
        app.on_wake();
        assert!(app.usb_prompt.is_some());
        app.on_usb(false);
        assert!(app.usb_prompt.is_none());
        app.on_usb(true);
        let exit = crate::geom::Point::new(300, 800 - app.theme.mm(24.0) + app.theme.button_h / 2);
        app.on_gesture(Gesture::Down(exit));
        app.on_gesture(Gesture::Tap(exit));
        assert!(app.wants_exit());
        assert_eq!(touches.get(), 0);
    }
    #[test]
    fn idle_layout_runs_one_step_per_turn_and_redraws_only_visible_progress() {
        struct LayoutScreen {
            remaining: Rc<Cell<usize>>,
        }
        impl Screen for LayoutScreen {
            fn draw(&mut self, cx: &mut DrawCx) {
                cx.fill(Rect::new(0, 0, 20, 20), crate::ui::theme::INK);
            }
            fn on_gesture(&mut self, _: Gesture, _: &mut EventCx) -> Action {
                Action::None
            }
            fn has_idle_work(&self) -> bool {
                self.remaining.get() > 0
            }
            fn on_idle(&mut self, _: &mut TextRenderer) -> bool {
                self.remaining.set(self.remaining.get() - 1);
                self.remaining.get() == 0
            }
        }
        let remaining = Rc::new(Cell::new(3));
        let info =
            DeviceInfo { name: "test".into(), width: 600, height: 800, dpi: 150, color: crate::gfx::ColorMode::Gray8 };
        let mut app = App::new(&info, Theme::for_dpi(150), Box::new(LayoutScreen { remaining: remaining.clone() }));
        assert!(!app.frame().is_empty());
        assert_eq!(remaining.get(), 3, "present the initial frame before more layout");
        assert!(app.deadline().is_some());
        app.on_tick(Instant::now());
        assert_eq!(remaining.get(), 2);
        assert!(app.frame().is_empty(), "cache-only progress needs no drawing");
        app.needs_redraw = true;
        app.on_tick(Instant::now());
        assert_eq!(remaining.get(), 2, "a pending redraw (e.g. a page turn) is drawn before more layout");
        app.frame();
        assert!(!app.needs_redraw);
        app.on_sleep();
        assert!(app.deadline().is_none());
        app.on_tick(Instant::now());
        assert_eq!(remaining.get(), 2);
        app.on_wake();
        app.frame();
        app.on_tick(Instant::now());
        assert_eq!(remaining.get(), 1);
        app.frame();
        app.on_tick(Instant::now());
        assert_eq!(remaining.get(), 0);
        assert!(app.needs_redraw, "completion changes the page counter");
        // Wake's separate delayed repaint may still have a deadline.
        app.on_tick(Instant::now() + Duration::from_secs(2));
        assert!(app.deadline().is_none(), "finished layout stops waking the event loop");
    }

    struct TimedScreen {
        ticks: Rc<Cell<usize>>,
        backgrounds: Rc<Cell<usize>>,
        due: Instant,
    }
    impl Screen for TimedScreen {
        fn draw(&mut self, _: &mut DrawCx) {}
        fn on_gesture(&mut self, _: Gesture, _: &mut EventCx) -> Action {
            Action::None
        }
        fn deadline(&self) -> Option<Instant> {
            Some(self.due)
        }
        fn on_tick(&mut self, _: &mut EventCx) -> Action {
            self.ticks.set(self.ticks.get() + 1);
            Action::None
        }
        fn on_background(&mut self, cx: &mut EventCx) {
            self.backgrounds.set(self.backgrounds.get() + 1);
            cx.refresh(cx.screen, RefreshMode::Full);
        }
    }
    #[test]
    fn sleep_suspends_timers_and_worker_results_until_wake() {
        let ticks = Rc::new(Cell::new(0));
        let backgrounds = Rc::new(Cell::new(0));
        let info =
            DeviceInfo { name: "test".into(), width: 600, height: 800, dpi: 150, color: crate::gfx::ColorMode::Gray8 };
        let screen = TimedScreen { ticks: ticks.clone(), backgrounds: backgrounds.clone(), due: Instant::now() };
        let mut app = App::new(&info, Theme::for_dpi(150), Box::new(screen));
        app.on_sleep();
        assert!(app.deadline().is_none());
        app.on_tick(Instant::now());
        app.on_background();
        assert_eq!(ticks.get(), 0);
        assert_eq!(backgrounds.get(), 0);
        app.on_wake();
        app.on_tick(Instant::now());
        assert_eq!(ticks.get(), 1);
        assert_eq!(backgrounds.get(), 1);
        let updates = app.frame();
        assert_eq!(updates.len(), 1, "wake and layout completion share one full refresh");
        assert_eq!(updates[0].mode, RefreshMode::Full);
    }

    #[test]
    fn initial_frontlight_notifies_screen_once_without_overwriting_user_choice() {
        let backgrounds = Rc::new(Cell::new(0));
        let info =
            DeviceInfo { name: "test".into(), width: 600, height: 800, dpi: 150, color: crate::gfx::ColorMode::Gray8 };
        let screen = BookScreen {
            touches: Rc::new(Cell::new(0)),
            backgrounds: backgrounds.clone(),
            saves: Rc::new(Cell::new(0)),
            cover: false,
        };
        let mut app = App::new(&info, Theme::for_dpi(150), Box::new(screen));
        assert_eq!(app.frontlight, None);
        app.set_initial_frontlight(None);
        assert_eq!(app.frontlight, None);
        assert_eq!(backgrounds.get(), 0);
        let hw = Frontlight { brightness: 9, warmth: Some(4) };
        app.set_initial_frontlight(Some(hw));
        assert_eq!(app.frontlight, Some(hw));
        assert_eq!(backgrounds.get(), 1);
        // A later delivery must never overwrite an existing value.
        app.set_initial_frontlight(Some(Frontlight { brightness: 1, warmth: Some(0) }));
        assert_eq!(app.frontlight, Some(hw));
        assert_eq!(backgrounds.get(), 1);
    }

    #[test]
    fn swapping_turns_the_devices_own_buttons_but_not_remotes() -> anyhow::Result<()> {
        use KeyAction::{PageNext, PagePrev};
        struct Keys(Rc<std::cell::RefCell<Vec<KeyAction>>>);
        impl Screen for Keys {
            fn draw(&mut self, _: &mut DrawCx) {}
            fn on_gesture(&mut self, _: Gesture, _: &mut EventCx) -> Action {
                Action::None
            }
            fn on_key(&mut self, key: KeyAction, _: &mut EventCx) -> Action {
                self.0.borrow_mut().push(key);
                Action::None
            }
        }
        let mut d = drawer_app(false, false);
        let keys = Rc::new(std::cell::RefCell::new(Vec::new()));
        d.app.push_screen(Box::new(Keys(keys.clone())));
        for swap in [false, true] {
            d.store.save_settings(&crate::store::Settings { swap_page_buttons: swap, ..d.store.settings() })?;
            d.app.on_key(PageNext, true);
            d.app.on_key(PageNext, false);
        }
        assert_eq!(*keys.borrow(), [PageNext, PageNext, PagePrev, PageNext]);
        Ok(())
    }

    #[test]
    fn dark_refresh_action_queues_platform_update_and_flashes_only_when_dark() {
        struct VariantScreen(DarkRefresh);
        impl Screen for VariantScreen {
            fn draw(&mut self, _: &mut DrawCx) {}
            fn on_gesture(&mut self, g: Gesture, _: &mut EventCx) -> Action {
                if matches!(g, Gesture::Tap(_)) { Action::DarkRefresh(self.0) } else { Action::None }
            }
        }
        let info =
            DeviceInfo { name: "test".into(), width: 600, height: 800, dpi: 150, color: crate::gfx::ColorMode::Gray8 };
        let full = DarkRefresh { full_updates: true, ..DarkRefresh::default() };
        let mut app = App::new(&info, Theme::for_dpi(150), Box::new(VariantScreen(full)));
        app.frame();

        tap(&mut app, Point::new(100, 100));
        assert_eq!(app.dark_refresh_request(), Some(full));
        assert_eq!(app.dark_refresh_request(), None);
        assert!(app.frame().is_empty(), "light mode does not flash when switching dark refresh settings");

        app.set_dark(true);
        let driver = DarkRefresh { pictures: crate::platform::DarkPictures::Full, ..full };
        app.stack[0] = Box::new(VariantScreen(driver));
        tap(&mut app, Point::new(100, 100));
        assert_eq!(app.dark_refresh_request(), Some(driver));
        assert_eq!(app.frame(), vec![Update { rect: Rect::new(0, 0, 600, 800), mode: RefreshMode::Full }]);
    }
}
