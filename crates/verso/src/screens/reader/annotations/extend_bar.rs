//! The bar shown while a selection is extended across pages.

use super::*;

impl ExtendBar {
    pub fn new(t: &Theme, screen: Rect, l10n: L10n) -> Self {
        let rect = screen.split_bottom(t.mm(13.0)).0;
        let gap = t.mm(2.0);
        let w = (rect.w - 2 * t.margin - 3 * gap) / 4;
        let buttons =
            [l10n.t("extend-previous"), l10n.t("extend-next"), l10n.t("extend-done"), l10n.t("extend-cancel")]
                .into_iter()
                .enumerate()
                .map(|(i, label)| {
                    let mut b = Button::new(label, ButtonKind::Secondary);
                    b.place(Rect::new(t.margin + i as i32 * (w + gap), rect.y, w, t.target), t);
                    b
                })
                .collect();
        Self { buttons, rect, owns: false }
    }
    pub fn draw(&mut self, cx: &mut DrawCx, page: usize, pages: usize, busy: bool) {
        cx.fill(self.rect, PAPER);
        self.buttons[0].enabled = page > 0 && !busy;
        self.buttons[1].enabled = page + 1 < pages && !busy;
        // Done waits for the passage's text, which the passage bar acts on.
        self.buttons[2].enabled = !busy;
        for b in &self.buttons {
            b.draw(cx);
        }
    }
    /// Returns whether the bar owns this touch. Ownership is decided by where
    /// the touch starts, so a drag that began on a selection handle (which
    /// takes priority over the buttons under it) is never swallowed on its way
    /// through the strip, and a touch that began on the bar never reaches the
    /// selection.
    pub fn gesture(&mut self, g: &Gesture, on_handle: bool) -> (bool, Option<usize>) {
        if let Gesture::Down(p) = *g {
            self.owns = self.rect.contains(p) && !on_handle;
        }
        if !self.owns {
            return (false, None);
        }
        if g.ends_touch() {
            self.owns = false;
        }
        let e = self.buttons.iter_mut().position(|b| b.on_gesture(g));
        (true, e)
    }
}
