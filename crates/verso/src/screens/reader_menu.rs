//! The centre-tap menu. Controls use the shared toolkit.
use crate::geom::Rect;
use crate::gfx::{HAlign, Icon};
use crate::ui::gesture::{Direction, Gesture};
use crate::ui::theme::{INK, INK2, LINE, PAPER, Theme};
use crate::ui::widget::{DrawCx, Press, PressEvent};
use crate::ui::widgets::{Button, ButtonKind, IconButton, Slider, SliderEvent, TopBar};
use std::time::{Duration, Instant};

/// How long after a swipe opens the menu new touches on it don't count.
const SWIPE_SETTLE: Duration = Duration::from_millis(250);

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
    /// None for a comic.
    contents: Option<Button>,
    notes: Button,
    text: Button,
    layout: Button,
    outside: bool,
    /// Touches that start before this are ignored (see `opened_by_swipe`).
    settled_at: Option<Instant>,
    ignoring: bool,
}
impl ReaderMenu {
    pub fn new(t: &Theme, screen: Rect, title: &str, page: usize, pages: usize, kind: BookKind) -> Self {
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
        let mut progress = Slider::new(0.0, pages.saturating_sub(1) as f32, 1.0, page as f32);
        progress.place(Rect::new(m + t.target, scrub_y, screen.w - 2 * m - 2 * t.target, t.mm(6.0)), t);
        let chevron_y = progress.rect().center().y - t.target / 2;
        let mut prev = IconButton::new(Icon::ChevronLeft);
        prev.place(Rect::new(m, chevron_y, t.target, t.target));
        let mut next = IconButton::new(Icon::ChevronRight);
        next.place(Rect::new(screen.right() - m - t.target, chevron_y, t.target, t.target));
        let gap = t.mm(2.4);
        let labels = labels(kind);
        let count = labels.len() as i32;
        let width = (screen.w - 2 * m - (count - 1) * gap) / count;
        let mut buttons = labels.into_iter().enumerate().map(|(i, label)| {
            let mut b = Button::new(label, ButtonKind::Secondary);
            b.place(Rect::new(m + i as i32 * (width + gap), buttons_y, width, t.button_h), t);
            b
        });
        let contents = (kind != BookKind::Comic).then(|| buttons.next().unwrap());
        let [notes, text, layout] = std::array::from_fn(|_| buttons.next().unwrap());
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
            contents,
            notes,
            text,
            layout,
            outside: false,
            settled_at: None,
            ignoring: false,
        }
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
        let contents = self.contents.as_ref().map(Button::rect);
        contents.into_iter().chain([self.notes.rect(), self.text.rect(), self.layout.rect()]).collect()
    }
    /// `percent` is the book percentage of the slider's page, once that page
    /// is on screen (while scrubbing elsewhere, only the page number shows).
    pub fn draw(&mut self, cx: &mut DrawCx, chapter: &str, pages: usize, percent: Option<u32>, pages_ready: bool) {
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
        if let Some(battery) = cx.battery {
            let label = format!("{}%", battery.percent.min(100));
            let w = t.mm(5.4) + t.mm(0.8) + cx.text.width(&label, t.small).ceil() as i32 + 2;
            let bar = self.top.rect();
            let rect = Rect::new(self.battery.right() - w, bar.y, w, bar.h);
            cx.battery_indicator(rect);
        }
        let h = self.handle;
        cx.canvas.fill_rounded_rect(h, h.h as f32 / 2.0, LINE);
        cx.fill(self.panel, PAPER);
        cx.hline(self.panel.y, 0, self.panel.right(), t.border, INK);
        let progress = progress_label(self.progress.value as usize, pages, percent);
        cx.line(chapter, t.body, Rect { w: self.info.w - t.mm(36.0), ..self.info }, HAlign::Left);
        cx.line(&progress, t.small.gray(INK2), self.info, HAlign::Right);
        if pages_ready {
            self.progress.draw(cx);
        } else {
            cx.line("Laying out…", t.small.gray(INK2), self.progress.bounds(), HAlign::Center);
        }
        self.prev.draw(cx);
        self.next.draw(cx);
        if let Some(contents) = &mut self.contents {
            contents.draw(cx);
        }
        self.notes.draw(cx);
        self.text.draw(cx);
        self.layout.draw(cx);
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
                self.contents.as_ref().is_some_and(Button::is_pressed),
                self.notes.is_pressed(),
                self.text.is_pressed(),
                self.layout.is_pressed(),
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
        if let Some(contents) = &mut self.contents
            && contents.on_gesture(g)
        {
            return Some(MenuEvent::Contents);
        }
        if self.notes.on_gesture(g) {
            return Some(MenuEvent::Notes);
        }
        if self.text.on_gesture(g) {
            return Some(MenuEvent::Text);
        }
        if self.layout.on_gesture(g) {
            return Some(MenuEvent::Layout);
        }
        if self.prev.on_gesture(g) {
            return Some(MenuEvent::Chapter(-1));
        }
        if self.next.on_gesture(g) {
            return Some(MenuEvent::Chapter(1));
        }
        if pages_ready && let Some(SliderEvent::Released(v)) = self.progress.on_gesture(g) {
            return Some(MenuEvent::Page(v as usize));
        }
        None
    }
}

/// The bottom buttons' labels.
fn labels(kind: BookKind) -> Vec<&'static str> {
    match kind {
        BookKind::Text => vec!["Contents", "Notes", "Text", "Layout"],
        BookKind::Pdf => vec!["Contents", "Notes", "Page view", "Layout"],
        BookKind::Comic => vec!["Notes", "Page view", "Layout"],
    }
}

/// `"{page} / {pages} · {percent}%"` for the zero-based `page`, or just
/// `"{page} / {pages}"` while its percentage isn't known.
fn progress_label(page: usize, pages: usize, percent: Option<u32>) -> String {
    let pages = pages.max(1);
    let page = (page + 1).min(pages);
    match percent {
        Some(percent) => format!("{page} / {pages} · {percent}%"),
        None => format!("{page} / {pages}"),
    }
}

/// The menu's two panels, for `screens/fit_tests.rs`.
#[cfg(test)]
pub(super) fn fit_samples(t: &Theme, screen: Rect) -> Vec<crate::ui::fit::Parts> {
    use crate::ui::fit::Parts;
    let m = ReaderMenu::new(t, screen, "A long book title that will not fit the top bar", 10, 100, BookKind::Text);
    let mut buttons = vec![m.prev.rect(), m.progress.bounds(), m.next.rect()];
    buttons.extend(m.button_rects());
    let top = [m.bookmark.rect(), m.search.as_ref().unwrap().rect(), m.light.rect(), m.battery];
    vec![Parts::new("ReaderMenu top", m.top_panel, top), Parts::new("ReaderMenu", m.panel, buttons)]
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
    fn button_labels_fit_whole_on_six_inch_and_large_screens() {
        let mut text = crate::gfx::TextRenderer::new();
        for (w, h, dpi) in [(600, 800, 167), (800, 600, 167), (1072, 1448, 300), (1860, 2480, 300)] {
            let t = Theme::for_dpi(dpi);
            let menu = ReaderMenu::new(&t, Rect::new(0, 0, w, h), "Book", 10, 100, BookKind::Text);
            let rects = menu.button_rects();
            let pdf = (rects[2], labels(BookKind::Pdf)[2]);
            for (rect, label) in rects.into_iter().zip(labels(BookKind::Text)).chain([pdf]) {
                let (style, pad) = crate::ui::widgets::button::fit_label(&mut text, label, t.button, rect.w, &t);
                let width = text.width(label, style);
                assert!(width <= (rect.w - 2 * pad) as f32, "{w}x{h}: {label} is {width} px in {rect:?}");
                assert!(style.size >= (t.button.size * 0.85).floor(), "{w}x{h}: {label}");
                assert!(rect.h >= t.target.min(t.button_h), "{w}x{h}");
            }
        }
    }

    #[test]
    fn panel_is_slimmer_and_holds_four_equal_buttons_in_both_orientations() {
        let t = Theme::for_dpi(300);
        for (screen, mm) in [(Rect::new(0, 0, 1272, 1696), 36.5), (Rect::new(0, 0, 1696, 1272), 35.0)] {
            let menu = ReaderMenu::new(&t, screen, "Book", 10, 100, BookKind::Text);
            let panel = menu.panel();
            assert_eq!(panel.h, t.mm(mm), "{screen:?}");
            assert_eq!(panel.bottom(), screen.bottom());
            let buttons = menu.button_rects();
            for &b in &buttons {
                assert!(b.y > panel.y && b.bottom() <= panel.bottom(), "{screen:?}: {b:?}");
                assert_eq!((b.y, b.w, b.h), (buttons[0].y, buttons[0].w, t.button_h));
            }
            for pair in buttons.windows(2) {
                assert!(pair[0].right() < pair[1].x);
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
        let mut menu = ReaderMenu::new(&t, screen, "Book", 10, 100, BookKind::Text);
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
        assert!(matches!(tap(&mut menu, contents.center()), Some(MenuEvent::Contents)));
        assert!(matches!(tap(&mut menu, notes.center()), Some(MenuEvent::Notes)));
        assert!(matches!(tap(&mut menu, text.center()), Some(MenuEvent::Text)));
        assert!(matches!(tap(&mut menu, layout.center()), Some(MenuEvent::Layout)));
        // The page between the bars closes the menu.
        assert!(matches!(tap(&mut menu, Point::new(636, 800)), Some(MenuEvent::Close)));

        // A comic has no search and no Contents: Notes takes the first place.
        let mut comic = ReaderMenu::new(&t, screen, "Comic", 10, 100, BookKind::Comic);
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
        assert_eq!(progress_label(111, 438, Some(26)), "112 / 438 · 26%");
        assert_eq!(progress_label(0, 438, Some(0)), "1 / 438 · 0%");
        assert_eq!(progress_label(437, 438, Some(100)), "438 / 438 · 100%");
        assert_eq!(progress_label(0, 0, Some(100)), "1 / 1 · 100%");
        assert_eq!(progress_label(111, 438, None), "112 / 438");
    }
}
