use super::{catalog::Catalog, kaikki, pack};
use std::{fs, io::BufReader, path::Path};

const FIXTURE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/testdata/kaikki.jsonl");
const PACKS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../dist/dictionaries/packs.toml");

fn read(filters: &[kaikki::Filter]) -> Vec<super::Dictionary> {
    kaikki::read(BufReader::new(fs::File::open(FIXTURE).unwrap()), filters).unwrap()
}
fn files(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut files: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.is_file())
        .map(|p| (p.file_name().unwrap().to_string_lossy().into_owned(), fs::read(&p).unwrap()))
        .collect();
    files.sort();
    files
}

#[test]
fn forms_point_at_lemmas_and_languages_stay_apart() {
    let filters = [
        kaikki::Filter { lang: Some("en".into()), compact: false },
        kaikki::Filter { lang: Some("de".into()), compact: false },
    ];
    let [en, de] = <[_; 2]>::try_from(read(&filters)).ok().unwrap();
    let words: Vec<&str> = en.articles.iter().map(|(w, _)| w.as_str()).collect();
    // `ran` is only a form of `run`; `goed` keeps its article: no `go`.
    assert_eq!(words, ["goed", "run", "set"]);
    let mut forms = en.synonyms.clone();
    forms.sort();
    let pair = |f: &str, l: &str| (f.to_owned(), l.to_owned());
    // Not `has run` (several words), `verb` (table scaffolding) or `Run`
    // (the headword itself once folded).
    assert_eq!(forms, [pair("ran", "run"), pair("running", "run"), pair("runs", "run")]);
    assert_eq!(de.articles.len(), 1);
    assert_eq!(de.synonyms, [pair("Hunde", "Hund")]);
}

#[test]
fn packs_are_byte_identical_across_runs() {
    let catalog = Catalog::read(Path::new(PACKS)).unwrap();
    let mut runs = Vec::new();
    for _ in 0..2 {
        let out = tempfile::tempdir().unwrap();
        for id in ["en-wiktionary", "en-wiktionary-compact"] {
            let spec = catalog.pack(id).unwrap();
            let filter = kaikki::Filter { lang: spec.lang.clone(), compact: spec.variant == "compact" };
            let dict = read(&[filter]).pop().unwrap();
            pack::build(&catalog, spec, dict, out.path(), 64).unwrap();
        }
        let full = files(&out.path().join("en-wiktionary"));
        runs.push((files(out.path()), full));
    }
    assert_eq!(runs[0], runs[1]);
    let (top, full) = &runs[0];
    let names: Vec<&str> = top.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names.len(), 4, "{names:?}");
    assert!(names.iter().filter(|n| n.ends_with(".tar.gz")).count() == 2);
    let names: Vec<&str> = full.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(
        names,
        [
            "LICENSE.txt",
            "en-wiktionary.dict.dz",
            "en-wiktionary.idx",
            "en-wiktionary.ifo",
            "en-wiktionary.syn",
            "en-wiktionary.vindex",
            "pack.json"
        ]
    );
}
