//! The download worker: updates, module installs and removals, from the
//! battery check to the staged plan.

use super::*;

impl Updates {
    /// "Update", or Install or Remove in Settings → Updates & downloads →
    /// Downloads: runs `job` on the download worker in the background. `battery` is the
    /// platform's reading (None: unknown, allowed). False when a check or
    /// download is already running.
    pub fn start(self: &Arc<Self>, job: Job, battery: Option<Battery>, waker: &Waker) -> bool {
        {
            let mut inner = self.lock();
            if inner.running {
                return false;
            }
            (inner.running, inner.downloading) = (true, true);
            inner.problem = None;
            inner.download = Some(DownloadState::Working(Step::Preparing));
            self.bump();
        }
        self.cancel.store(false, Ordering::Relaxed);
        let (this, waker) = (self.clone(), waker.clone());
        let spawned = std::thread::Builder::new().name("update-download".into()).spawn(move || {
            this.run_download(&job, battery, &waker);
            waker.wake();
        });
        if let Err(e) = spawned {
            log::error!("starting the update download: {e}");
            let mut inner = self.inner.lock_unpoisoned();
            (inner.running, inner.downloading) = (false, false);
            inner.download = Some(DownloadState::Failed(DownloadError::Storage(e.to_string())));
            self.bump();
        }
        true
    }

    /// Cancel on the progress screen. The download stops at its next step,
    /// at most [`IDLE_TIMEOUT`] later while waiting on the network.
    pub fn cancel_download(&self) {
        let inner = self.inner.lock_unpoisoned();
        if inner.downloading {
            self.cancel.store(true, Ordering::Relaxed);
            self.bump();
        }
    }

    /// The download worker's job.
    pub(super) fn run_download(&self, job: &Job, battery: Option<Battery>, waker: &Waker) {
        let started = Instant::now();
        let mut pacer = Pacer::default();
        let mut report = |step: Step| {
            if self.cancel.load(Ordering::Relaxed) {
                return false;
            }
            let progress = match step {
                Step::Downloading { done, total } => Some((done, total)),
                _ => None,
            };
            if !pacer.due(progress, Instant::now()) {
                return true;
            }
            let mut inner = self.inner.lock_unpoisoned();
            if inner.download.as_ref() != Some(&DownloadState::Working(step.clone())) {
                inner.download = Some(DownloadState::Working(step));
                self.bump();
                drop(inner);
                waker.wake();
            }
            true
        };
        let result = match job {
            Job::Update(version) => self.download_release(version, battery, &mut report),
            Job::InstallModule(id) => self.download_module(id, battery, &mut report),
            Job::RemoveModule(id) => self.stage_removal(id, &mut report),
        };
        match &result {
            Ok(staged) => log::info!("{job:?}: staged {} in {:?}", staged.version, started.elapsed()),
            Err(e) => log::warn!("{job:?}: stopped after {:?}: {} ({e:?})", started.elapsed(), e.plain()),
        }
        let mut inner = self.inner.lock_unpoisoned();
        inner.download = Some(match result {
            Ok(staged) => DownloadState::Ready(staged.version),
            Err(e) => DownloadState::Failed(e),
        });
        (inner.running, inner.downloading) = (false, false);
        self.cancel.store(false, Ordering::Relaxed);
        self.bump();
    }

    fn download_release(
        &self,
        version: &Version,
        battery: Option<Battery>,
        report: &mut dyn FnMut(Step) -> bool,
    ) -> Result<Staged, DownloadError> {
        self.ensure_read()?;
        let _awake = self.prepare(battery, report)?;
        // The release again: the person agreed to `version`, and the
        // download needs the archives' hashes from a verified manifest.
        let manifest = self.fetch_for_download()?;
        let (outcome, installed) = self.record_release(&manifest);
        let record = match outcome.map_err(|r| DownloadError::Check(CheckError::Refused(r)))? {
            Outcome::UpToDate => return Err(DownloadError::UpToDate),
            Outcome::Available(offer) if offer.version != *version => {
                return Err(DownloadError::ReleaseChanged(offer.version));
            }
            Outcome::Available(offer) => Staged::plan(&manifest, &offer.components, installed.as_ref()),
        };
        self.stage_download(&manifest, &record, report)?;
        Ok(record)
    }

    /// Downloads and stages module `id` from a freshly verified manifest,
    /// if it can still be installed from it (`check::installable_module`).
    fn download_module(
        &self,
        id: &str,
        battery: Option<Battery>,
        report: &mut dyn FnMut(Step) -> bool,
    ) -> Result<Staged, DownloadError> {
        self.ensure_read()?;
        let _awake = self.prepare(battery, report)?;
        let manifest = self.fetch_for_download()?;
        let (outcome, installed) = self.record_release(&manifest);
        if let Err(stale @ Refusal::Stale { .. }) = outcome {
            return Err(DownloadError::Check(CheckError::Refused(stale)));
        }
        let module =
            check::installable_module(&manifest, installed.as_ref(), &self.app, id).map_err(DownloadError::Module)?;
        // installable_module refuses a device without installed.json.
        let installed = installed.ok_or(DownloadError::Module(ModuleRefusal::UpdateFirst))?;
        let record = Staged::install_module(&manifest, module, &installed);
        self.stage_download(&manifest, &record, report)?;
        Ok(record)
    }

    /// Stages module `id`'s removal: no network, only a plan. The module
    /// must be one the last verified manifest offers, so a required
    /// component is never removed.
    fn stage_removal(&self, id: &str, report: &mut dyn FnMut(Step) -> bool) -> Result<Staged, DownloadError> {
        self.ensure_read()?;
        let (installed, offered) = {
            let inner = self.lock();
            (inner.installed.clone().flatten(), inner.state.modules.iter().any(|m| m.id == id))
        };
        if !offered {
            return Err(DownloadError::Module(ModuleRefusal::Unknown));
        }
        let record = installed.and_then(|i| Staged::remove_module(&i, id)).ok_or(DownloadError::NotInstalled)?;
        if !report(Step::Finishing) {
            return Err(DownloadError::Cancelled);
        }
        download::stage_plan(&self.paths.root, &record)?;
        Ok(record)
    }

    /// Refuses to stage while `installed.json` or `state.json` can't be
    /// read: a plan from "nothing installed" would drop the modules' records.
    fn ensure_read(&self) -> Result<(), DownloadError> {
        if self.lock_read().unread() { Err(DownloadError::Check(CheckError::Unread)) } else { Ok(()) }
    }

    /// The battery and Wi-Fi checks before a download; keeps the device
    /// awake, and Wi-Fi on, until the guards are dropped.
    fn prepare(
        &self,
        battery: Option<Battery>,
        report: &mut dyn FnMut(Step) -> bool,
    ) -> Result<(KeepAwake<'_>, Option<Hold>), DownloadError> {
        if let Some(b) = battery
            && !b.charging
            && b.percent < download::MIN_BATTERY
        {
            return Err(DownloadError::LowBattery(b.percent));
        }
        let cancelled = || self.cancel.load(Ordering::Relaxed);
        let hold = self.reach(Reach::TurnOn, "an update download", &cancelled);
        if cancelled() {
            return Err(DownloadError::Cancelled);
        }
        let hold = hold.map_err(DownloadError::Check)?;
        if !report(Step::Preparing) {
            return Err(DownloadError::Cancelled);
        }
        Ok((self.keep_awake(), hold))
    }

    /// The release, fetched again for a download; Cancel is noticed between
    /// its two files and after them.
    fn fetch_for_download(&self) -> Result<Manifest, DownloadError> {
        let cancelled = || self.cancel.load(Ordering::Relaxed);
        let manifest = fetch_release(&self.source, self.timeouts, &cancelled);
        if cancelled() {
            return Err(DownloadError::Cancelled);
        }
        manifest.map_err(DownloadError::Check)
    }

    /// What a manifest fetched for a download offers, saved like any
    /// check's result (a refusal saves nothing), and `installed.json`.
    fn record_release(&self, manifest: &Manifest) -> (Result<Outcome, Refusal>, Option<Installed>) {
        let mut inner = self.lock();
        let installed = inner.installed.clone().flatten();
        let outcome = check::evaluate(manifest, installed.as_ref(), &self.app, inner.state.newest_seen.as_ref());
        if let Ok(outcome) = &outcome {
            let current = installed.as_ref().map_or(&self.app, |i| &i.version).clone();
            inner.state.record_success(manifest, outcome.clone(), &current, (self.device.clock)());
            self.bump();
            self.save(inner);
        }
        (outcome, installed)
    }

    /// Downloads, verifies and stages `record`'s components.
    fn stage_download(
        &self,
        manifest: &Manifest,
        record: &Staged,
        report: &mut dyn FnMut(Step) -> bool,
    ) -> Result<(), DownloadError> {
        let client = Client::for_downloads(self.timeouts.connect, self.timeouts.idle, self.source.https_only());
        let job = download::Job {
            root: &self.paths.root,
            manifest,
            manifest_url: &self.source.url,
            record,
            client: &client,
            free_space: &*self.device.free_space,
        };
        download::run(&job, report)
    }
}
