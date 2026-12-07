//! Bookmark checks for the book test, including pages without text.

use super::*;

/// Page bookmarks: the opening words start where the page starts and end
/// on a word boundary; the check survives a reflow and lands on the page
/// holding the position; changed text fails; bookmarks keep reading order
/// but are never listed for painting.
pub(super) fn bookmark_checks(engine: &CreEngine, layout: &Layout, book: &std::path::Path) {
    let mut doc = engine.open(book, layout, None).unwrap();
    doc.go_to_page(5);
    let opening = doc.page_opening(80).unwrap();
    assert_eq!(opening.range.start, doc.page_info().unwrap().position, "starts where the page starts");
    assert!(!opening.text.trim().is_empty() && opening.text.chars().count() <= 80, "{:?}", opening.text);
    assert_eq!(opening.text, opening.text.trim_end(), "no trailing space");
    let long = doc.page_opening(400).unwrap();
    assert_eq!(long.range.start, opening.range.start);
    let rest = long.text.strip_prefix(&opening.text).expect("the longer opening continues the shorter one");
    assert!(rest.is_empty() || rest.starts_with(char::is_whitespace), "ends on a word boundary: {rest:?}");
    doc.annotation_clear();
    assert!(doc.bookmark_check(&opening.range, &opening.text).unwrap());
    assert_eq!(doc.annotation_keep(0, false).unwrap(), (5, 5));
    // A highlight of the words after the opening, on the same page.
    let after = TextRange { start: opening.range.end.clone(), end: long.range.end.clone() };
    assert!(doc.annotation_check(&after, rest).unwrap());
    assert_eq!(doc.annotation_keep(1, true).unwrap(), (5, 5));
    assert_eq!(doc.annotation_finish(2), vec![0, 1], "the page start comes first");
    assert_eq!(marked(&mut doc, 5), vec![1], "only highlights are painted");
    assert!(marked(&mut doc, 4).is_empty());
    // A page past the end lists the page shown, wherever it is now.
    assert_eq!(marked(&mut doc, 100_000), vec![1]);
    doc.go_to_page(4);
    assert!(marked(&mut doc, 100_000).is_empty(), "not page 5's kept range");
    doc.go_to_page(5);
    // Edited text, a reversed range, a missing start and a half-empty
    // bookmark all fail.
    assert!(!doc.bookmark_check(&opening.range, "Some other opening words").unwrap());
    let reversed = TextRange { start: opening.range.end.clone(), end: opening.range.start.clone() };
    assert!(!doc.bookmark_check(&reversed, &opening.text).unwrap());
    let missing = TextRange { start: Position("/body/DocFragment[999]/body/p[3]".into()), end: Position::default() };
    assert!(!doc.bookmark_check(&missing, "").unwrap());
    let no_end = TextRange { end: Position::default(), ..opening.range.clone() };
    assert!(!doc.bookmark_check(&no_end, &opening.text).unwrap());
    assert!(!doc.bookmark_check(&opening.range, "").unwrap());
    // An imported bookmark has only a position: its opening words are read
    // from there to the end of the page holding it, and then check.
    assert_eq!(doc.opening_at(&opening.range.start, 80).unwrap(), opening, "a page start reads as its page");
    let mid = doc.opening_at(&opening.range.end, 400).unwrap();
    assert_eq!(mid.range.start, opening.range.end, "starts at the position, not the page start");
    assert!(mid.text.trim().starts_with(rest.trim()), "{mid:?} / {rest:?}");
    assert!(doc.bookmark_check(&mid.range, &mid.text).unwrap());
    assert!(doc.opening_at(&missing.start, 80).is_err(), "a position not in this book");
    assert!(doc.opening_at(&Position::default(), 80).is_err());
    assert_eq!(doc.current_page(), 5, "reading the words doesn't turn the page");
    // A bigger font and wider margins move both to the page now holding
    // them. The kept ranges, located again without a check, land where
    // checking them again does, and keep painting.
    let wide =
        PageLayout { margins: crate::page_layout::Margins { sides: 14, top: 10, bottom: 10 }, ..PageLayout::default() };
    doc.set_typography(&Typography { size_pt: 19.2, ..Typography::default() }, 150, &wide).unwrap();
    let kept: Vec<_> = (0..).map_while(|i| doc.annotation_kept(i)).collect();
    doc.annotation_clear();
    assert!(doc.bookmark_check(&opening.range, &opening.text).unwrap());
    let (page, _) = doc.annotation_keep(0, false).unwrap();
    assert!(page > 5, "a bigger font pushes the page later: {page}");
    assert!(doc.annotation_check(&after, rest).unwrap());
    let (first, last) = doc.annotation_keep(1, true).unwrap();
    assert_eq!(kept, vec![(0, page, page), (1, first, last)]);
    assert!(marked(&mut doc, first).contains(&1) && marked(&mut doc, last).contains(&1));
    doc.go_to_position(&opening.range.start).unwrap();
    assert_eq!(doc.current_page(), page);
    doc.annotation_clear();
    assert!(doc.bookmark_check(&opening.range, &opening.text).unwrap());
    doc.annotation_keep(0, false).unwrap();
    doc.annotation_finish(1);
    assert!(marked(&mut doc, page).is_empty());
    let reflowed = doc.opening_at(&opening.range.start, 80).unwrap();
    assert_eq!(reflowed.range.start, opening.range.start);
    assert!(doc.bookmark_check(&reflowed.range, &reflowed.text).unwrap());
}

/// A page with only a picture has no opening words: its bookmark keeps
/// just the start, which must still exist.
pub(super) fn textless_bookmark_checks(engine: &CreEngine, layout: &Layout) {
    use std::io::Write;
    let path = std::env::temp_dir().join(format!("verso-textless-{}.epub", std::process::id()));
    let mut png = std::io::Cursor::new(Vec::new());
    image::GrayImage::from_pixel(200, 300, image::Luma([90])).write_to(&mut png, image::ImageFormat::Png).unwrap();
    let mut out = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
    let opts = zip::write::SimpleFileOptions::default();
    out.start_file("mimetype", opts.compression_method(zip::CompressionMethod::Stored)).unwrap();
    out.write_all(b"application/epub+zip").unwrap();
    out.start_file("META-INF/container.xml", opts).unwrap();
    out.write_all(br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#).unwrap();
    out.start_file("content.opf", opts).unwrap();
    out.write_all(br#"<?xml version="1.0"?><package xmlns="http://www.idpf.org/2007/opf" version="2.0"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>Textless</dc:title></metadata><manifest><item id="cover" href="cover.xhtml" media-type="application/xhtml+xml"/><item id="ch1" href="ch1.xhtml" media-type="application/xhtml+xml"/><item id="img" href="cover.png" media-type="image/png"/></manifest><spine><itemref idref="cover"/><itemref idref="ch1"/></spine></package>"#).unwrap();
    out.start_file("cover.png", opts).unwrap();
    out.write_all(png.get_ref()).unwrap();
    out.start_file("cover.xhtml", opts).unwrap();
    out.write_all(br#"<?xml version="1.0" encoding="utf-8"?><html xmlns="http://www.w3.org/1999/xhtml"><head><title>Cover</title></head><body><div><img src="cover.png" alt=""/></div></body></html>"#).unwrap();
    out.start_file("ch1.xhtml", opts).unwrap();
    out.write_all(br#"<?xml version="1.0" encoding="utf-8"?><html xmlns="http://www.w3.org/1999/xhtml"><head><title>One</title></head><body><p>The first words of the book.</p></body></html>"#).unwrap();
    out.finish().unwrap();
    let mut doc = engine.open(&path, layout, None).unwrap();
    assert!(doc.page_count() >= 2, "the picture has its own page: {}", doc.page_count());
    doc.go_to_page(0);
    let cover = doc.page_opening(80).unwrap();
    assert!(!cover.range.start.0.is_empty());
    assert_eq!((cover.range.end.0.as_str(), cover.text.as_str()), ("", ""), "{cover:?}");
    doc.annotation_clear();
    assert!(doc.bookmark_check(&cover.range, "").unwrap());
    assert_eq!(doc.annotation_keep(0, false).unwrap(), (0, 0));
    assert!(!doc.bookmark_check(&cover.range, "Some words").unwrap(), "words a picture page never had");
    // With no words to compare, a changed book leaves the bookmark unresolved.
    let mut saved = crate::annotations::Annotation {
        version: 1,
        kind: crate::annotations::Kind::Bookmark,
        style: Default::default(),
        color: Default::default(),
        id: "cover".into(),
        book: "textless".into(),
        fingerprint: "original".into(),
        range: cover.range.clone(),
        quotation: String::new(),
        created: "2026-11-22".into(),
        chapter: String::new(),
        note: None,
        provenance: None,
    };
    assert!(thread::holds(&mut doc, &saved, "original"));
    assert!(!thread::holds(&mut doc, &saved, "changed"));
    // A bulk-imported bookmark has only its start: placing it reads the
    // words there (none on a picture page, or the text's) and it holds.
    let mut awaiting = crate::annotations::Annotation {
        fingerprint: String::new(),
        range: TextRange { start: cover.range.start.clone(), end: Position::default() },
        ..saved.clone()
    };
    assert!(awaiting.awaits_opening());
    assert_eq!(thread::place(&mut doc, &mut awaiting, "original"), Some(cover.clone()));
    assert!(!awaiting.awaits_opening() && thread::holds(&mut doc, &awaiting, "original"));
    let first = doc.page_count() - 1;
    doc.go_to_page(first);
    let words = doc.page_opening(80).unwrap();
    let mut awaiting = crate::annotations::Annotation {
        fingerprint: String::new(),
        range: TextRange { start: words.range.start.clone(), end: Position::default() },
        ..saved.clone()
    };
    assert_eq!(thread::place(&mut doc, &mut awaiting, "original").map(|o| o.text), Some(words.text.clone()));
    assert!(thread::holds(&mut doc, &awaiting, "original"));
    saved.range.start = Position("/body/DocFragment[7]/body/div".into());
    assert!(!thread::holds(&mut doc, &saved, "original"), "a start that no longer exists");
    let mut lost = crate::annotations::Annotation { fingerprint: String::new(), ..saved.clone() };
    assert_eq!(thread::place(&mut doc, &mut lost, "original"), None, "not in this book");
    assert!(lost.awaits_opening(), "left as it was");
    let last = doc.page_count() - 1;
    doc.go_to_page(last);
    let text = doc.page_opening(80).unwrap();
    assert_eq!(text.text, "The first words of the book.");
    drop(doc);
    let _ = std::fs::remove_file(&path);
}
