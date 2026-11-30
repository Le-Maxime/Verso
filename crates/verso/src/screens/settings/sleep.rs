//! Settings → Device → Sleep screen: what the sleep screen shows, in what
//! order and how pictures fit, as a sheet over the Device tab.
use std::sync::Arc;

use crate::geom::Rect;
use crate::gfx::HAlign;
use crate::library::sleep;
use crate::store::{Settings, SleepFit, SleepOrder, SleepShow};
use crate::ui::gesture::Gesture;
use crate::ui::theme::{INK2, Theme};
use crate::ui::widget::DrawCx;
use crate::ui::widgets::{Segmented, Sheet};

use super::layout::{CONTROL_MM, LABEL_MM};

const SLEEP_SHOWS: [(SleepShow, &str); 3] = [
    (SleepShow::BookCover, "Book cover"),
    (SleepShow::Pictures, "Pictures"),
    (SleepShow::CoverWhileReading, "Cover while reading"),
];
const SLEEP_ORDERS: [(SleepOrder, &str); 2] = [(SleepOrder::Shuffle, "Shuffle"), (SleepOrder::InOrder, "In order")];
const SLEEP_FITS: [(SleepFit, &str); 2] = [(SleepFit::Fill, "Fill"), (SleepFit::Fit, "Fit")];

/// The Device tab's Sleep screen row: what Show is set to.
pub(super) fn sleep_summary(s: &Settings) -> &'static str {
    SLEEP_SHOWS.iter().find(|(show, _)| *show == s.sleep_show).map_or("Book cover", |(_, name)| name)
}

/// The sleep screen sheet's settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct SleepChoice {
    show: SleepShow,
    order: SleepOrder,
    fit: SleepFit,
}

impl SleepChoice {
    pub(super) fn of(s: &Settings) -> Self {
        Self { show: s.sleep_show, order: s.sleep_order, fit: s.sleep_fit }
    }

    pub(super) fn apply(self, s: &mut Settings) {
        (s.sleep_show, s.sleep_order, s.sleep_fit) = (self.show, self.order, self.fit);
    }
}

pub(super) enum SleepEvent {
    Close,
    Change(SleepChoice),
}

const SLEEP_COVER_NOTE: &str =
    "The cover of the book you’re reading or read last. For your own pictures, choose Pictures.";
const SLEEP_FOLDER_NOTE: &str =
    "Put PNG or JPEG pictures in verso/sleep over USB, or with Wi-Fi transfer → Files → Sleep pictures.";

/// What the sleep screen shows: Show, Order and Fit, and a note with the
/// pictures ready and skipped and where to put them. Order and Fit are
/// disabled for Book cover. Laid out like the dark mode sheet: labels above
/// their controls in portrait, beside them in landscape.
pub(super) struct SleepSheet {
    sheet: Sheet,
    beside: bool,
    /// Each label, its area, and whether it's body text beside its control.
    labels: Vec<(&'static str, Rect, bool)>,
    show: Segmented,
    order: Segmented,
    fit: Segmented,
    note: Rect,
    choice: SleepChoice,
    /// The library worker's latest pass, for the note's counts.
    pub(super) pictures: Arc<sleep::Pictures>,
}

impl SleepSheet {
    pub(super) fn new(t: &Theme, screen: Rect, settings: &Settings, pictures: Arc<sleep::Pictures>) -> Self {
        let mut this = Self {
            sheet: Sheet::open("Sleep screen", screen.h, screen, t),
            beside: screen.w > screen.h,
            labels: Vec::new(),
            show: Segmented::texts(&SLEEP_SHOWS.map(|(_, name)| name), 0),
            order: Segmented::texts(&SLEEP_ORDERS.map(|(_, name)| name), 0),
            fit: Segmented::texts(&SLEEP_FITS.map(|(_, name)| name), 0),
            note: Rect::default(),
            choice: SleepChoice::of(settings),
            pictures,
        };
        // Lay out once to measure, then again in the sheet that fits it.
        let content = this.sheet.content(t);
        let header = content.y - this.sheet.rect().y;
        let h = this.layout(t, content.y) - content.y;
        this.sheet = Sheet::open("Sleep screen", (header + h + t.margin).min(screen.h), screen, t);
        this.layout(t, this.sheet.content(t).y);
        this.sync(this.choice);
        this
    }

    /// Places the rows from `top`; returns the note's bottom.
    fn layout(&mut self, t: &Theme, top: i32) -> i32 {
        let c = self.sheet.content(t);
        let beside = self.beside;
        let (control_h, label_h) = (t.mm(CONTROL_MM), t.mm(LABEL_MM));
        let gap = t.mm(if beside { 1.5 } else { 2.0 });
        let label_w = if beside { c.w * 3 / 10 } else { 0 };
        let mut y = top;
        let mut labels = Vec::new();
        let mut row = |label: &'static str| {
            let control = if beside {
                labels.push((label, Rect::new(c.x, y, label_w, control_h), true));
                Rect::new(c.x + label_w, y, c.w - label_w, control_h)
            } else {
                labels.push((label, Rect::new(c.x, y, c.w, label_h), false));
                Rect::new(c.x, y + label_h, c.w, control_h)
            };
            y = control.bottom() + gap;
            control
        };
        self.show.place(row("Show"));
        self.order.place(row("Order"));
        self.fit.place(row("Fit"));
        self.labels = labels;
        // Room for three lines of the note.
        let note_h = (t.small.size * 3.9).ceil() as i32;
        self.note = Rect::new(c.x, y + t.mm(1.0), c.w, note_h);
        self.note.bottom()
    }

    pub(super) fn sync(&mut self, choice: SleepChoice) {
        self.choice = choice;
        self.show.selected = choice_index(&SLEEP_SHOWS, choice.show);
        self.order.selected = choice_index(&SLEEP_ORDERS, choice.order);
        self.fit.selected = choice_index(&SLEEP_FITS, choice.fit);
        let off = if choice.show == SleepShow::BookCover { vec![0, 1] } else { Vec::new() };
        (self.order.disabled, self.fit.disabled) = (off.clone(), off);
    }

    fn note_text(&self) -> String {
        if self.choice.show == SleepShow::BookCover {
            return SLEEP_COVER_NOTE.into();
        }
        sleep_note(self.pictures.ready.len(), self.pictures.skipped)
    }

    pub(super) fn draw(&self, cx: &mut DrawCx) {
        let t = cx.theme;
        self.sheet.draw(cx);
        for &(label, rect, body) in &self.labels {
            if body {
                cx.line(label, t.body, rect, HAlign::Left);
            } else {
                cx.section_label(label, rect);
            }
        }
        self.show.draw(cx);
        self.order.draw(cx);
        self.fit.draw(cx);
        cx.paragraph(&self.note_text(), t.small.gray(INK2), self.note, HAlign::Left);
    }

    pub(super) fn on_gesture(&mut self, g: &Gesture) -> Option<SleepEvent> {
        if self.sheet.on_gesture(g) {
            return Some(SleepEvent::Close);
        }
        let mut choice = self.choice;
        if let Some(i) = self.show.on_gesture(g) {
            choice.show = SLEEP_SHOWS[i].0;
        }
        if let Some(i) = self.order.on_gesture(g) {
            choice.order = SLEEP_ORDERS[i].0;
        }
        if let Some(i) = self.fit.on_gesture(g) {
            choice.fit = SLEEP_FITS[i].0;
        }
        (choice != self.choice).then_some(SleepEvent::Change(choice))
    }
}

#[cfg(test)]
impl SleepSheet {
    /// Show's choice, the disabled Order and Fit segments, and the note.
    fn clone_state(&self) -> (usize, Vec<usize>, String) {
        assert_eq!(self.order.disabled, self.fit.disabled);
        (self.show.selected, self.fit.disabled.clone(), self.note_text())
    }
}

/// Where `value` is in a sheet row's choices.
fn choice_index<T: PartialEq>(list: &[(T, &str)], value: T) -> usize {
    list.iter().position(|(v, _)| *v == value).unwrap_or(0)
}

/// The note under Pictures: how many are ready and skipped, and where they go.
fn sleep_note(ready: usize, skipped: usize) -> String {
    let ready = match ready {
        0 => "No pictures ready: the book cover shows instead".to_owned(),
        1 => "1 picture ready".to_owned(),
        n => format!("{n} pictures ready"),
    };
    let skipped = match skipped {
        0 => String::new(),
        n => format!(", {n} skipped"),
    };
    format!("{ready}{skipped}. {SLEEP_FOLDER_NOTE}")
}

/// The sheet, its note at its longest, for `screens/fit_tests.rs`.
#[cfg(test)]
pub(super) fn fit_samples(t: &Theme, screen: Rect, text: &mut crate::gfx::TextRenderer) -> Vec<crate::ui::fit::Parts> {
    use crate::ui::fit::{Parts, text_h};
    let sleep = SleepSheet::new(t, screen, &Settings::default(), Arc::default());
    let notes = [SLEEP_COVER_NOTE.to_owned(), sleep_note(0, 1000), sleep_note(1000, 1000)];
    let note_h = notes.iter().map(|n| text_h(text, n, t.small, sleep.note.w)).max().unwrap_or(0);
    vec![
        Parts::new("SleepSheet", sleep.sheet.rect(), [sleep.show.rect(), sleep.order.rect(), sleep.fit.rect()])
            .dense(t.mm(CONTROL_MM))
            .body(sleep.note, note_h),
    ]
}

#[cfg(test)]
mod tests {
    use super::super::Tab;
    use super::super::tests::{draw, tap};
    use super::*;
    use crate::platform::Waker;
    use crate::screens::settings::SystemSettings;
    use crate::store::Store;

    #[test]
    fn sleep_screen_sheet_saves_and_disables_order_and_fit_for_book_cover() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::at(dir.path().join("data"));
        let (t, screen) = (Theme::for_dpi(167), Rect::new(0, 0, 600, 800));
        let mut s = SystemSettings::new(&t, screen, store.clone(), Waker::new(|| {}));
        s.tab = Tab::Device;
        draw(&mut s, &t, 600, 800);
        assert_eq!(s.sleep_entry.rows[0].value.as_deref(), Some("Book cover"));
        let row = s.sleep_entry.row_rect(0);
        tap(&mut s, &t, screen, row);
        let sheet = |s: &SystemSettings| s.sleep_sheet.as_ref().unwrap().clone_state();
        assert_eq!(sheet(&s), (0, vec![0, 1], SLEEP_COVER_NOTE.into()));
        // Disabled rows ignore taps.
        let fit = s.sleep_sheet.as_ref().unwrap().fit.rect().columns(2, 0)[1];
        tap(&mut s, &t, screen, fit);
        assert_eq!(store.settings().sleep_fit, SleepFit::Fill);
        // Pictures enables them and the row shows it.
        let pictures = s.sleep_sheet.as_ref().unwrap().show.rect().columns(3, 0)[1];
        tap(&mut s, &t, screen, pictures);
        assert_eq!(store.settings().sleep_show, SleepShow::Pictures);
        assert_eq!(sheet(&s), (1, vec![], sleep_note(0, 0)));
        assert_eq!(s.sleep_entry.rows[0].value.as_deref(), Some("Pictures"));
        tap(&mut s, &t, screen, fit);
        let order = s.sleep_sheet.as_ref().unwrap().order.rect().columns(2, 0)[1];
        tap(&mut s, &t, screen, order);
        assert_eq!((store.settings().sleep_fit, store.settings().sleep_order), (SleepFit::Fit, SleepOrder::InOrder));
        assert_eq!(sleep_note(1, 2), format!("1 picture ready, 2 skipped. {SLEEP_FOLDER_NOTE}"));
    }
}
