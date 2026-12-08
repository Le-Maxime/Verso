//! [`SshRecheck`]: when an incomplete SSH status is read again.

use super::*;

impl SshRecheck {
    pub fn new(now: Instant) -> Self {
        Self { read_at: now, until: now + SSH_RECHECK_FOR, on_wake: false }
    }

    /// Starts a fresh recheck window from `now` (after opening, a switch, or
    /// Wi-Fi changing).
    pub fn reset(&mut self, now: Instant) {
        self.read_at = now;
        self.until = now + SSH_RECHECK_FOR;
    }

    /// Marks that the device slept, so the next tick re-reads immediately
    /// and starts a fresh window.
    pub fn on_sleep(&mut self) {
        self.on_wake = true;
    }

    /// True while SSH is running with Wi-Fi on, no switch is pending, and
    /// either the address or hostname is still missing.
    pub fn incomplete(net: &NetState) -> bool {
        net.ssh.running
            && net.ssh_pending.is_none()
            && net.wifi == Some(true)
            && (net.ssh.address.is_none() || net.ssh.hostname.is_none())
    }

    /// Still re-reading an incomplete status (within the recheck window).
    pub fn active(&self, net: &NetState) -> bool {
        Self::incomplete(net) && self.read_at < self.until
    }

    /// When the next re-read is due, if any.
    pub fn due(&self, net: &NetState) -> Option<Instant> {
        if self.on_wake {
            return Some(self.read_at);
        }
        self.active(net).then(|| (self.read_at + SSH_RECHECK).min(self.until))
    }

    /// If a re-read is due at `now`, advances the state and returns true.
    pub fn take_due(&mut self, now: Instant, net: &NetState) -> bool {
        if std::mem::take(&mut self.on_wake) {
            self.reset(now);
            return true;
        }
        if self.due(net).is_some_and(|d| now >= d) {
            self.read_at = now;
            return true;
        }
        false
    }
}
