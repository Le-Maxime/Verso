//! Battery and cable on a Kobo, where no powerd reports them: the battery's
//! sysfs folder and what its `status` means, and the kernel's uevents for
//! the cable. Pure, so tests run on the host; `kobo/uevent.rs` reads the
//! netlink socket and `kobo/mod.rs` turns these into events.
//!
//! - **Battery:** `/sys/class/power_supply/battery`, else `bd71827_bat`,
//!   else `mc13892_bat`, in KOReader's order (`frontend/device/kobo/device.lua`,
//!   automagic sysfs). Firmware 6.0 renamed `bd71827_bat` to `battery` on
//!   the MediaTek models; KOReader then read the missing file as charging and
//!   never suspended, so a status that can't be read counts as unplugged.
//! - **Plugged in** means a status of `Charging`, `Full` or `Not charging`.
//!   KOReader's `isChargingHW` is `status ~= "Discharging"` (matching the
//!   NTX `_Is_USB_plugged` ioctl), and older kernels report a full battery
//!   on a cable as `Not charging` (its `isChargedHW`), so that counts.
//! - **Cable:** a kernel uevent for `/devices/platform/usb_plug` (add or
//!   remove) is a cable carrying power, `/devices/platform/usb_host` a
//!   computer (koreader-base `input/input-kobo.h`). Only a computer opens
//!   the USB prompt.

use super::Battery;
use std::path::{Path, PathBuf};

/// The battery folder's names under `/sys/class/power_supply`, newest first.
pub const BATTERY_DIRS: [&str; 3] = ["battery", "bd71827_bat", "mc13892_bat"];

/// The battery's sysfs folder.
#[derive(Debug, PartialEq, Eq)]
pub struct BatteryFiles {
    dir: PathBuf,
}
impl BatteryFiles {
    /// The first of [`BATTERY_DIRS`] under `root` with a `capacity`.
    pub fn find(root: &Path) -> Option<Self> {
        BATTERY_DIRS
            .iter()
            .map(|name| root.join(name))
            .find(|dir| dir.join("capacity").exists())
            .map(|dir| Self { dir })
    }
    fn read(&self, name: &str) -> Option<String> {
        std::fs::read_to_string(self.dir.join(name)).ok().map(|s| s.trim().to_owned())
    }
    /// The level, and `charging` only while it charges (not full on a cable).
    pub fn battery(&self) -> Option<Battery> {
        let percent: i64 = self.read("capacity")?.parse().ok()?;
        let charging = self.read("status").as_deref() == Some("Charging");
        Some(Battery { percent: percent.clamp(0, 100) as u8, charging })
    }
    /// Whether a cable is plugged in, charging or not.
    pub fn plugged(&self) -> bool {
        matches!(self.read("status").as_deref(), Some("Charging" | "Full" | "Not charging"))
    }
    /// The folder and its files, for the log.
    pub fn describe(&self) -> String {
        let name = self.dir.file_name().map_or_else(Default::default, |n| n.to_string_lossy());
        let read = |file| self.read(file).unwrap_or_else(|| "?".to_owned());
        format!("{name} {}% {}", read("capacity"), read("status"))
    }
}

/// A cable uevent: `true` when it was plugged in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CableEvent {
    /// `usb_plug`: power on the cable, from a charger or a computer.
    Power(bool),
    /// `usb_host`: a computer.
    Computer(bool),
}

/// Reads a kernel uevent message (`add@/devpath`, then `KEY=value` lines,
/// each ending in a NUL). Messages from udev (`libudev` …) and other devices
/// give `None`.
pub fn parse_uevent(msg: &[u8]) -> Option<CableEvent> {
    let mut lines = msg.split(|&b| b == 0).filter(|l| !l.is_empty());
    let header = lines.next()?;
    if header.starts_with(b"libudev") || !header.windows(2).any(|w| w == b"@/") {
        return None;
    }
    let (mut action, mut devpath) = (None, None);
    for line in lines {
        if let Some(value) = line.strip_prefix(b"ACTION=") {
            action = Some(value);
        } else if let Some(value) = line.strip_prefix(b"DEVPATH=") {
            devpath = Some(value);
        }
    }
    let plugged = match action? {
        b"add" => true,
        b"remove" => false,
        _ => return None,
    };
    match devpath? {
        b"/devices/platform/usb_plug" => Some(CableEvent::Power(plugged)),
        b"/devices/platform/usb_host" => Some(CableEvent::Computer(plugged)),
        _ => None,
    }
}

/// Describes a kernel USB/power uevent that [`parse_uevent`] did not match,
/// for diagnosing models whose devpaths differ from the standard two.
pub fn unmatched_power_uevent(msg: &[u8]) -> Option<String> {
    if parse_uevent(msg).is_some() {
        return None;
    }
    let mut lines = msg.split(|&b| b == 0).filter(|l| !l.is_empty());
    let header = lines.next()?;
    if header.starts_with(b"libudev") || !header.windows(2).any(|w| w == b"@/") {
        return None;
    }
    let (mut action, mut devpath, mut subsystem) = (None, None, None);
    for line in lines {
        if let Some(value) = line.strip_prefix(b"ACTION=") {
            action = Some(value);
        } else if let Some(value) = line.strip_prefix(b"DEVPATH=") {
            devpath = Some(value);
        } else if let Some(value) = line.strip_prefix(b"SUBSYSTEM=") {
            subsystem = Some(value);
        }
    }
    let action = std::str::from_utf8(action?).ok()?;
    if !matches!(action, "add" | "remove" | "change") {
        return None;
    }
    let devpath = std::str::from_utf8(devpath?).ok()?;
    let subsystem = subsystem.and_then(|s| std::str::from_utf8(s).ok()).unwrap_or("");
    let relevant = matches!(subsystem, "power_supply" | "usb" | "udc")
        || devpath.contains("usb")
        || devpath.contains("power_supply")
        || devpath.contains("charger");
    relevant.then(|| format!("{action} {devpath} (subsystem={subsystem})"))
}

/// What the uevents have said about the cable. Nothing is known before the
/// first one: a cable already in at start reads as unplugged here, and the
/// battery's status covers it.
#[derive(Debug, Default)]
pub struct Cable {
    power: bool,
    computer: Option<bool>,
}
impl Cable {
    /// Notes an event; `Some(connected)` when it is about a computer.
    pub fn note(&mut self, event: CableEvent) -> Option<bool> {
        match event {
            CableEvent::Power(on) => {
                self.power = on;
                if !on {
                    // Without power there's no computer either, even if its
                    // own remove went missing.
                    self.computer = self.computer.map(|_| false);
                }
                None
            }
            CableEvent::Computer(on) => {
                self.computer = Some(on);
                self.power |= on;
                Some(on)
            }
        }
    }
    /// Events were lost (the socket overran): only the battery is trusted.
    pub fn forget(&mut self) {
        *self = Self::default();
    }
    /// Whether a computer is connected, once an event said so either way.
    pub fn computer(&self) -> Option<bool> {
        self.computer
    }
    pub fn plugged(&self) -> bool {
        self.power
    }
}

/// Whether to keep from suspending on MediaTek: either the battery or the
/// last uevent says a cable is in.
pub fn plugged(battery: Option<&BatteryFiles>, cable: &Cable) -> bool {
    battery.is_some_and(BatteryFiles::plugged) || cable.plugged()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn supply(root: &Path, name: &str, capacity: &str, status: &str) {
        let dir = root.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("capacity"), format!("{capacity}\n")).unwrap();
        std::fs::write(dir.join("status"), format!("{status}\n")).unwrap();
    }

    #[test]
    fn the_battery_folder_is_found_under_its_old_and_its_6_0_names() {
        let root = std::env::temp_dir().join(format!("verso-kobo-power-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(BatteryFiles::find(&root), None);
        // 5.x on a Mk. 9 or 10, and the charger supply is no battery.
        supply(&root, "mc13892_bat", "77", "Discharging");
        std::fs::create_dir_all(root.join("mc13892_charger")).unwrap();
        let files = BatteryFiles::find(&root).unwrap();
        assert_eq!(files.battery(), Some(Battery { percent: 77, charging: false }));
        assert!(!files.plugged());
        // A newer kernel's name comes first.
        supply(&root, "bd71827_bat", "51", "Charging");
        assert_eq!(BatteryFiles::find(&root).unwrap().describe(), "bd71827_bat 51% Charging");
        // 6.0's rename, and a folder without a capacity doesn't count.
        std::fs::create_dir_all(root.join("battery")).unwrap();
        assert_eq!(BatteryFiles::find(&root).unwrap().describe(), "bd71827_bat 51% Charging");
        std::fs::remove_dir_all(root.join("bd71827_bat")).unwrap();
        supply(&root, "battery", "100", "Full");
        let files = BatteryFiles::find(&root).unwrap();
        assert_eq!(files.describe(), "battery 100% Full");
        // Full on a cable is plugged but not charging; so is "Not charging".
        assert_eq!(files.battery(), Some(Battery { percent: 100, charging: false }));
        for (status, plugged) in [("Full", true), ("Not charging", true), ("Charging", true), ("Discharging", false)] {
            std::fs::write(root.join("battery/status"), format!("{status}\n")).unwrap();
            assert_eq!(files.plugged(), plugged, "{status}");
        }
        // A status that can't be read is unplugged, never charging.
        std::fs::remove_file(root.join("battery/status")).unwrap();
        assert!(!files.plugged());
        assert_eq!(files.battery(), Some(Battery { percent: 100, charging: false }));
        assert_eq!(files.describe(), "battery 100% ?");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn cable_uevents_tell_power_from_a_computer() {
        let msg = |action: &str, devpath: &str| {
            format!("{action}@{devpath}\0ACTION={action}\0DEVPATH={devpath}\0SUBSYSTEM=platform\0SEQNUM=1234\0")
                .into_bytes()
        };
        let plug = "/devices/platform/usb_plug";
        let host = "/devices/platform/usb_host";
        assert_eq!(parse_uevent(&msg("add", plug)), Some(CableEvent::Power(true)));
        assert_eq!(parse_uevent(&msg("remove", plug)), Some(CableEvent::Power(false)));
        assert_eq!(parse_uevent(&msg("add", host)), Some(CableEvent::Computer(true)));
        assert_eq!(parse_uevent(&msg("remove", host)), Some(CableEvent::Computer(false)));
        for other in [
            msg("change", plug),
            msg("add", "/devices/platform/usb_plug/extcon"),
            msg("add", "/devices/platform/soc/2184000.usb/ci_hdrc.0/usb1/1-1"),
            b"libudev\0ACTION=add\0DEVPATH=/devices/platform/usb_host\0".to_vec(),
            b"ACTION=add\0DEVPATH=/devices/platform/usb_host\0".to_vec(),
            Vec::new(),
        ] {
            assert_eq!(parse_uevent(&other), None, "{}", String::from_utf8_lossy(&other));
        }

        let mut cable = Cable::default();
        assert_eq!((cable.computer(), cable.plugged()), (None, false));
        // A charger: power only.
        assert_eq!(cable.note(CableEvent::Power(true)), None);
        assert_eq!((cable.computer(), cable.plugged()), (None, true));
        assert_eq!(cable.note(CableEvent::Power(false)), None);
        assert!(!cable.plugged());
        // A computer, whose own remove goes missing.
        cable.note(CableEvent::Power(true));
        assert_eq!(cable.note(CableEvent::Computer(true)), Some(true));
        cable.note(CableEvent::Power(false));
        assert_eq!((cable.computer(), cable.plugged()), (Some(false), false));
        // The MediaTek rule listens to either source.
        cable.note(CableEvent::Computer(true));
        assert!(plugged(None, &cable));
        cable.forget();
        assert!(!plugged(None, &cable));

        // Unmatched USB/power uevents are reported for diagnostics; matched or
        // unrelated ones are ignored.
        assert_eq!(unmatched_power_uevent(&msg("add", host)), None);
        assert_eq!(unmatched_power_uevent(&msg("add", "/devices/platform/backlight")), None);
        assert_eq!(
            unmatched_power_uevent(&msg("add", "/devices/platform/usb_plug/extcon")),
            Some("add /devices/platform/usb_plug/extcon (subsystem=platform)".to_owned())
        );
    }
}
