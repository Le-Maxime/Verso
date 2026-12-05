//! The light on a Kobo, where nothing reports or keeps it: the warmth
//! mixer's value, the ramps and their timing per model, and the levels
//! Nickel left. Pure, so tests run on the host; `kobo/light.rs` writes the
//! hardware and runs the ramps.
//!
//! Sources: KOReader's `frontend/device/kobo/powerd.lua`, `device.lua` and
//! `frontend/device/sysfs_light.lua` (master, 2026-12-05).
//!
//! - **Warmth** is 0..=10 on the mixer; an inverted mixer takes `10 - warmth`
//!   (`nl_inverted`).
//! - **Ramps.** Going to sleep, the brightness falls to three quarters of
//!   itself (rounded down) each step, then 0; waking, it climbs from 1 by
//!   half of itself (rounded up) each step, then to the level. Steps are
//!   25 ms apart without a warmth mixer and on MediaTek's LM3630A (which
//!   also starts late, away from the wake refresh), else back to back. The
//!   AW99703 ramps by itself and skips a queue that ends at 0, so its last
//!   step waits 0.5 s, and from 2 % or less it goes straight to the end.
//! - **Levels** can't be read back from the hardware, so Verso keeps its own
//!   (`Settings::light`). Before Verso has any, it starts from Nickel's
//!   `[PowerOptions]` `FrontLightLevel`, `FrontLightState` and
//!   `ColorSetting` (1500..=6400 K, warmest at 1500) in `Kobo eReader.conf`,
//!   else KOReader's 20 % and no warmth.

use super::Frontlight;
use super::kobo_profiles::{Light, MIXERS, Mixer, RANGE, Warmth};
use std::time::{Duration, Instant};

/// The AW99703 controller's mixer, which ramps by itself.
const AW99703: &str = MIXERS[0];
/// The LM3630A controller's mixer, which needs room between writes on
/// MediaTek.
const LM3630A: &str = MIXERS[1];

/// The level before Verso or Nickel says otherwise (KOReader's).
pub const DEFAULT: Frontlight = Frontlight { brightness: 20, warmth: Some(0) };

/// The mixer file for this light: its path, or the first of `MIXERS` that
/// `exists`. `None` without a mixer or when none is found.
pub fn mixer_path(light: &Light, exists: impl Fn(&str) -> bool) -> Option<&'static str> {
    match light.warmth?.mixer {
        Mixer::Path(path) => Some(path),
        Mixer::Probe => MIXERS.into_iter().find(|p| exists(p)),
    }
}

/// What the mixer takes for a warmth of 0..=10.
pub fn mixer_value(warmth: &Warmth, value: u8) -> u8 {
    let value = value.min(RANGE.warmth);
    if warmth.inverted { RANGE.warmth - value } else { value }
}

/// How a model's light ramps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timing {
    /// Between two steps.
    pub step: Duration,
    /// Added before the last step down.
    pub off_delay: Duration,
    /// The first step up waits one `step`.
    pub late_start: bool,
}

impl Timing {
    /// For a light with the given mixer (`mixer_path`), on MediaTek or not.
    pub fn new(mixer: Option<&str>, mtk: bool) -> Self {
        let lm3630a_mtk = mtk && mixer == Some(LM3630A);
        let step = if mixer.is_none() || lm3630a_mtk { Duration::from_millis(25) } else { Duration::ZERO };
        let off_delay = if mixer == Some(AW99703) { Duration::from_millis(500) } else { Duration::ZERO };
        Self { step, off_delay, late_start: lm3630a_mtk }
    }
}

/// A ramp's brightness steps and when each is due.
#[derive(Debug)]
pub struct Ramp {
    /// The level, and the wait before it, for each step left, last first.
    steps: Vec<(u8, Duration)>,
    due: Instant,
}

impl Ramp {
    /// From `from` down to 0.
    pub fn down(from: u8, timing: Timing, now: Instant) -> Self {
        let mut steps = Vec::new();
        let mut wait = Duration::ZERO;
        if timing.off_delay.is_zero() || from > 2 {
            let mut level = from;
            loop {
                level = (u16::from(level) * 3 / 4) as u8;
                if level == 0 {
                    break;
                }
                steps.push((level, wait));
                wait = timing.step;
            }
            wait += timing.off_delay;
        } else {
            wait = timing.step;
        }
        steps.push((0, wait));
        Self::new(steps, now)
    }

    /// From off up to `to`; nothing when `to` is 0.
    pub fn up(to: u8, timing: Timing, now: Instant) -> Self {
        let mut steps = Vec::new();
        let mut wait = if timing.late_start { timing.step } else { Duration::ZERO };
        if to > 0 {
            if timing.off_delay.is_zero() || to > 2 {
                let mut level = 1u8;
                while level < to {
                    steps.push((level, wait));
                    wait = timing.step;
                    level = level.saturating_add(level.div_ceil(2)).min(RANGE.brightness);
                }
            } else {
                wait = timing.step;
            }
            steps.push((to, wait));
        }
        Self::new(steps, now)
    }

    fn new(mut steps: Vec<(u8, Duration)>, now: Instant) -> Self {
        steps.reverse();
        let first = steps.last().map_or(Duration::ZERO, |s| s.1);
        Self { steps, due: now + first }
    }

    /// When the next step is due; `None` when the ramp is done.
    pub fn due(&self) -> Option<Instant> {
        (!self.steps.is_empty()).then_some(self.due)
    }

    /// The next level, once it is due.
    pub fn take_due(&mut self, now: Instant) -> Option<u8> {
        if now < self.due {
            return None;
        }
        let (level, _) = self.steps.pop()?;
        if let Some(&(_, wait)) = self.steps.last() {
            self.due = now + wait;
        }
        Some(level)
    }
}

/// The light Nickel left, from `Kobo eReader.conf`; `None` when it doesn't
/// say. `warmth`: the light has a mixer.
pub fn from_nickel(conf: &str, warmth: bool) -> Option<Frontlight> {
    let (mut level, mut on, mut color) = (None, None, None);
    let mut section = "";
    for line in conf.lines().map(str::trim) {
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            section = name;
            continue;
        }
        let Some((key, value)) = line.split_once('=') else { continue };
        if section != "PowerOptions" {
            continue;
        }
        let value = value.trim();
        match key.trim() {
            "FrontLightLevel" => level = value.parse::<u8>().ok().map(|l| l.min(RANGE.brightness)),
            "FrontLightState" => on = value.parse::<bool>().ok(),
            "ColorSetting" => color = value.parse::<u32>().ok(),
            _ => {}
        }
    }
    let brightness = if on == Some(false) { 0 } else { level? };
    // KOReader's warmth 0..=100 is `100 - (K - 1500) / 49`; the mixer's is a tenth.
    let warmth = warmth.then(|| {
        color.map_or(0, |k| {
            let cool = (k.clamp(1500, 6400) - 1500 + 245) / 490;
            RANGE.warmth - cool as u8
        })
    });
    Some(Frontlight { brightness, warmth })
}

#[cfg(test)]
mod tests {
    use super::super::kobo_profiles::{self, PROFILES};
    use super::*;

    fn profile(model: &str) -> &'static kobo_profiles::Profile {
        PROFILES.iter().find(|p| p.model == model).unwrap()
    }

    #[test]
    fn warmth_is_inverted_and_each_profile_finds_its_mixer() {
        for p in PROFILES {
            let Some(w) = p.light.warmth else {
                assert_eq!(p.model, "Kobo Nia (2020)");
                assert_eq!(mixer_path(&p.light, |_| true), None);
                continue;
            };
            assert_eq!((mixer_value(&w, 0), mixer_value(&w, 3), mixer_value(&w, 10)), (10, 7, 0), "{}", p.model);
            assert_eq!(mixer_value(&w, 40), 0, "clamped");
            assert!(mixer_path(&p.light, |path| path == MIXERS[2]).is_some(), "{}", p.model);
        }
        let plain = Warmth { mixer: Mixer::Path(LM3630A), inverted: false };
        assert_eq!(mixer_value(&plain, 3), 3);
        // The Libra 2's revisions differ: the first mixer that exists, in KOReader's order.
        let libra2 = &profile("Kobo Libra 2 (2021)").light;
        assert_eq!(mixer_path(libra2, |p| p != AW99703), Some(LM3630A));
        assert_eq!(mixer_path(libra2, |_| true), Some(AW99703));
        assert_eq!(mixer_path(libra2, |_| false), None);
        assert_eq!(mixer_path(&profile("Kobo Forma (2018)").light, |_| false), Some(MIXERS[2]));
    }

    #[test]
    fn ramp_timing_follows_the_controller() {
        let ms = Duration::from_millis;
        let timing = |model: &str| {
            let p = profile(model);
            Timing::new(mixer_path(&p.light, |_| true), p.family == kobo_profiles::Family::Mtk)
        };
        let quick = Timing { step: Duration::ZERO, off_delay: Duration::ZERO, late_start: false };
        assert_eq!(timing("Kobo Clara HD (2018)"), quick, "LM3630A on i.MX");
        assert_eq!(timing("Kobo Forma (2018)"), quick);
        assert_eq!(timing("Kobo Clara BW (2024)"), Timing { step: ms(25), late_start: true, ..quick });
        assert_eq!(timing("Kobo Elipsa 2E (2023)"), Timing { off_delay: ms(500), ..quick });
        assert_eq!(timing("Kobo Libra 2 (2021)"), Timing { off_delay: ms(500), ..quick }, "AW99703 found");
        assert_eq!(timing("Kobo Nia (2020)"), Timing { step: ms(25), ..quick }, "no mixer");
    }

    /// The levels and the wait before each.
    fn run(mut ramp: Ramp, start: Instant) -> Vec<(u8, u64)> {
        let mut out = Vec::new();
        let mut last = start;
        while let Some(due) = ramp.due() {
            assert_eq!(ramp.take_due(due - Duration::from_millis(1)), None, "not before it is due");
            out.push((ramp.take_due(due).unwrap(), (due - last).as_millis() as u64));
            last = due;
        }
        out
    }

    #[test]
    fn ramps_step_like_koreader() {
        let now = Instant::now();
        let ms = Duration::from_millis;
        let quick = Timing { step: Duration::ZERO, off_delay: Duration::ZERO, late_start: false };
        let levels = |steps: Vec<(u8, u64)>| steps.into_iter().map(|s| s.0).collect::<Vec<_>>();
        assert_eq!(levels(run(Ramp::down(100, quick, now), now)), [75, 56, 42, 31, 23, 17, 12, 9, 6, 4, 3, 2, 1, 0]);
        assert_eq!(levels(run(Ramp::up(100, quick, now), now)), [1, 2, 3, 5, 8, 12, 18, 27, 41, 62, 93, 100]);
        assert_eq!(levels(run(Ramp::up(1, quick, now), now)), [1]);
        assert_eq!(run(Ramp::up(0, quick, now), now), []);
        assert_eq!(run(Ramp::down(1, quick, now), now), [(0, 0)]);
        // 25 ms steps; the AW99703's last step down waits 0.5 s more, and
        // from 2 % or less it goes straight to the end.
        let slow = Timing { step: ms(25), ..quick };
        assert_eq!(run(Ramp::down(8, slow, now), now), [(6, 0), (4, 25), (3, 25), (2, 25), (1, 25), (0, 25)]);
        let aw = Timing { off_delay: ms(500), ..slow };
        assert_eq!(run(Ramp::down(5, aw, now), now), [(3, 0), (2, 25), (1, 25), (0, 525)]);
        assert_eq!(run(Ramp::down(2, aw, now), now), [(0, 25)]);
        assert_eq!(run(Ramp::up(2, aw, now), now), [(2, 25)]);
        let late = Timing { late_start: true, ..slow };
        assert_eq!(run(Ramp::up(4, late, now), now), [(1, 25), (2, 25), (3, 25), (4, 25)]);
    }

    #[test]
    fn nickels_light_is_read_from_power_options() {
        let conf = "[PowerOptions]\nFrontLightLevel=35\nFrontLightState=true\nColorSetting=1500\n[Other]\nFrontLightLevel=90\n";
        assert_eq!(from_nickel(conf, true), Some(Frontlight { brightness: 35, warmth: Some(10) }));
        assert_eq!(from_nickel(conf, false), Some(Frontlight { brightness: 35, warmth: None }), "no mixer");
        let cool = "[PowerOptions]\nFrontLightLevel=35\nColorSetting=6400\n";
        assert_eq!(from_nickel(cool, true), Some(Frontlight { brightness: 35, warmth: Some(0) }));
        let mid = "[PowerOptions]\nFrontLightLevel=35\nColorSetting=3950\n";
        assert_eq!(from_nickel(mid, true), Some(Frontlight { brightness: 35, warmth: Some(5) }));
        let off = "[PowerOptions]\nFrontLightLevel=35\nFrontLightState=false\n";
        assert_eq!(from_nickel(off, true), Some(Frontlight { brightness: 0, warmth: Some(0) }));
        assert_eq!(from_nickel("[PowerOptions]\nAutoSleepMinutes=5\n", true), None);
    }
}
