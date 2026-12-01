//! Reading Stats: the statistics files summed up for reading, in three tabs
//! under one top bar: Overview (a period's totals, the streaks, the daily
//! goal and a bar chart), Calendar and Books.
//!
//! Everything is read once, when the screen opens or the day changes under
//! it (`stats::aggregate::History`): switching tabs or periods, or picking a
//! goal, reads nothing from disk. Each change redraws the whole scene and
//! `FrameDiff` refreshes only what changed, with `Ui`; nothing here forces a
//! refresh. A goal picked is saved to `Settings::daily_reading_goal_mins` at
//! once.

mod overview;

use crate::geom::Rect;
use crate::gfx::{HAlign, Icon};
use crate::screens::{Action, EventCx, RelayoutState, Screen};
use crate::stats::Day;
use crate::stats::aggregate::{History, Period};
use crate::store::Store;
use crate::ui::gesture::Gesture;
use crate::ui::theme::{INK2, INK3, Theme};
use crate::ui::widget::DrawCx;
use crate::ui::widgets::{Segmented, TopBar};
use overview::Overview;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Overview,
    Calendar,
    Books,
}
impl Tab {
    const ALL: [Tab; 3] = [Tab::Overview, Tab::Calendar, Tab::Books];
    const LABELS: [&str; 3] = ["Overview", "Calendar", "Books"];
}

/// What an open Reading Stats screen shows, kept across a turn of the
/// display.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Resume {
    pub tab: Tab,
    pub period: Period,
    pub goal_picker: bool,
}

pub struct StatsScreen {
    store: Store,
    history: History,
    top_bar: TopBar,
    tabs: Segmented,
    tab: Tab,
    /// Everything under the tabs.
    body: Rect,
    overview: Overview,
}

impl StatsScreen {
    pub fn new(t: &Theme, screen: Rect, store: Store) -> Self {
        Self::load(t, screen, store, today())
    }

    /// As it was before the display turned.
    pub fn resume(t: &Theme, screen: Rect, store: Store, resume: &Resume) -> Self {
        let mut s = Self::new(t, screen, store);
        s.set_tab(resume.tab);
        s.overview.show(resume.period);
        s.overview.picker = resume.goal_picker;
        s
    }

    fn load(t: &Theme, screen: Rect, store: Store, today: Day) -> Self {
        let started = std::time::Instant::now();
        let history = History::load(&store.root(), today);
        log::debug!("reading stats loaded in {:?}", started.elapsed());
        let goal = store.settings().daily_reading_goal_mins;
        let mut s = Self {
            overview: Overview::new(history.period(crate::stats::aggregate::Span::Week), goal),
            store,
            history,
            top_bar: TopBar::new("Reading stats", true),
            tabs: Segmented::texts(&Tab::LABELS, 0),
            tab: Tab::Overview,
            body: Rect::default(),
        };
        s.place(t, screen);
        s
    }

    fn place(&mut self, t: &Theme, screen: Rect) {
        self.top_bar.place(screen, t);
        let compact = compact(t, screen);
        let top = t.top_bar + t.mm(if compact { 2.0 } else { 2.6 });
        let tabs = Rect::new(screen.x + t.margin, top, screen.w - 2 * t.margin, t.mm(if compact { 7.8 } else { 8.5 }));
        self.tabs.place(tabs);
        let body_y = tabs.bottom() + t.mm(if compact { 1.8 } else { 2.6 });
        self.body = Rect::new(tabs.x, body_y, tabs.w, screen.bottom() - t.mm(3.2) - body_y);
        self.overview.place(t, self.body, screen);
    }

    fn set_tab(&mut self, tab: Tab) {
        self.tab = tab;
        self.tabs.selected = Tab::ALL.iter().position(|&t| t == tab).unwrap_or(0);
    }

    fn save_goal(&mut self, goal: u32, cx: &mut EventCx) {
        if let Err(e) = self.store.update_settings(|s| s.daily_reading_goal_mins = goal) {
            log::error!("saving the daily reading goal: {e:#}");
            cx.toast("Couldn't save the goal", None);
        }
    }
}

impl Screen for StatsScreen {
    fn allows_top_drawer(&self) -> bool {
        true
    }

    fn can_auto_turn(&self) -> bool {
        true
    }

    fn relayout_state(&self, state: &mut RelayoutState) {
        state.in_stats =
            Some(Resume { tab: self.tab, period: self.overview.period, goal_picker: self.overview.picker });
    }

    fn draw(&mut self, cx: &mut DrawCx) {
        self.top_bar.draw(cx);
        self.tabs.draw(cx);
        if self.history.is_empty() {
            draw_empty(cx, self.body);
            return;
        }
        match self.tab {
            Tab::Overview => self.overview.draw(cx, &self.history),
            Tab::Calendar | Tab::Books => cx.paragraph(
                "Coming soon.",
                cx.theme.body.gray(INK2),
                self.body.center_box(self.body.w, cx.theme.target),
                HAlign::Center,
            ),
        }
    }

    fn on_gesture(&mut self, g: Gesture, cx: &mut EventCx) -> Action {
        if self.top_bar.on_gesture(&g) {
            return Action::Pop;
        }
        if let Some(i) = self.tabs.on_gesture(&g) {
            self.tab = Tab::ALL[i];
        }
        if self.tab == Tab::Overview
            && !self.history.is_empty()
            && let Some(goal) = self.overview.on_gesture(&g, &self.history)
        {
            self.save_goal(goal, cx);
        }
        cx.redraw();
        Action::None
    }

    /// Reads the files again after midnight passed, back to the current
    /// period: "today" moved.
    fn on_wake(&mut self, _now: std::time::Instant) {
        let today = today();
        if today != self.history.today() {
            self.history = History::load(&self.store.root(), today);
            self.overview.show(self.history.period(self.overview.period.span));
        }
    }
}

/// Today, or the UTC day while the clock isn't set.
fn today() -> Day {
    Day::today().unwrap_or_else(|| Day::of(crate::update::unix_now(), 0))
}

/// A 6" screen in either orientation: tighter spacing and type.
fn compact(t: &Theme, screen: Rect) -> bool {
    screen.w < t.mm(100.0) || screen.h < t.mm(100.0)
}

/// Before anything was read or finished.
fn draw_empty(cx: &mut DrawCx, body: Rect) {
    let t = cx.theme;
    let icon = t.mm(10.0);
    let text_w = body.w.min(t.mm(66.0));
    let heading = t.heading.line_height().round() as i32;
    let note = "Open a book and read a few pages. Your reading time, streaks and history will appear here.";
    let note_h = 3 * t.body.line_height().round() as i32;
    let gap = t.mm(2.2);
    let mut y = body.y + (body.h - icon - heading - note_h - 2 * gap) / 2;
    cx.icon(Icon::BarChart, Rect::new(body.x, y, body.w, icon), icon, INK3);
    y += icon + gap;
    cx.line("No reading stats yet", t.heading, Rect::new(body.x, y, body.w, heading), HAlign::Center);
    y += heading + gap;
    cx.paragraph(note, t.body.gray(INK2), Rect::new(body.center().x - text_w / 2, y, text_w, note_h), HAlign::Center);
}

/// `6 h 12 min`, `45 min`, `0 min`.
fn duration(secs: u64) -> String {
    match secs {
        0 => "0 min".into(),
        secs => crate::reader::speed::format_duration(secs as f32),
    }
}

/// Home's card: `38 min`, `4h 10m`, `2h`.
pub fn short_duration(secs: u64) -> String {
    let mins = (secs + 30) / 60;
    match (mins / 60, mins % 60) {
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h}h"),
        (h, m) => format!("{h}h {m}m"),
    }
}

/// `11,020`.
fn grouped(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
pub(super) fn fit_samples(t: &Theme, screen: Rect, _text: &mut crate::gfx::TextRenderer) -> Vec<crate::ui::fit::Parts> {
    overview::fit_samples(t, screen)
}

#[cfg(test)]
mod tests;
