//! The dictionary catalog (`dictionaries/catalog.json`): the packs Verso
//! offers for download, built and signed monthly by CI with the catalog key.
//!
//! Each entry is the `<id>.json` that `vdict-build` writes beside a pack's
//! archive. Everything in it is checked here, like a manifest, because ids
//! become folder names and sizes decide what the device downloads.
use crate::{
    Error, Version,
    manifest::{is_date, is_id, is_sha256},
};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// The catalog format this code reads and writes.
pub const CATALOG_FORMAT: u32 = 1;
/// Upper bounds for the downloads of a catalog check, as for manifests.
pub const MAX_CATALOG_BYTES: usize = 1 << 20;
pub const MAX_PACKS: usize = 1000;
/// The largest archive and unpacked pack the app will consider. The full
/// English Wiktionary is a few hundred megabytes.
pub const MAX_PACK_DOWNLOAD: u64 = 2 << 30;
pub const MAX_PACK_UNPACKED: u64 = 4 << 30;
const MAX_NAME: usize = 100;
const MAX_DESCRIPTION: usize = 500;
const MAX_ATTRIBUTION: usize = 1000;
const MAX_URL: usize = 500;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Catalog {
    pub format: u32,
    /// The day CI built it, `YYYY-MM-DD`; the signature's trusted comment
    /// names it too.
    pub generated: String,
    /// Sorted by id.
    pub packs: Vec<Pack>,
}

/// One downloadable dictionary.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pack {
    /// The folder name on the device; never changes for a pack.
    pub id: String,
    /// A hash of the pack's content and metadata: a different version means
    /// an update.
    pub version: String,
    pub name: String,
    pub description: String,
    /// `dictionary` or `thesaurus`.
    pub kind: String,
    pub languages: Languages,
    /// `full` or `compact`.
    pub variant: String,
    /// Bytes of the archive.
    pub download: u64,
    /// Bytes of every file in it.
    pub unpacked: u64,
    /// SHA-256 of the archive.
    pub sha256: String,
    /// The archive's file name, `<id>-<sha256 prefix>.tar.gz`, relative to
    /// the catalog's URL.
    pub archive: String,
    /// The prebuilt index's format; another one means building it on the device.
    pub index_format: u32,
    pub licence: String,
    pub attribution: String,
    pub source_url: String,
    /// The oldest app that can install it.
    pub min_app: Version,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Languages {
    /// The language looked up, e.g. `de`.
    pub from: String,
    /// The language of the definitions.
    pub to: String,
}

impl Catalog {
    /// Parses and validates a catalog.
    pub fn parse(bytes: &[u8]) -> Result<Self, Error> {
        let catalog: Catalog = serde_json::from_slice(bytes).map_err(|e| Error::Catalog(e.to_string()))?;
        catalog.validate()?;
        Ok(catalog)
    }

    pub fn pack(&self, id: &str) -> Option<&Pack> {
        self.packs.iter().find(|p| p.id == id)
    }

    pub fn validate(&self) -> Result<(), Error> {
        let bad = |msg: String| Err(Error::Catalog(msg));
        if self.format != CATALOG_FORMAT {
            return Err(Error::UnsupportedFormat(self.format));
        }
        if !is_date(&self.generated) {
            return bad(format!("bad date {:?}", self.generated));
        }
        if self.packs.len() > MAX_PACKS {
            return bad(format!("{} packs", self.packs.len()));
        }
        let mut ids = HashSet::new();
        for p in &self.packs {
            if !is_id(&p.id) || p.id.ends_with('-') {
                return bad(format!("bad pack id {:?}", p.id));
            }
            if !ids.insert(p.id.as_str()) {
                return bad(format!("pack {:?} appears twice", p.id));
            }
            let fail = |what: &str| bad(format!("pack {:?}: {what}", p.id));
            if p.version.len() != 16 || !p.version.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
                return fail("bad version");
            }
            if !(1..=MAX_PACK_DOWNLOAD).contains(&p.download) {
                return fail("download size out of bounds");
            }
            if !(1..=MAX_PACK_UNPACKED).contains(&p.unpacked) {
                return fail("unpacked size out of bounds");
            }
            if !is_sha256(&p.sha256) {
                return fail("bad hash");
            }
            if p.archive != format!("{}-{}.tar.gz", p.id, &p.sha256[..16]) {
                return fail("archive name doesn't match its id and hash");
            }
            if !matches!(p.kind.as_str(), "dictionary" | "thesaurus") {
                return fail("unknown kind");
            }
            if !matches!(p.variant.as_str(), "full" | "compact") {
                return fail("unknown variant");
            }
            if !is_language(&p.languages.from) || !is_language(&p.languages.to) {
                return fail("bad language code");
            }
            for (what, text, max) in [
                ("name", &p.name, MAX_NAME),
                ("description", &p.description, MAX_DESCRIPTION),
                ("licence", &p.licence, MAX_NAME),
                ("attribution", &p.attribution, MAX_ATTRIBUTION),
            ] {
                if text.is_empty() && what != "description" || text.len() > max || text.chars().any(char::is_control) {
                    return fail(what);
                }
            }
            if !p.source_url.starts_with("https://")
                || p.source_url.len() > MAX_URL
                || p.source_url.chars().any(|c| c.is_control() || c.is_whitespace())
            {
                return fail("bad source URL");
            }
        }
        Ok(())
    }
}

/// A lowercase language code with optional subtags: `en`, `grc`, `zh-hant`.
fn is_language(code: &str) -> bool {
    (2..=16).contains(&code.len())
        && code
            .split('-')
            .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit()))
        && code.as_bytes()[0].is_ascii_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sha256_hex;

    fn pack(id: &str) -> Pack {
        let sha256 = sha256_hex(id.as_bytes());
        Pack {
            id: id.into(),
            version: "0123456789abcdef".into(),
            name: "German → English (Wiktionary)".into(),
            description: "German words explained in English.".into(),
            kind: "dictionary".into(),
            languages: Languages { from: "de".into(), to: "en".into() },
            variant: "full".into(),
            download: 40 << 20,
            unpacked: 120 << 20,
            archive: format!("{id}-{}.tar.gz", &sha256[..16]),
            sha256,
            index_format: 2,
            licence: "CC BY-SA 4.0".into(),
            attribution: "From Wiktionary.".into(),
            source_url: "https://kaikki.org/dictionary/rawdata.html".into(),
            min_app: "0.1.0-beta.21".parse().unwrap(),
        }
    }

    fn catalog() -> Catalog {
        Catalog {
            format: CATALOG_FORMAT,
            generated: "2026-12-01".into(),
            packs: vec![pack("de-en-wiktionary"), pack("en-moby-thesaurus")],
        }
    }

    #[test]
    fn round_trip_ignoring_unknown_fields() {
        let c = catalog();
        let mut json = serde_json::to_value(&c).unwrap();
        assert_eq!(Catalog::parse(&serde_json::to_vec(&json).unwrap()).unwrap(), c);
        json["future"] = 1.into();
        json["packs"][0]["future"] = "x".into();
        let back = Catalog::parse(&serde_json::to_vec(&json).unwrap()).unwrap();
        assert_eq!(back.pack("en-moby-thesaurus"), Some(&c.packs[1]));
        // Empty is fine: nothing to offer.
        Catalog { packs: vec![], ..c }.validate().unwrap();
    }

    #[test]
    fn rejects_bad_catalogs() {
        type Change = Box<dyn Fn(&mut Catalog)>;
        let mut cases: Vec<(String, Change)> = vec![
            ("format".into(), Box::new(|c| c.format = 2)),
            ("date".into(), Box::new(|c| c.generated = "December".into())),
            ("too many".into(), Box::new(|c| c.packs = (0..=MAX_PACKS).map(|i| pack(&format!("p{i}"))).collect())),
            ("duplicate".into(), Box::new(|c| c.packs[1] = pack("de-en-wiktionary"))),
            ("no download".into(), Box::new(|c| c.packs[0].download = 0)),
            ("huge download".into(), Box::new(|c| c.packs[0].download = MAX_PACK_DOWNLOAD + 1)),
            ("no unpacked".into(), Box::new(|c| c.packs[0].unpacked = 0)),
            ("huge unpacked".into(), Box::new(|c| c.packs[0].unpacked = u64::MAX)),
            ("version".into(), Box::new(|c| c.packs[0].version = "../../x".into())),
            ("hash".into(), Box::new(|c| c.packs[0].sha256 = "abc".into())),
            ("archive".into(), Box::new(|c| c.packs[0].archive = "../de-en-wiktionary.tar.gz".into())),
            ("other's archive".into(), Box::new(|c| c.packs[0].archive = c.packs[1].archive.clone())),
            ("kind".into(), Box::new(|c| c.packs[0].kind = "font".into())),
            ("variant".into(), Box::new(|c| c.packs[0].variant = "tiny".into())),
            ("language".into(), Box::new(|c| c.packs[0].languages.from = "../en".into())),
            ("no name".into(), Box::new(|c| c.packs[0].name.clear())),
            ("long name".into(), Box::new(|c| c.packs[0].name = "x".repeat(MAX_NAME + 1))),
            ("control".into(), Box::new(|c| c.packs[0].attribution = "a\u{1b}[2J".into())),
            ("http".into(), Box::new(|c| c.packs[0].source_url = "http://kaikki.org".into())),
        ];
        // Ids become folder names on the device.
        for id in ["", "../x", "a/b", "De", "-a", "a-", "a.b", "a b", "x".repeat(65).as_str()] {
            let id = id.to_owned();
            cases.push((
                format!("id {id:?}"),
                Box::new(move |c| {
                    let sha = c.packs[0].sha256.clone();
                    c.packs[0].id = id.clone();
                    c.packs[0].archive = format!("{id}-{}.tar.gz", &sha[..16]);
                }),
            ));
        }
        for (what, change) in cases {
            let mut c = catalog();
            change(&mut c);
            assert!(c.validate().is_err(), "{what}");
        }
    }
}
