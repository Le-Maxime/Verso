//! Open English WordNet (WN-LMF XML) into articles and `.syn` forms.
//!
//! One article per written form, laid out by [`article`](super::article):
//! its parts of speech in WordNet's order (noun, verb, adjective, adverb),
//! each with its pronunciations and its senses in the source's order (most
//! frequent first). A sense is its synset's definition, the synset's other
//! words as synonyms, and its examples. The irregular forms an entry lists
//! (`<Form>`) become `.syn` forms of it; regular inflections are left to
//! the app's word forms.
use super::{
    Dictionary,
    article::{Gloss, Part, render},
    usable_word,
};
use anyhow::{Context, Result};
use quick_xml::{
    XmlVersion,
    escape::resolve_predefined_entity,
    events::{BytesStart, Event},
};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    io::BufRead,
};
use verso_wordforms::fold;

/// Examples shown per sense.
const MAX_EXAMPLES: usize = 3;
/// Pronunciations shown per part of speech (OEWN gives GB and US ones).
const MAX_PRONUNCIATIONS: usize = 2;

#[derive(Default)]
struct Entry {
    lemma: String,
    pos: String,
    pronunciations: Vec<String>,
    forms: Vec<String>,
    synsets: Vec<String>,
}
#[derive(Default)]
struct Synset {
    definitions: Vec<String>,
    examples: Vec<String>,
    /// Entry ids, in the source's order.
    members: Vec<String>,
}
/// Which text element is being read.
#[derive(Clone, Copy, PartialEq)]
enum Capture {
    None,
    Pronunciation,
    Definition,
    Example,
}

fn attr(e: &BytesStart, name: &str) -> Result<Option<String>> {
    match e.try_get_attribute(name)? {
        Some(a) => Ok(Some(a.normalized_value(XmlVersion::Explicit1_0)?.trim().to_owned())),
        None => Ok(None),
    }
}
/// WordNet's order of parts of speech; satellite adjectives (`s`) are
/// adjectives.
fn pos_rank(pos: &str) -> (u8, &'static str) {
    match pos {
        "n" => (0, "noun"),
        "v" => (1, "verb"),
        "a" | "s" => (2, "adjective"),
        "r" => (3, "adverb"),
        "c" => (4, "conjunction"),
        "p" => (5, "adposition"),
        _ => (6, "other"),
    }
}

/// Reads a WN-LMF lexicon.
pub fn read(input: impl BufRead) -> Result<Dictionary> {
    let mut reader = quick_xml::Reader::from_reader(input);
    let mut buf = Vec::new();
    let mut entries: Vec<(String, Entry)> = Vec::new();
    let mut synsets: HashMap<String, Synset> = HashMap::new();
    let mut entry: Option<(String, Entry)> = None;
    let mut synset: Option<(String, Synset)> = None;
    let (mut capture, mut text) = (Capture::None, String::new());
    loop {
        let position = reader.buffer_position();
        let event = reader.read_event_into(&mut buf).with_context(|| format!("invalid XML near byte {position}"))?;
        match event {
            Event::Start(ref e) | Event::Empty(ref e) => {
                let start = matches!(event, Event::Start(_));
                match e.local_name().as_ref() {
                    b"LexicalEntry" => entry = Some((attr(e, "id")?.unwrap_or_default(), Entry::default())),
                    b"Lemma" => {
                        if let Some((_, entry)) = &mut entry {
                            entry.lemma = attr(e, "writtenForm")?.unwrap_or_default();
                            entry.pos = attr(e, "partOfSpeech")?.unwrap_or_default();
                        }
                    }
                    b"Form" => {
                        if let (Some((_, entry)), Some(form)) = (&mut entry, attr(e, "writtenForm")?) {
                            entry.forms.push(form);
                        }
                    }
                    b"Sense" => {
                        if let (Some((_, entry)), Some(id)) = (&mut entry, attr(e, "synset")?) {
                            entry.synsets.push(id);
                        }
                    }
                    b"Synset" => {
                        let members = attr(e, "members")?.unwrap_or_default();
                        let members = members.split_whitespace().map(str::to_owned).collect();
                        synset = Some((attr(e, "id")?.unwrap_or_default(), Synset { members, ..Synset::default() }));
                    }
                    b"Pronunciation" if start => capture = Capture::Pronunciation,
                    b"Definition" if start => capture = Capture::Definition,
                    b"Example" if start => capture = Capture::Example,
                    _ => {}
                }
            }
            Event::Text(ref e) if capture != Capture::None => text.push_str(&e.decode()?),
            Event::CData(ref e) if capture != Capture::None => text.push_str(&e.decode()?),
            Event::GeneralRef(ref e) if capture != Capture::None => {
                if let Some(c) = e.resolve_char_ref()? {
                    text.push(c);
                } else if let Some(s) = resolve_predefined_entity(&e.decode()?) {
                    text.push_str(s);
                }
            }
            Event::End(ref e) => match e.local_name().as_ref() {
                b"LexicalEntry" => entries.extend(entry.take()),
                b"Synset" => {
                    if let Some((id, s)) = synset.take() {
                        synsets.insert(id, s);
                    }
                }
                b"Pronunciation" | b"Definition" | b"Example" => {
                    let value = std::mem::take(&mut text).split_whitespace().collect::<Vec<_>>().join(" ");
                    match (std::mem::replace(&mut capture, Capture::None), &mut entry, &mut synset) {
                        _ if value.is_empty() => {}
                        (Capture::Pronunciation, Some((_, entry)), _) => entry.pronunciations.push(value),
                        (Capture::Definition, _, Some((_, synset))) => synset.definitions.push(value),
                        (Capture::Example, _, Some((_, synset))) => synset.examples.push(value),
                        _ => {}
                    }
                }
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    Ok(assemble(entries, &synsets))
}

fn assemble(entries: Vec<(String, Entry)>, synsets: &HashMap<String, Synset>) -> Dictionary {
    let lemmas: HashMap<&str, &str> = entries.iter().map(|(id, e)| (id.as_str(), e.lemma.as_str())).collect();
    let mut by_word: BTreeMap<&str, Vec<&Entry>> = BTreeMap::new();
    let mut synonyms = BTreeSet::new();
    for (_, entry) in &entries {
        if !usable_word(&entry.lemma) {
            continue;
        }
        by_word.entry(&entry.lemma).or_default().push(entry);
        let folded = fold(&entry.lemma);
        for form in &entry.forms {
            if usable_word(form) && fold(form) != folded {
                synonyms.insert((form.clone(), entry.lemma.clone()));
            }
        }
    }
    let mut articles = Vec::with_capacity(by_word.len());
    for (word, mut parts) in by_word {
        // Stable: entries of one part of speech keep the source's order.
        parts.sort_by_key(|e| pos_rank(&e.pos).0);
        let parts: Vec<Part> = parts.into_iter().filter_map(|e| part(e, synsets, &lemmas)).collect();
        if !parts.is_empty() {
            articles.push((word.to_owned(), render(&parts, false)));
        }
    }
    let words: BTreeSet<&str> = articles.iter().map(|(w, _)| w.as_str()).collect();
    let synonyms = synonyms.into_iter().filter(|(_, lemma)| words.contains(lemma.as_str())).collect();
    Dictionary { articles, synonyms }
}

fn part(entry: &Entry, synsets: &HashMap<String, Synset>, lemmas: &HashMap<&str, &str>) -> Option<Part> {
    let senses: Vec<Gloss> = entry
        .synsets
        .iter()
        .filter_map(|id| synsets.get(id))
        .filter(|s| !s.definitions.is_empty())
        .map(|s| {
            let text = s.definitions.join("; ");
            let mut others: Vec<String> = Vec::new();
            for member in &s.members {
                if let Some(&lemma) = lemmas.get(member.as_str())
                    && lemma != entry.lemma
                    && !others.iter().any(|o| o == lemma)
                {
                    others.push(lemma.to_owned());
                }
            }
            let examples = s.examples.iter().take(MAX_EXAMPLES).map(|e| (e.clone(), None)).collect();
            Gloss { parents: Vec::new(), plain: text.clone(), text, examples, synonyms: others }
        })
        .collect();
    if senses.is_empty() {
        return None;
    }
    let mut ipa: Vec<String> = Vec::new();
    for p in &entry.pronunciations {
        let p = format!("/{}/", p.trim_matches('/'));
        if !ipa.contains(&p) && ipa.len() < MAX_PRONUNCIATIONS {
            ipa.push(p);
        }
    }
    Some(Part {
        pos: pos_rank(&entry.pos).1.to_owned(),
        ipa: (!ipa.is_empty()).then(|| ipa.join(", ")),
        note: None,
        senses,
        etymology: String::new(),
    })
}
