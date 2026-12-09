//! The Page view sheet for PDFs: view, crop and contrast, in place of the
//! text sheet. The page stays visible above it.
use crate::document::pdf::{PdfView, View};
use crate::geom::Rect;
use crate::gfx::HAlign;
use crate::ui::gesture::Gesture;
use crate::ui::theme::Theme;
use crate::ui::widget::DrawCx;
use crate::ui::widgets::{Segmented, Sheet, SideLabel, Step, Stepper, Toggle};
use std::time::Instant;

pub enum PageViewEvent {
    Close,
    Changed,
}

fn rows() -> [&'static str; 3] {
    [crate::i18n::tr("View"), crate::i18n::tr("Crop margins"), crate::i18n::tr("Contrast")]
}
fn views() -> [(&'static str, View); 3] {
    [
        (crate::i18n::tr("Page"), View::Page),
        (crate::i18n::tr("Width"), View::Width),
        (crate::i18n::tr("Columns"), View::Columns),
    ]
}
const ROW_MM: f32 = 11.5;

pub struct PageViewSheet {
    sheet: Sheet,
    rows: [Rect; 3],
    view: Segmented,
    crop: Toggle,
    contrast: Stepper,
}
impl PageViewSheet {
    /// The sheet's height, from the bottom of the screen: the title, three
    /// rows and a bottom gap.
    pub const HEIGHT_MM: f32 = 13.0 + 3.0 * ROW_MM + 6.0;

    pub fn new(t: &Theme, screen: Rect, pdf: &PdfView) -> Self {
        let sheet = Sheet::open(crate::i18n::tr("Page view"), t.mm(Self::HEIGHT_MM), screen, t);
        let top = sheet.content(t).y;
        let row_h = t.mm(ROW_MM);
        let rows = std::array::from_fn(|i| Rect::new(t.margin, top + i as i32 * row_h, screen.w - 2 * t.margin, row_h));
        // As in the text sheet: controls after the labels, at most 72 mm wide.
        let x = (t.margin + t.mm(32.0)).max(screen.w - t.margin - t.mm(72.0));
        let control = |r: Rect| Rect::new(x, r.y + (r.h - t.button_h) / 2, screen.w - t.margin - x, t.button_h);
        let views = views();
        let selected = views.iter().position(|&(_, v)| v == pdf.view).unwrap_or(0);
        let mut view = Segmented::texts(&views.map(|(label, _)| label), selected);
        view.place(control(rows[0]));
        let mut crop = Toggle::new(pdf.crop);
        crop.place(screen.w - t.margin, rows[1].center().y, t);
        let sign = |text: &str| SideLabel { text: text.into(), style: t.heading };
        let mut contrast = Stepper::new(sign("−"), sign("+"), "");
        contrast.place(control(rows[2]), t.mm(16.0));
        let mut s = Self { sheet, rows, view, crop, contrast };
        s.sync(pdf);
        s
    }
    fn sync(&mut self, pdf: &PdfView) {
        let steps = PdfView::CONTRAST;
        let v = steps.clamp(pdf.contrast);
        self.contrast.value = match v {
            0 => "0".into(),
            v if v < 0 => format!("−{}", -v),
            v => format!("+{v}"),
        };
        self.contrast.can_less = v > steps.min;
        self.contrast.can_more = v < steps.max;
    }
    fn step(&mut self, step: Step, pdf: &mut PdfView) {
        pdf.contrast = PdfView::CONTRAST.next(PdfView::CONTRAST.clamp(pdf.contrast), step == Step::More);
        self.sync(pdf);
    }
    pub fn deadline(&self) -> Option<Instant> {
        self.contrast.deadline()
    }
    /// A held contrast button repeats; true when it stepped.
    pub fn on_tick(&mut self, now: Instant, pdf: &mut PdfView) -> bool {
        let Some(step) = self.contrast.on_tick(now) else { return false };
        self.step(step, pdf);
        true
    }
    pub fn visual_state(&self) -> (bool, Option<Step>) {
        (self.sheet.is_pressed(), self.contrast.pressed())
    }

    pub fn on_gesture(&mut self, g: &Gesture, pdf: &mut PdfView) -> Option<PageViewEvent> {
        if self.sheet.on_gesture(g) {
            return Some(PageViewEvent::Close);
        }
        let before = pdf.clone();
        if let Some(i) = self.view.on_gesture(g) {
            pdf.view = views()[i].1;
        }
        if self.crop.on_gesture(g).is_some() {
            pdf.crop = self.crop.on;
        }
        if let Some(step) = self.contrast.on_gesture(g) {
            self.step(step, pdf);
        }
        (before != *pdf).then_some(PageViewEvent::Changed)
    }
    pub fn draw(&mut self, cx: &mut DrawCx) {
        self.sheet.draw(cx);
        for (r, label) in self.rows.iter().zip(rows()) {
            cx.line(label, cx.theme.body, *r, HAlign::Left);
        }
        self.view.draw(cx);
        self.crop.draw(cx);
        self.contrast.draw(cx);
    }
}

/// The sheet's rows, for `screens/fit_tests.rs`.
#[cfg(test)]
pub(super) fn fit_samples(t: &Theme, screen: Rect) -> Vec<crate::ui::fit::Parts> {
    let s = PageViewSheet::new(t, screen, &PdfView::default());
    vec![crate::ui::fit::Parts::new("PageViewSheet", s.sheet.rect(), [s.view.rect(), s.rows[1], s.contrast.rect()])]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::Point;

    #[test]
    fn controls_change_the_view_crop_and_contrast_within_its_steps() {
        let t = Theme::for_dpi(167);
        let mut pdf = PdfView { contrast: PdfView::CONTRAST.max - 1, ..PdfView::default() };
        let mut s = PageViewSheet::new(&t, Rect::new(0, 0, 600, 800), &pdf);
        let tap = |s: &mut PageViewSheet, pdf: &mut PdfView, p: Point| {
            s.on_gesture(&Gesture::Down(p), pdf);
            s.on_gesture(&Gesture::Tap(p), pdf)
        };
        let v = s.view.rect();
        let columns = Point::new(v.right() - v.w / 6, v.center().y);
        assert!(matches!(tap(&mut s, &mut pdf, columns), Some(PageViewEvent::Changed)));
        assert_eq!(pdf.view, View::Columns);
        let crop = s.crop.rect().center();
        assert!(matches!(tap(&mut s, &mut pdf, crop), Some(PageViewEvent::Changed)));
        assert!(!pdf.crop);
        let c = s.contrast.rect();
        let more = Point::new(c.right() - 2, c.center().y);
        assert!(matches!(tap(&mut s, &mut pdf, more), Some(PageViewEvent::Changed)));
        assert_eq!(pdf.contrast, PdfView::CONTRAST.max);
        assert!(tap(&mut s, &mut pdf, more).is_none(), "no step past the darkest");
    }
}
