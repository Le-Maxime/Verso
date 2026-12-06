//! Settings → Reading: links to Text, Page layout, Page numbers, Tap zones
//! and Highlights, the page buttons (on Kindles with buttons), KOReader's
//! progress and Keyboard layouts; plus the Page numbers, Tap zones, Highlights
//! and Keyboard layouts pages.
use crate::annotations::{Color, Style};
use crate::geom::Rect;
use crate::gfx::{HAlign, TextRenderer};
use crate::page_layout::PageNumbers;
use crate::screens::{Action, EventCx};
use crate::store::{Settings, Store, TapZones};
use crate::ui::theme::{INK2, Theme};
use crate::ui::widget::DrawCx;
use crate::ui::widgets::{KeyboardLayout, fix_keyboard_layouts};

use super::model::{Page, Row, RowEvent, RowId, Section};
use super::{Env, PageId, draw_zones, join, save};

const ZONE_NAMES: [&str; 3] = ["Standard", "Left-handed", "Halves"];
const PAGE_NUMBER_NAMES: [&str; 2] = ["Screen pages", "Book pages"];

fn page_numbers_index(mode: PageNumbers) -> usize {
    PageNumbers::ALL.iter().position(|&m| m == mode).unwrap_or(0)
}

/// The note beside the tap-zones picture.
fn zones_note(zones: TapZones) -> String {
    let note = match zones {
        TapZones::Standard => "Tap the left side to go back and anywhere else to go forward.",
        TapZones::Mirrored => "Tap the right side to go back and anywhere else to go forward.",
        TapZones::Halves => "Tap the left half to go back and the right half to go forward.",
    };
    format!("{note} Swiping left or right also turns pages. Tap the middle for the Reader Menu.")
}

fn zones_index(zones: TapZones) -> usize {
    TapZones::ALL.iter().position(|&z| z == zones).unwrap_or(0)
}

pub(super) fn tap_zones_summary(s: &Settings) -> String {
    ZONE_NAMES[zones_index(s.tap_zones)].into()
}

pub(super) fn page_numbers_summary(s: &Settings) -> String {
    PAGE_NUMBER_NAMES[page_numbers_index(s.page_numbers())].into()
}

pub(super) fn summary(s: &Settings) -> String {
    join(&[
        Some(format!("{} {} pt", s.typography.font, s.typography.size_pt.round() as i32)),
        Some(format!("{} tap zones", ZONE_NAMES[zones_index(s.tap_zones)])),
        s.bookmark_corner.then(|| "bookmark corner".into()),
        s.koreader_progress.then(|| "KOReader check".into()),
    ])
}

pub(super) struct ReadingPage {
    env: Env,
}

impl ReadingPage {
    pub(super) fn new(env: Env) -> Self {
        Self { env }
    }
}

impl Page for ReadingPage {
    fn id(&self) -> PageId {
        PageId::Reading
    }

    fn sections(&self) -> Vec<Section> {
        let store = &self.env.store;
        let s = store.settings();
        let mut switches = Vec::new();
        if store.has_page_buttons() {
            switches.push(
                Row::switch("swap", "Swap page buttons", s.swap_page_buttons)
                    .note("Each button turns the other way.")
                    .keywords(&["reverse", "keys"]),
            );
        }
        switches.push(
            Row::switch("koreader", "Check KOReader progress", s.koreader_progress)
                .note("When you open a book, offer KOReader’s newer position.")
                .keywords(&["sync", "position"]),
        );
        switches.push(
            Row::link("keyboard", PageId::KeyboardLayouts.title())
                .value(PageId::KeyboardLayouts.summary(store))
                .keywords(&["language", "typing", "russian", "danish"])
                .opens(PageId::KeyboardLayouts),
        );
        vec![
            Section::new(vec![
                Row::link("text", PageId::Text.title()).value(PageId::Text.summary(store)).opens(PageId::Text),
                Row::link("page_layout", PageId::PageLayout.title())
                    .value(PageId::PageLayout.summary(store))
                    .opens(PageId::PageLayout),
                Row::link("page_numbers", PageId::PageNumbers.title())
                    .value(PageId::PageNumbers.summary(store))
                    .opens(PageId::PageNumbers),
                Row::link("tap_zones", PageId::TapZones.title())
                    .value(PageId::TapZones.summary(store))
                    .opens(PageId::TapZones),
                Row::link("highlights", PageId::Highlights.title())
                    .value(PageId::Highlights.summary(store))
                    .opens(PageId::Highlights),
            ]),
            Section::new(switches),
        ]
    }

    fn on_row(&mut self, id: RowId, event: RowEvent, cx: &mut EventCx) -> Action {
        let store = &self.env.store;
        match (id, event) {
            ("text", RowEvent::Tap) => return Action::Push(PageId::Text.open(cx.theme, cx.screen, &self.env)),
            ("page_layout", RowEvent::Tap) => {
                return Action::Push(PageId::PageLayout.open(cx.theme, cx.screen, &self.env));
            }
            ("page_numbers", RowEvent::Tap) => {
                return Action::Push(PageId::PageNumbers.open(cx.theme, cx.screen, &self.env));
            }
            ("tap_zones", RowEvent::Tap) => {
                return Action::Push(PageId::TapZones.open(cx.theme, cx.screen, &self.env));
            }
            ("highlights", RowEvent::Tap) => {
                return Action::Push(PageId::Highlights.open(cx.theme, cx.screen, &self.env));
            }
            ("swap", RowEvent::Switch(on)) => save(store, cx, "the page buttons", |s| s.swap_page_buttons = on),
            ("koreader", RowEvent::Switch(on)) => save(store, cx, "KOReader progress", |s| s.koreader_progress = on),
            ("keyboard", RowEvent::Tap) => {
                return Action::Push(PageId::KeyboardLayouts.open(cx.theme, cx.screen, &self.env));
            }
            _ => false,
        };
        Action::None
    }
}

/// Settings → Reading → Page numbers: Screen pages or Book pages.
pub(super) struct PageNumbersPage {
    store: Store,
}

impl PageNumbersPage {
    pub(super) fn new(store: Store) -> Self {
        Self { store }
    }
}

impl Page for PageNumbersPage {
    fn id(&self) -> PageId {
        PageId::PageNumbers
    }

    fn sections(&self) -> Vec<Section> {
        let s = self.store.settings();
        vec![Section::new(vec![
            Row::choice(
                "page_numbers",
                "Page numbers",
                PAGE_NUMBER_NAMES.to_vec(),
                Some(page_numbers_index(s.page_numbers())),
            )
            .note(
                "Used in Contents, the Reader Menu, and the lists of highlights and search results. \
                 Book pages are the publisher’s when the book has them.",
            )
            .keywords(&["book page", "publisher", "real pages", "numbering"]),
        ])]
    }

    fn on_row(&mut self, id: RowId, event: RowEvent, cx: &mut EventCx) -> Action {
        if let ("page_numbers", RowEvent::Choose(i)) = (id, event) {
            save(&self.store, cx, "page numbers", |s| s.page_numbers = Some(PageNumbers::ALL[i]));
        }
        Action::None
    }
}

/// Settings → Reading → Tap zones: tap zone layout with a live picture of the
/// page and the top-right bookmark corner switch.
pub(super) struct TapZonesPage {
    store: Store,
    /// The whole screen, whose shape the picture takes.
    screen: Rect,
}

impl TapZonesPage {
    pub(super) fn new(screen: Rect, store: Store) -> Self {
        Self { store, screen }
    }

    /// The picture's size: a page shaped like the screen, a quarter of the
    /// screen's height (20–32 mm), and no wider than `w`.
    fn picture(&self, t: &Theme, w: i32) -> (i32, i32) {
        let s = self.screen;
        let h = (s.h / 4).clamp(t.mm(20.0), t.mm(32.0));
        let pw = (h * s.w / s.h.max(1)).min(w);
        (pw, pw * s.h / s.w.max(1))
    }

    /// The picture and its note in `rect`: the note beside it where it
    /// keeps 40 mm, else below it.
    fn zones_layout(&self, t: &Theme, text: &mut TextRenderer, rect: Rect) -> (Rect, Rect) {
        let (pw, ph) = self.picture(t, rect.w);
        let picture = Rect::new(rect.x, rect.y, pw, ph);
        let gap = t.mm(5.0);
        let note_h = |text: &mut TextRenderer, w: i32| {
            TapZones::ALL.iter().map(|&z| note_height(t, text, &zones_note(z), w)).max().unwrap_or(0)
        };
        let beside = rect.w - pw - gap;
        if beside >= t.mm(40.0) {
            (picture, Rect::new(picture.right() + gap, rect.y, beside, note_h(text, beside)))
        } else {
            let y = picture.bottom() + t.mm(3.0);
            (picture, Rect::new(rect.x, y, rect.w, note_h(text, rect.w)))
        }
    }
}

impl Page for TapZonesPage {
    fn id(&self) -> PageId {
        PageId::TapZones
    }

    fn sections(&self) -> Vec<Section> {
        let s = self.store.settings();
        vec![
            Section::new(vec![
                Row::choice("zones", "Tap zones", ZONE_NAMES.to_vec(), Some(zones_index(s.tap_zones))).keywords(&[
                    "touch",
                    "turn pages",
                    "left-handed",
                ]),
                Row::custom("zones_picture", ""),
            ]),
            Section::new(vec![
                Row::switch("corner", "Tap the top-right corner to bookmark", s.bookmark_corner)
                    .keywords(&["remove bookmark"]),
            ]),
        ]
    }

    fn on_row(&mut self, id: RowId, event: RowEvent, cx: &mut EventCx) -> Action {
        match (id, event) {
            ("zones", RowEvent::Choose(i)) => save(&self.store, cx, "tap zones", |s| s.tap_zones = TapZones::ALL[i]),
            ("corner", RowEvent::Switch(on)) => save(&self.store, cx, "the corner tap", |s| s.bookmark_corner = on),
            _ => false,
        };
        Action::None
    }

    fn custom_height(&self, _id: RowId, w: i32, t: &Theme, text: &mut TextRenderer) -> i32 {
        let (picture, note) = self.zones_layout(t, text, Rect::new(0, 0, w, 0));
        picture.bottom().max(note.bottom())
    }

    fn draw_custom(&mut self, _id: RowId, rect: Rect, cx: &mut DrawCx) {
        let t = cx.theme;
        let s = self.store.settings();
        let (picture, note) = self.zones_layout(t, cx.text, rect);
        // The corner square at the picture's scale.
        let corner = s.bookmark_corner.then(|| t.mm(crate::reader::BOOKMARK_CORNER_MM) * picture.w / self.screen.w);
        draw_zones(cx, picture, s.tap_zones, corner, None);
        cx.paragraph(&zones_note(s.tap_zones), t.small.gray(INK2), note, HAlign::Left);
    }
}

/// Whether highlights show their colours: only colour screens pick one.
pub(super) fn colour_screen(store: &Store) -> bool {
    store.color_mode() == crate::gfx::ColorMode::Color32
}

/// What Highlight saves with: "Underline · Blue", or the style alone where
/// colours don't show.
pub(super) fn highlights_summary(s: &Settings, colour: bool) -> String {
    let mark = s.highlight;
    join(&[Some(mark.style.name().into()), colour.then(|| mark.color.name().into())])
}

/// Settings → Reading → Highlights: the style and, on colour screens, the
/// colour that Highlight saves with (`Settings::highlight`), which picking
/// in a highlight's details also changes.
pub(super) struct HighlightsPage {
    store: Store,
}

impl HighlightsPage {
    pub(super) fn new(store: Store) -> Self {
        Self { store }
    }
}

impl Page for HighlightsPage {
    fn id(&self) -> PageId {
        PageId::Highlights
    }

    fn sections(&self) -> Vec<Section> {
        let mark = self.store.settings().highlight;
        let styles = Style::ALL.map(Style::name).to_vec();
        let mut rows = vec![
            Row::choice("style", "Style", styles, Style::ALL.iter().position(|&s| s == mark.style))
                .keywords(&["underline", "strikethrough"]),
        ];
        if colour_screen(&self.store) {
            let colours = Color::ALL.map(Color::name).to_vec();
            rows.push(
                Row::choice("color", "Colour", colours, Color::ALL.iter().position(|&c| c == mark.color))
                    .swatches(Color::ALL.map(Color::tint))
                    .keywords(&["color"]),
            );
        }
        let note = if rows.len() > 1 {
            "Highlight saves new highlights in this style and colour. Picking a style or colour in a highlight’s details, or by long-pressing Highlight, also changes them here."
        } else {
            "Highlight saves new highlights in this style. Picking a style in a highlight’s details, or by long-pressing Highlight, also changes it here."
        };
        rows.push(Row::text("highlights_note", note));
        vec![Section::new(rows)]
    }

    fn on_row(&mut self, id: RowId, event: RowEvent, cx: &mut EventCx) -> Action {
        match (id, event) {
            ("style", RowEvent::Choose(i)) => {
                save(&self.store, cx, "the highlight style", |s| s.highlight.style = Style::ALL[i])
            }
            ("color", RowEvent::Choose(i)) => {
                save(&self.store, cx, "the highlight colour", |s| s.highlight.color = Color::ALL[i])
            }
            _ => false,
        };
        Action::None
    }
}

/// The layouts' names, in the keyboard's order.
pub(super) fn keyboard_summary(s: &Settings) -> String {
    s.keyboard_layouts.iter().map(|l| l.name()).collect::<Vec<_>>().join(", ")
}

/// Settings → Reading → Keyboard layouts: a switch per layout. The last
/// one on can't be switched off.
pub(super) struct KeyboardLayoutsPage {
    store: Store,
}

impl KeyboardLayoutsPage {
    pub(super) fn new(store: Store) -> Self {
        Self { store }
    }
}

/// A layout's row.
fn layout_row(layout: KeyboardLayout) -> RowId {
    match layout {
        KeyboardLayout::En => "en",
        KeyboardLayout::De => "de",
        KeyboardLayout::Da => "da",
        KeyboardLayout::No => "no",
        KeyboardLayout::Sv => "sv",
        KeyboardLayout::Ru => "ru",
        KeyboardLayout::Uk => "uk",
    }
}

impl Page for KeyboardLayoutsPage {
    fn id(&self) -> PageId {
        PageId::KeyboardLayouts
    }

    fn sections(&self) -> Vec<Section> {
        let on = self.store.settings().keyboard_layouts;
        let mut rows: Vec<_> = KeyboardLayout::ALL
            .into_iter()
            .map(|layout| {
                let enabled = on.contains(&layout);
                Row::switch(layout_row(layout), layout.name(), enabled)
                    .enabled(!(enabled && on.len() == 1))
                    .keywords(&["keyboard", "layout", "language"])
            })
            .collect();
        rows.push(Row::text(
            "keyboard_note",
            "With more than one on, the globe key on the keyboard switches between them.",
        ));
        vec![Section::new(rows)]
    }

    fn on_row(&mut self, id: RowId, event: RowEvent, cx: &mut EventCx) -> Action {
        let layout = KeyboardLayout::ALL.into_iter().find(|&l| layout_row(l) == id);
        if let (Some(layout), RowEvent::Switch(on)) = (layout, event) {
            save(&self.store, cx, "keyboard layouts", |s| {
                let others = s.keyboard_layouts.iter().copied().filter(|&l| l != layout);
                let chosen: Vec<_> = others.chain(on.then_some(layout)).collect();
                if !chosen.is_empty() {
                    s.keyboard_layouts = fix_keyboard_layouts(chosen);
                }
            });
        }
        Action::None
    }
}

fn note_height(t: &Theme, text: &mut TextRenderer, note: &str, w: i32) -> i32 {
    text.measure(note, t.small.gray(INK2), Some(w as f32)).1.ceil() as i32
}

#[cfg(test)]
mod tests {
    use super::super::screen::SettingsPage;
    use super::super::screen::tests::{draw, env, tap};
    use super::*;

    #[test]
    fn rows_save_and_swap_shows_with_page_buttons() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::at(dir.path().join("data"));
        let (t, screen) = (Theme::for_dpi(300), Rect::new(0, 0, 1272, 1696));
        let mut page = SettingsPage::new(&t, screen, store.clone(), ReadingPage::new(env(&store)));
        draw(&mut page, &t, screen);
        assert!(!page.row_ids().contains(&"swap"));
        for on in [false, true] {
            let koreader = page.control("koreader");
            tap(&mut page, &t, screen, koreader);
            assert_eq!(store.settings().koreader_progress, on);
            draw(&mut page, &t, screen);
        }
        let mut numbers = SettingsPage::new(&t, screen, store.clone(), PageNumbersPage::new(store.clone()));
        draw(&mut numbers, &t, screen);
        let book = numbers.control("page_numbers").columns(2, 0)[1];
        tap(&mut numbers, &t, screen, book);
        assert_eq!(store.settings().page_numbers(), PageNumbers::Book);
        let buttons = store.clone().with_page_buttons(true);
        let mut page = SettingsPage::new(&t, screen, buttons.clone(), ReadingPage::new(env(&buttons)));
        draw(&mut page, &t, screen);
        let swap = page.control("swap");
        tap(&mut page, &t, screen, swap);
        assert!(store.settings().swap_page_buttons);

        let mut zones = SettingsPage::new(&t, screen, store.clone(), TapZonesPage::new(screen, store.clone()));
        draw(&mut zones, &t, screen);
        let left_handed = zones.control("zones").columns(3, 0)[1];
        tap(&mut zones, &t, screen, left_handed);
        assert_eq!(store.settings().tap_zones, TapZones::Mirrored);
        let corner = zones.control("corner");
        tap(&mut zones, &t, screen, corner);
        assert!(!store.settings().bookmark_corner);
    }

    /// Choosing saves the default at once; the colour row is there only on
    /// colour screens.
    #[test]
    fn highlights_save_the_default_and_the_colour_row_shows_only_on_colour_screens() {
        use crate::annotations::Mark;
        let dir = tempfile::tempdir().unwrap();
        let gray = Store::at(dir.path().join("data"));
        let colour = gray.clone().with_color(crate::gfx::ColorMode::Color32);
        let (t, screen) = (Theme::for_dpi(300), Rect::new(0, 0, 1272, 1696));
        let mut page = SettingsPage::new(&t, screen, colour.clone(), HighlightsPage::new(colour.clone()));
        draw(&mut page, &t, screen);
        let underline = page.control("style").columns(3, 0)[1];
        tap(&mut page, &t, screen, underline);
        draw(&mut page, &t, screen);
        let blue = page.control("color").columns(5, 0)[2];
        tap(&mut page, &t, screen, blue);
        assert_eq!(colour.settings().highlight, Mark { style: Style::Underline, color: Color::Blue });
        let page = SettingsPage::new(&t, screen, gray.clone(), HighlightsPage::new(gray));
        assert!(!page.row_ids().contains(&"color"));
    }

    #[test]
    fn keyboard_layouts_switch_and_the_last_stays_on() {
        use KeyboardLayout::{Da, En};
        let dir = tempfile::tempdir().unwrap();
        let store = Store::at(dir.path().join("data"));
        let (t, screen) = (Theme::for_dpi(300), Rect::new(0, 0, 1272, 1696));
        let mut page = SettingsPage::new(&t, screen, store.clone(), KeyboardLayoutsPage::new(store.clone()));
        draw(&mut page, &t, screen);
        let mut flip = |id| {
            let at = page.control(id);
            tap(&mut page, &t, screen, at);
            draw(&mut page, &t, screen);
            store.settings().keyboard_layouts
        };
        assert_eq!(flip("da"), [En, Da]);
        assert_eq!(flip("en"), [Da]);
        assert_eq!(flip("da"), [Da], "the last one on can't go");
        assert_eq!(PageId::KeyboardLayouts.summary(&store), "Dansk");
    }
}
