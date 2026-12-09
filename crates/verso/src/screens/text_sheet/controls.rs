//! The Text sheet's stepped number control.

use super::*;

impl Number {
    pub(super) fn sync(&mut self, t: &Typography, l10n: L10n) {
        let v = (self.get)(t);
        self.stepper.value = (self.show)(v, l10n);
        self.stepper.can_less = v > self.steps.min;
        self.stepper.can_more = v < self.steps.max;
    }
    pub(super) fn step(&mut self, step: Step, t: &mut Typography, l10n: L10n) {
        (self.set)(t, self.steps.next((self.get)(t), step == Step::More));
        self.sync(t, l10n);
    }
}
