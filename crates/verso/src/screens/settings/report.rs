//! The sheet that says where a problem report made from Settings was saved.
use crate::geom::Rect;
use crate::gfx::HAlign;
use crate::ui::gesture::Gesture;
use crate::ui::theme::{INK2, Theme};
use crate::ui::widget::DrawCx;
use crate::ui::widgets::{Button, ButtonKind, Sheet};

/// Confirmation sheet showing where a manually created problem report was saved.
pub(super) struct ReportSheet {
    sheet: Sheet,
    filename: String,
    body: Rect,
    ok: Button,
}

impl ReportSheet {
    pub(super) fn new(t: &Theme, screen: Rect, filename: String) -> Self {
        let sheet = Sheet::open(crate::i18n::tr("Problem report saved"), t.mm(64.0).min(screen.h), screen, t);
        let c = sheet.content(t);
        let mut ok = Button::new(crate::i18n::tr("OK"), ButtonKind::Primary);
        ok.place(Rect::new(c.x, c.bottom() - t.margin - t.button_h, c.w, t.button_h), t);
        let body = Rect { h: (ok.rect().y - c.y - t.mm(3.0)).max(0), ..c };
        Self { sheet, filename, body, ok }
    }

    fn message(&self) -> String {
        if crate::i18n::is_ru() {
            format!(
                "Сохранено в:\nverso/reports/{}\n\nСкопируйте через Передачу по Wi-Fi → Файлы → Отчёты (или по USB) и приложите к сообщению об ошибке. Названия книг удалены.",
                self.filename,
            )
        } else {
            format!(
                "Saved to:\nverso/reports/{}\n\nCopy it with Wi-Fi transfer → Files → Reports (or over USB) and attach it to a bug report. Book names have been removed.",
                self.filename,
            )
        }
    }

    pub(super) fn draw(&self, cx: &mut DrawCx) {
        self.sheet.draw(cx);
        cx.paragraph(&self.message(), cx.theme.small.gray(INK2), self.body, HAlign::Left);
        self.ok.draw(cx);
    }

    pub(super) fn on_gesture(&mut self, g: &Gesture) -> bool {
        self.sheet.on_gesture(g) || self.ok.on_gesture(g)
    }
}

/// The sheet, for `screens/fit_tests.rs`.
#[cfg(test)]
pub(super) fn fit_samples(t: &Theme, screen: Rect, text: &mut crate::gfx::TextRenderer) -> Vec<crate::ui::fit::Parts> {
    use crate::ui::fit::{Parts, text_h};
    let report = ReportSheet::new(t, screen, "report-20261122-123000.txt".into());
    vec![
        Parts::new("ReportSheet", report.sheet.rect(), [report.ok.rect()])
            .body(report.body, text_h(text, &report.message(), t.small, report.body.w)),
    ]
}
