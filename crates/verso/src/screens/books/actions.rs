//! Book, folder and group menus, marking finished, naming folders, and
//! deleting books and folders.
use super::selection::selection_delete_message;
use super::*;

impl Books {
    pub(super) fn open_menu(&mut self, id: String, anchor: Point, t: &Theme) {
        let state = match self.states.get(&id) {
            Some(state) => state.clone(),
            None if self.states_loaded => BookState::default(),
            None => self.store.book(&id),
        };
        let mut items = vec![
            (Some(Icon::BookOpen), crate::i18n::tr("Open").into()),
            (Some(Icon::Info), crate::i18n::tr("Details").into()),
        ];
        if self.book(&id).is_some_and(|b| b.metadata.synopsis == Some(true)) {
            items.push((Some(Icon::List), crate::i18n::tr("Synopsis").into()));
        }
        if state.finished {
            items.push((Some(Icon::Close), crate::i18n::tr("Mark unfinished").into()));
        } else if state.did_not_finish {
            items.push((Some(Icon::Check), crate::i18n::tr("Mark finished").into()));
            items.push((Some(Icon::Close), crate::i18n::tr("Mark unfinished").into()));
        } else {
            items.push((Some(Icon::Check), crate::i18n::tr("Mark finished").into()));
            if !state.position.0.is_empty() || state.last_opened > 0 {
                items.push((Some(Icon::Close), crate::i18n::tr("Mark did not finish").into()));
            }
        }
        // Pinning never changes a reading status: did-not-finish books can't be
        // pinned, and with Recent books off a pin would show nowhere.
        if state.pinned() {
            items.push((Some(Icon::PinOff), crate::i18n::tr("Unpin from Home").into()));
        } else if !state.did_not_finish && self.home_recent_books {
            items.push((Some(Icon::Pin), crate::i18n::tr("Pin to Home").into()));
        }
        if self.is_home()
            && (state.continues()
                || (state.last_opened > 0
                    && !state.hidden_from_continue
                    && !state.did_not_finish
                    && (!state.finished || state.rereading)))
        {
            items.push((Some(Icon::Close), crate::i18n::tr("Remove from Home").into()));
        }
        if !self.is_home() {
            items.push((Some(Icon::SquareCheck), crate::i18n::tr("Select").into()));
        }
        // Moving is about folders: not in Search's or Browse by's groups.
        if !self.is_home() && !(self.search.is_none() && self.in_groups()) {
            items.push((Some(Icon::FolderInput), crate::i18n::tr("Move").into()));
        }
        items.push((Some(Icon::Trash), crate::i18n::tr("Delete…").into()));
        // Keep the top bar readable; on a short screen the menu opens beside the book.
        let area = Rect { y: self.screen.y + t.top_bar, h: self.screen.h - t.top_bar, ..self.screen };
        let menu = PopupMenu::open(items, anchor, area, t);
        self.overlay = Some(Overlay::Menu(Target::Book(id), menu));
        self.home_view.continue_press = Press::default();
        self.grid.on_gesture(&Gesture::Cancel(anchor));
    }
    /// Reads the book's synopsis from its file and shows it.
    pub(super) fn show_synopsis(&mut self, id: &str, cx: &mut EventCx) {
        let Some(book) = self.book(id) else { return };
        let started = std::time::Instant::now();
        match library::read_synopsis(&book.path) {
            Ok(Some(text)) => {
                let sheet = Sheet::open(crate::i18n::tr("Synopsis"), self.screen.h * 3 / 4, self.screen, cx.theme);
                let html = synopsis_html(&text);
                self.overlay = Some(Overlay::Synopsis(StyledSheet::new(
                    sheet,
                    self.screen,
                    &html,
                    crate::i18n::tr("This book has no synopsis."),
                    "synopsis",
                    cx.theme,
                )));
                log::debug!("synopsis read in {:?}", started.elapsed());
            }
            Ok(None) => cx.toast(crate::i18n::tr("This book has no synopsis"), None),
            Err(e) => {
                let msg = if crate::i18n::is_ru() {
                    format!("Не удалось прочитать аннотацию: {e:#}")
                } else {
                    format!("Couldn't read the synopsis: {e:#}")
                };
                cx.toast(msg, None);
            }
        }
    }
    /// Whether the reading states of `ids` are all cached. A few missing
    /// records are read here; more are left to a worker warm-up, since a
    /// large folder's reads would hold the UI thread, and callers make do
    /// without them until it lands (`relabel_mark_all`).
    pub(super) fn ensure_states(&mut self, ids: &[String]) -> bool {
        if self.states_loaded {
            return true;
        }
        let mut missing: Vec<_> = ids.iter().map(String::as_str).filter(|id| !self.states.contains_key(*id)).collect();
        missing.sort_unstable();
        missing.dedup();
        if missing.len() > LISTED_STATES {
            self.request_states(missing.len());
            return false;
        }
        for id in missing {
            self.states.insert(id.to_owned(), self.store.book(id));
        }
        true
    }
    /// Whether a book is finished, from the cached states: call
    /// `ensure_states` first.
    pub(super) fn is_finished(&self, id: &str) -> bool {
        self.states.get(id).is_some_and(|state| state.finished)
    }
    /// A folder or group menu's "Mark all" item for its books `ids`. Until
    /// their states are known it offers Mark all finished.
    pub(super) fn mark_all_item(&mut self, ids: &[String]) -> (Option<Icon>, String) {
        if self.ensure_states(ids) && !ids.is_empty() && ids.iter().all(|id| self.is_finished(id)) {
            (Some(Icon::Close), crate::i18n::tr("Mark all unfinished").into())
        } else {
            (Some(Icon::Check), crate::i18n::tr("Mark all finished").into())
        }
    }
    /// Corrects an open folder or group menu's "Mark all" item once every
    /// state is loaded; true when it changed.
    pub(super) fn relabel_mark_all(&mut self) -> bool {
        if !self.states_loaded {
            return false;
        }
        let Some(Overlay::Menu(target, menu)) = &self.overlay else { return false };
        let Some(i) = menu
            .items
            .iter()
            .position(|(_, label)| label.starts_with("Mark all ") || label.starts_with("Отметить все "))
        else {
            return false;
        };
        let ids = match target {
            Target::Folder(path) => self.folder_book_ids(path),
            Target::Group(group, series) => {
                match self.tiles.iter().find(|t| &t.group == group && &t.series == series) {
                    Some(tile) => self.tile_ids(tile),
                    None => return false,
                }
            }
            _ => return false,
        };
        let item = self.mark_all_item(&ids);
        let Some(Overlay::Menu(_, menu)) = &mut self.overlay else { return false };
        if menu.items[i] == item {
            return false;
        }
        menu.items[i] = item;
        true
    }
    pub(super) fn mark_book(&mut self, id: &str, finished: bool, cx: &mut EventCx) {
        if let Some(book) = self.book(id) {
            self.store.select_home_book(book);
        }
        let old = match self.store.book_to_edit(id) {
            Ok(old) => old,
            Err(e) => {
                cx.toast(format!("Couldn't save book status: {e:#}"), None);
                return;
            }
        };
        let mut state = old.clone();
        state.mark_finished(finished, crate::update::unix_now());
        match self.store.save_book(id, &state) {
            Ok(()) => {
                if let Some(finish) = crate::stats::store::Finish::between(id, &old, &state, crate::clock::utc_offset) {
                    self.store.record_finished(&[(finish, self.book(id).map(crate::stats::Title::of))]);
                }
                self.set_book_state(id.to_owned(), state);
                self.state_changed(cx);
                cx.toast(
                    if finished { crate::i18n::tr("Marked finished") } else { crate::i18n::tr("Marked unfinished") },
                    None,
                );
            }
            Err(e) => cx.toast(format!("Couldn't save book status: {e}"), None),
        }
    }
    pub(super) fn mark_did_not_finish(&mut self, id: &str, cx: &mut EventCx) {
        if let Some(book) = self.book(id) {
            self.store.select_home_book(book);
        }
        let mut state = match self.store.book_to_edit(id) {
            Ok(state) => state,
            Err(e) => {
                cx.toast(format!("Couldn't save book status: {e:#}"), None);
                return;
            }
        };
        state.mark_did_not_finish(true, crate::update::unix_now());
        match self.store.save_book(id, &state) {
            Ok(()) => {
                self.set_book_state(id.to_owned(), state);
                self.state_changed(cx);
                cx.toast(crate::i18n::tr("Marked did not finish"), None);
            }
            Err(e) => cx.toast(format!("Couldn't save book status: {e}"), None),
        }
    }
    /// Both counts can fall short (a partial Home before its first rebuild,
    /// states still warming up), so the cap takes the larger.
    pub(super) fn pinned_count(&self) -> usize {
        let known = self
            .index
            .books
            .iter()
            .filter(|b| b.available && self.states.get(&b.id).is_some_and(BookState::pinned))
            .count();
        known.max(self.home.pinned_count())
    }
    pub(super) fn set_pinned(&mut self, id: &str, pinned: bool, cx: &mut EventCx) {
        if let Some(book) = self.book(id) {
            self.store.select_home_book(book);
        }
        let mut state = match self.store.book_to_edit(id) {
            Ok(state) => state,
            Err(e) => {
                cx.toast(format!("Couldn't save book status: {e:#}"), None);
                return;
            }
        };
        if pinned && state.did_not_finish {
            return;
        }
        if pinned && !state.pinned() && self.pinned_count() >= library::home::MAX_PINNED {
            let msg = if crate::i18n::is_ru() {
                format!("Можно закрепить до {} книг. Сначала открепите одну.", library::home::MAX_PINNED)
            } else {
                format!("Up to {} books can be pinned. Unpin one first.", library::home::MAX_PINNED)
            };
            cx.toast(msg, None);
            return;
        }
        if pinned {
            let max_pinned = self.home.books.iter().map(|e| e.status.pinned_at).max().unwrap_or(0);
            state.pinned_at = crate::update::unix_now().max(max_pinned + 1);
            state.hidden_from_continue = false;
        } else {
            state.pinned_at = 0;
        }
        match self.store.save_book(id, &state) {
            Ok(()) => {
                self.set_book_state(id.to_owned(), state);
                self.state_changed(cx);
                cx.toast(
                    if pinned { crate::i18n::tr("Pinned to Home") } else { crate::i18n::tr("Unpinned from Home") },
                    None,
                );
            }
            Err(e) => cx.toast(format!("Couldn't save book status: {e}"), None),
        }
    }
    pub(super) fn hide_from_continue(&mut self, id: &str, cx: &mut EventCx) {
        if let Some(book) = self.book(id) {
            self.store.select_home_book(book);
        }
        let mut state = match self.store.book_to_edit(id) {
            Ok(state) => state,
            Err(e) => {
                cx.toast(format!("Couldn't save book status: {e:#}"), None);
                return;
            }
        };
        state.hidden_from_continue = true;
        state.pinned_at = 0;
        match self.store.save_book(id, &state) {
            Ok(()) => {
                self.set_book_state(id.to_owned(), state);
                self.state_changed(cx);
                cx.toast(crate::i18n::tr("Removed from Home"), None);
            }
            Err(e) => cx.toast(format!("Couldn't save book status: {e}"), None),
        }
    }
    /// After the KOReader import wrote many states (and rebuilt Home and the
    /// opened order): forget every cached state and reload what's shown. A
    /// warm-up still under way would bring old states back, so it's dropped.
    pub(super) fn reload_bulk_states(&mut self, cx: &mut EventCx) {
        let saves = self.store.bulk_saves();
        if saves == self.bulk_saves_seen {
            return;
        }
        self.bulk_saves_seen = saves;
        self.states.clear();
        self.states_loaded = false;
        self.index_states_changed();
        self.warm_seq = self.warm_seq.wrapping_add(1);
        self.warm_due = true;
        self.previews.forget_order();
        self.opened_touched = true;
        // A summary the worker is about to leave predates the import: the
        // fresh one asked for follows it.
        self.reload_home();
        self.library.refresh_home();
        // An open book's return to the library reloads the rest then.
        if self.reader.is_none() {
            self.apply_pending(cx);
            self.refresh(cx.theme);
        }
    }
    /// Home and the open list follow a finished or hidden flag.
    fn state_changed(&mut self, cx: &mut EventCx) {
        self.reload_home();
        self.library.refresh_home();
        self.apply_pending(cx);
        if self.reader.is_none() && !self.overlay_open() {
            self.refresh(cx.theme);
        }
    }
    /// Ids of the available books in `folder` and its subfolders.
    pub(super) fn folder_book_ids(&self, folder: &std::path::Path) -> Vec<String> {
        self.index.books.iter().filter(|b| b.available && b.path.starts_with(folder)).map(|b| b.id.clone()).collect()
    }
    pub(super) fn ask_mark_folder(&mut self, path: PathBuf, finished: bool, cx: &mut EventCx) {
        let ids = self.folder_book_ids(&path);
        self.ask_mark_books(collections::name(&path), ids, finished, true, cx);
    }
    /// Asks before marking `ids`, the books of the folder or group `name`
    /// (a folder's include its subfolders').
    pub(super) fn ask_mark_books(
        &mut self,
        name: String,
        ids: Vec<String>,
        finished: bool,
        folder: bool,
        cx: &mut EventCx,
    ) {
        // The choice follows the menu's label; without the states (the
        // worker still loading them) the count is left out.
        let (title, message, action, icon) = if crate::i18n::is_ru() {
            let count = if self.ensure_states(&ids) {
                counted(ids.iter().filter(|id| self.is_finished(id) != finished).count(), "book")
            } else {
                "книги".into()
            };
            let place = if folder { format!("«{name}» и подпапках") } else { format!("«{name}»") };
            if finished {
                (
                    if folder {
                        "Отметить папку прочитанной?"
                    } else {
                        "Отметить все прочитанными?"
                    },
                    format!("Отметить {count} в {place} как прочитанные? Позиции чтения сохранятся."),
                    "Отметить",
                    Icon::Check,
                )
            } else {
                (
                    if folder {
                        "Отметить папку непрочитанной?"
                    } else {
                        "Отметить все непрочитанными?"
                    },
                    format!("Отметить {count} в {place} как непрочитанные? Они вернутся на место остановки."),
                    "Снять отметку",
                    Icon::Close,
                )
            }
        } else {
            let count = if self.ensure_states(&ids) {
                counted(ids.iter().filter(|id| self.is_finished(id) != finished).count(), "book")
            } else {
                "the books".into()
            };
            let place = if folder { format!("“{name}” and its subfolders") } else { format!("“{name}”") };
            if finished {
                (
                    if folder { "Mark folder finished?" } else { "Mark all finished?" },
                    format!("Mark {count} in {place} as finished? Reading positions are kept."),
                    "Mark finished",
                    Icon::Check,
                )
            } else {
                (
                    if folder { "Mark folder unfinished?" } else { "Mark all unfinished?" },
                    format!("Mark {count} in {place} as unfinished? They return to where you stopped reading."),
                    "Mark unfinished",
                    Icon::Close,
                )
            }
        };
        self.overlay = Some(Overlay::Confirm(ConfirmDelete::with_action(
            cx.theme,
            self.screen,
            ConfirmRequest::Mark(name, ids, finished),
            title,
            message,
            action,
            icon,
        )));
    }
    /// Dispatches the whole batch to the library worker. Only titles are
    /// resolved here; all directory and record I/O belongs to the worker.
    pub(super) fn mark_books(&mut self, name: &str, ids: &[String], finished: bool) {
        // A folder's subfolders and a group's books aren't all shown: name
        // them from the index for the reading statistics.
        let indexed: HashMap<&str, &Book> = self.index.books.iter().map(|b| (b.id.as_str(), b)).collect();
        let titles = ids
            .iter()
            .filter_map(|id| {
                self.book(id)
                    .or_else(|| indexed.get(id.as_str()).copied())
                    .map(|book| (id.clone(), crate::stats::Title::of(book)))
            })
            .collect();
        self.mark_seq = self.mark_seq.wrapping_add(1);
        self.pending_marks.push_back(self.mark_seq);
        self.library.mark_finished(MarkFinishedRequest {
            seq: self.mark_seq,
            name: name.to_owned(),
            ids: ids.to_vec(),
            finished,
            titles,
        });
    }
    /// Applies a finished-state worker reply on the UI thread, including the
    /// states written before a partial failure.
    pub(super) fn apply_mark_finished(&mut self, result: MarkFinishedResult, cx: &mut EventCx) {
        if self.pending_marks.front() != Some(&result.seq) {
            return;
        }
        self.pending_marks.pop_front();
        let closed = self
            .overlay
            .take_if(|o| matches!(o, Overlay::Confirm(c) if c.working && matches!(c.target, ConfirmRequest::Mark(..))))
            .is_some();
        let MarkFinishedResult { name, finished, changed, error, .. } = result;
        let count = changed.len();
        for (id, state) in changed {
            self.set_book_state(id, state);
        }
        if count > 0 {
            self.state_changed(cx);
        }
        if closed {
            cx.redraw();
        }
        let msg = if crate::i18n::is_ru() {
            let word = if finished { "прочитанными" } else { "непрочитанными" };
            match error {
                None => format!("Отмечено в «{name}» ({word}): {}", counted(count, "book")),
                Some(e) => format!("Ошибка сохранения: {e:#}. Отмечено: {}.", counted(count, "book")),
            }
        } else {
            let word = if finished { "finished" } else { "unfinished" };
            match error {
                None => format!("Marked {} in “{name}” {word}", counted(count, "book")),
                Some(e) => format!("Couldn't save book status: {e:#}. {} marked.", counted(count, "book")),
            }
        };
        cx.toast(msg, None);
    }
    pub(super) fn folder_protected(&self, path: &std::path::Path) -> bool {
        self.roots.iter().any(|r| r.starts_with(path))
    }
    /// A new folder must land inside a library folder, or no scan would ever
    /// show it. A folder that only contains a root lies outside every one,
    /// and nothing can be made in a library folder that is missing.
    pub(super) fn folder_creatable(&self, path: &std::path::Path) -> bool {
        self.roots.iter().any(|r| path.starts_with(r) && !self.missing_roots.contains(r))
    }
    pub(super) fn open_folder_menu(&mut self, path: PathBuf, anchor: Point, t: &Theme) {
        let ids = self.folder_book_ids(&path);
        let mark_all = self.mark_all_item(&ids);
        let items = vec![
            (Some(Icon::Folder), crate::i18n::tr("Open").into()),
            (Some(Icon::Info), crate::i18n::tr("Details").into()),
            (Some(Icon::Search), crate::i18n::tr("Search in this folder").into()),
            mark_all,
            (Some(Icon::SquareCheck), crate::i18n::tr("Select").into()),
            (Some(Icon::FolderInput), crate::i18n::tr("Move").into()),
            (Some(Icon::FolderPlus), crate::i18n::tr("New folder…").into()),
            (Some(Icon::Pencil), crate::i18n::tr("Rename…").into()),
            (Some(Icon::Trash), crate::i18n::tr("Delete…").into()),
        ];
        let area = Rect { y: self.screen.y + t.top_bar, h: self.screen.h - t.top_bar, ..self.screen };
        let mut menu = PopupMenu::open(items, anchor, area, t);
        let protected = self.folder_protected(&path);
        menu.set_enabled(3, !ids.is_empty());
        menu.set_enabled(4, !protected);
        menu.set_enabled(5, !protected);
        menu.set_enabled(6, self.folder_creatable(&path));
        menu.set_enabled(7, !protected);
        menu.set_enabled(8, !protected);
        self.overlay = Some(Overlay::Menu(Target::Folder(path), menu));
        self.grid.on_gesture(&Gesture::Cancel(anchor));
    }
    pub(super) fn folder_details(&mut self, path: &std::path::Path, t: &Theme) {
        let count = self.collections.folders.get(path).map_or(0, |f| f.count);
        let body = if crate::i18n::is_ru() {
            format!("{}\n\n{}, включая подпапки\n\n{}", collections::name(path), counted(count, "book"), path.display())
        } else {
            format!(
                "{}\n\n{}, including subfolders\n\n{}",
                collections::name(path),
                counted(count, "book"),
                path.display()
            )
        };
        self.overlay =
            Some(Overlay::Details(Details::from_text(t, self.screen, crate::i18n::tr("Folder details"), body)));
    }
    pub(super) fn start_name(&mut self, operation: NameOperation, t: &Theme) {
        self.overlay =
            Some(Overlay::Name(NameSheet::new(t, self.screen, operation, &self.store.settings().keyboard_layouts)));
    }
    pub(super) fn submit_name(&mut self, cx: &mut EventCx) {
        let Some(Overlay::Name(sheet)) = &self.overlay else { return };
        let operation = sheet.operation.clone();
        let name = sheet.field.value().to_owned();
        let result = match &operation {
            NameOperation::Create(parent) => {
                if !self.folder_creatable(parent) {
                    return;
                }
                files::create_folder(parent, &name)
            }
            NameOperation::Rename(path) => {
                if self.folder_protected(path) {
                    return;
                }
                files::rename_folder(path, &name)
            }
        };
        match result {
            // An unchanged name: nothing moved, so there is nothing to rescan.
            Ok(path) if matches!(&operation, NameOperation::Rename(from) if *from == path) => {
                self.overlay = None;
                cx.redraw();
            }
            Ok(path) => {
                let (changes, message) = match operation {
                    NameOperation::Create(_) => {
                        (self.library.add_empty_folder(path), crate::i18n::tr("Folder created"))
                    }
                    NameOperation::Rename(from) => {
                        (self.library.move_paths(vec![(from, path)]), crate::i18n::tr("Folder renamed"))
                    }
                };
                self.overlay = None;
                self.apply_changes(changes, cx);
                cx.toast(message, None);
            }
            Err(e) => {
                let Some(Overlay::Name(sheet)) = &mut self.overlay else { unreachable!() };
                sheet.error = format!("{e:#}");
                sheet.field.focused = true;
                sheet.keyboard.visible = true;
                cx.redraw();
            }
        }
    }
    /// Applies queued edits to this view. A Home delete before browsing leaves
    /// the index unloaded; `prepare_browsing` replays the edits when it loads.
    pub(super) fn apply_changes(&mut self, changes: Vec<(u64, PathChange)>, cx: &mut EventCx) {
        self.warm_seq = self.warm_seq.wrapping_add(1);
        let text_files = self.store.settings().text_files();
        for (_, change) in &changes {
            change.apply_home(&mut self.home, &self.roots, &text_files);
            if self.browsing_ready {
                change.apply(&mut self.index);
            }
            if let PathChange::Move(from, to) = change {
                self.navigation.move_path(from, to);
            }
        }
        self.changes.extend(changes);
        if self.browsing_ready {
            self.rebuild_collections();
            self.navigation.folder = self.collections.restore_for(self.navigation.folder.as_deref(), &self.roots);
            self.navigation.folder_pages.retain(|p, _| self.collections.folders.contains_key(p));
            self.restore_group();
            self.home.set_library_counts(self.collections.top_level_counts(&self.roots));
            if let Some(search) = &mut self.search {
                search.cache.sync(&self.index);
            }
        }
        let old_grid = self.grid.rect();
        self.refresh(cx.theme);
        self.save_navigation();
        if self.is_home() {
            cx.refresh(self.screen, RefreshMode::Clean);
        } else {
            self.refresh_grid(cx, old_grid);
        }
    }
    pub(super) fn ask_delete_folder(&mut self, path: PathBuf, cx: &mut EventCx) {
        if self.folder_protected(&path) {
            return;
        }
        let mut confirm = ConfirmDelete::new(
            cx.theme,
            self.screen,
            ConfirmRequest::CountItem(Target::Folder(path)),
            crate::i18n::tr("Delete folder?"),
            String::new(),
        );
        confirm.start_counting();
        self.overlay = Some(Overlay::Confirm(confirm));
    }
    pub(super) fn request_delete(&mut self, operation: DeleteOperation) {
        self.delete_seq = self.delete_seq.wrapping_add(1);
        self.pending_deletes.push_back(self.delete_seq);
        self.library.delete_files(DeleteRequest { seq: self.delete_seq, operation });
    }
    pub(super) fn count_delete_target(&mut self, request: ConfirmRequest) {
        let text_files = self.store.settings().text_files();
        let operation = match request {
            ConfirmRequest::CountItem(Target::Folder(path)) => DeleteOperation::CountFolder { path, text_files },
            ConfirmRequest::CountSelection(targets) => {
                DeleteOperation::CountSelection { items: self.delete_items(&targets), text_files }
            }
            _ => unreachable!("only a new folder or selection delete counts first"),
        };
        self.request_delete(operation);
    }
    /// Applies one ordered worker reply. A stale or duplicate reply changes nothing.
    pub(super) fn apply_delete(&mut self, result: DeleteResult, cx: &mut EventCx) {
        if self.pending_deletes.front() != Some(&result.seq()) {
            return;
        }
        self.pending_deletes.pop_front();
        match result {
            DeleteResult::Contents { result, .. } => self.apply_delete_contents(result, cx),
            DeleteResult::Folder { path, parent_empty, deletion, .. } => {
                self.apply_folder_delete(path, parent_empty, deletion, cx)
            }
            DeleteResult::Selection { item_count, result, .. } => self.apply_selection_delete(item_count, result, cx),
        }
    }
    fn apply_delete_contents(&mut self, result: anyhow::Result<files::Contents>, cx: &mut EventCx) {
        let request = match &self.overlay {
            Some(Overlay::Confirm(confirm))
                if confirm.working
                    && matches!(confirm.target, ConfirmRequest::CountItem(_) | ConfirmRequest::CountSelection(_)) =>
            {
                confirm.target.clone()
            }
            _ => return,
        };
        let contents = match result {
            Ok(contents) => contents,
            Err(e) => {
                self.overlay = None;
                cx.redraw();
                cx.toast(format!("{e:#}"), None);
                return;
            }
        };
        let (request, message) = match request {
            ConfirmRequest::CountItem(Target::Folder(path)) => {
                let message = folder_delete_message(&collections::name(&path), &contents);
                (ConfirmRequest::Item(Target::Folder(path)), message)
            }
            ConfirmRequest::CountSelection(targets) => {
                let has_folders = targets.iter().any(|t| matches!(t, Target::Folder(_)));
                let message = selection_delete_message(&contents, has_folders);
                (ConfirmRequest::Selection(targets), message)
            }
            _ => unreachable!("only folders and selections have their contents counted"),
        };
        let Some(Overlay::Confirm(confirm)) = &mut self.overlay else { return };
        confirm.finish_counting(request, message);
        cx.redraw();
    }
    pub(super) fn delete_target(&mut self, request: ConfirmRequest, cx: &mut EventCx) {
        let target = match request {
            ConfirmRequest::Item(target) => target,
            ConfirmRequest::Selection(targets) => {
                self.delete_selection(targets, cx);
                return;
            }
            ConfirmRequest::Mark(name, ids, finished) => {
                self.mark_books(&name, &ids, finished);
                return;
            }
            ConfirmRequest::CountItem(_) | ConfirmRequest::CountSelection(_) => return,
        };
        match target {
            Target::Book(id) => {
                self.overlay = None;
                self.delete(&id, cx);
            }
            Target::Group(..) => {
                if self.overlay.take().is_some() {
                    cx.redraw();
                }
            }
            Target::Folder(path) => {
                if !self.folder_protected(&path) {
                    self.request_delete(DeleteOperation::Folder(path));
                } else if self.overlay.take().is_some() {
                    cx.redraw();
                }
            }
        }
    }
    fn apply_folder_delete(&mut self, path: PathBuf, parent_empty: bool, deletion: files::Deletion, cx: &mut EventCx) {
        let closed = self
            .overlay
            .take_if(|o| {
                matches!(o, Overlay::Confirm(c) if c.working && matches!(c.target, ConfirmRequest::Item(Target::Folder(_))))
            })
            .is_some();
        for (id, _) in &deletion.books {
            self.forget_deleted(id);
        }
        match deletion.error {
            None => {
                let mut changes = self.library.remove_paths(vec![path.clone()]);
                if parent_empty && let Some(parent) = path.parent() {
                    changes.extend(self.library.add_empty_folder(parent.to_owned()));
                }
                self.apply_changes(changes, cx);
                let msg = if crate::i18n::is_ru() {
                    format!("Удалено: «{}»", collections::name(&path))
                } else {
                    format!("Deleted “{}”", collections::name(&path))
                };
                cx.toast(msg, None);
            }
            Some(e) => {
                // remove_dir_all can stop partway. Drop the books already
                // gone now; the rescan settles subfolders and the rest.
                let removed = deletion.books.len();
                if removed > 0 {
                    let changes = self.library.remove_paths(deletion.books.into_iter().map(|(_, p)| p).collect());
                    self.apply_changes(changes, cx);
                } else if closed {
                    cx.redraw();
                }
                self.library.rescan();
                cx.toast(
                    match removed {
                        0 => format!("{e:#}"),
                        n => format!("{e:#}. {} removed before it stopped.", counted(n, "book")),
                    },
                    None,
                );
            }
        }
    }
    /// Deletes the book file and its reading state. The library worker drops it
    /// from the index and removes its cached cover; this view updates at once.
    pub(super) fn delete(&mut self, id: &str, cx: &mut EventCx) {
        let Some(book) = self.book(id).cloned() else { return };
        let deletion = match files::delete_book(&book.id, &book.path, &self.store) {
            Ok(deletion) => deletion,
            Err(e) => {
                log::warn!("deleting {}: {e:#}", book.path.display());
                cx.toast(format!("Couldn't delete the book: {e:#}"), None);
                return;
            }
        };
        let changes = self.library.change_paths(deletion.changes);
        self.forget_deleted(&book.id);
        self.apply_changes(changes, cx);
        let title = crate::gfx::isolate_bidi(&book.metadata.title);
        let msg = if crate::i18n::is_ru() {
            match deletion.sidecar_error {
                None => format!("Удалено: «{title}»"),
                Some(_) => format!("Удалено «{title}», но не удалось удалить данные KOReader"),
            }
        } else {
            match deletion.sidecar_error {
                None => format!("Deleted “{title}”"),
                Some(_) => format!("Deleted “{title}”, but couldn't remove its KOReader data"),
            }
        };
        cx.toast(msg, None);
    }
}
