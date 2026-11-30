//! Settings → Advanced: text shaping and hanging punctuation, and in
//! developer mode the Developer screen.
use crate::document::TextShaping;
use crate::screens::developer::DeveloperScreen;
use crate::screens::{Action, EventCx};
use crate::store::{Settings, Store};

use super::model::{Page, Row, RowEvent, RowId, Section};
use super::{PageId, join, save};

const SHAPING_NAMES: [&str; 3] = ["Full", "Light", "FreeType"];

fn shaping_note(shaping: TextShaping) -> &'static str {
    match shaping {
        TextShaping::Full => {
            "HarfBuzz with ligatures such as “fi” and “Th”, and full support for scripts like Arabic or Hindi. The slowest to lay out a book."
        }
        TextShaping::Light => {
            "HarfBuzz with kerning but no ligatures. Lines break as with Full, and books lay out 10–30% faster. The default."
        }
        TextShaping::FreeType => {
            "The simplest shaping. Books lay out about three times faster, but without ligatures, and spacing and hyphenation can look rougher."
        }
    }
}

fn shaping_index(shaping: TextShaping) -> usize {
    TextShaping::ALL.iter().position(|&m| m == shaping).unwrap_or(1)
}

pub(super) fn summary(s: &Settings) -> String {
    join(&[
        Some(format!("{} text shaping", SHAPING_NAMES[shaping_index(s.text_shaping)])),
        s.hanging_punctuation.then(|| "hanging punctuation".into()),
        s.developer.then(|| "developer mode".into()),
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
            Row::choice("shaping", "Text shaping", SHAPING_NAMES.to_vec(), Some(shaping_index(s.text_shaping)))
                .note(shaping_note(s.text_shaping))
                .variants(TextShaping::ALL.map(shaping_note))
                .keywords(&["ligatures", "scripts", "fonts"]),
            Row::switch("hanging", "Hanging punctuation", s.hanging_punctuation)
                .note("Punctuation at line ends hangs into the margin.")
                .keywords(&["typography", "margin"]),
            Row::text("next_book", "Both apply from the next book you open."),
        ])];
        if s.developer {
            sections.push(Section::new(vec![Row::link("developer", "Developer").keywords(&["debug"])]));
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
            ("developer", RowEvent::Tap) => return Action::Push(Box::new(DeveloperScreen::new(cx.theme, cx.screen))),
            _ => {}
        }
        Action::None
    }
}
