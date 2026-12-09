//! Settings → Display: orientation (the rotation picker, and Auto-rotate's
//! four modes on Kindles with a motion sensor), the full page refresh, Page turn animation
//! (on Kindles whose display can), and the Interface
//! (font, Dark mode, Top Drawer) and Sleep screen pages.
use crate::geom::{Point, Rect};
use crate::gfx::{HAlign, TextRenderer};
use crate::platform::Orientation;
use crate::screens::{Action, EventCx};
use crate::store::{AutoRotate, Settings, Store};
use crate::ui::gesture::Gesture;
use crate::ui::theme::{INK2, Theme};
use crate::ui::widget::DrawCx;
use crate::ui::widgets::{RotationPicker, rotation_picker};

use super::layout::{LABEL_MM, NOTE_GAP_MM};
use super::model::{Page, Row, RowEvent, RowId, Section};
use super::{Env, PageId, join, save};

/// Full-flash intervals offered (0 = never).
const FLASH_CHOICES: [u32; 4] = [1, 6, 12, 0];

/// The offered choice closest to `every`, for hand-edited settings.
fn flash_choice(every: u32) -> usize {
    if every == 0 {
        return FLASH_CHOICES.len() - 1;
    }
    (0..FLASH_CHOICES.len() - 1).min_by_key(|&i| FLASH_CHOICES[i].abs_diff(every)).unwrap_or(1)
}

pub(super) fn summary(s: &Settings, store: &Store) -> String {
    let orientation = if s.auto_rotate.is_on() && store.has_accelerometer() {
        match s.auto_rotate {
            AutoRotate::Portrait => "Auto-rotate in portrait",
            AutoRotate::Landscape => "Auto-rotate in landscape",
            _ => "Auto-rotate",
        }
    } else {
        match store.orientation() {
            Orientation::Portrait => "Portrait",
            Orientation::Landscape => "Landscape",
            Orientation::PortraitFlipped => "Portrait upside down",
            Orientation::LandscapeFlipped => "Landscape upside down",
        }
    };
    let refresh = match FLASH_CHOICES[flash_choice(s.page_flash)] {
        0 => "no full refresh".into(),
        1 => "full refresh every page".into(),
        n => format!("full refresh every {n} pages"),
    };
    join(&[Some(orientation.into()), Some(refresh), s.dark_mode.then(|| "dark mode".into())])
}

pub(super) struct DisplayPage {
    env: Env,
    /// Orientation: the edge tapped becomes the top.
    rotation: RotationPicker,
}

impl DisplayPage {
    pub(super) fn new(env: Env) -> Self {
        let rotation = RotationPicker::new(env.store.orientation());
        Self { env, rotation }
    }

    /// The orientation row: its label and note on the left, the picker on
    /// the right, beside them rather than below (6" screens have no height
    /// to spare). The note's area.
    fn orientation_layout(t: &Theme, text: &mut TextRenderer, rect: Rect) -> (Rect, Rect) {
        let (w, h) = RotationPicker::size(t);
        let text_w = rect.w - w - t.mm(3.0);
        let hint_h = text.measure(&rotation_picker::hint(), t.small.gray(INK2), Some(text_w as f32)).1.ceil() as i32;
        let note = Rect::new(rect.x, rect.y + t.mm(LABEL_MM + NOTE_GAP_MM), text_w, hint_h);
        let picker = Rect::new(rect.right() - w, rect.y, w, h);
        (picker, note)
    }
}

impl Page for DisplayPage {
    fn id(&self) -> PageId {
        PageId::Display
    }

    fn sections(&self) -> Vec<Section> {
        let store = &self.env.store;
        let s = store.settings();
        let mut orientation =
            vec![Row::custom("orientation", "Orientation").keywords(["rotate", "landscape", "portrait"])];
        if store.has_accelerometer() {
            let selected = AutoRotate::ALL.iter().position(|&m| m == s.auto_rotate);
            orientation.push(
                Row::choice(
                    "auto_rotate",
                    &rotation_picker::auto(),
                    AutoRotate::ALL.map(AutoRotate::label).to_vec(),
                    selected,
                )
                .proportional()
                .note("Portrait and Landscape keep that shape and only turn upside down.")
                .keywords(["sensor", "orientation", "portrait", "landscape", "lock"]),
            );
        }
        let mut refresh = vec![
            Row::choice(
                "flash",
                "Full page refresh",
                vec!["Every page", "Every 6", "Every 12", "Never"],
                Some(flash_choice(s.page_flash)),
            )
            .note("Clears ghosting. Chapters and pictures always flash.")
            .keywords(["ghosting", "flash"]),
        ];
        if store.has_page_animation() {
            refresh.push(
                Row::switch("page_animation", "Page turn animation", s.page_animation)
                    .note("A swipe across the page as it turns.")
                    .keywords(["animation", "swipe", "page turn"]),
            );
        }
        vec![
            Section::new(orientation),
            Section::new(refresh),
            Section::new(vec![
                super::interface::link(store, "interface", PageId::Interface),
                Row::link("sleep", PageId::SleepScreen.title())
                    .value(PageId::SleepScreen.summary(store))
                    .opens(PageId::SleepScreen),
            ]),
        ]
    }

    fn on_row(&mut self, id: RowId, event: RowEvent, cx: &mut EventCx) -> Action {
        let store = &self.env.store;
        match (id, event) {
            ("flash", RowEvent::Choose(i)) => {
                save(store, cx, "page refresh", |s| s.page_flash = FLASH_CHOICES[i]);
            }
            ("page_animation", RowEvent::Switch(on)) => {
                save(store, cx, "page turn animation", |s| s.page_animation = on);
            }
            ("auto_rotate", RowEvent::Choose(i)) => {
                // Off locks the screen where it is now.
                let (mode, shown) = (AutoRotate::ALL[i], store.orientation());
                let saved = save(store, cx, "auto-rotate", |s| {
                    s.auto_rotate = mode;
                    if !mode.is_on() {
                        s.orientation = shown;
                    }
                });
                return if saved { Action::AutoRotate(mode) } else { Action::None };
            }
            ("interface", RowEvent::Tap) => {
                return Action::Push(PageId::Interface.open(cx.theme, cx.screen, &self.env));
            }
            ("sleep", RowEvent::Tap) => return Action::Push(PageId::SleepScreen.open(cx.theme, cx.screen, &self.env)),
            _ => {}
        }
        Action::None
    }

    fn custom_height(&self, _id: RowId, w: i32, t: &Theme, text: &mut TextRenderer) -> i32 {
        let (picker, note) = Self::orientation_layout(t, text, Rect::new(0, 0, w, 0));
        picker.bottom().max(note.bottom())
    }

    fn draw_custom(&mut self, _id: RowId, rect: Rect, cx: &mut DrawCx) {
        let t = cx.theme;
        let (picker, note) = Self::orientation_layout(t, cx.text, rect);
        cx.section_label("Orientation", Rect::new(rect.x, rect.y, note.w, t.mm(LABEL_MM)));
        cx.paragraph(&rotation_picker::hint(), t.small.gray(INK2), note, HAlign::Left);
        self.rotation.orientation = self.env.store.orientation();
        self.rotation.place(Point::new(picker.x, picker.y), t);
        self.rotation.draw(cx);
    }

    fn custom_pressed(&self) -> u32 {
        self.rotation.pressed().map_or(0, |edge| edge as u32 + 1)
    }

    /// An arrow locks the screen that way, ▲ too while auto-rotate is on.
    fn custom_gesture(&mut self, _id: RowId, _rect: Rect, g: &Gesture, cx: &mut EventCx) -> Action {
        let store = &self.env.store;
        let auto = store.has_accelerometer() && store.settings().auto_rotate.is_on();
        if let Some(orientation) = self.rotation.on_gesture(g)
            && (orientation != self.rotation.orientation || auto)
            && save(store, cx, "orientation", |s| {
                s.orientation = orientation;
                s.auto_rotate = AutoRotate::Off;
            })
        {
            return Action::Orientation(orientation);
        }
        Action::None
    }
}

#[cfg(test)]
mod tests {
    use super::super::screen::SettingsPage;
    use super::super::screen::tests::{draw, env, tap};
    use super::*;
    use crate::platform::Edge;

    #[test]
    fn rotation_picker_saves_and_turns_the_screen() {
        use crate::platform::Orientation::*;
        let dir = tempfile::tempdir().unwrap();
        let store = Store::at(dir.path().join("data"));
        let (t, screen) = (Theme::for_dpi(300), Rect::new(0, 0, 1272, 1696));
        let mut page = SettingsPage::new(&t, screen, store.clone(), DisplayPage::new(env(&store)));
        draw(&mut page, &t, screen);
        let turned = |page: &mut SettingsPage<DisplayPage>, edge| {
            let arrow = page.page.rotation.arrow_rect(edge);
            match tap(page, &t, screen, arrow).0 {
                Action::Orientation(o) => Some(o),
                _ => None,
            }
        };
        // ▲ is the way it is already: nothing to save.
        assert_eq!(turned(&mut page, Edge::Top), None);
        assert_eq!(turned(&mut page, Edge::Left), Some(Landscape));
        assert_eq!(store.settings().orientation, Landscape);
        assert!(!page.row_ids().contains(&"auto_rotate"), "no sensor, no auto-rotate");
        assert!(!page.row_ids().contains(&"page_animation"), "no animating display, no switch");
        // With the sensor: auto-rotate turned the screen without saving, and
        // switching it off saves where it is.
        let store = store.with_accelerometer(true).with_page_animation(true);
        store.update_settings(|s| (s.orientation, s.auto_rotate) = (Portrait, AutoRotate::All)).unwrap();
        store.set_orientation_shown(PortraitFlipped);
        assert!(summary(&store.settings(), &store).starts_with("Auto-rotate · "));
        let mut page = SettingsPage::new(&t, screen, store.clone(), DisplayPage::new(env(&store)));
        draw(&mut page, &t, screen);
        assert_eq!(page.page.rotation.orientation, PortraitFlipped, "▲ is the way it's shown");
        let off = page.control("auto_rotate").columns(AutoRotate::ALL.len(), 0)[0];
        assert!(matches!(tap(&mut page, &t, screen, off).0, Action::AutoRotate(AutoRotate::Off)));
        let settings = store.settings();
        assert_eq!((settings.auto_rotate, settings.orientation), (AutoRotate::Off, PortraitFlipped));
        for (mode, want) in
            [(AutoRotate::Portrait, "Auto-rotate in portrait"), (AutoRotate::Landscape, "Auto-rotate in landscape")]
        {
            store.update_settings(|s| s.auto_rotate = mode).unwrap();
            assert!(summary(&store.settings(), &store).starts_with(&format!("{want} · ")));
        }
        store.update_settings(|s| s.auto_rotate = AutoRotate::Portrait).unwrap();
        assert_eq!(turned(&mut page, Edge::Top), Some(PortraitFlipped));
        assert_eq!(store.settings().auto_rotate, AutoRotate::Off);
        let switch = page.control("page_animation");
        tap(&mut page, &t, screen, switch);
        assert!(store.settings().page_animation);
    }
}
