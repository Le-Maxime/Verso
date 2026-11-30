//! Settings pages as data. A page is sections of rows, built from the stored
//! settings and the page's own state on every draw, so a change made
//! elsewhere (the Top Drawer, a failed save) shows without syncing code.
//! `SettingsPage` (screen.rs) lays the rows out, keeps their widgets by
//! `RowId` and hands touches back to the page as row events.
use std::time::Instant;

use crate::geom::Rect;
use crate::gfx::{Icon, TextRenderer};
use crate::platform::TextInput;
use crate::screens::{Action, EventCx};
use crate::ui::gesture::Gesture;
use crate::ui::theme::Theme;
use crate::ui::widget::DrawCx;
use crate::ui::widgets::ButtonKind;

use super::PageId;

/// A row's stable name on its page: its widget is kept by it, and its
/// touches come back with it.
pub(super) type RowId = &'static str;

/// Rows that stay together: in landscape a section is never split between
/// the two columns.
pub(super) struct Section {
    /// A section label above the rows.
    pub(super) label: Option<&'static str>,
    pub(super) rows: Vec<Row>,
}

impl Section {
    pub(super) fn new(rows: Vec<Row>) -> Self {
        Self { label: None, rows }
    }

    pub(super) fn labelled(label: &'static str, rows: Vec<Row>) -> Self {
        Self { label: Some(label), rows }
    }
}

pub(super) struct Row {
    pub(super) id: RowId,
    pub(super) label: String,
    pub(super) kind: Kind,
    /// A gray note below the row (beside a button where it fits).
    pub(super) note: Option<String>,
    /// The note's other texts (for a choice, the notes of its other options):
    /// the note keeps room for the tallest, so changing the row doesn't move
    /// the rows below it.
    pub(super) variants: Vec<String>,
    pub(super) enabled: bool,
}

pub(super) enum Kind {
    /// One of `options` in a row of segments, below its label. None is
    /// selected when the settings match none (a custom mix).
    Choice { options: Vec<&'static str>, selected: Option<usize> },
    /// A label beside an on/off switch.
    Switch { on: bool },
    /// A button across the column, or beside its note.
    Button { kind: ButtonKind, icon: Option<Icon> },
    /// A row that opens something (a page, a screen, a dialog): the label,
    /// a gray value on the right, an optional second line, and a chevron.
    Link { value: Option<String>, sub: Option<String> },
    /// Only a gray note (`Row::note`), close under the row above it.
    Note,
    /// Measured, drawn and touched by the page (`Page::custom_height` …).
    Custom,
}

impl Row {
    fn new(id: RowId, label: impl Into<String>, kind: Kind) -> Self {
        Self { id, label: label.into(), kind, note: None, variants: Vec::new(), enabled: true }
    }

    pub(super) fn choice(id: RowId, label: &str, options: Vec<&'static str>, selected: Option<usize>) -> Self {
        Self::new(id, label, Kind::Choice { options, selected })
    }

    pub(super) fn switch(id: RowId, label: &str, on: bool) -> Self {
        Self::new(id, label, Kind::Switch { on })
    }

    pub(super) fn button(id: RowId, label: &str, kind: ButtonKind) -> Self {
        Self::new(id, label, Kind::Button { kind, icon: None })
    }

    pub(super) fn link(id: RowId, label: impl Into<String>) -> Self {
        Self::new(id, label, Kind::Link { value: None, sub: None })
    }

    /// A gray note on its own, for what a section says as a whole.
    pub(super) fn text(id: RowId, note: impl Into<String>) -> Self {
        Self::new(id, "", Kind::Note).note(note)
    }

    pub(super) fn custom(id: RowId, label: &str) -> Self {
        Self::new(id, label, Kind::Custom)
    }

    pub(super) fn note(mut self, note: impl Into<String>) -> Self {
        self.note = Some(note.into());
        self
    }

    pub(super) fn variants(mut self, notes: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.variants = notes.into_iter().map(Into::into).collect();
        self
    }

    pub(super) fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// A link's value on the right.
    pub(super) fn value(mut self, text: impl Into<String>) -> Self {
        if let Kind::Link { value, .. } = &mut self.kind {
            *value = Some(text.into());
        }
        self
    }

    /// A link's second line.
    pub(super) fn sub(mut self, text: impl Into<String>) -> Self {
        if let Kind::Link { sub, .. } = &mut self.kind {
            *sub = Some(text.into());
        }
        self
    }

    /// A button's icon before its label.
    pub(super) fn icon(mut self, with: Icon) -> Self {
        if let Kind::Button { icon, .. } = &mut self.kind {
            *icon = Some(with);
        }
        self
    }
}

/// What a touch did to a row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RowEvent {
    /// A choice's option.
    Choose(usize),
    /// A switch's new value.
    Switch(bool),
    /// A button or a link.
    Tap,
}

/// A settings page: what it shows and what its rows do. A page owns its
/// state and builds its rows without side effects, from the `Store` and
/// that state only. The hooks with defaults are for the few pages that
/// need them.
pub(super) trait Page {
    fn id(&self) -> PageId;

    fn sections(&self) -> Vec<Section>;

    /// A row was changed or tapped. Save through `settings::save`; the next
    /// draw shows what was stored.
    fn on_row(&mut self, id: RowId, event: RowEvent, cx: &mut EventCx) -> Action;

    /// A custom row's height at width `w`.
    fn custom_height(&self, _id: RowId, _w: i32, _t: &Theme, _text: &mut TextRenderer) -> i32 {
        0
    }

    fn draw_custom(&mut self, _id: RowId, _rect: Rect, _cx: &mut DrawCx) {}

    /// A touch on the page goes to each custom row where it was last drawn.
    fn custom_gesture(&mut self, _id: RowId, _rect: Rect, _g: &Gesture, _cx: &mut EventCx) -> Action {
        Action::None
    }

    /// A dialog over the page, drawn last and touched first, while open.
    fn has_overlay(&self) -> bool {
        false
    }

    fn draw_overlay(&mut self, _cx: &mut DrawCx) {}

    fn overlay_gesture(&mut self, _g: &Gesture, _cx: &mut EventCx) -> Action {
        Action::None
    }

    /// Typed text, when the page has a field focused.
    fn on_text_input(&mut self, _input: &TextInput, _cx: &mut EventCx) -> bool {
        false
    }

    /// A worker has news for the page.
    fn on_background(&mut self, _cx: &mut EventCx) {}

    /// The screen pushed over the page closed.
    fn on_return(&mut self, _cx: &mut EventCx) {}

    /// When `on_tick` wants to be called.
    fn deadline(&self) -> Option<Instant> {
        None
    }

    fn on_tick(&mut self, _cx: &mut EventCx) -> Action {
        Action::None
    }

    /// The device is going to sleep.
    fn on_sleep(&mut self) {}

    /// Slow work to do once the frame saying so is on screen.
    fn has_pending_work(&self) -> bool {
        false
    }

    fn run_pending_work(&mut self, _cx: &mut EventCx) -> Action {
        Action::None
    }

    /// Work in the background that scripted screenshots wait for.
    fn busy(&self) -> bool {
        false
    }

    /// Whether turning the screen may rebuild the page now, besides an
    /// open overlay or pending work (which always hold it): something
    /// running that a rebuilt page would lose.
    fn can_auto_turn(&self) -> bool {
        true
    }

    /// The app refused to exit: drop any exit the page asked for.
    fn exit_refused(&mut self) {}
}
