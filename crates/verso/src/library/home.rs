//! A bounded display cache, never the authoritative reading position.
use super::Book;
use super::format::TextFiles;
use crate::store::BookState;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::PathBuf;

/// Maximum number of books a reader can pin to Home's Recent books row.
pub const MAX_PINNED: usize = 4;
/// Five recent candidates allow four recents even when the featured book is one
/// of them. One additional eligible resume candidate handles older unfinished books.
pub const RECENT_CANDIDATES: usize = 5;
/// Never-opened books kept while Home has no recents: two rows of four.
pub const SHELF: usize = 8;
/// One resume book plus either the recents or the shelf.
pub const MAX_BOOKS: usize = if RECENT_CANDIDATES > SHELF { RECENT_CANDIDATES + 1 } else { SHELF + 1 };

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Status {
    pub has_position: bool,
    pub progress: u32,
    pub last_opened: u64,
    pub finished: bool,
    pub rereading: bool,
    pub did_not_finish: bool,
    pub hidden_from_continue: bool,
    pub pinned_at: u64,
}
impl From<&BookState> for Status {
    fn from(state: &BookState) -> Self {
        Self {
            has_position: !state.position.0.is_empty(),
            progress: state.progress.min(10000),
            last_opened: state.last_opened,
            finished: state.finished,
            rereading: state.finished && state.rereading,
            did_not_finish: state.did_not_finish && !state.finished,
            hidden_from_continue: state.hidden_from_continue,
            pinned_at: state.pinned_at,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// Reuses library display/cover/opening APIs. Source parsing fields are
    /// stripped; this Book must never replace an entry in the authoritative index.
    pub book: Book,
    pub status: Status,
}
impl Entry {
    pub fn new(book: &Book, state: &BookState) -> Self {
        let mut book = book.clone();
        book.fingerprint.clear();
        book.metadata.identifier.clear();
        book.metadata.language.clear();
        book.metadata.cover = None;
        book.metadata.series.clear();
        book.metadata.series_index.clear();
        book.metadata.author_sort.clear();
        book.metadata.title_sort.clear();
        book.metadata.creators.clear();
        book.metadata.subjects.clear();
        book.metadata.title = book.metadata.title.chars().take(512).collect();
        book.metadata.authors = book.metadata.authors.chars().take(512).collect();
        // Only whether there is one.
        book.error = book.error.map(|_| String::new());
        Self { book, status: state.into() }
    }
    pub fn can_resume(&self) -> bool {
        self.book.available
            && self.status.has_position
            && !self.status.did_not_finish
            && (!self.status.finished || self.status.rereading)
            && !self.status.hidden_from_continue
    }
    /// Pinned to Home's Recent books row, available, and not hidden or did-not-finish.
    pub fn is_pinned(&self) -> bool {
        self.book.available
            && self.status.pinned_at > 0
            && !self.status.did_not_finish
            && !self.status.hidden_from_continue
    }
    /// Pinned, or opened, not hidden or did-not-finish, and still in progress (or being re-read): eligible for Recent books.
    pub fn can_recent(&self) -> bool {
        self.is_pinned()
            || (self.book.available
                && self.status.last_opened > 0
                && !self.status.did_not_finish
                && !self.status.hidden_from_continue
                && (!self.status.finished || self.status.rereading))
    }
    /// Never opened, readable and not finished or did-not-finish elsewhere.
    fn can_start(&self) -> bool {
        self.book.available
            && self.status.last_opened == 0
            && !self.status.has_position
            && !self.status.finished
            && !self.status.did_not_finish
            && self.book.error.is_none()
    }
}

/// Library roots and text-file rules a [`Summary`]'s Library counts were built for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryScope {
    pub roots: Vec<PathBuf>,
    pub text_files: bool,
    pub text_files_min_kb: u32,
}
impl LibraryScope {
    pub fn new(roots: &[PathBuf], text_files: TextFiles) -> Self {
        Self { roots: roots.to_vec(), text_files: text_files.show, text_files_min_kb: text_files.min_kb }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Summary {
    pub version: u32,
    /// A successful open can seed a usable partial cache before migration or
    /// after cache failure. Only a full background rebuild establishes history.
    #[serde(default)]
    pub complete: bool,
    pub books: Vec<Entry>,
    /// Cached top-level Library counts so Home renders its Library card without
    /// loading `library.json` or building `Collections` on startup.
    #[serde(default)]
    pub library_root_count: usize,
    #[serde(default)]
    pub library_folders: usize,
    #[serde(default)]
    pub library_books: usize,
    /// Library roots and text-file rules these counts were computed for.
    /// `None` on summaries written before this field existed.
    #[serde(default)]
    pub library_scope: Option<LibraryScope>,
}
impl Default for Summary {
    fn default() -> Self {
        Self {
            version: Self::VERSION,
            complete: false,
            books: Vec::new(),
            library_root_count: 0,
            library_folders: 0,
            library_books: 0,
            library_scope: None,
        }
    }
}
/// The book Continue reading features: the one opened last that can resume.
/// Pinned books sort first, so it isn't simply the first one.
fn resume_of(books: &[Entry]) -> Option<&Entry> {
    books
        .iter()
        .filter(|entry| entry.can_resume())
        .max_by(|a, b| (a.status.last_opened, &a.book.id).cmp(&(b.status.last_opened, &b.book.id)))
}
impl Summary {
    pub const VERSION: u32 = 7;
    pub fn set_library_counts(&mut self, (roots, folders, books): (usize, usize, usize)) {
        self.library_root_count = roots;
        self.library_folders = folders;
        self.library_books = books;
    }
    /// True when the cached Library counts were built for different roots or
    /// text-file rules than `roots` and `text_files`. A complete summary
    /// without a scope (saved by an earlier version) is stale too, so it gets
    /// recounted once and its scope saved.
    pub fn library_counts_stale(&self, roots: &[PathBuf], text_files: TextFiles) -> bool {
        match &self.library_scope {
            Some(scope) => *scope != LibraryScope::new(roots, text_files),
            None => self.complete,
        }
    }
    pub fn valid(&self) -> bool {
        self.version == Self::VERSION
            && self.books.len() <= MAX_BOOKS
            && self.books.iter().all(|entry| !entry.book.id.is_empty())
            && self.books.iter().map(|entry| &entry.book.id).collect::<HashSet<_>>().len() == self.books.len()
    }
    pub fn resume(&self) -> Option<&Entry> {
        resume_of(&self.books)
    }
    pub fn pinned_count(&self) -> usize {
        self.books.iter().filter(|entry| entry.is_pinned()).count()
    }
    pub fn recents(&self, limit: usize) -> Vec<&Entry> {
        let featured = self.resume().map(|entry| &entry.book.id);
        self.books
            .iter()
            .filter(|entry| entry.can_recent() && Some(&entry.book.id) != featured)
            .take(limit.min(4))
            .collect()
    }
    /// Books to start with, newest first: only while there are no recents.
    pub fn shelf(&self, limit: usize) -> Vec<&Entry> {
        if !self.recents(1).is_empty() {
            return Vec::new();
        }
        self.books.iter().filter(|entry| entry.can_start()).take(limit).collect()
    }
    /// Keeps the recents and the resume book. Without recents it also keeps
    /// never-opened books, so an empty selection means an empty library.
    pub fn select(candidates: impl IntoIterator<Item = Entry>) -> Self {
        let mut books: Vec<_> = candidates.into_iter().filter(|entry| entry.book.available).collect();
        // Sort by recent-row priority: pinned books first (by pinned_at), then by last_opened.
        // Deduplicate on the same order so the newest copy wins.
        books.sort_by(|a, b| {
            let a_pin = if a.is_pinned() { a.status.pinned_at } else { 0 };
            let b_pin = if b.is_pinned() { b.status.pinned_at } else { 0 };
            (b_pin, b.status.last_opened, &b.book.id).cmp(&(a_pin, a.status.last_opened, &a.book.id))
        });
        let mut seen = HashSet::new();
        books.retain(|entry| seen.insert(entry.book.id.clone()));
        let resume = resume_of(&books).map(|entry| entry.book.id.clone());
        let is_resume = |entry: &Entry| Some(&entry.book.id) == resume.as_ref();
        let (mut books, mut rest): (Vec<_>, Vec<_>) =
            books.into_iter().partition(|entry| entry.can_recent() || is_resume(entry));
        let mut recent = 0;
        books.retain(|entry| {
            let keep_recent = entry.can_recent() && recent < RECENT_CANDIDATES;
            recent += usize::from(keep_recent);
            keep_recent || is_resume(entry)
        });
        if books.iter().all(is_resume) {
            // Newest first, the order pre-layout prepares unopened books in.
            let newest = |e: &Entry| (e.book.stamp.modified_secs, e.book.stamp.modified_nanos);
            rest.sort_by(|a, b| {
                (!a.can_start(), newest(b), &a.book.path).cmp(&(!b.can_start(), newest(a), &b.book.path))
            });
            books.extend(rest.into_iter().take(SHELF));
        }
        Self { books, ..Default::default() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{document::Position, library::selection_tests::book};

    #[test]
    fn older_resume_is_retained_while_hidden_finished_and_dnf_books_are_excluded() {
        let mut entries: Vec<_> = (0..30)
            .map(|id| {
                Entry::new(
                    &book(id),
                    &BookState {
                        position: if id == 0 { Position("saved".into()) } else { Position::default() },
                        last_opened: id as u64 + 1,
                        finished: (20..25).contains(&id),
                        did_not_finish: id == 18,
                        hidden_from_continue: id == 19,
                        ..Default::default()
                    },
                )
            })
            .collect();
        // Finished books stay out of Recent books unless actively re-reading.
        entries[24].status.rereading = true;
        entries[28].book.available = false;
        entries.push(entries[29].clone());
        let summary = Summary::select(entries);
        assert!(summary.valid());
        assert_eq!(summary.books.len(), RECENT_CANDIDATES + 1);
        assert_eq!(summary.resume().unwrap().book.id, "0");
        assert_eq!(summary.recents(4).iter().map(|e| e.book.id.as_str()).collect::<Vec<_>>(), ["29", "27", "26", "25"]);
        assert!(summary.books.iter().any(|e| e.book.id == "24"), "re-reading finished book stays eligible");
        assert!(!summary.books.iter().any(|e| e.book.id == "23"), "finished book is excluded from recents");
        assert!(!summary.books.iter().any(|e| e.book.id == "19"), "hidden book is excluded from recents");
        assert!(!summary.books.iter().any(|e| e.book.id == "18"), "did-not-finish book is excluded from recents");
        assert!(!Entry::new(&book(18), &BookState { did_not_finish: true, ..Default::default() }).can_start());
        assert!(!serde_json::to_string(&summary).unwrap().contains("saved"));
    }

    #[test]
    fn a_rereading_finished_book_can_resume_and_a_finished_one_cannot() {
        let state = BookState { position: Position("p".into()), last_opened: 3, finished: true, ..Default::default() };
        assert!(!Entry::new(&book(1), &state).can_resume());
        let rereading = BookState { rereading: true, ..state.clone() };
        assert!(Entry::new(&book(1), &rereading).can_resume());
        assert!(!Entry::new(&book(1), &BookState { hidden_from_continue: true, ..rereading }).can_resume());
        // Re-reading means nothing without finished.
        let stray = BookState { finished: false, rereading: true, ..state };
        assert!(!Entry::new(&book(1), &stray).status.rereading);
    }

    #[test]
    fn never_opened_books_stay_until_there_are_recents_newest_first() {
        let opened = |id, at| {
            let state = BookState { position: Position("p".into()), last_opened: at, ..Default::default() };
            Entry::new(&book(id), &state)
        };
        let mut unopened: Vec<_> = (0..10).map(|id| Entry::new(&book(id), &BookState::default())).collect();
        unopened[9].status.finished = true;
        unopened[8].book.error = Some(String::new());
        let ids = |s: &Summary| s.books.iter().map(|e| e.book.id.clone()).collect::<Vec<_>>();
        let summary = Summary::select(unopened.clone());
        assert_eq!(ids(&summary), ["7", "6", "5", "4", "3", "2", "1", "0"]);
        assert_eq!(Summary::select(summary.books.clone()), summary, "a save selects from the summary's own books");
        assert_eq!(summary.shelf(3).iter().map(|e| e.book.id.as_str()).collect::<Vec<_>>(), ["7", "6", "5"]);
        // Books that can't be started still say the library has books.
        let unreadable = Summary::select(unopened[8..].to_vec());
        assert_eq!(ids(&unreadable), ["9", "8"]);
        assert!(unreadable.shelf(8).is_empty());
        // The first book opened leaves them; a finished book doesn't displace the shelf.
        let mut books = summary.books.clone();
        books.push(opened(7, 5));
        books.rotate_right(1);
        let one = Summary::select(books);
        assert!(one.valid() && one.resume().is_some_and(|e| e.book.id == "7"));
        assert_eq!(ids(&one), ["7", "6", "5", "4", "3", "2", "1", "0"]);
        assert_eq!(one.shelf(8).len(), 7, "the opened book left the shelf");
        let mut finished_other = one.books.clone();
        let mut done = opened(6, 9);
        done.status.finished = true;
        finished_other.insert(0, done);
        let with_finished = Summary::select(finished_other);
        assert!(with_finished.recents(4).is_empty() && with_finished.shelf(8).len() == 6);
        // A second unfinished book becomes a recent and hides the shelf.
        let mut books = one.books.clone();
        books.insert(0, opened(6, 9));
        assert_eq!(ids(&Summary::select(books)), ["6", "7"]);
        // Full: the resume book and a whole shelf.
        let full = Summary::select(unopened.iter().cloned().chain([opened(20, 5)]));
        assert!(full.valid() && full.books.len() == MAX_BOOKS && full.recents(4).is_empty());
        unopened.iter_mut().for_each(|e| e.book.available = false);
        assert!(Summary::select(unopened).books.is_empty());
    }

    #[test]
    fn featured_recent_is_excluded() {
        let state = BookState { position: Position("anchor".into()), last_opened: 7, ..Default::default() };
        let summary = Summary::select([Entry::new(&book(1), &state), Entry::new(&book(2), &state)]);
        assert_eq!(summary.resume().unwrap().book.id, "2");
        assert_eq!(summary.recents(4)[0].book.id, "1");
    }

    #[test]
    fn pinned_books_lead_recents_by_pin_time_and_skip_when_featured() {
        let entry = |id, opened, pinned_at, finished, dnf, hidden| {
            Entry::new(
                &book(id),
                &BookState {
                    position: if opened > 0 { Position("p".into()) } else { Position::default() },
                    last_opened: opened,
                    pinned_at,
                    finished,
                    did_not_finish: dnf,
                    hidden_from_continue: hidden,
                    ..Default::default()
                },
            )
        };
        fn ids(entries: Vec<&Entry>) -> Vec<&str> {
            entries.into_iter().map(|e| e.book.id.as_str()).collect()
        }
        // Unopened (1) and finished (2) pinned books lead by pinned_at, while
        // the most recently opened unfinished book (5) stays in Continue reading.
        let summary = Summary::select([
            entry(1, 0, 100, false, false, false),
            entry(2, 10, 200, true, false, false),
            entry(3, 50, 0, false, false, false),
            entry(4, 60, 0, false, false, false),
            entry(5, 90, 0, false, false, false),
            entry(6, 40, 300, false, true, false),
            entry(7, 45, 400, false, false, true),
        ]);
        assert!(summary.valid());
        assert_eq!(summary.resume().unwrap().book.id, "5");
        assert_eq!(summary.pinned_count(), 2);
        assert_eq!(ids(summary.recents(4)), ["2", "1", "4", "3"]);
        // When a pinned book is also Continue reading, it shows only there and
        // its slot in Recent books goes to the next candidate.
        let featured_pin = Summary::select([
            entry(1, 500, 100, false, false, false),
            entry(2, 10, 200, false, false, false),
            entry(3, 20, 300, false, false, false),
            entry(4, 30, 400, false, false, false),
            entry(5, 40, 0, false, false, false),
        ]);
        assert_eq!(featured_pin.resume().unwrap().book.id, "1");
        assert_eq!(ids(featured_pin.recents(4)), ["4", "3", "2", "5"]);
    }

    #[test]
    fn entry_strips_series_and_author_sort_fields() {
        let mut b = book(1);
        b.metadata.authors = "Brandon Sanderson".into();
        b.metadata.series = "Mistborn".into();
        b.metadata.series_index = "3.0".into();
        b.metadata.author_sort = "Sanderson, Brandon".into();
        b.metadata.creators = vec![crate::library::Creator { name: "Brandon Sanderson".into(), sort: String::new() }];
        b.metadata.subjects = vec!["Fantasy".into()];
        let entry = Entry::new(&b, &BookState::default());
        assert_eq!(entry.book.metadata.title, "Title 1");
        assert_eq!(entry.book.metadata.authors, "Brandon Sanderson");
        assert!(entry.book.metadata.series.is_empty());
        assert!(entry.book.metadata.series_index.is_empty());
        assert!(entry.book.metadata.author_sort.is_empty());
        assert!(entry.book.metadata.creators.is_empty() && entry.book.metadata.subjects.is_empty());
    }
}
