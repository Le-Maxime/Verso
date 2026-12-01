//! What the upload handlers (Books, Files, Dictionaries) share: the
//! Kindle screen's Receiving row, part files, the free-space reserve,
//! streaming a body to storage, small JSON bodies, and the JSON errors every
//! `/api/` call answers with (`{"error": …}`).

use std::io::{self, Read, Write};
use std::path::Path;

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
        return err(507, "Not enough free space on the Kindle.");
    }
    log::warn!("web app: {context}: {e}");
    err(500, &format!("{context}: {e}"))
}

/// `Ok` if `dir`'s storage has room for `size` more bytes and the reserve.
pub(super) fn check_free_space(free_space: &FreeSpace, dir: &Path, size: u64) -> Result<(), Response> {
    match free_space(dir) {
        Ok(free) if free < size.saturating_add(FREE_SPACE_RESERVE) => {
            Err(err(507, "Not enough free space on the Kindle (50 MB is kept in reserve)."))
        }
        Ok(_) => Ok(()),
        Err(e) => {
            log::warn!("web app: reading free space for {}: {e}", dir.display());
            Err(err(500, "Couldn't check free space on the Kindle."))
        }
    }
}

/// Writes the rest of `body` to `out` through `buf`, showing each chunk to
/// `seen` (to hash it). `what` names it in errors ("the book").
pub(super) fn receive(
    body: &mut Body<'_>,
    out: &mut impl Write,
    buf: &mut [u8],
    what: &str,
    mut seen: impl FnMut(&[u8]),
) -> Result<(), Response> {
    loop {
        match body.read(buf) {
            Ok(0) => return Ok(()),
            Ok(n) => {
                seen(&buf[..n]);
                out.write_all(&buf[..n]).map_err(|e| write_error(&format!("Couldn't write {what}"), e))?;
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
