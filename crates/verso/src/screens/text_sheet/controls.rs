//! The Text sheet's own controls: a stepped number and a toggle cell.

use super::*;

impl Number {
    pub(super) fn sync(&mut self, t: &Typography) {
        let v = (self.get)(t);
        self.stepper.value = (self.show)(v);
        self.stepper.can_less = v > self.steps.min;
        self.stepper.can_more = v < self.steps.max;
    }
    pub(super) fn step(&mut self, step: Step, t: &mut Typography) {
        (self.set)(t, self.steps.next((self.get)(t), step == Step::More));
        self.sync(t);
    }
}

impl ToggleCell {
    pub(super) fn new(label: &'static str, on: bool, cell: Rect, t: &Theme) -> Self {
        let mut toggle = Toggle::new(on);
        toggle.place(cell.right(), cell.center().y, t);
        Self { label, cell, toggle, press: Press::default() }
    }
    pub(super) fn on_gesture(&mut self, g: &Gesture) -> Option<bool> {
        if matches!(self.press.on_gesture(g, self.cell), Some(PressEvent::Tap | PressEvent::LongPressEnd)) {
            self.toggle.on = !self.toggle.on;
            return Some(self.toggle.on);
        }
        None
    }
    pub(super) fn draw(&self, cx: &mut DrawCx) {
        let t = cx.theme;
        let label_w = (self.toggle.rect().x - self.cell.x - t.mm(1.2)).max(0);
        let label_rect = Rect::new(self.cell.x, self.cell.y, label_w, self.cell.h);
        let style = if cx.text.width(self.label, t.body) <= label_w as f32 { t.body } else { t.small };
        cx.line(self.label, style, label_rect, HAlign::Left);
        self.toggle.draw(cx);
    }
}
