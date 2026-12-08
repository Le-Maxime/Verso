//! [`DrawerWorker`]'s threads, and [`DeviceNet`], the controls they call.

use super::*;

impl NetOps for DeviceNet {
    fn bluetooth_enabled(&self) -> Option<bool> {
        bluetooth::enabled()
    }
    fn set_bluetooth(&self, on: bool) -> anyhow::Result<()> {
        bluetooth::set_enabled(on)
    }
    fn ssh_status(&self) -> ssh::Status {
        ssh::status()
    }
    fn ssh_start(&self, hostname: &str) -> anyhow::Result<()> {
        ssh::start(hostname)
    }
    fn ssh_stop(&self) -> anyhow::Result<()> {
        ssh::stop()
    }
}

impl DrawerWorker {
    pub fn new(ops: Arc<dyn NetOps>, wifi: Arc<wifi::Keeper>, waker: Waker) -> Self {
        // A pidfile and getifaddrs: no subprocess, fine on the UI thread.
        let ssh = ops.ssh_status();
        let state = NetState {
            wifi: None,
            probing: false,
            wifi_pending: None,
            wifi_auto: false,
            wifi_manual: false,
            bluetooth: None,
            bluetooth_pending: None,
            ssh,
            ssh_pending: None,
            finished: 0,
        };
        let shared = Arc::new(Mutex::new(Shared { state, errors: Vec::new() }));
        Self { ops, wifi, shared, waker, worker: Mutex::new(None) }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Shared> {
        self.shared.lock_unpoisoned()
    }

    /// The worker's state, with Wi-Fi as the keeper has it.
    pub fn state(&self) -> NetState {
        let wifi = self.wifi.status();
        let mut state = self.lock().state.clone();
        state.wifi = wifi.enabled();
        state.wifi_pending = state.wifi_pending.or(wifi.pending);
        state.probing |= wifi.state.is_none() && wifi.reading;
        (state.wifi_auto, state.wifi_manual) = (wifi.auto, wifi.manual);
        state
    }

    /// Failures since the last call, to show as toasts.
    pub fn take_errors(&self) -> Vec<&'static str> {
        let mut errors = std::mem::take(&mut self.lock().errors);
        errors.extend(self.wifi.take_errors());
        errors
    }

    /// A reading or switch is on its way.
    pub fn busy(&self) -> bool {
        // As `state()` has it, without cloning the state every loop turn.
        let wifi = self.wifi.status();
        let shared = self.lock();
        let s = &shared.state;
        s.probing
            || (wifi.state.is_none() && wifi.reading)
            || s.wifi_pending.or(wifi.pending).is_some()
            || s.bluetooth_pending.is_some()
            || s.ssh_pending.is_some()
    }

    /// Reads the SSH status now, on this thread (cheap: no subprocess).
    pub fn read_ssh(&self) -> ssh::Status {
        let status = self.ops.ssh_status();
        let mut shared = self.lock();
        if shared.state.ssh_pending.is_none() && shared.state.wifi_pending.is_none() {
            shared.state.ssh = status.clone();
        }
        status
    }

    /// Reads Wi-Fi and Bluetooth in the background, unless a reading or switch is coming.
    pub fn probe(&self) {
        self.wifi.refresh();
        {
            let mut shared = self.lock();
            let s = &mut shared.state;
            if s.probing || s.wifi_pending.is_some() {
                return;
            }
            s.probing = true;
        }
        self.send(Job::Probe);
    }

    /// Turns Wi-Fi on or off in the background (stopping SSH first when
    /// turning it off with Automatic mode off). False if a Wi-Fi switch is
    /// already running.
    pub fn set_wifi(&self, on: bool) -> bool {
        if self.state().wifi_pending.is_some() {
            return false;
        }
        if on || self.wifi.auto() {
            self.wifi.set_manual(on);
            return true;
        }
        self.lock().state.wifi_pending = Some(false);
        self.send(Job::WifiOff);
        true
    }

    /// Turns Bluetooth on or off on a thread of its own. While turning off,
    /// which already shows as off, it can be turned back on: the thread sends
    /// that once the firmware is off. False if another switch is running.
    /// Nobody joins the thread, so quitting before then leaves Bluetooth off.
    pub fn set_bluetooth(&self, on: bool) -> bool {
        {
            let mut shared = self.lock();
            let pending = &mut shared.state.bluetooth_pending;
            match *pending {
                None => *pending = Some(on),
                // The running thread picks it up.
                Some(false) if on => {
                    *pending = Some(true);
                    return true;
                }
                Some(_) => return false,
            }
        }
        let (ops, shared, waker) = (self.ops.clone(), self.shared.clone(), self.waker.clone());
        let spawned = std::thread::Builder::new()
            .name("verso-bluetooth".into())
            .spawn(move || switch_bluetooth(&*ops, &shared, &waker, on));
        if let Err(e) = spawned {
            log::error!("starting the Bluetooth thread: {e:#}");
            let mut shared = self.lock();
            shared.state.bluetooth_pending = None;
            shared.errors.push("Couldn't switch Bluetooth");
        }
        true
    }

    /// Starts (as `hostname`) or stops the SSH server in the background.
    /// False if an SSH switch is already running.
    pub fn set_ssh(&self, on: bool, hostname: String) -> bool {
        {
            let mut shared = self.lock();
            if shared.state.ssh_pending.is_some() {
                return false;
            }
            shared.state.ssh_pending = Some(on);
        }
        self.send(Job::Ssh { on, hostname });
        true
    }

    fn send(&self, job: Job) {
        let mut guard = self.worker.lock_unpoisoned();
        if guard.is_none() {
            let (tx, rx) = mpsc::channel();
            let (ops, wifi, shared, waker) =
                (self.ops.clone(), self.wifi.clone(), self.shared.clone(), self.waker.clone());
            let spawned = std::thread::Builder::new()
                .name("verso-net".into())
                .spawn(move || run_jobs(&*ops, &wifi, &shared, &waker, rx));
            match spawned {
                Ok(join) => *guard = Some(WorkerThread { tx, join }),
                Err(e) => {
                    log::error!("starting the SSH thread: {e:#}");
                    let mut shared = self.lock();
                    let s = &mut shared.state;
                    (s.probing, s.wifi_pending, s.ssh_pending) = (false, None, None);
                    shared.errors.push("Couldn't switch Wi-Fi or SSH");
                    return;
                }
            }
        }
        if let Some(worker) = guard.as_ref() {
            let _ = worker.tx.send(job);
        }
    }
}

impl Drop for DrawerWorker {
    /// Lets a switch in progress finish (a few seconds at most), so SSH is
    /// never left half-switched when Verso exits.
    fn drop(&mut self) {
        if let Some(worker) = self.worker.get_mut().unwrap_or_else(|e| e.into_inner()).take() {
            drop(worker.tx);
            let _ = worker.join.join();
        }
    }
}

/// Switches to `on`, then to whatever was asked for meanwhile. One request at a
/// time: the firmware reads as on until a queued "off" is done, so an "on"
/// sent before then would seem to have finished at once.
fn switch_bluetooth(ops: &dyn NetOps, shared: &Mutex<Shared>, waker: &Waker, mut on: bool) {
    loop {
        let result = ops.set_bluetooth(on);
        if let Err(e) = &result {
            log::error!("Bluetooth: {e:#}");
        }
        let bluetooth = ops.bluetooth_enabled();
        let mut shared = shared.lock_unpoisoned();
        if let Some(next) = shared.state.bluetooth_pending
            && next != on
        {
            on = next;
            continue;
        }
        if result.is_err() {
            shared.errors.push(if on { "Couldn't turn Bluetooth on" } else { "Couldn't turn Bluetooth off" });
        }
        let s = &mut shared.state;
        s.bluetooth_pending = None;
        // A failed reading keeps the tile (and what it said).
        s.bluetooth = bluetooth.or(s.bluetooth);
        s.finished += 1;
        break;
    }
    waker.wake();
}

fn run_jobs(ops: &dyn NetOps, wifi: &wifi::Keeper, shared: &Mutex<Shared>, waker: &Waker, rx: mpsc::Receiver<Job>) {
    let lock = || shared.lock_unpoisoned();
    for job in rx {
        match job {
            Job::Probe => {
                let bluetooth = ops.bluetooth_enabled();
                let ssh = ops.ssh_status();
                let mut shared = lock();
                let s = &mut shared.state;
                s.probing = false;
                if s.bluetooth_pending.is_none() {
                    s.bluetooth = bluetooth.or(s.bluetooth);
                }
                if s.ssh_pending.is_none() {
                    wifi.keep(ssh::SSH_HOLD, ssh.running);
                    s.ssh = ssh;
                }
                s.finished += 1;
            }
            Job::WifiOff => {
                // Stop SSH before losing the network. If stopping fails,
                // leave Wi-Fi on so the server can still be reached and
                // stopped (like Settings).
                let mut error = None;
                if ops.ssh_status().running
                    && let Err(e) = ops.ssh_stop()
                {
                    log::error!("stopping SSH before Wi-Fi off: {e:#}");
                    error = Some("Couldn't stop SSH. Wi-Fi left on.");
                } else {
                    // The keeper shows it pending from here on.
                    wifi.set_manual(false);
                }
                let ssh = ops.ssh_status();
                let mut shared = lock();
                shared.errors.extend(error);
                let s = &mut shared.state;
                s.wifi_pending = None;
                if s.ssh_pending.is_none() {
                    s.ssh = ssh;
                }
                s.finished += 1;
            }
            Job::Ssh { on, hostname } => {
                let result = if on { ops.ssh_start(&hostname) } else { ops.ssh_stop() };
                let error = result.err().map(|e| {
                    log::error!("SSH server: {e:#}");
                    if on { "Couldn't start SSH" } else { "Couldn't stop SSH" }
                });
                let ssh = ops.ssh_status();
                wifi.keep(ssh::SSH_HOLD, ssh.running);
                let mut shared = lock();
                shared.errors.extend(error);
                let s = &mut shared.state;
                s.ssh_pending = None;
                s.ssh = ssh;
                s.finished += 1;
            }
        }
        waker.wake();
    }
}
