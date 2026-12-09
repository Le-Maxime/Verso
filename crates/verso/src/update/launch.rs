//! What's left from the launcher and the last run: rollback and Go back,
//! "What's new", and the started marker.

use super::*;

impl Updates {
    /// Why the launcher went back the last time, until the person has seen
    /// it (`dismiss_rollback`). One small file read.
    pub fn rollback(&self) -> Option<Rollback> {
        Rollback::read(&self.paths.root)
    }

    /// OK on the rollback sheet: it isn't shown again.
    pub fn dismiss_rollback(&self) {
        let path = self.paths.root.join(launcher::ROLLBACK_PATH);
        if let Err(e) = std::fs::remove_file(&path)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            log::error!("removing {}: {e}", path.display());
        }
    }

    /// The installed version and the one "Go back" would restore, while
    /// the previous files are kept and the launcher can switch them back.
    /// One small file read.
    pub fn previous(&self) -> Option<(Version, Version)> {
        if !can_install() {
            return None;
        }
        let previous = launcher::previous(&self.paths.root)?;
        Some((previous.current.clone(), previous.go_back()?.clone()))
    }

    /// At start: the notes to show once after an update, from the last
    /// version seen (else the one the launcher updated from); otherwise
    /// None, remembering this version quietly where it is new (see
    /// `whats_new::due`). One or two small file reads.
    /// `VERSO_WHATS_NEW_FROM=<version>` pretends that version was seen
    /// last on a release install, for simulator captures. When the marker
    /// or `installed.json` can't be read, nothing is shown or remembered:
    /// the next start decides.
    pub fn whats_new(&self) -> Option<WhatsNew> {
        let pretend: Option<Version> = std::env::var("VERSO_WHATS_NEW_FROM").ok().and_then(|v| v.parse().ok());
        let seen = match pretend.clone() {
            Some(pretend) => Some(pretend),
            None => {
                let path = self.paths.root.join(whats_new::SEEN_PATH);
                match read_seen(&path) {
                    Ok(seen) => seen,
                    Err(e) => {
                        log::warn!("reading {}: {e}", path.display());
                        return None;
                    }
                }
            }
        };
        let updated_from =
            || launcher::previous(&self.paths.root).filter(|p| p.current == self.app).and_then(|p| p.previous);
        let seen = seen.or_else(updated_from);
        let dev = match (&pretend, self.lock().installed.as_ref()) {
            (Some(_), _) => false,
            // Read again at the next start; `lock` logged why.
            (None, None) => return None,
            (None, Some(installed)) => installed.as_ref().is_none_or(|i| i.dev),
        };
        match whats_new::due(&self.app, seen.as_ref(), dev, &whats_new::built_in()) {
            Due::Nothing => None,
            Due::Remember => {
                self.saw_whats_new();
                None
            }
            Due::Show(notes) => Some(WhatsNew { version: self.app.clone(), from: updated_from().or(seen), notes }),
        }
    }

    /// "What's new" for this version was seen (or isn't for showing).
    pub fn saw_whats_new(&self) {
        let path = self.paths.root.join(whats_new::SEEN_PATH);
        if let Err(e) = crate::store::atomic_bytes(&path, format!("{}\n", self.app).as_bytes()) {
            log::error!("writing {}: {e:#}", path.display());
        }
    }

    /// At startup: if the launcher went back from a version (it didn't
    /// start, or the person asked), that version counts as skipped, so it
    /// isn't offered again; not after a module change, which kept the
    /// version. `rollback.json` stays for the message.
    pub fn note_rollback(&self) {
        let Some(rollback) = Rollback::read(&self.paths.root).filter(|r| !r.module_change()) else { return };
        let Some(version) = rollback.from else { return };
        let mut inner = self.lock();
        if inner.state.is_skipped(&version) {
            return;
        }
        log::info!("the launcher went back from Verso {version} ({:?}); skipping that version", rollback.reason);
        inner.state.skip(&version);
        self.bump();
        self.save(inner);
    }
}

/// Whether the launcher running Verso installs staged updates and goes
/// back (exit codes 85 and 86). Not under an older launcher, the simulator
/// or a hand start; `VERSO_LAUNCHER_PROTOCOL=1` pretends, for captures.
pub fn can_install() -> bool {
    launcher::protocol() >= 1
}

/// Why the launcher went back, in plain words for the rollback sheet.
/// None when the person asked.
#[cfg(test)]
pub fn rollback_reason(reason: &Reason) -> Option<String> {
    Some(match reason {
        Reason::Requested => return None,
        Reason::Exit(code) => format!("It stopped with error {code} while starting."),
        // An abort: a Rust panic, or a failed check in a library.
        Reason::Signal(6) => "It stopped on an internal error while starting.".into(),
        Reason::Signal(signal) => format!("It crashed while starting (signal {signal})."),
        Reason::Hang => "It didn’t open within two minutes.".into(),
        Reason::Interrupted => "It was interrupted twice while starting, for example by a restart.".into(),
        Reason::Install => "Its files couldn’t be put in place.".into(),
        Reason::Other(other) => format!("The launcher gave the reason “{other}”."),
    })
}

/// The log lines worth showing from a failed start: from the panic message
/// if there is one, else the last `max` lines, without their timestamps.
pub fn rollback_details(log: &[String], max: usize) -> Vec<String> {
    // Rust's own panic message ("thread 'main' (123) panicked at …") is the
    // whole of it; the log hook's copy just before it would say it twice.
    let start = log
        .iter()
        .position(|l| l.starts_with("thread '") && l.contains("panicked at"))
        .or_else(|| log.iter().position(|l| l.contains("panicked at")))
        .unwrap_or(log.len().saturating_sub(max));
    log[start..]
        .iter()
        // Advice for developers, which someone reading the sheet can't follow.
        .filter(|l| !l.starts_with("note: run with `RUST_BACKTRACE"))
        .take(max)
        .map(|line| without_time(line))
        .collect()
}

/// A log line without its date and time, as the Kindle writes them
/// **(measured, Phase 6)**: Verso's `[2026-11-19T00:38:01.962Z ERROR verso::x]
/// message` becomes `ERROR verso::x: message`; the launcher's `2026-11-19
/// 04:38:02 launcher: …` and FBInk's `2026/11/19 03:48:50.6053 WARN …` keep
/// what follows the time.
fn without_time(line: &str) -> String {
    let is_date = |s: &str| {
        let b = s.as_bytes();
        b.len() >= 10 && b[..4].iter().all(u8::is_ascii_digit) && (b[4] == b'-' || b[4] == b'/') && b[7] == b[4]
    };
    if let Some(rest) = line.strip_prefix('[')
        && let Some((header, message)) = rest.split_once("] ")
    {
        let mut parts = header.split_whitespace();
        if let (Some(time), Some(level)) = (parts.next(), parts.next())
            && is_date(time)
            && time.contains('T')
        {
            return match parts.next() {
                Some(target) => format!("{level} {target}: {message}"),
                None => format!("{level} {message}"),
            };
        }
    }
    let mut parts = line.splitn(3, ' ');
    match (parts.next(), parts.next(), parts.next()) {
        (Some(date), Some(time), Some(rest)) if date.len() == 10 && is_date(date) && time.contains(':') => {
            rest.to_owned()
        }
        _ => line.to_owned(),
    }
}

/// How long Verso runs after its first frame before it counts as started.
/// A version that crashes right after drawing (say, in the library scan
/// that follows) is still rolled back.
pub const STARTED_DELAY: Duration = Duration::from_secs(5);

/// Tells the launcher, after [`STARTED_DELAY`], that this version works:
/// a version on trial that exits before then is rolled back. Call once
/// the first frame is on screen. Does nothing without a launcher that asks.
pub fn mark_started_soon() {
    if std::env::var_os(launcher::STARTED_ENV).is_none() {
        return;
    }
    let spawned = std::thread::Builder::new().name("started".into()).spawn(|| {
        std::thread::sleep(STARTED_DELAY);
        mark_started();
    });
    if let Err(e) = spawned {
        log::warn!("starting the started-marker thread: {e}");
        mark_started();
    }
}

/// Creates the started marker now: after the delay, or when the person
/// quits sooner (a clean exit after the first frame).
pub fn mark_started() {
    if let Some(path) = std::env::var_os(launcher::STARTED_ENV)
        && let Err(e) = std::fs::write(&path, b"")
    {
        log::warn!("creating the started marker {}: {e}", Path::new(&path).display());
    }
}

/// The version whose notes were seen last: None when the marker is missing
/// or damaged, an error when it can't be read.
fn read_seen(path: &Path) -> std::io::Result<Option<Version>> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let text = String::from_utf8_lossy(&bytes);
    Ok(text.trim().parse().map_err(|_| log::warn!("ignoring {}: {:?}", path.display(), text.trim())).ok())
}
