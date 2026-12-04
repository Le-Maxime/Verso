//! The highlight style picker a long-press on Highlight opens, in the place
//! of the passage bar's cells or of the lookup card's action strip: the
//! three styles and, on colour screens, the five colours, with the
//! remembered choice (`Settings::highlight`) selected. One tap saves: a
//! style with the remembered colour, or a colour with the remembered style.
use crate::{
    annotations::{Color, Mark, Style},
    geom::Rect,
    gfx::Icon,
    ui::{
        gesture::Gesture,
        theme::Theme,
        widget::DrawCx,
        widgets::{Segment, Segmented},
    },
};

/// A style's icon, as the Notes list and a highlight's details show it.
pub fn style_icon(style: Style) -> Icon {
    match style {
        Style::Highlight => Icon::Highlighter,
        Style::Underline => Icon::Underline,
        Style::Strikethrough => Icon::Strikethrough,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Picked {
    /// Save the highlight with this style and colour.
    Mark(Mark),
    /// A touch outside: back to what the picker replaced.
    Close,
}

pub struct StylePicker {
    mark: Mark,
    styles: Segmented,
    /// Colour screens only.
    colors: Option<Segmented>,
    rect: Rect,
    /// The touch started outside the picker.
    outside: bool,
}
impl StylePicker {
    pub fn new(mark: Mark, color: bool) -> Self {
        let icons = Style::ALL.iter().map(|&s| Segment::Icon(style_icon(s))).collect();
        let styles = Segmented::new(icons, Style::ALL.iter().position(|&s| s == mark.style).unwrap_or(0));
        let colors = color.then(|| {
            let swatches = Color::ALL.iter().map(|c| Segment::Swatch(c.tint())).collect();
            Segmented::new(swatches, Color::ALL.iter().position(|&c| c == mark.color).unwrap_or(0))
        });
        Self { mark, styles, colors, rect: Rect::default(), outside: false }
    }
    /// Lays the rows out in `rect`: the colours under the styles when it
    /// has room for two rows, otherwise beside them.
    pub fn place(&mut self, t: &Theme, rect: Rect) {
        self.rect = rect;
        let gap = t.mm(1.5);
        let Some(colors) = &mut self.colors else {
            self.styles.place(rect);
            return;
        };
        if rect.h >= 2 * t.mm(7.0) + gap {
            let h = (rect.h - gap) / 2;
            self.styles.place(Rect { h, ..rect });
            colors.place(Rect { y: rect.bottom() - h, h, ..rect });
        } else {
            let n = (Style::ALL.len() + Color::ALL.len()) as i32;
            let w = (rect.w - gap) * Style::ALL.len() as i32 / n;
            self.styles.place(Rect { w, ..rect });
            colors.place(Rect { x: rect.x + w + gap, w: rect.w - w - gap, ..rect });
        }
    }
    #[cfg(test)]
    pub fn rect(&self) -> Rect {
        self.rect
    }
    pub fn on_gesture(&mut self, g: &Gesture) -> Option<Picked> {
        if let Gesture::Down(p) = *g {
            self.outside = !self.rect.contains(p);
        }
        if self.outside {
            return g.ends_touch().then_some(Picked::Close);
        }
        // Either row sees every touch: only the one it started on reports.
        if let Some(i) = self.styles.tapped(g) {
            return Some(Picked::Mark(Mark { style: Style::ALL[i], ..self.mark }));
        }
        let i = self.colors.as_mut()?.tapped(g)?;
        Some(Picked::Mark(Mark { color: Color::ALL[i], ..self.mark }))
    }
    /// Where a style's segment is, for tests.
    #[cfg(test)]
    pub fn style_rect(&self, style: Style) -> Rect {
        let i = Style::ALL.iter().position(|&s| s == style).unwrap();
        self.styles.rect().columns(Style::ALL.len(), 0)[i]
    }
    /// Where a colour's segment is, for tests; None on gray screens.
    #[cfg(test)]
    pub fn color_rect(&self, color: Color) -> Option<Rect> {
        let i = Color::ALL.iter().position(|&c| c == color).unwrap();
        Some(self.colors.as_ref()?.rect().columns(Color::ALL.len(), 0)[i])
    }
    /// The swatches are coloured: drawn with the default `Ui` refresh, never
    /// hinted `Fast`, which would binarize them.
    pub fn draw(&self, cx: &mut DrawCx) {
        self.styles.draw(cx);
        if let Some(colors) = &self.colors {
            colors.draw(cx);
        }
    }
}
