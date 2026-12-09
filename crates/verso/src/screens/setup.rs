//! First-time setup: a few pages over Home on the first launch (Welcome,
//! Library, Turning pages, Your page, From KOReader, Ready), with Back /
//! Skip / Next and "2 of 6". Every choice
//! is saved the moment it is made, through the same settings as Settings;
//! only Skip and Ready set `Settings::setup_done`, so quitting midway
//! shows setup again from Welcome with the choices in place. Settings →
//! Help → *Run setup again* pushes the same screen over Settings.
//!
//! Turning a page redraws the content area (a `Ui` refresh of what
//! changed); trying a zone on the sketch updates the sketch only.
//!
//! Your page is the Layout editor embedded with sample bar values; each
//! change is saved at once, and a reader open underneath picks it up.
//!
//! The Library page is a [`FolderChoice`] that ticks the folders it finds
//! with books on a first setup (the walk starts when setup opens), with
//! Wi-Fi transfer under it while there are no books.
//!
//! From KOReader shows only when KOReader is installed (decided when setup
//! opens, so the page count stays). Leaving the Library page hands the
//! chosen folders to the library worker; the page waits until a scan of
//! exactly those folders has finished (the bulk scan reads `library.json`),
//! then shows the bulk import's preview and *Import*. While a book is open
//! the worker is paused, so the page reads the saved index as it is.

use std::path::PathBuf;

use crate::document::TocEntry;
use crate::geom::{Point, Rect};
use crate::gfx::{HAlign, Icon, TextRenderer};
use crate::i18n::{self, Language, tr};
use crate::library::worker::Worker as LibraryWorker;
use crate::platform::{DeviceModel, Waker};
use crate::reader::{BOOKMARK_CORNER_MM, Zone, tap_zone};
use crate::screens::folder_choice::FolderChoice;
use crate::screens::folders::FolderPicker;
use crate::screens::koreader_import::{self, Flow};
use crate::screens::reader::layout::{LayoutView, sample_data, sample_toc};
use crate::screens::settings::{draw_zones, switch_row};
use crate::screens::transfer::TransferScreen;
use crate::screens::{Action, EventCx, RelayoutState, Screen, untested};
use crate::store::{Settings, Store, TapZones};
use crate::ui::gesture::Gesture;
use crate::ui::theme::{INK2, Theme};
use crate::ui::widget::{DrawCx, Press, PressEvent};
use crate::ui::widgets::{Button, ButtonKind, MenuEvent, PopupMenu, Segmented, Toggle, TopBar};
use verso_update::check::CHECK_EVERY;

/// True until setup was finished or skipped once.
pub fn due(settings: &Settings) -> bool {
    !settings.setup_done
}

/// The untested-model line for Welcome, which replaces the notice: the
/// model counts as seen once setup shows it.
pub fn untested_note(store: &Store, model: &DeviceModel) -> Option<String> {
    if !untested::due(&store.settings(), model) {
        return None;
    }
    if let Err(e) = untested::mark_seen(store, &model.key) {
        log::warn!("couldn't remember the untested-model notice: {e:#}");
    }
    Some(untested::message(model))
}

/// The pages' content area: under the top bar, above Back and Next.
pub(crate) fn body_rect(t: &Theme, screen: Rect) -> Rect {
    let content = screen.split_top(t.top_bar).1.inset(t.margin);
    let top = content.y + t.mm(4.0);
    Rect::new(content.x, top, content.w, content.bottom() - t.button_h - t.mm(6.0) - top)
}

/// Where setup was before the display turned.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SetupResume {
    pub page: usize,
    /// The untested-model line on Welcome.
    pub note: Option<String>,
    /// The From KOReader page is shown.
    pub koreader: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Page {
    Welcome,
    Library,
    Turning,
    Layout,
    Koreader,
    Ready,
}

impl Page {
    fn title(self) -> &'static str {
        match self {
            Page::Welcome => crate::i18n::tr("Welcome"),
            Page::Library => crate::i18n::tr("Library"),
            Page::Turning => crate::i18n::tr("Turning pages"),
            Page::Layout => crate::i18n::tr("Your page"),
            Page::Koreader => crate::i18n::tr("From KOReader"),
            Page::Ready => crate::i18n::tr("Ready"),
        }
    }
}

fn gestures() -> [(Icon, &'static str); 4] {
    [
        (Icon::Menu, crate::i18n::tr("Tap the middle of a page for the menu.")),
        (Icon::Sun, crate::i18n::tr("Swipe down from the top for light, Wi-Fi and Settings.")),
        (Icon::BookOpen, crate::i18n::tr("Long-press a word to look it up in the dictionary.")),
        (Icon::BookmarkFilled, crate::i18n::tr("Tap the top-right corner to bookmark a page.")),
    ]
}

fn koreader_intro() -> &'static str {
    crate::i18n::tr(
        "Bring reading progress, highlights, notes and bookmarks over from KOReader, for every book in your library.",
    )
}

pub struct SetupScreen {
    store: Store,
    waker: Waker,
    screen: Rect,
    pages: Vec<Page>,
    page: usize,
    note: Option<String>,
    top: TopBar,
    skip: Button,
    back: Button,
    next: Button,
    /// The page count between Back and Next.
    count: Rect,
    /// Between the top bar and the buttons.
    body: Rect,
    // Welcome
    language: Button,
    lang_menu: Option<PopupMenu>,
    start: Button,
    skip_setup: Button,
    // Library: the folders as switches, filled in by a walk of the storage.
    folders: FolderChoice,
    intro: Rect,
    transfer: Button,
    add_folder: Button,
    // Turning pages: the zones, a sketch of a page with them drawn in, the
    // zone last tapped on it, and the corner switch.
    zones: Segmented,
    sketch: Rect,
    sketch_press: Press,
    tried: Option<Zone>,
    caption: Rect,
    corner: Toggle,
    /// The column of the switch rows (Turning pages and Ready).
    switches: Rect,
    // Your page, with sample bar values.
    layout: LayoutView,
    sample_toc: Vec<TocEntry>,
    // From KOReader: the library worker (only with the page), the import
    // once the library was scanned, and the folders it scanned.
    library: Option<LibraryWorker>,
    /// The book open in the reader under Settings: the import leaves it out.
    open: Option<String>,
    flow: Option<Flow>,
    flow_folders: Vec<PathBuf>,
    import: Button,
    // Ready
    auto_check: Toggle,
    finish: Button,
}

impl SetupScreen {
    pub fn new(t: &Theme, screen: Rect, store: Store, waker: Waker, note: Option<String>) -> Self {
        let koreader = crate::koreader::bulk::koreader_dir().is_some_and(|k| k.is_dir());
        Self::build(t, screen, store, waker, note, koreader)
    }

    /// The book open in the reader underneath, which the import leaves out.
    /// A scan started before (setup resumed on From KOReader) starts again.
    pub fn with_open_book(mut self, open: Option<String>) -> Self {
        self.open = open;
        if !self.importing() {
            self.flow = None;
        }
        self.sync_koreader();
        self
    }

    fn build(t: &Theme, screen: Rect, store: Store, waker: Waker, note: Option<String>, koreader: bool) -> Self {
        let settings = store.settings();
        let mut pages = vec![Page::Welcome, Page::Library, Page::Turning, Page::Layout, Page::Ready];
        if koreader {
            pages.insert(4, Page::Koreader);
        }
        let library = koreader.then(|| store.library_worker(waker.clone()));
        let mut top = TopBar::new("", false);
        top.place(screen, t);
        let content = screen.split_top(t.top_bar).1.inset(t.margin);
        let mut skip = Button::new(crate::i18n::tr("Skip"), ButtonKind::Secondary);
        let skip_w = t.mm(20.0);
        let skip_h = t.button_h.min(t.top_bar - t.mm(3.0));
        skip.place(Rect::new(screen.right() - t.margin - skip_w, (t.top_bar - skip_h) / 2, skip_w, skip_h), t);
        top.trailing = skip_w + t.mm(2.0);

        let nav = Rect::new(content.x, content.bottom() - t.button_h, content.w, t.button_h);
        let nav_w = t.mm(34.0).min(content.w / 3);
        let mut back = Button::new(crate::i18n::tr("Back"), ButtonKind::Secondary).with_icon(Icon::ChevronLeft);
        back.place(nav.split_left(nav_w).0, t);
        let mut next = Button::new(crate::i18n::tr("Next"), ButtonKind::Primary);
        next.place(nav.split_right(nav_w).0, t);
        let mut finish = Button::new(crate::i18n::tr("Start reading"), ButtonKind::Primary);
        finish.place(nav.split_right(nav_w).0, t);
        let count = Rect { x: nav.x + nav_w, w: nav.w - 2 * nav_w, ..nav };
        let body = body_rect(t, screen);
        let layout = LayoutView::embedded(t, screen, body, &settings.page_layout, &settings.typography);

        // Welcome: the two buttons at the bottom, centred, and the language
        // selector above them.
        let w = content.w.min(t.mm(80.0));
        let x = content.x + (content.w - w) / 2;
        let mut skip_setup = Button::new(tr("Skip setup"), ButtonKind::Secondary);
        skip_setup.place(Rect::new(x, nav.y, w, t.button_h), t);
        let mut start = Button::new(tr("Start"), ButtonKind::Primary);
        start.place(Rect::new(x, nav.y - t.mm(3.0) - t.button_h, w, t.button_h), t);
        let mut language = Button::new(settings.language.label(), ButtonKind::Secondary).with_icon(Icon::Globe);
        language.place(Rect::new(x, start.rect().y - t.mm(4.0) - t.button_h, w, t.button_h), t);

        // Turning pages: the sketch below the zones in portrait, with the
        // caption and the corner switch under it; on the left in landscape.
        let landscape = screen.w > screen.h;
        let (left, right) = if landscape {
            let gap = t.mm(10.0);
            let w = (body.w - gap) / 2;
            (Rect { w, ..body }, Rect { x: body.right() - w, w, ..body })
        } else {
            (body, body)
        };
        let selected = TapZones::ALL.iter().position(|&z| z == settings.tap_zones).unwrap_or(0);
        let mut zones = Segmented::texts(
            &[crate::i18n::tr("Standard"), crate::i18n::tr("Left-handed"), crate::i18n::tr("Halves")],
            selected,
        );
        // The page title names them: no section label above the zones.
        zones.place(Rect::new(right.x, right.y, right.w, t.button_h));
        let (sketch_area, caption, switches_top) = if landscape {
            let caption = Rect::new(right.x, zones.rect().bottom() + t.mm(4.0), right.w, t.mm(10.0));
            (left, caption, caption.bottom() + t.mm(4.0))
        } else {
            // The switch row: a label line and a note.
            let switches_top = body.bottom() - t.mm(14.0);
            let caption = Rect::new(body.x, switches_top - t.mm(12.0), body.w, t.mm(10.0));
            let top = zones.rect().bottom() + t.mm(5.0);
            (Rect::new(body.x, top, body.w, caption.y - t.mm(2.0) - top), caption, switches_top)
        };
        // Shaped like the screen, as large as fits, centred.
        let h = sketch_area.h.min(sketch_area.w * screen.h / screen.w.max(1)).max(0);
        let w = h * screen.w / screen.h.max(1);
        let sketch = Rect::new(sketch_area.x + (sketch_area.w - w) / 2, sketch_area.y, w, h);
        let switches = Rect { y: switches_top, h: body.bottom() - switches_top, ..right };
        let mut corner = Toggle::new(settings.bookmark_corner);
        corner.place(switches.right(), switches.y + t.mm(4.0), t);
        let mut auto_check = Toggle::new(settings.check_updates);
        auto_check.place(body.right(), body.y, t);

        // Library: the intro, the rows with a line of status under them
        // (and Wi-Fi transfer when there are no books), a pager, and the
        // add button at the bottom.
        let intro = Rect::new(body.x, body.y, body.w, t.mm(12.0));
        let mut add_folder = Button::new(tr("Add another folder…"), ButtonKind::Secondary);
        add_folder.place(Rect::new(body.x, body.bottom() - t.button_h, body.w, t.button_h), t);
        let pager = Rect::new(body.x, add_folder.rect().y - t.mm(13.0), body.w, t.mm(11.0));
        let list_top = intro.bottom() + t.mm(2.0);
        let list_rect = Rect::new(body.x, list_top, body.w, pager.y - list_top);
        // Wi-Fi transfer goes under the status line while there are no books.
        let mut folders = FolderChoice::new(t, store.clone(), waker.clone(), true);
        folders.place(list_rect, pager, t.mm(2.0) + t.button_h, t);
        let transfer = Button::new(tr("Wi-Fi transfer"), ButtonKind::Primary).with_icon(Icon::Transfer);
        // From KOReader: at the bottom of the body, or of its left column in
        // landscape (the text takes the right one).
        let mut import = Button::new(tr("Import"), ButtonKind::Primary);
        let import_w = if landscape { (body.w - t.mm(6.0)) / 3 } else { body.w };
        import.place(Rect { w: import_w, ..add_folder.rect() }, t);

        let mut this = Self {
            store,
            waker,
            screen,
            pages,
            page: 0,
            note,
            top,
            skip,
            back,
            next,
            count,
            body,
            language,
            lang_menu: None,
            start,
            skip_setup,
            folders,
            intro,
            transfer,
            add_folder,
            zones,
            sketch,
            sketch_press: Press::default(),
            tried: None,
            caption,
            corner,
            switches,
            layout,
            sample_toc: sample_toc(),
            library,
            open: None,
            flow: None,
            flow_folders: Vec::new(),
            import,
            auto_check,
            finish,
        };
        this.go(0);
        this
    }

    /// Setup rebuilt after the display turned, on the page it showed.
    pub fn resume(t: &Theme, screen: Rect, store: Store, waker: Waker, state: &SetupResume) -> Self {
        let mut this = Self::build(t, screen, store, waker, state.note.clone(), state.koreader);
        this.go(state.page);
        this
    }

    fn current(&self) -> Page {
        self.pages[self.page]
    }

    fn go(&mut self, page: usize) {
        self.page = page.min(self.pages.len() - 1);
        self.top.title = self.current().title().into();
        self.tried = None;
        self.sync_koreader();
    }

    fn save(&self, cx: &mut EventCx, what: &str, change: impl FnOnce(&mut Settings)) -> bool {
        match self.store.update_settings(change) {
            Ok(_) => true,
            Err(e) => {
                log::error!("saving {what}: {e:#}");
                let msg = if i18n::is_ru() {
                    format!("Не удалось сохранить: {what}")
                } else {
                    format!("Couldn't save {what}")
                };
                cx.toast(msg, None);
                false
            }
        }
    }

    /// Skip, Skip setup or Start reading: setup is done.
    fn finish(&mut self, cx: &mut EventCx) -> Action {
        self.folders.save(cx);
        if !self.store.settings().setup_done {
            self.save(cx, "settings", |s| s.setup_done = true);
        }
        Action::Pop
    }

    fn corner_px(&self, t: &Theme) -> Option<i32> {
        self.corner.on.then(|| t.mm(BOOKMARK_CORNER_MM) * self.sketch.w / self.screen.w.max(1))
    }

    fn draw_welcome(&mut self, cx: &mut DrawCx) {
        let t = cx.theme;
        let c = self.body;
        let title = Rect::new(c.x, c.y + c.h / 5, c.w, t.mm(14.0));
        cx.icon(Icon::BookOpen, Rect { y: title.y - t.mm(8.0), h: t.mm(8.0), ..title }, t.icon, crate::ui::theme::INK);
        cx.line("Verso", t.title, title, HAlign::Center);
        let text = tr("A few choices before you start. Each one can be changed later in Settings.");
        let w = c.w.min(t.mm(100.0));
        let x = c.x + (c.w - w) / 2;
        let h = cx.text.measure(text, t.body, Some(w as f32)).1.ceil() as i32;
        let line = Rect::new(x, title.bottom() + t.mm(3.0), w, h);
        cx.paragraph(text, t.body, line, HAlign::Center);
        if let Some(note) = &self.note {
            let style = t.small.gray(INK2);
            let h = cx.text.measure(note, style, Some(w as f32)).1.ceil() as i32;
            cx.paragraph(note, style, Rect::new(x, line.bottom() + t.mm(5.0), w, h), HAlign::Center);
        }
        self.language.draw(cx);
        self.start.draw(cx);
        self.skip_setup.draw(cx);
        if let Some(menu) = &self.lang_menu {
            menu.draw(cx);
        }
    }

    // ---- Library ----

    fn draw_library(&mut self, cx: &mut DrawCx) {
        let t = cx.theme;
        let intro = tr(
            "Verso shows EPUB, PDF, FB2, comic, Markdown and text books in the folders switched on here, and in their subfolders.",
        );
        cx.paragraph(intro, t.body, self.intro, HAlign::Left);
        self.folders.draw(cx);
        if self.folders.no_books() {
            let status = self.folders.status_rect(t);
            let w = status.w.min(t.mm(70.0));
            self.transfer.place(Rect::new(status.x, status.bottom() + t.mm(2.0), w, t.button_h), t);
            self.transfer.draw(cx);
        }
        self.add_folder.enabled = !Store::library_folders_overridden();
        self.add_folder.draw(cx);
    }

    fn library_gesture(&mut self, g: &Gesture, cx: &mut EventCx) -> Action {
        if self.folders.on_gesture(g, cx) {
            return Action::None;
        }
        if self.folders.no_books() && self.transfer.on_gesture(g) {
            self.folders.save(cx);
            return Action::Push(Box::new(TransferScreen::new(
                cx.theme,
                self.screen,
                self.store.clone(),
                self.waker.clone(),
            )));
        }
        if self.add_folder.on_gesture(g) {
            self.folders.save(cx);
            return Action::Push(Box::new(FolderPicker::new(
                cx.theme,
                self.screen,
                self.store.clone(),
                self.folders.folders().to_vec(),
            )));
        }
        Action::None
    }

    fn draw_turning(&mut self, cx: &mut DrawCx) {
        let t = cx.theme;
        self.zones.draw(cx);
        let zones = TapZones::ALL[self.zones.selected];
        draw_zones(cx, self.sketch, zones, self.corner_px(t), self.tried);
        let caption = match self.tried {
            None => tr("Tap the page above to try it. Swiping left or right also turns pages."),
            Some(Zone::Back) => tr("Back: the previous page."),
            Some(Zone::Forward) => tr("Next: the next page."),
            Some(Zone::Menu) => tr("Menu: contents, notes, text size and more."),
            Some(Zone::Bookmark) => tr("Bookmark: marks the page, or removes its mark."),
        };
        let caption = if self.screen.w > self.screen.h {
            if i18n::is_ru() {
                caption.replace("выше", "слева")
            } else {
                caption.replace("above", "on the left")
            }
        } else {
            caption.into()
        };
        cx.paragraph(&caption, t.small.gray(INK2), self.caption, HAlign::Left);
        let s = self.switches;
        let corner = (tr("Tap the top-right corner to bookmark"), tr("Tap it again to remove the bookmark."));
        switch_row(cx, &mut self.corner, corner, s.x, s.y, s.w);
    }

    fn draw_ready(&mut self, cx: &mut DrawCx) {
        let t = cx.theme;
        let c = self.body;
        let mut y = c.y;
        let text_x = c.x + t.icon + t.mm(4.0);
        let text_w = c.right() - text_x;
        // Each icon centred on its text's first line.
        let line_h = cx.text.measure("Tap", t.body, None).1.ceil() as i32;
        for (icon, text) in gestures() {
            let h = (cx.text.measure(text, t.body, Some(text_w as f32)).1.ceil() as i32).max(t.icon);
            cx.icon(icon, Rect::new(c.x, y, t.icon, line_h), t.icon, crate::ui::theme::INK);
            cx.paragraph(text, t.body, Rect::new(text_x, y, text_w, h), HAlign::Left);
            y += h + t.mm(5.0);
        }
        y += t.mm(3.0);
        let hours = CHECK_EVERY / 3600;
        let every = if i18n::is_ru() {
            format!("Каждые {hours} ч., только при включённом Wi-Fi.")
        } else {
            format!("Every {hours} hours, only when Wi-Fi is already on.")
        };
        let updates = (tr("Check for updates automatically"), every.as_str());
        y = switch_row(cx, &mut self.auto_check, updates, c.x, y, c.w);
        cx.paragraph(
            tr("Run setup again: Settings → Help."),
            t.small.gray(INK2),
            Rect::new(c.x, y, c.w, t.mm(6.0)),
            HAlign::Left,
        );
    }

    // ---- From KOReader ----

    /// Hands the chosen folders to the library and, on the page, starts the
    /// KOReader scan once the library scanned them. A preview for other
    /// folders (the user went back and changed them) starts again.
    fn sync_koreader(&mut self) {
        let Some(library) = &self.library else { return };
        let folders = self.store.library_folders();
        library.set_roots(folders.clone());
        if self.current() != Page::Koreader {
            return;
        }
        if self.flow.as_ref().is_some_and(|f| !f.importing()) && self.flow_folders != folders {
            self.flow = None;
        }
        if self.flow.is_none() && (library.scanned().as_ref() == Some(&folders) || library.paused()) {
            self.flow = Some(Flow::scan(self.store.clone(), self.waker.clone(), self.open.clone()));
            self.flow_folders = folders;
        }
    }

    fn importing(&self) -> bool {
        self.flow.as_ref().is_some_and(Flow::importing)
    }

    fn sync_nav_enabled(&mut self) {
        let enabled = !self.importing();
        self.skip.enabled = enabled;
        self.back.enabled = enabled;
        self.next.enabled = enabled;
    }

    /// From KOReader's intro, and the area for the import's text under it.
    /// In landscape the intro and *Import* share the left column.
    fn koreader_areas(&self, text: &mut TextRenderer, t: &Theme) -> (Rect, Rect) {
        let c = self.body;
        let w = self.import.rect().w;
        let h = text.measure(koreader_intro(), t.body, Some(w as f32)).1.ceil() as i32;
        let intro = Rect { w, h, ..c };
        if w < c.w {
            // No button under the text: it may run to just above Back / Next.
            let x = c.x + w + t.mm(6.0);
            return (intro, Rect { x, w: c.right() - x, h: self.back.rect().y - t.mm(2.0) - c.y, ..c });
        }
        let y = c.y + h + t.mm(6.0);
        (intro, Rect::new(c.x, y, c.w, self.import.rect().y - t.mm(3.0) - y))
    }

    fn draw_koreader(&mut self, cx: &mut DrawCx) {
        let t = cx.theme;
        let (intro, text) = self.koreader_areas(cx.text, t);
        cx.paragraph(koreader_intro(), t.body, intro, HAlign::Left);
        match &self.flow {
            None => koreader_import::draw_text(cx, tr("Waiting for the library scan…"), "", text),
            Some(flow) => {
                let (main, note) = flow.text();
                koreader_import::draw_text(cx, &main, note, text);
            }
        }
        if self.flow.as_ref().is_some_and(Flow::importable) {
            self.import.draw(cx);
        }
    }

    fn koreader_gesture(&mut self, g: &Gesture) {
        if let Some(flow) = &mut self.flow
            && flow.importable()
            && self.import.on_gesture(g)
        {
            flow.import();
            self.sync_nav_enabled();
        }
    }

    /// Your page: the editor takes the gesture; a change is saved at once.
    fn layout_gesture(&mut self, g: &Gesture, cx: &mut EventCx) {
        self.layout.on_gesture(g, cx.theme, &sample_data(&self.sample_toc));
        let layout = self.layout.layout.clone();
        let saved = self.store.settings().page_layout;
        if layout != saved && !self.save(cx, "the page layout", |s| s.page_layout = layout) {
            self.layout.reset(&saved);
        }
    }

    fn turning_gesture(&mut self, g: &Gesture, cx: &mut EventCx) {
        if let Some(i) = self.zones.on_gesture(g) {
            if self.save(cx, "tap zones", |s| s.tap_zones = TapZones::ALL[i]) {
                self.tried = None;
            } else {
                let current = self.store.settings().tap_zones;
                self.zones.selected = TapZones::ALL.iter().position(|&z| z == current).unwrap_or(0);
            }
        }
        if let Some(on) = self.corner.on_gesture(g)
            && !self.save(cx, "the corner tap", |s| s.bookmark_corner = on)
        {
            self.corner.on = !on;
        }
        if let Some(PressEvent::Tap) = self.sketch_press.on_gesture(g, self.sketch) {
            let inner = self.sketch.inset(cx.theme.border);
            let zones = TapZones::ALL[self.zones.selected];
            self.tried = Some(tap_zone(inner, g.pos(), zones, self.corner_px(cx.theme), false));
        }
    }
}

impl Screen for SetupScreen {
    fn allows_top_drawer(&self) -> bool {
        true
    }

    /// Takes the folders the walk found and saves the ticked ones when it
    /// ends; follows the library scan and the KOReader import.
    fn on_background(&mut self, cx: &mut EventCx) {
        let waiting = self.flow.is_none();
        self.sync_koreader();
        let (moved, _) = self.flow.as_mut().map_or((false, None), Flow::on_background);
        self.sync_nav_enabled();
        if self.current() == Page::Koreader && (moved || waiting != self.flow.is_none()) {
            cx.redraw();
        }
        if self.folders.on_background(cx) && self.current() == Page::Library {
            cx.redraw();
        }
    }

    /// Back from the folder picker or Wi-Fi transfer: count again.
    fn on_return(&mut self, cx: &mut EventCx) {
        self.folders.reload(cx.theme);
        cx.redraw();
    }

    /// Scripted screenshots wait for the walk, and on From KOReader for the
    /// library scan and the KOReader scan.
    fn busy(&self) -> bool {
        let koreader = self.current() == Page::Koreader && self.flow.as_ref().is_none_or(Flow::busy);
        self.folders.busy() || koreader
    }

    fn relayout_state(&self, state: &mut RelayoutState) {
        let koreader = self.library.is_some();
        state.setup = Some(SetupResume { page: self.page, note: self.note.clone(), koreader });
    }

    /// Not during the KOReader import, which a rebuild would cancel, or
    /// with the slot picker open on Your page.
    fn can_auto_turn(&self) -> bool {
        !self.importing() && !self.layout.picker_open()
    }

    fn draw(&mut self, cx: &mut DrawCx) {
        let page = self.current();
        if page == Page::Welcome {
            self.draw_welcome(cx);
            return;
        }
        self.sync_nav_enabled();
        self.top.draw(cx);
        if page != Page::Ready {
            self.skip.draw(cx);
        }
        match page {
            Page::Welcome => {}
            Page::Library => self.draw_library(cx),
            Page::Turning => self.draw_turning(cx),
            // Below: its slot picker opens over the buttons.
            Page::Layout => {}
            Page::Koreader => self.draw_koreader(cx),
            Page::Ready => self.draw_ready(cx),
        }
        self.back.draw(cx);
        let count = if i18n::is_ru() {
            format!("{} из {}", self.page + 1, self.pages.len())
        } else {
            format!("{} of {}", self.page + 1, self.pages.len())
        };
        cx.line(&count, cx.theme.small.gray(INK2), self.count, HAlign::Center);
        if page == Page::Ready {
            self.finish.draw(cx)
        } else {
            self.next.draw(cx)
        }
        if page == Page::Layout {
            self.layout.draw(cx, &sample_data(&self.sample_toc));
        }
    }

    fn on_key(&mut self, key: crate::platform::KeyAction, cx: &mut EventCx) -> Action {
        if self.current() == Page::Library && self.folders.on_key(key) {
            cx.redraw();
        }
        Action::None
    }

    fn on_gesture(&mut self, g: Gesture, cx: &mut EventCx) -> Action {
        cx.redraw();
        let page = self.current();
        if page == Page::Welcome {
            if let Some(menu) = &mut self.lang_menu {
                match menu.on_gesture(&g, cx.theme) {
                    Some(MenuEvent::Chosen(i)) => {
                        self.lang_menu = None;
                        if let Some(&lang) = Language::ALL.get(i)
                            && lang != self.store.settings().language
                            && self.save(cx, "language", |s| s.language = lang)
                        {
                            i18n::set(lang);
                            return Action::Language;
                        }
                    }
                    Some(MenuEvent::Dismissed | MenuEvent::Switched(_)) => self.lang_menu = None,
                    None => {}
                }
                return Action::None;
            }
            if self.language.on_gesture(&g) {
                let items = Language::ALL.iter().map(|&l| (None, l.label().to_owned())).collect();
                let r = self.language.rect();
                let mut menu = PopupMenu::open(items, Point::new(r.x + r.w / 2, r.y), self.screen, cx.theme);
                let selected = Language::ALL.iter().position(|&l| l == self.store.settings().language);
                menu.set_checked(selected);
                self.lang_menu = Some(menu);
                return Action::None;
            }
            if self.start.on_gesture(&g) {
                self.go(self.page + 1);
            }
            if self.skip_setup.on_gesture(&g) {
                return self.finish(cx);
            }
            return Action::None;
        }
        // Nothing leaves the page while the import writes (it takes seconds).
        if self.importing() {
            return Action::None;
        }
        // An open slot picker takes every gesture, also over the buttons.
        if page == Page::Layout && self.layout.picker_open() {
            self.layout_gesture(&g, cx);
            return Action::None;
        }
        if page != Page::Ready && self.skip.on_gesture(&g) {
            return self.finish(cx);
        }
        if self.back.on_gesture(&g) {
            self.go(self.page.saturating_sub(1));
            return Action::None;
        }
        if page == Page::Ready {
            if self.finish.on_gesture(&g) {
                return self.finish(cx);
            }
            if let Some(on) = self.auto_check.on_gesture(&g)
                && !self.save(cx, "update checks", |s| s.check_updates = on)
            {
                self.auto_check.on = !on;
            }
            return Action::None;
        }
        if self.next.on_gesture(&g) {
            self.go(self.page + 1);
            return Action::None;
        }
        match page {
            Page::Library => return self.library_gesture(&g, cx),
            Page::Turning => self.turning_gesture(&g, cx),
            Page::Layout => self.layout_gesture(&g, cx),
            Page::Koreader => self.koreader_gesture(&g),
            _ => {}
        }
        Action::None
    }
}

/// From KOReader with the fullest preview, for `screens/fit_tests.rs`.
#[cfg(test)]
pub(super) fn fit_samples(t: &Theme, screen: Rect, text: &mut TextRenderer) -> Vec<crate::ui::fit::Parts> {
    use crate::library::discovery::COUNT_CAP;
    use crate::screens::folder_choice;
    use crate::ui::fit::text_h;
    let store = Store::at(std::env::temp_dir().join("verso-setup-fit"));
    let s = SetupScreen::build(t, screen, store, Waker::new(|| {}), None, false);
    let (_, area) = s.koreader_areas(text, t);
    let (main, note) = koreader_import::fullest_text();
    let needed = text_h(text, &main, t.body, area.w) + t.mm(3.0) + text_h(text, note, t.small, area.w);
    let buttons = [s.import.rect(), s.back.rect(), s.next.rect(), s.skip.rect()];
    // The longest statuses under the Library page's rows, from the top.
    let status = s.folders.status_rect(t);
    let status = Rect { y: status.y - t.mm(3.0), ..status };
    let loose = folder_choice::loose_text(COUNT_CAP);
    vec![
        crate::ui::fit::Parts::new("Setup: From KOReader", screen, buttons).body(area, needed),
        crate::ui::fit::Parts::new("Setup: no books", screen, [])
            .body(status, text_h(text, &folder_choice::no_books_text(), t.small, status.w)),
        crate::ui::fit::Parts::new("Setup: loose books", screen, [])
            .body(status, text_h(text, &loose, t.small, status.w)),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::Point;
    use std::path::Path;
    use std::time::Instant;

    const SCREEN: Rect = Rect { x: 0, y: 0, w: 1272, h: 1696 };

    fn setup(store: &Store) -> (SetupScreen, Theme) {
        let t = Theme::for_dpi(300);
        (SetupScreen::new(&t, SCREEN, store.clone(), Waker::new(|| {}), None), t)
    }

    fn draw(s: &mut SetupScreen, t: &Theme) {
        use crate::gfx::{Canvas, IconRenderer, TextRenderer};
        let (mut canvas, mut text, mut icons) =
            (Canvas::new(SCREEN.w as u32, SCREEN.h as u32), TextRenderer::new(), IconRenderer::default());
        s.draw(&mut DrawCx::new(&mut canvas, &mut text, &mut icons, t, &mut vec![]));
    }

    fn with_cx<R>(t: &Theme, f: impl FnOnce(&mut EventCx) -> R) -> R {
        let mut cx = EventCx {
            theme: t,
            screen: SCREEN,
            now: Instant::now(),
            battery: None,
            toast: &mut None,
            forced: &mut vec![],
            needs_redraw: &mut false,
            swipe: &mut None,
            dark: false,
        };
        f(&mut cx)
    }

    /// Draws (which places the switches), then taps the middle of \`rect\`.
    fn tap(s: &mut SetupScreen, t: &Theme, rect: impl Fn(&SetupScreen) -> Rect) -> Action {
        draw(s, t);
        let p = rect(s).center();
        let p = Point::new(p.x, p.y);
        with_cx(t, |cx| {
            s.on_gesture(Gesture::Down(p), cx);
            s.on_gesture(Gesture::Tap(p), cx)
        })
    }

    #[test]
    fn choices_save_at_once_and_only_finishing_ends_setup() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let store = Store::at(dir.path().to_path_buf());
        assert!(due(&store.settings()));
        let (mut s, t) = setup(&store);
        tap(&mut s, &t, |s| s.start.rect());
        assert_eq!(s.current(), Page::Library);
        tap(&mut s, &t, |s| s.next.rect());
        assert_eq!(s.current(), Page::Turning);
        tap(&mut s, &t, |s| s.zones.rect().columns(3, 0)[2]);
        tap(&mut s, &t, |s| s.corner.rect());
        tap(&mut s, &t, |s| s.next.rect());
        assert_eq!(s.current(), Page::Layout);
        tap(&mut s, &t, |s| s.next.rect());
        tap(&mut s, &t, |s| s.auto_check.rect());
        let settings = store.settings();
        assert_eq!(
            (settings.tap_zones, settings.bookmark_corner, settings.check_updates),
            (TapZones::Halves, false, false),
            "saved before setup ends"
        );
        // Quitting midway: setup shows again next time.
        s.on_quit()?;
        assert!(due(&store.settings()));
        assert!(matches!(tap(&mut s, &t, |s| s.finish.rect()), Action::Pop));
        assert!(!due(&store.settings()), "Ready ends setup");

        // Skip setup on Welcome, and Skip on a later page, end it too.
        for page in [0, 1] {
            let mut settings = store.settings();
            settings.setup_done = false;
            store.save_settings(&settings)?;
            let (mut s, t) = setup(&store);
            s.go(page);
            let action = tap(&mut s, &t, |s| if page == 0 { s.skip_setup.rect() } else { s.skip.rect() });
            assert!(matches!(action, Action::Pop) && !due(&store.settings()), "page {page}");
        }
        Ok(())
    }

    #[test]
    fn run_again_shows_current_values_and_stays_done() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let store = Store::at(dir.path().to_path_buf());
        let mut settings = store.settings();
        (settings.setup_done, settings.tap_zones, settings.bookmark_corner, settings.check_updates) =
            (true, TapZones::Mirrored, false, false);
        store.save_settings(&settings)?;
        let (mut s, t) = setup(&store);
        assert_eq!((s.zones.selected, s.corner.on, s.auto_check.on), (1, false, false));
        s.go(4);
        assert!(matches!(tap(&mut s, &t, |s| s.back.rect()), Action::None));
        assert!(matches!(tap(&mut s, &t, |s| s.skip.rect()), Action::Pop));
        assert!(store.settings().setup_done);
        Ok(())
    }

    #[test]
    fn your_page_saves_each_change_and_its_picker_takes_every_tap() -> anyhow::Result<()> {
        use crate::page_layout::BarItem;
        let dir = tempfile::tempdir()?;
        let store = Store::at(dir.path().to_path_buf());
        let (mut s, t) = setup(&store);
        s.go(3);
        assert_eq!(s.current(), Page::Layout);
        tap(&mut s, &t, |s| s.layout.bar_toggle(0));
        assert!(store.settings().page_layout.top.on, "saved at once");
        // The top bar's empty centre slot opens the picker; a tap on Next
        // while it is open only closes it.
        tap(&mut s, &t, |s| s.layout.slot(&t, 0, 1));
        assert!(s.layout.picker_open());
        tap(&mut s, &t, |s| s.next.rect());
        assert!(!s.layout.picker_open() && s.current() == Page::Layout);
        tap(&mut s, &t, |s| s.layout.slot(&t, 0, 1));
        tap(&mut s, &t, |s| s.layout.picker_item(&t, BarItem::Author));
        assert_eq!(store.settings().page_layout.top.slots[1], Some(BarItem::Author));
        Ok(())
    }

    #[test]
    fn from_koreader_shows_with_koreader_and_waits_for_the_chosen_folders() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let t = Theme::for_dpi(300);
        let store = Store::at(dir.path().join("data"));
        let without = SetupScreen::build(&t, SCREEN, store.clone(), Waker::new(|| {}), None, false);
        assert_eq!(without.pages.len(), 5, "no KOReader, no page");

        // A book in each folder; only the second has KOReader progress.
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
        let (first, second) = (dir.path().join("us/First"), dir.path().join("us/Second"));
        for (folder, name) in [(&first, "library2.epub"), (&second, "library3.epub")] {
            std::fs::create_dir_all(folder)?;
            std::fs::copy(fixtures.join(name), folder.join(name))?;
        }
        let sidecar = crate::koreader::metadata_path(&second.join("library3.epub")).unwrap();
        std::fs::create_dir_all(sidecar.parent().unwrap())?;
        std::fs::write(&sidecar, "return { last_xpointer = '/k', percent_finished = 0.5 }")?;
        store.save_library_folders(vec![first.clone()])?;

        let mut s = SetupScreen::build(&t, SCREEN, store.clone(), Waker::new(|| {}), None, true);
        assert_eq!(s.pages[4], Page::Koreader);
        // The Library page added the second folder.
        store.save_library_folders(vec![first, second])?;
        s.go(4);
        assert!(s.flow.is_none() && s.busy(), "waits for the library scan");
        let started = Instant::now();
        while s.flow.as_ref().is_none_or(|f| f.preview().is_none()) {
            assert!(started.elapsed().as_secs() < 20, "no preview");
            std::thread::sleep(std::time::Duration::from_millis(10));
            with_cx(&t, |cx| s.on_background(cx));
        }
        let preview = s.flow.as_ref().and_then(Flow::preview).unwrap();
        assert_eq!(preview.not_started, 1, "the second folder's book is in the scan");

        // Starting the import disables Skip, Back and Next until it finishes.
        assert!(s.skip.enabled && s.back.enabled && s.next.enabled);
        tap(&mut s, &t, |s| s.import.rect());
        assert!(s.importing());
        assert!(!s.skip.enabled && !s.back.enabled && !s.next.enabled);
        assert!(matches!(tap(&mut s, &t, |s| s.skip.rect()), Action::None));
        assert!(matches!(tap(&mut s, &t, |s| s.back.rect()), Action::None));
        assert!(matches!(tap(&mut s, &t, |s| s.next.rect()), Action::None));
        assert_eq!(s.current(), Page::Koreader);

        let started = Instant::now();
        while s.importing() {
            assert!(started.elapsed().as_secs() < 20, "import did not finish");
            std::thread::sleep(std::time::Duration::from_millis(10));
            with_cx(&t, |cx| s.on_background(cx));
        }
        assert!(s.skip.enabled && s.back.enabled && s.next.enabled);
        tap(&mut s, &t, |s| s.next.rect());
        assert_eq!(s.current(), Page::Ready);
        Ok(())
    }

    #[test]
    fn welcome_takes_the_untested_notice_and_marks_it_seen() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let store = Store::at(dir.path().to_path_buf());
        let model =
            DeviceModel { name: "Kindle X".into(), key: "Kindle X".into(), untested: true, ..Default::default() };
        let note = untested_note(&store, &model);
        assert_eq!(note, Some(untested::message(&model)));
        assert!(!untested::due(&store.settings(), &model), "no notice after setup");
        assert_eq!(untested_note(&store, &model), None);
        let tested = DeviceModel { untested: false, ..model };
        assert_eq!(untested_note(&store, &tested), None);
        Ok(())
    }

    #[test]
    fn welcome_language_picker_saves_and_requests_rebuild() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let store = Store::at(dir.path().to_path_buf());
        let t = Theme::for_dpi(167);
        let mut s = SetupScreen::build(&t, Rect::new(0, 0, 600, 800), store.clone(), Waker::new(|| {}), None, false);
        assert!(matches!(tap(&mut s, &t, |s| s.language.rect()), Action::None));
        let ru_rect = s.lang_menu.as_ref().unwrap().item_rects(&t)[1];
        let action = tap(&mut s, &t, |_| ru_rect);
        assert!(matches!(action, Action::Language));
        assert_eq!(store.settings().language, Language::Ru);
        assert_eq!(i18n::current(), Language::Ru);
        i18n::set(Language::En);
        Ok(())
    }
}
