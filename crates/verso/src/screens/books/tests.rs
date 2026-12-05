use super::home::{HOME_CARD_GAP_MM, HomeCard, continue_cover_rect, stats_subtitle};
use super::*;
use crate::library::selection_tests::book;
use crate::platform::KeyAction;

/// The open overlay, when it is the one asked for.
impl Books {
    pub(super) fn menu(&self) -> Option<&PopupMenu> {
        match &self.overlay {
            Some(Overlay::Menu(_, menu)) => Some(menu),
            _ => None,
        }
    }
    pub(super) fn sort_menu(&self) -> Option<&PopupMenu> {
        match &self.overlay {
            Some(Overlay::Sort(it)) => Some(it),
            _ => None,
        }
    }
    pub(super) fn browse_menu(&self) -> Option<&PopupMenu> {
        match &self.overlay {
            Some(Overlay::Browse(it)) => Some(it),
            _ => None,
        }
    }
    pub(super) fn name_sheet(&self) -> Option<&NameSheet> {
        match &self.overlay {
            Some(Overlay::Name(it)) => Some(it),
            _ => None,
        }
    }
    pub(super) fn details(&self) -> Option<&Details> {
        match &self.overlay {
            Some(Overlay::Details(it)) => Some(it),
            _ => None,
        }
    }
    pub(super) fn synopsis(&self) -> Option<&StyledSheet> {
        match &self.overlay {
            Some(Overlay::Synopsis(it)) => Some(it),
            _ => None,
        }
    }
    pub(super) fn confirm(&self) -> Option<&ConfirmDelete<ConfirmRequest>> {
        match &self.overlay {
            Some(Overlay::Confirm(it)) => Some(it),
            _ => None,
        }
    }
    pub(super) fn clash(&self) -> Option<&ClashSheet> {
        match &self.overlay {
            Some(Overlay::Clash(it)) => Some(it),
            _ => None,
        }
    }
    pub(super) fn jump(&self) -> Option<&PageJump> {
        match &self.overlay {
            Some(Overlay::Jump(it)) => Some(it),
            _ => None,
        }
    }
}

#[test]
fn library_grid_columns_follow_the_screen_size() {
    let cases = [
        ((600, 800, 167), (3, 3)),
        ((800, 600, 167), (6, 2)),
        ((1072, 1448, 300), (3, 3)),
        ((1448, 1072, 300), (6, 2)),
        ((1236, 1648, 300), (4, 3)),
        ((1272, 1696, 300), (4, 3)),
        ((1696, 1272, 300), (6, 2)),
        ((1860, 2480, 300), (6, 4)),
        ((2480, 1860, 300), (8, 3)),
    ];
    for ((w, h, dpi), want) in cases {
        let t = Theme::for_dpi(dpi);
        let screen = Rect::new(0, 0, w, h);
        assert_eq!(library_grid_dims(screen, &t), want, "{w}x{h} @ {dpi}");
        // Covers stay about the Paperwhite's size: never tiny, never huge.
        let grid = Books::browsing_grid_for(screen, 12, LibraryView::Tiles, false, &t);
        let cover = grid_cover_rect(&grid, grid.cells()[0].1, &t);
        let cover_mm = cover.w as f32 * 25.4 / t.dpi;
        assert!((12.0..=26.0).contains(&cover_mm), "{w}x{h}: cover {cover_mm} mm wide");
    }
}

#[test]
fn small_text_covers_shrink_the_title_instead_of_breaking_words() {
    let mut text = crate::gfx::TextRenderer::new();
    let t = Theme::for_dpi(167);
    // A 3 × 3 grid cover on the 6" 167 dpi Basic, inside its insets.
    let width = 76;
    for title in ["Footnotes fixture", "Selection fixture", "Internationalization"] {
        let style = cover_title_style(&mut text, title, width, &t);
        assert!(style.size >= t.pt(5.5) && style.size <= t.heading.size, "{title}");
        if style.size > t.pt(5.5) {
            for word in title.split_whitespace() {
                assert!(text.width(word, style) <= width as f32, "{title}: {word} at {}", style.size);
            }
        }
    }
    // Short titles keep the full 10 pt.
    assert_eq!(cover_title_style(&mut text, "Dune", width, &t).size, t.heading.size);
}
fn browsing_books(t: &Theme, screen: Rect, worker: Rc<Worker>, store: Store) -> Books {
    // The stubbed library worker never scans or saves, so synthetic
    // fixtures cannot be rewritten mid-test by its startup pass.
    let mut books = Books::with_library(t, screen, worker, store, Some(LibraryWorker::stub()));
    books.home_active = false;
    books.refresh(t);
    books
}
/// Like [`browsing_books`], but with the real background worker, for tests
/// that wait for its saves, snapshots or status replies.
fn browsing_books_live(t: &Theme, screen: Rect, worker: Rc<Worker>, store: Store) -> Books {
    let mut books = Books::with_store(t, screen, worker, store);
    books.home_active = false;
    books.refresh(t);
    books
}
pub(super) fn with_cx(t: &Theme, screen: Rect, f: impl FnOnce(&mut EventCx)) {
    f(&mut EventCx {
        theme: t,
        screen,
        now: std::time::Instant::now(),
        toast: &mut None,
        forced: &mut Vec::new(),
        needs_redraw: &mut false,
        battery: None,
        dark: false,
    });
}
pub(super) fn tap(books: &mut Books, p: Point, cx: &mut EventCx) {
    books.on_gesture(Gesture::Down(p), cx);
    books.on_gesture(Gesture::Tap(p), cx);
}
/// A fresh folder under the system temp dir.
fn temp_root(label: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "verso-{label}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
    ))
}
/// A blank canvas with text and icon renderers, for drawing Books.
fn renderers(w: i32, h: i32) -> (crate::gfx::Canvas, crate::gfx::TextRenderer, crate::gfx::IconRenderer) {
    (crate::gfx::Canvas::new(w as u32, h as u32), crate::gfx::TextRenderer::new(), crate::gfx::IconRenderer::default())
}
/// The Paperwhite, for tests that run Books inside the app.
fn paperwhite() -> crate::platform::DeviceInfo {
    crate::platform::DeviceInfo {
        name: "test".into(),
        width: 1272,
        height: 1696,
        dpi: 300,
        color: crate::gfx::ColorMode::Gray8,
    }
}
/// Passes on the library worker's replies while `busy` holds (5 s at
/// most), and returns the toasts they raised.
fn wait_while(books: &mut Books, t: &Theme, screen: Rect, busy: impl Fn(&Books) -> bool) -> Vec<String> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let mut toasts = Vec::new();
    while busy(books) {
        assert!(std::time::Instant::now() < deadline, "the library worker never finished");
        std::thread::sleep(std::time::Duration::from_millis(5));
        with_cx(t, screen, |cx| {
            books.on_background(cx);
            toasts.extend(cx.toast.take().map(|t| t.text));
        });
    }
    toasts
}
/// The off-thread warm-up's result (5 s at most).
fn wait_warm(books: &mut Books) -> crate::library::worker::WarmResult {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        if let Some(warm) = books.library.take_warm() {
            return warm;
        }
        assert!(std::time::Instant::now() < deadline, "off-thread warm-up never finished");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}
fn collection_fixture(label: &str) -> anyhow::Result<(Store, PathBuf)> {
    let root = temp_root(&format!("collections-{label}"));
    let store = Store::at(root.clone());
    let mut settings = store.settings();
    settings.library_folders = Some(vec!["/books".into(), "/books/Fiction".into(), "/other/books".into()]);
    store.save_settings(&settings)?;
    let mut books: Vec<_> = (0..20)
        .map(|i| {
            let mut b = book(i);
            b.path = format!("/books/Fiction/Nested/{i}.epub").into();
            b
        })
        .collect();
    let mut loose = book(20);
    loose.path = "/books/loose.epub".into();
    books.push(loose);
    let mut other = book(21);
    other.path = "/other/books/Nested/other.epub".into();
    books.push(other);
    store.save_library(&LibraryIndex { books, ..Default::default() })?;
    Ok((store, root))
}
#[test]
fn turning_the_screen_keeps_home_library_page_open_book_and_settings() -> anyhow::Result<()> {
    let (store, root) = collection_fixture("relayout")?;
    let t = Theme::for_dpi(300);
    let portrait = Rect::new(0, 0, 1272, 1696);
    let landscape = Rect::new(0, 0, 1696, 1272);
    let worker = Rc::new(Worker::stub());
    let snapshot = |screens: &[&dyn Screen]| {
        let mut state = RelayoutState::default();
        for s in screens {
            s.relayout_state(&mut state);
        }
        state
    };
    let rebuilt = |state: &RelayoutState, worker: Rc<Worker>| {
        let mut books = Books::with_library(&t, landscape, worker, store.clone(), Some(LibraryWorker::stub()));
        books.reopen_after_relayout(state, &t, None);
        books
    };

    // Home stays Home.
    let mut books = Books::with_library(&t, portrait, worker.clone(), store.clone(), Some(LibraryWorker::stub()));
    assert!(books.is_home());
    let state = snapshot(&[&books]);
    assert_eq!(state, RelayoutState::default());
    books.on_quit()?;
    let books = rebuilt(&state, worker.clone());
    assert!(books.is_home() && books.reader.is_none());
    assert_eq!(books.screen, landscape);
    drop(books);

    // A Library folder keeps its page.
    let nested = PathBuf::from("/books/Fiction/Nested");
    let mut books = browsing_books(&t, portrait, worker.clone(), store.clone());
    with_cx(&t, portrait, |cx| {
        books.navigate(Some(nested.clone()), cx);
        let next = books.pager.rect().split_right(t.target).0.center();
        tap(&mut books, next, cx);
        assert_eq!(books.pager.page, 1);
    });
    let state = snapshot(&[&books]);
    assert_eq!(state, RelayoutState { library_open: true, ..Default::default() });
    books.on_quit()?;
    let id = books.grid_book(books.grid.cells()[0].0).unwrap().id.clone();
    let books = rebuilt(&state, worker.clone());
    assert!(books.is_in_library() && !books.is_home());
    assert_eq!(books.navigation.folder.as_ref(), Some(&nested));
    assert_eq!(books.pager.page, 1, "the same folder page");
    drop(books);

    // A book opened from that page reopens at its saved place, over the
    // same Library page, with a new generation.
    store.save_book(
        &id,
        &BookState { position: crate::document::Position("chapter-3".into()), progress: 2500, ..Default::default() },
    )?;
    let mut books = browsing_books(&t, portrait, worker.clone(), store.clone());
    with_cx(&t, portrait, |cx| {
        books.navigate(Some(nested.clone()), cx);
        books.open(id.clone(), cx);
    });
    let state = snapshot(&[&books]);
    assert_eq!(
        state,
        RelayoutState {
            open_book: Some(id.clone()),
            library_open: true,
            settings: Vec::new(),
            in_stats: None,
            setup: None,
            book_generation: 1
        }
    );
    books.on_quit()?;
    drop(books);
    let (recording, commands) = Worker::recording_stub();
    let mut books = rebuilt(&state, Rc::new(recording));
    assert_eq!(books.open_book_id(), Some(id.as_str()));
    let open = commands.try_iter().find_map(|c| match c {
        Command::Open { generation, layout, position, .. } => Some((generation, layout.width, position)),
        _ => None,
    });
    assert_eq!(open, Some((2, 1696, crate::document::Position("chapter-3".into()))));
    with_cx(&t, landscape, |cx| books.returned(cx));
    assert!(books.is_in_library());
    assert_eq!(books.navigation.folder.as_ref(), Some(&nested));
    drop(books);

    // Settings (the list and a page under a page) and setup over a book
    // come back on top of the reopened book.
    let mut books = browsing_books(&t, portrait, worker.clone(), store.clone());
    with_cx(&t, portrait, |cx| books.open(id.clone(), cx));
    use crate::screens::settings::{Env, PageId, SettingsScreen};
    let env = Env { store: store.clone(), waker: worker.waker(), open_book: Some(id.clone()) };
    let list = crate::screens::settings::open_list(&t, portrait, &env);
    let (display, dark) = (PageId::Display.open(&t, portrait, &env), PageId::DarkMode.open(&t, portrait, &env));
    // Setup run again over Settings keeps its page.
    let resume = crate::screens::setup::SetupResume { page: 1, ..Default::default() };
    let setup = crate::screens::setup::SetupScreen::resume(&t, portrait, store.clone(), worker.waker(), &resume);
    let state = snapshot(&[&books, list.as_ref(), display.as_ref(), dark.as_ref(), &setup]);
    let pages = [SettingsScreen::List, SettingsScreen::Page(PageId::Display), SettingsScreen::Page(PageId::DarkMode)];
    assert_eq!(state.settings, pages);
    assert_eq!(state.open_book.as_deref(), Some(id.as_str()));
    assert_eq!(state.setup, Some(resume));
    books.on_quit()?;
    drop((books, list, display, dark, setup));
    let books = Books::with_library(&t, landscape, worker.clone(), store.clone(), Some(LibraryWorker::stub()));
    let stack = relayout_stack_from(books, &state, &t, store.clone(), worker.waker(), None);
    assert_eq!(stack.len(), 5);
    let after = snapshot(&stack.iter().map(|s| s.as_ref()).collect::<Vec<_>>());
    assert_eq!(after, RelayoutState { book_generation: state.book_generation + 1, ..state });
    drop(stack);

    // An interface font change rebuilds onto the same Settings page and
    // keeps the open book's reader: nothing is opened or laid out again.
    let (recording, commands) = Worker::recording_stub();
    let recording = Rc::new(recording);
    let mut books = browsing_books(&t, portrait, recording.clone(), store.clone());
    with_cx(&t, portrait, |cx| books.open(id.clone(), cx));
    let list = crate::screens::settings::open_list(&t, portrait, &env);
    let (display, font) = (PageId::Display.open(&t, portrait, &env), PageId::InterfaceFont.open(&t, portrait, &env));
    let state = snapshot(&[&books, list.as_ref(), display.as_ref(), font.as_ref()]);
    books.on_quit()?;
    let kept = books.take_reader();
    assert!(kept.is_some() && books.reader.is_none());
    drop((books, list, display, font));
    let _ = commands.try_iter().count();
    let books = Books::with_library(&t, portrait, recording.clone(), store.clone(), Some(LibraryWorker::stub()));
    let stack = relayout_stack_from(books, &state, &t, store.clone(), recording.waker(), kept);
    let after = snapshot(&stack.iter().map(|s| s.as_ref()).collect::<Vec<_>>());
    assert_eq!(after, state, "the same pages and book, in the same generation");
    assert_eq!(after.settings.last(), Some(&SettingsScreen::Page(PageId::InterfaceFont)));
    assert!(!commands.try_iter().any(|c| matches!(c, Command::Open { .. } | Command::Layout { .. })));
    drop(stack);
    std::fs::remove_dir_all(root)?;
    Ok(())
}
#[test]
fn returning_over_a_book_closes_it_only_when_its_file_was_removed() -> anyhow::Result<()> {
    let (store, root) = collection_fixture("removed-book")?;
    let file = root.join("open.epub");
    std::fs::write(&file, b"epub")?;
    let mut settings = store.settings();
    settings.library_folders.get_or_insert_default().push(root.clone());
    store.save_settings(&settings)?;
    let mut index = store.library();
    index.books[0].path = file.clone();
    store.save_library(&index)?;
    let book = index.books[0].clone();
    store.select_home_book(&book);
    store.save_book(&book.id, &BookState { last_opened: 7, progress: 1000, ..Default::default() })?;
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1272, 1696);
    // No library worker: its scan of `root` would replace the fixture's
    // index and Home summary mid-test, so the book could vanish.
    let mut books =
        Books::with_library(&t, screen, Rc::new(Worker::stub()), store.clone(), Some(LibraryWorker::stub()));
    let mut toast = None;
    with_cx(&t, screen, |cx| {
        assert!(books.top_drawer_book().is_none(), "Home has no open book");
        books.open(book.id.clone(), cx);
        assert!(books.reader.is_some());
        assert!(books.allows_top_drawer(), "plain reading allows the drawer");
        assert!(books.top_drawer_book().is_some(), "open book exposes its header context");
        // In-book drawer Search opens search; CloseBook closes the book back to Home.
        assert!(matches!(books.on_top_drawer_book(TopDrawerBookAction::Search, cx), Action::None));
        assert!(!books.allows_top_drawer(), "in-book search is open");
        assert!(matches!(books.on_top_drawer_book(TopDrawerBookAction::CloseBook, cx), Action::None));
        assert!(books.reader.is_none() && books.is_home());
        assert!(books.top_drawer_book().is_none());
        books.open(book.id.clone(), cx);
        books.on_return(cx);
        assert!(books.reader.is_some(), "the book is still there");
        std::fs::remove_file(&file).unwrap();
        books.on_return(cx);
        assert!(books.reader.is_none() && books.is_home());
        toast = cx.toast.take();
    });
    assert_eq!(toast.map(|t| t.text), Some("Book was removed".to_owned()));
    drop(books);
    std::fs::remove_dir_all(root)?;
    Ok(())
}
#[test]
fn top_drawer_opens_from_the_battery_only_in_normal_home_and_library_states() -> anyhow::Result<()> {
    let (store, root) = collection_fixture("top-drawer")?;
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1272, 1696);
    let mut books = browsing_books(&t, screen, Rc::new(Worker::stub()), store.clone());
    books.navigation.folder = Some("/books/Fiction/Nested".into());
    books.refresh(&t);
    let battery = books.battery_rect.center();
    let opens = |books: &mut Books| {
        let mut opened = false;
        with_cx(&t, screen, |cx| {
            books.on_gesture(Gesture::Down(battery), cx);
            opened = matches!(books.on_gesture(Gesture::Tap(battery), cx), Action::OpenTopDrawer);
        });
        opened
    };
    assert!(books.allows_top_drawer(), "Library");
    assert!(opens(&mut books));
    with_cx(&t, screen, |cx| books.open_home(cx));
    assert!(books.allows_top_drawer(), "Home");
    assert!(opens(&mut books));
    with_cx(&t, screen, |cx| books.open_library(cx));
    with_cx(&t, screen, |cx| books.toggle_search(cx));
    assert!(!books.allows_top_drawer(), "Search");
    assert!(!opens(&mut books));
    with_cx(&t, screen, |cx| books.toggle_search(cx));
    assert!(books.allows_top_drawer());
    let id = books.books[0].id.clone();
    books.open_menu(id.clone(), Point::new(600, 800), &t);
    assert!(!books.allows_top_drawer(), "a menu is open");
    books.overlay = None;
    with_cx(&t, screen, |cx| books.start_selection(Target::Book(id.clone()), cx));
    assert!(!books.allows_top_drawer(), "Multi-select");
    books.selection = None;
    with_cx(&t, screen, |cx| books.start_move(vec![Target::Book(id)], cx));
    assert!(!books.allows_top_drawer(), "Cut-and-paste carrying");
    drop(books);
    std::fs::remove_dir_all(root)?;
    Ok(())
}
#[test]
fn selection_across_pages_and_ending_rules() -> anyhow::Result<()> {
    let (store, root) = collection_fixture("selection")?;
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1272, 1696);
    let mut books = browsing_books(&t, screen, Rc::new(Worker::stub()), store);
    with_cx(&t, screen, |cx| {
        books.navigate(Some("/books/Fiction/Nested".into()), cx);
        let first = Target::Book(books.books[0].id.clone());
        books.open_menu(books.books[0].id.clone(), Point::new(190, 650), &t);
        let menu = &books.menu().unwrap();
        let row = menu.items.iter().position(|(_, label)| label == "Select").unwrap();
        let p = Point::new(menu.rect().center().x, menu.rect().y + t.mm(1.0) + row as i32 * t.row + t.row / 2);
        tap(&mut books, p, cx);
        assert!(books.selection.as_ref().unwrap().items.contains(&first));
        let all = books.selection.as_ref().unwrap().all.rect().center();
        tap(&mut books, all, cx);
        assert_eq!(books.selection.as_ref().unwrap().items.len(), 20);
        books.go_to_page(1, cx);
        assert_eq!(books.selection.as_ref().unwrap().items.len(), 20);
        let p = books.grid.cells()[0].1.center();
        tap(&mut books, p, cx);
        assert_eq!(books.selection.as_ref().unwrap().items.len(), 19);
        books.on_gesture(Gesture::Down(p), cx);
        books.on_gesture(Gesture::LongPress(p), cx);
        books.on_gesture(Gesture::End(p), cx);
        assert!(books.menu().is_none() && books.reader.is_none());
        assert_eq!(books.selection.as_ref().unwrap().items.len(), 19);
        books.navigate(None, cx);
        assert!(books.selection.is_none());
        books.start_selection(Target::Folder("/books".into()), cx);
        assert!(books.selection.is_none(), "library roots cannot be selected");
        books.navigate(Some("/books".into()), cx);
        books.start_selection(Target::Book("20".into()), cx);
        let p = books.back.rect().center();
        tap(&mut books, p, cx);
        assert!(books.selection.is_none());
        assert_eq!(books.navigation.folder, Some("/books".into()), "Back cancels before navigating");
        books.start_selection(Target::Book("20".into()), cx);
        books.navigate(Some("/books/Fiction/Nested".into()), cx);
        assert!(books.selection.is_none());
        books.start_selection(Target::Book("0".into()), cx);
        books.toggle_search(cx);
        assert!(books.selection.is_none());
        books.on_text_input(&TextInput::Submit, cx);
        books.start_selection(Target::Book("0".into()), cx);
        books.edit_search(&TextInput::Insert("Title".into()), cx);
        assert!(books.selection.is_none(), "query changes end selection");
        books.start_selection(Target::Book("0".into()), cx);
        let p = books.search.as_ref().unwrap().current.rect().center();
        tap(&mut books, p, cx);
        assert!(books.selection.is_none(), "scope changes end selection");
        books.start_selection(Target::Book("0".into()), cx);
        let all = books.selection.as_ref().unwrap().all.rect().center();
        tap(&mut books, all, cx);
        assert_eq!(books.selection.as_ref().unwrap().items.len(), 20, "Select all uses the whole scoped result");
        books.toggle_search(cx);
        books.start_selection(Target::Book("0".into()), cx);
        let p = books.selection.as_ref().unwrap().cancel.rect().center();
        tap(&mut books, p, cx);
        assert!(books.selection.is_none());
        books.home_active = true;
        books.refresh(&t);
        books.start_selection(Target::Book("0".into()), cx);
        assert!(books.selection.is_none(), "Home has no selection");
        // A folder holding a library folder can be neither deleted nor
        // moved, so it is never selectable, by menu, tap or Select all.
        books.home_active = false;
        books.navigate(Some("/books/Fiction".into()), cx);
        let nested = PathBuf::from("/books/Fiction/Nested");
        assert!(books.folders.contains(&nested));
        books.roots.push(nested.join("Deep"));
        books.open_folder_menu(nested.clone(), Point::new(190, 650), &t);
        let menu = &books.menu().unwrap();
        let row = menu.items.iter().position(|(_, label)| label == "Select").unwrap();
        let p = Point::new(menu.rect().center().x, menu.rect().y + t.mm(1.0) + row as i32 * t.row + t.row / 2);
        tap(&mut books, p, cx);
        assert!(books.menu().is_some() && books.selection.is_none(), "Select is disabled");
        books.overlay = None;
        books.start_selection(Target::Folder(nested.clone()), cx);
        assert!(books.selection.is_none());
        books.roots.pop();
    });
    drop(books);
    std::fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn scans_end_selection_only_when_they_move_the_folder() -> anyhow::Result<()> {
    let (store, root) = collection_fixture("selection-scan")?;
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1272, 1696);
    let mut books = browsing_books(&t, screen, Rc::new(Worker::stub()), store.clone());
    with_cx(&t, screen, |cx| {
        books.navigate(Some("/books/Fiction/Nested".into()), cx);
        books.start_selection(Target::Book("0".into()), cx);
        books.toggle_selection(1);
        assert_eq!(books.selection.as_ref().unwrap().items.len(), 2);
        // A scan that drops one selected book keeps the rest selected.
        let mut index = store.library();
        index.books.retain(|b| b.id != "0");
        books.pending = Some(Snapshot { index: index.clone(), ..Default::default() });
        books.apply_pending(cx);
        assert_eq!(books.navigation.folder, Some("/books/Fiction/Nested".into()));
        assert_eq!(books.selection.as_ref().unwrap().items.len(), 1);
        // A scan that removes the folder moves to the nearest shown ancestor
        // (the emptied Fiction root is hidden too) and ends selection.
        index.books.retain(|b| !b.path.starts_with("/books/Fiction/Nested"));
        books.pending = Some(Snapshot { index, ..Default::default() });
        books.apply_pending(cx);
        assert_eq!(books.navigation.folder, Some("/books".into()));
        assert!(books.selection.is_none());
    });
    drop(books);
    std::fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn selection_ticks_refresh_fast_without_covering_the_cover() -> anyhow::Result<()> {
    let (store, root) = collection_fixture("selection-hints")?;
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1272, 1696);
    let mut books = browsing_books(&t, screen, Rc::new(Worker::stub()), store);
    let (mut canvas, mut text, mut icons) = renderers(1272, 1696);
    books.navigation.folder = Some("/books/Fiction/Nested".into());
    books.refresh(&t);
    let cell0 = books.grid.cells()[0].1;
    let cell1 = books.grid.cells()[1].1;
    let cover0 = books.cover_rect(cell0, &t);
    let cover1 = books.cover_rect(cell1, &t);
    let badge0 = selection::badge_rect(cover0, &t);
    let badge1 = selection::badge_rect(cover1, &t);
    assert_eq!((badge0.w, badge0.h), (52, 52), "52 × 52 px circular badge at 300 dpi");
    assert_eq!((badge0.x - cover0.x, badge0.y - cover0.y), (12, 12), "12 px inset from cover top-left");
    let mut draw = |books: &mut Books| {
        let mut hints = Vec::new();
        canvas.fill(PAPER);
        books.draw(&mut DrawCx::new(&mut canvas, &mut text, &mut icons, &t, &mut hints));
        let mode = |p: Point| hints.iter().filter(|h| h.rect.contains(p)).map(|h| h.mode).max();
        (mode(cover0.center()), mode(badge0.center()))
    };
    assert_eq!(draw(&mut books).0, Some(RefreshMode::Ui));
    with_cx(&t, screen, |cx| books.start_selection(Target::Book(books.books[0].id.clone()), cx));
    // A cover that loads while selecting gets the default grayscale mode;
    // Fast hint stays limited to the circular badge area.
    assert_eq!(draw(&mut books), (None, Some(RefreshMode::Fast)));
    let px = |x: i32, y: i32| canvas.gray_data()[y as usize * 1272 + x as usize];
    // Selected badge: solid INK_FILL circle with white checkmark inside.
    assert_eq!(px(badge0.x + 12, badge0.y + 12), INK_FILL, "selected badge fills solid INK");
    let check_white = (badge0.y + 10..badge0.bottom() - 10)
        .flat_map(|y| (badge0.x + 10..badge0.right() - 10).map(move |x| px(x, y)))
        .any(|g| g > 200);
    assert!(check_white, "selected badge draws a white checkmark");
    // Unselected badge: white interior with 4 px INK ring.
    assert_eq!(px(badge1.center().x, badge1.center().y), PAPER, "unselected badge has white interior");
    assert_eq!(px(badge1.center().x, badge1.y + 2), INK, "unselected badge has 4 px INK border");
    drop(books);
    std::fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn multi_select_hides_new_folder_and_keeps_header_and_pager() -> anyhow::Result<()> {
    let (store, root) = collection_fixture("multi-select-header")?;
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1272, 1696);
    let mut books = browsing_books(&t, screen, Rc::new(Worker::stub()), store);
    books.scanning = false;
    with_cx(&t, screen, |cx| {
        books.navigate(Some("/books/Fiction/Nested".into()), cx);
        assert!(books.show_new_folder() && books.pager.visible());
        let normal_path = books.path_rect;
        let new_folder_pt = books.new_folder.rect().center();
        let home_pt = books.home_action.rect().center();

        // Entering multi-select hides New folder and expands the folder title slot.
        books.start_selection(Target::Book(books.books[0].id.clone()), cx);
        assert!(!books.show_new_folder());
        assert!(books.path_rect.w > normal_path.w, "hiding New folder expands title width");
        assert!(books.path_rect.right() <= books.pager.rect().x);
        assert_eq!(books.library_subtitle(), "20 books");

        // Tapping where New folder used to be does not open NameSheet.
        tap(&mut books, new_folder_pt, cx);
        assert!(books.name_sheet().is_none());

        // Tapping the top-left Home icon position does not leave Library while selecting.
        tap(&mut books, home_pt, cx);
        assert!(!books.is_home() && books.selection.is_some());

        // Compact pager stays active for cross-page selection.
        let next = books.pager.rect().split_right(t.target).0.center();
        tap(&mut books, next, cx);
        assert_eq!(books.pager.page, 1);
        let p = books.grid.cells()[0].1.center();
        tap(&mut books, p, cx);
        assert_eq!(books.selection.as_ref().unwrap().items.len(), 2);

        // Back arrow cancels multi-select first without leaving the folder, restoring New folder.
        let back = books.back.rect().center();
        tap(&mut books, back, cx);
        assert!(books.selection.is_none());
        assert_eq!(books.navigation.folder, Some("/books/Fiction/Nested".into()));
        assert!(books.show_new_folder());
        assert_eq!(books.path_rect, normal_path);
    });
    drop(books);
    std::fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn mixed_selection_delete_confirms_once_and_batches_updates() -> anyhow::Result<()> {
    let (store, root) = collection_fixture("selection-delete")?;
    let library = root.join("Library");
    let folder = library.join("Folder");
    std::fs::create_dir_all(folder.join("Empty"))?;
    std::fs::write(folder.join("nested.epub"), b"book")?;
    std::fs::write(folder.join("notes.docx"), b"other")?;
    std::fs::write(library.join("loose.epub"), b"book")?;
    let mut nested = book(0);
    nested.path = folder.join("nested.epub");
    let mut loose = book(1);
    loose.path = library.join("loose.epub");
    store.save_library(&LibraryIndex {
        books: vec![nested, loose],
        empty_folders: vec![folder.join("Empty")],
        ..Default::default()
    })?;
    let mut settings = store.settings();
    settings.library_folders = Some(vec![library.clone()]);
    store.save_settings(&settings)?;
    for id in ["0", "1"] {
        store.save_book(id, &BookState { progress: 3500, ..Default::default() })?;
    }
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1272, 1696);
    let mut books = browsing_books(&t, screen, Rc::new(Worker::stub()), store.clone());
    with_cx(&t, screen, |cx| {
        books.navigate(Some(library.clone()), cx);
        books.start_selection(Target::Folder(folder.clone()), cx);
        let all = books.selection.as_ref().unwrap().all.rect().center();
        tap(&mut books, all, cx);
        let delete = books.selection.as_ref().unwrap().delete.rect().center();
        tap(&mut books, delete, cx);
        let confirm = books.confirm().unwrap();
        assert_eq!(
            confirm.message,
            "The selection and everything in its folders will be removed from this device: \
                 2 books and their reading progress, 2 folders, 1 other file."
        );
        let cancel = confirm.cancel.rect().center();
        tap(&mut books, cancel, cx);
        assert!(folder.exists() && books.selection.is_some());
        tap(&mut books, delete, cx);
        let delete = books.confirm().unwrap().delete.rect().center();
        tap(&mut books, delete, cx);
        // The sheet shows progress first; deleting waits for that frame.
        let confirm = books.confirm().unwrap();
        assert!(confirm.working && confirm.message == "Deleting 2 items…");
        assert!(books.has_pending_work() && folder.exists());
        let cancel = confirm.cancel.rect().center();
        tap(&mut books, cancel, cx);
        assert!(books.confirm().is_some(), "the sheet ignores touches while deleting");
        books.run_pending_work(cx);
        assert!(!books.has_pending_work());
        assert!(books.selection.is_none() && books.confirm().is_none());
        assert!(!folder.exists() && !library.join("loose.epub").exists());
        assert!(books.index.books.is_empty());
        assert_eq!(store.book("0").progress, 0);
        assert_eq!(store.book("1").progress, 0);
        assert!(books.index.empty_folders.contains(&library));
        let stale = store.library();
        books.pending = Some(Snapshot { index: stale, ..Default::default() });
        books.apply_pending(cx);
        assert!(books.index.books.is_empty(), "older snapshots cannot restore a batch delete");
        let blocked = library.join("blocked.epub");
        std::fs::create_dir(&blocked).unwrap();
        let mut survivor = book(2);
        survivor.path = blocked;
        books.index.books.push(survivor);
        books.collections = Arc::new(Collections::from_index(&books.index, &books.roots));
        books.refresh(&t);
        books.start_selection(Target::Book("2".into()), cx);
        books.delete_selection(vec![Target::Book("2".into())], cx);
        assert!(books.details().unwrap().content.starts_with("Deleted 0 of 1:"));
        assert!(books.index.books.iter().any(|b| b.id == "2"));
    });
    drop(books);
    std::fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn home_is_summary_only_and_defers_updates_under_touch_and_details() -> anyhow::Result<()> {
    let (store, root) = collection_fixture("home-lazy")?;
    let index = store.library();
    for (i, b) in index.books.iter().take(6).enumerate() {
        store.save_book(
            &b.id,
            &BookState {
                position: crate::document::Position("exact".into()),
                last_opened: i as u64 + 1,
                progress: 4321,
                ..Default::default()
            },
        )?;
    }
    store.rebuild_home_summary(&index)?;
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1272, 1696);
    let mut books = Books::with_store(&t, screen, Rc::new(Worker::stub()), store.clone());
    assert!(books.is_home());
    assert!(!books.browsing_ready);
    assert!(books.index.books.is_empty() && books.states.is_empty() && books.collections.folders.is_empty());
    assert_eq!(books.home_view.continue_id.as_deref(), Some("5"));
    assert_eq!(books.books.len(), 4);
    with_cx(&t, screen, |cx| {
        let point = books.home_view.continue_rect.center();
        books.on_gesture(Gesture::Down(point), cx);
        books.pending_home = Some(Summary::default());
        books.pending = Some(Snapshot { index: index.clone(), ..Default::default() });
        books.apply_pending(cx);
        assert_eq!(books.home_view.continue_id.as_deref(), Some("5"));
        books.on_gesture(Gesture::LongPress(point), cx);
        books.on_gesture(Gesture::End(point), cx);
        assert!(books.menu().is_some());
        books.apply_pending(cx);
        assert!(books.pending_home.is_some());
        books.overlay = None;
        books.overlay = Some(Overlay::Details(Details::from_text(&t, screen, "Book", "details".into())));
        books.apply_pending(cx);
        assert!(books.pending_home.is_some());
        books.overlay = None;
        books.apply_pending(cx);
        assert!(books.books.is_empty() && books.home_view.continue_id.is_none());
        assert!(books.pending.is_some());
        assert!(!books.browsing_ready && books.states.is_empty());
        // Search from Home prepares the index once, then closes back to Home.
        books.toggle_search(cx);
        assert!(books.browsing_ready);
        assert_eq!(books.search.as_ref().unwrap().scope, Scope::All);
        assert!(!books.search.as_ref().unwrap().current.enabled);
        books.toggle_search(cx);
        assert!(books.is_home());
    });
    drop(books);
    std::fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn browsing_takes_the_worker_hierarchy_unless_folders_or_edits_changed() -> anyhow::Result<()> {
    let (store, root) = collection_fixture("prebuilt")?;
    let index = store.library();
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1272, 1696);
    let mut books = Books::with_store(&t, screen, Rc::new(Worker::stub()), store.clone());
    // An empty marker: taken as it is, while a tree built here has folders.
    let tree = Arc::new(Collections::default());
    let snapshot = |roots: Vec<PathBuf>, cached: bool| Snapshot {
        index: index.clone(),
        collections: Some((roots, tree.clone())),
        cached,
        ..Default::default()
    };
    books.pending = Some(snapshot(books.roots.clone(), true));
    books.prepare_browsing();
    assert!(Arc::ptr_eq(&books.collections, &tree) && books.index == index);
    books.home_active = false;
    with_cx(&t, screen, |cx| {
        // Browsing has an index now; the unchanged copy is dropped.
        books.receive(snapshot(books.roots.clone(), true), cx);
        assert!(books.pending.is_none());
        // A tree built for another folder list is rebuilt for this one.
        books.receive(snapshot(vec!["/elsewhere".into()], false), cx);
        assert!(!Arc::ptr_eq(&books.collections, &tree) && !books.collections.folders.is_empty());
        books.receive(snapshot(books.roots.clone(), false), cx);
        assert!(Arc::ptr_eq(&books.collections, &tree));
        // So is one under edits made since its index was published.
        let removed = index.books[0].path.clone();
        books.changes.push((1, PathChange::Remove(removed.clone())));
        books.receive(snapshot(books.roots.clone(), false), cx);
        assert!(!Arc::ptr_eq(&books.collections, &tree));
        assert!(!books.index.books.iter().any(|b| b.path == removed));
        let folder = removed.parent().unwrap();
        assert!(books.collections.folders.get(folder).is_none_or(|f| !f.books.contains(&removed)));
    });
    drop(books);
    std::fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn home_reader_uses_authoritative_position_and_returns_to_home() -> anyhow::Result<()> {
    let (store, root) = collection_fixture("home-return")?;
    let mut index = store.library();
    index.books[0].metadata.language = "ru".into();
    store.save_library(&index)?;
    let book = index.books[0].clone();
    let state = BookState {
        position: crate::document::Position("authoritative-anchor".into()),
        last_opened: 7,
        progress: 1000,
        ..Default::default()
    };
    store.select_home_book(&book);
    store.save_book(&book.id, &state)?;
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1272, 1696);
    let mut books = Books::with_store(&t, screen, Rc::new(Worker::stub()), store.clone());
    assert!(books.home.books.iter().any(|entry| entry.book.id == book.id && entry.book.metadata.language.is_empty()));
    assert_eq!(books.reading_book(&book.id).unwrap().metadata.language, "ru");
    with_cx(&t, screen, |cx| {
        let point = Point::new(t.margin + 10, books.home_view.continue_rect.y + 10);
        tap(&mut books, point, cx);
        assert!(books.reader.is_some());
        // Reader-owned overlays can push management through the outer
        // library screen, while retaining this reader and its query.
        books.reader.as_mut().unwrap().lookup("Hello", crate::screens::dictionary::Tab::Dictionary, cx);
        let manage = Point::new(screen.w / 2, screen.h - t.mm(20.0));
        books.on_gesture(Gesture::Down(manage), cx);
        assert!(matches!(books.on_gesture(Gesture::Tap(manage), cx), Action::Push(_)));
        assert!(books.reader.is_some());
        books.on_background(cx);
        assert!(!books.browsing_ready && books.index.books.is_empty());
        let mut updated = state.clone();
        updated.progress = 6789;
        store.save_book(&book.id, &updated).unwrap();
        books.returned(cx);
        assert!(books.is_home());
        assert_eq!(books.home.resume().unwrap().status.progress, 6789);
        assert_eq!(books.states.get(&book.id).unwrap().progress, 6789);
        assert!(!books.browsing_ready);
        assert_eq!(store.book(&book.id).position.0, "authoritative-anchor");
        books.home_active = false;
        books.navigation.folder = Some("/books/Fiction/Nested".into());
        books.refresh(&t);
        assert_eq!(books.states.get(&book.id).unwrap().progress, 6789);
    });
    drop(books);
    std::fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn failed_open_from_home_returns_home_and_leaves_history_unchanged() -> anyhow::Result<()> {
    let (store, root) = collection_fixture("home-failed-open")?;
    let index = store.library();
    for (i, b) in index.books.iter().take(3).enumerate() {
        store.save_book(
            &b.id,
            &BookState {
                position: crate::document::Position("exact".into()),
                last_opened: i as u64 + 1,
                ..Default::default()
            },
        )?;
    }
    store.rebuild_home_summary(&index)?;
    // A real library worker may resolve covers while the open fails.
    // Compare persisted history, which cover repair must not change.
    let history = || -> anyhow::Result<Vec<_>> {
        let summary: Summary = serde_json::from_slice(&std::fs::read(root.join("home.json"))?)?;
        Ok(summary.books.into_iter().map(|entry| (entry.book.id, entry.status)).collect())
    };
    let before = history()?;
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1272, 1696);
    let mut books = Books::with_store(&t, screen, Rc::new(Worker::stub()), store.clone());
    assert_eq!(books.home_view.continue_id.as_deref(), Some("2"));
    with_cx(&t, screen, |cx| {
        // Open the oldest recent book, then fail before any page is shown.
        books.open("0".into(), cx);
        let reader = books.reader.as_mut().unwrap();
        reader.receive(Reply::Error { generation: books.generation, message: "fixture open failure".into() }, cx);
        assert!(reader.open_error().is_some());
        books.returned(cx);
        assert!(books.is_home() && books.reader.is_none());
        assert_eq!(books.home.resume().unwrap().book.id, "2", "a failed open never becomes the resume book");
        assert!(!books.browsing_ready);
    });
    assert_eq!(history()?, before, "a failed open adds no history");
    assert_eq!(store.book("0").last_opened, 1);
    drop(books);
    std::fs::remove_dir_all(root)?;
    Ok(())
}
#[test]
fn page_jump_moves_browsing_and_search_pages_and_defers_updates() -> anyhow::Result<()> {
    let (store, root) = collection_fixture("page-jump")?;
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1272, 1696);
    let mut books = browsing_books(&t, screen, Rc::new(Worker::stub()), store.clone());
    books.navigation.folder = Some("/books/Fiction/Nested".into());
    books.refresh(&t);
    assert_eq!(books.pager.pages, 2);
    let counter = books.pager.rect().center();
    let last = |books: &Books| {
        let r = books.jump().unwrap().slider.rect();
        Point::new(r.right() - 1, r.center().y)
    };
    with_cx(&t, screen, |cx| {
        // Page buttons page like a swipe, stopping at the ends, but not under a sheet.
        books.on_key(KeyAction::PageNext, cx);
        assert_eq!((books.pager.page, books.grid.page), (1, 1));
        books.on_key(KeyAction::PageNext, cx);
        assert_eq!(books.pager.page, 1);
        books.on_key(KeyAction::PagePrev, cx);
        assert_eq!((books.pager.page, books.grid.page), (0, 0));
        // Tapping above the sheet closes it without moving.
        tap(&mut books, counter, cx);
        assert!(books.jump().is_some());
        books.on_key(KeyAction::PageNext, cx);
        assert_eq!(books.pager.page, 0);
        assert_eq!(books.page_start(1), books.books[12].metadata.title);
        books.pending = Some(Snapshot { index: books.index.clone(), ..Default::default() });
        books.apply_pending(cx);
        assert!(books.pending.is_some(), "library updates wait for the sheet");
        tap(&mut books, Point::new(600, 400), cx);
        assert!(books.jump().is_none());
        assert_eq!(books.pager.page, 0);
        // Releasing the slider jumps and saves the page.
        tap(&mut books, counter, cx);
        let p = last(&books);
        tap(&mut books, p, cx);
        assert!(books.jump().is_none());
        assert_eq!((books.pager.page, books.grid.page), (1, 1));
        // Navigation goes to the writer once the frame showing it is presented.
        assert_ne!(store.navigation().page(), 1);
        books.after_present();
        books.navigation_writer.flush().unwrap();
        assert_eq!(store.navigation().page(), 1);
        // Search results keep their own page.
        books.toggle_search(cx);
        books.search.as_mut().unwrap().keyboard.visible = false;
        books.pager.page = 0;
        books.refresh(cx.theme);
        assert_eq!(books.pager.pages, 2);
        let search_counter = books.pager.rect().center();
        tap(&mut books, search_counter, cx);
        let p = last(&books);
        tap(&mut books, p, cx);
        assert_eq!(books.search.as_ref().unwrap().page, 1);
    });
    drop(books);
    std::fs::remove_dir_all(root)?;
    Ok(())
}
#[test]
fn sort_menu_checks_the_sort_and_a_choice_persists_on_page_one() -> anyhow::Result<()> {
    let (store, root) = collection_fixture("sort-menu")?;
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1272, 1696);
    let mut books = browsing_books(&t, screen, Rc::new(Worker::stub()), store.clone());
    with_cx(&t, screen, |cx| {
        // The multi-root list holds only folders: no sort button.
        assert!(!books.show_sort());
        books.navigate(Some("/books/Fiction/Nested".into()), cx);
        books.go_to_page(1, cx);
        let button = books.sort_button.rect().center();
        tap(&mut books, button, cx);
        let menu = books.sort_menu().unwrap();
        assert_eq!(menu.checked(), Some(0), "Title is the default");
        let author = menu.item_rects(&t)[1].center();
        tap(&mut books, author, cx);
        assert!(books.sort_menu().is_none());
        assert_eq!(books.sort, Sort::Author);
        assert_eq!(store.settings().library_sort, Sort::Title, "sort write waits for after_present");
        assert_eq!((books.pager.page, books.grid.page), (0, 0));
        books.after_present();
        books.navigation_writer.flush().unwrap();
        assert_eq!(store.settings().library_sort, Sort::Author);
        assert_eq!(store.navigation().page(), 0);
        tap(&mut books, button, cx);
        assert_eq!(books.sort_menu().unwrap().checked(), Some(1));
        // Search has the button too, and shares the choice.
        books.overlay = None;
        books.toggle_search(cx);
        assert!(books.show_sort());
        let button = books.sort_button.rect().center();
        assert!(books.header.right() <= books.sort_button.rect().x);
        tap(&mut books, button, cx);
        tap(&mut books, button, cx);
        assert_eq!(books.sort_menu().unwrap().checked(), Some(1));
    });
    drop(books);
    // A new start takes the saved sort.
    let books = browsing_books(&t, screen, Rc::new(Worker::stub()), store);
    assert_eq!(books.sort, Sort::Author);
    drop(books);
    std::fs::remove_dir_all(root)?;
    Ok(())
}
#[test]
fn sort_save_avoids_prelayout_flushes_for_settings_and_toasts_on_error() -> anyhow::Result<()> {
    let (store, root) = collection_fixture("sort-off-thread")?;
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1272, 1696);
    let mut books = browsing_books(&t, screen, Rc::new(Worker::stub()), store.clone());
    books.prelayout_due = false;
    with_cx(&t, screen, |cx| {
        books.navigate(Some("/books/Fiction/Nested".into()), cx);
        books.set_sort(Sort::Author, cx);
        assert!(books.choices_unsaved);
        assert_eq!(store.settings().library_sort, Sort::Title);
        books.after_present();
        books.navigation_writer.flush().unwrap();
        assert_eq!(store.settings().library_sort, Sort::Author);
        // Draining our own sort-save counter advances settings_seen without re-arming prelayout.
        books.on_background(cx);
        assert!(!books.prelayout_due, "own sort write must not trigger prelayout_due");

        // Opening Settings flushes a pending sort write before Settings reads settings.
        books.set_sort(Sort::Series, cx);
        assert_eq!(store.settings().library_sort, Sort::Author);
        let settings_btn = books.settings_action.rect().center();
        books.on_gesture(Gesture::Down(settings_btn), cx);
        assert!(matches!(books.on_gesture(Gesture::Tap(settings_btn), cx), Action::Push(_)));
        assert_eq!(store.settings().library_sort, Sort::Series);
        books.on_background(cx);
        assert!(!books.prelayout_due);

        // Opening Transfer flushes a pending sort write too.
        books.set_sort(Sort::RecentlyRead, cx);
        assert_eq!(store.settings().library_sort, Sort::Series);
        let transfer_btn = books.transfer_action.rect().center();
        books.on_gesture(Gesture::Down(transfer_btn), cx);
        assert!(matches!(books.on_gesture(Gesture::Tap(transfer_btn), cx), Action::Push(_)));
        assert_eq!(store.settings().library_sort, Sort::RecentlyRead);
        books.on_background(cx);
        assert!(!books.prelayout_due);

        // An external settings change still triggers prelayout_due (even interleaved with a sort write).
        books.set_sort(Sort::RecentlyAdded, cx);
        store.update_settings(|s| s.page_flash = 6).unwrap();
        books.after_present();
        books.navigation_writer.flush().unwrap();
        books.on_background(cx);
        assert!(books.prelayout_due, "external settings change must still trigger prelayout_due");
        assert_eq!(store.settings().page_flash, 6);
        assert_eq!(store.settings().library_sort, Sort::RecentlyAdded);

        // A failed background sort write wakes the UI and shows a toast.
        let tmp = root.join("settings.json.tmp");
        std::fs::create_dir(&tmp).unwrap();
        books.set_sort(Sort::Title, cx);
        books.after_present();
        let started = std::time::Instant::now();
        while books.navigation_error.is_none() && started.elapsed() < std::time::Duration::from_secs(5) {
            std::thread::yield_now();
            books.on_background(cx);
        }
        assert!(books.deadline().is_some());
        books.on_tick(cx);
        assert!(cx.toast.as_ref().unwrap().text.starts_with("Couldn't save the sort"));
        std::fs::remove_dir(&tmp).unwrap();
        books.flush_navigation();
        assert_eq!(store.settings().library_sort, Sort::Title);
    });
    drop(books);
    std::fs::remove_dir_all(root)?;
    Ok(())
}
#[test]
fn sort_change_resets_folder_pages_without_redundant_writes_and_mirrors_external_changes() -> anyhow::Result<()> {
    let (store, root) = collection_fixture("sort-pages")?;
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1272, 1696);
    let mut books = browsing_books(&t, screen, Rc::new(Worker::stub()), store.clone());
    let nested = PathBuf::from("/books/Fiction/Nested");
    let fiction = PathBuf::from("/books/Fiction");
    with_cx(&t, screen, |cx| {
        // Save non-zero pages across multiple folders.
        books.navigation.folder_pages.insert(fiction.clone(), 2);
        books.navigate(Some(nested.clone()), cx);
        books.go_to_page(1, cx);
        books.flush_navigation();
        assert_eq!(store.navigation().folder_pages.get(&fiction), Some(&2));
        assert_eq!(store.navigation().folder_pages.get(&nested), Some(&1));

        // Changing sort in a folder clears every folder's saved page to 1.
        books.set_sort(Sort::Author, cx);
        assert_eq!((books.pager.page, books.grid.page), (0, 0));
        assert!(books.navigation.folder_pages.is_empty());
        assert!(books.navigation_unsaved);
        books.flush_navigation();
        assert!(store.navigation().folder_pages.is_empty());
        assert_eq!(store.navigation().page(), 0);

        // A second sort change when folder_pages is already empty skips redundant navigation writes.
        books.set_sort(Sort::Series, cx);
        assert!(!books.navigation_unsaved, "empty folder_pages needs no navigation write");
        books.flush_navigation();

        // Changing sort from Search also clears every folder's saved page, and only writes once.
        books.navigation.folder_pages.insert(fiction.clone(), 2);
        books.navigation.folder_pages.insert(nested.clone(), 1);
        books.navigation_unsaved = true;
        books.flush_navigation();
        books.toggle_search(cx);
        books.search.as_mut().unwrap().keyboard.visible = false;
        books.go_to_page(1, cx);
        assert_eq!(books.search.as_ref().unwrap().page, 1);
        books.set_sort(Sort::RecentlyAdded, cx);
        assert_eq!((books.pager.page, books.grid.page), (0, 0));
        assert_eq!(books.search.as_ref().unwrap().page, 0);
        assert!(books.navigation.folder_pages.is_empty());
        assert!(books.navigation_unsaved);
        books.flush_navigation();
        assert!(store.navigation().folder_pages.is_empty());
        // Repeated sort change in Search avoids a redundant navigation write.
        books.set_sort(Sort::RecentlyRead, cx);
        assert!(!books.navigation_unsaved, "repeated sort change in Search needs no navigation write");
        books.flush_navigation();
        // Leaving Search lands back on page 1.
        books.toggle_search(cx);
        assert_eq!((books.pager.page, books.grid.page), (0, 0));

        // An external library_sort change mirrors page reset and folder_pages clearing.
        books.navigation.folder_pages.insert(fiction.clone(), 2);
        books.go_to_page(1, cx);
        books.flush_navigation();
        books.prelayout_due = false;
        store.update_settings(|s| s.library_sort = Sort::Title).unwrap();
        books.on_background(cx);
        assert_eq!(books.sort, Sort::Title);
        assert_eq!((books.pager.page, books.grid.page), (0, 0));
        assert!(books.navigation.folder_pages.is_empty());
        assert!(books.navigation_unsaved);
        assert!(books.prelayout_due);
    });
    drop(books);
    std::fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn opened_changed_reorders_recently_read_with_grid_flash_and_defers_for_touch_and_overlays() -> anyhow::Result<()> {
    let (store, root) = collection_fixture("opened-live")?;
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1272, 1696);
    let mut books = browsing_books(&t, screen, Rc::new(Worker::stub()), store.clone());
    books.folder_preview = FolderPreview::Icon;
    let nested = PathBuf::from("/books/Fiction/Nested");
    let run_cx = |books: &mut Books, f: &dyn Fn(&mut Books, &mut EventCx)| -> Vec<crate::platform::Update> {
        let mut forced = Vec::new();
        let mut toast = None;
        let mut needs_redraw = false;
        let mut cx = EventCx {
            theme: &t,
            screen,
            now: std::time::Instant::now(),
            toast: &mut toast,
            forced: &mut forced,
            needs_redraw: &mut needs_redraw,
            battery: None,
            dark: false,
        };
        f(books, &mut cx);
        forced
    };
    let mark_opened = |books: &Books, id: &str, at: u64| -> anyhow::Result<()> {
        store.save_book(id, &BookState { last_opened: at, ..Default::default() })?;
        store.rebuild_home_summary(&books.index)?;
        Ok(())
    };

    // Leaf folder with 20 books (12 on page 1, 8 on page 2) in RecentlyRead + Icon mode.
    run_cx(&mut books, &|b, cx| {
        b.navigate(Some(nested.clone()), cx);
        b.set_sort(Sort::RecentlyRead, cx);
    });
    assert_eq!(books.pager.pages, 2);
    let page2_first = books.books[12].id.clone();
    assert!(!books.visible_book_ids().contains(&page2_first));

    // Background opened_changed moving a page-2 book to the top reorders with a grid-only Clean flash.
    mark_opened(&books, &page2_first, 100)?;
    books.library.post_opened_changed();
    let updates = run_cx(&mut books, &|b, cx| b.on_background(cx));
    assert_eq!(books.visible_book_ids()[0], page2_first);
    assert_eq!(updates, vec![crate::platform::Update { rect: books.grid.rect(), mode: RefreshMode::Clean }]);

    // When the visible page's book IDs are unchanged (editing page-1 order while viewing page 2), skip the flash.
    let page1_second = books.books[1].id.clone();
    run_cx(&mut books, &|b, cx| b.go_to_page(1, cx));
    let page2_before = books.visible_book_ids();
    mark_opened(&books, &page1_second, 200)?;
    books.library.post_opened_changed();
    let updates = run_cx(&mut books, &|b, cx| b.on_background(cx));
    assert_eq!(books.visible_book_ids(), page2_before);
    assert!(updates.is_empty(), "unchanged visible page skips the Clean flash: {updates:?}");
    assert_eq!(books.books[0].id, page1_second, "off-screen page 1 still reordered");

    // Defer while touching or while an overlay is open, then apply once both end.
    run_cx(&mut books, &|b, cx| b.go_to_page(0, cx));
    let deferred_id = books.books[15].id.clone();
    mark_opened(&books, &deferred_id, 300)?;
    books.library.post_opened_changed();
    let updates = run_cx(&mut books, &|b, cx| {
        b.on_gesture(Gesture::Down(Point::new(1, 1)), cx);
        b.on_background(cx);
    });
    assert!(books.pending_opened);
    assert_ne!(books.visible_book_ids()[0], deferred_id);
    assert!(updates.is_empty());

    // Ending touch while an overlay is open still defers.
    books.open_sort_menu(&t);
    let updates = run_cx(&mut books, &|b, cx| {
        b.on_gesture(Gesture::Cancel(Point::new(1, 1)), cx);
    });
    assert!(books.pending_opened);
    assert_ne!(books.visible_book_ids()[0], deferred_id);
    assert!(updates.is_empty());

    // Closing the overlay consumes pending_opened and flashes the grid.
    books.overlay = None;
    let updates = run_cx(&mut books, &|b, cx| b.apply_pending(cx));
    assert!(!books.pending_opened);
    assert_eq!(books.visible_book_ids()[0], deferred_id);
    assert_eq!(updates, vec![crate::platform::Update { rect: books.grid.rect(), mode: RefreshMode::Clean }]);

    // Any explicit non-Home refresh() clears pending_opened.
    books.touching = true;
    books.library.post_opened_changed();
    run_cx(&mut books, &|b, cx| b.on_background(cx));
    assert!(books.pending_opened);
    books.refresh(&t);
    assert!(!books.pending_opened);
    books.touching = false;

    // Search in RecentlyRead also reorders live with a grid-only Clean flash.
    run_cx(&mut books, &|b, cx| {
        b.toggle_search(cx);
        b.search.as_mut().unwrap().keyboard.visible = false;
    });
    let search_target = books.books.last().unwrap().id.clone();
    assert_ne!(books.visible_book_ids()[0], search_target);
    mark_opened(&books, &search_target, 400)?;
    books.library.post_opened_changed();
    let updates = run_cx(&mut books, &|b, cx| b.on_background(cx));
    assert_eq!(books.visible_book_ids()[0], search_target);
    assert_eq!(updates, vec![crate::platform::Update { rect: books.grid.rect(), mode: RefreshMode::Clean }]);

    drop(books);
    std::fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn opened_changed_on_home_invalidates_warm_up_and_rearms_warm_due() -> anyhow::Result<()> {
    let (store, root) = warm_fixture("opened-home", 0)?;
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1272, 1696);
    let mut books = Books::with_store(&t, screen, Rc::new(Worker::stub()), store.clone());
    wait_while(&mut books, &t, screen, |b| b.scanning || b.pending.is_none());
    assert!(books.is_home());

    // RecentlyRead + Icon on Home: opened_changed bumps warm_seq, re-arms warm_due,
    // and drops an in-flight WarmResult so old-order covers are not prefetched.
    books.sort = Sort::RecentlyRead;
    books.folder_preview = FolderPreview::Icon;
    books.warm_library(&t);
    let stale = wait_warm(&mut books);
    let seq = books.warm_seq;
    assert!(!books.warm_due);
    books.library.post_opened_changed();
    with_cx(&t, screen, |cx| books.on_background(cx));
    assert_ne!(books.warm_seq, seq);
    assert!(books.warm_due);
    assert_eq!(books.apply_warm(stale, &t), 0, "stale WarmResult must be dropped");
    assert!(!books.previews.has_order());

    // Non-Icon folder preview on Home also invalidates and re-arms warm_due in Title sort.
    books.sort = Sort::Title;
    books.folder_preview = FolderPreview::Stack;
    books.warm_due = false;
    let seq = books.warm_seq;
    books.library.post_opened_changed();
    with_cx(&t, screen, |cx| books.on_background(cx));
    assert_ne!(books.warm_seq, seq);
    assert!(books.warm_due);

    // Title + Icon on Home does not depend on opened.json: no unnecessary re-warm.
    books.sort = Sort::Title;
    books.folder_preview = FolderPreview::Icon;
    books.warm_due = false;
    let seq = books.warm_seq;
    books.library.post_opened_changed();
    with_cx(&t, screen, |cx| books.on_background(cx));
    assert_eq!(books.warm_seq, seq);
    assert!(!books.warm_due);

    drop(books);
    std::fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn number_badges_follow_the_setting_and_multiselect_and_search_header_expands() -> anyhow::Result<()> {
    let (store, root) = collection_fixture("badge-and-search-header")?;
    std::fs::create_dir_all(store.cover_path("x").parent().unwrap())?;
    let mut index = store.library();
    for (k, b) in index.books.iter_mut().filter(|b| b.path.starts_with("/books/Fiction/Nested")).enumerate() {
        b.metadata.series = "Saga".into();
        b.metadata.series_index = format!("{}", k + 1);
        b.cover = Cover::Ready(b.id.clone());
        image::GrayImage::from_pixel(covers::WIDTH, covers::HEIGHT, image::Luma([200]))
            .save(crate::library::covers::in_shard(store.cover_path(&b.id)))?;
    }
    store.save_library(&index)?;
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1272, 1696);
    let mut books = browsing_books(&t, screen, Rc::new(Worker::stub()), store.clone());
    books.scanning = false;
    with_cx(&t, screen, |cx| {
        books.navigate(Some("/books/Fiction/Nested".into()), cx);
    });
    assert_eq!(books.sort, Sort::Title);
    let cover0 = books.cover_rect(books.grid.cells()[0].1, &t);
    let inset = t.mm(1.0);
    let badge_h = t.mm(4.0);
    // Right edge of the top-right number badge interior (away from any digit stroke center).
    let sample = (cover0.right() - inset - 2, cover0.y + inset + badge_h / 2);
    let draw_px = |books: &mut Books| {
        let (mut canvas, mut text, mut icons) = renderers(1272, 1696);
        canvas.fill(PAPER);
        books.draw(&mut DrawCx::new(&mut canvas, &mut text, &mut icons, &t, &mut Vec::new()));
        canvas.gray_data()[sample.1 as usize * 1272 + sample.0 as usize]
    };

    assert_eq!(draw_px(&mut books), INK_FILL, "number badge draws in Title sort");
    let first_id = books.books[0].id.clone();
    let second_id = books.books[1].id.clone();
    with_cx(&t, screen, |cx| books.start_selection(Target::Book(first_id), cx));
    assert_eq!(draw_px(&mut books), 200, "number badge hides during multi-select");
    // Carrying hides the selection tick and shows the number badge again.
    with_cx(&t, screen, |cx| books.start_move(vec![Target::Book(second_id)], cx));
    assert!(books.carrying());
    assert_eq!(draw_px(&mut books), INK_FILL, "number badge returns while carrying");
    with_cx(&t, screen, |cx| books.end_selection(cx));
    let mut settings = store.settings();
    settings.series_badges = false;
    store.save_settings(&settings)?;
    let mut forced = Vec::new();
    books.apply_folder_changes(&mut EventCx {
        theme: &t,
        screen,
        now: std::time::Instant::now(),
        toast: &mut None,
        forced: &mut forced,
        needs_redraw: &mut false,
        battery: None,
        dark: false,
    });
    assert!(forced.is_empty(), "covers don't flash for a badge: {forced:?}");
    assert_eq!(draw_px(&mut books), 200, "the setting turns number badges off");

    // Search header expands into sort_button's space during multi-select (with and without pager).
    with_cx(&t, screen, |cx| {
        books.toggle_search(cx);
        books.search.as_mut().unwrap().keyboard.visible = false;
        books.refresh(cx.theme);
        assert!(books.pager.visible(), "multi-page search");
        let normal_right = books.header.right();
        assert_eq!(normal_right, books.sort_button.rect().x - t.mm(1.5));

        let id = books.books[0].id.clone();
        books.start_selection(Target::Book(id.clone()), cx);
        assert!(!books.show_sort());
        assert_eq!(books.header.right(), books.pager.rect().x - t.mm(3.0));
        assert!(books.header.right() > normal_right);
        books.end_selection(cx);
        assert_eq!(books.header.right(), normal_right);

        // Narrow to a single-page search (pager hidden): header reaches the right margin.
        let unique_title = books.books[0].metadata.title.clone();
        books.search.as_mut().unwrap().field.edit(&TextInput::Insert(unique_title));
        books.apply_search(cx);
        assert!(!books.pager.visible(), "single-page search");
        let single_normal_right = books.header.right();
        assert_eq!(single_normal_right, books.sort_button.rect().x - t.mm(1.5));

        books.start_selection(Target::Book(id), cx);
        assert_eq!(books.header.right(), screen.right() - t.margin);
        assert!(books.header.right() > single_normal_right);
        books.end_selection(cx);
        assert_eq!(books.header.right(), single_normal_right);
    });

    drop(books);
    std::fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn sleep_and_quit_wait_for_navigation_and_failed_writes_show_a_toast() -> anyhow::Result<()> {
    let (store, root) = collection_fixture("navigation-writer")?;
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1272, 1696);
    let mut books = browsing_books(&t, screen, Rc::new(Worker::stub()), store.clone());
    books.pager.page = 1;
    books.save_navigation();
    // Sleep can come before the frame is presented; it still saves.
    books.on_sleep();
    assert_eq!(store.navigation().page(), 1);
    books.pager.page = 2;
    books.save_navigation();
    books.on_quit()?;
    assert_eq!(store.navigation().page(), 2);
    // A directory in place of the temporary file makes every write fail.
    let tmp = root.join("library-navigation.json.tmp");
    std::fs::create_dir(&tmp)?;
    books.pager.page = 0;
    books.save_navigation();
    books.after_present();
    assert!(books.navigation_error.is_none(), "presenting never waits for the write");
    with_cx(&t, screen, |cx| {
        let started = std::time::Instant::now();
        while books.navigation_error.is_none() && started.elapsed() < std::time::Duration::from_secs(5) {
            std::thread::yield_now();
            books.on_background(cx);
        }
        assert!(books.deadline().is_some());
        books.on_tick(cx);
        assert!(cx.toast.as_ref().unwrap().text.starts_with("Couldn't save library navigation"));
    });
    // Quitting retries the newest navigation and reports the failure once,
    // without refusing to exit.
    books.on_quit()?;
    assert!(books.navigation_error.take().is_some());
    assert_eq!(books.navigation_writer.errors().count(), 0);
    std::fs::remove_dir(&tmp)?;
    books.on_sleep();
    assert_eq!(store.navigation().page(), 0);
    assert!(books.navigation_error.is_none());
    drop(books);
    std::fs::remove_dir_all(root)?;
    Ok(())
}
#[test]
fn sleep_art_follows_the_last_book_when_search_or_collections_hide_continue() -> anyhow::Result<()> {
    let (store, root) = collection_fixture("sleep-cover")?;
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1272, 1696);
    let mut books = browsing_books(&t, screen, Rc::new(Worker::stub()), store);
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/library3.epub");
    let b = &mut books.index.books[0];
    b.path = path.clone();
    b.metadata = library::epub::read(&path)?;
    let id = b.id.clone();
    books.set_book_state(id, BookState { last_opened: 10, ..Default::default() });
    books.home_view.continue_id = None;
    let cover = |books: &mut Books| matches!(books.sleep_art(600, 800), Some(SleepArt::Cover(_)));
    assert!(cover(&mut books));
    with_cx(&t, screen, |cx| books.toggle_search(cx));
    assert!(cover(&mut books));
    // Without a cover that decodes, the title and authors.
    let b = &mut books.index.books[0];
    (b.metadata.cover, b.path) = (None, root.join("gone.epub"));
    let (title, authors) = (b.metadata.title.clone(), b.metadata.authors.clone());
    assert!(
        matches!(books.sleep_art(600, 800), Some(SleepArt::Title { title: t, authors: a }) if t == title && a == authors)
    );
    books.index.books[0].available = false;
    assert!(books.sleep_art(600, 800).is_none());
    drop(books);
    std::fs::remove_dir_all(root)?;
    Ok(())
}
#[test]
fn sleep_shows_pictures_by_setting_and_falls_back_to_the_cover() -> anyhow::Result<()> {
    use crate::library::sleep::{Pictures, Ready};
    use crate::store::{SleepOrder, SleepShow};
    let (store, root) = collection_fixture("sleep-pictures")?;
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1272, 1696);
    let mut books = browsing_books(&t, screen, Rc::new(Worker::stub()), store.clone());
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/library3.epub");
    let b = &mut books.index.books[0];
    b.path = path.clone();
    b.metadata = library::epub::read(&path)?;
    let book = b.clone();
    books.set_book_state(book.id.clone(), BookState { last_opened: 10, ..Default::default() });
    books.home_view.continue_id = None;
    // Prepared pictures: uniform grays, one that doesn't decode.
    let cache = store.sleep_cache_dir();
    std::fs::create_dir_all(&cache)?;
    let mut ready = Vec::new();
    for (name, gray) in [("a.png", 7), ("b.png", 9)] {
        let path = cache.join(name);
        image::GrayImage::from_pixel(600, 800, image::Luma([gray])).save(&path)?;
        ready.push(Ready { name: name.into(), path });
    }
    std::fs::write(cache.join("bad.png"), "not a png")?;
    let bad = Ready { name: "bad.png".into(), path: cache.join("bad.png") };
    let shown = |books: &mut Books| match books.sleep_art(600, 800) {
        Some(SleepArt::Picture(sleep::Picture { image: covers::CoverImage::Gray(img), alpha: None }, _)) => {
            match img.as_raw()[..] {
                [7, ..] if img.as_raw().iter().all(|&p| p == 7) => "a",
                [9, ..] if img.as_raw().iter().all(|&p| p == 9) => "b",
                _ => "picture",
            }
        }
        Some(SleepArt::Picture(..)) => "picture",
        Some(SleepArt::Cover(_)) => "cover",
        Some(SleepArt::Title { .. }) => "title",
        None => "Verso",
    };
    let show = |books: &mut Books, show, list: &[Ready]| {
        store.update_settings(|s| (s.sleep_show, s.sleep_order) = (show, SleepOrder::InOrder)).unwrap();
        books.library.set_sleep_pictures(Pictures { ready: list.to_vec(), skipped: 0 });
        let _ = std::fs::remove_file(cache.join(sleep::LAST));
    };
    // (Show, reading, without reader, with reader).
    let table = [
        (SleepShow::BookCover, ["cover", "cover"]),
        (SleepShow::Pictures, ["a", "a"]),
        (SleepShow::CoverWhileReading, ["a", "cover"]),
    ];
    for (setting, expected) in table {
        show(&mut books, setting, &ready);
        books.reader = None;
        let home = shown(&mut books);
        books.open_book(book.clone(), &t);
        let reading = shown(&mut books);
        assert_eq!([home, reading], expected, "{setting:?}");
        // No ready pictures, or one that doesn't load: the cover.
        for list in [&[][..], std::slice::from_ref(&bad)] {
            show(&mut books, setting, list);
            books.reader = None;
            assert_eq!(shown(&mut books), "cover", "{setting:?}");
            books.open_book(book.clone(), &t);
            assert_eq!(shown(&mut books), "cover", "{setting:?}");
        }
    }
    // In order, the name is saved once the frame is on the panel.
    show(&mut books, SleepShow::Pictures, &ready);
    assert_eq!(shown(&mut books), "a");
    assert_eq!(shown(&mut books), "a", "not saved before it's presented");
    books.after_sleep_present();
    assert_eq!(std::fs::read_to_string(cache.join(sleep::LAST))?, "a.png");
    assert_eq!(shown(&mut books), "b");
    books.after_sleep_present();
    assert_eq!(shown(&mut books), "a");
    drop(books);
    std::fs::remove_dir_all(root)?;
    Ok(())
}
#[test]
fn back_from_the_koreader_import_every_state_and_home_are_reloaded() -> anyhow::Result<()> {
    let (store, root) = collection_fixture("koreader-import")?;
    let index = store.library();
    store.save_book(
        "3",
        &BookState { position: crate::document::Position("/v".into()), last_opened: 50, ..Default::default() },
    )?;
    store.rebuild_home_summary(&index)?;
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1272, 1696);
    let mut books = browsing_books(&t, screen, Rc::new(Worker::stub()), store.clone());
    books.navigation.folder = Some("/books/Fiction/Nested".into());
    books.refresh(&t);
    assert_eq!(books.states.get("3").map(|s| s.last_opened), Some(50));
    assert_eq!(books.home.resume().unwrap().book.id, "3");
    // The import in Settings: book 7 read last in KOReader, 3 finished there.
    let imported = BookState {
        position: crate::document::Position("/k".into()),
        progress: 4000,
        last_opened: 90,
        ..Default::default()
    };
    let finished = BookState { finished: true, ..store.book("3") };
    // A scan that ended under Settings or setup left its summary untaken.
    books.library.post_home(store.home_summary().unwrap(), 0);
    let (written, error) = store.save_books(&[("7".into(), imported), ("3".into(), finished)], &mut |_, _| {});
    assert_eq!((written, error.is_none()), (2, true));
    store.rebuild_home_summary(&index)?;
    with_cx(&t, screen, |cx| {
        books.on_return(cx);
        books.on_background(cx);
    });
    assert!(books.states["3"].finished);
    assert_eq!(books.states["7"].progress, 4000);
    assert_eq!(books.home.resume().unwrap().book.id, "7", "Continue reading");
    assert!(books.home.recents(4).is_empty(), "finished book 3 stays out of Recent books");
    // Nothing new: nothing is reloaded.
    books.states.insert("3".into(), BookState::default());
    with_cx(&t, screen, |cx| books.on_return(cx));
    assert!(!books.states["3"].finished);
    drop(books);
    std::fs::remove_dir_all(root)?;
    Ok(())
}
#[test]
fn folder_views_read_no_states_and_large_folders_list_saved_states_once() -> anyhow::Result<()> {
    let (store, root) = collection_fixture("lazy-states")?;
    let mut index = store.library();
    index.books.extend((22..60).map(|i| {
        let mut b = book(i);
        b.path = format!("/books/Fiction/Nested/{i}.epub").into();
        b
    }));
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/library3.epub");
    index.books[5].path = path.clone();
    index.books[5].metadata = library::epub::read(&path)?;
    store.save_library(&index)?;
    store.save_book("40", &BookState { last_opened: 900, progress: 2500, ..Default::default() })?;
    store.save_book("5", &BookState { last_opened: 1000, ..Default::default() })?;
    store.rebuild_home_summary(&index)?;
    store.save_navigation(&Navigation::default())?;
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1272, 1696);
    let mut books = browsing_books(&t, screen, Rc::new(Worker::stub()), store.clone());
    // The multi-root top level shows only folders: no book needs a state.
    assert!(!books.folders.is_empty() && books.books.is_empty());
    assert!(books.states.is_empty());
    // The Home summary holds the newest books, so the sleep cover still
    // finds the last one without any cached state.
    assert!(books.sleep_art(600, 800).is_some());
    // Opening a large folder lists saved states once and keeps only saved records.
    let mut loaded = false;
    let (reads, listed) = load_states(&store, &mut HashMap::new(), &mut loaded, &books.index.books);
    assert_eq!((reads, listed, loaded), (2, true, true));
    books.navigation.folder = Some("/books/Fiction/Nested".into());
    books.refresh(&t);
    // Opening it reads the page's states here and asks the worker for the rest.
    assert!(!books.states_loaded);
    assert!(books.visible_book_ids().iter().all(|id| books.states.contains_key(id)));
    assert_eq!(books.states_seq, Some(books.warm_seq));
    // Once listed, later refreshes read nothing.
    let (reads, listed) = load_states(&store, &mut books.states, &mut books.states_loaded, &books.index.books);
    assert_eq!((reads, listed), (2, true));
    let (reads, listed) = load_states(&store, &mut books.states, &mut books.states_loaded, &books.index.books);
    assert_eq!((reads, listed), (0, false));
    drop(books);
    std::fs::remove_dir_all(root)?;
    Ok(())
}
#[test]
fn search_preserves_scope_query_result_page_and_underlying_navigation() -> anyhow::Result<()> {
    let (store, root) = collection_fixture("search-return")?;
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1272, 1696);
    let mut books = browsing_books(&t, screen, Rc::new(Worker::stub()), store.clone());
    with_cx(&t, screen, |cx| {
        books.navigate(Some("/books/Fiction".into()), cx);
        let before = books.navigation.clone();
        books.toggle_search(cx);
        assert_eq!(books.search.as_ref().unwrap().scope, Scope::Collection("/books/Fiction".into()));
        assert!(books.on_text_input(&TextInput::Insert("Title".into()), cx));
        assert!(books.on_text_input(&TextInput::Submit, cx));
        assert_eq!(books.books.len(), 20, "folder search includes nested books");
        assert!(books.folders.is_empty());
        let next = books.pager.rect().split_right(t.target).0.center();
        tap(&mut books, next, cx);
        assert_eq!(books.pager.page, 1);
        books.after_present();
        let id = books.grid_book(books.grid.cells()[0].0).unwrap().id.clone();
        books.open(id.clone(), cx);
        store
            .save_book(
                &id,
                &BookState {
                    progress: 4321,
                    position: crate::document::Position("anchor".into()),
                    ..Default::default()
                },
            )
            .unwrap();
        books.returned(cx);
        assert_eq!(books.pager.page, 1);
        let search = books.search.as_ref().unwrap();
        assert_eq!(search.field.value(), "Title");
        assert_eq!(search.scope, Scope::Collection("/books/Fiction".into()));
        assert_eq!(books.states[&id].progress, 4321);
        // The writer thread persists asynchronously; make the newest
        // snapshot durable so the file read below cannot race it.
        books.navigation_writer.flush().unwrap();
        assert_eq!(store.navigation(), before, "search paging never overwrites library navigation");
        books.open(id, cx);
        let reader = books.reader.as_mut().unwrap();
        reader.receive(Reply::Error { generation: books.generation, message: "fixture open failure".into() }, cx);
        assert!(reader.open_error().is_some());
        books.returned(cx);
        assert_eq!(books.pager.page, 1, "failed opens preserve the search too");
        books.toggle_search(cx);
        assert_eq!(books.navigation, before);
        assert_eq!(books.pager.page, before.page());
        assert_eq!(books.folders, [PathBuf::from("/books/Fiction/Nested")]);
        // At multi-root top level, "This folder" is disabled.
        books.navigate(None, cx);
        books.toggle_search(cx);
        assert!(!books.search.as_ref().unwrap().current.enabled);
        books.toggle_search(cx);
        assert!(books.navigation.folder.is_none());
    });
    drop(books);
    std::fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn search_snapshots_capture_touches_update_matches_and_never_broaden_missing_scope() -> anyhow::Result<()> {
    let (store, root) = collection_fixture("search-scan")?;
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1272, 1696);
    let mut books = browsing_books(&t, screen, Rc::new(Worker::stub()), store);
    with_cx(&t, screen, |cx| {
        books.navigate(Some("/books/Fiction".into()), cx);
        books.toggle_search(cx);
        books.edit_search(&TextInput::Insert("Needle".into()), cx);
        cx.now = books.deadline().expect("typing arms search debounce");
        books.on_tick(cx);
        assert!(books.books.is_empty());
        let mut index = books.index.clone();
        index.books[0].metadata.title = "NEEDLE".into();
        books.pending = Some(Snapshot { index: index.clone(), ..Default::default() });
        books.apply_pending(cx);
        assert_eq!(books.books.len(), 1, "an open keyboard does not block updates");
        books.edit_search(&TextInput::Clear, cx);
        assert_eq!(books.books.len(), 20);
        books.edit_search(&TextInput::Submit, cx);
        books.pager.page = 2;
        books.save_navigation();
        let p = books.grid.cells()[0].1.center();
        books.on_gesture(Gesture::Down(p), cx);
        index.books.retain(|b| b.id == "0");
        books.pending = Some(Snapshot { index, ..Default::default() });
        books.apply_pending(cx);
        assert_eq!(books.books.len(), 20);
        books.on_gesture(Gesture::Cancel(p), cx);
        assert_eq!(books.books.len(), 1);
        assert_eq!(books.pager.page, 0);
        // Menus and sheets retain the old identity until dismissed.
        books.open_menu("0".into(), p, &t);
        books.pending = Some(Snapshot::default());
        books.apply_pending(cx);
        assert!(books.pending.is_some());
        books.overlay = None;
        books.overlay = Some(Overlay::Details(Details::from_text(&t, screen, "Details", "body".into())));
        books.apply_pending(cx);
        assert!(books.pending.is_some());
        books.overlay = None;
        books.apply_pending(cx);
        assert!(books.books.is_empty());
        assert_eq!(books.search.as_ref().unwrap().scope, Scope::Collection("/books/Fiction".into()));
        assert!(books.navigation.folder.is_none());
        books.toggle_search(cx);
        assert!(books.navigation.folder.is_none());
    });
    drop(books);
    std::fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn search_typing_debounces_and_flushes_on_clear_submit_or_dismiss() -> anyhow::Result<()> {
    let (store, root) = collection_fixture("search-debounce")?;
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1272, 1696);
    let mut books = browsing_books(&t, screen, Rc::new(Worker::stub()), store);
    books.working = false;
    with_cx(&t, screen, |cx| {
        books.toggle_search(cx);
        assert_eq!(books.books.len(), 22);
        assert!(books.deadline().is_none());
        assert!(!books.busy());

        // Rapid typing updates the field immediately but defers matching/sorting.
        let t0 = cx.now;
        books.edit_search(&TextInput::Insert("N".into()), cx);
        let d1 = books.deadline().expect("first keystroke arms debounce");
        assert_eq!(d1, t0 + SEARCH_DEBOUNCE);
        assert!(books.busy());
        assert_eq!(books.search.as_ref().unwrap().field.value(), "N");
        assert_eq!(books.books.len(), 22, "results wait for the debounce");

        cx.now = t0 + std::time::Duration::from_millis(50);
        books.edit_search(&TextInput::Insert("eedle".into()), cx);
        let d2 = books.deadline().expect("subsequent keystroke extends debounce");
        assert_eq!(d2, cx.now + SEARCH_DEBOUNCE);
        assert_eq!(books.books.len(), 22);

        // Ticking just before the deadline does not apply yet.
        cx.now = d2 - std::time::Duration::from_millis(1);
        books.on_tick(cx);
        assert!(books.busy());
        assert_eq!(books.books.len(), 22);

        // Ticking at the deadline applies the folded query once.
        cx.now = d2;
        books.on_tick(cx);
        assert!(books.deadline().is_none());
        assert!(!books.busy());
        assert!(books.books.is_empty());

        // Trailing whitespace does not change the folded query, so no debounce is armed.
        books.edit_search(&TextInput::Insert(" ".into()), cx);
        assert!(books.deadline().is_none());
        assert!(!books.busy());

        // Clear applies immediately without waiting for a debounce tick.
        books.edit_search(&TextInput::Clear, cx);
        assert!(books.deadline().is_none());
        assert!(!books.busy());
        assert_eq!(books.books.len(), 22);

        // Typing then backspacing back to the committed query cancels the pending debounce.
        books.edit_search(&TextInput::Insert("x".into()), cx);
        assert!(books.deadline().is_some());
        books.edit_search(&TextInput::Backspace, cx);
        assert!(books.deadline().is_none());
        assert!(!books.busy());

        // Submit flushes a pending debounced edit immediately.
        books.edit_search(&TextInput::Insert("Needle".into()), cx);
        assert!(books.deadline().is_some());
        books.edit_search(&TextInput::Submit, cx);
        assert!(books.deadline().is_none());
        assert!(!books.busy());
        assert!(!books.search.as_ref().unwrap().keyboard.visible);
        assert!(books.books.is_empty());

        // Dismiss also flushes a pending debounced edit immediately.
        books.search.as_mut().unwrap().keyboard.visible = true;
        books.search.as_mut().unwrap().field.focused = true;
        books.edit_search(&TextInput::Clear, cx);
        books.edit_search(&TextInput::Insert("Missing".into()), cx);
        assert!(books.deadline().is_some());
        books.edit_search(&TextInput::Dismiss, cx);
        assert!(books.deadline().is_none());
        assert!(!books.busy());
        assert!(books.books.is_empty());

        // Closing search drops any pending debounce.
        books.search.as_mut().unwrap().keyboard.visible = true;
        books.search.as_mut().unwrap().field.focused = true;
        books.edit_search(&TextInput::Insert("!".into()), cx);
        assert!(books.deadline().is_some());
        books.toggle_search(cx);
        assert!(books.deadline().is_none());
        assert!(!books.busy());
    });
    drop(books);
    std::fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn book_actions_hide_inapplicable_removal_and_keep_delete_routing() -> anyhow::Result<()> {
    let (store, root) = collection_fixture("conditional-actions")?;
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1272, 1696);
    let mut books = browsing_books(&t, screen, Rc::new(Worker::stub()), store.clone());
    books.navigation.folder = Some("/books/Fiction/Nested".into());
    books.refresh(&t);
    // Browsing in Library never offers the removal.
    let reading = BookState { position: crate::document::Position("saved-position".into()), ..Default::default() };
    store.save_book("0", &reading).unwrap();
    books.set_book_state("0".into(), reading);
    books.open_menu("0".into(), Point::new(600, 600), &t);
    assert!(!books.menu().unwrap().items.iter().any(|(_, l)| l == "Remove from Home"));
    assert!(books.menu().unwrap().items.iter().any(|(_, l)| l == "Mark did not finish"));
    books.overlay = None;
    books.home_active = true;
    with_cx(&t, screen, |cx| {
        for (position, hidden, finished, dnf, can_remove, can_dnf, expected_len) in [
            ("", false, false, false, false, false, 4),
            ("saved-position", false, false, false, true, true, 6),
            ("saved-position", true, false, false, false, true, 5),
            ("saved-position", false, true, false, false, false, 4),
            ("saved-position", false, false, true, false, false, 5),
        ] {
            let state = BookState {
                position: crate::document::Position(position.into()),
                hidden_from_continue: hidden,
                finished,
                did_not_finish: dnf,
                ..Default::default()
            };
            store.save_book("0", &state).unwrap();
            // The menu reads the screen's cached state, kept in step with saves.
            books.set_book_state("0".into(), state);
            books.open_menu("0".into(), Point::new(600, 600), &t);
            let menu = &books.menu().unwrap();
            assert_eq!(menu.items.iter().any(|(_, label)| label == "Remove from Home"), can_remove);
            assert_eq!(menu.items.iter().any(|(_, label)| label == "Mark did not finish"), can_dnf);
            assert_eq!(menu.items.len(), expected_len);
            let rect = menu.rect();
            let delete =
                Point::new(rect.center().x, rect.y + t.mm(1.0) + (menu.items.len() as i32 - 1) * t.row + t.row / 2);
            tap(&mut books, delete, cx);
            assert!(books.confirm().is_some(), "the last row always asks to delete");
            assert_eq!(store.book("0").hidden_from_continue, hidden);
            books.overlay = None;
        }
        let state = BookState { position: crate::document::Position("saved-position".into()), ..Default::default() };
        store.save_book("0", &state).unwrap();
        books.set_book_state("0".into(), state);
        books.open_menu("0".into(), Point::new(600, 600), &t);
        let rect = books.menu().unwrap().rect();
        // Row 3: Mark did not finish; Row 4: Remove from Home.
        let remove = Point::new(rect.center().x, rect.y + t.mm(1.0) + 4 * t.row + t.row / 2);
        tap(&mut books, remove, cx);
        assert!(store.book("0").hidden_from_continue);
        assert!(books.confirm().is_none());
        // Marking did not finish persists and clears on Mark unfinished.
        let state = BookState { position: crate::document::Position("saved-position".into()), ..Default::default() };
        store.save_book("0", &state).unwrap();
        books.set_book_state("0".into(), state);
        books.open_menu("0".into(), Point::new(600, 600), &t);
        let rect = books.menu().unwrap().rect();
        let dnf = Point::new(rect.center().x, rect.y + t.mm(1.0) + 3 * t.row + t.row / 2);
        tap(&mut books, dnf, cx);
        assert!(store.book("0").did_not_finish && !store.book("0").finished);
        books.open_menu("0".into(), Point::new(600, 600), &t);
        let rect = books.menu().unwrap().rect();
        let unmark = Point::new(rect.center().x, rect.y + t.mm(1.0) + 3 * t.row + t.row / 2);
        tap(&mut books, unmark, cx);
        assert!(!store.book("0").did_not_finish && !store.book("0").finished);
    });
    drop(books);
    std::fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn delete_asks_first_then_removes_file_state_index_and_cover() -> anyhow::Result<()> {
    let (store, root) = collection_fixture("delete")?;
    // The book lives in a library folder with its real stamp and a ready
    // cover under its real key, so the library worker's startup pass
    // finds nothing to change. Otherwise, if that pass finished before
    // the test, the book would be unavailable and gone from the view.
    let library = root.join("Library");
    std::fs::create_dir_all(&library)?;
    let mut settings = store.settings();
    settings.library_folders.get_or_insert_default().push(library.clone());
    store.save_settings(&settings)?;
    let file = library.join("doomed.epub");
    std::fs::write(&file, b"not really an epub")?;
    let mut index = store.library();
    index.books[0].path = file.clone();
    index.books[0].stamp = library::worker::stamp(&std::fs::metadata(&file)?)?;
    let cover = library::covers::key(&index.books[0], crate::gfx::ColorMode::Gray8);
    index.books[0].cover = Cover::Ready(cover.clone());
    store.save_library(&index)?;
    std::fs::create_dir_all(store.cover_path("x").parent().unwrap())?;
    std::fs::write(crate::library::covers::in_shard(store.cover_path(&cover)), b"png")?;
    std::fs::write(crate::library::covers::in_shard(store.small_cover_path(&cover)), b"png")?;
    store.save_book("0", &BookState { progress: 1234, ..Default::default() })?;
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1272, 1696);
    let mut books = browsing_books_live(&t, screen, Rc::new(Worker::stub()), store.clone());
    books.navigation.folder = Some(library.clone());
    books.refresh(&t);
    let item = |books: &Books| {
        let menu = &books.menu().unwrap();
        Point::new(
            menu.rect().center().x,
            menu.rect().y + t.mm(1.0) + (menu.items.len() as i32 - 1) * t.row + t.row / 2,
        )
    };
    with_cx(&t, screen, |cx| {
        assert!(books.books.iter().any(|b| b.id == "0"));
        // Cancel keeps everything.
        books.open_menu("0".into(), Point::new(600, 600), &t);
        let p = item(&books);
        tap(&mut books, p, cx);
        assert!(books.confirm().is_some());
        let cancel = books.confirm().unwrap().cancel.rect().center();
        tap(&mut books, cancel, cx);
        assert!(books.confirm().is_none() && file.exists());
        // Delete removes the file and reading state, and the view updates at once.
        books.open_menu("0".into(), Point::new(600, 600), &t);
        let p = item(&books);
        tap(&mut books, p, cx);
        let delete = books.confirm().unwrap().delete.rect().center();
        tap(&mut books, delete, cx);
        assert!(books.confirm().is_none());
        assert!(!file.exists());
        assert_eq!(store.book("0").progress, 0);
        assert!(!books.books.iter().any(|b| b.id == "0"));
        assert!(!books.index.books.iter().any(|b| b.id == "0"));
        // An index published before the worker dropped the book doesn't bring it back.
        books.pending = Some(Snapshot { index: index.clone(), ..Default::default() });
        books.apply_pending(cx);
        assert!(!books.books.iter().any(|b| b.id == "0"));
    });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while store.library().books.iter().any(|b| b.path == file)
        || store.cover_path(&cover).exists()
        || store.small_cover_path(&cover).exists()
    {
        assert!(std::time::Instant::now() < deadline, "the library worker drops the deleted book");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    drop(books);
    std::fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn typing_uses_local_updates_and_keyboard_dismissal_consumes_the_touch() -> anyhow::Result<()> {
    let (store, root) = collection_fixture("search-refresh")?;
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1272, 1696);
    let mut books = browsing_books(&t, screen, Rc::new(Worker::stub()), store);
    with_cx(&t, screen, |cx| {
        books.toggle_search(cx);
        let search_button = books.search_action.rect().center();
        tap(&mut books, search_button, cx);
        assert!(books.search.is_some(), "outside tap only dismisses the keyboard");
        assert!(!books.search.as_ref().unwrap().keyboard.visible);
        books.search.as_mut().unwrap().field.focused = true;
        books.search.as_mut().unwrap().keyboard.visible = true;
    });
    let mut app = crate::app::App::new(&paperwhite(), t.clone(), Box::new(books));
    app.frame();
    for text in ["q", "s", "p", "v", "ГРЕЦИЯ"] {
        assert!(app.on_text_input(&TextInput::Insert(text.into())));
        assert!(!app.wants_exit());
        let updates = app.frame();
        assert!(!updates.is_empty());
        assert!(updates.iter().all(|u| u.mode < RefreshMode::Clean && u.rect.y >= t.top_bar));
    }
    assert!(app.on_text_input(&TextInput::Clear));
    assert!(app.frame().iter().all(|u| u.mode < RefreshMode::Clean));
    assert!(app.on_text_input(&TextInput::Submit));
    app.frame();
    assert!(!app.on_text_input(&TextInput::Insert("q".into())), "unfocused input can reach simulator shortcuts");
    app.on_sleep();
    assert!(!app.on_text_input(&TextInput::Insert("x".into())));
    drop(app);
    std::fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn paging_sorting_and_folder_navigation_flash_only_the_grid() -> anyhow::Result<()> {
    let (store, root) = collection_fixture("grid-only-refresh")?;
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1272, 1696);
    let mut books = browsing_books(&t, screen, Rc::new(Worker::stub()), store);
    books.navigation.folder = Some("/books/Fiction/Nested".into());
    books.refresh(&t);
    let grid_rect = books.grid.rect();
    let next_pos = Point::new(books.pager.rect().right() - t.target / 2, books.pager.rect().center().y);
    let back_pos = books.back.rect().center();
    let sort_pos = books.sort_button.rect().center();
    books.open_sort_menu(&t);
    let Some(Overlay::Sort(menu)) = books.overlay.take() else { panic!("the sort menu is open") };
    let author_pos = menu.item_rects(&t)[1].center();
    let choice = menu.choice_rect().unwrap();
    let list_pos = Point::new(choice.right() - choice.w / 4, choice.center().y);
    // Back at /books/Fiction, Nested is its only child: the first cell.
    books.navigation.folder = Some("/books/Fiction".into());
    books.refresh(&t);
    let child_pos = books.grid.cells()[0].1.center();
    books.navigation.folder = Some("/books/Fiction/Nested".into());
    books.refresh(&t);
    let mut app = crate::app::App::new(&paperwhite(), t.clone(), Box::new(books));
    app.frame();

    // Paging a folder: top bar stays untouched; Clean is confined to
    // the grid and ordered last (after pager Ui cleanup).
    app.on_gesture(Gesture::Down(next_pos));
    app.frame();
    app.on_gesture(Gesture::Tap(next_pos));
    let updates = app.frame();
    assert!(!updates.is_empty());
    assert_eq!(updates.last(), Some(&crate::platform::Update { rect: grid_rect, mode: RefreshMode::Clean }));
    assert!(
        updates[..updates.len() - 1].iter().all(|u| u.mode < RefreshMode::Clean),
        "non-flashing updates must precede Clean: {updates:?}"
    );
    assert!(updates.iter().all(|u| u.rect.y >= t.top_bar), "paging must not touch the top bar: {updates:?}");

    // A sort change: the same grid-only Clean; the header and the closing
    // menu take non-flashing updates below the top bar.
    app.on_gesture(Gesture::Down(sort_pos));
    app.frame();
    app.on_gesture(Gesture::Tap(sort_pos));
    app.frame();
    app.on_gesture(Gesture::Down(author_pos));
    app.frame();
    app.on_gesture(Gesture::Tap(author_pos));
    let updates = app.frame();
    assert_eq!(updates.last(), Some(&crate::platform::Update { rect: grid_rect, mode: RefreshMode::Clean }));
    assert!(updates[..updates.len() - 1].iter().all(|u| u.mode < RefreshMode::Clean), "one Clean: {updates:?}");
    assert!(updates.iter().all(|u| u.rect.y >= t.top_bar), "sorting must not touch the top bar: {updates:?}");

    // Navigating Back to parent folder: top bar stays untouched, Clean is confined to the grid.
    app.on_gesture(Gesture::Down(back_pos));
    app.frame();
    app.on_gesture(Gesture::Tap(back_pos));
    let updates = app.frame();
    let cleans: Vec<_> = updates.iter().filter(|u| u.mode == RefreshMode::Clean).collect();
    assert_eq!(cleans.len(), 1);
    assert_eq!(updates.last().map(|u| u.mode), Some(RefreshMode::Clean));
    assert!(cleans[0].rect.y >= t.top_bar, "folder flash must stay below top bar: {cleans:?}");
    assert!(updates.iter().all(|u| u.rect.y >= t.top_bar), "folder navigation must not touch top bar: {updates:?}");

    // In List, from the sort menu's View, rows of text page with Ui:
    // no flash anywhere.
    app.on_gesture(Gesture::Down(child_pos));
    app.on_gesture(Gesture::Tap(child_pos));
    app.frame();
    app.on_gesture(Gesture::Down(sort_pos));
    app.on_gesture(Gesture::Tap(sort_pos));
    app.frame();
    app.on_gesture(Gesture::Down(list_pos));
    app.on_gesture(Gesture::Tap(list_pos));
    app.frame();
    app.on_gesture(Gesture::Down(next_pos));
    app.on_gesture(Gesture::Tap(next_pos));
    let updates = app.frame();
    assert!(updates.iter().all(|u| u.mode <= RefreshMode::Ui), "List pages without a flash: {updates:?}");
    let grid_origin = (grid_rect.x, grid_rect.y);
    assert!(updates.iter().any(|u| u.mode == RefreshMode::Ui && (u.rect.x, u.rect.y) == grid_origin), "{updates:?}");

    drop(app);
    std::fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn collections_share_state_and_restore_folder_pages_after_reader_and_restart() -> anyhow::Result<()> {
    let (store, root) = collection_fixture("resume")?;
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1272, 1696);
    let worker = Rc::new(Worker::stub());
    let mut books = browsing_books(&t, screen, worker.clone(), store.clone());
    with_cx(&t, screen, |cx| {
        assert_eq!(books.folders, [PathBuf::from("/books"), PathBuf::from("/other/books")]);
        let p = books.grid.cells()[0].1.center();
        tap(&mut books, p, cx);
        assert_eq!(books.folders, [PathBuf::from("/books/Fiction")]);
        assert_eq!(books.books[0].id, "20", "loose root book stays directly in the root");
        let p = books.grid.cells()[0].1.center();
        tap(&mut books, p, cx);
        let p = books.grid.cells()[0].1.center();
        tap(&mut books, p, cx);
        assert_eq!(books.books.len(), 20);
        let next = books.pager.rect().split_right(t.target).0.center();
        tap(&mut books, next, cx);
        assert_eq!(books.pager.page, 1);
        let id = books.grid_book(books.grid.cells()[0].0).unwrap().id.clone();
        books.open(id.clone(), cx);
        assert!(books.reader.is_some());
        assert!(books.thumbnails.images.is_empty());
        let saved = BookState {
            position: crate::document::Position("same-anchor".into()),
            progress: 4321,
            ..Default::default()
        };
        store.save_book(&id, &saved).unwrap();
        books.returned(cx);
        assert_eq!(books.pager.page, 1);
        assert_eq!(books.navigation.folder, Some("/books/Fiction/Nested".into()));
        assert_eq!(books.states[&id].progress, 4321);
        let back = books.back.rect().center();
        tap(&mut books, back, cx);
        assert_eq!(books.navigation.folder, Some("/books/Fiction".into()));
        let p = books.grid.cells()[0].1.center();
        tap(&mut books, p, cx);
        assert_eq!(books.pager.page, 1, "Back and reenter retain the folder page");
        // Home icon returns to Home, and Library card reopens the exact folder and page.
        let home_btn = books.home_action.rect().center();
        tap(&mut books, home_btn, cx);
        assert!(books.is_home());
        let card = books.home_view.library_card.center();
        tap(&mut books, card, cx);
        assert!(!books.is_home());
        assert_eq!(books.navigation.folder, Some("/books/Fiction/Nested".into()));
        assert_eq!(books.pager.page, 1);
        books.after_present();
        books.navigation_writer.flush().unwrap();
        // Reader settings saves cannot overwrite library navigation.
        store.save_settings(&store.settings()).unwrap();
        assert_eq!(store.navigation(), books.navigation);
    });
    drop(books);
    std::fs::remove_dir_all(root)?;
    Ok(())
}
#[test]
fn collection_snapshots_defer_under_touch_and_overlays_then_fall_back_safely() -> anyhow::Result<()> {
    let (store, root) = collection_fixture("updates")?;
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1272, 1696);
    let mut books = browsing_books(&t, screen, Rc::new(Worker::stub()), store.clone());
    with_cx(&t, screen, |cx| {
        books.navigate(Some("/books/Fiction/Nested".into()), cx);
        books.pager.page = 1;
        books.save_navigation();
        books.after_present();
        books.navigation_writer.flush().unwrap();
        let old = books.index.clone();
        books.pending = Some(Snapshot { partial: true, ..Default::default() });
        books.apply_pending(cx);
        assert_eq!(books.navigation.folder, Some("/books/Fiction/Nested".into()));
        assert_eq!(store.navigation().page(), 1, "incomplete checkpoints cannot erase saved pages");
        books.pending = Some(Snapshot { index: old, ..Default::default() });
        books.apply_pending(cx);
        assert_eq!(books.pager.page, 1);
        let p = books.grid.cells()[0].1.center();
        books.on_gesture(Gesture::Down(p), cx);
        books.on_gesture(Gesture::LongPress(p), cx);
        let mut kept = book(0);
        kept.path = "/books/Fiction/Nested/0.epub".into();
        books.pending =
            Some(Snapshot { index: LibraryIndex { books: vec![kept], ..Default::default() }, ..Default::default() });
        books.apply_pending(cx);
        assert_eq!(books.books.len(), 20);
        books.on_gesture(Gesture::End(p), cx);
        books.apply_pending(cx);
        assert_eq!(books.books.len(), 20, "menu captures the old book identity");
        books.overlay = None;
        books.overlay = Some(Overlay::Details(Details::from_text(&t, screen, "Folder", "path".into())));
        books.apply_pending(cx);
        assert!(books.pending.is_some());
        let outside = Point::new(1, 1);
        books.on_gesture(Gesture::Down(outside), cx);
        assert!(matches!(books.on_gesture(Gesture::Tap(outside), cx), Action::None));
        assert!(books.details().is_none());
        assert_eq!(books.books.len(), 1, "closing Details applies the waiting update");
        assert_eq!((books.pager.page, books.grid.cells().len()), (0, 1), "the page clamps");
        books.pending =
            Some(Snapshot { index: LibraryIndex { books: vec![book(0)], ..Default::default() }, ..Default::default() });
        books.apply_pending(cx);
        books.after_present();
        books.navigation_writer.flush().unwrap();
        assert_eq!(books.navigation.folder, Some("/books".into()));
        assert_eq!(books.pager.page, 0);
        assert!(!store.navigation().folder_pages.contains_key(std::path::Path::new("/books/Fiction/Nested")));
        books.pending = Some(Snapshot::default());
        books.apply_pending(cx);
        assert!(books.navigation.folder.is_none());
    });
    drop(books);
    std::fs::remove_dir_all(root)?;
    Ok(())
}
#[test]
fn covers_use_tile_or_small_thumbnails_and_fall_back_to_the_full_one() -> anyhow::Result<()> {
    let (store, root) = collection_fixture("small-covers")?;
    let mut book = store.library().books[0].clone();
    book.cover = Cover::Ready("k".into());
    std::fs::create_dir_all(store.cover_path("k").parent().unwrap())?;
    image::GrayImage::from_pixel(288, 432, image::Luma([128]))
        .save(crate::library::covers::in_shard(store.cover_path("k")))?;
    let t = Theme::for_dpi(300);
    let (mut canvas, mut text, mut icons) = renderers(400, 400);
    let mut cache = Thumbnails::default();
    let (small, large) = (Rect::new(0, 0, 100, 150), Rect::new(0, 0, 200, 300));
    let mut draw = |rect: Rect, cache: &mut Thumbnails| {
        cache.clear();
        draw_cover(
            &mut DrawCx::new(&mut canvas, &mut text, &mut icons, &t, &mut Vec::new()),
            &book,
            rect,
            &store,
            cache,
        );
        cache.images.get(&("k".to_owned(), rect.w, rect.h, Fit::Cover)).map(|e| e.cover.sample_pixel(50, 50))
    };
    // Until the worker backfills it, a small slot resizes the full thumbnail.
    assert_eq!(draw(small, &mut cache), Some(128));
    image::GrayImage::from_pixel(144, 216, image::Luma([40]))
        .save(crate::library::covers::in_shard(store.small_cover_path("k")))?;
    assert_eq!(draw(small, &mut cache), Some(40));
    assert_eq!(draw(large, &mut cache), Some(128), "larger slots keep the full thumbnail");
    // Once the worker has made a thumbnail of the slot's size, it is used as it is.
    assert_eq!(cache.take_new_sizes(), [(200, 300)], "only sizes above the small one get tiles");
    image::GrayImage::from_pixel(200, 300, image::Luma([90]))
        .save(crate::library::covers::in_shard(store.tile_cover_path("k", 200, 300)))?;
    assert_eq!(draw(large, &mut cache), Some(90));
    assert!(cache.take_new_sizes().is_empty(), "each size is sent to the worker once");
    // A broken small file shows the title cover and asks for one repair.
    std::fs::write(crate::library::covers::in_shard(store.small_cover_path("k")), b"corrupt")?;
    assert_eq!(draw(small, &mut cache), None);
    assert_eq!(cache.requests, vec![book.id.clone()]);
    std::fs::remove_dir_all(root)?;
    Ok(())
}
#[test]
fn folder_previews_pick_visible_folders_only_and_follow_a_book_just_read() -> anyhow::Result<()> {
    let (store, root) = collection_fixture("previews")?;
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1272, 1696);
    let mut books =
        Books::with_library(&t, screen, Rc::new(Worker::stub()), store.clone(), Some(LibraryWorker::stub()));
    assert!(!books.previews.has_order(), "or starts clean");
    books.states.clear();
    books.home_active = false;
    books.navigation.folder = None;
    books.refresh(&t);
    let picked = |books: &Books, folder: &str| {
        books
            .previews
            .get(std::path::Path::new(folder))
            .map(|picks| picks.iter().map(|&i| books.index.books[i].id.clone()).collect::<Vec<_>>())
    };
    // Loose books before nested ones; pending covers count as art.
    assert_eq!(picked(&books, "/books").unwrap(), ["20", "0", "1", "10"]);
    assert_eq!(picked(&books, "/other/books").unwrap(), ["21"]);
    assert!(picked(&books, "/books/Fiction").is_none(), "only visible folders are picked");
    assert!(books.states.is_empty(), "previews read no reading states");
    with_cx(&t, screen, |cx| {
        books.navigate(Some("/books/Fiction/Nested".into()), cx);
        books.open("5".into(), cx);
        assert!(books.reader.is_some());
        let state =
            BookState { position: crate::document::Position("a".into()), last_opened: 50, ..Default::default() };
        store.save_book("5", &state).unwrap();
        books.returned(cx);
        assert!(!books.previews.has_order(), "the order is read again when next needed");
        books.navigate(None, cx);
    });
    assert_eq!(picked(&books, "/books").unwrap(), ["5", "20", "0", "1"]);
    assert!(books.previews.leads("5"));
    // A new index clears the picks; the visible ones are picked again.
    let index = books.index.clone();
    books.pending = Some(Snapshot { index, ..Default::default() });
    with_cx(&t, screen, |cx| books.apply_pending(cx));
    assert_eq!(picked(&books, "/books").unwrap(), ["5", "20", "0", "1"]);
    drop(books);
    std::fs::remove_dir_all(root)?;
    Ok(())
}
#[test]
fn decoded_covers_keep_nearby_pages_within_their_budget() -> anyhow::Result<()> {
    let (store, root) = collection_fixture("covers")?;
    let mut index = store.library();
    std::fs::create_dir_all(store.cover_path("0").parent().unwrap())?;
    for b in &mut index.books {
        image::GrayImage::from_pixel(288, 432, image::Luma([128]))
            .save(crate::library::covers::in_shard(store.cover_path(&b.id)))?;
        b.cover = Cover::Ready(b.id.clone());
    }
    store.save_library(&index)?;
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1272, 1696);
    let mut books = browsing_books(&t, screen, Rc::new(Worker::stub()), store.clone());
    books.navigation.folder = Some("/books/Fiction/Nested".into());
    let (mut canvas, mut text, mut icons) = renderers(1272, 1696);
    let mut seen = HashSet::new();
    for page in 0..2 {
        books.pager.page = page;
        books.refresh(&t);
        books.draw(&mut DrawCx::new(&mut canvas, &mut text, &mut icons, &t, &mut Vec::new()));
        seen.extend(books.grid.cells().iter().map(|(i, _)| books.grid_book(*i).unwrap().id.clone()));
        let cached: HashSet<_> = books.thumbnails.images.keys().map(|(key, ..)| key.clone()).collect();
        assert_eq!(cached, seen, "earlier pages stay decoded");
    }
    // Every cover on a page has one size, so one tile thumbnail serves it.
    let sizes: HashSet<_> = books.thumbnails.images.keys().map(|(_, w, h, _)| (*w, *h)).collect();
    assert_eq!(sizes.len(), 1);
    // Going back a page decodes nothing, even with the files gone.
    let covers = store.covers_dir();
    let moved = root.join("covers-away");
    std::fs::rename(&covers, &moved)?;
    with_cx(&t, screen, |cx| books.go_to_page(0, cx));
    books.draw(&mut DrawCx::new(&mut canvas, &mut text, &mut icons, &t, &mut Vec::new()));
    assert!(books.thumbnails.failed.is_empty());
    std::fs::rename(&moved, &covers)?;
    drop(books);
    std::fs::remove_dir_all(root)?;
    Ok(())
}
#[test]
fn list_view_keeps_the_first_item_sizes_rows_by_content_and_loads_no_covers() -> anyhow::Result<()> {
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1272, 1696);
    let shows = |books: &Books, item: usize| books.grid.cells().iter().any(|(i, _)| *i == item);
    let row_h = |books: &Books| books.grid.base_cell_size().1;
    let (store, root) = collection_fixture("list-view")?;
    let mut books = browsing_books(&t, screen, Rc::new(Worker::stub()), store);
    with_cx(&t, screen, |cx| {
        books.navigate(Some("/books/Fiction/Nested".into()), cx);
        books.go_to_page(1, cx);
        // Switching either way shows the page holding the first item on screen.
        for view in [LibraryView::List, LibraryView::Tiles, LibraryView::List] {
            let first = books.grid.cells()[0].0;
            books.set_view(view, cx);
            assert!(shows(&books, first), "{view:?} shows item {first}");
            assert_eq!(books.navigation.page(), books.grid.page);
        }
        // Books get two-line rows; a view of only folders one-line rows.
        assert_eq!(row_h(&books), t.mm(11.0));
        books.navigate(None, cx);
        assert!(books.folders_only());
        assert_eq!(row_h(&books), t.mm(7.0));
    });
    drop(books);
    std::fs::remove_dir_all(root)?;

    // Folders with art and books with covers: List picks no previews and
    // decodes, prefetches or warms no cover.
    let (store, root) = preview_fixture("list-view")?;
    store.update_settings(|s| s.library_view = LibraryView::List)?;
    let mut books = browsing_books(&t, screen, Rc::new(Worker::stub()), store);
    let (mut canvas, mut text, mut icons) = renderers(1272, 1696);
    for folder in [None, Some("/books/F00")] {
        with_cx(&t, screen, |cx| books.navigate(folder.map(PathBuf::from), cx));
        books.draw(&mut DrawCx::new(&mut canvas, &mut text, &mut icons, &t, &mut Vec::new()));
        assert!(books.previews.get(std::path::Path::new("/books/F00")).is_none(), "{folder:?}");
        assert!(books.thumbnails.images.is_empty() && books.thumbnails.requests.is_empty(), "{folder:?}");
        assert!(books.neighbour_covers(&t).is_empty(), "{folder:?}");
    }
    let book = &books.books[0];
    let warm = WarmResult {
        seq: books.warm_seq,
        page: 0,
        total_items: 1,
        tiles: vec![WarmTile::Book { id: book.id.clone(), cover: book.cover.clone() }],
        states: None,
        states_complete: false,
        opened_ranks: None,
        reads: 0,
        listed: false,
        elapsed: std::time::Duration::ZERO,
    };
    assert!(books.warm_covers(&warm, &t).is_empty());
    drop(books);
    std::fs::remove_dir_all(root)?;
    Ok(())
}
/// Twelve folders of four books with art (ids 0–47, full covers gray 128
/// and small ones gray 50), and a thirteenth whose books have none.
fn preview_fixture(label: &str) -> anyhow::Result<(Store, PathBuf)> {
    let root = temp_root(&format!("previews-{label}"));
    let store = Store::at(root.clone());
    let mut settings = store.settings();
    settings.library_folders = Some(vec!["/books".into()]);
    store.save_settings(&settings)?;
    std::fs::create_dir_all(store.cover_path("0").parent().unwrap())?;
    let mut books: Vec<_> = (0..52)
        .map(|i| {
            let mut b = book(i);
            b.path = format!("/books/F{:02}/{i}.epub", i / 4).into();
            b.cover = Cover::Unavailable("no art".into());
            b
        })
        .collect();
    for b in &mut books[..48] {
        image::GrayImage::from_pixel(288, 432, image::Luma([128]))
            .save(crate::library::covers::in_shard(store.cover_path(&b.id)))?;
        image::GrayImage::from_pixel(144, 216, image::Luma([50]))
            .save(crate::library::covers::in_shard(store.small_cover_path(&b.id)))?;
        b.cover = Cover::Ready(b.id.clone());
    }
    store.save_library(&LibraryIndex { books, ..Default::default() })?;
    Ok((store, root))
}
/// Like `preview_fixture`, using real [`covers::key`] cache files so the
/// live `LibraryWorker` confirms every cover instead of replacing them.
fn warm_fixture(label: &str, extra: usize) -> anyhow::Result<(Store, PathBuf)> {
    let root = temp_root(&format!("warm-{label}"));
    let store = Store::at(root.clone());
    let mut settings = store.settings();
    settings.library_folders = Some(vec!["/books".into()]);
    store.save_settings(&settings)?;
    std::fs::create_dir_all(store.cover_path("0").parent().unwrap())?;
    let mut books: Vec<_> = (0..36 + extra)
        .map(|i| {
            let mut b = book(i);
            b.path = if i < 36 {
                format!("/books/F{}/{i}.epub", i / 4).into()
            } else {
                format!("/books/F0/extra-{i:02}.epub").into()
            };
            b.cover = Cover::Unavailable("no art".into());
            b
        })
        .collect();
    for (i, b) in books.iter_mut().enumerate() {
        if !(32..36).contains(&i) {
            let key = covers::key(b, crate::gfx::ColorMode::Gray8);
            image::GrayImage::from_pixel(288, 432, image::Luma([128]))
                .save(crate::library::covers::in_shard(store.cover_path(&key)))?;
            image::GrayImage::from_pixel(144, 216, image::Luma([50]))
                .save(crate::library::covers::in_shard(store.small_cover_path(&key)))?;
            b.cover = Cover::Ready(key);
        }
    }
    store.save_library(&LibraryIndex { books, ..Default::default() })?;
    Ok((store, root))
}
#[test]
fn home_prepares_the_remembered_library_page_and_stays_as_it_was() -> anyhow::Result<()> {
    let (store, root) = warm_fixture("home", 0)?;
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1272, 1696);
    store.save_navigation(&Navigation { folder: Some("/books/F0".into()), ..Default::default() })?;
    let mut books = Books::with_store(&t, screen, Rc::new(Worker::stub()), store.clone());
    books.thumbnails = Thumbnails::prefetching(store.clone());
    assert!(books.is_home());
    books.refresh(&t);
    let (mut canvas, mut text, mut icons) = renderers(1272, 1696);
    let mut draw = |books: &mut Books| {
        let mut hints = Vec::new();
        canvas.fill(255);
        books.draw(&mut DrawCx::new(&mut canvas, &mut text, &mut icons, &t, &mut hints));
        canvas.gray_data().to_vec()
    };
    // Not before the worker's index is in, the scan is done and Home was
    // left alone for a moment.
    assert!(books.warm_at().is_none());
    wait_while(&mut books, &t, screen, |b| b.scanning || b.pending.is_none());
    books.scanning = true;
    assert!(books.warm_at().is_none());
    books.scanning = false;
    let home = draw(&mut books);
    assert!(books.warm_at().is_some_and(|at| at >= books.last_input + WARM_IDLE));
    books.warm_library(&t);
    let warm = wait_warm(&mut books);
    let covers = books.apply_warm(warm, &t);
    assert!(covers > 0);
    assert!(books.warm_at().is_none(), "once per visit to Home");
    assert!(books.is_home() && !books.browsing_ready && books.books.len() <= library::home::SHELF);
    let after = draw(&mut books);
    let changed: Vec<_> = (0..home.len()).filter(|&i| home[i] != after[i]).collect();
    let rows = changed.first().zip(changed.last()).map(|(a, b)| (a / 1272, b / 1272));
    assert!(changed.is_empty(), "Home looks the same; rows {rows:?} changed");
    books.thumbnails.wait_prefetch();
    let shelf = books.home_covers(&t).len();
    assert_eq!(books.thumbnails.images.len(), shelf + covers, "Home and the first page of the remembered folder");
    // The first visit draws from memory: with the files gone, nothing fails.
    let covers = store.covers_dir();
    std::fs::rename(&covers, root.join("covers-away"))?;
    let card = books.home_view.library_card.center();
    with_cx(&t, screen, |cx| tap(&mut books, card, cx));
    assert_eq!(books.navigation.folder, Some("/books/F0".into()));
    draw(&mut books);
    assert!(books.thumbnails.failed.is_empty());
    // Back from a book, Home prepares it again.
    books.warm_due = false;
    with_cx(&t, screen, |cx| books.returned(cx));
    assert!(books.warm_due);
    drop(books);
    std::fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn off_thread_warm_matches_refresh_covers_and_protects_newer_states() -> anyhow::Result<()> {
    // 36 + 40 books exercises the sparse listed-states path (> LISTED_STATES),
    // with one saved record so we verify only saved records stay in memory.
    let (store, root) = warm_fixture("match", 40)?;
    store.save_book(
        "0",
        &BookState {
            position: crate::document::Position("old".into()),
            progress: 1200,
            last_opened: 50,
            ..Default::default()
        },
    )?;
    for (w, h, dpi) in [(1272, 1696, 300), (1696, 1272, 300), (600, 800, 167)] {
        let t = Theme::for_dpi(dpi);
        let screen = Rect::new(0, 0, w, h);
        for (folder, page, preview) in [
            (None, 0, FolderPreview::Stack),
            (Some(PathBuf::from("/books")), 0, FolderPreview::Stack),
            (Some(PathBuf::from("/books")), 0, FolderPreview::Latest),
            (Some(PathBuf::from("/books")), 0, FolderPreview::Icon),
            (Some(PathBuf::from("/books/F0")), 0, FolderPreview::Stack),
            (Some(PathBuf::from("/books/F0")), 2, FolderPreview::Stack),
        ] {
            let mut nav = Navigation { folder: folder.clone(), ..Default::default() };
            nav.set_page(page);
            store.save_navigation(&nav)?;
            let mut settings = store.settings();
            settings.folder_preview = preview;
            store.save_settings(&settings)?;
            let mut books = Books::with_store(&t, screen, Rc::new(Worker::stub()), store.clone());
            wait_while(&mut books, &t, screen, |b| b.scanning || b.pending.is_none());
            books.warm_library(&t);
            let warm = wait_warm(&mut books);
            let warm_specs = books.warm_covers(&warm, &t);
            books.apply_warm(warm, &t);
            if folder.as_deref() == Some(std::path::Path::new("/books/F0")) {
                assert!(books.states_loaded, "listed states marked complete");
                assert_eq!(books.states.len(), 1, "unread books take no map space");
            }
            if preview != FolderPreview::Icon || folder.as_deref() == Some(std::path::Path::new("/books/F0")) {
                assert!(!warm_specs.is_empty(), "{w}x{h} {folder:?} {preview:?}");
            }
            // Compare directly against full synchronous browsing layout.
            books.home_active = false;
            books.prepare_browsing();
            books.pager.page = books.navigation.page();
            books.refresh(&t);
            let expected = books.page_covers(&t, [books.grid.page]);
            assert_eq!(warm_specs, expected, "{w}x{h} {folder:?} {preview:?}");
        }
    }
    // Newer UI writes and deletes must never be overwritten by an in-flight warm-up.
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1272, 1696);
    store.save_navigation(&Navigation { folder: Some("/books/F0".into()), ..Default::default() })?;
    let mut books = Books::with_store(&t, screen, Rc::new(Worker::stub()), store.clone());
    books.warm_library(&t);
    let warm = wait_warm(&mut books);
    // Simulate a newer state written on the UI thread (book 0) and a deletion (book 1).
    books.set_book_state(
        "0".into(),
        BookState {
            position: crate::document::Position("newer".into()),
            progress: 8900,
            last_opened: 999,
            ..Default::default()
        },
    );
    books.remove_book_state("1");
    let mut warm_with_deleted = warm;
    if let Some(states) = &mut warm_with_deleted.states {
        states.insert("1".into(), BookState { progress: 500, ..Default::default() });
    }
    books.apply_warm(warm_with_deleted, &t);
    assert_eq!(books.states["0"].progress, 8900, "newer UI state kept");
    assert!(!books.states.contains_key("1"), "deleted book state not resurrected");
    // Opening a book bumps warm_seq and cancels prefetching stale results.
    books.warm_library(&t);
    let stale = wait_warm(&mut books);
    books.warm_seq = books.warm_seq.wrapping_add(1);
    assert_eq!(books.apply_warm(stale, &t), 0);
    drop(books);
    std::fs::remove_dir_all(root)?;
    Ok(())
}
#[test]
fn folder_previews_decode_one_page_per_mode_and_icon_decodes_nothing() -> anyhow::Result<()> {
    let (store, root) = preview_fixture("modes")?;
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1272, 1696);
    let mut books = browsing_books(&t, screen, Rc::new(Worker::stub()), store.clone());
    // Covers is disabled in Settings but kept working; set it directly.
    books.folder_preview = FolderPreview::Covers;
    books.navigation.folder = Some("/books".into());
    books.refresh(&t);
    assert_eq!((books.folders.len(), books.grid.cells().len()), (13, 12));
    let (mut canvas, mut text, mut icons) = renderers(1272, 1696);
    let mut draw = |books: &mut Books| {
        let mut hints = Vec::new();
        books.draw(&mut DrawCx::new(&mut canvas, &mut text, &mut icons, &t, &mut hints));
        hints.iter().filter(|h| h.mode == RefreshMode::Ui).count()
    };
    // Pixel values tell the small file (50) from the full one (128).
    let decoded = |books: &Books, behind: bool| {
        books
            .thumbnails
            .images
            .iter()
            .filter(|((_, _, _, f), _)| matches!(f, Fit::Behind(_)) == behind)
            .map(|(_, e)| e.cover.sample_pixel(5, 5))
            .collect::<Vec<_>>()
    };
    assert_eq!(draw(&mut books), 12, "each preview tile is a grayscale area");
    assert_eq!(books.thumbnails.images.len(), 48, "four previews for each of twelve tiles");
    assert!(books.thumbnails.bytes() <= Thumbnails::MAX_BYTES);
    assert!(decoded(&books, false).iter().all(|&v| v == 50), "mosaic slots decode small files");
    // Drawing again decodes nothing new, even with the files gone.
    let covers = store.covers_dir();
    let moved = root.join("covers-away");
    std::fs::rename(&covers, &moved)?;
    draw(&mut books);
    assert_eq!(books.thumbnails.images.len(), 48);
    assert!(books.thumbnails.failed.is_empty());
    std::fs::rename(&moved, &covers)?;
    // The thirteenth folder has no art: its tile is the icon, with no hint.
    with_cx(&t, screen, |cx| books.go_to_page(1, cx));
    assert_eq!(draw(&mut books), 0);
    assert_eq!(books.thumbnails.images.len(), 48, "the previous page stays decoded");
    with_cx(&t, screen, |cx| books.go_to_page(0, cx));
    let set_mode = |books: &mut Books, mode| {
        let mut settings = store.settings();
        settings.folder_preview = mode;
        store.save_settings(&settings).unwrap();
        with_cx(&t, screen, |cx| books.apply_folder_changes(cx));
        assert_eq!(books.folder_preview, mode);
        assert!(books.thumbnails.images.is_empty(), "a new mode starts from an empty cache");
    };
    set_mode(&mut books, FolderPreview::Stack);
    assert_eq!(draw(&mut books), 12);
    assert_eq!(books.thumbnails.images.len(), 36);
    assert_eq!(decoded(&books, false), [128; 12], "front covers decode the full file");
    assert_eq!(decoded(&books, true), [50; 24], "covers behind decode small files");
    set_mode(&mut books, FolderPreview::Latest);
    assert_eq!(draw(&mut books), 12);
    assert_eq!(books.thumbnails.images.len(), 12);
    // The first pick is the same book in every mode.
    let latest: HashSet<_> = books.thumbnails.images.keys().map(|(key, ..)| key.clone()).collect();
    let first: HashSet<_> =
        books.visible_folders().filter_map(|f| books.preview_books(f).next()).map(|b| b.id.clone()).collect();
    assert_eq!((latest.len(), latest), (12, first));
    set_mode(&mut books, FolderPreview::Icon);
    assert_eq!(draw(&mut books), 0);
    assert!(books.thumbnails.images.is_empty());
    // Icon mode doesn't even read the opened order.
    let mut fresh = browsing_books(&t, screen, Rc::new(Worker::stub()), store.clone());
    fresh.navigation.folder = Some("/books".into());
    fresh.refresh(&t);
    assert!(!fresh.previews.has_order());
    drop((books, fresh));
    std::fs::remove_dir_all(root)?;
    Ok(())
}
#[test]
fn failed_home_cover_shows_title_requests_one_repair_and_retries_after_reply() -> anyhow::Result<()> {
    let (store, root) = collection_fixture("cover-repair")?;
    let mut index = store.library();
    std::fs::create_dir_all(store.cover_path("0").parent().unwrap())?;
    for (i, b) in index.books.iter_mut().take(3).enumerate() {
        image::GrayImage::from_pixel(288, 432, image::Luma([128]))
            .save(crate::library::covers::in_shard(store.cover_path(&b.id)))?;
        b.cover = Cover::Ready(b.id.clone());
        store.save_book(
            &b.id,
            &BookState {
                position: crate::document::Position("anchor".into()),
                last_opened: i as u64 + 1,
                ..Default::default()
            },
        )?;
    }
    store.rebuild_home_summary(&index)?;
    std::fs::write(crate::library::covers::in_shard(store.cover_path("1")), b"corrupt")?;
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1272, 1696);
    // The stub: a real worker would treat these covers, of books not on
    // disk, as orphans.
    let mut books =
        Books::with_library(&t, screen, Rc::new(Worker::stub()), store.clone(), Some(LibraryWorker::stub()));
    assert!(books.is_home());
    let (mut canvas, mut text, mut icons) = renderers(1272, 1696);
    let mut draw = |books: &mut Books| {
        books.draw(&mut DrawCx::new(&mut canvas, &mut text, &mut icons, &t, &mut Vec::new()));
    };
    draw(&mut books);
    assert_eq!(books.thumbnails.images.len(), 2, "only Home's visible covers are decoded");
    assert!(books.thumbnails.take_new_sizes().is_empty(), "Home's covers get no tile thumbnails");
    assert!(books.thumbnails.failed.contains(&("1".into(), "1".into())));
    assert!(books.thumbnails.requests.is_empty(), "the repair request is sent after drawing");
    books.thumbnails.failed.insert(("2".into(), "missing".into()));
    draw(&mut books);
    assert!(books.thumbnails.requests.is_empty() && books.thumbnails.failed.len() == 2, "no reload loop");
    image::GrayImage::from_pixel(288, 432, image::Luma([128]))
        .save(crate::library::covers::in_shard(store.cover_path("1")))?;
    books.thumbnails.repaired(&["1".into()]);
    draw(&mut books);
    assert_eq!(books.thumbnails.images.len(), 3);
    assert_eq!(books.thumbnails.failed.len(), 1);
    drop(books);
    std::fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn folder_name_errors_root_menu_and_stale_publications() -> anyhow::Result<()> {
    let (store, root) = collection_fixture("folder-actions")?;
    let library = root.join("library");
    std::fs::create_dir_all(&library)?;
    let mut settings = store.settings();
    settings.library_folders = Some(vec![library.clone()]);
    store.save_settings(&settings)?;
    store.save_library(&LibraryIndex { empty_folders: vec![library.clone()], ..Default::default() })?;
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1272, 1696);
    let mut books = browsing_books(&t, screen, Rc::new(Worker::stub()), store.clone());
    with_cx(&t, screen, |cx| {
        books.navigate(Some(library.clone()), cx);
        books.open_folder_menu(library.clone(), Point::new(200, 600), &t);
        let rect = books.menu().unwrap().rect();
        let rename = Point::new(rect.center().x, rect.y + t.mm(1.0) + 7 * t.row + t.row / 2);
        tap(&mut books, rename, cx);
        assert!(books.menu().is_some() && books.name_sheet().is_none(), "root rename is disabled");
        let delete = Point::new(rename.x, rename.y + t.row);
        tap(&mut books, delete, cx);
        assert!(books.menu().is_some() && books.confirm().is_none(), "root delete is disabled");
        books.overlay = None;
        // A folder that only contains a library folder lies outside every
        // root: nothing there could be created and ever shown.
        let parent = root.clone();
        assert!(!books.folder_creatable(&parent) && books.folder_creatable(&library));
        books.open_folder_menu(parent.clone(), Point::new(200, 600), &t);
        let rect = books.menu().unwrap().rect();
        let new_row = Point::new(rect.center().x, rect.y + t.mm(1.0) + 6 * t.row + t.row / 2);
        tap(&mut books, new_row, cx);
        assert!(books.menu().is_some() && books.name_sheet().is_none(), "New folder is disabled above a root");
        books.overlay = None;
        books.start_name(NameOperation::Create(parent.clone()), &t);
        books.on_text_input(&TextInput::Insert("Lost".into()), cx);
        books.on_text_input(&TextInput::Submit, cx);
        assert!(!parent.join("Lost").exists());
        books.overlay = None;
        let create = books.new_folder.rect().center();
        tap(&mut books, create, cx);
        assert!(books.name_sheet().is_some());
        books.on_text_input(&TextInput::Insert(".hidden".into()), cx);
        books.on_text_input(&TextInput::Submit, cx);
        assert!(!books.name_sheet().unwrap().error.is_empty());
        books.on_text_input(&TextInput::Clear, cx);
        books.on_text_input(&TextInput::Insert("Old".into()), cx);
        books.on_text_input(&TextInput::Submit, cx);
        assert!(books.name_sheet().is_none());
        let old = library.join("Old");
        assert!(books.folders.contains(&old));
        let before = books.index.clone();
        books.navigate(Some(old.clone()), cx);
        books.start_name(NameOperation::Rename(old.clone()), &t);
        books.on_text_input(&TextInput::Clear, cx);
        books.on_text_input(&TextInput::Insert("New".into()), cx);
        books.on_text_input(&TextInput::Submit, cx);
        let new = library.join("New");
        assert!(new.exists() && !old.exists());
        assert_eq!(books.navigation.folder, Some(new.clone()));
        books.pending = Some(Snapshot { index: before, ..Default::default() });
        books.apply_pending(cx);
        assert!(books.index.empty_folders.contains(&new));
        assert!(!books.index.empty_folders.contains(&old));
        let revision = books.changes.last().unwrap().0;
        let acknowledged = books.index.clone();
        books.pending = Some(Snapshot { index: acknowledged, revision, ..Default::default() });
        books.apply_pending(cx);
        assert_eq!(books.navigation.folder, Some(new.clone()));
        // Submitting the unchanged name closes the sheet and queues nothing.
        let queued = books.changes.len();
        books.start_name(NameOperation::Rename(new.clone()), &t);
        books.on_text_input(&TextInput::Submit, cx);
        assert!(books.name_sheet().is_none() && books.changes.len() == queued);
        // Reuse Old after rename. An acknowledged snapshot must keep it.
        books.start_name(NameOperation::Create(library.clone()), &t);
        books.on_text_input(&TextInput::Insert("Old".into()), cx);
        books.on_text_input(&TextInput::Submit, cx);
        let revision = books.changes.last().unwrap().0;
        books.pending = Some(Snapshot { index: books.index.clone(), revision, ..Default::default() });
        books.apply_pending(cx);
        assert!(books.index.empty_folders.contains(&old));
        books.ask_delete_folder(new.clone(), cx);
        let cancel = books.confirm().unwrap().cancel.rect().center();
        tap(&mut books, cancel, cx);
        assert!(new.exists());
        books.ask_delete_folder(new.clone(), cx);
        let delete = books.confirm().unwrap().delete.rect().center();
        tap(&mut books, delete, cx);
        assert!(books.has_pending_work() && new.exists(), "a folder tree deletes after its progress frame");
        books.run_pending_work(cx);
        assert!(!new.exists());
        assert_eq!(books.navigation.folder, Some(library.clone()));
        assert!(books.folders.contains(&old));
        // Once the index and a worker Home both carry the edits, drop them.
        let latest = books.changes.last().unwrap().0;
        books.worker_home_revision = latest - 1;
        books.pending = Some(Snapshot { index: books.index.clone(), revision: latest, ..Default::default() });
        books.apply_pending(cx);
        assert_eq!(books.changes.iter().map(|(r, _)| *r).collect::<Vec<_>>(), [latest]);
        books.worker_home_revision = latest;
        books.prune_changes();
        assert!(books.changes.is_empty());
    });
    drop(books);
    std::fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn deleting_the_last_book_keeps_its_empty_folder() -> anyhow::Result<()> {
    let (store, root) = collection_fixture("last-book")?;
    let folder = root.join("Only");
    std::fs::create_dir_all(&folder)?;
    let path = folder.join("book.epub");
    std::fs::write(&path, b"book")?;
    // KOReader's sidecar would otherwise keep the folder non-empty.
    std::fs::create_dir(folder.join("book.sdr"))?;
    std::fs::write(folder.join("book.sdr/metadata.epub.lua"), b"progress")?;
    let mut b = book(0);
    b.path = path;
    store.save_library(&LibraryIndex { books: vec![b], ..Default::default() })?;
    let mut settings = store.settings();
    settings.library_folders = Some(vec![root.clone()]);
    store.save_settings(&settings)?;
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1272, 1696);
    let mut books = browsing_books(&t, screen, Rc::new(Worker::stub()), store);
    with_cx(&t, screen, |cx| {
        books.navigate(Some(folder.clone()), cx);
        books.delete("0", cx);
        assert!(!folder.join("book.sdr").exists(), "the sidecar goes with its book");
        assert_eq!(books.navigation.folder, Some(folder.clone()));
        assert_eq!(books.collections.folders[&folder].count, 0);
        assert!(books.index.empty_folders.contains(&folder));
        assert!(books.books.is_empty());
    });
    drop(books);
    std::fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn home_delete_before_browsing_defers_the_index_and_replays_on_load() -> anyhow::Result<()> {
    let (store, root) = collection_fixture("home-delete")?;
    let book = store.library().books.into_iter().find(|b| b.id == "20").unwrap();
    store.select_home_book(&book);
    store.save_book(&book.id, &BookState { last_opened: 7, progress: 1000, ..Default::default() })?;
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1272, 1696);
    let mut books =
        Books::with_library(&t, screen, Rc::new(Worker::stub()), store.clone(), Some(LibraryWorker::stub()));
    let on_home = |books: &Books| books.home.books.iter().any(|e| e.book.id == book.id);
    with_cx(&t, screen, |cx| {
        assert!(on_home(&books));
        books.delete(&book.id, cx);
        assert!(!books.browsing_ready && books.index.books.is_empty(), "Home deletes don't load the index");
        assert!(!on_home(&books));
        // The stubbed library worker never saves, like one that hasn't caught up.
        assert!(store.library().books.iter().any(|b| b.id == book.id));
        books.reload_home();
        books.apply_pending(cx);
        assert!(!on_home(&books), "a saved summary predating the delete is patched");
        // The worker catches up: its saved summary has the delete, counted once.
        let mut index = store.library();
        index.books.retain(|b| b.id != book.id);
        let caught_up = store.rebuild_home_summary(&index).unwrap();
        books.library.post_home(caught_up.clone(), books.changes.last().unwrap().0);
        books.reload_home();
        assert!(books.library.take_home().is_none(), "the older summary is dropped");
        books.apply_pending(cx);
        assert_eq!(books.home.library_books, caught_up.library_books, "the delete isn't replayed");
        books.prepare_browsing();
        assert!(books.browsing_ready);
        assert!(!books.index.books.iter().any(|b| b.id == book.id));
        assert_eq!(books.index.books.len(), 21);
    });
    drop(books);
    std::fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn delete_messages_and_folder_subtitles_name_what_is_inside() {
    let folder = |books, folders, other_files| {
        folder_delete_message("Tolkien", &files::Contents { books, folders, other_files })
    };
    let selection = |books, folders, other_files, has_folders| {
        selection::selection_delete_message(&files::Contents { books, folders, other_files }, has_folders)
    };
    for (message, expected) in [
        (folder(0, 0, 0), "The empty folder “Tolkien” will be removed from this device."),
        (folder(0, 1, 0), "“Tolkien” and the empty folder in it will be removed from this device."),
        (folder(0, 3, 0), "“Tolkien” and the 3 empty folders in it will be removed from this device."),
        (
            folder(1, 0, 0),
            "“Tolkien” and everything in it will be removed from this device: 1 book and its reading progress.",
        ),
        (
            folder(12, 2, 3),
            "“Tolkien” and everything in it will be removed from this device: \
                 12 books and their reading progress, 3 other files.",
        ),
        (folder(0, 1, 1), "“Tolkien” and everything in it will be removed from this device: 1 other file."),
        (selection(1, 0, 0, false), "1 book and its reading progress will be removed from this device."),
        (selection(3, 0, 0, false), "3 books and their reading progress will be removed from this device."),
        (
            selection(0, 2, 0, true),
            "The selection and everything in its folders will be removed from this device: 2 folders.",
        ),
        (
            selection(1, 1, 3, true),
            "The selection and everything in its folders will be removed from this device: \
                 1 book and its reading progress, 1 folder, 3 other files.",
        ),
    ] {
        assert_eq!(message, expected);
    }
    let mut folder = collections::Folder::default();
    assert_eq!(folder_subtitle(&folder), "Empty");
    folder.children.insert("/books/Tolkien/nested".into());
    assert_eq!(folder_subtitle(&folder), "1 folder");
    folder.count = 2;
    assert_eq!(folder_subtitle(&folder), "2 books");
}

#[test]
fn details_paginate_long_unicode_paths_and_flash_page_changes_only_in_light() {
    let theme = Theme::for_dpi(167);
    let mut text = crate::gfx::TextRenderer::new();
    let content = format!("Title\n\nAuthor\n\nFile: {}", "Папка 世界 / ".repeat(300));
    let area = Rect::new(0, 0, 400, 500);
    let pages = detail_pages(&mut text, &content, theme.body, area);
    assert!(pages.len() > 1);
    assert_eq!(pages.concat(), content);
    for page in &pages {
        assert!(text.measure(page, theme.body, Some(area.w as f32)).1 <= area.h as f32);
    }
    // Paging the sheet flashes it in light mode; dark text on black doesn't
    // need the white flash.
    let screen = Rect::new(0, 0, 600, 800);
    for (dark, mode) in [(false, RefreshMode::Full), (true, RefreshMode::Ui)] {
        let mut details = Details::from_text(&theme, screen, "Details", content.clone());
        details.pager.set(0, pages.len());
        let mut forced = Vec::new();
        let swipe = Gesture::Swipe {
            dir: crate::ui::gesture::Direction::Left,
            from: Point::new(500, 600),
            to: Point::new(100, 600),
        };
        let closed = details.on_gesture(
            &swipe,
            &mut EventCx {
                theme: &theme,
                screen,
                now: std::time::Instant::now(),
                battery: None,
                dark,
                toast: &mut None,
                forced: &mut forced,
                needs_redraw: &mut false,
            },
        );
        assert!(!closed);
        assert_eq!(details.pager.page, 1);
        assert_eq!(forced, [crate::platform::Update { rect: details.sheet.rect(), mode }], "dark: {dark}");
    }
}
#[test]
fn synopsis_html_keeps_markup_and_plain_paragraphs() {
    assert_eq!(synopsis_html("<p>A <i>saga</i>.</p>"), "<p>A <i>saga</i>.</p>");
    assert_eq!(
        synopsis_html("One & two\nlines.\r\n\r\n  Next 1 < 2.\n\n\n"),
        "<p>One &amp; two<br>lines.</p><p>Next 1 &lt; 2.</p>"
    );
    let blocks = crate::dictionary::html_blocks(&synopsis_html("First.\n\nSecond."));
    let texts: Vec<_> = blocks.iter().filter(|b| !b.text.is_empty()).map(|b| b.text.as_str()).collect();
    assert_eq!(texts, ["First.", "Second."]);
}
#[test]
fn synopsis_shows_from_the_menu_only_for_books_that_have_one() -> anyhow::Result<()> {
    let root = temp_root("library-synopsis");
    std::fs::create_dir_all(root.join("books-folder"))?;
    let store = Store::at(root.join("state"));
    let mut settings = store.settings();
    settings.library_folder = Some(root.join("books-folder"));
    store.save_settings(&settings)?;
    let with = root.join("books-folder/0.epub");
    crate::library::epub::tests::fixture(
        &with,
        r#"<package><metadata><title>T</title><description>&lt;p&gt;A &lt;i&gt;sweeping&lt;/i&gt; saga.&lt;/p&gt;</description></metadata></package>"#,
        &[],
    )?;
    let md_with = root.join("books-folder/2.md");
    std::fs::write(&md_with, "---\ntitle: Field Notes\ndescription: Plain Markdown synopsis.\n---\n\nBody\n")?;
    let mut shelf: Vec<_> = (0..2)
        .map(|i| {
            let mut b = book(i);
            b.path = root.join(format!("books-folder/{i}.epub"));
            b.metadata.synopsis = Some(i == 0);
            b
        })
        .collect();
    let mut md_book = book(2);
    md_book.path = md_with;
    md_book.metadata = library::read_metadata(&md_book.path)?;
    shelf.push(md_book);
    store.save_library(&LibraryIndex { books: shelf, ..Default::default() })?;
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1272, 1696);
    let mut books = browsing_books(&t, screen, Rc::new(Worker::stub()), store);
    books.pager.page = 1;
    books.refresh(&t);
    let labels =
        |books: &Books| -> Vec<String> { books.menu().unwrap().items.iter().map(|(_, l)| l.clone()).collect() };
    books.open_menu("1".into(), Point::new(600, 800), &t);
    assert!(!labels(&books).iter().any(|l| l == "Synopsis"));
    books.open_menu("0".into(), Point::new(600, 800), &t);
    let items = labels(&books);
    assert_eq!(items[..4], ["Open", "Details", "Synopsis", "Mark finished"]);
    let tap = |books: &mut Books, cx: &mut EventCx, label: &str| {
        let (menu_items, rects) = {
            let menu = &books.menu().unwrap();
            (labels(books), menu.item_rects(cx.theme))
        };
        let at = rects[menu_items.iter().position(|l| l == label).unwrap()].center();
        books.on_gesture(Gesture::Down(at), cx);
        books.on_gesture(Gesture::Tap(at), cx);
    };
    with_cx(&t, screen, |cx| {
        tap(&mut books, cx, "Synopsis");
        let sheet = books.synopsis().expect("the synopsis opens");
        let crate::gfx::StyledBlock::Paragraph(p) = &sheet.text.blocks()[0] else { panic!() };
        assert_eq!(p.text, "A sweeping saga.");
        assert!(
            p.spans
                .iter()
                .any(|s| &p.text[s.bytes.clone()] == "sweeping" && s.style.contains(crate::gfx::SpanStyle::ITALIC))
        );
        let outside = Point::new(1, 1);
        books.on_gesture(Gesture::Down(outside), cx);
        books.on_gesture(Gesture::Tap(outside), cx);
        assert!(books.synopsis().is_none());
        // The items after it still do what they say.
        books.open_menu("0".into(), Point::new(600, 800), &t);
        tap(&mut books, cx, "Mark finished");
        // Markdown synopsis dispatches through library::read_synopsis.
        books.open_menu("2".into(), Point::new(600, 800), &t);
        tap(&mut books, cx, "Synopsis");
        let sheet = books.synopsis().expect("markdown synopsis opens");
        let crate::gfx::StyledBlock::Paragraph(p) = &sheet.text.blocks()[0] else { panic!() };
        assert_eq!(p.text, "Plain Markdown synopsis.");
    });
    assert!(books.store.book("0").finished);
    drop(books);
    std::fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn a_check_finishing_waits_for_the_finger_and_moves_nothing() -> anyhow::Result<()> {
    let root = temp_root("update-notice");
    let state = verso_update::check::State {
        available: Some(Offer {
            version: "99.0.0".parse()?,
            released: "2026-12-01".into(),
            notes: "Faster page turns.".into(),
            components: vec!["app".into()],
            download: 6_100_000,
            unpacked: 7_000_000,
        }),
        ..Default::default()
    };
    let path = root.join("device").join(verso_update::check::STATE_PATH);
    std::fs::create_dir_all(path.parent().unwrap())?;
    std::fs::write(&path, serde_json::to_vec(&state)?)?;
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1272, 1696);
    let mut books = Books::with_store(&t, screen, Rc::new(Worker::stub()), Store::at(root.clone()));
    books.refresh(&t);
    assert!(books.notice.is_some() && books.update_dot, "the notice is there from the first frame");
    let layout = (books.home_view.continue_rect, books.home_view.notice_rect);
    // The library worker reports its first scan whenever it ends, which
    // redraws the status line; let it finish so only the check changes.
    wait_while(&mut books, &t, screen, |b| b.scanning || b.working);
    with_cx(&t, screen, |cx| {
        let finger = Point::new(screen.w / 2, screen.h / 2);
        books.on_gesture(Gesture::Down(finger), cx);
        // A check (here: Skip from elsewhere) changes the status while
        // the finger is down: nothing on Home changes yet.
        books.updates.skip(&"99.0.0".parse().unwrap());
        *cx.needs_redraw = false;
        books.on_background(cx);
        assert!(books.notice.is_some(), "nothing changes under a finger");
        assert!(!*cx.needs_redraw);
        books.on_gesture(Gesture::Cancel(finger), cx);
        books.on_background(cx);
    });
    assert!(books.notice.is_none(), "the notice goes once the finger lifts");
    assert!(books.update_dot, "the Settings dot stays while an update exists");
    assert_eq!((books.home_view.continue_rect, books.home_view.notice_rect), layout, "its spot stays reserved");
    std::fs::remove_dir_all(root).ok();
    Ok(())
}

#[test]
fn home_startup_prefetches_exact_first_draw_covers_and_draw_keeps_queue() -> anyhow::Result<()> {
    for (w, h, dpi) in [(1272, 1696, 300), (1696, 1272, 300), (600, 800, 167)] {
        let root = temp_root(&format!("home-prefetch-{w}x{h}"));
        let _ = std::fs::remove_dir_all(&root);
        let store = Store::at(root.clone());
        std::fs::create_dir_all(store.cover_path("x").parent().unwrap())?;
        let mut index = LibraryIndex::default();
        for i in 0..5 {
            let id = format!("b{i}");
            let mut b = book(i);
            b.id = id.clone();
            b.cover = Cover::Ready(id.clone());
            image::GrayImage::from_pixel(covers::WIDTH, covers::HEIGHT, image::Luma([40 + i as u8 * 20]))
                .save(crate::library::covers::in_shard(store.cover_path(&id)))?;
            store.save_book(
                &id,
                &BookState {
                    position: if i == 0 { crate::document::Position("p1".into()) } else { Default::default() },
                    progress: if i == 0 { 3500 } else { 0 },
                    last_opened: 100 - i as u64,
                    ..Default::default()
                },
            )?;
            index.books.push(b);
        }
        store.rebuild_home_summary(&index)?;
        let t = Theme::for_dpi(dpi);
        let screen = Rect::new(0, 0, w, h);
        let mut books =
            Books::with_library(&t, screen, Rc::new(Worker::stub()), store.clone(), Some(LibraryWorker::stub()));
        books.thumbnails = Thumbnails::prefetching(store.clone());
        let specs = books.home_covers(&t);
        let expected = 1 + books.grid.cells().len();
        assert_eq!(specs.len(), expected, "{w}x{h}: resume + visible recent covers");
        assert!(expected >= 4, "{w}x{h}: resume + recent row");
        books.thumbnails.prefetch(specs.clone());
        books.thumbnails.wait_prefetch();
        assert_eq!(books.thumbnails.images.len(), specs.len());
        // Hide cover files on disk: any size or fit mismatch in draw() fails.
        let cover_dir = store.covers_dir();
        std::fs::remove_dir_all(&cover_dir)?;
        let (mut canvas, mut text, mut icons) = renderers(w, h);
        let mut hints = Vec::new();
        books.draw(&mut DrawCx::new(&mut canvas, &mut text, &mut icons, &t, &mut hints));
        assert!(books.thumbnails.failed.is_empty(), "{w}x{h}: every Home cover must hit prefetch");
        assert!(books.thumbnails.requests.is_empty());
        assert_eq!(books.thumbnails.images.len(), specs.len());
        // Home's draw must not cancel the startup prefetch set.
        assert!(!books.thumbnails.prefetching.is_empty());
        drop(books);
        std::fs::remove_dir_all(root).ok();
    }
    Ok(())
}

#[test]
fn a_single_root_library_skips_the_chooser() -> anyhow::Result<()> {
    let root = temp_root("single-root");
    let library = root.join("My Library");
    std::fs::create_dir_all(&library)?;
    let store = Store::at(root.join("data"));
    store.save_library_folders(vec![root.join("documents"), library.clone()])?;
    let mut b0 = book(0);
    b0.path = library.join("loose.epub");
    let mut b1 = book(1);
    b1.path = library.join("Tolkien/hobbit.epub");
    let index = LibraryIndex { books: vec![b0, b1], ..Default::default() };
    store.save_library(&index)?;
    store.rebuild_home_summary(&index)?;
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1272, 1696);
    let mut books =
        Books::with_library(&t, screen, Rc::new(Worker::stub()), store.clone(), Some(LibraryWorker::stub()));
    assert_eq!(books.library_card_subtitle(), "1 folder · 2 books");
    let home_battery = books.battery_rect;
    // Tapping the Library card skips the root chooser because only My Library has books.
    with_cx(&t, screen, |cx| {
        let card = books.home_view.library_card.center();
        tap(&mut books, card, cx);
        books.scanning = false;
        assert!(!books.is_home());
        assert_eq!(books.navigation.folder, Some(library.clone()));
        assert!(books.is_top_level());
        assert_eq!(books.library_subtitle(), "1 folder · 2 books");
        assert!(!books.back.enabled, "no Back arrow at single-root top level");
        assert!(books.new_folder.enabled, "New folder enabled at single-root top level");
        assert_eq!(books.battery_rect, home_battery, "battery stays fixed across Home & Library");
        // Entering subfolder enables Back.
        books.navigate(Some(library.join("Tolkien")), cx);
        assert!(!books.is_top_level());
        assert_eq!(books.library_subtitle(), "1 book");
        assert!(books.back.enabled);
        // Tapping Home icon returns to Home.
        let home = books.home_action.rect().center();
        tap(&mut books, home, cx);
        assert!(books.is_home());
    });
    drop(books);
    std::fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn manual_refresh_triggers_rescan_and_toasts_on_completion() -> anyhow::Result<()> {
    let root = temp_root("manual-refresh");
    let library = root.join("books");
    std::fs::create_dir_all(&library)?;
    let store = Store::at(root.join("data"));
    store.save_library_folders(vec![library])?;
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1272, 1696);
    let mut books = Books::with_store(&t, screen, Rc::new(Worker::stub()), store);
    // Let the initial startup scan settle without toasting.
    let toasts = wait_while(&mut books, &t, screen, |b| b.scanning || b.working);
    assert!(toasts.is_empty(), "startup scan never toasts: {toasts:?}");
    // Tapping Refresh triggers a rescan and toasts once it finishes.
    // An earlier pass ending meanwhile (held here) doesn't count.
    books.library.pause(true);
    let btn = books.rescan_action.rect().center();
    with_cx(&t, screen, |cx| tap(&mut books, btn, cx));
    let asked = books.manual_rescan.expect("a rescan was asked");
    assert!(books.scanning);
    std::thread::sleep(std::time::Duration::from_millis(50));
    books.library.post_status(crate::library::worker::Status {
        scanning: false,
        working: false,
        errors: Vec::new(),
        rescan: asked - 1,
    });
    with_cx(&t, screen, |cx| {
        books.on_background(cx);
        assert!(cx.toast.is_none(), "an earlier pass doesn't announce the rescan");
    });
    assert!(books.scanning && books.manual_rescan.is_some());
    books.library.pause(false);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let mut toasted = None;
    while toasted.is_none() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(5));
        with_cx(&t, screen, |cx| {
            books.on_background(cx);
            if let Some(t) = cx.toast.take() {
                toasted = Some(t.text);
            }
        });
    }
    assert_eq!(toasted.as_deref(), Some("Library updated"));
    assert!(books.manual_rescan.is_none());
    drop(books);
    std::fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn home_portrait_layout_matches_mockup_dimensions_and_cover_outlines() -> anyhow::Result<()> {
    let (store, root) = collection_fixture("home-portrait-spec")?;
    let mut index = store.library();
    for (i, b) in index.books.iter_mut().take(5).enumerate() {
        b.metadata.title = if i == 0 {
            "A Very Long Book Title That Should Wrap Cleanly Across Two Lines Without Overflowing".into()
        } else {
            format!("Recent Title {i}")
        };
        store.save_book(
            &b.id,
            &BookState {
                position: if i == 0 { crate::document::Position("p1".into()) } else { Default::default() },
                progress: if i == 0 { 3400 } else { 0 },
                last_opened: 100 - i as u64,
                ..Default::default()
            },
        )?;
    }
    store.save_library(&index)?;
    store.rebuild_home_summary(&index)?;
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1272, 1696);
    let mut books =
        Books::with_library(&t, screen, Rc::new(Worker::stub()), store.clone(), Some(LibraryWorker::stub()));
    // Continue reading cover matches 312 × 468 at 300 dpi.
    let continue_cover = continue_cover_rect(books.home_view.continue_rect);
    assert_eq!((continue_cover.w, continue_cover.h), (312, 468));
    assert_eq!(continue_cover.x, t.margin);
    // Divider separates Continue reading from Recent books.
    let div_y = books.home_view.divider_y.expect("divider between Continue and Recent");
    assert!(div_y > books.home_view.continue_rect.bottom() && div_y < books.header.y);
    // 4-column flush Recent books row with 258 × 387 covers.
    let cells = books.grid.cells();
    assert_eq!(cells[0].1.x, t.margin);
    assert_eq!(cells[3].1.right(), screen.right() - t.margin);
    for (_, cell) in &cells {
        let cover = books.cover_rect(*cell, &t);
        assert_eq!((cover.w, cover.h), (258, 387));
    }
    assert_eq!(books.home_view.library_card.h, 156);
    // Drawing paints a 3 px black divider.
    let (mut canvas, mut text, mut icons) = renderers(1272, 1696);
    let mut hints = Vec::new();
    books.draw(&mut DrawCx::new(&mut canvas, &mut text, &mut icons, &t, &mut hints));
    let px = |canvas: &crate::gfx::Canvas, x: i32, y: i32| canvas.gray_data()[y as usize * 1272 + x as usize];
    assert_eq!(px(&canvas, t.margin + 100, div_y), INK);
    // Pressing the Library card inverts it with a Fast hint.
    let card_pt = books.home_view.library_card.center();
    with_cx(&t, screen, |cx| {
        books.on_gesture(Gesture::Down(card_pt), cx);
    });
    hints.clear();
    canvas.fill(PAPER);
    books.draw(&mut DrawCx::new(&mut canvas, &mut text, &mut icons, &t, &mut hints));
    assert!(hints.iter().any(|h| h.rect == books.home_view.library_card && h.mode == RefreshMode::Fast));
    assert_eq!(px(&canvas, books.home_view.library_card.x + 20, books.home_view.library_card.y + 20), INK_FILL);
    drop(books);
    std::fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn home_bottom_cards_fit_their_text_and_reading_stats_opens() -> anyhow::Result<()> {
    let (store, root) = collection_fixture("home-cards")?;
    let mut text = crate::gfx::TextRenderer::new();
    for (w, h, dpi) in crate::ui::fit::SCREENS {
        let t = Theme::for_dpi(dpi);
        let screen = Rect::new(0, 0, w, h);
        let mut books =
            Books::with_library(&t, screen, Rc::new(Worker::stub()), store.clone(), Some(LibraryWorker::stub()));
        // Where the cards go: books_layout_fits_six_screens.
        let stats = books.home_view.stats_card;
        let card = HomeCard::at(&t, stats);
        assert_eq!(card.narrow, (w, h) == (600, 800), "only a 6\" Kindle upright shortens the title");
        for title in [if card.narrow { "Stats" } else { "Reading stats" }, "Library"] {
            assert!(text.width(title, card.title_style) <= card.title.w as f32, "{title} at {w}x{h}");
        }
        for subtitle in ["38 min today", "12h 45m this week", "No reading yet", "None this week", "345 books"] {
            assert!(text.width(subtitle, t.small) <= card.subtitle.w as f32, "{subtitle} at {w}x{h}");
        }
        // Tapping the card opens Reading Stats.
        let mut pushed = false;
        with_cx(&t, screen, |cx| {
            books.on_gesture(Gesture::Down(stats.center()), cx);
            pushed = matches!(books.on_gesture(Gesture::Tap(stats.center()), cx), Action::Push(_));
        });
        assert!(pushed, "{w}x{h}");
    }
    std::fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn the_stats_card_rolls_over_to_the_week_and_reads_again_on_waking() -> anyhow::Result<()> {
    use crate::stats::{Day, store::StatsSummary};
    let summary = StatsSummary {
        version: 1,
        date: "2026-12-01".into(),
        today_secs: 38 * 60,
        week_start: "2026-11-30".into(),
        week_secs: 250 * 60,
    };
    let on = |date: &str| stats_subtitle(Some(&summary), Day::parse(date));
    assert_eq!(on("2026-12-01"), "38 min today");
    assert_eq!(on("2026-12-02"), "4h 10m this week", "a new day");
    assert_eq!(on("2026-12-07"), "None this week", "a new week");
    let glance = StatsSummary { today_secs: 25, week_secs: 25, ..summary.clone() };
    assert_eq!(stats_subtitle(Some(&glance), Day::parse("2026-12-01")), "< 1 min today", "as in Overview");
    assert_eq!(stats_subtitle(None, Day::parse("2026-12-01")), "No reading yet");
    let (store, root) = collection_fixture("stats-card")?;
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1272, 1696);
    let mut books =
        Books::with_library(&t, screen, Rc::new(Worker::stub()), store.clone(), Some(LibraryWorker::stub()));
    assert_eq!(books.home_view.stats_subtitle, "No reading yet");
    let today = Day::today().unwrap();
    let written = StatsSummary {
        date: today.to_string(),
        week_start: today.monday().to_string(),
        today_secs: 45 * 60,
        week_secs: 45 * 60,
        ..summary
    };
    std::fs::create_dir_all(crate::stats::store::dir(&root))?;
    crate::store::atomic(&crate::stats::store::dir(&root).join("summary.json"), &written)?;
    books.on_wake(std::time::Instant::now());
    assert_eq!(books.home_view.stats_subtitle, "45 min today");
    drop(books);
    std::fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn home_empty_and_partial_states_anchor_library_card() -> anyhow::Result<()> {
    let (store, root) = collection_fixture("home-states")?;
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1272, 1696);
    let mut books =
        Books::with_library(&t, screen, Rc::new(Worker::stub()), store.clone(), Some(LibraryWorker::stub()));
    // 1. Fresh launch before scan completes: empty Home, "Scanning…" subtitle, card at bottom.
    assert!(books.home_view.continue_id.is_none() && books.books.is_empty());
    assert!(books.home_view.divider_y.is_none());
    assert_eq!(books.library_card_subtitle(), "Scanning…");
    assert_eq!(books.home_message(), Some(HomeMessage::Finding));
    assert_eq!(books.home_view.library_card.bottom(), screen.bottom() - t.margin);
    let empty_card = books.home_view.library_card;
    let empty_notice = books.home_view.notice_rect;
    // Prompt draws inside the empty region above notice_rect.
    let (mut canvas, mut text, mut icons) = renderers(1272, 1696);
    books.draw(&mut DrawCx::new(&mut canvas, &mut text, &mut icons, &t, &mut Vec::new()));
    let gray = canvas.gray_data();
    let prompt_ink = (t.top_bar..books.home_view.notice_rect.y)
        .flat_map(|y| (t.margin..screen.right() - t.margin).map(move |x| gray[y as usize * 1272 + x as usize]))
        .any(|p| p < PAPER);
    assert!(prompt_ink, "empty Home shows the muted prompt above the Library card");
    // The worker calls the unscanned Home complete. Only a finished scan
    // of these folders says there are no books.
    books.home.complete = true;
    let background = |books: &mut Books| {
        let mut redraw = false;
        with_cx(&t, screen, |cx| {
            books.on_background(cx);
            redraw = *cx.needs_redraw;
        });
        redraw
    };
    assert!(!background(&mut books), "nothing new to show");
    assert_eq!(books.library_card_subtitle(), "Scanning…");
    books.scanning = false;
    for roots in [None, Some(vec![PathBuf::from("/old")])] {
        books.scanned = roots;
        assert_eq!(books.home_message(), Some(HomeMessage::Finding));
    }
    books.scanned = Some(books.roots.clone());
    for waiting in [true, false] {
        books.pending_home = waiting.then(Summary::default);
        let message = if waiting { HomeMessage::Finding } else { HomeMessage::NoBooks };
        assert_eq!(books.home_message(), Some(message));
    }
    books.changes = vec![(1, PathChange::Remove("/books/x.epub".into()))];
    assert_eq!(books.home_message(), Some(HomeMessage::Finding), "the worker's Home may still bring books");
    books.changes.clear();
    assert_eq!(books.library_card_subtitle(), "Empty");
    with_cx(&t, screen, |cx| {
        books.redraw_home_status(cx);
        assert!(*cx.needs_redraw, "an empty scan changes no book, but the message");
    });
    // No books: both ways to get some. Choose folders opens Settings'
    // Library page alone, so Back comes back here.
    for (button, opens) in [(books.home_view.transfer.rect(), None), (books.home_view.folders.rect(), Some("Library"))]
    {
        assert!(button.y > t.top_bar && button.bottom() < books.home_view.notice_rect.y);
        with_cx(&t, screen, |cx| {
            books.on_gesture(Gesture::Down(button.center()), cx);
            let Action::Push(mut pushed) = books.on_gesture(Gesture::Tap(button.center()), cx) else {
                panic!("{button:?} opens a screen")
            };
            if let Some(name) = opens {
                assert_eq!(pushed.name(), name);
                let back = Point::new(t.margin + t.target / 2 - t.mm(2.0), t.top_bar / 2);
                pushed.on_gesture(Gesture::Down(back), cx);
                assert!(matches!(pushed.on_gesture(Gesture::Tap(back), cx), Action::Pop));
            }
        });
    }

    // The shelf: two rows while nothing was opened, one under the first
    // book opened, gone with the second.
    let index = store.library();
    for (opened, continues, shown) in [(0, false, 8), (1, true, 4), (2, true, 1)] {
        if opened > 0 {
            let state = BookState {
                position: crate::document::Position("p".into()),
                last_opened: opened,
                ..Default::default()
            };
            store.save_book(&index.books[opened as usize].id, &state)?;
        }
        store.rebuild_home_summary(&index)?;
        books.home = store.home_summary().unwrap();
        books.refresh(&t);
        assert_eq!((books.home_view.continue_id.is_some(), books.books.len()), (continues, shown), "{opened} opened");
        assert_eq!(books.home_message(), None);
        assert_eq!(books.home.shelf(8).is_empty(), opened == 2);
    }

    // 2. Recents-only (no Continue reading): Recent books starts near the top; card stays at bottom.
    for (i, b) in index.books.iter().take(3).enumerate() {
        store.save_book(&b.id, &BookState { last_opened: 10 + i as u64, ..Default::default() })?;
    }
    store.rebuild_home_summary(&index)?;
    books.home = store.home_summary().unwrap();
    books.refresh(&t);
    assert!(books.home_view.continue_id.is_none() && books.home_view.divider_y.is_none());
    assert_eq!(books.books.len(), 3);
    assert!(books.header.y < t.top_bar + t.mm(5.0), "Recent books starts near the top without Continue reading");
    assert_eq!(books.home_view.library_card, empty_card);
    assert_eq!(books.home_view.notice_rect, empty_notice);

    // 3. Continue-only (no Recent books): Continue reading shown, no orphan divider, card stays at bottom.
    books.home.books.truncate(1);
    books.home.books[0].status.has_position = true;
    books.refresh(&t);
    assert!(books.home_view.continue_id.is_some() && books.books.is_empty());
    assert!(books.home_view.divider_y.is_none(), "no divider without Recent books below");
    assert_eq!(books.home_view.library_card, empty_card);
    assert_eq!(books.home_view.notice_rect, empty_notice);
    drop(books);
    std::fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn home_settings_hide_recent_books_and_reading_stats() -> anyhow::Result<()> {
    let (store, root) = collection_fixture("home-settings")?;
    let mut index = store.library();
    for (i, b) in index.books.iter_mut().take(5).enumerate() {
        b.cover = library::Cover::Ready(format!("cover-{i}.png"));
        store.save_book(
            &b.id,
            &BookState {
                position: if i == 0 { crate::document::Position("p1".into()) } else { Default::default() },
                progress: 4500,
                last_opened: 50 - i as u64,
                ..Default::default()
            },
        )?;
    }
    store.rebuild_home_summary(&index)?;
    let (_, mut text, mut icons) = renderers(1, 1);

    // Every screen fits with both hidden: centered Library card (never narrow)
    // and a centered solo Continue reading card spanning full-width notice.
    store.update_settings(|s| (s.home_recent_books, s.home_reading_stats) = (false, false))?;
    for (w, h, dpi) in crate::ui::fit::SCREENS {
        let t = Theme::for_dpi(dpi);
        let screen = Rect::new(0, 0, w, h);
        let mut books =
            Books::with_library(&t, screen, Rc::new(Worker::stub()), store.clone(), Some(LibraryWorker::stub()));
        assert!(books.home_view.continue_id.is_some(), "{w}x{h}");
        assert!(books.books.is_empty(), "{w}x{h}: Recent books hidden");
        assert!(books.home_view.divider_y.is_none(), "{w}x{h}");
        assert_eq!(books.home_covers(&t).len(), 1, "{w}x{h}: only Continue cover prefetched");
        assert!(books.home_view.stats_card.is_empty(), "{w}x{h}: Reading stats hidden");
        let lib = books.home_view.library_card;
        assert!((lib.center().x - w / 2).abs() <= 1, "{w}x{h}: Library card centered");
        assert!(!HomeCard::at(&t, lib).narrow, "{w}x{h}: centered Library card has room for full subtitle");
        assert_eq!(books.home_view.notice_rect.x, t.margin, "{w}x{h}: notice full width");
        assert_eq!(books.home_view.notice_rect.right(), w - t.margin, "{w}x{h}");
        let cont = books.home_view.continue_rect;
        let cover = books.home_view.continue_cover;
        assert!(cont.y >= t.top_bar && cont.bottom() < books.home_view.notice_rect.y, "{w}x{h}");
        assert!((cont.center().x - w / 2).abs() <= 1, "{w}x{h}: solo Continue centered horizontally");
        if h > w {
            assert!(books.home_view.continue_stacked, "{w}x{h}: portrait solo stacks vertically");
            assert!((cover.center().x - w / 2).abs() <= 1, "{w}x{h}: stacked cover centered");
            assert!(cover.y > cont.y && cover.bottom() < cont.bottom(), "{w}x{h}: room above and below cover");
        } else {
            assert!(!books.home_view.continue_stacked, "{w}x{h}: landscape solo stays side-by-side");
            assert_eq!(cover, continue_cover_rect(cont), "{w}x{h}");
        }
        let expected_fit = if covers::needs_hero(cover.w as u32, cover.h as u32) { Fit::Hero } else { Fit::Cover };
        assert_eq!(books.home_covers(&t)[0].fit, expected_fit, "{w}x{h}");
        // Tapping where the stats card would be does nothing.
        let old_stats = Point::new(w - t.margin - lib.w / 4, lib.center().y);
        with_cx(&t, screen, |cx| {
            books.on_gesture(Gesture::Down(old_stats), cx);
            assert!(matches!(books.on_gesture(Gesture::Tap(old_stats), cx), Action::None), "{w}x{h}");
        });
        let mut canvas = crate::gfx::Canvas::new(w as u32, h as u32);
        books.draw(&mut DrawCx::new(&mut canvas, &mut text, &mut icons, &t, &mut Vec::new()));
    }

    // With nothing in progress and Recent books off, Start reading stays hidden
    // and Home asks to open a book from Library.
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1272, 1696);
    let mut books =
        Books::with_library(&t, screen, Rc::new(Worker::stub()), store.clone(), Some(LibraryWorker::stub()));
    let unopened = index.books.iter().map(|b| library::home::Entry::new(b, &BookState::default()));
    books.home = Summary::select(unopened);
    books.refresh(&t);
    assert!(books.home_view.continue_id.is_none() && books.books.is_empty());
    assert_eq!(books.home_message(), Some(HomeMessage::OpenLibrary));

    // Turning the switches back on in Settings refreshes Home and reloads stats.
    let today = crate::stats::Day::today().unwrap();
    let written = crate::stats::store::StatsSummary {
        version: 1,
        date: today.to_string(),
        today_secs: 15 * 60,
        week_start: today.monday().to_string(),
        week_secs: 15 * 60,
    };
    std::fs::create_dir_all(crate::stats::store::dir(&root))?;
    crate::store::atomic(&crate::stats::store::dir(&root).join("summary.json"), &written)?;
    assert!(books.home_view.stats_subtitle.is_empty(), "stats file not read while hidden");
    store.update_settings(|s| (s.home_recent_books, s.home_reading_stats) = (true, true))?;
    with_cx(&t, screen, |cx| books.on_background(cx));
    assert!(!books.home_view.stats_card.is_empty());
    assert_eq!(books.home_view.stats_subtitle, "15 min today");
    assert!(!books.books.is_empty(), "Start reading returns when Recent books is turned back on");

    drop(books);
    std::fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn home_hero_cover_falls_back_then_upgrades_when_ready() -> anyhow::Result<()> {
    let (store, root) = collection_fixture("home-hero-upgrade")?;
    store.update_settings(|s| (s.home_recent_books, s.home_reading_stats) = (false, false))?;
    let mut index = store.library();
    let book = &mut index.books[0];
    book.cover = Cover::Ready(book.id.clone());
    let key = book.id.clone();
    store.save_library(&index)?;
    store.save_book(
        &key,
        &BookState {
            position: crate::document::Position("p1".into()),
            progress: 2500,
            last_opened: 10,
            ..Default::default()
        },
    )?;
    store.rebuild_home_summary(&index)?;
    image::GrayImage::from_pixel(covers::WIDTH, covers::HEIGHT, image::Luma([100]))
        .save(crate::library::covers::in_shard(store.cover_path(&key)))?;

    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1272, 1696);
    let mut books =
        Books::with_library(&t, screen, Rc::new(Worker::stub()), store.clone(), Some(LibraryWorker::stub()));
    let cover = books.home_view.continue_cover;
    assert!(covers::needs_hero(cover.w as u32, cover.h as u32));

    // First draw: hero PNG absent -> falls back to the 288x432 thumbnail and requests the hero once.
    let (_, mut text, mut icons) = renderers(1, 1);
    let mut canvas = crate::gfx::Canvas::new(screen.w as u32, screen.h as u32);
    books.draw(&mut DrawCx::new(&mut canvas, &mut text, &mut icons, &t, &mut Vec::new()));
    let (cw, ch) = (cover.w as u32, cover.h as u32);
    let cache_key = (key.clone(), cover.w, cover.h, Fit::Hero);
    assert_eq!(books.thumbnails.images[&cache_key].cover.sample_pixel(cw / 2, ch / 2), 100);
    // Second draw before hero finishes does not duplicate the request.
    books.draw(&mut DrawCx::new(&mut canvas, &mut text, &mut icons, &t, &mut Vec::new()));
    assert!(books.thumbnails.take_hero_request().is_none());

    // Once the worker writes the hero PNG and notifies, the fallback entry is evicted and replaced.
    std::fs::create_dir_all(store.hero_cover_dir())?;
    image::GrayImage::from_pixel(cw, ch, image::Luma([220])).save(store.hero_cover_path(&key, cw, ch))?;
    books.thumbnails.hero_ready(&[(key.clone(), cw, ch)]);
    books.draw(&mut DrawCx::new(&mut canvas, &mut text, &mut icons, &t, &mut Vec::new()));
    assert_eq!(books.thumbnails.images[&cache_key].cover.sample_pixel(cw / 2, ch / 2), 220);
    assert!(books.thumbnails.take_hero_request().is_none());

    drop(books);
    std::fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn books_layout_fits_six_screens() -> anyhow::Result<()> {
    let (store, root) = collection_fixture("layout-sweep")?;
    let index = store.library();
    for (i, b) in index.books.iter().take(5).enumerate() {
        store.save_book(
            &b.id,
            &BookState {
                position: if i == 0 { crate::document::Position("p1".into()) } else { Default::default() },
                progress: 4500,
                last_opened: 50 - i as u64,
                ..Default::default()
            },
        )?;
    }
    store.rebuild_home_summary(&index)?;
    let offer = Offer {
        version: "0.9.0".parse()?,
        released: "2026-12-01".into(),
        notes: "Update notes.".into(),
        components: vec!["app".into()],
        download: 1_000_000,
        unpacked: 1_500_000,
    };
    let (_, mut text, mut icons) = renderers(1, 1);
    for (w, h, dpi) in
        [(1272, 1696, 300), (1696, 1272, 300), (1072, 1448, 300), (1448, 1072, 300), (600, 800, 167), (800, 600, 167)]
    {
        let t = Theme::for_dpi(dpi);
        let screen = Rect::new(0, 0, w, h);
        let landscape = w > h;
        let mut books =
            Books::with_library(&t, screen, Rc::new(Worker::stub()), store.clone(), Some(LibraryWorker::stub()));
        books.notice = Some(offer.clone());

        // The top bar: no overlaps, gaps before Wi-Fi and Exit, inside the screen.
        assert!(books.title_rect.right() <= books.battery_rect.x, "{w}x{h}");
        assert!(books.battery_rect.right() <= books.search_action.rect().x, "{w}x{h}");
        assert!(books.search_action.rect().right() <= books.rescan_action.rect().x, "{w}x{h}");
        assert!(books.rescan_action.rect().right() < books.transfer_action.rect().x, "{w}x{h}: gap before Wi-Fi");
        assert!(books.transfer_action.rect().right() <= books.settings_action.rect().x, "{w}x{h}");
        assert!(books.settings_action.rect().right() < books.exit.rect().x, "{w}x{h}: gap before Exit");
        assert!(books.home_action.rect().right() <= books.battery_rect.x, "{w}x{h}");
        assert!(books.exit.rect().right() <= screen.right(), "{w}x{h}");

        // Home: Continue, Recent books, the notice and the two bottom cards in bounds.
        assert!(books.home_view.continue_rect.y >= t.top_bar, "{w}x{h}");
        assert!(books.home_view.continue_rect.bottom() <= books.home_view.library_card.y, "{w}x{h}");
        let (library, stats) = (books.home_view.library_card, books.home_view.stats_card);
        assert!(library.x == t.margin && stats.right() == w - t.margin, "{w}x{h}");
        assert_eq!((library.y, library.w, library.h), (stats.y, stats.w, stats.h), "{w}x{h}");
        assert!((stats.x - library.right() - t.mm(HOME_CARD_GAP_MM)).abs() <= 1, "{w}x{h}");
        assert!(books.home_view.library_card.bottom() == h - t.margin, "{w}x{h}");
        assert!(books.home_view.notice_rect.bottom() < books.home_view.library_card.y, "{w}x{h}");
        assert!(books.grid.rect().bottom() < books.home_view.notice_rect.y, "{w}x{h}");
        if landscape {
            assert!(books.home_view.divider_y.is_none(), "{w}x{h}: no horizontal divider side-by-side");
            assert!(books.home_view.continue_rect.right() < books.header.x, "{w}x{h}: Continue left, Recent right");
            assert_eq!(books.home_view.notice_rect.x, books.header.x, "{w}x{h}: notice sits under Recent books");
            assert_eq!(books.home_view.notice_rect.w, books.header.w, "{w}x{h}");
            assert!((2..=3).contains(&books.books.len()), "{w}x{h}: 2-3 recent books in landscape");
        } else {
            assert!(books.home_view.divider_y.is_some(), "{w}x{h}");
            assert!(books.home_view.continue_rect.bottom() < books.header.y, "{w}x{h}: Continue above Recent");
            assert_eq!(books.books.len(), 4, "{w}x{h}: 4 recent books in portrait");
        }
        let mut canvas = crate::gfx::Canvas::new(w as u32, h as u32);
        books.draw(&mut DrawCx::new(&mut canvas, &mut text, &mut icons, &t, &mut Vec::new()));

        // The shelf instead: two rows alone in portrait, one otherwise.
        let history = std::mem::take(&mut books.home);
        let unopened = index.books.iter().map(|b| library::home::Entry::new(b, &BookState::default()));
        let resume = history.books.iter().find(|e| e.can_resume()).cloned();
        for resume in [None, resume] {
            books.home = Summary::select(unopened.clone().chain(resume.clone()));
            books.refresh(&t);
            assert_eq!(books.home_view.continue_id.is_some(), resume.is_some(), "{w}x{h}");
            let cols = books.grid.cells().iter().filter(|(_, c)| c.y == books.grid.cells()[0].1.y).count();
            let rows = if landscape || resume.is_some() { 1 } else { 2 };
            assert_eq!(books.books.len(), cols * rows, "{w}x{h}: {rows} shelf rows");
            assert!(books.header.y >= t.top_bar && books.header.bottom() < books.grid.rect().y, "{w}x{h}");
            assert!(books.grid.rect().bottom() < books.home_view.notice_rect.y, "{w}x{h}");
            for (_, cell) in books.grid.cells() {
                let cover = books.cover_rect(cell, &t);
                assert!(cover.h * 100 >= cell.w * 3 / 2 * 80, "{w}x{h}: covers fill the cell: {cover:?} {cell:?}");
            }
            books.draw(&mut DrawCx::new(&mut canvas, &mut text, &mut icons, &t, &mut Vec::new()));
        }
        books.home = history;

        // Search: header, pager and grid clear each other; the battery stays put.
        let home_battery = books.battery_rect;
        books.home_active = false;
        books.refresh(&t);
        with_cx(&t, screen, |cx| {
            books.navigate(Some("/books/Fiction".into()), cx);
            books.toggle_search(cx);
            assert_eq!(books.search_action.icon, Icon::Close);
            assert_eq!(books.battery_rect, home_battery, "{w}x{h}: battery stays fixed in Search");
            assert!(books.pager.compact && books.pager.visible(), "{w}x{h}");
            assert!(books.header.right() <= books.pager.rect().x, "{w}x{h}: results header clears pager");
            assert!(books.header.bottom() < books.grid.rect().y, "{w}x{h}");
            assert!(books.grid.rect().bottom() <= screen.bottom() - t.margin, "{w}x{h}");
            if landscape {
                let search = books.search.as_ref().unwrap();
                assert_eq!(search.all.rect().y, t.top_bar + t.mm(2.0), "{w}x{h}");
                assert_eq!(search.current.rect().y, search.all.rect().y, "{w}x{h}");
                // The open keyboard may cover the bottom of row 0, as on a phone: short
                // landscape screens have no room for a whole row above it. The result
                // count and the top half of each cover, with its title, stay visible.
                let keyboard = search.keyboard.rect().y;
                let cover = grid_cover_rect(&books.grid, books.grid.cells()[0].1, &t);
                assert!(books.header.bottom() <= keyboard, "{w}x{h}: results header above the keyboard");
                assert!(cover.center().y <= keyboard, "{w}x{h}: cover {cover:?} half above the keyboard ({keyboard})");
            }
            let titles: Vec<_> = books.books.iter().map(|b| sort::Natural::new(&b.metadata.title)).collect();
            assert!(titles.is_sorted(), "{w}x{h}: fixed Title order");
        });
        books.draw(&mut DrawCx::new(&mut canvas, &mut text, &mut icons, &t, &mut Vec::new()));
        drop(books);

        // Library tiles: folder previews inside their tile, selection badges inside
        // their cover and clear of the count badge.
        let top = t.top_bar + t.mm(LIBRARY_HEADER_TOP_MM) + t.mm(LIBRARY_HEADER_H_MM) + t.mm(LIBRARY_HEADER_GAP_MM);
        let bottom = screen.bottom() - t.margin;
        let (cols, rows) = library_grid_dims(screen, &t);
        let (gap_x, gap_y) = library_grid_gaps(cols, &t);
        let mut grid = Grid::new(12, cols, rows);
        grid.place(Rect::new(t.margin, top, screen.w - 2 * t.margin, (bottom - top).max(t.target)), gap_x, gap_y);
        let cell = grid.cells()[0].1;
        let r = grid_folder_rect(&grid, cell, false, &t);
        let count_w = text.width("999", t.caption.weight(Weight::SemiBold).gray(INK)).ceil() as i32;
        // Stack previews of 1, 2 and 3 books pin the front cover to the bottom-left:
        // one badge spot for all.
        let stack3 = folder_tile::layout(FolderPreview::Stack, 3, r, &t).unwrap();
        let b3 = selection::badge_rect(stack3.front, &t);
        for books in [1, 2] {
            let l = folder_tile::layout(FolderPreview::Stack, books, r, &t).unwrap();
            assert_eq!(selection::badge_rect(l.front, &t), b3, "{w}x{h} Stack({books})");
        }
        for mode in [FolderPreview::Stack, FolderPreview::Latest, FolderPreview::Covers] {
            let l = folder_tile::layout(mode, 4, r, &t).unwrap();
            assert!(r.contains_rect(&l.bounds), "{w}x{h} {mode:?}: {:?} inside {r:?}", l.bounds);
            assert!(l.covers.iter().all(|c| !c.1.is_empty() && l.bounds.contains_rect(&c.1)), "{w}x{h} {mode:?}");
            let sel = selection::badge_rect(l.front, &t);
            let count = folder_tile::count_badge_rect(l.front, count_w, &t);
            assert!(l.front.contains_rect(&sel), "{w}x{h} {mode:?}: badge {sel:?} inside {:?}", l.front);
            assert!(sel.intersect(&count).is_none(), "{w}x{h} {mode:?}: {sel:?} clear of the count {count:?}");
        }
        // Icon tiles put the badge in the top-left of the tile; book tiles on the cover.
        assert!(r.contains_rect(&selection::badge_rect(r, &t)), "{w}x{h} Icon");
        let cover = grid_cover_rect(&grid, cell, &t);
        assert!(cover.contains_rect(&selection::badge_rect(cover, &t)), "{w}x{h} Book");

        // The selection bar's buttons fit their full labels.
        let sel = Selection::new_for_test(&t, screen);
        for btn in [&sel.all, &sel.move_items, &sel.delete, &sel.paste, &sel.cancel] {
            let label_w = text.width(&btn.label, t.button).ceil() as i32;
            assert!(label_w <= btn.rect().w - 2 * t.mm(2.0), "{w}x{h}: {:?} ({label_w} px) clips", btn.label);
        }
    }
    std::fs::remove_dir_all(root)?;
    Ok(())
}

/// Robin Hobb: 14 loose books and a two-book series (two pages inside
/// her), all Fantasy; Ann Leckie: one book, in the folder `Leckie`.
fn browse_fixture(label: &str) -> anyhow::Result<(Store, PathBuf)> {
    let root = temp_root(&format!("browse-{label}"));
    let store = Store::at(root.clone());
    let mut settings = store.settings();
    settings.library_folders = Some(vec!["/books".into()]);
    store.save_settings(&settings)?;
    let books = (0..17)
        .map(|i| {
            let mut b = book(i);
            b.path = if i == 16 { "/books/Leckie/16.epub".into() } else { format!("/books/{i}.epub").into() };
            let m = &mut b.metadata;
            if i != 16 {
                m.subjects = vec!["Fantasy".into()];
            }
            m.creators = vec![if i == 16 {
                library::Creator { name: "Ann Leckie".into(), sort: String::new() }
            } else {
                library::Creator { name: "Robin Hobb".into(), sort: "Hobb, Robin".into() }
            }];
            if (14..16).contains(&i) {
                // Numbered against their order in the index.
                (m.series, m.series_index) = ("Farseer".into(), (16 - i).to_string());
            }
            b
        })
        .collect();
    store.save_library(&LibraryIndex { books, ..Default::default() })?;
    Ok((store, root))
}

#[test]
fn browse_by_groups_navigate_like_folders_without_folder_actions() -> anyhow::Result<()> {
    let (store, root) = browse_fixture("navigate")?;
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1272, 1696);
    let mut books = browsing_books(&t, screen, Rc::new(Worker::stub()), store.clone());
    let names = |b: &Books| b.tiles.iter().map(|t| t.name.clone()).collect::<Vec<_>>();
    let ids = |b: &Books| b.books.iter().map(|b| b.id.clone()).collect::<Vec<_>>();
    with_cx(&t, screen, |cx| {
        let p = books.browse_rect.center();
        tap(&mut books, p, cx);
        let item = books.browse_menu().unwrap().item_rects(&t)[2].center();
        tap(&mut books, item, cx);
        assert_eq!(books.navigation.browse, library::groups::Browse::Authors);
        assert_eq!(names(&books), ["Hobb, Robin", "Ann Leckie"]);
        assert!(books.is_top_level() && books.books.is_empty());
        assert!(!books.show_new_folder(), "no New folder in a view of groups");

        let hobb = books.grid.cells()[0].1.center();
        tap(&mut books, hobb, cx);
        assert_eq!(books.breadcrumb(), ["Authors", "Hobb, Robin"]);
        assert_eq!((names(&books), books.books.len(), books.pager.pages), (vec!["Farseer".into()], 14, 2));
        // Book actions: no Move, in the menu or the selection.
        books.open_menu("0".into(), Point::new(600, 600), &t);
        let labels: Vec<_> = books.menu().unwrap().items.iter().map(|(_, l)| l.clone()).collect();
        books.overlay = None;
        assert!(labels.contains(&"Select".into()) && !labels.contains(&"Move".into()), "{labels:?}");
        books.start_selection(Target::Book("0".into()), cx);
        assert!(!books.selection.as_ref().unwrap().can_move);
        books.end_selection(cx);

        let next = books.pager.rect().split_right(t.target).0.center();
        tap(&mut books, next, cx);
        assert_eq!(books.pager.page, 1);
        let (group, series) = (books.tiles[0].group.clone(), books.tiles[0].series.clone());
        books.open_group(Some(group), series, cx);
        assert_eq!(books.breadcrumb(), ["Authors", "Hobb, Robin", "Farseer"]);
        assert_eq!(ids(&books), ["15", "14"], "series order, whatever the sort");
        assert!(!books.show_sort());
        let back = books.back.rect().center();
        tap(&mut books, back, cx);
        assert_eq!((books.breadcrumb().len(), books.pager.page), (2, 1), "back to the author at its page");
        tap(&mut books, back, cx);
        assert!(books.is_top_level());

        // A group's menu: no folder actions; its search finds only its books.
        books.open_group_menu(1, Point::new(600, 600), &t);
        let labels: Vec<_> = books.menu().unwrap().items.iter().map(|(_, l)| l.clone()).collect();
        assert_eq!(labels, ["Open", "Mark all finished", "Search in this group"]);
        let item = books.menu().unwrap().item_rects(&t)[2].center();
        tap(&mut books, item, cx);
        assert_eq!(ids(&books), ["16"]);
        books.search.as_mut().unwrap().keyboard.visible = false;
        let all = books.search.as_ref().unwrap().all.rect().center();
        tap(&mut books, all, cx);
        assert_eq!(books.books.len(), 17);
        let close = books.search_action.rect().center();
        tap(&mut books, close, cx);
        assert_eq!(books.breadcrumb(), ["Authors", "Ann Leckie"]);

        // A rescan without her book: back to the view's top.
        let mut index = store.library();
        index.books.retain(|b| b.id != "16");
        books.receive(Snapshot { index, revision: 1, ..Default::default() }, cx);
        assert!(books.is_top_level());
        assert_eq!(names(&books), ["Hobb, Robin"]);
        books.after_present();
        books.navigation_writer.flush().unwrap();
    });
    drop(books);
    // The view is remembered across restarts.
    let books = browsing_books(&t, screen, Rc::new(Worker::stub()), store);
    assert_eq!(books.navigation.browse, library::groups::Browse::Authors);
    assert_eq!(names(&books), ["Hobb, Robin", "Ann Leckie"], "the saved index still has her");
    drop(books);
    std::fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn all_books_lists_every_library_book_in_sort_order_and_is_remembered() -> anyhow::Result<()> {
    let root = temp_root("all-books");
    let store = Store::at(root.clone());
    store.save_library_folders(vec!["/books".into()])?;
    // 16 library books, some nested, titled against index order and by
    // authors in it; then one gone from disk, one in a folder no longer in
    // the list, and one outside every library folder.
    let index: Vec<Book> = (0..19)
        .map(|i| {
            let mut b = book(i);
            (b.metadata.title, b.metadata.authors) = (format!("Title {:02}", 18 - i), format!("Author {i:02}"));
            b.path = match i {
                16 => "/books/gone.epub".into(),
                17 => "/off/17.epub".into(),
                18 => "/elsewhere/18.epub".into(),
                _ if i % 3 == 0 => format!("/books/Nested/Deeper/{i}.epub").into(),
                _ => format!("/books/{i}.epub").into(),
            };
            b.available = i != 16;
            b
        })
        .collect();
    store.save_library(&LibraryIndex { books: index, ..Default::default() })?;
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1272, 1696);
    let mut books = browsing_books(&t, screen, Rc::new(Worker::stub()), store.clone());
    let all: Vec<String> = (0..16).map(|i| i.to_string()).collect();
    let mut ids: Vec<String> = Vec::new();
    with_cx(&t, screen, |cx| {
        books.set_browse(Browse::Books, cx);
        assert!(books.is_top_level() && books.tiles.is_empty() && books.folders.is_empty());
        assert_eq!((books.breadcrumb(), books.library_subtitle()), (vec!["All books".into()], "16 books".into()));
        ids = books.books.iter().map(|b| b.id.clone()).collect();
        assert_eq!(ids, all.iter().rev().cloned().collect::<Vec<_>>(), "by Title");
        books.set_sort(Sort::Author, cx);
        ids = books.books.iter().map(|b| b.id.clone()).collect();
        assert_eq!(ids, all, "by Author");
        assert!(books.show_sort() && !books.show_new_folder());
        assert_eq!(books.pager.pages, 2);
        let next = books.pager.rect().split_right(t.target).0.center();
        tap(&mut books, next, cx);
        books.after_present();
        books.navigation_writer.flush().unwrap();
    });
    drop(books);
    let books = browsing_books(&t, screen, Rc::new(Worker::stub()), store);
    assert_eq!((books.navigation.browse, books.pager.page), (Browse::Books, 1), "view and page remembered");
    drop(books);
    std::fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn search_starts_where_it_was_opened_and_names_the_place() -> anyhow::Result<()> {
    let (store, root) = browse_fixture("search-here")?;
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1272, 1696);
    let mut books = browsing_books(&t, screen, Rc::new(Worker::stub()), store);
    // Opens the tile named `name` in the current view of groups.
    fn open(b: &mut Books, name: &str, cx: &mut EventCx) {
        let tile = b.tiles.iter().find(|t| t.name == name).unwrap_or_else(|| panic!("no tile {name}"));
        let (group, series) = (tile.group.clone(), tile.series.clone());
        b.open_group(Some(group), series, cx);
    }
    let everything: Vec<String> = (0..17).map(|i| i.to_string()).collect();
    type Place = fn(&mut Books, &mut EventCx);
    let cases: [(&str, Place, &str, bool, Vec<String>); 6] = [
        ("Home", |b, cx| b.open_home(cx), "This folder", false, everything.clone()),
        ("a subfolder", |b, cx| b.navigate(Some("/books/Leckie".into()), cx), "This folder", true, vec!["16".into()]),
        (
            "an author",
            |b, cx| {
                b.set_browse(Browse::Authors, cx);
                open(b, "Ann Leckie", cx);
            },
            "This author",
            true,
            vec!["16".into()],
        ),
        (
            "a genre's series",
            |b, cx| {
                b.set_browse(Browse::Genres, cx);
                open(b, "Fantasy", cx);
                open(b, "Farseer", cx);
            },
            "This series",
            true,
            vec!["14".into(), "15".into()],
        ),
        ("the Authors top", |b, cx| b.set_browse(Browse::Authors, cx), "This folder", false, everything.clone()),
        ("the single-root Folders top", |b, cx| b.set_browse(Browse::Folders, cx), "This folder", false, everything),
    ];
    with_cx(&t, screen, |cx| {
        for (place, go, label, enabled, ids) in cases {
            books.set_browse(Browse::Folders, cx);
            books.navigate(Some("/books".into()), cx);
            go(&mut books, cx);
            books.toggle_search(cx);
            let search = books.search.as_ref().unwrap();
            assert_eq!((search.current.label.as_str(), search.current.enabled), (label, enabled), "{place}");
            assert_eq!(search.scope == Scope::All, !enabled, "{place}: starts in here when there is one");
            let mut shown: Vec<_> = books.books.iter().map(|b| b.id.clone()).collect();
            shown.sort_by_key(|id| id.parse::<usize>().unwrap());
            assert_eq!(shown, ids, "{place}");
            books.toggle_search(cx);
        }
    });
    drop(books);
    std::fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn status_waits_for_states_then_follows_marking_finished() -> anyhow::Result<()> {
    // 36 books: more states than are read on the UI thread.
    let (store, root) = warm_fixture("status", 0)?;
    let reading = BookState { position: crate::document::Position("p".into()), last_opened: 5, ..Default::default() };
    store.save_book("0", &reading)?;
    store.save_book("1", &BookState { finished: true, ..reading })?;
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1272, 1696);
    let mut books = browsing_books_live(&t, screen, Rc::new(Worker::stub()), store);
    wait_while(&mut books, &t, screen, |b| b.scanning);
    let shown = |b: &Books| b.tiles.iter().map(|t| (t.name.clone(), t.books.len())).collect::<Vec<_>>();
    with_cx(&t, screen, |cx| books.set_browse(Browse::Status, cx));
    assert!(books.status_waiting() && books.tiles.is_empty());
    assert_eq!(books.groups_empty_message(), "Loading reading states…");
    wait_while(&mut books, &t, screen, |b| b.status_waiting());
    assert_eq!(shown(&books), [("Reading".into(), 1), ("Unread".into(), 34), ("Finished".into(), 1)]);

    with_cx(&t, screen, |cx| {
        books.open_group(Some("reading".into()), None, cx);
        assert_eq!(books.books.iter().map(|b| b.id.as_str()).collect::<Vec<_>>(), ["0"]);
        // Marked finished, the book moves and its emptied group goes.
        books.mark_books("Reading", &["0".into()], true, cx);
    });
    assert!(books.is_top_level());
    assert_eq!(shown(&books), [("Unread".into(), 34), ("Finished".into(), 2)]);
    // Returning to Home clears group tiles so Recent books aren't displaced by them.
    with_cx(&t, screen, |cx| books.open_home(cx));
    assert!(books.is_home() && books.tiles.is_empty() && books.tile(0).is_none());
    assert!(!books.books.is_empty());
    assert_eq!(books.grid_book(0).map(|b| b.id.as_str()), Some(books.books[0].id.as_str()));
    drop(books);
    std::fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn library_header_row_controls_spacing_and_folder_path_sheet() -> anyhow::Result<()> {
    let (store, root) = collection_fixture("library-header-row")?;
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1272, 1696);
    let mut books = browsing_books(&t, screen, Rc::new(Worker::stub()), store);
    books.scanning = false;
    with_cx(&t, screen, |cx| {
        // Multi-root top level: no Back, no New folder, single page -> full title width.
        assert!(books.is_top_level());
        assert!(!books.pager.visible());
        assert_eq!(books.path_rect.x, t.margin);
        assert_eq!(books.browse_rect.right(), screen.right() - t.margin, "Browse by at the top level too");
        assert!(books.path_rect.right() < books.browse_rect.x);
        assert!(books.path_rect.y >= t.top_bar && books.path_rect.bottom() < books.grid.rect().y);
        // Subfolder with 20 books (2 pages): Back arrow, New folder, 6 mm gap, compact pager.
        books.navigate(Some("/books/Fiction/Nested".into()), cx);
        assert!(!books.is_top_level());
        assert!(books.back.enabled && books.new_folder.enabled && books.pager.visible());
        assert!(books.back.rect().y >= t.top_bar && books.back.rect().bottom() < books.grid.rect().y);
        assert!(books.back.rect().right() <= books.path_rect.x);
        assert!(books.path_rect.right() < books.browse_rect.x, "Browse by right of the path");
        assert!(books.browse_rect.right() < books.sort_button.rect().x, "and left of Sort");
        assert_eq!(books.sort_button.rect().right(), books.new_folder.rect().x, "Sort sits left of New folder");
        assert!(books.new_folder.rect().right() < books.pager.rect().x);
        let visual_gap = books.pager.rect().x - (books.new_folder.rect().center().x + t.icon / 2);
        assert!((visual_gap - t.mm(6.0)).abs() <= 2, "6 mm gap between New folder and pager: {visual_gap}");
        assert_eq!(books.pager.rect().right(), screen.right() - t.margin);
        let multipage_title_w = books.path_rect.w;
        // Tapping the folder title/subtitle area opens the "Folder path" sheet.
        let p = books.path_rect.center();
        tap(&mut books, p, cx);
        assert_eq!(books.details().unwrap().content, "/books/Fiction/Nested");
        books.overlay = None;
        // Single-page folder hides the pager and expands the title's max width.
        books.navigate(Some("/books/Fiction".into()), cx);
        assert!(!books.pager.visible());
        assert!(books.path_rect.w > multipage_title_w, "hiding pager expands title width");
        assert_eq!(books.new_folder.rect().center().x, screen.right() - t.margin - t.icon / 2);
    });
    drop(books);
    std::fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn library_book_tiles_dimensions_outlines_and_progress_bars() -> anyhow::Result<()> {
    let (store, root) = collection_fixture("library-book-tiles")?;
    std::fs::create_dir_all(store.cover_path("x").parent().unwrap())?;
    let mut index = store.library();
    for b in index.books.iter_mut().filter(|b| b.path.starts_with("/books/Fiction/Nested")) {
        b.cover = Cover::Ready(b.id.clone());
        image::GrayImage::from_pixel(covers::WIDTH, covers::HEIGHT, image::Luma([200]))
            .save(crate::library::covers::in_shard(store.cover_path(&b.id)))?;
    }
    store.save_library(&index)?;
    let resumable =
        BookState { position: crate::document::Position("exact".into()), last_opened: 5, ..Default::default() };
    store.save_book(&index.books[0].id, &resumable)?;
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1272, 1696);
    let mut books = browsing_books(&t, screen, Rc::new(Worker::stub()), store.clone());
    books.scanning = false;
    books.navigation.folder = Some("/books/Fiction/Nested".into());
    books.refresh(&t);
    assert!(books.home_view.continue_id.is_none(), "a resumable book stays on Home only");
    assert_eq!(books.home_view.continue_rect, Rect::default());
    // Set book 0 in progress (50%), book 1 finished, book 2 unread.
    let id0 = books.books[0].id.clone();
    let id1 = books.books[1].id.clone();
    let id2 = books.books[2].id.clone();
    books.set_book_state(
        id0,
        BookState { position: crate::document::Position("p".into()), progress: 5000, ..Default::default() },
    );
    books.set_book_state(
        id1,
        BookState { position: crate::document::Position("done".into()), finished: true, ..Default::default() },
    );
    books.remove_book_state(&id2);
    let id3 = books.books[3].id.clone();
    books.set_book_state(
        id3,
        BookState {
            position: crate::document::Position("again".into()),
            progress: 5000,
            finished: true,
            rereading: true,
            ..Default::default()
        },
    );
    let cells = books.grid.cells();
    assert_eq!(cells.len(), 12);
    for (_, cell) in &cells {
        let cover = books.cover_rect(*cell, &t);
        assert_eq!(cover.x, cell.x, "book covers are left-aligned in the cell");
        assert_eq!((cover.w, cover.h), (214, 321), "Paperwhite 4 × 3 book cover dimensions");
    }
    let (mut canvas, mut text, mut icons) = renderers(1272, 1696);
    canvas.fill(PAPER);
    books.draw(&mut DrawCx::new(&mut canvas, &mut text, &mut icons, &t, &mut Vec::new()));
    let px = |x: i32, y: i32| canvas.gray_data()[y as usize * 1272 + x as usize];
    // Book 0 (in progress, 50%): 2 px INK outline + 6 px bar (left INK, right LINE).
    let c0 = books.cover_rect(cells[0].1, &t);
    assert_eq!(px(c0.x, c0.y), INK);
    assert_eq!(px(c0.x + 1, c0.y + 1), INK);
    assert_eq!(px(c0.x + 5, c0.y + 5), 200);
    assert_eq!(px(c0.x + 10, c0.bottom() + 2), INK, "in-progress filled portion");
    assert_eq!(px(c0.right() - 10, c0.bottom() + 2), crate::ui::theme::INK3, "in-progress remaining track");
    assert!(books.states.get(&books.books[0].id).is_some_and(|s| !s.finished));
    let badge = |c: Rect| {
        let size = t.mm(4.0);
        let (cx, cy) = (c.right() - t.mm(1.0) - size / 2, c.bottom() - t.mm(1.0) - size / 2);
        (cx - size / 2 + 2, cy)
    };
    let (bx, by) = badge(c0);
    assert_eq!(px(bx, by), 200, "an unfinished cover has no badge");
    // Book 1 (finished): 2 px white gap below cover outline, then 100% solid INK bar.
    let c1 = books.cover_rect(cells[1].1, &t);
    assert_eq!(px(c1.x + 10, c1.bottom()), PAPER, "2 px white gap above finished bar");
    assert_eq!(px(c1.x + 10, c1.bottom() + 1), PAPER);
    assert_eq!(px(c1.x + 10, c1.bottom() + 4), INK, "finished 100% solid bar");
    assert_eq!(px(c1.right() - 10, c1.bottom() + 4), INK);
    let (bx, by) = badge(c1);
    assert_eq!(px(bx, by), INK_FILL, "finished cover has a check badge");
    // Book 2 (unread): no bar below the cover.
    let c2 = books.cover_rect(cells[2].1, &t);
    for dy in 0..8 {
        assert_eq!(px(c2.x + 10, c2.bottom() + dy), PAPER, "unread book has no progress bar");
    }
    // Book 3 (finished, re-reading at 50%): its real bar, and the badge stays.
    let c3 = books.cover_rect(cells[3].1, &t);
    assert_eq!(px(c3.x + 10, c3.bottom() + 2), INK, "re-reading filled portion");
    assert_eq!(px(c3.right() - 10, c3.bottom() + 2), crate::ui::theme::INK3, "re-reading remaining track");
    let (bx, by) = badge(c3);
    assert_eq!(px(bx, by), INK_FILL, "a re-reading cover keeps its check badge");
    // Dotted by length: dots start below the outline's gap, and the
    // unread book (length unknown) shows its full-width track.
    books.progress = progress::Look { style: ProgressStyle::Dotted, by_length: true };
    canvas.fill(PAPER);
    books.draw(&mut DrawCx::new(&mut canvas, &mut text, &mut icons, &t, &mut Vec::new()));
    let px = |x: i32, y: i32| canvas.gray_data()[y as usize * 1272 + x as usize];
    let outline = cover_outline(&t);
    assert_eq!(px(c0.x + 1, c0.bottom() + outline - 1), PAPER, "a gap below the cover outline");
    assert_eq!(px(c0.x + 1, c0.bottom() + outline), INK, "the first read dot");
    let small = (c2.x + 4, c2.bottom() + outline + 4);
    assert_eq!(px(small.0, small.1), INK, "an unread book's track, by length");
    drop(books);
    std::fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn book_details_show_reading_stats_once_recorded() {
    use crate::reader::speed::ReadingSpeed;
    let established = ReadingSpeed { chars_per_sec: 20.0, samples: 40 };
    assert_eq!(reading_stats(&BookState::default()), None, "nothing read");
    let young = BookState { reading_speed: Some(ReadingSpeed { samples: 1, ..established }), ..Default::default() };
    assert_eq!(reading_stats(&young), None, "a speed not yet established");
    // Speed only: the pace falls back to it.
    let speed = BookState { reading_speed: Some(established), ..Default::default() };
    assert_eq!(reading_stats(&speed).as_deref(), Some("Reading stats\nReading pace: 240 words/min"));
    // Recorded time: the pace comes from timed turns, not the estimate.
    let stats = crate::stats::BookStats {
        read_secs: 6 * 3600 + 12 * 60,
        read_pages: 248,
        read_chars: 250 * 60 * 5,
        timed_secs: 3600,
        days_read: 8,
        first_read: 1_795_000_000,
        ..Default::default()
    };
    let read = BookState { stats: Some(stats.clone()), ..speed.clone() };
    let first = crate::clock::LocalDateTime::at(1_795_000_000).unwrap().date();
    let text = reading_stats(&read).unwrap();
    // The day it was recorded on, after travel to another zone.
    let recorded = crate::stats::BookStats { first_read_day: "2026-11-17".into(), ..stats };
    let travelled = reading_stats(&BookState { stats: Some(recorded), ..speed }).unwrap();
    assert!(travelled.ends_with("First read: 17 Nov 2026"), "{travelled}");
    assert_eq!(
        text,
        format!(
            "Reading stats\nTime read: 6 h 12 min\nReading pace: 250 words/min\nPages read: 248\nDays read: 8\nFirst read: {first}"
        )
    );
    let book = crate::library::selection_tests::book(0);
    let t = Theme::for_dpi(300);
    let details = Details::new(&t, Rect::new(0, 0, 1272, 1696), &book, &read);
    assert!(details.content.ends_with(&format!("\n\n{text}")), "{}", details.content);
}

#[test]
fn status_text_names_new_progress_finished_and_rereading() {
    let reading = BookState { position: crate::document::Position("p".into()), progress: 3456, ..Default::default() };
    assert_eq!(status(&BookState::default()), "New");
    assert_eq!(status(&reading), "34%");
    let finished = BookState { finished: true, ..reading };
    assert_eq!(status(&finished), "Finished", "no date for books marked before dates were kept");
    let rereading = BookState { rereading: true, ..finished.clone() };
    assert_eq!(status(&rereading), "Finished · re-reading 34%");
    let at = crate::clock::LocalDateTime::at(1_795_000_000).unwrap().date();
    assert_eq!(
        status(&BookState { status_at: 1_795_000_000, ..rereading }),
        format!("Finished · {at} · re-reading 34%")
    );
    let dnf = BookState { did_not_finish: true, finished: false, rereading: false, ..finished };
    assert_eq!(status(&dnf), "Did not finish · 34%");
    assert_eq!(status(&BookState { status_at: 1_795_000_000, ..dnf }), format!("Did not finish · {at} · 34%"));
    assert_eq!(status(&BookState { did_not_finish: true, ..Default::default() }), "Did not finish");
}

#[test]
fn finishing_and_unfinishing_books_and_folders() -> anyhow::Result<()> {
    let (store, root) = collection_fixture("mark-finished")?;
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1272, 1696);
    let mut books = browsing_books(&t, screen, Rc::new(Worker::stub()), store.clone());
    let nested = std::path::PathBuf::from("/books/Fiction/Nested");
    let ids = books.folder_book_ids(&nested);
    assert_eq!(ids.len(), 20);
    let label = |books: &Books| books.menu().unwrap().items[3].1.clone();
    with_cx(&t, screen, |cx| {
        // A partly finished folder offers "Mark all finished"; the book menu follows each book.
        books.mark_book(&ids[0], true, cx);
        assert!(store.book(&ids[0]).finished && books.is_finished(&ids[0]));
        assert!(store.book(&ids[0]).status_at > 0, "Mark finished dates the book");
        assert!(status(&store.book(&ids[0])).starts_with("Finished · "), "Details shows the date");
        assert!(crate::stats::store::read_books(&store.root()).books[&ids[0]].finished, "and the statistics");
        books.open_menu(ids[0].clone(), Point::new(200, 600), &t);
        assert_eq!(books.menu().unwrap().items[2].1, "Mark unfinished");
        books.open_menu(ids[1].clone(), Point::new(200, 600), &t);
        assert_eq!(books.menu().unwrap().items[2].1, "Mark finished");
        books.open_folder_menu(nested.clone(), Point::new(200, 600), &t);
        assert_eq!(label(&books), "Mark all finished");
        books.overlay = None;
        // Marking the folder finishes every book in it and its subfolders, and nothing else.
        books.ask_mark_folder("/books/Fiction".into(), true, cx);
        assert!(books.confirm().is_some());
        let Some(Overlay::Confirm(confirm)) = books.overlay.take() else { panic!("the confirmation is open") };
        let request = confirm.target;
        books.delete_target(request, cx);
        assert!(books.folder_book_ids("/books/Fiction".as_ref()).iter().all(|id| store.book(id).finished));
        assert!(!store.book("20").finished, "a book outside the folder is untouched");
        assert!(ids.iter().all(|id| store.book(id).status_at > 0), "Mark all finished dates every book");
        let named = crate::stats::store::read_books(&store.root());
        assert!(
            ids[1..].iter().all(|id| named.books.get(id).is_some_and(|b| !b.title.is_empty())),
            "statistics name subfolders' books"
        );
        books.open_folder_menu(nested.clone(), Point::new(200, 600), &t);
        assert_eq!(label(&books), "Mark all unfinished");
        books.overlay = None;
        // Unmarking one book turns the folder back to "Mark all finished"; positions stay.
        let before = store.book(&ids[3]).position.clone();
        store.save_book(&ids[3], &BookState { status_at: 1, rereading: true, ..store.book(&ids[3]) }).unwrap();
        books.mark_book(&ids[3], false, cx);
        let unmarked = store.book(&ids[3]);
        assert!(!unmarked.finished && !unmarked.rereading && unmarked.status_at > 1);
        assert_eq!(store.book(&ids[3]).position, before);
        books.open_folder_menu(nested.clone(), Point::new(200, 600), &t);
        assert_eq!(label(&books), "Mark all finished");
        books.overlay = None;
        books.mark_books("Nested", &ids, false, cx);
        assert!(ids.iter().all(|id| !store.book(id).finished));
    });
    drop(books);
    std::fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn noop_gestures_and_settled_home_status_do_not_redraw_but_presses_do() -> anyhow::Result<()> {
    let (store, root) = collection_fixture("noop-redraws")?;
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1272, 1696);
    let mut books = browsing_books(&t, screen, Rc::new(Worker::stub()), store.clone());
    books.home_active = true;
    books.home.complete = true;
    books.refresh(&t);
    let run = |books: &mut Books, g: Gesture| {
        let mut redraw = false;
        with_cx(&t, screen, |cx| {
            books.on_gesture(g, cx);
            redraw = *cx.needs_redraw;
        });
        redraw
    };
    // No-op touch on empty corner changes nothing visually.
    let empty = Point::new(1, 1);
    assert!(!run(&mut books, Gesture::Down(empty)));
    assert!(!run(&mut books, Gesture::Move(empty)));
    assert!(!run(&mut books, Gesture::Cancel(empty)));
    // Pressing and cancelling the Library card keeps immediate feedback.
    let card = books.home_view.library_card.center();
    assert!(run(&mut books, Gesture::Down(card)), "press on library card redraws");
    assert!(run(&mut books, Gesture::Cancel(card)), "cancel on library card redraws");
    assert!(!run(&mut books, Gesture::Cancel(card)), "second cancel is a no-op");
    // Pressing and cancelling a grid cover in Library keeps immediate feedback.
    with_cx(&t, screen, |cx| books.open_library(cx));
    let cell = books.grid.cells()[0].1.center();
    assert!(run(&mut books, Gesture::Down(cell)), "press on grid item redraws");
    assert!(run(&mut books, Gesture::Cancel(cell)), "cancel on grid item redraws");
    drop(books);
    std::fs::remove_dir_all(root)?;
    Ok(())
}

/// Saving the text-file rule in Settings rescans: the pass drops the
/// `.txt` book it hides.
#[test]
fn a_text_files_change_rescans() -> anyhow::Result<()> {
    let root = temp_root("text-files-change");
    let library = root.join("books");
    std::fs::create_dir_all(&library)?;
    std::fs::write(library.join("novel.txt"), "Once upon a time there was a bridge. ".repeat(2000))?;
    let store = Store::at(root.join("data"));
    store.save_library_folders(vec![library])?;
    let (t, screen) = (Theme::for_dpi(300), Rect::new(0, 0, 1272, 1696));
    let mut books = Books::with_store(&t, screen, Rc::new(Worker::stub()), store.clone());
    let listed = |books: &Books| books.library.current().books.iter().filter(|b| b.available).count();
    wait_while(&mut books, &t, screen, |b| b.scanning || b.working || listed(b) == 0);
    store.update_settings(|s| s.text_files = false)?;
    with_cx(&t, screen, |cx| books.apply_folder_changes(cx));
    assert!(books.scanning, "the new rule starts a pass");
    wait_while(&mut books, &t, screen, |b| b.scanning || b.working || listed(b) == 1);
    drop(books);
    std::fs::remove_dir_all(root)?;
    Ok(())
}
