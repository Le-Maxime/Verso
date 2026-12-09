//! On-demand script fallback fonts for the interface.
//!
//! The UI bundles only Inter, Literata and Noto IPA. Other scripts fall back
//! to the Kindle's built-in fonts in `/usr/java/lib/fonts` and, for scripts the
//! Kindle lacks, to the optional `fonts-scripts` pack in `verso/fonts/scripts`.
//! Symbols the bundled fonts lack (✦, ➢) fall back to Amazon's Code2000.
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
        // Symbols (see `is_symbol`): Amazon's Code2000, else the simulator's stand-in.
        Script::Common => &[&["code2000.ttf"], &["NotoSansSymbols2-Regular.ttf"]],
        _ => &[],
    }
}

/// Families for characters of no script (symbols, punctuation): Inter, then
/// the symbol fonts `ensure_for_text` loads when a symbol is shaped.
pub const COMMON_FALLBACK: &[&str] = &["Inter", "Code2000", "Noto Sans Symbols 2"];

/// Arrows, technical and geometric shapes, dingbats and other symbol blocks,
/// and supplemental punctuation: what Inter and Literata mostly lack.
fn is_symbol(ch: char) -> bool {
    matches!(ch, '\u{2190}'..='\u{2BFF}' | '\u{2E00}'..='\u{2E7F}')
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
        Script::Common => &COMMON_FALLBACK[1..],
        _ => &[],
    }
}

/// Chinese written in traditional characters: `zh-Hant`, or Taiwan, Hong Kong
/// or Macau (`zh-TW`, `zh_HK`).
pub fn is_traditional_chinese(locale: &str) -> bool {
    let lower = locale.to_ascii_lowercase().replace('_', "-");
    lower.contains("hant") || lower.ends_with("-tw") || lower.ends_with("-hk") || lower.ends_with("-mo")
}

/// The script a language tag is written in: its script subtag when it has
/// one (`ku-Arab`, `sr-Latn`; `Hans` and `Hant` are `Han`), else the
/// language's usual script. Chinese is `Han`, Japanese `Hiragana` (its kana
/// set it apart from Chinese), Korean `Hangul`. Case, `_` and three-letter
/// codes are accepted. None for an empty or unknown language.
pub fn script_for_language(tag: &str) -> Option<Script> {
    use crate::dictionary::languages::{self as languages, normalize_language};
    let mut subtags = tag.trim().split(['-', '_']);
    let primary = normalize_language(subtags.next()?);
    let subtag = subtags.find(|s| s.len() == 4 && s.chars().all(|c| c.is_ascii_alphabetic()));
    if let Some(subtag) = subtag {
        let lower = subtag.to_ascii_lowercase();
        let named = match lower.as_str() {
            "hans" | "hant" | "hani" => Some(Script::Han),
            "jpan" | "hira" | "kana" => Some(Script::Hiragana),
            "kore" | "hang" => Some(Script::Hangul),
            _ => Script::from_short_name(&format!("{}{}", lower[..1].to_ascii_uppercase(), &lower[1..])),
        };
        if named.is_some() {
            return named;
        }
    }
    // Languages the dictionary table doesn't know, and ones it lumps together.
    let script = match primary.as_str() {
        "" => return None,
        "ja" => Script::Hiragana,
        "zh" | "yue" | "wuu" | "hak" | "nan" | "gan" | "lzh" => Script::Han,
        "ps" | "pus" | "ckb" | "sd" | "snd" | "ug" | "uig" | "ks" | "kas" | "pnb" | "azb" | "prs" | "bal" | "glk"
        | "mzn" | "lrc" | "skr" => Script::Arabic,
        // Kurdish without a subtag is Kurmanji, written in Latin.
        "ku" | "kur" | "kmr" => Script::Latin,
        "lad" => Script::Hebrew,
        "syr" | "aii" | "cld" => Script::Syriac,
        "dv" | "div" => Script::Thaana,
        "sa" | "san" | "mai" | "bho" | "kok" | "new" | "awa" | "mag" | "doi" => Script::Devanagari,
        "as" | "asm" => Script::Bengali,
        "bo" | "bod" | "tib" | "dz" | "dzo" => Script::Tibetan,
        "shn" => Script::Myanmar,
        "ti" | "tir" => Script::Ethiopic,
        code => {
            use languages::Script as L;
            match languages::language_scripts(code).first()? {
                L::Latin => Script::Latin,
                L::Cyrillic => Script::Cyrillic,
                L::Greek => Script::Greek,
                L::Armenian => Script::Armenian,
                L::Georgian => Script::Georgian,
                L::Arabic => Script::Arabic,
                L::Hebrew => Script::Hebrew,
                L::Devanagari => Script::Devanagari,
                L::Bengali => Script::Bengali,
                L::Gurmukhi => Script::Gurmukhi,
                L::Gujarati => Script::Gujarati,
                L::Oriya => Script::Oriya,
                L::Tamil => Script::Tamil,
                L::Telugu => Script::Telugu,
                L::Kannada => Script::Kannada,
                L::Malayalam => Script::Malayalam,
                L::Sinhala => Script::Sinhala,
                L::Thai => Script::Thai,
                L::Lao => Script::Lao,
                L::Khmer => Script::Khmer,
                L::Myanmar => Script::Myanmar,
                L::Ethiopic => Script::Ethiopic,
                L::Cjk => Script::Han,
                L::Hangul => Script::Hangul,
            }
        }
    };
    Some(script)
}

/// Whether `script` is written right-to-left.
pub fn is_rtl_script(script: Script) -> bool {
    matches!(script, Script::Arabic | Script::Hebrew | Script::Syriac | Script::Thaana)
}

/// Folders searched for on-demand interface script fonts.
pub fn default_dirs() -> Vec<PathBuf> {
    if let Some(dirs) = std::env::var_os("VERSO_FONT_DIRS") {
        return std::env::split_paths(&dirs).collect();
    }
    let device = crate::platform::storage::paths();
    let mut dirs = Vec::new();
    if let Some(scripts) = &device.script_fonts
        && scripts.is_dir()
    {
        dirs.push(scripts.clone());
    }
    for dir in &device.font_dirs {
        if dir.is_dir() && !dirs.contains(dir) {
            dirs.push(dir.clone());
        }
    }
    dirs
}

/// Loads any script or symbol fallback fonts needed for `text` that haven't
/// been attempted yet. Pure ASCII returns immediately.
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
        let script = match ch.script() {
            Script::Common if is_symbol(ch) => Script::Common,
            Script::Latin | Script::Common | Script::Inherited | Script::Cyrillic | Script::Greek => continue,
            script => script,
        };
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
        (Script::Common, "✦✧"),
    ]
}

/// Path to a repo-relative font folder when running tests.
#[cfg(test)]
pub fn repo_path(rel: &str) -> PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(rel)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn script_for_language_reads_subtags_aliases_and_the_language_table() {
        for (tag, script) in [
            ("ar", Some(Script::Arabic)),
            ("fa-IR", Some(Script::Arabic)),
            ("per", Some(Script::Arabic)),
            ("ckb", Some(Script::Arabic)),
            ("ku", Some(Script::Latin)),
            ("ku-Arab", Some(Script::Arabic)),
            ("ku_arab_IQ", Some(Script::Arabic)),
            ("sr-Latn", Some(Script::Latin)),
            ("sr", Some(Script::Cyrillic)),
            ("iw", Some(Script::Hebrew)),
            ("YI", Some(Script::Hebrew)),
            ("syr", Some(Script::Syriac)),
            ("dv", Some(Script::Thaana)),
            ("hi-IN", Some(Script::Devanagari)),
            ("sa", Some(Script::Devanagari)),
            ("as", Some(Script::Bengali)),
            ("pa", Some(Script::Gurmukhi)),
            ("or", Some(Script::Oriya)),
            ("si", Some(Script::Sinhala)),
            ("th", Some(Script::Thai)),
            ("lo", Some(Script::Lao)),
            ("km", Some(Script::Khmer)),
            ("my", Some(Script::Myanmar)),
            ("hy", Some(Script::Armenian)),
            ("ka", Some(Script::Georgian)),
            ("am", Some(Script::Ethiopic)),
            ("ti", Some(Script::Ethiopic)),
            ("bo", Some(Script::Tibetan)),
            ("zh-Hant-TW", Some(Script::Han)),
            ("cmn", Some(Script::Han)),
            ("ja", Some(Script::Hiragana)),
            ("ko-KR", Some(Script::Hangul)),
            ("en-US", Some(Script::Latin)),
            ("ru", Some(Script::Cyrillic)),
            ("", None),
            ("x-klingon", None),
        ] {
            assert_eq!(script_for_language(tag), script, "{tag}");
        }
        assert!(
            is_traditional_chinese("zh_TW") && is_traditional_chinese("zh-Hant") && !is_traditional_chinese("zh-CN")
        );
    }
}
