//! Small, versioned JSON records. Rename replaces a complete file atomically.
//!
//! `Store` owns paths under `<data>/` (`settings.json`, `library.json`,
//! `home.json`, `opened.json`, `library-navigation.json`, `reading-speed.json`,
//! `books/<id>.json`, `covers/`, `annotations/`, `dictionaries.json`,
//! `dictionary-folders.json`), caches normalized `Settings`, and coordinates
//! shared lazy handles (`dictionary_service`, `library_worker`, `updates`, `wifi`).
//! Atomic counters (`settings_saves`, `book_saves`, `bulk_saves`) keep cached
//! readers/writers coherent without polling FUSE. Worker clones strip service
//! handles so threads never hold `Arc` cycles. `Store::freeze` silences all
//! writes before `EXIT_RESTART` after developer live-data edits.
mod dictionary_folders;
mod home;
pub mod navigation;
pub mod position;
use crate::document::{Position, TextShaping, Typography};
use crate::library::LibraryIndex;
use crate::library::collections::{Navigation, distinct_roots, normalize};
pub use crate::online::translate::Provider as TranslateProvider;
use crate::page_layout::PageLayout;
pub use crate::platform::{DarkPictures, DarkRefresh, Orientation};
pub use crate::reader::TapZones;
use crate::screens::top_drawer::Tile;
use anyhow::{Context, Result};
pub use dictionary_folders::{
    MAX_DICTIONARY_FOLDERS, default_dictionary_folders, find_dictionary_folder, koreader_dictionary_folder,
    with_dictionary_folder, without_dictionary_folder,
};
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub typography: Typography,
    /// Margins and the reader's top and bottom bars.
    pub page_layout: PageLayout,
    /// The old progress-footer toggle, read once to migrate into
    /// `page_layout` and never written again.
    #[serde(rename = "footer", skip_serializing)]
    pub legacy_footer: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub library_folder: Option<PathBuf>, // Legacy single-folder setting.
    pub library_folders: Option<Vec<PathBuf>>,
    /// Page turns between full flashes that clear ghosting; 0 never flashes
    /// periodically (chapter starts and pictures still do).
    pub page_flash: u32,
    pub tap_zones: TapZones,
    /// A tap in the top-right corner of a page toggles its bookmark.
    /// Settings → Reading.
    pub bookmark_corner: bool,
    /// The device's page-turn buttons the other way round; remotes have their
    /// own mapping. Settings → Reading, on devices with buttons.
    pub swap_page_buttons: bool,
    /// The way the screen is turned when auto-rotate is off; auto turns
    /// don't change it.
    pub orientation: Orientation,
    /// Follow the motion sensor (`Platform::set_auto_rotate`). Settings →
    /// Display and the drawer's rotation panel, on devices with the sensor;
    /// ignored elsewhere. Switching it off saves the current orientation.
    pub auto_rotate: bool,
    /// Developer options in Settings (tap the version five times).
    pub developer: bool,
    /// The name the device is found by on Wi-Fi while SSH runs, without
    /// `.local`. Changes only when another device already has it.
    pub hostname: String,
    /// Settings → Advanced. Applies from the next book open.
    pub text_shaping: TextShaping,
    /// Settings → Advanced. Applies from the next book open.
    pub hanging_punctuation: bool,
    /// Check for updates when Verso starts or the Kindle wakes (at most every
    /// `CHECK_EVERY`, never turning Wi-Fi on). Settings → Updates & downloads.
    pub check_updates: bool,
    /// How folder tiles in Collections look. Older files read as Covers.
    pub folder_preview: FolderPreview,
    /// The order of books in the library and search.
    pub library_sort: crate::library::sort::Sort,
    /// Series numbers on library covers. Settings → Library.
    pub series_badges: bool,
    /// Library and Search items as cover tiles or rows of text, chosen in
    /// the sort menu.
    pub library_view: LibraryView,
    /// How the progress bars under library books look. Settings → Library →
    /// Progress bars, like the one below.
    pub library_progress_style: ProgressStyle,
    /// Each bar as long as its book (`Metadata::length`), not the full width.
    pub library_progress_by_length: bool,
    /// Untested Kindle models whose notice was dismissed
    /// (`DeviceModel::key`), so it shows once per model.
    pub untested_seen: Vec<String>,
    /// When a book opens, offer KOReader's newer position. Settings → Reading.
    pub koreader_progress: bool,
    /// The lookup card's size in portrait as ⤢ last left it: it opens
    /// expanded until collapsed.
    pub dictionary_expanded: bool,
    /// The compact lookup card stays at the bottom (the right in landscape)
    /// rather than moving away from the word. Dictionaries → Lookup card.
    pub dictionary_at_bottom: bool,
    /// The language Translate translates into, in every book; unset until
    /// the reader chooses one, and nothing is translated before.
    pub translate_language: Option<String>,
    /// Translation service: Google Translate (default) or DeepL.
    pub translate_provider: TranslateProvider,
    /// Optional DeepL API key (Free keys end with `:fx`). Omitted/redacted from
    /// problem reports (`report.sh`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deepl_api_key: Option<String>,
    /// First-time setup was finished or skipped; until then it shows over
    /// Home on every launch (`screens/setup.rs`).
    pub setup_done: bool,
    /// Light text on black across the whole app. Toggled from the Top Drawer.
    pub dark_mode: bool,
    /// Page turns between full flashes in dark mode; `None` uses
    /// `page_flash`. Settings → Display → Dark mode, like the rest below.
    pub dark_page_flash: Option<u32>,
    /// Chapter starts flash in dark mode too.
    pub dark_chapter_flash: bool,
    /// How dark image pages and cover grids refresh.
    pub dark_pictures: DarkPictures,
    /// Dark page turns and menus redraw every pixel in the area (eclipse
    /// waveforms only). No row of its own: only the presets set it.
    pub dark_full_updates: bool,
    /// Automatic Wi-Fi: off until something needs it (`wifi::Keeper`).
    /// On for existing users too.
    pub wifi_auto: bool,
    /// What the sleep screen shows. Settings → Display → Sleep screen, like
    /// the two below. The removed `sleep_screen` key is ignored.
    pub sleep_show: SleepShow,
    /// Which sleep picture comes next.
    pub sleep_order: SleepOrder,
    /// How sleep pictures meet the screen's shape.
    pub sleep_fit: SleepFit,
    /// What shows through a sleep picture's see-through pixels.
    pub sleep_background: SleepBackground,
    /// The Top Drawer's tiles in drawer order, Settings last. A file without
    /// the key keeps the set from before tiles could be chosen (SSH
    /// included); new installs get `DRAWER_TILES`. Read forgivingly
    /// (`read_drawer_tiles`).
    #[serde(default = "legacy_drawer_tiles", deserialize_with = "read_drawer_tiles")]
    pub drawer_tiles: Vec<Tile>,
    /// Minutes a day the reader means to read, for Reading Stats' goal bar
    /// and streaks; 0 is off. One of `DAILY_GOALS`, set in Reading Stats.
    pub daily_reading_goal_mins: u32,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            typography: Typography::default(),
            page_layout: PageLayout::default(),
            legacy_footer: None,
            library_folder: None,
            library_folders: None,
            page_flash: DEFAULT_PAGE_FLASH,
            tap_zones: TapZones::Standard,
            bookmark_corner: true,
            swap_page_buttons: false,
            orientation: Orientation::Portrait,
            auto_rotate: false,
            developer: false,
            hostname: verso_mdns::DEFAULT_LABEL.to_owned(),
            text_shaping: TextShaping::default(),
            hanging_punctuation: true,
            check_updates: true,
            folder_preview: FolderPreview::default(),
            library_sort: Default::default(),
            series_badges: true,
            library_view: LibraryView::default(),
            library_progress_style: ProgressStyle::default(),
            library_progress_by_length: false,
            untested_seen: Vec::new(),
            koreader_progress: true,
            dictionary_expanded: true,
            dictionary_at_bottom: true,
            translate_language: None,
            translate_provider: TranslateProvider::default(),
            deepl_api_key: None,
            setup_done: false,
            dark_mode: false,
            dark_page_flash: None,
            dark_chapter_flash: false,
            dark_pictures: DarkPictures::default(),
            dark_full_updates: false,
            wifi_auto: true,
            sleep_show: SleepShow::default(),
            sleep_order: SleepOrder::default(),
            sleep_fit: SleepFit::default(),
            sleep_background: SleepBackground::default(),
            drawer_tiles: DRAWER_TILES.to_vec(),
            daily_reading_goal_mins: 0,
        }
    }
}
impl Settings {
    /// The dark-mode waveform settings the platform needs.
    pub fn dark_refresh(&self) -> DarkRefresh {
        DarkRefresh { full_updates: self.dark_full_updates, pictures: self.dark_pictures }
    }
    /// Moves old fields into their replacements and clamps out-of-range values.
    pub fn normalize(&mut self) {
        self.page_layout.migrate(self.legacy_footer.take(), self.typography.legacy_margins.take());
        self.page_layout.normalize();
        self.typography.normalize();
        if !FolderPreview::OFFERED.contains(&self.folder_preview) {
            self.folder_preview = FolderPreview::default();
        }
        self.deepl_api_key =
            self.deepl_api_key.as_deref().and_then(|key| crate::online::translate::parse_deepl_key(key).ok().flatten());
        let goal = self.daily_reading_goal_mins;
        self.daily_reading_goal_mins = DAILY_GOALS.into_iter().min_by_key(|g| g.abs_diff(goal)).unwrap_or(0);
    }
}
/// The daily reading goals offered, in minutes; 0 is off. Any other saved
/// value reads as the nearest.
pub const DAILY_GOALS: [u32; 5] = [0, 15, 30, 45, 60];
pub const DEFAULT_PAGE_FLASH: u32 = 0;
/// The Top Drawer's tiles on a new install.
pub const DRAWER_TILES: [Tile; 7] =
    [Tile::Wifi, Tile::Bluetooth, Tile::DarkMode, Tile::Orientation, Tile::Refresh, Tile::Transfer, Tile::Settings];
/// The tiles before they could be chosen, kept for settings files without
/// the key.
pub const LEGACY_DRAWER_TILES: [Tile; 8] = [
    Tile::Wifi,
    Tile::Bluetooth,
    Tile::Ssh,
    Tile::DarkMode,
    Tile::Orientation,
    Tile::Refresh,
    Tile::Transfer,
    Tile::Settings,
];
/// Two rows at most. Bluetooth doesn't count on devices without it, where
/// it isn't shown, so a saved list can hold one more with Bluetooth in it.
pub const MAX_DRAWER_TILES: usize = 8;
fn legacy_drawer_tiles() -> Vec<Tile> {
    LEGACY_DRAWER_TILES.to_vec()
}
/// Skips names this build doesn't know (a newer build's tile, after a
/// rollback) rather than failing; anything but a list reads as missing.
fn read_drawer_tiles<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Vec<Tile>, D::Error> {
    let value = serde_json::Value::deserialize(d)?;
    let Some(names) = value.as_array() else { return Ok(legacy_drawer_tiles()) };
    Ok(fix_drawer_tiles(names.iter().filter_map(|name| Tile::deserialize(name).ok())))
}
/// Drops repeats, puts Settings last (adding it when missing) and keeps at
/// most `MAX_DRAWER_TILES`, Settings included and Bluetooth not counted.
pub fn fix_drawer_tiles(tiles: impl IntoIterator<Item = Tile>) -> Vec<Tile> {
    let mut fixed = Vec::new();
    let mut counted = 1;
    for tile in tiles {
        if tile == Tile::Settings || fixed.contains(&tile) {
            continue;
        }
        if tile != Tile::Bluetooth {
            if counted == MAX_DRAWER_TILES {
                continue;
            }
            counted += 1;
        }
        fixed.push(tile);
    }
    fixed.push(Tile::Settings);
    fixed
}
/// What the sleep screen shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SleepShow {
    /// The cover of the book being read or read last.
    #[default]
    BookCover,
    /// A picture from the sleep folder.
    Pictures,
    /// The open book's cover while reading, a picture otherwise.
    CoverWhileReading,
}
/// Which sleep picture comes next.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SleepOrder {
    #[default]
    Shuffle,
    /// By file name, in natural order.
    InOrder,
}
/// How a sleep picture meets the screen's shape.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SleepFit {
    /// Scaled to cover the screen and cropped centred.
    #[default]
    Fill,
    /// The whole picture, centred; the bars show the background.
    Fit,
}
/// What shows through a sleep picture's see-through pixels and Fit's bars.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SleepBackground {
    /// The screen as it was before sleep.
    #[default]
    Transparent,
    White,
    Black,
}
/// How Library and Search show books and folders. An unknown value (a newer
/// build's, after a rollback) reads as Tiles.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LibraryView {
    /// Covers and folder previews in a grid.
    #[default]
    Tiles,
    /// Rows of text: no covers to decode, and pages turn without a flash.
    List,
}
impl LibraryView {
    /// In the order the sort menu offers them.
    pub const ALL: [LibraryView; 2] = [LibraryView::Tiles, LibraryView::List];
}
/// How the progress bars under library books are drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProgressStyle {
    /// A gray track with the read part in ink.
    #[default]
    Solid,
    /// A row of small dots, the read ones larger.
    Dotted,
}
/// What a folder tile in Collections shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FolderPreview {
    /// A 2×2 grid of four covers. Disabled for now: it isn't in `OFFERED`,
    /// so Settings doesn't show it and a saved choice reads as the default.
    Covers,
    /// Three covers, each shifted behind the one in front.
    #[default]
    Stack,
    /// The cover of the book read most recently, under a folder tab.
    Latest,
    /// The folder icon and count.
    Icon,
}
impl FolderPreview {
    /// Every mode, including disabled ones, for tests.
    #[cfg(test)]
    pub const ALL: [FolderPreview; 4] =
        [FolderPreview::Covers, FolderPreview::Stack, FolderPreview::Latest, FolderPreview::Icon];
    /// The modes Settings offers, in its order. Covers is left out until its
    /// grid looks right on the panel; add it back
    /// here, with its label in Settings, to enable it again.
    pub const OFFERED: [FolderPreview; 3] = [FolderPreview::Stack, FolderPreview::Latest, FolderPreview::Icon];
    /// How many of a folder's preview books the tile shows: a prefix of its pick.
    pub fn slots(self) -> usize {
        match self {
            FolderPreview::Covers => 4,
            FolderPreview::Stack => 3,
            FolderPreview::Latest => 1,
            FolderPreview::Icon => 0,
        }
    }
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct BookState {
    pub position: Position,
    pub page: usize,
    pub progress: u32,
    pub last_opened: u64,
    /// I have read this book. Sticky: opening the book doesn't clear it, only
    /// *Mark unfinished*.
    pub finished: bool,
    /// When `finished` last changed, in either direction (Unix seconds, 0 =
    /// never). While finished, this is the finished date.
    pub status_at: u64,
    /// Finished, and being read again: back in Continue reading with its real
    /// progress. Meaningless unless `finished` is set.
    pub rereading: bool,
    pub hidden_from_continue: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dictionary_set: Option<String>,
    /// The Wikipedia chosen for this book, instead of its language's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wikipedia_language: Option<String>,
    /// Characters per second read in this book, for the time-left items.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reading_speed: Option<crate::reader::speed::ReadingSpeed>,
    /// The language detected from the book's text on its first open.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<crate::library::language::DetectedLanguage>,
    /// The last KOReader position offered, taken or imported for this book.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub koreader_seen: Option<crate::koreader::Seen>,
    /// Reading time, pages and pace, kept by `verso-position` (`stats`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stats: Option<crate::stats::BookStats>,
}
#[derive(Clone)]
pub struct Store {
    root: PathBuf,
    /// The user's sleep pictures and their prepared copies: the device's
    /// folders, or beside `root` when it is overridden (isolated state, tests).
    sleep_pictures: PathBuf,
    sleep_cache: PathBuf,
    /// Bundled word-form packs (`<lang>.vwf`), outside the user's data.
    wordforms: PathBuf,
    pub(crate) dictionary_service:
        std::sync::Arc<std::sync::OnceLock<std::sync::Arc<crate::dictionary::worker::Service>>>,
    pub(crate) dictionary_folder_revision: std::sync::Arc<std::sync::atomic::AtomicU64>,
    /// Shared library worker: screens and Wi-Fi transfer share one handle while
    /// any is open, and dropping the last handle stops and joins its thread.
    library_worker: std::sync::Arc<std::sync::Mutex<std::sync::Weak<crate::library::worker::WorkerInner>>>,
    selected_home: std::sync::Arc<std::sync::Mutex<Option<crate::library::Book>>>,
    /// The book known to lead `opened.json`, so its saves (page turns) skip
    /// reading the file. None when unknown.
    opened_leader: std::sync::Arc<std::sync::Mutex<Option<String>>>,
    /// Counts settings saves through this store and its clones, so screens
    /// can notice a change without rereading the file.
    settings_saves: std::sync::Arc<std::sync::atomic::AtomicU64>,
    /// Cached normalized `Settings`, populated on first read and updated on
    /// `save_settings` so repeated lookups avoid FUSE reads and JSON parses.
    settings_cache: std::sync::Arc<std::sync::Mutex<Option<Settings>>>,
    /// Serializes `settings.json` writes (shared `.tmp` file) and
    /// read-modify-write updates so concurrent writers never clobber each other.
    settings_write: std::sync::Arc<std::sync::Mutex<()>>,
    /// Counts external book-state writes through this store and its clones, so
    /// the position writer knows when to re-read its cached `BookState`.
    book_saves: std::sync::Arc<std::sync::atomic::AtomicU64>,
    /// Counts bulk state writes (the KOReader import), so the library
    /// reloads every cached state when it comes back from Settings.
    bulk_saves: std::sync::Arc<std::sync::atomic::AtomicU64>,
    /// The update check, shared by startup and Settings; made on first use.
    updates: std::sync::Arc<std::sync::OnceLock<std::sync::Arc<crate::update::Updates>>>,
    /// Online lookups, made on first use; it holds no `Store`.
    online: std::sync::Arc<std::sync::OnceLock<std::sync::Arc<crate::online::Service>>>,
    /// Every Wi-Fi switch, made on first use; it holds no `Store`.
    wifi: std::sync::Arc<std::sync::OnceLock<std::sync::Arc<crate::platform::wifi::Keeper>>>,
    /// Set when the web app's Files tab wrote into Verso's live data
    /// (developer mode): Verso still holds the old values and would save
    /// over the edits, so they wait for Restart to apply.
    live_data_edited: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// Display color mode for cover cache keys, thumbnails and sleep covers.
    color: crate::gfx::ColorMode,
    /// The panel's size held in portrait, which sleep pictures are prepared
    /// at; `(0, 0)` until the main loop sets it.
    panel: (u32, u32),
    /// The device has page-turn buttons, so Settings offers to swap them.
    page_buttons: bool,
    /// The panel has eclipse waveforms, so Settings offers dark mode's Updates row.
    eclipse_waveforms: bool,
    /// The device has a motion sensor, so Settings and the drawer offer
    /// Auto-rotate.
    accelerometer: bool,
    /// A Bluetooth reading found the radio (`App::sync_drawer`), so the
    /// Top Drawer editor lists its tile. Shared by every clone.
    bluetooth: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// `Orientation::ALL` index of the way the screen is turned now, set by
    /// the main loop; out of range until then.
    shown: std::sync::Arc<std::sync::atomic::AtomicU8>,
}
impl Store {
    pub fn new() -> Self {
        let paths = crate::platform::storage::paths();
        let root = std::env::var_os("VERSO_DATA").map_or_else(|| paths.data.clone(), PathBuf::from);
        let (sleep_pictures, sleep_cache) = match std::env::var_os("VERSO_DATA") {
            Some(_) => beside(&root),
            None => (paths.sleep.clone(), paths.sleep_cache.clone()),
        };
        let wordforms = std::env::var_os("VERSO_WORDFORMS").map_or_else(|| paths.wordforms.clone(), PathBuf::from);
        Self {
            root,
            sleep_pictures,
            sleep_cache,
            wordforms,
            selected_home: Default::default(),
            opened_leader: Default::default(),
            settings_saves: Default::default(),
            settings_cache: Default::default(),
            settings_write: Default::default(),
            book_saves: Default::default(),
            bulk_saves: Default::default(),
            dictionary_service: Default::default(),
            dictionary_folder_revision: Default::default(),
            library_worker: Default::default(),
            updates: Default::default(),
            online: Default::default(),
            wifi: Default::default(),
            live_data_edited: Default::default(),
            color: crate::gfx::ColorMode::Gray8,
            panel: (0, 0),
            page_buttons: false,
            eclipse_waveforms: false,
            accelerometer: false,
            bluetooth: Default::default(),
            shown: std::sync::Arc::new(u8::MAX.into()),
        }
    }
    pub fn with_color(mut self, color: crate::gfx::ColorMode) -> Self {
        self.color = color;
        self
    }
    pub fn with_panel(mut self, portrait: (u32, u32)) -> Self {
        self.panel = portrait;
        self
    }
    /// The panel's size held in portrait; `(0, 0)` when unknown.
    pub fn panel(&self) -> (u32, u32) {
        self.panel
    }
    pub fn with_page_buttons(mut self, page_buttons: bool) -> Self {
        self.page_buttons = page_buttons;
        self
    }
    pub fn has_page_buttons(&self) -> bool {
        self.page_buttons
    }
    pub fn with_eclipse_waveforms(mut self, eclipse_waveforms: bool) -> Self {
        self.eclipse_waveforms = eclipse_waveforms;
        self
    }
    pub fn has_eclipse_waveforms(&self) -> bool {
        self.eclipse_waveforms
    }
    pub fn with_accelerometer(mut self, accelerometer: bool) -> Self {
        self.accelerometer = accelerometer;
        self
    }
    pub fn has_accelerometer(&self) -> bool {
        self.accelerometer
    }
    pub fn set_has_bluetooth(&self) {
        self.bluetooth.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    /// Whether a reading this session found Bluetooth (`set_has_bluetooth`).
    pub fn has_bluetooth(&self) -> bool {
        self.bluetooth.load(std::sync::atomic::Ordering::Relaxed)
    }
    /// The way the screen is turned now: where auto-rotate turned it, which
    /// isn't saved, or else the saved orientation.
    pub fn orientation(&self) -> Orientation {
        let shown = self.shown.load(std::sync::atomic::Ordering::Relaxed) as usize;
        Orientation::ALL.get(shown).copied().unwrap_or_else(|| self.settings().orientation)
    }
    pub fn set_orientation_shown(&self, orientation: Orientation) {
        let index = Orientation::ALL.iter().position(|&o| o == orientation).unwrap_or(0);
        self.shown.store(index as u8, std::sync::atomic::Ordering::Relaxed);
    }
    pub fn color_mode(&self) -> crate::gfx::ColorMode {
        self.color
    }
    /// A worker keeps the data paths and counters, without owning its service registry.
    pub(crate) fn dictionary_context(&self) -> Self {
        Self { dictionary_service: Default::default(), wifi: Default::default(), ..self.clone() }
    }
    /// Returns the shared library worker, starting one if none is running.
    pub fn library_worker(&self, waker: crate::platform::Waker) -> crate::library::worker::Worker {
        let mut slot = self.library_worker.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(inner) = slot.upgrade() {
            return crate::library::worker::Worker::from_inner(inner);
        }
        let context = Self {
            dictionary_service: Default::default(),
            library_worker: Default::default(),
            wifi: Default::default(),
            ..self.clone()
        };
        let worker = crate::library::worker::Worker::new(context, self.library_folders(), waker);
        *slot = worker.weak();
        worker
    }
    /// Pauses background cover and fingerprint work on the shared library
    /// worker, if one is running. Does not start a worker when none exists.
    pub fn pause_library_covers(&self) -> Option<crate::library::worker::CoverPause> {
        Some(self.running_library_worker()?.pause_covers())
    }
    /// The shared library worker, if one is running; never starts one.
    pub fn running_library_worker(&self) -> Option<crate::library::worker::Worker> {
        let inner = self.library_worker.lock().unwrap_or_else(|e| e.into_inner()).upgrade()?;
        Some(crate::library::worker::Worker::from_inner(inner))
    }
    pub fn settings(&self) -> Settings {
        let mut slot = self.settings_cache.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(cached) = slot.as_ref() {
            return cached.clone();
        }
        let s = normalize_settings(read_settings(&self.root.join("settings.json")));
        *slot = Some(s.clone());
        s
    }
    /// Overwrites all settings. Tests only: elsewhere `update_settings`
    /// changes them, so concurrent edits of other fields aren't lost.
    #[cfg(test)]
    pub fn save_settings(&self, s: &Settings) -> Result<()> {
        let _guard = self.settings_write.lock().unwrap_or_else(|e| e.into_inner());
        self.write_settings_locked(s).map(|_| ())
    }
    /// Keeps the name the mDNS responder won (`verso-2` if another device
    /// had `verso`), so the Kindle is found by the same name next time.
    pub fn remember_hostname(&self, name: Option<&str>) {
        let Some(name) = name else { return };
        if self.settings().hostname == name {
            return;
        }
        if let Err(e) = self.update_settings(|s| s.hostname = name.to_owned()) {
            log::error!("saving the device name: {e:#}");
        }
    }
    /// Serialized read-modify-write of `settings.json`, returning the
    /// `(before, after)` `settings_saves` counters for this write.
    pub fn update_settings(&self, edit: impl FnOnce(&mut Settings)) -> Result<(u64, u64)> {
        let _guard = self.settings_write.lock().unwrap_or_else(|e| e.into_inner());
        let mut settings = self.settings();
        edit(&mut settings);
        self.write_settings_locked(&settings)
    }
    fn write_settings_locked(&self, s: &Settings) -> Result<(u64, u64)> {
        atomic(&self.root.join("settings.json"), s)?;
        *self.settings_cache.lock().unwrap_or_else(|e| e.into_inner()) = Some(normalize_settings(s.clone()));
        let before = self.settings_saves.fetch_add(1, std::sync::atomic::Ordering::Release);
        Ok((before, before + 1))
    }
    /// Changes whenever settings were saved; compare to notice edits.
    pub fn settings_saves(&self) -> u64 {
        self.settings_saves.load(std::sync::atomic::Ordering::Acquire)
    }
    pub fn navigation(&self) -> Navigation {
        read(&self.root.join("library-navigation.json")).unwrap_or_default()
    }
    pub fn save_navigation(&self, navigation: &Navigation) -> Result<()> {
        let started = std::time::Instant::now();
        let result = atomic(&self.root.join("library-navigation.json"), navigation);
        log::debug!("navigation write: {:?}, ok={}", started.elapsed(), result.is_ok());
        result
    }
    /// The reading speed carried over from previous books.
    pub fn reading_speed(&self) -> Option<crate::reader::speed::ReadingSpeed> {
        read(&self.root.join("reading-speed.json"))
    }
    pub fn save_reading_speed(&self, speed: &crate::reader::speed::ReadingSpeed) -> Result<()> {
        atomic(&self.root.join("reading-speed.json"), speed)
    }
    pub fn book(&self, id: &str) -> BookState {
        read(&self.book_path(id)).unwrap_or_default()
    }
    /// A book's state to change and save again (see `read_to_edit`).
    pub(crate) fn book_to_edit(&self, id: &str) -> Result<BookState> {
        Ok(read_to_edit(&self.book_path(id))?.unwrap_or_default())
    }
    /// Changes whenever an external caller writes or removes a book record.
    pub(crate) fn book_saves(&self) -> u64 {
        self.book_saves.load(std::sync::atomic::Ordering::Acquire)
    }
    pub fn save_book(&self, id: &str, s: &BookState) -> Result<()> {
        let result = self.save_book_position(id, s, true);
        if result.is_ok() {
            self.book_saves.fetch_add(1, std::sync::atomic::Ordering::Release);
        }
        result
    }
    /// Writes authoritative `books/<id>.json`, optionally updating derived
    /// `home.json` and `opened.json`. Routine page turns pass `update_home =
    /// false` and sync Home on open and flush instead.
    pub(crate) fn save_book_position(&self, id: &str, s: &BookState, update_home: bool) -> Result<()> {
        let started = std::time::Instant::now();
        let result = atomic(&self.book_path(id), s);
        log::debug!("position write: {:?}, ok={}", started.elapsed(), result.is_ok());
        if result.is_ok() && update_home {
            self.sync_home(id, s);
        }
        result
    }
    /// Writes `books/<id>.json` without updating derived Home caches or
    /// emitting a position-turn timing log (for metadata like detected language).
    pub(crate) fn save_book_record(&self, id: &str, s: &BookState) -> Result<()> {
        atomic(&self.book_path(id), s)
    }
    /// Updates derived `home.json` and `opened.json` for a book whose state is
    /// already durable. Failures only log: a rebuildable display cache must
    /// never make a durable position look failed, cause an old position to
    /// replay, or erase book state.
    pub(crate) fn sync_home(&self, id: &str, s: &BookState) {
        if let Err(error) = self.update_home_after_save(id, s) {
            log::warn!("updating Home summary: {error:#}");
        }
    }
    /// Sets the finished flag of many books, skipping those that already have
    /// it (see `BookState::mark_finished`). Home is updated once, for the books it shows, rather than per
    /// book, and so are the statistics' finished dates, naming books by `title`.
    /// Returns the saved states, and the error that stopped the rest.
    pub fn set_finished(
        &self,
        ids: &[String],
        finished: bool,
        title: &dyn Fn(&str) -> Option<crate::stats::Title>,
    ) -> (Vec<(String, BookState)>, Option<anyhow::Error>) {
        let mut changed = Vec::new();
        let mut files = Vec::new();
        let mut finishes = Vec::new();
        let mut error = None;
        let now = crate::update::unix_now();
        for id in ids {
            let mut state = match self.book_to_edit(id) {
                Ok(state) => state,
                Err(e) => {
                    error = Some(e);
                    break;
                }
            };
            let old = state.clone();
            if !state.mark_finished(finished, now) {
                continue;
            }
            match serde_json::to_vec(&state) {
                Ok(bytes) => files.push((format!("{id}.json"), bytes)),
                Err(e) => {
                    error = Some(e.into());
                    break;
                }
            }
            finishes.push(
                crate::stats::store::Finish::between(id, &old, &state, crate::clock::utc_offset)
                    .map(|f| (f, title(id))),
            );
            changed.push((id.clone(), state));
        }
        // One data sync for them all; a failure keeps those renamed before it.
        let (written, failed) = atomic_batch(&self.root.join("books"), &files);
        if let Some((_, e)) = failed {
            error = Some(e);
        }
        changed.truncate(written);
        finishes.truncate(written);
        self.record_finished(&finishes.into_iter().flatten().collect::<Vec<_>>());
        if !changed.is_empty() {
            self.book_saves.fetch_add(1, std::sync::atomic::Ordering::Release);
        }
        if let Err(e) = self.update_shown_after_saves(&changed) {
            log::warn!("updating Home summary: {e:#}");
        }
        (changed, error)
    }
    /// Writes many books' states in one pass (the KOReader import), stopping
    /// at the first failure. Home and the opened order aren't updated per
    /// book: the caller rebuilds them once. Returns how many were written,
    /// and the error that stopped the rest.
    /// `progress(written, total)` hears of each committed book, starting
    /// with `(0, total)` when `states` isn't empty.
    pub fn save_books(
        &self,
        states: &[(String, BookState)],
        progress: &mut dyn FnMut(usize, usize),
    ) -> (usize, Option<anyhow::Error>) {
        if states.is_empty() {
            return (0, None);
        }
        let total = states.len();
        progress(0, total);
        let mut files = Vec::with_capacity(total);
        for (id, state) in states {
            match serde_json::to_vec(state) {
                Ok(bytes) => files.push((format!("{id}.json"), bytes)),
                Err(e) => {
                    return (0, Some(anyhow::Error::from(e).context(format!("saving the reading state of {id}"))));
                }
            }
        }
        let (written, error) = atomic_batch_with_progress(&self.root.join("books"), &files, progress);
        let error = error.map(|(index, e)| match index.and_then(|i| states.get(i)) {
            Some((id, _)) => e.context(format!("saving the reading state of {id}")),
            None => e.context("saving reading states"),
        });
        if written > 0 {
            self.book_saves.fetch_add(1, std::sync::atomic::Ordering::Release);
            self.bulk_saves.fetch_add(1, std::sync::atomic::Ordering::Release);
        }
        (written, error)
    }
    /// Records finished changes in the statistics. Best effort: the
    /// books' states already hold them.
    pub(crate) fn record_finished(&self, changes: &[(crate::stats::store::Finish, Option<crate::stats::Title>)]) {
        if changes.is_empty() {
            return;
        }
        if let Err(e) = crate::stats::store::record_finished(&self.root, changes) {
            log::warn!("saving finished dates in the statistics: {e:#}");
        }
    }
    /// Changes whenever `save_books` wrote something; compare to notice it.
    pub fn bulk_saves(&self) -> u64 {
        self.bulk_saves.load(std::sync::atomic::Ordering::Acquire)
    }
    /// Ids that have a reading-state record, from one directory listing, so
    /// books never opened cost no failed file open. None when listing fails.
    pub fn book_state_ids(&self) -> Option<std::collections::HashSet<String>> {
        let entries = match std::fs::read_dir(self.root.join("books")) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Some(Default::default()),
            Err(e) => {
                log::warn!("listing reading states: {e}");
                return None;
            }
        };
        let mut ids = std::collections::HashSet::new();
        for entry in entries {
            let name = entry.ok()?.file_name();
            if let Some(id) = name.to_str().and_then(|name| name.strip_suffix(".json")) {
                ids.insert(id.to_owned());
            }
        }
        Some(ids)
    }
    /// Removes a deleted book's reading state. A missing record is fine. Its
    /// statistics stay, named, under `stats/`.
    pub fn remove_book(&self, id: &str) -> Result<()> {
        if frozen(&self.book_path(id)) {
            return Ok(());
        }
        match std::fs::remove_file(self.book_path(id)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
            _ => {
                self.book_saves.fetch_add(1, std::sync::atomic::Ordering::Release);
                Ok(())
            }
        }
    }
    /// Whether the book has a reading state; deleting a book in Verso
    /// removes it (`remove_book`).
    pub fn has_book_state(&self, id: &str) -> bool {
        self.book_path(id).exists()
    }
    pub fn library(&self) -> LibraryIndex {
        let started = std::time::Instant::now();
        let index = read::<LibraryIndex>(&self.root.join("library.json"))
            .filter(|index| index.version == LibraryIndex::VERSION)
            .map(|mut index| {
                // Older desktop defaults included `crates/verso/../..`.
                // Normalize cached paths too, so a spelling change in the
                // scan roots cannot be mistaken for a move/replacement.
                for folder in &mut index.empty_folders {
                    *folder = normalize(folder);
                }
                for book in &mut index.books {
                    book.path = normalize(&book.path);
                    if book.annotation_id.is_empty() {
                        book.annotation_id = book.id.clone();
                    }
                }
                index
            })
            .unwrap_or_default();
        log::info!(
            "startup stage: cached index books={} elapsed_us={}",
            index.books.len(),
            started.elapsed().as_micros()
        );
        index
    }
    pub fn save_library(&self, index: &LibraryIndex) -> Result<()> {
        let started = std::time::Instant::now();
        let result = atomic(&self.root.join("library.json"), index);
        // Every batch of covers saves the index: only a slow or failed save
        // is worth a line in a problem report.
        let elapsed = started.elapsed();
        let notable = result.is_err() || elapsed >= std::time::Duration::from_millis(500);
        log::log!(
            if notable { log::Level::Warn } else { log::Level::Debug },
            "startup stage: index persistence books={} elapsed_us={} ok={}",
            index.books.len(),
            elapsed.as_micros(),
            result.is_ok()
        );
        result
    }
    pub fn cover_path(&self, key: &str) -> PathBuf {
        self.root.join("covers").join(format!("{key}.png"))
    }
    /// The quarter-size thumbnail for folder previews; same key as the full one.
    pub fn small_cover_path(&self, key: &str) -> PathBuf {
        self.root.join("covers").join(format!("{key}-s.png"))
    }
    /// A thumbnail at a tile size the library draws covers at.
    pub fn tile_cover_path(&self, key: &str, width: u32, height: u32) -> PathBuf {
        self.root.join("covers").join(format!("{key}-{width}x{height}.png"))
    }
    /// The tile sizes `tile_cover_path` files are kept for.
    pub fn tile_sizes_path(&self) -> PathBuf {
        self.root.join("covers").join("sizes.json")
    }
    pub fn annotation_dir(&self) -> PathBuf {
        self.root.join("annotations")
    }
    /// Markdown exports of highlights and notes, reachable over USB.
    pub fn export_dir(&self) -> PathBuf {
        self.root.join("exports")
    }
    pub fn dictionary_dir(&self) -> PathBuf {
        self.root.join("dictionaries")
    }
    /// The user's sleep pictures (`/mnt/us/verso/sleep`).
    pub fn sleep_dir(&self) -> PathBuf {
        self.sleep_pictures.clone()
    }
    /// Sleep pictures prepared for the screen, rebuildable
    /// (`/mnt/us/verso/cache/sleep`).
    pub fn sleep_cache_dir(&self) -> PathBuf {
        self.sleep_cache.clone()
    }
    /// User-installed Hunspell dictionaries (`.aff`/`.dic` pairs) for base
    /// forms, next to the native dictionaries folder.
    pub fn hunspell_dir(&self) -> PathBuf {
        self.root.join("hunspell")
    }
    pub fn dictionary_cache(&self) -> PathBuf {
        self.root.join("dictionary-cache")
    }
    pub fn dictionary_preferences(&self) -> PathBuf {
        self.root.join("dictionaries.json")
    }
    pub fn updates(&self) -> std::sync::Arc<crate::update::Updates> {
        self.updates
            .get_or_init(|| {
                let paths = crate::update::Paths::for_device(&self.root);
                let source = crate::update::Source::configured();
                std::sync::Arc::new(crate::update::Updates::new(paths, source, self.wifi()))
            })
            .clone()
    }
    pub fn online(&self) -> &std::sync::Arc<crate::online::Service> {
        self.online.get_or_init(|| crate::online::Service::new(self.wifi()))
    }
    /// The Wi-Fi keeper, in the mode the settings ask for.
    pub fn wifi(&self) -> std::sync::Arc<crate::platform::wifi::Keeper> {
        self.wifi
            .get_or_init(|| {
                let radio = std::sync::Arc::new(crate::platform::wifi::DeviceRadio);
                let marker = crate::platform::storage::paths().temp.join(crate::platform::wifi::RESTORE_MARKER);
                let keeper = crate::platform::wifi::Keeper::new(radio, self.settings().wifi_auto);
                let mut keeper = keeper.with_restore_marker(marker);
                let protocol = verso_update::launcher::protocol();
                if !crate::platform::wifi::auto_available(protocol) {
                    log::info!("Wi-Fi: no Automatic mode under launcher protocol {protocol}");
                    keeper = keeper.without_auto();
                }
                std::sync::Arc::new(keeper)
            })
            .clone()
    }
    /// Looks things up through `service` instead of the internet.
    #[cfg(test)]
    pub fn with_online(self, service: std::sync::Arc<crate::online::Service>) -> Self {
        Self { online: std::sync::Arc::new(std::sync::OnceLock::from(service)), ..self }
    }
    /// Notes that the web app wrote into Verso's live data (`*.json`,
    /// `books`, `annotations`): see `live_data_edited`.
    pub fn note_live_data_edit(&self) {
        if !self.live_data_edited.swap(true, std::sync::atomic::Ordering::SeqCst) {
            log::info!("Verso's data was edited through the web app; it applies after a restart");
        }
    }
    /// True once the web app wrote into Verso's live data, until Verso
    /// starts again: Wi-Fi transfer offers Restart to apply and keeps its
    /// Books tab read-only.
    pub fn live_data_edited(&self) -> bool {
        self.live_data_edited.load(std::sync::atomic::Ordering::SeqCst)
    }
    /// Restart to apply: from now on nothing under the data folder is
    /// written, by this store, its clones or anything else that saves there
    /// (`atomic_bytes`). Verso is leaving so that it reads hand-edited data
    /// again, and its saves on the way out (screens, the library worker,
    /// the navigation and position writers, the dictionary service) would
    /// overwrite the edits. Never undone: the process exits.
    pub fn freeze(&self) {
        log::info!("not saving anything more in {}: restarting to apply edits", self.root.display());
        FROZEN.lock().unwrap_or_else(|e| e.into_inner()).push(self.root.clone());
    }
    /// Verso's data folder (`/mnt/us/verso/data` on the Kindle).
    pub fn root(&self) -> PathBuf {
        self.root.clone()
    }
    pub fn wordforms_dir(&self) -> PathBuf {
        self.wordforms.clone()
    }
    pub fn library_folders(&self) -> Vec<PathBuf> {
        folder_paths(self.settings(), std::env::var_os("VERSO_BOOKS"))
    }
    /// `VERSO_BOOKS` replaces the saved folder list (for development).
    pub fn library_folders_overridden() -> bool {
        std::env::var_os("VERSO_BOOKS").is_some()
    }
    /// Saves the folder list edited in Settings.
    pub fn save_library_folders(&self, folders: Vec<PathBuf>) -> Result<()> {
        self.update_settings(|settings| {
            settings.library_folders = Some(folders);
            settings.library_folder = None;
        })
        .map(|_| ())
    }
    #[cfg(test)]
    pub fn at(root: PathBuf) -> Self {
        let (sleep_pictures, sleep_cache) = beside(&root);
        Self {
            sleep_pictures,
            sleep_cache,
            wordforms: root.join("wordforms"),
            root,
            selected_home: Default::default(),
            opened_leader: Default::default(),
            settings_saves: Default::default(),
            settings_cache: Default::default(),
            settings_write: Default::default(),
            book_saves: Default::default(),
            bulk_saves: Default::default(),
            dictionary_service: Default::default(),
            dictionary_folder_revision: Default::default(),
            library_worker: Default::default(),
            updates: Default::default(),
            online: Default::default(),
            wifi: Default::default(),
            live_data_edited: Default::default(),
            color: crate::gfx::ColorMode::Gray8,
            panel: (0, 0),
            page_buttons: false,
            eclipse_waveforms: false,
            accelerometer: false,
            bluetooth: Default::default(),
            shown: std::sync::Arc::new(u8::MAX.into()),
        }
    }
    fn book_path(&self, id: &str) -> PathBuf {
        self.root.join("books").join(format!("{id}.json"))
    }
}
/// Sleep picture folders beside a data folder, as on the Kindle
/// (`verso/data` → `verso/sleep`, `verso/cache/sleep`).
fn beside(root: &Path) -> (PathBuf, PathBuf) {
    let up = root.parent().unwrap_or(root);
    (up.join("sleep"), up.join("cache").join("sleep"))
}
pub fn book_id(path: &Path) -> Result<String> {
    let mut hash = 0xcbf29ce484222325u64;
    let name = path.file_name().context("book has no filename")?.as_encoded_bytes();
    for &b in name.iter().chain([0].iter()).chain(std::fs::metadata(path)?.len().to_le_bytes().iter()) {
        hash = (hash ^ b as u64).wrapping_mul(0x100000001b3);
    }
    Ok(format!("{hash:016x}"))
}
/// Normalizes settings and enforces a valid mDNS hostname label.
fn normalize_settings(mut s: Settings) -> Settings {
    s.normalize();
    if !verso_mdns::valid_label(&s.hostname) {
        s.hostname = verso_mdns::DEFAULT_LABEL.to_owned();
    }
    s
}

/// Reads settings field by field when the whole file doesn't parse, so one
/// invalid value (a typo in a hand-edited enum) resets only that setting.
fn read_settings(path: &Path) -> Settings {
    let Some(serde_json::Value::Object(mut fields)) = read::<serde_json::Value>(path) else {
        return Settings::default();
    };
    let legacy = LegacyDarkVariant::find(&fields);
    let mut settings = match serde_json::from_value::<Settings>(serde_json::Value::Object(fields.clone())) {
        Ok(s) => s,
        Err(e) => {
            log::warn!("ignoring invalid {}: {e}", path.display());
            fields.retain(|key, value| {
                let single = serde_json::Map::from_iter([(key.clone(), value.clone())]);
                let ok = serde_json::from_value::<Settings>(serde_json::Value::Object(single)).is_ok();
                if !ok {
                    log::warn!("ignoring invalid setting {key} in {}", path.display());
                }
                ok
            });
            serde_json::from_value(serde_json::Value::Object(fields)).unwrap_or_default()
        }
    };
    if let Some(legacy) = legacy {
        legacy.migrate(&mut settings);
    }
    settings
}

/// The five-way dark refresh picker that the `dark_*` settings replaced,
/// read once from older files; `Settings` no longer writes it.
#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
enum LegacyDarkVariant {
    A,
    B,
    C,
    #[serde(alias = "c-partial")]
    CPartial,
    Reagl,
}
impl LegacyDarkVariant {
    /// The old key, unless the file already has any of the new ones
    /// (`dark_rendering` too, which later builds dropped).
    fn find(fields: &serde_json::Map<String, serde_json::Value>) -> Option<Self> {
        const NEW: [&str; 5] =
            ["dark_page_flash", "dark_chapter_flash", "dark_pictures", "dark_full_updates", "dark_rendering"];
        if NEW.iter().any(|key| fields.contains_key(*key)) {
            return None;
        }
        serde_json::from_value(fields.get("dark_variant")?.clone()).ok()
    }
    fn migrate(self, s: &mut Settings) {
        // The rendering each one picked is the panel's choice now.
        s.dark_full_updates = matches!(self, Self::B | Self::C);
    }
}
pub(crate) fn read<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    match std::fs::read(path) {
        Ok(bytes) => match serde_json::from_slice(&bytes) {
            Ok(s) => Some(s),
            Err(e) => {
                log::warn!("ignoring invalid {}: {e}", path.display());
                None
            }
        },
        Err(e) => {
            if e.kind() != std::io::ErrorKind::NotFound {
                log::warn!("reading {}: {e}", path.display());
            }
            None
        }
    }
}
/// Reads a file about to be rewritten. Unlike `read`, only a missing file
/// is None: one that can't be read is an error, so a passing I/O failure
/// never turns a whole history into the default. A file that doesn't parse
/// is set aside as `<name>.bad` (it's lost either way) and read as missing.
pub(crate) fn read_to_edit<T: serde::de::DeserializeOwned>(path: &Path) -> Result<Option<T>> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(anyhow::Error::from(e).context(format!("reading {}", path.display()))),
    };
    match serde_json::from_slice(&bytes) {
        Ok(value) => Ok(Some(value)),
        Err(e) => {
            let mut bad = path.as_os_str().to_owned();
            bad.push(".bad");
            log::warn!("setting aside invalid {}: {e}", path.display());
            std::fs::rename(path, &bad).with_context(|| format!("setting aside invalid {}", path.display()))?;
            Ok(None)
        }
    }
}
pub(crate) fn atomic(path: &Path, value: &impl Serialize) -> Result<()> {
    atomic_bytes(path, &serde_json::to_vec(value)?)
}
/// Data folders frozen by `Store::freeze`. A list of folders, not one
/// switch, so tests with their own folders don't affect each other.
static FROZEN: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());

/// Whether `path` is in a frozen data folder: its save is skipped.
fn frozen(path: &Path) -> bool {
    let frozen = FROZEN.lock().unwrap_or_else(|e| e.into_inner());
    if frozen.is_empty() || !frozen.iter().any(|root| path.starts_with(root)) {
        return false;
    }
    log::debug!("not saving {}: restarting to apply edits", path.display());
    true
}

/// Folders `atomic_bytes` has written to, and whether each takes a
/// directory fsync. Every page turn saves a record, and on the Kindle's FUSE
/// storage each check is a round trip, so they are made once per folder.
static FOLDERS: std::sync::Mutex<std::collections::BTreeMap<PathBuf, bool>> =
    std::sync::Mutex::new(std::collections::BTreeMap::new());

fn tmp_path(path: &Path) -> PathBuf {
    let mut tmp = path.as_os_str().to_os_string();
    tmp.push(".tmp");
    PathBuf::from(tmp)
}

/// Syncs `parent` so renames inside it are durable, caching whether `parent`
/// accepts directory fsync (FAT/FUSE on the Kindle may return `EINVAL`/`ENOSYS`).
fn sync_dir(parent: &Path, known: Option<bool>) -> Result<()> {
    let syncs = known.unwrap_or(true)
        && match std::fs::File::open(parent)?.sync_all() {
            Ok(()) => true,
            Err(e) if matches!(e.raw_os_error(), Some(libc::EINVAL | libc::ENOSYS)) => false,
            Err(e) => return Err(e.into()),
        };
    if known != Some(syncs) {
        FOLDERS.lock().unwrap_or_else(|e| e.into_inner()).insert(parent.to_owned(), syncs);
    }
    Ok(())
}

#[cfg(test)]
thread_local! {
    static BATCH_SYNCS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn batch_sync_count() -> usize {
    BATCH_SYNCS.with(std::cell::Cell::get)
}

/// Flushes dirty data written to `dir` before a multi-file batch rename.
fn sync_batch_data(dir: &Path) -> Result<()> {
    #[cfg(test)]
    BATCH_SYNCS.with(|n| n.set(n.get() + 1));
    crate::platform::storage::sync_storage(dir)
}

/// Every record under the data folder is written here (or by `atomic` /
/// `atomic_batch`), so `Store::freeze` stops all of them at once.
pub(crate) fn atomic_bytes(path: &Path, bytes: &[u8]) -> Result<()> {
    if frozen(path) {
        return Ok(());
    }
    let parent = path.parent().context("record has no parent directory")?;
    let mut known = FOLDERS.lock().unwrap_or_else(|e| e.into_inner()).get(parent).copied();
    if known.is_none() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = tmp_path(path);
    let mut f = match std::fs::File::create(&tmp) {
        // Removed since it was last written to.
        Err(e) if known.is_some() && e.kind() == std::io::ErrorKind::NotFound => {
            known = None;
            std::fs::create_dir_all(parent)?;
            std::fs::File::create(&tmp)?
        }
        f => f?,
    };
    if let Err(e) = f.write_all(bytes).and_then(|()| f.sync_all()) {
        drop(f);
        let _ = std::fs::remove_file(&tmp);
        return Err(e.into());
    }
    drop(f);
    if let Err(e) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e.into());
    }
    sync_dir(parent, known)
}

/// Writes `files` (unique `(filename, bytes)` pairs inside `dir`) with one data
/// durability barrier before any rename:
/// 1. Write every `<name>.tmp` without per-file fsync.
/// 2. Flush data once (`f.sync_all()` for a single file, or `sync_batch_data`
///    for multiple files) so no crash can expose a partial final file.
/// 3. Rename `<name>.tmp` → `<name>` in order, stopping at the first error and
///    removing all unrenamed `.tmp` files.
/// 4. Sync `dir` once (respecting the cached `FOLDERS` dir-sync check).
///
/// Returns `(written, error)` where `written` is how many files were renamed
/// into place and `error` carries the failing file index (`None` for a batch or
/// directory sync failure).
pub(crate) fn atomic_batch(dir: &Path, files: &[(String, Vec<u8>)]) -> (usize, Option<(Option<usize>, anyhow::Error)>) {
    atomic_batch_with_progress(dir, files, &mut |_, _| {})
}

fn atomic_batch_with_progress(
    dir: &Path,
    files: &[(String, Vec<u8>)],
    progress: &mut dyn FnMut(usize, usize),
) -> (usize, Option<(Option<usize>, anyhow::Error)>) {
    if files.is_empty() {
        return (0, None);
    }
    let total = files.len();
    if frozen(dir) {
        progress(total, total);
        return (total, None);
    }
    if let [(name, bytes)] = files {
        return match atomic_bytes(&dir.join(name), bytes) {
            Ok(()) => {
                progress(1, 1);
                (1, None)
            }
            Err(e) => (0, Some((Some(0), e))),
        };
    }

    let mut known = FOLDERS.lock().unwrap_or_else(|e| e.into_inner()).get(dir).copied();
    let mut dir_created = false;
    if known.is_none() {
        if let Err(e) = std::fs::create_dir_all(dir) {
            return (0, Some((Some(0), e.into())));
        }
        dir_created = true;
    }

    let mut staged: Vec<(PathBuf, PathBuf)> = Vec::with_capacity(files.len());
    for (i, (name, bytes)) in files.iter().enumerate() {
        let path = dir.join(name);
        let tmp = tmp_path(&path);
        let mut f = match std::fs::File::create(&tmp) {
            Err(e) if !dir_created && e.kind() == std::io::ErrorKind::NotFound => {
                known = None;
                dir_created = true;
                match std::fs::create_dir_all(dir).and_then(|()| std::fs::File::create(&tmp)) {
                    Ok(f) => f,
                    Err(e) => {
                        for (t, _) in &staged {
                            let _ = std::fs::remove_file(t);
                        }
                        return (0, Some((Some(i), e.into())));
                    }
                }
            }
            Ok(f) => f,
            Err(e) => {
                for (t, _) in &staged {
                    let _ = std::fs::remove_file(t);
                }
                return (0, Some((Some(i), e.into())));
            }
        };
        if let Err(e) = f.write_all(bytes) {
            drop(f);
            let _ = std::fs::remove_file(&tmp);
            for (t, _) in &staged {
                let _ = std::fs::remove_file(t);
            }
            return (0, Some((Some(i), e.into())));
        }
        staged.push((tmp, path));
    }

    if let Err(e) = sync_batch_data(dir) {
        for (t, _) in &staged {
            let _ = std::fs::remove_file(t);
        }
        return (0, Some((None, e)));
    }

    let mut written = 0;
    let mut rename_error = None;
    for (i, (tmp, path)) in staged.iter().enumerate() {
        if let Err(e) = std::fs::rename(tmp, path) {
            for (leftover, _) in &staged[i..] {
                let _ = std::fs::remove_file(leftover);
            }
            rename_error = Some((Some(i), e.into()));
            break;
        }
        written += 1;
        progress(written, total);
    }

    if written > 0 {
        let dir_sync = sync_dir(dir, known);
        if rename_error.is_none()
            && let Err(e) = dir_sync
        {
            return (written, Some((None, e)));
        }
    }
    (written, rename_error)
}
/// The user's storage (`platform::storage::DevicePaths::storage`).
pub fn storage_root() -> Option<PathBuf> {
    crate::platform::storage::paths().storage.clone()
}
/// Every Kindle has `documents`; setup finds the other folders with books.
pub fn default_library_folders() -> Vec<PathBuf> {
    crate::platform::storage::paths().library_folders.clone()
}

impl BookState {
    pub fn presented(&mut self, p: &position::Presented, fresh_open: bool) {
        self.position = p.position.clone();
        self.page = p.page;
        self.progress = p.progress;
        self.last_opened = p.at;
        if p.speed.is_some() {
            self.reading_speed = p.speed;
        }
        // Finished is sticky: opening a finished book to look something up
        // keeps it.
        if fresh_open {
            self.hidden_from_continue = false;
        }
    }
    /// Marks the book finished or unfinished at `now`, ending any re-read.
    /// False when nothing changed: already in that state and not re-reading.
    pub fn mark_finished(&mut self, finished: bool, now: u64) -> bool {
        if self.finished == finished && !self.rereading {
            return false;
        }
        self.finished = finished;
        self.status_at = now;
        self.rereading = false;
        true
    }
    /// Whether the book belongs in Continue reading: it has a place, isn't
    /// hidden, and is unfinished or being re-read.
    pub fn continues(&self) -> bool {
        !self.position.0.is_empty() && !self.hidden_from_continue && (!self.finished || self.rereading)
    }
    /// Finished and not being re-read: the solid 100% bar.
    pub fn done(&self) -> bool {
        self.finished && !self.rereading
    }
}

/// Adds `folder` to `folders`, replacing folders inside it. None when it is
/// already part of the library (listed, or inside a listed folder).
pub fn with_folder(folders: &[PathBuf], folder: &Path) -> Option<Vec<PathBuf>> {
    let folder = normalize(folder);
    if folders.iter().any(|f| folder.starts_with(normalize(f))) {
        return None;
    }
    let mut result: Vec<_> = folders.iter().filter(|f| !normalize(f).starts_with(&folder)).cloned().collect();
    result.push(folder);
    Some(result)
}

fn folder_paths(settings: Settings, override_folders: Option<std::ffi::OsString>) -> Vec<PathBuf> {
    let folders = override_folders
        .map(|value| std::env::split_paths(&value).collect())
        .or(settings.library_folders)
        .or_else(|| settings.library_folder.map(|p| vec![p]))
        .unwrap_or_else(default_library_folders);
    let mut resolved = Vec::new();
    for folder in folders {
        let folder =
            if folder.is_relative() { std::env::current_dir().unwrap_or_default().join(folder) } else { folder };
        if !resolved.contains(&folder) {
            resolved.push(folder);
        }
    }
    distinct_roots(&resolved)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn koreader_seen_round_trips_and_is_left_out_when_unset() -> Result<()> {
        let plain = serde_json::to_string(&BookState::default())?;
        assert!(!plain.contains("koreader"), "{plain}");
        let seen = crate::koreader::Seen { modified: 1763800000, position: Position("/body/p[3]".into()) };
        let state = BookState { koreader_seen: Some(seen.clone()), ..Default::default() };
        let restored: BookState = serde_json::from_str(&serde_json::to_string(&state)?)?;
        assert_eq!(restored.koreader_seen, Some(seen));
        Ok(())
    }
    #[test]
    fn existing_settings_default_to_stack_and_round_trip() -> Result<()> {
        // The removed sleep screen choice is ignored in existing files.
        let mut settings: Settings = serde_json::from_str(r#"{"footer":false,"sleep_screen":"amazon"}"#)?;
        settings.normalize();
        assert_eq!(settings.folder_preview, FolderPreview::Stack);
        assert!(settings.koreader_progress, "KOReader progress is on by default, in existing files too");
        assert_eq!(
            (settings.sleep_show, settings.sleep_order, settings.sleep_fit, settings.sleep_background),
            (SleepShow::BookCover, SleepOrder::Shuffle, SleepFit::Fill, SleepBackground::Transparent)
        );
        // Covers is disabled: a saved choice reads as Stack.
        let mut covers: Settings = serde_json::from_str(r#"{"folder_preview":"covers"}"#)?;
        covers.normalize();
        assert_eq!(covers.folder_preview, FolderPreview::Stack);
        assert!(!settings.page_layout.bottom.on);
        let restored: Settings = serde_json::from_slice(&serde_json::to_vec(&settings)?)?;
        for mode in FolderPreview::ALL {
            settings.folder_preview = mode;
            let restored: Settings = serde_json::from_slice(&serde_json::to_vec(&settings)?)?;
            assert_eq!(restored.folder_preview, mode);
        }
        assert!(!restored.page_layout.bottom.on);
        Ok(())
    }
    #[test]
    fn drawer_tiles_keep_the_old_set_in_old_files_and_are_fixed_on_read() -> Result<()> {
        let read = |json: &str| serde_json::from_str::<Settings>(json).map(|s| s.drawer_tiles);
        assert_eq!(read("{}")?, LEGACY_DRAWER_TILES, "existing users keep SSH");
        assert_eq!(Settings::default().drawer_tiles, DRAWER_TILES, "new installs");
        assert_eq!(Settings::default().drawer_tiles.len(), 7);
        let json = serde_json::to_value(Settings::default())?;
        assert_eq!(
            json["drawer_tiles"],
            serde_json::json!(["wifi", "bluetooth", "dark_mode", "orientation", "refresh", "transfer", "settings"])
        );
        // Unknown names and repeats go, Settings moves (or is added) last.
        let wild = r#"{"drawer_tiles":["report","settings","shiny","wifi","report",7,"dark_mode"],"page_flash":3}"#;
        assert_eq!(read(wild)?, [Tile::Report, Tile::Wifi, Tile::DarkMode, Tile::Settings]);
        assert_eq!(read(r#"{"drawer_tiles":["sleep"]}"#)?, [Tile::Sleep, Tile::Settings]);
        assert_eq!(read(r#"{"drawer_tiles":[]}"#)?, [Tile::Settings]);
        // Not a list: as if missing, and the rest of the file still reads.
        let s: Settings = serde_json::from_str(r#"{"drawer_tiles":"wifi","page_flash":3}"#)?;
        assert_eq!((s.drawer_tiles.as_slice(), s.page_flash), (LEGACY_DRAWER_TILES.as_slice(), 3));
        // Cut to 8 with Settings; Bluetooth doesn't count.
        let all = r#"{"drawer_tiles":["exit","wifi","ssh","dark_mode","orientation","refresh","transfer","sleep","report","settings"]}"#;
        assert_eq!(
            read(all)?,
            [
                Tile::Exit,
                Tile::Wifi,
                Tile::Ssh,
                Tile::DarkMode,
                Tile::Orientation,
                Tile::Refresh,
                Tile::Transfer,
                Tile::Settings
            ]
        );
        let with_bluetooth = r#"{"drawer_tiles":["exit","wifi","ssh","dark_mode","bluetooth","orientation","refresh","transfer","sleep"]}"#;
        assert_eq!(
            read(with_bluetooth)?,
            [
                Tile::Exit,
                Tile::Wifi,
                Tile::Ssh,
                Tile::DarkMode,
                Tile::Bluetooth,
                Tile::Orientation,
                Tile::Refresh,
                Tile::Transfer,
                Tile::Settings
            ]
        );
        Ok(())
    }
    #[test]
    fn one_invalid_setting_resets_only_itself() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("verso-settings-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let path = dir.join("settings.json");
        std::fs::write(
            &path,
            r#"{"series_badges":"yes","page_flash":7,"developer":true,"library_view":"shelf","library_progress_style":"wavy"}"#,
        )?;
        let s = read_settings(&path);
        assert_eq!(s.series_badges, Settings::default().series_badges);
        assert_eq!(s.library_view, LibraryView::Tiles);
        assert_eq!(s.library_progress_style, ProgressStyle::Solid);
        assert_eq!(s.page_flash, 7);
        assert!(s.developer);
        // Saved orientations keep their names; an unknown one (a newer
        // build's, after a rollback) falls back to portrait alone.
        for (name, orientation) in [
            ("portrait", Orientation::Portrait),
            ("landscape", Orientation::Landscape),
            ("portrait_flipped", Orientation::PortraitFlipped),
            ("landscape_flipped", Orientation::LandscapeFlipped),
        ] {
            std::fs::write(&path, format!(r#"{{"orientation":"{name}","page_flash":7}}"#))?;
            assert_eq!(read_settings(&path).orientation, orientation);
            assert_eq!(serde_json::to_value(orientation)?, name);
        }
        std::fs::write(&path, r#"{"orientation":"sideways","page_flash":7}"#)?;
        let s = read_settings(&path);
        assert_eq!((s.orientation, s.page_flash), (Orientation::Portrait, 7));
        // A removed setting (the motion probe's log_motion) is ignored.
        std::fs::write(&path, r#"{"log_motion":true,"auto_rotate":true,"page_flash":7}"#)?;
        let s = read_settings(&path);
        assert_eq!((s.auto_rotate, s.page_flash), (true, 7));
        std::fs::write(&path, "not json")?;
        assert_eq!(read_settings(&path).page_flash, DEFAULT_PAGE_FLASH);
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }
    #[test]
    fn old_dark_variant_migrates_once_and_new_fields_win() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("settings.json");
        for (old, full_updates) in
            [("a", false), ("b", true), ("c", true), ("c_partial", false), ("c-partial", false), ("reagl", false)]
        {
            // An invalid neighbour takes the field-by-field path, which migrates too.
            for extra in ["", r#","series_badges":"nope""#] {
                std::fs::write(&path, format!(r#"{{"dark_variant":"{old}","page_flash":6{extra}}}"#))?;
                let s = read_settings(&path);
                assert_eq!((s.dark_full_updates, s.page_flash), (full_updates, 6), "{old}");
                assert_eq!(
                    (s.dark_pictures, s.dark_page_flash, s.dark_chapter_flash),
                    (DarkPictures::Changed, None, false)
                );
                let json = serde_json::to_string(&s)?;
                assert!(!json.contains("dark_variant"), "{json}");
            }
        }
        // Any new field means the old key is stale.
        std::fs::write(&path, r#"{"dark_variant":"c","dark_pictures":"full"}"#)?;
        let s = read_settings(&path);
        assert_eq!((s.dark_full_updates, s.dark_pictures), (false, DarkPictures::Full));
        for newer in [r#""dark_page_flash":null"#, r#""dark_rendering":"driver_night""#] {
            std::fs::write(&path, format!(r#"{{"dark_variant":"b",{newer}}}"#))?;
            assert!(!read_settings(&path).dark_full_updates, "{newer}");
        }
        // A file from the builds with a Rendering row loads whole, and the
        // next write drops the row's value.
        std::fs::write(&path, r#"{"dark_rendering":"reagl","dark_full_updates":true,"page_flash":5}"#)?;
        let s = read_settings(&path);
        assert_eq!((s.dark_full_updates, s.page_flash), (true, 5));
        assert!(!serde_json::to_string(&s)?.contains("dark_rendering"));
        // The new fields round trip.
        let s = Settings {
            dark_page_flash: Some(12),
            dark_chapter_flash: true,
            dark_pictures: DarkPictures::NoFlash,
            dark_full_updates: true,
            ..Settings::default()
        };
        std::fs::write(&path, serde_json::to_vec(&s)?)?;
        assert_eq!(read_settings(&path).dark_refresh(), s.dark_refresh());
        assert_eq!(read_settings(&path).dark_page_flash, Some(12));
        Ok(())
    }
    #[test]
    fn old_footer_and_margins_migrate_once_and_are_not_written() -> Result<()> {
        let old = r#"{"typography":{"font":"Literata","size_pt":11.0,"spacing":0,"margins":2,"justify":false},"footer":false}"#;
        let mut settings: Settings = serde_json::from_str(old)?;
        settings.normalize();
        assert_eq!(settings.page_layout.margins.sides, 10);
        assert!(!settings.page_layout.bottom.on);
        assert_eq!(settings.page_layout.progress, crate::page_layout::ProgressLine::Off, "the footer off had no line");
        assert_eq!(
            (settings.typography.size_pt, settings.typography.alignment),
            (11.0, crate::document::Alignment::Book)
        );
        let json = serde_json::to_string(&settings)?;
        assert!(!json.contains("footer") && !json.contains(r#""margins":2"#), "{json}");
        let mut restored: Settings = serde_json::from_str(&json)?;
        restored.normalize();
        assert_eq!(restored.page_layout, settings.page_layout);
        // Normal margins and the footer on are exactly the new defaults.
        let mut normal: Settings = serde_json::from_str(r#"{"typography":{"margins":1},"footer":true}"#)?;
        normal.normalize();
        assert_eq!(
            normal.page_layout,
            PageLayout {
                margins: crate::page_layout::Margins { sides: 7, ..Default::default() },
                ..PageLayout::default()
            }
        );
        // Files migrated before lines could stand alone keep a hidden line
        // hidden; a standalone line saved since then is kept.
        let migrated = r#"{"page_layout":{"bottom":{"on":false,"slots":[null,null,null]},"progress":"bottom"}}"#;
        let mut migrated: Settings = serde_json::from_str(migrated)?;
        migrated.normalize();
        assert_eq!(migrated.page_layout.progress, crate::page_layout::ProgressLine::Off);
        migrated.page_layout.progress = crate::page_layout::ProgressLine::Bottom;
        let mut restored: Settings = serde_json::from_str(&serde_json::to_string(&migrated)?)?;
        restored.normalize();
        assert_eq!(restored.page_layout, migrated.page_layout);
        // Out-of-range margins are clamped.
        let mut wild: Settings = serde_json::from_str(r#"{"page_layout":{"margins":{"sides":1,"top":50}}}"#)?;
        wild.normalize();
        assert_eq!((wild.page_layout.margins.sides, wild.page_layout.margins.top), (2, 20));
        Ok(())
    }
    #[test]
    fn reader_settings_default_and_round_trip() -> Result<()> {
        let mut settings: Settings = serde_json::from_str(r#"{"footer":true}"#)?;
        assert_eq!((settings.page_flash, settings.tap_zones, settings.bookmark_corner), (0, TapZones::Standard, true));
        settings.page_flash = 6;
        settings.tap_zones = TapZones::Mirrored;
        settings.bookmark_corner = false;
        let json = serde_json::to_string(&settings)?;
        assert!(json.contains(r#""tap_zones":"mirrored""#), "{json}");
        let restored: Settings = serde_json::from_str(&json)?;
        assert_eq!((restored.page_flash, restored.tap_zones, restored.bookmark_corner), (6, TapZones::Mirrored, false));
        // The daily goal starts off, round-trips and snaps to an offered one.
        assert_eq!(restored.daily_reading_goal_mins, 0);
        let goal = |mins: u32| -> Result<u32> {
            let mut s: Settings = serde_json::from_str(&serde_json::to_string(&Settings {
                daily_reading_goal_mins: mins,
                ..Settings::default()
            })?)?;
            s.normalize();
            Ok(s.daily_reading_goal_mins)
        };
        assert_eq!([goal(45)?, goal(20)?, goal(7)?, goal(500)?], [45, 15, 0, 60]);
        Ok(())
    }
    #[test]
    fn text_shaping_defaults_to_light_and_round_trips() -> Result<()> {
        let mut settings: Settings = serde_json::from_str(r#"{"footer":true}"#)?;
        assert_eq!(settings.text_shaping, TextShaping::Light, "existing settings switch to light");
        settings.text_shaping = TextShaping::FreeType;
        let json = serde_json::to_string(&settings)?;
        assert!(json.contains(r#""text_shaping":"freetype""#), "{json}");
        assert_eq!(serde_json::from_str::<Settings>(&json)?.text_shaping, TextShaping::FreeType);
        let full: Settings = serde_json::from_str(r#"{"text_shaping":"full"}"#)?;
        assert_eq!(full.text_shaping, TextShaping::Full);
        Ok(())
    }
    #[test]
    fn adding_folders_skips_covered_ones_and_absorbs_subfolders() {
        let folders = vec![PathBuf::from("/mnt/us/documents"), PathBuf::from("/mnt/us/books/Tolkien")];
        assert_eq!(with_folder(&folders, Path::new("/mnt/us/documents")), None);
        assert_eq!(with_folder(&folders, Path::new("/mnt/us/documents/Fiction")), None);
        assert_eq!(
            with_folder(&folders, Path::new("/mnt/us/books")),
            Some(vec![PathBuf::from("/mnt/us/documents"), PathBuf::from("/mnt/us/books")])
        );
        // A shared prefix that isn't a parent folder is a different folder.
        assert_eq!(with_folder(&folders, Path::new("/mnt/us/doc")).map(|f| f.len()), Some(3));
    }
    #[test]
    fn freezing_stops_every_save_in_that_data_folder_only() -> Result<()> {
        let frozen = tempfile::tempdir()?;
        let other = tempfile::tempdir()?;
        let store = Store::at(frozen.path().to_path_buf());
        let elsewhere = Store::at(other.path().to_path_buf());
        store.save_book("kept", &BookState::default())?;
        assert!(!store.live_data_edited());
        store.clone().note_live_data_edit();
        assert!(store.live_data_edited(), "clones share it");
        store.clone().freeze();
        store.save_settings(&Settings::default())?;
        store.save_library(&LibraryIndex::default())?;
        store.save_navigation(&Navigation::default())?;
        store.save_book("new", &BookState::default())?;
        let (written, err) = store
            .save_books(&[("b1".into(), BookState::default()), ("b2".into(), BookState::default())], &mut |_, _| {});
        assert_eq!((written, err.is_none()), (2, true));
        store.remove_book("kept")?;
        store.save_dictionary_folders(&[])?;
        for name in [
            "settings.json",
            "library.json",
            "library-navigation.json",
            "books/new.json",
            "books/b1.json",
            "books/b2.json",
            "dictionary-folders.json",
        ] {
            assert!(!frozen.path().join(name).exists(), "{name} was written");
        }
        assert!(frozen.path().join("books/kept.json").exists(), "nor removed");
        elsewhere.save_settings(&Settings::default())?;
        assert!(other.path().join("settings.json").exists(), "another data folder still saves");
        assert!(!elsewhere.live_data_edited());
        Ok(())
    }
    #[test]
    fn edits_set_aside_an_invalid_book_record_and_stop_at_an_unreadable_one() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = Store::at(dir.path().to_path_buf());
        std::fs::create_dir_all(dir.path().join("books"))?;
        assert!(store.book_to_edit("missing")?.position.0.is_empty());
        std::fs::write(dir.path().join("books/bad.json"), "{not json")?;
        assert!(store.book_to_edit("bad")?.position.0.is_empty());
        assert_eq!(std::fs::read(dir.path().join("books/bad.json.bad"))?, b"{not json");
        // Not a passing failure to read as a new book, and overwrite.
        std::fs::create_dir(dir.path().join("books/locked.json"))?;
        assert!(store.book_to_edit("locked").is_err());
        Ok(())
    }
    #[test]
    fn settings_are_cached_across_clones_and_updated_on_save() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = Store::at(dir.path().to_path_buf());
        let clone = store.clone();
        std::fs::write(dir.path().join("settings.json"), r#"{"page_flash":12,"hostname":"bad host!"}"#)?;
        let initial = store.settings();
        assert_eq!(initial.page_flash, 12);
        assert_eq!(initial.hostname, verso_mdns::DEFAULT_LABEL);
        // External edits on disk are not re-read once cached.
        std::fs::write(dir.path().join("settings.json"), r#"{"page_flash":3}"#)?;
        assert_eq!(clone.settings().page_flash, 12);
        // Saving updates the cache across clones and normalizes the hostname.
        let updated = Settings { page_flash: 4, hostname: "still bad!".into(), ..initial };
        store.save_settings(&updated)?;
        let read_back = clone.settings();
        assert_eq!(read_back.page_flash, 4);
        assert_eq!(read_back.hostname, verso_mdns::DEFAULT_LABEL);
        // A failed save leaves the cached settings untouched.
        std::fs::remove_file(dir.path().join("settings.json"))?;
        std::fs::create_dir_all(dir.path().join("settings.json"))?;
        let bad = Settings { page_flash: 99, ..read_back };
        assert!(store.save_settings(&bad).is_err());
        assert_eq!(clone.settings().page_flash, 4);
        Ok(())
    }
    #[test]
    fn saving_settings_is_noticed_by_clones() -> Result<()> {
        let root = std::env::temp_dir().join(format!("verso-store-saves-{}", std::process::id()));
        let store = Store::at(root.clone());
        let other = store.clone();
        let before = other.settings_saves();
        store.save_library_folders(vec!["/books".into()])?;
        assert_ne!(other.settings_saves(), before);
        assert_eq!(other.settings().library_folders, Some(vec![PathBuf::from("/books")]));
        std::fs::remove_dir_all(root)?;
        Ok(())
    }
    #[test]
    fn concurrent_update_settings_never_corrupts_or_loses_fields() -> Result<()> {
        use crate::library::sort::Sort;
        let dir = tempfile::tempdir()?;
        let store = Store::at(dir.path().to_path_buf());
        let rounds = 20usize;
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(3));
        let key = "12345678-1234-1234-1234-1234567890ab:fx";

        let s1 = store.clone();
        let b1 = barrier.clone();
        let t1 = std::thread::spawn(move || {
            b1.wait();
            (0..rounds)
                .map(|i| {
                    let sort = if i + 1 == rounds { Sort::Series } else { Sort::ALL[i % Sort::ALL.len()] };
                    s1.update_settings(|s| s.library_sort = sort).unwrap()
                })
                .collect::<Vec<_>>()
        });
        let s2 = store.clone();
        let b2 = barrier.clone();
        let t2 = std::thread::spawn(move || {
            b2.wait();
            (0..rounds).map(|_| s2.update_settings(|s| s.page_flash += 1).unwrap()).collect::<Vec<_>>()
        });
        let s3 = store.clone();
        let b3 = barrier.clone();
        let t3 = std::thread::spawn(move || {
            b3.wait();
            (0..rounds)
                .map(|i| {
                    let provider = if i + 1 == rounds { TranslateProvider::DeepL } else { TranslateProvider::Google };
                    s3.update_settings(|s| {
                        s.translate_provider = provider;
                        s.deepl_api_key = Some(key.to_owned());
                    })
                    .unwrap()
                })
                .collect::<Vec<_>>()
        });

        let mut pairs = Vec::new();
        for t in [t1, t2, t3] {
            pairs.extend(t.join().unwrap());
        }
        assert_eq!(pairs.len(), rounds * 3);
        let mut befores: Vec<u64> = pairs
            .iter()
            .map(|&(before, after)| {
                assert_eq!(after, before + 1);
                before
            })
            .collect();
        befores.sort_unstable();
        assert_eq!(befores, (0..(rounds * 3) as u64).collect::<Vec<_>>());
        assert_eq!(store.settings_saves(), (rounds * 3) as u64);

        // Both cached and freshly read settings on disk preserve every thread's edits.
        for settings in [store.settings(), Store::at(dir.path().to_path_buf()).settings()] {
            assert_eq!(settings.library_sort, Sort::Series);
            assert_eq!(settings.page_flash, DEFAULT_PAGE_FLASH + rounds as u32);
            assert_eq!(settings.translate_provider, TranslateProvider::DeepL);
            assert_eq!(settings.deepl_api_key.as_deref(), Some(key));
        }
        Ok(())
    }
    #[test]
    fn folder_lists_preserve_spaces_and_override_legacy_settings() {
        let mut settings = Settings { library_folder: Some("/old".into()), ..Default::default() };
        assert_eq!(folder_paths(settings.clone(), None), vec![PathBuf::from("/old")]);
        settings.library_folders =
            Some(vec!["/mnt/us/documents".into(), "/mnt/us/My Library".into(), "/mnt/us/My Library".into()]);
        assert_eq!(
            folder_paths(settings.clone(), None),
            vec![PathBuf::from("/mnt/us/documents"), PathBuf::from("/mnt/us/My Library")]
        );
        assert_eq!(
            folder_paths(settings, Some("/override one:/override two".into())),
            vec![PathBuf::from("/override one"), PathBuf::from("/override two")]
        );
    }
    #[test]
    fn records_survive_interrupted_writes_removed_folders_and_moves() -> Result<()> {
        let root = std::env::temp_dir().join(format!("verso-store-{}", std::process::id()));
        std::fs::create_dir_all(&root)?;
        let store = Store::at(root.join("data"));
        let s = BookState {
            position: Position("/body/p[5]/text().23".into()),
            page: 6,
            progress: 3210,
            last_opened: 42,
            ..BookState::default()
        };
        store.save_book("abc", &s)?;
        // Saves remember the folder; one removed since is made again.
        std::fs::remove_dir_all(store.book_path("abc").parent().unwrap())?;
        store.save_book("abc", &s)?;
        std::fs::write(store.book_path("abc").with_extension("json.tmp"), b"{broken")?;
        assert_eq!(store.book("abc").position, s.position);
        assert_eq!(store.book("absent").progress, 0);
        store.save_settings(&Settings::default())?;
        assert_eq!(store.settings().typography, Typography::default());
        let a = root.join("a.epub");
        std::fs::write(&a, b"book")?;
        let id = book_id(&a)?;
        std::fs::create_dir_all(root.join("moved"))?;
        let b = root.join("moved/a.epub");
        std::fs::rename(&a, &b)?;
        assert_eq!(id, book_id(&b)?);
        std::fs::write(&b, b"different edition")?;
        assert_ne!(id, book_id(&b)?);
        std::fs::remove_dir_all(root)?;
        Ok(())
    }
    #[test]
    fn save_books_batches_cleans_up_tmp_files_and_uses_single_file_path_for_one() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = Store::at(dir.path().to_path_buf());
        let books_dir = dir.path().join("books");
        let tmp_files = || -> Vec<String> {
            std::fs::read_dir(&books_dir)
                .into_iter()
                .flatten()
                .flatten()
                .filter_map(|e| e.file_name().into_string().ok())
                .filter(|name| name.ends_with(".tmp"))
                .collect()
        };
        let state = |pos: &str| BookState { position: Position(pos.into()), ..Default::default() };

        // Empty batch does nothing.
        let before_syncs = batch_sync_count();
        assert_eq!(store.save_books(&[], &mut |_, _| {}).0, 0);
        assert_eq!((batch_sync_count(), store.book_saves(), store.bulk_saves()), (before_syncs, 0, 0));

        // Single-file batch uses f.sync_all() rather than sync_batch_data().
        let (written, err) = store.save_books(&[("solo".into(), state("/solo"))], &mut |_, _| {});
        assert_eq!((written, err.is_none()), (1, true));
        assert_eq!(batch_sync_count(), before_syncs, "single file must not trigger a batch sync");
        assert_eq!(store.book("solo").position.0, "/solo");
        assert!(tmp_files().is_empty());

        // Multi-file batch uses one batch sync and recovers if the cached folder was removed.
        std::fs::remove_dir_all(&books_dir)?;
        let (written, err) = store.save_books(
            &[("a".into(), state("/a")), ("b".into(), state("/b")), ("c".into(), state("/c"))],
            &mut |_, _| {},
        );
        assert_eq!((written, err.is_none()), (3, true));
        assert_eq!(batch_sync_count(), before_syncs + 1);
        assert_eq!((store.book("a").position.0.as_str(), store.book("c").position.0.as_str()), ("/a", "/c"));
        assert!(tmp_files().is_empty());

        // Phase 1 (.tmp create) failure writes nothing and cleans up earlier .tmp files.
        let blocked_tmp = books_dir.join("p1.json.tmp");
        std::fs::create_dir(&blocked_tmp)?;
        let (written, err) = store.save_books(
            &[("p0".into(), state("/p0")), ("p1".into(), state("/p1")), ("p2".into(), state("/p2"))],
            &mut |_, _| {},
        );
        assert_eq!(written, 0);
        assert!(err.unwrap().to_string().contains("p1"));
        assert!(store.book("p0").position.0.is_empty());
        assert!(!books_dir.join("p0.json.tmp").exists(), "staged .tmp removed");
        std::fs::remove_dir(&blocked_tmp)?;

        // Phase 3 (mid-batch rename) failure stops at first error and removes all unrenamed .tmp files.
        let blocked_dst = books_dir.join("m1.json");
        std::fs::create_dir_all(blocked_dst.join("in-the-way"))?;
        let (written, err) = store.save_books(
            &[("m0".into(), state("/m0")), ("m1".into(), state("/m1")), ("m2".into(), state("/m2"))],
            &mut |_, _| {},
        );
        assert_eq!(written, 1);
        assert!(err.unwrap().to_string().contains("m1"));
        assert_eq!(store.book("m0").position.0, "/m0");
        assert!(store.book("m2").position.0.is_empty(), "stopped on first rename failure");
        assert!(tmp_files().is_empty(), "unrenamed .tmp files removed");
        std::fs::remove_dir_all(&blocked_dst)?;

        // Retrying the remaining entries succeeds.
        let (written, err) =
            store.save_books(&[("m1".into(), state("/m1")), ("m2".into(), state("/m2"))], &mut |_, _| {});
        assert_eq!((written, err.is_none()), (2, true));
        assert_eq!((store.book("m1").position.0.as_str(), store.book("m2").position.0.as_str()), ("/m1", "/m2"));
        assert!(tmp_files().is_empty());
        Ok(())
    }
}
