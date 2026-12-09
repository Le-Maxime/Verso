//! The open drawer's state: building and placing it, and what changes it
//! apart from touches (settings, the frontlight, the network and the clock).

use super::*;

impl TopDrawer {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        t: &Theme,
        screen: Rect,
        orientation: Orientation,
        dark: bool,
        light: Option<Frontlight>,
        range: LightRange,
        net: NetState,
        tiles: Vec<Tile>,
        book: Option<TopDrawerBook>,
        now: Instant,
    ) -> Self {
        let mut drawer = Self {
            range,
            chosen: tiles,
            screen,
            orientation,
            dark,
            book,
            back: None,
            search: None,
            search_slot: Rect::default(),
            layout: DrawerLayout::new(t, screen, 0, 7, false, false),
            light: None,
            warmth: None,
            tiles: Vec::new(),
            rotation: RotationPanel::new(t, Rect::default(), orientation, None, L10n::default()),
            rotation_open: false,
            auto_rotate: None,
            page_animation: None,
            swap_page_buttons: None,
            sync: false,
            net,
            clock: None,
            clock_due: now,
            outside: false,
            l10n: L10n::default(),
            press_net: None,
            ssh_recheck: SshRecheck::new(now),
        };
        drawer.read_clock(now);
        if let Some(light) = light {
            drawer.make_sliders(light);
        }
        drawer.place(t);
        drawer
    }

    /// On devices with a motion sensor: auto-rotate's mode.
    pub fn with_auto_rotate(mut self, t: &Theme, auto_rotate: Option<AutoRotate>) -> Self {
        self.auto_rotate = auto_rotate;
        self.place(t);
        self
    }

    /// Where the display can: whether the page turn animation is on.
    pub fn with_page_animation(mut self, t: &Theme, page_animation: Option<bool>) -> Self {
        self.page_animation = page_animation;
        self.place(t);
        self
    }

    /// Puts the tile back after a failed save.
    pub fn set_page_animation(&mut self, on: bool) {
        if self.page_animation.is_some() {
            self.page_animation = Some(on);
        }
    }

    /// With page buttons: whether they are swapped.
    pub fn with_swap_page_buttons(mut self, t: &Theme, swapped: Option<bool>) -> Self {
        self.swap_page_buttons = swapped;
        self.place(t);
        self
    }

    /// Sets the locale used to lay out and label controls.
    pub fn with_l10n(mut self, t: &Theme, l10n: L10n) -> Self {
        self.l10n = l10n;
        self.place(t);
        self
    }

    /// Shows the Sync tile: progress sync isn't Off.
    pub fn with_sync(mut self, t: &Theme, sync: bool) -> Self {
        self.sync = sync;
        self.place(t);
        self
    }

    /// Puts the tile back after a failed save.
    pub fn set_swap_page_buttons(&mut self, on: bool) {
        if self.swap_page_buttons.is_some() {
            self.swap_page_buttons = Some(on);
        }
    }

    /// Puts the choice back after a failed save.
    pub fn set_auto_rotate(&mut self, mode: AutoRotate) {
        if self.auto_rotate.is_some() {
            self.auto_rotate = Some(mode);
            if let Some((modes, _)) = &mut self.rotation.auto {
                modes.selected = AutoRotate::ALL.iter().position(|&m| m == mode).unwrap_or(0);
            }
        }
    }

    /// The Auto-rotate mode's segment, while the panel is open.
    #[cfg(test)]
    pub fn auto_rotate_choice(&self, mode: AutoRotate) -> Option<Rect> {
        let i = AutoRotate::ALL.iter().position(|&m| m == mode)?;
        let (modes, _) = self.rotation.auto.as_ref().filter(|_| self.rotation_open)?;
        modes.segments().nth(i)
    }

    /// The visible panel.
    pub fn rect(&self) -> Rect {
        self.layout.panel
    }

    pub fn net(&self) -> &NetState {
        &self.net
    }

    /// Snapshot of visible control state that `on_gesture` can change without
    /// emitting an event (pressed header buttons or non-pending tiles, and
    /// the rotation panel: open, its back arrow or an arrow pressed).
    pub(crate) fn visual_state(&self) -> (bool, bool, u32, Option<(bool, Option<Edge>)>) {
        let back = self.back.as_ref().is_some_and(IconButton::is_pressed);
        let search = self.search.as_ref().is_some_and(IconButton::is_pressed);
        let mut tiles = 0u32;
        for (i, (tile, press)) in self.tiles.iter().enumerate() {
            if press.is_down() && self.tile_view(*tile, self.l10n).0 != TileState::Pending {
                tiles |= 1 << i;
            }
        }
        let r = &self.rotation;
        let rotation = self.rotation_open.then(|| (r.back.is_pressed(), r.picker.pressed()));
        (back, search, tiles, rotation)
    }

    #[cfg(test)]
    pub fn rotation_arrow(&self, edge: Edge) -> Option<Rect> {
        self.rotation_open.then(|| self.rotation.picker.arrow_rect(edge))
    }

    #[cfg(test)]
    pub fn rotation_back(&self) -> Option<Rect> {
        self.rotation_open.then(|| self.rotation.back.rect())
    }

    #[cfg(test)]
    pub fn layout(&self) -> &DrawerLayout {
        &self.layout
    }

    #[cfg(test)]
    pub fn back_rect(&self) -> Option<Rect> {
        self.back.as_ref().map(IconButton::rect)
    }

    #[cfg(test)]
    pub fn search_rect(&self) -> Option<Rect> {
        self.search.as_ref().map(IconButton::rect)
    }

    /// The saved tiles in their order, without those the device can't use
    /// (Bluetooth until a reading finds it), as `shown_tiles`.
    pub fn tile_kinds(&self) -> Vec<Tile> {
        let support = TileSupport {
            bluetooth: self.net.bluetooth.is_some(),
            page_animation: self.page_animation.is_some(),
            page_buttons: self.swap_page_buttons.is_some(),
            sync: self.sync,
        };
        shown_tiles(&self.chosen, support)
    }

    /// One step per powerd step, like the Kindle's own sliders.
    fn make_sliders(&mut self, light: Frontlight) {
        let (b, w) = (self.range.brightness as f32, self.range.warmth as f32);
        self.light = Some(Slider::new(0.0, b, 1.0, (light.brightness as f32).min(b)));
        self.warmth = light.warmth.map(|v| Slider::new(0.0, w, 1.0, (v as f32).min(w)));
    }

    pub(super) fn book_narrow(&self, t: &Theme) -> bool {
        self.screen.w < t.mm(100.0)
    }

    pub(super) fn place(&mut self, t: &Theme) {
        let kinds = self.tile_kinds();
        let sliders = usize::from(self.light.is_some()) + usize::from(self.warmth.is_some());
        let in_book = self.book.is_some();
        let ssh_note = in_book && self.net.ssh.running;
        self.layout = DrawerLayout::new(t, self.screen, sliders, kinds.len(), in_book, ssh_note);
        if in_book {
            let s = self.layout.status;
            let mut back = IconButton::new(Icon::ArrowLeft);
            back.place_at(Point::new(self.screen.x + t.margin + t.target / 2 - t.mm(2.0), s.center().y), t);
            let bat_w = t.mm(13.0);
            let search_right = if self.book_narrow(t) {
                s.right() - bat_w - t.mm(1.0)
            } else {
                s.right() - bat_w - t.mm(2.2) - t.mm(8.5) - t.mm(0.5)
            };
            let mut search = IconButton::new(Icon::Search);
            search.place_at(Point::new(search_right - t.target / 2, s.center().y), t);
            self.back = Some(back);
            self.search_slot = search.rect();
            self.search = self.book.as_ref().is_some_and(|b| b.searchable).then_some(search);
        } else {
            self.back = None;
            self.search = None;
        }
        self.tiles = kinds.into_iter().map(|k| (k, Press::default())).collect();
        let need = RotationPanel::height(t, self.auto_rotate.is_some());
        self.layout.rotation.h = self.layout.rotation.h.max(need);
        self.layout.show_rotation(self.rotation_open, self.screen);
        self.rotation = RotationPanel::new(t, self.layout.rotation, self.orientation, self.auto_rotate, self.l10n);
        let wide = self.screen.w > self.screen.h;
        let rows = self.layout.sliders.clone();
        for (slider, row) in [&mut self.light, &mut self.warmth].into_iter().zip(rows) {
            if let Some(s) = slider {
                s.place(row_parts(t, row, wide).slider, t);
            }
        }
    }

    /// Adds the light controls if the drawer opened before the startup
    /// frontlight reading arrived. True if the drawer changed.
    pub fn set_frontlight(&mut self, t: &Theme, light: Frontlight) -> bool {
        if self.light.is_some() {
            return false;
        }
        self.make_sliders(light);
        self.place(t);
        true
    }

    /// New Wi-Fi/SSH state from the worker.
    pub fn set_net(&mut self, t: &Theme, net: NetState, now: Instant) {
        let finished = net.finished != self.net.finished;
        let before = self.tile_kinds();
        let had_note = self.layout.ssh_note.is_some();
        self.net = net;
        let wants_note = self.book.is_some() && self.net.ssh.running;
        if self.tile_kinds() != before || wants_note != had_note {
            self.place(t);
        }
        if finished {
            // A switch just finished: Wi-Fi may still be connecting.
            self.ssh_recheck.reset(now);
        }
    }

    fn read_clock(&mut self, now: Instant) {
        self.clock = crate::clock::LocalTime::now().map(|t| t.h24());
        let unix = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        self.clock_due = now + Duration::from_secs(60 - unix % 60);
    }

    /// The next minute (for the clock), or the next SSH re-read.
    pub fn deadline(&self) -> Option<Instant> {
        Some(self.ssh_recheck.due(&self.net).map_or(self.clock_due, |d| d.min(self.clock_due)))
    }

    /// Updates the clock and re-reads an incomplete SSH status when due.
    /// True if anything visible changed.
    pub fn on_tick(&mut self, now: Instant, worker: &DrawerWorker) -> bool {
        let mut changed = false;
        if now >= self.clock_due {
            let before = self.clock.clone();
            self.read_clock(now);
            changed |= self.clock != before;
        }
        if self.ssh_recheck.take_due(now, &self.net) {
            let ssh = worker.read_ssh();
            if ssh != self.net.ssh {
                self.net.ssh = ssh;
                changed = true;
            }
        }
        changed
    }
}
