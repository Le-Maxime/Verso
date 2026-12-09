//! What a lookup publishes and when: first definitions, final counts,
//! preparation, forgetting dictionaries and stale replies.

use super::*;

/// Capture every publication synchronously, without racing mailbox replacement.
fn publications(f: &Fixture, delay: impl Fn(&Mailbox) -> bool) -> Vec<Reply> {
    use std::cell::Cell;
    let holder: Arc<Mutex<Option<std::sync::Weak<Mailbox>>>> = Arc::new(Mutex::new(None));
    let results = Arc::new(Mutex::new(Vec::new()));
    let captured = results.clone();
    let weak = holder.clone();
    let mailbox = Arc::new(Mailbox {
        result: Mutex::new(None),
        ready: Condvar::new(),
        session: Mutex::new(None),
        latest: AtomicU64::new(1),
        waker: Waker::new(move || {
            let mailbox = weak.lock().unwrap().as_ref().unwrap().upgrade().unwrap();
            captured.lock().unwrap().push(mailbox.result.lock().unwrap().as_ref().unwrap().clone());
        }),
    });
    *holder.lock().unwrap() = Some(Arc::downgrade(&mailbox));
    let request = Request { id: 1, mailbox: mailbox.clone(), revision: 0 };
    let delayed = Cell::new(false);
    let current = || {
        if !delayed.get() && delay(&mailbox) {
            delayed.set(true);
            std::thread::sleep(Duration::from_millis(170));
        }
        true
    };
    inner(f).lookup_session(&request, "boxes", "", None, &current);
    results.lock().unwrap().clone()
}

#[test]
fn fast_search_publishes_first_definition_then_final_count() {
    let f = Fixture::new();
    install(&f.join("dictionaries/a.ifo"), "A", "box");
    install(&f.join("dictionaries/b.ifo"), "B", "boxes");
    let fast = publications(&f, |_| false);
    assert_eq!(fast.len(), 2);
    assert!(!fast[0].complete && fast[0].matches.len() == 1);
    assert!(matches!(fast[0].state, Some(State::Definition { .. })));
    assert!(fast[1].complete && fast[1].matches.len() == 2);
    let delayed = publications(&f, |m| m.session.lock().unwrap().as_ref().is_some_and(|s| s.matches.len() == 1));
    assert_eq!(delayed.len(), 2);
    assert!(!delayed[0].complete);
    assert_eq!(delayed[0].matches.len(), 1);
    assert!(matches!(delayed[0].state, Some(State::Definition { .. })));
    assert!(delayed[1].complete);
    assert_eq!(delayed[1].matches.len(), 2);
    assert_eq!(delayed[0].state, delayed[1].state);
    assert_eq!(delayed[0].selected, delayed[1].selected);
}

#[test]
fn first_index_build_reports_preparation_and_cancellation_cleans_its_temporary_files() {
    let f = Fixture::new();
    install(&f.join("dictionaries/a.ifo"), "A", "boxes");
    let reply = f.catalog();
    assert_eq!(reply.unprepared, ["a.ifo"]);
    let cache = f.store.dictionary_cache();
    let preparing = publications(&f, |_| {
        fs::read_dir(&cache)
            .is_ok_and(|mut files| files.any(|e| e.unwrap().path().extension().is_some_and(|x| x == "tmp")))
    });
    assert_eq!(preparing.len(), 3);
    assert_eq!(preparing[0].preparing.as_deref(), Some("a.ifo"));
    assert!(!preparing[0].complete);
    assert!(!preparing[1].complete && matches!(preparing[1].state, Some(State::Definition { .. })));
    assert!(preparing[2].complete && preparing[2].preparing.is_none());
    assert!(preparing[2].unprepared.is_empty());
    assert!(fs::read_dir(cache).unwrap().all(|e| e.unwrap().path().extension().unwrap() == "index"));
}

#[test]
fn forgetting_a_missing_dictionary_removes_all_sets_but_never_a_present_dictionary() {
    let f = Fixture::new();
    install(&f.join("dictionaries/a.ifo"), "A", "word");
    f.catalog();
    set(&f.worker, "english", "en", "a.ifo");
    let reply = wait_client(&f.worker, f.worker.edit(Edit::Forget { set: DEFAULT.into(), dictionary: "a.ifo".into() }));
    assert!(reply.change_error.is_some());
    fs::remove_file(f.join("dictionaries/a.ifo")).unwrap();
    f.reply(f.worker.catalog(true));
    let reply = edit(&f.worker, Edit::Forget { set: DEFAULT.into(), dictionary: "a.ifo".into() });
    assert!(reply.sets.iter().all(|s| s.dictionaries.is_empty()));
    f.worker.flush().unwrap();
    let saved = read_preferences(&f.store.dictionary_preferences()).unwrap().0;
    assert!(saved.sets.iter().all(|s| s.dictionaries.is_empty()));
}

#[test]
fn delayed_search_republishes_when_its_first_definition_arrives() {
    let f = Fixture::new();
    install(&f.join("dictionaries/a.ifo"), "A", "absent");
    install(&f.join("dictionaries/b.ifo"), "B", "boxes");
    install(&f.join("dictionaries/c.ifo"), "C", "absent");
    f.lookup("boxes"); // Build the indexes, so preparation adds no publications.
    let published = publications(&f, |_| true);
    assert_eq!(published.len(), 3, "searching, first definition, final count");
    assert!(published[0].matches.is_empty() && published[0].selected.is_none());
    assert!(!published[1].complete);
    assert_eq!(published[1].selected.as_deref(), Some("b.ifo"));
    assert!(matches!(published[1].state, Some(State::Definition { .. })));
    assert!(published[2].complete && published[2].selected == published[1].selected);
}

#[test]
fn a_readable_search_clears_an_earlier_read_error() {
    let f = Fixture::new();
    let idx = f.join("dictionaries/a.idx");
    install(&f.join("dictionaries/a.ifo"), "A", "word");
    f.catalog();
    // A passing failure, for example while USB storage is away.
    fs::rename(&idx, f.join("away")).unwrap();
    assert!(f.lookup("word").dictionaries[0].error.is_some());
    fs::rename(f.join("away"), &idx).unwrap();
    let reply = f.lookup("other");
    assert_eq!(reply.state, Some(State::NoResult));
    assert!(reply.dictionaries[0].error.is_none(), "a successful miss clears the error");
}

#[test]
fn lookups_skip_catalog_only_checks() {
    let f = Fixture::new();
    install(&f.join("dictionaries/a.ifo"), "A", "word");
    let reply = f.lookup("word");
    assert!(reply.unprepared.is_empty() && reply.missing.is_empty());
    fs::remove_file(f.join("dictionaries/a.ifo")).unwrap();
    let reply = wait_client(&f.worker, f.worker.catalog(true));
    assert_eq!(reply.missing, ["a.ifo"]);
}

#[test]
fn catalog_edits_skip_the_preparation_check_for_open_indexes() {
    let f = Fixture::new();
    install(&f.join("dictionaries/a.ifo"), "A", "word");
    install(&f.join("dictionaries/b.ifo"), "B", "word");
    f.catalog();
    edit(&f.worker, Edit::Disabled { set: DEFAULT.into(), dictionary: "b.ifo".into(), disabled: true });
    // Builds and opens only a.ifo's index; b.ifo's is built by hand.
    f.lookup("word");
    crate::dictionary::Backend::open(&f.join("dictionaries/b.ifo"), &f.store.dictionary_cache(), &|| true).unwrap();
    // Without its cache file a.ifo would count as unprepared if it were checked.
    for cache in fs::read_dir(f.store.dictionary_cache()).unwrap() {
        fs::remove_file(cache.unwrap().path()).unwrap();
    }
    let reply = edit(&f.worker, Edit::Disabled { set: DEFAULT.into(), dictionary: "b.ifo".into(), disabled: false });
    assert_eq!(reply.unprepared, ["b.ifo"]);
}

#[test]
fn forget_survives_its_screen_closing_during_discovery() {
    let f = Fixture::new();
    install(&f.join("dictionaries/a.ifo"), "A", "word");
    f.catalog();
    fs::remove_file(f.join("dictionaries/a.ifo")).unwrap();
    // Folder changes force discovery before the edit; the client then moves on.
    f.store.save_dictionary_folders(&[f.join("ext")]).unwrap();
    f.worker.edit(Edit::Forget { set: DEFAULT.into(), dictionary: "a.ifo".into() });
    f.worker.cancel();
    f.worker.flush().unwrap();
    let saved = read_preferences(&f.store.dictionary_preferences()).unwrap().0;
    assert!(saved.sets.iter().all(|s| s.dictionaries.is_empty()));
}

#[test]
fn preparation_starting_and_ending_after_the_first_publication_is_shown() {
    let f = Fixture::new();
    install(&f.join("dictionaries/a.ifo"), "A", "absent");
    install(&f.join("dictionaries/c.ifo"), "C", "absent");
    f.lookup("boxes");
    // Only b needs its first index build, after the first publication.
    install(&f.join("dictionaries/b.ifo"), "B", "absent");
    f.catalog();
    let published = publications(&f, |_| true);
    let preparing: Vec<_> = published.iter().map(|r| (r.preparing.as_deref(), r.complete)).collect();
    assert_eq!(preparing, [(None, false), (Some("b.ifo"), false), (None, false), (None, true)]);
}

#[test]
fn first_draw_wait_skips_a_stale_reply() {
    let f = Fixture::new();
    let stale = inner(&f).reply(1, None, None);
    let current = Reply { id: 2, ..stale.clone() };
    f.worker.mailbox.latest.store(2, Ordering::Relaxed);
    f.worker.result_for_test(stale);
    let mailbox = f.worker.mailbox.clone();
    let publisher = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(20));
        *mailbox.result.lock().unwrap() = Some(current);
        mailbox.ready.notify_one();
    });
    let reply = f.worker.receive_wait(Duration::from_secs(5));
    publisher.join().unwrap();
    assert_eq!(reply.map(|r| r.id), Some(2));
}
