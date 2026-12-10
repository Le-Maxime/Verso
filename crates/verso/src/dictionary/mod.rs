//! Offline StarDict. Source files are read only; rebuildable search data lives
//! beside app state. Only the worker opens dictionaries.
mod dictzip;
mod discovery;
pub mod downloads;
mod entities;
mod forms;
pub mod languages;
mod markup;
mod model;
pub mod sets;
mod text;
pub mod worker;
pub(crate) use text::entities;

use anyhow::{Context, Result, ensure};
use dictzip::Definitions;
pub use discovery::{Catalog, Source, SourceStatus, discover_catalog, discover_with_downloads};
pub use forms::{WordFormsSource, WordFormsStatus};
#[cfg(test)]
pub(crate) use forms::{install_hunspell_fixture, write_hunspell, write_pack};
pub use model::{Block, BlockKind, Entry, Notice, Span, Style};
use verso_dict::Index;
pub(crate) use verso_dict::{Info, basename, companion, is_gzip, remove_cache, sibling};

/// Simple HTML, such as a book's footnote, as text blocks, read with the
/// same forgiving tag reader as dictionary definitions.
pub fn html_blocks(source: &str) -> Vec<Block> {
    let mut blocks = markup::parse_field(source, b'h', &mut false);
    markup::normalize(&mut blocks);
    blocks
}
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Preference {
    pub id: String,
    pub disabled: bool,
}
#[derive(Clone, Debug)]
pub struct Dictionary {
    pub id: String,
    pub name: String,
    pub path: PathBuf,
    /// The `.ifo` path below its source root, for telling copies apart.
    pub relative: PathBuf,
    /// Index into `Catalog::sources` of the source that listed it.
    pub source: usize,
    /// Headword count from `.ifo` (`wordcount`), when readable.
    pub word_count: Option<u32>,
    pub error: Option<String>,
    pub disabled: bool,
}
/// A bounded UTF-8 file, such as dictionary preferences.
fn bounded_read(path: &Path, limit: usize) -> Result<String> {
    use std::io::Read;
    let mut data = Vec::new();
    fs::File::open(path)?.take(limit as u64 + 1).read_to_end(&mut data)?;
    ensure!(data.len() <= limit, "File is too large");
    Ok(String::from_utf8(data)?)
}
#[cfg(test)]
fn discover(root: &Path, preferences: &[Preference]) -> Result<Vec<Dictionary>> {
    Ok(discover_catalog(root, &[], preferences, &|| true)?.dictionaries)
}
/// The preferences after a change: listed dictionaries in their current order,
/// then preferences of dictionaries that are not listed now (a missing or
/// removed folder), so re-adding the location restores them.
#[cfg(test)]
pub fn merged_preferences(dictionaries: &[Dictionary], previous: Vec<Preference>) -> Vec<Preference> {
    let mut merged: Vec<_> =
        dictionaries.iter().map(|d| Preference { id: d.id.clone(), disabled: d.disabled }).collect();
    merged.extend(previous.into_iter().filter(|p| !dictionaries.iter().any(|d| d.id == p.id)));
    merged
}

/// Entries collected by a base-form lookup and the base forms that added any.
#[derive(Default)]
struct FormHits {
    entries: Vec<(String, u64, u32)>,
    forms: usize,
}

/// The units around a long-pressed word, for finding a dictionary match
/// longer than the word: a [`crate::document::LookupContext`] without
/// positions. Words are joined by spaces in `text`, the grapheme clusters
/// of scripts written without spaces directly.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ContextWindow {
    pub text: String,
    /// Each unit's bytes in `text`, in reading order.
    pub units: Vec<std::ops::Range<usize>>,
    /// The selected unit's index.
    pub anchor: usize,
}
impl From<&crate::document::LookupContext> for ContextWindow {
    fn from(context: &crate::document::LookupContext) -> Self {
        let units = context.units.iter().map(|u| u.span.clone()).collect();
        Self { text: context.text.clone(), units, anchor: context.anchor }
    }
}
impl ContextWindow {
    /// Units this long, at most, make a match: eight clusters, or four words.
    const MAX_CLUSTERS: usize = 8;
    const MAX_WORDS: usize = 4;
    /// How many units before the selected one a match may start.
    const BEFORE: usize = 2;
    /// The text of units `first..end`, with what lies between them.
    fn text(&self, units: std::ops::Range<usize>) -> Option<&str> {
        let first = self.units.get(units.start)?;
        let last = self.units.get(units.end.checked_sub(1)?)?;
        self.text.get(first.start..last.end)
    }
    /// The selected unit's text.
    pub(crate) fn selected(&self) -> Option<&str> {
        self.text(self.anchor..self.anchor + 1)
    }
    /// Whether units are words with spaces between them, rather than clusters.
    fn spaced(&self) -> bool {
        self.units.windows(2).any(|w| w[0].end < w[1].start)
    }
    /// The spans of two or more units to try before the selected unit alone,
    /// best first, with their text. Unspaced scripts, and Vietnamese
    /// (`syllables`) whose words are spaced syllables, try every span
    /// covering the selected unit that starts at most two units before it:
    /// longest first, and of equal ones the one starting at it first, then
    /// the nearest. Other spaced languages try phrases starting at the
    /// selected word, longest first (*in spite of*, then *in spite*).
    fn spans(&self, syllables: bool) -> Vec<(std::ops::Range<usize>, &str)> {
        let (anchor, count) = (self.anchor, self.units.len());
        let mut spans = Vec::new();
        if !self.spaced() || syllables {
            let longest = if self.spaced() { Self::MAX_WORDS } else { Self::MAX_CLUSTERS };
            for len in (2..=longest).rev() {
                for start in (anchor.saturating_sub(Self::BEFORE)..=anchor).rev() {
                    if start + len > anchor && start + len <= count {
                        spans.push(start..start + len);
                    }
                }
            }
        } else {
            spans.extend(
                (2..=Self::MAX_WORDS).rev().filter(|len| anchor + len <= count).map(|len| anchor..anchor + len),
            );
        }
        spans
            .into_iter()
            .filter_map(|span| Some((span.clone(), self.text(span)?)))
            .filter(|(_, text)| verso_dict::query_fits(text))
            .collect()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hits {
    pub records: Vec<(String, u64, u32)>,
    /// How many base forms or compound parts the records cover; `None` for
    /// the exact word.
    pub forms: Option<usize>,
    /// The records are the parts of a compound word, modifier first.
    pub parts: bool,
}

/// The definitions file of the dictionary whose `.ifo` or `.ifo.gz` is `path`.
fn open_definitions(path: &Path) -> Result<Definitions> {
    let base = basename(path).context("Not a StarDict .ifo or .ifo.gz file")?;
    let (data_path, compressed) = companion(&base, "dict", "dict.dz")?;
    Definitions::open(&data_path, compressed)
}

/// What a search needs from one dictionary: its validated index cache and
/// field types. It holds one file handle and no word list, and never opens
/// the definitions file except to build a missing index.
pub struct Probe {
    index: Index,
    types: String,
}
impl Probe {
    fn open_progress(path: &Path, cache: &Path, current: &impl Fn() -> bool, preparing: &impl Fn()) -> Result<Self> {
        let info = Info::read(path)?;
        let index = Index::open(path, cache, &info, || Ok(open_definitions(path)?.len), current, preparing)?;
        Ok(Self { index, types: info.types })
    }
    fn find(&mut self, query: &str, current: &impl Fn() -> bool) -> Result<Hits> {
        let mut records = self.index.find(query, current)?;
        let mut seen = std::collections::HashSet::new();
        records.retain(|(_, offset, size)| seen.insert((*offset, *size)));
        Ok(Hits { records, forms: None, parts: false })
    }
    /// The first of `spans` (`ContextWindow::spans`) this dictionary has: its
    /// index in `spans` and its hits.
    fn find_span(
        &mut self,
        spans: &[(std::ops::Range<usize>, &str)],
        current: &impl Fn() -> bool,
    ) -> Result<Option<(usize, Hits)>> {
        for (i, (_, text)) in spans.iter().enumerate() {
            ensure!(current(), "Lookup cancelled");
            let hits = self.find(text, current)?;
            if !hits.records.is_empty() {
                return Ok(Some((i, hits)));
            }
        }
        Ok(None)
    }
    fn displayable(&self) -> bool {
        self.types.is_empty() || self.types.bytes().any(|k| matches!(k, b'm' | b't' | b'y' | b'h' | b'x' | b'g'))
    }
    fn find_forms(&mut self, forms: &forms::Candidates, current: &impl Fn() -> bool) -> Result<Hits> {
        const MAX_FORMS: usize = 3;
        let mut hits = FormHits::default();
        'search: {
            // An intact possessive is sufficient.
            if let Some(word) = &forms.possessive
                && self.add_form(&mut hits, word, current)?
            {
                break 'search;
            }
            for word in &forms.exceptions {
                self.add_form(&mut hits, word, current)?;
                if hits.forms == MAX_FORMS {
                    break 'search;
                }
            }
            // Only the first rule with an entry counts.
            for word in &forms.rules {
                if self.add_form(&mut hits, word, current)? {
                    break;
                }
            }
        }
        ensure!(current(), "Lookup cancelled");
        Ok(Hits { records: hits.entries, forms: Some(hits.forms), parts: false })
    }
    /// The entries for the parts of a compound `word` (`forms::compound`),
    /// modifier first, or none when it doesn't split. `language` is the
    /// compound language; `lemmas` gives the head's base forms from an
    /// analyzer that is already loaded.
    fn find_parts(
        &mut self,
        word: &str,
        language: &str,
        lemmas: &mut impl FnMut(&str) -> Option<forms::Candidates>,
        current: &impl Fn() -> bool,
    ) -> Result<Hits> {
        let index = &mut self.index;
        let mut find = |text: &str| {
            ensure!(current(), "Lookup cancelled");
            index.find(text, current)
        };
        let Some((modifier, head)) = forms::compound::split(word, language, &mut find, lemmas)? else {
            return Ok(Hits { records: Vec::new(), forms: None, parts: false });
        };
        let mut records: Vec<(String, u64, u32)> = Vec::new();
        for entry in modifier.into_iter().chain(head) {
            if !records.iter().any(|(_, offset, size)| *offset == entry.1 && *size == entry.2) {
                records.push(entry);
            }
        }
        Ok(Hits { records, forms: Some(2), parts: true })
    }
    /// Adds the entries for `word` that aren't shown yet; `true` if the
    /// dictionary has the word, even when every entry was already shown.
    fn add_form(&mut self, hits: &mut FormHits, word: &str, current: &impl Fn() -> bool) -> Result<bool> {
        ensure!(current(), "Lookup cancelled");
        let found = self.index.find(word, current)?;
        let hit = !found.is_empty();
        let shown = hits.entries.len();
        for entry in found {
            // A repeated lemma or a synonym sharing a definition span adds nothing.
            if !hits.entries.iter().any(|(_, offset, size)| *offset == entry.1 && *size == entry.2) {
                hits.entries.push(entry);
            }
        }
        hits.forms += usize::from(hits.entries.len() > shown);
        Ok(hit)
    }
    /// Reads and formats `entries` from this dictionary's `definitions`.
    fn render(&self, definitions: &mut Definitions, entries: Vec<(String, u64, u32)>) -> Result<Vec<Entry>> {
        const LIMIT: usize = 1024 * 1024;
        /// Room kept for the omission notice, worded later in any language.
        const NOTICE: usize = 64;
        let mut output = Vec::new();
        let mut bytes = 0;
        let mut shown = 0;
        let mut omitted = false;
        for (word, offset, size) in entries {
            let data = definitions.read(offset, size)?;
            let mut blocks = text::definition(&data, &self.types)?;
            // Reserve room for a notice so the combined block text, including
            // that notice, never exceeds the cap. Clip on a character boundary.
            let mut keep = blocks.len();
            for (i, block) in blocks.iter_mut().enumerate() {
                if shown == text::MAX_BLOCKS {
                    omitted = true;
                    keep = i;
                    break;
                }
                shown += 1;
                let available = (LIMIT - NOTICE).saturating_sub(bytes);
                if block.text.len() > available {
                    block.truncate(available);
                    omitted = true;
                    keep = i + 1;
                }
                bytes += block.text.len();
                if omitted {
                    break;
                }
            }
            blocks.truncate(keep);
            blocks.retain(|b| !matches!(b.kind, BlockKind::Text | BlockKind::Heading) || !b.text.is_empty());
            while omitted && blocks.last().is_some_and(|b| b.kind == BlockKind::Gap) {
                blocks.pop();
            }
            output.push(Entry { headword: word, blocks });
            if omitted {
                break;
            }
        }
        if omitted {
            output.last_mut().unwrap().blocks.push(Block::notice(Notice::Omitted));
        }
        Ok(output)
    }
}

/// A dictionary with both files open, for checks and tests that read
/// definitions directly. The worker keeps `Probe`s and opens definitions
/// only to show them.
pub struct Backend {
    probe: Probe,
    definitions: Definitions,
}
impl Backend {
    pub fn open(path: &Path, cache: &Path, current: &impl Fn() -> bool) -> Result<Self> {
        let info = Info::read(path)?;
        let definitions = open_definitions(path)?;
        let len = definitions.len;
        let index = Index::open(path, cache, &info, || Ok(len), current, &|| {})?;
        Ok(Self { probe: Probe { index, types: info.types }, definitions })
    }
    pub fn lookup(&mut self, query: &str) -> Result<Vec<Entry>> {
        let entries = self.probe.index.find(query, &|| true)?;
        self.probe.render(&mut self.definitions, entries)
    }
    /// Returns the rendered entries and how many base forms they cover, at
    /// most three. A base form is a candidate word, so case variants of one
    /// headword (`hope`, `Hope`) count once.
    fn lookup_forms(&mut self, forms: &forms::Candidates, current: &impl Fn() -> bool) -> Result<(Vec<Entry>, usize)> {
        let hits = self.probe.find_forms(forms, current)?;
        Ok((self.probe.render(&mut self.definitions, hits.records)?, hits.forms.unwrap_or(0)))
    }
    /// The rendered entries for the parts of a compound `word`, modifier
    /// first; none when it doesn't split.
    fn lookup_parts(
        &mut self,
        word: &str,
        language: &str,
        lemmas: &mut impl FnMut(&str) -> Option<forms::Candidates>,
        current: &impl Fn() -> bool,
    ) -> Result<Vec<Entry>> {
        let hits = self.probe.find_parts(word, language, lemmas, current)?;
        self.probe.render(&mut self.definitions, hits.records)
    }
}

#[cfg(test)]
mod tests;
