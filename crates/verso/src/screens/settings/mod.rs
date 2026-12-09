//! Settings: a list of eight categories (`list`), each a page of its own,
//! with deeper pages under some (Text, Page layout, Page numbers, Tap zones, Highlights,
//! Progress sync, Interface, Dark mode, Sleep screen, Top Drawer, Interface font, Keyboard layouts,
//! Translate, Library folders, Home, Progress bars, Text files, About this Kindle, titled for the device). A page is data (`model`): sections of rows built from
//! the stored settings, laid out (`layout`) and shown by
//! `SettingsPage` (`screen`). Every page is an ordinary screen on the app
//! stack, so Back and links from elsewhere work like the rest of the app,
//! and each page keeps only the state it shows. 🔍 on the list opens
//! `search`, which indexes the pages by building them, so every row is
//! found with no list of settings to keep in step.
//!
//! After the screen turns, the settings screens come back as they were:
//! each notes itself in `RelayoutState::settings` and `rebuild` makes them
//! again. Settings opens on the list and never remembers a page, except
//! that the Top Drawer's About tile opens the About page directly.
mod about;
mod advanced;
mod dark_mode;
mod display;
mod drawer;
mod help;
mod input_panel;
mod interface;
mod layout;
mod library;
mod list;
mod lookup;
mod model;
mod page_layout;
mod progress_sync;
mod reading;
mod report;
mod screen;
mod search;
mod sleep;
mod text;
mod text_files;
mod translate;
mod updates;
mod wifi;

use crate::geom::Rect;
use crate::gfx::Icon;
use crate::i18n::{self, tr};
use crate::platform::Waker;
use crate::screens::{EventCx, Screen};
use crate::store::{Settings, Store};
use crate::ui::theme::Theme;

pub(super) use layout::{draw_zones, switch_row};
use model::{Page, RowId, Section};
use screen::SettingsPage;

/// Every settings page: the eight categories on the list, then the pages
/// under them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageId {
    Reading,
    Display,
    Library,
    Lookup,
    Wifi,
    Updates,
    Help,
    Advanced,
    DarkMode,
    SleepScreen,
    Language,
    Translate,
    LibraryFolders,
    Home,
    Covers,
    ProgressBars,
    TopDrawer,
    KeyboardLayouts,
    Text,
    PageLayout,
    Pages,
    TapZones,
    Highlights,
    TextFiles,
    Interface,
    InterfaceFont,
    ProgressSync,
    SyncServer,
    ProgressSyncOptions,
    About,
}

impl PageId {
    /// The list's rows, in order.
    pub const CATEGORIES: [PageId; 8] = [
        Self::Reading,
        Self::Display,
        Self::Library,
        Self::Lookup,
        Self::Wifi,
        Self::Updates,
        Self::Help,
        Self::Advanced,
    ];

    /// The categories, then the deeper pages.
    pub const ALL: [PageId; 30] = [
        Self::Reading,
        Self::Display,
        Self::Library,
        Self::Lookup,
        Self::Wifi,
        Self::Updates,
        Self::Help,
        Self::Advanced,
        Self::DarkMode,
        Self::SleepScreen,
        Self::Language,
        Self::Translate,
        Self::LibraryFolders,
        Self::Home,
        Self::Covers,
        Self::ProgressBars,
        Self::TopDrawer,
        Self::KeyboardLayouts,
        Self::Text,
        Self::PageLayout,
        Self::Pages,
        Self::TapZones,
        Self::Highlights,
        Self::TextFiles,
        Self::Interface,
        Self::InterfaceFont,
        Self::ProgressSync,
        Self::SyncServer,
        Self::ProgressSyncOptions,
        Self::About,
    ];

    pub fn title(self) -> &'static str {
        match self {
            // A &'static str, so one arm per name rather than a format!.
            Self::About => match crate::platform::device_name() {
                "Kobo" => tr("About this Kobo"),
                "Tolino" => tr("About this Tolino"),
                _ => tr("About this Kindle"),
            },
            Self::Reading => tr("Reading"),
            Self::Display => tr("Display"),
            Self::Library => tr("Library"),
            Self::Lookup => tr("Dictionaries & translation"),
            Self::Wifi => tr("Wi-Fi & transfer"),
            Self::Updates => tr("Updates & downloads"),
            Self::Help => tr("Help"),
            Self::Advanced => tr("Advanced"),
            Self::DarkMode => tr("Dark mode"),
            Self::SleepScreen => tr("Sleep screen"),
            Self::Language => tr("Language"),
            Self::Translate => tr("Translate"),
            Self::LibraryFolders => tr("Library folders"),
            Self::Home => tr("Home"),
            Self::Covers => tr("Covers"),
            Self::ProgressBars => tr("Progress bars"),
            Self::TopDrawer => tr("Top Drawer"),
            Self::KeyboardLayouts => tr("Keyboard layouts"),
            Self::Text => tr("Text"),
            Self::PageLayout => tr("Page layout"),
            Self::Pages => tr("Pages"),
            Self::TapZones => tr("Tap zones"),
            Self::Highlights => tr("Highlights"),
            Self::TextFiles => tr("Text files"),
            Self::Interface => tr("Interface"),
            Self::InterfaceFont => tr("Interface font"),
            Self::ProgressSync => tr("Progress sync"),
            Self::SyncServer => tr("Server"),
            Self::ProgressSyncOptions => tr("Sync options"),
        }
    }

    /// The title in the top bar of a narrow screen, where the long ones
    /// don't fit beside the battery.
    fn short_title(self) -> &'static str {
        match self {
            Self::Lookup => tr("Dictionaries"),
            Self::Updates => tr("Updates"),
            Self::About => tr("About"),
            Self::KeyboardLayouts => tr("Keyboard layouts"),
            Self::ProgressSyncOptions => tr("Sync options"),
            other => other.title(),
        }
    }

    /// Its picture on the list (and in search results).
    pub fn icon(self) -> Icon {
        match self {
            Self::Reading | Self::Pages | Self::TapZones => Icon::BookOpen,
            Self::Text | Self::InterfaceFont => Icon::TextSize,
            Self::PageLayout => Icon::Layout,
            Self::Display => Icon::Sun,
            Self::Library | Self::LibraryFolders | Self::Covers | Self::ProgressBars | Self::TextFiles => Icon::Folder,
            Self::Home => Icon::Home,
            Self::Lookup => Icon::TextSize,
            Self::Wifi => Icon::Wifi,
            Self::Updates => Icon::Refresh,
            Self::ProgressSync | Self::SyncServer | Self::ProgressSyncOptions => Icon::Sync,
            Self::Help => Icon::Info,
            Self::Advanced => Icon::Settings,
            Self::DarkMode => Icon::Moon,
            Self::SleepScreen => Icon::Portrait,
            Self::Translate | Self::Language => Icon::Globe,
            Self::TopDrawer | Self::Interface | Self::KeyboardLayouts => Icon::Menu,
            Self::Highlights => Icon::Highlighter,
            Self::About => Icon::Info,
        }
    }

    /// The page with the link to this one; None for the list's categories.
    pub fn parent(self) -> Option<PageId> {
        match self {
            Self::SleepScreen | Self::Interface => Some(Self::Display),
            Self::DarkMode | Self::TopDrawer | Self::InterfaceFont | Self::KeyboardLayouts | Self::Language => {
                Some(Self::Interface)
            }
            Self::Translate => Some(Self::Lookup),
            Self::About => Some(Self::Help),
            Self::LibraryFolders | Self::Home | Self::Covers | Self::ProgressBars | Self::TextFiles => {
                Some(Self::Library)
            }
            Self::SyncServer | Self::ProgressSyncOptions => Some(Self::ProgressSync),
            Self::Text | Self::PageLayout | Self::Pages | Self::TapZones | Self::Highlights | Self::ProgressSync => {
                Some(Self::Reading)
            }
            _ => None,
        }
    }

    /// The page and the pages above it, top first.
    fn path(self) -> Vec<PageId> {
        let mut path = vec![self];
        while let Some(parent) = path[0].parent() {
            path.insert(0, parent);
        }
        path
    }

    /// Words search finds the page by that its title doesn't use.
    fn keywords(self) -> &'static [&'static str] {
        match self {
            Self::Display => &["screen", "экран", "дисплей", "ориентация"],
            Self::Library | Self::LibraryFolders => &["books", "location", "книги", "папки"],
            Self::Lookup => &["lookup", "definitions", "словари", "перевод"],
            Self::Wifi => &["wireless", "network", "сеть", "передача"],
            Self::Updates => &["version", "upgrade", "обновления", "версия"],
            Self::Help => &["support", "bug", "помощь", "отчёт"],
            Self::DarkMode => &["night", "invert", "тёмная", "ночь", "инверсия"],
            Self::SleepScreen => &["screensaver", "wallpaper", "заставка", "сон", "обложка"],
            Self::Language => &["language", "english", "russian", "interface", "язык", "русский", "английский"],
            Self::Translate => &["deepl", "google", "перевод", "переводчик"],
            Self::TopDrawer => &["tiles", "quick settings", "шторка", "плитки"],
            Self::Home => &["recent", "stats", "reading stats", "start reading", "главная", "статистика"],
            Self::Covers => &["thumbnails", "badges", "stretch", "aspect ratio", "margins", "обложки"],
            Self::ProgressBars => &["reading", "percent", "dots", "прогресс", "точки"],
            Self::KeyboardLayouts => &["typing", "language", "клавиатура", "раскладка", "язык"],
            Self::Text => &[
                "font",
                "typeface",
                "size",
                "weight",
                "bold",
                "line spacing",
                "word spacing",
                "contrast",
                "alignment",
                "justify",
                "paragraphs",
                "indent",
                "hyphenation",
                "book styles",
                "css",
                "typography",
                "шрифт",
                "размер",
                "жирность",
                "интервал",
                "выравнивание",
                "переносы",
                "типографика",
            ],
            Self::PageLayout => &[
                "margins",
                "bars",
                "top bar",
                "bottom bar",
                "header",
                "footer",
                "progress line",
                "chapter marks",
                "status bar",
                "поля",
                "колонтитул",
                "прогресс",
            ],
            Self::Pages => &[
                "page numbers",
                "book page",
                "publisher",
                "real pages",
                "numbering",
                "footnotes",
                "endnotes",
                "notes",
                "страницы",
                "нумерация",
                "примечания",
            ],
            Self::TapZones => &[
                "touch",
                "turn pages",
                "left-handed",
                "halves",
                "bookmark",
                "rtl",
                "arabic",
                "hebrew",
                "right-to-left",
                "касания",
                "листание",
                "закладка",
            ],
            Self::Highlights => &["underline", "strikethrough", "выделения", "подчёркивание"],
            Self::TextFiles => &["txt", "plain text", "readme", "текст"],
            Self::Interface => &["appearance", "language", "интерфейс", "язык"],
            Self::InterfaceFont => &["typeface", "ui", "menus", "inter", "шрифт"],
            Self::ProgressSync => &["sync", "bookorbit", "koreader", "server", "kosync", "position", "синхронизация"],
            Self::SyncServer => &["sync", "bookorbit", "koreader", "kosync", "address", "login", "password", "сервер"],
            Self::ProgressSyncOptions => &["sync", "open", "wake", "interval", "wi-fi", "battery", "синхронизация"],
            Self::About => &[
                "device",
                "system",
                "model",
                "memory",
                "ram",
                "storage",
                "cpu",
                "firmware",
                "uptime",
                "monitor",
                "version",
                "устройство",
                "память",
                "версия",
                "модель",
            ],
            Self::Reading | Self::Advanced => &[],
        }
    }

    /// Its name for `--screen settings/<name>` in the simulator.
    fn slug(self) -> &'static str {
        match self {
            Self::Reading => "reading",
            Self::Display => "display",
            Self::Library => "library",
            Self::Lookup => "dictionaries",
            Self::Wifi => "wifi",
            Self::Updates => "updates",
            Self::Help => "help",
            Self::Advanced => "advanced",
            Self::DarkMode => "dark-mode",
            Self::SleepScreen => "sleep-screen",
            Self::Language => "language",
            Self::Translate => "translate",
            Self::LibraryFolders => "library-folders",
            Self::Home => "home",
            Self::Covers => "covers",
            Self::ProgressBars => "progress-bars",
            Self::TopDrawer => "top-drawer",
            Self::KeyboardLayouts => "keyboard-layouts",
            Self::Text => "text",
            Self::PageLayout => "page-layout",
            Self::Pages => "pages",
            Self::TapZones => "tap-zones",
            Self::Highlights => "highlights",
            Self::TextFiles => "text-files",
            Self::Interface => "interface",
            Self::InterfaceFont => "interface-font",
            Self::ProgressSync => "progress-sync",
            Self::SyncServer => "sync-server",
            Self::ProgressSyncOptions => "sync-options",
            Self::About => "about",
        }
    }

    /// The page's current values in a line, for the row that opens it.
    /// Reads the store's cached state only: no page is made.
    pub fn summary(self, store: &Store) -> String {
        let s = store.settings();
        match self {
            Self::Reading => reading::summary(&s),
            Self::Display => display::summary(&s, store),
            Self::Library => library::summary(&s, store),
            Self::Lookup => format!("{}: {}", tr("Translate"), translate::translate_summary(&s)),
            Self::Wifi => wifi::summary(&s, store),
            Self::Updates => updates::summary(&s, store),
            Self::Help => tr("Setup, problem reports and About").into(),
            Self::About => tr("Model, memory, storage and CPU").into(),
            Self::Advanced => advanced::summary(&s),
            Self::DarkMode if !s.dark_mode => tr("Off").into(),
            Self::DarkMode => dark_mode::dark_summary(&s, store.has_eclipse_waveforms()).into(),
            Self::SleepScreen => sleep::sleep_summary(&s).into(),
            Self::Language => s.language.label().to_owned(),
            Self::Translate => translate::translate_summary(&s),
            Self::LibraryFolders => library::folders_summary(store.library_folders().len()),
            Self::Home => library::home_summary(&s),
            Self::Covers => library::covers_summary(&s),
            Self::ProgressBars => library::progress_summary(&s),
            Self::TopDrawer => drawer::summary(store),
            Self::KeyboardLayouts => interface::keyboard_summary(&s),
            Self::Text => text::summary(&s),
            Self::PageLayout => page_layout::summary(&s),
            Self::Pages => reading::pages_summary(&s),
            Self::TapZones => reading::tap_zones_summary(&s),
            Self::Highlights => reading::highlights_summary(&s, reading::colour_screen(store)),
            Self::TextFiles => text_files::summary(&s),
            Self::Interface => interface::summary(&s),
            Self::InterfaceFont => interface::font_summary(&s),
            Self::ProgressSync => progress_sync::summary(&s),
            Self::SyncServer => progress_sync::server_summary(&s),
            Self::ProgressSyncOptions => progress_sync::options_summary(&s),
        }
    }

    /// The page as a screen to push.
    pub fn open(self, t: &Theme, screen: Rect, env: &Env) -> Box<dyn Screen> {
        self.open_marked(t, screen, env, None)
    }

    /// The page with a bar beside row `mark` until the next touch, for a
    /// search result.
    fn open_marked(self, t: &Theme, screen: Rect, env: &Env, mark: Option<RowId>) -> Box<dyn Screen> {
        // A macro, not a closure: each page is its own type.
        macro_rules! page {
            ($page:expr) => {{
                let mut page = SettingsPage::new(t, screen, env.store.clone(), $page);
                page.mark = mark;
                Box::new(page)
            }};
        }
        let store = env.store.clone();
        match self {
            Self::About => page!(about::AboutPage::new(env.clone()).opened()),
            Self::Reading => page!(reading::ReadingPage::new(env.clone())),
            Self::Display => page!(display::DisplayPage::new(env.clone())),
            Self::Library => page!(library::LibraryPage::new(env.clone())),
            Self::Lookup => page!(lookup::LookupPage::new(env.clone())),
            Self::Wifi => page!(wifi::WifiPage::new(env.clone()).opened()),
            Self::Updates => page!(updates::UpdatesPage::new(env.clone())),
            Self::Help => page!(help::HelpPage::new(env.clone())),
            Self::Advanced => page!(advanced::AdvancedPage::new(store)),
            Self::DarkMode => page!(dark_mode::DarkModePage::new(store)),
            Self::SleepScreen => page!(sleep::SleepPage::new(store)),
            Self::Language => Box::new(display::LanguageScreen::new(t, screen, env.clone())),
            Self::Translate => page!(translate::TranslatePage::new(t, screen, store, env.waker.clone())),
            Self::LibraryFolders => Box::new(library::FoldersScreen::new(t, screen, store, env.waker.clone())),
            Self::Home => page!(library::HomePage::new(store)),
            Self::Covers => page!(library::CoversPage::new(store)),
            Self::ProgressBars => page!(library::ProgressBarsPage::new(store)),
            Self::TopDrawer => Box::new(drawer::DrawerScreen::new(t, screen, store)),
            Self::KeyboardLayouts => page!(interface::KeyboardLayoutsPage::new(store)),
            Self::Text => Box::new(text::TextScreen::new(t, screen, env.clone())),
            Self::PageLayout => Box::new(page_layout::PageLayoutScreen::new(t, screen, store)),
            Self::Pages => page!(reading::PagesPage::new(store)),
            Self::TapZones => page!(reading::TapZonesPage::new(screen, store)),
            Self::Highlights => page!(reading::HighlightsPage::new(store)),
            Self::TextFiles => page!(text_files::TextFilesPage::new(t, screen, store)),
            Self::Interface => page!(interface::InterfacePage::new(env.clone())),
            Self::InterfaceFont => Box::new(interface::InterfaceFontScreen::new(t, screen, env.clone())),
            Self::ProgressSync => page!(progress_sync::ProgressSyncPage::new(env.clone())),
            Self::SyncServer => page!(progress_sync::SyncServerPage::new(screen, env.clone())),
            Self::ProgressSyncOptions => page!(progress_sync::SyncOptionsPage::new(store)),
        }
    }

    /// The page's rows as it would show them now, for search. Builds the
    /// page without opening it; the Library folders and Top Drawer pages
    /// are lists, not settings, and have none.
    fn sections(self, t: &Theme, screen: Rect, env: &Env) -> Vec<Section> {
        let store = env.store.clone();
        match self {
            Self::About => about::AboutPage::new(env.clone()).sections(),
            Self::Reading => reading::ReadingPage::new(env.clone()).sections(),
            Self::Display => display::DisplayPage::new(env.clone()).sections(),
            Self::Library => library::LibraryPage::new(env.clone()).sections(),
            Self::Lookup => lookup::LookupPage::new(env.clone()).sections(),
            Self::Wifi => wifi::WifiPage::new(env.clone()).indexed().sections(),
            Self::Updates => updates::UpdatesPage::new(env.clone()).sections(),
            Self::Help => help::HelpPage::new(env.clone()).sections(),
            Self::Advanced => advanced::AdvancedPage::new(store).sections(),
            Self::DarkMode => dark_mode::DarkModePage::new(store).sections(),
            Self::SleepScreen => sleep::SleepPage::new(store).sections(),
            Self::Translate => translate::TranslatePage::new(t, screen, store, env.waker.clone()).sections(),
            Self::Home => library::HomePage::new(store).sections(),
            Self::Covers => library::CoversPage::new(store).sections(),
            Self::ProgressBars => library::ProgressBarsPage::new(store).sections(),
            Self::KeyboardLayouts => interface::KeyboardLayoutsPage::new(store).sections(),
            Self::Pages => reading::PagesPage::new(store).sections(),
            Self::TapZones => reading::TapZonesPage::new(screen, store).sections(),
            Self::Highlights => reading::HighlightsPage::new(store).sections(),
            Self::TextFiles => text_files::TextFilesPage::new(t, screen, store).sections(),
            Self::Interface => interface::InterfacePage::new(env.clone()).sections(),
            Self::ProgressSync => progress_sync::ProgressSyncPage::new(env.clone()).sections(),
            Self::SyncServer => progress_sync::SyncServerPage::new(screen, env.clone()).sections(),
            Self::ProgressSyncOptions => progress_sync::SyncOptionsPage::new(store).sections(),
            Self::LibraryFolders
            | Self::TopDrawer
            | Self::Text
            | Self::PageLayout
            | Self::InterfaceFont
            | Self::Language => Vec::new(),
        }
    }
}

/// What every settings screen may need to open the next one.
#[derive(Clone)]
pub struct Env {
    pub store: Store,
    /// For the workers of the screens it opens (dictionaries, Wi-Fi
    /// transfer, the update check).
    pub waker: Waker,
    /// Shared Wi-Fi / Bluetooth / SSH worker owned by the app (shared with
    /// the Top Drawer).
    pub net: std::sync::Arc<crate::screens::top_drawer::DrawerWorker>,
    /// The book open under Settings, which the KOReader import leaves out
    /// and setup is told about.
    pub open_book: Option<String>,
}

/// One settings screen on the app stack, as `RelayoutState` remembers it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SettingsScreen {
    List,
    Page(PageId),
    /// Search, with what was typed.
    Search(String),
}

/// The list of categories, where Settings opens.
pub fn open_list(t: &Theme, screen: Rect, env: &Env) -> Box<dyn Screen> {
    Box::new(list::SettingsList::new(t, screen, env.clone()))
}

/// The settings screens as they were before the screen turned.
pub fn rebuild(stack: &[SettingsScreen], t: &Theme, screen: Rect, env: &Env) -> Vec<Box<dyn Screen>> {
    stack
        .iter()
        .map(|shown| match shown {
            SettingsScreen::List => open_list(t, screen, env),
            SettingsScreen::Page(id) => id.open(t, screen, env),
            SettingsScreen::Search(query) => Box::new(search::SettingsSearch::new(t, screen, env.clone(), query)),
        })
        .collect()
}

/// The simulator's `--screen settings` (the list), `settings/<page>` (the
/// page over the list and its parent pages) or `settings/search` (search
/// over the list, with the keyboard up); None for another name.
pub fn simulator_stack(name: &str) -> Option<Vec<SettingsScreen>> {
    let mut stack = vec![SettingsScreen::List];
    match name.strip_prefix("settings") {
        Some("") => {}
        Some("/search") => stack.push(SettingsScreen::Search(String::new())),
        Some(slug) => {
            let slug = slug.strip_prefix('/')?;
            let id = PageId::ALL.into_iter().find(|id| id.slug() == slug)?;
            stack.extend(id.path().into_iter().map(SettingsScreen::Page));
        }
        None => return None,
    }
    Some(stack)
}

/// The names `simulator_stack` knows, for its error.
pub fn simulator_names() -> String {
    let pages: Vec<_> = PageId::ALL.iter().map(|id| id.slug()).collect();
    format!("settings, settings/{{{},search}}", pages.join(","))
}

/// Saves a change to the settings. A failure is logged and shown in a
/// toast; the next draw shows the stored value again.
fn save(store: &Store, cx: &mut EventCx, what: &str, change: impl FnOnce(&mut Settings)) -> bool {
    match store.update_settings(change) {
        Ok(_) => true,
        Err(e) => {
            log::error!("saving {what}: {e:#}");
            let msg = if i18n::is_ru() {
                format!("Не удалось сохранить: {what}")
            } else {
                format!("Couldn't save {what}")
            };
            cx.toast(msg, None);
            false
        }
    }
}

/// When a label saying how long ago `at` was (Unix seconds, as is `now`)
/// can next change: at the next whole minute since `at`. A page showing
/// one ticks then, as its rows are built again only after a call into it.
fn relabel_due(at: u64, now: u64) -> std::time::Instant {
    std::time::Instant::now() + std::time::Duration::from_secs(60 - now.saturating_sub(at) % 60)
}

/// `parts` that are there, as one line: "Standard tap zones · bookmark
/// corner", starting with a capital.
fn join(parts: &[Option<String>]) -> String {
    let line = parts.iter().flatten().map(String::as_str).collect::<Vec<_>>().join(" · ");
    let mut chars = line.chars();
    chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

/// The problem report sheet and the panels for typing a DeepL key and the
/// text files' minimum size, for
/// `screens/fit_tests.rs`. Pages have their own sweep
/// (`every_page_fits_every_screen`).
#[cfg(test)]
pub(super) fn fit_samples(t: &Theme, screen: Rect, text: &mut crate::gfx::TextRenderer) -> Vec<crate::ui::fit::Parts> {
    let mut samples = report::fit_samples(t, screen, text);
    samples.extend(translate::fit_samples(t, screen));
    samples.extend(text_files::fit_samples(t, screen));
    samples
}

#[cfg(test)]
mod tests;
