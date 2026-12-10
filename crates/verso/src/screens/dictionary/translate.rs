//! The Translate tab for one word or passage: its translation, and what keeps
//! it from being asked for.
use super::{
    content::plain,
    tabs::{Languages, Slot, error_message, message},
};
use crate::{
    gfx::StyledBlock,
    i18n::L10n,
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
use std::borrow::Cow;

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
    pub fn source_label(&self, languages: &Languages, l10n: L10n) -> String {
        match (languages.source, self.detected()) {
            (Some(source), _) => crate::screens::format::language_label(source, l10n).into_owned(),
            (None, Some(detected)) => l10n.fmt(
                "lookup-translate-auto-detected",
                &[("language", crate::screens::format::language_name(detected, l10n).into_owned().into())],
            ),
            (None, None) => l10n.t("lookup-translate-auto").into_owned(),
        }
    }

    /// What shows under the tab's row once a language is chosen.
    pub fn content(&self, languages: &Languages, t: &Theme, l10n: L10n) -> Vec<StyledBlock> {
        let line = |s: &str| vec![plain(s.into(), t.body, true)];
        if let Some(language) = self.already_in(languages) {
            let title = l10n.fmt(
                "lookup-translate-already-in",
                &[("language", crate::screens::format::language_name(language, l10n).into_owned().into())],
            );
            return message(&title, &l10n.t("lookup-translate-already-in-body"), t);
        }
        match &self.0 {
            Slot::Unasked => line(&l10n.t("lookup-translate-unasked")),
            Slot::Waiting(_) => line(&l10n.t("lookup-translate-waiting")),
            Slot::Done(Ok(translation)) => {
                let mut blocks = Vec::new();
                for text in translation.text.lines().map(str::trim).filter(|l| !l.is_empty()) {
                    blocks.push(plain(text.into(), t.dictionary_body, true));
                    blocks.push(StyledBlock::Gap(t.dictionary_body.line_height() / 2.0));
                }
                blocks.push(plain(attribution(translation, languages, l10n), t.small.gray(INK2), true));
                blocks
            }
            Slot::Done(Err(e)) => {
                let provider = languages.target.map_or(Provider::Google, |target| {
                    effective_provider(languages.provider, languages.deepl_api_key.as_deref(), languages.source, target)
                });
                let service = provider_display_name(provider, l10n);
                error_message(e, &service, t, l10n)
            }
        }
    }
}

fn provider_display_name(provider: Provider, l10n: L10n) -> Cow<'static, str> {
    match provider {
        Provider::Google => l10n.t("lookup-provider-google"),
        Provider::DeepL => Cow::Borrowed("DeepL"),
    }
}

/// The service that answered and, when DeepL is chosen but Google answered,
/// why: otherwise the switch goes unnoticed.
fn attribution(translation: &Translation, l: &Languages, l10n: L10n) -> String {
    let service = provider_display_name(translation.provider, l10n);
    let why = match (l.provider, translation.provider, l.target) {
        (Provider::DeepL, Provider::Google, Some(target)) => {
            deepl_fallback(l.deepl_api_key.as_deref(), l.source, target)
        }
        _ => None,
    };
    match why {
        None => service.into_owned(),
        Some(Fallback::NoKey) => l10n.fmt("lookup-translate-fallback-no-key", &[("service", service.as_ref().into())]),
        Some(Fallback::Into(language)) => l10n.fmt(
            "lookup-translate-fallback-into",
            &[
                ("service", service.as_ref().into()),
                ("language", crate::screens::format::language_name(language, l10n).into_owned().into()),
            ],
        ),
        Some(Fallback::From(language)) => l10n.fmt(
            "lookup-translate-fallback-from",
            &[
                ("service", service.as_ref().into()),
                ("language", crate::screens::format::language_name(language, l10n).into_owned().into()),
            ],
        ),
    }
}

/// The services to translate with, in `Provider::ALL`'s order. Only shown
/// with a DeepL key: DeepL's row says beforehand when Google answers instead.
pub fn provider_rows(l: &Languages, l10n: L10n) -> Vec<Row> {
    let chosen_label = l10n.t("lookup-choice-chosen");
    let chosen = |p: Provider| if l.provider == p { chosen_label.as_ref() } else { "" };
    Provider::ALL
        .iter()
        .map(|&provider| match provider {
            Provider::Google => Row::new(l10n.t("lookup-provider-google"))
                .sub(l10n.t("lookup-provider-google-sub"))
                .value(chosen(provider)),
            Provider::DeepL => {
                let key = l.deepl_api_key.as_deref();
                let name = format!("DeepL {}", key.map_or("", |k| deepl_tier(k).label()));
                let why = l.target.and_then(|target| deepl_fallback(key, l.source, target));
                let sub = match why {
                    Some(Fallback::Into(language)) => l10n.fmt(
                        "lookup-provider-deepl-no-into",
                        &[("language", crate::screens::format::language_name(language, l10n).into_owned().into())],
                    ),
                    Some(Fallback::From(language)) => l10n.fmt(
                        "lookup-provider-deepl-no-from",
                        &[("language", crate::screens::format::language_name(language, l10n).into_owned().into())],
                    ),
                    Some(Fallback::NoKey) | None => l10n.t("lookup-provider-deepl-api-key").into_owned(),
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
