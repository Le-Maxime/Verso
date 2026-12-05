//! The part of an e-ink backend the Kindle and the Kobo share: the FBInk
//! display (`display`), the evdev touch and key devices (`input`), and the
//! signal, wake-eventfd and poll plumbing of the event loop (`event_loop`).
//! Device-specific facts come in as parameters, not from here.

pub mod display;
pub mod event_loop;
pub mod input;
