//! The image viewer's picture: a decoded book image with its blank margins
//! trimmed, turned 90° on demand, zoomed in discrete steps over the fitted
//! size and panned. Only the visible part is cropped and scaled to the
//! screen (never the whole zoomed picture), and the result is kept until the
//! view changes, so redrawing the scene for the bar costs a copy.
#![allow(dead_code)] // until the reader overlay uses it

use crate::document::{ViewerImage, ViewerPixels};
use crate::geom::Rect;
use crate::gfx::{Canvas, luma};
use crate::library::covers::{self, CoverImage};
use crate::ui::theme::PAPER;
use image::{GrayImage, RgbImage};

/// Zoom steps over the fitted size; the first is `Fit`.
pub(super) const ZOOMS: [f32; 5] = [1.0, 1.5, 2.0, 3.0, 4.0];
/// Pixels at least this light are paper when trimming.
const BLANK: u8 = 248;
/// Trim only when it removes this share of the width or the height.
const MIN_TRIM: f32 = 0.10;

pub(super) struct ImageViewer {
    image: CoverImage,
    /// The content with its blank margins cut, when they are worth cutting.
    trim: Option<Rect>,
    trimmed: bool,
    /// Turned 90° clockwise.
    rotated: bool,
    zoom: usize,
    /// The view's centre, in image pixels.
    center: (f32, f32),
    /// Where the picture is shown.
    area: Rect,
    /// The last scaled view and what it shows.
    view: Option<(View, CoverImage)>,
}

/// The part of the image on screen and where it goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct View {
    /// In image pixels, inside the shown bounds.
    pub crop: Rect,
    /// On screen, inside the area.
    pub dest: Rect,
    pub rotated: bool,
}

impl ImageViewer {
    /// The image shown in `area`, fitted and trimmed when that helps.
    pub fn new(image: ViewerImage, area: Rect) -> Self {
        let ViewerImage { width, height, pixels } = image;
        let image = match pixels {
            ViewerPixels::Gray8(p) => {
                CoverImage::Gray(GrayImage::from_raw(width, height, p).expect("sized gray image"))
            }
            ViewerPixels::Rgb8(p) => CoverImage::Rgb(RgbImage::from_raw(width, height, p).expect("sized RGB image")),
        };
        let trim = trim_bounds(&image);
        let mut viewer = Self {
            image,
            trim,
            trimmed: trim.is_some(),
            rotated: false,
            zoom: 0,
            center: (0.0, 0.0),
            area,
            view: None,
        };
        let b = viewer.bounds();
        viewer.center = (b.x as f32 + b.w as f32 / 2.0, b.y as f32 + b.h as f32 / 2.0);
        viewer
    }

    /// Whether the image has margins worth trimming (the bar's `Trim`).
    pub fn can_trim(&self) -> bool {
        self.trim.is_some()
    }

    pub fn trimmed(&self) -> bool {
        self.trimmed
    }

    pub fn rotated(&self) -> bool {
        self.rotated
    }

    pub fn zoom(&self) -> usize {
        self.zoom
    }

    /// The part of the image shown: trimmed, or all of it.
    pub fn bounds(&self) -> Rect {
        match self.trim {
            Some(t) if self.trimmed => t,
            _ => Rect::new(0, 0, self.image.width() as i32, self.image.height() as i32),
        }
    }

    pub fn set_area(&mut self, area: Rect) {
        self.area = area;
        self.clamp();
    }

    pub fn toggle_trim(&mut self) {
        if self.trim.is_some() {
            self.trimmed = !self.trimmed;
            self.clamp();
        }
    }

    pub fn rotate(&mut self) {
        self.rotated = !self.rotated;
        self.clamp();
    }

    /// One zoom step in (`true`) or out, around the view's centre. False
    /// when already at the end.
    pub fn step_zoom(&mut self, zoom_in: bool) -> bool {
        let next = if zoom_in { (self.zoom + 1).min(ZOOMS.len() - 1) } else { self.zoom.saturating_sub(1) };
        let changed = next != self.zoom;
        self.zoom = next;
        self.clamp();
        changed
    }

    /// Moves the picture with a finger drag of `dx`, `dy` screen pixels.
    pub fn pan(&mut self, dx: i32, dy: i32) {
        let s = self.scale();
        let (dx, dy) = (dx as f32 / s, dy as f32 / s);
        // Turned clockwise, screen right is image up and screen down is
        // image right.
        let (mx, my) = if self.rotated { (-dy, dx) } else { (-dx, -dy) };
        self.center.0 += mx;
        self.center.1 += my;
        self.clamp();
    }

    /// Screen pixels per image pixel.
    fn scale(&self) -> f32 {
        let (w, h) = self.shown_size();
        let fit = (self.area.w as f32 / w as f32).min(self.area.h as f32 / h as f32);
        fit * ZOOMS[self.zoom]
    }

    /// The bounds' size as shown, after turning.
    fn shown_size(&self) -> (i32, i32) {
        let b = self.bounds();
        if self.rotated { (b.h, b.w) } else { (b.w, b.h) }
    }

    /// The image pixels across and down that fit on screen, at most the
    /// bounds.
    fn extent(&self) -> (f32, f32) {
        let s = self.scale();
        let (w, h) = (self.area.w as f32 / s, self.area.h as f32 / s);
        let (ex, ey) = if self.rotated { (h, w) } else { (w, h) };
        let b = self.bounds();
        (ex.min(b.w as f32), ey.min(b.h as f32))
    }

    /// Keeps the view inside the bounds.
    fn clamp(&mut self) {
        let b = self.bounds();
        let (ex, ey) = self.extent();
        let fit = |c: f32, lo: i32, len: i32, ext: f32| {
            let (lo, hi) = (lo as f32 + ext / 2.0, (lo + len) as f32 - ext / 2.0);
            if lo >= hi { (lo + hi) / 2.0 } else { c.clamp(lo, hi) }
        };
        self.center = (fit(self.center.0, b.x, b.w, ex), fit(self.center.1, b.y, b.h, ey));
    }

    /// What is on screen now.
    pub fn view(&self) -> View {
        let b = self.bounds();
        let s = self.scale();
        let (w, h) = self.shown_size();
        let dw = ((w as f32 * s).round() as i32).clamp(1, self.area.w.max(1));
        let dh = ((h as f32 * s).round() as i32).clamp(1, self.area.h.max(1));
        let (sw, sh) = if self.rotated { (dh, dw) } else { (dw, dh) };
        let cw = ((sw as f32 / s).round() as i32).clamp(1, b.w);
        let ch = ((sh as f32 / s).round() as i32).clamp(1, b.h);
        let x = ((self.center.0 - cw as f32 / 2.0).round() as i32).clamp(b.x, b.right() - cw);
        let y = ((self.center.1 - ch as f32 / 2.0).round() as i32).clamp(b.y, b.bottom() - ch);
        let dest = Rect::new(self.area.x + (self.area.w - dw) / 2, self.area.y + (self.area.h - dh) / 2, dw, dh);
        View { crop: Rect::new(x, y, cw, ch), dest, rotated: self.rotated }
    }

    /// The shown part as fractions `[x, y, w, h]` of the whole picture as
    /// shown (after turning), for the position box; `None` when all of it
    /// is on screen.
    pub fn visible(&self) -> Option<[f32; 4]> {
        let (b, c) = (self.bounds(), self.view().crop);
        if c == b {
            return None;
        }
        let (fx, fw) = ((c.x - b.x) as f32 / b.w as f32, c.w as f32 / b.w as f32);
        let (fy, fh) = ((c.y - b.y) as f32 / b.h as f32, c.h as f32 / b.h as f32);
        // Turned clockwise, the image's bottom edge is the screen's left.
        Some(if self.rotated { [1.0 - fy - fh, fx, fh, fw] } else { [fx, fy, fw, fh] })
    }

    /// Paints the area with paper and the picture over it, in the panel's
    /// own polarity like book pictures.
    pub fn draw(&mut self, canvas: &mut Canvas) {
        canvas.fill_rect(self.area, PAPER);
        let view = self.view();
        if self.view.as_ref().is_none_or(|(v, _)| *v != view) {
            self.view = None; // free the old view before scaling the new one
            self.view = Some((view, self.render(view)));
        }
        if let Some((view, picture)) = &self.view {
            picture.blit(canvas, view.dest);
        }
    }

    /// The crop scaled to the destination and turned.
    fn render(&self, view: View) -> CoverImage {
        let (w, h) = (view.dest.w as u32, view.dest.h as u32);
        let (w, h) = if view.rotated { (h, w) } else { (w, h) };
        let c = view.crop;
        let whole = c == Rect::new(0, 0, self.image.width() as i32, self.image.height() as i32);
        let scaled = if whole {
            covers::resize(&self.image, w, h)
        } else {
            let (x, y, cw, ch) = (c.x as u32, c.y as u32, c.w as u32, c.h as u32);
            let part = match &self.image {
                CoverImage::Gray(i) => CoverImage::Gray(image::imageops::crop_imm(i, x, y, cw, ch).to_image()),
                CoverImage::Rgb(i) => CoverImage::Rgb(image::imageops::crop_imm(i, x, y, cw, ch).to_image()),
            };
            covers::resize(&part, w, h)
        };
        if view.rotated { scaled.rotate90() } else { scaled }
    }
}

/// The content box with a safety pad, when cutting the margins around it
/// removes at least `MIN_TRIM` of the width or height. Blank images keep
/// their margins.
fn trim_bounds(image: &CoverImage) -> Option<Rect> {
    let (w, h) = (image.width() as usize, image.height() as usize);
    // First and last inked column of each row.
    let rows: Vec<Option<(usize, usize)>> = match image {
        CoverImage::Gray(i) => i.as_raw().chunks_exact(w).map(|row| span(row, |&g| g < BLANK)).collect(),
        CoverImage::Rgb(i) => {
            let pixels = i.as_raw().as_chunks::<3>().0;
            pixels.chunks_exact(w).map(|row| span(row, |p| luma(p[0], p[1], p[2]) < BLANK)).collect()
        }
    };
    let top = rows.iter().position(Option::is_some)?;
    let bottom = rows.iter().rposition(Option::is_some)? + 1;
    let left = rows.iter().flatten().map(|s| s.0).min()?;
    let right = rows.iter().flatten().map(|s| s.1).max()? + 1;
    let pad = |len: usize| 4.max((len as f32 * 0.02).round() as usize);
    let (px, py) = (pad(right - left), pad(bottom - top));
    let (x0, x1) = (left.saturating_sub(px), (right + px).min(w));
    let (y0, y1) = (top.saturating_sub(py), (bottom + py).min(h));
    let worth = |kept: usize, len: usize| (len - kept) as f32 >= len as f32 * MIN_TRIM;
    (worth(x1 - x0, w) || worth(y1 - y0, h))
        .then(|| Rect::new(x0 as i32, y0 as i32, (x1 - x0) as i32, (y1 - y0) as i32))
}

/// The first and last positions in `row` that are `dark`.
fn span<T>(row: &[T], dark: impl Fn(&T) -> bool) -> Option<(usize, usize)> {
    Some((row.iter().position(&dark)?, row.iter().rposition(&dark)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gfx::ColorMode;

    const AREA: Rect = Rect::new(0, 0, 300, 400);

    /// A white `w × h` gray image with `ink` painted black.
    fn gray(w: u32, h: u32, ink: Rect) -> ViewerImage {
        let mut p = vec![255u8; (w * h) as usize];
        for y in ink.y..ink.bottom() {
            for x in ink.x..ink.right() {
                p[(y as u32 * w + x as u32) as usize] = 0;
            }
        }
        ViewerImage { width: w, height: h, pixels: ViewerPixels::Gray8(p) }
    }

    #[test]
    fn trims_only_meaningful_blank_margins() {
        let cases = [
            // A small diagram in wide margins: pad is max(4 px, 2%).
            ("padded", gray(200, 100, Rect::new(50, 20, 100, 60)), Some(Rect::new(46, 16, 108, 68))),
            // Margins thinner than 10% stay.
            ("tight", gray(200, 100, Rect::new(4, 3, 192, 94)), None),
            ("blank", gray(200, 100, Rect::default()), None),
        ];
        for (name, image, want) in cases {
            let viewer = ImageViewer::new(image, AREA);
            assert_eq!(viewer.trim, want, "{name}");
            assert_eq!((viewer.can_trim(), viewer.trimmed()), (want.is_some(), want.is_some()), "{name}");
        }
        // Color images trim by luma, so a light tint is paper.
        let mut rgb = vec![250u8; 200 * 100 * 3];
        rgb[(50 * 200 + 100) * 3] = 0;
        let viewer = ImageViewer::new(ViewerImage { width: 200, height: 100, pixels: ViewerPixels::Rgb8(rgb) }, AREA);
        assert_eq!(viewer.trim, Some(Rect::new(96, 46, 9, 9)));
    }

    #[test]
    fn trim_toggle_restores_full_bounds() {
        let mut viewer = ImageViewer::new(gray(200, 100, Rect::new(50, 20, 100, 60)), AREA);
        assert_eq!(viewer.view().crop, Rect::new(46, 16, 108, 68));
        viewer.toggle_trim();
        assert!(!viewer.trimmed());
        assert_eq!((viewer.bounds(), viewer.view().crop), (Rect::new(0, 0, 200, 100), Rect::new(0, 0, 200, 100)));
        viewer.toggle_trim();
        assert_eq!(viewer.view().crop, Rect::new(46, 16, 108, 68));
    }

    #[test]
    fn zooms_around_centre_and_clamps_pan() {
        for rotated in [false, true] {
            // A 300 × 300 square fills the 300-wide area at Fit either way.
            let mut viewer = ImageViewer::new(gray(300, 300, Rect::new(0, 0, 300, 300)), AREA);
            if rotated {
                viewer.rotate();
            }
            assert_eq!(viewer.view().crop, Rect::new(0, 0, 300, 300), "rotated {rotated}");
            assert_eq!(viewer.visible(), None);
            assert!(viewer.step_zoom(true) && viewer.step_zoom(true)); // 2×
            // The 300 × 400 screen shows 150 × 200 image pixels, turned or not.
            let want = if rotated { Rect::new(50, 75, 200, 150) } else { Rect::new(75, 50, 150, 200) };
            assert_eq!(viewer.view().crop, want, "centre kept, rotated {rotated}");
            assert_eq!(viewer.view().dest, AREA);
            // Dragging right and down by 20 screen px is 10 image px.
            viewer.pan(20, 20);
            let want = if rotated { Rect::new(40, 85, 200, 150) } else { Rect::new(65, 40, 150, 200) };
            assert_eq!(viewer.view().crop, want, "rotated {rotated}");
            // Far drags stop at the edge.
            viewer.pan(10_000, 10_000);
            let want = if rotated { Rect::new(0, 150, 200, 150) } else { Rect::new(0, 0, 150, 200) };
            assert_eq!(viewer.view().crop, want, "rotated {rotated}");
            // The position box sits at the screen's top-left corner either way.
            assert_eq!(viewer.visible(), Some([0.0, 0.0, 0.5, 2.0 / 3.0]), "rotated {rotated}");
            // Zooming out keeps the view inside the image.
            viewer.step_zoom(false);
            let want = if rotated { Rect::new(0, 100, 267, 200) } else { Rect::new(0, 0, 200, 267) };
            assert_eq!(viewer.view().crop, want, "rotated {rotated}");
        }
    }

    #[test]
    fn crop_stays_in_bounds_at_max_zoom() {
        for (w, h) in [(997u32, 13u32), (13, 997), (641, 479)] {
            for (rotated, untrim) in [(false, false), (true, false), (false, true), (true, true)] {
                let mut viewer = ImageViewer::new(gray(w, h, Rect::new(6, 2, 7, 9)), Rect::new(7, 11, 333, 451));
                if untrim {
                    viewer.toggle_trim();
                }
                if rotated {
                    viewer.rotate();
                }
                while viewer.step_zoom(true) {}
                for (dx, dy) in [(-9999, -9999), (9999, -9999), (9999, 9999), (-9999, 9999), (3, -5)] {
                    viewer.pan(dx, dy);
                    let (b, v) = (viewer.bounds(), viewer.view());
                    assert!(
                        !v.crop.is_empty() && b.contains_rect(&v.crop),
                        "{w}x{h} {rotated} {untrim}: {v:?} in {b:?}"
                    );
                    assert!(viewer.area.contains_rect(&v.dest), "{w}x{h} {rotated}: {v:?}");
                    let image = viewer.render(v);
                    assert_eq!((image.width() as i32, image.height() as i32), (v.dest.w, v.dest.h));
                }
            }
        }
    }

    #[test]
    fn draws_turned_in_panel_polarity() {
        // Black on the image's left half: turned clockwise, it is on top.
        for mode in [ColorMode::Gray8, ColorMode::Color32] {
            for dark in [false, true] {
                let mut canvas = Canvas::with_mode(300, 400, mode);
                canvas.set_dark(dark);
                canvas.fill(0x80);
                let mut viewer = ImageViewer::new(gray(40, 20, Rect::new(0, 0, 20, 20)), AREA);
                viewer.toggle_trim();
                viewer.rotate();
                viewer.draw(&mut canvas);
                // Fit: 20 × 40 turned shows at 10×, as 200 × 400 from x = 50.
                // The canvas stays light; the picture is stored pre-flipped
                // in dark mode so the panel shows it as it is.
                let (ink, white) = if dark { (0xff, 0x00) } else { (0x00, 0xff) };
                let at = |x: u32, y: u32| canvas.raw()[(y * 300 + x) as usize * canvas.bytes_per_pixel()];
                assert_eq!([at(5, 5), at(150, 100), at(150, 300)], [PAPER, ink, white], "{mode:?} dark {dark}");
            }
        }
    }
}
