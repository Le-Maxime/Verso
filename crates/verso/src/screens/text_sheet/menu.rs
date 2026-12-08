//! Which fonts the menus list: the tables for the Kindle's own and the
//! Scripts download's fonts.

use super::*;

/// The Kindle's own fonts (`/usr/java/lib/fonts`) the menus list, by the
/// family names crengine reports. An allowlist: newer firmware adds display
/// and novelty fonts ("Ankle Biter", "Salty Dish") nobody reads a book in, and
/// the folder also holds interface, symbol and fallback fonts (Amazon Ember,
/// Helvetica Neue LT … Kindle, Kindle Symbol, Code2000, the bold file of
/// STBShusong registering as its own family), so an unknown one stays out.
pub(super) const KINDLE_FONTS: &[(&str, Listed)] = &[
    ("Amazon Ember Bold", Listed::Always),
    ("Baskerville", Listed::Always),
    ("Bookerly", Listed::Always),
    ("Bookerly Display", Listed::Always),
    ("Futura", Listed::Always),
    ("Futura Medium", Listed::Always),
    ("OpenDyslexic", Listed::Always),
    ("PMN Caecilia LT", Listed::Always),
    ("Palatino", Listed::Always),
    ("Diwan Muna", Listed::Script(Script::Arabic)),
    ("Noto Naskh Arabic", Listed::Script(Script::Arabic)),
    ("Sakkal Kitab", Listed::Script(Script::Arabic)),
    ("Noto Sans Hebrew", Listed::Script(Script::Hebrew)),
    ("Noto Sans Bengali", Listed::Script(Script::Bengali)),
    ("Noto Sans Devanagari", Listed::Script(Script::Devanagari)),
    ("Noto Sans Gujarati", Listed::Script(Script::Gujarati)),
    ("Noto Sans Kannada", Listed::Script(Script::Kannada)),
    ("Noto Sans Malayalam", Listed::Script(Script::Malayalam)),
    ("Noto Sans Tamil", Listed::Script(Script::Tamil)),
    ("Noto Sans Telugu", Listed::Script(Script::Telugu)),
    ("TBGothic", Listed::Script(Script::Hiragana)),
    ("TBMincho", Listed::Script(Script::Hiragana)),
    ("NotoSansKR", Listed::Script(Script::Hangul)),
    ("NotoSerifKR", Listed::Script(Script::Hangul)),
    ("STBShusong", Listed::Simplified),
    ("STHeiti", Listed::Simplified),
    ("STHeitiTC", Listed::Traditional),
    ("STSongTC", Listed::Traditional),
];

/// The Scripts download's fonts (`fonts-scripts`, `DevicePaths::script_fonts`)
/// the menus list. Verso ships the pack, so this names every family in it;
/// an unknown one is a stray file and stays out like an unknown Kindle font.
pub(super) const SCRIPTS_FONTS: &[(&str, Listed)] = &[
    ("Noto Serif Armenian", Listed::Script(Script::Armenian)),
    ("Noto Serif Ethiopic", Listed::Script(Script::Ethiopic)),
    ("Noto Serif Georgian", Listed::Script(Script::Georgian)),
    ("Noto Serif Gurmukhi", Listed::Script(Script::Gurmukhi)),
    ("Noto Serif Khmer", Listed::Script(Script::Khmer)),
    ("Noto Serif Oriya", Listed::Script(Script::Oriya)),
    ("Noto Serif Sinhala", Listed::Script(Script::Sinhala)),
    ("Noto Serif Thai", Listed::Script(Script::Thai)),
    ("Padauk", Listed::Script(Script::Myanmar)),
];

/// The folders whose fonts the menus list only by a table: the Kindle's own
/// and the Scripts download's, where the device has them.
pub(super) fn listing_folders() -> Vec<(&'static Path, &'static [(&'static str, Listed)])> {
    let paths = crate::platform::storage::paths();
    [(paths.system_fonts.as_deref(), KINDLE_FONTS), (paths.script_fonts.as_deref(), SCRIPTS_FONTS)]
        .into_iter()
        .filter_map(|(dir, table)| Some((dir?, table)))
        .collect()
}

/// The fonts a menu lists, sorted by name, one row per family: every font
/// outside the `folders` (bundled, other font packs, the user's own), the
/// fonts in a folder its table lists for a book in `language` (empty: no
/// book), and `current` whatever the rules say, so a chosen font stays visible.
pub(super) fn menu_fonts(
    fonts: &[FontFace],
    folders: &[(&Path, &[(&str, Listed)])],
    language: &str,
    current: &str,
) -> Vec<FontFace> {
    use crate::gfx::{is_traditional_chinese, script_for_language};
    let script = script_for_language(language);
    let chinese = |traditional| script == Some(Script::Han) && is_traditional_chinese(language) == traditional;
    let listed = |table: &[(&str, Listed)], name: &str| {
        table.iter().find(|(n, _)| *n == name).is_some_and(|&(_, listed)| match listed {
            Listed::Always => true,
            Listed::Script(s) => script == Some(s),
            Listed::Simplified => chinese(false),
            Listed::Traditional => chinese(true),
        })
    };
    let mut fonts: Vec<_> = fonts
        .iter()
        .filter(|f| {
            let file = f.file.as_deref();
            match folders.iter().find(|(dir, _)| file.is_some_and(|file| file.starts_with(dir))) {
                Some((_, table)) => f.name == current || listed(table, &f.name),
                None => true,
            }
        })
        .cloned()
        .collect();
    fonts.sort_by(|a, b| a.name.cmp(&b.name));
    fonts.dedup_by(|a, b| a.name == b.name);
    fonts
}
