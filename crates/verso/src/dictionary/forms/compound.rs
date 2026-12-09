//! Compound splitting for languages that write compounds as one word
//! (German, Dutch, the Scandinavian languages, Afrikaans, Finnish): an
//! unlisted *Lebensversicherung* splits into *Leben* + *Versicherung* when
//! the dictionary has both parts. It runs only after the exact word and its
//! base forms miss in every dictionary, and only for these languages:
//! elsewhere splits are mostly nonsense (*carpet* → *car* + *pet*).
//!
//! The head (right part) is tried longest first, as written and then through
//! the language's already-loaded analyzer, so an inflected head
//! (*-versicherungen*) still resolves. The modifier (left part) is tried
//! bare, then without a linking element, and never as an inseparable
//! prefix ([`PREFIXES`]). Every index lookup counts against [`MAX_PROBES`],
//! so a word that doesn't split stays cheap.
use super::Candidates;
use anyhow::Result;
use std::{cell::Cell, collections::HashSet};

/// Languages whose compounds are written as one word.
const LANGUAGES: &[&str] = &["de", "nl", "sv", "da", "no", "nb", "nn", "is", "fi", "af"];
/// Shorter words are rarely unlisted compounds.
const MIN_WORD: usize = 6;
/// Characters in each part, after removing a linking element.
const MIN_PART: usize = 3;
/// Inseparable prefixes that are also words, so they can't be the modifier:
/// Dutch *verkocht* isn't *ver* + *kocht*, nor Swedish *förklarade* *för* +
/// *klarade*. Two-letter ones (*be-*, *ge-*, *er-*) are already shorter than
/// [`MIN_PART`]. Why here and not in the analyzer: most readers have none
/// loaded, so splitting can't rely on one to reject these.
const PREFIXES: &[(&str, &[&str])] = &[
    ("de", &["ver", "zer", "ent", "emp", "miss"]),
    ("nl", &["ver", "her", "ont"]),
    ("af", &["ver", "her", "ont"]),
    ("sv", &["för", "miss"]),
    ("da", &["for", "mis"]),
    ("no", &["for", "mis"]),
    ("nb", &["for", "mis"]),
    ("nn", &["for", "mis"]),
];
/// Linking elements between the parts, in the order they're tried: none
/// first, then shorter ones.
const LINKS: &[&str] = &["", "s", "n", "e", "es", "en", "er"];
/// Index lookups per word; the analyzer isn't asked after the last. Why: a
/// miss probes every split point, and a long word has many. Measured on a
/// PW6 with 21 dictionaries installed, 40 probes cost up to 18 ms in one
/// large dictionary and 119 ms for a cold whole miss (14 ms warm at 16);
/// 16 keeps a cold miss under 90 ms while still covering every split of a
/// word up to about 22 letters (later splits have the shortest heads and
/// are tried last).
pub(crate) const MAX_PROBES: usize = 16;

/// The first of `languages` that writes compounds as one word.
pub(in crate::dictionary) fn language(languages: &[String]) -> Option<&str> {
    languages.iter().map(String::as_str).find(|l| LANGUAGES.contains(l))
}

/// The modifier's and the head's records, left to right, or `None` when no
/// split has both parts in the dictionary within the probe cap. `language`
/// is one of [`LANGUAGES`]; `find` looks a word up in the index; `lemmas`
/// gives the head's base-form candidates from an analyzer that is already
/// loaded.
pub(in crate::dictionary) fn split<R>(
    word: &str,
    language: &str,
    find: &mut impl FnMut(&str) -> Result<Vec<R>>,
    lemmas: &mut impl FnMut(&str) -> Option<Candidates>,
) -> Result<Option<(Vec<R>, Vec<R>)>> {
    let starts: Vec<usize> = word.char_indices().map(|(i, _)| i).collect();
    if starts.len() < MIN_WORD || !word.chars().all(char::is_alphabetic) {
        return Ok(None);
    }
    let prefixes = PREFIXES.iter().find(|(l, _)| *l == language).map_or(&[][..], |(_, p)| p);
    let probes = Cell::new(0);
    let mut probe = |text: &str| -> Result<Option<Vec<R>>> {
        if probes.get() == MAX_PROBES {
            return Ok(None);
        }
        probes.set(probes.get() + 1);
        let found = find(text)?;
        Ok((!found.is_empty()).then_some(found))
    };
    // Modifiers already found missing, as two split points can strip to the
    // same one (`Hunde` − `e`, `Hunden` − `en`).
    let mut missing = HashSet::new();
    // Longest head first: the head starts as early as the modifier allows.
    for &at in &starts[MIN_PART..=starts.len() - MIN_PART] {
        // Here, not after the modifiers, which a missing head skips: the
        // analyzer would still run for every split point left.
        if probes.get() == MAX_PROBES {
            break;
        }
        let (modifier, head) = word.split_at(at);
        let head_records = match probe(head)? {
            Some(found) => Some(found),
            // Capitalized, so Hunspell knows a German noun written inside a word.
            None => match lemmas(&capitalized(head)) {
                Some(candidates) => {
                    let mut found = None;
                    for lemma in candidates.exceptions.iter().chain(&candidates.rules) {
                        found = probe(lemma)?;
                        if found.is_some() {
                            break;
                        }
                    }
                    found
                }
                None => None,
            },
        };
        let Some(head_records) = head_records else { continue };
        for link in LINKS {
            let Some(left) = modifier.strip_suffix(link) else { continue };
            if left.chars().count() < MIN_PART
                || missing.contains(left)
                || prefixes.iter().any(|p| left.to_lowercase() == *p)
            {
                continue;
            }
            match probe(left)? {
                Some(left_records) => return Ok(Some((left_records, head_records))),
                None => {
                    missing.insert(left);
                }
            }
        }
    }
    Ok(None)
}

fn capitalized(word: &str) -> String {
    let mut chars = word.chars();
    chars.next().map_or_else(String::new, |first| first.to_uppercase().chain(chars).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// Splits German `word` against `headwords` (lowercase), giving the
    /// parts found and how many index lookups it took.
    fn split_with(
        word: &str,
        headwords: &[&str],
        lemmas: &mut impl FnMut(&str) -> Option<Candidates>,
    ) -> (Option<(String, String)>, usize) {
        split_in("de", word, headwords, lemmas)
    }
    fn split_in(
        language: &str,
        word: &str,
        headwords: &[&str],
        lemmas: &mut impl FnMut(&str) -> Option<Candidates>,
    ) -> (Option<(String, String)>, usize) {
        let probes = RefCell::new(0);
        let mut find = |text: &str| {
            *probes.borrow_mut() += 1;
            let text = text.to_lowercase();
            Ok(if headwords.contains(&text.as_str()) { vec![text] } else { vec![] })
        };
        let parts = split(word, language, &mut find, lemmas).unwrap().map(|(l, r)| (l.concat(), r.concat()));
        (parts, probes.into_inner())
    }
    fn no_lemmas(_: &str) -> Option<Candidates> {
        None
    }
    fn parts(word: &str, headwords: &[&str]) -> Option<(String, String)> {
        split_with(word, headwords, &mut no_lemmas).0
    }
    fn pair(left: &str, right: &str) -> Option<(String, String)> {
        Some((left.into(), right.into()))
    }

    #[test]
    fn splits_strip_linking_elements_from_the_modifier() {
        let headwords = &[
            "haus",
            "tür",
            "leben",
            "versicherung",
            "tag",
            "licht",
            "sonne",
            "schein",
            "frau",
            "arzt",
            "hund",
            "hütte",
            "kind",
            "buch",
        ];
        for (word, left, right) in [
            ("Haustür", "haus", "tür"),
            ("Lebensversicherung", "leben", "versicherung"),
            ("Tageslicht", "tag", "licht"),
            ("Sonnenschein", "sonne", "schein"),
            ("Frauenarzt", "frau", "arzt"),
            ("Hundehütte", "hund", "hütte"),
            ("Kinderbuch", "kind", "buch"),
        ] {
            assert_eq!(parts(word, headwords), pair(left, right), "{word}");
        }
        // Both parts must be words, each at least three letters.
        for word in ["Haustürx", "Xyzhaustür", "Hautür", "Haus-tür", "Haus tür", "Hausü"] {
            assert_eq!(parts(word, headwords), None, "{word}");
        }
        // An inseparable prefix isn't a modifier, even where it's also a word,
        // with or without a linking element; only its own language rejects it.
        let headwords =
            &["ver", "vers", "kocht", "maß", "för", "klarade", "for", "klarede", "zer", "fall", "miss", "brauch"];
        for (language, word, found) in [
            ("nl", "verkocht", None),
            ("de", "Verkocht", None),
            ("de", "Zerfall", None),
            ("de", "Missbrauch", None),
            ("sv", "förklarade", None),
            ("da", "forklarede", None),
            ("nb", "forklarade", None),
            ("de", "Versmaß", pair("vers", "maß")),
            ("fi", "verkocht", pair("ver", "kocht")),
            ("de", "förklarade", pair("för", "klarade")),
        ] {
            assert_eq!(split_in(language, word, headwords, &mut no_lemmas).0, found, "{language} {word}");
        }
    }

    #[test]
    fn inflected_heads_resolve_through_the_loaded_analyzer() {
        let mut asked = Vec::new();
        let mut lemmas = |head: &str| {
            asked.push(head.to_owned());
            (head == "Versicherungen").then(|| Candidates {
                possessive: None,
                exceptions: vec!["Versicherung".into()],
                rules: vec![],
            })
        };
        let (found, _) = split_with("Lebensversicherungen", &["leben", "versicherung"], &mut lemmas);
        assert_eq!(found, pair("leben", "versicherung"));
        // The head is capitalized for the analyzer, as German nouns are.
        assert!(asked.contains(&"Versicherungen".to_owned()), "{asked:?}");
    }

    #[test]
    fn the_longest_head_wins() {
        let headwords = &["tisch", "tennis", "tischtennis", "ball", "tennisball"];
        assert_eq!(parts("Tischtennisball", headwords), pair("tisch", "tennisball"));
    }

    #[test]
    fn misses_stay_within_the_probe_cap() {
        // Every head has two lemmas to try too, so lookups would far exceed
        // the cap; the analyzer stops with them.
        let mut asked = 0;
        let mut lemmas = |head: &str| {
            asked += 1;
            Some(Candidates {
                possessive: None,
                exceptions: vec![format!("{head}a"), format!("{head}b")],
                rules: vec![],
            })
        };
        let word = "Donaudampfschifffahrtsgesellschaftskapitän";
        let (found, probes) = split_with(word, &["kapitän"], &mut lemmas);
        assert_eq!((found, probes), (None, MAX_PROBES));
        assert_eq!(asked, MAX_PROBES.div_ceil(3), "three lookups per split point");
        // A short miss takes far fewer.
        assert!(split_with("Wortwahl", &[], &mut no_lemmas).1 < 10);
        assert_eq!(split_with("Hauses", &["haus"], &mut no_lemmas), (None, 1), "too short for two parts and a link");
        assert_eq!(split_with("Haus", &["haus"], &mut no_lemmas).1, 0, "too short to split");
    }
}
