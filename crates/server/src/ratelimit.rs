use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Fixed-window attempt counter. `check` takes the current time so tests can
/// inject instants instead of sleeping.
pub struct RateLimiter {
    max: u32,
    window: Duration,
    state: Mutex<HashMap<String, (u32, Instant)>>,
}

impl RateLimiter {
    pub fn new(max: u32, window: Duration) -> Self {
        RateLimiter {
            max,
            window,
            state: Mutex::new(HashMap::new()),
        }
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<String, (u32, Instant)>> {
        // Recover from a poisoned lock rather than failing request paths.
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Records one attempt for `key`; returns true while attempts inside the
    /// current fixed window are at or below `max`.
    pub fn check(&self, key: &str, now: Instant) -> bool {
        let mut map = self.lock();
        let entry = map.entry(key.to_string()).or_insert((0, now));
        if now.saturating_duration_since(entry.1) >= self.window {
            *entry = (1, now);
            true
        } else {
            entry.0 += 1;
            entry.0 <= self.max
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allows_up_to_max_then_denies_within_window() {
        let limiter = RateLimiter::new(3, Duration::from_secs(600));
        let now = Instant::now();
        assert!(limiter.check("john", now));
        assert!(limiter.check("john", now));
        assert!(limiter.check("john", now));
        assert!(!limiter.check("john", now));
        assert!(!limiter.check("john", now));
    }

    #[test]
    fn resets_after_the_window_elapses() {
        let limiter = RateLimiter::new(2, Duration::from_secs(600));
        let base = Instant::now();
        assert!(limiter.check("john", base));
        assert!(limiter.check("john", base));
        assert!(!limiter.check("john", base));
        let later = base.checked_add(Duration::from_secs(601)).unwrap();
        assert!(
            limiter.check("john", later),
            "fresh window allows attempt 1"
        );
        assert!(
            limiter.check("john", later),
            "fresh window allows attempt 2"
        );
        assert!(!limiter.check("john", later), "attempt 3 exceeds max of 2");
    }

    #[test]
    fn keys_are_independent() {
        let limiter = RateLimiter::new(1, Duration::from_secs(600));
        let now = Instant::now();
        assert!(limiter.check("alice", now));
        assert!(!limiter.check("alice", now));
        assert!(limiter.check("bob", now));
    }

    #[test]
    fn instants_before_the_recorded_one_do_not_reset_the_window() {
        let limiter = RateLimiter::new(1, Duration::from_secs(600));
        let later = Instant::now().checked_add(Duration::from_secs(60)).unwrap();
        assert!(limiter.check("john", later));
        // A clock reading earlier than the stored one must not look like a new window.
        assert!(!limiter.check("john", Instant::now()));
    }
}
