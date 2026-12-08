//! On-demand Wi-Fi control. The firmware owns saved networks and reconnecting;
//! Verso only reads and changes whether Wi-Fi is enabled. Every switch goes
//! through the `Keeper` (keeper.rs), on a thread of its own.

mod keeper;
#[cfg(test)]
pub(crate) mod tests;

pub use keeper::{CONNECT_WAIT, Hold, Keeper, Radio, State, Status, Wait};

use crate::lock::MutexExt;
use anyhow::Result;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// The simulator's switch, for its pretend SSH address.
#[cfg(not(feature = "kindle"))]
pub fn enabled() -> Result<bool> {
    imp::enabled()
}

/// The device's Wi-Fi, for the keeper. Turning Wi-Fi off is airplane mode
/// (`wirelessEnable 0`), which takes Bluetooth with it: the keeper brings
/// Bluetooth back on a thread of its own (`restore_bluetooth`).
pub struct DeviceRadio;

impl Radio for DeviceRadio {
    fn link(&self) -> Result<Link> {
        link()
    }
    fn has_default_route(&self) -> bool {
        #[cfg(feature = "kindle")]
        return imp::has_default_route();
        #[cfg(not(feature = "kindle"))]
        true
    }
    fn bluetooth_staying_on(&self) -> bool {
        #[cfg(feature = "kindle")]
        return crate::platform::bluetooth::staying_on();
        #[cfg(not(feature = "kindle"))]
        false
    }
    fn set_wifi(&self, on: bool) -> Result<()> {
        let result = imp::set_enabled(on);
        ENABLE.forget();
        result
    }
    fn restore_bluetooth(&self, asked: &dyn Fn()) {
        #[cfg(feature = "kindle")]
        let result = crate::platform::bluetooth::bring_back(asked);
        #[cfg(not(feature = "kindle"))]
        let result = crate::platform::bluetooth::set_enabled(true).inspect(|()| asked());
        if let Err(e) = result {
            log::warn!("Bluetooth back on after Wi-Fi off: {e:#}");
        }
    }
    fn switches(&self) -> Result<(bool, bool)> {
        imp::switches()
    }
}

/// Whether Automatic Wi-Fi may run under the launcher that said
/// `protocol`. One older than 3 never reads the restore marker, so Wi-Fi
/// would stay as Automatic mode left it, and the next launch would apply the
/// marker over whatever was chosen since. That happens after every update
/// installed from inside such a version, because the old launcher keeps
/// running and starts the new Verso. 0 is no launcher at all (the
/// simulator, a start by hand).
pub fn auto_available(protocol: u32) -> bool {
    protocol == 0 || protocol >= 3
}

/// The launcher restores Wi-Fi from this marker, in the device's marker
/// folder (/tmp on the Kindle); dist/kindle/verso/verso.sh has the same name.
pub const RESTORE_MARKER: &str = "verso-wifi-restore";

/// Whether Wi-Fi can be used right now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Link {
    Off,
    /// Enabled, but it has no address yet (still joining a network, or
    /// none in range).
    Connecting,
    /// Joined a network. It may still have no internet access (a travel
    /// router, a hotspot without data).
    Connected,
}

/// The Wi-Fi link, for the log: the network and access point as short hashes
/// (an access point's hardware address can be looked up on a map), the band
/// and the signal. None where it can't be read (a firmware without
/// `wpa_cli`).
#[cfg(feature = "kindle")]
pub fn link_details() -> Option<String> {
    imp::link_details()
}

/// Puts together `wpa_cli status`, `wpa_cli signal_poll` and
/// /proc/net/wireless (signal when `signal_poll` has none), each possibly
/// empty.
#[cfg(any(feature = "kindle", test))]
fn describe_link(status: &str, signal: &str, wireless: &str) -> Option<String> {
    use sha2::{Digest, Sha256};
    fn value<'a>(text: &'a str, key: &str) -> Option<&'a str> {
        text.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix('=')).map(str::trim).filter(|v| !v.is_empty())
    }
    let short = |v: &str| Sha256::digest(v.as_bytes())[..2].iter().map(|b| format!("{b:02x}")).collect::<String>();
    let mut parts = Vec::new();
    if let Some(state) = value(status, "wpa_state") {
        parts.push(format!("state {state}"));
    }
    if let Some(ssid) = value(status, "ssid") {
        parts.push(format!("network {}", short(ssid)));
    }
    if let Some(bssid) = value(status, "bssid") {
        parts.push(format!("access point {}", short(&bssid.to_ascii_lowercase())));
    }
    if let Some(mhz) = value(status, "freq").or(value(signal, "FREQUENCY")).and_then(|f| f.parse::<u32>().ok()) {
        let band = if mhz >= 5900 {
            "6 GHz"
        } else if mhz >= 4900 {
            "5 GHz"
        } else {
            "2.4 GHz"
        };
        parts.push(format!("{band} ({mhz} MHz)"));
    }
    // /proc/net/wireless: "wlan0: 0000   54.  -56.  -256 …", the level third.
    let level = || {
        let line = wireless.lines().find(|l| l.trim_start().starts_with("wlan0:"))?;
        line.split_whitespace().nth(3)?.trim_end_matches('.').parse::<i32>().ok().filter(|&dbm| dbm < 0)
    };
    if let Some(dbm) = value(signal, "RSSI").and_then(|r| r.parse::<i32>().ok()).or_else(level) {
        parts.push(format!("signal {dbm} dBm"));
    }
    if let Some(mbps) = value(signal, "LINKSPEED") {
        parts.push(format!("{mbps} Mbps"));
    }
    (!parts.is_empty()).then(|| parts.join(", "))
}

/// Wi-Fi's address on the network (`wlan0`'s), if it has joined one. Read
/// with `getifaddrs`, so a network without a gateway counts too.
#[cfg(feature = "kindle")]
pub fn address() -> Option<std::net::Ipv4Addr> {
    verso_mdns::interface_address(imp::INTERFACE).map(|a| a.addr)
}

/// Reads the link without changing anything: an address lookup, and on the
/// Kindle a `lipc` call when `wifid enable` is due (`ENABLE_EVERY`), so call
/// it off the UI thread.
pub fn link() -> Result<Link> {
    link_with(&ENABLE, Instant::now(), imp::enabled, imp::has_route)
}

fn link_with(
    enable: &EnableCache,
    now: Instant,
    read: impl FnOnce() -> Result<bool>,
    has_route: impl FnOnce() -> bool,
) -> Result<Link> {
    if !enable.get(now, read)? {
        return Ok(Link::Off);
    }
    Ok(if has_route() { Link::Connected } else { Link::Connecting })
}

/// How long a reading of `wifid enable` is kept. Reading it forks
/// `lipc-get-prop` (about 29 ms of CPU on the PW6), and the keeper reads the
/// link every 500 ms while it waits for a network; the address it reads in
/// process each time. Switches go through `set_wifi`, which forgets the value,
/// as does a wake.
const ENABLE_EVERY: Duration = Duration::from_secs(10);

static ENABLE: EnableCache = EnableCache::new();

/// The last reading of `wifid enable` and when it was taken, and how many
/// times it was forgotten.
struct EnableCache(Mutex<(Option<(Instant, bool)>, u64)>);

impl EnableCache {
    const fn new() -> Self {
        Self(Mutex::new((None, 0)))
    }

    /// The reading kept, or a new one from `read` once it's `ENABLE_EVERY`
    /// old. A failed reading isn't kept.
    fn get(&self, now: Instant, read: impl FnOnce() -> Result<bool>) -> Result<bool> {
        let forgotten = match *self.0.lock_unpoisoned() {
            (Some((at, on)), _) if now.saturating_duration_since(at) < ENABLE_EVERY => return Ok(on),
            (_, forgotten) => forgotten,
        };
        // Read without the lock: a wake forgets on the UI thread. Other
        // threads (sync, lookups, updates) read the link too, so one reading
        // across a `set_wifi` may have the old value: it isn't kept.
        let on = read()?;
        let mut cache = self.0.lock_unpoisoned();
        if cache.1 == forgotten {
            cache.0 = Some((now, on));
        }
        Ok(on)
    }

    fn forget(&self) {
        let mut cache = self.0.lock_unpoisoned();
        *cache = (None, cache.1 + 1);
    }
}

/// After a wake: Wi-Fi may have changed while the Kindle slept, so the next
/// link reading asks `wifid` again.
#[cfg(feature = "kindle")]
pub fn forget_enable() {
    ENABLE.forget();
}

#[cfg(feature = "kindle")]
mod imp {
    use anyhow::{Context, Result, ensure};
    use std::process::Command;
    use std::time::{Duration, Instant};

    /// How long to wait for wifid to report a change it has accepted.
    const SETTLE_TIMEOUT: Duration = Duration::from_secs(2);
    const SETTLE_POLL: Duration = Duration::from_millis(100);

    pub fn enabled() -> Result<bool> {
        get("com.lab126.wifid", "enable")
    }

    /// `wirelessEnable` (airplane mode off) and `wifid enable`.
    pub fn switches() -> Result<(bool, bool)> {
        Ok((get("com.lab126.cmd", "wirelessEnable")?, enabled()?))
    }

    fn get(service: &str, property: &str) -> Result<bool> {
        let output = Command::new("lipc-get-prop")
            .args(["-i", service, property])
            .output()
            .with_context(|| format!("reading {service} {property}"))?;
        ensure!(output.status.success(), "couldn't read {service} {property}");
        match output.stdout.trim_ascii() {
            b"0" => Ok(false),
            b"1" => Ok(true),
            _ => anyhow::bail!("unexpected {service} {property}"),
        }
    }

    /// The Wi-Fi interface.
    pub const INTERFACE: &str = "wlan0";

    pub fn link_details() -> Option<String> {
        let wpa_cli = |command: &str| {
            Command::new("wpa_cli")
                .args(["-i", INTERFACE, command])
                .stdin(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .output()
                .ok()
                .filter(|o| o.status.success())
                .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
                .unwrap_or_default()
        };
        let wireless = std::fs::read_to_string("/proc/net/wireless").unwrap_or_default();
        super::describe_link(&wpa_cli("status"), &wpa_cli("signal_poll"), &wireless)
    }

    /// Wi-Fi has an address once it has joined a network.
    pub fn has_route() -> bool {
        super::address().is_some()
    }

    pub fn has_default_route() -> bool {
        // Columns: interface, destination (all zeroes for the default), …
        std::fs::read_to_string("/proc/net/route").is_ok_and(|routes| {
            routes.lines().any(|line| {
                let mut fields = line.split_ascii_whitespace();
                fields.next() == Some(INTERFACE) && fields.next() == Some("00000000")
            })
        })
    }

    /// Wi-Fi only: the keeper brings Bluetooth back after an off.
    pub fn set_enabled(on: bool) -> Result<()> {
        // Follow KOReader's kindleEnableWifi ordering: allow wireless before
        // enabling Wi-Fi, and disable Wi-Fi before disabling wireless.
        let properties = [("com.lab126.cmd", "wirelessEnable"), ("com.lab126.wifid", "enable")];
        let properties = if on { properties } else { [properties[1], properties[0]] };
        let mut result = Ok(());
        for (service, property) in properties {
            // Attempt both even if one fails. The caller reads the actual
            // state again, since firmware may have accepted only one change.
            let attempt = (|| {
                let output = Command::new("lipc-set-prop")
                    .args(["-i", service, property, if on { "1" } else { "0" }])
                    .output()
                    .with_context(|| format!("setting {service} {property}"))?;
                ensure!(output.status.success(), "couldn't set {service} {property}");
                Ok(())
            })();
            if result.is_ok() {
                result = attempt;
            }
        }
        if result.is_ok() {
            // wifid applies the change asynchronously: the first read right
            // after turning off can still return 1 (measured). Wait until it
            // reports the requested state so the caller's read is current.
            let deadline = Instant::now() + SETTLE_TIMEOUT;
            while enabled().ok() != Some(on) && Instant::now() < deadline {
                std::thread::sleep(SETTLE_POLL);
            }
        }
        result
    }
}

/// Simulated state lasts for the process, including reopening Settings.
#[cfg(not(feature = "kindle"))]
mod imp {
    use anyhow::Result;
    use std::sync::atomic::{AtomicBool, Ordering};

    static ENABLED: AtomicBool = AtomicBool::new(true);

    pub fn enabled() -> Result<bool> {
        Ok(ENABLED.load(Ordering::Relaxed))
    }

    pub fn switches() -> Result<(bool, bool)> {
        Ok((true, enabled()?))
    }

    pub fn set_enabled(on: bool) -> Result<()> {
        ENABLED.store(on, Ordering::Relaxed);
        Ok(())
    }

    /// The simulator's computer is assumed to be online, unless
    /// `VERSO_SIM_NO_NETWORK=1`: then Wi-Fi never joins a network.
    pub fn has_route() -> bool {
        std::env::var_os("VERSO_SIM_NO_NETWORK").is_none_or(|v| v != "1")
    }
}
