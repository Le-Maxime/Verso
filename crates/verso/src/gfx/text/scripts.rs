//! On-demand script fallback fonts for the interface.
//!
//! The UI bundles only Inter, Literata and Noto IPA. Other scripts fall back
//! to the Kindle's built-in fonts in `/usr/java/lib/fonts` and, for scripts the
//! Kindle lacks, to the optional `fonts-scripts` pack in `verso/fonts/scripts`.
//! Each script's files are loaded (memory-mapped by `fontdb`) the first time
//! that script is shaped, so Latin-only UI pays nothing for the large CJK fonts.

use std::collections::HashSet;
use std::path::PathBuf;

use cosmic_text::FontSystem;
use unicode_script::{Script, UnicodeScript};

/// Candidate font files for one script, grouped by family in preference order.
/// The first group with at least one existing file in `script_dirs` is loaded.
fn file_groups(script: Script) -> &'static [&'static [&'static str]] {
    match script {
        Script::Arabic => &[&["NotoNaskh-Regular.ttf", "NotoNaskh-Bold.ttf"]],
        Script::Hebrew => &[&["NotoSansHebrew-Regular.ttf", "NotoSansHebrew-Bold.ttf"]],
        Script::Bengali => &[&["NotoSansBengali-Regular.ttf"]],
        Script::Devanagari => &[&["NotoSansDevanagari-Regular.ttf"]],
        Script::Gujarati => &[&["NotoSansGujarati-Regular.ttf"]],
        Script::Kannada => &[&["NotoSansKannada-Regular.ttf"]],
        Script::Malayalam => &[&["NotoSansMalayalam-Regular.ttf"], &["RIT-MeeraNew.otf"]],
        Script::Tamil => &[&["NotoSansTamil-Regular.ttf"]],
        Script::Telugu => &[&["NotoSansTelugu-Regular.ttf"]],
        Script::Hangul => &[&["NotoSansKR-Regular.otf", "NotoSansKR-Black.otf"], &["NotoSansCJKkr-Regular.otf"]],
        Script::Hiragana | Script::Katakana => {
            &[&["TBGothicMed_213.ttf", "TBGothicBold_213.ttf"], &["NotoSansCJKjp-Regular.otf"]]
        }
        Script::Han => &[
            &["STHeitiMedium.ttf", "STHeitiBold.ttf"],
            &["TBGothicMed_213.ttf", "TBGothicBold_213.ttf"],
            &["NotoSansCJKsc-Regular.otf"],
            &["NotoSansCJKjp-Regular.otf"],
        ],
        // Scripts pack (`fonts-scripts`, installed to `verso/fonts/scripts/`).
        Script::Thai => &[&["NotoSerifThai-Regular.ttf", "NotoSerifThai-Bold.ttf"]],
        Script::Armenian => &[&["NotoSerifArmenian-Regular.ttf", "NotoSerifArmenian-Bold.ttf"]],
        Script::Georgian => &[&["NotoSerifGeorgian-Regular.ttf", "NotoSerifGeorgian-Bold.ttf"]],
        Script::Khmer => &[&["NotoSerifKhmer-Regular.ttf", "NotoSerifKhmer-Bold.ttf"]],
        Script::Myanmar => &[&["Padauk-Regular.ttf", "Padauk-Bold.ttf"]],
        Script::Ethiopic => &[&["NotoSerifEthiopic-Regular.ttf", "NotoSerifEthiopic-Bold.ttf"]],
        Script::Sinhala => &[&["NotoSerifSinhala-Regular.ttf", "NotoSerifSinhala-Bold.ttf"]],
        Script::Gurmukhi => &[&["NotoSerifGurmukhi-Regular.ttf", "NotoSerifGurmukhi-Bold.ttf"]],
        Script::Oriya => &[&["NotoSerifOriya-Regular.ttf", "NotoSerifOriya-Bold.ttf"]],
        _ => &[],
    }
}

/// Family names `cosmic-text`'s `Fallback::script_fallback` tries for `script`.
/// Names match the TrueType family strings in `/usr/java/lib/fonts`, the
/// `fonts-scripts` pack, and the simulator's subsetted test fonts.
pub fn fallback_families(script: Script, locale: &str) -> &'static [&'static str] {
    match script {
        Script::Arabic => &["Noto Naskh Arabic", "Noto Naskh Arabic UI"],
        Script::Hebrew => &["Noto Sans Hebrew", "Noto Sans Hebrew Light", "Noto Serif Hebrew"],
        Script::Bengali => &["Noto Sans Bengali"],
        Script::Devanagari => &["Noto Sans Devanagari"],
        Script::Gujarati => &["Noto Sans Gujarati"],
        Script::Kannada => &["Noto Sans Kannada"],
        Script::Malayalam => &["Noto Sans Malayalam", "RIT Meera New"],
        Script::Tamil => &["Noto Sans Tamil"],
        Script::Telugu => &["Noto Sans Telugu"],
        Script::Hangul => &["NotoSansKR", "NotoSerifKR", "Noto Sans CJK KR"],
        Script::Hiragana | Script::Katakana => &["TBGothic", "TBMincho", "Noto Sans CJK JP"],
        Script::Han => {
            if locale.starts_with("ja") {
                &["TBGothic", "TBMincho", "Noto Sans CJK JP", "STHeiti", "STBShusong", "Noto Sans CJK SC"]
            } else if is_traditional_chinese(locale) {
                &["STHeitiTC", "STSongTC", "Noto Sans CJK TC", "STHeiti", "STBShusong", "Noto Sans CJK SC"]
            } else {
                &[
                    "STHeiti",
                    "STBShusong",
                    "Noto Sans CJK SC",
                    "TBGothic",
                    "TBMincho",
                    "Noto Sans CJK JP",
                    "STHeitiTC",
                    "STSongTC",
                    "Noto Sans CJK TC",
                ]
            }
        }
        Script::Thai => &["Noto Serif Thai"],
        Script::Armenian => &["Noto Serif Armenian"],
        Script::Georgian => &["Noto Serif Georgian"],
        Script::Khmer => &["Noto Serif Khmer"],
        Script::Myanmar => &["Padauk"],
        Script::Ethiopic => &["Noto Serif Ethiopic"],
        Script::Sinhala => &["Noto Serif Sinhala"],
        Script::Gurmukhi => &["Noto Serif Gurmukhi"],
        Script::Oriya => &["Noto Serif Oriya"],
        _ => &[],
    }
}

fn is_traditional_chinese(locale: &str) -> bool {
    let lower = locale.to_ascii_lowercase();
    lower.contains("hant") || lower.ends_with("-tw") || lower.ends_with("-hk") || lower.ends_with("-mo")
}

/// Folders searched for on-demand interface script fonts.
pub fn default_dirs() -> Vec<PathBuf> {
    if let Some(dirs) = std::env::var_os("VERSO_FONT_DIRS") {
        return std::env::split_paths(&dirs).collect();
    }
    let device = crate::platform::storage::paths();
    let mut dirs = Vec::new();
    if let Some(packs) = &device.font_packs {
        let scripts = packs.join("scripts");
        if scripts.is_dir() {
            dirs.push(scripts);
        }
    }
    for dir in &device.font_dirs {
        if dir.is_dir() && !dirs.contains(dir) {
            dirs.push(dir.clone());
        }
    }
    dirs
}

/// Loads any script fallback fonts needed for `text` that haven't been
/// attempted yet. Pure ASCII returns immediately.
pub fn ensure_for_text(
    text: &str,
    dirs: &[PathBuf],
    attempted: &mut HashSet<Script>,
    loaded: &mut HashSet<PathBuf>,
    fonts: &mut FontSystem,
) {
    if text.is_ascii() || dirs.is_empty() {
        return;
    }
    for ch in text.chars() {
        if ch.is_ascii() {
            continue;
        }
        let script = ch.script();
        if matches!(script, Script::Latin | Script::Common | Script::Inherited | Script::Cyrillic | Script::Greek) {
            continue;
        }
        if !attempted.insert(script) {
            continue;
        }
        load_script(script, dirs, loaded, fonts);
    }
}

fn load_script(script: Script, dirs: &[PathBuf], loaded: &mut HashSet<PathBuf>, fonts: &mut FontSystem) {
    for group in file_groups(script) {
        let mut found = false;
        for file in *group {
            if let Some(path) = find_file(dirs, file) {
                found = true;
                if loaded.insert(path.clone())
                    && let Err(e) = fonts.db_mut().load_font_file(&path)
                {
                    log::warn!("loading script font {}: {e}", path.display());
                }
            }
        }
        if found {
            return;
        }
    }
}

fn find_file(dirs: &[PathBuf], name: &str) -> Option<PathBuf> {
    dirs.iter().map(|d| d.join(name)).find(|p| p.is_file())
}

/// Every script that has a fallback entry (for tests).
#[cfg(test)]
pub fn supported_scripts() -> &'static [(Script, &'static str)] {
    &[
        (Script::Arabic, "العربية"),
        (Script::Hebrew, "עברית"),
        (Script::Bengali, "বাংলা"),
        (Script::Devanagari, "हिन्दी"),
        (Script::Gujarati, "ગુજરાતી"),
        (Script::Kannada, "ಕನ್ನಡ"),
        (Script::Malayalam, "മലയാളം"),
        (Script::Tamil, "தமிழ்"),
        (Script::Telugu, "తెలుగు"),
        (Script::Hangul, "한국어"),
        (Script::Hiragana, "ひらがな"),
        (Script::Katakana, "カタカナ"),
        (Script::Han, "中文"),
        (Script::Thai, "ไทย"),
        (Script::Armenian, "Հայերեն"),
        (Script::Georgian, "ქართული"),
        (Script::Khmer, "ខ្មែរ"),
        (Script::Myanmar, "မြန်မာ"),
        (Script::Ethiopic, "አማርኛ"),
        (Script::Sinhala, "සිංහල"),
        (Script::Gurmukhi, "ਪੰਜਾਬੀ"),
        (Script::Oriya, "ଓଡ଼ିଆ"),
    ]
}

/// Path to a repo-relative font folder when running tests.
#[cfg(test)]
pub fn repo_path(rel: &str) -> PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(rel)
}
