//! Progress sync's triggers in the reader. Opening the book and waking the
//! Kindle ask the server for its position, sent with the next page shown so
//! the battery reading in the bars is fresh. Close and sleep queue the page
//! when it moved since the open or the last send, and while reading one is
//! sent at most every [`PUSH_EVERY`]. Nothing here waits: `verso-sync` does
//! the work, and its pull replies come back through the waker, dropped
//! unless they carry this open's generation and book. The newest new one
//! waits in `State::pulled` for the card or the pill. The reader's side:
//! `start_sync`, `sync_presented`, `queue_sync`, `sync_on_wake`,
//! `receive_sync`.
use super::Reader;
use crate::document::Position;
use crate::store::BookState;
use crate::sync::service::{Book, Job, Reply, Trigger};
use crate::sync::{Local, Mode, Remote};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// While reading, positions go out at most this often.
pub(super) const PUSH_EVERY: Duration = Duration::from_secs(5 * 60);

#[derive(Default)]
pub(super) struct State {
    /// The open book, when sync isn't Off and its format syncs.
    book: Option<Book>,
    /// A pull to send with the next page shown.
    pull_due: Option<Trigger>,
    /// The position queued last, or the one the book opened at: an
    /// unchanged page isn't sent again.
    sent: Option<Position>,
    /// When the next push while reading may go.
    next_push: Option<Instant>,
    /// The server's newer position from another device, with our last
    /// push's timestamp, for the card or the pill.
    #[cfg_attr(not(test), allow(dead_code))] // until the card and pill offer it
    pub pulled: Option<(Remote, u64)>,
}

impl Reader {
    /// The book opened with `saved`: a pull goes with its first page in
    /// Automatic mode.
    pub(super) fn start_sync(&mut self, path: &std::path::Path, saved: &BookState) {
        let mode = self.settings.progress_sync.mode;
        if mode == Mode::Off || !crate::sync::syncable(path) {
            return;
        }
        let book = Book { id: self.id.clone(), path: path.to_path_buf(), seen: saved.sync_seen.clone() };
        self.sync = State { book: Some(book), ..State::default() };
        self.sync.pull_due = (mode == Mode::Automatic).then_some(Trigger::Open);
        self.store.sync().set_waker(self.worker.waker());
    }

    /// A frame reached the screen: the due pull, and a push while reading.
    pub(super) fn sync_presented(&mut self, now: Instant) {
        let (Some(book), Some(page)) = (&self.sync.book, &self.shown) else { return };
        let battery = self.bars.battery;
        if let Some(trigger) = self.sync.pull_due.take() {
            let job = Job::Pull { book: book.clone(), generation: self.bars.opened, trigger, battery };
            self.store.sync().send(job);
        }
        // The page the book opened at isn't sent back.
        self.sync.sent.get_or_insert_with(|| page.position.clone());
        let next = *self.sync.next_push.get_or_insert(now + PUSH_EVERY);
        if self.settings.progress_sync.mode == Mode::Automatic
            && now >= next
            && self.sync.sent.as_ref() != Some(&page.position)
        {
            self.sync.next_push = Some(now + PUSH_EVERY);
            self.queue_sync(Trigger::Reading);
        }
    }

    /// Close, sleep and reading: queues the page shown when it moved.
    pub(super) fn queue_sync(&mut self, trigger: Trigger) {
        let (Some(book), Some(page)) = (&self.sync.book, &self.shown) else { return };
        if self.sync.sent.as_ref() == Some(&page.position) {
            return;
        }
        let at = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let local = Local { position: page.position.clone(), progress: page.progress, at };
        self.sync.sent = Some(page.position.clone());
        let job = Job::Push { book: book.clone(), local, trigger, battery: self.bars.battery };
        self.store.sync().send(job);
    }

    /// The Kindle woke: a pull goes with the next page shown, which sends
    /// what is pending too.
    pub(super) fn sync_on_wake(&mut self) {
        if self.sync.book.is_some() && self.settings.progress_sync.mode == Mode::Automatic {
            self.sync.pull_due = Some(Trigger::Wake);
        }
    }

    /// Takes the pull replies: a new position for this open is kept, the
    /// rest (an earlier open's, one already dealt with) dropped.
    pub(super) fn receive_sync(&mut self) {
        let Some(book) = &self.sync.book else { return };
        for reply in self.store.sync().take_pulls() {
            let Reply::Pulled { generation, id, remote, pushed, ours } = reply else { continue };
            if generation != self.bars.opened || id != book.id {
                log::debug!("sync: dropping a reply for an earlier open");
                continue;
            }
            match remote {
                Some(remote) if crate::sync::fresh(&remote, &ours, book.seen.as_ref(), pushed) => {
                    log::info!("sync: the server has a newer position from another device");
                    self.sync.pulled = Some((remote, pushed));
                }
                _ => {}
            }
        }
    }
}
