//! Paginated library, engine-independent discovery, and the existing reader flow.
//!
//! Library and Search show cover tiles or, in List, text rows (`rows`) in the
//! same grid; Home always shows covers. Grid changes refresh with `Clean` in
//! Tiles, which has pictures to clean, and with `Ui` in List.
use crate::document::{
    FontFace, Layout, Typography,
    thread::{Command, Reply, Worker},
};
use crate::geom::{Point, Rect};
use crate::gfx::{Family, HAlign, Icon, TextStyle, Weight};
use crate::library::{
    self, Book, Cover, LibraryIndex, PathChange,
    collections::{self, Collections, Navigation},
    covers, files,
    groups::{Browse, Groups},
    home::Summary,
    previews::Previews,
    search::{self, Scope, SearchCache},
    sleep,
    sort::{self, Ranks, Sort},
    worker::{LISTED_STATES, Snapshot, WarmRequest, WarmResult, WarmTile, Worker as LibraryWorker},
};
use crate::page_layout::PageLayout;
use crate::platform::{RefreshMode, TextInput};
use crate::screens::reader::{Leave, Reader};
use crate::screens::styled_sheet::StyledSheet;
use crate::screens::update::{OfferEvent, OfferSheet, UpdateScreen};
use crate::screens::{
    Action, EventCx, RelayoutState, SEARCH_DEBOUNCE, Screen, SleepArt, TopDrawerBook, TopDrawerBookAction,
};
use crate::store::{
    BookState, FolderPreview, LibraryView, ProgressStyle, SleepOrder, SleepShow, Store,
    navigation::{Choices, Writer as NavigationWriter},
};
use crate::ui::gesture::Gesture;
use crate::ui::theme::{INK, INK_FILL, INK2, LINE, PAPER, Theme};
use crate::ui::widget::{DrawCx, Press, PressEvent};
use crate::ui::widgets::{
    Button, ButtonKind, Grid, GridEvent, IconButton, Keyboard, MenuEvent, Pager, PagerEvent, PopupMenu, Segmented,
    Sheet, Slider, SliderEvent, TextField,
};
use crate::update::Job;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use verso_update::check::Offer;

mod browse;
mod folder_tile;
mod moving;
mod progress;
mod rows;
mod selection;
mod thumbnails;
use browse::GroupTile;
use moving::{Carry, ClashSheet, PasteEnd};
use rows::library_grid;
use selection::Selection;
use thumbnails::{CoverSpec, Fit, Thumbnails};

/// Untouched this long with the library settled, books likely to be opened
/// next are laid out in the background.
const PRELAYOUT_IDLE: std::time::Duration = std::time::Duration::from_secs(5);
/// Idle time on Home before the library's first page is prepared.
const WARM_IDLE: std::time::Duration = std::time::Duration::from_secs(1);
/// Below this charge, unless charging, nothing is laid out in the background.
const PRELAYOUT_MIN_BATTERY: u8 = 20;
/// Sort menu rows: tighter than the 9 mm touch target for a compact list; the
/// rows touch, so every tap still lands on one.
const SORT_ROW_MM: f32 = 6.0;

struct SearchSession {
    field: TextField,
    folded: String,
    debounce_at: Option<std::time::Instant>,
    scope: Scope,
    /// What *This folder* searches: the folder or group Search was opened in.
    here: Option<Scope>,
    page: usize,
    cache: SearchCache,
    all: Button,
    current: Button,
    keyboard: Keyboard,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Target {
    Book(String),
    Folder(PathBuf),
    /// A group of Browse by (its key), or a series sub-folder in it.
    Group(String, Option<String>),
}

/// A menu or sheet over Home, Library or Search; one at a time, and it
/// takes every touch until it closes.
// Books holds one, so the variants' sizes don't matter.
#[allow(clippy::large_enum_variant)]
enum Overlay {
    /// A book's, folder's or group's menu.
    Menu(Target, PopupMenu),
    Sort(PopupMenu),
    Browse(PopupMenu),
    Jump(PageJump),
    Details(Details),
    /// A book's synopsis, opened from its menu.
    Synopsis(StyledSheet),
    Confirm(ConfirmDelete<ConfirmRequest>),
    Clash(ClashSheet),
    Name(NameSheet),
    Offer(OfferSheet),
    Crash(CrashSheet),
}

#[derive(Clone)]
enum NameOperation {
    Create(PathBuf),
    Rename(PathBuf),
}
enum NameEvent {
    Submit,
    Cancel,
}
struct NameSheet {
    sheet: Sheet,
    operation: NameOperation,
    field: TextField,
    keyboard: Keyboard,
    submit: Button,
    cancel: Button,
    error: String,
    error_rect: Rect,
}
impl NameSheet {
    fn new(t: &Theme, screen: Rect, operation: NameOperation) -> Self {
        let (title, label, value) = match &operation {
            NameOperation::Create(_) => ("New folder", "Create", String::new()),
            NameOperation::Rename(path) => ("Rename folder", "Rename", collections::name(path)),
        };
        let mut keyboard = Keyboard::default();
        keyboard.set_submit(label);
        keyboard.visible = true;
        keyboard.place(screen, t);
        // Reserve the tallest language keyboard, keeping the editor stationary
        // while languages change and on the smaller simulator panels.
        let height = (screen.bottom() - keyboard.rect().y + t.target + t.mm(50.0)).min(screen.h - t.top_bar);
        let sheet = Sheet::open(title, height, screen, t);
        let area = sheet.content(t);
        let mut field = TextField::new("Folder name");
        field.edit(&TextInput::Insert(value));
        field.focused = true;
        let landscape = screen.w > screen.h;
        let field_w = if landscape { area.w * 3 / 5 - t.mm(3.0) } else { area.w };
        field.place(Rect::new(area.x, area.y, field_w, t.target));
        let error_rect =
            Rect::new(area.x, area.y + t.target + t.mm(1.0), area.w, t.mm(if landscape { 6.0 } else { 7.0 }));
        let y = error_rect.bottom() + t.mm(1.0);
        let width = (area.w - t.mm(3.0)) / 2;
        let mut submit = Button::new(label, ButtonKind::Primary);
        submit.place(Rect::new(area.right() - width, y, width, t.button_h), t);
        let mut cancel = Button::new("Cancel", ButtonKind::Secondary);
        cancel.place(Rect::new(area.x, y, width, t.button_h), t);
        if landscape {
            let width = (area.w - field_w - 2 * t.mm(3.0)) / 2;
            cancel.place(Rect::new(area.x + field_w + t.mm(3.0), area.y, width, t.target), t);
            submit.place(Rect::new(area.right() - width, area.y, width, t.target), t);
        }
        Self { sheet, operation, field, keyboard, submit, cancel, error: String::new(), error_rect }
    }
    fn draw(&mut self, cx: &mut DrawCx) {
        self.sheet.draw(cx);
        self.field.draw(cx);
        cx.paragraph(&self.error, cx.theme.caption, self.error_rect, HAlign::Left);
        self.submit.draw(cx);
        self.cancel.draw(cx);
        self.keyboard.draw(cx);
    }
    fn edit(&mut self, input: &TextInput) -> Option<NameEvent> {
        match input {
            TextInput::Submit => return Some(NameEvent::Submit),
            TextInput::Dismiss => {
                self.keyboard.visible = false;
                self.field.focused = false;
            }
            _ if self.field.focused && self.field.edit(input) => self.error.clear(),
            _ => {}
        }
        None
    }
    fn on_gesture(&mut self, g: &Gesture, t: &Theme) -> Option<NameEvent> {
        if self.keyboard.visible
            && let Some(input) = self.keyboard.on_gesture_inside(g, t)
        {
            return input.and_then(|i| self.edit(&i));
        }
        if self.sheet.on_gesture(g) || self.cancel.on_gesture(g) {
            return Some(NameEvent::Cancel);
        }
        if self.submit.on_gesture(g) {
            return Some(NameEvent::Submit);
        }
        if self.field.on_gesture(g) {
            self.field.focused = true;
            self.keyboard.visible = true;
        }
        None
    }
}

pub struct Books {
    screen: Rect,
    worker: Rc<Worker>,
    library: LibraryWorker,
    store: Store,
    roots: Vec<PathBuf>,
    /// `Store::settings_saves` when `roots` was last checked.
    settings_seen: u64,
    index: LibraryIndex,
    browsing_ready: bool,
    home_active: bool,
    home: Summary,
    pending_home: Option<Summary>,
    pending_home_revision: u64,
    books: Vec<Book>,
    /// Shared with the library worker, which builds it (see `use_collections`).
    collections: Arc<Collections>,
    /// Preview picks for folder tiles shown so far.
    previews: Previews,
    /// What folder tiles show; changes when Settings closes.
    folder_preview: FolderPreview,
    /// The order of books in the library and search.
    sort: Sort,
    /// Series numbers on covers (Settings → Library).
    series_badges: bool,
    /// How progress bars look (Settings → Library → Progress bars).
    progress: progress::Look,
    /// Tiles or rows in Library and Search, chosen in the sort menu.
    view: LibraryView,
    /// Every book's key in `sort`; cleared with preview picks.
    sort_keys: sort::Keys,
    folders: Vec<PathBuf>,
    /// The worker's groups for `index` (see `use_collections`); built
    /// here when needed if it couldn't send them.
    groups: Option<Arc<Groups>>,
    /// The Status view's groups, built here from `states`; dropped when a
    /// state or the index changes.
    status_groups: Option<Arc<Groups>>,
    /// The warm-up that asks the worker for every reading state (for Status
    /// or a large list), by its `warm_seq`; None when none is under way.
    states_seq: Option<u64>,
    /// Groups or series sub-folders shown in a view of groups, where
    /// `folders` go in Folders.
    tiles: Vec<GroupTile>,
    navigation: Navigation,
    /// Navigation changed since it was last sent to the writer; see `persist_navigation`.
    navigation_unsaved: bool,
    /// Sort or view changed since they were last sent to the writer; see `persist_navigation`.
    choices_unsaved: bool,
    navigation_writer: NavigationWriter,
    navigation_error: Option<String>,
    home_action: IconButton,
    back: IconButton,
    new_folder: IconButton,
    /// Opens the sort menu, in the Library folder header and the Search header.
    sort_button: IconButton,
    /// Browse by: the button in the Library header.
    browse_rect: Rect,
    browse_press: Press,
    path_rect: Rect,
    path_press: Press,
    states: HashMap<String, BookState>,
    /// True once every saved record in `books/` has been loaded, so ids absent
    /// from `states` are known to have default state without storing them.
    states_loaded: bool,
    /// `Store::bulk_saves` when `states` was last known current: the
    /// KOReader import in Settings writes many states at once.
    bulk_saves_seen: u64,
    fonts: Vec<FontFace>,
    title_rect: Rect,
    battery_rect: Rect,
    /// Tapping the battery opens the Top Drawer.
    battery_press: Press,
    exit: IconButton,
    search_action: IconButton,
    rescan_action: IconButton,
    settings_action: IconButton,
    /// Opens Wi-Fi transfer ("Add books over Wi-Fi").
    transfer_action: IconButton,
    search: Option<SearchSession>,
    grid: Grid,
    pager: Pager,
    continue_id: Option<String>,
    continue_rect: Rect,
    continue_press: Press,
    home_divider_y: Option<i32>,
    library_card: Rect,
    library_card_press: Press,
    /// Home's Reading stats card, beside the Library card.
    stats_card: Rect,
    stats_card_press: Press,
    /// Its subtitle, from `stats/summary.json`; see `reload_stats_card`.
    stats_subtitle: String,
    /// Where Home's message goes, and the two ways to get books under it.
    home_prompt: Rect,
    home_transfer: Button,
    home_folders: Button,
    /// Home's message and Library subtitle as last drawn.
    drawn_home: Option<(Option<HomeMessage>, String)>,
    header: Rect,
    /// The one menu or sheet open over Home, Library or Search.
    overlay: Option<Overlay>,
    selection: Option<Selection>,
    carry: Option<Carry>,
    /// Edits after a publication's revision are replayed in order. Acknowledged
    /// publications are never patched twice, including rename chains and reuse.
    changes: Vec<(u64, PathChange)>,
    /// Worker revisions behind the applied index and the newest worker Home.
    /// Edits at or below both are acknowledged and dropped from `changes`.
    index_revision: u64,
    worker_home_revision: u64,
    touching: bool,
    pending: Option<Snapshot>,
    /// `opened.json` changed in the background while browsing; consumed in `apply_pending`.
    pending_opened: bool,
    scanning: bool,
    working: bool,
    /// The folders of the last finished scan (`LibraryWorker::scanned`).
    scanned: Option<Vec<PathBuf>>,
    /// The manual rescan whose finished pass toasts, by [`library::worker::Status::rescan`].
    manual_rescan: Option<u64>,
    /// Search's folded fields, kept between searches and updated per book.
    search_cache: SearchCache,
    errors: Vec<String>,
    thumbnails: Thumbnails,
    reader: Option<Reader>,
    /// Picks each sleep picture.
    sleep_chooser: sleep::Chooser,
    /// The picture shown in order this sleep, saved once it's on the panel.
    sleep_shown: Option<String>,
    /// The open book's file, checked when a screen over the book closes
    /// (Wi-Fi transfer can delete it).
    reader_path: Option<PathBuf>,
    generation: u64,
    engine_error: Option<String>,
    // The update notice on Home and the dot on the Settings icon.
    updates: Arc<crate::update::Updates>,
    /// `Updates::revision` when the notice and dot were last taken.
    update_revision: u64,
    /// The update Home's notice offers.
    notice: Option<Offer>,
    /// An update is available, even if skipped or postponed.
    update_dot: bool,
    /// The notice's spot, kept free on Home whether or not there is one.
    notice_rect: Rect,
    notice_press: Press,
    /// Unseen crash report from the previous run, shown in Home's notice spot.
    crash_notice: Option<crate::report::CrashNotice>,
    /// Background pre-layout should run at the next idle moment: set on start,
    /// on returning from a book, on settings and library changes and on sleep.
    prelayout_due: bool,
    /// The last touch, for the idle delay.
    last_input: std::time::Instant,
    /// Home should prepare the library's first page in the background at the
    /// next idle moment: set on start and on coming back from a book.
    warm_due: bool,
    /// Bumped for each warm-up request and on actions that invalidate it.
    warm_seq: u64,
    /// Book ids whose reading state changed or was deleted since the last warm
    /// request, so off-thread reads never overwrite newer writes.
    warm_touched: HashSet<String>,
    /// True when the opened order was invalidated since the last warm request.
    opened_touched: bool,
}
impl Books {
    pub fn new(t: &Theme, screen: Rect, worker: Rc<Worker>) -> Self {
        Self::with_store(t, screen, worker, Store::new())
    }
    /// Screens sharing one Store also share its dictionary service.
    pub fn with_store(t: &Theme, screen: Rect, worker: Rc<Worker>, store: Store) -> Self {
        Self::with_library(t, screen, worker, store, None)
    }
    /// [`Books::with_store`]'s setup with the library worker supplied by the
    /// caller, so tests can pass [`LibraryWorker::stub`] and run without the
    /// background thread; `None` starts the real worker where `with_store`
    /// always has.
    fn with_library(t: &Theme, screen: Rect, worker: Rc<Worker>, store: Store, library: Option<LibraryWorker>) -> Self {
        let roots = store.library_folders();
        let settings_seen = store.settings_saves();
        let bulk_saves_seen = store.bulk_saves();
        let settings = store.settings();
        let started = std::time::Instant::now();
        let home = store.home_summary();
        log::info!(
            "startup stage: Home summary books={} valid={} elapsed_us={}",
            home.as_ref().map_or(0, |summary| summary.books.len()),
            home.is_some(),
            started.elapsed().as_micros()
        );
        let home = home.unwrap_or_default();
        let t_nav = std::time::Instant::now();
        let navigation = store.navigation();
        let nav_us = t_nav.elapsed().as_micros();
        let t_lib = std::time::Instant::now();
        let library = library.unwrap_or_else(|| store.library_worker(worker.waker()));
        let worker_us = t_lib.elapsed().as_micros();
        let navigation_writer = NavigationWriter::new(store.clone(), worker.waker());
        let cy = t.top_bar / 2;
        let narrow = screen.w < t.mm(100.0);
        let (group_step, exit_step) = if narrow { (t.mm(10.0), t.mm(10.0)) } else { (t.mm(12.2), t.mm(10.5)) };
        let mut exit = IconButton::new(Icon::Exit);
        let exit_cx = screen.right() - t.margin - t.icon / 2;
        exit.place_at(Point::new(exit_cx, cy), t);
        let mut settings_action = IconButton::new(Icon::Settings);
        let settings_cx = exit_cx - exit_step;
        settings_action.place_at(Point::new(settings_cx, cy), t);
        let mut transfer_action = IconButton::new(Icon::Transfer);
        let transfer_cx = settings_cx - t.target;
        transfer_action.place_at(Point::new(transfer_cx, cy), t);
        let mut rescan_action = IconButton::new(Icon::Refresh);
        let refresh_cx = transfer_cx - group_step;
        rescan_action.place_at(Point::new(refresh_cx, cy), t);
        let mut search_action = IconButton::new(Icon::Search);
        let search_cx = refresh_cx - t.target;
        search_action.place_at(Point::new(search_cx, cy), t);
        let mut home_action = IconButton::new(Icon::Home);
        home_action.place_at(Point::new(t.margin + t.icon / 2, cy), t);
        let search_left = search_action.rect().x;
        let battery_rect = if narrow {
            let title_end = t.margin + t.mm(16.5);
            let avail = (search_left - title_end - t.mm(1.5)).max(0);
            let slot_w = t.mm(14.5).min(avail);
            let x = title_end + (avail - slot_w) / 2;
            Rect::new(x, 0, slot_w, t.top_bar)
        } else {
            let x = search_left - t.mm(16.2);
            let w = (search_left - x - t.mm(1.5)).max(0);
            Rect::new(x, 0, w, t.top_bar)
        };
        let title_rect = Rect::new(t.margin, 0, (battery_rect.x - t.margin - t.mm(2.0)).max(0), t.top_bar);
        let mut pager = Pager::new(1);
        pager.jump = true;
        pager.compact = true;
        let fonts = worker.fonts();
        // Read with the first frame: a notice saved by an earlier check is
        // drawn at once (two small files).
        let t_upd = std::time::Instant::now();
        let updates = store.updates();
        let update_status = updates.status();
        let updates_us = t_upd.elapsed().as_micros();
        let t_crash = std::time::Instant::now();
        let crash_notice = crate::report::newest_unseen_crash(&store.root());
        let crash_us = t_crash.elapsed().as_micros();
        let thumbnails = Thumbnails::new(store.clone());
        let mut s = Self {
            screen,
            worker,
            library,
            store,
            roots,
            settings_seen,
            index: LibraryIndex::default(),
            browsing_ready: false,
            home_active: true,
            home,
            pending_home: None,
            pending_home_revision: 0,
            books: Vec::new(),
            collections: Arc::default(),
            previews: Previews::default(),
            folder_preview: settings.folder_preview,
            sort: settings.library_sort,
            series_badges: settings.series_badges,
            progress: progress::Look::of(&settings),
            view: settings.library_view,
            sort_keys: sort::Keys::default(),
            folders: Vec::new(),
            groups: None,
            status_groups: None,
            states_seq: None,
            tiles: Vec::new(),
            navigation,
            navigation_unsaved: false,
            choices_unsaved: false,
            navigation_writer,
            navigation_error: None,
            home_action,
            back: IconButton::new(Icon::ArrowLeft),
            new_folder: IconButton::new(Icon::FolderPlus),
            sort_button: IconButton::new(Icon::Sort),
            browse_rect: Rect::default(),
            browse_press: Press::default(),
            path_rect: Rect::default(),
            path_press: Press::default(),
            states: HashMap::new(),
            states_loaded: false,
            bulk_saves_seen,
            fonts,
            title_rect,
            battery_rect,
            battery_press: Press::default(),
            exit,
            search_action,
            rescan_action,
            settings_action,
            transfer_action,
            search: None,
            grid: Grid::new(0, 4, 3),
            pager,
            continue_id: None,
            continue_rect: Rect::default(),
            continue_press: Press::default(),
            home_divider_y: None,
            library_card: Rect::default(),
            library_card_press: Press::default(),
            stats_card: Rect::default(),
            stats_card_press: Press::default(),
            stats_subtitle: String::new(),
            home_prompt: Rect::default(),
            home_transfer: Button::new("Send books over Wi-Fi", ButtonKind::Primary).with_icon(Icon::Transfer),
            home_folders: Button::new("Choose folders", ButtonKind::Secondary).with_icon(Icon::Folder),
            drawn_home: None,
            header: Rect::default(),
            overlay: None,
            selection: None,
            carry: None,
            changes: Vec::new(),
            index_revision: 0,
            worker_home_revision: 0,
            touching: false,
            pending: None,
            pending_opened: false,
            scanning: true,
            working: true,
            scanned: None,
            manual_rescan: None,
            search_cache: SearchCache::default(),
            errors: Vec::new(),
            thumbnails,
            reader: None,
            sleep_chooser: sleep::Chooser::default(),
            sleep_shown: None,
            reader_path: None,
            generation: 0,
            engine_error: None,
            notice: update_status.notice().cloned(),
            update_dot: update_status.update().is_some(),
            update_revision: update_status.revision,
            updates,
            notice_rect: Rect::default(),
            notice_press: Press::default(),
            crash_notice,
            prelayout_due: true,
            last_input: std::time::Instant::now(),
            warm_due: true,
            warm_seq: 0,
            warm_touched: HashSet::new(),
            opened_touched: false,
        };
        s.pager.page = s.navigation.page();
        s.reload_stats_card();
        let t_ref = std::time::Instant::now();
        s.refresh(t);
        let refresh_us = t_ref.elapsed().as_micros();
        let t_pre = std::time::Instant::now();
        if s.is_home() {
            let covers = s.home_covers(t);
            s.thumbnails.prefetch(covers);
        }
        let prefetch_us = t_pre.elapsed().as_micros();
        log::debug!(
            "startup stage: books init nav_us={nav_us} worker_us={worker_us} updates_us={updates_us} crash_us={crash_us} refresh_us={refresh_us} prefetch_us={prefetch_us}"
        );
        s
    }
    fn is_home(&self) -> bool {
        self.home_active && self.search.is_none()
    }
    /// True when Library is at its top level (either the single active root or
    /// the multi-root chooser `None`).
    fn is_top_level(&self) -> bool {
        if self.in_groups() {
            return self.navigation.group.is_none();
        }
        self.navigation.folder.as_deref() == self.collections.single_root(&self.roots)
    }
    /// Subtitle for Home's Library card from cached counts, without touching the index.
    fn library_card_subtitle(&self) -> String {
        if self.home.library_folders > 0 || self.home.library_books > 0 {
            smart_counts(self.home.library_folders, self.home.library_books)
        } else if self.scanning || self.home_message() == Some(HomeMessage::Finding) {
            "Scanning…".into()
        } else {
            "Empty".into()
        }
    }
    /// What Home says when it has no book to show. The worker marks the Home
    /// of an unscanned, empty index complete, and the Library counts include
    /// empty folders: only a finished scan of these folders says there are no
    /// books.
    fn home_message(&self) -> Option<HomeMessage> {
        if self.continue_id.is_some() || !self.books.is_empty() {
            return None;
        }
        if !self.home.books.is_empty() {
            return Some(HomeMessage::OpenLibrary);
        }
        // Building Home failed: nothing is known either way.
        if !self.home.complete && !self.scanning {
            return Some(HomeMessage::OpenLibrary);
        }
        let scanned = !self.scanning && self.scanned.as_ref() == Some(&self.roots);
        let unapplied = self.changes.last().is_some_and(|(revision, _)| *revision > self.worker_home_revision);
        Some(if scanned && self.pending_home.is_none() && !unapplied {
            HomeMessage::NoBooks
        } else {
            HomeMessage::Finding
        })
    }
    /// The Library subtitle where the whole one doesn't fit: books only.
    fn library_card_fallback(&self) -> String {
        match self.home.library_books {
            0 => self.library_card_subtitle(),
            books => counted(books, "book"),
        }
    }
    /// Reads `stats/summary.json` again for the Reading stats card, at
    /// startup, back on Home and on waking (today may have changed). Not
    /// while a book is open: its writer updates the file when it goes idle,
    /// so it is current only once the reader is dropped.
    fn reload_stats_card(&mut self) {
        if self.reader.is_none() {
            let summary = crate::stats::store::read_summary(&self.store.root());
            self.stats_subtitle = stats_subtitle(summary.as_ref(), crate::stats::Day::today());
        }
    }
    fn home_status(&self) -> (Option<HomeMessage>, String) {
        (self.home_message(), self.library_card_subtitle())
    }
    /// Scan results change Home's message and subtitle without changing its
    /// books.
    fn redraw_home_status(&self, cx: &mut EventCx) {
        if self.is_home() && self.reader.is_none() && self.drawn_home.as_ref().is_some_and(|d| *d != self.home_status())
        {
            cx.redraw();
        }
    }
    /// `New folder` is shown inside any folder during normal browsing and
    /// Cut-and-paste carrying, hidden at the multi-root list and during multi-select.
    pub(super) fn show_new_folder(&self) -> bool {
        !self.in_groups() && self.navigation.folder.is_some() && (self.selection.is_none() || self.carrying())
    }
    /// The sort button shows in Search and, like `New folder`, inside folders
    /// outside multi-select (the multi-root list holds only folders). In a
    /// view of groups it shows except inside a series, always in series
    /// order; at the top it still switches Tiles and List.
    pub(super) fn show_sort(&self) -> bool {
        let here = if self.search.is_some() {
            true
        } else if self.in_groups() {
            !self.in_series()
        } else {
            self.navigation.folder.is_some()
        };
        !self.is_home() && here && (self.selection.is_none() || self.carrying())
    }
    /// Updates the Library or Search header bounds when controls
    /// (Back, Sort and `New folder`, compact pager) appear or hide.
    pub(super) fn update_header_rect(&mut self, t: &Theme) {
        if self.is_home() {
            return;
        }
        if self.search.is_some() {
            let right = if self.show_sort() {
                self.sort_button.rect().x - t.mm(1.5)
            } else if self.pager.visible() {
                self.pager.rect().x - t.mm(3.0)
            } else {
                self.screen.right() - t.margin
            };
            self.header = Rect::new(t.margin, self.header.y, (right - t.margin).max(0), self.header.h);
            return;
        }
        let header_y = t.top_bar + t.mm(LIBRARY_HEADER_TOP_MM);
        let header_h = t.mm(LIBRARY_HEADER_H_MM);
        let left = if self.is_top_level() {
            t.margin
        } else {
            (t.margin + t.icon + t.mm(2.0)).max(self.back.rect().right() + t.mm(0.5))
        };
        let right = if self.show_sort() {
            self.sort_button.rect().x - t.mm(1.5)
        } else if self.show_new_folder() {
            self.new_folder.rect().x - t.mm(1.5)
        } else if self.pager.visible() {
            self.pager.rect().x - t.mm(3.0)
        } else {
            self.screen.right() - t.margin
        };
        let right = self.place_browse(right, t);
        self.path_rect = Rect::new(left, header_y, (right - left).max(0), header_h);
    }
    /// Library folder header subtitle: `paste_reason()` whenever Paste is
    /// disabled, otherwise `"Scanning…"` or the smart folder/book count
    /// (counting all books in this folder and its subfolders).
    pub(super) fn library_subtitle(&self) -> String {
        if let Some(reason) = self.paste_reason() {
            reason.to_owned()
        } else if self.in_groups() {
            self.group_subtitle()
        } else if self.scanning {
            "Scanning…".into()
        } else {
            smart_counts(self.folders.len(), self.collections.book_count(self.navigation.folder.as_deref()))
        }
    }
    /// Loading the browsing model is explicitly deferred until the user asks for it.
    fn prepare_browsing(&mut self) {
        if self.browsing_ready {
            return;
        }
        // Usually the worker's first pass has published the index with its
        // hierarchy by now; reading and building them here is the fallback.
        let snapshot = self.pending.take();
        let complete = snapshot.as_ref().is_none_or(|s| !s.partial);
        let (mut index, revision, built, groups) = snapshot
            .map_or_else(|| (self.store.library(), 0, None, None), |s| (s.index, s.revision, s.collections, s.groups));
        // Before browsing, only Home deletions can be queued. Their removals
        // are idempotent, so replaying them over the saved index is safe even
        // when the worker already saved them.
        let mut replayed = false;
        for (r, change) in &self.changes {
            if *r > revision {
                change.apply(&mut index);
                replayed = true;
            }
        }
        self.index = index;
        self.index_revision = revision;
        self.sort_keys.clear();
        let started = std::time::Instant::now();
        let prebuilt = self.use_collections(built, groups, replayed);
        log::info!(
            "startup stage: collections books={} elapsed_us={} prebuilt={prebuilt}",
            self.index.books.len(),
            started.elapsed().as_micros()
        );
        if complete {
            self.navigation.folder = self.collections.restore_for(self.navigation.folder.as_deref(), &self.roots);
            self.restore_group();
        }
        self.browsing_ready = true;
    }
    fn refresh(&mut self, t: &Theme) {
        if self.is_home() {
            self.refresh_home(t);
            return;
        }
        self.pending_opened = false;
        self.prepare_browsing();
        let started = std::time::Instant::now();
        let in_library = self.search.is_none();
        let top_level = self.is_top_level();
        self.back.enabled = !top_level;
        self.new_folder.enabled = self.navigation.folder.as_deref().is_some_and(|p| self.folder_creatable(p));
        let in_groups = in_library && self.in_groups();
        self.folders = if in_library && !in_groups {
            self.collections.children(self.navigation.folder.as_deref())
        } else {
            Vec::new()
        };
        if in_groups && self.navigation.browse == Browse::Status {
            // A state change can empty the open group.
            let place = self.navigation.group_place();
            self.restore_group();
            if self.navigation.group_place() != place {
                self.pager.page = self.navigation.page();
            }
        }
        let group_view = in_groups.then(|| self.group_view());
        let ranks = self.sort_ranks();
        let folder = self.navigation.folder.as_ref().and_then(|p| self.collections.folders.get(p));
        let books = &self.index.books;
        let mut in_series = false;
        let mut shown: Vec<usize> = if let Some(view) = group_view {
            self.tiles = view.tiles;
            in_series = view.in_series;
            view.books.into_iter().filter(|&i| books.get(i).is_some_and(|b| b.available)).collect()
        } else {
            self.tiles = Vec::new();
            if let Some(search) = &self.search {
                (0..books.len())
                    .filter(|&i| books[i].available && search.cache.matches(&books[i], &search.folded, &search.scope))
                    .collect()
            } else {
                // The hierarchy was built from this index: its positions hold.
                folder.map_or_else(Vec::new, |f| f.indices.clone())
            }
        };
        if !in_series {
            sort::order_by_keys(books, self.sort_keys.get(books, self.sort, &ranks), &mut shown);
        }
        self.books = shown.into_iter().map(|i| books[i].clone()).collect();
        // The resume card lives on Home only; Library and Search are plain grids.
        self.continue_id = None;
        self.continue_rect = Rect::default();
        self.home_divider_y = None;
        self.library_card = Rect::default();
        self.stats_card = Rect::default();
        let landscape = self.screen.w > self.screen.h;
        let width = self.screen.w - 2 * t.margin;
        let pager_w = Pager::compact_width(t);
        let pager_h = t.mm(4.1);
        let grid_bottom = self.screen.bottom() - t.margin;
        if let Some(search) = &mut self.search {
            search.all.kind = if search.scope == Scope::All { ButtonKind::Primary } else { ButtonKind::Secondary };
            search.current.kind = if search.scope == Scope::All { ButtonKind::Secondary } else { ButtonKind::Primary };
            let y = t.top_bar + t.mm(2.0);
            let gap = t.mm(2.0);
            let header_y = if landscape {
                // One row for the field and scope so the top row of results
                // stays visible above the open keyboard.
                let w = (width * 2 / 5 - gap) / 2;
                let field_w = width - 2 * (w + gap);
                search.field.place(Rect::new(t.margin, y, field_w, t.target));
                search.all.place(Rect::new(t.margin + field_w + gap, y, w, t.target), t);
                search.current.place(Rect::new(self.screen.right() - t.margin - w, y, w, t.target), t);
                y + t.target + t.mm(1.8)
            } else {
                search.field.place(Rect::new(t.margin, y, width, t.target));
                let scope_y = y + t.target + gap;
                let w = (width - gap) / 2;
                search.all.place(Rect::new(t.margin, scope_y, w, t.target), t);
                search.current.place(Rect::new(t.margin + w + gap, scope_y, w, t.target), t);
                scope_y + t.target + t.mm(1.7)
            };
            let header_h = t.mm(7.0);
            let grid_top = header_y + header_h + t.mm(1.8);
            let area = Rect::new(t.margin, grid_top, width, (grid_bottom - grid_top).max(t.target));
            self.grid = library_grid(self.screen, area, self.books.len(), self.view, false, t);
            self.pager.set(self.pager.page, self.grid.paging().pages());
            self.grid.page = self.pager.page;
            search.page = self.pager.page;
            let header_cy = header_y + header_h / 2;
            let pager_rect =
                Rect::new(self.screen.right() - t.margin - pager_w, header_cy - pager_h / 2, pager_w, pager_h);
            self.pager.place(pager_rect, t);
            let sort_cx = if self.pager.visible() {
                pager_rect.x - t.mm(6.0) - t.icon / 2
            } else {
                self.screen.right() - t.margin - t.icon / 2
            };
            self.sort_button.place_at(Point::new(sort_cx, header_cy), t);
            self.header = Rect::new(t.margin, header_y, 0, header_h);
            self.update_header_rect(t);
            self.path_rect = Rect::default();
        } else {
            let header_y = t.top_bar + t.mm(LIBRARY_HEADER_TOP_MM);
            let back_cy = header_y + t.mm(3.6);
            let controls_cy = header_y + t.mm(5.7);
            self.grid = self.browsing_grid(self.lead() + self.books.len(), self.folders_only(), t);
            self.pager.set(self.pager.page, self.grid.paging().pages());
            self.grid.page = self.pager.page;
            let pager_rect =
                Rect::new(self.screen.right() - t.margin - pager_w, controls_cy - pager_h / 2, pager_w, pager_h);
            self.pager.place(pager_rect, t);
            self.back.place_at(Point::new(t.margin + t.icon / 2, back_cy), t);
            let new_folder_cx = if self.pager.visible() {
                pager_rect.x - t.mm(6.0) - t.icon / 2
            } else {
                self.screen.right() - t.margin - t.icon / 2
            };
            self.new_folder.place_at(Point::new(new_folder_cx, controls_cy), t);
            // No New folder in a view of groups: Sort takes its place.
            let sort_cx = if self.in_groups() { new_folder_cx } else { new_folder_cx - t.target };
            self.sort_button.place_at(Point::new(sort_cx, controls_cy), t);
            self.update_header_rect(t);
            self.header = Rect::default();
        }
        self.load_page_states();
        self.retain_selection();
        self.prioritize();
        log::debug!("startup stage: view books={} elapsed_us={}", self.books.len(), started.elapsed().as_micros());
    }
    /// Home's grid: the recents, or the shelf while there are none. Never both.
    fn home_grid_books(&self, recents: usize, shelf: usize) -> Vec<Book> {
        let mut entries = self.home.recents(recents);
        if entries.is_empty() {
            entries = self.home.shelf(shelf);
        }
        entries.iter().map(|e| e.book.clone()).collect()
    }
    fn refresh_home(&mut self, t: &Theme) {
        let width = self.screen.w - 2 * t.margin;
        let landscape = self.screen.w > self.screen.h;
        let narrow = self.screen.w < t.mm(100.0);
        let short = self.screen.h < t.mm(100.0);
        let card_h = t.mm(13.2).min(self.screen.h / 8).max(t.target);
        let cards = Rect::new(t.margin, self.screen.bottom() - t.margin - card_h, width, card_h);
        let card_w = (width - t.mm(HOME_CARD_GAP_MM)) / 2;
        self.library_card = Rect { w: card_w, ..cards };
        self.stats_card = Rect { x: cards.right() - card_w, w: card_w, ..cards };
        self.folders.clear();
        self.continue_id = self.home.resume().map(|e| e.book.id.clone());
        self.home_divider_y = None;

        // The update notice's spot stays reserved inside the gap above the
        // bottom cards (or under Recent books in landscape), so a check
        // finishing never moves anything.
        let notice_h = t.mm(8.2);
        let notice_y = self.library_card.y - t.mm(1.5) - notice_h;
        let content_top = t.top_bar + t.mm(if narrow || short { 2.5 } else { 3.5 });
        let content_bottom = notice_y - t.mm(1.4);
        let header_h = t.mm(4.5);
        let header_gap = t.mm(if narrow || short { 2.0 } else { 2.7 });
        let recent_labels_h = t.mm(HOME_RECENT_LABELS_MM);

        let prompt_top = t.top_bar + t.mm(4.0);
        self.home_prompt = Rect::new(t.margin, prompt_top, width, (notice_y - prompt_top).max(t.target));
        let button_w = width.min(t.mm(70.0));
        let button = Rect::new(self.screen.w / 2 - button_w / 2, 0, button_w, t.button_h);
        let block_h = t.mm(HOME_PROMPT_MM) + 2 * t.button_h + t.mm(2.0);
        let button_y = self.home_prompt.center().y - block_h / 2 + t.mm(HOME_PROMPT_MM);
        self.home_transfer.place(Rect { y: button_y, ..button }, t);
        self.home_folders.place(Rect { y: button_y + t.button_h + t.mm(2.0), ..button }, t);

        if landscape && self.continue_id.is_some() {
            // Continue reading on the left, Recent books + reserved notice on
            // the right, the Library and Reading stats cards along the bottom.
            let col_gap = t.mm(if short { 4.5 } else { 5.0 });
            let left_w = (width - col_gap) / 2;
            let right_x = t.margin + left_w + col_gap;
            let right_w = width - left_w - col_gap;
            let max_cover_w = left_w * 42 / 100;
            let max_h_from_w = max_cover_w * 3 / 2;
            let max_h_from_band = (self.library_card.y - t.mm(3.0) - content_top).max(t.target);
            let continue_h = t.mm(39.6).min(max_h_from_w).min(max_h_from_band);
            self.continue_rect = Rect::new(t.margin, content_top, left_w, continue_h);

            self.header = Rect::new(right_x, content_top, right_w, header_h);
            let cols = (right_w / t.mm(17.0)).clamp(1, 3) as usize;
            let gap_x = t.mm(if right_w < t.mm(60.0) { 2.4 } else { 3.0 });
            let cell_w = (right_w - gap_x * (cols as i32 - 1)).max(1) / cols as i32;
            let ideal_grid_h = cell_w * 3 / 2 + recent_labels_h;
            self.books = self.home_grid_books(cols, cols);
            self.grid = Grid::new(self.books.len(), cols, 1);
            let grid_y = self.header.bottom() + header_gap;
            let grid_h = (content_bottom - grid_y).min(ideal_grid_h).max(t.target);
            self.grid.place(Rect::new(right_x, grid_y, right_w, grid_h), gap_x, 0);
            self.notice_rect = Rect::new(right_x, notice_y, right_w, notice_h);
        } else {
            let cols = if width >= t.mm(75.0) { 4 } else { (width / t.mm(19.0)).clamp(1, 4) as usize };
            let gap_x = t.mm(if narrow { 2.6 } else { 3.4 });
            let cell_w = (width - gap_x * (cols as i32 - 1)).max(1) / cols as i32;
            let ideal_grid_h = cell_w * 3 / 2 + recent_labels_h;
            // A shelf alone on Home takes two rows where they fit, with
            // covers a little smaller on a short screen.
            let gap_y = t.mm(3.4);
            let alone_h = content_bottom - content_top - header_h - header_gap;
            let two_rows = self.continue_id.is_none()
                && self.home.recents(1).is_empty()
                && (alone_h - gap_y) / 2 >= ideal_grid_h * 85 / 100;
            let rows = if two_rows { 2 } else { 1 };
            self.books = self.home_grid_books(cols, cols * rows);
            self.grid = Grid::new(self.books.len(), cols, rows);
            let ideal_grid_h = if two_rows { 2 * ideal_grid_h + gap_y } else { ideal_grid_h };

            if self.continue_id.is_some() {
                let div_gap_top = t.mm(if narrow { 3.2 } else { 5.2 });
                let div_gap_bot = t.mm(if narrow { 2.6 } else { 3.8 });
                let overhead = div_gap_top + div_gap_bot + header_h + header_gap;
                let max_continue_h = t.mm(39.6);
                let spare = content_bottom - content_top - overhead - ideal_grid_h;
                let continue_h =
                    spare.clamp(t.mm(28.0), max_continue_h).min((content_bottom - content_top).max(t.target));
                self.continue_rect = Rect::new(t.margin, content_top, width, continue_h);
                let div_y = self.continue_rect.bottom() + div_gap_top;
                if !self.books.is_empty() {
                    self.home_divider_y = Some(div_y);
                }
                self.header = Rect::new(t.margin, div_y + div_gap_bot, width, header_h);
            } else {
                self.continue_rect = Rect::default();
                self.header = Rect::new(t.margin, content_top, width, header_h);
            }
            let grid_y = self.header.bottom() + header_gap;
            let grid_h = (content_bottom - grid_y).min(ideal_grid_h).max(t.target);
            self.grid.place(Rect::new(t.margin, grid_y, width, grid_h), gap_x, gap_y);
            self.notice_rect = Rect::new(t.margin, notice_y, width, notice_h);
        }
        self.prioritize();
    }
    /// Covers of visible books come first, then those of visible previews.
    /// List shows neither.
    fn prioritize(&mut self) {
        if self.list() {
            self.library.prioritize(Vec::new());
            return;
        }
        self.pick_previews();
        let mut ids: Vec<_> = self.continue_id.iter().cloned().collect();
        ids.extend(self.grid.cells().iter().filter_map(|(i, _)| self.grid_book(*i)).map(|b| b.id.clone()));
        for folder in self.visible_folders() {
            ids.extend(self.preview_books(folder).map(|b| b.id.clone()));
        }
        for (i, _) in self.grid.cells() {
            if let Some(tile) = self.tile(i) {
                ids.extend(self.tile_previews(tile).into_iter().map(|b| b.id.clone()));
            }
        }
        self.library.prioritize(ids);
    }
    /// The books `folder`'s tile shows: the prefix of its pick the mode uses.
    fn preview_books(&self, folder: &std::path::Path) -> impl Iterator<Item = &Book> {
        let picks = self.previews.get(folder).unwrap_or_default();
        picks.iter().take(self.folder_preview.slots()).filter_map(|&i| self.index.books.get(i))
    }
    fn visible_folders(&self) -> impl Iterator<Item = &PathBuf> {
        self.grid.cells().into_iter().filter_map(|(i, _)| self.folders.get(i))
    }
    /// Folders on the current page and the pages either side of it.
    fn nearby_folders(&self) -> impl Iterator<Item = &PathBuf> {
        let page = self.grid.page;
        (page.saturating_sub(1)..=page + 1)
            .flat_map(|p| self.grid.cells_for_page(p))
            .filter_map(|(i, _)| self.folders.get(i))
    }
    /// Picks previews for the folder tiles on the current page and the pages
    /// either side, which the prefetcher prepares. The opened order is read
    /// on first need, so views without folders read nothing.
    fn pick_previews(&mut self) {
        let page = self.grid.page;
        let nearby_tiles: Vec<usize> = (page.saturating_sub(1)..=page + 1)
            .flat_map(|p| self.grid.cells_for_page(p))
            .filter_map(|(i, _)| self.tile(i).map(|_| i - self.folders.len()))
            .collect();
        if self.folder_preview == FolderPreview::Icon
            || (self.nearby_folders().next().is_none() && nearby_tiles.is_empty())
        {
            return;
        }
        if !self.previews.has_order() {
            let started = std::time::Instant::now();
            let opened = self.store.opened().unwrap_or_default();
            self.previews.set_order(&opened);
            log::debug!("opened order: {} books in {:?}", opened.books.len(), started.elapsed());
        }
        let started = std::time::Instant::now();
        let folders: Vec<_> = self.nearby_folders().cloned().collect();
        self.previews.update(&self.index, &self.collections, &folders);
        let tiles = nearby_tiles.iter().map(|&i| (self.tiles[i].place.as_str(), self.tiles[i].books.as_slice()));
        self.previews.update_groups(&self.index, tiles);
        log::debug!(
            "folder previews: {} folders, {} groups in {:?}",
            folders.len(),
            nearby_tiles.len(),
            started.elapsed()
        );
    }
    /// The opened order when the sort needs it (Recently read), read on first
    /// need as folder previews read it.
    fn sort_ranks(&mut self) -> Arc<Ranks> {
        if self.sort != Sort::RecentlyRead {
            return Arc::default();
        }
        if !self.previews.has_order() {
            let opened = self.store.opened().unwrap_or_default();
            self.previews.set_order(&opened);
        }
        self.previews.ranks().unwrap_or_default()
    }
    /// Every new index or folder list goes through here, so preview picks and
    /// sort keys, which hold index positions, never outlive their index.
    fn rebuild_collections(&mut self) {
        self.collections = Arc::new(Collections::from_index(&self.index, &self.roots));
        self.groups = None;
        self.index_states_changed();
        self.previews.index_changed();
        self.sort_keys.clear();
    }
    /// Takes a hierarchy the worker built for the index just applied, unless
    /// the folder list changed since or edits were replayed over that index.
    /// Returns whether it could.
    fn use_collections(
        &mut self,
        built: Option<(Vec<PathBuf>, Arc<Collections>)>,
        groups: Option<Arc<Groups>>,
        replayed: bool,
    ) -> bool {
        match built {
            Some((roots, collections)) if roots == self.roots && !replayed => {
                self.collections = collections;
                self.groups = groups;
                // Previews pick by cover; the sort keys don't look at one
                // (callers drop them when the index changed otherwise).
                self.index_states_changed();
                self.previews.index_changed();
                true
            }
            _ => {
                self.rebuild_collections();
                false
            }
        }
    }
    /// Folders inside a folder share its parent, already shown in the path
    /// row, so their tiles give that line to the preview. Only configured
    /// roots at the top level can share a name; those keep their parent.
    fn shared_names(&self) -> HashSet<String> {
        if self.navigation.folder.is_some() {
            return HashSet::new();
        }
        let mut seen = HashSet::new();
        self.folders.iter().map(|p| collections::name(p)).filter(|name| !seen.insert(name.clone())).collect()
    }
    /// Browsing grid layout (outside search) for `count` items, in rows of
    /// one line when the view holds only folders (List).
    /// Shared by `refresh` and Home's off-thread warm-up so prefetched cover
    /// sizes match the browsing grid pixel-for-pixel.
    fn browsing_grid(&self, count: usize, folders_only: bool, t: &Theme) -> Grid {
        Self::browsing_grid_for(self.screen, count, self.view, folders_only, t)
    }
    fn browsing_grid_for(screen: Rect, count: usize, view: LibraryView, folders_only: bool, t: &Theme) -> Grid {
        let top = t.top_bar + t.mm(LIBRARY_HEADER_TOP_MM) + t.mm(LIBRARY_HEADER_H_MM) + t.mm(LIBRARY_HEADER_GAP_MM);
        let bottom = screen.bottom() - t.margin;
        let area = Rect::new(t.margin, top, screen.w - 2 * t.margin, (bottom - top).max(t.target));
        library_grid(screen, area, count, view, folders_only, t)
    }
    /// A book's cover in grid cell `cell`. Every cell's cover has the size
    /// of the narrowest cell's, so a page draws one tile thumbnail size.
    fn cover_rect(&self, cell: Rect, t: &Theme) -> Rect {
        if self.is_home() { home_recent_cover_rect(&self.grid, cell, t) } else { grid_cover_rect(&self.grid, cell, t) }
    }
    /// A folder tile's preview or icon area in `cell`, above its labels; the
    /// same size in every cell, like covers.
    fn folder_rect(&self, cell: Rect, parent_line: bool, t: &Theme) -> Rect {
        grid_folder_rect(&self.grid, cell, parent_line, t)
    }
    /// The covers Home's first draw will load: the resume card first, then
    /// the Recent books row. Shared geometry with `draw` guarantees cache hits.
    fn home_covers(&self, t: &Theme) -> Vec<CoverSpec> {
        if !self.is_home() {
            return Vec::new();
        }
        let mut specs = Vec::new();
        let mut add = |book: &Book, rect: Rect| {
            if let Cover::Ready(key) = &book.cover {
                specs.push(CoverSpec {
                    book_id: book.id.clone(),
                    key: key.clone(),
                    w: rect.w,
                    h: rect.h,
                    fit: Fit::Cover,
                });
            }
        };
        if let Some(book) = self.continue_id.as_ref().and_then(|id| self.book(id)) {
            add(book, continue_cover_rect(self.continue_rect));
        }
        for (i, cell) in self.grid.cells() {
            if let Some(book) = self.grid_book(i) {
                add(book, self.cover_rect(cell, t));
            }
        }
        specs
    }
    /// The covers on the pages either side of the current one, next page
    /// first, for the prefetcher to decode while this one is on screen.
    fn neighbour_covers(&self, t: &Theme) -> Vec<CoverSpec> {
        if self.list() {
            return Vec::new();
        }
        let page = self.grid.page;
        self.page_covers(t, [Some(page + 1), page.checked_sub(1)].into_iter().flatten())
    }
    /// The covers drawn on `pages` of the browsing grid, in that order.
    fn page_covers(&self, t: &Theme, pages: impl IntoIterator<Item = usize>) -> Vec<CoverSpec> {
        let shared_names = self.shared_names();
        let mut specs = Vec::new();
        let mut add = |book: &Book, rect: Rect, fit: Fit| {
            if let Cover::Ready(key) = &book.cover {
                specs.push(CoverSpec { book_id: book.id.clone(), key: key.clone(), w: rect.w, h: rect.h, fit });
            }
        };
        for p in pages {
            for (i, cell) in self.grid.cells_for_page(p) {
                if let Some(path) = self.folders.get(i) {
                    let parent_line = shared_names.contains(&collections::name(path));
                    let picks: Vec<&Book> = self.preview_books(path).collect();
                    let r = self.folder_rect(cell, parent_line, t);
                    for (k, rect, fit) in folder_tile::layout(self.folder_preview, picks.len(), r, t)
                        .map(|l| l.covers)
                        .unwrap_or_default()
                    {
                        add(picks[k], rect, fit);
                    }
                } else if let Some(tile) = self.tile(i) {
                    let picks = self.tile_previews(tile);
                    let r = self.folder_rect(cell, false, t);
                    for (k, rect, fit) in folder_tile::layout(self.folder_preview, picks.len(), r, t)
                        .map(|l| l.covers)
                        .unwrap_or_default()
                    {
                        add(picks[k], rect, fit);
                    }
                } else if let Some(book) = self.grid_book(i) {
                    add(book, self.cover_rect(cell, t), Fit::Cover);
                }
            }
        }
        specs
    }
    /// Items ahead of the books in the grid: folders, or group tiles.
    fn lead(&self) -> usize {
        self.folders.len() + self.tiles.len()
    }
    fn grid_book(&self, i: usize) -> Option<&Book> {
        i.checked_sub(self.lead()).and_then(|i| self.books.get(i))
    }
    fn visible_book_ids(&self) -> Vec<String> {
        self.grid.cells().into_iter().filter_map(|(i, _)| self.grid_book(i).map(|b| b.id.clone())).collect()
    }
    fn save_navigation(&mut self) {
        if let Some(search) = &mut self.search {
            search.page = self.pager.page;
            return;
        }
        if self.is_home() {
            return;
        }
        self.navigation.set_page(self.pager.page);
        self.navigation_unsaved = true;
    }
    /// Hands navigation and sort changes to the writer thread once their frame
    /// is on screen. A synced write took 5–951 ms on the Kindle (measured); on
    /// the UI thread it held back the frame, and later the next touch.
    fn persist_navigation(&mut self) {
        if std::mem::take(&mut self.navigation_unsaved)
            && let Err(e) = self.navigation_writer.save(self.navigation.clone())
        {
            self.navigation_failed(anyhow::anyhow!("Couldn't save library navigation: {e:#}"));
        }
        if std::mem::take(&mut self.choices_unsaved)
            && let Err(e) = self.navigation_writer.save_choices(Choices { sort: self.sort, view: self.view })
        {
            self.navigation_failed(anyhow::anyhow!("Couldn't save the sort and view: {e:#}"));
        }
    }
    /// Advances `settings_seen` past our own completed background sort and
    /// view writes so they don't look like external edits and trigger `prelayout_due`.
    fn drain_sort_saves(&mut self) {
        for (before, after) in self.navigation_writer.choice_saves() {
            if before == self.settings_seen {
                self.settings_seen = after;
            }
        }
    }
    /// Sleep, quit, relayout and opening Settings/Transfer wait until the
    /// newest navigation and sort are durably written.
    fn flush_navigation(&mut self) {
        self.persist_navigation();
        if let Err(e) = self.navigation_writer.flush() {
            // The writer reported this failure too; show it once.
            self.navigation_writer.errors().for_each(drop);
            self.navigation_failed(e);
        }
        self.drain_sort_saves();
    }
    /// Shown as a toast at the next tick.
    fn navigation_failed(&mut self, e: anyhow::Error) {
        self.navigation_error = Some(format!("{e:#}"));
    }
    /// Flashes only the browsing grid (covering its previous and current bounds)
    /// so the top bar, tabs and other chrome stay steady. Rows of text in List
    /// have no pictures to clean and take `Ui`.
    fn refresh_grid(&self, cx: &mut EventCx, previous: Rect) {
        let current = self.grid.rect();
        let rect = match (previous.w > 0 && previous.h > 0, current.w > 0 && current.h > 0) {
            (true, true) => previous.union(&current),
            (true, false) => previous,
            (false, true) => current,
            (false, false) => {
                cx.redraw();
                return;
            }
        };
        cx.refresh(rect, if self.list() { RefreshMode::Ui } else { RefreshMode::Clean });
    }
    /// Shows another page of the browsing grid: arrows, swipes and the page jump.
    fn go_to_page(&mut self, page: usize, cx: &mut EventCx) {
        self.pager.set(page, self.pager.pages);
        self.grid.page = self.pager.page;
        self.load_page_states();
        self.prioritize();
        self.save_navigation();
        self.refresh_grid(cx, self.grid.rect());
    }
    /// What the jump sheet shows for `page`: the first folder's name, or the
    /// first book's text in the current sort.
    fn page_start(&self, page: usize) -> String {
        let i = page * self.grid.paging().per_page;
        if let Some(path) = self.folders.get(i) {
            return collections::name(path);
        }
        if let Some(tile) = self.tile(i) {
            return tile.name.clone();
        }
        self.grid_book(i).map_or_else(String::new, |b| self.sort.page_label(b))
    }
    fn open_sort_menu(&mut self, t: &Theme) {
        let items = Sort::ALL.iter().map(|s| (None, s.label().to_owned())).collect();
        let button = self.sort_button.rect();
        let area = Rect { y: self.screen.y + t.top_bar, h: self.screen.h - t.top_bar, ..self.screen };
        // Compact rows: five short words don't need full-height rows.
        let anchor = Point::new(button.center().x, button.bottom());
        let view =
            Segmented::texts(&["Tiles", "List"], LibraryView::ALL.iter().position(|&v| v == self.view).unwrap_or(0));
        let choice = Some(("View".to_owned(), view));
        let mut menu = PopupMenu::open_with_choice(items, anchor, area, t, t.mm(SORT_ROW_MM), choice);
        menu.set_checked(Sort::ALL.iter().position(|&s| s == self.sort));
        self.overlay = Some(Overlay::Sort(menu));
    }
    /// Switches to `sort` and shows page 1 in it; persistence goes to
    /// `verso-navigation` after the frame presents. Only the grid flashes, as
    /// in paging; the pager and the menu's area take a `Ui` pass.
    fn set_sort(&mut self, sort: Sort, cx: &mut EventCx) {
        if sort == self.sort {
            return;
        }
        log::info!("library sort: {sort:?}");
        self.sort = sort;
        self.choices_unsaved = true;
        self.warm_seq = self.warm_seq.wrapping_add(1);
        let previous = self.grid.rect();
        self.pager.page = 0;
        if !self.navigation.folder_pages.is_empty() || !self.navigation.group_pages.is_empty() {
            self.navigation.folder_pages.clear();
            self.navigation.group_pages.clear();
            self.navigation_unsaved = true;
        }
        self.refresh(cx.theme);
        self.refresh_grid(cx, previous);
    }
    /// Switches Library and Search to `view`; persistence goes to
    /// `verso-navigation` after the frame presents, like the sort.
    fn set_view(&mut self, view: LibraryView, cx: &mut EventCx) {
        if view == self.view {
            return;
        }
        let previous = self.grid.rect();
        self.switch_view(view, cx.theme);
        self.choices_unsaved = true;
        self.refresh_grid(cx, previous);
    }
    /// Shows `view` from the page holding the first item on screen now.
    fn switch_view(&mut self, view: LibraryView, t: &Theme) {
        log::info!("library view: {view:?}");
        let first = self.grid.page * self.grid.paging().per_page;
        self.view = view;
        self.warm_seq = self.warm_seq.wrapping_add(1);
        if self.is_home() {
            self.warm_due = true;
            return;
        }
        self.refresh(t);
        self.pager.set(first / self.grid.paging().per_page.max(1), self.pager.pages);
        self.grid.page = self.pager.page;
        self.load_page_states();
        self.save_navigation();
        self.prioritize();
    }
    fn open_library(&mut self, cx: &mut EventCx) {
        self.end_selection(cx);
        self.home_active = false;
        self.prepare_browsing();
        self.pager.page = self.navigation.page();
        self.refresh(cx.theme);
        self.save_navigation();
        cx.refresh(self.screen, RefreshMode::Clean);
    }
    fn open_home(&mut self, cx: &mut EventCx) {
        if self.is_home() || self.carrying() {
            return;
        }
        self.end_selection(cx);
        if self.search.is_none() {
            self.save_navigation();
        }
        self.home_active = true;
        self.refresh(cx.theme);
        cx.refresh(self.screen, RefreshMode::Clean);
    }
    fn navigate(&mut self, folder: Option<PathBuf>, cx: &mut EventCx) {
        if !self.carrying() {
            self.end_selection(cx);
        }
        let started = std::time::Instant::now();
        let old_grid = self.grid.rect();
        self.home_active = false;
        self.prepare_browsing();
        self.navigation.set_page(self.pager.page);
        self.navigation.folder =
            folder.or_else(|| self.collections.single_root(&self.roots).map(std::path::Path::to_owned));
        self.pager.page = self.navigation.page();
        self.refresh(cx.theme);
        self.save_navigation();
        self.refresh_grid(cx, old_grid);
        log::info!("collection switch {:?}: prepared in {:?}", self.navigation.folder, started.elapsed());
    }
    /// Library folders edited in Settings: scan the new list. The index that
    /// scan publishes rebuilds collections and restores navigation as usual.
    fn apply_folder_changes(&mut self, cx: &mut EventCx) {
        self.drain_sort_saves();
        let saves = self.store.settings_saves();
        if saves == self.settings_seen {
            return;
        }
        self.settings_seen = saves;
        self.prelayout_due = true;
        let settings = self.store.settings();
        let mode = settings.folder_preview;
        if mode != self.folder_preview {
            log::info!("folder previews: {mode:?}");
            self.folder_preview = mode;
            self.warm_seq = self.warm_seq.wrapping_add(1);
            if self.is_home() {
                self.warm_due = true;
            }
            // Picks don't depend on the mode; each mode shows a prefix.
            self.thumbnails.clear();
            if !self.is_home() {
                self.refresh(cx.theme);
                cx.refresh(self.screen, RefreshMode::Clean);
            }
        }
        // Badges and progress bars are lines and text over still covers: the
        // tiles' own hints refresh what changed, without a flash.
        if settings.series_badges != self.series_badges {
            self.series_badges = settings.series_badges;
            cx.redraw();
        }
        if progress::Look::of(&settings) != self.progress {
            self.progress = progress::Look::of(&settings);
            cx.redraw();
        }
        if settings.library_view != self.view {
            self.choices_unsaved = false;
            self.switch_view(settings.library_view, cx.theme);
            if !self.is_home() {
                cx.refresh(self.screen, RefreshMode::Clean);
            }
        }
        if settings.library_sort != self.sort {
            log::info!("library sort: {:?}", settings.library_sort);
            self.sort = settings.library_sort;
            self.choices_unsaved = false;
            self.warm_seq = self.warm_seq.wrapping_add(1);
            self.pager.page = 0;
            if !self.navigation.folder_pages.is_empty() || !self.navigation.group_pages.is_empty() {
                self.navigation.folder_pages.clear();
                self.navigation.group_pages.clear();
                self.navigation_unsaved = true;
            }
            if self.is_home() {
                self.warm_due = true;
            } else {
                self.refresh(cx.theme);
                cx.refresh(self.screen, RefreshMode::Clean);
            }
        }
        let roots = self.store.library_folders();
        if roots != self.roots {
            log::info!("library folders changed: {roots:?}");
            self.end_selection(cx);
            self.roots = roots.clone();
            self.warm_seq = self.warm_seq.wrapping_add(1);
            if self.is_home() {
                self.warm_due = true;
            }
            // Setup may have asked for this list already: its pass's status
            // is still in the mailbox.
            if self.library.set_roots(roots) {
                self.scanning = true;
                self.working = true;
            }
            if self.browsing_ready {
                // Folders outside the new list leave Collections at once.
                self.rebuild_collections();
                self.navigation.folder = self.collections.restore_for(self.navigation.folder.as_deref(), &self.roots);
                self.home.set_library_counts(self.collections.top_level_counts(&self.roots));
            }
            self.refresh(cx.theme);
            cx.redraw();
        }
    }
    /// A published index waits for touches and overlays in `pending`. The
    /// saved index, unchanged, is only of use before browsing has read one.
    fn receive(&mut self, snapshot: Snapshot, cx: &mut EventCx) {
        self.prelayout_due = true;
        if snapshot.cached && self.browsing_ready {
            return;
        }
        self.pending = Some(snapshot);
        self.apply_pending(cx);
    }
    /// A menu, sheet or dialog is open over the screen.
    fn overlay_open(&self) -> bool {
        self.overlay.is_some()
    }
    fn apply_pending(&mut self, cx: &mut EventCx) {
        if self.touching || self.overlay_open() || self.reader.is_some() {
            return;
        }
        self.apply_update_status(cx);
        if let Some(mut home) = self.pending_home.take()
            && {
                let mut replayed = false;
                for (revision, change) in &self.changes {
                    if *revision > self.pending_home_revision {
                        change.apply_home(&mut home, &self.roots);
                        replayed = true;
                    }
                }
                if replayed && self.browsing_ready {
                    home.set_library_counts(self.collections.top_level_counts(&self.roots));
                }
                self.home != home
            }
        {
            self.home = home;
            if self.is_home() {
                self.refresh(cx.theme);
                cx.redraw();
            }
        }
        self.redraw_home_status(cx);
        // Retain only the newest index while Home is visible. Do not prepare it.
        if self.is_home() {
            return;
        }
        let opened_changed = std::mem::take(&mut self.pending_opened);
        let old_grid = self.grid.rect();
        let before_visible = (opened_changed && self.sort == Sort::RecentlyRead).then(|| self.visible_book_ids());
        let mut refreshed = false;
        let mut grid_flashed = false;
        if let Some(mut snapshot) = self.pending.take() {
            let mut replayed = false;
            for (revision, change) in &self.changes {
                if *revision > snapshot.revision {
                    change.apply(&mut snapshot.index);
                    replayed = true;
                }
            }
            let started = std::time::Instant::now();
            cx.redraw();
            self.sort_keys.index_changed(&self.index.books, &snapshot.index.books);
            self.index = snapshot.index;
            self.index_revision = snapshot.revision;
            self.prune_changes();
            self.use_collections(snapshot.collections.take(), snapshot.groups.take(), replayed);
            if let Some(search) = &mut self.search {
                search.cache.sync(&self.index);
            }
            let old_navigation = self.navigation.clone();
            let place = |n: &Navigation| (n.folder.clone(), n.group.clone(), n.series.clone());
            let old_folder = place(&self.navigation);
            // Initial metadata checkpoints may not yet contain the saved folder.
            if !snapshot.partial {
                self.navigation.folder = self.collections.restore_for(self.navigation.folder.as_deref(), &self.roots);
                self.navigation.folder_pages.retain(|p, _| self.collections.folders.contains_key(p));
                self.restore_group();
                self.home.set_library_counts(self.collections.top_level_counts(&self.roots));
            }
            if old_folder != place(&self.navigation) && !self.carrying() {
                self.end_selection(cx);
            }
            let page = self.pager.page;
            self.pager.page = self.search.as_ref().map_or_else(|| self.navigation.page(), |s| s.page);
            self.refresh(cx.theme);
            refreshed = true;
            if !snapshot.partial {
                if self.search.is_none() {
                    self.navigation.set_page(self.pager.page);
                }
                self.navigation_unsaved |= old_navigation != self.navigation;
            }
            if self.search.is_none() && (self.pager.page != page || old_folder != place(&self.navigation)) {
                self.refresh_grid(cx, old_grid);
                grid_flashed = true;
            }
            log::info!(
                "startup stage: snapshot application books={} elapsed_us={}",
                self.index.books.len(),
                started.elapsed().as_micros()
            );
        }
        if let Some(before) = before_visible {
            if !refreshed {
                self.refresh(cx.theme);
            }
            if !grid_flashed && self.visible_book_ids() != before {
                self.refresh_grid(cx, old_grid);
            }
        } else if opened_changed && !refreshed && self.browsing_ready {
            self.prioritize();
        }
    }
    fn toggle_search(&mut self, cx: &mut EventCx) {
        self.end_selection(cx);
        if let Some(search) = self.search.take() {
            self.search_cache = search.cache;
            self.search_action.icon = Icon::Search;
            self.pager.page = self.navigation.page();
            self.refresh(cx.theme);
            self.save_navigation();
        } else {
            self.save_navigation();
            self.prepare_browsing();
            let mut cache = std::mem::take(&mut self.search_cache);
            let started = std::time::Instant::now();
            cache.sync(&self.index);
            log::info!("search cache: {} books in {:?}", self.index.books.len(), started.elapsed());
            let here = if self.home_active {
                None
            } else if self.in_groups() {
                self.group_scope()
            } else {
                self.navigation.folder.clone().map(Scope::Collection)
            };
            let mut current = Button::new("This folder", ButtonKind::Secondary);
            current.enabled = here.is_some();
            let mut keyboard = Keyboard::default();
            keyboard.visible = true;
            keyboard.place(self.screen, cx.theme);
            let mut field = TextField::new("Title, author or filename");
            field.focused = true;
            self.search = Some(SearchSession {
                field,
                folded: String::new(),
                debounce_at: None,
                scope: Scope::All,
                here,
                page: 0,
                cache,
                all: Button::new("All books", ButtonKind::Primary),
                current,
                keyboard,
            });
            self.search_action.icon = Icon::Close;
            self.pager.page = 0;
            self.refresh(cx.theme);
        }
    }

    fn apply_search(&mut self, cx: &mut EventCx) {
        let Some(search) = &mut self.search else { return };
        search.debounce_at = None;
        let folded = search::fold(search.field.value().trim());
        if folded == search.folded {
            return;
        }
        self.selection = None;
        let started = std::time::Instant::now();
        search.folded = folded;
        self.pager.page = 0;
        self.refresh(cx.theme);
        cx.redraw();
        log::debug!("search query: {} matches prepared in {:?}", self.books.len(), started.elapsed());
    }

    fn edit_search(&mut self, input: &TextInput, cx: &mut EventCx) {
        let Some(search) = &mut self.search else { return };
        if matches!(input, TextInput::Submit | TextInput::Dismiss) {
            search.keyboard.visible = false;
            search.field.focused = false;
            self.apply_search(cx);
        } else if search.field.edit(input) {
            let had_selection = self.selection.take().is_some();
            if matches!(input, TextInput::Clear) {
                self.apply_search(cx);
            } else {
                if search::fold(search.field.value().trim()) == search.folded {
                    search.debounce_at = None;
                } else {
                    // Coalesce rapid keystrokes so sorting and grid redraws wait for a brief pause.
                    search.debounce_at = Some(cx.now + SEARCH_DEBOUNCE);
                }
                if had_selection {
                    self.update_header_rect(cx.theme);
                }
            }
        }
    }

    fn book(&self, id: &str) -> Option<&Book> {
        self.books
            .iter()
            .find(|b| b.id == id)
            .or_else(|| self.home.books.iter().find(|e| e.book.id == id).map(|e| &e.book))
    }
    /// Home entries are display summaries: use the full index when opening a
    /// reader so language and other source metadata reach its lookup session.
    fn reading_book(&self, id: &str) -> Option<Book> {
        let displayed = self.book(id)?.clone();
        if !self.is_home() {
            return Some(displayed);
        }
        let full = |index: &LibraryIndex| {
            index
                .books
                .iter()
                .find(|book| book.id == id && book.path == displayed.path && !book.metadata_pending)
                .cloned()
        };
        (self.browsing_ready.then(|| full(&self.index)).flatten())
            .or_else(|| self.pending.as_ref().and_then(|snapshot| full(&snapshot.index)))
            .or_else(|| full(&self.store.library()))
            .or(Some(displayed))
    }
    fn open(&mut self, id: String, cx: &mut EventCx) {
        if let Some(error) = &self.engine_error {
            cx.toast(error.clone(), None);
            return;
        }
        let Some(book) = self.reading_book(&id) else { return };
        self.open_book(book, cx.theme);
    }
    /// The open book's id.
    pub fn open_book_id(&self) -> Option<&str> {
        self.reader.as_ref().map(Reader::book_id)
    }
    /// Library (a folder and page) rather than Home, under any open book.
    pub fn is_in_library(&self) -> bool {
        !self.home_active
    }
    /// A fresh `Books` after the display turned: back to the Library folder
    /// and page `Navigation` saved, or Home, and the open book reopened at
    /// the position its reader saved on the way out.
    pub fn reopen_after_relayout(&mut self, state: &RelayoutState, t: &Theme) {
        self.generation = self.generation.max(state.book_generation);
        if state.library_open {
            self.home_active = false;
            self.prepare_browsing();
            self.pager.page = self.navigation.page();
            self.refresh(t);
        }
        let Some(id) = &state.open_book else { return };
        // A book opened from search or another page isn't displayed now.
        let find = |index: &LibraryIndex| index.books.iter().find(|b| &b.id == id).cloned();
        let book = self
            .reading_book(id)
            .or_else(|| self.browsing_ready.then(|| find(&self.index)).flatten())
            .or_else(|| self.pending.as_ref().and_then(|snapshot| find(&snapshot.index)))
            .or_else(|| find(&self.store.library()));
        match book {
            Some(book) => self.open_book(book, t),
            None => log::warn!("book {id} to reopen after turning the screen is gone"),
        }
    }
    #[cfg(feature = "desktop")]
    pub fn open_path(&mut self, path: PathBuf, t: &Theme) -> anyhow::Result<()> {
        let path = std::fs::canonicalize(&path).unwrap_or(path);
        let id = crate::store::book_id(&path)?;
        let metadata = match crate::library::format::BookFormat::from_path(&path) {
            Some(crate::library::format::BookFormat::Markdown) => crate::markdown::read(&path).unwrap_or_default(),
            _ => crate::library::Metadata::default(),
        };
        self.open_book(
            Book {
                path,
                id: id.clone(),
                annotation_id: id.clone(),
                legacy_id: id,
                fingerprint: String::new(),
                fingerprint_attempted: false,
                stamp: crate::library::Stamp::default(),
                metadata,
                error: None,
                cover: Cover::Pending,
                available: true,
                metadata_pending: false,
            },
            t,
        );
        Ok(())
    }
    fn open_book(&mut self, book: Book, t: &Theme) {
        let id = book.id.clone();
        let path = book.path.clone();
        let annotation_book = book.clone();
        self.store.select_home_book(&book);
        self.save_navigation();
        self.warm_seq = self.warm_seq.wrapping_add(1);
        self.warm_touched.insert(id.clone());
        self.library.pause(true);
        self.thumbnails.clear();
        let settings = self.store.settings();
        self.worker.set_dark(settings.dark_mode);
        let (layout, typography, page) = self.open_settings(&settings, t);
        let saved = self.store.book(&id);
        self.generation += 1;
        self.reader = Some(Reader::new(
            self.screen,
            self.worker.clone(),
            self.store.clone(),
            id,
            self.generation,
            settings.clone(),
            self.fonts.clone(),
            saved.position.clone(),
        ));
        self.reader_path = Some(path.clone());
        self.reader.as_mut().unwrap().annotations(annotation_book, &saved);
        self.reader.as_mut().unwrap().reading_speed(saved.reading_speed, self.store.reading_speed());
        self.reader.as_mut().unwrap().detected_language(saved.language);
        // The end-of-book sheet's Next, from an index already in memory: the
        // reader would otherwise read the library on the UI thread.
        let index = if self.browsing_ready {
            Some(&self.index)
        } else {
            self.pending.as_ref().filter(|s| !s.partial).map(|s| &s.index)
        };
        if let Some(index) = index {
            let next = crate::document::prelayout::next_in_folder(index, &path).cloned();
            self.reader.as_mut().unwrap().next_book(next);
        }
        self.worker.send(Command::Open {
            generation: self.generation,
            path,
            layout,
            typography,
            page,
            position: saved.position,
            progress: saved.progress,
        });
    }
    /// What a book opens with. Background pre-layout uses the same, so the
    /// layout it caches is the one the reader asks for.
    fn open_settings(&self, settings: &crate::store::Settings, t: &Theme) -> (Layout, Typography, PageLayout) {
        let margin = (7.0 * t.dpi / 25.4).round() as u32;
        let layout = Layout {
            width: self.screen.w as u32,
            height: self.screen.h as u32,
            margins: [margin; 4],
            font_size: t.pt(settings.typography.size_pt) as u32,
            shaping: settings.text_shaping,
            hanging_punctuation: settings.hanging_punctuation,
        };
        (layout, settings.typography.clone(), settings.page_layout.clone())
    }
    /// When background pre-layout should start, if it's due: once the engine
    /// is up, the library has settled and nothing was touched for a while.
    fn prelayout_at(&self) -> Option<std::time::Instant> {
        (self.prelayout_due
            && self.reader.is_none()
            && self.engine_error.is_none()
            && !self.fonts.is_empty()
            && !self.scanning
            && !self.working)
            .then(|| self.last_input + PRELAYOUT_IDLE)
    }
    fn set_book_state(&mut self, id: String, state: BookState) {
        self.warm_touched.insert(id.clone());
        self.states.insert(id, state);
        self.status_groups = None;
    }
    pub(super) fn remove_book_state(&mut self, id: &str) {
        self.warm_touched.insert(id.to_owned());
        self.states.remove(id);
        self.status_groups = None;
    }
    /// Reads the reading states the page shown needs, and those of the other
    /// books shown when few are missing. Many go to the worker, which lists
    /// them off the UI thread; folder-only views read none.
    fn load_page_states(&mut self) {
        if self.states_loaded {
            return;
        }
        let started = std::time::Instant::now();
        let page: Vec<Book> = self.grid.cells().into_iter().filter_map(|(i, _)| self.grid_book(i).cloned()).collect();
        let (mut reads, mut listed) = load_states(&self.store, &mut self.states, &mut self.states_loaded, &page);
        if !self.states_loaded {
            let missing = self.books.iter().filter(|b| !self.states.contains_key(&b.id)).count();
            if missing > LISTED_STATES {
                self.request_states(missing);
            } else {
                let rest = load_states(&self.store, &mut self.states, &mut self.states_loaded, &self.books);
                (reads, listed) = (reads + rest.0, listed || rest.1);
            }
        }
        log::debug!(
            "startup stage: cached states reads={reads} listed={listed} elapsed_us={}",
            started.elapsed().as_micros()
        );
    }
    /// Asks the worker for every reading state, once per warm-up.
    pub(super) fn request_states(&mut self, missing: usize) {
        if self.states_seq == Some(self.warm_seq) {
            return;
        }
        self.warm_seq = self.warm_seq.wrapping_add(1);
        self.states_seq = Some(self.warm_seq);
        log::info!("{missing} reading states to load");
        self.library.warm(WarmRequest {
            seq: self.warm_seq,
            navigation: self.navigation.clone(),
            per_page: 0,
            folder_preview: FolderPreview::Icon,
            need_states: true,
            known_ranks: None,
            sort: self.sort,
        });
    }
    /// The index changed: Status groups are rebuilt, and a warm-up for
    /// their states, which a scan may have cancelled, asked again.
    fn index_states_changed(&mut self) {
        self.status_groups = None;
        self.states_seq = None;
    }
    /// When Home should prepare the library's first page: once the worker's
    /// index is in (preparing never reads it here), the scan is done and
    /// nothing was touched for a moment.
    fn warm_at(&self) -> Option<std::time::Instant> {
        // Only Folders is warmed; a view of groups draws from the newest snapshot.
        (self.warm_due
            && !self.in_groups()
            && self.is_home()
            && self.reader.is_none()
            && self.selection.is_none()
            && !self.overlay_open()
            && !self.touching
            && !self.scanning
            && (self.browsing_ready || self.pending.is_some()))
        .then(|| self.last_input + WARM_IDLE)
    }
    /// Starts preparing the remembered Library folder and page off the UI
    /// thread. The library worker reads states and `opened.json` and picks
    /// the page's tiles; `apply_warm` absorbs them and hands covers to
    /// `verso-thumb`.
    fn warm_library(&mut self, t: &Theme) {
        self.warm_due = false;
        self.warm_seq = self.warm_seq.wrapping_add(1);
        self.warm_touched.clear();
        self.opened_touched = false;
        let per_page = self.browsing_grid(0, false, t).paging().per_page;
        // List picks no previews; the warm-up still loads reading states.
        let list = self.view == LibraryView::List;
        self.library.warm(WarmRequest {
            seq: self.warm_seq,
            navigation: self.navigation.clone(),
            per_page,
            folder_preview: if list { FolderPreview::Icon } else { self.folder_preview },
            need_states: !self.states_loaded,
            known_ranks: self.previews.ranks(),
            sort: self.sort,
        });
    }
    /// Absorbs the worker's off-thread warm-up result on the UI thread without
    /// file I/O or full-library cloning/sorting, and queues that page's covers
    /// on `verso-thumb` while still on Home.
    fn apply_warm(&mut self, mut warm: WarmResult, t: &Theme) -> usize {
        if warm.seq != self.warm_seq {
            return 0;
        }
        let started = std::time::Instant::now();
        if let Some(loaded) = warm.states.take() {
            for (id, state) in loaded {
                if !self.warm_touched.contains(&id) && !self.states.contains_key(&id) {
                    self.states.insert(id, state);
                }
            }
            self.status_groups = None;
            if warm.states_complete {
                self.states_loaded = true;
            }
        }
        if let Some(ranks) = warm.opened_ranks.take()
            && !self.opened_touched
            && !self.previews.has_order()
        {
            self.previews.set_ranks(ranks);
        }
        if !self.is_home() || self.reader.is_some() {
            return 0;
        }
        let covers = self.warm_covers(&warm, t);
        let count = covers.len();
        log::info!(
            "library warm: page {} with {} covers prepared in {:?} (worker {:?}, reads={}, listed={})",
            warm.page,
            count,
            started.elapsed(),
            warm.elapsed,
            warm.reads,
            warm.listed,
        );
        self.thumbnails.prefetch(covers);
        count
    }
    /// Converts the worker's single-page `WarmTile`s into `CoverSpec`s using
    /// the exact same grid and tile geometry as `page_covers`.
    fn warm_covers(&self, warm: &WarmResult, t: &Theme) -> Vec<CoverSpec> {
        if self.view == LibraryView::List {
            return Vec::new();
        }
        let grid = self.browsing_grid(warm.total_items, false, t);
        let mut specs = Vec::new();
        let mut add = |id: &str, cover: &Cover, rect: Rect, fit: Fit| {
            if let Cover::Ready(key) = cover {
                specs.push(CoverSpec { book_id: id.to_owned(), key: key.clone(), w: rect.w, h: rect.h, fit });
            }
        };
        for ((_, cell), tile) in grid.cells_for_page(warm.page).into_iter().zip(&warm.tiles) {
            match tile {
                WarmTile::Folder { parent_line, picks } => {
                    let r = grid_folder_rect(&grid, cell, *parent_line, t);
                    for (k, rect, fit) in folder_tile::layout(self.folder_preview, picks.len(), r, t)
                        .map(|l| l.covers)
                        .unwrap_or_default()
                    {
                        let (id, cover) = &picks[k];
                        add(id, cover, rect, fit);
                    }
                }
                WarmTile::Book { id, cover } => add(id, cover, grid_cover_rect(&grid, cell, t), Fit::Cover),
            }
        }
        specs
    }
    fn start_prelayout(&mut self, cx: &EventCx) {
        self.prelayout_due = false;
        if cx.battery.is_some_and(|b| b.percent < PRELAYOUT_MIN_BATTERY && !b.charging) {
            log::info!("prelayout: skipped on low battery");
            return;
        }
        let (layout, typography, page) = self.open_settings(&self.store.settings(), cx.theme);
        self.worker.send(Command::Prelayout { layout, typography, page });
    }
    fn returned(&mut self, cx: &mut EventCx) {
        let leave = self.reader.as_mut().map_or(Leave::Back, Reader::take_leave);
        self.library.pause(false);
        self.prelayout_due = true;
        self.warm_due = true;
        self.warm_seq = self.warm_seq.wrapping_add(1);
        self.last_input = cx.now;
        self.reload_home();
        if self.pending_home.as_ref().is_none_or(|summary| !summary.complete) {
            self.library.refresh_home();
        }
        // Only the reader writes reading state while it is open, so its book
        // is the only cached state that can be stale.
        self.reader_path = None;
        if let Some(r) = self.reader.take() {
            self.generation = r.generation();
            let id = r.book_id();
            self.set_book_state(id.to_owned(), self.store.book(id));
            // The book now leads the opened order, unless it already did.
            if !self.previews.leads(id) {
                self.previews.forget_order();
                self.opened_touched = true;
            }
        }
        // The reader is dropped, which joined its writer: the summary is current.
        self.reload_stats_card();
        self.apply_pending(cx);
        self.refresh(cx.theme);
        self.save_navigation();
        // The end-of-book sheet's Next and Home.
        match leave {
            // The old page stays up until the next book's first page.
            Leave::Next(book) => return self.open_book(*book, cx.theme),
            Leave::Home if !self.is_home() => {
                self.open_home(cx);
                if self.is_home() {
                    return; // open_home refreshed the screen
                }
            }
            Leave::Home | Leave::Back => {}
        }
        cx.refresh(self.screen, RefreshMode::Clean);
    }
    fn open_menu(&mut self, id: String, anchor: Point, t: &Theme) {
        let state = match self.states.get(&id) {
            Some(state) => state.clone(),
            None if self.states_loaded => BookState::default(),
            None => self.store.book(&id),
        };
        let mut items = vec![(Some(Icon::BookOpen), "Open".into()), (Some(Icon::Info), "Details".into())];
        if self.book(&id).is_some_and(|b| b.metadata.synopsis == Some(true)) {
            items.push((Some(Icon::List), "Synopsis".into()));
        }
        items.push(if state.finished {
            (Some(Icon::Close), "Mark unfinished".into())
        } else {
            (Some(Icon::Check), "Mark finished".into())
        });
        if self.is_home() && state.continues() {
            items.push((Some(Icon::Close), "Remove from continue reading".into()));
        }
        if !self.is_home() {
            items.push((Some(Icon::SquareCheck), "Select".into()));
        }
        // Moving is about folders: not in Search's or Browse by's groups.
        if !self.is_home() && !(self.search.is_none() && self.in_groups()) {
            items.push((Some(Icon::FolderInput), "Move".into()));
        }
        items.push((Some(Icon::Trash), "Delete…".into()));
        // Keep the top bar readable; on a short screen the menu opens beside the book.
        let area = Rect { y: self.screen.y + t.top_bar, h: self.screen.h - t.top_bar, ..self.screen };
        let menu = PopupMenu::open(items, anchor, area, t);
        self.overlay = Some(Overlay::Menu(Target::Book(id), menu));
        self.continue_press = Press::default();
        self.grid.on_gesture(&Gesture::Cancel(anchor));
    }
    /// Reads the book's synopsis from its file and shows it.
    fn show_synopsis(&mut self, id: &str, cx: &mut EventCx) {
        let Some(book) = self.book(id) else { return };
        let started = std::time::Instant::now();
        match library::read_synopsis(&book.path) {
            Ok(Some(text)) => {
                let sheet = Sheet::open("Synopsis", self.screen.h * 3 / 4, self.screen, cx.theme);
                let html = synopsis_html(&text);
                self.overlay = Some(Overlay::Synopsis(StyledSheet::new(
                    sheet,
                    self.screen,
                    &html,
                    "This book has no synopsis.",
                    "synopsis",
                    cx.theme,
                )));
                log::debug!("synopsis read in {:?}", started.elapsed());
            }
            Ok(None) => cx.toast("This book has no synopsis", None),
            Err(e) => cx.toast(format!("Couldn't read the synopsis: {e:#}"), None),
        }
    }
    /// Whether a book is finished, from the loaded states, or the saved one
    /// before they are all loaded.
    fn is_finished(&self, id: &str) -> bool {
        match self.states.get(id) {
            Some(state) => state.finished,
            None => !self.states_loaded && self.store.book(id).finished,
        }
    }
    fn mark_book(&mut self, id: &str, finished: bool, cx: &mut EventCx) {
        if let Some(book) = self.book(id) {
            self.store.select_home_book(book);
        }
        let old = match self.store.book_to_edit(id) {
            Ok(old) => old,
            Err(e) => {
                cx.toast(format!("Couldn't save book status: {e:#}"), None);
                return;
            }
        };
        let mut state = old.clone();
        state.mark_finished(finished, crate::update::unix_now());
        match self.store.save_book(id, &state) {
            Ok(()) => {
                if let Some(finish) = crate::stats::store::Finish::between(id, &old, &state, crate::clock::utc_offset) {
                    self.store.record_finished(&[(finish, self.book(id).map(crate::stats::Title::of))]);
                }
                self.set_book_state(id.to_owned(), state);
                self.state_changed(cx);
                cx.toast(if finished { "Marked finished" } else { "Marked unfinished" }, None);
            }
            Err(e) => cx.toast(format!("Couldn't save book status: {e}"), None),
        }
    }
    fn hide_from_continue(&mut self, id: &str, cx: &mut EventCx) {
        if let Some(book) = self.book(id) {
            self.store.select_home_book(book);
        }
        let mut state = match self.store.book_to_edit(id) {
            Ok(state) => state,
            Err(e) => {
                cx.toast(format!("Couldn't save book status: {e:#}"), None);
                return;
            }
        };
        state.hidden_from_continue = true;
        match self.store.save_book(id, &state) {
            Ok(()) => {
                self.set_book_state(id.to_owned(), state);
                self.state_changed(cx);
                cx.toast("Removed from continue reading", None);
            }
            Err(e) => cx.toast(format!("Couldn't save book status: {e}"), None),
        }
    }
    /// After the KOReader import wrote many states (and rebuilt Home and the
    /// opened order): forget every cached state and reload what's shown. A
    /// warm-up still under way would bring old states back, so it's dropped.
    fn reload_bulk_states(&mut self, cx: &mut EventCx) {
        let saves = self.store.bulk_saves();
        if saves == self.bulk_saves_seen {
            return;
        }
        self.bulk_saves_seen = saves;
        self.states.clear();
        self.states_loaded = false;
        self.index_states_changed();
        self.warm_seq = self.warm_seq.wrapping_add(1);
        self.warm_due = true;
        self.previews.forget_order();
        self.opened_touched = true;
        // A summary the worker is about to leave predates the import: the
        // fresh one asked for follows it.
        self.reload_home();
        self.library.refresh_home();
        // An open book's return to the library reloads the rest then.
        if self.reader.is_none() {
            self.apply_pending(cx);
            self.refresh(cx.theme);
        }
    }
    /// Home and the open list follow a finished or hidden flag.
    fn state_changed(&mut self, cx: &mut EventCx) {
        self.reload_home();
        self.library.refresh_home();
        self.apply_pending(cx);
        self.refresh(cx.theme);
    }
    /// Ids of the available books in `folder` and its subfolders.
    fn folder_book_ids(&self, folder: &std::path::Path) -> Vec<String> {
        self.index.books.iter().filter(|b| b.available && b.path.starts_with(folder)).map(|b| b.id.clone()).collect()
    }
    fn ask_mark_folder(&mut self, path: PathBuf, finished: bool, cx: &mut EventCx) {
        let ids = self.folder_book_ids(&path);
        self.ask_mark_books(collections::name(&path), ids, finished, true, cx);
    }
    /// Asks before marking `ids`, the books of the folder or group `name`
    /// (a folder's include its subfolders').
    pub(super) fn ask_mark_books(
        &mut self,
        name: String,
        ids: Vec<String>,
        finished: bool,
        folder: bool,
        cx: &mut EventCx,
    ) {
        let count = counted(ids.iter().filter(|id| self.is_finished(id) != finished).count(), "book");
        let place = if folder { format!("“{name}” and its subfolders") } else { format!("“{name}”") };
        let (title, message, action, icon) = if finished {
            (
                if folder { "Mark folder finished?" } else { "Mark all finished?" },
                format!("Mark {count} in {place} as finished? Reading positions are kept."),
                "Mark finished",
                Icon::Check,
            )
        } else {
            (
                if folder { "Mark folder unfinished?" } else { "Mark all unfinished?" },
                format!("Mark {count} in {place} as unfinished? They return to where you stopped reading."),
                "Mark unfinished",
                Icon::Close,
            )
        };
        self.overlay = Some(Overlay::Confirm(ConfirmDelete::with_action(
            cx.theme,
            self.screen,
            ConfirmRequest::Mark(name, ids, finished),
            title,
            message,
            action,
            icon,
        )));
    }
    fn mark_books(&mut self, name: &str, ids: &[String], finished: bool, cx: &mut EventCx) {
        // A folder's subfolders and a group's books aren't all shown: name
        // them from the index for the reading statistics.
        let indexed: HashMap<&str, &Book> = self.index.books.iter().map(|b| (b.id.as_str(), b)).collect();
        let title = |id: &str| self.book(id).or_else(|| indexed.get(id).copied()).map(crate::stats::Title::of);
        let (changed, error) = self.store.set_finished(ids, finished, &title);
        let count = changed.len();
        for (id, state) in changed {
            self.set_book_state(id, state);
        }
        if count > 0 {
            self.state_changed(cx);
        }
        let word = if finished { "finished" } else { "unfinished" };
        cx.toast(
            match error {
                None => format!("Marked {} in “{name}” {word}", counted(count, "book")),
                Some(e) => format!("Couldn't save book status: {e:#}. {} marked.", counted(count, "book")),
            },
            None,
        );
    }
    fn folder_protected(&self, path: &std::path::Path) -> bool {
        self.roots.iter().any(|r| r.starts_with(path))
    }
    /// A new folder must land inside a library folder, or no scan would ever
    /// show it. A folder that only contains a root lies outside every one.
    fn folder_creatable(&self, path: &std::path::Path) -> bool {
        self.roots.iter().any(|r| path.starts_with(r))
    }
    fn open_folder_menu(&mut self, path: PathBuf, anchor: Point, t: &Theme) {
        let ids = self.folder_book_ids(&path);
        let all_finished = !ids.is_empty() && ids.iter().all(|id| self.is_finished(id));
        let items = vec![
            (Some(Icon::Folder), "Open".into()),
            (Some(Icon::Info), "Details".into()),
            (Some(Icon::Search), "Search in this folder".into()),
            if all_finished {
                (Some(Icon::Close), "Mark all unfinished".into())
            } else {
                (Some(Icon::Check), "Mark all finished".into())
            },
            (Some(Icon::SquareCheck), "Select".into()),
            (Some(Icon::FolderInput), "Move".into()),
            (Some(Icon::FolderPlus), "New folder…".into()),
            (Some(Icon::Pencil), "Rename…".into()),
            (Some(Icon::Trash), "Delete…".into()),
        ];
        let area = Rect { y: self.screen.y + t.top_bar, h: self.screen.h - t.top_bar, ..self.screen };
        let mut menu = PopupMenu::open(items, anchor, area, t);
        let protected = self.folder_protected(&path);
        menu.set_enabled(3, !ids.is_empty());
        menu.set_enabled(4, !protected);
        menu.set_enabled(5, !protected);
        menu.set_enabled(6, self.folder_creatable(&path));
        menu.set_enabled(7, !protected);
        menu.set_enabled(8, !protected);
        self.overlay = Some(Overlay::Menu(Target::Folder(path), menu));
        self.grid.on_gesture(&Gesture::Cancel(anchor));
    }
    fn folder_details(&mut self, path: &std::path::Path, t: &Theme) {
        let count = self.collections.folders.get(path).map_or(0, |f| f.count);
        self.overlay = Some(Overlay::Details(Details::from_text(
            t,
            self.screen,
            "Folder details",
            format!(
                "{}\n\n{}, including subfolders\n\n{}",
                collections::name(path),
                counted(count, "book"),
                path.display()
            ),
        )));
    }
    fn start_name(&mut self, operation: NameOperation, t: &Theme) {
        self.overlay = Some(Overlay::Name(NameSheet::new(t, self.screen, operation)));
    }
    fn submit_name(&mut self, cx: &mut EventCx) {
        let Some(Overlay::Name(sheet)) = &self.overlay else { return };
        let operation = sheet.operation.clone();
        let name = sheet.field.value().to_owned();
        let result = match &operation {
            NameOperation::Create(parent) => {
                if !self.folder_creatable(parent) {
                    return;
                }
                files::create_folder(parent, &name)
            }
            NameOperation::Rename(path) => {
                if self.folder_protected(path) {
                    return;
                }
                files::rename_folder(path, &name)
            }
        };
        match result {
            // An unchanged name: nothing moved, so there is nothing to rescan.
            Ok(path) if matches!(&operation, NameOperation::Rename(from) if *from == path) => {
                self.overlay = None;
                cx.redraw();
            }
            Ok(path) => {
                let (changes, message) = match operation {
                    NameOperation::Create(_) => (self.library.add_empty_folder(path), "Folder created"),
                    NameOperation::Rename(from) => (self.library.move_paths(vec![(from, path)]), "Folder renamed"),
                };
                self.overlay = None;
                self.apply_changes(changes, cx);
                cx.toast(message, None);
            }
            Err(e) => {
                let Some(Overlay::Name(sheet)) = &mut self.overlay else { unreachable!() };
                sheet.error = format!("{e:#}");
                sheet.field.focused = true;
                sheet.keyboard.visible = true;
                cx.redraw();
            }
        }
    }
    /// Applies queued edits to this view. A Home delete before browsing leaves
    /// the index unloaded; `prepare_browsing` replays the edits when it loads.
    fn apply_changes(&mut self, changes: Vec<(u64, PathChange)>, cx: &mut EventCx) {
        self.warm_seq = self.warm_seq.wrapping_add(1);
        for (_, change) in &changes {
            change.apply_home(&mut self.home, &self.roots);
            if self.browsing_ready {
                change.apply(&mut self.index);
            }
            if let PathChange::Move(from, to) = change {
                self.navigation.move_path(from, to);
            }
        }
        self.changes.extend(changes);
        if self.browsing_ready {
            self.rebuild_collections();
            self.navigation.folder = self.collections.restore_for(self.navigation.folder.as_deref(), &self.roots);
            self.navigation.folder_pages.retain(|p, _| self.collections.folders.contains_key(p));
            self.restore_group();
            self.home.set_library_counts(self.collections.top_level_counts(&self.roots));
            if let Some(search) = &mut self.search {
                search.cache.sync(&self.index);
            }
        }
        let old_grid = self.grid.rect();
        self.refresh(cx.theme);
        self.save_navigation();
        if self.is_home() {
            cx.refresh(self.screen, RefreshMode::Clean);
        } else {
            self.refresh_grid(cx, old_grid);
        }
    }
    fn ask_delete_folder(&mut self, path: PathBuf, cx: &mut EventCx) {
        if self.folder_protected(&path) {
            return;
        }
        match files::count_contents(&path) {
            Ok(contents) => {
                let message = folder_delete_message(&collections::name(&path), &contents);
                self.overlay = Some(Overlay::Confirm(ConfirmDelete::new(
                    cx.theme,
                    self.screen,
                    ConfirmRequest::Item(Target::Folder(path)),
                    "Delete folder?",
                    message,
                )));
            }
            Err(e) => cx.toast(format!("{e:#}"), None),
        }
    }
    fn delete_target(&mut self, request: ConfirmRequest, cx: &mut EventCx) {
        let target = match request {
            ConfirmRequest::Item(target) => target,
            ConfirmRequest::Selection(targets) => {
                self.delete_selection(targets, cx);
                return;
            }
            ConfirmRequest::Mark(name, ids, finished) => {
                self.mark_books(&name, &ids, finished, cx);
                return;
            }
        };
        match target {
            Target::Book(id) => self.delete(&id, cx),
            Target::Group(..) => {}
            Target::Folder(path) => {
                if self.folder_protected(&path) {
                    return;
                }
                let deletion = files::delete_folder(&path, &self.index, &self.store);
                for (id, _) in &deletion.books {
                    self.remove_book_state(id);
                }
                match deletion.error {
                    None => {
                        let mut changes = self.library.remove_paths(vec![path.clone()]);
                        if let Some(parent) = path.parent().filter(|p| files::is_empty(p)) {
                            changes.extend(self.library.add_empty_folder(parent.to_owned()));
                        }
                        self.apply_changes(changes, cx);
                        cx.toast(format!("Deleted “{}”", collections::name(&path)), None);
                    }
                    Some(e) => {
                        // remove_dir_all can stop partway. Drop the books already
                        // gone now; the rescan settles subfolders and the rest.
                        let removed = deletion.books.len();
                        if removed > 0 {
                            let changes =
                                self.library.remove_paths(deletion.books.into_iter().map(|(_, p)| p).collect());
                            self.apply_changes(changes, cx);
                        }
                        self.library.rescan();
                        cx.toast(
                            match removed {
                                0 => format!("{e:#}"),
                                n => format!("{e:#}. {} removed before it stopped.", counted(n, "book")),
                            },
                            None,
                        );
                    }
                }
            }
        }
    }
    /// Reload status changes from Store without accepting older cached paths.
    /// A check finished, or Later or Skip was chosen: the notice and the
    /// dot follow, in their reserved places, once no finger or overlay is
    /// on Home (see `apply_pending`). Nothing else moves.
    fn apply_update_status(&mut self, cx: &mut EventCx) {
        if self.updates.revision() == self.update_revision {
            return;
        }
        let status = self.updates.status();
        self.update_revision = status.revision;
        let notice = status.notice().cloned();
        let dot = status.update().is_some();
        if notice != self.notice || dot != self.update_dot {
            self.notice = notice;
            self.update_dot = dot;
            cx.redraw();
        }
    }
    fn reload_home(&mut self) {
        // A summary the worker left (while another screen was on top, or
        // before a book opened) is in `home.json` already and may predate
        // writes since: it would replace what's read here. Keep its revision.
        if let Some((_, revision)) = self.library.take_home() {
            self.worker_home_revision = revision;
            self.prune_changes();
        }
        self.pending_home = self.store.home_summary().map(|mut summary| {
            if self.browsing_ready {
                summary.books.retain_mut(|e| {
                    if let Some(book) = self.index.books.iter().find(|b| b.id == e.book.id && b.available) {
                        e.book.path = book.path.clone();
                        true
                    } else {
                        false
                    }
                });
                summary.set_library_counts(self.collections.top_level_counts(&self.roots));
            }
            summary
        });
        // Browsing patched paths from the index, which has every edit. Before
        // browsing, the saved summary may predate a Home deletion: replay the
        // ones the worker's summaries don't have. A removal's count isn't
        // idempotent, so one the worker saved must not be replayed again.
        self.pending_home_revision =
            if self.browsing_ready { self.changes.last().map_or(0, |(r, _)| *r) } else { self.worker_home_revision };
    }
    fn prune_changes(&mut self) {
        let acknowledged = self.index_revision.min(self.worker_home_revision);
        self.changes.retain(|(r, _)| *r > acknowledged);
    }
    /// Deletes the book file and its reading state. The library worker drops it
    /// from the index and removes its cached cover; this view updates at once.
    fn delete(&mut self, id: &str, cx: &mut EventCx) {
        let Some(book) = self.book(id).cloned() else { return };
        let deletion = match files::delete_book(&book.id, &book.path, &self.store) {
            Ok(deletion) => deletion,
            Err(e) => {
                log::warn!("deleting {}: {e:#}", book.path.display());
                cx.toast(format!("Couldn't delete the book: {e:#}"), None);
                return;
            }
        };
        let changes = self.library.change_paths(deletion.changes);
        self.remove_book_state(&book.id);
        self.home.books.retain(|e| e.book.id != book.id);
        self.apply_changes(changes, cx);
        cx.toast(
            match deletion.sidecar_error {
                None => format!("Deleted “{}”", book.metadata.title),
                Some(_) => format!("Deleted “{}”, but couldn't remove its KOReader data", book.metadata.title),
            },
            None,
        );
    }
}
const HOME_RECENT_LABELS_MM: f32 = 8.0;
/// The no-books line above its buttons, which it is centred over.
const HOME_PROMPT_MM: f32 = 16.0;
const LIBRARY_BOOK_LABELS_MM: f32 = 8.0;
const LIBRARY_HEADER_TOP_MM: f32 = 2.2;
const LIBRARY_HEADER_H_MM: f32 = 11.0;
const LIBRARY_HEADER_GAP_MM: f32 = 2.9;

/// What Home says in place of books.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HomeMessage {
    /// No book known yet, and a scan is due or running.
    Finding,
    /// A finished scan found nothing.
    NoBooks,
    OpenLibrary,
}
impl HomeMessage {
    fn text(self) -> &'static str {
        match self {
            Self::Finding => "Finding your books…",
            Self::NoBooks => "No books yet. Verso reads EPUB and Markdown files.",
            Self::OpenLibrary => "Open a book from Library to start reading",
        }
    }
}

/// Grid dimensions for Library and Search: 4 × 3 on Paperwhite portrait,
/// 6 × 2 in landscape, and 3 × 3 on narrow 6" portrait screens (< 100 mm).
/// Larger screens (10.2" Scribe) get more columns of about the same cover
/// width and as many rows as fit at about the same cover height.
fn library_grid_dims(screen: Rect, t: &Theme) -> (usize, usize) {
    let landscape = screen.w > screen.h;
    let content_w = screen.w - 2 * t.margin;
    let (cols, min_rows) = if landscape {
        ((content_w / t.mm(22.0)).clamp(6, 8) as usize, 2)
    } else if screen.w < t.mm(100.0) {
        (3, 3)
    } else {
        ((content_w / t.mm(24.5)).clamp(4, 8) as usize, 3)
    };
    let (gap_x, gap_y) = library_grid_gaps(cols, t);
    let cell_w = (content_w - gap_x * (cols as i32 - 1)) / cols as i32;
    let cell_h = cell_w * 3 / 2 + t.mm(LIBRARY_BOOK_LABELS_MM) + gap_y;
    let top = t.top_bar + t.mm(LIBRARY_HEADER_TOP_MM) + t.mm(LIBRARY_HEADER_H_MM) + t.mm(LIBRARY_HEADER_GAP_MM);
    let grid_h = screen.h - top - t.margin + gap_y;
    let rows = ((grid_h + cell_h / 2) / cell_h.max(1)).max(min_rows) as usize;
    (cols, rows)
}

fn library_grid_gaps(cols: usize, t: &Theme) -> (i32, i32) {
    let gap_x = match cols {
        3 => t.mm(2.8),
        4 | 5 => t.mm(3.4),
        _ => t.mm(2.6),
    };
    (gap_x, t.mm(2.0))
}

fn continue_cover_rect(r: Rect) -> Rect {
    Rect::new(r.x, r.y, r.h * 2 / 3, r.h)
}

/// A finished book's title, a shade lighter than unread and in-progress ones.
const FINISHED_TITLE: u8 = 0x30;

/// A solid check circle in the bottom-right corner of a finished book's
/// cover, with a paper ring so it shows on dark covers.
fn draw_finished_badge(cx: &mut DrawCx, cover: Rect) {
    let t = cx.theme;
    let size = t.mm(4.0);
    let inset = t.mm(1.0);
    let badge = Rect::new(cover.right() - inset - size, cover.bottom() - inset - size, size, size);
    let r = size as f32 / 2.0;
    let (x, y) = (badge.x as f32 + r, badge.y as f32 + r);
    cx.canvas.fill_circle(x, y, r + (2 * t.border) as f32, PAPER);
    cx.canvas.fill_circle(x, y, r, INK_FILL);
    cx.icon(Icon::Check, badge, t.mm(2.4), PAPER);
}

/// A series number in a rounded ink label at the cover's top-right, clear
/// of the finished badge (bottom-right) and hidden during multi-select.
fn draw_number_badge(cx: &mut DrawCx, cover: Rect, number: &str) {
    let t = cx.theme;
    let style = t.caption.weight(Weight::SemiBold).gray(PAPER);
    let h = t.mm(4.0);
    let w = (cx.text.width(number, style).ceil() as i32 + t.mm(2.0)).max(h).min(cover.w - 2 * t.mm(1.0));
    let inset = t.mm(1.0);
    let badge = Rect::new(cover.right() - inset - w, cover.y + inset, w, h);
    let ring = 2 * t.border;
    let r = h as f32 / 2.0;
    cx.canvas.fill_rounded_rect(
        Rect::new(badge.x - ring, badge.y - ring, badge.w + 2 * ring, badge.h + 2 * ring),
        r + ring as f32,
        PAPER,
    );
    cx.canvas.fill_rounded_rect(badge, r, INK_FILL);
    cx.line(number, style, badge, HAlign::Center);
}

/// Crisp 2 px cover outline at 300 dpi (1 px at 167 dpi).
fn cover_outline(t: &Theme) -> i32 {
    t.mm(0.17).max(1)
}

/// Home's Recent books row and shelf fill each column flush with the margins
/// (2:3 cover with 1-line title + 1-line author below).
fn home_recent_cover_rect(grid: &Grid, cell: Rect, t: &Theme) -> Rect {
    let (w, h) = grid.base_cell_size();
    let cover_h = (h - t.mm(HOME_RECENT_LABELS_MM)).min(w * 3 / 2).max(1);
    let cover_w = (cover_h * 2 / 3).max(1);
    Rect::new(cell.x, cell.y, cover_w, cover_h)
}

/// Left-aligned 2:3 book cover in a Library or Search grid cell (`214 × 321`
/// on Paperwhite portrait 4 × 3), aligning with labels and folder front covers.
fn grid_cover_rect(grid: &Grid, cell: Rect, t: &Theme) -> Rect {
    let (w, h) = grid.base_cell_size();
    let cover_h = (h - t.mm(LIBRARY_BOOK_LABELS_MM)).min(w * 3 / 2).max(1);
    let cover_w = (cover_h * 2 / 3).max(1);
    Rect::new(cell.x, cell.y, cover_w, cover_h)
}

fn grid_folder_rect(grid: &Grid, cell: Rect, parent_line: bool, t: &Theme) -> Rect {
    let (w, h) = grid.base_cell_size();
    let labels = t.mm(if parent_line { 8.0 } else { 5.1 });
    Rect::new(cell.x, cell.y, w, (h - labels).min(w * 3 / 2).max(1))
}

/// Top-bar title style (`"Home"` / `"Search"`): Literata SemiBold, scaled on narrow panels.
fn top_title_style(t: &Theme, screen: Rect) -> TextStyle {
    if screen.w < t.mm(100.0) { t.title } else { TextStyle::new(t.pt(15.4), Weight::SemiBold, Family::Serif) }
}

/// Library / Subfolder header title style: Literata SemiBold (`56 px` at 300 dpi).
fn folder_title_style(t: &Theme, screen: Rect) -> TextStyle {
    if screen.w < t.mm(100.0) { t.title } else { TextStyle::new(t.pt(13.4), Weight::SemiBold, Family::Serif) }
}

/// The gap between Home's two bottom cards.
const HOME_CARD_GAP_MM: f32 = 3.0;
/// A bottom card narrower than this (a 6" Kindle upright) shows its short
/// title, a little smaller.
const HOME_CARD_NARROW_MM: f32 = 46.0;

/// Where a bottom card's icon and lines go, and its title's style.
struct HomeCard {
    icon: Rect,
    title: Rect,
    subtitle: Rect,
    title_style: TextStyle,
    narrow: bool,
}
impl HomeCard {
    fn at(t: &Theme, r: Rect) -> Self {
        let narrow = r.w < t.mm(HOME_CARD_NARROW_MM);
        let size = t.mm(5.2).min(r.h - t.mm(3.0));
        let icon = Rect::new(r.x + t.mm(2.8), r.y + (r.h - size) / 2, size, size);
        let text_x = icon.right() + t.mm(2.4);
        let text_w = (r.right() - t.mm(2.4) - text_x).max(0);
        let (title_h, gap, sub_h) = (t.mm(4.8), t.mm(0.45), t.mm(3.8));
        let y = r.y + (r.h - title_h - gap - sub_h) / 2;
        Self {
            icon,
            title: Rect::new(text_x, y, text_w, title_h),
            subtitle: Rect::new(text_x, y + title_h + gap, text_w, sub_h),
            title_style: TextStyle::new(t.pt(if narrow { 9.2 } else { 10.0 }), Weight::SemiBold, Family::Sans),
            narrow,
        }
    }
}

/// A card in Home's bottom row: icon, title and subtitle. No chevron, so two
/// fit side by side on a 6" Kindle: a narrow card shows the short title, and
/// a subtitle too long for the card gives way to `fallback`.
fn draw_home_card(
    cx: &mut DrawCx,
    r: Rect,
    icon: Icon,
    (title, short): (&str, &str),
    (subtitle, fallback): (&str, String),
    pressed: bool,
) {
    let t = cx.theme;
    let (fg, sub_fg) = if pressed {
        cx.canvas.fill_rounded_rect(r, t.radius, INK_FILL);
        cx.hint(r, RefreshMode::Fast);
        (PAPER, PAPER)
    } else {
        cx.canvas.stroke_rounded_rect(r, t.radius, t.border as f32, INK);
        (INK, INK2)
    };
    let card = HomeCard::at(t, r);
    cx.icon(icon, card.icon, card.icon.w, fg);
    cx.line(if card.narrow { short } else { title }, card.title_style.gray(fg), card.title, HAlign::Left);
    let fits = cx.text.width(subtitle, t.small) <= card.subtitle.w as f32;
    cx.line(if fits { subtitle } else { &fallback }, t.small.gray(sub_fg), card.subtitle, HAlign::Left);
}

/// The Reading stats card's subtitle as of `today`: today's time, else this
/// week's. A summary from an earlier day or week counts for nothing there.
fn stats_subtitle(summary: Option<&crate::stats::store::StatsSummary>, today: Option<crate::stats::Day>) -> String {
    use crate::screens::stats::short_duration;
    use crate::stats::Day;
    let Some(summary) = summary else { return "No reading yet".into() };
    let on = |date: &str, day: Option<Day>| day.is_some() && Day::parse(date) == day;
    if on(&summary.date, today) && summary.today_secs > 0 {
        format!("{} today", short_duration(summary.today_secs))
    } else if on(&summary.week_start, today.map(Day::monday)) && summary.week_secs > 0 {
        format!("{} this week", short_duration(summary.week_secs))
    } else {
        "None this week".into()
    }
}

/// Smart folder/book count omitting zero parts:
/// `"23 folders · 7 books"`, `"14 books"`, `"5 folders"`, or `"Empty"`.
fn smart_counts(folders: usize, books: usize) -> String {
    match (folders, books) {
        (0, 0) => "Empty".into(),
        (f, 0) => counted(f, "folder"),
        (0, b) => counted(b, "book"),
        (f, b) => format!("{} · {}", counted(f, "folder"), counted(b, "book")),
    }
}

/// One-line notice bar in Home's reserved spot (crash notice or update notice).
fn draw_notice_bar(cx: &mut DrawCx, message_text: &str, action: &str, r: Rect, pressed: bool) {
    let t = cx.theme;
    let (text, accent) = if pressed {
        cx.canvas.fill_rounded_rect(r, t.radius, INK_FILL);
        cx.hint(r, RefreshMode::Fast);
        (crate::ui::theme::PAPER, crate::ui::theme::PAPER)
    } else {
        cx.canvas.stroke_rounded_rect(r, t.radius, t.hairline as f32, LINE);
        cx.hint(r, RefreshMode::Ui);
        (INK2, INK)
    };
    let tight = r.w < t.mm(60.0);
    let inner = r.inset_xy(t.mm(if tight { 2.0 } else { 3.0 }), 0);
    let (msg_style, act_style) = if tight { (t.small, t.small.weight(Weight::SemiBold)) } else { (t.body, t.button) };
    let action_w = cx.text.width(action, act_style).ceil() as i32;
    let chevron = Rect::new(inner.right() - t.icon_small, inner.y, t.icon_small, inner.h);
    let label = Rect::new(chevron.x - t.mm(1.0) - action_w, inner.y, action_w + 1, inner.h);
    cx.line(action, act_style.gray(accent), label, HAlign::Left);
    cx.icon(Icon::ChevronRight, chevron, t.icon_small, accent);
    let gap = t.mm(if tight { 1.5 } else { 3.0 });
    let message = Rect { w: (label.x - gap - inner.x).max(0), ..inner };
    cx.line(message_text, msg_style.gray(text), message, HAlign::Left);
}

/// "Verso 0.3.0 is available · Update ›": one line in its reserved spot.
fn draw_notice(cx: &mut DrawCx, offer: &Offer, r: Rect, pressed: bool) {
    draw_notice_bar(cx, &format!("Verso {} is available", offer.version), "Update", r, pressed);
}

/// Explanation sheet shown when tapping Home's crash notice.
struct CrashSheet {
    sheet: Sheet,
    notice: crate::report::CrashNotice,
    body: Rect,
    ok: Button,
}

impl CrashSheet {
    fn new(t: &Theme, screen: Rect, notice: crate::report::CrashNotice) -> Self {
        let sheet = Sheet::open("Verso closed unexpectedly", t.mm(68.0).min(screen.h), screen, t);
        let c = sheet.content(t);
        let mut ok = Button::new("OK", ButtonKind::Primary);
        ok.place(Rect::new(c.x, c.bottom() - t.margin - t.button_h, c.w, t.button_h), t);
        let body = Rect { h: (ok.rect().y - c.y - t.mm(3.0)).max(0), ..c };
        Self { sheet, notice, body, ok }
    }

    fn message(&self) -> String {
        format!(
            "A crash report was saved to:\n{}\n\nCopy it with Wi-Fi transfer → Files → Reports (or over USB) and attach it to a bug report. For full device details, use Settings → Help → Create problem report.",
            self.notice.display_path(),
        )
    }

    fn draw(&self, cx: &mut DrawCx) {
        self.sheet.draw(cx);
        cx.paragraph(&self.message(), cx.theme.small.gray(INK2), self.body, HAlign::Left);
        self.ok.draw(cx);
    }

    fn on_gesture(&mut self, g: &Gesture) -> bool {
        self.sheet.on_gesture(g) || self.ok.on_gesture(g)
    }
}

/// The dot on the Settings icon while an update is available.
fn draw_dot(cx: &mut DrawCx, icon: Rect) {
    let t = cx.theme;
    let r = t.mm(0.9) as f32;
    let c = icon.center();
    let (x, y) = ((c.x + t.icon / 2) as f32 - r * 0.4, (c.y - t.icon / 2) as f32 + r * 0.4);
    // A paper ring keeps it apart from the gear's outline.
    cx.canvas.fill_circle(x, y, r + t.hairline as f32 * 2.0, crate::ui::theme::PAPER);
    cx.canvas.fill_circle(x, y, r, INK);
}

/// Caches the reading states of `books`. Returns the records read and whether
/// the state directory was listed. Once a listing succeeds (`states_loaded`),
/// only saved records stay in `states` and absent ids are known to be default.
fn load_states(
    store: &Store,
    states: &mut HashMap<String, BookState>,
    states_loaded: &mut bool,
    books: &[Book],
) -> (usize, bool) {
    if *states_loaded {
        return (0, false);
    }
    let mut missing: Vec<_> = books.iter().map(|b| b.id.as_str()).filter(|id| !states.contains_key(*id)).collect();
    missing.sort_unstable();
    missing.dedup();
    if missing.len() > LISTED_STATES
        && let Some(saved) = store.book_state_ids()
    {
        let mut reads = 0;
        for id in saved {
            states.entry(id).or_insert_with_key(|id| {
                reads += 1;
                store.book(id)
            });
        }
        *states_loaded = true;
        return (reads, true);
    }
    let mut reads = 0;
    for id in missing {
        reads += 1;
        states.insert(id.to_owned(), store.book(id));
    }
    (reads, false)
}
/// The status text for Details: `New`, `34%`, `Finished · 23 Nov 2026`,
/// `Finished · 23 Nov 2026 · re-reading 34%` (no date for books marked before
/// dates were kept).
fn status(state: &BookState) -> String {
    let percent = state.progress.min(10000) / 100;
    if !state.finished {
        return if state.position.0.is_empty() { "New".into() } else { format!("{percent}%") };
    }
    let mut text = String::from("Finished");
    if let Some(at) = crate::clock::LocalDateTime::at(state.status_at).filter(|_| state.status_at > 0) {
        text += &format!(" · {}", at.date());
    }
    if state.rereading {
        text += &format!(" · re-reading {percent}%");
    }
    text
}
/// The Reading stats block of Book details, from the totals cached in the
/// book's state; None until the book has recorded time or a pace. Pace
/// falls back to the time-left estimate's speed before any timed turn.
fn reading_stats(state: &BookState) -> Option<String> {
    let stats = state.stats.clone().unwrap_or_default();
    let pace = stats.totals().words_per_min().or_else(|| {
        let chars_per_sec = state.reading_speed.as_ref()?.value()?;
        Some((chars_per_sec * 12.0).round() as u32)
    });
    if stats.read_secs == 0 && pace.is_none() {
        return None;
    }
    let mut lines = vec!["Reading stats".to_owned()];
    if stats.read_secs > 0 {
        lines.push(format!("Time read: {}", crate::reader::speed::format_duration(stats.read_secs as f32)));
    }
    if let Some(pace) = pace {
        lines.push(format!("Reading pace: {pace} words/min"));
    }
    if stats.read_pages > 0 {
        lines.push(format!("Pages read: {}", stats.read_pages));
    }
    if stats.days_read > 0 {
        lines.push(format!("Days read: {}", stats.days_read));
    }
    // The day it was read on; files from before that was kept have only
    // the time, shown in the zone the Kindle is in now.
    let first = crate::stats::Day::parse(&stats.first_read_day).map(crate::screens::stats::long_date).or_else(|| {
        crate::clock::LocalDateTime::at(stats.first_read).filter(|_| stats.first_read > 0).map(|t| t.date())
    });
    if let Some(first) = first {
        lines.push(format!("First read: {first}"));
    }
    Some(lines.join("\n"))
}
/// A folder holding only empty folders is not itself "Empty".
fn folder_subtitle(folder: &collections::Folder) -> String {
    match (folder.count, folder.children.len()) {
        (0, 0) => "Empty".into(),
        (0, children) => counted(children, "folder"),
        (count, _) => counted(count, "book"),
    }
}
/// Names what a folder delete would lose: books with their progress, and other
/// files such as PDFs and Kindle books. An empty tree says so instead of "0 books".
fn folder_delete_message(name: &str, contents: &files::Contents) -> String {
    if contents.books == 0 && contents.other_files == 0 {
        return match contents.folders {
            0 => format!("The empty folder “{name}” will be removed from this device."),
            1 => format!("“{name}” and the empty folder in it will be removed from this device."),
            n => format!("“{name}” and the {n} empty folders in it will be removed from this device."),
        };
    }
    let mut parts = Vec::new();
    if contents.books > 0 {
        let progress = if contents.books == 1 { "its" } else { "their" };
        parts.push(format!("{} and {progress} reading progress", counted(contents.books, "book")));
    }
    if contents.other_files > 0 {
        parts.push(counted(contents.other_files, "other file"));
    }
    format!("“{name}” and everything in it will be removed from this device: {}.", parts.join(", "))
}
fn counted(count: usize, noun: &str) -> String {
    format!("{count} {noun}{}", if count == 1 { "" } else { "s" })
}
/// Keep the nearest parents visible; tapping a path shows its complete value.
fn path_tail(text: &mut crate::gfx::TextRenderer, path: &str, style: crate::gfx::TextStyle, width: i32) -> String {
    if text.width(path, style) <= width as f32 {
        return path.into();
    }
    let chars: Vec<_> = path.char_indices().map(|(i, _)| i).chain(std::iter::once(path.len())).collect();
    let mut low = 0;
    let mut high = chars.len() - 1;
    while low < high {
        let mid = (low + high) / 2;
        if text.width(&format!("…{}", &path[chars[mid]..]), style) <= width as f32 {
            high = mid;
        } else {
            low = mid + 1;
        }
    }
    format!("…{}", &path[chars[low]..])
}
/// The title style on a cover drawn without an image: 10 pt Literata, or
/// smaller on small covers (6" grids), so no word of the title breaks
/// mid-word. Never below 5.5 pt.
fn cover_title_style(text: &mut crate::gfx::TextRenderer, title: &str, width: i32, t: &Theme) -> TextStyle {
    let mut style = TextStyle { family: Family::Serif, ..t.heading };
    let longest = title.split_whitespace().map(|word| text.width(word, style)).fold(0.0, f32::max);
    // A little slack for hinting at the smaller size.
    let room = width as f32 * 0.97;
    if longest > room {
        style.size = (style.size * room / longest).floor().max(t.pt(5.5));
    }
    style
}

fn draw_cover(cx: &mut DrawCx, book: &Book, rect: Rect, store: &Store, cache: &mut Thumbnails) {
    if let Some(cover) = cache.load(store, book, rect.w, rect.h, Fit::Cover) {
        cover.blit(cx.canvas, rect);
        cx.canvas.stroke_rounded_rect(rect, 0.0, cover_outline(cx.theme) as f32, INK);
        return;
    }
    let t = cx.theme;
    cx.canvas.stroke_rounded_rect(rect, t.radius, t.border as f32, INK);
    let inset = t.mm(2.0).min(rect.w / 12);
    let title = Rect::new(rect.x + inset, rect.y + rect.h / 8, rect.w - 2 * inset, rect.h * 3 / 5);
    let style = cover_title_style(cx.text, &book.metadata.title, title.w, t);
    cx.paragraph(&book.metadata.title, style, title, HAlign::Center);
    cx.hline(rect.y + rect.h * 3 / 4, rect.x + rect.w * 2 / 5, rect.x + rect.w * 3 / 5, t.hairline, INK);
    cx.line(
        &book.metadata.authors,
        t.caption.gray(INK2),
        Rect::new(rect.x + inset, rect.bottom() - rect.h / 6, rect.w - 2 * inset, rect.h / 8),
        HAlign::Center,
    );
}
impl Books {
    /// Snapshot of visible state on Home/Library/Search that `normal_gesture`
    /// can change without calling `cx.refresh` or returning a stack action.
    #[allow(clippy::type_complexity)]
    fn normal_visual_state(
        &self,
    ) -> (
        [bool; 18],
        Option<(bool, usize, bool, bool, bool, bool, bool)>,
        Option<(bool, bool, bool, bool, bool)>,
        (usize, usize, bool, bool, bool),
        Option<usize>,
    ) {
        (
            [
                self.settings_action.is_pressed(),
                self.transfer_action.is_pressed(),
                self.search_action.is_pressed(),
                self.exit.is_pressed(),
                self.rescan_action.is_pressed(),
                self.home_action.is_pressed(),
                self.new_folder.is_pressed(),
                self.sort_button.is_pressed(),
                self.browse_press.is_down(),
                self.back.is_pressed(),
                self.notice_press.is_down(),
                self.library_card_press.is_down(),
                self.stats_card_press.is_down(),
                self.continue_press.is_down(),
                self.home_transfer.is_pressed(),
                self.home_folders.is_pressed(),
                self.scanning,
                self.overlay_open(),
            ],
            self.selection.as_ref().map(|s| {
                (
                    s.carrying,
                    s.items.len(),
                    s.cancel.is_pressed(),
                    s.paste.is_pressed(),
                    s.move_items.is_pressed(),
                    s.all.is_pressed(),
                    s.delete.is_pressed(),
                )
            }),
            self.search.as_ref().map(|s| {
                (
                    s.field.focused,
                    s.keyboard.visible,
                    s.all.is_pressed(),
                    s.current.is_pressed(),
                    matches!(s.scope, Scope::All),
                )
            }),
            self.pager.visual_state(),
            self.grid.pressed(),
        )
    }

    /// What the settings screens opened from here need.
    fn settings_env(&self) -> crate::screens::settings::Env {
        crate::screens::settings::Env {
            store: self.store.clone(),
            waker: self.worker.waker(),
            open_book: self.open_book_id().map(str::to_owned),
        }
    }

    fn normal_gesture(&mut self, g: &Gesture, cx: &mut EventCx) -> Action {
        if self.allows_top_drawer() && self.battery_press.on_gesture(g, self.battery_rect) == Some(PressEvent::Tap) {
            return Action::OpenTopDrawer;
        }
        if self.selection_controls(g, cx) {
            return Action::None;
        }
        if self.selection.is_none() && self.settings_action.on_gesture(g) {
            self.flush_navigation();
            return Action::Push(crate::screens::settings::open_list(cx.theme, self.screen, &self.settings_env()));
        }
        if self.selection.is_none() && self.transfer_action.on_gesture(g) {
            self.flush_navigation();
            return Action::Push(Box::new(crate::screens::transfer::TransferScreen::new(
                cx.theme,
                self.screen,
                self.store.clone(),
                self.worker.waker(),
            )));
        }
        if self.selection.is_none() && self.search_action.on_gesture(g) {
            self.toggle_search(cx);
            self.apply_pending(cx);
            return Action::None;
        }
        if self.is_home()
            && self.selection.is_none()
            && (self.crash_notice.is_some() || self.notice.is_some())
            && let Some(PressEvent::Tap) = self.notice_press.on_gesture(g, self.notice_rect)
        {
            if let Some(crash) = self.crash_notice.clone() {
                self.overlay = Some(Overlay::Crash(CrashSheet::new(cx.theme, self.screen, crash)));
            } else if let Some(offer) = &self.notice {
                self.overlay = Some(Overlay::Offer(OfferSheet::new(cx.theme, self.screen, offer.clone())));
            }
            return Action::None;
        }
        if let Some(search) = &mut self.search {
            if search.field.on_gesture(g) {
                search.keyboard.visible = true;
                search.field.focused = true;
                self.apply_pending(cx);
                return Action::None;
            }
            let scope = if search.all.on_gesture(g) {
                Some(Scope::All)
            } else if search.current.on_gesture(g) {
                search.here.clone()
            } else {
                None
            };
            if let Some(scope) = scope {
                self.selection = None;
                search.scope = scope;
                search.debounce_at = None;
                search.folded = search::fold(search.field.value().trim());
                self.pager.page = 0;
                self.refresh(cx.theme);
                self.apply_pending(cx);
                return Action::None;
            }
        }
        if self.selection.is_none() && self.exit.on_gesture(g) {
            return Action::Pop;
        }
        if self.selection.is_none() && self.rescan_action.on_gesture(g) {
            // The completion toast waits for this rescan's pass, not one
            // that ends meanwhile.
            self.errors.clear();
            self.manual_rescan = Some(self.library.rescan());
            self.scanning = true;
            self.working = true;
            return Action::None;
        }
        if !self.is_home() && self.search.is_none() && self.selection.is_none() && self.home_action.on_gesture(g) {
            self.open_home(cx);
            self.apply_pending(cx);
            return Action::None;
        }
        if self.is_home()
            && self.selection.is_none()
            && let Some(PressEvent::Tap) = self.library_card_press.on_gesture(g, self.library_card)
        {
            self.open_library(cx);
            self.apply_pending(cx);
            return Action::None;
        }
        if self.is_home()
            && self.selection.is_none()
            && let Some(PressEvent::Tap) = self.stats_card_press.on_gesture(g, self.stats_card)
        {
            self.flush_navigation();
            let stats = crate::screens::stats::StatsScreen::new(cx.theme, self.screen, self.store.clone());
            return Action::Push(Box::new(stats));
        }
        let no_books = self.is_home() && self.selection.is_none() && self.home_message() == Some(HomeMessage::NoBooks);
        self.home_transfer.enabled = no_books;
        self.home_folders.enabled = no_books && !Store::library_folders_overridden();
        if self.home_transfer.on_gesture(g) {
            self.flush_navigation();
            return Action::Push(Box::new(crate::screens::transfer::TransferScreen::new(
                cx.theme,
                self.screen,
                self.store.clone(),
                self.worker.waker(),
            )));
        }
        if self.home_folders.on_gesture(g) {
            self.flush_navigation();
            let library = crate::screens::settings::PageId::Library;
            return Action::Push(library.open(cx.theme, self.screen, &self.settings_env()));
        }
        if self.show_browse() && self.browse_press.on_gesture(g, self.browse_rect) == Some(PressEvent::Tap) {
            self.open_browse_menu(cx.theme);
            return Action::None;
        }
        if self.show_sort() && self.sort_button.on_gesture(g) {
            self.open_sort_menu(cx.theme);
            return Action::None;
        }
        if !self.is_home() && self.search.is_none() {
            if self.show_new_folder()
                && let Some(path) = self.navigation.folder.clone()
                && self.new_folder.on_gesture(g)
            {
                self.start_name(NameOperation::Create(path), cx.theme);
                return Action::None;
            }
            if !self.is_top_level() && self.back.on_gesture(g) {
                if self.selection.is_some() && !self.carrying() {
                    self.end_selection(cx);
                    return Action::None;
                }
                if self.in_groups() {
                    self.group_back(cx);
                    self.apply_pending(cx);
                    return Action::None;
                }
                let parent = self
                    .navigation
                    .folder
                    .as_ref()
                    .and_then(|p| self.collections.folders.get(p))
                    .and_then(|f| f.parent.clone());
                self.navigate(parent, cx);
                self.apply_pending(cx);
                return Action::None;
            }
            if matches!(self.path_press.on_gesture(g, self.path_rect), Some(PressEvent::Tap | PressEvent::LongPress))
                && !self.in_groups()
                && let Some(path) = &self.navigation.folder
            {
                self.overlay = Some(Overlay::Details(Details::from_text(
                    cx.theme,
                    self.screen,
                    "Folder path",
                    path.display().to_string(),
                )));
                return Action::None;
            }
        }
        if !self.is_home() {
            let old_page = self.pager.page;
            if self.pager.on_gesture(g) == Some(PagerEvent::Jump) {
                self.overlay =
                    Some(Overlay::Jump(PageJump::new(cx.theme, self.screen, self.pager.page, self.pager.pages)));
                return Action::None;
            }
            if let Gesture::Swipe { dir, .. } = *g {
                self.pager.on_swipe(dir);
            }
            if old_page != self.pager.page {
                self.go_to_page(self.pager.page, cx);
            }
        }
        let mut selected = None;
        if let Some(event) = self.grid.on_gesture(g) {
            let (i, long) = match event {
                GridEvent::Tapped(i) => (i, false),
                GridEvent::LongPressed(i) => (i, true),
            };
            if self.carrying() {
                if !long {
                    if let Some(path) = self.folders.get(i).cloned() {
                        self.navigate(Some(path), cx);
                    } else {
                        cx.toast("Paste or cancel first", None);
                    }
                }
                self.apply_pending(cx);
                return Action::None;
            }
            if self.selection.is_some() {
                if !long {
                    self.toggle_selection(i);
                }
                self.apply_pending(cx);
                return Action::None;
            }
            if let Some(path) = self.folders.get(i).cloned() {
                if long {
                    self.open_folder_menu(path, g.pos(), cx.theme);
                } else {
                    self.navigate(Some(path), cx);
                }
                self.apply_pending(cx);
                return Action::None;
            }
            if let Some(tile) = self.tile(i) {
                if long {
                    self.open_group_menu(i, g.pos(), cx.theme);
                } else {
                    let (group, series) = (tile.group.clone(), tile.series.clone());
                    self.open_group(Some(group), series, cx);
                }
                self.apply_pending(cx);
                return Action::None;
            }
            selected = self.grid_book(i).map(|b| (b.id.clone(), long));
        }
        if let Some(event) = self.continue_press.on_gesture(g, self.continue_rect)
            && let Some(id) = &self.continue_id
        {
            match event {
                PressEvent::Tap => selected = Some((id.clone(), false)),
                PressEvent::LongPress => selected = Some((id.clone(), true)),
                _ => {}
            }
        }
        if let Some((id, long)) = selected {
            if long {
                self.open_menu(id, g.pos(), cx.theme);
            } else {
                self.open(id, cx);
            }
        }
        Action::None
    }
    /// The next sleep picture, or none (no ready pictures, or the one chosen
    /// doesn't load). In order, its name is saved once it's on the panel,
    /// also when it doesn't load, so the next sleep moves past it.
    fn sleep_picture(&mut self, width: u32, height: u32, settings: &crate::store::Settings) -> Option<SleepArt> {
        let order = settings.sleep_order;
        let pictures = self.library.sleep_pictures();
        let last = match order {
            SleepOrder::InOrder => std::fs::read_to_string(self.store.sleep_cache_dir().join(sleep::LAST)).ok(),
            SleepOrder::Shuffle => None,
        };
        let ready = self.sleep_chooser.next(&pictures.ready, order, last.as_deref().map(str::trim))?;
        if order == SleepOrder::InOrder {
            self.sleep_shown = Some(ready.name.clone());
        }
        match sleep::load(&ready.path, width, height, self.store.color_mode()) {
            Ok(picture) => Some(SleepArt::Picture(picture, settings.sleep_background)),
            Err(e) => {
                log::warn!("sleep picture unavailable: {e:#}");
                None
            }
        }
    }
    /// The open book's cover, or the last-read one, or its title.
    fn sleep_cover(&self, width: u32, height: u32) -> Option<SleepArt> {
        let book = if let Some(reader) = &self.reader {
            if self.browsing_ready {
                self.index.books.iter().find(|b| b.id == reader.book_id() && b.available)?
            } else {
                self.book(reader.book_id())?
            }
        } else if self.is_home() {
            &self
                .home
                .books
                .iter()
                .filter(|e| e.book.available && e.status.last_opened > 0)
                .max_by_key(|e| e.status.last_opened)?
                .book
        } else {
            // Only shown books have cached states. The Home summary holds the
            // most recently opened books, so together they find the newest.
            let summary: HashMap<_, _> =
                self.home.books.iter().map(|e| (e.book.id.as_str(), e.status.last_opened)).collect();
            let opened = |b: &Book| {
                let cached = self.states.get(&b.id).map_or(0, |s| s.last_opened);
                cached.max(summary.get(b.id.as_str()).copied().unwrap_or(0))
            };
            self.index.books.iter().filter(|b| b.available && opened(b) > 0).max_by_key(|b| opened(b))?
        };
        let mut book = book.clone();
        if book.metadata.cover.is_none()
            && let Ok(metadata) = library::read_metadata(&book.path)
        {
            book.metadata = metadata;
        }
        match covers::sleep_cover(&book, width, height, 0, self.store.color_mode()) {
            Ok(image) => Some(SleepArt::Cover(image)),
            Err(e) => {
                log::debug!("sleep cover unavailable: {e:#}");
                let title = crate::screens::reader::book_title(&book);
                Some(SleepArt::Title { title, authors: book.metadata.authors })
            }
        }
    }
}

impl Screen for Books {
    fn name(&self) -> &'static str {
        match &self.reader {
            Some(reader) => reader.name(),
            None if self.search.is_some() => "Search",
            None if self.is_home() => "Home",
            None => "Library",
        }
    }
    fn fills_canvas(&self) -> bool {
        self.reader.as_ref().is_some_and(Screen::fills_canvas)
    }
    fn keeps_canvas(&self) -> bool {
        self.reader.as_ref().is_some_and(Screen::keeps_canvas)
    }
    fn relayout_state(&self, state: &mut RelayoutState) {
        state.open_book = self.open_book_id().map(str::to_owned);
        state.library_open = self.is_in_library();
        state.book_generation = self.reader.as_ref().map_or(self.generation, Reader::generation);
    }
    /// Home and Library in their normal states: no book, sheet, menu,
    /// search, multi-select or Cut-and-paste.
    fn allows_top_drawer(&self) -> bool {
        if let Some(reader) = &self.reader {
            return reader.allows_top_drawer();
        }
        !self.overlay_open() && self.search.is_none() && self.selection.is_none() && self.carry.is_none()
    }
    fn draw(&mut self, cx: &mut DrawCx) {
        if let Some(reader) = &mut self.reader {
            reader.draw(cx);
            return;
        }
        let t = cx.theme;
        self.thumbnails.home = self.is_home();
        let paste_enabled = self.paste_reason().is_none();
        if let Some(selection) = &mut self.selection {
            selection.paste.enabled = paste_enabled;
            selection.draw(cx);
        } else {
            if self.is_home() {
                cx.line("Home", top_title_style(t, self.screen), self.title_rect, HAlign::Left);
            } else if self.search.is_some() {
                cx.line("Search", top_title_style(t, self.screen), self.title_rect, HAlign::Left);
            } else {
                self.home_action.draw(cx);
            }
            cx.battery_indicator(self.battery_rect);
            self.search_action.draw(cx);
            self.rescan_action.draw(cx);
            self.transfer_action.draw(cx);
            self.settings_action.draw(cx);
            if self.update_dot {
                draw_dot(cx, self.settings_action.rect());
            }
            self.exit.draw(cx);
        }
        if let Some(search) = &mut self.search {
            search.field.draw(cx);
            search.all.draw(cx);
            search.current.draw(cx);
            let label = match &search.scope {
                Scope::All => counted(self.books.len(), "result"),
                Scope::Collection(folder) => {
                    format!("{} · {}", counted(self.books.len(), "result"), collections::name(folder))
                }
                Scope::Group(name, _) => format!("{} · {name}", counted(self.books.len(), "result")),
            };
            cx.line(&label, t.heading, self.header, HAlign::Left);
            if self.show_sort() {
                self.sort_button.draw(cx);
            }
            self.pager.draw(cx);
        }
        if !self.is_home() && self.search.is_none() {
            if !self.is_top_level() {
                self.back.draw(cx);
            }
            let title = if self.in_groups() {
                browse::fit_breadcrumb(
                    cx.text,
                    &self.breadcrumb(),
                    folder_title_style(t, self.screen),
                    self.path_rect.w,
                )
            } else {
                self.navigation.folder.as_deref().map(collections::name).unwrap_or_else(|| "Library".into())
            };
            cx.line(
                &title,
                folder_title_style(t, self.screen),
                Rect::new(self.path_rect.x, self.path_rect.y, self.path_rect.w, t.mm(6.4)),
                HAlign::Left,
            );
            let subtitle = self.library_subtitle();
            let sub_style =
                if self.paste_reason().is_some() && cx.text.width(&subtitle, t.small) > self.path_rect.w as f32 {
                    t.caption.gray(INK2)
                } else {
                    t.small.gray(INK2)
                };
            cx.line(
                &subtitle,
                sub_style,
                Rect::new(self.path_rect.x, self.path_rect.y + t.mm(7.1), self.path_rect.w, t.mm(3.8)),
                HAlign::Left,
            );
            if self.show_new_folder() {
                self.new_folder.draw(cx);
            }
            if self.show_sort() {
                self.sort_button.draw(cx);
            }
            self.draw_browse(cx);
            self.pager.draw(cx);
        }
        if let Some(book) = self.continue_id.as_ref().filter(|_| self.is_home()).and_then(|id| self.book(id)).cloned() {
            let r = self.continue_rect;
            let cover = continue_cover_rect(r);
            draw_cover(cx, &book, cover, &self.store, &mut self.thumbnails);
            cx.hint(cover, RefreshMode::Ui);
            if self.continue_press.is_down() {
                cx.canvas.stroke_rounded_rect(r, t.radius, t.border as f32, INK);
                cx.hint(r, RefreshMode::Fast);
            }
            let landscape = self.screen.w > self.screen.h;
            let narrow = self.screen.w < t.mm(100.0);
            let text_gap = t.mm(if narrow || landscape { 3.2 } else { 3.7 });
            let x = cover.right() + text_gap;
            let w = (r.right() - x).max(1);
            let bar_h = t.mm(0.5).max(2);
            let pct_style = t.small.gray(INK2);
            let progress = self.home.resume().map_or(0, |e| e.status.progress).min(10000);
            let pct_text = format!("{}%", progress / 100);
            let pct_w = cx.text.width(&pct_text, pct_style).ceil() as i32 + 2;
            let pct_gap = t.mm(2.0);
            let bar_cy = r.bottom() - t.mm(2.4);
            let bar = Rect::new(x, bar_cy - bar_h / 2, (w - pct_w - pct_gap).max(1), bar_h);
            cx.fill(bar, LINE);
            cx.fill(Rect { w: (bar.w as i64 * progress as i64 / 10000) as i32, ..bar }, INK);
            let pct_h = t.mm(3.6);
            let progress_top = bar_cy - pct_h / 2;
            cx.line(&pct_text, pct_style, Rect::new(r.right() - pct_w, progress_top, pct_w, pct_h), HAlign::Right);

            let section_y = r.y + t.mm(0.9);
            let section_h = t.mm(2.8);
            cx.section_label("Continue reading", Rect::new(x, section_y, w, section_h));
            let title_style =
                if narrow || landscape { t.title } else { TextStyle::new(t.pt(14.4), Weight::SemiBold, Family::Serif) };
            let title_y = section_y + section_h + t.mm(1.0);
            let lh = title_style.line_height().round() as i32;
            let author_style = if narrow || landscape { t.small.gray(INK2) } else { t.body.gray(INK2) };
            let author_gap = t.mm(1.2);
            let author_h = t.mm(3.8);
            let (_, measured_h) = cx.text.measure(&book.metadata.title, title_style, Some(w as f32));
            let needed_lines = ((measured_h / title_style.line_height()).round() as i32).clamp(1, 2);
            let max_lines =
                if title_y + 2 * lh + author_gap + author_h <= progress_top - t.mm(1.0) { needed_lines } else { 1 };
            let title_rect = Rect::new(x, title_y, w, max_lines * lh);
            cx.text.draw_lines(
                cx.canvas,
                &book.metadata.title,
                title_style,
                title_rect,
                HAlign::Left,
                max_lines as usize,
            );
            let author_y = title_rect.bottom() + author_gap;
            cx.line(&book.metadata.authors, author_style, Rect::new(x, author_y, w, author_h), HAlign::Left);
            if let Some(div_y) = self.home_divider_y {
                cx.hline(div_y, r.x, r.right(), t.hairline, INK);
            }
        }
        if self.is_home() && !self.books.is_empty() {
            let heading = if self.home.recents(1).is_empty() { "Start reading" } else { "Recent books" };
            cx.line(heading, t.heading, self.header, HAlign::Left);
        }
        let shared_names = self.shared_names();
        for (i, cell) in self.grid.cells() {
            if self.list() {
                self.draw_row(cx, i, cell, &shared_names);
                continue;
            }
            if let Some(path) = self.folders.get(i) {
                let folder = &self.collections.folders[path];
                let name = collections::name(path);
                let parent_line = shared_names.contains(&name);
                let r = self.folder_rect(cell, parent_line, t);
                // Fields, not preview_books, so the cache can be borrowed too.
                let picks: Vec<&Book> = self
                    .previews
                    .get(path)
                    .unwrap_or_default()
                    .iter()
                    .take(self.folder_preview.slots())
                    .filter_map(|&i| self.index.books.get(i))
                    .collect();
                let preview = folder_tile::draw(
                    cx,
                    self.folder_preview,
                    &picks,
                    folder.count,
                    r,
                    &self.store,
                    &mut self.thumbnails,
                );
                let front = match preview {
                    // Like book covers: no Ui hint while selecting, so the
                    // fast circular badge keeps its own mode.
                    Some(drawn) => {
                        if self.grid.pressed() != Some(i) && self.selection.is_none() {
                            cx.hint(drawn.bounds, RefreshMode::Ui);
                        }
                        drawn.front
                    }
                    None => {
                        let outline = Rect::new(r.x + t.mm(1.0), r.y + r.h / 5, r.w - t.mm(2.0), r.h / 2);
                        cx.icons.draw(cx.canvas, Icon::Folder, outline, INK);
                        let sub_y = outline.bottom() + t.mm(1.0);
                        let sub_h = (r.bottom() - sub_y).min(t.mm(4.5)).max(0);
                        cx.line(
                            &folder_subtitle(folder),
                            t.small.gray(INK2),
                            Rect::new(r.x, sub_y, r.w, sub_h),
                            HAlign::Center,
                        );
                        r
                    }
                };
                let name_y = r.bottom() + t.mm(1.1);
                let name_h = t.mm(3.5);
                cx.line(
                    &name,
                    t.small.weight(Weight::SemiBold),
                    Rect::new(cell.x, name_y, cell.w, name_h),
                    HAlign::Left,
                );
                if parent_line {
                    let context = path.parent().map(|p| p.display().to_string()).unwrap_or_default();
                    let context = path_tail(cx.text, &context, t.caption, cell.w);
                    cx.line(
                        &context,
                        t.caption.gray(INK2),
                        Rect::new(cell.x, name_y + name_h, cell.w, t.mm(3.2)),
                        HAlign::Left,
                    );
                }
                if self.grid.pressed() == Some(i) {
                    cx.canvas.stroke_rounded_rect(r, t.radius, (2 * t.border) as f32, INK);
                    cx.hint(r, RefreshMode::Fast);
                }
                self.draw_tick(cx, Target::Folder(path.clone()), cell, front);
                continue;
            }
            if self.tile(i).is_some() {
                self.draw_group_tile(cx, i, cell);
                continue;
            }
            let book = &self.books[i - self.lead()];
            let cover = self.cover_rect(cell, t);
            draw_cover(cx, book, cover, &self.store, &mut self.thumbnails);
            if self.grid.pressed() == Some(i) {
                cx.canvas.stroke_rounded_rect(cover, 0.0, (2 * t.border) as f32, INK);
                cx.hint(cover, RefreshMode::Fast);
            } else if self.selection.is_none() {
                cx.hint(cover, RefreshMode::Ui);
            }
            // While selecting, the cover takes the default grayscale mode; a
            // Ui hint would override the fast tick box drawn over its corner.
            let finished = self.states.get(&book.id).is_some_and(|s| s.finished);
            if finished {
                draw_finished_badge(cx, cover);
            }
            let badge = self.series_badges && !self.is_home() && (self.selection.is_none() || self.carrying());
            if let Some(number) = library::series_badge(book).filter(|_| badge) {
                draw_number_badge(cx, cover, &number);
            }
            let title_style = if finished {
                t.small.weight(Weight::SemiBold).gray(FINISHED_TITLE)
            } else {
                t.small.weight(Weight::SemiBold)
            };
            if self.is_home() {
                let y = cover.bottom() + t.mm(1.4);
                let title_h = t.mm(3.4);
                let author_h = t.mm(3.2);
                cx.line(&book.metadata.title, title_style, Rect::new(cell.x, y, cell.w, title_h), HAlign::Left);
                cx.line(
                    &book.metadata.authors,
                    t.caption.gray(INK2),
                    Rect::new(cell.x, y + title_h, cell.w, author_h),
                    HAlign::Left,
                );
            } else {
                if let Some(fill) = progress::Fill::of(self.states.get(&book.id), self.progress) {
                    // A solid bar being read sits flush under the cover; a
                    // finished one, and dots always, leave a paper gap the
                    // outline's width so they stay apart from dark covers.
                    let flush = self.progress.style == ProgressStyle::Solid && fill != progress::Fill::Done;
                    let y = cover.bottom() + if flush { 0 } else { cover_outline(t) };
                    let bar = Rect::new(cover.x, y, cover.w, progress::height(t));
                    progress::draw(cx, bar, book.metadata.length, fill, self.progress, false);
                }
                let y = cover.bottom() + t.mm(1.4);
                let title_h = t.mm(3.4);
                let author_h = t.mm(3.2);
                cx.line(&book.metadata.title, title_style, Rect::new(cell.x, y, cell.w, title_h), HAlign::Left);
                cx.line(
                    &book.metadata.authors,
                    t.caption.gray(INK2),
                    Rect::new(cell.x, y + title_h, cell.w, author_h),
                    HAlign::Left,
                );
                self.draw_tick(cx, Target::Book(book.id.clone()), cell, cover);
            }
        }
        if !self.is_home() && self.books.is_empty() && self.folders.is_empty() && self.tiles.is_empty() {
            let message = if let Some(search) = &self.search {
                if search.folded.is_empty() {
                    "No books in this scope.".into()
                } else {
                    "No matching books. Try another title, author or filename.".into()
                }
            } else if self.in_groups() {
                self.groups_empty_message()
            } else if !self.is_top_level() {
                "This folder is empty".into()
            } else if self.scanning {
                format!(
                    "Finding books in {}…",
                    self.roots.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(" • ")
                )
            } else {
                format!(
                    "No books found in {}.\nAdd books, then tap Refresh.",
                    self.roots.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(" • ")
                )
            };
            cx.paragraph(
                &message,
                t.body.gray(INK2),
                Rect::new(t.margin, self.grid.rect().y + t.mm(4.0), self.screen.w - 2 * t.margin, t.mm(24.0)),
                HAlign::Left,
            );
        }
        if self.is_home() {
            let status = self.home_status();
            if let Some(message) = status.0 {
                let area = if message == HomeMessage::NoBooks {
                    self.home_transfer.enabled = true;
                    self.home_folders.enabled = !Store::library_folders_overridden();
                    self.home_transfer.draw(cx);
                    self.home_folders.draw(cx);
                    let h = t.mm(HOME_PROMPT_MM);
                    Rect { y: self.home_transfer.rect().y - h, h, ..self.home_prompt }
                } else {
                    self.home_prompt
                };
                cx.paragraph(message.text(), t.body.gray(INK2), area, HAlign::Center);
            }
            if self.selection.is_none() {
                if self.crash_notice.is_some() {
                    draw_notice_bar(
                        cx,
                        "Verso closed unexpectedly. A report was saved.",
                        "Details",
                        self.notice_rect,
                        self.notice_press.is_down(),
                    );
                } else if let Some(offer) = &self.notice {
                    draw_notice(cx, offer, self.notice_rect, self.notice_press.is_down());
                }
            }
            let library = (status.1.as_str(), self.library_card_fallback());
            let pressed = self.library_card_press.is_down();
            draw_home_card(cx, self.library_card, Icon::Folder, ("Library", "Library"), library, pressed);
            let stats = (self.stats_subtitle.as_str(), self.stats_subtitle.clone());
            let pressed = self.stats_card_press.is_down();
            draw_home_card(cx, self.stats_card, Icon::BarChart, ("Reading stats", "Stats"), stats, pressed);
            self.drawn_home = Some(status);
        }
        if let Some(search) = &self.search {
            search.keyboard.draw(cx);
        }
        if let Some(Overlay::Jump(jump)) = &self.overlay {
            let start = self.page_start(jump.page());
            jump.draw(cx, self.pager.pages, &start);
        }
        match &mut self.overlay {
            Some(Overlay::Menu(_, menu) | Overlay::Sort(menu) | Overlay::Browse(menu)) => menu.draw(cx),
            Some(Overlay::Details(details)) => details.draw(cx),
            Some(Overlay::Synopsis(synopsis)) => synopsis.draw(cx),
            Some(Overlay::Confirm(confirm)) => confirm.draw(cx),
            Some(Overlay::Clash(clash)) => clash.draw(cx),
            Some(Overlay::Name(sheet)) => sheet.draw(cx),
            Some(Overlay::Offer(offer)) => offer.draw(cx),
            Some(Overlay::Crash(sheet)) => sheet.draw(cx),
            Some(Overlay::Jump(_)) | None => {}
        }
        if !self.thumbnails.requests.is_empty() {
            self.library.repair(std::mem::take(&mut self.thumbnails.requests));
        }
        let sizes = self.thumbnails.take_new_sizes();
        if !sizes.is_empty() {
            self.library.drew_cover_sizes(sizes);
        }
        // Home's own covers and the warm-up's own the prefetcher there.
        if !self.is_home() {
            let neighbours = self.neighbour_covers(t);
            self.thumbnails.prefetch(neighbours);
        }
    }
    fn on_gesture(&mut self, g: Gesture, cx: &mut EventCx) -> Action {
        self.last_input = cx.now;
        if matches!(g, Gesture::Down(_)) {
            self.touching = true;
        }
        if g.ends_touch() {
            self.touching = false;
        }
        if let Some(reader) = &mut self.reader {
            match reader.on_gesture(g, cx) {
                Action::Pop => self.returned(cx),
                action => return action,
            }
            return Action::None;
        }
        if let Some(Overlay::Crash(sheet)) = &mut self.overlay {
            let before = (sheet.sheet.is_pressed(), sheet.ok.is_pressed());
            let closed = sheet.on_gesture(&g);
            if closed {
                if let Some(Overlay::Crash(done)) = self.overlay.take()
                    && let Err(e) = crate::report::dismiss_crash(&self.store.root(), &done.notice.filename)
                {
                    log::warn!("dismissing crash notice: {e:#}");
                }
                self.crash_notice = None;
                cx.redraw();
            } else if (sheet.sheet.is_pressed(), sheet.ok.is_pressed()) != before {
                cx.redraw();
            }
        } else if let Some(Overlay::Offer(offer)) = &mut self.overlay {
            let before = offer.visual_state();
            if let Some(event) = offer.on_gesture(&g) {
                let Some(Overlay::Offer(offer)) = self.overlay.take() else { unreachable!() };
                offer.apply(&event, &self.updates);
                cx.redraw();
                if event == OfferEvent::Update {
                    let (updates, waker) = (self.updates.clone(), self.worker.waker());
                    let job = Job::Update(offer.offer.version.clone());
                    return Action::Push(Box::new(UpdateScreen::new(cx.theme, self.screen, updates, waker, job, cx)));
                }
            } else if offer.visual_state() != before {
                cx.redraw();
            }
        } else if let Some(Overlay::Name(sheet)) = &mut self.overlay {
            let before = (
                sheet.keyboard.visual_state(),
                sheet.sheet.is_pressed(),
                sheet.cancel.is_pressed(),
                sheet.submit.is_pressed(),
                sheet.field.focused,
                sheet.field.value().to_owned(),
                sheet.error.clone(),
            );
            let event = sheet.on_gesture(&g, cx.theme);
            let changed = event.is_some()
                || (
                    sheet.keyboard.visual_state(),
                    sheet.sheet.is_pressed(),
                    sheet.cancel.is_pressed(),
                    sheet.submit.is_pressed(),
                    sheet.field.focused,
                    sheet.field.value().to_owned(),
                    sheet.error.clone(),
                ) != before;
            match event {
                Some(NameEvent::Cancel) => self.overlay = None,
                Some(NameEvent::Submit) => self.submit_name(cx),
                None => {}
            }
            if changed {
                cx.redraw();
            }
        } else if let Some(Overlay::Clash(clash)) = &mut self.overlay {
            let before = clash.visual_state();
            if let Some(answer) = clash.on_gesture(&g) {
                self.overlay = None;
                cx.redraw();
                match answer {
                    Some(choice) => self.continue_paste(Some(choice), cx),
                    None => self.finish_paste(PasteEnd::Cancelled, cx),
                }
            } else if clash.visual_state() != before {
                cx.redraw();
            }
        } else if let Some(Overlay::Confirm(confirm)) = &mut self.overlay {
            let before =
                (confirm.sheet.is_pressed(), confirm.cancel.is_pressed(), confirm.delete.is_pressed(), confirm.working);
            let answer = confirm.on_gesture(&g);
            if answer.is_some()
                || (
                    confirm.sheet.is_pressed(),
                    confirm.cancel.is_pressed(),
                    confirm.delete.is_pressed(),
                    confirm.working,
                ) != before
            {
                cx.redraw();
            }
            match answer {
                // A selection can be large: show "Deleting…" first, then delete
                // in `run_pending_work` once that frame is on screen.
                Some(true) if matches!(confirm.target, ConfirmRequest::Selection(_)) => confirm.start_working(),
                Some(true) => {
                    let Some(Overlay::Confirm(confirm)) = self.overlay.take() else { unreachable!() };
                    let target = confirm.target;
                    self.delete_target(target, cx);
                }
                Some(false) => self.overlay = None,
                None => {}
            }
        } else if let Some(Overlay::Synopsis(synopsis)) = &mut self.overlay {
            let (before, page) = (synopsis.visual_state(), synopsis.text.pager.page);
            if synopsis.on_gesture(&g).is_some() {
                self.overlay = None;
                cx.redraw();
            } else if synopsis.text.pager.page != page {
                refresh_sheet_page(synopsis.sheet.rect(), cx);
            } else if synopsis.visual_state() != before {
                cx.redraw();
            }
        } else if let Some(Overlay::Details(details)) = &mut self.overlay {
            let before = (details.sheet.is_pressed(), details.pager.visual_state());
            if details.on_gesture(&g, cx) {
                self.overlay = None;
                cx.redraw();
            } else if (details.sheet.is_pressed(), details.pager.visual_state()) != before {
                cx.redraw();
            }
        } else if let Some(Overlay::Browse(menu)) = &mut self.overlay {
            let before = menu.is_pressed();
            let event = menu.on_gesture(&g, cx.theme);
            if let Some(event) = event {
                self.overlay = None;
                if let MenuEvent::Chosen(i) = event {
                    self.set_browse(library::groups::Browse::ALL[i], cx);
                }
                cx.redraw();
            } else if menu.is_pressed() != before {
                cx.redraw();
            }
        } else if let Some(Overlay::Sort(menu)) = &mut self.overlay {
            let before = menu.is_pressed();
            let event = menu.on_gesture(&g, cx.theme);
            if let Some(event) = event {
                self.overlay = None;
                match event {
                    MenuEvent::Chosen(i) => self.set_sort(Sort::ALL[i], cx),
                    MenuEvent::Switched(i) => self.set_view(LibraryView::ALL[i], cx),
                    MenuEvent::Dismissed => {}
                }
                cx.redraw();
            } else if menu.is_pressed() != before {
                cx.redraw();
            }
        } else if let Some(Overlay::Menu(target, menu)) = &mut self.overlay {
            let before = menu.is_pressed();
            let event = menu.on_gesture(&g, cx.theme);
            let delete_index = menu.items.len() - 1;
            let select_index = menu.items.iter().position(|(_, label)| label == "Select");
            let move_index = menu.items.iter().position(|(_, label)| label == "Move");
            let chosen = match &event {
                Some(MenuEvent::Chosen(i)) => menu.items.get(*i).map(|(_, label)| label.clone()),
                _ => None,
            };
            let target = target.clone();
            if let Some(event) = event {
                self.overlay = None;
                if matches!(event, MenuEvent::Chosen(i) if Some(i) == select_index) {
                    self.start_selection(target, cx);
                    return Action::None;
                }
                if matches!(event, MenuEvent::Chosen(i) if Some(i) == move_index) {
                    self.start_move(vec![target], cx);
                    return Action::None;
                }
                match (target, event) {
                    // Book menu items vary with the book, so they go by label.
                    (Target::Book(id), event) => match chosen.as_deref().unwrap_or_default() {
                        "Open" => self.open(id, cx),
                        "Details" => {
                            // Home entries are stripped summaries; show the full record.
                            if let Some(book) = self.reading_book(&id) {
                                self.overlay = Some(Overlay::Details(Details::new(
                                    cx.theme,
                                    self.screen,
                                    &book,
                                    &self.store.book(&id),
                                )));
                            }
                        }
                        "Synopsis" => self.show_synopsis(&id, cx),
                        "Mark finished" | "Mark unfinished" => self.mark_book(&id, !self.is_finished(&id), cx),
                        _ if matches!(event, MenuEvent::Chosen(index) if index == delete_index) => {
                            if let Some(book) = self.book(&id) {
                                let title: String = book.metadata.title.chars().take(160).collect();
                                let message =
                                    format!("“{title}” and its reading progress will be removed from this device.");
                                self.overlay = Some(Overlay::Confirm(ConfirmDelete::new(
                                    cx.theme,
                                    self.screen,
                                    ConfirmRequest::Item(Target::Book(id)),
                                    "Delete book?",
                                    message,
                                )));
                            }
                        }
                        "Remove from continue reading" => self.hide_from_continue(&id, cx),
                        _ => {}
                    },
                    (Target::Group(group, series), MenuEvent::Chosen(i)) => {
                        self.group_menu_chosen(group, series, i, cx)
                    }
                    (Target::Group(..), _) => {}
                    (Target::Folder(path), event) => match event {
                        MenuEvent::Chosen(0) => self.navigate(Some(path), cx),
                        MenuEvent::Chosen(1) => self.folder_details(&path, cx.theme),
                        MenuEvent::Chosen(2) => {
                            self.navigate(Some(path.clone()), cx);
                            self.toggle_search(cx);
                            self.search.as_mut().unwrap().scope = Scope::Collection(path);
                            self.refresh(cx.theme);
                        }
                        MenuEvent::Chosen(3) => {
                            let ids = self.folder_book_ids(&path);
                            let finished = !ids.iter().all(|id| self.is_finished(id));
                            self.ask_mark_folder(path, finished, cx);
                        }
                        MenuEvent::Chosen(6) => self.start_name(NameOperation::Create(path), cx.theme),
                        MenuEvent::Chosen(7) => self.start_name(NameOperation::Rename(path), cx.theme),
                        MenuEvent::Chosen(8) => self.ask_delete_folder(path, cx),
                        _ => {}
                    },
                }
                if self.reader.is_none() {
                    cx.redraw();
                }
            } else if menu.is_pressed() != before {
                cx.redraw();
            }
        } else if let Some(Overlay::Jump(jump)) = &mut self.overlay {
            let before = (jump.sheet.is_pressed(), jump.slider.value.to_bits());
            let event = jump.on_gesture(&g);
            let changed = event.is_some() || (jump.sheet.is_pressed(), jump.slider.value.to_bits()) != before;
            match event {
                Some(JumpEvent::Close) => self.overlay = None,
                Some(JumpEvent::Go(page)) => {
                    self.overlay = None;
                    self.go_to_page(page, cx);
                }
                None => {}
            }
            if changed {
                cx.redraw();
            }
        } else if self.search.as_ref().is_some_and(|s| s.keyboard.visible) {
            let before = self.search.as_ref().map(|s| (s.keyboard.rect(), s.keyboard.visual_state()));
            let input = self.search.as_mut().and_then(|s| s.keyboard.on_gesture(&g, cx.theme));
            let after = self.search.as_ref().map(|s| (s.keyboard.rect(), s.keyboard.visual_state()));
            if after.as_ref().map(|a| a.0) != before.as_ref().map(|b| b.0) {
                // Another language can add a row of keys.
                self.refresh(cx.theme);
            }
            if let Some(input) = input {
                self.edit_search(&input, cx);
                cx.redraw();
            } else if after != before {
                cx.redraw();
            }
        } else {
            let before = self.normal_visual_state();
            let action = self.normal_gesture(&g, cx);
            // Opening a book defers "Opening book…" in `Reader` so cached opens
            // land directly on the first page without an intermediate redraw.
            if self.reader.is_none() && self.normal_visual_state() != before {
                cx.redraw();
            }
            if !matches!(action, Action::None) {
                return action;
            }
        }
        self.apply_pending(cx);
        Action::None
    }
    fn begin_batch(&mut self) {
        if let Some(reader) = &mut self.reader {
            reader.begin_batch();
        }
    }
    fn finish_batch(&mut self, cx: &mut EventCx) {
        if let Some(reader) = &mut self.reader {
            reader.finish_batch(cx);
        }
    }
    /// Page buttons only mean something in an open book.
    fn on_key(&mut self, key: crate::platform::KeyAction, cx: &mut EventCx) -> Action {
        let Some(reader) = &mut self.reader else { return Action::None };
        self.last_input = cx.now;
        reader.on_key(key, cx)
    }
    fn on_text_input(&mut self, input: &TextInput, cx: &mut EventCx) -> bool {
        if let Some(reader) = &mut self.reader {
            return reader.on_text_input(input, cx);
        }
        if let Some(Overlay::Name(sheet)) = &mut self.overlay {
            let event = sheet.edit(input);
            if matches!(event, Some(NameEvent::Submit)) {
                self.submit_name(cx);
            }
            cx.redraw();
            return true;
        }
        if matches!(self.overlay, Some(Overlay::Confirm(_))) || self.carrying() {
            return true;
        }
        if self.search.is_none() {
            return false;
        }
        // Entry overlays retain ownership until their touch is released.
        if self.overlay.is_some() || self.touching {
            return true;
        }
        if !self.search.as_ref().is_some_and(|s| s.field.focused) {
            return false;
        }
        self.edit_search(input, cx);
        self.apply_pending(cx);
        true
    }
    /// Scripted screenshots also wait for a running update check or search debounce.
    fn busy(&self) -> bool {
        self.reader.as_ref().map_or(
            self.working || self.updates.checking() || self.search.as_ref().is_some_and(|s| s.debounce_at.is_some()),
            Screen::busy,
        )
    }
    fn has_pending_work(&self) -> bool {
        self.reader.is_none() && matches!(&self.overlay, Some(Overlay::Confirm(c)) if c.working)
    }
    fn run_pending_work(&mut self, cx: &mut EventCx) -> Action {
        if let Some(Overlay::Confirm(confirm)) = self.overlay.take_if(|o| matches!(o, Overlay::Confirm(c) if c.working))
        {
            self.delete_target(confirm.target, cx);
        }
        Action::None
    }
    fn deadline(&self) -> Option<std::time::Instant> {
        // A failed navigation write is reported at the next tick.
        if self.navigation_error.is_some() {
            return Some(std::time::Instant::now());
        }
        if let Some(reader) = &self.reader {
            return reader.deadline();
        }
        [self.search.as_ref().and_then(|s| s.debounce_at), self.prelayout_at(), self.warm_at()]
            .into_iter()
            .flatten()
            .min()
    }
    fn has_idle_work(&self) -> bool {
        self.reader.as_ref().is_some_and(Screen::has_idle_work)
    }
    fn on_idle(&mut self, text: &mut crate::gfx::TextRenderer) -> bool {
        self.reader.as_mut().is_some_and(|r| r.on_idle(text))
    }
    fn on_tick(&mut self, cx: &mut EventCx) -> Action {
        if let Some(error) = self.navigation_error.take() {
            cx.toast(error, None);
        }
        if let Some(reader) = &mut self.reader {
            return reader.on_tick(cx);
        }
        if self.search.as_ref().and_then(|s| s.debounce_at).is_some_and(|at| cx.now >= at) {
            self.apply_search(cx);
        }
        if self.warm_at().is_some_and(|at| cx.now >= at) {
            self.warm_library(cx.theme);
        }
        if self.prelayout_at().is_some_and(|at| cx.now >= at) {
            self.start_prelayout(cx);
        }
        Action::None
    }
    fn top_drawer_book(&self) -> Option<TopDrawerBook> {
        self.reader.as_ref().and_then(Screen::top_drawer_book)
    }
    fn on_top_drawer_book(&mut self, action: TopDrawerBookAction, cx: &mut EventCx) -> Action {
        if let Some(reader) = &mut self.reader {
            match reader.on_top_drawer_book(action, cx) {
                Action::Pop => self.returned(cx),
                action => return action,
            }
        }
        Action::None
    }
    fn top_drawer_opened(&mut self) {
        self.flush_navigation();
        if let Some(reader) = &mut self.reader {
            reader.top_drawer_opened();
        }
    }
    /// Back from Settings or Wi-Fi transfer: take in the KOReader import's
    /// states, and leave a book whose file the transfer deleted.
    fn on_return(&mut self, cx: &mut EventCx) {
        self.reload_bulk_states(cx);
        self.reload_stats_card();
        let Some(reader) = &mut self.reader else { return };
        if self.reader_path.as_ref().is_none_or(|path| path.exists()) {
            return;
        }
        log::info!("open book removed: {:?}", self.reader_path);
        if let Err(e) = reader.close() {
            log::warn!("closing a removed book: {e:#}");
        }
        self.returned(cx);
        cx.toast("Book was removed", None);
    }
    fn on_background(&mut self, cx: &mut EventCx) {
        if let Some(e) = self.navigation_writer.errors().last() {
            self.navigation_failed(e);
        }
        // Before the Home the same pass left first: a status taken here never
        // announces a finished scan whose Home isn't in hand.
        let status = self.library.take_status();
        self.scanned = self.library.scanned();
        self.apply_folder_changes(cx);
        if let Some((mut home, revision)) = self.library.take_home() {
            // Reading records can change after the worker assembled this summary.
            for entry in &mut home.books {
                entry.status = (&self.store.book(&entry.book.id)).into();
            }
            self.pending_home = Some(home);
            self.pending_home_revision = revision;
            self.worker_home_revision = revision;
            self.prune_changes();
        }
        if self.library.take_opened_changed() {
            self.previews.forget_order();
            self.opened_touched = true;
            if self.is_home() {
                if self.sort == Sort::RecentlyRead || self.folder_preview != FolderPreview::Icon {
                    self.warm_seq = self.warm_seq.wrapping_add(1);
                    self.warm_due = true;
                }
            } else {
                self.pending_opened = true;
            }
        }
        if let Some(warm) = self.library.take_warm() {
            let waiting = self.status_waiting();
            self.apply_warm(warm, cx.theme);
            if waiting && self.reader.is_none() && !self.is_home() {
                let old_grid = self.grid.rect();
                self.refresh(cx.theme);
                self.refresh_grid(cx, old_grid);
            }
        }
        let repaired = self.library.take_repaired();
        if !repaired.is_empty() {
            // Pixels change in place; no item moves beneath a touch or overlay.
            self.thumbnails.repaired(&repaired);
            if self.reader.is_none() {
                cx.redraw();
            }
        }
        self.apply_pending(cx);
        if let Some(r) = &mut self.reader {
            r.on_background(cx);
        }
        // Status only redraws when the displayed scanning label actually changes.
        if let Some(status) = status {
            let was_scanning = self.scanning;
            // An earlier pass ending doesn't end the asked rescan.
            let asked = self.manual_rescan.filter(|&asked| status.rescan < asked);
            self.scanning = status.scanning || asked.is_some();
            self.working = status.working || asked.is_some();
            if self.reader.is_none() && was_scanning != self.scanning && !self.is_home() && self.search.is_none() {
                cx.redraw();
            }
            for error in &status.errors {
                if !self.errors.contains(error) {
                    log::warn!("{error}");
                    cx.toast(error.clone(), None);
                }
            }
            if was_scanning && !self.scanning && self.manual_rescan.is_some() {
                self.manual_rescan = None;
                if status.errors.is_empty() {
                    cx.toast("Library updated", None);
                }
            }
            self.errors = status.errors;
        }
        self.redraw_home_status(cx);
        if let Some(snapshot) = self.library.take() {
            self.receive(snapshot, cx);
        }
        for reply in self.worker.drain() {
            match reply {
                Reply::Fonts(fonts) => {
                    self.fonts = fonts.clone();
                    if let Some(r) = &mut self.reader {
                        r.fonts = fonts;
                    }
                }
                Reply::Error { generation: 0, message } => {
                    self.engine_error = Some(message.clone());
                    cx.toast(message, None);
                    if self.reader.is_some() {
                        self.worker.send(Command::Close);
                        self.returned(cx);
                    }
                }
                reply => {
                    if let Some(r) = &mut self.reader {
                        r.receive(reply, cx);
                        if r.failed_open() {
                            self.worker.send(Command::Close);
                            self.returned(cx);
                        }
                    }
                }
            }
        }
    }
    fn after_present(&mut self) {
        self.persist_navigation();
        if let Some(r) = &mut self.reader {
            r.after_present();
        }
    }
    fn set_covered(&mut self, covered: bool) {
        if let Some(r) = &mut self.reader {
            r.set_covered(covered);
        }
    }
    fn take_page_turn(&mut self) -> bool {
        self.reader.as_mut().is_some_and(|r| r.take_page_turn())
    }
    fn on_sleep(&mut self) {
        self.flush_navigation();
        self.touching = false;
        // Nothing runs while asleep; it starts over after waking.
        self.worker.send(Command::StopPrelayout);
        self.prelayout_due = true;
        if let Some(r) = &mut self.reader {
            r.on_sleep();
        }
    }
    fn on_wake(&mut self, now: std::time::Instant) {
        // Waking is usually for reading: wait for the idle delay again.
        self.last_input = now;
        // A new day or week since the card was drawn.
        self.reload_stats_card();
    }
    fn set_dark(&mut self, dark: bool, cx: &mut EventCx) {
        self.worker.set_dark(dark);
        if let Some(reader) = &mut self.reader {
            reader.set_dark(dark, cx);
        }
    }
    fn waiting_for_dark(&self) -> bool {
        self.reader.as_ref().is_some_and(Screen::waiting_for_dark)
    }
    /// Plain reading, or Home or Library with nothing open over them.
    fn can_auto_turn(&self) -> bool {
        match &self.reader {
            Some(reader) => reader.can_auto_turn(),
            None => self.allows_top_drawer(),
        }
    }
    fn sleep_art(&mut self, width: u32, height: u32) -> Option<SleepArt> {
        let settings = self.store.settings();
        let picture = match settings.sleep_show {
            SleepShow::BookCover => false,
            SleepShow::Pictures => true,
            SleepShow::CoverWhileReading => self.reader.is_none(),
        };
        if picture && let Some(art) = self.sleep_picture(width, height, &settings) {
            return Some(art);
        }
        self.sleep_cover(width, height)
    }
    fn after_sleep_present(&mut self) {
        if let Some(name) = self.sleep_shown.take() {
            let path = self.store.sleep_cache_dir().join(sleep::LAST);
            if let Err(e) = crate::store::atomic_bytes(&path, name.as_bytes()) {
                log::warn!("saving the last sleep picture: {e:#}");
            }
        }
    }
    fn on_quit(&mut self) -> anyhow::Result<()> {
        self.persist_paste();
        // A failed navigation save is shown but doesn't keep the app open.
        self.flush_navigation();
        if let Some(r) = &mut self.reader {
            r.on_quit()?;
        }
        Ok(())
    }
}

/// Home or Library and any open book after the display turned, with the
/// settings screens (and setup) on top as they were.
pub fn relayout_stack(
    state: &RelayoutState,
    t: &Theme,
    screen: Rect,
    worker: Rc<Worker>,
    store: Store,
) -> Vec<Box<dyn Screen>> {
    let waker = worker.waker();
    let books = Books::with_store(t, screen, worker, store.clone());
    relayout_stack_from(books, state, t, store, waker)
}
/// [`relayout_stack`] with `Books` made by the caller (tests stub its library worker).
fn relayout_stack_from(
    mut books: Books,
    state: &RelayoutState,
    t: &Theme,
    store: Store,
    waker: crate::platform::Waker,
) -> Vec<Box<dyn Screen>> {
    let screen = books.screen;
    books.reopen_after_relayout(state, t);
    // The KOReader import leaves out the book open under Settings.
    let open = books.open_book_id().map(str::to_owned);
    let mut screens: Vec<Box<dyn Screen>> = vec![Box::new(books)];
    if let Some(stats) = &state.in_stats {
        screens.push(Box::new(crate::screens::stats::StatsScreen::resume(t, screen, store.clone(), stats)));
    }
    let env = crate::screens::settings::Env { store: store.clone(), waker: waker.clone(), open_book: open.clone() };
    screens.extend(crate::screens::settings::rebuild(&state.settings, t, screen, &env));
    if let Some(setup) = &state.setup {
        let setup = crate::screens::setup::SetupScreen::resume(t, screen, store, waker, setup);
        screens.push(Box::new(setup.with_open_book(open)));
    }
    screens
}

/// A synopsis as HTML for the styled text reader. Plain text (no tags) keeps
/// its paragraphs, which HTML would run together: blank lines part
/// paragraphs, single newlines break lines.
fn synopsis_html(text: &str) -> String {
    let markup = text
        .match_indices('<')
        .any(|(i, _)| text[i + 1..].starts_with(|c: char| c.is_ascii_alphabetic() || c == '/' || c == '!'));
    if markup {
        return text.to_owned();
    }
    let escaped = text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace("\r\n", "\n");
    let mut html = String::with_capacity(escaped.len() + 64);
    let mut paragraph = Vec::new();
    for line in escaped.lines().map(str::trim).chain([""]) {
        if line.is_empty() {
            if !paragraph.is_empty() {
                html.push_str(&format!("<p>{}</p>", paragraph.join("<br>")));
                paragraph.clear();
            }
        } else {
            paragraph.push(line);
        }
    }
    html
}

/// A sheet of paged plain text, e.g. book details or a full folder path.
pub(crate) struct Details {
    sheet: Sheet,
    pager: Pager,
    pages: Vec<String>,
    content: String,
    text: Rect,
}
impl Details {
    fn new(t: &Theme, screen: Rect, book: &Book, state: &BookState) -> Self {
        let content = format!(
            "{}\n\nAuthor: {}{}\n\nLanguage: {}\n\nStatus: {}{}\n\nFile: {}{}",
            book.metadata.title,
            if book.metadata.authors.is_empty() { "Unknown" } else { &book.metadata.authors },
            book.metadata.series_label().map(|s| format!("\n\nSeries: {s}")).unwrap_or_default(),
            library::language::describe(&book.metadata.language, state.language.as_ref()),
            status(state),
            if state.hidden_from_continue { " (removed from continue reading)" } else { "" },
            book.path.display(),
            book.error.as_ref().map(|e| format!("\n\nMetadata error: {e}")).unwrap_or_default()
        ) + &reading_stats(state).map(|stats| format!("\n\n{stats}")).unwrap_or_default();
        Self::from_text(t, screen, "Book details", content)
    }
    pub(crate) fn from_text(t: &Theme, screen: Rect, title: &str, content: String) -> Self {
        let sheet = Sheet::open(title, screen.h * 3 / 4, screen, t);
        let area = sheet.content(t);
        let mut pager = Pager::new(1);
        pager.place(Rect::new(area.x, area.bottom() - t.mm(11.0), area.w, t.mm(11.0)), t);
        let text = Rect { h: area.h - t.mm(13.0), ..area };
        Self { sheet, pager, pages: Vec::new(), content, text }
    }
    pub(crate) fn draw(&mut self, cx: &mut DrawCx) {
        if self.pages.is_empty() {
            self.pages = detail_pages(cx.text, &self.content, cx.theme.body, self.text);
            self.pager.set(0, self.pages.len());
        }
        self.sheet.draw(cx);
        if let Some(page) = self.pages.get(self.pager.page) {
            let height = cx.text.measure(page, cx.theme.body, Some(self.text.w as f32)).1.ceil() as i32;
            cx.paragraph(page, cx.theme.body, Rect { h: height.min(self.text.h), ..self.text }, HAlign::Left);
        }
        self.pager.draw(cx);
    }
    /// True when the sheet should close.
    pub(crate) fn on_gesture(&mut self, g: &Gesture, cx: &mut EventCx) -> bool {
        if self.sheet.on_gesture(g) {
            return true;
        }
        let page = self.pager.page;
        self.pager.on_gesture(g);
        if let Gesture::Swipe { dir, .. } = g {
            self.pager.on_swipe(*dir);
        }
        if page != self.pager.page {
            refresh_sheet_page(self.sheet.rect(), cx);
        }
        false
    }
}

/// Cleans a text sheet after a page change: a flash in light mode, none in
/// dark, where text on black ghosts too little to be worth a white flash.
fn refresh_sheet_page(rect: Rect, cx: &mut EventCx) {
    cx.refresh(rect, if cx.dark { RefreshMode::Ui } else { RefreshMode::Full });
}

/// What a library confirmation sheet acts on once accepted.
enum ConfirmRequest {
    Item(Target),
    Selection(Vec<Target>),
    /// Mark every book beneath a folder finished (true) or unfinished.
    /// Mark the books (ids) of a folder or group (its name) finished or not.
    Mark(String, Vec<String>, bool),
}

/// "Delete book?" with Cancel and Delete. Nothing is removed until Delete.
/// Also asks before deleting a dictionary set.
pub(crate) struct ConfirmDelete<T> {
    pub(crate) target: T,
    sheet: Sheet,
    message: String,
    text: Rect,
    pub(crate) cancel: Button,
    pub(crate) delete: Button,
    /// Delete was chosen; the deletion runs after this frame is shown.
    working: bool,
}
impl<T> ConfirmDelete<T> {
    pub(crate) fn new(t: &Theme, screen: Rect, target: T, title: &str, message: String) -> Self {
        Self::with_action(t, screen, target, title, message, "Delete", Icon::Trash)
    }
    /// Like `new`, with another name and icon on the accepting button.
    pub(crate) fn with_action(
        t: &Theme,
        screen: Rect,
        target: T,
        title: &str,
        message: String,
        action: &str,
        icon: Icon,
    ) -> Self {
        let sheet = Sheet::open(title, t.mm(62.0).min(screen.h - t.top_bar), screen, t);
        let c = sheet.content(t);
        let buttons_y = c.bottom() - t.margin - t.button_h;
        let text = Rect { h: buttons_y - c.y - t.mm(3.0), ..c };
        let w = (c.w - t.mm(3.0)) / 2;
        let mut cancel = Button::new("Cancel", ButtonKind::Secondary);
        cancel.place(Rect::new(c.x, buttons_y, w, t.button_h), t);
        let mut delete = Button::new(action, ButtonKind::Primary).with_icon(icon);
        delete.place(Rect::new(c.right() - w, buttons_y, w, t.button_h), t);
        Self { target, sheet, message, text, cancel, delete, working: false }
    }
    pub(crate) fn draw(&self, cx: &mut DrawCx) {
        self.sheet.draw(cx);
        let height = cx.text.measure(&self.message, cx.theme.body, Some(self.text.w as f32)).1.ceil() as i32;
        cx.paragraph(&self.message, cx.theme.body, Rect { h: height.min(self.text.h), ..self.text }, HAlign::Left);
        self.cancel.draw(cx);
        self.delete.draw(cx);
    }
    /// Some(true) to delete, Some(false) to close without deleting.
    pub(crate) fn on_gesture(&mut self, g: &Gesture) -> Option<bool> {
        if self.working {
            return None;
        }
        if self.sheet.on_gesture(g) || self.cancel.on_gesture(g) {
            return Some(false);
        }
        self.delete.on_gesture(g).then_some(true)
    }
}
impl ConfirmDelete<ConfirmRequest> {
    fn start_working(&mut self) {
        let count = match &self.target {
            ConfirmRequest::Selection(targets) => targets.len(),
            ConfirmRequest::Item(_) | ConfirmRequest::Mark(..) => 1,
        };
        self.message = format!("Deleting {}…", counted(count, "item"));
        self.cancel.enabled = false;
        self.delete.enabled = false;
        self.working = true;
    }
}

/// "Go to page": a slider over the browsing pages. Releasing it jumps there.
struct PageJump {
    sheet: Sheet,
    slider: Slider,
    label: Rect,
    start: Rect,
}
enum JumpEvent {
    Close,
    Go(usize),
}
impl PageJump {
    fn new(t: &Theme, screen: Rect, page: usize, pages: usize) -> Self {
        let sheet = Sheet::open("Go to page", t.mm(42.0), screen, t);
        let c = sheet.content(t);
        let label = Rect::new(c.x, c.y + t.mm(1.0), c.w, t.mm(8.0));
        let start = Rect::new(c.x, label.bottom(), c.w, t.mm(6.0));
        let mut slider = Slider::new(0.0, pages.saturating_sub(1) as f32, 1.0, page as f32);
        slider.place(Rect::new(c.x, start.bottom() + t.mm(5.0), c.w, t.mm(6.0)), t);
        Self { sheet, slider, label, start }
    }
    fn page(&self) -> usize {
        self.slider.value as usize
    }
    fn draw(&self, cx: &mut DrawCx, pages: usize, start: &str) {
        let t = cx.theme;
        self.sheet.draw(cx);
        cx.line(&format!("Page {} of {pages}", self.page() + 1), t.title, self.label, HAlign::Left);
        if !start.is_empty() {
            cx.line(&format!("Starts with {start}"), t.body.gray(INK2), self.start, HAlign::Left);
        }
        self.slider.draw(cx);
    }
    fn on_gesture(&mut self, g: &Gesture) -> Option<JumpEvent> {
        if self.sheet.on_gesture(g) {
            return Some(JumpEvent::Close);
        }
        match self.slider.on_gesture(g) {
            Some(SliderEvent::Released(v)) => Some(JumpEvent::Go(v as usize)),
            _ => None,
        }
    }
}

fn detail_pages(
    renderer: &mut crate::gfx::TextRenderer,
    content: &str,
    style: crate::gfx::TextStyle,
    area: Rect,
) -> Vec<String> {
    let mut pages = Vec::new();
    let mut rest = content;
    while !rest.is_empty() {
        let boundaries: Vec<_> =
            rest.char_indices().map(|(i, _)| i).take(4096).chain(std::iter::once(rest.len())).collect();
        let mut low = 1;
        let mut high = boundaries.len() - 1;
        while low < high {
            let mid = (low + high).div_ceil(2);
            if renderer.measure(&rest[..boundaries[mid]], style, Some(area.w as f32)).1 <= area.h as f32 {
                low = mid;
            } else {
                high = mid - 1;
            }
        }
        let end = boundaries[low];
        pages.push(rest[..end].to_owned());
        rest = &rest[end..];
    }
    pages
}

/// The Books sheets in their fullest state, for `screens/fit_tests.rs`.
#[cfg(test)]
pub(super) fn fit_samples(t: &Theme, screen: Rect, text: &mut crate::gfx::TextRenderer) -> Vec<crate::ui::fit::Parts> {
    use crate::ui::fit::{Parts, text_h};
    let line = |style: crate::gfx::TextStyle| style.line_height().ceil() as i32;
    let name = NameSheet::new(t, screen, NameOperation::Rename("/books/A folder with a long name".into()));
    let error = text_h(text, "A folder with this name already exists.", t.caption, name.error_rect.w);
    let crash = CrashSheet::new(t, screen, crate::report::CrashNotice { filename: "crash-20261122-123000.txt".into() });
    let details = Details::from_text(t, screen, "Book details", "A long line of details. ".repeat(200));
    let message = selection::selection_delete_message(&files::Contents { books: 12, folders: 2, other_files: 3 }, true);
    let confirm = ConfirmDelete::new(t, screen, (), "Delete 15 items?", message);
    let jump = PageJump::new(t, screen, 3, 10);
    let mut samples = vec![
        Parts::new("NameSheet", name.sheet.rect(), [name.cancel.rect(), name.submit.rect()])
            .body(name.error_rect, error)
            .keyboard(name.keyboard.rect()),
        Parts::new("CrashSheet", crash.sheet.rect(), [crash.ok.rect()])
            .body(crash.body, text_h(text, &crash.message(), t.small, crash.body.w)),
        Parts::new("Details", details.sheet.rect(), [details.pager.rect()]).body(details.text, line(t.body)),
        Parts::new("ConfirmDelete", confirm.sheet.rect(), [confirm.cancel.rect(), confirm.delete.rect()])
            .body(confirm.text, text_h(text, &confirm.message, t.body, confirm.text.w)),
        Parts::new("PageJump", jump.sheet.rect(), [jump.slider.bounds()])
            .body(jump.label, line(t.title))
            .body(jump.start, line(t.body)),
    ];
    samples.extend(moving::fit_samples(t, screen, text));
    samples
}

#[cfg(test)]
mod tests;
