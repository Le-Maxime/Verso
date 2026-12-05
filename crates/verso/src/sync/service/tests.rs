use super::*;
use crate::document::Position;
use crate::sync::Preset;
use std::path::Path;

/// A server in memory: one record per key, and every request it saw.
#[derive(Default)]
struct Fake {
    records: Mutex<std::collections::HashMap<String, Remote>>,
    requests: Mutex<Vec<String>>,
    /// Answers every request while set.
    error: Mutex<Option<SyncError>>,
    clock: Mutex<u64>,
}
impl Fake {
    fn requests(&self) -> Vec<String> {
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

struct Setup {
    _dir: tempfile::TempDir,
    data: PathBuf,
    book: Book,
    fake: Arc<Fake>,
    config: Arc<Mutex<Config>>,
    service: Service,
}

/// A service in `mode` with the device id KINDLE and one book, a.epub.
fn setup(mode: Mode) -> Setup {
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
        mode,
        preset: Preset::Other,
        address: "https://sync.example".into(),
        username: "reader".into(),
        key: "5f4d".into(),
    }));
    let (server, settings) = (fake.clone(), config.clone());
    let hooks = Hooks {
        config: Box::new(move || lock(&settings).clone()),
        server: Box::new(move |_, device_id| Box::new(Handle(server.clone(), device_id.into()))),
        reach: Box::new(|_| Ok(None)),
        seen: Box::new(|_| None),
    };
    let service = Service::with(State::path(&data), hooks);
    Setup { _dir: dir, data, book, fake, config, service }
}
impl Setup {
    fn push(&self, position: &str) {
        let local = Local { position: Position(position.into()), progress: 5000, at: 1 };
        self.service.send(Job::Push { book: self.book.clone(), local, trigger: Trigger::Close });
        self.service.wait_idle();
    }
    fn state(&self) -> State {
        State::load(&State::path(&self.data))
    }
    fn record(&self, device_id: &str, timestamp: u64) {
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
    let t = setup(Mode::Automatic);
    t.record("PHONE", 500);
    t.push("/body/p[1]");
    assert_eq!(t.fake.requests(), ["GET a.epub"], "read, and not overwritten");
    assert!(t.state().pending.is_empty(), "dropped from pending: the next open offers the phone's position");
}

#[test]
fn our_own_record_is_overwritten_and_a_pull_carries_the_generation() {
    let t = setup(Mode::Automatic);
    t.record("KINDLE", 500);
    t.push("/body/p[1]");
    assert_eq!(t.fake.requests(), ["GET a.epub", "PUT a.epub /body/p[1]"]);
    let state = t.state();
    assert!(state.pending.is_empty());
    assert_eq!(state.pushed.get("a"), Some(&1000), "the server's timestamp is kept");
    t.service.send(Job::Pull { book: t.book.clone(), generation: 7, trigger: Trigger::Open });
    t.service.wait_idle();
    let [Reply::Pulled { generation: 7, id, remote: Some(remote), pushed: 1000 }] = &t.service.take_replies()[..]
    else {
        panic!("one pull reply for generation 7");
    };
    assert_eq!((id.as_str(), remote.device_id.as_str()), ("a", "KINDLE"));
}

#[test]
fn manual_never_sends_by_itself() {
    let t = setup(Mode::Manual);
    t.push("/body/p[1]");
    t.service.send(Job::Pull { book: t.book.clone(), generation: 1, trigger: Trigger::Open });
    t.service.send(Job::Flush { trigger: Trigger::Joined });
    t.service.wait_idle();
    assert!(t.fake.requests().is_empty());
    assert!(t.service.take_replies().is_empty());
    assert!(t.state().pending.contains_key("a"), "queued for Sync now");
    t.service.send(Job::SyncNow { open: None });
    t.service.wait_idle();
    assert_eq!(t.fake.requests(), ["GET a.epub", "PUT a.epub /body/p[1]"]);
    assert_eq!(t.service.take_replies(), [Reply::Synced(Ok(()))]);
}

#[test]
fn a_401_stops_automatic_sync_until_the_login_changes() {
    let t = setup(Mode::Automatic);
    *lock(&t.fake.error) = Some(SyncError::Unauthorized);
    t.push("/body/p[1]");
    assert_eq!(t.fake.requests().len(), 1);
    assert!(t.service.status().stopped);
    *lock(&t.fake.error) = None;
    t.push("/body/p[2]");
    t.service.send(Job::Flush { trigger: Trigger::Joined });
    t.service.send(Job::Pull { book: t.book.clone(), generation: 1, trigger: Trigger::Open });
    t.service.wait_idle();
    assert_eq!(t.fake.requests().len(), 1, "nothing goes out with the same login");
    assert_eq!(t.state().pending.get("a").map(|l| l.position.0.as_str()), Some("/body/p[2]"), "kept to send");
    lock(&t.config).key = "a1b2".into();
    t.service.send(Job::Flush { trigger: Trigger::Joined });
    t.service.wait_idle();
    assert_eq!(t.fake.requests()[1..], ["GET a.epub", "PUT a.epub /body/p[2]"]);
    assert!(!t.service.status().stopped);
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
