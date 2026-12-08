//! A single-line field. Cursor positions always lie on grapheme boundaries.
use unicode_segmentation::{GraphemeCursor, UnicodeSegmentation};

use crate::geom::Rect;
use crate::gfx::{HAlign, TextRenderer, TextStyle};
use crate::platform::TextInput;
use crate::ui::gesture::Gesture;
use crate::ui::theme::{INK, INK2};
use crate::ui::widget::{DrawCx, Press, PressEvent};

#[derive(Default)]
pub struct TextField {
    value: String,
    cursor: usize,
    rect: Rect,
    press: Press,
    pub focused: bool,
    /// The most characters typing can reach.
    pub limit: Option<usize>,
    /// Shown while empty and unfocused.
    pub placeholder: &'static str,
}

impl TextField {
    pub fn new(placeholder: &'static str) -> Self {
        Self { placeholder, ..Self::default() }
    }
    pub fn value(&self) -> &str {
        &self.value
    }
    pub fn place(&mut self, rect: Rect) {
        self.rect = rect;
    }
    pub fn on_gesture(&mut self, g: &Gesture) -> bool {
        matches!(self.press.on_gesture(g, self.rect), Some(PressEvent::Tap | PressEvent::LongPressEnd))
    }
    /// Returns true only when the text changed (cursor movement is still drawn).
    pub fn edit(&mut self, input: &TextInput) -> bool {
        if let (TextInput::Insert(text), Some(limit)) = (input, self.limit) {
            let room = limit.saturating_sub(self.value.chars().count());
            let text = text.chars().filter(|c| !c.is_control()).take(room).collect();
            return edit(&mut self.value, &mut self.cursor, &TextInput::Insert(text));
        }
        edit(&mut self.value, &mut self.cursor, input)
    }
    pub fn draw(&self, cx: &mut DrawCx) {
        let t = cx.theme;
        cx.canvas.stroke_rounded_rect(self.rect, t.radius, t.border as f32, INK);
        let inner = self.rect.inset_xy(t.mm(2.0), 0);
        if self.value.is_empty() && !self.focused {
            cx.line(self.placeholder, t.body.gray(INK2), inner, HAlign::Left);
            return;
        }
        let budget = (inner.w - t.mm(2.0)).max(1) as f32;
        let start = scroll_start(cx.text, &self.value, self.cursor, t.body, budget);
        cx.line(&self.value[start..], t.body, inner, HAlign::Left);
        if self.focused {
            let x = inner.x + cx.text.width(&self.value[start..self.cursor], t.body).ceil() as i32;
            cx.fill(
                Rect::new(x.min(inner.right() - t.hairline), inner.y + t.mm(2.0), t.hairline, inner.h - t.mm(4.0)),
                INK,
            );
        }
    }
}

/// Where the field's shown text starts: the earliest grapheme start whose
/// text up to the cursor fits in `budget` (widths only grow going back),
/// found by bisection instead of shaping each. Text that fits whole is
/// measured once.
fn scroll_start(text: &mut TextRenderer, value: &str, cursor: usize, style: TextStyle, budget: f32) -> usize {
    if text.width(&value[..cursor], style) <= budget {
        return 0;
    }
    let starts: Vec<usize> = value[..cursor].grapheme_indices(true).map(|(i, _)| i).collect();
    let first_fit = starts.partition_point(|&i| text.width(&value[i..cursor], style) > budget);
    starts.get(first_fit).copied().unwrap_or(cursor)
}

/// The grapheme boundary at or after `at`.
fn snap(value: &str, at: usize) -> usize {
    let mut c = GraphemeCursor::new(at, value.len(), true);
    if c.is_boundary(value, 0).unwrap_or(true) {
        return at;
    }
    c.next_boundary(value, 0).ok().flatten().unwrap_or(value.len())
}

/// Applies one edit to `value` at `cursor` (a byte offset kept on grapheme
/// boundaries). Inserted control characters are dropped. Returns true only
/// when the text changed. Shared by the single-line field and the text area.
pub(crate) fn edit(value: &mut String, cursor: &mut usize, input: &TextInput) -> bool {
    // Edits only insert or delete, so the length tells whether one changed it.
    let len = value.len();
    let previous =
        |value: &str, cursor: usize| value[..cursor].grapheme_indices(true).next_back().map_or(0, |(i, _)| i);
    let next = |value: &str, cursor: usize| value[cursor..].graphemes(true).next().map_or(cursor, |g| cursor + g.len());
    match input {
        TextInput::Insert(text) => {
            let text: String = text.chars().filter(|c| !c.is_control()).collect();
            value.insert_str(*cursor, &text);
            *cursor += text.len();
            // An inserted combining mark/ZWJ may merge with adjacent text.
            *cursor = snap(value, *cursor);
        }
        TextInput::Backspace => {
            let start = previous(value, *cursor);
            value.replace_range(start..*cursor, "");
            *cursor = start;
        }
        TextInput::Delete => {
            let end = next(value, *cursor);
            value.replace_range(*cursor..end, "");
        }
        TextInput::Left => *cursor = previous(value, *cursor),
        TextInput::Right => *cursor = next(value, *cursor),
        TextInput::Home => *cursor = 0,
        TextInput::End => *cursor = value.len(),
        TextInput::Clear => {
            value.clear();
            *cursor = 0;
        }
        TextInput::Submit | TextInput::Dismiss => {}
    }
    *cursor = snap(value, *cursor);
    value.len() != len
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn edits_whole_graphemes_and_inserts_at_cursor() {
        let mut f = TextField::default();
        f.edit(&TextInput::Insert("Яe\u{301}👩‍👩‍👧‍👦Z".into()));
        f.edit(&TextInput::Left);
        f.edit(&TextInput::Backspace);
        assert_eq!(f.value(), "Яe\u{301}Z");
        f.edit(&TextInput::Left);
        f.edit(&TextInput::Delete);
        assert_eq!(f.value(), "ЯZ");
        f.edit(&TextInput::Insert("ё".into()));
        assert_eq!(f.value(), "ЯёZ");
        f.edit(&TextInput::Home);
        assert!(!f.edit(&TextInput::Backspace));
        f.edit(&TextInput::End);
        assert!(!f.edit(&TextInput::Delete));
        f.edit(&TextInput::Clear);
        assert_eq!(f.value(), "");
        f.edit(&TextInput::Insert("e".into()));
        f.edit(&TextInput::Insert("\u{301}".into()));
        f.edit(&TextInput::Backspace);
        assert!(f.value().is_empty());
    }

    #[test]
    fn scroll_start_is_the_bisection_over_every_grapheme() {
        let style = crate::ui::theme::Theme::for_dpi(300).body;
        let mut text = TextRenderer::new();
        let value = "Short then much longer text, Яé 👩‍👩‍👧‍👦 and more words to scroll past";
        for budget in [40.0, 300.0, 5000.0] {
            for (cursor, _) in value.grapheme_indices(true).chain([(value.len(), "")]) {
                let starts: Vec<usize> = value[..cursor].grapheme_indices(true).map(|(i, _)| i).collect();
                let first_fit = starts.partition_point(|&i| text.width(&value[i..cursor], style) > budget);
                let old = starts.get(first_fit).copied().unwrap_or(cursor);
                assert_eq!(scroll_start(&mut text, value, cursor, style, budget), old, "{budget} {cursor}");
            }
        }
    }
}
