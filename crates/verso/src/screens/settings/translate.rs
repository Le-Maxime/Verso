//! Settings → Advanced → Translate: the translation provider and the DeepL
//! API key (typed on the device, pasted in Wi-Fi transfer, or removed), as a
//! sheet over the Advanced tab.
use crate::geom::Rect;
use crate::gfx::HAlign;
use crate::online::translate::deepl_tier;
use crate::platform::TextInput;
use crate::store::{Settings, TranslateProvider};
use crate::ui::gesture::Gesture;
use crate::ui::theme::{INK, INK2, PAPER, Theme};
use crate::ui::widget::DrawCx;
use crate::ui::widgets::{Button, ButtonKind, Keyboard, Segmented, Sheet, TextField};

use super::layout::LABEL_MM;

/// Short value shown beside "Translate" in Settings → Advanced.
pub(super) fn translate_summary(settings: &Settings) -> String {
    match settings.translate_provider {
        TranslateProvider::Google => "Google".into(),
        TranslateProvider::DeepL => match settings.deepl_api_key.as_deref() {
            Some(key) => format!("DeepL ({})", deepl_tier(key).label()),
            None => "DeepL (no key)".into(),
        },
    }
}

pub(super) enum TranslateEvent {
    Close,
    Provider(TranslateProvider),
    SaveKey(String),
    RemoveKey,
    OpenTransfer,
}

/// Sheet for selecting the translation provider (Google / DeepL) and managing
/// the optional DeepL API key (opening Wi-Fi transfer to paste, typing on
/// device, or removing a saved key).
pub(super) struct TranslateSheet {
    screen: Rect,
    sheet: Sheet,
    label: Rect,
    provider: Segmented,
    note: Rect,
    has_key: bool,
    key_tier: Option<crate::online::translate::DeepLTier>,
    /// Left and right bottom buttons; when `two_buttons` is false, `right`
    /// spans the whole width ("Done").
    left: Button,
    right: Button,
    two_buttons: bool,
    // Optional on-device key entry (opened by "Type key").
    editing: bool,
    field: TextField,
    field_rect: Rect,
    keyboard: Keyboard,
    cancel: Button,
    save: Button,
}

impl TranslateSheet {
    pub(super) fn new(t: &Theme, screen: Rect, settings: &Settings) -> Self {
        let sheet = Sheet::open("Translate", t.mm(68.0).min(screen.h - t.top_bar), screen, t);
        let selected = TranslateProvider::ALL.iter().position(|&p| p == settings.translate_provider).unwrap_or(0);
        let provider = Segmented::texts(&["Google", "DeepL"], selected);
        let mut field = TextField::new("DeepL API key");
        field.limit = Some(256);
        let mut keyboard = Keyboard::default();
        keyboard.set_submit("Save");
        keyboard.place(screen, t);
        let mut this = Self {
            screen,
            sheet,
            label: Rect::default(),
            provider,
            note: Rect::default(),
            has_key: false,
            key_tier: None,
            left: Button::new("Type key", ButtonKind::Secondary),
            right: Button::new("Done", ButtonKind::Primary),
            two_buttons: false,
            editing: false,
            field,
            field_rect: Rect::default(),
            keyboard,
            cancel: Button::new("Cancel", ButtonKind::Secondary),
            save: Button::new("Save", ButtonKind::Primary),
        };
        this.sync(t, settings);
        this
    }

    pub(super) fn sync(&mut self, t: &Theme, settings: &Settings) {
        self.provider.selected =
            TranslateProvider::ALL.iter().position(|&p| p == settings.translate_provider).unwrap_or(0);
        self.has_key = settings.deepl_api_key.is_some();
        self.key_tier = settings.deepl_api_key.as_deref().map(deepl_tier);
        let deepl = settings.translate_provider == TranslateProvider::DeepL;
        match (deepl, self.has_key) {
            (true, false) => {
                self.left = Button::new("Type key", ButtonKind::Secondary);
                self.right = Button::new("Wi-Fi transfer", ButtonKind::Primary);
                self.two_buttons = true;
            }
            (true, true) => {
                self.left = Button::new("Remove key", ButtonKind::Secondary);
                self.right = Button::new("Wi-Fi transfer", ButtonKind::Secondary);
                self.two_buttons = true;
            }
            (false, true) => {
                self.left = Button::new("Remove DeepL key", ButtonKind::Secondary);
                self.right = Button::new("Done", ButtonKind::Primary);
                self.two_buttons = true;
            }
            (false, false) => {
                self.right = Button::new("Done", ButtonKind::Primary);
                self.two_buttons = false;
            }
        }
        self.place(t);
    }

    fn place(&mut self, t: &Theme) {
        let c = self.sheet.content(t);
        self.label = Rect::new(c.x, c.y, c.w, t.mm(LABEL_MM));
        self.provider.place(Rect::new(c.x, self.label.bottom(), c.w, t.target));
        let buttons_y = c.bottom() - t.margin - t.button_h;
        let note_y = self.provider.rect().bottom() + t.mm(2.5);
        self.note = Rect::new(c.x, note_y, c.w, (buttons_y - note_y - t.mm(2.5)).max(0));
        if self.two_buttons {
            let gap = t.mm(3.0);
            let w = (c.w - gap) / 2;
            self.left.place(Rect::new(c.x, buttons_y, w, t.button_h), t);
            self.right.place(Rect::new(c.right() - w, buttons_y, w, t.button_h), t);
        } else {
            self.right.place(Rect::new(c.x, buttons_y, c.w, t.button_h), t);
        }

        // On-device key-entry panel sits above the keyboard.
        let kb = self.keyboard.rect();
        let edit_h = (t.mm(14.0) + t.target + t.mm(3.0) + t.button_h + t.margin).min(kb.y);
        let edit_y = (kb.y - edit_h).max(0);
        let inner = Rect::new(self.screen.x + t.margin, edit_y + t.mm(14.0), self.screen.w - 2 * t.margin, edit_h);
        self.field_rect = Rect::new(inner.x, inner.y, inner.w, t.target);
        self.field.place(self.field_rect);
        let gap = t.mm(3.0);
        let w = (inner.w - gap) / 2;
        let row_y = self.field_rect.bottom() + t.mm(3.0);
        self.cancel.place(Rect::new(inner.x, row_y, w, t.button_h), t);
        self.save.place(Rect::new(inner.right() - w, row_y, w, t.button_h), t);
    }

    fn start_editing(&mut self, t: &Theme) {
        self.editing = true;
        self.field = TextField::new("DeepL API key");
        self.field.limit = Some(256);
        self.field.focused = true;
        self.keyboard.visible = true;
        self.place(t);
    }

    pub(super) fn stop_editing(&mut self, t: &Theme, settings: &Settings) {
        self.editing = false;
        self.field.focused = false;
        self.keyboard.visible = false;
        self.sync(t, settings);
    }

    fn message(&self) -> String {
        let deepl = TranslateProvider::ALL[self.provider.selected] == TranslateProvider::DeepL;
        match (deepl, self.key_tier) {
            (false, None) => "Google Translate works out of the box with no setup.".into(),
            (false, Some(tier)) => format!(
                "Google Translate is active. Your saved DeepL {} key is kept if you switch back.",
                tier.label()
            ),
            (true, Some(tier)) => format!(
                "Using your saved DeepL {} API key. Languages DeepL doesn’t support fall back to Google Translate.",
                tier.label()
            ),
            (true, None) => "No DeepL API key saved — using Google Translate until you add one. Paste it in Wi-Fi transfer → Translate.".into(),
        }
    }

    pub(super) fn draw(&self, cx: &mut DrawCx) {
        if self.editing {
            let t = cx.theme;
            let kb = self.keyboard.rect();
            let top = (self.field_rect.y - t.mm(14.0)).max(0);
            let panel = Rect::new(self.screen.x, top, self.screen.w, kb.y - top);
            cx.fill(panel, PAPER);
            cx.hline(panel.y, panel.x, panel.right(), t.border, INK);
            cx.line(
                "Enter DeepL API key",
                t.heading,
                Rect::new(panel.x + t.margin, panel.y + t.mm(3.0), panel.w - 2 * t.margin, t.mm(9.0)),
                HAlign::Left,
            );
            self.field.draw(cx);
            self.cancel.draw(cx);
            self.save.draw(cx);
            self.keyboard.draw(cx);
            return;
        }
        self.sheet.draw(cx);
        cx.section_label("Provider", self.label);
        self.provider.draw(cx);
        cx.paragraph(&self.message(), cx.theme.small.gray(INK2), self.note, HAlign::Left);
        if self.two_buttons {
            self.left.draw(cx);
        }
        self.right.draw(cx);
    }

    pub(super) fn on_gesture(&mut self, g: &Gesture, t: &Theme) -> Option<TranslateEvent> {
        if self.editing {
            // Only touches on the keys: Cancel and Save are outside it.
            if let Some(input) = self.keyboard.on_gesture_inside(g, t) {
                return input.and_then(|input| self.apply_input(&input));
            }
            if self.field.on_gesture(g) {
                return None;
            }
            if self.cancel.on_gesture(g) {
                self.editing = false;
                self.field.focused = false;
                self.keyboard.visible = false;
                return None;
            }
            if self.save.on_gesture(g) {
                return Some(TranslateEvent::SaveKey(self.field.value().to_owned()));
            }
            return None;
        }
        if self.sheet.on_gesture(g) {
            return Some(TranslateEvent::Close);
        }
        if let Some(i) = self.provider.on_gesture(g) {
            return Some(TranslateEvent::Provider(TranslateProvider::ALL[i]));
        }
        let deepl = TranslateProvider::ALL[self.provider.selected] == TranslateProvider::DeepL;
        if self.two_buttons && self.left.on_gesture(g) {
            return match (deepl, self.has_key) {
                (true, false) => {
                    self.start_editing(t);
                    None
                }
                (_, true) => Some(TranslateEvent::RemoveKey),
                (false, false) => None,
            };
        }
        if self.right.on_gesture(g) {
            return Some(if deepl { TranslateEvent::OpenTransfer } else { TranslateEvent::Close });
        }
        None
    }

    fn apply_input(&mut self, input: &TextInput) -> Option<TranslateEvent> {
        if matches!(input, TextInput::Submit) {
            return Some(TranslateEvent::SaveKey(self.field.value().to_owned()));
        }
        self.field.edit(input);
        None
    }

    pub(super) fn on_text_input(&mut self, input: &TextInput) -> Option<Option<TranslateEvent>> {
        if !self.editing {
            return None;
        }
        Some(self.apply_input(input))
    }
}

/// The sheet with Google, and with DeepL with and without a key, for
/// `screens/fit_tests.rs`.
#[cfg(test)]
pub(super) fn fit_samples(t: &Theme, screen: Rect, text: &mut crate::gfx::TextRenderer) -> Vec<crate::ui::fit::Parts> {
    use crate::ui::fit::{Parts, text_h};
    let mut samples = Vec::new();
    for settings in [
        Settings { translate_provider: TranslateProvider::DeepL, deepl_api_key: None, ..Settings::default() },
        Settings {
            translate_provider: TranslateProvider::DeepL,
            deepl_api_key: Some("12345678-1234-1234-1234-1234567890ab:fx".into()),
            ..Settings::default()
        },
        Settings { translate_provider: TranslateProvider::Google, deepl_api_key: None, ..Settings::default() },
    ] {
        let tr = TranslateSheet::new(t, screen, &settings);
        let mut buttons = vec![tr.provider.rect(), tr.right.rect()];
        if tr.two_buttons {
            buttons.push(tr.left.rect());
        }
        samples.push(
            Parts::new("TranslateSheet", tr.sheet.rect(), buttons)
                .body(tr.note, text_h(text, &tr.message(), t.small, tr.note.w)),
        );
    }
    samples
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::super::Tab;
    use super::super::tests::{draw, tap};
    use super::*;
    use crate::platform::Waker;
    use crate::screens::settings::SystemSettings;
    use crate::screens::{EventCx, Screen};
    use crate::store::Store;

    #[test]
    fn translate_sheet_switches_provider_and_manages_deepl_key() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::at(dir.path().join("data"));
        let (t, screen) = (Theme::for_dpi(300), Rect::new(0, 0, 1272, 1696));
        let mut s = SystemSettings::new(&t, screen, store.clone(), Waker::new(|| {}));
        s.tab = Tab::Advanced;
        draw(&mut s, &t, 1272, 1696);
        assert_eq!(s.translate_entry.rows[0].value.as_deref(), Some("Google"));

        // Open Translate sheet and switch to DeepL.
        let row = s.translate_entry.row_rect(0);
        tap(&mut s, &t, screen, row);
        let seg = s.translate_sheet.as_ref().unwrap().provider.rect();
        let deepl_btn = seg.columns(2, 0)[1];
        tap(&mut s, &t, screen, deepl_btn);
        assert_eq!(store.settings().translate_provider, TranslateProvider::DeepL);
        assert_eq!(s.translate_entry.rows[0].value.as_deref(), Some("DeepL (no key)"));

        // Cancel, beside the keyboard, closes the empty key panel.
        let type_btn = s.translate_sheet.as_ref().unwrap().left.rect();
        tap(&mut s, &t, screen, type_btn);
        let cancel_btn = s.translate_sheet.as_ref().unwrap().cancel.rect();
        tap(&mut s, &t, screen, cancel_btn);
        assert!(!s.translate_sheet.as_ref().unwrap().editing);

        // Type and save a Free API key on-device.
        tap(&mut s, &t, screen, type_btn);
        assert!(s.translate_sheet.as_ref().unwrap().editing);
        let mut toast = None;
        let mut cx = EventCx {
            theme: &t,
            screen,
            now: Instant::now(),
            toast: &mut toast,
            forced: &mut vec![],
            needs_redraw: &mut false,
            battery: None,
            dark: false,
        };
        assert!(s.on_text_input(&TextInput::Insert("abc-123:fx".into()), &mut cx));
        let save_btn = s.translate_sheet.as_ref().unwrap().save.rect();
        tap(&mut s, &t, screen, save_btn);
        assert_eq!(store.settings().deepl_api_key.as_deref(), Some("abc-123:fx"));
        assert_eq!(s.translate_entry.rows[0].value.as_deref(), Some("DeepL (Free)"));

        // Remove key clears it and updates the summary.
        let remove_btn = s.translate_sheet.as_ref().unwrap().left.rect();
        tap(&mut s, &t, screen, remove_btn);
        assert_eq!(store.settings().deepl_api_key, None);
        assert_eq!(s.translate_entry.rows[0].value.as_deref(), Some("DeepL (no key)"));
    }
}
