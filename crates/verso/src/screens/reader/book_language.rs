//! The open book's language for dictionary sets and word forms: a reliable
//! detection from the book's text, else the EPUB tag. Detection runs once
//! per open on its own thread, never on the UI thread.
use crate::library::language::{self, DetectedLanguage};
use crate::platform::Waker;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Instant;

#[derive(Default)]
pub(super) struct BookLanguage {
    /// The EPUB language tag from the library metadata.
    pub tag: String,
    /// The language detected from the book's text, saved or just detected.
    pub detected: Option<DetectedLanguage>,
    /// When to detect the language in the background: with the dictionary
    /// warm-up, once per open book that has no current detection.
    pub detect_at: Option<Instant>,
    /// The running detection's result.
    running: Option<Receiver<anyhow::Result<DetectedLanguage>>>,
}

impl BookLanguage {
    pub fn resolve(&self) -> String {
        language::resolve(&self.tag, self.detected.as_ref())
    }
    pub fn needs_detection(&self) -> bool {
        language::needs_detection(self.detected.as_ref())
    }
    /// A detection is due or running.
    pub fn busy(&self) -> bool {
        self.detect_at.is_some() || self.running.is_some()
    }
    #[cfg(test)]
    pub fn running(&self) -> bool {
        self.running.is_some()
    }
    /// Detects the language of the book at `path` on a background thread,
    /// unless one runs or the saved result is current; `waker` wakes the UI
    /// thread when it's done.
    pub fn start(&mut self, path: PathBuf, waker: Waker) {
        if self.running.is_some() || !self.needs_detection() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let spawned = std::thread::Builder::new().name("verso-language".into()).spawn(move || {
            let started = Instant::now();
            let result = language::detect_book(&path);
            match &result {
                Ok(d) => log::info!(
                    "language detection: {:?} reliable={} elapsed_us={}",
                    d.code,
                    d.reliable,
                    started.elapsed().as_micros()
                ),
                Err(e) => log::warn!("language detection: {e:#}"),
            }
            let _ = tx.send(result);
            waker.wake();
        });
        match spawned {
            Ok(_) => self.running = Some(rx),
            Err(e) => log::warn!("starting language detection: {e}"),
        }
    }
    /// The finished detection, once. An unreadable book gives none and
    /// keeps its tag. The caller saves and sets it.
    pub fn receive(&mut self) -> Option<DetectedLanguage> {
        let rx = self.running.as_ref()?;
        match rx.try_recv() {
            Ok(result) => {
                self.running = None;
                result.ok()
            }
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                self.running = None;
                None
            }
        }
    }
}
