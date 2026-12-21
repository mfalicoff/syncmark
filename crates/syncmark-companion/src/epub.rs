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

use crate::layout::{LayoutFile, TextLayout};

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
    #[error("EPUB has no text")]
    NoText,
}

/// A spine document: its 1-based place in the spine (KOReader's `DocFragment[n]`), zip path,
/// contents, and size as foliate-js counts it (0 for `linear="no"` documents, which it skips).
struct SpineDoc {
    fragment: u32,
    path: String,
    raw: String,
    size: usize,
}

struct Ebook {
    docs: Vec<SpineDoc>,
    /// Table of contents: (title, depth, zip path with an optional `#fragment`).
    toc: Vec<(String, u8, String)>,
}

impl Ebook {
    fn open(epub: &[u8]) -> Result<Self, EpubError> {
        let mut zip = zip::ZipArchive::new(Cursor::new(epub))?;
        let container = read(&mut zip, "META-INF/container.xml")?;
        let opf_path = first_attr(&container, "rootfile", "full-path").ok_or_else(|| EpubError::Missing("rootfile".into()))?;
        let opf_dir = parent_dir(&opf_path);
        let opf = read(&mut zip, &opf_path)?;
        let package = parse_opf(&opf);

        let mut docs = Vec::new();
        for (n, (idref, linear)) in package.spine.iter().enumerate() {
            let Some(item) = package.manifest.get(idref) else { continue };
            let path = join(&opf_dir, &item.href);
            if let Ok(raw) = read(&mut zip, &path) {
                let size = if *linear { raw.len() } else { 0 };
                docs.push(SpineDoc { fragment: n as u32 + 1, path, raw, size });
            }
        }

        // EPUB 3 nav document, else EPUB 2 NCX.
        let toc = if let Some(nav) = package.manifest.values().find(|i| i.properties.split_whitespace().any(|p| p == "nav")) {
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
        Ok(Self { docs, toc })
    }

    /// Where each document starts, in bytes, and the total.
    fn byte_starts(&self) -> (Vec<usize>, usize) {
        let mut acc = 0;
        let starts = self
            .docs
            .iter()
            .map(|d| {
                let start = acc;
                acc += d.size;
                start
            })
            .collect();
        (starts, acc.max(1))
    }
}

fn split_target(target: &str) -> (&str, Option<&str>) {
    match target.split_once('#') {
        Some((p, f)) => (p, Some(f)),
        None => (target, None),
    }
}

pub fn outline(epub: &[u8]) -> Result<Outline, EpubError> {
    let book = Ebook::open(epub)?;
    let (starts, total) = book.byte_starts();
    let position = |href_path: &str, fragment: Option<&str>| -> Option<f64> {
        let i = book.docs.iter().position(|d| d.path == href_path)?;
        let doc = &book.docs[i];
        let within = match fragment {
            Some(id) if doc.size > 0 => bytes_before_id(&doc.raw, id),
            _ => 0,
        };
        Some((starts[i] + within) as f64 / total as f64)
    };

    let mut entries: Vec<OutlineEntry> = book
        .toc
        .iter()
        .filter_map(|(title, depth, target)| {
            let (path, fragment) = split_target(target);
            let start = position(path, fragment)?;
            Some(OutlineEntry { title: title.clone(), depth: *depth, start, end: 1.0 })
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

/// The book's text measured for page mapping (see [`crate::layout`]): characters and paragraph
/// starts of every spine document, placed in bytes as foliate-js does, and chapter starts from the
/// table of contents (top-level entries, and any entry that starts a document).
pub fn layout(epub: &[u8]) -> Result<TextLayout, EpubError> {
    let book = Ebook::open(epub)?;
    let (starts, total) = book.byte_starts();
    let mut files = Vec::with_capacity(book.docs.len());
    let mut ids = Vec::with_capacity(book.docs.len());
    let mut char_starts = Vec::with_capacity(book.docs.len());
    // A non-linear document (a pop-up note) is outside the reading order, as in foliate-js.
    let mut texts: Vec<DocText> =
        book.docs.iter().map(|doc| if doc.size > 0 { parse_text(&doc.raw, MIN_MARK_GAP) } else { DocText::default() }).collect();
    // A document that could not be read to its end would undercount every page after it:
    // estimate its text from its size, at the rest of the book's characters per byte.
    let (read_chars, read_bytes) =
        texts.iter().zip(&book.docs).filter(|(t, _)| t.complete).fold((0u64, 0usize), |(c, b), (t, d)| (c + t.chars, b + d.size));
    let per_byte = if read_bytes > 0 && read_chars > 0 { read_chars as f64 / read_bytes as f64 } else { DEFAULT_CHARS_PER_BYTE };
    for (text, doc) in texts.iter_mut().zip(&book.docs) {
        if !text.complete {
            text.chars = text.chars.max((doc.size as f64 * per_byte).round() as u64);
        }
    }
    let mut acc = 0u64;
    for ((doc, start), text) in book.docs.iter().zip(&starts).zip(texts) {
        let (base, marks) = compact(text.marks);
        char_starts.push(acc);
        acc += text.chars;
        files.push(LayoutFile {
            fragment: doc.fragment,
            start: *start as f64 / total as f64,
            end: (start + doc.size) as f64 / total as f64,
            chars: text.chars,
            base,
            marks,
        });
        ids.push(text.ids);
    }
    if acc == 0 {
        return Err(EpubError::NoText);
    }
    let mut breaks: Vec<u64> = book
        .toc
        .iter()
        .filter_map(|(_, depth, target)| {
            let (path, fragment) = split_target(target);
            let i = book.docs.iter().position(|d| d.path == path)?;
            let within = fragment.and_then(|id| ids[i].get(id).copied()).unwrap_or(0);
            (*depth == 0 || within == 0).then_some(char_starts[i] + within)
        })
        .collect();
    breaks.sort_unstable();
    breaks.dedup();
    Ok(TextLayout { files, breaks })
}

/// Splits the paths' common leading steps off into a base.
fn compact(marks: Vec<(String, u64)>) -> (String, Vec<(String, u64)>) {
    let Some((first, _)) = marks.first() else { return (String::new(), marks) };
    let mut base_len = 0;
    for (i, _) in first.match_indices('/') {
        let prefix = &first[..=i];
        if marks.iter().all(|(p, _)| p.starts_with(prefix)) {
            base_len = i + 1;
        } else {
            break;
        }
    }
    let base = first[..base_len].to_owned();
    (base, marks.into_iter().map(|(p, at)| (p[base_len..].to_owned(), at)).collect())
}

#[derive(Default)]
struct DocText {
    /// Whether the document was read to its end (if not, `chars` counts only what was read).
    complete: bool,
    chars: u64,
    /// (element path from `body`, crengine style; characters before it)
    marks: Vec<(String, u64)>,
    /// Characters before each element with an `id`.
    ids: HashMap<String, u64>,
}

/// Elements that sit inside a line of text; any other element starts a block.
const INLINE: &[&str] = &[
    "a", "abbr", "b", "bdi", "bdo", "big", "br", "cite", "code", "del", "dfn", "em", "font", "i", "img", "ins", "kbd", "mark", "q", "rp",
    "rt", "ruby", "s", "samp", "small", "span", "strike", "strong", "sub", "sup", "time", "tt", "u", "var", "wbr",
];

/// Characters per byte of XHTML when no document of the book could be read (typical of ebooks).
const DEFAULT_CHARS_PER_BYTE: f64 = 0.6;

/// HTML elements that never have content, so `<br>` needs no `</br>`.
const VOID: &[&str] = &["area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source", "track", "wbr"];

/// Paragraphs closer together than this share a mark (keeps the saved layout small).
const MIN_MARK_GAP: u64 = 120;

/// Visible text of a spine document's body: characters (whitespace runs, and the gap between
/// blocks, count as one), and where each paragraph starts, named by the element path KOReader
/// puts in an xpointer (`body/div/p[3]`: element steps, 1-based among same-name siblings, with
/// the index only when there is more than one).
fn parse_text(xml: &str, min_mark_gap: u64) -> DocText {
    struct El {
        name: String,
        parent: Option<usize>,
        index: u32,
    }
    let mut els: Vec<El> = Vec::new();
    let mut siblings: HashMap<(Option<usize>, String), u32> = HashMap::new();
    let mut stack: Vec<usize> = Vec::new();
    let mut body_level: Option<usize> = None;
    let mut out = DocText::default();
    let mut runs: Vec<(usize, u64)> = Vec::new(); // (block element, characters before)
    let (mut space_pending, mut after_space) = (false, true);

    // Ebooks are not always well-formed XHTML: unclosed <br>, bare &, mismatched end tags.
    let mut reader = Reader::from_str(xml);
    let config = reader.config_mut();
    config.check_end_names = false;
    config.allow_dangling_amp = true;
    config.allow_unmatched_ends = true;
    let (mut errors, mut last_error_at) = (0, None);
    loop {
        let event = match reader.read_event() {
            Ok(Event::Eof) => {
                out.complete = true;
                break;
            }
            Ok(e) => e,
            Err(_) => {
                // Skip past what could not be parsed, unless the reader is stuck.
                let at = reader.buffer_position();
                errors += 1;
                if at as usize >= xml.len() || errors > 100 || last_error_at == Some(at) {
                    // Complete only if what could not be read is a scrap at the very end (an
                    // unclosed comment or tag earlier on swallows the rest of the text).
                    out.complete = at as usize >= xml.len() && xml.len() - (reader.error_position() as usize).min(xml.len()) < 200;
                    break;
                }
                last_error_at = Some(at);
                continue;
            }
        };
        let in_body = body_level.is_some_and(|l| stack.len() >= l);
        let void = matches!(&event, Event::Start(e) if VOID.contains(&e.local_name().as_ref().to_ascii_lowercase().as_str()));
        let empty = matches!(event, Event::Empty(_)) || void;
        match event {
            Event::Start(e) | Event::Empty(e) => {
                let name = e.local_name().as_ref().to_ascii_lowercase();
                let parent = stack.last().copied();
                let index = {
                    let n = siblings.entry((parent, name.clone())).or_insert(0);
                    *n += 1;
                    *n
                };
                let inline = INLINE.contains(&name.as_str());
                if (!inline || name == "br") && !after_space {
                    space_pending = true;
                    after_space = true;
                }
                if in_body && let Some(id) = attr(&e, "id") {
                    out.ids.entry(id).or_insert(out.chars + u64::from(space_pending));
                }
                els.push(El { name: name.clone(), parent, index });
                if !empty {
                    stack.push(els.len() - 1);
                    if name == "body" && body_level.is_none() {
                        body_level = Some(stack.len());
                    }
                }
            }
            Event::End(e) => {
                // Close the nearest open element of that name (and any left open inside it);
                // an end tag nothing matches (</br>, a stray </p>) is ignored.
                let name = e.local_name().as_ref().to_ascii_lowercase();
                if let Some(at) = stack.iter().rposition(|&i| els[i].name == name) {
                    if body_level.is_some_and(|l| l > at) && body_level != Some(usize::MAX) {
                        body_level = Some(usize::MAX);
                    }
                    stack.truncate(at);
                }
            }
            Event::Text(_) | Event::CData(_) | Event::GeneralRef(_) if in_body => {
                let visible: Vec<bool> = match &event {
                    Event::Text(t) => t.chars().map(|c| !c.is_whitespace()).collect(),
                    Event::CData(t) => t.chars().map(|c| !c.is_whitespace()).collect(),
                    // An entity: one character, a space for the non-breaking ones.
                    Event::GeneralRef(r) => vec![!matches!(&**r, "nbsp" | "#160" | "#xa0" | "#xA0" | "#32" | "#x20")],
                    _ => vec![],
                };
                for v in visible {
                    if !v {
                        if !after_space {
                            space_pending = true;
                            after_space = true;
                        }
                        continue;
                    }
                    if space_pending {
                        out.chars += 1;
                        space_pending = false;
                    }
                    if after_space || runs.is_empty() {
                        // The nearest enclosing block.
                        let block = stack.iter().rev().copied().find(|&i| !INLINE.contains(&els[i].name.as_str()));
                        if let Some(block) = block
                            && runs.last().is_none_or(|&(b, _)| b != block)
                        {
                            runs.push((block, out.chars));
                        }
                    }
                    out.chars += 1;
                    after_space = false;
                }
            }
            _ => {}
        }
    }

    let path = |mut i: usize| -> String {
        let mut steps = Vec::new();
        while let Some(parent) = els[i].parent {
            let el = &els[i];
            let many = siblings.get(&(el.parent, el.name.clone())).is_some_and(|&n| n > 1);
            steps.push(if many { format!("{}[{}]", el.name, el.index) } else { el.name.clone() });
            i = parent;
        }
        steps.reverse();
        steps.join("/")
    };
    for (block, at) in runs {
        if out.marks.last().is_some_and(|(_, last)| at < last + min_mark_gap) {
            continue;
        }
        out.marks.push((path(block), at));
    }
    out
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
    /// (idref, linear)
    spine: Vec<(String, bool)>,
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
                "itemref" => {
                    let linear = attr(&e, "linear").is_none_or(|l| l.trim() != "no");
                    package.spine.extend(attr(&e, "idref").map(|id| (id, linear)));
                }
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
            Ok(Event::GeneralRef(r)) => {
                if let Some((_, title)) = link.as_mut() {
                    title.push_str(&resolve_ref(&r));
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
            Ok(Event::GeneralRef(r)) if in_text => {
                if let Some(l) = label.as_mut() {
                    l.push_str(&resolve_ref(&r));
                }
            }
            Ok(Event::Eof) | Err(_) => return out,
            _ => {}
        }
    }
}

/// The text of an entity or character reference (quick-xml reports them apart from the text).
fn resolve_ref(name: &str) -> String {
    let code = match name.strip_prefix('#') {
        Some(n) => match n.strip_prefix(['x', 'X']) {
            Some(hex) => u32::from_str_radix(hex, 16).ok(),
            None => n.parse().ok(),
        },
        None => None,
    };
    if let Some(c) = code.and_then(char::from_u32) {
        return c.to_string();
    }
    match name {
        "amp" => "&",
        "lt" => "<",
        "gt" => ">",
        "quot" => "\"",
        "apos" => "'",
        "nbsp" => " ",
        _ => "",
    }
    .to_owned()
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
        let docs: Vec<Doc> = sections
            .iter()
            .map(|(title, paragraphs)| Doc {
                title: title.to_string(),
                body: (0..*paragraphs).map(|p| format!("<p>{title} paragraph {p} with some words.</p>")).collect(),
                linear: true,
            })
            .collect();
        build_epub_docs(&docs)
    }

    /// A spine document: its table-of-contents title (also its `<h1 id="h">`) and body.
    pub(crate) struct Doc {
        pub title: String,
        pub body: String,
        pub linear: bool,
    }

    pub(crate) fn build_epub_docs(docs: &[Doc]) -> Vec<u8> {
        let mut buf = Cursor::new(Vec::new());
        let mut zip = zip::ZipWriter::new(&mut buf);
        let stored = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        zip.start_file("mimetype", stored).unwrap();
        zip.write_all(b"application/epub+zip").unwrap();
        zip.start_file("META-INF/container.xml", stored).unwrap();
        zip.write_all(br#"<?xml version="1.0"?><container xmlns="urn:oasis:names:tc:opendocument:xmlns:container" version="1.0"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#).unwrap();
        let (mut manifest, mut spine, mut nav) = (String::new(), String::new(), String::new());
        for (i, Doc { title, body, linear }) in docs.iter().enumerate() {
            let name = format!("text/s{i:03}.xhtml");
            zip.start_file(format!("OEBPS/{name}"), stored).unwrap();
            write!(zip, r#"<?xml version="1.0"?><html xmlns="http://www.w3.org/1999/xhtml"><head><title>{title}</title></head><body><h1 id="h">{title}</h1>{body}</body></html>"#).unwrap();
            manifest += &format!(r#"<item id="s{i}" href="{name}" media-type="application/xhtml+xml"/>"#);
            spine += &format!(r#"<itemref idref="s{i}"{}/>"#, if *linear { "" } else { r#" linear="no""# });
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
        let sizes: Vec<usize> = (0..7).map(|i| zip.by_name(&format!("OEBPS/text/s{i:03}.xhtml")).unwrap().size() as usize).collect();
        let total: usize = sizes.iter().sum();
        let at = |i: usize| sizes[..i].iter().sum::<usize>() as f64 / total as f64;
        assert!((first.start - at(2)).abs() < 1e-9, "{first:?}");
        assert!((last.end - at(5)).abs() < 1e-9, "{last:?}");
        assert!(o.entries.windows(2).all(|w| w[0].start < w[1].start && (w[0].end - w[1].start).abs() < 1e-9));
    }

    #[test]
    fn measures_text_and_names_paragraphs_as_koreader_does() {
        let xml = r#"<?xml version="1.0"?><html xmlns="http://www.w3.org/1999/xhtml"><head><title>Not counted</title></head>
            <body><div class="c"><h1 id="h">Title &amp; more</h1>
              <div><p>One <em>two</em>
                 three</p><p/><p id="q">Four</p></div>
              <p>Tail</p></div></body></html>"#;
        let text = parse_text(xml, 0);
        // "Title & more" 12, gap, "One two three" 13, gap, "Four" 4, gap, "Tail" 4.
        assert_eq!(text.chars, 12 + 1 + 13 + 1 + 4 + 1 + 4);
        assert_eq!(
            text.marks,
            [
                ("body/div/h1".to_owned(), 0),
                ("body/div/div/p[1]".to_owned(), 13),
                ("body/div/div/p[3]".to_owned(), 27),
                ("body/div/p".to_owned(), 32)
            ],
            "same-name siblings are numbered (the empty <p/> counts), lone ones are not"
        );
        assert_eq!((text.ids["h"], text.ids["q"]), (0, 27));
        // Close paragraphs share a mark.
        let thinned = parse_text(xml, 20);
        assert_eq!(thinned.marks.iter().map(|(p, _)| p.as_str()).collect::<Vec<_>>(), ["body/div/h1", "body/div/div/p[3]"]);
    }

    #[test]
    fn layout_places_documents_by_size_and_chapters_by_text() {
        let doc = |title: &str, paragraphs: usize, linear| Doc {
            title: title.into(),
            body: (0..paragraphs).map(|p| format!(r#"<p>{title} paragraph {p}, <span class="x">styled</span> words.</p>"#)).collect(),
            linear,
        };
        let epub =
            build_epub_docs(&[doc("Cover", 0, true), doc("Chapter 1", 30, true), doc("Footnotes", 5, false), doc("Chapter 2", 60, true)]);
        let layout = layout(&epub).unwrap();
        assert_eq!(layout.files.iter().map(|f| f.fragment).collect::<Vec<_>>(), [1, 2, 3, 4], "DocFragment numbers count every spine item");
        let notes = &layout.files[2];
        assert_eq!(
            (notes.chars, notes.start, notes.end),
            (0, layout.files[3].start, layout.files[3].start),
            "non-linear: no size, no text"
        );
        assert_eq!(layout.files[0].start, 0.0);
        assert_eq!(layout.files[3].end, 1.0);
        let (ch1, ch2) = (&layout.files[1], &layout.files[3]);
        assert!(ch2.chars > ch1.chars * 19 / 10 && ch2.chars < ch1.chars * 21 / 10, "{} vs {}", ch1.chars, ch2.chars);
        // Every chapter starts at its document: the cover's heading, chapter 1, chapter 2.
        assert_eq!(layout.breaks, [0, layout.files[0].chars, layout.files[0].chars + ch1.chars]);
        assert_eq!(ch1.base, "body/");
        assert_eq!(layout.xpointer_at(layout.files[0].chars as f64 + 1.0).unwrap(), "/body/DocFragment[2]/body/h1");
        let middle = layout.files[0].chars as f64 + ch1.chars as f64 / 2.0;
        let xp = layout.xpointer_at(middle).unwrap();
        assert!(xp.starts_with("/body/DocFragment[2]/body/p["), "{xp}");
        let back = layout.chars_of_xpointer(&xp).unwrap();
        assert!(back <= middle && middle - back < 2.0 * MIN_MARK_GAP as f64, "{back} {middle}");
        let json = serde_json::to_string(&layout).unwrap();
        assert!(json.len() < 4000, "compact: {} bytes", json.len());
    }

    /// How a real EPUB measures up: `SYNCMARK_EPUB=book.epub cargo test -p syncmark-companion
    /// --lib real_epub -- --ignored --nocapture`.
    #[test]
    #[ignore = "needs SYNCMARK_EPUB"]
    fn real_epub() {
        let path = std::env::var("SYNCMARK_EPUB").expect("SYNCMARK_EPUB");
        let epub = std::fs::read(&path).unwrap();
        let started = std::time::Instant::now();
        let layout = layout(&epub).unwrap();
        let took = started.elapsed();
        let outline = outline(&epub).unwrap();
        let marks: usize = layout.files.iter().map(|f| f.marks.len()).sum();
        let json = serde_json::to_string(&layout).unwrap();
        println!(
            "{path}: {} spine documents, {} characters, {marks} paragraph marks, {} chapter starts, {} TOC entries; layout {} bytes as JSON; read in {took:?}",
            layout.files.len(),
            layout.total_chars(),
            layout.breaks.len(),
            outline.entries.len(),
            json.len()
        );
        for f in layout.files.iter().filter(|f| f.chars > 0).take(4) {
            println!(
                "  DocFragment[{}] {:.3}-{:.3}: {} chars, base {:?}, first {:?}",
                f.fragment,
                f.start,
                f.end,
                f.chars,
                f.base,
                f.marks.first()
            );
        }
        for at in [0.05, 0.15, 0.25, 0.35, 0.45, 0.55, 0.65, 0.75, 0.85, 0.95] {
            let c = layout.total_chars() as f64 * at;
            let xp = layout.xpointer_at(c).unwrap();
            println!("  {at}: {xp} (back at {:?}, percentage {:.4})", layout.chars_of_xpointer(&xp), layout.fraction_at(c));
        }
    }

    /// Real chapters are not always well-formed XHTML; one sloppy chapter must not cut short
    /// the text of the rest of it, or shift every page after it.
    #[test]
    fn sloppy_html_is_read_to_its_end() {
        let rest: String = (1..=40).map(|n| format!("<p>Paragraph {n} of the chapter, long enough to get a mark of its own in the layout, which needs one hundred and twenty characters.</p>")).collect();
        let clean = format!(r#"<html><body><h1>One</h1><p>R&amp;D was closed<br/>for the day.</p>{rest}</body></html>"#);
        let sloppy = format!(r#"<html><body><h1>One</h1><p>R&D was closed<br>for the day.</p>{rest}</body></html>"#);
        let (clean, sloppy) = (parse_text(&clean, MIN_MARK_GAP), parse_text(&sloppy, MIN_MARK_GAP));
        assert!(clean.complete && sloppy.complete);
        assert_eq!(sloppy.chars, clean.chars, "the bare & counts as one character, <br> as a space");
        assert_eq!(sloppy.marks, clean.marks, "paragraphs after the <br> are named as they are in KOReader");
        assert!(sloppy.marks.last().unwrap().0.starts_with("body/p["), "{:?}", sloppy.marks.last());

        // HTML entities and void elements, stray end tags.
        let html = r#"<html><body><p>A&nbsp;B&eacute;<img src="x.png">C</p></span><p>D</p></body></html>"#;
        let text = parse_text(html, 0);
        assert!(text.complete);
        assert_eq!(text.chars, "A Bé C D".chars().count() as u64 - 1, "&nbsp; is a space; &eacute; one letter; no space at <img>");
        assert_eq!(text.marks.iter().map(|m| m.0.as_str()).collect::<Vec<_>>(), ["body/p[1]", "body/p[2]"]);
    }

    #[test]
    fn a_document_that_cannot_be_read_to_its_end_is_estimated_from_its_size() {
        let body =
            |n: usize| -> String { (0..n).map(|i| format!("<p>Paragraph {i} with a fair amount of ordinary text in it.</p>")).collect() };
        let broken = Doc { title: "Chapter 2".into(), body: format!("{}<!-- never closed {}", body(5), body(45)), linear: true };
        let docs = |second: Doc| {
            vec![
                Doc { title: "Chapter 1".into(), body: body(50), linear: true },
                second,
                Doc { title: "Chapter 3".into(), body: body(50), linear: true },
            ]
        };
        assert!(!parse_text(&format!("<html><body>{}</body></html>", broken.body), 0).complete);
        let layout = layout(&build_epub_docs(&docs(broken))).unwrap();
        let (one, two) = (layout.files[0].chars as f64, layout.files[1].chars as f64);
        assert!((two / one - 1.0).abs() < 0.15, "estimated near chapter 1's size, not cut to 5 paragraphs: {two} vs {one}");
    }

    #[test]
    fn toc_titles_keep_their_entities() {
        let epub = build_epub(&[("Q &amp; A", 2), ("Caf&#233;", 2)]);
        let titles: Vec<String> = outline(&epub).unwrap().entries.into_iter().map(|e| e.title).collect();
        assert_eq!(titles, ["Q & A", "Café"]);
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
