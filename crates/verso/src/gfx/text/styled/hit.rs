//! Word hit-testing on a drawn styled page: which word or underlined
//! cross-reference a touch is on, and where it is drawn, for looking it up.

use std::ops::Range;

use cosmic_text::LayoutRun;
use unicode_segmentation::{GraphemeCursor, UnicodeSegmentation};

use super::*;

/// A word or cross-reference picked by a touch on a drawn page.
#[allow(dead_code)] // Lookup's chained lookups
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StyledWordHit {
    /// What to look up: one word, or a whole underlined reference with its
    /// whitespace collapsed.
    pub query: String,
    /// Where it is drawn, one rectangle per visual line, for invert feedback.
    pub rects: Vec<Rect>,
    pub is_link: bool,
    /// The clusters or words around a plain word, for a longer dictionary
    /// match (as a long-press in the book collects them); none for a link.
    pub context: Option<crate::dictionary::ContextWindow>,
}

impl TextRenderer {
    /// The word or underlined cross-reference under `point` on a page drawn
    /// at `rect`, for looking it up. A touch up to `slop` pixels off a line
    /// or a word still counts; blank margins, phonetic spans, inert
    /// paragraphs and tokens without letters (numbers, punctuation) don't.
    /// Reuses the layouts drawing cached, so it normally shapes nothing.
    #[allow(dead_code)] // Lookup's chained lookups
    pub fn hit_test_styled_page(
        &mut self,
        pagination: &mut StyledPagination,
        page: usize,
        rect: Rect,
        point: Point,
        slop: i32,
    ) -> Option<StyledWordHit> {
        if rect.w != pagination.width || rect.h != pagination.height || page >= pagination.pages.len() {
            return None;
        }
        let slop = slop.max(0) as f32;
        let (lx, ly) = ((point.x - rect.x) as f32, (point.y - rect.y) as f32);
        if lx < -slop || lx > rect.w as f32 + slop {
            return None;
        }
        // The line under the touch from the line records alone, or else the
        // nearest one within slop: (distance, part, line in the piece).
        let mut nearest: Option<(f32, usize, usize)> = None;
        for (i, part) in pagination.pages[page].paragraphs.iter().enumerate() {
            let mut top = part.y;
            for line in part.lines.clone() {
                let height = pagination.paragraphs[part.paragraph].lines[line].height;
                let distance = (top - ly).max(ly - (top + height)).max(0.0);
                if distance <= slop && nearest.is_none_or(|(best, ..)| distance < best) {
                    nearest = Some((distance, i, line));
                }
                top += height;
            }
        }
        let (_, part, line) = nearest?;
        let index = pagination.pages[page].paragraphs[part].paragraph;
        let piece = &pagination.paragraphs[index];
        let block = piece.block;
        let paragraph = source(&pagination.blocks, block);
        if paragraph.inert {
            return None;
        }
        let keep = pagination.pages[page].paragraphs.len();
        let buffer = self
            .take_layout(
                &mut pagination.layouts,
                &pagination.blocks,
                &pagination.paragraphs,
                index,
                rect.w as f32,
                keep,
            )
            .inspect_err(|e| log::warn!("styled hit-test: {e:#}"))
            .ok()?;
        let at = buffer.layout_runs().nth(line).and_then(|run| {
            let starts = hard_line_starts(&paragraph.text[piece.source_bytes.clone()]);
            let start = piece.source_bytes.start + starts.get(run.line_i).copied()?;
            pick_glyph(&run, lx - paragraph.indent, slop).map(|byte| start + byte)
        });
        pagination.layouts.push_back((index, buffer));
        let (bytes, is_link, context) = token_at(paragraph, at?)?;
        let query = paragraph.text[bytes.clone()].split_whitespace().collect::<Vec<_>>().join(" ");
        let rects = self.token_rects(pagination, page, rect, block, bytes);
        Some(StyledWordHit { query, rects, is_link, context })
    }

    /// Screen rectangles of `bytes` in block `block` on a page, one per
    /// visual line, including lines of other pieces of the same paragraph.
    fn token_rects(
        &mut self,
        pagination: &mut StyledPagination,
        page: usize,
        rect: Rect,
        block: usize,
        bytes: Range<usize>,
    ) -> Vec<Rect> {
        let mut rects = Vec::new();
        let keep = pagination.pages[page].paragraphs.len();
        for p in 0..keep {
            let part = &pagination.pages[page].paragraphs[p];
            let (index, lines, y) = (part.paragraph, part.lines.clone(), part.y);
            let piece = &pagination.paragraphs[index];
            if piece.block != block || piece.source_bytes.end <= bytes.start || piece.source_bytes.start >= bytes.end {
                continue;
            }
            let paragraph = source(&pagination.blocks, block);
            let starts = hard_line_starts(&paragraph.text[piece.source_bytes.clone()]);
            let (piece_start, indent) = (piece.source_bytes.start, paragraph.indent);
            let Ok(buffer) = self.take_layout(
                &mut pagination.layouts,
                &pagination.blocks,
                &pagination.paragraphs,
                index,
                rect.w as f32,
                keep,
            ) else {
                continue;
            };
            let mut top = None;
            for run in buffer.layout_runs().skip(lines.start).take(lines.len()) {
                let offset = rect.y as f32 + y - *top.get_or_insert(run.line_top);
                let start = piece_start + starts.get(run.line_i).copied().unwrap_or(0);
                let (left, right) = run
                    .glyphs
                    .iter()
                    .filter(|g| start + g.start < bytes.end && start + g.end > bytes.start)
                    .fold((f32::MAX, f32::MIN), |(l, r), g| (l.min(g.x), r.max(g.x + g.w)));
                if left < right {
                    let x = rect.x as f32 + indent;
                    let (left, right) = ((x + left).floor() as i32, (x + right).ceil() as i32);
                    let (top, bottom) = (
                        (offset + run.line_top).round() as i32,
                        (offset + run.line_top + run.line_height).round() as i32,
                    );
                    rects.push(Rect::new(left, top, right - left, bottom - top));
                }
            }
            pagination.layouts.push_back((index, buffer));
        }
        rects
    }
}

/// The byte (in the run's hard line) of the word character nearest `x`, at
/// most `slop` away; none when `x` is on a phonetic glyph. Underlined
/// glyphs count with any visible character, so links are easy to hit.
fn pick_glyph(run: &LayoutRun<'_>, x: f32, slop: f32) -> Option<usize> {
    let mut best: Option<(f32, usize)> = None;
    for glyph in run.glyphs {
        let distance = (glyph.x - x).max(x - (glyph.x + glyph.w)).max(0.0);
        let style = glyph_style(glyph);
        if style.contains(SpanStyle::PHONETIC) {
            if distance == 0.0 && glyph.w > 0.0 {
                return None;
            }
            continue;
        }
        let text = &run.text[glyph.start..glyph.end];
        let link = style.contains(SpanStyle::UNDERLINE);
        let Some((offset, _)) = text.char_indices().find(|&(_, c)| is_word_char(c) || (link && !c.is_whitespace()))
        else {
            continue;
        };
        if distance <= slop && best.is_none_or(|(d, _)| distance < d) {
            best = Some((distance, glyph.start + offset));
        }
    }
    best.map(|(_, byte)| byte)
}

/// Letters and digits make words; superscripts, punctuation and marks on
/// their own don't (marks join their letter's grapheme cluster).
fn is_word_char(c: char) -> bool {
    c.is_alphabetic() || c.is_ascii_digit()
}

fn is_word(cluster: &str) -> bool {
    cluster.chars().next().is_some_and(is_word_char)
}

/// Apostrophes and hyphens join words only between letters: `don't`,
/// `well-known`.
fn is_joiner(cluster: &str) -> bool {
    matches!(cluster, "'" | "\u{2019}" | "-" | "\u{2010}" | "\u{2011}")
}

/// What a touch at byte `at` of `paragraph` looks up: the whole contiguous
/// underlined reference around it, or else the word around it, either
/// trimmed to start and end with a word character, or one grapheme cluster
/// in a script written without spaces. Phonetic text stops a word, and a
/// token must contain a letter. A plain word comes with its context.
fn token_at(
    paragraph: &StyledParagraph,
    at: usize,
) -> Option<(Range<usize>, bool, Option<crate::dictionary::ContextWindow>)> {
    let spans = &paragraph.spans;
    let style = |s: &StyledSpan, flag| s.style.contains(flag);
    let found = spans.iter().position(|s| s.bytes.contains(&at));
    if found.is_some_and(|i| style(&spans[i], SpanStyle::PHONETIC)) {
        return None;
    }
    let (range, is_link, context) = if let Some(i) = found.filter(|&i| style(&spans[i], SpanStyle::UNDERLINE)) {
        let (mut first, mut last) = (i, i);
        while first > 0
            && spans[first - 1].bytes.end == spans[first].bytes.start
            && style(&spans[first - 1], SpanStyle::UNDERLINE)
        {
            first -= 1;
        }
        while last + 1 < spans.len()
            && spans[last + 1].bytes.start == spans[last].bytes.end
            && style(&spans[last + 1], SpanStyle::UNDERLINE)
        {
            last += 1;
        }
        let link = spans[first].bytes.start..spans[last].bytes.end;
        let clusters: Vec<_> = paragraph.text[link.clone()].grapheme_indices(true).collect();
        let first = clusters.iter().position(|(_, c)| is_word(c))?;
        let last = clusters.iter().rposition(|(_, c)| is_word(c))?;
        (link.start + clusters[first].0..link.start + clusters[last].0 + clusters[last].1.len(), true, None)
    } else {
        // Plain text runs between links and phonetic spans.
        let special = |s: &&StyledSpan| style(s, SpanStyle::UNDERLINE) || style(s, SpanStyle::PHONETIC);
        let lo = spans.iter().filter(special).map(|s| s.bytes.end).filter(|&end| end <= at).max().unwrap_or(0);
        let hi = spans.iter().filter(special).map(|s| s.bytes.start).find(|&start| start > at);
        let hi = hi.unwrap_or(paragraph.text.len());
        let (word, context) = unit_at(&paragraph.text[lo..hi], at - lo)?;
        (lo + word.start..lo + word.end, false, context)
    };
    paragraph.text[range.clone()].chars().any(char::is_alphabetic).then_some((range, is_link, context))
}

/// How far a context reaches, as a long-press in the book's does
/// (`verso_cre.cpp`): clusters, or words in the same clause, within so many bytes.
const CLUSTERS_BEFORE: usize = 3;
const CLUSTERS_AFTER: usize = 11;
const WORDS_BEFORE: usize = 2;
const WORDS_AFTER: usize = 3;
const WORD_BYTES: usize = 96;

/// A letter of a script written without spaces between words (Han, kana
/// with half-width katakana,
/// Thai, Lao, Myanmar, Khmer), where a touch takes one grapheme cluster:
/// the ranges `no_space_letter` in `verso_cre.cpp` uses.
fn unspaced(cluster: &str) -> bool {
    cluster.chars().next().is_some_and(|c| {
        c.is_alphabetic()
            && matches!(c as u32, 0x3005 | 0x3040..=0x30ff | 0xff66..=0xff9f | 0x3400..=0x9fff | 0xf900..=0xfaff
                | 0x20000..=0x3134f | 0x0e00..=0x0eff | 0x1000..=0x109f | 0xa9e0..=0xa9ff | 0xaa60..=0xaa7f | 0x1780..=0x17ff | 0x19e0..=0x19ff)
    })
}

/// The unit around byte `at` of `text` and its context: the grapheme
/// cluster and up to 3 before and 11 after it in a script written without
/// spaces, else the word (`word_at`) and up to 2 words before and 3 after,
/// with only spaces between them. Units join directly or by one space, as
/// in a long-press's `LookupContext`; a lone unit has no context.
fn unit_at(text: &str, at: usize) -> Option<(Range<usize>, Option<crate::dictionary::ContextWindow>)> {
    let cluster = cluster_at(text, at)?;
    if unspaced(&text[cluster.clone()]) {
        let before: Vec<_> = text[..cluster.start]
            .grapheme_indices(true)
            .rev()
            .take_while(|(_, c)| unspaced(c))
            .take(CLUSTERS_BEFORE)
            .collect();
        let first = before.last().map_or(cluster.start, |(i, _)| *i);
        let mut units: Vec<Range<usize>> = before.iter().rev().map(|(i, c)| i - first..i + c.len() - first).collect();
        let anchor = units.len();
        units.push(cluster.start - first..cluster.end - first);
        let after = text[cluster.end..].grapheme_indices(true).take_while(|(_, c)| unspaced(c)).take(CLUSTERS_AFTER);
        units.extend(after.map(|(i, c)| cluster.end + i - first..cluster.end + i + c.len() - first));
        let end = units.last().map_or(0, |u| u.end) + first;
        let context = crate::dictionary::ContextWindow { text: text[first..end].to_owned(), units, anchor };
        return Some((cluster, (context.units.len() > 1).then_some(context)));
    }
    let word = word_at(text, at)?;
    // The word next to `word`, with only spaces between.
    let next = |word: &Range<usize>, forward: bool| {
        let gap = if forward { &text[word.end..] } else { &text[..word.start] };
        let trimmed = if forward { gap.trim_start() } else { gap.trim_end() };
        if trimmed.len() == gap.len() {
            return None;
        }
        let near = if forward { word.end + gap.len() - trimmed.len() } else { trimmed.len().checked_sub(1)? };
        word_at(text, near).filter(|w| !unspaced(&text[w.clone()]))
    };
    let mut words = std::collections::VecDeque::from([word.clone()]);
    let mut bytes = word.len();
    let mut add = |w: Range<usize>, front: bool, bytes: &mut usize| {
        if *bytes + 1 + w.len() > WORD_BYTES {
            return false;
        }
        *bytes += 1 + w.len();
        if front {
            words.push_front(w)
        } else {
            words.push_back(w)
        }
        true
    };
    let mut before = word.clone();
    for _ in 0..WORDS_BEFORE {
        match next(&before, false) {
            Some(w) if add(w.clone(), true, &mut bytes) => before = w,
            _ => break,
        }
    }
    let mut after = word.clone();
    for _ in 0..WORDS_AFTER {
        match next(&after, true) {
            Some(w) if add(w.clone(), false, &mut bytes) => after = w,
            _ => break,
        }
    }
    let anchor = words.iter().position(|w| *w == word)?;
    let mut context = crate::dictionary::ContextWindow { anchor, ..Default::default() };
    for w in &words {
        if !context.text.is_empty() {
            context.text.push(' ');
        }
        let start = context.text.len();
        context.text.push_str(&text[w.clone()]);
        context.units.push(start..context.text.len());
    }
    let context = (bytes <= WORD_BYTES && context.units.len() > 1).then_some(context);
    Some((word, context))
}

/// The grapheme cluster holding byte `at` of `text`.
fn cluster_at(text: &str, at: usize) -> Option<Range<usize>> {
    let mut at = at.min(text.len().checked_sub(1)?);
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    let mut cursor = GraphemeCursor::new(at, text.len(), true);
    let start = if cursor.is_boundary(text, 0).ok()? { at } else { cursor.prev_boundary(text, 0).ok()?? };
    let cluster = text[start..].graphemes(true).next()?;
    Some(start..start + cluster.len())
}

/// The word around byte `at` of `text`: grapheme clusters starting with a
/// letter or digit, joined by single apostrophes or hyphens between them.
/// Walks out from `at` cluster by cluster, so a tap in a long paragraph
/// segments only the word and its neighbours: text cut at a cluster
/// boundary segments the same on either side as the whole does.
fn word_at(text: &str, at: usize) -> Option<Range<usize>> {
    let start = cluster_at(text, at)?.start;
    let mut after = text[start..].grapheme_indices(true).map(|(i, c)| (start + i, c));
    let (_, cluster) = after.next()?;
    if !is_word(cluster) {
        return None;
    }
    let (mut first, mut end) = (start, start + cluster.len());
    let mut before = text[..start].grapheme_indices(true).rev();
    loop {
        match before.next() {
            Some((i, c)) if is_word(c) => first = i,
            Some((_, c)) if is_joiner(c) => match before.next() {
                Some((i, w)) if is_word(w) => first = i,
                _ => break,
            },
            _ => break,
        }
    }
    loop {
        match after.next() {
            Some((i, c)) if is_word(c) => end = i + c.len(),
            Some((_, c)) if is_joiner(c) => match after.next() {
                Some((i, w)) if is_word(w) => end = i + w.len(),
                _ => break,
            },
            _ => break,
        }
    }
    Some(first..end)
}

#[cfg(test)]
mod tests {
    use super::super::tests::{BODY, paragraph};
    use super::*;

    const SLOP: i32 = 24;

    fn with(text: &str, spans: &[(&str, SpanStyle)]) -> StyledParagraph {
        let mut p = paragraph(text);
        for &(needle, style) in spans {
            let start = text.find(needle).unwrap();
            p.spans.push(StyledSpan { bytes: start..start + needle.len(), style });
        }
        p.spans.sort_by_key(|s| s.bytes.start);
        p
    }

    /// Paginate at `rect`'s size and draw `page`, as Lookup does before any touch.
    fn drawn(renderer: &mut TextRenderer, blocks: Vec<StyledBlock>, rect: Rect, page: usize) -> StyledPagination {
        let mut pagination = renderer.paginate_styled(blocks, rect.w, rect.h).unwrap();
        let mut canvas = Canvas::new(rect.right() as u32 + 20, rect.bottom() as u32 + 20);
        renderer.draw_styled_page(&mut canvas, &mut pagination, page, rect, rect, 1).unwrap();
        pagination
    }

    /// The screen centre of the glyph for byte `find(needle) + skip` of the
    /// first paragraph on `page` that contains `needle`, worked out from a
    /// fresh layout rather than the hit-test's code.
    fn locate(
        renderer: &mut TextRenderer,
        pagination: &StyledPagination,
        page: usize,
        rect: Rect,
        needle: &str,
        skip: usize,
    ) -> Point {
        for part in &pagination.pages()[page].paragraphs {
            let piece = pagination.piece(part.paragraph);
            let Some(at) = piece.text.find(needle).map(|at| at + skip) else { continue };
            let layout = renderer.layout_styled_paragraph(&piece, rect.w as f32).unwrap();
            let starts = hard_line_starts(&piece.text);
            let mut top = rect.y as f32 + part.y;
            for run in layout.buffer.layout_runs().skip(part.lines.start).take(part.lines.len()) {
                let start = starts[run.line_i];
                if let Some(g) = run.glyphs.iter().find(|g| (start + g.start..start + g.end).contains(&at)) {
                    let x = rect.x as f32 + piece.indent + g.x + g.w / 2.0;
                    return Point::new(x as i32, (top + run.line_height / 2.0) as i32);
                }
                top += run.line_height;
            }
        }
        panic!("{needle:?} is not on page {page}");
    }

    fn query(renderer: &mut TextRenderer, pagination: &mut StyledPagination, rect: Rect, p: Point) -> Option<String> {
        renderer.hit_test_styled_page(pagination, 0, rect, p, SLOP).map(|hit| hit.query)
    }

    #[test]
    fn hit_test_picks_latin_and_cyrillic_words_and_their_exact_rects() {
        let mut renderer = TextRenderer::new();
        let rect = Rect::new(30, 40, 600, 300);
        let blocks = vec![
            StyledBlock::Paragraph(paragraph("The quick brown fox, jumps.")),
            StyledBlock::Paragraph(paragraph("Длинное определение слова «ёжик».")),
        ];
        let mut pages = drawn(&mut renderer, blocks, rect, 0);
        let cached = pages.layouts.len();
        for (needle, skip, expected) in [
            ("quick", 2, "quick"),
            ("The", 0, "The"),
            ("fox", 2, "fox"),
            ("jumps", 4, "jumps"),
            ("определение", 6, "определение"),
            ("ёжик", 0, "ёжик"),
        ] {
            let point = locate(&mut renderer, &pages, 0, rect, needle, skip);
            let hit = renderer.hit_test_styled_page(&mut pages, 0, rect, point, SLOP).unwrap();
            assert_eq!(hit.query, expected);
            assert!(!hit.is_link);
            assert_eq!(hit.rects.len(), 1);
            assert!(hit.rects[0].contains(point), "{expected}: {:?} misses {point:?}", hit.rects[0]);
            assert_eq!(hit.rects[0].h, BODY.line_height() as i32);
        }
        // Punctuation next to a word, and the space between two words, pick the nearest word.
        let comma = locate(&mut renderer, &pages, 0, rect, ", jumps", 0);
        assert_eq!(query(&mut renderer, &mut pages, rect, comma).as_deref(), Some("fox"));
        let quote = locate(&mut renderer, &pages, 0, rect, "«", 0);
        assert_eq!(query(&mut renderer, &mut pages, rect, quote).as_deref(), Some("ёжик"));
        // Neighbouring words' rects are disjoint and in reading order, and
        // the hit-test reused the drawn layouts.
        let rect_of = |renderer: &mut TextRenderer, pages: &mut StyledPagination, needle| {
            let point = locate(renderer, pages, 0, rect, needle, 1);
            renderer.hit_test_styled_page(pages, 0, rect, point, SLOP).unwrap().rects[0]
        };
        let (the, quick, brown) = (
            rect_of(&mut renderer, &mut pages, "The"),
            rect_of(&mut renderer, &mut pages, "quick"),
            rect_of(&mut renderer, &mut pages, "brown"),
        );
        assert!(the.right() <= quick.x && quick.right() <= brown.x);
        assert_eq!((the.y, quick.y), (rect.y, rect.y));
        assert_eq!(pages.layouts.len(), cached);
        assert!(renderer.layouts.is_empty());
    }

    #[test]
    fn hit_test_joins_inner_apostrophes_hyphens_and_marks_and_strips_the_rest() {
        let mut renderer = TextRenderer::new();
        let rect = Rect::new(0, 0, 1200, 300);
        let text = "don’t well-known 'quoted' pre- post-war bank² cafe\u{301} rock'n'roll";
        let mut pages = drawn(&mut renderer, vec![StyledBlock::Paragraph(paragraph(text))], rect, 0);
        for (needle, skip, expected) in [
            ("don’t", 0, "don’t"),
            ("don’t", 5, "don’t"),
            ("well-known", 7, "well-known"),
            ("'quoted'", 3, "quoted"),
            ("pre-", 1, "pre"),
            ("post-war", 6, "post-war"),
            ("bank²", 1, "bank"),
            ("cafe", 1, "cafe\u{301}"),
            ("rock'n'roll", 9, "rock'n'roll"),
        ] {
            let point = locate(&mut renderer, &pages, 0, rect, needle, skip);
            assert_eq!(query(&mut renderer, &mut pages, rect, point).as_deref(), Some(expected), "{needle}");
        }
        // A tap on a superscript belongs to its word, and the rect never
        // includes the superscript or the outer quotes.
        let sup = locate(&mut renderer, &pages, 0, rect, "²", 0);
        let hit = renderer.hit_test_styled_page(&mut pages, 0, rect, sup, SLOP).unwrap();
        assert_eq!(hit.query, "bank");
        assert!(!hit.rects[0].contains(sup));
        let quote = locate(&mut renderer, &pages, 0, rect, "'quoted'", 0);
        let hit = renderer.hit_test_styled_page(&mut pages, 0, rect, quote, SLOP).unwrap();
        assert_eq!(hit.query, "quoted");
        assert!(hit.rects[0].x > quote.x);
    }

    #[test]
    fn hit_test_rejects_numbers_punctuation_and_blank_margins() {
        let mut renderer = TextRenderer::new();
        let rect = Rect::new(20, 20, 600, 300);
        let blocks = vec![StyledBlock::Paragraph(paragraph("1) 2024 — ——— end")), StyledBlock::Gap(60.0)];
        let mut pages = drawn(&mut renderer, blocks, rect, 0);
        for needle in ["1)", "2024", "———"] {
            let point = locate(&mut renderer, &pages, 0, rect, needle, 1);
            assert_eq!(renderer.hit_test_styled_page(&mut pages, 0, rect, point, 2), None, "{needle}");
        }
        let end = locate(&mut renderer, &pages, 0, rect, "end", 1);
        assert_eq!(query(&mut renderer, &mut pages, rect, end).as_deref(), Some("end"));
        let line_h = BODY.line_height() as i32;
        // Right of the short line, below it, left of the page and outside the page.
        for point in [
            Point::new(rect.right() - 10, end.y),
            Point::new(end.x, rect.y + line_h + SLOP + 5),
            Point::new(rect.x - SLOP - 5, end.y),
            Point::new(end.x, rect.bottom() + 50),
        ] {
            assert_eq!(query(&mut renderer, &mut pages, rect, point), None, "{point:?}");
        }
        // Just below the line, within the slop, still counts.
        let near = Point::new(end.x, rect.y + line_h + SLOP / 2);
        assert_eq!(query(&mut renderer, &mut pages, rect, near).as_deref(), Some("end"));
        // Wrong page or rect never panics.
        assert_eq!(renderer.hit_test_styled_page(&mut pages, 3, rect, end, SLOP), None);
        assert_eq!(renderer.hit_test_styled_page(&mut pages, 0, rect.inset(1), end, SLOP), None);
    }

    #[test]
    fn hit_test_takes_whole_links_including_wrapped_and_split_ones() {
        let mut renderer = TextRenderer::new();
        let rect = Rect::new(10, 10, 600, 400);
        let mut split = with("see put off now", &[("put ", SpanStyle::UNDERLINE)]);
        split.spans.push(StyledSpan { bytes: 8..11, style: SpanStyle::UNDERLINE.union(SpanStyle::BOLD) });
        let blocks = vec![
            StyledBlock::Paragraph(with("Compare “put off”, then stop.", &[("“put off”,", SpanStyle::UNDERLINE)])),
            StyledBlock::Paragraph(split),
            StyledBlock::Paragraph(with(
                "Synonyms: delay, postpone until the very last possible moment, adjourn.",
                &[("postpone until the very last possible moment", SpanStyle::UNDERLINE.union(SpanStyle::MUTED))],
            )),
            StyledBlock::Paragraph(with("Link 2 sense", &[("2", SpanStyle::UNDERLINE)])),
        ];
        let mut pages = drawn(&mut renderer, blocks, rect, 0);
        for (needle, skip, expected) in [
            ("put off”", 5, "put off"),
            ("“put", 0, "put off"),
            ("see put", 4, "put off"),
            ("off now", 1, "put off"),
            ("then", 1, "then"),
            ("see", 1, "see"),
        ] {
            let point = locate(&mut renderer, &pages, 0, rect, needle, skip);
            let hit = renderer.hit_test_styled_page(&mut pages, 0, rect, point, SLOP).unwrap();
            assert_eq!(hit.query, expected, "{needle}");
            assert_eq!(hit.is_link, expected == "put off");
            assert_eq!(hit.rects.len(), 1);
        }
        // The space inside a link is part of it.
        let space = locate(&mut renderer, &pages, 0, rect, " off”", 0);
        assert_eq!(query(&mut renderer, &mut pages, rect, space).as_deref(), Some("put off"));
        // The long link wraps: one rect per line, and either half finds it all.
        let link = "postpone until the very last possible moment";
        let first = locate(&mut renderer, &pages, 0, rect, "postpone", 2);
        let second = locate(&mut renderer, &pages, 0, rect, "moment", 2);
        assert!(second.y > first.y, "the link should wrap");
        for point in [first, second] {
            let hit = renderer.hit_test_styled_page(&mut pages, 0, rect, point, SLOP).unwrap();
            assert_eq!(hit.query, link);
            assert!(hit.is_link);
            assert_eq!(hit.rects.len(), 2);
            assert!(hit.rects[0].contains(first) && hit.rects[1].contains(second));
            assert_eq!(hit.rects[1].y, hit.rects[0].bottom());
            assert_eq!(hit.rects[1].x, rect.x, "the second line starts at the margin");
        }
        // A link with no letters looks up nothing.
        let digit = locate(&mut renderer, &pages, 0, rect, "2 sense", 0);
        assert_eq!(renderer.hit_test_styled_page(&mut pages, 0, rect, digit, 2), None);
    }

    #[test]
    fn hit_test_skips_phonetics_and_inert_paragraphs_and_honours_indents() {
        let mut renderer = TextRenderer::new();
        let rect = Rect::new(0, 0, 700, 400);
        let mut status = paragraph("Base form of running");
        status.inert = true;
        let mut indented = paragraph("indented sense");
        indented.indent = 80.0;
        let blocks = vec![
            StyledBlock::Paragraph(status),
            StyledBlock::Paragraph(with("word /ˈwɜːdɪŋɡlɪʃ/ meaning", &[("/ˈwɜːdɪŋɡlɪʃ/", SpanStyle::PHONETIC)])),
            StyledBlock::Paragraph(indented),
        ];
        let mut pages = drawn(&mut renderer, blocks, rect, 0);
        let inert = locate(&mut renderer, &pages, 0, rect, "running", 2);
        assert_eq!(query(&mut renderer, &mut pages, rect, inert), None);
        let ipa = locate(&mut renderer, &pages, 0, rect, "ɪŋɡ", 0);
        assert_eq!(query(&mut renderer, &mut pages, rect, ipa), None);
        let word = locate(&mut renderer, &pages, 0, rect, "word", 3);
        assert_eq!(query(&mut renderer, &mut pages, rect, word).as_deref(), Some("word"));
        let meaning = locate(&mut renderer, &pages, 0, rect, "meaning", 0);
        assert_eq!(query(&mut renderer, &mut pages, rect, meaning).as_deref(), Some("meaning"));
        let sense = locate(&mut renderer, &pages, 0, rect, "indented", 0);
        let hit = renderer.hit_test_styled_page(&mut pages, 0, rect, sense, SLOP).unwrap();
        assert_eq!(hit.query, "indented");
        assert!(hit.rects[0].x >= 80);
        // The indent itself is a blank margin.
        assert_eq!(query(&mut renderer, &mut pages, rect, Point::new(30, sense.y)), None);
    }

    #[test]
    fn hit_test_finds_words_on_later_pages_and_in_later_pieces() {
        let mut renderer = TextRenderer::new();
        let rect = Rect::new(25, 60, 400, 120);
        let blocks: Vec<_> = (0..30)
            .flat_map(|i| [StyledBlock::Paragraph(paragraph(&format!("entry{i} alpha beta"))), StyledBlock::Gap(9.0)])
            .collect();
        let mut pages = renderer.paginate_styled(blocks, rect.w, rect.h).unwrap();
        assert!(pages.pages().len() > 5);
        // Never drawn: the hit-test shapes what it needs, within the cache bound.
        for page in [2, 5] {
            let first = pages.pages()[page].paragraphs[0].paragraph;
            let block = pages.paragraphs()[first].block;
            let needle = format!("entry{}", block / 2);
            let point = locate(&mut renderer, &pages, page, rect, &needle, 1);
            let hit = renderer.hit_test_styled_page(&mut pages, page, rect, point, SLOP).unwrap();
            assert_eq!(hit.query, needle);
            assert!(hit.rects[0].contains(point) && rect.contains(hit.rects[0].center()));
            assert!(pages.layouts.len() <= DRAW_CACHE_LIMIT);
        }
        // Pieces of one long paragraph: words after the first piece map to
        // the right source bytes.
        let text = (0..4000).map(|i| format!("w{i}x ")).collect::<String>();
        let rect = Rect::new(0, 0, 400, 300);
        let mut pages = renderer.paginate_styled(vec![StyledBlock::Paragraph(paragraph(&text))], 400, 300).unwrap();
        assert!(pages.paragraphs().len() > 1);
        let page = pages.pages().len() - 1;
        let part = pages.pages()[page].paragraphs.last().unwrap();
        assert!(part.paragraph > 0);
        let piece = pages.piece(part.paragraph);
        let needle = piece.text.split_whitespace().last().unwrap().to_owned();
        let point = locate(&mut renderer, &pages, page, rect, &needle, 1);
        let hit = renderer.hit_test_styled_page(&mut pages, page, rect, point, SLOP).unwrap();
        assert_eq!(hit.query, needle);
        assert!(hit.rects[0].contains(point));
    }

    #[test]
    fn hit_test_is_fast_with_cached_layouts() {
        let mut renderer = TextRenderer::new();
        let rect = Rect::new(0, 0, 1100, 700);
        let blocks: Vec<_> = (0..8)
            .map(|_| StyledBlock::Paragraph(paragraph(&"A definition with some words to touch. ".repeat(6))))
            .collect();
        let mut pages = drawn(&mut renderer, blocks, rect, 0);
        let point = locate(&mut renderer, &pages, 0, rect, "touch", 2);
        renderer.hit_test_styled_page(&mut pages, 0, rect, point, SLOP).unwrap();
        let start = std::time::Instant::now();
        for _ in 0..100 {
            renderer.hit_test_styled_page(&mut pages, 0, rect, point, SLOP).unwrap();
        }
        eprintln!("styled hit-test: {:?} each", start.elapsed() / 100);
    }

    #[test]
    fn a_plain_word_or_unspaced_cluster_comes_with_the_units_around_it() {
        let units = |text: &str, needle: &str, skip: usize| {
            let (unit, context) = unit_at(text, text.find(needle).unwrap() + skip).unwrap();
            let context = context.map(|c| {
                let units: Vec<_> = c.units.iter().map(|u| c.text[u.clone()].to_owned()).collect();
                (c.text, units, c.anchor)
            });
            (text[unit].to_owned(), context)
        };
        let owned = |units: &[&str]| units.iter().map(|u| u.to_string()).collect::<Vec<_>>();
        // Chinese: the tapped character, 3 clusters before and 11 after, up to punctuation.
        let (unit, context) = units("我想他是中国人民的朋友们和同事们吗？好", "国", 0);
        assert_eq!(unit, "国");
        let (text, clusters, anchor) = context.unwrap();
        assert_eq!((text.as_str(), anchor), ("他是中国人民的朋友们和同事们吗", 3));
        assert_eq!(clusters.len(), 15);
        // Thai keeps combining marks in their cluster.
        let (unit, context) = units("ดื่มน้ำเย็น", "่", 0);
        assert_eq!(unit, "ดื่");
        let (_, clusters, anchor) = context.unwrap();
        assert_eq!((clusters, anchor), (owned(&["ดื่", "ม", "น้ำ", "เ", "ย็", "น"]), 0));
        // Half-width katakana are clusters too, voiced marks included.
        let (unit, context) = units("ﾃﾞｰﾀ", "ｰ", 0);
        assert_eq!((unit.as_str(), context.unwrap().1), ("ｰ", owned(&["ﾃﾞ", "ｰ", "ﾀ"])));
        // Words: 2 before and 3 after, in the clause and joined by one space.
        let (unit, context) = units("Well, in  spite of the rain, we went.", "spite", 2);
        assert_eq!(unit, "spite");
        let (text, words, anchor) = context.unwrap();
        assert_eq!((text.as_str(), anchor), ("in spite of the rain", 1));
        assert_eq!(words, owned(&["in", "spite", "of", "the", "rain"]));
        // Vietnamese reaches back two syllables for a three-syllable word.
        let (_, context) = units("Liên Hợp Quốc", "Quốc", 0);
        assert_eq!(context.map(|c| (c.1, c.2)), Some((owned(&["Liên", "Hợp", "Quốc"]), 2)));
        let (_, context) = units("Well, in spite of", "Well", 0);
        assert_eq!(context, None, "a comma ends the clause");
        // Within 96 bytes.
        let long = format!("go {} {} far", "a".repeat(50), "b".repeat(50));
        let (_, context) = units(&long, "go", 0);
        assert_eq!(context.unwrap().1.len(), 2);
    }
}
