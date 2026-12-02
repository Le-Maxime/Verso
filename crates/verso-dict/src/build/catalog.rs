//! `dist/dictionaries/packs.toml`: the packs Verso offers, their sources
//! and licences. Every pack field the catalog lists that isn't measured from
//! the built files comes from here.
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use std::{collections::BTreeMap, path::Path};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Catalog {
    /// The first app version that installs packs.
    pub min_app: String,
    pub licences: BTreeMap<String, Licence>,
    pub sources: BTreeMap<String, Source>,
    pub packs: Vec<Pack>,
}
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Licence {
    /// Shown in the app, such as `CC BY-SA 4.0`.
    pub name: String,
    pub url: String,
    /// The terms that go into `LICENSE.txt` after the attribution.
    pub notice: String,
}
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    /// The converter: `kaikki` (Wiktextract JSONL) for now.
    pub format: String,
    /// Where `scripts/build-dictionaries.sh` downloads it.
    pub url: String,
    pub licence: String,
    pub attribution: String,
    /// The upstream project, shown as the pack's source.
    pub home: String,
}
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pack {
    pub id: String,
    pub name: String,
    pub description: String,
    #[serde(default = "dictionary")]
    pub kind: String,
    /// Language codes: words in `from`, explained in `to`.
    pub from: String,
    pub to: String,
    #[serde(default = "full")]
    pub variant: String,
    pub source: String,
    /// Overrides the source's URL, for per-language extracts.
    pub url: Option<String>,
    /// Keep only entries with this Wiktextract `lang_code`.
    pub lang: Option<String>,
}
fn dictionary() -> String {
    "dictionary".into()
}
fn full() -> String {
    "full".into()
}
/// Lowercase ASCII letters, digits and inner hyphens: safe as a file and
/// folder name on every filesystem the Kindle mounts.
pub fn safe_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !id.starts_with('-')
        && !id.ends_with('-')
}
impl Catalog {
    pub fn read(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
        let catalog: Self = toml::from_str(&text).with_context(|| format!("parsing {}", path.display()))?;
        catalog.check().with_context(|| format!("checking {}", path.display()))?;
        Ok(catalog)
    }
    fn check(&self) -> Result<()> {
        for (id, source) in &self.sources {
            ensure!(self.licences.contains_key(&source.licence), "source {id}: unknown licence {:?}", source.licence);
        }
        let mut seen = std::collections::BTreeSet::new();
        for pack in &self.packs {
            let id = &pack.id;
            ensure!(safe_id(id), "pack id {id:?} must be lowercase letters, digits and hyphens");
            ensure!(seen.insert(id), "pack {id} is listed twice");
            ensure!(self.sources.contains_key(&pack.source), "pack {id}: unknown source {:?}", pack.source);
            ensure!(matches!(pack.kind.as_str(), "dictionary" | "thesaurus"), "pack {id}: unknown kind");
            ensure!(matches!(pack.variant.as_str(), "full" | "compact"), "pack {id}: unknown variant");
            for code in [&pack.from, &pack.to] {
                ensure!(safe_id(code) && code.len() <= 12, "pack {id}: invalid language code {code:?}");
            }
        }
        Ok(())
    }
    pub fn pack(&self, id: &str) -> Result<&Pack> {
        match self.packs.iter().find(|p| p.id == id) {
            Some(pack) => Ok(pack),
            None => bail!("no pack {id:?} in the catalog"),
        }
    }
    pub fn source(&self, pack: &Pack) -> &Source {
        &self.sources[&pack.source]
    }
    pub fn licence(&self, pack: &Pack) -> &Licence {
        &self.licences[&self.source(pack).licence]
    }
    /// Where the pack's source is downloaded from.
    pub fn url<'a>(&'a self, pack: &'a Pack) -> &'a str {
        pack.url.as_deref().unwrap_or(&self.source(pack).url)
    }
}
