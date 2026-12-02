//! Builds the public keys in `keys/*.pub` into the crate: `catalog.pub` as
//! the dictionary catalog key, every other one as a release key. Missing keys
//! give empty lists: such a build can't verify a release or a catalog.
use std::{env, fmt::Write, fs, path::PathBuf};

fn main() {
    // Resolved at run time, so a moved checkout reads its own keys.
    let dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap()).join("keys");
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut keys = Vec::new();
    if let Ok(entries) = fs::read_dir(&dir) {
        for entry in entries {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|e| e == "pub") {
                let name = path.file_stem().unwrap().to_string_lossy().into_owned();
                keys.push((name, fs::read_to_string(&path).unwrap()));
            }
        }
    }
    // The catalog key is CI's: it must never sign a release.
    let (catalog, mut release): (Vec<_>, Vec<_>) = keys.into_iter().partition(|(name, _)| name == "catalog");
    // The main key first, then the rest by name.
    release.sort_by(|a, b| (a.0 != "main", &a.0).cmp(&(b.0 != "main", &b.0)));
    let mut out = String::new();
    for (constant, keys) in [("RELEASE_KEYS", release), ("CATALOG_KEYS", catalog)] {
        writeln!(out, "pub const {constant}: &[(&str, &str)] = &[").unwrap();
        for (name, key) in keys {
            writeln!(out, "    ({name:?}, {key:?}),").unwrap();
        }
        out.push_str("];\n");
    }
    fs::write(PathBuf::from(env::var("OUT_DIR").unwrap()).join("keys.rs"), out).unwrap();
}
