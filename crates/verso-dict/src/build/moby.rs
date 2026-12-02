//! Moby Thesaurus (`mthesaur.txt`) into articles.
//!
//! Each line is a root word and its synonyms, comma separated. The article
//! is the synonyms in one paragraph, in the source's order. A root listed on
//! two lines gets both lists, the second after a break. The thesaurus has no
//! inflected forms, so there is no `.syn`.
use super::{Dictionary, article::escape, usable_word};
use anyhow::{Context, Result};
use std::{collections::BTreeMap, io::BufRead};

/// Reads the thesaurus text: ASCII lines, CRLF or LF.
pub fn read(input: impl BufRead) -> Result<Dictionary> {
    let mut articles: BTreeMap<String, String> = BTreeMap::new();
    for (number, line) in input.split(b'\n').enumerate() {
        let line = line.with_context(|| format!("reading line {}", number + 1))?;
        // Latin-1 at worst: never fail on a stray byte.
        let line = String::from_utf8_lossy(&line);
        let mut words = line.split(',').map(str::trim).filter(|w| !w.is_empty());
        let Some(root) = words.next().filter(|r| usable_word(r)) else { continue };
        let mut seen = std::collections::HashSet::new();
        let synonyms: Vec<&str> = words.filter(|w| *w != root && seen.insert(*w)).collect();
        if synonyms.is_empty() {
            continue;
        }
        let article = articles.entry(root.to_owned()).or_default();
        if !article.is_empty() {
            article.push_str("<br>");
        }
        article.push_str("<p>");
        escape(&synonyms.join(", "), article);
        article.push_str("</p>");
    }
    Ok(Dictionary { articles: articles.into_iter().collect(), synonyms: Vec::new() })
}
