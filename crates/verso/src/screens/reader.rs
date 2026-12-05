//! A book screen. Only displayed pages are persisted; speculative renders never are.
mod annotations;
mod bars;
mod book_language;
mod end;
mod image_viewer;
mod koreader;
pub(crate) mod layout;
mod lifecycle;
mod search;
mod selection;
use crate::document::{
    FontFace, Link, Metadata, PageMap, Position, SelectionQuery, TocEntry, Typography,
    pdf::{self, PdfView},
    thread::{Command, ImageRequest, LAST_PART, LinkRequest, LocateRequest, Page, Reply, SelectionRequest, Worker},
};
use crate::geom::Rect;
use crate::gfx::{HAlign, Icon};
use crate::library::language::DetectedLanguage;
use crate::page_layout::PageLayout;
use crate::platform::{KeyAction, RefreshMode};
use crate::reader::speed::{ReadingSpeed, Sampler, Turn};
use crate::reader::{self, PageCache, Refresh, TextMap, Zone};
use crate::screens::books::ConfirmDelete;
use crate::screens::contents::{Contents, ContentsEvent};
use crate::screens::dictionary::{Languages, Lookup, LookupEvent, SelectionAction, SelectionActions, Tab, Tabs};
use crate::screens::downloads::ModuleSheet;
use crate::screens::footnote::{Footnote, FootnoteEvent};
use crate::screens::page_view::{PageViewEvent, PageViewSheet};
use crate::screens::reader_menu::{BookKind, MenuEvent, ReaderMenu};
use crate::screens::text_sheet::{FirstFont, FontEvent, FontList, MoreFonts, TextEvent, TextSheet};
use crate::screens::update::UpdateScreen;
use crate::screens::{Action, EventCx, Screen, TopDrawerBook, TopDrawerBookAction};
use crate::stats::tracker::{Moment, ReadingTracker};
use crate::store::{
    Settings, Store,
    position::{Status, Writer},
};
use crate::ui::gesture::{Direction, Gesture};
use crate::ui::theme::{INK, Theme};
use crate::ui::widget::DrawCx;
use crate::ui::widgets::Toast;
use book_language::BookLanguage;
use end::{EndEvent, EndSheet};
use image_viewer::ImageViewer;
use layout::{LayoutEvent, LayoutView};
use search::{BarEvent, Origin, SearchBar, SearchEvent, SearchView, Session};
use selection::SelectionState;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub struct Reader {
    screen: Rect,
    worker: Rc<Worker>,
    store: Store,
    id: String,
    settings: Settings,
    dark: bool,
    pub fonts: Vec<FontFace>,
    metadata: Metadata,
    toc: Vec<TocEntry>,
    page_map: PageMap,
    pages: usize,
    target: usize,
    /// The part of `target` to show: 0 for books; `LAST_PART` for a PDF
    /// page turned back onto, until it arrives.
    target_part: usize,
    /// How the open PDF is shown; None for books.
    pdf: Option<PdfView>,
    /// The PDF view in `books/<id>.json`, or queued for it.
    saved_pdf: Option<PdfView>,
    cache: PageCache,
    shown: Option<Arc<Page>>,
    refresh: Refresh,
    overlay: Overlay,
    layout_at: Option<Instant>,
    laying_out: bool,
    /// Where layouts keep the reader's place: the page shown last, except
    /// that it stays put while text settings are tried, so steps back and
    /// forth don't drift.
    anchor: Position,
    /// Text settings were tried in the Text sheet or Font list since the
    /// last full layout: closing them lays the book out in full.
    trying: bool,
    /// The full layout after closing the Text sheet is under way, without
    /// "Laying out…" unless a page turn waits for it.
    finalizing: bool,
    /// A page turn (1 or -1) asked for while `finalizing`, made once the
    /// layout lands.
    pending_step: Option<isize>,
    /// When "Laying out…" may show over the Text sheet, if the layout is
    /// still under way; quick previews never show it.
    notice_at: Option<Instant>,
    notice_shown: bool,
    turn_pending: bool,
    /// True while draining a batch of already-queued input events.
    batching: bool,
    /// A page turn queued during the current event batch, committed on `finish_batch`.
    pending_turn: bool,
    /// A page turn was drawn since the last `take_page_turn`.
    turned: bool,
    save_pending: bool,
    persistence: Writer,
    save_error: Option<String>,
    settings_save_pending: bool,
    /// When text sheet changes are saved, once its steppers rest.
    settings_save_at: Option<Instant>,
    /// `Store::settings_saves` when settings were last synced.
    settings_seen: u64,
    error: Option<String>,
    opened_at: Option<Instant>,
    /// Grace period before painting `"Opening book…"` so cached books land
    /// straight on their first page without flashing white.
    opening_notice_at: Option<Instant>,
    selection: SelectionState,
    dictionary: Option<Rc<crate::dictionary::worker::Worker>>,
    language: BookLanguage,
    /// The book file, for language detection and the next book in its folder.
    book_path: Option<std::path::PathBuf>,
    /// When to open the dictionaries' indexes in the background: a moment
    /// after the first page is on screen, once per open book.
    dictionary_prepare_at: Option<Instant>,
    search: Session,
    search_bar: Option<SearchBar>,
    search_redraw: Option<Instant>,
    /// The opened search hit on the displayed page, drawn inverted.
    highlight: Option<(SelectionRequest, Vec<Rect>)>,
    highlight_pending: Option<SelectionRequest>,
    /// A hit's rectangles that arrived before its page was on screen (the
    /// page is drawn again after a polarity change); `display` applies them.
    highlight_found: Option<(SelectionRequest, Position, Vec<Rect>)>,
    next_highlight: u64,
    /// A `Command::Position` whose reply decides the target page; 0 = none.
    jump: u64,
    next_jump: u64,
    jump_destination: Option<Position>,
    pending_position: Option<Position>,
    annotations: annotations::State,
    extension: Option<annotations::ExtendBar>,
    bars: BarState,
    /// Where the reader was before the last jump (Contents, highlights,
    /// chapter buttons, the progress slider), offered back until the next
    /// page turn. Jumps made while it is offered keep the first place.
    back: Option<Origin>,
    /// Where the back pill was drawn last; empty when it wasn't.
    back_rect: Rect,
    /// The current touch started on the back pill.
    back_touch: bool,
    /// A tapped link waiting for the book thread, and where it is on the page.
    link_pending: Option<(LinkRequest, Rect)>,
    next_link: u64,
    /// A held image waiting for the book thread to decode it.
    image_pending: Option<ImageRequest>,
    next_image: u64,
    /// The current touch held an image: its moves and lift are spent.
    image_touch: bool,
    /// The bookmark mark changed over the bare page: the next draw updates
    /// just its corner, with the fast black-and-white waveform.
    mark_fast: bool,
    /// KOReader's newer position for this book, checked on open.
    koreader: koreader::Check,
    /// The reading status as this reader loaded or last wrote it.
    finished: bool,
    rereading: bool,
    did_not_finish: bool,
    /// A forward page turn was made this session: only the first one can
    /// start a re-read or resume a did-not-finish book.
    turned_forward: bool,
    /// The next book in the folder, for the end-of-book sheet; looked up
    /// the first time the sheet opens.
    next_book: Option<Option<crate::library::Book>>,
    /// What to show once the book closes (`take_leave`).
    leave: Leave,
    /// Reading time for the statistics, written at barriers and checkpoints.
    stats: ReadingTracker,
    /// The book's statistics as this open loaded them; with `stats`'
    /// sittings, what it has read so far.
    stats_saved: crate::stats::BookStats,
    /// How the page shown last came, for the statistics.
    stats_turn: Turn,
    /// The app shows something over this screen (`Screen::set_covered`).
    covered: bool,
}
/// Where the reader goes when it closes.
#[derive(Default)]
pub enum Leave {
    /// Back to Home or the Library, wherever the book was opened from.
    #[default]
    Back,
    /// Home, from the end-of-book sheet.
    Home,
    /// The next book in the folder, from the end-of-book sheet.
    Next(Box<crate::library::Book>),
}
/// What the bars show beyond the page itself: chapter offsets, reading
/// speed, and the clock and battery as of the last reader redraw.
#[derive(Default)]
struct BarState {
    /// The generation the book was opened with; its text map carries it.
    opened: u64,
    text: Option<Arc<TextMap>>,
    speed: ReadingSpeed,
    /// The global reading speed across books, updated alongside `speed` so a
    /// freshly seeded book never overwrites the global history with 5 samples.
    global_speed: ReadingSpeed,
    sampler: Sampler,
    /// The next page shown came from a single step (`go`), not a jump.
    stepping: bool,
    /// A sample was added since the global average was last written.
    unsaved_seed: bool,
    clock: Option<crate::clock::LocalTime>,
    battery: Option<crate::platform::Battery>,
    /// Clock and battery are read again at the next draw.
    live_due: bool,
    /// The last draw showed the bare page, with no overlay.
    drawn_bare: bool,
    /// The page on screen is a preview in partial layout: the page count,
    /// page numbers and contents are the layout's before, until the full
    /// layout lands, so the bars hide the items built on them.
    pages_stale: bool,
}
/// Highlight requests share the selection reply; this bit keeps their IDs apart.
const HIGHLIGHT_ID: u64 = 1 << 63;
/// A longer selection isn't taken for one word: without spaces it is more
/// likely a passage, and gets the bar.
const LONGEST_WORD: usize = 120;
/// How long after a book's first page the dictionaries' indexes open in the
/// background: past the first page's neighbours and the chapter offsets.
const DICTIONARY_PREPARE_DELAY: std::time::Duration = std::time::Duration::from_secs(2);
/// Delay before showing `"Opening book…"` so cached books land directly on
/// their first page without an intermediate white screen.
const OPENING_NOTICE_DELAY: std::time::Duration = std::time::Duration::from_millis(150);
/// How long text sheet changes wait to be saved: each save is a synced
/// write (up to most of a second on the Kindle), and steppers repeat.
const TEXT_SAVE_DELAY: std::time::Duration = std::time::Duration::from_secs(1);
/// How long a layout over the Text sheet runs before "Laying out…" shows:
/// partial previews (55-145 ms on the Kindle) never show it, full layouts do.
const LAYOUT_NOTICE_DELAY: std::time::Duration = std::time::Duration::from_millis(400);
enum Overlay {
    None,
    Menu(Box<ReaderMenu>),
    Text(Box<TextSheet>),
    PageView(Box<PageViewSheet>),
    Layout(Box<LayoutView>),
    Fonts(Box<FontList>),
    Contents(Box<Contents>),
    Lookup(Box<Lookup>),
    SelectionActions(Box<SelectionActions>),
    Search(Box<SearchView>),
    Highlights(Box<annotations::View>),
    Footnote(Box<Footnote>),
    /// "Remove bookmark and its note?", for a toggle on a page whose
    /// bookmark has a note; true when it came from the menu, which returns.
    RemoveBookmark(Box<ConfirmDelete<bool>>),
    /// After a forward tap on the last page.
    End(Box<EndSheet>),
    /// A held picture, full screen.
    ImageViewer(Box<ImageViewer>),
    /// Installing a module a lookup offered.
    Install(Box<ModuleSheet>),
}
impl Reader {
    pub fn book_id(&self) -> &str {
        &self.id
    }
    #[allow(clippy::too_many_arguments)] // screen services and the restored book state
    pub fn new(
        screen: Rect,
        worker: Rc<Worker>,
        store: Store,
        id: String,
        generation: u64,
        settings: Settings,
        fonts: Vec<FontFace>,
        anchor: Position,
    ) -> Self {
        let mut cache = PageCache::default();
        cache.reset(generation);
        let dark = settings.dark_mode;
        let mut refresh = Refresh::new(settings.page_flash);
        refresh.set_dark(settings.dark_page_flash, settings.dark_chapter_flash);
        Self {
            settings_seen: store.settings_saves(),
            screen,
            persistence: Writer::new(store.clone(), id.clone(), worker.waker()),
            worker,
            store,
            id,
            settings,
            dark,
            fonts,
            metadata: Metadata::default(),
            toc: Vec::new(),
            page_map: PageMap::default(),
            pages: 0,
            target: 0,
            target_part: 0,
            pdf: None,
            saved_pdf: None,
            cache,
            shown: None,
            refresh,
            overlay: Overlay::None,
            layout_at: None,
            laying_out: true,
            anchor,
            trying: false,
            finalizing: false,
            pending_step: None,
            notice_at: None,
            notice_shown: false,
            turn_pending: false,
            batching: false,
            pending_turn: false,
            turned: false,
            save_pending: false,
            save_error: None,
            settings_save_pending: false,
            settings_save_at: None,
            error: None,
            opened_at: Some(Instant::now()),
            opening_notice_at: Some(Instant::now() + OPENING_NOTICE_DELAY),
            selection: SelectionState::default(),
            dictionary: None,
            language: BookLanguage::default(),
            book_path: None,
            dictionary_prepare_at: None,
            search: Session::default(),
            search_bar: None,
            search_redraw: None,
            highlight: None,
            highlight_pending: None,
            highlight_found: None,
            next_highlight: 0,
            jump: 0,
            next_jump: 0,
            jump_destination: None,
            pending_position: None,
            annotations: annotations::State::default(),
            extension: None,
            bars: BarState { opened: generation, live_due: true, ..BarState::default() },
            back: None,
            back_rect: Rect::default(),
            back_touch: false,
            link_pending: None,
            next_link: 0,
            image_pending: None,
            next_image: 0,
            image_touch: false,
            mark_fast: false,
            koreader: koreader::Check::default(),
            finished: false,
            rereading: false,
            did_not_finish: false,
            turned_forward: false,
            next_book: None,
            leave: Leave::Back,
            stats: ReadingTracker::default(),
            stats_saved: Default::default(),
            stats_turn: Turn::Jump,
            covered: false,
        }
    }
    /// The book's saved reading speed and the average carried over from
    /// previous books, for the time-left items.
    pub fn reading_speed(&mut self, book: Option<ReadingSpeed>, global: Option<ReadingSpeed>) {
        self.bars.speed = ReadingSpeed::start(book, global);
        self.bars.global_speed = global.filter(ReadingSpeed::valid).unwrap_or_default();
    }
    /// Starts the book's I/O thread: annotations and, when the setting is
    /// on, the KOReader check against `saved`, the state this open loaded.
    pub fn annotations(&mut self, mut book: crate::library::Book, saved: &crate::store::BookState) {
        self.language.tag = book.metadata.language.clone();
        self.book_path = Some(book.path.clone());
        if book.annotation_id.is_empty() {
            book.annotation_id = book.id.clone();
        }
        // Off, the sidecar isn't even looked at.
        let check = (self.settings.koreader_progress)
            .then(|| crate::koreader::metadata_path(&book.path))
            .flatten()
            .map(|path| crate::annotations::worker::KoreaderCheck { path, state: saved.clone() });
        self.koreader = koreader::Check::new(saved, check.is_some());
        self.finished = saved.finished;
        self.rereading = saved.finished && saved.rereading;
        self.did_not_finish = saved.did_not_finish && !saved.finished;
        self.stats_saved = saved.stats.clone().unwrap_or_default();
        self.persistence.stats_title(crate::stats::Title::of(&book));
        self.annotations.service =
            Some(crate::annotations::worker::Worker::new(self.store.clone(), book, self.worker.waker(), check));
    }
    /// The book after this one in its folder, for the end-of-book sheet;
    /// without it, the sheet looks in the saved library.
    pub fn next_book(&mut self, next: Option<crate::library::Book>) {
        self.next_book = Some(next);
    }
    /// The language saved in the book's state, if any.
    pub fn detected_language(&mut self, detected: Option<DetectedLanguage>) {
        self.language.detected = detected;
    }
    /// The book language for dictionary sets and word forms: a reliable
    /// detection, else the tag.
    fn book_language(&self) -> String {
        self.language.resolve()
    }
    /// Detects the book's language on a background thread; the result
    /// arrives in `on_background` and is saved with the reading state.
    fn start_language_detection(&mut self) {
        let Some(path) = self.book_path.clone() else { return };
        self.language.start(path, self.worker.waker());
    }
    fn receive_language(&mut self) {
        let Some(detected) = self.language.receive() else { return };
        self.persistence.save_language(detected.clone());
        let before = self.book_language();
        self.language.detected = Some(detected);
        // The warm-up (or a lookup) already ran with the tag:
        // warm the detected language's word forms instead.
        if self.book_language() != before && self.dictionary_prepare_at.is_none() && self.dictionary.is_some() {
            let selection = self.dictionary_selection(&self.store.book(&self.id));
            self.dictionary_service().prepare(selection);
        }
    }
    /// Why the book didn't open (a broken file, a password-protected PDF).
    pub fn open_error(&self) -> Option<&str> {
        self.error.as_deref().filter(|_| self.shown.is_none())
    }
    pub fn generation(&self) -> u64 {
        self.cache.generation
    }
    /// The interface font changed and this reader was kept through the
    /// rebuild: its sheets and menus were placed in the old font, so they
    /// close. The page and its layout stay.
    pub fn interface_changed(&mut self) {
        if self.trying_text() {
            self.close_text();
        }
        self.overlay = Overlay::None;
    }
    pub fn receive(&mut self, reply: Reply, cx: &mut EventCx) {
        match reply {
            reply @ Reply::Resolved { generation, preview, revision, .. } if generation == self.cache.generation => {
                let current = if preview {
                    revision == self.annotations.import_id
                } else {
                    revision == self.annotations.revision
                };
                let bookmarked = self.page_bookmarked();
                if current && self.annotations.receive(reply) {
                    if !preview {
                        // Pages painted under another revision are rendered
                        // again only where highlights were or now are; the
                        // others would come back with the same pixels.
                        let annotations = &self.annotations;
                        let stale = |p: &Page| {
                            p.annotation_revision != annotations.painted
                                && (!p.annotations.is_empty()
                                    || !p.painted.is_empty()
                                    || annotations.highlighted(p.number))
                        };
                        self.cache.evict(stale);
                        let shown = self.shown.as_ref().is_some_and(|p| {
                            p.generation == self.cache.generation
                                && self.is_target(p)
                                && p.dark == self.dark
                                && !stale(p)
                        });
                        if !shown && self.cache.get(self.target, self.target_part).is_none() {
                            self.annotations.paint_pending = true;
                            self.request_target();
                        }
                        self.prefetch();
                    }
                    if let Overlay::Highlights(view) = &mut self.overlay {
                        view.refresh_keep(&self.annotations, &self.page_map, cx.theme);
                    }
                    self.redraw_for_annotations(bookmarked, cx);
                }
            }
            Reply::Selection { request, result } if self.highlight_pending == Some(request) => {
                self.highlight_pending = None;
                match result {
                    Ok(Some(found)) if self.hit_shown(request, &found.range.start) => {
                        self.show_hit(request, found.rects);
                        cx.redraw();
                    }
                    // Not on screen yet: keep it for when its page arrives.
                    Ok(Some(found)) if request.generation == self.cache.generation && !self.laying_out => {
                        self.highlight_found = Some((request, found.range.start, found.rects));
                    }
                    Ok(_) => {}
                    Err(message) => log::warn!("search highlight: {message}"),
                }
            }
            Reply::Selection { request, result } => {
                let context = self.selection_context();
                self.selection.receive(request, result, context, &self.worker, cx);
                self.selection_released(cx);
            }
            Reply::Jumped { jump, page } if page.generation == self.cache.generation => {
                if jump == self.jump {
                    self.jump = 0;
                    self.jump_destination = None;
                    self.target = page.number;
                    self.target_part = page.part;
                }
                let dark_ok = page.dark == self.dark;
                let current = page.contrast == self.contrast() && dark_ok;
                if current {
                    self.cache.insert(page.clone(), (self.target, self.target_part));
                }
                if self.is_target(&page) {
                    if dark_ok {
                        self.display(page, cx);
                    } else if let Some(cached) = self.cache.get(self.target, self.target_part) {
                        self.display(cached, cx);
                    }
                    if !current {
                        self.request_target();
                    }
                }
            }
            Reply::Link { request, result } => self.link_arrived(request, result, cx),
            Reply::Image { request, result } => self.image_arrived(request, result, cx),
            Reply::Located { request, found } => self.koreader_located(request, found, cx),
            Reply::Opening { request, result } => {
                let chapter =
                    reader::chapter(&self.toc, request.page).map(|i| self.toc[i].title.clone()).unwrap_or_default();
                let before = self.annotations.bookmarked(request.page);
                if let Some(message) = self.annotations.receive_opening(request, result, self.cache.generation, chapter)
                {
                    cx.toast(message, None);
                }
                if self.annotations.bookmarked(request.page) != before {
                    self.mark_changed();
                }
                cx.redraw();
            }
            Reply::Search { request, result } => {
                if self.search.receive(request, result)
                    && (matches!(self.overlay, Overlay::Search(_)) || self.search_bar.is_some())
                    && (!self.search.running() || self.search_redraw.is_none_or(|t| cx.now >= t))
                {
                    // Bounded e-ink updates while hits stream in; the final reply always shows.
                    self.search_redraw = Some(cx.now + Duration::from_secs(1));
                    cx.redraw();
                }
            }
            Reply::Opened { generation, metadata, toc, page_map, pages, current, part, lost, pdf }
                if generation == self.cache.generation =>
            {
                self.metadata = metadata;
                // Untitled books (common for PDFs) show their file name, as
                // in the library, rather than the bars' "Book".
                if self.metadata.title.trim().is_empty()
                    && let Some(path) = &self.book_path
                {
                    self.metadata.title = file_title(path);
                }
                self.toc = toc;
                self.page_map = page_map;
                self.pages = pages.max(1);
                self.pdf = pdf;
                // The crop computed on first open, or a view the book thread
                // corrected: saved in order with positions.
                if let Some(view) = &self.pdf
                    && self.saved_pdf.as_ref() != Some(view)
                {
                    self.saved_pdf = Some(view.clone());
                    self.persistence.save_pdf_view(view.clone());
                }
                // Not lost progress: a KOReader position that doesn't fit.
                if lost && generation == self.bars.opened && self.koreader.saved_from_koreader() {
                    cx.toast(koreader::LOST, None);
                }
                self.koreader_locate();
                self.annotations.resolve(generation, &self.worker);
                self.target = current.min(self.pages - 1);
                self.target_part = part;
                if matches!(self.overlay, Overlay::Contents(_)) {
                    self.overlay = Overlay::Contents(Box::new(Contents::new(
                        cx.theme,
                        self.screen,
                        &self.toc,
                        self.target,
                        self.pages,
                    )));
                    cx.redraw();
                } else if matches!(self.overlay, Overlay::Menu(_)) {
                    cx.redraw();
                }
            }
            Reply::TextMap { generation, map } if generation == self.bars.opened => {
                self.bars.text = Some(map);
                // Time left and ticks can now show; the first page is often up already.
                let layout = &self.settings.page_layout;
                let uses = |bar: &crate::page_layout::Bar| {
                    bar.on
                        && bar.slots.iter().flatten().any(|i| {
                            matches!(
                                i,
                                crate::page_layout::BarItem::TimeLeftChapter
                                    | crate::page_layout::BarItem::TimeLeftBook
                            )
                        })
                };
                let time_left = self.bars.speed.value().is_some() && (uses(&layout.top) || uses(&layout.bottom));
                if self.shown.is_some() && (time_left || layout.progress != crate::page_layout::ProgressLine::Off) {
                    cx.redraw();
                }
            }
            // Drawn before a contrast or polarity change: only the page wanted now is drawn again.
            Reply::Page(page)
                if page.generation == self.cache.generation
                    && (page.contrast != self.contrast() || page.dark != self.dark) =>
            {
                if self.is_target(&page)
                    && !self.pending_turn
                    && self.cache.get(self.target, self.target_part).is_none()
                    && self.cache.request(page.number, page.part)
                {
                    self.worker.send(Command::Page {
                        generation: page.generation,
                        number: page.number,
                        part: page.part,
                        dark: self.dark,
                    });
                }
            }
            Reply::Page(page)
                if page.generation == self.cache.generation
                    && (self.annotations.service.is_none()
                        || self.annotations.resolving
                        || page.annotation_revision == self.annotations.painted) =>
            {
                self.cache.insert(page.clone(), (self.target, self.target_part));
                if self.is_target(&page) && !self.pending_turn {
                    self.annotations.paint_pending = false;
                    self.display(page, cx);
                }
            }
            // Painted under a resolution since replaced: asked for again if
            // wanted now, and never left in `requested`.
            Reply::Page(page) if page.generation == self.cache.generation => {
                self.cache.failed(page.number);
                if page.number == self.target && !self.pending_turn && self.cache.request(page.number, page.part) {
                    self.worker.send(Command::Page {
                        generation: page.generation,
                        number: page.number,
                        part: page.part,
                        dark: self.dark,
                    });
                }
            }
            Reply::PageFailed { generation, number, message } if generation == self.cache.generation => {
                self.cache.failed(number);
                log::error!("page {}: {message}", number + 1);
                // A speculative failure must not abandon another pending turn.
                if number == self.target {
                    self.target_shown();
                    self.turn_pending = false;
                    self.pending_turn = false;
                    // Over a page still shown, the toast is enough: reading goes on.
                    if self.shown.is_none() {
                        self.error = Some(message.clone());
                    }
                    self.report_error(message, cx);
                }
            }
            Reply::Preview(page) if page.generation == self.cache.generation && self.trying => {
                self.show_preview(page, cx);
            }
            Reply::Error { generation, message } if generation == 0 || generation == self.cache.generation => {
                log::error!("{message}");
                self.koreader.abandon();
                self.error = Some(message.clone());
                // A failed layout drops the resolution it would have started.
                self.annotations.resolving = false;
                self.opening_notice_at = None;
                self.laying_out = false;
                self.layout_at = None;
                self.layout_landed();
                self.pending_position = None;
                self.jump = 0;
                self.jump_destination = None;
                self.turn_pending = false;
                self.pending_turn = false;
                self.target_shown();
                if self.shown.is_none() {
                    cx.refresh(self.screen, RefreshMode::Ui);
                }
                self.report_error(message, cx);
            }
            _ => {}
        }
    }
    /// A toast over the page; without one, `draw` shows the error itself.
    fn report_error(&self, message: String, cx: &mut EventCx) {
        if self.shown.is_some() {
            cx.toast(message, None);
        } else {
            cx.redraw();
        }
    }

    fn dictionary_service(&mut self) -> &Rc<crate::dictionary::worker::Worker> {
        self.dictionary.get_or_insert_with(|| {
            Rc::new(crate::dictionary::worker::Worker::new(self.store.clone(), self.worker.waker()))
        })
    }
    /// The book's dictionary set choice and language, for lookups and the
    /// warm-up.
    fn dictionary_selection(&self, state: &crate::store::BookState) -> crate::dictionary::sets::Selection {
        crate::dictionary::sets::Selection { book_set: state.dictionary_set.clone(), language: self.book_language() }
    }
    /// Saves something chosen in the lookup card with the book.
    fn save_choice(&mut self, choose: impl FnOnce(&mut crate::store::BookState)) -> anyhow::Result<()> {
        self.flush_position()?;
        let mut state = self.store.book_to_edit(&self.id)?;
        choose(&mut state);
        self.store.save_book(&self.id, &state)
    }
    /// The overlay drawn over the selection, which hides the handles of lines
    /// under it.
    fn handle_cover(&self, t: &Theme) -> Option<Rect> {
        match &self.overlay {
            Overlay::Lookup(lookup) => Some(lookup.rect(t)),
            Overlay::SelectionActions(bar) => Some(bar.bounds(t)),
            _ => None,
        }
    }

    /// Where the selection is on the page: the box around its rectangles.
    fn selected_rect(&self) -> Option<Rect> {
        self.selection.selected.as_ref().and_then(|s| s.rects.iter().copied().reduce(|a, b| a.union(&b)))
    }
    /// What the lookup card's online tabs look things up in.
    fn online_languages(&self, state: &crate::store::BookState, settings: &Settings) -> Languages {
        use crate::online::{translate, wikipedia::Edition};
        let chosen = state.wikipedia_language.as_deref();
        let language = self.book_language();
        let book = Edition::for_language(&language);
        let wikipedia = chosen.and_then(Edition::for_language).or(book);
        Languages {
            wikipedia: wikipedia.unwrap_or(Edition::ENGLISH),
            book,
            source: None,
            target: settings.translate_language.as_deref().and_then(translate::language),
            written: translate::language(&language),
            provider: settings.translate_provider,
            deepl_api_key: settings.deepl_api_key.clone(),
        }
    }
    pub(super) fn lookup(&mut self, query: &str, tab: Tab, cx: &mut EventCx) {
        self.dictionary_prepare_at = None;
        let service = self.dictionary_service().clone();
        let settings = self.store.settings();
        // Without the word, the card takes its place at the bottom.
        let word = if settings.dictionary_at_bottom { None } else { self.selected_rect() };
        let state = self.store.book(&self.id);
        let selection = self.dictionary_selection(&state);
        let languages = self.online_languages(&state, &settings);
        let tabs = Tabs::new(tab, self.store.online(), self.worker.waker(), languages);
        let offer = self.store.updates().offer("wordforms-ru");
        let mut lookup = Lookup::new(query, service, cx.theme, self.screen, word, selection, tabs)
            .with_keyboard_layouts(&settings.keyboard_layouts, cx.theme)
            .with_forms_offer(offer, cx.theme);
        if settings.dictionary_expanded {
            lookup = lookup.expanded(cx.theme);
        }
        self.overlay = Overlay::Lookup(Box::new(lookup));
        cx.redraw();
    }
    fn selection_released(&mut self, cx: &mut EventCx) {
        if let Some(text) = self.selection.take_released() {
            if self.selection.extending {
                return;
            }
            if text.split_whitespace().count() == 1 && text.trim().chars().count() <= LONGEST_WORD {
                self.lookup(&text, Tab::Dictionary, cx);
            } else {
                self.open_passage_actions(cx);
            }
        }
    }
    /// The floating bar beside the selected passage; centred when its
    /// rectangles are unknown.
    fn open_passage_actions(&mut self, cx: &mut EventCx) {
        let passage = self.selected_rect().unwrap_or_else(|| Rect::centered(self.screen.center(), 0, 0));
        let text = self.selection.selected.as_ref().map_or("", |s| s.text.as_str());
        let bar = SelectionActions::new(cx.theme, self.screen, passage, text);
        self.overlay = Overlay::SelectionActions(Box::new(bar));
        cx.redraw();
    }
    fn display(&mut self, page: Arc<Page>, cx: &mut EventCx) {
        let layout_changed = self.laying_out;
        // The full layout after closing the Text sheet: usually the same
        // pixels as the preview on screen, which then stays without a flash.
        let finalized = layout_changed && self.finalizing;
        let unchanged = finalized && self.shown.as_ref().is_some_and(|shown| same_pixels(shown, &page));
        let queued = if finalized { self.pending_step.take() } else { None };
        let different = self
            .shown
            .as_ref()
            .is_none_or(|p| p.generation != page.generation || (p.number, p.part) != (page.number, page.part));
        if !different {
            // A jump to the page already shown: it has arrived.
            if page.number == self.target {
                self.turn_pending = false;
                self.bars.stepping = false;
                // Drawn again (a polarity change, say): the engine works again.
                if self.error.take().is_some() {
                    cx.redraw();
                }
            }
            if let Some(shown) = &self.shown
                && (shown.annotation_revision != page.annotation_revision
                    || shown.contrast != page.contrast
                    || shown.dark != page.dark)
            {
                let polarity_changed = shown.dark != page.dark;
                // Rendered again after a resolution: without highlights on
                // either version, the pixels are the same.
                let unmarked = |p: &Page| p.annotations.is_empty() && p.painted.is_empty();
                let same = !polarity_changed && shown.contrast == page.contrast && unmarked(shown) && unmarked(&page);
                self.shown = Some(page);
                if !same {
                    cx.redraw();
                }
                if polarity_changed {
                    self.prefetch();
                }
            }
            return;
        }
        self.laying_out = false;
        self.opening_notice_at = None;
        if layout_changed {
            // The latest layout asked for, in full.
            self.trying = false;
            self.bars.pages_stale = false;
            self.layout_landed();
        }
        let turn = match self.shown.as_deref() {
            Some(p) if std::mem::take(&mut self.bars.stepping) && !layout_changed => {
                let last = p.part + 1 >= p.parts;
                if (page.number, page.part) == (p.number, p.part + 1)
                    || page.number == p.number + 1 && page.part == 0 && last
                {
                    Turn::Forward
                } else if page.number == p.number && page.part + 1 == p.part
                    || page.number + 1 == p.number && page.part + 1 >= page.parts && p.part == 0
                {
                    Turn::Back
                } else {
                    Turn::Jump
                }
            }
            _ => Turn::Jump,
        };
        self.stats_turn = turn;
        if turn == Turn::Forward {
            self.turned_forward_onto(&page);
        }
        if let Some(sample) = self.bars.sampler.shown(cx.now, page.offset, turn) {
            self.bars.speed.add(sample);
            self.bars.global_speed.add(sample);
            self.bars.unsaved_seed = true;
        }
        self.bars.stepping = false;
        self.bars.live_due = true;
        if !self.selection.extending {
            self.selection.clear();
        }
        self.highlight = None;
        if !self.trying_text() {
            self.anchor = page.position.clone();
        }
        if let Some((request, _, rects)) = self.highlight_found.take_if(|(r, at, _)| {
            page.generation == r.generation
                && page.number == r.page
                && (self.pdf.is_none() || pdf::parse_position(at).is_some_and(|(_, part)| part == page.part))
        }) && self.layout_at.is_none()
        {
            self.show_hit(request, rects);
        }
        self.koreader.shown(page.generation, page.number);
        if page.number == self.target {
            // A last part asked for is now known.
            self.target_part = page.part;
        }
        self.shown = Some(page.clone());
        if self.selection.extending
            && let Some(context) = self.selection_context()
        {
            self.selection.page(context, &self.worker);
        }
        self.save_pending = true;
        self.error = None;
        // Each part of a PDF page is a turn of its own; its chapter starts
        // on the first part.
        let chapter_start = page.part == 0 && self.toc.iter().any(|c| c.level <= 2 && c.page == page.number);
        let mode = if unchanged {
            // Only the bars change: `FrameDiff` finds them.
            None
        } else if finalized && page.images || layout_changed && !finalized && !self.trying_text() {
            Some(RefreshMode::Full)
        } else if layout_changed {
            // Trying text settings, and the layout after: calm, no flash.
            Some(RefreshMode::Ui)
        } else if self.turn_pending {
            self.turned = true;
            Some(self.refresh.turn(page.images, chapter_start, cx.dark, cx.now))
        } else {
            Some(RefreshMode::Ui)
        };
        self.turn_pending = false;
        match mode {
            Some(mode) => cx.refresh(self.screen, mode),
            None => cx.redraw(),
        }
        self.prefetch();
        if let Overlay::Menu(menu) = &mut self.overlay {
            menu.progress.value = page.number as f32;
            menu.progress.max = self.pages.saturating_sub(1) as f32;
        }
        if layout_changed && let Some(position) = self.pending_position.take() {
            self.jump_position(None, position, cx);
        }
        if let Some(step) = queued {
            self.step(step, cx);
        }
    }
    /// A preview of tried text settings, in partial layout at the pinned
    /// anchor. It is no place to save or read ahead from: the full layout
    /// that follows closing the sheet is.
    fn show_preview(&mut self, page: Arc<Page>, cx: &mut EventCx) {
        self.laying_out = false;
        self.layout_landed();
        self.bars.pages_stale = true;
        self.error = None;
        self.shown = Some(page);
        cx.refresh(self.screen, RefreshMode::Ui);
    }
    /// The layout under way has replied: no "Laying out…" is due for it.
    fn layout_landed(&mut self) {
        self.finalizing = false;
        self.pending_step = None;
        self.notice_at = None;
        self.notice_shown = false;
    }
    /// The Text sheet or Font list is open: text settings are being tried.
    fn trying_text(&self) -> bool {
        matches!(self.overlay, Overlay::Text(_) | Overlay::Fonts(_))
    }
    /// Whether `draw` shows "Laying out…".
    fn layout_notice(&self) -> bool {
        if self.finalizing {
            self.pending_step.is_some()
        } else if self.trying_text() {
            self.notice_shown
        } else {
            self.laying_out || self.layout_at.is_some()
        }
    }
    /// Sends the layout for the current settings at the anchor.
    fn send_layout(&mut self, preview: bool) {
        self.layout_at = None;
        self.laying_out = true;
        self.finalizing = false;
        self.pending_step = None;
        self.worker.send(Command::Layout {
            generation: self.cache.generation,
            typography: self.settings.typography.clone(),
            page: self.settings.page_layout.clone(),
            position: self.anchor.clone(),
            pdf: self.pdf.clone(),
            preview,
        });
        // Hit pages belong to a layout: re-run the query for the new one. A
        // search would end a preview with a full layout, so it waits for one.
        if !preview {
            self.search.refresh_after_layout(self.cache.generation, &self.worker);
        }
    }
    /// Closes the Text sheet or Font list onto the page on screen. After
    /// settings were tried, the book is laid out in full at once, silently.
    fn close_text(&mut self) {
        self.overlay = Overlay::None;
        if !self.trying && self.layout_at.is_none() {
            return;
        }
        self.trying = false;
        // Previews of the old generation that land late are dropped.
        self.cache.reset(self.cache.generation + 1);
        self.send_layout(false);
        self.finalizing = true;
    }
    fn prefetch(&mut self) {
        self.cache.retain_neighbours((self.target, self.target_part));
        // Forward first: it is the common direction.
        for (number, part) in [self.neighbour(true), self.neighbour(false)].into_iter().flatten() {
            if self.cache.request(number, part) {
                self.worker.send(Command::Page { generation: self.cache.generation, number, part, dark: self.dark });
            }
        }
    }
    /// The page and part one turn forward or back from the target: the
    /// next part of a PDF page, else the next page (onto its last part going
    /// back). A page whose parts aren't known yet turns as a whole.
    fn neighbour(&self, forward: bool) -> Option<(usize, usize)> {
        let (page, part) = (self.target, self.cache.resolve(self.target, self.target_part));
        let parts = self.cache.parts(page);
        if forward {
            match parts {
                Some(parts) if part + 1 < parts => Some((page, part + 1)),
                _ => (page + 1 < self.pages).then_some((page + 1, 0)),
            }
        } else if part > 0 && part != LAST_PART {
            Some((page, part - 1))
        } else {
            let last = if self.pdf.is_some() { LAST_PART } else { 0 };
            page.checked_sub(1).map(|p| (p, last))
        }
    }
    /// Whether `p` is the page and part the reader wants on screen.
    fn is_target(&self, p: &Page) -> bool {
        reader::shows(p, self.target, self.target_part)
    }
    /// The target goes back to the page on screen.
    fn target_shown(&mut self) {
        (self.target, self.target_part) = self.shown.as_ref().map_or((0, 0), |p| (p.number, p.part));
    }
    /// Asks for the target page unless it is cached or on its way.
    fn request_target(&mut self) {
        if self.cache.request(self.target, self.target_part) {
            self.worker.send(Command::Page {
                generation: self.cache.generation,
                number: self.target,
                part: self.target_part,
                dark: self.dark,
            });
        }
    }
    /// A page turn: one part or page back, or forward, or past the last
    /// page, which opens the end-of-book sheet.
    fn step(&mut self, step: isize, cx: &mut EventCx) {
        if self.finalizing {
            // Pages are known once the layout lands; "Laying out…" shows until then.
            if self.pending_step.replace(step.signum()).is_none() {
                cx.redraw();
            }
            return;
        }
        if step > 0 && self.at_end() {
            self.open_end(cx);
        } else if let Some((page, part)) = self.neighbour(step > 0) {
            self.go_to_part(page, part, true, cx);
        }
    }
    /// The last page is on screen, laid out, with no turn under way.
    fn at_end(&self) -> bool {
        !self.laying_out
            && self.layout_at.is_none()
            && !self.pending_turn
            && self.pages > 0
            && self.target + 1 == self.pages
            && self
                .shown
                .as_ref()
                .is_some_and(|p| p.generation == self.cache.generation && self.is_target(p) && p.part + 1 >= p.parts)
    }
    /// A forward page turn showed `page`. Onto the last part of the last
    /// page it marks the book finished (like `at_end`); the session's first
    /// one elsewhere in a finished book starts a re-read, and in a did-not-finish
    /// book resumes it. Jumps never come here.
    fn turned_forward_onto(&mut self, page: &Page) {
        let first = !std::mem::replace(&mut self.turned_forward, true);
        if page.number + 1 >= self.pages && page.part + 1 >= page.parts {
            self.mark_finished();
        } else if first && self.finished && !self.rereading {
            self.rereading = true;
            self.persistence.status(Status::Rereading);
        } else if first && self.did_not_finish {
            self.did_not_finish = false;
            self.persistence.status(Status::Resumed(crate::update::unix_now()));
        }
    }
    /// Marks the book finished through the position writer, unless it
    /// already is (and isn't being re-read).
    fn mark_finished(&mut self) {
        if self.finished && !self.rereading {
            return;
        }
        self.finished = true;
        self.rereading = false;
        self.did_not_finish = false;
        self.persistence.status(Status::Finished(crate::update::unix_now()));
    }
    fn open_end(&mut self, cx: &mut EventCx) {
        self.mark_finished();
        let next = self.next_book.get_or_insert_with(|| {
            let path = self.book_path.as_ref()?;
            crate::document::prelayout::next_in_folder(&self.store.library(), path).cloned()
        });
        let next_title = next.as_ref().map(book_title);
        let title = if self.metadata.title.is_empty() {
            self.book_path.as_deref().map(file_title).unwrap_or_default()
        } else {
            self.metadata.title.clone()
        };
        // The sheet covers the page: its dwell ends now and counts.
        self.stats.pause(Moment::now());
        let read = end::read_line(&self.stats_saved.with(&self.stats.sittings()));
        self.overlay =
            Overlay::End(Box::new(EndSheet::new(cx.theme, self.screen, &title, read, next_title.as_deref())));
        cx.redraw();
    }
    /// What to show after this reader closed: Home, the Library or the next
    /// book. Asked once, by the screen that opened the book.
    pub fn take_leave(&mut self) -> Leave {
        std::mem::take(&mut self.leave)
    }
    /// Closes the book for `leave`, unless saving fails.
    fn leave_book(&mut self, leave: Leave, cx: &mut EventCx) -> Action {
        match self.close() {
            Ok(()) => {
                self.leave = leave;
                Action::Pop
            }
            Err(e) => {
                cx.toast(e.to_string(), None);
                Action::None
            }
        }
    }
    fn go(&mut self, page: usize, cx: &mut EventCx) {
        self.go_to(page, true, cx);
    }
    /// `stepping`: a page turn rather than a jump (the progress slider), for
    /// reading speed and the end of the book.
    fn go_to(&mut self, page: usize, stepping: bool, cx: &mut EventCx) {
        self.go_to_part(page, 0, stepping, cx);
    }
    /// `go_to` a part of a PDF page (`LAST_PART` for its last).
    fn go_to_part(&mut self, page: usize, part: usize, stepping: bool, cx: &mut EventCx) {
        if self.laying_out || self.layout_at.is_some() || self.pages == 0 {
            return;
        }
        let page = page.min(self.pages - 1);
        if (self.target, self.target_part) == (page, part) {
            return;
        }
        self.back = None;
        self.jump = 0;
        self.jump_destination = None;
        self.target = page;
        self.target_part = part;
        self.turn_pending = true;
        self.bars.stepping = stepping;
        if self.batching {
            // Wait until the queued input batch finishes so rapid taps skip
            // intermediate pages rather than drawing or requesting them.
            self.pending_turn = true;
            return;
        }
        self.commit_turn(cx);
    }
    fn commit_turn(&mut self, cx: &mut EventCx) {
        if !std::mem::take(&mut self.pending_turn) && self.batching {
            return;
        }
        if self.laying_out || self.layout_at.is_some() || self.pages == 0 {
            return;
        }
        if self.shown.as_ref().is_some_and(|p| self.is_target(p) && p.dark == self.dark) {
            self.turn_pending = false;
            self.bars.stepping = false;
            return;
        }
        if let Some(p) = self.cache.get(self.target, self.target_part) {
            self.display(p, cx);
        } else {
            self.request_target();
        }
    }
    /// `page` is the position's page in the current layout, when known.
    fn jump_position(&mut self, page: Option<usize>, position: Position, cx: &mut EventCx) -> bool {
        self.pending_turn = false;
        if self.laying_out || self.layout_at.is_some() {
            // Page numbers will change. Keep only the stable text destination;
            // the latest choice wins after the new layout's first page arrives.
            self.pending_position = Some(position);
            self.jump = 0;
            self.jump_destination = None;
            return true;
        }
        self.pending_position = None;
        self.turn_pending = true;
        self.bars.stepping = false;
        // A PDF position names its part too.
        let part = pdf::parse_position(&position).filter(|_| self.pdf.is_some()).map_or(0, |(_, part)| part);
        if let Some(p) = page.map(|p| p.min(self.pages.saturating_sub(1))).and_then(|p| self.cache.get(p, part)) {
            self.jump = 0;
            self.jump_destination = None;
            self.target = p.number;
            self.target_part = p.part;
            self.display(p, cx);
        } else {
            self.next_jump += 1;
            self.jump = self.next_jump;
            if let Some(page) = page {
                self.target = page.min(self.pages.saturating_sub(1));
                self.target_part = part;
            }
            self.jump_destination = Some(position.clone());
            self.worker.send(Command::Position { generation: self.cache.generation, position, jump: self.jump });
        }
        true
    }
    /// The displayed page, as a place to come back to.
    fn here(&self) -> Option<Origin> {
        self.shown.as_ref().map(|p| Origin { position: p.position.clone(), page: p.number, generation: p.generation })
    }
    /// A jump that offers the way back to where the reader was.
    fn jump_away(&mut self, page: Option<usize>, position: Position, cx: &mut EventCx) {
        let origin = self.back.take().or_else(|| self.here());
        self.jump_position(page, position, cx);
        self.back = origin;
    }
    /// Asks the book thread where the link under `p` leads: the nearest link
    /// text within `slop` pixels on the displayed page. False when there is
    /// none, so the tap turns the page as usual.
    fn follow_link(&mut self, p: crate::geom::Point, slop: i32) -> bool {
        if self.laying_out || self.layout_at.is_some() {
            return false;
        }
        let Some(page) = self.shown.as_ref().filter(|page| page.generation == self.cache.generation) else {
            return false;
        };
        let distance = |r: &Rect| {
            let dx = i64::from((r.x - p.x).max(p.x - (r.right() - 1)).max(0));
            let dy = i64::from((r.y - p.y).max(p.y - (r.bottom() - 1)).max(0));
            dx * dx + dy * dy
        };
        let slop = i64::from(slop);
        let Some(&(link, rect)) =
            page.links.iter().filter(|(_, r)| distance(r) <= slop * slop).min_by_key(|(_, r)| distance(r))
        else {
            return false;
        };
        self.next_link += 1;
        let request = LinkRequest { generation: page.generation, page: page.number, link, id: self.next_link };
        self.link_pending = Some((request, rect));
        self.worker.send(Command::Link(request));
        true
    }
    /// A footnote opens over the page it's marked on; any other link jumps,
    /// with the way back offered. Only for the tap still waiting, while its
    /// page is shown with nothing over it.
    fn link_arrived(&mut self, request: LinkRequest, result: Result<Option<Link>, String>, cx: &mut EventCx) {
        let Some((_, marker)) = self.link_pending.take_if(|(pending, _)| *pending == request) else { return };
        let shown = self.shown.as_ref().is_some_and(|p| p.generation == request.generation && p.number == request.page);
        if !shown || !matches!(self.overlay, Overlay::None) || self.selection.selected.is_some() {
            return;
        }
        match result {
            Ok(Some(Link { target, note: Some(note) })) => {
                self.overlay = Overlay::Footnote(Box::new(Footnote::new(&note, target, cx.theme, self.screen, marker)));
                cx.redraw();
            }
            Ok(Some(link)) => self.jump_away(None, link.target, cx),
            Ok(None) => {}
            Err(message) => log::warn!("link: {message}"),
        }
    }
    /// Asks the book thread for the picture held at `p` on the displayed
    /// page. Only pictures at least 8 mm across or down count: smaller ones
    /// are inline icons and letters, which a hold selects like text. False
    /// when there is none.
    fn hold_image(&mut self, p: crate::geom::Point, t: &Theme) -> bool {
        if self.laying_out || self.layout_at.is_some() {
            return false;
        }
        let Some(page) = self.shown.as_ref().filter(|page| page.generation == self.cache.generation) else {
            return false;
        };
        let min = t.mm(8.0);
        let Some(image) = (page.image_rects.iter().enumerate())
            .filter(|(_, r)| (r.w >= min || r.h >= min) && r.contains(p))
            .min_by_key(|(_, r)| i64::from(r.w) * i64::from(r.h))
            .map(|(i, _)| i)
        else {
            return false;
        };
        self.next_image += 1;
        let request = ImageRequest { generation: page.generation, page: page.number, image, id: self.next_image };
        self.image_pending = Some(request);
        self.worker.send(Command::Image(request));
        true
    }
    /// The held picture opens full screen, while its page is still shown
    /// with nothing over it.
    fn image_arrived(
        &mut self,
        request: ImageRequest,
        result: Result<crate::document::ViewerImage, String>,
        cx: &mut EventCx,
    ) {
        if self.image_pending.take_if(|pending| *pending == request).is_none() {
            return;
        }
        let shown = self.shown.as_ref().is_some_and(|p| p.generation == request.generation && p.number == request.page);
        if !shown || !matches!(self.overlay, Overlay::None) || self.selection.selected.is_some() {
            return;
        }
        match result {
            Ok(image) => {
                self.bars.sampler.reset();
                self.overlay = Overlay::ImageViewer(Box::new(ImageViewer::new(image, self.screen, cx.theme)));
                cx.refresh(self.screen, RefreshMode::Clean);
            }
            Err(message) => {
                log::warn!("image: {message}");
                cx.toast("Couldn’t open this picture", None);
            }
        }
    }
    /// The back pill shows on the page a jump arrived at, over the bare page.
    fn back_visible(&self) -> bool {
        matches!(self.overlay, Overlay::None)
            && !self.selection.extending
            && self.selection.selected.is_none()
            && self.search_bar.is_none()
            && !self.laying_out
            && self.layout_at.is_none()
            && self.back.as_ref().is_some_and(|o| {
                self.shown.as_ref().is_some_and(|p| p.generation != o.generation || p.number != o.page)
            })
    }
    fn back_label(&self) -> String {
        let Some(origin) = &self.back else { return String::new() };
        if origin.generation != self.cache.generation {
            // Page numbers changed with the layout; the place itself didn't.
            return "Back to where you were".into();
        }
        let mut label = format!("Back to p. {}", origin.page + 1);
        if let Some(i) = reader::chapter(&self.toc, origin.page) {
            label.push_str(" · ");
            label.push_str(&self.toc[i].title);
        }
        label
    }
    fn go_back(&mut self, cx: &mut EventCx) {
        let Some(origin) = self.back.take() else { return };
        let page = (origin.generation == self.cache.generation).then_some(origin.page);
        self.jump_position(page, origin.position, cx);
        cx.redraw();
    }
    /// The I/O thread's KOReader check arrived.
    fn koreader_checked(
        &mut self,
        result: Result<Option<(crate::koreader::OnOpen, crate::koreader::Progress)>, String>,
    ) {
        if let Some(seen) = self.koreader.checked(result) {
            self.persistence.save_seen(seen);
        }
        self.koreader_locate();
    }
    /// Asks the book thread for a found position's page, once the book is
    /// open. Only in the layout it opened with: after a relayout the check
    /// is dropped, and the next open asks again.
    fn koreader_locate(&mut self) {
        if self.cache.generation != self.bars.opened {
            self.koreader.abandon();
        } else if self.pages > 0
            && let Some((request, position)) = self.koreader.locate(self.cache.generation)
        {
            self.worker.send(Command::Locate { request, position });
        }
    }
    fn koreader_located(&mut self, request: LocateRequest, found: Option<(usize, u32)>, cx: &mut EventCx) {
        // The page on screen, unless a turn is under way.
        let here = (self.shown.as_ref())
            .filter(|p| self.is_target(p) && !self.pending_turn && !self.turn_pending)
            .map(|p| (p.generation, p.number));
        match self.koreader.located(request, found, here, self.cache.generation) {
            koreader::Located::Ignore => {}
            koreader::Located::Record(seen) => self.persistence.save_seen(seen),
            koreader::Located::Offer { progress, page, page_progress, here } => {
                let t = cx.theme;
                let percent = reader::bars::book_percent(page, self.pages, page_progress);
                let now = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .ok()
                    .and_then(|d| crate::clock::LocalDateTime::at(d.as_secs()));
                let font_px = self.settings.typography.font_px(t.dpi);
                let geometry = self.settings.page_layout.geometry(self.screen.w, self.screen.h, t.dpi, font_px);
                // Above the bottom bar, or over the bottom margin.
                let bottom = geometry.bottom_bar.map_or(self.screen.bottom() - t.mm(3.0), |b| b.y - t.mm(1.5));
                let area = Rect { h: bottom - self.screen.y, ..self.screen };
                let card = koreader::Card::new(progress, page, percent, here, now, t, area);
                log::info!("KOReader position offered: p. {} of {}", page + 1, self.pages);
                self.koreader.show(card);
                cx.redraw();
            }
        }
    }
    /// The KOReader card shows over the page it was offered on, with
    /// nothing else over it.
    fn koreader_card_visible(&self) -> bool {
        let Some(card) = self.koreader.card() else { return false };
        matches!(self.overlay, Overlay::None)
            && self.selection.selected.is_none()
            && !self.selection.extending
            && self.search_bar.is_none()
            && !self.laying_out
            && self.layout_at.is_none()
            && self.shown.as_ref().is_some_and(|p| (p.generation, p.number) == card.here)
    }
    /// Closes the KOReader card: *Go there* jumps, with the way back
    /// offered; anything else is *Stay here*. Either way the position is
    /// recorded as dealt with.
    fn koreader_answer(&mut self, answer: koreader::Answer, cx: Option<&mut EventCx>) {
        let Some(card) = self.koreader.take_card() else { return };
        self.persistence.save_seen(card.progress.seen());
        let Some(cx) = cx else { return };
        if answer == koreader::Answer::Go {
            let page = (card.here.0 == self.cache.generation).then_some(card.page);
            self.jump_away(page, card.progress.position, cx);
        }
        cx.redraw();
    }
    fn open_search(&mut self, prefill: Option<&str>, cx: &mut EventCx) {
        let generation = self.cache.generation;
        let query = prefill.map(|q| q.split_whitespace().collect::<Vec<_>>().join(" ")).unwrap_or_default();
        if !query.is_empty() && query != self.search.query {
            self.search_redraw = None;
            self.search.start(&query, generation, &self.worker);
        } else {
            self.search.refresh(generation, &self.worker);
        }
        self.selection.clear();
        let mut view = SearchView::new(
            cx.theme,
            self.screen,
            &self.search,
            self.search.query.is_empty(),
            &self.store.settings().keyboard_layouts,
        );
        view.reveal(&mut self.search);
        self.overlay = Overlay::Search(Box::new(view));
        cx.redraw();
    }
    /// Opens hit `index`; `unfold` shows the bar open (from Results)
    /// rather than keeping its folded state (stepping from the bar).
    fn open_hit(&mut self, index: usize, unfold: bool, cx: &mut EventCx) {
        let Some(hit) = self.search.hits.get(index).cloned() else { return };
        let Some(shown) = self.shown.clone() else { return };
        // During a relayout the page numbers are about to change: queue the
        // hit's stable text position, like any other jump.
        let relayout = self.laying_out || self.layout_at.is_some();
        if !relayout && self.search.stale(self.cache.generation) {
            return;
        }
        self.search.origin.get_or_insert_with(|| Origin {
            position: shown.position.clone(),
            page: shown.number,
            generation: shown.generation,
        });
        self.search.current = Some(index);
        // The search bar's Return is the way back from hits.
        self.back = None;
        self.overlay = Overlay::None;
        let bar = self.search_bar.get_or_insert_with(|| SearchBar::new(cx.theme, self.screen));
        if unfold {
            bar.set_folded(false);
        }
        self.highlight = None;
        self.highlight_found = None;
        if self.jump_position(Some(hit.page), hit.range.start.clone(), cx) && !relayout {
            self.next_highlight += 1;
            let request = SelectionRequest {
                generation: self.cache.generation,
                page: hit.page,
                id: HIGHLIGHT_ID | self.next_highlight,
            };
            self.highlight_pending = Some(request);
            let query = if self.pdf.is_some() {
                SelectionQuery::Boxes { at: hit.range.start.clone(), boxes: hit.boxes.clone() }
            } else {
                SelectionQuery::Range(hit.range.clone())
            };
            self.worker.send(Command::Select { request, query });
        }
        cx.redraw();
    }
    /// Highlights a search hit on the displayed page.
    fn show_hit(&mut self, request: SelectionRequest, rects: Vec<Rect>) {
        self.highlight = Some((request, rects));
    }
    /// The highlight of a search hit for `request` fits the displayed page
    /// in the current layout (and, in a PDF, the part `at` names).
    fn hit_shown(&self, request: SelectionRequest, at: &Position) -> bool {
        if self.laying_out || self.layout_at.is_some() {
            return false;
        }
        self.shown.as_ref().is_some_and(|p| {
            (p.generation, p.number) == (self.cache.generation, request.page)
                && p.generation == request.generation
                && (self.pdf.is_none() || pdf::parse_position(at).is_some_and(|(_, part)| part == p.part))
        })
    }
    fn return_to_origin(&mut self, cx: &mut EventCx) {
        let Some(origin) = self.search.origin.clone() else { return };
        let page = (origin.generation == self.cache.generation).then_some(origin.page);
        if self.jump_position(page, origin.position, cx) {
            self.search.origin = None;
            self.search_bar = None;
            self.highlight = None;
            self.highlight_pending = None;
            self.highlight_found = None;
            self.overlay = Overlay::None;
        }
        cx.redraw();
    }
    fn on_bar(&mut self, event: BarEvent, cx: &mut EventCx) {
        // After a relayout the old hits are useless, so restart first; during
        // the layout debounce the book thread would drop that, so on_tick
        // restarts it once Layout is queued and a hit opened meanwhile goes by
        // its text position. After a sleep interruption the hits are still
        // valid: step through them, then restart the search so it streams the
        // rest. Closing the bar or returning never restarts it.
        let restart = matches!(event, BarEvent::Previous | BarEvent::Next) && self.layout_at.is_none();
        let stale = self.search.stale(self.cache.generation);
        if restart && stale {
            self.search.refresh(self.cache.generation, &self.worker);
        }
        let current = self.search.current.unwrap_or(0);
        match event {
            BarEvent::Previous if current > 0 => self.open_hit(current - 1, false, cx),
            BarEvent::Next => self.open_hit(current + 1, false, cx),
            BarEvent::Previous => {}
            BarEvent::Results => self.open_search(None, cx),
            BarEvent::Return => self.return_to_origin(cx),
            BarEvent::Close => {
                self.search.origin = None;
                self.search_bar = None;
                self.highlight = None;
                self.highlight_pending = None;
                self.highlight_found = None;
            }
            BarEvent::Fold | BarEvent::Unfold => {
                if let Some(bar) = &mut self.search_bar {
                    bar.set_folded(matches!(event, BarEvent::Fold));
                }
            }
        }
        if restart && !stale {
            self.search.refresh(self.cache.generation, &self.worker);
        }
    }
    fn on_search(&mut self, event: SearchEvent, cx: &mut EventCx) {
        match event {
            SearchEvent::Close => self.overlay = Overlay::None,
            SearchEvent::Submit(query) => {
                self.search_redraw = None;
                self.search.start(&query, self.cache.generation, &self.worker);
            }
            SearchEvent::Open(index) => self.open_hit(index, true, cx),
            SearchEvent::Return => self.return_to_origin(cx),
        }
        cx.redraw();
    }
    fn open_highlights(&mut self, ids: Option<Vec<usize>>, cx: &mut EventCx) {
        self.selection.clear();
        self.extension = None;
        let here = self.shown.as_ref().filter(|p| p.generation == self.cache.generation).map(|p| p.number);
        self.overlay = Overlay::Highlights(Box::new(annotations::View::new(
            cx.theme,
            self.screen,
            &self.annotations,
            &self.page_map,
            ids,
            here,
            &self.store.settings().keyboard_layouts,
            self.store.color_mode() == crate::gfx::ColorMode::Color32,
        )));
        cx.redraw();
    }
    /// A new record for the current selection (not yet added or saved).
    fn draft(&self, mark: crate::annotations::Mark) -> Option<crate::annotations::Annotation> {
        let s = self.selection.selected.clone()?;
        let service = self.annotations.service.as_ref()?;
        let created = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos().to_string();
        let id = crate::annotations::digest(
            format!("{}:{}:{}", service.book.annotation_id, created, s.range.start.0).as_bytes(),
        );
        Some(crate::annotations::Annotation {
            version: 1,
            kind: crate::annotations::Kind::Highlight,
            style: mark.style,
            color: mark.color,
            id,
            book: service.book.annotation_id.clone(),
            fingerprint: service.book.fingerprint.clone(),
            range: s.range,
            quotation: s.text,
            created: crate::annotations::created_now(),
            chapter: reader::chapter(&self.toc, s.start_page).map(|i| self.toc[i].title.clone()).unwrap_or_default(),
            note: None,
            provenance: None,
        })
    }
    /// Saves the selection as a highlight with the remembered style and
    /// colour, or with `picked` in the style picker, which is remembered.
    fn save_highlight(&mut self, picked: Option<crate::annotations::Mark>, cx: &mut EventCx) {
        if !self.annotations.can_save() || self.selection.busy() {
            cx.toast(annotations::NOT_READY, None);
            return;
        }
        let Some(a) = self.draft(picked.unwrap_or(self.store.settings().highlight)) else { return };
        if let Err(message) = self.annotations.add(a) {
            cx.toast(message, None);
            return;
        }
        if let Some(mark) = picked
            && let Err(e) = self.store.update_settings(|s| s.highlight = mark)
        {
            log::error!("saving the highlight style: {e:#}");
            cx.toast("Couldn’t remember the highlight style", None);
        }
        self.annotations.resolve(self.cache.generation, &self.worker);
        self.selection.clear();
        self.extension = None;
        self.overlay = Overlay::None;
        cx.redraw();
    }
    /// Opens the note editor for the selection; saving the note saves the
    /// highlight with it. The selection is cleared: Cancel returns to reading.
    fn note_selection(&mut self, cx: &mut EventCx) {
        if !self.annotations.ready || self.selection.busy() {
            cx.toast(annotations::NOT_READY, None);
            return;
        }
        let Some(a) = self.draft(self.store.settings().highlight) else { return };
        self.open_highlights(None, cx);
        if let Overlay::Highlights(view) = &mut self.overlay {
            view.edit_note(annotations::NoteTarget::New(Box::new(a)), &self.annotations, cx.theme);
        }
    }
    /// Book title and author for an export: library metadata, then the
    /// opened document's, then the file name.
    fn export_names(&self) -> (String, String) {
        let book = self.annotations.service.as_ref().map(|w| &w.book);
        let pick = |a: Option<&String>, b: &String| a.filter(|s| !s.trim().is_empty()).unwrap_or(b).clone();
        let mut title = pick(book.map(|b| &b.metadata.title), &self.metadata.title);
        if title.trim().is_empty() {
            title = book.and_then(|b| b.path.file_stem()).map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        }
        (title, pick(book.map(|b| &b.metadata.authors), &self.metadata.authors))
    }
    fn annotation_event(&mut self, event: annotations::Event, cx: &mut EventCx) {
        use annotations::Event;
        match event {
            Event::Close => {
                self.annotations.cancel_import();
                self.overlay = Overlay::None;
            }
            Event::Jump(i) => {
                if let Some(a) = self.annotations.collection.records.get(i) {
                    let p = a.range.start.clone();
                    self.overlay = Overlay::None;
                    self.jump_away(None, p, cx);
                }
            }
            Event::Remove(i) => {
                if self.annotations.remove(i, self.cache.generation, &self.worker) {
                    // A removed bookmark's mark goes when the list closes,
                    // which draws the page again.
                    if let Overlay::Highlights(view) = &mut self.overlay {
                        view.after_remove(&self.annotations, &self.page_map, cx.theme);
                    }
                }
            }
            Event::Preview(path) => self.annotations.start_import(path),
            Event::Confirm => {
                self.annotations.confirm(self.cache.generation, &self.worker);
                self.open_highlights(None, cx);
            }
            Event::CancelImport => {
                self.annotations.cancel_import();
                self.annotations.resolve(self.cache.generation, &self.worker);
            }
            Event::Retry => self.annotations.save(),
            Event::SaveNote(target, text) => {
                let note = crate::annotations::clean_note(&text);
                // A note that can't be saved yet stays in the open editor.
                let result = match target {
                    annotations::NoteTarget::New(mut a) => {
                        a.note = note;
                        self.annotations.add(*a).map(|()| {
                            self.annotations.resolve(self.cache.generation, &self.worker);
                            self.overlay = Overlay::None;
                        })
                    }
                    annotations::NoteTarget::Existing(i) => self.annotations.set_note(i, note).map(|_| {
                        if let Overlay::Highlights(view) = &mut self.overlay {
                            view.refresh_keep(&self.annotations, &self.page_map, cx.theme);
                            view.close_note(cx.theme);
                        }
                    }),
                };
                if let Err(message) = result {
                    cx.toast(message, None);
                }
            }
            Event::DeleteNote(i) => match self.annotations.set_note(i, None) {
                Ok(_) => {
                    if let Overlay::Highlights(view) = &mut self.overlay {
                        view.refresh_keep(&self.annotations, &self.page_map, cx.theme);
                        view.detail(i);
                    }
                }
                Err(message) => cx.toast(message, None),
            },
            Event::Style(i, style, color) => {
                let before = self.annotations.collection.records.get(i).map(|a| (a.style, a.color));
                match self.annotations.set_style(i, style, color, self.cache.generation, &self.worker) {
                    Ok(false) => {}
                    Ok(true) => {
                        // Remembered for the next Highlight: what was picked,
                        // keeping the other half of the choice.
                        let (old_style, old_color) = before.unwrap_or_default();
                        let saved = self.store.update_settings(|s| {
                            if style != old_style {
                                s.highlight.style = style;
                            }
                            if color != old_color {
                                s.highlight.color = color;
                            }
                        });
                        if let Err(e) = saved {
                            log::error!("saving the highlight style: {e:#}");
                            cx.toast("Couldn’t remember the highlight style", None);
                        }
                        if let Overlay::Highlights(view) = &mut self.overlay {
                            view.refresh_keep(&self.annotations, &self.page_map, cx.theme);
                        }
                    }
                    Err(message) => cx.toast(message, None),
                }
            }
            Event::Export => {
                let (title, author) = self.export_names();
                self.annotations.export(title, author, self.pages, &self.page_map);
            }
        }
        cx.redraw();
    }
    /// The displayed page, when its bookmark can be toggled: laid out in the
    /// current layout.
    fn bookmark_page(&self) -> Option<usize> {
        let laid_out = !self.laying_out && self.layout_at.is_none();
        self.shown.as_ref().filter(|p| laid_out && p.generation == self.cache.generation).map(|p| p.number)
    }
    /// The displayed page shows the bookmark mark.
    fn page_bookmarked(&self) -> bool {
        self.shown.as_ref().is_some_and(|p| self.annotations.bookmarked(p.number))
    }
    /// After annotation state changed: plain reading shows it only as the
    /// page's ribbon (highlights come with the page rendered again), so a
    /// frame is needed only for that or for an open overlay.
    fn redraw_for_annotations(&self, bookmarked: bool, cx: &mut EventCx) {
        if !matches!(self.overlay, Overlay::None) || self.page_bookmarked() != bookmarked {
            cx.redraw();
        }
    }
    /// Toggles the bookmark on the displayed page (the corner tap, the menu's
    /// ribbon or a confirmed removal). Bookmarks with a note are removed only
    /// after asking; `from_menu` returns there after the question.
    fn toggle_bookmark(&mut self, confirmed: bool, from_menu: bool, cx: &mut EventCx) {
        let Some(page) = self.bookmark_page() else {
            cx.toast(annotations::NOT_READY, None);
            return;
        };
        match self.annotations.toggle_bookmark(self.cache.generation, page, confirmed, &self.worker) {
            Err(message) => cx.toast(message, None),
            // Added when the page's opening words arrive (`Reply::Opening`).
            Ok(annotations::Toggle::Requested) => {}
            Ok(annotations::Toggle::Removed) => self.mark_changed(),
            Ok(annotations::Toggle::Confirm) => {
                let several = self.annotations.bookmarks_on(page).len() > 1;
                let message = if several {
                    "This page has several bookmarks, and one has a note. Removing them deletes the note too."
                } else {
                    "This bookmark has a note. Removing the bookmark deletes the note too."
                };
                self.overlay = Overlay::RemoveBookmark(Box::new(ConfirmDelete::with_action(
                    cx.theme,
                    self.screen,
                    from_menu,
                    "Remove bookmark and its note?",
                    message.into(),
                    "Remove",
                    Icon::Trash,
                )));
            }
        }
        cx.redraw();
    }
    /// The mark appeared or went: over the bare page only its corner is
    /// updated, fast. Under an overlay the page is drawn again when it closes.
    fn mark_changed(&mut self) {
        self.mark_fast = matches!(self.overlay, Overlay::None);
    }
    /// Where the bookmark mark hangs, for the current margins.
    fn mark_rect(&self, t: &Theme) -> Rect {
        let font_px = self.settings.typography.font_px(t.dpi);
        let side = self.settings.page_layout.geometry(self.screen.w, self.screen.h, t.dpi, font_px).side;
        reader::bookmark_mark(self.screen, side, |mm| t.mm(mm))
    }
    /// The bookmark corner's side in pixels, when the corner tap is on.
    fn bookmark_corner(&self, t: &Theme) -> Option<i32> {
        self.settings.bookmark_corner.then(|| t.mm(reader::BOOKMARK_CORNER_MM))
    }
    fn menu(&mut self, cx: &EventCx) {
        self.overlay = Overlay::Menu(Box::new(ReaderMenu::new(
            cx.theme,
            self.screen,
            &self.metadata.title,
            self.target,
            self.pages,
            self.kind(),
        )));
    }
    /// A book of text, a PDF or a comic (a PDF opened from a comic file).
    fn kind(&self) -> BookKind {
        let comic = || {
            self.book_path.as_deref().and_then(crate::library::format::BookFormat::from_path)
                == Some(crate::library::format::BookFormat::Comic)
        };
        match &self.pdf {
            None => BookKind::Text,
            Some(_) if comic() => BookKind::Comic,
            Some(_) => BookKind::Pdf,
        }
    }
    fn text(&mut self, t: &Theme) {
        self.overlay = Overlay::Text(Box::new(TextSheet::new(t, self.screen, &self.settings.typography)));
    }
    /// A PDF's Page view sheet, in place of the text sheet.
    fn page_view(&mut self, t: &Theme) {
        let view = self.pdf.clone().unwrap_or_default();
        self.overlay = Overlay::PageView(Box::new(PageViewSheet::new(t, self.screen, &view)));
    }
    /// The view saved for this book, which it opens in.
    pub fn saved_pdf_view(&mut self, view: Option<PdfView>) {
        self.saved_pdf = view;
    }
    /// The Page view sheet changed the PDF's view, crop or contrast: saved,
    /// and the PDF laid out again at the same page, redrawn with `Full`.
    fn pdf_changed(&mut self, view: PdfView) {
        self.saved_pdf = Some(view.clone());
        self.persistence.save_pdf_view(view.clone());
        self.pdf = Some(view);
        self.relayout();
    }
    /// Closes the Page layout screen, if open, and applies what it changed:
    /// one re-layout when margins or bars moved the text, otherwise only a
    /// save and a redraw.
    fn leave_layout(&mut self) -> bool {
        if !matches!(self.overlay, Overlay::Layout(_)) {
            return false;
        }
        let Overlay::Layout(view) = std::mem::replace(&mut self.overlay, Overlay::None) else { unreachable!() };
        self.apply_layout(view.layout);
        true
    }
    fn apply_layout(&mut self, layout: PageLayout) {
        if layout == self.settings.page_layout {
            return;
        }
        let moves_text = layout.moves_text(&self.settings.page_layout);
        self.settings.page_layout = layout;
        if moves_text {
            self.changed();
        } else {
            self.save_text_settings();
        }
    }
    /// Text settings and the page layout are saved together; a failure stays
    /// pending, shows a message and is retried on the next change, sleep and exit.
    fn save_text_settings(&mut self) {
        self.settings_save_pending = true;
        let _ = self.flush_text_settings();
    }
    fn changed(&mut self) {
        self.relayout();
        self.save_text_settings();
    }
    /// The text sheet changed the text settings from `before`.
    fn text_changed(&mut self, before: &Typography) {
        let rest = Typography { contrast: before.contrast, ..self.settings.typography.clone() };
        if rest == *before {
            self.contrast_changed();
        } else {
            self.relayout();
        }
        self.settings_save_pending = true;
        self.settings_save_at = Some(Instant::now() + TEXT_SAVE_DELAY);
    }
    /// Contrast only changes how pages draw: the page on screen is drawn
    /// again in the same layout, and its neighbours once it shows.
    fn contrast_changed(&mut self) {
        self.save_text_settings();
        self.apply_contrast();
    }
    fn apply_contrast(&mut self) {
        // A PDF keeps its own contrast, in its view.
        if self.pdf.is_some() {
            return;
        }
        self.worker.send(Command::Contrast(self.contrast()));
        // Every page cached or on its way has the old contrast.
        self.cache.reset(self.cache.generation);
        // A page asked for now would end the preview with a full layout: the
        // page is previewed again instead.
        if self.trying {
            self.relayout();
            return;
        }
        // A layout under way draws its first page again when it arrives.
        if !self.laying_out && self.layout_at.is_none() && self.pages > 0 {
            self.request_target();
        }
    }
    /// The contrast pages are drawn with: the PDF view's, or the text settings'.
    fn contrast(&self) -> i32 {
        match &self.pdf {
            Some(view) => view.contrast,
            None => Typography::CONTRAST.clamp(self.settings.typography.contrast),
        }
    }
    /// Lays the book out again (debounced) for new text settings.
    fn relayout(&mut self) {
        self.koreader_answer(koreader::Answer::Stay, None);
        self.koreader.abandon();
        self.pending_turn = false;
        if self.jump != 0 {
            self.pending_position = self.jump_destination.take();
            self.jump = 0;
        }
        self.extension = None;
        self.selection.clear();
        self.highlight = None;
        self.highlight_pending = None;
        self.highlight_found = None;
        // A short debounce makes several quick taps one layout.
        self.annotations.invalidate_import("Text layout changed. Preview the import again.");
        self.cache.reset(self.cache.generation + 1);
        self.layout_at = Some(Instant::now() + Duration::from_millis(180));
    }
    fn flush_text_settings(&mut self) -> anyhow::Result<()> {
        self.settings_save_at = None;
        if !self.settings_save_pending {
            return Ok(());
        }
        // Other screens or background writers may have saved while this reader was retained.
        self.store
            .update_settings(|settings| {
                settings.typography = self.settings.typography.clone();
                settings.page_layout = self.settings.page_layout.clone();
            })
            .map_err(|e| {
                log::error!("saving typography: {e:#}");
                anyhow::anyhow!("Couldn't save text settings: {e:#}")
            })?;
        self.settings_save_pending = false;
        // Includes any other screen's saves read above.
        let saved = self.store.settings();
        self.sync_settings(&saved);
        Ok(())
    }
    /// Takes settings saved by another screen over an open book, including
    /// `page_layout` and `typography` (unless this reader's own text/layout
    /// edits are still waiting to be saved).
    fn sync_settings(&mut self, saved: &Settings) {
        self.settings_seen = self.store.settings_saves();
        self.settings.tap_zones = saved.tap_zones;
        self.settings.bookmark_corner = saved.bookmark_corner;
        self.settings.developer = saved.developer;
        if !self.settings_save_pending {
            let mut needs_relayout = false;
            let mut contrast_only = false;
            if saved.page_layout != self.settings.page_layout {
                needs_relayout |= saved.page_layout.moves_text(&self.settings.page_layout);
                self.settings.page_layout = saved.page_layout.clone();
            }
            if saved.typography != self.settings.typography {
                let rest = Typography { contrast: self.settings.typography.contrast, ..saved.typography.clone() };
                let only_contrast = rest == self.settings.typography;
                self.settings.typography = saved.typography.clone();
                if self.pdf.is_none() {
                    if only_contrast {
                        contrast_only = true;
                    } else {
                        needs_relayout = true;
                    }
                }
            }
            if needs_relayout {
                self.relayout();
            } else if contrast_only {
                self.apply_contrast();
            }
        }
        if self.settings.page_flash != saved.page_flash {
            self.settings.page_flash = saved.page_flash;
            self.refresh.set_every(saved.page_flash);
        }
        if (self.settings.dark_page_flash, self.settings.dark_chapter_flash)
            != (saved.dark_page_flash, saved.dark_chapter_flash)
        {
            self.settings.dark_page_flash = saved.dark_page_flash;
            self.settings.dark_chapter_flash = saved.dark_chapter_flash;
            self.refresh.set_dark(saved.dark_page_flash, saved.dark_chapter_flash);
        }
    }

    /// The page text can be selected on; PDFs have no selection (or lookup).
    fn selection_context(&self) -> Option<SelectionRequest> {
        if self.laying_out || self.layout_at.is_some() || self.pdf.is_some() {
            return None;
        }
        self.shown.as_ref().filter(|p| p.generation == self.cache.generation).map(|p| SelectionRequest {
            generation: p.generation,
            page: p.number,
            id: 0,
        })
    }
}
/// Whether `next` draws exactly as `shown` does, highlights included.
fn same_pixels(shown: &Page, next: &Page) -> bool {
    (shown.color, shown.dark, shown.contrast) == (next.color, next.dark, next.contrast)
        && shown
            .painted
            .iter()
            .map(|p| (p.rect, p.style, p.color))
            .eq(next.painted.iter().map(|p| (p.rect, p.style, p.color)))
        && *shown.pixels == *next.pixels
}
/// What the bars show for `page` (or the target page before one is shown).
/// A book's title for the end-of-book sheet, or its file name.
pub(crate) fn book_title(book: &crate::library::Book) -> String {
    if book.metadata.title.is_empty() { file_title(&book.path) } else { book.metadata.title.clone() }
}
fn file_title(path: &std::path::Path) -> String {
    path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}
fn bar_data<'a>(
    toc: &'a [TocEntry],
    metadata: &'a Metadata,
    page_map: &'a PageMap,
    page: Option<&Page>,
    target: usize,
    pages: usize,
    bars: &'a BarState,
) -> reader::bars::BarData<'a> {
    reader::bars::BarData {
        toc,
        title: &metadata.title,
        author: &metadata.authors,
        // A preview's number belongs to its partial layout, not to these
        // contents and page count: the anchor's page in them stands in. Its
        // progress counts text, the same in any layout.
        page: page.filter(|_| !bars.pages_stale).map_or(target, |p| p.number),
        pages,
        progress: page.map_or(0, |p| p.progress),
        offset: page.and_then(|p| p.offset),
        text: bars.text.as_deref(),
        speed: bars.speed.value(),
        page_map: Some(page_map),
        clock: bars.clock,
        battery: bars.battery,
        pages_stale: bars.pages_stale,
    }
}

impl Reader {
    fn gesture(&mut self, g: Gesture, cx: &mut EventCx) -> Action {
        if self.selection.extending {
            if let Some(bar) = &mut self.extension {
                let on_handle = matches!(g, Gesture::Down(p) if self.selection.on_handle(p, cx.theme, None));
                let (owned, event) = bar.gesture(&g, on_handle);
                if owned {
                    if let Some(e) = event {
                        match e {
                            0 => self.go(self.target.saturating_sub(1), cx),
                            1 => self.go(self.target + 1, cx),
                            2 => {
                                // Back to a plain passage selection, with the
                                // usual actions; their Extend returns here.
                                self.selection.extending = false;
                                self.extension = None;
                                self.open_passage_actions(cx);
                            }
                            _ => {
                                self.selection.clear();
                                self.extension = None;
                            }
                        }
                    }
                    cx.redraw();
                    return Action::None;
                }
            }
            if let Some(context) = self.selection_context() {
                self.selection.on_gesture(g, context, &self.worker, cx);
                self.selection_released(cx);
            }
            return Action::None;
        }
        // A held picture keeps the rest of its touch from the page and from
        // the viewer that opens under the finger.
        if matches!(g, Gesture::Down(_)) {
            self.image_touch = false;
        }
        if self.image_touch {
            self.image_touch = !g.ends_touch();
            return Action::None;
        }
        // The KOReader card's buttons answer it. A touch elsewhere counts as
        // Stay here, and does what it would have done anyway.
        if self.koreader_card_visible()
            && let Some(card) = self.koreader.card_mut()
        {
            match card.on_gesture(&g) {
                (true, answer) => {
                    cx.redraw(); // pressed feedback
                    if let Some(answer) = answer {
                        self.koreader_answer(answer, Some(cx));
                    }
                    return Action::None;
                }
                (false, _) if !matches!(g, Gesture::Down(_) | Gesture::Move(_)) => {
                    self.koreader_answer(koreader::Answer::Stay, Some(cx));
                }
                (false, _) => {}
            }
        }
        if let Gesture::Down(p) = g {
            self.back_touch = self.back_visible() && self.back_rect.contains(p);
        }
        if self.back_touch {
            // Touches on the back pill never turn pages or select text.
            if g.ends_touch() {
                self.back_touch = false;
                if matches!(g, Gesture::Tap(_)) {
                    if self.pending_turn {
                        self.commit_turn(cx);
                    }
                    self.go_back(cx);
                }
            }
            return Action::None;
        }
        // The search bar owns its touches, before links and highlights under it.
        if matches!(self.overlay, Overlay::None)
            && let Some(bar) = &mut self.search_bar
        {
            let (owned, event) = bar.on_gesture(&g);
            if owned {
                cx.redraw(); // pressed feedback
                if let Some(event) = event {
                    if self.pending_turn {
                        self.commit_turn(cx);
                    }
                    self.on_bar(event, cx);
                }
                return Action::None;
            }
        }
        // A tap on a link follows it; one beside a link, outside any
        // highlight, still does, since markers are small.
        let page_tap = match g {
            Gesture::Tap(p)
                if matches!(self.overlay, Overlay::None) && !self.pending_turn && self.selection.selected.is_none() =>
            {
                Some(p)
            }
            _ => None,
        };
        // The bookmark corner comes before links and highlights under it.
        if let Some(p) = page_tap
            && !self.selection.extending
            && self.extension.is_none()
            && reader::tap_zone(self.screen, p, self.settings.tap_zones, self.bookmark_corner(cx.theme))
                == Zone::Bookmark
        {
            self.toggle_bookmark(false, false, cx);
            return Action::None;
        }
        if let Some(p) = page_tap
            && self.follow_link(p, 0)
        {
            return Action::None;
        }
        if let Some(p) = page_tap {
            let ids: Vec<_> = self
                .shown
                .as_ref()
                .filter(|page| self.annotations.paints_current(page.annotation_revision))
                .map(|page| {
                    page.annotations
                        .iter()
                        .filter(|(_, rects)| rects.iter().any(|r| r.contains(p)))
                        .filter_map(|(number, _)| self.annotations.highlight(*number))
                        .collect()
                })
                .unwrap_or_default();
            if !ids.is_empty() {
                let single = (ids.len() == 1).then_some(ids[0]);
                self.open_highlights(Some(ids), cx);
                if let (Some(i), Overlay::Highlights(view)) = (single, &mut self.overlay) {
                    view.detail(i);
                }
                cx.redraw();
                return Action::None;
            }
            if self.follow_link(p, cx.theme.mm(2.0)) {
                return Action::None;
            }
        }
        if self.pending_turn && matches!(g, Gesture::LongPress(_)) {
            self.commit_turn(cx);
        }
        // Holding a picture opens it, before text selection under it.
        if let Gesture::LongPress(p) = g
            && matches!(self.overlay, Overlay::None)
            && self.selection.selected.is_none()
            && self.hold_image(p, cx.theme)
        {
            self.image_touch = true;
            if self.highlight.take().is_some() {
                cx.redraw();
            }
            return Action::None;
        }
        // A selection handle beside the dictionary card or the passage bar:
        // the overlay closes and the drag adjusts the selection, which
        // reopens the card for a single word or the bar for a passage on
        // release.
        let beside = match &self.overlay {
            Overlay::Lookup(lookup) => {
                lookup.allows_handles() && matches!(g, Gesture::Down(p) if !lookup.rect(cx.theme).contains(p))
            }
            Overlay::SelectionActions(bar) => matches!(g, Gesture::Down(p) if !bar.bounds(cx.theme).contains(p)),
            _ => false,
        };
        if beside && self.selection.adjusting(g, cx.theme, self.handle_cover(cx.theme)) {
            if matches!(self.overlay, Overlay::Lookup(_))
                && let Some(worker) = &self.dictionary
            {
                worker.cancel();
            }
            self.overlay = Overlay::None;
            cx.redraw();
        }
        if matches!(self.overlay, Overlay::None)
            && let Some(context) = self.selection_context()
            && self.selection.on_gesture(g, context, &self.worker, cx)
        {
            if self.highlight.take().is_some() {
                cx.redraw();
            }
            self.selection_released(cx);
            return Action::None;
        }
        match &mut self.overlay {
            Overlay::Lookup(lookup) => {
                if let Some(event) = lookup.on_gesture(&g, cx) {
                    cx.redraw();
                    if let LookupEvent::Set(set) = event {
                        if let Err(error) = self.save_choice(|state| state.dictionary_set = Some(set)) {
                            log::error!("saving dictionary set: {error:#}");
                            cx.toast("Couldn’t save the dictionary set for this book", None);
                        }
                        return Action::None;
                    }
                    if let LookupEvent::Edition(edition) = event {
                        let code = edition.code().to_owned();
                        if let Err(error) = self.save_choice(|state| state.wikipedia_language = Some(code)) {
                            log::error!("saving the Wikipedia language: {error:#}");
                            cx.toast("Couldn’t save the Wikipedia language for this book", None);
                        }
                        return Action::None;
                    }
                    if let LookupEvent::Target(code) = event {
                        if let Err(error) =
                            self.store.update_settings(|settings| settings.translate_language = Some(code.to_owned()))
                        {
                            log::error!("saving the translation language: {error:#}");
                            cx.toast("Couldn’t save the translation language", None);
                        }
                        return Action::None;
                    }
                    if let LookupEvent::Provider(provider) = event {
                        if let Err(error) =
                            self.store.update_settings(|settings| settings.translate_provider = provider)
                        {
                            log::error!("saving the translation service: {error:#}");
                            cx.toast("Couldn’t save the translation service", None);
                        }
                        return Action::None;
                    }
                    if let LookupEvent::Resized(expanded) = event {
                        if let Err(error) =
                            self.store.update_settings(|settings| settings.dictionary_expanded = expanded)
                        {
                            log::error!("saving the lookup card size: {error:#}");
                            cx.toast("Couldn’t save the card size", None);
                        }
                        return Action::None;
                    }
                    if let LookupEvent::PickStyle = event {
                        let color = self.store.color_mode() == crate::gfx::ColorMode::Color32;
                        lookup.pick_style(cx.theme, self.store.settings().highlight, color);
                        return Action::None;
                    }
                    if let LookupEvent::Manage(set) = &event {
                        return Action::Push(Box::new(crate::screens::dictionaries::Dictionaries::new(
                            cx.theme,
                            self.screen,
                            self.store.clone(),
                            self.worker.waker(),
                            set.as_deref(),
                        )));
                    }
                    match event {
                        // Each opens its own screen or closes the card on success.
                        LookupEvent::Highlight => self.save_highlight(None, cx),
                        LookupEvent::HighlightAs(mark) => self.save_highlight(Some(mark), cx),
                        LookupEvent::Note => self.note_selection(cx),
                        LookupEvent::Search(query) => self.open_search(Some(&query), cx),
                        LookupEvent::Extend => {
                            self.selection.extend();
                            self.extension = Some(annotations::ExtendBar::new(cx.theme, self.screen));
                            self.overlay = Overlay::None;
                        }
                        LookupEvent::Install(module) => {
                            self.overlay =
                                Overlay::Install(Box::new(ModuleSheet::new(cx.theme, self.screen, module, false)));
                            self.selection.clear();
                        }
                        _ => {
                            self.overlay = Overlay::None;
                            self.selection.clear();
                        }
                    }
                    if !matches!(self.overlay, Overlay::Lookup(_))
                        && let Some(worker) = &self.dictionary
                    {
                        worker.cancel();
                    }
                }
            }
            Overlay::SelectionActions(actions) => {
                let before = actions.visual_state();
                let event = actions.on_gesture(&g);
                if event.is_some() || actions.visual_state() != before {
                    cx.redraw();
                }
                match event {
                    Some(SelectionAction::Highlight) => self.save_highlight(None, cx),
                    Some(SelectionAction::PickStyle) => {
                        let color = self.store.color_mode() == crate::gfx::ColorMode::Color32;
                        actions.pick_style(cx.theme, self.store.settings().highlight, color);
                    }
                    Some(SelectionAction::HighlightAs(mark)) => self.save_highlight(Some(mark), cx),
                    Some(SelectionAction::Note) => self.note_selection(cx),
                    Some(SelectionAction::Extend) => {
                        self.selection.extend();
                        self.extension = Some(annotations::ExtendBar::new(cx.theme, self.screen));
                        self.overlay = Overlay::None;
                    }
                    Some(
                        action
                        @ (SelectionAction::Dictionary | SelectionAction::Wikipedia | SelectionAction::Translate),
                    ) => {
                        let tab = match action {
                            SelectionAction::Wikipedia => Tab::Wikipedia,
                            SelectionAction::Translate => Tab::Translate,
                            _ => Tab::Dictionary,
                        };
                        if let Some(query) = self.selection.selected.as_ref().map(|s| s.text.clone()) {
                            self.lookup(&query, tab, cx);
                        }
                    }
                    Some(SelectionAction::Search) => {
                        let query = self.selection.selected.as_ref().map(|s| s.text.clone());
                        self.open_search(query.as_deref(), cx);
                    }
                    Some(SelectionAction::Dismiss) => {
                        self.overlay = Overlay::None;
                        self.selection.clear();
                    }
                    None => {}
                }
            }
            Overlay::Highlights(view) => {
                cx.redraw();
                if let Some(event) = view.gesture(&g, &self.annotations, &self.page_map, cx.theme) {
                    self.annotation_event(event, cx);
                }
            }
            Overlay::Search(view) => {
                let before = view.visual_state();
                let event = view.on_gesture(&g, &mut self.search, cx.theme);
                if event.is_some() || view.visual_state() != before {
                    cx.redraw();
                }
                if let Some(event) = event {
                    self.on_search(event, cx);
                }
            }
            Overlay::Menu(menu) => {
                if menu.ignores(&g, cx.now) {
                    return Action::None;
                }
                let before = menu.visual_state();
                let event = menu.on_gesture(&g, !self.laying_out && self.layout_at.is_none());
                if event.is_some() || menu.visual_state() != before {
                    cx.redraw();
                }
                match event {
                    Some(MenuEvent::Books) => {
                        return match self.close() {
                            Ok(()) => Action::Pop,
                            Err(e) => {
                                cx.toast(e.to_string(), None);
                                Action::None
                            }
                        };
                    }
                    Some(MenuEvent::Close) => self.overlay = Overlay::None,
                    Some(MenuEvent::Contents) => {
                        self.overlay = Overlay::Contents(Box::new(Contents::new(
                            cx.theme,
                            self.screen,
                            &self.toc,
                            self.target,
                            self.pages,
                        )))
                    }
                    Some(MenuEvent::Search) => self.open_search(None, cx),
                    Some(MenuEvent::Bookmark) => self.toggle_bookmark(false, true, cx),
                    Some(MenuEvent::Notes) => self.open_highlights(None, cx),
                    Some(MenuEvent::Text) if self.pdf.is_some() => self.page_view(cx.theme),
                    Some(MenuEvent::Text) => self.text(cx.theme),
                    Some(MenuEvent::Layout) => {
                        self.overlay = Overlay::Layout(Box::new(LayoutView::new(
                            cx.theme,
                            self.screen,
                            &self.settings.page_layout,
                            &self.settings.typography,
                        )))
                    }
                    Some(MenuEvent::QuickSettings) => {
                        self.overlay = Overlay::None;
                        return Action::OpenTopDrawer;
                    }
                    Some(MenuEvent::Page(page)) => {
                        let origin = self.back.take().or_else(|| self.here());
                        self.go_to(page, false, cx);
                        self.back = origin;
                    }
                    Some(MenuEvent::Chapter(delta)) => {
                        let chapter = if delta > 0 {
                            self.toc.iter().find(|c| c.level <= 2 && c.page > self.target)
                        } else {
                            self.toc.iter().rev().find(|c| c.level <= 2 && c.page < self.target)
                        };
                        if let Some(c) = chapter {
                            let (page, position) = (c.page, c.position.clone());
                            self.jump_away(Some(page), position, cx);
                        }
                    }
                    None => {}
                }
            }
            Overlay::Text(sheet) => {
                let before = sheet.visual_state();
                let typography = self.settings.typography.clone();
                let event = sheet.on_gesture(&g, &mut self.settings.typography);
                if event.is_some() || sheet.visual_state() != before {
                    cx.redraw();
                }
                match event {
                    Some(TextEvent::Close) => self.close_text(),
                    Some(TextEvent::Fonts) => {
                        self.overlay = Overlay::Fonts(Box::new(FontList::new(
                            cx.theme,
                            self.screen,
                            &self.fonts,
                            if self.metadata.publisher_fonts { FirstFont::Publisher } else { FirstFont::None },
                            &self.settings.typography.font,
                            MoreFonts::new(&self.store.updates().offers()),
                        )))
                    }
                    Some(TextEvent::Changed) => self.text_changed(&typography),
                    None => {}
                }
            }
            Overlay::PageView(sheet) => {
                let before = sheet.visual_state();
                let mut view = self.pdf.clone().unwrap_or_default();
                let event = sheet.on_gesture(&g, &mut view);
                if event.is_some() || sheet.visual_state() != before {
                    cx.redraw();
                }
                match event {
                    Some(PageViewEvent::Close) => self.overlay = Overlay::None,
                    Some(PageViewEvent::Changed) => self.pdf_changed(view),
                    None => {}
                }
            }
            Overlay::Layout(view) => {
                let data = bar_data(
                    &self.toc,
                    &self.metadata,
                    &self.page_map,
                    self.shown.as_deref(),
                    self.target,
                    self.pages,
                    &self.bars,
                );
                let before = view.visual_state();
                let event = view.on_gesture(&g, cx.theme, &data);
                if event.is_some() || view.visual_state() != before {
                    cx.redraw();
                }
                if let Some(LayoutEvent::Close) = event {
                    // Back to reading, with the new layout.
                    self.leave_layout();
                }
            }
            Overlay::Fonts(fonts) => {
                let before = fonts.visual_state();
                let event = fonts.on_gesture(&g);
                if event.is_some() || fonts.visual_state() != before {
                    cx.redraw();
                }
                match event {
                    Some(FontEvent::Back) => self.text(cx.theme),
                    Some(FontEvent::Close) => self.close_text(),
                    Some(FontEvent::Chosen(name)) => {
                        self.settings.typography.font = name;
                        self.changed();
                        self.text(cx.theme);
                    }
                    Some(FontEvent::More) => {
                        let (store, waker) = (self.store.clone(), self.worker.waker());
                        let downloads =
                            crate::screens::downloads::DownloadsScreen::new(cx.theme, self.screen, store, waker);
                        return Action::Push(Box::new(downloads));
                    }
                    None => {}
                }
            }
            Overlay::Footnote(note) => {
                let before = note.visual_state();
                let event = note.on_gesture(&g);
                if event.is_some() || note.visual_state() != before {
                    cx.redraw();
                }
                match event {
                    Some(FootnoteEvent::Close) => self.overlay = Overlay::None,
                    Some(FootnoteEvent::GoTo(position)) => {
                        self.overlay = Overlay::None;
                        self.jump_away(None, position, cx);
                    }
                    None => {}
                }
            }
            Overlay::Install(sheet) => {
                cx.redraw();
                match sheet.on_gesture(&g) {
                    Some(true) => {
                        let job = sheet.job();
                        self.overlay = Overlay::None;
                        let (updates, waker) = (self.store.updates(), self.worker.waker());
                        return Action::Push(Box::new(UpdateScreen::new(
                            cx.theme,
                            self.screen,
                            updates,
                            waker,
                            job,
                            cx,
                        )));
                    }
                    Some(false) => self.overlay = Overlay::None,
                    None => {}
                }
            }
            Overlay::RemoveBookmark(confirm) => {
                cx.redraw();
                if let Some(remove) = confirm.on_gesture(&g) {
                    let from_menu = confirm.target;
                    if from_menu {
                        self.menu(cx);
                    } else {
                        self.overlay = Overlay::None;
                    }
                    if remove {
                        self.toggle_bookmark(true, from_menu, cx);
                    }
                }
            }
            Overlay::End(sheet) => {
                // A backward page turn closes it and turns back.
                if let Gesture::Swipe { dir: Direction::Right, .. } = g {
                    self.overlay = Overlay::None;
                    cx.redraw();
                    self.step(-1, cx);
                    return Action::None;
                }
                let before = sheet.visual_state();
                let event = sheet.on_gesture(&g);
                if event.is_some() || sheet.visual_state() != before {
                    cx.redraw();
                }
                match event {
                    Some(EndEvent::Close) => self.overlay = Overlay::None,
                    Some(EndEvent::Undo) => {
                        self.overlay = Overlay::None;
                        self.finished = false;
                        self.rereading = false;
                        self.did_not_finish = false;
                        self.persistence.status(Status::Unfinished(crate::update::unix_now()));
                    }
                    Some(EndEvent::Home) => return self.leave_book(Leave::Home, cx),
                    Some(EndEvent::Next) => {
                        let leave = self.next_book.clone().flatten().map_or(Leave::Home, |b| Leave::Next(Box::new(b)));
                        return self.leave_book(leave, cx);
                    }
                    None => {}
                }
            }
            Overlay::ImageViewer(viewer) => {
                if viewer.on_gesture(&g, cx) {
                    self.overlay = Overlay::None;
                }
            }
            Overlay::Contents(contents) => {
                let before = contents.visual_state();
                let event = contents.on_gesture(&g);
                if event.is_some() || contents.visual_state() != before {
                    cx.redraw();
                }
                match event {
                    Some(ContentsEvent::Close) => self.menu(cx),
                    Some(ContentsEvent::Position(position)) => {
                        self.overlay = Overlay::None;
                        self.jump_away(None, position, cx);
                    }
                    None => {}
                }
            }
            Overlay::None => {
                let step = match g {
                    Gesture::Tap(p) => {
                        match reader::tap_zone(self.screen, p, self.settings.tap_zones, self.bookmark_corner(cx.theme))
                        {
                            // A tap right after a turn bookmarks the page it turned to.
                            Zone::Bookmark => {
                                if self.pending_turn {
                                    self.commit_turn(cx);
                                }
                                self.toggle_bookmark(false, false, cx);
                                return Action::None;
                            }
                            Zone::Menu => {
                                if self.pending_turn {
                                    self.commit_turn(cx);
                                }
                                self.menu(cx);
                                cx.redraw();
                                return Action::None;
                            }
                            Zone::Back => -1,
                            Zone::Forward => 1,
                        }
                    }
                    Gesture::Swipe { dir: Direction::Left, .. } => 1,
                    Gesture::Swipe { dir: Direction::Right, .. } => -1,
                    // The top edge belongs to the Top Drawer (`App`).
                    Gesture::Swipe { dir: Direction::Up, from, .. }
                        if self.screen.contains(from) && from.y >= self.screen.bottom() - self.screen.h / 10 =>
                    {
                        if self.pending_turn {
                            self.commit_turn(cx);
                        }
                        // A folded search bar takes the whole edge, so
                        // missing its tap areas doesn't open the menu.
                        if let Some(bar) = &mut self.search_bar
                            && bar.folded()
                        {
                            bar.set_folded(false);
                            cx.redraw();
                            return Action::None;
                        }
                        self.menu(cx);
                        if let Overlay::Menu(menu) = &mut self.overlay {
                            menu.opened_by_swipe(cx.now);
                        }
                        cx.redraw();
                        return Action::None;
                    }
                    _ => return Action::None,
                };
                self.step(step, cx);
            }
        }
        Action::None
    }
    /// True while a book is opening within the brief grace period before
    /// showing `"Opening book…"`, leaving the previous screen intact so cached
    /// books land straight on their first page.
    fn waiting_for_open(&self) -> bool {
        self.shown.is_none()
            && self.opening_notice_at.is_some()
            && self.error.is_none()
            && matches!(self.overlay, Overlay::None)
    }
}

impl Screen for Reader {
    fn set_dark(&mut self, dark: bool, cx: &mut EventCx) {
        self.settings.dark_mode = dark;
        self.settings_seen = self.store.settings_saves();
        if self.dark == dark {
            return;
        }
        self.dark = dark;
        self.worker.set_dark(dark);
        self.cache.reset(self.cache.generation);
        self.opening_notice_at = None;
        if self.shown.is_none() {
            cx.redraw();
        }
        if !self.laying_out && self.layout_at.is_none() && self.pages > 0 {
            self.request_target();
        }
    }

    /// Plain reading only: no menu, sheet, selection or search bar. Not
    /// while the book is laid out either, so turning back and forth doesn't
    /// stack relayouts.
    fn can_auto_turn(&self) -> bool {
        !self.laying_out
            && matches!(self.overlay, Overlay::None)
            && self.selection.selected.is_none()
            && !self.selection.extending
            && self.extension.is_none()
            && self.search_bar.is_none()
    }
    fn waiting_for_dark(&self) -> bool {
        self.error.is_none()
            && !matches!(self.overlay, Overlay::Layout(_))
            && self.shown.as_ref().is_some_and(|p| p.dark != self.dark)
    }

    fn fills_canvas(&self) -> bool {
        self.shown.as_ref().is_some_and(|p| p.dark == self.dark) || self.waiting_for_open()
    }

    fn keeps_canvas(&self) -> bool {
        self.waiting_for_open()
    }

    /// Plain reading (no selection, highlight extension or search bar) and
    /// the Reader Menu, which the drawer replaces.
    fn allows_top_drawer(&self) -> bool {
        match self.overlay {
            Overlay::Menu(_) => true,
            Overlay::None => {
                self.selection.selected.is_none()
                    && !self.selection.extending
                    && self.extension.is_none()
                    && self.search_bar.is_none()
            }
            _ => false,
        }
    }

    fn top_drawer_book(&self) -> Option<TopDrawerBook> {
        Some(TopDrawerBook { title: self.metadata.title.clone(), searchable: self.kind() != BookKind::Comic })
    }

    fn on_top_drawer_book(&mut self, action: TopDrawerBookAction, cx: &mut EventCx) -> Action {
        match action {
            TopDrawerBookAction::CloseBook => match self.close() {
                Ok(()) => Action::Pop,
                Err(e) => {
                    cx.toast(e.to_string(), None);
                    Action::None
                }
            },
            TopDrawerBookAction::Search => {
                self.open_search(None, cx);
                Action::None
            }
        }
    }

    fn top_drawer_opened(&mut self) {
        self.koreader_answer(koreader::Answer::Stay, None);
        // Settings opens from the drawer: a pending text or layout save would
        // otherwise be written over what it changes. A failure shows in the pill.
        let _ = self.flush_text_settings();
        if matches!(self.overlay, Overlay::Menu(_)) {
            self.overlay = Overlay::None;
        }
    }

    fn draw(&mut self, cx: &mut DrawCx) {
        if self.waiting_for_open() {
            return;
        }
        let t = cx.theme;
        // The clock and battery change only with the reader's own redraws
        // (a new page, closing an overlay, wake), never with a battery poll
        // alone. The layout screen shows them live.
        let bare = matches!(self.overlay, Overlay::None);
        if self.bars.live_due || bare && !self.bars.drawn_bare || matches!(self.overlay, Overlay::Layout(_)) {
            self.bars.clock = crate::clock::LocalTime::now();
            self.bars.battery = cx.battery;
            self.bars.live_due = false;
        }
        self.bars.drawn_bare = bare;
        if let Overlay::ImageViewer(viewer) = &mut self.overlay {
            viewer.draw(cx);
            return;
        }
        if let Overlay::Layout(view) = &self.overlay {
            // Full screen: the page underneath isn't drawn.
            let data = bar_data(
                &self.toc,
                &self.metadata,
                &self.page_map,
                self.shown.as_deref(),
                self.target,
                self.pages,
                &self.bars,
            );
            view.draw(cx, &data);
            return;
        }
        if let Some(page) = &self.shown {
            if page.dark == self.dark {
                match page.color {
                    crate::gfx::ColorMode::Gray8 => cx.canvas.set_gray(&page.pixels),
                    crate::gfx::ColorMode::Color32 => cx.canvas.set_rgba_opaque(&page.pixels),
                }
            }
            let layout = &self.settings.page_layout;
            if layout.top.on || layout.bottom.on || layout.progress != crate::page_layout::ProgressLine::Off {
                let started = Instant::now();
                let font_px = self.settings.typography.font_px(t.dpi);
                let geometry = layout.geometry(self.screen.w, self.screen.h, t.dpi, font_px);
                let data = bar_data(
                    &self.toc,
                    &self.metadata,
                    &self.page_map,
                    Some(page),
                    self.target,
                    self.pages,
                    &self.bars,
                );
                bars::draw(cx, layout, &geometry, &data);
                log::debug!("bars drawn in {} us", started.elapsed().as_micros());
            }
        } else if let Some(error) = &self.error {
            let width = self.screen.w - 2 * t.margin;
            let r = Rect::new(t.margin, self.screen.h / 2 - t.mm(10.0), width, t.mm(20.0));
            cx.paragraph(error, t.body, r, HAlign::Center);
        } else {
            cx.line("Opening book…", t.heading, self.screen.inset(t.margin), HAlign::Center);
        }
        let matching_page = self.shown.as_ref().is_some_and(|p| p.dark == self.dark);
        if let Some(page) = &self.shown
            && page.dark == self.dark
        {
            // About 0.2 mm on gray screens, half as thick again in colour so
            // a line reads at Kaleido's half-resolution colour.
            let line = t.mm(0.2).max(1);
            let line = if cx.canvas.mode() == crate::gfx::ColorMode::Color32 { line * 3 / 2 } else { line };
            crate::document::thread::Paint::draw(&page.painted, cx.canvas, line);
        }
        if matching_page && let Some((_, rects)) = &self.highlight {
            for rect in rects {
                cx.canvas.invert_rect(*rect);
            }
        }
        // Looked up at draw time, so toggling never renders the page again.
        let mark = self.mark_rect(t);
        if self.page_bookmarked() {
            cx.icons.draw(cx.canvas, Icon::BookmarkRibbon, mark, INK);
        }
        if std::mem::take(&mut self.mark_fast) && bare {
            cx.hint(mark, RefreshMode::Fast);
        }
        if let Some(bar) = &mut self.extension {
            bar.draw(cx, self.target, self.pages, self.selection.busy() || self.laying_out);
        }
        // After the bar, so a handle over its buttons stays visible.
        if matching_page {
            self.selection.draw(cx, self.handle_cover(t));
        }
        // Folded, the search bar shows in the bottom bar's band (the page
        // bars' geometry), or on the bottom edge; with no page there is
        // nothing to fold onto.
        if !self.selection.extending
            && let Some(bar) = &mut self.search_bar
            && (!bar.folded() || self.shown.is_some())
        {
            let font_px = self.settings.typography.font_px(t.dpi);
            let geometry = self.settings.page_layout.geometry(self.screen.w, self.screen.h, t.dpi, font_px);
            bar.place_folded(geometry.bottom_bar);
            bar.draw(cx, &self.search);
        }
        self.back_rect = Rect::default();
        if self.back_visible() {
            // Over the bottom margin, where the search bar sits.
            let pill = Toast { text: self.back_label(), icon: Some(Icon::ArrowLeft), until: Instant::now() };
            self.back_rect = pill.draw_above(cx, self.screen.bottom() - t.mm(1.5));
        }
        if self.koreader_card_visible()
            && let Some(card) = self.koreader.card()
        {
            card.draw(cx);
        }
        match &mut self.overlay {
            Overlay::None => {}
            Overlay::Menu(menu) => {
                let page = menu.progress.value as usize;
                let title = reader::chapter(&self.toc, page).map(|i| self.toc[i].title.as_str()).unwrap_or("Book");
                // The same percentage as the bars and Home, for the page on screen.
                let percent = (self.shown.as_ref())
                    .filter(|p| p.number == page)
                    .map(|p| reader::bars::book_percent(p.number, self.pages, p.progress));
                let laid_out = !self.laying_out && self.layout_at.is_none();
                let on = self.shown.as_ref().is_some_and(|p| self.annotations.bookmarked(p.number));
                menu.set_bookmark(on, laid_out && !self.annotations.checking());
                menu.draw(cx, title, self.pages, percent, laid_out);
            }
            Overlay::Text(sheet) => sheet.draw(cx, &self.settings.typography),
            Overlay::PageView(sheet) => sheet.draw(cx),
            Overlay::Layout(_) => {}
            Overlay::Fonts(fonts) => fonts.draw(cx),
            Overlay::Contents(contents) => contents.draw(cx),
            Overlay::Lookup(lookup) => lookup.draw(cx),
            Overlay::SelectionActions(actions) => actions.draw(cx),
            Overlay::Search(view) => view.draw(cx, &self.search, &self.toc, self.cache.generation),
            Overlay::Highlights(view) => view.draw(cx, &self.annotations, &self.page_map),
            Overlay::Footnote(note) => note.draw(cx),
            Overlay::RemoveBookmark(confirm) => confirm.draw(cx),
            Overlay::Install(sheet) => sheet.draw(cx),
            Overlay::End(sheet) => sheet.draw(cx),
            Overlay::ImageViewer(_) => {}
        }
        // Without a page, the centred message above is the only one.
        let settings_failed = self.settings_save_pending && self.settings_save_at.is_none();
        if self.shown.is_some()
            && (self.layout_notice() || self.error.is_some() || self.save_error.is_some() || settings_failed)
        {
            let message = self
                .error
                .as_deref()
                .or(self.save_error.as_ref().map(|_| "Couldn't save your place"))
                .or(settings_failed.then_some("Couldn't save text settings"))
                .unwrap_or("Laying out…");
            // Styled like the back pill, its top where the plain line's was.
            let pill = Toast { text: message.to_owned(), icon: None, until: Instant::now() };
            pill.draw_above(cx, t.mm(26.0));
        }
    }
    /// Page buttons turn pages in plain reading, like a tap on a page-turn
    /// zone, and page an open list or card as a swipe on it would; over a
    /// selection or other overlays they do nothing.
    fn on_key(&mut self, key: KeyAction, cx: &mut EventCx) -> Action {
        if self.koreader_card_visible() {
            self.koreader_answer(koreader::Answer::Stay, Some(cx));
        }
        // Over the end-of-book sheet, back closes it and turns back.
        if matches!(self.overlay, Overlay::End(_)) {
            if key.step() < 0 {
                self.overlay = Overlay::None;
                cx.redraw();
                self.step(key.step(), cx);
            }
            return Action::None;
        }
        let paged = match &mut self.overlay {
            Overlay::None => {
                if self.selection.selected.is_none() && !self.selection.extending && self.extension.is_none() {
                    self.step(key.step(), cx);
                }
                false
            }
            Overlay::Contents(contents) => contents.on_key(key),
            Overlay::Fonts(fonts) => fonts.on_key(key),
            Overlay::Search(view) => view.on_key(key, &mut self.search),
            Overlay::Highlights(view) => view.on_key(key),
            Overlay::Lookup(lookup) => lookup.on_key(key, cx.theme),
            Overlay::Footnote(note) => note.on_key(key),
            _ => false,
        };
        if paged {
            cx.redraw();
        }
        Action::None
    }
    fn on_gesture(&mut self, g: Gesture, cx: &mut EventCx) -> Action {
        let action = self.gesture(g, cx);
        // Menus, selection and lookups interrupt reading: the page shown
        // now isn't timed for reading speed.
        if !matches!(self.overlay, Overlay::None) || self.selection.selected.is_some() || self.selection.extending {
            self.bars.sampler.reset();
        }
        action
    }
    fn begin_batch(&mut self) {
        self.batching = true;
    }
    fn finish_batch(&mut self, cx: &mut EventCx) {
        self.batching = false;
        if self.pending_turn {
            self.commit_turn(cx);
        }
    }
    fn busy(&self) -> bool {
        self.annotations.resolving
            || self.koreader.busy()
            || self.language.busy()
            || self.annotations.paint_pending
            || self.annotations.importing
            || self.annotations.exporting
            || self.annotations.pending
            || self.annotations.service.is_some() && !self.annotations.ready && self.annotations.load_error.is_none()
            || matches!(&self.overlay, Overlay::Lookup(lookup) if lookup.busy())
            || matches!(&self.overlay, Overlay::Search(_)) && self.search.running()
            || self.highlight_pending.is_some()
            || self.link_pending.is_some()
            || self.image_pending.is_some()
            || self.jump != 0
            || self.selection.busy()
            || self.laying_out
            || self.layout_at.is_some()
            || self.shown.as_ref().is_some_and(|p| !self.is_target(p) || p.dark != self.dark)
    }
    fn deadline(&self) -> Option<Instant> {
        let step = match &self.overlay {
            Overlay::Text(s) => s.deadline(),
            Overlay::PageView(s) => s.deadline(),
            Overlay::Layout(view) => view.deadline(),
            _ => None,
        };
        [
            self.layout_at,
            self.notice_at,
            step,
            self.opening_notice_at,
            self.dictionary_prepare_at,
            self.language.detect_at,
            self.settings_save_at,
        ]
        .into_iter()
        .flatten()
        .min()
    }
    fn has_idle_work(&self) -> bool {
        matches!(&self.overlay, Overlay::Lookup(lookup) if lookup.paginating())
    }
    fn on_idle(&mut self, text: &mut crate::gfx::TextRenderer) -> bool {
        if let Overlay::Lookup(lookup) = &mut self.overlay { lookup.on_idle(text) } else { false }
    }
    fn on_tick(&mut self, cx: &mut EventCx) -> Action {
        let typography = self.settings.typography.clone();
        if let Overlay::Text(s) = &mut self.overlay
            && s.on_tick(cx.now, &mut self.settings.typography)
        {
            self.text_changed(&typography);
            cx.redraw();
        }
        if let Overlay::PageView(s) = &mut self.overlay
            && let Some(mut view) = self.pdf.clone()
            && s.on_tick(cx.now, &mut view)
        {
            self.pdf_changed(view);
            cx.redraw();
        }
        if let Overlay::Layout(view) = &mut self.overlay
            && view.on_tick(cx.now)
        {
            cx.redraw();
        }
        // A failure shows in the pill.
        if self.settings_save_at.is_some_and(|t| cx.now >= t) && self.flush_text_settings().is_err() {
            cx.redraw();
        }
        if self.opening_notice_at.is_some_and(|t| cx.now >= t) {
            self.opening_notice_at = None;
            if self.shown.is_none() && self.error.is_none() {
                cx.refresh(self.screen, RefreshMode::Ui);
            }
        }
        if self.dictionary_prepare_at.is_some_and(|t| cx.now >= t) {
            self.dictionary_prepare_at = None;
            let selection = self.dictionary_selection(&self.store.book(&self.id));
            self.dictionary_service().prepare(selection);
        }
        if self.language.detect_at.is_some_and(|t| cx.now >= t) {
            self.language.detect_at = None;
            self.start_language_detection();
        }
        if self.layout_at.is_some_and(|t| cx.now >= t) {
            // Over the Text sheet, a preview: partial where the book allows.
            let preview = self.trying_text();
            if preview {
                self.trying = true;
                if !self.notice_shown {
                    self.notice_at.get_or_insert(cx.now + LAYOUT_NOTICE_DELAY);
                }
            }
            self.send_layout(preview);
        }
        if self.notice_at.is_some_and(|t| cx.now >= t) {
            self.notice_at = None;
            if self.laying_out || self.layout_at.is_some() {
                self.notice_shown = true;
                cx.redraw();
            }
        }
        Action::None
    }
    fn on_return(&mut self, cx: &mut EventCx) {
        if self.store.settings_saves() != self.settings_seen {
            let saved = self.store.settings();
            self.sync_settings(&saved);
            cx.redraw();
        }
    }
    fn on_background(&mut self, cx: &mut EventCx) {
        if self.store.settings_saves() != self.settings_seen {
            // Settings (perhaps opened over this book) saved: apply what the
            // reader reads from them on its own.
            let saved = self.store.settings();
            self.sync_settings(&saved);
        }
        if let Overlay::Lookup(lookup) = &mut self.overlay {
            lookup.receive(cx);
        }
        let bookmarked = self.page_bookmarked();
        if self.annotations.drain(self.cache.generation, &self.worker, cx) {
            if let Overlay::Highlights(view) = &mut self.overlay {
                view.refresh_keep(&self.annotations, &self.page_map, cx.theme);
            }
            self.redraw_for_annotations(bookmarked, cx);
        }
        if let Some(result) = self.annotations.koreader.take() {
            self.koreader_checked(result);
        }
        self.receive_language();
        let had_error = self.save_error.is_some();
        for result in self.persistence.drain() {
            self.save_error = result.err().map(|e| format!("{e:#}"));
            if self.save_error.is_some() {
                // Report even a failure followed by a successful later save
                // in this same batch of worker replies.
                cx.toast("Couldn't save your place", None);
            }
        }
        // A failure that persists stays in the pill `draw` shows; it isn't toasted again on every wakeup.
        if had_error && self.save_error.is_none() {
            cx.redraw();
        }
    }
    fn on_text_input(&mut self, input: &crate::platform::TextInput, cx: &mut EventCx) -> bool {
        match &mut self.overlay {
            Overlay::Lookup(lookup) => lookup.on_text_input(input, cx),
            Overlay::Highlights(view) => {
                let (consumed, event) = view.input(input);
                if consumed {
                    cx.redraw();
                }
                if let Some(event) = event {
                    self.annotation_event(event, cx);
                }
                consumed
            }
            Overlay::Search(view) => {
                let (consumed, event) = view.on_text_input(input);
                if consumed {
                    cx.redraw();
                }
                if let Some(event) = event {
                    self.on_search(event, cx);
                }
                consumed
            }
            _ => false,
        }
    }
    fn take_page_turn(&mut self) -> bool {
        std::mem::take(&mut self.turned)
    }
    fn after_present(&mut self) {
        if self.shown.is_some()
            && let Some(started) = self.opened_at.take()
        {
            log::info!("startup stage: book first page requested elapsed_us={}", started.elapsed().as_micros());
            let at = Instant::now() + DICTIONARY_PREPARE_DELAY;
            // Nothing is looked up in a PDF.
            self.dictionary_prepare_at = self.pdf.is_none().then_some(at);
            if self.language.needs_detection() {
                self.language.detect_at = Some(at);
            }
        }
        self.save();
        self.track_reading(Moment::now());
    }
    fn set_covered(&mut self, covered: bool) {
        self.covered = covered;
        if covered {
            self.stats.pause(Moment::now());
        }
    }
    fn on_sleep(&mut self) {
        self.stop_pending();
        // Tried settings are laid out in full, not waited for.
        if self.trying_text() {
            self.close_text();
        }
        // Failures stay pending and show after wake; the log keeps them too.
        if let Err(e) = self.save_all() {
            log::error!("saving before sleep: {e:#}");
        }
        // Sleep interrupts reading; after wake the bars show the new time.
        self.bars.sampler.reset();
        self.bars.live_due = true;
        // Dropping the controls cancels held steppers and slider drags. An open
        // note editor stays, so typed text survives sleep.
        if !matches!(&self.overlay, Overlay::Highlights(view) if view.editing_note()) {
            self.overlay = Overlay::None;
        }
    }
    fn on_quit(&mut self) -> anyhow::Result<()> {
        self.stop_pending();
        self.save_all_and_dictionary()
    }
}

/// The reader's own sheets, for `screens/fit_tests.rs`.
#[cfg(test)]
pub(super) fn fit_samples(t: &Theme, screen: Rect) -> Vec<crate::ui::fit::Parts> {
    let mut samples = end::fit_samples(t, screen);
    samples.extend(koreader::fit_samples(t, screen));
    samples
}

#[cfg(test)]
mod tests;
