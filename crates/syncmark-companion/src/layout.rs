//! The ebook's text, measured for mapping paper pages: how many characters each spine document
//! holds, where its paragraphs start (as KOReader xpointers), where the byte-measured positions
//! BookOrbit's web reader uses fall, and where chapters start (a paper edition starts those on a
//! fresh page). Built from the EPUB by [`crate::epub::layout`] and kept with the [`crate::Book`].
//!
//! Positions inside the layout are character offsets into the book's visible text, all spine
//! documents concatenated ("text position").

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TextLayout {
    /// Spine documents in reading order.
    pub files: Vec<LayoutFile>,
    /// Text positions where a chapter starts, increasing (the first may be 0).
    pub breaks: Vec<u64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LayoutFile {
    /// 1-based position in the spine: KOReader's `DocFragment[n]`.
    pub fragment: u32,
    /// Where the document starts and ends as a fraction of the book, measured in bytes as
    /// foliate-js (BookOrbit's web reader) does.
    pub start: f64,
    pub end: f64,
    /// Visible characters (whitespace runs count as one).
    pub chars: u64,
    /// Common start of the mark paths, e.g. `body/div/`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub base: String,
    /// Paragraph starts: (path below `base`, characters before it in this document).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub marks: Vec<(String, u64)>,
}

impl TextLayout {
    /// Characters in the whole book.
    pub fn total_chars(&self) -> u64 {
        self.files.iter().map(|f| f.chars).sum()
    }

    /// (index, text position of its start) of the file holding text position `at`: the first
    /// one with text whose range contains it, the last file with text at the very end.
    fn file_at(&self, at: f64) -> Option<(usize, f64)> {
        let mut acc = 0.0;
        let mut last = None;
        for (i, f) in self.files.iter().enumerate() {
            if f.chars == 0 {
                continue;
            }
            if at < acc + f.chars as f64 {
                return Some((i, acc));
            }
            last = Some((i, acc));
            acc += f.chars as f64;
        }
        last
    }

    /// The byte-measured fraction (BookOrbit's percentage) at text position `at`.
    pub fn fraction_at(&self, at: f64) -> f64 {
        let total = self.total_chars() as f64;
        if total == 0.0 {
            return 0.0;
        }
        if at >= total {
            return 1.0;
        }
        let Some((i, base)) = self.file_at(at.max(0.0)) else { return 0.0 };
        let f = &self.files[i];
        f.start + (at.max(0.0) - base) / f.chars as f64 * (f.end - f.start)
    }

    /// The text position at byte-measured fraction `fraction`; a document without text (an
    /// image) counts as where the next text starts.
    pub fn chars_at(&self, fraction: f64) -> f64 {
        let mut acc = 0.0;
        for f in &self.files {
            if fraction < f.end {
                if fraction <= f.start || f.chars == 0 {
                    return acc;
                }
                return acc + (fraction - f.start) / (f.end - f.start) * f.chars as f64;
            }
            acc += f.chars as f64;
        }
        acc
    }

    /// A KOReader xpointer to the start of the paragraph holding text position `at`, which
    /// BookOrbit turns into the web reader's position (a CFI) and KOReader jumps to.
    pub fn xpointer_at(&self, at: f64) -> Option<String> {
        let (i, base) = self.file_at(at.max(0.0))?;
        let f = &self.files[i];
        let within = (at - base).max(0.0);
        let path = match f.marks.iter().rev().find(|(_, before)| (*before as f64) <= within) {
            Some((suffix, _)) => format!("{}{suffix}", f.base),
            None => f.marks.first().map_or_else(|| "body".to_owned(), |(suffix, _)| format!("{}{suffix}", f.base)),
        };
        Some(format!("/body/DocFragment[{}]/{path}", f.fragment))
    }

    /// The text position a KOReader xpointer points at, if it is in this book: the paragraph it
    /// names (or the one around or after the element it names), plus its text offset when it
    /// points straight into that paragraph's text. A paragraph without a mark of its own (one
    /// starting close after the previous mark) resolves to the mark before it, which is less than
    /// [`crate::epub`]'s mark gap away. `None` when the place cannot be told (a path that cannot
    /// be ordered against the marks), so the caller falls back to the percentage.
    pub fn chars_of_xpointer(&self, xpointer: &str) -> Option<f64> {
        let rest = xpointer.trim().strip_prefix("/body")?;
        let rest = rest.strip_prefix("[1]").unwrap_or(rest).strip_prefix("/DocFragment")?;
        let (fragment, rest) = match rest.strip_prefix('[') {
            Some(r) => {
                let (n, r) = r.split_once(']')?;
                (n.parse::<u32>().ok()?, r)
            }
            None => (1, rest),
        };
        let mut acc = 0.0;
        let mut file = None;
        for f in &self.files {
            if f.fragment == fragment {
                file = Some((f, acc));
                break;
            }
            acc += f.chars as f64;
        }
        let (f, base) = file?;
        // "/body/div/p[3]/text()[2].17" -> steps ["body", "div", "p[3]"], offset 17.
        let (path, offset) = match rest.rsplit_once('.') {
            Some((p, o)) if !o.is_empty() && o.bytes().all(|b| b.is_ascii_digit()) => (p, o.parse::<f64>().ok()),
            _ => (rest, None),
        };
        let mut steps: Vec<String> = path.split('/').filter(|s| !s.is_empty()).map(normalize_step).collect();
        let into_text = steps.last().is_some_and(|s| s.starts_with("text()"));
        if into_text {
            steps.pop();
        }
        let wanted = steps.join("/");
        let marks: Vec<(String, f64)> =
            f.marks.iter().map(|(s, before)| (normalize_path(&format!("{}{s}", f.base)), *before as f64)).collect();
        let next_start = |i: usize| marks.get(i + 1).map_or(f.chars as f64, |m| m.1);
        // The paragraph itself, with the offset when the pointer is into its own text.
        if let Some(i) = marks.iter().position(|(p, _)| *p == wanted) {
            let extra = if into_text { offset.unwrap_or(0.0) } else { 0.0 };
            return Some(base + (marks[i].1 + extra).min(next_start(i)));
        }
        // An element inside a paragraph (e.g. its <em>): that paragraph.
        if let Some((_, before)) = marks.iter().rev().find(|(p, _)| wanted.starts_with(&format!("{p}/"))) {
            return Some(base + before);
        }
        // An element around paragraphs (a <div> or <section>): its first one.
        if let Some((_, before)) = marks.iter().find(|(p, _)| p.starts_with(&format!("{wanted}/")) || wanted.is_empty()) {
            return Some(base + before);
        }
        // Any other element: the last mark known to come before it in document order (marks are
        // in document order, so every earlier one does too), when the mark after that one is
        // known to come after it. Otherwise it could be anywhere: leave it to the percentage.
        use std::cmp::Ordering::{Greater, Less};
        let mut order: Vec<_> = marks.iter().map(|(p, _)| document_order(p, &wanted)).collect();
        // A mark in a sibling of a different name (an <h1> next to the <div> holding the wanted
        // <p>) comes before that whole sibling if a later mark is inside it, after it if an
        // earlier one is: an element's contents are contiguous in document order.
        let steps: Vec<&str> = wanted.split('/').collect();
        for j in 0..marks.len() {
            if order[j].is_some() {
                continue;
            }
            let theirs: Vec<&str> = marks[j].0.split('/').collect();
            let Some(d) = steps.iter().zip(&theirs).position(|(a, b)| a != b) else { continue };
            let branch = format!("{}/", steps[..=d].join("/"));
            let inside = |m: &(String, f64)| format!("{}/", m.0).starts_with(&branch);
            if marks[j + 1..].iter().any(inside) {
                order[j] = Some(Less);
            } else if marks[..j].iter().any(inside) {
                order[j] = Some(Greater);
            }
        }
        let before = order.iter().rposition(|o| matches!(o, Some(Less)));
        let next = before.map_or(0, |i| i + 1);
        if next < order.len() && order[next] != Some(Greater) {
            return None;
        }
        Some(base + before.map_or(0.0, |i| marks[i].1))
    }
}

/// How element path `a` compares with `b` in document order (an ancestor comes first), when
/// that can be told from the paths alone: siblings of different names cannot be ordered.
fn document_order(a: &str, b: &str) -> Option<std::cmp::Ordering> {
    let step = |s: &str| -> (String, u32) {
        match s.split_once('[') {
            Some((name, rest)) => (name.to_owned(), rest.trim_end_matches(']').parse().unwrap_or(1)),
            None => (s.to_owned(), 1),
        }
    };
    let (a, b): (Vec<&str>, Vec<&str>) =
        (a.split('/').filter(|s| !s.is_empty()).collect(), b.split('/').filter(|s| !s.is_empty()).collect());
    for (x, y) in a.iter().zip(&b) {
        let ((xn, xi), (yn, yi)) = (step(x), step(y));
        if xn != yn {
            return None;
        }
        if xi != yi {
            return Some(xi.cmp(&yi));
        }
    }
    Some(a.len().cmp(&b.len()))
}

/// `p[1]` and `p` are the same step.
fn normalize_step(step: &str) -> String {
    step.strip_suffix("[1]").unwrap_or(step).to_ascii_lowercase()
}

fn normalize_path(path: &str) -> String {
    path.split('/').filter(|s| !s.is_empty()).map(normalize_step).collect::<Vec<_>>().join("/")
}

/// How much of a chapter's first page its opening (title, sunk start) takes in a typical print
/// edition. Pages hold the same amount of text otherwise.
pub(crate) const CHAPTER_OPENING: f64 = 0.25;

/// Pages for each piece of text, (characters, whether it starts a chapter), when every piece
/// starts on a fresh page and a page holds the same amount of text, less [`CHAPTER_OPENING`] on
/// a chapter's first page: the fewest characters per page `c` with
/// `sum(max(1, ceil(n / c + opening))) <= pages`, then the pages left over go to the pieces whose
/// pages are fullest. `None` when there are fewer pages than pieces.
pub(crate) fn paginate(pieces: &[(f64, bool)], pages: u32) -> Option<Vec<u32>> {
    let count = |c: f64| -> Vec<u32> {
        pieces.iter().map(|&(n, chapter)| ((n / c + if chapter { CHAPTER_OPENING } else { 0.0 }).ceil() as u32).max(1)).collect()
    };
    if pieces.is_empty() || (pages as usize) < pieces.len() {
        return None;
    }
    let most = pieces.iter().map(|p| p.0).fold(0.0, f64::max);
    if most <= 0.0 {
        let mut k = vec![1; pieces.len()];
        *k.last_mut().expect("not empty") += pages - pieces.len() as u32;
        return Some(k);
    }
    // A huge c is one page each, which fits; find the smallest c that still fits.
    let (mut lo, mut hi) = (0.0, most * 1e9);
    let total = |c: f64| count(c).iter().sum::<u32>();
    for _ in 0..100 {
        let mid = (lo + hi) / 2.0;
        if mid <= 0.0 || total(mid) > pages {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    // Every c from there up to some largest one gives exactly `pages`: take the middle, away
    // from the edges where a piece is just about to need another page.
    let mut c = hi;
    if total(hi) == pages {
        let (mut lo2, mut hi2) = (hi, most * 1e9);
        for _ in 0..100 {
            let mid = (lo2 + hi2) / 2.0;
            if total(mid) == pages {
                lo2 = mid;
            } else {
                hi2 = mid;
            }
        }
        c = (hi + lo2) / 2.0;
    }
    let mut k = count(c);
    let mut left = pages - k.iter().sum::<u32>();
    while left > 0 {
        let fullest =
            (0..k.len()).max_by(|&a, &b| (pieces[a].0 / f64::from(k[a])).total_cmp(&(pieces[b].0 / f64::from(k[b])))).expect("not empty");
        k[fullest] += 1;
        left -= 1;
    }
    Some(k)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout() -> TextLayout {
        // A cover image (no text), then two documents of 1000 and 3000 characters; the second
        // file is twice as heavy in bytes per character.
        TextLayout {
            files: vec![
                LayoutFile { fragment: 1, start: 0.0, end: 0.1, chars: 0, base: String::new(), marks: vec![] },
                LayoutFile {
                    fragment: 2,
                    start: 0.1,
                    end: 0.3,
                    chars: 1000,
                    base: "body/".into(),
                    marks: vec![("h1".into(), 0), ("p".into(), 10)],
                },
                LayoutFile {
                    fragment: 3,
                    start: 0.3,
                    end: 1.0,
                    chars: 3000,
                    base: "body/div/".into(),
                    marks: vec![("h1".into(), 0), ("p[1]".into(), 20), ("p[2]".into(), 1500)],
                },
            ],
            breaks: vec![0, 1000],
        }
    }

    #[test]
    fn converts_between_text_positions_and_byte_fractions() {
        let l = layout();
        assert_eq!(l.total_chars(), 4000);
        assert_eq!(l.fraction_at(0.0), 0.1, "the start of the text, after the cover");
        assert!((l.fraction_at(500.0) - 0.2).abs() < 1e-12, "half of file 2");
        assert!((l.fraction_at(1000.0) - 0.3).abs() < 1e-12, "start of file 3");
        assert!((l.fraction_at(2500.0) - 0.65).abs() < 1e-12);
        assert_eq!(l.fraction_at(4000.0), 1.0);
        assert_eq!(l.chars_at(0.05), 0.0, "the cover counts as where the text starts");
        for at in [0.0, 1.0, 500.0, 999.0, 1000.0, 2500.0, 3999.0] {
            assert!((l.chars_at(l.fraction_at(at)) - at).abs() < 1e-6, "{at}");
        }
    }

    #[test]
    fn xpointers_name_the_paragraph_and_come_back() {
        let l = layout();
        assert_eq!(l.xpointer_at(0.0).unwrap(), "/body/DocFragment[2]/body/h1");
        assert_eq!(l.xpointer_at(600.0).unwrap(), "/body/DocFragment[2]/body/p");
        assert_eq!(l.xpointer_at(2600.0).unwrap(), "/body/DocFragment[3]/body/div/p[2]");
        assert_eq!(l.chars_of_xpointer("/body/DocFragment[3]/body/div/p[2]"), Some(2500.0));
        // KOReader's own forms: a text offset, [1] indexes, a pointer into an inline element.
        assert_eq!(l.chars_of_xpointer("/body/DocFragment[3]/body/div[1]/p[2]/text().40"), Some(2540.0));
        assert_eq!(l.chars_of_xpointer("/body/DocFragment[3]/body/div/p[2]/em/text().3"), Some(2500.0));
        assert_eq!(l.chars_of_xpointer("/body/DocFragment[3]/body/div/p[1]/text().99999"), Some(2500.0), "clamped to the paragraph");
        assert_eq!(l.chars_of_xpointer("/body/DocFragment[3]/body/div"), Some(1000.0), "a container: its first paragraph");
        assert_eq!(l.chars_of_xpointer("/body/DocFragment[3]"), Some(1000.0));
        assert_eq!(l.chars_of_xpointer("/body/DocFragment[9]/body/p"), None, "not in this book");
        // Unmarked elements: the mark before them, or nothing when they cannot be ordered.
        assert_eq!(l.chars_of_xpointer("/body/DocFragment[3]/body/div/p[3]/text().5"), Some(2500.0), "after p[2]");
        assert_eq!(l.chars_of_xpointer("/body/DocFragment[3]/body/div/blockquote/p"), None, "a different element: unknown order");
        assert_eq!(l.chars_of_xpointer("12"), None, "a page number");
        assert_eq!(l.chars_of_xpointer(""), None);
    }

    /// Short paragraphs (dialogue) share a mark with the one before; an xpointer to any of them,
    /// as KOReader or the web reader report it, must land there, not at the chapter's start.
    #[test]
    fn short_unmarked_paragraphs_resolve_to_the_mark_before_them() {
        use crate::epub::tests::{Doc, build_epub_docs};
        let lines: String = (1..=60).map(|n| format!("<p>Line {n}: \u{201c}Yes,\u{201d} she said.</p>")).collect();
        let epub = build_epub_docs(&[Doc { title: "Chapter 1".into(), body: format!("<div>{lines}</div>"), linear: true }]);
        let l = crate::epub::layout(&epub).unwrap();
        let f = &l.files[0];
        assert!(f.marks.len() < 30, "most short lines have no mark of their own: {}", f.marks.len());
        assert_eq!(l.chars_of_xpointer("/body/DocFragment[1]/body/div/p[1]"), Some(0.0), "the line after the heading: the heading's mark");
        for n in [10, 37, 60] {
            for xp in [
                format!("/body/DocFragment[1]/body/div/p[{n}]"),
                format!("/body/DocFragment[1]/body/div/p[{n}]/text().3"),
                format!("/body/DocFragment[1]/body/div/p[{n}]/span[2]/text().0"),
            ] {
                let at = l.chars_of_xpointer(&xp).unwrap();
                // Where line n really starts: the heading, then each line and the gap after it.
                let line = |k: usize| format!("Line {k}: \u{201c}Yes,\u{201d} she said.").chars().count() + 1;
                let truth = ("Chapter 1".len() + 1 + (1..n).map(line).sum::<usize>()) as f64;
                assert!(at <= truth && truth - at < 130.0, "{xp}: {at}, the line starts at {truth}");
            }
        }
    }

    #[test]
    fn paginates_with_every_piece_on_a_fresh_page() {
        let plain = |n: &[f64]| n.iter().map(|&n| (n, false)).collect::<Vec<_>>();
        // 10.2 pages of text: 3 + 4 + 1 + 3 pages with each piece starting a page.
        assert_eq!(paginate(&plain(&[2.5, 3.2, 0.5, 3.0]), 11), Some(vec![3, 4, 1, 3]));
        assert_eq!(paginate(&plain(&[2.5, 3.2, 0.5, 3.0]), 4), Some(vec![1, 1, 1, 1]));
        assert_eq!(paginate(&plain(&[2.5, 3.2, 0.5, 3.0]), 3), None);
        assert_eq!(paginate(&plain(&[1.0]), 7), Some(vec![7]));
        let k = paginate(&plain(&[100.0, 100.0, 1.0]), 30).unwrap();
        assert_eq!(k.iter().sum::<u32>(), 30);
        assert_eq!(k[2], 1, "a short piece still gets its own page, and only one");
        assert!(k[0].abs_diff(k[1]) <= 1);
        assert_eq!(paginate(&plain(&[0.0, 0.0]), 3), Some(vec![1, 2]));
        // A chapter's opening takes part of its first page: 2.9 pages of text need 4.
        assert_eq!(paginate(&[(2.9, true), (2.9, false)], 7), Some(vec![4, 3]));
    }

    #[test]
    fn saved_layouts_round_trip() {
        let l = layout();
        let json = serde_json::to_string(&l).unwrap();
        assert!(!json.contains(r#""marks":[]"#), "empty fields are left out: {json}");
        assert_eq!(serde_json::from_str::<TextLayout>(&json).unwrap(), l);
    }
}
