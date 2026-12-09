//! The Text sheet's stepped number control.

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
