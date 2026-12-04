//! Supported book file formats and extension matching.
//!
//! A zipped FB2 is named `.fb2.zip`, a two-part extension that
//! `Path::extension` reads as `zip`, so formats match on the lowercased file
//! name and [`split_name`] keeps the whole extension when a name is split.

use std::path::Path;

/// A book format Verso can index, inspect, and open.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BookFormat {
    Epub,
    Markdown,
    Pdf,
    /// A ZIP (`.cbz`) or TAR (`.cbt`) archive of page images, opened by MuPDF.
    Comic,
    /// FictionBook: `.fb2`, or zipped as `.fbz` or `.fb2.zip`.
    Fb2,
    /// Plain text (`.txt`).
    Text,
}

/// Extensions and their formats, longest first so `fb2.zip` wins over a bare
/// `zip` (which is never a book).
const EXTENSIONS: [(&str, BookFormat); 10] = [
    ("fb2.zip", BookFormat::Fb2),
    ("markdown", BookFormat::Markdown),
    ("epub", BookFormat::Epub),
    ("md", BookFormat::Markdown),
    ("pdf", BookFormat::Pdf),
    ("cbz", BookFormat::Comic),
    ("cbt", BookFormat::Comic),
    ("fb2", BookFormat::Fb2),
    ("fbz", BookFormat::Fb2),
    ("txt", BookFormat::Text),
];

/// The book extension `name` ends with (in its own spelling, without the
/// dot) and its format. The stem before it must not be empty.
fn matched(name: &str) -> Option<(&str, BookFormat)> {
    EXTENSIONS.iter().find_map(|&(ext, format)| {
        let at = name.len().checked_sub(ext.len() + 1)?;
        let (stem, tail) = (name.get(..at)?, name.get(at..)?);
        (!stem.is_empty() && tail.starts_with('.') && tail[1..].eq_ignore_ascii_case(ext)).then(|| (&tail[1..], format))
    })
}

/// Splits a file name into stem and extension, keeping a book's two-part
/// extension whole: `Book.fb2.zip` gives (`Book`, `fb2.zip`). Other names
/// split like `Path::file_stem` and `Path::extension`.
pub fn split_name(name: &str) -> (&str, Option<&str>) {
    if let Some((ext, _)) = matched(name) {
        return (&name[..name.len() - ext.len() - 1], Some(ext));
    }
    match name.rfind('.') {
        Some(at) if at > 0 => (&name[..at], Some(&name[at + 1..])),
        _ => (name, None),
    }
}

impl BookFormat {
    /// Classifies `path` by its file name's extension (case-insensitive).
    pub fn from_path(path: &Path) -> Option<Self> {
        matched(path.file_name()?.to_str()?).map(|(_, format)| format)
    }

    /// True if `path` has a supported book extension.
    pub fn is_book(path: &Path) -> bool {
        Self::from_path(path).is_some()
    }

    /// Canonical lowercase extension (without leading dot).
    pub fn extension(self) -> &'static str {
        match self {
            Self::Epub => "epub",
            Self::Markdown => "md",
            Self::Pdf => "pdf",
            Self::Comic => "cbz",
            Self::Fb2 => "fb2",
            Self::Text => "txt",
        }
    }

    /// All recognized extensions (lowercase, without leading dot).
    #[cfg_attr(not(test), allow(dead_code))]
    pub const ALL_EXTENSIONS: [&'static str; 10] =
        ["epub", "md", "markdown", "pdf", "cbz", "cbt", "fb2", "fbz", "fb2.zip", "txt"];
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_supported_extensions_case_insensitively() {
        for (path, expected) in [
            ("book.epub", Some(BookFormat::Epub)),
            ("Book.EPUB", Some(BookFormat::Epub)),
            ("notes.md", Some(BookFormat::Markdown)),
            ("README.MD", Some(BookFormat::Markdown)),
            ("essay.markdown", Some(BookFormat::Markdown)),
            ("Essay.MarkDown", Some(BookFormat::Markdown)),
            ("paper.pdf", Some(BookFormat::Pdf)),
            ("Scan.PDF", Some(BookFormat::Pdf)),
            ("saga.cbz", Some(BookFormat::Comic)),
            ("Saga.CBT", Some(BookFormat::Comic)),
            ("tale.fb2", Some(BookFormat::Fb2)),
            ("Tale.FBZ", Some(BookFormat::Fb2)),
            ("tale.fb2.zip", Some(BookFormat::Fb2)),
            ("Tale.Fb2.ZIP", Some(BookFormat::Fb2)),
            ("notes.txt", Some(BookFormat::Text)),
            ("NOTES.TXT", Some(BookFormat::Text)),
            ("archive.zip", None),
            ("fb2.zip", None),
            (".txt", None),
            ("saga.cbr", None),
            ("pdf.epub", Some(BookFormat::Epub)),
            ("no_extension", None),
            ("dir.epub/readme", None),
        ] {
            let path = Path::new(path);
            assert_eq!(BookFormat::from_path(path), expected, "{}", path.display());
            assert_eq!(BookFormat::is_book(path), expected.is_some());
        }
        for (name, split) in [
            ("Book.fb2.zip", ("Book", Some("fb2.zip"))),
            ("Book (2).FB2.Zip", ("Book (2)", Some("FB2.Zip"))),
            ("a.b.epub", ("a.b", Some("epub"))),
            ("archive.zip", ("archive", Some("zip"))),
            ("fb2.zip", ("fb2", Some("zip"))),
            (".hidden", (".hidden", None)),
            ("plain", ("plain", None)),
        ] {
            assert_eq!(split_name(name), split, "{name}");
        }
        assert_eq!(BookFormat::Epub.extension(), "epub");
        assert_eq!(BookFormat::Markdown.extension(), "md");
        assert_eq!(BookFormat::Pdf.extension(), "pdf");
        assert_eq!(BookFormat::Comic.extension(), "cbz");
        assert_eq!(BookFormat::Fb2.extension(), "fb2");
        assert_eq!(BookFormat::Text.extension(), "txt");
        assert_eq!(
            BookFormat::ALL_EXTENSIONS,
            ["epub", "md", "markdown", "pdf", "cbz", "cbt", "fb2", "fbz", "fb2.zip", "txt"]
        );
        let mut listed: Vec<_> = EXTENSIONS.iter().map(|(e, _)| *e).collect();
        listed.sort();
        let mut all = BookFormat::ALL_EXTENSIONS.to_vec();
        all.sort();
        assert_eq!(listed, all);
    }
}
