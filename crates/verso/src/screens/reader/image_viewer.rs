//! The image viewer: a book picture full screen, opened by holding it on a
//! page. A bar along the bottom zooms in steps (−, the zoom, +), turns the
//! picture a quarter, trims or restores its blank margins (only when it has
//! some) and closes. A tap elsewhere hides or shows the bar. A drag pans a
//! zoomed picture once the finger lifts, so the panel redraws it once, in
//! grays, rather than in black and white under the finger.
//!
//! Refreshes: a new view (open, zoom, turn, trim) and closing are `Clean`,
//! as pictures on pages are; a pan and the bar are `Ui`.
mod picture;

use crate::document::ViewerImage;
use crate::geom::{Point, Rect};
use crate::gfx::{HAlign, Icon};
use crate::platform::RefreshMode;
use crate::screens::EventCx;
use crate::ui::gesture::Gesture;
use crate::ui::theme::{FILL, INK, INK3, LINE, PAPER, Theme};
use crate::ui::widget::DrawCx;
use crate::ui::widgets::IconButton;
use picture::{Picture, ZOOMS};

/// The bar's height and its buttons' size.
const BAR_MM: f32 = 14.0;
const BUTTON_MM: f32 = 10.0;
/// The zoom label between − and +.
const LABEL_MM: f32 = 14.0;
/// The position box's longer side.
const BOX_MM: f32 = 14.0;

pub(super) struct ImageViewer {
    picture: Picture,
    screen: Rect,
    /// The bar (and the position box when zoomed) are shown.
    chrome: bool,
    bar: Rect,
    zoom_out: IconButton,
    zoom_in: IconButton,
    rotate: IconButton,
    trim: Option<IconButton>,
    close: IconButton,
    label: Rect,
    /// Where the touch on the picture started, for a tap or a pan.
    drag: Option<Point>,
}

impl ImageViewer {
    /// `image` on `screen`, trimmed when that helps, with the
    /// bar shown.
    pub fn new(image: ViewerImage, screen: Rect, t: &Theme) -> Self {
        let bar_h = t.mm(BAR_MM);
        let bar = Rect::new(screen.x, screen.bottom() - bar_h, screen.w, bar_h);
        // Above the bar even while it's hidden, so hiding it never moves
        // the picture and showing it never covers any.
        let picture = Picture::new(image, Rect { h: screen.h - bar_h, ..screen });
        let (size, gap) = (t.mm(BUTTON_MM), t.mm(2.0));
        let button = |icon, x| {
            let mut b = IconButton::new(icon);
            b.place(Rect::new(x, bar.center().y - size / 2, size, size));
            b
        };
        let left = screen.x + t.margin;
        let zoom_out = button(Icon::ZoomOut, left);
        let label = Rect::new(left + size, bar.y, t.mm(LABEL_MM), bar.h);
        let zoom_in = button(Icon::ZoomIn, label.right());
        let close = button(Icon::Close, screen.right() - t.margin - size);
        let trim = picture.can_trim().then(|| button(Icon::Crop, close.rect().x - gap - size));
        let rotate_x = trim.as_ref().map_or(close.rect().x, |b| b.rect().x) - gap - size;
        let rotate = button(Icon::Rotate, rotate_x);
        let mut viewer =
            Self { picture, screen, chrome: true, bar, zoom_out, zoom_in, rotate, trim, close, label, drag: None };
        viewer.enable();
        viewer
    }

    /// − and + stop at the ends of the zoom steps.
    fn enable(&mut self) {
        let zoom = self.picture.zoom();
        self.zoom_out.enabled = zoom > 0;
        self.zoom_in.enabled = zoom + 1 < ZOOMS.len();
    }

    fn buttons(&mut self) -> impl Iterator<Item = &mut IconButton> {
        [&mut self.zoom_out, &mut self.zoom_in, &mut self.rotate, &mut self.close].into_iter().chain(self.trim.as_mut())
    }

    fn pressed(&mut self) -> Vec<bool> {
        self.buttons().map(|b| b.is_pressed()).collect()
    }

    /// Handles a touch; true when the viewer closes.
    pub fn on_gesture(&mut self, g: &Gesture, cx: &mut EventCx) -> bool {
        if let Gesture::Down(p) = *g {
            self.drag = (!self.chrome || !self.bar.contains(p)).then_some(p);
        }
        if self.chrome {
            let before = self.pressed();
            let tapped = |b: &mut IconButton| b.on_gesture(g);
            let (out, zin, rotate, close) = (
                tapped(&mut self.zoom_out),
                tapped(&mut self.zoom_in),
                tapped(&mut self.rotate),
                tapped(&mut self.close),
            );
            let trim = self.trim.as_mut().is_some_and(tapped);
            if close {
                cx.refresh(self.screen, RefreshMode::Clean);
                return true;
            }
            let changed = match () {
                _ if out || zin => self.picture.step_zoom(zin),
                _ if rotate => {
                    self.picture.rotate();
                    true
                }
                _ if trim => {
                    self.picture.toggle_trim();
                    true
                }
                _ => false,
            };
            if changed {
                self.enable();
                cx.refresh(self.screen, RefreshMode::Clean);
            } else if self.pressed() != before {
                cx.redraw(); // pressed feedback
            }
        }
        let Some(start) = self.drag else { return false };
        match *g {
            Gesture::Tap(_) => {
                self.drag = None;
                self.chrome = !self.chrome;
                cx.redraw();
            }
            Gesture::Swipe { to: p, .. } | Gesture::Cancel(p) | Gesture::End(p) => {
                self.drag = None;
                let before = self.picture.view();
                self.picture.pan(p.x - start.x, p.y - start.y);
                if self.picture.view() != before {
                    cx.refresh(self.picture.view().dest, RefreshMode::Ui);
                }
            }
            _ => {}
        }
        false
    }

    #[cfg(test)]
    pub fn close_rect(&self) -> Rect {
        self.close.rect()
    }

    pub fn draw(&mut self, cx: &mut DrawCx) {
        self.picture.draw(cx.canvas);
        let t = cx.theme;
        cx.fill(self.bar, PAPER);
        if !self.chrome {
            return;
        }
        if let Some(visible) = self.picture.visible() {
            self.draw_position(cx, visible);
        }
        cx.fill(Rect { h: t.hairline, ..self.bar }, LINE);
        if let Some(trim) = &self.trim
            && self.picture.trimmed()
            && !trim.is_pressed()
        {
            // On: the margins are cut.
            cx.canvas.fill_rounded_rect(trim.rect(), t.radius, FILL);
        }
        for b in self.buttons() {
            b.draw(cx);
        }
        let zoom = ZOOMS[self.picture.zoom()];
        let label = if zoom == 1.0 { cx.l10n.t("image-fit").into_owned() } else { format!("{zoom}×") };
        cx.line(&label, t.button.gray(INK), self.label, HAlign::Center);
    }

    /// A small box in the top right corner: the whole picture, with the part
    /// on screen filled.
    fn draw_position(&self, cx: &mut DrawCx, [x, y, w, h]: [f32; 4]) {
        let t = cx.theme;
        let (sw, sh) = self.picture.shown_size();
        let longest = t.mm(BOX_MM) as f32;
        let scale = longest / sw.max(sh).max(1) as f32;
        let size = |v: i32| ((v as f32 * scale).round() as i32).max(t.mm(3.0));
        let (bw, bh) = (size(sw), size(sh));
        let outer = Rect::new(self.screen.right() - t.mm(3.0) - bw, self.screen.y + t.mm(3.0), bw, bh);
        let inner = Rect::new(
            outer.x + (x * bw as f32).round() as i32,
            outer.y + (y * bh as f32).round() as i32,
            ((w * bw as f32).round() as i32).max(2),
            ((h * bh as f32).round() as i32).max(2),
        );
        cx.fill(outer.inset(-t.border), PAPER);
        cx.fill(inner, INK3);
        cx.canvas.stroke_rounded_rect(outer, 0.0, t.border as f32, INK);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::ViewerPixels;
    use crate::platform::Update;

    const SCREEN: Rect = Rect::new(0, 0, 600, 800);

    /// A gray picture with wide blank margins around a black square.
    fn viewer(t: &Theme) -> ImageViewer {
        let mut p = vec![255u8; 400 * 300];
        for y in 100..200 {
            p[y * 400 + 100..y * 400 + 300].fill(0);
        }
        ImageViewer::new(ViewerImage { width: 400, height: 300, pixels: ViewerPixels::Gray8(p) }, SCREEN, t)
    }

    /// Plays `gestures` and returns whether one closed the viewer, the
    /// forced refreshes and whether a redraw was asked for.
    fn play(v: &mut ImageViewer, t: &Theme, gestures: &[Gesture]) -> (bool, Vec<Update>, bool) {
        let (mut forced, mut redraw, mut closed) = (vec![], false, false);
        let mut cx = EventCx {
            theme: t,
            screen: SCREEN,
            now: std::time::Instant::now(),
            battery: None,
            dark: false,
            toast: &mut None,
            forced: &mut forced,
            needs_redraw: &mut redraw,
            swipe: &mut None,
            l10n: crate::i18n::L10n::default(),
        };
        for g in gestures {
            closed |= v.on_gesture(g, &mut cx);
        }
        (closed, forced, redraw)
    }

    fn tap(p: Point) -> [Gesture; 2] {
        [Gesture::Down(p), Gesture::Tap(p)]
    }

    #[test]
    fn a_tap_on_the_picture_toggles_the_bar_and_buttons_act() {
        let t = Theme::for_dpi(167);
        let mut v = viewer(&t);
        assert!(v.chrome && v.picture.trimmed() && v.trim.is_some());
        // Off the bar: the bar goes, with no forced refresh, and comes back.
        assert_eq!(play(&mut v, &t, &tap(Point::new(300, 300))), (false, vec![], true));
        assert!(!v.chrome);
        // Where the bar was, a hidden bar's buttons don't act.
        let zoom_in = v.zoom_in.rect().center();
        play(&mut v, &t, &tap(zoom_in));
        assert!(v.chrome);
        assert_eq!(v.picture.zoom(), 0);
        // Its buttons change the view with a clean refresh; the bar stays.
        let clean = vec![Update { rect: SCREEN, mode: RefreshMode::Clean }];
        assert_eq!(play(&mut v, &t, &tap(zoom_in)), (false, clean.clone(), true));
        assert_eq!((v.picture.zoom(), v.zoom_out.enabled, v.chrome), (1, true, true));
        let (rotate, trim, close) = (v.rotate.rect(), v.trim.as_ref().unwrap().rect(), v.close.rect());
        play(&mut v, &t, &tap(rotate.center()));
        play(&mut v, &t, &tap(trim.center()));
        assert!(v.picture.rotated() && !v.picture.trimmed());
        assert_eq!(play(&mut v, &t, &tap(close.center())), (true, clean, true));
    }

    #[test]
    fn a_drag_pans_a_zoomed_picture_once_on_lift() {
        let t = Theme::for_dpi(167);
        let mut v = viewer(&t);
        let (from, to) = (Point::new(300, 300), Point::new(400, 300));
        let drag = [
            Gesture::Down(from),
            Gesture::Move(Point::new(350, 300)),
            Gesture::Swipe { dir: crate::ui::gesture::Direction::Right, from, to },
        ];
        // At Fit there is nothing to pan.
        assert_eq!(play(&mut v, &t, &drag), (false, vec![], false));
        v.picture.step_zoom(true);
        v.picture.step_zoom(true);
        let before = v.picture.view();
        // Moving alone changes nothing; the lift pans with a Ui refresh.
        play(&mut v, &t, &drag[..2]);
        assert_eq!(v.picture.view(), before);
        let (closed, forced, _) = play(&mut v, &t, &drag[2..]);
        let after = v.picture.view();
        assert!(!closed && after.crop.x < before.crop.x, "{before:?} → {after:?}");
        assert_eq!(forced, vec![Update { rect: after.dest, mode: RefreshMode::Ui }]);
        // A held drag pans when it lifts too.
        play(&mut v, &t, &[Gesture::Down(to), Gesture::LongPress(to), Gesture::Move(from), Gesture::End(from)]);
        assert_eq!(v.picture.view(), before);
        assert!(v.chrome, "a drag isn't a tap");
    }
}
