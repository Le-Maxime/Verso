//! Typography and font picker, with the page left visible above them.
//!
//! `TextSheet` is a headerless 2-tab (`Text | Format`) bottom sheet sized to
//! the active tab and orientation, using Outlined (Round) pills. `FontList`
//! adds `← Font` (back to `TextSheet`) alongside `×` (close to the book) and
//! highlights the active font with an outlined pill; as a page (Settings →
//! Display → Interface → Interface font) it fills the screen under the page's top bar.
//!
//! The menus list every font Verso and the user installed, but only the
//! Kindle's own fonts named in `KINDLE_FONTS` and the Scripts download's
//! named in `SCRIPTS_FONTS` (`menu_fonts`): script fonts only over a book in
//! that script, and the chosen font always.
//! Every font still registers with crengine; this only shortens the list.
use crate::document::{Alignment, FontFace, Paragraphs, Steps, Typography};
use crate::geom::{Point, Rect};
use crate::gfx::{HAlign, Icon};
use crate::platform::RefreshMode;
use crate::ui::gesture::{Direction, Gesture};
use crate::ui::theme::{INK, INK_FILL, INK2, LINE, PAPER, Theme};
use crate::ui::widget::{DrawCx, Press, PressEvent};
use crate::ui::widgets::list::two_lines;
use crate::ui::widgets::{IconButton, List, ListEvent, Pager, Row, Segmented, Sheet, SideLabel, Step, Stepper, Toggle};
use crate::update::file_size;
use std::path::Path;
use std::time::Instant;
use unicode_script::Script;
use verso_update::check::Module;

pub enum TextEvent {
    Close,
    Fonts,
    Changed,
}

const TAB_TEXT: usize = 0;
const TAB_FORMAT: usize = 1;
/// Width below which 2-up steppers tighten side caps to 9.2 mm (6" portrait).
const NARROW_MAX_MM: f32 = 100.0;
/// The paragraph choices: label, `paragraphs` and `spaced_indent`.
const PARAGRAPHS: [(&str, Paragraphs, bool); 4] = [
    ("Book", Paragraphs::Book, false),
    ("Indent", Paragraphs::Indented, false),
    ("Spaced", Paragraphs::Spaced, false),
    ("Both", Paragraphs::Spaced, true),
];

/// A number stepped through a range: size, weight, contrast and spacing.
struct Number {
    #[cfg_attr(not(test), allow(dead_code))]
    label: &'static str,
    stepper: Stepper,
    steps: Steps,
    get: fn(&Typography) -> i32,
    set: fn(&mut Typography, i32),
    show: fn(i32) -> String,
}
impl Number {
    fn sync(&mut self, t: &Typography) {
        let v = (self.get)(t);
        self.stepper.value = (self.show)(v);
        self.stepper.can_less = v > self.steps.min;
        self.stepper.can_more = v < self.steps.max;
    }
    fn step(&mut self, step: Step, t: &mut Typography) {
        (self.set)(t, self.steps.next((self.get)(t), step == Step::More));
        self.sync(t);
    }
}

/// A 2-up toggle row cell where tapping anywhere in the cell flips the toggle.
struct ToggleCell {
    label: &'static str,
    cell: Rect,
    toggle: Toggle,
    press: Press,
}
impl ToggleCell {
    fn new(label: &'static str, on: bool, cell: Rect, t: &Theme) -> Self {
        let mut toggle = Toggle::new(on);
        toggle.place(cell.right(), cell.center().y, t);
        Self { label, cell, toggle, press: Press::default() }
    }
    fn on_gesture(&mut self, g: &Gesture) -> Option<bool> {
        if matches!(self.press.on_gesture(g, self.cell), Some(PressEvent::Tap | PressEvent::LongPressEnd)) {
            self.toggle.on = !self.toggle.on;
            return Some(self.toggle.on);
        }
        None
    }
    fn draw(&self, cx: &mut DrawCx) {
        let t = cx.theme;
        let label_w = (self.toggle.rect().x - self.cell.x - t.mm(1.2)).max(0);
        let label_rect = Rect::new(self.cell.x, self.cell.y, label_w, self.cell.h);
        let style = if cx.text.width(self.label, t.body) <= label_w as f32 { t.body } else { t.small };
        cx.line(self.label, style, label_rect, HAlign::Left);
        self.toggle.draw(cx);
    }
}

pub struct TextSheet {
    tab: usize,
    wide: bool,
    /// Embedded in Settings → Reading → Text: no `×` button and tapping above
    /// the sheet doesn't dismiss it.
    embedded: bool,
    /// Per-tab headerless bottom panel, sized to that tab's height.
    sheets: [Sheet; 2],
    tabs_rects: [Rect; 2],
    close_rects: [Rect; 2],
    tabs: Segmented,
    close: IconButton,
    /// Uppercase `t.section` captions: `(tab, rect, text)`.
    captions: Vec<(usize, Rect, &'static str)>,
    /// Inline row labels: `(tab, rect, text)`.
    inline_labels: Vec<(usize, Rect, &'static str)>,
    font_rect: Rect,
    font_press: Press,
    /// `(tab, stepper)`.
    numbers: Vec<(usize, Number)>,
    toggle_divider: Rect,
    hyphenate: ToggleCell,
    book_styles: ToggleCell,
    alignment: Segmented,
    paragraphs: Segmented,
    margins_divider: Rect,
    book_margins: ToggleCell,
}
impl TextSheet {
    pub fn new(t: &Theme, screen: Rect, typography: &Typography) -> Self {
        Self::build(t, screen, typography, false)
    }

    /// Embedded in Settings → Reading → Text: no close button, and tapping
    /// above the controls stays on the screen.
    pub fn embedded(t: &Theme, screen: Rect, typography: &Typography) -> Self {
        Self::build(t, screen, typography, true)
    }

    fn build(t: &Theme, screen: Rect, typography: &Typography, embedded: bool) -> Self {
        let wide = screen.w > screen.h;
        let narrow = screen.w < t.mm(NARROW_MAX_MM);
        let m = t.margin;
        let cw = screen.w - 2 * m;
        let top_pad = t.mm(if wide { 1.5 } else { 2.0 });
        let bottom_pad = t.mm(if wide { 2.5 } else { 3.0 });
        let head_h = t.button_h;
        let head_gap = t.mm(if wide { 1.2 } else { 1.6 });
        let body_gap = t.mm(if wide { 1.2 } else { 1.6 });
        let caption_h = (t.section.size * 1.2).ceil() as i32;
        let caption_gap = t.mm(0.7);
        let ctl_h = t.button_h;
        let field_h = caption_h + caption_gap + ctl_h;
        let toggle_h = t.target.max(t.mm(9.5));
        let div_gap = t.mm(if wide { 0.6 } else { 0.8 });
        let col_gap2 = t.mm(3.2);
        let col_gap3 = t.mm(2.8);
        let side_w = t.mm(if narrow { 9.2 } else { 9.5 }).max(t.target);

        let text_h = if wide {
            top_pad
                + head_h
                + head_gap
                + field_h
                + body_gap
                + field_h
                + body_gap
                + t.hairline
                + div_gap
                + toggle_h
                + bottom_pad
        } else {
            top_pad
                + head_h
                + head_gap
                + ctl_h
                + body_gap
                + field_h
                + body_gap
                + field_h
                + body_gap
                + t.hairline
                + div_gap
                + toggle_h
                + bottom_pad
        };
        let margins_h = body_gap + t.hairline + div_gap + toggle_h;
        let format_h = if wide {
            top_pad + head_h + head_gap + field_h + body_gap + ctl_h + margins_h + bottom_pad
        } else {
            top_pad + head_h + head_gap + ctl_h + body_gap + field_h + body_gap + field_h + margins_h + bottom_pad
        };

        let panel_text = screen.split_bottom(text_h).0;
        let panel_format = screen.split_bottom(format_h).0;
        let sheets = [Sheet::panel(panel_text, screen), Sheet::panel(panel_format, screen)];

        let header_row = |panel: Rect| {
            let y = panel.y + top_pad;
            let close = Rect::new(screen.right() - m - t.target, y + (head_h - t.target) / 2, t.target, t.target);
            let tabs_w = (close.x - m - t.mm(3.0)).min(t.mm(60.0));
            let tabs = Rect::new(m, y, tabs_w, head_h);
            (tabs, close)
        };
        let (tabs_text, close_text) = header_row(panel_text);
        let (tabs_format, close_format) = header_row(panel_format);
        let tabs_rects = [tabs_text, tabs_format];
        let close_rects = [close_text, close_format];

        let mut tabs = Segmented::texts(&["Text", "Format"], TAB_TEXT);
        tabs.place(tabs_rects[TAB_TEXT]);
        let mut close = IconButton::new(Icon::Close);
        close.round = true;
        close.place(close_rects[TAB_TEXT]);

        let mut captions = Vec::new();
        let mut inline_labels = Vec::new();

        // Tab 1 (Text): Frequency-first layout.
        let mut y = panel_text.y + top_pad + head_h + head_gap;
        let (font_rect, size_rect, weight_rect) = if wide {
            let cols = Rect::new(m, y, cw, field_h).columns(3, col_gap3);
            let [c0, c1, c2] = [cols[0], cols[1], cols[2]];
            captions.push((TAB_TEXT, Rect::new(c0.x, y, c0.w, caption_h), "FONT"));
            captions.push((TAB_TEXT, Rect::new(c1.x, y, c1.w, caption_h), "SIZE"));
            captions.push((TAB_TEXT, Rect::new(c2.x, y, c2.w, caption_h), "WEIGHT"));
            let cy = y + caption_h + caption_gap;
            y += field_h + body_gap;
            (Rect::new(c0.x, cy, c0.w, ctl_h), Rect::new(c1.x, cy, c1.w, ctl_h), Rect::new(c2.x, cy, c2.w, ctl_h))
        } else {
            let font_rect = Rect::new(m, y, cw, ctl_h);
            y = font_rect.bottom() + body_gap;
            let cols = Rect::new(m, y, cw, field_h).columns(2, col_gap2);
            let [c0, c1] = [cols[0], cols[1]];
            captions.push((TAB_TEXT, Rect::new(c0.x, y, c0.w, caption_h), "SIZE"));
            captions.push((TAB_TEXT, Rect::new(c1.x, y, c1.w, caption_h), "WEIGHT"));
            let cy = y + caption_h + caption_gap;
            y += field_h + body_gap;
            (font_rect, Rect::new(c0.x, cy, c0.w, ctl_h), Rect::new(c1.x, cy, c1.w, ctl_h))
        };

        let cols = Rect::new(m, y, cw, field_h).columns(2, col_gap2);
        let [c0, c1] = [cols[0], cols[1]];
        captions.push((TAB_TEXT, Rect::new(c0.x, y, c0.w, caption_h), "LINE SPACING"));
        captions.push((TAB_TEXT, Rect::new(c1.x, y, c1.w, caption_h), "CONTRAST"));
        let cy = y + caption_h + caption_gap;
        let line_spacing_rect = Rect::new(c0.x, cy, c0.w, ctl_h);
        let contrast_rect = Rect::new(c1.x, cy, c1.w, ctl_h);
        y += field_h + body_gap;

        let toggle_divider = Rect::new(m, y, cw, t.hairline);
        y = toggle_divider.bottom() + div_gap;
        let tcols = Rect::new(m, y, cw, toggle_h).columns(2, col_gap2);
        let hyphenate = ToggleCell::new("Hyphenation", typography.hyphenate, tcols[0], t);
        let book_styles = ToggleCell::new("Book styles", typography.book_styles, tcols[1], t);

        // Tab 2 (Format).
        let mut y = panel_format.y + top_pad + head_h + head_gap;
        let (word_spacing_rect, alignment_rect, paragraphs_rect) = if wide {
            let gap = t.mm(3.0);
            let ws_w = ((cw - gap) as f32 / 2.45).round() as i32;
            let align_w = cw - gap - ws_w;
            let ax = m + ws_w + gap;
            captions.push((TAB_FORMAT, Rect::new(m, y, ws_w, caption_h), "WORD SPACING"));
            captions.push((TAB_FORMAT, Rect::new(ax, y, align_w, caption_h), "ALIGNMENT"));
            let cy = y + caption_h + caption_gap;
            let ws_rect = Rect::new(m, cy, ws_w, ctl_h);
            let align_rect = Rect::new(ax, cy, align_w, ctl_h);
            y += field_h + body_gap;
            let label_w = t.mm(23.0);
            inline_labels.push((TAB_FORMAT, Rect::new(m, y, label_w, ctl_h), "Paragraphs"));
            let para_x = m + label_w + gap;
            let para_rect = Rect::new(para_x, y, screen.right() - m - para_x, ctl_h);
            (ws_rect, align_rect, para_rect)
        } else {
            let gap = t.mm(3.0);
            let ctl_w = (cw - t.mm(26.0)).min(t.mm(62.0));
            let ws_rect = Rect::new(screen.right() - m - ctl_w, y, ctl_w, ctl_h);
            inline_labels.push((TAB_FORMAT, Rect::new(m, y, ws_rect.x - m - gap, ctl_h), "Word spacing"));
            y += ctl_h + body_gap;
            captions.push((TAB_FORMAT, Rect::new(m, y, cw, caption_h), "ALIGNMENT"));
            let align_rect = Rect::new(m, y + caption_h + caption_gap, cw, ctl_h);
            y += field_h + body_gap;
            captions.push((TAB_FORMAT, Rect::new(m, y, cw, caption_h), "PARAGRAPHS"));
            let para_rect = Rect::new(m, y + caption_h + caption_gap, cw, ctl_h);
            (ws_rect, align_rect, para_rect)
        };
        let margins_divider = Rect::new(m, paragraphs_rect.bottom() + body_gap, cw, t.hairline);
        let margins_cell = Rect::new(m, margins_divider.bottom() + div_gap, cw, toggle_h);
        let book_margins = ToggleCell::new("Book margins", typography.book_margins, margins_cell, t);

        let sign = |text: &str| SideLabel { text: text.into(), style: t.heading };
        let number = |tab: usize,
                      label: &'static str,
                      rect: Rect,
                      steps: Steps,
                      get: fn(&Typography) -> i32,
                      set: fn(&mut Typography, i32),
                      show: fn(i32) -> String| {
            let mut stepper = Stepper::new(sign("−"), sign("+"), "");
            stepper.place(rect, side_w);
            let mut n = Number { label, stepper, steps, get, set, show };
            n.sync(typography);
            (tab, n)
        };
        let numbers = vec![
            number(
                TAB_TEXT,
                "Size",
                size_rect,
                Typography::SIZE,
                |t| t.size_pt.round() as i32,
                |t, v| t.size_pt = v as f32,
                |v| format!("{v} pt"),
            ),
            number(
                TAB_TEXT,
                "Weight",
                weight_rect,
                Typography::WEIGHT,
                |t| t.weight,
                |t, v| t.weight = v,
                |v| v.to_string(),
            ),
            number(
                TAB_TEXT,
                "Line spacing",
                line_spacing_rect,
                Typography::LINE_SPACING,
                |t| t.line_spacing,
                |t, v| t.line_spacing = v,
                |v| format!("{v}%"),
            ),
            number(
                TAB_TEXT,
                "Contrast",
                contrast_rect,
                Typography::CONTRAST,
                |t| t.contrast,
                |t, v| t.contrast = v,
                |v| match v {
                    0 => "0".into(),
                    v if v < 0 => format!("−{}", -v),
                    v => format!("+{v}"),
                },
            ),
            number(
                TAB_FORMAT,
                "Word spacing",
                word_spacing_rect,
                Typography::WORD_SPACING,
                |t| t.word_spacing,
                |t, v| t.word_spacing = v,
                |v| format!("{v}%"),
            ),
        ];

        let selected = Alignment::ALL.iter().position(|&a| a == typography.alignment).unwrap_or(0);
        let mut alignment = Segmented::texts(&["Book", "Left", "Justify"], selected);
        alignment.place(alignment_rect);
        let choice = (typography.paragraphs, typography.spaced_indent && typography.paragraphs == Paragraphs::Spaced);
        let selected = PARAGRAPHS.iter().position(|&(_, p, indent)| (p, indent) == choice).unwrap_or(0);
        let mut paragraphs = Segmented::texts(&PARAGRAPHS.map(|(label, ..)| label), selected);
        paragraphs.place(paragraphs_rect);

        Self {
            tab: TAB_TEXT,
            wide,
            embedded,
            sheets,
            tabs_rects,
            close_rects,
            tabs,
            close,
            captions,
            inline_labels,
            font_rect,
            font_press: Press::default(),
            numbers,
            toggle_divider,
            hyphenate,
            book_styles,
            alignment,
            paragraphs,
            margins_divider,
            book_margins,
        }
    }

    /// Top edge of the active tab's panel, so an enclosing screen knows the
    /// space above it.
    pub fn top(&self) -> i32 {
        self.sheets[self.tab].rect().y
    }

    /// Brings the controls in line with `typography` (e.g. after a background
    /// settings change or failed save).
    pub fn sync(&mut self, typography: &Typography) {
        for (_, n) in &mut self.numbers {
            n.sync(typography);
        }
        self.hyphenate.toggle.on = typography.hyphenate;
        self.book_styles.toggle.on = typography.book_styles;
        self.book_margins.toggle.on = typography.book_margins;
        self.alignment.selected = Alignment::ALL.iter().position(|&a| a == typography.alignment).unwrap_or(0);
        let choice = (typography.paragraphs, typography.spaced_indent && typography.paragraphs == Paragraphs::Spaced);
        self.paragraphs.selected = PARAGRAPHS.iter().position(|&(_, p, indent)| (p, indent) == choice).unwrap_or(0);
    }

    fn set_tab(&mut self, tab: usize) {
        if self.tab == tab {
            return;
        }
        self.tab = tab;
        self.tabs.selected = tab;
        self.tabs.place(self.tabs_rects[tab]);
        self.close.place(self.close_rects[tab]);
        self.font_press = Press::default();
        self.hyphenate.press = Press::default();
        self.book_styles.press = Press::default();
        self.book_margins.press = Press::default();
        let cancel = Gesture::Cancel(Point::default());
        for (_, n) in &mut self.numbers {
            n.stepper.on_gesture(&cancel);
        }
    }

    pub fn deadline(&self) -> Option<Instant> {
        self.numbers.iter().filter(|(tab, _)| *tab == self.tab).filter_map(|(_, n)| n.stepper.deadline()).min()
    }

    pub fn on_tick(&mut self, now: Instant, t: &mut Typography) -> bool {
        let mut stepped = false;
        for (tab, n) in &mut self.numbers {
            if *tab == self.tab
                && let Some(step) = n.stepper.on_tick(now)
            {
                n.step(step, t);
                stepped = true;
            }
        }
        stepped
    }

    #[allow(clippy::type_complexity)]
    pub fn visual_state(&self) -> (usize, bool, bool, Vec<Option<Step>>) {
        (
            self.tab,
            self.close.is_pressed(),
            self.font_press.is_down(),
            self.numbers.iter().map(|(_, n)| n.stepper.pressed()).collect(),
        )
    }

    pub fn on_gesture(&mut self, g: &Gesture, t: &mut Typography) -> Option<TextEvent> {
        if !self.embedded && (self.sheets[self.tab].on_gesture(g) || self.close.on_gesture(g)) {
            return Some(TextEvent::Close);
        }
        if let Gesture::Swipe { dir, from, .. } = *g
            && self.sheets[self.tab].rect().contains(from)
        {
            match dir {
                Direction::Left if self.tab == TAB_TEXT => {
                    self.set_tab(TAB_FORMAT);
                    return None;
                }
                Direction::Right if self.tab == TAB_FORMAT => {
                    self.set_tab(TAB_TEXT);
                    return None;
                }
                _ => {}
            }
        }
        if let Some(tab) = self.tabs.on_gesture(g) {
            self.set_tab(tab);
            return None;
        }
        let tab = self.tab;
        if tab == TAB_TEXT
            && matches!(self.font_press.on_gesture(g, self.font_rect), Some(PressEvent::Tap | PressEvent::LongPressEnd))
        {
            return Some(TextEvent::Fonts);
        }
        let before = t.clone();
        for (p, n) in &mut self.numbers {
            if *p == tab
                && let Some(step) = n.stepper.on_gesture(g)
            {
                n.step(step, t);
            }
        }
        if tab == TAB_TEXT {
            if let Some(on) = self.hyphenate.on_gesture(g) {
                t.hyphenate = on;
            }
            if let Some(on) = self.book_styles.on_gesture(g) {
                t.book_styles = on;
            }
        } else {
            if let Some(i) = self.alignment.on_gesture(g) {
                t.alignment = Alignment::ALL[i];
            }
            if let Some(i) = self.paragraphs.on_gesture(g) {
                (_, t.paragraphs, t.spaced_indent) = PARAGRAPHS[i];
            }
            if let Some(on) = self.book_margins.on_gesture(g) {
                t.book_margins = on;
            }
        }
        (before != *t).then_some(TextEvent::Changed)
    }

    fn draw_font(&self, cx: &mut DrawCx, font_name: &str) {
        let t = cx.theme;
        let r = self.font_rect;
        let radius = r.h as f32 / 2.0;
        let pressed = self.font_press.is_down();
        let (fg, chev_fg) = if pressed {
            cx.canvas.fill_rounded_rect(r, radius, INK_FILL);
            cx.hint(r, RefreshMode::Fast);
            (PAPER, PAPER)
        } else {
            cx.canvas.fill_rounded_rect(r, radius, PAPER);
            cx.canvas.stroke_rounded_rect(r, radius, t.border as f32, INK);
            (INK, INK2)
        };
        let pad_l = t.mm(if self.wide { 3.0 } else { 3.4 });
        let pad_r = t.mm(if self.wide { 2.4 } else { 2.8 });
        let icon_gap = t.mm(1.2);
        let chev = Rect::new(r.right() - pad_r - t.icon_small, r.y, t.icon_small, r.h);
        cx.icon(Icon::ChevronRight, chev, t.icon_small, chev_fg);
        if self.wide {
            let val_rect = Rect::new(r.x + pad_l, r.y, (chev.x - icon_gap - (r.x + pad_l)).max(0), r.h);
            cx.line(font_name, t.button.gray(fg), val_rect, HAlign::Left);
        } else {
            let label_w = cx.text.width("Font", t.body).ceil() as i32;
            let label_rect = Rect::new(r.x + pad_l, r.y, label_w + 2, r.h);
            cx.line("Font", t.body.gray(fg), label_rect, HAlign::Left);
            let val_x = label_rect.right() + t.mm(2.0);
            let val_rect = Rect::new(val_x, r.y, (chev.x - icon_gap - val_x).max(0), r.h);
            cx.line(font_name, t.button.gray(fg), val_rect, HAlign::Right);
        }
    }

    pub fn draw(&mut self, cx: &mut DrawCx, t: &Typography) {
        let tab = self.tab;
        self.sheets[tab].draw(cx);
        self.tabs.draw(cx);
        if !self.embedded {
            self.close.draw(cx);
        }
        let theme = cx.theme;
        for (_, r, label) in self.captions.iter().filter(|c| c.0 == tab) {
            cx.line(label, theme.section, *r, HAlign::Left);
        }
        for (_, r, label) in self.inline_labels.iter().filter(|l| l.0 == tab) {
            cx.line(label, theme.body, *r, HAlign::Left);
        }
        if tab == TAB_TEXT {
            self.draw_font(cx, &t.font);
        }
        for (_, n) in self.numbers.iter().filter(|(p, _)| *p == tab) {
            n.stepper.draw(cx);
        }
        if tab == TAB_TEXT {
            cx.fill(self.toggle_divider, LINE);
            self.hyphenate.draw(cx);
            self.book_styles.draw(cx);
        } else {
            self.alignment.draw(cx);
            self.paragraphs.draw(cx);
            cx.fill(self.margins_divider, LINE);
            self.book_margins.draw(cx);
        }
    }

    #[cfg(test)]
    pub(crate) fn sheet_rect(&self) -> Rect {
        self.sheets[self.tab].rect()
    }

    #[cfg(test)]
    pub(crate) fn active_tab(&self) -> usize {
        self.tab
    }

    #[cfg(test)]
    pub(crate) fn tab_rect(&self, tab: usize) -> Rect {
        self.tabs.rect().columns(2, 0)[tab]
    }

    #[cfg(test)]
    pub(crate) fn close_rect(&self) -> Rect {
        self.close.rect()
    }

    #[cfg(test)]
    pub(crate) fn font_rect(&self) -> Rect {
        self.font_rect
    }

    #[cfg(test)]
    pub(crate) fn stepper_parts(&self, label: &str) -> (Rect, Rect, Rect) {
        self.numbers
            .iter()
            .find(|(_, n)| n.label == label)
            .unwrap_or_else(|| panic!("unknown stepper {label:?}"))
            .1
            .stepper
            .parts()
    }

    #[cfg(test)]
    pub(crate) fn toggle_rect(&self, label: &str) -> Rect {
        match label {
            "Hyphenation" => self.hyphenate.cell,
            "Book styles" => self.book_styles.cell,
            "Book margins" => self.book_margins.cell,
            _ => panic!("unknown toggle {label:?}"),
        }
    }

    #[cfg(test)]
    pub(crate) fn segmented_rect(&self, label: &str) -> Rect {
        match label {
            "Alignment" => self.alignment.rect(),
            "Paragraphs" => self.paragraphs.rect(),
            _ => panic!("unknown segmented {label:?}"),
        }
    }
}

/// The font list's last row while font packs are offered: their faces and
/// total download.
pub struct MoreFonts {
    faces: Vec<String>,
    download: String,
}
impl MoreFonts {
    /// From the offered modules (`Updates::offers`); None without a font pack.
    pub fn new(offers: &[Module]) -> Option<Self> {
        let packs: Vec<_> = offers.iter().filter(|m| m.has_fonts() && m.id != "fonts-scripts").collect();
        if packs.is_empty() {
            return None;
        }
        // "Charis, Source Serif 4 and EB Garamond" lists faces.
        let faces =
            packs.iter().flat_map(|m| m.description.split(", ").flat_map(|s| s.split(" and "))).map(String::from);
        let download = packs.iter().map(|m| m.download).sum();
        Some(Self { faces: faces.collect(), download: file_size(download) })
    }
}

/// The row before the installed fonts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FirstFont {
    None,
    /// "Publisher font": the book's own fonts.
    Publisher,
    /// "Inter (default)", for the interface font; chosen as [`INTER`].
    Inter,
}

/// The name `FontEvent::Chosen` gives `FirstFont::Inter`'s row.
pub const INTER: &str = "Inter";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// Over the book: `×` and a tap above the sheet close it.
    Sheet,
    /// In Settings → Text: no `×`, and a tap above the sheet goes back.
    Embedded,
    /// The screen below `top`, under the page's own top bar: no sheet and
    /// no header.
    Page { top: i32 },
}

/// Which books list a Kindle or Scripts download font.
#[derive(Clone, Copy)]
enum Listed {
    Always,
    /// Books written in this script.
    Script(Script),
    /// Chinese books in simplified or in traditional characters.
    Simplified,
    Traditional,
}

/// The Kindle's own fonts (`/usr/java/lib/fonts`) the menus list, by the
/// family names crengine reports. An allowlist: newer firmware adds display
/// and novelty fonts ("Ankle Biter", "Salty Dish") nobody reads a book in, and
/// the folder also holds interface, symbol and fallback fonts (Amazon Ember,
/// Helvetica Neue LT … Kindle, Kindle Symbol, Code2000, the bold file of
/// STBShusong registering as its own family), so an unknown one stays out.
const KINDLE_FONTS: &[(&str, Listed)] = &[
    ("Amazon Ember Bold", Listed::Always),
    ("Baskerville", Listed::Always),
    ("Bookerly", Listed::Always),
    ("Bookerly Display", Listed::Always),
    ("Futura", Listed::Always),
    ("Futura Medium", Listed::Always),
    ("OpenDyslexic", Listed::Always),
    ("PMN Caecilia LT", Listed::Always),
    ("Palatino", Listed::Always),
    ("Diwan Muna", Listed::Script(Script::Arabic)),
    ("Noto Naskh Arabic", Listed::Script(Script::Arabic)),
    ("Sakkal Kitab", Listed::Script(Script::Arabic)),
    ("Noto Sans Hebrew", Listed::Script(Script::Hebrew)),
    ("Noto Sans Bengali", Listed::Script(Script::Bengali)),
    ("Noto Sans Devanagari", Listed::Script(Script::Devanagari)),
    ("Noto Sans Gujarati", Listed::Script(Script::Gujarati)),
    ("Noto Sans Kannada", Listed::Script(Script::Kannada)),
    ("Noto Sans Malayalam", Listed::Script(Script::Malayalam)),
    ("Noto Sans Tamil", Listed::Script(Script::Tamil)),
    ("Noto Sans Telugu", Listed::Script(Script::Telugu)),
    ("TBGothic", Listed::Script(Script::Hiragana)),
    ("TBMincho", Listed::Script(Script::Hiragana)),
    ("NotoSansKR", Listed::Script(Script::Hangul)),
    ("NotoSerifKR", Listed::Script(Script::Hangul)),
    ("STBShusong", Listed::Simplified),
    ("STHeiti", Listed::Simplified),
    ("STHeitiTC", Listed::Traditional),
    ("STSongTC", Listed::Traditional),
];

/// The Scripts download's fonts (`fonts-scripts`, `DevicePaths::script_fonts`)
/// the menus list. Verso ships the pack, so this names every family in it;
/// an unknown one is a stray file and stays out like an unknown Kindle font.
const SCRIPTS_FONTS: &[(&str, Listed)] = &[
    ("Noto Serif Armenian", Listed::Script(Script::Armenian)),
    ("Noto Serif Ethiopic", Listed::Script(Script::Ethiopic)),
    ("Noto Serif Georgian", Listed::Script(Script::Georgian)),
    ("Noto Serif Gurmukhi", Listed::Script(Script::Gurmukhi)),
    ("Noto Serif Khmer", Listed::Script(Script::Khmer)),
    ("Noto Serif Oriya", Listed::Script(Script::Oriya)),
    ("Noto Serif Sinhala", Listed::Script(Script::Sinhala)),
    ("Noto Serif Thai", Listed::Script(Script::Thai)),
    ("Padauk", Listed::Script(Script::Myanmar)),
];

/// The folders whose fonts the menus list only by a table: the Kindle's own
/// and the Scripts download's, where the device has them.
fn listing_folders() -> Vec<(&'static Path, &'static [(&'static str, Listed)])> {
    let paths = crate::platform::storage::paths();
    [(paths.system_fonts.as_deref(), KINDLE_FONTS), (paths.script_fonts.as_deref(), SCRIPTS_FONTS)]
        .into_iter()
        .filter_map(|(dir, table)| Some((dir?, table)))
        .collect()
}

/// The fonts a menu lists, sorted by name, one row per family: every font
/// outside the `folders` (bundled, other font packs, the user's own), the
/// fonts in a folder its table lists for a book in `language` (empty: no
/// book), and `current` whatever the rules say, so a chosen font stays visible.
fn menu_fonts(
    fonts: &[FontFace],
    folders: &[(&Path, &[(&str, Listed)])],
    language: &str,
    current: &str,
) -> Vec<FontFace> {
    use crate::gfx::{is_traditional_chinese, script_for_language};
    let script = script_for_language(language);
    let chinese = |traditional| script == Some(Script::Han) && is_traditional_chinese(language) == traditional;
    let listed = |table: &[(&str, Listed)], name: &str| {
        table.iter().find(|(n, _)| *n == name).is_some_and(|&(_, listed)| match listed {
            Listed::Always => true,
            Listed::Script(s) => script == Some(s),
            Listed::Simplified => chinese(false),
            Listed::Traditional => chinese(true),
        })
    };
    let mut fonts: Vec<_> = fonts
        .iter()
        .filter(|f| {
            let file = f.file.as_deref();
            match folders.iter().find(|(dir, _)| file.is_some_and(|file| file.starts_with(dir))) {
                Some((_, table)) => f.name == current || listed(table, &f.name),
                None => true,
            }
        })
        .cloned()
        .collect();
    fonts.sort_by(|a, b| a.name.cmp(&b.name));
    fonts.dedup_by(|a, b| a.name == b.name);
    fonts
}

pub struct FontList {
    sheet: Sheet,
    mode: Mode,
    first: FirstFont,
    loading: bool,
    back_rect: Rect,
    back_press: Press,
    close: IconButton,
    list: List,
    pager: Pager,
    fonts: Vec<FontFace>,
    selected: Option<usize>,
    more: Option<MoreFonts>,
    area: Rect,
}
pub enum FontEvent {
    /// `← Font`: return to `TextSheet`.
    Back,
    /// `×` or tap outside: close straight to the book.
    Close,
    Chosen(String),
    /// More fonts…: open Downloads.
    More,
}
impl FontList {
    /// Over the book in `language`, which picks the Kindle script fonts listed.
    pub fn new(
        t: &Theme,
        screen: Rect,
        fonts: &[FontFace],
        first: FirstFont,
        current: &str,
        language: &str,
        more: Option<MoreFonts>,
    ) -> Self {
        Self::build(t, screen, fonts, first, current, language, more, Mode::Sheet)
    }

    /// Embedded in Settings → Reading → Text: no `×` button, and tapping above
    /// the sheet returns to the Text controls (`FontEvent::Back`).
    pub fn embedded(
        t: &Theme,
        screen: Rect,
        fonts: &[FontFace],
        first: FirstFont,
        current: &str,
        more: Option<MoreFonts>,
    ) -> Self {
        Self::build(t, screen, fonts, first, current, "", more, Mode::Embedded)
    }

    /// The list alone, from `top` to the bottom of the screen, for a page
    /// with its own top bar: it never asks to go back or close.
    pub fn page(
        t: &Theme,
        screen: Rect,
        top: i32,
        fonts: &[FontFace],
        first: FirstFont,
        current: &str,
        more: Option<MoreFonts>,
    ) -> Self {
        Self::build(t, screen, fonts, first, current, "", more, Mode::Page { top })
    }

    /// The panel it draws over the screen, opaque throughout; None for
    /// the list alone (`page`), which draws none.
    pub fn panel(&self) -> Option<Rect> {
        (!matches!(self.mode, Mode::Page { .. })).then(|| self.sheet.rect())
    }

    /// Notes that `verso-book` is still registering fonts, so an empty list
    /// shows "Loading fonts…" instead of looking empty.
    pub fn with_loading(mut self, loading: bool) -> Self {
        self.loading = loading;
        self
    }

    /// Fonts are still registering and nothing past the first row (the
    /// Publisher or Inter row, with no file) is listed yet.
    fn waiting(&self) -> bool {
        self.loading && self.fonts.len() <= usize::from(self.fonts.first().is_some_and(|f| f.file.is_none()))
    }

    #[allow(clippy::too_many_arguments)]
    fn build(
        t: &Theme,
        screen: Rect,
        fonts: &[FontFace],
        first: FirstFont,
        current: &str,
        language: &str,
        more: Option<MoreFonts>,
        mode: Mode,
    ) -> Self {
        let wide = screen.w > screen.h;
        let m = t.margin;
        let panel = screen.split_bottom(t.mm(96.0)).0;
        let sheet = Sheet::panel(panel, screen);
        let top_pad = t.mm(if wide { 1.5 } else { 2.0 });
        let head_h = t.button_h;
        let head_gap = t.mm(1.0);
        let head_y = panel.y + top_pad;
        let close_rect = Rect::new(screen.right() - m - t.target, head_y + (head_h - t.target) / 2, t.target, t.target);
        let mut close = IconButton::new(Icon::Close);
        close.round = true;
        close.place(close_rect);
        let back_w = t.mm(28.0).min(close_rect.x - m - t.mm(2.0));
        let back_rect = Rect::new(m, head_y, back_w, head_h);

        let mut fonts = menu_fonts(fonts, &listing_folders(), language, current);
        // An installed Inter is the default row already.
        fonts.retain(|f| !(first == FirstFont::Inter && f.name.eq_ignore_ascii_case(INTER)));
        match first {
            FirstFont::None => {}
            FirstFont::Publisher => fonts.insert(0, FontFace { name: "Publisher font".into(), file: None }),
            FirstFont::Inter => fonts.insert(0, FontFace { name: INTER.into(), file: None }),
        }
        let mut pager = Pager::new(1);
        pager.place(Rect::new(m, screen.bottom() - t.mm(11.0), screen.w - 2 * m, t.mm(11.0)), t);
        let area_y = match mode {
            Mode::Page { top } => top,
            Mode::Sheet | Mode::Embedded => head_y + head_h + head_gap,
        };
        let area = Rect::new(0, area_y, screen.w, pager.rect().y - area_y);
        let mut rows: Vec<_> = fonts.iter().map(|_| Row::new("")).collect();
        if more.is_some() {
            rows.push(Row::new("").chevron());
        }
        let mut list = List::new(rows);
        list.place(area, t.row, m);
        let selected = fonts.iter().position(|f| f.name == current);
        let index = selected.unwrap_or(0);
        let per = (area.h / t.row).max(1) as usize;
        pager.set(index / per, list.paging().pages());
        list.page = pager.page;
        Self {
            sheet,
            mode,
            first,
            loading: false,
            back_rect,
            back_press: Press::default(),
            close,
            list,
            pager,
            fonts,
            selected,
            more,
            area,
        }
    }
    pub fn draw(&mut self, cx: &mut DrawCx) {
        let t = cx.theme;
        if !matches!(self.mode, Mode::Page { .. }) {
            self.draw_header(cx);
        }

        if self.waiting() {
            let note = Rect::new(t.margin, self.area.y + t.mm(3.0), self.area.w - 2 * t.margin, t.row);
            cx.line("Loading fonts…", t.body.gray(INK2), note, HAlign::Left);
            return;
        }
        self.list.draw(cx);
        let per = (self.area.h / t.row).max(1) as usize;
        for (k, i) in self.list.paging().range(self.list.page).enumerate() {
            let slot = k % per;
            let pressed = self.list.is_pressed(i);
            let Some(f) = self.fonts.get(i) else {
                if let Some(more) = &self.more {
                    self.draw_more(cx, more, self.text_rect(t, slot), if pressed { PAPER } else { INK2 });
                }
                continue;
            };
            // Each row in its own font: the Inter row in Inter itself, not
            // in the interface font that replaces it.
            let family = cx.text.book_family(&f.name, f.file.as_deref());
            let label = if i == 0 && self.first == FirstFont::Inter { "Inter (default)" } else { f.name.as_str() };
            if self.selected == Some(i) {
                let row_rect = Rect::new(self.area.x, self.area.y + slot as i32 * t.row, self.area.w, t.row);
                // Clear the previous row's bottom hairline and this row's hairline so the pill floats cleanly.
                if slot > 0 && !self.list.is_pressed(i.saturating_sub(1)) {
                    cx.hline(row_rect.y - t.hairline / 2 - 1, t.margin, self.area.w - t.margin, t.hairline, PAPER);
                }
                cx.fill(row_rect, PAPER);
                let v_inset = t.mm(0.8);
                let pill = Rect::new(t.margin, row_rect.y + v_inset, self.area.w - 2 * t.margin, t.row - 2 * v_inset);
                let radius = pill.h as f32 / 2.0;
                let fg = if pressed {
                    cx.canvas.fill_rounded_rect(pill, radius, INK_FILL);
                    cx.hint(pill, RefreshMode::Fast);
                    PAPER
                } else {
                    cx.canvas.fill_rounded_rect(pill, radius, PAPER);
                    cx.canvas.stroke_rounded_rect(pill, radius, t.border as f32, INK);
                    INK
                };
                let pad = t.mm(3.0);
                let check_rect = Rect::new(pill.right() - pad - t.icon_small, pill.y, t.icon_small, pill.h);
                cx.icon(Icon::Check, check_rect, t.icon_small, fg);
                let text_x = pill.x + pad;
                let text_rect = Rect::new(text_x, pill.y, (check_rect.x - t.mm(1.5) - text_x).max(0), pill.h);
                cx.line(label, t.body.family(family).gray(fg), text_rect, HAlign::Left);
            } else {
                let gray = if pressed { PAPER } else { INK };
                cx.line(label, t.body.family(family).gray(gray), self.text_rect(t, slot), HAlign::Left);
            }
        }
        self.pager.draw(cx);
    }
    /// The sheet with `← Font` on the left and a circular-press `×` on the
    /// right.
    fn draw_header(&self, cx: &mut DrawCx) {
        self.sheet.draw(cx);
        let t = cx.theme;
        let r = self.back_rect;
        let back_fg = if self.back_press.is_down() {
            cx.canvas.fill_rounded_rect(r, t.radius, INK_FILL);
            cx.hint(r, RefreshMode::Fast);
            PAPER
        } else {
            INK
        };
        let icon_rect = Rect::new(r.x, r.y, t.icon, r.h);
        cx.icon(Icon::ArrowLeft, icon_rect, t.icon, back_fg);
        let title_x = icon_rect.right() + t.mm(2.0);
        let title_rect = Rect::new(title_x, r.y, (r.right() - title_x).max(0), r.h);
        cx.line("Font", t.heading.gray(back_fg), title_rect, HAlign::Left);
        if self.mode == Mode::Sheet {
            self.close.draw(cx);
        }
    }
    /// The text of the `k`th row on a page, clear of the check or chevron.
    fn text_rect(&self, t: &Theme, k: usize) -> Rect {
        Rect::new(t.margin, self.area.y + k as i32 * t.row, self.area.w - 2 * t.margin - t.mm(8.0), t.row)
    }
    /// "More fonts…" over the faces and download size; faces that don't fit
    /// give way to "…", whole, so the size stays.
    fn draw_more(&self, cx: &mut DrawCx, more: &MoreFonts, rect: Rect, gray: u8) {
        let t = cx.theme;
        let (label, sub) = two_lines(t, rect);
        cx.line("More fonts…", t.body.gray(gray), label, HAlign::Left);
        let n = more.faces.len();
        let line = (1..=n)
            .rev()
            .map(|k| {
                format!("{}{} · {} download", more.faces[..k].join(", "), if k < n { ", …" } else { "" }, more.download)
            })
            .find(|s| cx.text.width(s, t.small).ceil() as i32 <= sub.w)
            .unwrap_or_else(|| format!("{} download", more.download));
        cx.line(&line, t.small.gray(gray), sub, HAlign::Left);
    }
    #[allow(clippy::type_complexity)]
    pub fn visual_state(&self) -> (bool, bool, (usize, usize, bool, bool, bool), (usize, Option<usize>, bool)) {
        (self.back_press.is_down(), self.close.is_pressed(), self.pager.visual_state(), self.list.visual_state())
    }

    pub fn on_key(&mut self, key: crate::platform::KeyAction) -> bool {
        let Some(page) = self.pager.on_key(key) else { return false };
        self.list.page = page;
        true
    }

    pub fn on_gesture(&mut self, g: &Gesture) -> Option<FontEvent> {
        match self.mode {
            Mode::Page { .. } => {}
            Mode::Sheet | Mode::Embedded => {
                if self.sheet.on_gesture(g) {
                    return Some(if self.mode == Mode::Embedded { FontEvent::Back } else { FontEvent::Close });
                }
                if self.mode == Mode::Sheet && self.close.on_gesture(g) {
                    return Some(FontEvent::Close);
                }
                if matches!(
                    self.back_press.on_gesture(g, self.back_rect),
                    Some(PressEvent::Tap | PressEvent::LongPressEnd)
                ) {
                    return Some(FontEvent::Back);
                }
            }
        }
        if self.waiting() {
            return None;
        }
        self.pager.on_gesture(g);
        if let Gesture::Swipe { dir, .. } = g {
            self.pager.on_swipe(*dir);
        }
        self.list.page = self.pager.page;
        if let Some(ListEvent::Tapped(i)) = self.list.on_gesture(g) {
            return Some(self.fonts.get(i).map_or(FontEvent::More, |f| FontEvent::Chosen(f.name.clone())));
        }
        None
    }

    #[cfg(test)]
    pub(crate) fn back_rect(&self) -> Rect {
        self.back_rect
    }

    #[cfg(test)]
    pub(crate) fn close_rect(&self) -> Rect {
        self.close.rect()
    }

    #[cfg(test)]
    pub(crate) fn sheet_rect(&self) -> Rect {
        self.sheet.rect()
    }

    /// The fonts listed, the first row's included.
    #[cfg(test)]
    pub(crate) fn names(&self) -> Vec<&str> {
        self.fonts.iter().map(|f| f.name.as_str()).collect()
    }
    #[cfg(test)]
    pub(crate) fn row_rect(&self, visible_row: usize) -> Rect {
        self.list.row_rect(visible_row)
    }
}

/// The Text sheet (both tabs) and a font list of several pages, for `screens/fit_tests.rs`.
#[cfg(test)]
pub(super) fn fit_samples(t: &Theme, screen: Rect) -> Vec<crate::ui::fit::Parts> {
    use crate::ui::fit::Parts;
    let text = TextSheet::new(t, screen, &Typography::default());
    let fonts: Vec<_> = (0..40).map(|i| FontFace { name: format!("Font {i:02}"), file: None }).collect();
    let more = MoreFonts::new(&[
        module("fonts-serif", "Charis, Source Serif 4 and EB Garamond"),
        module("fonts-sans", "Atkinson Hyperlegible"),
    ]);
    let list = FontList::new(t, screen, &fonts, FirstFont::Publisher, "Font 20", "", more);
    // More fonts… ends the last page, two lines in a row.
    let per = (list.area.h / t.row).max(1) as usize;
    let more = list.text_rect(t, (list.list.rows.len() - 1) % per);
    let two_lines = ((t.body.size * 1.2) as i32) + (t.small.size * 1.2) as i32;

    let mut text_buttons = vec![
        text.tabs_rects[TAB_TEXT],
        text.close_rects[TAB_TEXT],
        text.font_rect,
        text.hyphenate.cell,
        text.book_styles.cell,
    ];
    let mut format_buttons = vec![
        text.tabs_rects[TAB_FORMAT],
        text.close_rects[TAB_FORMAT],
        text.alignment.rect(),
        text.paragraphs.rect(),
        text.book_margins.cell,
    ];
    for (tab, n) in &text.numbers {
        if *tab == TAB_TEXT {
            text_buttons.push(n.stepper.rect());
        } else {
            format_buttons.push(n.stepper.rect());
        }
    }
    vec![
        Parts::new("TextSheet Text", text.sheets[TAB_TEXT].rect(), text_buttons),
        Parts::new("TextSheet Format", text.sheets[TAB_FORMAT].rect(), format_buttons),
        // The list's rows reach the screen edges by design; header buttons and pager are checked.
        Parts::new("FontList", list.sheet.rect(), [list.back_rect, list.close.rect(), list.pager.rect()])
            .body(more, two_lines),
    ]
}

/// A font pack as `state.json` has it.
#[cfg(test)]
fn module(id: &str, description: &str) -> Module {
    Module {
        id: id.into(),
        name: String::new(),
        description: description.into(),
        download: 2_550_000,
        unpacked: 0,
        min_app: None,
        hash: String::new(),
        install: format!("verso/fonts/{id}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gfx::{Canvas, IconRenderer, TextRenderer};

    fn tap(sheet: &mut TextSheet, typography: &mut Typography, p: Point) -> Option<TextEvent> {
        sheet.on_gesture(&Gesture::Down(p), typography);
        sheet.on_gesture(&Gesture::Tap(p), typography)
    }

    #[test]
    fn fits_all_device_sizes_portrait_and_landscape() {
        let mut text = TextRenderer::new();
        let devices = [
            (1272, 1696, 300),
            (1696, 1272, 300),
            (600, 800, 167),
            (800, 600, 167),
            (1860, 2480, 300),
            (2480, 1860, 300),
            (1072, 1448, 300),
            (1448, 1072, 300),
        ];
        for (w, h, dpi) in devices {
            let t = Theme::for_dpi(dpi);
            let screen = Rect::new(0, 0, w, h);
            let mut sheet = TextSheet::new(&t, screen, &Typography::default());
            for parts in fit_samples(&t, screen) {
                let errs = crate::ui::fit::check(&t, screen, &parts);
                assert!(errs.is_empty(), "{w}x{h}@{dpi}: {}", errs.join("\n"));
            }
            assert!(sheet.tabs_rects[TAB_TEXT].w <= t.mm(60.0), "{w}x{h}: tabs wider than 60 mm");
            if w <= h {
                assert!(
                    sheet.stepper_parts("Word spacing").0.w
                        + sheet.stepper_parts("Word spacing").1.w
                        + sheet.stepper_parts("Word spacing").2.w
                        <= t.mm(62.0),
                    "{w}x{h}: portrait Word spacing wider than 62 mm"
                );
            }
            for (_, n) in &sheet.numbers {
                let (less, _, more) = n.stepper.parts();
                assert!(less.w >= t.target && more.w >= t.target, "{w}x{h} {}: side < target", n.label);
            }
            for (labels, rect) in [
                (&["Text", "Format"][..], sheet.tabs_rects[TAB_TEXT]),
                (&["Book", "Left", "Justify"][..], sheet.alignment.rect()),
                (&["Book", "Indent", "Spaced", "Both"][..], sheet.paragraphs.rect()),
            ] {
                for (label, seg) in labels.iter().zip(rect.columns(labels.len(), 0)) {
                    assert!(Segmented::label_fits(&t, &mut text, label, seg), "{w}x{h}@{dpi}: {label:?}");
                }
            }
            // Smoke-draw both tabs and FontList (with a selected row).
            let (mut canvas, mut icons) = (Canvas::new(w as u32, h as u32), IconRenderer::default());
            for tab in [TAB_TEXT, TAB_FORMAT] {
                sheet.set_tab(tab);
                sheet.draw(
                    &mut DrawCx::new(&mut canvas, &mut text, &mut icons, &t, &mut Vec::new()),
                    &Typography::default(),
                );
            }
            let fonts: Vec<_> = (0..12).map(|i| FontFace { name: format!("Font {i:02}"), file: None }).collect();
            let mut list = FontList::new(&t, screen, &fonts, FirstFont::Publisher, "Font 01", "", None);
            list.draw(&mut DrawCx::new(&mut canvas, &mut text, &mut icons, &t, &mut Vec::new()));
        }
    }

    #[test]
    fn tab_switching_by_tap_and_swipe_isolates_touches() {
        let t = Theme::for_dpi(300);
        let screen = Rect::new(0, 0, 1272, 1696);
        let mut typography = Typography::default();
        let mut sheet = TextSheet::new(&t, screen, &typography);

        assert_eq!(sheet.active_tab(), TAB_TEXT);
        assert!(sheet.sheets[TAB_FORMAT].rect().h <= sheet.sheets[TAB_TEXT].rect().h);

        // On Text tab, tapping Format's controls never mutates Format settings.
        let ws_more = sheet.stepper_parts("Word spacing").2.center();
        let align_left = sheet.segmented_rect("Alignment").columns(3, 0)[1].center();
        let para_both = sheet.segmented_rect("Paragraphs").columns(4, 0)[3].center();
        let _ = tap(&mut sheet, &mut typography, ws_more);
        let _ = tap(&mut sheet, &mut typography, align_left);
        let _ = tap(&mut sheet, &mut typography, para_both);
        let defaults = Typography::default();
        assert_eq!(typography.word_spacing, defaults.word_spacing, "Format Word spacing isolated on Text tab");
        assert_eq!(typography.alignment, defaults.alignment, "Format Alignment isolated on Text tab");
        assert_eq!(
            (typography.paragraphs, typography.spaced_indent),
            (defaults.paragraphs, defaults.spaced_indent),
            "Format Paragraphs isolated on Text tab"
        );

        // Tap the Format tab; visual_state changes.
        let before = sheet.visual_state();
        let fmt_tab = sheet.tab_rect(TAB_FORMAT).center();
        assert!(tap(&mut sheet, &mut typography, fmt_tab).is_none());
        assert_eq!(sheet.active_tab(), TAB_FORMAT);
        assert_ne!(sheet.visual_state(), before);

        // On Format tab, tapping Text's controls never mutates Text settings,
        // and tapping above the Format sheet closes it.
        let text_before = (
            typography.size_pt,
            typography.weight,
            typography.line_spacing,
            typography.contrast,
            typography.hyphenate,
            typography.book_styles,
        );
        for p in [
            sheet.stepper_parts("Line spacing").2.center(),
            sheet.stepper_parts("Contrast").2.center(),
            sheet.toggle_rect("Hyphenation").center(),
            sheet.toggle_rect("Book styles").center(),
        ] {
            let _ = tap(&mut sheet, &mut typography, p);
        }
        assert_eq!(
            (
                typography.size_pt,
                typography.weight,
                typography.line_spacing,
                typography.contrast,
                typography.hyphenate,
                typography.book_styles
            ),
            text_before,
            "Text tab controls isolated on Format tab"
        );
        let font_p = sheet.font_rect().center();
        assert!(!matches!(tap(&mut sheet, &mut typography, font_p), Some(TextEvent::Fonts)));
        let above = Point::new(screen.w / 2, sheet.sheet_rect().y - 10);
        assert!(matches!(tap(&mut sheet, &mut typography, above), Some(TextEvent::Close)));

        // Swipe right on the sheet switches back to Text; swipe outside does not.
        let outside = Point::new(screen.w / 2, 100);
        sheet.on_gesture(
            &Gesture::Swipe { dir: Direction::Right, from: outside, to: Point::new(outside.x + 200, 100) },
            &mut typography,
        );
        assert_eq!(sheet.active_tab(), TAB_FORMAT, "swipe outside sheet ignored");

        let inside = sheet.sheet_rect().center();
        sheet.on_gesture(
            &Gesture::Swipe { dir: Direction::Right, from: inside, to: Point::new(inside.x + 200, inside.y) },
            &mut typography,
        );
        assert_eq!(sheet.active_tab(), TAB_TEXT);

        let inside = sheet.sheet_rect().center();
        sheet.on_gesture(
            &Gesture::Swipe { dir: Direction::Left, from: inside, to: Point::new(inside.x - 200, inside.y) },
            &mut typography,
        );
        assert_eq!(sheet.active_tab(), TAB_FORMAT);
    }

    #[test]
    fn all_eleven_controls_edit_typography_and_hold_repeats() {
        let t = Theme::for_dpi(300);
        let screen = Rect::new(0, 0, 1272, 1696);
        let mut typography = Typography::default();
        let mut sheet = TextSheet::new(&t, screen, &typography);

        // 1. Font pill opens font picker.
        let p = sheet.font_rect().center();
        assert!(matches!(tap(&mut sheet, &mut typography, p), Some(TextEvent::Fonts)));

        // 2-5. Size, Weight, Line spacing, Contrast steppers.
        let size_before = typography.size_pt;
        let size_more = sheet.stepper_parts("Size").2.center();
        assert!(matches!(tap(&mut sheet, &mut typography, size_more), Some(TextEvent::Changed)));
        assert!(typography.size_pt > size_before);

        // Hold-to-repeat on Size.
        sheet.on_gesture(&Gesture::Down(size_more), &mut typography);
        assert!(matches!(sheet.on_gesture(&Gesture::LongPress(size_more), &mut typography), Some(TextEvent::Changed)));
        let held_size = typography.size_pt;
        let due = sheet.deadline().expect("repeat deadline");
        assert!(sheet.on_tick(due, &mut typography));
        assert!(typography.size_pt > held_size);
        sheet.on_gesture(&Gesture::End(size_more), &mut typography);
        assert!(sheet.deadline().is_none());

        let weight_before = typography.weight;
        let p = sheet.stepper_parts("Weight").2.center();
        assert!(matches!(tap(&mut sheet, &mut typography, p), Some(TextEvent::Changed)));
        assert!(typography.weight > weight_before);

        let ls_before = typography.line_spacing;
        let p = sheet.stepper_parts("Line spacing").2.center();
        assert!(matches!(tap(&mut sheet, &mut typography, p), Some(TextEvent::Changed)));
        assert!(typography.line_spacing > ls_before);

        let contrast_before = typography.contrast;
        let p = sheet.stepper_parts("Contrast").2.center();
        assert!(matches!(tap(&mut sheet, &mut typography, p), Some(TextEvent::Changed)));
        assert!(typography.contrast > contrast_before);

        // 6-7. Full-cell toggles: tapping near the left edge (label) flips them.
        let hyph_left = Point::new(sheet.toggle_rect("Hyphenation").x + 8, sheet.toggle_rect("Hyphenation").center().y);
        assert!(matches!(tap(&mut sheet, &mut typography, hyph_left), Some(TextEvent::Changed)));
        assert!(!typography.hyphenate);

        let bs_left = Point::new(sheet.toggle_rect("Book styles").x + 8, sheet.toggle_rect("Book styles").center().y);
        assert!(matches!(tap(&mut sheet, &mut typography, bs_left), Some(TextEvent::Changed)));
        assert!(!typography.book_styles);

        // Switch to Format tab.
        let fmt = sheet.tab_rect(TAB_FORMAT).center();
        assert!(tap(&mut sheet, &mut typography, fmt).is_none());

        // 8. Word spacing stepper.
        let ws_before = typography.word_spacing;
        let p = sheet.stepper_parts("Word spacing").2.center();
        assert!(matches!(tap(&mut sheet, &mut typography, p), Some(TextEvent::Changed)));
        assert!(typography.word_spacing > ws_before);

        // 9. Alignment segmented.
        let align_left = sheet.segmented_rect("Alignment").columns(3, 0)[1].center();
        assert!(matches!(tap(&mut sheet, &mut typography, align_left), Some(TextEvent::Changed)));
        assert_eq!(typography.alignment, Alignment::Left);

        // 10. Paragraphs segmented ("Both" = Spaced + spaced_indent).
        let para_both = sheet.segmented_rect("Paragraphs").columns(4, 0)[3].center();
        assert!(matches!(tap(&mut sheet, &mut typography, para_both), Some(TextEvent::Changed)));
        assert_eq!((typography.paragraphs, typography.spaced_indent), (Paragraphs::Spaced, true));

        // 11. Book margins toggle.
        let p = sheet.toggle_rect("Book margins").center();
        assert!(matches!(tap(&mut sheet, &mut typography, p), Some(TextEvent::Changed)));
        assert!(!typography.book_margins);

        // Close button emits Close.
        let close = sheet.close_rect().center();
        assert!(matches!(tap(&mut sheet, &mut typography, close), Some(TextEvent::Close)));
    }

    #[test]
    fn more_fonts_ends_the_last_page() {
        let t = Theme::for_dpi(300);
        let fonts: Vec<_> = (0..12).map(|i| FontFace { name: format!("Font {i:02}"), file: None }).collect();
        let words = Module { install: "verso/wordforms".into(), ..module("wordforms-ru", "Lookup") };
        assert!(MoreFonts::new(std::slice::from_ref(&words)).is_none());
        let more =
            MoreFonts::new(&[module("fonts-serif", "Charis and EB Garamond"), words, module("fonts-sans", "Atkinson")]);
        let more = more.unwrap();
        assert_eq!((more.faces.join(", "), more.download.as_str()), ("Charis, EB Garamond, Atkinson".into(), "5.1 MB"));
        let mut list =
            FontList::new(&t, Rect::new(0, 0, 1272, 1696), &fonts, FirstFont::None, "Font 00", "", Some(more));
        let pages = list.list.paging().pages();
        list.pager.page = pages - 1;
        list.list.page = pages - 1;
        let per = (list.area.h / t.row) as usize;
        let p = list.list.row_rect(fonts.len() % per).center();
        list.on_gesture(&Gesture::Down(p));
        assert!(matches!(list.on_gesture(&Gesture::Tap(p)), Some(FontEvent::More)));
    }

    #[test]
    fn menus_list_known_kindle_fonts_by_book_script_and_the_chosen_font() {
        let folders = [
            (Path::new("/usr/java/lib/fonts"), KINDLE_FONTS),
            (Path::new("/mnt/us/verso/fonts/scripts"), SCRIPTS_FONTS),
        ];
        let face = |name: &str, dir: &str| FontFace { name: name.into(), file: Some(Path::new(dir).join("f.ttf")) };
        let kindle = |name: &str| face(name, "/usr/java/lib/fonts");
        let fonts = [
            kindle("Bookerly"),
            kindle("Amazon Ember"),
            kindle("Ankle Biter"),
            kindle("STBShusong-Bold"),
            kindle("Noto Naskh Arabic"),
            kindle("STBShusong"),
            kindle("STSongTC"),
            kindle("TBMincho"),
            face("Literata", "/mnt/us/verso/fonts"),
            face("Amazon Ember", "/mnt/us/fonts"),
            face("Charis", "/mnt/us/verso/fonts/serif"),
            face("Noto Serif Thai", "/mnt/us/verso/fonts/scripts"),
            face("Padauk", "/mnt/us/verso/fonts/scripts"),
        ];
        let names = |language: &str, current: &str| {
            let listed = menu_fonts(&fonts, &folders, language, current);
            listed.iter().map(|f| f.name.clone()).collect::<Vec<_>>().join(", ")
        };
        let common = "Amazon Ember, Bookerly, Charis, Literata";
        for (language, current, expected) in [
            ("", "Bookerly", common),
            ("en-US", "Bookerly", common),
            ("fa", "Bookerly", "Amazon Ember, Bookerly, Charis, Literata, Noto Naskh Arabic"),
            ("zh", "Bookerly", "Amazon Ember, Bookerly, Charis, Literata, STBShusong"),
            ("zh-TW", "Bookerly", "Amazon Ember, Bookerly, Charis, Literata, STSongTC"),
            ("ja", "Bookerly", "Amazon Ember, Bookerly, Charis, Literata, TBMincho"),
            ("th", "Bookerly", "Amazon Ember, Bookerly, Charis, Literata, Noto Serif Thai"),
            ("my", "Bookerly", "Amazon Ember, Bookerly, Charis, Literata, Padauk"),
            ("", "Ankle Biter", "Amazon Ember, Ankle Biter, Bookerly, Charis, Literata"),
            ("hy", "Noto Serif Thai", "Amazon Ember, Bookerly, Charis, Literata, Noto Serif Thai"),
        ] {
            assert_eq!(names(language, current), expected, "{language} {current}");
        }
        // Without the folders (or a file) every font is listed.
        assert_eq!(menu_fonts(&fonts, &[], "", "").len(), 12);
    }

    #[test]
    fn font_list_back_close_and_pick_routing() {
        let t = Theme::for_dpi(300);
        let screen = Rect::new(0, 0, 1272, 1696);
        let fonts = vec![
            FontFace { name: "Bookerly".into(), file: None },
            FontFace { name: "Literata".into(), file: None },
            FontFace { name: "Source Serif 4".into(), file: None },
        ];
        let mut list = FontList::new(&t, screen, &fonts, FirstFont::None, "Literata", "", None);
        let tap_list = |list: &mut FontList, p: Point| {
            list.on_gesture(&Gesture::Down(p));
            list.on_gesture(&Gesture::Tap(p))
        };

        // Pressing `← Font` updates visual_state and emits Back on release.
        let back = list.back_rect().center();
        let before = list.visual_state();
        assert!(list.on_gesture(&Gesture::Down(back)).is_none());
        assert_ne!(list.visual_state(), before);
        assert!(matches!(list.on_gesture(&Gesture::Tap(back)), Some(FontEvent::Back)));

        // `×` and tapping outside both emit Close.
        let close = list.close_rect().center();
        assert!(matches!(tap_list(&mut list, close), Some(FontEvent::Close)));
        let outside = Point::new(screen.w / 2, list.sheet_rect().y / 2);
        assert!(matches!(tap_list(&mut list, outside), Some(FontEvent::Close)));

        // Tapping a font row emits Chosen with its name.
        let pick = list.row_rect(2).center();
        assert!(matches!(tap_list(&mut list, pick), Some(FontEvent::Chosen(name)) if name == "Source Serif 4"));
    }
}
