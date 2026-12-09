//! Settings → Reading → Progress sync → Server: the preset, the address,
//! the username and the password (each typed in a panel above the
//! keyboard), the plain-HTTP warning and *Test connection*. The password is
//! never stored: kosync takes its MD5 as the key, so only that is saved.
//! The test runs on `verso-sync` like *Sync now*; its answer shows on this
//! page only.
use crate::geom::Rect;
use crate::i18n::tr;
use crate::platform::TextInput;
use crate::screens::{Action, EventCx};
use crate::store::Settings;
use crate::sync::kosync::is_plain_http;
use crate::sync::service::Ask;
use crate::sync::{Preset, SyncError, parse_address, password_key};
use crate::ui::gesture::Gesture;
use crate::ui::theme::Theme;
use crate::ui::widget::DrawCx;
use crate::ui::widgets::{Button, ButtonKind, TextField};

use super::super::input_panel::{InputPanel, PanelEvent};
use super::super::model::{Page, Row, RowEvent, RowId, Section};
use super::super::{Env, PageId, save};
use super::{Asking, PRESETS, index, preset_name, preset_names};

/// Under an `http://` address.
pub(in crate::screens::settings) fn http_warning() -> &'static str {
    tr("This server isn’t encrypted: your login and positions can be read on the network.")
}

/// KOReader's server has no address to type: what to do instead.
fn koreader_note() -> &'static str {
    tr("KOReader’s public server. Create the account in KOReader first.")
}

/// The Server row's value: the server's name, and whether its login is
/// still missing.
pub(in crate::screens::settings) fn server_summary(s: &Settings) -> String {
    let sync = &s.progress_sync;
    match sync.has_login() {
        true => preset_name(sync).into(),
        false => format!("{} · {}", preset_name(sync), tr("login not set")),
    }
}

/// `rect` split in two side by side, with a gap.
pub(super) fn halves(rect: Rect, t: &Theme) -> (Rect, Rect) {
    let w = (rect.w - t.mm(3.0)) / 2;
    (Rect::new(rect.x, rect.y, w, rect.h), Rect::new(rect.right() - w, rect.y, w, rect.h))
}

/// A login field the panel is typing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Field {
    Address,
    Username,
    Password,
}

pub(in crate::screens::settings) struct SyncServerPage {
    env: Env,
    screen: Rect,
    /// The field being typed, with its panel open (built only then).
    pub(super) editing: Option<(Field, InputPanel)>,
    /// *Test connection*, until its answer comes.
    asking: Asking,
    /// *Test connection*'s answer, while the page is open.
    tested: Option<Result<(), SyncError>>,
    /// The login row: each field opens its panel.
    username_field: TextField,
    password_field: TextField,
    pub(super) test: Button,
}

impl SyncServerPage {
    pub(in crate::screens::settings) fn new(screen: Rect, env: Env) -> Self {
        let asking = Asking::new(&env, Ask::Check);
        Self {
            env,
            screen,
            editing: None,
            asking,
            tested: None,
            username_field: TextField::new(tr("Username")),
            password_field: TextField::new(tr("Password")),
            test: Button::new(tr("Test connection"), ButtonKind::Secondary),
        }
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
        self.password_field.placeholder = if sync.key.is_empty() { tr("Password") } else { "••••••••" };
        self.username_field.place(left);
        self.password_field.place(right);
    }

    /// Opens `field`'s panel with its saved value; the password's starts empty.
    fn edit(&mut self, field: Field, t: &Theme) {
        let s = self.env.store.settings();
        let sync = &s.progress_sync;
        let (heading, placeholder, value, limit) = match field {
            Field::Address => (tr("Server address"), "https://…", sync.address.clone(), 512),
            Field::Username => (tr("Username"), tr("Username"), sync.username.clone(), 256),
            Field::Password => (tr("Password"), tr("Password"), String::new(), 256),
        };
        let mut panel = InputPanel::new(t, self.screen, &s.keyboard_layouts, heading, placeholder);
        panel.open(t, &value, limit);
        self.editing = Some((field, panel));
    }

    fn close(&mut self) {
        self.editing = None;
    }

    /// Saves what was typed; a value that can't be one stays with a toast
    /// saying why.
    fn save_field(&mut self, cx: &mut EventCx) {
        let Some((field, panel)) = &self.editing else { return };
        let (field, typed) = (*field, panel.field.value().to_owned());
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
            Field::Password if typed.is_empty() => return cx.toast(tr("Enter a password"), None),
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
        } else if let Some((_, panel)) = &mut self.editing {
            panel.field.edit(input);
        }
    }

    /// The login is complete and no test is on its way.
    fn can_test(&self) -> bool {
        self.env.store.settings().progress_sync.has_login() && self.asking.id.is_none()
    }

    #[cfg(test)]
    pub(in crate::screens::settings) fn set_tested(&mut self, result: Result<(), SyncError>) {
        self.tested = Some(result);
    }
}

impl Page for SyncServerPage {
    fn id(&self) -> PageId {
        PageId::SyncServer
    }

    fn sections(&self) -> Vec<Section> {
        let s = self.env.store.settings();
        let sync = &s.progress_sync;
        let preset = index(&PRESETS, &sync.preset);
        let mut preset_row = Row::choice("preset", tr("Server"), preset_names().to_vec(), Some(preset))
            .search(tr("Sync server"))
            .keywords(&["bookorbit", "koreader", "kosync", "сервер"]);
        if sync.preset == Preset::Koreader {
            preset_row = preset_row.note(koreader_note());
        }
        let mut rows = vec![preset_row];
        if sync.preset != Preset::Koreader {
            let unset = |value: &str| {
                if value.is_empty() { tr("Not set").to_owned() } else { value.to_owned() }
            };
            rows.push(
                Row::link("address", tr("Address"))
                    .value(unset(&sync.address))
                    .search(tr("Sync server address"))
                    .keywords(&["server", "url", "адрес"]),
            );
            if is_plain_http(sync.address.trim()) {
                rows.push(Row::text("http_warning", http_warning()));
            }
        }
        rows.push(Row::custom("login", tr("Username and password")).keywords(&[
            "login",
            "account",
            "user name",
            "логин",
            "пароль",
        ]));
        let note = match (self.asking.id, &self.tested) {
            (Some(_), _) => tr("Testing the connection…").to_owned(),
            (None, Some(Ok(()))) => tr("Connected: the address and login work.").to_owned(),
            (None, Some(Err(SyncError::Network(_)))) => tr("Couldn't reach the server.").to_owned(),
            (None, Some(Err(e))) => format!("{e}."),
            (None, None) => tr("Checks the address and login without syncing.").to_owned(),
        };
        rows.push(Row::custom("test", tr("Test connection")).keywords(&["check", "login", "проверка"]).note(note));
        // Two sections, so the login and the test start the second column
        // on a screen held sideways.
        let login = rows.split_off(rows.len() - 2);
        vec![Section::new(rows), Section::new(login)]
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
        self.test.enabled = self.can_test();
        self.test.place(rect, cx.theme);
        self.test.draw(cx);
    }

    fn custom_pressed(&self) -> u32 {
        u32::from(self.test.is_pressed())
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
        self.test.place(rect, cx.theme);
        self.test.enabled = self.can_test();
        if self.test.on_gesture(g) {
            self.tested = None;
            self.asking.ask(&self.env, cx);
        }
        Action::None
    }

    fn on_row(&mut self, id: RowId, event: RowEvent, cx: &mut EventCx) -> Action {
        match (id, event) {
            // Only the kind of server changes: the login stays for switching back.
            ("preset", RowEvent::Choose(i)) => {
                if save(&self.env.store, cx, "the sync server", |s| s.progress_sync.preset = PRESETS[i]) {
                    self.tested = None;
                }
            }
            ("address", RowEvent::Tap) => self.edit(Field::Address, cx.theme),
            _ => {}
        }
        Action::None
    }

    fn has_overlay(&self) -> bool {
        self.editing.is_some()
    }

    fn draw_overlay(&mut self, cx: &mut DrawCx) {
        if let Some((_, panel)) = &mut self.editing {
            panel.draw(cx);
        }
    }

    fn overlay_gesture(&mut self, g: &Gesture, cx: &mut EventCx) -> Action {
        let Some((_, panel)) = &mut self.editing else { return Action::None };
        match panel.on_gesture(g, cx.theme) {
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

    /// Takes the answer to the test sent, and no one else's.
    fn on_background(&mut self, cx: &mut EventCx) {
        let Some(result) = self.asking.answer(&self.env) else { return };
        match &result {
            Ok(()) => cx.toast("Connected", None),
            Err(e) => cx.toast(e.to_string(), None),
        }
        self.tested = Some(result);
        cx.redraw();
    }

    fn busy(&self) -> bool {
        self.asking.id.is_some()
    }

    /// As on the Progress sync page: an answer arriving during a rebuild
    /// would go unshown.
    fn can_auto_turn(&self) -> bool {
        self.asking.id.is_none()
    }
}
