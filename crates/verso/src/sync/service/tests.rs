use super::*;
use crate::document::Position;
use crate::sync::{Direction, Preset};
use std::path::Path;

/// A server in memory: one record per key, and every request it saw.
#[derive(Default)]
pub(crate) struct Fake {
    records: Mutex<std::collections::HashMap<String, Remote>>,
    requests: Mutex<Vec<String>>,
    /// Answers every request while set.
    error: Mutex<Option<SyncError>>,
    clock: Mutex<u64>,
    /// The request timeout each server was built with.
    bounds: Mutex<Vec<Option<Duration>>>,
}
impl Fake {
    pub(crate) fn requests(&self) -> Vec<String> {
        lock(&self.requests).clone()
    }
    fn answer(&self, what: String) -> Result<(), SyncError> {
        lock(&self.requests).push(what);
        lock(&self.error).clone().map_or(Ok(()), Err)
    }
}
struct Handle(Arc<Fake>, String);
impl Server for Handle {
    fn book_key(&self, path: &Path) -> std::io::Result<Key> {
        Ok(Key(path.file_name().unwrap().to_string_lossy().into_owned()))
    }
    fn pull(&self, key: &Key) -> Result<Option<Remote>, SyncError> {
        self.0.answer(format!("GET {}", key.0))?;
        Ok(lock(&self.0.records).get(&key.0).cloned())
    }
    fn push(&self, key: &Key, local: &Local) -> Result<u64, SyncError> {
        self.0.answer(format!("PUT {} {}", key.0, local.position.0))?;
        let timestamp = {
            let mut clock = lock(&self.0.clock);
            *clock += 1000;
            *clock
        };
        let remote = Remote {
            position: Some(local.position.clone()),
            percent: Some(f64::from(local.progress) / 10_000.0),
            device: "Verso".into(),
            device_id: self.1.clone(),
            timestamp,
        };
        lock(&self.0.records).insert(key.0.clone(), remote);
        Ok(timestamp)
    }
    fn check(&self) -> Result<(), SyncError> {
        self.0.answer("check".into())
    }
}

pub(crate) struct Setup {
    _dir: tempfile::TempDir,
    pub data: PathBuf,
    pub book: Book,
    pub fake: Arc<Fake>,
    pub config: Arc<Mutex<Config>>,
    /// What `books/<id>.json` has seen, as the `seen` hook answers.
    pub stored: Arc<Mutex<Option<Seen>>>,
    pub service: Arc<Service>,
}

/// A service with sync On and both directions `direction` (Off for
/// `None`), the device id KINDLE and one book, a.epub,
/// whose requests may always go out.
fn setup(direction: Option<Direction>) -> Setup {
    setup_with(direction, Box::new(|_, _, _| Ok(None)))
}

/// The same, with Wi-Fi's rules in `reach`.
pub(crate) fn setup_with(direction: Option<Direction>, reach: Box<Reach>) -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().to_path_buf();
    let mut state = State::load(&State::path(&data));
    state.device_id = "KINDLE".into();
    state.save(&State::path(&data)).unwrap();
    let path = data.join("a.epub");
    std::fs::write(&path, b"a book").unwrap();
    let book = Book { id: "a".into(), path, seen: None };
    let fake = Arc::new(Fake::default());
    let config = Arc::new(Mutex::new(Config {
        on: direction.is_some(),
        check: direction.unwrap_or_default(),
        send: direction.unwrap_or_default(),
        preset: Preset::Other,
        address: "https://sync.example".into(),
        username: "reader".into(),
        key: "5f4d".into(),
        ..Config::default()
    }));
    let stored = Arc::new(Mutex::new(None));
    let (server, settings, read) = (fake.clone(), config.clone(), stored.clone());
    let hooks = Hooks {
        config: Box::new(move || lock(&settings).clone()),
        server: Box::new(move |_, device_id, bound| {
            lock(&server.bounds).push(bound);
            Box::new(Handle(server.clone(), device_id.into()))
        }),
        reach,
        seen: Box::new(move |_| lock(&read).clone()),
    };
    let service = Arc::new(Service::with(State::path(&data), hooks));
    Setup { _dir: dir, data, book, fake, config, stored, service }
}
impl Setup {
    fn push(&self, position: &str) {
        self.push_for(position, Trigger::Close);
    }
    pub(crate) fn push_for(&self, position: &str, trigger: Trigger) {
        let local = Local { position: Position(position.into()), progress: 5000, at: 1 };
        self.service.send(Job::Push { book: self.book.clone(), local, trigger, battery: None });
        self.service.wait_idle();
    }
    fn pull(&self, trigger: Trigger) {
        self.service.send(Job::Pull { book: self.book.clone(), generation: 1, trigger, battery: None });
        self.service.wait_idle();
    }
    pub(crate) fn state(&self) -> State {
        State::load(&State::path(&self.data))
    }
    pub(crate) fn record(&self, device_id: &str, timestamp: u64) {
        let remote = Remote {
            position: Some(Position("/body/p[9]".into())),
            percent: Some(0.9),
            device: "Phone".into(),
            device_id: device_id.into(),
            timestamp,
        };
        lock(&self.fake.records).insert("a.epub".into(), remote);
    }
}

#[test]
fn a_newer_remote_from_another_device_blocks_the_push() {
    let t = setup(Some(Direction::Automatic));
    t.record("PHONE", 500);
    t.push("/body/p[1]");
    assert_eq!(t.fake.requests(), ["GET a.epub"], "read, and not overwritten");
    assert!(t.state().pending.is_empty(), "dropped from pending: the next open offers the phone's position");
}

#[test]
fn our_own_record_is_overwritten_and_a_pull_carries_the_generation() {
    let t = setup(Some(Direction::Automatic));
    t.record("KINDLE", 500);
    t.push("/body/p[1]");
    assert_eq!(t.fake.requests(), ["GET a.epub", "PUT a.epub /body/p[1]"]);
    let state = t.state();
    assert!(state.pending.is_empty());
    assert_eq!(state.pushed.get("a"), Some(&1000), "the server's timestamp is kept");
    t.service.send(Job::Pull { book: t.book.clone(), generation: 7, trigger: Trigger::Open, battery: None });
    t.service.wait_idle();
    let [Reply::Pulled { generation: 7, id, remote: Some(remote), pushed: 1000, .. }] = &t.service.take_replies()[..]
    else {
        panic!("one pull reply for generation 7");
    };
    assert_eq!((id.as_str(), remote.device_id.as_str()), ("a", "KINDLE"));
}

/// Each direction works on its own: checking asks at open and wake, sending
/// goes at close and wake, and Manual waits for *Sync now*.
#[test]
fn each_direction_works_by_itself_and_manual_waits_for_sync_now() {
    use Direction::{Automatic as A, Manual as M};
    let (get, put1, put2) = ("GET a.epub", "PUT a.epub /body/p[1]", "PUT a.epub /body/p[2]");
    // The requests each moment makes: open, close, and the wake after a
    // sleep with Wi-Fi off.
    let rows = [
        (A, A, &[get][..], &[get, put1][..], &[get, get, put2][..]),
        (A, M, &[get], &[], &[get]),
        (M, A, &[], &[get, put1], &[get, put2]),
        (M, M, &[], &[], &[]),
    ];
    for (check, send, open, close, wake) in rows {
        let offline_sleep: Box<Reach> =
            Box::new(|trigger, _, _| if trigger == Trigger::Sleep { Err(Offline) } else { Ok(None) });
        let t = setup_with(Some(A), offline_sleep);
        let mut config = lock(&t.config);
        (config.check, config.send) = (check, send);
        drop(config);
        let mut seen = 0;
        let mut step = |what: &str, expected: &[&str]| {
            let requests = t.fake.requests();
            assert_eq!(requests[seen..], *expected, "{check:?} checking, {send:?} sending: {what}");
            seen = requests.len();
        };
        t.pull(Trigger::Open);
        step("open", open);
        t.push("/body/p[1]");
        step("close", close);
        t.push_for("/body/p[2]", Trigger::Sleep);
        t.pull(Trigger::Wake);
        step("wake", wake);
        let pulled = t.service.take_replies().len();
        assert_eq!(pulled, if check == A { 2 } else { 0 }, "{check:?} checking: replies");
        let id = t.service.ask(Asker::Drawer, Ask::SyncNow);
        t.service.wait_idle();
        assert_eq!(t.service.answer(id), Some(Ok(())));
        assert!(t.state().pending.is_empty(), "{check:?} checking, {send:?} sending: Sync now sends the rest");
    }
}

/// A wake with checking Manual still sends what is pending, under the
/// battery rule, and holds no Wi-Fi when nothing is.
#[test]
fn a_wake_sends_what_is_pending_under_the_battery_rule() {
    use crate::platform::wifi::{Radio, tests::FakeRadio};
    let (radio, keeper) = FakeRadio::auto_keeper();
    let (wifi, link) = (keeper.clone(), radio.clone());
    let reach = Box::new(move |trigger, battery, rule| {
        reach(&wifi, &|| link.link(), Duration::from_secs(5), trigger, battery, rule)
    });
    let t = setup_with(Some(Direction::Automatic), reach);
    lock(&t.config).check = Direction::Manual;
    let wake = |battery| {
        t.service.send(Job::Pull { book: t.book.clone(), generation: 1, trigger: Trigger::Wake, battery });
        t.service.send(Job::Flush { trigger: Trigger::Wake, battery });
        t.service.wait_idle();
    };
    wake(None);
    assert!(radio.calls().is_empty(), "nothing pending: no hold");
    t.push_for("/body/p[1]", Trigger::Sleep);
    assert!(t.state().pending.contains_key("a"), "sleep never turns Wi-Fi on");
    wake(Some(Battery { percent: 19, charging: false }));
    assert!(radio.calls().is_empty() && t.fake.requests().is_empty(), "below the default 20% rule");
    lock(&t.config).wifi = WifiRule::Never;
    wake(Some(Battery { percent: 90, charging: true }));
    assert!(radio.calls().is_empty() && t.fake.requests().is_empty(), "Never keeps Wi-Fi off");
    lock(&t.config).wifi = WifiRule::Battery10;
    wake(Some(Battery { percent: 15, charging: false }));
    assert_eq!(radio.calls(), ["wifi true"]);
    assert_eq!(t.fake.requests(), ["GET a.epub", "PUT a.epub /body/p[1]"], "sent once, without checking");
}

/// A record that stopped our send is offered when a pull doesn't reach the
/// server, with no request and no Wi-Fi, until it is seen, our push goes
/// through, or a check finds any other record.
#[test]
fn a_refused_push_is_answered_from_memory_until_dealt_with() {
    let reached = Arc::new(Mutex::new(0));
    let counter = reached.clone();
    let t = setup_with(
        Some(Direction::Automatic),
        Box::new(move |trigger, _, _| {
            *lock(&counter) += 1;
            if trigger == Trigger::Sleep { Err(Offline) } else { Ok(None) }
        }),
    );
    let pull = |book: &Book| {
        t.service.send(Job::Pull { book: book.clone(), generation: 4, trigger: Trigger::Open, battery: None });
        t.service.wait_idle();
        t.service.take_replies()
    };
    t.record("PHONE", 500);
    t.push("/body/p[1]");
    lock(&t.config).check = Direction::Manual;
    let (requests, reaches) = (t.fake.requests().len(), *lock(&reached));
    let [Reply::Pulled { generation: 4, remote: Some(remote), pushed: 0, .. }] = &pull(&t.book)[..] else {
        panic!("answered from memory");
    };
    assert_eq!((remote.device_id.as_str(), remote.timestamp), ("PHONE", 500));
    assert_eq!((t.fake.requests().len(), *lock(&reached)), (requests, reaches), "no request, no hold");
    // Seen by the reader: dropped.
    let seen = Book { seen: Some(Seen::of(remote)), ..t.book.clone() };
    assert!(pull(&seen).is_empty() && t.state().refused.is_empty());
    // Seen as books/<id>.json stores it: dropped.
    t.push("/body/p[1]");
    assert!(t.state().refused.contains_key("a"));
    *lock(&t.stored) = t.state().refused.get("a").map(Seen::of);
    assert!(pull(&t.book).is_empty() && t.state().refused.is_empty(), "stored as seen");
    *lock(&t.stored) = None;

    // Our later push, once allowed, drops it.
    t.record("PHONE", 600);
    t.push("/body/p[2]");
    assert!(t.state().refused.contains_key("a"));
    let seen =
        Book { seen: Some(Seen { timestamp: 600, device_id: "PHONE".into(), position: None }), ..t.book.clone() };
    t.service.send(Job::Push {
        book: seen,
        local: Local { position: Position("/body/p[3]".into()), progress: 1, at: 2 },
        trigger: Trigger::Close,
        battery: None,
    });
    t.service.wait_idle();
    assert!(t.state().refused.is_empty(), "sent over it");

    // A check that finds a newer record drops it: that reply offers it.
    t.record("PHONE", 5000);
    t.push("/body/p[4]");
    t.record("PHONE", 6000);
    lock(&t.config).check = Direction::Automatic;
    let [Reply::Pulled { remote: Some(checked), .. }] = &pull(&t.book)[..] else { panic!("checked") };
    assert_eq!(checked.timestamp, 6000);
    assert!(t.state().refused.is_empty());
    // A check that finds the same record keeps it; one that finds none
    // drops it.
    t.record("PHONE", 6500);
    t.push("/body/p[5]");
    assert_eq!(pull(&t.book).len(), 1);
    assert!(t.state().refused.contains_key("a"), "the same record");
    lock(&t.fake.records).clear();
    let [Reply::Pulled { remote: None, .. }] = &pull(&t.book)[..] else { panic!("checked") };
    assert!(t.state().refused.is_empty(), "the server has none");

    // A wake whose own send (left pending by sleep) is refused offers that
    // record at once.
    lock(&t.config).check = Direction::Manual;
    t.record("PHONE", 7000);
    t.push_for("/body/p[5]", Trigger::Sleep);
    t.service.send(Job::Pull { book: t.book.clone(), generation: 5, trigger: Trigger::Wake, battery: None });
    t.service.wait_idle();
    let [Reply::Pulled { remote: Some(woke), .. }] = &t.service.take_replies()[..] else { panic!("offered") };
    assert_eq!(woke.timestamp, 7000);
}

/// With checking Automatic, an open or a wake whose toggle is off is
/// answered from memory without a request; the other moment still checks.
#[test]
fn a_check_toggle_off_answers_that_moment_from_memory() {
    for (open, wake) in [(false, true), (true, false)] {
        let t = setup(Some(Direction::Automatic));
        t.record("PHONE", 500);
        t.push("/body/p[1]");
        let mut config = lock(&t.config);
        (config.check_on_open, config.check_on_wake) = (open, wake);
        drop(config);
        for (trigger, checks) in [(Trigger::Open, open), (Trigger::Wake, wake)] {
            let requests = t.fake.requests().len();
            t.pull(trigger);
            let replies = t.service.take_replies();
            assert!(matches!(&replies[..], [Reply::Pulled { remote: Some(_), .. }]), "{trigger:?} offers it");
            assert_eq!(t.fake.requests().len() - requests, usize::from(checks), "{trigger:?} checks: {checks}");
        }
    }
}

/// An open that can't reach the server falls back to the remembered record,
/// and a new login forgets every one.
#[test]
fn an_offline_open_falls_back_to_memory_and_a_new_login_forgets_it() {
    let offline = Arc::new(Mutex::new(false));
    let switch = offline.clone();
    let t = setup_with(
        Some(Direction::Automatic),
        Box::new(move |_, _, _| if *lock(&switch) { Err(Offline) } else { Ok(None) }),
    );
    t.record("PHONE", 500);
    t.push("/body/p[1]");
    *lock(&offline) = true;
    t.pull(Trigger::Open);
    assert!(matches!(&t.service.take_replies()[..], [Reply::Pulled { remote: Some(_), .. }]), "offline: from memory");
    // An option isn't the login; the username is.
    lock(&t.config).send_every = 15;
    t.pull(Trigger::Wake);
    assert_eq!(t.service.take_replies().len(), 1);
    // Online, a book that can't be named is answered from memory too.
    *lock(&offline) = false;
    let requests = t.fake.requests().len();
    let gone = Book { path: t.data.join("gone.epub"), ..t.book.clone() };
    t.service.send(Job::Pull { book: gone, generation: 1, trigger: Trigger::Open, battery: None });
    t.service.wait_idle();
    assert!(matches!(&t.service.take_replies()[..], [Reply::Pulled { remote: Some(_), .. }]), "unnamed: from memory");
    assert_eq!(t.fake.requests().len(), requests);
    *lock(&offline) = true;
    lock(&t.config).username = "someone".into();
    t.pull(Trigger::Open);
    assert!(t.service.take_replies().is_empty());
    assert!(t.state().refused.is_empty(), "forgotten with the old login");
}

#[test]
fn a_401_stops_automatic_sync_until_the_login_changes() {
    let t = setup(Some(Direction::Automatic));
    // Sending alone is Automatic: a 401 stops it.
    lock(&t.config).check = Direction::Manual;
    *lock(&t.fake.error) = Some(SyncError::Unauthorized);
    t.push("/body/p[1]");
    assert_eq!(t.fake.requests().len(), 1);
    assert!(t.service.status().stopped_for(&lock(&t.config)));
    *lock(&t.fake.error) = None;
    // Only the login lifts it: not an option or a direction.
    lock(&t.config).send_every = 15;
    t.push("/body/p[2]");
    t.service.send(Job::Flush { trigger: Trigger::Joined, battery: None });
    t.pull(Trigger::Wake);
    assert_eq!(t.fake.requests().len(), 1, "nothing goes out with the same login");
    assert_eq!(t.state().pending.get("a").map(|l| l.position.0.as_str()), Some("/body/p[2]"), "kept to send");
    // Checking alone is Automatic: stopped too.
    let mut config = lock(&t.config);
    (config.check, config.send) = (Direction::Automatic, Direction::Manual);
    drop(config);
    assert!(t.service.status().stopped_for(&lock(&t.config)), "a direction isn't the login");
    t.pull(Trigger::Open);
    assert_eq!(t.fake.requests().len(), 1, "checking waits too");
    lock(&t.config).send = Direction::Automatic;
    lock(&t.config).key = "a1b2".into();
    assert!(!t.service.status().stopped_for(&lock(&t.config)), "Settings stops saying so at once");
    t.service.send(Job::Flush { trigger: Trigger::Joined, battery: None });
    t.service.wait_idle();
    assert_eq!(t.fake.requests()[1..], ["GET a.epub", "PUT a.epub /body/p[2]"]);
    assert_eq!(t.service.status().stopped, None);
}

/// Test connection answers for the login: a 401 stops automatic sync, and a
/// success lifts the stop and a back-off, so a fixed address syncs again.
#[test]
fn test_connection_sets_and_lifts_the_stop_and_the_back_off() {
    let t = setup(Some(Direction::Automatic));
    *lock(&t.fake.error) = Some(SyncError::Network("no route".into()));
    t.push("/body/p[1]");
    *lock(&t.fake.error) = Some(SyncError::Unauthorized);
    let refused = t.service.ask(Asker::Settings, Ask::Check);
    t.service.wait_idle();
    assert!(t.service.status().stopped_for(&lock(&t.config)));
    *lock(&t.fake.error) = None;
    let accepted = t.service.ask(Asker::Settings, Ask::Check);
    t.service.send(Job::Flush { trigger: Trigger::Joined, battery: None });
    t.service.wait_idle();
    assert_eq!(t.fake.requests()[1..], ["check", "check", "GET a.epub", "PUT a.epub /body/p[1]"]);
    assert_eq!(t.service.status().stopped, None);
    assert_eq!(
        [t.service.answer(refused), t.service.answer(accepted)],
        [Some(Err(SyncError::Unauthorized)), Some(Ok(()))]
    );
}

/// Each asker takes only its own answer, a rebuilt page finds its question
/// again, Off answers too, and answers nobody takes don't pile up.
#[test]
fn answers_go_to_their_asker_and_never_pile_up() {
    // The thread waits for the test, so questions stay on their way.
    let (release, gate) = std::sync::mpsc::channel::<()>();
    let gate = Mutex::new(gate);
    let t = setup_with(
        Some(Direction::Manual),
        Box::new(move |_, _, _| {
            let _ = lock(&gate).recv_timeout(Duration::from_secs(10));
            Ok(None)
        }),
    );
    let check = t.service.ask(Asker::Settings, Ask::Check);
    let sync = t.service.ask(Asker::Drawer, Ask::SyncNow);
    assert_eq!(t.service.waiting(Asker::Settings), Some((check, Ask::Check)));
    assert_eq!(t.service.answer(check), None, "on its way");
    release.send(()).unwrap();
    release.send(()).unwrap();
    t.service.wait_idle();
    assert_eq!(t.service.waiting(Asker::Settings), None);
    assert_eq!(t.service.answer(sync), Some(Ok(())), "the drawer's, not Settings'");
    assert_eq!(t.service.answer(check), Some(Ok(())));

    lock(&t.config).on = false;
    let ids: Vec<u64> = (0..=MAX_REPLIES).map(|_| t.service.ask(Asker::Settings, Ask::Check)).collect();
    t.service.wait_idle();
    assert_eq!(t.service.answer(ids[MAX_REPLIES]), Some(Err(SyncError::Off)));
    assert!(matches!(t.service.answer(ids[0]), Some(Err(SyncError::Network(_)))), "dropped, not waited for");
    assert!(t.service.take_replies().len() < MAX_REPLIES);
}

#[test]
fn network_errors_back_off_in_steps_and_retry_after_wins() {
    let now = Instant::now();
    let mut backoff = Backoff::default();
    let mins = |m: u64| Duration::from_secs(m * 60);
    for (i, step) in [1, 5, 15, 15].into_iter().enumerate() {
        backoff.fail(now, None);
        assert_eq!(backoff.until, Some(now + mins(step)), "failure {}", i + 1);
        assert!(backoff.blocked(now + mins(step) - Duration::from_secs(1)));
        assert!(!backoff.blocked(now + mins(step)));
    }
    backoff.fail(now, Some(Duration::from_secs(30)));
    assert_eq!(backoff.until, Some(now + Duration::from_secs(30)));
    backoff.succeed();
    assert!(!backoff.blocked(now));
    backoff.fail(now, None);
    assert_eq!(backoff.until, Some(now + mins(1)), "a success starts the steps again");
}

#[test]
fn an_offline_read_is_pushed_on_the_next_join() {
    use crate::platform::wifi::{Radio, tests::FakeRadio};
    let (radio, keeper) = FakeRadio::auto_keeper();
    let (wifi, link) = (keeper.clone(), radio.clone());
    let reach = Box::new(move |trigger, battery, rule| {
        reach(&wifi, &|| link.link(), Duration::from_secs(5), trigger, battery, rule)
    });
    let t = setup_with(Some(Direction::Automatic), reach);
    t.push_for("/body/p[1]", Trigger::Reading);
    assert!(t.fake.requests().is_empty() && radio.calls().is_empty(), "reading never turns Wi-Fi on");
    assert!(t.state().pending.contains_key("a"));
    // Something else holds Wi-Fi; main.rs sends the flush once it joined.
    let hold = keeper.hold("a lookup");
    hold.wait_connected(Duration::from_secs(5)).unwrap();
    assert!(keeper.take_joined());
    t.service.send(Job::Flush { trigger: Trigger::Joined, battery: None });
    t.service.wait_idle();
    assert_eq!(t.fake.requests(), ["GET a.epub", "PUT a.epub /body/p[1]"]);
    assert!(t.state().pending.is_empty());
}

#[test]
fn the_battery_rule_stops_a_hold() {
    use crate::platform::wifi::{Keeper, Radio, tests::FakeRadio};
    use Trigger::*;
    use WifiRule::*;
    let at = |percent, charging| Some(Battery { percent, charging });
    let wait = Duration::from_secs(5);
    let cases = [
        // Never never holds, even charging or with unknown battery.
        (Open, at(90, false), Never, false),
        (Close, at(90, true), Never, false),
        (Wake, None, Never, false),
        // 15% against 10% and 20%, plus 30% boundary, charging and unknown.
        (Open, at(15, false), Battery10, true),
        (Open, at(15, false), Battery20, false),
        (Wake, at(29, false), Battery30, false),
        (Close, at(30, false), Battery30, true),
        (Open, at(15, true), Battery20, true),
        (Close, None, Battery30, true),
        // Always holds at any battery.
        (Open, at(5, false), Always, true),
        // Sync now holds whatever the battery or rule.
        (SyncNow, at(5, false), Never, true),
        // Everything else never holds Wi-Fi on.
        (Sleep, at(90, true), Always, false),
        (Reading, at(90, true), Always, false),
        (Joined, at(90, true), Always, false),
        (Retry, at(90, true), Always, false),
    ];
    for (trigger, battery, rule, holds) in cases {
        let (radio, keeper) = FakeRadio::auto_keeper();
        let got = reach(&keeper, &|| radio.link(), wait, trigger, battery, rule).map(|h| h.is_some());
        if holds {
            assert_eq!(got, Ok(true), "{trigger:?} {battery:?} {rule:?}");
            assert_eq!(radio.calls(), ["wifi true"], "{trigger:?} {battery:?} {rule:?}");
        } else {
            assert_eq!(got, Err(Offline), "{trigger:?} {battery:?} {rule:?}");
            assert!(radio.calls().is_empty() && !keeper.held(), "{trigger:?} {battery:?} {rule:?}");
        }
    }
    // Never (or below the battery rule) still uses Wi-Fi that is already connected.
    let (radio, keeper) = FakeRadio::auto_keeper();
    *radio.wifi.lock().unwrap() = true;
    assert_eq!(reach(&keeper, &|| radio.link(), wait, Open, at(5, false), Never).map(|h| h.is_some()), Ok(false));
    assert_eq!(reach(&keeper, &|| radio.link(), wait, Close, at(5, false), Battery20).map(|h| h.is_some()), Ok(false));
    assert!(radio.calls().is_empty() && !keeper.held());
    // With Automatic Wi-Fi off, Wi-Fi is the reader's.
    let radio = FakeRadio::new(true);
    let manual = Keeper::new(radio.clone(), false);
    assert_eq!(reach(&manual, &|| radio.link(), wait, Close, None, Always).map(|h| h.is_some()), Err(Offline));
    assert!(radio.calls().is_empty());
}

#[test]
fn sleep_sends_within_its_bound_and_doesnt_back_off() {
    let t = setup(Some(Direction::Automatic));
    *lock(&t.fake.error) = Some(SyncError::Network("Wi-Fi went off".into()));
    t.push_for("/body/p[1]", Trigger::Sleep);
    let bound = *lock(&t.fake.bounds).last().unwrap();
    assert!(bound.is_some_and(|b| b <= SLEEP_SEND), "the request gives up in time: {bound:?}");
    *lock(&t.fake.error) = None;
    t.pull(Trigger::Wake);
    assert_eq!(
        t.fake.requests()[1..],
        ["GET a.epub", "GET a.epub", "PUT a.epub /body/p[1]"],
        "the wake pulls, then sends"
    );
    assert_eq!(lock(&t.fake.bounds).last(), Some(&None), "and its requests have the usual timeout");
}

/// With sync On but an incomplete login, automatic jobs never call `reach`,
/// never hit the server and never queue `pending`, while `SyncNow` and
/// `Check` answer `NoLogin` without calling `reach`.
#[test]
fn without_a_login_nothing_reaches_or_queues_and_asks_answer_no_login() {
    let reached = Arc::new(Mutex::new(0));
    let counter = reached.clone();
    let t = setup_with(
        Some(Direction::Automatic),
        Box::new(move |_, _, _| {
            *lock(&counter) += 1;
            Ok(None)
        }),
    );
    lock(&t.config).key.clear();
    t.pull(Trigger::Open);
    t.push("/body/p[1]");
    t.service.send(Job::Flush { trigger: Trigger::Close, battery: None });
    let sync_id = t.service.ask(Asker::Settings, Ask::SyncNow);
    let check_id = t.service.ask(Asker::Settings, Ask::Check);
    t.service.wait_idle();
    assert_eq!(*lock(&reached), 0, "reach is never called");
    assert!(t.fake.requests().is_empty(), "server is never hit");
    assert!(t.state().pending.is_empty(), "nothing queued");
    assert_eq!(t.service.answer(sync_id), Some(Err(SyncError::NoLogin)));
    assert_eq!(t.service.answer(check_id), Some(Err(SyncError::NoLogin)));
}
