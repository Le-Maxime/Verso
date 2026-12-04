//! The only thread that touches crengine and the open PDF's MuPDF context
//! (`Book`). Results carry a book/layout generation.
//!
//! Startup waits for `Command::Start` (sent after the first frame) before
//! registering fonts. Rendered pages reuse buffers from a bounded `PixelPool`
//! (at most 4 buffers / 32 MiB) and closing a book drops pooled buffers and
//! calls `malloc_trim(0)` so glibc returns freed arenas to the OS. Before any
//! book open, `prelayout.before_open` kills any idle pre-layout child and
//! reloads crengine's cache index. Search and annotation resolution run in
//! bounded slices so user turns stay responsive. Checked annotations survive a
//! relayout (crengine keeps them as DOM positions): pages keep painting them,
//! and resolving the same records again only finds their new pages.
//! Text previews (`Command::Layout` with `preview`) use crengine's partial
//! layout where the book allows it; the next full layout ends it, and any other
//! command for that layout gets that full layout first.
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
use crate::page_layout::PageLayout;
use crate::platform::Waker;
use anyhow::Result;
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
/// Maximum buffers kept in a page pixel pool (capped further by byte budget).
const POOL_MAX_BUFFERS: usize = 4;
/// In `Command::Page`, the last part of the page, whatever its part count.
pub const LAST_PART: usize = usize::MAX;
/// Byte budget for pooled page buffers (matches `PageCache::DEFAULT_MAX_BYTES`:
/// 4 buffers on Gray8 PW6, 3 buffers on Color32 Colorsoft).
const POOL_MAX_BYTES: usize = 32 * 1024 * 1024;

struct PixelPoolInner {
    bytes: usize,
    max_buffers: usize,
    closed: bool,
    buffers: Vec<Vec<u8>>,
}

/// Bounded pool returning evicted `Page::pixels` buffers back to `verso-book`
/// so steady-state page renders avoid allocating and memsetting 2–8.6 MB per
/// turn and dropping them on the UI thread's glibc arena.
pub(crate) struct PixelPool {
    inner: Mutex<PixelPoolInner>,
}

impl PixelPool {
    fn new(bytes: usize) -> Arc<Self> {
        let max_buffers = POOL_MAX_BYTES.checked_div(bytes).map_or(0, |n| n.clamp(1, POOL_MAX_BUFFERS));
        Arc::new(Self {
            inner: Mutex::new(PixelPoolInner {
                bytes,
                max_buffers,
                closed: false,
                buffers: Vec::with_capacity(max_buffers),
            }),
        })
    }

    fn take(self: &Arc<Self>) -> PixelBuf {
        let (reused, bytes) = {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            (inner.buffers.pop(), inner.bytes)
        };
        let data = match reused {
            Some(buf) if buf.len() == bytes => buf,
            _ => vec![255; bytes],
        };
        PixelBuf { data, pool: Some(Arc::clone(self)) }
    }

    fn put(&self, buf: Vec<u8>) {
        // Drop any rejected buffer outside the lock.
        let discarded = {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if !inner.closed && buf.len() == inner.bytes && inner.buffers.len() < inner.max_buffers {
                inner.buffers.push(buf);
                None
            } else {
                Some(buf)
            }
        };
        drop(discarded);
    }

    /// Marks the pool closed and frees all pooled buffers on the calling thread
    /// (run on `verso-book` before `release_freed_memory()` so idle Library RSS
    /// does not retain page buffers).
    fn close(&self) {
        let buffers = {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            inner.closed = true;
            std::mem::take(&mut inner.buffers)
        };
        drop(buffers);
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).buffers.len()
    }
}

/// Page pixel buffer that recycles its backing allocation into `PixelPool` on drop.
pub struct PixelBuf {
    data: Vec<u8>,
    pool: Option<Arc<PixelPool>>,
}

impl PixelBuf {
    fn as_mut_slice(&mut self) -> &mut [u8] {
        &mut self.data
    }
}

impl Deref for PixelBuf {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        &self.data
    }
}

impl AsRef<[u8]> for PixelBuf {
    fn as_ref(&self) -> &[u8] {
        &self.data
    }
}

impl From<Vec<u8>> for PixelBuf {
    fn from(data: Vec<u8>) -> Self {
        Self { data, pool: None }
    }
}

impl Clone for PixelBuf {
    fn clone(&self) -> Self {
        Self { data: self.data.clone(), pool: None }
    }
}

impl PartialEq for PixelBuf {
    fn eq(&self, other: &Self) -> bool {
        self.data == other.data
    }
}

impl PartialEq<Vec<u8>> for PixelBuf {
    fn eq(&self, other: &Vec<u8>) -> bool {
        self.data == *other
    }
}

impl PartialEq<[u8]> for PixelBuf {
    fn eq(&self, other: &[u8]) -> bool {
        self.data.as_slice() == other
    }
}

impl std::fmt::Debug for PixelBuf {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PixelBuf").field("len", &self.data.len()).field("pooled", &self.pool.is_some()).finish()
    }
}

impl Drop for PixelBuf {
    fn drop(&mut self) {
        if let Some(pool) = self.pool.take()
            && !self.data.is_empty()
        {
            pool.put(std::mem::take(&mut self.data));
        }
    }
}

fn pixel_bytes((w, h): (u32, u32), color: ColorMode) -> usize {
    let bpp = match color {
        ColorMode::Gray8 => 1,
        ColorMode::Color32 => 4,
    };
    w as usize * h as usize * bpp
}

#[derive(Clone, Debug)]
pub struct Page {
    pub generation: u64,
    pub number: usize,
    /// The part of a PDF page shown, of `parts` in its view; books have
    /// one part per page.
    pub part: usize,
    pub parts: usize,
    /// `Gray8` (1 byte/px) or `Color32` (4 bytes/px, opaque RGBA).
    pub color: ColorMode,
    pub pixels: PixelBuf,
    pub position: Position,
    pub progress: u32,
    /// Characters of text before the page, when known (see `Document::text_offset`).
    pub offset: Option<u64>,
    pub images: bool,
    pub annotation_revision: u64,
    /// The `Typography::contrast` it was drawn with.
    pub contrast: i32,
    /// Whether this page was rendered pre-flipped for dark mode.
    pub dark: bool,
    /// Highlights on the page as (highlight number, rectangles). The number
    /// counts highlights only, in saved order (`annotations::State::highlight`),
    /// so adding or removing a page bookmark leaves cached pages valid.
    pub annotations: Vec<(usize, Vec<Rect>)>,
    pub painted: Vec<Paint>,
    /// Internal links on the page: (link number, rectangle) for each piece
    /// of link text, for `Command::Link`.
    pub links: Vec<(usize, Rect)>,
    /// Where each image is drawn; the index is the image's number for
    /// `Command::Image`.
    pub image_rects: Vec<Rect>,
}

/// One band of saved highlights of one style and colour, as drawn on a page.
#[derive(Clone, Debug)]
pub struct Paint {
    pub rect: Rect,
    /// A gray page's pixels under a fill, already highlighted; empty for
    /// lines, on colour pages and past the patch budget, where the canvas
    /// draws the mark itself.
    pub pixels: Vec<u8>,
    pub style: Style,
    pub color: MarkColor,
    /// The text line a line style sits on, from a source rectangle holding
    /// this band; None for fills and where crengine gave none.
    pub text: Option<TextLine>,
    /// Whether the band spans the whole source rectangle `text` came from,
    /// so its line stays inside it (`Style::line`).
    pub whole: bool,
}
impl Paint {
    /// The bands to paint for highlights' rectangles, each with its style and
    /// colour. Each (style, colour) group is merged on its own, so an
    /// underline next to a fill never joins it into one block. A line band
    /// takes the text line of a source rectangle holding it. Gray pages get
    /// prepared patches for fills, at most 512 KiB per cached page: dense
    /// full-page stress ranges fall back to idempotent composition on the
    /// drawing canvas.
    fn prepare(
        rects: impl Iterator<Item = ((Style, MarkColor), Rect, Option<TextLine>)>,
        pixels: &[u8],
        (width, height): (u32, u32),
        color: ColorMode,
        dark: bool,
    ) -> Vec<Self> {
        let mut groups = std::collections::BTreeMap::<(Style, MarkColor), Vec<(Rect, Option<TextLine>)>>::new();
        for (key, rect, text) in rects {
            groups.entry(key).or_default().push((rect, text));
        }
        let bounds = Rect::new(0, 0, width as i32, height as i32);
        let mut bands: Vec<Self> = groups
            .into_iter()
            .flat_map(|((style, color), sources)| {
                crate::annotations::paint_union(sources.iter().map(|(r, _)| *r))
                    .into_iter()
                    .filter_map(|r| r.intersect(&bounds))
                    .map(|rect| {
                        let holds = |r: &Rect| {
                            r.y <= rect.y && rect.bottom() <= r.bottom() && r.x < rect.right() && rect.x < r.right()
                        };
                        let (text, whole) = (style != Style::Highlight)
                            .then(|| {
                                sources.iter().find_map(|(r, t)| {
                                    t.filter(|_| holds(r)).map(|t| (t, r.y == rect.y && r.bottom() == rect.bottom()))
                                })
                            })
                            .flatten()
                            .unzip();
                        Self { rect, pixels: Vec::new(), style, color, text, whole: whole.unwrap_or(false) }
                    })
                    .collect::<Vec<_>>()
            })
            .collect();
        let fills = || bands.iter().filter(|b| b.style == Style::Highlight);
        let cached = color == ColorMode::Gray8
            && fills().map(|b| b.rect.w as usize * b.rect.h as usize).sum::<usize>() <= 512 * 1024;
        if cached {
            let gray = highlight_gray(dark);
            for band in bands.iter_mut().filter(|b| b.style == Style::Highlight) {
                let rect = band.rect;
                band.pixels.reserve(rect.w as usize * rect.h as usize);
                for y in rect.y..rect.bottom() {
                    let row = y as usize * width as usize + rect.x as usize;
                    band.pixels.extend(pixels[row..row + rect.w as usize].iter().map(|v| (*v).min(gray)));
                }
            }
        }
        bands
    }
    /// Draws a page's `marks` on the canvas over the page: fills first, so a
    /// prepared patch never covers a line, then lines `thickness` pixels thick.
    pub fn draw(marks: &[Self], canvas: &mut crate::gfx::Canvas, thickness: i32) {
        // Prepared patches are the gray highlight; a color canvas tints the
        // page itself.
        let color = canvas.mode() == ColorMode::Color32;
        for mark in marks.iter().filter(|m| m.style == Style::Highlight) {
            if mark.pixels.is_empty() || color {
                canvas.highlight_rect(mark.rect, mark.color.tint());
            } else {
                canvas.blit_gray(mark.rect, &mark.pixels, mark.rect.w as usize);
            }
        }
        for mark in marks {
            if let Some(line) = mark.style.line(mark.rect, thickness, mark.text, mark.whole) {
                canvas.mark_line(line, mark.color.tint());
            }
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SelectionRequest {
    pub generation: u64,
    pub page: usize,
    pub id: u64,
}
/// A tap on link `link` of a displayed page; IDs are never reused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LinkRequest {
    pub generation: u64,
    pub page: usize,
    pub link: usize,
    pub id: u64,
}
/// A press on image `image` of a displayed page (an index into
/// `Page::image_rects`); IDs are never reused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImageRequest {
    pub generation: u64,
    pub page: usize,
    pub image: usize,
    pub id: u64,
}
/// A page whose opening words a new page bookmark needs; IDs are never reused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OpeningRequest {
    pub generation: u64,
    pub page: usize,
    pub id: u64,
}
/// Where a position falls in a book layout, asked without moving the
/// reader (the KOReader check on open); IDs are never reused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LocateRequest {
    pub generation: u64,
    pub id: u64,
}
/// A search session on one book layout; IDs are never reused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SearchRequest {
    pub generation: u64,
    pub id: u64,
}
#[derive(Clone, Debug)]
pub struct Resolved {
    pub index: usize,
    pub page: Option<usize>,
    /// The page a highlight ends on (`page` for a bookmark; 0 when unresolved).
    pub last: usize,
}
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
    },
    Page {
        generation: u64,
        number: usize,
        /// The part of a PDF page (0 for books); `LAST_PART` for its last.
        part: usize,
        dark: bool,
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
/// Book fonts registered by `verso-book`, shared with Settings without
/// draining replies meant for an open reader. `None` while `verso-book` is
/// still registering fonts; `Some` once done (even empty on engine error).
pub type SharedFonts = Arc<Mutex<Option<Vec<FontFace>>>>;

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
                        *worker_fonts.lock().unwrap_or_else(|e| e.into_inner()) = Some(Vec::new());
                        send(Reply::Error { generation: 0, message: format!("Book engine: {e:#}") });
                        return;
                    }
                };
                let fonts = engine.fonts();
                *worker_fonts.lock().unwrap_or_else(|e| e.into_inner()) = Some(fonts.clone());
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
                // The text settings of the last preview while partial layout is on.
                let mut partial: Option<(Typography, PageLayout)> = None;
                let mut resolution: Option<Resolution> = None;
                // The records the last full check accepted, painted on pages
                // as `annotation_revision`. A relayout keeps them: crengine's
                // kept ranges are DOM positions, valid in any layout.
                let mut annotations: Vec<Annotation> = vec![];
                let mut annotation_revision = 0;
                let mut checked_fingerprint = String::new();
                // (request, last reply, started, hits so far)
                let mut search: Option<(SearchRequest, Instant, Instant, usize)> = None;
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
                                            annotations = task.records;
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
                    // Skip intermediate layouts and stale-polarity page renders, preserving ordering of other commands.
                    let Some(command) = coalesce(command, &commands, &mut pending, worker_dark.load(Ordering::Acquire))
                    else {
                        continue;
                    };
                    if matches!(command, Command::Shutdown) {
                        break;
                    }
                    // Partial layout serves only previews: any other command
                    // about this layout first gets the full layout a closing
                    // preview would.
                    let command = match &partial {
                        Some((typography, page)) if needs_full_layout(&command, generation) => {
                            pending.push_front(command);
                            Command::Layout {
                                generation,
                                typography: typography.clone(),
                                page: page.clone(),
                                position: Position::default(),
                                pdf: None,
                                preview: false,
                            }
                        }
                        _ => command,
                    };
                    if matches!(
                        command,
                        Command::Open { .. } | Command::Layout { .. } | Command::Close | Command::Prelayout { .. }
                    ) {
                        search = None;
                        resolution = None;
                        if !matches!(command, Command::Layout { .. }) {
                            // The book closes: its partial layout was never saved.
                            partial = None;
                            annotations.clear();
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
                                        annotations = records;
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
                                        !preview && fingerprint == checked_fingerprint && same_checks(&records, &annotations);
                                    if !preview && !reuse {
                                        // Until it finishes, the engine holds none of the
                                        // checked records: pages paint none, and a
                                        // resolution dropped half-way can't be reused.
                                        d.annotation_clear();
                                        annotations.clear();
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
                            Command::Open { generation: g, path, language, layout, typography, page, position, progress, pdf } => {
                                generation = g;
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
                            Command::Layout { generation: g, typography, page, position, pdf, preview } => {
                                generation = g;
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
                                        partial = Some((typography, page));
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
                            Command::Page { generation: g, number, part, dark: req_dark } => {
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
                            let toc = d.doc().toc()?;
                            let page_map = d.doc().page_map();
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
        self.shared_fonts.lock().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or_default()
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
/// Skips a page render of the other polarity, and layouts followed by another:
/// the latest wins, preview or not. The command read past a layout waits in
/// `pending`.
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
        | Command::Position { generation, .. } => *generation,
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
/// Decodes the image `request` asks for; None when it was pressed in
/// another layout (its page and rectangles are gone).
pub(super) fn image_reply(
    doc: Option<&mut CreDocument>,
    generation: u64,
    request: ImageRequest,
    color: ColorMode,
) -> Option<Reply> {
    let d = doc.filter(|_| request.generation == generation)?;
    let result = d.image(request.page, request.image, color).map_err(|e| format!("{e:#}"));
    Some(Reply::Image { request, result })
}
/// Whether checking `a` would give what checking `b` gave: the same records
/// in the same order, as far as `holds` reads them.
fn same_checks(a: &[Annotation], b: &[Annotation]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(a, b)| {
            a.kind == b.kind && a.range == b.range && a.quotation == b.quotation && a.fingerprint == b.fingerprint
        })
}
/// A reused check (`same_checks`) keeps the records the engine holds, and
/// with them the pages painted under `painted`, unless a style or colour
/// changed: then pages paint the new records under `revision`.
fn restyle(records: &[Annotation], revision: u64, annotations: &mut Vec<Annotation>, painted: &mut u64) {
    if records.iter().zip(annotations.iter()).any(|(a, b)| (a.style, a.color) != (b.style, b.color)) {
        *annotations = records.to_vec();
        *painted = revision;
    }
}
/// Gives a bookmark awaiting its opening words (`Annotation::awaits_opening`)
/// the words at its position in the open book, with the book's
/// `fingerprint`. None, leaving it as it was, when the position isn't in
/// this book.
pub(super) fn place(d: &mut CreDocument, a: &mut Annotation, fingerprint: &str) -> Option<Opening> {
    let o = d.opening_at(&a.range.start, OPENING_CHARS).ok()?;
    a.range = o.range.clone();
    a.quotation = o.text.clone();
    a.fingerprint = fingerprint.to_owned();
    Some(o)
}
/// Resolves saved annotations in a PDF, all at once. A page bookmark holds
/// while its page is in the book, in any view or crop (positions name PDF
/// pages), with or without text; PDFs have no highlights yet. A bulk-imported
/// bookmark, and every bookmark of an import preview, takes its page's
/// opening words, as in books.
fn resolve_pdf(
    d: &mut PdfDocument,
    records: &mut [Annotation],
    fingerprint: &str,
    preview: bool,
) -> (Vec<Resolved>, Vec<(usize, Opening)>) {
    let mut openings = vec![];
    let mut entries: Vec<_> = records
        .iter_mut()
        .enumerate()
        .map(|(index, a)| {
            let page = (a.kind == Kind::Bookmark).then(|| d.locate(&a.range.start).map(|(page, _)| page)).flatten();
            if let Some(page) = page
                && (preview || a.awaits_opening())
                && let Ok(o) = d.page_opening(page, OPENING_CHARS)
            {
                if !preview {
                    *a = a.placed(o.clone(), fingerprint);
                }
                openings.push((index, o));
            }
            Resolved { index, page, last: page.unwrap_or(0) }
        })
        .collect();
    entries.sort_by_key(|e| e.page.unwrap_or(usize::MAX));
    (entries, openings)
}
/// Whether a saved annotation still holds in the open book. A page bookmark
/// without text has nothing to compare, so it also needs the book's content
/// `fingerprint` to match the one it was saved with.
pub(super) fn holds(d: &mut CreDocument, a: &Annotation, fingerprint: &str) -> bool {
    match a.kind {
        Kind::Highlight => d.annotation_check(&a.range, &a.quotation).unwrap_or(false),
        Kind::Bookmark => {
            d.bookmark_check(&a.range, &a.quotation).unwrap_or(false)
                && (!a.quotation.is_empty() || a.fingerprint == fingerprint)
        }
    }
}
/// The open book: crengine for books, MuPDF for PDFs. Text tools
/// (selection, links, highlights) only work in `Cre`.
enum Book {
    Cre(CreDocument),
    Pdf(Box<PdfDocument>),
}
impl Book {
    fn doc(&mut self) -> &mut dyn Document {
        match self {
            Book::Cre(d) => d,
            Book::Pdf(d) => d.as_mut(),
        }
    }
    fn cre(&mut self) -> Option<&mut CreDocument> {
        match self {
            Book::Cre(d) => Some(d),
            Book::Pdf(_) => None,
        }
    }
    /// The current page and part.
    fn here(&mut self) -> (usize, usize) {
        match self {
            Book::Cre(d) => (d.current_page(), 0),
            Book::Pdf(d) => d.here(),
        }
    }
    fn pdf_view(&self) -> Option<PdfView> {
        match self {
            Book::Cre(_) => None,
            Book::Pdf(d) => Some(d.view().clone()),
        }
    }
}
/// Draws the page and part `at`, or where the engine is when None (a
/// preview in partial layout, which must not move the engine's anchor).
#[allow(clippy::too_many_arguments)]
fn render(
    d: &mut Book,
    generation: u64,
    at: Option<(usize, usize)>,
    (w, h): (u32, u32),
    color: ColorMode,
    pool: &Arc<PixelPool>,
    revision: u64,
    annotations: &[Annotation],
    dark: bool,
) -> Result<Arc<Page>> {
    let started = std::time::Instant::now();
    match (&mut *d, at) {
        (Book::Cre(d), Some((number, _))) => {
            let last = d.page_count().saturating_sub(1);
            d.go_to_page(number.min(last));
        }
        (Book::Pdf(d), Some((number, part))) => d.go_to(number, part),
        (_, None) => {}
    }
    let mut pixels = pool.take();
    match color {
        ColorMode::Gray8 => d.doc().draw(pixels.as_mut_slice(), w as usize, dark)?,
        ColorMode::Color32 => d.doc().draw_rgba(pixels.as_mut_slice(), w as usize * 4, dark)?,
    }
    let info = d.doc().page_info()?;
    let (part, parts) = match d {
        Book::Cre(_) => (0, 1),
        Book::Pdf(d) => d.part(),
    };
    let contrast = d.doc().contrast();
    let (geometry, painted) = match d.cre().filter(|_| !annotations.is_empty()) {
        None => (Vec::new(), Vec::new()),
        Some(d) => {
            let mut geometry = Vec::new();
            let mut styles = Vec::new();
            let mut lines = Vec::new();
            let mut geometry_cache =
                std::collections::HashMap::<(&str, &str, bool), (Vec<Rect>, Vec<Option<TextLine>>)>::new();
            for index in d.annotation_page(info.page) {
                let Some(a) = annotations.get(index).filter(|a| a.kind == Kind::Highlight) else { continue };
                let number = annotations[..index].iter().filter(|a| a.kind == Kind::Highlight).count();
                // Only underlines and strikethroughs need text lines; fills skip
                // that work in crengine.
                let lined = a.style != Style::Highlight;
                let key = (a.range.start.0.as_str(), a.range.end.0.as_str(), lined);
                let (rects, text) = if let Some(cached) = geometry_cache.get(&key) {
                    cached.clone()
                } else {
                    let Some(selection) =
                        d.select(info.page, &SelectionQuery::Geometry(a.range.clone())).ok().flatten()
                    else {
                        continue;
                    };
                    let resolved = (selection.rects, if lined { d.selection_lines() } else { Vec::new() });
                    geometry_cache.insert(key, resolved.clone());
                    resolved
                };
                geometry.push((number, rects));
                styles.push((a.style, a.color));
                lines.push(text);
            }
            let marks = geometry.iter().zip(&styles).zip(&lines).flat_map(|(((_, rects), &key), text)| {
                rects.iter().enumerate().map(move |(i, &r)| (key, r, text.get(i).copied().flatten()))
            });
            let painted = Paint::prepare(marks, &pixels, (w, h), color, dark);
            log::debug!(
                "annotation geometry: page={} revision={} ranges={} rects={}",
                info.page,
                revision,
                geometry.len(),
                geometry.iter().map(|(_, r)| r.len()).sum::<usize>()
            );
            (geometry, painted)
        }
    };
    let page = Page {
        generation,
        number: info.page,
        part,
        parts,
        color,
        pixels,
        position: info.position,
        progress: info.progress,
        offset: info.offset,
        images: info.has_images,
        annotation_revision: revision,
        contrast,
        dark,
        painted,
        annotations: geometry,
        links: info.links,
        image_rects: info.images,
    };
    if parts > 1 {
        log::info!("page {} part {}/{} rendered in {:?}", page.number + 1, part + 1, parts, started.elapsed());
    } else {
        log::info!("page {} rendered in {:?}", page.number + 1, started.elapsed());
    }
    Ok(Arc::new(page))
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
mod tests {
    use super::*;

    #[test]
    fn prepared_highlights_preserve_cached_pixels_and_cap_patch_memory() {
        let mut source = vec![255; 400];
        source[6 * 20 + 6] = 0;
        let original = source.clone();
        let fill = (Style::Highlight, MarkColor::Yellow);
        let rects = [Rect::new(0, 0, 10, 10), Rect::new(5, 5, 10, 10)].map(|r| (fill, r, None));
        let patches = Paint::prepare(rects.into_iter(), &source, (20, 20), ColorMode::Gray8, false);
        let mut canvas = crate::gfx::Canvas::new(20, 20);
        canvas.set_gray(&source);
        for p in patches {
            assert!(!p.pixels.is_empty());
            canvas.blit_gray(p.rect, &p.pixels, p.rect.w as usize);
        }
        assert_eq!(source, original);
        for y in 0..20 {
            for x in 0..20 {
                let inside = x < 10 && y < 10 || (5..15).contains(&x) && (5..15).contains(&y);
                assert_eq!(
                    canvas.gray_data()[y * 20 + x],
                    if inside { source[y * 20 + x].min(210) } else { source[y * 20 + x] }
                );
            }
        }
        let dark_patches = Paint::prepare(rects.into_iter(), &source, (20, 20), ColorMode::Gray8, true);
        assert_eq!(dark_patches[0].pixels[0], highlight_gray(true));
        let dense = [(fill, Rect::new(0, 0, 1000, 1000), None)].into_iter();
        let dense = Paint::prepare(dense, &vec![255; 1_000_000], (1000, 1000), ColorMode::Gray8, false);
        assert!(dense[0].pixels.is_empty(), "dense ranges don't retain a second page buffer");
    }
    #[test]
    fn marks_merge_only_with_their_own_style_and_colour() {
        let yellow = (Style::Highlight, MarkColor::Yellow);
        let underline = (Style::Underline, MarkColor::Yellow);
        let blue = (Style::Highlight, MarkColor::Blue);
        let text = Some(TextLine { baseline: 7, x_height: 4, underline: 1 });
        let rects = [
            (yellow, Rect::new(0, 0, 10, 10), text),
            (underline, Rect::new(10, 0, 10, 10), text),
            (blue, Rect::new(20, 0, 10, 10), None),
            (yellow, Rect::new(5, 0, 10, 10), None),
        ];
        for (mode, patched) in [(ColorMode::Gray8, true), (ColorMode::Color32, false)] {
            let bands = Paint::prepare(rects.into_iter(), &[255; 400], (40, 10), mode, false);
            let got: Vec<_> =
                bands.iter().map(|b| ((b.style, b.color), b.rect, !b.pixels.is_empty(), b.text)).collect();
            assert_eq!(
                got,
                [
                    (yellow, Rect::new(0, 0, 15, 10), patched, None),
                    (blue, Rect::new(20, 0, 10, 10), patched, None),
                    (underline, Rect::new(10, 0, 10, 10), false, text),
                ],
                "{mode:?}"
            );
        }
    }
    #[test]
    fn lines_sit_on_the_text_line_or_else_the_rectangle_on_every_canvas() {
        let mark = |style, y, h, baseline: Option<i32>, whole| Paint {
            rect: Rect::new(0, y, 20, h),
            pixels: Vec::new(),
            style,
            color: MarkColor::Blue,
            text: baseline.map(|baseline| TextLine { baseline, x_height: 4, underline: 1 }),
            whole,
        };
        let marks = [
            // Below the baseline at the font's offset; through the x-height's middle.
            mark(Style::Underline, 0, 10, Some(6), true),
            mark(Style::Strikethrough, 10, 10, Some(16), true),
            // No text line: the rectangle's bottom and middle.
            mark(Style::Underline, 20, 10, None, true),
            mark(Style::Strikethrough, 30, 10, None, true),
            // A band cut from a taller rectangle whose line lies in another band.
            mark(Style::Underline, 40, 5, Some(47), false),
            // A whole rectangle whose line falls below it (a subscript): kept at its bottom.
            mark(Style::Underline, 45, 10, Some(54), true),
        ];
        for mode in [ColorMode::Gray8, ColorMode::Color32] {
            for dark in [false, true] {
                let mut canvas = crate::gfx::Canvas::with_mode(20, 55, mode);
                canvas.set_dark(dark);
                canvas.fill(255);
                Paint::draw(&marks, &mut canvas, 2);
                let first = canvas.raw().to_vec();
                Paint::draw(&marks, &mut canvas, 2);
                assert_eq!(canvas.raw(), first, "{mode:?} dark={dark}: drawing twice changes nothing");
                let line = MarkColor::Blue.tint().shades(dark).1;
                let expected: &[u8] = match mode {
                    ColorMode::Gray8 => &[0],
                    ColorMode::Color32 => &[line.r, line.g, line.b, 255],
                };
                let paper: &[u8] = &[255; 4][..expected.len()];
                for y in 0..55 {
                    let lined = matches!(y, 7 | 8 | 13 | 14 | 28 | 29 | 34 | 35 | 53 | 54);
                    let px = &first[y * 20 * expected.len()..][5 * expected.len()..][..expected.len()];
                    assert_eq!(px, if lined { expected } else { paper }, "{mode:?} dark={dark} row {y}");
                }
            }
        }
    }
    #[test]
    fn layouts_coalesce_without_discarding_navigation() {
        let (tx, rx) = mpsc::channel();
        let layout = |generation, preview| Command::Layout {
            generation,
            typography: Typography::default(),
            page: PageLayout::default(),
            position: Position::default(),
            pdf: None,
            preview,
        };
        // The latest layout wins whether it previews or not; the next command waits.
        let mut pending = VecDeque::new();
        for (first, last) in [(true, false), (false, true)] {
            tx.send(layout(2, true)).unwrap();
            tx.send(layout(3, last)).unwrap();
            tx.send(Command::Page { generation: 3, number: 9, part: 0, dark: false }).unwrap();
            tx.send(Command::Close).unwrap();
            assert!(matches!(
                coalesce(layout(1, first), &rx, &mut pending, false),
                Some(Command::Layout { generation: 3, preview, .. }) if preview == last
            ));
            assert!(matches!(pending.pop_front(), Some(Command::Page { number: 9, .. })));
            assert!(pending.is_empty());
            assert!(matches!(rx.try_recv(), Ok(Command::Close)));
        }

        // Stale-polarity page commands are skipped while matching-polarity ones proceed.
        let stub = Worker::stub();
        stub.set_dark(true);
        let dark = stub.dark.load(Ordering::Acquire);
        let (_, empty_rx) = mpsc::channel();
        assert!(
            coalesce(Command::Page { generation: 2, number: 1, part: 0, dark: false }, &empty_rx, &mut pending, dark)
                .is_none()
        );
        assert!(matches!(
            coalesce(Command::Page { generation: 2, number: 2, part: 0, dark: true }, &empty_rx, &mut pending, dark),
            Some(Command::Page { number: 2, dark: true, .. })
        ));
    }
    #[test]
    fn pdf_pages_render_by_part() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/text.pdf");
        let view = PdfView { view: pdf::View::Width, ..PdfView::default() };
        let dims = (600, 800);
        let d = PdfDocument::open(&path, dims, 150, &PageLayout::default(), Some(view), 0).unwrap();
        let mut book = Book::Pdf(Box::new(d));
        let pool = PixelPool::new(pixel_bytes(dims, ColorMode::Gray8));
        let page = |book: &mut Book, number, part| {
            render(book, 1, Some((number, part)), dims, ColorMode::Gray8, &pool, 0, &[], false).unwrap()
        };
        let last = page(&mut book, 2, LAST_PART);
        assert!(last.parts > 1);
        assert_eq!((last.number, last.part, last.position.clone()), (2, last.parts - 1, pdf::position(2, last.part)));
        let next = page(&mut book, 3, 0);
        assert_eq!((next.number, next.part, next.position.0.as_str()), (3, 0, "pdf:3"));
        book.doc().go_to_position(&last.position).unwrap();
        assert_eq!(book.here(), (2, last.parts - 1));
    }
    #[test]
    fn a_bookmark_on_a_scanned_page_holds_after_a_view_change() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/image.pdf");
        let mut d = PdfDocument::open(&path, (600, 800), 150, &PageLayout::default(), None, 0).unwrap();
        let opening = d.page_opening(0, OPENING_CHARS).unwrap();
        assert!(opening.text.is_empty(), "a scan has no words");
        let bookmark = Annotation {
            version: 1,
            kind: Kind::Bookmark,
            style: Default::default(),
            color: Default::default(),
            id: "b".into(),
            book: "book".into(),
            fingerprint: "content".into(),
            range: opening.range,
            quotation: opening.text,
            created: String::new(),
            chapter: String::new(),
            note: None,
            provenance: None,
        };
        for view in [pdf::View::Width, pdf::View::Columns] {
            d.set_view(PdfView { view, crop: false, ..d.view().clone() });
            let (entries, openings) = resolve_pdf(&mut d, &mut [bookmark.clone()], "content", false);
            assert_eq!((entries[0].page, openings.len()), (Some(0), 0), "{view:?}");
        }
    }
    #[test]
    fn a_reused_check_repaints_only_when_a_style_or_colour_changed() {
        let highlight = Annotation {
            version: 1,
            kind: Kind::Highlight,
            style: Default::default(),
            color: Default::default(),
            id: "h".into(),
            book: "book".into(),
            fingerprint: "content".into(),
            range: crate::document::TextRange { start: Position("/a".into()), end: Position("/b".into()) },
            quotation: "words".into(),
            created: String::new(),
            chapter: String::new(),
            note: Some("a note isn't painted".into()),
            provenance: None,
        };
        let (mut held, mut painted) = (vec![highlight.clone()], 3);
        restyle(&[Annotation { note: None, ..highlight.clone() }], 7, &mut held, &mut painted);
        assert_eq!((painted, held[0].note.is_some()), (3, true), "pages painted before stay");
        let restyled = Annotation { style: crate::annotations::Style::Underline, ..highlight };
        let restyled = [restyled];
        assert!(same_checks(&restyled, &held));
        restyle(&restyled, 7, &mut held, &mut painted);
        assert_eq!((painted, held[0].style), (7, crate::annotations::Style::Underline));
    }
    #[test]
    fn pixel_pool_reuses_dropped_buffers_caps_count_and_clears_on_close() {
        let pool = PixelPool::new(1024);
        let a = pool.take();
        let ptr = a.as_ptr();
        assert_eq!(a.len(), 1024);
        assert_eq!(pool.len(), 0);
        // Cloning detaches from the pool so it does not double-return.
        let cloned = a.clone();
        drop(cloned);
        assert_eq!(pool.len(), 0);

        drop(a);
        assert_eq!(pool.len(), 1);
        let b = pool.take();
        assert_eq!(b.as_ptr(), ptr, "dropped buffer should be recycled without reallocating");
        assert_eq!(pool.len(), 0);

        // Dropping more buffers than POOL_MAX_BUFFERS caps the pool.
        let extra: Vec<_> = (0..POOL_MAX_BUFFERS + 2).map(|_| pool.take()).collect();
        drop(b);
        drop(extra);
        assert_eq!(pool.len(), POOL_MAX_BUFFERS);

        // Close frees queued buffers immediately and rejects late returns.
        let held = pool.take();
        assert_eq!(pool.len(), POOL_MAX_BUFFERS - 1);
        pool.close();
        assert_eq!(pool.len(), 0);
        drop(held);
        assert_eq!(pool.len(), 0);

        // Byte budget caps large Color32 buffers below POOL_MAX_BUFFERS while
        // keeping Gray8 at POOL_MAX_BUFFERS.
        let gray_pool = PixelPool::new(pixel_bytes((1272, 1696), ColorMode::Gray8));
        let color_pool = PixelPool::new(pixel_bytes((1272, 1696), ColorMode::Color32));
        assert_eq!(gray_pool.inner.lock().unwrap().max_buffers, 4);
        assert_eq!(color_pool.inner.lock().unwrap().max_buffers, 3);
    }
}
