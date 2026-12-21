//! Everything waiting to go to BookOrbit. Serializable, so the app can persist it and sync later.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::bookorbit::{
    BookStats, MAX_BOOKS_PER_UPLOAD, MAX_STAT_EVENTS_PER_UPLOAD, ProgressSync, ProgressUpdate, ReadingStatsSync, SyncError,
};
use crate::reading::PageStat;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Outbox {
    /// At most one per document; a newer update replaces the older one.
    progress: Vec<ProgressUpdate>,
    stats: BTreeMap<String, Vec<PageStat>>,
}

#[derive(Debug, Default)]
pub struct FlushReport {
    pub stats_sent: usize,
    pub progress_sent: usize,
    /// Documents BookOrbit did not recognise. Their reading time stays queued: link the hash
    /// to the right book in BookOrbit (Settings > KOReader > unmatched books) and sync again.
    pub unmatched: Vec<String>,
    /// Why the flush stopped early, if it did. Everything not sent stays queued.
    pub error: Option<SyncError>,
}

impl Outbox {
    pub fn queue_progress(&mut self, update: ProgressUpdate) {
        self.progress.retain(|p| p.document != update.document);
        self.progress.push(update);
    }

    pub fn queue_stat(&mut self, document: &str, stat: PageStat) {
        self.stats.entry(document.to_owned()).or_default().push(stat);
    }

    /// Take the progress queued for `document` back out, e.g. because the ebook is already
    /// further along and pushing it would move the ebook backwards.
    pub fn remove_progress(&mut self, document: &str) -> Option<ProgressUpdate> {
        let i = self.progress.iter().position(|p| p.document == document)?;
        Some(self.progress.remove(i))
    }

    pub fn pending_progress(&self) -> &[ProgressUpdate] {
        &self.progress
    }

    pub fn pending_stats(&self) -> usize {
        self.stats.values().map(Vec::len).sum()
    }

    /// Reading time, in seconds, in the page stats still to send.
    pub fn pending_seconds(&self) -> u64 {
        self.stats.values().flatten().map(|s| u64::from(s.duration_seconds)).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.progress.is_empty() && self.stats.is_empty()
    }

    /// Put back what an earlier [`std::mem::take`]n outbox failed to send, ahead of anything
    /// queued since. Progress queued since wins over the older unsent progress.
    pub fn merge_unsent(&mut self, unsent: Outbox) {
        for (document, mut events) in unsent.stats {
            events.extend(self.stats.remove(&document).unwrap_or_default());
            self.stats.insert(document, events);
        }
        let mut progress = unsent.progress;
        progress.retain(|old| !self.progress.iter().any(|new| new.document == old.document));
        progress.append(&mut self.progress);
        self.progress = progress;
    }

    /// Send reading time, then progress. Stops at the first error.
    pub fn flush<B: ProgressSync + ReadingStatsSync>(&mut self, backend: &mut B) -> FlushReport {
        let mut report = FlushReport::default();
        if let Err(error) = self.flush_stats(backend, &mut report) {
            report.error = Some(error);
            return report;
        }
        while let Some(update) = self.progress.first() {
            if let Err(error) = backend.push_progress(update) {
                report.error = Some(error);
                break;
            }
            self.progress.remove(0);
            report.progress_sent += 1;
        }
        report
    }

    fn flush_stats<B: ReadingStatsSync>(&mut self, backend: &mut B, report: &mut FlushReport) -> Result<(), SyncError> {
        let mut sent: BTreeMap<String, usize> = BTreeMap::new();
        let mut skip: BTreeSet<String> = BTreeSet::new();
        let result = loop {
            let batch = self.next_batch(&sent, &skip);
            if batch.is_empty() {
                break Ok(());
            }
            match backend.upload_page_stats(&batch) {
                Ok(result) => {
                    for book in batch {
                        if result.unmatched.iter().any(|h| h.eq_ignore_ascii_case(&book.hash)) {
                            report.unmatched.push(book.hash.clone());
                            skip.insert(book.hash);
                        } else {
                            report.stats_sent += book.events.len();
                            *sent.entry(book.hash).or_default() += book.events.len();
                        }
                    }
                }
                Err(error) => break Err(error),
            }
        };
        for (document, count) in sent {
            let events = self.stats.get_mut(&document).expect("sent from this map");
            events.drain(..count);
            if events.is_empty() {
                self.stats.remove(&document);
            }
        }
        result
    }

    fn next_batch(&self, sent: &BTreeMap<String, usize>, skip: &BTreeSet<String>) -> Vec<BookStats> {
        let mut batch = Vec::new();
        let mut room = MAX_STAT_EVENTS_PER_UPLOAD;
        for (document, events) in &self.stats {
            if room == 0 || batch.len() == MAX_BOOKS_PER_UPLOAD {
                break;
            }
            if skip.contains(document) {
                continue;
            }
            let remaining = &events[sent.get(document).copied().unwrap_or(0)..];
            if remaining.is_empty() {
                continue;
            }
            let take = remaining.len().min(room);
            room -= take;
            batch.push(BookStats { hash: document.clone(), events: remaining[..take].to_vec() });
        }
        batch
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bookorbit::MemoryBackend;

    fn stat(page: u16) -> PageStat {
        PageStat { page, start_time: 1_800_000_000 + i64::from(page) * 60, duration_seconds: 60, total_pages: 9999 }
    }

    fn doc(n: u8) -> String {
        format!("{n:032x}")
    }

    #[test]
    fn pending_seconds_adds_up_queued_reading_time() {
        let mut outbox = Outbox::default();
        assert_eq!(outbox.pending_seconds(), 0);
        outbox.queue_stat(&doc(1), stat(1));
        outbox.queue_stat(&doc(1), stat(2));
        outbox.queue_stat(&doc(2), PageStat { duration_seconds: 15, ..stat(1) });
        assert_eq!(outbox.pending_seconds(), 135);
    }

    #[test]
    fn newer_progress_replaces_older_for_same_document() {
        let mut outbox = Outbox::default();
        outbox.queue_progress(ProgressUpdate { document: doc(1), percentage: 0.1, page: 10, xpointer: None });
        outbox.queue_progress(ProgressUpdate { document: doc(2), percentage: 0.5, page: 50, xpointer: None });
        outbox.queue_progress(ProgressUpdate { document: doc(1), percentage: 0.2, page: 20, xpointer: None });
        let pages: Vec<u16> = outbox.pending_progress().iter().map(|p| p.page).collect();
        assert_eq!(pages, [50, 20]);
        assert_eq!(outbox.remove_progress(&doc(1)).map(|p| p.page), Some(20));
        assert_eq!(outbox.remove_progress(&doc(1)), None);
        assert_eq!(outbox.pending_progress().len(), 1);
    }

    #[test]
    fn splits_large_uploads_within_server_limits() {
        let mut outbox = Outbox::default();
        for page in 1..=1200 {
            outbox.queue_stat(&doc(1), stat(page));
        }
        for n in 2..=60 {
            outbox.queue_stat(&doc(n), stat(1));
        }
        let mut backend = MemoryBackend::default();
        let report = outbox.flush(&mut backend);
        assert!(report.error.is_none());
        assert_eq!(report.stats_sent, 1200 + 59);
        assert!(outbox.is_empty());
        for upload in &backend.uploads {
            assert!(upload.len() <= MAX_BOOKS_PER_UPLOAD);
            assert!(upload.iter().map(|b| b.events.len()).sum::<usize>() <= MAX_STAT_EVENTS_PER_UPLOAD);
        }
        let pages: Vec<u16> =
            backend.uploads.iter().flatten().filter(|b| b.hash == doc(1)).flat_map(|b| b.events.iter().map(|e| e.page)).collect();
        assert_eq!(pages, (1..=1200).collect::<Vec<_>>(), "in order, nothing lost or repeated");
    }

    #[test]
    fn failure_keeps_everything_unsent() {
        let mut outbox = Outbox::default();
        outbox.queue_stat(&doc(1), stat(1));
        outbox.queue_progress(ProgressUpdate { document: doc(1), percentage: 0.1, page: 1, xpointer: None });
        let mut backend = MemoryBackend { fail_next: 1, ..Default::default() };
        let report = outbox.flush(&mut backend);
        assert!(report.error.unwrap().is_retryable());
        assert_eq!((outbox.pending_stats(), outbox.pending_progress().len()), (1, 1));

        let report = outbox.flush(&mut backend);
        assert!(report.error.is_none());
        assert_eq!((report.stats_sent, report.progress_sent), (1, 1));
        assert!(outbox.is_empty());
    }

    #[test]
    fn unmatched_books_stay_queued_without_blocking_others() {
        let mut outbox = Outbox::default();
        outbox.queue_stat(&doc(1), stat(1));
        outbox.queue_stat(&doc(2), stat(1));
        let mut backend = MemoryBackend { unknown_books: vec![doc(1)], ..Default::default() };
        let report = outbox.flush(&mut backend);
        assert_eq!(report.unmatched, [doc(1)]);
        assert_eq!(report.stats_sent, 1);
        assert_eq!(outbox.pending_stats(), 1);
        assert_eq!(backend.uploads.len(), 1, "unmatched book is not retried within one flush");
    }

    #[test]
    fn merge_unsent_keeps_order_and_newer_progress() {
        let mut live = Outbox::default();
        let mut in_flight = Outbox::default();
        in_flight.queue_stat(&doc(1), stat(1));
        in_flight.queue_progress(ProgressUpdate { document: doc(1), percentage: 0.1, page: 1, xpointer: None });
        in_flight.queue_progress(ProgressUpdate { document: doc(2), percentage: 0.1, page: 1, xpointer: None });
        live.queue_stat(&doc(1), stat(2));
        live.queue_progress(ProgressUpdate { document: doc(1), percentage: 0.2, page: 2, xpointer: None });

        live.merge_unsent(in_flight);
        let mut backend = MemoryBackend::default();
        live.flush(&mut backend);
        let pages: Vec<u16> = backend.uploads[0][0].events.iter().map(|e| e.page).collect();
        assert_eq!(pages, [1, 2]);
        let pushed: Vec<(String, u16)> = backend.pushes.iter().map(|p| (p.document.clone(), p.page)).collect();
        assert_eq!(pushed, [(doc(2), 1), (doc(1), 2)]);
    }

    #[test]
    fn round_trips_through_json() {
        let mut outbox = Outbox::default();
        outbox.queue_stat(&doc(1), stat(3));
        outbox.queue_progress(ProgressUpdate { document: doc(1), percentage: 0.1, page: 3, xpointer: None });
        let json = serde_json::to_string(&outbox).unwrap();
        assert_eq!(serde_json::from_str::<Outbox>(&json).unwrap(), outbox);
    }
}
