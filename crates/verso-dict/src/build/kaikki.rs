//! Wiktextract JSONL (kaikki.org) into articles and `.syn` forms.
//!
//! One article per headword, its entries in source order:
//!
//! ```text
//! noun /ɹʌn/                       part of speech muted, IPA
//! 1. (intransitive) To move fast.  numbered senses, labels muted
//!     He ran home.                 examples muted and indented (full only)
//!     a. A subsense.               lettered, indented
//! Etymology: From Old English …    once per etymology, muted (full only)
//! ```
//!
//! The headword itself isn't repeated: the lookup card shows the index word
//! above each article. Entries whose senses are all "form of" or
//! "alternative form of" another headword become `.syn` forms of it rather
//! than articles, as do the inflected forms a lemma lists.
use super::Dictionary;
use anyhow::{Context, Result};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    io::BufRead,
};
use verso_wordforms::fold;

/// StarDict's headword limit.
const MAX_WORD: usize = 255;
/// Examples shown per sense in a full pack; quotations are left out.
const MAX_EXAMPLES: usize = 2;
/// Entries stop being added to an article past this many bytes, well under
/// the reader's 1 MiB definition limit.
const MAX_ARTICLE: usize = 256 * 1024;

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

/// One entry (a part of speech) as the article needs it.
struct Part {
    pos: String,
    ipa: Option<String>,
    senses: Vec<Gloss>,
    etymology: String,
}
struct Gloss {
    /// The glosses of the senses this one is under, outermost first.
    parents: Vec<String>,
    /// The gloss with its labels, such as `(intransitive) To move fast.`.
    text: String,
    /// The gloss alone, as its subsenses list it among their parents.
    plain: String,
    /// Example and its translation.
    examples: Vec<(String, Option<String>)>,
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
            Some(Gloss { parents, text, plain: gloss.to_owned(), examples })
        })
        .collect();
    if senses.is_empty() {
        return None;
    }
    Some(Part {
        pos: entry.pos.clone(),
        ipa: entry.sounds.iter().find_map(|s| s.ipa.clone()).filter(|i| !i.trim().is_empty()),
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

fn escape(text: &str, out: &mut String) {
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\n' | '\r' | '\t' => out.push(' '),
            c => out.push(c),
        }
    }
}
/// A gloss with its leading "(label)" muted.
fn gloss(text: &str, out: &mut String) {
    if text.starts_with('(') {
        let mut depth = 0;
        for (i, c) in text.char_indices() {
            match c {
                '(' => depth += 1,
                ')' => depth -= 1,
                _ => {}
            }
            if depth == 0 {
                out.push_str("<small>");
                escape(&text[..=i], out);
                out.push_str("</small>");
                escape(&text[i + 1..], out);
                return;
            }
        }
    }
    escape(text, out);
}
fn pos_name(pos: &str) -> &str {
    match pos {
        "adj" => "adjective",
        "adv" => "adverb",
        "name" => "proper noun",
        "prep" => "preposition",
        "postp" => "postposition",
        "conj" => "conjunction",
        "intj" => "interjection",
        "pron" => "pronoun",
        "num" => "numeral",
        "det" => "determiner",
        "abbrev" => "abbreviation",
        "art" => "article",
        "prep_phrase" => "prepositional phrase",
        other => other,
    }
}
fn letter(n: usize) -> String {
    if n <= 26 { char::from(b'a' + (n - 1) as u8).to_string() } else { n.to_string() }
}
fn examples(examples: &[(String, Option<String>)], out: &mut String) {
    for (text, translation) in examples {
        out.push_str("<blockquote><small><i>");
        escape(text, out);
        out.push_str("</i>");
        if let Some(translation) = translation {
            out.push_str(" — ");
            escape(translation, out);
        }
        out.push_str("</small></blockquote>");
    }
}
fn render(parts: &[Part], compact: bool) -> String {
    let mut out = String::new();
    for (i, part) in parts.iter().enumerate() {
        if out.len() > MAX_ARTICLE {
            break;
        }
        if i > 0 {
            out.push_str("<br>");
        }
        out.push_str("<p><small><i>");
        escape(pos_name(&part.pos), &mut out);
        out.push_str("</i></small>");
        if let Some(ipa) = &part.ipa {
            out.push(' ');
            escape(ipa, &mut out);
        }
        out.push_str("</p>");
        let (mut number, mut sub) = (0, 0);
        let mut parent: Option<&str> = None;
        for sense in &part.senses {
            let top = sense.parents.first().map(String::as_str);
            if let Some(top) = top
                && parent != Some(top)
            {
                // A subsense whose parent has no entry of its own.
                number += 1;
                sub = 0;
                parent = Some(top);
                out.push_str(&format!("<p><b>{number}.</b> "));
                gloss(top, &mut out);
                out.push_str("</p>");
            }
            if top.is_none() {
                number += 1;
                sub = 0;
                out.push_str(&format!("<p><b>{number}.</b> "));
                gloss(&sense.text, &mut out);
                out.push_str("</p>");
                examples(&sense.examples, &mut out);
                // Its subsenses repeat its plain gloss as their first parent.
                parent = Some(&sense.plain);
            } else {
                sub += 1;
                out.push_str(&format!("<blockquote><p><b>{}.</b> ", letter(sub)));
                gloss(&sense.text, &mut out);
                out.push_str("</p>");
                examples(&sense.examples, &mut out);
                out.push_str("</blockquote>");
            }
        }
        let last_of_etymology = parts.get(i + 1).is_none_or(|next| next.etymology != part.etymology);
        if !compact && !part.etymology.is_empty() && last_of_etymology {
            out.push_str("<br><p><small>Etymology: ");
            escape(&part.etymology, &mut out);
            out.push_str("</small></p>");
        }
    }
    out
}
