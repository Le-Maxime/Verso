//! Finding what changed on screen, and how to refresh it.
//!
//! Screens redraw everything into the canvas; this module compares the new
//! frame with the previous one in small tiles, groups the changed tiles into
//! rectangles, and gives each rectangle a refresh mode:
//! - widgets *hint* modes for areas they know about (a pressed button says
//!   "this rect, `Fast`"); a changed tile takes the strongest hint it overlaps,
//!   or the screen's default if nobody hinted it.
//! - screens can also *force* a refresh of an area even if nothing changed
//!   there (a periodic full flash, a redraw after wake).
//! - changed tiles that come out `Fast` (`WFM_DU`) are made black and white
//!   where they changed before they are sent and remembered: on i.MX panels
//!   `DU` leaves a pixel heading for a gray as it was while the controller
//!   still records the gray, so a later grayscale refresh would find nothing
//!   to fix. Binarized, the glass, the controller and the baseline agree, and
//!   the first non-`Fast` frame finds the grays changed and refreshes them.

use crate::geom::Rect;
use crate::gfx::Canvas;
use crate::platform::{RefreshMode, Update};

/// Tile size in pixels. Small enough not to refresh much more than changed,
/// big enough to keep the comparison and the rectangle count cheap.
pub const TILE: i32 = 16;

/// Pixel ranges `(start, end)` of a line.
type Spans = [(usize, usize)];

/// Which tiles changed between two frames.
#[derive(Default)]
pub struct Tiles {
    pub cols: i32,
    pub rows: i32,
    pub dirty: Vec<bool>,
}

impl Tiles {
    /// No tile changed, over `bounds`.
    pub fn clean(bounds: Rect) -> Self {
        let (cols, rows) = ((bounds.w + TILE - 1) / TILE, (bounds.h + TILE - 1) / TILE);
        Self { cols, rows, dirty: vec![false; (cols * rows) as usize] }
    }

    fn tile_rect(&self, col: i32, row: i32) -> Rect {
        Rect::new(col * TILE, row * TILE, TILE, TILE)
    }

    #[cfg(test)]
    pub fn any(&self) -> bool {
        self.dirty.iter().any(|&d| d)
    }
}

/// Keeps a copy of the last frame sent to the screen, stored like the
/// canvas: 1 byte per pixel on a gray canvas, 4 on a color one.
pub struct FrameDiff {
    width: i32,
    height: i32,
    /// Bytes per pixel of `prev` and the canvas.
    bpp: usize,
    /// Empty until the first partial frame: startup and page turns are
    /// full-screen frames that never read it (2 MiB, 8 MiB on color).
    prev: Vec<u8>,
    /// True when the last presented frame bypassed tile diffing and `canvas`
    /// itself still holds that baseline, avoiding a full-buffer copy into
    /// `prev` across back-to-back full-screen frames (e.g. page turns).
    canvas_is_baseline: bool,
    /// Scratch kept between frames by `present`.
    tiles: Tiles,
    planner: Planner,
    #[cfg(test)]
    full_copies: usize,
}

impl FrameDiff {
    /// Takes `canvas` as the baseline, copied into `prev` only when a
    /// partial frame first needs it (`sync_baseline`).
    pub fn new(canvas: &Canvas) -> Self {
        Self {
            width: canvas.width() as i32,
            height: canvas.height() as i32,
            bpp: canvas.bytes_per_pixel(),
            prev: Vec::new(),
            canvas_is_baseline: true,
            tiles: Tiles::default(),
            planner: Planner::default(),
            #[cfg(test)]
            full_copies: 0,
        }
    }

    /// Synchronizes the baseline after a known full-screen update, without
    /// comparing tiles. Store exactly the pixels sent to the panel.
    pub fn commit_full(&mut self, canvas: &Canvas) {
        debug_assert_eq!(canvas.bytes_per_pixel(), self.bpp, "the canvas changed mode");
        if self.prev.is_empty() {
            self.prev = canvas.raw().to_vec();
        } else {
            canvas.copy_raw(canvas.bounds(), &mut self.prev);
        }
        self.canvas_is_baseline = false;
        #[cfg(test)]
        {
            self.full_copies += 1;
        }
    }

    /// Records that `canvas` now holds the last presented full-screen frame,
    /// deferring the copy into `prev` until a partial frame needs to diff
    /// against it.
    pub fn mark_canvas_as_baseline(&mut self) {
        self.canvas_is_baseline = true;
    }

    /// Materializes a deferred baseline into `prev` before a partial frame
    /// mutates `canvas`. No-op when `prev` is already current.
    pub fn sync_baseline(&mut self, canvas: &Canvas) {
        if self.canvas_is_baseline {
            self.commit_full(canvas);
        }
    }

    #[cfg(test)]
    pub fn is_baseline_deferred(&self) -> bool {
        self.canvas_is_baseline
    }

    #[cfg(test)]
    pub fn full_copies(&self) -> usize {
        self.full_copies
    }

    /// Compares `canvas` with the last committed frame.
    #[cfg(test)]
    pub fn changed(&mut self, canvas: &Canvas) -> Tiles {
        self.changed_outside(canvas, &[])
    }

    /// Compares `canvas` with the last committed frame everywhere except
    /// inside `skip`, and commits `skip` unconditionally. For areas that are
    /// sent to the panel anyway (a forced `Full` grid flash), so comparing
    /// them is wasted reading. Tiles straddling a skipped edge are still
    /// marked if their outside part changed.
    #[cfg(test)]
    pub fn changed_outside(&mut self, canvas: &Canvas, skip: &[Rect]) -> Tiles {
        let mut tiles = Tiles::clean(canvas.bounds());
        self.compare(canvas, skip, &mut tiles);
        tiles
    }

    /// Finds what changed in `canvas` since the last frame (outside `skip`,
    /// as in `changed_outside`), makes its `Fast` tiles black and white
    /// (`binarize_fast`), remembers the frame, and returns the screen updates
    /// to send (`plan`). The tile map and the planner's lists are kept for
    /// the next frame.
    pub fn present(
        &mut self,
        canvas: &mut Canvas,
        skip: &[Rect],
        hints: &[Update],
        default: RefreshMode,
        forced: &[Update],
    ) -> Vec<Update> {
        let mut tiles = std::mem::take(&mut self.tiles);
        self.compare(canvas, skip, &mut tiles);
        let mut planner = std::mem::take(&mut self.planner);
        planner.tile_modes(&tiles, hints, default);
        self.binarize_fast(canvas, &mut tiles, &mut planner.modes, hints, default);
        let updates = planner.updates(&tiles, canvas.bounds(), forced);
        self.commit(canvas, &tiles);
        (self.tiles, self.planner) = (tiles, planner);
        updates
    }

    /// Tile comparison outside `skip` into `tiles`, copying the skipped
    /// pixels (clipped to the canvas) into the baseline in the same pass while
    /// their rows are in cache.
    fn compare(&mut self, canvas: &Canvas, skip: &[Rect], tiles: &mut Tiles) {
        debug_assert_eq!(canvas.bytes_per_pixel(), self.bpp, "the canvas changed mode");
        debug_assert!(!self.canvas_is_baseline, "sync_baseline must be called before mutating canvas for a diff");
        let bounds = canvas.bounds();
        let skip: Vec<Rect> = skip.iter().filter_map(|r| r.intersect(&bounds)).collect();
        let cur = canvas.raw();
        // Spans below are in pixels; `bpp` turns them into bytes (1 on a
        // gray canvas, so its loop is the same as ever).
        let bpp = self.bpp;
        let width = self.width as usize;
        let stride = width * bpp;
        let (cols, rows) = ((self.width + TILE - 1) / TILE, (self.height + TILE - 1) / TILE);
        tiles.cols = cols;
        tiles.rows = rows;
        tiles.dirty.clear();
        tiles.dirty.resize((cols * rows) as usize, false);
        // With nothing skipped, a line is one span outside.
        let whole_line = [(0, width)];
        for (row, tiles) in tiles.dirty.chunks_mut(cols as usize).enumerate() {
            let y0 = row * TILE as usize;
            let y1 = (y0 + TILE as usize).min(self.height as usize);
            let band_skipped = skip.iter().any(|r| (r.y as usize) < y1 && r.bottom() as usize > y0);
            if !band_skipped {
                let band = y0 * stride..y1 * stride;
                if same(&cur[band.clone()], &self.prev[band]) {
                    continue;
                }
            }
            // The parts of a line outside every skipped rect, and the skipped
            // ones (merged). Recomputed per line only in bands where a skipped
            // rect starts or ends.
            let spans_at = |y: usize| {
                let mut taken: Vec<(usize, usize)> = skip
                    .iter()
                    .filter(|r| (r.y as usize) <= y && y < r.bottom() as usize)
                    .map(|r| (r.x as usize, r.right() as usize))
                    .collect();
                taken.sort_unstable();
                let (mut outside, mut merged, mut x) = (Vec::new(), Vec::<(usize, usize)>::new(), 0);
                for (s, e) in taken {
                    if s > x {
                        outside.push((x, s));
                    }
                    match merged.last_mut() {
                        Some(last) if s <= last.1 => last.1 = last.1.max(e),
                        _ => merged.push((s, e)),
                    }
                    x = x.max(e);
                }
                if x < width {
                    outside.push((x, width));
                }
                (outside, merged)
            };
            let uniform = skip.iter().all(|r| {
                let (top, bottom) = (r.y as usize, r.bottom() as usize);
                bottom <= y0 || top >= y1 || (top <= y0 && bottom >= y1)
            });
            let band_spans = if uniform && !skip.is_empty() { spans_at(y0) } else { Default::default() };
            for y in y0..y1 {
                let line = y * stride..(y + 1) * stride;
                let a = &cur[line.clone()];
                let b = &mut self.prev[line];
                let line_spans;
                let (outside, taken): (&Spans, &Spans) = if skip.is_empty() {
                    (&whole_line, &[])
                } else if uniform {
                    (&band_spans.0, &band_spans.1)
                } else {
                    line_spans = spans_at(y);
                    (&line_spans.0, &line_spans.1)
                };
                for &(s, e) in taken {
                    b[s * bpp..e * bpp].copy_from_slice(&a[s * bpp..e * bpp]);
                }
                for &(s, e) in outside {
                    if same(&a[s * bpp..e * bpp], &b[s * bpp..e * bpp]) {
                        continue;
                    }
                    let first = s / TILE as usize;
                    for (col, d) in tiles[first..=(e - 1) / TILE as usize].iter_mut().enumerate() {
                        if !*d {
                            let x0 = ((first + col) * TILE as usize).max(s);
                            let x1 = ((first + col + 1) * TILE as usize).min(e);
                            *d = a[x0 * bpp..x1 * bpp] != b[x0 * bpp..x1 * bpp];
                        }
                    }
                }
            }
        }
    }

    /// Binarizes the changed tiles of `canvas` that resolve to `Fast` (their
    /// `modes` from `Planner::tile_modes`): only their pixels that differ
    /// from the baseline (the others are on the glass already), so a widget
    /// hinting the whole screen `Fast` touches no more than what changed. A
    /// tile that then matches the baseline is no longer changed, so redrawing
    /// a `Fast` scene that already went out black and white sends nothing.
    fn binarize_fast(
        &self,
        canvas: &mut Canvas,
        tiles: &mut Tiles,
        modes: &mut [Option<RefreshMode>],
        hints: &[Update],
        default: RefreshMode,
    ) {
        if default != RefreshMode::Fast && !hints.iter().any(|h| h.mode == RefreshMode::Fast) {
            return;
        }
        for (i, mode) in modes.iter_mut().enumerate() {
            if *mode == Some(RefreshMode::Fast) {
                let (col, row) = (i as i32 % tiles.cols, i as i32 / tiles.cols);
                if !canvas.binarize_changed(tiles.tile_rect(col, row), &self.prev) {
                    tiles.dirty[i] = false;
                    *mode = None;
                }
            }
        }
    }

    /// Remembers the changed tiles of `canvas` as what's now on screen,
    /// one copy per run of changed tiles in a row.
    pub fn commit(&mut self, canvas: &Canvas, tiles: &Tiles) {
        for (row, dirty) in tiles.dirty.chunks(tiles.cols as usize).enumerate() {
            let mut col = 0;
            while col < dirty.len() {
                if !dirty[col] {
                    col += 1;
                    continue;
                }
                let start = col;
                while col < dirty.len() && dirty[col] {
                    col += 1;
                }
                let run = Rect::new(start as i32 * TILE, row as i32 * TILE, (col - start) as i32 * TILE, TILE);
                canvas.copy_raw(run, &mut self.prev);
            }
        }
    }
}

/// Turns changed tiles plus hints and forced refreshes into the list of
/// screen updates to send, for a frame without a `FrameDiff` (a kept canvas)
/// or a test.
pub fn plan(tiles: &Tiles, bounds: Rect, hints: &[Update], default: RefreshMode, forced: &[Update]) -> Vec<Update> {
    let mut planner = Planner::default();
    planner.tile_modes(tiles, hints, default);
    planner.updates(tiles, bounds, forced)
}

/// `plan`'s lists, kept by `FrameDiff` from frame to frame.
#[derive(Default)]
struct Planner {
    /// Each tile's mode, `None` when it didn't change.
    modes: Vec<Option<RefreshMode>>,
    /// Indexes into the updates being built that ended on the previous row,
    /// and on this one.
    open: Vec<usize>,
    next_open: Vec<usize>,
}

impl Planner {
    fn tile_modes(&mut self, tiles: &Tiles, hints: &[Update], default: RefreshMode) {
        self.modes.clear();
        self.modes.extend(tiles.dirty.iter().enumerate().map(|(i, &dirty)| {
            let (col, row) = (i as i32 % tiles.cols, i as i32 / tiles.cols);
            dirty.then(|| tile_mode(tiles.tile_rect(col, row), hints, default))
        }));
    }

    /// The updates for the changed tiles' `modes`, plus `forced`.
    fn updates(&mut self, tiles: &Tiles, bounds: Rect, forced: &[Update]) -> Vec<Update> {
        let modes = &self.modes;
        // Runs of same-mode tiles in each row, grown downwards while the next
        // row has a run with the same columns and mode.
        let mut updates: Vec<Update> = Vec::new();
        self.open.clear();
        for row in 0..tiles.rows {
            self.next_open.clear();
            let mut col = 0;
            while col < tiles.cols {
                let Some(mode) = modes[(row * tiles.cols + col) as usize] else {
                    col += 1;
                    continue;
                };
                let start = col;
                while col < tiles.cols && modes[(row * tiles.cols + col) as usize] == Some(mode) {
                    col += 1;
                }
                let run = Rect::new(start * TILE, row * TILE, (col - start) * TILE, TILE);
                let grown = self.open.iter().copied().find(|&i| {
                    let Update { rect: r, mode: m } = updates[i];
                    m == mode && r.x == run.x && r.w == run.w && r.bottom() == run.y
                });
                match grown {
                    Some(i) => {
                        updates[i].rect.h += TILE;
                        self.next_open.push(i);
                    }
                    None => {
                        updates.push(Update { rect: run, mode });
                        self.next_open.push(updates.len() - 1);
                    }
                }
            }
            std::mem::swap(&mut self.open, &mut self.next_open);
        }

        merge_touching(&mut updates);

        updates.retain_mut(|u| {
            let Some(rect) = u.rect.intersect(&bounds) else { return false };
            u.rect = rect;
            // Skip what a forced refresh of at least the same strength covers anyway.
            !forced.iter().any(|f| f.mode >= u.mode && f.rect.contains_rect(&u.rect))
        });
        // Clip forced refreshes and drop any covered by a changed update or another
        // forced refresh of at least the same strength (e.g. a Fast→Ui cleanup
        // inside a changed area or inside a forced Full rect).
        let clipped_forced: Vec<Update> =
            forced.iter().filter_map(|f| f.rect.intersect(&bounds).map(|rect| Update { rect, mode: f.mode })).collect();
        for (i, &u) in clipped_forced.iter().enumerate() {
            let covered_by_changed =
                updates.iter().any(|other| other.mode >= u.mode && other.rect.contains_rect(&u.rect));
            let covered_by_forced = clipped_forced.iter().enumerate().any(|(j, other)| {
                j != i
                    && other.mode >= u.mode
                    && other.rect.contains_rect(&u.rect)
                    && (other.mode > u.mode || other.rect != u.rect || j < i)
            });
            if !covered_by_changed && !covered_by_forced {
                updates.push(u);
            }
        }
        // Forced refreshes that overlap or touch (a drag's `Fast` debt cleaned up
        // on lift) or a changed area of their mode go out as one refresh.
        merge_touching(&mut updates);
        // Send non-flashing updates before flashing ones so Display::present never
        // blocks on a flash it just started in the same frame.
        updates.sort_by_key(|u| u.mode >= RefreshMode::Clean);
        updates
    }
}

/// A changed tile's mode: the strongest hint overlapping it, or `default`.
fn tile_mode(tile: Rect, hints: &[Update], default: RefreshMode) -> RefreshMode {
    hints.iter().filter(|h| h.rect.intersect(&tile).is_some()).map(|h| h.mode).max().unwrap_or(default)
}

/// Merges same-mode rectangles that overlap or share an edge into their
/// bounding box. Fewer, larger refreshes are cheaper on e-ink than many
/// small ones, but rectangles meeting only at a corner stay apart: their box
/// would be mostly unchanged pixels.
fn merge_touching(rects: &mut Vec<Update>) {
    let touch = |a: &Rect, b: &Rect| {
        let (x, y) = (a.x <= b.right() && b.x <= a.right(), a.y <= b.bottom() && b.y <= a.bottom());
        x && y && (a.x < b.right() && b.x < a.right() || a.y < b.bottom() && b.y < a.bottom())
    };
    let mut merged = true;
    while merged {
        merged = false;
        let mut i = 0;
        while i < rects.len() {
            // A grown rectangle may now touch ones already passed: look again.
            let mut j = i + 1;
            while j < rects.len() {
                let (Update { rect: a, mode: ma }, Update { rect: b, mode: mb }) = (rects[i], rects[j]);
                if ma == mb && touch(&a, &b) {
                    rects[i].rect = a.union(&b);
                    rects.swap_remove(j);
                    merged = true;
                    j = i + 1;
                } else {
                    j += 1;
                }
            }
            i += 1;
        }
    }
}

/// `a == b` for equal-length rows of pixels, in 64-byte blocks the
/// compiler turns into NEON on the Kindle. glibc's ARM `memcmp` is
/// several times slower on the long, mostly equal rows tile diffing reads.
fn same(a: &[u8], b: &[u8]) -> bool {
    debug_assert_eq!(a.len(), b.len());
    let ((ca, ra), (cb, rb)) = (a.as_chunks::<64>(), b.as_chunks::<64>());
    for (x, y) in ca.iter().zip(cb) {
        let mut diff = 0u8;
        for i in 0..64 {
            diff |= x[i] ^ y[i];
        }
        if diff != 0 {
            return false;
        }
    }
    ra == rb
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gfx::{Color, ColorMode};
    use RefreshMode::*;

    const W: u32 = 160;
    const H: u32 = 96;

    #[test]
    fn bypassed_pages_synchronize_the_baseline_before_overlay_comparison() {
        let (mut canvas, mut diff) = setup();
        for value in [17, 42] {
            canvas.set_gray(&vec![value; (W * H) as usize]);
            canvas.fill_rect(Rect::new(0, 80, W as i32, 16), 255);
            diff.commit_full(&canvas);
        }
        assert!(!diff.changed(&canvas).any());
        canvas.fill_rect(Rect::new(20, 20, 3, 3), 0);
        let tiles = diff.changed(&canvas);
        assert_eq!(plan(&tiles, bounds(), &[], Ui, &[]), vec![Update { rect: Rect::new(16, 16, 16, 16), mode: Ui }]);
        diff.commit(&canvas, &tiles);
        canvas.set_gray(&vec![42; (W * H) as usize]);
        canvas.fill_rect(Rect::new(0, 80, W as i32, 16), 255);
        assert_eq!(
            plan(&diff.changed(&canvas), bounds(), &[], Ui, &[]),
            vec![Update { rect: Rect::new(16, 16, 16, 16), mode: Ui }]
        );
        diff.commit_full(&canvas);
        assert!(!diff.changed(&canvas).any());
    }

    #[test]
    fn deferred_baseline_skips_copies_across_full_frames_and_diffs_accurately_after() {
        for mode in [ColorMode::Gray8, ColorMode::Color32] {
            let mut canvas = Canvas::with_mode(W, H, mode);
            let mut diff = FrameDiff::new(&canvas);
            assert!(diff.is_baseline_deferred());
            // Back-to-back full-screen frames (startup, page turns) neither
            // copy nor allocate `prev`.
            for value in [17u8, 42, 88] {
                canvas.set_gray(&vec![value; (W * H) as usize]);
                diff.mark_canvas_as_baseline();
            }
            assert!(diff.is_baseline_deferred());
            assert_eq!(diff.full_copies(), 0, "no copies during full-screen bypasses");
            assert_eq!(diff.prev.capacity(), 0, "no baseline allocated before a partial frame");
            // Before a partial frame mutates `canvas`, sync copies once.
            diff.sync_baseline(&canvas);
            assert!(!diff.is_baseline_deferred());
            assert_eq!(diff.full_copies(), 1);
            assert_eq!(diff.prev.len(), (W * H) as usize * canvas.bytes_per_pixel());
            // A second sync is a no-op.
            diff.sync_baseline(&canvas);
            assert_eq!(diff.full_copies(), 1);
            // Mutate one small area and verify the diff finds only that tile against value 88.
            canvas.fill_rect(Rect::new(20, 20, 3, 3), 0);
            let tiles = diff.changed(&canvas);
            assert_eq!(
                plan(&tiles, bounds(), &[], Ui, &[]),
                vec![Update { rect: Rect::new(16, 16, 16, 16), mode: Ui }]
            );
            diff.commit(&canvas, &tiles);
            assert!(!diff.changed(&canvas).any());
        }
    }

    fn setup() -> (Canvas, FrameDiff) {
        let canvas = Canvas::new(W, H);
        let diff = synced(&canvas);
        (canvas, diff)
    }

    /// A diff whose baseline is `canvas` as it is now, before a test draws.
    fn synced(canvas: &Canvas) -> FrameDiff {
        let mut diff = FrameDiff::new(canvas);
        diff.sync_baseline(canvas);
        diff
    }

    fn bounds() -> Rect {
        Rect::new(0, 0, W as i32, H as i32)
    }

    #[test]
    fn a_color_canvas_marks_the_same_tiles_and_sees_single_channels() {
        let mut gray = Canvas::new(W, H);
        let mut color = Canvas::with_mode(W, H, ColorMode::Color32);
        let (mut gray_diff, mut color_diff) = (synced(&gray), synced(&color));
        assert_eq!(color_diff.prev.len(), (W * H * 4) as usize);
        for canvas in [&mut gray, &mut color] {
            canvas.fill_rect(Rect::new(20, 20, 30, 5), 0);
            canvas.fill_rect(Rect::new(100, 60, 4, 4), 90);
        }
        let (g, c) = (gray_diff.changed(&gray), color_diff.changed(&color));
        assert_eq!(g.dirty, c.dirty);
        assert_eq!(plan(&c, bounds(), &[], Ui, &[]).len(), 2);
        color_diff.commit(&color, &c);
        gray_diff.commit(&gray, &g);
        assert!(!color_diff.changed(&color).any());
        // Blue only: the same brightness on a gray screen would be nearly
        // the same, but the color screen shows it.
        color.fill_rect_color(Rect::new(70, 40, 1, 1), Color::rgb(255, 255, 0));
        let tiles = color_diff.changed(&color);
        assert_eq!(plan(&tiles, bounds(), &[], Ui, &[]), vec![Update { rect: Rect::new(64, 32, 16, 16), mode: Ui }]);
    }

    #[test]
    fn fast_tiles_go_out_black_and_white_and_the_next_frame_restores_their_grays() {
        for mode in [ColorMode::Gray8, ColorMode::Color32] {
            let at = |c: &Canvas, x: usize, y: usize| c.raw()[(y * W as usize + x) * c.bytes_per_pixel()];
            let scene = |c: &mut Canvas, pressed: bool| {
                c.fill(255);
                c.fill_rect(Rect::new(2, 2, 2, 2), 0x99); // unchanged, in the pressed tile
                c.fill_rect(Rect::new(20, 2, 2, 2), 0x99); // unchanged, in a Fast-hinted tile
                if pressed {
                    c.fill_rect(Rect::new(8, 8, 2, 2), 0x22); // a dark fill
                    c.fill_rect(Rect::new(8, 0, 2, 2), 0xbb); // a light line
                }
            };
            let fast = [Update { rect: Rect::new(0, 0, 32, 16), mode: Fast }];
            let mut canvas = Canvas::with_mode(W, H, mode);
            scene(&mut canvas, false);
            let mut diff = synced(&canvas);

            scene(&mut canvas, true);
            assert_eq!(
                diff.present(&mut canvas, &[], &fast, Ui, &[]),
                vec![Update { rect: Rect::new(0, 0, 16, 16), mode: Fast }]
            );
            assert_eq!([at(&canvas, 8, 8), at(&canvas, 8, 0)], [0, 255], "{mode:?}: changed pixels are 0 or 255");
            assert_eq!([at(&canvas, 2, 2), at(&canvas, 20, 2)], [0x99; 2], "{mode:?}: unchanged pixels stay");

            // Redrawn under the same hint, the binarized scene is no change.
            scene(&mut canvas, true);
            assert_eq!(diff.present(&mut canvas, &[], &fast, Ui, &[]), vec![], "{mode:?}");

            // Without the hint (the finger lifted), the grays come back as a change.
            scene(&mut canvas, true);
            assert_eq!(
                diff.present(&mut canvas, &[], &[], Ui, &[]),
                vec![Update { rect: Rect::new(0, 0, 16, 16), mode: Ui }]
            );
            assert_eq!([at(&canvas, 8, 8), at(&canvas, 8, 0)], [0x22, 0xbb], "{mode:?}");
            assert!(!diff.changed(&canvas).any(), "{mode:?}: committed");
        }
    }

    #[test]
    fn nothing_changed_means_no_updates() {
        let (canvas, mut diff) = setup();
        let tiles = diff.changed(&canvas);
        assert!(!tiles.any());
        assert!(plan(&tiles, bounds(), &[], Ui, &[]).is_empty());
    }

    #[test]
    fn a_change_becomes_one_tile_aligned_rect() {
        let (mut canvas, mut diff) = setup();
        canvas.fill_rect(Rect::new(20, 20, 30, 5), 0);
        let tiles = diff.changed(&canvas);
        let updates = plan(&tiles, bounds(), &[], Ui, &[]);
        assert_eq!(updates, vec![Update { rect: Rect::new(16, 16, 48, 16), mode: Ui }]);
    }

    #[test]
    fn commit_makes_the_next_frame_clean() {
        let (mut canvas, mut diff) = setup();
        canvas.fill_rect(Rect::new(0, 0, 10, 10), 0);
        let tiles = diff.changed(&canvas);
        diff.commit(&canvas, &tiles);
        assert!(!diff.changed(&canvas).any());
        canvas.fill_rect(Rect::new(0, 0, 10, 10), 255);
        assert!(diff.changed(&canvas).any(), "changing it back is a change too");
    }

    #[test]
    fn single_pixels_mark_their_tile_even_at_ragged_edges() {
        // 70 × 37 doesn't divide into 16 px tiles: the last column and row are partial.
        let mut canvas = Canvas::new(70, 37);
        let mut diff = synced(&canvas);
        let dots = [(0, 0), (15, 15), (16, 0), (69, 36), (33, 20), (64, 33)];
        for &(x, y) in &dots {
            canvas.fill_rect(Rect::new(x, y, 1, 1), 0);
        }
        let tiles = diff.changed(&canvas);
        assert_eq!((tiles.cols, tiles.rows), (5, 3));
        for row in 0..tiles.rows {
            for col in 0..tiles.cols {
                let expected = dots.iter().any(|&(x, y)| x / TILE == col && y / TILE == row);
                assert_eq!(tiles.dirty[(row * tiles.cols + col) as usize], expected, "tile {col},{row}");
            }
        }
    }

    #[test]
    fn separate_changes_stay_separate() {
        let (mut canvas, mut diff) = setup();
        canvas.fill_rect(Rect::new(0, 0, 4, 4), 0);
        canvas.fill_rect(Rect::new(100, 60, 4, 4), 0);
        let updates = plan(&diff.changed(&canvas), bounds(), &[], Ui, &[]);
        assert_eq!(updates.len(), 2);
        // Tiles meeting only at a corner aren't merged into their box.
        let (mut canvas, mut diff) = setup();
        canvas.fill_rect(Rect::new(0, 0, 4, 4), 0);
        canvas.fill_rect(Rect::new(16, 16, 4, 4), 0);
        let updates = plan(&diff.changed(&canvas), bounds(), &[], Ui, &[]);
        assert_eq!(updates.len(), 2);
    }

    #[test]
    fn hints_set_the_mode_and_split_the_area() {
        let (mut canvas, mut diff) = setup();
        // One changed band across the screen; a button on its left half hints Fast.
        canvas.fill_rect(Rect::new(0, 0, W as i32, 10), 0);
        let hints = [Update { rect: Rect::new(0, 0, 64, 16), mode: Fast }];
        let mut updates = plan(&diff.changed(&canvas), bounds(), &hints, Ui, &[]);
        updates.sort_by_key(|u| u.rect.x);
        assert_eq!(
            updates,
            vec![
                Update { rect: Rect::new(0, 0, 64, 16), mode: Fast },
                Update { rect: Rect::new(64, 0, 96, 16), mode: Ui },
            ]
        );
    }

    #[test]
    fn the_strongest_hint_wins() {
        let (mut canvas, mut diff) = setup();
        canvas.fill_rect(Rect::new(0, 0, 8, 8), 0);
        let hints = [Update { rect: Rect::new(0, 0, 8, 8), mode: Fast }, Update { rect: bounds(), mode: Page }];
        assert_eq!(plan(&diff.changed(&canvas), bounds(), &hints, Ui, &[])[0].mode, Page);
    }

    #[test]
    fn forced_refreshes_are_sent_and_cover_weaker_changes() {
        let (mut canvas, mut diff) = setup();
        canvas.fill_rect(Rect::new(0, 0, 8, 8), 0);
        let forced = [Update { rect: bounds(), mode: Full }];
        assert_eq!(plan(&diff.changed(&canvas), bounds(), &[], Ui, &forced), forced.to_vec());
        // A forced refresh with nothing changed still goes out.
        let clean = Canvas::new(W, H);
        let forced = [Update { rect: Rect::new(0, 0, 10, 10), mode: Ui }];
        assert_eq!(plan(&diff.changed(&clean), bounds(), &[], Ui, &forced), forced.to_vec());
        // Overlapping ones (a slider thumb's debt along a drag) go out as one.
        let forced = [Rect::new(0, 0, 20, 10), Rect::new(12, 0, 20, 10), Rect::new(24, 0, 20, 10)]
            .map(|rect| Update { rect, mode: Ui });
        let one = vec![Update { rect: Rect::new(0, 0, 44, 10), mode: Ui }];
        assert_eq!(plan(&diff.changed(&clean), bounds(), &[], Ui, &forced), one);
    }

    #[test]
    fn rects_are_clipped_to_the_screen() {
        // 100 px tall: the last tile row is only partly on screen.
        let mut canvas = Canvas::new(40, 100);
        let mut diff = synced(&canvas);
        canvas.fill_rect(Rect::new(0, 98, 2, 2), 0);
        let updates = plan(&diff.changed(&canvas), Rect::new(0, 0, 40, 100), &[], Ui, &[]);
        assert_eq!(updates, vec![Update { rect: Rect::new(0, 96, 16, 4), mode: Ui }]);
    }

    #[test]
    fn an_l_shape_merges_into_its_bounding_box() {
        let (mut canvas, mut diff) = setup();
        canvas.fill_rect(Rect::new(0, 0, 64, 16), 0);
        canvas.fill_rect(Rect::new(0, 16, 16, 32), 0);
        let updates = plan(&diff.changed(&canvas), bounds(), &[], Ui, &[]);
        assert_eq!(updates, vec![Update { rect: Rect::new(0, 0, 64, 48), mode: Ui }]);
    }

    #[test]
    fn forced_refreshes_drop_covered_weaker_forced_and_order_flashes_last() {
        let (canvas, mut diff) = setup();
        let grid = Rect::new(10, 20, 120, 60);
        let inside_debt = Update { rect: Rect::new(20, 30, 20, 20), mode: Ui };
        let outside_debt = Update { rect: Rect::new(10, 82, 30, 10), mode: Ui };
        // Full beats a Clean it covers; a Clean of its own still flashes last.
        let inside_clean = Update { rect: Rect::new(40, 30, 20, 20), mode: Clean };
        let outside_clean = Update { rect: Rect::new(132, 20, 20, 20), mode: Clean };
        let forced = [outside_clean, Update { rect: grid, mode: Full }, inside_debt, inside_clean, outside_debt];
        let updates = plan(&diff.changed(&canvas), bounds(), &[], Ui, &forced);
        assert_eq!(updates, vec![outside_debt, outside_clean, Update { rect: grid, mode: Full }]);
    }

    #[test]
    fn forced_ui_covered_by_changed_ui_is_not_duplicated() {
        let (mut canvas, mut diff) = setup();
        canvas.fill_rect(Rect::new(0, 0, 64, 32), 0);
        let forced = [Update { rect: Rect::new(0, 0, 32, 32), mode: Ui }];
        let updates = plan(&diff.changed(&canvas), bounds(), &[], Ui, &forced);
        assert_eq!(updates, vec![Update { rect: Rect::new(0, 0, 64, 32), mode: Ui }]);
    }

    #[test]
    fn skipped_rects_compare_as_if_committed_first() {
        // Random frames and skip rects (overlapping, unaligned, off-screen):
        // skipping must mark exactly what committing the rects first and
        // comparing everything marked, and leave the same baseline.
        let mut seed = 0x2545_f491_u32;
        let mut next = |n: u32| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed % n
        };
        for i in 0..400 {
            // Every other frame on a color canvas, where a change can be in one channel.
            let mode = if i % 2 == 0 { ColorMode::Gray8 } else { ColorMode::Color32 };
            let mut canvas = Canvas::with_mode(70, 53, mode);
            let mut skipping = synced(&canvas);
            let mut committing = synced(&canvas);
            for _ in 0..next(6) {
                let r = Rect::new(next(80) as i32 - 5, next(60) as i32 - 5, next(20) as i32 + 1, next(20) as i32 + 1);
                let mut channel = || next(2) as u8 * 255;
                let color = Color::rgb(channel(), 255, channel());
                canvas.fill_rect_color(r, color);
            }
            let skip: Vec<Rect> = (0..next(4))
                .map(|_| Rect::new(next(80) as i32 - 5, next(60) as i32 - 5, next(50) as i32 + 1, next(40) as i32 + 1))
                .collect();
            for &r in &skip {
                if let Some(r) = r.intersect(&canvas.bounds()) {
                    canvas.copy_raw(r, &mut committing.prev);
                }
            }
            let expected = committing.changed(&canvas);
            let tiles = skipping.changed_outside(&canvas, &skip);
            assert_eq!(tiles.dirty, expected.dirty, "skip {skip:?}");
            skipping.commit(&canvas, &tiles);
            committing.commit(&canvas, &expected);
            assert!(skipping.prev == committing.prev);
            assert!(!skipping.changed(&canvas).any());
        }
    }

    /// `cargo test --release -- --ignored --nocapture diff_timing`: a
    /// grid-only library frame on the PW6 canvas.
    #[test]
    #[ignore]
    fn diff_timing() {
        let (w, h) = (1272, 1696);
        let mut canvas = Canvas::new(w, h);
        let grid = Rect::new(59, 609, 1154, 886);
        let mut diff = synced(&canvas);
        let runs = 50;
        let mut time = |skip: bool| {
            let mut spent = std::time::Duration::ZERO;
            for i in 0..runs {
                canvas.fill_rect(grid, (i * 7) as u8);
                canvas.fill_rect(Rect::new(500, 1560, 200, 30), (i * 11) as u8);
                let started = std::time::Instant::now();
                if skip {
                    let tiles = diff.changed_outside(&canvas, &[grid]);
                    diff.commit(&canvas, &tiles);
                } else {
                    canvas.copy_raw(grid, &mut diff.prev);
                    let tiles = diff.changed(&canvas);
                    diff.commit(&canvas, &tiles);
                }
                spent += started.elapsed();
            }
            spent / runs
        };
        let before = time(false);
        let after = time(true);
        let skip = [grid];
        let started = std::time::Instant::now();
        let mut tiles = Tiles::default();
        for _ in 0..runs {
            diff.compare(&canvas, &skip, &mut tiles);
            std::hint::black_box(&tiles);
        }
        let compare = started.elapsed() / runs;
        let started = std::time::Instant::now();
        for _ in 0..runs {
            diff.compare(&canvas, &[], &mut tiles);
            std::hint::black_box(&tiles);
        }
        let compare_all = started.elapsed() / runs;
        diff.compare(&canvas, &[], &mut tiles);
        let started = std::time::Instant::now();
        for _ in 0..runs {
            diff.commit(&canvas, &tiles);
        }
        let commit = started.elapsed() / runs;
        let started = std::time::Instant::now();
        for _ in 0..runs {
            canvas.copy_raw(grid, &mut diff.prev);
        }
        let copy_grid = started.elapsed() / runs;
        println!(
            "MiB parts: compare outside {compare:?}, compare all {compare_all:?}, clean commit {commit:?}, grid copy {copy_grid:?}"
        );
        println!("commit + compare all: {before:?}, compare outside: {after:?}");
        let n = 1 << 20;
        let (a, mut b) = (vec![1u8; n], vec![1u8; n]);
        let started = std::time::Instant::now();
        for _ in 0..runs {
            b.copy_from_slice(std::hint::black_box(&a));
        }
        let copy = started.elapsed() / runs;
        let started = std::time::Instant::now();
        for _ in 0..runs {
            assert!(std::hint::black_box(&a[..]) == std::hint::black_box(&b[..]));
        }
        let eq = started.elapsed() / runs;
        let started = std::time::Instant::now();
        for _ in 0..runs {
            assert!(super::same(std::hint::black_box(&a[..]), std::hint::black_box(&b[..])));
        }
        let fast = started.elapsed() / runs;
        println!("1 MiB: copy {copy:?}, slice == {eq:?}, same() {fast:?}");
    }

    #[test]
    fn skipped_rects_drop_unaligned_forced_full_edges() {
        let (mut canvas, mut diff) = setup();
        let grid = Rect::new(10, 20, 120, 50);
        canvas.fill_rect(grid, 0);
        // A separate change outside the forced rect (e.g. pager).
        canvas.fill_rect(Rect::new(10, 84, 20, 6), 0);
        let tiles = diff.changed_outside(&canvas, &[grid]);
        let forced = [Update { rect: grid, mode: Full }];
        let updates = plan(&tiles, bounds(), &[], Ui, &forced);
        diff.commit(&canvas, &tiles);
        assert_eq!(
            updates,
            vec![Update { rect: Rect::new(0, 80, 32, 16), mode: Ui }, Update { rect: grid, mode: Full }]
        );
        assert!(!diff.changed(&canvas).any());
    }
}
