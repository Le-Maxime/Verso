//! Markdown export and the KOReader import.

use super::*;

impl State {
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
                let book_page = p.and_then(|p| page_map.format_page(p));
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
    /// Saves the bulk-imported page bookmarks the resolution just placed at
    /// their opening words, and removes the ones whose position isn't in the
    /// book (their import identity stays, so they aren't imported again).
    /// The resolution stays valid: bookmarks aren't painted.
    pub(super) fn place_imported(&mut self, openings: Vec<(usize, Opening)>) {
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
        self.removed.extend(lost);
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
    pub(super) fn confirm_with(&mut self, generation: u64, send: &mut dyn FnMut(Command)) {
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

/// The import preview's status: what is new by kind, what was found
/// before, and what won't show on a page or isn't imported.
pub(super) fn import_summary(c: &ImportCounts) -> String {
    if crate::i18n::is_ru() {
        let hl = crate::i18n::ru_plural(c.highlights, "выделение", "выделения", "выделений");
        let bm = crate::i18n::ru_plural(c.bookmarks, "закладка", "закладки", "закладок");
        let mut text = format!(
            "Новые: {} {hl}, {} {bm} · {} уже импортировано · {} не сопоставлено · {} не поддерживается",
            c.highlights,
            c.bookmarks,
            c.duplicates,
            c.unresolved_highlights + c.unresolved_bookmarks,
            c.unsupported,
        );
        text.push_str("\n\n");
        if c.unresolved_highlights > 0 {
            text.push_str("Несопоставленные выделения будут импортированы без страницы. ");
        }
        if c.unresolved_bookmarks > 0 {
            text.push_str("Несопоставленные закладки будут пропущены. ");
        }
        text.push_str("Односторонний импорт. Файлы KOReader не изменяются.");
        return text;
    }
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
