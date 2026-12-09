//! The dictionary pack builder behind `vdict-build`: sources become
//! StarDict files with the prebuilt index the app adopts, packed with their
//! `pack.json` and `LICENSE.txt` into a `.tar.gz`.
//!
//! Every step is deterministic (sorted output, no timestamps, fixed archive
//! headers): the same input gives the same bytes, so an unchanged pack keeps
//! its hash and a monthly rebuild offers no update for it.
mod article;
pub mod catalog;
pub mod cedict;
pub mod gcide;
pub mod kaikki;
pub mod moby;
pub mod pack;
pub mod wordnet;
pub mod writer;

#[cfg(test)]
mod tests;

/// StarDict's headword limit.
const MAX_WORD: usize = 255;

/// Whether `word` can be a StarDict headword or form.
fn usable_word(word: &str) -> bool {
    !word.is_empty() && word.len() <= MAX_WORD && !word.contains('\0')
}

/// A converted dictionary: articles by headword and inflected forms pointing
/// at their headword, in no particular order. [`writer::write`] sorts.
#[derive(Debug, Default)]
pub struct Dictionary {
    /// Headword and its HTML article (`sametypesequence=h`).
    pub articles: Vec<(String, String)>,
    /// Form and the headword of the article it should find.
    pub synonyms: Vec<(String, String)>,
}
