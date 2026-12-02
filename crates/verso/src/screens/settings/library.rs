//! Settings → Library: links to the library folders and the progress bars,
//! folder previews, series numbers and the KOReader import; the Progress
//! bars page; and the Library folders screen, the one settings page that
//! pages, since it's a list rather than settings.
use std::path::PathBuf;

use crate::geom::Rect;
use crate::gfx::{HAlign, Icon};
use crate::screens::folders::{FolderPicker, display_folder};
use crate::screens::koreader_import::{ImportSheet, Outcome};
use crate::screens::{Action, EventCx, RelayoutState, Screen};
use crate::store::{FolderPreview, ProgressStyle, Settings, Store};
use crate::ui::gesture::Gesture;
use crate::ui::theme::{INK2, LINE, Theme};
use crate::ui::widget::DrawCx;
use crate::ui::widgets::{Button, ButtonKind, IconButton, Pager, PagerEvent, TopBar};

use super::layout::CONTROL_MM;
use super::model::{Page, Row, RowEvent, RowId, Section};
use super::{Env, PageId, SettingsScreen, join, save};

const PREVIEW_NAMES: [&str; 3] = ["Stack", "Latest", "Icon"];

fn preview_note(preview: FolderPreview) -> &'static str {
    match preview {
        FolderPreview::Covers => "Four covers in a grid, most recently read first.",
        FolderPreview::Stack => "Three stacked covers, most recently read in front.",
        FolderPreview::Latest => "Cover of the most recently read book.",
        FolderPreview::Icon => "Folder icon and book count.",
    }
}

const FOLDERS_NOTE: &str = "Verso shows EPUB, PDF, comic and Markdown books from these folders and their subfolders.";

/// The note under the folders: what they do, and what removing one does.
fn folders_note(count: usize) -> String {
    if Store::library_folders_overridden() {
        "Set by VERSO_BOOKS for this session.".into()
    } else if count == 1 {
        format!("{FOLDERS_NOTE} Add another folder before removing this one.")
    } else {
        format!("{FOLDERS_NOTE} Removing a folder keeps its books and reading progress on the Kindle.")
    }
}

pub(super) fn folders_summary(count: usize) -> String {
    match count {
        1 => "1 folder".into(),
        n => format!("{n} folders"),
    }
}

pub(super) fn summary(s: &Settings, store: &Store) -> String {
    let previews = match s.folder_preview {
        FolderPreview::Covers => "cover grids",
        FolderPreview::Stack => "stacked covers",
        FolderPreview::Latest => "latest covers",
        FolderPreview::Icon => "folder icons",
    };
    join(&[
        Some(folders_summary(store.library_folders().len())),
        Some(previews.into()),
        s.series_badges.then(|| "series numbers".into()),
    ])
}

/// Removes folder `i` of `folders` and says so.
fn remove_folder(store: &Store, mut folders: Vec<PathBuf>, i: usize, cx: &mut EventCx) {
    let removed = folders.remove(i);
    match store.save_library_folders(folders) {
        Ok(()) => cx.toast(format!("Removed {}", display_folder(&removed)), None),
        Err(e) => {
            log::error!("saving library folders: {e:#}");
            cx.toast("Couldn't save library folders", None);
        }
    }
}

/// The × beside each folder; a last folder stays.
fn remove_buttons(t: &Theme, count: usize) -> Vec<IconButton> {
    let editable = !Store::library_folders_overridden();
    (0..count)
        .map(|_| {
            let mut b = IconButton::new(Icon::Close);
            b.size = Some(t.icon_small);
            b.enabled = editable && count > 1;
            b
        })
        .collect()
}

/// A folder's row: its name, its × at the right (placed), a line below.
fn draw_folder(cx: &mut DrawCx, row: Rect, folder: &std::path::Path, remove: &mut IconButton) {
    let t = cx.theme;
    remove.place(Rect::new(row.right() - t.target + t.mm(2.0), row.y, t.target, row.h));
    cx.line(&display_folder(folder), t.body, Rect { w: row.w - t.target, ..row }, HAlign::Left);
    remove.draw(cx);
    cx.hline(row.bottom() - t.hairline / 2 - 1, row.x, row.right(), t.hairline, LINE);
}

fn folder_picker(cx: &EventCx, store: &Store) -> Action {
    Action::Push(Box::new(FolderPicker::new(cx.theme, cx.screen, store.clone(), store.library_folders())))
}

pub(super) struct LibraryPage {
    env: Env,
    import: Option<ImportSheet>,
}

impl LibraryPage {
    pub(super) fn new(env: Env) -> Self {
        Self { env, import: None }
    }

    fn import_closed(&mut self, outcome: Outcome, cx: &mut EventCx) {
        self.import = None;
        if let Outcome::Imported(message) = outcome {
            cx.toast(message, None);
        }
        cx.redraw();
    }
}

impl Page for LibraryPage {
    fn id(&self) -> PageId {
        PageId::Library
    }

    fn sections(&self) -> Vec<Section> {
        let store = &self.env.store;
        let s = store.settings();
        let preview = FolderPreview::OFFERED.iter().position(|&p| p == s.folder_preview);
        vec![
            Section::new(vec![
                Row::link("folders", PageId::LibraryFolders.title())
                    .value(PageId::LibraryFolders.summary(store))
                    .keywords(&["books", "location", "add folder"])
                    .opens(PageId::LibraryFolders),
            ]),
            Section::new(vec![
                // Covers is disabled for now; see FolderPreview::OFFERED.
                Row::choice("previews", "Folder previews", PREVIEW_NAMES.to_vec(), preview)
                    .note(preview_note(s.folder_preview))
                    .variants(FolderPreview::OFFERED.map(preview_note))
                    .keywords(&["thumbnails"]),
            ]),
            Section::new(vec![
                Row::switch("series", "Series numbers on covers", s.series_badges)
                    .note("From each book’s series metadata.")
                    .keywords(&["badges"]),
                Row::link("progress_bars", PageId::ProgressBars.title())
                    .value(PageId::ProgressBars.summary(store))
                    .opens(PageId::ProgressBars),
                Row::link("koreader", "KOReader import").keywords(&["progress", "positions"]),
            ]),
        ]
    }

    fn on_row(&mut self, id: RowId, event: RowEvent, cx: &mut EventCx) -> Action {
        let store = &self.env.store;
        match (id, event) {
            ("folders", RowEvent::Tap) => {
                return Action::Push(PageId::LibraryFolders.open(cx.theme, cx.screen, &self.env));
            }
            ("progress_bars", RowEvent::Tap) => {
                return Action::Push(PageId::ProgressBars.open(cx.theme, cx.screen, &self.env));
            }
            // Collections shows the new previews when Settings closes.
            ("previews", RowEvent::Choose(i)) => {
                save(store, cx, "folder previews", |s| s.folder_preview = FolderPreview::OFFERED[i]);
            }
            ("series", RowEvent::Switch(on)) => {
                save(store, cx, "series numbers", |s| s.series_badges = on);
            }
            ("koreader", RowEvent::Tap) => {
                let (store, waker, open) = (store.clone(), self.env.waker.clone(), self.env.open_book.clone());
                self.import = Some(ImportSheet::open(cx.theme, cx.screen, store, waker, open));
            }
            _ => {}
        }
        Action::None
    }

    fn has_overlay(&self) -> bool {
        self.import.is_some()
    }

    fn draw_overlay(&mut self, cx: &mut DrawCx) {
        if let Some(sheet) = &self.import {
            sheet.draw(cx);
        }
    }

    fn overlay_gesture(&mut self, g: &Gesture, cx: &mut EventCx) -> Action {
        if let Some(sheet) = &mut self.import
            && let Some(outcome) = sheet.on_gesture(g, cx.theme)
        {
            self.import_closed(outcome, cx);
        }
        Action::None
    }

    fn on_background(&mut self, cx: &mut EventCx) {
        if let Some(sheet) = &mut self.import {
            let mut changed = false;
            if let Some(outcome) = sheet.on_background(cx.theme, &mut changed) {
                self.import_closed(outcome, cx);
            } else if changed {
                cx.redraw();
            }
        }
    }

    fn busy(&self) -> bool {
        self.import.as_ref().is_some_and(ImportSheet::busy)
    }
}

const PROGRESS_STYLES: [ProgressStyle; 2] = [ProgressStyle::Solid, ProgressStyle::Dotted];
const PROGRESS_STYLE_NAMES: [&str; 2] = ["Solid", "Dotted"];

/// "Solid", "Dotted", "Solid · by length" or "Dotted · by length".
pub(super) fn progress_summary(s: &Settings) -> String {
    let i = PROGRESS_STYLES.iter().position(|&p| p == s.library_progress_style).unwrap_or(0);
    join(&[Some(PROGRESS_STYLE_NAMES[i].into()), s.library_progress_by_length.then(|| "by length".into())])
}

/// Settings → Library → Progress bars: how the bars under library books
/// look. `Books` picks the change up when Settings closes.
pub(super) struct ProgressBarsPage {
    store: Store,
}

impl ProgressBarsPage {
    pub(super) fn new(store: Store) -> Self {
        Self { store }
    }
}

impl Page for ProgressBarsPage {
    fn id(&self) -> PageId {
        PageId::ProgressBars
    }

    fn sections(&self) -> Vec<Section> {
        let s = self.store.settings();
        let style = PROGRESS_STYLES.iter().position(|&p| p == s.library_progress_style);
        vec![Section::new(vec![
            Row::choice("progress_style", "Style", PROGRESS_STYLE_NAMES.to_vec(), style)
                .search("Progress bar style")
                .keywords(&["reading", "percent", "dots"]),
            Row::switch("progress_length", "Bar length follows book length", s.library_progress_by_length)
                .note("Longer books get longer bars.")
                .keywords(&["size", "pages"]),
        ])]
    }

    fn on_row(&mut self, id: RowId, event: RowEvent, cx: &mut EventCx) -> Action {
        match (id, event) {
            ("progress_style", RowEvent::Choose(i)) => {
                save(&self.store, cx, "progress bars", |s| s.library_progress_style = PROGRESS_STYLES[i]);
            }
            ("progress_length", RowEvent::Switch(on)) => {
                save(&self.store, cx, "progress bars", |s| s.library_progress_by_length = on);
            }
            _ => {}
        }
        Action::None
    }
}

/// Settings → Library → Library folders: every folder with its ×, a page
/// at a time, then Add folder and the note.
pub(super) struct FoldersScreen {
    top: TopBar,
    store: Store,
    content: Rect,
    folders: Vec<PathBuf>,
    removes: Vec<IconButton>,
    pager: Pager,
    add: Button,
    /// `Store::settings_saves` when the folders were read.
    settings_seen: u64,
}

impl FoldersScreen {
    pub(super) fn new(t: &Theme, screen: Rect, store: Store) -> Self {
        let mut top = TopBar::new(PageId::LibraryFolders.title(), true);
        top.show_battery = true;
        top.place(screen, t);
        let content = screen.split_top(t.top_bar).1.inset(t.margin);
        let mut pager = Pager::new(1);
        pager.place(Rect::new(content.x, content.bottom() - t.mm(11.0), content.w, t.mm(11.0)), t);
        let mut this = Self {
            top,
            settings_seen: store.settings_saves(),
            store,
            content,
            folders: Vec::new(),
            removes: Vec::new(),
            pager,
            add: Button::new("Add folder", ButtonKind::Secondary).with_icon(Icon::Folder),
        };
        this.load(t);
        this
    }

    fn load(&mut self, t: &Theme) {
        self.settings_seen = self.store.settings_saves();
        self.folders = self.store.library_folders();
        self.removes = remove_buttons(t, self.folders.len());
        self.add.enabled = !Store::library_folders_overridden();
        let page = self.pager.page;
        self.pager.set(page, self.folders.len().div_ceil(self.per_page(t)));
    }

    /// Rows that fit above the add button, the note and the pager.
    fn per_page(&self, t: &Theme) -> usize {
        let space = self.pager.rect().y - t.mm(24.0) - self.content.y;
        (space / t.row).max(1) as usize
    }

    fn visible(&self, t: &Theme) -> std::ops::Range<usize> {
        let per = self.per_page(t);
        let start = (self.pager.page * per).min(self.folders.len());
        start..(start + per).min(self.folders.len())
    }
}

impl Screen for FoldersScreen {
    fn name(&self) -> &'static str {
        PageId::LibraryFolders.title()
    }

    fn relayout_state(&self, state: &mut RelayoutState) {
        state.settings.push(SettingsScreen::Page(PageId::LibraryFolders));
    }

    fn can_auto_turn(&self) -> bool {
        true
    }

    /// The folder picker added one.
    fn on_return(&mut self, cx: &mut EventCx) {
        self.load(cx.theme);
        cx.redraw();
    }

    fn draw(&mut self, cx: &mut DrawCx) {
        let t = cx.theme;
        self.top.draw(cx);
        let c = self.content;
        let range = self.visible(t);
        for (k, i) in range.clone().enumerate() {
            let row = Rect::new(c.x, c.y + k as i32 * t.row, c.w, t.row);
            draw_folder(cx, row, &self.folders[i], &mut self.removes[i]);
        }
        let y = c.y + range.len() as i32 * t.row + t.mm(3.0);
        self.add.place(Rect::new(c.x, y, c.w, t.mm(CONTROL_MM)), t);
        self.add.draw(cx);
        let note = folders_note(self.folders.len());
        let y = self.add.rect().bottom() + t.mm(2.0);
        cx.paragraph(&note, t.small.gray(INK2), Rect::new(c.x, y, c.w, t.mm(14.0)), HAlign::Left);
        self.pager.draw(cx);
    }

    fn on_gesture(&mut self, g: Gesture, cx: &mut EventCx) -> Action {
        cx.redraw();
        if self.top.on_gesture(&g) {
            return Action::Pop;
        }
        if let Some(PagerEvent::Changed(_)) = self.pager.on_gesture(&g) {
            return Action::None;
        }
        if let Gesture::Swipe { dir, .. } = g
            && self.pager.on_swipe(dir).is_some()
        {
            return Action::None;
        }
        if self.add.on_gesture(&g) {
            return folder_picker(cx, &self.store);
        }
        if let Some(i) = self.visible(cx.theme).find(|&i| self.removes[i].on_gesture(&g)) {
            remove_folder(&self.store, self.folders.clone(), i, cx);
            self.load(cx.theme);
        }
        Action::None
    }

    fn on_background(&mut self, cx: &mut EventCx) {
        if self.store.settings_saves() != self.settings_seen {
            self.load(cx.theme);
            cx.redraw();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::screen::SettingsPage;
    use super::super::screen::tests::{draw, env, settle, tap};
    use super::*;
    use crate::ui::theme::PAPER;

    fn folders(store: &Store, names: &[&str]) {
        store.update_settings(|s| s.library_folders = Some(names.iter().map(PathBuf::from).collect())).unwrap();
    }

    /// Library links to the Library folders screen with their count,
    /// however many there are. There a folder is removed with its ×, a last
    /// one stays, Add folder opens the picker, and many folders page above
    /// the bottom margin.
    #[test]
    fn folders_are_linked_listed_removed_and_added() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::at(dir.path().join("data"));
        folders(&store, &["/a", "/b"]);
        let (t, screen) = (Theme::for_dpi(300), Rect::new(0, 0, 1272, 1696));
        let mut page = SettingsPage::new(&t, screen, store.clone(), LibraryPage::new(env(&store)));
        draw(&mut page, &t, screen);
        assert_eq!(PageId::LibraryFolders.summary(&store), "2 folders");
        let link = page.control("folders");
        assert!(matches!(tap(&mut page, &t, screen, link).0, Action::Push(_)));
        let mut s = FoldersScreen::new(&t, screen, store.clone());
        draw(&mut s, &t, screen);
        let remove = s.removes[0].rect();
        let (_, toast) = tap(&mut s, &t, screen, remove);
        assert_eq!(toast.as_deref(), Some("Removed /a"));
        assert_eq!(store.library_folders(), [PathBuf::from("/b")]);
        draw(&mut s, &t, screen);
        assert!(!s.removes[0].enabled, "the last folder stays");
        let add = s.add.rect();
        let (Action::Push(picker), _) = tap(&mut s, &t, screen, add) else { panic!("Add folder opens the picker") };
        assert_eq!(picker.name(), "FolderPicker");

        let many: Vec<String> = (0..12).map(|i| format!("/folder-{i}")).collect();
        folders(&store, &many.iter().map(String::as_str).collect::<Vec<_>>());
        assert_eq!(PageId::LibraryFolders.summary(&store), "12 folders");
        for (w, h, dpi) in crate::ui::fit::SCREENS {
            let (t, screen) = (Theme::for_dpi(dpi), Rect::new(0, 0, w, h));
            let mut s = FoldersScreen::new(&t, screen, store.clone());
            let canvas = draw(&mut s, &t, screen);
            let margin = &canvas.gray_data()[(s.content.bottom() * w) as usize..];
            assert!(margin.iter().all(|&g| g == PAPER), "{w}x{h}: the folders reach the bottom margin");
            assert!(s.pager.pages > 1 && s.add.rect().bottom() < s.pager.rect().y, "{w}x{h}");
        }
    }

    /// The import from KOReader: Cancel writes nothing, Import leaves out
    /// the book open under Settings.
    #[test]
    fn koreader_import_leaves_out_the_open_book() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let store = Store::at(dir.path().join("data"));
        let lib = dir.path().join("lib");
        let books: Vec<_> = (0..2)
            .map(|i| crate::library::Book {
                path: lib.join(format!("{i}.epub")),
                ..crate::library::selection_tests::book(i)
            })
            .collect();
        for book in &books {
            let path = crate::koreader::metadata_path(&book.path).unwrap();
            std::fs::create_dir_all(path.parent().unwrap())?;
            std::fs::write(&path, "return { last_xpointer = '/k', percent_finished = 0.25 }")?;
        }
        store.save_library(&crate::library::LibraryIndex { books, ..Default::default() })?;
        let (t, screen) = (Theme::for_dpi(300), Rect::new(0, 0, 1272, 1696));
        let env = Env { open_book: Some("1".into()), ..env(&store) };
        let mut page = SettingsPage::new(&t, screen, store.clone(), LibraryPage::new(env));
        draw(&mut page, &t, screen);
        let row = page.control("koreader");
        // Cancel: nothing written.
        tap(&mut page, &t, screen, row);
        assert!(page.page.import.is_some() && !page.can_auto_turn());
        settle(&mut page, &t, screen);
        draw(&mut page, &t, screen);
        let cancel = page.page.import.as_ref().unwrap().button("Cancel").unwrap();
        tap(&mut page, &t, screen, cancel);
        assert!(page.page.import.is_none());
        assert!(store.book("0").position.0.is_empty());
        // Import: the open book is left out.
        tap(&mut page, &t, screen, row);
        settle(&mut page, &t, screen);
        let import = page.page.import.as_ref().unwrap().button("Import").unwrap();
        assert_eq!(tap(&mut page, &t, screen, import).1, None);
        let toast = settle(&mut page, &t, screen);
        assert_eq!(toast.as_deref(), Some("Imported KOReader progress for 1 book"));
        assert!(page.page.import.is_none());
        assert_eq!((store.book("0").position.0.as_str(), store.book("1").position.0.as_str()), ("/k", ""));
        Ok(())
    }
}
