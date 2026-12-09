//! Durable, atomic record writes (`<path>.tmp`, sync, rename, sync the
//! folder) and the reads that go with them. `Store::freeze` stops every
//! write under a data folder here.
use crate::lock::MutexExt;
use anyhow::{Context, Result};
use serde::Serialize;
use std::io::Write;
use std::path::{Path, PathBuf};

pub(crate) fn read<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    match std::fs::read(path) {
        Ok(bytes) => match serde_json::from_slice(&bytes) {
            Ok(s) => Some(s),
            Err(e) => {
                log::warn!("ignoring invalid {}: {e}", path.display());
                None
            }
        },
        Err(e) => {
            if e.kind() != std::io::ErrorKind::NotFound {
                log::warn!("reading {}: {e}", path.display());
            }
            None
        }
    }
}
/// Reads a file about to be rewritten. Unlike `read`, only a missing file
/// is None: one that can't be read is an error, so a passing I/O failure
/// never turns a whole history into the default. A file that doesn't parse
/// is set aside as `<name>.bad` (it's lost either way) and read as missing;
/// in a frozen data folder it stays where it is.
pub(crate) fn read_to_edit<T: serde::de::DeserializeOwned>(path: &Path) -> Result<Option<T>> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(anyhow::Error::from(e).context(format!("reading {}", path.display()))),
    };
    match serde_json::from_slice(&bytes) {
        Ok(value) => Ok(Some(value)),
        Err(e) => {
            set_aside(path, &e)?;
            Ok(None)
        }
    }
}
/// Moves an invalid record aside as `<name>.bad`; in a frozen data folder it
/// stays where it is.
pub(crate) fn set_aside(path: &Path, error: &impl std::fmt::Display) -> Result<()> {
    if frozen(path) {
        return Ok(());
    }
    let mut bad = path.as_os_str().to_owned();
    bad.push(".bad");
    log::warn!("setting aside invalid {}: {error}", path.display());
    std::fs::rename(path, &bad).with_context(|| format!("setting aside invalid {}", path.display()))
}
/// Reads a record that a caller decides a write from, leaving the file as it
/// is: only a missing file is None. One that can't be read (an `io::Error`
/// underneath) or doesn't parse is an error, never a default.
pub(crate) fn read_checked<T: serde::de::DeserializeOwned>(path: &Path) -> Result<Option<T>> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(anyhow::Error::from(e).context(format!("reading {}", path.display()))),
    };
    serde_json::from_slice(&bytes).map(Some).with_context(|| format!("reading {}", path.display()))
}
pub(crate) fn atomic(path: &Path, value: &impl Serialize) -> Result<()> {
    atomic_bytes(path, &serde_json::to_vec(value)?)
}
/// Data folders frozen by `Store::freeze`. A list of folders, not one
/// switch, so tests with their own folders don't affect each other.
static FROZEN: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());

/// Stops every save under `root` (`Store::freeze`).
pub(super) fn freeze(root: PathBuf) {
    FROZEN.lock_unpoisoned().push(root);
}

/// Whether `path` is in a frozen data folder: its save is skipped.
pub(super) fn frozen(path: &Path) -> bool {
    let frozen = FROZEN.lock_unpoisoned();
    if frozen.is_empty() || !frozen.iter().any(|root| path.starts_with(root)) {
        return false;
    }
    log::debug!("not saving {}: restarting to apply edits", path.display());
    true
}

/// Folders `atomic_bytes` has written to, and whether each takes a
/// directory fsync. Every page turn saves a record, and on the Kindle's FUSE
/// storage each check is a round trip, so they are made once per folder.
static FOLDERS: std::sync::Mutex<std::collections::BTreeMap<PathBuf, bool>> =
    std::sync::Mutex::new(std::collections::BTreeMap::new());

fn tmp_path(path: &Path) -> PathBuf {
    let mut tmp = path.as_os_str().to_os_string();
    tmp.push(".tmp");
    PathBuf::from(tmp)
}

/// Syncs `parent` so renames inside it are durable, caching whether `parent`
/// accepts directory fsync (FAT/FUSE on the Kindle may return `EINVAL`/`ENOSYS`).
fn sync_dir(parent: &Path, known: Option<bool>) -> Result<()> {
    let syncs = known.unwrap_or(true)
        && match std::fs::File::open(parent)?.sync_all() {
            Ok(()) => true,
            Err(e) if matches!(e.raw_os_error(), Some(libc::EINVAL | libc::ENOSYS)) => false,
            Err(e) => return Err(e.into()),
        };
    if known != Some(syncs) {
        FOLDERS.lock_unpoisoned().insert(parent.to_owned(), syncs);
    }
    Ok(())
}

#[cfg(test)]
thread_local! {
    static BATCH_SYNCS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn batch_sync_count() -> usize {
    BATCH_SYNCS.with(std::cell::Cell::get)
}

/// Flushes dirty data written to `dir` before a multi-file batch rename.
fn sync_batch_data(dir: &Path) -> Result<()> {
    #[cfg(test)]
    BATCH_SYNCS.with(|n| n.set(n.get() + 1));
    crate::platform::storage::sync_storage(dir)
}

/// Every record under the data folder is written here (or by `atomic` /
/// `atomic_batch`), so `Store::freeze` stops all of them at once.
pub(crate) fn atomic_bytes(path: &Path, bytes: &[u8]) -> Result<()> {
    if frozen(path) {
        return Ok(());
    }
    let parent = path.parent().context("record has no parent directory")?;
    let mut known = FOLDERS.lock_unpoisoned().get(parent).copied();
    if known.is_none() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = tmp_path(path);
    let mut f = match std::fs::File::create(&tmp) {
        // Removed since it was last written to.
        Err(e) if known.is_some() && e.kind() == std::io::ErrorKind::NotFound => {
            known = None;
            std::fs::create_dir_all(parent)?;
            std::fs::File::create(&tmp)?
        }
        f => f?,
    };
    if let Err(e) = f.write_all(bytes).and_then(|()| f.sync_all()) {
        drop(f);
        let _ = std::fs::remove_file(&tmp);
        return Err(e.into());
    }
    if let Err(e) = std::fs::rename(&tmp, path) {
        drop(f);
        let _ = std::fs::remove_file(&tmp);
        return Err(e.into());
    }
    // On Linux VFAT (Kobo's /mnt/onboard), rename attaches the inode to the
    // target directory entry and only marks it dirty; syncing the parent
    // directory does not flush that inode's size or start cluster. Syncing the
    // renamed file itself writes them into the target entry before power can cut.
    f.sync_all()?;
    drop(f);
    sync_dir(parent, known)
}

/// Writes `files` (unique `(filename, bytes)` pairs inside `dir`) with one data
/// durability barrier before any rename:
/// 1. Write every `<name>.tmp` without per-file fsync.
/// 2. Flush data once (`f.sync_all()` for a single file, or `sync_batch_data`
///    for multiple files) so no crash can expose a partial final file.
/// 3. Rename `<name>.tmp` → `<name>` in order, stopping at the first error and
///    removing all unrenamed `.tmp` files.
/// 4. Sync `dir` once (respecting the cached `FOLDERS` dir-sync check).
///
/// Returns `(written, error)` where `written` is how many files were renamed
/// into place and `error` carries the failing file index (`None` for a batch or
/// directory sync failure).
pub(crate) fn atomic_batch(dir: &Path, files: &[(String, Vec<u8>)]) -> (usize, Option<(Option<usize>, anyhow::Error)>) {
    atomic_batch_with_progress(dir, files, &mut |_, _| {})
}

pub(super) fn atomic_batch_with_progress(
    dir: &Path,
    files: &[(String, Vec<u8>)],
    progress: &mut dyn FnMut(usize, usize),
) -> (usize, Option<(Option<usize>, anyhow::Error)>) {
    if files.is_empty() {
        return (0, None);
    }
    let total = files.len();
    if frozen(dir) {
        progress(total, total);
        return (total, None);
    }
    if let [(name, bytes)] = files {
        return match atomic_bytes(&dir.join(name), bytes) {
            Ok(()) => {
                progress(1, 1);
                (1, None)
            }
            Err(e) => (0, Some((Some(0), e))),
        };
    }

    let mut known = FOLDERS.lock_unpoisoned().get(dir).copied();
    let mut dir_created = false;
    if known.is_none() {
        if let Err(e) = std::fs::create_dir_all(dir) {
            return (0, Some((Some(0), e.into())));
        }
        dir_created = true;
    }

    let mut staged: Vec<(PathBuf, PathBuf)> = Vec::with_capacity(files.len());
    for (i, (name, bytes)) in files.iter().enumerate() {
        let path = dir.join(name);
        let tmp = tmp_path(&path);
        let mut f = match std::fs::File::create(&tmp) {
            Err(e) if !dir_created && e.kind() == std::io::ErrorKind::NotFound => {
                known = None;
                dir_created = true;
                match std::fs::create_dir_all(dir).and_then(|()| std::fs::File::create(&tmp)) {
                    Ok(f) => f,
                    Err(e) => {
                        for (t, _) in &staged {
                            let _ = std::fs::remove_file(t);
                        }
                        return (0, Some((Some(i), e.into())));
                    }
                }
            }
            Ok(f) => f,
            Err(e) => {
                for (t, _) in &staged {
                    let _ = std::fs::remove_file(t);
                }
                return (0, Some((Some(i), e.into())));
            }
        };
        if let Err(e) = f.write_all(bytes) {
            drop(f);
            let _ = std::fs::remove_file(&tmp);
            for (t, _) in &staged {
                let _ = std::fs::remove_file(t);
            }
            return (0, Some((Some(i), e.into())));
        }
        staged.push((tmp, path));
    }

    if let Err(e) = sync_batch_data(dir) {
        for (t, _) in &staged {
            let _ = std::fs::remove_file(t);
        }
        return (0, Some((None, e)));
    }

    let mut written = 0;
    let mut rename_error = None;
    for (i, (tmp, path)) in staged.iter().enumerate() {
        if let Err(e) = std::fs::rename(tmp, path) {
            for (leftover, _) in &staged[i..] {
                let _ = std::fs::remove_file(leftover);
            }
            rename_error = Some((Some(i), e.into()));
            break;
        }
        written += 1;
        progress(written, total);
    }

    if written > 0 {
        // Flush the renamed inodes too: on Linux VFAT, `sync_dir` does not
        // write their size and start cluster into the target directory entries.
        let post_sync = crate::platform::storage::sync_storage(dir);
        let dir_sync = sync_dir(dir, known);
        if rename_error.is_none() {
            if let Err(e) = post_sync {
                return (written, Some((None, e)));
            }
            if let Err(e) = dir_sync {
                return (written, Some((None, e)));
            }
        }
    }
    (written, rename_error)
}
