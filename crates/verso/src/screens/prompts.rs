//! The small app-wide prompts: confirm exit (or SSH still running on exit),
//! and USB connected.
use crate::geom::Rect;
use crate::gfx::HAlign;
use crate::i18n::{self, tr};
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
            (tr("SSH is still running"), 63.0, 23.0, tr("Stop and exit"), tr("Exit"))
        } else {
            (tr("Exit Verso?"), 50.0, 10.0, tr("Exit"), tr("Cancel"))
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
            let dev = crate::platform::device_name();
            if i18n::is_ru() {
                format!("Вы вернётесь на главный экран {dev}.")
            } else {
                format!("You’ll return to the {}’s home screen.", dev)
            }
        } else if self.stopping {
            tr("Stopping SSH…").into()
        } else {
            tr("SSH will keep running after Verso closes. Stop it to close remote connections, or exit and leave it running.")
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

/// The message and the exit button. On a Kobo, exiting brings up Nickel's
/// Connect screen, so the button names the device.
fn usb_texts(device: &str) -> (String, String) {
    if i18n::is_ru() {
        if device == "Kindle" {
            return (
                "Verso оставляет книги доступными во время зарядки. Выйдите, чтобы передать книги с компьютера.".into(),
                "Выйти для подключения к ПК".into(),
            );
        } else {
            return (
                format!(
                    "Verso оставляет книги доступными во время зарядки. Выйдите в {device}, чтобы подключиться к компьютеру."
                ),
                format!("Выйти в {device}"),
            );
        }
    }
    if device == "Kindle" {
        (
            "Verso keeps your books available while charging. Exit to transfer books from your computer.".into(),
            "Exit to connect to computer".into(),
        )
    } else {
        (
            format!(
                "Verso keeps your books available while charging. Exit to {device} to connect to your computer and transfer books."
            ),
            format!("Exit to {device}"),
        )
    }
}

pub struct UsbPrompt {
    sheet: Sheet,
    message: String,
    exit: Button,
    stay: Button,
    text: Rect,
}
impl UsbPrompt {
    pub fn new(t: &Theme, screen: Rect) -> Self {
        Self::on(crate::platform::device_name(), t, screen)
    }
    fn on(device: &str, t: &Theme, screen: Rect) -> Self {
        let sheet = Sheet::open(tr("USB connected"), t.mm(57.0).min(screen.h), screen, t);
        let content = sheet.content(t);
        let (message, exit) = usb_texts(device);
        let mut exit = Button::new(exit, ButtonKind::Primary);
        exit.place(Rect::new(content.x, screen.bottom() - t.mm(24.0), content.w, t.button_h), t);
        let mut stay = Button::new(tr("Keep reading"), ButtonKind::Secondary);
        stay.place(Rect::new(content.x, screen.bottom() - t.mm(12.0), content.w, t.button_h), t);
        Self { text: Rect { h: t.mm(15.0), ..content }, sheet, message, exit, stay }
    }
}
impl Screen for UsbPrompt {
    fn draw(&mut self, cx: &mut DrawCx) {
        self.sheet.draw(cx);
        cx.paragraph(&self.message, cx.theme.small, self.text, HAlign::Left);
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
    let mut parts = vec![exit(false), exit(true)];
    let mut usb = |device, name| {
        let usb = UsbPrompt::on(device, t, screen);
        Parts::new(name, usb.sheet.rect(), [usb.exit.rect(), usb.stay.rect()])
            .body(usb.text, text_h(text, &usb.message, t.small, usb.text.w))
    };
    parts.extend([usb("Kindle", "UsbPrompt"), usb("Tolino", "UsbPrompt Tolino")]);
    parts
}
