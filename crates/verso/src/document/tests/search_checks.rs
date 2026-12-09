//! Search, footnote and selection checks for the book test.

use super::*;

pub(super) fn search_checks(engine: &CreEngine, layout: &Layout) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/search.epub");
    let mut doc = engine.open(&path, layout, None).unwrap();
    let pages = doc.page_count();
    assert!(pages > 20, "{pages} pages");
    // Tiny budgets force many chunks; chunk boundaries must neither drop
    // nor repeat a match, and hits stay in reading order.
    let (hits, steps) = search_all(&mut doc, "ada", std::time::Duration::from_millis(1));
    assert!(steps > 3, "{steps} steps");
    assert_eq!(hits.len(), 200);
    assert!(hits.windows(2).all(|w| w[0].page <= w[1].page && w[0].range != w[1].range));
    assert!(hits.last().unwrap().page + 2 >= pages);
    for (i, hit) in hits.iter().enumerate() {
        assert_eq!(hit.matched, "Ada");
        assert!(hit.before.ends_with(&format!("Paragraph {}. ", i + 1)), "{:?}", hit.before);
        assert!(hit.after.starts_with(" watched the tide"), "{:?}", hit.after);
    }
    let (same, _) = search_all(&mut doc, "ada", std::time::Duration::from_secs(1));
    assert_eq!(same, hits, "results do not depend on step size");
    // Opening a hit resolves the same text on its page.
    let hit = &hits[150];
    let shown = doc.select(hit.page, &SelectionQuery::Range(hit.range.clone())).unwrap().unwrap();
    assert_eq!(shown.text, "Ada");
    for (query, count) in [
        ("lovelace", 1),
        ("Café", 2),
        ("Cafe", 2),
        ("resume", 2),
        ("résumé", 1),
        ("résume", 0),
        ("елка", 1),
        ("ёлка", 1),
        ("किताब", 1),
        ("कताब", 0),
        ("かき", 1),
        ("don't", 2),
        ("new york", 2),
        ("привет", 3),
        ("extraordinary", 1),
        ("a.b", 1),
        ("office", 2),
        ("vin", 2),
        ("ving", 0),
        ("vineyard", 1),
        ("’s vine", 1),
        ("  ada  watched ", 200),
        ("absent phrase", 0),
    ] {
        assert_eq!(search_all(&mut doc, query, std::time::Duration::from_secs(1)).0.len(), count, "{query:?}");
    }
    let (lovelace, _) = search_all(&mut doc, "lovelace", std::time::Duration::from_secs(1));
    let shown = doc.select(lovelace[0].page, &SelectionQuery::Range(lovelace[0].range.clone())).unwrap().unwrap();
    assert_eq!(shown.text, "Lovelace");
    assert!(doc.search_start("   ").is_err());
    // A relayout invalidates a running search; the same query then finds
    // the same ranges at new page numbers.
    doc.search_start("ada").unwrap();
    doc.set_typography(&Typography { size_pt: 16.0, ..Typography::default() }, 150, &PageLayout::default()).unwrap();
    assert_eq!(doc.search_step(std::time::Duration::from_secs(1)).unwrap().status, SearchStatus::Finished);
    let (relaid, _) = search_all(&mut doc, "ada", std::time::Duration::from_secs(1));
    assert_eq!(relaid.iter().map(|h| &h.range).collect::<Vec<_>>(), hits.iter().map(|h| &h.range).collect::<Vec<_>>());
    assert!(relaid.last().unwrap().page > hits.last().unwrap().page);
}

/// Footnote markers of the shapes real books use open as notes; contents
/// entries, cross-references and the ways back jump; web links aren't listed.
pub(super) fn footnote_checks(engine: &CreEngine, layout: &Layout) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/footnotes.epub");
    let mut doc = engine.open(&path, layout, None).unwrap();
    let mut found = Vec::new();
    let mut notes = std::collections::BTreeMap::new();
    for page in 0..doc.page_count() {
        doc.go_to_page(page);
        let links = doc.page_links(page);
        assert_eq!(doc.page_info().unwrap().links, links, "page_info links match page_links on page {page}");
        assert!(links.iter().all(|(_, r)| r.w > 0 && r.h > 0 && r.right() <= 600 && r.bottom() <= 800));
        let mut ids: Vec<_> = links.iter().map(|(id, _)| *id).collect();
        ids.dedup();
        for id in ids {
            let link = doc.link(page, id).unwrap().expect("listed links lead somewhere");
            let label = link.note.as_ref().map(|n| n.label.clone());
            found.push((page, label.is_some()));
            if let Some(note) = link.note {
                notes.insert(note.label, note.html);
            }
            doc.go_to_position(&link.target).unwrap();
        }
    }
    assert_eq!(found.iter().filter(|(_, note)| *note).count(), 5, "{notes:?}");
    assert_eq!(found.iter().filter(|(_, note)| !*note).count(), 6, "contents, cross-reference, four ways back");
    assert!(found.iter().filter(|(_, note)| *note).all(|(page, _)| *page == 0), "only the markers");
    for (label, text) in [
        ("1", "First note"),
        ("2", "Second note"),
        ("reference", "Third note"),
        ("*", "Fourth note"),
        ("linked phrase", "Fifth note"),
    ] {
        assert!(notes.get(label).is_some_and(|html| html.contains(text)), "{label}: {:?}", notes.get(label));
    }
    // Styles come from the book; the marker's number and way back don't repeat.
    assert!(notes["2"].contains("<i>italic</i>") && notes["2"].contains("<b>bold</b>"), "{}", notes["2"]);
    assert!(!notes["2"].contains(">2<") && !notes["1"].contains("back") && !notes["1"].contains("<h"));
}

/// A long-press's lookup context: clusters in scripts written without spaces
/// (Thai marks stay with their base, furigana are left out, ruby boxes are
/// crossed), words of the same clause otherwise, and a drag from a cluster.
pub(super) fn lookup_context_checks(engine: &CreEngine, layout: &Layout) {
    use crate::geom::Point;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/lookup.epub");
    let mut doc = engine.open(&path, layout, None).unwrap();
    let mut taps = std::collections::BTreeMap::new();
    for y in (40..760).step_by(6) {
        for x in (40..560).step_by(6) {
            let p = Point::new(x, y);
            if let Some(s) = doc.select(0, &SelectionQuery::Word(p)).unwrap() {
                taps.entry(s.text.clone()).or_insert((p, s));
            }
        }
    }
    // Each unit's range selects its text, and only a long-press has a context.
    for (_, selected) in taps.values() {
        let context = selected.context.as_ref().expect("a long-press has a context");
        assert_eq!(context.units[context.anchor].range, selected.range);
        for unit in &context.units {
            let shown = doc.select(0, &SelectionQuery::Range(unit.range.clone())).unwrap().unwrap();
            assert_eq!(shown.text, context.text[unit.span.clone()]);
            assert!(shown.context.is_none());
        }
    }
    let context = |text: &str| {
        let c = taps.get(text).unwrap_or_else(|| panic!("missing {text:?}; got {:?}", taps.keys())).1.context.clone();
        let c = c.unwrap();
        let units: Vec<_> = c.units.iter().map(|u| c.text[u.span.clone()].to_string()).collect();
        (units, c.anchor)
    };
    let units = |s: &str| s.split(' ').map(str::to_string).collect::<Vec<_>>();
    // Chinese: one character, 3 before and up to 7 after, within the sentence.
    assert_eq!(context("学"), (units("们 今 天 学 习 中 文"), 3));
    assert_eq!(context("他"), (units("他 是 好 人"), 0));
    // Thai: vowel and tone marks stay with their consonant (ดื่, น้ำ).
    assert_eq!(context("น้ำ"), (units("น ดื่ ม น้ำ เ ย็ น"), 3));
    // Khmer: a subscript consonant stays with the one above it (ខ្មែ).
    assert_eq!(context("ខ្មែ"), (units("ភា សា ខ្មែ រ"), 2));
    // Ruby: furigana are never selected or collected, and the context runs
    // from the ruby bases into the text after them.
    assert!(taps.keys().all(|t| !t.contains(['か', 'ん', 'じ'])), "{:?}", taps.keys());
    assert_eq!(context("を"), (units("漢 字 を 書 く"), 2));
    // Words: 2 before and 3 after, stopping at clause punctuation.
    assert_eq!(context("give"), (units("chose to give up on the"), 2));
    assert_eq!(context("plan"), (units("on the plan"), 2));
    assert_eq!(context("in"), (units("in spite of everything"), 0));
    // A drag starts from the selected character, not the run of text around it.
    let (_, learn) = &taps["学"];
    let (to, _) = &taps["文"];
    let dragged = doc.select(0, &SelectionQuery::Extend { anchor: learn.range.clone(), focus: *to }).unwrap().unwrap();
    assert!(dragged.context.is_none());
    assert_eq!(doc.select(0, &SelectionQuery::Range(dragged.range)).unwrap().unwrap().text, "学习中文");
}

pub(super) fn selection_checks(engine: &CreEngine, layout: &Layout) {
    use crate::geom::Point;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/selection.epub");
    let mut doc = engine.open(&path, layout, None).unwrap();
    let mut words = std::collections::BTreeMap::new();
    // Use the real renderer's hit testing rather than hard-coding font metrics.
    for y in (40..400).step_by(8) {
        for x in (40..560).step_by(8) {
            let p = Point::new(x, y);
            if let Some(s) = doc.select(0, &SelectionQuery::Word(p)).unwrap() {
                words.entry(s.text.clone()).or_insert((p, s));
            }
        }
    }
    for word in ["Hello", "can't", "reader’s", "Привет", "мир", "Русский", "Formatting", "extraordinary"]
    {
        assert!(words.contains_key(word), "missing {word:?}; got {:?}", words.keys());
    }
    assert!(doc.select(0, &SelectionQuery::Word(Point::new(1, 1))).unwrap().is_none());
    // Reopening at a narrow width splits the soft-hyphen word visually,
    // while its stable range and extracted text remain unchanged.
    let mut narrow = engine.open(&path, &Layout { width: 240, margins: [20; 4], ..layout.clone() }, None).unwrap();
    let hyphenated = narrow.select(0, &SelectionQuery::Range(words["extraordinary"].1.range.clone())).unwrap().unwrap();
    assert_eq!(hyphenated.text, "extraordinary");
    assert!(hyphenated.rects.len() > 1, "fixture must exercise a visually hyphenated word");
    drop(narrow);
    assert!(doc.select(0, &SelectionQuery::Word(Point::new(590, 790))).unwrap().is_none());
    let (hello_point, hello) = &words["Hello"];
    let (russian_point, russian) = &words["Привет"];
    doc.go_to_page(1); // Simulate the engine being left on a prefetched neighbour.
    assert_eq!(doc.select(0, &SelectionQuery::Word(*hello_point)).unwrap(), Some(hello.clone()));
    let extended =
        doc.select(0, &SelectionQuery::Extend { anchor: hello.range.clone(), focus: *russian_point }).unwrap().unwrap();
    assert!(extended.text.is_empty(), "drag requests only geometry");
    assert!(!extended.start_rtl && !extended.end_rtl, "LTR endpoints");
    let extended = doc.select(0, &SelectionQuery::Range(extended.range)).unwrap().unwrap();
    assert!(extended.text.starts_with("Hello") && extended.text.ends_with("Привет"), "{:?}", extended.text);
    assert!(extended.rects.len() > 1);
    // Dragging into the empty right space of a short line still snaps to
    // the end of that line, while an initial long-press there stays blank.
    let short_line_right = Point::new(580, russian.rects[0].center().y);
    assert!(doc.select(0, &SelectionQuery::Word(short_line_right)).unwrap().is_none());
    let snapped = doc
        .select(0, &SelectionQuery::Extend { anchor: hello.range.clone(), focus: short_line_right })
        .unwrap()
        .unwrap();
    let snapped = doc.select(0, &SelectionQuery::Range(snapped.range)).unwrap().unwrap();
    assert!(
        snapped.text.starts_with("Hello") && snapped.text.contains("Привет"),
        "drag past short line should include its text, got {:?}",
        snapped.text
    );
    let backwards =
        doc.select(0, &SelectionQuery::Extend { anchor: russian.range.clone(), focus: *hello_point }).unwrap().unwrap();
    let backwards = doc.select(0, &SelectionQuery::Range(backwards.range)).unwrap().unwrap();
    assert_eq!(extended, backwards);
    let reversed = TextRange { start: extended.range.end.clone(), end: extended.range.start.clone() };
    assert_eq!(doc.select(0, &SelectionQuery::Range(reversed)).unwrap(), Some(extended.clone()));
    let fixed = hello.range.end.clone();
    let crossed = doc
        .select(
            0,
            &SelectionQuery::Extend {
                anchor: TextRange { start: fixed.clone(), end: fixed.clone() },
                focus: *russian_point,
            },
        )
        .unwrap()
        .unwrap();
    assert_eq!(crossed.range.start, fixed, "handle crossing keeps its opposite endpoint fixed");
    // Endpoints must remain text positions when typography changes.
    doc.set_typography(
        &Typography { size_pt: 12.0, ..Typography::default() },
        150,
        &PageLayout { bottom: crate::page_layout::Bar::default(), ..PageLayout::default() },
    )
    .unwrap();
    let restored = doc.select(0, &SelectionQuery::Range(hello.range.clone())).unwrap().unwrap();
    assert_eq!(restored.text, "Hello");
    assert_eq!(restored.range, hello.range);
    // A whole-document range is clipped to the explicitly displayed page.
    let first = doc.select(0, &SelectionQuery::Range(extended.range.clone())).unwrap().unwrap();
    let last_page = doc.page_count() - 1;
    let mut last = None;
    for y in (30..770).step_by(10) {
        for x in (30..570).step_by(20) {
            if let Some(s) = doc.select(last_page, &SelectionQuery::Word(Point::new(x, y))).unwrap() {
                last = Some(s);
            }
        }
    }
    let all = TextRange { start: first.range.start, end: last.unwrap().range.end };
    let clipped = doc.select(0, &SelectionQuery::Range(all.clone())).unwrap().unwrap();
    assert!(clipped.text.contains("Final boundary"));
    assert_eq!(clipped.range, all);
    assert!(clipped.start_visible && !clipped.end_visible);
    let end = doc.select(last_page, &SelectionQuery::Range(all.clone())).unwrap().unwrap();
    assert_eq!(end.text, clipped.text);
    assert!(!end.start_visible && end.end_visible);
    let geometry = doc.select(last_page, &SelectionQuery::Geometry(all.clone())).unwrap().unwrap();
    assert!(geometry.text.is_empty());
    assert_eq!(geometry.rects, end.rects);
    // Each rectangle's text line: a baseline in its lower half, a font
    // underline just below it, and an x-height under half the line box.
    let lines = doc.selection_lines();
    assert_eq!(lines.len(), geometry.rects.len());
    for (rect, line) in geometry.rects.iter().zip(&lines) {
        let line = line.unwrap_or_else(|| panic!("no text line for {rect:?}"));
        assert!((rect.y + rect.h / 2..rect.bottom()).contains(&line.baseline), "{rect:?} {line:?}");
        assert!((1..rect.h / 4).contains(&line.underline), "{rect:?} {line:?}");
        assert!((1..rect.h / 2).contains(&line.x_height), "{rect:?} {line:?}");
    }
    doc.select(0, &SelectionQuery::Range(all.clone())).unwrap();
    assert!(doc.selection_lines().is_empty(), "only geometry selections measure lines");
    doc.annotation_clear();
    assert!(doc.annotation_check(&all, &clipped.text).unwrap());
    assert_eq!(doc.annotation_keep(9, true).unwrap(), (0, last_page), "a highlight reports its last page");
    assert_eq!(doc.annotation_finish(1), vec![9]);
    // Pages paint what a geometry select of the range gives, on every page,
    // and on the same page number after a relayout to a smaller font (a kept
    // page range from the bigger one would miss lines).
    let painted = |doc: &mut CreDocument, page| {
        doc.go_to_page(page);
        let marks = doc.annotation_page(page);
        assert_eq!(marks.iter().map(|m| m.0).collect::<Vec<_>>(), vec![9]);
        let drawn = doc.annotation_geometry(page, marks[0].1, true).unwrap();
        let selected = doc.select(page, &SelectionQuery::Geometry(all.clone())).unwrap().unwrap().rects;
        assert_eq!(drawn, (selected, doc.selection_lines()), "page {page}");
        drawn.0
    };
    for page in 0..=last_page {
        assert!(!painted(&mut doc, page).is_empty() || page == last_page, "page {page}");
    }
    let settings = |size_pt| Typography { size_pt, ..Typography::default() };
    let page_layout = PageLayout { bottom: crate::page_layout::Bar::default(), ..PageLayout::default() };
    doc.set_typography(&settings(16.0), 150, &page_layout).unwrap();
    let bigger = painted(&mut doc, 0);
    doc.set_typography(&settings(12.0), 150, &page_layout).unwrap();
    assert!(painted(&mut doc, 0).len() > bigger.len(), "drawn in the new layout");
    let reversed = TextRange { start: all.end.clone(), end: all.start.clone() };
    assert_eq!(doc.select(0, &SelectionQuery::Range(reversed)).unwrap().unwrap().text, clipped.text);
    assert!(clipped.rects.iter().all(|r| r.y >= 0 && r.bottom() <= layout.height as i32));
    assert!(!doc.annotation_check(&all, "Edited quotation").unwrap());
    let reversed = TextRange { start: all.end.clone(), end: all.start.clone() };
    assert!(!doc.annotation_check(&reversed, &clipped.text).unwrap());
    assert!(doc.annotation_keep(1, true).is_err(), "a failed check leaves nothing to keep");
    let root = std::env::temp_dir().join(format!("verso-highlight-milestone-{}", std::process::id()));
    let store = crate::store::Store::at(root.clone());
    let mut collection = crate::annotations::Collection::load(&store, "milestone").unwrap();
    collection.add(crate::annotations::Annotation {
        version: 1,
        kind: crate::annotations::Kind::Highlight,
        style: Default::default(),
        color: Default::default(),
        id: "passage".into(),
        book: "milestone".into(),
        fingerprint: "original".into(),
        range: all.clone(),
        quotation: clipped.text.clone(),
        created: "2026-11-15".into(),
        chapter: "Selection".into(),
        note: None,
        provenance: None,
    });
    collection.commit(&store, "milestone").unwrap();
    drop(doc);
    let restored = crate::annotations::Collection::load(&store, "milestone").unwrap();
    let mut landscape = engine.open(&path, &Layout { width: 800, height: 600, ..layout.clone() }, None).unwrap();
    landscape
        .set_typography(&Typography { size_pt: 18.0, ..Typography::default() }, 150, &PageLayout::default())
        .unwrap();
    let saved = &restored.records[0];
    assert!(landscape.annotation_check(&saved.range, &saved.quotation).unwrap());
    landscape.go_to_position(&saved.range.start).unwrap();
    let jump = landscape.current_page();
    assert!(landscape.select(jump, &SelectionQuery::Geometry(all)).unwrap().unwrap().start_visible);
    std::fs::remove_dir_all(root).unwrap();
}
