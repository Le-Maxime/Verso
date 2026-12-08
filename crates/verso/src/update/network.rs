//! Getting on the network: reading the Wi-Fi link and, in Automatic mode,
//! holding Wi-Fi.

use super::*;

impl Updates {
    pub(super) fn auto_wifi(&self) -> Option<&Keeper> {
        self.device.wifi.as_deref().filter(|k| k.auto())
    }

    /// Gets on the network for `reason`. In Automatic Wi-Fi mode, a hold
    /// kept until the work is done: `TurnOn` waits for a network, or until
    /// `cancelled` says so (then the error is for the caller to replace).
    pub(super) fn reach(
        &self,
        reach: Reach,
        reason: &'static str,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Option<Hold>, CheckError> {
        let Some(keeper) = self.auto_wifi() else { return self.wifi_ready().map(|()| None) };
        if reach == Reach::Connected {
            self.wifi_ready()?;
        }
        // Both wait: right after Wi-Fi joins, the address can be there
        // before the default route, and a request would fail.
        let hold = keeper.hold(reason);
        let deadline = Instant::now() + self.timeouts.wifi;
        loop {
            let slice = deadline.saturating_duration_since(Instant::now()).min(WIFI_POLL);
            match hold.wait_connected(slice) {
                Ok(()) => return Ok(Some(hold)),
                Err(wifi::Wait::TimedOut) if Instant::now() < deadline && !cancelled() => {}
                Err(e) => {
                    log::info!("{reason}: no Wi-Fi ({e:?})");
                    return Err(CheckError::NoConnection);
                }
            }
        }
    }

    /// Whether Wi-Fi is connected. When its state can't be read, the
    /// request itself will tell.
    pub(super) fn wifi_ready(&self) -> Result<(), CheckError> {
        match (self.device.link)() {
            Ok(Link::Off) => Err(CheckError::WifiOff),
            Ok(Link::Connecting) => Err(CheckError::NotConnected),
            Ok(Link::Connected) => Ok(()),
            Err(e) => {
                log::warn!("updates: reading Wi-Fi state: {e:#}");
                Ok(())
            }
        }
    }

    /// Gets on the network for a download other than an update's: in
    /// Automatic Wi-Fi mode, Wi-Fi stays on until the hold is dropped.
    pub(crate) fn reach_network(
        &self,
        reason: &'static str,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Option<Hold>, CheckError> {
        self.reach(Reach::TurnOn, reason, cancelled)
    }
}
