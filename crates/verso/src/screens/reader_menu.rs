//! The centre-tap menu. Controls use the shared toolkit; the bottom action row
//! groups navigation (`[ Contents | Notes ]`) and appearance (`[ Aa ⌃ | Layout ]`)
//! into two Outlined (Round) joined pills.
use crate::document::PageNumbering;
use crate::geom::Rect;
use crate::gfx::{Family, HAlign, Icon, TextRenderer, TextStyle, Weight};
#[cfg(test)]
use crate::i18n::L10n;
use crate::platform::RefreshMode;
use crate::ui::gesture::{Direction, Gesture};
use crate::ui::theme::{INK, INK_FILL, INK2, LINE, PAPER, Theme};
use crate::ui::widget::{DrawCx, Press, PressEvent};
use crate::ui::widgets::{IconButton, Slider, SliderEvent, TopBar};
use std::time::{Duration, Instant};

/// How long after a swipe opens the menu new touches on it don't count.
const SWIPE_SETTLE: Duration = Duration::from_millis(250);
/// Inset of the dark `Aa` cap and pressed half-pills inside their rect.
const PILL_INSET_MM: f32 = 0.7;
/// Icon size for `Contents`, `Notes` and `Layout`.
const ACTION_ICON_MM: f32 = 4.0;
/// Chevron size beside `Aa`.
const CHEVRON_MM: f32 = 3.1;
/// Gap between icon and label in `Contents` / `Notes`.
const NAV_ICON_GAP_MM: f32 = 1.4;
/// Gap between icon and label in `Aa ⌃` and `Layout`.
const APP_ICON_GAP_MM: f32 = 1.2;
/// Width below which the bottom action row drops nav icons, the `Aa` chevron,
/// and the `Layout` label (6" portrait screens).
const NARROW_MAX_MM: f32 = 100.0;

pub enum MenuEvent {
    Books,
    Close,
    Contents,
    Search,
    /// The ribbon: toggle the bookmark on the page. The menu stays open.
    Bookmark,
    /// Highlights and bookmarks.
    Notes,
    /// The text sheet, or a PDF's Page view sheet.
    Text,
    /// Page layout: margins and reader bars.
    Layout,
    /// The `☀` button, battery indicator, or pulling down the bar: open the Top Drawer.
    QuickSettings,
    Page(usize),
    Chapter(isize),
}
/// What the open book is, for the menu's controls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BookKind {
    /// EPUB and Markdown: the Text sheet.
    Text,
    /// The Page view sheet in place of Text.
    Pdf,
    /// As a PDF, without search and Contents: comics have no text or outline.
    Comic,
}

/// Book state `ReaderMenu::draw` formats for the slider's current page.
pub struct MenuBook<'a> {
    pub chapter: &'a str,
    /// The raw page the slider stands for (it runs over main pages).
    pub page: usize,
    pub pages: usize,
    pub percent: Option<u32>,
    pub pages_ready: bool,
    pub pages_stale: bool,
    pub numbering: PageNumbering<'a>,
}

pub struct ReaderMenu {
    top_panel: Rect,
    handle: Rect,
    top: TopBar,
    bookmark: IconButton,
    /// None for a comic.
    search: Option<IconButton>,
    light: IconButton,
    /// The battery indicator in the top bar (also opens the Top Drawer).
    battery: Rect,
    battery_press: Press,
    panel: Rect,
    info: Rect,
    pub progress: Slider,
    prev: IconButton,
    next: IconButton,
    rtl: bool,
    kind: BookKind,
    narrow: bool,
    nav_pill: Rect,
    appearance_pill: Rect,
    /// None for a comic.
    contents_rect: Option<Rect>,
    notes_rect: Rect,
    text_rect: Rect,
    layout_rect: Rect,
    contents_press: Press,
    notes_press: Press,
    text_press: Press,
    layout_press: Press,
    outside: bool,
    /// Touches that start before this are ignored (see `opened_by_swipe`).
    settled_at: Option<Instant>,
    ignoring: bool,
}
impl ReaderMenu {
    pub fn new(t: &Theme, screen: Rect, title: &str, page: usize, pages: usize, kind: BookKind, rtl: bool) -> Self {
        let m = t.margin;
        let wide = screen.w > screen.h;
        let top_panel = screen.split_top(t.mm(14.8)).0;
        let handle_w = t.mm(12.2);
        let handle_h = t.mm(0.8).max(2);
        let handle = Rect::new(
            screen.x + (screen.w - handle_w) / 2,
            top_panel.bottom() - t.mm(1.7) - handle_h,
            handle_w,
            handle_h,
        );
        let mut top = TopBar::new(title, true);
        top.serif = false;
        top.border = false;
        top.place(screen, t);
        let bar = top.rect();
        let battery_w = t.mm(13.5);
        let battery = Rect::new(screen.right() - m - battery_w, bar.center().y - t.target / 2, battery_w, t.target);
        // Targets placed by their right edge: centring an odd target size
        // (59 px at 167 dpi) rounds them 1 px into their neighbour.
        let ending_at = |right: i32| Rect::new(right - t.target, battery.y, t.target, t.target);
        let mut light = IconButton::new(Icon::Sun);
        light.place(ending_at(battery.x));
        let search = (kind != BookKind::Comic).then(|| {
            let mut search = IconButton::new(Icon::Search);
            search.place(ending_at(light.rect().x));
            search
        });
        let mut bookmark = IconButton::new(Icon::Bookmark);
        bookmark.place(ending_at(search.as_ref().map_or(light.rect().x, |s| s.rect().x)));
        top.trailing = bar.right() - bookmark.rect().x + t.mm(1.0);
        let panel = screen.split_bottom(t.mm(if wide { 35.0 } else { 36.5 })).0;
        let info = Rect::new(m, panel.y + t.mm(if wide { 2.4 } else { 2.7 }), screen.w - 2 * m, t.mm(7.0));
        let buttons_y = screen.bottom() - t.mm(if wide { 3.7 } else { 4.5 }) - t.button_h;
        // The scrubber sits midway between the info line and the buttons.
        let scrub_y = (info.bottom() + buttons_y) / 2 - t.mm(3.0);
        let mut progress = Slider::new(0.0, pages.saturating_sub(1) as f32, 1.0, page as f32).with_rtl(rtl);
        progress.place(Rect::new(m + t.target, scrub_y, screen.w - 2 * m - 2 * t.target, t.mm(6.0)), t);
        let chevron_y = progress.rect().center().y - t.target / 2;
        let mut prev = IconButton::new(Icon::ChevronLeft);
        prev.place(Rect::new(m, chevron_y, t.target, t.target));
        let mut next = IconButton::new(Icon::ChevronRight);
        next.place(Rect::new(screen.right() - m - t.target, chevron_y, t.target, t.target));
        let narrow = screen.w < t.mm(NARROW_MAX_MM);
        let group_gap = t.mm(if narrow { 2.0 } else { 2.6 });
        let aa_w = t.mm(if narrow { 14.0 } else { 17.5 });
        let layout_w = t.mm(if narrow { 12.0 } else { 21.5 });
        let right_w = aa_w + layout_w;
        let left_w = screen.w - 2 * m - group_gap - right_w;
        let nav_pill = Rect::new(m, buttons_y, left_w, t.button_h);
        let appearance_pill = Rect::new(nav_pill.right() + group_gap, buttons_y, right_w, t.button_h);
        let (contents_rect, notes_rect) = if kind == BookKind::Comic {
            (None, nav_pill)
        } else {
            let nav_cols = nav_pill.columns(2, 0);
            (Some(nav_cols[0]), nav_cols[1])
        };
        let (text_rect, layout_rect) = appearance_pill.split_left(aa_w);
        Self {
            top_panel,
            handle,
            top,
            bookmark,
            search,
            light,
            battery,
            battery_press: Press::default(),
            panel,
            info,
            progress,
            prev,
            next,
            rtl,
            kind,
            narrow,
            nav_pill,
            appearance_pill,
            contents_rect,
            notes_rect,
            text_rect,
            layout_rect,
            contents_press: Press::default(),
            notes_press: Press::default(),
            text_press: Press::default(),
            layout_press: Press::default(),
            outside: false,
            settled_at: None,
            ignoring: false,
        }
    }
    pub fn set_rtl(&mut self, rtl: bool) {
        self.rtl = rtl;
        self.progress.rtl = rtl;
    }

    /// The touch panel can lose a finger in the middle of the swipe, and a
    /// second swipe can land before the menu shows. Either would reach the
    /// controls under it, so touches count only after a moment.
    pub fn opened_by_swipe(&mut self, now: Instant) {
        self.settled_at = Some(now + SWIPE_SETTLE);
    }
    /// True while `g` belongs to a touch that started too soon after the
    /// opening swipe. Ask for every gesture, before `on_gesture`.
    pub fn ignores(&mut self, g: &Gesture, now: Instant) -> bool {
        if matches!(g, Gesture::Down(_)) {
            self.ignoring = self.settled_at.is_some_and(|t| now < t);
        }
        self.ignoring
    }
    #[cfg(test)]
    pub fn top_panel(&self) -> Rect {
        self.top_panel
    }
    #[cfg(test)]
    pub fn handle_rect(&self) -> Rect {
        self.handle
    }
    #[cfg(test)]
    pub fn light_rect(&self) -> Rect {
        self.light.rect()
    }
    #[cfg(test)]
    pub fn battery_rect(&self) -> Rect {
        self.battery
    }
    #[cfg(test)]
    pub fn bookmark_rect(&self) -> Rect {
        self.bookmark.rect()
    }
    #[cfg(test)]
    pub fn bookmark_filled(&self) -> bool {
        self.bookmark.icon == Icon::BookmarkFilled
    }
    #[cfg(test)]
    pub fn bookmark_dimmed(&self) -> bool {
        self.bookmark.dimmed
    }
    /// The ribbon button: filled when the page has a bookmark, gray (but
    /// still tappable, to say why) while the book checks its annotations.
    pub fn set_bookmark(&mut self, on: bool, ready: bool) {
        self.bookmark.icon = if on { Icon::BookmarkFilled } else { Icon::Bookmark };
        self.bookmark.dimmed = !ready;
    }
    #[cfg(test)]
    pub fn search_rect(&self) -> Option<Rect> {
        self.search.as_ref().map(IconButton::rect)
    }
    #[cfg(test)]
    pub fn panel(&self) -> Rect {
        self.panel
    }
    #[cfg(test)]
    pub fn button_rects(&self) -> Vec<Rect> {
        self.contents_rect.into_iter().chain([self.notes_rect, self.text_rect, self.layout_rect]).collect()
    }
    #[cfg(test)]
    pub fn is_narrow(&self) -> bool {
        self.narrow
    }
    /// `book.percent` is the book percentage of the slider's page, once that
    /// page is on screen (while scrubbing elsewhere, only the page label shows).
    pub fn draw(&mut self, cx: &mut DrawCx, book: &MenuBook<'_>) {
        let t = cx.theme;
        // Same pull-down visual language as TopDrawer: rounded bottom corners,
        // side borders just off-screen, and a centered handle pill.
        let r = self.top_panel;
        let extra = t.radius_sheet as i32 * 2;
        let shape = Rect::new(r.x - t.border, r.y - extra, r.w + 2 * t.border, r.h + extra);
        cx.canvas.fill_rounded_rect(shape, t.radius_sheet, PAPER);
        cx.canvas.stroke_rounded_rect(shape, t.radius_sheet, t.border as f32, INK);
        self.top.draw(cx);
        self.bookmark.draw(cx);
        if let Some(search) = &mut self.search {
            search.draw(cx);
        }
        self.light.draw(cx);
        let bar = self.top.rect();
        cx.battery_indicator_right(self.battery.right(), bar.y, bar.h);
        let h = self.handle;
        cx.canvas.fill_rounded_rect(h, h.h as f32 / 2.0, LINE);
        cx.fill(self.panel, PAPER);
        cx.hline(self.panel.y, 0, self.panel.right(), t.border, INK);
        let progress = progress_label(book.numbering, book.page, book.pages, book.percent, book.pages_stale);
        let reserve = if progress.is_empty() { 0 } else { cx.text.width(&progress, t.small).ceil() as i32 + t.mm(2.0) };
        cx.line(book.chapter, t.body, Rect { w: (self.info.w - reserve).max(0), ..self.info }, HAlign::Left);
        cx.line(&progress, t.small.gray(INK2), self.info, HAlign::Right);
        if book.pages_ready {
            self.progress.draw(cx);
        } else {
            cx.line(&cx.l10n.t("reader-laying-out"), t.small.gray(INK2), self.progress.bounds(), HAlign::Center);
        }
        self.prev.draw(cx);
        self.next.draw(cx);
        self.draw_nav_pill(cx);
        self.draw_appearance_pill(cx);
    }

    fn draw_nav_pill(&self, cx: &mut DrawCx) {
        let t = cx.theme;
        let r = self.nav_pill;
        let radius = r.h as f32 / 2.0;
        let inset = t.mm(PILL_INSET_MM);
        cx.canvas.fill_rounded_rect(r, radius, PAPER);
        let icon_sz = t.mm(ACTION_ICON_MM);
        let gap = t.mm(NAV_ICON_GAP_MM);
        let items: Vec<_> = self
            .contents_rect
            .map(|rect| (rect, &self.contents_press, Icon::List, cx.l10n.t("reader-menu-contents")))
            .into_iter()
            .chain([(self.notes_rect, &self.notes_press, Icon::Highlighter, cx.l10n.t("reader-menu-notes"))])
            .collect();
        for (rect, press, icon, label) in items {
            let fg = if press.is_down() {
                let pill = rect.inset(inset);
                cx.canvas.fill_rounded_rect(pill, pill.h as f32 / 2.0, INK_FILL);
                cx.hint(rect, RefreshMode::Fast);
                PAPER
            } else {
                INK
            };
            if self.narrow && self.contents_rect.is_some() {
                let pad = t.mm(1.2) + t.border / 2;
                let style = nav_label_style(t, cx.text, &label, rect.w - 2 * pad).gray(fg);
                cx.line(&label, style, rect.inset_xy(pad, 0), HAlign::Center);
            } else {
                draw_icon_label(cx, rect, icon, icon_sz, gap, &label, t.button, fg, true);
            }
        }
        if self.contents_rect.is_some() && !self.contents_press.is_down() && !self.notes_press.is_down() {
            let div_inset = r.h / 4;
            cx.fill(
                Rect::new(self.notes_rect.x - t.hairline / 2, r.y + div_inset, t.hairline, r.h - 2 * div_inset),
                LINE,
            );
        }
        cx.canvas.stroke_rounded_rect(r, radius, t.border as f32, INK);
    }

    fn draw_appearance_pill(&self, cx: &mut DrawCx) {
        let t = cx.theme;
        let r = self.appearance_pill;
        let radius = r.h as f32 / 2.0;
        let inset = t.mm(PILL_INSET_MM);
        cx.canvas.fill_rounded_rect(r, radius, PAPER);

        // Left cap: `Aa` for text books or `View` for PDFs/comics (plus `⌃`
        // outside narrow portrait), dark-filled by default and inverted on
        // press so `RefreshMode::Fast` binarization shows feedback.
        let aa_fg = if self.text_press.is_down() {
            cx.hint(self.text_rect, RefreshMode::Fast);
            INK
        } else {
            let pill = self.text_rect.inset(inset);
            cx.canvas.fill_rounded_rect(pill, pill.h as f32 / 2.0, INK_FILL);
            PAPER
        };
        let (cap_label, cap_style) = match self.kind {
            BookKind::Text => (std::borrow::Cow::Borrowed("Aa"), aa_style(t)),
            BookKind::Pdf | BookKind::Comic => (cx.l10n.t("reader-menu-view"), t.button),
        };
        if self.narrow {
            cx.line(&cap_label, cap_style.gray(aa_fg), self.text_rect, HAlign::Center);
        } else {
            draw_icon_label(
                cx,
                self.text_rect,
                Icon::ChevronUp,
                t.mm(CHEVRON_MM),
                t.mm(APP_ICON_GAP_MM),
                &cap_label,
                cap_style,
                aa_fg,
                false,
            );
        }

        // Right half: `Layout` (icon-only on narrow portrait).
        let lay_fg = if self.layout_press.is_down() {
            let pill = self.layout_rect.inset(inset);
            cx.canvas.fill_rounded_rect(pill, pill.h as f32 / 2.0, INK_FILL);
            cx.hint(self.layout_rect, RefreshMode::Fast);
            PAPER
        } else {
            INK
        };
        let icon_sz = t.mm(ACTION_ICON_MM);
        if self.narrow {
            cx.icon(Icon::Layout, self.layout_rect, icon_sz, lay_fg);
        } else {
            draw_icon_label(
                cx,
                self.layout_rect,
                Icon::Layout,
                icon_sz,
                t.mm(APP_ICON_GAP_MM),
                &cx.l10n.t("reader-menu-layout"),
                t.button,
                lay_fg,
                true,
            );
        }

        cx.canvas.stroke_rounded_rect(r, radius, t.border as f32, INK);
    }

    /// Snapshot of visible control state that `on_gesture` can change without
    /// returning an event (pressed buttons or scrubbed slider position).
    pub fn visual_state(&self) -> ([bool; 10], u32) {
        (
            [
                self.top.is_pressed(),
                self.bookmark.is_pressed(),
                self.search.as_ref().is_some_and(IconButton::is_pressed),
                self.light.is_pressed(),
                self.prev.is_pressed(),
                self.next.is_pressed(),
                self.contents_rect.is_some() && self.contents_press.is_down(),
                self.notes_press.is_down(),
                self.text_press.is_down(),
                self.layout_press.is_down(),
            ],
            self.progress.value.to_bits(),
        )
    }

    pub fn on_gesture(&mut self, g: &Gesture, pages_ready: bool) -> Option<MenuEvent> {
        if let Gesture::Down(p) = g {
            self.outside = !self.panel.contains(*p) && !self.top_panel.contains(*p);
        }
        if self.outside {
            return matches!(g, Gesture::Tap(_)).then_some(MenuEvent::Close);
        }
        if let Gesture::Swipe { dir: Direction::Down, from, .. } = g
            && self.top_panel.contains(*from)
        {
            return Some(MenuEvent::QuickSettings);
        }
        if self.top.on_gesture(g) {
            return Some(MenuEvent::Books);
        }
        if self.light.on_gesture(g) {
            return Some(MenuEvent::QuickSettings);
        }
        if self.battery_press.on_gesture(g, self.battery) == Some(PressEvent::Tap) {
            return Some(MenuEvent::QuickSettings);
        }
        if let Some(search) = &mut self.search
            && search.on_gesture(g)
        {
            return Some(MenuEvent::Search);
        }
        if self.bookmark.on_gesture(g) {
            return Some(MenuEvent::Bookmark);
        }
        if let Some(contents_rect) = self.contents_rect
            && pressed_tap(&mut self.contents_press, g, contents_rect)
        {
            return Some(MenuEvent::Contents);
        }
        if pressed_tap(&mut self.notes_press, g, self.notes_rect) {
            return Some(MenuEvent::Notes);
        }
        if pressed_tap(&mut self.text_press, g, self.text_rect) {
            return Some(MenuEvent::Text);
        }
        if pressed_tap(&mut self.layout_press, g, self.layout_rect) {
            return Some(MenuEvent::Layout);
        }
        if self.prev.on_gesture(g) {
            return Some(MenuEvent::Chapter(if self.rtl { 1 } else { -1 }));
        }
        if self.next.on_gesture(g) {
            return Some(MenuEvent::Chapter(if self.rtl { -1 } else { 1 }));
        }
        if pages_ready && let Some(SliderEvent::Released(v)) = self.progress.on_gesture(g) {
            return Some(MenuEvent::Page(v as usize));
        }
        None
    }
}

fn pressed_tap(press: &mut Press, g: &Gesture, rect: Rect) -> bool {
    matches!(press.on_gesture(g, rect), Some(PressEvent::Tap | PressEvent::LongPressEnd))
}

fn aa_style(t: &Theme) -> TextStyle {
    TextStyle::new((t.body.size * 1.18).round(), Weight::SemiBold, Family::Serif)
}

fn nav_label_style(t: &Theme, text: &mut TextRenderer, label: &str, max_w: i32) -> TextStyle {
    if text.width(label, t.button).ceil() as i32 <= max_w { t.button } else { t.small.weight(Weight::SemiBold) }
}

/// Draws an icon and one-line label centred together inside `rect`.
#[allow(clippy::too_many_arguments)]
fn draw_icon_label(
    cx: &mut DrawCx,
    rect: Rect,
    icon: Icon,
    icon_sz: i32,
    gap: i32,
    label: &str,
    style: TextStyle,
    fg: u8,
    icon_first: bool,
) {
    let text_w = cx.text.width(label, style).ceil() as i32;
    let total = icon_sz + gap + text_w;
    let x = rect.center().x - total / 2;
    let (icon_x, text_x) = if icon_first { (x, x + icon_sz + gap) } else { (x + text_w + gap, x) };
    cx.icon(icon, Rect::new(icon_x, rect.y, icon_sz, rect.h), icon_sz, fg);
    cx.line_measured(label, style.gray(fg), Rect::new(text_x, rect.y, text_w + 2, rect.h));
}

/// `"{pos} · {percent}%"` for the zero-based `page`, just `"{pos}"` while
/// its percentage isn't known, just `"{percent}%"` when no page label
/// applies, or empty while pages are stale.
fn progress_label(
    numbering: PageNumbering<'_>,
    page: usize,
    pages: usize,
    percent: Option<u32>,
    pages_stale: bool,
) -> String {
    if pages_stale {
        return String::new();
    }
    match (numbering.position_label(page, pages), percent) {
        (Some(pos), Some(percent)) => format!("{} · {percent}%", crate::gfx::isolate_bidi(&pos)),
        (Some(pos), None) => pos,
        (None, Some(percent)) => format!("{percent}%"),
        (None, None) => String::new(),
    }
}

/// The menu's two panels, for `screens/fit_tests.rs`.
#[cfg(test)]
pub(super) fn fit_samples(t: &Theme, screen: Rect, text: &mut TextRenderer, _l10n: L10n) -> Vec<crate::ui::fit::Parts> {
    use crate::ui::fit::Parts;
    let m =
        ReaderMenu::new(t, screen, "A long book title that will not fit the top bar", 10, 100, BookKind::Text, false);
    let mut buttons = vec![m.prev.rect(), m.progress.bounds(), m.next.rect()];
    buttons.extend(m.button_rects());
    let top = [m.bookmark.rect(), m.search.as_ref().unwrap().rect(), m.light.rect(), m.battery];
    // A 12-character book-page label plus " · 100%" fits on the info line with
    // room left for the chapter title.
    let long_label = "Introductio… · 100%";
    let needed = text.width(long_label, t.small).ceil() as i32;
    let progress_room = Rect { w: t.mm(36.0).min(m.info.w / 2), ..m.info };
    vec![
        Parts::new("ReaderMenu top", m.top_panel, top),
        Parts::new("ReaderMenu", m.panel, buttons),
        Parts::new("ReaderMenu progress", m.panel, []).title(progress_room, needed),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::Point;

    fn tap(menu: &mut ReaderMenu, p: Point) -> Option<MenuEvent> {
        menu.on_gesture(&Gesture::Down(p), true);
        menu.on_gesture(&Gesture::Tap(p), true)
    }

    #[test]
    fn joined_pills_fit_without_truncation_from_six_inch_to_scribe() {
        let mut text = TextRenderer::new();
        let screens = [
            (600, 800, 167, true),
            (800, 600, 167, false),
            (1072, 1448, 300, true),
            (1448, 1072, 300, false),
            (1272, 1696, 300, false),
            (1696, 1272, 300, false),
            (1860, 2480, 300, false),
            (2480, 1860, 300, false),
        ];
        for (w, h, dpi, expect_narrow) in screens {
            let t = Theme::for_dpi(dpi);
            let screen = Rect::new(0, 0, w, h);
            let menu = ReaderMenu::new(&t, screen, "Book", 10, 100, BookKind::Text, false);
            assert_eq!(menu.is_narrow(), expect_narrow, "{w}x{h}@{dpi}");
            let buttons = menu.button_rects();
            let [contents, notes, text_r, layout] = buttons[..] else { panic!("four buttons") };
            for &b in &buttons {
                assert!(b.w >= t.target && b.h >= t.target, "{w}x{h}@{dpi}: {b:?} < target {}", t.target);
                assert!(menu.panel().contains_rect(&b), "{w}x{h}@{dpi}: {b:?} outside panel");
                assert!(b.x >= t.margin && b.right() <= w - t.margin, "{w}x{h}@{dpi}: {b:?} outside margins");
            }
            // Joined pairs touch; the two groups have a gap between them; none overlap.
            assert_eq!(contents.right(), notes.x, "{w}x{h}@{dpi}");
            assert!(notes.right() < text_r.x, "{w}x{h}@{dpi}");
            assert_eq!(text_r.right(), layout.x, "{w}x{h}@{dpi}");
            for (i, a) in buttons.iter().enumerate() {
                for b in &buttons[i + 1..] {
                    assert!(a.intersect(b).is_none(), "{w}x{h}@{dpi}: {a:?} overlaps {b:?}");
                }
            }
            let inset = t.mm(PILL_INSET_MM);
            let aa_w = text.width("Aa", aa_style(&t)).ceil() as i32;
            for &l10n in crate::i18n::locales() {
                let code = l10n.code();
                let view_lbl = l10n.t("reader-menu-view");
                let view_w = text.width(&view_lbl, t.button).ceil() as i32;
                let contents_lbl = l10n.t("reader-menu-contents");
                let notes_lbl = l10n.t("reader-menu-notes");
                let layout_lbl = l10n.t("reader-menu-layout");
                if expect_narrow {
                    // Narrow portrait: text-only nav, chevronless Aa/View, icon-only Layout >= 11.5 mm.
                    assert!(layout.w >= t.mm(11.5), "{w}x{h}@{dpi} ({code}): layout width {}", layout.w);
                    assert!(aa_w <= text_r.inset(inset).w - 2 * t.mm(1.0), "{w}x{h}@{dpi} ({code}): Aa too wide");
                    assert!(view_w <= text_r.inset(inset).w - 2 * t.mm(1.0), "{w}x{h}@{dpi} ({code}): View too wide");
                    let pad = t.mm(1.2) + t.border / 2;
                    for (rect, label) in [(contents, contents_lbl.as_ref()), (notes, notes_lbl.as_ref())] {
                        let style = nav_label_style(&t, &mut text, label, rect.w - 2 * pad);
                        let lw = text.width(label, style).ceil() as i32;
                        assert!(lw <= rect.w - 2 * pad, "{w}x{h}@{dpi} ({code}): {label} ({lw}px) overflows {rect:?}");
                    }
                } else {
                    let icon_sz = t.mm(ACTION_ICON_MM);
                    let nav_gap = t.mm(NAV_ICON_GAP_MM);
                    let app_gap = t.mm(APP_ICON_GAP_MM);
                    for (rect, label) in [(contents, contents_lbl.as_ref()), (notes, notes_lbl.as_ref())] {
                        let needed = icon_sz + nav_gap + text.width(label, t.button).ceil() as i32;
                        assert!(
                            needed <= rect.w - 2 * t.mm(1.2),
                            "{w}x{h}@{dpi} ({code}): {label} ({needed}px) overflows {rect:?}"
                        );
                    }
                    for (name, cap_w) in [("Aa", aa_w), (view_lbl.as_ref(), view_w)] {
                        let cap_needed = cap_w + app_gap + t.mm(CHEVRON_MM);
                        assert!(
                            cap_needed <= text_r.inset(inset).w - 2 * t.mm(1.0),
                            "{w}x{h}@{dpi} ({code}): {name}+chevron ({cap_needed}px) overflows {:?}",
                            text_r.inset(inset)
                        );
                    }
                    let lay_needed = icon_sz + app_gap + text.width(&layout_lbl, t.button).ceil() as i32;
                    assert!(
                        lay_needed <= layout.w - 2 * t.mm(1.2),
                        "{w}x{h}@{dpi} ({code}): Layout ({lay_needed}px) overflows {layout:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn panel_and_top_bar_geometry_hold_in_both_orientations() {
        let t = Theme::for_dpi(300);
        for (screen, mm) in [(Rect::new(0, 0, 1272, 1696), 36.5), (Rect::new(0, 0, 1696, 1272), 35.0)] {
            let menu = ReaderMenu::new(&t, screen, "Book", 10, 100, BookKind::Text, false);
            let panel = menu.panel();
            assert_eq!(panel.h, t.mm(mm), "{screen:?}");
            assert_eq!(panel.bottom(), screen.bottom());
            let buttons = menu.button_rects();
            for &b in &buttons {
                assert!(b.y > panel.y && b.bottom() <= panel.bottom(), "{screen:?}: {b:?}");
                assert_eq!((b.y, b.h), (buttons[0].y, t.button_h));
            }
            let slider = menu.progress.rect();
            assert!(slider.y > panel.y + t.mm(9.0) && slider.bottom() < buttons[0].y, "{screen:?}: {slider:?}");
            // The ribbon, Search, Sun, and Battery sit in the top bar, apart, inside the screen.
            let (search, light, battery) = (menu.search_rect().unwrap(), menu.light_rect(), menu.battery_rect());
            let bookmark = menu.bookmark_rect();
            assert!(bookmark.right() <= search.x && bookmark.center().y == search.center().y);
            assert!(search.right() <= light.x && light.right() <= battery.x && battery.right() <= screen.right());
            assert!(battery.y >= 0 && battery.bottom() <= t.top_bar);
            let top_panel = menu.top_panel();
            let handle = menu.handle_rect();
            assert!(top_panel.h > t.top_bar);
            assert!(handle.y > battery.bottom() && handle.bottom() < top_panel.bottom());
            assert_eq!(handle.center().x, screen.center().x);
        }
    }

    #[test]
    fn top_bar_and_buttons_emit_their_events() {
        let t = Theme::for_dpi(300);
        let screen = Rect::new(0, 0, 1272, 1696);
        let mut menu = ReaderMenu::new(&t, screen, "Book", 10, 100, BookKind::Text, false);
        let (light, battery, search) =
            (menu.light_rect().center(), menu.battery_rect().center(), menu.search_rect().unwrap().center());
        assert!(matches!(tap(&mut menu, light), Some(MenuEvent::QuickSettings)));
        assert!(matches!(tap(&mut menu, battery), Some(MenuEvent::QuickSettings)));
        assert!(matches!(tap(&mut menu, search), Some(MenuEvent::Search)));
        // The ribbon toggles even while dimmed: a tap then says why it waits.
        let bookmark = menu.bookmark_rect().center();
        assert!(matches!(tap(&mut menu, bookmark), Some(MenuEvent::Bookmark)));
        menu.set_bookmark(true, false);
        assert!(menu.bookmark_filled() && menu.bookmark_dimmed());
        assert!(matches!(tap(&mut menu, bookmark), Some(MenuEvent::Bookmark)));
        menu.set_bookmark(false, true);
        assert!(!menu.bookmark_filled() && !menu.bookmark_dimmed());
        // Swiping down on the pull-handle area opens the Top Drawer.
        let handle = menu.handle_rect().center();
        menu.on_gesture(&Gesture::Down(handle), true);
        let swipe = Gesture::Swipe { dir: Direction::Down, from: handle, to: Point::new(handle.x, 500) };
        assert!(matches!(menu.on_gesture(&swipe, true), Some(MenuEvent::QuickSettings)));
        // Tapping the handle area doesn't count as outside.
        assert!(tap(&mut menu, handle).is_none());
        let [contents, notes, text, layout] = menu.button_rects()[..] else { panic!("four buttons") };
        // Press state is tracked in visual_state() for all four joined-pill halves.
        for (slot, rect) in [(6, contents), (7, notes), (8, text), (9, layout)] {
            menu.on_gesture(&Gesture::Down(rect.center()), true);
            assert!(menu.visual_state().0[slot], "slot {slot} should be pressed");
            menu.on_gesture(&Gesture::Cancel(rect.center()), true);
            assert!(!menu.visual_state().0[slot], "slot {slot} should clear on cancel");
        }
        assert!(matches!(tap(&mut menu, contents.center()), Some(MenuEvent::Contents)));
        assert!(matches!(tap(&mut menu, notes.center()), Some(MenuEvent::Notes)));
        assert!(matches!(tap(&mut menu, text.center()), Some(MenuEvent::Text)));
        assert!(matches!(tap(&mut menu, layout.center()), Some(MenuEvent::Layout)));
        // The page between the bars closes the menu.
        assert!(matches!(tap(&mut menu, Point::new(636, 800)), Some(MenuEvent::Close)));

        // A comic has no search and no Contents: Notes takes the first place.
        let mut comic = ReaderMenu::new(&t, screen, "Comic", 10, 100, BookKind::Comic, false);
        assert!(comic.search_rect().is_none());
        let [notes, page_view, layout] = comic.button_rects()[..] else { panic!("three buttons") };
        assert_eq!(notes.x, contents.x);
        assert!(matches!(tap(&mut comic, notes.center()), Some(MenuEvent::Notes)));
        assert!(matches!(tap(&mut comic, page_view.center()), Some(MenuEvent::Text)));
        assert!(matches!(tap(&mut comic, layout.center()), Some(MenuEvent::Layout)));
        assert_eq!(comic.bookmark_rect(), menu.search_rect().unwrap(), "the ribbon takes Search's place");
    }

    #[test]
    fn progress_label_shows_page_count_and_the_book_percent_once_known() {
        use crate::document::{PageMap, PageMapEntry};
        use crate::page_layout::PageNumbers;
        let empty = PageMap::default();
        let screen =
            PageNumbering { map: &empty, mode: PageNumbers::Screen, hidden: crate::reader::hidden::Hidden::none() };
        assert_eq!(progress_label(screen, 111, 438, Some(26), false), "112 / 438 · 26%");
        assert_eq!(progress_label(screen, 0, 438, Some(0), false), "1 / 438 · 0%");
        assert_eq!(progress_label(screen, 437, 438, Some(100), false), "438 / 438 · 100%");
        assert_eq!(progress_label(screen, 0, 0, Some(100), false), "100%");
        assert_eq!(progress_label(screen, 111, 438, None, false), "112 / 438");

        let map = PageMap {
            entries: vec![
                PageMapEntry { page: 2, label: "iv".into() },
                PageMapEntry { page: 7, label: "12".into() },
                PageMapEntry { page: 7, label: "13".into() },
                PageMapEntry { page: 20, label: "340".into() },
            ],
        };
        let book = PageNumbering { map: &map, mode: PageNumbers::Book, hidden: crate::reader::hidden::Hidden::none() };
        assert_eq!(progress_label(book, 7, 25, Some(26), false), "12–13 / 340 · 26%");
        assert_eq!(progress_label(book, 7, 25, None, false), "12–13 / 340");
        assert_eq!(progress_label(book, 2, 25, Some(5), false), "iv · 5%");
        // Before the first marker: no book label, so just the percentage (or empty while scrubbing).
        assert_eq!(progress_label(book, 0, 25, Some(2), false), "2%");
        assert_eq!(progress_label(book, 0, 25, None, false), "");
        // While pages are stale, the label is hidden in both modes.
        assert_eq!(progress_label(book, 7, 25, Some(26), true), "");
        assert_eq!(progress_label(screen, 111, 438, Some(26), true), "");
    }

    #[test]
    fn rtl_flips_progress_slider_and_chapter_chevrons() {
        let t = Theme::for_dpi(300);
        let screen = Rect::new(0, 0, 1272, 1696);
        let mut menu = ReaderMenu::new(&t, screen, "كتاب", 10, 100, BookKind::Text, true);
        assert!(menu.progress.rtl);
        let tap = |m: &mut ReaderMenu, p: Point| {
            m.on_gesture(&Gesture::Down(p), true);
            m.on_gesture(&Gesture::Tap(p), true)
        };
        let prev_center = menu.prev.rect().center();
        let next_center = menu.next.rect().center();
        assert!(matches!(tap(&mut menu, prev_center), Some(MenuEvent::Chapter(1))));
        assert!(matches!(tap(&mut menu, next_center), Some(MenuEvent::Chapter(-1))));
        let slider = menu.progress.rect();
        let left_quarter = Point::new(slider.x + slider.w / 4, slider.center().y);
        assert!(matches!(tap(&mut menu, left_quarter), Some(MenuEvent::Page(p)) if p > 50));
    }
}
