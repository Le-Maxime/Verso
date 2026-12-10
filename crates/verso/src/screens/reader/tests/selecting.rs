//! Selecting text: the selection, the dictionary card, the passage bar
//! and highlight styles.

use super::*;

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
    r.layout = LayoutState::Idle { trying: false };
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
        start_rtl: false,
        end_rtl: false,
        context: None,
    });
    r.selection.extend();
    r.extension = Some(annotations::ExtendBar::new(&theme, r.screen, L10n::default()));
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
    r.layout = LayoutState::Idle { trying: false };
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
            start_rtl: false,
            end_rtl: false,
            context: None,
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
    r.layout = LayoutState::Idle { trying: false };
    r.shown = Some(test_page(1, 2));
    let word = Selection {
        range: TextRange { start: Position("a".into()), end: Position("b".into()) },
        text: "word".into(),
        rects: vec![Rect::new(100, 100, 120, 30)],
        start_page: 2,
        start_visible: true,
        end_visible: true,
        start_rtl: false,
        end_rtl: false,
        context: None,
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
fn the_highlight_follows_each_dictionarys_match_and_a_drag_looks_up_the_passage_alone() {
    use crate::{
        document::{ContextUnit, LookupContext, Selection, TextRange},
        geom::Rect,
    };
    let theme = Theme::for_dpi(150);
    let (mut r, commands) = test_reader("lookup-fit");
    // Dictionary a has the phrase, b the word alone.
    r.store.save_dictionary_folders(&[]).unwrap();
    std::fs::create_dir_all(r.store.dictionary_dir()).unwrap();
    for (name, word) in [("a", "in spite of"), ("b", "in")] {
        let path = r.store.dictionary_dir().join(name);
        let mut idx = word.as_bytes().to_vec();
        idx.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0, 7]);
        std::fs::write(path.with_extension("idx"), &idx).unwrap();
        std::fs::write(path.with_extension("dict"), b"meaning").unwrap();
        let ifo = format!(
            "StarDict's dict ifo file\nversion=2.4.2\nbookname={name}\nwordcount=1\nidxfilesize={}\nsametypesequence=m\n",
            idx.len()
        );
        std::fs::write(path.with_extension("ifo"), ifo).unwrap();
    }
    r.pages = 10;
    r.target = 2;
    r.layout = LayoutState::Idle { trying: false };
    r.shown = Some(test_page(1, 2));
    let at = |name: &str| Position(name.into());
    let unit = |i: usize, span| ContextUnit {
        span,
        range: TextRange { start: at(&format!("{i}")), end: at(&format!("{i}e")) },
    };
    let context = LookupContext {
        text: "in spite of the".into(),
        units: vec![unit(0, 0..2), unit(1, 3..8), unit(2, 9..11), unit(3, 12..15)],
        anchor: 0,
    };
    let word = Selection {
        range: TextRange { start: at("0"), end: at("0e") },
        text: "in".into(),
        rects: vec![Rect::new(100, 100, 40, 30)],
        start_page: 2,
        start_visible: true,
        end_visible: true,
        start_rtl: false,
        end_rtl: false,
        context: Some(context),
    };
    let select = |commands: &std::sync::mpsc::Receiver<Command>| {
        commands
            .try_iter()
            .find_map(|c| if let Command::Select { request, query } = c { Some((request, query)) } else { None })
    };
    // Waits for the card's search, then draws, which fits the highlight.
    let settle = |r: &mut Reader| {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !matches!(&r.overlay, Overlay::Lookup(lookup) if lookup.searched()) {
            assert!(Instant::now() < deadline, "no lookup reply");
            test_cx(&theme, |cx| r.on_background(cx));
            std::thread::sleep(Duration::from_millis(2));
        }
        draw_reader(r, &theme);
    };
    let shown = |r: &Reader| match &r.overlay {
        Overlay::Lookup(lookup) => lookup.shown_query().to_owned(),
        _ => panic!("no lookup"),
    };
    // A long-pressed word opens the card with its context.
    let p = word.rects[0].center();
    test_cx(&theme, |cx| {
        r.on_gesture(Gesture::Down(p), cx);
        r.on_gesture(Gesture::LongPress(p), cx);
        r.on_gesture(Gesture::End(p), cx);
    });
    let (request, _) = select(&commands).expect("a word request");
    test_cx(&theme, |cx| r.receive(Reply::Selection { request, result: Ok(Some(word.clone())) }, cx));
    settle(&mut r);
    assert_eq!(shown(&r), "in spite of");
    // The highlight grows to the phrase: its range and text at once, its
    // rectangles from the engine, keeping the context.
    let (request, query) = select(&commands).expect("the phrase's geometry");
    let phrase = TextRange { start: at("0"), end: at("2e") };
    assert!(matches!(&query, SelectionQuery::Geometry(range) if *range == phrase), "{query:?}");
    assert_eq!(r.selection.selected.as_ref().map(|s| s.text.as_str()), Some("in spite of"));
    let wide = vec![Rect::new(100, 100, 160, 30)];
    let geometry =
        Selection { text: String::new(), rects: wide.clone(), context: None, range: phrase.clone(), ..word.clone() };
    test_cx(&theme, |cx| r.receive(Reply::Selection { request, result: Ok(Some(geometry.clone())) }, cx));
    let selected = r.selection.selected.clone().unwrap();
    assert_eq!((selected.text.as_str(), &selected.range, &selected.rects), ("in spite of", &phrase, &wide));
    assert!(selected.context.is_some());
    draw_reader(&mut r, &theme);
    assert!(select(&commands).is_none(), "fitted once");
    // Switching to the dictionary that has the word alone shrinks it back.
    if let Overlay::Lookup(lookup) = &mut r.overlay {
        lookup.show_match(1);
    }
    draw_reader(&mut r, &theme);
    assert_eq!(shown(&r), "in");
    let (request, query) = select(&commands).expect("the word's geometry");
    assert!(matches!(&query, SelectionQuery::Geometry(range) if *range == word.range), "{query:?}");
    assert_eq!(r.selection.selected.as_ref().map(|s| s.text.as_str()), Some("in"));
    // If the engine finds nothing there, the range and text go back to
    // the rectangles still shown.
    test_cx(&theme, |cx| r.receive(Reply::Selection { request, result: Ok(None) }, cx));
    let selected = r.selection.selected.clone().unwrap();
    assert_eq!((selected.text.as_str(), &selected.range, &selected.rects), ("in spite of", &phrase, &wide));
    // A dragged selection has no context: the passage alone, as it is.
    r.overlay = Overlay::None;
    r.selection.clear();
    r.selection.selected = Some(Selection { context: None, ..word.clone() });
    test_cx(&theme, |cx| r.lookup("in", Tab::Dictionary, cx));
    settle(&mut r);
    assert_eq!(shown(&r), "in");
    assert!(select(&commands).is_none());
    // A fitted phrase looked up again (Extend, Done, Dict) stays as it is:
    // its context is for the word it grew from.
    r.overlay = Overlay::None;
    r.selection.clear();
    r.selection.selected = Some(Selection { text: "in spite of".into(), range: phrase.clone(), ..word.clone() });
    test_cx(&theme, |cx| r.lookup("in spite of", Tab::Dictionary, cx));
    settle(&mut r);
    assert_eq!(shown(&r), "in spite of");
    assert!(select(&commands).is_none(), "the phrase stays selected");
    drop(r);
    remove_store("lookup-fit");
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
    r.layout = LayoutState::Idle { trying: false };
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
            start_rtl: false,
            end_rtl: false,
            context: None,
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
    r.layout = LayoutState::Idle { trying: false };
    r.shown = Some(test_page(1, 2));
    r.search_bar = Some(SearchBar::new(&theme, r.screen, L10n::default()));
    r.search.query = "search".into();
    r.selection.selected = Some(Selection {
        range: TextRange { start: Position("a".into()), end: Position("b".into()) },
        text: "two words".into(),
        rects: vec![],
        start_page: 2,
        start_visible: true,
        end_visible: true,
        start_rtl: false,
        end_rtl: false,
        context: None,
    });
    r.selection.extend();
    r.extension = Some(annotations::ExtendBar::new(&theme, r.screen, L10n::default()));
    let mut canvas = Canvas::new(600, 800);
    let mut text = TextRenderer::new();
    let mut icons = IconRenderer::default();
    let mut hints = vec![];
    let mut draw = |r: &mut Reader| {
        r.draw(&mut DrawCx::english(&mut canvas, &mut text, &mut icons, &theme, &mut hints));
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
    r.extension = Some(annotations::ExtendBar::new(&theme, r.screen, L10n::default()));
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
        swipe: &mut None,
        battery: None,
        dark: false,
        l10n: L10n::default(),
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
        r.layout = LayoutState::Idle { trying: false };
        r.selection.selected = Some(Selection {
            range: TextRange { start: Position("a".into()), end: Position("b".into()) },
            text: "selected".into(),
            rects: vec![Rect::new(100, 100, 200, 30)],
            start_page: 0,
            start_visible: true,
            end_visible: true,
            start_rtl: false,
            end_rtl: false,
            context: None,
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
        start_rtl: false,
        end_rtl: false,
        context: None,
    });
    let next = r.draft(r.store.settings().highlight).unwrap();
    assert_eq!((next.style, next.color), (Style::Underline, Color::Yellow));
    r.annotations.service = None;
    let _ = std::fs::remove_dir_all(settings_path(&r).parent().unwrap());
}
