//! Adding, changing and removing entries.

use super::*;

impl State {
    /// True when a new highlight or note can be saved now.
    pub fn can_save(&self) -> bool {
        self.ready && !self.pending
    }
    /// Adds a highlight (with any note) and starts saving it; the caller
    /// starts a fresh resolution. Nothing changes when saving can't start.
    pub fn add(&mut self, annotation: Annotation) -> Result<(), Cow<'static, str>> {
        if !self.can_save() {
            return Err(not_ready(self.l10n));
        }
        self.collection.add(annotation);
        self.save();
        Ok(())
    }
    /// Gives entry `index` a new note (`None` deletes it, keeping the
    /// highlight) and starts saving. The edit is a new record in the same
    /// place, so the current resolution stays valid. Ok(false): unchanged.
    pub fn set_note(&mut self, index: usize, note: Option<String>) -> Result<bool, Cow<'static, str>> {
        if !self.can_save() {
            return Err(not_ready(self.l10n));
        }
        let Some(old) = self.collection.records.get(index) else {
            return Err(self.l10n.t("notes-highlight-missing"));
        };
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
    ) -> Result<bool, Cow<'static, str>> {
        self.set_style_with(index, style, color, generation, &mut |c| worker.send(c))
    }
    pub(super) fn set_style_with(
        &mut self,
        index: usize,
        style: Style,
        color: Color,
        generation: u64,
        send: &mut dyn FnMut(Command),
    ) -> Result<bool, Cow<'static, str>> {
        if !self.can_save() {
            return Err(not_ready(self.l10n));
        }
        let Some(old) = self.collection.records.get(index).filter(|a| a.kind == Kind::Highlight) else {
            return Err(self.l10n.t("notes-highlight-missing"));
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
    pub(super) fn remove_with(&mut self, index: usize, generation: u64, send: &mut dyn FnMut(Command)) -> bool {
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
}
