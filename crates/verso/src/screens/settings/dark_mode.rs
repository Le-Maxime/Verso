//! Settings → Display → Dark mode: the switch, the refresh presets and their
//! rows, as a sheet over the Display tab.
use crate::geom::Rect;
use crate::gfx::HAlign;
use crate::store::{DarkPictures, Settings};
use crate::ui::gesture::Gesture;
use crate::ui::theme::{INK2, Theme};
use crate::ui::widget::DrawCx;
use crate::ui::widgets::{Segmented, Sheet, Toggle};

use super::layout::{CONTROL_MM, LABEL_MM};

/// Dark mode's full-refresh intervals (`None` = as in light mode, 0 = never).
const DARK_FLASH_CHOICES: [Option<u32>; 5] = [None, Some(6), Some(12), Some(24), Some(0)];

/// The offered dark interval closest to `every`, for hand-edited settings.
fn dark_flash_choice(every: Option<u32>) -> usize {
    match every {
        None => 0,
        Some(0) => DARK_FLASH_CHOICES.len() - 1,
        Some(n) => (1..DARK_FLASH_CHOICES.len() - 1)
            .min_by_key(|&i| DARK_FLASH_CHOICES[i].unwrap_or(0).abs_diff(n))
            .unwrap_or(1),
    }
}

const DARK_PICTURES: [DarkPictures; 3] = [DarkPictures::NoFlash, DarkPictures::Changed, DarkPictures::Full];

/// The dark mode sheet's settings, as it shows and changes them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct DarkSettings {
    page_flash: Option<u32>,
    chapter_flash: bool,
    pictures: DarkPictures,
    /// Set by the presets only: no row of its own.
    full_updates: bool,
}

impl DarkSettings {
    pub(super) fn of(s: &Settings) -> Self {
        Self {
            page_flash: s.dark_page_flash,
            chapter_flash: s.dark_chapter_flash,
            pictures: s.dark_pictures,
            full_updates: s.dark_full_updates,
        }
    }

    pub(super) fn apply(self, s: &mut Settings) {
        s.dark_page_flash = self.page_flash;
        s.dark_chapter_flash = self.chapter_flash;
        s.dark_pictures = self.pictures;
        s.dark_full_updates = self.full_updates;
    }

    /// The preset these settings match, if any. Full updates count only
    /// where they change something, with eclipse waveforms.
    fn preset(self, eclipse: bool) -> Option<usize> {
        let key = |s: Self| Self { full_updates: eclipse && s.full_updates, ..s };
        DARK_PRESETS.iter().position(|p| key(p.settings()) == key(self))
    }
}

/// A preset sets every field, full updates included.
struct DarkPreset {
    name: &'static str,
    note: &'static str,
    page_flash: Option<u32>,
    chapter_flash: bool,
    pictures: DarkPictures,
    full_updates: bool,
}

impl DarkPreset {
    fn settings(&self) -> DarkSettings {
        DarkSettings {
            page_flash: self.page_flash,
            chapter_flash: self.chapter_flash,
            pictures: self.pictures,
            full_updates: self.full_updates,
        }
    }
}

const DARK_PRESETS: [DarkPreset; 3] = [
    DarkPreset {
        name: "Fewer flashes",
        note: "Dark mode never flashes. Ghosting builds up over pages and pictures.",
        page_flash: Some(0),
        chapter_flash: false,
        pictures: DarkPictures::NoFlash,
        full_updates: false,
    },
    DarkPreset {
        name: "Balanced",
        note: "Flashes as often as light mode, and only the changed parts of pictures. The default.",
        page_flash: None,
        chapter_flash: false,
        pictures: DarkPictures::Changed,
        full_updates: false,
    },
    DarkPreset {
        name: "Less ghosting",
        note: "Flashes every 12 pages, at chapter starts and on pictures. The least ghosting.",
        page_flash: Some(12),
        chapter_flash: true,
        pictures: DarkPictures::Full,
        full_updates: true,
    },
];
const DARK_CUSTOM_NOTE: &str = "Your own mix. Tap a preset to start over from one.";

/// The Display tab's Dark mode row: the preset's name, or Custom.
pub(super) fn dark_summary(s: &Settings, eclipse: bool) -> &'static str {
    DarkSettings::of(s).preset(eclipse).map_or("Custom", |i| DARK_PRESETS[i].name)
}

pub(super) enum DarkModeEvent {
    Close,
    /// The dark mode switch after a tap.
    Switch(bool),
    /// The sheet's settings after a tap.
    Change(DarkSettings),
}

/// Sheet for dark mode and how it refreshes the e-ink display: the on/off
/// switch, the preset the rows match, a row per setting, and a note on what the choice costs. In
/// portrait each label stands above its control; landscape is too short for
/// that, so labels stand beside them.
pub(super) struct DarkModeSheet {
    sheet: Sheet,
    eclipse: bool,
    beside: bool,
    /// Each label, its area, and whether it's in body text (beside its
    /// control, or a switch's) rather than a section label.
    labels: Vec<(&'static str, Rect, bool)>,
    /// Dark mode itself, as the Top Drawer's tile switches it.
    pub(super) on: Toggle,
    /// Nothing is selected (`DARK_PRESETS.len()`) when no preset matches.
    preset: Segmented,
    page_flash: Segmented,
    chapter: Toggle,
    pictures: Segmented,
    note: Rect,
    dark: DarkSettings,
}

impl DarkModeSheet {
    pub(super) fn new(t: &Theme, screen: Rect, settings: &Settings, eclipse: bool) -> Self {
        let mut this = Self {
            sheet: Sheet::open("Dark mode", screen.h, screen, t),
            eclipse,
            beside: screen.w > screen.h,
            labels: Vec::new(),
            on: Toggle::new(settings.dark_mode),
            preset: Segmented::texts(&DARK_PRESETS.map(|p| p.name), 0),
            page_flash: Segmented::texts(&["As light", "Every 6", "Every 12", "Every 24", "Never"], 0),
            chapter: Toggle::new(false),
            pictures: Segmented::texts(&["No flash", "Changed area", "Full flash"], 0),
            note: Rect::default(),
            dark: DarkSettings::of(settings),
        };
        // Lay out once to measure, then again in the sheet that fits it.
        let content = this.sheet.content(t);
        let header = content.y - this.sheet.rect().y;
        let h = this.layout(t, content.y) - content.y;
        this.sheet = Sheet::open("Dark mode", (header + h + t.margin).min(screen.h), screen, t);
        this.layout(t, this.sheet.content(t).y);
        this.sync(this.dark);
        this
    }

    /// Places the rows from `top`; returns the note's bottom.
    fn layout(&mut self, t: &Theme, top: i32) -> i32 {
        let c = self.sheet.content(t);
        let beside = self.beside;
        let (control_h, label_h) = (t.mm(CONTROL_MM), t.mm(LABEL_MM));
        let gap = t.mm(if beside { 1.5 } else { 2.0 });
        let label_w = if beside { c.w * 3 / 10 } else { 0 };
        let toggle_w = Toggle::size(t).0;
        let mut y = top;
        let mut labels = Vec::new();
        // A switch's label is body text level with it, also in portrait.
        let mut row = |label: &'static str, switch: bool| {
            let control = if beside {
                labels.push((label, Rect::new(c.x, y, label_w, control_h), true));
                Rect::new(c.x + label_w, y, c.w - label_w, control_h)
            } else if switch {
                labels.push((label, Rect::new(c.x, y, c.w - toggle_w - t.mm(3.0), control_h), true));
                Rect::new(c.x, y, c.w, control_h)
            } else {
                labels.push((label, Rect::new(c.x, y, c.w, label_h), false));
                Rect::new(c.x, y + label_h, c.w, control_h)
            };
            y = control.bottom() + gap;
            control
        };
        // A toggle where the controls start in landscape, at the right edge in portrait.
        let toggle_right = |r: Rect| if beside { r.x + toggle_w } else { r.right() };
        let on = row("Use dark mode", true);
        self.on.place(toggle_right(on), on.center().y, t);
        self.preset.place(row("Preset", false));
        self.page_flash.place(row("Full refresh", false));
        let chapter = row("Flash chapter starts", true);
        self.chapter.place(toggle_right(chapter), chapter.center().y, t);
        self.pictures.place(row("Pictures and covers", false));
        self.labels = labels;
        // Room for two lines of the note (all are that short).
        let note_h = (t.small.size * 2.6).ceil() as i32;
        self.note = Rect::new(c.x, y + t.mm(1.0), c.w, note_h);
        self.note.bottom()
    }

    pub(super) fn sync(&mut self, dark: DarkSettings) {
        self.dark = dark;
        self.preset.selected = dark.preset(self.eclipse).unwrap_or(DARK_PRESETS.len());
        self.page_flash.selected = dark_flash_choice(dark.page_flash);
        self.chapter.on = dark.chapter_flash;
        self.pictures.selected = DARK_PICTURES.iter().position(|&p| p == dark.pictures).unwrap_or(1);
    }

    fn note_text(&self) -> &'static str {
        DARK_PRESETS.get(self.preset.selected).map_or(DARK_CUSTOM_NOTE, |p| p.note)
    }

    pub(super) fn draw(&self, cx: &mut DrawCx) {
        let t = cx.theme;
        self.sheet.draw(cx);
        for &(label, rect, body) in &self.labels {
            if body {
                // Centred on its control, on two lines when it needs them.
                let w = rect.w - t.mm(2.0);
                let h = (cx.text.measure(label, t.body, Some(w as f32)).1.ceil() as i32).min(rect.h);
                cx.paragraph(label, t.body, Rect::new(rect.x, rect.y + (rect.h - h) / 2, w, h), HAlign::Left);
            } else {
                cx.section_label(label, rect);
            }
        }
        self.on.draw(cx);
        self.preset.draw(cx);
        self.page_flash.draw(cx);
        self.chapter.draw(cx);
        self.pictures.draw(cx);
        cx.paragraph(self.note_text(), t.small.gray(INK2), self.note, HAlign::Left);
    }

    pub(super) fn on_gesture(&mut self, g: &Gesture) -> Option<DarkModeEvent> {
        if self.sheet.on_gesture(g) {
            return Some(DarkModeEvent::Close);
        }
        if let Some(on) = self.on.on_gesture(g) {
            return Some(DarkModeEvent::Switch(on));
        }
        let mut dark = self.dark;
        if let Some(i) = self.preset.on_gesture(g) {
            dark = DARK_PRESETS[i].settings();
        }
        if let Some(i) = self.page_flash.on_gesture(g) {
            dark.page_flash = DARK_FLASH_CHOICES[i];
        }
        if let Some(on) = self.chapter.on_gesture(g) {
            dark.chapter_flash = on;
        }
        if let Some(i) = self.pictures.on_gesture(g) {
            dark.pictures = DARK_PICTURES[i];
        }
        (dark != self.dark).then_some(DarkModeEvent::Change(dark))
    }

    /// The controls' touch areas, for tests.
    #[cfg(test)]
    fn targets(&self, t: &Theme) -> Vec<Rect> {
        let mut targets = vec![self.preset.rect(), self.page_flash.rect(), self.pictures.rect()];
        targets.extend([&self.on, &self.chapter].map(|s| s.rect().at_least(t.target, t.target)));
        targets
    }
}

/// Both sheets, with and without eclipse waveforms, for `screens/fit_tests.rs`.
#[cfg(test)]
pub(super) fn fit_samples(t: &Theme, screen: Rect, text: &mut crate::gfx::TextRenderer) -> Vec<crate::ui::fit::Parts> {
    use crate::ui::fit::{Parts, text_h};
    let mut samples = Vec::new();
    for eclipse in [false, true] {
        let dm = DarkModeSheet::new(t, screen, &Settings::default(), eclipse);
        let notes = DARK_PRESETS.iter().map(|p| p.note).chain([DARK_CUSTOM_NOTE]);
        let note_h = notes.map(|n| text_h(text, n, t.small, dm.note.w)).max().unwrap_or(0);
        samples.push(
            Parts::new("DarkModeSheet", dm.sheet.rect(), dm.targets(t)).dense(t.mm(CONTROL_MM)).body(dm.note, note_h),
        );
    }
    samples
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::super::Tab;
    use super::super::tests::draw;
    use super::*;
    use crate::platform::Waker;
    use crate::screens::settings::SystemSettings;
    use crate::screens::{Action, EventCx, Screen};
    use crate::store::Store;

    #[test]
    fn dark_mode_sheet_applies_presets_and_shows_custom() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::at(dir.path().join("data")).with_eclipse_waveforms(true);
        let (t, screen) = (Theme::for_dpi(167), Rect::new(0, 0, 800, 600));
        let mut s = SystemSettings::new(&t, screen, store.clone(), Waker::new(|| {}));
        s.tab = Tab::Display;
        draw(&mut s, &t, 800, 600);
        // Every summary fits the Display row in narrow landscape.
        let mut text = crate::gfx::TextRenderer::new();
        for summary in DARK_PRESETS.iter().map(|p| p.name).chain(["Custom"]) {
            let need = text.width("Dark mode", t.body)
                + t.mm(3.0) as f32
                + text.width(summary, t.body)
                + t.icon_small as f32
                + t.mm(2.0) as f32;
            assert!(need <= s.right.w as f32, "{summary} overflows the row: {need} > {}", s.right.w);
        }
        assert_eq!(s.dark_refresh_entry.rows[0].value.as_deref(), Some("Balanced"));

        let tap_action = |s: &mut SystemSettings, rect: Rect| {
            let mut toast = None;
            let mut cx = EventCx {
                theme: &t,
                screen,
                now: Instant::now(),
                toast: &mut toast,
                forced: &mut vec![],
                needs_redraw: &mut false,
                battery: None,
                dark: false,
            };
            s.on_gesture(Gesture::Down(rect.center()), &mut cx);
            s.on_gesture(Gesture::Tap(rect.center()), &mut cx)
        };
        let row = s.dark_refresh_entry.row_rect(0);
        assert!(matches!(tap_action(&mut s, row), Action::None));
        fn sheet(s: &SystemSettings) -> &DarkModeSheet {
            s.dark_refresh_sheet.as_ref().unwrap()
        }

        // The switch saves and sends the app to the other polarity.
        let on = sheet(&s).on.rect().center();
        let on = Rect::new(on.x, on.y, 1, 1);
        assert!(matches!(tap_action(&mut s, on), Action::DarkMode(true)));
        assert!(store.settings().dark_mode && sheet(&s).on.on);
        assert!(matches!(tap_action(&mut s, on), Action::DarkMode(false)));
        assert!(!store.settings().dark_mode);

        // A preset writes its four fields, full updates included, and sends
        // the waveform change to the platform.
        let less = sheet(&s).preset.rect().columns(3, 0)[2];
        let action = tap_action(&mut s, less);
        let settings = store.settings();
        assert_eq!(
            (settings.dark_page_flash, settings.dark_chapter_flash, settings.dark_pictures, settings.dark_full_updates),
            (Some(12), true, DarkPictures::Full, true)
        );
        assert!(matches!(action, Action::DarkRefresh(d) if d == settings.dark_refresh()));
        assert_eq!(s.dark_refresh_entry.rows[0].value.as_deref(), Some("Less ghosting"));
        assert_eq!(sheet(&s).preset.selected, 2);

        // A hand-made mix is Custom; a cadence change needs no platform call.
        let every_6 = sheet(&s).page_flash.rect().columns(5, 0)[1];
        assert!(matches!(tap_action(&mut s, every_6), Action::None));
        assert_eq!(store.settings().dark_page_flash, Some(6));
        assert_eq!(s.dark_refresh_entry.rows[0].value.as_deref(), Some("Custom"));
        assert_eq!(sheet(&s).preset.selected, DARK_PRESETS.len());

        // Back on the preset's rows, Less ghosting matches again. Full updates
        // count only with eclipse waveforms.
        let every_12 = sheet(&s).page_flash.rect().columns(5, 0)[2];
        assert!(matches!(tap_action(&mut s, every_12), Action::None));
        assert_eq!(s.dark_refresh_entry.rows[0].value.as_deref(), Some("Less ghosting"));
        let plain = Settings { dark_full_updates: true, ..Settings::default() };
        assert_eq!((dark_summary(&plain, false), dark_summary(&plain, true)), ("Balanced", "Custom"));
    }
}
