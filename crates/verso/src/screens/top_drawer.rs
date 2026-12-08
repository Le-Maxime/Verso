//! The Top Drawer: quick settings pulled down from the top edge over Home,
//! Library and the reader.
//!
//! The app owns the drawer (`App`), drawn above the screen stack and below
//! its prompts and toasts. It shows the clock, battery, Light and Warmth, and
//! a grid of up to 8 tiles the reader chooses in Settings → Display → Interface →
//! Top Drawer (`Settings::drawer_tiles`, read each time the drawer opens),
//! Settings always last. A Bluetooth tile shows
//! once a reading finds the device has it, a Page turn animation tile
//! where the display can animate, and a Swap page buttons tile on Kindles
//! with page buttons; a Sync tile while progress sync isn't Off
//! (`TileSupport`). The Orientation tile swaps the
//! grid for the rotation panel (`RotationPicker`) in place, growing the drawer only where the tiles are
//! shorter than the picker; on devices with a motion sensor a row below
//! the picker chooses Auto-rotate's mode, and the tile reads Locked, Auto,
//! Portrait or Landscape. Wi-Fi and SSH switch on [`DrawerWorker`]'s thread, so
//! opening the drawer or tapping a tile never waits on `lipc` or the mDNS
//! responder. Bluetooth switches on a thread of its own: it can take tens of
//! seconds, and mustn't hold up the others.

use crate::lock::MutexExt;
use std::borrow::Cow;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::geom::{Point, Rect};
use crate::gfx::{HAlign, Icon, Weight};
use crate::platform::{Edge, Frontlight, LightRange, Orientation, RefreshMode, Waker, bluetooth, ssh, wifi};
use crate::screens::TopDrawerBook;
use crate::store::{AutoRotate, MAX_DRAWER_TILES};
use crate::ui::gesture::{Direction, Gesture};
use crate::ui::theme::{FILL, INK, INK_FILL, INK2, LINE, PAPER, Theme};
use crate::ui::widget::{DrawCx, Press, PressEvent};
use crate::ui::widgets::{IconButton, RotationPicker, Segmented, Slider, rotation_picker};

/// While the server runs and Wi-Fi is on but the SSH address or name isn't
/// there yet (Wi-Fi still connecting), the status is read again this often,
/// for this long. Shared by the Top Drawer and Settings → Wi-Fi & transfer.
pub const SSH_RECHECK: Duration = Duration::from_secs(2);
pub const SSH_RECHECK_FOR: Duration = Duration::from_secs(90);

/// State machine for re-reading an incomplete SSH status (running with Wi-Fi
/// on, no switch pending, and missing address or hostname), plus a one-shot
/// re-read after sleep.
#[derive(Clone, Debug)]
pub struct SshRecheck {
    read_at: Instant,
    until: Instant,
    on_wake: bool,
}

impl SshRecheck {
    pub fn new(now: Instant) -> Self {
        Self { read_at: now, until: now + SSH_RECHECK_FOR, on_wake: false }
    }

    /// Starts a fresh recheck window from `now` (after opening, a switch, or
    /// Wi-Fi changing).
    pub fn reset(&mut self, now: Instant) {
        self.read_at = now;
        self.until = now + SSH_RECHECK_FOR;
    }

    /// Marks that the device slept, so the next tick re-reads immediately
    /// and starts a fresh window.
    pub fn on_sleep(&mut self) {
        self.on_wake = true;
    }

    /// True while SSH is running with Wi-Fi on, no switch is pending, and
    /// either the address or hostname is still missing.
    pub fn incomplete(net: &NetState) -> bool {
        net.ssh.running
            && net.ssh_pending.is_none()
            && net.wifi == Some(true)
            && (net.ssh.address.is_none() || net.ssh.hostname.is_none())
    }

    /// Still re-reading an incomplete status (within the recheck window).
    pub fn active(&self, net: &NetState) -> bool {
        Self::incomplete(net) && self.read_at < self.until
    }

    /// When the next re-read is due, if any.
    pub fn due(&self, net: &NetState) -> Option<Instant> {
        if self.on_wake {
            return Some(self.read_at);
        }
        self.active(net).then(|| (self.read_at + SSH_RECHECK).min(self.until))
    }

    /// If a re-read is due at `now`, advances the state and returns true.
    pub fn take_due(&mut self, now: Instant, net: &NetState) -> bool {
        if std::mem::take(&mut self.on_wake) {
            self.reset(now);
            return true;
        }
        if self.due(net).is_some_and(|d| now >= d) {
            self.read_at = now;
            return true;
        }
        false
    }
}
/// A landscape row of tiles narrower than this wraps into two balanced rows.
const MIN_ROW_TILE_MM: f32 = 17.0;
/// Sub-labels on an "on" (black) tile.
const ON_SUB: u8 = 0xdd;

/// A quick-settings tile. Saved by name in `Settings::drawer_tiles`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tile {
    Wifi,
    Bluetooth,
    Ssh,
    DarkMode,
    Orientation,
    Refresh,
    Transfer,
    Settings,
    Sleep,
    Exit,
    Report,
    PageAnimation,
    SwapPageButtons,
    Sync,
}

/// The tiles only some Kindles can show: Bluetooth once a reading finds
/// it, Page turn animation where the display can (`Store::has_page_animation`),
/// Swap page buttons where there are some (`Store::has_page_buttons`),
/// and Sync while progress sync isn't Off.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TileSupport {
    pub bluetooth: bool,
    pub page_animation: bool,
    pub page_buttons: bool,
    pub sync: bool,
}

impl TileSupport {
    /// Whether this device shows `tile`.
    pub fn has(self, tile: Tile) -> bool {
        match tile {
            Tile::Bluetooth => self.bluetooth,
            Tile::PageAnimation => self.page_animation,
            Tile::SwapPageButtons => self.page_buttons,
            Tile::Sync => self.sync,
            _ => true,
        }
    }
}

/// The saved tiles (`Settings::drawer_tiles`) the drawer shows, in order:
/// those the device can't show left out. A saved list can hold more than
/// fit when it has tiles only some Kindles show (`store::fix_drawer_tiles`):
/// the last ones before Settings give way.
pub fn shown_tiles(saved: &[Tile], support: TileSupport) -> Vec<Tile> {
    let mut shown: Vec<Tile> = saved.iter().copied().filter(|&k| support.has(k)).collect();
    if shown.len() > MAX_DRAWER_TILES {
        shown.drain(MAX_DRAWER_TILES - 1..shown.len() - 1);
    }
    shown
}

impl Tile {
    /// Every tile, in the order the Top Drawer editor lists those not shown.
    pub const ALL: [Tile; 14] = [
        Tile::Wifi,
        Tile::Bluetooth,
        Tile::Ssh,
        Tile::DarkMode,
        Tile::Orientation,
        Tile::Refresh,
        Tile::PageAnimation,
        Tile::SwapPageButtons,
        Tile::Sync,
        Tile::Transfer,
        Tile::Sleep,
        Tile::Exit,
        Tile::Report,
        Tile::Settings,
    ];

    /// Its name in the Top Drawer editor.
    pub fn name(self) -> &'static str {
        match self {
            Tile::Wifi => "Wi-Fi",
            Tile::Bluetooth => "Bluetooth",
            Tile::Ssh => "SSH",
            Tile::DarkMode => "Dark mode",
            Tile::Orientation => "Orientation",
            Tile::Refresh => "Refresh",
            Tile::Transfer => "Wi-Fi transfer",
            Tile::Settings => "Settings",
            Tile::Sleep => "Sleep",
            Tile::Exit => "Exit",
            Tile::Report => "Report",
            Tile::PageAnimation => "Page turn animation",
            Tile::SwapPageButtons => "Swap page buttons",
            Tile::Sync => "Progress sync",
        }
    }

    /// Its picture (Orientation's turns with the screen in the drawer).
    pub fn icon(self) -> Icon {
        match self {
            Tile::Wifi => Icon::Wifi,
            Tile::Bluetooth => Icon::Bluetooth,
            Tile::Ssh => Icon::Terminal,
            Tile::DarkMode => Icon::Moon,
            Tile::Orientation => Icon::Portrait,
            Tile::Refresh => Icon::Refresh,
            Tile::Transfer => Icon::Transfer,
            Tile::Settings => Icon::Settings,
            Tile::Sleep => Icon::Power,
            Tile::Exit => Icon::Exit,
            Tile::Report => Icon::Report,
            Tile::PageAnimation => Icon::BookOpen,
            Tile::SwapPageButtons => Icon::Sort,
            Tile::Sync => Icon::Sync,
        }
    }
}

/// How a tile looks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TileState {
    /// White, black outline: off, or an action.
    Off,
    /// Solid black: Wi-Fi or Bluetooth on, SSH running, Dark mode, Page
    /// turn animation or Swap page buttons on.
    On,
    /// Light gray with a dashed outline: switching; taps are ignored.
    Pending,
}

/// What a touch on the drawer asks the app to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DrawerEvent {
    Close,
    /// Close the open book and return to Home/Library.
    CloseBook,
    /// Open in-book search.
    Search,
    /// Light or warmth moved: set the frontlight.
    Light(Frontlight),
    /// Turn Wi-Fi on or off.
    Wifi(bool),
    /// Turn Bluetooth on or off.
    Bluetooth(bool),
    /// Read the Wi-Fi state again (it couldn't be read).
    Probe,
    /// Start or stop the SSH server.
    Ssh(bool),
    /// Switch dark mode on or off.
    DarkMode(bool),
    /// Switch the page turn animation on or off.
    PageAnimation(bool),
    /// Swap the page buttons or put them back.
    SwapPageButtons(bool),
    /// Progress sync's *Sync now*.
    Sync,
    /// Turn the screen.
    Orientation(Orientation),
    /// The rotation panel's Auto-rotate choice.
    AutoRotate(AutoRotate),
    /// Flash the whole screen to clear ghosting.
    Refresh,
    /// Open Wi-Fi transfer.
    Transfer,
    /// Open Settings.
    Settings,
    /// Put the Kindle to sleep, as the power button does.
    Sleep,
    /// Leave Verso for the Kindle's home.
    Exit,
    /// Save a problem report.
    Report,
}

/// Where everything in the drawer goes, from the screen size alone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DrawerLayout {
    /// The visible panel, flush with the top, left and right edges.
    pub panel: Rect,
    /// Status strip (Home/Library) or book header (in a book).
    pub status: Rect,
    /// Compact SSH address line below the book header while SSH runs.
    pub ssh_note: Option<Rect>,
    /// Top edges of the hairlines below the status strip and the sliders.
    pub dividers: Vec<i32>,
    /// Whole slider rows (icon, label, slider, value): Light, then Warmth.
    pub sliders: Vec<Rect>,
    pub tiles: Vec<Rect>,
    /// Where the rotation panel replaces the tiles: their area, made tall
    /// enough for the picker (`show_rotation` makes room for it).
    pub rotation: Rect,
    /// The pill above the bottom edge.
    pub handle: Rect,
    /// How far `show_rotation` moved the handle down.
    shifted: i32,
}

impl DrawerLayout {
    /// `sliders`: 0 (no frontlight reading), 1 (light) or 2 (light and
    /// warmth). `tiles`: 1 to 8 (balanced, 4 + 3 say, when wrapped).
    /// `book`: in-book header instead of the Home/Library status strip.
    pub fn new(t: &Theme, screen: Rect, sliders: usize, tiles: usize, book: bool, ssh_note: bool) -> Self {
        let wide = screen.w > screen.h;
        let m = t.margin;
        let content_w = screen.w - 2 * m;
        let (status, ssh_rect, div0, after_div0) = if book {
            let pad = t.mm(0.35);
            let head_h = t.mm(if wide { 9.5 } else { 11.2 });
            let status = Rect::new(screen.x + m, screen.y + pad, content_w, head_h);
            if ssh_note {
                let note = Rect::new(screen.x + m, status.bottom(), content_w, t.mm(4.2));
                (status, Some(note), note.bottom() + t.mm(0.6), t.mm(if wide { 1.4 } else { 1.7 }))
            } else {
                (status, None, status.bottom(), t.mm(if wide { 1.4 } else { 1.7 }))
            }
        } else {
            let pad = t.mm(if wide { 1.5 } else { 1.7 });
            let status = Rect::new(screen.x + m, screen.y + pad, content_w, t.mm(6.4));
            (status, None, status.bottom() + t.mm(0.35), t.mm(if wide { 1.5 } else { 1.9 }))
        };
        let mut dividers = vec![div0];
        let mut y = dividers[0] + t.hairline + after_div0;
        let row_h = t.mm(if wide { 6.6 } else { 7.1 });
        let mut rows = Vec::new();
        if sliders > 0 {
            if wide && sliders == 2 {
                // Side by side, so the drawer stays short in landscape.
                let gap = t.mm(4.7);
                let w = (content_w - gap) / 2;
                rows.push(Rect::new(status.x, y, w, row_h));
                rows.push(Rect::new(status.right() - w, y, w, row_h));
                y += row_h;
            } else {
                for i in 0..sliders {
                    if i > 0 {
                        y += t.mm(1.2);
                    }
                    rows.push(Rect::new(status.x, y, content_w, row_h));
                    y += row_h;
                }
            }
            y += t.mm(1.5);
            dividers.push(y);
            y += t.hairline;
        }
        y += t.mm(if wide { 1.7 } else { 2.0 });
        let tiles_top = y;
        let tile_h = t.mm(13.4);
        let per_row = tile_columns(t, content_w, tiles);
        let mut rects = Vec::with_capacity(tiles);
        let mut left = tiles;
        while left > 0 {
            let n = left.min(per_row);
            let gap = t.mm(if n >= 4 { 1.5 } else { 2.0 });
            // Equal tiles with exact gaps; rounding goes into the tiles.
            let span = content_w + gap;
            for i in 0..n as i32 {
                let x0 = status.x + span * i / n as i32;
                let x1 = status.x + span * (i + 1) / n as i32 - gap;
                rects.push(Rect::new(x0, y, x1 - x0, tile_h));
            }
            left -= n;
            y += tile_h;
            if left > 0 {
                y += t.mm(2.0);
            }
        }
        let rotation = Rect::new(status.x, tiles_top, content_w, (y - tiles_top).max(RotationPicker::size(t).1));
        y += t.mm(if wide { 1.9 } else { 2.2 });
        let handle_w = t.mm(12.2);
        let handle = Rect::new(screen.x + (screen.w - handle_w) / 2, y, handle_w, t.mm(0.8).max(2));
        let bottom = handle.bottom() + t.mm(if wide { 1.7 } else { 2.0 });
        Self {
            panel: Rect::new(screen.x, screen.y, screen.w, (bottom - screen.y).min(screen.h)),
            status,
            ssh_note: ssh_rect,
            dividers,
            sliders: rows,
            tiles: rects,
            rotation,
            handle,
            shifted: 0,
        }
    }

    /// Moves the handle and the bottom edge down (`open`) or back up, by how
    /// much the rotation panel is taller than the tiles (a single row; two
    /// rows have room).
    pub fn show_rotation(&mut self, open: bool, screen: Rect) {
        let tiles_bottom = self.tiles.iter().map(|r| r.bottom()).max().unwrap_or(self.rotation.y);
        let want = if open { (self.rotation.bottom() - tiles_bottom).max(0) } else { 0 };
        let delta = want - self.shifted;
        self.shifted = want;
        self.handle.y += delta;
        self.panel.h = (self.panel.h + delta).min(screen.bottom() - self.panel.y);
    }
}

/// The rotation panel, in place of the tiles while open: a back arrow and
/// title, the hint below them, and the picker. With a motion sensor, a row
/// across the bottom has the Auto-rotate label and its four modes.
struct RotationPanel {
    back: IconButton,
    title: Rect,
    hint: Rect,
    picker: RotationPicker,
    /// The modes and their label, on devices with the sensor.
    auto: Option<(Segmented, Rect)>,
}

impl RotationPanel {
    /// The height it needs: the picker, and the Auto-rotate row below it.
    fn height(t: &Theme, auto: bool) -> i32 {
        let picker = RotationPicker::size(t).1;
        if auto { picker + t.mm(2.0) + t.target } else { picker }
    }

    fn new(t: &Theme, area: Rect, orientation: Orientation, auto_rotate: Option<AutoRotate>) -> Self {
        let (w, h) = RotationPicker::size(t);
        let row_h = if auto_rotate.is_some() { t.mm(2.0) + t.target } else { 0 };
        let mut picker = RotationPicker::new(orientation);
        picker.place(Point::new(area.x + (area.w - w) / 2, area.y + (area.h - row_h - h) / 2), t);
        let mut back = IconButton::new(Icon::ArrowLeft);
        back.place_at(Point::new(area.x + t.target / 2 - t.mm(2.0), area.y + t.target / 2), t);
        let text_right = picker.rect().x - t.mm(2.0);
        let title_x = area.x + t.target - t.mm(1.0);
        let title = Rect::new(title_x, area.y, text_right - title_x, t.target);
        let hint = Rect::new(area.x, title.bottom() + t.mm(1.0), text_right - area.x, 0);
        let auto = auto_rotate.map(|mode| {
            let y = area.bottom() - t.target;
            let label = Rect::new(area.x, y, t.mm(24.0).min(area.w / 3), t.target);
            let x = label.right() + t.mm(2.0);
            let selected = AutoRotate::ALL.iter().position(|&m| m == mode).unwrap_or(0);
            let labels = AutoRotate::ALL.map(AutoRotate::label);
            let mut modes = Segmented::texts(&labels, selected).proportional();
            modes.place(Rect::new(x, y, area.right() - x, t.target));
            (modes, label)
        });
        Self { back, title, hint, picker, auto }
    }
}

/// Tiles per row: one row when the tiles stay wide enough (6.8"+ landscape,
/// and 10.2" portrait), otherwise two balanced rows (7 = 4 + 3).
fn tile_columns(t: &Theme, content_w: i32, tiles: usize) -> usize {
    if tiles <= 3 {
        return tiles.max(1);
    }
    let gap = t.mm(if tiles >= 4 { 1.5 } else { 2.0 });
    let w = (content_w - gap * (tiles as i32 - 1)) / tiles as i32;
    if w >= t.mm(MIN_ROW_TILE_MM) { tiles } else { tiles.div_ceil(2) }
}

/// The parts of one slider row.
struct RowParts {
    icon: Rect,
    label: Rect,
    slider: Rect,
    value: Rect,
}

fn row_parts(t: &Theme, row: Rect, wide: bool) -> RowParts {
    let gap = t.mm(if wide { 1.0 } else { 1.2 });
    let icon = Rect::new(row.x, row.y, t.mm(3.7), row.h);
    let label = Rect::new(icon.right() + gap, row.y, t.mm(if wide { 11.5 } else { 12.4 }), row.h);
    let value_w = t.mm(if wide { 4.7 } else { 5.2 });
    let value = Rect::new(row.right() - value_w, row.y, value_w, row.h);
    let x = label.right() + gap;
    let h = t.mm(6.0);
    let slider = Rect::new(x, row.center().y - h / 2, value.x - gap - x, h);
    RowParts { icon, label, slider, value }
}

/// Wi-Fi, Bluetooth and SSH as the drawer shows them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetState {
    /// Whether Wi-Fi is on. None until the first reading arrives, or when it
    /// couldn't be read.
    pub wifi: Option<bool>,
    /// A Wi-Fi reading is on its way ("Checking…" until the first one).
    pub probing: bool,
    /// Turning Wi-Fi on (true) or off.
    pub wifi_pending: Option<bool>,
    /// Automatic Wi-Fi mode, and whether the reader's manual hold is on in it.
    pub wifi_auto: bool,
    pub wifi_manual: bool,
    /// Whether Bluetooth is on. None until a reading succeeds, so for good on
    /// a device without it.
    pub bluetooth: Option<bool>,
    /// Turning Bluetooth on (true) or off.
    pub bluetooth_pending: Option<bool>,
    pub ssh: ssh::Status,
    /// Starting (true) or stopping the SSH server.
    pub ssh_pending: Option<bool>,
    /// Counts finished switches and readings.
    pub finished: u64,
}

/// What the worker calls: the device, or a fake in tests. Wi-Fi goes
/// through the `wifi::Keeper`.
pub trait NetOps: Send + Sync {
    fn bluetooth_enabled(&self) -> Option<bool>;
    fn set_bluetooth(&self, on: bool) -> anyhow::Result<()>;
    fn ssh_status(&self) -> ssh::Status;
    fn ssh_start(&self, hostname: &str) -> anyhow::Result<()>;
    fn ssh_stop(&self) -> anyhow::Result<()>;
}

/// The real Wi-Fi and SSH controls.
pub struct DeviceNet;

impl NetOps for DeviceNet {
    fn bluetooth_enabled(&self) -> Option<bool> {
        bluetooth::enabled()
    }
    fn set_bluetooth(&self, on: bool) -> anyhow::Result<()> {
        bluetooth::set_enabled(on)
    }
    fn ssh_status(&self) -> ssh::Status {
        ssh::status()
    }
    fn ssh_start(&self, hostname: &str) -> anyhow::Result<()> {
        ssh::start(hostname)
    }
    fn ssh_stop(&self) -> anyhow::Result<()> {
        ssh::stop()
    }
}

enum Job {
    Probe,
    /// Turns Wi-Fi off by hand with Automatic mode off, stopping SSH first.
    WifiOff,
    Ssh {
        on: bool,
        hostname: String,
    },
}

struct Shared {
    state: NetState,
    /// Failures to show as toasts.
    errors: Vec<&'static str>,
}

struct WorkerThread {
    tx: mpsc::Sender<Job>,
    join: JoinHandle<()>,
}

/// Reads Bluetooth and switches SSH on one background thread, one job at a
/// time, so quick taps or closing the drawer or Wi-Fi page mid-switch can't
/// race. Wi-Fi switches go to the keeper, after stopping SSH on this thread
/// where that comes first. Owned by the app (shared by the Top Drawer and
/// Settings → Wi-Fi & transfer), so a switch carries on and its result is kept
/// after either screen closes. The thread starts with the first job.
pub struct DrawerWorker {
    ops: Arc<dyn NetOps>,
    wifi: Arc<wifi::Keeper>,
    shared: Arc<Mutex<Shared>>,
    waker: Waker,
    worker: Mutex<Option<WorkerThread>>,
}

impl DrawerWorker {
    pub fn new(ops: Arc<dyn NetOps>, wifi: Arc<wifi::Keeper>, waker: Waker) -> Self {
        // A pidfile and getifaddrs: no subprocess, fine on the UI thread.
        let ssh = ops.ssh_status();
        let state = NetState {
            wifi: None,
            probing: false,
            wifi_pending: None,
            wifi_auto: false,
            wifi_manual: false,
            bluetooth: None,
            bluetooth_pending: None,
            ssh,
            ssh_pending: None,
            finished: 0,
        };
        let shared = Arc::new(Mutex::new(Shared { state, errors: Vec::new() }));
        Self { ops, wifi, shared, waker, worker: Mutex::new(None) }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Shared> {
        self.shared.lock_unpoisoned()
    }

    /// The worker's state, with Wi-Fi as the keeper has it.
    pub fn state(&self) -> NetState {
        let wifi = self.wifi.status();
        let mut state = self.lock().state.clone();
        state.wifi = wifi.enabled();
        state.wifi_pending = state.wifi_pending.or(wifi.pending);
        state.probing |= wifi.state.is_none() && wifi.reading;
        (state.wifi_auto, state.wifi_manual) = (wifi.auto, wifi.manual);
        state
    }

    /// Failures since the last call, to show as toasts.
    pub fn take_errors(&self) -> Vec<&'static str> {
        let mut errors = std::mem::take(&mut self.lock().errors);
        errors.extend(self.wifi.take_errors());
        errors
    }

    /// A reading or switch is on its way.
    pub fn busy(&self) -> bool {
        // As `state()` has it, without cloning the state every loop turn.
        let wifi = self.wifi.status();
        let shared = self.lock();
        let s = &shared.state;
        s.probing
            || (wifi.state.is_none() && wifi.reading)
            || s.wifi_pending.or(wifi.pending).is_some()
            || s.bluetooth_pending.is_some()
            || s.ssh_pending.is_some()
    }

    /// Reads the SSH status now, on this thread (cheap: no subprocess).
    pub fn read_ssh(&self) -> ssh::Status {
        let status = self.ops.ssh_status();
        let mut shared = self.lock();
        if shared.state.ssh_pending.is_none() && shared.state.wifi_pending.is_none() {
            shared.state.ssh = status.clone();
        }
        status
    }

    /// Reads Wi-Fi and Bluetooth in the background, unless a reading or switch is coming.
    pub fn probe(&self) {
        self.wifi.refresh();
        {
            let mut shared = self.lock();
            let s = &mut shared.state;
            if s.probing || s.wifi_pending.is_some() {
                return;
            }
            s.probing = true;
        }
        self.send(Job::Probe);
    }

    /// Turns Wi-Fi on or off in the background (stopping SSH first when
    /// turning it off with Automatic mode off). False if a Wi-Fi switch is
    /// already running.
    pub fn set_wifi(&self, on: bool) -> bool {
        if self.state().wifi_pending.is_some() {
            return false;
        }
        if on || self.wifi.auto() {
            self.wifi.set_manual(on);
            return true;
        }
        self.lock().state.wifi_pending = Some(false);
        self.send(Job::WifiOff);
        true
    }

    /// Turns Bluetooth on or off on a thread of its own. While turning off,
    /// which already shows as off, it can be turned back on: the thread sends
    /// that once the firmware is off. False if another switch is running.
    /// Nobody joins the thread, so quitting before then leaves Bluetooth off.
    pub fn set_bluetooth(&self, on: bool) -> bool {
        {
            let mut shared = self.lock();
            let pending = &mut shared.state.bluetooth_pending;
            match *pending {
                None => *pending = Some(on),
                // The running thread picks it up.
                Some(false) if on => {
                    *pending = Some(true);
                    return true;
                }
                Some(_) => return false,
            }
        }
        let (ops, shared, waker) = (self.ops.clone(), self.shared.clone(), self.waker.clone());
        let spawned = std::thread::Builder::new()
            .name("verso-bluetooth".into())
            .spawn(move || switch_bluetooth(&*ops, &shared, &waker, on));
        if let Err(e) = spawned {
            log::error!("starting the Bluetooth thread: {e:#}");
            let mut shared = self.lock();
            shared.state.bluetooth_pending = None;
            shared.errors.push("Couldn't switch Bluetooth");
        }
        true
    }

    /// Starts (as `hostname`) or stops the SSH server in the background.
    /// False if an SSH switch is already running.
    pub fn set_ssh(&self, on: bool, hostname: String) -> bool {
        {
            let mut shared = self.lock();
            if shared.state.ssh_pending.is_some() {
                return false;
            }
            shared.state.ssh_pending = Some(on);
        }
        self.send(Job::Ssh { on, hostname });
        true
    }

    fn send(&self, job: Job) {
        let mut guard = self.worker.lock_unpoisoned();
        if guard.is_none() {
            let (tx, rx) = mpsc::channel();
            let (ops, wifi, shared, waker) =
                (self.ops.clone(), self.wifi.clone(), self.shared.clone(), self.waker.clone());
            let spawned = std::thread::Builder::new()
                .name("verso-net".into())
                .spawn(move || run_jobs(&*ops, &wifi, &shared, &waker, rx));
            match spawned {
                Ok(join) => *guard = Some(WorkerThread { tx, join }),
                Err(e) => {
                    log::error!("starting the SSH thread: {e:#}");
                    let mut shared = self.lock();
                    let s = &mut shared.state;
                    (s.probing, s.wifi_pending, s.ssh_pending) = (false, None, None);
                    shared.errors.push("Couldn't switch Wi-Fi or SSH");
                    return;
                }
            }
        }
        if let Some(worker) = guard.as_ref() {
            let _ = worker.tx.send(job);
        }
    }
}

impl Drop for DrawerWorker {
    /// Lets a switch in progress finish (a few seconds at most), so SSH is
    /// never left half-switched when Verso exits.
    fn drop(&mut self) {
        if let Some(worker) = self.worker.get_mut().unwrap_or_else(|e| e.into_inner()).take() {
            drop(worker.tx);
            let _ = worker.join.join();
        }
    }
}

/// Switches to `on`, then to whatever was asked for meanwhile. One request at a
/// time: the firmware reads as on until a queued "off" is done, so an "on"
/// sent before then would seem to have finished at once.
fn switch_bluetooth(ops: &dyn NetOps, shared: &Mutex<Shared>, waker: &Waker, mut on: bool) {
    loop {
        let result = ops.set_bluetooth(on);
        if let Err(e) = &result {
            log::error!("Bluetooth: {e:#}");
        }
        let bluetooth = ops.bluetooth_enabled();
        let mut shared = shared.lock_unpoisoned();
        if let Some(next) = shared.state.bluetooth_pending
            && next != on
        {
            on = next;
            continue;
        }
        if result.is_err() {
            shared.errors.push(if on { "Couldn't turn Bluetooth on" } else { "Couldn't turn Bluetooth off" });
        }
        let s = &mut shared.state;
        s.bluetooth_pending = None;
        // A failed reading keeps the tile (and what it said).
        s.bluetooth = bluetooth.or(s.bluetooth);
        s.finished += 1;
        break;
    }
    waker.wake();
}

fn run_jobs(ops: &dyn NetOps, wifi: &wifi::Keeper, shared: &Mutex<Shared>, waker: &Waker, rx: mpsc::Receiver<Job>) {
    let lock = || shared.lock_unpoisoned();
    for job in rx {
        match job {
            Job::Probe => {
                let bluetooth = ops.bluetooth_enabled();
                let ssh = ops.ssh_status();
                let mut shared = lock();
                let s = &mut shared.state;
                s.probing = false;
                if s.bluetooth_pending.is_none() {
                    s.bluetooth = bluetooth.or(s.bluetooth);
                }
                if s.ssh_pending.is_none() {
                    wifi.keep(ssh::SSH_HOLD, ssh.running);
                    s.ssh = ssh;
                }
                s.finished += 1;
            }
            Job::WifiOff => {
                // Stop SSH before losing the network. If stopping fails,
                // leave Wi-Fi on so the server can still be reached and
                // stopped (like Settings).
                let mut error = None;
                if ops.ssh_status().running
                    && let Err(e) = ops.ssh_stop()
                {
                    log::error!("stopping SSH before Wi-Fi off: {e:#}");
                    error = Some("Couldn't stop SSH. Wi-Fi left on.");
                } else {
                    // The keeper shows it pending from here on.
                    wifi.set_manual(false);
                }
                let ssh = ops.ssh_status();
                let mut shared = lock();
                shared.errors.extend(error);
                let s = &mut shared.state;
                s.wifi_pending = None;
                if s.ssh_pending.is_none() {
                    s.ssh = ssh;
                }
                s.finished += 1;
            }
            Job::Ssh { on, hostname } => {
                let result = if on { ops.ssh_start(&hostname) } else { ops.ssh_stop() };
                let error = result.err().map(|e| {
                    log::error!("SSH server: {e:#}");
                    if on { "Couldn't start SSH" } else { "Couldn't stop SSH" }
                });
                let ssh = ops.ssh_status();
                wifi.keep(ssh::SSH_HOLD, ssh.running);
                let mut shared = lock();
                shared.errors.extend(error);
                let s = &mut shared.state;
                s.ssh_pending = None;
                s.ssh = ssh;
                s.finished += 1;
            }
        }
        waker.wake();
    }
}

/// The open drawer. Created when it opens and dropped when it closes.
pub struct TopDrawer {
    screen: Rect,
    orientation: Orientation,
    dark: bool,
    /// Open book context when pulled down inside a book; None on Home/Library.
    book: Option<TopDrawerBook>,
    back: Option<IconButton>,
    search: Option<IconButton>,
    /// Where the in-book search button sits, also without one (a comic):
    /// the clock and title keep their places.
    search_slot: Rect,
    layout: DrawerLayout,
    light: Option<Slider>,
    warmth: Option<Slider>,
    /// The sliders' top step on this model.
    range: LightRange,
    /// The saved tiles (`Settings::drawer_tiles`); `tiles` is what shows.
    chosen: Vec<Tile>,
    tiles: Vec<(Tile, Press)>,
    /// The rotation panel, placed with the rest and shown in place of the
    /// tiles while `rotation_open`. The drawer always opens on the tiles.
    rotation: RotationPanel,
    rotation_open: bool,
    /// Auto-rotate's mode; `None` without a motion sensor.
    auto_rotate: Option<AutoRotate>,
    /// Page turn animation on or off; `None` where the display can't.
    page_animation: Option<bool>,
    /// Swap page buttons on or off; `None` without page buttons.
    swap_page_buttons: Option<bool>,
    /// Progress sync isn't Off: the Sync tile shows.
    sync: bool,
    net: NetState,
    clock: Option<String>,
    clock_due: Instant,
    /// The current touch started below the drawer.
    outside: bool,
    ssh_recheck: SshRecheck,
}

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
            rotation: RotationPanel::new(t, Rect::default(), orientation, None),
            rotation_open: false,
            auto_rotate: None,
            page_animation: None,
            swap_page_buttons: None,
            sync: false,
            net,
            clock: None,
            clock_due: now,
            outside: false,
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
    #[cfg(test)]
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
            if press.is_down() && self.tile_view(*tile).0 != TileState::Pending {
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

    fn book_narrow(&self, t: &Theme) -> bool {
        self.screen.w < t.mm(100.0)
    }

    fn place(&mut self, t: &Theme) {
        let kinds = self.tile_kinds();
        let sliders = usize::from(self.light.is_some()) + usize::from(self.warmth.is_some());
        let in_book = self.book.is_some();
        let ssh_note = in_book && self.net_note().is_some();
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
        self.rotation = RotationPanel::new(t, self.layout.rotation, self.orientation, self.auto_rotate);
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
        let wants_note = self.book.is_some() && self.net_note().is_some();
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

    /// The look and labels of a tile. Transfer uses concise labels when tiles
    /// are narrow.
    pub fn tile_view(&self, tile: Tile) -> (TileState, Icon, &'static str, Cow<'static, str>) {
        let narrow = self.tiles.len() >= 6;
        match tile {
            Tile::Wifi => {
                let (state, sub) = match (self.net.wifi_pending, self.net.wifi) {
                    (Some(true), _) => (TileState::Pending, "Turning on…"),
                    (Some(false), _) => (TileState::Pending, "Turning off…"),
                    // Automatic mode: "On" only for the reader's own hold.
                    (None, Some(true)) if self.net.wifi_auto && !self.net.wifi_manual => (TileState::On, "Auto"),
                    (None, Some(true)) => (TileState::On, "On"),
                    (None, Some(false)) if self.net.wifi_auto => (TileState::Off, "Auto"),
                    (None, Some(false)) => (TileState::Off, "Off"),
                    (None, None) if self.net.probing => (TileState::Off, "Checking…"),
                    (None, None) => (TileState::Off, "Unknown"),
                };
                (state, tile.icon(), "Wi-Fi", sub.into())
            }
            Tile::Bluetooth => {
                let (state, sub) = match (self.net.bluetooth_pending, self.net.bluetooth) {
                    (Some(true), _) => (TileState::Pending, "Turning on…"),
                    (None, Some(true)) => (TileState::On, "On"),
                    // Turning off shows as off at once: the firmware can take
                    // 20 s over it, and a failure turns the tile back on.
                    (Some(false), _) | (None, _) => (TileState::Off, "Off"),
                };
                (state, tile.icon(), "Bluetooth", sub.into())
            }
            Tile::Ssh => {
                let (state, sub) = match self.net.ssh_pending {
                    Some(true) => (TileState::Pending, "Starting…".into()),
                    Some(false) => (TileState::Pending, "Stopping…".into()),
                    None if self.net.ssh.running => (TileState::On, format!("On · :{}", ssh::PORT).into()),
                    None if self.net.ssh.unavailable.is_some() => (TileState::Off, "Unavailable".into()),
                    None => (TileState::Off, "Off".into()),
                };
                (state, tile.icon(), "SSH", sub)
            }
            Tile::DarkMode => {
                let (state, sub) = if self.dark { (TileState::On, "On") } else { (TileState::Off, "Off") };
                (state, tile.icon(), "Dark mode", sub.into())
            }
            Tile::Orientation => {
                let icon = if self.orientation.is_landscape() { Icon::Landscape } else { Icon::Portrait };
                let (state, sub) = match self.auto_rotate {
                    Some(AutoRotate::Off) => (TileState::Off, "Locked"),
                    Some(AutoRotate::All) => (TileState::On, "Auto"),
                    Some(mode) => (TileState::On, mode.label()),
                    None => (TileState::Off, orientation_name(self.orientation, false)),
                };
                (state, icon, "Orientation", sub.into())
            }
            Tile::Refresh => (TileState::Off, tile.icon(), "Refresh", "Clear screen".into()),
            Tile::Transfer if narrow => (TileState::Off, tile.icon(), "Transfer", "Web app".into()),
            Tile::Transfer => (TileState::Off, tile.icon(), "Wi-Fi transfer", "Books & files".into()),
            Tile::Settings => (TileState::Off, tile.icon(), "Settings", "All options".into()),
            Tile::Sleep => (TileState::Off, tile.icon(), "Sleep", "Now".into()),
            Tile::Exit => (TileState::Off, tile.icon(), "Exit", "To Kindle".into()),
            Tile::Report => (TileState::Off, tile.icon(), "Report", "Problem report".into()),
            Tile::PageAnimation => {
                let (state, sub) =
                    if self.page_animation == Some(true) { (TileState::On, "On") } else { (TileState::Off, "Off") };
                (state, tile.icon(), "Animation", sub.into())
            }
            Tile::SwapPageButtons => {
                let (state, sub) =
                    if self.swap_page_buttons == Some(true) { (TileState::On, "On") } else { (TileState::Off, "Off") };
                (state, tile.icon(), "Swap keys", sub.into())
            }
            Tile::Sync => (TileState::Off, tile.icon(), "Sync", "Now".into()),
        }
    }

    pub fn on_gesture(&mut self, g: &Gesture) -> Option<DrawerEvent> {
        if let Gesture::Down(p) = *g {
            self.outside = !self.layout.panel.contains(p);
        }
        // A slider owns a drag that started on it, wherever it ends (a vertical
        // swipe across it isn't a drag: that closes the drawer). Their touch
        // areas can overlap a little: light takes the touch first.
        let mut moved = false;
        if let Some(s) = &mut self.light {
            moved |= s.on_gesture(g).is_some();
        }
        if !self.light.as_ref().is_some_and(Slider::is_dragging)
            && let Some(s) = &mut self.warmth
        {
            moved |= s.on_gesture(g).is_some();
        }
        if moved {
            return Some(DrawerEvent::Light(Frontlight {
                brightness: self.light.as_ref().map_or(0, |s| s.value as u8),
                warmth: self.warmth.as_ref().map(|s| s.value as u8),
            }));
        }
        if self.light.as_ref().is_some_and(Slider::is_dragging) || self.warmth.as_ref().is_some_and(Slider::is_dragging)
        {
            return None;
        }
        if self.outside {
            return matches!(g, Gesture::Tap(_) | Gesture::Swipe { dir: Direction::Up, .. })
                .then_some(DrawerEvent::Close);
        }
        if matches!(g, Gesture::Swipe { dir: Direction::Up, .. }) {
            return Some(DrawerEvent::Close);
        }
        if let Some(back) = &mut self.back
            && back.on_gesture(g)
        {
            return Some(DrawerEvent::CloseBook);
        }
        if let Some(search) = &mut self.search
            && search.on_gesture(g)
        {
            return Some(DrawerEvent::Search);
        }
        if self.rotation_open {
            if self.rotation.back.on_gesture(g) {
                self.rotation_open = false;
                self.layout.show_rotation(false, self.screen);
                return None;
            }
            if let Some((modes, _)) = &mut self.rotation.auto
                && let Some(i) = modes.on_gesture(g)
            {
                let mode = AutoRotate::ALL[i];
                self.auto_rotate = Some(mode);
                return Some(DrawerEvent::AutoRotate(mode));
            }
            return self.rotation.picker.on_gesture(g).map(DrawerEvent::Orientation);
        }
        let mut tapped = None;
        for (i, (tile, press)) in self.tiles.iter_mut().enumerate() {
            let area = self.layout.tiles.get(i).copied().unwrap_or_default();
            if press.on_gesture(g, area) == Some(PressEvent::Tap) {
                tapped = Some(*tile);
            }
        }
        self.activate(tapped?)
    }

    fn activate(&mut self, tile: Tile) -> Option<DrawerEvent> {
        let net = &self.net;
        match tile {
            Tile::Wifi if net.wifi_pending.is_some() => None,
            Tile::Wifi => match net.wifi {
                // Automatic mode: take the manual hold, or drop it (back to Auto).
                Some(_) if net.wifi_auto => Some(DrawerEvent::Wifi(!net.wifi_manual)),
                Some(on) => Some(DrawerEvent::Wifi(!on)),
                None if net.probing => None,
                None => Some(DrawerEvent::Probe),
            },
            Tile::Bluetooth => match net.bluetooth_pending {
                Some(true) => None,
                Some(false) => Some(DrawerEvent::Bluetooth(true)),
                None => net.bluetooth.map(|on| DrawerEvent::Bluetooth(!on)),
            },
            Tile::Ssh if net.ssh_pending.is_some() => None,
            Tile::Ssh if !net.ssh.running && net.ssh.unavailable.is_some() => None,
            Tile::Ssh => Some(DrawerEvent::Ssh(!net.ssh.running)),
            Tile::DarkMode => Some(DrawerEvent::DarkMode(!self.dark)),
            Tile::Orientation => {
                self.rotation_open = true;
                self.layout.show_rotation(true, self.screen);
                None
            }
            Tile::Refresh => Some(DrawerEvent::Refresh),
            Tile::Transfer => Some(DrawerEvent::Transfer),
            Tile::Settings => Some(DrawerEvent::Settings),
            Tile::Sleep => Some(DrawerEvent::Sleep),
            Tile::Exit => Some(DrawerEvent::Exit),
            Tile::Report => Some(DrawerEvent::Report),
            Tile::PageAnimation => {
                let on = !self.page_animation?;
                self.page_animation = Some(on);
                Some(DrawerEvent::PageAnimation(on))
            }
            Tile::SwapPageButtons => {
                let on = !self.swap_page_buttons?;
                self.swap_page_buttons = Some(on);
                Some(DrawerEvent::SwapPageButtons(on))
            }
            Tile::Sync => Some(DrawerEvent::Sync),
        }
    }

    pub fn draw(&mut self, cx: &mut DrawCx) {
        let t = cx.theme;
        let r = self.layout.panel;
        // Like a bottom sheet turned over: the top edge is off screen, and
        // the side borders just past the screen edges, so only the two
        // bottom corners show, rounded.
        let extra = t.radius_sheet as i32 * 2;
        let shape = Rect::new(r.x - t.border, r.y - extra, r.w + 2 * t.border, r.h + extra);
        cx.canvas.fill_rounded_rect(shape, t.radius_sheet, PAPER);
        cx.canvas.stroke_rounded_rect(shape, t.radius_sheet, t.border as f32, INK);
        self.draw_status(cx);
        for &y in &self.layout.dividers {
            cx.fill(Rect::new(self.layout.status.x, y, self.layout.status.w, t.hairline), LINE);
        }
        self.draw_sliders(cx);
        if self.rotation_open {
            self.draw_rotation(cx);
        } else {
            for i in 0..self.tiles.len() {
                self.draw_tile(cx, i);
            }
        }
        let h = self.layout.handle;
        cx.canvas.fill_rounded_rect(h, h.h as f32 / 2.0, LINE);
    }

    fn draw_status(&self, cx: &mut DrawCx) {
        let t = cx.theme;
        let s = self.layout.status;
        if let Some(book) = &self.book {
            if let Some(back) = &self.back {
                back.draw(cx);
            }
            if let Some(search) = &self.search {
                search.draw(cx);
            }
            let right = cx.battery_indicator_right(s.right(), s.y, s.h).map_or(s.right(), |x| x - t.mm(2.2));
            let search_right = self.search_slot.right();
            if !self.book_narrow(t)
                && let Some(clock) = &self.clock
            {
                let clock_x = search_right + t.mm(0.5);
                if right > clock_x {
                    cx.line(clock, t.small.gray(INK2), Rect::new(clock_x, s.y, right - clock_x, s.h), HAlign::Right);
                }
            }
            let title_x = self.screen.x + t.margin + t.target - t.mm(1.0);
            let title_right = self.search_slot.x - t.mm(1.0);
            if title_right > title_x {
                cx.line(&book.title, t.button, Rect::new(title_x, s.y, title_right - title_x, s.h), HAlign::Left);
            }
            if let (Some(note_rect), Some(note)) = (self.layout.ssh_note, self.net_note()) {
                cx.line(&format!("SSH · {note}"), t.caption.gray(INK2), note_rect, HAlign::Left);
            }
            return;
        }
        let right = cx.battery_indicator_right(s.right(), s.y, s.h).map_or(s.right(), |x| x - t.mm(3.0));
        let mut x = s.x;
        if let Some(clock) = &self.clock {
            let style = t.heading;
            cx.line(clock, style, Rect::new(x, s.y, (right - x).max(0), s.h), HAlign::Left);
            x += cx.text.width(clock, style).ceil() as i32 + t.mm(2.4);
        }
        if let Some(net) = self.net_note()
            && x < right
        {
            cx.line(&net, t.caption.gray(INK2), Rect::new(x, s.y, right - x, s.h), HAlign::Left);
        }
    }

    /// The SSH address beside the clock, while the server runs.
    fn net_note(&self) -> Option<String> {
        let ssh = &self.net.ssh;
        if !ssh.running {
            return None;
        }
        Some(match (&ssh.hostname, &ssh.address) {
            (Some(host), Some(ip)) => format!("{host}.local · {ip}"),
            (None, Some(ip)) => ip.clone(),
            _ if self.net.wifi == Some(false) => "Wi-Fi is off".to_owned(),
            _ => "Waiting for Wi-Fi…".to_owned(),
        })
    }

    fn draw_sliders(&self, cx: &mut DrawCx) {
        let t = cx.theme;
        let wide = self.screen.w > self.screen.h;
        let rows = [(Icon::Sun, "Light", &self.light), (Icon::Flame, "Warmth", &self.warmth)];
        for ((icon, label, slider), row) in rows.into_iter().zip(&self.layout.sliders) {
            let Some(slider) = slider else { continue };
            let parts = row_parts(t, *row, wide);
            cx.icon(icon, parts.icon, t.mm(3.7), INK);
            cx.line(label, t.body, parts.label, HAlign::Left);
            slider.draw(cx);
            let value = format!("{}", slider.value.round() as i32);
            cx.line(&value, t.small.weight(Weight::SemiBold).gray(INK2), parts.value, HAlign::Right);
        }
    }

    fn draw_rotation(&self, cx: &mut DrawCx) {
        let t = cx.theme;
        let r = &self.rotation;
        r.back.draw(cx);
        cx.line("Rotation", t.button, r.title, HAlign::Left);
        let style = t.small.gray(INK2);
        let h = cx.text.measure(rotation_picker::HINT, style, Some(r.hint.w as f32)).1.ceil() as i32;
        cx.paragraph(rotation_picker::HINT, style, Rect { h, ..r.hint }, HAlign::Left);
        r.picker.draw(cx);
        if let Some((modes, label)) = &r.auto {
            cx.line(rotation_picker::AUTO, t.body, *label, HAlign::Left);
            modes.draw(cx);
        }
    }

    fn draw_tile(&self, cx: &mut DrawCx, i: usize) {
        let t = cx.theme;
        let (tile, press) = &self.tiles[i];
        let Some(&rect) = self.layout.tiles.get(i) else { return };
        let (state, icon, mut title, mut sub) = self.tile_view(*tile);
        let pressed = press.is_down() && state != TileState::Pending;
        // Pressed tiles invert, like buttons.
        let dark = (state == TileState::On) != pressed;
        let (fill, ink, sub_gray) = match state {
            TileState::Pending => (FILL, INK, INK2),
            _ if dark => (INK_FILL, PAPER, ON_SUB),
            _ => (PAPER, INK, INK2),
        };
        cx.canvas.fill_rounded_rect(rect, t.radius, fill);
        if state == TileState::Pending {
            cx.canvas.stroke_dashed_rounded_rect(rect, t.radius, t.border as f32, t.mm(1.2) as f32, INK2);
        } else {
            cx.canvas.stroke_rounded_rect(rect, t.radius, t.border as f32, INK);
        }
        let title_style = t.small.weight(Weight::SemiBold).gray(ink);
        let sub_style = t.caption.gray(sub_gray);
        let inner = rect.w - 2 * t.mm(1.2);
        if *tile == Tile::Transfer && cx.text.width(title, title_style) > inner as f32 {
            (title, sub) = ("Transfer", "Web app".into());
        }
        if *tile == Tile::Report && cx.text.width(&sub, sub_style) > inner as f32 {
            sub = "Problems".into();
        }
        if *tile == Tile::Orientation && self.auto_rotate.is_none() && cx.text.width(&sub, sub_style) > inner as f32 {
            sub = orientation_name(self.orientation, true).into();
        }
        let icon_size = t.mm(3.9);
        let gap = t.mm(0.7);
        let title_h = title_style.line_height().ceil() as i32;
        let sub_h = sub_style.line_height().ceil() as i32;
        let total = icon_size + gap + title_h + sub_h;
        let mut y = rect.y + (rect.h - total) / 2;
        let x = rect.x + t.mm(1.2);
        cx.icon(icon, Rect::new(rect.x, y, rect.w, icon_size), icon_size, ink);
        y += icon_size + gap;
        cx.line(title, title_style, Rect::new(x, y, inner, title_h), HAlign::Center);
        y += title_h;
        cx.line(&sub, sub_style, Rect::new(x, y, inner, sub_h), HAlign::Center);
        if pressed {
            cx.hint(rect, RefreshMode::Fast);
        }
    }
}

/// The Orientation tile's subtitle; `short` for narrow tiles (6" portrait).
fn orientation_name(o: Orientation, short: bool) -> &'static str {
    match o {
        Orientation::Portrait => "Portrait",
        Orientation::Landscape => "Landscape",
        Orientation::PortraitFlipped if short => "Flipped",
        Orientation::PortraitFlipped => "Upside down",
        Orientation::LandscapeFlipped if short => "Left",
        Orientation::LandscapeFlipped => "Landscape left",
    }
}

#[cfg(test)]
pub(crate) mod tests;
