//! The Progress sync and Server pages: the directions save and survive
//! Off, the password saves only as its MD5, switching servers keeps the
//! login, and Test connection and Sync now answer on their pages, Sync now
//! checking the book the reader has open.
use super::server::{Field, halves};
use super::*;
use crate::platform::TextInput;
use crate::screens::Screen;
use crate::screens::settings::screen::SettingsPage;
use crate::screens::settings::screen::tests::{draw, env, settle, tap, with_cx};
use crate::store::Store;
use crate::sync::service::Reply;
use crate::sync::service::tests::setup_with;
use crate::sync::{Config, Direction};

fn page(store: &Store) -> (Theme, Rect, SettingsPage<ProgressSyncPage>) {
    let (t, screen) = (Theme::for_dpi(300), Rect::new(0, 0, 1272, 1696));
    let mut page = SettingsPage::new(&t, screen, store.clone(), ProgressSyncPage::new(env(store)));
    draw(&mut page, &t, screen);
    (t, screen, page)
}

fn server_page(store: &Store) -> (Theme, Rect, SettingsPage<SyncServerPage>) {
    let (t, screen) = (Theme::for_dpi(300), Rect::new(0, 0, 1272, 1696));
    let mut page = SettingsPage::new(&t, screen, store.clone(), SyncServerPage::new(screen, env(store)));
    draw(&mut page, &t, screen);
    (t, screen, page)
}

/// The note under row `id`.
fn note<P: Page>(page: &SettingsPage<P>, id: RowId) -> Option<String> {
    let sections = page.page.sections();
    sections.iter().flat_map(|s| &s.rows).find(|r| r.id == id).and_then(|r| r.note.clone())
}

/// Types `text` into the open panel and presses the keyboard's Save; the toast.
fn type_and_save(page: &mut SettingsPage<SyncServerPage>, t: &Theme, screen: Rect, text: &str) -> Option<String> {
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
    let (t, screen, mut page) = server_page(&store);
    assert_eq!(PageId::SyncServer.summary(&store), "BookOrbit · login not set");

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

/// Each direction saves on its own, and turning sync Off hides every other
/// row but keeps both directions for turning it On again (§2 of the plan).
#[test]
fn off_hides_the_other_rows_and_keeps_the_directions() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::at(dir.path().join("data"));
    let (t, screen, mut page) = page(&store);
    assert_eq!(page.row_ids(), ["sync"], "Off shows only the Sync row");
    let on = page.control("sync").columns(2, 0)[1];
    tap(&mut page, &t, screen, on);
    draw(&mut page, &t, screen);
    assert_eq!(page.row_ids()[..3], ["sync", "check", "send"]);

    let check_manual = page.control("check").columns(2, 0)[1];
    tap(&mut page, &t, screen, check_manual);
    let sync = store.settings().progress_sync;
    assert_eq!((sync.check, sync.send), (Direction::Manual, Direction::Automatic));
    assert_eq!(PageId::ProgressSync.summary(&store), "BookOrbit · send only");
    draw(&mut page, &t, screen);
    let send_manual = page.control("send").columns(2, 0)[1];
    tap(&mut page, &t, screen, send_manual);
    assert_eq!(store.settings().progress_sync.send, Direction::Manual);
    assert_eq!(PageId::ProgressSync.summary(&store), "BookOrbit · Manual");
    draw(&mut page, &t, screen);
    let check_automatic = page.control("check").columns(2, 0)[0];
    tap(&mut page, &t, screen, check_automatic);
    assert_eq!(PageId::ProgressSync.summary(&store), "BookOrbit · check only");

    draw(&mut page, &t, screen);
    let off = page.control("sync").columns(2, 0)[0];
    tap(&mut page, &t, screen, off);
    draw(&mut page, &t, screen);
    assert_eq!(page.row_ids(), ["sync"]);
    assert_eq!(PageId::ProgressSync.summary(&store), "Off");
    tap(&mut page, &t, screen, on);
    let sync = store.settings().progress_sync;
    assert!(sync.on);
    assert_eq!((sync.check, sync.send), (Direction::Automatic, Direction::Manual), "kept through Off");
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
    let (t, screen, mut page) = server_page(&store);
    assert_eq!(PageId::SyncServer.summary(&store), "BookOrbit");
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
    let sync = setup_with(Some(Direction::Manual), Box::new(|_, _, _| Ok(None)));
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
    let (t, screen, mut server) = server_page(&store);
    assert!(!server.page.test.enabled, "no address yet");
    store.update_settings(|s| s.progress_sync.address = "https://sync.example".into()).unwrap();
    draw(&mut server, &t, screen);
    assert!(server.page.test.enabled);
    let test = server.page.test.rect();
    tap(&mut server, &t, screen, test);
    assert_eq!(settle(&mut server, &t, screen).as_deref(), Some("Connected"));
    assert_eq!(sync.fake.requests(), ["check"]);
    assert_eq!(note(&server, "test").as_deref(), Some("Connected: the address and login work."));

    // The reader's open book is checked too.
    sync.service.set_open(sync.book.clone(), 3);
    let (t, screen, mut page) = page(&store);
    let sync_now = page.page.sync_now.rect();
    tap(&mut page, &t, screen, sync_now);
    assert_eq!(settle(&mut page, &t, screen).as_deref(), Some("Synced"));
    assert_eq!(sync.fake.requests(), ["check", "GET a.epub"]);
    assert!(matches!(&sync.service.take_pulls()[..], [Reply::Pulled { generation: 3, .. }]));
    assert_eq!(note(&page, "actions").as_deref(), Some("Synced just now."));
    store.update_settings(|s| s.progress_sync.username = "other".into()).unwrap();
    let idle = "Sends positions not sent yet and checks the open book.";
    assert_eq!(note(&page, "actions").as_deref(), Some(idle), "another login's result isn't shown");
}

/// A 401's note shows while either direction is Automatic: that one waits
/// for a new login. With both Manual, nothing waits.
#[test]
fn the_stopped_note_shows_while_either_direction_is_automatic() {
    use Direction::{Automatic as A, Manual as M};
    let login = Config { address: "https://sync.example".into(), username: "reader".into(), ..Config::default() };
    let status = Status { stopped: Some(login.login()), ..Status::default() };
    for (check, send, stopped) in [(A, M, true), (M, A, true), (M, M, false)] {
        let sync = Config { on: true, check, send, ..login.clone() };
        let note = status_note(Some(&status), &sync, 0);
        assert_eq!(note.starts_with("Wrong username"), stopped, "{check:?} checking, {send:?} sending: {note}");
    }
}
