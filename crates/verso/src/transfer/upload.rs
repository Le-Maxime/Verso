//! What the upload handlers (Books, Files, Dictionaries) share: the
//! Kindle screen's Receiving row, part files, the free-space reserve,
//! streaming a body to storage, small JSON bodies, and the JSON errors every
//! `/api/` call answers with (`{"error": …}`).
//!
//! Free space is checked through one `Space` shared by the three tabs:
//! each upload reserves its size until its bytes are written, so uploads
//! running side by side can't each see the same free space and together
//! eat into `FREE_SPACE_RESERVE`.

use crate::lock::MutexExt;
use std::io::{self, Read, Write};
use std::path::Path;
use std::sync::{Arc, Mutex};

use serde_json::json;

use super::Activity;
use super::device::FreeSpace;
use super::http::{Body, Response};
use super::server::PartFile;

/// Free space kept in reserve before writing an upload (50 MiB).
pub const FREE_SPACE_RESERVE: u64 = 50 * 1024 * 1024;

/// Reports uploads and deletes to the Kindle screen's activity list.
pub trait ActivitySink: Send + Sync {
    fn begin_receiving(&self, name: String) -> u64;
    fn finish_receiving(&self, id: u64, received: Option<Activity>);
    fn push(&self, activity: Activity);
}

/// Keeps a `Receiving` row on the Kindle screen until the upload finishes,
/// fails or is cancelled.
pub(super) struct UploadGuard<'a> {
    sink: &'a dyn ActivitySink,
    id: Option<u64>,
}

impl<'a> UploadGuard<'a> {
    pub(super) fn start(sink: &'a dyn ActivitySink, name: String) -> Self {
        Self { sink, id: Some(sink.begin_receiving(name)) }
    }

    pub(super) fn finish(mut self, received: Activity) {
        if let Some(id) = self.id.take() {
            self.sink.finish_receiving(id, Some(received));
        }
    }
}

impl Drop for UploadGuard<'_> {
    fn drop(&mut self) {
        if let Some(id) = self.id.take() {
            self.sink.finish_receiving(id, None);
        }
    }
}

/// A JSON error: `{"error": message}`.
pub(super) fn err(status: u16, message: &str) -> Response {
    Response::json(status, &json!({ "error": message }))
}

/// What a change refused until Verso restarts says, after Files edited its
/// data.
pub(super) fn restart_first(store: &crate::store::Store) -> String {
    let device = crate::platform::device_name();
    store.l10n().fmt("web-restart-first", &[("device", device.into())])
}

/// A body that broke off: stopping, a stall, or the client gone.
pub(super) fn read_error(e: io::Error) -> Response {
    match e.kind() {
        io::ErrorKind::Interrupted => err(503, "Wi-Fi transfer is stopping."),
        io::ErrorKind::TimedOut => err(408, "The upload timed out."),
        _ => err(400, "The upload didn't finish."),
    }
}

/// Storage refused a write: full (`507`) or another error (`500`).
pub(super) fn write_error(context: &str, e: io::Error) -> Response {
    if e.raw_os_error() == Some(libc::ENOSPC) {
        return err(507, &format!("Not enough free space on the {}.", crate::platform::device_name()));
    }
    log::warn!("web app: {context}: {e}");
    err(500, &format!("{context}: {e}"))
}

/// Free space on the Kindle's storage, less what running uploads have
/// reserved but not written yet.
#[derive(Clone)]
pub struct Space {
    free: FreeSpace,
    /// Bytes reserved and not yet written, across every upload.
    pending: Arc<Mutex<u64>>,
}

impl Space {
    pub fn new(free: FreeSpace) -> Self {
        Self { free, pending: Arc::new(Mutex::new(0)) }
    }

    /// `Ok` if `dir`'s storage has room for `size` more bytes and the
    /// reserve, beside what's reserved.
    pub(super) fn check(&self, dir: &Path, size: u64) -> Result<(), Response> {
        let pending = self.pending.lock_unpoisoned();
        self.fits(dir, size, *pending)
    }

    /// Like `check`, and holds `size` bytes for the caller until it has
    /// written them (`Reservation::wrote`) or drops the reservation.
    pub(super) fn reserve(&self, dir: &Path, size: u64) -> Result<Reservation, Response> {
        // Held across the reading, so two uploads can't both pass on it.
        let mut pending = self.pending.lock_unpoisoned();
        self.fits(dir, size, *pending)?;
        *pending = pending.saturating_add(size);
        Ok(Reservation { pending: self.pending.clone(), left: size })
    }

    fn fits(&self, dir: &Path, size: u64, pending: u64) -> Result<(), Response> {
        match (self.free)(dir) {
            Ok(free) if free.saturating_sub(pending) < size.saturating_add(FREE_SPACE_RESERVE) => Err(err(
                507,
                &format!("Not enough free space on the {} (50 MB is kept in reserve).", crate::platform::device_name()),
            )),
            Ok(_) => Ok(()),
            Err(e) => {
                log::warn!("web app: reading free space for {}: {e}", dir.display());
                Err(err(500, &format!("Couldn't check free space on the {}.", crate::platform::device_name())))
            }
        }
    }
}

/// Bytes an upload will still write; released as they reach storage (where
/// free space shows them) or when dropped.
pub(super) struct Reservation {
    pending: Arc<Mutex<u64>>,
    left: u64,
}

impl Reservation {
    /// `n` more bytes reached storage.
    pub(super) fn wrote(&mut self, n: u64) {
        let n = n.min(self.left);
        if n > 0 {
            self.left -= n;
            let mut pending = self.pending.lock_unpoisoned();
            *pending = pending.saturating_sub(n);
        }
    }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        let left = self.left;
        self.wrote(left);
    }
}

/// Writes the rest of `body` to `out` through `buf`, showing each chunk to
/// `seen` (to hash it) and releasing it from `reserved`. `what` names it
/// in errors ("the book").
pub(super) fn receive(
    body: &mut Body<'_>,
    out: &mut impl Write,
    buf: &mut [u8],
    what: &str,
    reserved: &mut Reservation,
    mut seen: impl FnMut(&[u8]),
) -> Result<(), Response> {
    loop {
        match body.read(buf) {
            Ok(0) => return Ok(()),
            Ok(n) => {
                seen(&buf[..n]);
                out.write_all(&buf[..n]).map_err(|e| write_error(&format!("Couldn't write {what}"), e))?;
                reserved.wrote(n as u64);
            }
            Err(e) => return Err(read_error(e)),
        }
    }
}

/// A small JSON body (at most `limit` bytes); `expected` says what it should be.
pub(super) fn read_json<T: serde::de::DeserializeOwned>(
    body: &mut Body<'_>,
    limit: usize,
    expected: &str,
) -> Result<T, Response> {
    let Ok(Some(bytes)) = body.read_small(limit) else {
        return Err(err(413, "Request too large."));
    };
    serde_json::from_slice(&bytes).map_err(|_| err(400, expected))
}

pub(super) fn create_part(dir: &Path, name: &str) -> io::Result<PartFile> {
    let first = dir.join(format!("{name}.part"));
    match PartFile::create(first) {
        Ok(part) => return Ok(part),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
    }
    for n in 2u32..=64 {
        let candidate = dir.join(format!("{name}.{n}.part"));
        match PartFile::create(candidate) {
            Ok(part) => return Ok(part),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::new(io::ErrorKind::AlreadyExists, "too many simultaneous uploads with the same name"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concurrent_reservations_keep_the_reserve() {
        let space = Space::new(Arc::new(|_| Ok(FREE_SPACE_RESERVE + 100)));
        let dir = Path::new("/");
        let mut first = space.reserve(dir, 60).unwrap();
        // Alone it would fit; beside the first upload's 60 bytes it doesn't.
        assert_eq!(space.reserve(dir, 60).err().unwrap().status, 507);
        assert_eq!(space.check(dir, 60).err().unwrap().status, 507);
        assert!(space.reserve(dir, 40).is_ok());
        // Written bytes show in free space (a fixed fake here), so they leave
        // the reservation; the rest goes when the upload ends.
        first.wrote(30);
        assert!(space.check(dir, 70).is_ok());
        drop(first);
        assert!(space.reserve(dir, 100).is_ok());
    }
}
