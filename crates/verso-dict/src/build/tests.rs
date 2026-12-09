use super::{Dictionary, catalog::Catalog, cedict, gcide, kaikki, moby, pack, wordnet};
use std::{fs, io::BufReader, path::Path};

const FIXTURE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/testdata/kaikki.jsonl");
const TESTDATA: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/testdata");
const PACKS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../dist/dictionaries/packs.toml");

fn read(filters: &[kaikki::Filter]) -> Vec<super::Dictionary> {
    kaikki::read(BufReader::new(fs::File::open(FIXTURE).unwrap()), filters).unwrap()
}
fn article<'a>(dict: &'a Dictionary, word: &str) -> &'a str {
    dict.articles.iter().find(|(w, _)| w == word).map(|(_, a)| a.as_str()).unwrap_or_else(|| panic!("no {word:?}"))
}
fn pair(form: &str, lemma: &str) -> (String, String) {
    (form.to_owned(), lemma.to_owned())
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

#[test]
fn wordnet_entry_renders_parts_synonyms_and_forms() {
    let file = BufReader::new(fs::File::open(format!("{TESTDATA}/wordnet.xml")).unwrap());
    let dict = wordnet::read(file).unwrap();
    // Nouns before verbs, whatever the source's order; pronunciations
    // deduplicated; the other words of a synset as synonyms; a sense whose
    // synset is missing left out.
    assert_eq!(
        article(&dict, "run"),
        "<p><small><i>noun</i></small></p>\
         <p><b>1.</b> a point scored in cricket &amp; baseball</p>\
         <blockquote><small><i>three runs</i></small></blockquote><br>\
         <p><small><i>verb</i></small> /rʌn/, /ɹʌn/</p>\
         <p><b>1.</b> move fast on one's feet</p>\
         <blockquote><small>Synonyms: scamper</small></blockquote>\
         <blockquote><small><i>don't run</i></small></blockquote>"
    );
    assert_eq!(dict.articles.len(), 2);
    // Not `Run`: it folds to the headword.
    assert_eq!(dict.synonyms, [pair("ran", "run")]);
}

#[test]
fn gcide_entry_renders_markup_entities_and_greek() {
    let dict = gcide::read(Path::new(&format!("{TESTDATA}/gcide"))).unwrap();
    // Headword lines, source notes and tables dropped; entities and Greek
    // converted; a quotation indented with its author; two entries of one
    // word joined.
    assert_eq!(
        article(&dict, "Zest"),
        "<p>(zĕst), <i>n.</i> <small>[F. <i>zeste</i>, Gr. ἄβαξ.]</small><br>\
         <b>1.</b> Peel of an orange; — used for flavor.</p>\
         <blockquote><small><i>A <i>zest</i> of lemon.</i> — Anon.</small></blockquote>\
         <p><b>2.</b> Relish &amp; café [sic] gusto. — <b>Zestful</b>, <i>a.</i></p><br>\
         <p><i>v. t.</i> <small>[<i>imp. &amp; p. p.</i> <b>Zested</b>.]</small> To give zest to.</p>"
    );
    // Every spelling gets the entry.
    assert_eq!(article(&dict, "Zeebra"), "<p><i>n.</i> A striped horse.</p>");
    assert_eq!(article(&dict, "Zebra"), article(&dict, "Zeebra"));
    // A long list of words: each gets its own line, not the list.
    assert_eq!(article(&dict, "Unzipped"), "<p>See <i>zipped</i>.</p>");
    assert_eq!(article(&dict, "Unzoned"), "<p>See <i>zoned</i>.</p>");
    assert_eq!(dict.articles.len(), 5, "{:?}", dict.articles);
    assert_eq!(dict.synonyms, [pair("Zested", "Zest"), pair("Zestful", "Zest")]);
}

#[test]
fn moby_entry_lists_synonyms() {
    let dict = moby::read(fs::read(format!("{TESTDATA}/moby.txt")).unwrap().as_slice()).unwrap();
    // Repeats and the root itself left out; a root on two lines gets both.
    assert_eq!(article(&dict, "calm"), "<p>quiet, still</p><br><p>tranquil</p>");
    assert_eq!(article(&dict, "bits & bobs"), "<p>odds&lt;ends</p>");
    // `alone` lists nothing.
    assert_eq!(dict.articles.len(), 2);
    assert!(dict.synonyms.is_empty());
}

const CEDICT: &str = "# CC-CEDICT\r
# A comment line\r
中國 中国 [Zhong1 guo2] /China/\r
發 发 [fa1] /to send out/to issue/\r
髮 发 [fa4] /hair/\r
發 发 [fa1] /to develop/to send out/\r
綠 绿 [lu:4] /green/\r
個 个 [ge4] /individual/CL:個|个[ge4]/\r
乾 乾 [qian2] /(literary) heaven/\r
乾 干 [gan1] /dry/\r
幹 干 [gan4] /to do/\r
後 后 [hou4] /back/\r
后 后 [hou4] /empress/\r
not an entry\r
";

#[test]
fn cedict_lines_parse_and_skip_comments() {
    assert_eq!(
        cedict::parse("個 个 [ge4] /individual/CL:個|个[ge4]/\r"),
        Some(cedict::Entry {
            traditional: "個".into(),
            simplified: "个".into(),
            reading: "ge4".into(),
            senses: vec!["individual".into(), "CL:個|个[ge4]".into()],
        })
    );
    for line in ["# 中國 中国 [Zhong1 guo2] /China/", "", "中國 中国 Zhong1 /China/", "中國 中国 [Zhong1 guo2] //"]
    {
        assert_eq!(cedict::parse(line), None, "{line:?}");
    }
}

#[test]
fn pinyin_marks_the_right_vowel() {
    for (numbered, marked) in [
        ("Zhong1 guo2", "Zhōng guó"),
        // a and e first, then the o of ou, then the last vowel.
        ("hao3 mei2 dou1 liu2 gui4 xiong2", "hǎo méi dōu liú guì xióng"),
        // u: and v are ü, in either case and before e.
        ("nu:3 lv4 lu:e4 Lu:3 nu:", "nǚ lǜ lüè Lǚ nü"),
        // Tone 5 is neutral; syllables without a vowel mark m or n.
        ("le5 r5 ng2", "le r ńg"),
        // Not syllables: Latin letters and punctuation.
        ("A huo4 · V", "A huò · V"),
    ] {
        assert_eq!(cedict::pinyin(numbered), marked);
    }
}

#[test]
fn cedict_indexes_simplified_and_traditional_forms() {
    let dict = cedict::read(CEDICT.as_bytes()).unwrap();
    // Readings of one form joined without repeats; the Traditional form noted.
    assert_eq!(
        article(&dict, "发"),
        "<p>fā <small>Traditional 發</small></p><p><b>1.</b> to send out</p><p><b>2.</b> to issue</p>\
         <p><b>3.</b> to develop</p><br><p>fà <small>Traditional 髮</small></p><p><b>1.</b> hair</p>"
    );
    // 发 stands for two Traditional words: each gets only its own lines.
    assert_eq!(article(&dict, "髮"), "<p>fà <small>Simplified 发</small></p><p><b>1.</b> hair</p>");
    assert_eq!(article(&dict, "後"), "<p>hòu <small>Simplified 后</small></p><p><b>1.</b> back</p>");
    // A Traditional form that is also a Simplified headword joins its article.
    assert_eq!(
        article(&dict, "乾"),
        "<p>qián</p><p><b>1.</b> <small>(literary)</small> heaven</p><br>\
         <p>gān <small>Simplified 干</small></p><p><b>1.</b> dry</p>"
    );
    // References inside senses get tone marks too.
    assert_eq!(
        article(&dict, "个"),
        "<p>gè <small>Traditional 個</small></p><p><b>1.</b> individual</p><p><b>2.</b> CL:個|个[gè]</p>"
    );
    let words: Vec<&str> = dict.articles.iter().map(|(w, _)| w.as_str()).collect();
    assert_eq!(words, ["个", "中国", "乾", "发", "后", "干", "幹", "後", "發", "绿", "髮"]);
    // One-to-one Traditional forms are `.syn` forms.
    assert_eq!(dict.synonyms, [pair("中國", "中国"), pair("個", "个"), pair("綠", "绿")]);

    // Through the catalog's pack and its index, as the app looks words up.
    let catalog = Catalog::read(Path::new(PACKS)).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let data_len = dict.articles.iter().map(|(_, a)| a.len() as u64).sum::<u64>();
    pack::build(&catalog, catalog.pack("zh-en-cedict").unwrap(), dict, dir.path(), 64).unwrap();
    // CC-CEDICT's own credit, without Wiktionary's GFDL note.
    let licence = fs::read_to_string(dir.path().join("zh-en-cedict/LICENSE.txt")).unwrap();
    assert!(licence.contains("CC-CEDICT") && licence.contains("CC BY-SA 4.0"), "{licence}");
    assert!(!licence.contains("Wiktionary") && !licence.contains("GNU"), "{licence}");
    let ifo = dir.path().join("zh-en-cedict/zh-en-cedict.ifo");
    let info = crate::Info::read(&ifo).unwrap();
    let mut index =
        crate::Index::open(&ifo, &dir.path().join("cache"), &info, || Ok(data_len), &|| true, &|| {}).unwrap();
    for (query, found) in [("中國", "中国"), ("中国", "中国"), ("髮", "髮"), ("發", "發"), ("发", "发"), ("后", "后")]
    {
        let words: Vec<String> = index.find(query, &|| true).unwrap().into_iter().map(|(w, ..)| w).collect();
        assert_eq!(words, [found], "{query}");
    }
}
