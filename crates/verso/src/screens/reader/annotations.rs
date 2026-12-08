//! The reader's highlights, notes and bookmarks. `State` holds the book's
//! annotation collection, its saves, imports and page resolutions; `View` is
//! the Notes overlay (the list, an entry's details and the note editor);
//! `ExtendBar` is the Previous/Next/Done/Cancel bar while a selection is
//! extended across pages.
use crate::{
    annotations::{Annotation, Collection, Color, Kind, NOTE_LIMIT, Style, export::Export, import::Preview, worker},
    document::{
        Opening, PageMap, PageNumbering,
        thread::{Command, OpeningRequest, Reply, Resolved, Worker},
    },
    geom::Rect,
    gfx::{HAlign, Icon},
    page_layout::PageNumbers,
    platform::TextInput,
    screens::{EventCx, dictionary::style_icon},
    ui::{
        gesture::Gesture,
        theme::{INK2, PAPER, Theme},
        widget::DrawCx,
        widgets::{
            Button, ButtonKind, Keyboard, KeyboardLayout, List, ListEvent, Pager, Row, Segment, Segmented, TextArea,
            TextField, TopBar,
        },
    },
};
use std::path::PathBuf;
#[derive(Default)]
pub(super) struct State {
    pub service: Option<worker::Worker>,
    pub collection: Collection,
    pub revision: u64,
    /// The `Page::annotation_revision` of pages painted with the current
    /// records, from the last resolution (`Reply::Resolved::painted`).
    pub painted: u64,
    pub resolved: Vec<Resolved>,
    pub ready: bool,
    pub resolving: bool,
    pub paint_pending: bool,
    pub pending: bool,
    /// Loading the committed collection failed; nothing can be saved.
    pub load_error: Option<String>,
    /// The latest save failed and its snapshot is waiting for a retry.
    pub save_error: Option<String>,
    /// Reading, parsing or validating the chosen KOReader file failed, or its
    /// preview became stale. Shown only in Import, separate from save retries.
    pub import_error: Option<String>,
    pub preview: Option<Preview>,
    pub preview_resolved: Vec<Resolved>,
    pub import_id: u64,
    pub importing: bool,
    pub exporting: bool,
    /// The latest export's destination, or why it failed. Separate from the
    /// other errors: exporting never changes annotations or their saving.
    pub export_result: Option<Result<PathBuf, String>>,
    /// A page bookmark waiting for its page's opening words, with the
    /// resolution revision it was asked under.
    pub bookmark_request: Option<(OpeningRequest, u64)>,
    /// The last opening-words request ID; IDs are never reused.
    bookmark_id: u64,
    /// The running save toggled a bookmark: its success shows no "Saved"
    /// (the mark or the ribbon is the confirmation). Failures still show.
    quiet: bool,
    /// The KOReader check's reply, for the reader to take
    /// (`Reader::koreader_checked`).
    pub koreader: Option<Result<Option<(crate::koreader::OnOpen, crate::koreader::Progress)>, String>>,
}
/// What a KOReader import preview found (`State::preview_counts`).
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct ImportCounts {
    /// New highlights, including unresolved ones (imported all the same).
    pub highlights: usize,
    pub unresolved_highlights: usize,
    /// New page bookmarks that resolved; only these are imported.
    pub bookmarks: usize,
    pub unresolved_bookmarks: usize,
    pub duplicates: usize,
    pub unsupported: usize,
}
/// What toggling the bookmark on a page did or needs.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Toggle {
    /// Every bookmark on the page was removed.
    Removed,
    /// A bookmark on the page has a note: ask before removing it.
    Confirm,
    /// The page's opening words were asked for; the bookmark is added when
    /// they arrive (`State::receive_opening`).
    Requested,
}
/// Why a highlight or note can't be saved right now.
pub(super) const NOT_READY: &str = "Highlights aren't ready to save yet. Try again in a moment.";
impl State {
    pub fn resolve(&mut self, generation: u64, worker: &Worker) {
        self.resolve_with(generation, &mut |c| worker.send(c));
    }
    fn resolve_with(&mut self, generation: u64, send: &mut dyn FnMut(Command)) {
        if !self.ready {
            return;
        }
        self.invalidate_import("Highlights changed. Preview the import again.");
        // The book thread drops a request from an older layout unanswered,
        // and a reply under an older resolution would be dropped here anyway.
        self.bookmark_request = None;
        self.resolving = true;
        self.revision += 1;
        self.resolved.clear();
        send(Command::Resolve {
            generation,
            revision: self.revision,
            records: self.collection.records.clone(),
            fingerprint: self.fingerprint(),
            preview: false,
        });
    }
    /// The open book's content fingerprint, once loaded.
    fn fingerprint(&self) -> String {
        self.service.as_ref().map(|w| w.book.fingerprint.clone()).unwrap_or_default()
    }
    /// The saved index of highlight `number`, counting highlights only in
    /// saved order (what `Page::annotations` holds).
    pub fn highlight(&self, number: usize) -> Option<usize> {
        self.collection
            .records
            .iter()
            .enumerate()
            .filter(|(_, a)| a.kind == Kind::Highlight)
            .nth(number)
            .map(|(i, _)| i)
    }
    /// The saved indices of the page bookmarks on `page` in the current
    /// layout. Empty while a resolution runs: pages are known only after it.
    pub fn bookmarks_on(&self, page: usize) -> Vec<usize> {
        self.bookmark_indices(page).collect()
    }
    fn bookmark_indices(&self, page: usize) -> impl Iterator<Item = usize> + '_ {
        let known = !self.resolving && self.resolved.len() == self.collection.records.len();
        self.resolved
            .iter()
            .filter(move |e| known && e.page == Some(page))
            .map(|e| e.index)
            .filter(|&i| self.collection.records.get(i).is_some_and(|a| a.kind == Kind::Bookmark))
    }
    /// Whether a page rendered under `revision` paints the current records'
    /// highlights. Never while a resolution runs: their numbers may change.
    pub fn paints_current(&self, revision: u64) -> bool {
        !self.resolving && revision == self.painted
    }
    /// Whether a resolved highlight covers `page` in the current layout.
    pub fn highlighted(&self, page: usize) -> bool {
        self.resolved.iter().any(|e| {
            e.page.is_some_and(|first| (first..=e.last).contains(&page))
                && self.collection.records.get(e.index).is_some_and(|a| a.kind == Kind::Highlight)
        })
    }
    /// Whether `page` shows the bookmark mark.
    pub fn bookmarked(&self, page: usize) -> bool {
        self.bookmark_indices(page).next().is_some()
    }
    /// The saved entries are still loading or being checked for this layout
    /// (the bookmark button is dimmed meanwhile).
    pub fn checking(&self) -> bool {
        !self.ready || self.resolving
    }
    /// True when a page's bookmark can be toggled now: the saved entries are
    /// loaded and resolved for this layout, and nothing is being saved.
    pub fn can_toggle(&self) -> bool {
        self.can_save() && !self.resolving && self.bookmark_request.is_none()
    }
    /// Toggles the bookmark on `page`. A page with bookmarks loses all of
    /// them, so one toggle clears what the page shows; when any has a note,
    /// that waits for `confirmed`. A page without one asks for its opening
    /// words. Toggling never re-renders a page: the mark is drawn over it.
    pub fn toggle_bookmark(
        &mut self,
        generation: u64,
        page: usize,
        confirmed: bool,
        worker: &Worker,
    ) -> Result<Toggle, &'static str> {
        self.toggle_with(generation, page, confirmed, &mut |c| worker.send(c))
    }
    fn toggle_with(
        &mut self,
        generation: u64,
        page: usize,
        confirmed: bool,
        send: &mut dyn FnMut(Command),
    ) -> Result<Toggle, &'static str> {
        if !self.can_toggle() {
            return Err(NOT_READY);
        }
        let marks = self.bookmarks_on(page);
        if marks.is_empty() {
            self.bookmark_id += 1;
            let request = OpeningRequest { generation, page, id: self.bookmark_id };
            self.bookmark_request = Some((request, self.revision));
            send(Command::Opening(request));
            return Ok(Toggle::Requested);
        }
        if !confirmed && marks.iter().any(|&i| self.collection.records[i].note.is_some()) {
            return Ok(Toggle::Confirm);
        }
        self.remove_resolved(&marks);
        self.save();
        self.quiet = true;
        Ok(Toggle::Removed)
    }
    /// Removes saved entries without a new resolution, keeping the resolved
    /// table in step: later indices shift down. Only for entries that are
    /// never painted (page bookmarks), so cached pages stay valid.
    fn remove_resolved(&mut self, indices: &[usize]) {
        let mut indices = indices.to_vec();
        indices.sort_unstable_by(|a, b| b.cmp(a));
        indices.dedup();
        for i in indices {
            let id = self.collection.records[i].id.clone();
            self.collection.remove(&id);
            self.resolved.retain(|e| e.index != i);
            for e in &mut self.resolved {
                if e.index > i {
                    e.index -= 1;
                }
            }
        }
    }
    /// Adds the bookmark a toggle asked for, once its page's opening words
    /// arrive. Replies for another request, an older layout or an older
    /// resolution are dropped, and so is a page that gained a bookmark
    /// meanwhile. Returns a message to show briefly.
    pub fn receive_opening(
        &mut self,
        request: OpeningRequest,
        result: Result<Opening, String>,
        generation: u64,
        chapter: String,
    ) -> Option<String> {
        let (pending, revision) = self.bookmark_request?;
        if pending != request {
            return None;
        }
        self.bookmark_request = None;
        if request.generation != generation || revision != self.revision || self.resolving {
            return None;
        }
        let opening = match result {
            Ok(o) => o,
            Err(e) => return Some(format!("Couldn't bookmark the page: {e}")),
        };
        if !self.bookmarks_on(request.page).is_empty() {
            return None;
        }
        let book = self.service.as_ref().map(|w| w.book.annotation_id.clone()).unwrap_or_default();
        let created = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
        let id = crate::annotations::digest(format!("{book}:{created}:bookmark:{}", opening.range.start.0).as_bytes());
        let bookmark = Annotation {
            version: 1,
            kind: Kind::Bookmark,
            style: Default::default(),
            color: Default::default(),
            id,
            book,
            fingerprint: self.fingerprint(),
            range: opening.range,
            quotation: opening.text,
            created: crate::annotations::created_now(),
            chapter,
            note: None,
            provenance: None,
        };
        if let Err(message) = self.add(bookmark) {
            return Some(message.into());
        }
        self.quiet = true;
        // In reading order: the page start comes before anything starting on
        // the page, and unresolved entries stay last.
        let index = self.collection.records.len() - 1;
        let at =
            self.resolved.iter().position(|e| e.page.is_none_or(|p| p >= request.page)).unwrap_or(self.resolved.len());
        self.resolved.insert(at, Resolved { index, page: Some(request.page), last: request.page });
        None
    }
    /// True when a new highlight or note can be saved now.
    pub fn can_save(&self) -> bool {
        self.ready && !self.pending
    }
    /// Adds a highlight (with any note) and starts saving it; the caller
    /// starts a fresh resolution. Nothing changes when saving can't start.
    pub fn add(&mut self, annotation: Annotation) -> Result<(), &'static str> {
        if !self.can_save() {
            return Err(NOT_READY);
        }
        self.collection.add(annotation);
        self.save();
        Ok(())
    }
    /// Gives entry `index` a new note (`None` deletes it, keeping the
    /// highlight) and starts saving. The edit is a new record in the same
    /// place, so the current resolution stays valid. Ok(false): unchanged.
    pub fn set_note(&mut self, index: usize, note: Option<String>) -> Result<bool, &'static str> {
        if !self.can_save() {
            return Err(NOT_READY);
        }
        let Some(old) = self.collection.records.get(index) else { return Err("This highlight is no longer here.") };
        if old.note == note {
            return Ok(false);
        }
        let (id, new) = (old.id.clone(), old.with_note(note));
        self.collection.replace(&id, new);
        self.save();
        Ok(true)
    }
    /// Gives highlight `index` a new style and colour and starts saving. The
    /// edit is a new record in the same place (like `set_note`), but it
    /// changes what pages paint, so a fresh resolution starts and the book
    /// thread renders the highlight's pages again. Ok(false): unchanged.
    pub fn set_style(
        &mut self,
        index: usize,
        style: Style,
        color: Color,
        generation: u64,
        worker: &Worker,
    ) -> Result<bool, &'static str> {
        self.set_style_with(index, style, color, generation, &mut |c| worker.send(c))
    }
    fn set_style_with(
        &mut self,
        index: usize,
        style: Style,
        color: Color,
        generation: u64,
        send: &mut dyn FnMut(Command),
    ) -> Result<bool, &'static str> {
        if !self.can_save() {
            return Err(NOT_READY);
        }
        let Some(old) = self.collection.records.get(index).filter(|a| a.kind == Kind::Highlight) else {
            return Err("This highlight is no longer here.");
        };
        if (old.style, old.color) == (style, color) {
            return Ok(false);
        }
        let (id, new) = (old.id.clone(), old.with_style(style, color));
        self.collection.replace(&id, new);
        self.save();
        // The picked button is the confirmation; failures still show.
        self.quiet = true;
        self.resolve_with(generation, send);
        Ok(true)
    }
    /// Removes saved entry `index` and starts saving. A page bookmark leaves
    /// the resolution as it is (nothing painted changes, so no page is
    /// rendered again); a highlight, or any entry while a resolution runs,
    /// starts a fresh one.
    pub fn remove(&mut self, index: usize, generation: u64, worker: &Worker) -> bool {
        self.remove_with(index, generation, &mut |c| worker.send(c))
    }
    fn remove_with(&mut self, index: usize, generation: u64, send: &mut dyn FnMut(Command)) -> bool {
        let Some(a) = self.collection.records.get(index) else { return false };
        if a.kind == Kind::Bookmark && !self.resolving && self.resolved.len() == self.collection.records.len() {
            self.remove_resolved(&[index]);
            self.save();
        } else {
            let id = a.id.clone();
            self.collection.remove(&id);
            self.save();
            self.resolve_with(generation, send);
        }
        true
    }
    /// The page of each saved entry in the current layout, by saved index;
    /// None while locating and for unresolved entries.
    pub fn pages(&self) -> Vec<Option<usize>> {
        let mut pages = vec![None; self.collection.records.len()];
        if !self.resolving {
            for e in &self.resolved {
                if let Some(p) = pages.get_mut(e.index) {
                    *p = e.page;
                }
            }
        }
        pages
    }
    /// Entry indices in reading order; unresolved entries (and all entries,
    /// until a resolution completes) follow in saved order.
    pub fn ordered(&self) -> Vec<usize> {
        if self.resolved.len() == self.collection.records.len() {
            self.resolved.iter().map(|e| e.index).collect()
        } else {
            (0..self.collection.records.len()).collect()
        }
    }
    /// True when there is something to export and no export is running.
    /// Never while a resolution runs: the entries' pages and reading order
    /// are known only after it.
    pub fn can_export(&self) -> bool {
        self.ready && !self.resolving && !self.exporting && !self.collection.records.is_empty()
    }
    /// Writes the in-memory collection (including a snapshot still waiting
    /// to be saved) as Markdown on the I/O thread. `total` is the page count
    /// of the layout the entries were resolved in.
    pub fn export(&mut self, title: String, author: String, total: usize, page_map: &PageMap) -> bool {
        if !self.can_export() {
            return false;
        }
        let pages = self.pages();
        let mut records = Vec::new();
        let mut resolved_pages = Vec::new();
        let mut book_pages = Vec::new();
        for i in self.ordered() {
            if let Some(r) = self.collection.records.get(i) {
                let p = pages.get(i).copied().flatten();
                let book_page = p.filter(|_| page_map.publisher).and_then(|p| page_map.format_page(p));
                records.push(r.clone());
                resolved_pages.push(p);
                book_pages.push(book_page);
            }
        }
        self.exporting = true;
        self.export_result = None;
        if let Some(w) = &self.service {
            w.send(worker::Command::Export(Export {
                title,
                author,
                records,
                pages: resolved_pages,
                book_pages,
                total,
            }));
        }
        true
    }
    pub fn save(&mut self) {
        self.pending = true;
        self.quiet = false;
        if let Some(w) = &self.service {
            w.send(worker::Command::Save(self.collection.clone()));
        }
    }
    pub fn flush(&self) -> anyhow::Result<()> {
        if let Some(w) = &self.service {
            w.flush()?;
        }
        Ok(())
    }
    pub fn drain(&mut self, generation: u64, worker: &Worker, cx: &mut EventCx) -> bool {
        let replies: Vec<_> = self.service.as_ref().map(|w| w.drain().collect()).unwrap_or_default();
        let changed = !replies.is_empty();
        for reply in replies {
            if let Some(message) = self.apply(reply, generation, &mut |c| worker.send(c)) {
                cx.toast(message, None);
            }
        }
        changed
    }
    /// Applies one ordered service reply; returns a message to show briefly.
    /// Each error lives in its own field, so a later successful save (including
    /// a retry completed by a flush) clears only the save error.
    fn apply(&mut self, reply: worker::Reply, generation: u64, send: &mut dyn FnMut(Command)) -> Option<String> {
        match reply {
            worker::Reply::Loaded(Ok((c, fingerprint))) => {
                if let Some(w) = &mut self.service {
                    w.book.fingerprint = fingerprint;
                }
                self.collection = c;
                self.ready = true;
                self.load_error = None;
                self.resolve_with(generation, send);
                None
            }
            worker::Reply::Loaded(Err(e)) => {
                self.load_error = Some(e.clone());
                Some(format!("Couldn't load highlights: {e}"))
            }
            worker::Reply::Saved(result) => {
                self.pending = false;
                let quiet = std::mem::take(&mut self.quiet);
                match result {
                    Ok(()) => {
                        let retried = self.save_error.take().is_some();
                        (retried || !quiet).then(|| if retried { "Saved after retry" } else { "Saved" }.into())
                    }
                    Err(e) => {
                        self.save_error = Some(e.clone());
                        Some(format!("Couldn't save highlights and notes: {e}"))
                    }
                }
            }
            worker::Reply::Preview(id, result) if id == self.import_id && self.importing => {
                match result {
                    Ok(p) => {
                        let fingerprint = self.fingerprint();
                        send(Command::Resolve {
                            generation,
                            revision: id,
                            records: p.records.clone(),
                            fingerprint,
                            preview: true,
                        });
                        self.preview = Some(p);
                    }
                    Err(e) => {
                        self.importing = false;
                        self.import_error = Some(e);
                    }
                }
                None
            }
            worker::Reply::Preview(..) => None,
            worker::Reply::Koreader(result) => {
                self.koreader = Some(result);
                None
            }
            worker::Reply::Exported(result) => {
                // Shown in the list's status line only: a toast would cover the
                // details buttons, and export takes well under a second.
                self.exporting = false;
                self.export_result = Some(result);
                None
            }
        }
    }
    pub fn receive(&mut self, reply: Reply) -> bool {
        if let Reply::Resolved { revision, entries, openings, preview, painted, .. } = reply {
            if preview {
                if revision == self.import_id && self.importing {
                    // Imported page bookmarks store the opening words at their
                    // position, so later checks work as for Verso's own.
                    if let Some(p) = &mut self.preview {
                        for (i, opening) in openings {
                            if let Some(a) = p.records.get_mut(i).filter(|a| a.kind == Kind::Bookmark) {
                                a.range = opening.range;
                                a.quotation = opening.text;
                            }
                        }
                    }
                    self.preview_resolved = entries;
                    self.importing = false;
                    return true;
                }
            } else if revision == self.revision {
                self.resolved = entries;
                self.painted = painted;
                self.resolving = false;
                self.place_imported(openings);
                return true;
            }
        }
        false
    }
    /// Saves the bulk-imported page bookmarks the resolution just placed at
    /// their opening words, and removes the ones whose position isn't in the
    /// book (their import identity stays, so they aren't imported again).
    /// The resolution stays valid: bookmarks aren't painted.
    fn place_imported(&mut self, openings: Vec<(usize, Opening)>) {
        let fingerprint = self.fingerprint();
        let mut changed = false;
        for (i, opening) in openings {
            if let Some(old) = self.collection.records.get(i).filter(|a| a.awaits_opening()) {
                let (id, placed) = (old.id.clone(), old.placed(opening, &fingerprint));
                changed |= self.collection.replace(&id, placed);
            }
        }
        let lost: Vec<_> = self
            .resolved
            .iter()
            .filter(|e| {
                e.page.is_none() && self.collection.records.get(e.index).is_some_and(Annotation::awaits_opening)
            })
            .map(|e| e.index)
            .collect();
        changed |= !lost.is_empty();
        self.remove_resolved(&lost);
        if changed {
            self.save();
            self.quiet = true;
        }
    }
    pub fn start_import(&mut self, path: PathBuf) {
        if !self.ready || self.pending || self.resolving {
            return;
        }
        self.import_id += 1;
        self.importing = true;
        self.import_error = None;
        self.preview = None;
        self.preview_resolved.clear();
        if let Some(w) = &self.service {
            w.send(worker::Command::Preview(path, self.collection.manifest.sources.clone(), self.import_id));
        }
    }
    pub fn cancel_import(&mut self) {
        if let Some(w) = &self.service {
            w.cancel_preview();
        }
        self.import_id += 1;
        self.importing = false;
        self.import_error = None;
        self.preview = None;
        self.preview_resolved.clear();
    }
    /// Discards both I/O still running and a finished preview, whose resolved
    /// positions cannot be reused after layout or committed highlights change.
    pub fn invalidate_import(&mut self, reason: &str) {
        if self.importing || self.preview.is_some() {
            self.cancel_import();
            self.import_error = Some(reason.into());
        }
    }
    /// The finished import preview's counts by kind. An unresolved highlight
    /// is still imported (listed as unresolved); an unresolved bookmark has
    /// no opening words to store, so it is left out and not counted as new.
    pub fn preview_counts(&self) -> ImportCounts {
        let Some(p) = &self.preview else { return ImportCounts::default() };
        let unresolved = self.preview_unresolved();
        let mut counts = ImportCounts { duplicates: p.duplicates, unsupported: p.unsupported, ..Default::default() };
        for (a, lost) in p.records.iter().zip(unresolved) {
            match (a.kind, lost) {
                (Kind::Highlight, false) => counts.highlights += 1,
                (Kind::Highlight, true) => {
                    counts.highlights += 1;
                    counts.unresolved_highlights += 1;
                }
                (Kind::Bookmark, false) => counts.bookmarks += 1,
                (Kind::Bookmark, true) => counts.unresolved_bookmarks += 1,
            }
        }
        counts
    }
    /// Which preview records didn't resolve, by index.
    fn preview_unresolved(&self) -> Vec<bool> {
        let n = self.preview.as_ref().map_or(0, |p| p.records.len());
        let mut unresolved = vec![false; n];
        for e in self.preview_resolved.iter().filter(|e| e.page.is_none()) {
            if let Some(u) = unresolved.get_mut(e.index) {
                *u = true;
            }
        }
        unresolved
    }
    pub fn confirm(&mut self, generation: u64, worker: &Worker) {
        self.confirm_with(generation, &mut |c| worker.send(c));
    }
    fn confirm_with(&mut self, generation: u64, send: &mut dyn FnMut(Command)) {
        if self.importing {
            return;
        }
        let unresolved = self.preview_unresolved();
        if let Some(p) = self.preview.take() {
            for (i, a) in p.records.into_iter().enumerate() {
                if a.kind == Kind::Bookmark && unresolved[i] {
                    continue;
                }
                self.collection.add(a);
            }
            crate::annotations::import::restyle(&mut self.collection, &p.restyles);
            self.save();
            self.resolve_with(generation, send);
        }
    }
}
pub(super) enum Event {
    Close,
    Jump(usize),
    Remove(usize),
    Preview(PathBuf),
    Confirm,
    CancelImport,
    Retry,
    /// Save the editor's note (raw text; blank means no note).
    SaveNote(NoteTarget, String),
    DeleteNote(usize),
    /// Restyle highlight `.0`: what the details sheet now shows picked.
    Style(usize, Style, Color),
    Export,
}
/// What the note editor writes to.
#[derive(Clone)]
pub(super) enum NoteTarget {
    /// A selection that isn't saved yet; saving the note saves it too.
    New(Box<Annotation>),
    /// A saved entry, by index.
    Existing(usize),
}
enum Mode {
    List,
    Detail(usize),
    Import,
    Note(NoteTarget),
}
/// A bookmark's opening words for its row and details, or what stands in
/// for them on a page without text.
fn bookmark_label(opening: &str) -> String {
    let words = opening.split_whitespace().collect::<Vec<_>>().join(" ");
    if words.is_empty() { "A page without text".into() } else { format!("{words}…") }
}
fn format_page_status(screen_page: usize, numbering: PageNumbering<'_>) -> String {
    match numbering.mode {
        PageNumbers::Book => numbering.point_label(screen_page).map(|l| format!("p. {l}")).unwrap_or_default(),
        PageNumbers::Screen => {
            if numbering.map.publisher
                && let Some(label) = numbering.map.format_page(screen_page)
            {
                format!("p. {} (book {})", screen_page + 1, label)
            } else {
                format!("p. {}", screen_page + 1)
            }
        }
    }
}
/// The import preview's status: what is new by kind, what was found
/// before, and what won't show on a page or isn't imported.
fn import_summary(c: &ImportCounts) -> String {
    let count = |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
    let mut text = format!(
        "New: {}, {} · {} already imported · {} unresolved · {} unsupported",
        count(c.highlights, "highlight", "highlights"),
        count(c.bookmarks, "bookmark", "bookmarks"),
        c.duplicates,
        c.unresolved_highlights + c.unresolved_bookmarks,
        c.unsupported,
    );
    // One paragraph after the counts, so the text stays clear of the
    // Confirm button on 6" screens in landscape.
    text.push_str("\n\n");
    if c.unresolved_highlights > 0 {
        text.push_str("Unresolved highlights are imported without a page. ");
    }
    if c.unresolved_bookmarks > 0 {
        text.push_str("Unresolved bookmarks are left out. ");
    }
    text.push_str("One-way import. KOReader files stay untouched.");
    text
}
/// The Notes list's filter segments, in order.
const FILTERS: [&str; 3] = ["All", "Highlights", "Bookmarks"];
pub(super) struct View {
    top: TopBar,
    list: List,
    pager: Pager,
    /// All · Highlights · Bookmarks; hidden for a tapped overlap subset.
    filter: Segmented,
    /// Colour screens: one chip per colour below the filter, hidden with it.
    chips: Option<Segmented>,
    /// The picked chip: only highlights of this colour are listed.
    chip: Option<Color>,
    /// A highlight's details: its style, and (colour screens) its colour.
    styles: Segmented,
    colors: Option<Segmented>,
    ids: Vec<usize>,
    /// True when opened for a tapped overlap subset rather than the full list.
    subset: bool,
    mode: Mode,
    import: Button,
    export: Button,
    primary: Button,
    remove: Button,
    retry: Button,
    edit_note: Button,
    delete_note: Button,
    save_note: Button,
    cancel_note: Button,
    field: TextField,
    note: TextArea,
    keyboard: Keyboard,
    screen: Rect,
    body: Rect,
    /// The list's rows: below the filter, down to the export status line.
    list_rect: Rect,
    row_h: i32,
    /// The page shown when the list opened: the list starts near it.
    here: Option<usize>,
    /// A bookmark's details text; a highlight's ends above its style rows.
    detail_body: Rect,
    highlight_body: Rect,
    detail_pages: Vec<String>,
    preview_path: Option<PathBuf>,
}
impl View {
    /// The Notes list, or (`ids`) just the highlights under a tap. It opens
    /// on the pager page holding the entry nearest page `here`. A `color`
    /// screen also picks and filters by colour.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        t: &Theme,
        screen: Rect,
        state: &State,
        numbering: PageNumbering<'_>,
        ids: Option<Vec<usize>>,
        here: Option<usize>,
        layouts: &[KeyboardLayout],
        color: bool,
    ) -> Self {
        let mut top = TopBar::new("Notes", true);
        top.place(screen, t);
        let mut pager = Pager::new(1);
        pager.place(Rect::new(t.margin, screen.bottom() - t.mm(11.0), screen.w - 2 * t.margin, t.mm(11.0)), t);
        let gap = t.mm(3.0);
        let width = (screen.w - 2 * t.margin - gap) / 2;
        let left = |y| Rect::new(t.margin, y, width, t.target);
        let right = |y| Rect::new(screen.w - t.margin - width, y, width, t.target);
        let mut import = Button::new("Import from KOReader", ButtonKind::Secondary);
        import.place(left(t.top_bar + t.mm(2.0)), t);
        let mut export = Button::new("Export", ButtonKind::Secondary);
        export.place(right(t.top_bar + t.mm(2.0)), t);
        let mut primary = Button::new("Jump to passage", ButtonKind::Primary);
        let mut remove = Button::new("Remove", ButtonKind::Secondary);
        let y = pager.rect().y - t.target - gap;
        primary.place(left(y), t);
        remove.place(right(y), t);
        let mut edit_note = Button::new("Add note", ButtonKind::Secondary);
        let mut delete_note = Button::new("Delete note", ButtonKind::Secondary);
        let note_y = y - t.target - gap;
        edit_note.place(left(note_y), t);
        delete_note.place(right(note_y), t);
        let mut save_note = Button::new("Save", ButtonKind::Primary);
        let mut cancel_note = Button::new("Cancel", ButtonKind::Secondary);
        save_note.place(left(y), t);
        cancel_note.place(right(y), t);
        let mut retry = Button::new("Retry saving", ButtonKind::Secondary);
        retry.place(import.rect(), t);
        let body = Rect::new(
            t.margin,
            import.rect().bottom() + gap,
            screen.w - 2 * t.margin,
            y - import.rect().bottom() - t.mm(5.0),
        );
        let detail_body = Rect { h: note_y - body.y - t.mm(2.0), ..body };
        let row = |y| Rect::new(t.margin, y, body.w, t.target);
        let icons = Style::ALL.iter().map(|&s| Segment::Icon(style_icon(s))).collect();
        let mut styles = Segmented::new(icons, 0);
        styles.place(row(note_y - t.target - gap));
        let swatches = || Color::ALL.iter().map(|c| Segment::Swatch(c.tint())).collect();
        let colors = color.then(|| {
            let mut colors = Segmented::new(swatches(), 0);
            colors.place(row(styles.rect().y - t.target - gap));
            colors
        });
        let rows_top = colors.as_ref().unwrap_or(&styles).rect().y;
        let highlight_body = Rect { h: rows_top - body.y - t.mm(2.0), ..body };
        let mut filter = Segmented::texts(&FILTERS, 0);
        filter.place(row(body.y));
        let chips = color.then(|| {
            let mut chips = Segmented::new(swatches(), Color::ALL.len());
            chips.place(row(filter.rect().bottom() + t.mm(2.0)));
            chips
        });
        let mut field = TextField::new("KOReader metadata path");
        field.place(Rect::new(t.margin, body.y, body.w, t.target));
        if let Some(w) = &state.service {
            field.edit(&TextInput::Insert(
                w.book.path.with_extension("sdr").join("metadata.epub.lua").display().to_string(),
            ));
        }
        let mut keyboard = Keyboard::new(layouts);
        keyboard.place(screen, t);
        let mut v = Self {
            top,
            list: List::new(vec![]),
            pager,
            ids: vec![],
            subset: ids.is_some(),
            mode: Mode::List,
            import,
            export,
            primary,
            remove,
            retry,
            edit_note,
            delete_note,
            save_note,
            cancel_note,
            field,
            note: TextArea::new("Write a note", NOTE_LIMIT),
            keyboard,
            screen,
            body,
            list_rect: Rect::default(),
            row_h: t.row2,
            here,
            detail_body,
            highlight_body,
            detail_pages: vec![],
            preview_path: None,
            filter,
            chips,
            chip: None,
            styles,
            colors,
        };
        v.place_list(t);
        v.refresh(state, numbering, ids);
        v.show_here(state);
        v
    }
    /// The rows' area: under the filter (or right under the buttons for a
    /// subset, which has none), leaving room for the export status line,
    /// whose path can wrap once.
    fn place_list(&mut self, t: &Theme) {
        let above = self.chips.as_ref().unwrap_or(&self.filter).rect();
        let top = if self.subset { self.body.y } else { above.bottom() + t.mm(3.0) };
        let bottom = self.pager.rect().y - 2 * t.small.line_height() as i32 - t.mm(2.0);
        self.list_rect = Rect::new(self.body.x, top, self.body.w, bottom - top);
    }
    /// Turns the list to the pager page holding the entry nearest the page
    /// the list was opened from: the last one starting on or before it, or
    /// else the first after it.
    fn show_here(&mut self, state: &State) {
        let pages = state.pages();
        let located: Vec<(usize, usize)> =
            self.ids.iter().enumerate().filter_map(|(k, &i)| pages.get(i).copied().flatten().map(|p| (k, p))).collect();
        let row = self.here.and_then(|here| {
            located.iter().rev().find(|(_, p)| *p <= here).or_else(|| located.first()).map(|(k, _)| *k)
        });
        let page = self.list.paging().page_of(row.unwrap_or(0));
        self.pager.set(page, self.list.paging().pages());
        self.list.page = self.pager.page;
    }
    /// Back to the full list after an entry was removed (indices shifted, so
    /// a tapped overlap subset no longer applies), keeping the filter.
    pub fn after_remove(&mut self, state: &State, numbering: PageNumbering<'_>, t: &Theme) {
        self.subset = false;
        self.place_list(t);
        self.mode = Mode::List;
        self.refresh(state, numbering, None);
    }
    /// The details text's area: a highlight's ends above its style rows.
    fn detail_body(&self, kind: Kind) -> Rect {
        if kind == Kind::Highlight { self.highlight_body } else { self.detail_body }
    }
    pub fn detail(&mut self, index: usize) {
        self.mode = Mode::Detail(index);
        self.detail_pages.clear();
        self.pager.set(0, 1);
    }
    /// Opens the note editor with the keyboard up.
    pub fn edit_note(&mut self, target: NoteTarget, state: &State, t: &Theme) {
        let current = match &target {
            NoteTarget::New(a) => a.note.clone(),
            NoteTarget::Existing(i) => state.collection.records.get(*i).and_then(|a| a.note.clone()),
        };
        self.note.set_value(current.as_deref().unwrap_or(""));
        self.mode = Mode::Note(target);
        self.field.focused = false;
        self.focus_note(true, t);
    }
    fn focus_note(&mut self, focused: bool, t: &Theme) {
        self.note.focused = focused;
        self.keyboard.set_submit(if focused { "Save" } else { "" });
        self.keyboard.place(self.screen, t);
        self.keyboard.visible = focused;
    }
    /// The note editor is open; it survives sleep so typed text isn't lost.
    pub fn editing_note(&self) -> bool {
        matches!(self.mode, Mode::Note(_))
    }
    #[cfg(test)]
    pub fn row_subs(&self) -> Vec<Option<&str>> {
        self.list.rows.iter().map(|r| r.sub.as_deref()).collect()
    }
    /// Refreshes after a worker reply. A view opened for a tapped overlap
    /// keeps that subset; the full list refreshes from the whole collection so
    /// opening it while highlights are still loading populates once ready.
    pub fn refresh_keep(&mut self, state: &State, numbering: PageNumbering<'_>) {
        let ids =
            self.subset.then(|| self.ids.iter().copied().filter(|i| *i < state.collection.records.len()).collect());
        self.refresh(state, numbering, ids);
    }
    pub fn refresh(&mut self, state: &State, numbering: PageNumbering<'_>, ids: Option<Vec<usize>>) {
        self.detail_pages.clear();
        let records = &state.collection.records;
        let kind = match self.filter.selected {
            1 => Some(Kind::Highlight),
            2 => Some(Kind::Bookmark),
            _ => None,
        };
        self.ids = ids.unwrap_or_else(|| {
            state
                .ordered()
                .into_iter()
                .filter(|&i| kind.is_none_or(|k| records.get(i).is_some_and(|a| a.kind == k)))
                .filter(|&i| self.chip.is_none_or(|c| records.get(i).is_some_and(|a| a.color == c)))
                .collect()
        });
        let pages = state.pages();
        self.list.rows = self
            .ids
            .iter()
            .filter_map(|i| {
                state.collection.records.get(*i).map(|a| {
                    // A fresh resolution batch clears earlier results; until it
                    // finishes, no row is known to be unresolved.
                    let status = if state.resolving {
                        "Locating…".to_string()
                    } else if let Some(page) = pages.get(*i).copied().flatten() {
                        format_page_status(page, numbering)
                    } else {
                        "Unresolved".to_string()
                    };
                    let one_line = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
                    let mut chapter = a.chapter.trim().to_string();
                    if a.note.is_some() && chapter.chars().count() > 24 {
                        // Keep a long chapter title from hiding the note.
                        chapter = format!("{}…", chapter.chars().take(24).collect::<String>().trim_end());
                    }
                    let mut sub: Vec<String> = [chapter, status].into_iter().filter(|s| !s.is_empty()).collect();
                    if let Some(note) = a.note.as_deref() {
                        sub.push(format!("Note: {}", one_line(note)));
                    }
                    let (icon, label) = match a.kind {
                        Kind::Highlight => (style_icon(a.style), one_line(&a.quotation)),
                        Kind::Bookmark => (Icon::BookmarkFilled, bookmark_label(&a.quotation)),
                    };
                    let mut row = Row::new(label).icon(icon);
                    if !sub.is_empty() {
                        row = row.sub(sub.join(" · "));
                    }
                    if a.kind == Kind::Highlight && self.colors.is_some() {
                        row.swatch = Some(a.color.tint());
                    }
                    row
                })
            })
            .collect();
        self.list.place(self.list_rect, self.row_h, 0);
        if matches!(self.mode, Mode::List) {
            self.pager.set(self.pager.page, self.list.paging().pages());
        }
    }
    /// The editor's quotation line, note box and (with the keyboard hidden)
    /// Save · Cancel row. A short screen with the keyboard up drops the
    /// quotation to keep room for typing; the keyboard's Save key saves.
    fn note_layout(&self, t: &Theme) -> (Option<Rect>, Rect) {
        let top = self.top.rect().bottom() + t.mm(3.0);
        let bottom = if self.keyboard.visible { self.keyboard.rect().y } else { self.save_note.rect().y } - t.mm(3.0);
        let excerpt_h = 2 * t.small.line_height() as i32;
        let w = self.screen.w - 2 * t.margin;
        if !self.keyboard.visible || bottom - top >= excerpt_h + t.mm(28.0) {
            let area_y = top + excerpt_h + t.mm(3.0);
            (Some(Rect::new(t.margin, top, w, excerpt_h)), Rect::new(t.margin, area_y, w, bottom - area_y))
        } else {
            (None, Rect::new(t.margin, top, w, bottom - top))
        }
    }
    pub fn draw(&mut self, cx: &mut DrawCx, state: &State, numbering: PageNumbering<'_>) {
        let t = cx.theme;
        cx.canvas.fill(PAPER);
        self.top.title = if self.editing_note() { "Note" } else { "Notes" }.into();
        self.top.draw(cx);
        match &self.mode {
            Mode::List => {
                self.import.enabled = state.ready && !state.pending && !state.resolving;
                if state.save_error.is_some() && state.ready {
                    self.retry.draw(cx);
                } else {
                    self.import.draw(cx);
                }
                self.export.label = if state.exporting { "Exporting…" } else { "Export" }.into();
                self.export.enabled = state.can_export();
                self.export.draw(cx);
                if !self.subset {
                    self.filter.draw(cx);
                    if let Some(chips) = &mut self.chips {
                        chips.selected =
                            self.chip.and_then(|c| Color::ALL.iter().position(|&x| x == c)).unwrap_or(Color::ALL.len());
                        chips.draw(cx);
                    }
                }
                self.list.page = self.pager.page;
                self.list.draw(cx);
                self.pager.draw(cx);
                if self.ids.is_empty() {
                    let empty = match (self.chip, self.filter.selected) {
                        (Some(c), _) => format!("No {} highlights", c.name().to_lowercase()),
                        (None, 1) => "No highlights yet".into(),
                        (None, 2) => "No bookmarks yet".into(),
                        _ => "No highlights or bookmarks yet".into(),
                    };
                    cx.paragraph(
                        state.load_error.as_deref().unwrap_or(if state.ready { &empty } else { "Loading notes…" }),
                        t.body,
                        self.list_rect,
                        HAlign::Left,
                    );
                }
                // The latest export stays visible (with its full path) below
                // the list, apart from saving and import messages.
                let status = match &state.export_result {
                    Some(Ok(path)) => Some(format!("Exported to {}", path.display())),
                    Some(Err(e)) => Some(format!("Couldn't export: {e}")),
                    None => None,
                };
                if let Some(status) = status {
                    let r = Rect::new(
                        t.margin,
                        self.list_rect.bottom() + t.mm(1.0),
                        self.list_rect.w,
                        self.pager.rect().y - self.list_rect.bottom() - t.mm(1.0),
                    );
                    cx.paragraph(&status, t.small.gray(INK2), r, HAlign::Left);
                }
            }
            &Mode::Detail(index) => {
                if let Some(a) = state.collection.records.get(index) {
                    if self.detail_pages.is_empty() {
                        let page =
                            state.pages().get(index).copied().flatten().map(|p| format_page_status(p, numbering));
                        let place: Vec<&str> = [Some(a.chapter.trim()), page.as_deref()]
                            .into_iter()
                            .flatten()
                            .filter(|s| !s.is_empty())
                            .collect();
                        let mut header = place.join(" · ");
                        if !header.is_empty() {
                            header.push('\n');
                        }
                        let text = format!(
                            "{header}{}\n\n{}{}{}",
                            crate::annotations::created_local(&a.created),
                            match a.kind {
                                Kind::Highlight => a.quotation.clone(),
                                Kind::Bookmark => format!("Bookmark · {}", bookmark_label(&a.quotation)),
                            },
                            a.note.as_ref().map(|_| "\n\nNote\n").unwrap_or(""),
                            a.note.as_deref().unwrap_or("")
                        );
                        let body = self.detail_body(a.kind);
                        self.detail_pages = cx.text.pages(&text, t.body, body.w, body.h);
                    }
                    self.pager.set(self.pager.page, self.detail_pages.len());
                    if let Some(text) = self.detail_pages.get(self.pager.page) {
                        cx.paragraph(text, t.body, self.detail_body(a.kind), HAlign::Left);
                    }
                    if a.kind == Kind::Highlight {
                        let style = Style::ALL.iter().position(|&s| s == a.style).unwrap_or(0);
                        let color = Color::ALL.iter().position(|&c| c == a.color).unwrap_or(0);
                        for (row, selected) in [(Some(&mut self.styles), style), (self.colors.as_mut(), color)] {
                            let Some(row) = row else { continue };
                            row.selected = selected;
                            // Like notes, nothing saves while loading or saving.
                            row.disabled = if state.can_save() {
                                vec![]
                            } else {
                                (0..row.items.len()).filter(|&i| i != selected).collect()
                            };
                            row.draw(cx);
                        }
                    }
                    self.primary.label =
                        if a.kind == Kind::Bookmark { "Jump to page" } else { "Jump to passage" }.into();
                    self.primary.enabled = state.resolved.iter().any(|e| e.index == index && e.page.is_some());
                    self.primary.draw(cx);
                    self.remove.enabled = !state.pending;
                    self.remove.draw(cx);
                    self.edit_note.label = if a.note.is_some() { "Edit note" } else { "Add note" }.into();
                    self.edit_note.enabled = state.ready;
                    self.edit_note.draw(cx);
                    if a.note.is_some() {
                        self.delete_note.enabled = state.can_save();
                        self.delete_note.draw(cx);
                    }
                    self.pager.draw(cx);
                }
            }
            Mode::Import => {
                self.field.draw(cx);
                let stale = self.preview_path.as_ref().is_none_or(|p| p != std::path::Path::new(self.field.value()));
                let status = if state.importing {
                    "Reading and validating…".into()
                } else if let Some(e) = &state.import_error {
                    format!("Couldn't preview this import: {e}\n\nPreview again to continue.")
                } else if state.preview.is_some() && stale {
                    "The path changed. Preview the new file to see what it contains.".into()
                } else if state.preview.is_some() {
                    import_summary(&state.preview_counts())
                } else {
                    "Choose a metadata.epub.lua file and preview the import.".into()
                };
                cx.paragraph(
                    &status,
                    t.body,
                    Rect { y: self.body.y + t.target + t.mm(4.0), h: self.body.h - t.target - t.mm(4.0), ..self.body },
                    HAlign::Left,
                );
                self.primary.label = if state.preview.is_some()
                    && self.preview_path.as_ref().is_some_and(|p| p == std::path::Path::new(self.field.value()))
                {
                    "Confirm import"
                } else {
                    "Preview import"
                }
                .into();
                self.primary.enabled = !state.importing && !state.pending && !state.resolving;
                self.primary.draw(cx);
                self.keyboard.draw(cx);
            }
            Mode::Note(target) => {
                let quotation = match target {
                    NoteTarget::New(a) => a.quotation.as_str(),
                    NoteTarget::Existing(i) => state.collection.records.get(*i).map_or("", |a| a.quotation.as_str()),
                };
                let (excerpt, area) = self.note_layout(t);
                if let Some(r) = excerpt {
                    let text = if self.note.full() {
                        format!("A note can hold up to {NOTE_LIMIT} characters.")
                    } else {
                        format!("“{}”", quotation.split_whitespace().collect::<Vec<_>>().join(" "))
                    };
                    cx.paragraph(&text, t.small.gray(INK2), r, HAlign::Left);
                }
                self.note.place(area);
                self.note.draw(cx);
                if !self.keyboard.visible {
                    self.save_note.draw(cx);
                    self.cancel_note.draw(cx);
                }
                self.keyboard.draw(cx);
            }
        }
    }
    /// Text input for the import path or the note. Returns whether it was
    /// consumed and, for the note's Save key, the save request.
    pub fn input(&mut self, input: &TextInput) -> (bool, Option<Event>) {
        match &self.mode {
            Mode::Import if self.field.focused => {
                match input {
                    TextInput::Dismiss | TextInput::Submit => {
                        self.field.focused = false;
                        self.keyboard.visible = false;
                    }
                    _ => {
                        self.field.edit(input);
                    }
                }
                (true, None)
            }
            Mode::Note(target) if self.note.focused => {
                match input {
                    TextInput::Submit => {
                        return (true, Some(Event::SaveNote(target.clone(), self.note.value().into())));
                    }
                    TextInput::Dismiss => {
                        self.note.focused = false;
                        self.keyboard.visible = false;
                    }
                    _ => {
                        self.note.edit(input);
                    }
                }
                (true, None)
            }
            _ => (false, None),
        }
    }
    /// Leaves the note editor: back to the entry's details, or (for a new
    /// highlight) the caller closes the view.
    pub fn close_note(&mut self, t: &Theme) {
        if let Mode::Note(NoteTarget::Existing(i)) = self.mode {
            self.focus_note(false, t);
            self.detail(i);
        }
    }
    /// Pages the list as a swipe would. Swipes don't page an entry's
    /// details, so buttons don't either.
    pub fn on_key(&mut self, key: crate::platform::KeyAction) -> bool {
        if self.keyboard.visible || !matches!(self.mode, Mode::List) {
            return false;
        }
        let Some(page) = self.pager.on_key(key) else { return false };
        self.list.page = page;
        true
    }
    pub fn gesture(&mut self, g: &Gesture, state: &State, numbering: PageNumbering<'_>, t: &Theme) -> Option<Event> {
        if self.keyboard.visible {
            if let Some(i) = self.keyboard.on_gesture(g, t) {
                return self.input(&i).1;
            }
            return None;
        }
        if self.top.on_gesture(g) {
            return match &self.mode {
                Mode::List => Some(Event::Close),
                Mode::Import => {
                    self.mode = Mode::List;
                    Some(Event::CancelImport)
                }
                Mode::Detail(_) => {
                    // Back to the list page the entry was opened from.
                    self.mode = Mode::List;
                    self.pager.set(self.list.page, self.list.paging().pages());
                    None
                }
                Mode::Note(NoteTarget::New(_)) => Some(Event::Close),
                Mode::Note(NoteTarget::Existing(_)) => {
                    self.close_note(t);
                    None
                }
            };
        }
        match &self.mode {
            Mode::List => {
                if state.save_error.is_some() && state.ready && self.retry.on_gesture(g) {
                    return Some(Event::Retry);
                }
                if self.import.on_gesture(g) {
                    self.mode = Mode::Import;
                    self.preview_path = Some(self.field.value().into());
                    return Some(Event::Preview(self.field.value().into()));
                }
                if self.export.on_gesture(g) {
                    return Some(Event::Export);
                }
                if !self.subset && self.filter.on_gesture(g).is_some() {
                    // A colour chip lists highlights: any other kind clears it.
                    if self.filter.selected != 1 {
                        self.chip = None;
                    }
                    self.refresh(state, numbering, None);
                    self.show_here(state);
                    return None;
                }
                if let Some(chips) = self.chips.as_mut().filter(|_| !self.subset)
                    && let Some(i) = chips.tapped(g)
                {
                    let picked = Color::ALL[i];
                    self.chip = (self.chip != Some(picked)).then_some(picked);
                    if self.chip.is_some() {
                        self.filter.selected = 1;
                    }
                    self.refresh(state, numbering, None);
                    self.show_here(state);
                    return None;
                }
                self.pager.on_gesture(g);
                if let Gesture::Swipe { dir, .. } = g {
                    self.pager.on_swipe(*dir);
                }
                self.list.page = self.pager.page;
                if let Some(ListEvent::Tapped(i)) = self.list.on_gesture(g) {
                    self.detail(self.ids[i]);
                }
            }
            &Mode::Detail(i) => {
                self.pager.on_gesture(g);
                if self.primary.on_gesture(g) {
                    return Some(Event::Jump(i));
                }
                if self.remove.on_gesture(g) {
                    return Some(Event::Remove(i));
                }
                if self.edit_note.on_gesture(g) {
                    self.edit_note(NoteTarget::Existing(i), state, t);
                }
                let noted = state.collection.records.get(i).is_some_and(|a| a.note.is_some());
                if noted && self.delete_note.on_gesture(g) {
                    return Some(Event::DeleteNote(i));
                }
                if let Some(a) =
                    state.collection.records.get(i).filter(|a| a.kind == Kind::Highlight && state.can_save())
                {
                    // As drawn: tapping the current choice changes nothing.
                    self.styles.selected = Style::ALL.iter().position(|&s| s == a.style).unwrap_or(0);
                    if let Some(row) = &mut self.colors {
                        row.selected = Color::ALL.iter().position(|&c| c == a.color).unwrap_or(0);
                    }
                    if let Some(s) = self.styles.on_gesture(g) {
                        return Some(Event::Style(i, Style::ALL[s], a.color));
                    }
                    if let Some(c) = self.colors.as_mut().and_then(|row| row.on_gesture(g)) {
                        return Some(Event::Style(i, a.style, Color::ALL[c]));
                    }
                }
            }
            Mode::Import => {
                if self.field.on_gesture(g) {
                    self.field.focused = true;
                    self.keyboard.visible = true;
                }
                if self.primary.on_gesture(g) {
                    return Some(
                        if state.preview.is_some()
                            && self.preview_path.as_ref().is_some_and(|p| p == std::path::Path::new(self.field.value()))
                        {
                            Event::Confirm
                        } else {
                            self.preview_path = Some(self.field.value().into());
                            Event::Preview(self.field.value().into())
                        },
                    );
                }
            }
            Mode::Note(target) => {
                let target = target.clone();
                if self.note.on_gesture(g) {
                    self.focus_note(true, t);
                }
                if self.save_note.on_gesture(g) {
                    return Some(Event::SaveNote(target, self.note.value().into()));
                }
                if self.cancel_note.on_gesture(g) {
                    return match target {
                        NoteTarget::New(_) => Some(Event::Close),
                        NoteTarget::Existing(_) => {
                            self.close_note(t);
                            None
                        }
                    };
                }
            }
        }
        None
    }
}
pub(super) struct ExtendBar {
    buttons: Vec<Button>,
    rect: Rect,
    /// The current touch started on the bar (and not on a selection handle).
    owns: bool,
}
impl ExtendBar {
    pub fn new(t: &Theme, screen: Rect) -> Self {
        let rect = screen.split_bottom(t.mm(13.0)).0;
        let gap = t.mm(2.0);
        let w = (rect.w - 2 * t.margin - 3 * gap) / 4;
        let buttons = ["Previous", "Next", "Done", "Cancel"]
            .into_iter()
            .enumerate()
            .map(|(i, label)| {
                let mut b = Button::new(label, ButtonKind::Secondary);
                b.place(Rect::new(t.margin + i as i32 * (w + gap), rect.y, w, t.target), t);
                b
            })
            .collect();
        Self { buttons, rect, owns: false }
    }
    pub fn draw(&mut self, cx: &mut DrawCx, page: usize, pages: usize, busy: bool) {
        cx.fill(self.rect, PAPER);
        self.buttons[0].enabled = page > 0 && !busy;
        self.buttons[1].enabled = page + 1 < pages && !busy;
        // Done waits for the passage's text, which the passage bar acts on.
        self.buttons[2].enabled = !busy;
        for b in &self.buttons {
            b.draw(cx);
        }
    }
    /// Returns whether the bar owns this touch. Ownership is decided by where
    /// the touch starts, so a drag that began on a selection handle (which
    /// takes priority over the buttons under it) is never swallowed on its way
    /// through the strip, and a touch that began on the bar never reaches the
    /// selection.
    pub fn gesture(&mut self, g: &Gesture, on_handle: bool) -> (bool, Option<usize>) {
        if let Gesture::Down(p) = *g {
            self.owns = self.rect.contains(p) && !on_handle;
        }
        if !self.owns {
            return (false, None);
        }
        if g.ends_touch() {
            self.owns = false;
        }
        let e = self.buttons.iter_mut().position(|b| b.on_gesture(g));
        (true, e)
    }
}

#[cfg(test)]
mod tests;
