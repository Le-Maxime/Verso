//! KOReader sync: the position check, its card and the jumps it offers.

use super::*;
use crate::document::thread::LocateRequest;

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
                swipe: &mut None,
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
