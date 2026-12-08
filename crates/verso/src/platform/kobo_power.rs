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
//! - **Charger:** every `power_supply` folder whose `type` is `Mains` or
//!   `USB` and that has an `online` file (`bd71827_ac` on a Clara BW);
//!   `online` 1 in any of them is plugged in. Found by type rather than by
//!   name because the names differ by PMIC; KOReader isn't vendored here, so
//!   whether it reads these files is unchecked.
//! - **Cable:** a kernel uevent for `/devices/platform/usb_plug` (add or
//!   remove) is a cable carrying power, `/devices/platform/usb_host` a
//!   computer (koreader-base `input/input-kobo.h`). Only a computer opens
//!   the USB prompt.
//! - **Plugged, for the MediaTek suspend rule** ([`plugged`]), is read from
//!   the hardware at each recheck, in this order: a battery status that
//!   means plugged, then a charger `online` 1, then a cable uevent younger
//!   than [`UEVENT_GRACE`] (sysfs can lag the event, and a suspend while
//!   plugged hangs the kernel). Past that, if either file could be read,
//!   it's unplugged: a remembered uevent once kept a Clara BW awake all
//!   night after its remove never came. Only when neither file can be read
//!   (no battery or charger folder, no `status`) does the last uevent decide.

use super::Battery;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// How long a cable uevent counts as plugged before sysfs agrees.
pub const UEVENT_GRACE: Duration = Duration::from_secs(10);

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
        self.plugged_status() == Some(true)
    }
    /// [`Self::plugged`], or `None` when the status can't be read.
    fn plugged_status(&self) -> Option<bool> {
        self.read("status").map(|s| matches!(s.as_str(), "Charging" | "Full" | "Not charging"))
    }
    /// The folder and its files, for the log.
    pub fn describe(&self) -> String {
        let name = self.dir.file_name().map_or_else(Default::default, |n| n.to_string_lossy());
        let read = |file| self.read(file).unwrap_or_else(|| "?".to_owned());
        format!("{name} {}% {}", read("capacity"), read("status"))
    }
}

/// The charger supplies: the `Mains` and `USB` folders with an `online`.
#[derive(Debug, PartialEq, Eq)]
pub struct ChargerFiles {
    dirs: Vec<PathBuf>,
}
impl ChargerFiles {
    /// Every charger folder under `root`, by name; `None` when there's none.
    pub fn find(root: &Path) -> Option<Self> {
        let mut dirs: Vec<PathBuf> = std::fs::read_dir(root)
            .ok()?
            .flatten()
            .map(|entry| entry.path())
            .filter(|dir| {
                let kind = std::fs::read_to_string(dir.join("type")).unwrap_or_default();
                matches!(kind.trim(), "Mains" | "USB") && dir.join("online").exists()
            })
            .collect();
        dirs.sort();
        (!dirs.is_empty()).then_some(Self { dirs })
    }
    fn online_of(dir: &Path) -> Option<bool> {
        Some(std::fs::read_to_string(dir.join("online")).ok()?.trim() == "1")
    }
    /// Whether any charger is online; `None` when no `online` can be read.
    pub fn online(&self) -> Option<bool> {
        self.dirs.iter().filter_map(|dir| Self::online_of(dir)).reduce(|a, b| a || b)
    }
    /// The folders and their `online`, for the log.
    pub fn describe(&self) -> String {
        let one = |dir: &PathBuf| {
            let name = dir.file_name().map_or_else(Default::default, |n| n.to_string_lossy());
            let online = Self::online_of(dir).map_or("?", |on| if on { "1" } else { "0" });
            format!("{name} online {online}")
        };
        self.dirs.iter().map(one).collect::<Vec<_>>().join(", ")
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
    /// When `power` last went on, for [`UEVENT_GRACE`].
    power_at: Option<Instant>,
    computer: Option<bool>,
}
impl Cable {
    /// Notes an event; `Some(connected)` when it is about a computer.
    pub fn note(&mut self, event: CableEvent, now: Instant) -> Option<bool> {
        match event {
            CableEvent::Power(on) => {
                self.set_power(on, now);
                if !on {
                    // Without power there's no computer either, even if its
                    // own remove went missing.
                    self.computer = self.computer.map(|_| false);
                }
                None
            }
            CableEvent::Computer(on) => {
                self.computer = Some(on);
                // A computer's remove is the cable's too, even if the
                // `usb_plug` remove never comes.
                if on || self.power {
                    self.set_power(on, now);
                }
                Some(on)
            }
        }
    }
    fn set_power(&mut self, on: bool, now: Instant) {
        self.power = on;
        self.power_at = on.then_some(now);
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
    /// Plugged by an event younger than [`UEVENT_GRACE`].
    fn fresh(&self, now: Instant) -> bool {
        self.power_at.is_some_and(|at| now.saturating_duration_since(at) < UEVENT_GRACE)
    }
}

/// What decided [`plugged`], for the log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PluggedBy {
    /// The battery's `status` says plugged.
    BatteryStatus,
    /// Unplugged: neither file says plugged and no uevent is recent.
    Sysfs,
    /// A charger's `online` 1 while the battery said otherwise.
    ChargerOnline,
    /// A cable uevent younger than [`UEVENT_GRACE`].
    RecentUevent,
    /// Neither file could be read: the last uevent.
    Uevent,
}
impl std::fmt::Display for PluggedBy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::BatteryStatus => "battery status",
            Self::Sysfs => "battery status and charger online",
            Self::ChargerOnline => "charger online",
            Self::RecentUevent => "recent cable event",
            Self::Uevent => "cable event, no sysfs",
        })
    }
}

/// Whether to keep from suspending on MediaTek, and what decided it; the
/// order is in the module comment.
pub fn plugged(
    battery: Option<&BatteryFiles>,
    charger: Option<&ChargerFiles>,
    cable: &Cable,
    now: Instant,
) -> (bool, PluggedBy) {
    let status = battery.and_then(BatteryFiles::plugged_status);
    let online = charger.and_then(ChargerFiles::online);
    if status == Some(true) {
        (true, PluggedBy::BatteryStatus)
    } else if online == Some(true) {
        (true, PluggedBy::ChargerOnline)
    } else if cable.fresh(now) {
        (true, PluggedBy::RecentUevent)
    } else if status.is_some() || online.is_some() {
        (false, PluggedBy::Sysfs)
    } else {
        (cable.plugged(), PluggedBy::Uevent)
    }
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

        let now = Instant::now();
        let mut cable = Cable::default();
        assert_eq!((cable.computer(), cable.plugged()), (None, false));
        // A charger: power only.
        assert_eq!(cable.note(CableEvent::Power(true), now), None);
        assert_eq!((cable.computer(), cable.plugged()), (None, true));
        assert_eq!(cable.note(CableEvent::Power(false), now), None);
        assert!(!cable.plugged());
        // A computer, whose own remove goes missing.
        cable.note(CableEvent::Power(true), now);
        assert_eq!(cable.note(CableEvent::Computer(true), now), Some(true));
        cable.note(CableEvent::Power(false), now);
        assert_eq!((cable.computer(), cable.plugged()), (Some(false), false));
        // A computer whose `usb_plug` remove goes missing: its own clears power.
        cable.note(CableEvent::Computer(true), now);
        assert_eq!(cable.note(CableEvent::Computer(false), now), Some(false));
        assert!(!cable.plugged());

        // Unmatched USB/power uevents are reported for diagnostics; matched or
        // unrelated ones are ignored.
        assert_eq!(unmatched_power_uevent(&msg("add", host)), None);
        assert_eq!(unmatched_power_uevent(&msg("add", "/devices/platform/backlight")), None);
        assert_eq!(
            unmatched_power_uevent(&msg("add", "/devices/platform/usb_plug/extcon")),
            Some("add /devices/platform/usb_plug/extcon (subsystem=platform)".to_owned())
        );
    }
    #[test]
    fn sysfs_decides_plugged_over_a_remembered_uevent() {
        let root = std::env::temp_dir().join(format!("verso-kobo-charger-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        supply(&root, "bd71827_bat", "86", "Discharging");
        let ac = root.join("bd71827_ac");
        std::fs::create_dir_all(&ac).unwrap();
        std::fs::write(ac.join("type"), "Mains\n").unwrap();
        std::fs::write(ac.join("online"), "0\n").unwrap();
        // A battery's folder is no charger.
        std::fs::write(root.join("bd71827_bat/type"), "Battery\n").unwrap();
        let battery = BatteryFiles::find(&root).unwrap();
        let charger = ChargerFiles::find(&root).unwrap();
        assert_eq!(charger.describe(), "bd71827_ac online 0");
        let (b, c) = (Some(&battery), Some(&charger));
        let now = Instant::now();
        let later = now + UEVENT_GRACE;

        // The Clara BW: an add whose remove never came. Fresh, it holds
        // while sysfs catches up; past the grace, sysfs says unplugged.
        let mut cable = Cable::default();
        cable.note(CableEvent::Power(true), now);
        assert_eq!(plugged(b, c, &cable, now), (true, PluggedBy::RecentUevent));
        assert_eq!(plugged(b, c, &cable, later), (false, PluggedBy::Sysfs));
        // Without any sysfs file, the last uevent is all there is.
        assert_eq!(plugged(None, None, &cable, later), (true, PluggedBy::Uevent));
        // A real cable: the charger online, or the battery charging.
        std::fs::write(ac.join("online"), "1\n").unwrap();
        assert_eq!(plugged(b, c, &Cable::default(), later), (true, PluggedBy::ChargerOnline));
        std::fs::write(ac.join("online"), "0\n").unwrap();
        std::fs::write(root.join("bd71827_bat/status"), "Charging\n").unwrap();
        assert_eq!(plugged(b, c, &Cable::default(), later), (true, PluggedBy::BatteryStatus));
        std::fs::remove_dir_all(&root).unwrap();
    }
}
