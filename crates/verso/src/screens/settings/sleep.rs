//! Settings → Display → Sleep screen: what the sleep screen shows, in what
//! order, how covers and pictures fit and what shows through pictures,
//! with the pictures ready and skipped.
use std::sync::Arc;

use crate::i18n::{self, tr};
use crate::library::sleep;
use crate::screens::{Action, EventCx};
use crate::store::{Settings, SleepBackground, SleepFit, SleepOrder, SleepShow, Store};

use super::PageId;
use super::model::{Page, Row, RowEvent, RowId, Section};

fn sleep_shows() -> [(SleepShow, &'static str); 3] {
    [
        (SleepShow::BookCover, tr("Book cover")),
        (SleepShow::Pictures, tr("Pictures")),
        (SleepShow::CoverWhileReading, tr("Cover while reading")),
    ]
}
fn sleep_orders() -> [(SleepOrder, &'static str); 2] {
    [(SleepOrder::Shuffle, tr("Shuffle")), (SleepOrder::InOrder, tr("In order"))]
}
fn sleep_fits() -> [(SleepFit, &'static str); 2] {
    [(SleepFit::Fill, tr("Fill")), (SleepFit::Fit, tr("Fit"))]
}
fn sleep_backgrounds() -> [(SleepBackground, &'static str); 3] {
    [
        (SleepBackground::Transparent, tr("Transparent")),
        (SleepBackground::White, tr("White")),
        (SleepBackground::Black, tr("Black")),
    ]
}

/// Display's Sleep screen row: what Show is set to.
pub(super) fn sleep_summary(s: &Settings) -> &'static str {
    sleep_shows().into_iter().find(|(show, _)| *show == s.sleep_show).map_or_else(|| tr("Book cover"), |(_, name)| name)
}

fn sleep_cover_note() -> &'static str {
    tr("The cover of the book you’re reading or read last. For your own pictures, choose Pictures.")
}
fn sleep_folder_note() -> &'static str {
    tr("Put PNG or JPEG pictures in verso/sleep over USB, or with Wi-Fi transfer → Files → Sleep pictures.")
}

/// What the sleep screen shows: Show, with a note on the book cover or on
/// the pictures ready and skipped and where to put them, and whether the
/// cover fills the screen; then Order, Fit and Background, which are
/// disabled for Book cover.
pub(super) struct SleepPage {
    store: Store,
    /// The library worker's latest pass, for the note's counts.
    pub(super) pictures: Arc<sleep::Pictures>,
}

impl SleepPage {
    pub(super) fn new(store: Store) -> Self {
        let pictures = store.running_library_worker().map(|w| w.sleep_pictures()).unwrap_or_default();
        Self { store, pictures }
    }
}

impl Page for SleepPage {
    fn id(&self) -> PageId {
        PageId::SleepScreen
    }

    fn sections(&self) -> Vec<Section> {
        let s = self.store.settings();
        let cover = s.sleep_show == SleepShow::BookCover;
        let pictures = sleep_note(self.pictures.ready.len(), self.pictures.skipped);
        let note = if cover { sleep_cover_note().to_owned() } else { pictures.clone() };
        let shows = sleep_shows();
        let orders = sleep_orders();
        let fits = sleep_fits();
        let backgrounds = sleep_backgrounds();
        vec![
            Section::new(vec![
                Row::choice("show", tr("Show"), names(&shows), Some(choice_index(&shows, s.sleep_show)))
                    .search(tr("Sleep screen shows"))
                    .keywords(&["screensaver", "wallpaper", "cover", "pictures", "заставка", "обложка", "картинки"])
                    .note(note)
                    .variants([sleep_cover_note().to_owned(), pictures]),
                Row::switch("cover_fill", tr("Fill the screen with the cover"), s.sleep_cover_fit == SleepFit::Fill)
                    .search(tr("Sleep cover fills the screen"))
                    .keywords(&["screensaver", "crop", "zoom", "scale", "bars", "fit", "обложка"]),
            ]),
            Section::new(vec![
                Row::choice("order", tr("Order"), names(&orders), Some(choice_index(&orders, s.sleep_order)))
                    .search(tr("Sleep picture order"))
                    .keywords(&["screensaver", "shuffle", "random", "порядок", "случайно"])
                    .enabled(!cover),
                Row::choice("fit", tr("Fit"), names(&fits), Some(choice_index(&fits, s.sleep_fit)))
                    .search(tr("Sleep picture fit"))
                    .keywords(&["screensaver", "crop", "scale", "масштаб"])
                    .enabled(!cover),
                Row::choice(
                    "background",
                    tr("Background"),
                    names(&backgrounds),
                    Some(choice_index(&backgrounds, s.sleep_background)),
                )
                .search(tr("Sleep picture background"))
                .keywords(&["screensaver", "transparent", "overlay", "white", "black", "фон", "прозрачный"])
                .note(tr("Shows through transparent parts of pictures and Fit’s bars. Transparent shows the screen you left."))
                .enabled(!cover),
            ]),
        ]
    }

    /// Saves the choice and asks the library worker to prepare its cover or pictures.
    fn on_row(&mut self, id: RowId, event: RowEvent, cx: &mut EventCx) -> Action {
        let change = |s: &mut Settings| match (id, event) {
            ("cover_fill", RowEvent::Switch(on)) => s.sleep_cover_fit = if on { SleepFit::Fill } else { SleepFit::Fit },
            (_, RowEvent::Choose(i)) => match id {
                "show" => s.sleep_show = sleep_shows()[i].0,
                "order" => s.sleep_order = sleep_orders()[i].0,
                "fit" => s.sleep_fit = sleep_fits()[i].0,
                "background" => s.sleep_background = sleep_backgrounds()[i].0,
                _ => {}
            },
            _ => {}
        };
        if super::save(&self.store, cx, "sleep screen", change)
            && let Some(worker) = self.store.running_library_worker()
        {
            if id == "cover_fill" {
                worker.prepare_last_sleep_cover();
            } else {
                worker.prepare_sleep_pictures();
            }
        }
        Action::None
    }

    /// A pass finished: the note's counts.
    fn on_background(&mut self, cx: &mut EventCx) {
        if let Some(worker) = self.store.running_library_worker() {
            let pictures = worker.sleep_pictures();
            if !Arc::ptr_eq(&pictures, &self.pictures) {
                self.pictures = pictures;
                cx.redraw();
            }
        }
    }
}

/// A row's choices.
fn names<T>(list: &[(T, &'static str)]) -> Vec<&'static str> {
    list.iter().map(|&(_, name)| name).collect()
}

/// Where `value` is in a row's choices.
fn choice_index<T: PartialEq>(list: &[(T, &str)], value: T) -> usize {
    list.iter().position(|(v, _)| *v == value).unwrap_or(0)
}

/// The note under Show for pictures: how many are ready and skipped, and where they go.
fn sleep_note(ready: usize, skipped: usize) -> String {
    let folder = sleep_folder_note();
    if i18n::is_ru() {
        let ready_s = match ready {
            0 => "Нет готовых картинок: показывается обложка книги".to_owned(),
            n => format!(
                "{n} {} {}",
                i18n::ru_plural(n, "картинка", "картинки", "картинок"),
                i18n::ru_plural(n, "готова", "готовы", "готово")
            ),
        };
        let skipped_s = match skipped {
            0 => String::new(),
            n => format!(", {n} пропущено"),
        };
        return format!("{ready_s}{skipped_s}. {folder}");
    }
    let ready = match ready {
        0 => "No pictures ready: the book cover shows instead".to_owned(),
        1 => "1 picture ready".to_owned(),
        n => format!("{n} pictures ready"),
    };
    let skipped = match skipped {
        0 => String::new(),
        n => format!(", {n} skipped"),
    };
    format!("{ready}{skipped}. {folder}")
}

#[cfg(test)]
mod tests {
    use super::super::model::Kind;
    use super::super::screen::SettingsPage;
    use super::super::screen::tests::{draw, tap};
    use super::*;
    use crate::geom::Rect;
    use crate::ui::theme::Theme;

    /// Show's choice, whether Order and Fit are enabled, and Show's note.
    fn state(page: &SleepPage) -> (Option<usize>, bool, String) {
        let sections = page.sections();
        let show = &sections[0].rows[0];
        let Kind::Choice { selected, .. } = show.kind else { panic!("Show is a choice") };
        let [order, fit, background] = &sections[1].rows[..] else { panic!("Order, Fit and Background") };
        assert_eq!((order.enabled, background.enabled), (fit.enabled, fit.enabled));
        (selected, order.enabled, show.note.clone().unwrap())
    }

    #[test]
    fn sleep_page_saves_and_disables_order_and_fit_for_book_cover() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::at(dir.path().join("data"));
        let (t, screen) = (Theme::for_dpi(167), Rect::new(0, 0, 600, 800));
        assert_eq!(PageId::SleepScreen.summary(&store), "Book cover");
        let mut page = SettingsPage::new(&t, screen, store.clone(), SleepPage::new(store.clone()));
        draw(&mut page, &t, screen);
        assert_eq!(state(&page.page), (Some(0), false, sleep_cover_note().into()));
        // Filling works for Book cover.
        let cover_fill = page.control("cover_fill");
        tap(&mut page, &t, screen, cover_fill);
        assert_eq!(store.settings().sleep_cover_fit, SleepFit::Fill);
        // Disabled rows ignore taps.
        let fit = page.control("fit").columns(2, 0)[1];
        tap(&mut page, &t, screen, fit);
        assert_eq!(store.settings().sleep_fit, SleepFit::Fill);
        // Pictures enables them and the summary shows it.
        let pictures = page.control("show").columns(3, 0)[1];
        tap(&mut page, &t, screen, pictures);
        assert_eq!(store.settings().sleep_show, SleepShow::Pictures);
        assert_eq!(state(&page.page), (Some(1), true, sleep_note(0, 0)));
        assert_eq!(PageId::SleepScreen.summary(&store), "Pictures");
        draw(&mut page, &t, screen);
        tap(&mut page, &t, screen, fit);
        let order = page.control("order").columns(2, 0)[1];
        tap(&mut page, &t, screen, order);
        assert_eq!((store.settings().sleep_fit, store.settings().sleep_order), (SleepFit::Fit, SleepOrder::InOrder));
        let black = page.control("background").columns(3, 0)[2];
        tap(&mut page, &t, screen, black);
        assert_eq!(store.settings().sleep_background, SleepBackground::Black);
        assert_eq!(sleep_note(1, 2), format!("1 picture ready, 2 skipped. {}", sleep_folder_note()));
    }
}
