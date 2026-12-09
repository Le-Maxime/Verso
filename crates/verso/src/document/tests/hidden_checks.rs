//! Marked non-linear hidden text ranges across EPUB, FB2, Markdown and PDF.

use super::*;

/// Builds a small EPUB exercising every non-linear rule and exclusion:
/// - main text with an inline `<span style="-cr-hint: non-linear">` (must not count)
///   and a block inside a table with `-cr-hint: non-linear` (must not count);
/// - two adjacent `<aside epub:type="footnote">` elements (merge into one range);
/// - a `<section epub:type="footnotes">` containing a nested `<aside epub:type="footnote">`
///   (outermost only, one range);
/// - a `linear="no"` spine item (`DocFragment[NonLinear]`) holding several
///   pages of footnote asides in groups under headings.
///
/// Returns the length of the `linear="no"` item's text.
fn write_hidden_epub(path: &std::path::Path) -> u64 {
    use std::io::Write;
    let mut out = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    out.start_file("mimetype", opts).unwrap();
    out.write_all(b"application/epub+zip").unwrap();
    out.start_file("META-INF/container.xml", opts).unwrap();
    out.write_all(
        br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="book.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#,
    )
    .unwrap();
    out.start_file("book.opf", opts).unwrap();
    out.write_all(
        br#"<?xml version="1.0"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="id">
<metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
  <dc:identifier id="id">verso-hidden</dc:identifier>
  <dc:title>Hidden ranges</dc:title>
  <dc:language>en</dc:language>
</metadata>
<manifest>
  <item id="ch1" href="ch1.xhtml" media-type="application/xhtml+xml"/>
  <item id="nl" href="nl.xhtml" media-type="application/xhtml+xml"/>
</manifest>
<spine>
  <itemref idref="ch1"/>
  <itemref idref="nl" linear="no"/>
</spine>
</package>"#,
    )
    .unwrap();

    let head = r#"<?xml version="1.0" encoding="utf-8"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>Hidden</title></head><body>"#;
    out.start_file("ch1.xhtml", opts).unwrap();
    out.write_all(head.as_bytes()).unwrap();
    out.write_all(
        br#"<p>Main opening <span style="-cr-hint: non-linear">inline hint</span> text.</p>
<table><tr><td><p style="-cr-hint: non-linear">Inside table.</p></td></tr></table>
<aside epub:type="footnote"><p>First aside note.</p></aside>
<aside epub:type="footnote"><p>Second aside note.</p></aside>
<p>Between notes.</p>
<section epub:type="footnotes"><p>Section lead.</p><aside epub:type="footnote"><p>Nested aside.</p></aside></section>
<p>After section.</p>
</body></html>"#,
    )
    .unwrap();

    out.start_file("nl.xhtml", opts).unwrap();
    out.write_all(head.as_bytes()).unwrap();
    let (notes, notes_len) = grouped_notes();
    out.write_all(notes.as_bytes()).unwrap();
    out.write_all(b"</body></html>").unwrap();
    out.finish().unwrap();
    notes_len
}

/// Footnote asides in groups under headings, as in a notes file at the end of
/// a book: the long groups take pages, the last one only one aside. Returns
/// the markup and the length of its text.
fn grouped_notes() -> (String, u64) {
    let mut html = String::new();
    let mut len = 0;
    let mut add = |open: &str, text: &str, close: &str| {
        html += &format!("{open}{text}{close}");
        len += text.len() as u64;
    };
    add("<p>", "Non-linear spine item text.", "</p>");
    for (group, notes) in [("First", 40), ("Second", 40), ("Last", 1)] {
        add("<h5>", &format!("{group} group"), "</h5>");
        for n in 0..notes {
            let text = format!("{group} group note {n}, long enough to fill a line or two of the page.");
            add(r#"<aside epub:type="footnote"><p>"#, &text, "</p></aside>");
        }
    }
    (html, len)
}

/// Checks hidden text ranges and `hasNonLinearFlows` for EPUB3 (`linear="no"`,
/// `section[epub:type="footnotes"]`, `aside[epub:type="footnote"]`, inline and
/// table exclusions, nested/adjacent merging), FB2 notes body, Markdown
/// footnotes, a plain EPUB with no notes, and PDF.
pub(super) fn hidden_ranges_checks(engine: &CreEngine, layout: &Layout) {
    let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");

    // 1. Custom EPUB exercising all EPUB3 rules, exclusions, and merging.
    let dir = tempfile::tempdir().unwrap();
    let epub_path = dir.path().join("hidden.epub");
    let notes_len = write_hidden_epub(&epub_path);
    let mut doc = engine.open(&epub_path, layout, None).unwrap();
    assert!(doc.has_non_linear_flows(), "EPUB with non-linear items must set hasNonLinearFlows");
    let (_, length) = doc.text_offsets(&[]).unwrap();
    let ranges = doc.hidden_ranges();
    assert_eq!(ranges.len(), 3, "adjacent asides, nested section, and linear=no spine item: {ranges:?}");
    let hidden_chars: u64 = ranges.iter().map(|&(s, e)| e - s).sum();
    let expected_hidden = "First aside note.".len()
        + "Second aside note.".len()
        + "Section lead.".len()
        + "Nested aside.".len()
        + notes_len as usize;
    let expected_main = "Main opening inline hint text.".len()
        + "Inside table.".len()
        + "Between notes.".len()
        + "After section.".len();
    assert_eq!(
        ranges[0].1 - ranges[0].0,
        ("First aside note.".len() + "Second aside note.".len()) as u64,
        "adjacent asides merge into one range: {ranges:?}"
    );
    assert_eq!(
        ranges[1].1 - ranges[1].0,
        ("Section lead.".len() + "Nested aside.".len()) as u64,
        "nested aside inside footnotes section stays one range: {ranges:?}"
    );
    assert_eq!(ranges[2].1 - ranges[2].0, notes_len, "linear=no spine item is one range: {ranges:?}");
    assert_eq!(hidden_chars, expected_hidden as u64);
    assert_eq!(length - hidden_chars, expected_main as u64, "inline hint and table block stay in main text");
    assert_eq!(ranges[2].1, length, "linear=no spine item reaches book end");
    let crate::document::PageList { starts, flows } = doc.page_list();
    assert_eq!(starts.len(), doc.page_count(), "one start per page: {starts:?}");
    assert!(starts[0] == 0 && starts.is_sorted(), "pages start in order: {starts:?}");
    assert_eq!(flows.len(), doc.page_count(), "one flow per page: {flows:?}");
    assert!(flows[0] == 0 && flows[flows.len() - 1] > 0, "the linear=no item ends the book: {flows:?}");
    // Its asides and headings stay in its one flow: a heading between asides
    // must not drop back to the main flow (crengine read plain non-linear as
    // combining, so asides closed the item's flow at each heading).
    let item = flows.iter().position(|&f| f > 0).unwrap();
    assert!(flows[item..].iter().all(|&f| f == flows[item]), "the linear=no item is one flow: {flows:?}");
    drop(doc);

    // 2. FB2 notes body (`body[NonLinear]` rule).
    let mut fb2 = engine.open(&fixtures.join("tale.fb2"), layout, None).unwrap();
    assert!(fb2.has_non_linear_flows(), "tale.fb2 notes body must set hasNonLinearFlows");
    let (_, fb2_len) = fb2.text_offsets(&[]).unwrap();
    let fb2_ranges = fb2.hidden_ranges();
    assert_eq!(fb2_ranges.len(), 1, "tale.fb2 has one notes body: {fb2_ranges:?}");
    assert!(fb2_ranges[0].0 > 0 && fb2_ranges[0].1 <= fb2_len && fb2_ranges[0].1 > fb2_ranges[0].0);
    drop(fb2);

    // 3. Markdown footnotes (`aside[role=doc-footnote]` rule).
    let mut md = engine.open(&fixtures.join("rich.md"), layout, None).unwrap();
    assert!(md.has_non_linear_flows(), "rich.md footnotes must set hasNonLinearFlows");
    let (_, md_len) = md.text_offsets(&[]).unwrap();
    let md_ranges = md.hidden_ranges();
    assert_eq!(md_ranges.len(), 1, "adjacent Markdown footnotes merge into one range: {md_ranges:?}");
    assert!(md_ranges[0].0 > 0 && md_ranges[0].1 == md_len, "footnotes are at the end of rich.md: {md_ranges:?}");
    drop(md);

    // 4. Plain EPUB with no marked notes.
    let mut plain = engine.open(&fixtures.join("reader.epub"), layout, None).unwrap();
    assert!(!plain.has_non_linear_flows(), "reader.epub has no non-linear flows");
    assert!(plain.hidden_ranges().is_empty(), "reader.epub has no hidden ranges");
    let pages = plain.page_list();
    assert!(pages.flows.is_empty(), "every page of reader.epub is main text");
    assert_eq!(pages.starts.len(), plain.page_count(), "page starts without flows");
    // Contents entries start on their page, in the units of page starts.
    for e in plain.toc().unwrap() {
        let (top, bottom) = (pages.starts[e.page], pages.starts.get(e.page + 1).copied().unwrap_or(10_000));
        assert!(e.y.is_some_and(|y| (top..bottom).contains(&y)), "{e:?} on a page from {top} to {bottom}");
    }
    drop(plain);

    // 5. PDF returns none.
    let mut pdf = crate::document::pdf::PdfDocument::open(
        &fixtures.join("text.pdf"),
        (layout.width, layout.height),
        150,
        &crate::page_layout::PageLayout::default(),
        None,
        0,
    )
    .unwrap();
    assert!(!pdf.has_non_linear_flows());
    assert!(pdf.hidden_ranges().is_empty());
    assert_eq!(pdf.page_list(), crate::document::PageList::default());
}
