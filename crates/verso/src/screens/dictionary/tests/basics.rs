//! The card itself: content order and paging in both orientations, query
//! editing, switching preferences and stale replies.

use super::*;
use crate::screens::dictionary::content::content;
use crate::{
    dictionary::sets::{DEFAULT, Edit},
    platform::{TextInput, Waker},
    store::Store,
};
use std::{
    sync::mpsc,
    time::{Duration, Instant},
};

#[test]
fn styled_lookup_orders_content_and_pages_identically_in_both_orientations() -> anyhow::Result<()> {
    use crate::{
        dictionary::{Block, Entry, Span, worker::BaseForms},
        gfx::{Canvas, IconRenderer},
        ui::gesture::Direction,
    };
    let t = Theme::for_dpi(300);
    let root = std::env::temp_dir().join(format!("verso-styled-lookup-{}", std::process::id()));
    let worker = Rc::new(Worker::new(Store::at(root.clone()), Waker::new(|| {})));
    for screen in [Rect::new(0, 0, 1272, 1696), Rect::new(0, 0, 1696, 1272)] {
        let mut lookup =
            Lookup::new("leaves", worker.clone(), &t, screen, None, Default::default(), Tabs::offline(Tab::Dictionary));
        worker.cancel(); // This test supplies its own styled state.
        lookup.pending = false;
        lookup.complete = true;
        lookup.state = State::Definition {
            entries: vec![
                Entry {
                    headword: "leaf".into(),
                    blocks: vec![
                        Block {
                            kind: BlockKind::Text,
                            depth: 9,
                            text: "An example /liːf/".into(),
                            spans: vec![
                                Span {
                                    start: 0,
                                    end: 10,
                                    style: Style::BOLD.union(Style::ITALIC).union(Style::MUTED).union(Style::LINK),
                                },
                                Span { start: 11, end: 17, style: Style::PHONETIC },
                            ],
                        },
                        Block::plain("A long original definition with enough words to wrap. ".repeat(1000)),
                    ],
                },
                Entry { headword: "leave".into(), blocks: vec![Block::plain("To depart.")] },
            ],
            base_forms: Some(BaseForms { query: "leaves".into(), count: 2, parts: false }),
        };
        lookup.warnings = vec!["/gone is not available.".into()];
        let input = content(&lookup.state, false, false, &lookup.warnings, false, &t, L10n::default());
        let StyledBlock::Paragraph(p) = &input[3] else { panic!("definition paragraph") };
        assert_eq!(p.indent, (4 * t.dictionary_indent) as f32);
        assert_eq!(p.muted, INK2);
        assert!(
            p.spans[0]
                .style
                .contains(SpanStyle::BOLD.union(SpanStyle::ITALIC).union(SpanStyle::MUTED).union(SpanStyle::UNDERLINE))
        );
        assert!(p.spans[1].style.contains(SpanStyle::PHONETIC));
        let mut text = TextRenderer::new();
        let mut canvas = Canvas::new(screen.w as u32, screen.h as u32);
        let mut icons = IconRenderer::default();
        let draw = |lookup: &mut Lookup, canvas: &mut Canvas, text: &mut TextRenderer, icons: &mut IconRenderer| {
            canvas.fill(crate::ui::theme::PAPER);
            lookup.draw(&mut DrawCx::english(canvas, text, icons, &t, &mut Vec::new()));
            let r = lookup.body;
            (r.y..r.bottom())
                .flat_map(|y| {
                    canvas.gray_data()[y as usize * screen.w as usize + r.x as usize
                        ..y as usize * screen.w as usize + r.right() as usize]
                        .to_vec()
                })
                .collect::<Vec<_>>()
        };
        let first = draw(&mut lookup, &mut canvas, &mut text, &mut icons);
        assert!(!lookup.pages.as_ref().unwrap().pages().is_empty());
        assert!(lookup.pager.incomplete);
        assert!(lookup.busy());
        while lookup.paginating() {
            lookup.on_idle(&mut text);
        }
        assert!(!lookup.busy());
        assert!(!lookup.pager.incomplete);
        let pages = lookup.pages.as_ref().unwrap();
        let mut recovered = String::new();
        for page in pages.pages() {
            for part in &page.paragraphs {
                let piece = pages.piece(part.paragraph);
                let lines = &pages.paragraphs()[part.paragraph].lines[part.lines.clone()];
                recovered.push_str(&piece.text[lines.first().unwrap().bytes.start..lines.last().unwrap().bytes.end]);
                recovered.push('\n');
            }
        }
        assert_eq!(recovered.lines().filter(|s| *s == "leaf").count(), 1);
        assert_eq!(recovered.lines().filter(|s| *s == "leave").count(), 1);
        assert!(recovered.starts_with("Base forms of “leaves”\nleaf\n"));
        assert!(recovered.ends_with("leave\nTo depart.\n"));
        let mut cx = EventCx {
            theme: &t,
            screen,
            now: Instant::now(),
            toast: &mut None,
            forced: &mut Vec::new(),
            needs_redraw: &mut false,
            swipe: &mut None,
            battery: None,
            dark: false,
            l10n: L10n::default(),
        };
        let swipe = |dir| Gesture::Swipe { dir, from: screen.center(), to: screen.center() };
        lookup.on_gesture(&swipe(Direction::Left), &mut cx);
        assert_eq!(lookup.pager.page, 1);
        let second = draw(&mut lookup, &mut canvas, &mut text, &mut icons);
        assert_ne!(first, second);
        lookup.on_gesture(&swipe(Direction::Right), &mut cx);
        assert_eq!(first, draw(&mut lookup, &mut canvas, &mut text, &mut icons));
        lookup.on_gesture(&swipe(Direction::Left), &mut cx);
        assert_eq!(second, draw(&mut lookup, &mut canvas, &mut text, &mut icons));
    }
    // The worker may still be writing its first reply's preferences.
    drop(worker);
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}

#[test]
fn query_editing_switching_preferences_and_stale_replies() -> anyhow::Result<()> {
    let root = std::env::temp_dir().join(format!("verso-lookup-ui-{}", std::process::id()));
    let store = Store::at(root.clone());
    std::fs::create_dir_all(store.dictionary_dir())?;
    for name in ["a", "b"] {
        let path = store.dictionary_dir().join(name);
        std::fs::write(
            path.with_extension("ifo"),
            format!(
                "StarDict's dict ifo file\nversion=2.4.2\nbookname={name}\nwordcount=1\nidxfilesize=14\nsametypesequence=m\n"
            ),
        )?;
        std::fs::write(path.with_extension("idx"), b"Hello\0\0\0\0\0\0\0\0\x07")?;
        std::fs::write(path.with_extension("dict"), b"meaning")?;
    }
    let (tx, wake) = mpsc::channel();
    let worker = Rc::new(Worker::new(
        store.clone(),
        Waker::new(move || {
            let _ = tx.send(());
        }),
    ));
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1272, 1696);
    let mut lookup =
        Lookup::new("Hello", worker.clone(), &t, screen, None, Default::default(), Tabs::offline(Tab::Dictionary));
    let mut cx = EventCx {
        theme: &t,
        screen,
        now: Instant::now(),
        toast: &mut None,
        forced: &mut Vec::new(),
        needs_redraw: &mut false,
        swipe: &mut None,
        battery: None,
        dark: false,
        l10n: L10n::default(),
    };
    let wait = |lookup: &mut Lookup, cx: &mut EventCx| {
        let deadline = Instant::now() + Duration::from_secs(5);
        while lookup.pending || !lookup.complete {
            lookup.receive(cx);
            if !lookup.pending && lookup.complete {
                break;
            }
            assert!(Instant::now() < deadline);
            let _ = wake.recv_timeout(Duration::from_millis(20));
        }
    };
    wait(&mut lookup, &mut cx);
    assert!(matches!(&lookup.state, State::Definition { entries, .. } if entries[0].blocks[0].text == "meaning"));
    let exact = lookup.state.clone();
    let first_paragraph = |state: &State| {
        let StyledBlock::Paragraph(p) = content(state, false, false, &[], false, &t, L10n::default()).remove(0) else {
            panic!("first paragraph")
        };
        p.text
    };
    assert_eq!(first_paragraph(&exact), "Hello");
    for (count, parts, label) in
        [(1, false, "Base form of “axes”"), (2, false, "Base forms of “axes”"), (2, true, "Parts of “axes”")]
    {
        if let State::Definition { base_forms, .. } = &mut lookup.state {
            *base_forms = Some(crate::dictionary::worker::BaseForms { query: "axes".into(), count, parts });
        }
        assert_eq!(first_paragraph(&lookup.state), label);
    }
    assert!(!first_paragraph(&State::NoResult).contains("Base form"));
    lookup.state = exact;
    // Same-name copies show their source.
    assert_eq!(lookup.title(&lookup.catalog[0]), lookup.catalog[0].name);
    let mut copy = lookup.catalog[0].clone();
    copy.name = lookup.catalog[1].name.clone();
    lookup.catalog.push(copy.clone());
    assert_eq!(lookup.title(&copy), format!("{} · Verso", copy.name));
    lookup.catalog.pop();
    assert_eq!(copy.location(&lookup.sources), format!("Verso · {}", copy.id));
    let initial = lookup.selected.clone();
    lookup.cycle(1);
    wait(&mut lookup, &mut cx);
    assert_ne!(lookup.selected, initial);
    // A field edit leaves the source selection/query untouched until submit.
    lookup.field.focused = true;
    lookup.keyboard.visible = true;
    assert!(lookup.on_text_input(&TextInput::Clear, &mut cx));
    assert!(lookup.on_text_input(&TextInput::Insert("absent".into()), &mut cx));
    assert!(lookup.on_text_input(&TextInput::Submit, &mut cx));
    wait(&mut lookup, &mut cx);
    assert_eq!(lookup.state, State::NoResult);
    // Change requests are persisted before the next result or exit barrier.
    worker.edit(Edit::MoveDictionary { set: DEFAULT.into(), dictionary: "b.ifo".into(), position: 0 });
    lookup.submit(false);
    wait(&mut lookup, &mut cx);
    assert_eq!(lookup.catalog[0].id, "b.ifo");
    // Returning from management repeats the submitted query and keeps an unsubmitted edit.
    lookup.field.edit(&TextInput::Clear);
    lookup.field.edit(&TextInput::Insert("draft".into()));
    lookup.returning = true;
    lookup.receive(&mut cx);
    wait(&mut lookup, &mut cx);
    assert_eq!((lookup.query.as_str(), lookup.field.value()), ("absent", "draft"));
    assert_eq!(lookup.state, State::NoResult);
    worker.edit(Edit::Disabled { set: DEFAULT.into(), dictionary: "b.ifo".into(), disabled: true });
    worker.flush()?;
    let prefs: crate::dictionary::sets::Preferences =
        serde_json::from_slice(&std::fs::read(store.dictionary_preferences())?)?;
    // Disabled, it moves below the enabled dictionaries.
    let default = prefs.set(crate::dictionary::sets::DEFAULT);
    let b = default.dictionaries.iter().position(|d| d.id == "b.ifo").unwrap();
    assert!(default.dictionaries[b].disabled);
    assert_eq!(b, default.boundary());
    // The edit changed the service revision, so the next receive repeats
    // the query. Let that finish first: a repeat would clear the injected
    // reply below, and its real reply could end the pending request.
    lookup.receive(&mut cx);
    wait(&mut lookup, &mut cx);
    // An obsolete worker reply must not replace a newer request.
    let old = lookup.request;
    lookup.request += 1;
    lookup.pending = true;
    lookup.worker.result_for_test(crate::dictionary::worker::Reply {
        id: old,
        matches: vec![],
        complete: true,
        preparing: None,
        unprepared: vec![],
        missing: vec![],
        sets: vec![],
        active_set: crate::dictionary::sets::DEFAULT.into(),
        change_error: None,
        word_forms: vec![],
        dictionaries: Vec::new(),
        sources: Vec::new(),
        warnings: Vec::new(),
        selected: None,
        state: Some(State::Missing),
        save_error: None,
    });
    lookup.receive(&mut cx);
    assert!(lookup.pending);
    assert_eq!(lookup.catalog.len(), 2);
    worker.flush()?;
    drop(lookup);
    drop(worker);
    std::fs::remove_dir_all(root)?;
    Ok(())
}
