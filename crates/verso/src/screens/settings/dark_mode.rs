//! Settings → Display → Interface → Dark mode: the switch, the refresh presets and the
//! rows they set.
use crate::i18n::tr;
use crate::screens::{Action, EventCx};
use crate::store::{DarkPictures, Settings, Store};

use super::PageId;
use super::model::{Page, Row, RowEvent, RowId, Section};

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

/// The dark mode page's settings, as it shows and changes them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct DarkSettings {
    page_flash: Option<u32>,
    chapter_flash: bool,
    pictures: DarkPictures,
    /// Set by the presets only: no row of its own.
    full_updates: bool,
}

impl DarkSettings {
    fn of(s: &Settings) -> Self {
        Self {
            page_flash: s.dark_page_flash,
            chapter_flash: s.dark_chapter_flash,
            pictures: s.dark_pictures,
            full_updates: s.dark_full_updates,
        }
    }

    fn apply(self, s: &mut Settings) {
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

    fn label(&self) -> &'static str {
        tr(self.name)
    }

    fn desc(&self) -> &'static str {
        tr(self.note)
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
fn dark_custom_note() -> &'static str {
    tr("Your own mix. Tap a preset to start over from one.")
}

/// The preset the settings match, or Custom (Interface's row says Off while dark mode is off).
pub(super) fn dark_summary(s: &Settings, eclipse: bool) -> &'static str {
    DarkSettings::of(s).preset(eclipse).map_or_else(|| tr("Custom"), |i| DARK_PRESETS[i].label())
}

/// Dark mode and how it refreshes the e-ink display: the switch, the preset
/// the rows match (with a note on what it costs), and a row per setting.
pub(super) struct DarkModePage {
    store: Store,
}

impl DarkModePage {
    pub(super) fn new(store: Store) -> Self {
        Self { store }
    }
}

impl Page for DarkModePage {
    fn id(&self) -> PageId {
        PageId::DarkMode
    }

    fn sections(&self) -> Vec<Section> {
        let settings = self.store.settings();
        let dark = DarkSettings::of(&settings);
        let preset = dark.preset(self.store.has_eclipse_waveforms());
        let note = preset.map_or_else(dark_custom_note, |i| DARK_PRESETS[i].desc());
        let pictures = DARK_PICTURES.iter().position(|&p| p == dark.pictures).unwrap_or(1);
        vec![
            Section::new(vec![Row::switch("dark_mode", tr("Use dark mode"), settings.dark_mode).keywords(&[
                "night",
                "тёмная",
                "ночь",
            ])]),
            Section::new(vec![
                Row::choice("preset", tr("Preset"), DARK_PRESETS.iter().map(DarkPreset::label).collect(), preset)
                    .search(tr("Dark mode preset"))
                    .note(note)
                    .variants(DARK_PRESETS.iter().map(DarkPreset::desc).chain([dark_custom_note()])),
            ]),
            Section::new(vec![
                Row::choice(
                    "page_flash",
                    tr("Full refresh"),
                    vec![tr("As light"), tr("Every 6"), tr("Every 12"), tr("Every 24"), tr("Never")],
                    Some(dark_flash_choice(dark.page_flash)),
                )
                .search(tr("Full refresh in dark mode"))
                .keywords(&["ghosting", "flash", "шлейфы", "обновление"]),
                Row::switch("chapter_flash", tr("Flash chapter starts"), dark.chapter_flash)
                    .search(tr("Flash chapter starts in dark mode")),
                Row::choice(
                    "pictures",
                    tr("Pictures and covers"),
                    vec![tr("No flash"), tr("Changed area"), tr("Full flash")],
                    Some(pictures),
                )
                .search("Pictures and covers in dark mode")
                .keywords(&["flash", "images"]),
            ]),
        ]
    }

    /// The switch sends the app to the other polarity. Of the refresh
    /// settings only a waveform change goes to the platform: the reader
    /// reads the cadence from the settings.
    fn on_row(&mut self, id: RowId, event: RowEvent, cx: &mut EventCx) -> Action {
        if let ("dark_mode", RowEvent::Switch(on)) = (id, event) {
            let saved = super::save(&self.store, cx, "dark mode", |s| s.dark_mode = on);
            return if saved { Action::DarkMode(on) } else { Action::None };
        }
        let before = self.store.settings();
        let mut dark = DarkSettings::of(&before);
        match (id, event) {
            ("preset", RowEvent::Choose(i)) => dark = DARK_PRESETS[i].settings(),
            ("page_flash", RowEvent::Choose(i)) => dark.page_flash = DARK_FLASH_CHOICES[i],
            ("chapter_flash", RowEvent::Switch(on)) => dark.chapter_flash = on,
            ("pictures", RowEvent::Choose(i)) => dark.pictures = DARK_PICTURES[i],
            _ => return Action::None,
        }
        let saved = super::save(&self.store, cx, "dark mode", |s| dark.apply(s));
        let after = self.store.settings().dark_refresh();
        if saved && after != before.dark_refresh() { Action::DarkRefresh(after) } else { Action::None }
    }
}

#[cfg(test)]
mod tests {
    use super::super::interface::InterfacePage;
    use super::super::model::Kind;
    use super::super::screen::SettingsPage;
    use super::super::screen::tests::{draw, tap};
    use super::*;
    use crate::geom::Rect;
    use crate::ui::theme::Theme;

    /// The preset the page shows (None: Custom) and its note.
    fn preset(page: &DarkModePage) -> (Option<usize>, String) {
        let row = &page.sections()[1].rows[0];
        let Kind::Choice { selected, .. } = row.kind else { panic!("Preset is a choice") };
        (selected, row.note.clone().unwrap())
    }

    #[test]
    fn dark_mode_page_applies_presets_shows_custom_and_the_stored_value() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::at(dir.path().join("data")).with_eclipse_waveforms(true);
        let (t, screen) = (Theme::for_dpi(167), Rect::new(0, 0, 800, 600));
        // Every summary fits Interface's row in narrow landscape, beside its label.
        let env = super::super::screen::tests::env(&store);
        let mut interface = SettingsPage::new(&t, screen, store.clone(), InterfacePage::new(env));
        draw(&mut interface, &t, screen);
        let row = interface.control("dark_mode");
        let mut text = crate::gfx::TextRenderer::new();
        for summary in DARK_PRESETS.iter().map(|p| p.name).chain(["Custom", "Off"]) {
            let need = text.width("Dark mode", t.body)
                + t.mm(3.0) as f32
                + text.width(summary, t.body)
                + t.icon_small as f32
                + t.mm(2.0) as f32;
            assert!(need <= row.w as f32, "{summary} overflows the row: {need} > {}", row.w);
        }
        assert_eq!(PageId::DarkMode.summary(&store), "Off");
        let (Action::Push(pushed), _) = tap(&mut interface, &t, screen, row) else { panic!("the row opens the page") };
        assert_eq!(pushed.name(), "Dark mode");

        let mut page = SettingsPage::new(&t, screen, store.clone(), DarkModePage::new(store.clone()));
        draw(&mut page, &t, screen);
        // The switch saves and sends the app to the other polarity.
        let on = page.control("dark_mode");
        assert!(matches!(tap(&mut page, &t, screen, on).0, Action::DarkMode(true)));
        assert!(store.settings().dark_mode);
        draw(&mut page, &t, screen);
        assert!(matches!(tap(&mut page, &t, screen, on).0, Action::DarkMode(false)));
        assert!(!store.settings().dark_mode);
        store.update_settings(|s| s.dark_mode = true).unwrap();

        // A preset writes its four fields, full updates included, and sends
        // the waveform change to the platform.
        let less = page.control("preset").columns(3, 0)[2];
        let (action, _) = tap(&mut page, &t, screen, less);
        let settings = store.settings();
        assert_eq!(
            (settings.dark_page_flash, settings.dark_chapter_flash, settings.dark_pictures, settings.dark_full_updates),
            (Some(12), true, DarkPictures::Full, true)
        );
        assert!(matches!(action, Action::DarkRefresh(d) if d == settings.dark_refresh()));
        assert_eq!(PageId::DarkMode.summary(&store), "Less ghosting");
        assert_eq!(preset(&page.page), (Some(2), DARK_PRESETS[2].note.into()));

        // A hand-made mix is Custom; a cadence change needs no platform call.
        draw(&mut page, &t, screen);
        let every_6 = page.control("page_flash").columns(5, 0)[1];
        assert!(matches!(tap(&mut page, &t, screen, every_6).0, Action::None));
        assert_eq!(store.settings().dark_page_flash, Some(6));
        assert_eq!(preset(&page.page), (None, dark_custom_note().into()));

        // Back on the preset's rows, Less ghosting matches again. Full updates
        // count only with eclipse waveforms.
        draw(&mut page, &t, screen);
        let every_12 = page.control("page_flash").columns(5, 0)[2];
        assert!(matches!(tap(&mut page, &t, screen, every_12).0, Action::None));
        assert_eq!(PageId::DarkMode.summary(&store), "Less ghosting");
        let plain = Settings { dark_full_updates: true, ..Settings::default() };
        assert_eq!((dark_summary(&plain, false), dark_summary(&plain, true)), ("Balanced", "Custom"));

        // A save that fails says so, and the page shows what is stored.
        let file = dir.path().join("data/settings.json");
        std::fs::remove_file(&file).unwrap();
        std::fs::create_dir_all(file.join("in-the-way")).unwrap();
        draw(&mut page, &t, screen);
        let fewer = page.control("preset").columns(3, 0)[0];
        let (action, toast) = tap(&mut page, &t, screen, fewer);
        assert!(matches!(action, Action::None));
        assert_eq!(toast.as_deref(), Some("Couldn't save dark mode"));
        assert_eq!(preset(&page.page).0, Some(2));
    }
}
