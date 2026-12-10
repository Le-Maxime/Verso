//! Online lookup: Wikipedia articles and translations for the lookup card.
//! Nothing here runs unless the reader asks, and nothing is kept.
//!
//! [`Service`] runs each lookup on a short-lived thread and checks Wi-Fi there
//! before opening a socket; a [`Worker`] is one tab's view of it (`worker.rs`).
//! In Automatic Wi-Fi mode an open online tab holds Wi-Fi, and a request
//! holds it too and waits for a network instead of failing.
//! `wikipedia.rs` and `translate.rs` know the servers' formats.
//!
//! What is looked up comes from someone's book, so it never goes into the log.
pub mod translate;
pub mod wikipedia;
mod worker;

pub use worker::{Answer, Reply, Request, Service, Worker};

use crate::net::FetchError;

/// The most characters Wikipedia's search takes; the lookup card doesn't send
/// more.
pub const QUERY_LIMIT: usize = 300;

/// The largest reply read, decompressed. The longest articles are under half
/// of this as plain text.
const MAX_REPLY_BYTES: u64 = 512 * 1024;

/// Why a lookup has no answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    WifiOff,
    /// Wi-Fi is on but hasn't joined a network.
    Connecting,
    /// Automatic Wi-Fi didn't join a network in time.
    NoConnection,
    Fetch(FetchError),
    /// The server answered with its own error code.
    Refused(String),
    /// The answer isn't in the expected format.
    Unreadable,
    /// The article is gone.
    NoArticle,
    /// More than [`QUERY_LIMIT`] characters.
    QueryTooLong,
    /// More than [`translate::TEXT_LIMIT`] characters.
    TextTooLong,
    /// The language picked by hand is the one to translate into.
    SameLanguage,
    /// The service doesn't know this language.
    Language(String),
    /// The service rejected the configured API key (HTTP 403).
    Unauthorized,
    /// The API key's monthly character quota is used up (HTTP 456).
    QuotaExceeded,
    /// Nobody waits for the answer any more. Never delivered.
    Obsolete,
}

impl From<FetchError> for Error {
    fn from(e: FetchError) -> Self {
        Error::Fetch(e)
    }
}

impl Error {
    /// Whether the same request may work later.
    pub fn retryable(&self) -> bool {
        match self {
            Error::WifiOff | Error::Connecting | Error::NoConnection | Error::Refused(_) | Error::Unreadable => true,
            Error::Fetch(e) => !matches!(e, FetchError::TooLarge(_)),
            Error::Unauthorized | Error::QuotaExceeded => false,
            Error::NoArticle | Error::QueryTooLong | Error::TextTooLong => false,
            Error::SameLanguage | Error::Language(_) | Error::Obsolete => false,
        }
    }

    /// For the log: never an address, which holds what was looked up.
    fn kind(&self) -> String {
        match self {
            Error::Fetch(FetchError::Insecure(_)) => "not HTTPS".into(),
            Error::Fetch(FetchError::Other(_)) => "bad response".into(),
            Error::Fetch(e) => e.to_string(),
            other => format!("{other:?}"),
        }
    }
}

#[cfg(test)]
mod tests;
