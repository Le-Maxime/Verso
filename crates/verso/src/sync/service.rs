//! The `verso-sync` thread behind `Store::sync()`: the only owner of
//! `sync-state.json` and the only place that talks to the server. The UI
//! only sends [`Job`]s and drains [`Reply`]s; it never waits.
//!
//! - A push is queued in `pending` first (the newest position per book), then
//!   sent when a request may go out. Every send reads the server's record
//!   first and drops the push when [`may_push`] says another device read
//!   further since; the next open offers that position instead.
//! - Pending positions go out with the open book first, then newest first.
//!   A `PUT` the server rejects with 404 or 422 (a book BookOrbit doesn't
//!   have) drops only that book; the rest still go, nothing backs off, and
//!   only `Preset::Other` reports it when every book was rejected.
//! - A login's first *Sync now* that reaches the server backfills: it queues
//!   every opened syncable book from `library.json` and `books/<id>.json`
//!   (`Hooks::opened_books`, read once) that isn't pending or pushed yet,
//!   and sets `backfilled`. An empty library index leaves it unset.
//! - The record that stopped a send is remembered (`refused`) and offered
//!   when an open or wake doesn't reach the server (checking off, offline,
//!   back-off, battery, the 401 stop, a book it can't name), without the
//!   network. It is dropped once seen or older than our last push, when our
//!   push for the book goes through, when a check gets any other record or
//!   none, and with the login.
//! - *Sync now* first queues the open book's page on screen, which the
//!   reader hands over (`Service::set_page`) whenever a new one reaches the
//!   screen, moved since the open or not: the user asked to send it. Its
//!   send reads the server first like any other, so a record from another
//!   device that we haven't seen stops it and the check offers that.
//! - **Off** does nothing. Checking and sending are each Automatic or
//!   Manual: Manual waits for *Sync now* (pushes still queue), Automatic
//!   pulls or sends on its triggers. Automatic checking asks at an open or
//!   a wake only while that moment's toggle (`check_on_open`,
//!   `check_on_wake`) is on.
//! - Network errors back off (1, 5, 15 min, or the server's longer
//!   `Retry-After`, at most an hour)
//!   and keep `pending`; the thread retries a flush when the back-off ends.
//!   A 401 stops automatic sync until the login changes. *Sync now* tries
//!   regardless of both.
//! - Whether a request may go out, and whether to hold Wi-Fi for it, is the
//!   [`Reach`] hook's call, made from the job's [`Trigger`] and the
//!   [`WifiRule`] setting ([`reach`] on the device): in Automatic Wi-Fi mode,
//!   opening, waking and closing hold Wi-Fi and wait for a network when the
//!   rule allows it; *Sync now* always holds; everything else goes out only
//!   over Wi-Fi that's already connected. A wake's pull also sends what is
//!   pending while sending is Automatic, whether or not it checks.
//! - Sleep's send gets [`SLEEP_SEND`] in all, and its network errors don't
//!   back off: sleep is turning Wi-Fi off, and the wake's pull should go.
//! - Replies to a pull carry the reader's open generation, so the reader
//!   drops answers for a book it has since closed. *Sync now* and *Test
//!   connection* are asked through [`Service::ask`] and answered by id, so
//!   Settings and the Top Drawer each take only their own answer; they are
//!   answered whatever the settings (Off answers an error). At most [`MAX_REPLIES`]
//!   wait to be taken: older ones nobody took are dropped.
//!
//! The address, username and key never go into the log.
use super::state::State;
use super::{Config, Key, Local, Login, Preset, Remote, Seen, Server, SyncError, WifiRule, fresh, may_push};
use crate::lock::MutexExt;
use crate::platform::wifi::{self, Hold, Keeper, Link};
use crate::platform::{Battery, Waker};
use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, mpsc};
use std::time::{Duration, Instant};

/// Network errors wait this long before the next try, step by step.
const BACKOFF: [Duration; 3] = [Duration::from_secs(60), Duration::from_secs(5 * 60), Duration::from_secs(15 * 60)];
/// The longest `Retry-After` honoured: the header is the server's to set,
/// and a huge value would overflow `Instant` (an abort) or stop sync.
const MAX_RETRY_AFTER: Duration = Duration::from_secs(60 * 60);
/// How long sleep's send may take, all requests together.
pub const SLEEP_SEND: Duration = Duration::from_secs(3);
/// Replies waiting to be taken; older ones are dropped (a pull for a book
/// since closed, an answer whose page was left).
const MAX_REPLIES: usize = 8;
/// How many completed books `flush` batches before writing `sync-state.json`.
const SAVE_BATCH: usize = 10;

/// Why a job runs. [`Reach`] decides from it whether a request may go out
/// and whether it may hold Wi-Fi on for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trigger {
    /// A book opened.
    Open,
    /// The Kindle woke.
    Wake,
    /// A book closed.
    Close,
    /// The Kindle is going to sleep.
    Sleep,
    /// The position changed while reading.
    Reading,
    /// Wi-Fi joined a network.
    Joined,
    /// The back-off ended with positions still to send.
    Retry,
    /// *Sync now*.
    SyncNow,
}

/// The book a job is about.
#[derive(Clone, Debug, PartialEq)]
pub struct Book {
    pub id: String,
    pub path: PathBuf,
    /// `BookState::sync_seen` as the reader knows it.
    pub seen: Option<Seen>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Job {
    /// Asks for the open book's record (checking Automatic only; otherwise,
    /// or when that fails, a remembered refusal answers); a wake's
    /// also sends what is pending while sending is Automatic. `generation`
    /// comes back with the reply. `battery`: the last reading, for
    /// whether Wi-Fi may be turned on.
    Pull { book: Book, generation: u64, trigger: Trigger, battery: Option<Battery> },
    /// Queues a position read here and, while sending is Automatic, sends
    /// what is pending.
    Push { book: Book, local: Local, trigger: Trigger, battery: Option<Battery> },
    /// Sends what is pending (sending Automatic only). `battery` as for
    /// [`Job::Pull`].
    Flush { trigger: Trigger, battery: Option<Battery> },
    /// Queues `page`, the open book's page on screen, sends what is pending, then asks for the
    /// open book's record, in Manual too. `id` comes back with the answer.
    SyncNow { id: u64, open: Option<(Book, u64)>, page: Option<Local> },
    /// *Test connection*: checks the address and login (Manual too).
    Check { id: u64 },
}

/// What Settings or the Top Drawer asks for; [`Service::ask`] sends it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    SyncNow,
    Check,
}

/// Who asked, so a rebuilt Settings page finds its own question again
/// ([`Service::waiting`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Asker {
    Settings,
    Drawer,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Reply {
    /// The server's record of the open book. `pushed` is our last push's
    /// timestamp and `ours` this device's id, for [`super::offer`].
    Pulled { generation: u64, id: String, remote: Option<Remote>, pushed: u64, ours: String },
    /// *Sync now* or *Test connection* `id` finished.
    Answered { id: u64, result: Result<(), SyncError> },
}

/// How the last request ended, for Settings.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    /// Unix seconds and the outcome.
    pub last: Option<(u64, Result<(), SyncError>)>,
    /// The login and server `last` was for: another's result isn't shown.
    pub last_login: Option<Login>,
    /// The login a 401 answered: automatic sync waits until it changes.
    pub stopped: Option<Login>,
}
impl Status {
    /// A 401 stopped automatic sync for `config`'s login (a changed login
    /// lifts it before any request goes out).
    pub fn stopped_for(&self, config: &Config) -> bool {
        self.stopped.as_ref() == Some(&config.login())
    }

    /// How the last request with `config`'s login and server ended.
    pub fn last_for(&self, config: &Config) -> Option<&(u64, Result<(), SyncError>)> {
        self.last.as_ref().filter(|_| self.last_login.as_ref() == Some(&config.login()))
    }
}

/// No request may go out now: a pull is skipped and a push stays pending.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Offline;

/// Whether a request may go out for a job, and the Wi-Fi hold to keep
/// while it runs (Automatic Wi-Fi). Runs on `verso-sync` and may wait.
pub type Reach = dyn Fn(Trigger, Option<Battery>, WifiRule) -> Result<Option<Hold>, Offline> + Send;
/// Builds the server for a configuration and this device's id; each
/// request gives up after the duration (None: the adapter's own).
pub(crate) type MakeServer = dyn Fn(&Config, &str, Option<Duration>) -> Box<dyn Server> + Send;
/// A book's `sync_seen` by id.
pub(crate) type ReadSeen = dyn Fn(&str) -> Option<Seen> + Send;

/// A previously opened syncable book, for the first *Sync now* backfill.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct OpenedBook {
    pub id: String,
    pub path: PathBuf,
    pub local: Local,
}

/// What the service asks of the rest of Verso; tests replace it.
pub(crate) struct Hooks {
    /// `Settings::progress_sync` now.
    pub config: Box<dyn Fn() -> Config + Send>,
    /// The server for a configuration and this device's id.
    pub server: Box<MakeServer>,
    pub reach: Box<Reach>,
    /// `BookState::sync_seen` from `books/<id>.json`, for pending pushes
    /// sent with no reader around.
    pub seen: Box<ReadSeen>,
    /// Previously opened syncable books from `library.json` and
    /// `books/<id>.json`. `None` when the library index is empty.
    pub opened_books: Box<dyn Fn() -> Option<Vec<OpenedBook>> + Send>,
}

enum Message {
    Job(Job),
    /// Answers once every job before it has run.
    #[cfg(test)]
    Ping(mpsc::Sender<()>),
}

#[derive(Default)]
struct Shared {
    replies: VecDeque<Reply>,
    /// Questions sent and not answered yet.
    asked: Vec<(u64, Asker, Ask)>,
    next_id: u64,
    waker: Option<Waker>,
    status: Status,
    /// The book the reader has open, and its open generation, for *Sync
    /// now* from Settings or the Top Drawer.
    open: Option<(Book, u64)>,
    /// The open's page on screen, with that open's generation, for *Sync
    /// now*.
    page: Option<(u64, Local)>,
}

/// The handle in `Store`. Dropping it ends the thread after its job.
pub struct Service {
    jobs: Mutex<Option<mpsc::Sender<Message>>>,
    shared: Arc<Mutex<Shared>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock_unpoisoned()
}

impl Service {
    /// The service for the device. `store` is a clone without the service
    /// handles, so the thread holds no cycle back to it.
    pub fn new(store: crate::store::Store, wifi: Arc<Keeper>) -> Arc<Self> {
        let path = State::path(&store.root());
        let books = store.clone();
        let library = store.clone();
        let hooks = Hooks {
            config: Box::new(move || store.settings().progress_sync),
            server: Box::new(|config, device_id, total| {
                Box::new(match total {
                    Some(total) => super::kosync::Kosync::bounded(config, device_id, total),
                    None => super::kosync::Kosync::new(config, device_id),
                })
            }),
            reach: Box::new(move |trigger, battery, rule| {
                reach(&wifi, &wifi::link, wifi::CONNECT_WAIT, trigger, battery, rule)
            }),
            seen: Box::new(move |id| books.book(id).sync_seen),
            opened_books: Box::new(move || opened_books(&library)),
        };
        Arc::new(Self::with(path, hooks))
    }

    pub(crate) fn with(path: PathBuf, hooks: Hooks) -> Self {
        let shared = Arc::new(Mutex::new(Shared::default()));
        let (tx, rx) = mpsc::channel();
        let thread_shared = shared.clone();
        let spawned = std::thread::Builder::new().name("verso-sync".into()).spawn(move || {
            let state = load_state(&path);
            Worker {
                path,
                loaded: state.is_some(),
                state: state.unwrap_or_default(),
                hooks,
                server: None,
                deadline: None,
                backoff: Backoff::default(),
                stopped: None,
                shared: thread_shared,
            }
            .run(rx)
        });
        let jobs = match spawned {
            Ok(_) => Some(tx),
            Err(e) => {
                log::error!("starting progress sync: {e}");
                None
            }
        };
        Self { jobs: Mutex::new(jobs), shared }
    }

    /// Sends `job`; false when the thread isn't running.
    pub fn send(&self, job: Job) -> bool {
        lock(&self.jobs).as_ref().is_some_and(|tx| tx.send(Message::Job(job)).is_ok())
    }

    /// Called when a reply is ready to take.
    pub fn set_waker(&self, waker: Waker) {
        lock(&self.shared).waker = Some(waker);
    }

    /// The pull replies, oldest first; answers stay for [`Self::answer`].
    pub fn take_pulls(&self) -> Vec<Reply> {
        let mut shared = lock(&self.shared);
        let (taken, rest) =
            std::mem::take(&mut shared.replies).into_iter().partition(|r| matches!(r, Reply::Pulled { .. }));
        shared.replies = rest;
        taken.into()
    }

    /// Sends *Sync now* (with the reader's open book and its unsent page) or *Test connection*
    /// for `asker`; returns the id its answer comes back with.
    pub fn ask(&self, asker: Asker, ask: Ask) -> u64 {
        let (id, open, page) = {
            let mut shared = lock(&self.shared);
            shared.next_id += 1;
            let id = shared.next_id;
            shared.asked.push((id, asker, ask));
            let open = shared.open.clone();
            let page = match ask {
                Ask::SyncNow => shared.page.clone().filter(|(g, _)| open.as_ref().is_some_and(|(_, o)| o == g)),
                Ask::Check => None,
            };
            (id, open, page.map(|(_, local)| local))
        };
        let sent = match ask {
            Ask::SyncNow => self.send(Job::SyncNow { id, open, page }),
            Ask::Check => self.send(Job::Check { id }),
        };
        if !sent {
            let error = SyncError::Network("progress sync didn't start".into());
            answer(&self.shared, Reply::Answered { id, result: Err(error) });
        }
        id
    }

    /// `asker`'s newest question still waiting for its answer, so a page
    /// rebuilt for a turn or a new font keeps waiting for it.
    pub fn waiting(&self, asker: Asker) -> Option<(u64, Ask)> {
        let shared = lock(&self.shared);
        shared.asked.iter().rev().find(|(_, from, _)| *from == asker).map(|&(id, _, ask)| (id, ask))
    }

    /// Takes question `id`'s answer: None while it is on its way. One
    /// dropped unanswered (too many waiting) answers that it was lost.
    pub fn answer(&self, id: u64) -> Option<Result<(), SyncError>> {
        let mut shared = lock(&self.shared);
        let found =
            shared.replies.iter().position(|r| matches!(r, Reply::Answered { id: answered, .. } if *answered == id));
        match found.and_then(|i| shared.replies.remove(i)) {
            Some(Reply::Answered { result, .. }) => Some(result),
            _ if shared.asked.iter().any(|(asked, ..)| *asked == id) => None,
            _ => Some(Err(SyncError::Network("the answer was lost".into()))),
        }
    }

    /// The reader opened a book that syncs, or learned its `sync_seen`.
    pub fn set_open(&self, book: Book, generation: u64) {
        lock(&self.shared).open = Some((book, generation));
    }

    /// The reader closed the open with `generation`.
    pub fn closed(&self, generation: u64) {
        let mut shared = lock(&self.shared);
        shared.open.take_if(|(_, open)| *open == generation);
        shared.page.take_if(|(open, _)| *open == generation);
    }

    /// The open with `generation` shows `page`, for *Sync now*. Only pages
    /// that reached the screen.
    pub fn set_page(&self, generation: u64, page: Local) {
        lock(&self.shared).page = Some((generation, page));
    }

    /// The book the reader has open, for [`Job::SyncNow`].
    pub fn open(&self) -> Option<(Book, u64)> {
        lock(&self.shared).open.clone()
    }

    #[cfg(test)]
    pub fn take_replies(&self) -> Vec<Reply> {
        lock(&self.shared).replies.drain(..).collect()
    }

    pub fn status(&self) -> Status {
        lock(&self.shared).status.clone()
    }

    #[cfg(test)]
    pub(crate) fn set_status(&self, status: Status) {
        lock(&self.shared).status = status;
    }

    /// Waits until every job sent before has run.
    #[cfg(test)]
    pub(crate) fn wait_idle(&self) {
        let (tx, rx) = mpsc::channel();
        if let Some(jobs) = lock(&self.jobs).as_ref() {
            let _ = jobs.send(Message::Ping(tx));
        }
        let _ = rx.recv_timeout(Duration::from_secs(10));
    }
}

/// Whether a job may reach the server now, and the Wi-Fi hold to keep while
/// it runs. In Automatic Wi-Fi mode, opening, waking and closing hold Wi-Fi
/// and wait up to `wait` for a network when `rule` allows it (`BatteryN`
/// holds when charging, at N% or more, or when the level is unknown); *Sync
/// now* holds it whatever the battery, as a lookup does. Otherwise Wi-Fi
/// must be connected already. Waits, so `verso-sync` only.
pub(crate) fn reach(
    keeper: &Keeper,
    link: &dyn Fn() -> anyhow::Result<Link>,
    wait: Duration,
    trigger: Trigger,
    battery: Option<Battery>,
    rule: WifiRule,
) -> Result<Option<Hold>, Offline> {
    let allowed = match rule {
        WifiRule::Never => false,
        WifiRule::Battery10 => battery.is_none_or(|b| b.charging || b.percent >= 10),
        WifiRule::Battery20 => battery.is_none_or(|b| b.charging || b.percent >= 20),
        WifiRule::Battery30 => battery.is_none_or(|b| b.charging || b.percent >= 30),
        WifiRule::Always => true,
    };
    let holds = match trigger {
        Trigger::Open | Trigger::Wake | Trigger::Close => allowed,
        Trigger::SyncNow => true,
        Trigger::Sleep | Trigger::Reading | Trigger::Joined | Trigger::Retry => false,
    };
    if holds && keeper.auto() {
        let hold = keeper.hold("progress sync");
        return match hold.wait_connected(wait) {
            Ok(()) => Ok(Some(hold)),
            Err(e) => {
                log::info!("sync: no Wi-Fi ({e:?})");
                Err(Offline)
            }
        };
    }
    match link() {
        Ok(Link::Connected) => Ok(None),
        Ok(_) => Err(Offline),
        Err(e) => {
            log::warn!("sync: reading Wi-Fi state: {e:#}");
            Err(Offline)
        }
    }
}

/// Network errors in a row and when the next try may go.
#[derive(Debug, Default)]
struct Backoff {
    failures: usize,
    until: Option<Instant>,
}
impl Backoff {
    fn blocked(&self, now: Instant) -> bool {
        self.until.is_some_and(|until| now < until)
    }
    /// `retry_after`: the server's wish, which may lengthen the step up to
    /// [`MAX_RETRY_AFTER`] but never shorten it (a `0` would retry in a loop).
    fn fail(&mut self, now: Instant, retry_after: Option<Duration>) {
        let step = BACKOFF[self.failures.min(BACKOFF.len() - 1)];
        self.failures += 1;
        self.until = Some(now + retry_after.map_or(step, |wish| wish.clamp(step, MAX_RETRY_AFTER.max(step))));
    }
    fn succeed(&mut self) {
        *self = Self::default();
    }
}

/// `sync-state.json`, or None (logged) when it can't be read.
fn load_state(path: &Path) -> Option<State> {
    State::load(path).map_err(|e| log::warn!("sync: {e:#}; reading it again before the next job")).ok()
}

/// An error for the log: a network error's text can name the server.
fn loggable(e: &SyncError) -> String {
    match e {
        SyncError::Network(_) => "couldn't reach the server".into(),
        other => other.to_string(),
    }
}

fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Queues `reply` (dropping the oldest past [`MAX_REPLIES`]) and wakes the UI.
fn answer(shared: &Mutex<Shared>, reply: Reply) {
    let waker = {
        let mut shared = lock(shared);
        if let Reply::Answered { id, .. } = &reply {
            shared.asked.retain(|(asked, ..)| asked != id);
        }
        shared.replies.push_back(reply);
        if shared.replies.len() > MAX_REPLIES {
            shared.replies.pop_front();
        }
        shared.waker.clone()
    };
    if let Some(waker) = waker {
        waker.wake();
    }
}

/// Reads previously opened syncable books from `library.json` and
/// `books/<id>.json`. Returns `None` when the library index is empty so a
/// backfill before the first scan doesn't mark `backfilled`.
pub(crate) fn opened_books(store: &crate::store::Store) -> Option<Vec<OpenedBook>> {
    let library = store.library();
    if library.books.is_empty() {
        return None;
    }
    let saved = store.book_state_ids();
    let mut seen_ids = HashSet::new();
    let mut opened = Vec::new();
    for book in library.books {
        if !book.available || book.id.is_empty() || !super::syncable(&book.path) {
            continue;
        }
        if !seen_ids.insert(book.id.clone()) {
            continue;
        }
        if saved.as_ref().is_some_and(|ids| !ids.contains(&book.id)) {
            continue;
        }
        let state = store.book(&book.id);
        if state.position.0.is_empty() {
            continue;
        }
        opened.push(OpenedBook {
            id: book.id,
            path: book.path,
            // The percentage of the whole text, as the reader pushes it, not
            // the main-text one Home shows.
            local: Local { progress: state.raw_progress(), position: state.position, at: state.last_opened },
        });
    }
    Some(opened)
}

/// How sending one pending book ended without stopping the flush.
enum SendOutcome {
    /// Pushed, refused (remote ahead), or already absent from `pending`.
    Done,
    /// Server rejected `PUT` with 404 or 422 (e.g. a local-only book).
    Rejected(SyncError),
}

/// The thread's side: everything here lives on `verso-sync`.
struct Worker {
    path: PathBuf,
    state: State,
    /// `state` came from `sync-state.json`. Until it does (the file
    /// couldn't be read), jobs wait and nothing is saved.
    loaded: bool,
    hooks: Hooks,
    /// Built for this login and request timeout.
    server: Option<(Login, Option<Duration>, Box<dyn Server>)>,
    /// Sleep's send: requests stop at this moment.
    deadline: Option<Instant>,
    backoff: Backoff,
    /// The login a 401 answered.
    stopped: Option<Login>,
    shared: Arc<Mutex<Shared>>,
}

impl Worker {
    fn run(mut self, rx: mpsc::Receiver<Message>) {
        loop {
            // A back-off with positions still to send retries by itself.
            let retry = self.backoff.until.filter(|_| !self.state.pending.is_empty());
            let message = match retry {
                Some(until) => match rx.recv_timeout(until.saturating_duration_since(Instant::now())) {
                    Ok(message) => message,
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        self.backoff.until = None;
                        Message::Job(Job::Flush { trigger: Trigger::Retry, battery: None })
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                },
                None => match rx.recv() {
                    Ok(message) => message,
                    Err(_) => break,
                },
            };
            match message {
                Message::Job(job) => self.job(job),
                #[cfg(test)]
                Message::Ping(done) => {
                    let _ = done.send(());
                }
            }
        }
    }

    fn job(&mut self, job: Job) {
        let config = (self.hooks.config)();
        if !config.on {
            // Settings and the Top Drawer wait for these.
            if let Job::SyncNow { id, .. } | Job::Check { id } = job {
                self.reply(Reply::Answered { id, result: Err(SyncError::Off) });
            }
            return;
        }
        if !config.has_login() {
            if let Job::SyncNow { id, .. } | Job::Check { id } = job {
                self.reply(Reply::Answered { id, result: Err(SyncError::NoLogin) });
            }
            return;
        }
        if !self.loaded() {
            // Positions stay in `books/<id>.json`: the next open or close
            // queues them again.
            if let Job::SyncNow { id, .. } | Job::Check { id } = job {
                self.reply(Reply::Answered { id, result: Err(SyncError::Storage) });
            }
            return;
        }
        if self.state.for_login(&config.login().fingerprint()) {
            self.save();
        }
        match job {
            Job::Pull { book, generation, trigger, battery } => {
                // Each moment's own toggle; Manual checking ignores them.
                let toggle = match trigger {
                    Trigger::Open => config.check_on_open,
                    Trigger::Wake => config.check_on_wake,
                    _ => true,
                };
                let checks = toggle && self.checks(&config);
                // A wake sends what is pending under the same hold, checking
                // or not: a sleep with Wi-Fi off left it waiting. Nothing
                // pending holds no Wi-Fi.
                let sends = trigger == Trigger::Wake && self.sends(&config) && !self.state.pending.is_empty();
                // Reach only for a request: a pull answered from memory
                // holds no Wi-Fi.
                let wants = (checks || sends) && !self.backoff.blocked(Instant::now());
                let Some(_hold) = wants.then(|| (self.hooks.reach)(trigger, battery, config.wifi).ok()).flatten()
                else {
                    self.remembered(&book, generation);
                    return;
                };
                let replied = match checks.then(|| self.pull(&config, &book, generation)) {
                    Some(Ok(replied)) => replied,
                    Some(Err(_)) => {
                        self.remembered(&book, generation);
                        return;
                    }
                    None => false,
                };
                if sends {
                    let _ = self.flush(&config, Some(&book));
                }
                // After the send, so a record that stopped this wake's own
                // send is offered now, not at the next open or wake.
                if !replied {
                    self.remembered(&book, generation);
                }
            }
            Job::Push { book, local, trigger, battery } => {
                if !self.queue(&config, &book, local) {
                    return;
                }
                if self.sends(&config) && !self.backoff.blocked(Instant::now()) {
                    let Ok(_hold) = (self.hooks.reach)(trigger, battery, config.wifi) else { return };
                    self.deadline = (trigger == Trigger::Sleep).then(|| Instant::now() + SLEEP_SEND);
                    let _ = self.flush(&config, Some(&book));
                    self.deadline = None;
                }
            }
            Job::Flush { trigger, battery } => {
                if self.state.pending.is_empty() || !self.sends(&config) || self.backoff.blocked(Instant::now()) {
                    return;
                }
                let Ok(_hold) = (self.hooks.reach)(trigger, battery, config.wifi) else { return };
                let open = lock(&self.shared).open.as_ref().map(|(book, _)| book.clone());
                let _ = self.flush(&config, open.as_ref());
            }
            Job::SyncNow { id, open, page } => {
                // Queued first, so it waits in `pending` when offline.
                if let (Some((book, _)), Some(local)) = (&open, page) {
                    self.queue(&config, book, local);
                }
                let result = match (self.hooks.reach)(Trigger::SyncNow, None, config.wifi) {
                    Err(Offline) => Err(SyncError::Network("no Wi-Fi connection".into())),
                    Ok(_hold) => {
                        self.backfill(&config);
                        self.flush(&config, open.as_ref().map(|(book, _)| book)).and_then(|()| match &open {
                            Some((book, generation)) => self.pull(&config, book, *generation).map(|_| ()),
                            None => Ok(()),
                        })
                    }
                };
                self.reply(Reply::Answered { id, result });
            }
            Job::Check { id } => {
                let result = match (self.hooks.reach)(Trigger::SyncNow, None, config.wifi) {
                    Err(Offline) => Err(SyncError::Network("no Wi-Fi connection".into())),
                    Ok(_hold) => self.server(&config).check(),
                };
                // The answer says whether this login works: a 401 stops
                // automatic sync as any request's would, and a success lifts
                // the stop and the back-off (the server is reachable again).
                match &result {
                    Ok(()) => {
                        self.stopped = None;
                        self.backoff.succeed();
                    }
                    Err(SyncError::Unauthorized) => self.stopped = Some(config.login()),
                    Err(e) => log::info!("sync: check: {}", loggable(e)),
                }
                lock(&self.shared).status.stopped = self.stopped.clone();
                self.reply(Reply::Answered { id, result });
            }
        }
    }

    /// Whether `state` is the saved one, reading the file again if it
    /// couldn't be read before.
    fn loaded(&mut self) -> bool {
        if !self.loaded
            && let Some(state) = load_state(&self.path)
        {
            (self.state, self.loaded) = (state, true);
        }
        self.loaded
    }

    /// Checking is Automatic, and no 401 for this login.
    fn checks(&self, config: &Config) -> bool {
        config.checks_automatically() && self.stopped.as_ref() != Some(&config.login())
    }

    /// Sending is Automatic, and no 401 for this login.
    fn sends(&self, config: &Config) -> bool {
        config.sends_automatically() && self.stopped.as_ref() != Some(&config.login())
    }

    /// The server for this login. During sleep's send, its requests give up
    /// at the deadline, so it's built again for each one.
    fn server(&mut self, config: &Config) -> &dyn Server {
        let login = config.login();
        let total = self.deadline.map(|d| d.saturating_duration_since(Instant::now()));
        if self.server.as_ref().is_none_or(|(built, bound, _)| *built != login || *bound != total) {
            let server = (self.hooks.server)(config, &self.state.device_id, total);
            self.server = Some((login, total, server));
        }
        self.server.as_ref().map(|(_, _, server)| server.as_ref()).expect("just built")
    }

    /// Whether a request may start: always, except past sleep's deadline.
    fn in_time(&self) -> Result<(), SyncError> {
        match self.deadline {
            Some(deadline) if Instant::now() >= deadline => Err(SyncError::Network("out of time before sleep".into())),
            _ => Ok(()),
        }
    }

    /// The book's key, computed from the file when its stamp changed. Does not
    /// save `state`; returns `(key, computed)`.
    fn ensure_key(&mut self, config: &Config, id: &str, path: &Path) -> Option<(Key, bool)> {
        let stamp = std::fs::metadata(path).and_then(|m| {
            if !m.is_file() {
                return Err(std::io::Error::other("not a regular file"));
            }
            crate::library::worker::stamp(&m).map_err(std::io::Error::other)
        });
        let stamp = match stamp {
            Ok(stamp) => stamp,
            Err(e) => {
                log::warn!("sync: reading book {id}: {e}");
                return None;
            }
        };
        self.server(config);
        let server = &self.server.as_ref().expect("just built").2;
        let mut computed = false;
        let key = self.state.key(id, &stamp, || {
            computed = true;
            server.book_key(path)
        });
        match key {
            Ok(key) => Some((key, computed)),
            Err(e) => {
                log::warn!("sync: naming book {id}: {e}");
                None
            }
        }
    }

    /// The book's key, computed from the file when its stamp changed.
    fn key(&mut self, config: &Config, book: &Book) -> Option<Key> {
        let (key, computed) = self.ensure_key(config, &book.id, &book.path)?;
        if computed {
            self.save();
        }
        Some(key)
    }

    /// Queues previously opened syncable books once per login, on the first
    /// online *Sync now*.
    fn backfill(&mut self, config: &Config) {
        if self.state.backfilled {
            return;
        }
        let Some(books) = (self.hooks.opened_books)() else {
            return;
        };
        let mut queued = 0usize;
        for book in books {
            if self.state.pending.contains_key(&book.id) || self.state.pushed.contains_key(&book.id) {
                continue;
            }
            if self.ensure_key(config, &book.id, &book.path).is_none() {
                continue;
            }
            self.state.pending.insert(book.id, book.local);
            queued += 1;
        }
        self.state.backfilled = true;
        self.save();
        if queued > 0 {
            log::info!("sync: backfill queued {queued} books");
        }
    }

    /// Adds a position to `pending`; false when the book can't be named.
    fn queue(&mut self, config: &Config, book: &Book, local: Local) -> bool {
        if self.ensure_key(config, &book.id, &book.path).is_none() {
            return false;
        }
        self.state.pending.insert(book.id.clone(), local);
        self.save();
        true
    }

    /// Sends every pending position (open book first, then newest `local.at`
    /// first, tie-broken by `id`), each after reading the server's record.
    /// Stops at the first error (except per-book `PUT` 404/422 rejections),
    /// keeping the rest pending.
    fn flush(&mut self, config: &Config, open: Option<&Book>) -> Result<(), SyncError> {
        let open_id = open.map(|b| b.id.as_str());
        let mut ids: Vec<String> = self.state.pending.keys().cloned().collect();
        ids.sort_by(|a, b| {
            let a_open = open_id == Some(a.as_str());
            let b_open = open_id == Some(b.as_str());
            b_open
                .cmp(&a_open)
                .then_with(|| {
                    let a_at = self.state.pending.get(a).map_or(0, |l| l.at);
                    let b_at = self.state.pending.get(b).map_or(0, |l| l.at);
                    b_at.cmp(&a_at)
                })
                .then_with(|| a.cmp(b))
        });
        let mut unsaved = 0usize;
        let mut succeeded = 0usize;
        let mut last_rejected: Option<SyncError> = None;
        for id in ids {
            let Some(key) = self.state.known_key(&id) else {
                log::warn!("sync: book {id} has no key; dropping its position");
                self.state.pending.remove(&id);
                unsaved += 1;
                if unsaved >= SAVE_BATCH {
                    self.save();
                    unsaved = 0;
                }
                continue;
            };
            let seen = match open.filter(|book| book.id == id) {
                Some(book) => book.seen.clone(),
                None => (self.hooks.seen)(&id),
            };
            match self.send_one(config, &id, &key, seen.as_ref()) {
                Ok(SendOutcome::Done) => {
                    succeeded += 1;
                    self.outcome(config, Ok(()));
                    unsaved += 1;
                    if unsaved >= SAVE_BATCH {
                        self.save();
                        unsaved = 0;
                    }
                }
                Ok(SendOutcome::Rejected(e)) => {
                    last_rejected = Some(e);
                    unsaved += 1;
                    if unsaved >= SAVE_BATCH {
                        self.save();
                        unsaved = 0;
                    }
                }
                Err(e) => {
                    if unsaved > 0 {
                        self.save();
                    }
                    self.outcome(config, Err(e.clone()));
                    return Err(e);
                }
            }
        }
        if unsaved > 0 {
            self.save();
        }
        if succeeded == 0
            && let Some(err) = last_rejected
        {
            if config.preset == Preset::BookOrbit {
                self.outcome(config, Ok(()));
                return Ok(());
            }
            lock(&self.shared).status = Status {
                last: Some((unix_now(), Err(err.clone()))),
                last_login: Some(config.login()),
                stopped: self.stopped.clone(),
            };
            return Err(err);
        }
        Ok(())
    }

    fn send_one(
        &mut self,
        config: &Config,
        id: &str,
        key: &Key,
        seen: Option<&Seen>,
    ) -> Result<SendOutcome, SyncError> {
        let Some(local) = self.state.pending.get(id).cloned() else { return Ok(SendOutcome::Done) };
        let device_id = self.state.device_id.clone();
        let pushed = self.state.pushed.get(id).copied().unwrap_or(0);
        self.in_time()?;
        let remote = self.server(config).pull(key)?;
        let outcome = match remote {
            Some(remote) if !may_push(Some(&remote), &device_id, seen, pushed) => {
                log::info!("sync: book {id} was read further on another device; not sending");
                self.state.refuse(id, remote, &config.login().fingerprint());
                SendOutcome::Done
            }
            _ => {
                self.in_time()?;
                match self.server(config).push(key, &local) {
                    Ok(timestamp) => {
                        log::info!("sync: sent book {id}");
                        self.state.pushed.insert(id.to_owned(), timestamp);
                        self.state.refused.remove(id);
                        SendOutcome::Done
                    }
                    Err(e @ SyncError::Status(404 | 422)) => {
                        log::info!("sync: book {id} was rejected by the server ({e}); dropping");
                        SendOutcome::Rejected(e)
                    }
                    Err(e) => return Err(e),
                }
            }
        };
        self.state.pending.remove(id);
        Ok(outcome)
    }

    /// Asks the server for the book's record and replies with it; false,
    /// with no reply, when the book can't be named.
    fn pull(&mut self, config: &Config, book: &Book, generation: u64) -> Result<bool, SyncError> {
        let Some(key) = self.key(config, book) else { return Ok(false) };
        let result = self.in_time().and_then(|()| self.server(config).pull(&key));
        self.outcome(config, result.as_ref().map(|_| ()).map_err(Clone::clone));
        let remote = result?;
        // The server is authoritative: what it has now, even nothing,
        // supersedes the record it had when it stopped our send.
        if self.state.refused.get(&book.id).is_some_and(|old| remote.as_ref() != Some(old)) {
            self.state.refused.remove(&book.id);
            self.save();
        }
        let pushed = self.state.pushed.get(&book.id).copied().unwrap_or(0);
        let ours = self.state.device_id.clone();
        self.reply(Reply::Pulled { generation, id: book.id.clone(), remote, pushed, ours });
        Ok(true)
    }

    /// Answers a pull that didn't reach the server with the record that
    /// stopped our send, while it is still new against what the reader and
    /// `books/<id>.json` have seen and our last push; otherwise forgets it.
    /// Needs no key and no network.
    fn remembered(&mut self, book: &Book, generation: u64) {
        let Some(remote) = self.state.refused.get(&book.id).cloned() else { return };
        let pushed = self.state.pushed.get(&book.id).copied().unwrap_or(0);
        let ours = self.state.device_id.clone();
        let stored = (self.hooks.seen)(&book.id);
        if !(fresh(&remote, &ours, book.seen.as_ref(), pushed) && fresh(&remote, &ours, stored.as_ref(), pushed)) {
            self.state.refused.remove(&book.id);
            self.save();
            return;
        }
        log::info!("sync: book {}: offering the position that stopped our send", book.id);
        self.reply(Reply::Pulled { generation, id: book.id.clone(), remote: Some(remote), pushed, ours });
    }

    /// Notes how a request ended: back-off, the 401 stop, and Settings' status.
    fn outcome(&mut self, config: &Config, result: Result<(), SyncError>) {
        let now = Instant::now();
        match &result {
            Ok(()) => {
                self.backoff.succeed();
                self.stopped = None;
            }
            Err(SyncError::Unauthorized) => {
                log::warn!("sync: wrong username or password; automatic sync stops until the login changes");
                self.stopped = Some(config.login());
            }
            Err(e @ SyncError::Network(_)) if self.deadline.is_some() => {
                log::info!("sync: before sleep: {}", loggable(e));
            }
            Err(SyncError::TooManyRequests { retry_after }) => {
                log::info!("sync: the server is busy");
                self.backoff.fail(now, retry_after.map(Duration::from_secs));
            }
            Err(e) => {
                log::info!("sync: {}", loggable(e));
                self.backoff.fail(now, None);
            }
        }
        let mut shared = lock(&self.shared);
        shared.status = Status {
            last: Some((unix_now(), result)),
            last_login: Some(config.login()),
            stopped: self.stopped.clone(),
        };
    }

    fn reply(&self, reply: Reply) {
        answer(&self.shared, reply);
    }

    fn save(&self) {
        if !self.loaded {
            return;
        }
        if let Err(e) = self.state.save(&self.path) {
            log::warn!("sync: saving {}: {e:#}", super::state::FILE);
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;
