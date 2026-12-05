//! Redraw scheduling and refresh modes: full and fast updates, debt,
//! toasts, stack changes and the dark refresh.

use super::*;

#[test]
fn full_updates_keep_flash_strength_and_do_not_swallow_stronger_local_updates() {
    let mut app = book_app(false);
    let bounds = app.canvas.bounds();
    app.refresh_all(RefreshMode::Page);
    app.forced.push(Update { rect: bounds, mode: RefreshMode::Full });
    app.forced.push(Update { rect: Rect::new(0, 0, 16, 16), mode: RefreshMode::Ui });
    assert_eq!(app.frame(), vec![Update { rect: bounds, mode: RefreshMode::Full }]);
    assert!(app.diff.is_baseline_deferred());
    app.refresh_all(RefreshMode::Page);
    let local = Update { rect: Rect::new(0, 0, 16, 16), mode: RefreshMode::Full };
    app.forced.push(local);
    assert_eq!(app.frame(), vec![Update { rect: bounds, mode: RefreshMode::Page }, local]);
    assert!(!app.diff.is_baseline_deferred());
    assert!(!app.diff.changed(&app.canvas).any());
}

#[test]
fn back_to_back_full_screen_frames_defer_baseline_until_partial_frame() {
    struct PageScreen {
        bg: Rc<Cell<u8>>,
        dot: Rc<Cell<bool>>,
        kept: Rc<Cell<bool>>,
    }
    impl Screen for PageScreen {
        fn fills_canvas(&self) -> bool {
            true
        }
        fn keeps_canvas(&self) -> bool {
            self.kept.get()
        }
        fn draw(&mut self, cx: &mut DrawCx) {
            // Like a book opening: drawing leaves the kept canvas.
            if self.kept.get() {
                return;
            }
            cx.canvas.fill(self.bg.get());
            if self.dot.get() {
                cx.fill(Rect::new(20, 20, 4, 4), 0);
            }
        }
        fn on_gesture(&mut self, _: Gesture, _: &mut EventCx) -> Action {
            Action::None
        }
    }
    let bg = Rc::new(Cell::new(240u8));
    let dot = Rc::new(Cell::new(false));
    let kept = Rc::new(Cell::new(false));
    let info =
        DeviceInfo { name: "test".into(), width: 600, height: 800, dpi: 150, color: crate::gfx::ColorMode::Gray8 };
    let screen = PageScreen { bg: bg.clone(), dot: dot.clone(), kept: kept.clone() };
    let mut app = App::new(&info, Theme::for_dpi(150), Box::new(screen));
    let initial_copies = app.diff.full_copies();
    // Multiple full-screen Page/Full frames copy `prev` 0 times.
    for (value, mode) in [(220, RefreshMode::Page), (200, RefreshMode::Page), (180, RefreshMode::Full)] {
        bg.set(value);
        app.refresh_all(mode);
        assert_eq!(app.frame(), vec![Update { rect: app.canvas.bounds(), mode }]);
        assert!(app.diff.is_baseline_deferred());
    }
    assert_eq!(app.diff.full_copies(), initial_copies, "back-to-back full frames never copy prev");
    // A screen keeping the canvas (a book opening) is neither drawn nor diffed.
    kept.set(true);
    bg.set(0);
    app.needs_redraw = true;
    assert!(app.frame().is_empty());
    let cleanup = Update { rect: Rect::new(0, 0, 16, 16), mode: RefreshMode::Ui };
    app.forced.push(cleanup);
    app.needs_redraw = true;
    assert_eq!(app.frame(), vec![cleanup], "forced refreshes still go out");
    assert_eq!((app.canvas.raw()[0], app.diff.full_copies()), (180, initial_copies));
    kept.set(false);
    bg.set(180);
    // A partial frame right after syncs once and diffs accurately against bg = 180.
    dot.set(true);
    app.needs_redraw = true;
    assert_eq!(app.frame(), vec![Update { rect: Rect::new(16, 16, 16, 16), mode: RefreshMode::Ui }]);
    assert!(!app.diff.is_baseline_deferred());
    assert_eq!(app.diff.full_copies(), initial_copies + 1);
    // Removing the dot diffs accurately back to bg = 180.
    dot.set(false);
    app.needs_redraw = true;
    assert_eq!(app.frame(), vec![Update { rect: Rect::new(16, 16, 16, 16), mode: RefreshMode::Ui }]);
    assert_eq!(app.diff.full_copies(), initial_copies + 1);
    // A toast drawn over a kept canvas doesn't stay once it's gone, nor
    // does the sleep screen after waking.
    kept.set(true);
    let px = |app: &App, p: Point| app.canvas.raw()[(p.y * app.canvas.width() as i32 + p.x) as usize];
    app.with_screen(|_, cx| {
        cx.toast("Saved", None);
        Action::None
    });
    assert!(!app.frame().is_empty());
    let toast = app.toast_rect.center();
    assert_ne!(px(&app, toast), 180);
    app.toast = None;
    app.needs_redraw = true;
    assert!(!app.frame().is_empty());
    assert_eq!(px(&app, toast), PAPER);
    app.canvas.fill(180);
    app.on_sleep();
    app.draw_sleep_screen();
    app.on_wake();
    let center = app.canvas.bounds().center();
    assert_eq!(app.frame(), vec![Update { rect: app.canvas.bounds(), mode: RefreshMode::Full }]);
    assert!((0..app.canvas.width() as i32).all(|x| px(&app, Point::new(x, center.y)) == PAPER));
}

#[test]
fn non_visual_on_tick_does_not_schedule_a_redraw() {
    let ticks = Rc::new(Cell::new(0));
    let info =
        DeviceInfo { name: "test".into(), width: 600, height: 800, dpi: 150, color: crate::gfx::ColorMode::Gray8 };
    let screen = TimedScreen { ticks: ticks.clone(), backgrounds: Rc::new(Cell::new(0)), due: Instant::now() };
    let mut app = App::new(&info, Theme::for_dpi(150), Box::new(screen));
    app.frame();
    assert!(!app.needs_redraw);
    app.on_tick(Instant::now());
    assert_eq!(ticks.get(), 1);
    assert!(!app.needs_redraw, "non-visual tick must not redraw");
    assert!(app.frame().is_empty());
}

#[test]
fn partial_full_refresh_drops_inner_fast_debt_and_orders_outer_cleanup_first() {
    let mut app = book_app(false);
    app.frame();
    let grid = Rect::new(20, 30, 200, 150);
    let inner = Rect::new(40, 50, 32, 32);
    let outer = Rect::new(20, 220, 48, 32);
    app.fast_debt.push(inner);
    app.fast_debt.push(outer);
    app.forced.push(Update { rect: grid, mode: RefreshMode::Full });
    app.needs_redraw = true;
    let updates = app.frame();
    assert_eq!(
        updates,
        vec![Update { rect: outer, mode: RefreshMode::Ui }, Update { rect: grid, mode: RefreshMode::Full }]
    );
    assert!(!app.diff.changed(&app.canvas).any());
}

#[test]
fn unchanged_gestures_and_background_wakeups_do_not_draw() {
    let mut app = book_app(false);
    app.frame();
    let p = crate::geom::Point::new(500, 400);
    for g in [Gesture::Down(p), Gesture::Move(p), Gesture::Cancel(p), Gesture::Tap(p)] {
        app.on_gesture(g);
        assert!(!app.needs_redraw);
        assert!(app.frame().is_empty());
    }
    app.on_background();
    assert!(!app.needs_redraw);
    app.with_screen(|_, cx| {
        cx.redraw();
        Action::None
    });
    assert!(app.needs_redraw);
    app.frame();
    app.with_screen(|_, cx| {
        cx.refresh(Rect::new(0, 0, 20, 20), RefreshMode::Ui);
        Action::None
    });
    assert_eq!(app.frame(), vec![Update { rect: Rect::new(0, 0, 20, 20), mode: RefreshMode::Ui }]);
}
#[test]
fn touch_release_cleans_fast_debt_without_a_screen_change() {
    let mut app = book_app(false);
    app.frame();
    let p = crate::geom::Point::new(300, 400);
    let rect = Rect::new(0, 0, 20, 20);
    app.on_gesture(Gesture::Down(p));
    app.fast_debt.push(rect);
    app.on_gesture(Gesture::Move(p));
    assert!(app.frame().is_empty());
    app.on_gesture(Gesture::End(p));
    assert_eq!(app.frame(), vec![Update { rect, mode: RefreshMode::Ui }]);
    assert!(app.fast_debt.is_empty());
}
#[test]
fn toasts_invalidate_on_show_dismiss_and_expiry() {
    let mut app = book_app(false);
    app.frame();
    let show = |app: &mut App| {
        app.with_screen(|_, cx| {
            cx.toast("Saved", None);
            Action::None
        });
        assert!(!app.frame().is_empty());
    };
    show(&mut app);
    let p = app.toast_rect.center();
    app.on_gesture(Gesture::Down(p));
    assert!(!app.needs_redraw);
    app.on_gesture(Gesture::Tap(p));
    assert!(app.toast.is_none());
    assert!(!app.frame().is_empty());
    show(&mut app);
    app.on_tick(app.toast.as_ref().unwrap().until);
    assert!(app.toast.is_none());
    assert!(!app.frame().is_empty());
}
#[test]
fn stack_changes_invalidate_without_a_screen_request() {
    let mut app = book_app(false);
    app.frame();
    app.with_screen(|_, _| {
        Action::Push(Box::new(TimedScreen {
            ticks: Rc::new(Cell::new(0)),
            backgrounds: Rc::new(Cell::new(0)),
            due: Instant::now() + Duration::from_secs(60),
        }))
    });
    assert!(app.needs_redraw);
    assert!(!app.frame().is_empty());
    app.with_screen(|_, _| Action::Pop);
    assert!(app.needs_redraw);
    assert!(!app.frame().is_empty());
}

#[test]
fn dark_refresh_action_queues_platform_update_and_flashes_only_when_dark() {
    struct VariantScreen(DarkRefresh);
    impl Screen for VariantScreen {
        fn draw(&mut self, _: &mut DrawCx) {}
        fn on_gesture(&mut self, g: Gesture, _: &mut EventCx) -> Action {
            if matches!(g, Gesture::Tap(_)) { Action::DarkRefresh(self.0) } else { Action::None }
        }
    }
    let info =
        DeviceInfo { name: "test".into(), width: 600, height: 800, dpi: 150, color: crate::gfx::ColorMode::Gray8 };
    let full = DarkRefresh { full_updates: true, ..DarkRefresh::default() };
    let mut app = App::new(&info, Theme::for_dpi(150), Box::new(VariantScreen(full)));
    app.frame();

    tap(&mut app, Point::new(100, 100));
    assert_eq!(app.dark_refresh_request(), Some(full));
    assert_eq!(app.dark_refresh_request(), None);
    assert!(app.frame().is_empty(), "light mode does not flash when switching dark refresh settings");

    app.set_dark(true);
    let driver = DarkRefresh { pictures: crate::platform::DarkPictures::Full, ..full };
    app.stack[0] = Box::new(VariantScreen(driver));
    tap(&mut app, Point::new(100, 100));
    assert_eq!(app.dark_refresh_request(), Some(driver));
    assert_eq!(app.frame(), vec![Update { rect: Rect::new(0, 0, 600, 800), mode: RefreshMode::Full }]);
}
