//! A pack: the StarDict files in `<out>/<id>/`, their `LICENSE.txt` and
//! `pack.json`, the archive `<out>/<id>-<sha256 prefix>.tar.gz` and its
//! catalog entry `<out>/<id>.json`.
//!
//! A pack's `version` is a hash of its content and metadata, not a date:
//! a monthly rebuild that changes nothing keeps the version, the archive
//! and its name, so the catalog offers no update and nothing is uploaded.
use super::{
    Dictionary,
    catalog::{Catalog, Pack},
    writer::{self, Metadata},
};
use crate::{INDEX_FORMAT, sibling};
use anyhow::{Context, Result};
use flate2::{Compression, GzBuilder};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{fs, io::Write, path::Path};

#[derive(Clone, Debug, Serialize)]
pub struct Languages {
    pub from: String,
    pub to: String,
}
/// The catalog entry. `pack.json` holds it without the archive fields,
/// which only exist once the archive does.
#[derive(Clone, Debug, Serialize)]
pub struct Entry {
    pub id: String,
    pub version: String,
    pub name: String,
    pub description: String,
    pub kind: String,
    pub languages: Languages,
    pub variant: String,
    /// Bytes of every file in the archive.
    pub unpacked: u64,
    pub index_format: u32,
    pub licence: String,
    pub attribution: String,
    pub source_url: String,
    pub min_app: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub download: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub archive: Option<String>,
}
fn json(entry: &Entry) -> Result<Vec<u8>> {
    let mut text = serde_json::to_vec_pretty(entry)?;
    text.push(b'\n');
    Ok(text)
}
fn licence_text(catalog: &Catalog, pack: &Pack) -> String {
    let source = catalog.source(pack);
    let licence = catalog.licence(pack);
    let left_out = if pack.variant == "compact" { "examples, etymologies and " } else { "" };
    let mut text = format!(
        "{name}\n\n{attribution}\nOriginal work: {home}\nData: {url}\nLicence: {licence} <{licence_url}>\n\n{notice}\n\n\
         Changes: converted to StarDict for Verso with vdict-build, entries reformatted, and {left_out}\
         fields Verso doesn't show left out. How to rebuild this pack:\n{repo}/blob/master/dist/dictionaries/SOURCES.md\n",
        name = pack.name,
        attribution = source.attribution,
        home = source.home,
        url = catalog.url(pack),
        licence = licence.name,
        licence_url = licence.url,
        notice = licence.notice.trim(),
        repo = env!("CARGO_PKG_REPOSITORY"),
    );
    if let Some(full) = &licence.text {
        text.push('\n');
        text.push_str(full);
    }
    text
}

/// Writes the pack for `pack` from its converted dictionary into `out`.
pub fn build(catalog: &Catalog, pack: &Pack, dict: Dictionary, out: &Path, chunk: usize) -> Result<Entry> {
    let dir = out.join(&pack.id);
    if dir.exists() {
        fs::remove_dir_all(&dir).with_context(|| format!("clearing {}", dir.display()))?;
    }
    fs::create_dir_all(&dir)?;
    let base = dir.join(&pack.id);
    let meta = Metadata { name: &pack.name, description: &pack.description, website: catalog.url(pack) };
    let written = writer::write(dict, &base, &meta, chunk)?;
    let licence = licence_text(catalog, pack);
    fs::write(dir.join("LICENSE.txt"), &licence)?;

    let mut files: Vec<(String, Vec<u8>)> = vec![("LICENSE.txt".into(), licence.into_bytes())];
    for ext in &written.extensions {
        files.push((format!("{}.{ext}", pack.id), fs::read(sibling(&base, ext))?));
    }
    let mut entry = Entry {
        id: pack.id.clone(),
        version: String::new(),
        name: pack.name.clone(),
        description: pack.description.clone(),
        kind: pack.kind.clone(),
        languages: Languages { from: pack.from.clone(), to: pack.to.clone() },
        variant: pack.variant.clone(),
        unpacked: 0,
        index_format: INDEX_FORMAT,
        licence: catalog.licence(pack).name.clone(),
        attribution: catalog.source(pack).attribution.clone(),
        source_url: catalog.url(pack).to_owned(),
        min_app: catalog.min_app.clone(),
        download: None,
        sha256: None,
        archive: None,
    };
    let mut version = Sha256::new();
    version.update(json(&entry)?);
    for (name, bytes) in &files {
        version.update((name.len() as u64).to_le_bytes());
        version.update(name.as_bytes());
        version.update((bytes.len() as u64).to_le_bytes());
        version.update(bytes);
    }
    entry.version = format!("{:x}", version.finalize())[..16].to_owned();
    // `unpacked` counts pack.json, which contains it: settle the digits.
    let content: u64 = files.iter().map(|(_, b)| b.len() as u64).sum();
    loop {
        let size = content + json(&entry)?.len() as u64;
        if size == entry.unpacked {
            break;
        }
        entry.unpacked = size;
    }
    let pack_json = json(&entry)?;
    fs::write(dir.join("pack.json"), &pack_json)?;
    files.insert(0, ("pack.json".into(), pack_json));

    let archive = tar_gz(&files)?;
    let sha = format!("{:x}", Sha256::digest(&archive));
    let name = format!("{}-{}.tar.gz", pack.id, &sha[..16]);
    remove_old_archives(out, &pack.id)?;
    fs::write(out.join(&name), &archive)?;
    entry.download = Some(archive.len() as u64);
    entry.sha256 = Some(sha);
    entry.archive = Some(name);
    fs::write(out.join(format!("{}.json", pack.id)), json(&entry)?)?;
    log::info!("{}: {} words, {} forms", pack.id, written.words, written.synonyms);
    Ok(entry)
}

/// Fixed headers (no times, owners or names), so equal files give equal bytes.
fn tar_gz(files: &[(String, Vec<u8>)]) -> Result<Vec<u8>> {
    let gz = GzBuilder::new().operating_system(3).write(Vec::new(), Compression::best());
    let mut tar = tar::Builder::new(gz);
    for (name, bytes) in files {
        let mut header = tar::Header::new_ustar();
        header.set_entry_type(tar::EntryType::Regular);
        header.set_size(bytes.len() as u64);
        header.set_mode(0o644);
        header.set_mtime(0);
        header.set_uid(0);
        header.set_gid(0);
        tar.append_data(&mut header, name, bytes.as_slice())?;
    }
    let mut gz = tar.into_inner()?;
    gz.flush()?;
    Ok(gz.finish()?)
}

/// Earlier builds' archives of this pack only: `<id>-<16 hex>.tar.gz`, so
/// `en-wiktionary` never removes `en-wiktionary-compact`'s.
fn remove_old_archives(out: &Path, id: &str) -> Result<()> {
    for item in fs::read_dir(out)? {
        let path = item?.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else { continue };
        let ours = name
            .strip_prefix(id)
            .and_then(|r| r.strip_prefix('-'))
            .and_then(|r| r.strip_suffix(".tar.gz"))
            .is_some_and(|hash| hash.len() == 16 && hash.bytes().all(|b| b.is_ascii_hexdigit()));
        if ours {
            fs::remove_file(&path)?;
        }
    }
    Ok(())
}
