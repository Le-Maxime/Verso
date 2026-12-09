//! Settings → Advanced: text shaping, hanging punctuation, confirming exit,
//! and in developer mode the Developer screen.
use std::borrow::Cow;

use crate::document::TextShaping;
use crate::i18n::L10n;
use crate::screens::developer::DeveloperScreen;
use crate::screens::{Action, EventCx};
use crate::store::{Settings, Store};

use super::model::{Page, Row, RowEvent, RowId, Section};
use super::{PageId, join, save};

fn shaping_names(l10n: L10n) -> [Cow<'static, str>; 3] {
    [l10n.t("advanced-shaping-full"), l10n.t("advanced-shaping-light"), Cow::Borrowed("FreeType")]
}

fn shaping_note(shaping: TextShaping, l10n: L10n) -> Cow<'static, str> {
    let key = match shaping {
        TextShaping::Full => "advanced-shaping-full-note",
        TextShaping::Light => "advanced-shaping-light-note",
        TextShaping::FreeType => "advanced-shaping-freetype-note",
    };
    l10n.t(key)
}

fn shaping_index(shaping: TextShaping) -> usize {
    TextShaping::ALL.iter().position(|&m| m == shaping).unwrap_or(1)
}

pub(super) fn summary(s: &Settings, l10n: L10n) -> String {
    let shaping = &shaping_names(l10n)[shaping_index(s.text_shaping)];
    let shaping_s = l10n.fmt("advanced-summary-shaping", &[("shaping", shaping.as_ref().into())]);
    join(&[
        Some(shaping_s),
        s.hanging_punctuation.then(|| l10n.t("advanced-summary-hanging").into_owned()),
        s.confirm_exit.then(|| l10n.t("advanced-summary-confirm-exit").into_owned()),
        s.developer.then(|| l10n.t("advanced-summary-developer").into_owned()),
    ])
}

pub(super) struct AdvancedPage {
    store: Store,
}

impl AdvancedPage {
    pub(super) fn new(store: Store) -> Self {
        Self { store }
    }
}

impl Page for AdvancedPage {
    fn id(&self) -> PageId {
        PageId::Advanced
    }

    fn sections(&self) -> Vec<Section> {
        let s = self.store.settings();
        let l10n = self.store.l10n();
        let mut sections = vec![Section::new(vec![
            Row::choice(
                "shaping",
                l10n.t("advanced-shaping"),
                shaping_names(l10n),
                Some(shaping_index(s.text_shaping)),
            )
            .note(shaping_note(s.text_shaping, l10n))
            .variants(TextShaping::ALL.map(|m| shaping_note(m, l10n)))
            .keywords(l10n.keywords("advanced-kw-shaping")),
            Row::switch("hanging", l10n.t("advanced-hanging"), s.hanging_punctuation)
                .note(l10n.t("advanced-hanging-note"))
                .keywords(l10n.keywords("advanced-kw-hanging")),
            Row::text("next_book", l10n.t("advanced-next-book")),
        ])];
        sections.push(Section::new(vec![
            Row::switch("confirm_exit", l10n.t("advanced-confirm-exit"), s.confirm_exit)
                .note(l10n.t("advanced-confirm-exit-note"))
                .keywords(l10n.keywords("advanced-kw-confirm-exit")),
        ]));
        if s.developer {
            sections.push(Section::new(vec![
                Row::link("developer", l10n.t("advanced-developer")).keywords(l10n.keywords("advanced-kw-developer")),
            ]));
        }
        sections
    }

    fn on_row(&mut self, id: RowId, event: RowEvent, cx: &mut EventCx) -> Action {
        let store = &self.store;
        match (id, event) {
            ("shaping", RowEvent::Choose(i)) => {
                save(store, cx, "settings-what-text-shaping", |s| s.text_shaping = TextShaping::ALL[i]);
            }
            ("hanging", RowEvent::Switch(on)) => {
                save(store, cx, "settings-what-hanging", |s| s.hanging_punctuation = on);
            }
            ("confirm_exit", RowEvent::Switch(on)) => {
                save(store, cx, "settings-what-exit-confirm", |s| s.confirm_exit = on);
            }
            ("developer", RowEvent::Tap) => {
                return Action::Push(Box::new(DeveloperScreen::new(cx.theme, cx.screen, cx.l10n)));
            }
            _ => {}
        }
        Action::None
    }
}

#[cfg(test)]
mod tests {
    use super::super::SettingsPage;
    use super::super::screen::tests::{draw, tap};
    use super::*;
    use crate::geom::Rect;
    use crate::ui::theme::Theme;

    #[test]
    fn confirm_exit_saves_from_advanced() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::at(dir.path().join("data"));
        let (t, screen) = (Theme::for_dpi(300), Rect::new(0, 0, 1272, 1696));
        let mut page = SettingsPage::new(&t, screen, store.clone(), AdvancedPage::new(store.clone()));
        draw(&mut page, &t, screen);
        let confirm = page.control("confirm_exit");
        tap(&mut page, &t, screen, confirm);
        assert!(store.settings().confirm_exit);
    }
}
