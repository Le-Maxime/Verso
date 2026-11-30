//! How the settings tabs and sheets are laid out: a column placed top to
//! bottom as it's drawn, with measured notes, switch rows, and the tap-zone
//! picture (also used by setup and the Developer screen).
use crate::geom::Rect;
use crate::gfx::{HAlign, Icon};
use crate::reader::Zone;
use crate::store::TapZones;
use crate::ui::theme::{INK, INK_FILL, INK2, PAPER, Theme};
use crate::ui::widget::DrawCx;
use crate::ui::widgets::{Button, Toggle};

// The vertical rhythm, in millimetres: a section is a label, a control and
// a gray note, and sections are a gap apart.
/// Tabs, choices and buttons.
pub(super) const CONTROL_MM: f32 = 8.0;
/// A section label's strip above its control.
pub(super) const LABEL_MM: f32 = 5.5;
/// From a control to its note.
pub(super) const NOTE_GAP_MM: f32 = 1.5;
/// Between sections.
pub(super) const SECTION_GAP_MM: f32 = 5.0;

/// A column laid out top to bottom as it's drawn. Notes are measured, so
/// sections never overlap however their text wraps on a narrower screen.
pub(super) struct Column {
    pub(super) x: i32,
    pub(super) w: i32,
    pub(super) y: i32,
}

impl Column {
    pub(super) fn new(area: Rect, y: i32) -> Self {
        Self { x: area.x, w: area.w, y }
    }

    /// The next `h` pixels of the column.
    pub(super) fn take(&mut self, h: i32) -> Rect {
        let rect = Rect::new(self.x, self.y, self.w, h);
        self.y += h;
        rect
    }

    pub(super) fn label(&mut self, cx: &mut DrawCx, text: &str) {
        let rect = self.take(cx.theme.mm(LABEL_MM));
        cx.section_label(text, rect);
    }

    pub(super) fn control(&mut self, t: &Theme) -> Rect {
        self.take(t.mm(CONTROL_MM))
    }

    /// A gray note under a control, with room for the tallest of
    /// `variants` (the notes of the control's other choices), so that
    /// choosing doesn't move what follows.
    pub(super) fn note(&mut self, cx: &mut DrawCx, text: &str, variants: &[&str]) {
        self.y += cx.theme.mm(NOTE_GAP_MM);
        let h = variants.iter().chain([&text]).map(|v| note_h(cx, v, self.w)).max().unwrap_or(0);
        let (rect, style) = (self.take(h), cx.theme.small.gray(INK2));
        cx.paragraph(text, style, rect, HAlign::Left);
    }

    pub(super) fn gap(&mut self, t: &Theme) {
        self.y += t.mm(SECTION_GAP_MM);
    }
}

/// The height of a gray note `w` wide.
pub(super) fn note_h(cx: &mut DrawCx, text: &str, w: i32) -> i32 {
    let style = cx.theme.small.gray(INK2);
    cx.text.measure(text, style, Some(w as f32)).1.ceil() as i32
}

/// A button wide enough for the longest of `labels`, at most half of `w`.
pub(super) fn button_w(cx: &mut DrawCx, labels: &[&str], w: i32) -> i32 {
    let t = cx.theme;
    let text = labels.iter().map(|l| cx.text.width(l, t.button)).fold(0.0_f32, f32::max);
    (text.ceil() as i32 + t.mm(8.0)).min(w / 2)
}

/// A gray note with `button` (`button_w` wide) on its right, `button_dy`
/// lower, or below it across the column where the note would be too narrow
/// beside it.
pub(super) fn note_beside(
    cx: &mut DrawCx,
    col: &mut Column,
    note: &str,
    button: &mut Button,
    button_w: i32,
    button_dy: i32,
) {
    let t = cx.theme;
    let style = t.small.gray(INK2);
    let note_w = col.w - button_w - t.mm(3.0);
    if note_w >= t.mm(40.0) {
        let h = note_h(cx, note, note_w);
        cx.paragraph(note, style, Rect::new(col.x, col.y, note_w, h), HAlign::Left);
        button.place(Rect::new(col.x + col.w - button_w, col.y + button_dy, button_w, t.mm(CONTROL_MM)), t);
        col.y += h.max(button_dy + t.mm(CONTROL_MM));
    } else {
        let h = note_h(cx, note, col.w);
        cx.paragraph(note, style, col.take(h), HAlign::Left);
        col.y += t.mm(2.0);
        button.place(col.control(t), t);
    }
    button.draw(cx);
}

/// A switch row in a column `w` wide from `x`: its label beside the toggle
/// (on two lines when it needs them) and a note below. Places the toggle;
/// returns the next row's top.
pub(in crate::screens) fn switch_row(
    cx: &mut DrawCx,
    toggle: &mut Toggle,
    (label, note): (&str, &str),
    x: i32,
    y: i32,
    w: i32,
) -> i32 {
    let t = cx.theme;
    let label_w = w - Toggle::size(t).0 - t.mm(3.0);
    // The note starts just below the label, as under a one-line label.
    let top = if cx.text.width(label, t.body) <= label_w as f32 {
        cx.line(label, t.body, Rect::new(x, y, label_w, t.mm(6.0)), HAlign::Left);
        y + t.mm(6.0)
    } else {
        let h = cx.text.measure(label, t.body, Some(label_w as f32)).1.ceil() as i32;
        cx.paragraph(label, t.body, Rect::new(x, y + t.mm(1.0), label_w, h), HAlign::Left);
        y + t.mm(1.5) + h
    };
    toggle.place(x + w, y + t.mm(3.0), t);
    toggle.draw(cx);
    let style = t.small.gray(INK2);
    let note_h = cx.text.measure(note, style, Some(w as f32)).1.ceil() as i32;
    cx.paragraph(note, style, Rect::new(x, top, w, note_h), HAlign::Left);
    top + note_h + t.mm(SECTION_GAP_MM)
}

/// A miniature page: the back zone shaded, the menu box outlined, and the
/// bookmark corner (`corner` pixels a side, when on) outlined with a ribbon.
/// `tried`, the zone last tapped on it (setup), is drawn black.
pub(in crate::screens) fn draw_zones(
    cx: &mut DrawCx,
    page: Rect,
    zones: TapZones,
    corner: Option<i32>,
    tried: Option<Zone>,
) {
    let t = cx.theme;
    // Zones inside the outline, so the shading keeps its rounded corners.
    let inner = page.inset(t.border);
    let back = zones.back(inner);
    let menu = TapZones::menu(page);
    let ink = |zone: Zone| if tried == Some(zone) { PAPER } else { INK };
    let page_fill = if tried == Some(Zone::Forward) { INK_FILL } else { PAPER };
    let back_fill = if tried == Some(Zone::Back) { INK_FILL } else { FILL_ZONE };
    cx.canvas.fill_rounded_rect(page, t.radius, page_fill);
    cx.canvas.fill_rounded_rect(back, t.radius - t.border as f32, back_fill);
    // Square off the shading's inner edge.
    let half = back.w / 2;
    cx.fill(if back.x == inner.x { back.split_right(half).0 } else { back.split_left(half).0 }, back_fill);
    let menu_fill = if tried == Some(Zone::Menu) { INK_FILL } else { PAPER };
    cx.canvas.fill_rounded_rect(menu, t.radius, menu_fill);
    cx.canvas.stroke_rounded_rect(menu, t.radius, t.hairline as f32, INK2);
    if let Some(size) = corner {
        let square = crate::reader::bookmark_corner(inner, size);
        let fill = if tried == Some(Zone::Bookmark) { INK_FILL } else { PAPER };
        cx.canvas.fill_rounded_rect(square, t.radius, fill);
        cx.canvas.stroke_rounded_rect(square, t.radius, t.hairline as f32, INK2);
        cx.icon(Icon::BookmarkFilled, square, size * 3 / 5, ink(Zone::Bookmark));
    }
    cx.canvas.stroke_rounded_rect(page, t.radius, t.border as f32, INK);
    // Labels sit below the menu box so they never overlap it.
    let band = Rect::new(page.x, menu.bottom(), page.w, page.bottom() - menu.bottom());
    let forward = if back.x == inner.x { inner.split_left(back.w).1 } else { inner.split_right(back.w).1 };
    cx.line("Back", t.caption.gray(ink(Zone::Back)), Rect { x: back.x, w: back.w, ..band }, HAlign::Center);
    cx.line("Next", t.caption.gray(ink(Zone::Forward)), Rect { x: forward.x, w: forward.w, ..band }, HAlign::Center);
    let menu_ink = if tried == Some(Zone::Menu) { PAPER } else { INK2 };
    cx.line("Menu", t.caption.gray(menu_ink), menu, HAlign::Center);
}
/// The shaded back zone in the tap-zone preview (an exact panel gray).
const FILL_ZONE: u8 = 0xdd;
