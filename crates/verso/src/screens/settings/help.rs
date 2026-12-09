//! Settings → Help: run first-time setup again, and create a problem
//! report (built on its own thread; a sheet says where it was saved).
use crate::report::Building;
use crate::screens::setup::SetupScreen;
use crate::screens::{Action, EventCx};
use crate::ui::gesture::Gesture;
use crate::ui::widget::DrawCx;
use crate::ui::widgets::ButtonKind;

use super::model::{Page, Row, RowEvent, RowId, Section};
use super::report::ReportSheet;
use super::{Env, PageId};

pub(super) struct HelpPage {
    env: Env,
    /// The report being built.
    report: Option<Building>,
    sheet: Option<ReportSheet>,
}

impl HelpPage {
    pub(super) fn new(env: Env) -> Self {
        Self { env, report: None, sheet: None }
    }

    fn start_report(&mut self) {
        self.report = Some(Building::start(self.env.store.root(), self.env.waker.clone()));
    }
}

impl Page for HelpPage {
    fn id(&self) -> PageId {
        PageId::Help
    }

    fn sections(&self) -> Vec<Section> {
        let l10n = self.env.store.l10n();
        let creating = self.report.is_some();
        let label = l10n.t(if creating { "help-creating-report" } else { "help-create-report" });
        vec![
            Section::new(vec![
                Row::button("setup", l10n.t("help-run-setup"), ButtonKind::Secondary)
                    .keywords(l10n.keywords("help-kw-setup"))
                    .note(l10n.t("help-run-setup-note")),
            ]),
            Section::new(vec![
                Row::button("report", label, ButtonKind::Secondary)
                    .search(l10n.t("help-create-report"))
                    .keywords(l10n.keywords("help-kw-report"))
                    .note(l10n.t("help-create-report-note"))
                    .enabled(!creating),
            ]),
            Section::new(vec![
                Row::link("about", PageId::About.title(l10n))
                    .value(PageId::About.summary(&self.env.store))
                    .opens(PageId::About),
            ]),
        ]
    }

    fn on_row(&mut self, id: RowId, event: RowEvent, cx: &mut EventCx) -> Action {
        match (id, event) {
            ("setup", RowEvent::Tap) => {
                let (store, waker) = (self.env.store.clone(), self.env.waker.clone());
                let setup = SetupScreen::new(cx.theme, cx.screen, store, waker, false);
                return Action::Push(Box::new(setup.with_open_book(self.env.open_book.clone())));
            }
            ("report", RowEvent::Tap) if self.report.is_none() => self.start_report(),
            ("about", RowEvent::Tap) => return Action::Push(PageId::About.open(cx.theme, cx.screen, &self.env)),
            _ => {}
        }
        Action::None
    }

    fn has_overlay(&self) -> bool {
        self.sheet.is_some()
    }

    fn draw_overlay(&mut self, cx: &mut DrawCx) {
        if let Some(sheet) = &self.sheet {
            sheet.draw(cx);
        }
    }

    fn overlay_gesture(&mut self, g: &Gesture, _cx: &mut EventCx) -> Action {
        if self.sheet.as_mut().is_some_and(|s| s.on_gesture(g)) {
            self.sheet = None;
        }
        Action::None
    }

    fn on_background(&mut self, cx: &mut EventCx) {
        let Some(result) = self.report.as_ref().and_then(Building::finished) else { return };
        self.report = None;
        match result {
            Ok(filename) => self.sheet = Some(ReportSheet::new(cx.theme, cx.screen, filename, cx.l10n)),
            Err(e) => {
                log::error!("creating problem report: {e:#}");
                cx.toast(cx.l10n.t("report-failed"), None);
            }
        }
        cx.redraw();
    }

    /// A rebuilt page would never hear of the report.
    fn can_auto_turn(&self) -> bool {
        self.report.is_none()
    }

    /// Scripted screenshots wait for the report.
    fn busy(&self) -> bool {
        self.report.is_some()
    }
}
