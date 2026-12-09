//! Compound parts: the fallback after the exact word and base forms in
//! every dictionary, gated to compound languages, with inflected heads from a word-form pack.

use super::*;

fn strings(words: &[&str]) -> Vec<String> {
    words.iter().map(|w| w.to_string()).collect()
}

#[test]
fn compounds_split_after_exact_and_base_form_misses_in_compound_languages() {
    let f = Fixture::new();
    forms::write_pack(
        &f.store.wordforms_dir().join("de.vwf"),
        "de",
        &[("versicherungen", &["Versicherung"]), ("haustüren", &["Haustür"])],
    );
    install_entries(
        &f.join("dictionaries/a.ifo"),
        "A",
        &[
            ("Leben", "life"),
            ("Versicherung", "insurance"),
            ("Haus", "house"),
            ("Tür", "door"),
            ("Haustür", "front door"),
        ],
        &[],
    );
    let parts = |query: &str, language: &str| {
        let reply = lookup_book(&f, query, None, language);
        let words = matches!(reply.state, Some(State::Definition { .. })).then(|| strings(&definition(&reply).0));
        words.map(|words| (words, reply.matches[0].hits.parts))
    };
    // Modifier first; an inflected head resolves through the pack.
    for query in ["Lebensversicherung", "Lebensversicherungen"] {
        assert_eq!(parts(query, "de"), Some((strings(&["Leben", "Versicherung"]), true)), "{query}");
    }
    let reply = lookup_book(&f, "Lebensversicherung", None, "de");
    let Some(State::Definition { base_forms: Some(forms), .. }) = reply.state else { panic!() };
    assert_eq!(forms, BaseForms { query: "Lebensversicherung".into(), count: 2, parts: true });
    // The exact word and its base forms come before parts.
    assert_eq!(parts("Haustür", "de"), Some((strings(&["Haustür"]), false)));
    assert_eq!(parts("Haustüren", "de"), Some((strings(&["Haustür"]), false)));
    // English and other languages don't split.
    assert_eq!(parts("Lebensversicherung", "en"), None);
    assert_eq!(parts("Lebensversicherung", "fr"), None);
}

#[test]
fn a_later_dictionarys_whole_word_beats_an_earlier_ones_parts() {
    let f = Fixture::new();
    install_entries(&f.join("dictionaries/a.ifo"), "A", &[("Leben", "life"), ("Versicherung", "insurance")], &[]);
    install_entries(
        &f.join("dictionaries/b.ifo"),
        "B",
        &[("Lebensversicherung", "life insurance"), ("Leben", "Leben")],
        &[],
    );
    let reply = lookup_book(&f, "Lebensversicherung", None, "de");
    assert_eq!(definition(&reply), (vec!["Lebensversicherung"], None));
    let matched: Vec<_> = reply.matches.iter().map(|m| (m.dictionary.clone(), m.hits.parts)).collect();
    assert_eq!(matched.len(), 1, "no parts pass after a direct match: {matched:?}");
    let (b, parts) = &matched[0];
    assert!(!parts);
    // A comes first in the set, and alone its parts still show.
    let order: Vec<_> = lookup_book(&f, "Leben", None, "de").matches.iter().map(|m| m.dictionary.clone()).collect();
    assert!(order.len() == 2 && order[1] == *b, "{order:?}");
    assert_eq!(definition(&lookup_book(&f, "Versicherungsleben", None, "de")).0, vec!["Versicherung", "Leben"]);
}
