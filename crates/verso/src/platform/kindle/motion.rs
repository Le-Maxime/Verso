//! The motion sensor on the Kindle: finding it in sysfs at startup, its
//! axes for the session log, and the `verso-motion` thread that logs its raw
//! events while `Settings::log_motion` is on (what they mean:
//! `platform/motion.rs`). The UI thread starts and stops the thread; stopping
//! wakes it through an eventfd and joins it, which closes the devices.

use std::fs::File;
use std::io::{ErrorKind, Read};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use anyhow::Result;

use super::input::{InputEvent, abs_info, open_device};
use crate::platform::motion::{self, EV_ABS, Log};

/// A run stops by itself after this many lines (at most 10 a second, about
/// five minutes), so a switch left on doesn't fill the storage: the launcher
/// starts a new log only at the next launch.
const MAX_LINES: u32 = 3000;

/// An input device as sysfs describes it, found without opening it.
#[derive(Clone, Debug)]
pub struct Device {
    pub name: String,
    /// `/dev/input/eventN`.
    pub path: PathBuf,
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
            let found_device = Device { name, path: Path::new("/dev/input").join(&event), caps, abs };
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
pub struct Logger {
    stop: Arc<OwnedFd>,
    join: Option<std::thread::JoinHandle<()>>,
}

impl Logger {
    pub fn start(found: &Found) -> Result<Self> {
        // SAFETY: a plain syscall; the descriptor is owned at once.
        let fd = unsafe { libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK) };
        if fd < 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        let stop = Arc::new(unsafe { OwnedFd::from_raw_fd(fd) });
        let (devices, wake) = (found.devices(), stop.clone());
        let join = std::thread::Builder::new().name("verso-motion".into()).spawn(move || run(devices, &wake))?;
        Ok(Self { stop, join: Some(join) })
    }
}

impl Drop for Logger {
    fn drop(&mut self) {
        let one = 1u64;
        // SAFETY: writes 8 bytes to the eventfd this struct owns.
        unsafe { libc::write(self.stop.as_raw_fd(), (&one as *const u64).cast(), 8) };
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

fn run(devices: Vec<Device>, stop: &OwnedFd) {
    let mut open: Vec<(File, Log)> = Vec::new();
    let now = Instant::now();
    for device in devices {
        match open_device(&device.path) {
            Ok(file) => {
                let fd = file.as_raw_fd();
                let values: Vec<_> =
                    device.axes().filter_map(|code| abs_info(fd, code).ok().map(|a| (code, a.value))).collect();
                let log = Log::new(&device.name, values, now);
                log::info!("motion {}: logging {}, {}", device.name, device.path.display(), log.state());
                open.push((file, log));
            }
            Err(e) => log::warn!("motion {}: can't open {}: {e}", device.name, device.path.display()),
        }
    }
    let mut lines = 0u32;
    let mut buf = [InputEvent::default(); 64];
    let mut stopped_by = "switched off";
    while !open.is_empty() {
        let wait_ms = match open.iter().filter_map(|(_, log)| log.due()).min() {
            None => -1,
            Some(due) => due.saturating_duration_since(Instant::now()).as_micros().div_ceil(1000) as i32,
        };
        let mut pfds: Vec<_> = std::iter::once(stop.as_raw_fd())
            .chain(open.iter().map(|(file, _)| file.as_raw_fd()))
            .map(|fd| libc::pollfd { fd, events: libc::POLLIN, revents: 0 })
            .collect();
        // SAFETY: initialized pollfds backed by live file descriptors.
        let rc = unsafe { libc::poll(pfds.as_mut_ptr(), pfds.len() as libc::nfds_t, wait_ms) };
        if rc < 0 {
            let err = std::io::Error::last_os_error();
            if err.kind() == ErrorKind::Interrupted {
                continue;
            }
            log::warn!("motion: poll failed: {err}");
            stopped_by = "an error";
            break;
        }
        if pfds[0].revents != 0 {
            break;
        }
        let mut out = Vec::new();
        for i in (0..open.len()).rev() {
            if pfds[i + 1].revents == 0 {
                continue;
            }
            let (file, log) = &mut open[i];
            if let Err(e) = read(file, log, &mut buf, &mut out) {
                log::info!("motion {}: gone: {e}", log.name());
                open.remove(i);
            }
        }
        let now = Instant::now();
        out.extend(open.iter_mut().filter_map(|(_, log)| log.flush(now)));
        for line in out {
            log::info!("{line}");
            lines += 1;
        }
        if lines >= MAX_LINES {
            stopped_by = "the line limit; switch Log motion sensor off and on to log again";
            break;
        }
    }
    let totals: Vec<_> = open.iter().map(|(_, log)| format!("{} {} reports", log.name(), log.total())).collect();
    log::info!("motion: stopped logging ({stopped_by}): {}", totals.join(", "));
}

/// Reads what's waiting on one device into its log.
fn read(file: &mut File, log: &mut Log, buf: &mut [InputEvent], out: &mut Vec<String>) -> std::io::Result<()> {
    let size = size_of::<InputEvent>();
    loop {
        // SAFETY: InputEvent is plain old data; any bytes are a valid value.
        let bytes = unsafe { std::slice::from_raw_parts_mut(buf.as_mut_ptr().cast::<u8>(), size_of_val(buf)) };
        let n = match file.read(bytes) {
            Ok(0) => return Err(ErrorKind::UnexpectedEof.into()),
            Ok(n) => n / size,
            Err(e) if e.kind() == ErrorKind::WouldBlock => return Ok(()),
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        let now = Instant::now();
        out.extend(buf[..n].iter().filter_map(|ev| log.event(ev.kind, ev.code, ev.value, now)));
    }
}
