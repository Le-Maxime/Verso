//! Settings → Display → Sleep screen: what the sleep screen shows, in what
//! order, how covers and pictures fit and what shows through pictures,
//! with the pictures ready and skipped.
use std::borrow::Cow;
use std::sync::Arc;

use crate::i18n::L10n;
use crate::library::sleep;
use crate::screens::{Action, EventCx};
use crate::store::{Settings, SleepBackground, SleepFit, SleepOrder, SleepShow, Store};

use super::PageId;
use super::model::{Page, Row, RowEvent, RowId, Section};

fn sleep_shows(l10n: L10n) -> [(SleepShow, Cow<'static, str>); 3] {
    [
        (SleepShow::BookCover, l10n.t("sleep-show-book-cover")),
        (SleepShow::Pictures, l10n.t("sleep-show-pictures")),
        (SleepShow::CoverWhileReading, l10n.t("sleep-show-cover-while-reading")),
    ]
}
fn sleep_orders(l10n: L10n) -> [(SleepOrder, Cow<'static, str>); 2] {
    [(SleepOrder::Shuffle, l10n.t("sleep-order-shuffle")), (SleepOrder::InOrder, l10n.t("sleep-order-in-order"))]
}
fn sleep_fits(l10n: L10n) -> [(SleepFit, Cow<'static, str>); 2] {
    [(SleepFit::Fill, l10n.t("sleep-fit-fill")), (SleepFit::Fit, l10n.t("sleep-fit-fit"))]
}
fn sleep_backgrounds(l10n: L10n) -> [(SleepBackground, Cow<'static, str>); 3] {
    [
        (SleepBackground::Transparent, l10n.t("sleep-bg-transparent")),
        (SleepBackground::White, l10n.t("sleep-bg-white")),
        (SleepBackground::Black, l10n.t("sleep-bg-black")),
    ]
}

/// Display's Sleep screen row: what Show is set to.
pub(super) fn sleep_summary(s: &Settings, l10n: L10n) -> Cow<'static, str> {
    sleep_shows(l10n)
        .into_iter()
        .find(|(show, _)| *show == s.sleep_show)
        .map_or_else(|| l10n.t("sleep-show-book-cover"), |(_, name)| name)
}

fn sleep_cover_note(l10n: L10n) -> Cow<'static, str> {
    l10n.t("sleep-cover-note")
}
fn sleep_folder_note(l10n: L10n) -> Cow<'static, str> {
    l10n.t("sleep-folder-note")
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
        let l10n = self.store.l10n();
        let cover = s.sleep_show == SleepShow::BookCover;
        let pictures = sleep_note(self.pictures.ready.len(), self.pictures.skipped, l10n);
        let cover_note = sleep_cover_note(l10n).into_owned();
        let note = if cover { cover_note.clone() } else { pictures.clone() };
        let shows = sleep_shows(l10n);
        let orders = sleep_orders(l10n);
        let fits = sleep_fits(l10n);
        let backgrounds = sleep_backgrounds(l10n);
        let show_selected = choice_index(&shows, s.sleep_show);
        let order_selected = choice_index(&orders, s.sleep_order);
        let fit_selected = choice_index(&fits, s.sleep_fit);
        let bg_selected = choice_index(&backgrounds, s.sleep_background);
        vec![
            Section::new(vec![
                Row::choice("show", l10n.t("sleep-show"), names(shows), Some(show_selected))
                    .search(l10n.t("sleep-show-search"))
                    .keywords(l10n.keywords("sleep-kw-show"))
                    .note(note)
                    .variants([cover_note, pictures]),
                Row::switch("cover_fill", l10n.t("sleep-cover-fill"), s.sleep_cover_fit == SleepFit::Fill)
                    .search(l10n.t("sleep-cover-fill-search"))
                    .keywords(l10n.keywords("sleep-kw-cover-fill")),
            ]),
            Section::new(vec![
                Row::choice("order", l10n.t("sleep-order"), names(orders), Some(order_selected))
                    .search(l10n.t("sleep-order-search"))
                    .keywords(l10n.keywords("sleep-kw-order"))
                    .enabled(!cover),
                Row::choice("fit", l10n.t("sleep-fit"), names(fits), Some(fit_selected))
                    .search(l10n.t("sleep-fit-search"))
                    .keywords(l10n.keywords("sleep-kw-fit"))
                    .enabled(!cover),
                Row::choice("background", l10n.t("sleep-background"), names(backgrounds), Some(bg_selected))
                    .search(l10n.t("sleep-background-search"))
                    .keywords(l10n.keywords("sleep-kw-background"))
                    .note(l10n.t("sleep-background-note"))
                    .enabled(!cover),
            ]),
        ]
    }

    /// Saves the choice and asks the library worker to prepare its cover or pictures.
    fn on_row(&mut self, id: RowId, event: RowEvent, cx: &mut EventCx) -> Action {
        let shows = [SleepShow::BookCover, SleepShow::Pictures, SleepShow::CoverWhileReading];
        let orders = [SleepOrder::Shuffle, SleepOrder::InOrder];
        let fits = [SleepFit::Fill, SleepFit::Fit];
        let backgrounds = [SleepBackground::Transparent, SleepBackground::White, SleepBackground::Black];
        let change = |s: &mut Settings| match (id, event) {
            ("cover_fill", RowEvent::Switch(on)) => s.sleep_cover_fit = if on { SleepFit::Fill } else { SleepFit::Fit },
            (_, RowEvent::Choose(i)) => match id {
                "show" => s.sleep_show = shows[i],
                "order" => s.sleep_order = orders[i],
                "fit" => s.sleep_fit = fits[i],
                "background" => s.sleep_background = backgrounds[i],
                _ => {}
            },
            _ => {}
        };
        if super::save(&self.store, cx, "settings-what-sleep-screen", change)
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
fn names<T, const N: usize>(list: [(T, Cow<'static, str>); N]) -> Vec<Cow<'static, str>> {
    list.into_iter().map(|(_, name)| name).collect()
}

/// Where `value` is in a row's choices.
fn choice_index<T: PartialEq>(list: &[(T, Cow<'static, str>)], value: T) -> usize {
    list.iter().position(|(v, _)| *v == value).unwrap_or(0)
}

/// The note under Show for pictures: how many are ready and skipped, and where they go.
fn sleep_note(ready: usize, skipped: usize, l10n: L10n) -> String {
    let folder = sleep_folder_note(l10n);
    let ready_s = if ready == 0 {
        l10n.t("sleep-pictures-none-ready").into_owned()
    } else {
        l10n.count("sleep-pictures-ready", ready)
    };
    let skipped_s = if skipped == 0 {
        String::new()
    } else {
        l10n.fmt("sleep-pictures-skipped-suffix", &[("count", skipped.into())])
    };
    l10n.fmt(
        "sleep-pictures-note",
        &[("ready", ready_s.into()), ("skipped", skipped_s.into()), ("folder", folder.as_ref().into())],
    )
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
        let en = L10n::default();
        assert_eq!(PageId::SleepScreen.summary(&store), "Book cover");
        let mut page = SettingsPage::new(&t, screen, store.clone(), SleepPage::new(store.clone()));
        draw(&mut page, &t, screen);
        assert_eq!(state(&page.page), (Some(0), false, sleep_cover_note(en).into_owned()));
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
        assert_eq!(state(&page.page), (Some(1), true, sleep_note(0, 0, en)));
        assert_eq!(PageId::SleepScreen.summary(&store), "Pictures");
        draw(&mut page, &t, screen);
        tap(&mut page, &t, screen, fit);
        let order = page.control("order").columns(2, 0)[1];
        tap(&mut page, &t, screen, order);
        assert_eq!((store.settings().sleep_fit, store.settings().sleep_order), (SleepFit::Fit, SleepOrder::InOrder));
        let black = page.control("background").columns(3, 0)[2];
        tap(&mut page, &t, screen, black);
        assert_eq!(store.settings().sleep_background, SleepBackground::Black);
        assert_eq!(sleep_note(1, 2, en), format!("1 picture ready, 2 skipped. {}", sleep_folder_note(en)));
    }
}
