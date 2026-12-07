//! Checking saved annotations in the open book: `holds`, `place` (a
//! bookmark's opening words), `resolve_pdf`, and reusing a check
//! (`same_checks`, `restyle`), and the records pages paint (`Painted`).
use super::*;

/// Whether checking `a` would give what checking `b` gave: the same records
/// in the same order, as far as `holds` reads them.
pub(super) fn same_checks(a: &[Annotation], b: &[Annotation]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(a, b)| {
            a.kind == b.kind && a.range == b.range && a.quotation == b.quotation && a.fingerprint == b.fingerprint
        })
}
/// The records pages paint (the last full check's), with each record's
/// number among the highlights (`Page::annotations`), counted once per check
/// rather than per painted highlight.
#[derive(Default)]
pub(super) struct Painted {
    records: Vec<Annotation>,
    ordinals: Vec<usize>,
}
impl Painted {
    pub(super) fn new(records: Vec<Annotation>) -> Self {
        let ordinals = records
            .iter()
            .scan(0, |highlights, a| {
                let ordinal = *highlights;
                *highlights += usize::from(a.kind == Kind::Highlight);
                Some(ordinal)
            })
            .collect();
        Self { records, ordinals }
    }
    pub(super) fn records(&self) -> &[Annotation] {
        &self.records
    }
    /// Record `index` when it's a highlight, with its number among them.
    pub(super) fn highlight(&self, index: usize) -> Option<(&Annotation, usize)> {
        let a = self.records.get(index).filter(|a| a.kind == Kind::Highlight)?;
        Some((a, self.ordinals[index]))
    }
}
/// A reused check (`same_checks`) keeps the records the engine holds, and
/// with them the pages painted under `painted`, unless a style or colour
/// changed: then pages paint the new records under `revision`.
pub(super) fn restyle(records: &[Annotation], revision: u64, annotations: &mut Painted, painted: &mut u64) {
    if records.iter().zip(annotations.records()).any(|(a, b)| (a.style, a.color) != (b.style, b.color)) {
        *annotations = Painted::new(records.to_vec());
        *painted = revision;
    }
}
/// Gives a bookmark awaiting its opening words (`Annotation::awaits_opening`)
/// the words at its position in the open book, with the book's
/// `fingerprint`. None, leaving it as it was, when the position isn't in
/// this book.
pub(in crate::document) fn place(d: &mut CreDocument, a: &mut Annotation, fingerprint: &str) -> Option<Opening> {
    let o = d.opening_at(&a.range.start, OPENING_CHARS).ok()?;
    a.range = o.range.clone();
    a.quotation = o.text.clone();
    a.fingerprint = fingerprint.to_owned();
    Some(o)
}
/// Resolves saved annotations in a PDF, all at once. A page bookmark holds
/// while its page is in the book, in any view or crop (positions name PDF
/// pages), with or without text; PDFs have no highlights yet. A bulk-imported
/// bookmark, and every bookmark of an import preview, takes its page's
/// opening words, as in books.
pub(super) fn resolve_pdf(
    d: &mut PdfDocument,
    records: &mut [Annotation],
    fingerprint: &str,
    preview: bool,
) -> (Vec<Resolved>, Vec<(usize, Opening)>) {
    let mut openings = vec![];
    let mut entries: Vec<_> = records
        .iter_mut()
        .enumerate()
        .map(|(index, a)| {
            let page = (a.kind == Kind::Bookmark).then(|| d.locate(&a.range.start).map(|(page, _)| page)).flatten();
            if let Some(page) = page
                && (preview || a.awaits_opening())
                && let Ok(o) = d.page_opening(page, OPENING_CHARS)
            {
                if !preview {
                    *a = a.placed(o.clone(), fingerprint);
                }
                openings.push((index, o));
            }
            Resolved { index, page, last: page.unwrap_or(0) }
        })
        .collect();
    entries.sort_by_key(|e| e.page.unwrap_or(usize::MAX));
    (entries, openings)
}
/// Whether a saved annotation still holds in the open book. A page bookmark
/// without text has nothing to compare, so it also needs the book's content
/// `fingerprint` to match the one it was saved with.
pub(in crate::document) fn holds(d: &mut CreDocument, a: &Annotation, fingerprint: &str) -> bool {
    match a.kind {
        Kind::Highlight => d.annotation_check(&a.range, &a.quotation).unwrap_or(false),
        Kind::Bookmark => {
            d.bookmark_check(&a.range, &a.quotation).unwrap_or(false)
                && (!a.quotation.is_empty() || a.fingerprint == fingerprint)
        }
    }
}
