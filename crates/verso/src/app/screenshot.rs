//! Screenshots taken in the app (`App::screenshot`): a copy of the canvas
//! saved as a PNG in the data folder's `screenshots/`.
//!
//! The UI thread only copies the pixels, on the frame that draws the
//! request; a one-shot `verso-screenshot` thread does the rest, and
//! `finish_screenshot` toasts the outcome from `on_background`.

use std::path::Path;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

use anyhow::Context;
use image::{GrayImage, RgbImage};

use super::App;
use crate::clock::LocalDateTime;
use crate::gfx::{Canvas, ColorMode};
use crate::library::covers::{CoverImage, encode_png};
use crate::store::{Store, atomic_bytes};
use crate::ui::widgets::Toast;
use crate::update::download::{FreeSpace, free_space, space_margin};

/// The canvas as one frame left it: its bytes as stored, light pixels
/// first (`dark` says whether the writer flips them).
pub(super) struct Shot {
    width: u32,
    height: u32,
    mode: ColorMode,
    dark: bool,
    pixels: Vec<u8>,
}

impl Shot {
    pub(super) fn of(canvas: &Canvas) -> Self {
        Self {
            width: canvas.width(),
            height: canvas.height(),
            mode: canvas.mode(),
            dark: canvas.is_dark(),
            pixels: canvas.raw().to_vec(),
        }
    }
}

/// Why nothing was saved.
#[derive(Debug)]
pub(super) enum Failure {
    NoSpace,
    /// `Store::freeze`: the data folder takes no more writes.
    Frozen,
    Other(anyhow::Error),
}

impl From<anyhow::Error> for Failure {
    fn from(e: anyhow::Error) -> Self {
        Self::Other(e)
    }
}

/// A save running on its own thread: the file's name, or why not.
pub(super) struct Saving(Receiver<Result<String, Failure>>);

impl Saving {
    fn finished(&self) -> Option<Result<String, Failure>> {
        match self.0.try_recv() {
            Ok(result) => Some(result),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err(anyhow::anyhow!("the screenshot thread ended").into())),
        }
    }
}

/// Saves `shot` in `store`'s screenshot folder and returns the file's name.
/// The dark flip (the page is drawn light, the writer flips it), RGB, the
/// free-space check, the name, the encode and the write, in that order.
fn save(shot: Shot, store: &Store, free: &FreeSpace, now: Option<LocalDateTime>, unix: u64) -> Result<String, Failure> {
    let Shot { width, height, mode, dark, pixels } = shot;
    let pixels = if dark {
        let mut flipped = vec![0; pixels.len()];
        crate::gfx::copy_inverted(&mut flipped, &pixels);
        flipped
    } else {
        pixels
    };
    let image = match mode {
        ColorMode::Gray8 => GrayImage::from_raw(width, height, pixels).map(CoverImage::Gray),
        ColorMode::Color32 => {
            let rgb = pixels.as_chunks::<4>().0.iter().flat_map(|p| [p[0], p[1], p[2]]).collect();
            RgbImage::from_raw(width, height, rgb).map(CoverImage::Rgb)
        }
    }
    .context("the canvas doesn't match its size")?;

    let root = store.root();
    if free(&root).with_context(|| format!("checking the free space on {}", root.display()))? < space_margin() {
        return Err(Failure::NoSpace);
    }
    let dir = store.screenshot_dir();
    // A kill between `atomic_bytes`' create and rename leaves a `.tmp` the
    // stamped name never reuses, in a folder the reader sees over USB. Saves
    // are single-flight, so sweeping here can't race another one, and `covers/`
    // tidies the same way at worker startup.
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for path in entries.flatten().map(|e| e.path()) {
            if path.extension().is_some_and(|e| e == "tmp") {
                let _ = std::fs::remove_file(path);
            }
        }
    }
    let name = free_name(&dir, now, unix);
    let bytes = encode_png(&image)?;
    // `atomic_bytes` skips a frozen store's write and says Ok.
    if store.frozen() {
        return Err(Failure::Frozen);
    }
    atomic_bytes(&dir.join(&name), &bytes)?;
    Ok(name)
}

/// `2026-12-08 14-03-21.png`, or `screenshot-<unix seconds>.png` without a
/// local time, with ` (2)`, ` (3)`… before the extension while `dir` has it.
fn free_name(dir: &Path, now: Option<LocalDateTime>, unix: u64) -> String {
    let stem = now.map_or_else(|| format!("screenshot-{unix}"), LocalDateTime::file_stamp);
    let mut name = format!("{stem}.png");
    for n in 2.. {
        if !dir.join(&name).exists() {
            break;
        }
        name = format!("{stem} ({n}).png");
    }
    name
}

/// How long the Screenshot tile's tap waits before capturing.
pub(crate) const SCREENSHOT_DELAY: Duration = Duration::from_secs(3);

impl App {
    /// The Screenshot tile's tap: capture in `SCREENSHOT_DELAY`, telling the
    /// reader so. A tap during a countdown starts it again.
    pub(super) fn arm_screenshot(&mut self) {
        let now = Instant::now();
        let due = now + SCREENSHOT_DELAY;
        let text = format!("Screenshot in {} seconds — tap to cancel", SCREENSHOT_DELAY.as_secs());
        // The pill stays until the capture fires; `Toast::new`'s own life would
        // end it first. Tapping it cancels (`on_gesture`), only while it is
        // still the one carrying this `until`.
        self.toast = Some(Toast { until: due, ..Toast::new(text, None, now) });
        self.screenshot_due = Some(due);
        self.needs_redraw = true;
    }

    /// Ends a running countdown and takes its pill down with it, leaving any
    /// other toast alone. Every way a countdown can end goes through here, so
    /// none of them can leave a pill promising a capture that won't happen.
    pub(super) fn end_countdown(&mut self) {
        let Some(due) = self.screenshot_due.take() else { return };
        if self.toast.as_ref().is_some_and(|t| t.until == due) {
            self.toast = None;
        }
    }

    /// Saves a screenshot of the next frame the app draws: the screen and
    /// whatever is over it, but no toast that frame drew. Any countdown
    /// (`arm_screenshot`) ends: a new request replaces it, and it fired this.
    pub fn screenshot(&mut self) {
        self.end_countdown();
        // Asleep, no frame draws and the flag would survive into the first one
        // after waking, which is a different screen. `on_sleep` clears a
        // request made before sleeping; this refuses one made during it.
        if self.services.is_none() || self.asleep {
            return;
        }
        if self.screenshot.is_some() {
            self.toast = Some(Toast::new("Still saving the last screenshot", None, Instant::now()));
        } else {
            self.screenshot_pending = true;
        }
        self.needs_redraw = true;
    }

    /// Starts saving `shot` on its own thread.
    pub(super) fn start_screenshot(&mut self, shot: Shot) {
        let Some(services) = &self.services else { return };
        let (store, waker) = (services.store.clone(), services.waker.clone());
        let (tx, rx) = std::sync::mpsc::channel();
        let spawned = std::thread::Builder::new().name("verso-screenshot".into()).spawn(move || {
            let unix = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
            let (started, pixels) = (Instant::now(), shot.pixels.len());
            let saved = save(shot, &store, &free_space, LocalDateTime::now(), unix);
            // The flip, the encode and the write, on this thread. Worth a line:
            // it is the one cost of a screenshot that only the device shows.
            log::info!(
                "screenshot: {} in {:?} from {pixels} bytes",
                if saved.is_ok() { "saved" } else { "failed" },
                started.elapsed()
            );
            let _ = tx.send(saved);
            waker.wake();
        });
        match spawned {
            Ok(_) => self.screenshot = Some(Saving(rx)),
            Err(e) => {
                log::error!("starting the screenshot thread: {e}");
                self.toast = Some(Toast::new("Couldn’t save the screenshot", None, Instant::now()));
                // This runs after the frame cleared `needs_redraw` and drew the
                // toast layer, so without this the toast expires unseen.
                self.needs_redraw = true;
            }
        }
    }

    /// Toasts the outcome of a finished save.
    pub(super) fn finish_screenshot(&mut self) {
        let Some(result) = self.screenshot.as_ref().and_then(Saving::finished) else { return };
        self.screenshot = None;
        let message = match result {
            Ok(name) => format!("Screenshot saved: {name}"),
            Err(Failure::NoSpace) => "Not enough space for a screenshot".to_owned(),
            Err(Failure::Frozen) => "Can’t save while Verso restarts".to_owned(),
            Err(Failure::Other(e)) => {
                log::error!("saving a screenshot: {e:#}");
                "Couldn’t save the screenshot".to_owned()
            }
        };
        self.toast = Some(Toast::new(message, None, Instant::now()));
        self.needs_redraw = true;
    }
}

#[cfg(test)]
mod tests;
