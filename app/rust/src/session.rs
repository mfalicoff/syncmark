//! The reading session behind the lock-screen controller (iOS Live Activity, Android live
//! notification).
//!
//! Rule: a session exists only for the on-screen ("phone as bookmark") bookmark. It starts on
//! the first page press (+, −, or typing a page) when none is running, or when the reader taps
//! "Start reading" in the app. Every page press keeps it alive. It ends when the reader ends it,
//! or once nothing has been pressed for longer than the reading policy's maximum gap (10 min):
//! past that gap the time is not counted as reading anyway, so the timer would only mislead.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadingSession {
    /// Unix seconds the session started.
    pub started_at: i64,
    /// Unix seconds of the last page press (or of the start).
    pub last_activity: i64,
}

impl ReadingSession {
    pub fn start(now: i64) -> Self {
        Self { started_at: now, last_activity: now }
    }

    /// When the session ends by itself if nothing is pressed.
    pub fn ends_at(&self, idle_limit_s: u32) -> i64 {
        self.last_activity + i64::from(idle_limit_s)
    }

    /// Still running at `now`: idle for at most `idle_limit_s`.
    pub fn is_active(&self, now: i64, idle_limit_s: u32) -> bool {
        now <= self.ends_at(idle_limit_s)
    }

    /// A page press at `now`: keeps a running session alive, or starts a new one when there is
    /// none or it has lapsed. Presses that arrive late (an older timestamp) never move the
    /// session backwards.
    pub fn touch(session: Option<Self>, now: i64, idle_limit_s: u32) -> Self {
        match session {
            Some(s) if s.is_active(now, idle_limit_s) => Self { last_activity: s.last_activity.max(now), ..s },
            _ => Self::start(now),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T0: i64 = 1_800_000_000;
    const LIMIT: u32 = 600;

    #[test]
    fn presses_keep_it_alive_and_a_long_gap_starts_a_new_one() {
        let s = ReadingSession::touch(None, T0, LIMIT);
        assert_eq!(s, ReadingSession { started_at: T0, last_activity: T0 });

        let s = ReadingSession::touch(Some(s), T0 + 600, LIMIT);
        assert_eq!(s, ReadingSession { started_at: T0, last_activity: T0 + 600 }, "exactly the limit still counts");
        assert!(s.is_active(T0 + 1200, LIMIT));
        assert!(!s.is_active(T0 + 1201, LIMIT));
        assert_eq!(s.ends_at(LIMIT), T0 + 1200);

        let s = ReadingSession::touch(Some(s), T0 + 1201, LIMIT);
        assert_eq!(s, ReadingSession { started_at: T0 + 1201, last_activity: T0 + 1201 }, "idle too long: new session");
    }

    #[test]
    fn a_late_press_does_not_rewind() {
        let s = ReadingSession { started_at: T0, last_activity: T0 + 100 };
        assert_eq!(ReadingSession::touch(Some(s), T0 + 50, LIMIT), s);
    }
}
