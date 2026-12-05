//! The small app-wide prompts: confirm exit (or SSH still running on exit),
//! and USB connected.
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
    /// Exit, leaving a running SSH server running.
    Exit,
    StopSsh,
}

/// App-wide confirmation: no touches reach the screen below it. With SSH
/// running it offers Stop and exit / Exit, else Exit / Cancel.
pub struct ExitPrompt {
    sheet: Sheet,
    first: Button,
    second: Button,
    text: Rect,
    pub(crate) ssh: bool,
    stopping: bool,
}
impl ExitPrompt {
    pub fn new(t: &Theme, screen: Rect, ssh: bool) -> Self {
        let (title, h, text_h, first, second) = if ssh {
            ("SSH is still running", 63.0, 23.0, "Stop and exit", "Exit")
        } else {
            ("Exit Verso?", 50.0, 10.0, "Exit", "Cancel")
        };
        let sheet = Sheet::open(title, t.mm(h).min(screen.h), screen, t);
        let content = sheet.content(t);
        let mut first = Button::new(first, ButtonKind::Primary);
        first.place(Rect::new(content.x, screen.bottom() - t.mm(24.0), content.w, t.button_h), t);
        let mut second = Button::new(second, ButtonKind::Secondary);
        second.place(Rect::new(content.x, screen.bottom() - t.mm(12.0), content.w, t.button_h), t);
        Self { text: Rect { h: t.mm(text_h), ..content }, sheet, first, second, ssh, stopping: false }
    }

    pub fn set_stopping(&mut self, stopping: bool) {
        self.stopping = stopping;
        self.first.enabled = !stopping;
        self.second.enabled = !stopping;
    }

    fn message(&self) -> String {
        if !self.ssh {
            format!("You’ll return to the {}’s home screen.", crate::platform::device_name())
        } else if self.stopping {
            "Stopping SSH…".into()
        } else {
            "SSH will keep running after Verso closes. Stop it to close remote connections, or exit and leave it running."
                .into()
        }
    }

    pub fn draw(&self, cx: &mut DrawCx) {
        self.sheet.draw(cx);
        cx.paragraph(&self.message(), cx.theme.small, self.text, HAlign::Left);
        self.first.draw(cx);
        self.second.draw(cx);
    }

    pub fn on_gesture(&mut self, g: &Gesture) -> Option<ExitChoice> {
        if self.stopping {
            return None;
        }
        if self.sheet.on_gesture(g) {
            Some(ExitChoice::Cancel)
        } else if self.first.on_gesture(g) {
            Some(if self.ssh { ExitChoice::StopSsh } else { ExitChoice::Exit })
        } else if self.second.on_gesture(g) {
            Some(if self.ssh { ExitChoice::Exit } else { ExitChoice::Cancel })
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
    let mut exit = |ssh| {
        let exit = ExitPrompt::new(t, screen, ssh);
        let name = if ssh { "ExitPrompt SSH" } else { "ExitPrompt" };
        Parts::new(name, exit.sheet.rect(), [exit.first.rect(), exit.second.rect()])
            .body(exit.text, text_h(text, &exit.message(), t.small, exit.text.w))
    };
    let usb = UsbPrompt::new(t, screen);
    vec![
        exit(false),
        exit(true),
        Parts::new("UsbPrompt", usb.sheet.rect(), [usb.exit.rect(), usb.stay.rect()])
            .body(usb.text, text_h(text, USB_MESSAGE, t.small, usb.text.w)),
    ]
}
