//! `SettingsPage`: a settings page as a screen on the app stack. It draws
//! the top bar (back, title, battery), builds and lays out the page's rows
//! on every draw (`layout::page`), keeps their widgets by `RowId` so that
//! pressed states survive the rebuild, and hands touches back to the page
//! as row events. It turns with the screen when nothing would be lost
//! (no overlay, nothing pending), and notes its page for the rebuild.
//! Opened from a search result, it marks the row found with a bar in the
//! margin until the next touch.
use std::collections::HashMap;
use std::time::Instant;

use crate::geom::Rect;
use crate::gfx::{HAlign, TextRenderer};
use crate::platform::TextInput;
use crate::screens::{Action, EventCx, RelayoutState, Screen};
use crate::store::Store;
use crate::ui::gesture::Gesture;
use crate::ui::theme::{INK, INK2, Theme};
use crate::ui::widget::DrawCx;
use crate::ui::widgets::{Button, List, ListEvent, Segment, Segmented, Toggle, TopBar, list};

use super::SettingsScreen;
use super::layout::{self, PageLayout, Placed};
use super::model::{Face, Kind, Opt, Page, Row, RowEvent, RowId, Section};

pub(super) struct SettingsPage<P: Page> {
    top: TopBar,
    content: Rect,
    /// Landscape: the sections in two columns.
    two_columns: bool,
    store: Store,
    /// `Store::settings_saves` when last drawn.
    settings_seen: u64,
    pub(super) page: P,
    widgets: HashMap<RowId, Widget>,
    /// The rows as last drawn, for touches.
    placed: Vec<(RowId, Placed)>,
    /// The row a search result opened the page at, marked until the next
    /// touch.
    pub(super) mark: Option<RowId>,
}

enum Widget {
    Choice(Segmented),
    Switch(Toggle),
    Button(Button),
    Link(List),
}

impl<P: Page> SettingsPage<P> {
    pub(super) fn new(t: &Theme, screen: Rect, store: Store, page: P) -> Self {
        let mut top = TopBar::new(page.id().title(), true);
        top.show_battery = true;
        top.place(screen, t);
        Self {
            top,
            content: screen.split_top(t.top_bar).1.inset(t.margin),
            two_columns: screen.w > screen.h,
            settings_seen: store.settings_saves(),
            store,
            page,
            widgets: HashMap::new(),
            placed: Vec::new(),
            mark: None,
        }
    }

    /// The page's rows as they are now, and where they go.
    fn layout(&self, t: &Theme, text: &mut TextRenderer) -> (Vec<Section>, PageLayout) {
        let sections = self.page.sections();
        let page = &self.page;
        let mut custom = |id, w, text: &mut TextRenderer| page.custom_height(id, w, t, text);
        let layout = layout::page(t, text, &sections, self.content, self.two_columns, &mut custom);
        (sections, layout)
    }
}

/// The search mark beside a row: a black bar in the margin to its left.
fn mark_bar(t: &Theme, row: Rect) -> Rect {
    Rect::new(row.x - t.mm(3.0), row.y, t.mm(1.0), row.h)
}

/// What a choice's option shows on its segment.
fn segment(option: &Opt) -> Segment {
    match option.face {
        Face::Text => Segment::Text(option.name.to_owned()),
        Face::Swatch(tint) => Segment::Swatch(tint),
    }
}

/// `widget` (made when missing or of another kind) set to show `row`, and
/// placed; None for a custom or note row.
fn update(widget: Option<Widget>, row: &Row, placed: &Placed, t: &Theme) -> Option<Widget> {
    Some(match (&row.kind, widget) {
        (Kind::Choice { options, selected, proportional }, widget) => {
            let shows = |item: &Segment, o: &Opt| match (item, o.face) {
                (Segment::Text(text), Face::Text) => text == o.name,
                (Segment::Swatch(tint), Face::Swatch(face)) => *tint == face,
                _ => false,
            };
            let same = |s: &Segmented| {
                s.is_proportional() == *proportional
                    && s.items.len() == options.len()
                    && s.items.iter().zip(options).all(|(i, o)| shows(i, o))
            };
            let mut s = match widget {
                Some(Widget::Choice(s)) if same(&s) => s,
                _ => {
                    let s = Segmented::new(options.iter().map(segment).collect(), 0);
                    if *proportional { s.proportional() } else { s }
                }
            };
            s.selected = selected.unwrap_or(options.len());
            s.disabled = if row.enabled { Vec::new() } else { (0..options.len()).collect() };
            s.place(placed.control);
            Widget::Choice(s)
        }
        (&Kind::Switch { on }, widget) => {
            let mut toggle = match widget {
                Some(Widget::Switch(toggle)) => toggle,
                _ => Toggle::new(on),
            };
            (toggle.on, toggle.enabled) = (on, row.enabled);
            toggle.place(placed.control.right(), placed.control.center().y, t);
            Widget::Switch(toggle)
        }
        (&Kind::Button { kind }, widget) => {
            let mut button = match widget {
                Some(Widget::Button(button)) => button,
                _ => Button::new(row.label.clone(), kind),
            };
            (button.kind, button.enabled) = (kind, row.enabled);
            button.label.clone_from(&row.label);
            button.place(placed.control, t);
            Widget::Button(button)
        }
        (Kind::Link { value, sub }, widget) => {
            let mut link = match widget {
                Some(Widget::Link(link)) => link,
                _ => List::new(vec![list::Row::new("").chevron()]),
            };
            let shown = &mut link.rows[0];
            shown.label.clone_from(&row.label);
            (shown.value, shown.sub, shown.enabled) = (value.clone(), sub.clone(), row.enabled);
            link.place(placed.control, placed.control.h, 0);
            Widget::Link(link)
        }
        (Kind::Note | Kind::Custom, _) => return None,
    })
}

impl<P: Page> Screen for SettingsPage<P> {
    fn name(&self) -> &'static str {
        self.page.id().title()
    }

    fn on_return(&mut self, cx: &mut EventCx) {
        self.page.on_return(cx);
        cx.redraw();
    }

    fn relayout_state(&self, state: &mut RelayoutState) {
        state.settings.push(SettingsScreen::Page(self.page.id()));
    }

    /// The page comes back as it is (`relayout_state`), but an overlay,
    /// typed text or pending work would be lost.
    fn can_auto_turn(&self) -> bool {
        !self.page.has_overlay() && !self.page.has_pending_work() && self.page.can_auto_turn()
    }

    fn draw(&mut self, cx: &mut DrawCx) {
        let t = cx.theme;
        // A long title gives way to its short one where it doesn't fit
        // beside the battery.
        let id = self.page.id();
        let room = self.top.rect().w - 2 * t.margin - t.target + t.mm(1.0) - t.mm(32.0);
        let fits = cx.text.width(id.title(), t.title) <= room as f32;
        self.top.title = if fits { id.title() } else { id.short_title() }.into();
        self.top.draw(cx);
        self.settings_seen = self.store.settings_saves();
        let (sections, layout) = self.layout(t, cx.text);
        for (label, rect) in &layout.labels {
            cx.section_label(label, *rect);
        }
        self.placed.clear();
        for (row, placed) in sections.iter().flat_map(|s| &s.rows).zip(&layout.rows) {
            self.placed.push((row.id, *placed));
            match row.kind {
                Kind::Choice { .. } => cx.section_label(&row.label, placed.label),
                // On two lines when it needs them.
                Kind::Switch { .. } if cx.text.width(&row.label, t.body) > placed.label.w as f32 => {
                    cx.paragraph(&row.label, t.body, placed.label, HAlign::Left);
                }
                Kind::Switch { .. } => cx.line(&row.label, t.body, placed.label, HAlign::Left),
                Kind::Button { .. } | Kind::Link { .. } | Kind::Note => {}
                Kind::Custom => self.page.draw_custom(row.id, placed.control, cx),
            }
            if let Some(widget) = update(self.widgets.remove(row.id), row, placed, t) {
                match &widget {
                    Widget::Choice(s) => s.draw(cx),
                    Widget::Switch(toggle) => toggle.draw(cx),
                    Widget::Button(button) => button.draw(cx),
                    Widget::Link(link) => link.draw(cx),
                }
                self.widgets.insert(row.id, widget);
            }
            if let Some(note) = &row.note {
                cx.paragraph(note, t.small.gray(INK2), placed.note, HAlign::Left);
            }
        }
        if let Some((_, placed)) = self.placed.iter().find(|(id, _)| Some(*id) == self.mark) {
            cx.fill(mark_bar(t, placed.rect), INK);
        }
        if self.page.has_overlay() {
            self.page.draw_overlay(cx);
        }
    }

    /// Pages have no pages of their own; an overlay may.
    fn on_key(&mut self, key: crate::platform::KeyAction, cx: &mut EventCx) -> Action {
        if self.page.has_overlay() {
            self.page.overlay_key(key, cx);
        }
        Action::None
    }

    fn on_gesture(&mut self, g: Gesture, cx: &mut EventCx) -> Action {
        cx.redraw();
        self.mark = None;
        if self.page.has_overlay() {
            return self.page.overlay_gesture(&g, cx);
        }
        if self.top.on_gesture(&g) {
            return Action::Pop;
        }
        for i in 0..self.placed.len() {
            let (id, placed) = self.placed[i];
            let event = match self.widgets.get_mut(id) {
                Some(Widget::Choice(s)) => s.on_gesture(&g).map(RowEvent::Choose),
                Some(Widget::Switch(toggle)) => toggle.on_gesture(&g).map(RowEvent::Switch),
                Some(Widget::Button(button)) => button.on_gesture(&g).then_some(RowEvent::Tap),
                Some(Widget::Link(link)) => {
                    matches!(link.on_gesture(&g), Some(ListEvent::Tapped(_))).then_some(RowEvent::Tap)
                }
                None if placed.control.h == 0 => None,
                None => match self.page.custom_gesture(id, placed.control, &g, cx) {
                    Action::None => None,
                    action => return action,
                },
            };
            if let Some(event) = event {
                return self.page.on_row(id, event, cx);
            }
        }
        Action::None
    }

    fn on_text_input(&mut self, input: &TextInput, cx: &mut EventCx) -> bool {
        self.page.on_text_input(input, cx)
    }

    /// Settings saved elsewhere (the Top Drawer, Wi-Fi transfer) show at once.
    fn on_background(&mut self, cx: &mut EventCx) {
        self.page.on_background(cx);
        if self.store.settings_saves() != self.settings_seen {
            cx.redraw();
        }
    }

    fn deadline(&self) -> Option<Instant> {
        self.page.deadline()
    }

    fn on_tick(&mut self, cx: &mut EventCx) -> Action {
        self.page.on_tick(cx)
    }

    fn on_sleep(&mut self) {
        self.page.on_sleep();
    }

    fn has_pending_work(&self) -> bool {
        self.page.has_pending_work()
    }

    fn run_pending_work(&mut self, cx: &mut EventCx) -> Action {
        self.page.run_pending_work(cx)
    }

    fn busy(&self) -> bool {
        self.page.busy()
    }

    fn exit_refused(&mut self) {
        self.page.exit_refused();
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::ui::fit::text_h;

    pub(in crate::screens::settings) fn draw(s: &mut dyn Screen, t: &Theme, screen: Rect) -> crate::gfx::Canvas {
        use crate::gfx::{Canvas, IconRenderer};
        let (mut canvas, mut text, mut icons) =
            (Canvas::new(screen.w as u32, screen.h as u32), TextRenderer::new(), IconRenderer::default());
        s.draw(&mut DrawCx::new(&mut canvas, &mut text, &mut icons, t, &mut vec![]));
        canvas
    }

    /// Runs `f` with an event context; the toast it left.
    pub(in crate::screens::settings) fn with_cx(
        t: &Theme,
        screen: Rect,
        needs_redraw: &mut bool,
        f: impl FnOnce(&mut EventCx),
    ) -> Option<String> {
        let mut toast = None;
        let mut cx = EventCx {
            theme: t,
            screen,
            now: Instant::now(),
            toast: &mut toast,
            forced: &mut vec![],
            needs_redraw,
            swipe: &mut None,
            battery: None,
            dark: false,
        };
        f(&mut cx);
        toast.map(|t| t.text)
    }

    /// The top bar's back arrow.
    pub(in crate::screens::settings) fn back(t: &Theme) -> Rect {
        Rect::new(t.margin + t.target / 2 - t.mm(2.0), t.top_bar / 2, 1, 1)
    }

    pub(in crate::screens::settings) fn env(store: &Store) -> super::super::Env {
        super::super::Env { store: store.clone(), waker: crate::platform::Waker::new(|| {}), open_book: None }
    }

    /// Hands `s` the workers' news until it's no longer busy, as the main
    /// loop would; the last toast.
    pub(in crate::screens::settings) fn settle(s: &mut dyn Screen, t: &Theme, screen: Rect) -> Option<String> {
        let mut toast = None;
        for _ in 0..1000 {
            let mut cx = EventCx {
                theme: t,
                screen,
                now: Instant::now(),
                toast: &mut toast,
                forced: &mut vec![],
                needs_redraw: &mut false,
                swipe: &mut None,
                battery: None,
                dark: false,
            };
            s.on_background(&mut cx);
            if !s.busy() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        toast.map(|t| t.text)
    }

    /// A tap in the middle of `rect`: what it did, and its toast.
    pub(in crate::screens::settings) fn tap(
        s: &mut dyn Screen,
        t: &Theme,
        screen: Rect,
        rect: Rect,
    ) -> (Action, Option<String>) {
        let mut toast = None;
        let mut cx = EventCx {
            theme: t,
            screen,
            now: Instant::now(),
            toast: &mut toast,
            forced: &mut vec![],
            needs_redraw: &mut false,
            swipe: &mut None,
            battery: None,
            dark: false,
        };
        s.on_gesture(Gesture::Down(rect.center()), &mut cx);
        let action = s.on_gesture(Gesture::Tap(rect.center()), &mut cx);
        (action, toast.map(|t| t.text))
    }

    impl<P: Page> SettingsPage<P> {
        /// Where row `id`'s control was last drawn: its segments, switch,
        /// button or custom area.
        pub(in crate::screens::settings) fn control(&self, id: RowId) -> Rect {
            match self.widgets.get(id) {
                Some(Widget::Choice(s)) => s.rect(),
                Some(Widget::Switch(toggle)) => toggle.rect(),
                Some(Widget::Button(button)) => button.rect(),
                Some(Widget::Link(link)) => link.row_rect(0),
                None => self.placed.iter().find(|(row, _)| *row == id).map(|(_, p)| p.control).unwrap(),
            }
        }

        /// The rows shown now, by id.
        pub(in crate::screens::settings) fn row_ids(&self) -> Vec<RowId> {
            self.page.sections().iter().flat_map(|s| s.rows.iter().map(|r| r.id)).collect()
        }

        /// What doesn't fit, one line per broken rule: every row inside
        /// the content area and clear of the others, touch areas inside the
        /// margins and apart, and every note with room for its text.
        pub(in crate::screens::settings) fn fit_errors(&self, t: &Theme, screen: Rect) -> Vec<String> {
            let mut text = TextRenderer::new();
            let (sections, layout) = self.layout(t, &mut text);
            let name = self.page.id().title();
            let mut errors = Vec::new();
            let mut fail = |what: String| errors.push(format!("{name} at {}x{}: {what}", screen.w, screen.h));
            let margins = screen.inset(t.margin);
            let mut targets: Vec<Rect> = Vec::new();
            let rows: Vec<_> = sections.iter().flat_map(|s| &s.rows).zip(&layout.rows).collect();
            for (i, &(row, placed)) in rows.iter().enumerate() {
                if !self.content.contains_rect(&placed.rect) {
                    fail(format!("{} {:?} leaves the content area {:?}", row.id, placed.rect, self.content));
                }
                if let Some((other, _)) = rows[i + 1..].iter().find(|(_, p)| p.rect.intersect(&placed.rect).is_some()) {
                    fail(format!("{} and {} overlap", row.id, other.id));
                }
                let target = match row.kind {
                    Kind::Switch { .. } => {
                        let mut toggle = Toggle::new(false);
                        toggle.place(placed.control.right(), placed.control.center().y, t);
                        Some(toggle.rect().at_least(t.target, t.target))
                    }
                    Kind::Note => None,
                    _ => Some(placed.control),
                };
                if let Some(target) = target {
                    if !margins.contains_rect(&Rect { y: margins.y, h: 1, ..target }) {
                        fail(format!("{} {target:?} leaves the margins", row.id));
                    }
                    if let Some(other) = targets.iter().find(|o| o.intersect(&target).is_some()) {
                        fail(format!("{} {target:?} overlaps {other:?}", row.id));
                    }
                    targets.push(target);
                }
                if let Kind::Choice { options, proportional, .. } = &row.kind {
                    let mut s = Segmented::new(options.iter().map(segment).collect(), 0);
                    if *proportional {
                        s = s.proportional();
                    }
                    s.place(placed.control);
                    for (option, seg) in options.iter().zip(s.segments()) {
                        if matches!(option.face, Face::Text) && !Segmented::label_fits(t, &mut text, option.name, seg) {
                            fail(format!("{}'s option {:?} doesn't fit {}x{} px", row.id, option.name, seg.w, seg.h));
                        }
                    }
                }
                if let Some(note) = &row.note {
                    let needed = text_h(&mut text, note, t.small, placed.note.w);
                    if needed > placed.note.h {
                        fail(format!("{}'s note needs {needed} px, it has {}", row.id, placed.note.h));
                    }
                }
            }
            errors
        }
    }
}
