//! RTL layout, bidi, cursive shaping, word selection, diacritic search, and `.cr3` cache checks.

use super::*;
use crate::geom::Rect;

pub(super) fn rtl_checks(engine: &CreEngine, layout: &Layout, cache_dir: &std::path::Path) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/rtl.epub");
    let full_layout = Layout { shaping: TextShaping::Full, ..layout.clone() };
    let light_layout = Layout { shaping: TextShaping::Light, ..layout.clone() };
    let base = Typography { size_pt: 12.0, alignment: Alignment::Book, ..Typography::default() };

    // 1. Arabic cursive shaping under TextShaping::Full differs from Light's isolated glyphs.
    let mut full_doc = engine.open(&path, &full_layout, Some((&base, &PageLayout::default()))).unwrap();
    let mut light_doc = engine.open(&path, &light_layout, Some((&base, &PageLayout::default()))).unwrap();
    let (mut full_buf, mut light_buf) = (vec![255u8; 600 * 800], vec![255u8; 600 * 800]);
    full_doc.draw(&mut full_buf, 600, false).unwrap();
    light_doc.draw(&mut light_buf, 600, false).unwrap();
    assert!(full_buf.iter().filter(|&&v| v < 128).count() > 500, "RTL page has no ink");
    assert_ne!(full_buf, light_buf, "TextShaping::Full should shape Arabic differently from Light");
    drop(light_doc);

    let find_first = |d: &mut CreDocument, q: &str| -> SearchHit {
        d.search_start(q).unwrap();
        loop {
            let b = d.search_step(std::time::Duration::from_secs(1)).unwrap();
            if let Some(hit) = b.hits.into_iter().next() {
                return hit;
            }
            assert_eq!(b.status, SearchStatus::Searching, "missing {q:?}");
        }
    };
    let word_rect = |d: &mut CreDocument, q: &str| -> Rect {
        let hit = find_first(d, q);
        d.select(hit.page, &SelectionQuery::Range(hit.range)).unwrap().unwrap().rects[0]
    };

    // 2. RTL paragraph alignment: default/start-aligned Arabic starts on the right.
    let ar_start = word_rect(&mut full_doc, "مرحبا");
    assert!(
        ar_start.right() > 500 && ar_start.x > 600 - ar_start.right() + 100,
        "RTL start should be right-aligned: {ar_start:?}"
    );

    // 3. Mirrored punctuation in RTL: logical '(' is placed on the right of سلام, ')' on the left,
    //    and FriBidi mirrors '(' -> ')' (belly to the right) and ')' -> '(' (belly to the left).
    let open_p = word_rect(&mut full_doc, "(سلام");
    let inner_w = word_rect(&mut full_doc, "سلام");
    let close_p = word_rect(&mut full_doc, "سلام)");
    assert!(
        open_p.right() > inner_w.right() && close_p.x < inner_w.x,
        "RTL parens order: open={open_p:?} inner={inner_w:?} close={close_p:?}"
    );
    let open_only = Rect::new(inner_w.right(), open_p.y, open_p.right() - inner_w.right(), open_p.h);
    let close_only = Rect::new(close_p.x, close_p.y, inner_w.x - close_p.x, close_p.h);
    let paren_belly_x = |buf: &[u8], r: Rect| -> (i32, i32) {
        let mut rows: Vec<(i32, i32)> = Vec::new();
        for y in r.y.max(0)..r.bottom().min(800) {
            let mut sum_x = 0i64;
            let mut weight = 0i64;
            for x in r.x.max(0)..r.right().min(600) {
                let w = 255 - buf[y as usize * 600 + x as usize] as i64;
                if w > 32 {
                    sum_x += x as i64 * w;
                    weight += w;
                }
            }
            if weight > 0 {
                rows.push((y, (sum_x / weight) as i32));
            }
        }
        let tip_x = (rows.first().unwrap().1 + rows.last().unwrap().1) / 2;
        let mid_x = rows[rows.len() / 2].1;
        (mid_x, tip_x)
    };
    let (open_mid, open_tip) = paren_belly_x(&full_buf, open_only);
    let (close_mid, close_tip) = paren_belly_x(&full_buf, close_only);
    assert!(open_mid > open_tip, "mirrored '(' should curve right: mid={open_mid} tip={open_tip}");
    assert!(close_mid < close_tip, "mirrored ')' should curve left: mid={close_mid} tip={close_tip}");

    // 4. Mixed Arabic/Latin runs: visual order on RTL line is بداية (right) > Hello (mid) > نهاية (left).
    let mix_start = word_rect(&mut full_doc, "بداية");
    let mix_latin = word_rect(&mut full_doc, "Hello");
    let mix_end = word_rect(&mut full_doc, "نهاية");
    assert!(
        mix_start.x > mix_latin.x && mix_latin.x > mix_end.x,
        "mixed RTL/LTR order: start={mix_start:?} latin={mix_latin:?} end={mix_end:?}"
    );
    // Each endpoint reports the direction its character was laid out in, also
    // for a drag (Extend), whose reply carries no text.
    let mix_hit = find_first(&mut full_doc, "بداية");
    let dragged = full_doc
        .select(mix_hit.page, &SelectionQuery::Extend { anchor: mix_hit.range.clone(), focus: mix_latin.center() })
        .unwrap()
        .unwrap();
    assert!(dragged.text.is_empty());
    assert_eq!((dragged.start_rtl, dragged.end_rtl), (true, false), "RTL start, Latin end");
    let word = full_doc.select(mix_hit.page, &SelectionQuery::Range(mix_hit.range)).unwrap().unwrap();
    assert_eq!((word.start_rtl, word.end_rtl), (true, true), "Arabic word");

    // 5 & 6. Alignment flags on RTL:
    // Measure leftmost dark pixel on the first line of a paragraph.
    let line_min_x = |d: &mut CreDocument, first_word: &str| -> i32 {
        let r = word_rect(d, first_word);
        let mut buf = vec![255u8; 600 * 800];
        d.draw(&mut buf, 600, false).unwrap();
        let mut min_x = 600usize;
        for y in (r.y.max(0) as usize)..(r.bottom().min(800) as usize) {
            for x in 0..600usize {
                if buf[y * 600 + x] < 200 {
                    min_x = min_x.min(x);
                    break;
                }
            }
        }
        min_x as i32
    };

    // Book: inherited dir="rtl" right-aligned paragraph is ragged on the left;
    // justified RTL paragraph reaches the left margin; LTR right-aligned epigraph is ragged on the left;
    // a one-line left-aligned RTL signature sits on the left (its end side).
    let rtl_right_book = line_min_x(&mut full_doc, "بدايةيمين");
    let rtl_just_book = line_min_x(&mut full_doc, "بدايةضبط");
    let rtl_left_book = line_min_x(&mut full_doc, "توقيعيسار");
    assert!(
        (rtl_left_book - rtl_just_book).abs() <= 4,
        "Book: RTL left-aligned signature ({rtl_left_book}) should reach the left margin ({rtl_just_book})"
    );
    let epi_book = line_min_x(&mut full_doc, "EpigraphStart");
    assert!(
        rtl_right_book > rtl_just_book + 20,
        "Book: RTL right-aligned ({rtl_right_book}) should be shorter on left than justified ({rtl_just_book})"
    );
    assert!(epi_book > rtl_just_book + 20, "Book: LTR epigraph ({epi_book}) should be right-aligned");

    // Justify: DOC_FLAG_VERSO_ALIGN_JUSTIFY justifies inherited <html dir="rtl"> right-aligned
    // paragraphs without moving end-aligned ones: LTR right-aligned epigraphs, RTL left-aligned signatures.
    full_doc
        .set_typography(&Typography { alignment: Alignment::Justify, ..base.clone() }, 300, &PageLayout::default())
        .unwrap();
    let rtl_right_just = line_min_x(&mut full_doc, "بدايةيمين");
    let epi_just = line_min_x(&mut full_doc, "EpigraphStart");
    assert!(
        rtl_right_just < rtl_right_book - 20,
        "Justify: RTL right-aligned paragraph should become justified ({rtl_right_just} vs {rtl_right_book})"
    );
    assert!(
        (epi_just - epi_book).abs() <= 4,
        "Justify: LTR epigraph must stay right-aligned ({epi_just} vs {epi_book})"
    );
    let rtl_left_just = line_min_x(&mut full_doc, "توقيعيسار");
    assert!(
        (rtl_left_just - rtl_left_book).abs() <= 4,
        "Justify: RTL left-aligned signature must stay on the left ({rtl_left_just} vs {rtl_left_book})"
    );

    // Left: DOC_FLAG_VERSO_ALIGN_LEFT maps justify to start (right-aligned in RTL).
    full_doc
        .set_typography(&Typography { alignment: Alignment::Left, ..base.clone() }, 300, &PageLayout::default())
        .unwrap();
    let rtl_just_left = line_min_x(&mut full_doc, "بدايةضبط");
    let rtl_just_word = word_rect(&mut full_doc, "بدايةضبط");
    assert!(
        rtl_just_left > rtl_just_book + 20,
        "Left: RTL justified paragraph should become ragged on left ({rtl_just_left} vs {rtl_just_book})"
    );
    assert!(rtl_just_word.right() > 500, "Left: RTL start-aligned word stays on the right: {rtl_just_word:?}");

    // Restore Book alignment for selection/search checks.
    full_doc.set_typography(&base, 300, &PageLayout::default()).unwrap();

    // 7. Vocalized Arabic, vocalized Hebrew, and Persian ZWNJ word selection.
    for expected in ["كَتَبَ", "שָׁלוֹם", "می\u{200c}خواهم"] {
        let hit = find_first(&mut full_doc, expected);
        let r = full_doc.select(hit.page, &SelectionQuery::Range(hit.range)).unwrap().unwrap().rects[0];
        let selected = full_doc.select(hit.page, &SelectionQuery::Word(r.center())).unwrap().unwrap();
        assert_eq!(selected.text, expected, "word selection at {:?} on page {} for {expected:?}", r.center(), hit.page);
    }

    // 8. Diacritic-insensitive search: unvocalized queries match vocalized Arabic & Hebrew.
    let hit_ar = find_first(&mut full_doc, "كتب");
    assert!(hit_ar.matched.starts_with("ك\u{64e}ت\u{64e}ب"), "got {:?}", hit_ar.matched);
    let hit_ar2 = find_first(&mut full_doc, "مشكلة");
    assert_eq!(hit_ar2.matched, "مُشَكَّلَة");
    let hit_he = find_first(&mut full_doc, "שלום");
    assert_eq!(hit_he.matched, "שָׁלוֹם");

    // 9. .cr3 cache round-trip and invalidation.
    drop(full_doc);
    let mut cached_doc = engine.open(&path, &full_layout, None).unwrap();
    cached_doc.go_to_page(4);
    let saved_pos = cached_doc.position().unwrap();
    drop(cached_doc);

    let cache_files = |prefix: &str| -> Vec<(std::ffi::OsString, std::time::SystemTime)> {
        std::fs::read_dir(cache_dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().starts_with(prefix))
            .map(|e| (e.file_name(), e.metadata().unwrap().modified().unwrap()))
            .collect()
    };
    let cached = cache_files("rtl.epub.");
    assert_eq!(cached.len(), 1, "expected one .cr3 cache file for rtl.epub: {cached:?}");

    let mut reopened = engine.open(&path, &full_layout, None).unwrap();
    reopened.go_to_position(&saved_pos).unwrap();
    assert_eq!((reopened.current_page(), reopened.position().unwrap()), (4, saved_pos));
    drop(reopened);
    assert_eq!(cache_files("rtl.epub."), cached, "reopening rtl.epub should reuse .cr3 cache");

    // Cache invalidation: modifying the EPUB invalidates its .cr3 cache and rebuilds cleanly.
    let tmp_epub = std::env::temp_dir().join(format!("versortl{}.epub", std::process::id()));
    std::fs::copy(&path, &tmp_epub).unwrap();
    let prefix = format!("{}.", tmp_epub.file_name().unwrap().to_string_lossy());
    let mut tmp_doc = engine.open(&tmp_epub, &full_layout, None).unwrap();
    tmp_doc.go_to_page(2);
    drop(tmp_doc);
    let first_cache = cache_files(&prefix);
    assert_eq!(first_cache.len(), 1, "expected .cr3 for temp rtl epub");
    // Append a trailing byte to change file size and invalidate the cache.
    std::thread::sleep(std::time::Duration::from_millis(20));
    {
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new().append(true).open(&tmp_epub).unwrap();
        f.write_all(b"\0").unwrap();
    }
    let mut invalidated = engine.open(&tmp_epub, &full_layout, None).unwrap();
    assert!(invalidated.page_count() > 2);
    drop(invalidated);
    let second_cache = cache_files(&prefix);
    assert_ne!(second_cache, first_cache, "modified book must invalidate .cr3 cache");
    let _ = std::fs::remove_file(&tmp_epub);
}
