use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::{Receiver as WakeRx, channel as wake_channel};
use std::time::Duration;

use super::*;
use crate::clock::LocalTime;
use crate::geom::Rect;
use crate::platform::{DeviceInfo, Waker};
use crate::screens::top_drawer::tests::FakeNet;
use crate::screens::{Action, EventCx, Screen};
use crate::ui::gesture::Gesture;
use crate::ui::theme::Theme;
use crate::ui::widget::DrawCx;

/// Non-uniform and non-square, so swapped dimensions or a lost row show.
const TOP: u8 = 0x55;
const BOTTOM: u8 = 0xaa;
const WIDTH: u32 = 600;
const HEIGHT: u32 = 800;

/// Paints the canvas in two halves, unless it keeps the canvas as-is.
struct Fill {
    gray: u8,
    kept: Rc<Cell<bool>>,
}
impl Screen for Fill {
    fn draw(&mut self, cx: &mut DrawCx) {
        if !self.kept.get() {
            let half = HEIGHT as i32 / 2;
            cx.canvas.fill_rect(Rect::new(0, 0, WIDTH as i32, half), self.gray);
            cx.canvas.fill_rect(Rect::new(0, half, WIDTH as i32, half), BOTTOM);
        }
    }
    fn on_gesture(&mut self, _: Gesture, _: &mut EventCx) -> Action {
        Action::None
    }
    fn keeps_canvas(&self) -> bool {
        self.kept.get()
    }
    fn allows_top_drawer(&self) -> bool {
        true
    }
}

struct Fixture {
    app: App,
    store: Store,
    kept: Rc<Cell<bool>>,
    /// One message per `Waker::wake`.
    woke: WakeRx<()>,
    _dir: tempfile::TempDir,
}

fn fixture(color: ColorMode) -> Fixture {
    let info = DeviceInfo { name: "test".into(), width: WIDTH, height: HEIGHT, dpi: 150, color };
    let kept = Rc::new(Cell::new(false));
    let mut app = App::new(&info, Theme::for_dpi(150), Box::new(Fill { gray: TOP, kept: kept.clone() }));
    let dir = tempfile::tempdir().unwrap();
    let store = Store::at(dir.path().to_path_buf());
    let (wake_tx, woke) = wake_channel();
    let ops = Arc::new(FakeNet::new(false, false));
    app.set_services(crate::app::Services {
        store: store.clone(),
        waker: Waker::new(move || wake_tx.send(()).unwrap()),
        net: ops.clone(),
        wifi: ops.keeper(),
    });
    app.frame();
    Fixture { app, store, kept, woke, _dir: dir }
}

/// Waits for the save, and returns the PNG it wrote.
fn saved(f: &mut Fixture) -> image::DynamicImage {
    let started = Instant::now();
    while f.app.screenshot.is_some() {
        assert!(started.elapsed() < Duration::from_secs(10), "the save finishes");
        std::thread::sleep(Duration::from_millis(5));
        f.app.on_background();
    }
    // The thread wakes after sending; wait for that wake.
    f.woke.recv_timeout(Duration::from_secs(10)).expect("the save thread wakes the loop");
    let toast = f.app.toast.as_ref().expect("the outcome is toasted").text.clone();
    let name = toast.strip_prefix("Screenshot saved: ").unwrap_or_else(|| panic!("unexpected toast {toast:?}"));
    image::open(f.store.screenshot_dir().join(name)).unwrap()
}

fn shot(width: u32, height: u32, mode: ColorMode, dark: bool, pixels: Vec<u8>) -> Shot {
    Shot { width, height, mode, dark, pixels }
}

fn plenty(_: &Path) -> std::io::Result<u64> {
    Ok(u64::MAX)
}

/// The pixel at (x, y) as one gray level, whatever the PNG's color type.
fn gray_at(png: &image::DynamicImage, x: u32, y: u32) -> u8 {
    let [r, g, b] = png.to_rgb8().get_pixel(x, y).0;
    assert!(r == g && g == b, "({x}, {y}) is gray");
    r
}

#[test]
fn the_png_is_the_canvas_at_its_size_dark_flipped_and_in_its_color_mode() {
    // (mode, dark, top, bottom)
    let cases = [
        (ColorMode::Gray8, false, TOP, BOTTOM),
        (ColorMode::Gray8, true, !TOP, !BOTTOM),
        (ColorMode::Color32, true, !TOP, !BOTTOM),
    ];
    for (mode, dark, top, bottom) in cases {
        let mut f = fixture(mode);
        f.app.canvas.set_dark(dark);
        f.app.screenshot();
        f.app.frame();
        let png = saved(&mut f);
        let case = format!("{mode:?} dark {dark}");
        assert_eq!((png.width(), png.height()), (WIDTH, HEIGHT), "{case}");
        assert_eq!(png.color().has_color(), mode == ColorMode::Color32, "{case}");
        for x in [0, WIDTH - 1] {
            assert_eq!(gray_at(&png, x, 0), top, "{case}: top at {x}");
            assert_eq!(gray_at(&png, x, HEIGHT / 2 - 1), top, "{case}: top at {x}");
            assert_eq!(gray_at(&png, x, HEIGHT / 2), bottom, "{case}: bottom at {x}");
            assert_eq!(gray_at(&png, x, HEIGHT - 1), bottom, "{case}: bottom at {x}");
        }
    }
}

#[test]
fn an_overlay_over_the_screen_is_in_the_saved_frame() {
    let mut f = fixture(ColorMode::Gray8);
    f.app.on_usb(true);
    f.app.screenshot();
    f.app.frame();
    let png = saved(&mut f);
    let bare = |y: u32| if y < HEIGHT / 2 { TOP } else { BOTTOM };
    assert!(png.to_luma8().enumerate_pixels().any(|(_, y, p)| p.0[0] != bare(y)), "the USB prompt is in the PNG");
}

#[test]
fn the_kept_canvas_saves_its_pixels_not_a_blank_page() {
    let mut f = fixture(ColorMode::Gray8);
    f.kept.set(true);
    let before = f.app.canvas.raw().to_vec();
    assert!(before.contains(&TOP) && before.contains(&BOTTOM), "the screen drew before it was kept");
    f.app.screenshot();
    assert!(f.app.frame().is_empty(), "a kept canvas is neither drawn nor diffed");
    assert_eq!(f.app.canvas.raw(), before, "and stays on the screen");
    let png = saved(&mut f);
    assert_eq!(png.as_luma8().unwrap().as_raw(), &before);
}

#[test]
fn sleep_drops_a_request_whose_frame_never_drew() {
    let mut f = fixture(ColorMode::Gray8);
    f.app.screenshot();
    f.app.asleep = true;
    assert!(f.app.frame().is_empty(), "nothing draws while asleep");
    assert!(f.app.screenshot_pending, "the request is still waiting for a frame");
    f.app.on_sleep();
    assert!(!f.app.screenshot_pending, "so the frame after waking isn't saved instead");

    f.app.asleep = true;
    f.app.screenshot();
    assert!(!f.app.screenshot_pending, "and a request made while asleep isn't kept for it either");
}

#[test]
fn a_request_while_saving_is_refused() {
    let mut f = fixture(ColorMode::Gray8);
    let (_tx, rx) = std::sync::mpsc::channel();
    assert!(!f.app.busy(), "nothing else makes this fixture busy");
    f.app.screenshot = Some(Saving(rx));
    assert!(f.app.busy(), "so a running save is what busy() reports");
    f.app.screenshot();
    assert!(!f.app.screenshot_pending);
    assert_eq!(f.app.toast.as_ref().unwrap().text, "Still saving the last screenshot");
}

#[test]
fn a_frozen_store_or_too_little_space_refuses_without_writing() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::at(dir.path().to_path_buf());
    let pixels = || shot(2, 1, ColorMode::Gray8, false, vec![0, 255]);
    // A `.png.tmp` leftover and an unrelated `.tmp` file.
    let shots = store.screenshot_dir();
    std::fs::create_dir_all(&shots).unwrap();
    let (leftover, theirs) = (shots.join("a.png.tmp"), shots.join("notes.tmp"));
    std::fs::write(&leftover, b"").unwrap();
    std::fs::write(&theirs, b"").unwrap();
    let listed = || std::fs::read_dir(&shots).unwrap().count();

    let none = |_: &Path| Ok(space_margin() - 1);
    assert!(matches!(save(pixels(), &store, &none, None, 1), Err(Failure::NoSpace)));
    assert_eq!(listed(), 2);

    // Exactly the margin succeeds; only `.png.tmp` is swept.
    let exact = |_: &Path| Ok(space_margin());
    save(pixels(), &store, &exact, None, 1).unwrap();
    assert!(!leftover.exists() && theirs.exists());

    // Frozen: nothing changes, sweep included.
    std::fs::write(&leftover, b"").unwrap();
    store.freeze();
    assert!(matches!(save(pixels(), &store, &plenty, None, 2), Err(Failure::Frozen)));
    assert!(leftover.exists());
    assert_eq!(listed(), 3);
}

#[test]
fn every_outcome_is_toasted_and_redrawn() {
    let (dead_tx, dead_rx) = std::sync::mpsc::channel::<Result<String, Failure>>();
    drop(dead_tx);
    let cases = [
        (Ok("a.png".to_owned()), "Screenshot saved: a.png"),
        (Err(Failure::NoSpace), "Not enough space for a screenshot"),
        (Err(Failure::Frozen), "Can’t save while Verso restarts"),
        (Err(anyhow::anyhow!("disk on fire").into()), "Couldn’t save the screenshot"),
    ];
    let mut f = fixture(ColorMode::Gray8);
    let mut run = |saving: Saving, want: &str| {
        f.app.screenshot = Some(saving);
        f.app.needs_redraw = false;
        f.app.toast = None;
        f.app.finish_screenshot();
        assert!(f.app.screenshot.is_none(), "{want}");
        assert_eq!(f.app.toast.as_ref().unwrap().text, want);
        assert!(f.app.needs_redraw, "{want}: the toast gets drawn");
    };
    for (result, want) in cases {
        let (tx, rx) = std::sync::mpsc::channel();
        tx.send(result).unwrap();
        run(Saving(rx), want);
    }
    run(Saving(dead_rx), "Couldn’t save the screenshot");
}

#[test]
fn names_come_from_local_time_with_a_suffix_on_a_clash_and_a_fallback_without() {
    let dir = tempfile::tempdir().unwrap();
    let at = LocalDateTime { year: 2026, month: 12, day: 8, time: LocalTime { hour: 14, minute: 3 }, second: 21 };
    assert_eq!(free_name(dir.path(), Some(at), 7), "2026-12-08 14-03-21.png");
    std::fs::write(dir.path().join("2026-12-08 14-03-21.png"), b"").unwrap();
    assert_eq!(free_name(dir.path(), Some(at), 7), "2026-12-08 14-03-21 (2).png");
    std::fs::write(dir.path().join("2026-12-08 14-03-21 (2).png"), b"").unwrap();
    assert_eq!(free_name(dir.path(), Some(at), 7), "2026-12-08 14-03-21 (3).png");
    assert_eq!(free_name(dir.path(), None, 1_765_000_000), "screenshot-1765000000.png");
}

/// Whether any pixel differs from the fixture's two plain halves.
fn has_overlay(png: &image::DynamicImage) -> bool {
    let bare = |y: u32| if y < HEIGHT / 2 { TOP } else { BOTTOM };
    png.to_luma8().enumerate_pixels().any(|(_, y, p)| p.0[0] != bare(y))
}

/// Opens the drawer and returns the Screenshot tile's centre. The tile is
/// opt-in, so insert it first.
fn screenshot_tile(f: &mut Fixture) -> crate::geom::Point {
    let kind = crate::screens::top_drawer::Tile::Screenshot;
    f.store.update_settings(|s| s.drawer_tiles.insert(s.drawer_tiles.len() - 1, kind)).unwrap();
    f.app.open_drawer();
    let drawer = f.app.drawer.as_ref().expect("the drawer opens");
    let i = drawer.tile_kinds().iter().position(|&k| k == crate::screens::top_drawer::Tile::Screenshot).unwrap();
    drawer.layout().tiles[i].center()
}

fn tap_at(f: &mut Fixture, p: crate::geom::Point) {
    f.app.on_gesture(Gesture::Down(p));
    f.app.on_gesture(Gesture::Tap(p));
}

/// Taps the tile, runs `then` during the countdown, fires the timer and
/// returns the saved PNG.
fn tapped_then(f: &mut Fixture, then: impl FnOnce(&mut Fixture)) -> image::DynamicImage {
    let p = screenshot_tile(f);
    tap_at(f, p);
    f.app.frame();
    let due = f.app.screenshot_due.expect("armed");
    assert!(f.app.canvas.raw().iter().any(|&p| p != TOP && p != BOTTOM), "the countdown toast is on the canvas");
    then(f);
    f.app.on_tick(due);
    f.app.frame();
    saved(f)
}

#[test]
fn a_tap_saves_the_screen_without_the_drawer_or_the_countdown_toast() {
    let mut f = fixture(ColorMode::Gray8);
    let png = tapped_then(&mut f, |_| {});
    assert!(!has_overlay(&png), "neither the drawer nor the toast is in the PNG");
}

#[test]
fn an_overlay_that_refuses_the_drawer_is_in_a_delayed_shot() {
    let mut f = fixture(ColorMode::Gray8);
    let png = tapped_then(&mut f, |f| {
        f.app.on_usb(true);
    });
    assert!(has_overlay(&png), "the USB prompt is in the PNG");
}

#[test]
fn reopening_the_drawer_during_the_countdown_saves_it() {
    let mut f = fixture(ColorMode::Gray8);
    let png = tapped_then(&mut f, |f| {
        f.app.open_drawer();
        assert!(f.app.drawer.is_some());
    });
    assert!(has_overlay(&png), "the drawer is in the PNG");
}
