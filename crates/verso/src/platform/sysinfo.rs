//! Device and resource readings for the About page: memory, Verso's resident
//! size, uptime and the Kindle's firmware string.
//!
//! Every reader takes a filesystem root so tests can point at fixtures (the
//! device passes `/`). Nothing here is cached in a static: two tests with
//! different roots must not see each other's values.
//!
//! All parsers are pure and take the file's text, so the awkward cases
//! (a kernel without `MemAvailable`, a firmware template placeholder) are
//! testable without touching the filesystem.
use super::Waker;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// Memory, in KiB as `/proc/meminfo` reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Memory {
    pub total_kib: u64,
    pub available_kib: u64,
    /// `MemAvailable` was missing, so `available_kib` is derived from
    /// `MemFree + Buffers + Cached - Shmem` and should be shown as `(est.)`.
    /// Linux added `MemAvailable` in 3.14; the Paperwhite 2, Basic 1 and
    /// Voyage run 3.0.35 and lack it.
    pub estimated: bool,
}

/// One reading of everything on this page that comes from the filesystem.
/// Fields are `None` when their source is missing or unreadable, which the
/// page shows as `—` rather than a wrong number.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Snapshot {
    pub memory: Option<Memory>,
    /// Verso's current resident set. `perf::peak_rss_kib` reads `VmHWM`, the
    /// peak; this is `VmRSS`, what it is using now.
    pub rss_kib: Option<u64>,
    pub uptime_secs: Option<u64>,
    pub firmware: Option<String>,
}

impl Snapshot {
    /// Reads every source under `root`, which is `/` on a device. A missing
    /// or malformed file leaves its field `None`.
    pub fn read(root: &Path) -> Self {
        let text = |rel: &str| std::fs::read_to_string(root.join(rel)).ok();
        Self {
            memory: text("proc/meminfo").as_deref().and_then(parse_meminfo),
            rss_kib: text("proc/self/status").as_deref().and_then(parse_vm_rss_kib),
            uptime_secs: text("proc/uptime").as_deref().and_then(parse_uptime_secs),
            firmware: text("etc/prettyversion.txt").as_deref().and_then(parse_firmware),
        }
    }
}

/// Where the storage figures have got to. Reading them is a `statvfs` on
/// `/mnt/us`, which is FUSE on a Kindle, so it never runs on the UI thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Storage {
    /// The helper thread is still going; the page shows `…`.
    #[default]
    Reading,
    Ready {
        free: u64,
        total: u64,
    },
    /// The read failed, or its thread never started; the page shows `—`.
    Unavailable,
}

/// Reads the storage figures on a one-shot helper thread and wakes the UI
/// when they land. Called on open and on Refresh, never per tick.
/// A thread that won't start leaves `Unavailable` rather than blocking.
pub fn read_storage(path: PathBuf, waker: Waker) -> Arc<Mutex<Storage>> {
    let slot = Arc::new(Mutex::new(Storage::Reading));
    let shared = Arc::clone(&slot);
    let spawned = std::thread::Builder::new().name("verso-storage".into()).spawn(move || {
        let state = match crate::update::download::storage_space(&path) {
            Ok((free, total)) => Storage::Ready { free, total },
            Err(e) => {
                log::warn!("reading storage at {}: {e:#}", path.display());
                Storage::Unavailable
            }
        };
        *shared.lock().unwrap_or_else(|e| e.into_inner()) = state;
        waker.wake();
    });
    if let Err(e) = spawned {
        log::error!("starting the storage thread: {e:#}");
        *slot.lock().unwrap_or_else(|e| e.into_inner()) = Storage::Unavailable;
    }
    slot
}

/// The simulator's fixture override, so captured screenshots show the same
/// numbers on every machine. `VERSO_SIM_SYSINFO` holds `key=value` pairs
/// separated by `;`, any subset of:
///
/// `mem_total`, `mem_available` (KiB), `rss` (KiB), `uptime` (seconds),
/// `firmware` (text), `storage_free`, `storage_total` (bytes).
///
/// Unknown keys and unparsable values are ignored, so a capture script can
/// set only what its page shows.
pub fn parse_sim(spec: &str) -> (Snapshot, Option<Storage>) {
    let mut snap = Snapshot::default();
    let (mut total, mut available) = (None, None);
    let (mut free_b, mut total_b) = (None, None);
    for (key, value) in spec.split(';').filter_map(|pair| pair.split_once('=')) {
        let (key, value) = (key.trim(), value.trim());
        let number = || value.parse::<u64>().ok();
        match key {
            "mem_total" => total = number(),
            "mem_available" => available = number(),
            "rss" => snap.rss_kib = number(),
            "uptime" => snap.uptime_secs = number(),
            "firmware" => snap.firmware = (!value.is_empty()).then(|| value.to_owned()),
            "storage_free" => free_b = number(),
            "storage_total" => total_b = number(),
            _ => {}
        }
    }
    if let (Some(total_kib), Some(available_kib)) = (total, available) {
        snap.memory = Some(Memory { total_kib, available_kib, estimated: false });
    }
    let storage = match (free_b, total_b) {
        (Some(free), Some(total)) => Some(Storage::Ready { free, total }),
        _ => None,
    };
    (snap, storage)
}

/// [`parse_sim`] of `VERSO_SIM_SYSINFO`, when it is set. Read by the page,
/// not by [`Snapshot::read`], so unit tests passing a fixture root can never
/// pick up a stray environment variable.
pub fn sim() -> Option<(Snapshot, Option<Storage>)> {
    std::env::var("VERSO_SIM_SYSINFO").ok().map(|spec| parse_sim(&spec))
}

/// A `Key:  <number> kB` field, as `/proc/meminfo` and `/proc/self/status`
/// write them. The unit is always kB (meaning KiB) in both files.
fn field_kib(text: &str, key: &str) -> Option<u64> {
    text.lines()
        .find_map(|line| line.strip_prefix(key)?.strip_prefix(':'))
        .and_then(|rest| rest.split_whitespace().next()?.parse().ok())
}

/// `MemTotal` and what a new allocation could use. Without `MemAvailable`
/// (pre-3.14 kernels) this falls back to `MemFree + Buffers + Cached - Shmem`
/// and marks the result estimated. `Cached` counts tmpfs, which `Shmem`
/// subtracts; a kernel too old for `Shmem` leaves the estimate slightly high.
pub fn parse_meminfo(text: &str) -> Option<Memory> {
    let total_kib = field_kib(text, "MemTotal")?;
    if let Some(available_kib) = field_kib(text, "MemAvailable") {
        return Some(Memory { total_kib, available_kib, estimated: false });
    }
    let free = field_kib(text, "MemFree")?;
    let buffers = field_kib(text, "Buffers").unwrap_or(0);
    let cached = field_kib(text, "Cached").unwrap_or(0);
    let shmem = field_kib(text, "Shmem").unwrap_or(0);
    let available_kib = free.saturating_add(buffers).saturating_add(cached).saturating_sub(shmem);
    Some(Memory { total_kib, available_kib, estimated: true })
}

/// Verso's resident set from `/proc/self/status`, in KiB.
pub fn parse_vm_rss_kib(text: &str) -> Option<u64> {
    field_kib(text, "VmRSS")
}

/// Seconds since boot, the first field of `/proc/uptime`. On kernel 3.0.35
/// this freezes while suspended and on 5.15 it does not; shown as read.
pub fn parse_uptime_secs(text: &str) -> Option<u64> {
    let first = text.split_whitespace().next()?;
    let secs: f64 = first.parse().ok()?;
    (secs.is_finite() && secs >= 0.0).then_some(secs as u64)
}

/// Uptime to the minute (`<1m`, `47m`, `4h 12m`, `2d 4h`). Never shows
/// seconds, so the Device section does not change between ticks and costs no
/// refresh traffic.
pub fn format_uptime(secs: u64) -> String {
    let (minutes, hours, days) = (secs / 60, secs / 3600, secs / 86_400);
    if minutes == 0 {
        "<1m".to_owned()
    } else if hours == 0 {
        format!("{minutes}m")
    } else if days == 0 {
        format!("{hours}h {}m", minutes % 60)
    } else {
        format!("{days}d {}h", hours % 24)
    }
}

/// The firmware line from `/etc/prettyversion.txt`, cleaned the way
/// `scripts/collect-diagnostics.sh` cleans it: drop unprintable characters,
/// drop a `(~~otaVersion~~)` template placeholder some firmware leaves
/// behind, trim, and take the first non-empty line (capped at 128 bytes).
/// The leading `Kindle ` is dropped too, since the model is its own row.
pub fn parse_firmware(text: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let printable: String = line.chars().filter(|c| *c == '\t' || !c.is_control()).collect();
        let cleaned = strip_placeholder(&printable);
        let cleaned = cleaned.trim().strip_prefix("Kindle ").unwrap_or(cleaned.trim());
        let capped = &cleaned[..cleaned.len().min(128)];
        (!capped.is_empty()).then(|| capped.trim_end().to_owned())
    })
}

/// [`DeviceModel::name`](crate::platform::DeviceModel::name) as a value
/// field rather than the prose the untested-model notice wants. The backend
/// writes one of three shapes:
///
/// - a known profile, `"Kindle Paperwhite 2 (2013)"` — the leading `Kindle `
///   goes, since the row is already labelled Model;
/// - an unrecognised one, `"this Kindle (id 0x0f01)"`;
/// - the simulator, `"the simulated pw6"`.
///
/// `None` when the backend didn't say, which the page shows as `—`.
pub fn display_model_name(name: &str) -> Option<String> {
    let name = name.trim();
    if name.is_empty() {
        return None;
    }
    if let Some(rest) = name.strip_prefix("this Kindle ") {
        return Some(format!("Unknown {rest}"));
    }
    if let Some(rest) = name.strip_prefix("the simulated ") {
        return Some(format!("Simulated {rest}"));
    }
    Some(name.strip_prefix("Kindle ").unwrap_or(name).to_owned())
}

/// Removes every `(~~…~~)` group, and the spaces or tabs before it. The
/// contents never hold `~`, `(` or `)`, matching the awk in
/// `collect-diagnostics.sh`.
fn strip_placeholder(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find("(~~") {
        let after = &rest[open + 3..];
        let Some(end) = after.find("~~)") else { break };
        if after[..end].contains(['~', '(', ')']) {
            // Not a placeholder: keep it and carry on past the marker.
            out.push_str(&rest[..open + 3]);
            rest = after;
            continue;
        }
        out.push_str(rest[..open].trim_end_matches([' ', '\t']));
        rest = &after[end + 3..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const PW2_MEMINFO: &str = "\
MemTotal:         253952 kB
MemFree:           12345 kB
Buffers:            1234 kB
Cached:            45678 kB
Shmem:               567 kB
SwapTotal:             0 kB
";

    #[test]
    fn mem_available_is_used_when_the_kernel_reports_it() {
        let text = format!("{PW2_MEMINFO}MemAvailable:      56789 kB\n");
        let mem = parse_meminfo(&text).unwrap();
        assert_eq!(mem, Memory { total_kib: 253_952, available_kib: 56_789, estimated: false });
    }

    #[test]
    fn without_mem_available_it_is_estimated_from_free_buffers_and_cached() {
        let mem = parse_meminfo(PW2_MEMINFO).unwrap();
        // 12345 + 1234 + 45678 - 567 (Shmem is tmpfs, already inside Cached).
        assert_eq!(mem, Memory { total_kib: 253_952, available_kib: 58_690, estimated: true });
    }

    #[test]
    fn a_sparse_meminfo_defaults_its_missing_fields_to_zero() {
        // The fallback exists for old kernels, so it must cope with one that
        // reports neither Buffers, Cached nor Shmem: available is then just
        // MemFree, not a guess.
        let mem = parse_meminfo("MemTotal: 253952 kB\nMemFree: 12345 kB\n").unwrap();
        assert_eq!(mem, Memory { total_kib: 253_952, available_kib: 12_345, estimated: true });
    }

    #[test]
    fn a_shmem_larger_than_the_rest_saturates_instead_of_wrapping() {
        let text = "MemTotal: 100 kB\nMemFree: 1 kB\nBuffers: 1 kB\nCached: 1 kB\nShmem: 999 kB\n";
        assert_eq!(parse_meminfo(text).unwrap().available_kib, 0);
    }

    #[test]
    fn meminfo_without_a_total_or_any_free_figure_is_unreadable() {
        assert_eq!(parse_meminfo("MemFree: 10 kB\n"), None, "no MemTotal");
        assert_eq!(parse_meminfo("MemTotal: 100 kB\n"), None, "no MemAvailable and no MemFree");
    }

    #[test]
    fn vm_rss_is_the_current_set_not_the_peak() {
        let status = "Name:\tverso\nVmPeak:\t   90000 kB\nVmHWM:\t   45123 kB\nVmRSS:\t   40000 kB\n";
        assert_eq!(parse_vm_rss_kib(status), Some(40_000));
        assert_eq!(parse_vm_rss_kib("Name:\tverso\n"), None);
    }

    #[test]
    fn uptime_takes_the_first_field_and_ignores_idle_time() {
        assert_eq!(parse_uptime_secs("15036.17 29103.44\n"), Some(15_036));
        assert_eq!(parse_uptime_secs(""), None);
        assert_eq!(parse_uptime_secs("not-a-number 1.0\n"), None);
        assert_eq!(parse_uptime_secs("-1.0 0.0\n"), None, "a negative uptime is nonsense");
    }

    #[test]
    fn uptime_reads_to_the_minute_so_ticks_leave_the_device_section_alone() {
        assert_eq!(format_uptime(0), "<1m");
        assert_eq!(format_uptime(59), "<1m");
        assert_eq!(format_uptime(60), "1m");
        assert_eq!(format_uptime(47 * 60), "47m");
        assert_eq!(format_uptime(4 * 3600 + 12 * 60), "4h 12m");
        assert_eq!(format_uptime(2 * 86_400 + 4 * 3600), "2d 4h");
        assert_eq!(format_uptime(86_400), "1d 0h");
    }

    #[test]
    fn firmware_drops_the_template_placeholder_and_the_kindle_prefix() {
        assert_eq!(parse_firmware("Kindle 5.12.2.2 (379151 038)\n").as_deref(), Some("5.12.2.2 (379151 038)"));
        assert_eq!(parse_firmware("Kindle 5.18.5 (~~otaVersion~~)\n").as_deref(), Some("5.18.5"));
        assert_eq!(parse_firmware("5.16.2.1.1\n").as_deref(), Some("5.16.2.1.1"));
    }

    #[test]
    fn firmware_skips_blank_and_unprintable_leading_lines() {
        assert_eq!(parse_firmware("\n   \n\u{0}\nKindle 5.13.6\n").as_deref(), Some("5.13.6"));
        assert_eq!(parse_firmware(""), None);
        assert_eq!(parse_firmware("   \n"), None);
        let long = format!("Kindle {}\n", "9".repeat(200));
        assert_eq!(parse_firmware(&long).unwrap().len(), 128);
    }

    #[test]
    fn a_lone_marker_is_left_alone_rather_than_eating_the_version() {
        assert_eq!(strip_placeholder("5.18.5 (~~unclosed"), "5.18.5 (~~unclosed");
        assert_eq!(strip_placeholder("5.18.5"), "5.18.5");
    }

    #[test]
    fn model_names_read_as_values_not_prose() {
        // The three shapes the backends produce (kindle_profiles::model,
        // sim_device::model).
        assert_eq!(display_model_name("Kindle Paperwhite 2 (2013)").as_deref(), Some("Paperwhite 2 (2013)"));
        assert_eq!(display_model_name("this Kindle (id 0x0f01)").as_deref(), Some("Unknown (id 0x0f01)"));
        assert_eq!(display_model_name("this Kindle (Kindle Scribe)").as_deref(), Some("Unknown (Kindle Scribe)"));
        assert_eq!(display_model_name("the simulated pw6").as_deref(), Some("Simulated pw6"));
        assert_eq!(display_model_name(""), None, "the backend didn't say");
        assert_eq!(display_model_name("   "), None);
    }

    #[test]
    fn reading_takes_every_source_from_the_given_root() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let write = |rel: &str, text: &str| {
            let path = root.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        write("proc/meminfo", PW2_MEMINFO);
        write("proc/self/status", "VmRSS:\t   40000 kB\n");
        write("proc/uptime", "15036.17 29103.44\n");
        write("etc/prettyversion.txt", "Kindle 5.12.2.2 (379151 038)\n");

        let snap = Snapshot::read(root);
        assert_eq!(snap.memory.unwrap().total_kib, 253_952);
        assert!(snap.memory.unwrap().estimated, "the fixture has no MemAvailable");
        assert_eq!(snap.rss_kib, Some(40_000));
        assert_eq!(snap.uptime_secs, Some(15_036));
        assert_eq!(snap.firmware.as_deref(), Some("5.12.2.2 (379151 038)"));
    }

    #[test]
    fn the_simulator_override_fills_only_what_it_names() {
        let (snap, storage) = parse_sim(
            "mem_total=253952;mem_available=142000;rss=41000;uptime=8040;\
             firmware=5.12.2.2 (379151 038);storage_free=1288490188;storage_total=3435973836",
        );
        assert_eq!(snap.memory, Some(Memory { total_kib: 253_952, available_kib: 142_000, estimated: false }));
        assert_eq!(snap.rss_kib, Some(41_000));
        assert_eq!(snap.uptime_secs, Some(8_040));
        assert_eq!(snap.firmware.as_deref(), Some("5.12.2.2 (379151 038)"));
        assert_eq!(storage, Some(Storage::Ready { free: 1_288_490_188, total: 3_435_973_836 }));
    }

    #[test]
    fn a_partial_or_junk_override_is_ignored_field_by_field() {
        let (snap, storage) = parse_sim("rss=41000;nonsense=1;uptime=notanumber;mem_total=100");
        assert_eq!(snap.rss_kib, Some(41_000));
        assert_eq!(snap.uptime_secs, None, "unparsable value");
        assert_eq!(snap.memory, None, "a total without an available figure says nothing");
        assert_eq!(storage, None, "storage needs both halves");
        assert_eq!(parse_sim(""), (Snapshot::default(), None));
    }

    #[test]
    fn storage_is_read_off_the_ui_thread_and_wakes_it_when_ready() {
        let (tx, rx) = std::sync::mpsc::channel();
        let dir = tempfile::tempdir().unwrap();
        let slot = read_storage(
            dir.path().to_path_buf(),
            Waker::new(move || {
                let _ = tx.send(());
            }),
        );
        rx.recv_timeout(std::time::Duration::from_secs(10)).expect("the helper thread woke the UI");
        match *slot.lock().unwrap() {
            Storage::Ready { free, total } => assert!(total > 0 && free <= total, "free {free} total {total}"),
            other => panic!("expected Ready, got {other:?}"),
        }
    }

    #[test]
    fn a_missing_folder_still_reports_its_filesystem() {
        let (tx, rx) = std::sync::mpsc::channel();
        let dir = tempfile::tempdir().unwrap();
        let slot = read_storage(
            dir.path().join("verso/data/new"),
            Waker::new(move || {
                let _ = tx.send(());
            }),
        );
        rx.recv_timeout(std::time::Duration::from_secs(10)).unwrap();
        assert!(matches!(*slot.lock().unwrap(), Storage::Ready { .. }));
    }

    #[test]
    fn an_empty_root_leaves_every_field_empty_rather_than_guessing() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(Snapshot::read(dir.path()), Snapshot::default());
    }
}
