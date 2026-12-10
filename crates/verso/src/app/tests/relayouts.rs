//! Relayouts on rotation, font and color changes, failed saves, and idle
//! layout steps.

use super::*;

#[test]
fn turning_the_screen_saves_and_rebuilds_the_screens_at_the_new_size() {
    struct Turns(Rc<Cell<usize>>);
    impl Screen for Turns {
        fn draw(&mut self, _: &mut DrawCx) {}
        fn on_gesture(&mut self, g: Gesture, _: &mut EventCx) -> Action {
            if matches!(g, Gesture::Tap(_)) { Action::Orientation(Orientation::Landscape) } else { Action::None }
        }
        fn on_quit(&mut self) -> anyhow::Result<()> {
            self.0.set(self.0.get() + 1);
            Ok(())
        }
    }
    let saves = Rc::new(Cell::new(0));
    let info =
        DeviceInfo { name: "test".into(), width: 600, height: 800, dpi: 150, color: crate::gfx::ColorMode::Gray8 };
    let mut app = App::new(&info, Theme::for_dpi(150), Box::new(Turns(saves.clone())));
    app.frame();
    tap(&mut app, crate::geom::Point::new(300, 400));
    assert_eq!(app.prepare_orientation(), Some((Orientation::Landscape, RelayoutState::default())));
    assert!(app.prepare_orientation().is_none());
    assert_eq!(saves.get(), 1, "positions are saved before the screens are rebuilt");
    let turned = DeviceInfo { width: 800, height: 600, ..info };
    app.relayout(&turned, Orientation::Landscape, |_, rect| {
        assert_eq!(rect, Rect::new(0, 0, 800, 600));
        vec![Box::new(Turns(saves.clone())), Box::new(Turns(saves.clone()))]
    });
    assert_eq!(app.stack.len(), 2);
    assert_eq!(app.canvas.bounds(), Rect::new(0, 0, 800, 600));
    assert_eq!(app.frame(), vec![Update { rect: Rect::new(0, 0, 800, 600), mode: RefreshMode::Full }]);
}

#[test]
fn an_interface_font_change_saves_and_rebuilds_the_screens_at_the_same_size() {
    struct Picks(Rc<Cell<usize>>);
    impl Screen for Picks {
        fn draw(&mut self, _: &mut DrawCx) {}
        fn on_gesture(&mut self, g: Gesture, _: &mut EventCx) -> Action {
            if matches!(g, Gesture::Tap(_)) { Action::UiFont(None) } else { Action::None }
        }
        fn on_quit(&mut self) -> anyhow::Result<()> {
            self.0.set(self.0.get() + 1);
            Ok(())
        }
    }
    let saves = Rc::new(Cell::new(0));
    let info =
        DeviceInfo { name: "test".into(), width: 600, height: 800, dpi: 150, color: crate::gfx::ColorMode::Gray8 };
    let mut app = App::new(&info, Theme::for_dpi(150), Box::new(Picks(saves.clone())));
    app.frame();
    tap(&mut app, crate::geom::Point::new(300, 400));
    assert_eq!(app.prepare_orientation(), None, "the screen doesn't turn");
    assert_eq!(app.prepare_rebuild(), Some(RelayoutState::default()));
    assert!(app.prepare_rebuild().is_none());
    assert_eq!(saves.get(), 1, "positions are saved before the screens are rebuilt");
    app.rebuild(|_, rect, kept| {
        assert_eq!(rect, Rect::new(0, 0, 600, 800));
        assert!(kept.is_none(), "no book open");
        vec![Box::new(Picks(saves.clone()))]
    });
    assert_eq!(app.frame(), vec![Update { rect: Rect::new(0, 0, 600, 800), mode: RefreshMode::Full }]);
}

#[test]
fn a_language_change_rebuilds_once_after_the_exit_prompt_and_drops_the_old_toast() {
    struct Still;
    impl Screen for Still {
        fn draw(&mut self, _: &mut DrawCx) {}
        fn on_gesture(&mut self, _: Gesture, _: &mut EventCx) -> Action {
            Action::None
        }
    }
    let info =
        DeviceInfo { name: "test".into(), width: 600, height: 800, dpi: 150, color: crate::gfx::ColorMode::Gray8 };
    let mut app = App::new(&info, Theme::for_dpi(150), Box::new(Still));
    let dir = tempfile::tempdir().unwrap();
    let store = crate::store::Store::at(dir.path().to_path_buf());
    let net = std::sync::Arc::new(crate::screens::top_drawer::tests::FakeNet::new(false, false));
    let waker = crate::platform::Waker::new(|| {});
    app.set_services(Services { store: store.clone(), waker, net: net.clone(), wifi: net.keeper() });
    let (english, russian) = (crate::i18n::L10n::english(), crate::i18n::locale("ru"));
    assert_eq!(app.l10n, english);
    app.frame();
    // Saved again unchanged, or switched back before the rebuild: no rebuild.
    app.apply(Action::Language);
    assert!(app.prepare_rebuild().is_none());
    store.update_settings(|s| s.language = "ru".into()).unwrap();
    app.apply(Action::Language);
    app.show_exit_prompt(false);
    assert!(app.prepare_rebuild().is_none(), "the exit prompt isn't rebuilt: wait for it");
    assert_eq!(app.l10n, english);
    app.exit_prompt = None;
    app.toast = Some(Toast::new("Saved", None, Instant::now()));
    assert_eq!(app.prepare_rebuild(), Some(RelayoutState::default()));
    assert_eq!(app.l10n, russian, "the screens about to be built and the app agree");
    assert!(app.toast.is_none(), "a toast in the old language goes");
    assert!(app.prepare_rebuild().is_none(), "one rebuild");
}

#[test]
fn a_color_device_draws_on_a_color_canvas_through_relayout() {
    struct Square;
    impl Screen for Square {
        fn draw(&mut self, cx: &mut DrawCx) {
            cx.canvas.fill_rect(Rect::new(0, 0, 40, 40), 0);
        }
        fn on_gesture(&mut self, _: Gesture, _: &mut EventCx) -> Action {
            Action::None
        }
    }
    use crate::gfx::ColorMode::Color32;
    let info = DeviceInfo { name: "test".into(), width: 600, height: 800, dpi: 150, color: Color32 };
    let mut app = App::new(&info, Theme::for_dpi(150), Box::new(Square));
    app.set_dark(true);
    assert_eq!(app.canvas.mode(), Color32);
    assert!(app.canvas.is_dark());
    assert!(!app.frame().is_empty());
    assert_eq!(app.canvas.raw()[..4], [0, 0, 0, 255]);
    app.relayout(&DeviceInfo { width: 800, height: 600, ..info }, Orientation::Landscape, |_, _| {
        vec![Box::new(Square)]
    });
    assert_eq!((app.canvas.mode(), app.canvas.raw().len()), (Color32, 800 * 600 * 4));
    assert!(app.canvas.is_dark(), "dark polarity carries across relayout");
    assert_eq!(app.frame(), vec![Update { rect: Rect::new(0, 0, 800, 600), mode: RefreshMode::Full }]);
}

#[test]
fn failed_relayout_save_keeps_orientation_pending_until_retry_succeeds() {
    struct FailsOnce(bool);
    impl Screen for FailsOnce {
        fn draw(&mut self, _: &mut DrawCx) {}
        fn on_gesture(&mut self, _: Gesture, _: &mut EventCx) -> Action {
            Action::None
        }
        fn on_quit(&mut self) -> anyhow::Result<()> {
            anyhow::ensure!(std::mem::replace(&mut self.0, true), "Couldn't save your place");
            Ok(())
        }
    }
    let info =
        DeviceInfo { name: "test".into(), width: 600, height: 800, dpi: 150, color: crate::gfx::ColorMode::Gray8 };
    let mut app = App::new(&info, Theme::for_dpi(150), Box::new(FailsOnce(false)));
    app.orientation_request = Some(Orientation::Landscape);
    app.frame();

    assert!(app.prepare_orientation().is_none());
    assert_eq!(app.orientation_request, Some(Orientation::Landscape));
    assert_eq!(app.orientation, Orientation::Portrait);
    assert_eq!(app.canvas.bounds(), Rect::new(0, 0, 600, 800));
    assert!(app.toast.is_some());
    assert!(!app.frame().is_empty(), "the save error must be visible");
    assert!(app.prepare_orientation().is_none(), "no retry until the next touch ends");
    app.on_gesture(Gesture::Cancel(crate::geom::Point::default()));
    assert_eq!(app.prepare_orientation().map(|(o, _)| o), Some(Orientation::Landscape));
    assert!(app.prepare_orientation().is_none(), "a successful preparation consumes the request once");
}
#[test]
fn idle_layout_runs_one_step_per_turn_and_redraws_only_visible_progress() {
    struct LayoutScreen {
        remaining: Rc<Cell<usize>>,
    }
    impl Screen for LayoutScreen {
        fn draw(&mut self, cx: &mut DrawCx) {
            cx.fill(Rect::new(0, 0, 20, 20), crate::ui::theme::INK);
        }
        fn on_gesture(&mut self, _: Gesture, _: &mut EventCx) -> Action {
            Action::None
        }
        fn has_idle_work(&self) -> bool {
            self.remaining.get() > 0
        }
        fn on_idle(&mut self, _: &mut TextRenderer) -> bool {
            self.remaining.set(self.remaining.get() - 1);
            self.remaining.get() == 0
        }
    }
    let remaining = Rc::new(Cell::new(3));
    let info =
        DeviceInfo { name: "test".into(), width: 600, height: 800, dpi: 150, color: crate::gfx::ColorMode::Gray8 };
    let mut app = App::new(&info, Theme::for_dpi(150), Box::new(LayoutScreen { remaining: remaining.clone() }));
    assert!(!app.frame().is_empty());
    assert_eq!(remaining.get(), 3, "present the initial frame before more layout");
    assert!(app.deadline().is_some());
    app.on_tick(Instant::now());
    assert_eq!(remaining.get(), 2);
    assert!(app.frame().is_empty(), "cache-only progress needs no drawing");
    app.needs_redraw = true;
    app.on_tick(Instant::now());
    assert_eq!(remaining.get(), 2, "a pending redraw (e.g. a page turn) is drawn before more layout");
    app.frame();
    assert!(!app.needs_redraw);
    app.on_sleep();
    assert!(app.deadline().is_none());
    app.on_tick(Instant::now());
    assert_eq!(remaining.get(), 2);
    app.on_wake();
    app.frame();
    app.on_tick(Instant::now());
    assert_eq!(remaining.get(), 1);
    app.frame();
    app.on_tick(Instant::now());
    assert_eq!(remaining.get(), 0);
    assert!(app.needs_redraw, "completion changes the page counter");
    // Wake's separate delayed repaint may still have a deadline.
    app.on_tick(Instant::now() + Duration::from_secs(2));
    assert!(app.deadline().is_none(), "finished layout stops waking the event loop");
}
