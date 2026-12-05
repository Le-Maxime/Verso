//! The KOReader sync protocol (kosync), which BookOrbit serves under
//! `/api/v1/koreader`. A book is named by KOReader's partial MD5 of its
//! file, so only byte-identical copies match across devices.
use super::Key;
use md5::{Digest, Md5};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

/// KOReader's `util.partialMD5`: the MD5 of up to 1 KiB at offset 0, then
/// at `1024 << 2i` for i = 0..10, stopping at the end of the file. About
/// 12 KB read. KOReader starts at `lshift(1024, -2)`, which LuaJIT's
/// masked shift makes 0: checked against 50 real sidecars'
/// `partial_md5_checksum`.
pub fn partial_md5(path: &Path) -> io::Result<Key> {
    let mut file = std::fs::File::open(path)?;
    let mut hash = Md5::new();
    let mut sample = Vec::with_capacity(1024);
    for offset in std::iter::once(0).chain((0..=10).map(|i| 1024u64 << (2 * i))) {
        file.seek(SeekFrom::Start(offset))?;
        sample.clear();
        (&mut file).take(1024).read_to_end(&mut sample)?;
        if sample.is_empty() {
            break;
        }
        hash.update(&sample);
    }
    Ok(Key(hash.finalize().iter().map(|b| format!("{b:02x}")).collect()))
}
