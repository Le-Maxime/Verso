//! `<data>/sync-state.json`, owned by the sync thread alone: this device's
//! id, each book's key by library stamp, the server's timestamp of our last
//! push per book, and the positions still to send. Everything here can be
//! rebuilt, so a missing or broken file loads empty (logged) with a new
//! device id; load it once and keep it.
use super::{Key, Local};
use crate::library::Stamp;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

pub const FILE: &str = "sync-state.json";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    /// Sent with every push; a remote record with it is ours.
    pub device_id: String,
    /// By book id.
    keys: BTreeMap<String, CachedKey>,
    /// The server's timestamp of our last push, by book id.
    pub pushed: BTreeMap<String, u64>,
    /// Positions not sent yet, by book id: the newest only.
    pub pending: BTreeMap<String, Local>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct CachedKey {
    stamp: Stamp,
    key: Key,
}

impl State {
    pub fn path(data: &Path) -> PathBuf {
        data.join(FILE)
    }
    /// The saved state, or an empty one; with a device id either way.
    pub fn load(path: &Path) -> Self {
        let mut state: Self = crate::store::read(path).unwrap_or_default();
        if state.device_id.is_empty() {
            state.device_id = new_device_id();
        }
        state
    }
    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        crate::store::atomic(path, self)
    }
    /// The book's cached key, whatever its stamp: a pending position was
    /// read from the file the key was computed for.
    pub fn known_key(&self, id: &str) -> Option<Key> {
        self.keys.get(id).map(|c| c.key.clone())
    }
    /// The book's key, computed when the file's stamp isn't the cached
    /// one's (a changed file gets a new key). `compute` is
    /// `Server::book_key`.
    pub fn key(&mut self, id: &str, stamp: &Stamp, compute: impl FnOnce() -> io::Result<Key>) -> io::Result<Key> {
        if let Some(cached) = self.keys.get(id).filter(|c| c.stamp == *stamp) {
            return Ok(cached.key.clone());
        }
        let key = compute()?;
        self.keys.insert(id.to_owned(), CachedKey { stamp: stamp.clone(), key: key.clone() });
        Ok(key)
    }
}

/// 32 random hex digits, as KOReader's device ids.
fn new_device_id() -> String {
    let mut bytes = [0u8; 16];
    if let Err(e) = std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut bytes)) {
        // Not a secret: only needs to differ from other devices'.
        log::warn!("reading /dev/urandom: {e}");
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
        bytes = (now.as_nanos() ^ (u128::from(std::process::id()) << 64)).to_le_bytes();
    }
    bytes.iter().map(|b| format!("{b:02X}")).collect()
}
