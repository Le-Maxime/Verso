//! Where things live on the device, and how its storage behaves. Every
//! device path outside `platform/` comes from [`paths`]; the `VERSO_*`
//! development overrides stay with the code that reads each path.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use anyhow::Result;

/// The device's folders. Built once per process.
#[derive(Clone, Debug)]
pub struct DevicePaths {
    /// The user's storage (`/mnt/us`): setup walks it for books, folders are
    /// shown relative to it. On the desktop `$VERSO_STORAGE` plays it when
    /// set; None otherwise.
    pub storage: Option<PathBuf>,
    /// The root that release components install relative to; None in the
    /// simulator and in unit tests (also those built for the Kindle, which
    /// must not touch its real state).
    pub install_root: Option<PathBuf>,
    /// The library folders before the user changes them.
    pub library_folders: Vec<PathBuf>,
    /// The folder picker never goes above `browse_root` and starts at
    /// `browse_start`.
    pub browse_root: PathBuf,
    pub browse_start: PathBuf,
    /// Verso's data folder.
    pub data: PathBuf,
    /// Word-form packs.
    pub wordforms: PathBuf,
    /// Downloaded dictionary packs, one folder each, outside `data` so
    /// backups stay small (they can be downloaded again).
    pub dictionary_downloads: PathBuf,
    /// crengine's CSS files and `hyph/` patterns.
    pub engine_data: PathBuf,
    /// crengine's document cache.
    pub cache: PathBuf,
    /// Folders scanned for fonts.
    pub font_dirs: Vec<PathBuf>,
    /// The folder in `font_dirs` whose subfolders are font packs, installed
    /// from Settings → Updates & downloads → Downloads as
    /// `verso/fonts/<pack>/`: each is scanned too. Only Verso's own folder:
    /// subfolders of the user's `/mnt/us/fonts` would register fonts nobody
    /// set up and lay every book out again.
    pub font_packs: Option<PathBuf>,
    /// The device's own font folder in `font_dirs`: the font menus list
    /// only the fonts from it they know (`screens::text_sheet`).
    pub system_fonts: Option<PathBuf>,
    /// The Scripts download's folder (`fonts-scripts`): the interface falls
    /// back to it for scripts the Kindle lacks, and the font menus list its
    /// fonts only over a book in their script.
    pub script_fonts: Option<PathBuf>,
    /// KOReader's folder, where it would be installed; None where there is
    /// no KOReader to import from (the simulator).
    pub koreader: Option<PathBuf>,
    /// Scratch files that must not outlive a reboot (crash markers).
    pub temp: PathBuf,
    /// The user's sleep pictures, and the copies prepared for the screen.
    pub sleep: PathBuf,
    pub sleep_cache: PathBuf,
}

/// This device's folders.
pub fn paths() -> &'static DevicePaths {
    static PATHS: LazyLock<DevicePaths> = LazyLock::new(device);
    &PATHS
}

#[cfg(feature = "kindle")]
fn device() -> DevicePaths {
    let us = Path::new("/mnt/us");
    DevicePaths {
        storage: Some(us.into()),
        install_root: (!cfg!(test)).then(|| us.into()),
        library_folders: vec![us.join("documents")],
        browse_root: us.into(),
        browse_start: us.into(),
        data: us.join("verso/data"),
        wordforms: us.join("verso/wordforms"),
        dictionary_downloads: us.join("verso/dictionaries"),
        engine_data: us.join("verso/data/cre"),
        cache: us.join("verso/cache"),
        font_dirs: vec![us.join("verso/fonts"), "/usr/java/lib/fonts".into(), us.join("fonts")],
        font_packs: Some(us.join("verso/fonts")),
        system_fonts: Some("/usr/java/lib/fonts".into()),
        script_fonts: Some(us.join("verso/fonts/scripts")),
        koreader: Some(us.join("koreader")),
        temp: "/tmp".into(),
        sleep: us.join("verso/sleep"),
        sleep_cache: us.join("verso/cache/sleep"),
    }
}

#[cfg(feature = "desktop")]
fn device() -> DevicePaths {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let storage = std::env::var_os("VERSO_STORAGE").map(|s| {
        let p = PathBuf::from(s);
        let abs = if p.is_relative() { std::env::current_dir().map_or(p.clone(), |cwd| cwd.join(&p)) } else { p };
        crate::library::collections::normalize(&abs)
    });
    let data_home = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.clone().unwrap_or_default().join(".local/share"));
    DevicePaths {
        library_folders: vec![storage.as_ref().map_or_else(|| repo.join("testbooks"), |s| s.join("documents"))],
        storage,
        install_root: None,
        browse_root: "/".into(),
        browse_start: home.unwrap_or_else(|| "/".into()),
        data: data_home.join("verso"),
        // The packs `scripts/build-wordforms.sh` writes.
        wordforms: repo.join("target/wordforms"),
        dictionary_downloads: data_home.join("verso-dictionaries"),
        engine_data: repo.join("third_party/crengine/cr3gui/data"),
        cache: std::env::temp_dir().join("verso-cache"),
        font_dirs: vec![
            repo.join("assets/fonts"),
            repo.join("assets/fonts/sim-scripts"),
            repo.join("assets/font-packs/scripts"),
            "/usr/share/fonts/liberation-serif-fonts".into(),
            "/usr/share/fonts/liberation-mono-fonts".into(),
        ],
        font_packs: None,
        // Stand-ins for the Kindle's script fonts, under the same names.
        system_fonts: Some(repo.join("assets/fonts/sim-scripts")),
        script_fonts: Some(repo.join("assets/font-packs/scripts")),
        koreader: None,
        temp: std::env::temp_dir().join("verso-simulator"),
        // Inside Verso's own folders, not loose in the XDG data folder.
        sleep: data_home.join("verso/sleep"),
        sleep_cache: std::env::temp_dir().join("verso-cache/sleep"),
    }
}

/// Flushes data written under `dir` to its storage. On the Kindle,
/// `syncfs(fd)` on FUSE is a no-op on Linux < 5.13 (PW4 4.1, Oasis 3 /
/// PW5 4.9) and whenever Amazon's FUSE daemon omits `FUSE_SYNCFS`, so
/// `sync(2)` flushes the backing filesystem. On Linux desktop, `syncfs(dir)`
/// avoids syncing unrelated host disks.
pub fn sync_storage(dir: &Path) -> Result<()> {
    #[cfg(all(feature = "desktop", target_os = "linux"))]
    {
        use std::os::fd::AsRawFd;
        let folder = std::fs::File::open(dir)?;
        // SAFETY: folder is a valid open file descriptor for the duration of the call.
        if unsafe { libc::syncfs(folder.as_raw_fd()) } != 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        Ok(())
    }
    #[cfg(not(all(feature = "desktop", target_os = "linux")))]
    {
        let _ = dir;
        // SAFETY: sync(2) takes no arguments and cannot fail.
        unsafe { libc::sync() };
        Ok(())
    }
}
