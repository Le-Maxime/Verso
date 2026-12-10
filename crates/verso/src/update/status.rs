//! What Settings and Home read about updates, and "Later" and "Skip".

use super::*;

impl Status {
    /// The update Home tells about: none once it was skipped, or "Later"
    /// was chosen since the last check.
    pub fn notice(&self) -> Option<&Offer> {
        self.state.notice(&self.current)
    }

    /// An update newer than the installed version, even if skipped or
    /// postponed: the dot on the Settings icon, and Settings' Update button.
    pub fn update(&self) -> Option<&Offer> {
        self.state.update(&self.current)
    }
}

impl Updates {
    pub fn status(&self) -> Status {
        let inner = self.lock();
        let installed = inner.installed.as_ref().and_then(Option::as_ref);
        Status {
            checking: inner.checking,
            state: inner.state.clone(),
            current: installed.map_or_else(|| self.app.clone(), |i| i.version.clone()),
            dev: installed.is_none_or(|i| i.dev),
            problem: inner.problem.clone(),
            download: inner.download.clone(),
            cancelling: inner.downloading && self.cancel.load(Ordering::Relaxed),
            revision: self.revision(),
        }
    }

    /// Settings → Updates & downloads → Downloads: the last verified
    /// manifest's modules and what can be done with each
    /// (`State::module_states`).
    pub fn modules(&self) -> Vec<(Module, ModuleState)> {
        let inner = self.lock();
        let installed = inner.installed.as_ref().and_then(Option::as_ref);
        inner.state.module_states(installed, &self.app).into_iter().map(|(m, s)| (m.clone(), s)).collect()
    }

    /// The modules a hint may offer: those Downloads shows as Install, when
    /// this launcher can install them. Reads the last check, no network.
    /// Every hint where a download helps (the font list, Dictionaries, a
    /// lookup) goes through this or [`Updates::offer`].
    pub fn offers(&self) -> Vec<Module> {
        offered(self.modules(), can_install())
    }

    /// The module `id`, when a hint may offer it ([`Updates::offers`]).
    pub fn offer(&self, id: &str) -> Option<Module> {
        self.offers().into_iter().find(|m| m.id == id)
    }

    /// Changes whenever `status()` would; cheap enough to poll per frame.
    pub fn revision(&self) -> u64 {
        self.revision.load(Ordering::Acquire)
    }

    /// Marks a change to what `status()` returns; called with `inner`
    /// still locked, after the change, so a new revision finds it.
    pub(super) fn bump(&self) {
        self.revision.fetch_add(1, Ordering::Release);
    }

    /// A check is running (scripted screenshots wait for it).
    pub fn checking(&self) -> bool {
        let inner = self.inner.lock_unpoisoned();
        inner.running && !inner.downloading
    }

    /// "Later" on the update sheet: hides Home's notice until the next
    /// successful check.
    pub fn postpone(&self) {
        let now = (self.device.clock)();
        let mut inner = self.lock();
        inner.state.postpone(now);
        self.bump();
        self.save_later(inner);
    }

    /// "Skip this version": hides Home's notice until a newer version.
    pub fn skip(&self, version: &Version) {
        let mut inner = self.lock();
        inner.state.skip(version);
        self.bump();
        self.save_later(inner);
    }
}

/// The modules to offer: Install in Downloads (not Installed or "Update
/// Verso first"), and none without a launcher that installs them.
pub(super) fn offered(modules: Vec<(Module, ModuleState)>, launcher: bool) -> Vec<Module> {
    if !launcher {
        return Vec::new();
    }
    modules.into_iter().filter(|(_, s)| *s == ModuleState::Available).map(|(m, _)| m).collect()
}
