//! `SettingsPage`: a settings page as a screen on the app stack. It draws
//! the top bar (back, title, battery), builds and lays out the page's rows
//! on every draw (`layout::page`), keeps their widgets by `RowId` so that
//! pressed states survive the rebuild, and hands touches back to the page
//! as row events.
use std::collections::HashMap;

use crate::geom::Rect;
use crate::gfx::{HAlign, TextRenderer};
use crate::platform::TextInput;
use crate::screens::{Action, EventCx, Screen};
use crate::store::Store;
use crate::ui::gesture::Gesture;
use crate::ui::theme::{INK2, Theme};
use crate::ui::widget::DrawCx;
use crate::ui::widgets::{Button, Segment, Segmented, Toggle, TopBar};

use super::layout::{self, PageLayout, Placed};
use super::model::{Kind, Page, Row, RowEvent, RowId, Section};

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
}

enum Widget {
    Choice(Segmented),
    Switch(Toggle),
    Button(Button),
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

/// `widget` (made when missing or of another kind) set to show `row`, and
/// placed; None for a custom row.
fn update(widget: Option<Widget>, row: &Row, placed: &Placed, t: &Theme) -> Option<Widget> {
    Some(match (&row.kind, widget) {
        (Kind::Choice { options, selected }, widget) => {
            let same = |s: &Segmented| {
                s.items.len() == options.len()
                    && s.items.iter().zip(options).all(|(item, o)| matches!(item, Segment::Text(text) if text == o))
            };
            let mut s = match widget {
                Some(Widget::Choice(s)) if same(&s) => s,
                _ => Segmented::texts(options, 0),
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
        (Kind::Custom, _) => return None,
    })
}

impl<P: Page> Screen for SettingsPage<P> {
    fn name(&self) -> &'static str {
        self.page.id().title()
    }

    fn on_return(&mut self, cx: &mut EventCx) {
        cx.redraw();
    }

    fn draw(&mut self, cx: &mut DrawCx) {
        let t = cx.theme;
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
                Kind::Button { .. } => {}
                Kind::Custom => self.page.draw_custom(row.id, placed.control, cx),
            }
            if let Some(widget) = update(self.widgets.remove(row.id), row, placed, t) {
                match &widget {
                    Widget::Choice(s) => s.draw(cx),
                    Widget::Switch(toggle) => toggle.draw(cx),
                    Widget::Button(button) => button.draw(cx),
                }
                self.widgets.insert(row.id, widget);
            }
            if let Some(note) = &row.note {
                cx.paragraph(note, t.small.gray(INK2), placed.note, HAlign::Left);
            }
        }
        if self.page.has_overlay() {
            self.page.draw_overlay(cx);
        }
    }

    fn on_gesture(&mut self, g: Gesture, cx: &mut EventCx) -> Action {
        cx.redraw();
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
}

#[cfg(test)]
pub(super) mod tests {
    use std::time::Instant;

    use super::*;
    use crate::ui::fit::text_h;

    pub(in crate::screens::settings) fn draw<P: Page>(s: &mut SettingsPage<P>, t: &Theme, screen: Rect) {
        use crate::gfx::{Canvas, IconRenderer};
        let (mut canvas, mut text, mut icons) =
            (Canvas::new(screen.w as u32, screen.h as u32), TextRenderer::new(), IconRenderer::default());
        s.draw(&mut DrawCx::new(&mut canvas, &mut text, &mut icons, t, &mut vec![]));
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
                        toggle.rect().at_least(t.target, t.target)
                    }
                    _ => placed.control,
                };
                if !margins.contains_rect(&Rect { y: margins.y, h: 1, ..target }) {
                    fail(format!("{} {target:?} leaves the margins", row.id));
                }
                if let Some(other) = targets.iter().find(|o| o.intersect(&target).is_some()) {
                    fail(format!("{} {target:?} overlaps {other:?}", row.id));
                }
                targets.push(target);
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
