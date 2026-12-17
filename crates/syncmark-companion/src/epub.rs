//! Reading an EPUB's table of contents and placing each entry as a fraction of the book's text,
//! so a paper edition's story pages can be lined up with the ebook's story (see [`crate::book`]).
//!
//! Positions are measured in bytes of the spine documents, as foliate-js (BookOrbit's web
//! reader) does: a chapter starts where its file starts. Measuring visible text instead put chapter
//! starts up to a third of a chapter early in that reader. Other readers measure position in
//! slightly different ways, so treat positions as estimates.

use std::collections::HashMap;
use std::io::{Cursor, Read};

use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};

/// One table-of-contents entry and where it sits in the book.
#[derive(Clone, Debug, PartialEq)]
pub struct OutlineEntry {
    pub title: String,
    /// Nesting level in the table of contents, 0 for top level.
    pub depth: u8,
    /// Where the entry starts, 0..1.
    pub start: f64,
    /// Where it ends: the start of the next entry at the same or a shallower level, or 1.0.
    pub end: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Outline {
    pub entries: Vec<OutlineEntry>,
    /// Best guess at the first story chapter (skipping cover, contents, foreword, ...).
    pub suggested_first: usize,
    /// Best guess at the last story chapter (before notes, appendix, acknowledgements, ...).
    pub suggested_last: usize,
}

#[derive(Debug, thiserror::Error)]
pub enum EpubError {
    #[error("not a readable EPUB: {0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("EPUB is missing {0}")]
    Missing(String),
    #[error("could not read {0}: {1}")]
    Read(String, std::io::Error),
    #[error("EPUB has no table of contents")]
    NoToc,
}

pub fn outline(epub: &[u8]) -> Result<Outline, EpubError> {
    let mut zip = zip::ZipArchive::new(Cursor::new(epub))?;
    let container = read(&mut zip, "META-INF/container.xml")?;
    let opf_path = first_attr(&container, "rootfile", "full-path").ok_or_else(|| EpubError::Missing("rootfile".into()))?;
    let opf_dir = parent_dir(&opf_path);
    let opf = read(&mut zip, &opf_path)?;
    let package = parse_opf(&opf);

    // Text length of every spine document, and where each starts along the spine.
    let mut spine_text: Vec<(String, String)> = Vec::new(); // (path, raw xhtml)
    for idref in &package.spine {
        let Some(item) = package.manifest.get(idref) else { continue };
        let path = join(&opf_dir, &item.href);
        if let Ok(raw) = read(&mut zip, &path) {
            spine_text.push((path, raw));
        }
    }
    let lengths: Vec<usize> = spine_text.iter().map(|(_, raw)| raw.len()).collect();
    let total: usize = lengths.iter().sum::<usize>().max(1);
    let mut starts = HashMap::new();
    let mut acc = 0usize;
    for ((path, _), len) in spine_text.iter().zip(&lengths) {
        starts.insert(path.clone(), acc);
        acc += len;
    }
    let position = |href_path: &str, fragment: Option<&str>| -> Option<f64> {
        let base = *starts.get(href_path)?;
        let within = match fragment {
            Some(id) => spine_text.iter().find(|(p, _)| p == href_path).map_or(0, |(_, raw)| bytes_before_id(raw, id)),
            None => 0,
        };
        Some((base + within) as f64 / total as f64)
    };

    // Table of contents: EPUB 3 nav document, else EPUB 2 NCX.
    let toc: Vec<(String, u8, String)> =
        if let Some(nav) = package.manifest.values().find(|i| i.properties.split_whitespace().any(|p| p == "nav")) {
            let nav_path = join(&opf_dir, &nav.href);
            let raw = read(&mut zip, &nav_path)?;
            parse_nav(&raw).into_iter().map(|(t, d, href)| (t, d, join(&parent_dir(&nav_path), &href))).collect()
        } else if let Some(ncx) = package.toc_id.as_ref().and_then(|id| package.manifest.get(id)) {
            let ncx_path = join(&opf_dir, &ncx.href);
            let raw = read(&mut zip, &ncx_path)?;
            parse_ncx(&raw).into_iter().map(|(t, d, href)| (t, d, join(&parent_dir(&ncx_path), &href))).collect()
        } else {
            Vec::new()
        };

    let mut entries: Vec<OutlineEntry> = toc
        .into_iter()
        .filter_map(|(title, depth, target)| {
            let (path, fragment) = match target.split_once('#') {
                Some((p, f)) => (p.to_owned(), Some(f.to_owned())),
                None => (target, None),
            };
            let start = position(&path, fragment.as_deref())?;
            Some(OutlineEntry { title, depth, start, end: 1.0 })
        })
        .collect();
    if entries.is_empty() {
        return Err(EpubError::NoToc);
    }
    entries.sort_by(|a, b| a.start.total_cmp(&b.start));
    for i in 0..entries.len() {
        let depth = entries[i].depth;
        let start = entries[i].start;
        entries[i].end = entries[i + 1..].iter().find(|e| e.depth <= depth && e.start > start).map_or(1.0, |e| e.start);
    }

    let suggested_first = entries.iter().position(|e| !is_front_matter(&e.title)).unwrap_or(0);
    let suggested_last = entries
        .iter()
        .enumerate()
        .rev()
        .find(|(i, e)| *i >= suggested_first && !is_back_matter(&e.title))
        .map_or(entries.len() - 1, |(i, _)| i);
    Ok(Outline { entries, suggested_first, suggested_last })
}

fn is_front_matter(title: &str) -> bool {
    const FRONT: &[&str] = &[
        "cover",
        "title page",
        "copyright",
        "contents",
        "dedication",
        "epigraph",
        "foreword",
        "preface",
        "introduction",
        "praise",
        "also by",
        "map",
        "half title",
        "frontispiece",
        "author's note",
        "note on",
    ];
    let t = title.to_lowercase();
    FRONT.iter().any(|f| t.contains(f))
}

fn is_back_matter(title: &str) -> bool {
    const BACK: &[&str] = &[
        "acknowledg",
        "notes",
        "appendix",
        "about the author",
        "index",
        "glossary",
        "bibliograph",
        "afterword",
        "also by",
        "reading group",
        "discussion",
        "excerpt",
        "preview",
        "copyright",
        "credits",
        "further reading",
        "sources",
    ];
    let t = title.to_lowercase();
    BACK.iter().any(|b| t.contains(b))
}

struct Item {
    href: String,
    properties: String,
}

struct Package {
    manifest: HashMap<String, Item>,
    spine: Vec<String>,
    toc_id: Option<String>,
}

fn read(zip: &mut zip::ZipArchive<Cursor<&[u8]>>, path: &str) -> Result<String, EpubError> {
    let mut file = zip.by_name(path).map_err(|_| EpubError::Missing(path.to_owned()))?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).map_err(|e| EpubError::Read(path.to_owned(), e))?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

fn attr(e: &BytesStart<'_>, name: &str) -> Option<String> {
    e.attributes().flatten().find(|a| a.key.local_name().as_ref() == name).map(|a| unescape(&a.value))
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = bytes.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok());
        if let (b'%', Some(b)) = (bytes[i], hex) {
            out.push(b);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn first_attr(xml: &str, element: &str, name: &str) -> Option<String> {
    let mut reader = Reader::from_str(xml);
    loop {
        match reader.read_event() {
            Ok(Event::Start(e) | Event::Empty(e)) if e.local_name().as_ref() == element => return attr(&e, name),
            Ok(Event::Eof) | Err(_) => return None,
            _ => {}
        }
    }
}

fn parse_opf(xml: &str) -> Package {
    let mut reader = Reader::from_str(xml);
    let mut package = Package { manifest: HashMap::new(), spine: Vec::new(), toc_id: None };
    loop {
        match reader.read_event() {
            Ok(Event::Start(e) | Event::Empty(e)) => match e.local_name().as_ref() {
                "item" => {
                    if let (Some(id), Some(href)) = (attr(&e, "id"), attr(&e, "href")) {
                        let properties = attr(&e, "properties").unwrap_or_default();
                        package.manifest.insert(id, Item { href: percent_decode(&href), properties });
                    }
                }
                "itemref" => package.spine.extend(attr(&e, "idref")),
                "spine" => package.toc_id = attr(&e, "toc"),
                _ => {}
            },
            Ok(Event::Eof) | Err(_) => return package,
            _ => {}
        }
    }
}

/// EPUB 3 nav: the `<nav epub:type="toc">` list, flattened with depths.
fn parse_nav(xml: &str) -> Vec<(String, u8, String)> {
    let mut reader = Reader::from_str(xml);
    let mut out = Vec::new();
    let (mut in_toc, mut nav_depth, mut ol_depth) = (false, 0u32, 0u8);
    let mut link: Option<(String, String)> = None; // (href, title so far)
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => match e.local_name().as_ref() {
                "nav" => {
                    nav_depth += 1;
                    if attr(&e, "type").is_some_and(|t| t.split_whitespace().any(|v| v == "toc")) {
                        in_toc = true;
                    }
                }
                "ol" if in_toc => ol_depth += 1,
                "a" if in_toc => link = attr(&e, "href").map(|h| (percent_decode(&h), String::new())),
                _ => {}
            },
            Ok(Event::End(e)) => match e.local_name().as_ref() {
                "nav" => {
                    nav_depth = nav_depth.saturating_sub(1);
                    if nav_depth == 0 {
                        in_toc = false;
                    }
                }
                "ol" if in_toc => ol_depth = ol_depth.saturating_sub(1),
                "a" => {
                    if let Some((href, title)) = link.take() {
                        out.push((collapse(&title), ol_depth.saturating_sub(1), href));
                    }
                }
                _ => {}
            },
            Ok(Event::Text(t)) => {
                if let Some((_, title)) = link.as_mut() {
                    title.push_str(&t);
                }
            }
            Ok(Event::Eof) | Err(_) => return out,
            _ => {}
        }
    }
}

/// EPUB 2 NCX: navPoints with their labels and content targets.
fn parse_ncx(xml: &str) -> Vec<(String, u8, String)> {
    let mut reader = Reader::from_str(xml);
    let mut out = Vec::new();
    let mut depth = 0u8;
    let mut label: Option<String> = None;
    let mut in_text = false;
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => match e.local_name().as_ref() {
                "navPoint" => {
                    depth += 1;
                    label = Some(String::new());
                }
                "text" => in_text = true,
                _ => {}
            },
            Ok(Event::Empty(e)) if e.local_name().as_ref() == "content" => {
                if let (Some(src), Some(title)) = (attr(&e, "src"), label.take()) {
                    out.push((collapse(&title), depth.saturating_sub(1), percent_decode(&src)));
                }
            }
            Ok(Event::End(e)) => match e.local_name().as_ref() {
                "navPoint" => depth = depth.saturating_sub(1),
                "text" => in_text = false,
                _ => {}
            },
            Ok(Event::Text(t)) if in_text => {
                if let Some(l) = label.as_mut() {
                    l.push_str(&t);
                }
            }
            Ok(Event::Eof) | Err(_) => return out,
            _ => {}
        }
    }
}

fn collapse(s: &str) -> String {
    unescape(&s.split_whitespace().collect::<Vec<_>>().join(" "))
}

/// Bytes of the document before the element with `id`: 0 when no text comes before it (a
/// heading at the top of a chapter) or it is not found.
fn bytes_before_id(raw: &str, id: &str) -> usize {
    let body_at = raw.find("<body").unwrap_or(0);
    let needle_dq = format!("id=\"{id}\"");
    let needle_sq = format!("id='{id}'");
    let Some(at) = raw.find(&needle_dq).or_else(|| raw.find(&needle_sq)) else { return 0 };
    let tag_start = raw[..at].rfind('<').unwrap_or(at);
    if tag_start <= body_at || visible_chars(&raw[body_at..tag_start]) == 0 { 0 } else { tag_start }
}

fn visible_chars(s: &str) -> usize {
    let mut count = 0;
    let mut in_tag = false;
    for c in s.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            c if !in_tag && !c.is_whitespace() => count += 1,
            _ => {}
        }
    }
    count
}

fn parent_dir(path: &str) -> String {
    path.rfind('/').map_or(String::new(), |i| path[..=i].to_owned())
}

/// Resolve `href` relative to `dir` (which ends in '/' or is empty), handling `./` and `../`.
fn join(dir: &str, href: &str) -> String {
    let mut parts: Vec<&str> = dir.split('/').filter(|p| !p.is_empty()).collect();
    for part in href.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    parts.join("/")
}

#[cfg(test)]
pub(crate) mod tests {
    use std::io::Write;

    use super::*;

    /// Build an EPUB 3 from (toc title, paragraphs) sections, each its own spine document.
    pub(crate) fn build_epub(sections: &[(&str, usize)]) -> Vec<u8> {
        let mut buf = Cursor::new(Vec::new());
        let mut zip = zip::ZipWriter::new(&mut buf);
        let stored = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        zip.start_file("mimetype", stored).unwrap();
        zip.write_all(b"application/epub+zip").unwrap();
        zip.start_file("META-INF/container.xml", stored).unwrap();
        zip.write_all(br#"<?xml version="1.0"?><container xmlns="urn:oasis:names:tc:opendocument:xmlns:container" version="1.0"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#).unwrap();
        let (mut manifest, mut spine, mut nav) = (String::new(), String::new(), String::new());
        for (i, (title, paragraphs)) in sections.iter().enumerate() {
            let name = format!("text/s{i:02}.xhtml");
            zip.start_file(format!("OEBPS/{name}"), stored).unwrap();
            let body: String = (0..*paragraphs).map(|p| format!("<p>{title} paragraph {p} with some words.</p>")).collect();
            write!(zip, r#"<?xml version="1.0"?><html xmlns="http://www.w3.org/1999/xhtml"><head><title>{title}</title></head><body><h1 id="h">{title}</h1>{body}</body></html>"#).unwrap();
            manifest += &format!(r#"<item id="s{i}" href="{name}" media-type="application/xhtml+xml"/>"#);
            spine += &format!(r#"<itemref idref="s{i}"/>"#);
            nav += &format!(r#"<li><a href="../{name}#h">{title}</a></li>"#);
        }
        zip.start_file("OEBPS/nav/nav.xhtml", stored).unwrap();
        write!(zip, r#"<?xml version="1.0"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><body><nav epub:type="toc"><ol>{nav}</ol></nav></body></html>"#).unwrap();
        zip.start_file("OEBPS/content.opf", stored).unwrap();
        write!(zip, r#"<?xml version="1.0"?><package xmlns="http://www.idpf.org/2007/opf" version="3.0"><manifest><item id="nav" href="nav/nav.xhtml" properties="nav" media-type="application/xhtml+xml"/>{manifest}</manifest><spine>{spine}</spine></package>"#).unwrap();
        zip.finish().unwrap();
        buf.into_inner()
    }

    #[test]
    fn places_entries_by_file_size_and_guesses_the_story() {
        // Front matter 1+4, story 3×10, back matter 8+2 paragraphs: story spans 5/45 .. 35/45.
        let epub = build_epub(&[
            ("Title Page", 1),
            ("Foreword", 4),
            ("Chapter 1", 10),
            ("Chapter 2", 10),
            ("Chapter 3", 10),
            ("Notes", 8),
            ("Appendix", 2),
        ]);
        let o = outline(&epub).unwrap();
        assert_eq!(o.entries.len(), 7);
        assert_eq!(o.entries[o.suggested_first].title, "Chapter 1");
        assert_eq!(o.entries[o.suggested_last].title, "Chapter 3");
        let first = &o.entries[o.suggested_first];
        let last = &o.entries[o.suggested_last];
        // Expected positions from the size of each section's file, as foliate-js measures.
        let mut zip = zip::ZipArchive::new(Cursor::new(&epub[..])).unwrap();
        let sizes: Vec<usize> = (0..7).map(|i| zip.by_name(&format!("OEBPS/text/s{i:02}.xhtml")).unwrap().size() as usize).collect();
        let total: usize = sizes.iter().sum();
        let at = |i: usize| sizes[..i].iter().sum::<usize>() as f64 / total as f64;
        assert!((first.start - at(2)).abs() < 1e-9, "{first:?}");
        assert!((last.end - at(5)).abs() < 1e-9, "{last:?}");
        assert!(o.entries.windows(2).all(|w| w[0].start < w[1].start && (w[0].end - w[1].start).abs() < 1e-9));
    }

    #[test]
    fn a_fragment_after_text_starts_where_its_tag_is() {
        let raw = r#"<html><body><h1 id="a">One</h1><p>text</p><h2 id="b">Two</h2></body></html>"#;
        assert_eq!(bytes_before_id(raw, "a"), 0, "nothing before it: the file's start");
        assert_eq!(bytes_before_id(raw, "b"), raw.find("<h2").unwrap());
        assert_eq!(bytes_before_id(raw, "missing"), 0);
    }

    #[test]
    fn joins_relative_paths() {
        assert_eq!(join("OEBPS/nav/", "../text/a.xhtml"), "OEBPS/text/a.xhtml");
        assert_eq!(join("", "a.xhtml"), "a.xhtml");
        assert_eq!(join("OEBPS/", "./b%20c.xhtml"), "OEBPS/b%20c.xhtml");
        assert_eq!(percent_decode("b%20c.xhtml"), "b c.xhtml");
    }

    #[test]
    fn rejects_non_epub() {
        assert!(outline(b"not a zip").is_err());
    }
}
