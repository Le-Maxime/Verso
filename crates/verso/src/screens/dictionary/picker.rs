//! The dictionary picker that takes the lookup card's place: the
//! dictionaries that matched (or the sets to choose from), paged, with Back
//! and Manage dictionaries. The card builds the rows; this lays them out
//! and says what was tapped.
use crate::{
    geom::Rect,
    gfx::HAlign,
    i18n::L10n,
    ui::{
        gesture::Gesture,
        theme::{INK2, Theme},
        widget::DrawCx,
        widgets::{Button, ButtonKind, List, ListEvent, Pager, Row},
    },
};

/// What a gesture on the picker asks the card to do.
pub enum PickerEvent {
    Manage,
    Close,
    /// It switched between matches and sets: the rows are wanted again.
    Rows,
    /// The match at this index was tapped.
    Match(usize),
    /// The set at this index was tapped.
    Set(usize),
}

pub struct DictionaryPicker {
    /// Lists the sets rather than the matches.
    pub(super) sets: bool,
    pub(super) list: List,
    pub(super) pager: Pager,
    pub(super) set: Button,
    pub(super) back: Button,
    pub(super) manage: Button,
    status: Rect,
}

impl DictionaryPicker {
    pub fn new(l10n: L10n) -> Self {
        let button = |label| Button::new(label, ButtonKind::Secondary);
        Self {
            sets: false,
            list: List::new(vec![]),
            pager: Pager::new(1),
            set: button("".into()),
            back: button(l10n.t("lookup-picker-back").into_owned()),
            manage: button(l10n.t("lookup-manage").into_owned()),
            status: Rect::default(),
        }
    }

    pub fn place(&mut self, area: Rect, t: &Theme) {
        let gap = t.mm(2.0);
        let footer = Rect::new(area.x, area.bottom() - t.target, area.w, t.target);
        let back_w = t.mm(17.0);
        self.back.place(Rect::new(area.x, footer.y, back_w, footer.h), t);
        self.manage.place(Rect::new(area.x + back_w + gap, footer.y, area.w - back_w - gap, footer.h), t);
        self.pager.place(Rect::new(area.x, footer.y - t.target - gap, area.w, t.target), t);
        self.status = Rect::new(area.x, self.pager.rect().y - t.mm(6.5), area.w, t.mm(6.5));
        self.set.place(Rect::new(area.x, area.y, area.w, t.target), t);
        let list_y = area.y + t.target + gap;
        self.list.place(Rect::new(area.x, list_y, area.w, self.status.y - list_y), t.row2, 0);
    }

    /// Shows `rows` (matches or sets, as `sets` says), keeping the page
    /// when it still exists. `set_name` is the set the matches are from.
    pub fn set_rows(&mut self, rows: Vec<Row>, set_name: &str, l10n: L10n) {
        self.set.label = if self.sets {
            l10n.t("lookup-picker-choose-set").into_owned()
        } else {
            l10n.fmt("lookup-picker-set-change", &[("set", crate::gfx::isolate_bidi(set_name).into())])
        };
        self.list.rows = rows;
        self.pager.set(self.list.page, self.list.paging().pages());
        self.list.page = self.pager.page;
    }

    /// A page button pages the list; true when it moved.
    pub fn on_key(&mut self, key: crate::platform::KeyAction) -> bool {
        let Some(page) = self.pager.on_key(key) else { return false };
        self.list.page = page;
        true
    }

    /// Every gesture is the picker's while it shows.
    pub fn on_gesture(&mut self, g: &Gesture) -> Option<PickerEvent> {
        if self.manage.on_gesture(g) {
            return Some(PickerEvent::Manage);
        }
        if self.back.on_gesture(g) {
            if !self.sets {
                return Some(PickerEvent::Close);
            }
            self.sets = false;
            self.list.page = 0;
            return Some(PickerEvent::Rows);
        }
        if self.set.on_gesture(g) {
            self.sets = !self.sets;
            self.list.page = 0;
            return Some(PickerEvent::Rows);
        }
        self.pager.on_gesture(g);
        if let Gesture::Swipe { dir, .. } = g {
            self.pager.on_swipe(*dir);
        }
        self.list.page = self.pager.page;
        match self.list.on_gesture(g) {
            Some(ListEvent::Tapped(index)) if self.sets => Some(PickerEvent::Set(index)),
            Some(ListEvent::Tapped(index)) => Some(PickerEvent::Match(index)),
            _ => None,
        }
    }

    /// `status` is the switcher's counter, shown above the pager.
    pub fn draw(&mut self, cx: &mut DrawCx, status: &str) {
        let t = cx.theme;
        self.set.draw(cx);
        self.list.draw(cx);
        self.pager.draw(cx);
        self.back.draw(cx);
        self.manage.draw(cx);
        cx.line(status, t.small.gray(INK2), self.status, HAlign::Left);
    }
}
