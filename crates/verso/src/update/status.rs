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

    /// The line under the version in Settings. `when` says when a Unix
    /// time was ("today at 14:02").
    pub fn note(&self, when: impl Fn(u64) -> String) -> String {
        if self.checking {
            return crate::i18n::tr("Checking…").into();
        }
        if let Some(problem) = &self.problem {
            return problem.plain();
        }
        let s = &self.state;
        let ru = crate::i18n::is_ru();
        if let Some(error) = &s.error {
            let tried = s
                .attempted
                .map(|at| if ru { format!("Попытка {}: ", when(at)) } else { format!("Tried {}: ", when(at)) })
                .unwrap_or_default();
            let checked = s
                .checked
                .map(|at| {
                    if ru {
                        format!(" Последняя проверка: {}.", when(at))
                    } else {
                        format!(" Last checked {}.", when(at))
                    }
                })
                .unwrap_or_default();
            return format!("{tried}{error}{checked}");
        }
        let checked = s
            .checked
            .map(|at| if ru { format!(" Проверено {}.", when(at)) } else { format!(" Checked {}.", when(at)) })
            .unwrap_or_default();
        if let Some(offer) = s.available.as_ref().filter(|o| o.version > self.current) {
            let skipped = if s.is_skipped(&offer.version) { crate::i18n::tr(" You skipped it.") } else { "" };
            let size = file_size(offer.download);
            return if ru {
                format!("Доступна Verso {}, размер {size}.{skipped}{checked}", offer.version)
            } else {
                format!("Verso {} is available, a {size} download.{skipped}{checked}", offer.version)
            };
        }
        if s.checked.is_some() {
            if ru {
                format!("Установлена последняя версия.{checked}")
            } else {
                format!("Up to date.{checked}")
            }
        } else {
            crate::i18n::tr("Not checked yet.").into()
        }
    }
}

/// `6.1 MB`, never `0.0 MB`; `2.4 GB` from a gigabyte.
pub fn file_size(bytes: u64) -> String {
    if bytes >= 1_000_000_000 {
        let gb = crate::i18n::tr("GB");
        return format!("{:.1} {gb}", bytes as f64 / 1e9);
    }
    let mb = crate::i18n::tr("MB");
    format!("{:.1} {mb}", (bytes as f64 / 1e6).max(0.1))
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
