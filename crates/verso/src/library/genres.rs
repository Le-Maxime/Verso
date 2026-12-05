//! Genres from a book's raw subject tags (`Metadata::subjects`). A pure
//! function, run when the library worker builds groups (`groups.rs`), so
//! changing these rules never needs a re-read.
//!
//! Subjects are messy: calibre tags, store category paths
//! (`Fiction / Fantasy / Epic`, `Fiction - Horror`), BISAC codes
//! (`FIC009030`), Library of Congress headings (`England--Fiction`), FB2 codes
//! (`sf_horror`) and shop or tool labels (`Retail`, `Epub3`). Per subject:
//!
//! 1. BISAC codes go from the text, with brackets they leave empty; nothing
//!    left drops it.
//! 2. Category paths (several may be joined by `, `) give their second level
//!    under `Fiction`, `Juvenile Fiction` or `Young Adult Fiction`, otherwise
//!    their first. ` - ` separates levels as `/` does.
//! 3. Headings with `--` are topics and places, not genres: dropped.
//! 4. FB2 codes map through [`FB2`]; unknown codes are dropped.
//! 5. [`ALIASES`] fold synonyms into one name. A table, not suffix rules:
//!    `Science fiction` must not become `Science`.
//! 6. [`STOP`] drops what isn't a genre (`Fiction`, `General`, `Retail`).
//! 7. The key is the folded text with a plural `s` removed; an all-lowercase
//!    name is title-cased. At most [`MAX_GENRES`] per book.

use super::search::fold;

pub const MAX_GENRES: usize = 8;

/// One genre of a book: the key groups meet on and the spelling to show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Genre {
    pub key: String,
    pub name: String,
}

/// The genres of one subject. Groups keep these per distinct subject, as
/// subjects repeat across a library, and [`merge`] them per book.
pub fn subject(subject: &str) -> Vec<Genre> {
    names(subject)
        .into_iter()
        .map(|name| Genre { key: key(&name), name })
        .filter(|g| !g.key.is_empty() && !STOP.contains(&g.key.as_str()))
        .collect()
}

/// A book's genres from its subjects' ([`subject`]): first come, without
/// repeats, at most [`MAX_GENRES`].
pub fn merge<'a>(per_subject: impl IntoIterator<Item = &'a [Genre]>) -> Vec<Genre> {
    let mut found: Vec<Genre> = Vec::new();
    for genre in per_subject.into_iter().flatten() {
        if found.len() == MAX_GENRES {
            break;
        }
        if !found.iter().any(|g| g.key == genre.key) {
            found.push(genre.clone());
        }
    }
    found
}

/// Rules 1 to 5 for one subject: the names it gives, not yet stoplisted.
fn names(subject: &str) -> Vec<String> {
    let text = without_empty_brackets(without_bisac(subject));
    let text = trim(&text);
    if text.is_empty() || text.contains("--") {
        return Vec::new();
    }
    if let Some(code) = fb2(text) {
        return code.map(str::to_owned).into_iter().collect();
    }
    let paths: Vec<&str> = if text.contains('/') { text.split(", ").collect() } else { vec![text] };
    paths
        .into_iter()
        .filter_map(|path| {
            let levels: Vec<&str> =
                path.split('/').flat_map(|l| l.split(" - ")).map(trim).filter(|l| !l.is_empty()).collect();
            let first = *levels.first()?;
            let fiction = ["fiction", "juvenile fiction", "young adult fiction"].contains(&fold(first).as_str());
            let name = if fiction && levels.len() > 1 { levels[1] } else { first };
            Some(alias(name).map_or_else(|| cased(name), str::to_owned))
        })
        .collect()
}

/// Trims spaces and the separators a removed code leaves.
fn trim(text: &str) -> &str {
    text.trim_matches(|c: char| c.is_whitespace() || "/-,;:".contains(c))
}

/// `text` without the brackets a removed code leaves with no word inside.
/// Others stay whole: `Dune (Imaginary place)`.
fn without_empty_brackets(mut text: String) -> String {
    for (open, close) in [('(', ')'), ('[', ']')] {
        let mut from = 0;
        while let Some(start) = text[from..].find(open).map(|i| from + i) {
            let Some(end) = text[start..].find(close).map(|i| start + i) else { break };
            if text[start..end].contains(char::is_alphanumeric) {
                from = start + 1;
            } else {
                text.replace_range(start..=end, "");
                from = start;
            }
        }
    }
    text
}

/// `text` without BISAC codes: three capitals and six digits, as a word.
fn without_bisac(text: &str) -> String {
    let b = text.as_bytes();
    let word = |i: usize| i < b.len() && b[i].is_ascii_alphanumeric();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < text.len() {
        let code = i + 9 <= b.len()
            && b[i..i + 3].iter().all(u8::is_ascii_uppercase)
            && b[i + 3..i + 9].iter().all(u8::is_ascii_digit)
            && (i == 0 || !word(i - 1))
            && !word(i + 9);
        if code {
            i += 9;
        } else {
            let c = text[i..].chars().next().expect("a char starts here");
            out.push(c);
            i += c.len_utf8();
        }
    }
    out
}

/// `Some(name)` for a known FB2 code, `Some(None)` for an unknown one
/// (lowercase words joined by `_`), `None` for other text.
fn fb2(text: &str) -> Option<Option<&'static str>> {
    if let Some(name) = fb2_name(text) {
        return Some(Some(name));
    }
    let code = text.contains('_') && text.bytes().all(|b| b.is_ascii_lowercase() || b == b'_');
    code.then_some(None)
}

/// The English genre name of an FB2 genre code (`sf_fantasy` → `Fantasy`);
/// `None` for one [`FB2`] doesn't list.
pub fn fb2_name(code: &str) -> Option<&'static str> {
    FB2.iter().find(|(c, _)| *c == code).map(|(_, name)| *name)
}

fn alias(name: &str) -> Option<&'static str> {
    let folded = fold(name).split_whitespace().collect::<Vec<_>>().join(" ");
    ALIASES.iter().find(|(from, _)| *from == folded).map(|(_, to)| *to)
}

/// What groups meet on: folded, spaces collapsed, a plural `s` removed.
fn key(name: &str) -> String {
    let mut key = fold(name).split_whitespace().collect::<Vec<_>>().join(" ");
    if key.len() > 3 && key.ends_with('s') && !["ss", "us", "is"].iter().any(|end| key.ends_with(end)) {
        key.pop();
    }
    key
}

/// An all-lowercase name in title case, small words kept lowercase; any
/// other spelling as written.
fn cased(name: &str) -> String {
    if name.chars().any(char::is_uppercase) {
        return name.to_owned();
    }
    let small = ["a", "an", "and", "as", "at", "by", "for", "in", "of", "on", "or", "the", "to", "&"];
    let mut out = String::with_capacity(name.len());
    for (i, word) in name.split_whitespace().enumerate() {
        if i > 0 {
            out.push(' ');
        }
        let mut chars = word.chars();
        match chars.next() {
            Some(first) if i == 0 || !small.contains(&word) => out.extend(first.to_uppercase().chain(chars)),
            _ => out.push_str(word),
        }
    }
    out
}

/// The FB2 2.1 genre codes and common later ones. Codes not listed are dropped.
const FB2: &[(&str, &str)] = &[
    ("sf", "Science Fiction"),
    ("sf_action", "Science Fiction"),
    ("sf_cyberpunk", "Cyberpunk"),
    ("sf_detective", "Science Fiction"),
    ("sf_epic", "Fantasy"),
    ("sf_fantasy", "Fantasy"),
    ("sf_fantasy_city", "Urban Fantasy"),
    ("sf_heroic", "Fantasy"),
    ("sf_history", "Alternate History"),
    ("sf_horror", "Horror"),
    ("sf_humor", "Humor"),
    ("sf_postapocalyptic", "Post-Apocalyptic"),
    ("sf_social", "Science Fiction"),
    ("sf_space", "Space Opera"),
    ("sf_etc", "Science Fiction"),
    ("detective", "Mystery"),
    ("det_action", "Thriller"),
    ("det_classic", "Mystery"),
    ("det_crime", "Crime"),
    ("det_espionage", "Spy"),
    ("det_hard", "Crime"),
    ("det_history", "Historical Mystery"),
    ("det_irony", "Mystery"),
    ("det_maniac", "Thriller"),
    ("det_police", "Crime"),
    ("det_political", "Thriller"),
    ("thriller", "Thriller"),
    ("prose_classic", "Classics"),
    ("prose_contemporary", "Contemporary Fiction"),
    ("prose_counter", "Counterculture"),
    ("prose_history", "Historical Fiction"),
    ("prose_rus_classic", "Classics"),
    ("prose_su_classics", "Classics"),
    ("love_contemporary", "Romance"),
    ("love_detective", "Romance"),
    ("love_history", "Historical Romance"),
    ("love_sf", "Romance"),
    ("love_short", "Romance"),
    ("adventure", "Adventure"),
    ("adv_animal", "Adventure"),
    ("adv_geo", "Travel"),
    ("adv_history", "Adventure"),
    ("adv_maritime", "Adventure"),
    ("adv_western", "Western"),
    ("child_adv", "Children's"),
    ("child_det", "Children's"),
    ("child_prose", "Children's"),
    ("child_sf", "Children's"),
    ("child_tale", "Fairy Tales"),
    ("child_verse", "Children's"),
    ("children", "Children's"),
    ("antique", "Classics"),
    ("antique_ant", "Classics"),
    ("antique_european", "Classics"),
    ("antique_myths", "Mythology"),
    ("poetry", "Poetry"),
    ("dramaturgy", "Drama"),
    ("humor", "Humor"),
    ("humor_prose", "Humor"),
    ("sci_history", "History"),
    ("sci_philosophy", "Philosophy"),
    ("sci_psychology", "Psychology"),
    ("sci_religion", "Religion"),
    ("sci_politics", "Politics"),
    ("sci_business", "Business"),
    ("sci_popular", "Popular Science"),
    ("nonf_biography", "Biography"),
    ("nonf_publicism", "Essays"),
    ("home_cooking", "Cooking"),
    ("love_erotica", "Erotica"),
    ("adv_indian", "Adventure"),
    ("child_education", "Children's"),
    ("antique_russian", "Classics"),
    ("antique_east", "Classics"),
    ("sci_culture", "Culture"),
    ("sci_juris", "Law"),
    ("sci_linguistic", "Linguistics"),
    ("sci_medicine", "Medicine"),
    ("sci_phys", "Physics"),
    ("sci_math", "Mathematics"),
    ("sci_chem", "Chemistry"),
    ("sci_biology", "Biology"),
    ("sci_tech", "Technology"),
    ("science", "Science"),
    ("comp_www", "Computers"),
    ("comp_programming", "Computers"),
    ("comp_hard", "Computers"),
    ("comp_soft", "Computers"),
    ("comp_db", "Computers"),
    ("comp_osnet", "Computers"),
    ("computers", "Computers"),
    ("ref_encyc", "Reference"),
    ("ref_dict", "Reference"),
    ("ref_ref", "Reference"),
    ("ref_guide", "Reference"),
    ("reference", "Reference"),
    ("nonf_criticism", "Criticism"),
    ("design", "Art & Design"),
    ("religion", "Religion"),
    ("religion_rel", "Religion"),
    ("religion_esoterics", "Esotericism"),
    ("religion_self", "Self-Help"),
    ("humor_anecdote", "Humor"),
    ("humor_verse", "Humor"),
    ("home", "Home"),
    ("home_pets", "Pets"),
    ("home_crafts", "Crafts"),
    ("home_entertain", "Games"),
    ("home_health", "Health"),
    ("home_garden", "Gardening"),
    ("home_diy", "DIY"),
    ("home_sport", "Sports"),
    ("home_sex", "Relationships"),
];

/// Synonyms, by folded text, and the name they become.
const ALIASES: &[(&str, &str)] = &[
    ("horror fiction", "Horror"),
    ("horror tales", "Horror"),
    ("horror stories", "Horror"),
    ("horror tales; american", "Horror"),
    ("horror & ghost stories", "Horror"),
    ("sci-fi", "Science Fiction"),
    ("scifi", "Science Fiction"),
    ("sf", "Science Fiction"),
    ("science-fiction", "Science Fiction"),
    ("fantasy fiction", "Fantasy"),
    ("fantasy & magic", "Fantasy"),
    ("thrillers", "Thriller"),
    ("thrillers & suspense", "Thriller"),
    ("suspense", "Thriller"),
    ("suspense fiction", "Thriller"),
    ("mystery fiction", "Mystery"),
    ("mysteries", "Mystery"),
    ("mystery & detective", "Mystery"),
    ("detective and mystery stories", "Mystery"),
    ("detective fiction", "Mystery"),
    ("crime fiction", "Crime"),
    ("love stories", "Romance"),
    ("romance fiction", "Romance"),
    ("historical", "Historical Fiction"),
    ("literary", "Literary Fiction"),
    ("action & adventure", "Adventure"),
    ("adventure stories", "Adventure"),
    ("adventure fiction", "Adventure"),
    ("humorous", "Humor"),
    ("humorous fiction", "Humor"),
    ("humorous stories", "Humor"),
    ("humour", "Humor"),
    ("dystopian", "Dystopia"),
    ("dystopias", "Dystopia"),
    ("dystopian fiction", "Dystopia"),
    ("biography & autobiography", "Biography"),
    ("biographies", "Biography"),
    ("autobiography", "Biography"),
    ("ya", "Young Adult"),
    ("children's stories", "Children's"),
    ("graphic novels", "Comics"),
    ("comics & graphic novels", "Comics"),
    ("classic literature", "Classics"),
    ("poems", "Poetry"),
    ("war stories", "War"),
    ("war fiction", "War"),
    ("western stories", "Western"),
    ("westerns", "Western"),
];

/// Keys (rule 7, so singular) of what isn't a genre.
const STOP: &[&str] = &[
    "fiction",
    "general",
    "literature",
    "nonfiction",
    "non-fiction",
    "fiction & literature",
    "literature & fiction",
    "fiction and literature",
    "general fiction",
    "adult",
    "adult fiction",
    "retail",
    "personal",
    "epub",
    "epub3",
    "ebook",
    "e-book",
    "book",
    "novel",
    "kindle",
    "calibre",
    "english",
    "unread",
    "read",
    "to read",
    "owned",
    "library",
    "drm-free",
    "bought-and-paid-for",
    "imported",
    "other",
    "misc",
    "miscellaneou",
    "juvenile fiction",
    "general & literary fiction",
    "media tie-in",
    "no data",
    "on-the-nook",
];

#[cfg(test)]
mod tests {
    use super::*;

    fn genres(subjects: &[String]) -> Vec<Genre> {
        let each: Vec<Vec<Genre>> = subjects.iter().map(|s| subject(s)).collect();
        merge(each.iter().map(Vec::as_slice))
    }

    /// Each numbered rule of the module comment is a row or a few.
    #[test]
    fn subjects_become_genres_by_the_rules() {
        let rows: &[(&[&str], &[&str])] = &[
            // 1. BISAC codes go; a bare code leaves nothing.
            (&["FIC009030"], &[]),
            (&["FIC015000 Fiction / Horror"], &["Horror"]),
            (&["Fantasy (FIC009000)"], &["Fantasy"]),
            (&["Fantasy [FIC009000, FIC002000]", "Dune (Imaginary place)"], &["Fantasy", "Dune (Imaginary place)"]),
            // 2. Category paths: the second level under Fiction, else the first.
            (&["Fiction / Fantasy / Epic"], &["Fantasy"]),
            (&["Fiction / Fantasy / Epic, Fiction / Romance / General"], &["Fantasy", "Romance"]),
            (&["Young Adult Fiction / Dystopian"], &["Dystopia"]),
            (&["History / Europe / Great Britain"], &["History"]),
            (&["Fiction - Horror"], &["Horror"]),
            (&["Fiction / General"], &[]),
            // 3. Library of Congress headings are topics.
            (&["England--Fiction", "Dragons -- Juvenile fiction"], &[]),
            // 4. FB2 codes, known or dropped.
            (&["sf_horror", "antique_myths", "det_classic", "sf_unheard_of"], &["Horror", "Mythology", "Mystery"]),
            // 5. Aliases, whole: Science fiction stays itself.
            (&["Horror fiction", "Horror tales", "Horror stories"], &["Horror"]),
            (&["Sci-Fi", "SF"], &["Science Fiction"]),
            (&["Science fiction"], &["Science fiction"]),
            (&["Thrillers", "Love stories"], &["Thriller", "Romance"]),
            // 6. Non-genres.
            (&["Fiction", "General", "Retail", "Epub3", "Ebooks", "bought-and-paid-for"], &[]),
            // 7. Keys meet across case and plural; lowercase is title-cased;
            // at most eight.
            (&["horror", "Horror", "classic", "Classics"], &["Horror", "Classic"]),
            (&["science fiction and fantasy"], &["Science Fiction and Fantasy"]),
            (
                &["a1", "b1", "c1", "d1", "e1", "f1", "g1", "h1", "i1"],
                &["A1", "B1", "C1", "D1", "E1", "F1", "G1", "H1"],
            ),
        ];
        for (subjects, expected) in rows {
            let subjects: Vec<String> = subjects.iter().map(|s| s.to_string()).collect();
            let names: Vec<String> = genres(&subjects).into_iter().map(|g| g.name).collect();
            assert_eq!(names, *expected, "{subjects:?}");
        }
        let key = |s: &str| genres(&[s.to_owned()])[0].key.clone();
        assert_eq!(key("Thriller"), key("THRILLERS"));
        assert_eq!(key("Science Fiction"), key("Science fiction"));
    }
}
