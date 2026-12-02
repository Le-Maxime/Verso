//! Writes a [`Dictionary`] as StarDict: `.ifo`, `.idx`, dictzip
//! `.dict.dz` and `.syn`, sorted the way StarDict readers binary-search
//! (ASCII case-insensitive, then bytewise), plus the prebuilt index.
use super::Dictionary;
use crate::{Info, build_prebuilt, sibling};
use anyhow::{Context, Result, ensure};
use flate2::{Compress, Compression, Crc, FlushCompress, Status};
use std::{cmp::Ordering, collections::HashMap, fs, path::Path};

/// dictzip's own chunk length: a lookup inflates at most a few of these.
pub const CHUNK: usize = 58315;

pub struct Metadata<'a> {
    pub name: &'a str,
    pub description: &'a str,
    pub website: &'a str,
}
/// What [`write`] produced, by file extension.
pub struct Written {
    /// `ifo`, `idx`, `dict.dz`, then `syn` when there are forms, then the
    /// prebuilt index (`vindex`).
    pub extensions: Vec<&'static str>,
    pub words: usize,
    pub synonyms: usize,
}

/// StarDict's order: `g_ascii_strcasecmp`, then `strcmp` for ties.
fn stardict_order(a: &str, b: &str) -> Ordering {
    let lower = |s: &str| s.bytes().map(|b| b.to_ascii_lowercase()).collect::<Vec<_>>();
    lower(a).cmp(&lower(b)).then_with(|| a.cmp(b))
}

/// Writes `<base>.ifo` and its companions; `base` is a path without
/// extension. `chunk` is the dictzip chunk length ([`CHUNK`] outside tests).
pub fn write(dict: Dictionary, base: &Path, meta: &Metadata, chunk: usize) -> Result<Written> {
    let Dictionary { mut articles, mut synonyms } = dict;
    articles.sort_by(|a, b| stardict_order(&a.0, &b.0));
    for pair in articles.windows(2) {
        ensure!(pair[0].0 != pair[1].0, "headword {:?} has two articles", pair[0].0);
    }
    ensure!(!articles.is_empty(), "no articles: check the source and the pack's language");
    let mut data = Vec::new();
    let mut idx = Vec::new();
    let mut spans = Vec::with_capacity(articles.len());
    for (_, article) in &articles {
        spans.push((data.len() as u64, article.len()));
        data.extend_from_slice(article.as_bytes());
    }
    // dictzip stops well short of 4 GiB, so 32-bit offsets always do.
    ensure!(data.len() < u32::MAX as usize, "definitions over 4 GiB");
    for ((word, _), (offset, size)) in articles.iter().zip(spans) {
        idx.extend_from_slice(word.as_bytes());
        idx.push(0);
        idx.extend_from_slice(&(offset as u32).to_be_bytes());
        idx.extend_from_slice(&(size as u32).to_be_bytes());
    }
    let ordinal: HashMap<&str, u32> = articles.iter().enumerate().map(|(i, (w, _))| (w.as_str(), i as u32)).collect();
    synonyms.sort_by(|a, b| stardict_order(&a.0, &b.0).then_with(|| ordinal[a.1.as_str()].cmp(&ordinal[b.1.as_str()])));
    synonyms.dedup();
    let mut syn = Vec::new();
    for (form, lemma) in &synonyms {
        let target = *ordinal.get(lemma.as_str()).with_context(|| format!("form {form:?} points at no article"))?;
        syn.extend_from_slice(form.as_bytes());
        syn.push(0);
        syn.extend_from_slice(&target.to_be_bytes());
    }

    let one_line = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut ifo = String::from("StarDict's dict ifo file\n");
    ifo += "version=2.4.2\n";
    ifo += &format!("bookname={}\nwordcount={}\n", one_line(meta.name), articles.len());
    if !synonyms.is_empty() {
        ifo += &format!("synwordcount={}\n", synonyms.len());
    }
    ifo += &format!(
        "idxfilesize={}\nsametypesequence=h\ndescription={}\nwebsite={}\n",
        idx.len(),
        one_line(meta.description),
        one_line(meta.website)
    );

    let mut extensions = vec!["ifo", "idx", "dict.dz"];
    fs::write(sibling(base, "ifo"), ifo)?;
    fs::write(sibling(base, "idx"), &idx)?;
    fs::write(sibling(base, "dict.dz"), dictzip(&data, chunk)?)?;
    let syn_path = sibling(base, "syn");
    if synonyms.is_empty() {
        let _ = fs::remove_file(&syn_path);
    } else {
        fs::write(&syn_path, &syn)?;
        extensions.push("syn");
    }
    let ifo_path = sibling(base, "ifo");
    build_prebuilt(&ifo_path, &Info::read(&ifo_path)?, data.len() as u64, &sibling(base, "vindex"))
        .context("building the prebuilt index")?;
    extensions.push("vindex");
    Ok(Written { extensions, words: articles.len(), synonyms: synonyms.len() })
}

/// dictzip: one gzip member whose deflate stream is fully flushed every
/// `chunk` bytes, with the compressed chunk sizes in an `RA` extra field so
/// a reader inflates only the chunks a definition spans.
pub fn dictzip(data: &[u8], chunk: usize) -> Result<Vec<u8>> {
    ensure!((1..=u16::MAX as usize).contains(&chunk), "invalid dictzip chunk length");
    let mut compressor = Compress::new(Compression::best(), false);
    let mut chunks = Vec::new();
    for part in data.chunks(chunk) {
        // Room for incompressible input: stored blocks add 5 bytes per
        // 16 KiB, and the flush marker a few more.
        let mut out = Vec::with_capacity(part.len() + part.len() / 1000 + 64);
        let (before_in, before_out) = (compressor.total_in(), compressor.total_out());
        compressor.compress_vec(part, &mut out, FlushCompress::Full)?;
        ensure!(
            compressor.total_in() - before_in == part.len() as u64
                && (compressor.total_out() - before_out) < out.capacity() as u64,
            "dictzip chunk did not compress in one pass"
        );
        ensure!(out.len() <= u16::MAX as usize, "a compressed dictzip chunk is over 64 KiB");
        chunks.push(out);
    }
    let mut tail = Vec::with_capacity(64);
    loop {
        tail.reserve(64);
        if compressor.compress_vec(&[], &mut tail, FlushCompress::Finish)? == Status::StreamEnd {
            break;
        }
    }
    // The extra field is at most 64 KiB, which bounds the chunk count.
    let field = 6 + chunks.len() * 2;
    ensure!(
        !chunks.is_empty() && field + 4 <= u16::MAX as usize,
        "{} bytes of definitions don't fit one dictzip file",
        data.len()
    );
    // Magic, deflate, FEXTRA, no mtime, maximum compression, Unix.
    let mut out = vec![31, 139, 8, 4, 0, 0, 0, 0, 2, 3];
    out.extend_from_slice(&((field + 4) as u16).to_le_bytes());
    out.extend_from_slice(b"RA");
    out.extend_from_slice(&(field as u16).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&(chunk as u16).to_le_bytes());
    out.extend_from_slice(&(chunks.len() as u16).to_le_bytes());
    for c in &chunks {
        out.extend_from_slice(&(c.len() as u16).to_le_bytes());
    }
    for c in &chunks {
        out.extend_from_slice(c);
    }
    out.extend_from_slice(&tail);
    let mut crc = Crc::new();
    crc.update(data);
    out.extend_from_slice(&crc.sum().to_le_bytes());
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    Ok(out)
}
