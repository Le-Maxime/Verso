//! Tests for the reader's annotation state, the Notes view and its note
//! editor.

use super::*;
#[test]
fn obsolete_resolutions_and_cancelled_imports_never_change_saved_entries() {
    let mut state = State { revision: 7, resolving: true, import_id: 9, importing: true, ..Default::default() };
    let reply = |revision, preview| Reply::Resolved {
        generation: 1,
        revision,
        entries: vec![Resolved { index: 0, page: Some(3), last: 3 }],
        openings: vec![],
        preview,
        painted: 0,
    };
    assert!(!state.receive(reply(6, false)));
    assert!(state.resolved.is_empty());
    assert!(!state.receive(reply(8, true)));
    assert!(state.preview_resolved.is_empty());
    state.cancel_import();
    assert!(!state.receive(reply(9, true)));
    assert!(state.collection.records.is_empty());
    assert!(state.receive(reply(7, false)));
    assert!(!state.resolving);
    assert_eq!(state.resolved[0].page, Some(3));
}
#[test]
fn committed_resolution_invalidates_queued_running_and_completed_import_previews() {
    for stage in 0..3 {
        let mut state = ready(&["saved"]);
        let mut sent = Vec::new();
        state.start_import("/metadata.epub.lua".into());
        let old = state.import_id;
        let preview = Preview { records: vec![entry("imported", None)], ..Default::default() };
        let resolved = |revision, preview| Reply::Resolved {
            generation: 1,
            revision,
            entries: vec![Resolved { index: 0, page: Some(3), last: 3 }],
            openings: vec![],
            preview,
            painted: 0,
        };
        if stage >= 1 {
            state.apply(worker::Reply::Preview(old, Ok(preview.clone())), 1, &mut |c| sent.push(c));
            assert!(matches!(sent.pop(), Some(Command::Resolve { preview: true, .. })));
        }
        if stage == 2 {
            assert!(state.receive(resolved(old, true)));
            assert!(!state.importing && state.preview.is_some());
        }

        state.resolve_with(1, &mut |c| sent.push(c));
        assert!(matches!(sent.pop(), Some(Command::Resolve { preview: false, .. })));
        assert!(!state.importing && state.preview.is_none());
        assert!(state.preview_resolved.is_empty());
        assert!(state.import_error.as_deref().unwrap().contains("Preview the import again"));
        assert_ne!(state.import_id, old);
        // Either worker may finish obsolete work after cancellation.
        state.apply(worker::Reply::Preview(old, Ok(preview.clone())), 1, &mut |c| sent.push(c));
        assert!(sent.is_empty(), "stale I/O cannot restart preview resolution");
        assert!(!state.receive(resolved(old, true)));
        assert!(state.preview.is_none(), "an invalidated preview cannot be confirmed");
        assert_eq!(state.collection.records.len(), 1, "saved highlights stay untouched");

        assert!(state.receive(resolved(state.revision, false)));
        state.start_import("/metadata.epub.lua".into());
        let retried = state.import_id;
        assert!(state.importing && state.import_error.is_none());
        state.apply(worker::Reply::Preview(retried, Ok(preview)), 1, &mut |c| sent.push(c));
        assert!(matches!(sent.pop(), Some(Command::Resolve { preview: true, .. })));
        assert!(state.receive(resolved(retried, true)));
        assert!(!state.importing && state.preview.is_some(), "retry reaches a confirmable preview");
    }
}

#[test]
fn import_errors_stay_separate_and_a_flushed_retry_clears_only_the_save_error() {
    let mut state = State { ready: true, ..Default::default() };
    let mut sent = vec![];
    let mut send = |c: Command| sent.push(c);
    state.pending = true;
    assert!(state.apply(worker::Reply::Saved(Err("disk full".into())), 1, &mut send).is_some());
    assert_eq!(state.save_error.as_deref(), Some("disk full"));
    assert!(!state.pending);
    state.start_import("/missing/metadata.epub.lua".into());
    let id = state.import_id;
    assert!(state.apply(worker::Reply::Preview(id, Err("not found".into())), 1, &mut send).is_none());
    assert_eq!(state.import_error.as_deref(), Some("not found"));
    assert_eq!(state.save_error.as_deref(), Some("disk full"), "import errors never replace save errors");
    // A stale preview reply after a newer request changes nothing.
    state.start_import("/other.lua".into());
    assert!(state.import_error.is_none());
    state.apply(worker::Reply::Preview(id, Err("old".into())), 1, &mut send);
    assert!(state.import_error.is_none() && state.importing);
    // The ordered worker reports a retry that a flush completed.
    let message = state.apply(worker::Reply::Saved(Ok(())), 1, &mut send);
    assert_eq!(message.as_deref(), Some("Saved after retry"));
    assert!(state.save_error.is_none());
    assert!(state.importing, "queued import state survives the save acknowledgement");
    assert!(sent.is_empty());
}
/// A loaded, resolved state: highlights "h0", "h1" on pages 2 and 6, and
/// bookmarks "b0" (p. 4) and "b1", "b2" (both p. 6 after a size change).
fn with_bookmarks() -> State {
    let mut state = ready(&["h0", "b0", "h1", "b1", "b2"]);
    for i in [1, 3, 4] {
        state.collection.records[i].kind = Kind::Bookmark;
    }
    state.resolved = [(0, 2), (1, 4), (3, 6), (4, 6), (2, 6)]
        .into_iter()
        .map(|(index, page)| Resolved { index, page: Some(page), last: page })
        .collect();
    state
}
fn opening(start: &str) -> Opening {
    Opening {
        range: crate::document::TextRange {
            start: crate::document::Position(start.into()),
            end: crate::document::Position(format!("{start}/text().20")),
        },
        text: "It was a bright cold".into(),
    }
}
#[test]
fn toggling_adds_one_bookmark_and_removes_every_bookmark_on_the_page() {
    let mut state = with_bookmarks();
    let mut sent = vec![];
    assert_eq!(state.bookmarks_on(6), vec![3, 4]);
    assert!(state.bookmarked(4) && !state.bookmarked(2), "a highlight is not a bookmark");
    assert_eq!((state.highlight(0), state.highlight(1), state.highlight(2)), (Some(0), Some(2), None));

    // One bookmark: removed at once; the highlight numbers cached pages
    // hold still name the same highlights.
    assert_eq!(state.toggle_with(1, 4, false, &mut |c| sent.push(c)), Ok(Toggle::Removed));
    assert!(sent.is_empty() && state.pending, "removing needs no engine call, just a save");
    assert_eq!(state.collection.manifest.records, ["h0", "h1", "b1", "b2"]);
    assert!(!state.bookmarked(4));
    assert_eq!(state.ordered(), vec![0, 2, 3, 1], "reading order kept, indices shifted");
    assert_eq!((state.highlight(0), state.highlight(1)), (Some(0), Some(1)));
    assert_eq!(state.toggle_with(1, 6, false, &mut |c| sent.push(c)), Err(not_ready(L10n::default())), "while saving");
    state.pending = false;

    // Several bookmarks on one page: all go, after asking when one has a note.
    state.collection.records[3].note = Some("typed".into());
    assert_eq!(state.toggle_with(1, 6, false, &mut |c| sent.push(c)), Ok(Toggle::Confirm));
    assert_eq!(state.collection.records.len(), 4, "nothing removed before confirming");
    assert_eq!(state.toggle_with(1, 6, true, &mut |c| sent.push(c)), Ok(Toggle::Removed));
    assert_eq!(state.collection.manifest.records, ["h0", "h1"]);
    assert_eq!(state.ordered(), vec![0, 1]);
    state.pending = false;

    // No bookmark: the page's opening words are asked for, then added.
    assert_eq!(state.toggle_with(1, 6, false, &mut |c| sent.push(c)), Ok(Toggle::Requested));
    let Some(Command::Opening(request)) = sent.pop() else { panic!("asks for the opening words") };
    assert_eq!((request.generation, request.page), (1, 6));
    assert!(!state.can_toggle(), "one request at a time");
    assert!(state.receive_opening(request, Ok(opening("/p[9]")), 1, "Chapter 2".into()).is_none());
    let added = state.collection.records.last().unwrap();
    assert_eq!(added.kind, Kind::Bookmark);
    assert_eq!((added.quotation.as_str(), added.chapter.as_str()), ("It was a bright cold", "Chapter 2"));
    assert_eq!(added.range.start.0, "/p[9]");
    assert!(state.pending && state.bookmarked(6));
    assert_eq!(state.ordered(), vec![0, 2, 1], "the page start comes before a highlight on that page");
    // Bookmark saves are quiet: the mark is the confirmation. A failure
    // still says so, and a highlight's save still says "Saved".
    assert_eq!(state.apply(worker::Reply::Saved(Ok(())), 1, &mut |c| sent.push(c)), None);
    assert_eq!(state.toggle_with(1, 6, false, &mut |c| sent.push(c)), Ok(Toggle::Removed));
    let failed = state.apply(worker::Reply::Saved(Err("disk full".into())), 1, &mut |c| sent.push(c));
    assert!(failed.unwrap().contains("disk full"));
    state.save();
    assert_eq!(
        state.apply(worker::Reply::Saved(Ok(())), 1, &mut |c| sent.push(c)).as_deref(),
        Some("Saved after retry")
    );
    state.save();
    assert_eq!(state.apply(worker::Reply::Saved(Ok(())), 1, &mut |c| sent.push(c)).as_deref(), Some("Saved"));
    assert_eq!(state.highlight(1), Some(1));
}
#[test]
fn stale_or_failed_opening_replies_add_nothing() {
    let mut state = with_bookmarks();
    let mut sent = vec![];
    let ask = |state: &mut State, page| {
        let mut sent = vec![];
        assert_eq!(state.toggle_with(1, page, false, &mut |c| sent.push(c)), Ok(Toggle::Requested));
        match sent.pop() {
            Some(Command::Opening(r)) => r,
            _ => panic!("asks for the opening words"),
        }
    };
    let count = state.collection.records.len();
    // A newer layout.
    let request = ask(&mut state, 3);
    assert!(state.receive_opening(request, Ok(opening("/p")), 2, String::new()).is_none());
    // A different request.
    let request = ask(&mut state, 3);
    let other = OpeningRequest { id: request.id + 1, ..request };
    assert!(state.receive_opening(other, Ok(opening("/p")), 1, String::new()).is_none());
    assert!(state.bookmark_request.is_some(), "still waiting for its own reply");
    // A resolution started meanwhile (a relayout or another change).
    state.resolve_with(1, &mut |c| sent.push(c));
    assert!(matches!(sent.pop(), Some(Command::Resolve { fingerprint, .. }) if fingerprint.is_empty()));
    assert!(state.bookmark_request.is_none() && state.bookmarks_on(6).is_empty());
    assert!(state.receive_opening(request, Ok(opening("/p")), 1, String::new()).is_none());
    state.receive(Reply::Resolved {
        generation: 1,
        revision: state.revision,
        entries: (0..count).map(|index| Resolved { index, page: Some(1), last: 1 }).collect(),
        openings: vec![],
        preview: false,
        painted: 0,
    });
    // The engine couldn't read the page.
    let request = ask(&mut state, 3);
    let message = state.receive_opening(request, Err("no page".into()), 1, String::new());
    assert!(message.unwrap().contains("no page"));
    assert_eq!(state.collection.records.len(), count);
    assert!(!state.pending && state.can_toggle());
    // Not ready: before loading, and while resolving.
    let nr = not_ready(L10n::default());
    assert_eq!(State::default().toggle_with(1, 3, false, &mut |c| sent.push(c)), Err(nr.clone()));
    state.resolving = true;
    assert_eq!(state.toggle_with(1, 3, false, &mut |c| sent.push(c)), Err(nr));
    assert!(sent.is_empty());
}
fn entry(id: &str, note: Option<&str>) -> Annotation {
    Annotation {
        version: 1,
        kind: crate::annotations::Kind::Highlight,
        style: Default::default(),
        color: Default::default(),
        id: id.into(),
        book: "book".into(),
        fingerprint: "content".into(),
        range: crate::document::TextRange {
            start: crate::document::Position("/a".into()),
            end: crate::document::Position("/b".into()),
        },
        quotation: format!("Quote {id}"),
        created: "2026-11-15".into(),
        chapter: "Chapter".into(),
        note: note.map(Into::into),
        provenance: Some(crate::annotations::Provenance { source: "s".into(), entry: id.into() }),
    }
}
fn ready(ids: &[&str]) -> State {
    let mut state = State { ready: true, ..Default::default() };
    for id in ids {
        state.collection.add(entry(id, None));
    }
    state
}
#[test]
fn imported_bookmarks_take_their_opening_words_and_unresolved_ones_are_left_out() {
    let mut state = ready(&["saved"]);
    let mut sent = vec![];
    state.start_import("/metadata.epub.lua".into());
    let id = state.import_id;
    let mut records = vec![entry("highlight", None), entry("bookmark", None), entry("lost", None)];
    for a in &mut records[1..] {
        a.kind = Kind::Bookmark;
        a.range.end = crate::document::Position(String::new());
        a.quotation.clear();
    }
    let preview = Preview { records, duplicates: 4, unsupported: 1, ..Default::default() };
    state.apply(worker::Reply::Preview(id, Ok(preview)), 1, &mut |c| sent.push(c));
    assert!(matches!(sent.pop(), Some(Command::Resolve { preview: true, .. })));
    let found = [(0, None), (1, Some(7)), (2, None)];
    assert!(state.receive(Reply::Resolved {
        generation: 1,
        revision: id,
        entries: found.into_iter().map(|(index, page)| Resolved { index, page, last: page.unwrap_or(0) }).collect(),
        openings: vec![(1, opening("/body/p[3]"))],
        preview: true,
        painted: 0,
    }));
    let counts = state.preview_counts();
    let expected = ImportCounts {
        highlights: 1,
        unresolved_highlights: 1,
        bookmarks: 1,
        unresolved_bookmarks: 1,
        duplicates: 4,
        unsupported: 1,
    };
    assert_eq!(counts, expected);
    let l10n = L10n::default();
    let summary = import_summary(&counts, l10n);
    assert!(summary.starts_with("New: 1 highlight, 1 bookmark · 4 already imported · 2 unresolved · 1 unsupported"));
    assert!(summary.contains("imported without a page") && summary.contains("are left out"));
    assert!(!import_summary(&ImportCounts { bookmarks: 1, ..Default::default() }, l10n).contains("left out"));
    state.confirm_with(1, &mut |c| sent.push(c));
    let ids: Vec<_> = state.collection.records.iter().map(|a| a.id.as_str()).collect();
    assert_eq!(ids, ["saved", "highlight", "bookmark"], "the unresolved highlight stays; the bookmark doesn't");
    let b = &state.collection.records[2];
    assert_eq!(b.quotation, "It was a bright cold");
    assert_eq!(b.range, opening("/body/p[3]").range);
    assert!(!state.collection.manifest.sources.contains("lost"), "a later import can try it again");
    assert!(state.pending);
    assert!(matches!(sent.pop(), Some(Command::Resolve { preview: false, .. })));
}
#[test]
fn bulk_imported_bookmarks_are_placed_on_open_and_lost_ones_removed() {
    let mut state = ready(&["h", "placed", "lost", "own"]);
    for (i, a) in state.collection.records.iter_mut().enumerate().skip(1) {
        a.kind = Kind::Bookmark;
        a.range.end = crate::document::Position(String::new());
        a.quotation.clear();
        if i < 3 {
            a.fingerprint.clear();
        }
    }
    let mut sent = vec![];
    state.resolve_with(1, &mut |c| sent.push(c));
    let found = [(0, Some(2)), (1, Some(5)), (2, None), (3, None)];
    assert!(state.receive(Reply::Resolved {
        generation: 1,
        revision: state.revision,
        entries: found.into_iter().map(|(index, page)| Resolved { index, page, last: page.unwrap_or(0) }).collect(),
        openings: vec![(1, opening("/body/p[3]"))],
        preview: false,
        painted: 0,
    }));
    let records = &state.collection.records;
    assert_eq!(records.len(), 3, "the lost import is removed; Verso's own unresolved bookmark stays");
    let placed = &records[1];
    assert_ne!(placed.id, "placed", "a new record");
    assert_eq!(
        (placed.range.clone(), placed.quotation.as_str()),
        (opening("/body/p[3]").range, "It was a bright cold")
    );
    assert_eq!(records[2].id, "own");
    assert!(state.collection.manifest.sources.contains("lost"), "not imported again");
    assert_eq!(state.pages(), [Some(2), Some(5), None]);
    assert!(state.pending && state.quiet, "saved without a message");
    assert_eq!(state.removed, [2], "for the open Notes view to remap");
}
#[test]
fn notes_targets_follow_their_records_past_a_removal_and_a_removed_one_closes() {
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1072, 1448);
    let empty_map = PageMap::default();
    let empty =
        PageNumbering { map: &empty_map, mode: PageNumbers::Screen, hidden: crate::reader::hidden::Hidden::none() };
    let state = ready(&["a", "lost", "b", "c"]);
    let removed = [1];
    let l10n = L10n::default();
    let mut detail = View::new(&t, screen, &state, empty, None, None, &[], false, l10n);
    detail.detail(3);
    detail.records_removed(&removed, &t);
    assert!(matches!(detail.mode, Mode::Detail(2)), "still \"c\"");
    let mut note = View::new(&t, screen, &state, empty, None, None, &[], false, l10n);
    note.edit_note(NoteTarget::Existing(2), &state, &t);
    note.records_removed(&removed, &t);
    assert!(matches!(note.mode, Mode::Note(NoteTarget::Existing(1))), "Save writes to \"b\"");
    note.edit_note(NoteTarget::Existing(1), &state, &t);
    note.records_removed(&[1], &t);
    assert!(matches!(note.mode, Mode::List) && !note.keyboard.visible, "its record is gone");
    let mut subset = View::new(&t, screen, &state, empty, Some(vec![0, 1, 3]), None, &[], false, l10n);
    subset.records_removed(&removed, &t);
    assert_eq!(subset.ids, vec![0, 2]);
}
#[test]
fn a_held_tap_on_a_notes_row_is_dropped_when_the_rows_reorder_under_it() {
    let t = Theme::for_dpi(300);
    let empty_map = PageMap::default();
    let empty =
        PageNumbering { map: &empty_map, mode: PageNumbers::Screen, hidden: crate::reader::hidden::Hidden::none() };
    // Still locating: saved order. Resolved: "b" comes first.
    let mut state = State { resolving: true, ..ready(&["a", "b"]) };
    let mut view = View::new(&t, Rect::new(0, 0, 1072, 1448), &state, empty, None, None, &[], false, L10n::default());
    let p = view.list.row_rect(0).center();
    let held = |view: &mut View, state: &State| {
        view.gesture(&Gesture::Down(p), state, empty, &t);
        view.refresh_keep(state, empty);
        view.gesture(&Gesture::Tap(p), state, empty, &t);
        let opened = matches!(view.mode, Mode::Detail(_));
        view.mode = Mode::List;
        opened
    };
    assert!(held(&mut view, &state), "an unchanged refresh keeps the tap");
    state.resolving = false;
    state.resolved =
        [(1, 2), (0, 5)].into_iter().map(|(index, page)| Resolved { index, page: Some(page), last: page }).collect();
    view.gesture(&Gesture::Down(p), &state, empty, &t);
    view.refresh_keep(&state, empty);
    assert_eq!(view.ids, vec![1, 0]);
    view.gesture(&Gesture::Tap(p), &state, empty, &t);
    assert!(matches!(view.mode, Mode::List), "no entry opens");
}
#[test]
fn a_new_note_saves_with_its_highlight_and_waits_while_a_save_runs() {
    let mut state = ready(&[]);
    let mut a = entry("new", None);
    a.note = crate::annotations::clean_note("  a thought ");
    assert!(state.add(a.clone()).is_ok());
    assert!(state.pending, "one save carries the highlight and its note");
    assert_eq!(state.collection.records[0].note.as_deref(), Some("a thought"));
    let nr = not_ready(L10n::default());
    assert_eq!(state.add(entry("other", None)), Err(nr.clone()), "nothing is added while saving");
    assert_eq!(state.set_note(0, Some("x".into())), Err(nr.clone()));
    assert_eq!(state.collection.records.len(), 1);
    let mut send = |_: Command| {};
    assert_eq!(state.apply(worker::Reply::Saved(Ok(())), 1, &mut send).as_deref(), Some("Saved"));
    let mut loading = State::default();
    assert_eq!(loading.add(entry("early", None)), Err(nr));
    assert!(loading.collection.records.is_empty());
}
#[test]
fn editing_a_note_replaces_the_record_in_place_and_deleting_keeps_the_highlight() {
    let mut state = ready(&["first", "second", "third"]);
    assert_eq!(state.set_note(1, Some("Fresh".into())), Ok(true));
    assert!(state.pending);
    let edited = state.collection.records[1].clone();
    assert_ne!(edited.id, "second", "record files are immutable: an edit is a new record");
    assert_eq!(edited.note.as_deref(), Some("Fresh"));
    assert_eq!((edited.quotation.as_str(), edited.created.as_str()), ("Quote second", "2026-11-15"));
    assert_eq!(state.collection.manifest.records, ["first", edited.id.as_str(), "third"]);
    assert!(state.collection.manifest.sources.contains("second"), "imports stay suppressed");
    state.pending = false;
    assert_eq!(state.set_note(1, Some("Fresh".into())), Ok(false), "unchanged text saves nothing");
    assert!(!state.pending);
    assert_eq!(state.set_note(1, None), Ok(true));
    assert!(state.collection.records[1].note.is_none());
    assert_eq!(state.collection.records.len(), 3, "deleting a note keeps the highlight");
    state.pending = false;
    assert!(state.set_note(9, None).is_err());
}
#[test]
fn a_failed_save_keeps_the_note_in_memory_and_exports_never_touch_save_errors() {
    let mut state = ready(&["first"]);
    let mut send = |_: Command| {};
    state.set_note(0, Some("Kept".into())).unwrap();
    let message = state.apply(worker::Reply::Saved(Err("disk full".into())), 1, &mut send);
    assert!(message.unwrap().starts_with("Couldn't save"));
    assert_eq!(state.collection.records[0].note.as_deref(), Some("Kept"), "visible until a retry");
    assert!(
        state.export("Title".into(), "Author".into(), 412, &PageMap::default()),
        "the in-memory collection exports"
    );
    assert!(state.exporting && !state.can_export());
    assert!(!state.export("Title".into(), "Author".into(), 412, &PageMap::default()), "one export at a time");
    let message = state.apply(worker::Reply::Exported(Err("read-only".into())), 1, &mut send);
    assert!(message.is_none(), "the status line reports exports");
    assert!(matches!(&state.export_result, Some(Err(e)) if e == "read-only"));
    assert!(!state.exporting);
    assert_eq!(state.save_error.as_deref(), Some("disk full"), "an export never clears a save error");
    state.export("Title".into(), "Author".into(), 412, &PageMap::default());
    let path = PathBuf::from("/mnt/us/verso/data/exports/Title (book).md");
    let message = state.apply(worker::Reply::Exported(Ok(path.clone())), 1, &mut send);
    assert!(message.is_none());
    assert!(matches!(&state.export_result, Some(Ok(p)) if *p == path));
    assert_eq!(state.save_error.as_deref(), Some("disk full"));
    assert!(!ready(&[]).can_export(), "nothing to export");
    assert!(!State::default().can_export(), "not loaded yet");
}
#[test]
fn the_note_editor_saves_on_submit_hides_its_keyboard_and_fits_short_screens() {
    use crate::gfx::{Canvas, IconRenderer, TextRenderer};
    let mut state = ready(&["first"]);
    state.collection.records[0].note = Some("Old\nnote".into());
    let mut text = TextRenderer::new();
    let mut icons = IconRenderer::default();
    let t = Theme::for_dpi(300);
    let empty_map = PageMap::default();
    let empty =
        PageNumbering { map: &empty_map, mode: PageNumbers::Screen, hidden: crate::reader::hidden::Hidden::none() };
    for (w, h) in [(1072, 1448), (1448, 1072), (1272, 1696), (1696, 1272)] {
        let screen = Rect::new(0, 0, w, h);
        let mut view = View::new(&t, screen, &state, empty, None, None, &[], false, L10n::default());
        view.detail(0);
        view.edit_note(NoteTarget::Existing(0), &state, &t);
        let mut canvas = Canvas::new(w as u32, h as u32);
        view.draw(&mut DrawCx::english(&mut canvas, &mut text, &mut icons, &t, &mut Vec::new()), &state, empty);
        let area = view.note.rect();
        assert!(area.h >= 3 * t.body.line_height() as i32, "{w}x{h}: room to type");
        assert!(area.bottom() <= view.keyboard.rect().y, "{w}x{h}: above the keyboard");
        view.input(&TextInput::Dismiss);
        view.draw(&mut DrawCx::english(&mut canvas, &mut text, &mut icons, &t, &mut Vec::new()), &state, empty);
        assert!(view.note.rect().bottom() <= view.save_note.rect().y, "{w}x{h}");
        assert!(view.save_note.rect().h >= t.target, "{w}x{h}");
    }
    // The flow, once.
    let mut view = View::new(&t, Rect::new(0, 0, 1072, 1448), &state, empty, None, None, &[], false, L10n::default());
    view.detail(0);
    view.edit_note(NoteTarget::Existing(0), &state, &t);
    assert!(view.editing_note() && view.keyboard.visible);
    assert_eq!(view.note.value(), "Old\nnote", "existing text (with its break) is editable");
    assert!(matches!(view.input(&TextInput::Insert(" more".into())), (true, None)));
    assert!(matches!(view.input(&TextInput::Dismiss), (true, None)));
    assert!(!view.keyboard.visible && view.editing_note(), "Hide keeps the editor");
    assert!(matches!(view.input(&TextInput::Insert("x".into())), (false, None)), "unfocused");
    view.focus_note(true, &t);
    match view.input(&TextInput::Submit) {
        (true, Some(Event::SaveNote(NoteTarget::Existing(0), text))) => assert_eq!(text, "Old\nnote more"),
        _ => panic!("Submit saves"),
    }
    view.close_note(&t);
    assert!(!view.editing_note() && !view.keyboard.visible);
}
#[test]
fn the_notes_list_mixes_kinds_in_reading_order_filters_them_and_opens_near_the_page() {
    use crate::gfx::{Canvas, IconRenderer, TextRenderer};
    let state = with_bookmarks();
    let (mut text, mut icons) = (TextRenderer::new(), IconRenderer::default());
    let empty_map = PageMap::default();
    let empty =
        PageNumbering { map: &empty_map, mode: PageNumbers::Screen, hidden: crate::reader::hidden::Hidden::none() };
    // 6" screens in both orientations, and the 300 dpi presets.
    for (w, h, dpi) in [(600, 800, 167), (800, 600, 167), (1072, 1448, 300), (1696, 1272, 300)] {
        let t = Theme::for_dpi(dpi);
        let screen = Rect::new(0, 0, w, h);
        let l10n = L10n::default();
        let mut view = View::new(&t, screen, &state, empty, None, Some(6), &[], false, l10n);
        assert_eq!(view.ids, vec![0, 1, 3, 4, 2], "{w}x{h}: reading order, both kinds");
        assert!(view.import.rect().bottom() < view.filter.rect().y, "{w}x{h}");
        assert!(view.filter.rect().bottom() < view.list_rect.y, "{w}x{h}");
        assert!(view.list_rect.bottom() < view.pager.rect().y, "{w}x{h}");
        let per_page = view.list.paging().range(0).len();
        assert!(per_page >= 2, "{w}x{h}: {per_page} rows a page");
        // Opens on the pager page with the last entry on or before p. 7
        // (page 6), the highlight that follows the page's bookmarks.
        assert_eq!(view.pager.page, view.list.paging().page_of(4), "{w}x{h}");
        let mut canvas = Canvas::new(w as u32, h as u32);
        view.draw(&mut DrawCx::english(&mut canvas, &mut text, &mut icons, &t, &mut Vec::new()), &state, empty);
        assert_eq!(
            View::new(&t, screen, &state, empty, None, Some(0), &[], false, l10n).pager.page,
            0,
            "before every entry"
        );
    }
    let t = Theme::for_dpi(300);
    let l10n = L10n::default();
    let mut view = View::new(&t, Rect::new(0, 0, 1072, 1448), &state, empty, None, None, &[], false, l10n);
    let rows = &view.list.rows;
    assert_eq!((rows[0].icon, rows[1].icon), (Some(Icon::Highlighter), Some(Icon::BookmarkFilled)));
    assert_eq!(rows[0].label, "Quote h0");
    assert_eq!(rows[1].label, "Quote b0…", "a bookmark shows its opening words");
    assert_eq!(rows[1].sub.as_deref(), Some("Chapter · p. 5"));
    // Screen mode: a page map appends `(book <label>)`.
    // Book mode: shows the first book label (`p. 12`), or omits it before the first marker.
    let pub_map = PageMap {
        entries: vec![
            crate::document::PageMapEntry { label: "12".into(), page: 4 },
            crate::document::PageMapEntry { label: "13".into(), page: 4 },
        ],
    };
    let pub_screen =
        PageNumbering { map: &pub_map, mode: PageNumbers::Screen, hidden: crate::reader::hidden::Hidden::none() };
    let pub_view = View::new(&t, Rect::new(0, 0, 1072, 1448), &state, pub_screen, None, None, &[], false, l10n);
    assert_eq!(pub_view.list.rows[0].sub.as_deref(), Some("Chapter · p. 3"), "before first marker");
    assert_eq!(pub_view.list.rows[1].sub.as_deref(), Some("Chapter · p. 5 (book 12–13)"));
    let pub_book =
        PageNumbering { map: &pub_map, mode: PageNumbers::Book, hidden: crate::reader::hidden::Hidden::none() };
    let mut book_view = View::new(&t, Rect::new(0, 0, 1072, 1448), &state, pub_book, None, None, &[], false, l10n);
    assert_eq!(book_view.list.rows[0].sub.as_deref(), Some("Chapter"), "before first marker in book mode");
    assert_eq!(book_view.list.rows[1].sub.as_deref(), Some("Chapter · p. 12"));
    // Refreshing while reading page 2 of a detail view must not clamp pager to the 1-page list.
    book_view.detail(1);
    book_view.pager.set(1, 2);
    book_view.refresh_keep(&state, pub_book);
    assert_eq!(book_view.pager.page, 1, "detail page survives refresh");
    // No chapter + before first marker in Book mode: omit empty sub and leading newline in detail.
    let mut no_chapter = with_bookmarks();
    no_chapter.collection.records[0].chapter.clear();
    let mut bare_view = View::new(&t, Rect::new(0, 0, 1072, 1448), &no_chapter, pub_book, None, None, &[], false, l10n);
    assert_eq!(bare_view.list.rows[0].sub, None);
    bare_view.detail(0);
    let mut canvas = Canvas::new(1072, 1448);
    bare_view.draw(
        &mut DrawCx::english(&mut canvas, &mut text, &mut icons, &t, &mut Vec::new()),
        &no_chapter,
        pub_book,
    );
    assert!(!bare_view.detail_pages[0].starts_with('\n'), "no blank leading line: {:?}", bare_view.detail_pages[0]);
    // The filter, from its segments' taps.
    let tap = |view: &mut View, segment: usize| {
        let r = view.filter.rect();
        let p = crate::geom::Point::new(r.x + r.w * (2 * segment as i32 + 1) / 6, r.center().y);
        view.gesture(&Gesture::Down(p), &state, empty, &t);
        view.gesture(&Gesture::Tap(p), &state, empty, &t)
    };
    assert!(tap(&mut view, 2).is_none());
    assert_eq!(view.ids, vec![1, 3, 4]);
    tap(&mut view, 1);
    assert_eq!(view.ids, vec![0, 2]);
    tap(&mut view, 0);
    assert_eq!(view.ids.len(), 5);
    // A tapped overlap subset has no filter; removing returns to the full list.
    let mut subset = View::new(&t, Rect::new(0, 0, 1072, 1448), &state, empty, Some(vec![2]), None, &[], false, l10n);
    assert_eq!(subset.list_rect.y, subset.body.y, "no room kept for a filter");
    subset.after_remove(&state, empty, &t);
    assert_eq!((subset.ids.len(), subset.list_rect.y > subset.filter.rect().bottom()), (5, true));
    // Unresolved and textless bookmarks.
    let mut state = with_bookmarks();
    state.collection.records[1].quotation.clear();
    state.resolved.retain(|e| e.index != 3);
    state.resolved.push(Resolved { index: 3, page: None, last: 0 });
    let view = View::new(&t, Rect::new(0, 0, 1072, 1448), &state, empty, None, None, &[], false, l10n);
    assert_eq!(view.list.rows[1].label, "A page without text");
    assert_eq!(view.list.rows[4].sub.as_deref(), Some("Chapter · Unresolved"));
}
/// Taps segment `k` of a row of `n`.
fn tap_segment(view: &mut View, row: Rect, k: usize, n: usize, state: &State) -> Option<Event> {
    let t = Theme::for_dpi(300);
    let empty_map = PageMap::default();
    let empty =
        PageNumbering { map: &empty_map, mode: PageNumbers::Screen, hidden: crate::reader::hidden::Hidden::none() };
    let p = crate::geom::Point::new(row.x + row.w * (2 * k as i32 + 1) / (2 * n as i32), row.center().y);
    view.gesture(&Gesture::Down(p), state, empty, &t);
    view.gesture(&Gesture::Tap(p), state, empty, &t)
}
#[test]
fn restyling_a_highlight_swaps_its_record_quietly_and_resolves_again() {
    let mut state = ready(&["first", "second"]);
    let mut sent = vec![];
    assert_eq!(state.set_style_with(1, Style::Underline, Color::Blue, 1, &mut |c| sent.push(c)), Ok(true));
    let restyled = state.collection.records[1].clone();
    assert_ne!(restyled.id, "second", "record files are immutable");
    assert_eq!(
        (restyled.style, restyled.color, restyled.quotation.as_str()),
        (Style::Underline, Color::Blue, "Quote second")
    );
    assert_eq!(state.collection.manifest.records, ["first", restyled.id.as_str()]);
    assert!(state.pending && state.quiet, "saved without a message");
    assert!(matches!(sent.pop(), Some(Command::Resolve { preview: false, .. })), "pages paint it again");
    assert_eq!(
        state.set_style_with(0, Style::Strikethrough, Color::Yellow, 1, &mut |c| sent.push(c)),
        Err(not_ready(L10n::default()))
    );
    state.pending = false;
    assert_eq!(state.set_style_with(1, Style::Underline, Color::Blue, 1, &mut |c| sent.push(c)), Ok(false));
    state.collection.records[0].kind = Kind::Bookmark;
    assert!(state.set_style_with(0, Style::Underline, Color::Blue, 1, &mut |c| sent.push(c)).is_err());
    assert!(sent.is_empty() && !state.pending);
}
#[test]
fn the_details_sheet_picks_a_style_and_on_colour_screens_a_colour_but_not_for_bookmarks() {
    use crate::gfx::{Canvas, ColorMode, IconRenderer, TextRenderer};
    let state = with_bookmarks();
    let (mut text, mut icons) = (TextRenderer::new(), IconRenderer::default());
    let empty_map = PageMap::default();
    let empty =
        PageNumbering { map: &empty_map, mode: PageNumbers::Screen, hidden: crate::reader::hidden::Hidden::none() };
    for (w, h, dpi, color) in [
        (600, 800, 167, false),
        (800, 600, 167, false),
        (1072, 1448, 300, false),
        (1264, 1680, 300, true),
        (1680, 1264, 300, true),
    ] {
        let t = Theme::for_dpi(dpi);
        let mut view = View::new(&t, Rect::new(0, 0, w, h), &state, empty, None, None, &[], color, L10n::default());
        assert_eq!(view.colors.is_some(), color, "{w}x{h}: a colour row only on colour screens");
        let rows_top = view.colors.as_ref().unwrap_or(&view.styles).rect().y;
        assert!(view.highlight_body.bottom() < rows_top, "{w}x{h}");
        assert!(view.styles.rect().bottom() < view.edit_note.rect().y, "{w}x{h}");
        assert!(view.highlight_body.h >= 3 * t.body.line_height() as i32, "{w}x{h}: room for the passage");
        let mode = if color { ColorMode::Color32 } else { ColorMode::Gray8 };
        // Highlight 0 draws its rows; bookmark 1 none: the page is the same
        // with the rows placed nowhere.
        let mut drawn = |view: &mut View, detail| {
            view.detail(detail);
            let mut canvas = Canvas::with_mode(w as u32, h as u32, mode);
            view.draw(&mut DrawCx::english(&mut canvas, &mut text, &mut icons, &t, &mut Vec::new()), &state, empty);
            canvas.raw().to_vec()
        };
        let (highlight, bookmark) = (drawn(&mut view, 0), drawn(&mut view, 1));
        for row in [Some(&mut view.styles), view.colors.as_mut()].into_iter().flatten() {
            row.place(Rect::default());
        }
        assert_ne!(drawn(&mut view, 0), highlight, "{w}x{h}: a highlight's rows");
        assert!(drawn(&mut view, 1) == bookmark, "{w}x{h}: a bookmark has no rows");
    }
    let t = Theme::for_dpi(300);
    let mut view = View::new(&t, Rect::new(0, 0, 1264, 1680), &state, empty, None, None, &[], true, L10n::default());
    view.detail(0);
    let (styles, colors) = (view.styles.rect(), view.colors.as_ref().unwrap().rect());
    assert!(tap_segment(&mut view, styles, 0, 3, &state).is_none(), "the current style");
    assert!(matches!(
        tap_segment(&mut view, styles, 1, 3, &state),
        Some(Event::Style(0, Style::Underline, Color::Yellow))
    ));
    assert!(matches!(
        tap_segment(&mut view, colors, 2, 5, &state),
        Some(Event::Style(0, Style::Highlight, Color::Blue))
    ));
    let mut saving = with_bookmarks();
    saving.pending = true;
    assert!(tap_segment(&mut view, styles, 1, 3, &saving).is_none(), "nothing saves while saving");
    view.detail(1);
    assert!(tap_segment(&mut view, styles, 1, 3, &state).is_none(), "a bookmark has no style");
    assert!(tap_segment(&mut view, colors, 2, 5, &state).is_none());
    assert!(view.detail_body(Kind::Bookmark).h > view.detail_body(Kind::Highlight).h, "its text uses the room");
}
#[test]
fn colour_chips_list_one_colours_highlights_in_reading_order() {
    let mut state = with_bookmarks();
    let mut h2 = entry("h2", None);
    (h2.style, h2.color) = (Style::Underline, Color::Blue);
    state.collection.add(h2);
    state.collection.records[2].color = Color::Blue;
    state.resolved.insert(0, Resolved { index: 5, page: Some(1), last: 1 });
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1264, 1680);
    let empty_map = PageMap::default();
    let empty =
        PageNumbering { map: &empty_map, mode: PageNumbers::Screen, hidden: crate::reader::hidden::Hidden::none() };
    let l10n = L10n::default();
    let gray = View::new(&t, screen, &state, empty, None, None, &[], false, l10n);
    assert!(gray.chips.is_none() && gray.colors.is_none(), "gray screens pick and filter no colour");
    assert!(gray.list.rows.iter().all(|r| r.swatch.is_none()));
    let mut view = View::new(&t, screen, &state, empty, None, None, &[], true, l10n);
    let chips = view.chips.as_ref().unwrap().rect();
    assert!(view.filter.rect().bottom() < chips.y && chips.bottom() < view.list_rect.y);
    assert_eq!(view.list.rows[0].icon, Some(Icon::Underline));
    assert_eq!(view.list.rows[0].swatch, Some(Color::Blue.tint()));
    assert_eq!(view.list.rows[2].swatch, None, "bookmarks have no colour");
    let blue = 2;
    tap_segment(&mut view, chips, blue, 5, &state);
    assert_eq!((view.ids.clone(), view.filter.selected), (vec![5, 2], 1), "reading order; Highlights picked");
    tap_segment(&mut view, chips, blue, 5, &state);
    assert_eq!((view.ids.clone(), view.chip), (vec![5, 0, 2], None), "a second tap clears it");
    tap_segment(&mut view, chips, 0, 5, &state);
    assert_eq!(view.ids, vec![0]);
    let filter = view.filter.rect();
    tap_segment(&mut view, filter, 2, 3, &state);
    assert_eq!((view.ids.clone(), view.chip), (vec![1, 3, 4], None), "Bookmarks clears the chip");
    let subset = View::new(&t, screen, &state, empty, Some(vec![2]), None, &[], true, l10n);
    assert_eq!(subset.list_rect.y, subset.body.y, "a tapped overlap has no filter or chips");
}
#[test]
fn removing_a_bookmark_from_the_list_keeps_the_resolution_and_a_highlight_starts_one() {
    let mut state = with_bookmarks();
    let mut sent = vec![];
    let revision = state.revision;
    assert!(state.remove_with(1, 1, &mut |c| sent.push(c)));
    assert!(sent.is_empty() && state.pending && state.revision == revision, "no new resolution");
    assert_eq!(state.collection.manifest.records, ["h0", "h1", "b1", "b2"]);
    assert_eq!(state.ordered(), vec![0, 2, 3, 1]);
    assert_eq!(state.pages(), vec![Some(2), Some(6), Some(6), Some(6)]);
    state.pending = false;
    assert!(state.remove_with(0, 1, &mut |c| sent.push(c)));
    assert!(matches!(sent.pop(), Some(Command::Resolve { .. })), "a highlight is painted: resolve again");
    assert!(state.pages().iter().all(Option::is_none), "pages are unknown while locating");
    assert!(!state.can_export(), "an export would lose them");
    // While locating, a bookmark's removal resolves again too: the
    // running batch's indices no longer match.
    state.pending = false;
    assert!(state.remove_with(1, 1, &mut |c| sent.push(c)));
    assert!(matches!(sent.pop(), Some(Command::Resolve { .. })));
    assert!(!state.remove_with(9, 1, &mut |c| sent.push(c)));
}
#[test]
fn full_list_opened_while_loading_populates_when_loaded_while_subset_stays_narrow() {
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1072, 1448);
    let mut state = State::default();
    let empty_map = PageMap::default();
    let empty =
        PageNumbering { map: &empty_map, mode: PageNumbers::Screen, hidden: crate::reader::hidden::Hidden::none() };
    let l10n = L10n::default();
    let mut full = View::new(&t, screen, &state, empty, None, None, &[], false, l10n);
    assert!(full.ids.is_empty(), "empty while loading");

    let mut loaded = Collection::default();
    loaded.add(entry("first", None));
    loaded.add(entry("second", None));
    let mut send = |_: Command| {};
    state.apply(worker::Reply::Loaded(Ok((loaded, "fp".into()))), 1, &mut send);
    full.refresh_keep(&state, empty);
    assert_eq!(full.ids, vec![0, 1], "full list populates once the collection loads");
    assert_eq!(full.list.rows.len(), 2);

    let mut subset = View::new(&t, screen, &state, empty, Some(vec![1]), None, &[], false, l10n);
    subset.refresh_keep(&state, empty);
    assert_eq!(subset.ids, vec![1], "overlap subset stays narrowed across refreshes");
}
