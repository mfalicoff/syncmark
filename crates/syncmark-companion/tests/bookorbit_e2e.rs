//! End-to-end tests against a real BookOrbit started by `e2e/bookorbit.sh up`.
//!
//! Ignored by default. Run with:
//!   source e2e/.state/env && cargo test -p syncmark-companion --test bookorbit_e2e -- --ignored --test-threads=1

use std::fs::File;
use std::time::{SystemTime, UNIX_EPOCH};

use syncmark_companion::koreader_hash::partial_md5;
use syncmark_companion::{
    Book, BookOrbitClient, Companion, CompletedSync, Credentials, DeviceInfo, ProgressSync, SyncReceiver, VirtualBookmark,
};
use syncmark_core::{Bookmark, Display, Input, Screen, Transmitter};

const TOTAL_PAGES: u16 = 300;

fn env(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("{name} not set: run e2e/bookorbit.sh up and source e2e/.state/env"))
}

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64
}

fn client(device_id: &str) -> BookOrbitClient {
    BookOrbitClient::new(
        &env("BOOKORBIT_URL"),
        Credentials::from_password(&env("KOSYNC_USER"), &env("KOSYNC_PASSWORD")),
        DeviceInfo { name: "SyncMark".into(), id: device_id.into(), model: "e2e".into() },
    )
}

fn book() -> Book {
    Book::new(&env("BOOK_HASH"), "SyncMark Test Book", TOTAL_PAGES).unwrap()
}

/// Admin API: total reading time BookOrbit has recorded for the test book.
fn total_reading_seconds() -> i64 {
    admin_sessions()["stats"]["totalSeconds"].as_i64().expect("stats.totalSeconds")
}

/// Admin API: reading sessions BookOrbit derived for the test book.
fn admin_sessions() -> serde_json::Value {
    ureq::get(&format!("{}/api/v1/books/{}/sessions", env("BOOKORBIT_URL"), env("BOOK_BOOK_ID")))
        .set("authorization", &format!("Bearer {}", admin_token()))
        .call()
        .unwrap()
        .into_json()
        .unwrap()
}

/// The admin's access token for BookOrbit's own API.
fn admin_token() -> &'static str {
    // BookOrbit allows 5 logins a minute, so log in once per test binary.
    static TOKEN: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let base = env("BOOKORBIT_URL");
    TOKEN.get_or_init(|| {
        ureq::post(&format!("{base}/api/v1/auth/login"))
            .send_json(serde_json::json!({"username": env("BOOKORBIT_ADMIN_USER"), "password": env("BOOKORBIT_ADMIN_PASSWORD")}))
            .expect("admin login (rate-limited to 5 a minute)")
            .into_json::<serde_json::Value>()
            .unwrap()["accessToken"]
            .as_str()
            .unwrap()
            .to_owned()
    })
}

#[test]
#[ignore = "needs a running BookOrbit (e2e/bookorbit.sh up)"]
fn bookorbit_hash_is_koreaders_partial_md5() {
    assert_eq!(partial_md5(File::open(env("BOOK_FILE")).unwrap()).unwrap(), env("BOOK_HASH"));
}

#[test]
#[ignore = "needs a running BookOrbit (e2e/bookorbit.sh up)"]
fn login_and_catalog_find_the_book() {
    let c = client("syncmark-e2e-catalog");
    c.authorize().unwrap();
    let page = c.catalog_page(None).unwrap();
    assert!(page.items.iter().any(|b| b.document() == Some(env("BOOK_HASH").as_str())), "{page:?}");
}

#[test]
#[ignore = "needs a running BookOrbit (e2e/bookorbit.sh up)"]
fn virtual_bookmark_session_reaches_bookorbit() {
    let before = total_reading_seconds();
    let mut companion = Companion::default();
    companion.assign(0, Some(book()));
    // Read pages 1-20 at 90 s each, starting an hour ago.
    let start = now() - 3600;
    let mut bookmark = VirtualBookmark::new(start);
    for n in 1..=20 {
        bookmark.press(Input::Up, start + n * 90, &mut companion).unwrap();
    }

    let mut c = client("syncmark-e2e-virtual");
    let report = companion.outbox.flush(&mut c);
    assert!(report.error.is_none(), "{:?}", report.error);
    assert!(report.unmatched.is_empty(), "BookOrbit did not recognise the book: {:?}", report.unmatched);
    assert_eq!((report.stats_sent, report.progress_sent), (20, 1));

    let remote = c.pull_progress(&env("BOOK_HASH")).unwrap().expect("progress stored");
    assert!((remote.percentage - 21.0 / f64::from(TOTAL_PAGES)).abs() < 1e-6, "{remote:?}");
    assert_eq!(companion.remote_page(0, &mut c).unwrap(), Some(21));

    assert_eq!(total_reading_seconds() - before, 20 * 90, "BookOrbit recorded the reading time");
}

struct NoDisplay;
impl Display for NoDisplay {
    fn show(&mut self, _: &Screen) {}
}

#[derive(Default)]
struct Collect(Vec<Vec<u8>>);
impl Transmitter for Collect {
    type Error = ();
    fn send(&mut self, frame: &[u8]) -> Result<(), ()> {
        self.0.push(frame.to_vec());
        Ok(())
    }
}

#[test]
#[ignore = "needs a running BookOrbit (e2e/bookorbit.sh up)"]
fn firmware_state_machine_sync_reaches_bookorbit() {
    let before = total_reading_seconds();
    // The same state machine the firmware runs, clocked from "boot" two hours ago.
    let boot = now() - 7200;
    let mut bm = Bookmark::<64>::restore([100, 1, 1, 1], 0, 0);
    let (mut display, mut link) = (NoDisplay, Collect::default());
    for n in 1..=10u32 {
        bm.handle(Input::Up, n * 120, &mut display, &mut link);
    }
    bm.set_battery_mv(3810);
    let sync_at = 10 * 120 + 30;
    bm.handle(Input::Sync, sync_at, &mut display, &mut link);

    // Phone side: reassemble the frames, accept, flush to BookOrbit, ack.
    let mut rx = SyncReceiver::default();
    let mut done: Option<CompletedSync> = None;
    for frame in &link.0 {
        done = rx.receive(frame).unwrap().or(done);
    }
    let sync = done.expect("complete sync");
    let mut companion = Companion::default();
    companion.assign(0, Some(book()));
    let accepted = companion.accept(&sync, boot + i64::from(sync_at));
    assert_eq!((accepted.battery_mv, accepted.ack), (Some(3810), 11));
    // Pages 100-109 were read and turned (the reading policy counts a session up to the last
    // page turned; page 110, still open at the sync, is not finished).
    assert_eq!(accepted.stats_queued, 10);
    let queued_seconds = companion.outbox.pending_seconds() as i64;

    let report = companion.outbox.flush(&mut client("syncmark-e2e-hardware"));
    assert!(report.error.is_none(), "{:?}", report.error);
    assert!(report.unmatched.is_empty());
    assert_eq!((report.stats_sent, report.progress_sent), (10, 1));

    bm.handle(Input::Acked { count: accepted.ack }, sync_at + 1, &mut display, &mut link);
    assert!(bm.pending().is_empty());

    let remote = client("syncmark-e2e-hardware").pull_progress(&env("BOOK_HASH")).unwrap().unwrap();
    assert!((remote.percentage - 110.0 / f64::from(TOTAL_PAGES)).abs() < 1e-6, "{remote:?}");
    assert!((10 * 120..=10 * 120 + 30).contains(&queued_seconds), "about ten pages at 120 s: {queued_seconds}");
    assert_eq!(total_reading_seconds() - before, queued_seconds, "BookOrbit recorded exactly what was queued");
}

/// Frames the Renode simulation of the real firmware logged (`firmware/renode/export_frames.robot`).
fn frames_from_uart_log(path: &str) -> Vec<Vec<u8>> {
    let log = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("reading {path}: {e}"));
    log.lines()
        .filter_map(|line| {
            let rest = line.split("sim link: frame ").nth(1)?;
            let (len, hex) = rest.split_once(" bytes) ")?;
            let len: usize = len.split('(').nth(1)?.parse().ok()?;
            let bytes: Vec<u8> = (0..hex.trim().len()).step_by(2).map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap()).collect();
            assert_eq!(bytes.len(), len, "truncated frame in {path}: {line}");
            Some(bytes)
        })
        .collect()
}

#[test]
#[ignore = "needs a running BookOrbit and SIM_UART_LOG from the Renode export run"]
fn renode_firmware_sync_reaches_bookorbit() {
    let Ok(path) = std::env::var("SIM_UART_LOG") else {
        eprintln!("SIM_UART_LOG not set; skipping (see e2e/README.md)");
        return;
    };
    let frames = frames_from_uart_log(&path);
    let before = total_reading_seconds();
    assert!(frames.len() >= 2, "no sync in {path}");

    let mut rx = SyncReceiver::default();
    let mut done = None;
    for frame in &frames {
        done = rx.receive(frame).unwrap().or(done);
    }
    let sync = done.expect("the simulated firmware sent a complete sync");
    // 12 Up presses 20 s apart in virtual time, then Sync 20 s later: 13 events, page 13.
    assert_eq!((sync.status.pages[0], sync.events.len()), (13, 13));

    let mut companion = Companion::default();
    companion.assign(0, Some(book()));
    let accepted = companion.accept(&sync, now());
    // Pages 1-12 were turned; page 13 is still open at the sync (see the reading policy).
    assert_eq!((accepted.ack, accepted.stats_queued), (13, 12));
    let queued_seconds = companion.outbox.pending_seconds() as i64;

    let mut c = client("syncmark-e2e-renode");
    let report = companion.outbox.flush(&mut c);
    assert!(report.error.is_none(), "{:?}", report.error);
    assert!(report.unmatched.is_empty());
    assert_eq!((report.stats_sent, report.progress_sent), (12, 1));
    let remote = c.pull_progress(&env("BOOK_HASH")).unwrap().unwrap();
    assert!((remote.percentage - 13.0 / f64::from(TOTAL_PAGES)).abs() < 1e-6, "{remote:?}");
    let logged: i64 = sync.events.iter().map(|e| i64::from(e.duration_s)).sum();
    assert!((255..=265).contains(&logged), "about 13 pages at 20 s of virtual time, got {logged}");
    assert!((logged - 25..=logged).contains(&queued_seconds), "the firmware's time up to the last page turn: {queued_seconds} of {logged}");
    assert_eq!(total_reading_seconds() - before, queued_seconds, "BookOrbit recorded exactly what was queued");
}

/// A paper edition whose story is pages 11-250 of 320, against an ebook with a long foreword
/// and long notes and appendix. The last page of the story must land in the ebook's last
/// chapter, not in its notes. `e2e/web/reader_position.py --book LOPSIDED --expect-chapter 20`
/// then checks BookOrbit's web reader opens there.
#[test]
#[ignore = "needs a running BookOrbit (e2e/bookorbit.sh up)"]
fn story_mapping_puts_the_end_of_the_story_in_the_last_chapter() {
    use syncmark_companion::epub::outline;
    use syncmark_companion::{ProgressUpdate, StoryMapping};

    let c = client("syncmark-e2e-story");
    let epub = c.download(&env("LOPSIDED_DOWNLOAD")).unwrap();
    let outline = outline(&epub).unwrap();
    let (first, last) = (&outline.entries[outline.suggested_first], &outline.entries[outline.suggested_last]);
    assert_eq!((first.title.as_str(), last.title.as_str()), ("Chapter 1", "Chapter 20"), "{outline:?}");
    let notes = outline.entries.iter().find(|e| e.title == "Notes").unwrap();

    let paper = Book::new(&env("LOPSIDED_HASH"), "SyncMark Lopsided Edition", 320).unwrap();
    let mapped =
        paper.clone().with_story(StoryMapping { paper_first: 11, paper_last: 250, ebook_start: first.start, ebook_end: last.end }).unwrap();

    // Page 250 is the last page of the story.
    let plain = paper.percentage(250);
    let story = mapped.percentage(250);
    assert!((notes.start..notes.end).contains(&plain), "without mapping it lands in the notes: {plain}");
    assert!((last.start..last.end).contains(&story), "with mapping it lands in the last chapter: {story}");
    assert_eq!(mapped.percentage(11), first.start, "chapter 1 starts on page 11");

    let mut c = c;
    c.push_progress(&ProgressUpdate { document: env("LOPSIDED_HASH"), percentage: story, page: 250, xpointer: None }).unwrap();
    assert_eq!(mapped.page_at(c.pull_progress(&env("LOPSIDED_HASH")).unwrap().unwrap().percentage), 250);
}

/// Paper page 137 is in the middle of chapter 11 by the story mapping alone (126 of the
/// story's 240 pages, chapters of 12 pages). The two tests using it run separately, each
/// followed by a web reader check (see `e2e/run.sh`).
const MID_BOOK_PAGE: u16 = 137;

/// The lopsided edition's outline and its story mapping (pages 11-250 = chapter 1 to 20).
fn lopsided_mapped() -> (syncmark_companion::epub::Outline, Book) {
    use syncmark_companion::StoryMapping;
    use syncmark_companion::epub::outline;

    let epub = client("syncmark-e2e-story").download(&env("LOPSIDED_DOWNLOAD")).unwrap();
    let outline = outline(&epub).unwrap();
    let (first, last) = (&outline.entries[outline.suggested_first], &outline.entries[outline.suggested_last]);
    let book = Book::new(&env("LOPSIDED_HASH"), "SyncMark Lopsided Edition", 320)
        .unwrap()
        .with_story(StoryMapping { paper_first: 11, paper_last: 250, ebook_start: first.start, ebook_end: last.end })
        .unwrap();
    (outline, book)
}

fn chapter(outline: &syncmark_companion::epub::Outline, n: u32) -> &syncmark_companion::epub::OutlineEntry {
    outline.entries.iter().find(|e| e.title == format!("Chapter {n}")).unwrap()
}

/// Sends what the companion queued and checks BookOrbit now has `percentage` for the page.
fn flush_and_check(companion: &mut Companion, book: &Book, percentage: f64) {
    let mut c = client("syncmark-e2e-checkpoint");
    let report = companion.outbox.flush(&mut c);
    assert!(report.error.is_none(), "{:?}", report.error);
    assert_eq!(report.progress_sent, 1);
    let remote = c.pull_progress(&env("LOPSIDED_HASH")).unwrap().unwrap();
    // BookOrbit keeps the percentage as a 32-bit float: compare at that precision, and allow
    // the page back to round to its neighbour (a checkpoint sits exactly on a page boundary).
    assert!((remote.percentage - percentage).abs() < 1e-6, "{remote:?}");
    assert!(book.page_at(remote.percentage).abs_diff(MID_BOOK_PAGE) <= 1, "{remote:?}");
}

/// Without a checkpoint, page 137 goes to chapter 11. `reader_position.py --book LOPSIDED
/// --expect-chapter 11` then checks the web reader.
#[test]
#[ignore = "needs a running BookOrbit (e2e/bookorbit.sh up); e2e/run.sh runs it before a web reader check"]
fn mid_book_without_checkpoint_follows_the_story_mapping() {
    let (outline, book) = lopsided_mapped();
    let at = book.percentage(MID_BOOK_PAGE);
    let ch11 = chapter(&outline, 11);
    assert!((ch11.start..ch11.end).contains(&at), "story mapping puts page {MID_BOOK_PAGE} in chapter 11: {at}");

    let mut companion = Companion::default();
    companion.assign(0, Some(book.clone()));
    assert!(companion.page_entered(0, MID_BOOK_PAGE));
    flush_and_check(&mut companion, &book, at);
}

/// "Adjust sync": the reader says page 137 is where chapter 15 starts in their ebook (their
/// edition's chapters are not the same length). Updating the slot's book queues the corrected
/// position straight away; `reader_position.py --book LOPSIDED --expect-chapter 15` then checks
/// the web reader opens at chapter 15.
#[test]
#[ignore = "needs a running BookOrbit (e2e/bookorbit.sh up); e2e/run.sh runs it before a web reader check"]
fn mid_book_checkpoint_moves_the_page_to_its_chapter() {
    use syncmark_companion::Anchor;

    let (outline, book) = lopsided_mapped();
    let ch15 = chapter(&outline, 15);
    let mut companion = Companion::default();
    companion.assign(0, Some(book.clone()));
    companion.page_entered(0, MID_BOOK_PAGE);

    let adjusted = book.with_anchor(Anchor { paper_page: MID_BOOK_PAGE, ebook: ch15.start }).unwrap();
    companion.update_book(0, adjusted.clone(), Some(MID_BOOK_PAGE)).unwrap();
    assert_eq!(companion.outbox.pending_progress().len(), 1, "the corrected position replaces the old one");
    let at = adjusted.percentage(MID_BOOK_PAGE);
    assert_eq!(at, ch15.start);
    flush_and_check(&mut companion, &adjusted, at);
    // The story's end still lands in the last chapter.
    let ch20 = chapter(&outline, 20);
    assert!((ch20.start..ch20.end).contains(&adjusted.percentage(250)));
}

/// The test book has a cover: BookOrbit serves it as the catalog book's thumbnail, with an ETag
/// that answers 304 when sent back. The lopsided edition has none.
#[test]
#[ignore = "needs a running BookOrbit (e2e/bookorbit.sh up)"]
fn covers_come_from_the_catalog_and_revalidate_with_the_etag() {
    use syncmark_companion::Cover;

    let c = client("syncmark-e2e-covers");
    let page = c.catalog_page(None).unwrap();
    let book = page.items.iter().find(|b| b.document() == Some(env("BOOK_HASH").as_str())).unwrap();
    assert_eq!(book.id.to_string(), env("BOOK_BOOK_ID"));

    // BookOrbit may extract covers after the scan: wait for it.
    let mut cover = Cover::NoCover;
    for _ in 0..60 {
        cover = c.cover(book.id, None).unwrap();
        if cover != Cover::NoCover {
            break;
        }
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
    let Cover::Image { bytes, content_type, etag } = cover else { panic!("no cover for the test book: {cover:?}") };
    assert!(content_type.starts_with("image/"), "{content_type}");
    let magic: &[&[u8]] = &[b"\x89PNG", b"\xff\xd8\xff", b"RIFF"];
    assert!(magic.iter().any(|m| bytes.starts_with(m)), "an image: {:?}", &bytes[..bytes.len().min(8)]);
    let etag = etag.expect("an ETag");
    assert_eq!(c.cover(book.id, Some(&etag)).unwrap(), Cover::NotModified);
    assert!(matches!(c.cover(book.id, Some("\"0\"")).unwrap(), Cover::Image { .. }), "a stale ETag gets the image");

    let lopsided: i64 = env("LOPSIDED_BOOK_ID").parse().unwrap();
    assert_eq!(c.cover(lopsided, None).unwrap(), Cover::NoCover);
}

/// "SyncMark Long Chapters" (`make_epub.sh long`): 8 chapters of 30-200 numbered paragraphs, the
/// even ones heavy with markup. Its paper edition is set up with nothing but its page count.
const LONG_PAPER_PAGES: u16 = 96;
/// In the middle of chapter 4 (200 paragraphs) of the paper edition.
const MID_CHAPTER_PAGE: u16 = 41;
/// The paragraph of chapter 4 that page starts in, which the web reader must show
/// (`reader_position.py --book LONG --expect-chapter 4 --expect-paragraph 119`).
const MID_CHAPTER_PARAGRAPH: u32 = 119;

fn long_book() -> (syncmark_companion::layout::TextLayout, Book) {
    let epub = client("syncmark-e2e-long").download(&env("LONG_DOWNLOAD")).unwrap();
    let layout = syncmark_companion::epub::layout(&epub).unwrap();
    let book = Book::new(&env("LONG_HASH"), "SyncMark Long Chapters", LONG_PAPER_PAGES).unwrap().with_layout(layout.clone());
    (layout, book)
}

/// `/body/DocFragment[5]/body/div/div/p[119]` -> (5, 119).
fn fragment_and_paragraph(xpointer: &str) -> (u32, u32) {
    let fragment = xpointer.split("DocFragment[").nth(1).and_then(|r| r.split(']').next()).unwrap().parse().unwrap();
    let paragraph = xpointer.rsplit("/p[").next().and_then(|r| r.strip_suffix(']')).map_or(1, |n| n.parse().unwrap());
    (fragment, paragraph)
}

/// A page in the middle of a chapter is sent with an xpointer to its paragraph: BookOrbit keeps
/// it for KOReader and turns it into the web reader's position. `reader_position.py --book LONG
/// --expect-chapter 4 --expect-paragraph 119` then checks the web reader opens on that
/// paragraph, not at the chapter's start.
#[test]
#[ignore = "needs a running BookOrbit (e2e/bookorbit.sh up); e2e/run.sh runs it before a web reader check"]
fn mid_chapter_page_carries_an_xpointer_to_its_paragraph() {
    let (layout, book) = long_book();
    let position = book.position(MID_CHAPTER_PAGE);
    let xpointer = position.xpointer.clone().expect("an xpointer");
    // Chapter 4 is the 5th spine document (after the title page).
    assert_eq!(fragment_and_paragraph(&xpointer), (5, MID_CHAPTER_PARAGRAPH), "{xpointer}");
    assert_eq!(xpointer, format!("/body/DocFragment[5]/body/div/div/p[{MID_CHAPTER_PARAGRAPH}]"));

    // By file size alone (the old mapping), the heavy markup of chapters 2 and 4 moves pages
    // by several pages' worth of text.
    let by_size = Book::new(&env("LONG_HASH"), "SyncMark Long Chapters", LONG_PAPER_PAGES).unwrap();
    let page_chars = layout.total_chars() as f64 / f64::from(LONG_PAPER_PAGES);
    let apart = (1..=LONG_PAPER_PAGES)
        .map(|p| (layout.chars_at(by_size.percentage(p)) - layout.chars_at(book.percentage(p))).abs() / page_chars)
        .fold(0.0, f64::max);
    assert!(apart > 4.0, "file sizes and text disagree by {apart:.1} pages at most");
    let elsewhere = layout.xpointer_at(layout.chars_at(by_size.percentage(MID_CHAPTER_PAGE))).unwrap();
    println!("page {MID_CHAPTER_PAGE}: by text {xpointer}, by file size {elsewhere}; the two differ by up to {apart:.1} pages");

    let mut companion = Companion::default();
    companion.assign(0, Some(book.clone()));
    assert!(companion.page_entered(0, MID_CHAPTER_PAGE));
    let mut c = client("syncmark-e2e-long");
    let report = companion.outbox.flush(&mut c);
    assert!(report.error.is_none(), "{:?}", report.error);
    assert_eq!(report.progress_sent, 1);

    let remote = c.pull_progress(&env("LONG_HASH")).unwrap().unwrap();
    assert_eq!(remote.progress.as_deref(), Some(xpointer.as_str()), "KOReader is handed the xpointer");
    assert!((remote.percentage - position.percentage).abs() < 1e-6, "{remote:?}");
    assert_eq!(companion.remote_page(0, &mut c).unwrap(), Some(MID_CHAPTER_PAGE), "and it comes back as the page");
}

/// The reverse: the reader moves on in BookOrbit's web reader (its save is simulated through
/// BookOrbit's API, as the reader sends it: a CFI and its own percentage). KOReader sync then
/// reports the place as an xpointer BookOrbit converted from the CFI, and SyncMark shows the
/// paper page it is on.
#[test]
#[ignore = "needs a running BookOrbit (e2e/bookorbit.sh up); e2e/run.sh runs it after the web reader check"]
fn web_reader_place_comes_back_as_the_paper_page() {
    let (layout, book) = long_book();
    // Chapter 6 (spine item 7), paragraph 75: html > body (/4) > div (/2) > div (/4) > p (/150).
    let cfi = "epubcfi(/6/14!/4/2/4/150)";
    let paragraph = layout.chars_of_xpointer("/body/DocFragment[7]/body/div/div/p[75]").unwrap();
    // The web reader's own percentage for that place, as it would report it.
    let percentage = layout.fraction_at(paragraph);
    ureq::post(&format!("{}/api/v1/books/files/{}/progress", env("BOOKORBIT_URL"), env("LONG_FILE_ID")))
        .set("authorization", &format!("Bearer {}", admin_token()))
        .send_json(serde_json::json!({"cfi": cfi, "percentage": percentage * 100.0}))
        .unwrap();

    let mut c = client("syncmark-e2e-long");
    let remote = c.pull_progress(&env("LONG_HASH")).unwrap().unwrap();
    assert_eq!(
        (remote.device.as_deref(), remote.progress.as_deref()),
        (Some("web"), Some("/body/DocFragment[7]/body/div/div/p[75]")),
        "{remote:?}"
    );

    let mut companion = Companion::default();
    companion.assign(0, Some(book.clone()));
    let page = companion.remote_page(0, &mut c).unwrap().unwrap();
    // The paper page whose text holds that paragraph's start.
    let start = |p: u16| layout.chars_at(book.percentage(p));
    assert!(
        start(page) <= paragraph + 1.0 && paragraph < start(page + 1),
        "page {page}: {} .. {} vs {paragraph}",
        start(page),
        start(page + 1)
    );
    println!("the web reader's place (chapter 6, paragraph 75) is paper page {page}");
}
