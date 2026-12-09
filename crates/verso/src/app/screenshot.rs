//! Screenshots taken in the app (`App::screenshot`): a copy of the canvas
//! saved as a PNG in the data folder's `screenshots/`.
//!
//! The UI thread only copies the pixels, on the frame that draws the
//! request; a one-shot `verso-screenshot` thread does the rest, and
//! `finish_screenshot` toasts the outcome from `on_background`.

use std::path::Path;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::Instant;

use anyhow::Context;
use image::{GrayImage, RgbImage};

use super::App;
use crate::clock::LocalDateTime;
use crate::gfx::{Canvas, ColorMode};
use crate::library::covers::{CoverImage, encode_png};
use crate::platform::Waker;
use crate::screens::top_drawer::SCREENSHOT_DELAY;
use crate::store::{Store, atomic_bytes};
use crate::ui::widgets::Toast;
use crate::update::download::{FreeSpace, free_space, space_margin};

/// The canvas as one frame left it, bytes as stored; `dark` means the
/// writer flips them.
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

/// Wakes the loop when the save thread ends, a panic included: the
/// dropped sender then reads as a failed save (`Saving::finished`).
struct WakeOnExit(Waker);

impl Drop for WakeOnExit {
    fn drop(&mut self) {
        self.0.wake();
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

/// Saves `shot` in `store`'s screenshot folder and returns its name.
/// Flips dark pixels first; then RGB, free-space check, name, encode, write.
fn save(shot: Shot, store: &Store, free: &FreeSpace, now: Option<LocalDateTime>, unix: u64) -> Result<String, Failure> {
    // `atomic_bytes` skips a frozen store's write and reports Ok; refuse
    // before changing anything else in the folder.
    if store.frozen() {
        return Err(Failure::Frozen);
    }
    let Shot { width, height, mode, dark, mut pixels } = shot;
    if dark {
        pixels.iter_mut().for_each(|p| *p ^= 0xff);
    }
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
    sweep_temp_files(&dir);
    let name = free_name(&dir, now, unix);
    let bytes = encode_png(&image)?;
    let path = dir.join(&name);
    atomic_bytes(&path, &bytes)?;
    // A freeze during the write skipped it.
    if !path.is_file() {
        return Err(Failure::Frozen);
    }
    Ok(name)
}

/// Removes the `.png.tmp` files a kill between `atomic_bytes`' create and
/// rename leaves in a folder the reader sees over USB. Saves are
/// single-flight, so this can't race one.
fn sweep_temp_files(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let ours = entry.file_name().to_str().is_some_and(|n| n.ends_with(".png.tmp"));
        if ours && entry.file_type().is_ok_and(|t| t.is_file()) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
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

impl App {
    /// The Screenshot tile's tap: capture in `SCREENSHOT_DELAY`, telling the
    /// reader so. A tap during a countdown starts it again.
    pub(super) fn arm_screenshot(&mut self) {
        let now = Instant::now();
        let due = now + SCREENSHOT_DELAY;
        let text = self.l10n.count("screenshot-countdown", SCREENSHOT_DELAY.as_secs() as usize);
        // The pill stays until the capture; `Toast::new`'s own life would
        // end it first.
        self.toast = Some(Toast { until: due, ..Toast::new(text, None, now) });
        self.screenshot_due = Some(due);
        self.needs_redraw = true;
    }

    /// Ends a running countdown and its pill, leaving any other toast alone.
    /// All countdown ends go through here, so no pill outlives its capture.
    pub(super) fn end_countdown(&mut self) {
        if self.shows_countdown() {
            self.toast = None;
        }
        self.screenshot_due = None;
    }

    /// Whether the toast is the countdown's pill rather than one that took
    /// its place: only the pill lasts exactly until the capture.
    pub(super) fn shows_countdown(&self) -> bool {
        self.screenshot_due.is_some() && self.toast.as_ref().map(|t| t.until) == self.screenshot_due
    }

    /// Saves the next drawn frame, overlays included but not its toast.
    /// Ends any countdown: a new request replaces it, and it fired this one.
    pub fn screenshot(&mut self) {
        self.end_countdown();
        // Asleep, no frame draws; the wake frame is a different screen.
        // `on_sleep` clears pre-sleep requests; refuse this one here.
        if self.services.is_none() || self.asleep {
            return;
        }
        if self.screenshot.is_some() {
            self.toast = Some(Toast::new(self.l10n.t("screenshot-still-saving"), None, Instant::now()));
        } else {
            self.screenshot_pending = true;
        }
        self.needs_redraw = true;
    }

    /// Starts saving `shot` on its own thread.
    pub(super) fn start_screenshot(&mut self, shot: Shot) {
        let Some(services) = &self.services else { return };
        let (store, waker) = (services.store.dictionary_context(), WakeOnExit(services.waker.clone()));
        let (tx, rx) = std::sync::mpsc::channel();
        let spawned = std::thread::Builder::new().name("verso-screenshot".into()).spawn(move || {
            // In this order so the sender drops before the waker wakes
            // the loop, panic included.
            let _wake = waker;
            let tx = tx;
            let unix = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
            let (started, pixels) = (Instant::now(), shot.pixels.len());
            let saved = save(shot, &store, &free_space, LocalDateTime::now(), unix);
            log::info!(
                "screenshot: {} in {:?} from {pixels} bytes",
                if saved.is_ok() { "saved" } else { "failed" },
                started.elapsed()
            );
            let _ = tx.send(saved);
        });
        match spawned {
            Ok(_) => self.screenshot = Some(Saving(rx)),
            Err(e) => {
                log::error!("starting the screenshot thread: {e}");
                self.toast = Some(Toast::new(self.l10n.t("screenshot-save-failed"), None, Instant::now()));
                // The frame already cleared `needs_redraw` and drew the toast
                // layer; set it again so this toast is drawn.
                self.needs_redraw = true;
            }
        }
    }

    /// Toasts the outcome of a finished save.
    pub(super) fn finish_screenshot(&mut self) {
        let Some(result) = self.screenshot.as_ref().and_then(Saving::finished) else { return };
        self.screenshot = None;
        let message = match result {
            Ok(name) => self.l10n.fmt("screenshot-saved", &[("name", name.into())]),
            Err(Failure::NoSpace) => self.l10n.t("screenshot-no-space").into_owned(),
            Err(Failure::Frozen) => self.l10n.t("screenshot-frozen").into_owned(),
            Err(Failure::Other(e)) => {
                log::error!("saving a screenshot: {e:#}");
                self.l10n.t("screenshot-save-failed").into_owned()
            }
        };
        self.toast = Some(Toast::new(message, None, Instant::now()));
        self.needs_redraw = true;
    }
}

#[cfg(test)]
mod tests;
