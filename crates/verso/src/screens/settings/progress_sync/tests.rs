//! The Progress sync page: the password saves only as its MD5, switching
//! servers keeps the login, and Test connection and Sync now answer on the
//! page, Sync now checking the book the reader has open.
use super::*;
use crate::screens::Screen;
use crate::screens::settings::screen::SettingsPage;
use crate::screens::settings::screen::tests::{draw, env, settle, tap, with_cx};
use crate::store::Store;
use crate::sync::service::Reply;
use crate::sync::service::tests::setup_with;
use crate::sync::{Config, Direction};

fn page(store: &Store) -> (Theme, Rect, SettingsPage<ProgressSyncPage>) {
    let (t, screen) = (Theme::for_dpi(300), Rect::new(0, 0, 1272, 1696));
    let mut page = SettingsPage::new(&t, screen, store.clone(), ProgressSyncPage::new(screen, env(store)));
    draw(&mut page, &t, screen);
    (t, screen, page)
}

/// The note under the buttons.
fn note(page: &SettingsPage<ProgressSyncPage>) -> Option<String> {
    let sections = page.page.sections();
    sections.iter().flat_map(|s| &s.rows).find(|r| r.id == "actions").and_then(|r| r.note.clone())
}

/// Types `text` into the open panel and presses the keyboard's Save; the toast.
fn type_and_save(page: &mut SettingsPage<ProgressSyncPage>, t: &Theme, screen: Rect, text: &str) -> Option<String> {
    let mut redraw = false;
    with_cx(t, screen, &mut redraw, |cx| {
        assert!(page.on_text_input(&TextInput::Clear, cx));
        assert!(page.on_text_input(&TextInput::Insert(text.into()), cx));
        assert!(page.on_text_input(&TextInput::Submit, cx));
    })
}

#[test]
fn saving_a_password_stores_only_its_md5() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::at(dir.path().join("data"));
    let (t, screen, mut page) = page(&store);
    assert_eq!(page.row_ids(), ["mode"], "Off shows only the mode");
    let manual = page.control("mode").columns(3, 0)[1];
    tap(&mut page, &t, screen, manual);
    assert_eq!(PageId::ProgressSync.summary(&store), "Manual · BookOrbit");
    draw(&mut page, &t, screen);

    let password = halves(page.control("login"), &t).1;
    tap(&mut page, &t, screen, password);
    assert!(page.page.has_overlay() && !page.can_auto_turn(), "typed text would be lost");
    let typing = page.page.editing.as_ref().map(|(field, panel)| (*field, panel.field.value()));
    assert_eq!(typing, Some((Field::Password, "")), "the password is never shown again");
    type_and_save(&mut page, &t, screen, "hunter2");
    assert!(!page.page.has_overlay());
    assert_eq!(store.settings().progress_sync.key, "2ab96390c7dbe3439de74d0c9b0b1767");
    let saved = std::fs::read_to_string(dir.path().join("data/settings.json")).unwrap();
    assert!(!saved.contains("hunter2"), "{saved}");

    // An address needs its scheme; a plain HTTP one shows the warning.
    draw(&mut page, &t, screen);
    assert!(!page.row_ids().contains(&"http_warning"));
    let address = page.control("address");
    tap(&mut page, &t, screen, address);
    let toast = type_and_save(&mut page, &t, screen, "sync.example.lan");
    assert_eq!(toast.as_deref(), Some("Start the address with https:// or http://"));
    assert!(page.page.has_overlay(), "kept for fixing");
    type_and_save(&mut page, &t, screen, " http://sync.example.lan:3000 ");
    assert_eq!(store.settings().progress_sync.address, "http://sync.example.lan:3000");
    draw(&mut page, &t, screen);
    assert!(page.row_ids().contains(&"http_warning"));
}

#[test]
fn switching_presets_keeps_the_login() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::at(dir.path().join("data"));
    let login = Config {
        on: true,
        preset: Preset::BookOrbit,
        address: "https://books.example".into(),
        username: "reader".into(),
        key: "5f4dcc3b5aa765d61d8327deb882cf99".into(),
        ..Config::default()
    };
    store.update_settings(|s| s.progress_sync = login.clone()).unwrap();
    let (t, screen, mut page) = page(&store);
    let presets = page.control("preset").columns(3, 0);
    tap(&mut page, &t, screen, presets[1]);
    assert_eq!(store.settings().progress_sync, Config { preset: Preset::Koreader, ..login.clone() });
    draw(&mut page, &t, screen);
    assert!(!page.row_ids().contains(&"address"), "KOReader's server has its own address");
    tap(&mut page, &t, screen, presets[2]);
    assert_eq!(store.settings().progress_sync, Config { preset: Preset::Other, ..login });
    draw(&mut page, &t, screen);
    assert!(page.row_ids().contains(&"address"));
}

#[test]
fn test_connection_and_sync_now_answer_on_the_page() {
    let sync = setup_with(Some(Direction::Manual), Box::new(|_, _| Ok(None)));
    let store = Store::at(sync.data.clone()).with_sync(sync.service.clone());
    store
        .update_settings(|s| {
            s.progress_sync =
                // The service's login, so its result shows as this login's.
                Config {
                    on: true,
                    check: Direction::Manual,
                    send: Direction::Manual,
                    preset: Preset::Other,
                    username: "reader".into(),
                    key: "5f4d".into(),
                    ..Config::default()
                }
        })
        .unwrap();
    let (t, screen, mut page) = page(&store);
    assert!(!page.page.test.enabled, "no address yet");
    store.update_settings(|s| s.progress_sync.address = "https://sync.example".into()).unwrap();
    draw(&mut page, &t, screen);
    assert!(page.page.test.enabled);
    let test = page.page.test.rect();
    tap(&mut page, &t, screen, test);
    assert_eq!(settle(&mut page, &t, screen).as_deref(), Some("Connected"));
    assert_eq!(sync.fake.requests(), ["check"]);

    // The reader's open book is checked too.
    sync.service.set_open(sync.book.clone(), 3);
    draw(&mut page, &t, screen);
    let sync_now = page.page.sync_now.rect();
    tap(&mut page, &t, screen, sync_now);
    assert_eq!(settle(&mut page, &t, screen).as_deref(), Some("Synced"));
    assert_eq!(sync.fake.requests(), ["check", "GET a.epub"]);
    assert!(matches!(&sync.service.take_pulls()[..], [Reply::Pulled { generation: 3, .. }]));
    assert_eq!(note(&page).as_deref(), Some("Synced just now."));
    store.update_settings(|s| s.progress_sync.username = "other".into()).unwrap();
    let idle = "Sends positions not sent yet and checks the open book.";
    assert_eq!(note(&page).as_deref(), Some(idle), "another login's result isn't shown");
}

/// A 401's note shows while either direction is Automatic: that one waits
/// for a new login. With both Manual, nothing waits.
#[test]
fn the_stopped_note_shows_while_either_direction_is_automatic() {
    use Direction::{Automatic as A, Manual as M};
    let login = Config { address: "https://sync.example".into(), username: "reader".into(), ..Config::default() };
    let status = Status { stopped: Some(login.clone()), ..Status::default() };
    for (check, send, stopped) in [(A, M, true), (M, A, true), (M, M, false)] {
        let sync = Config { on: true, check, send, ..login.clone() };
        let note = status_note(Some(&status), &sync, 0);
        assert_eq!(note.starts_with("Wrong username"), stopped, "{check:?} checking, {send:?} sending: {note}");
    }
}
