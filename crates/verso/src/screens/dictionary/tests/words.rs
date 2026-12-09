//! Words inside a definition: tap and long-press lookups, buttons under the
//! finger, Back and the history.

use super::*;

/// A store with one small dictionary per (word, definition).
fn words(entries: &[(&str, &str)]) -> (std::path::PathBuf, Store) {
    let root = std::env::temp_dir().join(format!(
        "verso-chain-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let store = Store::at(root.clone());
    store.save_dictionary_folders(&[]).unwrap();
    fs::create_dir_all(store.dictionary_dir()).unwrap();
    for (i, (word, definition)) in entries.iter().enumerate() {
        let mut idx = word.as_bytes().to_vec();
        idx.push(0);
        idx.extend_from_slice(&0u32.to_be_bytes());
        idx.extend_from_slice(&(definition.len() as u32).to_be_bytes());
        let path = store.dictionary_dir().join(format!("{i:02}"));
        fs::write(path.with_extension("idx"), &idx).unwrap();
        fs::write(path.with_extension("dict"), definition).unwrap();
        fs::write(path.with_extension("ifo"), format!("StarDict's dict ifo file\nversion=2.4.2\nbookname=Words {i}\nwordcount=1\nidxfilesize={}\nsametypesequence=m\n", idx.len())).unwrap();
    }
    (root, store)
}

/// Where `word` is on the definition's current page.
fn find_word(lookup: &mut Lookup, word: &str, text: &mut TextRenderer) -> crate::geom::Point {
    let body = lookup.body;
    let page = lookup.pager.page;
    let pages = lookup.pages.as_mut().expect("laid out");
    for y in (body.y..body.bottom()).step_by(8) {
        for x in (body.x..body.right()).step_by(8) {
            let p = crate::geom::Point::new(x, y);
            if text.hit_test_styled_page(pages, page, body, p, 0).is_some_and(|hit| hit.query == word) {
                return p;
            }
        }
    }
    panic!("{word} is not on the page");
}

#[test]
fn words_in_a_definition_look_up_on_tap_or_long_press_but_not_on_swipes() {
    let long = "A wooden box. ".repeat(200);
    let (root, store) = words(&[("box", "A container, often a crate."), ("crate", &long)]);
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1272, 1696);
    let worker = Rc::new(Worker::new(store, Waker::new(|| {})));
    let mut text = TextRenderer::new();
    let mut lookup =
        Lookup::new("box", worker.clone(), &t, screen, None, Default::default(), Tabs::offline(Tab::Dictionary));
    wait(&mut lookup, &t, screen);
    draw_hints(&mut lookup, &t, screen, &mut text);
    let actions = lookup.actions.each_ref().map(Button::rect);
    let crate_at = find_word(&mut lookup, "crate", &mut text);
    // Down shows the word inverted with a fast refresh on the next draw.
    cx(&t, screen, |cx| lookup.on_gesture(&Gesture::Down(crate_at), cx));
    let hints = draw_hints(&mut lookup, &t, screen, &mut text);
    let Some(WordPress { hit: Some(Some(hit)), .. }) = &lookup.word_press else { panic!("no pressed word") };
    assert_eq!(hit.query, "crate");
    assert!(
        hit.rects
            .iter()
            .all(|r| hints.iter().any(|h| h.mode == crate::platform::RefreshMode::Fast && h.rect.contains(r.center())))
    );
    // Sliding away lets go; the swipe turns pages, never looks up.
    let away = crate::geom::Point::new(crate_at.x + t.mm(15.0), crate_at.y);
    cx(&t, screen, |cx| {
        lookup.on_gesture(&Gesture::Move(away), cx);
        assert!(lookup.word_press.is_none());
        lookup.on_gesture(&Gesture::Swipe { dir: Direction::Left, from: crate_at, to: away }, cx);
    });
    draw_hints(&mut lookup, &t, screen, &mut text);
    assert_eq!((lookup.depth(), lookup.query.as_str()), (0, "box"));
    // A quick tap, released before any draw: the next draw finds the word.
    tap(&mut lookup, crate_at, &t, screen);
    assert_eq!(lookup.depth(), 0);
    draw_hints(&mut lookup, &t, screen, &mut text);
    assert_eq!((lookup.depth(), lookup.query.as_str()), (1, "crate"));
    wait(&mut lookup, &t, screen);
    draw_hints(&mut lookup, &t, screen, &mut text);
    // Depth 1: ← and the previous word in the header, no book actions.
    assert!(lookup.back.rect().w > 0 && lookup.heading.x > lookup.back.rect().right());
    assert!(lookup.actions_divider.is_none() && !lookup.allows_handles());
    capture(&mut lookup, &t, screen, "chained");
    // Taps where they were at depth 0 reach the pager, with › and ‹ at its ends.
    let [first, .., last] = actions;
    let mut taps = actions.map(|r| (r.center(), 1)).to_vec();
    taps.insert(0, (crate::geom::Point::new(last.right() - t.target / 2, last.center().y), 1));
    taps.push((crate::geom::Point::new(first.x + t.target / 2, first.center().y), 0));
    for (p, page) in taps {
        assert!(tap(&mut lookup, p, &t, screen).is_none(), "a hidden action took the tap at {p:?}");
        draw_hints(&mut lookup, &t, screen, &mut text);
        assert_eq!((lookup.depth(), lookup.pager.page), (1, page), "{p:?}");
    }
    // Tapping the word shown (its headword) is no new step.
    let headword = find_word(&mut lookup, "crate", &mut text);
    tap(&mut lookup, headword, &t, screen);
    draw_hints(&mut lookup, &t, screen, &mut text);
    assert_eq!(lookup.depth(), 1);
    // A long press released in place looks up too, once the word is found.
    let box_at = find_word(&mut lookup, "box", &mut text);
    cx(&t, screen, |cx| {
        lookup.on_gesture(&Gesture::Down(box_at), cx);
        lookup.on_gesture(&Gesture::LongPress(box_at), cx);
    });
    draw_hints(&mut lookup, &t, screen, &mut text);
    let jitter = crate::geom::Point::new(box_at.x + 2, box_at.y + 1);
    cx(&t, screen, |cx| {
        lookup.on_gesture(&Gesture::Move(jitter), cx);
        lookup.on_gesture(&Gesture::End(jitter), cx);
    });
    assert_eq!((lookup.depth(), lookup.query.as_str()), (2, "box"));
    assert_eq!(lookup.history.last().unwrap().query, "crate");
    // × closes straight to the book at any depth.
    let close = lookup.close.rect().center();
    assert!(matches!(tap(&mut lookup, close, &t, screen), Some(LookupEvent::Close)));
    worker.flush().unwrap();
    drop(lookup);
    drop(worker);
    let _ = fs::remove_dir_all(root);
}

#[test]
fn a_character_tapped_in_a_definition_looks_up_the_longest_word_around_it() {
    let (root, store) = words(&[("china", "他是中国人。"), ("中国人", "Chinese person"), ("国", "country")]);
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1272, 1696);
    let worker = Rc::new(Worker::new(store, Waker::new(|| {})));
    let mut text = TextRenderer::new();
    let mut lookup =
        Lookup::new("china", worker.clone(), &t, screen, None, Default::default(), Tabs::offline(Tab::Dictionary));
    wait(&mut lookup, &t, screen);
    draw_hints(&mut lookup, &t, screen, &mut text);
    // The tap takes one character, not the run, and its neighbours find the word.
    let character = find_word(&mut lookup, "国", &mut text);
    tap(&mut lookup, character, &t, screen);
    draw_hints(&mut lookup, &t, screen, &mut text);
    assert_eq!((lookup.depth(), lookup.query.as_str()), (1, "国"));
    wait(&mut lookup, &t, screen);
    assert_eq!(lookup.shown_query(), "中国人");
    // The word shown is the match: tapping it is no step, tapping the
    // character looked up is.
    lookup.look_up_word("中国人".into(), None);
    assert_eq!(lookup.depth(), 1);
    lookup.look_up_word("国".into(), None);
    assert_eq!(lookup.depth(), 2);
    wait(&mut lookup, &t, screen);
    lookup.choose(1);
    assert_eq!(lookup.shown_query(), "国");
    worker.flush().unwrap();
    drop(lookup);
    drop(worker);
    let _ = fs::remove_dir_all(root);
}

#[test]
fn a_button_hidden_under_the_finger_lets_go() {
    let (root, store) = fixture();
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1272, 1696);
    let worker = Rc::new(Worker::new(store, Waker::new(|| {})));
    let mut lookup =
        Lookup::new("boxes", worker.clone(), &t, screen, None, Default::default(), Tabs::offline(Tab::Dictionary));
    lookup.place(&t);
    let manage = lookup.manage.rect().center();
    cx(&t, screen, |cx| lookup.on_gesture(&Gesture::Down(manage), cx));
    assert!(lookup.manage.is_pressed());
    // The definition takes its place before the finger lifts.
    wait(&mut lookup, &t, screen);
    assert!(cx(&t, screen, |cx| lookup.on_gesture(&Gesture::Tap(manage), cx)).is_none());
    // A word is down when the dictionaries change, and the button is back.
    draw_hints(&mut lookup, &t, screen, &mut TextRenderer::new());
    let word = lookup.body.center();
    cx(&t, screen, |cx| lookup.on_gesture(&Gesture::Down(word), cx));
    // `receive` repeats the query on a new revision, but the worker can
    // answer before it returns and bring the definition back, so repeat here.
    lookup.repeat(false);
    assert!(lookup.manage_shown() && !lookup.manage.is_pressed());
    assert!(cx(&t, screen, |cx| lookup.on_gesture(&Gesture::Tap(word), cx)).is_none());
    worker.flush().unwrap();
    drop(lookup);
    drop(worker);
    let _ = fs::remove_dir_all(root);
}

#[test]
fn back_restores_the_dictionary_and_page_at_once_or_asks_again_after_a_rescan() {
    let (root, store) = fixture();
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1272, 1696);
    let worker = Rc::new(Worker::new(store, Waker::new(|| {})));
    let mut text = TextRenderer::new();
    let mut lookup =
        Lookup::new("boxes", worker.clone(), &t, screen, None, Default::default(), Tabs::offline(Tab::Dictionary));
    wait(&mut lookup, &t, screen);
    lookup.cycle(1);
    assert!(lookup.first_frame, "the next draw waits briefly for the definition");
    wait(&mut lookup, &t, screen);
    let chosen = lookup.selected.clone();
    assert!(chosen.is_some());
    draw_hints(&mut lookup, &t, screen, &mut text);
    let swipe = Gesture::Swipe { dir: Direction::Left, from: screen.center(), to: screen.center() };
    for _ in 0..2 {
        cx(&t, screen, |cx| lookup.on_gesture(&swipe, cx));
        draw_hints(&mut lookup, &t, screen, &mut text);
    }
    assert_eq!(lookup.pager.page, 2);
    let depth0_body = lookup.body_full.h;
    // Looking up the same word again, in any case, is no step.
    lookup.look_up_word("BOXES".into(), None);
    assert_eq!(lookup.depth(), 0);
    assert!(!lookup.pending);
    // A manual edit is a step like a tapped word.
    cx(&t, screen, |cx| {
        lookup.start_editing();
        lookup.on_text_input(&TextInput::Clear, cx);
        lookup.on_text_input(&TextInput::Insert("box".into()), cx);
        lookup.on_text_input(&TextInput::Submit, cx);
    });
    assert_eq!(lookup.depth(), 1);
    wait(&mut lookup, &t, screen);
    lookup.place(&t);
    assert!(lookup.body_full.h > depth0_body + t.mm(8.0), "the hidden action strip gives the entry its room");
    assert_eq!(lookup.rect(&t).h, (1696 * 54 / 100).max(t.mm(72.0)), "the card stays compact");
    // Back with the reply kept: shown at once, same dictionary and page.
    let request = lookup.request;
    let back = lookup.back.rect().center();
    tap(&mut lookup, back, &t, screen);
    assert_eq!((lookup.depth(), lookup.query.as_str()), (0, "boxes"));
    assert!(!lookup.pending && lookup.complete && lookup.request == request, "no worker round trip");
    assert_eq!(lookup.selected, chosen);
    draw_hints(&mut lookup, &t, screen, &mut text);
    assert_eq!(lookup.pager.page, 2);
    assert!(lookup.actions_divider.is_some() && lookup.back.rect().w == 0);
    // Switching dictionaries after that asks the worker again for this word.
    lookup.cycle(1);
    wait(&mut lookup, &t, screen);
    assert_ne!(lookup.selected, chosen);
    assert!(matches!(&lookup.state, State::Definition { entries, .. } if entries[0].headword == "boxes"));
    lookup.cycle(-1);
    wait(&mut lookup, &t, screen);
    assert_eq!(lookup.selected, chosen);
    draw_hints(&mut lookup, &t, screen, &mut text);
    for _ in 0..2 {
        cx(&t, screen, |cx| lookup.on_gesture(&swipe, cx));
        draw_hints(&mut lookup, &t, screen, &mut text);
    }
    // After a dictionary change the kept reply is stale: Back asks again,
    // then restores the dictionary and the page.
    lookup.look_up_word("box".into(), None);
    wait(&mut lookup, &t, screen);
    worker.edit(crate::dictionary::sets::Edit::MoveDictionary {
        set: crate::dictionary::sets::DEFAULT.into(),
        dictionary: "13.ifo".into(),
        position: 13,
    });
    cx(&t, screen, |cx| lookup.receive(cx));
    wait(&mut lookup, &t, screen);
    lookup.place(&t);
    let back = lookup.back.rect().center();
    tap(&mut lookup, back, &t, screen);
    assert!(lookup.pending, "asked again");
    wait(&mut lookup, &t, screen);
    assert_eq!(lookup.selected, chosen);
    draw_hints(&mut lookup, &t, screen, &mut text);
    assert_eq!(lookup.pager.page, 2);
    // Expanding keeps the page rather than starting over.
    let expand = lookup.expand.rect().center();
    tap(&mut lookup, expand, &t, screen);
    draw_hints(&mut lookup, &t, screen, &mut text);
    assert!(lookup.expanded && lookup.pager.page > 0);
    worker.flush().unwrap();
    drop(lookup);
    drop(worker);
    let _ = fs::remove_dir_all(root);
}

#[test]
fn history_keeps_24_steps_and_the_newest_6_replies() {
    let root = std::env::temp_dir().join(format!("verso-history-{}", std::process::id()));
    let worker = Rc::new(Worker::new(Store::at(root.clone()), Waker::new(|| {})));
    let t = Theme::for_dpi(300);
    let mut lookup = Lookup::new(
        "w0",
        worker.clone(),
        &t,
        Rect::new(0, 0, 1272, 1696),
        None,
        Default::default(),
        Tabs::offline(Tab::Dictionary),
    );
    for i in 1..=30 {
        // Pretend each word's reply arrived.
        lookup.pending = false;
        lookup.complete = true;
        lookup.look_up_word(format!("w{i}"), None);
    }
    assert_eq!(lookup.depth(), 24);
    assert_eq!(lookup.history[0].query, "w6", "the oldest steps go first");
    let kept: Vec<_> = lookup.history.iter().map(|v| v.snapshot.is_some()).collect();
    assert_eq!(kept.iter().filter(|k| **k).count(), 6);
    assert!(kept[18..].iter().all(|k| *k), "the newest replies are kept");
    worker.cancel();
    drop(lookup);
    drop(worker);
    let _ = fs::remove_dir_all(root);
}
