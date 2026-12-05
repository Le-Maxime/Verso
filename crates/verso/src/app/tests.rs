//! Shared helpers for the app tests: book screens, `book_app`, `tap` and
//! `TimedScreen`; `app/drawer.rs` also uses them. The tests are in `tests/`.

use super::drawer::tests::drawer_app;
pub(super) use super::*;
use crate::geom::Point;
use std::{cell::Cell, rc::Rc};

mod exit_usb;
mod refreshes;
mod relayouts;
mod sleep_wake;

struct BookScreen {
    touches: Rc<Cell<usize>>,
    backgrounds: Rc<Cell<usize>>,
    saves: Rc<Cell<usize>>,
    cover: bool,
}
impl Screen for BookScreen {
    fn draw(&mut self, cx: &mut DrawCx) {
        cx.canvas.fill(51);
    }
    fn on_gesture(&mut self, g: Gesture, _: &mut EventCx) -> Action {
        if matches!(g, Gesture::Tap(_)) {
            self.touches.set(self.touches.get() + 1);
        }
        Action::None
    }
    fn on_background(&mut self, _: &mut EventCx) {
        self.backgrounds.set(self.backgrounds.get() + 1);
    }
    fn after_present(&mut self) {
        self.saves.set(self.saves.get() + 1);
    }
    fn sleep_art(&mut self, width: u32, height: u32) -> Option<SleepArt> {
        self.cover.then(|| {
            SleepArt::Cover(crate::library::covers::CoverImage::Gray(image::GrayImage::from_pixel(
                width,
                height,
                image::Luma([119]),
            )))
        })
    }
}
fn book_app(cover: bool) -> App {
    let info =
        DeviceInfo { name: "test".into(), width: 600, height: 800, dpi: 150, color: crate::gfx::ColorMode::Gray8 };
    App::new(
        &info,
        Theme::for_dpi(150),
        Box::new(BookScreen {
            touches: Rc::new(Cell::new(0)),
            backgrounds: Rc::new(Cell::new(0)),
            saves: Rc::new(Cell::new(0)),
            cover,
        }),
    )
}
pub(super) fn tap(app: &mut App, p: crate::geom::Point) {
    app.on_gesture(Gesture::Down(p));
    app.on_gesture(Gesture::Tap(p));
}

struct TimedScreen {
    ticks: Rc<Cell<usize>>,
    backgrounds: Rc<Cell<usize>>,
    due: Instant,
}
impl Screen for TimedScreen {
    fn draw(&mut self, _: &mut DrawCx) {}
    fn on_gesture(&mut self, _: Gesture, _: &mut EventCx) -> Action {
        Action::None
    }
    fn deadline(&self) -> Option<Instant> {
        Some(self.due)
    }
    fn on_tick(&mut self, _: &mut EventCx) -> Action {
        self.ticks.set(self.ticks.get() + 1);
        Action::None
    }
    fn on_background(&mut self, cx: &mut EventCx) {
        self.backgrounds.set(self.backgrounds.get() + 1);
        cx.refresh(cx.screen, RefreshMode::Full);
    }
}
