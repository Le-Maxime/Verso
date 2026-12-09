//! Settings → Reading → Progress sync → Sync options: when Automatic
//! checking runs (at book open, on wake), how often Automatic sending pushes
//! while reading, and when opening, waking and closing may turn Wi-Fi on
//! under Automatic Wi-Fi.
use crate::i18n::{self, tr};
use crate::screens::{Action, EventCx};
use crate::store::{Settings, Store};
use crate::sync::{Direction, SEND_EVERY, WifiRule};

use super::super::model::{Page, Row, RowEvent, RowId, Section};
use super::super::{PageId, join, save};
use super::index;

fn send_every_names() -> [&'static str; 4] {
    [tr("Off"), tr("1 min"), tr("5 min"), tr("15 min")]
}

const WIFI_RULES: [WifiRule; 5] =
    [WifiRule::Never, WifiRule::Battery10, WifiRule::Battery20, WifiRule::Battery30, WifiRule::Always];
fn wifi_rule_names() -> [&'static str; 5] {
    [tr("Never"), "10%+", "20%+", "30%+", tr("Always")]
}

fn check_manual_note() -> &'static str {
    tr("Only used while Check the server is Automatic.")
}
fn both_checks_off_note() -> &'static str {
    tr("With both off, checking works as Manual (only Sync now checks).")
}
fn send_every_note() -> &'static str {
    tr("Sends on a page turn after this time. Closing and sleeping always send.")
}
fn send_manual_note() -> &'static str {
    tr("Only used while Send my position is Automatic.")
}
fn wifi_auto_note() -> &'static str {
    tr(
        "When opening, waking or closing a book, at this battery level or while charging. Sync now always turns Wi-Fi on.",
    )
}
fn wifi_manual_note() -> &'static str {
    tr("Only used with Automatic Wi-Fi (Settings → Wi-Fi & transfer).")
}

/// The Sync options row's value: "Default" when every option has its default,
/// else a short summary of what changed.
pub(in crate::screens::settings) fn options_summary(s: &Settings) -> String {
    let sync = &s.progress_sync;
    let checks = match (sync.check_on_open, sync.check_on_wake) {
        (true, true) => None,
        (true, false) => Some(tr("open only").into()),
        (false, true) => Some(tr("wake only").into()),
        (false, false) => Some(tr("checks off").into()),
    };
    let interval = match sync.send_every {
        5 => None,
        0 => Some(tr("no reading send").into()),
        m => Some(if i18n::is_ru() { format!("каждые {m} мин") } else { format!("every {m} min") }),
    };
    let wifi = match sync.wifi {
        WifiRule::Battery20 => None,
        WifiRule::Never => Some(tr("Wi-Fi never").into()),
        WifiRule::Battery10 => Some("Wi-Fi 10%+".into()),
        WifiRule::Battery30 => Some("Wi-Fi 30%+".into()),
        WifiRule::Always => Some(tr("Wi-Fi always").into()),
    };
    let line = join(&[checks, interval, wifi]);
    if line.is_empty() { tr("Default").into() } else { line }
}

pub(in crate::screens::settings) struct SyncOptionsPage {
    store: Store,
}

impl SyncOptionsPage {
    pub(in crate::screens::settings) fn new(store: Store) -> Self {
        Self { store }
    }
}

impl Page for SyncOptionsPage {
    fn id(&self) -> PageId {
        PageId::ProgressSyncOptions
    }

    fn sections(&self) -> Vec<Section> {
        let s = self.store.settings();
        let sync = &s.progress_sync;
        let check_auto = sync.check == Direction::Automatic;
        let send_auto = sync.send == Direction::Automatic;

        let open_row = Row::switch("check_on_open", tr("Check when a book opens"), sync.check_on_open)
            .enabled(check_auto)
            .keywords(&["sync", "check", "open", "book", "открытие"]);
        let wake_label = if crate::i18n::is_ru() {
            format!("Проверять при пробуждении {}", crate::platform::device_name())
        } else {
            format!("Check when the {} wakes", crate::platform::device_name())
        };
        let mut wake_row = Row::switch("check_on_wake", &wake_label, sync.check_on_wake)
            .enabled(check_auto)
            .keywords(&["sync", "check", "wake", "sleep", "пробуждение"]);
        if !check_auto {
            wake_row = wake_row.note(check_manual_note());
        } else if !sync.check_on_open && !sync.check_on_wake {
            wake_row = wake_row.note(both_checks_off_note());
        }

        let send_row = Row::choice(
            "send_every",
            tr("Send while reading"),
            send_every_names().to_vec(),
            Some(index(&SEND_EVERY, &sync.send_every)),
        )
        .enabled(send_auto)
        .note(if send_auto { send_every_note() } else { send_manual_note() })
        .keywords(&["sync", "send", "interval", "reading", "minutes", "интервал"]);

        let wifi_auto = s.wifi_auto && self.store.wifi().auto_available();
        let wifi_row = Row::choice(
            "wifi",
            tr("Turn Wi-Fi on to sync"),
            wifi_rule_names().to_vec(),
            Some(index(&WIFI_RULES, &sync.wifi)),
        )
        .enabled(wifi_auto)
        .note(if wifi_auto { wifi_auto_note() } else { wifi_manual_note() })
        .keywords(&["sync", "wireless", "battery", "батарея"]);

        vec![Section::new(vec![open_row, wake_row]), Section::new(vec![send_row]), Section::new(vec![wifi_row])]
    }

    fn on_row(&mut self, id: RowId, event: RowEvent, cx: &mut EventCx) -> Action {
        match (id, event) {
            ("check_on_open", RowEvent::Switch(on)) => {
                save(&self.store, cx, "sync options", |s| s.progress_sync.check_on_open = on);
            }
            ("check_on_wake", RowEvent::Switch(on)) => {
                save(&self.store, cx, "sync options", |s| s.progress_sync.check_on_wake = on);
            }
            ("send_every", RowEvent::Choose(i)) => {
                save(&self.store, cx, "sync options", |s| s.progress_sync.send_every = SEND_EVERY[i]);
            }
            ("wifi", RowEvent::Choose(i)) => {
                save(&self.store, cx, "sync options", |s| s.progress_sync.wifi = WIFI_RULES[i]);
            }
            _ => {}
        }
        Action::None
    }
}
