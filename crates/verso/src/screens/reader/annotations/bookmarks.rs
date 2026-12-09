//! The page bookmarks: which a page has, and toggling them.

use super::*;

impl State {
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
    /// Whether `page` shows the bookmark mark.
    pub fn bookmarked(&self, page: usize) -> bool {
        self.bookmark_indices(page).next().is_some()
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
    ) -> Result<Toggle, Cow<'static, str>> {
        self.toggle_with(generation, page, confirmed, &mut |c| worker.send(c))
    }
    pub(super) fn toggle_with(
        &mut self,
        generation: u64,
        page: usize,
        confirmed: bool,
        send: &mut dyn FnMut(Command),
    ) -> Result<Toggle, Cow<'static, str>> {
        if !self.can_toggle() {
            return Err(not_ready(self.l10n));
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
    pub(super) fn remove_resolved(&mut self, indices: &[usize]) {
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
            Err(e) => return Some(self.l10n.fmt("notes-bookmark-error", &[("error", e.as_str().into())])),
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
}
