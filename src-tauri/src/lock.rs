//! Taking a lock that a panic may have left poisoned.
use std::sync::{Mutex, MutexGuard, PoisonError};

pub trait Locked<T> {
    /// Takes the lock, poisoned or not. A panic is caught and logged, and the app goes on: with `lock().unwrap()` every
    /// later use of the same lock would panic too.
    ///
    /// Going on is sound for what this app locks. Values are replaced whole or changed one field or entry at a time, so a
    /// panic leaves them usable, at worst out of date. The database has no transactions of several statements: each
    /// statement is committed or undone by SQLite itself, also while a panic unwinds.
    fn locked(&self) -> MutexGuard<'_, T>;
}

impl<T> Locked<T> for Mutex<T> {
    fn locked(&self) -> MutexGuard<'_, T> {
        self.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lock_that_was_held_during_a_panic_can_still_be_used() {
        let kept = Mutex::new(1);
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _held = kept.locked();
            panic!("a test panic");
        }));
        assert!(panicked.is_err() && kept.is_poisoned());
        *kept.locked() += 1;
        assert_eq!(*kept.locked(), 2);
    }
}
