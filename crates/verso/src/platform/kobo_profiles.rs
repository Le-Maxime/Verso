//! What Verso knows about each Kobo model, keyed by FBInk's device id
//! (`FBInkState.device_id`). For now only the name people call the device.
//!
//! Source: FBInk's `fbink.h` and `fbink_device_id.c` (submodule at
//! 886f25f1). A Tolino running Tolino firmware gets its Kobo twin's id plus
//! `TOLINO_DEVICE_ID_OFFSET` (300): the Vision Color is 690, the Libra
//! Colour board it shares is 390.

/// FBInk's `TOLINO_DEVICE_ID_OFFSET`.
const TOLINO_OFFSET: u16 = 300;

/// What Verso's text calls the device: "Tolino" for Tolino ids, else "Kobo".
pub fn device_name(id: u16) -> &'static str {
    // Kobo ids run from 310 to 395 so far.
    if (300 + TOLINO_OFFSET..400 + TOLINO_OFFSET).contains(&id) { "Tolino" } else { "Kobo" }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tolino_ids_name_a_tolino() {
        // Vision Color, Shine 5 (Shine B&W) and Shine Color, then their Kobo
        // twins: Libra Colour, Clara BW and Clara Colour.
        for id in [690, 691, 693] {
            assert_eq!(device_name(id), "Tolino", "{id}");
        }
        for id in [390, 391, 393, 377, 389] {
            assert_eq!(device_name(id), "Kobo", "{id}");
        }
    }
}
