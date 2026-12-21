//! A paper book bound to a bookmark slot, and the print-page <-> percentage mapping.
//!
//! Editions differ: a paper copy may have a foreword, notes or an appendix the ebook lacks, or
//! the other way round. With a [`StoryMapping`] the paper's story pages (chapter 1 to the last
//! chapter) are mapped onto the ebook's story section, and front and back matter onto their
//! counterparts, so the end of the story in paper is the end of the story in the ebook.
//!
//! Chapters are not the same length in both editions either, so pages can drift in the middle
//! of the book. An [`Anchor`] (a checkpoint) pins one paper page to one place in the ebook, e.g.
//! "page 187 is where chapter 12 starts", and the mapping runs straight through every one.
//!
//! With the ebook's [`TextLayout`] (read from the EPUB), pages between those fixed points map by
//! amount of text rather than by file size: a printed page holds about the same amount of text
//! throughout, and every chapter starts on a fresh page, so each chapter gets the whole number of
//! pages its text needs and the pages left over go to the fullest ones. The position sent then
//! carries a KOReader xpointer to the paragraph, which KOReader jumps to and BookOrbit turns
//! into the web reader's exact place. Without a layout, pages map linearly in BookOrbit's
//! percentage (file sizes).

use serde::{Deserialize, Serialize};

use crate::layout::{TextLayout, paginate};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Book {
    /// The kosync document id BookOrbit knows the file by (KOReader's partial MD5, lowercase hex).
    pub document: String,
    pub title: String,
    /// Pages in the printed edition.
    pub total_pages: u16,
    /// Added to the print page before mapping when there is no story mapping and no checkpoint
    /// (a fixed shift).
    #[serde(default)]
    pub page_offset: i16,
    /// Where the story sits in each edition; takes precedence over `page_offset`.
    #[serde(default)]
    story: Option<StoryMapping>,
    /// Checkpoints, in increasing order in both editions (see [`Book::with_anchors`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    anchors: Vec<Anchor>,
    /// Where BookOrbit serves the ebook, to read its chapters again later. Books added before
    /// this was kept have none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub download_url: Option<String>,
    /// BookOrbit's id for the book ([`crate::CatalogBook::id`]), e.g. to fetch its cover. Books
    /// added before this was kept have none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub book_id: Option<i64>,
    /// The ebook's text, measured ([`crate::epub::layout`]); books without one map by file size.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    layout: Option<TextLayout>,
}

/// Where a paper page is in the ebook.
#[derive(Clone, Debug, PartialEq)]
pub struct Position {
    /// BookOrbit's percentage (0-1, measured by file size as its web reader does).
    pub percentage: f64,
    /// A KOReader xpointer to the paragraph where the page starts, when the book has a layout.
    pub xpointer: Option<String>,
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

/// A checkpoint: the start of paper page `paper_page` is at `ebook` (a fraction 0..1) in the
/// ebook, e.g. where a chapter starts.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Anchor {
    pub paper_page: u16,
    pub ebook: f64,
}

#[derive(Debug, PartialEq, thiserror::Error)]
pub enum BookError {
    #[error("document id must be 32 hex characters (an MD5)")]
    BadDocument,
    #[error("total pages must be at least 1")]
    NoPages,
    #[error("the story must start on or after page 1 and end on or before the last page, after it starts")]
    BadStoryPages,
    #[error("the ebook's story must start before it ends")]
    BadStoryEbook,
    #[error("a checkpoint must be on a page from {min} to {max}, not {page}")]
    AnchorPage { page: u16, min: u16, max: u16 },
    #[error("a checkpoint must be inside the ebook's story ({:.1} % to {:.1} %), not at {:.1} %", min * 100.0, max * 100.0, ebook * 100.0)]
    AnchorEbook { ebook: f64, min: f64, max: f64 },
    #[error("there is already a checkpoint on page {0}")]
    DuplicateAnchor(u16),
    #[error(
        "checkpoints must be in the same order in both editions: page {later} comes after page {earlier}, so it must be later in the ebook too"
    )]
    AnchorOrder { earlier: u16, later: u16 },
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
        Ok(Self {
            document,
            title: title.to_owned(),
            total_pages,
            page_offset: 0,
            story: None,
            anchors: Vec::new(),
            download_url: None,
            book_id: None,
            layout: None,
        })
    }

    pub fn layout(&self) -> Option<&TextLayout> {
        self.layout.as_ref()
    }

    /// Map pages by the ebook's text (see the module docs).
    pub fn with_layout(mut self, layout: TextLayout) -> Self {
        self.layout = (layout.total_chars() > 0).then_some(layout);
        self
    }

    pub fn without_layout(mut self) -> Self {
        self.layout = None;
        self
    }

    pub fn story(&self) -> Option<&StoryMapping> {
        self.story.as_ref()
    }

    /// Checkpoints, by paper page.
    pub fn anchors(&self) -> &[Anchor] {
        &self.anchors
    }

    /// Line the story up (see [`StoryMapping`]). Checkpoints already set must lie inside it.
    pub fn with_story(mut self, story: StoryMapping) -> Result<Self, BookError> {
        if story.paper_first < 1 || story.paper_first > story.paper_last || story.paper_last > self.total_pages {
            return Err(BookError::BadStoryPages);
        }
        if !(0.0..1.0).contains(&story.ebook_start) || !(story.ebook_start < story.ebook_end && story.ebook_end <= 1.0) {
            return Err(BookError::BadStoryEbook);
        }
        self.story = Some(story);
        self.check_anchors(&self.anchors)?;
        Ok(self)
    }

    pub fn without_story(mut self) -> Self {
        self.story = None;
        self
    }

    /// Replace the checkpoints. Their order does not matter; they must be on different pages,
    /// later pages must be later in the ebook, and with a story mapping they must lie strictly
    /// inside the story in both editions (its start and end are already pinned). Without one, a
    /// checkpoint can be on any page after the first, anywhere strictly inside the ebook.
    pub fn with_anchors(mut self, mut anchors: Vec<Anchor>) -> Result<Self, BookError> {
        anchors.sort_by_key(|a| a.paper_page);
        self.check_anchors(&anchors)?;
        self.anchors = anchors;
        Ok(self)
    }

    /// Add one checkpoint (see [`Book::with_anchors`]).
    pub fn with_anchor(self, anchor: Anchor) -> Result<Self, BookError> {
        if self.anchors.iter().any(|a| a.paper_page == anchor.paper_page) {
            return Err(BookError::DuplicateAnchor(anchor.paper_page));
        }
        let mut anchors = self.anchors.clone();
        anchors.push(anchor);
        self.with_anchors(anchors)
    }

    /// Remove the checkpoint on `paper_page`, if there is one.
    pub fn without_anchor(mut self, paper_page: u16) -> Self {
        self.anchors.retain(|a| a.paper_page != paper_page);
        self
    }

    /// `anchors` sorted by page.
    fn check_anchors(&self, anchors: &[Anchor]) -> Result<(), BookError> {
        // The page range keeps each anchor's knot (page - 1 pages behind) strictly between the
        // neighbouring fixed knots, so the mapping stays strictly increasing.
        let (min_page, max_page, min_ebook, max_ebook) = match &self.story {
            Some(s) => (s.paper_first + 1, s.paper_last, s.ebook_start, s.ebook_end),
            None => (2, self.total_pages, 0.0, 1.0),
        };
        for a in anchors {
            if a.paper_page < min_page || a.paper_page > max_page {
                return Err(BookError::AnchorPage { page: a.paper_page, min: min_page, max: max_page });
            }
            if !(a.ebook > min_ebook && a.ebook < max_ebook) {
                return Err(BookError::AnchorEbook { ebook: a.ebook, min: min_ebook, max: max_ebook });
            }
        }
        for w in anchors.windows(2) {
            if w[0].paper_page == w[1].paper_page {
                return Err(BookError::DuplicateAnchor(w[0].paper_page));
            }
            if w[0].ebook >= w[1].ebook {
                return Err(BookError::AnchorOrder { earlier: w[0].paper_page, later: w[1].paper_page });
            }
        }
        Ok(())
    }

    /// (pages behind you, ebook fraction) breakpoints, when the book has a story mapping or
    /// checkpoints: book start, story start, every checkpoint, story end, book end.
    fn fixed_knots(&self) -> Option<Vec<(f64, f64)>> {
        if self.story.is_none() && self.anchors.is_empty() {
            return None;
        }
        let mut knots = vec![(0.0, 0.0)];
        if let Some(s) = &self.story {
            knots.push((f64::from(s.paper_first) - 1.0, s.ebook_start));
        }
        knots.extend(self.anchors.iter().map(|a| (f64::from(a.paper_page) - 1.0, a.ebook)));
        if let Some(s) = &self.story {
            knots.push((f64::from(s.paper_last), s.ebook_end));
        }
        knots.push((f64::from(self.total_pages), 1.0));
        Some(knots)
    }

    /// (pages behind you, text position) breakpoints with a layout: the fixed ones, plus where
    /// each chapter between them starts when every chapter starts a page and pages hold the same
    /// amount of text (straight through a stretch with fewer pages than chapters).
    fn text_knots(&self, layout: &TextLayout) -> Vec<(f64, f64)> {
        let total = layout.total_chars() as f64;
        let fixed: Vec<(f64, f64)> = match self.fixed_knots() {
            Some(knots) => knots.into_iter().map(|(x, f)| (x, if f >= 1.0 { total } else { layout.chars_at(f) })).collect(),
            None => vec![(0.0, 0.0), (f64::from(self.total_pages), total)],
        };
        let mut knots = vec![fixed[0]];
        for w in fixed.windows(2) {
            let ((x0, c0), (x1, c1)) = (w[0], w[1]);
            let mut cuts = vec![c0];
            cuts.extend(layout.breaks.iter().map(|&b| b as f64).filter(|&b| b > c0 && b < c1));
            cuts.push(c1);
            let pieces: Vec<(f64, bool)> =
                cuts.windows(2).map(|c| (c[1] - c[0], layout.breaks.binary_search(&(c[0].round() as u64)).is_ok())).collect();
            match paginate(&pieces, (x1 - x0).max(0.0) as u32) {
                Some(pages) if pieces.len() > 1 => {
                    let mut x = x0;
                    for (k, cut) in pages.iter().zip(&cuts[1..]) {
                        x += f64::from(*k);
                        knots.push((x, *cut));
                    }
                }
                _ => knots.push((x1, c1)),
            }
        }
        knots
    }

    /// Pages behind you on `page`, where the mapping starts counting.
    fn pages_behind(&self, page: u16) -> f64 {
        let shift = if self.fixed_knots().is_none() { f64::from(self.page_offset) } else { 0.0 };
        f64::from(page) - 1.0 + shift
    }

    /// Where `page` starts in the ebook.
    pub fn position(&self, page: u16) -> Position {
        match &self.layout {
            Some(layout) => {
                let at = interpolate(&self.text_knots(layout), self.pages_behind(page));
                Position { percentage: layout.fraction_at(at), xpointer: layout.xpointer_at(at) }
            }
            None => Position { percentage: self.percentage_by_size(page), xpointer: None },
        }
    }

    /// Fraction of the book read when the bookmark is on `page`, in `0.0..=1.0`.
    pub fn percentage(&self, page: u16) -> f64 {
        self.position(page).percentage
    }

    fn percentage_by_size(&self, page: u16) -> f64 {
        match self.fixed_knots() {
            // Being on page p means p - 1 pages are behind you.
            Some(knots) => interpolate(&knots, f64::from(page) - 1.0),
            None => {
                let page = f64::from(page) + f64::from(self.page_offset);
                (page / f64::from(self.total_pages)).clamp(0.0, 1.0)
            }
        }
    }

    /// The print page at `percentage`, e.g. to show where the ebook or audiobook is.
    pub fn page_at(&self, percentage: f64) -> u16 {
        if let Some(layout) = &self.layout {
            return self.page_at_text(layout, layout.chars_at(percentage.clamp(0.0, 1.0)));
        }
        self.page_at_by_size(percentage)
    }

    /// The print page where a reader is, from what BookOrbit reports: the xpointer (`progress`)
    /// when the book has a layout and the xpointer is in it, else the percentage. KOReader and
    /// BookOrbit's web reader both report one; it is exact where KOReader's percentage is in
    /// its own units.
    pub fn page_at_remote(&self, percentage: f64, progress: Option<&str>) -> u16 {
        if let (Some(layout), Some(xpointer)) = (&self.layout, progress)
            && let Some(at) = layout.chars_of_xpointer(xpointer)
        {
            // The percentage is finer within the paragraph, when it agrees with the xpointer
            // (as it does for what SyncMark sent).
            let by_percentage = layout.chars_at(percentage.clamp(0.0, 1.0));
            let same = layout.xpointer_at(by_percentage).as_deref() == Some(xpointer.trim());
            return self.page_at_text(layout, if same { by_percentage } else { at });
        }
        self.page_at(percentage)
    }

    fn page_at_text(&self, layout: &TextLayout, at: f64) -> u16 {
        let flipped: Vec<(f64, f64)> = self.text_knots(layout).iter().map(|&(x, y)| (y, x)).collect();
        // A hundredth of a page of slack: BookOrbit rounds the percentage it keeps.
        let behind = interpolate(&flipped, at) + 0.01;
        let shift = self.pages_behind(1);
        (behind - shift).floor().clamp(0.0, f64::from(self.total_pages) - 1.0) as u16 + 1
    }

    fn page_at_by_size(&self, percentage: f64) -> u16 {
        let page = match self.fixed_knots() {
            Some(knots) => {
                let flipped: Vec<(f64, f64)> = knots.iter().map(|&(x, y)| (y, x)).collect();
                // Small epsilon so page_at(percentage(p)) == p despite rounding.
                (interpolate(&flipped, percentage) + 1e-6).floor() + 1.0
            }
            None => (percentage.clamp(0.0, 1.0) * f64::from(self.total_pages)).round() - f64::from(self.page_offset),
        };
        page.clamp(1.0, f64::from(self.total_pages)) as u16
    }
}

/// Piecewise-linear interpolation through non-decreasing `knots`, clamped at both ends. Where
/// several knots share an x, the last one counts (a story starting on page 1 starts there, not
/// at the book's first byte).
fn interpolate(knots: &[(f64, f64)], x: f64) -> f64 {
    let first = knots[0];
    if x < first.0 || x.is_nan() {
        return first.1;
    }
    let i = knots.iter().rposition(|k| k.0 <= x).expect("x is at or past the first knot");
    match knots.get(i + 1) {
        Some(&(x1, y1)) => {
            let (x0, y0) = knots[i];
            y0 + (x - x0) / (x1 - x0) * (y1 - y0)
        }
        None => knots[i].1,
    }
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
        let book = serde_json::from_str::<Book>(&json).unwrap();
        assert_eq!((book.story(), book.anchors(), book.download_url.as_deref()), (None, &[][..], None));
    }

    #[test]
    fn saved_books_with_a_story_but_no_checkpoints_load_and_save_the_same() {
        let json = format!(
            r#"{{"document":"{}","title":"t","total_pages":320,"page_offset":0,"story":{{"paper_first":11,"paper_last":250,"ebook_start":0.125,"ebook_end":0.75}}}}"#,
            DOC.to_lowercase()
        );
        let book = serde_json::from_str::<Book>(&json).unwrap();
        assert_eq!(book, mapped());
        assert_eq!(serde_json::to_string(&book).unwrap(), json, "no new fields written when unused");
        let with = book.with_anchors(vec![Anchor { paper_page: 131, ebook: 0.6 }]).unwrap();
        assert_eq!(serde_json::from_str::<Book>(&serde_json::to_string(&with).unwrap()).unwrap(), with);
    }

    /// Story 11-250 onto 12.5 %-75 %, plus checkpoints: page 131 starts at 60 % (the story
    /// mapping alone puts it at 43.75 %), page 200 at 70 %.
    fn anchored() -> Book {
        mapped().with_anchors(vec![Anchor { paper_page: 200, ebook: 0.7 }, Anchor { paper_page: 131, ebook: 0.6 }]).unwrap()
    }

    #[test]
    fn checkpoints_pin_pages_inside_the_story() {
        let book = anchored();
        assert_eq!(book.anchors().iter().map(|a| a.paper_page).collect::<Vec<_>>(), [131, 200], "kept in page order");
        assert_eq!(book.percentage(11), 0.125, "story start unchanged");
        assert_eq!(book.percentage(131), 0.6, "the start of page 131 is the checkpoint");
        assert_eq!(book.percentage(200), 0.7);
        assert_eq!(book.percentage(251), 0.75, "story end unchanged");
        assert!((book.percentage(71) - (0.125 + 0.5 * (0.6 - 0.125))).abs() < 1e-12, "half way to the checkpoint");
        assert_eq!(book.page_at(0.6), 131);
        assert_eq!(book.percentage(1), 0.0);
        assert_eq!(book.percentage(321), 1.0);
    }

    #[test]
    fn checkpoints_work_without_a_story_mapping() {
        let mut plain = Book::new(DOC, "t", 400).unwrap();
        plain.page_offset = 7;
        let book = plain.with_anchors(vec![Anchor { paper_page: 101, ebook: 0.5 }]).unwrap();
        assert_eq!(book.percentage(1), 0.0, "checkpoints replace the page offset");
        assert_eq!(book.percentage(101), 0.5);
        assert_eq!(book.percentage(51), 0.25);
        assert_eq!(book.percentage(251), 0.75);
        assert_eq!(book.page_at(0.75), 251);
        // Removing the last checkpoint brings back the proportional mapping with its offset.
        let back = book.without_anchor(101);
        assert_eq!(back.percentage(100), 107.0 / 400.0);
    }

    #[test]
    fn checkpoints_round_trip_every_page() {
        let plain = Book::new(DOC, "t", 320).unwrap();
        let books = [
            anchored(),
            plain.clone().with_anchors(vec![Anchor { paper_page: 2, ebook: 0.3 }, Anchor { paper_page: 320, ebook: 0.99 }]).unwrap(),
            plain.with_anchors(vec![Anchor { paper_page: 40, ebook: 0.01 }]).unwrap(),
        ];
        for book in books {
            let mut last = -1.0;
            for page in 1..=320 {
                let p = book.percentage(page);
                assert!(p > last, "monotonic at page {page} in {book:?}");
                last = p;
                assert_eq!(book.page_at(p), page, "round trip at page {page} in {book:?}");
            }
            assert_eq!(book.page_at(1.0), 320);
            assert_eq!(book.page_at(0.0), 1);
        }
    }

    #[test]
    fn checkpoints_are_validated() {
        let book = mapped();
        let at = |paper_page, ebook| Anchor { paper_page, ebook };
        // Inside the story in both editions: pages 12-250, ebook strictly between 12.5 % and 75 %.
        assert!(book.clone().with_anchors(vec![at(12, 0.13), at(250, 0.74)]).is_ok());
        assert_eq!(book.clone().with_anchors(vec![at(11, 0.2)]), Err(BookError::AnchorPage { page: 11, min: 12, max: 250 }));
        assert_eq!(book.clone().with_anchors(vec![at(251, 0.7)]), Err(BookError::AnchorPage { page: 251, min: 12, max: 250 }));
        for ebook in [0.125, 0.75, 0.1, 0.9, f64::NAN] {
            assert!(matches!(book.clone().with_anchors(vec![at(100, ebook)]), Err(BookError::AnchorEbook { .. })), "{ebook}");
        }
        assert_eq!(book.clone().with_anchors(vec![at(100, 0.3), at(100, 0.4)]), Err(BookError::DuplicateAnchor(100)));
        assert_eq!(book.clone().with_anchors(vec![at(150, 0.3), at(100, 0.4)]), Err(BookError::AnchorOrder { earlier: 100, later: 150 }));
        assert_eq!(book.clone().with_anchors(vec![at(100, 0.4), at(150, 0.4)]), Err(BookError::AnchorOrder { earlier: 100, later: 150 }));
        assert_eq!(anchored().with_anchor(at(131, 0.5)), Err(BookError::DuplicateAnchor(131)));
        assert_eq!(anchored().with_anchor(at(150, 0.65)).unwrap().anchors().len(), 3);
        assert!(matches!(anchored().with_anchor(at(150, 0.71)), Err(BookError::AnchorOrder { .. })));

        // Without a story: any page after the first, strictly inside the ebook.
        let plain = Book::new(DOC, "t", 300).unwrap();
        assert!(plain.clone().with_anchors(vec![at(2, 0.001), at(300, 0.999)]).is_ok());
        assert!(matches!(plain.clone().with_anchors(vec![at(1, 0.1)]), Err(BookError::AnchorPage { .. })));
        assert!(matches!(plain.clone().with_anchors(vec![at(301, 0.1)]), Err(BookError::AnchorPage { .. })));
        assert!(matches!(plain.clone().with_anchors(vec![at(50, 1.0)]), Err(BookError::AnchorEbook { .. })));

        // A story set later must still contain the checkpoints.
        let story = StoryMapping { paper_first: 11, paper_last: 250, ebook_start: 0.125, ebook_end: 0.75 };
        let early = plain.with_anchors(vec![at(5, 0.05)]).unwrap();
        assert!(matches!(early.with_story(story), Err(BookError::AnchorPage { .. })));
    }

    /// Pages mapped by the ebook's text, against a simulated paper edition of the same text.
    mod by_text {
        use super::*;
        use crate::epub::tests::{Doc, build_epub_docs};
        use crate::epub::{layout, outline};
        use crate::layout::TextLayout;

        /// Characters on a full printed page; the mapping does not know it.
        const PAGE: f64 = 1800.0;
        /// How much of a chapter's first page its title takes in the simulated paper editions;
        /// the mapping assumes a typical 0.25.
        const SINKS: [f64; 4] = [0.0, 0.15, 0.3, 0.45];

        /// Paragraphs of about `chars` characters; `heavy` wraps every word in a styled span (as
        /// converted ebooks do), several times the bytes for the same text.
        fn text(chars: usize, heavy: bool, seed: usize) -> String {
            let mut out = String::new();
            let (mut n, mut word) = (0, seed);
            while n < chars {
                out += "<p>";
                for _ in 0..60 {
                    word = (word * 7 + 3) % 11;
                    let w = &"lorem ipsum dolor sit amet consectetur adipiscing elit sed do eiusmod"[word * 6..word * 6 + 5];
                    out += &if heavy { format!(r#"<span class="calibre12">{w}</span> "#) } else { format!("{w} ") };
                    n += 6;
                }
                out += "</p>";
            }
            out
        }

        /// A deterministic spread of chapter lengths, in printed pages.
        fn lengths(count: usize, min: f64, max: f64) -> Vec<f64> {
            let mut x = 12345u64;
            (0..count)
                .map(|_| {
                    x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                    min + (x >> 33) as f64 / (1u64 << 31) as f64 * (max - min)
                })
                .collect()
        }

        struct Case {
            epub: Vec<u8>,
            layout: TextLayout,
            /// The paper edition: 12 pages before chapter 1, the story, 14 pages after it.
            paper_first: u16,
            paper_last: u16,
            total: u16,
            /// Where each story page starts in the text, typeset as the paper edition.
            truth: Vec<f64>,
        }

        fn case(chapters: &[f64], heavy_even: bool, sink: f64) -> Case {
            let mut docs = vec![
                Doc { title: "Title Page".into(), body: text(100, false, 0), linear: true },
                Doc { title: "Foreword".into(), body: text(6000, true, 1), linear: true },
            ];
            for (i, pages) in chapters.iter().enumerate() {
                let heavy = heavy_even && i % 2 == 1;
                docs.push(Doc { title: format!("Chapter {}", i + 1), body: text((pages * PAGE) as usize, heavy, i), linear: true });
            }
            docs.push(Doc { title: "Notes".into(), body: text(20000, false, 9), linear: true });
            let epub = build_epub_docs(&docs);
            let layout = layout(&epub).unwrap();

            // Typeset the story: every chapter on a fresh page, its first page partly blank.
            let starts: Vec<f64> = layout.breaks.iter().map(|&b| b as f64).collect();
            let story = &starts[2..]; // chapter 1 .. notes
            let mut truth = Vec::new();
            for w in story.windows(2) {
                let (start, end) = (w[0], w[1]);
                let mut at = start;
                let mut first = true;
                while at < end {
                    truth.push(at);
                    at += if first { (1.0 - sink) * PAGE } else { PAGE };
                    first = false;
                }
            }
            let paper_first = 13;
            let paper_last = paper_first + truth.len() as u16 - 1;
            Case { epub, layout, paper_first, paper_last, total: paper_last + 14, truth }
        }

        impl Case {
            /// The story mapping the app sets up from the table of contents.
            fn book(&self) -> Book {
                let o = outline(&self.epub).unwrap();
                let (first, last) = (&o.entries[o.suggested_first], &o.entries[o.suggested_last]);
                assert_eq!((first.title.as_str(), o.entries[o.suggested_last + 1].title.as_str()), ("Chapter 1", "Notes"));
                let story = StoryMapping {
                    paper_first: self.paper_first,
                    paper_last: self.paper_last,
                    ebook_start: first.start,
                    ebook_end: last.end,
                };
                Book::new(DOC, "t", self.total).unwrap().with_story(story).unwrap()
            }

            /// (largest, mean) distance between where each story page lands and where it is in
            /// the paper edition, in printed pages.
            fn error(&self, book: &Book) -> (f64, f64) {
                let errors: Vec<f64> = (self.paper_first..=self.paper_last)
                    .zip(&self.truth)
                    .map(|(page, truth)| (self.layout.chars_at(book.percentage(page)) - truth).abs() / PAGE)
                    .collect();
                (errors.iter().cloned().fold(0.0, f64::max), errors.iter().sum::<f64>() / errors.len() as f64)
            }
        }

        #[test]
        fn pages_follow_the_text_not_the_file_sizes() {
            // 30 chapters of 2-25 pages; every other one is heavy with markup.
            for sink in SINKS {
                let case = case(&lengths(30, 2.0, 25.0), true, sink);
                let by_size = case.book();
                let by_text = by_size.clone().with_layout(case.layout.clone());
                let (size_max, size_mean) = case.error(&by_size);
                let (text_max, text_mean) = case.error(&by_text);
                println!(
                    "sink {sink}: by file size max {size_max:.1} pages, mean {size_mean:.1}; by text max {text_max:.2}, mean {text_mean:.2}"
                );
                assert!(size_max > 20.0, "file sizes put pages far off: {size_max}");
                // Which chapters need one page more or less than their text suggests depends on the
                // edition's exact typesetting, so pages drift by a page or two at most.
                assert!(text_max < 2.0 && text_mean < 0.75, "by text: max {text_max}, mean {text_mean}");
            }
        }

        #[test]
        fn short_chapters_each_start_a_page() {
            // 120 chapters of a third of a page to 3 pages: their partly blank pages add up.
            let (mut with_breaks, mut text_only) = (0.0, 0.0);
            for sink in SINKS {
                let case = case(&lengths(120, 0.3, 3.0), false, sink);
                let book = case.book().with_layout(case.layout.clone());
                let no_breaks = case.book().with_layout(TextLayout { breaks: vec![], ..case.layout.clone() });
                let (text_max, text_mean) = case.error(&book);
                let (flat_max, flat_mean) = case.error(&no_breaks);
                println!(
                    "sink {sink}: chapters on fresh pages max {text_max:.2} pages, mean {text_mean:.2}; text only max {flat_max:.2}, mean {flat_mean:.2}"
                );
                assert!(text_max < 3.0 && text_mean < 0.8, "max {text_max}, mean {text_mean}");
                with_breaks += text_mean;
                text_only += flat_mean;
            }
            assert!(with_breaks < text_only * 0.75, "starting chapters on fresh pages helps overall: {with_breaks} vs {text_only}");
        }

        #[test]
        fn chapter_starts_land_on_their_pages_and_round_trip() {
            let case = case(&lengths(30, 2.0, 25.0), true, 0.3);
            let book = case.book().with_layout(case.layout.clone());
            for page in 1..=case.total {
                let position = book.position(page);
                assert_eq!(book.page_at(position.percentage), page, "round trip by percentage at {page}");
                let xpointer = position.xpointer.expect("an xpointer");
                assert_eq!(book.page_at_remote(position.percentage, Some(&xpointer)), page, "round trip of what was sent, at {page}");
                // The xpointer is the paragraph the page starts in.
                let at = case.layout.chars_at(position.percentage);
                let paragraph = case.layout.chars_of_xpointer(&xpointer).unwrap();
                assert!(paragraph <= at + 1e-6 && at - paragraph < 600.0, "page {page}: {paragraph} vs {at}");
            }
            // Each chapter starts on a page, a page or two from its paper page at most.
            let chapter_page =
                |at: u64| (case.paper_first..=case.paper_last).find(|&p| case.layout.chars_at(book.percentage(p)).round() as u64 == at);
            let paper_pages =
                (case.paper_first..=case.paper_last).zip(&case.truth).filter(|(_, at)| case.layout.breaks.contains(&(**at as u64)));
            let mut off = Vec::new();
            for (paper, at) in paper_pages {
                let mapped = chapter_page(*at as u64).unwrap_or_else(|| panic!("the chapter at {at} starts on no page"));
                off.push(mapped.abs_diff(paper));
            }
            assert_eq!(off.len(), 30);
            assert!(off.iter().all(|&d| d <= 2) && off.iter().filter(|&&d| d == 0).count() >= 10, "pages off per chapter: {off:?}");
        }

        #[test]
        fn another_readers_place_comes_back_by_its_xpointer() {
            let case = case(&lengths(30, 2.0, 25.0), true, 0.3);
            let book = case.book().with_layout(case.layout.clone());
            let page = 200;
            let xpointer = book.position(page).xpointer.unwrap();
            let start = case.layout.chars_at(book.percentage(page));
            let into = (start - case.layout.chars_of_xpointer(&xpointer).unwrap()).ceil();
            // KOReader reports its own percentage (by rendered pages), here far from BookOrbit's,
            // and an offset into the paragraph's text; the web reader the paragraph, which may
            // have started on the page before.
            assert_eq!(book.page_at_remote(0.9, Some(&format!("{xpointer}/text().{into}"))), page);
            assert!((page - 1..=page).contains(&book.page_at_remote(0.9, Some(&xpointer))));
            assert_eq!(book.page_at_remote(0.9, None), book.page_at(0.9), "no xpointer: the percentage");
            assert_eq!(book.page_at_remote(0.9, Some("")), book.page_at(0.9));
            // An element that cannot be placed among the paragraphs: the percentage, not the
            // start of the document.
            let frag = xpointer.split("/body/p").next().unwrap();
            assert_eq!(book.page_at_remote(0.9, Some(&format!("{frag}/body/aside/p"))), book.page_at(0.9));
        }

        #[test]
        fn checkpoints_and_the_page_offset_still_apply() {
            let case = case(&lengths(30, 2.0, 25.0), true, 0.3);
            let o = outline(&case.epub).unwrap();
            let ch10 = o.entries.iter().find(|e| e.title == "Chapter 10").unwrap();
            let book = case.book().with_layout(case.layout.clone()).with_anchor(Anchor { paper_page: 150, ebook: ch10.start }).unwrap();
            assert!((book.percentage(150) - ch10.start).abs() < 1e-9, "the checkpoint is exact");
            assert!((book.percentage(case.paper_first) - case.book().percentage(case.paper_first)).abs() < 1e-9, "story start too");
            for page in 1..=case.total {
                assert_eq!(book.page_at(book.percentage(page)), page);
            }

            let mut plain = Book::new(DOC, "t", 400).unwrap().with_layout(case.layout.clone());
            let start = plain.percentage(11);
            plain.page_offset = -10;
            assert_eq!(plain.percentage(21), start, "the offset shifts pages");
            assert_eq!(plain.page_at(start), 21);
        }

        #[test]
        fn saved_books_keep_their_layout() {
            let case = case(&lengths(5, 1.0, 3.0), false, 0.3);
            let book = case.book().with_layout(case.layout.clone());
            let json = serde_json::to_string(&book).unwrap();
            assert_eq!(serde_json::from_str::<Book>(&json).unwrap(), book);
            assert!(!serde_json::to_string(&case.book()).unwrap().contains("layout"), "nothing written without one");
        }
    }
}
