//! Drawing helpers shared by the reader's files: `bar_data` (what the bars
//! show) and `same_pixels` (whether a page draws as the one shown).
use super::*;

/// Whether `next` draws exactly as `shown` does, highlights included.
pub(super) fn same_pixels(shown: &Page, next: &Page) -> bool {
    (shown.color, shown.dark, shown.contrast) == (next.color, next.dark, next.contrast)
        && shown
            .painted
            .iter()
            .map(|p| (p.rect, p.style, p.color))
            .eq(next.painted.iter().map(|p| (p.rect, p.style, p.color)))
        && *shown.pixels == *next.pixels
}
/// What the bars show for `page` (or the target page before one is shown).
#[allow(clippy::too_many_arguments)]
pub(super) fn bar_data<'a>(
    toc: &'a [TocEntry],
    metadata: &'a Metadata,
    page_map: &'a PageMap,
    page: Option<&Page>,
    target: usize,
    pages: usize,
    bars: &'a BarState,
    l10n: crate::i18n::L10n,
) -> reader::bars::BarData<'a> {
    let measured = bars.speed.value().or_else(|| bars.global_speed.value());
    reader::bars::BarData {
        toc,
        title: &metadata.title,
        author: &metadata.authors,
        // A preview's number belongs to its partial layout, not to these
        // contents and page count: the anchor's page in them stands in. Its
        // progress counts text, the same in any layout.
        page: page.filter(|_| !bars.pages_stale).map_or(target, |p| p.number),
        pages,
        progress: page.map_or(0, |p| bars.progress(p)),
        offset: page.and_then(|p| p.offset),
        text: bars.text.as_deref(),
        hidden: Some(&bars.hidden),
        ticks: bars.ticks.as_deref(),
        // The book's own speed, else the one carried over from other books
        // (a book with a few samples of its own has started from neither),
        // else a typical one: time left shows from the first page.
        speed: Some(measured.unwrap_or(crate::reader::speed::TYPICAL_CHARS_PER_SEC)),
        speed_estimated: measured.is_none(),
        page_map: Some(page_map),
        clock: bars.clock,
        battery: bars.battery,
        pages_stale: bars.pages_stale,
        l10n,
    }
}
