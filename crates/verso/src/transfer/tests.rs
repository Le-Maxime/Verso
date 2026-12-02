//! The session's lifecycle against a fake device (device::fake).

use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::device::fake::{Net, NetRadio, device, free_port};
use super::*;

const IP: Ipv4Addr = Ipv4Addr::new(192, 168, 1, 42);

struct Fixture {
    net: Arc<Mutex<Net>>,
    wifi: Arc<wifi::Keeper>,
    dir: tempfile::TempDir,
}

impl Fixture {
    fn new(net: Net) -> Self {
        let net = Arc::new(Mutex::new(net));
        let wifi = Arc::new(wifi::Keeper::new(Arc::new(NetRadio(net.clone())), false));
        Self { net, wifi, dir: tempfile::tempdir().unwrap() }
    }

    fn device(&self) -> Device {
        let mut device = device(&self.net, self.dir.path().to_owned());
        device.listen = SocketAddr::from((Ipv4Addr::LOCALHOST, free_port()));
        device.wifi = self.wifi.clone();
        device
    }

    fn start(&self, device: Device) -> Session {
        let store = crate::store::Store::at(self.dir.path().join("data"));
        let books = self.dir.path().join("books");
        let _ = std::fs::create_dir_all(&books);
        let _ = store.save_library_folders(vec![books]);
        let library = store.library_worker(Waker::new(|| {}));
        Session::start(Arc::new(device), store, library, Waker::new(|| {}), "verso".into(), false)
    }

    /// What the device was asked to do, once Wi-Fi is done switching.
    fn calls(&self) -> Vec<String> {
        assert!(self.wifi.wait_idle(Duration::from_secs(5)));
        std::mem::take(&mut self.net.lock().unwrap().calls)
    }

    fn marker(&self) -> bool {
        marker_path(self.dir.path()).exists()
    }

    fn postponed(&self) -> u32 {
        self.net.lock().unwrap().postponed
    }
}

fn wait_for(session: &Session, what: &str, done: impl Fn(&Snapshot) -> bool) -> Snapshot {
    let start = Instant::now();
    loop {
        let snapshot = session.snapshot();
        if done(&snapshot) {
            return snapshot;
        }
        assert!(start.elapsed() < Duration::from_secs(5), "waiting for {what}: {snapshot:?}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// GET /api/status (signed out: 401) on the session's port.
fn request(port: u16) -> std::io::Result<String> {
    let mut stream = TcpStream::connect(("127.0.0.1", port))?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    let request = format!("GET /api/status HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes())?;
    let mut response = String::new();
    stream.read_to_string(&mut response)?;
    Ok(response)
}

#[test]
fn starts_everything_and_puts_it_all_back() {
    let f = Fixture::new(Net { address: Some(IP), ..Net::default() });
    let device = f.device();
    let port = device.listen.port();
    let mut session = f.start(device);
    let ready = wait_for(&session, "ready", |s| s.phase == Phase::Ready && s.hostname.is_some());
    assert_eq!(ready.address, Some(IP));
    assert_eq!(ready.name_url().as_deref(), Some(&*format!("http://verso.local:{port}")));
    assert_eq!(ready.qr_url(), Some(format!("http://192.168.1.42:{port}/#code={}", ready.code)));
    assert!(ready.code.len() == 4);
    assert_eq!(f.calls(), ["wifi true", "firewall true", "responder verso"]);
    assert!(f.marker());
    assert!(request(port).unwrap().starts_with("HTTP/1.1 401"), "the server answers");
    // The idle countdown is restarted every postpone_every while serving.
    let start = Instant::now();
    while f.postponed() < 3 {
        assert!(start.elapsed() < Duration::from_secs(5), "postponed {} times", f.postponed());
        std::thread::sleep(Duration::from_millis(10));
    }

    session.close();
    assert_eq!(f.calls(), ["firewall false", "stop responder 4242", "wifi false"]);
    assert!(!f.marker());
    let postponed = f.postponed();
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(f.postponed(), postponed, "and no longer once closed");
    // The server's own state: once released, its port may go to another test.
    assert!(session.shared.lock().running.server.is_none(), "nothing serves after closing");
    session.close();
    assert!(f.calls().is_empty(), "closing twice does nothing more");
}

#[test]
fn leaves_wifi_and_another_responder_alone() {
    let f =
        Fixture::new(Net { wifi: true, address: Some(IP), other_responder: Some("verso-2".into()), ..Net::default() });
    let mut session = f.start(f.device());
    let ready = wait_for(&session, "ready", |s| s.phase == Phase::Ready && s.hostname.is_some());
    assert_eq!(ready.hostname.as_deref(), Some("verso-2"));
    session.close();
    assert_eq!(f.calls(), ["firewall true", "firewall false"]);
    assert!(!f.marker());
}

#[test]
fn waits_for_wifi_then_offers_try_again() {
    let f = Fixture::new(Net::default());
    let mut session = f.start(f.device());
    wait_for(&session, "waiting", |s| s.phase == Phase::Waiting);
    wait_for(&session, "no network", |s| s.phase == Phase::NoNetwork);
    assert!(f.calls().iter().all(|c| !c.starts_with("responder")), "no responder without a network");
    session.retry();
    wait_for(&session, "waiting again", |s| s.phase == Phase::Waiting);
    f.net.lock().unwrap().address = Some(IP);
    wait_for(&session, "connected", |s| s.phase == Phase::Ready && s.address == Some(IP));
    // Wi-Fi drops: back to waiting.
    f.net.lock().unwrap().address = None;
    wait_for(&session, "waiting after a drop", |s| s.phase == Phase::Waiting);
    session.close();
}

#[test]
fn reports_wifi_and_port_failures() {
    let f = Fixture::new(Net { wifi_fails: true, ..Net::default() });
    let mut session = f.start(f.device());
    wait_for(&session, "no Wi-Fi", |s| s.phase == Phase::Failed(Failure::Wifi));
    // Nothing is kept on for the failure screen.
    let started = Instant::now();
    while f.calls() != ["wifi true", "wifi false"] {
        assert!(started.elapsed() < Duration::from_secs(5), "Wi-Fi is put back at the failure: {:?}", f.calls());
        std::thread::sleep(Duration::from_millis(5));
    }
    session.close();

    let taken = TcpListener::bind("127.0.0.1:0").unwrap();
    let f = Fixture::new(Net { wifi: true, address: Some(IP), ..Net::default() });
    let mut device = f.device();
    device.listen = taken.local_addr().unwrap();
    let mut session = f.start(device);
    wait_for(&session, "port in use", |s| s.phase == Phase::Failed(Failure::PortInUse));
    assert!(f.calls().is_empty(), "the port is never opened");
    assert!(!f.marker());
    drop(taken);
    session.restart();
    wait_for(&session, "ready after trying again", |s| s.phase == Phase::Ready);
    session.close();

    // Crash recovery needs the marker: without it the port stays shut.
    let f = Fixture::new(Net { wifi: true, address: Some(IP), ..Net::default() });
    let mut device = f.device();
    device.markers = f.dir.path().join("not-a-folder");
    std::fs::write(&device.markers, "").unwrap();
    let mut session = f.start(device);
    wait_for(&session, "no marker", |s| s.phase == Phase::Failed(Failure::Server));
    assert!(f.calls().is_empty(), "the port is never opened");
    session.close();
}

#[test]
fn sleep_stops_everything_but_wifi_and_a_new_start_has_a_new_code() {
    let f = Fixture::new(Net { address: Some(IP), ..Net::default() });
    let device = f.device();
    let mut session = f.start(device);
    let first = wait_for(&session, "ready", |s| s.phase == Phase::Ready && s.hostname.is_some());
    f.calls();
    // Stopping doesn't wait for what's given back (the UI thread calls it).
    f.net.lock().unwrap().slow_firewall = Duration::from_millis(500);
    let start = Instant::now();
    session.stop(Stop::Slept);
    assert!(start.elapsed() < Duration::from_millis(400), "stop waited {:?}", start.elapsed());
    assert_eq!(session.snapshot().phase, Phase::Stopped(Stop::Slept));
    assert!(session.idle_deadline().is_none());
    while !session.thread.as_ref().is_none_or(|t| t.is_finished()) {
        assert!(start.elapsed() < Duration::from_secs(5), "the session's thread didn't end");
        std::thread::sleep(Duration::from_millis(10));
    }
    f.net.lock().unwrap().slow_firewall = Duration::ZERO;
    assert_eq!(f.calls(), ["firewall false", "stop responder 4242"]);
    assert!(!f.marker());
    let postponed = f.postponed();
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(f.postponed(), postponed, "the Kindle may sleep again once stopped");
    // The server's own state: once released, its port may go to another test.
    assert!(session.shared.lock().running.server.is_none(), "the server is stopped");

    session.restart();
    let second = wait_for(&session, "ready again", |s| s.phase == Phase::Ready && s.hostname.is_some());
    assert_ne!(first.code, second.code);
    assert_eq!(f.calls(), ["firewall true", "responder verso"], "Wi-Fi is still on");
    session.close();
    assert_eq!(f.calls(), ["firewall false", "stop responder 4242", "wifi false"]);
}

#[test]
fn idle_deadline_follows_requests() {
    let f = Fixture::new(Net { wifi: true, address: Some(IP), ..Net::default() });
    let device = f.device();
    let port = device.listen.port();
    let idle = device.idle;
    let mut session = f.start(device);
    wait_for(&session, "ready", |s| s.phase == Phase::Ready);
    let first = session.idle_deadline().unwrap();
    assert!(first <= Instant::now() + idle);
    std::thread::sleep(Duration::from_millis(50));
    request(port).unwrap();
    let after = session.idle_deadline().unwrap();
    assert!(after > first, "a request restarts the idle time");
    session.stop(Stop::Idle);
    assert_eq!(session.snapshot().phase, Phase::Stopped(Stop::Idle));
    session.close();
}

#[test]
fn cleans_up_after_a_crash() {
    let f = Fixture::new(Net::default());
    let device = f.device();
    cleanup_after_crash(&device);
    assert!(f.calls().is_empty(), "nothing to do without a marker");
    std::fs::write(marker_path(f.dir.path()), "1\n").unwrap();
    cleanup_after_crash(&device);
    assert_eq!(f.calls(), ["firewall false"]);
    assert!(!f.marker());
}

#[test]
fn dropping_the_session_closes_it() {
    let f = Fixture::new(Net { address: Some(IP), ..Net::default() });
    let session = f.start(f.device());
    wait_for(&session, "ready", |s| s.phase == Phase::Ready);
    drop(session);
    let calls = f.calls();
    assert_eq!(calls.last().map(String::as_str), Some("wifi false"), "{calls:?}");
    assert!(!f.marker());
}
