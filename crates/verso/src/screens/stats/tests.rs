use super::overview::period_label;
use super::*;
use crate::geom::Point;
use crate::gfx::{Canvas, IconRenderer, TextRenderer};
use crate::platform::{RefreshMode, Update};
use crate::stats::store::{self as files, ReadingSession, Year};
use crate::ui::damage::{FrameDiff, plan};
use crate::ui::theme::PAPER;

const PORTRAIT: Rect = Rect::new(0, 0, 1272, 1696);

fn day(text: &str) -> Day {
    Day::parse(text).unwrap()
}

/// A Reading Stats screen over sessions of `(date, minutes)` on Tuesday
/// 1 December 2026, and its data folder.
fn screen_with(sessions: &[(&str, u64)], t: &Theme, screen: Rect) -> (tempfile::TempDir, StatsScreen) {
    let dir = tempfile::tempdir().unwrap();
    let mut years: std::collections::BTreeMap<i32, Year> = Default::default();
    for (i, &(date, mins)) in sessions.iter().enumerate() {
        let start = day(date).start(0) + 9 * 3600;
        let session = ReadingSession {
            id: i as u64,
            book_id: "a".into(),
            date: date.into(),
            start,
            end: start + mins * 60,
            secs: mins * 60,
            pages: mins,
            ..Default::default()
        };
        years.entry(day(date).year()).or_default().sessions.push(session);
    }
    std::fs::create_dir_all(files::dir(dir.path())).unwrap();
    for (year, file) in years {
        crate::store::atomic(&files::dir(dir.path()).join(format!("{year}.json")), &file).unwrap();
    }
    let store = Store::at(dir.path().to_path_buf());
    let s = StatsScreen::load(t, screen, store, day("2026-12-01"));
    (dir, s)
}

/// An empty screen laid out for `screen`, for fit checks: nothing is ever
/// read or written in its folder.
pub(super) fn sample(t: &Theme, screen: Rect) -> StatsScreen {
    let store = Store::at(std::env::temp_dir().join("verso-stats-fit-never-written"));
    StatsScreen::load(t, screen, store, day("2026-12-01"))
}

fn tap(s: &mut StatsScreen, at: impl FnOnce(&StatsScreen) -> Point, t: &Theme, screen: Rect) -> Action {
    let p = at(s);
    let mut cx = EventCx {
        theme: t,
        screen,
        now: std::time::Instant::now(),
        toast: &mut None,
        forced: &mut Vec::new(),
        needs_redraw: &mut false,
        battery: None,
        dark: false,
    };
    s.on_gesture(Gesture::Down(p), &mut cx);
    s.on_gesture(Gesture::Tap(p), &mut cx)
}

/// The `i`th of `n` segments of a segmented control at `r`.
fn segment(r: Rect, n: usize, i: usize) -> Point {
    r.columns(n, 0)[i].center()
}

struct Frame {
    canvas: Canvas,
    text: TextRenderer,
    icons: IconRenderer,
    hints: Vec<Update>,
}
impl Frame {
    fn new(screen: Rect) -> Self {
        let canvas = Canvas::new(screen.w as u32, screen.h as u32);
        Self { canvas, text: TextRenderer::new(), icons: IconRenderer::default(), hints: Vec::new() }
    }
    fn draw(&mut self, s: &mut StatsScreen, t: &Theme) {
        self.canvas.fill(PAPER);
        self.hints.clear();
        s.draw(&mut DrawCx::new(&mut self.canvas, &mut self.text, &mut self.icons, t, &mut self.hints));
    }
    /// The pixels of `r`.
    fn pixels(&self, r: Rect) -> Vec<u8> {
        let w = self.canvas.width() as usize;
        let gray = self.canvas.gray_data();
        (r.y..r.bottom()).flat_map(|y| (r.x..r.right()).map(move |x| gray[y as usize * w + x as usize])).collect()
    }
}

#[test]
fn periods_step_back_to_the_first_day_read_and_never_past_today() {
    let t = Theme::for_dpi(300);
    let (_dir, mut s) = screen_with(&[("2025-06-15", 45), ("2026-11-29", 60), ("2026-12-01", 20)], &t, PORTRAIT);
    let shown = |s: &StatsScreen| period_label(s.overview.period);
    assert_eq!(shown(&s), "30 Nov – 6 Dec 2026", "opens on this week");
    let (prev, next) = (s.overview.prev.rect().center(), s.overview.next.rect().center());
    tap(&mut s, |_| next, &t, PORTRAIT);
    assert_eq!(shown(&s), "30 Nov – 6 Dec 2026", "never past the current week");
    tap(&mut s, |_| prev, &t, PORTRAIT);
    assert_eq!(shown(&s), "23 Nov – 29 Nov 2026");
    let spans = s.overview.spans.rect();
    tap(&mut s, |_| segment(spans, 4, 1), &t, PORTRAIT);
    assert_eq!(shown(&s), "December 2026", "a span opens on its current period");
    tap(&mut s, |_| segment(spans, 4, 2), &t, PORTRAIT);
    tap(&mut s, |_| prev, &t, PORTRAIT);
    assert_eq!(shown(&s), "2025");
    tap(&mut s, |_| prev, &t, PORTRAIT);
    assert_eq!(shown(&s), "2025", "nothing before the first year read");
    assert!(!s.overview.prev.enabled && s.overview.next.enabled);
    tap(&mut s, |_| segment(spans, 4, 3), &t, PORTRAIT);
    assert_eq!(shown(&s), "2025 – 2026");
    assert!(!s.overview.prev.enabled && !s.overview.next.enabled, "All-time doesn't step");
    let new_year =
        Period { span: crate::stats::aggregate::Span::Week, first: day("2025-12-29"), last: day("2026-01-04") };
    assert_eq!(period_label(new_year), "29 Dec – 4 Jan 2026");
}

#[test]
fn a_goal_picked_inline_is_saved_and_shows_at_once() {
    let t = Theme::for_dpi(300);
    let days = ["2026-11-27", "2026-11-28", "2026-11-29", "2026-11-30", "2026-12-01"];
    let (dir, mut s) = screen_with(&days.map(|d| (d, 20)), &t, PORTRAIT);
    let mut frame = Frame::new(PORTRAIT);
    frame.draw(&mut s, &t);
    let (streak, chart) = (s.overview.l.streak, s.overview.l.chart);
    let before = (frame.pixels(streak), frame.pixels(chart));
    tap(&mut s, |s| s.overview.l.pill.center(), &t, PORTRAIT);
    assert!(s.overview.picker);
    frame.draw(&mut s, &t);
    assert_eq!(frame.pixels(chart), before.1, "opening the picker moves nothing below it");
    tap(&mut s, |s| segment(s.overview.goals.rect(), 5, 2), &t, PORTRAIT);
    assert_eq!(s.overview.goal, 30);
    let saved = Store::at(dir.path().to_path_buf()).settings().daily_reading_goal_mins;
    assert_eq!(saved, 30, "saved to settings.json");
    // 20 minutes a day no longer keeps a streak, and the week shows the goal.
    assert_eq!(s.history.streaks(s.overview.goal).current, 0);
    frame.draw(&mut s, &t);
    assert_ne!(frame.pixels(streak), before.0);
    assert_ne!(frame.pixels(chart), before.1);
    tap(&mut s, |s| s.overview.l.done.center(), &t, PORTRAIT);
    assert!(!s.overview.picker);
    // A new screen opens with the saved goal.
    let reopened = StatsScreen::load(&t, PORTRAIT, Store::at(dir.path().to_path_buf()), day("2026-12-01"));
    assert_eq!(reopened.overview.goal, 30);
}

#[test]
fn turning_the_display_keeps_the_tab_period_and_picker() {
    let t = Theme::for_dpi(300);
    let (dir, mut s) = screen_with(&[("2025-06-15", 45), ("2026-12-01", 20)], &t, PORTRAIT);
    tap(&mut s, |s| segment(s.overview.spans.rect(), 4, 2), &t, PORTRAIT);
    tap(&mut s, |s| s.overview.prev.rect().center(), &t, PORTRAIT);
    tap(&mut s, |s| s.overview.l.pill.center(), &t, PORTRAIT);
    tap(&mut s, |s| segment(s.tabs.rect(), 3, 1), &t, PORTRAIT);
    let mut state = RelayoutState::default();
    s.relayout_state(&mut state);
    let resume = state.in_stats.clone().unwrap();
    assert_eq!((resume.tab, period_label(resume.period), resume.goal_picker), (Tab::Calendar, "2025".into(), true));
    assert!(s.can_auto_turn());
    let landscape = Rect::new(0, 0, 1696, 1272);
    let turned = StatsScreen::resume(&t, landscape, Store::at(dir.path().to_path_buf()), &resume);
    let mut again = RelayoutState::default();
    turned.relayout_state(&mut again);
    assert_eq!(again, state);
    assert_eq!(turned.tabs.selected, 1);
    assert_eq!(turned.overview.spans.selected, 2);
}

#[test]
fn tab_and_period_taps_refresh_only_what_changed_with_ui() {
    let t = Theme::for_dpi(300);
    let (_dir, mut s) = screen_with(&[("2026-11-03", 50), ("2026-11-30", 30), ("2026-12-01", 20)], &t, PORTRAIT);
    let mut frame = Frame::new(PORTRAIT);
    frame.draw(&mut s, &t);
    let mut diff = FrameDiff::new(&frame.canvas);
    diff.commit_full(&frame.canvas);
    let mut after_tap = |s: &mut StatsScreen, at: &dyn Fn(&StatsScreen) -> Point| {
        tap(s, at, &t, PORTRAIT);
        frame.draw(s, &t);
        let tiles = diff.changed(&frame.canvas);
        diff.commit(&frame.canvas, &tiles);
        plan(&tiles, PORTRAIT, &frame.hints, RefreshMode::Ui, &[])
    };
    let bar = s.top_bar.rect();
    let tabs = s.tabs.rect();
    // Year: the selector, the label, the totals and the chart; not the bars above.
    let updates = after_tap(&mut s, &|s| segment(s.overview.spans.rect(), 4, 2));
    assert!(!updates.is_empty());
    for u in &updates {
        assert_eq!(u.mode, RefreshMode::Ui, "{u:?}");
        assert!(u.rect.intersect(&bar).is_none() && u.rect.intersect(&tabs).is_none(), "{u:?}");
    }
    // The previous year: the same, minus the selector.
    let spans = s.overview.spans.rect();
    let updates = after_tap(&mut s, &|s| s.overview.prev.rect().center());
    assert!(updates.iter().all(|u| u.mode == RefreshMode::Ui && u.rect.intersect(&spans).is_none()), "{updates:?}");
    // A tab: below the top bar only.
    let updates = after_tap(&mut s, &|_| segment(tabs, 3, 1));
    assert!(updates.iter().any(|u| u.rect.intersect(&tabs).is_some()));
    assert!(updates.iter().all(|u| u.mode == RefreshMode::Ui && u.rect.intersect(&bar).is_none()), "{updates:?}");
}
