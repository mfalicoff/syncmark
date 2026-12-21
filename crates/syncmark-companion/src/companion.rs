//! Receiving a sync from a bookmark and turning it into queued BookOrbit updates.

use serde::{Deserialize, Serialize};
use syncmark_core::protocol::{self, DecodeError, Frame, Status};
use syncmark_core::{PageEvent, SLOTS};

use crate::book::Book;
use crate::bookorbit::{ProgressSync, ProgressUpdate, SyncError};
use crate::outbox::Outbox;
use crate::reading::ReadingPolicy;

/// A whole sync: the status frame and every pending event.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompletedSync {
    pub status: Status,
    pub events: Vec<PageEvent>,
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum ReceiveError {
    #[error("bad frame: {0:?}")]
    Decode(DecodeError),
    #[error("events arrived before the status frame")]
    EventsBeforeStatus,
    #[error("more events than the status frame announced")]
    TooManyEvents,
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum UpdateBookError {
    #[error("there is no book in this slot")]
    NoBook,
    #[error("that is a different book; assign it instead")]
    OtherDocument,
}

/// Collects frames (e.g. BLE notifications) until a sync is complete.
#[derive(Default)]
pub struct SyncReceiver {
    status: Option<Status>,
    events: Vec<PageEvent>,
}

impl SyncReceiver {
    /// Feed one frame. Returns the sync once all announced events have arrived. A new status
    /// frame starts over, discarding a sync that was cut off.
    pub fn receive(&mut self, frame: &[u8]) -> Result<Option<CompletedSync>, ReceiveError> {
        match protocol::decode(frame).map_err(ReceiveError::Decode)? {
            Frame::Status(status) => {
                self.status = Some(status);
                self.events.clear();
            }
            Frame::Events(events) => {
                let status = self.status.ok_or(ReceiveError::EventsBeforeStatus)?;
                if self.events.len() + events.len() > usize::from(status.pending) {
                    *self = Self::default();
                    return Err(ReceiveError::TooManyEvents);
                }
                self.events.extend(events.iter());
            }
        }
        match self.status {
            Some(status) if self.events.len() == usize::from(status.pending) => {
                self.status = None;
                Ok(Some(CompletedSync { status, events: std::mem::take(&mut self.events) }))
            }
            _ => Ok(None),
        }
    }
}

/// Reading time from a slot with no book assigned yet, kept until one is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct HeldEvent {
    slot: u8,
    page: u16,
    start_time: i64,
    duration_seconds: u32,
}

/// The companion's saved state. Persist it (it is `Serialize`) before acknowledging a sync.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Companion {
    books: [Option<Book>; SLOTS],
    pub policy: ReadingPolicy,
    pub outbox: Outbox,
    /// The page last queued as progress, per slot.
    last_pages: [Option<u16>; SLOTS],
    held: Vec<HeldEvent>,
}

/// What a sync produced.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Accepted {
    /// Send this back to the bookmark as `Input::Acked` once the companion state is saved.
    pub ack: u16,
    pub stats_queued: usize,
    /// Events from slots with no book; they are queued when a book is assigned.
    pub held: usize,
    pub progress_queued: Vec<u8>,
    /// Events the bookmark lost because its log was full.
    pub dropped_on_device: u16,
    /// Battery voltage the bookmark reported, if it measures one.
    pub battery_mv: Option<u16>,
    /// Resets since the last sync; when non-zero, earlier reading times are approximate.
    pub clock_resets: u8,
}

impl Companion {
    pub fn book(&self, slot: u8) -> Option<&Book> {
        self.books.get(usize::from(slot))?.as_ref()
    }

    /// Assign (or clear) the book in `slot`. Reading time held for the slot is queued against
    /// the new book.
    pub fn assign(&mut self, slot: u8, book: Option<Book>) {
        let slot_i = usize::from(slot);
        assert!(slot_i < SLOTS, "slot out of range");
        self.last_pages[slot_i] = None;
        self.books[slot_i] = book;
        let Some(book) = &self.books[slot_i] else { return };
        let (mine, rest) = self.held.drain(..).partition(|h| h.slot == slot);
        self.held = rest;
        for h in mine {
            let stat = crate::reading::PageStat {
                page: h.page,
                start_time: h.start_time,
                duration_seconds: h.duration_seconds,
                total_pages: book.total_pages.max(h.page),
            };
            self.outbox.queue_stat(&book.document, stat);
        }
    }

    /// Change the settings (page count, story mapping, checkpoints, ...) of the book already in
    /// `slot`. Unlike [`Companion::assign`], reading time held or queued for it and the page last
    /// sent are kept. When the reader's `current_page` is known, its position under the new
    /// mapping is queued as progress straight away, so BookOrbit's position is corrected without
    /// waiting for a page turn.
    pub fn update_book(&mut self, slot: u8, book: Book, current_page: Option<u16>) -> Result<(), UpdateBookError> {
        let slot_i = usize::from(slot);
        let existing = self.books.get_mut(slot_i).and_then(Option::as_mut).ok_or(UpdateBookError::NoBook)?;
        if existing.document != book.document {
            return Err(UpdateBookError::OtherDocument);
        }
        *existing = book;
        if let Some(page) = current_page {
            let book = self.books[slot_i].as_ref().expect("checked above");
            self.outbox.queue_progress(ProgressUpdate::for_page(book, page));
            self.last_pages[slot_i] = Some(page);
        }
        Ok(())
    }

    /// Queue a completed sync. `now_unix` is the phone's clock when the status frame arrived.
    ///
    /// Progress is queued only for slots that were read during this sync and whose page moved,
    /// so an idle slot never overwrites progress made in the ebook or audiobook.
    pub fn accept(&mut self, sync: &CompletedSync, now_unix: i64) -> Accepted {
        let boot_unix = now_unix - i64::from(sync.status.now_s);
        let mut accepted = Accepted {
            ack: sync.events.len() as u16,
            dropped_on_device: sync.status.dropped,
            battery_mv: (sync.status.battery_mv > 0).then_some(sync.status.battery_mv),
            clock_resets: sync.status.resets,
            ..Default::default()
        };
        let mut read = [false; SLOTS];

        for event in &sync.events {
            if let Some(read) = read.get_mut(usize::from(event.slot)) {
                *read = true;
            }
        }
        for session in self.policy.sessions(&sync.events, &sync.status.pages) {
            let slot = usize::from(session.slot);
            let total_pages = self.books[slot].as_ref().map_or(session.last_page, |b| b.total_pages);
            for stat in self.policy.stats(&session, boot_unix, total_pages) {
                match &self.books[slot] {
                    Some(book) => {
                        self.outbox.queue_stat(&book.document, stat);
                        accepted.stats_queued += 1;
                    }
                    None => {
                        self.held.push(HeldEvent {
                            slot: session.slot,
                            page: stat.page,
                            start_time: stat.start_time,
                            duration_seconds: stat.duration_seconds,
                        });
                        accepted.held += 1;
                    }
                }
            }
        }

        #[allow(clippy::needless_range_loop, reason = "indexes three per-slot arrays while mutating self")]
        for slot in 0..SLOTS {
            let page = sync.status.pages[slot];
            let Some(book) = &self.books[slot] else { continue };
            if !read[slot] || self.last_pages[slot] == Some(page) {
                continue;
            }
            self.outbox.queue_progress(ProgressUpdate::for_page(book, page));
            self.last_pages[slot] = Some(page);
            accepted.progress_queued.push(slot as u8);
        }
        accepted
    }

    /// The reader said which page they are on (typed it in, rather than turning pages): queue
    /// it as progress for the slot's book. No reading time is recorded for the jump. Returns
    /// whether progress was queued (not when the slot has no book or the page is unchanged).
    pub fn page_entered(&mut self, slot: u8, page: u16) -> bool {
        let slot_i = usize::from(slot);
        let Some(book) = self.books.get(slot_i).and_then(Option::as_ref) else { return false };
        if self.last_pages[slot_i] == Some(page) {
            return false;
        }
        self.outbox.queue_progress(ProgressUpdate::for_page(book, page));
        self.last_pages[slot_i] = Some(page);
        true
    }

    /// Queue `page` as progress for the slot's book even if it is the page last queued, e.g.
    /// when the reader asks to send it again. Returns whether the slot has a book.
    pub fn send_page(&mut self, slot: u8, page: u16) -> bool {
        let slot_i = usize::from(slot);
        let Some(book) = self.books.get(slot_i).and_then(Option::as_ref) else { return false };
        self.outbox.queue_progress(ProgressUpdate::for_page(book, page));
        self.last_pages[slot_i] = Some(page);
        true
    }

    /// The bookmark was moved to `page` because BookOrbit already has the book there (the
    /// ebook was ahead): remember it as sent, and drop progress still queued for the book, so
    /// nothing moves the ebook back. Returns whether the slot has a book.
    pub fn caught_up_with_remote(&mut self, slot: u8, page: u16) -> bool {
        let slot_i = usize::from(slot);
        let Some(book) = self.books.get(slot_i).and_then(Option::as_ref) else { return false };
        self.outbox.remove_progress(&book.document);
        self.last_pages[slot_i] = Some(page);
        true
    }

    /// Where BookOrbit says the slot's book is, as an approximate print page: from the xpointer
    /// KOReader or the web reader reported when the book has a layout (see [`Book::page_at_remote`]).
    pub fn remote_page<B: ProgressSync>(&self, slot: u8, backend: &mut B) -> Result<Option<u16>, SyncError> {
        let Some(book) = self.book(slot) else { return Ok(None) };
        Ok(backend.pull_progress(&book.document)?.map(|p| book.page_at_remote(p.percentage, p.progress.as_deref())))
    }
}

#[cfg(test)]
mod tests {
    use syncmark_core::protocol::{FrameWriter, MAX_FRAME};

    use super::*;
    use crate::bookorbit::MemoryBackend;

    const NOW: i64 = 1_800_000_000;

    fn book(n: u8) -> Book {
        Book::new(&format!("{n:032x}"), "Test", 200).unwrap()
    }

    fn ev(slot: u8, page: u16, start_s: u32, duration_s: u32) -> PageEvent {
        PageEvent { slot, page, start_s, duration_s }
    }

    fn sync(pages: [u16; SLOTS], now_s: u32, events: Vec<PageEvent>) -> CompletedSync {
        CompletedSync {
            status: Status { slot: 0, pages, now_s, pending: events.len() as u16, dropped: 0, resets: 0, battery_mv: 0 },
            events,
        }
    }

    #[test]
    fn receiver_reassembles_frames() {
        let events: Vec<PageEvent> = (0..30).map(|n| ev(0, n + 1, u32::from(n) * 60, 60)).collect();
        let status = Status { slot: 0, pages: [31, 1, 1, 1], now_s: 1800, pending: 30, dropped: 0, resets: 0, battery_mv: 0 };
        let mut buf = [0u8; MAX_FRAME];
        let mut rx = SyncReceiver::default();
        assert_eq!(rx.receive(status.encode(&mut buf)), Ok(None));
        let mut done = None;
        for chunk in events.chunks(protocol::EVENTS_PER_FRAME) {
            let mut w = FrameWriter::events(&mut buf);
            chunk.iter().for_each(|e| w.push(e));
            done = rx.receive(w.finish()).unwrap();
        }
        assert_eq!(done, Some(CompletedSync { status, events }));
    }

    #[test]
    fn receiver_rejects_events_without_status() {
        let mut buf = [0u8; MAX_FRAME];
        let mut w = FrameWriter::events(&mut buf);
        w.push(&ev(0, 1, 0, 10));
        assert_eq!(SyncReceiver::default().receive(w.finish()), Err(ReceiveError::EventsBeforeStatus));
    }

    #[test]
    fn accept_queues_stats_in_wall_time_and_progress_for_read_slots() {
        let mut c = Companion::default();
        c.assign(0, Some(book(1)));
        c.assign(1, Some(book(2)));
        let s = sync([51, 80, 1, 1], 1000, vec![ev(0, 50, 900, 100)]);
        let a = c.accept(&s, NOW);
        assert_eq!((a.ack, a.stats_queued, a.progress_queued.clone()), (1, 1, vec![0]));
        assert_eq!((a.battery_mv, a.clock_resets), (None, 0));

        let mut backend = MemoryBackend::default();
        c.outbox.flush(&mut backend);
        let stat = backend.uploads[0][0].events[0];
        assert_eq!((stat.page, stat.start_time, stat.total_pages), (50, NOW - 100, 200));
        assert_eq!(backend.pushes.len(), 1, "slot 1 was not read, so its progress is left alone");
        assert_eq!(backend.pushes[0].percentage, 51.0 / 200.0);

        // Reading again but ending on the same page queues no new progress.
        let a = c.accept(&sync([51, 80, 1, 1], 2000, vec![ev(0, 51, 1900, 30)]), NOW + 1000);
        assert!(a.progress_queued.is_empty());
    }

    #[test]
    fn unassigned_slot_time_is_held_until_a_book_is_assigned() {
        let mut c = Companion::default();
        let a = c.accept(&sync([5, 1, 1, 1], 100, vec![ev(0, 4, 0, 60)]), NOW);
        assert_eq!((a.ack, a.held, c.outbox.pending_stats()), (1, 1, 0));
        c.assign(0, Some(book(1)));
        assert_eq!(c.outbox.pending_stats(), 1);
    }

    #[test]
    fn entered_page_is_queued_as_progress_without_reading_time() {
        let mut c = Companion::default();
        assert!(!c.page_entered(0, 50), "no book in the slot");
        c.assign(0, Some(book(1)));
        assert!(c.page_entered(0, 50));
        assert!(!c.page_entered(0, 50), "unchanged page");
        assert!(c.page_entered(0, 60));
        let progress = c.outbox.pending_progress();
        assert_eq!(progress.len(), 1, "a newer page replaces the older one");
        assert_eq!((progress[0].page, progress[0].percentage), (60, 0.3));
        assert_eq!(c.outbox.pending_stats(), 0);
    }

    #[test]
    fn update_book_keeps_history_and_queues_the_corrected_position() {
        use crate::book::{Anchor, StoryMapping};

        let mut c = Companion::default();
        assert_eq!(c.update_book(0, book(1), Some(1)), Err(UpdateBookError::NoBook));
        // Reading time held before the book was assigned, then queued against it.
        c.accept(&sync([5, 1, 1, 1], 100, vec![ev(0, 4, 0, 60)]), NOW);
        c.assign(0, Some(book(1)));
        c.accept(&sync([60, 1, 1, 1], 1000, vec![ev(0, 59, 900, 100)]), NOW + 2000);
        // Reading time for slot 1, which has no book yet, stays held.
        c.accept(&sync([60, 9, 1, 1], 1100, vec![ev(1, 8, 1000, 50)]), NOW + 3000);
        assert_eq!(c.outbox.pending_stats(), 2);
        assert_eq!(c.outbox.pending_progress()[0].percentage, 60.0 / 200.0);

        let fixed = book(1)
            .with_story(StoryMapping { paper_first: 11, paper_last: 190, ebook_start: 0.1, ebook_end: 0.9 })
            .unwrap()
            .with_anchors(vec![Anchor { paper_page: 60, ebook: 0.5 }])
            .unwrap();
        assert_eq!(c.update_book(0, book(2), Some(60)), Err(UpdateBookError::OtherDocument));
        c.update_book(0, fixed.clone(), Some(60)).unwrap();
        assert_eq!(c.book(0), Some(&fixed));
        assert_eq!(c.outbox.pending_stats(), 2, "reading time kept");
        let progress = c.outbox.pending_progress();
        assert_eq!((progress.len(), progress[0].page, progress[0].percentage), (1, 60, 0.5), "the corrected position replaces the old");
        assert!(!c.page_entered(0, 60), "the page sent is remembered");

        // Slot 1's held reading time is still queued when a book arrives there.
        c.assign(1, Some(book(3)));
        assert_eq!(c.outbox.pending_stats(), 3);

        // Unknown page (a paired bookmark that never synced): nothing is queued.
        let mut c2 = Companion::default();
        c2.assign(0, Some(book(1)));
        c2.update_book(0, fixed, None).unwrap();
        assert!(c2.outbox.pending_progress().is_empty());
    }

    #[test]
    fn send_page_requeues_and_catching_up_drops_queued_progress() {
        let mut c = Companion::default();
        assert!(!c.send_page(0, 10) && !c.caught_up_with_remote(0, 10), "no book");
        c.assign(0, Some(book(1)));
        assert!(c.page_entered(0, 50));
        c.outbox.flush(&mut MemoryBackend::default());
        assert!(!c.page_entered(0, 50), "already sent");
        assert!(c.send_page(0, 50), "sent again when asked");
        assert_eq!(c.outbox.pending_progress()[0].page, 50);

        // The ebook is at page 80: the reader moves the bookmark there; nothing is queued.
        assert!(c.caught_up_with_remote(0, 80));
        assert!(c.outbox.pending_progress().is_empty());
        assert!(!c.page_entered(0, 80), "page 80 counts as sent");
        assert!(c.page_entered(0, 81));
    }

    #[test]
    fn remote_page_maps_percentage_back_to_print_page() {
        let mut c = Companion::default();
        c.assign(0, Some(book(1)));
        let mut backend = MemoryBackend::default();
        backend.push_progress(&ProgressUpdate { document: format!("{:032x}", 1), percentage: 0.5, page: 0, xpointer: None }).unwrap();
        assert_eq!(c.remote_page(0, &mut backend).unwrap(), Some(100));
        assert_eq!(c.remote_page(1, &mut backend).unwrap(), None);
    }
}
