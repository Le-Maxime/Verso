//! The shared state behind its lock: reading the files on first use and
//! saving `state.json` in order.

use super::*;

impl Updates {
    /// Locks the shared state, reading the files on first use.
    pub(super) fn lock(&self) -> MutexGuard<'_, Inner> {
        let mut inner = self.inner.lock_unpoisoned();
        if inner.installed.is_none() {
            inner.installed = Some(read_installed(&self.paths.installed()));
            inner.state = read_state(&self.paths.state());
        }
        inner
    }

    /// Saves `inner.state` once the lock is let go, so `status` and
    /// `revision`, which the UI thread reads every frame, never wait for a
    /// sync. Saves stay in order: one that finds a newer state written skips.
    pub(super) fn save(&self, inner: MutexGuard<'_, Inner>) {
        let (state, number) = Self::numbered(inner);
        write_state(&self.written, &self.paths.state(), &state, number);
    }

    /// `save` on a thread of its own, for taps on the UI thread. Its number
    /// is taken here, so it still lands in order with the saves around it.
    pub(super) fn save_later(&self, inner: MutexGuard<'_, Inner>) {
        let (state, number) = Self::numbered(inner);
        let (written, path, copy) = (self.written.clone(), self.paths.state(), state.clone());
        let thread = std::thread::Builder::new().name("verso-update-save".into());
        if let Err(e) = thread.spawn(move || write_state(&written, &path, &copy, number)) {
            log::warn!("saving the update check on its own thread: {e}");
            write_state(&self.written, &self.paths.state(), &state, number);
        }
    }

    /// Numbers a change of `state` and lets the lock go.
    fn numbered(mut inner: MutexGuard<'_, Inner>) -> (State, u64) {
        inner.saves += 1;
        (inner.state.clone(), inner.saves)
    }
}

/// Writes save `number` of `state.json` unless a later one is already
/// written: saves on other threads may finish first.
fn write_state(written: &Mutex<u64>, path: &Path, state: &State, number: u64) {
    let mut written = written.lock_unpoisoned();
    if *written >= number {
        return;
    }
    if let Err(e) = crate::store::atomic(path, state) {
        log::error!("saving the update check: {e:#}");
    }
    *written = number;
}

fn read_installed(path: &Path) -> Option<Installed> {
    match std::fs::read(path) {
        Ok(bytes) => Installed::parse(&bytes).map_err(|e| log::warn!("ignoring {}: {e}", path.display())).ok(),
        Err(e) => {
            if e.kind() != std::io::ErrorKind::NotFound {
                log::warn!("reading {}: {e}", path.display());
            }
            None
        }
    }
}

fn read_state(path: &Path) -> State {
    match std::fs::read(path) {
        Ok(bytes) => State::parse(&bytes).unwrap_or_else(|e| {
            log::warn!("ignoring {}: {e}", path.display());
            State::default()
        }),
        Err(_) => State::default(),
    }
}
