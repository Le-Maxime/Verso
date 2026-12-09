//! Placing the current view's list and buttons, and the text on its rows.

use super::*;

impl Dictionaries {
    pub(super) fn layout(&mut self, t: &Theme) {
        let title = if let Some(editor) = &self.editor {
            match editor.field {
                Field::New => "New set",
                Field::Rename(_) => "Rename set",
                Field::Languages(_) => "Set languages",
            }
            .to_owned()
        } else {
            match &self.view {
                View::Sets => "Dictionaries".into(),
                View::Set(_) => self.current_set().map_or("Dictionary set", |s| &s.name).into(),
                View::Languages(_) => "Set languages".into(),
                View::Dictionary(_, _) => "Dictionary".into(),
                View::WordForms => "Word forms".into(),
                View::Card => "Lookup card".into(),
            }
        };
        self.top = TopBar::new(&title, true);
        self.top.place(self.screen, t);
        let c = self.screen.split_top(t.top_bar).1.inset(t.margin);
        let gap = t.mm(3.0);
        let y = c.bottom() - t.button_h;
        let w = (c.w - gap) / 2;
        self.rescan.place(Rect::new(c.x, y, w, t.button_h), t);
        self.folders.place(Rect::new(c.right() - w, y, w, t.button_h), t);
        self.note = Rect::new(c.x, y - t.mm(13.0) - gap, c.w, t.mm(13.0));
        self.pager.place(Rect::new(c.x, self.note.y - t.mm(12.0), c.w, t.mm(11.0)), t);
        let buttons: &[(&str, ButtonKind)] = match &self.view {
            View::Sets => &[("Get dictionaries", ButtonKind::Primary), ("New set", ButtonKind::Secondary)],
            View::Set(id) if id != DEFAULT => &[
                ("Rename", ButtonKind::Secondary),
                ("Languages", ButtonKind::Secondary),
                ("Delete", ButtonKind::Secondary),
            ],
            View::Set(_) => &[("Rename", ButtonKind::Secondary)],
            View::Languages(_) => &[("Edit language codes", ButtonKind::Secondary)],
            View::Dictionary(_, _) | View::WordForms | View::Card => &[],
        };
        self.toolbar = buttons
            .iter()
            .enumerate()
            .map(|(i, (label, kind))| {
                let mut b = Button::new(*label, *kind);
                let w = (c.w - gap * (buttons.len() as i32 - 1)) / buttons.len() as i32;
                b.place(Rect::new(c.x + i as i32 * (w + gap), c.y, w, t.button_h), t);
                // Get dictionaries doesn't wait for the local catalog.
                b.enabled = !self.pending || (matches!(self.view, View::Sets) && i == 0);
                b
            })
            .collect();
        let start = if buttons.is_empty() { c.y } else { c.y + t.button_h + gap };
        self.list_rect = Rect::new(c.x, start, c.w, self.pager.rect().y - start);
        if self.screen.w > self.screen.h {
            let left_w = c.w * 3 / 5;
            let right_x = c.x + left_w + gap;
            let right_w = c.right() - right_x;
            for (i, button) in self.toolbar.iter_mut().enumerate() {
                button.place(Rect::new(right_x, c.y + i as i32 * (t.button_h + gap), right_w, t.button_h), t);
            }
            let y = c.y + self.toolbar.len() as i32 * (t.button_h + gap);
            self.rescan.place(Rect::new(right_x, y, right_w, t.button_h), t);
            self.folders.place(Rect::new(right_x, y + t.button_h + gap, right_w, t.button_h), t);
            self.note = Rect::new(c.x, c.bottom() - t.mm(8.0), left_w, t.mm(8.0));
            self.pager.place(Rect::new(c.x, self.note.y - t.mm(12.0), left_w, t.mm(11.0)), t);
            self.list_rect = Rect::new(c.x, c.y, left_w, self.pager.rect().y - c.y);
        }
        let rows = match &self.view {
            View::Sets => {
                let card_sub = if self.store.settings().dictionary_at_bottom {
                    "Always at the bottom"
                } else {
                    "Opens away from the word"
                };
                self.sets_rows()
                    .into_iter()
                    .map(|item| match item {
                        SetsRow::Heading(_) => Row::new("").inert(),
                        SetsRow::Set(i) => Row::new(&self.sets[i].name).sub(languages(&self.sets[i])).chevron(),
                        SetsRow::WordForms => {
                            Row::new(crate::i18n::tr("Word forms")).sub(self.word_forms_summary()).chevron()
                        }
                        SetsRow::Card => Row::new(crate::i18n::tr("Lookup card")).sub(card_sub).chevron(),
                    })
                    .collect()
            }
            View::WordForms => self
                .word_forms
                .iter()
                .map(|forms| {
                    let name = if crate::i18n::is_ru() {
                        format!("Словоформы ({})", language_name(&forms.language))
                    } else {
                        format!("{} word forms", language_name(&forms.language))
                    };
                    if let Some(module) = self.offered(forms) {
                        let sub = if crate::i18n::is_ru() {
                            format!("Не установлено · Загрузка {}", file_size(module.download))
                        } else {
                            format!("Not installed · A {} download", file_size(module.download))
                        };
                        return Row::new(name).sub(sub);
                    }
                    Row::new(name).sub(match &forms.source {
                        WordFormsSource::NotInstalled => crate::i18n::tr("Not installed").into(),
                        WordFormsSource::BuiltIn => crate::i18n::tr("Built-in").into(),
                        WordFormsSource::Pack(source) => source.clone(),
                        WordFormsSource::Hunspell { name, .. } => format!("Hunspell {name}"),
                        WordFormsSource::Unsupported { encoding, .. } => {
                            if crate::i18n::is_ru() {
                                format!("Неподдерживаемая кодировка {encoding} · нужна копия в UTF-8")
                            } else {
                                format!("Unsupported encoding {encoding} · use a UTF-8 copy")
                            }
                        }
                        WordFormsSource::Error(_) => crate::i18n::tr("Couldn’t be read · Tap for details").into(),
                    })
                })
                .collect(),
            View::Set(_) => {
                // Enabled dictionaries come first, numbered in lookup order;
                // only they can move.
                let enabled = self.dictionaries.iter().filter(|d| !d.disabled()).count();
                let mut rank = 0;
                self.dictionaries
                    .iter()
                    .map(|item| {
                        let row = match item {
                            Item::Found(d) => Row::new(&d.name).sub(format!(
                                "{}{}",
                                if self.unprepared.contains(&d.id) {
                                    crate::i18n::tr("Needs preparation · ")
                                } else if d.error.is_some() {
                                    crate::i18n::tr("Read error · ")
                                } else {
                                    ""
                                },
                                d.location(&self.sources)
                            )),
                            Item::Missing { id, .. } => Row::new(id).sub(crate::i18n::tr("Missing")),
                        };
                        if item.disabled() {
                            return row.rank(None).dim();
                        }
                        rank += 1;
                        row.rank(Some(rank)).reorder(rank > 1, rank < enabled)
                    })
                    .collect()
            }
            View::Languages(_) => self
                .language_choices()
                .iter()
                .map(|(code, name)| {
                    let owner = self.sets.iter().find(|s| s.languages.contains(code));
                    Row::new(format!("{name} · {code}"))
                        .sub(owner.map_or_else(
                            || crate::i18n::tr("Unassigned").into(),
                            |s| {
                                if crate::i18n::is_ru() {
                                    format!("Набор: {}", s.name)
                                } else {
                                    format!("Assigned to {}", s.name)
                                }
                            },
                        ))
                        .toggle(owner.is_some_and(|s| s.id == self.set_id()))
                })
                .collect(),
            View::Dictionary(_, _) => self
                .dictionary_index()
                .map(|index| {
                    let d = match &self.dictionaries[index] {
                        Item::Found(d) => d,
                        Item::Missing { id, .. } => {
                            return vec![
                                Row::new(crate::i18n::tr("Missing dictionary")).sub(id),
                                Row::new(crate::i18n::tr("Forget dictionary"))
                                    .sub(crate::i18n::tr("Remove its preferences from every set")),
                            ];
                        }
                    };
                    let mut rows = vec![
                        Row::new(crate::i18n::tr("Details")).sub(&d.name).chevron(),
                        Row::new(if d.disabled { crate::i18n::tr("Enable") } else { crate::i18n::tr("Disable") }),
                        Row::new(crate::i18n::tr("Retry reading")),
                    ];
                    // Retry only after a read failed; it reopens the dictionary.
                    rows[2].enabled = d.error.is_some();
                    rows
                })
                .unwrap_or_default(),
            View::Card => vec![
                Row::new(crate::i18n::tr("Always at the bottom"))
                    .sub(crate::i18n::tr("Off: the small card opens away from the word"))
                    .toggle(self.store.settings().dictionary_at_bottom),
            ],
        };
        self.list.rows = rows;
        // The card's switch doesn't wait for the catalog.
        if self.pending && !matches!(self.view, View::Card) {
            for row in &mut self.list.rows {
                row.enabled = false;
            }
        }
        self.list.slot = t.target;
        self.list.place(self.list_rect, t.row2, 0);
        if matches!(self.view, View::Card) {
            // Explains the switch right below it.
            self.note =
                Rect::new(self.list_rect.x, self.list_rect.y + t.row2 + t.mm(3.0), self.list_rect.w, t.mm(15.0));
        }
        self.pager.set(self.list.page, self.list.paging().pages());
        self.list.page = self.pager.page;
    }
    /// The pack a dictionary in the Downloads folder came from, as
    /// `installed.json` recorded it.
    pub(super) fn downloaded_pack(&self, d: &Dictionary) -> Option<verso_update::Pack> {
        if !self.sources.get(d.source).is_some_and(|s| s.downloads) {
            return None;
        }
        let id = d.path.parent()?.file_name()?.to_str()?;
        let folder = crate::dictionary::downloads::Folder::new(self.store.dictionary_downloads_dir());
        crate::dictionary::downloads::Installed::read(&folder).pack(id).cloned()
    }
    /// The rows of `View::Sets`: dictionary sets, then an Options heading,
    /// Word forms and Lookup card.
    pub(super) fn sets_rows(&self) -> Vec<SetsRow> {
        let mut items = Vec::with_capacity(self.sets.len() + 3);
        items.extend((0..self.sets.len()).map(SetsRow::Set));
        items.push(SetsRow::Heading("Options"));
        items.push(SetsRow::WordForms);
        items.push(SetsRow::Card);
        items
    }
    /// Short summary for the Word forms row in `View::Sets`.
    fn word_forms_summary(&self) -> String {
        let mut active = Vec::new();
        let mut problems = 0usize;
        for forms in &self.word_forms {
            match forms.source {
                WordFormsSource::BuiltIn | WordFormsSource::Pack(_) | WordFormsSource::Hunspell { .. } => {
                    active.push(language_name(&forms.language));
                }
                WordFormsSource::Unsupported { .. } | WordFormsSource::Error(_) => problems += 1,
                WordFormsSource::NotInstalled => {}
            }
        }
        let mut parts = Vec::new();
        if !active.is_empty() {
            parts.push(active.join(", "));
        }
        if self.offer.is_some() {
            parts.push("Russian available".into());
        }
        if problems == 1 {
            parts.push("1 needs attention".into());
        } else if problems > 1 {
            parts.push(format!("{problems} need attention"));
        }
        if parts.is_empty() { "None installed".into() } else { parts.join(" · ") }
    }
    /// The offered pack, for the word-forms row that is it.
    pub(super) fn offered(&self, forms: &WordFormsStatus) -> Option<&Module> {
        self.offer.as_ref().filter(|_| forms.language == "ru" && forms.source == WordFormsSource::NotInstalled)
    }
}

/// The details text for a word-form language: its source or error, its
/// Hunspell files and the Hunspell dictionaries it doesn't use.
pub(super) fn word_forms_details(forms: &WordFormsStatus) -> String {
    let name = language_name(&forms.language);
    let mut text = match &forms.source {
        WordFormsSource::NotInstalled => {
            return format!(
                "Not installed. When a release offers it, {name} word forms are in Settings → Updates & downloads → \
                 Downloads."
            );
        }
        WordFormsSource::BuiltIn => "Built into Verso.".into(),
        WordFormsSource::Pack(source) => format!("Source: {source}"),
        WordFormsSource::Hunspell { name: dictionary, encoding, .. } => {
            format!("Source: Hunspell dictionary {dictionary} ({encoding}).")
        }
        WordFormsSource::Unsupported { name: dictionary, encoding } => format!(
            "The Hunspell dictionary {dictionary} uses the {encoding} encoding, which Verso can’t read, so {name} words \
             get no base forms. Install a UTF-8 copy of it and tap Rescan."
        ),
        WordFormsSource::Error(error) => {
            format!("Couldn’t be read, so {name} words get no base forms. Rescan tries again.\n\n{error}")
        }
    };
    if !forms.files.is_empty() {
        text.push_str(&format!("\n\nFiles in the hunspell folder: {}", forms.files.join(", ")));
    }
    if !forms.unused.is_empty() {
        let why = match forms.source {
            WordFormsSource::BuiltIn | WordFormsSource::Pack(_) => format!("{name} uses its own word forms"),
            _ => "only the first by name is used".into(),
        };
        text.push_str(&format!("\n\nNot used ({why}): {}", forms.unused.join(", ")));
    }
    text.push_str(&format!(
        "\n\nWhen a dictionary has no entry for a selected {name} word, Verso looks up its base forms instead."
    ));
    text
}

/// Whether Russian word forms are worth offering: a set covers Russian and
/// the pack isn't installed.
pub(super) fn wants_russian_forms(sets: &[Set], forms: &[WordFormsStatus]) -> bool {
    sets.iter().any(|s| s.languages.iter().any(|l| l == "ru"))
        && forms.iter().any(|f| f.language == "ru" && f.source == WordFormsSource::NotInstalled)
}

fn languages(set: &Set) -> String {
    if set.id == DEFAULT {
        "Fallback for books without an assigned set".into()
    } else if set.languages.is_empty() {
        "No languages assigned".into()
    } else {
        format!("Languages: {}", set.languages.join(", "))
    }
}
