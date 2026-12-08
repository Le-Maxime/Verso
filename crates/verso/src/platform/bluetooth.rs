//! On-demand Bluetooth control. Amazon's `btfd` owns pairing and reconnects
//! remembered devices by itself after enabling; Verso only reads and changes
//! whether the radio is on.

use anyhow::Result;

/// Whether Bluetooth is on. None on a device without it, or when it can't be
/// read. One `lipc` call on the Kindle, so call it off the UI thread.
pub fn enabled() -> Option<bool> {
    imp::enabled()
}

/// Whether Bluetooth is on and not on its way off: it still reads as on while
/// the firmware has a switch off queued.
#[cfg(feature = "kindle")]
pub fn staying_on() -> bool {
    imp::staying_on()
}

/// Turns Bluetooth back on after an airplane-mode switch took it down;
/// `asked` is called once the switch on was sent.
#[cfg(feature = "kindle")]
pub fn bring_back(asked: &dyn Fn()) -> Result<()> {
    imp::bring_back(asked)
}

/// Turns Bluetooth on or off and waits until the device reports it, which
/// can take tens of seconds.
pub fn set_enabled(on: bool) -> Result<()> {
    imp::set_enabled(on)
}

#[cfg(feature = "kindle")]
mod imp {
    use anyhow::{Context, Result, ensure};
    use std::process::Command;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    const SERVICE: &str = "com.lab126.btfd";
    /// `btfd` queues switches: one sent right after turning on waits for its
    /// reconnect attempt, about 20 s with nothing paired (measured).
    const SETTLE_TIMEOUT: Duration = Duration::from_secs(30);

    /// How long to wait before reading `BTstate` again (a `lipc-get-prop`
    /// fork), `waited` into a wait: quick at first, where airplane mode takes
    /// Bluetooth down (about a second), slower through `btfd`'s long switches.
    fn settle_poll(waited: Duration) -> Duration {
        Duration::from_millis(match waited.as_secs() {
            0..2 => 250,
            2..10 => 500,
            _ => 1000,
        })
    }

    /// A switch off is waiting for `btfd`.
    static TURNING_OFF: AtomicBool = AtomicBool::new(false);

    pub fn staying_on() -> bool {
        !TURNING_OFF.load(Ordering::Relaxed) && enabled() == Some(true)
    }

    pub fn enabled() -> Option<bool> {
        let output = Command::new("lipc-get-prop").args(["-i", SERVICE, "BTstate"]).output().ok()?;
        if !output.status.success() {
            return None;
        }
        // 0 is off; 1 is on (measured). Anything higher counts as on.
        let state: u32 = std::str::from_utf8(output.stdout.trim_ascii()).ok()?.parse().ok()?;
        Some(state != 0)
    }

    pub fn bring_back(asked: &dyn Fn()) -> Result<()> {
        // Airplane mode takes Bluetooth down about a second after the switch
        // (measured). Until then it reads as on, and a switch on sent that
        // early is lost: Bluetooth ends up off. So wait for it to read off;
        // if it never does, ask anyway.
        let start = Instant::now();
        while enabled() == Some(true) && start.elapsed() < SETTLE_TIMEOUT {
            std::thread::sleep(settle_poll(start.elapsed()));
        }
        TURNING_OFF.store(false, Ordering::Relaxed);
        switch(true, asked)
    }

    pub fn set_enabled(on: bool) -> Result<()> {
        TURNING_OFF.store(!on, Ordering::Relaxed);
        let result = switch(on, &|| {});
        TURNING_OFF.store(false, Ordering::Relaxed);
        result
    }

    /// `asked`: called once `btfd` took the switch, before it's done.
    fn switch(on: bool, asked: &dyn Fn()) -> Result<()> {
        let value = if on { "1:1" } else { "0:1" };
        let output =
            Command::new("lipc-set-prop").args([SERVICE, "BTenable", value]).output().context("switching Bluetooth")?;
        ensure!(output.status.success(), "couldn't set {SERVICE} BTenable");
        asked();
        let start = Instant::now();
        while enabled() != Some(on) {
            ensure!(start.elapsed() < SETTLE_TIMEOUT, "Bluetooth didn't switch within {SETTLE_TIMEOUT:?}");
            std::thread::sleep(settle_poll(start.elapsed()));
        }
        Ok(())
    }
}

/// The simulated device has Bluetooth, off until switched.
#[cfg(not(feature = "kindle"))]
mod imp {
    use anyhow::Result;
    use std::sync::atomic::{AtomicBool, Ordering};

    static ENABLED: AtomicBool = AtomicBool::new(false);

    pub fn enabled() -> Option<bool> {
        Some(ENABLED.load(Ordering::Relaxed))
    }

    pub fn set_enabled(on: bool) -> Result<()> {
        ENABLED.store(on, Ordering::Relaxed);
        Ok(())
    }
}
