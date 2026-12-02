//! GCIDE, the GNU Collaborative International Dictionary of English
//! (Webster's 1913 with additions), into articles and `.syn` forms.
//!
//! The source files `CIDE.A`…`CIDE.Z` are SGML-like. Entries are `<p>`
//! paragraphs: one with `<ent>` headwords starts an entry, and the paragraphs
//! after it (senses, quotations, notes, collocations) continue it. Special
//! characters are entities written `<name/` (no `>`) and a few `\'xx`
//! escapes; Greek in etymologies is transliterated (`<grk>`) and becomes
//! Greek again.
//!
//! Each paragraph becomes a block, a quotation a muted, indented one with
//! its author. The headword lines (`<hw>`, `<mhw>`) and source notes
//! (`[1913 Webster]`) are dropped; pronunciations keep Webster's respelling
//! with ´ for the heavy accent; parts of speech and examples are italic;
//! etymologies, notes, synonyms and field labels are muted. Entries of one
//! word follow each other in the source's order. Inflections (`<conjf>`,
//! `<plw>`), derived words (`<wf>`) and other spellings (`<asp>`) become
//! `.syn` forms of the entry.
use super::{Dictionary, article::MAX_ARTICLE, usable_word};
use anyhow::{Context, Result, ensure};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};
use unicode_normalization::UnicodeNormalization;
use verso_wordforms::fold;

/// Reads `CIDE.*` in `dir` (the unpacked release), in name order.
pub fn read(dir: &Path) -> Result<Dictionary> {
    let mut files: Vec<_> = fs::read_dir(dir)
        .with_context(|| format!("reading {}", dir.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("CIDE.")))
        .collect();
    files.sort();
    ensure!(!files.is_empty(), "no CIDE.* files in {}: pass the unpacked GCIDE folder", dir.display());
    let mut collector = Collector::default();
    for path in files {
        let bytes = fs::read(&path).with_context(|| format!("reading {}", path.display()))?;
        collector.add(&String::from_utf8_lossy(&bytes));
    }
    Ok(collector.finish())
}

/// More headwords than this in one paragraph make it a list of words
/// (see [`Collector::word_list`]); ordinary entries have a few spellings.
const LIST_WORDS: usize = 8;

#[derive(Default)]
pub struct Collector {
    articles: BTreeMap<String, String>,
    synonyms: BTreeSet<(String, String)>,
    entry: Option<Entry>,
}
struct Entry {
    words: Vec<String>,
    html: String,
    forms: Vec<String>,
}

impl Collector {
    /// Adds one source file's text. Entries never continue into the next.
    pub fn add(&mut self, text: &str) {
        let text = strip_comments(text);
        let mut rest = text.as_str();
        while let Some(start) = rest.find("<p>") {
            let body = &rest[start + 3..];
            let end = body.find("</p>").unwrap_or(body.len());
            self.paragraph(&body[..end]);
            rest = &body[(end + 4).min(body.len())..];
        }
        self.end_entry();
    }
    pub fn finish(mut self) -> Dictionary {
        self.end_entry();
        let synonyms = self.synonyms.into_iter().filter(|(_, word)| self.articles.contains_key(word)).collect();
        Dictionary { articles: self.articles.into_iter().collect(), synonyms }
    }
    fn end_entry(&mut self) {
        let Some(entry) = self.entry.take() else { return };
        if entry.html.is_empty() {
            return;
        }
        for word in &entry.words {
            let article = self.articles.entry(word.clone()).or_default();
            if article.len() > MAX_ARTICLE {
                continue;
            }
            if !article.is_empty() {
                article.push_str("<br>");
            }
            article.push_str(&entry.html);
            let folded = fold(word);
            for form in &entry.forms {
                if usable_word(form) && fold(form) != folded && (word.contains(' ') || !form.contains(' ')) {
                    self.synonyms.insert((form.clone(), word.clone()));
                }
            }
        }
    }
    fn paragraph(&mut self, raw: &str) {
        let mut words = Vec::new();
        let mut rest = raw;
        while let Some(start) = rest.find("<ent>") {
            let body = &rest[start + 5..];
            let end = body.find("</ent>").unwrap_or(body.len());
            let word = plain(&body[..end], Mode::Head);
            if usable_word(&word) && !words.contains(&word) {
                words.push(word);
            }
            rest = &body[end..];
        }
        if words.len() > LIST_WORDS {
            self.end_entry();
            self.word_list(raw, &words);
            return;
        }
        if !words.is_empty() {
            self.end_entry();
            self.entry = Some(Entry { words, html: String::new(), forms: Vec::new() });
        }
        let Some(entry) = &mut self.entry else { return };
        let raw = strip_sources(raw);
        let mut out = Out { html: true, ..Out::default() };
        render(&raw, Mode::Text, &mut out);
        let body = tidy(&out.text);
        // What was between the dropped headword and its part of speech.
        let body = body.trim_start_matches([',', '.', ';', ' ']);
        if body.is_empty() {
            return;
        }
        if raw.trim_start().starts_with("<q>") {
            entry.html += &format!("<blockquote><small>{body}</small></blockquote>");
        } else {
            entry.html += &format!("<p>{body}</p>");
        }
        entry.forms.extend(out.forms);
    }
}

impl Collector {
    /// A paragraph that lists many words, each `<hw>` with its own short
    /// definition (`Unabashed` … under `Un-`): each word gets its line,
    /// not the whole list.
    fn word_list(&mut self, raw: &str, words: &[String]) {
        let raw = strip_sources(raw);
        let starts: Vec<usize> = raw.match_indices("<hw>").map(|(i, _)| i).collect();
        for (n, &start) in starts.iter().enumerate() {
            let segment = &raw[start..starts.get(n + 1).copied().unwrap_or(raw.len())];
            let (head, _) = element(&segment[4..], "hw");
            let head = plain(head, Mode::Head);
            let Some(word) = words.iter().find(|w| **w == head || fold(w) == fold(&head)) else { continue };
            let mut out = Out { html: true, ..Out::default() };
            render(segment, Mode::Text, &mut out);
            let body = tidy(&out.text);
            if !body.is_empty() {
                let html = format!("<p>{}</p>", body.trim_start_matches([',', '.', ';', ' ']));
                self.entry = Some(Entry { words: vec![word.clone()], html, forms: out.forms });
                self.end_entry();
            }
        }
    }
}

/// Drops `<-- … -->` comments (GCIDE's, without the `!`).
fn strip_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("<--") {
        out.push_str(&rest[..start]);
        rest = rest[start..].find("-->").map_or("", |end| &rest[start + end + 3..]);
    }
    out.push_str(rest);
    out
}
/// Drops source notes such as `[<source>1913 Webster</source>]`.
fn strip_sources(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('[') {
        out.push_str(&rest[..open]);
        let mut after = rest[open + 1..].trim_start();
        let mut sources = 0;
        while let Some(body) = after.strip_prefix("<source>") {
            let Some(end) = body.find("</source>") else { break };
            after = body[end + 9..].trim_start();
            sources += 1;
        }
        match after.strip_prefix(']') {
            Some(tail) if sources > 0 => rest = tail,
            _ => {
                out.push('[');
                rest = &rest[open + 1..];
            }
        }
    }
    out.push_str(rest);
    out
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    /// Running text.
    Text,
    /// A pronunciation: `"` is the heavy accent, `*` a syllable break.
    Pronunciation,
    /// A headword or form: accents and syllable breaks are dropped.
    Head,
}
#[derive(Default)]
struct Out {
    /// HTML, or plain text when `html` is false.
    text: String,
    html: bool,
    forms: Vec<String>,
}
impl Out {
    fn push_text(&mut self, s: &str) {
        if self.html {
            super::article::escape(s, &mut self.text);
        } else {
            self.text.push_str(s);
        }
    }
    fn push_markup(&mut self, s: &str) {
        if self.html {
            self.text.push_str(s);
        }
    }
}

/// `<name/` at the start of `s`: the name and the length, with a `>`
/// that sometimes follows.
fn entity_at(s: &str) -> Option<(&str, usize)> {
    let body = s.strip_prefix('<')?;
    let len = body.bytes().take_while(|b| b.is_ascii_alphanumeric() || *b == b'?').count();
    if len == 0 || len > 24 || body.as_bytes().get(len) != Some(&b'/') {
        return None;
    }
    let total = 1 + len + 1 + usize::from(body.as_bytes().get(len + 1) == Some(&b'>'));
    Some((&body[..len], total))
}
/// `<name …>` or `</name>` at the start of `s`: whether it closes, the
/// lowercase name and the length.
fn tag_at(s: &str) -> Option<(bool, String, usize)> {
    let body = s.strip_prefix('<')?;
    let (closing, body) = match body.strip_prefix('/') {
        Some(b) => (true, b),
        None => (false, body),
    };
    let len = body.bytes().take_while(|b| b.is_ascii_alphanumeric()).count();
    if len == 0 {
        return None;
    }
    let end = body[len..].bytes().take(256).position(|b| b == b'>' || b == b'<')?;
    if body.as_bytes()[len + end] != b'>' || (end > 0 && !body.as_bytes()[len].is_ascii_whitespace()) {
        return None;
    }
    Some((closing, body[..len].to_ascii_lowercase(), 1 + usize::from(closing) + len + end + 1))
}

/// Elements dropped with their content.
fn dropped(name: &str) -> bool {
    matches!(name, "ent" | "hw" | "mhw" | "source" | "table" | "pre" | "figure" | "img" | "caption")
}
/// HTML around an element's content.
fn markup(name: &str) -> (&'static str, &'static str) {
    match name {
        "pos" | "it" | "i" | "ex" | "xex" | "qex" | "q" | "ets" | "spn" | "gen" | "fam" | "altname" | "contr"
        | "er" | "cref" | "booki" | "xlati" | "uex" => ("<i>", "</i>"),
        // `col` holds a `<b>` of its own.
        "b" | "bold" | "sn" | "sd" | "universbold" => ("<b>", "</b>"),
        "ety" | "note" | "syn" | "usage" | "mark" | "fld" | "vmorph" | "plu" | "altsp" | "ant" => {
            ("<small>", "</small>")
        }
        "sup" | "sups" => ("<sup>", "</sup>"),
        "sub" | "subs" => ("<sub>", "</sub>"),
        "rj" => ("— ", ""),
        _ => ("", ""),
    }
}
/// The content of `<name>…</name>` from just after the opening tag, and
/// the length up to and including the closing tag.
fn element<'a>(s: &'a str, name: &str) -> (&'a str, usize) {
    let close = format!("</{name}>");
    match s.find(&close) {
        Some(end) => (&s[..end], end + close.len()),
        None => (s, s.len()),
    }
}
fn plain(s: &str, mode: Mode) -> String {
    let mut out = Out::default();
    render(s, mode, &mut out);
    out.text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn render(s: &str, mode: Mode, out: &mut Out) {
    // Open elements: name and the HTML that closes them.
    let mut stack: Vec<(String, &'static str)> = Vec::new();
    let mut i = 0;
    while i < s.len() {
        let rest = &s[i..];
        if rest.starts_with('<') {
            if let Some((name, len)) = entity_at(rest) {
                i += len;
                if name == "br" {
                    out.push_markup("<br>");
                } else {
                    out.push_text(&entity(name));
                }
                continue;
            }
            if let Some((closing, name, len)) = tag_at(rest) {
                i += len;
                if closing {
                    if let Some(at) = stack.iter().rposition(|(n, _)| *n == name) {
                        for (_, close) in stack.drain(at..).rev() {
                            out.push_markup(close);
                        }
                    }
                    continue;
                }
                let (inner, used) = element(&s[i..], &name);
                match name.as_str() {
                    n if dropped(n) => i += used,
                    "pr" => {
                        i += used;
                        let text = plain(inner, Mode::Pronunciation);
                        if text.chars().any(|c| c.is_alphabetic()) {
                            out.push_text(&text);
                        } else {
                            // An unknown one, `(?)`: no gap before its comma.
                            let kept = out.text.trim_end().len();
                            out.text.truncate(kept);
                        }
                    }
                    "grk" => {
                        i += used;
                        out.push_text(&greek(&plain(inner, Mode::Text)));
                    }
                    "wf" | "conjf" | "plw" | "asp" => {
                        i += used;
                        let form = plain(inner, Mode::Head);
                        out.push_markup(if name == "asp" { "<i>" } else { "<b>" });
                        out.push_text(&form);
                        out.push_markup(if name == "asp" { "</i>" } else { "</b>" });
                        out.forms.push(form);
                    }
                    _ => {
                        if name == "sn" && out.html && !out.text.trim_end().is_empty() && !out.text.ends_with("<br>") {
                            out.push_markup("<br>");
                        }
                        let (open, close) = markup(&name);
                        out.push_markup(open);
                        // Malformed input can't grow this without bound.
                        if stack.len() < 64 {
                            stack.push((name, close));
                        }
                    }
                }
                continue;
            }
        }
        if let Some(hex) = rest.strip_prefix("\\'")
            && let Some(code) = hex.get(..2).and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push_text(escape_code(code));
            i += 4;
            continue;
        }
        let c = rest.chars().next().unwrap_or(' ');
        i += c.len_utf8();
        match (mode, c) {
            (Mode::Head, '*' | '"' | '`') => {}
            (Mode::Pronunciation, '"') => out.push_text("´"),
            (Mode::Pronunciation, '*') => out.push_text("-"),
            (Mode::Text, '-') if rest.starts_with("--") => {
                out.push_text("—");
                i += 1;
            }
            (_, '\n' | '\r' | '\t') => out.push_text(" "),
            _ => {
                let mut buf = [0; 4];
                out.push_text(c.encode_utf8(&mut buf));
            }
        }
    }
    for (_, close) in stack.into_iter().rev() {
        out.push_markup(close);
    }
}

/// Collapses whitespace and line breaks, and trims both.
fn tidy(html: &str) -> String {
    let collapsed = html.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out = String::with_capacity(collapsed.len());
    let mut rest = collapsed.as_str();
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix("<br>") {
            let after = after.trim_start();
            // Only between content, and never two in a row.
            if !out.trim_end().is_empty() && !after.is_empty() && !after.starts_with("<br>") {
                let trimmed = out.trim_end().len();
                out.truncate(trimmed);
                out.push_str("<br>");
            }
            rest = after;
            continue;
        }
        let c = rest.chars().next().unwrap_or(' ');
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    out.trim().to_owned()
}

/// The old MICRA font escapes still in the text.
fn escape_code(code: u8) -> &'static str {
    match code {
        0x94 => "ö",
        0xd8 => "‖",
        0xfa => "·",
        0xb7 => "′",
        0xb6 => "″",
        _ => "",
    }
}

/// A GCIDE entity as text. Names are a letter and a mark (`ecr`, e with
/// a breve) or the table in GCIDE's `webfont.txt`; unknown ones are dropped.
fn entity(name: &str) -> String {
    let fixed = match name {
        "?" => "?",
        "hand" => "☞",
        "ldquo" => "“",
        "rdquo" => "”",
        "lsquo" => "‘",
        "rsquo" => "’",
        "ae" => "æ",
        "AE" => "Æ",
        "oe" => "œ",
        "OE" => "Œ",
        "aemac" => "ǣ",
        "oemac" => "œ̄",
        "oomac" => "o͞o",
        "oocr" => "o͝o",
        "add" => "a̤",
        "udd" => "ṳ",
        "nsm" => "ṉ",
        "th" => "th",
        "edh" => "ð",
        "EDH" => "Ð",
        "thorn" => "þ",
        "yogh" => "ȝ",
        "schwa" => "ə",
        "root" => "√",
        "cuberoot" => "∛",
        "deg" => "°",
        "prime" => "′",
        "bprime" | "sec" | "Prime" => "″",
        "cre" | "breve" => "˘",
        "sect" => "§",
        "para" => "¶",
        "par" => "‖",
        "pound" => "£",
        "dagger" => "†",
        "Dagger" | "ddag" => "‡",
        "flat" => "♭",
        "sharp" => "♯",
        "natural" => "♮",
        "segno" => "𝄋",
        "divide" => "÷",
        "times" => "×",
        "middot" => "•",
        "rarr" => "→",
        "nabla" => "∇",
        "mdash" => "—",
        "nbsp" => " ",
        "asterism" => "⁂",
        "iques" => "¿",
        "lt" => "<",
        "gt" => ">",
        "and" => "and",
        "or" => "or",
        "filig" => "fi",
        "fllig" => "fl",
        "ffllig" => "ffl",
        "asper" => "ʽ",
        "Crev" => "Ɔ",
        "sigmat" => "ς",
        "digamma" => "ϝ",
        "Sun" => "☉",
        "Mercury" => "☿",
        "Jupiter" => "♃",
        "Male" => "♂",
        "Aries" => "♈",
        "Taurus" => "♉",
        "Cancer" => "♋",
        "Leo" => "♌",
        "Virgo" => "♍",
        "Libra" => "♎",
        "Scorpio" => "♏",
        "Sagittarius" => "♐",
        "Capricorn" => "♑",
        "Aquarius" => "♒",
        "Pisces" => "♓",
        "frac12" => "½",
        "frac13" => "⅓",
        "frac23" => "⅔",
        "frac14" => "¼",
        "frac34" => "¾",
        "frac16" => "⅙",
        "frac18" => "⅛",
        _ => "",
    };
    if !fixed.is_empty() {
        return fixed.to_owned();
    }
    if let Some(letter) = greek_letter(name) {
        return letter.to_string();
    }
    if let Some(digits) = name.strip_prefix("frac") {
        // `frac58` is 5/8, `frac1x100` 1/100.
        let (top, bottom) = match digits.split_once('x') {
            Some(parts) => parts,
            None if digits.len() == 2 => digits.split_at(1),
            None => ("", ""),
        };
        let number = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
        if number(top) && number(bottom) {
            return format!("{top}/{bottom}");
        }
    }
    // A letter and its mark.
    let mut chars = name.chars();
    let Some(base) = chars.next().filter(char::is_ascii_alphabetic) else { return String::new() };
    let mark = match chars.as_str() {
        "acute" => "\u{301}",
        "grave" => "\u{300}",
        "cir" => "\u{302}",
        "til" => "\u{303}",
        "mac" | "sl" => "\u{304}",
        "cr" => "\u{306}",
        "dot" => "\u{307}",
        "um" => "\u{308}",
        "ring" => "\u{30a}",
        "car" => "\u{30c}",
        "sdot" => "\u{323}",
        "ced" => "\u{327}",
        // Italic vowels in pronunciations: the vowel alone.
        "it" => "",
        _ => {
            log::debug!("unknown GCIDE entity <{name}/");
            return String::new();
        }
    };
    format!("{base}{mark}").nfc().collect()
}

/// `alpha`, `ALPHA` and the rest.
fn greek_letter(name: &str) -> Option<char> {
    const NAMES: [&str; 24] = [
        "alpha", "beta", "gamma", "delta", "epsilon", "zeta", "eta", "theta", "iota", "kappa", "lambda", "mu", "nu",
        "xi", "omicron", "pi", "rho", "sigma", "tau", "upsilon", "phi", "chi", "psi", "omega",
    ];
    let lower = name.to_ascii_lowercase();
    let index = NAMES.iter().position(|n| *n == lower)?;
    // Capital sigma has no final form, so the capitals have no gap.
    let small = char::from_u32(0x3b1 + index as u32 + u32::from(index >= 17))?;
    if name == lower {
        Some(small)
    } else if name.bytes().all(|b| b.is_ascii_uppercase()) {
        char::from_u32(0x391 + index as u32 + u32::from(index >= 17))
    } else {
        None
    }
}

/// GCIDE's Greek transliteration (`webfont.txt`, "Greek transliteration") as
/// Greek: `'` and `"` before a letter are breathings, `` ` ``, `~` and `^`
/// after it accents, `:` a diaeresis and `,` an iota subscript.
fn greek(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len() * 2);
    let mut breathing = None;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        if matches!(c, '\'' | '"') && next.is_some_and(|n| n.is_ascii_alphabetic()) {
            breathing = Some(if c == '\'' { '\u{313}' } else { '\u{314}' });
            i += 1;
            continue;
        }
        if !c.is_ascii_alphabetic() {
            out.push(c);
            i += 1;
            continue;
        }
        let upper = c.is_ascii_uppercase();
        let lower = c.to_ascii_lowercase();
        let pair = next.map(|n| n.to_ascii_lowercase());
        let (small, used) = match (lower, pair) {
            ('c', Some('h')) => ('χ', 2),
            ('p', Some('s')) => ('ψ', 2),
            ('s', _) if !chars.get(i + 1).is_some_and(|n| n.is_ascii_alphabetic()) && !upper => ('ς', 1),
            _ => (
                match lower {
                    'a' => 'α',
                    'b' => 'β',
                    'g' => 'γ',
                    'd' => 'δ',
                    'e' => 'ε',
                    'z' => 'ζ',
                    'h' => 'η',
                    'q' => 'θ',
                    'i' => 'ι',
                    'k' => 'κ',
                    'l' => 'λ',
                    'm' => 'μ',
                    'n' => 'ν',
                    'x' => 'ξ',
                    'o' => 'ο',
                    'p' => 'π',
                    'r' => 'ρ',
                    's' => 'σ',
                    't' => 'τ',
                    'y' | 'u' => 'υ',
                    'f' => 'φ',
                    'w' => 'ω',
                    // c, j and v aren't in the scheme: keep them.
                    other => other,
                },
                1,
            ),
        };
        if upper {
            out.extend(small.to_uppercase());
        } else {
            out.push(small);
        }
        i += used;
        out.extend(breathing.take());
        while let Some(&m) = chars.get(i) {
            let mark = match m {
                ':' => '\u{308}',
                '`' => '\u{301}',
                '~' => '\u{300}',
                '^' => '\u{342}',
                // A comma inside a word, or ending the text, after α, η or ω.
                ',' if matches!(small, 'α' | 'η' | 'ω') && chars.get(i + 1).is_none_or(|n| !n.is_whitespace()) => {
                    '\u{345}'
                }
                _ => break,
            };
            out.push(mark);
            i += 1;
        }
    }
    out.nfc().collect()
}
