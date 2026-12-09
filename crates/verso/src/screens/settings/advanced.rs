//! Settings → Advanced: text shaping, hanging punctuation, confirming exit,
//! and in developer mode the Developer screen.
use crate::document::TextShaping;
use crate::i18n::{self, tr};
use crate::screens::developer::DeveloperScreen;
use crate::screens::{Action, EventCx};
use crate::store::{Settings, Store};

use super::model::{Page, Row, RowEvent, RowId, Section};
use super::{PageId, join, save};

fn shaping_names() -> [&'static str; 3] {
    [tr("Full"), tr("Light"), "FreeType"]
}

fn shaping_note(shaping: TextShaping) -> &'static str {
    match shaping {
        TextShaping::Full => tr(
            "HarfBuzz with ligatures such as “fi” and “Th”, and full support for scripts like Arabic or Hindi. The slowest to lay out a book.",
        ),
        TextShaping::Light => tr(
            "HarfBuzz with kerning but no ligatures; books lay out 10–30% faster, while Arabic, Hebrew and other complex scripts use Full automatically. The default.",
        ),
        TextShaping::FreeType => tr(
            "The simplest shaping. Books lay out about three times faster, but without ligatures, and spacing and hyphenation can look rougher.",
        ),
    }
}

fn shaping_index(shaping: TextShaping) -> usize {
    TextShaping::ALL.iter().position(|&m| m == shaping).unwrap_or(1)
}

pub(super) fn summary(s: &Settings) -> String {
    let shaping = shaping_names()[shaping_index(s.text_shaping)];
    let shaping_s =
        if i18n::is_ru() { format!("шейпинг: {shaping}") } else { format!("{shaping} text shaping") };
    join(&[
        Some(shaping_s),
        s.hanging_punctuation.then(|| tr("hanging punctuation").into()),
        s.confirm_exit.then(|| tr("exit confirmation").into()),
        s.developer.then(|| tr("developer mode").into()),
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
        let mut sections = vec![Section::new(vec![
            Row::choice("shaping", tr("Text shaping"), shaping_names().to_vec(), Some(shaping_index(s.text_shaping)))
                .note(shaping_note(s.text_shaping))
                .variants(TextShaping::ALL.map(shaping_note))
                .keywords(&["ligatures", "scripts", "fonts", "лигатуры", "шрифты"]),
            Row::switch("hanging", tr("Hanging punctuation"), s.hanging_punctuation)
                .note(tr("Punctuation at line ends hangs into the margin."))
                .keywords(&["typography", "margin", "типографика", "пунктуация"]),
            Row::text("next_book", tr("Both apply from the next book you open.")),
        ])];
        sections.push(Section::new(vec![
            Row::switch("confirm_exit", tr("Confirm before exiting"), s.confirm_exit)
                .note(tr("Ask before closing Verso, and whether to stop SSH if it’s running."))
                .keywords(&["quit", "close", "ssh", "выход"]),
        ]));
        if s.developer {
            sections.push(Section::new(vec![Row::link("developer", tr("Developer")).keywords(&["debug", "отладка"])]));
        }
        sections
    }

    fn on_row(&mut self, id: RowId, event: RowEvent, cx: &mut EventCx) -> Action {
        let store = &self.store;
        match (id, event) {
            ("shaping", RowEvent::Choose(i)) => {
                save(store, cx, "text shaping", |s| s.text_shaping = TextShaping::ALL[i]);
            }
            ("hanging", RowEvent::Switch(on)) => {
                save(store, cx, "hanging punctuation", |s| s.hanging_punctuation = on);
            }
            ("confirm_exit", RowEvent::Switch(on)) => {
                save(store, cx, "exit confirmation", |s| s.confirm_exit = on);
            }
            ("developer", RowEvent::Tap) => return Action::Push(Box::new(DeveloperScreen::new(cx.theme, cx.screen))),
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
