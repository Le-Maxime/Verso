//! Drawing the Notes overlay.

use super::*;

impl View {
    pub fn draw(&mut self, cx: &mut DrawCx, state: &State, numbering: PageNumbering<'_>) {
        let t = cx.theme;
        cx.canvas.fill(PAPER);
        self.top.title = if self.editing_note() { crate::i18n::tr("Note") } else { crate::i18n::tr("Notes") }.into();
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
                    if state.exporting { crate::i18n::tr("Exporting…") } else { crate::i18n::tr("Export") }.into();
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
                    let ru = crate::i18n::is_ru();
                    let empty = match (self.chip, self.filter.selected) {
                        (Some(c), _) => {
                            if ru {
                                format!("Нет выделений ({})", c.name().to_lowercase())
                            } else {
                                format!("No {} highlights", c.name().to_lowercase())
                            }
                        }
                        (None, 1) => crate::i18n::tr("No highlights yet").into(),
                        (None, 2) => crate::i18n::tr("No bookmarks yet").into(),
                        _ => crate::i18n::tr("No highlights or bookmarks yet").into(),
                    };
                    cx.paragraph(
                        state.load_error.as_deref().unwrap_or(if state.ready {
                            &empty
                        } else {
                            crate::i18n::tr("Loading notes…")
                        }),
                        t.body,
                        self.list_rect,
                        HAlign::Left,
                    );
                }
                // The latest export stays visible (with its full path) below
                // the list, apart from saving and import messages.
                let status = match &state.export_result {
                    Some(Ok(path)) => Some(if crate::i18n::is_ru() {
                        format!("Экспортировано в {}", path.display())
                    } else {
                        format!("Exported to {}", path.display())
                    }),
                    Some(Err(e)) => Some(if crate::i18n::is_ru() {
                        format!("Не удалось экспортировать: {e}")
                    } else {
                        format!("Couldn't export: {e}")
                    }),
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
                        let note_hdr = crate::i18n::tr("\n\nNote\n");
                        let bm_lbl = crate::i18n::tr("Bookmark");
                        let text = format!(
                            "{header}{}\n\n{}{}{}",
                            crate::annotations::created_local(&a.created),
                            match a.kind {
                                Kind::Highlight => a.quotation.clone(),
                                Kind::Bookmark => {
                                    format!("{bm_lbl} · {}", crate::gfx::isolate_bidi(&bookmark_label(&a.quotation)))
                                }
                            },
                            a.note.as_ref().map(|_| note_hdr).unwrap_or(""),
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
                    self.primary.label = if a.kind == Kind::Bookmark {
                        crate::i18n::tr("Jump to page")
                    } else {
                        crate::i18n::tr("Jump to passage")
                    }
                    .into();
                    self.primary.enabled = state.resolved.iter().any(|e| e.index == index && e.page.is_some());
                    self.primary.draw(cx);
                    self.remove.enabled = !state.pending;
                    self.remove.draw(cx);
                    self.edit_note.label =
                        if a.note.is_some() { crate::i18n::tr("Edit note") } else { crate::i18n::tr("Add note") }
                            .into();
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
                    crate::i18n::tr("Reading and validating…").into()
                } else if let Some(e) = &state.import_error {
                    if crate::i18n::is_ru() {
                        format!("Не удалось проверить импорт: {e}\n\nПовторите предпросмотр.")
                    } else {
                        format!("Couldn't preview this import: {e}\n\nPreview again to continue.")
                    }
                } else if state.preview.is_some() && stale {
                    crate::i18n::tr("The path changed. Preview the new file to see what it contains.").into()
                } else if state.preview.is_some() {
                    import_summary(&state.preview_counts())
                } else {
                    crate::i18n::tr("Choose a metadata.epub.lua file and preview the import.").into()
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
                    crate::i18n::tr("Confirm import")
                } else {
                    crate::i18n::tr("Preview import")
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
                        if crate::i18n::is_ru() {
                            format!("Заметка вмещает до {NOTE_LIMIT} символов.")
                        } else {
                            format!("A note can hold up to {NOTE_LIMIT} characters.")
                        }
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
