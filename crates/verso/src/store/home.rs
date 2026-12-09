//! Derived Home writes follow authoritative book writes and serialize with
//! background rebuild persistence. Rebuilds read records outside the write lock
//! and retry if a concurrent write could make those reads stale. No reading
//! position is ever copied out of this cache. The opened order for folder
//! previews (`opened.json`) follows the same rules.
use super::{BookState, BookStateIds, Store, atomic_bytes, read};
use crate::library::{
    Book, LibraryIndex,
    home::{Entry, Summary},
    previews::Opened,
};
use anyhow::{Result, ensure};
use std::sync::Mutex;

// There is one app process and one ordered position writer. This also covers
// independent Store handles for the same root and prevents .tmp-file collisions.
// The value changes on every cache mutation, under the lock, so a rebuild can
// detect writes that landed while it read records without holding the lock.
static SUMMARY_WRITE: Mutex<u64> = Mutex::new(0);
const MAX_BYTES: u64 = 64 * 1024;
/// 1,000 entries of the longest generated ids take about 70 KiB.
const MAX_OPENED_BYTES: u64 = 256 * 1024;

#[cfg(test)]
thread_local! {
    static OPENED_WRITES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl Store {
    /// Only reads the small summary file. Does not load the index, per-book
    /// records, source EPUBs, covers or collection hierarchy.
    pub fn home_summary(&self) -> Option<Summary> {
        let path = self.root.join("home.json");
        if std::fs::metadata(&path).ok()?.len() > MAX_BYTES {
            return None;
        }
        read::<Summary>(&path).filter(Summary::valid)
    }

    /// Stage display metadata without changing recency. Failed opens therefore
    /// never enter Home. The first successful presented-position save adds it.
    pub fn select_home_book(&self, book: &Book) {
        self.selected_home.lock().unwrap().replace(book.clone());
    }

    /// The book staged by an opening reader, before its first position save.
    pub(crate) fn selected_home_book(&self) -> Option<Book> {
        self.selected_home.lock().unwrap().clone()
    }

    /// Only reads the small opened-order file; None when missing or invalid.
    pub fn opened(&self) -> Option<Opened> {
        let path = self.root.join("opened.json");
        if std::fs::metadata(&path).ok()?.len() > MAX_OPENED_BYTES {
            return None;
        }
        read::<Opened>(&path).filter(Opened::valid)
    }

    /// Library-worker operation, including migration of older installations.
    /// Reads existing records but never modifies any of them. The same reads
    /// rebuild the opened order; returns whether that file changed.
    /// Stops between records when `cancelled` returns true (shutdown). A
    /// cancelled rebuild removes the derived caches so the next launch
    /// rebuilds them from authoritative state.
    pub fn rebuild_home_summary_until(
        &self,
        index: &LibraryIndex,
        counts: (usize, usize, usize),
        roots: &[std::path::PathBuf],
        text_files: crate::library::format::TextFiles,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(Summary, bool)> {
        self.rebuild_home_summary_with_ids(index, counts, roots, text_files, None, cancelled)
    }

    fn rebuild_home_summary_with_ids(
        &self,
        index: &LibraryIndex,
        counts: (usize, usize, usize),
        roots: &[std::path::PathBuf],
        text_files: crate::library::format::TextFiles,
        saved: Option<BookStateIds>,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(Summary, bool)> {
        let started = std::time::Instant::now();
        loop {
            // A save writes its authoritative record before taking this lock. If
            // its cache update has landed, the revision change makes us retry. If
            // it is still waiting, we persist first and its update lands after us.
            let revision = *SUMMARY_WRITE.lock().unwrap();
            // Refresh the listing on a retry: a concurrent first save may have
            // created a record that the previous pass did not know to read.
            let saved = saved.clone().unwrap_or_else(|| self.saved_book_ids());
            let stopped = std::cell::Cell::new(false);
            let mut opened = Vec::new();
            let mut summary = Summary::select(index.books.iter().map_while(|book| {
                stopped.set(cancelled());
                (!stopped.get()).then(|| {
                    let state = saved.book(self, &book.id);
                    opened.push((book.id.clone(), state.last_opened));
                    Entry::new(book, &state)
                })
            }));
            if stopped.get() || cancelled() {
                let mut guard = SUMMARY_WRITE.lock().unwrap();
                *guard += 1;
                self.invalidate_home_locked();
                anyhow::bail!("Home rebuild cancelled");
            }
            summary.complete = true;
            summary.set_library_counts(counts);
            summary.library_scope = Some(crate::library::home::LibraryScope::new(roots, text_files));
            let mut guard = SUMMARY_WRITE.lock().unwrap();
            if *guard != revision {
                continue;
            }
            if let Err(error) = self.persist_home(&summary, self.home_summary().as_ref()) {
                *guard += 1;
                self.invalidate_home_locked();
                return Err(error);
            }
            let mut opened = Opened::select(opened);
            opened.complete = true;
            let opened_changed = self.persist_opened(&opened);
            *guard += 1;
            log::info!(
                "startup stage: Home rebuild books={} opened={} elapsed_us={}",
                index.books.len(),
                opened.books.len(),
                started.elapsed().as_micros()
            );
            return Ok((summary, opened_changed));
        }
    }

    fn invalidate_home_locked(&self) {
        let _ = std::fs::remove_file(self.root.join("home.json"));
        let _ = std::fs::remove_file(self.root.join("opened.json"));
        *self.opened_leader.lock().unwrap() = None;
    }
    #[cfg(test)]
    pub fn rebuild_home_summary(&self, index: &LibraryIndex) -> Result<Summary> {
        let roots = self.library_folders();
        let text_files = self.settings().text_files();
        let counts = crate::library::collections::Collections::from_index(index, &roots).top_level_counts(&roots);
        self.rebuild_home_summary_until(index, counts, &roots, text_files, &|| false).map(|(summary, _)| summary)
    }

    /// Confirmed cover/metadata changes need only update the bounded selection.
    /// Availability/identity changes use a full background rebuild instead.
    pub fn refresh_home_metadata(&self, index: &LibraryIndex) -> Result<Option<Summary>> {
        let mut guard = SUMMARY_WRITE.lock().unwrap();
        *guard += 1;
        let Some(original) = self.home_summary() else { return Ok(None) };
        if !original.complete {
            return Ok(None);
        }
        let mut summary = original.clone();
        for entry in &mut summary.books {
            if let Some(book) = index.books.iter().find(|book| book.id == entry.book.id) {
                let status = entry.status.clone();
                *entry = Entry::new(book, &BookState::default());
                entry.status = status;
            }
        }
        self.persist_home(&summary, Some(&original))?;
        Ok(Some(summary))
    }

    fn persist_home(&self, summary: &Summary, existing: Option<&Summary>) -> Result<()> {
        if existing == Some(summary) {
            return Ok(());
        }
        let bytes = serde_json::to_vec(summary)?;
        ensure!(bytes.len() as u64 <= MAX_BYTES, "Home summary exceeds display-cache limit");
        atomic_bytes(&self.root.join("home.json"), &bytes)
    }

    /// Returns whether the file changed.
    fn persist_opened(&self, opened: &Opened) -> bool {
        if self.opened().as_ref() == Some(opened) {
            *self.opened_leader.lock().unwrap() = opened.leader().map(str::to_owned);
            return false;
        }
        self.write_opened(opened);
        true
    }
    /// A failed write removes the file, so the next launch rebuilds it;
    /// previews fall back to title order meanwhile.
    fn write_opened(&self, opened: &Opened) {
        #[cfg(test)]
        OPENED_WRITES.with(|n| n.set(n.get() + 1));
        let path = self.root.join("opened.json");
        let result = serde_json::to_vec(opened).map_err(anyhow::Error::from).and_then(|bytes| {
            ensure!(bytes.len() as u64 <= MAX_OPENED_BYTES, "opened order exceeds display-cache limit");
            super::atomic_bytes(&path, &bytes)
        });
        let mut leader = self.opened_leader.lock().unwrap();
        *leader = match result {
            Ok(()) => opened.leader().map(str::to_owned),
            Err(error) => {
                log::warn!("writing opened order: {error:#}");
                let _ = std::fs::remove_file(&path);
                None
            }
        };
    }

    /// Moves books that were just read into the opened order, reading and
    /// writing `opened.json` at most once per batch. Saves of the book already
    /// in front, page turns, read no file.
    fn update_opened_after_saves<'a>(&self, saved: impl IntoIterator<Item = (&'a str, &'a BookState)>) {
        let mut opened: Option<Opened> = None;
        let mut changed = false;
        let leader = self.opened_leader.lock().unwrap().clone();
        for (id, state) in saved {
            if state.last_opened == 0 {
                continue;
            }
            if opened.is_none() && leader.as_deref() == Some(id) {
                continue;
            }
            let opened = opened.get_or_insert_with(|| self.opened().unwrap_or_default());
            if opened.record(id, state.last_opened) {
                changed = true;
            }
        }
        if let Some(opened) = opened {
            if changed {
                self.write_opened(&opened);
            } else {
                *self.opened_leader.lock().unwrap() = opened.leader().map(str::to_owned);
            }
        }
    }

    pub(super) fn update_home_after_save(&self, id: &str, state: &BookState) -> Result<()> {
        let mut guard = SUMMARY_WRITE.lock().unwrap();
        *guard += 1;
        self.update_opened_after_saves([(id, state)]);
        let selected = self.selected_home.lock().unwrap();
        self.update_home_locked([(id, state)], selected.as_ref().filter(|book| book.id == id))
    }

    /// Many books' saved states (marking a folder finished): the entries of
    /// those Home shows, in one write.
    pub(super) fn update_shown_after_saves(&self, saved: &[(String, BookState)]) -> Result<()> {
        if saved.is_empty() {
            return Ok(());
        }
        let mut guard = SUMMARY_WRITE.lock().unwrap();
        *guard += 1;
        self.update_opened_after_saves(saved.iter().map(|(id, state)| (id.as_str(), state)));
        self.update_home_locked(saved.iter().map(|(id, state)| (id.as_str(), state)), None)
    }

    /// Replaces the entries of the books saved that Home shows, or adds
    /// `staged`, the book opened, when it is among them.
    fn update_home_locked<'a>(
        &self,
        saved: impl IntoIterator<Item = (&'a str, &'a BookState)>,
        staged: Option<&Book>,
    ) -> Result<()> {
        let existing = self.home_summary();
        let (complete, counts, scope, mut books) = match &existing {
            Some(summary) => (
                summary.complete,
                (summary.library_root_count, summary.library_folders, summary.library_books),
                summary.library_scope.clone(),
                summary.books.clone(),
            ),
            None => (false, (0, 0, 0), None, Vec::new()),
        };
        let mut changed = false;
        for (id, state) in saved {
            let source = staged
                .filter(|book| book.id == id)
                .or_else(|| books.iter().find(|entry| entry.book.id == id).map(|entry| &entry.book));
            let Some(book) = source else { continue };
            let entry = Entry::new(book, state);
            books.retain(|entry| entry.book.id != id);
            books.push(entry);
            changed = true;
        }
        if !changed {
            return Ok(());
        }
        let mut summary = Summary::select(books);
        summary.complete = complete;
        summary.set_library_counts(counts);
        // The counts stay those of this scope; without it Home couldn't tell
        // they are stale after a folder or text-file change.
        summary.library_scope = scope;
        let result = self.persist_home(&summary, existing.as_ref());
        if result.is_err() {
            let _ = std::fs::remove_file(self.root.join("home.json"));
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::super::atomic;
    use super::*;
    use crate::{document::Position, library::selection_tests::book};

    #[test]
    fn cheap_cache_survives_missing_index_and_uses_authoritative_state_on_rebuild() -> Result<()> {
        let root = std::env::temp_dir().join(format!("verso-home-cache-{}", std::process::id()));
        let store = Store::at(root.clone());
        let book = book(7);
        let state = BookState {
            position: Position("exact anchor".into()),
            progress: 4321,
            last_opened: 9,
            ..Default::default()
        };
        store.save_book(&book.id, &state)?;
        assert!(store.home_summary().is_none());
        let index = LibraryIndex { books: vec![book.clone()], ..Default::default() };
        store.rebuild_home_summary(&index)?;
        std::fs::write(root.join("library.json"), b"broken index")?;
        let summary = store.home_summary().unwrap();
        assert_eq!(summary.resume().unwrap().status.progress, 4321);
        assert_eq!(store.book(&book.id).position, state.position);
        std::fs::write(root.join("home.json"), b"{broken")?;
        assert!(store.home_summary().is_none());
        store.rebuild_home_summary(&index)?;
        let mut old = store.home_summary().unwrap();
        old.version += 1;
        atomic(&root.join("home.json"), &old)?;
        assert!(store.home_summary().is_none());
        store.rebuild_home_summary(&index)?;
        assert_eq!(store.book(&book.id).position, state.position);
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn opened_order_follows_saves_skips_page_turns_and_recovers_from_bad_files() -> Result<()> {
        let root = std::env::temp_dir().join(format!("verso-opened-{}", std::process::id()));
        let store = Store::at(root.clone());
        let index = LibraryIndex { books: (0..3).map(book).collect(), ..Default::default() };
        let opened_at = |at| BookState { position: Position("anchor".into()), last_opened: at, ..Default::default() };
        let order = |store: &Store| store.opened().map(|o| o.books.into_iter().map(|(id, _)| id).collect::<Vec<_>>());
        assert!(store.opened().is_none());
        store.save_book("1", &opened_at(5))?;
        store.save_book("2", &opened_at(9))?;
        assert_eq!(order(&store), Some(vec!["2".into(), "1".into()]));
        assert!(!store.opened().unwrap().complete, "saves seed a partial order");
        // Saves of the leading book (page turns) neither read nor write it.
        std::fs::remove_file(root.join("opened.json"))?;
        store.save_book("2", &opened_at(10))?;
        assert!(store.opened().is_none());
        // A broken file reads as missing; the rebuild uses every state.
        std::fs::write(root.join("opened.json"), b"{broken")?;
        assert!(store.opened().is_none());
        store.rebuild_home_summary(&index)?;
        assert_eq!(order(&store), Some(vec!["2".into(), "1".into()]));
        assert!(store.opened().unwrap().complete);
        assert_eq!(store.opened().unwrap().books[0].1, 10);
        // Marking a book finished keeps its place.
        store.save_book("1", &BookState { finished: true, ..opened_at(5) })?;
        assert_eq!(order(&store), Some(vec!["2".into(), "1".into()]));
        // A failed write drops only the derived file, never the reading state.
        std::fs::create_dir(root.join("opened.json.tmp"))?;
        store.save_book("0", &opened_at(20))?;
        assert_eq!(store.book("0").last_opened, 20);
        assert!(store.opened().is_none());
        std::fs::remove_dir(root.join("opened.json.tmp"))?;
        store.rebuild_home_summary(&index)?;
        assert_eq!(order(&store), Some(vec!["0".into(), "2".into(), "1".into()]));
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn failed_open_does_not_enter_history_and_cache_failure_never_loses_saved_position() -> Result<()> {
        let root = std::env::temp_dir().join(format!("verso-home-save-{}", std::process::id()));
        let store = Store::at(root.clone());
        let book = book(3);
        store.select_home_book(&book);
        assert!(store.home_summary().is_none(), "staging an open must not change recency");
        let state = BookState {
            position: Position("saved first page".into()),
            progress: 1200,
            last_opened: 44,
            ..Default::default()
        };
        store.save_book(&book.id, &state)?;
        assert_eq!(store.home_summary().unwrap().resume().unwrap().book.id, book.id);
        assert!(!store.home_summary().unwrap().complete);
        std::fs::create_dir(root.join("home.json.tmp"))?;
        let mut next = state.clone();
        next.position = Position("newer page".into());
        next.progress = 1300;
        store.save_book(&book.id, &next)?;
        assert_eq!(store.book(&book.id).position, next.position);
        assert!(store.home_summary().is_none(), "failed cache write invalidates only the derived summary");
        std::fs::remove_dir(root.join("home.json.tmp"))?;
        store.rebuild_home_summary(&LibraryIndex { books: vec![book], ..Default::default() })?;
        assert_eq!(store.home_summary().unwrap().resume().unwrap().status.progress, 1300);
        assert!(store.home_summary().unwrap().complete);
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn marking_books_finished_syncs_their_states_once_and_updates_those_home_shows() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = Store::at(dir.path().to_path_buf());
        let index = LibraryIndex { books: (0..3).map(book).collect(), ..Default::default() };
        let ids: Vec<String> = index.books.iter().map(|b| b.id.clone()).collect();
        for (at, id) in ids.iter().enumerate() {
            let state =
                BookState { position: Position("anchor".into()), last_opened: at as u64 + 1, ..Default::default() };
            store.save_book(id, &state)?;
        }
        store.rebuild_home_summary(&index)?;
        let before = crate::store::batch_sync_count();
        let (changed, error) = store.set_finished(&ids, true, &|_| None);
        assert_eq!((changed.len(), error.is_none()), (3, true));
        assert_eq!(crate::store::batch_sync_count(), before + 1, "one data sync for the three");
        assert!(ids.iter().all(|id| store.book(id).finished));
        let summary = store.home_summary().unwrap();
        assert_eq!(summary.books.len(), 3);
        assert!(summary.books.iter().all(|e| e.status.finished));
        Ok(())
    }

    #[test]
    fn status_rebuild_promotes_older_resume_and_position_barrier_includes_summary() -> Result<()> {
        let root = std::env::temp_dir().join(format!("verso-home-order-{}", std::process::id()));
        let store = Store::at(root.clone());
        let index = LibraryIndex { books: (0..12).map(book).collect(), ..Default::default() };
        for book in &index.books {
            store.save_book(
                &book.id,
                &BookState {
                    position: Position("anchor".into()),
                    last_opened: book.id.parse::<u64>()? + 1,
                    finished: book.id != "0" && book.id != "1",
                    ..Default::default()
                },
            )?;
        }
        store.rebuild_home_summary(&index)?;
        assert_eq!(store.home_summary().unwrap().resume().unwrap().book.id, "1");
        let mut state = store.book("1");
        state.hidden_from_continue = true;
        store.save_book("1", &state)?;
        store.rebuild_home_summary(&index)?;
        assert_eq!(store.home_summary().unwrap().resume().unwrap().book.id, "0");
        store.select_home_book(&index.books[11]);
        let writer =
            crate::store::position::Writer::new(store.clone(), "11".into(), crate::platform::Waker::new(|| {}));
        writer.save(crate::store::position::Presented {
            position: Position("latest exact anchor".into()),
            page: 7,
            progress: 3456,
            raw_progress: None,
            hidden_sections: None,
            speed: None,
            at: 99,
        })?;
        writer.flush()?;
        // Opening a finished book keeps it finished and out of Home (Continue and Recent).
        let summary = store.home_summary().unwrap();
        assert_eq!(summary.resume().unwrap().book.id, "0");
        assert!(!summary.recents(4).iter().any(|e| e.book.id == "11"));
        assert_eq!(store.book("11").position.0, "latest exact anchor");
        // Re-reading brings it back with its real progress.
        let mut state = store.book("11");
        state.rereading = true;
        store.save_book("11", &state)?;
        let summary = store.home_summary().unwrap();
        assert_eq!(summary.resume().unwrap().book.id, "11");
        assert_eq!(summary.resume().unwrap().status.progress, 3456);
        // Mark finished ends the re-read; Mark unfinished brings it back. Each
        // status change is followed by the background reselection.
        let resume_after = |finished| -> Result<String> {
            let (changed, error) = store.set_finished(&["11".into()], finished, &|_| None);
            assert!(error.is_none() && changed.len() == 1);
            store.rebuild_home_summary(&index)?;
            Ok(store.home_summary().unwrap().resume().unwrap().book.id.clone())
        };
        assert_eq!(resume_after(true)?, "0");
        assert!(!store.book("11").rereading);
        assert_eq!(resume_after(false)?, "11");
        assert_eq!(resume_after(true)?, "0");
        drop(writer);
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn rebuild_reads_do_not_block_or_overwrite_a_concurrent_save() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = Store::at(dir.path().to_path_buf());
        let index = LibraryIndex { books: (0..2).map(book).collect(), ..Default::default() };
        store.save_book("1", &BookState { position: Position("old".into()), last_opened: 20, ..Default::default() })?;
        store.rebuild_home_summary(&index)?;
        assert_eq!(store.opened().unwrap().books, [("1".into(), 20)]);

        // Pause after book 0's absent state was read, before book 1 is read.
        // The first save of book 0 must finish while that read pass is paused.
        let rebuilding = Store::at(dir.path().to_path_buf());
        let rebuild_index = index.clone();
        let (reading_tx, reading_rx) = std::sync::mpsc::channel();
        let (resume_tx, resume_rx) = std::sync::mpsc::channel();
        let rebuild = std::thread::spawn(move || {
            let calls = std::cell::Cell::new(0);
            rebuilding.rebuild_home_summary_until(
                &rebuild_index,
                (0, 0, 2),
                &[],
                crate::library::format::TextFiles::default(),
                &|| {
                    calls.set(calls.get() + 1);
                    if calls.get() == 2 {
                        reading_tx.send(()).unwrap();
                        resume_rx.recv().unwrap();
                    }
                    false
                },
            )
        });
        reading_rx.recv_timeout(std::time::Duration::from_secs(10))?;

        let saving = Store::at(dir.path().to_path_buf());
        saving.select_home_book(&index.books[0]);
        let state =
            BookState { position: Position("new".into()), progress: 4321, last_opened: 30, ..Default::default() };
        let (saved_tx, saved_rx) = std::sync::mpsc::channel();
        let save = std::thread::spawn(move || {
            let result = saving.save_book("0", &state);
            saved_tx.send(()).unwrap();
            result
        });
        let saved_before_resume = saved_rx.recv_timeout(std::time::Duration::from_secs(10)).is_ok();

        // Always release and join before asserting, including when testing a
        // blocking implementation, so a regression cannot leave threads stuck.
        resume_tx.send(()).unwrap();
        let saved = save.join().unwrap();
        let rebuilt = rebuild.join().unwrap();
        assert!(saved_before_resume, "the UI save waited for the rebuild's record reads");
        saved?;
        rebuilt?;

        // The retry must refresh both the id listing and the states. Otherwise
        // this rebuild would overwrite the save with book 0's old absent state.
        let summary = store.home_summary().unwrap();
        let resumed = summary.resume().unwrap();
        assert_eq!(resumed.book.id, "0");
        assert_eq!((resumed.status.progress, resumed.status.last_opened), (4321, 30));
        assert_eq!(store.book("0").position, Position("new".into()));
        assert!(summary.complete);
        let opened = store.opened().unwrap();
        assert!(opened.complete);
        assert_eq!(opened.books, [("0".into(), 30), ("1".into(), 20)]);
        Ok(())
    }

    #[test]
    fn cancelled_rebuild_invalidates_stale_home_caches() -> Result<()> {
        let root = std::env::temp_dir().join(format!("verso-home-cancel-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let store = Store::at(root.clone());
        let index = LibraryIndex { books: vec![book(1)], ..Default::default() };
        store.save_book("1", &BookState { position: Position("p".into()), last_opened: 10, ..Default::default() })?;
        store.rebuild_home_summary(&index)?;
        assert!(store.home_summary().is_some_and(|s| s.complete));
        assert!(store.opened().is_some_and(|o| o.complete));
        assert!(
            store
                .rebuild_home_summary_until(
                    &index,
                    (0, 0, 0),
                    &[],
                    crate::library::format::TextFiles::default(),
                    &|| true
                )
                .is_err()
        );
        assert!(store.home_summary().is_none(), "cancelled rebuild removes stale home.json");
        assert!(store.opened().is_none(), "cancelled rebuild removes stale opened.json");
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn library_counts_are_cached_on_rebuild_and_preserved_across_book_saves() -> Result<()> {
        let root = std::env::temp_dir().join(format!("verso-home-counts-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let store = Store::at(root.clone());
        store.save_library_folders(vec!["/books".into()])?;
        let mut b0 = book(0);
        b0.path = "/books/loose.epub".into();
        let mut b1 = book(1);
        b1.path = "/books/Tolkien/hobbit.epub".into();
        let index = LibraryIndex { books: vec![b0.clone(), b1], ..Default::default() };
        store.rebuild_home_summary(&index)?;
        let summary = store.home_summary().unwrap();
        assert_eq!((summary.library_root_count, summary.library_folders, summary.library_books), (1, 1, 2));
        store.select_home_book(&b0);
        store.save_book(
            &b0.id,
            &BookState { position: Position("p".into()), progress: 2000, last_opened: 12, ..Default::default() },
        )?;
        let after = store.home_summary().unwrap();
        assert_eq!((after.library_root_count, after.library_folders, after.library_books), (1, 1, 2));
        // The save keeps the counts' scope: a folder or text-file change
        // still makes them stale.
        let text_files = store.settings().text_files();
        assert!(!after.library_counts_stale(&["/books".into()], text_files));
        assert!(after.library_counts_stale(&["/other".into()], text_files));
        let shown = crate::library::format::TextFiles { show: !text_files.show, ..text_files };
        assert!(after.library_counts_stale(&["/books".into()], shown));
        // A complete summary from before scopes existed is recounted once.
        let legacy = Summary { library_scope: None, ..after };
        assert!(legacy.library_counts_stale(&["/books".into()], text_files));
        assert!(!Summary { complete: false, ..legacy }.library_counts_stale(&["/books".into()], text_files));
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn home_summary_matches_with_and_without_state_id_set() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = Store::at(dir.path().to_path_buf());
        let index = LibraryIndex { books: (0..6).map(book).collect(), ..Default::default() };
        store.save_book(
            "1",
            &BookState { position: Position("p1".into()), progress: 2500, last_opened: 100, ..Default::default() },
        )?;
        store.save_book(
            "3",
            &BookState {
                position: Position("p3".into()),
                progress: 10000,
                last_opened: 50,
                finished: true,
                ..Default::default()
            },
        )?;
        let roots = store.library_folders();
        let text_files = store.settings().text_files();
        let (with_set, _) =
            store.rebuild_home_summary_with_ids(&index, (1, 0, 6), &roots, text_files, None, &|| false)?;
        let opened_with_set = store.opened();
        let (without_set, _) = store.rebuild_home_summary_with_ids(
            &index,
            (1, 0, 6),
            &roots,
            text_files,
            Some(BookStateIds(None)),
            &|| false,
        )?;
        let opened_without_set = store.opened();
        assert_eq!(with_set, without_set);
        assert_eq!(opened_with_set, opened_without_set);
        Ok(())
    }

    #[test]
    fn batch_saves_write_opened_order_once() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = Store::at(dir.path().to_path_buf());
        let opened_at = |at| BookState { position: Position("p".into()), last_opened: at, ..Default::default() };
        let saved: Vec<_> = (1..=5).map(|i| (i.to_string(), opened_at(i * 10))).collect();
        let before = OPENED_WRITES.with(std::cell::Cell::get);
        store.update_shown_after_saves(&saved)?;
        assert_eq!(OPENED_WRITES.with(std::cell::Cell::get) - before, 1);
        let order: Vec<_> = store.opened().unwrap().books.into_iter().map(|(id, _)| id).collect();
        assert_eq!(order, ["5", "4", "3", "2", "1"]);
        // Mid-batch leader change: 5 is leader, 4 overtakes it, then 5 overtakes 4 again.
        let before = OPENED_WRITES.with(std::cell::Cell::get);
        store.update_shown_after_saves(&[("4".into(), opened_at(100)), ("5".into(), opened_at(200))])?;
        assert_eq!(OPENED_WRITES.with(std::cell::Cell::get) - before, 1);
        let order: Vec<_> = store.opened().unwrap().books.into_iter().map(|(id, _)| id).collect();
        assert_eq!(order, ["5", "4", "3", "2", "1"]);
        Ok(())
    }
}
