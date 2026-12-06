//! Kobo Wi-Fi, the parts that need no device: which shipped script turns
//! Wi-Fi on or off and what it is told, and how the interface's state reads
//! as a `Link`. The scripts (`dist/kobo/verso/tools/wifi-on.sh` and
//! `wifi-off.sh`, ported from KOReader's) hold each module's power and
//! module sequence; Verso tells them the module, the interface and, for the
//! firmware line, where Nickel keeps its networks (`wifi/mod.rs` runs them).

use std::path::{Path, PathBuf};

use super::wifi::Link;

/// The firmware line, 4, 5 or 6, as the launcher finds it
/// (`firmware_line` in dist/kobo/verso/verso.sh): FW 5 and 6 (Yocto) have
/// `display-init.sh`; FW 6 dropped `z-nickel-hardware-status`, and Nickel
/// reads udev's FIFO in /run instead.
pub fn firmware_line(exists: impl Fn(&str) -> bool) -> u8 {
    if !exists("/etc/init.d/display-init.sh") {
        4
    } else if exists("/run/kobo/udev/fifo") || !exists("/etc/init.d/z-nickel-hardware-status") {
        6
    } else {
        5
    }
}

/// What the scripts need to know about this Kobo.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Setup {
    /// `WIFI_MODULE` from Nickel's environment: `moal`, `wlan_drv_gen4m`
    /// (MediaTek), or a module with `sdio_wifi_pwr` (`8189fs`, `8821cs`,
    /// `dhd`…). None when the launcher found no Nickel to ask.
    pub module: Option<String>,
    /// `PLATFORM`, which names the driver folder (`/drivers/$PLATFORM`).
    pub platform: String,
    pub interface: String,
    pub firmware: u8,
}

impl Setup {
    /// From the launcher's environment (`get` reads a variable). FW 5 and
    /// later say `INTERFACE=eth0` while the interface is `wlan0`; on FW 4
    /// Nickel's own value counts, and `wlan0` without one.
    pub fn new(get: impl Fn(&str) -> Option<String>, firmware: u8) -> Self {
        let nonempty = |name| get(name).filter(|v| !v.trim().is_empty()).map(|v| v.trim().to_owned());
        let interface = match nonempty("INTERFACE") {
            Some(name) if firmware < 5 => name,
            _ => "wlan0".to_owned(),
        };
        Self {
            module: nonempty("WIFI_MODULE"),
            platform: nonempty("PLATFORM").unwrap_or_default(),
            interface,
            firmware,
        }
    }

    /// Nickel's saved networks, and whether `wpa_supplicant` takes `-s`
    /// (log to syslog): FW 5 moved the file to the user storage and its
    /// `wpa_supplicant` has no `-s`.
    pub fn networks(&self, onboard: &Path) -> (PathBuf, bool) {
        if self.firmware >= 5 {
            (onboard.join(".kobo/wpa_supplicant.conf"), false)
        } else {
            ("/etc/wpa_supplicant/wpa_supplicant.conf".into(), true)
        }
    }

    /// The script that turns Wi-Fi `on` or off, from `tools`, and its
    /// environment. `verso` is this binary, which powers the chip through
    /// ntx_io where a module needs it (`--wifi-chip`). An error when the
    /// module isn't known: loading the wrong one can hang the Kobo.
    pub fn script(&self, on: bool, tools: &Path, onboard: &Path, verso: &Path) -> Result<Script, &'static str> {
        let Some(module) = &self.module else {
            return Err("Kobo didn't say which Wi-Fi module it has (start Verso from Kobo's home screen)");
        };
        if self.platform.is_empty() {
            return Err("Kobo didn't say which platform it is");
        }
        let mut env = vec![
            ("WIFI_MODULE", module.clone()),
            ("PLATFORM", self.platform.clone()),
            ("INTERFACE", self.interface.clone()),
            ("VERSO", verso.display().to_string()),
        ];
        if on {
            let (networks, syslog) = self.networks(onboard);
            env.push(("WPA_CONF", networks.display().to_string()));
            env.push(("WPA_SYSLOG", if syslog { "-s" } else { "" }.to_owned()));
        }
        let name = if on { "wifi-on.sh" } else { "wifi-off.sh" };
        Ok(Script { path: tools.join(name), env })
    }
}

/// A script to run with `sh`, and the variables it gets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Script {
    pub path: PathBuf,
    pub env: Vec<(&'static str, String)>,
}

/// The link from the interface: on while it exists and is up
/// ([`interface_up`]), connected once its `operstate` is up and it has an
/// IPv4 address. Some drivers never set
/// `operstate` and leave it `unknown`; the address decides there.
pub fn link(present: bool, operstate: Option<&str>, address: bool) -> Link {
    if !present {
        return Link::Off;
    }
    match operstate.map(str::trim) {
        Some("up" | "unknown") if address => Link::Connected,
        _ => Link::Connecting,
    }
}

/// Whether an interface's sysfs `flags` (`0x1003`) have `IFF_UP`.
pub fn interface_up(flags: Option<&str>) -> bool {
    flags.and_then(|f| u32::from_str_radix(f.trim().trim_start_matches("0x"), 16).ok()).is_some_and(|f| f & 1 != 0)
}

/// Whether /proc/mounts has a devpts at /dev/pts, which SSH sessions need
/// for a terminal; Kobo's firmware doesn't mount one.
pub fn devpts_mounted(mounts: &str) -> bool {
    mounts.lines().any(|line| {
        let mut fields = line.split_whitespace();
        let (_, at, kind) = (fields.next(), fields.next(), fields.next());
        at == Some("/dev/pts") && kind == Some("devpts")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup(vars: &[(&str, &str)], firmware: u8) -> Setup {
        Setup::new(|name| vars.iter().find(|(n, _)| *n == name).map(|(_, v)| (*v).to_owned()), firmware)
    }

    #[test]
    fn the_firmware_line_follows_the_launchers_rule() {
        let line = |files: &[&str]| firmware_line(|path| files.contains(&path));
        assert_eq!(line(&[]), 4);
        assert_eq!(line(&["/etc/init.d/z-nickel-hardware-status"]), 4);
        assert_eq!(line(&["/etc/init.d/display-init.sh", "/etc/init.d/z-nickel-hardware-status"]), 5);
        assert_eq!(line(&["/etc/init.d/display-init.sh"]), 6, "no hardware-status script");
        assert_eq!(
            line(&["/etc/init.d/display-init.sh", "/etc/init.d/z-nickel-hardware-status", "/run/kobo/udev/fifo"]),
            6
        );
    }

    #[test]
    fn scripts_get_the_module_interface_and_networks_for_the_firmware_line() {
        let (tools, onboard, verso) = (Path::new("/t"), Path::new("/mnt/onboard"), Path::new("/v/verso"));
        let env = |s: &Script, name: &str| s.env.iter().find(|(n, _)| *n == name).map(|(_, v)| v.clone());
        // (module, platform, INTERFACE, firmware) → interface, networks, -s
        for (module, platform, interface, firmware, want_if, conf, syslog) in [
            ("8189fs", "mx6sll-ntx", "eth0", 4, "eth0", "/etc/wpa_supplicant/wpa_supplicant.conf", "-s"),
            ("moal", "mx6ull-ntx", "wlan0", 4, "wlan0", "/etc/wpa_supplicant/wpa_supplicant.conf", "-s"),
            ("wlan_drv_gen4m", "mt8113t-ntx", "eth0", 4, "eth0", "/etc/wpa_supplicant/wpa_supplicant.conf", "-s"),
            ("wlan_drv_gen4m", "mt8113t-ntx", "eth0", 5, "wlan0", "/mnt/onboard/.kobo/wpa_supplicant.conf", ""),
            ("wlan_drv_gen4m", "mt8113t-ntx", "", 6, "wlan0", "/mnt/onboard/.kobo/wpa_supplicant.conf", ""),
        ] {
            let s = setup(&[("WIFI_MODULE", module), ("PLATFORM", platform), ("INTERFACE", interface)], firmware);
            let what = format!("{module} on FW {firmware}");
            let on = s.script(true, tools, onboard, verso).unwrap();
            assert_eq!(on.path, Path::new("/t/wifi-on.sh"), "{what}");
            assert_eq!(env(&on, "WIFI_MODULE").as_deref(), Some(module), "{what}");
            assert_eq!(env(&on, "PLATFORM").as_deref(), Some(platform), "{what}");
            assert_eq!(env(&on, "INTERFACE").as_deref(), Some(want_if), "{what}");
            assert_eq!(env(&on, "WPA_CONF").as_deref(), Some(conf), "{what}");
            assert_eq!(env(&on, "WPA_SYSLOG").as_deref(), Some(syslog), "{what}");
            assert_eq!(env(&on, "VERSO").as_deref(), Some("/v/verso"), "{what}");
            let off = s.script(false, tools, onboard, verso).unwrap();
            assert_eq!(off.path, Path::new("/t/wifi-off.sh"), "{what}");
            assert_eq!(env(&off, "INTERFACE").as_deref(), Some(want_if), "{what}");
            assert_eq!(env(&off, "WPA_CONF"), None, "{what}: off needs no networks");
        }
        // FW 4 without Nickel's INTERFACE.
        assert_eq!(setup(&[], 4).interface, "wlan0");
        // Without Nickel's environment nothing is loaded.
        assert!(setup(&[("PLATFORM", "mx6sll-ntx")], 4).script(true, tools, onboard, verso).is_err());
        assert!(setup(&[("WIFI_MODULE", "8189fs")], 4).script(false, tools, onboard, verso).is_err());
    }

    #[test]
    fn the_link_reads_from_the_interface_its_operstate_and_address() {
        assert_eq!(link(false, Some("up"), true), Link::Off, "no interface: off, whatever else says");
        assert_eq!(link(true, None, false), Link::Connecting);
        assert_eq!(link(true, Some("down\n"), true), Link::Connecting);
        assert_eq!(link(true, Some("dormant\n"), false), Link::Connecting, "still joining");
        assert_eq!(link(true, Some("up\n"), false), Link::Connecting, "no lease yet");
        assert_eq!(link(true, Some("up\n"), true), Link::Connected);
        assert_eq!(link(true, Some("unknown\n"), true), Link::Connected, "a driver without operstate");
        // On needs the interface up: MediaTek's stays after wifi-off.sh takes it down.
        assert!(interface_up(Some("0x1003\n")));
        assert!(!interface_up(Some("0x1002\n")), "down");
        assert!(!interface_up(None) && !interface_up(Some("")), "unreadable");
    }

    #[test]
    fn finds_devpts_in_the_mount_table() {
        let without = "rootfs / rootfs rw 0 0\nproc /proc proc rw 0 0\n/dev/mmcblk0p3 /mnt/onboard vfat rw 0 0\n";
        assert!(!devpts_mounted(without));
        assert!(devpts_mounted(&format!("{without}devpts /dev/pts devpts rw,mode=600 0 0\n")));
        assert!(!devpts_mounted("none /dev/pts tmpfs rw 0 0\n"), "something else at /dev/pts");
    }
}
