//! Settings → Library → Text files: whether `.txt` files show in the
//! library and the smallest that does (`TextFiles`), typed in KB in a panel
//! above the keyboard. `Books` rescans with the new rule when Settings
//! closes, as for the library folders.
use crate::geom::Rect;
use crate::i18n::L10n;
use crate::library::format::TextFiles;
use crate::platform::TextInput;
use crate::screens::{Action, EventCx};
use crate::store::{Settings, Store};
use crate::ui::gesture::Gesture;
use crate::ui::theme::Theme;
use crate::ui::widget::DrawCx;

use super::PageId;
use super::input_panel::{InputPanel, PanelEvent};
use super::model::{Page, Row, RowEvent, RowId, Section};

/// The Text files row's value: "Over 50 KB", "Any size" or "Off".
pub(super) fn summary(s: &Settings, l10n: L10n) -> String {
    match (s.text_files, s.text_files_min_kb) {
        (false, _) => l10n.t("switch-off").into_owned(),
        (true, 0) => l10n.t("text-files-any-size").into_owned(),
        (true, kb) => l10n.fmt("text-files-over-kb", &[("kb", kb.into())]),
    }
}

/// A typed minimum in KB, when it is one.
fn parse_min_kb(typed: &str) -> Option<u32> {
    typed.parse().ok().filter(|&kb| kb <= TextFiles::MAX_MIN_KB)
}

pub(super) struct TextFilesPage {
    store: Store,
    panel: InputPanel,
}

impl TextFilesPage {
    pub(super) fn new(t: &Theme, screen: Rect, store: Store) -> Self {
        let layouts = store.settings().keyboard_layouts;
        let l10n = store.l10n();
        let panel = InputPanel::new(
            t,
            screen,
            &layouts,
            l10n.t("text-files-min-heading"),
            l10n.t("text-files-min-placeholder"),
            l10n,
        )
        .numbers();
        Self { store, panel }
    }

    fn open_panel(&mut self, t: &Theme) {
        let kb = self.store.settings().text_files_min_kb;
        let digits = TextFiles::MAX_MIN_KB.to_string().len();
        self.panel.open(t, &kb.to_string(), digits);
    }

    /// Saves a minimum in range. The panel's Save is disabled for any
    /// other, but the keyboard's own Save key isn't, so it says why.
    fn save_min(&mut self, cx: &mut EventCx) {
        let Some(kb) = parse_min_kb(self.panel.field.value()) else {
            return cx.toast(cx.l10n.t("text-files-range-error"), None);
        };
        if super::save(&self.store, cx, "settings-what-text-files", |s| s.text_files_min_kb = kb) {
            self.panel.close();
        }
    }

    /// Digits only: anything else typed is dropped.
    fn apply_input(&mut self, input: &TextInput, cx: &mut EventCx) {
        match input {
            TextInput::Submit => return self.save_min(cx),
            TextInput::Insert(text) => {
                let digits: String = text.chars().filter(char::is_ascii_digit).collect();
                self.panel.field.edit(&TextInput::Insert(digits));
            }
            other => {
                self.panel.field.edit(other);
            }
        }
        self.panel.save.enabled = parse_min_kb(self.panel.field.value()).is_some();
    }
}

impl Page for TextFilesPage {
    fn id(&self) -> PageId {
        PageId::TextFiles
    }

    fn sections(&self) -> Vec<Section> {
        let s = self.store.settings();
        let l10n = self.store.l10n();
        let mut rows = vec![
            Row::switch("show", l10n.t("text-files-show"), s.text_files).keywords(l10n.keywords("text-files-kw-show")),
        ];
        if s.text_files {
            let value = match s.text_files_min_kb {
                0 => l10n.t("text-files-any-size").into_owned(),
                kb => l10n.fmt("text-files-kb", &[("kb", kb.into())]),
            };
            rows.push(
                Row::link("min_size", l10n.t("text-files-min-size"))
                    .value(value)
                    .keywords(l10n.keywords("text-files-kw-min")),
            );
            rows.push(Row::text("note", l10n.t("text-files-note")));
        }
        vec![Section::new(rows)]
    }

    fn on_row(&mut self, id: RowId, event: RowEvent, cx: &mut EventCx) -> Action {
        match (id, event) {
            ("show", RowEvent::Switch(on)) => {
                super::save(&self.store, cx, "settings-what-text-files", |s| s.text_files = on);
            }
            ("min_size", RowEvent::Tap) => self.open_panel(cx.theme),
            _ => {}
        }
        Action::None
    }

    fn has_overlay(&self) -> bool {
        self.panel.open
    }

    fn draw_overlay(&mut self, cx: &mut DrawCx) {
        self.panel.draw(cx);
    }

    fn overlay_gesture(&mut self, g: &Gesture, cx: &mut EventCx) -> Action {
        match self.panel.on_gesture(g, cx.theme) {
            Some(PanelEvent::Input(input)) => self.apply_input(&input, cx),
            Some(PanelEvent::Cancel) => self.panel.close(),
            Some(PanelEvent::Save) => self.save_min(cx),
            None => {}
        }
        Action::None
    }

    fn on_text_input(&mut self, input: &TextInput, cx: &mut EventCx) -> bool {
        if !self.panel.open {
            return false;
        }
        cx.redraw();
        self.apply_input(input, cx);
        true
    }
}

/// The panel for typing the minimum, for `screens/fit_tests.rs`.
#[cfg(test)]
pub(super) fn fit_samples(
    t: &Theme,
    screen: Rect,
    text: &mut crate::gfx::TextRenderer,
    l10n: L10n,
) -> Vec<crate::ui::fit::Parts> {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::at(dir.path().join("data"));
    let _ = store.update_settings(|s| s.language = l10n.code().to_owned());
    let mut page = TextFilesPage::new(t, screen, store);
    page.open_panel(t);
    page.panel.fit_parts("Text files size panel", text, t, l10n)
}

#[cfg(test)]
mod tests {
    use super::super::library::LibraryPage;
    use super::super::screen::SettingsPage;
    use super::super::screen::tests::{draw, env, tap, with_cx};
    use super::*;
    use crate::screens::Screen;

    /// The switch and the typed minimum save the rule `Books` rescans
    /// with; the panel opens on the digits, drops other characters, and
    /// keeps Save off outside 0–100,000.
    #[test]
    fn text_files_page_saves_the_rule() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::at(dir.path().join("data"));
        let (t, screen) = (Theme::for_dpi(300), Rect::new(0, 0, 1272, 1696));
        let mut library = SettingsPage::new(&t, screen, store.clone(), LibraryPage::new(env(&store)));
        draw(&mut library, &t, screen);
        let row = library.control("text_files");
        let (Action::Push(pushed), _) = tap(&mut library, &t, screen, row) else { panic!("the row opens the page") };
        assert_eq!(pushed.name(), "Text files");
        assert_eq!(PageId::TextFiles.summary(&store), "Over 50 KB");

        let mut page = SettingsPage::new(&t, screen, store.clone(), TextFilesPage::new(&t, screen, store.clone()));
        draw(&mut page, &t, screen);
        let show = page.control("show");
        tap(&mut page, &t, screen, show);
        assert_eq!(store.settings().text_files(), TextFiles { show: false, min_kb: 50 });
        assert_eq!(PageId::TextFiles.summary(&store), "Off");
        draw(&mut page, &t, screen);
        assert!(!page.row_ids().contains(&"min_size"), "the minimum shows only with text files on");
        tap(&mut page, &t, screen, show);
        assert!(store.settings().text_files);

        draw(&mut page, &t, screen);
        let min = page.control("min_size");
        tap(&mut page, &t, screen, min);
        assert!(page.page.panel.open && !page.can_auto_turn(), "typed text would be lost");
        assert_eq!(page.page.panel.field.value(), "50");
        let mut redraw = false;
        let mut type_in = |page: &mut SettingsPage<TextFilesPage>, input: TextInput| {
            with_cx(&t, screen, &mut redraw, |cx| assert!(page.on_text_input(&input, cx)));
        };
        type_in(&mut page, TextInput::Clear);
        type_in(&mut page, TextInput::Insert("1a0-0001".into()));
        assert_eq!(page.page.panel.field.value(), "100001", "digits only");
        assert!(!page.page.panel.save.enabled, "over 100,000");
        type_in(&mut page, TextInput::Backspace);
        assert!(page.page.panel.save.enabled);
        type_in(&mut page, TextInput::Clear);
        assert!(!page.page.panel.save.enabled, "empty");
        // The keyboard's own Save key says why instead of saving.
        let mut redraw = false;
        let toast = with_cx(&t, screen, &mut redraw, |cx| assert!(page.on_text_input(&TextInput::Submit, cx)));
        assert_eq!(toast.as_deref(), Some("Enter 0 to 100,000"));
        assert!(page.page.panel.open);
        type_in(&mut page, TextInput::Insert("0".into()));
        let save = page.page.panel.save.rect();
        tap(&mut page, &t, screen, save);
        assert!(!page.page.panel.open);
        assert_eq!(store.settings().text_files(), TextFiles { show: true, min_kb: 0 });
        assert_eq!(PageId::TextFiles.summary(&store), "Any size");

        // Cancel leaves the saved minimum alone.
        draw(&mut page, &t, screen);
        tap(&mut page, &t, screen, min);
        type_in(&mut page, TextInput::Insert("7".into()));
        let cancel = page.page.panel.cancel.rect();
        tap(&mut page, &t, screen, cancel);
        assert!(!page.page.panel.open);
        assert_eq!(store.settings().text_files_min_kb, 0);
    }
}
