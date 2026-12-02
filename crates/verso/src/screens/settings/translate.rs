//! Settings → Dictionaries & translation → Translate: the translation provider and the DeepL
//! API key, typed on the device (in a panel above the keyboard), pasted in
//! Wi-Fi transfer, or removed.
use crate::geom::Rect;
use crate::gfx::{HAlign, TextRenderer};
use crate::online::translate::{DeepLTier, deepl_tier, parse_deepl_key};
use crate::platform::{TextInput, Waker};
use crate::screens::transfer::TransferScreen;
use crate::screens::{Action, EventCx};
use crate::store::{Settings, Store, TranslateProvider};
use crate::ui::gesture::Gesture;
use crate::ui::theme::{INK, PAPER, Theme};
use crate::ui::widget::DrawCx;
use crate::ui::widgets::{Button, ButtonKind, Keyboard, TextField};

use super::PageId;
use super::model::{Page, Row, RowEvent, RowId, Section};

/// The Translate row's value: the provider, and the key's tier.
pub(super) fn translate_summary(settings: &Settings) -> String {
    match settings.translate_provider {
        TranslateProvider::Google => "Google".into(),
        TranslateProvider::DeepL => match settings.deepl_api_key.as_deref() {
            Some(key) => format!("DeepL ({})", deepl_tier(key).label()),
            None => "DeepL (no key)".into(),
        },
    }
}

/// The provider's note.
fn message(deepl: bool, key: Option<DeepLTier>) -> String {
    match (deepl, key) {
        (false, None) => "Google Translate works out of the box with no setup.".into(),
        (false, Some(tier)) => {
            format!("Google Translate is active. Your saved DeepL {} key is kept if you switch back.", tier.label())
        }
        (true, Some(tier)) => format!(
            "Using your saved DeepL {} API key. Languages DeepL doesn’t support fall back to Google Translate.",
            tier.label()
        ),
        (true, None) => {
            "No DeepL API key saved — using Google Translate until you add one. Paste it in Wi-Fi transfer → Translate."
                .into()
        }
    }
}

/// The provider (Google or DeepL) and the optional DeepL API key: with
/// DeepL and no key, a field to type it and Wi-Fi transfer to paste it;
/// with a key, a button to remove it.
pub(super) struct TranslatePage {
    store: Store,
    waker: Waker,
    screen: Rect,
    /// The key row: a field that opens the typing panel.
    key_row: TextField,
    // Typing the key: a panel with the field above the keyboard.
    editing: bool,
    field: TextField,
    field_rect: Rect,
    keyboard: Keyboard,
    cancel: Button,
    save: Button,
}

impl TranslatePage {
    pub(super) fn new(t: &Theme, screen: Rect, store: Store, waker: Waker) -> Self {
        let mut keyboard = Keyboard::new(&store.settings().keyboard_layouts);
        keyboard.set_submit("Save");
        keyboard.place(screen, t);
        let mut this = Self {
            store,
            waker,
            screen,
            key_row: TextField::new("Type key"),
            editing: false,
            field: TextField::new("DeepL API key"),
            field_rect: Rect::default(),
            keyboard,
            cancel: Button::new("Cancel", ButtonKind::Secondary),
            save: Button::new("Save", ButtonKind::Primary),
        };
        this.place_panel(t);
        this
    }

    /// The panel's field and buttons, above the keyboard.
    fn place_panel(&mut self, t: &Theme) {
        let kb = self.keyboard.rect();
        let edit_h = (t.mm(14.0) + t.target + t.mm(3.0) + t.button_h + t.margin).min(kb.y);
        let edit_y = (kb.y - edit_h).max(0);
        let inner = Rect::new(self.screen.x + t.margin, edit_y + t.mm(14.0), self.screen.w - 2 * t.margin, edit_h);
        self.field_rect = Rect::new(inner.x, inner.y, inner.w, t.target);
        let gap = t.mm(3.0);
        let w = (inner.w - gap) / 2;
        let row_y = inner.y + t.target + t.mm(3.0);
        self.cancel.place(Rect::new(inner.x, row_y, w, t.button_h), t);
        self.save.place(Rect::new(inner.right() - w, row_y, w, t.button_h), t);
    }

    fn start_editing(&mut self) {
        self.editing = true;
        self.field = TextField::new("DeepL API key");
        self.field.limit = Some(256);
        self.field.focused = true;
        self.keyboard.visible = true;
        self.field.place(self.field_rect);
    }

    fn stop_editing(&mut self) {
        self.editing = false;
        self.field.focused = false;
        self.keyboard.visible = false;
    }

    /// Saves a typed key and switches to DeepL; a key that isn't one stays
    /// in the field with a toast saying why.
    fn save_key(&mut self, cx: &mut EventCx) {
        match parse_deepl_key(self.field.value()) {
            Ok(Some(key)) => {
                if super::save(&self.store, cx, "DeepL API key", |s| {
                    s.deepl_api_key = Some(key);
                    s.translate_provider = TranslateProvider::DeepL;
                }) {
                    cx.toast("DeepL API key saved", None);
                    self.stop_editing();
                }
            }
            Ok(None) => cx.toast("Enter an API key", None),
            Err(msg) => cx.toast(msg, None),
        }
    }

    fn apply_input(&mut self, input: &TextInput, cx: &mut EventCx) {
        if matches!(input, TextInput::Submit) {
            self.save_key(cx);
        } else {
            self.field.edit(input);
        }
    }
}

impl Page for TranslatePage {
    fn id(&self) -> PageId {
        PageId::Translate
    }

    fn sections(&self) -> Vec<Section> {
        let s = self.store.settings();
        let deepl = s.translate_provider == TranslateProvider::DeepL;
        let key = s.deepl_api_key.as_deref().map(deepl_tier);
        let selected = TranslateProvider::ALL.iter().position(|&p| p == s.translate_provider);
        let provider = Row::choice("provider", "Provider", vec!["Google", "DeepL"], selected)
            .search("Translation provider")
            .keywords(&["deepl", "google"])
            .note(message(deepl, key))
            .variants([message(!deepl, key)]);
        let mut rows = Vec::new();
        match (deepl, key.is_some()) {
            (true, false) => rows.push(Row::custom("deepl_key", "DeepL API key").keywords(&["token"])),
            (true, true) => {
                rows.push(Row::button("remove_key", "Remove key", ButtonKind::Secondary).search("Remove DeepL key"));
            }
            (false, true) => rows.push(Row::button("remove_key", "Remove DeepL key", ButtonKind::Secondary)),
            (false, false) => {}
        }
        if deepl {
            let kind = if key.is_some() { ButtonKind::Secondary } else { ButtonKind::Primary };
            rows.push(Row::button("transfer", "Wi-Fi transfer", kind).keywords(&["paste", "key"]));
        }
        let mut sections = vec![Section::new(vec![provider])];
        if !rows.is_empty() {
            sections.push(Section::labelled("DeepL API key", rows));
        }
        sections
    }

    fn on_row(&mut self, id: RowId, event: RowEvent, cx: &mut EventCx) -> Action {
        match (id, event) {
            ("provider", RowEvent::Choose(i)) => {
                super::save(&self.store, cx, "translation provider", |s| {
                    s.translate_provider = TranslateProvider::ALL[i];
                });
            }
            ("remove_key", RowEvent::Tap) => {
                if super::save(&self.store, cx, "DeepL API key", |s| s.deepl_api_key = None) {
                    cx.toast("DeepL API key removed", None);
                }
            }
            ("transfer", RowEvent::Tap) => {
                let screen = TransferScreen::new(cx.theme, cx.screen, self.store.clone(), self.waker.clone());
                return Action::Push(Box::new(screen));
            }
            _ => {}
        }
        Action::None
    }

    fn custom_height(&self, _id: RowId, _w: i32, t: &Theme, _text: &mut TextRenderer) -> i32 {
        t.target
    }

    fn draw_custom(&mut self, _id: RowId, rect: Rect, cx: &mut DrawCx) {
        self.key_row.place(rect);
        self.key_row.draw(cx);
    }

    fn custom_gesture(&mut self, _id: RowId, rect: Rect, g: &Gesture, _cx: &mut EventCx) -> Action {
        self.key_row.place(rect);
        if self.key_row.on_gesture(g) {
            self.start_editing();
        }
        Action::None
    }

    fn has_overlay(&self) -> bool {
        self.editing
    }

    fn draw_overlay(&mut self, cx: &mut DrawCx) {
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
    }

    fn overlay_gesture(&mut self, g: &Gesture, cx: &mut EventCx) -> Action {
        // Only touches on the keys: Cancel and Save are outside it.
        if let Some(input) = self.keyboard.on_gesture_inside(g, cx.theme) {
            if let Some(input) = input {
                self.apply_input(&input, cx);
            }
            return Action::None;
        }
        if self.field.on_gesture(g) {
            return Action::None;
        }
        if self.cancel.on_gesture(g) {
            self.stop_editing();
        } else if self.save.on_gesture(g) {
            self.save_key(cx);
        }
        Action::None
    }

    fn on_text_input(&mut self, input: &TextInput, cx: &mut EventCx) -> bool {
        if !self.editing {
            return false;
        }
        cx.redraw();
        self.apply_input(input, cx);
        true
    }
}

/// The panel for typing a key, above the keyboard, for `screens/fit_tests.rs`.
#[cfg(test)]
pub(super) fn fit_samples(t: &Theme, screen: Rect) -> Vec<crate::ui::fit::Parts> {
    let dir = tempfile::tempdir().unwrap();
    let page = TranslatePage::new(t, screen, Store::at(dir.path().join("data")), Waker::new(|| {}));
    let targets = [page.field_rect, page.cancel.rect(), page.save.rect()];
    vec![crate::ui::fit::Parts::new("Translate key panel", screen, targets).keyboard(page.keyboard.rect())]
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::super::lookup::LookupPage;
    use super::super::screen::SettingsPage;
    use super::super::screen::tests::{draw, tap};
    use super::*;
    use crate::screens::Screen;

    #[test]
    fn translate_page_switches_provider_and_manages_deepl_key() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::at(dir.path().join("data"));
        let (t, screen) = (Theme::for_dpi(300), Rect::new(0, 0, 1272, 1696));
        let env = super::super::Env { store: store.clone(), waker: Waker::new(|| {}), open_book: None };
        let mut lookup = SettingsPage::new(&t, screen, store.clone(), LookupPage::new(env));
        draw(&mut lookup, &t, screen);
        let row = lookup.control("translate");
        let (Action::Push(pushed), _) = tap(&mut lookup, &t, screen, row) else { panic!("the row opens the page") };
        assert_eq!(pushed.name(), "Translate");
        assert_eq!(PageId::Translate.summary(&store), "Google");

        // Switch to DeepL.
        let mut page = SettingsPage::new(
            &t,
            screen,
            store.clone(),
            TranslatePage::new(&t, screen, store.clone(), Waker::new(|| {})),
        );
        draw(&mut page, &t, screen);
        let deepl = page.control("provider").columns(2, 0)[1];
        tap(&mut page, &t, screen, deepl);
        assert_eq!(store.settings().translate_provider, TranslateProvider::DeepL);
        assert_eq!(PageId::Translate.summary(&store), "DeepL (no key)");

        // Cancel, beside the keyboard, closes the empty key panel.
        draw(&mut page, &t, screen);
        let key_row = page.control("deepl_key");
        tap(&mut page, &t, screen, key_row);
        assert!(page.page.editing && !page.can_auto_turn(), "typed text would be lost");
        let cancel = page.page.cancel.rect();
        tap(&mut page, &t, screen, cancel);
        assert!(!page.page.editing);

        // Type and save a Free API key on the device.
        tap(&mut page, &t, screen, key_row);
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
        assert!(page.on_text_input(&TextInput::Insert("abc-123:fx".into()), &mut cx));
        let save = page.page.save.rect();
        let (_, toast) = tap(&mut page, &t, screen, save);
        assert_eq!(toast.as_deref(), Some("DeepL API key saved"));
        assert_eq!(store.settings().deepl_api_key.as_deref(), Some("abc-123:fx"));
        assert_eq!(PageId::Translate.summary(&store), "DeepL (Free)");
        assert!(!page.page.editing);

        // Remove key clears it.
        draw(&mut page, &t, screen);
        let remove = page.control("remove_key");
        tap(&mut page, &t, screen, remove);
        assert_eq!(store.settings().deepl_api_key, None);
        assert_eq!(PageId::Translate.summary(&store), "DeepL (no key)");
    }
}
