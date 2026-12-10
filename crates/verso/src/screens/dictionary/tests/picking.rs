//! The dictionary picker: paging matches, switching sets and late first
//! results.

use super::*;
use crate::screens::dictionary::content::content;

/// The middle of the picker's visible row `i`.
fn picker_row(lookup: &Lookup, i: i32, t: &Theme) -> crate::geom::Point {
    let set = lookup.picker.as_ref().unwrap().set.rect();
    crate::geom::Point::new(set.center().x, set.bottom() + t.mm(2.0) + t.row2 * i + t.row2 / 2)
}

#[test]
fn picker_pages_only_matches_switches_sets_and_preserves_pages_on_final_counts() {
    for (w, h, dpi) in
        [(1272, 1696, 300), (1696, 1272, 300), (1072, 1448, 300), (1448, 1072, 300), (600, 800, 167), (800, 600, 167)]
    {
        let (root, store) = fixture();
        let t = Theme::for_dpi(dpi);
        let screen = Rect::new(0, 0, w, h);
        let worker = Rc::new(Worker::new(store.clone(), Waker::new(|| {})));
        let mut lookup =
            Lookup::new("boxes", worker.clone(), &t, screen, None, Default::default(), Tabs::offline(Tab::Dictionary));
        wait(&mut lookup, &t, screen);
        assert_eq!(lookup.matches.len(), 13);
        capture(&mut lookup, &t, screen, "lookup");
        assert_eq!(lookup.selected.as_deref(), Some("00.ifo"));
        assert!(lookup.matches[0].hits.forms.is_some());
        lookup.cycle(-1);
        assert!(!lookup.pending, "no wrap at the first dictionary");
        lookup.cycle(1);
        wait(&mut lookup, &t, screen);
        assert_eq!(lookup.selected.as_deref(), Some("01.ifo"));
        let mut text = TextRenderer::new();
        let mut canvas = Canvas::new(w as u32, h as u32);
        let mut icons = IconRenderer::default();
        lookup.draw(&mut DrawCx::english(&mut canvas, &mut text, &mut icons, &t, &mut vec![]));
        while lookup.paginating() {
            lookup.on_idle(&mut text);
        }
        assert!(lookup.pager.pages > 1);
        lookup.pager.page = 1;
        let final_reply = reply(&lookup);
        lookup.matches.truncate(2);
        lookup.complete = false;
        capture(&mut lookup, &t, screen, "searching");
        lookup.preparing = Some("02.ifo".into());
        capture(&mut lookup, &t, screen, "preparing");
        worker.result_for_test(final_reply);
        cx(&t, screen, |cx| lookup.receive(cx));
        assert_eq!(lookup.pager.page, 1, "final count retains the definition page");
        assert!(lookup.pages.is_some());
        assert_eq!(lookup.selected.as_deref(), Some("01.ifo"));
        assert_eq!(lookup.status(), "2 / 13");
        lookup.open_picker(&t);
        capture(&mut lookup, &t, screen, "picker");
        let p = lookup.picker.as_ref().unwrap();
        assert!(p.pager.pages > 1);
        assert!(p.list.paging().per_page >= 1);
        assert!(p.back.rect().bottom() <= screen.bottom());
        assert!(lookup.body.h > t.target);
        assert!(p.list.rows[0].sub.as_ref().unwrap().contains("base form"));
        lookup.matches[0].hits.parts = true;
        lookup.refresh_picker(&t);
        let p = lookup.picker.as_ref().unwrap();
        assert!(p.list.rows[0].sub.as_ref().unwrap().contains("(parts)"));
        let swipe = Gesture::Swipe { dir: Direction::Left, from: lookup.body.center(), to: lookup.body.center() };
        cx(&t, screen, |cx| lookup.on_gesture(&swipe, cx));
        assert_eq!(lookup.picker.as_ref().unwrap().list.page, 1);
        capture(&mut lookup, &t, screen, "picker-second");
        let index = lookup.picker.as_ref().unwrap().list.paging().range(1).start;
        let row = picker_row(&lookup, 0, &t);
        tap(&mut lookup, row, &t, screen);
        assert!(lookup.picker.is_none());
        wait(&mut lookup, &t, screen);
        assert_eq!(lookup.selected, Some(format!("{index:02}.ifo")));
        lookup.choose(12);
        wait(&mut lookup, &t, screen);
        lookup.cycle(1);
        assert!(!lookup.pending, "no wrap at the last dictionary");
        // Returning from management without edits keeps both selection and page.
        lookup.returning = true;
        cx(&t, screen, |cx| lookup.receive(cx));
        assert_eq!(lookup.selected.as_deref(), Some("12.ifo"));
        lookup.open_picker(&t);
        let set_button = lookup.picker.as_ref().unwrap().set.rect().center();
        tap(&mut lookup, set_button, &t, screen);
        assert!(lookup.picker.as_ref().unwrap().sets);
        capture(&mut lookup, &t, screen, "sets");
        let row = picker_row(&lookup, 1, &t);
        let event = tap(&mut lookup, row, &t, screen);
        assert!(matches!(event, Some(LookupEvent::Set(id)) if id == "english"));
        wait(&mut lookup, &t, screen);
        assert_eq!(lookup.active_set, "english");
        capture(&mut lookup, &t, screen, "switched-set");
        assert_eq!(lookup.matches.len(), 1);
        assert_eq!(lookup.selection.book_set.as_deref(), Some("english"));
        // Settings edits invalidate a retained lookup without rebuilding the reader.
        let settings = Worker::new(store.clone(), Waker::new(|| {}));
        settings.edit(crate::dictionary::sets::Edit::Disabled {
            set: "english".into(),
            dictionary: "01.ifo".into(),
            disabled: true,
        });
        cx(&t, screen, |cx| lookup.receive(cx));
        wait(&mut lookup, &t, screen);
        assert_eq!(lookup.state, State::Disabled);
        assert!(lookup.matches.is_empty());
        settings.edit(crate::dictionary::sets::Edit::Disabled {
            set: "english".into(),
            dictionary: "01.ifo".into(),
            disabled: false,
        });
        cx(&t, screen, |cx| lookup.receive(cx));
        wait(&mut lookup, &t, screen);
        // New submission starts at preference order and ignores an old selection.
        lookup.field.edit(&TextInput::Clear);
        lookup.field.edit(&TextInput::Insert("absent".into()));
        lookup.submit(false);
        lookup.field.edit(&TextInput::Clear);
        lookup.field.edit(&TextInput::Insert("boxes".into()));
        lookup.submit(false);
        wait(&mut lookup, &t, screen);
        assert_eq!(lookup.selected.as_deref(), Some("01.ifo"));
        worker.flush().unwrap();
        drop(lookup);
        drop(worker);
        let _ = fs::remove_dir_all(root);
    }
}

#[test]
fn a_gone_choice_falls_back_and_a_late_first_result_cannot_replace_a_new_one_or_show_diagnostics_beside_text() {
    let (root, store) = fixture();
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1272, 1696);
    let worker = Rc::new(Worker::new(store, Waker::new(|| {})));
    let mut lookup =
        Lookup::new("boxes", worker.clone(), &t, screen, None, Default::default(), Tabs::offline(Tab::Dictionary));
    wait(&mut lookup, &t, screen);
    let old = reply(&lookup);
    // A chosen dictionary the final reply no longer has (Back after a
    // rescan) gives way to the worker's choice and its definition.
    let first = (lookup.selected.clone(), lookup.state.clone());
    lookup.selected = Some("gone.ifo".into());
    lookup.state = State::NoResult;
    lookup.pending = false;
    worker.result_for_test(old.clone());
    cx(&t, screen, |cx| lookup.receive(cx));
    assert_eq!((lookup.selected.clone(), lookup.state.clone()), first);
    // Model the two publications with an intervening user choice.
    lookup.selected = Some("01.ifo".into());
    lookup.pending = true;
    worker.result_for_test(old);
    cx(&t, screen, |cx| lookup.receive(cx));
    assert_eq!(lookup.selected.as_deref(), Some("01.ifo"));
    assert!(lookup.pending);
    let blocks = content(&lookup.state, false, false, &["Broken dictionary".into()], false, &t, L10n::default());
    assert!(blocks.iter().all(
        |b| !matches!(b, StyledBlock::Paragraph(p) if p.text.contains("Broken") || p.text.contains("incomplete"))
    ));
    let blocks = content(&State::NoResult, false, false, &["Broken dictionary".into()], false, &t, L10n::default());
    assert!(blocks.iter().any(|b| matches!(b, StyledBlock::Paragraph(p) if p.text.contains("Search incomplete"))));
    worker.flush().unwrap();
    drop(lookup);
    drop(worker);
    let _ = fs::remove_dir_all(root);
}
