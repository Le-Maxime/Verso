//! Installing, updating and removing packs against a local server, with
//! the real dictionary worker swapping them in.
use super::*;
use crate::dictionary::sets::{DEFAULT, Edit};
use crate::dictionary::worker::{Reply, State, Worker};
use crate::net::tests::{Reply as Serve, Server};
use std::collections::HashMap;
use std::sync::atomic::AtomicU64;
use verso_update::{CATALOG_FORMAT, Languages};

const CATALOG: &[u8] = include_bytes!("../../../../verso-update/testdata/catalog.json");
const CATALOG_SIG: &str = include_str!("../../../../verso-update/testdata/catalog.json.minisig");
const CATALOG_RELEASE_SIG: &str = include_str!("../../../../verso-update/testdata/catalog.json.release.minisig");
const CATALOG_KEY: &str = include_str!("../../../../verso-update/testdata/catalog.pub");

/// A pack's archive as `vdict-build` lays it out: `word` defined as
/// `text`, with a prebuilt index and `pack.json`.
fn pack(id: &str, from: &str, version: &str, word: &str, text: &str) -> (Pack, Vec<u8>) {
    let dir = tempfile::tempdir().unwrap();
    let ifo = dir.path().join(format!("{id}.ifo"));
    let mut idx = word.as_bytes().to_vec();
    idx.push(0);
    idx.extend_from_slice(&0u32.to_be_bytes());
    idx.extend_from_slice(&(text.len() as u32).to_be_bytes());
    fs::write(ifo.with_extension("idx"), &idx).unwrap();
    fs::write(ifo.with_extension("dict"), text).unwrap();
    fs::write(
        &ifo,
        format!(
            "StarDict's dict ifo file\nversion=3.0.0\nbookname={id}\nwordcount=1\nidxfilesize={}\nsametypesequence=m\n",
            idx.len()
        ),
    )
    .unwrap();
    let info = super::super::Info::read(&ifo).unwrap();
    verso_dict::build_prebuilt(&ifo, &info, text.len() as u64, &ifo.with_extension("vindex")).unwrap();
    fs::write(dir.path().join("pack.json"), format!(r#"{{"id":"{id}","version":"{version}"}}"#)).unwrap();
    fs::write(dir.path().join("LICENSE.txt"), "Test licence").unwrap();
    let mut tar = tar::Builder::new(flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast()));
    let mut unpacked = 0;
    for ext in ["ifo", "idx", "dict", "vindex"] {
        let name = format!("{id}.{ext}");
        unpacked += fs::metadata(dir.path().join(&name)).unwrap().len();
        tar.append_path_with_name(dir.path().join(&name), &name).unwrap();
    }
    for name in ["pack.json", "LICENSE.txt"] {
        unpacked += fs::metadata(dir.path().join(name)).unwrap().len();
        tar.append_path_with_name(dir.path().join(name), name).unwrap();
    }
    let bytes = tar.into_inner().unwrap().finish().unwrap();
    let sha256 = verso_update::sha256_hex(&bytes);
    let pack = Pack {
        id: id.into(),
        version: version.into(),
        name: format!("{id} (test)"),
        description: String::new(),
        kind: "dictionary".into(),
        languages: Languages { from: from.into(), to: "en".into() },
        variant: "full".into(),
        download: bytes.len() as u64,
        unpacked,
        archive: format!("{id}-{}.tar.gz", &sha256[..16]),
        sha256,
        index_format: verso_dict::INDEX_FORMAT,
        licence: "CC BY-SA 4.0".into(),
        attribution: "Test data.".into(),
        source_url: "https://example.org/".into(),
        min_app: "0.1.0".parse().unwrap(),
    };
    (pack, bytes)
}

/// A data folder, its dictionary worker, a server whose files a test can
/// change, and `Downloads` with a fake device.
struct Bench {
    root: PathBuf,
    _dir: tempfile::TempDir,
    store: Store,
    server: Server,
    files: Arc<Mutex<HashMap<String, Serve>>>,
    free: Arc<AtomicU64>,
    downloads: Downloads,
}

impl Bench {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(dir.path()).unwrap();
        let store = Store::at(root.join("data"));
        store.save_dictionary_folders(&[]).unwrap();
        let files: Arc<Mutex<HashMap<String, Serve>>> = Default::default();
        let served = files.clone();
        let server =
            Server::answering(move |r| served.lock().unwrap().get(&r.path).cloned().unwrap_or(Serve::Status(404)));
        let free = Arc::new(AtomicU64::new(1 << 40));
        let downloads = Self::downloads(&store, &server, &free);
        Self { root, _dir: dir, store, server, files, free, downloads }
    }

    fn downloads(store: &Store, server: &Server, free: &Arc<AtomicU64>) -> Downloads {
        let space = free.clone();
        let device = Device {
            reach: Box::new(|_| Ok(None)),
            keep_awake: Box::new(|| None),
            free_space: Box::new(move |_| Ok(space.load(Ordering::Relaxed))),
        };
        let source = Source { url: server.url("/catalog.json"), keys: vec![CATALOG_KEY.into()] };
        let folder = Folder::new(store.dictionary_downloads_dir());
        let mut downloads = Downloads::with(folder, source, "0.2.0".parse().unwrap(), device, Service::shared(store));
        let short = Duration::from_millis(500);
        downloads.timeouts = Timeouts { connect: short, total: short, idle: short, ..Timeouts::default() };
        downloads
    }

    /// Serves `packs`' archives and offers them as a just-fetched catalog.
    fn offer(&self, packs: &[&(Pack, Vec<u8>)]) {
        for (pack, bytes) in packs {
            self.serve(pack, Serve::Ranged(bytes.clone()));
        }
        let packs = packs.iter().map(|(p, _)| p.clone()).collect();
        self.downloads.set_catalog(Arc::new(Catalog { format: CATALOG_FORMAT, generated: "2026-12-02".into(), packs }));
    }

    fn serve(&self, pack: &Pack, reply: Serve) {
        self.files.lock().unwrap().insert(format!("/{}", pack.archive), reply);
    }

    /// Runs a job on this thread, as the download thread would.
    fn run(&self, job: Job, battery: Option<Battery>) -> Option<InstallError> {
        let (Job::Install(id) | Job::Remove(id)) = &job else { unreachable!() };
        assert!(self.downloads.enqueue(&job));
        self.downloads.run(&job, battery);
        let status = self.downloads.status();
        assert_eq!((status.working, status.queued.len()), (None, 0));
        status.failed.into_iter().find(|(f, _)| f == id).map(|(_, e)| e)
    }

    fn install(&self, id: &str) -> Option<InstallError> {
        self.run(Job::Install(id.into()), None)
    }

    fn pack_dir(&self, id: &str) -> PathBuf {
        self.store.dictionary_downloads_dir().join(id)
    }

    fn ifo(&self, id: &str) -> String {
        self.pack_dir(id).join(format!("{id}.ifo")).to_string_lossy().into_owned()
    }

    fn worker(&self) -> Worker {
        Worker::new(self.store.clone(), Waker::new(|| {}))
    }

    fn preferences(&self) -> crate::dictionary::sets::Preferences {
        let text = fs::read_to_string(self.store.dictionary_preferences()).unwrap();
        crate::dictionary::sets::Preferences::parse(&text).unwrap().0
    }
}

/// Waits for the complete answer to `id`.
fn answer(worker: &Worker, id: u64) -> Reply {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(reply) = worker.receive()
            && reply.id == id
            && reply.complete
        {
            return reply;
        }
        assert!(Instant::now() < deadline, "no answer");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The definition text a lookup of `word` shows, if any.
fn define(worker: &Worker, word: &str) -> Option<String> {
    match answer(worker, worker.lookup(word.into(), false)).state {
        Some(State::Definition { entries, .. }) => {
            Some(entries.iter().flat_map(|e| &e.blocks).map(|b| b.text.as_str()).collect())
        }
        Some(State::Error(e)) => panic!("{e}"),
        _ => None,
    }
}

fn enabled(p: &crate::dictionary::sets::Preferences, set: &str) -> Vec<(String, bool)> {
    p.set(set).dictionaries.iter().map(|d| (d.id.clone(), d.disabled)).collect()
}

#[test]
fn installing_adopts_the_index_joins_a_set_and_an_update_keeps_choices() {
    let b = Bench::new();
    let worker = b.worker();
    worker.edit(Edit::Create { id: "german".into(), name: "German".into() });
    worker.edit(Edit::Languages { set: "german".into(), languages: vec!["de".into()] });
    let de = pack("de-test", "de", "1111111111111111", "hund", "dog");
    let en = pack("en-test", "en", "2222222222222222", "dog", "a domestic animal");
    b.offer(&[&de, &en]);
    assert_eq!(b.install("de-test"), None);
    assert_eq!(b.install("en-test"), None);

    // The prebuilt index is in the cache: the first lookup builds nothing.
    let cache = b.store.dictionary_cache();
    assert!(verso_dict::Index::prepared(Path::new(&b.ifo("en-test")), &cache));
    assert!(!b.pack_dir("en-test").join("en-test.vindex").exists());
    assert_eq!(define(&worker, "dog").as_deref(), Some("a domestic animal"));
    let status = b.downloads.status();
    let installed: Vec<_> = status.installed.packs.iter().map(|p| (p.id.as_str(), p.version.as_str())).collect();
    assert_eq!(installed, [("de-test", "1111111111111111"), ("en-test", "2222222222222222")]);
    // German joins the German set; English, without a set, Default.
    let p = b.preferences();
    assert_eq!(enabled(&p, "german"), [(b.ifo("de-test"), false), (b.ifo("en-test"), true)]);
    assert_eq!(enabled(&p, DEFAULT), [(b.ifo("en-test"), false), (b.ifo("de-test"), true)]);

    // The user's choices: German first and on in Default, English off.
    worker.edit(Edit::Disabled { set: DEFAULT.into(), dictionary: b.ifo("de-test"), disabled: false });
    worker.edit(Edit::MoveDictionary { set: DEFAULT.into(), dictionary: b.ifo("de-test"), position: 0 });
    let id = worker.edit(Edit::Disabled { set: DEFAULT.into(), dictionary: b.ifo("en-test"), disabled: true });
    answer_catalog(&worker, id);
    let before = b.preferences();
    assert_eq!(enabled(&before, DEFAULT), [(b.ifo("de-test"), false), (b.ifo("en-test"), true)]);

    let de2 = pack("de-test", "de", "3333333333333333", "hund", "dog, updated");
    b.offer(&[&de2, &en]);
    assert_eq!(b.install("de-test"), None);
    assert_eq!(b.preferences(), before, "order, enabled state and sets are kept");
    assert_eq!(define(&worker, "hund").as_deref(), Some("dog, updated"));
    assert_eq!(b.downloads.status().installed.pack("de-test").unwrap().version, "3333333333333333");
    assert!(!b.store.dictionary_downloads_dir().join(".old/de-test").exists());
}

/// A stopped job stays in the channel: asking for the other job for the same
/// pack must not make it run in that one's place.
#[test]
fn a_stopped_job_never_runs_for_the_job_asked_for_next() {
    let b = Bench::new();
    let de = pack("de-test", "de", "1111111111111111", "hund", "dog");
    b.offer(&[&de]);
    assert_eq!(b.install("de-test"), None);
    let (remove, install) = (Job::Remove("de-test".into()), Job::Install("de-test".into()));

    // Remove, Stop, Update: the stopped removal doesn't delete the pack.
    assert!(b.downloads.enqueue(&remove));
    b.downloads.cancel("de-test");
    assert!(b.downloads.enqueue(&install));
    b.downloads.run(&remove, None);
    assert!(b.pack_dir("de-test").is_dir(), "the stopped removal didn't run");
    assert_eq!(b.downloads.status().queued, std::slice::from_ref(&install));
    b.downloads.run(&install, None);
    assert!(b.downloads.status().queued.is_empty());

    // Update, Stop, Remove: the stopped update doesn't take the removal's turn.
    assert!(b.downloads.enqueue(&install));
    b.downloads.cancel("de-test");
    assert!(b.downloads.enqueue(&remove));
    b.downloads.run(&install, None);
    assert_eq!(b.downloads.status().queued, std::slice::from_ref(&remove), "the stopped update didn't run");
    b.downloads.run(&remove, None);
    assert!(!b.pack_dir("de-test").exists(), "the removal asked for last ran");
}

/// Edits answer with a catalog reply, not a complete lookup.
fn answer_catalog(worker: &Worker, id: u64) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while worker.receive().is_none_or(|r| r.id != id) {
        assert!(Instant::now() < deadline, "no answer");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn an_interrupted_install_keeps_the_old_version_and_resumes() {
    let b = Bench::new();
    let old = pack("en-test", "en", "1111111111111111", "word", "old text");
    b.offer(&[&old]);
    assert_eq!(b.install("en-test"), None);

    // The connection drops halfway: the old version stays, the part is kept.
    let new = pack("en-test", "en", "2222222222222222", "word", "new text");
    b.offer(&[&new]);
    b.serve(&new.0, Serve::Cut(new.1.clone(), new.1.len() / 2));
    assert!(matches!(b.install("en-test"), Some(InstallError::Download(_))));
    let worker = b.worker();
    assert_eq!(define(&worker, "word").as_deref(), Some("old text"));
    assert_eq!(b.downloads.status().installed.pack("en-test").unwrap().version, "1111111111111111");
    let part = b.store.dictionary_downloads_dir().join(format!(".download/{}.tar.gz", new.0.sha256));
    assert_eq!(fs::metadata(&part).unwrap().len(), new.1.len() as u64 / 2);

    // The next try asks only for the rest.
    b.serve(&new.0, Serve::Ranged(new.1.clone()));
    assert_eq!(b.install("en-test"), None);
    let range = b.server.ranges.lock().unwrap().last().unwrap().1.clone();
    assert_eq!(range, Some(format!("bytes={}-", new.1.len() / 2)));
    assert_eq!(define(&worker, "word").as_deref(), Some("new text"));
    assert!(!part.exists());

    // Verso stopped mid-swap, the old version moved aside and the new one
    // not yet in: the next start puts the old one back.
    drop(worker);
    let downloads = b.store.dictionary_downloads_dir();
    fs::create_dir_all(downloads.join(".old")).unwrap();
    fs::rename(downloads.join("en-test"), downloads.join(".old/en-test")).unwrap();
    let store = Store::at(b.root.join("data"));
    let worker = Worker::new(store, Waker::new(|| {}));
    assert_eq!(define(&worker, "word").as_deref(), Some("new text"));
    assert!(!downloads.join(".old/en-test").exists());
}

#[test]
fn a_hash_mismatch_installs_nothing() {
    let b = Bench::new();
    let (pack, mut bytes) = pack("en-test", "en", "1111111111111111", "word", "text");
    b.offer(&[&(pack.clone(), bytes.clone())]);
    let last = bytes.len() - 1;
    bytes[last] ^= 0xff;
    b.serve(&pack, Serve::Ranged(bytes));
    assert!(matches!(b.install("en-test"), Some(InstallError::Damaged(_))));
    let folder = b.store.dictionary_downloads_dir();
    assert!(!folder.join("en-test").exists());
    assert!(!folder.join(".staging/en-test").exists());
    assert_eq!(fs::read_dir(folder.join(".download")).unwrap().count(), 0, "the damaged archive is deleted");
    assert!(Installed::read(&Folder::new(folder)).packs.is_empty());
    assert_eq!(define(&b.worker(), "word"), None);
}

#[test]
fn records_are_never_rewritten_from_a_failed_read() {
    let dir = tempfile::tempdir().unwrap();
    let folder = Folder::new(dir.path().join("downloads"));
    let cache = dir.path().join("cache");
    let (a, _) = pack("a", "en", "1111111111111111", "word", "text");
    let install = |p: &Pack| {
        let staged = dir.path().join("staged");
        fs::create_dir_all(&staged).unwrap();
        fs::write(staged.join("pack.json"), format!(r#"{{"id":"{}","version":"{}"}}"#, p.id, p.version)).unwrap();
        swap_in(&folder, p, &staged, &cache).unwrap();
    };
    // Unreadable, or from a newer Verso: left as it is.
    fs::create_dir_all(folder.installed()).unwrap();
    install(&a);
    assert!(folder.installed().is_dir());
    fs::remove_dir(folder.installed()).unwrap();
    fs::write(folder.installed(), r#"{"format":2,"records":[]}"#).unwrap();
    remove(&folder, "a", &cache).unwrap();
    assert_eq!(fs::read_to_string(folder.installed()).unwrap(), r#"{"format":2,"records":[]}"#);
    // Damaged: set aside, and the install recorded.
    fs::write(folder.installed(), "{broken").unwrap();
    install(&a);
    assert!(dir.path().join("downloads/installed.json.bad").exists());
    assert!(Installed::read(&folder).pack("a").is_some());
    // A pack.json that can't be read keeps its record; a pack gone drops it.
    let mut b = a.clone();
    b.id = "b".into();
    install(&b);
    fs::remove_file(folder.pack("a").join("pack.json")).unwrap();
    fs::create_dir(folder.pack("a").join("pack.json")).unwrap();
    fs::remove_dir_all(folder.pack("b")).unwrap();
    recover(&folder);
    let ids: Vec<_> = Installed::read(&folder).packs.into_iter().map(|p| p.id).collect();
    assert_eq!(ids, ["a"]);
}

#[test]
fn removing_during_a_lookup_is_safe() {
    let b = Bench::new();
    let p = pack("en-test", "en", "1111111111111111", "word", "text");
    b.offer(&[&p]);
    assert_eq!(b.install("en-test"), None);
    let worker = b.worker();
    assert_eq!(define(&worker, "word").as_deref(), Some("text"));
    let cache = b.store.dictionary_cache();
    assert!(verso_dict::Index::prepared(Path::new(&b.ifo("en-test")), &cache));

    // A lookup queued just before the removal (which cancels it: its
    // answer would be stale), and a match opened after it.
    worker.lookup("word".into(), false);
    assert_eq!(b.run(Job::Remove("en-test".into()), None), None);
    worker.open(&b.ifo("en-test"));
    assert_eq!(answer(&worker, worker.lookup("word".into(), false)).state, Some(State::Missing));

    assert!(!b.pack_dir("en-test").exists());
    assert!(!verso_dict::Index::prepared(Path::new(&b.ifo("en-test")), &cache));
    assert!(b.downloads.status().installed.packs.is_empty());
    assert!(enabled(&b.preferences(), DEFAULT).is_empty(), "forgotten, so installing again starts afresh");
    assert_eq!(b.run(Job::Remove("en-test".into()), None), Some(InstallError::NotInstalled));
}

#[test]
fn low_battery_or_too_little_space_refuses_before_downloading() {
    let b = Bench::new();
    let p = pack("en-test", "en", "1111111111111111", "word", "text");
    b.offer(&[&p]);
    let battery = |percent, charging| Some(Battery { percent, charging });
    let low = b.run(Job::Install("en-test".into()), battery(19, false));
    assert_eq!(low, Some(InstallError::LowBattery(19)));
    // A charger is enough; then space: the archive, the files and a margin.
    let needed = p.0.download + p.0.unpacked + SPACE_MARGIN;
    b.free.store(needed - 1, Ordering::Relaxed);
    let full = b.run(Job::Install("en-test".into()), battery(19, true));
    assert_eq!(full, Some(InstallError::NotEnoughSpace { needed, free: needed - 1 }));
    assert!(b.server.paths().is_empty(), "nothing was downloaded");
    b.free.store(needed, Ordering::Relaxed);
    assert_eq!(b.run(Job::Install("en-test".into()), battery(20, false)), None);
}

#[test]
fn the_catalog_is_verified_saved_and_shown_offline() {
    let b = Bench::new();
    let serve = |sig: &str| {
        let mut files = b.files.lock().unwrap();
        files.insert("/catalog.json".into(), Serve::Ok(CATALOG.to_vec()));
        files.insert("/catalog.json.minisig".into(), Serve::Ok(sig.as_bytes().to_vec()));
    };
    serve(CATALOG_SIG);
    b.downloads.run(&Job::Catalog, None);
    let status = b.downloads.status();
    assert_eq!(
        (status.catalog.as_ref().map(|c| c.packs.len()), status.fresh, status.catalog_error),
        (Some(3), true, None)
    );

    // Signed with a release key: refused, and the saved catalog stays.
    serve(CATALOG_RELEASE_SIG);
    b.downloads.run(&Job::Catalog, None);
    assert!(matches!(b.downloads.status().catalog_error, Some(InstallError::Catalog(_))));

    // Validly signed but older than the catalog shown: a replay, refused.
    let shown = b.downloads.status().catalog.unwrap();
    b.downloads.set_catalog(Arc::new(Catalog { generated: "2026-12-02".into(), ..(*shown).clone() }));
    serve(CATALOG_SIG);
    b.downloads.run(&Job::Catalog, None);
    let status = b.downloads.status();
    assert_eq!(status.catalog.unwrap().generated, "2026-12-02");
    assert_eq!(status.catalog_error, Some(InstallError::Stale("2026-12-01".into(), "2026-12-02".into())));

    // Offline, a new session shows the saved catalog.
    b.files.lock().unwrap().clear();
    let downloads = Bench::downloads(&b.store, &b.server, &b.free);
    downloads.run(&Job::Catalog, None);
    let status = downloads.status();
    assert_eq!(status.catalog.map(|c| c.packs.len()), Some(3));
    assert!(!status.fresh);
    let error = status.catalog_error.unwrap();
    assert_eq!(error, InstallError::Network(CheckError::Fetch(FetchError::Status(404))));
    assert_eq!(
        crate::screens::format::install_error_plain(&error, crate::i18n::L10n::default()),
        "The dictionary list wasn’t found on the server."
    );
}
