//! Settings → Advanced → Developer, in developer mode: keeping the device
//! awake. Its own screen because the Advanced tab has no room for its
//! switches on 6" and 7" screens.
//!
//! "Keep awake" shows the device's own setting (`platform::awake`, which
//! `scripts/kindle-awake.sh` sets too), so nothing is saved: it outlives
//! Verso and ends with a restart, or when developer mode goes off.
use crate::geom::Rect;
use crate::platform::awake;
use crate::screens::settings::switch_row;
use crate::screens::{Action, EventCx, Screen};
use crate::ui::gesture::Gesture;
use crate::ui::theme::Theme;
use crate::ui::widget::DrawCx;
use crate::ui::widgets::{Toggle, TopBar};

pub struct DeveloperScreen {
    top: TopBar,
    content: Rect,
    keep_awake: Toggle,
}

impl DeveloperScreen {
    pub fn new(t: &Theme, screen: Rect) -> Self {
        let mut top = TopBar::new("Developer", true);
        top.place(screen, t);
        let content = screen.split_top(t.top_bar).1.inset(t.margin);
        let mut this = Self { top, content, keep_awake: Toggle::new(false) };
        this.read_keep_awake();
        this
    }

    fn read_keep_awake(&mut self) {
        let on = awake::kept_awake().inspect_err(|e| log::warn!("reading keep-awake: {e:#}"));
        self.keep_awake.enabled = on.is_ok();
        self.keep_awake.on = on.unwrap_or(false);
    }
}

impl Screen for DeveloperScreen {
    fn draw(&mut self, cx: &mut DrawCx) {
        self.top.draw(cx);
        let c = self.content;
        let keep = (
            "Keep awake",
            "No idle sleep until the Kindle restarts. The power button and a sleep cover don’t work meanwhile.",
        );
        switch_row(cx, &mut self.keep_awake, keep, c.x, c.y, c.w);
    }

    fn on_gesture(&mut self, g: Gesture, cx: &mut EventCx) -> Action {
        cx.redraw();
        if self.top.on_gesture(&g) {
            return Action::Pop;
        }
        if let Some(on) = self.keep_awake.on_gesture(&g)
            && let Err(e) = awake::keep_awake(on)
        {
            log::error!("setting keep-awake: {e:#}");
            cx.toast("Couldn't change Keep awake", None);
            self.read_keep_awake();
        }
        Action::None
    }
}
