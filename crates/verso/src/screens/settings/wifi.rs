//! Settings → Wi-Fi & transfer: Wi-Fi and Automatic Wi-Fi, Wi-Fi transfer,
//! and the SSH server. The page reads the keeper's status and the SSH
//! server's when it opens, hands a switch to the keeper once "Turning
//! on/off…" is on screen, and re-reads the SSH status while Wi-Fi connects.
use std::time::{Duration, Instant};

use crate::platform::{ssh, wifi};
use crate::screens::transfer::TransferScreen;
use crate::screens::{Action, EventCx};
use crate::store::{Settings, Store};

use super::model::{Page, Row, RowEvent, RowId, Section};
use super::{Env, PageId, join, save};

/// While SSH is on but Wi-Fi hasn't connected yet (it takes up to about a
/// minute after the Kindle wakes), the SSH row re-reads the status this
/// often…
const SSH_RECHECK: Duration = Duration::from_secs(2);
/// …for at most this long after the page opens, a toggle or a wake.
const SSH_RECHECK_FOR: Duration = Duration::from_secs(90);

pub(super) fn summary(s: &Settings, store: &Store) -> String {
    let state = match store.wifi().status().enabled() {
        Some(true) => Some("on".to_owned()),
        Some(false) => Some("off".to_owned()),
        None => None,
    };
    join(&[state, s.wifi_auto.then(|| "automatic".into())])
}

pub(super) struct WifiPage {
    env: Env,
    /// Wi-Fi as the keeper last had it, and whether it's on (`Status::enabled`).
    wifi_status: wifi::Status,
    wifi: Option<bool>,
    /// The switch to hand to the keeper once "Turning on/off…" is on screen.
    wifi_pending: Option<bool>,
    ssh: ssh::Status,
    /// Start (true) or stop the SSH server once "Starting…" is on screen.
    ssh_pending: Option<bool>,
    /// When the SSH status was last read, and until when to keep re-reading
    /// it while it's incomplete (see SSH_RECHECK).
    ssh_read_at: Instant,
    ssh_recheck_until: Instant,
    /// The device slept: re-read the SSH status once it's awake.
    ssh_read_on_wake: bool,
}

impl WifiPage {
    /// The page as it shows before anything is read.
    pub(super) fn new(env: Env) -> Self {
        let now = Instant::now();
        Self {
            env,
            wifi_status: wifi::Status { state: None, pending: None, manual: false, auto: false, reading: false },
            wifi: None,
            wifi_pending: None,
            ssh: ssh::Status { running: false, unavailable: None, address: None, hostname: None },
            ssh_pending: None,
            ssh_read_at: now,
            ssh_recheck_until: now,
            ssh_read_on_wake: false,
        }
    }

    /// Reads Wi-Fi (a fresh reading comes in the background) and SSH.
    pub(super) fn opened(mut self) -> Self {
        self.env.store.wifi().refresh();
        self.sync_wifi();
        self.read_ssh();
        self.ssh_recheck_until = self.ssh_read_at + SSH_RECHECK_FOR;
        self
    }

    /// The switches as they are, from what's cheap to read (the keeper's
    /// state and the SSH pidfile), for search's values.
    pub(super) fn indexed(mut self) -> Self {
        self.wifi_status = self.env.store.wifi().status();
        self.wifi = self.wifi_status.enabled();
        self.ssh.running = ssh::running();
        self
    }

    /// SSH running, with an address and a name: its longest note.
    #[cfg(test)]
    pub(super) fn with_reachable_ssh(mut self) -> Self {
        let (address, hostname) = (Some("192.168.100.200".into()), Some("verso-2".into()));
        self.ssh = ssh::Status { running: true, unavailable: None, address, hostname };
        self.wifi = Some(true);
        self
    }

    /// Takes the keeper's status. True if it changed.
    fn sync_wifi(&mut self) -> bool {
        let status = self.env.store.wifi().status();
        let changed = status != self.wifi_status;
        let was = self.wifi;
        self.wifi_status = status;
        self.wifi = status.enabled();
        if self.wifi != was {
            self.read_ssh();
            self.ssh_recheck_until = self.ssh_read_at + SSH_RECHECK_FOR;
        }
        changed
    }

    /// A switch is asked for or running.
    fn wifi_switching(&self) -> Option<bool> {
        self.wifi_pending.or(self.wifi_status.pending)
    }

    /// Wi-Fi or SSH is switching: the switches and Wi-Fi transfer wait.
    fn switching(&self) -> bool {
        self.wifi_switching().is_some() || self.ssh_pending.is_some()
    }

    fn wifi_note(&self) -> &'static str {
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

    fn read_ssh(&mut self) {
        self.ssh = ssh::status();
        self.ssh_read_at = Instant::now();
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
    fn ssh_rechecking(&self) -> bool {
        self.ssh_incomplete() && self.ssh_read_at < self.ssh_recheck_until
    }

    /// Keeps the name the responder won (`verso-2` if another device had
    /// `verso`), so the device is found by the same name next time.
    fn remember_hostname(&mut self) {
        let Some(name) = &self.ssh.hostname else { return };
        let store = &self.env.store;
        let mut settings = store.settings();
        if &settings.hostname == name {
            return;
        }
        settings.hostname = name.clone();
        if let Err(e) = store.save_settings(&settings) {
            log::error!("saving the device name: {e:#}");
        }
    }
}

impl Page for WifiPage {
    fn id(&self) -> PageId {
        PageId::Wifi
    }

    fn sections(&self) -> Vec<Section> {
        let keeper = self.env.store.wifi();
        let auto_note = if keeper.auto_available() {
            "Turns Wi-Fi on when something needs it and off 3 minutes later."
        } else {
            "Starts the next time you open Verso."
        };
        let ssh_note = ssh_note(self.ssh_pending, &self.ssh, self.wifi, self.ssh_rechecking());
        let wifi_on = self.wifi_pending.unwrap_or(wifi_switch_on(&self.wifi_status));
        vec![
            Section::new(vec![
                Row::switch("wifi", "Wi-Fi", wifi_on)
                    .note(self.wifi_note())
                    .enabled(self.wifi.is_some())
                    .keywords(&["wireless", "network", "internet"]),
                Row::switch("wifi_auto", "Automatic Wi-Fi", self.wifi_status.auto)
                    .note(auto_note)
                    .enabled(keeper.auto_available())
                    .keywords(&["wireless", "network"]),
            ]),
            Section::new(vec![
                Row::link("transfer", "Wi-Fi transfer")
                    .enabled(!self.switching())
                    .keywords(&["upload", "send", "computer", "browser"]),
            ]),
            Section::labelled(
                "For developers",
                vec![
                    Row::switch("ssh", "SSH server", self.ssh.running)
                        .keywords(&["terminal", "remote", "developers"])
                        .note(ssh_note)
                        .enabled(self.ssh.running || self.ssh.unavailable.is_none()),
                ],
            ),
        ]
    }

    fn on_row(&mut self, id: RowId, event: RowEvent, cx: &mut EventCx) -> Action {
        match (id, event) {
            ("wifi", RowEvent::Switch(on)) if !self.switching() => self.wifi_pending = Some(on),
            ("wifi_auto", RowEvent::Switch(on)) if self.wifi_pending.is_none() => {
                let store = &self.env.store;
                if save(store, cx, "Automatic Wi-Fi", |s| s.wifi_auto = on) {
                    let keeper = store.wifi();
                    keeper.set_auto(on);
                    // SSH holds Wi-Fi in Automatic mode only.
                    keeper.keep(ssh::SSH_HOLD, self.ssh.running);
                }
                self.sync_wifi();
            }
            ("transfer", RowEvent::Tap) if !self.switching() => {
                let (store, waker) = (self.env.store.clone(), self.env.waker.clone());
                return Action::Push(Box::new(TransferScreen::new(cx.theme, cx.screen, store, waker)));
            }
            ("ssh", RowEvent::Switch(on)) if !self.switching() => self.ssh_pending = Some(on),
            _ => {}
        }
        Action::None
    }

    fn on_background(&mut self, cx: &mut EventCx) {
        if self.sync_wifi() {
            cx.redraw();
        }
        if let Some(error) = self.env.store.wifi().take_errors().pop() {
            cx.toast(error, None);
        }
    }

    /// Re-reads the SSH status while Wi-Fi is still connecting, and once
    /// after a wake. Nothing otherwise.
    fn deadline(&self) -> Option<Instant> {
        if self.ssh_read_on_wake {
            return Some(self.ssh_read_at);
        }
        self.ssh_rechecking().then(|| (self.ssh_read_at + SSH_RECHECK).min(self.ssh_recheck_until))
    }

    fn on_tick(&mut self, cx: &mut EventCx) -> Action {
        if std::mem::take(&mut self.ssh_read_on_wake) {
            // Wi-Fi reconnects after a wake, which can take about a minute.
            self.ssh_recheck_until = cx.now + SSH_RECHECK_FOR;
        }
        let before = (self.ssh.clone(), self.ssh_rechecking());
        self.read_ssh();
        if (self.ssh.clone(), self.ssh_rechecking()) != before {
            cx.redraw();
        }
        Action::None
    }

    fn on_sleep(&mut self) {
        self.ssh_read_on_wake = true;
    }

    fn has_pending_work(&self) -> bool {
        self.wifi_pending.is_some() || self.ssh_pending.is_some()
    }

    fn busy(&self) -> bool {
        self.wifi_status.pending.is_some()
    }

    fn run_pending_work(&mut self, cx: &mut EventCx) -> Action {
        let store = self.env.store.clone();
        if let Some(on) = self.wifi_pending.take() {
            let keeper = store.wifi();
            // With Automatic mode off, stop SSH before losing the network. If
            // stopping fails, leave Wi-Fi alone so the server can still be
            // reached and stopped. The keeper switches in the background.
            let stop_ssh = if on || keeper.auto() { Ok(()) } else { ssh::stop() };
            if let Err(e) = stop_ssh {
                log::error!("stopping SSH before Wi-Fi off: {e:#}");
                cx.toast("Couldn't stop SSH. Wi-Fi left on.", None);
            } else {
                keeper.set_manual(on);
            }
            self.sync_wifi();
            self.read_ssh();
            self.ssh_recheck_until = self.ssh_read_at + SSH_RECHECK_FOR;
            cx.redraw();
        }
        if let Some(on) = self.ssh_pending.take() {
            let result = if on { ssh::start(&store.settings().hostname) } else { ssh::stop() };
            if let Err(e) = result {
                log::error!("SSH server: {e:#}");
                cx.toast(if on { "Couldn't start SSH" } else { "Couldn't stop SSH" }, None);
            }
            self.read_ssh();
            store.wifi().keep(ssh::SSH_HOLD, self.ssh.running);
            self.ssh_recheck_until = self.ssh_read_at + SSH_RECHECK_FOR;
            cx.redraw();
        }
        Action::None
    }
}

/// The Wi-Fi switch: in Automatic mode the reader's own hold (Wi-Fi a
/// feature turned on leaves it off), otherwise whether Wi-Fi is on.
fn wifi_switch_on(status: &wifi::Status) -> bool {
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
    use super::super::screen::SettingsPage;
    use super::super::screen::tests::{draw, env, tap};
    use super::*;
    use crate::geom::Rect;
    use crate::screens::Screen;
    use crate::ui::theme::Theme;

    /// Automatic Wi-Fi saves the mode and tells the keeper; a switch
    /// waiting for its frame holds a turn of the screen.
    #[test]
    fn automatic_wifi_switch_saves_the_mode_and_tells_the_keeper() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::at(dir.path().join("data"));
        let (t, screen) = (Theme::for_dpi(300), Rect::new(0, 0, 1272, 1696));
        let mut page = SettingsPage::new(&t, screen, store.clone(), WifiPage::new(env(&store)).opened());
        draw(&mut page, &t, screen);
        assert!(store.wifi().auto());
        for on in [false, true] {
            let switch = page.control("wifi_auto");
            tap(&mut page, &t, screen, switch);
            assert_eq!((store.settings().wifi_auto, store.wifi().auto(), page.page.wifi_status.auto), (on, on, on));
            draw(&mut page, &t, screen);
        }
        assert!(page.can_auto_turn());
        page.page.wifi_pending = Some(true);
        assert!(!page.can_auto_turn() && page.has_pending_work());
    }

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
