//! The bounded buffer pool pages are drawn into: `PixelPool` (`new`,
//! `take`, `close`), the `PixelBuf` it lends each `Page`, and
//! `pixel_bytes`, the size of one page's buffer.
use super::*;

/// Maximum buffers kept in a page pixel pool (capped further by byte budget).
pub(super) const POOL_MAX_BUFFERS: usize = 4;
/// Byte budget for pooled page buffers (matches `PageCache::DEFAULT_MAX_BYTES`:
/// 4 buffers on Gray8 PW6, 3 buffers on Color32 Colorsoft).
const POOL_MAX_BYTES: usize = 32 * 1024 * 1024;
pub(super) struct PixelPoolInner {
    bytes: usize,
    pub(super) max_buffers: usize,
    closed: bool,
    buffers: Vec<Vec<u8>>,
}

/// Bounded pool returning evicted `Page::pixels` buffers back to `verso-book`
/// so steady-state page renders avoid allocating and memsetting 2–8.6 MB per
/// turn and dropping them on the UI thread's glibc arena.
pub(crate) struct PixelPool {
    pub(super) inner: Mutex<PixelPoolInner>,
}

impl PixelPool {
    pub(super) fn new(bytes: usize) -> Arc<Self> {
        let max_buffers = POOL_MAX_BYTES.checked_div(bytes).map_or(0, |n| n.clamp(1, POOL_MAX_BUFFERS));
        Arc::new(Self {
            inner: Mutex::new(PixelPoolInner {
                bytes,
                max_buffers,
                closed: false,
                buffers: Vec::with_capacity(max_buffers),
            }),
        })
    }

    pub(super) fn take(self: &Arc<Self>) -> PixelBuf {
        let (reused, bytes) = {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            (inner.buffers.pop(), inner.bytes)
        };
        let data = match reused {
            Some(buf) if buf.len() == bytes => buf,
            _ => vec![255; bytes],
        };
        PixelBuf { data, pool: Some(Arc::clone(self)) }
    }

    fn put(&self, buf: Vec<u8>) {
        // Drop any rejected buffer outside the lock.
        let discarded = {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if !inner.closed && buf.len() == inner.bytes && inner.buffers.len() < inner.max_buffers {
                inner.buffers.push(buf);
                None
            } else {
                Some(buf)
            }
        };
        drop(discarded);
    }

    /// Marks the pool closed and frees all pooled buffers on the calling thread
    /// (run on `verso-book` before `release_freed_memory()` so idle Library RSS
    /// does not retain page buffers).
    pub(super) fn close(&self) {
        let buffers = {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            inner.closed = true;
            std::mem::take(&mut inner.buffers)
        };
        drop(buffers);
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).buffers.len()
    }
}

/// Page pixel buffer that recycles its backing allocation into `PixelPool` on drop.
pub struct PixelBuf {
    data: Vec<u8>,
    pool: Option<Arc<PixelPool>>,
}

impl PixelBuf {
    pub(super) fn as_mut_slice(&mut self) -> &mut [u8] {
        &mut self.data
    }
}

impl Deref for PixelBuf {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        &self.data
    }
}

impl AsRef<[u8]> for PixelBuf {
    fn as_ref(&self) -> &[u8] {
        &self.data
    }
}

impl From<Vec<u8>> for PixelBuf {
    fn from(data: Vec<u8>) -> Self {
        Self { data, pool: None }
    }
}

impl Clone for PixelBuf {
    fn clone(&self) -> Self {
        Self { data: self.data.clone(), pool: None }
    }
}

impl PartialEq for PixelBuf {
    fn eq(&self, other: &Self) -> bool {
        self.data == other.data
    }
}

impl PartialEq<Vec<u8>> for PixelBuf {
    fn eq(&self, other: &Vec<u8>) -> bool {
        self.data == *other
    }
}

impl PartialEq<[u8]> for PixelBuf {
    fn eq(&self, other: &[u8]) -> bool {
        self.data.as_slice() == other
    }
}

impl std::fmt::Debug for PixelBuf {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PixelBuf").field("len", &self.data.len()).field("pooled", &self.pool.is_some()).finish()
    }
}

impl Drop for PixelBuf {
    fn drop(&mut self) {
        if let Some(pool) = self.pool.take()
            && !self.data.is_empty()
        {
            pool.put(std::mem::take(&mut self.data));
        }
    }
}

pub(super) fn pixel_bytes((w, h): (u32, u32), color: ColorMode) -> usize {
    let bpp = match color {
        ColorMode::Gray8 => 1,
        ColorMode::Color32 => 4,
    };
    w as usize * h as usize * bpp
}
