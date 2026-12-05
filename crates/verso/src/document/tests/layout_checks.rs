//! Layout checks for the book test: partial layout and the book thread's
//! preview protocol, alignment, and synthetic and publisher page maps.

use super::*;

/// The book thread previews text settings in partial layout and ends it
/// with one full layout; books that can't lay out in part get full ones.
pub(super) fn preview_protocol_checks(engine: CreEngine, paths: Paths, layout: &Layout) {
    use thread::{Command, Reply, Worker};
    let dir = tempfile::tempdir().unwrap();
    let book = dir.path().join("sections.epub");
    write_sections_epub(&book, &(0..6).map(|n| chapter(n, 40)).collect::<Vec<_>>());
    let single = dir.path().join("single.epub");
    write_sections_epub(&single, &[chapter(0, 240)]);
    let worker =
        Worker::with_engine(engine, paths, 300, crate::gfx::ColorMode::Gray8, crate::platform::Waker::new(|| {}));
    worker.start();
    // Replies up to the first that `last` accepts (Fonts left out).
    let until = |last: &dyn Fn(&Reply) -> bool| {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        let mut got = Vec::new();
        loop {
            for reply in worker.drain() {
                match reply {
                    Reply::Fonts(_) | Reply::TextMap { .. } => {}
                    Reply::Error { message, .. } => panic!("{message}"),
                    reply if last(&reply) => {
                        got.push(reply);
                        return got;
                    }
                    reply => got.push(reply),
                }
            }
            assert!(std::time::Instant::now() < deadline, "no reply");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    };
    let is_page = |r: &Reply| matches!(r, Reply::Page(_));
    let page = PageLayout::default();
    let base = Typography { size_pt: 12.0, ..Typography::default() };
    let bigger = Typography { size_pt: 16.0, ..base.clone() };
    let open = |generation, path: &std::path::Path, typography: &Typography, position: Position| {
        worker.send(Command::Open {
            generation,
            path: path.to_owned(),
            language: String::new(),
            layout: layout.clone(),
            typography: typography.clone(),
            page: page.clone(),
            position,
            progress: 0,
            pdf: None,
        });
    };
    let relayout = |generation, typography: &Typography, position: &Position, preview| {
        worker.send(Command::Layout {
            generation,
            typography: typography.clone(),
            page: page.clone(),
            position: position.clone(),
            pdf: None,
            preview,
        });
    };
    // (pages, current page, TOC pages) of an Opened, and its page.
    let full = |replies: Vec<Reply>| match replies.as_slice() {
        [Reply::Opened { pages, current, toc, .. }, Reply::Page(p)] => {
            assert!(!toc.is_empty());
            ((*pages, *current, toc.iter().map(|e| e.page).collect::<Vec<_>>()), p.clone())
        }
        other => panic!("{} replies, not Opened and Page", other.len()),
    };

    open(1, &book, &base, Position::default());
    let ((pages, ..), _) = full(until(&is_page));
    worker.send(Command::Page { generation: 1, number: pages / 2, part: 0, dark: false });
    let middle = match until(&is_page).as_slice() {
        [Reply::Page(p)] => p.clone(),
        other => panic!("{} replies, not one page", other.len()),
    };
    let anchor = middle.position.clone();

    // Previews reply with their page alone; the closing layout is full.
    let mut preview = None;
    for (generation, size_pt) in [(2, 14.0), (3, 16.0)] {
        relayout(generation, &Typography { size_pt, ..base.clone() }, &anchor, true);
        match until(&|r| matches!(r, Reply::Preview(_))).as_slice() {
            [Reply::Preview(p)] => {
                assert_eq!(p.generation, generation);
                assert!(p.pixels != middle.pixels, "{size_pt} pt shows");
                preview = Some(p.clone());
            }
            other => panic!("{} replies, not one preview", other.len()),
        }
    }
    relayout(4, &bigger, &anchor, false);
    let (finished, final_page) = full(until(&is_page));
    assert_eq!(final_page.generation, 4);
    assert!(final_page.pixels == preview.unwrap().pixels, "the last preview was the final page");

    // A command for the previewed layout first gets the full layout.
    relayout(5, &base, &anchor, true);
    until(&|r| matches!(r, Reply::Preview(_)));
    worker.send(Command::Page { generation: 5, number: 3, part: 0, dark: false });
    let mut replies = until(&|r| matches!(r, Reply::Page(p) if p.number == 3));
    let turned = replies.pop();
    assert_eq!(full(replies).0.0, pages, "back at the opening size");
    assert!(matches!(turned, Some(Reply::Page(p)) if p.generation == 5));

    // A clean full layout at the final size agrees with the finished one.
    open(6, &book, &bigger, anchor.clone());
    let (clean, clean_page) = full(until(&is_page));
    assert_eq!(finished, clean);
    assert!(final_page.pixels == clean_page.pixels);

    // A single-section book previews with full layouts.
    open(7, &single, &base, Position::default());
    until(&is_page);
    relayout(8, &bigger, &Position::default(), true);
    let (_, p) = full(until(&is_page));
    assert_eq!(p.generation, 8);
}

/// Trying text settings in partial layout ends where a clean full layout
/// would: same page, pixels and highlight. Books it can't help decline.
pub(super) fn partial_layout_checks(engine: &CreEngine, layout: &Layout) {
    let dir = tempfile::tempdir().unwrap();
    let book = dir.path().join("sections.epub");
    write_sections_epub(&book, &(0..6).map(|n| chapter(n, 40)).collect::<Vec<_>>());
    let page = PageLayout::default();
    let base = Typography { size_pt: 12.0, ..Typography::default() };
    let bigger = Typography { size_pt: 16.0, ..base.clone() };
    let open = |path: &std::path::Path| engine.open(path, layout, Some((&base, &page))).unwrap();
    let draw = |d: &mut CreDocument| {
        let mut buf = vec![255u8; 600 * 800];
        d.draw(&mut buf, 600, false).unwrap();
        buf
    };
    let keep = |d: &mut CreDocument, o: &Opening| {
        d.annotation_clear();
        assert!(d.annotation_check(&o.range, &o.text).unwrap());
        d.annotation_keep(1, true).unwrap();
        d.annotation_finish(1);
    };
    let painted = |d: &mut CreDocument, o: &Opening| {
        let p = d.current_page();
        assert_eq!(d.annotation_page(p), vec![1], "the highlight is on the shown page");
        d.select(p, &SelectionQuery::Geometry(o.range.clone())).unwrap().unwrap().rects
    };

    // A clean full layout with the final settings, from a page in the middle.
    let mut clean = open(&book);
    let middle = clean.page_count() / 2;
    clean.go_to_page(middle);
    let anchor = clean.page_info().unwrap().position;
    let opening = clean.page_opening(40).unwrap();
    keep(&mut clean, &opening);
    clean.set_typography(&bigger, 150, &page).unwrap();
    let want = (clean.page_count(), clean.current_page(), clean.page_info().unwrap().position);
    let want_pixels = draw(&mut clean);
    let want_rects = painted(&mut clean, &opening);
    assert!(!want_rects.is_empty());
    drop(clean);

    let mut doc = open(&book);
    doc.go_to_position(&anchor).unwrap();
    keep(&mut doc, &opening);
    let before = draw(&mut doc);
    assert!(doc.begin_partial(&anchor).unwrap(), "a book of several sections lays out in part");
    assert!(doc.is_partial());
    for size_pt in [14.0, 16.0] {
        doc.set_typography_partial(&Typography { size_pt, ..base.clone() }, 150, &page).unwrap();
        assert_ne!(draw(&mut doc), before, "{size_pt} pt shows");
    }
    let preview = draw(&mut doc);
    let preview_rects = painted(&mut doc, &opening);
    doc.finish_partial(&bigger, 150, &page).unwrap();
    assert!(!doc.is_partial());
    assert_eq!((doc.page_count(), doc.current_page(), doc.page_info().unwrap().position), want);
    assert!(draw(&mut doc) == want_pixels, "the full layout draws the clean page");
    assert_eq!(painted(&mut doc, &opening), want_rects);
    assert!(preview == want_pixels, "the last preview was the final page");
    assert_eq!(preview_rects, want_rects);
    drop(doc);

    // Settings never drawn in partial mode (or never applied) still get
    // their full layout.
    for staged in [true, false] {
        let mut doc = open(&book);
        doc.go_to_position(&anchor).unwrap();
        assert!(doc.begin_partial(&anchor).unwrap());
        if staged {
            doc.set_typography_partial(&bigger, 150, &page).unwrap();
        }
        doc.finish_partial(&bigger, 150, &page).unwrap();
        assert_eq!((doc.page_count(), doc.current_page(), doc.page_info().unwrap().position), want, "staged: {staged}");
        assert!(draw(&mut doc) == want_pixels, "staged: {staged}");
    }

    // Text offsets count the DOM, so a re-layout keeps them.
    let mut doc = open(&book);
    doc.go_to_page(3);
    doc.page_info().unwrap();
    doc.set_typography(&bigger, 150, &page).unwrap();
    doc.go_to_page(5);
    let here = doc.position().unwrap();
    doc.remember_progress(here.clone(), 4321);
    let offset = doc.page_info().unwrap().offset;
    assert!(offset.is_some(), "a re-layout keeps the counted offsets");
    assert_eq!(doc.text_offsets(std::slice::from_ref(&here)).unwrap().0, vec![offset]);
    drop(doc);

    // One section, or one section with most of the book: full layouts.
    let single = dir.path().join("single.epub");
    write_sections_epub(&single, &[chapter(0, 240)]);
    let cover_and_body = dir.path().join("cover-and-body.epub");
    write_sections_epub(&cover_and_body, &["<p>Cover</p>".to_string(), chapter(1, 240)]);
    for path in [single, cover_and_body] {
        let mut doc = open(&path);
        let middle = doc.page_count() / 2;
        doc.go_to_page(middle);
        let anchor = doc.page_info().unwrap().position;
        assert!(!doc.begin_partial(&anchor).unwrap(), "{}", path.display());
        assert!(!doc.is_partial());
    }
}

/// Synthetic page map fallback for books without a page-list, and EPUB 3
/// publisher page-list preserved without being overwritten by synthetic pages.
pub(super) fn page_map_checks(engine: &CreEngine, layout: &Layout, book: &std::path::Path) {
    let mut doc = engine.open(book, layout, None).unwrap();
    let synthetic = doc.page_map();
    assert!(!synthetic.publisher, "fixture EPUB has no publisher page-list");
    assert!(!synthetic.is_empty(), "synthetic page map is populated");
    assert!(synthetic.entries.windows(2).all(|w| w[0].page <= w[1].page), "entries are monotonic");
    assert!(synthetic.entries.iter().all(|e| !e.label.is_empty()));
    drop(doc);

    use std::io::Write;
    let path = std::env::temp_dir().join(format!("verso-pagemap-cre-{}.epub", std::process::id()));
    let mut out = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
    let opts = zip::write::SimpleFileOptions::default();
    out.start_file(
        "mimetype",
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored),
    )
    .unwrap();
    out.write_all(b"application/epub+zip").unwrap();
    out.start_file("META-INF/container.xml", opts).unwrap();
    out.write_all(
        br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#,
    )
    .unwrap();
    out.start_file("content.opf", opts).unwrap();
    out.write_all(
        br#"<?xml version="1.0"?><package xmlns="http://www.idpf.org/2007/opf" version="3.0"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>PageMap Fixture</dc:title></metadata><manifest><item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/><item id="ch1" href="ch1.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="ch1"/></spine></package>"#,
    )
    .unwrap();
    out.start_file("nav.xhtml", opts).unwrap();
    out.write_all(
        br#"<?xml version="1.0" encoding="utf-8"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>Nav</title></head><body><nav epub:type="toc"><ol><li><a href="ch1.xhtml">Chapter 1</a></li></ol></nav><nav epub:type="page-list"><ol><li><a href="ch1.xhtml#p1">iv</a></li><li><a href="ch1.xhtml#p2">1</a></li><li><a href="ch1.xhtml#p3">2</a></li></ol></nav></body></html>"#,
    )
    .unwrap();
    out.start_file("ch1.xhtml", opts).unwrap();
    out.write_all(
        br#"<?xml version="1.0" encoding="utf-8"?><html xmlns="http://www.w3.org/1999/xhtml"><head><title>Ch1</title></head><body><p><span id="p1"></span>Preface text here.</p><p><span id="p2"></span>First page text here.</p><p><span id="p3"></span>Second page text here.</p></body></html>"#,
    )
    .unwrap();
    out.finish().unwrap();

    let mut doc = engine.open(&path, layout, None).unwrap();
    let pub_map = doc.page_map();
    assert!(pub_map.publisher, "EPUB 3 page-list must be reported as publisher-provided");
    let labels: Vec<&str> = pub_map.entries.iter().map(|e| e.label.as_str()).collect();
    assert_eq!(labels, vec!["iv", "1", "2"]);
    drop(doc);
    let _ = std::fs::remove_file(&path);
}

/// Book alignment keeps center/right `<p>` headers; Left and Justify
/// override body paragraphs while still preserving center/right (direct
/// or inherited from a parent container).
pub(super) fn alignment_checks(engine: &CreEngine, layout: &Layout) {
    use std::io::Write;
    let path = std::env::temp_dir().join(format!("verso-align-cre-{}.epub", std::process::id()));
    let mut out = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
    let opts = zip::write::SimpleFileOptions::default();
    out.start_file(
        "mimetype",
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored),
    )
    .unwrap();
    out.write_all(b"application/epub+zip").unwrap();
    out.start_file("META-INF/container.xml", opts).unwrap();
    out.write_all(
        br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#,
    )
    .unwrap();
    out.start_file("content.opf", opts).unwrap();
    out.write_all(
        br#"<?xml version="1.0"?><package xmlns="http://www.idpf.org/2007/opf" version="2.0"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>Alignment Fixture</dc:title></metadata><manifest><item id="ch1" href="ch1.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="ch1"/></spine></package>"#,
    )
    .unwrap();
    out.start_file("ch1.xhtml", opts).unwrap();
    out.write_all(
        br#"<?xml version="1.0" encoding="utf-8"?><html xmlns="http://www.w3.org/1999/xhtml"><head><title>Align</title><style>
.right { text-align: right; text-indent: 0; }
.center { text-align: center; text-indent: 0; }
.wrap { text-align: center; }
.inwrap { text-indent: 0; }
.just { text-align: justify; text-indent: 0; }
.rag { text-align: left; text-indent: 0; }
</style></head><body>
<p class="right">RightMark</p>
<p class="center">CenterMark</p>
<div class="wrap"><p class="inwrap">WrapMark</p></div>
<p class="just">JustStart alpha beta 123456789012345678901234567890 words follow on the next line.</p>
<p class="rag">RagStart alpha beta 123456789012345678901234567890 words follow on the next line.</p>
</body></html>"#,
    )
    .unwrap();
    out.finish().unwrap();

    let word_rect = |d: &mut CreDocument, q: &str| {
        d.search_start(q).unwrap();
        loop {
            let b = d.search_step(std::time::Duration::from_secs(1)).unwrap();
            if let Some(hit) = b.hits.first() {
                return d.select(hit.page, &SelectionQuery::Range(hit.range.clone())).unwrap().unwrap().rects[0];
            }
            assert_eq!(b.status, SearchStatus::Searching, "missing {q}");
        }
    };
    let line_width = |d: &mut CreDocument, first_word: &str| {
        // Measure how far across the page the first line of the paragraph spans
        // by checking the rightmost dark pixel on that line's band.
        let r = word_rect(d, first_word);
        let mut buf = vec![255u8; 600 * 800];
        d.draw(&mut buf, 600, false).unwrap();
        let mut max_x = 0usize;
        for y in (r.y.max(0) as usize)..(r.bottom().min(800) as usize) {
            for x in (0..600).rev() {
                if buf[y * 600 + x] < 200 {
                    max_x = max_x.max(x);
                    break;
                }
            }
        }
        max_x as i32
    };

    let base = Typography { size_pt: 12.0, alignment: Alignment::Book, ..Typography::default() };
    let mut doc = engine.open(&path, layout, Some((&base, &PageLayout::default()))).unwrap();

    let check_headers = |d: &mut CreDocument, label: &str| {
        let right = word_rect(d, "RightMark");
        let center = word_rect(d, "CenterMark");
        let wrap = word_rect(d, "WrapMark");
        assert!(
            right.right() > 540 && right.x > 600 - right.right() + 150,
            "{label}: RightMark should be right-aligned: {right:?}"
        );
        assert!((center.x + center.right() - 600).abs() < 40, "{label}: CenterMark should be centered: {center:?}");
        assert!((wrap.x + wrap.right() - 600).abs() < 40, "{label}: WrapMark should inherit center: {wrap:?}");
    };

    // Book: right/center preserved; explicit justify stays justified, explicit left stays ragged.
    check_headers(&mut doc, "Book");
    let just_book = line_width(&mut doc, "JustStart");
    let rag_book = line_width(&mut doc, "RagStart");
    assert!(
        just_book > rag_book + 20,
        "Book: justified ({just_book}) should reach further right than ragged ({rag_book})"
    );

    // Left: explicit justify becomes ragged, while right/center stay untouched.
    doc.set_typography(&Typography { alignment: Alignment::Left, ..base.clone() }, 150, &PageLayout::default())
        .unwrap();
    check_headers(&mut doc, "Left");
    let just_left = line_width(&mut doc, "JustStart");
    assert!(just_left < just_book - 20, "Left: justified paragraph should become ragged ({just_left} vs {just_book})");

    // Justify: explicit left becomes justified, while right/center stay untouched.
    doc.set_typography(&Typography { alignment: Alignment::Justify, ..base.clone() }, 150, &PageLayout::default())
        .unwrap();
    check_headers(&mut doc, "Justify");
    let rag_just = line_width(&mut doc, "RagStart");
    assert!(rag_just > rag_book + 20, "Justify: ragged paragraph should become justified ({rag_just} vs {rag_book})");

    drop(doc);
    let _ = std::fs::remove_file(&path);
}
