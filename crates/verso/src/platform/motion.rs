//! The motion sensor (Oasis line, Scribe 2): finding it, and turning its
//! orientation interrupts into screen turns for auto-rotate.
//!
//! Detection reads sysfs only (`/sys/class/input/event*/device/`), so the
//! startup path opens nothing: the sensor's name must be on a short known
//! list and report `ABS_X`, `ABS_Y` and `ABS_Z` without multitouch axes
//! (the touchscreen and the light sensor `max44009_als` report `EV_ABS`
//! too), and its interrupt device must report `ABS_PRESSURE`, which is what
//! auto-rotate reads.
//!
//! The Bosch driver's interrupt device (`bma_interrupt`) sends the chip's
//! own orientation as `ABS_PRESSURE`: 15 plus a 3-bit status (bits 0–1 the
//! direction, bit 2 face down), one event per turn. The Scribe 2's
//! `bma4xy_feature` is taken to send the same codes: KOReader reads every
//! Scribe and the Oasis 2 and 3 with one table. The chip blocks turns near
//! flat and on jolts and adds hysteresis, so Verso only maps the code
//! ([`orientation_for`]) and waits for it to hold ([`Follower`]). The
//! sensor's x/y/z stream stays off (Verso never writes `enable`); its sysfs
//! `value` file still reads live x y z without changing anything, which
//! catches a turn reported while the Kindle is being laid down
//! ([`is_flat`]). The `verso-motion` thread (`kindle/motion.rs`) and the
//! simulator's R key both feed codes through [`Follower`].

use std::time::{Duration, Instant};

use super::Orientation;

/// Accelerometers by input device name, as reports find them (Oasis 3,
/// Scribe 2).
pub const ACCELEROMETERS: &[&str] = &["bma2x2", "bma4xy_acc"];
/// Their interrupt devices (Bosch's orientation, flat and tap interrupts).
/// By name: the Scribe's pens report `ABS_PRESSURE` too.
pub const INTERRUPTS: &[&str] = &["bma_interrupt", "bma4xy_feature"];

pub const EV_KEY: u16 = 0x01;
pub const EV_REL: u16 = 0x02;
pub const EV_ABS: u16 = 0x03;
const ABS_X: u16 = 0x00;
const ABS_Y: u16 = 0x01;
const ABS_Z: u16 = 0x02;
/// The orientation interrupt on the Bosch driver's interrupt device.
pub const ABS_PRESSURE: u16 = 0x18;
const ABS_MT_POSITION_X: u16 = 0x35;

/// The bits below 64 of a sysfs `capabilities/*` file: hex words of the
/// kernel's `long` (`word_bits` wide), most significant first, leading zero
/// words left out. The Oasis 3's sensor reads "100 7": `ABS_MISC` and
/// `ABS_X`..`ABS_Z` on a 32-bit kernel.
pub fn capability_bits(text: &str, word_bits: u32) -> u64 {
    let mut bits = 0u64;
    for (i, word) in text.split_whitespace().rev().enumerate() {
        let shift = i as u32 * word_bits;
        if shift >= 64 {
            break;
        }
        bits |= u64::from_str_radix(word, 16).unwrap_or(0) << shift;
    }
    bits
}

/// The codes set in `bits`, lowest first.
pub fn codes(bits: u64) -> impl Iterator<Item = u16> {
    (0..64u16).filter(move |&code| bits & (1 << code) != 0)
}

/// Whether an input device named `name`, with these `EV_ABS` capability bits,
/// is a motion sensor Verso knows.
pub fn is_accelerometer(name: &str, abs: u64) -> bool {
    let has = |code: u16| abs & (1 << code) != 0;
    ACCELEROMETERS.contains(&name) && [ABS_X, ABS_Y, ABS_Z].into_iter().all(has) && !has(ABS_MT_POSITION_X)
}

/// Whether the device can auto-rotate: a known sensor, and an interrupt
/// device that reports orientation. Each is `(name, EV_ABS bits)`.
pub fn can_auto_rotate(sensor: Option<(&str, u64)>, interrupt: Option<(&str, u64)>) -> bool {
    sensor.is_some_and(|(name, abs)| is_accelerometer(name, abs))
        && interrupt.is_some_and(|(name, abs)| INTERRUPTS.contains(&name) && abs & (1 << ABS_PRESSURE) != 0)
}

/// "ABS_X", "REL_DIAL", or the numbers for codes without a name here.
pub fn event_name(kind: u16, code: u16) -> String {
    const ABS: [(u16, &str); 6] =
        [(0x00, "X"), (0x01, "Y"), (0x02, "Z"), (0x18, "PRESSURE"), (0x19, "DISTANCE"), (0x28, "MISC")];
    const REL: [&str; 10] = ["X", "Y", "Z", "RX", "RY", "RZ", "HWHEEL", "DIAL", "WHEEL", "MISC"];
    let named = match kind {
        EV_ABS => ABS.iter().find(|(c, _)| *c == code).map(|(_, name)| format!("ABS_{name}")),
        EV_REL => REL.get(code as usize).map(|name| format!("REL_{name}")),
        _ => None,
    };
    named.unwrap_or_else(|| match kind {
        EV_ABS => format!("ABS_{code:#04x}"),
        EV_REL => format!("REL_{code:#04x}"),
        EV_KEY => format!("KEY_{code}"),
        _ => format!("EV_{kind:#04x}:{code:#04x}"),
    })
}

/// The chip's orientation codes, 15 up. Inferred from the Oasis 3 probe
/// (upright, turned right, upside down, turned left) and Bosch's encoding;
/// 17 and 18 could still be swapped. 19–22 are the same four face down.
/// The Scribe 2's are KOReader's table, unchecked on the device.
const CODES: [(i32, Orientation); 4] = [
    (15, Orientation::Portrait),
    (16, Orientation::PortraitFlipped),
    (17, Orientation::Landscape),
    (18, Orientation::LandscapeFlipped),
];

/// The orientation an `ABS_PRESSURE` code asks for; `None` (keep the
/// current one) for face down and anything unknown.
pub fn orientation_for(code: i32) -> Option<Orientation> {
    CODES.iter().find(|(c, _)| *c == code).map(|&(_, o)| o)
}

/// The code the chip sends for `orientation` (the simulator's turns).
#[cfg_attr(not(feature = "desktop"), allow(dead_code))]
pub fn code_for(orientation: Orientation) -> i32 {
    CODES.iter().find(|(_, o)| *o == orientation).map_or(15, |&(c, _)| c)
}

/// Whether x y z (sysfs `value`) has the Kindle lying near flat: tilted
/// less than about 25° from level, so z holds most of the magnitude. Ratios,
/// so the range setting doesn't matter.
pub fn is_flat([x, y, z]: [i32; 3]) -> bool {
    // tan²(25°) ≈ 0.2174.
    let (x, y, z) = (i64::from(x), i64::from(y), i64::from(z));
    10_000 * (x * x + y * y) < 2_174 * z * z
}

/// Parses sysfs `value`: "97 -4 1018".
pub fn parse_xyz(text: &str) -> Option<[i32; 3]> {
    let mut parts = text.split_whitespace().map(|p| p.parse().ok());
    let xyz = [parts.next()??, parts.next()??, parts.next()??];
    Some(xyz)
}

/// Follows the chip's codes: a new orientation must hold for `DWELL`, a
/// later code restarts or cancels it, and when the time is up it's dropped
/// if the Kindle reads flat. Every code ends in one log line: applied,
/// dropped, superseded or kept.
#[derive(Debug, Default)]
pub struct Follower {
    /// The orientation last sent; `None` before the first reading.
    shown: Option<Orientation>,
    pending: Option<(i32, Orientation, Instant)>,
}

impl Follower {
    pub const DWELL: Duration = Duration::from_secs(1);

    /// The code when reading starts (launch, switching on, waking): applied
    /// at once, without the dwell.
    pub fn start(&mut self, code: i32, xyz: Option<[i32; 3]>) -> (Option<Orientation>, String) {
        self.pending = None;
        let to = orientation_for(code);
        self.shown = to.or(self.shown);
        (to, line(code, xyz, if to.is_some() { "applied at once" } else { "kept" }))
    }

    /// A code from the chip, with x y z read now (an I2C read, so only for
    /// a log line). Logs what it ended: a turn still waiting, or this code
    /// if it changes nothing.
    pub fn code(&mut self, code: i32, xyz: impl FnOnce() -> Option<[i32; 3]>, now: Instant) -> Vec<String> {
        let xyz = std::cell::LazyCell::new(xyz);
        let xyz = || *xyz;
        let mut lines = Vec::new();
        if let Some((old, _, _)) = self.pending.take() {
            lines.push(line(old, xyz(), "superseded"));
        }
        match orientation_for(code) {
            Some(to) if Some(to) != self.shown => self.pending = Some((code, to, now)),
            Some(_) => lines.push(line(code, xyz(), "kept: shown already")),
            None => lines.push(line(code, xyz(), "kept")),
        }
        lines
    }

    /// When the waiting turn's time is up.
    pub fn due(&self) -> Option<Instant> {
        self.pending.map(|(_, _, since)| since + Self::DWELL)
    }

    /// The waiting turn once it's due, unless x y z (read now) is flat.
    pub fn settle(&mut self, xyz: Option<[i32; 3]>, now: Instant) -> (Option<Orientation>, Option<String>) {
        if self.due().is_none_or(|due| now < due) {
            return (None, None);
        }
        let Some((code, to, _)) = self.pending.take() else { return (None, None) };
        if xyz.is_some_and(is_flat) {
            return (None, Some(line(code, xyz, "dropped: flat")));
        }
        self.shown = Some(to);
        (Some(to), Some(line(code, xyz, "applied")))
    }
}

/// "motion: code 17 (Landscape) x=1010 y=12 z=-40, applied".
fn line(code: i32, xyz: Option<[i32; 3]>, what: &str) -> String {
    let name = orientation_for(code).map_or_else(|| "face down or unknown".to_owned(), |o| format!("{o:?}"));
    let xyz = xyz.map_or_else(|| "no value".to_owned(), |[x, y, z]| format!("x={x} y={y} z={z}"));
    format!("motion: code {code} ({name}) {xyz}, {what}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use Orientation::*;

    #[test]
    fn detection_needs_the_sensor_and_its_orientation_interrupt() {
        // From the Oasis 3's /proc/bus/input/devices (32-bit kernel).
        let oasis = |name, abs| is_accelerometer(name, capability_bits(abs, 32));
        assert!(oasis("bma2x2", "100 7"));
        assert!(!oasis("cyttsp5_mt", "6608000 0"), "the touchscreen");
        assert!(!oasis("max44009_als", "100 0"), "the light sensor: ABS_MISC only");
        assert!(!oasis("bma_interrupt", "3000000"));
        // Multitouch axes rule a device out even with the sensor's name.
        assert!(!oasis("bma2x2", "6608000 7"));
        // A gamepad remote has X, Y and Z but isn't on the list.
        assert!(!oasis("Xbox Wireless Controller", "3f"));
        // A 64-bit kernel prints one word.
        assert!(is_accelerometer("bma2x2", capability_bits("10000000007", 64)));
        assert_eq!(capability_bits("100 7", 32), capability_bits("10000000007", 64));
        assert_eq!(codes(capability_bits("100 7", 32)).collect::<Vec<_>>(), [0, 1, 2, 0x28]);
        // Auto-rotate also needs the interrupt device with ABS_PRESSURE.
        let sensor = Some(("bma2x2", capability_bits("100 7", 32)));
        let interrupt = Some(("bma_interrupt", capability_bits("3000000", 32)));
        assert!(can_auto_rotate(sensor, interrupt));
        assert!(!can_auto_rotate(sensor, None), "a bma2x2 without its interrupt device");
        assert!(!can_auto_rotate(sensor, Some(("bma_interrupt", capability_bits("2000000", 32)))), "no ABS_PRESSURE");
        assert!(!can_auto_rotate(None, interrupt));
        // The Scribe 2's pair; its pens report ABS_PRESSURE but aren't an interrupt device.
        let scribe = Some(("bma4xy_acc", capability_bits("100 7", 32)));
        assert!(can_auto_rotate(scribe, Some(("bma4xy_feature", capability_bits("1000000", 32)))));
        assert!(!can_auto_rotate(scribe, Some(("WacomDigitizer", capability_bits("f000003", 32)))));
    }

    #[test]
    fn codes_map_to_orientations_and_others_keep_the_current_one() {
        let mapped: Vec<_> = (13..=23).map(orientation_for).collect();
        let (p, l, pf, lf) = (Some(Portrait), Some(Landscape), Some(PortraitFlipped), Some(LandscapeFlipped));
        assert_eq!(mapped, [None, None, p, pf, l, lf, None, None, None, None, None]);
        for o in Orientation::ALL {
            assert_eq!(orientation_for(code_for(o)), Some(o));
        }
        assert_eq!(parse_xyz("97 -4 1018\n"), Some([97, -4, 1018]));
        assert_eq!(parse_xyz("97 -4"), None);
    }

    #[test]
    fn a_turn_waits_a_second_and_is_dropped_when_flat() {
        let t0 = Instant::now();
        let at = |ms| t0 + Duration::from_millis(ms);
        // The probe's reading lying flat, and upright turned right.
        let (flat, upright) = (Some([97, -4, 1018]), Some([1010, 12, -40]));
        let mut f = Follower::default();
        assert_eq!(f.start(15, upright).0, Some(Portrait));
        // A turn superseded before the second is up isn't applied. Starting
        // to wait logs nothing, so x y z isn't read.
        assert!(f.code(17, || unreachable!("read for no log line"), at(0)).is_empty());
        assert_eq!(f.settle(upright, at(999)), (None, None));
        let lines = f.code(16, || upright, at(500));
        assert!(lines[0].ends_with("superseded"), "{lines:?}");
        assert_eq!(f.settle(upright, at(1000)).0, None, "the second restarted");
        assert_eq!(f.settle(upright, at(1500)).0, Some(PortraitFlipped));
        // Back where it is: nothing waits.
        assert!(f.code(17, || upright, at(2000)).is_empty());
        assert_eq!(f.code(16, || upright, at(2100)).len(), 2, "superseded, then kept");
        assert_eq!(f.due(), None);
        // Face down keeps the current one.
        assert_eq!(f.code(19, || upright, at(3000)).len(), 1);
        assert_eq!(f.due(), None);
        // Laid down: the chip's last turn is dropped.
        f.code(17, || upright, at(4000));
        let (turn, line) = f.settle(flat, at(5000));
        assert_eq!((turn, line.unwrap().ends_with("dropped: flat")), (None, true));
        f.code(17, || upright, at(6000));
        assert_eq!(f.settle(upright, at(7000)).0, Some(Landscape));
        // Without a reading, the turn is applied.
        f.code(15, || None, at(8000));
        assert_eq!(f.settle(None, at(9000)).0, Some(Portrait));
    }
}
