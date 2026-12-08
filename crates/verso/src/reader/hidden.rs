//! Hidden sections (marked non-linear notes and manual Contents exclusions)
//! and the main-text counts derived from them: main offsets and progress on
//! the text side, main page numbers on the page side.

use super::TextMap;
use crate::document::TocEntry;
use std::ops::Range;

/// Merged, sorted, non-overlapping `[start, end)` spans with prefix sums of
/// their lengths, for mapping a raw value onto what is left outside them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Spans {
    spans: Vec<(u64, u64)>,
    /// `prefix[i]` is the total length of `spans[..i]`.
    prefix: Vec<u64>,
}

impl Spans {
    const NONE: Self = Self { spans: Vec::new(), prefix: Vec::new() };

    fn new(spans: impl IntoIterator<Item = (u64, u64)>) -> Self {
        let mut raw: Vec<(u64, u64)> = spans.into_iter().filter(|&(s, e)| s < e).collect();
        raw.sort_unstable();
        let mut merged: Vec<(u64, u64)> = Vec::with_capacity(raw.len());
        for (start, end) in raw {
            if let Some(last) = merged.last_mut()
                && start <= last.1
            {
                last.1 = last.1.max(end);
            } else {
                merged.push((start, end));
            }
        }
        let mut prefix = Vec::with_capacity(merged.len() + 1);
        prefix.push(0);
        let mut acc = 0u64;
        for &(start, end) in &merged {
            acc = acc.saturating_add(end - start);
            prefix.push(acc);
        }
        Self { spans: merged, prefix }
    }

    fn is_empty(&self) -> bool {
        self.spans.is_empty()
    }

    /// The span holding `raw`, by index.
    fn holding(&self, raw: u64) -> Option<usize> {
        let idx = self.spans.partition_point(|&(start, _)| start <= raw);
        (idx > 0 && raw < self.spans[idx - 1].1).then(|| idx - 1)
    }

    /// `raw` minus the span lengths before it; inside a span, its start's
    /// value.
    fn outside(&self, raw: u64) -> u64 {
        let idx = self.spans.partition_point(|&(start, _)| start <= raw);
        if idx == 0 {
            return raw;
        }
        let (start, end) = self.spans[idx - 1];
        if raw < end { start - self.prefix[idx - 1] } else { raw - self.prefix[idx] }
    }
}

/// Where a page stands in the main-text numbering.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageNumber {
    /// A main page: its 1-based main page number.
    Main(usize),
    /// A hidden page: its 1-based place within its run of consecutive hidden
    /// pages, and the run's length, shown as `[index / run]`.
    Hidden { index: usize, run: usize },
}

/// Hidden character ranges (raw book offsets) and hidden pages (raw 0-based
/// page indexes of the current layout).
///
/// Main offset, main length and main progress derive from the ranges; main
/// page numbers, the main total and the last main page from the pages. Marked
/// and manual sections share one model.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Hidden {
    ranges: Spans,
    pages: Spans,
    /// Pages in the layout the hidden pages belong to.
    page_count: usize,
}

impl Hidden {
    /// Builds a `Hidden` model from arbitrary `[start, end)` raw character
    /// ranges, dropping empty ones and merging overlapping or adjacent ranges.
    /// No pages are hidden.
    pub fn new(ranges: impl IntoIterator<Item = (u64, u64)>) -> Self {
        Self { ranges: Spans::new(ranges), ..Self::default() }
    }

    /// Hides runs of pages (raw 0-based `start..end`, clipped to
    /// `page_count`) in a layout of `page_count` pages: the marked ones from
    /// `marked_pages` and each manual section's. A manual section runs from
    /// its entry's page (the next one when main text starts that page) to the
    /// page before the next entry's. When every page would be hidden, none is.
    pub fn with_pages(mut self, page_count: usize, runs: impl IntoIterator<Item = Range<usize>>) -> Self {
        let end = page_count as u64;
        let pages = Spans::new(runs.into_iter().map(|r| ((r.start as u64).min(end), (r.end as u64).min(end))));
        let all = pages.prefix.last().is_some_and(|&n| n >= end);
        self.pages = if all { Spans::default() } else { pages };
        self.page_count = page_count;
        self
    }

    /// Nothing hidden, as a constant for a `static`.
    pub const NONE: Self = Self { ranges: Spans::NONE, pages: Spans::NONE, page_count: 0 };

    /// Nothing hidden, borrowed for as long as needed: raw numbers.
    pub fn none() -> &'static Self {
        static NONE: Hidden = Hidden::NONE;
        &NONE
    }

    /// No hidden text: progress is the raw progress.
    pub fn is_empty(&self) -> bool {
        self.ranges.is_empty()
    }

    #[cfg(test)]
    pub fn ranges(&self) -> &[(u64, u64)] {
        &self.ranges.spans
    }

    /// Raw character offset mapped onto the main text: raw minus hidden
    /// characters before it, or the range's start when inside a hidden range.
    pub fn main_offset(&self, raw: u64) -> u64 {
        self.ranges.outside(raw)
    }

    /// Main-text character length: `raw_length` minus hidden characters within
    /// `0..raw_length`.
    pub fn main_length(&self, raw_length: u64) -> u64 {
        self.main_offset(raw_length)
    }

    /// Main-text progress in basis points (`0..=10_000`).
    pub fn main_progress(&self, raw_offset: u64, raw_length: u64) -> u32 {
        let main_len = self.main_length(raw_length);
        if main_len == 0 {
            return 0;
        }
        let main_off = self.main_offset(raw_offset.min(raw_length));
        ((u128::from(main_off) * 10_000) / u128::from(main_len)).min(10_000) as u32
    }

    /// The number `page` (raw, 0-based) shows: its main page number, or its
    /// place in its run of hidden pages.
    pub fn page_number(&self, page: usize) -> PageNumber {
        let raw = page as u64;
        match self.pages.holding(raw) {
            Some(i) => {
                let (start, end) = self.pages.spans[i];
                PageNumber::Hidden { index: (raw - start) as usize + 1, run: (end - start) as usize }
            }
            None => PageNumber::Main(self.pages.outside(raw) as usize + 1),
        }
    }

    /// Main pages in the layout: `page_count` less the hidden ones.
    pub fn main_total(&self, page_count: usize) -> usize {
        self.pages.outside(page_count as u64) as usize
    }

    /// The last main page (raw, 0-based) of a layout of `page_count` pages.
    pub fn last_main_page(&self, page_count: usize) -> usize {
        let last = page_count.saturating_sub(1) as u64;
        match self.pages.holding(last) {
            Some(i) => self.pages.spans[i].0.saturating_sub(1) as usize,
            None => last as usize,
        }
    }

    /// Main pages before `page` (raw, 0-based): a main page's 0-based main
    /// index, or for a hidden page the index of the main page after it.
    pub fn main_before(&self, page: usize) -> usize {
        self.pages.outside(page as u64) as usize
    }

    /// The 0-based main index that stands for `page` on a scale of main
    /// pages (the Reader Menu's slider): `main_before`, kept within the
    /// main pages, so hidden pages after the last main page sit on it.
    pub fn main_index(&self, page: usize, page_count: usize) -> usize {
        self.main_before(page).min(self.main_total(page_count).saturating_sub(1))
    }

    /// The raw page of the `index`-th main page (0-based, kept within the
    /// main pages of a layout of `page_count` pages).
    pub fn main_page(&self, index: usize, page_count: usize) -> usize {
        let mut raw = index.min(self.main_total(page_count).saturating_sub(1)) as u64;
        for &(start, end) in &self.pages.spans {
            if start > raw {
                break;
            }
            raw += end - start;
        }
        raw as usize
    }

    /// The page a turn from `page` (raw) lands on in a layout of
    /// `page_count` pages, or None past either end. With `skip`, a turn from
    /// a main page jumps over a run of hidden pages onto the main page beyond
    /// it (None when there is none that way). A turn from a hidden page moves
    /// within its run and out of it onto the main page next to it: runs are
    /// merged, so it can't land in another hidden section.
    pub fn turn(&self, page: usize, forward: bool, page_count: usize, skip: bool) -> Option<usize> {
        let next = if forward { Some(page + 1).filter(|&p| p < page_count) } else { page.checked_sub(1) }?;
        if !skip || self.pages.holding(page as u64).is_some() {
            return Some(next);
        }
        match self.pages.holding(next as u64) {
            None => Some(next),
            Some(i) => {
                let (start, end) = self.pages.spans[i];
                if forward { Some(end as usize).filter(|&p| p < page_count) } else { (start as usize).checked_sub(1) }
            }
        }
    }

    /// The number a point on `page` shows (a Contents entry, a search hit,
    /// the way back): its main page number, or `"[{index}]"` on a hidden page.
    pub fn point_label(&self, page: usize) -> String {
        match self.page_number(page) {
            PageNumber::Main(n) => n.to_string(),
            PageNumber::Hidden { index, .. } => format!("[{index}]"),
        }
    }

    /// The page number `page` shows among `page_count` pages:
    /// `"{main} / {main total}"`, or `"[{index} / {run}]"` on a hidden page.
    pub fn label(&self, page: usize, page_count: usize) -> String {
        match self.page_number(page) {
            PageNumber::Main(n) => format!("{n} / {}", self.main_total(page_count).max(1)),
            PageNumber::Hidden { index, run } => format!("[{index} / {run}]"),
        }
    }
}

/// Left-out Contents entries resolved against the book's Contents, text map
/// and layout: their text ranges and page runs, for `Hidden::new` and
/// `Hidden::with_pages`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Manual {
    pub ranges: Vec<(u64, u64)>,
    pub pages: Vec<Range<usize>>,
    /// The stored positions that resolve, in order, without duplicates.
    pub kept: Vec<String>,
}

/// Resolves `left_out`, the positions of left-out Contents entries, in a
/// layout of `page_count` pages. An entry runs to the next entry at the same
/// or a higher level, or to the book's end, so leaving out a parent covers
/// its children. Its first page stays main when an earlier entry starts on
/// it too (main text is on that page); the next entry's page is main.
/// A position with no Contents entry, or (once `text` is known) no text
/// offset, doesn't resolve and is left out of `kept`.
pub fn manual_sections(left_out: &[String], toc: &[TocEntry], text: Option<&TextMap>, page_count: usize) -> Manual {
    let mut manual = Manual::default();
    for position in left_out {
        if position.is_empty() || manual.kept.contains(position) {
            continue;
        }
        let Some(i) = toc.iter().position(|e| &e.position.0 == position) else { continue };
        let entry = &toc[i];
        let after = || toc[i + 1..].iter().filter(|e| e.level <= entry.level);
        if let Some(text) = text {
            let Some(&start) = text.starts.get(position) else { continue };
            let end = after().find_map(|e| text.starts.get(&e.position.0).copied()).unwrap_or(text.length);
            manual.ranges.push((start, end.min(text.length)));
        }
        // An entry with no node (empty position) sits on page 0 whatever
        // its place: it neither shares a page nor ends a section, as its
        // missing text offset already doesn't on the text side.
        let resolved = |e: &&TocEntry| !e.position.0.is_empty();
        let shared = toc[..i].iter().filter(resolved).any(|e| e.page == entry.page);
        let first = entry.page + usize::from(shared);
        let end = after().find(resolved).map_or(page_count, |e| e.page);
        manual.pages.push(first..end);
        manual.kept.push(position.clone());
    }
    manual
}

/// The runs of pages in a non-linear flow (`flows[page] > 0`), for
/// `Hidden::with_pages`.
pub fn marked_pages(flows: &[u16]) -> Vec<Range<usize>> {
    let mut runs: Vec<Range<usize>> = Vec::new();
    for (page, _) in flows.iter().enumerate().filter(|(_, f)| **f > 0) {
        match runs.last_mut() {
            Some(run) if run.end == page => run.end = page + 1,
            _ => runs.push(page..page + 1),
        }
    }
    runs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_gives_raw_numbers() {
        let hidden = Hidden::default();
        assert!(hidden.is_empty());
        assert_eq!(hidden.main_offset(0), 0);
        assert_eq!(hidden.main_offset(350), 350);
        assert_eq!(hidden.main_length(1_000), 1_000);
        assert_eq!(hidden.main_progress(350, 1_000), 3_500);
        assert_eq!(hidden.main_progress(1_000, 1_000), 10_000);
        assert_eq!(hidden.main_progress(0, 0), 0);
    }

    #[test]
    fn nested_overlapping_and_adjacent_ranges_merge() {
        let hidden = Hidden::new([
            (100, 200),
            (120, 180), // nested
            (200, 250), // adjacent
            (240, 300), // overlapping
            (50, 50),   // empty, ignored
            (500, 400), // inverted, ignored
            (400, 450), // separate
        ]);
        assert_eq!(hidden.ranges(), &[(100, 300), (400, 450)]);
        assert_eq!(hidden.main_length(1_000), 750);
    }

    #[test]
    fn main_offset_before_inside_and_after_ranges() {
        let hidden = Hidden::new([(100, 200), (400, 500)]);
        // Before first range.
        assert_eq!(hidden.main_offset(0), 0);
        assert_eq!(hidden.main_offset(99), 99);
        // At start of and inside first range -> start of range (100).
        assert_eq!(hidden.main_offset(100), 100);
        assert_eq!(hidden.main_offset(150), 100);
        assert_eq!(hidden.main_offset(199), 100);
        // Right after first range and between ranges.
        assert_eq!(hidden.main_offset(200), 100);
        assert_eq!(hidden.main_offset(300), 200);
        // Inside second range -> 400 - 100 = 300.
        assert_eq!(hidden.main_offset(400), 300);
        assert_eq!(hidden.main_offset(450), 300);
        // After second range.
        assert_eq!(hidden.main_offset(500), 300);
        assert_eq!(hidden.main_offset(1_000), 800);

        assert_eq!(hidden.main_length(1_000), 800);
        assert_eq!(hidden.main_progress(0, 1_000), 0);
        assert_eq!(hidden.main_progress(150, 1_000), 1_250);
        assert_eq!(hidden.main_progress(300, 1_000), 2_500);
        assert_eq!(hidden.main_progress(450, 1_000), 3_750);
        assert_eq!(hidden.main_progress(1_000, 1_000), 10_000);
    }

    #[test]
    fn a_left_out_entry_runs_to_the_next_at_its_level_or_higher() {
        let toc: Vec<TocEntry> = [
            ("one", 1, 0, Some(0)),
            ("one.a", 2, 2, Some(1_000)),
            ("one.a.i", 3, 3, Some(1_500)),
            ("one.a.ii", 3, 4, Some(2_200)),
            ("one.b", 2, 5, Some(3_000)),
            ("two", 1, 6, Some(4_000)),
            ("two.a", 2, 6, Some(4_100)),
            ("lost", 3, 8, None),
            // No node: page 0, no text offset.
            ("", 1, 0, None),
        ]
        .iter()
        .map(|&(title, level, page, _)| TocEntry {
            title: title.into(),
            level,
            page,
            position: crate::document::Position(title.into()),
        })
        .collect();
        let text = TextMap {
            length: 6_000,
            starts: [
                ("one", 0),
                ("one.a", 1_000),
                ("one.a.i", 1_500),
                ("one.a.ii", 2_200),
                ("one.b", 3_000),
                ("two", 4_000),
                ("two.a", 4_100),
            ]
            .into_iter()
            .map(|(p, o)| (p.to_owned(), o))
            .collect(),
            ..Default::default()
        };
        let resolve = |left_out: &[&str], text| {
            let left_out: Vec<String> = left_out.iter().map(|&p| p.to_owned()).collect();
            manual_sections(&left_out, &toc, text, 9)
        };
        let one = |range: (u64, u64), pages: Range<usize>| (vec![range], vec![pages]);
        for (entry, expected) in [
            // A level-3 entry ends at the next level-3 one, the last at the
            // level-2 one after it.
            ("one.a.i", one((1_500, 2_200), 3..4)),
            ("one.a.ii", one((2_200, 3_000), 4..5)),
            // A parent covers its children.
            ("one.a", one((1_000, 3_000), 2..5)),
            // The last chapter runs to the end; a section starting on a page
            // its chapter starts too leaves that page main.
            ("two", one((4_000, 6_000), 6..9)),
            ("two.a", one((4_100, 6_000), 7..9)),
        ] {
            let manual = resolve(&[entry], Some(&text));
            assert_eq!((manual.ranges, manual.pages), expected, "{entry}");
        }
        // Duplicates resolve once; an entry gone from the Contents, or with
        // no text offset, doesn't resolve.
        let manual = resolve(&["gone", "one.a.i", "lost", "one.a.i"], Some(&text));
        assert_eq!((manual.kept, manual.ranges.len()), (vec!["one.a.i".to_owned()], 1));
        // Before the text map, entries resolve by the Contents alone.
        let manual = resolve(&["gone", "lost"], None);
        assert_eq!((manual.kept, manual.ranges), (vec!["lost".to_owned()], vec![]));
        assert_eq!(manual.pages.as_slice(), std::slice::from_ref(&(8..9)));
    }

    #[test]
    fn main_numbering_and_runs_with_hidden_pages_at_the_start_middle_and_end() {
        use PageNumber::{Hidden as H, Main};
        // Twelve pages: marked flows on 0–1, 5–6 and 10–11, and a manual
        // section over 6–7 that merges with the middle run.
        let flows = [1, 1, 0, 0, 0, 2, 2, 0, 0, 0, 1, 1];
        let marked = marked_pages(&flows);
        assert_eq!(marked, [0..2, 5..7, 10..12]);
        let hidden = Hidden::default().with_pages(12, marked.into_iter().chain(std::iter::once(6..8)));
        let numbers: Vec<_> = (0..12).map(|p| hidden.page_number(p)).collect();
        assert_eq!(
            numbers,
            [
                H { index: 1, run: 2 },
                H { index: 2, run: 2 },
                Main(1),
                Main(2),
                Main(3),
                H { index: 1, run: 3 },
                H { index: 2, run: 3 },
                H { index: 3, run: 3 },
                Main(4),
                Main(5),
                H { index: 1, run: 2 },
                H { index: 2, run: 2 },
            ]
        );
        assert_eq!(hidden.main_total(12), 5);
        assert_eq!(hidden.last_main_page(12), 9);
        // The slider's scale: a hidden page sits at the main page after it
        // (the last one after the end), and each index finds its main page.
        let index: Vec<_> = (0..12).map(|p| hidden.main_index(p, 12)).collect();
        assert_eq!(index, [0, 0, 0, 1, 2, 3, 3, 3, 3, 4, 4, 4]);
        let pages: Vec<_> = (0..6).map(|i| hidden.main_page(i, 12)).collect();
        assert_eq!(pages, [2, 3, 4, 8, 9, 9]);
        assert_eq!((hidden.label(3, 12), hidden.label(6, 12)), ("2 / 5".into(), "[2 / 3]".into()));
        assert_eq!((hidden.point_label(3), hidden.point_label(6)), ("2".into(), "[2]".into()));

        // Turns: walking every page, or skipping from main pages over the
        // runs; from a hidden page they walk its run and step out of it.
        let walk = |forward| (0..12).map(|p| hidden.turn(p, forward, 12, false)).collect::<Vec<_>>();
        let skip = |forward| (0..12).map(|p| hidden.turn(p, forward, 12, true)).collect::<Vec<_>>();
        let (s, n) = (Some, None);
        assert_eq!(walk(true), [s(1), s(2), s(3), s(4), s(5), s(6), s(7), s(8), s(9), s(10), s(11), n]);
        assert_eq!(walk(false), [n, s(0), s(1), s(2), s(3), s(4), s(5), s(6), s(7), s(8), s(9), s(10)]);
        assert_eq!(skip(true), [s(1), s(2), s(3), s(4), s(8), s(6), s(7), s(8), s(9), n, s(11), n]);
        assert_eq!(skip(false), [n, s(0), n, s(2), s(3), s(4), s(5), s(6), s(4), s(8), s(9), s(10)]);

        // Nothing hidden: raw numbers. Everything hidden: nothing is.
        for hidden in [Hidden::default().with_pages(4, []), Hidden::default().with_pages(4, std::iter::once(0..9))] {
            assert_eq!(hidden.page_number(3), Main(4));
            assert_eq!(hidden.main_total(4), 4);
            assert_eq!(hidden.last_main_page(4), 3);
        }
    }
}
