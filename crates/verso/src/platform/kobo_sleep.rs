//! Sleep and power-off on a Kobo, where Verso owns them (no powerd): the
//! power button's timing ([`PowerButton`]), the sleep state machine
//! ([`Sleeper`]) and Nickel's timeouts ([`Timeouts::from_conf`]). This part
//! is pure, so tests drive it with made-up times; `kobo/suspend.rs` does
//! what it asks for on the device. The sequence is KOReader's
//! (`frontend/device/kobo/device.lua`, `Kobo:suspend`), which matches
//! Nickel's:
//!
//! - A power button release before 2 s, closing the cover or the idle timer
//!   sends `Event::Sleep`. Once the sleep screen is on the panel
//!   ([`Sleeper::screen_shown`]), `state-extended` goes to 1, input is still
//!   read for 2 s (a press then wakes, not lost), then `sync` and `mem`
//!   suspend. A failed suspend (`EBUSY`) is tried again about 4 s later, as
//!   Nickel does.
//! - After each resume that the user didn't cause, a 15 s guard suspends
//!   again; after 20 such wakeups in a row it gives up and stays on the
//!   sleep screen until the user wakes it.
//! - On MediaTek the kernel hangs if it suspends while plugged in, so the
//!   sleep screen stays and the suspend waits for the unplug.
//! - Holding the button for 2 s powers off, once, after the sleep screen is
//!   up (it is the off screen).
//! - The idle timer doesn't run while the device is kept awake
//!   (`awake.rs`), and `postpone_sleep` restarts it; the button, the cover
//!   and the drawer's Sleep tile still put it to sleep.

use std::time::{Duration, Instant};

/// How long the power button is held to power off.
pub const HOLD_TO_POWER_OFF: Duration = Duration::from_secs(2);
/// Input is still read this long after `state-extended` goes to 1.
pub const SETTLE: Duration = Duration::from_secs(2);
/// After a failed suspend, the wait before preparing again (plus `SETTLE`,
/// about Nickel's 4 s).
pub const RETRY: Duration = Duration::from_secs(2);
/// A resume nobody asked for goes back to sleep after this.
pub const GUARD: Duration = Duration::from_secs(15);
/// Unexpected wakeups in a row before the guard gives up.
pub const GUARD_TRIES: u32 = 20;
/// While plugged in on MediaTek, how often to read the cable again.
pub const PLUGGED_RECHECK: Duration = Duration::from_secs(10);

/// What a Kobo's power button press means, by how long it is held.
#[derive(Debug, Default)]
pub struct PowerButton {
    down_at: Option<Instant>,
    /// The hold already powered off; its release does nothing.
    fired: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    /// Released before `HOLD_TO_POWER_OFF`: sleep or wake.
    Toggle,
    PowerOff,
}

impl PowerButton {
    pub fn down(&mut self, now: Instant) {
        // A second down (a release went missing) keeps the first time.
        if self.down_at.is_none() {
            self.down_at = Some(now);
            self.fired = false;
        }
    }

    pub fn up(&mut self) -> Option<Press> {
        let was_down = self.down_at.take().is_some();
        let fired = std::mem::take(&mut self.fired);
        (was_down && !fired).then_some(Press::Toggle)
    }

    /// When a held button powers off.
    pub fn deadline(&self) -> Option<Instant> {
        self.down_at.filter(|_| !self.fired).map(|at| at + HOLD_TO_POWER_OFF)
    }

    pub fn tick(&mut self, now: Instant) -> Option<Press> {
        let due = self.deadline().is_some_and(|d| now >= d);
        if due {
            self.fired = true;
        }
        due.then_some(Press::PowerOff)
    }
}

/// Nickel's sleep and power-off times, from `[PowerOptions]` in
/// `.kobo/Kobo/Kobo eReader.conf`. `None` is never.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timeouts {
    pub sleep: Option<Duration>,
    pub power_off: Option<Duration>,
}

impl Default for Timeouts {
    fn default() -> Self {
        Self { sleep: Some(Duration::from_secs(15 * 60)), power_off: Some(Duration::from_secs(3 * 24 * 3600)) }
    }
}

impl Timeouts {
    /// The key names are libnickel's (`PowerSettings::getAutoSleepMinutes`
    /// and `getAutoOffMinutes`, firmware 5.12). 0 is taken as Nickel's
    /// "Never"; a missing or unreadable value keeps the default.
    pub fn from_conf(conf: &str) -> Self {
        let mut t = Self::default();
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
            let Ok(minutes) = value.trim().parse::<u64>() else { continue };
            let time = (minutes > 0).then(|| Duration::from_secs(minutes * 60));
            match key.trim() {
                "AutoSleepMinutes" => t.sleep = time,
                "AutoOffMinutes" => t.power_off = time,
                _ => {}
            }
        }
        t
    }
}

/// What the backend does for the [`Sleeper`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Send `Event::Sleep`: the app draws the sleep screen.
    Sleep,
    /// Send `Event::Wake`.
    Wake,
    /// Write 1 to `state-extended` (and, `first` in this sleep, set the
    /// power-off alarm), then report with [`Sleeper::prepared`].
    Prepare {
        first: bool,
    },
    /// `sync` and suspend; report with [`Sleeper::suspended`].
    Suspend,
    /// Read whether the cable is plugged in; report with [`Sleeper::plugged`].
    ReadPlugged,
    PowerOff,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Awake,
    /// `Event::Sleep` went out; the sleep screen is being drawn.
    Drawing {
        power_off: bool,
    },
    /// `state-extended` is 1; suspend at `at`.
    Settling {
        at: Instant,
    },
    /// A suspend failed; prepare again at `at`.
    Retrying {
        at: Instant,
    },
    /// Resumed without the user; suspend again at `at`.
    Guard {
        at: Instant,
    },
    /// MediaTek, about to suspend: plugged in (or not read yet), so no
    /// suspend; read the cable again at `at`.
    Plugged {
        at: Instant,
    },
    /// The guard gave up, or powering off failed: stays on the sleep screen
    /// until the user wakes it.
    GaveUp,
    PoweringOff,
}

/// The sleep state machine. Every method takes the time, so tests can run
/// it without waiting.
#[derive(Debug)]
pub struct Sleeper {
    state: State,
    button: PowerButton,
    timeouts: Timeouts,
    /// MediaTek: never suspend while plugged in.
    mtk: bool,
    idle_since: Instant,
    /// Unexpected wakeups since the user last woke it.
    wakeups: u32,
    /// Whether the power-off alarm is set for this sleep.
    alarm_set: bool,
}

impl Sleeper {
    pub fn new(timeouts: Timeouts, mtk: bool, now: Instant) -> Self {
        Self {
            state: State::Awake,
            button: PowerButton::default(),
            timeouts,
            mtk,
            idle_since: now,
            wakeups: 0,
            alarm_set: false,
        }
    }

    pub fn state(&self) -> State {
        self.state
    }

    pub fn timeouts(&self) -> Timeouts {
        self.timeouts
    }

    pub fn awake(&self) -> bool {
        self.state == State::Awake
    }

    /// Whether the sleep screen is being drawn: the backend's next look at
    /// its events after `prepare_sleep` calls [`Self::screen_shown`].
    pub fn drawing(&self) -> bool {
        matches!(self.state, State::Drawing { .. })
    }

    /// Any input: the idle timer starts over.
    pub fn activity(&mut self, now: Instant) {
        self.idle_since = now;
    }

    pub fn power(&mut self, down: bool, now: Instant) -> Option<Action> {
        self.activity(now);
        if down {
            self.button.down(now);
            return None;
        }
        self.button.up().and_then(|_| self.toggle(now))
    }

    /// The cover closed (`true`) or opened.
    pub fn cover(&mut self, closed: bool, now: Instant) -> Option<Action> {
        self.activity(now);
        match (closed, self.awake()) {
            (true, true) => self.sleep(false),
            (false, false) if self.state != State::PoweringOff => self.wake(now),
            _ => None,
        }
    }

    /// The drawer's Sleep tile.
    pub fn sleep_tile(&mut self) -> Option<Action> {
        if self.awake() { self.sleep(false) } else { None }
    }

    /// The sleep screen is on the panel.
    pub fn screen_shown(&mut self, now: Instant) -> Option<Action> {
        match self.state {
            State::Drawing { power_off: true } => self.power_off(),
            State::Drawing { power_off: false } => self.try_suspend(now),
            _ => None,
        }
    }

    /// The result of `Action::Prepare`.
    pub fn prepared(&mut self, ok: bool, now: Instant) {
        self.alarm_set |= ok;
        self.state = if ok { State::Settling { at: now + SETTLE } } else { State::Retrying { at: now + RETRY } };
    }

    /// The result of `Action::Suspend`: `Err(())` when the kernel refused
    /// (`EBUSY`); `Ok(alarm_due)` after a resume, with whether the power-off
    /// alarm is what woke it.
    pub fn suspended(&mut self, result: Result<bool, ()>, now: Instant) -> Option<Action> {
        match result {
            Ok(true) => self.power_off(),
            Ok(false) => {
                self.state = State::Guard { at: now + GUARD };
                None
            }
            Err(()) => {
                self.state = State::Retrying { at: now + RETRY };
                None
            }
        }
    }

    /// Whether the cable is plugged in: read for `Action::ReadPlugged`, or
    /// told by a power event while asleep.
    pub fn plugged(&mut self, plugged: bool, now: Instant) -> Option<Action> {
        let waiting = matches!(
            self.state,
            State::Plugged { .. } | State::Settling { .. } | State::Retrying { .. } | State::Guard { .. }
        );
        if !self.mtk || !waiting {
            return None;
        }
        if plugged {
            self.state = State::Plugged { at: now + PLUGGED_RECHECK };
            return None;
        }
        match self.state {
            State::Plugged { .. } => Some(Action::Prepare { first: !self.alarm_set }),
            _ => None,
        }
    }

    /// The power-off command didn't run: stays asleep until the user wakes
    /// it.
    pub fn power_off_failed(&mut self) {
        self.state = State::GaveUp;
    }

    /// The next time [`Self::tick`] has something to do. `kept_awake` stops
    /// the idle timer.
    pub fn deadline(&self, kept_awake: bool) -> Option<Instant> {
        let state = match self.state {
            State::Awake if !kept_awake => self.timeouts.sleep.map(|t| self.idle_since + t),
            State::Settling { at } | State::Retrying { at } | State::Guard { at } | State::Plugged { at } => Some(at),
            _ => None,
        };
        [state, self.button.deadline()].into_iter().flatten().min()
    }

    pub fn tick(&mut self, now: Instant, kept_awake: bool) -> Option<Action> {
        if self.button.tick(now).is_some() {
            return match self.state {
                State::Awake => self.sleep(true),
                State::Drawing { .. } => {
                    self.state = State::Drawing { power_off: true };
                    None
                }
                State::PoweringOff => None,
                _ => self.power_off(),
            };
        }
        if self.deadline(kept_awake).is_none_or(|d| now < d) {
            return None;
        }
        match self.state {
            State::Awake => self.sleep(false),
            State::Settling { .. } => Some(Action::Suspend),
            State::Retrying { .. } => self.try_suspend(now),
            State::Guard { .. } => {
                self.wakeups += 1;
                if self.wakeups >= GUARD_TRIES {
                    log::warn!("{} unexpected wakeups in a row; staying on the sleep screen awake", self.wakeups);
                    self.state = State::GaveUp;
                    return None;
                }
                self.try_suspend(now)
            }
            State::Plugged { .. } => Some(Action::ReadPlugged),
            _ => None,
        }
    }

    fn toggle(&mut self, now: Instant) -> Option<Action> {
        match self.state {
            State::Awake => self.sleep(false),
            State::PoweringOff => None,
            _ => self.wake(now),
        }
    }

    fn sleep(&mut self, power_off: bool) -> Option<Action> {
        self.state = State::Drawing { power_off };
        self.alarm_set = false;
        Some(Action::Sleep)
    }

    fn wake(&mut self, now: Instant) -> Option<Action> {
        self.state = State::Awake;
        self.idle_since = now;
        self.wakeups = 0;
        Some(Action::Wake)
    }

    fn power_off(&mut self) -> Option<Action> {
        self.state = State::PoweringOff;
        Some(Action::PowerOff)
    }

    /// On MediaTek the cable is read first (`Self::plugged` goes on).
    fn try_suspend(&mut self, now: Instant) -> Option<Action> {
        if self.mtk {
            self.state = State::Plugged { at: now };
            return Some(Action::ReadPlugged);
        }
        Some(Action::Prepare { first: !self.alarm_set })
    }
}

#[cfg(test)]
mod tests;
