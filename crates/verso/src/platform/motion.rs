//! The motion sensor (Oasis line): finding it, and logging its raw events
//! for the probe that tells what its axes and its interrupt device mean.
//! Nothing turns the screen from it yet.
//!
//! Detection reads sysfs only (`/sys/class/input/event*/device/`), so the
//! startup path opens nothing: the device's name must be on a short known
//! list, and it must report `ABS_X`, `ABS_Y` and `ABS_Z` without
//! multitouch axes (the touchscreen and the light sensor `max44009_als`
//! report `EV_ABS` too). The `verso-motion` thread (`kindle/motion.rs`)
//! reads the sensor and its interrupt device only while the developer
//! setting `Settings::log_motion` is on, never grabs them, and turns their
//! events into log lines through `Log`.

use std::collections::BTreeMap;
use std::fmt::Write;
use std::time::{Duration, Instant};

/// Accelerometers by input device name, as reports find them.
pub const ACCELEROMETERS: &[&str] = &["bma2x2"];
/// Their interrupt devices (Bosch's orientation, flat and tap interrupts),
/// whose events the probe is to explain.
pub const INTERRUPTS: &[&str] = &["bma_interrupt"];

pub const EV_SYN: u16 = 0x00;
pub const EV_KEY: u16 = 0x01;
pub const EV_REL: u16 = 0x02;
pub const EV_ABS: u16 = 0x03;
const SYN_REPORT: u16 = 0;
const SYN_DROPPED: u16 = 3;
const ABS_X: u16 = 0x00;
const ABS_Y: u16 = 0x01;
const ABS_Z: u16 = 0x02;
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

/// One device's raw events as log lines, at most one every `EVERY`: the
/// latest value of each absolute axis seen so far, the other events since
/// the last line (relative ones don't keep a value), and how many reports
/// (`SYN_REPORT`) came in since, over how long, which gives the rate.
pub struct Log {
    name: String,
    abs: BTreeMap<u16, i32>,
    other: BTreeMap<(u16, u16), i32>,
    reports: u32,
    dropped: u32,
    /// The last line, or when logging started.
    since: Instant,
    logged: bool,
    total: u64,
}

impl Log {
    /// Two devices stay within about 10 lines a second.
    pub const EVERY: Duration = Duration::from_millis(200);

    /// `abs`: the axes' values when logging starts (`EVIOCGABS`).
    pub fn new(name: &str, abs: impl IntoIterator<Item = (u16, i32)>, now: Instant) -> Self {
        Self {
            name: name.to_owned(),
            abs: abs.into_iter().collect(),
            other: BTreeMap::new(),
            reports: 0,
            dropped: 0,
            since: now,
            logged: false,
            total: 0,
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// Reports since logging started.
    pub fn total(&self) -> u64 {
        self.total
    }

    /// The axes' values, "ABS_X=12 ABS_Y=-1020".
    pub fn state(&self) -> String {
        let mut text = String::new();
        for (code, value) in &self.abs {
            let _ = write!(text, "{}{}={value}", if text.is_empty() { "" } else { " " }, event_name(EV_ABS, *code));
        }
        text
    }

    /// Takes one event; a line when a report ends and the last line is
    /// `EVERY` old.
    pub fn event(&mut self, kind: u16, code: u16, value: i32, now: Instant) -> Option<String> {
        match (kind, code) {
            (EV_SYN, SYN_REPORT) => {
                self.reports += 1;
                self.total += 1;
                return self.line(now);
            }
            (EV_SYN, SYN_DROPPED) => self.dropped += 1,
            (EV_SYN, _) => {}
            (EV_ABS, _) => {
                self.abs.insert(code, value);
            }
            _ => {
                self.other.insert((kind, code), value);
            }
        }
        None
    }

    /// When reports held back may be logged, if there are any.
    pub fn due(&self) -> Option<Instant> {
        (self.reports + self.dropped > 0).then(|| if self.logged { self.since + Self::EVERY } else { self.since })
    }

    /// The line for reports held back, once it's due.
    pub fn flush(&mut self, now: Instant) -> Option<String> {
        self.line(now)
    }

    fn line(&mut self, now: Instant) -> Option<String> {
        if self.due().is_none_or(|due| now < due) {
            return None;
        }
        let mut line = format!("motion {}: {}", self.name, self.state());
        for ((kind, code), value) in std::mem::take(&mut self.other) {
            let _ = write!(line, " {}={value}", event_name(kind, code));
        }
        let secs = now.duration_since(self.since).as_secs_f32();
        let _ = write!(line, ", {} reports in {secs:.2} s", self.reports);
        if self.dropped > 0 {
            let _ = write!(line, ", {} dropped", self.dropped);
        }
        (self.reports, self.dropped, self.since, self.logged) = (0, 0, now, true);
        Some(line)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detection_takes_the_sensor_and_not_other_abs_devices() {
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
    }

    #[test]
    fn the_log_holds_lines_back_without_losing_reports() {
        let t0 = Instant::now();
        let ms = |n| t0 + Duration::from_millis(n);
        let mut log = Log::new("bma2x2", [(ABS_X, 0), (ABS_Y, 0), (ABS_Z, 1024)], t0);
        assert_eq!(log.state(), "ABS_X=0 ABS_Y=0 ABS_Z=1024");
        log.event(EV_ABS, ABS_X, 12, ms(10));
        // The first report is logged at once.
        assert_eq!(
            log.event(EV_SYN, SYN_REPORT, 0, ms(10)).as_deref(),
            Some("motion bma2x2: ABS_X=12 ABS_Y=0 ABS_Z=1024, 1 reports in 0.01 s")
        );
        // Within EVERY, reports wait for a line…
        for n in 1..=3 {
            log.event(EV_ABS, ABS_Y, -n, ms(10 + 50 * n as u64));
            assert_eq!(log.event(EV_SYN, SYN_REPORT, 0, ms(10 + 50 * n as u64)), None);
        }
        log.event(EV_REL, 7, 3, ms(190));
        log.event(EV_SYN, SYN_DROPPED, 0, ms(190));
        assert_eq!(log.due(), Some(ms(210)));
        assert_eq!(log.flush(ms(200)), None);
        // …which comes when it's due, even with no report after them.
        assert_eq!(
            log.flush(ms(210)).as_deref(),
            Some("motion bma2x2: ABS_X=12 ABS_Y=-3 ABS_Z=1024 REL_DIAL=3, 3 reports in 0.20 s, 1 dropped")
        );
        assert_eq!((log.due(), log.flush(ms(500)), log.total()), (None, None, 4));
    }
}
