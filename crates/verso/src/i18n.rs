//! Interface language selection and translation helpers.
//!
//! Translations live in `crates/verso/locales/<code >.json` as a flat JSON map
//! `"English": "Translation"`. To add a new language:
//! 1. Copy `locales/ru.json` to `locales/<code>.json` and translate the values.
//! 2. Add the variant to [`Language`] and load its JSON in `table()`.
use std::collections::HashMap;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, Ordering};

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    #[default]
    En,
    Ru,
}

impl Language {
    pub const ALL: [Language; 2] = [Self::En, Self::Ru];

    pub fn label(self) -> &'static str {
        match self {
            Self::En => "English",
            Self::Ru => "Русский",
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::En => "en",
            Self::Ru => "ru",
        }
    }

    fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Ru,
            _ => Self::En,
        }
    }
}

static CURRENT: AtomicU8 = AtomicU8::new(0);
static RU_TABLE: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();

fn load_table(raw: &str) -> HashMap<&'static str, &'static str> {
    let parsed: HashMap<String, String> = serde_json::from_str(raw).expect("invalid locale JSON");
    parsed.into_iter().map(|(k, v)| (&*Box::leak(k.into_boxed_str()), &*Box::leak(v.into_boxed_str()))).collect()
}

fn ru_table() -> &'static HashMap<&'static str, &'static str> {
    RU_TABLE.get_or_init(|| load_table(include_str!("../locales/ru.json")))
}

/// Returns the active UI language.
#[inline]
pub fn current() -> Language {
    Language::from_u8(CURRENT.load(Ordering::Relaxed))
}

/// Updates the active UI language.
#[inline]
pub fn set(lang: Language) {
    let v = match lang {
        Language::En => 0,
        Language::Ru => 1,
    };
    CURRENT.store(v, Ordering::Relaxed);
}

#[inline]
pub fn is_ru() -> bool {
    current() == Language::Ru
}

/// Returns the translation of `en` for the active UI language, falling back
/// to `en` if a key is missing in the locale file.
#[inline]
pub fn tr(en: &'static str) -> &'static str {
    match current() {
        Language::En => en,
        Language::Ru => ru_table().get(en).copied().unwrap_or(en),
    }
}

/// Russian plural form selector: `one` (1, 21, ...), `few` (2..4, 22..24, ...),
/// `many` (0, 5..20, ...).
pub fn ru_plural(n: usize, one: &'static str, few: &'static str, many: &'static str) -> &'static str {
    let mod100 = n % 100;
    let mod10 = n % 10;
    if (11..=14).contains(&mod100) {
        many
    } else if mod10 == 1 {
        one
    } else if (2..=4).contains(&mod10) {
        few
    } else {
        many
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn language_serde_and_labels() {
        assert_eq!(Language::default(), Language::En);
        assert_eq!(serde_json::to_string(&Language::Ru).unwrap(), "\"ru\"");
        assert_eq!(serde_json::from_str::<Language>("\"en\"").unwrap(), Language::En);
        assert_eq!(serde_json::from_str::<Language>("\"ru\"").unwrap(), Language::Ru);
        assert_eq!(Language::En.label(), "English");
        assert_eq!(Language::Ru.label(), "Русский");
        assert_eq!(Language::En.code(), "en");
        assert_eq!(Language::Ru.code(), "ru");
    }

    #[test]
    fn russian_plural_forms() {
        let f = |n| ru_plural(n, "книга", "книги", "книг");
        assert_eq!(f(0), "книг");
        assert_eq!(f(1), "книга");
        assert_eq!(f(2), "книги");
        assert_eq!(f(4), "книги");
        assert_eq!(f(5), "книг");
        assert_eq!(f(11), "книг");
        assert_eq!(f(14), "книг");
        assert_eq!(f(21), "книга");
        assert_eq!(f(22), "книги");
        assert_eq!(f(25), "книг");
        assert_eq!(f(111), "книг");
    }

    #[test]
    fn ru_locale_json_loads_and_translates() {
        let map = ru_table();
        assert!(!map.is_empty());
        assert_eq!(map.get("Settings").copied(), Some("Настройки"));
    }
}
