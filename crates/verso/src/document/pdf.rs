//! PDFs through MuPDF (`mupdf-sys`): fixed pages shown cropped and cut into
//! parts that fit the screen.
//!
//! A `PdfDocument` owns its own MuPDF context and lives on `verso-book`; the
//! context's resource store is capped (`STORE_BYTES`) and freed with it.
//!
//! - **Crop:** one box per book for odd pages and one for even pages, as
//!   fractions of the page, from up to `CROP_SAMPLES` pages drawn small on
//!   first open (`Crop`, stored with the view). A crop per page would make
//!   the text size jump between pages.
//! - **Views and parts:** `Page` fits the cropped page in the viewport;
//!   `Width` fits its width and slices it into screen-high parts that
//!   overlap a little, the last one aligned to the bottom; `Columns` does
//!   that for the left half, then the right. See [`page_parts`].
//! - **Positions:** `pdf:<page>` or `pdf:<page>.<part>` (0-based), the same
//!   for any view, crop or screen. A part that no longer exists reads as the
//!   page's first.
//! - **Drawing:** the part is rendered straight into the screen buffer, gray
//!   or RGBA, in light polarity (dark mode flips it like text, so photos
//!   become negatives; a comic's pages are drawn pre-flipped, so they show
//!   as they are), then the contrast is applied as a gamma table. A gray
//!   part of a page that draws images is dithered to the panel's grays.
//! - **Search:** a hit's position names the part that shows it (valid for
//!   the view it was found in); its rects come back through
//!   `SelectionQuery::Boxes`, mapped through crop, scale and part.
//! - **Library:** [`info`], [`cover`] and [`sample_text`] open the file
//!   with a context of their own on the calling thread (the library worker,
//!   the upload check, language detection), dropped before they return.

use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use mupdf_sys as sys;

use super::{
    Document, Metadata, Opening, PageInfo, Position, SearchBatch, SearchHit, SearchStatus, Selection, SelectionQuery,
    Steps, TextRange, TocEntry, Typography,
};
use crate::geom::{Point, Rect};
use crate::gfx::dither_row;
use crate::page_layout::PageLayout;

/// The resource store (decoded images, fonts, glyphs) of the open PDF's context.
const STORE_BYTES: usize = 32 << 20;
/// The store of a context opened for the library, for one file.
const LIBRARY_STORE_BYTES: usize = 8 << 20;
/// Pages read for a language sample, at most.
const SAMPLE_PAGES: usize = 16;
/// Pages drawn to find the book's crop, and how wide.
const CROP_SAMPLES: usize = 8;
const CROP_SAMPLE_WIDTH: f32 = 300.0;
/// Pixels darker than this are content when finding the crop.
const INK: u8 = 200;
/// A row or column is content when more than this share of it is ink, so
/// specks don't stretch the box.
const SPECK: f32 = 0.005;
/// White kept around the content, as a share of the page.
const CROP_PADDING: f32 = 0.015;
/// Odd and even boxes whose edges all lie closer than this share one box.
const SAME_BOX: f32 = 0.02;
/// A box keeping more of the page than this isn't worth cropping.
const KEEP_WHOLE: f32 = 0.97;
/// How much consecutive parts of a page overlap, as a share of the viewport
/// height: about two lines.
const OVERLAP: f32 = 0.03;
/// Search stops after this many hits, like crengine's.
const SEARCH_MAX_HITS: usize = 500;
/// Quads read per page per search; more hits on one page are dropped.
const SEARCH_PAGE_QUADS: usize = 512;
/// Characters of context around a search hit.
const SNIPPET_BEFORE: usize = 80;
const SNIPPET_AFTER: usize = 160;
/// Info values are cut to this many bytes: a title is one line, and a
/// hostile one would otherwise be copied whole into the library's files.
const METADATA_BYTES: usize = 1024;

/// How a page is fit to the screen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum View {
    /// The whole cropped page, fit inside the viewport.
    #[default]
    Page,
    /// Fit to the width, read in parts from top to bottom.
    Width,
    /// Two columns, each fit to the width: the left one, then the right.
    Columns,
}

/// A box on a page, as fractions of its width and height.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CropBox {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl CropBox {
    fn union(self, o: CropBox) -> CropBox {
        CropBox {
            left: self.left.min(o.left),
            top: self.top.min(o.top),
            right: self.right.max(o.right),
            bottom: self.bottom.max(o.bottom),
        }
    }
    fn close_to(self, o: CropBox) -> bool {
        [self.left - o.left, self.top - o.top, self.right - o.right, self.bottom - o.bottom]
            .iter()
            .all(|d| d.abs() < SAME_BOX)
    }
    fn valid(self) -> bool {
        (0.0..1.0).contains(&self.left)
            && (0.0..1.0).contains(&self.top)
            && self.right <= 1.0
            && self.bottom <= 1.0
            && self.right > self.left
            && self.bottom > self.top
    }
}

/// The book's crop: a box for odd pages (1, 3, ...; indexes 0, 2, ...) and
/// one for even pages, or None where the whole page shows.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Crop {
    /// The page count it was computed for: another count means another file.
    pub pages: usize,
    pub odd: Option<CropBox>,
    pub even: Option<CropBox>,
}

impl Crop {
    /// The box for page `page` (0-based).
    pub fn for_page(&self, page: usize) -> Option<CropBox> {
        if page.is_multiple_of(2) { self.odd } else { self.even }
    }
}

/// How one PDF is shown, remembered per book.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct PdfView {
    pub view: View,
    /// Crop the margins.
    pub crop: bool,
    /// Steps darker (positive) or lighter; see [`PdfView::CONTRAST`].
    pub contrast: i32,
    /// Computed on first open.
    pub boxes: Option<Crop>,
}

impl Default for PdfView {
    fn default() -> Self {
        Self { view: View::Page, crop: true, contrast: 0, boxes: None }
    }
}

impl PdfView {
    /// Gamma 1.25^-3 (lighter) to 1.25^5 (darker).
    pub const CONTRAST: Steps = Steps::new(-3, 5, 1);
}

/// The error of a PDF that needs a password, which Verso can't ask for.
#[derive(Debug)]
pub struct PasswordProtected;

impl std::fmt::Display for PasswordProtected {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("This PDF is password-protected")
    }
}

impl std::error::Error for PasswordProtected {}

/// One screenful of a page: the `src` pixels of the page drawn at `scale`
/// pixels per point, placed at `at` in the viewport.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Part {
    pub scale: f32,
    pub src: Rect,
    pub at: Point,
}

/// The parts of a `size` (points) page cropped to `crop`, for a viewport
/// of `(width, height)` pixels.
pub fn page_parts(size: (f32, f32), crop: Option<CropBox>, view: View, (vw, vh): (i32, i32)) -> Vec<Part> {
    let (pw, ph) = size;
    let b = crop.filter(|b| b.valid()).unwrap_or(CropBox { left: 0.0, top: 0.0, right: 1.0, bottom: 1.0 });
    let (x0, y0, bw, bh) = (b.left * pw, b.top * ph, (b.right - b.left) * pw, (b.bottom - b.top) * ph);
    if !(bw > 0.0 && bh > 0.0) || vw <= 0 || vh <= 0 {
        return vec![Part { scale: 1.0, src: Rect::new(0, 0, 1, 1), at: Point::default() }];
    }
    let round = |v: f32| v.round() as i32;
    match view {
        View::Page => {
            let scale = (vw as f32 / bw).min(vh as f32 / bh);
            let (w, h) = (round(bw * scale).clamp(1, vw), round(bh * scale).clamp(1, vh));
            let src = Rect::new(round(x0 * scale), round(y0 * scale), w, h);
            vec![Part { scale, src, at: Point::new((vw - w) / 2, (vh - h) / 2) }]
        }
        View::Width => slices(x0, y0, bw, bh, (vw, vh)),
        View::Columns => {
            let mut parts = slices(x0, y0, bw / 2.0, bh, (vw, vh));
            parts.extend(slices(x0 + bw / 2.0, y0, bw / 2.0, bh, (vw, vh)));
            parts
        }
    }
}

/// Upper bound on vertical slices for one page (or column), so a malformed
/// page box with an extreme aspect ratio can't OOM.
const MAX_SLICES: i32 = 256;

/// The box (x0, y0, bw, bh points) fit to the viewport's width and cut into
/// viewport-high slices that overlap by `OVERLAP`, the last one aligned to
/// the box's bottom. A box shorter than the viewport is one part, centred.
fn slices(x0: f32, y0: f32, bw: f32, bh: f32, (vw, vh): (i32, i32)) -> Vec<Part> {
    let scale = vw as f32 / bw;
    let (x, top, height) = (x0 * scale, y0 * scale, (bh * scale).round() as i32);
    let src = |y: i32, h: i32| Rect::new(x.round() as i32, top.round() as i32 + y, vw, h);
    if height <= vh {
        return vec![Part { scale, src: src(0, height.max(1)), at: Point::new(0, (vh - height) / 2) }];
    }
    let step = (vh - (vh as f32 * OVERLAP).round() as i32).max(1);
    let count = (((height as i64 - vh as i64 + step as i64 - 1) / step as i64 + 1).min(MAX_SLICES as i64)) as i32;
    (0..count)
        .map(|i| {
            let y = if i + 1 == count { height - vh } else { i * step };
            Part { scale, src: src(y, vh), at: Point::default() }
        })
        .collect()
}

/// `pdf:<page>` for a page's first part, else `pdf:<page>.<part>`.
pub fn position(page: usize, part: usize) -> Position {
    Position(if part == 0 { format!("pdf:{page}") } else { format!("pdf:{page}.{part}") })
}

/// The page and part of a PDF position.
pub fn parse_position(p: &Position) -> Option<(usize, usize)> {
    let rest = p.0.strip_prefix("pdf:")?;
    let (page, part) = rest.split_once('.').unwrap_or((rest, "0"));
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if !digits(page) || !digits(part) {
        return None;
    }
    Some((page.parse().ok()?, part.parse().ok()?))
}

/// The area of a `width` × `height` screen pages are drawn in: all of its
/// width, and between any enabled top and bottom bars or progress line
/// (ignoring reflowable text margins).
pub fn viewport(width: u32, height: u32, dpi: u32, layout: &PageLayout) -> Rect {
    let (w, h) = (width as i32, height as i32);
    let g = layout.fixed_geometry(w, h, dpi as f32);
    let (top, bottom) = (g.top.clamp(0, h / 4), g.bottom.clamp(0, h / 4));
    Rect::new(0, top, w, h - top - bottom)
}

/// Fills `out` (rows of `stride` bytes) with white, except the `w` × `h`
/// bytes from byte `x` of row `y`.
fn fill_around(out: &mut [u8], stride: usize, (x, y): (usize, usize), (w, h): (usize, usize)) {
    let (above, rest) = out.split_at_mut((y * stride).min(out.len()));
    above.fill(255);
    for row in rest.chunks_mut(stride).take(h) {
        let (start, end) = (x.min(row.len()), (x + w).min(row.len()));
        row[..start].fill(255);
        row[end..].fill(255);
    }
    let below = ((y + h) * stride).min(out.len());
    out[below..].fill(255);
}

/// Maps the colour channels of `n`-byte pixels (gray, or RGB before a
/// fourth byte) through `table`.
fn apply_table(line: &mut [u8], n: usize, table: &[u8; 256]) {
    if n == 1 {
        line.iter_mut().for_each(|v| *v = table[*v as usize]);
        return;
    }
    for px in line.chunks_exact_mut(n) {
        for v in &mut px[..3] {
            *v = table[*v as usize];
        }
    }
}

/// Inverts the first three bytes of each 4-byte pixel, leaving the fourth.
fn flip_rgb(line: &mut [u8]) {
    for px in line.as_chunks_mut::<4>().0 {
        *px = (u32::from_le_bytes(*px) ^ 0x00ff_ffff).to_le_bytes();
    }
}

/// The ink box of a `w` × `h` gray picture, or None when it has no ink.
fn content_box(px: &[u8], w: usize, h: usize) -> Option<CropBox> {
    let mut rows = vec![0u32; h];
    let mut cols = vec![0u32; w];
    for (y, row) in px.chunks_exact(w).take(h).enumerate() {
        for (x, &v) in row.iter().enumerate() {
            if v < INK {
                rows[y] += 1;
                cols[x] += 1;
            }
        }
    }
    let span = |counts: &[u32], len: usize| {
        let min = (len as f32 * SPECK).max(1.0);
        let first = counts.iter().position(|&c| c as f32 > min)?;
        let last = counts.iter().rposition(|&c| c as f32 > min)?;
        Some((first as f32 / counts.len() as f32, (last + 1) as f32 / counts.len() as f32))
    };
    let (left, right) = span(&cols, h)?;
    let (top, bottom) = span(&rows, w)?;
    Some(CropBox { left, top, right, bottom })
}

/// A search hit's rectangles (`boxes`, page points) as pixels of `part`, in
/// the part's own frame and clipped to it.
fn part_rects(part: &Part, boxes: &[[f32; 4]]) -> Vec<Rect> {
    let frame = Rect::new(0, 0, part.src.w, part.src.h);
    boxes
        .iter()
        .filter_map(|&[x0, y0, x1, y1]| {
            let px = |v: f32, round: fn(f32) -> f32| round(v * part.scale) as i32;
            let (left, top) = (px(x0, f32::floor) - part.src.x, px(y0, f32::floor) - part.src.y);
            let (right, bottom) = (px(x1, f32::ceil) - part.src.x, px(y1, f32::ceil) - part.src.y);
            Rect::new(left, top, right - left, bottom - top).intersect(&frame)
        })
        .collect()
}

/// The part that shows most of a search hit's first rectangle; the first of
/// those when the parts overlap.
fn hit_part(parts: &[Part], boxes: &[[f32; 4]]) -> usize {
    let first = &boxes[..boxes.len().min(1)];
    let mut best = (0, 0);
    for (i, part) in parts.iter().enumerate() {
        let area: i64 = part_rects(part, first).iter().map(|r| i64::from(r.w) * i64::from(r.h)).sum();
        if area > best.1 {
            best = (i, area);
        }
    }
    best.0
}

/// The book's crop from the content boxes of sample pages, by page index
/// (None for a blank page).
fn book_crop(pages: usize, samples: &[(usize, Option<CropBox>)]) -> Crop {
    let union =
        |parity: usize| samples.iter().filter(|(p, _)| p % 2 == parity).filter_map(|(_, b)| *b).reduce(CropBox::union);
    let (mut odd, mut even) = (union(0), union(1));
    match (odd, even) {
        (Some(a), Some(b)) if a.close_to(b) => (odd, even) = (Some(a.union(b)), Some(a.union(b))),
        // A parity without samples crops like the other.
        (Some(_), None) => even = odd,
        (None, Some(_)) => odd = even,
        _ => {}
    }
    let finish = |b: Option<CropBox>| {
        let b = b?;
        let b = CropBox {
            left: (b.left - CROP_PADDING).max(0.0),
            top: (b.top - CROP_PADDING).max(0.0),
            right: (b.right + CROP_PADDING).min(1.0),
            bottom: (b.bottom + CROP_PADDING).min(1.0),
        };
        ((b.right - b.left) * (b.bottom - b.top) <= KEEP_WHOLE && b.valid()).then_some(b)
    };
    Crop { pages, odd: finish(odd), even: finish(even) }
}

/// The pages sampled for the crop: a few around `near` and the rest spread
/// over the book, skipping the first page (usually a cover) when there are
/// others.
fn crop_samples(pages: usize, near: usize) -> Vec<usize> {
    if pages <= 1 {
        return vec![0; pages];
    }
    let mut out = Vec::with_capacity(CROP_SAMPLES);
    let add = |out: &mut Vec<usize>, p: usize| {
        if (1..pages).contains(&p) && !out.contains(&p) && out.len() < CROP_SAMPLES {
            out.push(p);
        }
    };
    for p in [Some(near), near.checked_add(1), near.checked_sub(1), near.checked_add(2)].into_iter().flatten() {
        add(&mut out, p);
    }
    // The rest evenly spread; finer steps where they land on taken pages.
    let spread = CROP_SAMPLES - out.len();
    for slots in [spread, spread * 2, spread * 4] {
        for i in 0..slots {
            add(&mut out, 1 + (2 * i + 1) * (pages - 1) / (2 * slots));
        }
    }
    out.sort_unstable();
    out
}

/// `max_chars` or so of `text` from its start, whitespace collapsed,
/// ending on a word boundary.
fn opening_words(text: &str, max_chars: usize) -> String {
    let mut out = String::new();
    for word in text.split_whitespace() {
        let len = out.chars().count();
        if len > 0 && len + 1 + word.chars().count() > max_chars {
            break;
        }
        if len > 0 {
            out.push(' ');
        }
        out.extend(word.chars().take(max_chars));
    }
    out
}

/// The byte ranges of `needle` in `hay`, ignoring case, without overlaps.
/// A whitespace run matches any whitespace run, line breaks included, as in
/// MuPDF's search.
fn find_caseless(hay: &str, needle: &str) -> Vec<std::ops::Range<usize>> {
    // None stands for a whitespace run.
    let mut want: Vec<Option<char>> = Vec::new();
    for c in needle.trim().chars() {
        if !c.is_whitespace() {
            want.extend(c.to_lowercase().map(Some));
        } else if want.last() != Some(&None) {
            want.push(None);
        }
    }
    let mut found = Vec::new();
    if want.is_empty() {
        return found;
    }
    let mut from = 0;
    while let Some(first) = hay[from..].chars().next() {
        match match_caseless(hay, from, &want) {
            Some(end) => {
                found.push(from..end);
                from = end;
            }
            None => from += first.len_utf8(),
        }
    }
    found
}

/// The end of `want` (from `find_caseless`) matched at `start` in `hay`.
fn match_caseless(hay: &str, start: usize, want: &[Option<char>]) -> Option<usize> {
    let mut want = want.iter();
    let mut chars = hay[start..].char_indices().peekable();
    let mut end = start;
    while let Some(w) = want.next() {
        let (i, c) = chars.next()?;
        end = start + i + c.len_utf8();
        match w {
            None => {
                if !c.is_whitespace() {
                    return None;
                }
                while chars.next_if(|(_, c)| c.is_whitespace()).is_some() {}
            }
            Some(w) => {
                let mut lower = c.to_lowercase();
                if lower.next() != Some(*w) {
                    return None;
                }
                // A letter lowercasing to several must match them all.
                for l in lower {
                    if want.next() != Some(&Some(l)) {
                        return None;
                    }
                }
            }
        }
    }
    Some(end)
}

/// Up to `max` characters of `text` (one line) next to a hit, cut on a
/// word boundary: the end of it when `before`, else the start.
fn snippet(text: &str, max: usize, before: bool) -> String {
    let count = text.chars().count();
    if count <= max {
        return text.to_string();
    }
    if before {
        let cut: String = text.chars().skip(count - max).collect();
        match cut.find(char::is_whitespace) {
            Some(i) if i + 1 < cut.len() => cut[i..].trim_start().to_string(),
            _ => cut,
        }
    } else {
        let cut: String = text.chars().take(max).collect();
        match cut.rfind(char::is_whitespace) {
            Some(i) if i > 0 => cut[..i].to_string(),
            _ => cut,
        }
    }
}

/// An open MuPDF document and its own context. Every call goes through the
/// shim, which keeps MuPDF's longjmps on the C side.
struct Pdf {
    ctx: *mut sys::VmCtx,
    doc: *mut sys::VmDoc,
}

/// What the file is called in messages: a comic, else a PDF.
fn noun(path: &Path) -> &'static str {
    match crate::library::format::BookFormat::from_path(path) {
        Some(crate::library::format::BookFormat::Comic) => "comic",
        _ => "PDF",
    }
}

impl Pdf {
    fn open(path: &Path, max_store: usize) -> Result<Self> {
        Self::open_as(path, max_store, noun(path))
    }

    /// [`Self::open`], calling the file `noun` in errors.
    fn open_as(path: &Path, max_store: usize, noun: &str) -> Result<Self> {
        use std::os::unix::ffi::OsStrExt;
        let c_path = CString::new(path.as_os_str().as_bytes()).context("the file name has a NUL byte")?;
        // SAFETY: a new context, owned by the returned value or dropped here.
        let ctx = unsafe { sys::vm_ctx_new(max_store) };
        ensure!(!ctx.is_null(), "out of memory opening the {noun}");
        let mut doc = std::ptr::null_mut();
        // SAFETY: ctx is valid; doc is written only on success.
        let code = unsafe { sys::vm_open(ctx, c_path.as_ptr(), &mut doc) };
        if code != sys::VM_OK {
            // SAFETY: the message is copied before the context is dropped.
            let message = unsafe { CStr::from_ptr(sys::vm_error(ctx)) }.to_string_lossy().into_owned();
            unsafe { sys::vm_ctx_drop(ctx) };
            if code == sys::VM_PASSWORD {
                return Err(PasswordProtected.into());
            }
            bail!("Couldn't open the {noun}: {message}");
        }
        Ok(Self { ctx, doc })
    }

    fn check(&self, code: c_int) -> Result<()> {
        if code == sys::VM_OK {
            return Ok(());
        }
        // SAFETY: vm_error returns a NUL-terminated string owned by the context.
        bail!("{}", unsafe { CStr::from_ptr(sys::vm_error(self.ctx)) }.to_string_lossy())
    }

    fn page_count(&self) -> Result<usize> {
        let mut n = 0;
        self.check(unsafe { sys::vm_page_count(self.ctx, self.doc, &mut n) })?;
        Ok(n.max(0) as usize)
    }

    /// The page's size in points; not positive (an empty rectangle) for a
    /// comic page whose image can't be loaded.
    fn page_size(&self, page: usize) -> Result<(f32, f32)> {
        let (mut w, mut h) = (0.0, 0.0);
        self.check(unsafe { sys::vm_page_size(self.ctx, self.doc, c_int::try_from(page)?, &mut w, &mut h) })?;
        Ok((w, h))
    }

    /// Renders `src` of page `page` at `scale` into `out` from byte
    /// `offset`, `n` bytes per pixel (1 gray, 4 RGBA) and `stride` bytes per
    /// row. Returns whether the page draws images.
    #[allow(clippy::too_many_arguments)]
    fn render(
        &self,
        page: usize,
        scale: f32,
        src: Rect,
        n: usize,
        out: &mut [u8],
        offset: usize,
        stride: usize,
    ) -> Result<bool> {
        ensure!(src.w > 0 && src.h > 0, "empty part");
        let end = offset + (src.h as usize - 1) * stride + src.w as usize * n;
        ensure!(end <= out.len() && stride >= src.w as usize * n, "part outside the page buffer");
        let mut images = 0;
        // SAFETY: the rectangle's rows lie inside `out`, checked above.
        let code = unsafe {
            sys::vm_render(
                self.ctx,
                self.doc,
                c_int::try_from(page)?,
                scale,
                src.x,
                src.y,
                src.w,
                src.h,
                n as c_int,
                out.as_mut_ptr().add(offset),
                c_int::try_from(stride)?,
                &mut images,
            )
        };
        self.check(code)?;
        Ok(images != 0)
    }

    /// The ink box of page `page` (of `size` points), drawn small into `buf`.
    fn content_box(&self, page: usize, (pw, ph): (f32, f32), buf: &mut Vec<u8>) -> Result<Option<CropBox>> {
        let scale = CROP_SAMPLE_WIDTH / pw;
        let (w, h) = (CROP_SAMPLE_WIDTH as i32, ((ph * scale).round() as i32).clamp(1, 4000));
        buf.clear();
        buf.resize(w as usize * h as usize, 255);
        self.render(page, scale, Rect::new(0, 0, w, h), 1, buf, 0, w as usize)?;
        Ok(content_box(buf, w as usize, h as usize))
    }

    /// (depth, title, page) per outline entry, depth first.
    fn outline(&self) -> Result<Vec<(usize, String, Option<usize>)>> {
        extern "C" fn entry(user: *mut c_void, depth: c_int, title: *const c_char, page: c_int) {
            // SAFETY: `user` is the Vec below; the title is NUL-terminated.
            let out = unsafe { &mut *(user as *mut Vec<(usize, String, Option<usize>)>) };
            let title = unsafe { CStr::from_ptr(title) }.to_string_lossy().into_owned();
            out.push((depth.max(0) as usize, title, usize::try_from(page).ok()));
        }
        let mut out: Vec<(usize, String, Option<usize>)> = Vec::new();
        let user = &mut out as *mut _ as *mut c_void;
        self.check(unsafe { sys::vm_outline(self.ctx, self.doc, entry, user) })?;
        Ok(out)
    }

    /// The Info value `key`, cut to [`METADATA_BYTES`].
    fn metadata(&self, key: &CStr) -> Option<String> {
        let mut buf = [0 as c_char; METADATA_BYTES];
        let n = unsafe { sys::vm_metadata(self.ctx, self.doc, key.as_ptr(), buf.as_mut_ptr(), buf.len() as c_int) };
        if n < 0 {
            return None;
        }
        // SAFETY: MuPDF NUL-terminates what it copies, even when it cuts.
        let bytes = unsafe { CStr::from_ptr(buf.as_ptr()) }.to_bytes();
        // The cut can end inside a character: drop that partial one.
        let end = match std::str::from_utf8(bytes) {
            Err(e) if e.error_len().is_none() => e.valid_up_to(),
            _ => bytes.len(),
        };
        let value = String::from_utf8_lossy(&bytes[..end]).trim().to_string();
        (!value.is_empty()).then_some(value)
    }

    fn page_text(&self, page: usize) -> Result<String> {
        let (mut text, mut len) = (std::ptr::null_mut(), 0usize);
        self.check(unsafe { sys::vm_page_text(self.ctx, self.doc, c_int::try_from(page)?, &mut text, &mut len) })?;
        Ok(take_text(text, len))
    }

    /// The hits of `needle` on the page, each as its rectangles in points
    /// (`[x0, y0, x1, y1]`, one per line it spans), and the page's text
    /// when there are any (from the same pass, so hyphenated line ends are
    /// joined as the search joins them).
    fn search(&self, page: usize, needle: &CStr) -> Result<(Vec<Vec<[f32; 4]>>, String)> {
        let mut quads = vec![0f32; SEARCH_PAGE_QUADS * 8];
        let mut marks = vec![0 as c_int; SEARCH_PAGE_QUADS];
        let mut count = 0;
        let (mut text, mut len) = (std::ptr::null_mut(), 0usize);
        let code = unsafe {
            sys::vm_search(
                self.ctx,
                self.doc,
                c_int::try_from(page)?,
                needle.as_ptr(),
                quads.as_mut_ptr(),
                marks.as_mut_ptr(),
                SEARCH_PAGE_QUADS as c_int,
                &mut count,
                &mut text,
                &mut len,
            )
        };
        self.check(code)?;
        let text = take_text(text, len);
        let mut hits: Vec<Vec<[f32; 4]>> = Vec::new();
        for (q, &mark) in quads.as_chunks::<8>().0.iter().zip(&marks).take(count.max(0) as usize) {
            let xs = [q[0], q[2], q[4], q[6]];
            let ys = [q[1], q[3], q[5], q[7]];
            let rect = [
                xs.iter().copied().fold(f32::INFINITY, f32::min),
                ys.iter().copied().fold(f32::INFINITY, f32::min),
                xs.iter().copied().fold(f32::NEG_INFINITY, f32::max),
                ys.iter().copied().fold(f32::NEG_INFINITY, f32::max),
            ];
            match hits.get_mut(mark.max(0) as usize) {
                Some(hit) => hit.push(rect),
                None => hits.push(vec![rect]),
            }
        }
        Ok((hits, text))
    }
}

/// The text a `vm_` call returned (`len` bytes, or null), freed.
fn take_text(text: *mut c_char, len: usize) -> String {
    if text.is_null() {
        return String::new();
    }
    // SAFETY: a non-null `text` holds `len` bytes, malloc'ed by the shim.
    let s = String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(text as *const u8, len) }).into_owned();
    unsafe { sys::vm_free(text.cast()) };
    s
}

impl Drop for Pdf {
    fn drop(&mut self) {
        // SAFETY: both were created by `open` and are dropped once, the
        // document first.
        unsafe {
            sys::vm_doc_drop(self.ctx, self.doc);
            sys::vm_ctx_drop(self.ctx);
        }
    }
}

/// What the library shows of a PDF: the Info title and author, empty when
/// missing.
#[derive(Debug, Default, PartialEq)]
pub struct Info {
    pub title: String,
    pub authors: String,
}

/// The entry called `name` (any case) in the ZIP or TAR archive at `path`, or
/// None when there is none or it is larger than `limit` bytes. Opens a
/// context of its own like [`info`].
pub fn archive_entry(path: &Path, name: &str, limit: usize) -> Result<Option<Vec<u8>>> {
    use std::os::unix::ffi::OsStrExt;
    let c_path = CString::new(path.as_os_str().as_bytes()).context("the file name has a NUL byte")?;
    let c_name = CString::new(name).context("the entry name has a NUL byte")?;
    // SAFETY: a new context, dropped before returning.
    let ctx = unsafe { sys::vm_ctx_new(LIBRARY_STORE_BYTES) };
    ensure!(!ctx.is_null(), "out of memory opening the archive");
    let (mut data, mut len) = (std::ptr::null_mut(), 0usize);
    // SAFETY: ctx is valid; on success data is null or holds len bytes, freed below.
    let code = unsafe { sys::vm_archive_entry(ctx, c_path.as_ptr(), c_name.as_ptr(), limit, &mut data, &mut len) };
    let result = if code == sys::VM_OK {
        // SAFETY: as above; the bytes are copied before they are freed.
        Ok((!data.is_null()).then(|| unsafe { std::slice::from_raw_parts(data, len) }.to_vec()))
    } else {
        Err(anyhow::anyhow!("{}", unsafe { CStr::from_ptr(sys::vm_error(ctx)) }.to_string_lossy()))
    };
    unsafe {
        sys::vm_free(data.cast());
        sys::vm_ctx_drop(ctx);
    }
    result
}

/// The title and author of the PDF or comic at `path` (`noun` names it in
/// errors; a comic has neither). Fails for files MuPDF can't
/// open or repair, with [`PasswordProtected`] for locked ones.
pub fn info(path: &Path, noun: &str) -> Result<Info> {
    let pdf = Pdf::open_as(path, LIBRARY_STORE_BYTES, noun)?;
    ensure!(pdf.page_count()? > 0, "The {noun} has no pages");
    Ok(Info {
        title: pdf.metadata(c"info:Title").unwrap_or_default(),
        authors: pdf.metadata(c"info:Author").unwrap_or_default(),
    })
}

/// The PDF's cover: page 1 cropped to its content like a book page, fit
/// inside `width` × `height`, or filling it cropped centred when `fill` is
/// true. Returns its size and RGBA pixels.
pub fn cover(path: &Path, width: u32, height: u32, fill: bool) -> Result<(u32, u32, Vec<u8>)> {
    let pdf = Pdf::open(path, LIBRARY_STORE_BYTES)?;
    let (pw, ph) = pdf.page_size(0)?;
    ensure!(pw > 0.0 && ph > 0.0, "page 1 has no size");
    let found = pdf.content_box(0, (pw, ph), &mut Vec::new())?;
    let b = book_crop(1, &[(0, found)]).odd.unwrap_or(CropBox { left: 0.0, top: 0.0, right: 1.0, bottom: 1.0 });
    let (bw, bh) = ((b.right - b.left) * pw, (b.bottom - b.top) * ph);
    let (sx, sy) = (width as f32 / bw, height as f32 / bh);
    let scale = if fill { sx.max(sy) } else { sx.min(sy) };
    let w = ((bw * scale).round() as u32).clamp(1, width);
    let h = ((bh * scale).round() as u32).clamp(1, height);
    // Fill's overflow is cut off centred.
    let x = b.left * pw * scale + ((bw * scale - w as f32) / 2.0).max(0.0);
    let y = b.top * ph * scale + ((bh * scale - h as f32) / 2.0).max(0.0);
    let src = Rect::new(x.round() as i32, y.round() as i32, w as i32, h as i32);
    let mut px = vec![255; w as usize * h as usize * 4];
    pdf.render(0, scale, src, 4, &mut px, 0, w as usize * 4)?;
    Ok((w, h, px))
}

/// The text of the first pages, whitespace collapsed, until it holds
/// `limit` bytes: empty for scans. Pages whose text can't be read are skipped.
pub fn sample_text(path: &Path, limit: usize) -> Result<String> {
    let pdf = Pdf::open(path, LIBRARY_STORE_BYTES)?;
    let mut text = String::new();
    for page in 0..pdf.page_count()?.min(SAMPLE_PAGES) {
        let Ok(page_text) = pdf.page_text(page) else { continue };
        for word in page_text.split_whitespace() {
            if !text.is_empty() {
                text.push(' ');
            }
            text.push_str(word);
        }
        if text.len() >= limit {
            break;
        }
    }
    Ok(text)
}

struct Search {
    query: String,
    needle: CString,
    next: usize,
    found: usize,
    status: SearchStatus,
}

/// An open PDF on `verso-book`: the view it is shown in and the page and
/// part on screen.
pub struct PdfDocument {
    pdf: Pdf,
    pages: usize,
    screen: (u32, u32),
    viewport: Rect,
    view: PdfView,
    page: usize,
    part: usize,
    sizes: HashMap<usize, (f32, f32)>,
    /// Whether a page drew images, for the pages drawn so far.
    images: HashMap<usize, bool>,
    gamma: Option<[u8; 256]>,
    search: Option<Search>,
    /// A comic: its pages are pictures, which dark mode leaves as they are.
    comic: bool,
    path: std::path::PathBuf,
    metadata: Option<Metadata>,
}

impl PdfDocument {
    /// Opens the PDF at `path` for a `screen`-sized display with `layout`'s
    /// bars, in `view` (the defaults when None). Computes the crop when the
    /// view has none for this file, sampling pages around `near`.
    pub fn open(
        path: &Path,
        screen: (u32, u32),
        dpi: u32,
        layout: &PageLayout,
        view: Option<PdfView>,
        near: usize,
    ) -> Result<Self> {
        let pdf = Pdf::open(path, STORE_BYTES)?;
        let pages = pdf.page_count()?;
        ensure!(pages > 0, "The PDF has no pages");
        let mut view = view.unwrap_or_default();
        view.contrast = PdfView::CONTRAST.clamp(view.contrast);
        let mut d = Self {
            pdf,
            pages,
            screen,
            viewport: viewport(screen.0, screen.1, dpi, layout),
            view,
            page: 0,
            part: 0,
            sizes: HashMap::new(),
            images: HashMap::new(),
            gamma: None,
            search: None,
            comic: crate::library::format::BookFormat::from_path(path)
                == Some(crate::library::format::BookFormat::Comic),
            path: path.to_owned(),
            metadata: None,
        };
        d.set_contrast(d.view.contrast);
        if d.view.boxes.is_none_or(|c| c.pages != pages) {
            let started = Instant::now();
            d.view.boxes = Some(d.compute_crop(near.min(pages - 1)));
            log::info!("pdf crop {:?} in {:?}", d.view.boxes, started.elapsed());
        }
        Ok(d)
    }

    /// The view the PDF is shown in, with its crop.
    pub fn view(&self) -> &PdfView {
        &self.view
    }

    /// Shows the PDF in `view`, keeping the computed crop when `view` has
    /// none for this file. The page stays; a part the new view lacks reads
    /// as the page's first.
    pub fn set_view(&mut self, mut view: PdfView) {
        if view.boxes.is_none_or(|c| c.pages != self.pages) {
            view.boxes = self.view.boxes;
        }
        let contrast = view.contrast;
        self.view = view;
        self.set_contrast(contrast);
        self.part();
    }

    fn compute_crop(&mut self, near: usize) -> Crop {
        let mut samples = Vec::new();
        let mut buf = Vec::new();
        for page in crop_samples(self.pages, near) {
            let Ok(size) = self.size(page) else { continue };
            match self.pdf.content_box(page, size, &mut buf) {
                Ok(found) => samples.push((page, found)),
                Err(e) => log::warn!("pdf crop: page {}: {e:#}", page + 1),
            }
        }
        book_crop(self.pages, &samples)
    }

    fn size(&mut self, page: usize) -> Result<(f32, f32)> {
        if let Some(&size) = self.sizes.get(&page) {
            return Ok(size);
        }
        let size = match self.pdf.page_size(page)? {
            (w, h) if w > 0.0 && h > 0.0 => (w, h),
            // A comic page whose image MuPDF can't load has no size: it
            // shows blank, filling the viewport, rather than failing.
            _ => {
                log::warn!("pdf: page {} has no size", page + 1);
                (self.viewport.w.max(1) as f32, self.viewport.h.max(1) as f32)
            }
        };
        self.sizes.insert(page, size);
        Ok(size)
    }

    /// The parts of page `page` in the current view.
    pub fn parts(&mut self, page: usize) -> Result<Vec<Part>> {
        let size = self.size(page)?;
        let crop = if self.view.crop { self.view.boxes.and_then(|c| c.for_page(page)) } else { None };
        Ok(page_parts(size, crop, self.view.view, (self.viewport.w, self.viewport.h)))
    }

    /// Moves to part `part` of page `page` (both clamped);
    /// `thread::LAST_PART` or any part past the end is the last one.
    pub fn go_to(&mut self, page: usize, part: usize) {
        self.page = page.min(self.pages - 1);
        let parts = self.parts(self.page).map_or(1, |p| p.len());
        self.part = part.min(parts - 1);
    }

    /// The current part and the current page's part count.
    pub fn part(&mut self) -> (usize, usize) {
        let parts = self.parts(self.page).map_or(1, |p| p.len());
        if self.part >= parts {
            self.part = 0;
        }
        (self.part, parts)
    }

    /// The current page and part.
    pub fn here(&mut self) -> (usize, usize) {
        (self.page, self.part().0)
    }

    /// The page and progress of `position`, without moving.
    pub fn locate(&mut self, position: &Position) -> Option<(usize, u32)> {
        let (page, _) = parse_position(position).filter(|(page, _)| *page < self.pages)?;
        Some((page, self.progress(page, 0, 1)))
    }

    fn progress(&self, page: usize, part: usize, parts: usize) -> u32 {
        let at = page as f64 + part as f64 / parts.max(1) as f64;
        (at / self.pages as f64 * 10000.0).round().clamp(0.0, 10000.0) as u32
    }

    /// The opening words of page `page`, for a page bookmark. A page
    /// without text gives an empty end and text.
    pub fn page_opening(&mut self, page: usize, max_chars: usize) -> Result<Opening> {
        ensure!(page < self.pages, "The page is no longer in the book.");
        let text = opening_words(&self.pdf.page_text(page)?, max_chars);
        let start = position(page, 0);
        let end = if text.is_empty() { Position::default() } else { start.clone() };
        Ok(Opening { range: TextRange { start, end }, text })
    }

    /// A search hit's rectangles (`boxes`, page points) on screen, over the
    /// part `at` names (its page's first when the part no longer exists),
    /// mapped through the crop, scale and part.
    pub fn hit_rects(&mut self, at: &Position, boxes: &[[f32; 4]]) -> Result<Vec<Rect>> {
        let (page, part) =
            parse_position(at).filter(|(page, _)| *page < self.pages).context("The page is no longer in the book.")?;
        let parts = self.parts(page)?;
        let part = parts.get(part).or(parts.first()).context("page without parts")?;
        let (x, y) = (self.viewport.x + part.at.x, self.viewport.y + part.at.y);
        Ok(part_rects(part, boxes).into_iter().map(|r| Rect { x: r.x + x, y: r.y + y, ..r }).collect())
    }

    /// `dark`: a comic's part is drawn pre-flipped, so the screen shows it
    /// as it is; a PDF's is flipped with the rest of the screen.
    fn draw_part(&mut self, out: &mut [u8], stride: usize, n: usize, dark: bool) -> Result<()> {
        let (screen_w, screen_h) = (self.screen.0 as usize, self.screen.1 as usize);
        ensure!(stride >= screen_w * n && out.len() >= stride * screen_h, "page buffer too small");
        let (index, _) = self.part();
        let part = self.parts(self.page)?[index];
        let (x, y) = (self.viewport.x + part.at.x, self.viewport.y + part.at.y);
        ensure!(x >= 0 && y >= 0, "part outside the screen");
        let offset = y as usize * stride + x as usize * n;
        // MuPDF clears the part itself.
        fill_around(out, stride, (x as usize * n, y as usize), (part.src.w as usize * n, part.src.h as usize));
        let images = self.pdf.render(self.page, part.scale, part.src, n, out, offset, stride)?;
        self.images.insert(self.page, images);
        let flip = if dark && self.comic { 0xff } else { 0 };
        // Pictures on a gray screen are dithered to the panel's grays (the
        // whole part: MuPDF only says whether the page drew any).
        let dither = images && n == 1;
        if self.gamma.is_none() && flip == 0 && !dither {
            return Ok(());
        }
        let gamma: [u8; 256] = std::array::from_fn(|v| self.gamma.map_or(v as u8, |g| g[v]));
        let table: [u8; 256] = std::array::from_fn(|v| gamma[v] ^ flip);
        for row in 0..part.src.h as usize {
            let start = offset + row * stride;
            let line = &mut out[start..start + part.src.w as usize * n];
            if dither {
                // Dithered in light polarity, then flipped like the table.
                line.iter_mut().for_each(|v| *v = gamma[*v as usize]);
                dither_row(line, x as usize, y as usize + row);
                if flip != 0 {
                    line.iter_mut().for_each(|v| *v ^= flip);
                }
            } else if n == 4 && self.gamma.is_none() {
                // Only the dark comic's flip: the table's result, a word at a time.
                flip_rgb(line);
            } else {
                apply_table(line, n, &table);
            }
        }
        Ok(())
    }

    fn search_page(&mut self, page: usize, needle: &CStr, query: &str) -> Result<Vec<SearchHit>> {
        let (boxes, text) = self.pdf.search(page, needle)?;
        if boxes.is_empty() {
            return Ok(Vec::new());
        }
        // Context comes from the page's text: its hits, in the same order.
        let mut found = find_caseless(&text, query);
        // Where the two disagree (MuPDF's caseless match isn't ours), pairing
        // by index would give later hits another hit's words: show none.
        if found.len() != boxes.len() {
            found.clear();
        }
        // A hit opens the part that shows it.
        let parts = self.parts(page)?;
        Ok(boxes
            .into_iter()
            .enumerate()
            .map(|(i, boxes)| {
                let (before, matched, after) = match found.get(i) {
                    Some(r) => {
                        let line_start = text[..r.start].rfind('\n').map_or(0, |i| i + 1);
                        let line_end = text[r.end..].find('\n').map_or(text.len(), |i| r.end + i);
                        (
                            snippet(&text[line_start..r.start], SNIPPET_BEFORE, true),
                            text[r.clone()].split_whitespace().collect::<Vec<_>>().join(" "),
                            snippet(&text[r.end..line_end], SNIPPET_AFTER, false),
                        )
                    }
                    None => (String::new(), query.to_string(), String::new()),
                };
                let at = position(page, hit_part(&parts, &boxes));
                SearchHit {
                    range: TextRange { start: at.clone(), end: at.clone() },
                    page,
                    before,
                    matched,
                    after,
                    boxes,
                }
            })
            .collect())
    }
}

impl Document for PdfDocument {
    /// Only a search hit's rectangles: PDFs have no text selection yet.
    fn select(&mut self, page: usize, query: &SelectionQuery) -> Result<Option<Selection>> {
        let SelectionQuery::Boxes { at, boxes } = query else { return Ok(None) };
        Ok(Some(Selection {
            range: TextRange { start: at.clone(), end: at.clone() },
            text: String::new(),
            rects: self.hit_rects(at, boxes)?,
            start_page: page,
            start_visible: true,
            end_visible: true,
            start_rtl: false,
            end_rtl: false,
            context: None,
        }))
    }

    fn search_start(&mut self, query: &str) -> Result<()> {
        let query = query.trim().to_string();
        let needle = CString::new(query.as_str())?;
        let status = if query.is_empty() { SearchStatus::Finished } else { SearchStatus::Searching };
        self.search = Some(Search { query, needle, next: 0, found: 0, status });
        Ok(())
    }

    fn search_step(&mut self, budget: Duration) -> Result<SearchBatch> {
        let Some(mut s) = self.search.take() else { bail!("no search") };
        let started = Instant::now();
        let mut hits = Vec::new();
        while s.status == SearchStatus::Searching && started.elapsed() < budget {
            if s.next >= self.pages {
                s.status = SearchStatus::Finished;
                break;
            }
            let page = s.next;
            s.next += 1;
            let mut found = match self.search_page(page, &s.needle, &s.query) {
                Ok(found) => found,
                Err(e) => {
                    log::warn!("pdf search: page {}: {e:#}", page + 1);
                    continue;
                }
            };
            if s.found + found.len() >= SEARCH_MAX_HITS {
                found.truncate(SEARCH_MAX_HITS - s.found);
                s.status = SearchStatus::Limited;
            }
            s.found += found.len();
            hits.append(&mut found);
            if s.next >= self.pages && s.status == SearchStatus::Searching {
                s.status = SearchStatus::Finished;
            }
        }
        let batch = SearchBatch { hits, searched_pages: s.next, pages: self.pages, status: s.status };
        self.search = Some(s);
        Ok(batch)
    }

    fn page_info(&mut self) -> Result<PageInfo> {
        let (part, parts) = self.part();
        Ok(PageInfo {
            page: self.page,
            position: position(self.page, part),
            progress: self.progress(self.page, part, parts),
            offset: None,
            has_images: self.images.get(&self.page).copied().unwrap_or(false),
            links: Vec::new(),
            images: Vec::new(),
        })
    }

    fn go_to_position(&mut self, p: &Position) -> Result<()> {
        let Some((page, part)) = parse_position(p).filter(|(page, _)| *page < self.pages) else {
            bail!("saved position isn't in this book");
        };
        self.page = page;
        // A part the view no longer has reads as the page's first.
        self.part = part;
        self.part();
        Ok(())
    }

    fn text_offsets(&mut self, _positions: &[Position]) -> Option<(Vec<Option<u64>>, u64)> {
        None
    }

    fn toc(&mut self) -> Result<Vec<TocEntry>> {
        let mut entries: Vec<TocEntry> = self
            .pdf
            .outline()?
            .into_iter()
            .filter_map(|(depth, title, page)| {
                let page = page?;
                Some(TocEntry { title, level: depth + 1, page, position: position(page, 0), y: None })
            })
            .collect();
        entries.sort_by_key(|e| e.page);
        Ok(entries)
    }

    fn metadata(&mut self) -> Metadata {
        self.metadata
            .get_or_insert_with(|| {
                // A comic's title and writers are in its ComicInfo.xml, as in the library.
                if self.comic {
                    let meta = crate::library::comic::read_metadata(&self.path).unwrap_or_default();
                    return Metadata {
                        title: meta.title,
                        authors: meta.authors,
                        language: meta.language,
                        publisher_fonts: false,
                    };
                }
                Metadata {
                    title: self.pdf.metadata(c"info:Title").unwrap_or_default(),
                    authors: self.pdf.metadata(c"info:Author").unwrap_or_default(),
                    language: String::new(),
                    publisher_fonts: false,
                }
            })
            .clone()
    }

    /// Only the page layout applies: its bars set the viewport.
    fn set_typography(&mut self, _t: &Typography, dpi: u32, layout: &PageLayout) -> Result<()> {
        self.viewport = viewport(self.screen.0, self.screen.1, dpi, layout);
        self.part();
        Ok(())
    }

    fn set_contrast(&mut self, contrast: i32) {
        self.view.contrast = PdfView::CONTRAST.clamp(contrast);
        self.gamma = (self.view.contrast != 0).then(|| {
            let g = 1.25f32.powi(self.view.contrast);
            std::array::from_fn(|v| (255.0 * (v as f32 / 255.0).powf(g)).round() as u8)
        });
    }

    fn contrast(&self) -> i32 {
        self.view.contrast
    }

    fn page_count(&mut self) -> usize {
        self.pages
    }

    fn current_page(&mut self) -> usize {
        self.page
    }

    fn go_to_page(&mut self, page: usize) {
        self.go_to(page, 0);
    }

    fn draw(&mut self, out: &mut [u8], stride: usize, dark: bool) -> Result<()> {
        self.draw_part(out, stride, 1, dark)
    }

    fn draw_rgba(&mut self, out: &mut [u8], stride: usize, dark: bool) -> Result<()> {
        self.draw_part(out, stride, 4, dark)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures");
    const LETTER: (f32, f32) = (612.0, 792.0);

    fn open(name: &str, view: View, screen: (u32, u32)) -> PdfDocument {
        let view = PdfView { view, ..PdfView::default() };
        PdfDocument::open(&Path::new(FIXTURES).join(name), screen, 150, &PageLayout::default(), Some(view), 0).unwrap()
    }

    fn crop(name: &str) -> Crop {
        open(name, View::Page, (600, 800)).view().boxes.unwrap()
    }

    fn near(a: f32, b: f32, what: &str) {
        assert!((a - b).abs() < 0.02, "{what}: {a} vs {b}");
    }

    #[test]
    fn long_info_values_are_cut_at_a_character() {
        // A 2000-character UTF-16 title of two-byte UTF-8 characters: the cut
        // at an odd byte count lands inside one.
        let title = format!("FEFF{}", "00E9".repeat(2000));
        let pdf = format!(
            "%PDF-1.4\n1 0 obj <</Type/Catalog/Pages 2 0 R>> endobj\n\
             2 0 obj <</Type/Pages/Kids[3 0 R]/Count 1>> endobj\n\
             3 0 obj <</Type/Page/Parent 2 0 R/MediaBox[0 0 612 792]>> endobj\n\
             4 0 obj <</Title <{title}>/Author (A. Writer)>> endobj\n\
             trailer <</Root 1 0 R/Info 4 0 R>>\n%%EOF\n"
        );
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("long.pdf");
        std::fs::write(&path, pdf).unwrap();
        let info = info(&path, "PDF").unwrap();
        assert_eq!(info.title, "é".repeat((METADATA_BYTES - 1) / 2));
        assert_eq!(info.authors, "A. Writer");
    }

    #[test]
    fn crop_boxes_trim_margins_and_keep_odd_and_even_apart() {
        // 108 pt margins on a Letter page, the same on both sides.
        let text = crop("text.pdf");
        assert_eq!(text.pages, 8);
        let b = text.odd.expect("text pages are cropped");
        assert_eq!(text.even, Some(b), "matching odd and even boxes are shared");
        near(b.left, 108.0 / 612.0 - CROP_PADDING, "left");
        near(b.top, 108.0 / 792.0 - CROP_PADDING, "top");
        assert!(b.right < 1.0 - 108.0 / 612.0 + CROP_PADDING + 0.01, "right {}", b.right);
        assert!(b.bottom < 1.0 - 90.0 / 792.0, "bottom {}", b.bottom);

        // Inner margin 126 pt, outer 54 pt: odd pages have the wide one on the left.
        let mirrored = crop("odd-even.pdf");
        let (odd, even) = (mirrored.odd.unwrap(), mirrored.even.unwrap());
        near(odd.left, 126.0 / 612.0 - CROP_PADDING, "odd left");
        near(even.left, 54.0 / 612.0 - CROP_PADDING, "even left");
        assert!(odd.right > even.right + 0.05, "odd {odd:?} even {even:?}");

        assert!(crop("columns.pdf").odd.is_some());
        // One full-bleed picture: nothing to trim.
        assert_eq!(crop("image.pdf"), Crop { pages: 1, odd: None, even: None });
    }

    #[test]
    fn content_boxes_skip_specks_and_whole_pages_stay_uncropped() {
        let (w, h) = (200, 300);
        let mut px = vec![255u8; w * h];
        for y in 60..240 {
            px[y * w + 40..y * w + 160].fill(0);
        }
        // A one-pixel speck in the margin.
        px[10 * w + 5] = 0;
        let b = content_box(&px, w, h).unwrap();
        assert_eq!((b.left, b.top, b.right, b.bottom), (0.2, 0.2, 0.8, 0.8));
        assert_eq!(content_box(&vec![255; w * h], w, h), None);

        let whole = CropBox { left: 0.0, top: 0.0, right: 1.0, bottom: 1.0 };
        let text = CropBox { left: 0.2, top: 0.2, right: 0.8, bottom: 0.8 };
        // A full-bleed page among text pages uncrops its parity; a blank one counts for nothing.
        let crop = book_crop(4, &[(1, Some(text)), (2, Some(whole)), (3, None), (4, Some(text))]);
        assert_eq!((crop.odd, crop.even.is_some()), (None, true));
        // A parity without samples crops like the other.
        assert_eq!(book_crop(3, &[(1, Some(text))]).odd, book_crop(3, &[(1, Some(text))]).even);
        assert_eq!(crop_samples(1, 0), [0]);
        let samples = crop_samples(300, 150);
        assert_eq!(samples.len(), CROP_SAMPLES);
        assert!(!samples.contains(&0) && samples.contains(&150) && samples.contains(&151));
        assert!(samples[0] < 50 && samples[CROP_SAMPLES - 1] > 250, "spread over the book: {samples:?}");
        assert_eq!(crop_samples(5, 0), [1, 2, 3, 4]);
    }

    /// Checks that the parts of one column cover its `height` pixels from
    /// `top`, in viewport-high slices overlapping by at least `OVERLAP`, the
    /// last ending at the bottom.
    fn covers(parts: &[Part], top: i32, height: i32, (vw, vh): (i32, i32)) {
        assert_eq!(parts[0].src.y, top);
        assert_eq!(parts.last().unwrap().src.bottom(), top + height, "the last part ends at the bottom");
        for p in parts {
            assert_eq!((p.src.w, p.src.h, p.at), (vw, vh, Point::default()));
        }
        for pair in parts.windows(2) {
            let overlap = pair[0].src.bottom() - pair[1].src.y;
            assert!(overlap >= (vh as f32 * OVERLAP).round() as i32, "overlap {overlap}");
            assert!(overlap < vh / 2 || pair[1].src.bottom() == top + height, "only the last part overlaps more");
        }
    }

    #[test]
    fn parts_slice_each_view() {
        let b = CropBox { left: 0.1, top: 0.05, right: 0.9, bottom: 0.95 };
        let portrait = (1072, 1300);
        // Page: the cropped page fit inside, centred.
        let [page] = page_parts(LETTER, Some(b), View::Page, portrait)[..] else { panic!("one part") };
        assert_eq!(page.src.h, 1300);
        assert_eq!(page.at, Point::new((1072 - page.src.w) / 2, 0));
        assert_eq!(page.src.y, (0.05 * 792.0 * page.scale).round() as i32);

        // Width: fit to the width, then sliced.
        let width = page_parts(LETTER, Some(b), View::Width, portrait);
        let scale: f32 = 1072.0 / (0.8 * 612.0);
        assert_eq!(width.len(), 2);
        assert!(width.iter().all(|p| p.scale == scale && p.src.x == (61.2 * scale).round() as i32));
        covers(&width, (0.05 * 792.0 * scale).round() as i32, (0.9 * 792.0 * scale).round() as i32, portrait);

        // Columns: the left half top to bottom, then the right half.
        let columns = page_parts(LETTER, Some(b), View::Columns, portrait);
        let (left, right) = columns.split_at(columns.len() / 2);
        let scale: f32 = 1072.0 / (0.4 * 612.0);
        assert_eq!(left.len(), 3);
        assert!(left.iter().all(|p| p.src.x == (61.2 * scale).round() as i32));
        assert!(right.iter().all(|p| p.src.x == (306.0 * scale).round() as i32));
        for half in [left, right] {
            covers(half, (0.05 * 792.0 * scale).round() as i32, (0.9 * 792.0 * scale).round() as i32, portrait);
        }

        // Landscape: the same rules, with wider slices.
        let landscape = (1300, 1072);
        let wide = page_parts(LETTER, Some(b), View::Width, landscape);
        let scale: f32 = 1300.0 / (0.8 * 612.0);
        assert_eq!(wide.len(), 2);
        covers(&wide, (0.05 * 792.0 * scale).round() as i32, (0.9 * 792.0 * scale).round() as i32, landscape);
        let [page] = page_parts(LETTER, Some(b), View::Page, landscape)[..] else { panic!("one part") };
        assert_eq!((page.src.h, page.at.y), (1072, 0));

        // A page shorter than the screen is one part, centred.
        let [short] = page_parts((612.0, 300.0), None, View::Width, portrait)[..] else { panic!("one part") };
        let height = (300.0 * 1072.0 / 612.0f32).round() as i32;
        assert_eq!((short.src, short.at), (Rect::new(0, 0, 1072, height), Point::new(0, (1300 - height) / 2)));

        // A malformed extreme aspect ratio is capped instead of OOMing.
        let extreme = page_parts((0.01, 10_000.0), None, View::Width, portrait);
        assert_eq!(extreme.len(), MAX_SLICES as usize);
    }

    #[test]
    fn positions_round_trip_and_a_missing_part_reads_as_the_first() {
        for (page, part, text) in [(0, 0, "pdf:0"), (3, 0, "pdf:3"), (12, 2, "pdf:12.2")] {
            assert_eq!(position(page, part).0, text);
            assert_eq!(parse_position(&Position(text.into())), Some((page, part)));
        }
        for bad in ["", "pdf:", "pdf:x", "pdf:3.", "pdf:-1", "pdf:1.2.3", "/body/DocFragment[3]"] {
            assert_eq!(parse_position(&Position(bad.into())), None, "{bad}");
        }

        let mut d = open("text.pdf", View::Width, (600, 800));
        d.go_to_position(&Position("pdf:2.1".into())).unwrap();
        assert_eq!(d.here(), (2, 1));
        let info = d.page_info().unwrap();
        assert_eq!(info.position, Position("pdf:2.1".into()));
        assert!(info.progress > 2 * 10000 / 8 && info.progress < 3 * 10000 / 8);
        d.go_to_position(&Position("pdf:4.9".into())).unwrap();
        assert_eq!(d.here(), (4, 0));
        assert!(d.go_to_position(&Position("pdf:8".into())).is_err());
        assert!(d.go_to_position(&Position("/body/p[1]".into())).is_err());
        assert_eq!(d.here(), (4, 0), "a failed jump stays put");
        // A view change keeps the page and the crop; a part the new view
        // lacks reads as the page's first.
        d.go_to_position(&Position("pdf:2.1".into())).unwrap();
        let boxes = d.view().boxes;
        d.set_view(PdfView { view: View::Page, boxes: None, ..d.view().clone() });
        d.go_to_position(&Position("pdf:2.1".into())).unwrap();
        assert_eq!((d.here(), d.view().boxes), ((2, 0), boxes));
    }

    #[test]
    fn draws_parts_in_the_viewport_with_contrast() {
        let (w, h) = (600usize, 800usize);
        let viewport = viewport(w as u32, h as u32, 150, &PageLayout::default());
        let mut d = open("text.pdf", View::Width, (w as u32, h as u32));
        d.go_to(1, 0);
        let mut gray = vec![0u8; w * h];
        d.draw(&mut gray, w, false).unwrap();
        let ink = |px: &[u8]| px.iter().map(|&v| 255 - v as u64).sum::<u64>();
        assert!(ink(&gray) > 0, "the page has text");
        // Around the part, the buffer is white whatever it held, in either
        // format (opaque in RGBA).
        let white_around = |d: &mut PdfDocument, px: &[u8], n: usize| {
            let part = d.parts(d.page).unwrap()[d.part().0];
            let drawn = Rect { x: d.viewport.x + part.at.x, y: d.viewport.y + part.at.y, ..part.src };
            assert!(drawn.y >= viewport.y && drawn.bottom() <= viewport.bottom());
            px.chunks_exact(n)
                .enumerate()
                .all(|(i, p)| drawn.contains(Point::new((i % w) as i32, (i / w) as i32)) || p.iter().all(|&v| v == 255))
        };
        assert!(white_around(&mut d, &gray, 1));
        let mut page = open("text.pdf", View::Page, (w as u32, h as u32));
        let mut sides = vec![0u8; w * h];
        page.draw(&mut sides, w, false).unwrap();
        let part = page.parts(0).unwrap()[0];
        assert!(part.src.w < w as i32, "Page view leaves room at the sides");
        assert!(white_around(&mut page, &sides, 1));
        assert!(!d.page_info().unwrap().has_images);
        assert!(gray.iter().any(|v| v % 17 != 0), "text keeps its smoothing grays");

        let mut rgba = vec![0u8; w * h * 4];
        d.draw_rgba(&mut rgba, w * 4, false).unwrap();
        assert!(white_around(&mut d, &rgba, 4));
        for (g, px) in gray.iter().zip(rgba.as_chunks::<4>().0) {
            assert!(px[3] == 255 && px[0] == px[1] && px[1] == px[2] && px[0].abs_diff(*g) <= 2);
        }

        d.set_contrast(3);
        let mut darker = vec![0u8; w * h];
        d.draw(&mut darker, w, false).unwrap();
        assert!(ink(&darker) > ink(&gray) * 11 / 10, "darker");
        d.set_contrast(99);
        assert_eq!(d.contrast(), PdfView::CONTRAST.max);

        let mut image = open("image.pdf", View::Page, (w as u32, h as u32));
        image.draw(&mut gray, w, false).unwrap();
        assert!(image.page_info().unwrap().has_images);
        assert!(gray.iter().all(|v| v % 17 == 0), "a page with images is dithered to the panel's grays");
    }

    #[test]
    fn dark_mode_leaves_comic_pages_as_they_are_and_flips_pdf_pages() {
        let (w, h) = (600, 800);
        for (name, comic) in [("comic.cbz", true), ("image.pdf", false)] {
            let mut d = open(name, View::Page, (w as u32, h as u32));
            let (mut light, mut dark) = (vec![0u8; w * h * 4], vec![0u8; w * h * 4]);
            d.draw_rgba(&mut light, w * 4, false).unwrap();
            d.draw_rgba(&mut dark, w * 4, true).unwrap();
            let part = d.parts(0).unwrap()[0];
            let page = Rect { x: d.viewport.x + part.at.x, y: d.viewport.y + part.at.y, ..part.src };
            let inside = |i: usize| page.contains(Point::new((i % w) as i32, (i / w) as i32));
            for (i, (l, k)) in light.as_chunks::<4>().0.iter().zip(dark.as_chunks::<4>().0).enumerate() {
                // The writer flips the whole screen in dark mode: a comic
                // page is drawn pre-flipped, its surroundings are not.
                let flipped = [255 - k[0], 255 - k[1], 255 - k[2], k[3]];
                let shown = if comic && inside(i) { flipped } else { *k };
                assert_eq!(*l, shown, "{name}: pixel {i}");
            }
            // Gray parts are dithered in light polarity, then flipped the same way.
            let (mut light, mut dark) = (vec![0u8; w * h], vec![0u8; w * h]);
            d.draw(&mut light, w, false).unwrap();
            d.draw(&mut dark, w, true).unwrap();
            for (i, (&l, &k)) in light.iter().zip(&dark).enumerate() {
                assert_eq!(l, if comic && inside(i) { 255 - k } else { k }, "{name}: gray pixel {i}");
            }
        }
    }

    #[test]
    fn a_comic_page_whose_image_cannot_load_draws_blank() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("broken.cbz");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        let options = zip::write::SimpleFileOptions::default();
        let mut good = Vec::new();
        let mut fixture =
            zip::ZipArchive::new(std::fs::File::open(Path::new(FIXTURES).join("comic.cbz")).unwrap()).unwrap();
        std::io::Read::read_to_end(&mut fixture.by_name("page-1.jpg").unwrap(), &mut good).unwrap();
        zip.start_file("1.jpg", options).unwrap();
        std::io::Write::write_all(&mut zip, &good).unwrap();
        zip.start_file("2.jpg", options).unwrap();
        std::io::Write::write_all(&mut zip, b"\xff\xd8\xff\xe0 not really a JPEG").unwrap();
        zip.finish().unwrap();

        let (w, h) = (600, 800);
        for view in [View::Page, View::Width, View::Columns] {
            let mut d = PdfDocument::open(
                &path,
                (w, h),
                150,
                &PageLayout::default(),
                Some(PdfView { view, ..PdfView::default() }),
                1,
            )
            .unwrap();
            assert_eq!(d.page_count(), 2);
            let (pw, ph) = d.pdf.page_size(1).unwrap();
            assert!(!(pw > 0.0 && ph > 0.0), "MuPDF gives the broken page no size: {pw} x {ph}");
            d.go_to(1, usize::MAX);
            let mut gray = vec![0u8; (w * h) as usize];
            d.draw(&mut gray, w as usize, false).unwrap();
            assert!(gray.iter().all(|&v| v == 255), "{view:?}: blank");
            d.go_to(0, 0);
            d.draw(&mut gray, w as usize, false).unwrap();
            assert!(gray.iter().any(|&v| v < 128), "{view:?}: the good page still draws");
        }
    }

    #[test]
    fn page_openings_and_contents() {
        let mut d = open("text.pdf", View::Page, (600, 800));
        let o = d.page_opening(0, 80).unwrap();
        assert_eq!((o.range.start.0.as_str(), o.text.as_str()), ("pdf:0", "A Quiet Test Book Verso"));
        let o = d.page_opening(3, 40).unwrap();
        assert!(o.text.len() <= 40 && o.text.len() > 20 && !o.text.contains("  "), "{:?}", o.text);
        assert_eq!(o.range.end, o.range.start);
        assert!(d.page_opening(8, 80).is_err());
        let blank = open("image.pdf", View::Page, (600, 800)).page_opening(0, 80).unwrap();
        assert_eq!((blank.text.as_str(), blank.range.end.0.as_str()), ("", ""));

        let toc = d.toc().unwrap();
        let toc: Vec<_> = toc.iter().map(|e| (e.level, e.title.as_str(), e.page, e.position.0.as_str())).collect();
        assert_eq!(toc[..2], [(1, "Chapter One", 1, "pdf:1"), (2, "The River", 2, "pdf:2")]);
        assert_eq!(toc.last(), Some(&(1, "Afterword", 7, "pdf:7")));
        let m = d.metadata();
        assert_eq!((m.title.as_str(), m.authors.as_str()), ("A Quiet Test Book", "Verso Fixtures"));
    }

    #[test]
    fn search_finds_hits_on_their_pages() {
        let mut d = open("text.pdf", View::Page, (600, 800));
        let mut search = |query: &str| {
            d.search_start(query).unwrap();
            let mut hits = Vec::new();
            loop {
                let batch = d.search_step(Duration::from_millis(5)).unwrap();
                hits.extend(batch.hits);
                if batch.status != SearchStatus::Searching {
                    assert_eq!(batch.status, SearchStatus::Finished);
                    assert_eq!((batch.searched_pages, batch.pages), (if query.trim().is_empty() { 0 } else { 8 }, 8));
                    return hits;
                }
            }
        };
        // Only the title page has these; page numbers are at the foot of pages 2-8.
        let verso = search("verso");
        assert_eq!(verso.iter().map(|h| (h.page, h.matched.as_str())).collect::<Vec<_>>(), [(0, "Verso")]);
        let test = search(" test BOOK ");
        assert_eq!((test.len(), test[0].page, test[0].before.as_str()), (1, 0, "A Quiet "));
        assert_eq!(search("7").iter().map(|h| h.page).collect::<Vec<_>>(), [6]);
        // MuPDF numbers each box with its hit, so a hit broken across lines stays one hit.
        let wrapped: Vec<_> = search("r w").into_iter().filter(|h| h.page == 1).collect();
        assert_eq!(wrapped.len(), 6);
        assert!(wrapped.iter().any(|h| h.boxes.len() > 1));
        for [x0, y0, x1, y1] in verso[0].boxes.iter().copied() {
            assert!(0.0 <= x0 && x0 < x1 && x1 <= 612.0 && 0.0 <= y0 && y0 < y1 && y1 <= 792.0);
        }
        assert!(search("").is_empty());
        assert!(search("no such words here").is_empty());
    }

    fn search_all(d: &mut PdfDocument, query: &str) -> Vec<SearchHit> {
        d.search_start(query).unwrap();
        let mut hits = Vec::new();
        loop {
            let batch = d.search_step(Duration::from_millis(5)).unwrap();
            hits.extend(batch.hits);
            if batch.status != SearchStatus::Searching {
                return hits;
            }
        }
    }

    #[test]
    fn a_hit_at_the_foot_of_a_page_opens_its_last_part() {
        // Page 7's number is at its foot.
        let mut d = open("text.pdf", View::Width, (600, 800));
        let parts = d.parts(6).unwrap().len();
        assert!(parts > 1);
        let hits = search_all(&mut d, "7");
        assert_eq!((hits[0].page, &hits[0].range.start), (6, &position(6, parts - 1)));
        // In Page view the page is one part.
        d.set_view(PdfView { view: View::Page, ..d.view().clone() });
        assert_eq!(search_all(&mut d, "7")[0].range.start, position(6, 0));
    }

    #[test]
    fn hit_rects_line_up_with_the_drawn_text_after_cropping() {
        let (w, h) = (600, 800);
        for view in [View::Page, View::Width] {
            let mut d = open("text.pdf", view, (w as u32, h as u32));
            assert!(d.view().crop && d.view().boxes.is_some_and(|c| c.odd.is_some() && c.even.is_some()));
            // A page number alone at the foot of a page.
            let hit = search_all(&mut d, "7").remove(0);
            let rects = d.hit_rects(&hit.range.start, &hit.boxes).unwrap();
            let (page, part) = parse_position(&hit.range.start).unwrap();
            d.go_to(page, part);
            let mut out = vec![0u8; w * h];
            d.draw_part(&mut out, w, 1, false).unwrap();
            let ink = |r: Rect| {
                let r = r.intersect(&Rect::new(0, 0, w as i32, h as i32)).unwrap_or_default();
                (r.y..r.bottom())
                    .flat_map(|y| (r.x..r.right()).map(move |x| (x, y)))
                    .filter(|&(x, y)| out[y as usize * w + x as usize] < 128)
                    .count()
            };
            let [r] = rects[..] else { panic!("{view:?}: {rects:?}") };
            // All the ink around the number is under its rect.
            let around = Rect { x: r.x - 40, y: r.y - 40, w: r.w + 80, h: r.h + 80 };
            assert!(ink(r) > 0 && ink(r) == ink(around), "{view:?}: {r:?} is off the number");
        }
    }

    #[test]
    fn text_helpers() {
        assert_eq!(find_caseless("Straße, STRASSE, strasse", "strasse"), [9..16, 18..25]);
        assert_eq!(find_caseless("cold\nharbour  slow, cold harbour", "cold  harbour"), [0..12, 20..32]);
        assert!(find_caseless("coldharbour", "cold harbour").is_empty());
        let overlapping = find_caseless("aaa", "aa");
        assert_eq!((overlapping.len(), overlapping[0].clone()), (1, 0..2));
        assert_eq!(opening_words("  one\ntwo  three ", 9), "one two");
        assert_eq!(snippet("alpha beta gamma", 10, true), "gamma");
        assert_eq!(snippet("alpha beta gamma", 12, false), "alpha beta");
    }

    #[test]
    fn dark_comic_flip_equals_the_table() {
        let table: [u8; 256] = std::array::from_fn(|v| v as u8 ^ 0xff);
        let line: Vec<u8> = (0..64u32).map(|i| (i * 37 + 11) as u8).collect();
        let (mut fast, mut slow) = (line.clone(), line);
        flip_rgb(&mut fast);
        apply_table(&mut slow, 4, &table);
        assert_eq!(fast, slow);
    }
}
