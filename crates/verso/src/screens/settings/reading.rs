//! Settings → Reading: tap zones with a picture of them, the page buttons
//! (on Kindles with buttons), the bookmark corner, KOReader's progress and
//! confirming exit.
use crate::geom::Rect;
use crate::gfx::{HAlign, TextRenderer};
use crate::screens::{Action, EventCx};
use crate::store::{Settings, Store, TapZones};
use crate::ui::theme::{INK2, Theme};
use crate::ui::widget::DrawCx;

use super::model::{Page, Row, RowEvent, RowId, Section};
use super::{PageId, draw_zones, join, save};

const ZONE_NAMES: [&str; 3] = ["Standard", "Left-handed", "Halves"];

/// The note beside the picture.
fn zones_note(zones: TapZones) -> String {
    let note = match zones {
        TapZones::Standard => "Tap the left side to go back and anywhere else to go forward.",
        TapZones::Mirrored => "Tap the right side to go back and anywhere else to go forward.",
        TapZones::Halves => "Tap the left half to go back and the right half to go forward.",
    };
    format!("{note}\n\nTap the middle for the menu. Swiping left or right also turns pages.")
}

fn zones_index(zones: TapZones) -> usize {
    TapZones::ALL.iter().position(|&z| z == zones).unwrap_or(0)
}

pub(super) fn summary(s: &Settings) -> String {
    join(&[
        Some(format!("{} tap zones", ZONE_NAMES[zones_index(s.tap_zones)])),
        s.bookmark_corner.then(|| "bookmark corner".into()),
        s.koreader_progress.then(|| "KOReader check".into()),
        s.confirm_exit.then(|| "exit confirmation".into()),
    ])
}

pub(super) struct ReadingPage {
    store: Store,
    /// The whole screen, whose shape the picture takes.
    screen: Rect,
}

impl ReadingPage {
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

fn note_height(t: &Theme, text: &mut TextRenderer, note: &str, w: i32) -> i32 {
    text.measure(note, t.small.gray(INK2), Some(w as f32)).1.ceil() as i32
}

impl Page for ReadingPage {
    fn id(&self) -> PageId {
        PageId::Reading
    }

    fn sections(&self) -> Vec<Section> {
        let s = self.store.settings();
        let mut switches = Vec::new();
        if self.store.has_page_buttons() {
            switches.push(
                Row::switch("swap", "Swap page buttons", s.swap_page_buttons)
                    .note("Each button turns the other way.")
                    .keywords(&["reverse", "keys"]),
            );
        }
        switches.push(
            Row::switch("corner", "Tap the top-right corner to bookmark", s.bookmark_corner)
                .note("Tap it again to remove the bookmark."),
        );
        switches.push(
            Row::switch("koreader", "Check KOReader progress", s.koreader_progress)
                .note("When you open a book, offer KOReader’s newer position.")
                .keywords(&["sync", "position"]),
        );
        switches.push(
            Row::switch("confirm_exit", "Confirm before exiting", s.confirm_exit)
                .note("Ask before closing Verso, and whether to stop SSH if it’s running.")
                .keywords(&["quit", "close", "ssh"]),
        );
        vec![
            Section::new(vec![
                Row::choice("zones", "Tap zones", ZONE_NAMES.to_vec(), Some(zones_index(s.tap_zones))).keywords(&[
                    "touch",
                    "turn pages",
                    "left-handed",
                ]),
                Row::custom("zones_picture", ""),
            ]),
            Section::new(switches),
        ]
    }

    fn on_row(&mut self, id: RowId, event: RowEvent, cx: &mut EventCx) -> Action {
        let store = &self.store;
        match (id, event) {
            ("zones", RowEvent::Choose(i)) => save(store, cx, "tap zones", |s| s.tap_zones = TapZones::ALL[i]),
            ("swap", RowEvent::Switch(on)) => save(store, cx, "the page buttons", |s| s.swap_page_buttons = on),
            ("corner", RowEvent::Switch(on)) => save(store, cx, "the corner tap", |s| s.bookmark_corner = on),
            ("koreader", RowEvent::Switch(on)) => save(store, cx, "KOReader progress", |s| s.koreader_progress = on),
            ("confirm_exit", RowEvent::Switch(on)) => save(store, cx, "exit confirmation", |s| s.confirm_exit = on),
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

#[cfg(test)]
mod tests {
    use super::super::screen::SettingsPage;
    use super::super::screen::tests::{draw, tap};
    use super::*;

    #[test]
    fn rows_save_and_swap_shows_with_page_buttons() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::at(dir.path().join("data"));
        let (t, screen) = (Theme::for_dpi(300), Rect::new(0, 0, 1272, 1696));
        let mut page = SettingsPage::new(&t, screen, store.clone(), ReadingPage::new(screen, store.clone()));
        draw(&mut page, &t, screen);
        assert!(!page.row_ids().contains(&"swap"));
        for on in [false, true] {
            let koreader = page.control("koreader");
            tap(&mut page, &t, screen, koreader);
            assert_eq!(store.settings().koreader_progress, on);
            draw(&mut page, &t, screen);
        }
        let confirm = page.control("confirm_exit");
        tap(&mut page, &t, screen, confirm);
        assert!(store.settings().confirm_exit);
        let left_handed = page.control("zones").columns(3, 0)[1];
        tap(&mut page, &t, screen, left_handed);
        assert_eq!(store.settings().tap_zones, TapZones::Mirrored);
        let buttons = store.clone().with_page_buttons(true);
        let mut page = SettingsPage::new(&t, screen, buttons.clone(), ReadingPage::new(screen, buttons));
        draw(&mut page, &t, screen);
        let swap = page.control("swap");
        tap(&mut page, &t, screen, swap);
        assert!(store.settings().swap_page_buttons);
    }
}
