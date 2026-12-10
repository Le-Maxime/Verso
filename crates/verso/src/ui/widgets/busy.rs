//! Delayed animated-dots working indicator for slow operations on e-ink.
//!
//! Fast opens and scans finish within `ANIMATE_AFTER` (5 seconds) and never
//! animate or trigger extra refreshes. Once a wait passes 5 seconds, the dots
//! cycle `.` → `..` → `...` once per second inside a fixed-width slot to the
//! right of the label so the label never shifts and `FrameDiff` only refreshes
//! the small dot area with `RefreshMode::Fast`.

use std::time::{Duration, Instant};

use crate::geom::Rect;
use crate::gfx::TextStyle;
use crate::platform::RefreshMode;
use crate::ui::widget::DrawCx;

/// Wait time before the static ellipsis starts animating.
pub const ANIMATE_AFTER: Duration = Duration::from_secs(5);

/// Interval between animated dot frames once `ANIMATE_AFTER` has elapsed.
pub const TICK_INTERVAL: Duration = Duration::from_secs(1);

/// Tracks a delayed animated-dots indicator.
#[derive(Clone, Copy, Debug, Default)]
pub struct BusyDots {
    /// When the wait started, or `None` when idle.
    started: Option<Instant>,
    /// Next instant at which `on_tick` should advance the dots.
    next_tick: Option<Instant>,
    /// Displayed dot count: `None` before `ANIMATE_AFTER` (static `"…"`), or
    /// `Some(1..=3)` once animating.
    phase: Option<u8>,
}

impl BusyDots {
    /// Starts tracking a busy wait from `now`.
    pub fn start(now: Instant) -> Self {
        Self { started: Some(now), next_tick: Some(now + ANIMATE_AFTER), phase: None }
    }

    /// Starts tracking from `now` if not already active.
    pub fn ensure_started(&mut self, now: Instant) {
        if self.started.is_none() {
            *self = Self::start(now);
        }
    }

    /// Stops tracking and clears any pending wakeup.
    pub fn stop(&mut self) {
        self.started = None;
        self.next_tick = None;
        self.phase = None;
    }

    /// Whether a busy wait is currently being tracked.
    pub fn is_active(&self) -> bool {
        self.started.is_some()
    }

    /// Current animated phase: `None` before `ANIMATE_AFTER`, or `Some(1..=3)`.
    pub fn phase(&self) -> Option<u8> {
        self.phase
    }

    /// The dot text to display for the current phase.
    pub fn dots(&self) -> &'static str {
        match self.phase {
            None => "…",
            Some(1) => ".",
            Some(2) => "..",
            _ => "...",
        }
    }

    /// When `on_tick` next wants to run, or `None` when idle.
    pub fn deadline(&self) -> Option<Instant> {
        self.next_tick
    }

    /// Advances the indicator for `now`. Returns `true` when the displayed
    /// dots changed and the caller should redraw.
    pub fn on_tick(&mut self, now: Instant) -> bool {
        let (Some(started), Some(due)) = (self.started, self.next_tick) else {
            return false;
        };
        if now < due {
            return false;
        }
        let elapsed = now.saturating_duration_since(started);
        let since_anim = elapsed.saturating_sub(ANIMATE_AFTER);
        let step = (since_anim.as_nanos() / TICK_INTERVAL.as_nanos()) as u64;
        let new_phase = Some((step % 3) as u8 + 1);
        let next_step = step.saturating_add(1).min(u32::MAX as u64) as u32;
        self.next_tick = Some(started + ANIMATE_AFTER + TICK_INTERVAL.saturating_mul(next_step));
        let changed = self.phase != new_phase;
        self.phase = new_phase;
        changed
    }

    /// Draws a centered `theme.heading` busy notice (`label` + fixed dot slot)
    /// inside `rect`, hinting the dot slot with `RefreshMode::Fast` once
    /// animating.
    pub fn draw_notice(&self, cx: &mut DrawCx, label: &str, rect: Rect) {
        self.draw_styled(cx, label, cx.theme.heading, rect);
    }

    /// Draws a centered busy notice in `style` inside `rect`.
    pub fn draw_styled(&self, cx: &mut DrawCx, label: &str, style: TextStyle, rect: Rect) {
        if rect.is_empty() {
            return;
        }
        let label_w = cx.text.width(label, style).ceil() as i32;
        let dots_w = cx.text.width("...", style).max(cx.text.width("…", style)).ceil() as i32;
        let total_w = label_w + dots_w;
        let (label_rect, dots_rect, dots_x, hint_w) = if total_w <= rect.w {
            let x = rect.x + (rect.w - total_w) / 2;
            let dx = x + label_w;
            (
                Rect::new(x, rect.y, rect.right() - x, rect.h),
                Rect::new(dx, rect.y, rect.right() - dx, rect.h),
                dx,
                (dots_w + 2).min(rect.right() - dx),
            )
        } else {
            let lw = (rect.w - dots_w).max(0);
            let dx = rect.x + lw;
            let dw = rect.w - lw;
            (Rect::new(rect.x, rect.y, lw, rect.h), Rect::new(dx, rect.y, dw, rect.h), dx, dw)
        };
        cx.line_measured(label, style, label_rect);
        cx.line_measured(self.dots(), style, dots_rect);
        if self.phase.is_some() && hint_w > 0 {
            let band_h = (style.line_height() * 1.5).ceil() as i32;
            let band_y = (rect.y + (rect.h - band_h) / 2).max(rect.y);
            let hint_rect = Rect::new(dots_x, band_y, hint_w, band_h.min(rect.bottom() - band_y));
            cx.hint(hint_rect, RefreshMode::Fast);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gfx::{Canvas, IconRenderer, TextRenderer};
    use crate::ui::theme::{PAPER, Theme};

    #[test]
    fn phase_and_deadline_across_delay_and_cycles() {
        let t0 = Instant::now();
        let mut busy = BusyDots::default();
        assert!(!busy.is_active());
        assert_eq!(busy.deadline(), None);
        assert_eq!(busy.dots(), "…");
        assert!(!busy.on_tick(t0 + Duration::from_secs(10)));

        busy.ensure_started(t0);
        assert!(busy.is_active());
        assert_eq!(busy.phase(), None);
        assert_eq!(busy.dots(), "…");
        assert_eq!(busy.deadline(), Some(t0 + Duration::from_secs(5)));

        // Calling ensure_started again does not reset the start time.
        busy.ensure_started(t0 + Duration::from_secs(2));
        assert_eq!(busy.deadline(), Some(t0 + Duration::from_secs(5)));

        // Before 5 seconds: stays static and does not redraw.
        assert!(!busy.on_tick(t0 + Duration::from_millis(4999)));
        assert_eq!(busy.phase(), None);
        assert_eq!(busy.dots(), "…");
        assert_eq!(busy.deadline(), Some(t0 + Duration::from_secs(5)));

        // 5s -> ".", 6s -> "..", 7s -> "...", 8s -> ".".
        for (sec, phase, dots) in [(5, 1, "."), (6, 2, ".."), (7, 3, "..."), (8, 1, ".")] {
            let now = t0 + Duration::from_secs(sec);
            assert!(busy.on_tick(now), "should redraw at {sec}s");
            assert_eq!(busy.phase(), Some(phase));
            assert_eq!(busy.dots(), dots);
            assert_eq!(busy.deadline(), Some(t0 + Duration::from_secs(sec + 1)));
            // Mid-interval tick does not redraw.
            assert!(!busy.on_tick(now + Duration::from_millis(500)));
        }

        busy.stop();
        assert!(!busy.is_active());
        assert_eq!(busy.phase(), None);
        assert_eq!(busy.deadline(), None);
        assert!(!busy.on_tick(t0 + Duration::from_secs(20)));
    }

    #[test]
    fn draw_notice_keeps_label_stable_and_hints_fast_only_when_animating() {
        let t = Theme::for_dpi(150);
        let screen = Rect::new(0, 0, 600, 800);
        let area = screen.inset(t.margin);
        let t0 = Instant::now();
        let mut busy = BusyDots::start(t0);

        let render = |busy: &BusyDots| {
            let mut canvas = Canvas::new(600, 800);
            canvas.fill(PAPER);
            let (mut text, mut icons, mut hints) = (TextRenderer::new(), IconRenderer::default(), Vec::new());
            busy.draw_notice(
                &mut DrawCx::english(&mut canvas, &mut text, &mut icons, &t, &mut hints),
                "Opening book",
                area,
            );
            (canvas.gray_data().to_vec(), hints)
        };

        // Static ellipsis before 5s emits no Fast hint.
        let (frame0, hints0) = render(&busy);
        assert!(hints0.is_empty());

        // At 5s ("."), and 6s (".."): only pixels inside the Fast-hinted dot rect change.
        assert!(busy.on_tick(t0 + Duration::from_secs(5)));
        let (frame1, hints1) = render(&busy);
        assert_eq!(hints1.len(), 1);
        assert_eq!(hints1[0].mode, RefreshMode::Fast);
        let dot_rect = hints1[0].rect;

        assert!(busy.on_tick(t0 + Duration::from_secs(6)));
        let (frame2, hints2) = render(&busy);
        assert_eq!(hints2, hints1);

        // Label pixels outside the dot rect are bit-for-bit identical across all frames.
        for y in 0..800 {
            for x in 0..600 {
                let idx = (y * 600 + x) as usize;
                let inside = x >= dot_rect.x && x < dot_rect.right() && y >= dot_rect.y && y < dot_rect.bottom();
                if !inside {
                    assert_eq!(frame0[idx], frame1[idx], "pixel ({x},{y}) shifted between static and 1 dot");
                    assert_eq!(frame1[idx], frame2[idx], "pixel ({x},{y}) shifted between 1 dot and 2 dots");
                }
            }
        }
        // Dots themselves actually changed between 1 dot and 2 dots.
        assert_ne!(frame1, frame2);
    }
}
