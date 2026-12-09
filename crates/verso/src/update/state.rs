//! The shared state behind its lock: reading the files on first use and
//! saving `state.json` in order.

use super::*;

/// How long after a failed read of `installed.json` or `state.json` the
/// next `lock` tries again: `status` locks every frame.
const REREAD: Duration = Duration::from_secs(30);

impl Updates {
    /// Locks the shared state, reading the files on first use. A file that
    /// can't be read (not a missing one) leaves `installed` None, read
    /// again at most every [`REREAD`]; until then nothing is saved or
    /// staged (`unread`).
    pub(super) fn lock(&self) -> MutexGuard<'_, Inner> {
        self.lock_reading(false)
    }

    /// `lock`, trying a failed read again now: for a check or a download,
    /// which the person may have just asked for.
    pub(super) fn lock_read(&self) -> MutexGuard<'_, Inner> {
        self.lock_reading(true)
    }

    fn lock_reading(&self, now: bool) -> MutexGuard<'_, Inner> {
        let mut inner = self.inner.lock_unpoisoned();
        if inner.installed.is_none() && (now || inner.read_failed.is_none_or(|t| t.elapsed() >= REREAD)) {
            match (read_installed(&self.paths.installed()), read_state(&self.paths.state())) {
                (Ok(installed), Ok(state)) => {
                    (inner.installed, inner.state, inner.read_failed) = (Some(installed), state, None);
                }
                (installed, state) => {
                    for e in [installed.err(), state.err()].into_iter().flatten() {
                        log::warn!("update: {e}; reading it again later");
                    }
                    inner.read_failed = Some(Instant::now());
                }
            }
        }
        inner
    }

    /// Saves `inner.state` once the lock is let go, so `status` and
    /// `revision`, which the UI thread reads every frame, never wait for a
    /// sync. Saves stay in order: one that finds a newer state written skips.
    /// Nothing is saved while the files couldn't be read: the state in
    /// memory started from the default, not from `state.json`.
    pub(super) fn save(&self, inner: MutexGuard<'_, Inner>) {
        if inner.unread() {
            return;
        }
        let (state, number) = Self::numbered(inner);
        write_state(&self.written, &self.paths.state(), &state, number);
    }

    /// `save` on a thread of its own, for taps on the UI thread. Its number
    /// is taken here, so it still lands in order with the saves around it.
    pub(super) fn save_later(&self, inner: MutexGuard<'_, Inner>) {
        if inner.unread() {
            return;
        }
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

/// `installed.json`: None when missing. One that can't be read is an
/// error, so an update isn't staged as if nothing were installed, which
/// would drop the modules' records. One that doesn't parse counts as
/// missing: its records are lost either way, and refusing every update
/// over it would leave the device without one.
fn read_installed(path: &Path) -> Result<Option<Installed>, String> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Installed::parse(&bytes).map_err(|e| log::warn!("ignoring {}: {e}", path.display())).ok()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("reading {}: {e}", path.display())),
    }
}

/// `state.json`, or the default when missing or damaged. One that can't
/// be read is an error, so the skipped versions and the replay guard
/// aren't saved over with the default.
fn read_state(path: &Path) -> Result<State, String> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(State::parse(&bytes).unwrap_or_else(|e| {
            log::warn!("ignoring {}: {e}", path.display());
            State::default()
        })),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(State::default()),
        Err(e) => Err(format!("reading {}: {e}", path.display())),
    }
}
