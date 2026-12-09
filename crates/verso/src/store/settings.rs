//! `settings.json`: the user's settings, their defaults and the fixes
//! applied when an older or hand-edited file is read.
use super::{DarkPictures, DarkRefresh, Orientation, TapZones, TranslateProvider, read_to_edit};
use crate::document::{TextShaping, Typography};
use crate::library::format::TextFiles;
use crate::page_layout::{BarItem, PageLayout, PageNumbers};
use crate::screens::top_drawer::Tile;
use crate::ui::widgets::{KeyboardLayout, fix_keyboard_layouts};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub typography: Typography,
    /// Margins and the reader's top and bottom bars.
    pub page_layout: PageLayout,
    /// Which page numbering the reader uses outside the page bars. Missing in
    /// a saved file reads as `None`, which `normalize` migrates from the bars;
    /// read through `Settings::page_numbers()`.
    #[serde(default)]
    pub page_numbers: Option<PageNumbers>,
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
    /// Flip page-turn taps, swipes and wipe animation for RTL books.
    /// Settings → Reading → Tap zones.
    pub rtl_page_turns: bool,
    /// The device's page-turn buttons the other way round; remotes have their
    /// own mapping. Settings → Reading, on devices with buttons.
    pub swap_page_buttons: bool,
    /// The way the screen is turned when auto-rotate is off; auto turns
    /// don't change it.
    pub orientation: Orientation,
    /// Follow the motion sensor (`Platform::set_auto_rotate`), on all four
    /// sides or keeping portrait or landscape. Settings → Display and the
    /// drawer's rotation panel, on devices with the sensor; ignored
    /// elsewhere. Switching it off saves the current orientation. Older
    /// files hold `true` or `false`.
    #[serde(deserialize_with = "read_auto_rotate")]
    pub auto_rotate: AutoRotate,
    /// Page turns swipe across the screen (`EventCx::swipe`). Settings →
    /// Display, on Kindles whose display can (`Store::has_page_animation`);
    /// ignored elsewhere.
    pub page_animation: bool,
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
    /// Stretch book covers to fill their 2:3 frame without margins.
    /// Settings → Library.
    pub stretch_covers: bool,
    /// Library and Search items as cover tiles or rows of text, chosen in
    /// the sort menu.
    pub library_view: LibraryView,
    /// How the progress bars under library books look. Settings → Library →
    /// Progress bars, like the one below.
    pub library_progress_style: ProgressStyle,
    /// Each bar as long as its book (`Metadata::length`), not the full width.
    pub library_progress_by_length: bool,
    /// Show the Recent books (or Start reading) grid on Home. Settings → Library → Home.
    pub home_recent_books: bool,
    /// List `.txt` files as books. Settings → Library → Text files, like the one below.
    pub text_files: bool,
    /// The smallest `.txt` listed, in KB; 0 lists every size, at most
    /// `TextFiles::MAX_MIN_KB`.
    pub text_files_min_kb: u32,
    /// Show the Reading stats card on Home. Settings → Library → Home.
    pub home_reading_stats: bool,
    /// Untested Kindle models whose notice was dismissed
    /// (`DeviceModel::key`), so it shows once per model.
    pub untested_seen: Vec<String>,
    /// When a book opens, offer KOReader's newer position. Settings → Reading.
    pub koreader_progress: bool,
    /// Leave marked non-linear notes out of progress for books without their
    /// own choice. Settings → Reading.
    pub hide_notes: bool,
    /// Page turns from the main text jump over hidden sections (left out of
    /// progress). Settings → Reading.
    pub skip_hidden: bool,
    /// The lookup card's size in portrait as ⤢ last left it: it opens
    /// expanded until collapsed.
    pub dictionary_expanded: bool,
    /// The compact lookup card stays at the bottom (the right in landscape)
    /// rather than moving away from the word. Dictionaries → Lookup card.
    pub dictionary_at_bottom: bool,
    /// The language Translate translates into, in every book; unset until
    /// the reader chooses one, and nothing is translated before.
    pub translate_language: Option<String>,
    /// The light's levels where the hardware can't report them (Kobo,
    /// `Store::keeps_light`), saved when the Top Drawer closes; unset until
    /// the light is first changed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub light: Option<KeptLight>,
    /// Translation service: Google Translate (default) or DeepL.
    pub translate_provider: TranslateProvider,
    /// Optional DeepL API key (Free keys end with `:fx`). Omitted/redacted from
    /// problem reports (`report.sh`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deepl_api_key: Option<String>,
    /// Reading-position sync with a server; Off until set up. Settings →
    /// Reading → Progress sync. Read field by field (`sync::Config`).
    pub progress_sync: crate::sync::Config,
    /// First-time setup was finished or skipped; until then it shows over
    /// Home on every launch (`screens/setup.rs`).
    pub setup_done: bool,
    /// Light text on black across the whole app. Toggled from the Top Drawer.
    pub dark_mode: bool,
    /// Page turns between full flashes in dark mode; `None` uses
    /// `page_flash`. Settings → Display → Interface → Dark mode, like the rest below.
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
    /// How the sleep screen's book cover meets the screen's shape: Fit by
    /// default, unlike pictures, so covers look as they did before it.
    pub sleep_cover_fit: SleepFit,
    /// What shows through a sleep picture's see-through pixels.
    pub sleep_background: SleepBackground,
    /// The Top Drawer's tiles in drawer order, Settings last. A file without
    /// the key keeps the set from before tiles could be chosen (SSH
    /// included); new installs get `DRAWER_TILES`. Read forgivingly
    /// (`read_drawer_tiles`).
    #[serde(default = "legacy_drawer_tiles", deserialize_with = "read_drawer_tiles")]
    pub drawer_tiles: Vec<Tile>,
    /// Minutes a day the reader means to read, for Reading Stats' goal bar
    /// and streaks; 0 is off, at most `MAX_DAILY_GOAL_MINS`. Set in Reading Stats
    /// in 15 minute steps; a value off that grid is kept.
    pub daily_reading_goal_mins: u32,
    /// Group a day's sessions by book in Reading Stats' Calendar tab.
    pub stats_group_by_book: bool,
    /// Ask before exiting (about a running SSH server when there is one);
    /// off, exits never ask and SSH keeps running. Settings → Advanced.
    pub confirm_exit: bool,
    /// The on-screen keyboard's layouts, which Globe cycles; English alone
    /// for everyone until chosen. Settings → Display → Interface → Keyboard layouts.
    /// Read forgivingly (`read_keyboard_layouts`).
    #[serde(deserialize_with = "read_keyboard_layouts")]
    pub keyboard_layouts: Vec<KeyboardLayout>,
    /// What Highlight saves with: picking in a highlight's details or in the
    /// style picker (a long-press on Highlight) changes it, and so does
    /// Settings → Reading → Highlights.
    pub highlight: crate::annotations::Mark,
    /// The font that replaces Inter in the interface; `None` is Inter.
    /// Settings → Display → Interface → Interface font.
    pub ui_font: Option<UiFont>,
    /// Interface language code (`"en"`, `"ru"`, ...), matching a `.ftl` file in `locales/`.
    /// Settings → Display → Interface → Language.
    #[serde(default = "default_language")]
    pub language: String,
}

fn default_language() -> String {
    crate::i18n::DEFAULT_CODE.to_owned()
}

/// [`Settings::light`]: the platform's `Frontlight`, in its own scale.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeptLight {
    pub brightness: u8,
    /// `None` without warm LEDs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warmth: Option<u8>,
}

/// An interface font: its family name and file, from `FontFace`. The file
/// is kept because the first frame is drawn before the book worker has
/// listed the fonts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UiFont {
    pub name: String,
    pub file: PathBuf,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            typography: Typography::default(),
            page_layout: PageLayout::default(),
            page_numbers: Some(PageNumbers::Screen),
            legacy_footer: None,
            library_folder: None,
            library_folders: None,
            page_flash: DEFAULT_PAGE_FLASH,
            tap_zones: TapZones::Standard,
            bookmark_corner: true,
            rtl_page_turns: true,
            swap_page_buttons: false,
            orientation: Orientation::Portrait,
            auto_rotate: AutoRotate::Off,
            page_animation: false,
            developer: false,
            hostname: verso_mdns::DEFAULT_LABEL.to_owned(),
            text_shaping: TextShaping::default(),
            hanging_punctuation: true,
            check_updates: true,
            folder_preview: FolderPreview::default(),
            library_sort: Default::default(),
            series_badges: true,
            stretch_covers: false,
            library_view: LibraryView::default(),
            library_progress_style: ProgressStyle::default(),
            library_progress_by_length: false,
            home_recent_books: true,
            text_files: true,
            text_files_min_kb: TextFiles::DEFAULT_MIN_KB,
            home_reading_stats: true,
            untested_seen: Vec::new(),
            koreader_progress: true,
            hide_notes: false,
            skip_hidden: false,
            dictionary_expanded: true,
            dictionary_at_bottom: true,
            translate_language: None,
            light: None,
            translate_provider: TranslateProvider::default(),
            deepl_api_key: None,
            progress_sync: Default::default(),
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
            sleep_cover_fit: SleepFit::Fit,
            sleep_background: SleepBackground::default(),
            drawer_tiles: DRAWER_TILES.to_vec(),
            daily_reading_goal_mins: 0,
            stats_group_by_book: false,
            confirm_exit: false,
            keyboard_layouts: vec![KeyboardLayout::En],
            highlight: Default::default(),
            ui_font: None,
            language: default_language(),
        }
    }
}
impl Settings {
    /// Which page numbering the reader uses outside the page bars.
    pub fn page_numbers(&self) -> PageNumbers {
        self.page_numbers.unwrap_or(PageNumbers::Screen)
    }
    /// Which `.txt` files the library lists.
    pub fn text_files(&self) -> TextFiles {
        TextFiles { show: self.text_files, min_kb: self.text_files_min_kb }
    }
    /// The dark-mode waveform settings the platform needs.
    pub fn dark_refresh(&self) -> DarkRefresh {
        DarkRefresh { full_updates: self.dark_full_updates, pictures: self.dark_pictures }
    }
    /// Moves old fields into their replacements and clamps out-of-range values.
    pub fn normalize(&mut self) {
        self.page_layout.migrate(self.legacy_footer.take(), self.typography.legacy_margins.take());
        self.page_layout.normalize();
        if self.page_numbers.is_none() {
            let shows = |item| self.page_layout.shows(item);
            self.page_numbers = Some(if shows(BarItem::BookPage) && !shows(BarItem::PageTotal) {
                PageNumbers::Book
            } else {
                PageNumbers::Screen
            });
        }
        self.typography.normalize();
        if !FolderPreview::OFFERED.contains(&self.folder_preview) {
            self.folder_preview = FolderPreview::default();
        }
        self.deepl_api_key =
            self.deepl_api_key.as_deref().and_then(|key| crate::online::translate::parse_deepl_key(key).ok().flatten());
        if self.text_files_min_kb > TextFiles::MAX_MIN_KB {
            self.text_files_min_kb = TextFiles::DEFAULT_MIN_KB;
        }
        self.daily_reading_goal_mins = self.daily_reading_goal_mins.min(MAX_DAILY_GOAL_MINS);
        self.language = crate::i18n::normalize_code(&self.language).to_owned();
    }
}
/// The longest daily reading goal, in minutes: 8 hours. A longer saved one
/// reads as this.
pub const MAX_DAILY_GOAL_MINS: u32 = 8 * 60;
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
/// Three rows upright, two in landscape (`top_drawer::layout`). The tiles
/// only some devices show don't count (`fix_drawer_tiles`), so a saved list
/// can hold more.
pub const MAX_DRAWER_TILES: usize = 12;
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
/// most `MAX_DRAWER_TILES`, Settings included and the tiles not always
/// shown (`TileSupport`) not counted.
pub fn fix_drawer_tiles(tiles: impl IntoIterator<Item = Tile>) -> Vec<Tile> {
    let mut fixed = Vec::new();
    let mut counted = 1;
    for tile in tiles {
        if tile == Tile::Settings || fixed.contains(&tile) {
            continue;
        }
        if !matches!(tile, Tile::Bluetooth | Tile::PageAnimation | Tile::SwapPageButtons | Tile::Sync) {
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
/// Skips codes this build doesn't know (a newer build's layout, after a
/// rollback) and repeats, in the keyboard's order; English when none is
/// left or the value isn't a list.
fn read_keyboard_layouts<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Vec<KeyboardLayout>, D::Error> {
    let value = serde_json::Value::deserialize(d)?;
    let codes = value.as_array().map(Vec::as_slice).unwrap_or_default();
    Ok(fix_keyboard_layouts(codes.iter().filter_map(|code| KeyboardLayout::deserialize(code).ok())))
}
/// Which turns auto-rotate follows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoRotate {
    #[default]
    Off,
    /// Only the 180° turns that keep the screen portrait, so lying on your
    /// side doesn't turn it to landscape.
    Portrait,
    /// Only the 180° turns that keep it landscape.
    Landscape,
    /// All four sides.
    All,
}

impl AutoRotate {
    /// In the order Settings and the drawer offer them.
    pub const ALL: [AutoRotate; 4] = [AutoRotate::Off, AutoRotate::Portrait, AutoRotate::Landscape, AutoRotate::All];

    pub fn is_on(self) -> bool {
        self != AutoRotate::Off
    }

    /// Its name in Settings and the drawer (English fallback for domain/tests).
    #[cfg(test)]
    pub fn label(self) -> &'static str {
        match self {
            AutoRotate::Off => "Off",
            AutoRotate::Portrait => "Portrait",
            AutoRotate::Landscape => "Landscape",
            AutoRotate::All => "All",
        }
    }

    /// Whether it follows a turn to `o`.
    pub fn allows(self, o: Orientation) -> bool {
        match self {
            AutoRotate::Off => false,
            AutoRotate::Portrait => !o.is_landscape(),
            AutoRotate::Landscape => o.is_landscape(),
            AutoRotate::All => true,
        }
    }

    /// Where the screen goes when it's on: the way the device is held when
    /// that is allowed, else `current` when that is, else upright on the
    /// kept axis. Off keeps `current`.
    pub fn pick(self, held: Option<Orientation>, current: Orientation) -> Orientation {
        match self {
            AutoRotate::Off => current,
            _ => match held.filter(|&o| self.allows(o)) {
                Some(o) => o,
                None if self.allows(current) => current,
                None if self == AutoRotate::Landscape => Orientation::Landscape,
                None => Orientation::Portrait,
            },
        }
    }
}

/// Older files' `true` is All and `false` Off; an unknown value (a newer
/// build's, after a rollback) is Off.
fn read_auto_rotate<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<AutoRotate, D::Error> {
    let value = serde_json::Value::deserialize(d)?;
    Ok(match value {
        serde_json::Value::Bool(true) => AutoRotate::All,
        v => AutoRotate::deserialize(v).unwrap_or_default(),
    })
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
/// Normalizes settings and enforces a valid mDNS hostname label.
pub(super) fn normalize_settings(mut s: Settings) -> Settings {
    s.normalize();
    if !verso_mdns::valid_label(&s.hostname) {
        s.hostname = verso_mdns::DEFAULT_LABEL.to_owned();
    }
    s
}

/// Reads settings field by field when the whole file doesn't parse, so one
/// invalid value (a typo in a hand-edited enum) resets only that setting.
/// A missing file is the defaults, and so is one that isn't a JSON object,
/// set aside as `settings.json.bad`. One that can't be read is an error, so
/// the next save doesn't write the defaults over it (`read_to_edit`).
pub(super) fn read_settings(path: &Path) -> anyhow::Result<Settings> {
    let Some(mut fields) = read_to_edit::<serde_json::Map<String, serde_json::Value>>(path)? else {
        return Ok(Settings::default());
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
    Ok(settings)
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

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;

    #[test]
    fn existing_settings_default_to_stack_and_round_trip() -> Result<()> {
        // The removed sleep screen choice is ignored in existing files.
        let mut settings: Settings = serde_json::from_str(r#"{"footer":false,"sleep_screen":"amazon"}"#)?;
        settings.normalize();
        assert_eq!(settings.folder_preview, FolderPreview::Stack);
        assert!(settings.koreader_progress, "KOReader progress is on by default, in existing files too");
        assert!(!settings.progress_sync.on, "progress sync is off");
        assert_eq!(settings.ui_font, None, "the interface font is Inter");
        assert_eq!(settings.text_files(), TextFiles { show: true, min_kb: 50 }, "text files too");
        // A minimum over the limit reads as the default; the limit itself stays.
        for (saved, read) in [(100_001, 50), (100_000, 100_000), (0, 0)] {
            let mut s: Settings = serde_json::from_str(&format!(r#"{{"text_files_min_kb":{saved}}}"#))?;
            s.normalize();
            assert_eq!(s.text_files_min_kb, read);
        }
        assert_eq!(
            (settings.sleep_show, settings.sleep_order, settings.sleep_fit, settings.sleep_background),
            (SleepShow::BookCover, SleepOrder::Shuffle, SleepFit::Fill, SleepBackground::Transparent)
        );
        assert_eq!(settings.sleep_cover_fit, SleepFit::Fit, "sleep covers keep their bars by default");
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
        // About keeps the name it was first saved under.
        assert_eq!(read(r#"{"drawer_tiles":["system_info"]}"#)?, [Tile::About, Tile::Settings]);
        assert_eq!(serde_json::to_value(Tile::About)?, "system_info");
        assert_eq!(read(r#"{"drawer_tiles":[]}"#)?, [Tile::Settings]);
        // Not a list: as if missing, and the rest of the file still reads.
        let s: Settings = serde_json::from_str(r#"{"drawer_tiles":"wifi","page_flash":3}"#)?;
        assert_eq!((s.drawer_tiles.as_slice(), s.page_flash), (LEGACY_DRAWER_TILES.as_slice(), 3));
        // Every tile fits: the eleven every device shows are under the cap,
        // and the four only some show don't count toward it.
        let all = serde_json::to_string(&serde_json::json!({ "drawer_tiles": Tile::ALL }))?;
        assert_eq!(read(&all)?, Tile::ALL);
        Ok(())
    }
    #[test]
    fn keyboard_layouts_default_to_english_and_read_forgivingly() -> Result<()> {
        use KeyboardLayout::{Ar, Da, En, He, Ru};
        let read = |json: &str| serde_json::from_str::<Settings>(json);
        assert_eq!(read("{}")?.keyboard_layouts, [En], "existing users too");
        assert_eq!(serde_json::to_value(Settings::default())?["keyboard_layouts"], serde_json::json!(["en"]));
        // Unknown codes and repeats go, the keyboard's order is kept, and
        // the rest of the file still reads.
        let s = read(r#"{"keyboard_layouts":["he","da","fr","ar","en","da"],"page_flash":3}"#)?;
        assert_eq!((s.keyboard_layouts.as_slice(), s.page_flash), ([En, Da, Ar, He].as_slice(), 3));
        assert_eq!(read(r#"{"keyboard_layouts":["ru"]}"#)?.keyboard_layouts, [Ru]);
        assert_eq!(read(r#"{"keyboard_layouts":["ar"]}"#)?.keyboard_layouts, [Ar]);
        assert_eq!(read(r#"{"keyboard_layouts":["he"]}"#)?.keyboard_layouts, [He]);
        let custom = Settings { keyboard_layouts: vec![Ar, He], ..Default::default() };
        assert_eq!(serde_json::to_value(custom)?["keyboard_layouts"], serde_json::json!(["ar", "he"]));
        for nothing in ["[]", r#"["fr","xx"]"#, r#""ru""#, "null", "7"] {
            let s = read(&format!(r#"{{"keyboard_layouts":{nothing},"page_flash":3,"developer":true}}"#))?;
            assert_eq!(
                (s.keyboard_layouts.as_slice(), s.page_flash, s.developer),
                ([En].as_slice(), 3, true),
                "{nothing}"
            );
        }
        Ok(())
    }
    #[test]
    fn one_invalid_setting_resets_only_itself() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("verso-settings-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let path = dir.join("settings.json");
        std::fs::write(
            &path,
            r#"{"series_badges":"yes","page_flash":7,"developer":true,"library_view":"shelf","library_progress_style":"wavy","text_files":"no","text_files_min_kb":-5}"#,
        )?;
        let s = read_settings(&path).unwrap();
        assert_eq!(s.text_files(), TextFiles::default());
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
            assert_eq!(read_settings(&path).unwrap().orientation, orientation);
            assert_eq!(serde_json::to_value(orientation)?, name);
        }
        std::fs::write(&path, r#"{"orientation":"sideways","page_flash":7}"#)?;
        let s = read_settings(&path).unwrap();
        assert_eq!((s.orientation, s.page_flash), (Orientation::Portrait, 7));
        // A removed setting (the motion probe's log_motion) is ignored.
        // An older on/off auto-rotate reads as All or Off.
        std::fs::write(&path, r#"{"log_motion":true,"auto_rotate":true,"page_flash":7}"#)?;
        let s = read_settings(&path).unwrap();
        assert_eq!((s.auto_rotate, s.page_flash), (AutoRotate::All, 7));
        for (json, mode) in [
            ("false", AutoRotate::Off),
            (r#""portrait""#, AutoRotate::Portrait),
            (r#""landscape""#, AutoRotate::Landscape),
            (r#""all""#, AutoRotate::All),
            (r#""sideways""#, AutoRotate::Off),
            ("null", AutoRotate::Off),
            ("7", AutoRotate::Off),
            ("{}", AutoRotate::Off),
        ] {
            std::fs::write(&path, format!(r#"{{"auto_rotate":{json},"page_flash":7}}"#))?;
            assert_eq!(read_settings(&path).unwrap().auto_rotate, mode, "{json}");
        }
        std::fs::write(&path, "{}")?;
        assert_eq!(read_settings(&path).unwrap().auto_rotate, AutoRotate::Off);
        for mode in AutoRotate::ALL {
            let encoded = serde_json::to_string(&mode)?;
            assert_eq!(serde_json::from_str::<AutoRotate>(&encoded)?, mode);
        }
        {
            use Orientation::{Landscape, LandscapeFlipped, Portrait, PortraitFlipped};
            for current in [Portrait, Landscape, PortraitFlipped, LandscapeFlipped] {
                assert_eq!(AutoRotate::Off.pick(Some(Landscape), current), current);
                assert_eq!(AutoRotate::All.pick(None, current), current);
                for held in [Portrait, Landscape, PortraitFlipped, LandscapeFlipped] {
                    assert_eq!(AutoRotate::All.pick(Some(held), current), held);
                    assert!(!AutoRotate::Off.allows(held));
                }
            }
            assert_eq!(AutoRotate::Portrait.pick(Some(Landscape), Landscape), Portrait);
            assert_eq!(AutoRotate::Portrait.pick(Some(Landscape), PortraitFlipped), PortraitFlipped);
            assert_eq!(AutoRotate::Portrait.pick(Some(PortraitFlipped), Landscape), PortraitFlipped);
            assert_eq!(AutoRotate::Landscape.pick(Some(Portrait), Portrait), Landscape);
            assert_eq!(AutoRotate::Landscape.pick(Some(Portrait), LandscapeFlipped), LandscapeFlipped);
            assert_eq!(AutoRotate::Landscape.pick(Some(LandscapeFlipped), Portrait), LandscapeFlipped);
        }
        std::fs::write(&path, "not json")?;
        assert_eq!(read_settings(&path).unwrap().page_flash, DEFAULT_PAGE_FLASH);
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
                let s = read_settings(&path).unwrap();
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
        let s = read_settings(&path).unwrap();
        assert_eq!((s.dark_full_updates, s.dark_pictures), (false, DarkPictures::Full));
        for newer in [r#""dark_page_flash":null"#, r#""dark_rendering":"driver_night""#] {
            std::fs::write(&path, format!(r#"{{"dark_variant":"b",{newer}}}"#))?;
            assert!(!read_settings(&path).unwrap().dark_full_updates, "{newer}");
        }
        // A file from the builds with a Rendering row loads whole, and the
        // next write drops the row's value.
        std::fs::write(&path, r#"{"dark_rendering":"reagl","dark_full_updates":true,"page_flash":5}"#)?;
        let s = read_settings(&path).unwrap();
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
        assert_eq!(read_settings(&path).unwrap().dark_refresh(), s.dark_refresh());
        assert_eq!(read_settings(&path).unwrap().dark_page_flash, Some(12));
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
        // Out-of-range margins and sizes are clamped.
        let wild = r#"{"page_layout":{"margins":{"sides":1,"top":50}},"typography":{"size_pt":60.0}}"#;
        let mut wild: Settings = serde_json::from_str(wild)?;
        wild.normalize();
        assert_eq!((wild.page_layout.margins.sides, wild.page_layout.margins.top), (2, 20));
        assert_eq!(wild.typography.size_pt, 48.0);
        Ok(())
    }
    #[test]
    fn reader_settings_default_and_round_trip() -> Result<()> {
        let mut settings: Settings = serde_json::from_str(r#"{"footer":true}"#)?;
        assert_eq!(
            (settings.page_flash, settings.tap_zones, settings.bookmark_corner, settings.rtl_page_turns),
            (0, TapZones::Standard, true, true)
        );
        assert_eq!((settings.home_recent_books, settings.home_reading_stats), (true, true));
        settings.page_flash = 6;
        settings.tap_zones = TapZones::Mirrored;
        settings.bookmark_corner = false;
        settings.rtl_page_turns = false;
        settings.home_recent_books = false;
        settings.home_reading_stats = false;
        let json = serde_json::to_string(&settings)?;
        assert!(json.contains(r#""tap_zones":"mirrored""#), "{json}");
        let restored: Settings = serde_json::from_str(&json)?;
        assert_eq!(
            (restored.page_flash, restored.tap_zones, restored.bookmark_corner, restored.rtl_page_turns),
            (6, TapZones::Mirrored, false, false)
        );
        assert_eq!((restored.home_recent_books, restored.home_reading_stats), (false, false));
        // The daily goal starts off, round-trips and stays within 8 hours.
        assert_eq!(restored.daily_reading_goal_mins, 0);
        let goal = |mins: u32| -> Result<u32> {
            let mut s: Settings = serde_json::from_str(&serde_json::to_string(&Settings {
                daily_reading_goal_mins: mins,
                ..Settings::default()
            })?)?;
            s.normalize();
            Ok(s.daily_reading_goal_mins)
        };
        assert_eq!([goal(45)?, goal(20)?, goal(480)?, goal(500)?], [45, 20, 480, 480]);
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
    fn page_numbers_migrates_from_bars_and_round_trips() -> Result<()> {
        let load = |json: &str| -> Result<Settings> {
            let mut s: Settings = serde_json::from_str(json)?;
            s.normalize();
            Ok(s)
        };
        // Fresh default is Screen.
        let mut fresh = Settings::default();
        fresh.normalize();
        assert_eq!(fresh.page_numbers(), PageNumbers::Screen);
        // Missing field with BookPage (and no PageTotal) in a shown bar -> Book.
        let migrated =
            load(r#"{"page_layout":{"bottom":{"on":true,"slots":["chapter_title","book_page","percent"]}}}"#)?;
        assert_eq!(migrated.page_numbers(), PageNumbers::Book);
        // Both BookPage and PageTotal in shown bars -> Screen.
        let both = load(
            r#"{"page_layout":{"top":{"on":true,"slots":["book_page",null,null]},"bottom":{"on":true,"slots":[null,"page_total",null]}}}"#,
        )?;
        assert_eq!(both.page_numbers(), PageNumbers::Screen);
        // BookPage only in a bar that is off -> Screen.
        let hidden = load(
            r#"{"page_layout":{"top":{"on":false,"slots":["book_page",null,null]},"bottom":{"on":true,"slots":[null,"percent",null]}}}"#,
        )?;
        assert_eq!(hidden.page_numbers(), PageNumbers::Screen);
        // Explicit Screen stays Screen even with BookPage in a shown slot.
        let explicit =
            load(r#"{"page_numbers":"screen","page_layout":{"bottom":{"on":true,"slots":[null,"book_page",null]}}}"#)?;
        assert_eq!(explicit.page_numbers(), PageNumbers::Screen);
        // Round-trip.
        let json = serde_json::to_string(&migrated)?;
        assert!(json.contains(r#""page_numbers":"book""#), "{json}");
        assert_eq!(load(&json)?.page_numbers(), PageNumbers::Book);
        Ok(())
    }
    #[test]
    fn language_normalizes_and_falls_back_across_persisted_formats() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("settings.json");

        // Missing field defaults to "en".
        std::fs::write(&path, "{}")?;
        assert_eq!(read_settings(&path).unwrap().language, "en");

        // Canonical and legacy region/case aliases normalize via Settings::normalize().
        for (raw, expected) in [
            ("en", "en"),
            ("ru", "ru"),
            ("RU", "ru"),
            ("ru-RU", "ru"),
            ("ru_RU", "ru"),
            ("en-US", "en"),
            ("xx", "en"),
            ("", "en"),
        ] {
            std::fs::write(&path, format!(r#"{{"language":{raw:?}}}"#))?;
            let mut loaded = read_settings(&path)?;
            loaded.normalize();
            assert_eq!(loaded.language, expected, "{raw:?}");
        }

        // Invalid JSON field types fall back to "en" while keeping valid neighbors.
        for bad in [r#"{"language":null,"page_flash":5}"#, r#"{"language":7,"page_flash":5}"#] {
            std::fs::write(&path, bad)?;
            let loaded = read_settings(&path).unwrap();
            assert_eq!(loaded.language, "en", "{bad}");
            assert_eq!(loaded.page_flash, 5, "{bad}");
        }

        // Round-trip.
        let saved = Settings { language: "ru".into(), ..Settings::default() };
        let json = serde_json::to_string(&saved)?;
        assert!(json.contains(r#""language":"ru""#), "{json}");
        std::fs::write(&path, json)?;
        assert_eq!(read_settings(&path).unwrap().language, "ru");
        Ok(())
    }
}
