//! The rotation picker: four arrows around a glyph of the screen, one per
//! edge. Tapping an arrow makes that edge the top (`Orientation::with_top`).
//! The arrows are relative to the screen as seen, so they stay right however
//! the device is held; ▲ is the current orientation and shows selected.

use std::borrow::Cow;

use crate::geom::{Point, Rect};
use crate::gfx::Icon;
use crate::i18n::L10n;
use crate::platform::{Edge, Orientation, RefreshMode};
use crate::ui::gesture::Gesture;
use crate::ui::theme::{INK, INK_FILL, PAPER, Theme};
use crate::ui::widget::{DrawCx, Press, PressEvent};

/// The note beside the picker.
pub fn hint(l10n: L10n) -> Cow<'static, str> {
    l10n.t("rotation-tap-top")
}
/// The auto-rotate choice on devices with a motion sensor; an arrow tapped
/// while it's on turns it off.
pub fn auto(l10n: L10n) -> Cow<'static, str> {
    l10n.t("rotation-auto-rotate")
}

pub struct RotationPicker {
    pub orientation: Orientation,
    /// Three touch targets wide; ▲ and ▼ a target each, with the glyph
    /// between them (shorter than a target, which saves height on 6" screens).
    rect: Rect,
    presses: [Press; 4],
}

impl RotationPicker {
    pub fn new(orientation: Orientation) -> Self {
        Self { orientation, rect: Rect::default(), presses: [Press::default(); 4] }
    }

    /// The width and height.
    pub fn size(theme: &Theme) -> (i32, i32) {
        let c = theme.target;
        (3 * c, 2 * c + glyph_long(c))
    }

    /// Places the cross with its top-left corner at `at`.
    pub fn place(&mut self, at: Point, theme: &Theme) {
        let (w, h) = Self::size(theme);
        self.rect = Rect::new(at.x, at.y, w, h);
    }

    pub fn rect(&self) -> Rect {
        self.rect
    }

    /// The touch target of the arrow at `edge`.
    pub fn arrow_rect(&self, edge: Edge) -> Rect {
        let (r, c) = (self.rect, self.rect.w / 3);
        let (x, y) = match edge {
            Edge::Top => (c, 0),
            Edge::Right => (2 * c, (r.h - c) / 2),
            Edge::Bottom => (c, r.h - c),
            Edge::Left => (0, (r.h - c) / 2),
        };
        Rect::new(r.x + x, r.y + y, c, c)
    }

    /// The arrow under a finger, if any.
    pub fn pressed(&self) -> Option<Edge> {
        Edge::ALL.into_iter().zip(&self.presses).find(|(_, p)| p.is_down()).map(|(e, _)| e)
    }

    /// The orientation an arrow asks for when tapped (▲: the current one).
    pub fn on_gesture(&mut self, g: &Gesture) -> Option<Orientation> {
        let mut tapped = None;
        for (i, edge) in Edge::ALL.into_iter().enumerate() {
            let area = self.arrow_rect(edge);
            if matches!(self.presses[i].on_gesture(g, area), Some(PressEvent::Tap | PressEvent::LongPressEnd)) {
                tapped = Some(edge);
            }
        }
        tapped.map(|edge| self.orientation.with_top(edge))
    }

    pub fn draw(&self, cx: &mut DrawCx) {
        let t = cx.theme;
        for (edge, press) in Edge::ALL.into_iter().zip(&self.presses) {
            let cell = self.arrow_rect(edge);
            // ▲ is selected; a pressed arrow inverts, like buttons.
            let dark = (edge == Edge::Top) != press.is_down();
            let box_ = cell.inset_xy(t.mm(1.0), t.mm(1.0));
            let ink = if dark {
                cx.canvas.fill_rounded_rect(box_, t.radius, INK_FILL);
                PAPER
            } else {
                cx.canvas.stroke_rounded_rect(box_, t.radius, t.border as f32, INK);
                INK
            };
            if press.is_down() {
                cx.hint(cell, RefreshMode::Fast);
            }
            let icon = match edge {
                Edge::Top => Icon::ChevronUp,
                Edge::Right => Icon::ChevronRight,
                Edge::Bottom => Icon::ChevronDown,
                Edge::Left => Icon::ChevronLeft,
            };
            cx.icon(icon, cell, t.icon, ink);
        }
        self.draw_glyph(cx);
    }

    /// The screen as the reader sees it: its shape, with lines of text at the top.
    fn draw_glyph(&self, cx: &mut DrawCx) {
        let t = cx.theme;
        let long = glyph_long(self.rect.w / 3);
        let short = long * 7 / 10;
        let (w, h) = if self.orientation.is_landscape() { (long, short) } else { (short, long) };
        let r = Rect::centered(self.rect.center(), w, h);
        cx.canvas.stroke_rounded_rect(r, t.radius / 2.0, t.border as f32, INK);
        let (pad, line) = (t.mm(1.0).max(3), t.border.max(1));
        for i in 0..3 {
            let lw = if i == 2 { (r.w - 2 * pad) * 3 / 5 } else { r.w - 2 * pad };
            cx.fill(Rect::new(r.x + pad, r.y + pad + i * t.mm(1.0).max(3), lw, line), INK);
        }
    }
}

/// The glyph's long side, for arrow cells `c` wide.
fn glyph_long(c: i32) -> i32 {
    c / 2
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_arrow_turns_its_edge_to_the_top() {
        let t = Theme::for_dpi(167);
        let mut p = RotationPicker::new(Orientation::Portrait);
        p.place(Point::new(10, 20), &t);
        for (edge, to) in [
            (Edge::Top, Orientation::Portrait),
            (Edge::Left, Orientation::Landscape),
            (Edge::Right, Orientation::LandscapeFlipped),
            (Edge::Bottom, Orientation::PortraitFlipped),
        ] {
            let at = p.arrow_rect(edge).center();
            assert_eq!(p.on_gesture(&Gesture::Down(at)), None);
            assert_eq!(p.pressed(), Some(edge));
            assert_eq!(p.on_gesture(&Gesture::Tap(at)), Some(to));
            let r = p.arrow_rect(edge);
            assert!(r.w >= t.target && r.h >= t.target && p.rect().contains_rect(&r), "{edge:?}");
        }
        let (top, bottom) = (p.arrow_rect(Edge::Top), p.arrow_rect(Edge::Bottom));
        assert!(top.bottom() <= bottom.y, "▲ and ▼ don't overlap");
        // The glyph in the middle isn't an arrow.
        let mid = p.rect().center();
        p.on_gesture(&Gesture::Down(mid));
        assert_eq!(p.on_gesture(&Gesture::Tap(mid)), None);
    }
}
