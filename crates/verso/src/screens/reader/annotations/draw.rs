//! Drawing the Notes overlay.

use super::*;

impl View {
    pub fn draw(&mut self, cx: &mut DrawCx, state: &State, numbering: PageNumbering<'_>) {
        let t = cx.theme;
        cx.canvas.fill(PAPER);
        self.top.title = cx.l10n.t(if self.editing_note() { "notes-note-title" } else { "notes-title" }).into_owned();
        self.top.draw(cx);
        match &self.mode {
            Mode::List => {
                self.import.enabled = state.ready && !state.pending && !state.resolving;
                if state.save_error.is_some() && state.ready {
                    self.retry.draw(cx);
                } else {
                    self.import.draw(cx);
                }
                self.export.label =
                    cx.l10n.t(if state.exporting { "notes-exporting" } else { "notes-export" }).into_owned();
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
                    let empty: Cow<'_, str> = match (self.chip, self.filter.selected) {
                        (Some(c), _) => {
                            let color = color_name(c, cx.l10n).to_lowercase();
                            Cow::Owned(cx.l10n.fmt("notes-no-color-highlights", &[("color", color.into())]))
                        }
                        (None, 1) => cx.l10n.t("notes-empty-highlights"),
                        (None, 2) => cx.l10n.t("notes-empty-bookmarks"),
                        _ => cx.l10n.t("notes-empty-all"),
                    };
                    let msg: Cow<'_, str> = state
                        .load_error
                        .as_deref()
                        .map(Cow::Borrowed)
                        .unwrap_or_else(|| if state.ready { empty } else { cx.l10n.t("notes-loading") });
                    cx.paragraph(&msg, t.body, self.list_rect, HAlign::Left);
                }
                // The latest export stays visible (with its full path) below
                // the list, apart from saving and import messages.
                let status = match &state.export_result {
                    Some(Ok(path)) => {
                        Some(cx.l10n.fmt("notes-exported-to", &[("path", path.display().to_string().into())]))
                    }
                    Some(Err(e)) => Some(cx.l10n.fmt("notes-export-error", &[("error", e.as_str().into())])),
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
                        let page = state
                            .pages()
                            .get(index)
                            .copied()
                            .flatten()
                            .map(|p| format_page_status(p, numbering, cx.l10n));
                        let place: Vec<String> = [Some(a.chapter.trim()), page.as_deref()]
                            .into_iter()
                            .flatten()
                            .filter(|s| !s.is_empty())
                            .map(|s| crate::gfx::isolate_bidi(s).into_owned())
                            .collect();
                        let mut header = place.join(" · ");
                        if !header.is_empty() {
                            header.push('\n');
                        }
                        let note_section = a
                            .note
                            .as_deref()
                            .map(|n| format!("\n\n{}\n{n}", cx.l10n.t("notes-note-title")))
                            .unwrap_or_default();
                        let text = format!(
                            "{header}{}\n\n{}{note_section}",
                            crate::annotations::created_local(&a.created),
                            match a.kind {
                                Kind::Highlight => a.quotation.clone(),
                                Kind::Bookmark => {
                                    let bm_lbl = cx.l10n.t("notes-bookmark-label");
                                    format!(
                                        "{bm_lbl} · {}",
                                        crate::gfx::isolate_bidi(&bookmark_label(&a.quotation, cx.l10n))
                                    )
                                }
                            },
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
                    self.primary.label = cx
                        .l10n
                        .t(if a.kind == Kind::Bookmark { "notes-jump-page" } else { "notes-jump-passage" })
                        .into_owned();
                    self.primary.enabled = state.resolved.iter().any(|e| e.index == index && e.page.is_some());
                    self.primary.draw(cx);
                    self.remove.enabled = !state.pending;
                    self.remove.draw(cx);
                    self.edit_note.label =
                        cx.l10n.t(if a.note.is_some() { "notes-edit-note" } else { "notes-add-note" }).into_owned();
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
                    cx.l10n.t("notes-import-validating").into_owned()
                } else if let Some(e) = &state.import_error {
                    cx.l10n.fmt("notes-import-error", &[("error", e.as_str().into())])
                } else if state.preview.is_some() && stale {
                    cx.l10n.t("notes-import-path-changed").into_owned()
                } else if state.preview.is_some() {
                    import_summary(&state.preview_counts(), cx.l10n)
                } else {
                    cx.l10n.t("notes-import-choose-file").into_owned()
                };
                cx.paragraph(
                    &status,
                    t.body,
                    Rect { y: self.body.y + t.target + t.mm(4.0), h: self.body.h - t.target - t.mm(4.0), ..self.body },
                    HAlign::Left,
                );
                let ready_to_confirm = state.preview.is_some()
                    && self.preview_path.as_ref().is_some_and(|p| p == std::path::Path::new(self.field.value()));
                self.primary.label = cx
                    .l10n
                    .t(if ready_to_confirm { "notes-import-confirm" } else { "notes-import-preview" })
                    .into_owned();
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
                        cx.l10n.fmt("notes-limit-note", &[("limit", NOTE_LIMIT.into())])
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
}
