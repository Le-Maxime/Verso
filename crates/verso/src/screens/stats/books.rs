//! Reading Stats' Books tab: every book read or finished (`All`, most time
//! first) or only those finished (`Finished`, latest finish first), a page
//! at a time. A book deleted in Verso keeps its name from `stats/books.json`
//! and a `Removed` tag (its reading state went with it); a book finished
//! without time recorded here (before statistics, or imported from KOReader)
//! shows its finish date rather than `0 min · 0 pages`.
//!
//! Tapping a book opens its Book Stats sheet: a bottom sheet in portrait, a
//! side sheet in landscape, with its totals and its sessions, newest first,
//! paged.

use super::overview::{Sizes, draw_kpis};
use super::{compact, days, duration, grouped, line_h, long_date, pages, session_h, short_date, short_duration};
use crate::geom::Rect;
use crate::gfx::{HAlign, Icon, Weight};
use crate::platform::RefreshMode;
use crate::stats::Day;
use crate::stats::aggregate::{BookLine, Filter, History};
use crate::store::BookStateIds;
use crate::ui::gesture::{Direction, Gesture};
use crate::ui::theme::{FILL, INK, INK_FILL, INK2, INK3, LINE, PAPER, Theme};
use crate::ui::widget::{DrawCx, Press, PressEvent};
use crate::ui::widgets::{Pager, PagerEvent, Segmented, Sheet};

const FILTERS: [Filter; 2] = [Filter::All, Filter::Finished];

/// Where everything goes; see `BooksTab::place`.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Layout {
    count: Rect,
    pub(super) list: Rect,
}

pub struct BooksTab {
    pub filter: Filter,
    pub(super) filters: Segmented,
    pub(super) pager: Pager,
    pub(super) sheet: Option<BookSheet>,
    /// The ids with a reading state, read with the history: a book deleted
    /// in Verso has none.
    kept: BookStateIds,
    /// The listed book a touch started on.
    pressed: Option<usize>,
    press: Press,
    pub(super) l: Layout,
    pub(super) row_h: i32,
    screen: Rect,
}

impl BooksTab {
    pub fn new(kept: BookStateIds) -> Self {
        Self {
            filter: Filter::All,
            filters: Segmented::texts(&[crate::i18n::tr("All"), crate::i18n::tr("Finished")], 0),
            pager: Pager::new(1),
            sheet: None,
            kept,
            pressed: None,
            press: Press::default(),
            l: Layout::default(),
            row_h: 1,
            screen: Rect::default(),
        }
    }

    pub fn place(&mut self, t: &Theme, area: Rect, screen: Rect) {
        self.screen = screen;
        let compact = compact(t, screen);
        let short = screen.h < t.mm(100.0);
        let z = Sizes::new(t, compact);
        let top = Rect { h: z.seg_h, ..area };
        let filters = Rect { w: t.mm(40.0).min(area.w / 2), ..top };
        self.filters.place(filters);
        let pager_h = t.mm(if short { 9.5 } else { 10.5 });
        let list_y = top.bottom() + t.mm(1.6);
        let pager = Rect::new(area.x, area.bottom() - pager_h, area.w, pager_h);
        self.pager.place(pager, t);
        self.row_h = t.mm(if short {
            12.2
        } else if compact {
            13.6
        } else {
            14.5
        });
        self.l = Layout {
            count: Rect { x: filters.right() + t.mm(3.0), w: top.right() - filters.right() - t.mm(3.0), ..top },
            list: Rect::new(area.x, list_y, area.w, pager.y - list_y),
        };
    }

    pub fn per_page(&self) -> usize {
        (self.l.list.h / self.row_h).max(1) as usize
    }

    /// Lists `filter`'s books from the first page.
    pub fn set_filter(&mut self, filter: Filter, history: &History) {
        self.filter = filter;
        self.filters.selected = FILTERS.iter().position(|&f| f == filter).unwrap_or(0);
        self.pager.set(0, history.books(filter).len().div_ceil(self.per_page()));
    }

    /// The page holding the `first`th book.
    pub fn show_first(&mut self, first: usize, history: &History) {
        let pages = history.books(self.filter).len().div_ceil(self.per_page());
        self.pager.set(first / self.per_page(), pages);
    }

    pub fn first_shown(&self) -> usize {
        self.pager.page * self.per_page()
    }

    pub fn open_book(&mut self, t: &Theme, id: &str, history: &History) {
        let Some(book) = history.book(id) else { return };
        let removed = !self.is_kept(id);
        let sessions = history.sessions_of(id).len();
        self.sheet = Some(BookSheet::new(t, self.screen, book, sessions, removed));
    }

    /// After the files were read again: books may have been deleted or
    /// imported meanwhile. Keeps the page and the sheet open, but drops a
    /// held row: another book may sit at its index now.
    pub fn reload(&mut self, history: &History, kept: BookStateIds) {
        self.kept = kept;
        self.pressed = None;
        self.press = Press::default();
        self.show_first(self.first_shown(), history);
        if let Some(id) = self.sheet.as_ref().map(|s| s.id.clone()) {
            match history.book(&id) {
                Some(_) => {
                    let removed = !self.is_kept(&id);
                    self.sheet.as_mut().unwrap().removed = removed;
                }
                None => self.sheet = None,
            }
        }
    }

    pub(super) fn is_kept(&self, id: &str) -> bool {
        self.kept.contains(id)
    }

    /// The rows of the page shown, by index in the list.
    fn rows(&self, count: usize) -> Vec<(usize, Rect)> {
        let first = self.first_shown();
        let row = |k: usize| Rect { y: self.l.list.y + k as i32 * self.row_h, h: self.row_h, ..self.l.list };
        (first..(first + self.per_page()).min(count)).enumerate().map(|(k, i)| (i, row(k))).collect()
    }

    /// A page button pages the open sheet's sessions, or else the list.
    pub fn on_key(&mut self, key: crate::platform::KeyAction) -> bool {
        match &mut self.sheet {
            Some(sheet) => sheet.pager.on_key(key).is_some(),
            None => self.pager.on_key(key).is_some(),
        }
    }

    pub fn on_gesture(&mut self, g: &Gesture, t: &Theme, history: &History) {
        if let Some(sheet) = &mut self.sheet {
            if sheet.on_gesture(g) {
                self.sheet = None;
            }
            return;
        }
        if let Some(i) = self.filters.on_gesture(g) {
            self.set_filter(FILTERS[i], history);
            return;
        }
        if let Gesture::Swipe { dir, from, .. } = *g
            && self.l.list.contains(from)
            && matches!(dir, Direction::Left | Direction::Right)
        {
            self.pressed = None;
            self.press = Press::default();
            self.pager.on_swipe(dir);
            return;
        }
        if matches!(self.pager.on_gesture(g), Some(PagerEvent::Changed(_))) {
            return;
        }
        let books = history.books(self.filter);
        if let Gesture::Down(p) = *g {
            self.pressed = self.rows(books.len()).into_iter().find(|(_, r)| r.contains(p)).map(|(i, _)| i);
        }
        let Some(i) = self.pressed else { return };
        let row = self.rows(books.len()).into_iter().find(|&(j, _)| j == i).map(|(_, r)| r).unwrap_or_default();
        if self.press.on_gesture(g, row) == Some(PressEvent::Tap)
            && let Some(book) = books.get(i)
        {
            let id = book.id.clone();
            self.open_book(t, &id, history);
        }
        if !self.press.is_down() {
            self.pressed = None;
        }
    }

    pub fn draw(&mut self, cx: &mut DrawCx, history: &History) {
        let t = cx.theme;
        self.filters.draw(cx);
        let books = history.books(self.filter);
        self.pager.set(self.pager.page, books.len().div_ceil(self.per_page()));
        let count = match (self.filter, books.len()) {
            (Filter::All, 1) => "1 book".to_owned(),
            (Filter::All, n) => format!("{n} books"),
            (Filter::Finished, n) => format!("{n} finished"),
        };
        cx.line(&count, t.small.gray(INK2), self.l.count, HAlign::Right);
        let most = books.iter().map(|b| b.totals.secs).max().unwrap_or(0).max(1);
        let rows = self.rows(books.len());
        for (k, &(i, r)) in rows.iter().enumerate() {
            let book = books[i];
            let removed = !self.is_kept(&book.id);
            let pressed = self.pressed == Some(i) && self.press.is_down();
            let row =
                Row { book, removed, filter: self.filter, most, today: history.today(), last: k + 1 == rows.len() };
            row.draw(cx, r, pressed);
        }
        if books.is_empty() {
            let note = match self.filter {
                Filter::All => "No books read yet.",
                Filter::Finished => "No books finished yet.",
            };
            cx.paragraph(note, t.body.gray(INK2), self.l.list.inset_xy(0, self.l.list.h / 3), HAlign::Center);
        }
        self.pager.draw(cx);
        if let Some(sheet) = &mut self.sheet {
            sheet.draw(cx, history);
        }
    }
}

/// A book's name, or what stands for it when no record names it.
fn title(book: &BookLine) -> &str {
    if book.title.is_empty() { "Untitled" } else { &book.title }
}

/// `Finished 14 Oct 2026`, or `Finished` on a day nobody knows.
fn finished(book: &BookLine) -> String {
    match book.finished_dates.last() {
        Some(&day) => format!("Finished {}", long_date(day)),
        None => "Finished".into(),
    }
}

/// Where the book stands now. A book unfinished with finishes before is
/// being read again (a re-read, or a finish undone after one).
fn status(book: &BookLine) -> &'static str {
    match (book.finished, book.finished_dates.is_empty()) {
        (true, _) => "Finished",
        (false, true) => "Reading",
        (false, false) => "Reading again",
    }
}

/// One book in the list.
struct Row<'a> {
    book: &'a BookLine,
    removed: bool,
    filter: Filter,
    /// The most time any listed book has, for the bars.
    most: u64,
    today: Day,
    last: bool,
}

/// What a book's row says on the right, big then small: its time and
/// whether it is finished, or under `Finished` its latest finish and time.
/// A book without time recorded says so rather than `0 min`.
pub(super) fn right_side(b: &BookLine, filter: Filter, today: Day) -> (String, String) {
    let time = |none: &str| if b.totals.secs > 0 { short_duration(b.totals.secs) } else { none.to_owned() };
    match filter {
        Filter::All if b.totals.secs == 0 => ("Finished".into(), "No time logged".into()),
        Filter::All => (time(""), status(b).into()),
        Filter::Finished => {
            let day = b.finished_dates.last().map_or_else(|| "Finished".into(), |&d| short_date(d, today));
            (day, time("No time logged"))
        }
    }
}

impl Row<'_> {
    fn draw(&self, cx: &mut DrawCx, r: Rect, pressed: bool) {
        let t = cx.theme;
        let b = self.book;
        let (fg, fg2) = if pressed {
            cx.fill(r, INK_FILL);
            cx.hint(r, RefreshMode::Fast);
            (PAPER, PAPER)
        } else {
            (INK, INK2)
        };
        if !self.last && !pressed {
            cx.fill(Rect { y: r.bottom() - t.hairline, h: t.hairline, ..r }, LINE);
        }
        let bold = t.body.weight(Weight::SemiBold).gray(fg);
        let (main, sub) = right_side(b, self.filter, self.today);
        let chevron = t.icon_small;
        let right_w = cx.text.width(&main, bold).max(cx.text.width(&sub, t.caption)).ceil() as i32;
        let right = Rect::new(r.right() - chevron - t.mm(1.4) - right_w, r.y, right_w, r.h);
        cx.icon(
            Icon::ChevronRight,
            Rect { x: r.right() - chevron, w: chevron, ..r },
            chevron,
            if pressed { PAPER } else { INK2 },
        );
        let (main_h, sub_h) = (line_h(t.body), line_h(t.caption));
        let y = r.center().y - (main_h + sub_h) / 2;
        cx.line(&main, bold, Rect { y, h: main_h, ..right }, HAlign::Right);
        cx.line(&sub, t.caption.gray(fg2), Rect { y: y + main_h, h: sub_h, ..right }, HAlign::Right);
        // The left side: the title (and tag), the author and totals, a bar.
        let left = Rect { w: right.x - t.mm(2.5) - r.x, ..r };
        let bar = self.filter == Filter::All && b.totals.secs > 0;
        let block = line_h(t.body) + t.mm(0.45) + line_h(t.small) + if bar { t.mm(1.7) } else { 0 };
        let mut y = r.center().y - block / 2;
        let tag = "Removed";
        let tag_style = t.caption.weight(Weight::SemiBold).gray(fg2);
        let tag_w = if self.removed { cx.text.width(tag, tag_style).ceil() as i32 + 2 * t.mm(1.0) } else { 0 };
        let name = title(b);
        let room = left.w - if self.removed { tag_w + t.mm(1.2) } else { 0 };
        let name_w = (cx.text.width(name, bold).ceil() as i32).min(room).max(0);
        cx.line(name, bold, Rect::new(left.x, y, name_w, main_h), HAlign::Left);
        if self.removed {
            let h = line_h(t.caption);
            let pill = Rect::new(left.x + name_w + t.mm(1.2), y + (main_h - h) / 2, tag_w, h);
            cx.canvas.stroke_rounded_rect(
                pill,
                t.mm(0.7) as f32,
                t.hairline as f32,
                if pressed { PAPER } else { INK3 },
            );
            cx.line(tag, tag_style, pill, HAlign::Center);
        }
        y += main_h + t.mm(0.45);
        let mut parts: Vec<String> = Vec::new();
        if !b.authors.is_empty() {
            parts.push(crate::gfx::isolate_bidi(&b.authors).into_owned());
        }
        if b.totals.secs > 0 {
            parts.push(pages(b.totals.pages));
            parts.push(format!("{}d", b.days_read));
        } else {
            parts.push(finished(b));
        }
        cx.line(&parts.join(" · "), t.small.gray(fg2), Rect::new(left.x, y, left.w, line_h(t.small)), HAlign::Left);
        if bar {
            let track =
                Rect::new(left.x, y + line_h(t.small) + t.mm(1.0), (left.w * 72 / 100).min(t.mm(44.0)), t.mm(0.7));
            cx.fill(track, if pressed { INK2 } else { FILL });
            let w = (i64::from(track.w) * b.totals.secs as i64 / self.most as i64) as i32;
            cx.fill(Rect { w: w.max(1), ..track }, if pressed { PAPER } else { INK_FILL });
        }
    }
}

/// Where the Book Stats sheet's parts go.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct SheetLayout {
    sub: Rect,
    pub(super) kpis: Rect,
    dates: Rect,
    label: Rect,
    pub(super) list: Rect,
    /// The note in place of the totals, without time recorded.
    note: Rect,
}

/// One book's totals and sessions.
pub(super) struct BookSheet {
    pub(super) id: String,
    pub(super) sheet: Sheet,
    pub(super) pager: Pager,
    pub(super) l: SheetLayout,
    per_page: usize,
    removed: bool,
    compact: bool,
}

impl BookSheet {
    pub(super) fn new(t: &Theme, screen: Rect, book: &BookLine, sessions: usize, removed: bool) -> Self {
        let compact = compact(t, screen);
        let landscape = screen.w > screen.h;
        let z = Sizes::new(t, compact);
        let timed = book.totals.secs > 0;
        let (header, pad) = (t.mm(13.0), t.mm(3.5));
        let sub_h = line_h(t.small) + t.mm(2.0);
        let note_h = 2 * t.mm(2.8) + 3 * t.body.line_height().round() as i32;
        let name = title(book);
        // Above the sessions: the header, the line under it, the totals,
        // the dates and the sessions' label.
        let above =
            header + sub_h + z.kpis_h(t) + t.mm(1.6) + line_h(t.small) + t.mm(2.2) + line_h(t.section) + t.mm(0.8);
        let (row, pager_h) = (session_h(t), t.mm(7.5));
        let most = if landscape { screen.h } else { screen.h * if compact { 80 } else { 75 } / 100 };
        let mut per_page = ((most - above - pad - pager_h) / row).max(1) as usize;
        let height = match sessions {
            _ if !timed => header + sub_h + note_h + pad,
            n if n <= per_page => {
                per_page = n.max(1);
                above + per_page as i32 * row + pad
            }
            _ => above + per_page as i32 * row + pager_h + pad,
        };
        let sheet = if landscape {
            Sheet::side(name, screen.w * 62 / 100, true, screen, t)
        } else {
            Sheet::open(name, height, screen, t)
        };
        let c = sheet.content(t);
        let sub = Rect { h: line_h(t.small), ..c };
        let kpis = Rect { y: c.y + sub_h, h: z.kpis_h(t), ..c };
        let dates = Rect { y: kpis.bottom() + t.mm(1.6), h: line_h(t.small), ..c };
        let label = Rect { y: dates.bottom() + t.mm(2.2), h: line_h(t.section), ..c };
        let list_y = label.bottom() + t.mm(0.8);
        let list = Rect { y: list_y, h: per_page as i32 * row, ..c };
        let mut pager = Pager::new(sessions.div_ceil(per_page));
        pager.compact = true;
        // At the foot of a side sheet; under the sessions in a bottom one.
        let pager_y = if landscape { c.bottom() - pad - pager_h } else { list.bottom() };
        pager.place(Rect { y: pager_y, h: pager_h, ..c }, t);
        let l = SheetLayout { sub, kpis, dates, label, list, note: Rect { y: c.y + sub_h, h: note_h, ..c } };
        Self { id: book.id.clone(), sheet, pager, l, per_page, removed, compact }
    }

    /// True when it should close.
    fn on_gesture(&mut self, g: &Gesture) -> bool {
        if let Gesture::Swipe { dir, from, .. } = *g
            && self.sheet.rect().contains(from)
        {
            self.pager.on_swipe(dir);
            return false;
        }
        if self.pager.on_gesture(g).is_some() {
            return false;
        }
        self.sheet.on_gesture(g)
    }

    fn draw(&mut self, cx: &mut DrawCx, history: &History) {
        let t = cx.theme;
        self.sheet.draw(cx);
        let Some(book) = history.book(&self.id) else { return };
        let mut sub: Vec<String> = Vec::new();
        if !book.authors.is_empty() {
            sub.push(crate::gfx::isolate_bidi(&book.authors).into_owned());
        }
        if self.removed {
            sub.push("Removed from library".into());
        }
        sub.push(if book.finished { finished(book) } else { status(book).into() });
        cx.line(&sub.join(" · "), t.small.gray(INK2), self.l.sub, HAlign::Left);
        if book.totals.secs == 0 {
            let note = match book.finished_dates.last() {
                Some(&day) => format!("Marked finished on {}. ", long_date(day)),
                None => "Marked finished. ".into(),
            } + "No reading time was recorded in Verso (imported or finished earlier).";
            cx.canvas.stroke_rounded_rect(self.l.note, t.radius, t.hairline as f32, LINE);
            cx.paragraph(&note, t.body.gray(INK2), self.l.note.inset(t.mm(2.8)), HAlign::Left);
            return;
        }
        let z = Sizes::new(t, self.compact);
        let pace = book.totals.words_per_min().map_or_else(|| "–".to_owned(), |w| format!("{w} wpm"));
        let cells = [
            (duration(book.totals.secs), "Time read"),
            (pace, "Reading pace"),
            (grouped(book.totals.pages), "Pages read"),
            (days(book.days_read), "Days read"),
        ];
        draw_kpis(cx, self.l.kpis, &cells, &z);
        let mut dates = Vec::new();
        if let Some(first) = book.first_read {
            dates.push(format!("First read: {}", long_date(first)));
        }
        if let Some(&last) = book.finished_dates.last() {
            dates.push(format!("Finished: {}", long_date(last)));
        }
        cx.line(&dates.join(" · "), t.small.gray(INK2), self.l.dates, HAlign::Left);
        let sessions = history.sessions_of(&self.id);
        cx.section_label(&format!("Reading sessions ({})", sessions.len()), self.l.label);
        self.pager.set(self.pager.page, sessions.len().div_ceil(self.per_page));
        let first = (self.pager.page * self.per_page).min(sessions.len());
        let shown = &sessions[first..(first + self.per_page).min(sessions.len())];
        let today = history.today();
        super::draw_sessions(cx, self.l.list, shown, |e| short_date(e.day, today));
        self.pager.draw(cx);
    }
}

#[cfg(test)]
pub(super) fn fit_samples(t: &Theme, screen: Rect) -> Vec<crate::ui::fit::Parts> {
    use super::overview::kpi_cells;
    use crate::stats::Totals;
    use crate::ui::fit::Parts;
    let mut text = crate::gfx::TextRenderer::new();
    let s = super::tests::sample(t, screen);
    let b = &s.books;
    let panel = Rect::new(screen.x + t.margin, t.top_bar, screen.w - 2 * t.margin, screen.h - t.top_bar);
    let z = Sizes::new(t, compact(t, screen));
    let rows = (0..b.per_page()).map(|k| Rect { y: b.l.list.y + k as i32 * b.row_h, h: b.row_h, ..b.l.list });
    let mut parts = vec![
        Parts::new(
            "Reading stats books",
            panel,
            [s.tabs.rect(), b.filters.rect(), b.pager.rect()].into_iter().chain(rows),
        )
        .dense(z.seg_h)
        .title(b.l.count, text.width("999 finished", t.small).ceil() as i32),
    ];
    // A row keeps room for the title beside the widest right side.
    let bold = t.body.weight(Weight::SemiBold);
    let right = text.width("No time logged", t.caption).max(text.width("999h 59m", bold)).ceil() as i32;
    let left = b.l.list.w - right - t.icon_small - t.mm(1.4) - t.mm(2.5);
    parts.push(Parts::new("Reading stats book row", panel, []).title(Rect { w: left, ..b.l.list }, t.mm(30.0)));
    let book = BookLine {
        id: "a".into(),
        title: "The Left Hand of Darkness".into(),
        authors: "Ursula K. Le Guin".into(),
        totals: Totals { secs: 3600, pages: 40, chars: 60_000, timed_secs: 3000 },
        sessions: 40,
        days_read: 30,
        first_read: Day::parse("2026-11-01"),
        last_read: Day::parse("2026-11-30"),
        finished_dates: vec![],
        finished: false,
    };
    let sheet = BookSheet::new(t, screen, &book, 40, true);
    let title = sheet.sheet.title_rect(t).unwrap();
    parts.push(
        Parts::new("Reading stats book sheet", sheet.sheet.rect(), [sheet.pager.rect()])
            .dense(t.mm(7.5))
            .title(title, text.width("Speaker for the Dead", t.heading).ceil() as i32)
            .body(sheet.l.kpis, z.kpis_h(t))
            .body(sheet.l.list, session_h(t) * 3),
    );
    for (cell, label) in
        kpi_cells(sheet.l.kpis, &z).iter().zip(["Time read", "Reading pace", "Pages read", "Days read"])
    {
        let needed = text.width(&label.to_uppercase(), t.section).ceil() as i32;
        parts.push(Parts::new("Reading stats book sheet total label", panel, []).title(*cell, needed));
        let value = text.width("999 h 59 min", z.kpi_value).ceil() as i32;
        parts.push(Parts::new("Reading stats book sheet total", panel, []).title(*cell, value));
    }
    let untimed = BookLine { totals: Totals::default(), finished: true, ..book };
    let sheet = BookSheet::new(t, screen, &untimed, 0, false);
    let note = "Marked finished on 30 Sep 2026. No reading time was recorded in Verso (imported or finished earlier).";
    let needed = crate::ui::fit::text_h(&mut text, note, t.body, sheet.l.note.w - 2 * t.mm(2.8)) + 2 * t.mm(2.8);
    parts.push(Parts::new("Reading stats untimed book sheet", sheet.sheet.rect(), []).body(sheet.l.note, needed));
    parts
}
