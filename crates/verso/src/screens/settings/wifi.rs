//! Settings → Wi-Fi & transfer: Wi-Fi and Automatic Wi-Fi, Wi-Fi transfer,
//! and the SSH server. Shares the app's `DrawerWorker` (`NetOps`) and
//! `SshRecheck` state machine with the Top Drawer, so SSH switches run off
//! the UI thread and both screens stay in step.
use std::time::Instant;

use crate::i18n::{self, tr};
use crate::platform::ssh;
use crate::screens::top_drawer::{NetState, SshRecheck};
use crate::screens::transfer::TransferScreen;
use crate::screens::{Action, EventCx};
use crate::store::{Settings, Store};

use super::model::{Page, Row, RowEvent, RowId, Section};
use super::{Env, PageId, join, save};

pub(super) fn summary(s: &Settings, store: &Store) -> String {
    let state = match store.wifi().status().enabled() {
        Some(true) => Some(tr("on").to_owned()),
        Some(false) => Some(tr("off").to_owned()),
        None => None,
    };
    join(&[state, s.wifi_auto.then(|| tr("automatic").into())])
}

pub(super) struct WifiPage {
    env: Env,
    /// Latest Wi-Fi and SSH state from the shared `DrawerWorker`.
    net: NetState,
    /// Re-reads an incomplete SSH status while Wi-Fi connects, and on wake.
    ssh_recheck: SshRecheck,
}

impl WifiPage {
    /// The page as it shows before anything is read.
    pub(super) fn new(env: Env) -> Self {
        let now = Instant::now();
        let net = NetState {
            wifi: None,
            probing: false,
            wifi_pending: None,
            wifi_auto: false,
            wifi_manual: false,
            bluetooth: None,
            bluetooth_pending: None,
            ssh: ssh::Status { running: false, unavailable: None, address: None, hostname: None },
            ssh_pending: None,
            finished: 0,
        };
        Self { env, net, ssh_recheck: SshRecheck::new(now) }
    }

    /// Reads Wi-Fi (a fresh reading comes in the background) and SSH.
    pub(super) fn opened(mut self) -> Self {
        self.env.store.wifi().refresh();
        self.env.net.read_ssh();
        self.net = self.env.net.state();
        self.env.store.remember_hostname(self.net.ssh.hostname.as_deref());
        self.ssh_recheck.reset(Instant::now());
        self
    }

    /// The switches as they are, from the worker's current state, for search's
    /// values.
    pub(super) fn indexed(mut self) -> Self {
        self.net = self.env.net.state();
        self
    }

    /// SSH running, with an address and a name: its longest note.
    #[cfg(test)]
    pub(super) fn with_reachable_ssh(mut self) -> Self {
        let (address, hostname) = (Some("192.168.100.200".into()), Some("verso-2".into()));
        self.net.ssh = ssh::Status { running: true, unavailable: None, address, hostname };
        self.net.wifi = Some(true);
        self
    }

    /// Takes the worker's latest state. True if it changed.
    fn sync_net(&mut self, now: Instant) -> bool {
        let state = self.env.net.state();
        let changed = state != self.net;
        let wifi_changed = state.wifi != self.net.wifi;
        let finished = state.finished != self.net.finished;
        self.net = state;
        if wifi_changed {
            let ssh = self.env.net.read_ssh();
            if self.net.ssh_pending.is_none() && self.net.wifi_pending.is_none() {
                self.net.ssh = ssh;
            }
        }
        if wifi_changed || finished {
            self.env.store.remember_hostname(self.net.ssh.hostname.as_deref());
            self.ssh_recheck.reset(now);
        }
        changed || wifi_changed
    }

    /// Wi-Fi or SSH is switching: the switches and Wi-Fi transfer wait.
    fn switching(&self) -> bool {
        self.net.wifi_pending.is_some() || self.net.ssh_pending.is_some()
    }

    fn wifi_note(&self) -> String {
        let device = crate::platform::device_name();
        if i18n::is_ru() {
            let note = match (self.net.wifi_pending, self.net.wifi) {
                (Some(true), _) => "Включение…",
                (Some(false), _) => "Выключение…",
                (None, None) if self.net.probing => "Проверка Wi-Fi…",
                (None, Some(true)) if self.net.wifi_manual => {
                    return format!("Вкл до сна {device}, затем авто.");
                }
                (None, Some(true)) if self.net.wifi_auto => "Авто. Включён, пока нужен.",
                (None, Some(false)) if self.net.wifi_auto => "Авто. Выключен, пока не понадобится.",
                (None, Some(true)) if self.net.ssh.running => "Вкл. Выключение Wi-Fi также остановит SSH.",
                (None, Some(true)) => return format!("Вкл. Использует сети из настроек {device}."),
                (None, Some(false)) => "Выкл. Включите для использования сохранённой сети.",
                (None, None) => "Не удалось прочитать статус Wi-Fi. Переоткройте настройки.",
            };
            return note.into();
        }
        let note = match (self.net.wifi_pending, self.net.wifi) {
            (Some(true), _) => "Turning on…",
            (Some(false), _) => "Turning off…",
            (None, None) if self.net.probing => "Checking Wi-Fi…",
            (None, Some(true)) if self.net.wifi_manual => {
                return format!("On until the {device} sleeps, then Auto.");
            }
            (None, Some(true)) if self.net.wifi_auto => "Auto. On while something needs it.",
            (None, Some(false)) if self.net.wifi_auto => "Auto. Off until something needs it.",
            (None, Some(true)) if self.net.ssh.running => "On. Turning Wi-Fi off also stops SSH.",
            (None, Some(true)) => return format!("On. Uses networks saved in {device} settings."),
            (None, Some(false)) => "Off. Turn on to use a saved Wi-Fi network.",
            (None, None) => "Couldn't read Wi-Fi state. Reopen Settings to retry.",
        };
        note.into()
    }
}

impl Page for WifiPage {
    fn id(&self) -> PageId {
        PageId::Wifi
    }

    fn sections(&self) -> Vec<Section> {
        let keeper = self.env.store.wifi();
        let auto_note = if keeper.auto_available() {
            tr("Turns Wi-Fi on when something needs it and off 3 minutes later.")
        } else {
            tr("Starts the next time you open Verso.")
        };
        let ssh_note = ssh_note(self.net.ssh_pending, &self.net.ssh, self.net.wifi, self.ssh_recheck.active(&self.net));
        let wifi_on = wifi_switch_on(&self.net);
        let ssh_on = self.net.ssh_pending.unwrap_or(self.net.ssh.running);
        vec![
            Section::new(vec![
                Row::switch("wifi", "Wi-Fi", wifi_on)
                    .note(self.wifi_note())
                    .enabled(self.net.wifi.is_some())
                    .keywords(&["wireless", "network", "internet", "сеть", "интернет"]),
                Row::switch("wifi_auto", tr("Automatic Wi-Fi"), self.net.wifi_auto)
                    .note(auto_note)
                    .enabled(keeper.auto_available())
                    .keywords(&["wireless", "network", "авто"]),
            ]),
            Section::new(vec![Row::link("transfer", tr("Wi-Fi transfer")).enabled(!self.switching()).keywords(&[
                "upload",
                "send",
                "computer",
                "browser",
                "передача",
                "загрузка",
            ])]),
            Section::labelled(
                tr("For developers"),
                vec![
                    Row::switch("ssh", tr("SSH server"), ssh_on)
                        .keywords(&["terminal", "remote", "developers", "терминал", "разработчики"])
                        .note(ssh_note)
                        .enabled(self.net.ssh.running || self.net.ssh.unavailable.is_none()),
                ],
            ),
        ]
    }

    fn on_row(&mut self, id: RowId, event: RowEvent, cx: &mut EventCx) -> Action {
        match (id, event) {
            ("wifi", RowEvent::Switch(on)) if !self.switching() => {
                self.env.net.set_wifi(on);
                self.sync_net(cx.now);
            }
            ("wifi_auto", RowEvent::Switch(on)) if !self.switching() => {
                let store = &self.env.store;
                if save(store, cx, "Automatic Wi-Fi", |s| s.wifi_auto = on) {
                    let keeper = store.wifi();
                    keeper.set_auto(on);
                    // SSH holds Wi-Fi in Automatic mode only.
                    keeper.keep(ssh::SSH_HOLD, self.net.ssh.running);
                }
                self.sync_net(cx.now);
            }
            ("transfer", RowEvent::Tap) if !self.switching() => {
                let (store, waker) = (self.env.store.clone(), self.env.waker.clone());
                return Action::Push(Box::new(TransferScreen::new(cx.theme, cx.screen, store, waker)));
            }
            ("ssh", RowEvent::Switch(on)) if !self.switching() => {
                let hostname = self.env.store.settings().hostname;
                self.env.net.set_ssh(on, hostname);
                self.sync_net(cx.now);
            }
            _ => {}
        }
        Action::None
    }

    fn on_background(&mut self, cx: &mut EventCx) {
        if self.sync_net(cx.now) {
            cx.redraw();
        }
        if let Some(error) = self.env.net.take_errors().pop() {
            cx.toast(error, None);
        }
    }

    /// Re-reads the SSH status while Wi-Fi is still connecting, and once
    /// after a wake. Nothing otherwise.
    fn deadline(&self) -> Option<Instant> {
        self.ssh_recheck.due(&self.net)
    }

    fn on_tick(&mut self, cx: &mut EventCx) -> Action {
        let was_active = self.ssh_recheck.active(&self.net);
        if !self.ssh_recheck.take_due(cx.now, &self.net) {
            return Action::None;
        }
        let before = self.net.ssh.clone();
        let ssh = self.env.net.read_ssh();
        if self.net.ssh_pending.is_none() && self.net.wifi_pending.is_none() {
            self.net.ssh = ssh;
        }
        self.env.store.remember_hostname(self.net.ssh.hostname.as_deref());
        if self.net.ssh != before || self.ssh_recheck.active(&self.net) != was_active {
            cx.redraw();
        }
        Action::None
    }

    fn on_sleep(&mut self) {
        self.ssh_recheck.on_sleep();
    }

    fn busy(&self) -> bool {
        self.switching()
    }

    fn can_auto_turn(&self) -> bool {
        !self.switching()
    }
}

/// The Wi-Fi switch: in Automatic mode the reader's own hold (Wi-Fi a
/// feature turned on leaves it off), otherwise whether Wi-Fi is on.
fn wifi_switch_on(net: &NetState) -> bool {
    if net.wifi_auto { net.wifi_manual } else { net.wifi_pending.or(net.wifi).unwrap_or(false) }
}

/// The note under the SSH switch. `rechecking`: Wi-Fi is on but still
/// connecting, and the row is waiting for it (see SSH_RECHECK).
fn ssh_note(pending: Option<bool>, s: &ssh::Status, wifi: Option<bool>, rechecking: bool) -> String {
    match pending {
        Some(true) => return tr("Starting…").into(),
        Some(false) => return tr("Stopping…").into(),
        None => {}
    }
    if !s.running {
        return match s.unavailable {
            Some(reason) => reason.into(),
            None => {
                if i18n::is_ru() {
                    format!("Порт {}, вход только по ключу", ssh::PORT)
                } else {
                    format!("Port {}, key login only", ssh::PORT)
                }
            }
        };
    }
    if i18n::is_ru() {
        return match (&s.hostname, &s.address) {
            (Some(host), Some(ip)) => format!(
                "ssh -p {} root@{host}.local\nили root@{ip}. Продолжает работать после закрытия Verso.",
                ssh::PORT
            ),
            (None, Some(ip)) => {
                format!("ssh -p {} root@{ip}\nПродолжает работать после закрытия Verso.", ssh::PORT)
            }
            (_, None) if wifi == Some(true) && rechecking => "Вкл. Ожидание подключения Wi-Fi…".into(),
            (_, None) if wifi == Some(true) => {
                format!("Вкл, но Wi-Fi не подключён. Проверьте сеть в настройках {}.", crate::platform::device_name())
            }
            (_, None) => "Вкл, но нет сети. Включите Wi-Fi для подключения.".into(),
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
            format!("On, but Wi-Fi hasn’t connected. Check the network in {} settings.", crate::platform::device_name())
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
    /// in progress holds a turn of the screen.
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
            assert_eq!((store.settings().wifi_auto, store.wifi().auto(), page.page.net.wifi_auto), (on, on, on));
            draw(&mut page, &t, screen);
        }
        assert!(page.can_auto_turn());
        page.page.net.wifi_pending = Some(true);
        assert!(!page.can_auto_turn() && page.busy());
    }

    #[test]
    fn ssh_switch_runs_through_the_shared_worker() {
        use super::super::screen::tests::settle;
        use crate::platform::Waker;
        use crate::screens::top_drawer::DrawerWorker;
        use crate::screens::top_drawer::tests::FakeNet;
        use std::sync::Arc;

        let dir = tempfile::tempdir().unwrap();
        let store = Store::at(dir.path().join("data"));
        let ops = Arc::new(FakeNet::new(true, false));
        let waker = Waker::new(|| {});
        let worker = Arc::new(DrawerWorker::new(ops.clone(), ops.keeper(), waker.clone()));
        let env = Env { store: store.clone(), waker, net: worker.clone(), open_book: None };
        let (t, screen) = (Theme::for_dpi(300), Rect::new(0, 0, 1272, 1696));
        let mut page = SettingsPage::new(&t, screen, store.clone(), WifiPage::new(env).opened());
        draw(&mut page, &t, screen);

        let hostname = store.settings().hostname;
        let gate = ops.gated();
        let switch = page.control("ssh");
        tap(&mut page, &t, screen, switch);
        // The tap returns immediately; the worker thread is blocked on the gate.
        assert_eq!(page.page.net.ssh_pending, Some(true));
        assert!(page.busy() && !page.can_auto_turn());
        assert!(ops.calls().is_empty(), "SSH start runs off the UI thread");

        gate.send(()).unwrap();
        settle(&mut page, &t, screen);
        assert!(!page.busy() && page.page.net.ssh.running && page.page.net.ssh_pending.is_none());
        assert_eq!(ops.calls(), [format!("ssh start {hostname}")]);
        assert_eq!(store.settings().hostname, "verso-2", "claimed hostname is remembered");

        draw(&mut page, &t, screen);
        let switch = page.control("ssh");
        tap(&mut page, &t, screen, switch);
        assert_eq!(page.page.net.ssh_pending, Some(false));
        gate.send(()).unwrap();
        settle(&mut page, &t, screen);
        assert!(!page.busy() && !page.page.net.ssh.running && page.page.net.ssh_pending.is_none());
        assert_eq!(ops.calls(), [format!("ssh start {hostname}"), "ssh stop".into()]);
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
