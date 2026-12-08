//! Main progress with hidden non-linear ranges: effective switch precedence,
//! delayed `TextMap` redraw + correction save, and reopen fast-path handling.
use super::*;
use crate::screens::reader::draw::bar_data;

fn page_at(number: usize, progress: u32, offset: Option<u64>) -> Arc<Page> {
    let mut page = (*test_page(1, number)).clone();
    page.progress = progress;
    page.offset = offset;
    Arc::new(page)
}

fn notes_text_map() -> Arc<TextMap> {
    Arc::new(TextMap {
        length: 10_000,
        starts: [("ch2".into(), 4_000), ("notes".into(), 8_000)].into_iter().collect(),
        marked_hidden: vec![(8_000, 10_000)],
        has_non_linear_flows: true,
    })
}

fn open_reader(name: &str, settings: Settings) -> Reader {
    let (worker, _commands) = Worker::recording_stub();
    let mut r = Reader::new(
        Rect::new(0, 0, 600, 800),
        Rc::new(worker),
        Store::at(std::env::temp_dir().join(format!("verso-{name}-{}", std::process::id()))),
        "book".into(),
        1,
        settings,
        vec![],
        Position::default(),
    );
    r.pages = 10;
    r
}

#[test]
fn effective_switch_is_book_value_else_settings_default() {
    let cases = [
        (false, None, false, 4_000),
        (true, None, true, 5_000),
        (true, Some(false), false, 4_000),
        (false, Some(true), true, 5_000),
    ];
    for (i, (default_hide, book_hide, expected_on, expected_progress)) in cases.into_iter().enumerate() {
        let name = format!("hidden-switch-{i}");
        remove_store(&name);
        let mut settings = with_bars(false, true);
        settings.hide_notes = default_hide;
        let mut r = open_reader(&name, settings);
        r.hide_notes(book_hide);
        assert_eq!(r.effective_hide_notes(), expected_on, "case {i}");
        let t = Theme::for_dpi(300);
        test_cx(&t, |cx| {
            r.receive(Reply::TextMap { generation: 1, map: notes_text_map() }, cx);
        });
        let p = page_at(4, 4_000, Some(4_000));
        r.shown = Some(p);
        let d = bar_data(&r.toc, &r.metadata, &r.page_map, r.shown.as_deref(), r.target, r.pages, &r.bars);
        assert_eq!(d.progress, expected_progress, "case {i}");
        drop(r);
        remove_store(&name);
    }
}

#[test]
fn ranges_arriving_after_first_page_redraw_bars_and_correct_saved_progress() {
    let name = "hidden-textmap-correct";
    remove_store(name);
    let mut settings = with_bars(false, true);
    settings.page_layout.bottom.slots = [None, None, Some(crate::page_layout::BarItem::Percent)];
    settings.page_layout.progress = crate::page_layout::ProgressLine::Off;
    let mut r = open_reader(name, settings);
    r.hide_notes(Some(true));
    let t = Theme::for_dpi(300);

    // First page arrives and is presented/saved before TextMap arrives.
    r.target = 4;
    test_cx(&t, |cx| {
        r.receive(Reply::Page(page_at(4, 4_000, Some(4_000))), cx);
    });
    assert!(r.save_pending);
    r.after_present();
    r.flush_position().unwrap();
    let before = r.store.book("book");
    assert_eq!((before.progress, before.raw_progress), (4_000, None));
    assert!(!r.save_pending);

    // When TextMap arrives with hidden ranges, bars redraw and save_pending is set.
    let (_, redraw) = refreshes(&t, |cx| {
        r.receive(Reply::TextMap { generation: 1, map: notes_text_map() }, cx);
    });
    assert!(redraw, "bars showing Percent must redraw when hidden ranges arrive");
    assert!(r.save_pending, "next save must correct the raw progress saved before ranges arrived");
    let d = bar_data(&r.toc, &r.metadata, &r.page_map, r.shown.as_deref(), r.target, r.pages, &r.bars);
    assert_eq!((d.progress, d.percent()), (5_000, 50));

    // The next present saves main progress alongside raw_progress.
    r.after_present();
    r.flush_position().unwrap();
    let after = r.store.book("book");
    assert_eq!((after.progress, after.raw_progress), (5_000, Some(4_000)));
    drop(r);
    remove_store(name);
}

#[test]
fn reopen_fast_path_first_page_is_not_converted_twice() {
    let name = "hidden-reopen-fast";
    remove_store(name);
    let store = Store::at(std::env::temp_dir().join(format!("verso-{name}-{}", std::process::id())));
    store
        .save_book(
            "book",
            &BookState {
                position: Position("page-4".into()),
                page: 4,
                progress: 5_000,
                raw_progress: Some(4_000),
                hide_notes: Some(true),
                ..Default::default()
            },
        )
        .unwrap();

    // Reopen feeds known_progress from raw_progress (4000), not main progress (5000).
    let saved = store.book("book");
    assert_eq!(saved.raw_progress(), 4_000);
    let mut r = open_reader(name, with_bars(false, true));
    r.hide_notes(saved.hide_notes);
    let t = Theme::for_dpi(300);

    // Fast-path first page has offset = None and raw progress from known_progress.
    r.target = 4;
    test_cx(&t, |cx| {
        r.receive(Reply::Page(page_at(4, saved.raw_progress(), None)), cx);
        r.receive(Reply::TextMap { generation: 1, map: notes_text_map() }, cx);
    });
    let d = bar_data(&r.toc, &r.metadata, &r.page_map, r.shown.as_deref(), r.target, r.pages, &r.bars);
    assert_eq!(d.progress, 5_000, "fast-path progress must convert once (4000 -> 5000), not twice");
    assert_eq!(d.percent(), 50);

    r.after_present();
    r.flush_position().unwrap();
    let resaved = r.store.book("book");
    assert_eq!((resaved.progress, resaved.raw_progress), (5_000, Some(4_000)));
    drop(r);
    remove_store(name);
}
