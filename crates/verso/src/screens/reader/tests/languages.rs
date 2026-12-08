//! Book languages: the detected language and the languages online
//! lookups use.

use super::*;

#[test]
fn the_detected_language_is_saved_and_used_for_lookups() {
    use crate::library::language::{DETECTOR_VERSION, DetectedLanguage};
    let theme = Theme::for_dpi(150);
    let (mut r, _commands) = test_reader("language-detection");
    let dir = tempfile::tempdir().unwrap();
    let wait = |r: &mut Reader| {
        let deadline = Instant::now() + Duration::from_secs(5);
        while r.language.running() {
            assert!(Instant::now() < deadline, "detection didn't finish");
            std::thread::sleep(Duration::from_millis(2));
            test_cx(&theme, |cx| r.on_background(cx));
        }
    };
    // A German book tagged English.
    let path = dir.path().join("german.epub");
    crate::library::epub::tests::fixture(
        &path,
        r#"<package><metadata/><manifest><item id="a" href="a.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="a"/></spine></package>"#,
        &[("OPS/a.xhtml", format!("<html><body><p>{}</p></body></html>", crate::library::language::tests::GERMAN.repeat(3)).as_bytes())],
    )
    .unwrap();
    r.language.tag = "en".into();
    r.book_path = Some(path.clone());
    assert_eq!(r.book_language(), "en");
    r.start_language_detection();
    wait(&mut r);
    assert_eq!(r.book_language(), "de");
    r.persistence.flush().unwrap();
    let saved = r.store.book("book").language.unwrap();
    assert_eq!(saved, DetectedLanguage { code: "de".into(), reliable: true, version: DETECTOR_VERSION });
    // A current result isn't detected again; an older detector's is.
    r.start_language_detection();
    assert!(!r.language.running());
    r.detected_language(Some(DetectedLanguage { version: DETECTOR_VERSION - 1, ..saved }));
    assert_eq!(r.book_language(), "en");
    r.start_language_detection();
    assert!(r.language.running());
    wait(&mut r);
    assert_eq!(r.book_language(), "de");
    // An unreadable book keeps its tag and stores nothing.
    let (mut r, _commands) = test_reader("language-unreadable");
    let broken = dir.path().join("broken.epub");
    std::fs::write(&broken, b"not an EPUB").unwrap();
    r.language.tag = "fr".into();
    r.book_path = Some(broken);
    r.start_language_detection();
    wait(&mut r);
    assert_eq!(r.book_language(), "fr");
    r.persistence.flush().unwrap();
    assert!(r.store.book("book").language.is_none());
    for name in ["language-detection", "language-unreadable"] {
        let _ = std::fs::remove_dir_all(std::env::temp_dir().join(format!("verso-{name}-{}", std::process::id())));
    }
}

#[test]
fn online_lookups_use_the_saved_languages() {
    let (mut r, _commands) = test_reader("online-languages");
    let languages = |r: &Reader| {
        let languages = r.online_languages(&r.store.book(&r.id), &r.store.settings());
        (languages.wikipedia.code(), languages.target)
    };
    r.language.tag = "x-klingon".into();
    assert_eq!(languages(&r), ("en", None), "no such Wikipedia; nothing chosen");
    r.language.tag = "nb-NO".into();
    assert_eq!(languages(&r), ("no", None));
    // Saved: the Wikipedia with the book, the target with the settings.
    let state = BookState { wikipedia_language: Some("fr".into()), ..r.store.book("book") };
    r.store.save_book("book", &state).unwrap();
    let settings = Settings { translate_language: Some("de".into()), ..r.store.settings() };
    r.store.save_settings(&settings).unwrap();
    r.store = Store::at(std::env::temp_dir().join(format!("verso-online-languages-{}", std::process::id())));
    assert_eq!(languages(&r), ("fr", Some("de")));
    // The card's language list saves it: the book's own comes first.
    let offline = || Ok(crate::platform::wifi::Link::Off);
    let service = crate::online::Service::for_test("http://127.0.0.1:9", Duration::ZERO, Box::new(offline));
    r.store = r.store.clone().with_online(service);
    let theme = Theme::for_dpi(150);
    test_cx(&theme, |cx| r.lookup("word", Tab::Wikipedia, cx));
    for point in [Lookup::edition_point as fn(&Lookup) -> _, |lookup| lookup.choice_point(0)] {
        let Overlay::Lookup(lookup) = &r.overlay else { panic!("no lookup") };
        let p = point(lookup);
        test_cx(&theme, |cx| {
            r.on_gesture(Gesture::Down(p), cx);
            r.on_gesture(Gesture::Tap(p), cx);
        });
    }
    assert_eq!(r.store.book("book").wikipedia_language.as_deref(), Some("no"));
    assert!(matches!(&r.overlay, Overlay::Lookup(_)));
    // Translate's first choice is saved for every book. Nynorsk can't be it.
    let settings = Settings { translate_language: Some("nn".into()), ..r.store.settings() };
    r.store.save_settings(&settings).unwrap();
    assert_eq!(languages(&r).1, None);
    test_cx(&theme, |cx| r.lookup("word", Tab::Translate, cx));
    let Overlay::Lookup(lookup) = &r.overlay else { panic!("no lookup") };
    let p = lookup.list_point(0);
    test_cx(&theme, |cx| {
        r.on_gesture(Gesture::Down(p), cx);
        r.on_gesture(Gesture::Tap(p), cx);
    });
    assert_eq!(r.store.settings().translate_language.as_deref(), Some("en"));
    assert_eq!(languages(&r).1, Some("en"));
    assert!(matches!(&r.overlay, Overlay::Lookup(_)));
}

#[test]
fn detected_rtl_language_relayouts_in_full_and_defers_while_trying_text() {
    use crate::document::TextShaping;
    let theme = Theme::for_dpi(150);
    let dir = tempfile::tempdir().unwrap();
    let arabic = "في قديم الزمان كانت هناك مدينة كبيرة يزورها المسافرون من كل مكان لقراءة الكتب والمخطوطات القديمة. ";
    let epub_path = dir.path().join("arabic.epub");
    crate::library::epub::tests::fixture(
        &epub_path,
        r#"<package><metadata/><manifest><item id="a" href="a.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="a"/></spine></package>"#,
        &[("OPS/a.xhtml", format!("<html><body><p>{}</p></body></html>", arabic.repeat(4)).as_bytes())],
    )
    .unwrap();

    let wait = |r: &mut Reader| {
        let deadline = Instant::now() + Duration::from_secs(5);
        while r.language.running() {
            assert!(Instant::now() < deadline, "detection didn't finish");
            std::thread::sleep(Duration::from_millis(2));
            test_cx(&theme, |cx| r.on_background(cx));
        }
    };

    // 1. Untagged Arabic book opened in Light relayouts in Full as soon as detection finishes.
    let (mut r, commands) = test_reader("rtl-relayout-idle");
    r.layout = LayoutState::Idle { trying: false };
    r.book_path = Some(epub_path.clone());
    r.start_language_detection();
    wait(&mut r);
    assert_eq!(r.book_language(), "ar");
    let layout = commands.try_iter().find_map(|c| match c {
        Command::Layout { shaping, language, preview: false, .. } => Some((shaping, language)),
        _ => None,
    });
    assert_eq!(layout, Some((Some(TextShaping::Full), Some("ar".into()))));

    // 2. While trying text settings, the Full relayout is deferred until close_text().
    let (mut r, commands) = test_reader("rtl-relayout-trying");
    r.layout = LayoutState::Idle { trying: false };
    r.book_path = Some(epub_path);
    r.overlay =
        Overlay::Text(Box::new(crate::screens::text_sheet::TextSheet::new(&theme, r.screen, &r.settings.typography)));
    assert!(r.trying_text());
    r.start_language_detection();
    wait(&mut r);
    assert!(commands.try_iter().all(|c| !matches!(c, Command::Layout { .. })), "deferred while trying_text()");
    assert!(r.language.pending_shaping_relayout);
    r.close_text();
    let layout = commands.try_iter().find_map(|c| match c {
        Command::Layout { shaping, language, preview: false, .. } => Some((shaping, language)),
        _ => None,
    });
    assert_eq!(layout, Some((Some(TextShaping::Full), Some("ar".into()))));

    for name in ["rtl-relayout-idle", "rtl-relayout-trying"] {
        let _ = std::fs::remove_dir_all(std::env::temp_dir().join(format!("verso-{name}-{}", std::process::id())));
    }
}
