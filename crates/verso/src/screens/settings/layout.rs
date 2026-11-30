//! How settings are laid out: the tabs' column placed top to bottom as it's
//! drawn, with measured notes, switch rows, and the tap-zone picture (also
//! used by setup and the Developer screen); and a page's sections, measured
//! and placed in one column, or two in landscape (`page`).
use crate::geom::Rect;
use crate::gfx::{HAlign, Icon, TextRenderer};
use crate::reader::Zone;
use crate::store::TapZones;
use crate::ui::theme::{INK, INK_FILL, INK2, PAPER, Theme};
use crate::ui::widget::DrawCx;
use crate::ui::widgets::{Button, Toggle};

use super::model::{Kind, Row, RowId, Section};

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
/// Between rows of a section on a page.
const ROW_GAP_MM: f32 = 3.0;
/// A switch's label line, level with its toggle.
const SWITCH_LINE_MM: f32 = 6.0;
/// Between a page's two columns in landscape.
const COLUMN_GAP_MM: f32 = 10.0;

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
    measure_note(cx.theme, cx.text, text, w)
}

fn measure_note(t: &Theme, text: &mut TextRenderer, note: &str, w: i32) -> i32 {
    text.measure(note, t.small.gray(INK2), Some(w as f32)).1.ceil() as i32
}

/// A button wide enough for the longest of `labels`, at most half of `w`.
pub(super) fn button_w(cx: &mut DrawCx, labels: &[&str], w: i32) -> i32 {
    measure_button(cx.theme, cx.text, labels, w)
}

fn measure_button(t: &Theme, text: &mut TextRenderer, labels: &[&str], w: i32) -> i32 {
    let widest = labels.iter().map(|l| text.width(l, t.button)).fold(0.0_f32, f32::max);
    (widest.ceil() as i32 + t.mm(8.0)).min(w / 2)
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

/// Where one row of a page went; the parts it doesn't have are empty.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Placed {
    /// The whole row.
    pub(super) rect: Rect,
    /// A choice's label above its segments, a switch's beside its toggle.
    pub(super) label: Rect,
    /// The segments, the switch's line (its toggle at the right end), the
    /// button, or the custom row.
    pub(super) control: Rect,
    pub(super) note: Rect,
}

pub(super) struct PageLayout {
    pub(super) labels: Vec<(&'static str, Rect)>,
    /// Every row of every section, in order.
    pub(super) rows: Vec<Placed>,
}

/// Places a page's `sections` in `area`: top to bottom, or in two columns
/// (landscape) of about equal height, the first sections on the left and
/// none split between them. `custom` measures a custom row at a width.
pub(super) fn page(
    t: &Theme,
    text: &mut TextRenderer,
    sections: &[Section],
    area: Rect,
    two_columns: bool,
    custom: &mut dyn FnMut(RowId, i32, &mut TextRenderer) -> i32,
) -> PageLayout {
    let mut out = PageLayout { labels: Vec::new(), rows: Vec::new() };
    if !two_columns {
        place_sections(t, text, sections, area, custom, &mut out);
        return out;
    }
    let w = (area.w - t.mm(COLUMN_GAP_MM)) / 2;
    let (left, right) = (Rect { w, ..area }, Rect { x: area.right() - w, w, ..area });
    let heights: Vec<i32> = sections
        .iter()
        .map(|s| place_section(t, text, s, (left.x, 0, w), custom, &mut PageLayout { labels: vec![], rows: vec![] }))
        .collect();
    let gap = t.mm(SECTION_GAP_MM);
    let run = |hs: &[i32]| hs.iter().sum::<i32>() + gap * (hs.len() as i32 - 1).max(0);
    // The fewest on the left that keeps the taller column lowest; a single
    // section stays on the left.
    let split =
        (1..sections.len()).min_by_key(|&k| run(&heights[..k]).max(run(&heights[k..]))).unwrap_or(sections.len());
    place_sections(t, text, &sections[..split], left, custom, &mut out);
    place_sections(t, text, &sections[split..], right, custom, &mut out);
    out
}

fn place_sections(
    t: &Theme,
    text: &mut TextRenderer,
    sections: &[Section],
    column: Rect,
    custom: &mut dyn FnMut(RowId, i32, &mut TextRenderer) -> i32,
    out: &mut PageLayout,
) {
    let mut y = column.y;
    for (i, section) in sections.iter().enumerate() {
        if i > 0 {
            y += t.mm(SECTION_GAP_MM);
        }
        y = place_section(t, text, section, (column.x, y, column.w), custom, out);
    }
}

/// Places a section from `(x, y)`, `w` wide; returns its bottom.
fn place_section(
    t: &Theme,
    text: &mut TextRenderer,
    section: &Section,
    (x, mut y, w): (i32, i32, i32),
    custom: &mut dyn FnMut(RowId, i32, &mut TextRenderer) -> i32,
    out: &mut PageLayout,
) -> i32 {
    if let Some(label) = section.label {
        out.labels.push((label, Rect::new(x, y, w, t.mm(LABEL_MM))));
        y += t.mm(LABEL_MM);
    }
    for (i, row) in section.rows.iter().enumerate() {
        if i > 0 {
            y += t.mm(ROW_GAP_MM);
        }
        let placed = place_row(t, text, row, (x, y, w), custom);
        y = placed.rect.bottom();
        out.rows.push(placed);
    }
    y
}

/// A row's parts, as `switch_row`, `note_beside` and `Column` place them on
/// the tabs.
fn place_row(
    t: &Theme,
    text: &mut TextRenderer,
    row: &Row,
    (x, y, w): (i32, i32, i32),
    custom: &mut dyn FnMut(RowId, i32, &mut TextRenderer) -> i32,
) -> Placed {
    // The note's height: the tallest of its texts at width `w`.
    let note_h = |text: &mut TextRenderer, w: i32| {
        row.note.iter().chain(&row.variants).map(|n| measure_note(t, text, n, w)).max().unwrap_or(0)
    };
    let control_h = t.mm(CONTROL_MM);
    let mut p = Placed::default();
    match &row.kind {
        Kind::Choice { .. } => {
            p.label = Rect::new(x, y, w, t.mm(LABEL_MM));
            p.control = Rect::new(x, p.label.bottom(), w, control_h);
            if row.note.is_some() {
                p.note = Rect::new(x, p.control.bottom() + t.mm(NOTE_GAP_MM), w, note_h(text, w));
            }
        }
        Kind::Switch { .. } => {
            let line = t.mm(SWITCH_LINE_MM);
            let label_w = w - Toggle::size(t).0 - t.mm(3.0);
            // The note starts just below the label, as under a one-line label.
            let top = if text.width(&row.label, t.body) <= label_w as f32 {
                p.label = Rect::new(x, y, label_w, line);
                y + line
            } else {
                let h = text.measure(&row.label, t.body, Some(label_w as f32)).1.ceil() as i32;
                p.label = Rect::new(x, y + t.mm(1.0), label_w, h);
                y + t.mm(1.5) + h
            };
            p.control = Rect::new(x, y, w, line);
            let h = if row.note.is_some() { note_h(text, w) } else { 0 };
            p.note = Rect::new(x, top, w, h);
        }
        Kind::Button { .. } => {
            if row.note.is_none() {
                p.control = Rect::new(x, y, w, control_h);
            } else {
                let button_w = measure_button(t, text, &[&row.label], w);
                let note_w = w - button_w - t.mm(3.0);
                if note_w >= t.mm(40.0) {
                    p.note = Rect::new(x, y, note_w, note_h(text, note_w));
                    p.control = Rect::new(x + w - button_w, y, button_w, control_h);
                } else {
                    p.note = Rect::new(x, y, w, note_h(text, w));
                    p.control = Rect::new(x, p.note.bottom() + t.mm(2.0), w, control_h);
                }
            }
        }
        Kind::Custom => p.control = Rect::new(x, y, w, custom(row.id, w, text)),
    }
    let bottom = [p.label, p.control, p.note].iter().map(Rect::bottom).max().unwrap_or(y);
    p.rect = Rect::new(x, y, w, bottom - y);
    p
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::widgets::ButtonKind;

    fn lay(t: &Theme, text: &mut TextRenderer, sections: &[Section], area: Rect, two: bool) -> PageLayout {
        page(t, text, sections, area, two, &mut |_, _, _| t.mm(10.0))
    }

    #[test]
    fn rows_never_overlap_and_notes_keep_room_for_their_tallest_variant() {
        let (t, mut text) = (Theme::for_dpi(167), TextRenderer::new());
        let long = "A note long enough to wrap over several lines on a 6 inch screen, \
                    so that the rows below it would move if it had only the room it needs now.";
        let wrapping = "A switch label long enough to need a second line beside its toggle";
        let sections = [
            Section::labelled(
                "Section",
                vec![
                    Row::choice("choice", "Choice", vec!["One", "Two"], Some(0)).note("Short.").variants([long]),
                    Row::switch("switch", wrapping, true).note(long),
                    Row::switch("plain", "Plain", false),
                ],
            ),
            Section::new(vec![
                Row::button("beside", "Button", ButtonKind::Secondary).note(long),
                Row::button("across", "Button", ButtonKind::Secondary),
                Row::custom("custom", "Custom"),
            ]),
        ];
        let area = Rect::new(33, 118, 534, 649);
        let layout = lay(&t, &mut text, &sections, area, false);
        assert_eq!(layout.labels, [("Section", Rect::new(33, 118, 534, t.mm(LABEL_MM)))]);
        assert!(layout.rows[0].rect.y >= layout.labels[0].1.bottom());
        for pair in layout.rows.windows(2) {
            assert!(pair[0].rect.bottom() + t.mm(ROW_GAP_MM) <= pair[1].rect.y, "{pair:?}");
        }
        for p in &layout.rows {
            for part in [p.label, p.control, p.note].into_iter().filter(|r| r.h > 0) {
                assert!(p.rect.contains_rect(&part), "{part:?} outside {:?}", p.rect);
            }
            assert!(p.control.intersect(&p.note).is_none() && p.label.intersect(&p.note).is_none(), "{p:?}");
        }
        let [choice, switch, plain, beside, across, custom] = layout.rows[..] else { panic!("six rows") };
        assert_eq!(choice.note.h, measure_note(&t, &mut text, long, choice.note.w));
        assert!(choice.note.h > measure_note(&t, &mut text, "Short.", choice.note.w));
        assert!(switch.label.h > t.mm(SWITCH_LINE_MM) && plain.rect.h == t.mm(SWITCH_LINE_MM));
        assert!(beside.note.right() < beside.control.x && beside.control.right() == area.right());
        assert_eq!(across.control.w, area.w);
        assert_eq!(custom.control.h, t.mm(10.0));
    }

    #[test]
    fn landscape_balances_two_columns_without_splitting_a_section() {
        let (t, mut text) = (Theme::for_dpi(167), TextRenderer::new());
        let area = Rect::new(33, 118, 734, 449);
        let section = |ids: &[RowId]| Section::new(ids.iter().map(|&id| Row::custom(id, "")).collect());
        let columns = |layout: &PageLayout| layout.rows.iter().map(|p| p.rect.x).collect::<Vec<_>>();
        let (left, right) = (area.x, area.right() - (area.w - t.mm(COLUMN_GAP_MM)) / 2);
        // A tall section alone on the left, three short ones on the right.
        let sections = [section(&["a", "b", "c", "d"]), section(&["e"]), section(&["f"]), section(&["g"])];
        let layout = lay(&t, &mut text, &sections, area, true);
        assert_eq!(columns(&layout), [left, left, left, left, right, right, right]);
        assert_eq!(layout.rows[4].rect.y, area.y);
        // Four alike: two each.
        let sections = [section(&["a"]), section(&["b"]), section(&["c"]), section(&["d"])];
        let layout = lay(&t, &mut text, &sections, area, true);
        assert_eq!(columns(&layout), [left, left, right, right]);
        // One section stays in the left column, as wide as with others.
        let layout = lay(&t, &mut text, &[section(&["a", "b"])], area, true);
        assert_eq!(columns(&layout), [left, left]);
        assert_eq!(layout.rows[0].rect.w, area.right() - right);
    }
}
