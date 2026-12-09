use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    let git_dir = Path::new("../../.git");
    let head = git_dir.join("HEAD");
    if head.exists() {
        println!("cargo:rerun-if-changed={}", head.display());
        if let Ok(contents) = std::fs::read_to_string(&head)
            && let Some(reference) = contents.trim().strip_prefix("ref: ")
        {
            let ref_path = git_dir.join(reference);
            if ref_path.exists() {
                println!("cargo:rerun-if-changed={}", ref_path.display());
            }
            let packed = git_dir.join("packed-refs");
            if packed.exists() {
                println!("cargo:rerun-if-changed={}", packed.display());
            }
        }
    }

    let commit = Command::new("git")
        .args(["rev-parse", "--short", "HEAD"])
        .output()
        .ok()
        .filter(|out| out.status.success())
        .and_then(|out| String::from_utf8(out.stdout).ok())
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "unknown".to_owned());

    println!("cargo:rustc-env=VERSO_GIT_COMMIT={commit}");

    embed_release_notes();
    embed_translations();
}

/// `dist/release-notes/<version>.txt` as `(version, text)` pairs in
/// `$OUT_DIR/release_notes.rs`, for "What's new" (`update/whats_new.rs`).
fn embed_release_notes() {
    let dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("../../dist/release-notes");
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut notes: Vec<(String, PathBuf)> = std::fs::read_dir(&dir)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .map(|e| e.path())
                .filter_map(|p| Some((p.file_name()?.to_str()?.strip_suffix(".txt")?.to_owned(), p.clone())))
                .collect()
        })
        .unwrap_or_default();
    notes.sort();
    let mut out = String::from("&[\n");
    for (version, path) in notes {
        let path = path.canonicalize().expect("a release notes file");
        out.push_str(&format!("    ({version:?}, include_str!({:?})),\n", path.display().to_string()));
    }
    out.push_str("]\n");
    let target = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("release_notes.rs");
    std::fs::write(target, out).expect("writing release_notes.rs");
}

/// `translations/<code>.ftl` as `(code, text)` pairs in
/// `$OUT_DIR/translations.rs`, the interface's built-in languages, and
/// English's other parts, `translations/en-parts/<area>.ftl`, as `(area, text)`
/// in `$OUT_DIR/en_parts.rs` (`i18n.rs`).
fn embed_translations() {
    let dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("../../translations");
    println!("cargo:rerun-if-changed={}", dir.display());
    embed_ftl(&dir, "translations.rs");
    let parts = dir.join("en-parts");
    println!("cargo:rerun-if-changed={}", parts.display());
    embed_ftl(&parts, "en_parts.rs");
}

/// The `.ftl` files in `dir` as `(stem, text)` pairs in `$OUT_DIR/<target>`.
fn embed_ftl(dir: &Path, target: &str) {
    let mut files: Vec<(String, PathBuf)> = std::fs::read_dir(dir)
        .expect("a translations folder")
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_file())
        .filter_map(|p| Some((p.file_name()?.to_str()?.strip_suffix(".ftl")?.to_owned(), p.clone())))
        .filter(|(code, _)| !code.starts_with('.'))
        .collect();
    files.sort();
    let mut out = String::from("&[\n");
    for (code, path) in files {
        let path = path.canonicalize().expect("a translation file");
        out.push_str(&format!("    ({code:?}, include_str!({:?})),\n", path.display().to_string()));
    }
    out.push_str("]\n");
    let target = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join(target);
    std::fs::write(target, out).expect("writing the embedded translations");
}
