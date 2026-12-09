//! Moving between views, and what the toolbar and the rows do.

use super::*;

impl Dictionaries {
    pub(super) fn open(&mut self, view: View, t: &Theme) {
        self.view = view;
        self.list.page = 0;
        // Dictionary actions use the already ordered catalog.
        if matches!(self.view, View::Set(_)) {
            self.catalog(false);
        }
        self.layout(t);
    }
    pub(super) fn back(&mut self, t: &Theme) -> Action {
        if self.editor.take().is_some() {
            self.layout(t);
            return Action::None;
        }
        match self.view.clone() {
            View::Sets => return Action::Pop,
            View::Set(_) | View::WordForms | View::Card => self.open(View::Sets, t),
            View::Dictionary(set, _) | View::Languages(set) => self.open(View::Set(set), t),
        }
        Action::None
    }
    pub(super) fn toolbar(&mut self, index: usize, cx: &mut EventCx) -> Action {
        if matches!(self.view, View::Sets) {
            if index == 0 {
                self.returning = true;
                let store = self.store.clone();
                return Action::Push(Box::new(GetDictionaries::new(cx.theme, self.screen, store, self.waker.clone())));
            }
            self.start_editor(Field::New, String::new(), cx.theme);
            return Action::None;
        }
        let Some(current) = self.current_set() else { return Action::None };
        let (name, languages) = (current.name.clone(), current.languages.join(", "));
        match self.view.clone() {
            View::Set(set) => match index {
                0 => self.start_editor(Field::Rename(set), name, cx.theme),
                1 => self.open(View::Languages(set), cx.theme),
                2 => {
                    let message = format!(
                        "Delete “{name}”? Its dictionary order, on/off choices and languages are removed. \
                         Books that used it switch to the set for their language, or Default."
                    );
                    self.confirm = Some(ConfirmDelete::new(cx.theme, self.screen, set, "Delete set", message));
                }
                _ => {}
            },
            View::Languages(set) => self.start_editor(Field::Languages(set), languages, cx.theme),
            _ => {}
        }
        Action::None
    }
    /// Turns a set's dictionary on (it becomes the last numbered one) or off.
    pub(super) fn toggle(&mut self, index: usize, cx: &mut EventCx) {
        let (View::Set(set), Some(item)) = (self.view.clone(), self.dictionaries.get(index)) else { return };
        let edit = Edit::Disabled { set, dictionary: item.id().into(), disabled: !item.disabled() };
        self.apply(edit, cx);
        self.layout(cx.theme);
    }
    /// Moves a numbered dictionary one place and keeps it in view.
    pub(super) fn shift(&mut self, index: usize, up: bool, cx: &mut EventCx) {
        let (View::Set(set), Some(item)) = (self.view.clone(), self.dictionaries.get(index)) else { return };
        let dictionary = item.id().to_owned();
        let Some(position) = self.move_target(&dictionary, up) else {
            cx.toast(crate::i18n::tr("Couldn’t move this dictionary. Tap Rescan and try again."), None);
            return;
        };
        self.apply(Edit::MoveDictionary { set, dictionary: dictionary.clone(), position }, cx);
        self.layout(cx.theme);
        if let Some(moved) = self.dictionaries.iter().position(|d| d.id() == dictionary) {
            self.list.page = self.list.paging().page_of(moved);
            self.pager.set(self.list.page, self.list.paging().pages());
        }
    }
    pub(super) fn language_choices(&self) -> Vec<(String, String)> {
        // English and Russian first, the languages Verso has its own word forms for.
        let first = ["en", "ru"];
        let mut choices: Vec<_> = first
            .iter()
            .map(|code| (*code, language_name(code)))
            .chain(all_languages().filter(|(code, _)| !first.contains(code)))
            .map(|(code, name)| (code.to_owned(), name.to_owned()))
            .collect();
        if let Some(set) = self.current_set() {
            for code in &set.languages {
                if !choices.iter().any(|(c, _)| c == code) {
                    choices.push((code.clone(), code.clone()));
                }
            }
        }
        choices
    }
    pub(super) fn row(&mut self, index: usize, cx: &mut EventCx) {
        match self.view.clone() {
            View::Sets => match self.sets_rows().get(index) {
                Some(SetsRow::Set(i)) => self.open(View::Set(self.sets[*i].id.clone()), cx.theme),
                Some(SetsRow::WordForms) => self.open(View::WordForms, cx.theme),
                Some(SetsRow::Card) => self.open(View::Card, cx.theme),
                Some(SetsRow::Heading(_)) | None => {}
            },
            View::WordForms => {
                let Some(forms) = self.word_forms.get(index) else { return };
                if let Some(module) = self.offered(forms) {
                    self.install = Some(ModuleSheet::new(cx.theme, self.screen, module.clone(), false));
                    return;
                }
                let text = word_forms_details(forms);
                let name = language_name(&forms.language);
                self.details = Some(Details::from_text(cx.theme, self.screen, &format!("{name} word forms"), text));
            }
            View::Set(set) => self.open(View::Dictionary(set, self.dictionaries[index].id().into()), cx.theme),
            View::Card => {
                if let Err(e) = self
                    .store
                    .update_settings(|settings| settings.dictionary_at_bottom = !settings.dictionary_at_bottom)
                {
                    log::error!("saving the lookup card placement: {e:#}");
                    cx.toast(crate::i18n::tr("Couldn’t save the setting"), None);
                }
                self.layout(cx.theme);
            }
            View::Languages(set) => {
                let code = self.language_choices()[index].0.clone();
                let Some(mut languages) = self.current_set().map(|s| s.languages.clone()) else { return };
                if languages.contains(&code) {
                    languages.retain(|l| l != &code);
                } else {
                    languages.push(code);
                }
                self.edit(Edit::Languages { set, languages });
                self.layout(cx.theme);
            }
            View::Dictionary(set, dictionary) => {
                let d = match self.dictionary() {
                    Some(Item::Found(d)) => d,
                    Some(Item::Missing { id, .. }) => {
                        if index == 1 {
                            self.edit(Edit::Forget { set: set.clone(), dictionary });
                            self.view = View::Set(set);
                            self.layout(cx.theme);
                        } else {
                            let text = format!(
                                "{id}\n\nThis dictionary is no longer on disk. Its order and on/off choices are kept in every set until you forget it."
                            );
                            self.details = Some(Details::from_text(cx.theme, self.screen, "Missing dictionary", text));
                        }
                        return;
                    }
                    None => return,
                };
                let edit = match index {
                    0 => {
                        let mut text = format!(
                            "{}\n\nSource:\n{}\n\nSource path:\n{}\n\n{}",
                            d.name,
                            d.location(&self.sources),
                            d.path.display(),
                            d.error.as_ref().map_or("No read error.".into(), |e| format!("Read error:\n{e}"))
                        );
                        if let Some(pack) = self.downloaded_pack(d) {
                            text.push_str(&format!("\n\nFrom Get dictionaries: {}.\n\n{}", pack.name, credits(&pack)));
                        }
                        self.details = Some(Details::from_text(cx.theme, self.screen, "Dictionary details", text));
                        return;
                    }
                    1 => Edit::Disabled { set, dictionary, disabled: !d.disabled },
                    2 => {
                        self.request = self.worker.retry(&set, &dictionary);
                        self.pending = true;
                        self.layout(cx.theme);
                        return;
                    }
                    _ => return,
                };
                self.edit(edit);
                self.layout(cx.theme);
            }
        }
    }
}
