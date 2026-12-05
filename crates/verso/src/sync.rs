//! Reading-position sync with a server, opt in (Settings → Reading →
//! *Progress sync*). The core is protocol-free: a [`Server`] names books
//! and moves positions, and the pure rules here decide when a remote
//! position is offered ([`offer`]) and when ours may overwrite it
//! ([`may_push`]). Both compare only server timestamps, so the Kindle's
//! clock can be wrong. `sync-state.json` (`state`) keeps this device's id,
//! the cached book keys and what is still to send; the last remote position
//! offered for a book is `BookState::sync_seen`. `service` is the
//! `verso-sync` thread that applies them. `kosync` is the one adapter: the
//! KOReader sync protocol, which BookOrbit speaks too.
use crate::document::Position;
use serde::{Deserialize, Serialize};
use std::io;
use std::path::Path;

pub mod kosync;
pub mod service;
pub mod state;
#[cfg(test)]
mod tests;

/// How a server names a book (kosync: the partial MD5).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Key(pub String);

/// A server's record of a book.
#[derive(Clone, Debug, PartialEq)]
pub struct Remote {
    /// An XPointer, or `pdf:<page>` for paged formats.
    pub position: Option<Position>,
    /// 0–1.
    pub percent: Option<f64>,
    /// The device's name, else its kind ("KOReader", "web").
    pub device: String,
    pub device_id: String,
    /// The server's clock, Unix seconds.
    pub timestamp: u64,
}
impl Remote {
    /// Holds nothing to go to.
    pub fn is_empty(&self) -> bool {
        self.position.is_none() && self.percent.is_none()
    }
}

/// A position read here, to send.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Local {
    pub position: Position,
    /// As `BookState::progress` (0–10000).
    pub progress: u32,
    /// When it was read, Unix seconds on this device's clock.
    pub at: u64,
}

/// The last remote position offered or answered for a book
/// (`BookState::sync_seen`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Seen {
    /// The server's timestamp.
    pub timestamp: u64,
    pub device_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<Position>,
}
impl Seen {
    pub fn of(remote: &Remote) -> Self {
        Self { timestamp: remote.timestamp, device_id: remote.device_id.clone(), position: remote.position.clone() }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SyncError {
    /// 401: wrong username or password. Automatic sync stops until the
    /// login changes.
    Unauthorized,
    /// 403.
    Forbidden,
    /// 429, with `Retry-After` in seconds when the server gave one.
    TooManyRequests { retry_after: Option<u64> },
    /// Any other status the server answered with.
    Status(u16),
    /// No answer: no network, a timeout, a refused connection.
    Network(String),
    /// An answer that isn't what the protocol says.
    Unreadable,
    /// *Sync now* or *Test connection* with the mode Off.
    Off,
}
impl std::fmt::Display for SyncError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unauthorized => f.write_str("Wrong username or password"),
            Self::Forbidden => f.write_str("The server refused access"),
            Self::TooManyRequests { .. } => f.write_str("The server is busy"),
            Self::Status(code) => write!(f, "The server answered {code}"),
            Self::Network(e) => write!(f, "Couldn't reach the server: {e}"),
            Self::Unreadable => f.write_str("The server's answer couldn't be read"),
            Self::Off => f.write_str("Progress sync is off"),
        }
    }
}
impl std::error::Error for SyncError {}

/// A sync server, behind one protocol. URLs, headers and how a book is
/// named stay in the adapter.
pub trait Server: Send + Sync {
    /// How this server names a book; cached per file stamp (`state`).
    fn book_key(&self, path: &Path) -> io::Result<Key>;
    fn pull(&self, key: &Key) -> Result<Option<Remote>, SyncError>;
    /// Sends a position; returns the server's timestamp for it.
    fn push(&self, key: &Key, local: &Local) -> Result<u64, SyncError>;
    /// *Test connection*.
    fn check(&self) -> Result<(), SyncError>;
}

/// What to do with a pulled position when a book opens or the Kindle wakes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Offer {
    /// Ours, old, or already dealt with.
    Nothing,
    /// New, but on the page shown or not in the book: recorded as seen
    /// without asking.
    Record,
    /// New and elsewhere: the card or the pill offers it.
    Show,
}

/// Decides an offer, as KOReader's check does. `ours` is this device's id,
/// `pushed` the server's timestamp of our last push for the book, `here`
/// the page shown and `page` the remote's page: by its position, else by
/// its percentage, None with neither.
pub fn offer(remote: &Remote, ours: &str, seen: Option<&Seen>, pushed: u64, here: usize, page: Option<usize>) -> Offer {
    if !fresh(remote, ours, seen, pushed) {
        return Offer::Nothing;
    }
    // 4. On another page.
    match page {
        Some(page) if page != here => Offer::Show,
        _ => Offer::Record,
    }
}

/// Rules 1–3 of [`offer`], which need no page: a remote worth locating.
pub fn fresh(remote: &Remote, ours: &str, seen: Option<&Seen>, pushed: u64) -> bool {
    // 1. Somewhere to go, from another device.
    if remote.is_empty() || remote.device_id == ours {
        return false;
    }
    // 2. Newer than what was offered and what we sent.
    let seen_at = seen.map_or(0, |s| s.timestamp);
    if remote.timestamp <= seen_at.max(pushed) {
        return false;
    }
    // 3. Moved since it was offered. A percentage alone can't say.
    !(remote.position.is_some() && seen.and_then(|s| s.position.as_ref()) == remote.position.as_ref())
}

/// Formats a position syncs for: EPUB's XPointers, and the page of a PDF
/// or comic (CBZ, CBT).
pub fn syncable(path: &Path) -> bool {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or_default();
    ["epub", "pdf", "cbz", "cbt"].iter().any(|known| ext.eq_ignore_ascii_case(known))
}

/// Whether our position may overwrite the server's record: it is empty,
/// ours, or no newer than what this device has seen or sent. Otherwise
/// another device read further since, and the next open offers its
/// position instead.
pub fn may_push(remote: Option<&Remote>, ours: &str, seen: Option<&Seen>, pushed: u64) -> bool {
    match remote {
        None => true,
        Some(r) if r.is_empty() || r.device_id == ours => true,
        Some(r) => r.timestamp <= seen.map_or(0, |s| s.timestamp).max(pushed),
    }
}

/// Settings → Reading → *Progress sync*.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    #[default]
    Off,
    /// Only *Sync now* sends and checks.
    Manual,
    /// Opening and waking check, closing and sleeping send.
    Automatic,
}

/// Which kind of server the address points at.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Preset {
    /// kosync under `/api/v1/koreader` of the address.
    #[default]
    BookOrbit,
    /// KOReader's public server.
    Koreader,
    /// Another kosync server, at the address as given.
    Other,
}

/// The kosync key for a password: its MD5 in lowercase hex. The password
/// itself is never stored.
pub fn password_key(password: &str) -> String {
    use md5::{Digest, Md5};
    Md5::digest(password.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

/// A typed or pasted server address, trimmed; an empty one clears it. It
/// needs its scheme, and holds no spaces or control characters.
pub fn parse_address(typed: &str) -> Result<String, &'static str> {
    let address = typed.trim();
    if address.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("An address can’t contain spaces");
    }
    let scheme = ["https://", "http://"]
        .into_iter()
        .find(|s| address.get(..s.len()).is_some_and(|start| start.eq_ignore_ascii_case(s)));
    match scheme {
        _ if address.is_empty() => Ok(String::new()),
        Some(s) if address.len() > s.len() => Ok(address.to_owned()),
        _ => Err("Start the address with https:// or http://"),
    }
}

/// `settings.json` `progress_sync`. The password is never stored: kosync
/// takes its MD5 as the key. Problem reports redact the address, username
/// and key (`report.sh`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Config {
    pub mode: Mode,
    pub preset: Preset,
    pub address: String,
    pub username: String,
    /// The MD5 of the password, in hex.
    pub key: String,
}
impl Config {
    /// The address (KOReader's server has its own), username and password
    /// are all set, so a request can be tried.
    pub fn has_login(&self) -> bool {
        (self.preset == Preset::Koreader || !self.address.is_empty())
            && !self.username.is_empty()
            && !self.key.is_empty()
    }
}
/// Field by field: one invalid value (a newer build's mode, after a
/// rollback) resets only itself, and anything but an object is the default.
impl<'de> Deserialize<'de> for Config {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        fn field<T: serde::de::DeserializeOwned + Default>(fields: &serde_json::Value, name: &str) -> T {
            fields.get(name).and_then(|v| T::deserialize(v).ok()).unwrap_or_default()
        }
        let v = serde_json::Value::deserialize(d)?;
        Ok(Self {
            mode: field(&v, "mode"),
            preset: field(&v, "preset"),
            address: field(&v, "address"),
            username: field(&v, "username"),
            key: field(&v, "key"),
        })
    }
}
