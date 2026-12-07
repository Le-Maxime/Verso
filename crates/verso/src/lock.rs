//! Locking that ignores poisoning.
//!
//! A panic while a lock is held leaves its data in whatever state it was in;
//! the app keeps going with it (release builds abort on panic anyway), so a
//! poisoned lock is not an error.

use std::sync::{Mutex, MutexGuard};

pub trait MutexExt<T> {
    /// `lock()`, taking the guard even if another thread panicked holding it.
    fn lock_unpoisoned(&self) -> MutexGuard<'_, T>;
}

impl<T> MutexExt<T> for Mutex<T> {
    fn lock_unpoisoned(&self) -> MutexGuard<'_, T> {
        self.lock().unwrap_or_else(|e| e.into_inner())
    }
}
