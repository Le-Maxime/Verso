//! In-app updates, the app's side. The update check: a worker thread
//! fetches the signed release manifest, verifies it, works out what would
//! change and saves the result in `state.json`; Settings shows it. The
//! download: another worker fetches the changed components' archives,
//! verifies and stages them for the launcher (`download.rs`). The same
//! worker installs or removes a module (an optional component): the plan
//! keeps the release version, and an install needs the device up to date
//! with the newest release. After an update, "What's new" (`whats_new.rs`).
//!
//! In Automatic Wi-Fi mode, checks asked for in Settings, downloads and
//! module installs hold Wi-Fi and wait for a network. Automatic checks run
//! over Wi-Fi that's already connected, except the daily one: at start and
//! wake, once [`DAILY_CHECK`] has passed since a successful check and since
//! it last did this, it turns Wi-Fi on itself (with enough battery). Wi-Fi
//! joining a network for something else runs a check that's due
//! (`check_on_connect`).
pub mod download;
pub mod whats_new;

use crate::lock::MutexExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use verso_update::check::{self, Module, ModuleRefusal, ModuleState, Offer, Outcome, Refusal, State};
use verso_update::launcher::{self, Reason, Rollback};
use verso_update::stage::{AWAKE_MARKER, Staged};
use verso_update::{INSTALLED_PATH, Installed, MAX_MANIFEST_BYTES, MAX_SIGNATURE_BYTES, Manifest, Version};

use crate::net::{Client, FetchError};
use crate::platform::wifi::{self, Hold, Keeper, Link};
use crate::platform::{Battery, Waker, awake};
use download::{DownloadError, Pacer, Step};
use whats_new::{Due, WhatsNew};

/// The newest release's manifest, on the R2 bucket that
/// `.github/workflows/updates-mirror.yml` fills from each published GitHub
/// Release. Archive URLs resolve against it. `VERSO_UPDATE_URL` replaces it.
pub const DEFAULT_URL: &str = "https://updates.verso-reader.app/latest.json";
/// A check is two small files; give up rather than keep a thread waiting.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const CHECK_TIMEOUT: Duration = Duration::from_secs(30);
/// An archive download gives up when no data arrives for this long; a
/// retry continues where it stopped.
const IDLE_TIMEOUT: Duration = Duration::from_secs(20);
/// How often a wait for Wi-Fi looks at Cancel.
const WIFI_POLL: Duration = Duration::from_millis(250);
/// After a wake Wi-Fi takes about a minute to reconnect, so a due check
/// looks at it every [`WAKE_POLL`] until [`WAKE_WINDOW`] has passed.
const WAKE_POLL: Duration = Duration::from_secs(5);
const WAKE_WINDOW: Duration = Duration::from_secs(120);
/// In Automatic Wi-Fi mode, how long after the last successful check an
/// automatic one turns Wi-Fi on for itself.
pub const DAILY_CHECK: u64 = 24 * 60 * 60;

/// This build's version.
pub fn app_version() -> Version {
    env!("CARGO_PKG_VERSION").parse().expect("the crate version is a release version")
}

/// Where release files live: the storage root that component install
/// folders are relative to.
#[derive(Clone, Debug)]
pub struct Paths {
    pub root: PathBuf,
}

impl Paths {
    /// The device's install root (`/mnt/us` on the Kindle). Without one (the
    /// simulator and unit tests) a pretend root in the data folder,
    /// `<data>/device`. `VERSO_STORAGE_ROOT` replaces either.
    pub fn for_device(data: &Path) -> Self {
        let root = std::env::var_os("VERSO_STORAGE_ROOT").map(PathBuf::from).unwrap_or_else(|| {
            crate::platform::storage::paths().install_root.clone().unwrap_or_else(|| data.join("device"))
        });
        Self { root }
    }

    fn installed(&self) -> PathBuf {
        self.root.join(INSTALLED_PATH)
    }

    fn state(&self) -> PathBuf {
        self.root.join(check::STATE_PATH)
    }

    fn awake_marker(&self) -> PathBuf {
        self.root.join(AWAKE_MARKER)
    }
}

/// Where releases come from and which keys may sign them.
#[derive(Clone, Debug)]
pub struct Source {
    /// The manifest; its signature is the same address plus `.minisig`.
    pub url: String,
    pub keys: Vec<String>,
}

impl Source {
    /// The public releases, or `VERSO_UPDATE_URL` (a manifest address, or a
    /// folder ending in `/` that holds `latest.json`). The simulator also
    /// trusts the public key file named by `VERSO_UPDATE_KEY`, for testing
    /// against a local server with a throwaway key.
    pub fn configured() -> Self {
        let mut url = std::env::var("VERSO_UPDATE_URL").ok().filter(|u| !u.trim().is_empty());
        if let Some(u) = &mut url
            && u.ends_with('/')
        {
            u.push_str("latest.json");
        }
        let keys = verso_update::release_keys().into_iter().map(str::to_owned).chain(test_key()).collect();
        Self { url: url.unwrap_or_else(|| DEFAULT_URL.to_owned()), keys }
    }

    fn signature_url(&self) -> String {
        format!("{}.minisig", self.url)
    }

    /// Plain HTTP only for a local test server someone configured.
    fn https_only(&self) -> bool {
        !self.url.starts_with("http://")
    }
}

/// How long a check may take: per connection, and per request.
#[derive(Clone, Copy, Debug)]
pub struct Timeouts {
    pub connect: Duration,
    pub total: Duration,
    /// For archives: the longest wait for more data.
    pub idle: Duration,
    /// After a wake: how often to look for a network, and for how long.
    pub wake_poll: Duration,
    pub wake_window: Duration,
    /// Automatic Wi-Fi: the longest wait for a network.
    pub wifi: Duration,
}

impl Default for Timeouts {
    fn default() -> Self {
        Self {
            connect: CONNECT_TIMEOUT,
            total: CHECK_TIMEOUT,
            idle: IDLE_TIMEOUT,
            wake_poll: WAKE_POLL,
            wake_window: WAKE_WINDOW,
            wifi: wifi::CONNECT_WAIT,
        }
    }
}

/// The simulator's extra trusted key (`VERSO_UPDATE_KEY`). Never on the
/// Kindle: only the built-in keys may sign what it installs.
fn test_key() -> Option<String> {
    if !cfg!(feature = "desktop") {
        return None;
    }
    let path = std::env::var_os("VERSO_UPDATE_KEY")?;
    std::fs::read_to_string(&path).map_err(|e| log::error!("VERSO_UPDATE_KEY {}: {e}", Path::new(&path).display())).ok()
}

/// Why a check found nothing to act on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CheckError {
    WifiOff,
    /// Wi-Fi is on but hasn't joined a network.
    NotConnected,
    /// Automatic Wi-Fi didn't join a network in time.
    NoConnection,
    Fetch(FetchError),
    /// The manifest or its signature was refused.
    Release(verso_update::Error),
    Refused(Refusal),
}

impl CheckError {
    /// Said in Settings: what happened and, where it helps, what to do.
    pub fn plain(&self) -> String {
        use verso_update::Error as R;
        let text = match self {
            CheckError::WifiOff => "Wi-Fi is off. Turn it on to check.",
            CheckError::NotConnected => "Wi-Fi hasn’t connected to a network yet.",
            CheckError::NoConnection => "Couldn’t connect to Wi-Fi. Check that a saved network is in range.",
            CheckError::Fetch(FetchError::Timeout) => "The update server took too long to answer.",
            CheckError::Fetch(FetchError::Unreachable(_)) => "Couldn’t reach the update server. Is the network online?",
            CheckError::Fetch(FetchError::Tls(_)) => "Couldn’t connect securely. Check the Kindle’s date and time.",
            CheckError::Fetch(FetchError::Status(404)) => "No release was found on the update server.",
            CheckError::Fetch(FetchError::Status(code)) => {
                return format!("The update server had a problem (error {code}).");
            }
            CheckError::Fetch(FetchError::TooLarge(_)) => "The update server sent an unexpectedly large file.",
            CheckError::Fetch(FetchError::Insecure(_)) => "The update address isn’t secure (HTTPS).",
            CheckError::Fetch(FetchError::Other(_)) => "Couldn’t download the release information.",
            CheckError::Release(R::NoKeys) => "This build has no release keys, so it can’t check.",
            CheckError::Release(R::UnsupportedFormat(_)) | CheckError::Refused(Refusal::NeedsNewerApp { .. }) => {
                "This release needs a newer Verso. Install it by hand."
            }
            CheckError::Release(R::Manifest(_)) => "The release information is damaged.",
            CheckError::Release(_) => "The release isn’t signed by Verso, so it was ignored.",
            CheckError::Refused(Refusal::Stale { .. }) => {
                "The server offered an older release than before, so it was ignored."
            }
        };
        text.to_owned()
    }

    /// Wi-Fi wasn't ready, so nothing was tried.
    fn before_network(&self) -> bool {
        matches!(self, CheckError::WifiOff | CheckError::NotConnected | CheckError::NoConnection)
    }

    /// The network didn't answer, which is usual while Wi-Fi reconnects.
    fn no_answer(&self) -> bool {
        matches!(self, CheckError::Fetch(FetchError::Timeout | FetchError::Unreachable(_)))
    }
}

impl From<FetchError> for CheckError {
    fn from(e: FetchError) -> Self {
        CheckError::Fetch(e)
    }
}

/// Downloads and verifies the manifest: the signature is checked over the
/// raw bytes before anything parses them. `cancelled` is asked between the
/// two files; when it says yes, the error is for the caller to replace.
pub fn fetch_release(
    source: &Source,
    timeouts: Timeouts,
    cancelled: &dyn Fn() -> bool,
) -> Result<Manifest, CheckError> {
    let client = Client::new(timeouts.connect, timeouts.total, source.https_only());
    let manifest = client.get(&source.url, MAX_MANIFEST_BYTES as u64)?;
    if cancelled() {
        return Err(CheckError::Fetch(FetchError::Other("cancelled".into())));
    }
    let signature = client.get(&source.signature_url(), MAX_SIGNATURE_BYTES as u64)?;
    let signature =
        String::from_utf8(signature).map_err(|_| CheckError::Release(verso_update::Error::BadSignatureFile))?;
    let keys: Vec<&str> = source.keys.iter().map(String::as_str).collect();
    verso_update::verify_manifest(&manifest, &signature, &keys).map_err(CheckError::Release)
}

/// What Settings shows.
#[derive(Clone, Debug)]
pub struct Status {
    /// A check is talking to the server.
    pub checking: bool,
    pub state: State,
    /// The installed release (the running app's version without
    /// `installed.json`).
    pub current: Version,
    /// A development install (or none recorded): no automatic checks.
    pub dev: bool,
    /// The last check asked for in Settings couldn't start (Wi-Fi). Not
    /// saved: it's about this moment.
    pub problem: Option<CheckError>,
    /// The download asked for in this session: where it is, or how it
    /// ended. None until one is started.
    pub download: Option<DownloadState>,
    /// Cancel was pressed and the download is stopping.
    pub cancelling: bool,
    /// Changes whenever anything above does.
    pub revision: u64,
}

/// What the download worker stages for the launcher.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Job {
    /// The release the person agreed to.
    Update(Version),
    /// A module of the newest release, by component id.
    InstallModule(String),
    /// An installed module: nothing to download.
    RemoveModule(String),
}

/// A download's progress or result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DownloadState {
    Working(Step),
    /// Staged and ready for the launcher to install: the version it
    /// installs (a module change keeps the installed one).
    Ready(Version),
    Failed(DownloadError),
}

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
            return "Checking…".into();
        }
        if let Some(problem) = &self.problem {
            return problem.plain();
        }
        let s = &self.state;
        if let Some(error) = &s.error {
            let tried = s.attempted.map(|at| format!("Tried {}: ", when(at))).unwrap_or_default();
            let checked = s.checked.map(|at| format!(" Last checked {}.", when(at))).unwrap_or_default();
            return format!("{tried}{error}{checked}");
        }
        let checked = s.checked.map(|at| format!(" Checked {}.", when(at))).unwrap_or_default();
        if let Some(offer) = s.available.as_ref().filter(|o| o.version > self.current) {
            let skipped = if s.is_skipped(&offer.version) { " You skipped it." } else { "" };
            return format!(
                "Verso {} is available, a {} download.{skipped}{checked}",
                offer.version,
                file_size(offer.download)
            );
        }
        if s.checked.is_some() { format!("Up to date.{checked}") } else { "Not checked yet.".into() }
    }
}

/// `6.1 MB`, never `0.0 MB`; `2.4 GB` from a gigabyte.
pub fn file_size(bytes: u64) -> String {
    if bytes >= 1_000_000_000 {
        return format!("{:.1} GB", bytes as f64 / 1e9);
    }
    format!("{:.1} MB", (bytes as f64 / 1e6).max(0.1))
}

struct Inner {
    /// None until `installed.json` and `state.json` were read.
    installed: Option<Option<Installed>>,
    state: State,
    /// A worker thread exists (a check or a download).
    running: bool,
    /// The worker is a download.
    downloading: bool,
    download: Option<DownloadState>,
    /// Settings asked for a check (the worker skips the automatic rules).
    manual: bool,
    checking: bool,
    /// A thread waits for Wi-Fi after a wake, until then.
    wake_until: Option<Instant>,
    problem: Option<CheckError>,
    /// Counts changes of `state` handed to `save`, to write them in order.
    saves: u64,
}

impl Inner {
    /// Whether an automatic check should run. Never on development installs.
    fn auto_due(&self, now: u64) -> bool {
        let dev = self.installed.as_ref().and_then(Option::as_ref).is_none_or(|i| i.dev);
        !dev && check::auto_check_due(&self.state, now)
    }

    /// Whether an automatic check may turn Wi-Fi on for itself: due, and
    /// in the last [`DAILY_CHECK`] neither a successful check nor another
    /// try that turned it on, however that one ended.
    fn daily_due(&self, now: u64) -> bool {
        let recent = |time: Option<u64>| time.is_some_and(|t| t <= now && now - t < DAILY_CHECK);
        self.auto_due(now) && !recent(self.state.checked) && !recent(self.state.woke_wifi)
    }
}

/// How a check or download gets on the network.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reach {
    /// Only over Wi-Fi that's already connected.
    Connected,
    /// In Automatic Wi-Fi mode, turns Wi-Fi on and waits for a network.
    TurnOn,
}

/// What the updater asks of the device; tests replace it.
pub(crate) struct Device {
    pub link: Box<dyn Fn() -> anyhow::Result<Link> + Send + Sync>,
    pub clock: Box<dyn Fn() -> u64 + Send + Sync>,
    /// Whether the device is kept from sleeping on its idle timeout…
    pub kept_awake: Box<dyn Fn() -> anyhow::Result<bool> + Send + Sync>,
    /// …and changing it.
    pub keep_awake: Box<dyn Fn(bool) -> anyhow::Result<()> + Send + Sync>,
    /// Bytes free on the filesystem holding a path.
    pub free_space: Box<download::FreeSpace>,
    /// Holds Wi-Fi in Automatic mode.
    pub wifi: Option<Arc<Keeper>>,
}

impl Device {
    fn real(wifi: Arc<Keeper>) -> Self {
        Self {
            link: Box::new(wifi::link),
            clock: Box::new(unix_now),
            kept_awake: Box::new(awake::kept_awake),
            keep_awake: Box::new(awake::keep_awake),
            free_space: Box::new(download::free_space),
            wifi: Some(wifi),
        }
    }
}

/// The update check and download, shared by the startup check, Settings
/// and the update screen.
pub struct Updates {
    paths: Paths,
    source: Source,
    app: Version,
    timeouts: Timeouts,
    device: Device,
    /// Set by Cancel; the download stops at its next step.
    cancel: AtomicBool,
    /// A download's `KeepAwake` guard is held: powerd ignores the power
    /// button meanwhile.
    awake: AtomicBool,
    /// Guards held (an update and dictionary downloads may overlap), and
    /// whether the last one to go turns keep-awake back off.
    awake_holders: Mutex<(usize, bool)>,
    inner: Mutex<Inner>,
    /// Changes whenever `status()` would: bumped under `inner`'s lock
    /// after each change, read without it.
    revision: AtomicU64,
    /// The last of `Inner::saves` written to `state.json`; shared with the
    /// threads `save_later` starts.
    written: Arc<Mutex<u64>>,
}

impl Updates {
    pub fn new(paths: Paths, source: Source, wifi: Arc<Keeper>) -> Self {
        Self::with(paths, source, app_version(), Device::real(wifi))
    }

    fn with(paths: Paths, source: Source, app: Version, device: Device) -> Self {
        let inner = Inner {
            installed: None,
            state: State::default(),
            running: false,
            downloading: false,
            download: None,
            manual: false,
            checking: false,
            wake_until: None,
            problem: None,
            saves: 0,
        };
        let (cancel, awake) = (AtomicBool::new(false), AtomicBool::new(false));
        let (inner, written) = (Mutex::new(inner), Arc::new(Mutex::new(0)));
        let (awake_holders, revision) = (Mutex::new((0, false)), AtomicU64::new(0));
        let timeouts = Timeouts::default();
        Self { paths, source, app, timeouts, device, cancel, awake, awake_holders, inner, revision, written }
    }

    /// Locks the shared state, reading the files on first use.
    fn lock(&self) -> MutexGuard<'_, Inner> {
        let mut inner = self.inner.lock_unpoisoned();
        if inner.installed.is_none() {
            inner.installed = Some(read_installed(&self.paths.installed()));
            inner.state = read_state(&self.paths.state());
        }
        inner
    }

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

    /// Changes whenever `status()` would; cheap enough to poll per frame.
    pub fn revision(&self) -> u64 {
        self.revision.load(Ordering::Acquire)
    }

    /// Marks a change to what `status()` returns; called with `inner`
    /// still locked, after the change, so a new revision finds it.
    fn bump(&self) {
        self.revision.fetch_add(1, Ordering::Release);
    }

    /// "Check for updates" in Settings: checks now, in the background.
    pub fn check_now(self: &Arc<Self>, waker: &Waker) {
        if self.begin(true) {
            self.spawn(waker, false);
        }
    }

    /// At startup, once the first frame is on screen: checks in the
    /// background if one is due (see `check::auto_check_due`), this isn't
    /// a development install and Wi-Fi is already connected. In Automatic
    /// Wi-Fi mode a daily check turns Wi-Fi on for itself, unless the
    /// battery is low (`battery`: the platform's reading). Quiet on
    /// failure; the error shows in Settings.
    pub fn check_on_start(self: &Arc<Self>, waker: &Waker, battery: Option<Battery>) {
        let daily = self.may_turn_on(battery);
        if self.begin(false) {
            self.spawn(waker, daily);
        }
    }

    /// Wi-Fi joined a network for something else (Automatic mode): checks
    /// over it if one is due.
    pub fn check_on_connect(self: &Arc<Self>, waker: &Waker) {
        if self.begin(false) {
            self.spawn(waker, false);
        }
    }

    /// Whether an automatic check may turn Wi-Fi on: Automatic Wi-Fi mode,
    /// and the battery charging or at [`download::MIN_BATTERY`] (unknown
    /// counts as enough, like downloads).
    fn may_turn_on(&self, battery: Option<Battery>) -> bool {
        let charged = battery.is_none_or(|b| b.charging || b.percent >= download::MIN_BATTERY);
        charged && self.auto_wifi().is_some()
    }

    fn auto_wifi(&self) -> Option<&Keeper> {
        self.device.wifi.as_deref().filter(|k| k.auto())
    }

    /// After the Kindle wakes: like `check_on_start`, but a due check waits
    /// a while for Wi-Fi to reconnect. Waking again restarts that wait. In
    /// Automatic Wi-Fi mode the sleep turned Wi-Fi off, so there's nothing to
    /// wait for: the same as `check_on_start`.
    pub fn check_on_wake(self: &Arc<Self>, waker: &Waker, battery: Option<Battery>) {
        if self.auto_wifi().is_some() {
            return self.check_on_start(waker, battery);
        }
        if !self.begin_wake() {
            return;
        }
        let this = self.clone();
        let waker = waker.clone();
        let spawned = std::thread::Builder::new().name("update-wake".into()).spawn(move || this.run_after_wake(&waker));
        if let Err(e) = spawned {
            log::error!("starting the update check after a wake: {e}");
            self.inner.lock_unpoisoned().wake_until = None;
        }
    }

    /// Starts or restarts the wait; true when a thread should start.
    fn begin_wake(&self) -> bool {
        let until = Instant::now() + self.timeouts.wake_window;
        let mut inner = self.inner.lock_unpoisoned();
        inner.wake_until.replace(until).is_none()
    }

    /// The job of the thread `check_on_wake` starts. It isn't the worker
    /// while it waits, so Settings can check and downloads can start.
    fn run_after_wake(&self, waker: &Waker) {
        loop {
            let now = (self.device.clock)();
            let until = {
                let mut inner = self.lock();
                let until = inner.wake_until.filter(|until| Instant::now() < *until);
                if until.is_none() || !inner.auto_due(now) {
                    inner.wake_until = None;
                    return;
                }
                until
            };
            // Wait first: an address kept from before the sleep may be stale.
            std::thread::sleep(self.timeouts.wake_poll);
            match self.wifi_ready() {
                Ok(()) if self.begin(false) => {
                    self.run(until, false);
                    waker.wake();
                }
                Err(CheckError::WifiOff) => {
                    self.lock().wake_until = None;
                    return;
                }
                _ => {}
            }
        }
    }

    /// Records the request; true when a worker should start.
    fn begin(&self, manual: bool) -> bool {
        let mut inner = self.inner.lock_unpoisoned();
        if inner.downloading {
            // The download fetches the release again anyway.
            return false;
        }
        if manual {
            inner.manual = true;
            inner.problem = None;
            // Shown at once, before the worker has even started.
            inner.checking = true;
            self.bump();
        }
        !std::mem::replace(&mut inner.running, true)
    }

    fn spawn(self: &Arc<Self>, waker: &Waker, daily: bool) {
        let this = self.clone();
        let waker = waker.clone();
        let spawned = std::thread::Builder::new().name("update-check".into()).spawn(move || {
            this.run(None, daily);
            waker.wake();
        });
        if let Err(e) = spawned {
            log::error!("starting the update check: {e}");
            let mut inner = self.inner.lock_unpoisoned();
            (inner.running, inner.manual, inner.checking) = (false, false, false);
            self.bump();
        }
    }

    /// The worker's job. Returns whether a check actually ran. Every exit
    /// bumps `revision` and wakes the loop, so a waiting update download can
    /// start even when an automatic check was not due. Until `retry_until`
    /// an automatic check that got no answer isn't recorded, so the caller
    /// can try again. `daily`: an automatic check may turn Wi-Fi on if the
    /// daily one is due (see `may_turn_on`).
    fn run(&self, retry_until: Option<Instant>, daily: bool) -> bool {
        let now = (self.device.clock)();
        let reach = {
            let mut inner = self.lock();
            if !inner.manual && !inner.auto_due(now) {
                inner.running = false;
                self.bump();
                log::debug!("update check: not due");
                return false;
            }
            if inner.manual {
                Reach::TurnOn
            } else if daily && inner.daily_due(now) {
                // Saved first: a sleep or a crash while waiting counts too.
                inner.state.woke_wifi = Some(now);
                self.save(inner);
                Reach::TurnOn
            } else {
                Reach::Connected
            }
        };
        let started = Instant::now();
        // Kept until the check is done.
        let mut hold = self.reach(reach, "an update check", &|| false);
        let mut manual = self.inner.lock_unpoisoned().manual;
        // Settings asked meanwhile: that check turns Wi-Fi on.
        if manual && reach == Reach::Connected && hold.as_ref().is_err_and(CheckError::before_network) {
            hold = self.reach(Reach::TurnOn, "an update check", &|| false);
        }
        let result = hold.as_ref().map(|_| ()).map_err(Clone::clone);
        let result = result.and_then(|()| {
            if !manual {
                let mut inner = self.inner.lock_unpoisoned();
                inner.checking = true;
                self.bump();
            }
            let manifest = fetch_release(&self.source, self.timeouts, &|| false)?;
            let inner = self.lock();
            let installed = inner.installed.as_ref().and_then(Option::as_ref);
            let outcome = check::evaluate(&manifest, installed, &self.app, inner.state.newest_seen.as_ref())
                .map_err(CheckError::Refused)?;
            Ok((manifest, outcome))
        });
        let mut inner = self.lock();
        manual |= inner.manual;
        let current = inner.installed.as_ref().and_then(Option::as_ref).map_or(&self.app, |i| &i.version).clone();
        let save = match result {
            Err(e)
                if e.before_network()
                    || !manual
                        && e.no_answer()
                        && retry_until.is_some_and(|t| Instant::now() + self.timeouts.wake_poll < t) =>
            {
                log::info!("update check: skipped, {e:?}");
                // Only someone who asked hears about Wi-Fi.
                inner.problem = manual.then_some(e);
                false
            }
            Err(e) => {
                log::warn!("update check failed after {:?}: {e:?}", started.elapsed());
                inner.state.record_failure(e.plain(), now);
                true
            }
            Ok((manifest, outcome)) => {
                log::info!(
                    "update check: release {}, installed {current}: {outcome:?} in {:?}",
                    manifest.version,
                    started.elapsed()
                );
                inner.state.record_success(&manifest, outcome, &current, now);
                true
            }
        };
        (inner.running, inner.manual, inner.checking) = (false, false, false);
        self.bump();
        if save {
            self.save(inner);
        }
        true
    }

    /// Gets on the network for `reason`. In Automatic Wi-Fi mode, a hold
    /// kept until the work is done: `TurnOn` waits for a network, or until
    /// `cancelled` says so (then the error is for the caller to replace).
    fn reach(
        &self,
        reach: Reach,
        reason: &'static str,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Option<Hold>, CheckError> {
        let Some(keeper) = self.auto_wifi() else { return self.wifi_ready().map(|()| None) };
        if reach == Reach::Connected {
            self.wifi_ready()?;
        }
        // Both wait: right after Wi-Fi joins, the address can be there
        // before the default route, and a request would fail.
        let hold = keeper.hold(reason);
        let deadline = Instant::now() + self.timeouts.wifi;
        loop {
            let slice = deadline.saturating_duration_since(Instant::now()).min(WIFI_POLL);
            match hold.wait_connected(slice) {
                Ok(()) => return Ok(Some(hold)),
                Err(wifi::Wait::TimedOut) if Instant::now() < deadline && !cancelled() => {}
                Err(e) => {
                    log::info!("{reason}: no Wi-Fi ({e:?})");
                    return Err(CheckError::NoConnection);
                }
            }
        }
    }

    /// Whether Wi-Fi is connected. When its state can't be read, the
    /// request itself will tell.
    fn wifi_ready(&self) -> Result<(), CheckError> {
        match (self.device.link)() {
            Ok(Link::Off) => Err(CheckError::WifiOff),
            Ok(Link::Connecting) => Err(CheckError::NotConnected),
            Ok(Link::Connected) => Ok(()),
            Err(e) => {
                log::warn!("updates: reading Wi-Fi state: {e:#}");
                Ok(())
            }
        }
    }

    /// Saves `inner.state` once the lock is let go, so `status` and
    /// `revision`, which the UI thread reads every frame, never wait for a
    /// sync. Saves stay in order: one that finds a newer state written skips.
    fn save(&self, inner: MutexGuard<'_, Inner>) {
        let (state, number) = Self::numbered(inner);
        write_state(&self.written, &self.paths.state(), &state, number);
    }

    /// `save` on a thread of its own, for taps on the UI thread. Its number
    /// is taken here, so it still lands in order with the saves around it.
    fn save_later(&self, inner: MutexGuard<'_, Inner>) {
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
    fn run_download(&self, job: &Job, battery: Option<Battery>, waker: &Waker) {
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

    /// Keeps the device awake until the guard is dropped, unless it already
    /// was. A marker file says so meanwhile: if Verso dies first, the
    /// launcher (or the next start) turns the setting back off.
    fn keep_awake(&self) -> KeepAwake<'_> {
        self.acquire_awake();
        KeepAwake { updates: self }
    }

    /// [`Self::keep_awake`] for a dictionary download, which holds the
    /// updater rather than borrowing it.
    pub(crate) fn hold_awake(self: &Arc<Self>) -> AwakeGuard {
        self.acquire_awake();
        AwakeGuard(self.clone())
    }

    /// Gets on the network for a download other than an update's: in
    /// Automatic Wi-Fi mode, Wi-Fi stays on until the hold is dropped.
    pub(crate) fn reach_network(
        &self,
        reason: &'static str,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Option<Hold>, CheckError> {
        self.reach(Reach::TurnOn, reason, cancelled)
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

    /// Why the launcher went back the last time, until the person has seen
    /// it (`dismiss_rollback`). One small file read.
    pub fn rollback(&self) -> Option<Rollback> {
        Rollback::read(&self.paths.root)
    }

    /// OK on the rollback sheet: it isn't shown again.
    pub fn dismiss_rollback(&self) {
        let path = self.paths.root.join(launcher::ROLLBACK_PATH);
        if let Err(e) = std::fs::remove_file(&path)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            log::error!("removing {}: {e}", path.display());
        }
    }

    /// The installed version and the one "Go back" would restore, while
    /// the previous files are kept and the launcher can switch them back.
    /// One small file read.
    pub fn previous(&self) -> Option<(Version, Version)> {
        if !can_install() {
            return None;
        }
        let previous = launcher::previous(&self.paths.root)?;
        Some((previous.current.clone(), previous.go_back()?.clone()))
    }

    /// At start: the notes to show once after an update, from the last
    /// version seen (else the one the launcher updated from); otherwise
    /// None, remembering this version quietly where it is new (see
    /// `whats_new::due`). One or two small file reads.
    /// `VERSO_WHATS_NEW_FROM=<version>` pretends that version was seen
    /// last on a release install, for simulator captures.
    pub fn whats_new(&self) -> Option<WhatsNew> {
        let pretend: Option<Version> = std::env::var("VERSO_WHATS_NEW_FROM").ok().and_then(|v| v.parse().ok());
        let seen = pretend.clone().or_else(|| read_seen(&self.paths.root.join(whats_new::SEEN_PATH)));
        let updated_from =
            || launcher::previous(&self.paths.root).filter(|p| p.current == self.app).and_then(|p| p.previous);
        let seen = seen.or_else(updated_from);
        let dev = pretend.is_none() && self.lock().installed.as_ref().and_then(Option::as_ref).is_none_or(|i| i.dev);
        match whats_new::due(&self.app, seen.as_ref(), dev, &whats_new::built_in()) {
            Due::Nothing => None,
            Due::Remember => {
                self.saw_whats_new();
                None
            }
            Due::Show(notes) => Some(WhatsNew { version: self.app.clone(), from: updated_from().or(seen), notes }),
        }
    }

    /// "What's new" for this version was seen (or isn't for showing).
    pub fn saw_whats_new(&self) {
        let path = self.paths.root.join(whats_new::SEEN_PATH);
        if let Err(e) = crate::store::atomic_bytes(&path, format!("{}\n", self.app).as_bytes()) {
            log::error!("writing {}: {e:#}", path.display());
        }
    }

    /// At startup: if the launcher went back from a version (it didn't
    /// start, or the person asked), that version counts as skipped, so it
    /// isn't offered again; not after a module change, which kept the
    /// version. `rollback.json` stays for the message.
    pub fn note_rollback(&self) {
        let Some(rollback) = Rollback::read(&self.paths.root).filter(|r| !r.module_change()) else { return };
        let Some(version) = rollback.from else { return };
        let mut inner = self.lock();
        if inner.state.is_skipped(&version) {
            return;
        }
        log::info!("the launcher went back from Verso {version} ({:?}); skipping that version", rollback.reason);
        inner.state.skip(&version);
        self.bump();
        self.save(inner);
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

/// The modules to offer: Install in Downloads (not Installed or "Update
/// Verso first"), and none without a launcher that installs them.
fn offered(modules: Vec<(Module, ModuleState)>, launcher: bool) -> Vec<Module> {
    if !launcher {
        return Vec::new();
    }
    modules.into_iter().filter(|(_, s)| *s == ModuleState::Available).map(|(m, _)| m).collect()
}

/// Whether the launcher running Verso installs staged updates and goes
/// back (exit codes 85 and 86). Not under an older launcher, the simulator
/// or a hand start; `VERSO_LAUNCHER_PROTOCOL=1` pretends, for captures.
pub fn can_install() -> bool {
    launcher::protocol() >= 1
}

/// Why the launcher went back, in plain words for the rollback sheet.
/// None when the person asked.
pub fn rollback_reason(reason: &Reason) -> Option<String> {
    Some(match reason {
        Reason::Requested => return None,
        Reason::Exit(code) => format!("It stopped with error {code} while starting."),
        // An abort: a Rust panic, or a failed check in a library.
        Reason::Signal(6) => "It stopped on an internal error while starting.".into(),
        Reason::Signal(signal) => format!("It crashed while starting (signal {signal})."),
        Reason::Hang => "It didn’t open within two minutes.".into(),
        Reason::Interrupted => "It was interrupted twice while starting, for example by a restart.".into(),
        Reason::Install => "Its files couldn’t be put in place.".into(),
        Reason::Other(other) => format!("The launcher gave the reason “{other}”."),
    })
}

/// The log lines worth showing from a failed start: from the panic message
/// if there is one, else the last `max` lines, without their timestamps.
pub fn rollback_details(log: &[String], max: usize) -> Vec<String> {
    // Rust's own panic message ("thread 'main' (123) panicked at …") is the
    // whole of it; the log hook's copy just before it would say it twice.
    let start = log
        .iter()
        .position(|l| l.starts_with("thread '") && l.contains("panicked at"))
        .or_else(|| log.iter().position(|l| l.contains("panicked at")))
        .unwrap_or(log.len().saturating_sub(max));
    log[start..]
        .iter()
        // Advice for developers, which someone reading the sheet can't follow.
        .filter(|l| !l.starts_with("note: run with `RUST_BACKTRACE"))
        .take(max)
        .map(|line| without_time(line))
        .collect()
}

/// A log line without its date and time, as the Kindle writes them
/// **(measured, Phase 6)**: Verso's `[2026-11-19T00:38:01.962Z ERROR verso::x]
/// message` becomes `ERROR verso::x: message`; the launcher's `2026-11-19
/// 04:38:02 launcher: …` and FBInk's `2026/11/19 03:48:50.6053 WARN …` keep
/// what follows the time.
fn without_time(line: &str) -> String {
    let is_date = |s: &str| {
        let b = s.as_bytes();
        b.len() >= 10 && b[..4].iter().all(u8::is_ascii_digit) && (b[4] == b'-' || b[4] == b'/') && b[7] == b[4]
    };
    if let Some(rest) = line.strip_prefix('[')
        && let Some((header, message)) = rest.split_once("] ")
    {
        let mut parts = header.split_whitespace();
        if let (Some(time), Some(level)) = (parts.next(), parts.next())
            && is_date(time)
            && time.contains('T')
        {
            return match parts.next() {
                Some(target) => format!("{level} {target}: {message}"),
                None => format!("{level} {message}"),
            };
        }
    }
    let mut parts = line.splitn(3, ' ');
    match (parts.next(), parts.next(), parts.next()) {
        (Some(date), Some(time), Some(rest)) if date.len() == 10 && is_date(date) && time.contains(':') => {
            rest.to_owned()
        }
        _ => line.to_owned(),
    }
}

/// How long Verso runs after its first frame before it counts as started.
/// A version that crashes right after drawing (say, in the library scan
/// that follows) is still rolled back.
pub const STARTED_DELAY: Duration = Duration::from_secs(5);

/// Tells the launcher, after [`STARTED_DELAY`], that this version works:
/// a version on trial that exits before then is rolled back. Call once
/// the first frame is on screen. Does nothing without a launcher that asks.
pub fn mark_started_soon() {
    if std::env::var_os(launcher::STARTED_ENV).is_none() {
        return;
    }
    let spawned = std::thread::Builder::new().name("started".into()).spawn(|| {
        std::thread::sleep(STARTED_DELAY);
        mark_started();
    });
    if let Err(e) = spawned {
        log::warn!("starting the started-marker thread: {e}");
        mark_started();
    }
}

/// Creates the started marker now: after the delay, or when the person
/// quits sooner (a clean exit after the first frame).
pub fn mark_started() {
    if let Some(path) = std::env::var_os(launcher::STARTED_ENV)
        && let Err(e) = std::fs::write(&path, b"")
    {
        log::warn!("creating the started marker {}: {e}", Path::new(&path).display());
    }
}

/// Restores "keep awake" when a download ends, however it ends (short of
/// the process dying: see [`Updates::restore_awake_after_crash`]).
struct KeepAwake<'a> {
    updates: &'a Updates,
}

impl Drop for KeepAwake<'_> {
    fn drop(&mut self) {
        self.updates.release_awake();
    }
}

/// [`KeepAwake`] that owns its updater, for dictionary downloads.
pub(crate) struct AwakeGuard(Arc<Updates>);

impl Drop for AwakeGuard {
    fn drop(&mut self) {
        self.0.release_awake();
    }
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

fn read_seen(path: &Path) -> Option<Version> {
    let text = std::fs::read_to_string(path).ok()?;
    text.trim().parse().map_err(|_| log::warn!("ignoring {}: {:?}", path.display(), text.trim())).ok()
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

pub fn unix_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests;
