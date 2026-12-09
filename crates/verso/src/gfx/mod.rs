//! Drawing: the canvas, text and icons.

mod canvas;
mod dither;
mod icons;
mod text;

#[cfg(test)]
pub use canvas::Color;
#[cfg(any(feature = "kindle", feature = "kobo", test))]
pub use canvas::RotateScratch;
pub(crate) use canvas::copy_inverted;
pub use canvas::{BLUE, Canvas, ColorMode, GREEN, ORANGE, PINK, Tint, YELLOW, highlight_gray, luma};
#[cfg(feature = "desktop")]
pub use canvas::{save_gray_png, save_rgba_png};
pub use dither::{dither_picture, dither_row};
pub use icons::{Icon, IconRenderer};
#[cfg(test)]
pub use text::shown_start;
pub use text::styled::{SpanStyle, StyledBlock, StyledPagination, StyledParagraph, StyledSpan, StyledWordHit};
pub use text::{
    Family, HAlign, TextRenderer, TextStyle, Weight, is_rtl_char, is_rtl_script, is_traditional_chinese, isolate_bidi,
    script_for_language, starts_rtl,
};
