//! Reading statistics: time, pages and characters read, per sitting.
//!
//! `tracker::ReadingTracker` lives in the reader and times the bare page
//! while it is on screen (no reader overlay, app overlay or pushed screen
//! over it), in memory: nothing is written on a page turn. It hands
//! [`Sitting`] snapshots to the `verso-position` FIFO on `Flush` barriers
//! (close, sleep, quit) and on a turn or pause at least `CHECKPOINT` after
//! the last one. There `store::Recorder` upserts them into `stats/YYYY.json`,
//! adds what grew since the last snapshot to `BookState.stats`, and updates
//! `stats/books.json` and `stats/summary.json`. Statistics are best effort:
//! a failed write never blocks closing a book or exiting.
pub mod aggregate;
pub mod store;
pub mod tracker;

use serde::{Deserialize, Serialize};
use std::time::Duration;

/// A page shown for less than this was skimmed or turned by accident.
pub const MIN_DWELL: Duration = crate::reader::speed::MIN_SAMPLE;
/// A page shown for longer means the reader stepped away: dropped, not
/// clamped, so a Kindle set down before auto-sleep invents no minutes.
pub const MAX_DWELL: Duration = crate::reader::speed::MAX_SAMPLE;
/// Pauses up to this long (a lookup, a menu, a short sleep, a quick trip
/// Home) continue the sitting, in memory and in the stored sessions.
pub const SESSION_MERGE_GAP: Duration = Duration::from_secs(5 * 60);
/// A sitting shorter than this was a glance and isn't recorded.
pub const MIN_SESSION_SECS: u64 = 10;
/// Reading time between opportunistic writes of the open sitting.
pub const CHECKPOINT: Duration = Duration::from_secs(10 * 60);
/// 2020-01-01: a wall clock before it isn't set, so nothing is dated by it.
pub const CLOCK_SET: u64 = 1_577_836_800;
/// 2007-01-01: a finish time before it is unknown (0) or was read from an
/// unset clock. Unlike a clock reading now, a finish may be years old: it
/// can come from KOReader's `summary.modified` date.
pub const FINISHES_SINCE: u64 = 1_167_609_600;

/// The local time zone's offset from UTC at a Unix time, in seconds.
pub type Zone = fn(u64) -> Option<i32>;

/// A local calendar day, counted in days since 1970-01-01.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Day(pub i64);
impl Day {
    /// The local day at `unix`, `offset` seconds east of UTC.
    pub fn of(unix: u64, offset: i32) -> Self {
        Self((unix as i64 + i64::from(offset)).div_euclid(86_400))
    }
    /// The day at `unix` in the local time zone `zone`; None while the
    /// clock isn't set.
    pub fn at(unix: u64, zone: Zone) -> Option<Self> {
        (unix >= CLOCK_SET).then(|| Self::of(unix, zone(unix).unwrap_or(0)))
    }
    /// The day a book was finished at `unix` (`BookState.status_at`) in
    /// `zone`; None when unknown.
    pub fn finished_at(unix: u64, zone: Zone) -> Option<Self> {
        (unix >= FINISHES_SINCE).then(|| Self::of(unix, zone(unix).unwrap_or(0)))
    }
    /// Today in the local time zone; None while the clock isn't set.
    pub fn today() -> Option<Self> {
        Self::at(crate::update::unix_now(), crate::clock::utc_offset)
    }
    /// Its local midnight as a Unix time, with `offset`.
    pub fn start(self, offset: i32) -> u64 {
        (self.0 * 86_400 - i64::from(offset)).max(0) as u64
    }
    pub fn next(self) -> Self {
        Self(self.0 + 1)
    }
    pub fn year(self) -> i32 {
        crate::clock::civil_from_days(self.0).0
    }
    /// The Monday that starts its week.
    pub fn monday(self) -> Self {
        // 1970-01-01 was a Thursday.
        Self(self.0 - (self.0 + 3).rem_euclid(7))
    }
    /// `2026-11-23`.
    pub fn parse(text: &str) -> Option<Self> {
        let mut parts = text.split('-');
        let year: i32 = parts.next()?.parse().ok()?;
        let month: u8 = parts.next()?.parse().ok()?;
        let day: u8 = parts.next()?.parse().ok()?;
        if parts.next().is_some() || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
            return None;
        }
        let days = crate::clock::days_from_civil(year, month, day);
        (crate::clock::civil_from_days(days) == (year, month, day)).then_some(Self(days))
    }
}
impl std::fmt::Display for Day {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (year, month, day) = crate::clock::civil_from_days(self.0);
        write!(f, "{year:04}-{month:02}-{day:02}")
    }
}

/// What a sitting read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Totals {
    pub secs: u64,
    pub pages: u64,
    /// Characters of text left behind by forward turns after a timed page.
    pub chars: u64,
    /// The time those forward turns took: pace is `chars / timed_secs`.
    pub timed_secs: u64,
}
impl Totals {
    fn plus(self, other: Totals) -> Totals {
        Totals {
            secs: self.secs + other.secs,
            pages: self.pages + other.pages,
            chars: self.chars + other.chars,
            timed_secs: self.timed_secs + other.timed_secs,
        }
    }
    fn minus(self, other: Totals) -> Totals {
        Totals {
            secs: self.secs.saturating_sub(other.secs),
            pages: self.pages.saturating_sub(other.pages),
            chars: self.chars.saturating_sub(other.chars),
            timed_secs: self.timed_secs.saturating_sub(other.timed_secs),
        }
    }
}

/// When a sitting was, by the wall clock. Absent while the clock is unset.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Dated {
    pub day: Day,
    /// Unix seconds; `end >= start`.
    pub start: u64,
    pub end: u64,
    pub tz_offset_mins: i16,
}

/// A snapshot of one sitting: one book, one local day, no pause over
/// `SESSION_MERGE_GAP`. Totals are cumulative, so sending a sitting again
/// replaces what was sent before rather than adding to it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sitting {
    /// Unique within one reader's tracker.
    pub key: u64,
    pub dated: Option<Dated>,
    pub totals: Totals,
}

/// A book's reading totals, cached in `books/<id>.json` so Book Details and
/// the Finished sheet never read the yearly session files.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BookStats {
    pub read_secs: u64,
    pub read_pages: u64,
    pub read_chars: u64,
    pub timed_secs: u64,
    pub sessions: u32,
    /// When the first recorded session started (Unix seconds, 0 = never).
    pub first_read: u64,
    /// `YYYY-MM-DD` of the local day it was read on, wherever the Kindle is
    /// now; empty for none, or in files from before it was kept.
    pub first_read_day: String,
    pub days_read: u32,
    /// `YYYY-MM-DD` of the latest day read; empty for none.
    pub last_read_day: String,
}

impl BookStats {
    pub fn totals(&self) -> Totals {
        Totals { secs: self.read_secs, pages: self.read_pages, chars: self.read_chars, timed_secs: self.timed_secs }
    }
    /// These totals with `sittings` not yet written added, for a live view:
    /// each of their days after `last_read_day` counts once. `sessions` is
    /// left alone, since storage may merge a sitting into the last session.
    pub fn with(&self, sittings: &[Sitting]) -> BookStats {
        let mut stats = self.clone();
        for sitting in sittings {
            stats.apply_sitting(sitting.totals, sitting.dated);
        }
        stats
    }
    /// Adds `totals` read in a sitting `dated` when it has a day: an
    /// earlier start moves the first read, and a day after `last_read_day`
    /// counts once.
    pub fn apply_sitting(&mut self, totals: Totals, dated: Option<Dated>) {
        let sum = self.totals().plus(totals);
        (self.read_secs, self.read_pages, self.read_chars, self.timed_secs) =
            (sum.secs, sum.pages, sum.chars, sum.timed_secs);
        let Some(dated) = dated else { return };
        if self.first_read == 0 || dated.start < self.first_read {
            self.first_read = dated.start;
            self.first_read_day = dated.day.to_string();
        }
        if Day::parse(&self.last_read_day).is_none_or(|last| dated.day > last) {
            self.days_read += 1;
            self.last_read_day = dated.day.to_string();
        }
    }
}

/// How a book is named in `stats/books.json`, so its history keeps its
/// name after the file is deleted.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Title {
    pub title: String,
    pub authors: String,
}
impl Title {
    pub fn of(book: &crate::library::Book) -> Self {
        Self { title: crate::screens::reader::book_title(book), authors: book.metadata.authors.clone() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_print_parse_and_find_their_week() {
        let day = Day::parse("2024-02-29").unwrap();
        assert_eq!(day.to_string(), "2024-02-29");
        assert_eq!(day.year(), 2024);
        assert_eq!(day.monday().to_string(), "2024-02-26");
        assert_eq!(Day::parse("2024-03-04").unwrap().monday().to_string(), "2024-03-04");
        assert_eq!(Day::parse("2026-01-01").unwrap().monday().to_string(), "2025-12-29");
        for bad in ["2023-02-29", "2024-13-01", "2024-1", "x"] {
            assert_eq!(Day::parse(bad), None, "{bad}");
        }
        // Local days follow the offset; midnight is the day's first second.
        let midnight = Day::parse("2026-11-23").unwrap().start(4 * 3600);
        assert_eq!(Day::of(midnight, 4 * 3600).to_string(), "2026-11-23");
        assert_eq!(Day::of(midnight - 1, 4 * 3600).to_string(), "2026-11-22");
        assert_eq!(Day::at(1_000, |_| Some(0)), None, "the clock isn't set");
    }
}
