//! Settings → Dictionaries & translation → Translate: the translation provider and the DeepL
//! API key, typed on the device (in a panel above the keyboard), pasted in
//! Wi-Fi transfer, or removed.
use crate::geom::Rect;
use crate::gfx::TextRenderer;
use crate::i18n::L10n;
use crate::online::translate::{DeepLTier, deepl_tier, parse_deepl_key};
use crate::platform::{TextInput, Waker};
use crate::screens::transfer::TransferScreen;
use crate::screens::{Action, EventCx};
use crate::store::{Settings, Store, TranslateProvider};
use crate::ui::gesture::Gesture;
use crate::ui::theme::Theme;
use crate::ui::widget::DrawCx;
use crate::ui::widgets::{ButtonKind, TextField};

use super::PageId;
use super::input_panel::{InputPanel, PanelEvent};
use super::model::{Page, Row, RowEvent, RowId, Section};

/// The Translate row's value: the provider, and the key's tier.
pub(super) fn translate_summary(settings: &Settings, l10n: L10n) -> String {
    match settings.translate_provider {
        TranslateProvider::Google => "Google".into(),
        TranslateProvider::DeepL => match settings.deepl_api_key.as_deref() {
            Some(key) => l10n.fmt("translate-summary-deepl-tier", &[("tier", deepl_tier(key).label().into())]),
            None => l10n.t("translate-summary-deepl-no-key").into_owned(),
        },
    }
}

/// The provider's note.
fn message(deepl: bool, key: Option<DeepLTier>, l10n: L10n) -> String {
    match (deepl, key) {
        (false, None) => l10n.t("translate-note-google").into_owned(),
        (false, Some(tier)) => l10n.fmt("translate-note-google-with-key", &[("tier", tier.label().into())]),
        (true, Some(tier)) => l10n.fmt("translate-note-deepl-with-key", &[("tier", tier.label().into())]),
        (true, None) => l10n.t("translate-note-deepl-no-key").into_owned(),
    }
}

/// The provider (Google or DeepL) and the optional DeepL API key: with
/// DeepL and no key, a field to type it and Wi-Fi transfer to paste it;
/// with a key, a button to remove it.
pub(super) struct TranslatePage {
    store: Store,
    waker: Waker,
    /// The key row: a field that opens the typing panel.
    key_row: TextField,
    panel: InputPanel,
}

impl TranslatePage {
    pub(super) fn new(t: &Theme, screen: Rect, store: Store, waker: Waker) -> Self {
        let l10n = store.l10n();
        let panel = InputPanel::new(
            t,
            screen,
            &store.settings().keyboard_layouts,
            l10n.t("translate-enter-key"),
            l10n.t("translate-deepl-key"),
            l10n,
        );
        Self { store, waker, key_row: TextField::new(l10n.t("translate-type-key")), panel }
    }

    /// Saves a typed key and switches to DeepL; a key that isn't one stays
    /// in the field with a toast saying why.
    fn save_key(&mut self, cx: &mut EventCx) {
        match parse_deepl_key(self.panel.field.value()) {
            Ok(Some(key)) => {
                if super::save(&self.store, cx, "settings-what-deepl-key", |s| {
                    s.deepl_api_key = Some(key);
                    s.translate_provider = TranslateProvider::DeepL;
                }) {
                    cx.toast(cx.l10n.t("translate-key-saved"), None);
                    self.panel.close();
                }
            }
            Ok(None) => cx.toast(cx.l10n.t("translate-enter-api-key"), None),
            Err(why) => cx.toast(crate::screens::format::deepl_key_error(why, cx.l10n), None),
        }
    }

    fn apply_input(&mut self, input: &TextInput, cx: &mut EventCx) {
        if matches!(input, TextInput::Submit) {
            self.save_key(cx);
        } else {
            self.panel.field.edit(input);
        }
    }
}

impl Page for TranslatePage {
    fn id(&self) -> PageId {
        PageId::Translate
    }

    fn sections(&self) -> Vec<Section> {
        let s = self.store.settings();
        let l10n = self.store.l10n();
        let deepl = s.translate_provider == TranslateProvider::DeepL;
        let key = s.deepl_api_key.as_deref().map(deepl_tier);
        let selected = TranslateProvider::ALL.iter().position(|&p| p == s.translate_provider);
        let provider = Row::choice("provider", l10n.t("translate-provider"), ["Google", "DeepL"], selected)
            .search(l10n.t("translate-provider-search"))
            .keywords(l10n.keywords("translate-kw-provider"))
            .note(message(deepl, key, l10n))
            .variants([message(!deepl, key, l10n)]);
        let mut rows = Vec::new();
        match (deepl, key.is_some()) {
            (true, false) => {
                rows.push(
                    Row::custom("deepl_key", l10n.t("translate-deepl-key")).keywords(l10n.keywords("translate-kw-key")),
                );
            }
            (true, true) => {
                rows.push(
                    Row::button("remove_key", l10n.t("translate-remove-key"), ButtonKind::Secondary)
                        .search(l10n.t("translate-remove-key-search")),
                );
            }
            (false, true) => {
                rows.push(Row::button("remove_key", l10n.t("translate-remove-key-search"), ButtonKind::Secondary));
            }
            (false, false) => {}
        }
        if deepl {
            let kind = if key.is_some() { ButtonKind::Secondary } else { ButtonKind::Primary };
            rows.push(
                Row::button("transfer", l10n.t("translate-wifi-transfer"), kind)
                    .keywords(l10n.keywords("translate-kw-transfer")),
            );
        }
        let mut sections = vec![Section::new(vec![provider])];
        if !rows.is_empty() {
            sections.push(Section::labelled(l10n.t("translate-deepl-key"), rows));
        }
        sections
    }

    fn on_row(&mut self, id: RowId, event: RowEvent, cx: &mut EventCx) -> Action {
        match (id, event) {
            ("provider", RowEvent::Choose(i)) => {
                super::save(&self.store, cx, "settings-what-provider", |s| {
                    s.translate_provider = TranslateProvider::ALL[i];
                });
            }
            ("remove_key", RowEvent::Tap) => {
                if super::save(&self.store, cx, "settings-what-deepl-key", |s| s.deepl_api_key = None) {
                    cx.toast(cx.l10n.t("translate-key-removed"), None);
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

    fn custom_gesture(&mut self, _id: RowId, rect: Rect, g: &Gesture, cx: &mut EventCx) -> Action {
        self.key_row.place(rect);
        if self.key_row.on_gesture(g) {
            self.panel.open(cx.theme, "", 256);
        }
        Action::None
    }

    fn has_overlay(&self) -> bool {
        self.panel.open
    }

    fn draw_overlay(&mut self, cx: &mut DrawCx) {
        self.panel.draw(cx);
    }

    fn overlay_gesture(&mut self, g: &Gesture, cx: &mut EventCx) -> Action {
        match self.panel.on_gesture(g, cx.theme) {
            Some(PanelEvent::Input(input)) => self.apply_input(&input, cx),
            Some(PanelEvent::Cancel) => self.panel.close(),
            Some(PanelEvent::Save) => self.save_key(cx),
            None => {}
        }
        Action::None
    }

    fn on_text_input(&mut self, input: &TextInput, cx: &mut EventCx) -> bool {
        if !self.panel.open {
            return false;
        }
        cx.redraw();
        self.apply_input(input, cx);
        true
    }
}

/// The panel for typing a key, above the keyboard, for `screens/fit_tests.rs`.
#[cfg(test)]
pub(super) fn fit_samples(
    t: &Theme,
    screen: Rect,
    text: &mut crate::gfx::TextRenderer,
    l10n: L10n,
) -> Vec<crate::ui::fit::Parts> {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::at(dir.path().join("data"));
    let _ = store.update_settings(|s| s.language = l10n.code().to_owned());
    let page = TranslatePage::new(t, screen, store, Waker::new(|| {}));
    page.panel.fit_parts("Translate key panel", text, t, l10n)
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
        let env = super::super::screen::tests::env(&store);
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
        assert!(page.page.panel.open && !page.can_auto_turn(), "typed text would be lost");
        let cancel = page.page.panel.cancel.rect();
        tap(&mut page, &t, screen, cancel);
        assert!(!page.page.panel.open);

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
            swipe: &mut None,
            battery: None,
            dark: false,
            l10n: crate::i18n::L10n::default(),
        };
        assert!(page.on_text_input(&TextInput::Insert("abc-123:fx".into()), &mut cx));
        let save = page.page.panel.save.rect();
        let (_, toast) = tap(&mut page, &t, screen, save);
        assert_eq!(toast.as_deref(), Some("DeepL API key saved"));
        assert_eq!(store.settings().deepl_api_key.as_deref(), Some("abc-123:fx"));
        assert_eq!(PageId::Translate.summary(&store), "DeepL (Free)");
        assert!(!page.page.panel.open);

        // Remove key clears it.
        draw(&mut page, &t, screen);
        let remove = page.control("remove_key");
        tap(&mut page, &t, screen, remove);
        assert_eq!(store.settings().deepl_api_key, None);
        assert_eq!(PageId::Translate.summary(&store), "DeepL (no key)");
    }
}
