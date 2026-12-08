//! The drawer worker: Wi-Fi, SSH and Bluetooth switches, automatic Wi-Fi,
//! status rereads and the claimed hostname.

use super::*;

#[test]
fn incomplete_ssh_status_is_reread_for_a_while() {
    let ops = Arc::new(FakeNet::new(true, true));
    let worker = worker(&ops, Waker::new(|| {}));
    let mut state = net(Some(true), true);
    state.ssh.address = None;
    state.ssh.hostname = None;
    let (t, mut d) = drawer(state);
    let now = Instant::now();
    d.ssh_read_at = now;
    d.ssh_recheck_until = now + SSH_RECHECK_FOR;
    let due = d.ssh_recheck_due().expect("rechecking");
    assert!(due <= now + SSH_RECHECK);
    assert!(d.deadline().unwrap() <= due);
    assert!(d.on_tick(due, &worker), "the address arrived");
    assert_eq!(d.net().ssh.hostname.as_deref(), Some("verso-2"));
    assert!(d.ssh_recheck_due().is_none(), "complete: no more re-reads");
    // Past the window it stops re-reading, until a switch finishes.
    d.net.ssh.address = None;
    d.ssh_read_at = d.ssh_recheck_until;
    assert!(d.ssh_recheck_due().is_none());
    let mut finished = d.net.clone();
    finished.finished += 1;
    d.set_net(&t, finished, now);
    assert!(d.ssh_recheck_due().is_some());
}

/// A waker that counts and lets the test wait for the next wake.
fn waker() -> (Waker, Arc<AtomicUsize>, mpsc::Receiver<()>) {
    let (tx, rx) = mpsc::channel();
    let tx = Mutex::new(tx);
    let count = Arc::new(AtomicUsize::new(0));
    let counted = count.clone();
    let waker = Waker::new(move || {
        counted.fetch_add(1, Ordering::SeqCst);
        let _ = tx.lock().unwrap().send(());
    });
    (waker, count, rx)
}

fn woken(rx: &mpsc::Receiver<()>) {
    rx.recv_timeout(Duration::from_secs(10)).expect("the worker wakes the UI");
}

/// Waits until the worker and the keeper are done.
fn settle(worker: &DrawerWorker) {
    let start = Instant::now();
    while worker.busy() {
        assert!(start.elapsed() < Duration::from_secs(10), "{:?}", worker.state());
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn until(worker: &DrawerWorker, done: impl Fn(&NetState) -> bool) {
    let start = Instant::now();
    while !done(&worker.state()) {
        assert!(start.elapsed() < Duration::from_secs(10), "{:?}", worker.state());
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn worker(ops: &Arc<FakeNet>, waker: Waker) -> DrawerWorker {
    DrawerWorker::new(ops.clone(), ops.keeper(), waker)
}

#[test]
fn worker_probes_then_turns_wifi_off_after_stopping_ssh() {
    let ops = Arc::new(FakeNet::new(true, true));
    let (waker, wakes, rx) = waker();
    let mut worker = worker(&ops, waker);
    let state = worker.state();
    assert_eq!((state.wifi, state.ssh.running), (None, true), "SSH is read at once, Wi-Fi in the background");
    worker.probe();
    assert!(worker.state().probing && worker.busy());
    woken(&rx);
    settle(&worker);
    let state = worker.state();
    assert_eq!((state.wifi, state.probing, state.finished), (Some(true), false, 1));
    assert!(wakes.load(Ordering::SeqCst) >= 1);
    let gate = ops.gated();
    assert!(worker.set_wifi(false));
    assert_eq!(worker.state().wifi_pending, Some(false));
    assert!(!worker.set_wifi(true), "one Wi-Fi switch at a time");
    worker.probe();
    assert!(!worker.state().probing, "no reading while switching");
    gate.send(()).unwrap();
    gate.send(()).unwrap();
    settle(&worker);
    assert_eq!(ops.calls(), ["ssh stop", "wifi false"]);
    let state = worker.state();
    assert_eq!((state.wifi, state.wifi_pending, state.ssh.running), (Some(false), None, false));
    assert!(worker.take_errors().is_empty());
}

#[test]
fn worker_leaves_wifi_on_when_ssh_wont_stop_and_reports_failures() {
    let ops = Arc::new(FakeNet::new(true, true));
    ops.fail_stop.store(true, Ordering::SeqCst);
    let (waker, _, _rx) = waker();
    let mut worker = worker(&ops, waker);
    worker.probe();
    settle(&worker);
    worker.set_wifi(false);
    settle(&worker);
    assert_eq!(ops.calls(), ["ssh stop"], "Wi-Fi is left alone");
    let state = worker.state();
    assert_eq!((state.wifi, state.ssh.running, state.wifi_pending), (Some(true), true, None));
    assert_eq!(worker.take_errors(), ["Couldn't stop SSH. Wi-Fi left on."]);
    assert!(worker.take_errors().is_empty(), "each failure is shown once");
    ops.fail_wifi.store(true, Ordering::SeqCst);
    *ops.ssh.lock().unwrap() = false;
    worker.set_wifi(false);
    settle(&worker);
    assert_eq!(worker.take_errors(), ["Couldn't turn Wi-Fi off"]);
    assert_eq!(worker.state().wifi, Some(true));
}

#[test]
fn worker_runs_switches_in_order_and_keeps_them_pending_until_done() {
    let ops = Arc::new(FakeNet::new(true, false));
    let (waker, _, _rx) = waker();
    let mut worker = worker(&ops, waker);
    worker.probe();
    settle(&worker);
    let gate = ops.gated();
    assert!(worker.set_ssh(true, "verso-2".into()));
    assert!(!worker.set_ssh(false, "verso-2".into()), "one SSH switch at a time");
    assert!(worker.set_wifi(false));
    let state = worker.state();
    assert_eq!((state.ssh_pending, state.wifi_pending), (Some(true), Some(false)));
    // While the first switch waits, nothing has changed.
    std::thread::sleep(Duration::from_millis(30));
    assert!(ops.calls().is_empty());
    gate.send(()).unwrap();
    until(&worker, |s| s.ssh_pending.is_none());
    let state = worker.state();
    assert_eq!((state.ssh_pending, state.ssh.running), (None, true));
    assert_eq!(state.ssh.hostname.as_deref(), Some("verso-2"));
    assert_eq!(state.wifi_pending, Some(false), "Wi-Fi waits its turn");
    gate.send(()).unwrap();
    gate.send(()).unwrap();
    settle(&worker);
    assert_eq!(ops.calls(), ["ssh start verso-2", "ssh stop", "wifi false"]);
    let state = worker.state();
    assert_eq!((state.wifi, state.ssh.running, state.finished), (Some(false), false, 3));
}

#[test]
fn a_running_ssh_server_holds_wifi_in_automatic_mode() {
    let ops = Arc::new(FakeNet::new(false, false));
    let keeper = Arc::new(wifi::Keeper::new(ops.clone(), true));
    let (waker, _, _rx) = waker();
    let mut worker = DrawerWorker::new(ops.clone(), keeper.clone(), waker);
    // The first reading first: before it, the hold's switch isn't pending yet.
    worker.probe();
    settle(&worker);
    worker.set_ssh(true, "verso".into());
    settle(&worker);
    assert!(keeper.held());
    assert_eq!(worker.state().wifi, Some(true));
    // A sleep turns Wi-Fi off; a server found running holds it again.
    keeper.sleep();
    assert!(keeper.wait_idle(Duration::from_secs(5)));
    assert!(!keeper.held());
    worker.probe();
    settle(&worker);
    assert!(keeper.held());
    worker.set_ssh(false, "verso".into());
    settle(&worker);
    assert!(!keeper.held(), "stopping it lets go");
    assert_eq!(ops.calls(), ["ssh start verso", "wifi true", "wifi false", "wifi true", "ssh stop"]);
}

/// The Wi-Fi tile as the drawer shows the worker's state.
fn wifi_tile(d: &mut TopDrawer, t: &Theme, worker: &DrawerWorker) -> (TileState, String) {
    settle(worker);
    d.set_net(t, worker.state(), Instant::now());
    let view = d.tile_view(Tile::Wifi);
    (view.0, view.3.into_owned())
}

#[test]
fn automatic_wifi_tile_shows_auto_and_taps_take_or_drop_the_manual_hold() {
    let ops = Arc::new(FakeNet::new(false, false));
    let keeper = Arc::new(wifi::Keeper::new(ops.clone(), true));
    let (waker, _, _rx) = waker();
    let mut worker = DrawerWorker::new(ops.clone(), keeper.clone(), waker);
    worker.probe();
    settle(&worker);
    let (t, mut d) = drawer(worker.state());
    let tile = |state, sub: &str| (state, sub.to_owned());
    assert_eq!(wifi_tile(&mut d, &t, &worker), tile(TileState::Off, "Auto"));
    // Off in Auto: a tap takes the manual hold; on that, a tap drops it.
    assert_eq!(tap_tile(&mut d, Tile::Wifi), Some(DrawerEvent::Wifi(true)));
    worker.set_wifi(true);
    assert_eq!(wifi_tile(&mut d, &t, &worker), tile(TileState::On, "On"));
    assert_eq!(tap_tile(&mut d, Tile::Wifi), Some(DrawerEvent::Wifi(false)));
    worker.set_wifi(false);
    assert_eq!(wifi_tile(&mut d, &t, &worker), tile(TileState::Off, "Auto"));
    // On for a feature: still Auto, and a tap takes the manual hold.
    let hold = keeper.hold("a lookup");
    assert_eq!(wifi_tile(&mut d, &t, &worker), tile(TileState::On, "Auto"));
    assert_eq!(tap_tile(&mut d, Tile::Wifi), Some(DrawerEvent::Wifi(true)));
    worker.set_wifi(true);
    assert_eq!(wifi_tile(&mut d, &t, &worker), tile(TileState::On, "On"));
    worker.set_wifi(false);
    assert_eq!(wifi_tile(&mut d, &t, &worker), tile(TileState::On, "Auto"), "the feature still holds it");
    drop(hold);
    assert_eq!(ops.calls(), ["wifi true", "wifi false", "wifi true"]);
}

#[test]
fn shutting_the_keeper_down_lets_a_switch_finish() {
    let ops = Arc::new(FakeNet::new(false, false));
    let keeper = ops.keeper();
    keeper.refresh();
    assert!(keeper.wait_idle(Duration::from_secs(5)));
    let gate = ops.gated();
    keeper.set_manual(true);
    let release = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(50));
        gate.send(()).unwrap();
    });
    keeper.shutdown();
    release.join().unwrap();
    assert_eq!(ops.calls(), ["wifi true"]);
    assert!(*ops.wifi.lock().unwrap());
}

#[test]
fn bluetooth_switches_without_holding_up_wifi() {
    let ops = Arc::new(FakeNet::new(true, false));
    *ops.bluetooth.lock().unwrap() = Some(false);
    let (waker, _, _rx) = waker();
    let mut worker = worker(&ops, waker);
    worker.probe();
    settle(&worker);
    assert_eq!(worker.state().bluetooth, Some(false));
    let gate = ops.gated();
    assert!(worker.set_bluetooth(true));
    assert!(!worker.set_bluetooth(false), "one Bluetooth switch at a time");
    assert!(worker.busy());
    // The Bluetooth switch is still waiting, yet a reading gets through.
    worker.probe();
    until(&worker, |s| !s.probing);
    let state = worker.state();
    assert_eq!((state.probing, state.bluetooth_pending), (false, Some(true)));
    gate.send(()).unwrap();
    until(&worker, |s| s.bluetooth_pending.is_none());
    let state = worker.state();
    assert_eq!((state.bluetooth, state.bluetooth_pending), (Some(true), None));
    assert_eq!(ops.calls(), ["bluetooth true"]);

    // Turned back on while still turning off: sent after the "off" is done.
    assert!(worker.set_bluetooth(false));
    assert!(worker.set_bluetooth(true));
    assert!(!worker.set_bluetooth(false));
    gate.send(()).unwrap();
    gate.send(()).unwrap();
    until(&worker, |s| s.bluetooth_pending.is_none());
    let state = worker.state();
    assert_eq!((state.bluetooth, state.bluetooth_pending), (Some(true), None));
    assert_eq!(ops.calls(), ["bluetooth true", "bluetooth false", "bluetooth true"]);
}

#[test]
fn claimed_hostname_is_remembered() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let store = Store::at(dir.path().to_path_buf());
    let before = store.settings().hostname;
    store.remember_hostname(status(true, false).hostname.as_deref());
    assert_eq!(store.settings().hostname, before, "no name yet: nothing saved");
    store.remember_hostname(status(true, true).hostname.as_deref());
    assert_eq!(store.settings().hostname, "verso-2");
    Ok(())
}
