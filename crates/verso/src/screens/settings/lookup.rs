//! Settings → Dictionaries & translation: links to the Dictionaries screen
//! (sets, order and folders), Get dictionaries and the Translate page.
use crate::i18n::tr;
use crate::screens::dictionaries::Dictionaries;
use crate::screens::get_dictionaries::GetDictionaries;
use crate::screens::{Action, EventCx};

use super::model::{Page, Row, RowEvent, RowId, Section};
use super::{Env, PageId};

pub(super) struct LookupPage {
    env: Env,
}

impl LookupPage {
    pub(super) fn new(env: Env) -> Self {
        Self { env }
    }
}

impl Page for LookupPage {
    fn id(&self) -> PageId {
        PageId::Lookup
    }

    fn sections(&self) -> Vec<Section> {
        vec![Section::new(vec![
            Row::link("dictionaries", tr("Dictionaries")).sub(tr("StarDict sets, order and folders")).keywords(&[
                "stardict",
                "lookup",
                "definitions",
                "words",
                "languages",
                "словари",
                "слова",
            ]),
            Row::link("get_dictionaries", tr("Get dictionaries")).sub(tr("Free dictionaries to download")).keywords(&[
                "download",
                "install",
                "wiktionary",
                "thesaurus",
                "скачать",
                "установить",
            ]),
            Row::link("translate", PageId::Translate.title())
                .value(PageId::Translate.summary(&self.env.store))
                .opens(PageId::Translate),
        ])]
    }

    fn on_row(&mut self, id: RowId, event: RowEvent, cx: &mut EventCx) -> Action {
        let env = &self.env;
        match (id, event) {
            ("dictionaries", RowEvent::Tap) => Action::Push(Box::new(Dictionaries::new(
                cx.theme,
                cx.screen,
                env.store.clone(),
                env.waker.clone(),
                None,
            ))),
            ("get_dictionaries", RowEvent::Tap) => {
                Action::Push(Box::new(GetDictionaries::new(cx.theme, cx.screen, env.store.clone(), env.waker.clone())))
            }
            ("translate", RowEvent::Tap) => Action::Push(PageId::Translate.open(cx.theme, cx.screen, env)),
            _ => Action::None,
        }
    }
}
