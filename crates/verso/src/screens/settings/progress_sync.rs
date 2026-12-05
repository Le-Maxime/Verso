//! Settings → Reading → Progress sync: the mode (Off, Manual, Automatic),
//! the server (a preset, the address, the username and the password, each
//! typed in a panel above the keyboard), the plain-HTTP warning, *Test
//! connection*, *Sync now* and the last result. The password is never
//! stored: kosync takes its MD5 as the key, so only that is saved. Tests and
//! syncs run on `verso-sync`; the page sends the job and picks up the answer
//! in `on_background`. Reading the last result never starts the service.
use md5::{Digest, Md5};

use crate::clock::LocalDateTime;
use crate::geom::Rect;
use crate::platform::TextInput;
use crate::screens::{Action, EventCx};
use crate::store::Settings;
use crate::sync::kosync::is_plain_http;
use crate::sync::service::{Job, Reply, Status};
use crate::sync::{Mode, Preset, SyncError};
use crate::ui::gesture::Gesture;
use crate::ui::theme::Theme;
use crate::ui::widget::DrawCx;
use crate::ui::widgets::{Button, ButtonKind, TextField};

use super::input_panel::{InputPanel, PanelEvent};
use super::model::{Page, Row, RowEvent, RowId, Section};
use super::{Env, PageId, save};

const MODES: [Mode; 3] = [Mode::Off, Mode::Manual, Mode::Automatic];
const MODE_NAMES: [&str; 3] = ["Off", "Manual", "Automatic"];
const PRESETS: [Preset; 3] = [Preset::BookOrbit, Preset::Koreader, Preset::Other];
const PRESET_NAMES: [&str; 3] = ["BookOrbit", "KOReader", "Other"];

/// Under an `http://` address.
pub(super) const HTTP_WARNING: &str =
    "This server isn’t encrypted: your login and positions can be read on the network.";

fn mode_note(mode: Mode) -> &'static str {
    match mode {
        Mode::Off => {
            "Pick up where you left off on a phone, a web reader or another e-reader, through a BookOrbit or KOReader sync server."
        }
        Mode::Manual => "Positions are sent and checked only when you tap Sync now.",
        Mode::Automatic => "Opening a book and waking check for a newer position. Closing and sleeping send yours.",
    }
}

/// KOReader's server has no address to type: what to do instead.
const KOREADER_NOTE: &str = "KOReader’s public server. Create the account in KOReader first.";

fn index<T: PartialEq>(all: &[T], value: &T) -> usize {
    all.iter().position(|v| v == value).unwrap_or(0)
}

/// The Progress sync row's value: "Off", or the mode and the server.
pub(super) fn summary(s: &Settings) -> String {
    let sync = &s.progress_sync;
    match sync.mode {
        Mode::Off => "Off".into(),
        mode => format!("{} · {}", MODE_NAMES[index(&MODES, &mode)], PRESET_NAMES[index(&PRESETS, &sync.preset)]),
    }
}

/// The kosync key for a password: its MD5 in lowercase hex.
fn password_key(password: &str) -> String {
    Md5::digest(password.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

/// A typed address, trimmed; an empty one clears it.
fn parse_address(typed: &str) -> Result<String, &'static str> {
    let address = typed.trim();
    let scheme = ["https://", "http://"]
        .into_iter()
        .find(|s| address.get(..s.len()).is_some_and(|start| start.eq_ignore_ascii_case(s)));
    match scheme {
        _ if address.is_empty() => Ok(String::new()),
        Some(s) if address.len() > s.len() => Ok(address.to_owned()),
        _ => Err("Start the address with https:// or http://"),
    }
}

/// How long ago `at` was, in Unix seconds: "just now", "5 min ago", "2 hours
/// ago", then by the day.
fn ago(at: u64, now: u64) -> String {
    match now.saturating_sub(at) {
        0..60 => "just now".into(),
        s @ 60..3600 => format!("{} min ago", s / 60),
        3600..7200 => "1 hour ago".into(),
        s @ 7200..86_400 => format!("{} hours ago", s / 3600),
        _ => {
            LocalDateTime::at(at).zip(LocalDateTime::at(now)).map_or_else(|| "earlier".into(), |(at, now)| at.ago(now))
        }
    }
}

/// `rect` split in two side by side, with a gap.
fn halves(rect: Rect, t: &Theme) -> (Rect, Rect) {
    let w = (rect.w - t.mm(3.0)) / 2;
    (Rect::new(rect.x, rect.y, w, rect.h), Rect::new(rect.right() - w, rect.y, w, rect.h))
}

fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// The last request's outcome, under the buttons.
fn status_note(status: Option<&Status>, mode: Mode, now: u64) -> String {
    match status {
        Some(Status { stopped: true, .. }) if mode == Mode::Automatic => {
            "Wrong username or password. Automatic sync waits until you change the login.".into()
        }
        Some(Status { last: Some((at, Ok(()))), .. }) => format!("Synced {}.", ago(*at, now)),
        Some(Status { last: Some((at, Err(e))), .. }) => format!("{e}. Tried {}.", ago(*at, now)),
        _ => "Sends positions not sent yet and checks the open book.".into(),
    }
}

/// A login field the panel is typing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Field {
    Address,
    Username,
    Password,
}

/// A request the page waits for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Asked {
    Test,
    Sync,
}

pub(super) struct ProgressSyncPage {
    env: Env,
    /// The field being typed, with its panel open.
    editing: Option<Field>,
    address: InputPanel,
    username: InputPanel,
    password: InputPanel,
    asked: Option<Asked>,
    /// *Test connection*'s answer, while the page is open.
    tested: Option<Result<(), SyncError>>,
    /// The login row: each field opens its panel.
    username_field: TextField,
    password_field: TextField,
    /// *Test connection* and *Sync now*, side by side in one row.
    test: Button,
    sync_now: Button,
}

impl ProgressSyncPage {
    pub(super) fn new(t: &Theme, screen: Rect, env: Env) -> Self {
        let layouts = env.store.settings().keyboard_layouts;
        let panel = |heading, placeholder| InputPanel::new(t, screen, &layouts, heading, placeholder);
        Self {
            address: panel("Server address", "https://…"),
            username: panel("Username", "Username"),
            password: panel("Password", "Password"),
            env,
            editing: None,
            asked: None,
            tested: None,
            username_field: TextField::new("Username"),
            password_field: TextField::new("Password"),
            test: Button::new("Test connection", ButtonKind::Secondary),
            sync_now: Button::new("Sync now", ButtonKind::Primary),
        }
    }

    /// The two buttons, side by side.
    fn place_buttons(&mut self, rect: Rect, t: &Theme) {
        let (left, right) = halves(rect, t);
        self.test.place(left, t);
        self.sync_now.place(right, t);
    }

    /// The login fields side by side: the saved username, and dots for a
    /// saved password (only its MD5 is kept, so there is nothing to show).
    fn show_login(&mut self, rect: Rect, t: &Theme) {
        let sync = self.env.store.settings().progress_sync;
        let (left, right) = halves(rect, t);
        if self.username_field.value() != sync.username {
            self.username_field.edit(&TextInput::Clear);
            self.username_field.edit(&TextInput::Insert(sync.username));
        }
        self.password_field.placeholder = if sync.key.is_empty() { "Password" } else { "••••••••" };
        self.username_field.place(left);
        self.password_field.place(right);
    }

    fn panel(&mut self, field: Field) -> &mut InputPanel {
        match field {
            Field::Address => &mut self.address,
            Field::Username => &mut self.username,
            Field::Password => &mut self.password,
        }
    }

    /// Opens `field`'s panel with its saved value; the password's starts empty.
    fn edit(&mut self, field: Field, t: &Theme) {
        let sync = self.env.store.settings().progress_sync;
        let (value, limit) = match field {
            Field::Address => (sync.address, 512),
            Field::Username => (sync.username, 256),
            Field::Password => (String::new(), 256),
        };
        self.editing = Some(field);
        self.panel(field).open(t, &value, limit);
    }

    fn close(&mut self) {
        if let Some(field) = self.editing.take() {
            self.panel(field).close();
        }
    }

    /// Saves what was typed; a value that can't be one stays with a toast
    /// saying why.
    fn save_field(&mut self, cx: &mut EventCx) {
        let Some(field) = self.editing else { return };
        let typed = self.panel(field).field.value().to_owned();
        let store = &self.env.store;
        let saved = match field {
            Field::Address => match parse_address(&typed) {
                Ok(address) => save(store, cx, "the sync address", |s| s.progress_sync.address = address),
                Err(why) => return cx.toast(why, None),
            },
            Field::Username => {
                let username = typed.trim().to_owned();
                save(store, cx, "the sync username", |s| s.progress_sync.username = username)
            }
            Field::Password if typed.is_empty() => return cx.toast("Enter a password", None),
            Field::Password => {
                let key = password_key(&typed);
                save(store, cx, "the sync password", |s| s.progress_sync.key = key)
            }
        };
        if saved {
            self.tested = None;
            self.close();
        }
    }

    fn apply_input(&mut self, input: &TextInput, cx: &mut EventCx) {
        if matches!(input, TextInput::Submit) {
            self.save_field(cx);
        } else if let Some(field) = self.editing {
            self.panel(field).field.edit(input);
        }
    }

    /// Sends a test or a sync to `verso-sync`; the answer comes back
    /// through the waker.
    fn ask(&mut self, asked: Asked, cx: &mut EventCx) {
        let sync = self.env.store.sync();
        sync.set_waker(self.env.waker.clone());
        sync.send(match asked {
            Asked::Test => Job::Check,
            Asked::Sync => Job::SyncNow { open: sync.open() },
        });
        self.asked = Some(asked);
        self.tested = None;
        cx.redraw();
    }

    /// The login is complete enough to try.
    fn ready(&self, s: &Settings) -> bool {
        let sync = &s.progress_sync;
        (sync.preset == Preset::Koreader || !sync.address.is_empty())
            && !sync.username.is_empty()
            && !sync.key.is_empty()
    }
}

impl Page for ProgressSyncPage {
    fn id(&self) -> PageId {
        PageId::ProgressSync
    }

    fn sections(&self) -> Vec<Section> {
        let s = self.env.store.settings();
        let sync = &s.progress_sync;
        let mode = index(&MODES, &sync.mode);
        // Off shows its note alone; the others keep room for each other's.
        let other = match sync.mode {
            Mode::Off => vec![],
            Mode::Manual => vec![mode_note(Mode::Automatic)],
            Mode::Automatic => vec![mode_note(Mode::Manual)],
        };
        let mode_row = Row::choice("mode", "Sync", MODE_NAMES.to_vec(), Some(mode))
            .search("Progress sync")
            .keywords(&["sync", "position", "bookorbit", "koreader", "server"])
            .note(mode_note(sync.mode))
            .variants(other);
        if sync.mode == Mode::Off {
            return vec![Section::new(vec![mode_row])];
        }
        let preset = index(&PRESETS, &sync.preset);
        let mut preset_row = Row::choice("preset", "Server", PRESET_NAMES.to_vec(), Some(preset))
            .search("Sync server")
            .keywords(&["bookorbit", "koreader", "kosync"]);
        let unset = |value: &str| if value.is_empty() { "Not set".to_owned() } else { value.to_owned() };
        let mut login = Vec::new();
        if sync.preset == Preset::Koreader {
            preset_row = preset_row.note(KOREADER_NOTE);
        } else {
            login.push(
                Row::link("address", "Address")
                    .value(unset(&sync.address))
                    .search("Sync server address")
                    .keywords(&["server", "url"]),
            );
            if is_plain_http(sync.address.trim()) {
                login.push(Row::text("http_warning", HTTP_WARNING));
            }
        }
        login.push(Row::custom("login", "Username and password").keywords(&["login", "account", "user name"]));

        let note = match (self.asked, &self.tested) {
            (Some(Asked::Test), _) => "Testing the connection…".to_owned(),
            (Some(Asked::Sync), _) => "Syncing…".to_owned(),
            (None, Some(Ok(()))) => "Connected: the address and login work.".to_owned(),
            (None, Some(Err(e))) => format!("{e}."),
            (None, None) => {
                let status = self.env.store.sync_started().map(|service| service.status());
                status_note(status.as_ref(), sync.mode, unix_now())
            }
        };
        login.push(
            Row::custom("actions", "Sync now")
                .search("Sync now")
                .keywords(&["test connection", "check", "send"])
                .note(note),
        );
        vec![Section::new(vec![mode_row, preset_row]), Section::new(login)]
    }

    fn custom_height(&self, id: RowId, _w: i32, t: &Theme, _text: &mut crate::gfx::TextRenderer) -> i32 {
        if id == "login" { t.target } else { t.button_h }
    }

    fn draw_custom(&mut self, id: RowId, rect: Rect, cx: &mut DrawCx) {
        if id == "login" {
            self.show_login(rect, cx.theme);
            self.username_field.draw(cx);
            self.password_field.draw(cx);
            return;
        }
        let enabled = self.ready(&self.env.store.settings()) && self.asked.is_none();
        self.place_buttons(rect, cx.theme);
        for button in [&mut self.test, &mut self.sync_now] {
            button.enabled = enabled;
            button.draw(cx);
        }
    }

    fn custom_gesture(&mut self, id: RowId, rect: Rect, g: &Gesture, cx: &mut EventCx) -> Action {
        if id == "login" {
            self.show_login(rect, cx.theme);
            if self.username_field.on_gesture(g) {
                self.edit(Field::Username, cx.theme);
            } else if self.password_field.on_gesture(g) {
                self.edit(Field::Password, cx.theme);
            }
            return Action::None;
        }
        self.place_buttons(rect, cx.theme);
        let enabled = self.ready(&self.env.store.settings()) && self.asked.is_none();
        (self.test.enabled, self.sync_now.enabled) = (enabled, enabled);
        if self.test.on_gesture(g) {
            self.ask(Asked::Test, cx);
        } else if self.sync_now.on_gesture(g) {
            self.ask(Asked::Sync, cx);
        }
        Action::None
    }

    fn on_row(&mut self, id: RowId, event: RowEvent, cx: &mut EventCx) -> Action {
        let store = &self.env.store;
        match (id, event) {
            ("mode", RowEvent::Choose(i)) => {
                save(store, cx, "progress sync", |s| s.progress_sync.mode = MODES[i]);
            }
            // Only the kind of server changes: the login stays for switching back.
            ("preset", RowEvent::Choose(i)) => {
                if save(store, cx, "the sync server", |s| s.progress_sync.preset = PRESETS[i]) {
                    self.tested = None;
                }
            }
            ("address", RowEvent::Tap) => self.edit(Field::Address, cx.theme),
            ("username", RowEvent::Tap) => self.edit(Field::Username, cx.theme),
            ("password", RowEvent::Tap) => self.edit(Field::Password, cx.theme),
            _ => {}
        }
        Action::None
    }

    fn has_overlay(&self) -> bool {
        self.editing.is_some()
    }

    fn draw_overlay(&mut self, cx: &mut DrawCx) {
        if let Some(field) = self.editing {
            self.panel(field).draw(cx);
        }
    }

    fn overlay_gesture(&mut self, g: &Gesture, cx: &mut EventCx) -> Action {
        let Some(field) = self.editing else { return Action::None };
        match self.panel(field).on_gesture(g, cx.theme) {
            Some(PanelEvent::Input(input)) => self.apply_input(&input, cx),
            Some(PanelEvent::Cancel) => self.close(),
            Some(PanelEvent::Save) => self.save_field(cx),
            None => {}
        }
        Action::None
    }

    fn on_text_input(&mut self, input: &TextInput, cx: &mut EventCx) -> bool {
        if self.editing.is_none() {
            return false;
        }
        cx.redraw();
        self.apply_input(input, cx);
        true
    }

    /// Takes the answer to the test or sync sent.
    fn on_background(&mut self, cx: &mut EventCx) {
        if self.asked.is_none() {
            return;
        }
        for answer in self.env.store.sync().take_answers() {
            let (asked, result) = match answer {
                Reply::Checked(result) => (Asked::Test, result),
                Reply::Synced(result) => (Asked::Sync, result),
                Reply::Pulled { .. } => continue,
            };
            match &result {
                Ok(()) if asked == Asked::Test => cx.toast("Connected", None),
                Ok(()) => cx.toast("Synced", None),
                Err(e) => cx.toast(e.to_string(), None),
            }
            if asked == Asked::Test {
                self.tested = Some(result);
            }
            self.asked = self.asked.filter(|&waiting| waiting != asked);
            cx.redraw();
        }
    }

    fn busy(&self) -> bool {
        self.asked.is_some()
    }

    /// A rebuilt page wouldn't pick up the answer.
    fn can_auto_turn(&self) -> bool {
        self.asked.is_none()
    }
}

#[cfg(test)]
mod tests;
