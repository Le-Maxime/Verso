//! Settings → Help: run first-time setup again, and create a problem
//! report (built on its own thread; a sheet says where it was saved).
use std::sync::mpsc::{Receiver, TryRecvError};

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
    report: Option<Receiver<anyhow::Result<String>>>,
    sheet: Option<ReportSheet>,
}

impl HelpPage {
    pub(super) fn new(env: Env) -> Self {
        Self { env, report: None, sheet: None }
    }

    fn start_report(&mut self) {
        let (tx, rx) = std::sync::mpsc::channel();
        let data = self.env.store.root();
        let waker = self.env.waker.clone();
        self.report = Some(rx);
        std::thread::Builder::new()
            .name("verso-report".into())
            .spawn(move || {
                let res = crate::report::create_report(&data);
                let _ = tx.send(res);
                waker.wake();
            })
            .ok();
    }
}

impl Page for HelpPage {
    fn id(&self) -> PageId {
        PageId::Help
    }

    fn sections(&self) -> Vec<Section> {
        let creating = self.report.is_some();
        let label = if creating { "Creating report…" } else { "Create problem report" };
        vec![
            Section::new(vec![
                Row::button("setup", "Run setup again", ButtonKind::Secondary)
                    .keywords(&["first-time", "welcome"])
                    .note("The first-time pages again: library folders, turning pages, your page and KOReader."),
            ]),
            Section::new(vec![
                Row::button("report", label, ButtonKind::Secondary)
                    .search("Create problem report")
                    .keywords(&["bug", "log", "feedback", "support"])
                    .note("A text file with the version, settings and recent log, for a bug report. Book names are left out.")
                    .enabled(!creating),
            ]),
        ]
    }

    fn on_row(&mut self, id: RowId, event: RowEvent, cx: &mut EventCx) -> Action {
        match (id, event) {
            ("setup", RowEvent::Tap) => {
                let (store, waker) = (self.env.store.clone(), self.env.waker.clone());
                let setup = SetupScreen::new(cx.theme, cx.screen, store, waker, None);
                return Action::Push(Box::new(setup.with_open_book(self.env.open_book.clone())));
            }
            ("report", RowEvent::Tap) if self.report.is_none() => self.start_report(),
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
        let Some(rx) = &self.report else { return };
        let result = match rx.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err(anyhow::anyhow!("the report thread ended")),
        };
        self.report = None;
        match result {
            Ok(filename) => self.sheet = Some(ReportSheet::new(cx.theme, cx.screen, filename)),
            Err(e) => {
                log::error!("creating problem report: {e:#}");
                cx.toast("Couldn't create problem report", None);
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
