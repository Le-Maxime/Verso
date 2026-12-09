//! The Translate tab for one word or passage: its translation, and what keeps
//! it from being asked for.
use super::{
    content::plain,
    tabs::{Languages, Slot, message},
};
use crate::{
    dictionary::languages::language_name,
    gfx::StyledBlock,
    online::{
        Answer, Error, Reply, Request, Worker,
        translate::{
            Fallback, Provider, Translation, check, deepl_fallback, deepl_tier, effective_provider, languages,
            same_language,
        },
    },
    ui::{
        theme::{INK2, Theme},
        widgets::Row,
    },
};

#[derive(Default)]
pub struct Translate(Slot<Translation>);

impl Translate {
    pub fn is_unasked(&self) -> bool {
        matches!(self.0, Slot::Unasked)
    }

    pub fn waiting(&self) -> bool {
        self.0.waiting()
    }

    /// Asks unless it already did or no language to translate into is chosen.
    /// What can't be translated is refused here, before a thread starts.
    pub fn ask(&mut self, worker: &Worker, languages: &Languages, text: &str) {
        let Some(target) = languages.target.filter(|_| self.is_unasked()) else { return };
        self.0 = match check(text, languages.source, target) {
            Ok(()) => {
                let source = languages.source.map(Into::into);
                Slot::Waiting(worker.request(Request::Translate {
                    text: text.into(),
                    source,
                    target: target.into(),
                    provider: languages.provider,
                    api_key: languages.deepl_api_key.clone(),
                }))
            }
            Err(e) => Slot::Done(Err(e)),
        };
    }

    /// Takes in a reply; false when it isn't waited for.
    pub fn receive(&mut self, reply: Reply) -> bool {
        if !self.0.waits_for(reply.id) {
            return false;
        }
        self.0 = Slot::Done(match reply.result {
            Ok(Answer::Translation(translation)) => Ok(translation),
            Ok(_) => Err(Error::Unreadable),
            Err(e) => Err(e),
        });
        true
    }

    pub fn error(&self) -> Option<&Error> {
        self.0.error()
    }

    pub fn finished(self) -> Self {
        Self(self.0.finished())
    }

    /// The language the service found the text to be in.
    pub fn detected(&self) -> Option<&str> {
        if let Slot::Done(Ok(translation)) = &self.0 { translation.detected.as_deref() } else { None }
    }

    /// The text is already in the language to translate into, so another one
    /// is needed.
    pub fn needs_another_language(&self, languages: &Languages) -> bool {
        self.already_in(languages).is_some() || self.error() == Some(&Error::SameLanguage)
    }

    fn already_in(&self, languages: &Languages) -> Option<&str> {
        let target = languages.target.filter(|_| languages.source.is_none())?;
        self.detected().filter(|detected| same_language(detected, target))
    }

    /// The source button's label.
    pub fn source_label(&self, languages: &Languages) -> String {
        match (languages.source, self.detected()) {
            (Some(source), _) => language_name(source).into(),
            (None, Some(detected)) => {
                let auto = crate::i18n::tr("Auto");
                format!("{auto} ({})", language_name(detected))
            }
            (None, None) => crate::i18n::tr("Auto").into(),
        }
    }

    /// What shows under the tab's row once a language is chosen.
    pub fn content(&self, languages: &Languages, t: &Theme) -> Vec<StyledBlock> {
        let line = |s: &str| vec![plain(s.into(), t.body, true)];
        if let Some(language) = self.already_in(languages) {
            let title = if crate::i18n::is_ru() {
                format!("Это уже язык: {}", language_name(language))
            } else {
                format!("This is already {}", language_name(language))
            };
            return message(
                &title,
                crate::i18n::tr("It’s in the language you translate into. Choose another one for it."),
                t,
            );
        }
        match &self.0 {
            Slot::Unasked => line(crate::i18n::tr("Edit the words above to translate them.")),
            Slot::Waiting(_) => line(crate::i18n::tr("Translating…")),
            Slot::Done(Ok(translation)) => {
                let mut blocks = Vec::new();
                for text in translation.text.lines().map(str::trim).filter(|l| !l.is_empty()) {
                    blocks.push(plain(text.into(), t.dictionary_body, true));
                    blocks.push(StyledBlock::Gap(t.dictionary_body.line_height() / 2.0));
                }
                blocks.push(plain(attribution(translation, languages), t.small.gray(INK2), true));
                blocks
            }
            Slot::Done(Err(e)) => {
                let service = languages
                    .target
                    .map_or(Provider::Google, |target| {
                        effective_provider(
                            languages.provider,
                            languages.deepl_api_key.as_deref(),
                            languages.source,
                            target,
                        )
                    })
                    .service_name();
                message(&e.title(service), &e.plain(), t)
            }
        }
    }
}

/// The service that answered and, when DeepL is chosen but Google answered,
/// why: otherwise the switch goes unnoticed.
fn attribution(translation: &Translation, l: &Languages) -> String {
    let service = translation.provider.service_name();
    let why = match (l.provider, translation.provider, l.target) {
        (Provider::DeepL, Provider::Google, Some(target)) => {
            deepl_fallback(l.deepl_api_key.as_deref(), l.source, target)
        }
        _ => None,
    };
    let ru = crate::i18n::is_ru();
    match why {
        None => service.into(),
        Some(Fallback::NoKey) => {
            if ru {
                format!("{service} · Нет ключа DeepL")
            } else {
                format!("{service} · No DeepL key saved")
            }
        }
        Some(Fallback::Into(language)) => {
            if ru {
                format!("{service} · DeepL не переводит на {}", language_name(language))
            } else {
                format!("{service} · DeepL doesn’t translate into {}", language_name(language))
            }
        }
        Some(Fallback::From(language)) => {
            if ru {
                format!("{service} · DeepL не переводит с {}", language_name(language))
            } else {
                format!("{service} · DeepL doesn’t translate from {}", language_name(language))
            }
        }
    }
}

/// The services to translate with, in `Provider::ALL`'s order. Only shown
/// with a DeepL key: DeepL's row says beforehand when Google answers instead.
pub fn provider_rows(l: &Languages) -> Vec<Row> {
    let ru = crate::i18n::is_ru();
    let chosen = |p: Provider| if l.provider == p { crate::i18n::tr("Chosen") } else { "" };
    Provider::ALL
        .iter()
        .map(|&provider| match provider {
            Provider::Google => Row::new(crate::i18n::tr("Google Translate"))
                .sub(crate::i18n::tr("No setup needed"))
                .value(chosen(provider)),
            Provider::DeepL => {
                let key = l.deepl_api_key.as_deref();
                let name = format!("DeepL {}", key.map_or("", |k| deepl_tier(k).label()));
                let why = l.target.and_then(|target| deepl_fallback(key, l.source, target));
                let sub = match why {
                    Some(Fallback::Into(language)) => {
                        if ru {
                            format!("Не переводит на {}, отвечает Google", language_name(language))
                        } else {
                            format!("Doesn’t translate into {}, so Google answers", language_name(language))
                        }
                    }
                    Some(Fallback::From(language)) => {
                        if ru {
                            format!("Не переводит с {}, отвечает Google", language_name(language))
                        } else {
                            format!("Doesn’t translate from {}, so Google answers", language_name(language))
                        }
                    }
                    Some(Fallback::NoKey) | None => crate::i18n::tr("With your API key").into(),
                };
                Row::new(name.trim_end()).sub(sub).value(chosen(provider))
            }
        })
        .collect()
}

/// The languages to translate into, the likely ones first: the one in use,
/// English and the book's.
pub fn targets(l: &Languages) -> Vec<&'static str> {
    likely_first([l.target, Some("en"), l.written])
}

/// The languages to translate from, the likely ones first. None detects it.
pub fn sources(l: &Languages, detected: Option<&str>) -> Vec<Option<&'static str>> {
    let detected = detected.and_then(crate::online::translate::language);
    std::iter::once(None).chain(likely_first([l.source, detected, l.written]).into_iter().map(Some)).collect()
}

fn likely_first(likely: [Option<&'static str>; 3]) -> Vec<&'static str> {
    let mut all = Vec::new();
    for language in likely.into_iter().flatten().chain(languages()) {
        if !all.contains(&language) {
            all.push(language);
        }
    }
    all
}
