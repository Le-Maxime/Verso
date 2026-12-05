//! The motion sensor on the Kindle: finding it in sysfs at startup, its
//! axes for the session log, and the `verso-motion` thread that follows the
//! orientation interrupt while auto-rotate is on (what the codes mean:
//! `platform/motion.rs`). The thread reads the interrupt device (never
//! grabbed) and the sensor's sysfs x y z (`value`, `acc_value` on the Scribe), and sends turns to the UI thread through
//! a channel and the `Waker`, like the remote threads. The UI thread starts
//! it when auto-rotate goes on or the Kindle wakes, and stops it when it goes
//! off or to sleep: stopping wakes it through an eventfd and joins it, which
//! closes the device.

use std::fs::File;
use std::io::{ErrorKind, Read};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender};
use std::time::Instant;

use anyhow::Result;

use crate::platform::eink::input::{InputEvent, abs_info, open_device};
use crate::platform::motion::{self, ABS_PRESSURE, EV_ABS, Follower};
use crate::platform::{Orientation, Waker};

/// An input device as sysfs describes it, found without opening it.
#[derive(Clone, Debug)]
pub struct Device {
    pub name: String,
    /// `/dev/input/eventN`.
    pub path: PathBuf,
    /// `/sys/class/input/eventN/device`.
    sysfs: PathBuf,
    /// The `capabilities` files: `ev`, `abs`, `rel`, `key`, as written.
    caps: [String; 4],
    abs: u64,
}

impl Device {
    fn describe(&self) -> String {
        let caps = ["ev", "abs", "rel", "key"]
            .iter()
            .zip(&self.caps)
            .filter(|(_, value)| !value.is_empty() && value.as_str() != "0")
            .map(|(name, value)| format!("{name} {value}"))
            .collect::<Vec<_>>()
            .join(", ");
        format!("{} at {} ({caps})", self.name, self.path.display())
    }

    /// The absolute axes it reports.
    fn axes(&self) -> impl Iterator<Item = u16> + '_ {
        motion::codes(self.abs)
    }
}

/// The motion sensor and its interrupt device, where the Kindle has them.
#[derive(Clone, Debug, Default)]
pub struct Found {
    pub sensor: Option<Device>,
    pub interrupt: Option<Device>,
}

impl Found {
    /// Reads `/sys/class/input`: names and capabilities, about a millisecond.
    pub fn scan() -> Self {
        let mut found = Self::default();
        let Ok(dir) = std::fs::read_dir("/sys/class/input") else { return found };
        let word_bits = kernel_word_bits();
        let mut events: Vec<_> = dir
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with("event"))
            .collect();
        events.sort();
        for event in events {
            let device = Path::new("/sys/class/input").join(&event).join("device");
            let read = |file: &str| std::fs::read_to_string(device.join(file)).unwrap_or_default().trim().to_owned();
            let name = read("name");
            let is_sensor = motion::ACCELEROMETERS.contains(&name.as_str());
            if !is_sensor && !motion::INTERRUPTS.contains(&name.as_str()) {
                continue;
            }
            let caps = ["ev", "abs", "rel", "key"].map(|c| read(&format!("capabilities/{c}")));
            let abs = motion::capability_bits(&caps[1], word_bits);
            let path = Path::new("/dev/input").join(&event);
            let found_device = Device { name, path, sysfs: device, caps, abs };
            if is_sensor && motion::is_accelerometer(&found_device.name, abs) {
                found.sensor.get_or_insert(found_device);
            } else if !is_sensor {
                found.interrupt.get_or_insert(found_device);
            }
        }
        found
    }

    fn devices(&self) -> Vec<Device> {
        self.sensor.iter().chain(&self.interrupt).cloned().collect()
    }

    pub fn is_empty(&self) -> bool {
        self.sensor.is_none() && self.interrupt.is_none()
    }

    /// The sensor and an interrupt device that reports orientation.
    pub fn can_auto_rotate(&self) -> bool {
        fn pair(d: &Option<Device>) -> Option<(&str, u64)> {
            d.as_ref().map(|d| (d.name.as_str(), d.abs))
        }
        motion::can_auto_rotate(pair(&self.sensor), pair(&self.interrupt))
    }

    /// The chip's orientation now (`EVIOCGABS` on the interrupt device), for
    /// the startup orientation. Opens and closes the device.
    pub fn held(&self) -> Option<Orientation> {
        let interrupt = self.interrupt.as_ref().filter(|_| self.can_auto_rotate())?;
        let code = open_device(&interrupt.path)
            .map_err(anyhow::Error::from)
            .and_then(|file| abs_info(file.as_raw_fd(), ABS_PRESSURE))
            .inspect_err(|e| log::warn!("motion: can't read {}: {e:#}", interrupt.path.display()))
            .ok()?
            .value;
        let held = motion::orientation_for(code);
        log::info!("motion: code {code} at startup, {held:?}");
        held
    }

    /// The session header's line.
    pub fn describe(&self) -> String {
        let sensor = self.sensor.as_ref().map_or_else(|| "none".to_owned(), Device::describe);
        match &self.interrupt {
            Some(interrupt) => format!("motion sensor: {sensor}; interrupt: {}", interrupt.describe()),
            None => format!("motion sensor: {sensor}"),
        }
    }

    /// Each device's axes from `EVIOCGABS` (range, fuzz, flat, resolution and
    /// the value now), for the session log. Opens and closes the devices, so
    /// it runs on `verso-input-init`.
    pub fn axes(&self) -> Option<String> {
        if self.is_empty() {
            return None;
        }
        let describe = |device: &Device| {
            let file = match open_device(&device.path) {
                Ok(file) => file,
                Err(e) => return format!("{}: can't open: {e}", device.name),
            };
            let axes = device
                .axes()
                .map(|code| {
                    let name = motion::event_name(EV_ABS, code);
                    match abs_info(file.as_raw_fd(), code) {
                        Ok(a) => format!(
                            "{name} {}..{} fuzz {} flat {} res {} now {}",
                            a.minimum, a.maximum, a.fuzz, a.flat, a.resolution, a.value
                        ),
                        Err(e) => format!("{name} {e:#}"),
                    }
                })
                .collect::<Vec<_>>();
            format!("{}: {}", device.name, if axes.is_empty() { "no axes".into() } else { axes.join(", ") })
        };
        Some(self.devices().iter().map(describe).collect::<Vec<_>>().join("; "))
    }
}

/// How wide the kernel's `long` is, which sysfs capabilities are written in.
/// A 64-bit kernel may run Verso's 32-bit userspace.
fn kernel_word_bits() -> u32 {
    // SAFETY: uname fills the zeroed struct.
    let mut uts: libc::utsname = unsafe { std::mem::zeroed() };
    if unsafe { libc::uname(&mut uts) } != 0 {
        return usize::BITS;
    }
    // SAFETY: the kernel NUL-terminates the field.
    let machine = unsafe { std::ffi::CStr::from_ptr(uts.machine.as_ptr()) }.to_string_lossy();
    if machine.contains("64") { 64 } else { 32 }
}

/// The running `verso-motion` thread; dropping it stops the thread.
pub struct Watcher {
    stop: Arc<OwnedFd>,
    join: Option<std::thread::JoinHandle<()>>,
    /// Turns, sent only on a change.
    pub turns: Receiver<Orientation>,
}

impl Watcher {
    /// Only where `Found::can_auto_rotate`.
    pub fn start(found: &Found, waker: Waker) -> Result<Self> {
        let (Some(interrupt), Some(sensor)) = (found.interrupt.clone(), found.sensor.as_ref()) else {
            anyhow::bail!("no motion sensor");
        };
        let value = xyz_file(&sensor.sysfs);
        // SAFETY: a plain syscall; the descriptor is owned at once.
        let fd = unsafe { libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK) };
        if fd < 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        let stop = Arc::new(unsafe { OwnedFd::from_raw_fd(fd) });
        let (tx, turns) = std::sync::mpsc::channel();
        let wake = stop.clone();
        let join = std::thread::Builder::new()
            .name("verso-motion".into())
            .spawn(move || run(&interrupt, &value, &wake, &Turns { tx, waker }))?;
        Ok(Self { stop, join: Some(join), turns })
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        let one = 1u64;
        // SAFETY: writes 8 bytes to the eventfd this struct owns.
        unsafe { libc::write(self.stop.as_raw_fd(), (&one as *const u64).cast(), 8) };
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

struct Turns {
    tx: Sender<Orientation>,
    waker: Waker,
}

impl Turns {
    fn send(&self, turn: Option<Orientation>) {
        if let Some(turn) = turn
            && self.tx.send(turn).is_ok()
        {
            self.waker.wake();
        }
    }
}

/// The sysfs file with the sensor's x y z: `value` (Oasis), else
/// `acc_value` (Scribe 2).
fn xyz_file(sysfs: &Path) -> PathBuf {
    let value = sysfs.join("value");
    let acc = sysfs.join("acc_value");
    if !value.exists() && acc.exists() { acc } else { value }
}

/// The sensor's x y z: an I²C read that changes nothing, even with its
/// event stream off.
fn read_xyz(value: &Path) -> Option<[i32; 3]> {
    motion::parse_xyz(&std::fs::read_to_string(value).ok()?)
}

fn run(interrupt: &Device, value: &Path, stop: &OwnedFd, turns: &Turns) {
    let mut file = match open_device(&interrupt.path) {
        Ok(file) => file,
        Err(e) => {
            log::warn!("motion: can't open {}: {e}", interrupt.path.display());
            return;
        }
    };
    let mut follower = Follower::default();
    match abs_info(file.as_raw_fd(), ABS_PRESSURE) {
        Ok(a) => {
            let (turn, line) = follower.start(a.value, read_xyz(value));
            log::info!("{line} (reading {})", interrupt.path.display());
            turns.send(turn);
        }
        Err(e) => log::warn!("motion: {e:#}"),
    }
    let mut buf = [InputEvent::default(); 16];
    loop {
        let wait_ms = match follower.due() {
            None => -1,
            Some(due) => due.saturating_duration_since(Instant::now()).as_micros().div_ceil(1000) as i32,
        };
        let mut pfds =
            [stop.as_raw_fd(), file.as_raw_fd()].map(|fd| libc::pollfd { fd, events: libc::POLLIN, revents: 0 });
        // SAFETY: initialized pollfds backed by live file descriptors.
        let rc = unsafe { libc::poll(pfds.as_mut_ptr(), pfds.len() as libc::nfds_t, wait_ms) };
        if rc < 0 {
            let err = std::io::Error::last_os_error();
            if err.kind() == ErrorKind::Interrupted {
                continue;
            }
            log::warn!("motion: poll failed: {err}");
            break;
        }
        if pfds[0].revents != 0 {
            break;
        }
        if pfds[1].revents != 0 {
            match read(&mut file, &mut buf) {
                Ok(codes) => {
                    for code in codes {
                        for line in follower.code(code, || read_xyz(value), Instant::now()) {
                            log::info!("{line}");
                        }
                    }
                }
                Err(e) => {
                    log::info!("motion {}: gone: {e}", interrupt.name);
                    break;
                }
            }
        }
        if follower.due().is_some_and(|due| Instant::now() >= due) {
            let (turn, line) = follower.settle(read_xyz(value), Instant::now());
            if let Some(line) = line {
                log::info!("{line}");
            }
            turns.send(turn);
        }
    }
    log::info!("motion: stopped");
}

/// The orientation codes waiting on the interrupt device.
fn read(file: &mut File, buf: &mut [InputEvent]) -> std::io::Result<Vec<i32>> {
    let size = size_of::<InputEvent>();
    let mut codes = Vec::new();
    loop {
        // SAFETY: InputEvent is plain old data; any bytes are a valid value.
        let bytes = unsafe { std::slice::from_raw_parts_mut(buf.as_mut_ptr().cast::<u8>(), size_of_val(buf)) };
        let n = match file.read(bytes) {
            Ok(0) => return Err(ErrorKind::UnexpectedEof.into()),
            Ok(n) => n / size,
            Err(e) if e.kind() == ErrorKind::WouldBlock => return Ok(codes),
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        codes.extend(buf[..n].iter().filter(|ev| (ev.kind, ev.code) == (EV_ABS, ABS_PRESSURE)).map(|ev| ev.value));
    }
}
