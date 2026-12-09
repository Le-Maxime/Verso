//! MDBG's CC-CEDICT (`cedict_1_0_ts_utf-8_mdbg.txt`) into articles and
//! `.syn` forms.
//!
//! Each line is `Traditional Simplified [pin1 yin1] /sense/sense/`; `#`
//! lines are comments. Numbered pinyin becomes tone marks (`lu:4`/`lv4` →
//! `lǜ`, tone 5 unmarked), in the reading and in the `[…]` references
//! inside senses. The article, laid out by [`article`](super::article), is
//! one paragraph per reading (pinyin, then numbered senses) in the source's
//! order, with lines of one reading and form joined.
//!
//! Every Simplified form gets an article of all its lines, each reading
//! noting its Traditional form when that differs. A Traditional form that
//! maps one to one onto a Simplified one (`中國` → `中国`) becomes a `.syn`
//! form of it. One whose Simplified form also stands for other Traditional
//! words (`髮` and `發` are both `发`), or that is itself a Simplified
//! headword, gets an article of its own lines instead, merged with that
//! headword's, so a reader of Traditional text sees only the words it can be.
use super::{
    Dictionary,
    article::{Gloss, Part, render},
    usable_word,
};
use anyhow::{Context, Result};
use std::collections::{BTreeMap, BTreeSet};
use std::io::BufRead;
use unicode_normalization::UnicodeNormalization;

/// One source line.
#[derive(Debug, PartialEq)]
pub struct Entry {
    pub traditional: String,
    pub simplified: String,
    /// Numbered, as the source writes it: `zhong1 guo2`.
    pub reading: String,
    pub senses: Vec<String>,
}

/// Reads the dictionary text: UTF-8 lines, CRLF or LF.
pub fn read(input: impl BufRead) -> Result<Dictionary> {
    let mut entries = Vec::new();
    for (number, line) in input.split(b'\n').enumerate() {
        let line = line.with_context(|| format!("reading line {}", number + 1))?;
        if let Some(entry) = parse(&String::from_utf8_lossy(&line)) {
            entries.push(entry);
        }
    }
    Ok(build(&entries))
}

/// One line as an entry; `None` for comments, blank and malformed lines.
pub fn parse(line: &str) -> Option<Entry> {
    let line = line.trim();
    if line.starts_with('#') {
        return None;
    }
    let (traditional, rest) = line.split_once(' ')?;
    let (simplified, rest) = rest.split_once(' ')?;
    let (reading, rest) = rest.strip_prefix('[')?.split_once(']')?;
    let senses: Vec<String> = rest
        .trim_start()
        .strip_prefix('/')?
        .split('/')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect();
    (usable_word(traditional) && usable_word(simplified) && !senses.is_empty()).then(|| Entry {
        traditional: traditional.to_owned(),
        simplified: simplified.to_owned(),
        reading: reading.trim().to_owned(),
        senses,
    })
}

fn build(entries: &[Entry]) -> Dictionary {
    // Distinct Traditional forms per Simplified one, and the other way round.
    let mut traditionals: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    let mut simplifieds: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for e in entries {
        traditionals.entry(&e.simplified).or_default().insert(&e.traditional);
        simplifieds.entry(&e.traditional).or_default().insert(&e.simplified);
    }
    let one_to_one = |e: &Entry| {
        !traditionals.contains_key(e.traditional.as_str())
            && simplifieds[e.traditional.as_str()].len() == 1
            && traditionals[e.simplified.as_str()].len() == 1
    };
    // Lines per headword, in the source's order.
    let mut headwords: BTreeMap<&str, Vec<&Entry>> = BTreeMap::new();
    let mut synonyms = BTreeSet::new();
    for e in entries {
        headwords.entry(&e.simplified).or_default().push(e);
        if e.traditional != e.simplified {
            if one_to_one(e) {
                synonyms.insert((e.traditional.clone(), e.simplified.clone()));
            } else {
                headwords.entry(&e.traditional).or_default().push(e);
            }
        }
    }
    let articles = headwords.into_iter().map(|(word, lines)| (word.to_owned(), article(word, &lines))).collect();
    Dictionary { articles, synonyms: synonyms.into_iter().collect() }
}

/// The article for `word`: a part per reading and form, noting the other
/// form where it differs from `word`.
fn article(word: &str, lines: &[&Entry]) -> String {
    let mut parts: Vec<Part> = Vec::new();
    for e in lines {
        let note = if e.simplified != word {
            Some(format!("Simplified {}", e.simplified))
        } else if e.traditional != word {
            Some(format!("Traditional {}", e.traditional))
        } else {
            None
        };
        let ipa = Some(pinyin(&e.reading));
        let index = match parts.iter().position(|p| p.ipa == ipa && p.note == note) {
            Some(i) => i,
            None => {
                parts.push(Part { pos: String::new(), ipa, note, senses: Vec::new(), etymology: String::new() });
                parts.len() - 1
            }
        };
        let senses = &mut parts[index].senses;
        for sense in &e.senses {
            let text = references(sense);
            if !senses.iter().any(|s| s.text == text) {
                senses.push(Gloss {
                    parents: Vec::new(),
                    plain: text.clone(),
                    text,
                    examples: Vec::new(),
                    synonyms: Vec::new(),
                });
            }
        }
    }
    render(&parts, false)
}

/// A sense with the numbered pinyin of its `字[zi4]` references marked.
fn references(sense: &str) -> String {
    let mut out = String::with_capacity(sense.len());
    let mut rest = sense;
    while let Some(open) = rest.find('[') {
        let Some(len) = rest[open..].find(']') else { break };
        out.push_str(&rest[..=open]);
        out.push_str(&pinyin(&rest[open + 1..open + len]));
        out.push(']');
        rest = &rest[open + len + 1..];
    }
    out.push_str(rest);
    out
}

/// Numbered pinyin with tone marks: `zhong1 guo2` → `zhōng guó`. Tokens
/// that aren't syllables (`·`, `,`, Latin letters) pass through.
pub fn pinyin(numbered: &str) -> String {
    numbered.split(' ').map(syllable).collect::<Vec<_>>().join(" ")
}

fn syllable(token: &str) -> String {
    let letters = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphabetic() || b == b':');
    let umlaut = |s: &str| s.replace("u:", "ü").replace("U:", "Ü");
    let (body, tone) = match token.as_bytes().last() {
        Some(&d @ b'1'..=b'5') if letters(&token[..token.len() - 1]) => (&token[..token.len() - 1], d - b'0'),
        _ if letters(token) => return umlaut(token),
        _ => return token.to_owned(),
    };
    // `v` stands for `ü` only in a syllable: a bare `V` is the letter.
    let body = umlaut(body).replace('v', "ü").replace('V', "Ü");
    let mark = match tone {
        1 => '\u{304}',
        2 => '\u{301}',
        3 => '\u{30C}',
        4 => '\u{300}',
        _ => return body,
    };
    let lower: Vec<char> = body.chars().map(|c| c.to_lowercase().next().unwrap_or(c)).collect();
    // `a` or `e` takes the mark, then the `o` of `ou`, then the last
    // vowel; `m` and `n` in syllables without one (`ng2`, `m4`).
    let at = lower
        .iter()
        .position(|&c| c == 'a' || c == 'e')
        .or_else(|| lower.windows(2).position(|w| w == ['o', 'u']))
        .or_else(|| lower.iter().rposition(|c| matches!(c, 'i' | 'o' | 'u' | 'ü')))
        .or_else(|| lower.iter().position(|c| matches!(c, 'm' | 'n')));
    let Some(at) = at else { return body };
    let mut out = String::with_capacity(body.len() + 2);
    for (i, c) in body.chars().enumerate() {
        out.push(c);
        if i == at {
            out.push(mark);
        }
    }
    out.nfc().collect()
}
