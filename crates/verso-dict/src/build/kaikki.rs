//! Wiktextract JSONL (kaikki.org) into articles and `.syn` forms.
//!
//! One article per headword, its entries in source order, laid out by
//! [`article`](super::article). Entries whose senses are all "form of" or
//! "alternative form of" another headword become `.syn` forms of it rather
//! than articles, as do the inflected forms a lemma lists.
use super::{
    Dictionary, MAX_WORD,
    article::{Gloss, Part, render},
};
use anyhow::{Context, Result};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    io::BufRead,
};
use verso_wordforms::fold;

/// Examples shown per sense in a full pack; quotations are left out.
const MAX_EXAMPLES: usize = 2;

#[derive(Deserialize)]
struct Line {
    #[serde(default)]
    word: String,
    #[serde(default)]
    pos: String,
    #[serde(default)]
    lang_code: String,
    #[serde(default)]
    senses: Vec<Sense>,
    #[serde(default)]
    sounds: Vec<Sound>,
    #[serde(default)]
    etymology_text: String,
    #[serde(default)]
    forms: Vec<Form>,
}
#[derive(Deserialize)]
struct Sense {
    #[serde(default)]
    glosses: Vec<String>,
    #[serde(default)]
    raw_glosses: Vec<String>,
    #[serde(default)]
    examples: Vec<Example>,
    #[serde(default)]
    form_of: Vec<Target>,
    #[serde(default)]
    alt_of: Vec<Target>,
}
#[derive(Deserialize)]
struct Example {
    #[serde(default)]
    text: String,
    #[serde(default, rename = "type")]
    kind: String,
    english: Option<String>,
    translation: Option<String>,
}
#[derive(Deserialize)]
struct Target {
    #[serde(default)]
    word: String,
}
#[derive(Deserialize)]
struct Sound {
    ipa: Option<String>,
}
#[derive(Deserialize)]
struct Form {
    #[serde(default)]
    form: String,
    #[serde(default)]
    tags: Vec<String>,
}

/// What one pack keeps of the input.
pub struct Filter {
    /// Wiktextract `lang_code`; `None` keeps every language.
    pub lang: Option<String>,
    /// Drops examples and etymology.
    pub compact: bool,
}
#[derive(Default)]
struct Collector {
    articles: BTreeMap<String, Vec<Part>>,
    /// Form-of entries: the word, its targets, and the entry itself for when
    /// no target has an article.
    pointers: Vec<(String, Vec<String>, Part)>,
    synonyms: BTreeSet<(String, String)>,
}

/// Reads JSONL once into one dictionary per filter.
pub fn read(input: impl BufRead, filters: &[Filter]) -> Result<Vec<Dictionary>> {
    let mut collectors: Vec<Collector> = filters.iter().map(|_| Collector::default()).collect();
    // Raw dumps hold every language: skip a line before parsing it when no
    // wanted language code appears in it at all.
    let needles: Option<Vec<String>> = filters.iter().map(|f| f.lang.as_ref().map(|l| format!("\"{l}\""))).collect();
    for (number, line) in input.lines().enumerate() {
        let line = line.with_context(|| format!("reading line {}", number + 1))?;
        if line.trim().is_empty() || needles.as_ref().is_some_and(|n| !n.iter().any(|n| line.contains(n.as_str()))) {
            continue;
        }
        let entry: Line = serde_json::from_str(&line).with_context(|| format!("parsing line {}", number + 1))?;
        if entry.word.is_empty() || entry.word.len() > MAX_WORD || entry.word.contains('\0') {
            continue;
        }
        for (filter, collector) in filters.iter().zip(&mut collectors) {
            if filter.lang.as_ref().is_none_or(|l| *l == entry.lang_code) {
                collector.add(&entry, filter.compact);
            }
        }
    }
    Ok(collectors.into_iter().zip(filters).map(|(c, f)| c.finish(f.compact)).collect())
}

fn part(entry: &Line, compact: bool) -> Option<Part> {
    let senses: Vec<Gloss> = entry
        .senses
        .iter()
        .filter_map(|sense| {
            let gloss = sense.glosses.last()?.trim();
            if gloss.is_empty() {
                return None;
            }
            // `raw_glosses` keeps labels such as "(intransitive)".
            let text = sense.raw_glosses.last().map_or(gloss, |raw| raw.trim()).to_owned();
            let examples = if compact {
                Vec::new()
            } else {
                sense
                    .examples
                    .iter()
                    .filter(|e| e.kind != "quotation" && !e.text.trim().is_empty())
                    .take(MAX_EXAMPLES)
                    .map(|e| {
                        let translation = e.translation.as_ref().or(e.english.as_ref());
                        (e.text.trim().to_owned(), translation.map(|t| t.trim().to_owned()).filter(|t| !t.is_empty()))
                    })
                    .collect()
            };
            let parents = sense.glosses[..sense.glosses.len() - 1].iter().map(|g| g.trim().to_owned()).collect();
            Some(Gloss { parents, text, plain: gloss.to_owned(), examples, synonyms: Vec::new() })
        })
        .collect();
    if senses.is_empty() {
        return None;
    }
    Some(Part {
        pos: entry.pos.clone(),
        ipa: entry.sounds.iter().find_map(|s| s.ipa.clone()).filter(|i| !i.trim().is_empty()),
        note: None,
        senses,
        etymology: if compact { String::new() } else { entry.etymology_text.trim().to_owned() },
    })
}

/// Form tags that mark table scaffolding or other scripts, not forms a
/// reader meets in a book.
fn usable_form(tags: &[String]) -> bool {
    !tags.iter().any(|t| matches!(t.as_str(), "table-tags" | "inflection-template" | "class" | "romanization"))
}

impl Collector {
    fn add(&mut self, entry: &Line, compact: bool) {
        let Some(part) = part(entry, compact) else { return };
        let word = &entry.word;
        let folded = fold(word);
        for form in &entry.forms {
            let f = form.form.trim();
            let usable = !f.is_empty()
                && f != "-"
                && f.len() <= MAX_WORD
                && !f.contains('\0')
                && (word.contains(' ') || !f.contains(' '))
                && usable_form(&form.tags)
                && fold(f) != folded;
            if usable {
                self.synonyms.insert((f.to_owned(), word.clone()));
            }
        }
        let glossed: Vec<&Sense> =
            entry.senses.iter().filter(|s| s.glosses.iter().any(|g| !g.trim().is_empty())).collect();
        if glossed.iter().all(|s| !s.form_of.is_empty() || !s.alt_of.is_empty()) {
            let mut targets: Vec<String> = glossed
                .iter()
                .flat_map(|s| s.form_of.iter().chain(&s.alt_of))
                .map(|t| t.word.trim().to_owned())
                .filter(|t| !t.is_empty() && t != word)
                .collect();
            targets.dedup();
            if !targets.is_empty() {
                self.pointers.push((word.clone(), targets, part));
                return;
            }
        }
        self.articles.entry(word.clone()).or_default().push(part);
    }
    fn finish(mut self, compact: bool) -> Dictionary {
        for (word, targets, part) in std::mem::take(&mut self.pointers) {
            let mut found = false;
            for target in targets {
                if self.articles.contains_key(&target) {
                    self.synonyms.insert((word.clone(), target));
                    found = true;
                }
            }
            // Without the lemma, "past tense of X" is the best there is.
            if !found {
                self.articles.entry(word).or_default().push(part);
            }
        }
        let synonyms = self.synonyms.into_iter().filter(|(_, lemma)| self.articles.contains_key(lemma)).collect();
        let articles = self.articles.iter().map(|(word, parts)| (word.clone(), render(parts, compact))).collect();
        Dictionary { articles, synonyms }
    }
}
