//! Page layout: margins and the reader's top and bottom bars. Shared by the
//! engine (which lays text out inside the margins), the reader (which draws
//! the bars) and the layout screen.
use crate::geom::Rect;
use serde::{Deserialize, Serialize};

/// Height of a bar, in millimetres: one caption line with little air, so
/// the bar takes as few text lines as it can.
pub const BAR_MM: f32 = 3.0;
/// Height of a progress line's strip with chapter marks: the line and its
/// ticks. It sits between the text and its bar, or alone when the bar is off.
pub const TICK_MM: f32 = 1.2;
/// The progress line's thickness, and its strip without chapter marks.
pub const LINE_MM: f32 = 0.5;
/// Margin range, in millimetres.
pub const MIN_MARGIN_MM: u32 = 2;
pub const MAX_MARGIN_MM: u32 = 20;
/// In landscape the text column is at most this many ems wide (about 70
/// characters), centred; the side margin is then only a minimum.
const LANDSCAPE_COLUMN_EM: f32 = 30.0;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PageLayout {
    pub top: Bar,
    pub bottom: Bar,
    pub progress: ProgressLine,
    /// Ticks at chapter starts along the progress line.
    pub chapter_marks: bool,
    pub margins: Margins,
    /// Set once older settings are migrated: the line no longer needs its
    /// bar. Before, a line on a bar that was off was hidden, so on load a
    /// file without this turns such a line off rather than showing it.
    /// Missing in a saved layout reads as false, unlike the defaults.
    #[serde(default)]
    pub standalone_line: bool,
}
impl Default for PageLayout {
    fn default() -> Self {
        // The bottom bar is the footer Verso always had.
        Self {
            top: Bar { on: false, slots: [Some(BarItem::BookTitle), None, Some(BarItem::Clock24)] },
            bottom: Bar {
                on: true,
                slots: [Some(BarItem::ChapterTitle), Some(BarItem::PageTotal), Some(BarItem::Percent)],
            },
            progress: ProgressLine::Bottom,
            chapter_marks: true,
            margins: Margins::default(),
            standalone_line: true,
        }
    }
}

/// One bar: on or off, and what its left, centre and right slots show.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Bar {
    pub on: bool,
    pub slots: [Option<BarItem>; 3],
}

/// What a slot can show.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BarItem {
    ChapterTitle,
    ChapterPagesLeft,
    BookTitle,
    Author,
    PagesLeft,
    PageInChapter,
    TimeLeftChapter,
    Percent,
    PageTotal,
    BookPage,
    TimeLeftBook,
    #[serde(rename = "clock_24h")]
    Clock24,
    #[serde(rename = "clock_12h")]
    Clock12,
    Battery,
}
impl BarItem {
    /// Every item, in the order the slot picker lists them.
    pub const ALL: [BarItem; 14] = [
        BarItem::ChapterTitle,
        BarItem::ChapterPagesLeft,
        BarItem::BookTitle,
        BarItem::Author,
        BarItem::PagesLeft,
        BarItem::PageInChapter,
        BarItem::TimeLeftChapter,
        BarItem::Percent,
        BarItem::PageTotal,
        BarItem::BookPage,
        BarItem::TimeLeftBook,
        BarItem::Clock24,
        BarItem::Clock12,
        BarItem::Battery,
    ];

    /// The item's name in the slot picker.
    pub fn label(self) -> &'static str {
        match self {
            BarItem::ChapterTitle => "Chapter title",
            BarItem::ChapterPagesLeft => "Chapter and pages left",
            BarItem::BookTitle => "Book title",
            BarItem::Author => "Author",
            BarItem::PagesLeft => "Pages left in chapter",
            BarItem::PageInChapter => "Page in chapter",
            BarItem::TimeLeftChapter => "Time left in chapter",
            BarItem::Percent => "Percent",
            BarItem::PageTotal => "Page / total",
            BarItem::BookPage => "Book page",
            BarItem::TimeLeftBook => "Time left in book",
            BarItem::Clock24 => "Clock (24 h)",
            BarItem::Clock12 => "Clock (12 h)",
            BarItem::Battery => "Battery",
        }
    }
}

/// Which page numbering the reader uses outside the page bars (Contents,
/// Reader Menu, highlights, search results and return labels).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PageNumbers {
    #[default]
    Screen,
    Book,
}
impl PageNumbers {
    pub const ALL: [PageNumbers; 2] = [PageNumbers::Screen, PageNumbers::Book];
}

/// A thin line across the top or bottom of the page, filled to the book
/// percentage: on the bar's edge towards the text, or in a thin strip of its
/// own when the bar on that side is off.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProgressLine {
    #[default]
    Off,
    Top,
    Bottom,
}

/// White space between the screen edge and the text when that side has
/// neither a bar nor a progress line, in whole millimetres. An enabled bar
/// adds `BAR_MM`; a progress line adds `TICK_MM` with chapter marks, else `LINE_MM`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Margins {
    pub sides: u32,
    pub top: u32,
    pub bottom: u32,
}
impl Default for Margins {
    fn default() -> Self {
        Self { sides: 3, top: 2, bottom: 2 }
    }
}

/// Margins and bar rectangles in pixels for one screen and font size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PageGeometry {
    /// Left and right text margin.
    pub side: i32,
    pub top: i32,
    pub bottom: i32,
    pub top_bar: Option<Rect>,
    pub bottom_bar: Option<Rect>,
    /// The progress line's strip, between the text and its bar. The line
    /// runs along the edge towards the text.
    pub progress_line: Option<Rect>,
}

/// What one side of the page holds besides its margin.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Band {
    bar: bool,
    line: bool,
    /// Chapter marks on a line that is on this side.
    marks: bool,
}
impl Band {
    fn bar_mm(self) -> f32 {
        if self.bar { BAR_MM } else { 0.0 }
    }
    fn line_mm(self) -> f32 {
        match (self.line, self.marks) {
            (false, _) => 0.0,
            (true, true) => TICK_MM,
            (true, false) => LINE_MM,
        }
    }
}

impl PageLayout {
    /// Whether a bar that is on shows `item`.
    pub fn shows(&self, item: BarItem) -> bool {
        [&self.top, &self.bottom].into_iter().any(|bar| bar.on && bar.slots.contains(&Some(item)))
    }
    /// Older settings had a footer toggle and three margin presets.
    /// Later ones hid a progress line whose bar was off (`standalone_line`).
    /// Called once per load, not on every normalize.
    pub fn migrate(&mut self, footer: Option<bool>, margins: Option<usize>) {
        if let Some(on) = footer {
            self.bottom.on = on;
            // Files from before the page layout get the default line.
            if !on && self.progress == ProgressLine::Bottom {
                self.progress = ProgressLine::Off;
            }
        }
        if let Some(preset) = margins {
            self.margins.sides = [4, 7, 10][preset.min(2)];
        }
        if !self.standalone_line {
            let hidden = match self.progress {
                ProgressLine::Off => false,
                ProgressLine::Top => !self.top.on,
                ProgressLine::Bottom => !self.bottom.on,
            };
            if hidden {
                self.progress = ProgressLine::Off;
            }
            self.standalone_line = true;
        }
    }

    /// True when going from `other` to this layout moves the text: margins,
    /// bar toggles, the progress line's side and its chapter marks do; slot
    /// contents don't.
    pub fn moves_text(&self, other: &PageLayout) -> bool {
        self.margins != other.margins || self.moves_fixed(other)
    }

    /// True when going from `other` to this layout moves a fixed page (PDF or
    /// comic): bar toggles, the progress line's side and its chapter marks do;
    /// text margins and slot contents don't.
    pub fn moves_fixed(&self, other: &PageLayout) -> bool {
        self.band(ProgressLine::Top) != other.band(ProgressLine::Top)
            || self.band(ProgressLine::Bottom) != other.band(ProgressLine::Bottom)
    }

    /// What the `Top` or `Bottom` side holds besides its margin.
    fn band(&self, side: ProgressLine) -> Band {
        let bar = if side == ProgressLine::Top { &self.top } else { &self.bottom };
        let line = self.progress == side;
        Band { bar: bar.on, line, marks: line && self.chapter_marks }
    }

    pub fn normalize(&mut self) {
        for m in [&mut self.margins.sides, &mut self.margins.top, &mut self.margins.bottom] {
            *m = (*m).clamp(MIN_MARGIN_MM, MAX_MARGIN_MM);
        }
    }

    /// The text margins and bars on a `width` × `height` screen. The text
    /// column and the bars share their side margins; vertically a margin is
    /// split evenly around its bar.
    pub fn geometry(&self, width: i32, height: i32, dpi: f32, font_px: i32) -> PageGeometry {
        let mm = |v: f32| (v * dpi / 25.4).round() as i32;
        let mut side = mm(self.margins.sides as f32);
        if width > height {
            let column = (font_px as f32 * LANDSCAPE_COLUMN_EM) as i32;
            side = side.max((width - column) / 2);
        }
        self.build_geometry(width, height, dpi, side, self.margins.top, self.margins.bottom)
    }

    /// Geometry for fixed-page formats (PDFs and comics): ignores the
    /// reflowable text margins. A side with no bar and no progress line gets
    /// `0 mm` so the page reaches the screen edge; a side with a bar or
    /// progress line gets a small fixed pad (`MIN_MARGIN_MM`) around it.
    pub fn fixed_geometry(&self, width: i32, height: i32, dpi: f32) -> PageGeometry {
        let mm = |v: f32| (v * dpi / 25.4).round() as i32;
        let side = mm(Margins::default().sides as f32);
        let pad = |which: ProgressLine| {
            let b = self.band(which);
            if b.bar || b.line { MIN_MARGIN_MM } else { 0 }
        };
        self.build_geometry(width, height, dpi, side, pad(ProgressLine::Top), pad(ProgressLine::Bottom))
    }

    fn build_geometry(
        &self,
        width: i32,
        height: i32,
        dpi: f32,
        side: i32,
        top_margin_mm: u32,
        bottom_margin_mm: u32,
    ) -> PageGeometry {
        let mm = |v: f32| (v * dpi / 25.4).round() as i32;
        let column = width - 2 * side;
        // From the screen edge: half the margin, the bar, the line's strip,
        // the other half of the margin, then the content.
        let (top, bottom) = (self.band(ProgressLine::Top), self.band(ProgressLine::Bottom));
        // A band from `from` to `to` mm away from the edge, if it isn't empty.
        let rect = |from: f32, to: f32, at_bottom: bool| {
            let (outer, inner) = (mm(from), mm(to));
            let y = if at_bottom { height - inner } else { outer };
            (inner > outer).then(|| Rect::new(side, y, column, inner - outer))
        };
        let bands = |margin: u32, band: Band, at_bottom: bool| {
            let half = margin as f32 / 2.0;
            let bar_end = half + band.bar_mm();
            (rect(half, bar_end, at_bottom), rect(bar_end, bar_end + band.line_mm(), at_bottom))
        };
        let (top_bar, top_line) = bands(top_margin_mm, top, false);
        let (bottom_bar, bottom_line) = bands(bottom_margin_mm, bottom, true);
        PageGeometry {
            side,
            top: mm(top_margin_mm as f32 + top.bar_mm() + top.line_mm()),
            bottom: mm(bottom_margin_mm as f32 + bottom.bar_mm() + bottom.line_mm()),
            top_bar,
            bottom_bar,
            progress_line: top_line.or(bottom_line),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bars_follow_the_margins_and_text_column() {
        let mut layout = PageLayout::default();
        layout.top.on = true;
        layout.margins = Margins { sides: 4, top: 10, bottom: 2 };
        let g = layout.geometry(1272, 1696, 300.0, 42);
        let mm = |v: f32| (v * 300.0 / 25.4).round() as i32;
        let column = 1272 - 2 * mm(4.0);
        assert_eq!(g.top_bar, Some(Rect::new(mm(4.0), mm(5.0), column, mm(8.0) - mm(5.0))));
        assert_eq!(g.top, mm(13.0));
        // Bottom: half the margin, the bar, the line's strip, the other half.
        let bottom = g.bottom_bar.unwrap();
        assert_eq!((bottom.y, bottom.bottom()), (1696 - mm(4.0), 1696 - mm(1.0)));
        let line = Rect::new(mm(4.0), 1696 - mm(5.2), column, mm(5.2) - mm(4.0));
        assert_eq!(g.progress_line, Some(line), "the line sits between the text and its bar");
        assert_eq!(g.bottom, mm(6.2));
        // Without chapter marks the strip is just the line.
        layout.chapter_marks = false;
        let g = layout.geometry(1272, 1696, 300.0, 42);
        assert_eq!(g.progress_line.map(|r| (r.y, r.bottom())), Some((1696 - mm(4.5), 1696 - mm(4.0))));
        assert_eq!(g.bottom, mm(5.5));
        layout.chapter_marks = true;
        // With its bar off, the line keeps a strip of its own, split by the margin like a bar.
        layout.bottom.on = false;
        let g = layout.geometry(1272, 1696, 300.0, 42);
        assert_eq!((g.bottom, g.bottom_bar), (mm(3.2), None));
        let strip = Rect::new(mm(4.0), 1696 - mm(2.2), 1272 - 2 * mm(4.0), mm(2.2) - mm(1.0));
        assert_eq!(g.progress_line, Some(strip));
        layout.progress = ProgressLine::Off;
        let g = layout.geometry(1272, 1696, 300.0, 42);
        assert_eq!((g.bottom, g.bottom_bar, g.progress_line), (mm(2.0), None, None));
    }

    #[test]
    fn landscape_keeps_a_readable_column() {
        let layout = PageLayout::default();
        // 10 pt (42 px): a 1260 px column, centred; bars span the same column.
        let g = layout.geometry(1696, 1272, 300.0, 42);
        assert_eq!(g.side, 218);
        assert_eq!(g.bottom_bar.map(|r| (r.x, r.w)), Some((218, 1696 - 436)));
        // Large type already makes short lines: the margin wins.
        assert_eq!(layout.geometry(1696, 1272, 300.0, 100).side, 35);
        // A wide side margin is still the minimum.
        let mut wide = layout.clone();
        wide.margins.sides = 20;
        assert_eq!(wide.geometry(1696, 1272, 300.0, 42).side, 236);
    }

    #[test]
    fn old_settings_migrate_and_values_are_clamped() {
        let mut layout = PageLayout::default();
        layout.migrate(Some(false), Some(2));
        assert!(!layout.bottom.on);
        assert_eq!(layout.progress, ProgressLine::Off, "the old footer off had no line");
        assert_eq!(layout.margins.sides, 10);
        layout.migrate(None, Some(0));
        assert_eq!(layout.margins.sides, 4);
        layout.migrate(Some(true), Some(9));
        assert!(layout.bottom.on);
        assert_eq!(layout.margins.sides, 10);
        layout.margins = Margins { sides: 0, top: 99, bottom: 5 };
        layout.normalize();
        assert_eq!(layout.margins, Margins { sides: 2, top: 20, bottom: 5 });
    }

    #[test]
    fn margins_bars_and_a_line_without_its_bar_move_the_text() {
        let base = PageLayout::default();
        let mut slots = base.clone();
        slots.top.slots = [None, Some(BarItem::Battery), None];
        slots.bottom.slots[1] = Some(BarItem::PageTotal);
        assert!(!slots.moves_text(&base), "slot contents keep the layout");
        let no_marks = PageLayout { chapter_marks: false, ..base.clone() };
        assert!(no_marks.moves_text(&base), "ticks need a taller strip");
        let off = PageLayout { progress: ProgressLine::Off, ..base.clone() };
        assert!(!off.moves_text(&PageLayout { chapter_marks: false, ..off.clone() }), "marks without a line");
        let mut bar = base.clone();
        bar.top.on = true;
        assert!(bar.moves_text(&base));
        // The line takes a strip of its own, with or without its bar.
        let mut line_top = base.clone();
        line_top.progress = ProgressLine::Top;
        assert!(line_top.moves_text(&base));
        assert!(base.moves_text(&PageLayout { progress: ProgressLine::Off, ..base.clone() }));
        let mut no_bottom_bar = base.clone();
        no_bottom_bar.bottom.on = false;
        assert!(no_bottom_bar.moves_text(&base));
        assert!(no_bottom_bar.moves_text(&PageLayout { progress: ProgressLine::Off, ..no_bottom_bar.clone() }));
        for change in [|m: &mut Margins| m.sides += 1, |m: &mut Margins| m.top -= 1, |m: &mut Margins| m.bottom += 3] {
            let mut margins = base.clone();
            change(&mut margins.margins);
            assert!(margins.moves_text(&base));
            assert!(!margins.moves_fixed(&base), "fixed pages ignore text margins");
        }
        assert!(bar.moves_fixed(&base));
        assert!(line_top.moves_fixed(&base));
        let labels: std::collections::HashSet<_> = BarItem::ALL.iter().map(|i| i.label()).collect();
        assert_eq!(labels.len(), BarItem::ALL.len(), "every item has its own name");
    }

    #[test]
    fn fixed_geometry_ignores_text_margins_and_keeps_bar_space() {
        let mut layout = PageLayout { margins: Margins { sides: 20, top: 20, bottom: 20 }, ..Default::default() };
        let mm = |v: f32| (v * 300.0 / 25.4).round() as i32;
        let g = layout.fixed_geometry(1272, 1696, 300.0);
        assert_eq!(g.top, 0, "top bar and line are off, so fixed pages reach the top edge");
        assert_eq!(g.top_bar, None);
        assert_eq!(g.side, mm(3.0), "bars use the default side inset, ignoring text side margin");
        assert_eq!(g.bottom, mm(6.2), "enabled bottom bar + progress line keep a small fixed pad");
        let bar = g.bottom_bar.unwrap();
        assert_eq!((bar.y, bar.bottom()), (1696 - mm(4.0), 1696 - mm(1.0)));
        // Landscape doesn't squeeze bars into a text column either.
        assert_eq!(layout.fixed_geometry(1696, 1272, 300.0).side, mm(3.0));
        // With all bars and the progress line off, both top and bottom are 0.
        layout.bottom.on = false;
        layout.progress = ProgressLine::Off;
        let bare = layout.fixed_geometry(1272, 1696, 300.0);
        assert_eq!((bare.top, bare.bottom, bare.bottom_bar, bare.progress_line), (0, 0, None, None));
    }

    #[test]
    fn layout_round_trips_with_readable_names() {
        let mut layout = PageLayout::default();
        layout.top.slots = [Some(BarItem::Clock12), None, Some(BarItem::Battery)];
        layout.progress = ProgressLine::Top;
        let json = serde_json::to_string(&layout).unwrap();
        assert!(json.contains(r#""clock_12h""#) && json.contains(r#""progress":"top""#), "{json}");
        assert_eq!(serde_json::from_str::<PageLayout>(&json).unwrap(), layout);
        let partial: PageLayout = serde_json::from_str(r#"{"margins":{"top":9}}"#).unwrap();
        assert_eq!(partial.margins, Margins { sides: 3, top: 9, bottom: 2 });
        assert!(partial.chapter_marks, "marks are on unless saved off");
        let off: PageLayout = serde_json::from_str(r#"{"chapter_marks":false}"#).unwrap();
        assert!(!off.chapter_marks);
        assert!(partial.bottom.on);
        // Saved before lines could stand alone: a line on a bar that is off
        // was hidden, and stays so. Once migrated, a standalone line is kept.
        let mut hidden: PageLayout = serde_json::from_str(r#"{"bottom":{"on":false},"progress":"bottom"}"#).unwrap();
        let mut shown: PageLayout = serde_json::from_str(r#"{"top":{"on":true},"progress":"top"}"#).unwrap();
        hidden.migrate(None, None);
        shown.migrate(None, None);
        assert_eq!((hidden.progress, shown.progress), (ProgressLine::Off, ProgressLine::Top));
        assert!(hidden.standalone_line && shown.standalone_line);
        let standalone = PageLayout { bottom: Bar::default(), ..PageLayout::default() };
        let mut restored: PageLayout = serde_json::from_str(&serde_json::to_string(&standalone).unwrap()).unwrap();
        restored.migrate(None, None);
        assert_eq!(restored, standalone);
    }
}
