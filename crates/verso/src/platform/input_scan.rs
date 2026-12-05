//! What an input device is for, read from its capability bits by the rules
//! of FBInk's `fbink_input_scan` (`fbink_input_scan.c`: `test_pointers`,
//! `test_key`, `test_platform_keys`), cut down to what Verso reads. The
//! ioctls are in `eink/input.rs`; this part is pure, so tests feed it bits.
//!
//! - A **touchscreen** has `ABS_MT_POSITION_X` and `_Y` (Qt's rule, which
//!   FBInk falls back to for old drivers).
//! - Kobo's key codes name the key roles: `KEY_POWER` the power button,
//!   `KEY_H` or `KEY_F1` the sleep cover, and `KEY_F23` with `KEY_F24`
//!   the page buttons. A full keyboard (codes 1 to 31, Escape to D) gets
//!   none: KOReader leaves keyboards out of its scan, and a USB keyboard has
//!   `KEY_H` and `KEY_F1`.
//! - `EV_MSC MSC_RAW` is where NTX boards send their gyro's reports, on the
//!   device with the buttons. Codes 0x17 to 0x1a are the four ways the device
//!   is held; the model's `RotationMap` says which is which.

use super::Orientation;
use super::touch::{ABS_MT_POSITION_X, ABS_MT_POSITION_Y, ABS_MT_SLOT};

// Codes from <linux/input-event-codes.h>.
pub const KEY_H: u16 = 35;
pub const KEY_F1: u16 = 59;
pub const KEY_POWER: u16 = 116;
pub const KEY_F23: u16 = 193;
pub const KEY_F24: u16 = 194;
pub const MSC_RAW: u16 = 0x03;

/// A bit for each key (KEY_MAX is 0x2ff).
pub const KEY_BYTES: usize = 96;

#[derive(Clone)]
pub struct KeyBits(pub [u8; KEY_BYTES]);

impl Default for KeyBits {
    fn default() -> Self {
        Self([0; KEY_BYTES])
    }
}

impl KeyBits {
    pub fn has(&self, code: u16) -> bool {
        self.0.get(code as usize / 8).is_some_and(|b| b & (1 << (code % 8)) != 0)
    }
}

/// A device's capability bits: `EVIOCGBIT` for `EV_KEY`, `EV_ABS` (ABS_MAX
/// is 0x3f) and `EV_MSC` (MSC_MAX is 0x07).
#[derive(Clone, Default)]
pub struct Caps {
    pub keys: KeyBits,
    pub abs: u64,
    pub msc: u64,
}

/// What a device is for. One device can be several (NTX boards put the power
/// button, the cover, the page buttons and the gyro on one).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Roles {
    pub touchscreen: bool,
    pub power: bool,
    pub cover: bool,
    pub page_keys: bool,
    pub rotation: bool,
}

impl Caps {
    fn has_abs(&self, code: u16) -> bool {
        code < 64 && self.abs & (1 << code) != 0
    }

    /// The panel numbers its fingers' slots (`ABS_MT_SLOT`).
    pub fn slotted(&self) -> bool {
        self.has_abs(ABS_MT_SLOT)
    }

    pub fn roles(&self) -> Roles {
        let has = |code| self.keys.has(code);
        let keys = !(1..32).all(has); // not a full keyboard
        Roles {
            touchscreen: self.has_abs(ABS_MT_POSITION_X) && self.has_abs(ABS_MT_POSITION_Y),
            power: keys && has(KEY_POWER),
            cover: keys && (has(KEY_H) || has(KEY_F1)),
            page_keys: keys && has(KEY_F23) && has(KEY_F24),
            rotation: self.msc & (1 << MSC_RAW) != 0,
        }
    }
}

impl Roles {
    /// "power, page keys, rotation", or "nothing" for the log.
    #[cfg_attr(not(feature = "kobo"), allow(dead_code))]
    pub fn describe(&self) -> String {
        let named = [
            (self.touchscreen, "touchscreen"),
            (self.power, "power"),
            (self.cover, "cover"),
            (self.page_keys, "page keys"),
            (self.rotation, "rotation"),
        ];
        let names: Vec<_> = named.into_iter().filter(|(on, _)| *on).map(|(_, name)| name).collect();
        if names.is_empty() { "nothing".into() } else { names.join(", ") }
    }
}

/// What each of the gyro's reports means: the orientations for codes 0x17,
/// 0x18, 0x19 and 0x1a, in that order.
pub type RotationMap = [Orientation; 4];

/// The orientation a gyro report asks for; `None` for the face up and face
/// down reports (0x1b, 0x1c) and anything else.
pub fn rotation(map: &RotationMap, value: i32) -> Option<Orientation> {
    usize::try_from(value - 0x17).ok().and_then(|i| map.get(i)).copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    const BTN_TOUCH: u16 = 0x14a;
    const ABS_MT_TRACKING_ID: u16 = 0x39;

    fn caps(keys: &[u16], abs: &[u16], msc: &[u16]) -> Caps {
        let mut caps = Caps::default();
        for &code in keys {
            caps.keys.0[code as usize / 8] |= 1 << (code % 8);
        }
        caps.abs = abs.iter().fold(0, |bits, code| bits | 1 << code);
        caps.msc = msc.iter().fold(0, |bits, code| bits | 1 << code);
        caps
    }

    #[test]
    fn devices_are_classified_by_their_capability_bits() {
        let roles = |keys: &[u16], abs: &[u16], msc: &[u16]| caps(keys, abs, msc).roles();
        let none = Roles::default();
        let mt = [ABS_MT_SLOT, ABS_MT_POSITION_X, ABS_MT_POSITION_Y, ABS_MT_TRACKING_ID];
        // A touch panel; BTN_TOUCH isn't a key.
        let panel = caps(&[BTN_TOUCH], &mt, &[]);
        assert_eq!(panel.roles(), Roles { touchscreen: true, ..none });
        assert!(panel.slotted());
        // A snow panel has no slots.
        assert!(!caps(&[BTN_TOUCH], &mt[1..], &[]).slotted());
        // The NTX device of the Forma and the Libras: everything at once.
        assert_eq!(
            roles(&[KEY_F1, KEY_POWER, KEY_F23, KEY_F24], &[], &[MSC_RAW]),
            Roles { power: true, cover: true, page_keys: true, rotation: true, ..none }
        );
        // A Clara: the power button and the Elipsa's cover code, no page keys.
        assert_eq!(roles(&[KEY_H, KEY_POWER], &[], &[]), Roles { power: true, cover: true, ..none });
        // Page buttons need both keys.
        assert_eq!(roles(&[KEY_POWER, KEY_F23], &[], &[]), Roles { power: true, ..none });
        // A USB keyboard has the cover's codes but is left alone.
        let keyboard: Vec<u16> = (1..=88).chain([KEY_POWER]).collect();
        assert_eq!(roles(&keyboard, &[], &[]), none);
        // A mouse's buttons aren't keys; an accelerometer's x y z aren't a touchscreen.
        assert_eq!(roles(&[0x110, 0x111], &[0, 1], &[]), none);
        assert_eq!(roles(&[], &[0, 1, 2], &[]), none);
        assert_eq!(none.describe(), "nothing");
        assert_eq!(roles(&[KEY_POWER, KEY_F23, KEY_F24], &[], &[MSC_RAW]).describe(), "power, page keys, rotation");
    }
}
