//! The dictionary pack builder behind `vdict-build`: sources become
//! StarDict files with the prebuilt index the app adopts, packed with their
//! `pack.json` and `LICENSE.txt` into a `.tar.gz`.
//!
//! Every step is deterministic (sorted output, no timestamps, fixed archive
//! headers): the same input gives the same bytes, so an unchanged pack keeps
//! its hash and a monthly rebuild offers no update for it.
pub mod catalog;
pub mod kaikki;
pub mod pack;
pub mod writer;

#[cfg(test)]
mod tests;

/// A converted dictionary: articles by headword and inflected forms pointing
/// at their headword, in no particular order. [`writer::write`] sorts.
#[derive(Debug, Default)]
pub struct Dictionary {
    /// Headword and its HTML article (`sametypesequence=h`).
    pub articles: Vec<(String, String)>,
    /// Form and the headword of the article it should find.
    pub synonyms: Vec<(String, String)>,
}
