//! A paper book bound to a bookmark slot, and the print-page <-> percentage mapping.
//!
//! Editions differ: a paper copy may have a foreword, notes or an appendix the ebook lacks, or
//! the other way round. With a [`StoryMapping`] the paper's story pages (chapter 1 to the last
//! chapter) are mapped onto the ebook's story section, and front and back matter onto their
//! counterparts, so the end of the story in paper is the end of the story in the ebook.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Book {
    /// The kosync document id BookOrbit knows the file by (KOReader's partial MD5, lowercase hex).
    pub document: String,
    pub title: String,
    /// Pages in the printed edition.
    pub total_pages: u16,
    /// Added to the print page before mapping when there is no story mapping (a fixed shift).
    #[serde(default)]
    pub page_offset: i16,
    /// Where the story sits in each edition; takes precedence over `page_offset`.
    #[serde(default)]
    pub story: Option<StoryMapping>,
}

/// The story's extent in the paper edition (pages) and in the ebook (fractions 0..1).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct StoryMapping {
    /// Paper page where the first chapter starts.
    pub paper_first: u16,
    /// Last paper page of the last chapter.
    pub paper_last: u16,
    /// Where the first chapter starts in the ebook.
    pub ebook_start: f64,
    /// Where the last chapter ends in the ebook.
    pub ebook_end: f64,
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum BookError {
    #[error("document id must be 32 hex characters (an MD5)")]
    BadDocument,
    #[error("total pages must be at least 1")]
    NoPages,
    #[error("the story must start on or after page 1 and end on or before the last page, after it starts")]
    BadStoryPages,
    #[error("the ebook's story must start before it ends")]
    BadStoryEbook,
}

impl Book {
    pub fn new(document: &str, title: &str, total_pages: u16) -> Result<Self, BookError> {
        let document = document.trim().to_ascii_lowercase();
        if document.len() != 32 || !document.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(BookError::BadDocument);
        }
        if total_pages == 0 {
            return Err(BookError::NoPages);
        }
        Ok(Self { document, title: title.to_owned(), total_pages, page_offset: 0, story: None })
    }

    pub fn with_story(mut self, story: StoryMapping) -> Result<Self, BookError> {
        if story.paper_first < 1 || story.paper_first > story.paper_last || story.paper_last > self.total_pages {
            return Err(BookError::BadStoryPages);
        }
        if !(0.0..1.0).contains(&story.ebook_start) || !(story.ebook_start < story.ebook_end && story.ebook_end <= 1.0) {
            return Err(BookError::BadStoryEbook);
        }
        self.story = Some(story);
        Ok(self)
    }

    /// Fraction of the book read when the bookmark is on `page`, in `0.0..=1.0`.
    pub fn percentage(&self, page: u16) -> f64 {
        match &self.story {
            // Being on page p means p - 1 pages are behind you.
            Some(story) => interpolate(&knots(story, self.total_pages), f64::from(page) - 1.0),
            None => {
                let page = f64::from(page) + f64::from(self.page_offset);
                (page / f64::from(self.total_pages)).clamp(0.0, 1.0)
            }
        }
    }

    /// The print page at `percentage`, e.g. to show where the ebook or audiobook is.
    pub fn page_at(&self, percentage: f64) -> u16 {
        let page = match &self.story {
            Some(story) => {
                let flipped: Vec<(f64, f64)> = knots(story, self.total_pages).iter().map(|&(x, y)| (y, x)).collect();
                // Small epsilon so page_at(percentage(p)) == p despite rounding.
                (interpolate(&flipped, percentage) + 1e-6).floor() + 1.0
            }
            None => (percentage.clamp(0.0, 1.0) * f64::from(self.total_pages)).round() - f64::from(self.page_offset),
        };
        page.clamp(1.0, f64::from(self.total_pages)) as u16
    }
}

/// (pages behind you, ebook fraction) breakpoints: book start, story start, story end, book end.
fn knots(story: &StoryMapping, total_pages: u16) -> [(f64, f64); 4] {
    [
        (0.0, 0.0),
        (f64::from(story.paper_first) - 1.0, story.ebook_start),
        (f64::from(story.paper_last), story.ebook_end),
        (f64::from(total_pages), 1.0),
    ]
}

/// Piecewise-linear interpolation through increasing `knots`, clamped at both ends.
fn interpolate(knots: &[(f64, f64)], x: f64) -> f64 {
    let (first, last) = (knots[0], knots[knots.len() - 1]);
    if x <= first.0 {
        return first.1;
    }
    for w in knots.windows(2) {
        let ((x0, y0), (x1, y1)) = (w[0], w[1]);
        if x <= x1 {
            return if x1 > x0 { y0 + (x - x0) / (x1 - x0) * (y1 - y0) } else { y1 };
        }
    }
    last.1
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOC: &str = "0123456789ABCDEF0123456789abcdef";

    #[test]
    fn validates_document_and_pages() {
        assert_eq!(Book::new(DOC, "t", 300).unwrap().document, DOC.to_ascii_lowercase());
        assert_eq!(Book::new("abc", "t", 300), Err(BookError::BadDocument));
        assert_eq!(Book::new(&"g".repeat(32), "t", 300), Err(BookError::BadDocument));
        assert_eq!(Book::new(DOC, "t", 0), Err(BookError::NoPages));
    }

    #[test]
    fn maps_pages_to_percentage_and_back() {
        let mut book = Book::new(DOC, "t", 400).unwrap();
        assert_eq!(book.percentage(100), 0.25);
        assert_eq!(book.percentage(500), 1.0);
        assert_eq!(book.page_at(0.25), 100);
        assert_eq!(book.page_at(0.0), 1);
        book.page_offset = -20;
        assert_eq!(book.percentage(20), 0.0);
        assert_eq!(book.percentage(120), 0.25);
        assert_eq!(book.page_at(0.25), 120);
    }

    fn mapped() -> Book {
        // Paper: 320 pages, story on pages 11-250 (70 pages of notes and appendix after it).
        // Ebook: story from 12.5 % to 75 %.
        Book::new(DOC, "t", 320)
            .unwrap()
            .with_story(StoryMapping { paper_first: 11, paper_last: 250, ebook_start: 0.125, ebook_end: 0.75 })
            .unwrap()
    }

    #[test]
    fn story_mapping_lines_up_story_boundaries() {
        let book = mapped();
        assert_eq!(book.percentage(1), 0.0);
        assert_eq!(book.percentage(11), 0.125, "first page of chapter 1 = start of the ebook's story");
        assert_eq!(book.percentage(251), 0.75, "first page after the story = end of the ebook's story");
        assert!((book.percentage(131) - (0.125 + 0.5 * 0.625)).abs() < 1e-12, "half way through the story");
        assert_eq!(book.percentage(320 + 1), 1.0);
        // Without the mapping, page 250 would land in the ebook's notes (250/320 = 78 %).
        assert!(Book::new(DOC, "t", 320).unwrap().percentage(250) > 0.75);
        assert!(book.percentage(250) < 0.75);
    }

    #[test]
    fn story_mapping_round_trips_every_page() {
        let book = mapped();
        let mut last = -1.0;
        for page in 1..=320 {
            let p = book.percentage(page);
            assert!(p > last, "monotonic at page {page}");
            last = p;
            assert_eq!(book.page_at(p), page, "round trip at page {page}");
        }
        assert_eq!(book.page_at(0.75), 251);
        assert_eq!(book.page_at(1.0), 320);
    }

    #[test]
    fn story_mapping_is_validated() {
        let book = Book::new(DOC, "t", 300).unwrap();
        let ok = StoryMapping { paper_first: 5, paper_last: 280, ebook_start: 0.1, ebook_end: 0.9 };
        assert!(book.clone().with_story(ok).is_ok());
        let bad_pages = [(0, 280), (200, 100), (5, 301)];
        for (first, last) in bad_pages {
            let s = StoryMapping { paper_first: first, paper_last: last, ..ok };
            assert_eq!(book.clone().with_story(s).unwrap_err(), BookError::BadStoryPages);
        }
        for (start, end) in [(0.5, 0.5), (0.9, 0.1), (-0.1, 0.5), (0.1, 1.1)] {
            let s = StoryMapping { ebook_start: start, ebook_end: end, ..ok };
            assert_eq!(book.clone().with_story(s).unwrap_err(), BookError::BadStoryEbook);
        }
    }

    #[test]
    fn old_saved_books_without_story_still_load() {
        let json = format!(r#"{{"document":"{}","title":"t","total_pages":10,"page_offset":0}}"#, DOC.to_lowercase());
        assert_eq!(serde_json::from_str::<Book>(&json).unwrap().story, None);
    }
}
