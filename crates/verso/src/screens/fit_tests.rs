//! Every sheet fits every screen: one sweep over `ui::fit::SCREENS` and the
//! samples each screen module builds (see `ui/fit.rs`), in Inter and in a
//! serif interface font (Literata), which is scaled to Inter's capitals.

use crate::geom::Rect;
use crate::gfx::TextRenderer;
use crate::ui::fit::{SCREENS, check};
use crate::ui::theme::Theme;

#[test]
fn every_sheet_fits_every_screen() {
    let mut serif = TextRenderer::new();
    let literata = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/fonts/Literata-Regular.ttf");
    assert!(serif.set_ui_font(Some(("Literata", &literata))));
    let mut errors = Vec::new();
    for &loc in crate::i18n::locales() {
        for (font, text) in [("Inter", &mut TextRenderer::new()), ("Literata", &mut serif)] {
            for (w, h, dpi) in SCREENS {
                let (t, screen) = (Theme::for_dpi(dpi), Rect::new(0, 0, w, h));
                let mut samples = super::books::fit_samples(&t, screen, text, loc);
                samples.extend(super::settings::fit_samples(&t, screen, text, loc));
                samples.extend(super::prompts::fit_samples(&t, screen, text, loc));
                samples.extend(super::transfer::fit_samples(&t, screen, text, loc));
                samples.extend(super::update::fit_samples(&t, screen, text, loc));
                samples.extend(super::downloads::fit_samples(&t, screen, text, loc));
                samples.extend(super::get_dictionaries::fit_samples(&t, screen, text, loc));
                samples.extend(super::untested::fit_samples(&t, screen, text, loc));
                samples.extend(super::koreader_import::fit_samples(&t, screen, text, loc));
                samples.extend(super::setup::fit_samples(&t, screen, text, loc));
                samples.extend(super::stats::fit_samples(&t, screen, text, loc));
                samples.extend(super::footnote::fit_samples(&t, screen, loc));
                samples.extend(super::text_sheet::fit_samples(&t, screen, loc));
                samples.extend(super::page_view::fit_samples(&t, screen, loc));
                samples.extend(super::reader_menu::fit_samples(&t, screen, text, loc));
                samples.extend(super::reader::fit_samples(&t, screen, text, loc));
                samples.extend(super::dictionary::fit_samples(&t, screen, loc));
                samples.extend(super::dictionaries::fit_samples(&t, screen, text, loc));
                for parts in &samples {
                    errors
                        .extend(check(&t, screen, parts).into_iter().map(|e| format!("[{}] {font}: {e}", loc.code())));
                }
            }
        }
    }
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}
