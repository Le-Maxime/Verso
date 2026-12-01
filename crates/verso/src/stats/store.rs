//! The statistics files under `<data>/stats`, all written whole through
//! `store::atomic_bytes`:
//!
//! - `YYYY.json`: the sessions of one local calendar year, the source of
//!   truth. Written only by `verso-position` (`Recorder`).
//! - `books.json`: each book's name and finished dates, so the history of a
//!   deleted book keeps both. Written by `verso-position`, `Store::set_finished`
//!   and the KOReader import, under one lock.
//! - `summary.json`: today's and this week's time, for Home. Derived; written
//!   only by `verso-position`.
//!
//! `Recorder` takes cumulative `Sitting` snapshots. It remembers where each
//! sitting went (its own session, or the one it continued) and what it last
//! added to `BookState.stats`, so sending a sitting again never counts it
//! twice and a failed write is simply retried.
use super::{BookStats, Day, SESSION_MERGE_GAP, Sitting, Title, Totals, Zone};
use crate::store::BookState;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

pub const VERSION: u32 = 1;

/// One sitting, or several a few minutes apart, in one book on one local day.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReadingSession {
    /// Unique within its year.
    pub id: u64,
    pub book_id: String,
    /// The local day, `YYYY-MM-DD`.
    pub date: String,
    /// Unix seconds.
    pub start: u64,
    pub end: u64,
    /// The UTC offset when it was read, for its local times.
    pub tz_offset_mins: i16,
    pub secs: u64,
    pub pages: u64,
    pub chars: u64,
    pub timed_secs: u64,
}
impl ReadingSession {
    fn totals(&self) -> Totals {
        Totals { secs: self.secs, pages: self.pages, chars: self.chars, timed_secs: self.timed_secs }
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Year {
    pub version: u32,
    pub sessions: Vec<ReadingSession>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BookRecord {
    pub title: String,
    pub authors: String,
    pub finished: bool,
    /// Every day it was finished, `YYYY-MM-DD`, oldest first.
    pub finished_dates: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Books {
    pub version: u32,
    pub books: BTreeMap<String, BookRecord>,
}

/// Home's reading time, as of `date`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StatsSummary {
    pub version: u32,
    pub date: String,
    pub today_secs: u64,
    /// The Monday of `date`'s week.
    pub week_start: String,
    pub week_secs: u64,
}

/// Serializes read-modify-write of the statistics files across threads.
static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn lock() -> std::sync::MutexGuard<'static, ()> {
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn dir(root: &Path) -> PathBuf {
    root.join("stats")
}
fn year_path(root: &Path, year: i32) -> PathBuf {
    dir(root).join(format!("{year}.json"))
}
pub fn read_year(root: &Path, year: i32) -> Year {
    crate::store::read(&year_path(root, year)).unwrap_or_default()
}
pub fn read_books(root: &Path) -> Books {
    crate::store::read(&dir(root).join("books.json")).unwrap_or_default()
}
pub fn read_summary(root: &Path) -> Option<StatsSummary> {
    crate::store::read(&dir(root).join("summary.json"))
}

/// Edits `books.json`, writing it only when something changed.
fn update_books(root: &Path, edit: impl FnOnce(&mut Books)) -> Result<()> {
    let _lock = lock();
    let before = read_books(root);
    let mut books = before.clone();
    edit(&mut books);
    books.version = VERSION;
    if books == before {
        return Ok(());
    }
    crate::store::atomic(&dir(root).join("books.json"), &books)
}

/// A change to a book's finished dates.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finish {
    pub id: String,
    pub finished: bool,
    /// The day finished, or the finish undone; None while the clock was unset.
    pub day: Option<Day>,
}
impl Finish {
    /// What going from `old` to `new` does to the finished dates: finishing
    /// (again) adds a day; unfinishing removes the day it had been finished.
    pub fn between(id: &str, old: &BookState, new: &BookState, zone: Zone) -> Option<Self> {
        let (finished, at) = if new.finished && (!old.finished || new.status_at != old.status_at) {
            (true, new.status_at)
        } else if !new.finished && old.finished {
            (false, old.status_at)
        } else {
            return None;
        };
        Some(Self { id: id.to_owned(), finished, day: Day::at(at, zone) })
    }
}

/// Applies finished changes to `books.json`, naming books whose name is given.
pub fn record_finished(root: &Path, changes: &[(Finish, Option<Title>)]) -> Result<()> {
    update_books(root, |books| {
        for (change, title) in changes {
            let record = books.books.entry(change.id.clone()).or_default();
            if let Some(title) = title {
                name(record, title);
            }
            record.finished = change.finished;
            let Some(day) = change.day.map(|d| d.to_string()) else { continue };
            if change.finished {
                if !record.finished_dates.contains(&day) {
                    record.finished_dates.push(day);
                    record.finished_dates.sort();
                }
            } else if let Some(i) = record.finished_dates.iter().rposition(|d| *d == day) {
                record.finished_dates.remove(i);
            }
        }
    })
}

fn name(record: &mut BookRecord, title: &Title) {
    if !title.title.is_empty() {
        record.title.clone_from(&title.title);
        record.authors.clone_from(&title.authors);
    }
}

/// Where a sitting was written and what it last added to the book's totals.
#[derive(Clone, Copy, Debug, Default)]
struct Applied {
    /// Its year and session id.
    place: Option<(i32, u64)>,
    /// It continued a session already recorded.
    merged: bool,
    /// What that session held before.
    base: Totals,
    /// What `BookState.stats` holds of it; None until first saved there.
    state: Option<Totals>,
}

/// One book's statistics writer, owned by its `verso-position` worker.
pub struct Recorder {
    root: PathBuf,
    book_id: String,
    title: Option<Title>,
    applied: HashMap<u64, Applied>,
    zone: Zone,
    now: fn() -> u64,
}
impl Recorder {
    pub fn new(root: PathBuf, book_id: String) -> Self {
        Self {
            root,
            book_id,
            title: None,
            applied: HashMap::new(),
            zone: crate::clock::utc_offset,
            now: crate::update::unix_now,
        }
    }
    pub fn set_title(&mut self, title: Title) {
        self.title = Some(title);
    }
    pub fn title(&self) -> Option<&Title> {
        self.title.as_ref()
    }
    pub fn zone(&self) -> Zone {
        self.zone
    }

    /// Writes the dated sittings into their yearly files: a sitting already
    /// written updates its session; a new one continues the year's last
    /// session when that is this book's, on the same day, ended at most
    /// `SESSION_MERGE_GAP` before; otherwise it starts a session.
    pub fn write_sessions(&mut self, sittings: &[Sitting]) -> Result<()> {
        let _lock = lock();
        let mut years: BTreeMap<i32, Year> = BTreeMap::new();
        let mut placed = Vec::new();
        for sitting in sittings {
            let Some(dated) = sitting.dated else { continue };
            let year = dated.day.year();
            let file = years.entry(year).or_insert_with(|| read_year(&self.root, year));
            let mut applied = self.applied.get(&sitting.key).copied().unwrap_or_default();
            let date = dated.day.to_string();
            let found = applied
                .place
                .and_then(|(_, id)| file.sessions.iter().position(|s| s.id == id && s.book_id == self.book_id));
            let index = match found {
                Some(index) => index,
                None => {
                    let gap = SESSION_MERGE_GAP.as_secs();
                    let continues = file.sessions.last().filter(|last| {
                        applied.place.is_none()
                            && last.book_id == self.book_id
                            && last.date == date
                            && dated.start.saturating_sub(last.end) <= gap
                    });
                    if let Some(last) = continues {
                        applied =
                            Applied { place: Some((year, last.id)), merged: true, base: last.totals(), ..applied };
                    } else {
                        // New, or its session was removed by hand: start again.
                        let id = file.sessions.iter().map(|s| s.id + 1).max().unwrap_or(1);
                        file.sessions.push(ReadingSession {
                            id,
                            book_id: self.book_id.clone(),
                            date,
                            start: dated.start,
                            end: dated.end,
                            tz_offset_mins: dated.tz_offset_mins,
                            ..Default::default()
                        });
                        applied = Applied { place: Some((year, id)), base: Totals::default(), ..applied };
                    }
                    file.sessions.len() - 1
                }
            };
            let session = &mut file.sessions[index];
            let total = applied.base.plus(sitting.totals);
            session.secs = total.secs;
            session.pages = total.pages;
            session.chars = total.chars;
            session.timed_secs = total.timed_secs;
            session.end = session.end.max(dated.end).max(session.start);
            placed.push((sitting.key, applied));
        }
        for (year, file) in &mut years {
            file.version = VERSION;
            crate::store::atomic(&year_path(&self.root, *year), file)?;
        }
        self.applied.extend(placed);
        Ok(())
    }

    /// Adds to `stats` what the sittings grew by since they were last saved
    /// there. Call `state_saved` once `stats` is durable.
    pub fn apply(&self, sittings: &[Sitting], stats: &mut BookStats) {
        for sitting in sittings {
            let applied = self.applied.get(&sitting.key).copied().unwrap_or_default();
            let grew = sitting.totals.minus(applied.state.unwrap_or_default());
            stats.read_secs += grew.secs;
            stats.read_pages += grew.pages;
            stats.read_chars += grew.chars;
            stats.timed_secs += grew.timed_secs;
            if applied.state.is_some() {
                continue;
            }
            if !applied.merged {
                stats.sessions += 1;
            }
            if let Some(dated) = sitting.dated {
                if stats.first_read == 0 || dated.start < stats.first_read {
                    stats.first_read = dated.start;
                }
                if Day::parse(&stats.last_read_day).is_none_or(|last| dated.day > last) {
                    stats.days_read += 1;
                    stats.last_read_day = dated.day.to_string();
                }
            }
        }
    }

    pub fn state_saved(&mut self, sittings: &[Sitting]) {
        for sitting in sittings {
            self.applied.entry(sitting.key).or_default().state = Some(sitting.totals);
        }
    }

    /// Names the book in `books.json` and brings `summary.json` up to date.
    pub fn write_derived(&self) -> Result<()> {
        if let Some(title) = &self.title {
            update_books(&self.root, |books| name(books.books.entry(self.book_id.clone()).or_default(), title))?;
        }
        let now = (self.now)();
        let Some(today) = Day::at(now, self.zone) else { return Ok(()) };
        let monday = today.monday();
        let mut summary = StatsSummary {
            version: VERSION,
            date: today.to_string(),
            week_start: monday.to_string(),
            ..Default::default()
        };
        let mut years = vec![monday.year(), today.year()];
        years.dedup();
        for year in years {
            for session in read_year(&self.root, year).sessions {
                let Some(day) = Day::parse(&session.date) else { continue };
                if (monday..=today).contains(&day) {
                    summary.week_secs += session.secs;
                    if day == today {
                        summary.today_secs += session.secs;
                    }
                }
            }
        }
        if read_summary(&self.root).as_ref() == Some(&summary) {
            return Ok(());
        }
        let _lock = lock();
        crate::store::atomic(&dir(&self.root).join("summary.json"), &summary)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stats::Dated;

    fn sitting(key: u64, day: &str, start: u64, end: u64, secs: u64) -> Sitting {
        let day = Day::parse(day).unwrap();
        let base = day.start(0);
        Sitting {
            key,
            dated: Some(Dated { day, start: base + start, end: base + end, tz_offset_mins: 0 }),
            totals: Totals { secs, pages: secs / 30, chars: secs * 20, timed_secs: secs },
        }
    }
    fn recorder(root: &Path) -> Recorder {
        Recorder {
            zone: |_| Some(0),
            now: || Day::parse("2026-11-25").unwrap().start(0) + 3600,
            ..Recorder::new(root.into(), "book".into())
        }
    }
    /// Writes like `verso-position`: sessions, then the book's totals.
    fn record(r: &mut Recorder, stats: &mut BookStats, sittings: &[Sitting]) {
        r.write_sessions(sittings).unwrap();
        r.apply(sittings, stats);
        r.state_saved(sittings);
        r.write_derived().unwrap();
    }
    fn sessions(root: &Path, year: i32) -> Vec<(u64, String, u64, u64, u64)> {
        read_year(root, year)
            .sessions
            .into_iter()
            .map(|s| (s.id, s.date, s.start % 86_400, s.end % 86_400, s.secs))
            .collect()
    }

    #[test]
    fn checkpoints_upsert_and_nearby_sittings_merge_across_reopens() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let mut stats = BookStats::default();
        let mut r = recorder(root);
        // A checkpoint, then the same sitting grown, twice (a retry).
        record(&mut r, &mut stats, &[sitting(0, "2026-11-24", 3600, 4200, 600)]);
        record(&mut r, &mut stats, &[sitting(0, "2026-11-24", 3600, 4500, 900)]);
        record(&mut r, &mut stats, &[sitting(0, "2026-11-24", 3600, 4500, 900)]);
        assert_eq!(sessions(root, 2026), [(1, "2026-11-24".into(), 3600, 4500, 900)]);
        assert_eq!((stats.read_secs, stats.read_pages, stats.sessions, stats.days_read), (900, 30, 1, 1));
        // Reopened (or relaid out) four minutes later: the same session.
        let mut r = recorder(root);
        record(&mut r, &mut stats, &[sitting(0, "2026-11-24", 4740, 4800, 60)]);
        assert_eq!(sessions(root, 2026), [(1, "2026-11-24".into(), 3600, 4800, 960)]);
        assert_eq!((stats.read_secs, stats.sessions, stats.days_read), (960, 1, 1));
        // Six minutes after: another session. The next day: another day read.
        let mut r = recorder(root);
        record(&mut r, &mut stats, &[sitting(0, "2026-11-24", 5161, 5200, 39), sitting(1, "2026-11-25", 60, 100, 40)]);
        let ids: Vec<_> = sessions(root, 2026).iter().map(|s| (s.0, s.4)).collect();
        assert_eq!(ids, [(1, 960), (2, 39), (3, 40)]);
        assert_eq!((stats.read_secs, stats.sessions, stats.days_read), (1039, 3, 2));
        assert_eq!((stats.first_read % 86_400, stats.last_read_day.as_str()), (3600, "2026-11-25"));
        let summary = read_summary(root).unwrap();
        assert_eq!((summary.date.as_str(), summary.week_start.as_str()), ("2026-11-25", "2026-11-23"));
        assert_eq!((summary.today_secs, summary.week_secs), (40, 1039));
        // A sitting across New Year goes to both years' files.
        record(
            &mut r,
            &mut stats,
            &[sitting(2, "2026-12-31", 86_300, 86_400, 100), sitting(3, "2027-01-01", 0, 50, 50)],
        );
        assert_eq!(sessions(root, 2027), [(1, "2027-01-01".into(), 0, 50, 50)]);
        assert_eq!(sessions(root, 2026).len(), 4);
    }

    #[test]
    fn finished_dates_follow_finishing_undoing_and_rereading() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let at = |day: &str| Day::parse(day).unwrap().start(0) + 3600;
        let utc: Zone = |_| Some(0);
        let mut old = BookState::default();
        let finish = |old: &mut BookState, finished: bool, when: u64| {
            let mut new = old.clone();
            new.mark_finished(finished, when);
            let change = Finish::between("b", old, &new, utc);
            *old = new;
            let title = Title { title: "Emma".into(), authors: "Jane Austen".into() };
            record_finished(root, &[(change.unwrap(), Some(title))]).unwrap();
            let record = read_books(root).books["b"].clone();
            (record.finished, record.finished_dates)
        };
        assert_eq!(finish(&mut old, true, at("2025-03-01")), (true, vec!["2025-03-01".into()]));
        // Re-read and finished again; then Undo removes only that day.
        old.rereading = true;
        assert_eq!(finish(&mut old, true, at("2026-11-24")).1, ["2025-03-01", "2026-11-24"]);
        assert_eq!(finish(&mut old, false, at("2026-11-24")), (false, vec!["2025-03-01".into()]));
        assert_eq!(read_books(root).books["b"].title, "Emma");
        // Nothing changes without a change of state.
        assert_eq!(Finish::between("b", &old, &old, utc), None);
    }
}
