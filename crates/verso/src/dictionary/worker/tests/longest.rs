//! Longest match around a long-pressed word: spans covering the word in
//! unspaced scripts and Vietnamese, phrases from it in other languages, the
//! word alone as the fallback, and lookups without context.

use super::*;

/// A context of `units`, joined by `separator`, with `anchor` selected.
fn window(units: &[&str], separator: &str, anchor: usize) -> ContextWindow {
    let mut context = ContextWindow { anchor, ..Default::default() };
    for (i, unit) in units.iter().enumerate() {
        if i > 0 {
            context.text.push_str(separator);
        }
        let start = context.text.len();
        context.text.push_str(unit);
        context.units.push(start..context.text.len());
    }
    context
}
fn lookup_window(f: &Fixture, context: ContextWindow, language: &str) -> Reply {
    lookup_window_in(f, context, Selection { book_set: None, language: language.into() })
}
fn lookup_window_in(f: &Fixture, context: ContextWindow, selection: Selection) -> Reply {
    let query = context.text[context.units[context.anchor].clone()].to_owned();
    let id = f.worker.lookup_context(query, false, selection, Some(context));
    loop {
        let reply = f.reply(id).0;
        if reply.complete {
            return reply;
        }
    }
}
/// Each dictionary's matched text and units, in set order.
fn matched(reply: &Reply) -> Vec<(&str, Option<std::ops::Range<usize>>)> {
    reply.matches.iter().map(|m| (m.query.as_str(), m.units.clone())).collect()
}

#[test]
fn unspaced_scripts_and_vietnamese_match_the_longest_span_covering_the_tapped_unit() {
    let f = Fixture::new();
    install_entries(
        &f.join("dictionaries/a.ifo"),
        "A",
        &[
            ("中", "middle"),
            ("中国人", "Chinese person"),
            ("是中", "a shorter span"),
            ("人民", "people"),
            ("ดื่ม", "drink"),
            ("น้ำ", "water"),
            ("น้ำเย็น", "cold water"),
            ("sinh viên", "student"),
        ],
        &[],
    );
    install_entries(&f.join("dictionaries/b.ifo"), "B", &[("中国", "China"), ("国人", "compatriot")], &[]);
    let chinese = ["他", "是", "中", "国", "人", "民"];
    // The longest span wins, and the tapped second character of a word finds it.
    for anchor in [2, 3] {
        let reply = lookup_window(&f, window(&chinese, "", anchor), "zh");
        assert_eq!(definition(&reply).0, vec!["中国人"], "{anchor}");
        // Each dictionary its own span: of equal ones, the one starting at the tap.
        let second = if anchor == 2 { ("中国", Some(2..4)) } else { ("国人", Some(3..5)) };
        assert_eq!(matched(&reply), vec![("中国人", Some(2..5)), second], "{anchor}");
    }
    // Thai clusters keep their marks, so a word's text is whole.
    let thai = ["ดื่", "ม", "น้ำ", "เ", "ย็", "น"];
    let reply = lookup_window(&f, window(&thai, "", 1), "th");
    assert_eq!(matched(&reply), vec![("ดื่ม", Some(0..2))]);
    let reply = lookup_window(&f, window(&thai, "", 2), "th");
    assert_eq!(matched(&reply), vec![("น้ำเย็น", Some(2..6))]);
    // Vietnamese words are spaced syllables: tapping the second still finds
    // the word, which elsewhere only a phrase starting at the tap would.
    let vietnamese = ["là", "sinh", "viên", "giỏi"];
    let reply = lookup_window(&f, window(&vietnamese, " ", 2), "vi");
    assert_eq!(matched(&reply), vec![("sinh viên", Some(1..3))]);
    assert_eq!(lookup_window(&f, window(&vietnamese, " ", 2), "en").state, Some(State::NoResult));
    // A set listing English first still does so in a Vietnamese book.
    edit(&f.worker, Edit::Create { id: "mixed".into(), name: "mixed".into() });
    edit(&f.worker, Edit::Languages { set: "mixed".into(), languages: vec!["en".into(), "vi".into()] });
    edit(&f.worker, Edit::Disabled { set: "mixed".into(), dictionary: "a.ifo".into(), disabled: false });
    let selection = Selection { book_set: Some("mixed".into()), language: "vi".into() };
    let reply = lookup_window_in(&f, window(&vietnamese, " ", 2), selection);
    assert_eq!(matched(&reply), vec![("sinh viên", Some(1..3))]);
}

#[test]
fn spaced_languages_match_a_phrase_from_the_tapped_word_or_the_word_alone() {
    let f = Fixture::new();
    install_entries(
        &f.join("dictionaries/a.ifo"),
        "A",
        &[("in", "inside"), ("in spite of", "despite"), ("spite", "malice"), ("look", "see"), ("look up", "search")],
        &[],
    );
    let words = ["in", "spite", "of", "the", "rain"];
    let reply = lookup_window(&f, window(&words, " ", 0), "en");
    assert_eq!(definition(&reply), (vec!["in spite of"], None));
    assert_eq!(matched(&reply), vec![("in spite of", Some(0..3))]);
    // Phrases start at the tapped word: "spite of" isn't one, so the word alone.
    let reply = lookup_window(&f, window(&words, " ", 1), "en");
    assert_eq!(matched(&reply), vec![("spite", Some(1..2))]);
    // Phrases match exactly; the word alone still finds its base forms.
    let reply = lookup_window(&f, window(&["looked", "up", "the", "word"], " ", 0), "en");
    assert_eq!(definition(&reply), (vec!["look"], Some(1)));
    assert_eq!(matched(&reply), vec![("looked", Some(0..1))]);
}

#[test]
fn a_lookup_without_context_or_for_another_word_matches_the_query_alone() {
    let f = Fixture::new();
    install_entries(&f.join("dictionaries/a.ifo"), "A", &[("in", "inside"), ("in spite of", "despite")], &[]);
    // A dragged selection or a typed query has no context.
    assert_eq!(matched(&f.lookup("in")), vec![("in", None)]);
    // A context whose selected unit isn't the query (an edited query) is ignored.
    let context = window(&["in", "spite", "of"], " ", 0);
    let selection = Selection::default();
    let id = f.worker.lookup_context("In".into(), false, selection, Some(context));
    let reply = loop {
        let reply = f.reply(id).0;
        if reply.complete {
            break reply;
        }
    };
    assert_eq!(matched(&reply), vec![("In", None)]);
}
