//! Writes a Kobo's light and runs its ramps (`kobo_light.rs` has the
//! rules). Brightness goes through `ioctl(/dev/ntx_io, 241, level)`, which
//! KOReader prefers for its latency, or the sysfs `brightness` file where
//! the model has one and the ioctl device is missing; warmth goes to the
//! mixer file. Only what changed is written.
//!
//! The ramp down before a suspend blocks (under a second; the device is
//! going to sleep anyway). The ramp up after a wake runs from `next_event`,
//! so the wake frame isn't held back.

use std::fs::File;
use std::io::Write;
use std::os::fd::AsRawFd;
use std::path::Path;
use std::time::Instant;

use super::super::Frontlight;
use super::super::kobo_light::{Ramp, Timing, mixer_path, mixer_value};
use super::super::kobo_profiles::{BRIGHTNESS, Brightness, Light, RANGE, Warmth};

/// ntx_io's frontlight ioctl.
const NTX_SET_LIGHT: libc::c_int = 241;

enum Output {
    Ioctl(File),
    Sysfs(&'static str),
}

pub struct FrontLight {
    output: Output,
    mixer: Option<(&'static str, Warmth)>,
    timing: Timing,
    /// The user's level.
    level: Frontlight,
    /// What the hardware was last given (`None`: not yet).
    hw_brightness: Option<u8>,
    hw_warmth: Option<u8>,
    ramp: Option<Ramp>,
}

impl FrontLight {
    /// The model's light, starting at `level` without writing it; `None`
    /// when nothing can set its brightness.
    pub fn open(light: &Light, mtk: bool, level: Frontlight) -> Option<Self> {
        let ioctl = File::options().write(true).open("/dev/ntx_io");
        let output = match (ioctl, light.brightness) {
            (Ok(f), _) => Output::Ioctl(f),
            (Err(_), Brightness::Sysfs) if Path::new(BRIGHTNESS).exists() => Output::Sysfs(BRIGHTNESS),
            (Err(e), _) => {
                log::warn!("light: /dev/ntx_io: {e}; no light control");
                return None;
            }
        };
        let mixer_path = mixer_path(light, |p| Path::new(p).exists());
        if light.warmth.is_some() && mixer_path.is_none() {
            log::warn!("light: no warmth mixer found");
        }
        let mixer = mixer_path.zip(light.warmth);
        let mut l = Self {
            output,
            mixer,
            timing: Timing::new(mixer_path, mtk),
            level,
            hw_brightness: None,
            hw_warmth: None,
            ramp: None,
        };
        l.level = l.clamp(level);
        Some(l)
    }

    /// For the session header.
    pub fn describe(&self) -> String {
        let brightness = match self.output {
            Output::Ioctl(_) => "ntx_io".to_owned(),
            Output::Sysfs(p) => p.to_owned(),
        };
        let mixer = match self.mixer {
            Some((path, w)) => format!("{path}{}", if w.inverted { " (inverted)" } else { "" }),
            None => "none".into(),
        };
        format!(
            "light: brightness {brightness}, warmth {mixer}, ramp step {:?}, off delay {:?}{}",
            self.timing.step,
            self.timing.off_delay,
            if self.timing.late_start { ", late start" } else { "" },
        )
    }

    fn clamp(&self, value: Frontlight) -> Frontlight {
        Frontlight {
            brightness: value.brightness.min(RANGE.brightness),
            warmth: self.mixer.map(|_| value.warmth.unwrap_or(0).min(RANGE.warmth)),
        }
    }

    pub fn level(&self) -> Frontlight {
        self.level
    }

    /// Sets the level now, ending any ramp.
    pub fn set(&mut self, value: Frontlight) {
        self.ramp = None;
        self.level = self.clamp(value);
        if let (Some(warmth), Some((path, w))) = (self.level.warmth, self.mixer)
            && self.hw_warmth != Some(warmth)
        {
            match write_value(path, mixer_value(&w, warmth)) {
                Ok(()) => self.hw_warmth = Some(warmth),
                Err(e) => log::warn!("light: writing warmth to {path}: {e}"),
            }
        }
        self.write_brightness(self.level.brightness);
    }

    fn write_brightness(&mut self, level: u8) {
        if self.hw_brightness == Some(level) {
            return;
        }
        let result = match &self.output {
            // SAFETY: a plain integer argument, as KOReader's kobolight passes it.
            Output::Ioctl(f) => {
                match unsafe { libc::ioctl(f.as_raw_fd(), NTX_SET_LIGHT as _, libc::c_int::from(level)) } {
                    -1 => Err(std::io::Error::last_os_error()),
                    _ => Ok(()),
                }
            }
            Output::Sysfs(path) => write_value(path, level),
        };
        match result {
            Ok(()) => self.hw_brightness = Some(level),
            Err(e) => log::warn!("light: setting brightness {level}: {e}"),
        }
    }

    /// Ramps the light off and waits for it (before a suspend).
    pub fn ramp_off(&mut self) {
        let from = self.hw_brightness.unwrap_or(self.level.brightness);
        if from == 0 {
            self.ramp = None;
            return;
        }
        let mut ramp = Ramp::down(from, self.timing, Instant::now());
        while let Some(due) = ramp.due() {
            std::thread::sleep(due.saturating_duration_since(Instant::now()));
            if let Some(level) = ramp.take_due(Instant::now()) {
                self.write_brightness(level);
            }
        }
        self.ramp = None;
    }

    /// Off at once (powering off).
    pub fn off(&mut self) {
        self.ramp = None;
        self.write_brightness(0);
    }

    /// Starts the ramp back up to the level after a wake; `run` steps it.
    pub fn ramp_on(&mut self) {
        if self.hw_brightness == Some(self.level.brightness) {
            return;
        }
        self.ramp = Some(Ramp::up(self.level.brightness, self.timing, Instant::now()));
        self.run(Instant::now());
    }

    /// When `run` has a step to write.
    pub fn due(&self) -> Option<Instant> {
        self.ramp.as_ref()?.due()
    }

    /// Writes the ramp's steps that are due.
    pub fn run(&mut self, now: Instant) {
        while let Some(level) = self.ramp.as_mut().and_then(|r| r.take_due(now)) {
            self.write_brightness(level);
        }
        if self.ramp.as_ref().is_some_and(|r| r.due().is_none()) {
            self.ramp = None;
        }
    }
}

fn write_value(path: &str, value: u8) -> std::io::Result<()> {
    File::options().write(true).open(path)?.write_all(value.to_string().as_bytes())
}
