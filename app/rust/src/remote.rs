//! Where BookOrbit has each book (the ebook or audiobook position), as the phone last saw it,
//! and how that compares with the paper page.
//!
//! Rules:
//! - **Our own position** is recognised (the kosync `device_id` is this install's, or the
//!   percentage is the one this phone last pushed) and turned back into the exact paper page it
//!   was pushed for, never re-derived from the percentage: a page we sent cannot come back as
//!   "ebook ahead by 1" through mapping or the server's rounding.
//! - **The ebook is ahead** when another device (KOReader, BookOrbit's reader, an audiobook
//!   player) left it at least [`AHEAD_MIN_PAGES`] paper pages past the bookmark. One page either
//!   way counts as the same place: another reader that opens a synced position and saves it
//!   again lands on a neighbouring page.
//! - **Furthest wins**: a queued paper page is not pushed when the ebook is already ahead of it
//!   (see [`Position::holds_back`]); moving the ebook backwards takes the reader's action (going
//!   on reading past it, or "Send page").

use serde::{Deserialize, Serialize};
use syncmark_companion::{Book, RemoteProgress, SyncError};

use crate::api::syncmark::SyncProblem;

/// How many paper pages past the bookmark the ebook must be to count as ahead.
pub const AHEAD_MIN_PAGES: u16 = 2;

/// Percentages this close are the same position (a server may keep fewer digits than sent).
const SAME_POSITION: f64 = 1e-5;

/// Downloads a book's EPUB from BookOrbit (its catalog `download_url`), to build the text layout
/// of books set up before pages were mapped by text.
pub(crate) trait EbookFiles {
    /// The first `len` bytes of the file, to tell an EPUB from a PDF or audiobook cheaply.
    fn ebook_head(&mut self, download_url: &str, len: usize) -> Result<Vec<u8>, SyncError>;
    fn download_ebook(&mut self, download_url: &str) -> Result<Vec<u8>, SyncError>;
}

impl EbookFiles for syncmark_companion::bookorbit::BookOrbitClient {
    fn ebook_head(&mut self, download_url: &str, len: usize) -> Result<Vec<u8>, SyncError> {
        self.download_head(download_url, len)
    }

    fn download_ebook(&mut self, download_url: &str) -> Result<Vec<u8>, SyncError> {
        self.download(download_url)
    }
}

/// How many bytes [`looks_like_epub`] needs.
pub(crate) const EPUB_HEAD: usize = 64;

/// Whether a file starting with `head` can be an EPUB: a ZIP, and when its first entry is
/// `mimetype` (as the EPUB container requires) that says `application/epub+zip`. PDFs and
/// audio files fail on the first four bytes.
pub(crate) fn looks_like_epub(head: &[u8]) -> bool {
    if !head.starts_with(b"PK\x03\x04") {
        return false;
    }
    let Some(name) = head.get(30..38) else { return true };
    name != b"mimetype" || head.get(38..58).is_none_or(|m| m == b"application/epub+zip")
}

/// One check of a book's position in BookOrbit.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Remote {
    /// `None`: BookOrbit has no position for the book yet.
    pub position: Option<Position>,
    /// When the phone last confirmed it with BookOrbit (a pull, or a push it accepted); the
    /// phone's Unix seconds.
    pub checked_at: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Position {
    pub percentage: f64,
    /// This phone put it there.
    #[serde(default)]
    pub own: bool,
    /// The paper page this exact percentage was pushed for, when it is the one this phone sent.
    #[serde(default)]
    pub exact_page: Option<u16>,
    /// The device that saved it, when it was another one (e.g. "KOReader").
    #[serde(default)]
    pub device: Option<String>,
    /// When BookOrbit got it (Unix seconds), if it says.
    #[serde(default)]
    pub updated_at: Option<i64>,
    /// Where in the text, as KOReader and BookOrbit's web reader report it (an xpointer such
    /// as `/body/DocFragment[12]/body/p[4]/text().0`): finer than the percentage, which each
    /// reader counts its own way.
    #[serde(default)]
    pub progress: Option<String>,
}

/// How the paper page and the ebook compare.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Compared {
    InSync,
    /// The paper page should go to BookOrbit (it moved since, or the ebook is behind).
    PaperAhead,
    EbookAhead,
}

impl Position {
    /// What this phone just pushed for paper page `page`.
    pub fn pushed(percentage: f64, page: u16, now: i64) -> Self {
        Self { percentage, own: true, exact_page: Some(page), device: None, updated_at: Some(now), progress: None }
    }

    /// What BookOrbit answered, recognising our own position. `previous` is the position known
    /// before the pull (e.g. the one this phone pushed).
    pub fn pulled(progress: &RemoteProgress, our_device_id: &str, previous: Option<&Position>) -> Self {
        let same_as_ours =
            previous.filter(|p| p.own && (p.percentage - progress.percentage).abs() < SAME_POSITION).and_then(|p| p.exact_page);
        let own = match progress.device_id.as_deref() {
            Some(id) => id == our_device_id,
            None => same_as_ours.is_some(),
        };
        Self {
            percentage: progress.percentage,
            own,
            // The same place as our last push, even when another reader saved it again.
            exact_page: same_as_ours,
            device: if own { None } else { progress.device.clone().filter(|d| !d.trim().is_empty()) },
            updated_at: progress.timestamp,
            progress: progress.progress.clone().filter(|p| !p.trim().is_empty()),
        }
    }

    /// The position as a paper page of `book`.
    pub fn page(&self, book: &Book) -> u16 {
        self.exact_page.unwrap_or_else(|| book.page_at_remote(self.percentage, self.progress.as_deref()))
    }

    pub fn compare(&self, book: &Book, paper_page: u16) -> Compared {
        compare(paper_page, self.page(book), self.own)
    }

    /// Pushing paper page `queued` would move the ebook backwards: another device's position is
    /// at or past the start of that page (on it, e.g. after jumping the bookmark to where the
    /// ebook is, or further on). Only a page that starts past the ebook's position is pushed.
    /// Our own position never holds a page back.
    pub fn holds_back(&self, book: &Book, queued: u16) -> bool {
        !self.own && self.page(book) >= queued
    }
}

fn compare(paper: u16, ebook: u16, own: bool) -> Compared {
    if paper == ebook {
        Compared::InSync
    } else if own {
        // Our own push, and the bookmark moved since (either way): the paper page goes out next.
        Compared::PaperAhead
    } else if ebook >= paper.saturating_add(AHEAD_MIN_PAGES) {
        Compared::EbookAhead
    } else if paper >= ebook.saturating_add(AHEAD_MIN_PAGES) {
        Compared::PaperAhead
    } else {
        Compared::InSync
    }
}

/// Whether BookOrbit answered the last time it was asked.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Contact {
    #[serde(default)]
    pub ok_at: Option<i64>,
    #[serde(default)]
    pub problem: Option<SyncProblem>,
}

impl Contact {
    pub fn record(&mut self, result: Result<(), &SyncError>, now: i64) {
        match result {
            Ok(()) => *self = Contact { ok_at: Some(now), problem: None },
            Err(e) => self.problem = Some(SyncProblem { message: e.to_string(), retryable: e.is_retryable(), at: now }),
        }
    }
}

/// A table-of-contents entry kept to name the chapter the ebook is in.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Chapter {
    pub title: String,
    pub depth: u8,
    pub start: f64,
}

/// The chapter at `percentage`: the entry that starts last at or before it (the deeper one when
/// several start at the same place).
pub fn chapter_at(chapters: &[Chapter], percentage: f64) -> Option<&str> {
    chapters
        .iter()
        .filter(|c| c.start <= percentage + 1e-9 && !c.title.trim().is_empty())
        .max_by(|a, b| a.start.total_cmp(&b.start).then(a.depth.cmp(&b.depth)))
        .map(|c| c.title.trim())
}

#[cfg(test)]
mod tests {
    use syncmark_companion::{Anchor, StoryMapping};

    use super::*;

    const DOC: &str = "0123456789abcdef0123456789abcdef";

    fn progress(percentage: f64, device_id: Option<&str>) -> RemoteProgress {
        RemoteProgress {
            document: DOC.into(),
            percentage,
            progress: None,
            device: device_id.map(|_| "KOReader".into()),
            device_id: device_id.map(Into::into),
            timestamp: Some(1_800_000_000),
        }
    }

    fn mapped_book() -> Book {
        Book::new(DOC, "Dune", 412)
            .unwrap()
            .with_story(StoryMapping { paper_first: 13, paper_last: 398, ebook_start: 0.0371, ebook_end: 0.9512 })
            .unwrap()
            .with_anchors(vec![Anchor { paper_page: 187, ebook: 0.4433 }])
            .unwrap()
    }

    #[test]
    fn our_own_push_comes_back_as_the_same_page_whatever_the_rounding() {
        let book = mapped_book();
        for page in [1, 13, 14, 100, 186, 187, 188, 300, 398, 399, 412] {
            let pushed = Position::pushed(book.percentage(page), page, 0);
            // The server keeps fewer digits (or a float32): a hair less than what was sent.
            for stored in [book.percentage(page), (book.percentage(page) * 1e6).floor() / 1e6, f64::from(book.percentage(page) as f32)] {
                for id in [Some("syncmark-me"), None] {
                    let back = Position::pulled(&progress(stored, id), "syncmark-me", Some(&pushed));
                    assert!(back.own, "page {page}");
                    assert_eq!(back.page(&book), page, "page {page} stored as {stored}");
                    assert_eq!(back.compare(&book, page), Compared::InSync);
                    assert!(!back.holds_back(&book, page));
                }
            }
        }
    }

    #[test]
    fn another_device_further_on_is_ebook_ahead_and_holds_back_older_pages() {
        let book = Book::new(DOC, "Dune", 400).unwrap();
        let mine = Position::pushed(book.percentage(100), 100, 0);
        let theirs = Position::pulled(&progress(143.0 / 400.0, Some("kobo-1")), "syncmark-me", Some(&mine));
        assert!(!theirs.own);
        assert_eq!((theirs.page(&book), theirs.device.as_deref(), theirs.updated_at), (143, Some("KOReader"), Some(1_800_000_000)));
        assert_eq!(theirs.compare(&book, 131), Compared::EbookAhead);
        assert!(theirs.holds_back(&book, 131), "paper page 131 must not pull the ebook back from 143");
        assert_eq!(theirs.compare(&book, 142), Compared::InSync, "one page apart is the same place");
        assert_eq!(theirs.compare(&book, 144), Compared::InSync);
        assert_eq!(theirs.compare(&book, 145), Compared::PaperAhead, "read on past it on paper");
        assert!(!theirs.holds_back(&book, 145));
        // On its page (the bookmark jumped to where the ebook is) or a page short of it: pushing
        // would move the ebook back to the start of the page.
        assert!(theirs.holds_back(&book, 143) && theirs.holds_back(&book, 142));
        assert!(!theirs.holds_back(&book, 144), "page 144 starts past the ebook's position");
    }

    #[test]
    fn our_device_id_with_a_position_we_did_not_record_is_still_ours() {
        let book = Book::new(DOC, "Dune", 400).unwrap();
        let back = Position::pulled(&progress(0.5, Some("syncmark-me")), "syncmark-me", None);
        assert!(back.own && back.exact_page.is_none());
        assert_eq!(back.page(&book), 200);
        // The bookmark went back a few pages since: the paper page goes out, nothing is "ahead".
        assert_eq!(back.compare(&book, 195), Compared::PaperAhead);
        assert!(!back.holds_back(&book, 195));
    }

    #[test]
    fn another_reader_saving_our_position_again_keeps_the_exact_page() {
        let book = mapped_book();
        let mine = Position::pushed(book.percentage(250), 250, 0);
        let resaved = Position::pulled(&progress(book.percentage(250), Some("kobo-1")), "syncmark-me", Some(&mine));
        assert!(!resaved.own);
        assert_eq!((resaved.page(&book), resaved.compare(&book, 250)), (250, Compared::InSync));
    }

    #[test]
    fn names_the_chapter() {
        let chapters = vec![
            Chapter { title: "Cover".into(), depth: 0, start: 0.0 },
            Chapter { title: "Part One".into(), depth: 0, start: 0.1 },
            Chapter { title: "Chapter 1".into(), depth: 1, start: 0.1 },
            Chapter { title: "Chapter 2".into(), depth: 1, start: 0.3 },
        ];
        assert_eq!(chapter_at(&chapters, 0.05), Some("Cover"));
        assert_eq!(chapter_at(&chapters, 0.1), Some("Chapter 1"));
        assert_eq!(chapter_at(&chapters, 0.45), Some("Chapter 2"));
        assert_eq!(chapter_at(&[], 0.5), None);
    }
}
