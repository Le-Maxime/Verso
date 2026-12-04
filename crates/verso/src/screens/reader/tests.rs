use super::*;
use crate::document::thread::ImageRequest;
use crate::stats::tracker::PageMark;
use crate::store::BookState;

fn with_bars(top: bool, bottom: bool) -> Settings {
    let mut settings = Settings::default();
    settings.page_layout.top.on = top;
    settings.page_layout.bottom.on = bottom;
    if !bottom {
        // The default line would stay on its own.
        settings.page_layout.progress = crate::page_layout::ProgressLine::Off;
    }
    settings
}

fn test_reader(name: &str) -> (Reader, std::sync::mpsc::Receiver<Command>) {
    let (worker, commands) = Worker::recording_stub();
    let reader = Reader::new(
        Rect::new(0, 0, 600, 800),
        Rc::new(worker),
        Store::at(std::env::temp_dir().join(format!("verso-{name}-{}", std::process::id()))),
        "book".into(),
        1,
        with_bars(false, false),
        vec![],
        Position::default(),
    );
    (reader, commands)
}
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
fn test_page(generation: u64, number: usize) -> Arc<Page> {
    Arc::new(Page {
        generation,
        number,
        part: 0,
        parts: 1,
        color: crate::gfx::ColorMode::Gray8,
        pixels: vec![255; 600 * 800].into(),
        position: Position(format!("page-{number}")),
        progress: 0,
        offset: None,
        images: false,
        annotation_revision: 0,
        contrast: 0,
        dark: false,
        annotations: vec![],
        painted: vec![],
        links: vec![],
        image_rects: vec![],
    })
}
fn test_cx(theme: &Theme, f: impl FnOnce(&mut EventCx)) {
    f(&mut EventCx {
        theme,
        screen: Rect::new(0, 0, 600, 800),
        now: Instant::now(),
        toast: &mut None,
        forced: &mut vec![],
        needs_redraw: &mut false,
        battery: None,
        dark: false,
    });
}

/// Page `number` of a book with 600 characters per page.
fn text_page(number: usize) -> Arc<Page> {
    let mut page = (*test_page(1, number)).clone();
    page.offset = Some(number as u64 * 600);
    Arc::new(page)
}
fn at(now: Instant, theme: &Theme, f: impl FnOnce(&mut EventCx)) {
    f(&mut EventCx {
        theme,
        screen: Rect::new(0, 0, 600, 800),
        now,
        toast: &mut None,
        forced: &mut vec![],
        needs_redraw: &mut false,
        battery: None,
        dark: false,
    });
}

#[test]
fn forward_turns_measure_reading_speed_and_it_is_saved_and_carried_over() -> anyhow::Result<()> {
    use crate::geom::Point;
    let theme = Theme::for_dpi(150);
    let (mut r, _commands) = test_reader("reading-speed");
    let store = r.store.clone();
    r.reading_speed(None, None);
    r.pages = 40;
    r.laying_out = false;
    let start = Instant::now();
    let mut clock = start;
    // Taps 30 s apart unless said otherwise; each turn reads 600 characters.
    let mut tap = |r: &mut Reader, x: i32, wait: u64| {
        clock += Duration::from_secs(wait);
        let next = if x > 400 { r.target + 1 } else { r.target.saturating_sub(1) };
        r.cache.insert(text_page(next), (r.target, 0));
        at(clock, &theme, |cx| {
            r.on_gesture(Gesture::Tap(Point::new(x, 400)), cx);
        });
        r.after_present();
    };
    at(start, &theme, |cx| r.receive(Reply::Page(text_page(0)), cx));
    for _ in 0..4 {
        tap(&mut r, 550, 30);
    }
    assert_eq!(r.bars.speed.value(), None, "four samples aren't enough");
    tap(&mut r, 550, 30);
    assert_eq!(r.bars.speed.value(), Some(20.0));
    assert_eq!(r.bars.speed.samples, 5);
    // Skimming and stepping away aren't samples.
    tap(&mut r, 550, 1);
    tap(&mut r, 550, 600);
    assert_eq!(r.bars.speed.samples, 5);
    // The menu interrupts the page shown under it.
    tap(&mut r, 550, 30);
    assert_eq!(r.bars.speed.samples, 6);
    test_cx(&theme, |cx| {
        r.on_gesture(Gesture::Tap(Point::new(300, 400)), cx);
    });
    assert!(matches!(r.overlay, Overlay::Menu(_)));
    r.overlay = Overlay::None;
    tap(&mut r, 550, 30);
    assert_eq!(r.bars.speed.samples, 6, "the page under the menu isn't timed");
    // Back and forward again re-reads: no sample until a new page is read.
    tap(&mut r, 50, 30);
    tap(&mut r, 550, 30);
    assert_eq!(r.bars.speed.samples, 6);
    tap(&mut r, 550, 30);
    assert_eq!(r.bars.speed.samples, 7);
    // Sleep interrupts too.
    r.on_sleep();
    tap(&mut r, 550, 30);
    assert_eq!(r.bars.speed.samples, 7);

    // Saved with the position, without an extra write per turn.
    r.flush_position()?;
    let saved = store.book("book").reading_speed.expect("speed saved with the position");
    assert_eq!(saved, r.bars.speed);
    // Sleep wrote the global average; closing writes it again only after new samples.
    tap(&mut r, 550, 30);
    r.close()?;
    drop(r);
    let global = store.reading_speed().expect("carried over to other books");
    assert_eq!(global, store.book("book").reading_speed.unwrap());

    // Another book starts from it, and adding a sample grows the global
    // sample count rather than resetting it to the book's seeded count.
    let (mut other, _) = test_reader("reading-speed");
    other.reading_speed(store.book("other").reading_speed, store.reading_speed());
    assert_eq!(other.bars.speed.value(), Some(20.0));
    assert_eq!(other.bars.speed.samples, crate::reader::speed::ESTABLISHED);
    other.pages = 40;
    other.laying_out = false;
    at(clock, &theme, |cx| other.receive(Reply::Page(text_page(0)), cx));
    other.cache.insert(text_page(1), (0, 0));
    at(clock + Duration::from_secs(30), &theme, |cx| {
        other.on_gesture(Gesture::Tap(Point::new(550, 400)), cx);
    });
    other.after_present();
    other.close()?;
    drop(other);
    assert_eq!(store.reading_speed().unwrap().samples, global.samples + 1);
    std::fs::remove_dir_all(std::env::temp_dir().join(format!("verso-reading-speed-{}", std::process::id())))?;
    Ok(())
}

#[test]
fn only_the_bare_page_is_timed_and_closing_writes_the_sitting() -> anyhow::Result<()> {
    use crate::geom::Point;
    let theme = Theme::for_dpi(150);
    let (mut r, _commands) = test_reader("reading-stats");
    let store = r.store.clone();
    r.pages = 40;
    r.laying_out = false;
    let start = Instant::now();
    let unix = crate::update::unix_now();
    let moment = |secs: u64| Moment { mono: start + Duration::from_secs(secs), unix: unix + secs };
    let close_menu = |r: &mut Reader| r.overlay = Overlay::None;
    at(start, &theme, |cx| r.receive(Reply::Page(text_page(0)), cx));
    r.track_reading(moment(0));
    // The menu, then the Top Drawer (or a prompt) over the page.
    test_cx(&theme, |cx| {
        r.on_gesture(Gesture::Tap(Point::new(300, 400)), cx);
    });
    assert!(matches!(r.overlay, Overlay::Menu(_)));
    r.track_reading(moment(20));
    close_menu(&mut r);
    r.track_reading(moment(30));
    r.covered = true;
    r.track_reading(moment(50));
    r.covered = false;
    r.track_reading(moment(60));
    // A turn counts the page once; then the last page until close.
    r.cache.insert(text_page(1), (r.target, 0));
    at(start + Duration::from_secs(90), &theme, |cx| {
        r.on_gesture(Gesture::Tap(Point::new(550, 400)), cx);
    });
    r.track_reading(moment(90));
    r.stats.stop(moment(120));
    r.close()?;
    let stats = store.book("book").stats.expect("written on close");
    assert_eq!((stats.read_secs, stats.read_pages, stats.sessions), (20 + 20 + 30 + 30, 2, 1));
    assert_eq!(stats.read_chars, 0, "the first page was interrupted");
    drop(r);
    remove_store("reading-stats");
    Ok(())
}

fn koreader_progress(position: &str) -> crate::koreader::Progress {
    crate::koreader::Progress {
        position: Position(position.into()),
        percent: 0.6,
        status: crate::koreader::Status::Reading,
        modified: 1_763_800_000,
        status_day: None,
    }
}
/// A reader waiting for the KOReader check, its book open on page 1.
fn koreader_reader(name: &str, theme: &Theme) -> (Reader, std::sync::mpsc::Receiver<Command>) {
    let (mut r, commands) = test_reader(name);
    r.koreader = koreader::Check::new(&BookState::default(), true);
    test_cx(theme, |cx| {
        r.receive(
            Reply::Opened {
                generation: 1,
                metadata: Metadata::default(),
                toc: vec![],
                page_map: Default::default(),
                pages: 20,
                current: 0,
                part: 0,
                pdf: None,
                lost: false,
            },
            cx,
        );
        r.receive(Reply::Page(test_page(1, 0)), cx);
    });
    (r, commands)
}
fn locate_sent(commands: &std::sync::mpsc::Receiver<Command>) -> Option<(LocateRequest, Position)> {
    commands.try_iter().find_map(|c| match c {
        Command::Locate { request, position } => Some((request, position)),
        _ => None,
    })
}
fn koreader_seen(r: &mut Reader) -> Option<crate::koreader::Seen> {
    r.persistence.flush().unwrap();
    r.store.book("book").koreader_seen
}
fn draw_reader(r: &mut Reader, theme: &Theme) {
    use crate::gfx::{Canvas, IconRenderer, TextRenderer};
    let (mut canvas, mut text, mut icons) = (Canvas::new(600, 800), TextRenderer::new(), IconRenderer::default());
    let mut hints = vec![];
    r.draw(&mut DrawCx::new(&mut canvas, &mut text, &mut icons, theme, &mut hints));
}
fn tap_at(r: &mut Reader, theme: &Theme, p: crate::geom::Point) {
    test_cx(theme, |cx| {
        r.on_gesture(Gesture::Down(p), cx);
        r.on_gesture(Gesture::Tap(p), cx);
    });
}
fn remove_store(name: &str) {
    let _ = std::fs::remove_dir_all(std::env::temp_dir().join(format!("verso-{name}-{}", std::process::id())));
}

#[test]
fn koreader_card_offers_a_newer_position_and_stay_here_records_it() {
    let theme = Theme::for_dpi(150);
    let (mut r, commands) = koreader_reader("koreader-stay", &theme);
    assert!(r.busy(), "waiting for the I/O thread");
    r.koreader_checked(Ok(Some((crate::koreader::OnOpen::Offer, koreader_progress("/k")))));
    let (request, position) = locate_sent(&commands).expect("the book thread is asked for the page");
    assert_eq!((request.generation, position.0.as_str()), (1, "/k"));
    assert!(r.busy() && r.koreader.card().is_none());
    test_cx(&theme, |cx| r.receive(Reply::Located { request, found: Some((9, 4500)) }, cx));
    let card = r.koreader.card().expect("the card is up");
    assert_eq!(card.title, "KOReader: p. 10 · 45%");
    assert!(card.detail.ends_with("ahead of this page"), "{}", card.detail);
    assert!(!r.busy());
    assert!(r.koreader_card_visible());
    // The card covers the page: nothing is timed under it.
    let at = Moment::now();
    r.track_reading(at);
    r.stats.stop(Moment { mono: at.mono + Duration::from_secs(30), unix: at.unix + 30 });
    assert!(r.stats.sittings().is_empty());
    draw_reader(&mut r, &theme);
    let (stay, _) = r.koreader.card().unwrap().buttons();
    tap_at(&mut r, &theme, stay.center());
    assert!(r.koreader.card().is_none());
    assert_eq!(r.shown.as_ref().unwrap().number, 0, "staying here");
    assert!(commands.try_iter().all(|c| !matches!(c, Command::Position { .. })));
    assert_eq!(koreader_seen(&mut r), Some(koreader_progress("/k").seen()));
    remove_store("koreader-stay");
}

#[test]
fn koreader_card_go_there_jumps_with_the_way_back() {
    let theme = Theme::for_dpi(150);
    let (mut r, commands) = koreader_reader("koreader-go", &theme);
    r.koreader_checked(Ok(Some((crate::koreader::OnOpen::Offer, koreader_progress("/k")))));
    let (request, _) = locate_sent(&commands).unwrap();
    test_cx(&theme, |cx| r.receive(Reply::Located { request, found: Some((9, 4500)) }, cx));
    let (_, go) = r.koreader.card().unwrap().buttons();
    tap_at(&mut r, &theme, go.center());
    assert!(r.koreader.card().is_none());
    let (position, jump) = commands
        .try_iter()
        .find_map(|c| match c {
            Command::Position { position, jump, .. } => Some((position, jump)),
            _ => None,
        })
        .expect("Go there jumps");
    assert_eq!(position.0, "/k");
    test_cx(&theme, |cx| r.receive(Reply::Jumped { jump, page: test_page(1, 9) }, cx));
    assert_eq!(r.shown.as_ref().unwrap().number, 9);
    assert!(r.back_visible());
    assert_eq!(r.back_label(), "Back to p. 1");
    assert_eq!(koreader_seen(&mut r), Some(koreader_progress("/k").seen()));
    remove_store("koreader-go");
}

#[test]
fn koreader_page_turns_before_and_after_the_reply() {
    use crate::geom::Point;
    let theme = Theme::for_dpi(150);
    // Before: nothing shown and nothing recorded, so the next open asks again.
    let (mut r, commands) = koreader_reader("koreader-turn-before", &theme);
    r.koreader_checked(Ok(Some((crate::koreader::OnOpen::Offer, koreader_progress("/k")))));
    let (request, _) = locate_sent(&commands).unwrap();
    r.cache.insert(test_page(1, 1), (0, 0));
    tap_at(&mut r, &theme, Point::new(590, 400));
    assert_eq!(r.shown.as_ref().unwrap().number, 1);
    test_cx(&theme, |cx| r.receive(Reply::Located { request, found: Some((9, 4500)) }, cx));
    assert!(r.koreader.card().is_none() && !r.busy());
    assert_eq!(koreader_seen(&mut r), None);
    remove_store("koreader-turn-before");
    // After: the card is up, and a page turn counts as Stay here.
    let (mut r, commands) = koreader_reader("koreader-turn-after", &theme);
    r.koreader_checked(Ok(Some((crate::koreader::OnOpen::Offer, koreader_progress("/k")))));
    let (request, _) = locate_sent(&commands).unwrap();
    test_cx(&theme, |cx| r.receive(Reply::Located { request, found: Some((9, 4500)) }, cx));
    assert!(r.koreader.card().is_some());
    r.cache.insert(test_page(1, 1), (0, 0));
    tap_at(&mut r, &theme, Point::new(590, 400));
    assert_eq!(r.shown.as_ref().unwrap().number, 1, "the page still turns");
    assert!(r.koreader.card().is_none());
    assert_eq!(koreader_seen(&mut r), Some(koreader_progress("/k").seen()));
    remove_store("koreader-turn-after");
    // A page button, and the menu, count as Stay here too.
    let (mut r, commands) = koreader_reader("koreader-menu", &theme);
    r.koreader_checked(Ok(Some((crate::koreader::OnOpen::Offer, koreader_progress("/k")))));
    let (request, _) = locate_sent(&commands).unwrap();
    test_cx(&theme, |cx| r.receive(Reply::Located { request, found: Some((9, 4500)) }, cx));
    tap_at(&mut r, &theme, Point::new(300, 400));
    assert!(matches!(r.overlay, Overlay::Menu(_)) && r.koreader.card().is_none());
    assert_eq!(koreader_seen(&mut r), Some(koreader_progress("/k").seen()));
    remove_store("koreader-menu");
}

#[test]
fn koreader_positions_without_a_card_are_recorded() {
    let theme = Theme::for_dpi(150);
    // The same page, and a position that isn't in the book.
    for (name, found) in [("koreader-same-page", Some((0, 0))), ("koreader-not-in-book", None)] {
        let (mut r, commands) = koreader_reader(name, &theme);
        r.koreader_checked(Ok(Some((crate::koreader::OnOpen::Offer, koreader_progress("/k")))));
        let (request, _) = locate_sent(&commands).unwrap();
        test_cx(&theme, |cx| r.receive(Reply::Located { request, found }, cx));
        assert!(r.koreader.card().is_none() && !r.busy(), "{name}");
        assert_eq!(koreader_seen(&mut r), Some(koreader_progress("/k").seen()), "{name}");
        remove_store(name);
    }
    // Exactly where Verso opened: recorded without asking the book thread.
    let (mut r, commands) = koreader_reader("koreader-record", &theme);
    r.koreader_checked(Ok(Some((crate::koreader::OnOpen::Record, koreader_progress("page-0")))));
    assert!(locate_sent(&commands).is_none() && !r.busy());
    assert_eq!(koreader_seen(&mut r), Some(koreader_progress("page-0").seen()));
    remove_store("koreader-record");
    // A relayout before the reply drops the check: nothing recorded.
    let (mut r, commands) = koreader_reader("koreader-relayout", &theme);
    r.koreader_checked(Ok(Some((crate::koreader::OnOpen::Offer, koreader_progress("/k")))));
    let (request, _) = locate_sent(&commands).unwrap();
    r.changed();
    assert!(!r.koreader.busy());
    test_cx(&theme, |cx| r.receive(Reply::Located { request, found: Some((9, 4500)) }, cx));
    assert!(r.koreader.card().is_none());
    assert_eq!(koreader_seen(&mut r), None);
    remove_store("koreader-relayout");
    // The read arriving before the book opens waits for it.
    let (mut r, commands) = test_reader("koreader-early");
    r.koreader = koreader::Check::new(&BookState::default(), true);
    r.koreader_checked(Ok(Some((crate::koreader::OnOpen::Offer, koreader_progress("/k")))));
    assert!(locate_sent(&commands).is_none() && r.busy());
    test_cx(&theme, |cx| {
        r.receive(
            Reply::Opened {
                generation: 1,
                metadata: Metadata::default(),
                toc: vec![],
                page_map: Default::default(),
                pages: 20,
                current: 0,
                part: 0,
                pdf: None,
                lost: false,
            },
            cx,
        )
    });
    assert!(locate_sent(&commands).is_some());
    remove_store("koreader-early");
}

#[test]
fn an_imported_position_not_in_the_book_says_so() {
    let theme = Theme::for_dpi(150);
    let opened = |lost| Reply::Opened {
        generation: 1,
        metadata: Metadata::default(),
        toc: vec![],
        page_map: Default::default(),
        pages: 20,
        current: 0,
        part: 0,
        pdf: None,
        lost,
    };
    let toast_for = |saved: &BookState, lost: bool| {
        let (mut r, _commands) = test_reader("koreader-lost");
        r.koreader = koreader::Check::new(saved, false);
        let mut toast = None;
        r.receive(
            opened(lost),
            &mut EventCx {
                theme: &theme,
                screen: Rect::new(0, 0, 600, 800),
                now: Instant::now(),
                toast: &mut toast,
                forced: &mut vec![],
                needs_redraw: &mut false,
                battery: None,
                dark: false,
            },
        );
        toast.map(|t| t.text)
    };
    let imported = BookState {
        position: Position("/k".into()),
        koreader_seen: Some(koreader_progress("/k").seen()),
        ..Default::default()
    };
    assert_eq!(toast_for(&imported, true).as_deref(), Some(koreader::LOST));
    assert_eq!(toast_for(&imported, false), None, "found");
    let own = BookState { position: Position("/v".into()), ..imported.clone() };
    assert_eq!(toast_for(&own, true), None, "Verso's own position falls back quietly, as before");
    remove_store("koreader-lost");
}

#[test]
fn the_koreader_check_runs_on_the_io_thread_only_when_the_setting_is_on() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Book.epub");
    std::fs::write(&path, b"book bytes").unwrap();
    std::fs::create_dir(dir.path().join("Book.sdr")).unwrap();
    std::fs::write(dir.path().join("Book.sdr/metadata.epub.lua"), "return { last_xpointer = '/k' }").unwrap();
    for on in [false, true] {
        let name = format!("koreader-setting-{on}");
        let (mut r, _commands) = test_reader(&name);
        r.settings.koreader_progress = on;
        let mut book = crate::library::selection_tests::book(1);
        book.path = path.clone();
        r.annotations(book, &BookState::default());
        assert_eq!(r.koreader.busy(), on);
        // Everything the I/O thread sends up to the annotations it loads.
        let mut replies = vec![];
        let deadline = Instant::now() + Duration::from_secs(5);
        while !replies.iter().any(|r| matches!(r, crate::annotations::worker::Reply::Loaded(_))) {
            assert!(Instant::now() < deadline, "the I/O thread didn't load");
            replies.extend(r.annotations.service.as_ref().unwrap().drain());
            std::thread::sleep(Duration::from_millis(2));
        }
        let checked = replies.iter().find_map(|r| match r {
            crate::annotations::worker::Reply::Koreader(result) => Some(result.clone()),
            _ => None,
        });
        if on {
            let (found, progress) = checked.expect("checked first").unwrap().unwrap();
            assert_eq!((found, progress.position.0.as_str()), (crate::koreader::OnOpen::Offer, "/k"));
            assert!(matches!(replies[0], crate::annotations::worker::Reply::Koreader(_)));
        } else {
            assert!(checked.is_none(), "off: the sidecar isn't looked at");
        }
        drop(r);
        remove_store(&name);
    }
}

#[test]
fn jumps_offer_one_tap_back_until_the_next_page_turn() {
    use crate::document::TocEntry;
    use crate::geom::Point;
    use crate::gfx::{Canvas, IconRenderer, TextRenderer};
    let theme = Theme::for_dpi(150);
    let (mut r, commands) = test_reader("jump-back");
    r.pages = 20;
    r.laying_out = false;
    let entry = |title: &str, page: usize| TocEntry {
        title: title.into(),
        level: 1,
        page,
        position: Position(format!("page-{page}")),
    };
    r.toc = vec![entry("One", 0), entry("Nine", 9)];
    r.shown = Some(test_page(1, 3));
    r.target = 3;
    let (mut canvas, mut text, mut icons) = (Canvas::new(600, 800), TextRenderer::new(), IconRenderer::default());
    let mut draw = |r: &mut Reader| {
        let mut hints = vec![];
        r.draw(&mut DrawCx::new(&mut canvas, &mut text, &mut icons, &theme, &mut hints));
        r.back_rect
    };
    // The book thread locates the latest jump and sends its page.
    let arrive = |r: &mut Reader, page: usize| {
        let jump = commands
            .try_iter()
            .filter_map(|c| match c {
                Command::Position { jump, .. } => Some(jump),
                _ => None,
            })
            .last()
            .expect("a jump was sent");
        test_cx(&theme, |cx| r.receive(Reply::Jumped { jump, page: test_page(1, page) }, cx));
    };
    let tap = |r: &mut Reader, p: crate::geom::Point| {
        test_cx(&theme, |cx| {
            r.on_gesture(Gesture::Down(p), cx);
            r.on_gesture(Gesture::Tap(p), cx);
        })
    };
    assert!(draw(&mut r).is_empty(), "nothing extra while reading");

    // A Contents jump: the pill names the page and chapter left behind.
    test_cx(&theme, |cx| r.jump_away(None, Position("page-9".into()), cx));
    assert!(!r.back_visible(), "not before the jump arrives");
    arrive(&mut r, 9);
    assert_eq!(r.back_label(), "Back to p. 4 · One");
    let pill = draw(&mut r);
    assert!(!pill.is_empty() && pill.bottom() <= 800);

    // A second jump before reading on keeps the first place.
    test_cx(&theme, |cx| r.jump_away(None, Position("page-12".into()), cx));
    arrive(&mut r, 12);
    assert_eq!(r.back.as_ref().map(|o| o.page), Some(3));
    // Hidden under overlays.
    test_cx(&theme, |cx| r.menu(cx));
    assert!(draw(&mut r).is_empty());
    r.overlay = Overlay::None;
    let pill = draw(&mut r);

    // Tapping it goes back, and the pill is gone.
    tap(&mut r, pill.center());
    assert!(r.back.is_none());
    arrive(&mut r, 3);
    assert_eq!(r.shown.as_ref().unwrap().number, 3);
    assert!(draw(&mut r).is_empty());

    // The next page turn after a jump drops the offer.
    test_cx(&theme, |cx| r.jump_away(None, Position("page-9".into()), cx));
    arrive(&mut r, 9);
    assert!(!draw(&mut r).is_empty());
    r.cache.insert(test_page(1, 10), (9, 0));
    tap(&mut r, Point::new(590, 400));
    assert_eq!(r.shown.as_ref().unwrap().number, 10);
    assert!(r.back.is_none());
    assert!(draw(&mut r).is_empty());

    // Search hits keep their own Return on the search bar.
    test_cx(&theme, |cx| r.jump_away(None, Position("page-9".into()), cx));
    arrive(&mut r, 9);
    r.search_bar = Some(SearchBar::new(&theme, r.screen));
    assert!(draw(&mut r).is_empty());
}

#[test]
fn a_footnote_marker_opens_its_note_and_other_links_jump() {
    use crate::document::{Link, Note};
    use crate::geom::Point;
    use crate::gfx::{Canvas, IconRenderer, TextRenderer};
    let theme = Theme::for_dpi(150);
    let (mut r, commands) = test_reader("footnotes");
    r.pages = 20;
    r.laying_out = false;
    let mut page = (*test_page(1, 3)).clone();
    page.links = vec![(4, Rect::new(200, 300, 10, 12)), (7, Rect::new(100, 500, 200, 20))];
    let linked = Arc::new(page);
    r.shown = Some(linked.clone());
    r.target = 3;
    let tap = |r: &mut Reader, p: crate::geom::Point| {
        test_cx(&theme, |cx| {
            r.on_gesture(Gesture::Down(p), cx);
            r.on_gesture(Gesture::Tap(p), cx);
        })
    };
    let link_sent = || {
        commands.try_iter().find_map(|c| match c {
            Command::Link(request) => Some(request),
            _ => None,
        })
    };

    // Away from links a tap turns the page as before.
    r.cache.insert(test_page(1, 4), (3, 0));
    tap(&mut r, Point::new(590, 700));
    assert!(link_sent().is_none());
    assert_eq!(r.shown.as_ref().unwrap().number, 4);
    r.shown = Some(linked.clone());
    r.target = 3;

    // Just beside the small marker still follows it.
    tap(&mut r, Point::new(213, 306));
    let request = link_sent().expect("the marker is followed");
    assert_eq!((request.page, request.link), (3, 4));
    assert!(r.busy());
    let stale = LinkRequest { id: request.id + 1, ..request };
    test_cx(&theme, |cx| r.receive(Reply::Link { request: stale, result: Ok(None) }, cx));
    assert!(r.link_pending.is_some(), "another request's reply is ignored");
    let note = Note { label: "12".into(), html: "<div>The note.</div>".into() };
    let link = Link { target: Position("note-12".into()), note: Some(note) };
    test_cx(&theme, |cx| r.receive(Reply::Link { request, result: Ok(Some(link)) }, cx));
    assert!(matches!(r.overlay, Overlay::Footnote(_)));
    assert_eq!(r.target, 3, "the reading position stays");
    let (mut canvas, mut text, mut icons) = (Canvas::new(600, 800), TextRenderer::new(), IconRenderer::default());
    let mut hints = vec![];
    r.draw(&mut DrawCx::new(&mut canvas, &mut text, &mut icons, &theme, &mut hints));

    // Go to note jumps there and offers the way back.
    let Overlay::Footnote(sheet) = &r.overlay else { unreachable!() };
    let go = sheet.go_rect().center();
    tap(&mut r, go);
    assert!(matches!(r.overlay, Overlay::None));
    let (position, jump) = commands
        .try_iter()
        .find_map(|c| match c {
            Command::Position { position, jump, .. } => Some((position, jump)),
            _ => None,
        })
        .expect("go to note jumps");
    assert_eq!(position, Position("note-12".into()));
    test_cx(&theme, |cx| r.receive(Reply::Jumped { jump, page: test_page(1, 15) }, cx));
    assert_eq!(r.back.as_ref().map(|o| o.page), Some(3));

    // A cross-reference jumps at once.
    r.back = None;
    r.shown = Some(linked.clone());
    r.target = 3;
    tap(&mut r, Point::new(150, 510));
    let request = link_sent().expect("the link is followed");
    assert_eq!(request.link, 7);
    let link = Link { target: Position("chapter-2".into()), note: None };
    test_cx(&theme, |cx| r.receive(Reply::Link { request, result: Ok(Some(link)) }, cx));
    assert!(matches!(r.overlay, Overlay::None));
    assert!(
        commands
            .try_iter()
            .any(|c| matches!(c, Command::Position { position, .. } if position == Position("chapter-2".into())))
    );
    assert_eq!(r.back.as_ref().map(|o| o.page), Some(3));
}

#[test]
fn holding_a_picture_opens_the_viewer_before_text_selection() {
    use crate::document::{ViewerImage, ViewerPixels};
    use crate::geom::Point;
    use crate::platform::Update;
    let theme = Theme::for_dpi(150); // 8 mm is 47 px
    let (mut r, commands) = test_reader("image-viewer");
    r.pages = 20;
    r.laying_out = false;
    r.target = 3;
    let mut page = (*test_page(1, 3)).clone();
    let (picture, icon, strip) =
        (Rect::new(100, 100, 300, 200), Rect::new(100, 500, 30, 30), Rect::new(50, 600, 500, 20));
    page.image_rects = vec![picture, icon, strip];
    page.links = vec![(2, picture)];
    r.shown = Some(Arc::new(page));
    let mut forced = vec![];
    let mut play = |r: &mut Reader, gestures: &[Gesture]| {
        let mut cx = EventCx {
            theme: &theme,
            screen: r.screen,
            now: Instant::now(),
            toast: &mut None,
            forced: &mut forced,
            needs_redraw: &mut false,
            battery: None,
            dark: false,
        };
        for g in gestures {
            r.on_gesture(*g, &mut cx);
        }
        std::mem::take(cx.forced)
    };
    let hold =
        |p: Point| [Gesture::Down(p), Gesture::LongPress(p), Gesture::Move(Point::new(p.x + 40, p.y)), Gesture::End(p)];
    // (images asked for, selections asked for, links asked for)
    let sent = || {
        commands.try_iter().fold((vec![], 0, 0), |(mut images, selects, links), c| match c {
            Command::Image(request) => {
                images.push(request);
                (images, selects, links)
            }
            Command::Select { .. } => (images, selects + 1, links),
            Command::Link(_) => (images, selects, links + 1),
            _ => (images, selects, links),
        })
    };

    // A tap on a linked picture follows the link.
    play(&mut r, &[Gesture::Down(picture.center()), Gesture::Tap(picture.center())]);
    assert_eq!(sent(), (vec![], 0, 1));
    r.link_pending = None;
    // Holding text or a tiny inline icon selects; a thin wide strip opens.
    for (p, images) in [(Point::new(300, 750), 0), (icon.center(), 0), (strip.center(), 1)] {
        play(&mut r, &hold(p));
        let (sent_images, selects, _) = sent();
        assert_eq!((sent_images.len(), selects), (images, 1 - images), "{p:?}");
        r.selection.clear();
        r.image_pending = None;
    }
    // Holding the picture asks for it; the rest of the touch is spent.
    play(&mut r, &hold(picture.center()));
    let (images, selects, _) = sent();
    assert_eq!((images.len(), selects, r.busy()), (1, 0, true));
    assert_eq!((images[0].page, images[0].image), (3, 0));
    assert!(r.selection.selected.is_none() && !r.image_touch);
    // It opens full screen with a clean refresh, only for its own reply.
    let image = || Ok(ViewerImage { width: 40, height: 30, pixels: ViewerPixels::Gray8(vec![0; 1200]) });
    let clean = vec![Update { rect: r.screen, mode: RefreshMode::Clean }];
    let request = images[0];
    test_cx(&theme, |cx| r.receive(Reply::Image { request: ImageRequest { id: 99, ..request }, result: image() }, cx));
    assert!(matches!(r.overlay, Overlay::None) && r.image_pending.is_some());
    let mut cx_forced = vec![];
    let mut cx = EventCx {
        theme: &theme,
        screen: r.screen,
        now: Instant::now(),
        toast: &mut None,
        forced: &mut cx_forced,
        needs_redraw: &mut false,
        battery: None,
        dark: false,
    };
    r.receive(Reply::Image { request, result: image() }, &mut cx);
    assert_eq!(cx_forced, clean);
    let Overlay::ImageViewer(viewer) = &r.overlay else { panic!("the viewer is open") };
    let close = viewer.close_rect().center();
    draw_reader(&mut r, &theme);
    // × closes it with a clean refresh: the page holds the same picture.
    assert_eq!(play(&mut r, &[Gesture::Down(close), Gesture::Tap(close)]), clean);
    assert!(matches!(r.overlay, Overlay::None));
    assert_eq!(r.shown.as_ref().unwrap().number, 3);
    // Sleep, close and quit drop a request still waiting for its picture.
    r.image_pending = Some(request);
    r.stop_pending();
    assert!(r.image_pending.is_none());
    remove_store("image-viewer");
}

#[test]
fn bars_take_the_clock_and_battery_only_on_reader_redraws() {
    use crate::gfx::{Canvas, IconRenderer, TextRenderer};
    use crate::platform::Battery;
    let theme = Theme::for_dpi(150);
    let (mut r, _commands) = test_reader("live-bars");
    r.pages = 20;
    r.laying_out = false;
    r.shown = Some(test_page(1, 3));
    let (mut canvas, mut text, mut icons) = (Canvas::new(600, 800), TextRenderer::new(), IconRenderer::default());
    let mut draw = |r: &mut Reader, percent| {
        let mut hints = vec![];
        let mut cx = DrawCx::new(&mut canvas, &mut text, &mut icons, &theme, &mut hints);
        cx.battery = Some(Battery { percent, charging: false });
        r.draw(&mut cx);
    };
    draw(&mut r, 80);
    assert_eq!(r.bars.battery.map(|b| b.percent), Some(80));
    assert!(r.bars.clock.is_some());
    // A battery poll redraws the screen but the bars keep their value.
    draw(&mut r, 79);
    assert_eq!(r.bars.battery.map(|b| b.percent), Some(80));
    // Closing an overlay, a new page and wake take fresh values.
    r.overlay = Overlay::Text(Box::new(TextSheet::new(&theme, r.screen, &r.settings.typography)));
    draw(&mut r, 78);
    r.overlay = Overlay::None;
    draw(&mut r, 77);
    assert_eq!(r.bars.battery.map(|b| b.percent), Some(77));
    r.cache.insert(test_page(1, 4), (3, 0));
    test_cx(&theme, |cx| r.go(4, cx));
    draw(&mut r, 76);
    assert_eq!(r.bars.battery.map(|b| b.percent), Some(76));
    r.on_sleep();
    draw(&mut r, 75);
    assert_eq!(r.bars.battery.map(|b| b.percent), Some(75));
}

#[test]
fn failed_page_requests_retry_without_releasing_other_inflight_pages() {
    let (mut r, commands) = test_reader("page-retry");
    r.pages = 20;
    r.laying_out = false;
    r.target = 5;
    r.shown = Some(test_page(1, 5));
    r.cache.insert(test_page(1, 5), (5, 0));
    assert!(r.cache.request(4, 0));
    assert!(r.cache.request(6, 0));
    test_cx(&Theme::for_dpi(150), |cx| {
        r.go(6, cx);
        r.receive(Reply::PageFailed { generation: 0, number: 6, message: "stale".into() }, cx);
        assert!(!r.cache.request(6, 0), "a stale failure must not release this generation's request");
        r.receive(Reply::PageFailed { generation: 1, number: 6, message: "transient".into() }, cx);
        assert_eq!(r.target, 5);
        assert!(r.error.is_none() && cx.toast.is_some(), "over a shown page, a failure is only toasted");
        assert!(!r.cache.request(4, 0), "another in-flight page stays requested");
        assert!(commands.try_iter().next().is_none(), "errors do not automatically retry");
        r.go(6, cx);
        assert!(matches!(commands.try_recv(), Ok(Command::Page { generation: 1, number: 6, .. })));
        // A failed speculative page must not discard this retry's target.
        r.receive(Reply::PageFailed { generation: 1, number: 4, message: "prefetch".into() }, cx);
        assert_eq!(r.target, 6);
        assert!(r.cache.request(4, 0));
        r.receive(Reply::Page(test_page(1, 6)), cx);
        assert_eq!(r.shown.as_ref().unwrap().number, 6);
        assert!(r.error.is_none());
        // An engine error stays until the shown page draws again (after a
        // polarity change, say), and ends a resolution it dropped.
        r.annotations.resolving = true;
        r.receive(Reply::Error { generation: 1, message: "engine".into() }, cx);
        assert!(r.error.is_some() && !r.annotations.resolving);
        r.receive(Reply::Page(test_page(1, 6)), cx);
        assert!(r.error.is_none());
    });
}

#[test]
fn repagination_keeps_the_latest_stable_destination_and_disables_old_page_numbers() {
    let (mut r, commands) = test_reader("pending-navigation");
    let theme = Theme::for_dpi(150);
    r.pages = 20;
    r.laying_out = false;
    r.shown = Some(test_page(1, 0));
    r.layout_at = Some(Instant::now() + Duration::from_secs(1));
    r.cache.reset(2);
    test_cx(&theme, |cx| {
        assert!(r.jump_position(Some(9), Position("chapter".into()), cx));
        assert_eq!(r.pending_position, Some(Position("chapter".into())));
        r.menu(cx);
        let point = match &r.overlay {
            Overlay::Menu(menu) => menu.progress.rect().center(),
            _ => unreachable!(),
        };
        r.on_gesture(Gesture::Down(point), cx);
        r.on_gesture(Gesture::Tap(point), cx);
        if let Overlay::Menu(menu) = &r.overlay {
            assert!(!menu.progress.is_dragging());
            assert_eq!(menu.progress.value, 0.0, "old page control cannot move during layout");
        }
        cx.now += Duration::from_secs(2);
        r.on_tick(cx);
        assert!(r.laying_out);
        assert!(matches!(commands.try_recv(), Ok(Command::Layout { generation: 2, .. })));
        // A passage chosen during layout supersedes the earlier chapter.
        assert!(r.jump_position(None, Position("passage".into()), cx));
        r.receive(
            Reply::Opened {
                generation: 2,
                metadata: Metadata::default(),
                toc: vec![],
                page_map: Default::default(),
                pages: 40,
                current: 1,
                part: 0,
                pdf: None,
                lost: false,
            },
            cx,
        );
        assert!(commands.try_iter().all(|c| !matches!(c, Command::Position { .. })));
        r.receive(Reply::Page(test_page(2, 1)), cx);
        let jump = commands
            .try_iter()
            .find_map(|c| match c {
                Command::Position { generation, position, jump } => {
                    assert_eq!(generation, 2);
                    assert_eq!(position, Position("passage".into()));
                    Some(jump)
                }
                _ => None,
            })
            .expect("stable destination is located in the new layout");
        assert!(r.pending_position.is_none());
        r.receive(Reply::Jumped { jump, page: test_page(2, 25) }, cx);
        assert_eq!(r.shown.as_ref().unwrap().number, 25);
        assert_eq!(r.target, 25);
    });
}

#[test]
fn search_started_during_layout_debounce_is_reissued_after_layout() {
    let (mut r, commands) = test_reader("debounced-search");
    r.laying_out = false;
    r.search.start("chapter", 1, &r.worker);
    assert!(matches!(commands.try_recv(), Ok(Command::Search { request, .. }) if request.generation == 1));
    r.changed();
    test_cx(&Theme::for_dpi(150), |cx| {
        r.open_search(None, cx);
        let early = match commands.try_recv() {
            Ok(Command::Search { request, .. }) => request,
            _ => panic!("search should be requested during debounce"),
        };
        assert_eq!(early.generation, 2);
        cx.now += Duration::from_secs(1);
        r.on_tick(cx);
        assert!(matches!(commands.try_recv(), Ok(Command::Layout { generation: 2, .. })));
        assert!(matches!(commands.try_recv(), Ok(Command::Search { request, query })
            if request.generation == 2 && request.id > early.id && query == "chapter"));
    });
}

#[test]
fn in_flight_jump_survives_repagination() {
    let (mut r, commands) = test_reader("jump-layout-race");
    r.laying_out = false;
    r.pages = 20;
    r.shown = Some(test_page(1, 0));
    test_cx(&Theme::for_dpi(150), |cx| {
        r.jump_position(None, Position("chapter".into()), cx);
        let old_jump = match commands.try_recv() {
            Ok(Command::Position { generation: 1, jump, .. }) => jump,
            _ => panic!("initial jump missing"),
        };
        r.changed();
        assert_eq!(r.pending_position, Some(Position("chapter".into())));
        assert_eq!(r.jump, 0);
        r.receive(Reply::Jumped { jump: old_jump, page: test_page(1, 12) }, cx);
        assert_eq!(r.shown.as_ref().unwrap().number, 0);
        cx.now += Duration::from_secs(1);
        r.on_tick(cx);
        assert!(matches!(commands.try_recv(), Ok(Command::Layout { generation: 2, .. })));
        r.receive(
            Reply::Opened {
                generation: 2,
                metadata: Metadata::default(),
                toc: vec![],
                page_map: Default::default(),
                pages: 20,
                current: 0,
                part: 0,
                pdf: None,
                lost: false,
            },
            cx,
        );
        r.receive(Reply::Page(test_page(2, 0)), cx);
        let new_jump = commands.try_iter().find_map(|command| match command {
            Command::Position { generation: 2, position, jump } if position == Position("chapter".into()) => Some(jump),
            _ => None,
        });
        assert!(new_jump.is_some_and(|jump| jump > old_jump));
    });
}

#[test]
fn contents_opened_before_repagination_uses_positions_after_it_finishes() {
    let (mut r, commands) = test_reader("stale-contents");
    let theme = Theme::for_dpi(150);
    r.pages = 40;
    r.cache.reset(2);
    r.target = 0;
    r.shown = Some(test_page(2, 0));
    r.cache.insert(test_page(2, 1), (0, 0));
    let old_toc = vec![TocEntry { title: "Chapter".into(), level: 1, page: 1, position: Position("chapter".into()) }];
    r.overlay = Overlay::Contents(Box::new(Contents::new(&theme, r.screen, &old_toc, 0, r.pages)));
    r.laying_out = false; // The new layout has finished since opening Contents.
    let p = crate::geom::Point::new(300, theme.top_bar + theme.mm(2.0) + theme.row / 2);
    test_cx(&theme, |cx| {
        r.on_gesture(Gesture::Down(p), cx);
        r.on_gesture(Gesture::Tap(p), cx);
    });
    assert!(matches!(r.overlay, Overlay::None));
    assert_eq!(r.shown.as_ref().unwrap().number, 0, "old page 1 must not use the new cached page 1");
    assert!(
        matches!(commands.try_recv(), Ok(Command::Position { generation: 2, position: Position(p), .. }) if p == "chapter")
    );
}

#[test]
fn contents_opened_while_book_is_opening_populates_when_opened_arrives() {
    let (mut r, commands) = test_reader("early-contents");
    let theme = Theme::for_dpi(150);
    // Initial open hasn't finished yet: pages is 0 and toc is empty.
    assert_eq!(r.pages, 0);
    r.overlay = Overlay::Contents(Box::new(Contents::new(&theme, r.screen, &r.toc, r.target, r.pages)));
    let toc = vec![TocEntry { title: "Chapter 1".into(), level: 1, page: 2, position: Position("ch1".into()) }];
    let p = crate::geom::Point::new(300, theme.top_bar + theme.mm(2.0) + theme.row / 2);
    test_cx(&theme, |cx| {
        r.receive(
            Reply::Opened {
                generation: r.cache.generation,
                metadata: Metadata::default(),
                toc,
                page_map: Default::default(),
                pages: 10,
                current: 0,
                part: 0,
                pdf: None,
                lost: false,
            },
            cx,
        );
        r.laying_out = false;
        r.on_gesture(Gesture::Down(p), cx);
        r.on_gesture(Gesture::Tap(p), cx);
    });
    assert!(matches!(r.overlay, Overlay::None));
    assert!(
        matches!(commands.try_recv(), Ok(Command::Position { position: Position(pos), .. }) if pos == "ch1"),
        "tapping the populated row jumps to the chapter"
    );
}

#[test]
fn text_settings_errors_survive_rendering_and_retry_without_overwriting_other_settings() -> anyhow::Result<()> {
    let (mut r, _commands) = test_reader("text-settings-retry");
    let root = r.store.dictionary_preferences().parent().unwrap().to_owned();
    let path = root.join("settings.json");
    std::fs::create_dir_all(&path)?; // Atomic file replacement must fail.
    r.laying_out = false;
    r.settings.typography.size_pt += 2.0;
    r.changed();
    assert!(r.settings_save_pending);
    test_cx(&Theme::for_dpi(150), |cx| {
        cx.now += Duration::from_secs(1);
        r.on_tick(cx);
        r.receive(
            Reply::Opened {
                generation: 2,
                metadata: Metadata::default(),
                toc: vec![],
                page_map: Default::default(),
                pages: 10,
                current: 0,
                part: 0,
                pdf: None,
                lost: false,
            },
            cx,
        );
        r.receive(Reply::Page(test_page(2, 0)), cx);
        assert!(r.settings_save_pending, "page display cannot acknowledge a failed settings save");
    });
    assert!(r.on_quit().is_err(), "lifecycle save retries and reports a continuing failure");
    std::fs::remove_dir(&path)?;
    let settings =
        Settings { orientation: crate::platform::Orientation::Landscape, developer: true, ..Default::default() };
    r.store.save_settings(&settings)?;
    r.on_quit()?;
    assert!(!r.settings_save_pending);
    let saved = r.store.settings();
    assert_eq!(saved.typography.size_pt, r.settings.typography.size_pt);
    assert!(!saved.page_layout.bottom.on);
    assert_eq!(saved.orientation, settings.orientation);
    assert!(saved.developer);
    drop(r);
    std::fs::remove_dir_all(root)?;
    Ok(())
}

/// Opens the Page layout screen from the Reader Menu's Layout button.
fn open_layout(r: &mut Reader, theme: &Theme) {
    test_cx(theme, |cx| {
        r.menu(cx);
        let Overlay::Menu(menu) = &r.overlay else { unreachable!() };
        let layout = menu.button_rects()[3].center();
        r.on_gesture(Gesture::Down(layout), cx);
        r.on_gesture(Gesture::Tap(layout), cx);
    });
    assert!(matches!(r.overlay, Overlay::Layout(_)));
}
fn settings_path(r: &Reader) -> std::path::PathBuf {
    r.store.dictionary_preferences().parent().unwrap().join("settings.json")
}
fn edit_layout(r: &mut Reader, f: impl FnOnce(&mut PageLayout)) {
    let Overlay::Layout(view) = &mut r.overlay else { panic!("layout screen is not open") };
    f(&mut view.layout);
}
/// Taps the back arrow, then lets any debounced layout start.
fn leave_layout_screen(r: &mut Reader, theme: &Theme) {
    let back = crate::geom::Point::new(theme.margin + theme.target / 2 - theme.mm(2.0), theme.top_bar / 2);
    test_cx(theme, |cx| {
        r.on_gesture(Gesture::Down(back), cx);
        r.on_gesture(Gesture::Tap(back), cx);
        assert!(matches!(r.overlay, Overlay::None), "back returns to reading");
        cx.now += Duration::from_secs(1);
        r.on_tick(cx);
    });
}
fn layouts(commands: &std::sync::mpsc::Receiver<Command>) -> Vec<PageLayout> {
    commands
        .try_iter()
        .filter_map(|c| match c {
            Command::Layout { page, .. } => Some(page),
            _ => None,
        })
        .collect()
}

#[test]
fn leaving_page_layout_relays_out_once_only_when_the_text_moves() {
    let (mut r, commands) = test_reader("page-layout-leave");
    let _ = std::fs::remove_file(settings_path(&r));
    let theme = Theme::for_dpi(150);
    r.laying_out = false;
    r.pages = 20;
    r.shown = Some(test_page(1, 3));
    // No changes: nothing to lay out or save.
    open_layout(&mut r, &theme);
    leave_layout_screen(&mut r, &theme);
    assert!(layouts(&commands).is_empty());
    assert_eq!(r.cache.generation, 1);
    assert!(!settings_path(&r).exists(), "an unchanged layout is not saved");
    // Slots and chapter marks only redraw, but are saved.
    open_layout(&mut r, &theme);
    edit_layout(&mut r, |l| {
        l.bottom.slots[1] = Some(crate::page_layout::BarItem::Battery);
        l.chapter_marks = false;
    });
    leave_layout_screen(&mut r, &theme);
    assert!(layouts(&commands).is_empty(), "slot picks keep the layout");
    assert_eq!(r.cache.generation, 1);
    assert!(r.layout_at.is_none() && !r.settings_save_pending);
    let saved = r.store.settings().page_layout;
    assert_eq!(saved.bottom.slots[1], Some(crate::page_layout::BarItem::Battery));
    assert_eq!(saved, r.settings.page_layout);
    // Several margin and bar changes in one visit: one layout, on leaving.
    open_layout(&mut r, &theme);
    edit_layout(&mut r, |l| {
        l.margins.sides += 2;
        l.margins.top = 9;
        l.top.on = true;
    });
    test_cx(&theme, |cx| {
        cx.now += Duration::from_secs(1);
        r.on_tick(cx);
    });
    assert!(layouts(&commands).is_empty(), "nothing is laid out while the screen is open");
    leave_layout_screen(&mut r, &theme);
    let sent = layouts(&commands);
    assert_eq!(sent.len(), 1);
    assert_eq!((sent[0].margins.sides, sent[0].margins.top, sent[0].top.on), (5, 9, true));
    assert_eq!(r.cache.generation, 2);
    assert_eq!(r.store.settings().page_layout, sent[0]);
    let _ = std::fs::remove_dir_all(settings_path(&r).parent().unwrap());
}

#[test]
fn page_layout_save_failures_stay_pending_and_retry() -> anyhow::Result<()> {
    let (mut r, commands) = test_reader("page-layout-retry");
    let theme = Theme::for_dpi(150);
    let path = settings_path(&r);
    std::fs::create_dir_all(&path)?; // Atomic file replacement must fail.
    r.laying_out = false;
    r.shown = Some(test_page(1, 3));
    r.save_pending = true;
    r.after_present();
    open_layout(&mut r, &theme);
    edit_layout(&mut r, |l| l.top.slots = [None, Some(crate::page_layout::BarItem::Author), None]);
    leave_layout_screen(&mut r, &theme);
    assert!(r.settings_save_pending, "a failed save stays pending");
    assert!(layouts(&commands).is_empty());
    assert!(r.on_quit().is_err(), "exit retries and reports a continuing failure");
    assert_eq!(r.store.book(&r.id).page, 3, "the place is saved all the same");
    std::fs::remove_dir(&path)?;
    // Sleep with the screen open keeps its edits and retries the save.
    open_layout(&mut r, &theme);
    edit_layout(&mut r, |l| l.margins.bottom = 12);
    r.on_sleep();
    assert!(matches!(r.overlay, Overlay::None));
    assert!(!r.settings_save_pending);
    let saved = r.store.settings().page_layout;
    assert_eq!(saved.top.slots[1], Some(crate::page_layout::BarItem::Author));
    assert_eq!(saved.margins.bottom, 12);
    assert!(r.layout_at.is_some(), "the margin change lays out once, after wake");
    // So does closing the book.
    open_layout(&mut r, &theme);
    edit_layout(&mut r, |l| l.margins.bottom = 14);
    r.close()?;
    assert_eq!(r.store.settings().page_layout.margins.bottom, 14);
    std::fs::remove_dir_all(path.parent().unwrap())?;
    Ok(())
}

#[test]
fn extension_bar_never_takes_a_selection_handle_or_a_drag_through_its_strip() {
    use crate::{
        document::{Selection, TextRange},
        geom::{Point, Rect},
    };
    let (mut r, _commands) = test_reader("extension-handle");
    let theme = Theme::for_dpi(150);
    r.pages = 10;
    r.target = 2;
    r.laying_out = false;
    r.shown = Some(test_page(1, 2));
    // The last line ends 12 mm above the bottom, so its end handle sits inside the 13 mm bar.
    let line = Rect::new(100, r.screen.h - theme.mm(12.0) - 30, 200, 30);
    r.selection.selected = Some(Selection {
        range: TextRange { start: Position("a".into()), end: Position("b".into()) },
        text: "two words".into(),
        rects: vec![line],
        start_page: 2,
        start_visible: true,
        end_visible: true,
    });
    r.selection.extend();
    r.extension = Some(annotations::ExtendBar::new(&theme, r.screen));
    let handle = Point::new(line.right(), line.bottom() + theme.mm(1.2));
    test_cx(&theme, |cx| {
        r.on_gesture(Gesture::Down(handle), cx);
    });
    assert!(r.selection.adjusting(Gesture::Move(handle), &theme, None), "the handle was grabbed");
    // Dragging on through the strip and lifting there still reaches the selection.
    let low = Point::new(handle.x, r.screen.h - theme.mm(2.0));
    test_cx(&theme, |cx| {
        r.on_gesture(Gesture::Move(low), cx);
        r.on_gesture(Gesture::End(low), cx);
    });
    assert!(!r.selection.adjusting(Gesture::Move(low), &theme, None), "the drag ended");
    // A touch that starts on the bar itself still belongs to the bar.
    let blank = Point::new(10, r.screen.h - theme.mm(2.0));
    test_cx(&theme, |cx| {
        r.on_gesture(Gesture::Down(blank), cx);
    });
    assert!(!r.selection.adjusting(Gesture::Move(blank), &theme, None));
}

#[test]
fn the_dictionary_card_acts_on_the_book_selection_and_yields_handles_beside_it() {
    use crate::{
        document::{Selection, TextRange},
        geom::{Point, Rect},
    };
    let theme = Theme::for_dpi(150);
    let (mut r, commands) = test_reader("lookup-actions");
    r.pages = 10;
    r.target = 2;
    r.laying_out = false;
    r.shown = Some(test_page(1, 2));
    let word = Rect::new(100, 100, 120, 30);
    let open_at = |r: &mut Reader, word: Rect| {
        r.selection.clear();
        r.extension = None;
        r.selection.selected = Some(Selection {
            range: TextRange { start: Position("a".into()), end: Position("b".into()) },
            text: "word".into(),
            rects: vec![word],
            start_page: 2,
            start_visible: true,
            end_visible: true,
        });
        test_cx(&theme, |cx| r.lookup("word", Tab::Dictionary, cx));
        let Overlay::Lookup(lookup) = &r.overlay else { panic!("no lookup") };
        lookup.rect(&theme)
    };
    let open = |r: &mut Reader| open_at(r, word);
    let tap = |r: &mut Reader, p: crate::geom::Point| {
        test_cx(&theme, |cx| {
            r.on_gesture(Gesture::Down(p), cx);
            r.on_gesture(Gesture::Tap(p), cx);
        })
    };
    let action = |r: &Reader, i| match &r.overlay {
        Overlay::Lookup(lookup) => lookup.action_point(i),
        _ => panic!("no lookup"),
    };
    // By default the card opens at full height at the bottom.
    let card = open(&mut r);
    assert_eq!(card, Rect::new(0, 800 - 800 * 4 / 5, 600, 800 * 4 / 5));
    assert!(card.intersect(&word).is_none());
    // Highlight can't save before annotations are ready: the card stays.
    let p = action(&r, 0);
    tap(&mut r, p);
    assert!(matches!(r.overlay, Overlay::Lookup(_)));
    assert!(r.selection.selected.is_some());
    // Extend goes straight to extending the book selection.
    let p = action(&r, 3);
    tap(&mut r, p);
    assert!(matches!(r.overlay, Overlay::None));
    assert!(r.selection.extending && r.extension.is_some());
    // Search opens book search for the query.
    open(&mut r);
    let p = action(&r, 2);
    tap(&mut r, p);
    assert!(matches!(r.overlay, Overlay::Search(_)));
    assert_eq!(r.search.query, "word");
    assert!(commands.try_iter().any(|c| matches!(c, Command::Search { query, .. } if query == "word")));
    // A handle beside the card closes it and drags the selection.
    open(&mut r);
    let handle = Point::new(word.right(), word.bottom() + theme.mm(1.2));
    assert!(!card.contains(handle));
    test_cx(&theme, |cx| {
        r.on_gesture(Gesture::Down(handle), cx);
    });
    assert!(matches!(r.overlay, Overlay::None));
    assert!(r.selection.adjusting(Gesture::Move(handle), &theme, None), "the handle was grabbed");
    let to = Point::new(400, 300);
    test_cx(&theme, |cx| {
        r.on_gesture(Gesture::Move(to), cx);
        r.on_gesture(Gesture::End(to), cx);
    });
    assert!(
        commands.try_iter().any(|c| matches!(c, Command::Select { query: SelectionQuery::Extend { .. }, .. })),
        "the drag extends the selection"
    );
    // Elsewhere outside the card, a tap closes it and drops the selection.
    open(&mut r);
    tap(&mut r, Point::new(500, 120));
    assert!(matches!(r.overlay, Overlay::None));
    assert!(r.selection.selected.is_none());
    // With both settings off, a compact card stands away from the word.
    // ⤡ collapses the card, and the next one opens compact.
    open(&mut r);
    let p = match &r.overlay {
        Overlay::Lookup(lookup) => lookup.expand_point(),
        _ => panic!("no lookup"),
    };
    tap(&mut r, p);
    assert!(!r.store.settings().dictionary_expanded);
    assert_eq!(open(&mut r).bottom(), 800);
    assert!(open(&mut r).h < 800 / 2 + 100);
    // Not kept at the bottom, a compact card stands away from the word.
    let mut settings = r.store.settings();
    settings.dictionary_at_bottom = false;
    r.store.save_settings(&settings).unwrap();
    let low = Rect::new(100, 600, 120, 30);
    let card = open_at(&mut r, low);
    assert!(card.y == 0 && card.intersect(&low).is_none(), "{card:?}");
}

#[test]
fn a_long_press_stays_offline_and_sleeping_or_closing_drops_online_lookups() {
    use crate::{
        document::{Selection, TextRange},
        geom::{Point, Rect},
        online::Service,
        platform::wifi::Link,
    };
    use std::sync::{Arc, Condvar, Mutex};
    let theme = Theme::for_dpi(150);
    let server = crate::net::tests::Server::start(vec![]);
    // Reading the link, which each request starts with, waits for the gate.
    let gate = Arc::new((Mutex::new((false, 0)), Condvar::new()));
    let read = gate.clone();
    let link = move || {
        let mut state = read.0.lock().unwrap();
        state.1 += 1;
        while !state.0 {
            state = read.1.wait(state).unwrap();
        }
        Ok(Link::Connected)
    };
    let service = Service::for_test(&server.base, Duration::from_secs(5), Box::new(link));
    let wait_until = |done: &dyn Fn() -> bool| {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !done() {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(2));
        }
    };
    let (mut r, commands) = test_reader("lookup-cancel");
    r.store = r.store.clone().with_online(service.clone());
    r.pages = 10;
    r.target = 2;
    r.laying_out = false;
    r.shown = Some(test_page(1, 2));
    let word = Selection {
        range: TextRange { start: Position("a".into()), end: Position("b".into()) },
        text: "word".into(),
        rects: vec![Rect::new(100, 100, 120, 30)],
        start_page: 2,
        start_visible: true,
        end_visible: true,
    };
    let long = Selection { text: "字".repeat(LONGEST_WORD + 1), ..word.clone() };
    let settings = Settings { translate_language: Some("de".into()), ..r.store.settings() };
    r.store.save_settings(&settings).unwrap();
    for (i, (selected, close)) in [(&word, false), (&word, true), (&long, true)].into_iter().enumerate() {
        // A long press asks nothing online: it opens the card on
        // Dictionary, or the bar for a long passage without spaces.
        let p = selected.rects[0].center();
        test_cx(&theme, |cx| {
            r.on_gesture(Gesture::Down(p), cx);
            r.on_gesture(Gesture::LongPress(p), cx);
            r.on_gesture(Gesture::End(p), cx);
        });
        let request = commands
            .try_iter()
            .find_map(|c| if let Command::Select { request, .. } = c { Some(request) } else { None })
            .expect("a selection request");
        test_cx(&theme, |cx| r.receive(Reply::Selection { request, result: Ok(Some(selected.clone())) }, cx));
        assert_eq!((gate.0.lock().unwrap().1, service.threads()), (i, 0), "no online request");
        let online = match &r.overlay {
            Overlay::Lookup(lookup) if selected.text == word.text => {
                assert_eq!(lookup.tab(), Tab::Dictionary);
                lookup.tab_point(Tab::Wikipedia)
            }
            Overlay::SelectionActions(bar) if selected.text == long.text => {
                bar.cell(SelectionAction::Translate).center()
            }
            _ => panic!("no lookup or passage bar"),
        };
        // The online tab's request is under way when the card goes.
        test_cx(&theme, |cx| {
            r.on_gesture(Gesture::Down(online), cx);
            r.on_gesture(Gesture::Tap(online), cx);
        });
        wait_until(&|| gate.0.lock().unwrap().1 == i + 1);
        if close {
            let outside = Point::new(500, 20);
            test_cx(&theme, |cx| {
                r.on_gesture(Gesture::Down(outside), cx);
                r.on_gesture(Gesture::Tap(outside), cx);
            });
        } else {
            r.on_sleep();
        }
        assert!(matches!(r.overlay, Overlay::None));
        gate.0.lock().unwrap().0 = true;
        gate.1.notify_all();
        wait_until(&|| service.threads() == 0);
        gate.0.lock().unwrap().0 = false;
        assert!(server.requests.lock().unwrap().is_empty(), "it never reached the network");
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
fn the_passage_bar_floats_beside_the_passage_and_yields_its_handles() {
    use crate::{
        document::{Selection, TextRange},
        geom::{Point, Rect},
    };
    let theme = Theme::for_dpi(150);
    let (mut r, commands) = test_reader("passage-bar");
    r.pages = 10;
    r.target = 2;
    r.laying_out = false;
    r.shown = Some(test_page(1, 2));
    let lines = [Rect::new(60, 200, 480, 30), Rect::new(60, 230, 200, 30)];
    let open = |r: &mut Reader| {
        r.selection.clear();
        r.selection.selected = Some(Selection {
            range: TextRange { start: Position("a".into()), end: Position("b".into()) },
            text: "two words".into(),
            rects: lines.to_vec(),
            start_page: 2,
            start_visible: true,
            end_visible: true,
        });
        test_cx(&theme, |cx| r.open_passage_actions(cx));
        let Overlay::SelectionActions(bar) = &r.overlay else { panic!("no passage bar") };
        bar.rect()
    };
    let tap = |r: &mut Reader, p: crate::geom::Point| {
        test_cx(&theme, |cx| {
            r.on_gesture(Gesture::Down(p), cx);
            r.on_gesture(Gesture::Tap(p), cx);
        })
    };
    let bar = open(&mut r);
    assert_eq!(bar.y, lines[1].bottom() + theme.mm(4.5), "below the passage, clear of its handles");
    // The end handle beside the bar closes it and drags the selection.
    let handle = Point::new(lines[1].right(), lines[1].bottom() + theme.mm(1.2));
    assert!(!bar.contains(handle));
    test_cx(&theme, |cx| {
        r.on_gesture(Gesture::Down(handle), cx);
    });
    assert!(matches!(r.overlay, Overlay::None));
    assert!(r.selection.adjusting(Gesture::Move(handle), &theme, None), "the handle was grabbed");
    let to = Point::new(400, 300);
    test_cx(&theme, |cx| {
        r.on_gesture(Gesture::Move(to), cx);
        r.on_gesture(Gesture::End(to), cx);
    });
    assert!(
        commands.try_iter().any(|c| matches!(c, Command::Select { query: SelectionQuery::Extend { .. }, .. })),
        "the drag extends the selection"
    );
    // Dict looks the passage up.
    open(&mut r);
    let dict = match &r.overlay {
        Overlay::SelectionActions(bar) => bar.cell(SelectionAction::Dictionary).center(),
        _ => unreachable!(),
    };
    tap(&mut r, dict);
    assert!(matches!(&r.overlay, Overlay::Lookup(lookup) if lookup.tab() == Tab::Dictionary));
    // Translate opens the card on its tab.
    open(&mut r);
    let translate = match &r.overlay {
        Overlay::SelectionActions(bar) => bar.cell(SelectionAction::Translate).center(),
        _ => unreachable!(),
    };
    tap(&mut r, translate);
    assert!(matches!(&r.overlay, Overlay::Lookup(lookup) if lookup.tab() == Tab::Translate));
    // A tap elsewhere dismisses the bar and the selection.
    open(&mut r);
    tap(&mut r, Point::new(300, 700));
    assert!(matches!(r.overlay, Overlay::None));
    assert!(r.selection.selected.is_none());
    // A long-press on Highlight opens the style picker: a tap elsewhere
    // returns to the bar with the selection kept, and a style saves the
    // highlight with the remembered colour and is remembered.
    use crate::annotations::{Color, Style};
    let book = crate::library::selection_tests::book(1);
    r.annotations.service =
        Some(crate::annotations::worker::Worker::new(r.store.clone(), book, r.worker.waker(), None));
    r.annotations.ready = true;
    open(&mut r);
    let picker = |r: &Reader| match &r.overlay {
        Overlay::SelectionActions(bar) => bar.picker().map(|p| p.style_rect(Style::Strikethrough).center()),
        _ => panic!("no passage bar"),
    };
    let highlight = match &r.overlay {
        Overlay::SelectionActions(bar) => bar.cell(SelectionAction::Highlight).center(),
        _ => unreachable!(),
    };
    let hold = |r: &mut Reader| {
        test_cx(&theme, |cx| {
            for g in [Gesture::Down(highlight), Gesture::LongPress(highlight), Gesture::End(highlight)] {
                r.on_gesture(g, cx);
            }
        })
    };
    hold(&mut r);
    assert!(picker(&r).is_some());
    let (away, mut redrawn) = (Point::new(300, 700), false);
    test_cx(&theme, |cx| {
        r.on_gesture(Gesture::Down(away), cx);
        r.on_gesture(Gesture::Tap(away), cx);
        redrawn = *cx.needs_redraw;
    });
    assert!(picker(&r).is_none() && r.selection.selected.is_some() && redrawn, "back to the bar");
    hold(&mut r);
    let strikethrough = picker(&r).expect("the style picker");
    tap(&mut r, strikethrough);
    assert!(matches!(r.overlay, Overlay::None));
    let saved = r.annotations.collection.records.last().unwrap();
    assert_eq!((saved.style, saved.color), (Style::Strikethrough, Color::Yellow));
    assert_eq!(r.store.settings().highlight.style, Style::Strikethrough);
    r.annotations.service = None;
    let _ = std::fs::remove_dir_all(settings_path(&r).parent().unwrap());
}

#[test]
fn extending_hides_search_controls_offers_passage_actions_on_done_and_restores_them_on_cancel() {
    use crate::{
        document::{Selection, TextRange},
        gfx::{Canvas, IconRenderer, TextRenderer},
    };
    let (mut r, _commands) = test_reader("extension-bars");
    let theme = Theme::for_dpi(150);
    r.pages = 10;
    r.target = 2;
    r.laying_out = false;
    r.shown = Some(test_page(1, 2));
    r.search_bar = Some(SearchBar::new(&theme, r.screen));
    r.search.query = "search".into();
    r.selection.selected = Some(Selection {
        range: TextRange { start: Position("a".into()), end: Position("b".into()) },
        text: "two words".into(),
        rects: vec![],
        start_page: 2,
        start_visible: true,
        end_visible: true,
    });
    r.selection.extend();
    r.extension = Some(annotations::ExtendBar::new(&theme, r.screen));
    let mut canvas = Canvas::new(600, 800);
    let mut text = TextRenderer::new();
    let mut icons = IconRenderer::default();
    let mut hints = vec![];
    let mut draw = |r: &mut Reader| {
        r.draw(&mut DrawCx::new(&mut canvas, &mut text, &mut icons, &theme, &mut hints));
        canvas.gray_data().to_vec()
    };
    let extending = draw(&mut r);
    let search_bar = r.search_bar.take();
    assert_eq!(extending, draw(&mut r), "search controls cannot cover the active extension controls");
    r.search_bar = search_bar;
    // Done, the third button, ends extending with the passage still
    // selected and opens the usual passage actions for it.
    let gap = theme.mm(2.0);
    let w = (r.screen.w - 2 * theme.margin - 3 * gap) / 4;
    let done = crate::geom::Point::new(theme.margin + 2 * (w + gap) + w / 2, r.screen.h - theme.mm(10.0));
    test_cx(&theme, |cx| {
        r.on_gesture(Gesture::Down(done), cx);
        r.on_gesture(Gesture::Tap(done), cx);
    });
    assert!(matches!(r.overlay, Overlay::SelectionActions(_)));
    assert!(!r.selection.extending && r.extension.is_none());
    assert_eq!(r.selection.selected.as_ref().map(|s| s.text.as_str()), Some("two words"));
    r.overlay = Overlay::None;
    r.selection.extend();
    r.extension = Some(annotations::ExtendBar::new(&theme, r.screen));
    // Cancel is the fourth extension button, at the right end of the strip.
    let p = crate::geom::Point::new(530, r.screen.h - theme.mm(10.0));
    test_cx(&theme, |cx| {
        r.on_gesture(Gesture::Down(p), cx);
        r.on_gesture(Gesture::Tap(p), cx);
    });
    assert!(!r.selection.extending && r.extension.is_none());
    assert!(r.search_bar.is_some());
    assert_eq!(r.search.query, "search");
    let restored = draw(&mut r);
    r.search_bar = None;
    assert_ne!(restored, draw(&mut r), "the retained search bar is visible again");
}

#[test]
fn a_retained_reader_rediscovers_after_dictionary_folders_change() -> anyhow::Result<()> {
    let root = std::env::temp_dir().join(format!("verso-reader-dictionary-folders-{}", std::process::id()));
    let install = |dir: &std::path::Path, name: &str| -> std::io::Result<()> {
        std::fs::create_dir_all(dir)?;
        let path = dir.join(name);
        std::fs::write(
            path.with_extension("ifo"),
            format!(
                "StarDict's dict ifo file\nversion=2.4.2\nbookname={name}\nwordcount=1\nidxfilesize=14\nsametypesequence=m\n"
            ),
        )?;
        std::fs::write(path.with_extension("idx"), b"Hello\0\0\0\0\0\0\0\0\x07")?;
        std::fs::write(path.with_extension("dict"), b"meaning")
    };
    let store = Store::at(root.join("data"));
    store.save_dictionary_folders(&[])?;
    install(&store.dictionary_dir(), "native")?;
    install(&root.join("koreader"), "external")?;
    let screen = Rect::new(0, 0, 600, 800);
    let theme = Theme::for_dpi(150);
    let mut r = Reader::new(
        screen,
        Rc::new(Worker::stub()),
        store.clone(),
        "book".into(),
        1,
        Settings::default(),
        Vec::new(),
        Position::default(),
    );
    let (mut toast, mut forced, mut redraw) = (None, Vec::new(), false);
    let mut cx = EventCx {
        theme: &theme,
        screen,
        now: Instant::now(),
        toast: &mut toast,
        forced: &mut forced,
        needs_redraw: &mut redraw,
        battery: None,
        dark: false,
    };
    let catalog = |r: &Reader| {
        let worker = r.dictionary.as_ref().unwrap();
        let id = worker.catalog(false);
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(reply) = worker.receive().filter(|reply| reply.id == id) {
                let mut names: Vec<_> = reply.dictionaries.into_iter().map(|d| d.name).collect();
                names.sort();
                return names;
            }
            assert!(Instant::now() < deadline, "no catalog");
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    r.lookup("Hello", Tab::Dictionary, &mut cx);
    assert_eq!(catalog(&r), ["native"]);
    // The management button pushes a screen without dismissing the lookup
    // or changing the book/selected passage. Returning refreshes the query.
    r.lookup("Hello", Tab::Dictionary, &mut cx);
    let before = r.anchor.clone();
    let before_target = r.target;
    let button = crate::geom::Point::new(screen.w / 2, screen.h - theme.mm(20.0));
    r.on_gesture(Gesture::Down(button), &mut cx);
    let action = r.on_gesture(Gesture::Tap(button), &mut cx);
    assert!(matches!(action, Action::Push(_)));
    assert!(matches!(r.overlay, Overlay::Lookup(_)));
    assert_eq!(r.anchor, before);
    assert_eq!(r.target, before_target);
    drop(action);
    r.on_background(&mut cx);
    // Settings (stacked above the retained reader) adds a folder.
    store.save_dictionary_folders(&[root.join("koreader")])?;
    assert_eq!(catalog(&r), ["external", "native"], "the shared service notices folder saves itself");
    r.lookup("Hello", Tab::Dictionary, &mut cx);
    assert_eq!(catalog(&r), ["external", "native"], "the next lookup uses the new folders");
    // Settings edits the same service while this reader is retained.
    use crate::dictionary::{
        sets::{Edit, Selection},
        worker::Worker as Dictionaries,
    };
    let settings = Dictionaries::new(store.clone(), crate::platform::Waker::new(|| {}));
    let wait = |worker: &Dictionaries, id| {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(reply) = worker.receive() {
                assert_eq!(reply.id, id);
                return reply;
            }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(2));
        }
    };
    let edit = |change| {
        let reply = wait(&settings, settings.edit(change));
        assert!(reply.change_error.is_none() && reply.save_error.is_none());
    };
    edit(Edit::Create { id: "english".into(), name: "English".into() });
    edit(Edit::Languages { set: "english".into(), languages: vec!["eng".into()] });
    edit(Edit::Disabled { set: "english".into(), dictionary: "native.ifo".into(), disabled: false });
    // The engine tag disagrees: use library metadata, as supplied when the
    // book is handed to Reader::annotations, and then the persisted override.
    r.metadata.language = "ru".into();
    r.language.tag = "en-US".into();
    let lookup = |r: &mut Reader, cx: &mut EventCx| {
        r.lookup("Hello", Tab::Dictionary, cx);
        let worker = r.dictionary.as_ref().unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(reply) = worker.receive() {
                return reply;
            }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(2));
        }
    };
    let reply = lookup(&mut r, &mut cx);
    assert_eq!(reply.active_set, "english");
    assert_eq!(reply.selected.as_deref(), Some("native.ifo"));
    edit(Edit::Disabled { set: "english".into(), dictionary: "native.ifo".into(), disabled: true });
    assert_eq!(lookup(&mut r, &mut cx).state, Some(crate::dictionary::worker::State::Disabled));
    let mut state = store.book("book");
    state.dictionary_set = Some(crate::dictionary::sets::DEFAULT.into());
    store.save_book("book", &state)?;
    assert_eq!(lookup(&mut r, &mut cx).active_set, crate::dictionary::sets::DEFAULT);
    // A recreated client still resolves the persisted book choice.
    let selection = Selection { book_set: store.book("book").dictionary_set, language: "en".into() };
    let reply = wait(&settings, settings.lookup_in("Hello".into(), false, selection));
    assert_eq!(reply.active_set, crate::dictionary::sets::DEFAULT);
    drop(r);
    std::fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn selection_composes_on_canvas_and_dismissal_or_sleep_restores_cached_pixels() {
    use crate::{
        app::App,
        document::{Selection, TextRange},
        geom::Point,
        platform::DeviceInfo,
    };
    for sleep in [false, true] {
        let screen = Rect::new(0, 0, 600, 800);
        let pixels: Vec<u8> = (0..600 * 800).map(|i| (i % 256) as u8).collect();
        let page = Arc::new(Page {
            generation: 1,
            number: 0,
            part: 0,
            parts: 1,
            color: crate::gfx::ColorMode::Gray8,
            pixels: pixels.clone().into(),
            position: Position("page0".into()),
            progress: 0,
            offset: None,
            images: false,
            annotation_revision: 0,
            contrast: 0,
            dark: false,
            annotations: vec![],
            painted: vec![],
            links: vec![],
            image_rects: vec![],
        });
        let mut r = Reader::new(
            screen,
            Rc::new(Worker::stub()),
            Store::at(std::env::temp_dir().join("verso-selection-draw-unused")),
            "book".into(),
            1,
            with_bars(false, false),
            Vec::new(),
            Position::default(),
        );
        r.shown = Some(page.clone());
        r.cache.insert(page.clone(), (0, 0));
        r.pages = 3;
        r.laying_out = false;
        r.selection.selected = Some(Selection {
            range: TextRange { start: Position("a".into()), end: Position("b".into()) },
            text: "selected".into(),
            rects: vec![Rect::new(100, 100, 200, 30)],
            start_page: 0,
            start_visible: true,
            end_visible: true,
        });
        let info =
            DeviceInfo { name: "test".into(), width: 600, height: 800, dpi: 150, color: crate::gfx::ColorMode::Gray8 };
        let mut app = App::new(&info, Theme::for_dpi(150), Box::new(r));
        app.refresh_all(RefreshMode::Page);
        assert!(!app.frame().is_empty());
        assert_ne!(app.canvas().gray_data(), pixels);
        assert_eq!(page.pixels, pixels, "selection must not modify the shared page cache");
        if sleep {
            app.on_sleep();
            app.on_wake();
        } else {
            let p = Point::new(590, 400); // Forward page-turn zone.
            app.on_gesture(Gesture::Down(p));
            app.on_gesture(Gesture::Tap(p));
        }
        assert!(!app.frame().is_empty());
        assert_eq!(app.canvas().gray_data(), pixels, "same displayed page returns without selection");
    }
}

#[test]
fn search_hits_highlight_navigate_and_return_to_where_search_began() {
    use crate::document::{SearchBatch, SearchHit, SearchStatus, Selection, TextRange, thread::SearchRequest};
    use crate::geom::Point;
    let (worker, commands) = Worker::recording_stub();
    let screen = Rect::new(0, 0, 600, 800);
    let theme = Theme::for_dpi(150);
    let mut r = Reader::new(
        screen,
        Rc::new(worker),
        Store::at(std::env::temp_dir().join("verso-search-reader-unused")),
        "book".into(),
        1,
        Settings::default(),
        Vec::new(),
        Position::default(),
    );
    let page = |number: usize| {
        Arc::new(Page {
            generation: 1,
            number,
            part: 0,
            parts: 1,
            color: crate::gfx::ColorMode::Gray8,
            pixels: vec![255; 600 * 800].into(),
            position: Position(format!("page-{number}")),
            progress: 0,
            offset: None,
            images: false,
            annotation_revision: 0,
            contrast: 0,
            dark: false,
            annotations: vec![],
            painted: vec![],
            links: vec![],
            image_rects: vec![],
        })
    };
    r.pages = 10;
    r.laying_out = false;
    r.shown = Some(page(2));
    r.target = 2;
    r.cache.insert(page(2), (2, 0));
    r.cache.insert(page(3), (2, 0));
    let mut cx = EventCx {
        theme: &theme,
        screen,
        now: Instant::now(),
        toast: &mut None,
        forced: &mut Vec::new(),
        needs_redraw: &mut false,
        battery: None,
        dark: false,
    };
    // Neighbour prefetches are covered elsewhere.
    let drain = || commands.try_iter().filter(|c| !matches!(c, Command::Page { .. })).collect::<Vec<_>>();
    r.open_search(Some("  Ada "), &mut cx);
    let request = match drain().as_slice() {
        [Command::Search { request, query }] if query == "Ada" => *request,
        _ => panic!("expected one search"),
    };
    let hit = |page: usize| SearchHit {
        range: TextRange { start: Position(format!("hit-{page}")), end: Position(format!("end-{page}")) },
        page,
        before: "Paragraph. ".into(),
        matched: "Ada".into(),
        after: " watched.".into(),
        boxes: vec![],
    };
    let batch =
        SearchBatch { hits: vec![hit(3), hit(7)], searched_pages: 10, pages: 10, status: SearchStatus::Finished };
    let stale = SearchRequest { id: request.id + 1, ..request };
    r.receive(Reply::Search { request: stale, result: Ok(batch.clone()) }, &mut cx);
    assert!(r.search.hits.is_empty(), "replies for other requests are ignored");
    r.receive(Reply::Search { request, result: Ok(batch) }, &mut cx);
    assert_eq!(r.search.hits.len(), 2);

    // A cached hit page shows at once, then its range is highlighted.
    r.on_search(SearchEvent::Open(0), &mut cx);
    assert!(matches!(r.overlay, Overlay::None));
    assert_eq!(r.shown.as_ref().unwrap().number, 3);
    assert_eq!(r.search.origin.as_ref().unwrap().position, Position("page-2".into()));
    let highlight = match drain().as_slice() {
        [Command::Select { request, query: SelectionQuery::Range(range) }] => {
            assert_eq!(range.start, Position("hit-3".into()));
            *request
        }
        _ => panic!("expected a highlight request"),
    };
    assert_eq!((highlight.page, highlight.id & HIGHLIGHT_ID), (3, HIGHLIGHT_ID));
    let folded = |r: &Reader| r.search_bar.as_ref().unwrap().folded();
    assert!(!folded(&r));
    // A hit under the bar leaves the bar open: only the reader folds it.
    let rects = vec![Rect::new(10, 780, 50, 15)];
    let found = Selection {
        start_page: 0,
        start_visible: true,
        end_visible: true,
        range: TextRange { start: Position("hit-3".into()), end: Position("end-3".into()) },
        text: "Ada".into(),
        rects: rects.clone(),
    };
    r.receive(Reply::Selection { request: highlight, result: Ok(Some(found.clone())) }, &mut cx);
    assert_eq!(r.highlight.as_ref().map(|(_, r)| r.clone()), Some(rects));
    assert!(!folded(&r));
    // Opening the hit already shown settles at once: no turn stays pending.
    // Opening a hit from Results unfolds the bar.
    r.search_bar.as_mut().unwrap().set_folded(true);
    r.open_hit(0, true, &mut cx);
    assert!(!r.turn_pending);
    assert!(!folded(&r));
    drain();

    // Touches on the bar never turn pages or follow a link under it;
    // touches above it still do.
    let bar = r.search_bar.as_ref().unwrap().rect();
    let on_bar = Point::new(bar.center().x - 60, bar.center().y);
    let mut linked = (**r.shown.as_ref().unwrap()).clone();
    linked.links = vec![(0, Rect::new(on_bar.x - 20, on_bar.y - 10, 40, 20))];
    r.shown = Some(Arc::new(linked));
    r.on_gesture(Gesture::Down(on_bar), &mut cx);
    r.on_gesture(Gesture::Tap(on_bar), &mut cx);
    assert_eq!(r.shown.as_ref().unwrap().number, 3);
    assert!(r.link_pending.is_none());

    // The fold button folds the bar; the rest of the strip is the page's
    // again. With the bottom bar on, the folded bar shows in its band:
    // Show bar unfolds it, and so does a swipe up from anywhere on the
    // bottom edge, which opens no menu meanwhile. A swipe down on the bar
    // folds it too.
    assert!(r.settings.page_layout.bottom.on);
    let swipe = |r: &mut Reader, cx: &mut EventCx, dir: Direction, from: Point, to_y: i32| {
        r.on_gesture(Gesture::Down(from), cx);
        r.on_gesture(Gesture::Swipe { dir, from, to: Point::new(from.x, to_y) }, cx);
    };
    let tap = |r: &mut Reader, cx: &mut EventCx, p: Point| {
        r.on_gesture(Gesture::Down(p), cx);
        r.on_gesture(Gesture::Tap(p), cx);
    };
    let fold = r.search_bar.as_ref().unwrap().fold_button().center();
    tap(&mut r, &mut cx, fold);
    assert!(folded(&r));
    draw_reader(&mut r, &theme);
    let [_, next, show] = r.search_bar.as_ref().unwrap().folded_touch()[..] else {
        panic!("expected ‹, › and Show bar")
    };
    let beside = Point::new(bar.x + 2, bar.bottom() - 2);
    assert!(!r.search_bar.as_mut().unwrap().on_gesture(&Gesture::Down(beside)).0);
    tap(&mut r, &mut cx, show.center());
    assert!(!folded(&r));
    swipe(&mut r, &mut cx, Direction::Down, bar.center(), 799);
    assert!(folded(&r));
    swipe(&mut r, &mut cx, Direction::Up, beside, 500);
    assert!(!folded(&r));
    assert!(matches!(r.overlay, Overlay::None));
    assert_eq!(r.shown.as_ref().unwrap().number, 3);

    // An uncached hit asks the book thread to locate it; only that jump's
    // reply decides the page, not an earlier prefetch. Stepping with the
    // folded › keeps the bar folded.
    tap(&mut r, &mut cx, fold);
    tap(&mut r, &mut cx, next.center());
    let (jump, highlight) = match drain().as_slice() {
        [Command::Position { position, jump, .. }, Command::Select { request, .. }] => {
            assert_eq!(*position, Position("hit-7".into()));
            assert_eq!(request.page, 7);
            (*jump, *request)
        }
        _ => panic!("expected a jump and a highlight"),
    };
    r.receive(Reply::Page(page(4)), &mut cx);
    assert_eq!(r.shown.as_ref().unwrap().number, 3);
    // The highlight found before its page arrives waits for it; the bar
    // stays folded.
    let rects = vec![Rect::new(10, 400, 50, 15)];
    let found = Selection { rects: rects.clone(), ..found };
    r.receive(Reply::Selection { request: highlight, result: Ok(Some(found)) }, &mut cx);
    assert!(r.highlight.is_none(), "a different page drops the old highlight");
    r.receive(Reply::Jumped { jump, page: page(7) }, &mut cx);
    assert_eq!(r.shown.as_ref().unwrap().number, 7);
    assert_eq!(r.highlight.as_ref().map(|(_, r)| r.clone()), Some(rects));
    assert!(folded(&r));
    assert_eq!(r.search.current, Some(1));

    r.on_bar(BarEvent::Return, &mut cx);
    let jump = match drain().as_slice() {
        [Command::Position { position, jump, .. }] if *position == Position("page-2".into()) => *jump,
        _ => panic!("expected a jump back to the origin"),
    };
    r.receive(Reply::Jumped { jump, page: page(2) }, &mut cx);
    assert_eq!(r.shown.as_ref().unwrap().number, 2);
    r.cache.insert(page(3), (2, 0));
    assert!(r.search.origin.is_none() && r.search_bar.is_none());
    let forward = Point::new(590, 700);
    r.on_gesture(Gesture::Down(forward), &mut cx);
    r.on_gesture(Gesture::Tap(forward), &mut cx);
    assert_eq!(r.shown.as_ref().unwrap().number, 3, "normal reading resumes");

    // The session survives; a relayout re-runs the query for its pages.
    r.open_search(None, &mut cx);
    assert_eq!(r.search.hits.len(), 2);
    assert!(drain().is_empty());
    r.overlay = Overlay::None;
    r.changed();
    // A hit stepped to during the debounce keeps the old hits and goes by
    // its text position; the search waits for the Layout.
    r.on_bar(BarEvent::Previous, &mut cx);
    assert!(drain().is_empty());
    assert_eq!((r.search.hits.len(), r.pending_position.clone()), (2, Some(Position("hit-3".into()))));
    cx.now = Instant::now() + Duration::from_secs(1);
    r.on_tick(&mut cx);
    match drain().as_slice() {
        [Command::Layout { generation: 2, .. }, Command::Search { request, query }] => {
            assert_eq!((request.generation, query.as_str()), (2, "Ada"));
        }
        _ => panic!("expected a relayout and a fresh search"),
    }
    // Closing the bar after a sleep interrupted the search doesn't restart it.
    r.search.cancel(&r.worker);
    drain();
    r.on_bar(BarEvent::Close, &mut cx);
    assert!(drain().is_empty());
}

#[test]
fn grayscale_pages_restore_after_menus_usb_and_wake_with_or_without_bars() {
    use crate::{
        app::App,
        geom::Point,
        platform::{DeviceInfo, Update},
    };
    let info =
        DeviceInfo { name: "test".into(), width: 600, height: 800, dpi: 150, color: crate::gfx::ColorMode::Gray8 };
    let screen = Rect::new(0, 0, 600, 800);
    let root = std::env::temp_dir().join(format!("verso-gray-reader-{}", std::process::id()));
    for (top, bottom) in [(false, false), (false, true), (true, true)] {
        let page = |number| {
            Arc::new(Page {
                generation: 1,
                number,
                part: 0,
                parts: 1,
                color: crate::gfx::ColorMode::Gray8,
                pixels: (0..600 * 800).map(|i| ((i + number * 31) % 256) as u8).collect::<Vec<_>>().into(),
                position: Position(format!("page-{number}")),
                progress: 2500,
                offset: None,
                images: false,
                annotation_revision: 0,
                contrast: 0,
                dark: false,
                annotations: vec![],
                painted: vec![],
                links: vec![],
                image_rects: vec![],
            })
        };
        let mut reader = Reader::new(
            screen,
            Rc::new(Worker::stub()),
            Store::at(root.clone()),
            "book".into(),
            1,
            Settings {
                page_layout: crate::page_layout::PageLayout {
                    progress: crate::page_layout::ProgressLine::Top,
                    ..with_bars(top, bottom).page_layout
                },
                ..Settings::default()
            },
            Vec::new(),
            Position::default(),
        );
        reader.shown = Some(page(0));
        reader.cache.insert(page(1), (0, 0));
        reader.pages = 3;
        reader.laying_out = false;
        let mut app = App::new(&info, Theme::for_dpi(150), Box::new(reader));
        app.refresh_all(RefreshMode::Page);
        assert_eq!(app.frame(), vec![Update { rect: screen, mode: RefreshMode::Page }]);
        let first = app.canvas().gray_data().to_vec();
        for _ in 0..2 {
            app.on_gesture(Gesture::Down(Point::new(300, 400)));
            app.on_gesture(Gesture::Tap(Point::new(300, 400)));
            assert!(!app.frame().is_empty());
        }
        assert_eq!(app.canvas().gray_data(), first);
        // The next cached turn must bypass comparison even after an overlay.
        app.on_gesture(Gesture::Tap(Point::new(550, 400)));
        assert_eq!(app.frame(), vec![Update { rect: screen, mode: RefreshMode::Page }]);
        app.after_present();
        let second = app.canvas().gray_data().to_vec();
        assert_ne!(first, second);
        app.on_usb(true);
        assert!(!app.frame().is_empty());
        app.on_usb(false);
        assert!(!app.frame().is_empty());
        assert_eq!(app.canvas().gray_data(), second);
        app.on_sleep();
        assert!(app.frame().is_empty());
        app.on_wake();
        assert_eq!(app.frame(), vec![Update { rect: screen, mode: RefreshMode::Full }]);
        assert_eq!(app.canvas().gray_data(), second);
        app.on_tick(Instant::now() + Duration::from_secs(2));
        assert_eq!(app.frame(), vec![Update { rect: Rect::new(0, 719, 600, 81), mode: RefreshMode::Ui }]);
        assert_eq!(app.canvas().gray_data(), second);
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn cache_replies_and_bare_touches_do_not_invalidate_but_pages_and_controls_do() {
    use crate::geom::Point;
    let theme = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1272, 1696);
    let mut r = Reader::new(
        screen,
        Rc::new(Worker::stub()),
        Store::at(std::env::temp_dir().join("verso-redraw-test-unused")),
        "book".into(),
        1,
        Settings::default(),
        Vec::new(),
        Position::default(),
    );
    let mut cx = EventCx {
        theme: &theme,
        screen,
        now: Instant::now(),
        toast: &mut None,
        forced: &mut Vec::new(),
        needs_redraw: &mut false,
        battery: None,
        dark: false,
    };
    let page = |generation, number| {
        Reply::Page(Arc::new(Page {
            generation,
            number,
            part: 0,
            parts: 1,
            color: crate::gfx::ColorMode::Gray8,
            pixels: Vec::new().into(),
            position: Position(format!("page-{number}")),
            progress: 2500,
            offset: None,
            images: false,
            annotation_revision: 0,
            contrast: 0,
            dark: false,
            annotations: vec![],
            painted: vec![],
            links: vec![],
            image_rects: vec![],
        }))
    };
    r.receive(
        Reply::Opened {
            generation: 1,
            metadata: Metadata::default(),
            toc: Vec::new(),
            page_map: Default::default(),
            pages: 10,
            current: 0,
            part: 0,
            pdf: None,
            lost: false,
        },
        &mut cx,
    );
    assert!(!*cx.needs_redraw);
    r.receive(page(1, 0), &mut cx);
    assert!(*cx.needs_redraw);
    *cx.needs_redraw = false;
    cx.forced.clear();
    for reply in [page(1, 0), page(1, 1), page(0, 2)] {
        r.receive(reply, &mut cx);
        assert!(!*cx.needs_redraw);
        assert!(cx.forced.is_empty());
    }
    assert!(r.cache.get(1, 0).is_some());
    // Only inward swipes up from the bottom edge open the controls (the
    // top edge belongs to the Top Drawer, in `App`). Opening them
    // preserves the displayed page and requests a redraw.
    for (dir, from_y, to_y, opens) in [
        (Direction::Down, 0, 400, false),
        (Direction::Down, 168, 500, false),
        (Direction::Down, 169, 500, false),
        (Direction::Up, 1695, 1300, true),
        (Direction::Up, 1527, 1200, true),
        (Direction::Up, 1526, 1200, false),
        (Direction::Up, 100, 0, false),
        (Direction::Down, 1600, 1695, false),
        (Direction::Down, 700, 1100, false),
        (Direction::Up, 1100, 700, false),
    ] {
        let from = Point::new(636, from_y);
        let to = Point::new(636, to_y);
        for g in [Gesture::Down(from), Gesture::Move(to), Gesture::Swipe { dir, from, to }] {
            r.on_gesture(g, &mut cx);
        }
        assert_eq!(matches!(r.overlay, Overlay::Menu(_)), opens, "{dir:?} from {from_y}");
        assert_eq!(*cx.needs_redraw, opens);
        assert_eq!(r.target, 0);
        assert_eq!(r.shown.as_ref().unwrap().number, 0);
        assert!(cx.forced.is_empty());
        r.overlay = Overlay::None;
        *cx.needs_redraw = false;
    }
    // A touch that starts right after the opening swipe, like the rest of
    // a swipe the panel lost halfway, moves nothing. A later one does.
    let from = Point::new(636, 1600);
    r.on_gesture(Gesture::Down(from), &mut cx);
    r.on_gesture(Gesture::Swipe { dir: Direction::Up, from, to: Point::new(636, 1480) }, &mut cx);
    let Overlay::Menu(menu) = &r.overlay else { panic!("menu did not open") };
    let on_slider = menu.progress.rect().center();
    let opened = cx.now;
    for (start, end, jumps) in [(249, 600, false), (700, 750, true)] {
        cx.now = opened + Duration::from_millis(start);
        r.on_gesture(Gesture::Down(on_slider), &mut cx);
        cx.now = opened + Duration::from_millis(end);
        r.on_gesture(Gesture::Tap(on_slider), &mut cx);
        assert_eq!(r.target != 0, jumps, "touch {start} ms after the swipe");
    }
    r.target = 0;
    r.turn_pending = false;
    r.overlay = Overlay::None;
    r.back = None;
    *cx.needs_redraw = false;
    // Horizontal swipes still turn pages, including from the same edges.
    for (dir, from_y, expected) in [(Direction::Left, 100, 1), (Direction::Right, 1600, 0)] {
        let (from_x, to_x) = if dir == Direction::Left { (1000, 300) } else { (300, 1000) };
        r.on_gesture(Gesture::Swipe { dir, from: Point::new(from_x, from_y), to: Point::new(to_x, from_y) }, &mut cx);
        assert!(matches!(r.overlay, Overlay::None));
        assert_eq!(r.shown.as_ref().unwrap().number, expected);
        assert!(*cx.needs_redraw);
        *cx.needs_redraw = false;
        cx.forced.clear();
    }
    let p = Point::new(1100, 1000);
    for g in [Gesture::Down(p), Gesture::Move(p), Gesture::Cancel(p)] {
        r.on_gesture(g, &mut cx);
        assert!(!*cx.needs_redraw);
    }
    // A cached turn updates both page and footer and keeps the refresh policy.
    r.on_gesture(Gesture::Tap(p), &mut cx);
    assert!(*cx.needs_redraw);
    assert_eq!(r.shown.as_ref().unwrap().number, 1);
    assert_eq!(cx.forced.len(), 1);
    *cx.needs_redraw = false;
    r.on_gesture(Gesture::Tap(Point::new(636, 848)), &mut cx);
    assert!(*cx.needs_redraw);
    let slider = match &r.overlay {
        Overlay::Menu(menu) => menu.progress.rect(),
        _ => panic!("menu did not open"),
    };
    for g in [Gesture::Down(slider.center()), Gesture::Move(Point::new(slider.right(), slider.center().y))] {
        *cx.needs_redraw = false;
        r.on_gesture(g, &mut cx);
        assert!(*cx.needs_redraw, "slider must update before release");
    }
}
#[test]
fn failed_opens_keep_state_successful_presentation_unhides_keeps_finished_and_saves_preserve_later_flags()
-> anyhow::Result<()> {
    let root = std::env::temp_dir().join(format!("verso-reader-library-{}", std::process::id()));
    let store = Store::at(root.clone());
    let saved = BookState {
        position: Position("old".into()),
        finished: true,
        hidden_from_continue: true,
        last_opened: 10,
        dictionary_set: Some("english".into()),
        ..Default::default()
    };
    store.save_book("book", &saved)?;
    let screen = Rect::new(0, 0, 20, 20);
    let mut r = Reader::new(
        screen,
        Rc::new(Worker::stub()),
        store.clone(),
        "book".into(),
        1,
        store.settings(),
        Vec::new(),
        saved.position,
    );
    let theme = Theme::for_dpi(300);
    let mut toast = None;
    let mut forced = Vec::new();
    let mut cx = EventCx {
        theme: &theme,
        screen,
        now: Instant::now(),
        toast: &mut toast,
        forced: &mut forced,
        needs_redraw: &mut false,
        battery: None,
        dark: false,
    };
    r.receive(Reply::Error { generation: 1, message: "failed open".into() }, &mut cx);
    assert!(cx.toast.is_none(), "without a page, the error is shown once, by the screen itself");
    r.after_present();
    assert!(r.open_error().is_some());
    assert!(store.book("book").finished && store.book("book").hidden_from_continue);
    assert_eq!(store.book("book").last_opened, 10);
    let page = |number| {
        Arc::new(Page {
            generation: 1,
            number,
            part: 0,
            parts: 1,
            color: crate::gfx::ColorMode::Gray8,
            pixels: vec![255; 400].into(),
            position: Position(format!("page-{number}")),
            progress: 2500,
            offset: None,
            images: false,
            annotation_revision: 0,
            contrast: 0,
            dark: false,
            annotations: vec![],
            painted: vec![],
            links: vec![],
            image_rects: vec![],
        })
    };
    r.receive(
        Reply::Opened {
            generation: 1,
            metadata: Metadata::default(),
            toc: Vec::new(),
            page_map: Default::default(),
            pages: 10,
            current: 0,
            part: 0,
            pdf: None,
            lost: false,
        },
        &mut cx,
    );
    r.receive(Reply::Page(page(0)), &mut cx);
    // A render reply alone must not overwrite the old place before presentation.
    assert_eq!(store.book("book").position.0, "old");
    r.after_present();
    r.flush_position()?;
    let mut state = store.book("book");
    // Finished is sticky: opening only unhides.
    assert!(state.finished && !state.hidden_from_continue);
    assert!(state.last_opened > 10);
    assert_eq!(state.dictionary_set.as_deref(), Some("english"));
    state.dictionary_set = Some("russian".into());
    state.hidden_from_continue = true;
    store.save_book("book", &state)?;
    r.target = 1;
    r.receive(Reply::Page(page(1)), &mut cx);
    r.after_present();
    r.flush_position()?;
    assert!(store.book("book").hidden_from_continue);
    assert_eq!(store.book("book").position.0, "page-1");
    assert_eq!(store.book("book").dictionary_set.as_deref(), Some("russian"));
    // Cached neighbours, stale generations and an undisplayed target must
    // not replace the last submitted position at any lifecycle barrier.
    r.receive(Reply::Page(page(2)), &mut cx);
    let mut stale = (*page(0)).clone();
    stale.generation = 0;
    r.receive(Reply::Page(Arc::new(stale)), &mut cx);
    r.target = 3;
    r.receive(Reply::Page(page(3)), &mut cx);
    r.on_sleep();
    assert_eq!(store.book("book").page, 1);
    r.on_quit()?;
    assert_eq!(store.book("book").page, 1);
    r.close()?;
    assert_eq!(store.book("book").page, 1);
    // Close let the pages go; page 3 arrives again for the rest.
    r.receive(Reply::Page(page(3)), &mut cx);
    r.after_present();
    r.on_sleep();
    assert_eq!(store.book("book").page, 3);
    r.target = 4;
    r.receive(Reply::Page(page(4)), &mut cx);
    r.after_present();
    r.on_quit()?;
    assert_eq!(store.book("book").page, 4);
    r.target = 5;
    r.receive(Reply::Page(page(5)), &mut cx);
    r.after_present();
    r.close()?;
    assert_eq!(store.book("book").page, 5);

    // An actual filesystem failure is visible, blocks close/exit, and
    // survives sleep until recovery. Retrying saves the latest display.
    *cx.toast = None;
    let backup = root.with_extension("backup");
    std::fs::rename(&root, &backup)?;
    std::fs::write(&root, b"blocked directory")?;
    r.target = 6;
    r.receive(Reply::Page(page(6)), &mut cx);
    r.after_present();
    assert!(r.persistence.flush().is_err());
    r.on_background(&mut cx);
    assert!(cx.toast.is_some());
    assert!(r.save_error.is_some());
    *cx.toast = None;
    r.on_background(&mut cx);
    assert!(cx.toast.is_none(), "an unrelated wakeup doesn't toast the same failure again");
    assert!(r.close().is_err());
    assert!(r.on_quit().is_err());
    r.on_sleep();
    assert!(r.save_error.is_some());
    std::fs::remove_file(&root)?;
    std::fs::rename(&backup, &root)?;
    r.close()?;
    assert!(r.save_error.is_none());
    assert_eq!(store.book("book").page, 6);
    drop(r);
    std::fs::remove_dir_all(root)?;
    Ok(())
}

/// A reader on page `at` of a laid-out book with `pages` pages, its
/// label loaded from `saved` as on open.
fn end_reader(name: &str, pages: usize, at: usize, saved: BookState) -> (Reader, std::sync::mpsc::Receiver<Command>) {
    remove_store(name);
    let (mut r, commands) = test_reader(name);
    r.store.save_book("book", &saved).unwrap();
    r.finished = saved.finished;
    r.rereading = saved.finished && saved.rereading;
    r.did_not_finish = saved.did_not_finish && !saved.finished;
    r.pages = pages;
    r.laying_out = false;
    r.target = at;
    r.shown = Some(test_page(1, at));
    (r, commands)
}
/// Puts `number` on screen as a page turn would, without a tap.
fn place(r: &mut Reader, number: usize) {
    r.target = number;
    r.shown = Some(test_page(1, number));
}
fn tap_side(r: &mut Reader, theme: &Theme, forward: bool, next: usize) -> Action {
    r.cache.insert(test_page(1, next), (r.target, 0));
    let p = crate::geom::Point::new(if forward { 550 } else { 50 }, 400);
    let mut action = Action::None;
    test_cx(theme, |cx| {
        r.on_gesture(Gesture::Down(p), cx);
        action = r.on_gesture(Gesture::Tap(p), cx);
    });
    r.after_present();
    action
}
fn saved_state(r: &mut Reader) -> BookState {
    r.persistence.flush().unwrap();
    r.store.book("book")
}

#[test]
fn jumps_never_mark_the_book_and_a_forward_turn_onto_the_last_page_does() {
    let theme = Theme::for_dpi(150);
    let name = "end-jumps";
    let (mut r, commands) = end_reader(name, 5, 3, BookState::default());
    let not_marked = |r: &mut Reader, how: &str| {
        assert_eq!(r.shown.as_ref().unwrap().number, 4, "{how}: on the last page");
        assert!(!r.finished && !saved_state(r).finished, "{how} doesn't mark");
        place(r, 3);
    };
    // The progress slider, even by one page.
    r.cache.insert(test_page(1, 4), (3, 0));
    test_cx(&theme, |cx| r.go_to(4, false, cx));
    r.after_present();
    not_marked(&mut r, "the slider");
    // Contents, search hits, links, footnotes, bookmarks and Go there all
    // jump to a position: one already laid out, and one the book thread finds.
    r.cache.insert(test_page(1, 4), (3, 0));
    test_cx(&theme, |cx| {
        r.jump_position(Some(4), Position("page-4".into()), cx);
    });
    not_marked(&mut r, "a jump to a cached page");
    r.cache.reset(1);
    test_cx(&theme, |cx| {
        r.jump_away(None, Position("page-4".into()), cx);
        let jump = r.jump;
        assert!(jump > 0);
        r.receive(Reply::Jumped { jump, page: test_page(1, 4) }, cx);
    });
    not_marked(&mut r, "a jump the book thread finds");
    // A layout change that lands on the last page.
    r.laying_out = true;
    r.target = 4;
    test_cx(&theme, |cx| r.receive(Reply::Page(test_page(1, 4)), cx));
    not_marked(&mut r, "a layout change");
    // Opening at the saved position on the last page.
    let (mut opened, _opened_commands) = end_reader("end-jumps-open", 5, 0, BookState::default());
    opened.shown = None;
    opened.laying_out = true;
    test_cx(&theme, |cx| {
        opened.receive(
            Reply::Opened {
                generation: 1,
                metadata: Metadata::default(),
                toc: Vec::new(),
                page_map: Default::default(),
                pages: 5,
                current: 4,
                part: 0,
                pdf: None,
                lost: false,
            },
            cx,
        );
        opened.receive(Reply::Page(test_page(1, 4)), cx);
    });
    opened.after_present();
    not_marked(&mut opened, "the position restored on open");

    // A forward turn onto the last page marks it, with nothing drawn but the page.
    tap_side(&mut r, &theme, true, 4);
    assert!(matches!(r.overlay, Overlay::None));
    let state = saved_state(&mut r);
    assert!(state.finished && !state.rereading && state.status_at > 0 && state.page == 4);
    let _ = commands.try_iter().count();
    drop((r, opened));
    remove_store(name);
    remove_store("end-jumps-open");
}

#[test]
fn a_tap_past_the_last_page_opens_the_sheet_with_undo_next_and_home() {
    use crate::geom::Point;
    let theme = Theme::for_dpi(150);
    let name = "end-sheet";
    let (mut r, _commands) = end_reader(name, 5, 4, BookState::default());
    // Three books in the folder, in natural order: 1, 2, 10.
    let folder = std::path::Path::new("/books/series");
    let books: Vec<_> = ["Book 10", "Book 2", "Book 1"]
        .iter()
        .enumerate()
        .map(|(i, title)| {
            let mut book = crate::library::selection_tests::book(i);
            book.path = folder.join(format!("{title}.epub"));
            book.metadata.title = format!("The {title}");
            book
        })
        .collect();
    let mut elsewhere = crate::library::selection_tests::book(7);
    elsewhere.path = "/books/Book 3.epub".into();
    let index = crate::library::LibraryIndex {
        version: crate::library::LibraryIndex::VERSION,
        books: [books.clone(), vec![elsewhere]].concat(),
        empty_folders: vec![],
    };
    r.store.save_library(&index).unwrap();
    r.book_path = Some(folder.join("Book 2.epub"));
    r.metadata.title = "The Book 2".into();
    let open = |r: &mut Reader| {
        tap_side(r, &theme, true, 4);
        let Overlay::End(sheet) = &r.overlay else { panic!("the sheet opens") };
        sheet.buttons()
    };

    // Reached by a jump, so not yet marked: the tap past marks it.
    let (undo, _, next) = open(&mut r);
    assert!(next.is_some(), "the folder has a next book");
    assert_eq!(r.next_book.clone().flatten().map(|b| b.metadata.title), Some("The Book 10".into()));
    let marked = saved_state(&mut r);
    assert!(marked.finished && marked.status_at > 0);
    // Undo unmarks it and closes the sheet.
    tap_at(&mut r, &theme, undo.center());
    assert!(matches!(r.overlay, Overlay::None));
    let undone = saved_state(&mut r);
    assert!(!undone.finished && !undone.rereading && undone.status_at >= marked.status_at);
    // Tapping past again marks it again. A tap outside, a backward swipe
    // and the back button close the sheet; the book stays finished.
    open(&mut r);
    assert!(saved_state(&mut r).finished);
    tap_at(&mut r, &theme, Point::new(300, 100));
    assert!(matches!(r.overlay, Overlay::None) && r.target == 4);
    open(&mut r);
    r.cache.insert(test_page(1, 3), (4, 0));
    test_cx(&theme, |cx| {
        r.on_gesture(
            Gesture::Swipe { dir: Direction::Right, from: Point::new(100, 400), to: Point::new(500, 400) },
            cx,
        );
    });
    assert!(matches!(r.overlay, Overlay::None) && r.shown.as_ref().unwrap().number == 3, "closed and turned back");
    place(&mut r, 4);
    open(&mut r);
    r.cache.insert(test_page(1, 3), (4, 0));
    test_cx(&theme, |cx| {
        r.on_key(KeyAction::PageNext, cx);
        assert!(matches!(r.overlay, Overlay::End(_)), "forward does nothing over the sheet");
        r.on_key(KeyAction::PagePrev, cx);
    });
    assert!(matches!(r.overlay, Overlay::None) && r.shown.as_ref().unwrap().number == 3);
    assert!(saved_state(&mut r).finished);
    // Next closes the book and opens the next one in the folder.
    place(&mut r, 4);
    let (_, _, next) = open(&mut r);
    let mut action = Action::None;
    test_cx(&theme, |cx| {
        r.on_gesture(Gesture::Down(next.unwrap().center()), cx);
        action = r.on_gesture(Gesture::Tap(next.unwrap().center()), cx);
    });
    assert!(matches!(action, Action::Pop));
    assert!(matches!(r.take_leave(), Leave::Next(book) if book.path == folder.join("Book 10.epub")));
    assert!(matches!(r.take_leave(), Leave::Back), "asked once");
    drop(r);

    // The last book in the folder: no Next, and Home goes home.
    let (mut r, _commands) = end_reader(name, 1, 0, BookState::default());
    r.book_path = Some(folder.join("Book 10.epub"));
    tap_side(&mut r, &theme, true, 0);
    let Overlay::End(sheet) = &r.overlay else { panic!("a one-page book's sheet") };
    let (_, home, next) = sheet.buttons();
    assert!(next.is_none(), "no next book at the end of the folder");
    tap_at(&mut r, &theme, home.center());
    assert!(matches!(r.take_leave(), Leave::Home));
    assert!(r.store.book("book").finished, "saved on close");
    drop(r);
    remove_store(name);
}

#[test]
fn the_finished_sheet_counts_saved_and_unwritten_reading() {
    let theme = Theme::for_dpi(150);
    let name = "end-read";
    // The sheet's line after the last page was read for `secs`, unwritten.
    let read_line = |saved: BookState, secs: u64| {
        let (mut r, _commands) = end_reader(name, 5, 4, saved.clone());
        r.stats_saved = saved.stats.unwrap_or_default();
        if secs > 0 {
            let at =
                Moment { mono: Instant::now() - Duration::from_secs(secs), unix: crate::update::unix_now() - secs };
            r.stats.show(at, PageMark { generation: 1, number: 4, offset: None }, Turn::Jump);
        }
        tap_side(&mut r, &theme, true, 4);
        let Overlay::End(sheet) = &r.overlay else { panic!("the sheet opens") };
        let line = sheet.read().map(str::to_owned);
        drop(r);
        remove_store(name);
        line
    };
    let earlier = crate::stats::BookStats {
        read_secs: 3600,
        days_read: 2,
        last_read_day: "2020-01-02".into(),
        ..Default::default()
    };
    let saved = BookState { stats: Some(earlier), ..Default::default() };
    assert_eq!(read_line(saved.clone(), 0).as_deref(), Some("Read in 1 h across 2 days"));
    // Today's sitting, not yet written, adds its time and its day.
    assert_eq!(read_line(saved, 120).as_deref(), Some("Read in 1 h 2 min across 3 days"));
    assert_eq!(read_line(BookState::default(), 120).as_deref(), Some("Read in 2 min"), "read in one sitting");
    assert_eq!(read_line(BookState::default(), 30), None, "under a minute");
}

#[test]
fn a_pdf_is_finished_only_by_turning_onto_the_last_part_of_the_last_page() {
    let (mut r, _commands) = end_reader("end-pdf-parts", 5, 3, BookState::default());
    let part = |part| Page { part, parts: 2, ..(*test_page(1, 4)).clone() };
    r.turned_forward_onto(&part(0));
    assert!(!r.finished);
    r.turned_forward_onto(&part(1));
    assert!(r.finished);
    drop(r);
    remove_store("end-pdf-parts");
}

#[test]
fn turning_pages_in_a_finished_book_rereads_it_until_the_end_again() {
    let theme = Theme::for_dpi(150);
    let name = "end-reread";
    let finished = BookState { finished: true, status_at: 100, ..Default::default() };
    let (mut r, _commands) = end_reader(name, 5, 1, finished.clone());
    // Looking around: a backward turn and a jump don't start a re-read.
    tap_side(&mut r, &theme, false, 0);
    r.cache.insert(test_page(1, 2), (2, 0));
    test_cx(&theme, |cx| {
        r.jump_position(Some(2), Position("page-2".into()), cx);
    });
    assert_eq!(r.shown.as_ref().unwrap().number, 2);
    r.after_present();
    let state = saved_state(&mut r);
    assert!(state.finished && !state.rereading);
    // The first forward turn does, keeping the finished date.
    tap_side(&mut r, &theme, true, 3);
    let state = saved_state(&mut r);
    assert!(state.finished && state.rereading && state.status_at == 100 && state.continues());
    // The end again ends the re-read and moves the date.
    tap_side(&mut r, &theme, true, 4);
    let state = saved_state(&mut r);
    assert!(state.finished && !state.rereading && state.status_at > 100);
    let date = state.status_at;
    // Paging back and on in the same session doesn't start another.
    tap_side(&mut r, &theme, false, 3);
    tap_side(&mut r, &theme, false, 2);
    tap_side(&mut r, &theme, true, 3);
    let state = saved_state(&mut r);
    assert!(!state.rereading && state.status_at == date);
    drop(r);
    // A session whose first forward turn lands on the last page leaves
    // a finished book as it was.
    let (mut r, _commands) = end_reader(name, 5, 3, finished);
    tap_side(&mut r, &theme, true, 4);
    tap_side(&mut r, &theme, false, 3);
    tap_side(&mut r, &theme, false, 2);
    tap_side(&mut r, &theme, true, 3);
    let state = saved_state(&mut r);
    assert!(state.finished && !state.rereading && state.status_at == 100);
    drop(r);
    // A did-not-finish book stays DNF when peeking or paging back, and resumes
    // on the first forward page turn.
    let dnf = BookState { did_not_finish: true, status_at: 100, ..Default::default() };
    let (mut r, _commands) = end_reader(name, 5, 1, dnf);
    tap_side(&mut r, &theme, false, 0);
    let state = saved_state(&mut r);
    assert!(state.did_not_finish && state.status_at == 100);
    tap_side(&mut r, &theme, true, 1);
    let state = saved_state(&mut r);
    assert!(!state.did_not_finish && !state.finished && state.status_at > 100 && state.continues());
    drop(r);
    remove_store(name);
}

#[test]
fn queued_turns_in_one_batch_skip_intermediate_pages() {
    let (mut r, commands) = test_reader("batch-skip");
    let theme = Theme::for_dpi(150);
    r.pages = 20;
    r.laying_out = false;
    r.target = 5;
    r.shown = Some(test_page(1, 5));
    r.cache.insert(test_page(1, 5), (5, 0));
    r.cache.insert(test_page(1, 6), (5, 0)); // already prefetched
    let forward = crate::geom::Point::new(500, 400);
    let back = crate::geom::Point::new(50, 400);

    // Three rapid forward taps queued together skip cached page 6 and uncached page 7.
    test_cx(&theme, |cx| {
        r.begin_batch();
        for _ in 0..3 {
            r.on_gesture(Gesture::Tap(forward), cx);
        }
        assert_eq!(r.target, 8);
        assert_eq!(r.shown.as_ref().unwrap().number, 5);
        assert!(!*cx.needs_redraw);
        assert!(cx.forced.is_empty());
        assert!(commands.try_iter().next().is_none());
        r.finish_batch(cx);
        assert_eq!(r.shown.as_ref().unwrap().number, 5, "stale cached page 6 must not be shown");
        assert!(cx.forced.is_empty());
        let requested: Vec<_> = commands
            .try_iter()
            .filter_map(|c| match c {
                Command::Page { number, .. } => Some(number),
                _ => None,
            })
            .collect();
        assert_eq!(requested, vec![8], "only the final target page should be requested");
        r.receive(Reply::Page(test_page(1, 8)), cx);
        assert_eq!(r.shown.as_ref().unwrap().number, 8);
        assert_eq!(cx.forced.len(), 1);
        // Drain neighbour prefetches queued by display(8).
        let _ = commands.try_iter().count();
    });

    // Forward then back in the same batch cancels out with no redraw or request.
    r.cache.insert(test_page(1, 9), (8, 0));
    test_cx(&theme, |cx| {
        r.begin_batch();
        r.on_gesture(Gesture::Tap(forward), cx);
        r.on_gesture(Gesture::Tap(back), cx);
        r.finish_batch(cx);
        assert_eq!(r.target, 8);
        assert_eq!(r.shown.as_ref().unwrap().number, 8);
        assert!(!*cx.needs_redraw);
        assert!(cx.forced.is_empty());
        assert!(commands.try_iter().next().is_none());
    });

    // A single cached tap in a batch still displays immediately on finish_batch.
    test_cx(&theme, |cx| {
        r.begin_batch();
        r.on_gesture(Gesture::Tap(forward), cx);
        r.finish_batch(cx);
        assert_eq!(r.shown.as_ref().unwrap().number, 9);
        assert_eq!(cx.forced.len(), 1);
    });

    // A background page reply arriving mid-batch doesn't display before later taps run.
    test_cx(&theme, |cx| {
        r.begin_batch();
        r.on_gesture(Gesture::Tap(forward), cx); // target -> 10
        r.receive(Reply::Page(test_page(1, 10)), cx);
        assert_eq!(r.shown.as_ref().unwrap().number, 9);
        r.on_gesture(Gesture::Tap(forward), cx); // target -> 11
        r.finish_batch(cx);
        assert_eq!(r.shown.as_ref().unwrap().number, 9);
        assert_eq!(r.target, 11);
    });

    // A turn followed by opening the menu in the same batch commits the turn first.
    r.shown = Some(test_page(1, 9));
    r.target = 9;
    r.cache.insert(test_page(1, 10), (9, 0));
    test_cx(&theme, |cx| {
        r.begin_batch();
        r.on_gesture(Gesture::Tap(forward), cx);
        r.on_gesture(Gesture::Tap(crate::geom::Point::new(300, 400)), cx);
        r.finish_batch(cx);
        assert_eq!(r.shown.as_ref().unwrap().number, 10);
        assert!(matches!(r.overlay, Overlay::Menu(_)));
    });

    let _ = std::fs::remove_dir_all(settings_path(&r).parent().unwrap());
}

#[test]
fn page_buttons_turn_pages_in_plain_reading_and_page_open_lists() {
    let (mut r, commands) = test_reader("page-buttons");
    let theme = Theme::for_dpi(150);
    r.pages = 20;
    r.laying_out = false;
    r.target = 5;
    r.shown = Some(test_page(1, 5));
    r.cache.insert(test_page(1, 5), (5, 0));
    r.cache.insert(test_page(1, 6), (5, 0));
    r.cache.insert(test_page(1, 4), (5, 0));
    test_cx(&theme, |cx| {
        r.on_key(KeyAction::PageNext, cx);
        assert_eq!(r.target, 6);
        assert_eq!(r.shown.as_ref().unwrap().number, 6, "a cached page shows at once");
        r.cache.insert(test_page(1, 5), (6, 0));
        r.on_key(KeyAction::PagePrev, cx);
        r.on_key(KeyAction::PagePrev, cx);
        assert_eq!(r.target, 4);
    });
    // The first page stays put going back.
    r.target = 0;
    r.shown = Some(test_page(1, 0));
    test_cx(&theme, |cx| {
        r.on_key(KeyAction::PagePrev, cx);
        assert_eq!(r.target, 0);
    });
    // Over the Reader Menu a button does nothing.
    test_cx(&theme, |cx| {
        r.menu(cx);
        assert!(matches!(r.overlay, Overlay::Menu(_)));
        r.on_key(KeyAction::PageNext, cx);
        assert_eq!(r.target, 0);
        assert!(matches!(r.overlay, Overlay::Menu(_)));
    });
    // Over Contents they page its list as a swipe would, not the book.
    let toc: Vec<_> = (0..100)
        .map(|i| TocEntry { title: format!("Chapter {i}"), level: 1, page: i / 5, position: Position(format!("{i}")) })
        .collect();
    r.overlay = Overlay::Contents(Box::new(Contents::new(&theme, r.screen, &toc, 0, r.pages)));
    let contents_page = |r: &Reader| match &r.overlay {
        Overlay::Contents(contents) => contents.visual_state().1.0,
        _ => panic!("Contents closed"),
    };
    test_cx(&theme, |cx| {
        r.on_key(KeyAction::PageNext, cx);
        assert_eq!((contents_page(&r), r.target), (1, 0));
        r.on_key(KeyAction::PagePrev, cx);
        r.on_key(KeyAction::PagePrev, cx);
        assert_eq!(contents_page(&r), 0);
    });
    let _ = commands.try_iter().count();
    let _ = std::fs::remove_dir_all(settings_path(&r).parent().unwrap());
}

#[test]
fn the_corner_and_the_menu_ribbon_toggle_the_bookmark_without_rendering_the_page() {
    use crate::document::{Opening, TextRange};
    use crate::geom::Point;
    let theme = Theme::for_dpi(150);
    let (mut r, commands) = test_reader("bookmarks");
    r.pages = 10;
    r.laying_out = false;
    r.target = 3;
    r.shown = Some(test_page(1, 3));
    r.cache.insert(test_page(1, 3), (3, 0));
    r.cache.insert(test_page(1, 4), (3, 0));
    r.annotations.ready = true;
    let corner = Point::new(598, 2);
    let tap = |r: &mut Reader, p: Point, cx: &mut EventCx| {
        r.on_gesture(Gesture::Down(p), cx);
        r.on_gesture(Gesture::Tap(p), cx);
    };
    let opening = |commands: &std::sync::mpsc::Receiver<Command>| {
        commands.try_iter().find_map(|c| match c {
            Command::Opening(request) => Some(request),
            _ => None,
        })
    };
    let reply = |request| Reply::Opening {
        request,
        result: Ok(Opening {
            range: TextRange { start: Position("/p[3]".into()), end: Position("/p[3]/text().20".into()) },
            text: "It was a bright cold".into(),
        }),
    };
    let draw = |r: &mut Reader| {
        let (mut canvas, mut text, mut icons) =
            (crate::gfx::Canvas::new(600, 800), crate::gfx::TextRenderer::new(), crate::gfx::IconRenderer::default());
        let mut hints = vec![];
        r.draw(&mut DrawCx::new(&mut canvas, &mut text, &mut icons, &theme, &mut hints));
        let mark = r.mark_rect(&theme);
        let inked = canvas.gray_data()[(mark.center().y * 600 + mark.center().x) as usize] == INK;
        (inked, hints.iter().any(|h| h.rect == mark && h.mode == RefreshMode::Fast))
    };
    assert_eq!(draw(&mut r), (false, false));
    // The corner tap asks for the page's opening words, then shows the mark,
    // updating just the corner, fast. The page stays the cached one.
    test_cx(&theme, |cx| tap(&mut r, corner, cx));
    let request = opening(&commands).expect("asks for the opening words");
    assert_eq!((request.page, r.target), (3, 3), "a corner tap never turns the page");
    test_cx(&theme, |cx| r.receive(reply(request), cx));
    assert!(r.annotations.bookmarked(3));
    assert_eq!(draw(&mut r), (true, true));
    assert_eq!(draw(&mut r), (true, false), "the fast update happens once");
    assert!(!commands.try_iter().any(|c| matches!(c, Command::Page { .. } | Command::Resolve { .. })));
    r.annotations.pending = false;
    // The menu's ribbon shows the state and removes it; the menu stays.
    test_cx(&theme, |cx| {
        r.menu(cx);
        let Overlay::Menu(menu) = &r.overlay else { unreachable!() };
        let ribbon = menu.bookmark_rect().center();
        tap(&mut r, ribbon, cx);
    });
    assert!(matches!(r.overlay, Overlay::Menu(_)) && !r.annotations.bookmarked(3));
    assert!(!r.mark_fast, "under the menu the page is drawn again when it closes");
    // Tapping again while the removal saves says it isn't ready yet.
    let mut toast = None;
    let Overlay::Menu(menu) = &r.overlay else { unreachable!() };
    let ribbon = menu.bookmark_rect().center();
    r.on_gesture(
        Gesture::Down(ribbon),
        &mut EventCx {
            theme: &theme,
            screen: r.screen,
            now: Instant::now(),
            toast: &mut toast,
            forced: &mut vec![],
            needs_redraw: &mut false,
            battery: None,
            dark: false,
        },
    );
    r.on_gesture(
        Gesture::Tap(ribbon),
        &mut EventCx {
            theme: &theme,
            screen: r.screen,
            now: Instant::now(),
            toast: &mut toast,
            forced: &mut vec![],
            needs_redraw: &mut false,
            battery: None,
            dark: false,
        },
    );
    assert_eq!(toast.map(|t| t.text).as_deref(), Some(annotations::NOT_READY));
    r.annotations.pending = false;
    r.overlay = Overlay::None;
    // A bookmark with a note is removed only after asking.
    test_cx(&theme, |cx| tap(&mut r, corner, cx));
    let request = opening(&commands).unwrap();
    test_cx(&theme, |cx| r.receive(reply(request), cx));
    r.annotations.pending = false;
    r.annotations.collection.records[0].note = Some("Opening image".into());
    for remove in [false, true] {
        test_cx(&theme, |cx| tap(&mut r, corner, cx));
        let Overlay::RemoveBookmark(confirm) = &r.overlay else { panic!("asks first") };
        let button = if remove { confirm.delete.rect() } else { confirm.cancel.rect() };
        test_cx(&theme, |cx| tap(&mut r, button.center(), cx));
        assert!(matches!(r.overlay, Overlay::None));
        assert_eq!(r.annotations.bookmarked(3), !remove);
    }
    // With the corner tap off, the corner turns the page like the rest of
    // the forward zone.
    r.annotations.pending = false;
    r.settings.bookmark_corner = false;
    test_cx(&theme, |cx| tap(&mut r, corner, cx));
    assert_eq!(r.target, 4);
    assert!(opening(&commands).is_none());
    let _ = std::fs::remove_dir_all(settings_path(&r).parent().unwrap());
}

#[test]
fn menu_opens_quick_settings_and_the_drawer_only_in_plain_reading() {
    let theme = Theme::for_dpi(150);
    let (mut r, _) = test_reader("menu-quick-settings");
    r.pages = 10;
    r.laying_out = false;
    r.metadata.title = "Ender's Game".into();
    assert!(r.allows_top_drawer(), "plain reading");
    assert_eq!(r.top_drawer_book(), Some(TopDrawerBook { title: "Ender's Game".into(), searchable: true }));
    test_cx(&theme, |cx| {
        // Both the Sun button and the Battery indicator close the menu and ask for the drawer.
        for target in [true, false] {
            r.menu(cx);
            assert!(r.allows_top_drawer(), "the drawer replaces the menu");
            let Overlay::Menu(menu) = &r.overlay else { unreachable!() };
            let p = if target { menu.light_rect().center() } else { menu.battery_rect().center() };
            r.on_gesture(Gesture::Down(p), cx);
            assert!(matches!(r.on_gesture(Gesture::Tap(p), cx), Action::OpenTopDrawer));
            assert!(matches!(r.overlay, Overlay::None));
        }
        // In-book drawer actions open search and close the book.
        assert!(matches!(r.on_top_drawer_book(TopDrawerBookAction::Search, cx), Action::None));
        assert!(matches!(r.overlay, Overlay::Search(_)));
        r.overlay = Overlay::None;
        assert!(matches!(r.on_top_drawer_book(TopDrawerBookAction::CloseBook, cx), Action::Pop));
        // A swipe opening the drawer over the menu closes it too.
        r.menu(cx);
    });
    r.top_drawer_opened();
    assert!(matches!(r.overlay, Overlay::None));
    r.top_drawer_opened();
    assert!(matches!(r.overlay, Overlay::None), "nothing else is closed");
    r.text(&theme);
    assert!(!r.allows_top_drawer(), "a sheet is open");
    r.overlay = Overlay::None;
    r.extension = Some(annotations::ExtendBar::new(&theme, r.screen));
    assert!(!r.allows_top_drawer(), "extending a highlight");
    r.extension = None;
    r.selection.extending = true;
    assert!(!r.allows_top_drawer(), "selecting");
    r.selection.clear();
    assert!(r.allows_top_drawer());
    let _ = std::fs::remove_dir_all(settings_path(&r).parent().unwrap());
}

#[test]
fn settings_saved_over_the_book_apply_without_reopening_it() -> anyhow::Result<()> {
    let theme = Theme::for_dpi(150);
    let (mut r, commands) = test_reader("settings-sync");
    let mut settings = r.store.settings();
    settings.typography.size_pt = 20.0;
    settings.tap_zones = crate::reader::TapZones::Halves;
    settings.page_flash = 3;
    settings.dark_page_flash = Some(2);
    settings.dark_chapter_flash = true;
    settings.developer = true;
    settings.page_layout.top.on = true;
    r.store.save_settings(&settings)?;
    r.layout_at = None;
    test_cx(&theme, |cx| r.on_background(cx));
    assert_eq!(r.settings.tap_zones, crate::reader::TapZones::Halves);
    assert_eq!(r.settings.page_flash, 3);
    assert!(r.settings.developer);
    // Setup/Settings turned a bar on and changed text size: both apply and trigger a relayout.
    assert!(r.settings.page_layout.top.on);
    assert_eq!(r.settings.typography.size_pt, 20.0);
    assert!(r.layout_at.is_some());
    // A layout-affecting typography change on its own triggers a relayout.
    r.layout_at = None;
    settings.typography.size_pt = 22.0;
    r.store.save_settings(&settings)?;
    test_cx(&theme, |cx| r.on_background(cx));
    assert_eq!(r.settings.typography.size_pt, 22.0);
    assert!(r.layout_at.is_some());
    // A contrast-only change updates contrast and requests the current page without relayout.
    r.pages = 10;
    r.laying_out = false;
    r.layout_at = None;
    while commands.try_recv().is_ok() {}
    settings.typography.contrast = 4;
    r.store.save_settings(&settings)?;
    test_cx(&theme, |cx| r.on_background(cx));
    assert_eq!(r.settings.typography.contrast, 4);
    assert!(r.layout_at.is_none());
    let sent: Vec<_> = commands.try_iter().collect();
    assert!(sent.iter().any(|c| matches!(c, Command::Contrast(4))));
    assert!(sent.iter().any(|c| matches!(c, Command::Page { .. })));
    // Pending reader-side text/layout saves keep external typography and page_layout edits out.
    r.settings_save_pending = true;
    r.layout_at = None;
    settings.typography.size_pt = 26.0;
    settings.typography.contrast = 1;
    settings.page_layout.top.on = false;
    r.store.save_settings(&settings)?;
    test_cx(&theme, |cx| r.on_background(cx));
    assert_eq!(r.settings.typography.size_pt, 22.0);
    assert_eq!(r.settings.typography.contrast, 4);
    assert!(r.settings.page_layout.top.on);
    assert!(r.layout_at.is_none());
    assert!(commands.try_recv().is_err());
    r.settings_save_pending = false;
    // On a PDF, external typography saves update stored typography without relayout or Command::Contrast.
    r.pdf = Some(PdfView::default());
    r.layout_at = None;
    settings.typography.size_pt = 24.0;
    settings.typography.contrast = 2;
    settings.page_layout = r.settings.page_layout.clone();
    r.store.save_settings(&settings)?;
    test_cx(&theme, |cx| r.on_background(cx));
    assert_eq!(r.settings.typography.size_pt, 24.0);
    assert_eq!(r.settings.typography.contrast, 2);
    assert!(r.layout_at.is_none());
    assert!(commands.try_recv().is_err());
    settings.typography.contrast = 3;
    r.store.save_settings(&settings)?;
    test_cx(&theme, |cx| r.on_background(cx));
    assert_eq!(r.settings.typography.contrast, 3);
    assert!(r.layout_at.is_none());
    assert!(commands.try_recv().is_err());
    r.pdf = None;
    // Returning from Settings syncs newly saved typography and page_layout immediately and redraws.
    r.layout_at = None;
    settings.typography.size_pt = 18.0;
    settings.page_layout.bottom.on = true;
    r.store.save_settings(&settings)?;
    let mut needs_redraw = false;
    r.on_return(&mut EventCx {
        theme: &theme,
        screen: r.screen,
        now: Instant::now(),
        toast: &mut None,
        forced: &mut vec![],
        needs_redraw: &mut needs_redraw,
        battery: None,
        dark: false,
    });
    assert!(needs_redraw);
    assert_eq!(r.settings.typography.size_pt, 18.0);
    assert!(r.settings.page_layout.bottom.on);
    assert!(r.layout_at.is_some());
    // The new refresh interval applies to the next turns.
    let start = Instant::now();
    let modes: Vec<_> =
        (0..3u32).map(|i| r.refresh.turn(false, false, false, start + i * Duration::from_secs(1))).collect();
    assert_eq!(modes, [RefreshMode::Page, RefreshMode::Page, RefreshMode::Full]);
    // And the dark interval and chapter-start flag.
    let dark: Vec<_> = [(false, 10), (false, 11), (true, 12)]
        .map(|(chapter, s)| r.refresh.turn(false, chapter, true, start + Duration::from_secs(s)))
        .into();
    assert_eq!(dark, [RefreshMode::Page, RefreshMode::Full, RefreshMode::Full]);
    let _ = std::fs::remove_dir_all(settings_path(&r).parent().unwrap());
    Ok(())
}

#[test]
fn menu_ignores_noop_outside_down_but_redraws_on_press_drag_and_close() {
    let theme = Theme::for_dpi(150);
    let (mut r, _) = test_reader("menu-noop");
    r.pages = 20;
    r.laying_out = false;
    r.shown = Some(test_page(1, 5));
    r.target = 5;
    let run = |r: &mut Reader, g: Gesture| {
        let mut toast = None;
        let mut forced = Vec::new();
        let mut needs_redraw = false;
        let mut cx = EventCx {
            theme: &theme,
            screen: r.screen,
            now: Instant::now(),
            battery: None,
            toast: &mut toast,
            forced: &mut forced,
            needs_redraw: &mut needs_redraw,
            dark: false,
        };
        r.on_gesture(g, &mut cx);
        needs_redraw
    };
    test_cx(&theme, |cx| r.menu(cx));
    let Overlay::Menu(menu) = &r.overlay else { unreachable!() };
    let outside = crate::geom::Point::new(300, 400);
    let text_btn = menu.button_rects()[2].center();
    let slider_right = crate::geom::Point::new(menu.progress.rect().right() - 4, menu.progress.rect().center().y);
    // Down outside the menu changes nothing visually.
    assert!(!run(&mut r, Gesture::Down(outside)));
    assert!(!run(&mut r, Gesture::Move(outside)));
    // Pressing and cancelling a button redraws immediately.
    assert!(run(&mut r, Gesture::Down(text_btn)));
    assert!(run(&mut r, Gesture::Cancel(text_btn)));
    assert!(!run(&mut r, Gesture::Cancel(text_btn)));
    // Scrubbing the progress slider redraws as value changes.
    assert!(run(&mut r, Gesture::Down(slider_right)));
    assert!(run(&mut r, Gesture::Tap(slider_right)));
    // Tap outside closes the menu and redraws.
    assert!(!run(&mut r, Gesture::Down(outside)));
    assert!(run(&mut r, Gesture::Tap(outside)));
    assert!(matches!(r.overlay, Overlay::None));
    let _ = std::fs::remove_dir_all(settings_path(&r).parent().unwrap());
}

#[test]
fn opening_notice_is_deferred_and_uses_one_full_ui_refresh_when_slow() {
    let theme = Theme::for_dpi(150);
    let (mut r, _) = test_reader("opening-defer");
    // Immediately after open, Reader leaves the canvas intact until OPENING_NOTICE_DELAY.
    assert!(r.waiting_for_open());
    assert!(r.fills_canvas() && r.keeps_canvas());
    assert!(r.deadline().is_some());
    let mut canvas = crate::gfx::Canvas::new(r.screen.w as u32, r.screen.h as u32);
    canvas.fill(119);
    let (mut text, mut icons, mut hints) =
        (crate::gfx::TextRenderer::new(), crate::gfx::IconRenderer::default(), Vec::new());
    r.draw(&mut DrawCx::new(&mut canvas, &mut text, &mut icons, &theme, &mut hints));
    assert!(canvas.gray_data().iter().all(|&p| p == 119), "canvas left untouched during grace period");
    // When the 150 ms timer fires before page 0 arrives, it requests one full Ui refresh.
    let due = r.opening_notice_at.unwrap();
    let mut toast = None;
    let mut forced = Vec::new();
    let mut needs_redraw = false;
    let mut cx = EventCx {
        theme: &theme,
        screen: r.screen,
        now: due,
        battery: None,
        toast: &mut toast,
        forced: &mut forced,
        needs_redraw: &mut needs_redraw,
        dark: false,
    };
    r.on_tick(&mut cx);
    assert!(!r.waiting_for_open());
    assert!(!r.fills_canvas());
    assert!(needs_redraw);
    assert_eq!(forced, vec![crate::platform::Update { rect: r.screen, mode: RefreshMode::Ui }]);
    // The notice appears once, in the middle: no status line above it.
    canvas.fill(crate::ui::theme::PAPER);
    r.draw(&mut DrawCx::new(&mut canvas, &mut text, &mut icons, &theme, &mut hints));
    let status = (theme.mm(16.0) * r.screen.w) as usize..(theme.mm(26.0) * r.screen.w) as usize;
    assert!(canvas.gray_data()[status].iter().all(|&p| p == crate::ui::theme::PAPER));
    // If page 0 arrives before the deadline, the timer is cleared cleanly.
    let (mut r2, _) = test_reader("opening-fast");
    assert!(r2.opening_notice_at.is_some());
    test_cx(&theme, |cx| r2.display(test_page(1, 0), cx));
    assert!(r2.opening_notice_at.is_none());
    assert!(r2.fills_canvas() && !r2.keeps_canvas());
    let _ = std::fs::remove_dir_all(settings_path(&r).parent().unwrap());
    let _ = std::fs::remove_dir_all(settings_path(&r2).parent().unwrap());
}

#[test]
fn resolutions_render_again_only_pages_whose_highlights_change() {
    let theme = Theme::for_dpi(150);
    let (mut r, commands) = test_reader("annotation-frames");
    r.pages = 3;
    test_cx(&theme, |cx| r.receive(Reply::Page(test_page(1, 0)), cx));
    test_cx(&theme, |cx| r.receive(Reply::Page(test_page(1, 1)), cx));
    let screen = r.screen;
    let redrawn = |r: &mut Reader, reply: Reply| {
        let mut needs_redraw = false;
        let mut cx = EventCx {
            theme: &theme,
            screen,
            now: Instant::now(),
            toast: &mut None,
            forced: &mut vec![],
            needs_redraw: &mut needs_redraw,
            battery: None,
            dark: false,
        };
        r.receive(reply, &mut cx);
        needs_redraw
    };
    let rendered = || -> Vec<usize> {
        commands
            .try_iter()
            .filter_map(|c| if let Command::Page { number, .. } = c { Some(number) } else { None })
            .collect()
    };
    let generation = r.cache.generation;
    let resolve = |r: &mut Reader, entries: Vec<crate::document::thread::Resolved>, painted| {
        r.annotations.revision += 1;
        r.annotations.resolving = true;
        let revision = r.annotations.revision;
        redrawn(r, Reply::Resolved { generation, revision, entries, openings: vec![], preview: false, painted })
    };
    rendered();
    // Nothing on these pages, before or after: nothing renders or draws again.
    assert!(!resolve(&mut r, vec![], 1));
    assert!(rendered().is_empty() && !r.annotations.paint_pending);
    // A highlight now on the next page renders just that page again.
    r.annotations.collection.records = vec![crate::annotations::Annotation {
        version: 1,
        kind: crate::annotations::Kind::Highlight,
        style: Default::default(),
        color: Default::default(),
        id: "h".into(),
        book: "book".into(),
        fingerprint: String::new(),
        range: crate::document::TextRange { start: Position::default(), end: Position::default() },
        quotation: "words".into(),
        created: String::new(),
        chapter: String::new(),
        note: None,
        provenance: None,
    }];
    let on = |page, last| vec![crate::document::thread::Resolved { index: 0, page: Some(page), last }];
    assert!(!resolve(&mut r, on(1, 1), 2));
    assert_eq!(rendered(), vec![1]);
    assert!(!r.annotations.paint_pending, "the shown page is still right");
    let mut next = (*test_page(1, 1)).clone();
    next.annotation_revision = 2;
    next.annotations = vec![(0, vec![Rect::new(0, 0, 10, 10)])];
    test_cx(&theme, |cx| r.receive(Reply::Page(Arc::new(next)), cx));
    // Located again after a relayout (painted under the same revision):
    // the pages it painted stay.
    assert!(!resolve(&mut r, on(1, 1), 2));
    assert!(rendered().is_empty() && r.cache.get(1, 0).is_some());
    // Spreading onto the shown page renders it again, and draws it.
    assert!(!resolve(&mut r, on(0, 1), 4));
    assert_eq!(rendered(), vec![0, 1]);
    assert!(r.annotations.paint_pending);
    // A page painted under the replaced resolution is dropped, and can be asked for again.
    let mut old = (*test_page(1, 1)).clone();
    old.annotation_revision = 2;
    let book = crate::library::selection_tests::book(1);
    r.annotations.service =
        Some(crate::annotations::worker::Worker::new(r.store.clone(), book, r.worker.waker(), None));
    test_cx(&theme, |cx| r.receive(Reply::Page(Arc::new(old)), cx));
    assert!(r.cache.get(1, 0).is_none() && r.cache.request(1, 0));
    r.annotations.service = None;
    let mut page = (*test_page(1, 0)).clone();
    page.annotation_revision = 4;
    page.painted = vec![crate::document::thread::Paint {
        rect: Rect::new(0, 0, 10, 10),
        pixels: vec![],
        style: Default::default(),
        color: Default::default(),
        text: None,
        whole: false,
    }];
    assert!(redrawn(&mut r, Reply::Page(Arc::new(page))));
    assert!(!r.annotations.paint_pending);
    let _ = std::fs::remove_dir_all(settings_path(&r).parent().unwrap());
}

#[test]
fn a_style_picked_in_the_details_is_saved_remembered_and_used_by_the_next_highlight() {
    use crate::annotations::{Color, Style};
    let theme = Theme::for_dpi(150);
    let (mut r, commands) = test_reader("highlight-style");
    let book = crate::library::selection_tests::book(1);
    r.annotations.service =
        Some(crate::annotations::worker::Worker::new(r.store.clone(), book, r.worker.waker(), None));
    r.annotations.ready = true;
    let range = crate::document::TextRange { start: Position("/a".into()), end: Position("/b".into()) };
    r.annotations.collection.add(crate::annotations::Annotation {
        version: 1,
        kind: crate::annotations::Kind::Highlight,
        style: Style::Highlight,
        color: Color::Blue,
        id: "h".into(),
        book: "book".into(),
        fingerprint: String::new(),
        range: range.clone(),
        quotation: "words".into(),
        created: String::new(),
        chapter: String::new(),
        note: None,
        provenance: None,
    });
    let _: Vec<_> = commands.try_iter().collect();
    test_cx(&theme, |cx| r.annotation_event(annotations::Event::Style(0, Style::Underline, Color::Blue), cx));
    assert_eq!(r.annotations.collection.records[0].style, Style::Underline);
    assert!(r.annotations.pending && commands.try_iter().any(|c| matches!(c, Command::Resolve { .. })));
    let mark = r.store.settings().highlight;
    assert_eq!((mark.style, mark.color), (Style::Underline, Color::Yellow), "only what was picked");
    r.selection.selected = Some(crate::document::Selection {
        text: "new".into(),
        range,
        rects: vec![],
        start_page: 0,
        start_visible: true,
        end_visible: true,
    });
    let next = r.draft(r.store.settings().highlight).unwrap();
    assert_eq!((next.style, next.color), (Style::Underline, Color::Yellow));
    r.annotations.service = None;
    let _ = std::fs::remove_dir_all(settings_path(&r).parent().unwrap());
}

#[test]
fn non_visual_reader_ticks_do_not_redraw_but_stepper_repeat_does() {
    let theme = Theme::for_dpi(150);
    let (mut r, _) = test_reader("reader-ticks");
    r.opening_notice_at = None;
    r.shown = Some(test_page(1, 0));
    r.laying_out = false;
    let now = Instant::now();
    r.layout_at = Some(now);
    let mut toast = None;
    let mut forced = Vec::new();
    let mut needs_redraw = false;
    let mut cx = EventCx {
        theme: &theme,
        screen: r.screen,
        now,
        battery: None,
        toast: &mut toast,
        forced: &mut forced,
        needs_redraw: &mut needs_redraw,
        dark: false,
    };
    r.on_tick(&mut cx);
    assert!(r.laying_out && r.layout_at.is_none());
    assert!(!needs_redraw, "debounced layout_at sends command without a redundant redraw");
    // Held TextSheet stepper repeats and redraws.
    r.text(&theme);
    let Overlay::Text(sheet) = &mut r.overlay else { unreachable!() };
    let more = sheet.stepper_parts("Size").2.center();
    let _ = sheet.on_gesture(&Gesture::Down(more), &mut r.settings.typography);
    let _ = sheet.on_gesture(&Gesture::LongPress(more), &mut r.settings.typography);
    let repeat_due = r.deadline().expect("stepper repeat deadline");
    let mut needs_redraw = false;
    let mut cx = EventCx {
        theme: &theme,
        screen: r.screen,
        now: repeat_due,
        battery: None,
        toast: &mut toast,
        forced: &mut forced,
        needs_redraw: &mut needs_redraw,
        dark: false,
    };
    r.on_tick(&mut cx);
    assert!(needs_redraw, "held stepper tick updates visible font size");
    let due = r.settings_save_at.expect("the step waits to be saved");
    assert_ne!(r.store.settings().typography, r.settings.typography, "a step isn't written at once");
    r.overlay = Overlay::None;
    test_cx(&theme, |cx| {
        cx.now = due;
        r.on_tick(cx);
    });
    assert_eq!(r.store.settings().typography, r.settings.typography);
    assert!(r.settings_save_at.is_none() && !r.settings_save_pending);
    // Opening the top drawer (the way to Settings) saves a waiting step at once.
    let before = r.settings.typography.clone();
    r.settings.typography.size_pt += 1.0;
    r.text_changed(&before);
    assert!(r.settings_save_at.is_some());
    r.top_drawer_opened();
    assert_eq!(r.store.settings().typography, r.settings.typography);
    assert!(r.settings_save_at.is_none() && !r.settings_save_pending);
    let _ = std::fs::remove_dir_all(settings_path(&r).parent().unwrap());
}

#[test]
fn auto_rotate_waits_for_plain_reading() {
    let (mut r, _) = test_reader("auto-turn");
    assert!(!r.can_auto_turn(), "the book is still being laid out");
    r.laying_out = false;
    assert!(r.can_auto_turn());
    // An overlay would close, and a note being typed would be lost.
    r.text(&Theme::for_dpi(150));
    assert!(!r.can_auto_turn());
}

#[test]
fn contrast_draws_the_page_again_in_the_same_layout() {
    let theme = Theme::for_dpi(150);
    let (mut r, commands) = test_reader("contrast-redraw");
    r.pages = 20;
    r.laying_out = false;
    r.target = 3;
    r.shown = Some(test_page(1, 3));
    r.cache.insert(test_page(1, 4), (3, 0));
    r.text(&theme);
    let more = match &r.overlay {
        Overlay::Text(sheet) => sheet.stepper_parts("Contrast").2.center(),
        _ => unreachable!(),
    };
    test_cx(&theme, |cx| {
        r.on_gesture(Gesture::Down(more), cx);
        r.on_gesture(Gesture::Tap(more), cx);
    });
    assert_eq!(r.settings.typography.contrast, Typography::CONTRAST.step);
    assert!(r.layout_at.is_none() && !r.laying_out, "no layout");
    assert_eq!(r.cache.generation, 1);
    assert!(r.cache.get(4, 0).is_none(), "pages drawn at the old contrast are dropped");
    let sent: Vec<_> = commands.try_iter().collect();
    assert!(matches!(sent.as_slice(), [Command::Contrast(1), Command::Page { generation: 1, number: 3, .. }]));
    // A page drawn before the change is asked for again, not shown.
    test_cx(&theme, |cx| r.receive(Reply::Page(test_page(1, 3)), cx));
    assert_eq!(r.shown.as_ref().unwrap().contrast, 0);
    let mut page = (*test_page(1, 3)).clone();
    page.contrast = 1;
    test_cx(&theme, |cx| r.receive(Reply::Page(Arc::new(page)), cx));
    assert_eq!(r.shown.as_ref().unwrap().contrast, 1);
    let _ = std::fs::remove_dir_all(settings_path(&r).parent().unwrap());
}

#[test]
fn dark_mode_switch_renders_paper_on_timeout_keeps_position_and_handles_stale_replies() {
    let theme = Theme::for_dpi(150);
    let (mut r, commands) = test_reader("dark-switch");
    r.pages = 10;
    r.laying_out = false;
    r.target = 3;
    let mut light_p3 = (*test_page(1, 3)).clone();
    light_p3.pixels = vec![0x10; 600 * 800].into();
    light_p3.offset = Some(1000);
    let light_p3 = Arc::new(light_p3);
    let start = Instant::now();
    at(start, &theme, |cx| r.display(light_p3, cx));
    r.save_pending = false;
    r.bars.speed.add(25.0);
    let samples_before = r.bars.speed.samples;
    r.highlight = Some((SelectionRequest { generation: 1, page: 3, id: 1 }, vec![Rect::new(20, 20, 40, 20)]));
    r.selection.selected = Some(crate::document::Selection {
        text: "word".into(),
        range: crate::document::TextRange { start: Position("s".into()), end: Position("e".into()) },
        rects: vec![Rect::new(30, 80, 50, 20)],
        start_page: 3,
        start_visible: true,
        end_visible: true,
    });
    r.cache.insert(test_page(1, 4), (3, 0));
    let _: Vec<_> = commands.try_iter().collect();

    // Switch to dark mode: cache resets (including requested), shown stays, position/selection/sampler untouched.
    test_cx(&theme, |cx| r.set_dark(true, cx));
    assert!(r.waiting_for_dark());
    assert!(!r.fills_canvas(), "timeout frame clears to dark paper");
    assert_eq!(r.cache.generation, 1);
    assert!(r.cache.get(4, 0).is_none());
    assert!(!r.save_pending && r.selection.selected.is_some());
    let sent: Vec<_> = commands.try_iter().collect();
    assert!(matches!(sent.as_slice(), [Command::Page { generation: 1, number: 3, part: 0, dark: true }]));

    // Timeout draw keeps dark paper (no "Opening book…", no light pixels, no white invert_rect boxes).
    let mut canvas = crate::gfx::Canvas::new(600, 800);
    canvas.set_dark(true);
    canvas.fill(crate::ui::theme::PAPER);
    let (mut text, mut icons, mut hints) =
        (crate::gfx::TextRenderer::new(), crate::gfx::IconRenderer::default(), Vec::new());
    {
        let mut cx = DrawCx::new(&mut canvas, &mut text, &mut icons, &theme, &mut hints);
        r.draw(&mut cx);
    }
    assert_eq!(canvas.gray_data()[100 * 600 + 100], crate::ui::theme::PAPER, "timeout shows paper, not old page");
    assert_eq!(canvas.gray_data()[25 * 600 + 25], crate::ui::theme::PAPER, "highlight invert suppressed");
    assert_eq!(canvas.gray_data()[90 * 600 + 40], crate::ui::theme::PAPER, "selection invert suppressed");
    assert_eq!(canvas.gray_data()[400 * 600 + 300], crate::ui::theme::PAPER, "no Opening book notice");

    // Stale-polarity Reply::Page is never shown and re-requests when target isn't in flight.
    r.cache.reset(1);
    test_cx(&theme, |cx| r.receive(Reply::Page(test_page(1, 3)), cx));
    assert!(!r.shown.as_ref().unwrap().dark);
    assert!(matches!(
        commands.try_iter().collect::<Vec<_>>().as_slice(),
        [Command::Page { generation: 1, number: 3, part: 0, dark: true }]
    ));

    // Stale-polarity Reply::Jumped accepts target without showing wrong-polarity page, and re-requests.
    test_cx(&theme, |cx| assert!(r.jump_position(None, Position("jump".into()), cx)));
    let jump_id = r.jump;
    let _: Vec<_> = commands.try_iter().collect();
    test_cx(&theme, |cx| r.receive(Reply::Jumped { jump: jump_id, page: test_page(1, 6) }, cx));
    assert_eq!(r.target, 6);
    assert_eq!(r.shown.as_ref().unwrap().number, 3, "light jumped page never displays");
    assert!(matches!(
        commands.try_iter().collect::<Vec<_>>().as_slice(),
        [Command::Page { generation: 1, number: 6, part: 0, dark: true }]
    ));

    // Back on target 3: arriving dark page replaces unmarked shown, redraws, prefetches, keeps sampler & selection.
    r.target = 3;
    let mut dark_p3 = (*test_page(1, 3)).clone();
    dark_p3.dark = true;
    dark_p3.pixels = vec![0x42; 600 * 800].into();
    let mut redraw = false;
    let screen = r.screen;
    r.receive(
        Reply::Page(Arc::new(dark_p3)),
        &mut EventCx {
            theme: &theme,
            screen,
            now: Instant::now(),
            toast: &mut None,
            forced: &mut vec![],
            needs_redraw: &mut redraw,
            battery: None,
            dark: false,
        },
    );
    assert!(redraw && !r.waiting_for_dark() && r.fills_canvas());
    assert!(!r.save_pending, "re-render must not trigger a position write");
    assert_eq!(r.bars.speed.samples, samples_before);
    assert!(
        r.bars
            .sampler
            .shown(start + Duration::from_secs(20), Some(1500), crate::reader::speed::Turn::Forward)
            .is_some(),
        "polarity switch must keep active page timing in sampler"
    );
    assert!(r.selection.selected.is_some());
    let prefetches: Vec<_> = commands.try_iter().collect();
    assert!(prefetches.iter().all(|c| matches!(c, Command::Page { dark: true, .. })));
    assert!(!prefetches.is_empty(), "neighbours prefetched on polarity change");

    // waiting_for_open cancels gracefully on set_dark so old covers don't linger.
    let (mut opening, _) = test_reader("opening-dark");
    assert!(opening.waiting_for_open() && opening.keeps_canvas());
    let mut redraw2 = false;
    opening.set_dark(
        true,
        &mut EventCx {
            theme: &theme,
            screen,
            now: Instant::now(),
            toast: &mut None,
            forced: &mut vec![],
            needs_redraw: &mut redraw2,
            battery: None,
            dark: false,
        },
    );
    assert!(redraw2 && !opening.waiting_for_open() && !opening.keeps_canvas());
    let _ = std::fs::remove_dir_all(settings_path(&r).parent().unwrap());
    let _ = std::fs::remove_dir_all(settings_path(&opening).parent().unwrap());
}

fn serve_pdf(r: &mut Reader, commands: &std::sync::mpsc::Receiver<Command>, parts: &[usize], cx: &mut EventCx) {
    while let Ok(command) = commands.try_recv() {
        if let Command::Page { generation, number, part, dark } = command {
            let part = part.min(parts[number] - 1);
            let mut page = (*test_page(generation, number)).clone();
            (page.part, page.parts, page.dark) = (part, parts[number], dark);
            page.position = pdf::position(number, part);
            r.receive(Reply::Page(Arc::new(page)), cx);
        }
    }
}

#[test]
fn pdf_turns_step_through_parts_then_pages_in_each_view_forward_and_back() {
    use crate::document::Document;
    let theme = Theme::for_dpi(150);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/columns.pdf");
    for view in [pdf::View::Page, pdf::View::Width, pdf::View::Columns] {
        let view = PdfView { view, ..PdfView::default() };
        // Each page's part count in this view, from the document itself.
        let mut d =
            pdf::PdfDocument::open(&path, (600, 800), 150, &PageLayout::default(), Some(view.clone()), 0).unwrap();
        let parts: Vec<usize> = (0..d.page_count()).map(|n| d.parts(n).unwrap().len()).collect();
        assert_eq!(parts.iter().any(|&n| n > 1), view.view != pdf::View::Page, "{view:?}: {parts:?}");
        let order: Vec<(usize, usize)> =
            parts.iter().enumerate().flat_map(|(n, &count)| (0..count).map(move |k| (n, k))).collect();

        let (mut r, commands) = test_reader(&format!("pdf-turns-{:?}", view.view));
        // Only chapter starts flash.
        r.refresh = Refresh::new(0);
        let chapter = TocEntry { title: "Two".into(), level: 1, page: 1, position: pdf::position(1, 0) };
        // Shows the first page (x = 0) or taps at x: what shows, and whether it flashed.
        let turn = |r: &mut Reader, x: i32| {
            let mut forced = vec![];
            let mut cx = EventCx {
                theme: &theme,
                screen: Rect::new(0, 0, 600, 800),
                now: Instant::now(),
                toast: &mut None,
                forced: &mut forced,
                needs_redraw: &mut false,
                battery: None,
                dark: false,
            };
            if x == 0 {
                let opened = Reply::Opened {
                    generation: 1,
                    metadata: Default::default(),
                    toc: vec![chapter.clone()],
                    page_map: Default::default(),
                    pages: parts.len(),
                    current: 0,
                    part: 0,
                    lost: false,
                    pdf: Some(view.clone()),
                };
                r.receive(opened, &mut cx);
                r.receive(Reply::Page(Arc::new(Page { parts: parts[0], ..(*test_page(1, 0)).clone() })), &mut cx);
            } else {
                let p = crate::geom::Point::new(x, 400);
                r.on_gesture(Gesture::Down(p), &mut cx);
                r.on_gesture(Gesture::Tap(p), &mut cx);
            }
            serve_pdf(r, &commands, &parts, &mut cx);
            let page = r.shown.as_ref().unwrap();
            ((page.number, page.part), forced.iter().any(|u| u.mode == RefreshMode::Full))
        };
        let (shown, flashes): (Vec<_>, Vec<_>) =
            (0..order.len()).map(|i| turn(&mut r, if i == 0 { 0 } else { 550 })).unzip();
        assert_eq!(shown, order, "{view:?} forward");
        let starts: Vec<bool> = order.iter().map(|&spot| spot == (1, 0)).collect();
        assert_eq!(flashes[1..], starts[1..], "{view:?}: a chapter flashes on its first part only");
        let shown: Vec<_> = (1..order.len()).map(|_| turn(&mut r, 50).0).collect();
        let back: Vec<_> = order.iter().rev().skip(1).copied().collect();
        assert_eq!(shown, back, "{view:?} back");
        remove_store(&format!("pdf-turns-{:?}", view.view));
    }
}

#[test]
fn a_pdf_view_change_is_saved_and_lays_out_again_at_the_same_page_with_full() {
    let theme = Theme::for_dpi(150);
    let (mut r, commands) = test_reader("pdf-view-change");
    let width = PdfView { view: pdf::View::Width, ..PdfView::default() };
    r.saved_pdf_view(Some(width.clone()));
    let opened = |generation, part, view: &PdfView| Reply::Opened {
        generation,
        metadata: Default::default(),
        toc: vec![],
        page_map: Default::default(),
        pages: 5,
        current: 2,
        part,
        lost: false,
        pdf: Some(view.clone()),
    };
    let page = |generation, part, parts| {
        let mut page = (*test_page(generation, 2)).clone();
        (page.part, page.parts, page.position) = (part, parts, pdf::position(2, part));
        Arc::new(page)
    };
    test_cx(&theme, |cx| {
        r.receive(opened(1, 1, &width), cx);
        r.receive(Reply::Page(page(1, 1, 3)), cx);
    });
    let _ = commands.try_iter().count();
    // Page view: View → Page, the first segment.
    r.page_view(&theme);
    let Overlay::PageView(_) = &r.overlay else { panic!("the Page view sheet opens") };
    let segment = crate::geom::Point::new(
        theme.margin + theme.mm(32.0) + 4,
        r.screen.bottom() - theme.mm(PageViewSheet::HEIGHT_MM) + theme.mm(13.0) + theme.mm(5.5),
    );
    tap_at(&mut r, &theme, segment);
    let page_view = PdfView { view: pdf::View::Page, ..width };
    assert_eq!(r.pdf, Some(page_view.clone()));
    r.layout_at = Some(Instant::now());
    test_cx(&theme, |cx| {
        r.on_tick(cx);
    });
    let sent: Vec<_> = commands.try_iter().collect();
    let [Command::Layout { generation: 2, position, pdf: Some(view), .. }, ..] = sent.as_slice() else {
        panic!("lays out again: {}", sent.len())
    };
    assert_eq!((position, view), (&pdf::position(2, 1), &page_view), "at the page shown, in the new view");
    // The book thread keeps the page; the part the view lacks is its first.
    let mut forced = vec![];
    let mut cx = EventCx {
        theme: &theme,
        screen: r.screen,
        now: Instant::now(),
        toast: &mut None,
        forced: &mut forced,
        needs_redraw: &mut false,
        battery: None,
        dark: false,
    };
    r.receive(opened(2, 0, &page_view), &mut cx);
    r.receive(Reply::Page(page(2, 0, 1)), &mut cx);
    assert_eq!(r.shown.as_ref().map(|p| (p.number, p.part)), Some((2, 0)));
    assert!(forced.iter().any(|u| u.mode == RefreshMode::Full), "{forced:?}");
    r.persistence.flush().unwrap();
    assert_eq!(r.store.book("book").pdf, Some(page_view), "saved through the position FIFO");
    remove_store("pdf-view-change");
}

#[test]
fn an_untitled_book_is_named_by_its_file() {
    let theme = Theme::for_dpi(150);
    let (mut r, _) = test_reader("untitled");
    r.book_path = Some("/books/Field Notes.pdf".into());
    let opened = |title: &str| Reply::Opened {
        generation: 1,
        metadata: Metadata { title: title.into(), ..Metadata::default() },
        toc: vec![],
        page_map: Default::default(),
        pages: 3,
        current: 0,
        part: 0,
        lost: false,
        pdf: None,
    };
    test_cx(&theme, |cx| r.receive(opened(""), cx));
    assert_eq!(r.metadata.title, "Field Notes");
    test_cx(&theme, |cx| r.receive(opened("A Quiet Test Book"), cx));
    assert_eq!(r.metadata.title, "A Quiet Test Book");
}

#[test]
fn a_pdf_hit_opens_the_part_holding_it_and_is_marked_there_only() {
    use crate::document::{SearchHit, Selection, TextRange};
    let theme = Theme::for_dpi(150);
    let (mut r, commands) = test_reader("pdf-hit");
    let mut cx = EventCx {
        theme: &theme,
        screen: Rect::new(0, 0, 600, 800),
        now: Instant::now(),
        toast: &mut None,
        forced: &mut vec![],
        needs_redraw: &mut false,
        battery: None,
        dark: false,
    };
    let opened = Reply::Opened {
        generation: 1,
        metadata: Default::default(),
        toc: vec![],
        page_map: Default::default(),
        pages: 4,
        current: 0,
        part: 0,
        lost: false,
        pdf: Some(PdfView { view: pdf::View::Width, ..PdfView::default() }),
    };
    r.receive(opened, &mut cx);
    r.receive(Reply::Page(Arc::new(Page { parts: 2, ..(*test_page(1, 0)).clone() })), &mut cx);
    commands.try_iter().for_each(drop);
    // A hit at the foot of page 3, in its bottom part.
    let boxes = vec![[300.0, 740.0, 306.0, 752.0]];
    let at = pdf::position(2, 1);
    let hit = SearchHit {
        range: TextRange { start: at.clone(), end: at.clone() },
        page: 2,
        before: String::new(),
        matched: "3".into(),
        after: String::new(),
        boxes: boxes.clone(),
    };
    r.search.hits = vec![hit];
    r.on_search(SearchEvent::Open(0), &mut cx);
    let sent: Vec<_> = commands.try_iter().filter(|c| !matches!(c, Command::Page { .. })).collect();
    let (jump, request) = match sent.as_slice() {
        [
            Command::Position { position, jump, .. },
            Command::Select { request, query: SelectionQuery::Boxes { at: a, boxes: b } },
        ] if *position == at && *a == at && *b == boxes => (*jump, *request),
        _ => panic!("expected a jump to the bottom part and its hit rects"),
    };
    let shown =
        |part| Arc::new(Page { part, parts: 2, position: pdf::position(2, part), ..(*test_page(1, 2)).clone() });
    let rects = vec![Rect::new(280, 700, 12, 22)];
    let found = Selection {
        range: TextRange { start: at.clone(), end: at.clone() },
        text: String::new(),
        rects: rects.clone(),
        start_page: 2,
        start_visible: true,
        end_visible: true,
    };
    r.receive(Reply::Jumped { jump, page: shown(1) }, &mut cx);
    r.receive(Reply::Selection { request, result: Ok(Some(found)) }, &mut cx);
    assert_eq!(
        (r.shown.as_ref().map(|p| (p.number, p.part)), r.highlight.clone().map(|(_, r)| r)),
        (Some((2, 1)), Some(rects.clone()))
    );
    // Rects for another part of the page aren't drawn over this one.
    assert!(r.hit_shown(request, &at) && !r.hit_shown(request, &pdf::position(2, 0)));
    // Rects that arrive before their page is on screen wait for it.
    r.highlight = None;
    r.shown = Some(shown(0));
    r.highlight_pending = Some(request);
    let found = Selection {
        range: TextRange { start: at.clone(), end: at.clone() },
        text: String::new(),
        rects: rects.clone(),
        start_page: 2,
        start_visible: true,
        end_visible: true,
    };
    r.receive(Reply::Selection { request, result: Ok(Some(found)) }, &mut cx);
    assert!(r.highlight.is_none() && r.highlight_found.is_some());
    r.display(shown(1), &mut cx);
    assert_eq!(r.highlight.clone().map(|(_, r)| r), Some(rects));
    assert!(r.highlight_found.is_none());
    remove_store("pdf-hit");
}

#[test]
fn font_picker_back_returns_to_text_sheet_and_close_returns_to_book() {
    let (mut r, _) = test_reader("font-picker-routing");
    let theme = Theme::for_dpi(300);
    r.screen = Rect::new(0, 0, 1272, 1696);
    r.fonts = vec![
        crate::document::FontFace { name: "Bookerly".into(), file: None },
        crate::document::FontFace { name: "Literata".into(), file: None },
    ];
    let tap = |r: &mut Reader, p: crate::geom::Point| {
        test_cx(&theme, |cx| {
            r.on_gesture(Gesture::Down(p), cx);
            r.on_gesture(Gesture::Tap(p), cx);
        });
    };

    // Open TextSheet → FontList, then tap `← Font` → returns to TextSheet.
    r.text(&theme);
    let font_p = match &r.overlay {
        Overlay::Text(sheet) => sheet.font_rect().center(),
        _ => panic!("expected TextSheet"),
    };
    tap(&mut r, font_p);
    let back_p = match &r.overlay {
        Overlay::Fonts(list) => list.back_rect().center(),
        _ => panic!("expected FontList"),
    };
    tap(&mut r, back_p);
    assert!(matches!(r.overlay, Overlay::Text(_)), "`← Font` returns to TextSheet");

    // Re-open FontList and tap `×` → closes straight to the book.
    tap(&mut r, font_p);
    let close_p = match &r.overlay {
        Overlay::Fonts(list) => list.close_rect().center(),
        _ => panic!("expected FontList"),
    };
    tap(&mut r, close_p);
    assert!(matches!(r.overlay, Overlay::None), "`×` closes straight to the book");

    // Re-open FontList and pick a font → updates typography and returns to TextSheet.
    r.text(&theme);
    tap(&mut r, font_p);
    let pick_p = match &r.overlay {
        Overlay::Fonts(list) => list.row_rect(0).center(),
        _ => panic!("expected FontList"),
    };
    tap(&mut r, pick_p);
    assert_eq!(r.settings.typography.font, "Bookerly");
    assert!(matches!(r.overlay, Overlay::Text(_)), "picking a font returns to TextSheet");

    let _ = std::fs::remove_dir_all(settings_path(&r).parent().unwrap());
}

/// A reader on page 5 of 20 with the Text sheet open.
fn text_sheet_reader(name: &str, theme: &Theme) -> (Reader, std::sync::mpsc::Receiver<Command>) {
    remove_store(name);
    let (mut r, commands) = test_reader(name);
    r.pages = 20;
    r.laying_out = false;
    r.opening_notice_at = None;
    place(&mut r, 5);
    r.anchor = Position("page-5".into());
    r.text(theme);
    (r, commands)
}
/// Taps a Text sheet control (or, closed, the page) at `pick`'s point.
fn tap_sheet(r: &mut Reader, theme: &Theme, pick: impl FnOnce(&TextSheet) -> Rect) {
    let p = match &r.overlay {
        Overlay::Text(sheet) => pick(sheet).center(),
        _ => panic!("expected the Text sheet"),
    };
    tap_at(r, theme, p);
}
/// Steps the size up and lets the debounce pass: the layout it sent.
fn step_size(r: &mut Reader, theme: &Theme, commands: &std::sync::mpsc::Receiver<Command>) -> Command {
    tap_sheet(r, theme, |s| s.stepper_parts("Size").2);
    at(Instant::now() + Duration::from_secs(1), theme, |cx| {
        r.on_tick(cx);
    });
    commands.try_iter().filter(|c| matches!(c, Command::Layout { .. })).last().expect("a layout")
}
/// What an event refreshed and whether it asked for a redraw.
fn refreshes(theme: &Theme, f: impl FnOnce(&mut EventCx)) -> (Vec<crate::platform::Update>, bool) {
    let (mut forced, mut redraw) = (Vec::new(), false);
    f(&mut EventCx {
        theme,
        screen: Rect::new(0, 0, 600, 800),
        now: Instant::now(),
        toast: &mut None,
        forced: &mut forced,
        needs_redraw: &mut redraw,
        battery: None,
        dark: false,
    });
    (forced, redraw)
}

#[test]
fn text_sheet_previews_keep_the_anchor_refresh_calmly_and_save_nothing() {
    let theme = Theme::for_dpi(150);
    let (mut r, commands) = text_sheet_reader("text-previews", &theme);
    let ui = |r: &Reader| vec![crate::platform::Update { rect: r.screen, mode: RefreshMode::Ui }];
    for generation in [2, 3] {
        let layout = step_size(&mut r, &theme, &commands);
        assert!(
            matches!(&layout, Command::Layout { generation: g, preview: true, position, .. }
                if *g == generation && position.0 == "page-5"),
            "each step previews at the pinned anchor"
        );
        // The preview lands earlier in the book than the anchor's page.
        let preview = Page { progress: 1234, ..(*test_page(generation, 3)).clone() };
        let (forced, _) = refreshes(&theme, |cx| r.receive(Reply::Preview(Arc::new(preview)), cx));
        assert_eq!(forced, ui(&r));
        assert_eq!(r.shown.as_ref().unwrap().number, 3);
        assert_eq!(r.anchor, Position("page-5".into()));
        assert!(r.bars.pages_stale && !r.save_pending);
        assert_eq!((r.pages, r.target), (20, 5));
        // The bars place the chapter by the anchor's page, not the preview's.
        let bars = bar_data(&r.toc, &r.metadata, &r.page_map, r.shown.as_deref(), r.target, r.pages, &r.bars);
        assert_eq!((bars.page, bars.progress), (5, 1234));
        assert!(commands.try_recv().is_err(), "nothing is read ahead from a preview");
    }
    // A preview of an older layout is dropped.
    refreshes(&theme, |cx| r.receive(Reply::Preview(test_page(2, 9)), cx));
    assert_eq!(r.shown.as_ref().unwrap().number, 3);
    // "Laying out…" waits 400 ms over the sheet.
    let sent = Instant::now();
    step_size(&mut r, &theme, &commands);
    let at_tick = |r: &mut Reader, ms: u64| {
        at(sent + Duration::from_millis(1000 + ms), &theme, |cx| {
            r.on_tick(cx);
        })
    };
    at_tick(&mut r, 300);
    assert!(!r.layout_notice());
    at_tick(&mut r, 600);
    assert!(r.layout_notice());
    // A book that can't preview lays out in full, still calmly, still anchored.
    let opened = Reply::Opened {
        generation: 4,
        metadata: Metadata::default(),
        toc: vec![],
        page_map: Default::default(),
        pages: 30,
        current: 4,
        part: 0,
        pdf: None,
        lost: false,
    };
    let (forced, _) = refreshes(&theme, |cx| {
        r.receive(opened, cx);
        r.receive(Reply::Page(test_page(4, 4)), cx);
    });
    assert_eq!(forced, ui(&r));
    assert!(!r.layout_notice() && !r.bars.pages_stale);
    assert_eq!(r.anchor, Position("page-5".into()));
    // That layout is final: closing sends nothing.
    tap_sheet(&mut r, &theme, |s| s.close_rect());
    assert!(matches!(r.overlay, Overlay::None));
    assert!(commands.try_iter().all(|c| !matches!(c, Command::Layout { .. })));
    remove_store("text-previews");
}

#[test]
fn closing_the_text_sheet_lays_out_in_full_at_once_and_quietly() {
    let theme = Theme::for_dpi(150);
    // Without changes, closing sends nothing.
    let (mut r, commands) = text_sheet_reader("text-close", &theme);
    tap_sheet(&mut r, &theme, |s| s.close_rect());
    assert!(matches!(r.overlay, Overlay::None) && !r.finalizing);
    assert!(commands.try_recv().is_err());
    let images = |mut page: Page| {
        page.images = true;
        page.pixels = vec![0; 600 * 800].into();
        page
    };
    let darker = |mut page: Page| {
        page.pixels = vec![0; 600 * 800].into();
        page
    };
    type Final = fn(Page) -> Page;
    let cases: [(Final, Option<RefreshMode>); 3] =
        [(|p| p, None), (darker, Some(RefreshMode::Ui)), (images, Some(RefreshMode::Full))];
    for (k, (finish, mode)) in cases.into_iter().enumerate() {
        let generation = 2 * k as u64;
        r.text(&theme);
        step_size(&mut r, &theme, &commands);
        refreshes(&theme, |cx| r.receive(Reply::Preview(test_page(generation + 2, 5)), cx));
        // Closing dismisses the sheet now and asks for the full layout.
        tap_sheet(&mut r, &theme, |s| s.close_rect());
        assert!(matches!(r.overlay, Overlay::None));
        assert!(matches!(commands.try_recv(), Ok(Command::Layout { generation: g, preview: false, position, .. })
            if g == generation + 3 && position.0 == "page-5"));
        assert!(r.finalizing && !r.layout_notice(), "the full layout runs quietly");
        // A page turn waits for it, with "Laying out…".
        tap_at(&mut r, &theme, crate::geom::Point::new(550, 400));
        assert_eq!(r.pending_step, Some(1));
        assert!(r.layout_notice());
        assert!(commands.try_recv().is_err());
        let opened = Reply::Opened {
            generation: generation + 3,
            metadata: Metadata::default(),
            toc: vec![],
            page_map: Default::default(),
            pages: 30,
            current: 5,
            part: 0,
            pdf: None,
            lost: false,
        };
        let (forced, redraw) = refreshes(&theme, |cx| {
            r.receive(opened, cx);
            r.receive(Reply::Page(Arc::new(finish((*test_page(generation + 3, 5)).clone()))), cx);
        });
        let expected: Vec<_> = mode.map(|mode| crate::platform::Update { rect: r.screen, mode }).into_iter().collect();
        assert_eq!(forced, expected, "case {k}");
        assert!(redraw && !r.finalizing && !r.bars.pages_stale);
        // The queued turn goes on to the next page of the new layout.
        assert_eq!((r.pages, r.target, r.pending_step), (30, 6, None));
        assert!(commands.try_iter().any(|c| matches!(c, Command::Page { generation: g, number: 6, .. }
            if g == generation + 3)));
        refreshes(&theme, |cx| r.receive(Reply::Page(test_page(generation + 3, 6)), cx));
        assert_eq!(r.shown.as_ref().unwrap().number, 6);
        place(&mut r, 5);
        r.anchor = Position("page-5".into());
    }
    remove_store("text-close");
}

#[test]
fn sleep_over_the_text_sheet_lays_out_tried_settings_without_waiting() {
    let theme = Theme::for_dpi(150);
    let (mut r, commands) = text_sheet_reader("text-sleep", &theme);
    // A step still in its debounce.
    tap_sheet(&mut r, &theme, |s| s.stepper_parts("Size").2);
    assert!(r.layout_at.is_some());
    r.on_sleep();
    assert!(matches!(r.overlay, Overlay::None));
    assert!(r.layout_at.is_none() && r.finalizing);
    assert!(commands.try_iter().any(|c| matches!(c, Command::Layout { preview: false, .. })));
    remove_store("text-sleep");
}
