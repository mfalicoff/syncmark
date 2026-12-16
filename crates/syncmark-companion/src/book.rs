//! A paper book bound to a bookmark slot, and the print-page <-> percentage mapping.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Book {
    /// The kosync document id BookOrbit knows the file by (KOReader's partial MD5, lowercase hex).
    pub document: String,
    pub title: String,
    /// Pages in the printed edition.
    pub total_pages: u16,
    /// Added to the print page before mapping, to line the print edition up with the ebook
    /// (for example, negative to skip front matter that the ebook lacks).
    #[serde(default)]
    pub page_offset: i16,
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum BookError {
    #[error("document id must be 32 hex characters (an MD5)")]
    BadDocument,
    #[error("total pages must be at least 1")]
    NoPages,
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
        Ok(Self { document, title: title.to_owned(), total_pages, page_offset: 0 })
    }

    /// Fraction of the book read when the bookmark is on `page`, in `0.0..=1.0`.
    pub fn percentage(&self, page: u16) -> f64 {
        let page = f64::from(page) + f64::from(self.page_offset);
        (page / f64::from(self.total_pages)).clamp(0.0, 1.0)
    }

    /// The print page closest to `percentage`, e.g. to show where the ebook or audiobook is.
    pub fn page_at(&self, percentage: f64) -> u16 {
        let page = (percentage.clamp(0.0, 1.0) * f64::from(self.total_pages)).round() - f64::from(self.page_offset);
        page.clamp(1.0, f64::from(self.total_pages)) as u16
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
}
