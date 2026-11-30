//! The small app-wide prompts: SSH still running on exit, and USB connected.
use crate::geom::Rect;
use crate::gfx::HAlign;
use crate::screens::{Action, EventCx, Screen};
use crate::ui::gesture::Gesture;
use crate::ui::theme::Theme;
use crate::ui::widget::DrawCx;
use crate::ui::widgets::{Button, ButtonKind, Sheet};

#[derive(Clone, Copy)]
pub enum ExitChoice {
    Cancel,
    KeepSsh,
    StopSsh,
}

/// App-wide confirmation: no touches reach the screen below it.
pub struct ExitPrompt {
    sheet: Sheet,
    stop: Button,
    exit: Button,
    text: Rect,
    stopping: bool,
}
impl ExitPrompt {
    pub fn new(t: &Theme, screen: Rect) -> Self {
        let sheet = Sheet::open("SSH is still running", t.mm(63.0).min(screen.h), screen, t);
        let content = sheet.content(t);
        let mut stop = Button::new("Stop and exit", ButtonKind::Primary);
        stop.place(Rect::new(content.x, screen.bottom() - t.mm(24.0), content.w, t.button_h), t);
        let mut exit = Button::new("Exit", ButtonKind::Secondary);
        exit.place(Rect::new(content.x, screen.bottom() - t.mm(12.0), content.w, t.button_h), t);
        Self { text: Rect { h: t.mm(23.0), ..content }, sheet, stop, exit, stopping: false }
    }

    pub fn set_stopping(&mut self, stopping: bool) {
        self.stopping = stopping;
        self.stop.enabled = !stopping;
        self.exit.enabled = !stopping;
    }

    fn message(&self) -> &'static str {
        if self.stopping {
            "Stopping SSH…"
        } else {
            "SSH will keep running after Verso closes. Stop it to close remote connections, or exit and leave it running."
        }
    }

    pub fn draw(&self, cx: &mut DrawCx) {
        self.sheet.draw(cx);
        cx.paragraph(self.message(), cx.theme.small, self.text, HAlign::Left);
        self.stop.draw(cx);
        self.exit.draw(cx);
    }

    pub fn on_gesture(&mut self, g: &Gesture) -> Option<ExitChoice> {
        if self.stopping {
            return None;
        }
        if self.sheet.on_gesture(g) {
            Some(ExitChoice::Cancel)
        } else if self.stop.on_gesture(g) {
            Some(ExitChoice::StopSsh)
        } else if self.exit.on_gesture(g) {
            Some(ExitChoice::KeepSsh)
        } else {
            None
        }
    }
}

const USB_MESSAGE: &str = "Verso keeps your books available while charging. Exit to transfer books from your computer.";

pub struct UsbPrompt {
    sheet: Sheet,
    exit: Button,
    stay: Button,
    text: Rect,
}
impl UsbPrompt {
    pub fn new(t: &Theme, screen: Rect) -> Self {
        let sheet = Sheet::open("USB connected", t.mm(57.0).min(screen.h), screen, t);
        let content = sheet.content(t);
        let mut exit = Button::new("Exit to connect to computer", ButtonKind::Primary);
        exit.place(Rect::new(content.x, screen.bottom() - t.mm(24.0), content.w, t.button_h), t);
        let mut stay = Button::new("Keep reading", ButtonKind::Secondary);
        stay.place(Rect::new(content.x, screen.bottom() - t.mm(12.0), content.w, t.button_h), t);
        Self { text: Rect { h: t.mm(15.0), ..content }, sheet, exit, stay }
    }
}
impl Screen for UsbPrompt {
    fn draw(&mut self, cx: &mut DrawCx) {
        self.sheet.draw(cx);
        cx.paragraph(USB_MESSAGE, cx.theme.small, self.text, HAlign::Left);
        self.exit.draw(cx);
        self.stay.draw(cx);
    }
    fn on_gesture(&mut self, g: Gesture, cx: &mut EventCx) -> Action {
        cx.redraw();
        if self.exit.on_gesture(&g) {
            Action::Exit
        } else if self.stay.on_gesture(&g) || self.sheet.on_gesture(&g) {
            Action::Pop
        } else {
            Action::None
        }
    }
}

/// The exit and USB prompts, for `screens/fit_tests.rs`.
#[cfg(test)]
pub(super) fn fit_samples(t: &Theme, screen: Rect, text: &mut crate::gfx::TextRenderer) -> Vec<crate::ui::fit::Parts> {
    use crate::ui::fit::{Parts, text_h};
    let exit = ExitPrompt::new(t, screen);
    let usb = UsbPrompt::new(t, screen);
    vec![
        Parts::new("ExitPrompt", exit.sheet.rect(), [exit.stop.rect(), exit.exit.rect()])
            .body(exit.text, text_h(text, exit.message(), t.small, exit.text.w)),
        Parts::new("UsbPrompt", usb.sheet.rect(), [usb.exit.rect(), usb.stay.rect()])
            .body(usb.text, text_h(text, USB_MESSAGE, t.small, usb.text.w)),
    ]
}
