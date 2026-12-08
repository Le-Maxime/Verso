//! Keeping the device awake during downloads, and undoing it, also after
//! a crash.

use super::*;

impl Updates {
    /// Whether a download keeps the Kindle awake now, so it can't be put to
    /// sleep. An atomic read.
    pub fn keeping_awake(&self) -> bool {
        self.awake.load(Ordering::Relaxed)
    }

    /// Pretends a download keeps the Kindle awake, for tests.
    #[cfg(test)]
    pub(crate) fn set_keeping_awake(&self, on: bool) {
        self.awake.store(on, Ordering::Relaxed);
    }

    /// Keeps the device awake until the guard is dropped, unless it already
    /// was. A marker file says so meanwhile: if Verso dies first, the
    /// launcher (or the next start) turns the setting back off.
    pub(super) fn keep_awake(&self) -> KeepAwake<'_> {
        self.acquire_awake();
        KeepAwake { updates: self }
    }

    /// [`Self::keep_awake`] for a dictionary download, which holds the
    /// updater rather than borrowing it.
    pub(crate) fn hold_awake(self: &Arc<Self>) -> AwakeGuard {
        self.acquire_awake();
        AwakeGuard(self.clone())
    }

    /// The first guard turns keep-awake on (when it was off); see
    /// [`Self::release_awake`].
    fn acquire_awake(&self) {
        let mut holders = self.awake_holders.lock_unpoisoned();
        holders.0 += 1;
        self.awake.store(true, Ordering::Relaxed);
        if holders.0 > 1 {
            return;
        }
        match (self.device.kept_awake)() {
            Ok(true) => {}
            Ok(false) => {
                let marker = self.paths.awake_marker();
                let marked = marker
                    .parent()
                    .map_or(Ok(()), std::fs::create_dir_all)
                    .and_then(|()| std::fs::write(&marker, "0\n"));
                if let Err(e) = marked {
                    log::warn!("not keeping the device awake: writing {}: {e}", marker.display());
                    return;
                }
                holders.1 = true;
                if let Err(e) = (self.device.keep_awake)(true) {
                    log::warn!("keeping the device awake: {e:#}");
                }
            }
            Err(e) => log::warn!("not keeping the device awake: {e:#}"),
        }
    }

    /// The last guard restores keep-awake.
    fn release_awake(&self) {
        let mut holders = self.awake_holders.lock_unpoisoned();
        holders.0 = holders.0.saturating_sub(1);
        if holders.0 > 0 {
            return;
        }
        self.awake.store(false, Ordering::Relaxed);
        if !std::mem::take(&mut holders.1) {
            return;
        }
        match (self.device.keep_awake)(false) {
            Ok(()) => {
                let _ = std::fs::remove_file(self.paths.awake_marker());
            }
            // The marker stays, so the launcher tries again.
            Err(e) => log::warn!("restoring keep-awake: {e:#}"),
        }
    }

    /// At startup: a download that didn't finish (Verso was killed or
    /// crashed) may have left the device kept awake. The launcher undoes
    /// this when Verso exits; this covers an older launcher.
    pub fn restore_awake_after_crash(&self) {
        let marker = self.paths.awake_marker();
        if !marker.exists() || self.inner.lock_unpoisoned().downloading {
            return;
        }
        log::info!("turning off keep-awake left by an unfinished update download");
        match (self.device.keep_awake)(false) {
            Ok(()) => {
                let _ = std::fs::remove_file(&marker);
            }
            Err(e) => log::warn!("turning off keep-awake: {e:#}"),
        }
    }
}

impl Drop for KeepAwake<'_> {
    fn drop(&mut self) {
        self.updates.release_awake();
    }
}

impl Drop for AwakeGuard {
    fn drop(&mut self) {
        self.0.release_awake();
    }
}
