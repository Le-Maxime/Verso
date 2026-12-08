//! `impl Screen`: drawing, input and the worker's replies.

use super::*;

impl Screen for Dictionaries {
    fn draw(&mut self, cx: &mut DrawCx) {
        self.top.draw(cx);
        if let Some(editor) = &self.editor {
            editor.input.draw(cx);
            let hint = if matches!(editor.field, Field::Languages(_)) {
                "Language codes, separated by commas: en, ru, fr. Empty clears them. Assigning a language moves it from its previous set."
            } else if matches!(editor.field, Field::New) {
                "New sets start with every dictionary off. Turn them on in the order you want them tried."
            } else {
                "Choose a name for this dictionary set."
            };
            cx.paragraph(hint, cx.theme.small.gray(INK2), editor.hint, HAlign::Left);
            editor.cancel.draw(cx);
            editor.save.draw(cx);
            editor.keyboard.draw(cx);
            return;
        }
        self.list.draw(cx);
        if matches!(self.view, View::Sets) {
            let items = self.sets_rows();
            let page = self.list.paging().range(self.list.page);
            for (k, i) in page.enumerate() {
                if let Some(SetsRow::Heading(heading)) = items.get(i) {
                    let r = Rect::new(
                        self.list_rect.x,
                        self.list_rect.y + k as i32 * cx.theme.row2,
                        self.list_rect.w,
                        cx.theme.row2,
                    );
                    // Nearer the line below it, which starts its section.
                    let line = r.split_top(r.h * 2 / 5).1;
                    cx.line(heading, cx.theme.small.weight(Weight::SemiBold).gray(INK2), line, HAlign::Left);
                }
            }
        }
        for button in &self.toolbar {
            button.draw(cx);
        }
        self.pager.draw(cx);
        let card = matches!(self.view, View::Card);
        let note = if card {
            "The card opens at the size you last left it: the expand button beside × switches it. \
             In landscape, the bottom means the right side."
        } else if self.pending {
            "Checking dictionaries…"
        } else if !self.warnings.is_empty() {
            "Some folders or preferences had problems. Tap here for details."
        } else if matches!(self.view, View::WordForms) {
            "Used to find base forms when a dictionary has no entry for a word. Tap a row for details."
        } else if matches!(self.view, View::Set(_)) && self.list.rows.is_empty() {
            "No dictionaries found. Add a folder or copy StarDict files into Verso’s dictionaries folder."
        } else if matches!(self.view, View::Set(_)) {
            "Lookups try the numbered dictionaries in order. Tap a circle to turn one on or off."
        } else {
            "Changes save immediately. Tap a row to manage it."
        };
        cx.paragraph(note, cx.theme.small.gray(INK2), self.note, HAlign::Left);
        if !card {
            self.rescan.enabled = !self.pending;
            self.rescan.draw(cx);
            self.folders.draw(cx);
        }
        if let Some(details) = &mut self.details {
            details.draw(cx);
        }
        if let Some(confirm) = &self.confirm {
            confirm.draw(cx);
        }
        if let Some(install) = &self.install {
            install.draw(cx);
        }
    }
    fn on_key(&mut self, key: crate::platform::KeyAction, cx: &mut EventCx) -> Action {
        if self.install.is_some() || self.confirm.is_some() || self.editor.is_some() {
            return Action::None;
        }
        if let Some(details) = &mut self.details {
            details.on_key(key, cx);
        } else if let Some(page) = self.pager.on_key(key) {
            self.list.page = page;
            cx.redraw();
        }
        Action::None
    }

    fn on_gesture(&mut self, g: Gesture, cx: &mut EventCx) -> Action {
        cx.redraw();
        if let Some(install) = &mut self.install {
            match install.on_gesture(&g) {
                Some(true) => {
                    let job = install.job();
                    self.install = None;
                    let (updates, waker) = (self.store.updates(), self.waker.clone());
                    return Action::Push(Box::new(UpdateScreen::new(cx.theme, self.screen, updates, waker, job, cx)));
                }
                Some(false) => self.install = None,
                None => {}
            }
            return Action::None;
        }
        if let Some(details) = &mut self.details {
            if details.on_gesture(&g, cx) {
                self.details = None;
            }
            return Action::None;
        }
        if let Some(confirm) = &mut self.confirm {
            match confirm.on_gesture(&g) {
                Some(true) => {
                    let set = self.confirm.take().map(|c| c.target).unwrap_or_default();
                    self.edit(Edit::Delete { set });
                    self.view = View::Sets;
                    self.list.page = 0;
                    self.layout(cx.theme);
                }
                Some(false) => self.confirm = None,
                None => {}
            }
            return Action::None;
        }
        if let Some(editor) = &mut self.editor {
            if editor.keyboard.visible
                && let Some(input) = editor.keyboard.on_gesture_inside(&g, cx.theme)
            {
                if let Some(input) = input {
                    self.on_text_input(&input, cx);
                }
                return Action::None;
            }
            if editor.cancel.on_gesture(&g) || self.top.on_gesture(&g) {
                return self.back(cx.theme);
            }
            if editor.save.on_gesture(&g) {
                self.save_editor(cx);
            } else if editor.input.on_gesture(&g) {
                editor.input.focused = true;
                editor.keyboard.visible = true;
            }
            return Action::None;
        }
        if let Gesture::Tap(p) = g
            && self.note.contains(p)
            && !self.warnings.is_empty()
        {
            self.details =
                Some(Details::from_text(cx.theme, self.screen, "Dictionary problems", self.warnings.join("\n\n")));
            return Action::None;
        }
        if self.top.on_gesture(&g) {
            return self.back(cx.theme);
        }
        if let Some(i) = self.toolbar.iter_mut().position(|b| b.on_gesture(&g)) {
            return self.toolbar(i, cx);
        }
        if !matches!(self.view, View::Card) && self.folders.on_gesture(&g) {
            self.returning = true;
            return Action::Push(Box::new(DictionaryFolders::new(
                cx.theme,
                self.screen,
                self.store.clone(),
                self.waker.clone(),
            )));
        }
        if !self.pending && !matches!(self.view, View::Card) && self.rescan.on_gesture(&g) {
            self.catalog(true);
            self.layout(cx.theme);
        }
        let page = self.pager.page;
        self.pager.on_gesture(&g);
        if let Gesture::Swipe { dir, from, .. } = g
            && self.list_rect.contains(from)
        {
            self.pager.on_swipe(dir);
        }
        if page != self.pager.page {
            self.list.page = self.pager.page;
        }
        match self.list.on_gesture(&g) {
            Some(ListEvent::Tapped(i)) => self.row(i, cx),
            Some(ListEvent::Lead(i)) => self.toggle(i, cx),
            Some(ListEvent::Up(i)) => self.shift(i, true, cx),
            Some(ListEvent::Down(i)) => self.shift(i, false, cx),
            _ => {}
        }
        Action::None
    }
    fn on_text_input(&mut self, input: &TextInput, cx: &mut EventCx) -> bool {
        let Some(editor) = &mut self.editor else { return false };
        match input {
            TextInput::Submit => self.save_editor(cx),
            TextInput::Dismiss => {
                editor.keyboard.visible = false;
                editor.input.focused = false;
            }
            _ => {
                editor.input.edit(input);
            }
        }
        cx.redraw();
        true
    }
    fn busy(&self) -> bool {
        self.pending
    }
    fn on_background(&mut self, cx: &mut EventCx) {
        if self.returning {
            self.returning = false;
            self.catalog(false);
            self.layout(cx.theme);
        }
        if let Some(reply) = self.worker.receive()
            && reply.id == self.request
        {
            self.pending = false;
            self.sets = reply.sets;
            self.unprepared = reply.unprepared;
            // The worker applied the active set to the found dictionaries;
            // missing ones take their saved place and state.
            self.dictionaries = reply.dictionaries.into_iter().map(Item::Found).collect();
            if let Some(set) = self.sets.iter().find(|s| s.id == reply.active_set) {
                self.dictionaries.extend(reply.missing.into_iter().map(|id| Item::Missing {
                    disabled: set.dictionaries.iter().find(|p| p.id == id).is_none_or(|p| p.disabled),
                    id,
                }));
                self.order_items(&reply.active_set);
            }
            self.sources = reply.sources;
            self.warnings = reply.warnings;
            // Only catalog replies list word forms; a lookup reply never reaches here.
            self.word_forms = reply.word_forms;
            self.offer = wants_russian_forms(&self.sets, &self.word_forms)
                .then(|| self.store.updates().offer(RUSSIAN_FORMS))
                .flatten();
            if let Some(error) = reply.change_error {
                cx.toast(error, None);
            }
            if let Some(error) = reply.save_error {
                cx.toast(format!("Couldn’t save dictionary preferences: {error}"), None);
            }
            self.settle_view(cx);
            self.layout(cx.theme);
            cx.redraw();
        }
    }
    fn on_quit(&mut self) -> anyhow::Result<()> {
        self.worker.flush()
    }
}
