//! Touches, keys and text input on the Notes overlay.

use super::*;

impl View {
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
                if let Some(ListEvent::Tapped(i)) = self.list.on_gesture(g)
                    && let Some(&index) = self.ids.get(i)
                {
                    self.detail(index);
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
