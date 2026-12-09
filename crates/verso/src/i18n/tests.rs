//! The translation core: the shipped files' checks, fallback, plurals,
//! override files and the choices that show English.
use super::*;
use fluent_syntax::ast::{Entry, Expression, InlineExpression, Pattern, PatternElement};
use std::collections::{BTreeSet, HashMap};

/// Message ids and the variables each uses, of one file.
fn messages(name: &str, text: &str) -> HashMap<String, BTreeSet<String>> {
    let resource =
        FluentResource::try_new(text.to_owned()).unwrap_or_else(|(_, e)| panic!("{name} doesn't parse: {e:?}"));
    let mut out = HashMap::new();
    for entry in resource.entries() {
        if let Entry::Message(m) = entry {
            let mut vars = BTreeSet::new();
            m.value.iter().chain(m.attributes.iter().map(|a| &a.value)).for_each(|p| pattern_vars(p, &mut vars));
            assert!(out.insert(m.id.name.to_owned(), vars).is_none(), "{name}: {} defined twice", m.id.name);
        }
    }
    out
}

fn pattern_vars(pattern: &Pattern<&str>, vars: &mut BTreeSet<String>) {
    for element in &pattern.elements {
        if let PatternElement::Placeable { expression } = element {
            expression_vars(expression, vars);
        }
    }
}

fn expression_vars(expression: &Expression<&str>, vars: &mut BTreeSet<String>) {
    match expression {
        Expression::Select { selector, variants } => {
            inline_vars(selector, vars);
            variants.iter().for_each(|v| pattern_vars(&v.value, vars));
        }
        Expression::Inline(inline) => inline_vars(inline, vars),
    }
}

fn inline_vars(inline: &InlineExpression<&str>, vars: &mut BTreeSet<String>) {
    match inline {
        InlineExpression::VariableReference { id } => {
            vars.insert(id.name.to_owned());
        }
        InlineExpression::FunctionReference { arguments, .. } => {
            arguments.positional.iter().for_each(|a| inline_vars(a, vars));
            arguments.named.iter().for_each(|a| inline_vars(&a.value, vars));
        }
        InlineExpression::Placeable { expression } => expression_vars(expression, vars),
        _ => {}
    }
}

/// What §4 of the plan checks in every shipped file: it parses, defines a
/// message once, has no message English lacks and uses only its English
/// message's variables. One problem per line.
fn file_problems(english: &[(&str, &str)], translations: &[(&str, &str)]) -> Vec<String> {
    let mut problems = Vec::new();
    let mut source: HashMap<String, BTreeSet<String>> = HashMap::new();
    for (name, text) in english {
        for (id, vars) in messages(name, text) {
            if source.insert(id.clone(), vars).is_some() {
                problems.push(format!("{name}: {id} is also in another English file"));
            }
        }
    }
    for (name, text) in translations {
        for (id, vars) in messages(name, text) {
            match source.get(&id) {
                None => problems.push(format!("{name}: {id} isn't in English")),
                Some(allowed) if !vars.is_subset(allowed) => {
                    problems.push(format!("{name}: {id} uses {:?}, English {allowed:?}", vars))
                }
                Some(_) => {}
            }
        }
    }
    problems
}

#[test]
fn shipped_files_pass_the_checks() {
    let en = BUILT_IN.iter().filter(|(code, _)| *code == ENGLISH).map(|&(_, t)| ("en".to_owned(), t));
    let parts = EN_PARTS.iter().map(|&(area, t)| (format!("en-parts/{area}"), t));
    let english: Vec<(String, &str)> = en.chain(parts).collect();
    let english: Vec<_> = english.iter().map(|(name, t)| (name.as_str(), *t)).collect();
    let translations: Vec<_> = BUILT_IN.iter().filter(|(code, _)| *code != ENGLISH).map(|&(c, t)| (c, t)).collect();
    assert_eq!(file_problems(&english, &translations), Vec::<String>::new());
    for (code, text) in BUILT_IN {
        assert!(language_code(code).is_ok(), "{code}.ftl: not a language code the app accepts");
        assert!(messages(code, text).contains_key("language-name"), "{code}.ftl has no language-name");
    }
    // The checks catch what they look for.
    let problems =
        file_problems(&[("en", "a = A { $n }\n"), ("en-part", "a = A\n")], &[("ru", "a = А { $m }\nb = Б\n")]);
    assert_eq!(problems.len(), 3, "{problems:?}");
}

/// The keys of the literal `t!` calls in `text`, outside comments.
fn t_keys(text: &str) -> Vec<&str> {
    let mut keys = Vec::new();
    for (at, _) in text.match_indices("t!(") {
        let before = &text[..at];
        let line = &before[before.rfind('\n').map_or(0, |i| i + 1)..];
        if before.ends_with(|c: char| c.is_alphanumeric() || c == '_') || line.trim_start().starts_with("//") {
            continue;
        }
        let rest = text[at + 3..].trim_start();
        if let Some(key) = rest.strip_prefix('"').and_then(|rest| rest.split('"').next()) {
            keys.push(key);
        }
    }
    keys
}

#[test]
fn every_t_key_in_the_sources_has_an_english_message() {
    // A mistyped key on text no capture shows would reach users as the key.
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let (mut found, mut missing) = (0, Vec::new());
    let mut dirs = vec![src.clone()];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            // The core's own tests format made-up keys.
            if path == src.join("i18n") || path == src.join("i18n.rs") {
                continue;
            }
            if path.is_dir() {
                dirs.push(path);
                continue;
            }
            if path.extension().is_none_or(|e| e != "rs") {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            for key in t_keys(&text) {
                found += 1;
                if !ENGLISH_BUNDLE.has_message(key) {
                    missing.push(format!("{}: {key}", path.strip_prefix(&src).unwrap().display()));
                }
            }
        }
    }
    assert!(found > 0, "the scan found no t! calls");
    assert_eq!(missing, Vec::<String>::new(), "t! keys with no English message");
    // Keys split over lines count; other macros ending in t and comments don't.
    let sample = "t!(\"a\") assert!(\"b\") i18n::t!(\n    \"c\",\n    n = 1)\n    // t!(\"d\")";
    assert_eq!(t_keys(sample), ["a", "c"]);
}

const ENGLISH_TEST: &str = "language-name = English\ngreeting = Hello, { $name }\npages = { $count ->\n [one] { $count } page\n *[other] { $count } pages\n}\nnew-key = New\n";

fn bundles(english: &str, code: &str, chosen: &str) -> Bundles {
    let english = Arc::new(bundle("en", english_locale(), &[english.to_owned()]));
    Bundles { chosen: Some(bundle(code, code.parse().unwrap(), &[chosen.to_owned()])), english }
}

#[test]
fn a_missing_message_or_argument_falls_back_to_english() {
    // The translation uses a variable English doesn't pass, and lacks new-key.
    let ru = bundles(ENGLISH_TEST, "ru", "greeting = Привет, { $who }\n");
    with_bundles(ru, || {
        assert_eq!(t!("greeting", name = "Ana"), "Hello, Ana");
        assert_eq!(t!("new-key"), "New");
        assert_eq!(t!("no-such-key"), "no-such-key");
    });
}

#[test]
fn plurals_follow_the_file_names_locale() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("ru.ftl"),
        "language-name = Русский\npages = { $count ->\n [one] { $count } страница\n [few] { $count } страницы\n *[many] { $count } страниц\n}\n",
    )
    .unwrap();
    with_bundles(Bundles::load(Some("ru"), false, Some(dir.path()), &[]), || {
        assert_eq!(t!("pages", count = 21), "21 страница");
        assert_eq!(t!("pages", count = 2u64), "2 страницы");
        assert_eq!(t!("pages", count = 5usize), "5 страниц");
        // A grouped count still selects; plain integers print as Rust does.
        assert_eq!(t!("pages", count = Grouped(11_021)), "11,021 страница");
        assert_eq!(t!("pages", count = 11_025), "11025 страниц");
    });
}

#[test]
fn override_files_replace_and_add_languages() {
    let dir = tempfile::tempdir().unwrap();
    let write = |name: &str, text: &[u8]| std::fs::write(dir.path().join(name), text).unwrap();
    let built_in = [("en", "language-name = English\n"), ("ru", "language-name = Русский (built in)\n")];
    // Replaces the built-in Russian; its BOM is stripped, so the first
    // message parses.
    write("ru.ftl", "\u{feff}language-name = Русский\n".as_bytes());
    // Adds Esperanto; the message that doesn't parse is dropped, the rest kept.
    write("eo.ftl", b"language-name = Esperanto\nbroken = { $\nnew-key = Nova\n");
    // Ignored: a resource fork, a name that isn't a code, a right-to-left
    // language, a file over the limit.
    write("._ru.ftl", b"\x00\x05\x16\x07");
    write("russian.ftl", b"language-name = Wrong\n");
    write("ar.ftl", "language-name = العربية\n".as_bytes());
    write("de.ftl", format!("language-name = Deutsch\n# {}\n", "x".repeat(MAX_FILE as usize)).as_bytes());

    let names: Vec<_> = list(false, Some(dir.path()), &built_in).into_iter().map(|l| (l.code, l.name)).collect();
    let expected = [("en", "English"), ("eo", "Esperanto"), ("ru", "Русский")];
    assert_eq!(names, expected.map(|(c, n)| (c.to_owned(), n.to_owned())));

    let shows = |code: &str, key: &str| {
        let english = bundles(ENGLISH_TEST, "en", "").english;
        let mut loaded = Bundles::load(Some(code), false, Some(dir.path()), &built_in);
        loaded.english = english;
        with_bundles(loaded, || format(key, None))
    };
    assert_eq!(shows("ru", "language-name"), "Русский");
    assert_eq!(shows("eo", "new-key"), "Nova");
    assert_eq!(shows("eo", "greeting"), "Hello, {$name}");
    // Refused or skipped: English.
    assert_eq!(shows("ar", "language-name"), "English");
    assert_eq!(shows("de", "language-name"), "English");
    assert_eq!(shows("russian", "language-name"), "English");
}

#[test]
fn a_gone_language_and_pseudo_without_developer_mode_show_english() {
    let dir = tempfile::tempdir().unwrap();
    let shows = |code: &str, developer: bool| {
        with_bundles(Bundles::load(Some(code), developer, Some(dir.path()), BUILT_IN), || t!("language-name"))
    };
    assert_eq!(shows("fr", false), "English");
    assert_eq!(shows(PSEUDO, false), "English");
    let pseudo = shows(PSEUDO, true);
    assert_eq!(pseudo, "ÉÉññğĺíššĥĥ");
    assert!(!list(false, None, BUILT_IN).iter().any(|l| l.code == PSEUDO));
    assert!(list(true, None, BUILT_IN).iter().any(|l| l.code == PSEUDO));
}

#[test]
fn set_language_in_a_test_switches_only_its_thread() {
    set_language(Some(PSEUDO), true);
    assert_ne!(t!("common-cancel"), "Cancel");
    std::thread::spawn(|| assert_eq!(t!("common-cancel"), "Cancel")).join().unwrap();
    set_language(None, false);
    assert_eq!(t!("common-cancel"), "Cancel");
}
