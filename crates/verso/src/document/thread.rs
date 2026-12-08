//! The only thread that touches crengine and the open PDF's MuPDF context
//! (`Book`). Results carry a book/layout generation.
//!
//! Startup waits for `Command::Start` (sent after the first frame) before
//! registering fonts. Rendered pages reuse buffers from a bounded `PixelPool`
//! (at most 4 buffers / 32 MiB) and closing a book drops pooled buffers and
//! calls `malloc_trim(0)` so glibc returns freed arenas to the OS. Before any
//! book open, `prelayout.before_open` kills any idle pre-layout child and
//! reloads crengine's cache index if a run started laying out a book. An open
//! or relayout sends `Reply::Opened` and the first page. `Opened` carries the
//! page map when the book has one (a publisher's, or one kept in the cache) or
//! book pages show (`book_pages`, built first); otherwise the reader asks for
//! it with `Command::PageMap` after its first prefetches. Search and
//! annotation resolution run in bounded slices so user turns stay responsive. Checked annotations survive a
//! relayout (crengine keeps them as DOM positions): pages keep painting them,
//! and resolving the same records again only finds their new pages.
//! Text previews (`Command::Layout` with `preview`) use crengine's partial
//! layout where the book allows it; the next full layout ends it, and any other
//! command for that layout gets that full layout first. A prefetched page
//! yields to a turn queued behind it (dropped; the reader asks again) and
//! to a `Close`, `Layout`, `Contrast` or `Position` waiting behind the
//! prefetches (see `schedule`); a `Position` drops the prefetches it overtook.
//!
//! This file holds `Worker`, `Command`, `Reply` and the command loop;
//! `pool.rs` the page buffer pool, `paint.rs` pages, highlight bands and
//! requests, `render.rs` the open book and page drawing, and
//! `placement.rs` checking saved annotations.
mod paint;
mod placement;
mod pool;
mod render;

use super::pdf::{self, PdfDocument, PdfView};
use super::prelayout::{self, Job, Runner};
use super::{
    CreDocument, CreEngine, Document, FontFace, Layout, Link, Metadata, Opening, PageMap, Paths, Position, SearchBatch,
    SearchStatus, Selection, SelectionQuery, TextLine, TocEntry, Typography, ViewerImage,
};
use crate::annotations::{Annotation, Color as MarkColor, Kind, Style};
use crate::geom::Rect;
use crate::gfx::{ColorMode, highlight_gray};
use crate::library::format::BookFormat;
use crate::lock::MutexExt;
use crate::page_layout::PageLayout;
use crate::platform::Waker;
use anyhow::Result;
pub use paint::{
    ImageRequest, LinkRequest, LocateRequest, OpeningRequest, Page, Paint, Resolved, SearchRequest, SelectionRequest,
    SharedFonts,
};
use placement::{Painted, resolve_pdf, restyle, same_checks};
pub(in crate::document) use placement::{holds, place};
use pool::{PixelPool, pixel_bytes};
pub(in crate::document) use render::image_reply;
use render::{Book, render};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::ops::Deref;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Engine time per search step before the queue is checked again.
const SEARCH_SLICE: Duration = Duration::from_millis(60);
/// About how many characters of a page's opening words a page bookmark keeps.
pub const OPENING_CHARS: usize = 80;
/// Hitless progress replies are sent at most this often.
const SEARCH_PROGRESS: Duration = Duration::from_millis(300);
/// In `Command::Page`, the last part of the page, whatever its part count.
pub const LAST_PART: usize = usize::MAX;

struct Resolution {
    started: Instant,
    generation: u64,
    revision: u64,
    records: Vec<Annotation>,
    fingerprint: String,
    next: usize,
    found: Vec<Resolved>,
    /// A preview's page bookmarks that resolved, with their opening words.
    openings: Vec<(usize, Opening)>,
    preview: bool,
    /// The records are the ones the last full check accepted in this open
    /// book: their kept ranges are only located again.
    reuse: bool,
}
pub enum Command {
    /// Checks saved annotations against the current layout. A bookmark on a
    /// page without text holds only while the book's content `fingerprint`
    /// matches the one it was saved with.
    Resolve {
        generation: u64,
        revision: u64,
        records: Vec<Annotation>,
        fingerprint: String,
        preview: bool,
    },
    /// A page's opening words for a new page bookmark; replies with `Reply::Opening`.
    Opening(OpeningRequest),
    Select {
        request: SelectionRequest,
        query: SelectionQuery,
    },
    /// Where a tapped link leads; replies with `Reply::Link`.
    Link(LinkRequest),
    /// Decodes an image for the viewer; replies with `Reply::Image`.
    Image(ImageRequest),
    /// The page holding `position`; replies with `Reply::Located`.
    Locate {
        request: LocateRequest,
        position: Position,
    },
    /// Replaces any running search. Steps interleave with other commands.
    Search {
        request: SearchRequest,
        query: String,
    },
    CancelSearch,
    Open {
        generation: u64,
        path: PathBuf,
        /// The library's language for the book, for hyphenation when the
        /// book declares none.
        language: String,
        layout: Layout,
        typography: Typography,
        page: PageLayout,
        position: Position,
        /// The progress saved with `position`.
        progress: u32,
        /// How a PDF is shown (the defaults when None); ignored for books.
        pdf: Option<PdfView>,
        /// The bars or page labels show book pages: the page map is built
        /// for `Reply::Opened`. Otherwise `Opened` carries only a map the
        /// book already has, and the reader asks for the rest with
        /// `Command::PageMap` (building a synthetic map can take seconds).
        book_pages: bool,
    },
    /// Lays the book out again at `position` (its current place when
    /// empty) and replies with `Reply::Opened` and `Reply::Page`.
    Layout {
        generation: u64,
        typography: Typography,
        page: PageLayout,
        position: Position,
        /// A PDF's new view, crop or contrast; ignored for books.
        pdf: Option<PdfView>,
        /// Trying text settings: where the book allows partial layout, lays
        /// out only the section shown, anchored at `position`, and replies
        /// with `Reply::Preview` alone. The next `preview: false` layout (or
        /// any other command for this layout) ends it with one full layout.
        preview: bool,
        /// As in `Command::Open`.
        book_pages: bool,
    },
    Page {
        generation: u64,
        number: usize,
        /// The part of a PDF page (0 for books); `LAST_PART` for its last.
        part: usize,
        dark: bool,
        /// A neighbour drawn ahead of a turn. It yields to a turn queued
        /// behind it (dropped, with `Reply::PrefetchDropped`) and to
        /// `Close`, `Layout`, `Contrast` and `Position` (they go first;
        /// a `Position` drops it).
        prefetch: bool,
    },
    /// Builds the page map of this layout (a synthetic one when the book has
    /// none) and replies with `Reply::PageMap`. Skipped when a newer layout
    /// or open is queued.
    PageMap {
        generation: u64,
    },
    /// Draws the following pages at this `Typography::contrast`, in the
    /// same layout and generation.
    Contrast(i32),
    /// Replies with `Jumped` carrying `jump`, whatever page holds the position.
    Position {
        generation: u64,
        position: Position,
        jump: u64,
    },
    Close,
    /// Lays out the books likely to be opened next in a background process
    /// at these settings. Closes the open book first; a
    /// run at other settings is replaced. Send only while no reader is open.
    Prelayout {
        layout: Layout,
        typography: Typography,
        page: PageLayout,
    },
    /// Stops a background layout at once (sleep).
    StopPrelayout,
    /// From the thread reading a background layout's reports.
    PrelayoutEvent(prelayout::Event),
    /// Loads fonts and hyphenation, once the first frame is on screen. A
    /// command sent before it, such as opening a book at once, loads them first.
    Start,
    Shutdown,
}
pub enum Reply {
    Resolved {
        generation: u64,
        revision: u64,
        entries: Vec<Resolved>,
        /// The page bookmarks that took their opening words (by index into
        /// the records): a preview's that resolved, or saved ones that
        /// awaited them (`Annotation::awaits_opening`).
        openings: Vec<(usize, Opening)>,
        preview: bool,
        /// The `Page::annotation_revision` of pages painted with these
        /// records: the revision of the resolution that last checked them.
        /// Resolving the same records again (after a relayout) only locates
        /// them, so pages painted since that check stay current.
        painted: u64,
    },
    Selection {
        request: SelectionRequest,
        result: Result<Option<Selection>, String>,
    },
    Link {
        request: LinkRequest,
        result: Result<Option<Link>, String>,
    },
    Image {
        request: ImageRequest,
        result: Result<ViewerImage, String>,
    },
    Opening {
        request: OpeningRequest,
        result: Result<Opening, String>,
    },
    /// The page holding the position and the progress at its top
    /// (0–10000), or None when the position isn't in the book.
    Located {
        request: LocateRequest,
        found: Option<(usize, u32)>,
    },
    Fonts(Vec<FontFace>),
    Opened {
        generation: u64,
        metadata: Metadata,
        toc: Vec<TocEntry>,
        /// Empty when the book has none yet and book pages don't show: the
        /// reader asks with `Command::PageMap` (see `Command::Open`).
        page_map: PageMap,
        pages: usize,
        current: usize,
        /// The part of `current` shown first (0 for books).
        part: usize,
        /// Opening: the saved position isn't in the book, so it opened at
        /// the start. Always false after a relayout.
        lost: bool,
        /// A PDF's view, with its crop computed if it had none; None for books.
        pdf: Option<PdfView>,
    },
    /// Sent once per open, after the first page: the book's text length and
    /// the text offsets of chapter starts (top two TOC levels), by position.
    TextMap {
        generation: u64,
        map: Arc<crate::reader::TextMap>,
    },
    /// The page map `Command::PageMap` asked for; not sent when empty.
    PageMap {
        generation: u64,
        map: PageMap,
    },
    Page(Arc<Page>),
    /// The page at the anchor in a partial layout (`Command::Layout` with
    /// `preview`): its number, position and progress belong to no full
    /// layout, so it doesn't move the reader.
    Preview(Arc<Page>),
    PageFailed {
        generation: u64,
        number: usize,
        message: String,
    },
    /// A prefetch dropped for a turn or a `Position` queued behind it: not
    /// drawn, so the reader can ask for it again.
    PrefetchDropped {
        generation: u64,
        number: usize,
        part: usize,
    },
    Jumped {
        jump: u64,
        page: Arc<Page>,
    },
    Search {
        request: SearchRequest,
        result: Result<SearchBatch, String>,
    },
    Error {
        generation: u64,
        message: String,
    },
}
pub struct Worker {
    waker: Waker,
    tx: mpsc::Sender<Command>,
    rx: RefCell<mpsc::Receiver<Reply>>,
    join: Option<JoinHandle<()>>,
    fonts: RefCell<Vec<FontFace>>,
    shared_fonts: SharedFonts,
    dark: Arc<AtomicBool>,
}
impl Worker {
    pub fn new(paths: Paths, dpi: u32, color: ColorMode, waker: Waker) -> Self {
        Self::spawn(paths, dpi, color, waker, None)
    }
    /// A book thread on an engine already started (crengine is one per process).
    #[cfg(test)]
    pub fn with_engine(engine: CreEngine, paths: Paths, dpi: u32, color: ColorMode, waker: Waker) -> Self {
        Self::spawn(paths, dpi, color, waker, Some(engine))
    }
    fn spawn(paths: Paths, dpi: u32, color: ColorMode, waker: Waker, engine: Option<CreEngine>) -> Self {
        let (tx, commands) = mpsc::channel();
        let (results, rx) = mpsc::channel();
        let thread_waker = waker.clone();
        // For the background layout's report reader.
        let own = tx.clone();
        let dark = Arc::new(AtomicBool::new(false));
        let worker_dark = dark.clone();
        let shared_fonts: SharedFonts = Arc::new(Mutex::new(None));
        let worker_fonts = shared_fonts.clone();
        let join = std::thread::Builder::new()
            .name("verso-book".into())
            .spawn(move || {
                let send = |r| {
                    let _ = results.send(r);
                    thread_waker.wake();
                };
                // Registering the fonts takes 0.5–0.8 s on the Kindle; waiting
                // for the first frame keeps it from competing with drawing it.
                let first = match commands.recv() {
                    Ok(Command::Start) => None,
                    Ok(Command::Shutdown) | Err(_) => return,
                    Ok(command) => Some(command),
                };
                let mut prelayout = Runner::new(paths.cache.as_deref());
                let engine = engine.map_or_else(|| CreEngine::new(paths, dpi), Ok);
                let engine = match engine {
                    Ok(e) => e,
                    Err(e) => {
                        *worker_fonts.lock_unpoisoned() = Some(Vec::new());
                        send(Reply::Error { generation: 0, message: format!("Book engine: {e:#}") });
                        return;
                    }
                };
                let fonts = engine.fonts().to_vec();
                *worker_fonts.lock_unpoisoned() = Some(fonts.clone());
                send(Reply::Fonts(fonts));
                let font_hash = engine.font_hash();
                let mut doc: Option<Book> = None;
                let mut pool: Option<Arc<PixelPool>> = None;
                // The open book's file and page size, for the pre-layout record.
                let mut open_book: Option<(PathBuf, Layout)> = None;
                let mut generation = 0;
                let mut dimensions = (0, 0);
                // Commands taken from the queue ahead of their turn.
                let mut pending: VecDeque<Command> = first.into_iter().collect();
                // The text settings (and `book_pages`) of the last preview
                // while partial layout is on.
                let mut partial: Option<(Typography, PageLayout, bool)> = None;
                // The last `Open` or `Layout`'s `book_pages`.
                let mut map_first = false;
                let mut resolution: Option<Resolution> = None;
                // The records the last full check accepted, painted on pages
                // as `annotation_revision`. A relayout keeps them: crengine's
                // kept ranges are DOM positions, valid in any layout.
                let mut annotations = Painted::default();
                let mut annotation_revision = 0;
                let mut checked_fingerprint = String::new();
                // (request, last reply, started, hits so far)
                let mut search: Option<(SearchRequest, Instant, Instant, usize)> = None;
                // The open book's contents: a PDF's page numbers don't change
                // with its view, so its relayouts reuse them.
                let mut contents: Vec<TocEntry> = Vec::new();
                loop {
                    let command = match pending.pop_front() {
                        Some(command) => command,
                        // A running search steps only while no command waits.
                        None if search.is_some() || resolution.is_some() => match commands.try_recv() {
                            Ok(command) => command,
                            Err(mpsc::TryRecvError::Empty) => {
                                if let (Some(task), Some(d)) = (&mut resolution, doc.as_mut().and_then(Book::cre)) {
                                    let started = Instant::now();
                                    while task.reuse
                                        && task.next < task.records.len()
                                        && started.elapsed() < Duration::from_millis(12)
                                    {
                                        match d.annotation_kept(task.next) {
                                            Some((index, page, last)) => {
                                                task.next += 1;
                                                task.found.push(Resolved { index, page: Some(page), last });
                                            }
                                            None => task.next = task.records.len(),
                                        }
                                    }
                                    while !task.reuse
                                        && task.next < task.records.len()
                                        && started.elapsed() < Duration::from_millis(12)
                                    {
                                        let i = task.next;
                                        task.next += 1;
                                        // A bulk-imported page bookmark takes its
                                        // opening words now and is then checked
                                        // like any other.
                                        if !task.preview && task.records[i].awaits_opening() {
                                            match place(d, &mut task.records[i], &task.fingerprint) {
                                                Some(o) => task.openings.push((i, o)),
                                                None => {
                                                    task.found.push(Resolved { index: i, page: None, last: 0 });
                                                    continue;
                                                }
                                            }
                                        }
                                        let a = &task.records[i];
                                        // An imported page bookmark has only its
                                        // position: it resolves when the position
                                        // is in this book, and takes its opening
                                        // words from there.
                                        if task.preview && a.kind == Kind::Bookmark {
                                            let opening = d.opening_at(&a.range.start, OPENING_CHARS).ok();
                                            let page = opening.as_ref().and_then(|_| {
                                                d.go_to_position(&a.range.start).ok().map(|_| d.current_page())
                                            });
                                            if let (Some(o), Some(_)) = (opening, page) {
                                                task.openings.push((i, o));
                                            }
                                            task.found.push(Resolved { index: i, page, last: page.unwrap_or(0) });
                                            continue;
                                        }
                                        let pages = holds(d, a, &task.fingerprint)
                                            .then(|| {
                                                if task.preview {
                                                    d.go_to_position(&a.range.start).ok().map(|_| {
                                                        let page = d.current_page();
                                                        (page, page)
                                                    })
                                                } else {
                                                    d.annotation_keep(i, a.kind == Kind::Highlight).ok()
                                                }
                                            })
                                            .flatten();
                                        task.found.push(Resolved {
                                            index: i,
                                            page: pages.map(|p| p.0),
                                            last: pages.map_or(0, |p| p.1),
                                        });
                                    }
                                    if task.next == task.records.len() {
                                        let mut task = resolution.take().unwrap();
                                        if task.reuse {
                                            restyle(&task.records, task.revision, &mut annotations, &mut annotation_revision);
                                            // Already in reading order; the records
                                            // the check rejected follow, unresolved.
                                            let mut held = vec![false; task.records.len()];
                                            for e in &task.found {
                                                held[e.index] = true;
                                            }
                                            task.found.extend(
                                                (0..held.len())
                                                    .filter(|&i| !held[i])
                                                    .map(|index| Resolved { index, page: None, last: 0 }),
                                            );
                                        } else if !task.preview {
                                            let order = d.annotation_finish(task.records.len());
                                            let mut ranks = vec![usize::MAX; task.records.len()];
                                            for (rank, index) in order.into_iter().enumerate() {
                                                ranks[index] = rank;
                                            }
                                            task.found.sort_by_key(|e| ranks[e.index]);
                                            annotation_revision = task.revision;
                                            annotations = Painted::new(task.records);
                                            checked_fingerprint = task.fingerprint;
                                        }
                                        log::info!(
                                            "annotation resolution: count={} unresolved={} preview={} reused={} elapsed_us={}",
                                            task.found.len(),
                                            task.found.iter().filter(|e| e.page.is_none()).count(),
                                            task.preview,
                                            task.reuse,
                                            task.started.elapsed().as_micros()
                                        );
                                        send(Reply::Resolved {
                                            generation: task.generation,
                                            revision: task.revision,
                                            entries: task.found,
                                            openings: task.openings,
                                            preview: task.preview,
                                            painted: annotation_revision,
                                        });
                                    }
                                    continue;
                                }
                                if let (Some((request, sent, started, found)), Some(d)) =
                                    (&mut search, doc.as_mut().map(Book::doc))
                                {
                                    let result = d.search_step(SEARCH_SLICE).map_err(|e| format!("{e:#}"));
                                    let running = matches!(&result, Ok(b) if b.status == SearchStatus::Searching);
                                    let hits = result.as_ref().map_or(0, |b| b.hits.len());
                                    *found += hits;
                                    if !running {
                                        log::info!(
                                            "search finished: {} hits over {} pages in {:?}",
                                            found,
                                            d.page_count(),
                                            started.elapsed()
                                        );
                                    }
                                    if !running || hits > 0 || sent.elapsed() >= SEARCH_PROGRESS {
                                        *sent = Instant::now();
                                        send(Reply::Search { request: *request, result });
                                    }
                                    if !running {
                                        search = None;
                                    }
                                } else {
                                    search = None;
                                }
                                continue;
                            }
                            Err(mpsc::TryRecvError::Disconnected) => break,
                        },
                        None => match commands.recv() {
                            Ok(command) => command,
                            Err(_) => break,
                        },
                    };
                    let dark = worker_dark.load(Ordering::Acquire);
                    let mut dropped = Vec::new();
                    let scheduled =
                        schedule(command, &commands, &mut pending, dark, generation, partial.as_ref(), &mut dropped);
                    for (generation, number, part) in dropped {
                        send(Reply::PrefetchDropped { generation, number, part });
                    }
                    let Some(command) = scheduled else { continue };
                    if matches!(command, Command::Shutdown) {
                        break;
                    }
                    if matches!(
                        command,
                        Command::Open { .. } | Command::Layout { .. } | Command::Close | Command::Prelayout { .. }
                    ) {
                        search = None;
                        resolution = None;
                        if !matches!(command, Command::Layout { .. }) {
                            // The book closes: its partial layout was never saved,
                            // and a PDF relayout must not reuse its contents.
                            partial = None;
                            contents.clear();
                            annotations = Painted::default();
                            annotation_revision = 0;
                            checked_fingerprint.clear();
                        }
                    }
                    let mut opened = false;
                    let mut lost = false;
                    let result: Result<()> = (|| {
                        match command {
                            Command::Resolve { generation: g, revision, records, fingerprint, preview } => {
                                if g == generation
                                    && let Some(Book::Pdf(d)) = &mut doc
                                {
                                    let mut records = records;
                                    let (entries, openings) = resolve_pdf(d, &mut records, &fingerprint, preview);
                                    if !preview {
                                        annotation_revision = revision;
                                        annotations = Painted::new(records);
                                        checked_fingerprint = fingerprint;
                                    }
                                    send(Reply::Resolved {
                                        generation: g,
                                        revision,
                                        entries,
                                        openings,
                                        preview,
                                        painted: annotation_revision,
                                    });
                                } else if g == generation
                                    && let Some(d) = doc.as_mut().and_then(Book::cre)
                                {
                                    let reuse =
                                        !preview && fingerprint == checked_fingerprint && same_checks(&records, annotations.records());
                                    if !preview && !reuse {
                                        // Until it finishes, the engine holds none of the
                                        // checked records: pages paint none, and a
                                        // resolution dropped half-way can't be reused.
                                        d.annotation_clear();
                                        annotations = Painted::default();
                                        annotation_revision = 0;
                                        checked_fingerprint.clear();
                                    }
                                    resolution = Some(Resolution {
                                        started: Instant::now(),
                                        generation: g,
                                        revision,
                                        records,
                                        fingerprint,
                                        next: 0,
                                        found: vec![],
                                        openings: vec![],
                                        preview,
                                        reuse,
                                    });
                                }
                                return Ok(());
                            }
                            Command::Search { request, query } => {
                                search = None;
                                if request.generation == generation
                                    && let Some(d) = &mut doc
                                {
                                    match d.doc().search_start(&query) {
                                        Ok(()) => search = Some((request, Instant::now(), Instant::now(), 0)),
                                        Err(e) => send(Reply::Search { request, result: Err(format!("{e:#}")) }),
                                    }
                                }
                                return Ok(());
                            }
                            Command::PageMap { generation: g } => {
                                if g == generation
                                    && let Some(d) = &mut doc
                                {
                                    let map = timed_page_map(d);
                                    if !map.is_empty() {
                                        send(Reply::PageMap { generation: g, map });
                                    }
                                }
                                return Ok(());
                            }
                            Command::Contrast(contrast) => {
                                if let Some(d) = &mut doc {
                                    d.doc().set_contrast(contrast);
                                }
                                return Ok(());
                            }
                            Command::CancelSearch => {
                                search = None;
                                return Ok(());
                            }
                            Command::Link(request) => {
                                if request.generation == generation
                                    && let Some(d) = &mut doc
                                {
                                    let result = match d {
                                        Book::Cre(d) => d.link(request.page, request.link).map_err(|e| format!("{e:#}")),
                                        Book::Pdf(_) => Ok(None),
                                    };
                                    send(Reply::Link { request, result });
                                }
                                return Ok(());
                            }
                            Command::Image(request) => {
                                let cre = doc.as_mut().and_then(|d| match d {
                                    Book::Cre(c) => Some(c),
                                    Book::Pdf(_) => None,
                                });
                                if let Some(reply) = image_reply(cre, generation, request, color) {
                                    send(reply);
                                }
                                return Ok(());
                            }
                            Command::Locate { request, position } => {
                                if request.generation == generation
                                    && let Some(d) = &mut doc
                                {
                                    // Renders always go to their page, so the
                                    // engine's place can move here.
                                    let found = match d {
                                        Book::Cre(d) => d.go_to_position(&position).ok().map(|()| {
                                            let page = d.current_page();
                                            d.go_to_page(page);
                                            (page, d.page_progress())
                                        }),
                                        Book::Pdf(d) => d.locate(&position),
                                    };
                                    send(Reply::Located { request, found });
                                }
                                return Ok(());
                            }
                            Command::Opening(request) => {
                                if request.generation == generation
                                    && let Some(d) = &mut doc
                                {
                                    let result = match d {
                                        Book::Cre(d) => {
                                            let last = d.page_count().saturating_sub(1);
                                            d.go_to_page(request.page.min(last));
                                            if d.current_page() == request.page {
                                                d.page_opening(OPENING_CHARS).map_err(|e| format!("{e:#}"))
                                            } else {
                                                Err("The page is no longer in the book.".into())
                                            }
                                        }
                                        Book::Pdf(d) => {
                                            d.page_opening(request.page, OPENING_CHARS).map_err(|e| format!("{e:#}"))
                                        }
                                    };
                                    send(Reply::Opening { request, result });
                                }
                                return Ok(());
                            }
                            Command::Select { request, query } => {
                                if request.generation == generation
                                    && let Some(d) = &mut doc
                                {
                                    let result = d.doc().select(request.page, &query).map_err(|e| format!("{e:#}"));
                                    send(Reply::Selection { request, result });
                                }
                                return Ok(());
                            }
                            Command::Open {
                                generation: g,
                                path,
                                language,
                                layout,
                                typography,
                                page,
                                position,
                                progress,
                                pdf,
                                book_pages,
                            } => {
                                generation = g;
                                map_first = book_pages;
                                if let Some(old) = pool.take() {
                                    old.close();
                                }
                                if doc.take().is_some() {
                                    release_freed_memory();
                                }
                                open_book = None;
                                prelayout.before_open(&engine);
                                dimensions = (layout.width, layout.height);
                                let mut book = if matches!(BookFormat::from_path(&path), Some(BookFormat::Pdf | BookFormat::Comic)) {
                                    let near = pdf::parse_position(&position).map_or(0, |(page, _)| page);
                                    Book::Pdf(Box::new(PdfDocument::open(&path, dimensions, dpi, &page, pdf, near)?))
                                } else {
                                    if BookFormat::from_path(&path) == Some(BookFormat::Epub) {
                                        crate::library::epub::refuse_drm(&path)?;
                                    }
                                    let mut d = engine.open_with_language(&path, &language, &layout, Some((&typography, &page)))?;
                                    prelayout
                                        .laid_out(&prelayout::key(&layout, &typography, &page, dpi, font_hash), &path);
                                    open_book = Some((path, layout));
                                    d.remember_progress(position.clone(), progress);
                                    Book::Cre(d)
                                };
                                if !position.0.is_empty()
                                    && let Err(e) = book.doc().go_to_position(&position)
                                {
                                    log::warn!("{e}");
                                    lost = true;
                                }
                                pool = Some(PixelPool::new(pixel_bytes(dimensions, color)));
                                doc = Some(book);
                                opened = true;
                            }
                            Command::Layout { generation: g, typography, page, position, pdf, preview, book_pages } => {
                                generation = g;
                                map_first = book_pages;
                                if let Some(d) = &mut doc {
                                    // A preview in partial layout: no contents (reading
                                    // them would save the partial layout in the cache
                                    // file) and no pre-layout record.
                                    let previewed = match d.cre().filter(|_| preview) {
                                        Some(c) => {
                                            let anchor =
                                                if position.0.is_empty() { c.position()? } else { position.clone() };
                                            let partial_on = c.begin_partial(&anchor).unwrap_or_else(|e| {
                                                log::warn!("full layout for the preview: {e:#}");
                                                false
                                            });
                                            if partial_on {
                                                c.set_typography_partial(&typography, dpi, &page)?;
                                            }
                                            partial_on
                                        }
                                        None => false,
                                    };
                                    if previewed {
                                        partial = Some((typography, page, book_pages));
                                        if let Some(p) = &pool {
                                            send(Reply::Preview(render(
                                                d,
                                                g,
                                                None,
                                                dimensions,
                                                color,
                                                p,
                                                annotation_revision,
                                                &annotations,
                                                worker_dark.load(Ordering::Acquire),
                                            )?));
                                        }
                                        return Ok(());
                                    }
                                    if let Some(c) = d.cre().filter(|c| c.is_partial()) {
                                        // Moves the anchor; the full layout returns to it.
                                        if !position.0.is_empty()
                                            && let Err(e) = c.begin_partial(&position)
                                        {
                                            log::warn!("relayout keeps the preview's place: {e:#}");
                                        }
                                        partial = None;
                                        c.finish_partial(&typography, dpi, &page)?;
                                    } else {
                                        if let Book::Pdf(d) = d
                                            && let Some(view) = pdf
                                        {
                                            d.set_view(view);
                                        }
                                        // Before the opening page reached the reader, its anchor is
                                        // empty (or a lost saved place): keep the place it opened at.
                                        if !position.0.is_empty()
                                            && let Err(e) = d.doc().go_to_position(&position)
                                        {
                                            log::warn!("relayout keeps the current place: {e}");
                                        }
                                        d.doc().set_typography(&typography, dpi, &page)?;
                                    }
                                    if let Some((path, layout)) = &open_book {
                                        prelayout.laid_out(&prelayout::key(layout, &typography, &page, dpi, font_hash), path);
                                    }
                                }
                            }
                            Command::Page { generation: g, number, part, dark: req_dark, .. } => {
                                if g == generation
                                    && req_dark == worker_dark.load(Ordering::Acquire)
                                    && let (Some(d), Some(p)) = (&mut doc, &pool)
                                {
                                    match render(
                                        d,
                                        g,
                                        Some((number, part)),
                                        dimensions,
                                        color,
                                        p,
                                        annotation_revision,
                                        &annotations,
                                        worker_dark.load(Ordering::Acquire),
                                    ) {
                                        Ok(page) => send(Reply::Page(page)),
                                        Err(e) => {
                                            send(Reply::PageFailed { generation: g, number, message: format!("{e:#}") })
                                        }
                                    }
                                }
                                return Ok(());
                            }
                            Command::Position { generation: g, position, jump } => {
                                if g == generation
                                    && let (Some(d), Some(p)) = (&mut doc, &pool)
                                {
                                    d.doc().go_to_position(&position)?;
                                    let (number, part) = d.here();
                                    send(Reply::Jumped {
                                        jump,
                                        page: render(
                                            d,
                                            g,
                                            Some((number, part)),
                                            dimensions,
                                            color,
                                            p,
                                            annotation_revision,
                                            &annotations,
                                            worker_dark.load(Ordering::Acquire),
                                        )?,
                                    });
                                }
                                return Ok(());
                            }
                            Command::Close => {
                                let had_book = doc.take().is_some();
                                if let Some(old) = pool.take() {
                                    old.close();
                                }
                                if had_book {
                                    release_freed_memory();
                                }
                                open_book = None;
                                return Ok(());
                            }
                            Command::Prelayout { layout, typography, page } => {
                                // Its cache file is final before another process may touch it.
                                let had_book = doc.take().is_some();
                                if let Some(old) = pool.take() {
                                    old.close();
                                }
                                if had_book {
                                    release_freed_memory();
                                }
                                open_book = None;
                                let own = own.clone();
                                prelayout.start(&Job { layout, typography, page, dpi, font_hash }, move |event| {
                                    let _ = own.send(Command::PrelayoutEvent(event));
                                });
                                return Ok(());
                            }
                            Command::StopPrelayout => {
                                prelayout.stop("asked to");
                                return Ok(());
                            }
                            Command::PrelayoutEvent(event) => {
                                prelayout.on_event(event);
                                return Ok(());
                            }
                            Command::Start | Command::Shutdown => return Ok(()),
                        }
                        if let (Some(d), Some(p)) = (&mut doc, &pool) {
                            let (current, part) = d.here();
                            let pdf = d.pdf_view();
                            let pages = d.doc().page_count();
                            let metadata = d.doc().metadata();
                            log::info!("book language {:?}", metadata.language);
                            let started = Instant::now();
                            if opened || matches!(d, Book::Cre(_)) {
                                contents = d.doc().toc()?;
                            }
                            let toc = contents.clone();
                            let toc_took = started.elapsed();
                            log::info!("toc() {toc_took:?} ({} entries)", toc.len());
                            // A synthetic map walks the whole text when the cache
                            // has none: built before the first page only if it
                            // shows, else when the reader asks (`Command::PageMap`).
                            let page_map = if map_first { timed_page_map(d) } else { d.doc().kept_page_map() };
                            let chapters: Vec<_> =
                                toc.iter().filter(|e| e.level <= 2).map(|e| e.position.clone()).collect();
                            send(Reply::Opened { generation, metadata, toc, page_map, pages, current, part, lost, pdf });
                            send(Reply::Page(render(
                                d,
                                generation,
                                Some((current, part)),
                                dimensions,
                                color,
                                p,
                                annotation_revision,
                                &annotations,
                                worker_dark.load(Ordering::Acquire),
                            )?));
                            // Text offsets don't depend on the layout: once per open,
                            // after the first page is on its way.
                            if opened {
                                let started = Instant::now();
                                if let Some((offsets, length)) = d.doc().text_offsets(&chapters) {
                                    let starts = chapters
                                        .into_iter()
                                        .zip(offsets)
                                        .filter_map(|(p, o)| Some((p.0, o?)))
                                        .collect();
                                    log::info!("chapter offsets in {:?}", started.elapsed());
                                    let map = Arc::new(crate::reader::TextMap { length, starts });
                                    send(Reply::TextMap { generation, map });
                                }
                            }
                        }
                        Ok(())
                    })();
                    if let Err(e) = result {
                        send(Reply::Error { generation, message: format!("{e:#}") });
                    }
                }
                if let Some(old) = pool.take() {
                    old.close();
                }
                prelayout.shutdown();
            })
            .expect("start book thread");
        Self { waker, tx, rx: RefCell::new(rx), join: Some(join), fonts: RefCell::new(Vec::new()), shared_fonts, dark }
    }
    #[cfg(test)]
    pub fn stub() -> Self {
        Self::recording_stub().0
    }
    #[cfg(test)]
    pub fn recording_stub() -> (Self, mpsc::Receiver<Command>) {
        let (tx, commands) = mpsc::channel();
        let (_, rx) = mpsc::channel();
        (
            Self {
                waker: Waker::new(|| {}),
                tx,
                rx: RefCell::new(rx),
                join: None,
                fonts: RefCell::new(Vec::new()),
                shared_fonts: Arc::new(Mutex::new(Some(Vec::new()))),
                dark: Arc::new(AtomicBool::new(false)),
            },
            commands,
        )
    }
    pub fn shared_fonts(&self) -> SharedFonts {
        self.shared_fonts.clone()
    }
    pub fn set_dark(&self, dark: bool) {
        self.dark.store(dark, Ordering::Release);
    }
    pub fn waker(&self) -> Waker {
        self.waker.clone()
    }
    /// Lets the book thread load fonts; see [`Command::Start`].
    pub fn start(&self) {
        self.send(Command::Start);
    }
    pub fn send(&self, c: Command) {
        if self.tx.send(c).is_err() {
            log::error!("book thread stopped");
        }
    }
    pub fn fonts(&self) -> Vec<FontFace> {
        let drained = self.fonts.borrow();
        if !drained.is_empty() {
            return drained.clone();
        }
        self.shared_fonts.lock_unpoisoned().clone().unwrap_or_default()
    }
    pub fn drain(&self) -> Vec<Reply> {
        let replies: Vec<_> = self.rx.borrow_mut().try_iter().collect();
        for reply in &replies {
            if let Reply::Fonts(fonts) = reply {
                *self.fonts.borrow_mut() = fonts.clone();
            }
        }
        replies
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.tx.send(Command::Shutdown);
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}
/// Picks what runs next, given the command taken off the queue (`pending`,
/// then `rx`), or None: skips intermediate layouts, stale-polarity pages and
/// page maps of an old layout; a prefetch yields to a newer turn (dropped,
/// added to `dropped`) and to a `Close`, `Layout`, `Contrast` or
/// `Position` right behind the queued prefetches (it goes first; a
/// `Position` drops the prefetches of this layout it overtook, as its page
/// moves the reader elsewhere). Partial layout serves only previews: any
/// other command about this layout first gets the full layout a closing
/// preview would.
fn schedule(
    c: Command,
    rx: &mpsc::Receiver<Command>,
    pending: &mut VecDeque<Command>,
    dark: bool,
    generation: u64,
    partial: Option<&(Typography, PageLayout, bool)>,
    dropped: &mut Vec<(u64, usize, usize)>,
) -> Option<Command> {
    let mut c = coalesce(c, rx, pending, dark)?;
    if let Command::PageMap { generation: g } = c {
        pending.extend(rx.try_iter());
        let relayout = |p: &Command| {
            matches!(p, Command::Open { .. } | Command::Layout { .. } | Command::Close | Command::Prelayout { .. })
        };
        if g != generation || pending.iter().any(relayout) {
            return None;
        }
    }
    if let Command::Page { generation: g, number, part, prefetch: true, .. } = c
        && g == generation
    {
        pending.extend(rx.try_iter());
        let turn = |p: &Command| matches!(p, Command::Page { generation, prefetch: false, dark: d, .. } if *generation == g && *d == dark);
        if pending.iter().any(turn) {
            dropped.push((g, number, part));
            return None;
        }
        let yields_to = pending.iter().position(|p| !matches!(p, Command::Page { prefetch: true, .. })).filter(|&i| {
            matches!(
                pending[i],
                Command::Close | Command::Layout { .. } | Command::Contrast(_) | Command::Position { .. }
            )
        });
        if let Some(i) = yields_to {
            // Coalesced with the layouts right behind it.
            let mut rest = pending.split_off(i);
            let first = rest.pop_front().expect("found at i");
            let first = coalesce(first, rx, &mut rest, dark).expect("only pages are skipped");
            pending.push_front(c);
            if matches!(first, Command::Position { .. }) {
                pending.retain(|p| match *p {
                    Command::Page { generation, number, part, prefetch: true, .. } if generation == g => {
                        dropped.push((generation, number, part));
                        false
                    }
                    _ => true,
                });
            }
            pending.append(&mut rest);
            c = first;
        }
    }
    match partial {
        Some((typography, page, book_pages)) if needs_full_layout(&c, generation) => {
            pending.push_front(c);
            Some(Command::Layout {
                generation,
                typography: typography.clone(),
                page: page.clone(),
                position: Position::default(),
                pdf: None,
                preview: false,
                book_pages: *book_pages,
            })
        }
        _ => Some(c),
    }
}
fn timed_page_map(d: &mut Book) -> PageMap {
    let started = Instant::now();
    let map = d.doc().page_map();
    log::info!("page_map() {:?}", started.elapsed());
    map
}
/// Skips a page render of the other polarity, and layouts followed by another
/// (in `pending`, then `rx`): the latest wins, preview or not. The command
/// read past a layout waits in `pending`.
fn coalesce(
    mut c: Command,
    rx: &mpsc::Receiver<Command>,
    pending: &mut VecDeque<Command>,
    dark: bool,
) -> Option<Command> {
    if let Command::Page { dark: req_dark, .. } = &c
        && *req_dark != dark
    {
        return None;
    }
    while matches!(c, Command::Layout { .. }) {
        if matches!(pending.front(), Some(Command::Layout { .. })) {
            c = pending.pop_front().unwrap();
            continue;
        }
        if !pending.is_empty() {
            break;
        }
        match rx.try_recv() {
            Ok(next @ Command::Layout { .. }) => c = next,
            Ok(next) => {
                pending.push_back(next);
                break;
            }
            Err(_) => break,
        }
    }
    Some(c)
}
/// Whether the command reads or moves through the current layout (`generation`),
/// which a partial layout can't serve.
fn needs_full_layout(c: &Command, generation: u64) -> bool {
    let g = match c {
        Command::Resolve { generation, .. }
        | Command::Page { generation, .. }
        | Command::Position { generation, .. }
        | Command::PageMap { generation } => *generation,
        Command::Opening(r) => r.generation,
        Command::Select { request, .. } => request.generation,
        Command::Link(r) => r.generation,
        Command::Image(r) => r.generation,
        Command::Locate { request, .. } => request.generation,
        Command::Search { request, .. } => request.generation,
        _ => return false,
    };
    g == generation
}
/// Gives the pages of a closed book back to the system. glibc keeps freed
/// memory in whichever of its per-thread arenas allocated it, so a closed
/// book's DOM, caches and page buffers would otherwise stay resident until
/// that arena happens to be reused (measured: 4-9 MiB after a few reopens).
fn release_freed_memory() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        let started = Instant::now();
        // SAFETY: malloc_trim only returns free heap pages to the system.
        unsafe { libc::malloc_trim(0) };
        log::debug!("freed memory released in {:?}", started.elapsed());
    }
}
#[cfg(test)]
mod tests;
