//! The software-only product: an on-screen bookmark running the same state machine as the
//! hardware, with the phone's clock. Every press is synced into the companion straight away
//! (locally, no network), so nothing is lost if the OS kills the app.

use serde::{Deserialize, Serialize};
use syncmark_core::{Bookmark, Display, Input, SLOTS, Screen, Transmitter};

use crate::companion::{Accepted, Companion, ReceiveError, SyncReceiver};

/// Only a handful of events are ever pending, since each press syncs immediately.
const LOG: usize = 16;

pub struct VirtualBookmark {
    bookmark: Bookmark<LOG>,
    /// Unix time the bookmark clock counts from.
    epoch_unix: i64,
}

/// What to save between app launches.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VirtualBookmarkState {
    pub epoch_unix: i64,
    pub pages: [u16; SLOTS],
    pub slot: u8,
    pub page_since_s: u32,
}

struct NoDisplay;
impl Display for NoDisplay {
    fn show(&mut self, _: &Screen) {}
}

#[derive(Default)]
struct Loopback(Vec<Vec<u8>>);
impl Transmitter for Loopback {
    type Error = core::convert::Infallible;
    fn send(&mut self, frame: &[u8]) -> Result<(), Self::Error> {
        self.0.push(frame.to_vec());
        Ok(())
    }
}

impl VirtualBookmark {
    pub fn new(now_unix: i64) -> Self {
        Self { bookmark: Bookmark::new(0), epoch_unix: now_unix }
    }

    pub fn restore(state: VirtualBookmarkState) -> Self {
        Self { bookmark: Bookmark::restore(state.pages, state.slot, state.page_since_s), epoch_unix: state.epoch_unix }
    }

    pub fn state(&self) -> VirtualBookmarkState {
        VirtualBookmarkState {
            epoch_unix: self.epoch_unix,
            pages: self.bookmark.pages(),
            slot: self.bookmark.slot(),
            page_since_s: self.bookmark.page_since_s(),
        }
    }

    pub fn screen(&self) -> Screen {
        self.bookmark.screen()
    }

    /// Start timing the current page from `now_unix`, e.g. when the reader opens the app to
    /// start reading, so the time since the last press is not counted.
    pub fn resume(&mut self, now_unix: i64) {
        let s = self.state();
        self.bookmark = Bookmark::restore(s.pages, s.slot, self.clock(now_unix));
    }

    /// Apply a button press (`Up`, `Down` or `NextSlot`) and hand the result to `companion`.
    pub fn press(&mut self, input: Input, now_unix: i64, companion: &mut Companion) -> Result<Accepted, ReceiveError> {
        let now_s = self.clock(now_unix);
        let mut link = Loopback::default();
        self.bookmark.handle(input, now_s, &mut NoDisplay, &mut link);
        self.bookmark.handle(Input::Sync, now_s, &mut NoDisplay, &mut link);

        let mut receiver = SyncReceiver::default();
        let mut completed = None;
        for frame in &link.0 {
            completed = receiver.receive(frame)?;
        }
        let completed = completed.expect("a loopback sync always completes");
        let accepted = companion.accept(&completed, now_unix);
        self.bookmark.handle(Input::Acked { count: accepted.ack }, now_s, &mut NoDisplay, &mut link);
        Ok(accepted)
    }

    fn clock(&self, now_unix: i64) -> u32 {
        (now_unix - self.epoch_unix).clamp(0, i64::from(u32::MAX)) as u32
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::book::Book;
    use crate::bookorbit::MemoryBackend;

    const T0: i64 = 1_800_000_000;

    #[test]
    fn reading_session_reaches_bookorbit() {
        let mut companion = Companion::default();
        companion.assign(0, Some(Book::new(&format!("{:032x}", 7), "Dune", 400).unwrap()));
        let mut vb = VirtualBookmark::new(T0);

        // Read pages 1-10 at 90 s each, flick past 11 by accident, then go back.
        let mut t = T0;
        for _ in 0..10 {
            t += 90;
            vb.press(Input::Up, t, &mut companion).unwrap();
        }
        t += 1;
        vb.press(Input::Up, t, &mut companion).unwrap();
        t += 1;
        vb.press(Input::Down, t, &mut companion).unwrap();
        assert_eq!(vb.screen().page, 11);
        assert_eq!(vb.screen().pending, 0, "every press is handed to the companion");

        let mut backend = MemoryBackend::default();
        let report = companion.outbox.flush(&mut backend);
        assert!(report.error.is_none());
        let events: Vec<_> = backend.uploads.iter().flatten().flat_map(|b| b.events.clone()).collect();
        assert_eq!(events.len(), 10, "the two 1 s flicks are not reading");
        assert!(events.iter().all(|e| e.duration_seconds == 90));
        assert_eq!(events[0].start_time, T0);
        assert_eq!(backend.pushes.last().unwrap().page, 11);
    }

    #[test]
    fn survives_restart_and_resume_skips_time_away() {
        let mut companion = Companion::default();
        companion.assign(0, Some(Book::new(&format!("{:032x}", 7), "Dune", 400).unwrap()));
        let mut vb = VirtualBookmark::new(T0);
        vb.press(Input::Up, T0 + 60, &mut companion).unwrap();
        let saved = serde_json::to_string(&vb.state()).unwrap();

        let mut vb = VirtualBookmark::restore(serde_json::from_str(&saved).unwrap());
        assert_eq!(vb.screen().page, 2);
        vb.resume(T0 + 86_400);
        vb.press(Input::Up, T0 + 86_400 + 45, &mut companion).unwrap();

        let mut backend = MemoryBackend::default();
        companion.outbox.flush(&mut backend);
        let durations: Vec<u32> = backend.uploads.iter().flatten().flat_map(|b| b.events.iter().map(|e| e.duration_seconds)).collect();
        assert_eq!(durations, [60, 45]);
    }
}
