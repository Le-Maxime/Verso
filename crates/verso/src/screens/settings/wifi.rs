//! Settings' Wi-Fi and SSH rows: the keeper's status, the pending switches,
//! re-reading the SSH status while Wi-Fi connects, and the notes under both.
use std::time::{Duration, Instant};

use crate::platform::{ssh, wifi};

use super::SystemSettings;

/// While SSH is on but Wi-Fi hasn't connected yet (it takes up to about a
/// minute after the Kindle wakes), the SSH row re-reads the status this
/// often…
pub(super) const SSH_RECHECK: Duration = Duration::from_secs(2);
/// …for at most this long after Settings opens, a toggle or a wake.
pub(super) const SSH_RECHECK_FOR: Duration = Duration::from_secs(90);

impl SystemSettings {
    /// Takes the keeper's status, and puts the toggle back where it says.
    /// True if the status changed.
    pub(super) fn sync_wifi(&mut self) -> bool {
        let status = self.store.wifi().status();
        let changed = status != self.wifi_status;
        let was = self.wifi;
        self.wifi_status = status;
        self.wifi = status.enabled();
        self.wifi_toggle.on = self.wifi_pending.unwrap_or(wifi_switch_on(&status));
        self.wifi_toggle.enabled = self.wifi.is_some();
        self.wifi_auto_toggle.on = status.auto;
        self.wifi_auto_toggle.enabled = self.store.wifi().auto_available();
        if self.wifi != was {
            self.read_ssh();
            self.ssh_recheck_until = self.ssh_read_at + SSH_RECHECK_FOR;
        }
        changed
    }

    /// A switch is asked for or running.
    pub(super) fn wifi_switching(&self) -> Option<bool> {
        self.wifi_pending.or(self.wifi_status.pending)
    }

    pub(super) fn wifi_note(&self) -> &'static str {
        match (self.wifi_switching(), self.wifi) {
            (Some(true), _) => "Turning on…",
            (Some(false), _) => "Turning off…",
            (None, None) if self.wifi_status.reading => "Checking Wi-Fi…",
            (None, Some(true)) if self.wifi_status.manual => "On until the Kindle sleeps, then Auto.",
            (None, Some(true)) if self.wifi_status.auto => "Auto. On while something needs it.",
            (None, Some(false)) if self.wifi_status.auto => "Auto. Off until something needs it.",
            (None, Some(true)) if self.ssh.running => "On. Turning Wi-Fi off also stops SSH.",
            (None, Some(true)) => "On. Uses networks saved in Kindle settings.",
            (None, Some(false)) => "Off. Turn on to use a saved Wi-Fi network.",
            (None, None) => "Couldn't read Wi-Fi state. Reopen Settings to retry.",
        }
    }

    pub(super) fn read_ssh(&mut self) {
        self.ssh = ssh::status();
        self.ssh_read_at = Instant::now();
        self.sync_ssh_toggle();
        self.remember_hostname();
    }

    /// The server runs and Wi-Fi is on, but there's no address yet, or the
    /// name isn't claimed yet: Wi-Fi is still connecting (after a wake, or
    /// a reconnect) and the row should catch up by itself.
    fn ssh_incomplete(&self) -> bool {
        self.ssh.running
            && self.ssh_pending.is_none()
            && self.wifi == Some(true)
            && (self.ssh.address.is_none() || self.ssh.hostname.is_none())
    }

    /// Still re-reading an incomplete status (see SSH_RECHECK).
    pub(super) fn ssh_rechecking(&self) -> bool {
        self.ssh_incomplete() && self.ssh_read_at < self.ssh_recheck_until
    }

    /// Keeps the name the responder won (`verso-2` if another device had
    /// `verso`), so the device is found by the same name next time.
    pub(super) fn remember_hostname(&mut self) {
        let Some(name) = &self.ssh.hostname else { return };
        let mut settings = self.store.settings();
        if &settings.hostname == name {
            return;
        }
        settings.hostname = name.clone();
        match self.store.save_settings(&settings) {
            Ok(()) => self.settings_seen = self.store.settings_saves(),
            Err(e) => log::error!("saving the device name: {e:#}"),
        }
    }

    pub(super) fn sync_ssh_toggle(&mut self) {
        self.ssh_toggle.on = self.ssh.running;
        self.ssh_toggle.enabled = self.ssh.running || self.ssh.unavailable.is_none();
    }

    pub(super) fn ssh_note(&self) -> String {
        ssh_note(self.ssh_pending, &self.ssh, self.wifi, self.ssh_rechecking())
    }
}

/// The Wi-Fi switch: in Automatic mode the reader's own hold (Wi-Fi a
/// feature turned on leaves it off), otherwise whether Wi-Fi is on.
pub(super) fn wifi_switch_on(status: &wifi::Status) -> bool {
    if status.auto { status.manual } else { status.pending.or(status.enabled()).unwrap_or(false) }
}

/// The note under the SSH switch. `rechecking`: Wi-Fi is on but still
/// connecting, and the row is waiting for it (see SSH_RECHECK).
fn ssh_note(pending: Option<bool>, s: &ssh::Status, wifi: Option<bool>, rechecking: bool) -> String {
    match pending {
        Some(true) => return "Starting…".into(),
        Some(false) => return "Stopping…".into(),
        None => {}
    }
    if !s.running {
        return match s.unavailable {
            Some(reason) => reason.into(),
            None => format!("Port {}, key login only", ssh::PORT),
        };
    }
    match (&s.hostname, &s.address) {
        (Some(host), Some(ip)) => format!(
            "ssh -p {} root@{host}.local\nor root@{ip}. Keeps running after Verso closes. Turn it off to save battery.",
            ssh::PORT
        ),
        (None, Some(ip)) => {
            format!("ssh -p {} root@{ip}\nKeeps running after Verso closes. Turn it off to save battery.", ssh::PORT)
        }
        (_, None) if wifi == Some(true) && rechecking => "On. Waiting for Wi-Fi to connect…".into(),
        (_, None) if wifi == Some(true) => {
            "On, but Wi-Fi hasn’t connected. Check the network in Kindle settings.".into()
        }
        (_, None) => "On, but there’s no network. Turn on Wi-Fi to connect.".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on(address: Option<&str>, hostname: Option<&str>) -> ssh::Status {
        ssh::Status {
            running: true,
            unavailable: None,
            address: address.map(str::to_owned),
            hostname: hostname.map(str::to_owned),
        }
    }
    #[test]
    fn ssh_note_waits_for_wifi_to_connect() {
        let status = on(None, None);
        assert_eq!(ssh_note(None, &status, Some(true), true), "On. Waiting for Wi-Fi to connect…");
        assert!(ssh_note(None, &status, Some(true), false).contains("Wi-Fi hasn’t connected"));
        assert!(ssh_note(None, &status, Some(false), true).contains("Turn on Wi-Fi"));
        assert!(ssh_note(None, &status, None, true).contains("Turn on Wi-Fi"));
    }

    #[test]
    fn ssh_note_shows_how_to_connect() {
        let named = ssh_note(None, &on(Some("192.168.1.42"), Some("verso")), Some(true), false);
        assert!(named.starts_with("ssh -p 2222 root@verso.local\nor root@192.168.1.42."));
        let unnamed = ssh_note(None, &on(Some("192.168.1.42"), None), Some(true), true);
        assert!(unnamed.starts_with("ssh -p 2222 root@192.168.1.42\n"));
        assert_eq!(ssh_note(Some(true), &on(None, None), Some(true), true), "Starting…");
    }
}
