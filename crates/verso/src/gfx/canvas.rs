//! An opaque drawing surface, shared by every backend.
//!
//! A canvas is either 8-bit gray (`ColorMode::Gray8`, every monochrome
//! Kindle) or 32-bit RGBA (`ColorMode::Color32`, color panels), chosen once
//! when it is made. Each call branches on the mode once, never per pixel, so
//! the gray canvas keeps its 1 byte per pixel and its loops.
//!
//! Saved highlights are drawn here when the book thread hasn't prepared a
//! gray patch for them: `highlight_rect` darkens a fill with the mark's
//! `Tint` (the one highlight gray on a gray canvas), and `mark_line` draws an
//! underline or strikethrough in ink, or in the tint's line shade in colour.
//! Both take the smaller of each channel, so overlaps don't depend on order
//! and drawing twice changes nothing.

use tiny_skia::{FillRule, Paint, Path, PathBuilder, PixmapMut, Stroke, Transform};

use crate::geom::Rect;
use crate::platform::Orientation;

// Straight parts of rounded rectangles use short reusable RGBA bands.
// Curved caps stay intact to preserve the rasterizer's edge coverage.
const SHAPE_ROWS: usize = 64;

/// How a canvas stores its pixels, chosen once at startup from the device.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ColorMode {
    /// One gray byte per pixel.
    #[default]
    Gray8,
    /// Four bytes per pixel, R, G, B and an alpha that is always 255.
    Color32,
}

/// A color to draw with. UI chrome stays gray; color is for book content,
/// covers and highlights.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Color {
    pub const fn gray(v: u8) -> Self {
        Self { r: v, g: v, b: v }
    }
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }
    /// What a gray screen shows for this color.
    pub fn to_luma(self) -> u8 {
        luma(self.r, self.g, self.b)
    }
    fn rgba(self) -> [u8; 4] {
        [self.r, self.g, self.b, 255]
    }
}

/// The gray screen's highlight.
const HIGHLIGHT_GRAY: u8 = 210;
/// Dark-mode highlight gray on the panel (`0x55`); stored pre-flipped on the
/// light canvas so the panel flip restores `0x55` under white ink.
const HIGHLIGHT_GRAY_DARK: u8 = 0x55 ^ 0xff;

/// Highlight gray stored on the light canvas for `dark` polarity.
pub const fn highlight_gray(dark: bool) -> u8 {
    if dark { HIGHLIGHT_GRAY_DARK } else { HIGHLIGHT_GRAY }
}

/// A saved mark's colour on a colour screen. Fills are about as light as the
/// gray screen's 210 (dark ones about as dark as its `0x55`), so text under
/// them stays as legible; lines use a deeper shade of the same hue that reads
/// at Kaleido's half-resolution colour. Everything is applied as "darken"
/// (the smaller of each channel), like the gray screen's `min`: dark ink stays
/// dark, overlapping colours don't depend on drawing order, and drawing a
/// mark twice changes nothing. Gray screens ignore the tint: fills are the
/// highlight gray and lines are ink.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tint {
    fill: Color,
    line: Color,
    /// Panel colours in dark mode; `tint` stores them pre-flipped.
    fill_dark: Color,
    line_dark: Color,
}
impl Tint {
    /// The fill and line stored on the light canvas for `dark` polarity.
    pub const fn shades(self, dark: bool) -> (Color, Color) {
        if dark { (flipped(self.fill_dark), flipped(self.line_dark)) } else { (self.fill, self.line) }
    }
}
const fn flipped(c: Color) -> Color {
    Color::rgb(c.r ^ 0xff, c.g ^ 0xff, c.b ^ 0xff)
}
pub const YELLOW: Tint = Tint {
    fill: Color::rgb(255, 222, 110),
    line: Color::rgb(200, 150, 0),
    fill_dark: Color::rgb(145, 112, 0),
    line_dark: Color::rgb(240, 200, 40),
};
pub const ORANGE: Tint = Tint {
    fill: Color::rgb(255, 182, 135),
    line: Color::rgb(230, 110, 0),
    fill_dark: Color::rgb(160, 85, 20),
    line_dark: Color::rgb(255, 150, 50),
};
pub const BLUE: Tint = Tint {
    fill: Color::rgb(170, 210, 255),
    line: Color::rgb(30, 100, 220),
    fill_dark: Color::rgb(50, 100, 165),
    line_dark: Color::rgb(110, 170, 255),
};
pub const PINK: Tint = Tint {
    fill: Color::rgb(255, 180, 210),
    line: Color::rgb(210, 50, 130),
    fill_dark: Color::rgb(150, 70, 110),
    line_dark: Color::rgb(255, 120, 190),
};
pub const GREEN: Tint = Tint {
    fill: Color::rgb(175, 225, 150),
    line: Color::rgb(40, 150, 60),
    fill_dark: Color::rgb(70, 120, 55),
    line_dark: Color::rgb(120, 210, 110),
};

enum Pixels {
    Gray(Vec<u8>),
    Rgba(Vec<u8>),
}

pub struct Canvas {
    width: u32,
    height: u32,
    pixels: Pixels,
    /// When set, copying the canvas to the panel flips every channel (keeping
    /// RGBA alpha at `0xff`). Drawing, diffing and cached pages stay light.
    dark: bool,
    /// Gray canvases only: shape-sized RGBA bands for tiny-skia.
    shape_rgba: Vec<u8>,
}

impl Canvas {
    /// A white gray canvas.
    #[cfg(test)]
    pub fn new(width: u32, height: u32) -> Self {
        Self::with_mode(width, height, ColorMode::Gray8)
    }

    /// A white canvas storing its pixels as `mode` says.
    pub fn with_mode(width: u32, height: u32, mode: ColorMode) -> Self {
        assert!(width > 0 && height > 0, "canvas size must be non-zero");
        let len = (width as usize).checked_mul(height as usize).expect("canvas size overflow");
        let pixels = match mode {
            ColorMode::Gray8 => Pixels::Gray(vec![255; len]),
            ColorMode::Color32 => Pixels::Rgba(vec![255; len.checked_mul(4).expect("canvas size overflow")]),
        };
        Self { width, height, pixels, dark: false, shape_rgba: Vec::new() }
    }

    pub fn is_dark(&self) -> bool {
        self.dark
    }

    pub fn set_dark(&mut self, dark: bool) {
        self.dark = dark;
    }

    pub fn width(&self) -> u32 {
        self.width
    }
    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn mode(&self) -> ColorMode {
        match self.pixels {
            Pixels::Gray(_) => ColorMode::Gray8,
            Pixels::Rgba(_) => ColorMode::Color32,
        }
    }

    pub fn bytes_per_pixel(&self) -> usize {
        match self.pixels {
            Pixels::Gray(_) => 1,
            Pixels::Rgba(_) => 4,
        }
    }

    pub fn bounds(&self) -> Rect {
        Rect::new(0, 0, self.width as i32, self.height as i32)
    }

    /// The pixels as stored: gray bytes, or RGBA.
    pub fn raw(&self) -> &[u8] {
        match &self.pixels {
            Pixels::Gray(p) | Pixels::Rgba(p) => p,
        }
    }

    /// Runs `gray` on each row of `r` (inside the canvas) of a gray canvas,
    /// or `rgba` on each row of pixels of a color one, with the row's index
    /// in `r`. One format check for the whole area keeps it out of the row
    /// loops.
    #[inline(always)]
    fn rows_mut(
        &mut self,
        r: Rect,
        mut gray: impl FnMut(usize, &mut [u8]),
        mut rgba: impl FnMut(usize, &mut [[u8; 4]]),
    ) {
        let (w, x0, x1) = (self.width as usize, r.x as usize, r.right() as usize);
        let (y0, h) = (r.y as usize, r.h as usize);
        match &mut self.pixels {
            Pixels::Gray(p) => {
                for (i, row) in p.chunks_exact_mut(w).skip(y0).take(h).enumerate() {
                    gray(i, &mut row[x0..x1]);
                }
            }
            Pixels::Rgba(p) => {
                for (i, row) in p.as_chunks_mut::<4>().0.chunks_exact_mut(w).skip(y0).take(h).enumerate() {
                    rgba(i, &mut row[x0..x1]);
                }
            }
        }
    }

    /// `rows_mut` for copying rows out into `dst`, which both closures get.
    #[inline(always)]
    fn rows_into(
        &self,
        r: Rect,
        dst: &mut [u8],
        mut gray: impl FnMut(&mut [u8], usize, &[u8]),
        mut rgba: impl FnMut(&mut [u8], usize, &[[u8; 4]]),
    ) {
        let (w, x0, x1) = (self.width as usize, r.x as usize, r.right() as usize);
        let (y0, h) = (r.y as usize, r.h as usize);
        match &self.pixels {
            Pixels::Gray(p) => {
                for (i, row) in p.chunks_exact(w).skip(y0).take(h).enumerate() {
                    gray(dst, i, &row[x0..x1]);
                }
            }
            Pixels::Rgba(p) => {
                for (i, row) in p.as_chunks::<4>().0.chunks_exact(w).skip(y0).take(h).enumerate() {
                    rgba(dst, i, &row[x0..x1]);
                }
            }
        }
    }

    pub fn fill(&mut self, gray: u8) {
        match &mut self.pixels {
            Pixels::Gray(p) => p.fill(gray),
            Pixels::Rgba(p) => p.as_chunks_mut::<4>().0.fill([gray, gray, gray, 255]),
        }
    }

    /// Replaces the whole canvas with a cached grayscale page.
    pub fn set_gray(&mut self, pixels: &[u8]) {
        match &mut self.pixels {
            Pixels::Gray(p) => p.copy_from_slice(pixels),
            Pixels::Rgba(p) => {
                assert_eq!(pixels.len() * 4, p.len(), "page size");
                for (px, &g) in p.as_chunks_mut::<4>().0.iter_mut().zip(pixels) {
                    *px = [g, g, g, 255];
                }
            }
        }
    }

    /// Replaces the whole canvas with an RGBA image (alpha ignored: pages
    /// are opaque). A gray canvas keeps each pixel's brightness.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn set_rgba(&mut self, pixels: &[u8]) {
        match &mut self.pixels {
            Pixels::Gray(p) => {
                assert_eq!(p.len() * 4, pixels.len(), "page size");
                rgba_to_luma(p, pixels.as_chunks::<4>().0);
            }
            Pixels::Rgba(p) => {
                p.copy_from_slice(pixels);
                for px in p.as_chunks_mut::<4>().0 {
                    px[3] = 255;
                }
            }
        }
    }

    /// Replaces the whole canvas with an already-opaque RGBA image (every alpha
    /// byte is `255`, as written by `crengine`'s `verso_cre_draw_rgba`),
    /// avoiding a second full-buffer alpha pass on `Color32` canvases.
    pub fn set_rgba_opaque(&mut self, pixels: &[u8]) {
        match &mut self.pixels {
            Pixels::Gray(p) => {
                assert_eq!(p.len() * 4, pixels.len(), "page size");
                rgba_to_luma(p, pixels.as_chunks::<4>().0);
            }
            Pixels::Rgba(p) => {
                debug_assert!(
                    pixels.as_chunks::<4>().0.iter().all(|px| px[3] == 255),
                    "set_rgba_opaque requires opaque RGBA pixels (alpha == 255)"
                );
                p.copy_from_slice(pixels);
            }
        }
    }

    /// The gray pixels of a `Gray8` canvas.
    #[cfg(test)]
    pub fn gray_data(&self) -> &[u8] {
        match &self.pixels {
            Pixels::Gray(p) => p,
            Pixels::Rgba(_) => panic!("gray_data on a color canvas"),
        }
    }

    /// Blend a carried library card towards paper while preserving its details.
    pub fn fade_rect(&mut self, rect: Rect) {
        let Some(r) = rect.intersect(&self.bounds()) else { return };
        let fade = |v: u8| 153 + (v as u16 * 102 / 255) as u8;
        self.rows_mut(
            r,
            |_, row| row.iter_mut().for_each(|v| *v = fade(*v)),
            |_, row| row.iter_mut().for_each(|px| *px = [fade(px[0]), fade(px[1]), fade(px[2]), 255]),
        );
    }

    /// A saved highlight's fill: light gray (or pre-flipped dark gray) on a
    /// gray canvas, the tint's fill on a color one.
    pub fn highlight_rect(&mut self, rect: Rect, tint: Tint) {
        let gray = highlight_gray(self.dark);
        self.darken(rect, gray, tint.shades(self.dark).0);
    }

    /// An underline or strikethrough: ink on a gray canvas (white on the
    /// panel in dark mode), the tint's line shade on a color one.
    pub fn mark_line(&mut self, rect: Rect, tint: Tint) {
        self.darken(rect, 0, tint.shades(self.dark).1);
    }

    /// Each pixel in `rect` becomes the smaller of itself and `gray` (or of
    /// each channel and `color`).
    fn darken(&mut self, rect: Rect, gray: u8, color: Color) {
        let Some(r) = rect.intersect(&self.bounds()) else { return };
        let [hr, hg, hb, _] = color.rgba();
        self.rows_mut(
            r,
            |_, row| row.iter_mut().for_each(|v| *v = (*v).min(gray)),
            |_, row| row.iter_mut().for_each(|px| *px = [px[0].min(hr), px[1].min(hg), px[2].min(hb), 255]),
        );
    }

    pub fn fill_rect(&mut self, rect: Rect, gray: u8) {
        self.fill_rect_color(rect, Color::gray(gray));
    }

    /// Fills `rect` with `color`; a gray canvas gets its brightness.
    pub fn fill_rect_color(&mut self, rect: Rect, color: Color) {
        let Some(r) = rect.intersect(&self.bounds()) else { return };
        let (gray, rgba) = (color.to_luma(), color.rgba());
        self.rows_mut(r, |_, row| row.fill(gray), |_, row| row.fill(rgba));
    }

    /// Selection is composed on the canvas after copying cached page pixels.
    pub fn invert_rect(&mut self, rect: Rect) {
        let Some(r) = rect.intersect(&self.bounds()) else { return };
        self.rows_mut(
            r,
            |_, row| row.iter_mut().for_each(|v| *v = 255 - *v),
            |_, row| row.iter_mut().for_each(|px| *px = [255 - px[0], 255 - px[1], 255 - px[2], 255]),
        );
    }

    /// Turns the pixels in `rect` that differ from `prev` (a frame laid out
    /// like this canvas) pure black or white, split at luma 128, and returns
    /// whether any still differ. For `RefreshMode::Fast` (`WFM_DU`): see
    /// `FrameDiff::binarize_fast`.
    pub fn binarize_changed(&mut self, rect: Rect, prev: &[u8]) -> bool {
        let Some(r) = rect.intersect(&self.bounds()) else { return false };
        // The pixel index in `prev` where row `i` of `r` starts.
        let width = self.width as usize;
        let start = |i: usize| (r.y as usize + i) * width + r.x as usize;
        let (mut gray_differs, mut rgba_differs) = (false, false);
        self.rows_mut(
            r,
            |i, row| {
                for (px, &o) in row.iter_mut().zip(&prev[start(i)..]) {
                    if *px != o {
                        *px = if *px < 128 { 0 } else { 255 };
                        gray_differs |= *px != o;
                    }
                }
            },
            |i, row| {
                for (px, o) in row.iter_mut().zip(&prev.as_chunks::<4>().0[start(i)..]) {
                    if px != o {
                        let v = if luma(px[0], px[1], px[2]) < 128 { 0 } else { 255 };
                        *px = [v, v, v, 255];
                        rgba_differs |= px != o;
                    }
                }
            },
        );
        gray_differs || rgba_differs
    }

    pub fn fill_rounded_rect(&mut self, rect: Rect, radius: f32, gray: u8) {
        if rect.w <= 0 || rect.h <= 0 {
            return;
        }
        let rad = radius.min(rect.w as f32 / 2.0).min(rect.h as f32 / 2.0).max(0.0);
        if rad == 0.0 {
            self.fill_rect(rect, gray);
            return;
        }
        let Some(path) = rounded_rect_path(rect, radius) else { return };
        // Integer-coordinate rounded fills have exact pixel-aligned straight
        // sides between the two corner bands. Fill the straight middle directly
        // with `fill_rect` and only rasterize the top and bottom corner bands
        // through tiny-skia (with a 1 px outset + 2 px margin matching draw_path).
        let bounds = Rect::new(rect.x - 1, rect.y - 1, rect.w + 2, rect.h + 2);
        let Some(area) = bounds.intersect(&self.bounds()) else { return };
        let top_end = ((rect.y as f32 + rad + 3.0).ceil() as i32).clamp(area.y, area.bottom());
        let bottom_start = ((rect.bottom() as f32 - rad - 3.0).floor() as i32).clamp(area.y, area.bottom());
        if top_end >= bottom_start {
            self.draw_path(&path, None, gray, Some(radius));
            return;
        }
        self.fill_rect(Rect::new(rect.x, top_end, rect.w, bottom_start - top_end), gray);
        let paint = paint(gray);
        self.rasterize_path(Rect::new(area.x, area.y, area.w, top_end - area.y), &path, None, &paint);
        self.rasterize_path(Rect::new(area.x, bottom_start, area.w, area.bottom() - bottom_start), &path, None, &paint);
        self.trim_shape_rgba();
    }

    /// Strokes the outline *inside* `rect`, so it never spills outside it.
    pub fn stroke_rounded_rect(&mut self, rect: Rect, radius: f32, width: f32, gray: u8) {
        let half = width / 2.0;
        let Some(inner) = tiny_skia::Rect::from_xywh(
            rect.x as f32 + half,
            rect.y as f32 + half,
            rect.w as f32 - width,
            rect.h as f32 - width,
        ) else {
            return;
        };
        let rad = (radius - half).max(0.0).min(inner.width() / 2.0).min(inner.height() / 2.0);
        let integer_width = width >= 1.0 && width.fract() == 0.0 && width <= i32::MAX as f32;
        // A 1 px stroke goes through tiny-skia's hairline rasterizer, whose
        // corner pixels are only partly covered, so only thicker square
        // outlines are plain strips.
        if integer_width && width > 1.0 && rad == 0.0 {
            let w = width as i32;
            if rect.w > w && rect.h > w {
                let mid_h = (rect.h - 2 * w).max(0);
                self.fill_rect(Rect::new(rect.x, rect.y, rect.w, w), gray);
                self.fill_rect(Rect::new(rect.x, rect.bottom() - w, rect.w, w), gray);
                if mid_h > 0 {
                    self.fill_rect(Rect::new(rect.x, rect.y + w, w, mid_h), gray);
                    self.fill_rect(Rect::new(rect.right() - w, rect.y + w, w, mid_h), gray);
                }
                return;
            }
        }
        let Some(path) = rounded_path(inner, rad) else { return };
        let stroke = Stroke { width, ..Stroke::default() };
        if !integer_width {
            self.draw_path(&path, Some(&stroke), gray, None);
            return;
        }
        // Integer-width outlines (rounded, or square 1 px hairlines and small
        // squares) have exact pixel-aligned straight
        // sides between the two corner bands. Stroke the path once, fill the
        // straight vertical sides directly, and only rasterize the top and
        // bottom corner bands through tiny-skia (with a 1 px margin matching
        // draw_path so conservative bounds never clip an arc).
        let bounds = Rect::new(rect.x - 1, rect.y - 1, rect.w + 2, rect.h + 2);
        let Some(area) = bounds.intersect(&self.bounds()) else { return };
        let w = width as i32;
        let top_end = ((inner.top() + rad + half + 2.0).ceil() as i32).clamp(area.y, area.bottom());
        let bottom_start = ((inner.bottom() - rad - half - 2.0).floor() as i32).clamp(area.y, area.bottom());
        if top_end >= bottom_start {
            self.draw_path(&path, Some(&stroke), gray, None);
            return;
        }
        let paint = paint(gray);
        let mid_h = bottom_start - top_end;
        self.fill_rect(Rect::new(rect.x, top_end, w, mid_h), gray);
        self.fill_rect(Rect::new(rect.right() - w, top_end, w, mid_h), gray);
        // tiny-skia routes width <= 1.0 through its hairline rasterizer, so
        // only pre-stroke thick paths (width > 1.0) to match pixel-for-pixel.
        let stroked = (width > 1.0).then(|| path.stroke(&stroke, 1.0)).flatten();
        let (band_path, band_stroke) = match &stroked {
            Some(stroked) => (stroked, None),
            None => (&path, Some(&stroke)),
        };
        self.rasterize_path(Rect::new(area.x, area.y, area.w, top_end - area.y), band_path, band_stroke, &paint);
        self.rasterize_path(
            Rect::new(area.x, bottom_start, area.w, area.bottom() - bottom_start),
            band_path,
            band_stroke,
            &paint,
        );
        self.trim_shape_rgba();
    }

    /// Strokes a dashed outline *inside* `rect` (`dash` px on, `dash` px off),
    /// for controls waiting on something (a Wi-Fi tile turning on).
    pub fn stroke_dashed_rounded_rect(&mut self, rect: Rect, radius: f32, width: f32, dash: f32, gray: u8) {
        let half = width / 2.0;
        let Some(inner) = tiny_skia::Rect::from_xywh(
            rect.x as f32 + half,
            rect.y as f32 + half,
            rect.w as f32 - width,
            rect.h as f32 - width,
        ) else {
            return;
        };
        let rad = (radius - half).max(0.0).min(inner.width() / 2.0).min(inner.height() / 2.0);
        let Some(path) = rounded_path(inner, rad) else { return };
        let Some(dash) = tiny_skia::StrokeDash::new(vec![dash.max(1.0), dash.max(1.0)], 0.0) else { return };
        let stroke = Stroke { width, dash: Some(dash), ..Stroke::default() };
        self.draw_path(&path, Some(&stroke), gray, None);
    }

    pub fn fill_circle(&mut self, cx: f32, cy: f32, r: f32, gray: u8) {
        if let Some(path) = PathBuilder::from_circle(cx, cy, r) {
            self.draw_path(&path, None, gray, None);
        }
    }

    /// Strokes a circle *inside* radius `r`.
    pub fn stroke_circle(&mut self, cx: f32, cy: f32, r: f32, width: f32, gray: u8) {
        if let Some(path) = PathBuilder::from_circle(cx, cy, r - width / 2.0) {
            self.draw_path(&path, Some(&Stroke { width, ..Stroke::default() }), gray, None);
        }
    }

    /// Fills the closed polygon through `points`.
    pub fn fill_polygon(&mut self, points: &[(f32, f32)], gray: u8) {
        let mut pb = PathBuilder::new();
        for (i, &(x, y)) in points.iter().enumerate() {
            if i == 0 { pb.move_to(x, y) } else { pb.line_to(x, y) }
        }
        pb.close();
        if let Some(path) = pb.finish() {
            self.draw_path(&path, None, gray, None);
        }
    }

    /// Seed shape-sized RGBA surfaces with the opaque destination before using
    /// the existing rasterizer, preserving antialiasing and blend rounding.
    fn draw_path(&mut self, path: &Path, stroke: Option<&Stroke>, gray: u8, corner_radius: Option<f32>) {
        let b = path.bounds();
        let outset = stroke.map_or(1.0, |s| s.width / 2.0 + 1.0);
        let x = (b.left() - outset).floor() as i32;
        let y = (b.top() - outset).floor() as i32;
        let bounds = Rect::new(x, y, (b.right() + outset).ceil() as i32 - x, (b.bottom() + outset).ceil() as i32 - y);
        let Some(area) = bounds.intersect(&self.bounds()) else { return };
        // Never split a curve across surfaces: clipping the middle of a curve
        // changes tiny-skia's subdivision and can change edge coverage. Rounded
        // fills have two curved caps and a straight middle. Circles and strokes
        // stay in a single shape-sized surface: shifting a stroked cap to a
        // separate surface can also change edge coverage through rounding.
        let (mut top_end, bottom_start) = if let Some(radius) = corner_radius {
            let radius = radius.max(0.0).min(b.width() / 2.0).min(b.height() / 2.0);
            ((b.top() + radius + outset + 2.0).ceil() as i32, (b.bottom() - radius - outset - 2.0).floor() as i32)
        } else {
            (area.bottom(), area.bottom())
        };
        if top_end >= bottom_start {
            top_end = area.bottom();
        }
        let paint = paint(gray);
        if let Pixels::Rgba(_) = self.pixels {
            // Nothing to copy: tiny-skia draws straight into the rows.
            self.rasterize_path(area, path, stroke, &paint);
            return;
        }
        let mut top = area.y;
        while top < area.bottom() {
            let end = if top < top_end {
                top_end
            } else if top < bottom_start {
                (top + SHAPE_ROWS as i32).min(bottom_start)
            } else {
                area.bottom()
            }
            .min(area.bottom());
            self.rasterize_path(Rect::new(area.x, top, area.w, end - top), path, stroke, &paint);
            top = end;
        }
        self.trim_shape_rgba();
    }

    fn rasterize_path(&mut self, area: Rect, path: &Path, stroke: Option<&Stroke>, paint: &Paint<'_>) {
        if area.w <= 0 || area.h <= 0 {
            return;
        }
        let Pixels::Gray(gray) = &mut self.pixels else {
            // A color canvas is tiny-skia's own (opaque, so premultiplied)
            // format: draw into its full-width rows of `area` directly.
            let Pixels::Rgba(rgba) = &mut self.pixels else { unreachable!() };
            let stride = self.width as usize * 4;
            let rows = &mut rgba[area.y as usize * stride..area.bottom() as usize * stride];
            let mut surface = PixmapMut::from_bytes(rows, self.width, area.h as u32).unwrap();
            let transform = Transform::from_translate(0.0, -area.y as f32);
            if let Some(stroke) = stroke {
                surface.stroke_path(path, paint, stroke, transform, None);
            } else {
                surface.fill_path(path, paint, FillRule::Winding, transform, None);
            }
            return;
        };
        let band_width = area.w as usize;
        let height = area.h as usize;
        let size = band_width * height * 4;
        if size > self.shape_rgba.capacity() {
            self.shape_rgba.reserve_exact(size - self.shape_rgba.len());
        }
        self.shape_rgba.resize(size, 0);
        let pixels = &mut self.shape_rgba[..size];
        for (row, dst) in pixels.chunks_exact_mut(band_width * 4).enumerate() {
            let offset = (area.y as usize + row) * self.width as usize + area.x as usize;
            for (px, &g) in dst.as_chunks_mut::<4>().0.iter_mut().zip(&gray[offset..offset + band_width]) {
                *px = [g, g, g, 255];
            }
        }
        let mut surface = PixmapMut::from_bytes(pixels, band_width as u32, height as u32).unwrap();
        let transform = Transform::from_translate(-area.x as f32, -area.y as f32);
        if let Some(stroke) = stroke {
            surface.stroke_path(path, paint, stroke, transform, None);
        } else {
            surface.fill_path(path, paint, FillRule::Winding, transform, None);
        }
        for (row, src) in pixels.chunks_exact(band_width * 4).enumerate() {
            let offset = (area.y as usize + row) * self.width as usize + area.x as usize;
            for (out, px) in gray[offset..offset + band_width].iter_mut().zip(src.as_chunks::<4>().0) {
                *out = px[0];
            }
        }
    }

    /// Large outline surfaces are temporary. Retain only a small scratch
    /// allocation between shapes/frames, including during cached page turns.
    fn trim_shape_rgba(&mut self) {
        if self.shape_rgba.capacity() > self.width as usize * SHAPE_ROWS * 4 {
            self.shape_rgba = Vec::new();
        }
    }

    /// Blends a single-channel coverage mask (0 = none, 255 = full) onto the
    /// canvas in the given gray. Used for glyphs and icons.
    #[allow(clippy::too_many_arguments)]
    pub fn blend_mask(&mut self, x: i32, y: i32, w: u32, h: u32, mask: &[u8], gray: u8, clip: Rect) {
        let Some(clip) = clip.intersect(&self.bounds()) else { return };
        let Some(area) = Rect::new(x, y, w as i32, h as i32).intersect(&clip) else { return };
        // Glyph cores are opaque: the blend of 255 is `gray` itself.
        let blend = |v: &mut u8, a: u32| {
            *v = if a == 255 { gray } else { ((*v as u32 * (255 - a) + gray as u32 * a + 127) / 255) as u8 }
        };
        let mask_row = |i: usize| {
            let at = (area.y - y) as usize * w as usize + i * w as usize + (area.x - x) as usize;
            &mask[at..at + area.w as usize]
        };
        self.rows_mut(
            area,
            |i, row| {
                for (out, &a) in row.iter_mut().zip(mask_row(i)) {
                    if a != 0 {
                        blend(out, a as u32);
                    }
                }
            },
            |i, row| {
                for (px, &a) in row.iter_mut().zip(mask_row(i)) {
                    if a != 0 {
                        px[..3].iter_mut().for_each(|v| blend(v, a as u32));
                    }
                }
            },
        );
    }

    /// Copies an 8-bit grayscale image (`stride` bytes per row) onto the
    /// canvas, with its top-left corner at the top-left of `rect`.
    pub fn blit_gray(&mut self, rect: Rect, src: &[u8], stride: usize) {
        self.blit_gray_inner(rect, src, stride, false);
    }

    /// Copies an 8-bit grayscale picture (`stride` bytes per row) onto the
    /// canvas, pre-flipping pixels when `self.dark` is true so copying to the
    /// panel restores the picture unchanged.
    pub fn blit_gray_picture(&mut self, rect: Rect, src: &[u8], stride: usize) {
        self.blit_gray_inner(rect, src, stride, self.dark);
    }

    fn blit_gray_inner(&mut self, rect: Rect, src: &[u8], stride: usize, invert: bool) {
        let Some(r) = rect.intersect(&self.bounds()) else { return };
        let flip = if invert { 0xff } else { 0 };
        let src = |i: usize| &src[source_at(rect, r, stride, i)..][..r.w as usize];
        self.rows_mut(
            r,
            |i, row| if invert { copy_inverted(row, src(i)) } else { row.copy_from_slice(src(i)) },
            |i, row| {
                for (px, &g) in row.iter_mut().zip(src(i)) {
                    let g = g ^ flip;
                    *px = [g, g, g, 255];
                }
            },
        );
    }

    /// Copies a 24-bit RGB picture (`stride` pixels per row) onto the canvas,
    /// pre-flipping pixels when `self.dark` is true (on `Gray8`, flipping after
    /// `luma` to avoid 1-LSB truncation drift) so copying to the panel restores
    /// the picture unchanged.
    pub fn blit_rgb_picture(&mut self, rect: Rect, src: &[u8], stride: usize) {
        let Some(r) = rect.intersect(&self.bounds()) else { return };
        let flip = if self.dark { 0xff } else { 0 };
        let src = |i: usize| &src.as_chunks::<3>().0[source_at(rect, r, stride, i)..][..r.w as usize];
        self.rows_mut(
            r,
            |i, row| {
                for (out, px) in row.iter_mut().zip(src(i)) {
                    *out = luma(px[0], px[1], px[2]) ^ flip;
                }
            },
            |i, row| {
                for (out, px) in row.iter_mut().zip(src(i)) {
                    *out = [px[0] ^ flip, px[1] ^ flip, px[2] ^ flip, 255];
                }
            },
        );
    }

    /// Draws a picture over the canvas: `src` holds its colours already on
    /// black (`channels` 1 for gray, 3 for RGB, `stride` pixels per row) and
    /// `alpha` how much of each pixel is the picture. Blended as the panel
    /// shows it, pre-flipped when `self.dark` is true, like the other
    /// pictures.
    pub fn blend_picture(&mut self, rect: Rect, src: &[u8], channels: usize, alpha: &[u8], stride: usize) {
        let Some(r) = rect.intersect(&self.bounds()) else { return };
        let flip = if self.dark { 0xff } else { 0 };
        let over = |c: u8, under: u8, a: u8| {
            let under = (under ^ flip) as u32 * (255 - a as u32);
            ((c as u32 + (under + 127) / 255).min(255) as u8) ^ flip
        };
        let n = r.w as usize;
        // Row `i` of `r`: its source colours and alpha.
        let row_src = |i: usize| {
            let s = source_at(rect, r, stride, i);
            (&src[s * channels..(s + n) * channels], &alpha[s..s + n])
        };
        self.rows_mut(
            r,
            |i, row| {
                let (src, alpha) = row_src(i);
                for (j, out) in row.iter_mut().enumerate() {
                    let gray = match channels {
                        1 => src[j],
                        _ => luma(src[3 * j], src[3 * j + 1], src[3 * j + 2]),
                    };
                    *out = over(gray, *out, alpha[j]);
                }
            },
            |i, row| {
                let (src, alpha) = row_src(i);
                for (j, px) in row.iter_mut().enumerate() {
                    for k in 0..3 {
                        let c = if channels == 1 { src[j] } else { src[3 * j + k] };
                        px[k] = over(c, px[k], alpha[j]);
                    }
                    px[3] = 255;
                }
            },
        );
    }

    /// Copies an RGBA image (`stride` pixels per row, alpha ignored) onto
    /// the canvas, with its top-left corner at the top-left of `rect`. A
    /// gray canvas keeps each pixel's brightness.
    #[cfg_attr(not(test), allow(dead_code))] // color covers and illustrations come with the color content
    pub fn blit_rgba(&mut self, rect: Rect, src: &[u8], stride: usize) {
        let Some(r) = rect.intersect(&self.bounds()) else { return };
        let src = |i: usize| &src.as_chunks::<4>().0[source_at(rect, r, stride, i)..][..r.w as usize];
        self.rows_mut(
            r,
            |i, row| rgba_to_luma(row, src(i)),
            |i, row| {
                for (px, s) in row.iter_mut().zip(src(i)) {
                    *px = [s[0], s[1], s[2], 255];
                }
            },
        );
    }

    /// Copies `rect` into a screen-layout grayscale buffer, preserving padding.
    /// When `invert` is true, flips every copied byte (`v ^ 0xff`) on the way
    /// out without reading back from `dst`.
    pub fn copy_gray(&self, rect: Rect, dst: &mut [u8], stride: usize, invert: bool) {
        let Some(r) = rect.intersect(&self.bounds()) else { return };
        if let Pixels::Gray(p) = &self.pixels
            && r == self.bounds()
            && stride == self.width as usize
        {
            if invert {
                copy_inverted(&mut dst[..p.len()], p);
            } else {
                dst[..p.len()].copy_from_slice(p);
            }
            return;
        }
        let flip = if invert { 0xff } else { 0 };
        let (w, at) = (r.w as usize, |i: usize| (r.y as usize + i) * stride + r.x as usize);
        self.rows_into(
            r,
            dst,
            |dst, i, src| {
                let out = &mut dst[at(i)..][..w];
                if invert { copy_inverted(out, src) } else { out.copy_from_slice(src) }
            },
            |dst, i, src| {
                for (out, px) in dst[at(i)..][..w].iter_mut().zip(src) {
                    *out = luma(px[0], px[1], px[2]) ^ flip;
                }
            },
        );
    }

    /// Copies `rect` into a screen-layout RGBA buffer (`stride` pixels per
    /// row), preserving padding. Gray pixels become `[g, g, g, 255]`. When
    /// `invert` is true, flips RGB (`v ^ 0xff`) and keeps alpha at `0xff`.
    #[cfg_attr(feature = "kindle", allow(dead_code))] // the simulator's panels
    pub fn copy_rgba(&self, rect: Rect, dst: &mut [u8], stride: usize, invert: bool) {
        self.copy_panel_rgba(rect, dst, stride, invert, false);
    }

    /// `copy_rgba`, with red and blue swapped when `swap_rb` (a BGRA panel).
    fn copy_panel_rgba(&self, rect: Rect, dst: &mut [u8], stride: usize, invert: bool, swap_rb: bool) {
        let Some(r) = rect.intersect(&self.bounds()) else { return };
        let flip = if invert { 0xff } else { 0 };
        if let Pixels::Rgba(p) = &self.pixels
            && r == self.bounds()
            && stride == self.width as usize
        {
            if invert || swap_rb {
                panel_rgba(dst[..p.len()].as_chunks_mut::<4>().0, p.as_chunks::<4>().0.iter(), flip, swap_rb);
            } else {
                dst[..p.len()].copy_from_slice(p);
            }
            return;
        }
        let (w, at) = (r.w as usize, |i: usize| (r.y as usize + i) * stride + r.x as usize);
        self.rows_into(
            r,
            dst,
            |dst, i, src| {
                for (px, &g) in dst.as_chunks_mut::<4>().0[at(i)..][..w].iter_mut().zip(src) {
                    let g = g ^ flip;
                    *px = [g, g, g, 255];
                }
            },
            |dst, i, src| {
                let out = &mut dst.as_chunks_mut::<4>().0[at(i)..][..w];
                if invert || swap_rb {
                    panel_rgba(out, src.iter(), flip, swap_rb);
                } else {
                    out.copy_from_slice(src);
                }
            },
        );
    }

    /// Copies `rect` as stored (gray or RGBA) into a buffer laid out like
    /// this canvas, for keeping a copy of a frame. Never flips for dark mode.
    pub fn copy_raw(&self, rect: Rect, dst: &mut [u8]) {
        let Some(r) = rect.intersect(&self.bounds()) else { return };
        let bpp = self.bytes_per_pixel();
        let stride = self.width as usize * bpp;
        let src = self.raw();
        for y in r.y as usize..r.bottom() as usize {
            let span = y * stride + r.x as usize * bpp..y * stride + r.right() as usize * bpp;
            dst[span.clone()].copy_from_slice(&src[span]);
        }
    }

    /// Copies `rect` into a grayscale panel that shows this canvas held in
    /// `orientation` (the panel is the canvas's size, sides swapped in
    /// landscape; `stride` bytes per panel row; the pixel rules are on
    /// `Orientation`). Returns the panel rectangle that changed. When
    /// `invert` is true, flips every copied byte (`v ^ 0xff`).
    #[cfg_attr(not(feature = "kindle"), allow(dead_code))] // the simulator turns its window instead
    pub fn copy_gray_oriented(
        &self,
        rect: Rect,
        orientation: Orientation,
        dst: &mut [u8],
        stride: usize,
        scratch: &mut RotateScratch,
        invert: bool,
    ) -> Option<Rect> {
        let r = rect.intersect(&self.bounds())?;
        match orientation {
            Orientation::Portrait => self.copy_gray(r, dst, stride, invert),
            Orientation::PortraitFlipped => self.copy_gray_flipped(r, dst, stride, invert),
            Orientation::Landscape | Orientation::LandscapeFlipped => {
                self.copy_gray_turned(r, orientation.is_flipped(), dst, stride, scratch, invert)
            }
        }
        Some(orientation.canvas_to_panel(r, self.width as i32, self.height as i32))
    }

    /// `copy_gray_oriented` for an RGBA panel (`stride` pixels per row).
    /// Gray pixels become `[g, g, g, 255]`; `invert` flips RGB and keeps
    /// alpha at `0xff`; `swap_rb` swaps red and blue (a BGRA panel). Every
    /// pixel is finished in cached memory and `dst` is only written, never
    /// read, so it can be the mapped framebuffer.
    #[cfg_attr(not(any(feature = "kindle", test)), allow(dead_code))] // the Kindle's true-color path
    #[allow(clippy::too_many_arguments)]
    pub fn copy_rgba_oriented(
        &self,
        rect: Rect,
        orientation: Orientation,
        dst: &mut [u8],
        stride: usize,
        scratch: &mut RotateScratch,
        invert: bool,
        swap_rb: bool,
    ) -> Option<Rect> {
        let r = rect.intersect(&self.bounds())?;
        match orientation {
            Orientation::Portrait => self.copy_panel_rgba(r, dst, stride, invert, swap_rb),
            Orientation::PortraitFlipped => self.copy_rgba_flipped(r, dst, stride, invert, swap_rb),
            Orientation::Landscape | Orientation::LandscapeFlipped => {
                self.copy_rgba_turned(r, orientation.is_flipped(), dst, stride, scratch, invert, swap_rb)
            }
        }
        Some(orientation.canvas_to_panel(r, self.width as i32, self.height as i32))
    }

    /// Where row `i` of `r` starts in a 180° panel (`stride` pixels per
    /// row): the mirrored row, from the mirrored right edge.
    fn flipped_row(&self, r: Rect, stride: usize) -> impl Fn(usize) -> usize {
        let (cw, ch) = (self.width as usize, self.height as usize);
        let (y0, x) = (r.y as usize, cw - r.right() as usize);
        move |i| (ch - 1 - (y0 + i)) * stride + x
    }

    /// 180°: each canvas row is a panel row read backwards, so it's written
    /// straight into `dst`. `r` lies inside the canvas.
    #[cfg_attr(not(feature = "kindle"), allow(dead_code))]
    fn copy_gray_flipped(&self, r: Rect, dst: &mut [u8], stride: usize, invert: bool) {
        let flip = if invert { 0xff } else { 0 };
        let (w, at) = (r.w as usize, self.flipped_row(r, stride));
        self.rows_into(
            r,
            dst,
            |dst, i, src| {
                for (o, &v) in dst[at(i)..][..w].iter_mut().zip(src.iter().rev()) {
                    *o = v ^ flip;
                }
            },
            |dst, i, src| {
                for (o, px) in dst[at(i)..][..w].iter_mut().zip(src.iter().rev()) {
                    *o = luma(px[0], px[1], px[2]) ^ flip;
                }
            },
        );
    }

    /// `copy_gray_flipped` for an RGBA panel, whole pixels reversed.
    fn copy_rgba_flipped(&self, r: Rect, dst: &mut [u8], stride: usize, invert: bool, swap_rb: bool) {
        let flip = if invert { 0xff } else { 0 };
        let (w, at) = (r.w as usize, self.flipped_row(r, stride));
        self.rows_into(
            r,
            dst,
            |dst, i, src| {
                for (o, &g) in dst.as_chunks_mut::<4>().0[at(i)..][..w].iter_mut().zip(src.iter().rev()) {
                    let g = g ^ flip;
                    *o = [g, g, g, 255];
                }
            },
            |dst, i, src| panel_rgba(&mut dst.as_chunks_mut::<4>().0[at(i)..][..w], src.iter().rev(), flip, swap_rb),
        );
    }

    /// A quarter turn: canvas column x becomes a panel row, in band
    /// transposes. Clockwise (`Landscape`) it is panel row `cw - 1 - x`
    /// holding the column top to bottom; counter-clockwise (`ccw`) it is
    /// panel row `x` holding it bottom to top, so each finished band line
    /// is reversed (and inverted) in cached RAM before it's copied into
    /// `dst`. `r` lies inside the canvas.
    #[cfg_attr(not(feature = "kindle"), allow(dead_code))]
    fn copy_gray_turned(
        &self,
        r: Rect,
        ccw: bool,
        dst: &mut [u8],
        stride: usize,
        scratch: &mut RotateScratch,
        invert: bool,
    ) {
        let cw = self.width as usize;
        let ch = self.height as usize;
        let (x0, x1, y0, y1) = (r.x as usize, r.right() as usize, r.y as usize, r.bottom() as usize);
        let turned = Turned { ccw, cw, ch, stride, y0, y1 };
        let gray = match &self.pixels {
            Pixels::Gray(gray) => gray,
            Pixels::Rgba(rgba) => {
                let flip = if invert { 0xff } else { 0 };
                for x in x0..x1 {
                    for y in y0..y1 {
                        let p = &rgba[(y * cw + x) * 4..];
                        dst[turned.at(x, y)] = luma(p[0], p[1], p[2]) ^ flip;
                    }
                }
                return;
            }
        };
        turned.check(x0, x1, dst.len());
        const BAND: usize = 64;
        let h = y1 - y0;
        let band = RotateScratch::band(&mut scratch.gray, BAND * h);
        for bx in (x0..x1).step_by(BAND) {
            let bw = (bx + BAND).min(x1) - bx;
            transpose_gray_band(gray, cw, ch, bx, bw, y0, y1, band);
            for i in 0..bw {
                let row = turned.row(bx + i);
                let line = &mut band[i * h..(i + 1) * h];
                if ccw {
                    line.reverse();
                }
                if invert {
                    invert_in_place(line);
                }
                dst[row..row + h].copy_from_slice(line);
            }
        }
    }

    /// `copy_gray_turned` for an RGBA panel (`stride` pixels per row).
    #[allow(clippy::too_many_arguments)]
    fn copy_rgba_turned(
        &self,
        r: Rect,
        ccw: bool,
        dst: &mut [u8],
        stride: usize,
        scratch: &mut RotateScratch,
        invert: bool,
        swap_rb: bool,
    ) {
        let cw = self.width as usize;
        let ch = self.height as usize;
        let (x0, x1, y0, y1) = (r.x as usize, r.right() as usize, r.y as usize, r.bottom() as usize);
        let turned = Turned { ccw, cw, ch, stride, y0, y1 };
        turned.check(x0, x1, dst.len() / 4);
        let h = y1 - y0;
        match &self.pixels {
            Pixels::Gray(gray) => {
                const BAND: usize = 64;
                let band = RotateScratch::band(&mut scratch.gray, BAND * h);
                for bx in (x0..x1).step_by(BAND) {
                    let bw = (bx + BAND).min(x1) - bx;
                    transpose_gray_band(gray, cw, ch, bx, bw, y0, y1, band);
                    for i in 0..bw {
                        let row = turned.row(bx + i);
                        let line = &mut band[i * h..(i + 1) * h];
                        if ccw {
                            line.reverse();
                        }
                        if invert {
                            invert_in_place(line);
                        }
                        for (px, &g) in dst[row * 4..(row + h) * 4].as_chunks_mut::<4>().0.iter_mut().zip(&*line) {
                            *px = [g, g, g, 255];
                        }
                    }
                }
            }
            Pixels::Rgba(rgba) => {
                const BAND: usize = 16;
                let band = RotateScratch::band(&mut scratch.rgba, BAND * h);
                let rgb = u32::from_ne_bytes([0xff, 0xff, 0xff, 0]);
                let alpha = u32::from_ne_bytes([0, 0, 0, 0xff]);
                for bx in (x0..x1).step_by(BAND) {
                    let bw = (bx + BAND).min(x1) - bx;
                    transpose_rgba_band(rgba, cw, ch, bx, bw, y0, y1, band);
                    for i in 0..bw {
                        let row = turned.row(bx + i);
                        let line = &mut band[i * h..(i + 1) * h];
                        if ccw {
                            line.reverse();
                        }
                        if invert {
                            for px in line.iter_mut() {
                                *px = (*px ^ rgb) | alpha;
                            }
                        }
                        if swap_rb {
                            for px in line.iter_mut() {
                                let [r, g, b, a] = px.to_ne_bytes();
                                *px = u32::from_ne_bytes([b, g, r, a]);
                            }
                        }
                        // SAFETY: `line` is `h` initialized `u32`s, `h * 4` bytes.
                        let bytes = unsafe { std::slice::from_raw_parts(line.as_ptr().cast::<u8>(), h * 4) };
                        dst[row * 4..(row + h) * 4].copy_from_slice(bytes);
                    }
                }
            }
        }
    }
}

/// RGBA pixels as a panel shows them: RGB flipped by `flip` (0 or 0xff), red
/// and blue swapped when `swap_rb`, alpha opaque.
#[inline(always)]
fn panel_rgba<'a>(out: &mut [[u8; 4]], src: impl Iterator<Item = &'a [u8; 4]>, flip: u8, swap_rb: bool) {
    if swap_rb {
        for (o, s) in out.iter_mut().zip(src) {
            *o = [s[2] ^ flip, s[1] ^ flip, s[0] ^ flip, 0xff];
        }
    } else {
        for (o, s) in out.iter_mut().zip(src) {
            *o = [s[0] ^ flip, s[1] ^ flip, s[2] ^ flip, 0xff];
        }
    }
}

/// Where a quarter-turned copy puts canvas rows `y0..y1` of a column in the
/// panel (in pixels; the panel is `ch` wide and `cw` tall).
struct Turned {
    ccw: bool,
    cw: usize,
    ch: usize,
    stride: usize,
    y0: usize,
    y1: usize,
}

impl Turned {
    /// The panel index of canvas column `x`'s first pixel in `y0..y1`
    /// order (reversed for `ccw`).
    fn row(&self, x: usize) -> usize {
        if self.ccw { x * self.stride + (self.ch - self.y1) } else { (self.cw - 1 - x) * self.stride + self.y0 }
    }

    /// The panel index of canvas pixel (x, y).
    #[cfg_attr(not(feature = "kindle"), allow(dead_code))]
    fn at(&self, x: usize, y: usize) -> usize {
        if self.ccw { x * self.stride + (self.ch - 1 - y) } else { (self.cw - 1 - x) * self.stride + y }
    }

    /// Panics unless a panel of `len` pixels holds columns `x0..x1`.
    fn check(&self, x0: usize, x1: usize, len: usize) {
        let last = if self.ccw { self.row(x1 - 1) } else { self.row(x0) };
        assert!(self.stride >= self.ch && len >= last + (self.y1 - self.y0), "panel too small");
    }
}

/// The band buffers of the rotated copies, kept by the caller so a
/// landscape frame allocates nothing.
#[derive(Default)]
pub struct RotateScratch {
    gray: Vec<u8>,
    rgba: Vec<u32>,
}

impl RotateScratch {
    /// The first `len` elements, growing the buffer if needed. Old contents
    /// stay: the transposes write every element they read back.
    fn band<T: Copy + Default>(buf: &mut Vec<T>, len: usize) -> &mut [T] {
        if buf.len() < len {
            buf.resize(len, T::default());
        }
        &mut buf[..len]
    }
}

/// Transposes a band of up to 64 gray columns (`bx..bx + bw`, rows `y0..y1`)
/// into `band` (column `i` lands in `band[i * h..(i + 1) * h]`).
///
/// Walking down a band crosses a 4 KiB page every two or three rows, which the
/// hardware prefetcher doesn't follow, so rows a few blocks ahead are requested
/// explicitly: on the Kindle a full page takes ~5 ms this way and ~13 ms
/// without (the arithmetic is not the cost: NEON 8×16 blocks measured no
/// faster). Byte-by-byte turning took ~30 ms.
#[allow(clippy::too_many_arguments)]
fn transpose_gray_band(gray: &[u8], cw: usize, ch: usize, bx: usize, bw: usize, y0: usize, y1: usize, band: &mut [u8]) {
    const BAND: usize = 64;
    const AHEAD: usize = 8;
    let h = y1 - y0;
    let whole = bw / 4 * 4;
    let mut y = y0;
    // The canvas rows y..y + 4 and band rows 0..whole are in bounds for every
    // block below: y + 4 <= y1 <= ch, bx + whole <= cw, and whole * h <= band.len().
    assert!(y1 <= ch && bx + whole <= cw && whole * h <= band.len() && gray.len() >= ch * cw);
    let (src, out) = (gray.as_ptr(), band.as_mut_ptr());
    while y + 4 <= y1 {
        for k in y + AHEAD..y + AHEAD + 4 {
            // A row's 64 bytes may straddle two cache lines.
            let row = src.wrapping_add(k * cw + bx);
            prefetch(row);
            prefetch(row.wrapping_add(BAND - 1));
        }
        let at = y * cw + bx;
        for i in (0..whole).step_by(4) {
            // SAFETY: in bounds as asserted above; unaligned 32-bit access is
            // allowed on every target we build for.
            unsafe {
                let word = |k: usize| u32::from_le(src.add(at + k * cw + i).cast::<u32>().read_unaligned());
                let t = transpose4([word(0), word(1), word(2), word(3)]);
                for (j, column) in t.iter().enumerate() {
                    out.add((i + j) * h + (y - y0)).cast::<u32>().write_unaligned(column.to_le());
                }
            }
        }
        y += 4;
    }
    // Columns past the last whole block, and rows past the last whole block,
    // one pixel at a time.
    for yy in y0..y1 {
        let first = if yy < y { whole } else { 0 };
        for i in first..bw {
            band[i * h + (yy - y0)] = gray[yy * cw + bx + i];
        }
    }
}

/// Transposes a band of up to 16 RGBA columns (64 bytes = one cache line of
/// each canvas row; `bx..bx + bw`, rows `y0..y1`) into `band` in 4×4
/// blocks of u32 pixels (column `i` lands in `band[i * h..(i + 1) * h]`),
/// prefetching rows ahead as it crosses 4 KiB pages like `transpose_gray_band`.
#[allow(clippy::too_many_arguments)]
fn transpose_rgba_band(
    rgba: &[u8],
    cw: usize,
    ch: usize,
    bx: usize,
    bw: usize,
    y0: usize,
    y1: usize,
    band: &mut [u32],
) {
    const BAND: usize = 16;
    const AHEAD: usize = 8;
    let h = y1 - y0;
    let whole = bw / 4 * 4;
    let mut y = y0;
    // The canvas rows y..y + 4 and band rows 0..whole are in bounds for every
    // block below: y + 4 <= y1 <= ch, bx + whole <= cw, and whole * h <= band.len().
    assert!(y1 <= ch && bx + whole <= cw && whole * h <= band.len() && rgba.len() >= ch * cw * 4);
    let (src, out) = (rgba.as_ptr(), band.as_mut_ptr());
    while y + 4 <= y1 {
        for k in y + AHEAD..y + AHEAD + 4 {
            // A row's 64 bytes may straddle two cache lines.
            let row = src.wrapping_add((k * cw + bx) * 4);
            prefetch(row);
            prefetch(row.wrapping_add(BAND * 4 - 1));
        }
        let at = y * cw + bx;
        let dy = y - y0;
        for i in (0..whole).step_by(4) {
            // SAFETY: in bounds as asserted above; unaligned 32-bit access is
            // allowed on every target we build for.
            unsafe {
                let row = |k: usize| src.add((at + k * cw + i) * 4).cast::<[u32; 4]>().read_unaligned();
                let rows = [row(0), row(1), row(2), row(3)];
                for j in 0..4 {
                    out.add((i + j) * h + dy).cast::<[u32; 4]>().write_unaligned(rows.map(|r| r[j]));
                }
            }
        }
        y += 4;
    }
    // Columns past the last whole block, and rows past the last whole block,
    // one pixel at a time.
    for yy in y0..y1 {
        let first = if yy < y { whole } else { 0 };
        for i in first..bw {
            let p = (yy * cw + bx + i) * 4;
            band[i * h + (yy - y0)] = u32::from_ne_bytes(rgba[p..p + 4].try_into().unwrap());
        }
    }
}

/// Asks the CPU to start loading the cache line holding `p`. Only a hint:
/// any address is fine, including one past the end of a buffer.
#[inline(always)]
fn prefetch(p: *const u8) {
    // SAFETY: PLD reads nothing architecturally and never faults, whatever
    // the address.
    #[cfg(target_arch = "arm")]
    unsafe {
        std::arch::asm!("pld [{p}]", p = in(reg) p, options(nostack, preserves_flags, readonly))
    };
    #[cfg(not(target_arch = "arm"))]
    let _ = p;
}

/// Transposes a 4×4 block of bytes, one row per word (byte `j` of row `i`
/// is column `j`): swap the 2×2 quarters, then single bytes inside them.
fn transpose4([a, b, c, d]: [u32; 4]) -> [u32; 4] {
    const LOW: u32 = 0x0000_ffff;
    let (a, c) = ((a & LOW) | (c << 16), (a >> 16) | (c & !LOW));
    let (b, d) = ((b & LOW) | (d << 16), (b >> 16) | (d & !LOW));
    const EVEN: u32 = 0x00ff_00ff;
    let (a, b) = ((a & EVEN) | ((b & EVEN) << 8), ((a >> 8) & EVEN) | (b & !EVEN));
    let (c, d) = ((c & EVEN) | ((d & EVEN) << 8), ((c >> 8) & EVEN) | (d & !EVEN));
    [a, b, c, d]
}

/// Saves an 8-bit grayscale image as a PNG.
#[cfg(feature = "desktop")]
pub fn save_gray_png(path: &std::path::Path, width: u32, height: u32, gray: &[u8]) -> anyhow::Result<()> {
    image::save_buffer(path, gray, width, height, image::ColorType::L8)?;
    Ok(())
}

/// Saves an RGBA image (alpha ignored) as an RGB PNG.
#[cfg(feature = "desktop")]
pub fn save_rgba_png(path: &std::path::Path, width: u32, height: u32, rgba: &[u8]) -> anyhow::Result<()> {
    let rgb: Vec<u8> = rgba.as_chunks::<4>().0.iter().flat_map(|p| [p[0], p[1], p[2]]).collect();
    image::save_buffer(path, &rgb, width, height, image::ColorType::Rgb8)?;
    Ok(())
}

/// Where row `i` of `r` (a part of `rect`) starts in a picture drawn at
/// `rect` with `stride` pixels per row, in pixels.
fn source_at(rect: Rect, r: Rect, stride: usize, i: usize) -> usize {
    (r.y - rect.y) as usize * stride + i * stride + (r.x - rect.x) as usize
}

/// Each RGBA pixel's brightness.
fn rgba_to_luma(dst: &mut [u8], src: &[[u8; 4]]) {
    for (out, px) in dst.iter_mut().zip(src) {
        *out = luma(px[0], px[1], px[2]);
    }
}

/// Copies `src` into `dst` while flipping every byte (`v ^ 0xff`), writing
/// `dst` once without reading it back.
fn copy_inverted(dst: &mut [u8], src: &[u8]) {
    let (dst_chunks, dst_tail) = dst.as_chunks_mut::<16>();
    let (src_chunks, src_tail) = src.as_chunks::<16>();
    for (out, inp) in dst_chunks.iter_mut().zip(src_chunks) {
        for i in 0..16 {
            out[i] = inp[i] ^ 0xff;
        }
    }
    for (out, &inp) in dst_tail.iter_mut().zip(src_tail) {
        *out = inp ^ 0xff;
    }
}

/// Flips every byte of `buf` in place (used on a cached `RotateScratch` band).
fn invert_in_place(buf: &mut [u8]) {
    let (chunks, tail) = buf.as_chunks_mut::<16>();
    for chunk in chunks {
        for v in chunk {
            *v ^= 0xff;
        }
    }
    for v in tail {
        *v ^= 0xff;
    }
}

/// Perceptual brightness of an (opaque) RGB pixel. Grays map to themselves.
pub fn luma(r: u8, g: u8, b: u8) -> u8 {
    ((r as u32 * 77 + g as u32 * 150 + b as u32 * 29) >> 8) as u8
}

fn paint(gray: u8) -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color_rgba8(gray, gray, gray, 255);
    paint.anti_alias = true;
    paint
}

fn rounded_rect_path(rect: Rect, radius: f32) -> Option<tiny_skia::Path> {
    let r = tiny_skia::Rect::from_xywh(rect.x as f32, rect.y as f32, rect.w as f32, rect.h as f32)?;
    rounded_path(r, radius)
}

fn rounded_path(r: tiny_skia::Rect, radius: f32) -> Option<tiny_skia::Path> {
    let rad = radius.min(r.width() / 2.0).min(r.height() / 2.0).max(0.0);
    if rad == 0.0 {
        return Some(PathBuilder::from_rect(r));
    }
    // Circle approximation constant for cubic Béziers.
    let k = rad * 0.552_284_8;
    let (l, t, rt, b) = (r.left(), r.top(), r.right(), r.bottom());
    let mut pb = PathBuilder::new();
    pb.move_to(l + rad, t);
    pb.line_to(rt - rad, t);
    pb.cubic_to(rt - rad + k, t, rt, t + rad - k, rt, t + rad);
    pb.line_to(rt, b - rad);
    pb.cubic_to(rt, b - rad + k, rt - rad + k, b, rt - rad, b);
    pb.line_to(l + rad, b);
    pb.cubic_to(l + rad - k, b, l, b - rad + k, l, b - rad);
    pb.line_to(l, t + rad);
    pb.cubic_to(l, t + rad - k, l + rad - k, t, l + rad, t);
    pb.close();
    pb.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dashed_outline_alternates_along_edges_and_stays_inside() {
        let mut canvas = Canvas::new(120, 60);
        canvas.fill(255);
        canvas.stroke_dashed_rounded_rect(Rect::new(10, 10, 100, 40), 6.0, 4.0, 8.0, 0x55);
        let px = |x: u32, y: u32| canvas.gray_data()[(y * 120 + x) as usize];
        // Along the straight top edge (row 11, inside the 4 px stroke) there
        // are both inked dashes and paper gaps.
        let top: Vec<u8> = (20..100).map(|x| px(x, 11)).collect();
        assert!(top.contains(&0x55) && top.contains(&255), "{top:?}");
        // Nothing outside the rect, and the inside stays clear.
        for y in 0..60 {
            for x in 0..120 {
                if !Rect::new(10, 10, 100, 40).contains(crate::geom::Point::new(x as i32, y as i32)) {
                    assert_eq!(px(x, y), 255, "({x}, {y})");
                }
            }
        }
        assert_eq!(px(60, 30), 255);
    }

    #[test]
    fn saved_highlights_preserve_black_text_and_overlaps_are_idempotent() {
        let mut canvas = Canvas::new(20, 20);
        canvas.fill_rect(Rect::new(4, 4, 5, 5), 0);
        canvas.highlight_rect(Rect::new(0, 0, 12, 12), YELLOW);
        let first = canvas.gray_data().to_vec();
        canvas.highlight_rect(Rect::new(0, 0, 12, 12), YELLOW);
        assert_eq!(canvas.gray_data(), first);
        assert_eq!(canvas.gray_data()[4 * 20 + 4], 0);
        assert_eq!(canvas.gray_data()[0], 210);
        assert_eq!(canvas.gray_data()[19 * 20 + 19], 255);

        // Dark mode keeps white ink readable on panel, tints dark paper, and stays idempotent.
        for mode in [ColorMode::Gray8, ColorMode::Color32] {
            let mut dark = Canvas::with_mode(20, 20, mode);
            dark.set_dark(true);
            dark.fill(255); // paper (flips to 0)
            dark.fill_rect(Rect::new(4, 4, 5, 5), 0); // ink (flips to 255)
            dark.highlight_rect(Rect::new(0, 0, 12, 12), YELLOW);
            let first = dark.raw().to_vec();
            dark.highlight_rect(Rect::new(0, 0, 12, 12), YELLOW);
            assert_eq!(dark.raw(), first);
            let mut out = vec![0u8; 20 * 20 * dark.bytes_per_pixel()];
            if mode == ColorMode::Gray8 {
                dark.copy_gray(dark.bounds(), &mut out, 20, true);
                assert_eq!(out[4 * 20 + 4], 255, "white ink preserved");
                assert_eq!(out[0], 0x55, "dark highlight gray on panel");
                assert_eq!(out[19 * 20 + 19], 0, "dark paper outside highlight");
            } else {
                dark.copy_rgba(dark.bounds(), &mut out, 20, true);
                assert_eq!(&out[(4 * 20 + 4) * 4..][..4], &[255, 255, 255, 255]);
                assert_eq!(&out[..4], &[145, 112, 0, 255]);
                assert_eq!(&out[(19 * 20 + 19) * 4..][..4], &[0, 0, 0, 255]);
            }
        }
    }

    #[test]
    fn dark_picture_blits_preserve_pixels_after_copy_while_blit_gray_does_not_flip() {
        let rgb: Vec<u8> = [
            [17, 41, 89],
            [200, 10, 30],
            [1, 2, 3], // exercises luma truncation vs ^ 0xff
            [250, 251, 252],
            [80, 160, 40],
            [128, 128, 128],
        ]
        .into_iter()
        .flatten()
        .collect();
        let gray = vec![0u8, 34, 102, 153, 204, 255];

        for mode in [ColorMode::Gray8, ColorMode::Color32] {
            let mut light = Canvas::with_mode(6, 4, mode);
            let mut dark = Canvas::with_mode(6, 4, mode);
            dark.set_dark(true);

            light.blit_rgb_picture(Rect::new(1, 0, 3, 2), &rgb, 3);
            dark.blit_rgb_picture(Rect::new(1, 0, 3, 2), &rgb, 3);
            light.blit_gray_picture(Rect::new(1, 2, 3, 2), &gray, 3);
            dark.blit_gray_picture(Rect::new(1, 2, 3, 2), &gray, 3);

            if mode == ColorMode::Gray8 {
                let (mut l_out, mut d_out) = (vec![0u8; 24], vec![0u8; 24]);
                light.copy_gray(light.bounds(), &mut l_out, 6, false);
                dark.copy_gray(dark.bounds(), &mut d_out, 6, true);
                for y in 0..4 {
                    for x in 1..4 {
                        assert_eq!(d_out[y * 6 + x], l_out[y * 6 + x], "Gray8 ({x},{y})");
                    }
                }
            } else {
                let (mut l_out, mut d_out) = (vec![0u8; 24 * 4], vec![0u8; 24 * 4]);
                light.copy_rgba(light.bounds(), &mut l_out, 6, false);
                dark.copy_rgba(dark.bounds(), &mut d_out, 6, true);
                for y in 0..4 {
                    for x in 1..4 {
                        let i = (y * 6 + x) * 4;
                        assert_eq!(&d_out[i..i + 4], &l_out[i..i + 4], "Color32 ({x},{y})");
                    }
                }
            }

            // Plain blit_gray (used for highlight patches) must not flip on a dark canvas.
            let mut patch_dark = Canvas::with_mode(3, 2, mode);
            patch_dark.set_dark(true);
            patch_dark.blit_gray(Rect::new(0, 0, 3, 2), &gray, 3);
            assert_eq!(patch_dark.raw()[0], 0);
        }
    }
    #[test]
    fn bounded_shapes_match_the_full_rgba_rasterizer() {
        let (w, h) = (371, 289);
        let mut canvas = Canvas::new(w, h);
        let page: Vec<_> = (0..w * h).map(|i| (i % 256) as u8).collect();
        canvas.set_gray(&page);
        let mut rgba = tiny_skia::Pixmap::new(w, h).unwrap();
        for (px, &g) in rgba.data_mut().as_chunks_mut::<4>().0.iter_mut().zip(&page) {
            *px = [g, g, g, 255];
        }
        let paths = [
            (rounded_rect_path(Rect::new(5, 3, 360, 280), 17.3).unwrap(), Some(17.3)),
            (rounded_rect_path(Rect::new(-11, -9, 150, 180), 9.8).unwrap(), Some(9.8)),
            (rounded_rect_path(Rect::new(325, 229, 92, 103), 16.0).unwrap(), Some(16.0)),
            (rounded_rect_path(Rect::new(29, 51, 300, 56), 28.0).unwrap(), Some(28.0)),
            (rounded_rect_path(Rect::new(7, 113, 23, 150), 11.5).unwrap(), Some(11.5)),
            (PathBuilder::from_circle(187.25, 137.75, 103.6).unwrap(), None),
            (PathBuilder::from_circle(-1.5, 280.5, 28.75).unwrap(), None),
        ];
        for (i, (path, radius)) in paths.iter().enumerate() {
            for width in [None, Some(0.75), Some(1.0), Some(3.5), Some(9.0)] {
                let stroke = width.map(|width| Stroke { width, ..Stroke::default() });
                let gray = (i * 47) as u8;
                canvas.draw_path(path, stroke.as_ref(), gray, radius.filter(|_| stroke.is_none()));
                if let Some(stroke) = &stroke {
                    rgba.stroke_path(path, &paint(gray), stroke, Transform::identity(), None);
                } else {
                    rgba.fill_path(path, &paint(gray), FillRule::Winding, Transform::identity(), None);
                }
                let expected: Vec<_> = rgba.pixels().iter().map(|p| p.red()).collect();
                let mismatches: Vec<_> =
                    canvas.gray_data().iter().zip(&expected).enumerate().filter(|(_, (a, b))| a != b).take(5).collect();
                assert!(mismatches.is_empty(), "path {i}, stroke {width:?}: {mismatches:?}");
            }
        }
        assert_eq!(canvas.gray_data().len(), (w * h) as usize);
        let mut screen = Canvas::new(1272, 1696);
        screen.fill_rounded_rect(screen.bounds(), 12.0, 51);
        screen.stroke_rounded_rect(screen.bounds(), 12.0, 3.0, 0);
        assert!(screen.shape_rgba.capacity() <= 1272 * SHAPE_ROWS * 4);
        canvas.set_gray(&page);
        assert_eq!(canvas.gray_data(), page, "restoring a page removes all shapes");
    }

    #[test]
    fn stroke_rounded_rect_matches_full_tiny_skia_pixel_for_pixel() {
        let cases: &[(u32, u32, Rect, f32, f32, u8)] = &[
            // Square corners (Stack covers, Latest frame)
            (400, 500, Rect::new(20, 30, 210, 315), 0.0, 1.0, 0),
            (400, 500, Rect::new(20, 30, 210, 315), 0.0, 3.0, 0),
            (400, 500, Rect::new(20, 30, 210, 315), 0.0, 4.0, 51),
            (400, 500, Rect::new(20, 30, 210, 315), 1.5, 4.0, 0), // radius <= width/2 -> square inner path
            (400, 500, Rect::new(-15, -10, 120, 140), 0.0, 3.0, 17), // clipped top-left
            (400, 500, Rect::new(340, 440, 120, 140), 0.0, 4.0, 85), // clipped bottom-right
            (400, 500, Rect::new(10, 10, 5, 20), 0.0, 3.0, 0),    // 2*width > rect.w (solid fill)
            (400, 500, Rect::new(10, 10, 20, 5), 0.0, 3.0, 0),    // 2*width > rect.h (solid fill)
            (400, 500, Rect::new(10, 10, 3, 20), 0.0, 3.0, 0),    // rect.w == width (empty inner)
            // Rounded corners (All books covers, buttons, sheets, menus)
            (400, 500, Rect::new(25, 40, 257, 365), 18.0, 4.0, 0),
            (400, 500, Rect::new(25, 40, 257, 365), 18.0, 8.0, 34),
            (400, 500, Rect::new(13, 17, 350, 106), 18.0, 4.0, 0), // wide button
            (400, 500, Rect::new(13, 17, 350, 53), 26.5, 4.0, 0),  // wide pill (badge/toggle)
            (400, 500, Rect::new(13, 17, 53, 350), 26.5, 4.0, 0),  // tall pill
            (400, 500, Rect::new(13, 17, 40, 40), 20.0, 4.0, 0),   // circle-sized rounded square
            (400, 500, Rect::new(5, 3, 360, 280), 17.3, 3.0, 119), // fractional radius
            (400, 500, Rect::new(5, 3, 360, 280), 35.0, 1.0, 0),   // sheet radius, 1px stroke
            (400, 500, Rect::new(5, 3, 360, 280), 35.0, 9.0, 68),  // thick stroke
            (400, 500, Rect::new(-11, -9, 150, 180), 18.0, 4.0, 0), // clipped top-left
            (400, 500, Rect::new(325, 410, 150, 180), 18.0, 4.0, 0), // clipped bottom-right
            (400, 500, Rect::new(10, 10, 200, 30), 18.0, 12.0, 0), // thick stroke on thin rect
            (400, 500, Rect::new(10, 10, 120, 120), 18.0, 0.75, 0), // fractional hairline width
            (400, 500, Rect::new(10, 10, 120, 120), 18.0, 3.5, 0), // fractional width
            (400, 500, Rect::new(500, 500, 100, 100), 18.0, 4.0, 0), // completely off-screen
            // Full Kindle screen coordinates (tests large y/x translations)
            (1272, 1696, Rect::new(59, 609, 257, 365), 18.0, 4.0, 0),
            (1272, 1696, Rect::new(59, 1010, 257, 365), 18.0, 8.0, 0),
            (1272, 1696, Rect::new(59, 200, 1154, 1300), 35.0, 4.0, 0),
        ];
        for (i, &(w, h, rect, radius, width, gray)) in cases.iter().enumerate() {
            let page: Vec<u8> = (0..w as usize * h as usize).map(|k| ((k * 37 + i * 13) % 256) as u8).collect();
            let mut canvas = Canvas::new(w, h);
            canvas.set_gray(&page);
            canvas.stroke_rounded_rect(rect, radius, width, gray);

            // Reference: today's full-pixmap tiny-skia stroke_path.
            let mut rgba = tiny_skia::Pixmap::new(w, h).unwrap();
            for (px, &g) in rgba.data_mut().as_chunks_mut::<4>().0.iter_mut().zip(&page) {
                *px = [g, g, g, 255];
            }
            let half = width / 2.0;
            let inner = tiny_skia::Rect::from_xywh(
                rect.x as f32 + half,
                rect.y as f32 + half,
                rect.w as f32 - width,
                rect.h as f32 - width,
            );
            if let Some(path) = inner.and_then(|r| rounded_path(r, (radius - half).max(0.0))) {
                rgba.stroke_path(
                    &path,
                    &paint(gray),
                    &Stroke { width, ..Stroke::default() },
                    Transform::identity(),
                    None,
                );
            }
            let expected: Vec<u8> = rgba.pixels().iter().map(|p| p.red()).collect();
            let mismatches: Vec<_> = canvas
                .gray_data()
                .iter()
                .zip(&expected)
                .enumerate()
                .filter(|(_, (a, b))| a != b)
                .take(5)
                .map(|(idx, (a, b))| (idx % w as usize, idx / w as usize, *a, *b))
                .collect();
            assert!(mismatches.is_empty(), "case {i} ({rect:?}, r={radius}, w={width}): {mismatches:?}");
        }
    }

    #[test]
    fn fill_rounded_rect_matches_full_tiny_skia_pixel_for_pixel() {
        let cases: &[(u32, u32, Rect, f32, u8)] = &[
            // Square corners
            (400, 500, Rect::new(20, 30, 210, 315), 0.0, 0),
            (400, 500, Rect::new(-15, -10, 120, 140), 0.0, 51),
            (400, 500, Rect::new(340, 440, 120, 140), 0.0, 255),
            // Odd widths/heights and fractional radii
            (371, 289, Rect::new(5, 3, 359, 279), 17.3, 119),
            (371, 289, Rect::new(7, 11, 101, 213), 12.5, 0),
            (371, 289, Rect::new(13, 17, 351, 53), 26.5, 34), // wide pill
            (371, 289, Rect::new(13, 17, 53, 251), 26.5, 204), // tall pill
            (371, 289, Rect::new(13, 17, 41, 41), 25.0, 68),  // clamped radius
            (371, 289, Rect::new(10, 10, 1, 1), 5.0, 0),      // 1x1
            (371, 289, Rect::new(10, 10, 0, 50), 10.0, 0),    // empty
            // Clipped sheets / TopDrawer / ReaderMenu top bar (corners off-screen)
            (400, 500, Rect::new(-4, -70, 408, 260), 35.0, 255), // top drawer / reader top panel
            (400, 500, Rect::new(-70, 220, 540, 350), 35.0, 255), // bottom sheet
            (400, 500, Rect::new(-11, -9, 150, 180), 18.0, 17),  // clipped top-left
            (400, 500, Rect::new(325, 410, 150, 180), 18.0, 85), // clipped bottom-right
            (400, 500, Rect::new(500, 500, 100, 100), 18.0, 0),  // completely off-screen
            // Full Kindle screen coordinates (ReaderMenu top bar, sheets, lookup card)
            (1272, 1696, Rect::new(-4, -70, 1280, 245), 35.0, 255),
            (1272, 1696, Rect::new(-70, 896, 1412, 870), 35.0, 255),
            (1272, 1696, Rect::new(59, 200, 1154, 1300), 35.0, 240),
        ];
        for (i, &(w, h, rect, radius, gray)) in cases.iter().enumerate() {
            let page: Vec<u8> = (0..w as usize * h as usize).map(|k| ((k * 37 + i * 13) % 256) as u8).collect();
            let mut rgba = tiny_skia::Pixmap::new(w, h).unwrap();
            for (px, &g) in rgba.data_mut().as_chunks_mut::<4>().0.iter_mut().zip(&page) {
                *px = [g, g, g, 255];
            }
            let mut color = Canvas::with_mode(w, h, ColorMode::Color32);
            color.set_rgba(rgba.data());
            color.fill_rounded_rect(rect, radius, gray);
            if let Some(path) = rounded_rect_path(rect, radius) {
                rgba.fill_path(&path, &paint(gray), FillRule::Winding, Transform::identity(), None);
            }
            assert!(color.raw() == rgba.data(), "case {i} ({rect:?}, r={radius}): Color32");
            let mut canvas = Canvas::new(w, h);
            canvas.set_gray(&page);
            canvas.fill_rounded_rect(rect, radius, gray);
            let expected: Vec<u8> = rgba.pixels().iter().map(|p| p.red()).collect();
            let mismatches: Vec<_> = canvas
                .gray_data()
                .iter()
                .zip(&expected)
                .enumerate()
                .filter(|(_, (a, b))| a != b)
                .take(5)
                .map(|(idx, (a, b))| (idx % w as usize, idx / w as usize, *a, *b))
                .collect();
            assert!(mismatches.is_empty(), "case {i} ({rect:?}, r={radius}): {mismatches:?}");
        }
    }

    #[test]
    fn grayscale_masks_preserve_coverage_rounding_and_clipping() {
        let mut canvas = Canvas::new(260, 2);
        canvas.fill(119);
        let mask: Vec<u8> = (0..=255).collect();
        canvas.blend_mask(2, 0, 256, 1, &mask, 51, canvas.bounds());
        assert_eq!(&canvas.gray_data()[..4], &[119, 119, 119, 119]);
        assert_eq!(canvas.gray_data()[2 + 127], 85);
        assert_eq!(&canvas.gray_data()[257..260], &[51, 119, 119]);
        assert!(canvas.gray_data()[260..].iter().all(|&g| g == 119));
        let mut out = vec![77; 264 * 2];
        canvas.copy_gray(Rect::new(-2, 0, 265, 2), &mut out, 264, false);
        assert_eq!(&out[..260], &canvas.gray_data()[..260]);
        assert_eq!(&out[260..264], &[77; 4]);
    }

    #[test]
    fn grays_survive_conversion() {
        for g in [0u8, 1, 77, 128, 254, 255] {
            assert_eq!(luma(g, g, g), g);
        }
    }

    #[test]
    fn copy_gray_only_touches_rect() {
        let mut c = Canvas::new(8, 4);
        c.fill_rect(Rect::new(2, 1, 3, 2), 0);
        let mut out = vec![200u8; 8 * 4];
        c.copy_gray(Rect::new(1, 1, 5, 1), &mut out, 8, false);
        assert_eq!(&out[8..16], &[200, 255, 0, 0, 0, 255, 200, 200]);
        assert!(out[..8].iter().all(|&v| v == 200));
    }

    /// Where canvas pixel (x, y) of a `w`×`h` canvas lands in a panel with
    /// `stride` pixels per row, written out for each orientation.
    fn panel_index(o: Orientation, w: usize, h: usize, stride: usize, x: usize, y: usize) -> usize {
        match o {
            Orientation::Portrait => y * stride + x,
            Orientation::Landscape => (w - 1 - x) * stride + y,
            Orientation::PortraitFlipped => (h - 1 - y) * stride + (w - 1 - x),
            Orientation::LandscapeFlipped => x * stride + (h - 1 - y),
        }
    }

    /// The panel rectangle covering every pixel of `rect` (on a `w`×`h`
    /// canvas), from `panel_index`.
    fn panel_rect(o: Orientation, w: usize, h: usize, rect: Rect) -> Option<Rect> {
        let r = rect.intersect(&Rect::new(0, 0, w as i32, h as i32))?;
        let stride = o.screen_size(w as u32, h as u32).0 as usize;
        let corners = [(r.x, r.y), (r.right() - 1, r.bottom() - 1)]
            .map(|(x, y)| panel_index(o, w, h, stride, x as usize, y as usize))
            .map(|i| ((i % stride) as i32, (i / stride) as i32));
        let (x0, x1) = (corners[0].0.min(corners[1].0), corners[0].0.max(corners[1].0));
        let (y0, y1) = (corners[0].1.min(corners[1].1), corners[0].1.max(corners[1].1));
        Some(Rect::new(x0, y0, x1 - x0 + 1, y1 - y0 + 1))
    }

    #[test]
    fn oriented_copies_turn_a_small_canvas() {
        // A 3x2 canvas: 1 2 3 over 4 5 6.
        let mut c = Canvas::new(3, 2);
        c.blit_gray(c.bounds(), &[1, 2, 3, 4, 5, 6], 3);
        for (o, panel, corner) in [
            (Orientation::Portrait, [1, 2, 3, 4, 5, 6], (5, Rect::new(2, 1, 1, 1))),
            // Panel rows, top to bottom, are the canvas columns from right to left.
            (Orientation::Landscape, [3, 6, 2, 5, 1, 4], (1, Rect::new(1, 0, 1, 1))),
            (Orientation::PortraitFlipped, [6, 5, 4, 3, 2, 1], (0, Rect::new(0, 0, 1, 1))),
            // ...and from left to right, each read bottom to top.
            (Orientation::LandscapeFlipped, [4, 1, 5, 2, 6, 3], (4, Rect::new(0, 2, 1, 1))),
        ] {
            let stride = o.screen_size(3, 2).0 as usize;
            let mut out = vec![0u8; 6];
            let whole = c.copy_gray_oriented(c.bounds(), o, &mut out, stride, &mut RotateScratch::default(), false);
            assert_eq!(whole.map(|r| (r.w, r.h)), Some((stride as i32, 6 / stride as i32)), "{o:?}");
            assert_eq!(out, panel, "{o:?}");
            // Only the canvas's bottom-right pixel, from a rect hanging off it.
            let mut out = vec![0u8; 6];
            let changed =
                c.copy_gray_oriented(Rect::new(2, 1, 5, 5), o, &mut out, stride, &mut RotateScratch::default(), false);
            assert_eq!(changed, Some(corner.1), "{o:?}");
            assert_eq!(out.iter().position(|&v| v != 0), Some(corner.0), "{o:?}");
            assert_eq!(out[corner.0], 6);
        }
    }

    #[test]
    fn oriented_gray_copy_matches_the_pixel_rule_across_bands() {
        let (w, h) = (171usize, 67usize);
        let mut c = Canvas::new(w as u32, h as u32);
        let pixels: Vec<u8> = (0..w * h).map(|i| (i * 7 % 251) as u8).collect();
        c.blit_gray(c.bounds(), &pixels, w);
        // The whole canvas, then rectangles with every block and band
        // remainder, down to a single pixel in the corner.
        let rects = [
            c.bounds(),
            Rect::new(5, 3, 160, 60),
            Rect::new(0, 0, 64, 4),
            Rect::new(1, 2, 65, 9),
            Rect::new(17, 7, 129, 23),
            Rect::new(3, 0, 15, 67),
            Rect::new(100, 40, 7, 3),
            Rect::new(170, 66, 1, 1),
        ];
        // One scratch for every rectangle, as the framebuffer writer keeps it.
        let mut scratch = RotateScratch::default();
        for o in Orientation::ALL {
            let stride = o.screen_size(w as u32, h as u32).0 as usize;
            for invert in [false, true] {
                let flip = if invert { 0xff } else { 0 };
                for rect in rects {
                    let mut out = vec![9u8; h * w];
                    let changed = c.copy_gray_oriented(rect, o, &mut out, stride, &mut scratch, invert);
                    assert_eq!(changed, panel_rect(o, w, h, rect), "{o:?} {rect:?}");
                    for y in 0..h {
                        for x in 0..w {
                            let inside = rect.contains(crate::geom::Point::new(x as i32, y as i32));
                            let want = if inside { pixels[y * w + x] ^ flip } else { 9 };
                            let at = panel_index(o, w, h, stride, x, y);
                            assert_eq!(out[at], want, "{o:?} invert={invert} {rect:?}: canvas ({x}, {y})");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn transpose4_swaps_rows_and_columns() {
        let rows: [u32; 4] = std::array::from_fn(|i| u32::from_le_bytes(std::array::from_fn(|j| (i * 4 + j) as u8)));
        for (j, column) in transpose4(rows).iter().enumerate() {
            assert_eq!(column.to_le_bytes(), std::array::from_fn::<u8, 4, _>(|i| (i * 4 + j) as u8));
        }
    }

    #[test]
    fn blit_gray_round_trips() {
        let mut c = Canvas::new(4, 3);
        let src = [10u8, 20, 30, 40, 50, 60];
        c.blit_gray(Rect::new(1, 1, 3, 2), &src, 3);
        let mut out = vec![0u8; 12];
        c.copy_gray(c.bounds(), &mut out, 4, false);
        assert_eq!(out, [255, 255, 255, 255, 255, 10, 20, 30, 255, 40, 50, 60]);
        // Partly off the top-left corner: the picture is cut, not shifted.
        c.blit_gray(Rect::new(-1, -1, 3, 2), &src, 3);
        c.copy_gray(c.bounds(), &mut out, 4, false);
        assert_eq!(out, [50, 60, 255, 255, 255, 10, 20, 30, 255, 40, 50, 60]);
    }

    #[test]
    fn circles_are_drawn_where_asked() {
        let mut c = Canvas::new(40, 40);
        c.fill_circle(20.0, 20.0, 10.0, 0);
        let mut out = vec![0u8; 1600];
        c.copy_gray(c.bounds(), &mut out, 40, false);
        assert_eq!(out[20 * 40 + 20], 0);
        assert_eq!(out[20 * 40 + 35], 255);
        c.fill(255);
        c.stroke_circle(20.0, 20.0, 10.0, 2.0, 0);
        c.copy_gray(c.bounds(), &mut out, 40, false);
        assert_eq!(out[20 * 40 + 20], 255, "a stroked circle is hollow");
        assert!(out[20 * 40 + 29] < 128, "the ring is just inside the radius");
    }

    #[test]
    fn blend_mask_is_clipped() {
        let mut c = Canvas::new(4, 4);
        let mask = [255u8; 9];
        c.blend_mask(-1, -1, 3, 3, &mask, 0, Rect::new(0, 0, 1, 4));
        let mut out = vec![0u8; 16];
        c.copy_gray(Rect::new(0, 0, 4, 4), &mut out, 4, false);
        assert_eq!(&out[0..4], &[0, 255, 255, 255]);
        assert_eq!(&out[4..8], &[0, 255, 255, 255]);
        assert_eq!(&out[8..12], &[255, 255, 255, 255]);
    }

    #[test]
    fn color_values_and_luma() {
        assert_eq!(Color::gray(77), Color::rgb(77, 77, 77));
        assert_eq!(Color::gray(200).to_luma(), 200);
        assert_eq!(Color::rgb(255, 0, 0).to_luma(), 76);
        // Every colour's fill is about as light as the gray highlight (dark
        // ones about as dark), so text under it reads the same on either
        // screen.
        for tint in [YELLOW, ORANGE, BLUE, PINK, GREEN] {
            let light = tint.fill.to_luma() as i32;
            assert!((light - HIGHLIGHT_GRAY as i32).abs() <= 12, "{tint:?}: {light}");
            let dark = tint.fill_dark.to_luma() as i32;
            assert!((dark - (HIGHLIGHT_GRAY_DARK ^ 0xff) as i32).abs() <= 24, "{tint:?}: {dark}");
        }
    }

    fn rgba_at(c: &Canvas, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * c.width() + x) * 4) as usize;
        c.raw()[i..i + 4].try_into().unwrap()
    }

    /// Draws the same scene on both canvases: gray drawing on a color
    /// canvas must be the gray canvas's pixels, `[g, g, g, 255]`.
    #[test]
    fn gray_drawing_on_a_color_canvas_matches_the_gray_canvas() {
        let (w, h) = (371u32, 289u32);
        let page: Vec<u8> = (0..w * h).map(|i| (i * 7 % 253) as u8).collect();
        let mut gray = Canvas::new(w, h);
        let mut color = Canvas::with_mode(w, h, ColorMode::Color32);
        assert_eq!(
            (color.mode(), color.bytes_per_pixel(), color.raw().len()),
            (ColorMode::Color32, 4, (w * h * 4) as usize)
        );
        let mask: Vec<u8> = (0..40 * 30).map(|i| (i * 13 % 256) as u8).collect();
        let cover: Vec<u8> = (0..50 * 60).map(|i| (i % 256) as u8).collect();
        for c in [&mut gray, &mut color] {
            c.set_gray(&page);
            c.fill_rect(Rect::new(-5, 10, 100, 20), 51);
            c.fade_rect(Rect::new(30, 0, 60, 60));
            c.invert_rect(Rect::new(200, 200, 80, 80));
            c.highlight_rect(Rect::new(0, 100, 371, 10), YELLOW);
            c.fill_rounded_rect(Rect::new(5, 3, 360, 280), 17.3, 119);
            c.stroke_rounded_rect(Rect::new(25, 40, 257, 365), 18.0, 4.0, 0);
            c.stroke_rounded_rect(Rect::new(20, 30, 210, 315), 0.0, 3.0, 17);
            c.stroke_rounded_rect(Rect::new(5, 3, 360, 280), 35.0, 1.0, 0);
            c.stroke_dashed_rounded_rect(Rect::new(10, 10, 100, 40), 6.0, 4.0, 8.0, 0x55);
            c.fill_circle(187.25, 137.75, 103.6, 34);
            c.stroke_circle(-1.5, 280.5, 28.75, 3.5, 200);
            c.fill_polygon(&[(10.0, 250.0), (60.5, 200.25), (90.0, 280.0)], 85);
            c.blend_mask(300, 250, 40, 30, &mask, 0, Rect::new(0, 0, 360, 270));
            c.blit_gray(Rect::new(320, 10, 50, 60), &cover, 50);
        }
        // The highlight is the one place colors differ; compare it apart.
        let mut expected = Vec::new();
        for (i, &g) in gray.gray_data().iter().enumerate() {
            let in_highlight = (100..110).contains(&(i as u32 / w));
            expected.extend(if in_highlight { [0, 0, 0, 0] } else { [g, g, g, 255] });
        }
        let got: Vec<u8> = color
            .raw()
            .chunks(4)
            .enumerate()
            .flat_map(|(i, p)| if (100..110).contains(&(i as u32 / w)) { [0, 0, 0, 0] } else { p.try_into().unwrap() })
            .collect();
        let mismatches: Vec<_> =
            got.chunks(4).zip(expected.chunks(4)).enumerate().filter(|(_, (a, b))| a != b).take(5).collect();
        assert!(mismatches.is_empty(), "{mismatches:?}");
        // copy_gray of a color canvas is what a gray screen shows.
        let mut out = vec![0u8; (w * h) as usize];
        color.copy_gray(color.bounds(), &mut out, w as usize, false);
        assert_eq!(&out[..100 * w as usize], &gray.gray_data()[..100 * w as usize]);
    }

    #[test]
    fn color_shapes_use_the_full_canvas_without_a_scratch_band() {
        let mut c = Canvas::with_mode(1272, 1696, ColorMode::Color32);
        c.fill_rounded_rect(c.bounds(), 12.0, 51);
        c.stroke_rounded_rect(c.bounds(), 12.0, 3.0, 0);
        assert_eq!(c.shape_rgba.capacity(), 0);
        assert_eq!(rgba_at(&c, 600, 800), [51, 51, 51, 255]);
        assert_eq!(rgba_at(&c, 1, 800), [0, 0, 0, 255]);
    }

    #[test]
    fn color_highlights_tint_paper_keep_ink_and_are_idempotent() {
        let mut c = Canvas::with_mode(20, 20, ColorMode::Color32);
        c.fill_rect(Rect::new(4, 4, 5, 5), 0);
        c.fill_rect_color(Rect::new(10, 0, 2, 2), Color::rgb(40, 90, 230));
        c.highlight_rect(Rect::new(0, 0, 12, 12), YELLOW);
        let first = c.raw().to_vec();
        c.highlight_rect(Rect::new(0, 0, 12, 12), YELLOW);
        assert_eq!(c.raw(), first);
        assert_eq!(rgba_at(&c, 0, 0), [YELLOW.fill.r, YELLOW.fill.g, YELLOW.fill.b, 255], "paper turns yellow");
        assert_eq!(rgba_at(&c, 4, 4), [0, 0, 0, 255], "ink stays black");
        assert_eq!(rgba_at(&c, 10, 0), [40, 90, YELLOW.fill.b, 255], "colors darken toward yellow");
        assert_eq!(rgba_at(&c, 19, 19), [255, 255, 255, 255], "outside is untouched");
    }

    #[test]
    fn rgba_images_go_in_and_out_of_both_canvases() {
        // 3×2 image: red, green, blue / white, gray, black, alpha 0 to show it's ignored.
        let img = [255, 0, 0, 0, 0, 255, 0, 9, 0, 0, 255, 255, 255, 255, 255, 255, 128, 128, 128, 0, 0, 0, 0, 255];
        let mut color = Canvas::with_mode(4, 3, ColorMode::Color32);
        color.blit_rgba(Rect::new(1, 1, 3, 2), &img, 3);
        assert_eq!(rgba_at(&color, 1, 1), [255, 0, 0, 255]);
        assert_eq!(rgba_at(&color, 3, 1), [0, 0, 255, 255]);
        assert_eq!(rgba_at(&color, 2, 2), [128, 128, 128, 255]);
        assert_eq!(rgba_at(&color, 0, 0), [255; 4]);
        let mut gray = Canvas::new(4, 3);
        gray.blit_rgba(Rect::new(1, 1, 3, 2), &img, 3);
        assert_eq!(&gray.gray_data()[5..8], &[luma(255, 0, 0), luma(0, 255, 0), luma(0, 0, 255)]);
        assert_eq!(&gray.gray_data()[9..12], &[255, 128, 0]);

        // copy_rgba keeps padding, and a gray canvas comes out as gray RGBA.
        let mut out = vec![7u8; 5 * 3 * 4];
        color.copy_rgba(Rect::new(1, 1, 3, 1), &mut out, 5, false);
        assert_eq!(
            &out[(5 + 1) * 4..(5 + 4) * 4],
            &img[..12].iter().enumerate().map(|(i, &v)| if i % 4 == 3 { 255 } else { v }).collect::<Vec<_>>()[..]
        );
        assert!(out[..(5 + 1) * 4].iter().all(|&v| v == 7) && out[(5 + 4) * 4..].iter().all(|&v| v == 7));
        let mut out = vec![0u8; 4 * 3 * 4];
        gray.copy_rgba(gray.bounds(), &mut out, 4, false);
        assert_eq!(&out[5 * 4..6 * 4], &[luma(255, 0, 0), luma(255, 0, 0), luma(255, 0, 0), 255]);

        // A whole page, both ways.
        let page: Vec<u8> = (0..4 * 3).flat_map(|i| [i as u8 * 20, 255 - i as u8, 3, 0]).collect();
        color.set_rgba(&page);
        assert_eq!(rgba_at(&color, 1, 2), [9 * 20, 255 - 9, 3, 255]);
        let mut out = vec![0u8; page.len()];
        color.copy_rgba(color.bounds(), &mut out, 4, false);
        assert_eq!(out, page.iter().enumerate().map(|(i, &v)| if i % 4 == 3 { 255 } else { v }).collect::<Vec<_>>());
        gray.set_rgba(&page);
        assert_eq!(gray.gray_data()[9], luma(180, 246, 3));
        color.set_gray(&[9; 12]);
        assert_eq!(rgba_at(&color, 3, 2), [9, 9, 9, 255]);
    }

    #[test]
    fn color_rotation_matches_the_gray_rule() {
        let (w, h) = (37usize, 23usize);
        let mut c = Canvas::with_mode(w as u32, h as u32, ColorMode::Color32);
        let page: Vec<u8> = (0..w * h).flat_map(|i| [(i * 7) as u8, (i * 3) as u8, (i * 11) as u8, 255]).collect();
        c.set_rgba(&page);
        for o in Orientation::ALL {
            let stride = o.screen_size(w as u32, h as u32).0 as usize;
            for rect in [c.bounds(), Rect::new(3, 2, 20, 9), Rect::new(36, 22, 4, 4)] {
                for invert in [false, true] {
                    let flip = if invert { 0xff } else { 0 };
                    let mut out = vec![9u8; w * h * 4];
                    let changed =
                        c.copy_rgba_oriented(rect, o, &mut out, stride, &mut RotateScratch::default(), invert, false);
                    let mut gray = vec![9u8; w * h];
                    let scratch = &mut RotateScratch::default();
                    assert_eq!(c.copy_gray_oriented(rect, o, &mut gray, stride, scratch, invert), changed, "{o:?}");
                    for y in 0..h {
                        for x in 0..w {
                            let inside = rect.contains(crate::geom::Point::new(x as i32, y as i32));
                            let at = panel_index(o, w, h, stride, x, y);
                            let src = &page[(y * w + x) * 4..(y * w + x) * 4 + 4];
                            let want = if inside { [src[0] ^ flip, src[1] ^ flip, src[2] ^ flip, 255] } else { [9; 4] };
                            assert_eq!(out[at * 4..at * 4 + 4], want, "{o:?} {rect:?}: ({x}, {y})");
                            assert_eq!(gray[at], if inside { luma(src[0], src[1], src[2]) ^ flip } else { 9 });
                        }
                    }
                }
            }
        }
        // A gray canvas turns into an RGBA panel as gray pixels.
        let mut g = Canvas::new(3, 2);
        g.blit_gray(g.bounds(), &[1, 2, 3, 4, 5, 6], 3);
        let mut out = vec![0u8; 6 * 4];
        g.copy_rgba_oriented(
            g.bounds(),
            Orientation::Landscape,
            &mut out,
            2,
            &mut RotateScratch::default(),
            false,
            false,
        );
        assert_eq!(out.chunks(4).map(|p| p[0]).collect::<Vec<_>>(), [3, 6, 2, 5, 1, 4]);
        assert!(out.chunks(4).all(|p| p[0] == p[1] && p[1] == p[2] && p[3] == 255));
    }

    #[test]
    fn copy_raw_copies_the_stored_bytes() {
        let mut c = Canvas::with_mode(4, 2, ColorMode::Color32);
        c.fill_rect_color(Rect::new(1, 0, 2, 1), Color::rgb(1, 2, 3));
        let mut out = vec![0u8; 4 * 2 * 4];
        c.copy_raw(Rect::new(2, 0, 5, 5), &mut out);
        assert_eq!(&out[8..16], &[1, 2, 3, 255, 255, 255, 255, 255]);
        assert!(out[..8].iter().all(|&v| v == 0));
    }

    #[test]
    fn set_rgba_opaque_preserves_color_and_converts_gray() {
        let page: Vec<u8> =
            (0..4 * 3).flat_map(|i| [(i as u8).wrapping_mul(29), 255 - i as u8 * 7, i as u8 * 3, 255]).collect();
        let mut color = Canvas::with_mode(4, 3, ColorMode::Color32);
        color.set_rgba_opaque(&page);
        assert_eq!(color.raw(), page);
        let mut gray = Canvas::new(4, 3);
        gray.set_rgba_opaque(&page);
        let mut via_set_rgba = Canvas::new(4, 3);
        via_set_rgba.set_rgba(&page);
        assert_eq!(gray.gray_data(), via_set_rgba.gray_data());
    }

    #[cfg(debug_assertions)]
    #[test]
    #[should_panic(expected = "opaque RGBA")]
    fn set_rgba_opaque_debug_asserts_full_alpha() {
        let mut color = Canvas::with_mode(2, 1, ColorMode::Color32);
        color.set_rgba_opaque(&[10, 20, 30, 255, 40, 50, 60, 128]);
    }

    #[test]
    fn oriented_rgba_copy_matches_pixel_rule_across_bands_for_gray_and_rgba() {
        // Odd dimensions, ragged/unaligned rects covering every 4×4 and band
        // remainder, clipped rects, and a padded destination stride.
        for &(w, h, pad) in &[(171usize, 67usize, 0usize), (171, 67, 7), (17, 5, 3), (3, 5, 0), (1, 1, 2)] {
            let rgba_pixels: Vec<u8> = (0..w * h)
                .flat_map(|i| [((i * 7) % 251) as u8, ((i * 13 + 3) % 251) as u8, ((i * 29 + 5) % 251) as u8, 255])
                .collect();
            let gray_pixels: Vec<u8> = (0..w * h).map(|i| ((i * 11 + 1) % 251) as u8).collect();
            let mut color = Canvas::with_mode(w as u32, h as u32, ColorMode::Color32);
            color.set_rgba_opaque(&rgba_pixels);
            let mut gray = Canvas::new(w as u32, h as u32);
            gray.set_gray(&gray_pixels);

            let rects = [
                color.bounds(),
                Rect::new(0, 0, 16, 4),
                Rect::new(1, 2, 17, 9),
                Rect::new(5, 3, 160, 60),
                Rect::new(17, 7, 129, 23),
                Rect::new(3, 0, 15, h as i32),
                Rect::new(100, 40, 7, 3),
                Rect::new(w as i32 - 1, h as i32 - 1, 1, 1),
                Rect::new(-3, -2, 25, 11),
                Rect::new(w as i32 - 5, h as i32 - 3, 20, 20),
                Rect::new(w as i32 + 5, 0, 10, 10),
            ];
            let mut scratch = RotateScratch::default();
            for o in Orientation::ALL {
                let (pw, ph) = o.screen_size(w as u32, h as u32);
                let (pw, ph) = (pw as usize, ph as usize);
                let stride = pw + pad;
                for invert in [false, true] {
                    let flip = if invert { 0xff } else { 0 };
                    for rect in rects {
                        let what = format!("({w}x{h}, pad={pad}) {o:?} invert={invert} {rect:?}");
                        let expected_changed = panel_rect(o, w, h, rect);
                        let mut out_rgba = vec![9u8; ph * stride * 4];
                        let changed =
                            color.copy_rgba_oriented(rect, o, &mut out_rgba, stride, &mut scratch, invert, false);
                        assert_eq!(changed, expected_changed, "{what}");
                        let mut out_gray = vec![9u8; ph * stride * 4];
                        let changed =
                            gray.copy_rgba_oriented(rect, o, &mut out_gray, stride, &mut scratch, invert, false);
                        assert_eq!(changed, expected_changed, "{what}");

                        let mut want_rgba = vec![9u8; ph * stride * 4];
                        let mut want_gray = vec![9u8; ph * stride * 4];
                        for y in 0..h {
                            for x in 0..w {
                                if !rect.contains(crate::geom::Point::new(x as i32, y as i32)) {
                                    continue;
                                }
                                let at = panel_index(o, w, h, stride, x, y) * 4;
                                let s = &rgba_pixels[(y * w + x) * 4..];
                                want_rgba[at..at + 4].copy_from_slice(&[s[0] ^ flip, s[1] ^ flip, s[2] ^ flip, 255]);
                                let g = gray_pixels[y * w + x] ^ flip;
                                want_gray[at..at + 4].copy_from_slice(&[g, g, g, 255]);
                            }
                        }
                        assert!(out_rgba == want_rgba, "rgba {what}");
                        assert!(out_gray == want_gray, "gray {what}");
                    }
                }
            }
        }
    }

    #[test]
    fn copy_gray_and_rgba_invert_exact_channels_and_keep_alpha_opaque() {
        let (w, h) = (19usize, 5usize); // exercises 16-byte chunks + tail remainder
        let gray_px: Vec<u8> = (0..w * h).map(|i| (i * 13 % 256) as u8).collect();
        let rgba_px: Vec<u8> =
            (0..w * h).flat_map(|i| [(i * 7 % 256) as u8, (i * 17 % 256) as u8, (i * 29 % 256) as u8, 255]).collect();
        let mut gray = Canvas::new(w as u32, h as u32);
        gray.set_gray(&gray_px);
        gray.set_dark(true);
        let mut color = Canvas::with_mode(w as u32, h as u32, ColorMode::Color32);
        color.set_rgba_opaque(&rgba_px);
        color.set_dark(true);

        // Full-bounds fast paths (stride == width).
        let mut g_full = vec![0u8; w * h];
        gray.copy_gray(gray.bounds(), &mut g_full, w, true);
        assert_eq!(g_full, gray_px.iter().map(|&v| v ^ 0xff).collect::<Vec<_>>());

        let mut c_full = vec![0u8; w * h * 4];
        color.copy_rgba(color.bounds(), &mut c_full, w, true);
        for (got, src) in c_full.as_chunks::<4>().0.iter().zip(rgba_px.as_chunks::<4>().0) {
            assert_eq!(*got, [src[0] ^ 0xff, src[1] ^ 0xff, src[2] ^ 0xff, 0xff]);
        }

        // Partial rect with padded stride, both canvas modes into both targets.
        let stride = w + 3;
        let rect = Rect::new(2, 1, 17, 3);
        let mut g_part = vec![0x77u8; stride * h];
        gray.copy_gray(rect, &mut g_part, stride, true);
        let mut c_to_g = vec![0x77u8; stride * h];
        color.copy_gray(rect, &mut c_to_g, stride, true);
        let mut g_to_c = vec![0x77u8; stride * h * 4];
        gray.copy_rgba(rect, &mut g_to_c, stride, true);
        let mut c_part = vec![0x77u8; stride * h * 4];
        color.copy_rgba(rect, &mut c_part, stride, true);

        for y in 0..h {
            for x in 0..stride {
                let inside = x < w && rect.contains(crate::geom::Point::new(x as i32, y as i32));
                let dst = y * stride + x;
                if inside {
                    let g = gray_px[y * w + x] ^ 0xff;
                    let src = &rgba_px[(y * w + x) * 4..(y * w + x) * 4 + 4];
                    assert_eq!(g_part[dst], g);
                    assert_eq!(c_to_g[dst], luma(src[0], src[1], src[2]) ^ 0xff);
                    assert_eq!(&g_to_c[dst * 4..dst * 4 + 4], &[g, g, g, 0xff]);
                    assert_eq!(&c_part[dst * 4..dst * 4 + 4], &[src[0] ^ 0xff, src[1] ^ 0xff, src[2] ^ 0xff, 0xff]);
                } else {
                    assert_eq!(g_part[dst], 0x77);
                    assert_eq!(c_to_g[dst], 0x77);
                    assert_eq!(&g_to_c[dst * 4..dst * 4 + 4], &[0x77; 4]);
                    assert_eq!(&c_part[dst * 4..dst * 4 + 4], &[0x77; 4]);
                }
            }
        }

        // copy_raw never flips even when canvas.is_dark() is true.
        let mut raw = vec![0u8; w * h * 4];
        color.copy_raw(color.bounds(), &mut raw);
        assert_eq!(raw, rgba_px);
    }

    #[test]
    #[ignore = "timing benchmark comparing naive vs tiled Color32 1272x1696 rotation"]
    fn bench_copy_rgba_rotated_color32_1272x1696() {
        // Landscape Color32 canvas (1696 × 1272) rotating onto a 1272 × 1696 portrait panel.
        let (w, h) = (1696usize, 1272usize);
        let page: Vec<u8> = (0..w * h).flat_map(|i| [(i as u8), (i >> 4) as u8, (i >> 8) as u8, 255]).collect();
        let mut c = Canvas::with_mode(w as u32, h as u32, ColorMode::Color32);
        c.set_rgba_opaque(&page);
        let mut dst_old = vec![0u8; w * h * 4];
        let mut dst_new = vec![0u8; w * h * 4];

        let naive = |src: &[u8], dst: &mut [u8]| {
            for x in 0..w {
                let row = (w - 1 - x) * h;
                for y in 0..h {
                    let s = (y * w + x) * 4;
                    let d = (row + y) * 4;
                    dst[d..d + 4].copy_from_slice(&src[s..s + 4]);
                }
            }
        };

        const ITERS: usize = 20;
        naive(c.raw(), &mut dst_old);
        let mut scratch = RotateScratch::default();
        c.copy_rgba_oriented(c.bounds(), Orientation::Landscape, &mut dst_new, h, &mut scratch, false, false);
        assert_eq!(dst_old, dst_new, "tiled rotation must match naive pixel-for-pixel");

        let t0 = std::time::Instant::now();
        for _ in 0..ITERS {
            naive(std::hint::black_box(c.raw()), std::hint::black_box(&mut dst_old));
        }
        let old_ms = t0.elapsed().as_secs_f64() * 1000.0 / ITERS as f64;

        let t1 = std::time::Instant::now();
        for _ in 0..ITERS {
            let dst = std::hint::black_box(&mut dst_new);
            std::hint::black_box(c.copy_rgba_oriented(
                c.bounds(),
                Orientation::Landscape,
                dst,
                h,
                &mut scratch,
                false,
                false,
            ));
        }
        let new_ms = t1.elapsed().as_secs_f64() * 1000.0 / ITERS as f64;

        println!(
            "Color32 1696x1272 rotation ({ITERS} iters): naive={old_ms:.2} ms, tiled={new_ms:.2} ms, speedup={:.2}x",
            old_ms / new_ms
        );
    }
}
