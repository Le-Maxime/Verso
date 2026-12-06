//! SSH server switch (Settings → Wi-Fi & transfer, and the top drawer).
//!
//! Verso ships its own server: upstream Dropbear, plus OpenSSH's sftp-server
//! for scp and sftp. scripts/build-ssh.sh builds them (with each platform's
//! paths) and they install in verso/bin (`.adds/verso/bin` on a Kobo). Keys
//! live in verso/ssh. A Kobo has no /dev/pts mounted, which sessions need
//! for a terminal, so starting the server mounts one there. It uses
//! KOReader's port and pidfile, so either app sees and can stop a server the
//! other one started. The server keeps running after Verso exits. While it
//! runs, the mDNS responder (platform/mdns.rs) advertises `verso.local`, and
//! in Automatic Wi-Fi mode it holds Wi-Fi (`SSH_HOLD`): whoever starts or
//! stops it, or finds it running, tells the keeper.

use anyhow::Result;

pub const PORT: u16 = 2222;

/// The reason a running server holds Wi-Fi (`wifi::Keeper::keep`).
pub const SSH_HOLD: &str = "the SSH server";

/// What the Settings row shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Status {
    pub running: bool,
    /// Why the server can't be started, if it can't.
    pub unavailable: Option<&'static str>,
    /// This device's address on the local network, if it has one.
    pub address: Option<String>,
    /// The name it's advertised as, without `.local` (e.g. `verso`, or
    /// `verso-2` if another device had the name), once the responder has it.
    pub hostname: Option<String>,
}

pub fn status() -> Status {
    imp::status()
}

/// Whether a server runs (ours or KOReader's). A pidfile read: cheap.
pub fn running() -> bool {
    imp::running()
}

/// Starts the server and advertises it as `<hostname>.local`. Takes up to
/// ~2 s while the name is claimed.
pub fn start(hostname: &str) -> Result<()> {
    imp::start(hostname)
}

/// Stops the server and its name. Quick, but can take up to ~2 s.
pub fn stop() -> Result<()> {
    imp::stop()
}

/// Advertises a server that's already running (left on when Verso last
/// exited, or started by KOReader) under `hostname`, unless that's already
/// happening. Our server left on an older binary (after an update or a
/// deploy) is restarted on the new one, in the background. Call at startup.
pub fn advertise(hostname: &str) {
    imp::advertise(hostname)
}

/// The address other devices on the network reach us at: Wi-Fi's, also on
/// a network without a gateway. None when there is no network (e.g. Wi-Fi off).
#[cfg(any(feature = "kindle", feature = "kobo"))]
fn local_address() -> Option<String> {
    super::wifi::address().map(|ip| ip.to_string())
}

#[cfg(any(feature = "kindle", feature = "kobo"))]
mod imp {
    use super::super::process::{alive, runs_replaced, spawn_detached, wait_until};
    use super::super::{firewall, mdns};
    use super::{PORT, Status, local_address};
    use anyhow::{Context, Result, bail};
    use std::fs;
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    /// The Settings row's reasons, with Verso's folder as people see it
    /// over USB.
    #[cfg(feature = "kindle")]
    const NOT_INSTALLED: &str = "Not installed (verso/bin/dropbear is missing)";
    #[cfg(feature = "kindle")]
    const NO_KEYS: &str = "No SSH keys: add one to verso/ssh/authorized_keys";
    #[cfg(feature = "kobo")]
    const NOT_INSTALLED: &str = "Not installed (.adds/verso/bin/dropbear is missing)";
    #[cfg(feature = "kobo")]
    const NO_KEYS: &str = "No SSH keys: add one to .adds/verso/ssh/authorized_keys";

    fn app() -> &'static Path {
        super::super::storage::paths().app()
    }
    fn binary() -> PathBuf {
        app().join("bin/dropbear")
    }
    fn ssh_dir() -> PathBuf {
        app().join("ssh")
    }
    /// The keys allowed to log in. Edited over USB.
    fn keys() -> PathBuf {
        ssh_dir().join("authorized_keys")
    }
    /// Must match ED25519_PRIV_FILENAME in scripts/ssh/localoptions.h
    /// (build-ssh.sh puts each platform's folder there).
    fn host_key() -> PathBuf {
        ssh_dir().join("dropbear_ed25519_host_key")
    }
    /// KOReader's SSH folder. Its keys are taken over on the first start, so
    /// `ssh` keeps working with the same keys and host fingerprint as
    /// KOReader's server.
    fn koreader_ssh() -> Option<PathBuf> {
        Some(super::super::storage::paths().koreader.as_ref()?.join("settings/SSH"))
    }
    /// dropbear only reads authorized_keys from a folder that nobody else can
    /// write to, and with an absolute path it checks every folder up to `/`.
    /// Everything on the user storage (and /tmp itself) is writable by all, so the
    /// server runs in this private folder with a copy of the keys, and is
    /// pointed at them with a relative path (`-D .`): then only this folder
    /// is checked.
    const RUN_DIR: &str = "/tmp/verso-ssh";
    /// KOReader's pidfile, so both apps agree on whether it's running.
    const PIDFILE: &str = "/tmp/dropbear_koreader.pid";

    /// `restart` is between the old server and the new one. It still counts as
    /// running: a probe in that gap would drop the server's Wi-Fi hold, and
    /// nothing would take it again.
    static RESTARTING: AtomicBool = AtomicBool::new(false);

    pub fn running() -> bool {
        RESTARTING.load(Ordering::SeqCst) || running_pid().is_some()
    }

    pub fn status() -> Status {
        let running = running();
        Status {
            running,
            unavailable: unavailable(),
            address: local_address(),
            hostname: if running { mdns::hostname() } else { None },
        }
    }

    pub fn advertise(hostname: &str) {
        let Some(pid) = running_pid() else { return };
        if !runs_replaced(pid, &binary().to_string_lossy()) {
            mdns::ensure(hostname, pid, "dropbear");
            return;
        }
        // Takes a few seconds (the name is claimed again); not on the UI thread.
        let hostname = hostname.to_owned();
        // Before the thread: the caller reads `running` right after this.
        RESTARTING.store(true, Ordering::SeqCst);
        let spawned = std::thread::Builder::new().name("ssh-restart".into()).spawn(move || {
            if let Err(e) = restart(pid, &hostname) {
                log::warn!("SSH: restarting the server on its new binary: {e:#}");
            }
            RESTARTING.store(false, Ordering::SeqCst);
        });
        if let Err(e) = spawned {
            RESTARTING.store(false, Ordering::SeqCst);
            log::warn!("SSH: starting the restart thread: {e}");
        }
    }

    /// Restarts the listening server `pid` on the current binary. Open
    /// sessions are its children and keep running on the old one until
    /// they end. The responder follows the old server out and starts
    /// again with the new one.
    fn restart(pid: i32, hostname: &str) -> Result<()> {
        log::info!("SSH: restarting the server to run the updated binary");
        // SAFETY: plain kill(2) on a PID just checked to be dropbear.
        unsafe { libc::kill(pid, libc::SIGTERM) };
        if !wait_until(Duration::from_secs(2), || !alive(pid)) {
            bail!("the old server didn't stop");
        }
        let _ = fs::remove_file(PIDFILE);
        mdns::wait_stopped();
        start(hostname)
    }

    fn unavailable() -> Option<&'static str> {
        if !binary().exists() {
            Some(NOT_INSTALLED)
        } else if keys_source().is_none() {
            Some(NO_KEYS)
        } else {
            None
        }
    }

    /// Verso's keys file, or KOReader's while Verso doesn't have one yet.
    fn keys_source() -> Option<PathBuf> {
        let non_empty = |path: &Path| fs::metadata(path).is_ok_and(|m| m.len() > 0);
        let keys = keys();
        if keys.exists() {
            non_empty(&keys).then_some(keys)
        } else {
            koreader_ssh().map(|dir| dir.join("authorized_keys")).filter(|k| non_empty(k))
        }
    }

    /// The server's PID, if the pidfile names a live dropbear (ours or KOReader's).
    fn running_pid() -> Option<i32> {
        let pid: i32 = fs::read_to_string(PIDFILE).ok()?.trim().parse().ok()?;
        let comm = fs::read_to_string(format!("/proc/{pid}/comm")).ok()?;
        (comm.trim() == "dropbear").then_some(pid)
    }

    pub fn start(hostname: &str) -> Result<()> {
        if running_pid().is_some() {
            advertise(hostname);
            return Ok(());
        }
        if let Some(reason) = unavailable() {
            bail!("{reason}");
        }
        prepare_keys()?;
        #[cfg(feature = "kobo")]
        mount_devpts();
        firewall::set(PORT, true);
        // -F: stay in the foreground, which keeps RUN_DIR as the working
        // folder for `-D .` (the spawn below detaches it instead). -R: create
        // a missing host key. -s: no password logins. Without -E it logs to
        // the system log, so it never holds Verso's log file open.
        let mut command = Command::new(binary());
        command
            .args(["-F", "-R", "-s", "-p", &PORT.to_string(), "-P", PIDFILE, "-D", "."])
            .current_dir(RUN_DIR)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let ok = match spawn_detached(&mut command) {
            Ok(ok) => ok,
            Err(e) => {
                firewall::set(PORT, false);
                return Err(e).context("starting dropbear");
            }
        };
        // The server writes the pidfile once it's listening.
        if ok && wait_until(Duration::from_secs(2), || running_pid().is_some()) {
            log::info!("SSH server started on port {PORT}");
            if let Some(pid) = running_pid() {
                mdns::ensure(hostname, pid, "dropbear");
                // Claiming the name takes about a second; without a network
                // there's nothing to wait for.
                if local_address().is_some() {
                    mdns::wait_for_name(Duration::from_secs(2));
                }
            }
            return Ok(());
        }
        firewall::set(PORT, false);
        bail!("dropbear didn't start")
    }

    /// Takes over KOReader's keys on the first start, then puts a private
    /// copy of the keys where dropbear accepts them (see RUN_DIR).
    fn prepare_keys() -> Result<()> {
        fs::create_dir_all(ssh_dir()).context("creating verso/ssh")?;
        let (keys, host_key) = (keys(), host_key());
        let koreader = koreader_ssh().unwrap_or_default();
        if !keys.exists() {
            fs::copy(koreader.join("authorized_keys"), &keys).context("copying KOReader's SSH keys")?;
            log::info!("SSH: copied KOReader's authorized_keys to {}", keys.display());
        }
        let koreader_host_key = koreader.join("dropbear_ed25519_host_key");
        if !host_key.exists() && koreader_host_key.exists() {
            fs::copy(&koreader_host_key, &host_key).context("copying KOReader's host key")?;
            log::info!("SSH: copied KOReader's host key");
        }
        let _ = fs::remove_dir_all(RUN_DIR);
        fs::DirBuilder::new().mode(0o700).create(RUN_DIR).context("creating the SSH run folder")?;
        let run_keys = Path::new(RUN_DIR).join("authorized_keys");
        fs::copy(&keys, &run_keys).context("copying SSH keys")?;
        let keys = run_keys;
        fs::set_permissions(&keys, fs::Permissions::from_mode(0o600))?;
        Ok(())
    }

    /// Mounts a devpts at /dev/pts unless one is there, as KOReader's SSH
    /// plugin does: without it a session gets no terminal.
    #[cfg(feature = "kobo")]
    fn mount_devpts() {
        let mounts = fs::read_to_string("/proc/mounts").unwrap_or_default();
        if super::super::kobo_wifi::devpts_mounted(&mounts) {
            return;
        }
        let _ = fs::create_dir_all("/dev/pts");
        let mounted = Command::new("mount")
            .args(["-t", "devpts", "devpts", "/dev/pts"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        match mounted {
            Ok(s) if s.success() => log::info!("SSH: mounted devpts at /dev/pts"),
            Ok(s) => log::warn!("SSH: mounting devpts at /dev/pts: {s}; sessions get no terminal"),
            Err(e) => log::warn!("SSH: mounting devpts at /dev/pts: {e}; sessions get no terminal"),
        }
    }

    pub fn stop() -> Result<()> {
        let Some(pid) = running_pid() else {
            let _ = fs::remove_file(PIDFILE);
            let _ = fs::remove_dir_all(RUN_DIR);
            firewall::set(PORT, false);
            mdns::wait_stopped();
            return Ok(());
        };
        // Like KOReader: end open sessions (the server's children), then the server.
        let _ = Command::new("pkill")
            .args(["-TERM", "-P", &pid.to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        // SAFETY: plain kill(2) on a PID we just checked is dropbear.
        unsafe { libc::kill(pid, libc::SIGTERM) };
        if !wait_until(Duration::from_secs(2), || !alive(pid)) {
            bail!("dropbear didn't stop");
        }
        let _ = fs::remove_file(PIDFILE);
        let _ = fs::remove_dir_all(RUN_DIR);
        firewall::set(PORT, false);
        mdns::wait_stopped();
        log::info!("SSH server stopped");
        Ok(())
    }
}

/// The simulator pretends, so the Settings row can be tried and captured.
#[cfg(not(any(feature = "kindle", feature = "kobo")))]
mod imp {
    use super::Status;
    use anyhow::Result;
    use std::sync::atomic::{AtomicBool, Ordering};

    static RUNNING: AtomicBool = AtomicBool::new(false);

    pub fn running() -> bool {
        RUNNING.load(Ordering::Relaxed)
    }

    pub fn status() -> Status {
        let running = RUNNING.load(Ordering::Relaxed);
        let address = super::super::wifi::enabled().unwrap_or(false).then(|| "192.168.1.42".to_owned());
        let hostname = (running && address.is_some()).then(|| verso_mdns::DEFAULT_LABEL.to_owned());
        Status { running, unavailable: None, address, hostname }
    }

    pub fn start(_hostname: &str) -> Result<()> {
        RUNNING.store(true, Ordering::Relaxed);
        Ok(())
    }

    pub fn stop() -> Result<()> {
        RUNNING.store(false, Ordering::Relaxed);
        Ok(())
    }

    pub fn advertise(_hostname: &str) {}
}
