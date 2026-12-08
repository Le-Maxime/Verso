//! **About this Kindle** (or Kobo, Tolino: the title follows
//! `platform::device_name()`): what the device is, and what it is using right
//! now. Reached from Settings → Help.
//!
//! The readings are page state, taken in [`AboutPage::opened`], on Refresh
//! and on each auto-refresh tick — never in [`sections`](Page::sections),
//! which runs on every draw
//! and which Settings search calls without opening the page. Storage is a
//! `statvfs` on FUSE, so it runs on a helper thread and shows `…` until it
//! lands.
//!
//! Both blocks are `Kind::Custom` rather than rows: the settings model has
//! no read-only label/value row, and keeping the live values contiguous lets
//! `FrameDiff` merge them into one or two refresh rects when they tick.
use super::model::{Page, Row, RowEvent, RowId, Section};
use super::{Env, PageId};
use crate::geom::Rect;
use crate::gfx::{HAlign, TextRenderer};
use crate::platform::sysinfo::{self, CpuSample, Snapshot, Storage};
use crate::screens::{Action, EventCx};
use crate::ui::theme::{INK2, Theme};
use crate::ui::widget::DrawCx;
use crate::ui::widgets::ButtonKind;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// One key-value line. Tuned with the section label so the whole page fits
/// a 6" portrait screen (see `every_page_fits_every_screen`).
const LINE_MM: f32 = 4.2;
/// The gap under a section's label, before its first line.
const LABEL_MM: f32 = 5.0;
/// The least space between a label and its value. Touching text reads as
/// one word; the narrow-column test checks against this same gap.
const GAP_MM: f32 = 2.0;
/// The gap inside Resources between the three figures that say what is held
/// (memory, Verso's memory, storage) and the three that say what is running
/// (both processor figures and the load average).
const GROUP_GAP_MM: f32 = 1.3;
/// The line the gap sits above: the first of the running figures.
const RESOURCE_GROUP_SPLIT: usize = 3;
/// Shown where a reading is missing.
const NONE: &str = "—";
/// Shown while the storage thread is still going.
const WAITING: &str = "…";
/// Between the two processor readings a percentage needs. Long enough to
/// be a real measurement, short enough that the page is not blank for long.
const SAMPLE_GAP: Duration = Duration::from_millis(500);
/// The note under Auto-refresh while it is Off.
const NOTE_OFF: &str = "Readings are taken when the page opens.";
/// And while it is 3s: the readings then include the cost of taking them.
const NOTE_3S: &str = "Re-reads every 3 seconds. The readings include the cost of doing so.";
/// The auto-refresh choices. Off is the default on every open and is never
/// persisted: a ticking page costs battery, and on i.MX each changed value
/// is a `WFM_GC16` partial.
const INTERVALS: [&str; 2] = ["Off", "3s"];
const INTERVAL: Duration = Duration::from_secs(3);

pub(super) struct AboutPage {
    env: Env,
    /// Everything read from the filesystem: on open, on Refresh, and the
    /// `/proc` fields again on each tick.
    snap: Snapshot,
    /// `None` until a read is started; the thread fills it in and wakes us.
    storage: Option<Arc<Mutex<Storage>>>,
    /// System and app-process percentages, once two samples exist.
    cpu: Option<(f32, f32)>,
    /// The storage state the last drawn frame showed, so the helper
    /// thread's wake redraws exactly once.
    storage_shown: Option<Storage>,
    /// Take a fresh baseline at the next presented frame.
    arm_cpu: bool,
    /// The first of the two readings a percentage needs.
    baseline: Option<CpuSample>,
    /// When the second reading is due.
    due: Option<Instant>,
    /// An overlay is over the page, so nothing it measures is meaningful.
    covered: bool,
    /// Where the readings come from: `/` on a device, a fixture in tests,
    /// so no test depends on the machine's own `/proc`.
    root: PathBuf,
    /// Resources and Controls only, without the static Device block: the
    /// Top Drawer opens it over an open book, where the live figures are
    /// the point and the device facts are not.
    system_only: bool,
    /// The readings came from `VERSO_SIM_SYSINFO`. Nothing is measured or
    /// re-read then, so captures show the fixture and only the fixture.
    fixture: bool,
    /// Auto-refresh is on. Never saved: it starts Off every open.
    repeating: bool,
    /// When the next repeat is due.
    next: Option<Instant>,
}

impl AboutPage {
    /// Builds the page without reading anything, which is what search needs.
    pub(super) fn new(env: Env) -> Self {
        Self {
            env,
            snap: Snapshot::default(),
            storage: None,
            cpu: None,
            storage_shown: None,
            arm_cpu: false,
            baseline: None,
            due: None,
            covered: false,
            root: PathBuf::from("/"),
            system_only: false,
            fixture: false,
            repeating: false,
            next: None,
        }
    }

    /// The focused view the Top Drawer tile opens.
    pub(super) fn system_info(mut self) -> Self {
        self.system_only = true;
        self
    }

    /// Readings from a fixture tree instead of `/`.
    #[cfg(test)]
    pub(super) fn with_root(mut self, root: PathBuf) -> Self {
        self.root = root;
        self
    }

    /// Takes a reading. Called when the page is actually opened, and again
    /// by Refresh.
    pub(super) fn opened(mut self) -> Self {
        self.refresh();
        self
    }

    fn refresh(&mut self) {
        let (snap, storage, cpu) = match sysinfo::sim() {
            // The simulator's fixture: filled in at once so captures never
            // wait on a thread.
            Some(sim) => {
                self.fixture = true;
                (sim.snapshot, sim.storage.map(|s| Arc::new(Mutex::new(s))), sim.cpu)
            }
            None => (Snapshot::read(&self.root), None, None),
        };
        self.cpu = cpu;
        self.storage_shown = None;
        // On fixture readings nothing is measured: a capture must show the
        // fixture, not whichever machine took the screenshot.
        (self.arm_cpu, self.baseline, self.due) = (!self.fixture, None, None);
        self.snap = snap;
        // Push the repeat clear of the one-shot window, or a tick landing
        // inside it would diff over a few jiffies and show a coarse figure.
        if self.repeating {
            self.next = Some(Instant::now() + INTERVAL);
        }
        let still_reading = self.storage_state() == Some(Storage::Reading);
        let previous = self.storage.take();
        self.storage = match storage {
            Some(fixture) => Some(fixture),
            // A wedged FUSE mount never answers, and its thread can't be
            // called back. Keep that one slot instead of starting another on
            // every tap: the readings above are re-read either way, so
            // Refresh still does something while Storage sits at `…`.
            None if still_reading => previous,
            // A fixture shows the fixture and nothing else: without storage
            // keys the row reads `—` rather than this machine's disk.
            None if self.fixture => None,
            None => {
                // The storage the books are on (/mnt/us on a Kindle), not the
                // data folder, which on a desktop can be another filesystem.
                let path = crate::store::storage_root().unwrap_or_else(|| self.env.store.root().to_path_buf());
                Some(sysinfo::read_storage(path, self.env.waker.clone()))
            }
        };
    }

    /// The longest readings any supported Kindle can produce, for the fit
    /// tests: a 512 MB device whose kernel has no `MemAvailable` (so the
    /// `(est.)` suffix is on), a five-part firmware string and a 32 GB card.
    /// The estimate only happens on kernels older than 3.14, and every Kindle
    /// on one has 512 MB or less, so "511 / 512 MB (est.)" is longer than any
    /// memory line a device shows; a 2 GB device always reads "2047 / 2048 MB".
    #[cfg(test)]
    pub(super) fn with_longest_readings(mut self) -> Self {
        use crate::platform::sysinfo::Memory;
        self.snap = Snapshot {
            memory: Some(Memory { total_kib: 524_288, available_kib: 523_264, estimated: true }),
            rss_kib: Some(1_048_576),
            uptime_secs: Some(950_400),
            firmware: Some("5.16.2.1.1 (379151 038)".into()),
            load: Some([12.34, 10.56, 9.78]),
        };
        self.storage = Some(Arc::new(Mutex::new(Storage::Ready { free: 30_521_163_776, total: 34_359_738_368 })));
        self.cpu = Some((100.0, 100.0));
        self
    }

    /// The window between the processor's two samples is open, so a Refresh
    /// would restart it and the figure would never settle.
    fn measuring(&self) -> bool {
        self.arm_cpu || self.due.is_some()
    }

    /// `None` when no read has been started — an unopened page built for
    /// search, which must not look like one that is still waiting.
    fn storage_state(&self) -> Option<Storage> {
        self.storage.as_ref().map(|s| *s.lock().unwrap_or_else(|e| e.into_inner()))
    }

    /// The device block: what this device is. None of it changes while the
    /// page is open, so a tick never redraws it.
    fn device_lines(&self) -> Vec<(&'static str, String)> {
        let version = {
            let current = self.env.store.updates().status().current;
            format!("{current} ({})", short_commit())
        };
        vec![
            ("Model", self.env.store.model_name().unwrap_or_else(|| NONE.into())),
            ("Firmware", self.snap.firmware.clone().unwrap_or_else(|| NONE.into())),
            ("Verso", version),
            ("Uptime", self.snap.uptime_secs.map_or(NONE.into(), sysinfo::format_uptime)),
        ]
    }

    /// The resources block: what it is using now.
    fn resource_lines(&self) -> Vec<(&'static str, String)> {
        // "142 / 256 MB (est.)", not "142 MB of 256 MB": the pair has to fit a
        // 50.8 mm column beside its label on a 6" landscape screen. The label
        // says which figure is which, as a bare pair reads as used of total.
        let memory = self.snap.memory.map_or(NONE.into(), |m| {
            let estimated = if m.estimated { " (est.)" } else { "" };
            format!("{} / {} MB{estimated}", m.available_kib / 1024, m.total_kib / 1024)
        });
        let rss = self.snap.rss_kib.map_or(NONE.into(), mib);
        let storage = match self.storage_state() {
            Some(Storage::Reading) => WAITING.into(),
            Some(Storage::Ready { free, total }) => free_of_total(free, total),
            Some(Storage::Unavailable) | None => NONE.into(),
        };
        // Both percentages share one 0-100% scale (100% = every core). The
        // two come from different clocks, so Verso is held at the system
        // figure rather than being allowed to read above it.
        let (system_cpu, verso_cpu) = self.cpu.map_or((NONE.into(), NONE.into()), |(system, verso)| {
            (format!("{system:.0}%"), format!("{:.0}%", verso.min(system)))
        });
        let load =
            self.snap.load.map_or(NONE.into(), |[one, five, fifteen]| format!("{one:.2}  {five:.2}  {fifteen:.2}"));
        vec![
            ("RAM free / total", memory),
            ("Verso RAM used", rss),
            ("Storage free / total", storage),
            ("System CPU", system_cpu),
            ("Verso CPU", verso_cpu),
            ("Load", load),
        ]
    }

    /// Forget a half-finished measurement, and stop the repeat with it. A
    /// delta that spans sleep or an overlay would be wall-time nonsense.
    /// `after_present` puts the repeat back when the page shows again.
    fn drop_sampling(&mut self) {
        (self.arm_cpu, self.baseline, self.due, self.next) = (false, None, None, None);
    }

    /// True when the storage reading has changed since the last frame, so
    /// the helper thread's wake is worth a redraw. Without this the Storage
    /// row sits at `…` until the reader happens to touch the screen:
    /// `SettingsPage::on_background` only redraws when a *setting* changed.
    fn storage_changed(&mut self) -> bool {
        let now = self.storage_state();
        let changed = now != self.storage_shown;
        self.storage_shown = now;
        changed
    }

    fn lines(&self, id: RowId) -> Vec<(&'static str, String)> {
        if id == "device" { self.device_lines() } else { self.resource_lines() }
    }

    fn block_height(&self, id: RowId, t: &Theme) -> i32 {
        t.mm(LABEL_MM) + self.lines(id).len() as i32 * t.mm(LINE_MM) + self.group_gap(id, t)
    }

    /// The gap Resources has and Device does not.
    fn group_gap(&self, id: RowId, t: &Theme) -> i32 {
        if id == "resources" { t.mm(GROUP_GAP_MM) } else { 0 }
    }
}

/// The build's commit, short, beside the version — so a problem report names
/// the exact build even between releases.
fn short_commit() -> &'static str {
    let commit = env!("VERSO_GIT_COMMIT");
    if commit.len() > 7 { &commit[..7] } else { commit }
}

/// KiB as whole MB: these are status figures, not measurements.
fn mib(kib: u64) -> String {
    format!("{} MB", kib / 1024)
}

/// Free and total storage sharing one unit, for the same width reason as
/// the memory line: "1.2 / 3.2 GB".
fn free_of_total(free: u64, total: u64) -> String {
    const GB: u64 = 1 << 30;
    if total >= GB {
        format!("{:.1} / {:.1} GB", free as f64 / GB as f64, total as f64 / GB as f64)
    } else {
        format!("{} / {} MB", free / (1 << 20), total / (1 << 20))
    }
}

impl Page for AboutPage {
    fn id(&self) -> PageId {
        PageId::About
    }

    fn sections(&self) -> Vec<Section> {
        let mut sections = Vec::new();
        if !self.system_only {
            sections.push(Section::new(vec![
                Row::custom("device", "Device").keywords(&["model", "firmware", "version", "uptime"]),
            ]));
        }
        sections.extend([
            Section::new(vec![
                Row::custom("resources", "Resources").keywords(&["memory", "ram", "storage", "cpu", "load"]),
            ]),
            Section::new(vec![
                // The Off note is deliberately not None: `place_row` only
                // reserves room for a note when there is one, so without it
                // switching to 3s would shift the Refresh button down.
                Row::choice("interval", "Auto-refresh", INTERVALS.to_vec(), Some(usize::from(self.repeating)))
                    .keywords(&["live", "interval", "tick"])
                    .note(if self.repeating { NOTE_3S } else { NOTE_OFF })
                    .variants([NOTE_OFF, NOTE_3S]),
                Row::button("refresh", "Refresh", ButtonKind::Secondary)
                    .search("Refresh system info")
                    .keywords(&["update", "reread"]),
            ]),
        ]);
        sections
    }

    /// The focused view rebuilds as itself after a turn, not as the full
    /// About page.
    fn relayout(&self) -> super::SettingsScreen {
        if self.system_only { super::SettingsScreen::SystemInfo } else { super::SettingsScreen::Page(self.id()) }
    }

    fn title(&self) -> &'static str {
        if self.system_only { "System info" } else { self.id().title() }
    }

    fn short_title(&self) -> &'static str {
        if self.system_only { "System" } else { self.id().short_title() }
    }

    fn custom_height(&self, id: RowId, _w: i32, t: &Theme, _text: &mut TextRenderer) -> i32 {
        self.block_height(id, t)
    }

    fn draw_custom(&mut self, id: RowId, rect: Rect, cx: &mut DrawCx) {
        let t = cx.theme;
        let (label_h, line_h) = (t.mm(LABEL_MM), t.mm(LINE_MM));
        let heading = if id == "device" { "Device" } else { "Resources" };
        cx.section_label(heading, Rect::new(rect.x, rect.y, rect.w, label_h));
        let value_style = t.body.gray(INK2);
        let gap = self.group_gap(id, t);
        for (i, (label, value)) in self.lines(id).into_iter().enumerate() {
            let shift = if i >= RESOURCE_GROUP_SPLIT { gap } else { 0 };
            let line = Rect::new(rect.x, rect.y + label_h + i as i32 * line_h + shift, rect.w, line_h);
            // The label takes what it measures and the value gets the rest.
            // Sharing one full-width rect would elide a long reading at the
            // full width and draw it over the label's glyphs instead of
            // stopping short of them. These labels are short fixed strings,
            // so the value is given the remainder rather than a flat half:
            // on a 50.8 mm column that is the difference between
            // "67 / 248 MB (est.)" and losing the suffix that matters most.
            // The label is still capped at half, so it can never crowd the
            // reading out entirely.
            let label_room = (cx.text.width(label, t.body).ceil() as i32).min(line.w / 2);
            let room = (line.w - label_room - t.mm(GAP_MM)).max(0);
            let value_w = (cx.text.width(&value, value_style).ceil() as i32).min(room);
            cx.line(&value, value_style, Rect::new(line.x + line.w - value_w, line.y, value_w, line.h), HAlign::Right);
            let label_w = (line.w - value_w - t.mm(GAP_MM)).max(0);
            cx.line(label, t.body, Rect::new(line.x, line.y, label_w, line.h), HAlign::Left);
        }
    }

    fn on_row(&mut self, id: RowId, event: RowEvent, _cx: &mut EventCx) -> Action {
        match (id, event) {
            // Only the processor's measuring window blocks a tap, where
            // restarting it would leave the figure never settling. A storage
            // read does not: `refresh` keeps a hung thread rather than adding
            // one, so Refresh still re-reads everything else while the
            // Storage row sits at `…`.
            ("refresh", RowEvent::Tap) if !self.measuring() => self.refresh(),
            ("interval", RowEvent::Choose(i)) => {
                self.repeating = i == 1;
                self.next = self.repeating.then(|| Instant::now() + INTERVAL);
                // Measure at once rather than show nothing for an interval.
                // Switching off leaves any open window alone: on_tick clears
                // the baseline itself, and clearing it here would strand a
                // one-shot with nothing to compare against.
                self.arm_cpu |= self.repeating && !self.fixture;
            }
            _ => {}
        }
        Action::None
    }

    /// The storage thread wakes the UI through here when its reading lands.
    fn on_background(&mut self, cx: &mut EventCx) {
        if self.storage_changed() {
            cx.redraw();
        }
    }

    /// Scripted screenshots wait for the storage thread, so a capture never
    /// catches the `…`.
    fn busy(&self) -> bool {
        self.storage_state() == Some(Storage::Reading) || self.measuring()
    }

    /// The baseline is taken here, after the frame is on the screen, so the
    /// page's own draw and diff are not inside the measured window.
    fn after_present(&mut self) {
        if self.covered {
            return;
        }
        // Self-healing: a refused exit runs on_quit, which defaults to
        // on_sleep and clears the schedule, leaving "3s" selected with
        // nothing due. Put it back rather than wait for a re-toggle.
        if self.repeating && self.next.is_none() {
            self.next = Some(Instant::now() + INTERVAL);
        }
        // Nothing is measured on fixture readings, so clear the request
        // rather than leave busy() true and hang a scripted capture.
        if self.fixture {
            self.arm_cpu = false;
            return;
        }
        if !self.arm_cpu {
            return;
        }
        self.arm_cpu = false;
        self.baseline = sysinfo::read_cpu(&self.root);
        self.due = self.baseline.is_some().then(|| Instant::now() + SAMPLE_GAP);
    }

    fn deadline(&self) -> Option<Instant> {
        match (self.due, self.next) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    fn on_tick(&mut self, cx: &mut EventCx) -> Action {
        let now = Instant::now();
        let one_shot = self.due.is_some_and(|due| now >= due);
        let repeat = self.next.is_some_and(|next| now >= next);
        if !one_shot && !repeat {
            return Action::None;
        }
        if one_shot {
            self.due = None;
        }
        if repeat {
            self.next = Some(now + INTERVAL);
            // Only the figures that move: not storage (a FUSE statvfs) and
            // not the firmware (rootfs flash, and it never changes).
            if !self.fixture {
                self.snap.refresh_live(&self.root);
            }
        }
        // Consecutive readings give the delta, whichever woke us. A delta
        // that says nothing keeps the last figures rather than blanking the
        // rows to dashes and back, which would cost two more refreshes.
        if !self.fixture
            && let Some(after) = sysinfo::read_cpu(&self.root)
        {
            if let Some(before) = self.baseline
                && let Some(percentages) = sysinfo::cpu_percentages(&before, &after)
            {
                self.cpu = Some(percentages);
            }
            self.baseline = self.repeating.then_some(after);
        }
        if !self.repeating {
            self.baseline = None;
        }
        cx.redraw();
        Action::None
    }

    fn on_sleep(&mut self) {
        self.drop_sampling();
    }

    fn on_wake(&mut self, now: Instant) {
        // A fresh pair, rather than a delta that spans the sleep. While
        // repeating, measure again at once instead of showing the figures
        // from before the sleep for another interval.
        self.arm_cpu = self.cpu.is_none() || self.repeating;
        self.baseline = None;
        self.due = None;
        self.next = self.repeating.then(|| now + INTERVAL);
    }

    fn set_covered(&mut self, covered: bool) {
        let uncovered = self.covered && !covered;
        self.covered = covered;
        if covered {
            self.drop_sampling();
        } else if uncovered {
            // Only on the change, never on the steady stream of
            // set_covered(false) that every uncovered frame brings. While
            // repeating, measure again at once: the baseline went with the
            // cover, so otherwise the old figure would sit beside freshly
            // read memory for two intervals.
            self.arm_cpu = self.cpu.is_none() || self.repeating;
            self.next = self.repeating.then(|| Instant::now() + INTERVAL);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::screen::SettingsPage;
    use super::super::screen::tests::{draw, tap, with_cx};
    use super::*;
    use crate::screens::EventCx;
    use crate::store::Store;
    use crate::ui::theme::Theme;

    /// A fixture tree with the files the readings come from, so the CPU
    /// tests never depend on this machine's `/proc`.
    fn fixture_root(dir: &tempfile::TempDir) -> PathBuf {
        let root = dir.path().join("root");
        std::fs::create_dir_all(root.join("proc")).unwrap();
        std::fs::write(root.join("proc/stat"), "cpu  100 20 30 400 50 1 2 3\ncpu0 50 10 15 200 25 0 1 1\n").unwrap();
        root
    }

    fn env(dir: &tempfile::TempDir) -> Env {
        let store = Store::at(dir.path().join("data")).with_model_name("Kindle Paperwhite 5 (2021)".into());
        super::super::screen::tests::env(&store)
    }

    /// The page on a real settings screen, as Help and the Top Drawer open
    /// it, so the controls can be tapped rather than the fields set.
    fn page_on_screen(dir: &tempfile::TempDir) -> (Theme, Rect, SettingsPage<AboutPage>) {
        let env = env(dir);
        let (t, screen) = (Theme::for_dpi(167), Rect::new(0, 0, 600, 800));
        let about = AboutPage::new(env.clone()).with_root(fixture_root(dir));
        let mut page = SettingsPage::new(&t, screen, env.store.clone(), about);
        draw(&mut page, &t, screen);
        (t, screen, page)
    }

    /// Picks Auto-refresh's option `i` (0 = Off, 1 = 3s) the way a reader
    /// does: a tap on that segment, through the real row event.
    fn pick_interval(page: &mut SettingsPage<AboutPage>, t: &Theme, screen: Rect, i: usize) {
        let segment = page.control("interval").columns(INTERVALS.len(), 0)[i];
        tap(page, t, screen, segment);
        draw(page, t, screen);
    }

    /// The note under Auto-refresh, as the page offers it now.
    fn interval_note(page: &SettingsPage<AboutPage>) -> Option<String> {
        let sections = page.page.sections();
        sections.iter().flat_map(|s| &s.rows).find(|r| r.id == "interval").and_then(|r| r.note.clone())
    }

    /// Runs the one-shot measuring window a pick opens through to its end,
    /// so what is left behind is only what the chosen interval asks for.
    fn finish_measuring(page: &mut SettingsPage<AboutPage>, t: &Theme, screen: Rect) {
        page.page.after_present();
        page.page.due = Some(Instant::now());
        let mut redraw = false;
        with_cx(t, screen, &mut redraw, |cx| {
            page.page.on_tick(cx);
        });
    }

    /// `Kind::Custom` draws its own two columns, so `fit_errors` cannot see
    /// inside the block: it only checks the row's own rectangle. This is the
    /// check it can't do — that the label and the value never touch on the
    /// narrowest column any device offers (50.8 mm, the 6" 167 dpi landscape
    /// where Settings splits in two).
    #[test]
    fn a_label_and_its_value_never_touch_on_the_narrowest_column() {
        let dir = tempfile::tempdir().unwrap();
        let page = AboutPage::new(env(&dir)).with_longest_readings();
        let t = Theme::for_dpi(167);
        let mut text = crate::gfx::TextRenderer::new();
        let column = t.mm(50.8);
        // The gap draw_custom leaves, so a pass here means nothing is elided.
        let gap = t.mm(GAP_MM);
        for id in ["device", "resources"] {
            for (label, value) in page.lines(id) {
                let label_w = text.width(label, t.body).ceil() as i32;
                let value_w = text.width(&value, t.body.gray(INK2)).ceil() as i32;
                assert!(
                    label_w + gap + value_w <= column,
                    "{id}: {label:?} ({label_w}px) + {value:?} ({value_w}px) needs more than {column}px"
                );
            }
        }
    }

    /// The held rows name their pair's order in the label, since a bare
    /// "free / total" reads as used of total; the (est.) marker stays on the
    /// value, and a storage pair shares the unit its total calls for.
    #[test]
    fn the_held_rows_say_which_figure_is_free() {
        let dir = tempfile::tempdir().unwrap();
        let page = AboutPage::new(env(&dir)).with_longest_readings();
        let lines = page.lines("resources");
        let held: Vec<_> = lines.iter().take(RESOURCE_GROUP_SPLIT).map(|(l, v)| (*l, v.as_str())).collect();
        assert_eq!(
            held,
            [
                ("RAM free / total", "511 / 512 MB (est.)"),
                ("Verso RAM used", "1024 MB"),
                ("Storage free / total", "28.4 / 32.0 GB"),
            ]
        );
        assert_eq!(free_of_total(512 << 20, 900 << 20), "512 / 900 MB", "a small card stays in MB");
    }

    /// Settings search builds every page and calls `sections()` on the UI
    /// thread, so the page built that way must not have read anything.
    #[test]
    fn building_the_page_for_search_reads_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let page = AboutPage::new(env(&dir));
        assert_eq!(page.snap, Snapshot::default(), "sections() must not touch /proc");
        assert!(page.storage.is_none(), "sections() must not start a storage read");
        assert!(!page.busy(), "an unopened page never holds up a screenshot");
        // It still produces rows for the index.
        assert_eq!(page.sections().len(), 3);
        // And with nothing read, every reading shows as missing rather than wrong.
        let values: Vec<_> = page.lines("resources").into_iter().map(|(_, v)| v).collect();
        assert!(values.iter().all(|v| v == NONE || v == WAITING), "{values:?}");
    }

    /// The helper thread's wake must redraw once when the reading lands,
    /// and not again. Without this the Storage row stays at `…` on a device
    /// until the reader touches the screen.
    #[test]
    fn a_landed_storage_reading_asks_for_one_redraw() {
        let dir = tempfile::tempdir().unwrap();
        let mut page = AboutPage::new(env(&dir));
        let slot = Arc::new(Mutex::new(Storage::Reading));
        page.storage = Some(Arc::clone(&slot));

        assert!(page.storage_changed(), "the first frame shows the waiting state");
        assert!(!page.storage_changed(), "nothing changed, so no redraw");

        *slot.lock().unwrap() = Storage::Ready { free: 1, total: 2 };
        assert!(page.storage_changed(), "the reading landed: redraw");
        assert!(!page.storage_changed(), "and only once");
    }

    /// The pair of readings must never span sleep or an overlay: the
    /// percentage is per wall-second, so a delta across a gap is nonsense.
    #[test]
    fn a_measurement_never_spans_sleep_or_an_overlay() {
        let dir = tempfile::tempdir().unwrap();
        let mut page = AboutPage::new(env(&dir)).with_root(fixture_root(&dir));

        page.arm_cpu = true;
        page.after_present();
        assert!(page.baseline.is_some() && page.due.is_some(), "the window opened");

        page.on_sleep();
        assert!(page.baseline.is_none() && page.due.is_none() && !page.arm_cpu, "sleep drops it");

        page.arm_cpu = true;
        page.after_present();
        page.set_covered(true);
        assert!(page.baseline.is_none() && page.due.is_none(), "an overlay drops it");

        // Uncovering re-arms once, not on every later frame.
        page.set_covered(false);
        assert!(page.arm_cpu, "re-armed on the change");
        page.after_present();
        assert!(!page.arm_cpu);
        page.set_covered(false);
        assert!(!page.arm_cpu, "a steady stream of uncovered frames must not re-arm");
    }

    /// While covered the page is not what the reader sees, so it takes no
    /// readings at all.
    #[test]
    fn a_covered_page_measures_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let mut page = AboutPage::new(env(&dir)).with_root(fixture_root(&dir));
        page.covered = true;
        page.arm_cpu = true;
        page.after_present();
        assert!(page.baseline.is_none(), "nothing is measured behind an overlay");
        assert!(page.arm_cpu, "and the request is still pending for when it shows again");
    }

    /// A page waiting for its second reading must hold a scripted capture,
    /// or the screenshot catches the dashes.
    #[test]
    fn a_pending_measurement_holds_a_capture() {
        let dir = tempfile::tempdir().unwrap();
        let mut page = AboutPage::new(env(&dir)).with_root(fixture_root(&dir));
        assert!(!page.busy(), "an untouched page is not busy");
        page.arm_cpu = true;
        assert!(page.busy(), "armed but not yet sampled");
        page.after_present();
        assert!(page.busy(), "waiting for the second reading");
        assert_eq!(page.deadline(), page.due, "the wait is a deadline, not a spin");
    }

    /// Auto-refresh starts Off on every open and is never saved: a page
    /// left ticking would quietly cost battery on the next launch.
    #[test]
    fn auto_refresh_starts_off_and_is_never_persisted() {
        let dir = tempfile::tempdir().unwrap();
        let page = AboutPage::new(env(&dir)).with_root(fixture_root(&dir)).opened();
        assert!(!page.repeating);
        assert_eq!(page.next, None, "nothing is scheduled while it is Off");
        // A fresh page sees the same default, however the last one was left.
        let again = AboutPage::new(env(&dir));
        assert!(!again.repeating);
    }

    /// Switching to 3s schedules the repeat; switching back cancels it, so
    /// the screen stops asking to be woken. Through the tap on the segments,
    /// because the scheduling is what that row event does.
    #[test]
    fn switching_the_interval_schedules_and_cancels_the_repeat() {
        let dir = tempfile::tempdir().unwrap();
        let (t, screen, mut page) = page_on_screen(&dir);
        assert!(!page.page.repeating && page.page.next.is_none(), "Off to begin with");

        pick_interval(&mut page, &t, screen, 1);
        assert!(page.page.repeating);
        assert!(page.page.deadline().is_some(), "a repeating page asks to be woken");
        // 3s measures at once rather than show nothing for an interval; once
        // that window closes the repeat alone is left.
        assert!(page.page.arm_cpu, "a reading is asked for at once");
        finish_measuring(&mut page, &t, screen);
        assert!(!page.page.busy(), "the repeat must not hold a scripted capture open");

        pick_interval(&mut page, &t, screen, 0);
        assert!(!page.page.repeating);
        assert_eq!(page.page.deadline(), None, "Off asks for nothing");
    }

    /// The note under Auto-refresh says what the chosen option does, so the
    /// warning that 3s readings include the cost of taking them reaches the
    /// reader.
    #[test]
    fn the_auto_refresh_note_follows_the_chosen_interval() {
        let dir = tempfile::tempdir().unwrap();
        let (t, screen, mut page) = page_on_screen(&dir);
        let off = interval_note(&page);
        assert_eq!(off.as_deref(), Some(NOTE_OFF));

        pick_interval(&mut page, &t, screen, 1);
        let on = interval_note(&page);
        assert_ne!(on, off, "a note that never changes never warns");
        assert_eq!(on.as_deref(), Some(NOTE_3S));
    }

    /// Sleep and overlays stop the repeat too; waking schedules it again
    /// only if it was on.
    #[test]
    fn the_repeat_pauses_while_asleep_or_covered() {
        let dir = tempfile::tempdir().unwrap();
        let (t, screen, mut page) = page_on_screen(&dir);
        pick_interval(&mut page, &t, screen, 1);

        page.page.on_sleep();
        assert_eq!(page.page.next, None, "a sleeping page is not woken to re-read");
        page.page.on_wake(Instant::now());
        assert!(page.page.next.is_some(), "and it resumes on waking");

        page.page.set_covered(true);
        assert_eq!(page.page.next, None, "nothing ticks behind an overlay");
        page.page.set_covered(false);
        assert!(page.page.next.is_some(), "and resumes when it shows again");

        pick_interval(&mut page, &t, screen, 0);
        page.page.set_covered(true);
        page.page.set_covered(false);
        assert_eq!(page.page.next, None, "an Off page never starts ticking by itself");
    }

    /// The Top Drawer's focused view drops the static Device block: over
    /// an open book the live figures are the point.
    #[test]
    fn the_focused_view_shows_resources_and_controls_only() {
        let dir = tempfile::tempdir().unwrap();
        let full = AboutPage::new(env(&dir));
        let focused = AboutPage::new(env(&dir)).system_info();

        let ids = |p: &AboutPage| p.sections().iter().flat_map(|s| s.rows.iter().map(|r| r.id)).collect::<Vec<_>>();
        assert_eq!(ids(&full), ["device", "resources", "interval", "refresh"]);
        assert_eq!(ids(&focused), ["resources", "interval", "refresh"], "no device block");

        assert_eq!(full.title(), format!("About this {}", crate::platform::device_name()));
        assert_eq!(focused.title(), "System info");
        assert_eq!(focused.short_title(), "System");
    }

    /// Turning the screen rebuilds the focused view as itself. Without the
    /// override it would come back as the full About page.
    #[test]
    fn turning_the_screen_keeps_the_focused_view_focused() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(AboutPage::new(env(&dir)).relayout(), super::super::SettingsScreen::Page(PageId::About));
        assert_eq!(AboutPage::new(env(&dir)).system_info().relayout(), super::super::SettingsScreen::SystemInfo);
    }

    /// Drives the real `on_tick` path, which the other tests only poke
    /// around. A tick must leave the page ready for the next one and never
    /// leave a figure stuck.
    #[test]
    fn ticking_hands_off_cleanly_between_the_one_shot_and_the_repeat() {
        let dir = tempfile::tempdir().unwrap();
        let root = fixture_root(&dir);
        let mut page = AboutPage::new(env(&dir)).with_root(root);
        let (t, screen) = (Theme::for_dpi(167), Rect::new(0, 0, 600, 800));
        let mut redrawn = false;
        let mut toast = None;
        let mut cx = EventCx {
            theme: &t,
            screen,
            now: Instant::now(),
            toast: &mut toast,
            forced: &mut vec![],
            needs_redraw: &mut redrawn,
            swipe: &mut None,
            battery: None,
            dark: false,
        };

        // One-shot: arm, present, then the tick that closes the window.
        page.arm_cpu = true;
        page.after_present();
        assert!(page.baseline.is_some() && page.due.is_some() && page.busy());
        page.due = Some(Instant::now());
        page.on_tick(&mut cx);
        assert_eq!(page.due, None, "the window closed");
        assert_eq!(page.baseline, None, "and left nothing dangling while Off");
        assert!(!page.busy(), "so a capture can finish");

        // Repeating: each tick seeds the next baseline and reschedules.
        page.repeating = true;
        page.next = Some(Instant::now());
        page.on_tick(&mut cx);
        let first = page.next.expect("rescheduled");
        assert!(page.baseline.is_some(), "a repeat keeps a baseline to diff against");
        assert!(!page.busy(), "the repeat must never hold a capture open");
        page.next = Some(Instant::now());
        page.on_tick(&mut cx);
        assert!(page.next.is_some_and(|n| n > first), "and keeps moving forward");

        // A tick with nothing due changes nothing.
        let before = (page.next, page.due);
        page.on_tick(&mut cx);
        assert_eq!((page.next, page.due), before, "no spin when nothing is due");
    }

    /// A fixture page measures nothing, so it must never stay armed: a
    /// scripted capture waits on `busy()` and would hang forever.
    #[test]
    fn a_fixture_page_never_stays_busy() {
        let dir = tempfile::tempdir().unwrap();
        let mut page = AboutPage::new(env(&dir)).with_root(fixture_root(&dir));
        page.fixture = true;

        page.set_covered(true);
        page.set_covered(false);
        assert!(page.arm_cpu, "uncovering asks for a reading");
        page.after_present();
        assert!(!page.arm_cpu, "which a fixture page must drop, not hold");
        assert!(!page.busy());

        page.on_wake(Instant::now());
        page.after_present();
        assert!(!page.busy(), "nor after waking");
    }

    /// The model, firmware and version come from different places; the page
    /// shows a dash for each one that is missing rather than an empty gap.
    #[test]
    fn missing_readings_show_as_dashes() {
        let dir = tempfile::tempdir().unwrap();
        let page = AboutPage::new(super::super::screen::tests::env(&Store::at(dir.path().join("data"))));
        let device: Vec<_> = page.device_lines().into_iter().collect();
        assert_eq!(device[0], ("Model", NONE.to_owned()), "no model name plumbed in");
        assert_eq!(device[1], ("Firmware", NONE.to_owned()));
        assert_eq!(device[3], ("Uptime", NONE.to_owned()));
        assert!(device[2].1.contains(env!("CARGO_PKG_VERSION")), "the version always reads: {:?}", device[2].1);
    }
}
