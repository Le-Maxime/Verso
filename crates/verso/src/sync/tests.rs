use super::state::State;
use super::*;
use crate::library::Stamp;
use md5::{Digest, Md5};

fn remote(timestamp: u64, device_id: &str, position: Option<&str>, percent: Option<f64>) -> Remote {
    Remote {
        position: position.map(|p| Position(p.into())),
        percent,
        device: "Phone".into(),
        device_id: device_id.into(),
        timestamp,
    }
}
fn seen(timestamp: u64, position: Option<&str>) -> Seen {
    Seen { timestamp, device_id: "PHONE".into(), position: position.map(|p| Position(p.into())) }
}

#[test]
fn partial_md5_matches_koreader() -> anyhow::Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    // `partial_md5_checksum` from KOReader's sidecar for this book. The
    // file is in the private testbooks/, so other checkouts skip it.
    let real = root.join("../../testbooks/kun-myths-ru.epub");
    if real.is_file() {
        assert_eq!(kosync::partial_md5(&real)?.0, "4d46c7391048f3488de9d01de1594a8b");
    } else {
        eprintln!("skipping {}: not here", real.display());
    }
    // Shorter than the later offsets (3565 bytes): samples at 0, 1024 and 4096.
    assert_eq!(kosync::partial_md5(&root.join("tests/fixtures/reader.epub"))?.0, "df8c1371a02f46fbf877e3027d6dc730");
    // A sample that would start at the very end stops the hash.
    let dir = tempfile::tempdir()?;
    let bytes: Vec<u8> = (0..5000u32).map(|i| (i * 7 % 251) as u8).collect();
    let hex = |d: &[u8]| d.iter().map(|b| format!("{b:02x}")).collect::<String>();
    for (len, samples) in [(0, vec![]), (1024, vec![(0, 1024)]), (5000, vec![(0, 1024), (1024, 2048), (4096, 5000)])] {
        let path = dir.path().join(format!("{len}.epub"));
        std::fs::write(&path, &bytes[..len])?;
        let mut want = Md5::new();
        for (start, end) in samples {
            want.update(&bytes[start..end]);
        }
        assert_eq!(kosync::partial_md5(&path)?.0, hex(&want.finalize()), "{len} bytes");
    }
    Ok(())
}

#[test]
fn state_caches_keys_by_stamp_and_a_broken_file_loads_empty_but_an_unreadable_one_fails() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = State::path(dir.path());
    let mut state = State::load(&path)?;
    assert_eq!(state.device_id.len(), 32, "a new device id");
    let stamp = Stamp { size: 10, modified_secs: 1, modified_nanos: 0 };
    let key = |k: &str| Ok(Key(k.into()));
    assert_eq!(state.key("b1", &stamp, || key("first"))?.0, "first");
    assert_eq!(state.key("b1", &stamp, || panic!("cached"))?.0, "first");
    state.pushed.insert("b1".into(), 77);
    state.pending.insert("b1".into(), Local { position: Position("/p".into()), progress: 5000, at: 9 });
    state.refuse("b1", remote(300, "PHONE", Some("/a"), Some(0.5)), "login");
    state.save(&path)?;

    let mut loaded = State::load(&path)?;
    assert_eq!(loaded, state, "round trip, device id included");
    // A changed file gets a new key; a failed one leaves the cache alone.
    let changed = Stamp { modified_secs: 2, ..stamp.clone() };
    assert!(loaded.key("b1", &changed, || Err(std::io::ErrorKind::NotFound.into())).is_err());
    assert_eq!(loaded.key("b1", &changed, || key("second"))?.0, "second");
    assert_eq!(loaded.key("b1", &changed, || panic!("cached"))?.0, "second");

    // A file from before `refused` loads.
    std::fs::write(&path, r#"{"device_id":"ABC","pushed":{"b1":5}}"#)?;
    let old = State::load(&path)?;
    assert_eq!((old.device_id.as_str(), old.pushed.get("b1"), old.refused.len()), ("ABC", Some(&5), 0));
    // An older file with `refused_login` and no `backfilled` maps `refused_login`
    // into `login`, keeps `refused`, and defaults `backfilled` to `false`.
    let refused = serde_json::to_value(&state.refused["b1"])?;
    let legacy = serde_json::json!({
        "device_id": "ABC",
        "pushed": {"b1": 5},
        "refused": {"b1": refused},
        "refused_login": "old-login",
    });
    std::fs::write(&path, legacy.to_string())?;
    let migrated = State::load(&path)?;
    assert_eq!(migrated.login, "old-login");
    assert_eq!(migrated.refused.len(), 1);
    assert!(!migrated.backfilled);
    // A remembered record that doesn't parse goes alone.
    let json = serde_json::json!({"device_id": "ABC", "pushed": {"b1": 5}, "refused": {"b1": refused, "b2": {"timestamp": "x"}}});
    std::fs::write(&path, json.to_string())?;
    let partly = State::load(&path)?;
    assert_eq!(
        (partly.pushed.get("b1"), partly.refused.keys().map(String::as_str).collect::<Vec<_>>()),
        (Some(&5), vec!["b1"])
    );

    std::fs::write(&path, r#"{"device_id":"ABC","pending":{"b1":7}}"#)?;
    let broken = State::load(&path)?;
    assert!(broken.pending.is_empty() && broken.pushed.is_empty());
    assert_eq!(broken.device_id.len(), 32);
    assert_ne!(broken.device_id, state.device_id);
    assert!(dir.path().join(format!("{}.bad", super::state::FILE)).exists(), "set aside");

    // One that can't be read isn't taken for empty.
    std::fs::create_dir(&path)?;
    assert!(State::load(&path).is_err());
    Ok(())
}

#[test]
fn for_login_scopes_pushed_refused_and_backfilled_while_keeping_keys_and_pending() -> anyhow::Result<()> {
    let mut state = State::default();
    // Changing login on an empty state updates `login` but reports nothing cleared.
    assert!(!state.for_login("login-a"));
    assert_eq!(state.login, "login-a");
    // Same login never clears or reports a change.
    let stamp = Stamp { size: 10, modified_secs: 1, modified_nanos: 0 };
    state.key("b1", &stamp, || Ok(Key("k1".into())))?;
    state.pending.insert("b1".into(), Local { position: Position("/p".into()), progress: 100, at: 1 });
    state.pushed.insert("b1".into(), 50);
    state.refuse("b2", remote(200, "PHONE", Some("/a"), None), "login-a");
    state.backfilled = true;
    assert!(!state.for_login("login-a"));
    assert_eq!(state.pushed.len(), 1);
    assert_eq!(state.refused.len(), 1);
    assert!(state.backfilled);

    // Changing login clears pushed, refused, and backfilled, while keeping keys and pending.
    assert!(state.for_login("login-b"));
    assert_eq!(state.login, "login-b");
    assert!(state.pushed.is_empty());
    assert!(state.refused.is_empty());
    assert!(!state.backfilled);
    assert_eq!(state.known_key("b1"), Some(Key("k1".into())));
    assert!(state.pending.contains_key("b1"));

    // Returns true even when only `backfilled` was set.
    state.backfilled = true;
    assert!(state.for_login("login-c"));
    assert!(!state.backfilled);
    // And false when everything login-scoped is empty again.
    assert!(!state.for_login("login-d"));
    Ok(())
}

/// Refusals keep the newest record per book and the newest
/// `MAX_REFUSED` books, under one login.
#[test]
fn refused_keeps_the_newest_and_follows_the_login() {
    let mut state = State::default();
    for i in 0..=state::MAX_REFUSED as u64 {
        state.refuse(&format!("b{i}"), remote(100 + i, "PHONE", Some("/a"), None), "me");
    }
    assert_eq!(state.refused.len(), state::MAX_REFUSED);
    assert!(!state.refused.contains_key("b0"), "the oldest went");
    state.refuse("b1", remote(50, "PHONE", Some("/b"), None), "me");
    assert_eq!(state.refused["b1"].timestamp, 101, "an older record doesn't replace a newer one");
    state.refuse("b1", remote(900, "PHONE", Some("/b"), None), "me");
    assert_eq!(state.refused["b1"].timestamp, 900);
    state.refuse("b2", remote(1, "PHONE", None, Some(0.1)), "you");
    assert_eq!(state.refused.keys().collect::<Vec<_>>(), ["b2"], "another login starts over");
    let long = "/body/p".repeat(state::MAX_REFUSED_BYTES / 7);
    state.refuse("b3", remote(2, "PHONE", Some(&long), None), "you");
    assert!(!state.refused.contains_key("b3"), "too large to keep");
}

#[test]
fn offer_follows_koreaders_rules() {
    use Offer::{Nothing, Record, Show};
    fn at(p: &str) -> Option<&str> {
        Some(p)
    }
    let cases = [
        ("new, elsewhere", remote(100, "PHONE", at("/a"), Some(0.5)), None, 0, Some(9), Show),
        // 1. Somewhere to go, from another device.
        ("ours", remote(100, "KINDLE", at("/a"), None), None, 0, Some(9), Nothing),
        ("empty", remote(100, "PHONE", None, None), None, 0, Some(9), Nothing),
        // 2. Newer than what was offered and what was pushed.
        ("offered before", remote(100, "PHONE", at("/a"), None), Some(seen(100, at("/z"))), 0, Some(9), Nothing),
        ("older than our push", remote(100, "PHONE", at("/a"), None), None, 100, Some(9), Nothing),
        ("newer than both", remote(101, "PHONE", at("/a"), None), Some(seen(100, at("/z"))), 100, Some(9), Show),
        // 3. Moved since it was offered; a percentage alone can't say.
        ("same position", remote(200, "PHONE", at("/a"), None), Some(seen(100, at("/a"))), 0, Some(9), Nothing),
        ("percentage only", remote(200, "PHONE", None, Some(0.6)), Some(seen(100, None)), 0, Some(9), Show),
        // 4. On another page, else recorded without asking.
        ("same page", remote(100, "PHONE", at("/a"), None), None, 0, Some(3), Record),
        ("not in the book", remote(100, "PHONE", at("/a"), None), None, 0, None, Record),
        ("ours, same page", remote(100, "KINDLE", at("/a"), None), None, 0, Some(3), Nothing),
    ];
    for (name, remote, seen, pushed, page, want) in cases {
        assert_eq!(offer(&remote, "KINDLE", seen.as_ref(), pushed, 3, page), want, "{name}");
    }
}

#[test]
fn push_never_overwrites_a_newer_position_from_another_device() {
    let at = Some("/a");
    let cases = [
        ("nothing there", None, None, 0, true),
        ("an empty record", Some(remote(500, "PHONE", None, None)), None, 0, true),
        ("ours, however new", Some(remote(500, "KINDLE", at, None)), None, 0, true),
        ("newer, from the phone", Some(remote(500, "PHONE", at, None)), Some(seen(400, at)), 450, false),
        ("as old as our push", Some(remote(450, "PHONE", at, None)), None, 450, true),
        ("seen (Stay here)", Some(remote(500, "PHONE", at, None)), Some(seen(500, at)), 450, true),
        ("percentage only, newer", Some(remote(500, "PHONE", None, Some(0.4))), None, 0, false),
    ];
    for (name, remote, seen, pushed, want) in cases {
        assert_eq!(may_push(remote.as_ref(), "KINDLE", seen.as_ref(), pushed), want, "{name}");
    }
}

#[test]
fn config_reads_field_by_field() -> anyhow::Result<()> {
    let read = |json: &str| serde_json::from_str::<Config>(json);
    let full = r#"{"on":true,"check":"manual","send":"automatic","check_on_open":false,"check_on_wake":true,
        "send_every":15,"wifi":"battery_30","preset":"other","address":"http://pc:3000","username":"me","key":"k"}"#;
    let config = read(full)?;
    assert_eq!(
        (config.on, config.check, config.check_on_open, config.send_every, config.wifi, config.username.as_str()),
        (true, Direction::Manual, false, 15, WifiRule::Battery30, "me")
    );
    assert_eq!(serde_json::to_value(&config)?, serde_json::from_str::<serde_json::Value>(full)?);
    // A newer build's value resets only itself, as does an interval not
    // offered; anything but an object is the default. The old `mode` is
    // ignored: sync reads as Off.
    let config = read(
        r#"{"mode":"automatic","check":"sometimes","send":"manual","send_every":7,"preset":"koreader","username":7,"address":"a"}"#,
    )?;
    let want = Config { send: Direction::Manual, preset: Preset::Koreader, address: "a".into(), ..Config::default() };
    assert_eq!(config, want);
    assert_eq!(
        (config.on, config.check, config.send_every, config.wifi),
        (false, Direction::Automatic, 5, WifiRule::Battery20)
    );
    assert_eq!(read(r#""on""#)?, Config::default());
    Ok(())
}
