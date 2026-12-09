//! The article layout shared by converters whose sources are lists of
//! senses (Wiktextract, WordNet, CC-CEDICT):
//!
//! ```text
//! noun /ɹʌn/                       part of speech muted, IPA (CC-CEDICT: pinyin, form muted)
//! 1. (intransitive) To move fast.  numbered senses, labels muted
//!     Synonyms: scamper, scurry    muted and indented (WordNet)
//!     He ran home.                 examples muted and indented (full only)
//!     a. A subsense.               lettered, indented
//! Etymology: From Old English …    once per etymology, muted (full only)
//! ```
//!
//! The headword itself isn't repeated: the lookup card shows the index word
//! above each article.

/// Entries stop being added to an article past this many bytes, well under
/// the reader's 1 MiB definition limit.
pub(super) const MAX_ARTICLE: usize = 256 * 1024;

/// One entry (a part of speech) as the article needs it.
pub(super) struct Part {
    pub pos: String,
    pub ipa: Option<String>,
    /// Muted after the IPA, such as CC-CEDICT's `Traditional 髮`.
    pub note: Option<String>,
    pub senses: Vec<Gloss>,
    pub etymology: String,
}
pub(super) struct Gloss {
    /// The glosses of the senses this one is under, outermost first.
    pub parents: Vec<String>,
    /// The gloss with its labels, such as `(intransitive) To move fast.`.
    pub text: String,
    /// The gloss alone, as its subsenses list it among their parents.
    pub plain: String,
    /// Example and its translation.
    pub examples: Vec<(String, Option<String>)>,
    /// Other words for this sense, muted under it.
    pub synonyms: Vec<String>,
}

pub(super) fn escape(text: &str, out: &mut String) {
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\n' | '\r' | '\t' => out.push(' '),
            c => out.push(c),
        }
    }
}
/// A gloss with its leading "(label)" muted.
fn gloss(text: &str, out: &mut String) {
    if text.starts_with('(') {
        let mut depth = 0;
        for (i, c) in text.char_indices() {
            match c {
                '(' => depth += 1,
                ')' => depth -= 1,
                _ => {}
            }
            if depth == 0 {
                out.push_str("<small>");
                escape(&text[..=i], out);
                out.push_str("</small>");
                escape(&text[i + 1..], out);
                return;
            }
        }
    }
    escape(text, out);
}
pub(super) fn pos_name(pos: &str) -> &str {
    match pos {
        "adj" => "adjective",
        "adv" => "adverb",
        "name" => "proper noun",
        "prep" => "preposition",
        "postp" => "postposition",
        "conj" => "conjunction",
        "intj" => "interjection",
        "pron" => "pronoun",
        "num" => "numeral",
        "det" => "determiner",
        "abbrev" => "abbreviation",
        "art" => "article",
        "prep_phrase" => "prepositional phrase",
        other => other,
    }
}
fn letter(n: usize) -> String {
    if n <= 26 { char::from(b'a' + (n - 1) as u8).to_string() } else { n.to_string() }
}
/// What follows a sense's gloss: its synonyms, then its examples.
fn sense_tail(sense: &Gloss, out: &mut String) {
    if !sense.synonyms.is_empty() {
        out.push_str("<blockquote><small>Synonyms: ");
        escape(&sense.synonyms.join(", "), out);
        out.push_str("</small></blockquote>");
    }
    examples(&sense.examples, out);
}
fn examples(examples: &[(String, Option<String>)], out: &mut String) {
    for (text, translation) in examples {
        out.push_str("<blockquote><small><i>");
        escape(text, out);
        out.push_str("</i>");
        if let Some(translation) = translation {
            out.push_str(" — ");
            escape(translation, out);
        }
        out.push_str("</small></blockquote>");
    }
}
pub(super) fn render(parts: &[Part], compact: bool) -> String {
    let mut out = String::new();
    for (i, part) in parts.iter().enumerate() {
        if out.len() > MAX_ARTICLE {
            break;
        }
        if i > 0 {
            out.push_str("<br>");
        }
        out.push_str("<p>");
        if !part.pos.is_empty() {
            out.push_str("<small><i>");
            escape(pos_name(&part.pos), &mut out);
            out.push_str("</i></small>");
        }
        if let Some(ipa) = &part.ipa {
            if !part.pos.is_empty() {
                out.push(' ');
            }
            escape(ipa, &mut out);
        }
        if let Some(note) = &part.note {
            out.push_str(" <small>");
            escape(note, &mut out);
            out.push_str("</small>");
        }
        out.push_str("</p>");
        let (mut number, mut sub) = (0, 0);
        let mut parent: Option<&str> = None;
        for sense in &part.senses {
            let top = sense.parents.first().map(String::as_str);
            if let Some(top) = top
                && parent != Some(top)
            {
                // A subsense whose parent has no entry of its own.
                number += 1;
                sub = 0;
                parent = Some(top);
                out.push_str(&format!("<p><b>{number}.</b> "));
                gloss(top, &mut out);
                out.push_str("</p>");
            }
            if top.is_none() {
                number += 1;
                sub = 0;
                out.push_str(&format!("<p><b>{number}.</b> "));
                gloss(&sense.text, &mut out);
                out.push_str("</p>");
                sense_tail(sense, &mut out);
                // Its subsenses repeat its plain gloss as their first parent.
                parent = Some(&sense.plain);
            } else {
                sub += 1;
                out.push_str(&format!("<blockquote><p><b>{}.</b> ", letter(sub)));
                gloss(&sense.text, &mut out);
                out.push_str("</p>");
                sense_tail(sense, &mut out);
                out.push_str("</blockquote>");
            }
        }
        let last_of_etymology = parts.get(i + 1).is_none_or(|next| next.etymology != part.etymology);
        if !compact && !part.etymology.is_empty() && last_of_etymology {
            out.push_str("<br><p><small>Etymology: ");
            escape(&part.etymology, &mut out);
            out.push_str("</small></p>");
        }
    }
    out
}
