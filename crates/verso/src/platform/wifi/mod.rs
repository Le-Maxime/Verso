//! On-demand Wi-Fi control. The firmware owns saved networks and reconnecting;
//! Verso only reads and changes whether Wi-Fi is enabled. Every switch goes
//! through the `Keeper` (keeper.rs), on a thread of its own.

mod keeper;
#[cfg(test)]
pub(crate) mod tests;

pub use keeper::{CONNECT_WAIT, Hold, Keeper, Radio, State, Status, Wait};

use anyhow::Result;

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
        imp::set_enabled(on)
    }
    fn restore_bluetooth(&self) {
        #[cfg(feature = "kindle")]
        let result = crate::platform::bluetooth::bring_back();
        #[cfg(not(feature = "kindle"))]
        let result = crate::platform::bluetooth::set_enabled(true);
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

/// Wi-Fi's address on the network (`wlan0`'s), if it has joined one. Read
/// with `getifaddrs`, so a network without a gateway counts too.
#[cfg(feature = "kindle")]
pub fn address() -> Option<std::net::Ipv4Addr> {
    verso_mdns::interface_address(imp::INTERFACE).map(|a| a.addr)
}

/// Reads the link without changing anything. One `lipc` call and an
/// address lookup on the Kindle, so call it off the UI thread.
pub fn link() -> Result<Link> {
    if !enabled()? {
        return Ok(Link::Off);
    }
    Ok(if imp::has_route() { Link::Connected } else { Link::Connecting })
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
