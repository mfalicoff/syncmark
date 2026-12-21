//! The API the Flutter app calls. Everything here is translated to Dart by
//! `flutter_rust_bridge_codegen generate`.
//!
//! Credentials stay in Dart (Keychain / Keystore) and are passed in per call as [`Connection`];
//! only reading data is saved in the state file.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{anyhow, bail, Context, Result};
use flutter_rust_bridge::frb;
use serde::{Deserialize, Serialize};
use syncmark_companion::virtual_bookmark::VirtualBookmarkState;
use syncmark_companion::{
    Anchor, Book, BookOrbitClient, Companion, Credentials, DeviceInfo, FlushReport, Outbox, ProgressSync, StoryMapping, SyncError,
    SyncReceiver, VirtualBookmark,
};
use syncmark_core::protocol::{self, Control, RemotePage, Title};
use syncmark_core::{Input, SLOTS};

use crate::remote::{chapter_at, looks_like_epub, Chapter, Compared, Contact, EbookFiles, Position, Remote, EPUB_HEAD};
use crate::session::ReadingSession;

/// How to reach BookOrbit with the KOReader sync login.
pub struct Connection {
    /// BookOrbit base URL, e.g. `https://books.example.com`.
    pub server_url: String,
    pub username: String,
    /// MD5 of the password; see [`credential_key`].
    pub key: String,
    /// Shown in BookOrbit's device list, e.g. "iPhone".
    pub device_model: String,
}

pub enum Button {
    Up,
    Down,
    NextSlot,
}

pub struct SlotBook {
    pub title: String,
    pub document: String,
    pub total_pages: u16,
    pub page_offset: i16,
    /// Paper pages where the story starts and ends, when the book is lined up with the ebook.
    pub story_first_page: Option<u16>,
    pub story_last_page: Option<u16>,
    /// Checkpoints pinning paper pages to places in the ebook (see [`BookSettings`]).
    pub checkpoints: u32,
    /// BookOrbit's id for the book, for its cover; `None` for books added before it was kept.
    pub book_id: Option<i64>,
}

/// A checkpoint: the start of paper page `paper_page` is at `ebook` (0-1) in the ebook, e.g.
/// the start of a chapter from [`fetch_outline`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Checkpoint {
    pub paper_page: u16,
    pub ebook: f64,
}

/// How the current slot's book maps paper pages onto the ebook, for "Adjust sync".
pub struct BookSettings {
    pub document: String,
    pub title: String,
    pub total_pages: u16,
    pub page_offset: i16,
    pub story: Option<StorySetup>,
    /// By paper page.
    pub checkpoints: Vec<Checkpoint>,
    /// Where to download the ebook for [`fetch_outline`]; `None` for books added before it was
    /// kept (pick the book again, or adjust without chapter names).
    pub download_url: Option<String>,
    /// BookOrbit's id for the book (for its cover); `None` for books added before it was kept.
    pub book_id: Option<i64>,
    /// Pages follow the ebook's text (its EPUB was read), so the page count is usually enough.
    pub text_layout: bool,
}

/// One of the bookmark's slots, for the slot picker.
pub struct SlotSummary {
    /// The book in the slot, if any.
    pub title: Option<String>,
    pub document: Option<String>,
    /// BookOrbit's id for the slot's book, for its cover.
    pub book_id: Option<i64>,
    /// The slot's page, as [`BookmarkView::page`] would show it for this slot.
    pub page: u16,
    /// Share of the book read, 0-1, when a book is assigned.
    pub percentage: Option<f64>,
    /// How the slot's paper page compares with the ebook in BookOrbit.
    pub ebook: EbookView,
}

/// How the paper page and the ebook (BookOrbit's position) compare. The rules are in
/// `app/rust/src/remote.rs`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EbookState {
    NoBook,
    /// Not checked with BookOrbit yet (e.g. offline since the book was added).
    NotChecked,
    /// BookOrbit has the book at the paper page (or one page from it).
    InSync,
    /// The paper page is not in BookOrbit yet: [`EbookView::queued`] says whether it waits to be
    /// sent; otherwise [`SyncMarkApp::send_page`] queues it.
    PaperAhead,
    /// Another device (ebook reader, audiobook) is further on; see [`SyncMarkApp::follow_ebook`].
    EbookAhead,
}

/// Where BookOrbit has a slot's book, as last checked; shown at once, also offline.
#[derive(Clone, Debug, PartialEq)]
pub struct EbookView {
    pub state: EbookState,
    /// The ebook's position as a paper page; `None` when unknown or BookOrbit has none yet.
    pub page: Option<u16>,
    /// `page` minus the paper page: how far ahead (positive) or behind the ebook is.
    pub pages_apart: i32,
    /// The ebook's position, 0-1.
    pub percentage: Option<f64>,
    /// The ebook chapter at that position, when its table of contents is known.
    pub chapter: Option<String>,
    /// The device that put the ebook there, when it was not this phone (e.g. "KOReader").
    pub device: Option<String>,
    /// When BookOrbit got that position (Unix seconds), if it says.
    pub moved_at: Option<i64>,
    /// When the phone last confirmed the position with BookOrbit (Unix seconds).
    pub checked_at: Option<i64>,
    /// The paper page is queued to go to BookOrbit with the next sync.
    pub queued: bool,
}

/// The last attempt to reach BookOrbit failed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SyncProblem {
    pub message: String,
    /// Likely to clear by itself (offline, server busy); otherwise the login or setup needs a look.
    pub retryable: bool,
    /// Unix seconds.
    pub at: i64,
}

pub struct BookmarkView {
    pub slot: u8,
    /// Every slot, in order (the current one is `slots[slot]`).
    pub slots: Vec<SlotSummary>,
    /// The page to show: the hardware's from its last sync when [`Self::hardware_source`],
    /// otherwise the on-screen bookmark's.
    pub page: u16,
    pub book: Option<SlotBook>,
    /// Share of the book read, 0-1, when a book is assigned.
    pub percentage: Option<f64>,
    pub pending_stats: u32,
    pub pending_progress: u32,
    /// Reading time, in seconds, in the page stats waiting to go to BookOrbit.
    pub pending_reading_seconds: u32,
    pub sync_in_progress: bool,
    /// A SyncMark is paired and "use phone as bookmark" is off: pages come from the hardware,
    /// and the on-screen Up / Down buttons are disabled.
    pub hardware_source: bool,
    pub use_phone_as_bookmark: bool,
    pub device: Option<DeviceView>,
    /// The reading session shown on the lock screen, while one is running (see
    /// [`SyncMarkApp::start_session`]).
    pub session: Option<SessionView>,
    /// The current slot's book against the ebook (the same as `slots[slot].ebook`).
    pub ebook: EbookView,
    /// Set while the last attempt to reach BookOrbit failed; cleared once it answers again.
    pub problem: Option<SyncProblem>,
    /// When BookOrbit last answered (Unix seconds).
    pub last_contact: Option<i64>,
}

/// A running reading session (on-screen bookmark only). Times are Unix seconds.
pub struct SessionView {
    pub started_at: i64,
    /// When the current page was turned to: the "time on this page" timer starts here.
    pub page_started_at: i64,
    /// The last page press.
    pub last_activity: i64,
    /// When the session ends by itself unless a page is pressed (the reading policy's max gap
    /// after the last press).
    pub ends_at: i64,
}

/// The paired SyncMark hardware.
pub struct DeviceView {
    /// What the BLE plugin identifies it by: a CoreBluetooth UUID on iOS, the MAC on Android.
    pub id: String,
    pub name: String,
    /// Unix seconds of the last completed sync.
    pub last_sync: Option<i64>,
    pub status: Option<HardwareStatus>,
}

/// What the bookmark reported in the Status frame of its last completed sync.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HardwareStatus {
    /// Unix seconds (the phone's clock) when the sync completed.
    pub synced_at: i64,
    /// The slot the bookmark was on.
    pub slot: u8,
    /// Page per slot.
    pub pages: Vec<u16>,
    pub battery_mv: Option<u16>,
    /// Page events in that sync.
    pub events: u32,
    /// Events the bookmark lost because its log was full.
    pub dropped_on_device: u16,
    /// Bookmark resets since the sync before; reading times before a reset are approximate.
    pub clock_resets: u8,
}

/// The result of one hardware sync.
pub struct HardwareSyncSummary {
    pub events: u32,
    pub stats_queued: u32,
    /// Events from slots without a book; queued once a book is assigned.
    pub held: u32,
    pub battery_mv: Option<u16>,
    pub clock_resets: u8,
    pub dropped_on_device: u16,
}

/// What to do after feeding one BLE notification to [`SyncMarkApp::receive_frame`].
pub struct FrameOutcome {
    /// Write these bytes to the bookmark's `control` characteristic (with response), then
    /// disconnect: an Ack once the sync is saved, or SyncFailed. `None`: wait for more frames.
    pub control: Option<Vec<u8>>,
    /// Write each of these to `control` first (with response), when the sync succeeded: the
    /// title of every slot's book, for the bookmark's screen. A bookmark too old to know them
    /// rejects the writes; carry on with `control` regardless.
    pub titles: Vec<Vec<u8>>,
    /// Set when the sync completed and was saved.
    pub summary: Option<HardwareSyncSummary>,
    /// Why the sync failed (`control` is then SyncFailed).
    pub error: Option<String>,
}

pub struct CatalogEntry {
    /// BookOrbit's book id (for its cover, see [`SyncMarkApp::refresh_cover`]).
    pub id: i64,
    pub title: String,
    pub authors: Vec<String>,
    pub formats: Vec<String>,
    /// The document id to sync against; `None` if BookOrbit has no hash for any file yet.
    pub document: Option<String>,
    /// Where to download that file (for [`fetch_outline`]).
    pub download_url: Option<String>,
}

/// A table-of-contents entry of the ebook, placed as a fraction of the book.
pub struct OutlineItem {
    pub title: String,
    pub depth: u8,
    pub start: f64,
    pub end: f64,
}

pub struct EbookOutline {
    pub entries: Vec<OutlineItem>,
    /// Best guesses at the first and last story chapters (indexes into `entries`).
    pub suggested_first: u32,
    pub suggested_last: u32,
}

/// Where the story is in the paper copy (pages) and in the ebook (from an [`EbookOutline`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StorySetup {
    pub paper_first: u16,
    pub paper_last: u16,
    pub ebook_start: f64,
    pub ebook_end: f64,
}

pub struct CatalogResult {
    pub items: Vec<CatalogEntry>,
    pub next_cursor: Option<String>,
}

pub struct SyncResult {
    pub stats_sent: u32,
    pub progress_sent: u32,
    /// Documents BookOrbit did not recognise; their reading time stays queued.
    pub unmatched: Vec<String>,
    pub error: Option<String>,
    /// Whether the error is likely to clear by itself (offline, server busy).
    pub retryable: bool,
    /// Queued paper pages not sent because the ebook was already further on (furthest wins).
    pub held_back: u32,
}

/// Called once by the generated Dart `RustLib.init()`.
#[frb(init)]
pub fn init_app() {
    flutter_rust_bridge::setup_default_user_utils();
}

/// The KOReader key for a password (its MD5). Store this, not the password.
#[frb(sync)]
pub fn credential_key(password: String) -> String {
    Credentials::from_password("", &password).key
}

/// Check the server URL and login.
pub fn check_connection(connection: Connection, device_id: String) -> Result<()> {
    client(&connection, &device_id).authorize().map_err(|e| anyhow!(e))
}

/// One page of the BookOrbit library, for the book picker.
/// Download the ebook and read its chapters, to line a paper edition up with it.
pub fn fetch_outline(connection: Connection, device_id: String, download_url: String) -> Result<EbookOutline> {
    let epub = client(&connection, &device_id).download(&download_url).map_err(|e| anyhow!(e))?;
    let outline = syncmark_companion::epub::outline(&epub)?;
    // Kept for the book being set up, so its pages map by the ebook's text.
    if let Ok(layout) = syncmark_companion::epub::layout(&epub) {
        fetched_layouts().lock().unwrap_or_else(|e| e.into_inner()).insert(download_url, layout);
    }
    Ok(EbookOutline {
        suggested_first: outline.suggested_first as u32,
        suggested_last: outline.suggested_last as u32,
        entries: outline.entries.into_iter().map(|e| OutlineItem { title: e.title, depth: e.depth, start: e.start, end: e.end }).collect(),
    })
}

pub fn fetch_catalog(connection: Connection, device_id: String, cursor: Option<String>) -> Result<CatalogResult> {
    let page = client(&connection, &device_id).catalog_page(cursor.as_deref()).map_err(|e| anyhow!(e))?;
    Ok(CatalogResult {
        items: page
            .items
            .into_iter()
            .map(|b| CatalogEntry {
                id: b.id,
                document: b.document().map(str::to_owned),
                download_url: b.document_file().and_then(|f| f.download_url.clone()),
                formats: b.files.iter().map(|f| f.format.clone()).collect(),
                title: b.title,
                authors: b.authors,
            })
            .collect(),
        next_cursor: page.next_cursor,
    })
}

/// The text layout of each ebook [`fetch_outline`] read, by download URL, for
/// [`SyncMarkApp::assign_book`] and [`SyncMarkApp::update_book_settings`] to keep with the book.
fn fetched_layouts() -> &'static Mutex<HashMap<String, syncmark_companion::layout::TextLayout>> {
    static LAYOUTS: OnceLock<Mutex<HashMap<String, syncmark_companion::layout::TextLayout>>> = OnceLock::new();
    LAYOUTS.get_or_init(Default::default)
}

fn fetched_layout(download_url: Option<&str>) -> Option<syncmark_companion::layout::TextLayout> {
    fetched_layouts().lock().unwrap_or_else(|e| e.into_inner()).get(download_url?).cloned()
}

/// A book with these mapping settings, validated.
fn book_with(
    document: &str,
    title: &str,
    total_pages: u16,
    page_offset: i16,
    story: Option<StorySetup>,
    checkpoints: &[Checkpoint],
) -> Result<Book> {
    let mut book = Book::new(document, title, total_pages)?;
    book.page_offset = page_offset;
    if let Some(s) = story {
        book = book.with_story(StoryMapping {
            paper_first: s.paper_first,
            paper_last: s.paper_last,
            ebook_start: s.ebook_start,
            ebook_end: s.ebook_end,
        })?;
    }
    Ok(book.with_anchors(checkpoints.iter().map(|c| Anchor { paper_page: c.paper_page, ebook: c.ebook }).collect())?)
}

/// `old` rebuilt from its settings through [`book_with`], as "Adjust sync" saves it (so the
/// same validation holds), keeping its download link and BookOrbit id.
fn with_mapping_of(old: &Book) -> Result<Book> {
    let story = old.story().map(|m| StorySetup {
        paper_first: m.paper_first,
        paper_last: m.paper_last,
        ebook_start: m.ebook_start,
        ebook_end: m.ebook_end,
    });
    let checkpoints: Vec<Checkpoint> = old.anchors().iter().map(|a| Checkpoint { paper_page: a.paper_page, ebook: a.ebook }).collect();
    let mut book = book_with(&old.document, &old.title, old.total_pages, old.page_offset, story, &checkpoints)?;
    book.download_url = old.download_url.clone();
    book.book_id = old.book_id;
    Ok(book)
}

/// Where `page` would land in the ebook (0-1) with these settings, without saving anything:
/// checks settings being edited (the error says what is wrong) and shows where a page goes.
/// With the ebook's `download_url`, pages map by its text when its layout is known (read by
/// [`fetch_outline`] this run, or kept with a book already set up), so the preview is exactly
/// what a sync would send.
#[frb(sync)]
pub fn preview_percentage(
    total_pages: u16,
    page_offset: i16,
    story: Option<StorySetup>,
    checkpoints: Vec<Checkpoint>,
    page: u16,
    download_url: Option<String>,
) -> Result<f64> {
    // Any valid id: only the mapping is used.
    let mut book = book_with(&"0".repeat(32), "", total_pages, page_offset, story, &checkpoints)?;
    if let Some(layout) = download_url.as_deref().and_then(|url| fetched_layout(Some(url)).or_else(|| saved_layout(url))) {
        book = book.with_layout(layout);
    }
    Ok(book.position(page).percentage)
}

/// The text layout kept with a book set up with this download link, in any open state.
fn saved_layout(download_url: &str) -> Option<syncmark_companion::layout::TextLayout> {
    let open: Vec<Arc<Inner>> = instances().lock().unwrap_or_else(|e| e.into_inner()).values().filter_map(Weak::upgrade).collect();
    open.iter().find_map(|inner| {
        let s = inner.state.lock().unwrap_or_else(|e| e.into_inner());
        (0..SLOTS as u8)
            .filter_map(|slot| s.companion.book(slot))
            .find(|b| b.download_url.as_deref() == Some(download_url))
            .and_then(|b| b.layout().cloned())
    })
}

fn client(connection: &Connection, device_id: &str) -> BookOrbitClient {
    BookOrbitClient::new(
        &connection.server_url,
        Credentials { username: connection.username.clone(), key: connection.key.clone() },
        DeviceInfo { name: "SyncMark".into(), id: device_id.to_owned(), model: connection.device_model.clone() },
    )
}

#[derive(Serialize, Deserialize)]
struct Saved {
    device_id: String,
    companion: Companion,
    bookmark: VirtualBookmarkState,
    /// An outbox being uploaded. Still saved, so a crash mid-sync loses nothing; it is
    /// merged back on the next open (the server de-duplicates reading time).
    #[serde(default)]
    in_flight: Option<Outbox>,
    /// The paired SyncMark hardware.
    #[serde(default)]
    device: Option<PairedDevice>,
    /// With a device paired: take pages from the on-screen bookmark instead.
    #[serde(default)]
    use_phone_as_bookmark: bool,
    /// The reading session shown on the lock screen; may have lapsed (see [`Saved::session_at`]).
    #[serde(default)]
    session: Option<ReadingSession>,
    /// Where BookOrbit had each book (by document) when last checked.
    #[serde(default)]
    remote: HashMap<String, Remote>,
    /// Whether BookOrbit answered the last time it was asked.
    #[serde(default)]
    contact: Contact,
    /// Chapters of the slots' ebooks (by document), to name the one the ebook is in.
    #[serde(default)]
    chapters: HashMap<String, Vec<Chapter>>,
    /// Documents whose queued page the reader sent on purpose ("Send page"): pushed even when
    /// the ebook is further on.
    #[serde(default)]
    send_anyway: Vec<String>,
    /// Documents whose ebook has no text layout to map pages by (not an EPUB, or one that could
    /// not be read): not downloaded again until the book is set up or adjusted again.
    #[serde(default)]
    no_text_layout: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct PairedDevice {
    id: String,
    name: String,
    #[serde(default)]
    status: Option<HardwareStatus>,
}

impl Saved {
    /// Pages come from the hardware: one source at a time, since both write the same slots.
    fn hardware_source(&self) -> bool {
        self.device.is_some() && !self.use_phone_as_bookmark
    }

    /// Ends a session after this long without a page press: the reading policy's max gap.
    fn idle_limit(&self) -> u32 {
        self.companion.policy.max_seconds
    }

    /// The session running at `now`, if any.
    fn session_at(&self, now: i64) -> Option<ReadingSession> {
        self.session.filter(|s| !self.hardware_source() && s.is_active(now, self.idle_limit()))
    }

    /// A page press at `now`: keep the session going or start one.
    fn touch_session(&mut self, now: i64) {
        self.session = Some(ReadingSession::touch(self.session, now, self.idle_limit()));
    }
}

/// The app's state: the virtual bookmark, slot books and the outbox, saved to one JSON file.
///
/// A handle to one instance per state file per process: Dart (through flutter_rust_bridge),
/// a background Dart isolate and the native lock-screen code (through [`crate::native`]) all
/// open the same path and share it, so there is never a second, diverging copy of the state.
#[frb(opaque)]
pub struct SyncMarkApp {
    inner: Arc<Inner>,
}

struct Inner {
    path: PathBuf,
    state: Mutex<Saved>,
    /// Frames of the hardware sync in progress (not saved: a cut-off sync is simply resent).
    receiver: Mutex<SyncReceiver>,
    /// Books (by document) whose EPUB was already fetched this run to map pages by text: tried
    /// once per run, so a failing download is not retried on every sync.
    layout_tried: Mutex<HashSet<String>>,
}

/// The open instances by state file. Weak, so once every handle is gone the next open reads
/// the file again (and recovers an interrupted sync).
fn instances() -> &'static Mutex<HashMap<PathBuf, Weak<Inner>>> {
    static INSTANCES: OnceLock<Mutex<HashMap<PathBuf, Weak<Inner>>>> = OnceLock::new();
    INSTANCES.get_or_init(Default::default)
}

/// One key per file however the path is spelled (Dart and native code build it separately).
fn instance_key(path: &Path) -> PathBuf {
    match (path.parent(), path.file_name()) {
        (Some(dir), Some(name)) => dir.canonicalize().map_or_else(|_| path.to_owned(), |dir| dir.join(name)),
        _ => path.to_owned(),
    }
}

fn control_bytes(control: Control) -> Vec<u8> {
    let mut buf = [0u8; protocol::MAX_CONTROL];
    control.encode(&mut buf).to_vec()
}

/// The SyncFailed control message, for when the app gives up on a sync itself (timeout).
#[frb(sync)]
pub fn sync_failed_control() -> Vec<u8> {
    control_bytes(Control::SyncFailed)
}

fn now_unix() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

impl SyncMarkApp {
    /// Load the state file at `path`, or start fresh if it does not exist.
    #[frb(sync)]
    pub fn open(path: String) -> Result<SyncMarkApp> {
        Self::open_at(path, now_unix())
    }

    pub(crate) fn open_at(path: String, now: i64) -> Result<SyncMarkApp> {
        let path = PathBuf::from(path);
        let key = instance_key(&path);
        let mut instances = instances().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(inner) = instances.get(&key).and_then(Weak::upgrade) {
            return Ok(SyncMarkApp { inner });
        }
        let mut saved = match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice::<Saved>(&bytes).with_context(|| format!("reading {}", path.display()))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Saved {
                device_id: format!("syncmark-{:x}", SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos())),
                companion: Companion::default(),
                bookmark: VirtualBookmark::new(now).state(),
                in_flight: None,
                device: None,
                use_phone_as_bookmark: false,
                session: None,
                remote: HashMap::new(),
                contact: Contact::default(),
                chapters: HashMap::new(),
                send_anyway: Vec::new(),
                no_text_layout: Vec::new(),
            },
            Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
        };
        if let Some(unsent) = saved.in_flight.take() {
            saved.companion.outbox.merge_unsent(unsent);
        }
        let app = SyncMarkApp { inner: Arc::new(Inner {
            path,
            state: Mutex::new(saved),
            receiver: Mutex::new(SyncReceiver::default()),
            layout_tried: Mutex::default(),
        }) };
        app.save(&app.lock())?;
        instances.retain(|_, inner| inner.strong_count() > 0);
        instances.insert(key, Arc::downgrade(&app.inner));
        Ok(app)
    }

    /// Stable id for this install; pass it with every [`Connection`] call.
    #[frb(sync)]
    pub fn device_id(&self) -> String {
        self.lock().device_id.clone()
    }

    #[frb(sync)]
    pub fn view(&self) -> BookmarkView {
        self.view_at(now_unix())
    }

    pub(crate) fn view_at(&self, now: i64) -> BookmarkView {
        view_of(&self.lock(), now)
    }

    /// Press an on-screen bookmark button. Reading time is recorded locally; nothing is sent.
    /// Up and Down also start or continue the reading session.
    #[frb(sync)]
    pub fn press(&self, button: Button) -> Result<BookmarkView> {
        self.press_at(button, now_unix())
    }

    pub(crate) fn press_at(&self, button: Button, now: i64) -> Result<BookmarkView> {
        let mut s = self.lock();
        if s.hardware_source() {
            bail!("the paired SyncMark is the page source; turn on \"Use phone as bookmark\" to use these buttons");
        }
        let input = match button {
            Button::Up => Input::Up,
            Button::Down => Input::Down,
            Button::NextSlot => Input::NextSlot,
        };
        let mut bookmark = VirtualBookmark::restore(s.bookmark);
        bookmark.press(input, now, &mut s.companion)?;
        s.bookmark = bookmark.state();
        if !matches!(button, Button::NextSlot) {
            s.touch_session(now);
        }
        self.save(&s)?;
        Ok(view_of(&s, now))
    }

    /// Start a reading session ("Start reading"): the lock-screen controller appears, and the
    /// current page is timed from now (time since the last press is not reading).
    #[frb(sync)]
    pub fn start_session(&self) -> Result<BookmarkView> {
        self.start_session_at(now_unix())
    }

    pub(crate) fn start_session_at(&self, now: i64) -> Result<BookmarkView> {
        let mut s = self.lock();
        if s.hardware_source() {
            bail!("the paired SyncMark is the page source; turn on \"Use phone as bookmark\" to read with the phone");
        }
        if s.session_at(now).is_none() {
            self.resume_virtual(&mut s, now);
            s.session = Some(ReadingSession::start(now));
        }
        self.save(&s)?;
        Ok(view_of(&s, now))
    }

    /// End the reading session (the lock-screen controller goes away). Nothing recorded is lost.
    #[frb(sync)]
    pub fn end_session(&self) -> Result<BookmarkView> {
        self.end_session_at(now_unix())
    }

    pub(crate) fn end_session_at(&self, now: i64) -> Result<BookmarkView> {
        let mut s = self.lock();
        if s.session.take().is_some() {
            self.save(&s)?;
        }
        Ok(view_of(&s, now))
    }

    /// Show `slot` (0-3) on the bookmark.
    #[frb(sync)]
    pub fn select_slot(&self, slot: u8) -> Result<BookmarkView> {
        if usize::from(slot) >= SLOTS {
            bail!("slot {slot} does not exist");
        }
        {
            let mut s = self.lock();
            if s.hardware_source() {
                // Only choosing which slot to look at (and assign books to): no reading time.
                s.bookmark.slot = slot;
                s.bookmark.page_since_s = (now_unix() - s.bookmark.epoch_unix).max(0) as u32;
                self.save(&s)?;
                return Ok(view_of(&s, now_unix()));
            }
        }
        let mut view = self.view();
        while view.slot != slot {
            view = self.press(Button::NextSlot)?;
        }
        Ok(view)
    }

    /// Set the current page directly ("Go to page", typed in the app or on the lock screen).
    /// The jump is not counted as reading time, but the page is queued as progress for the
    /// slot's book, and it starts or continues the reading session.
    #[frb(sync)]
    pub fn set_page(&self, page: u16) -> Result<BookmarkView> {
        self.set_page_at(page, now_unix())
    }

    pub(crate) fn set_page_at(&self, page: u16, now: i64) -> Result<BookmarkView> {
        let mut s = self.lock();
        if s.hardware_source() {
            bail!("the paired SyncMark is the page source; set the page on the bookmark");
        }
        let page = page.clamp(1, syncmark_core::MAX_PAGE);
        let mut state = s.bookmark;
        state.pages[usize::from(state.slot)] = page;
        state.page_since_s = (now - state.epoch_unix).max(0) as u32;
        s.bookmark = state;
        s.companion.page_entered(state.slot, page);
        s.touch_session(now);
        self.save(&s)?;
        Ok(view_of(&s, now))
    }

    /// Put a BookOrbit book in the current slot.
    /// `story` lines the paper edition up with the ebook (see [`fetch_outline`]); without it
    /// pages map proportionally, shifted by `page_offset`. The catalog's `download_url` and
    /// `book_id` are kept to read the ebook's chapters again ("Adjust sync") and fetch its cover.
    #[frb(sync)]
    #[allow(clippy::too_many_arguments, reason = "mirrors the setup screen's fields; flutter_rust_bridge makes them named in Dart")]
    pub fn assign_book(
        &self,
        document: String,
        title: String,
        total_pages: u16,
        page_offset: i16,
        story: Option<StorySetup>,
        download_url: Option<String>,
        book_id: Option<i64>,
    ) -> Result<BookmarkView> {
        let mut book = book_with(&document, &title, total_pages, page_offset, story, &[])?;
        if let Some(layout) = fetched_layout(download_url.as_deref()) {
            book = book.with_layout(layout);
        }
        book.download_url = download_url;
        book.book_id = book_id;
        let mut s = self.lock();
        let slot = s.bookmark.slot;
        self.retry_text_layout(&mut s, &book.document);
        s.companion.assign(slot, Some(book));
        self.save(&s)?;
        Ok(view_of(&s, now_unix()))
    }

    /// The current slot's book and how its pages map onto the ebook, if it has a book.
    #[frb(sync)]
    pub fn book_settings(&self) -> Option<BookSettings> {
        let s = self.lock();
        let book = s.companion.book(s.bookmark.slot)?;
        Some(BookSettings {
            document: book.document.clone(),
            title: book.title.clone(),
            total_pages: book.total_pages,
            page_offset: book.page_offset,
            story: book.story().map(|m| StorySetup {
                paper_first: m.paper_first,
                paper_last: m.paper_last,
                ebook_start: m.ebook_start,
                ebook_end: m.ebook_end,
            }),
            checkpoints: book.anchors().iter().map(|a| Checkpoint { paper_page: a.paper_page, ebook: a.ebook }).collect(),
            download_url: book.download_url.clone(),
            book_id: book.book_id,
            text_layout: book.layout().is_some(),
        })
    }

    /// "Adjust sync": replace how the current slot's book maps onto the ebook. Unlike
    /// [`Self::assign_book`] the page, reading history and anything queued are kept, and the
    /// current page is queued as progress under the new mapping, so the next sync corrects
    /// BookOrbit's position. `download_url` and `book_id`, when given, replace the ones kept for
    /// the book (e.g. found again in the library for a book added before they were kept).
    #[frb(sync)]
    pub fn update_book_settings(
        &self,
        total_pages: u16,
        page_offset: i16,
        story: Option<StorySetup>,
        checkpoints: Vec<Checkpoint>,
        download_url: Option<String>,
        book_id: Option<i64>,
    ) -> Result<BookmarkView> {
        self.change_book(|old| {
            let mut book = book_with(&old.document, &old.title, total_pages, page_offset, story, &checkpoints)?;
            book.download_url = download_url.or_else(|| old.download_url.clone());
            book.book_id = book_id.or(old.book_id);
            if let Some(layout) = fetched_layout(book.download_url.as_deref()).or_else(|| old.layout().cloned()) {
                book = book.with_layout(layout);
            }
            Ok(book)
        })
    }

    fn covers_dir(&self) -> PathBuf {
        self.inner.path.parent().unwrap_or(Path::new(".")).join("covers")
    }

    /// The cached cover of BookOrbit book `book_id`, as a file path, if one is cached. Does not
    /// touch the network; see [`Self::refresh_cover`].
    #[frb(sync)]
    pub fn cover_path(&self, book_id: i64) -> Option<String> {
        crate::covers::cached(&self.covers_dir(), book_id).map(|p| p.to_string_lossy().into_owned())
    }

    /// Bring the cached cover of `book_id` up to date with BookOrbit (revalidated with its ETag,
    /// at most once per `max_age_seconds`; `0` always asks) and return its path, `None` when the
    /// book has no cover. On a network error the cached cover stays.
    pub fn refresh_cover(&self, connection: Connection, book_id: i64, max_age_seconds: u32) -> Result<Option<String>> {
        let device_id = self.device_id();
        let path = crate::covers::refresh(&self.covers_dir(), book_id, now_unix(), i64::from(max_age_seconds), |etag| {
            client(&connection, &device_id).cover(book_id, etag)
        })?;
        Ok(path.map(|p| p.to_string_lossy().into_owned()))
    }

    /// Drop cached covers of books not in `library_ids` (BookOrbit book ids) nor in a slot.
    #[frb(sync)]
    pub fn prune_covers(&self, library_ids: Vec<i64>) -> Result<()> {
        let mut keep = library_ids;
        {
            let s = self.lock();
            keep.extend((0..SLOTS as u8).filter_map(|i| s.companion.book(i).and_then(|b| b.book_id)));
        }
        crate::covers::prune(&self.covers_dir(), &keep)
    }

    /// Add a checkpoint to the current slot's book: paper page `paper_page` starts at `ebook`
    /// (0-1), e.g. the `start` of a chapter from [`fetch_outline`]. Saved like
    /// [`Self::update_book_settings`].
    #[frb(sync)]
    pub fn add_checkpoint(&self, paper_page: u16, ebook: f64) -> Result<BookmarkView> {
        self.change_book(|old| Ok(old.clone().with_anchor(Anchor { paper_page, ebook })?))
    }

    /// Remove the checkpoint on `paper_page` from the current slot's book.
    #[frb(sync)]
    pub fn remove_checkpoint(&self, paper_page: u16) -> Result<BookmarkView> {
        self.change_book(|old| {
            if !old.anchors().iter().any(|a| a.paper_page == paper_page) {
                bail!("there is no checkpoint on page {paper_page}");
            }
            Ok(old.clone().without_anchor(paper_page))
        })
    }

    fn change_book(&self, change: impl FnOnce(&Book) -> Result<Book>) -> Result<BookmarkView> {
        let mut s = self.lock();
        let slot = s.bookmark.slot;
        let old = s.companion.book(slot).context("there is no book in this slot")?;
        let book = change(old)?;
        // A paired bookmark that never synced: its page is unknown, so send nothing yet.
        let known = !s.hardware_source() || s.device.as_ref().is_some_and(|d| d.status.is_some());
        let page = known.then(|| page_of(&s, slot));
        let before = s.companion.clone();
        let document = book.document.clone();
        s.companion.update_book(slot, book, page)?;
        self.retry_text_layout(&mut s, &document);
        if let Err(e) = self.save(&s) {
            s.companion = before;
            return Err(e);
        }
        Ok(view_of(&s, now_unix()))
    }

    /// Books set up before pages were mapped by the ebook's text (saved without a layout, but
    /// with the ebook's download link): fetch each EPUB, keep its text layout with the book
    /// (story mapping, checkpoints and offset unchanged, validated as "Adjust sync" does), and
    /// say whether anything changed. Run after a sync or ebook check, never before one: the
    /// download can take a while.
    ///
    /// The corrected position is queued only where BookOrbit still has this phone's own push
    /// for the slot's page (nobody moved the ebook since): an idle slot never overwrites
    /// progress made elsewhere. Then `true` means there is something to send.
    ///
    /// Not an EPUB (told from the file's first bytes, before downloading it) or an EPUB that
    /// cannot be read: remembered in the state, and not tried again until the book is set up or
    /// adjusted again. A network error: tried again on the next run.
    pub fn add_text_layouts(&self, connection: Connection) -> Result<bool> {
        Ok(self.add_text_layouts_with(&mut client(&connection, &self.device_id())))
    }

    pub(crate) fn add_text_layouts_with<B: EbookFiles>(&self, backend: &mut B) -> bool {
        let wanted: Vec<(String, String)> = {
            let s = self.lock();
            let mut tried = self.inner.layout_tried.lock().unwrap_or_else(|e| e.into_inner());
            (0..SLOTS as u8)
                .filter_map(|slot| s.companion.book(slot))
                .filter(|b| b.layout().is_none() && !s.no_text_layout.contains(&b.document))
                .filter_map(|b| Some((b.document.clone(), b.download_url.clone()?)))
                .filter(|(document, _)| tried.insert(document.clone()))
                .collect()
        };
        let mut queued = false;
        for (document, download_url) in wanted {
            // Off the lock: presses keep working.
            let layout = match backend.ebook_head(&download_url, EPUB_HEAD) {
                Err(_) => continue,
                Ok(head) if !looks_like_epub(&head) => None,
                Ok(_) => match backend.download_ebook(&download_url) {
                    Err(_) => continue,
                    Ok(epub) => syncmark_companion::epub::layout(&epub).ok().filter(|l| l.total_chars() > 0),
                },
            };
            let mut s = self.lock();
            let Some(layout) = layout else {
                if !s.no_text_layout.contains(&document) {
                    s.no_text_layout.push(document);
                    let _ = self.save(&s);
                }
                continue;
            };
            let before = s.companion.clone();
            let known = !s.hardware_source() || s.device.as_ref().is_some_and(|d| d.status.is_some());
            let (mut updated, mut requeued) = (false, false);
            for slot in 0..SLOTS as u8 {
                let Some(old) = s.companion.book(slot).filter(|b| b.document == document && b.layout().is_none()) else {
                    continue;
                };
                let Ok(book) = with_mapping_of(old).map(|b| b.with_layout(layout.clone())) else { continue };
                // Where we last put the ebook, and nobody moved it since: put it there by text.
                let page = page_of(&s, slot);
                let ours = s.remote.get(&document).and_then(|r| r.position.as_ref()).is_some_and(|p| p.own && p.exact_page == Some(page));
                let requeue = (known && ours).then_some(page);
                if s.companion.update_book(slot, book, requeue).is_ok() {
                    updated = true;
                    requeued |= requeue.is_some();
                }
            }
            if updated {
                if self.save(&s).is_ok() {
                    queued |= requeued;
                } else {
                    s.companion = before;
                }
            }
        }
        queued
    }

    /// The book was set up or adjusted again (its ebook perhaps picked again): try its text
    /// layout again on the next [`Self::add_text_layouts`].
    fn retry_text_layout(&self, s: &mut Saved, document: &str) {
        s.no_text_layout.retain(|d| d != document);
        self.inner.layout_tried.lock().unwrap_or_else(|e| e.into_inner()).remove(document);
    }

    #[frb(sync)]
    pub fn clear_slot(&self) -> Result<BookmarkView> {
        let mut s = self.lock();
        let slot = s.bookmark.slot;
        s.companion.assign(slot, None);
        self.save(&s)?;
        Ok(view_of(&s, now_unix()))
    }

    /// Send queued reading time and progress to BookOrbit. Button presses keep working while
    /// this runs; anything not sent stays queued.
    ///
    /// Furthest wins: before a queued page is pushed, BookOrbit's position for the book is
    /// read, and the page is dropped (not sent) when another device already has the ebook
    /// further on ([`SyncResult::held_back`]); the view then shows the ebook ahead. Afterwards
    /// the slots' books not checked for a minute are checked too, so the view says where the
    /// ebook is now.
    pub fn sync_now(&self, connection: Connection) -> Result<SyncResult> {
        self.sync_with(&mut client(&connection, &self.device_id()), now_unix())
    }

    pub(crate) fn sync_with<B: ProgressSync + syncmark_companion::ReadingStatsSync>(
        &self,
        backend: &mut B,
        now: i64,
    ) -> Result<SyncResult> {
        let (mut outbox, device_id, books, known, send_anyway) = {
            let mut s = self.lock();
            if s.in_flight.is_some() {
                bail!("a sync is already running");
            }
            let outbox = std::mem::take(&mut s.companion.outbox);
            s.in_flight = Some(outbox.clone());
            self.save(&s)?;
            (outbox, s.device_id.clone(), slot_books(&s), s.remote.clone(), s.send_anyway.clone())
        };

        let mut checked: Vec<(String, Remote)> = Vec::new();
        let mut held_back = 0;
        let mut error = None;
        for update in outbox.pending_progress().to_vec() {
            let previous = known.get(&update.document).and_then(|r| r.position.as_ref());
            match backend.pull_progress(&update.document) {
                Ok(progress) => {
                    let position = progress.map(|p| Position::pulled(&p, &device_id, previous));
                    let book = books.iter().find(|b| b.document == update.document);
                    if let (Some(book), Some(position)) = (book, &position) {
                        if position.holds_back(book, update.page) && !send_anyway.contains(&update.document) {
                            outbox.remove_progress(&update.document);
                            held_back += 1;
                        }
                    }
                    checked.push((update.document.clone(), Remote { position, checked_at: now }));
                }
                // Without knowing where the ebook is, push nothing: it could move it backwards.
                Err(e) => {
                    error = Some(e);
                    break;
                }
            }
        }
        let to_push = outbox.pending_progress().to_vec();
        let report = match error {
            Some(error) => FlushReport { error: Some(error), ..FlushReport::default() },
            None => outbox.flush(backend),
        };
        // The pushes went out in order: the first `progress_sent` are in BookOrbit now.
        for update in &to_push[..report.progress_sent] {
            checked.retain(|(d, _)| d != &update.document);
            let position = Position::pushed(update.percentage, update.page, now);
            checked.push((update.document.clone(), Remote { position: Some(position), checked_at: now }));
        }
        // Then where the other books are, unless just seen.
        let mut check_error = None;
        if report.error.is_none() {
            for book in &books {
                let fresh = checked.iter().any(|(d, _)| d == &book.document)
                    || known.get(&book.document).is_some_and(|r| now - r.checked_at < RECHECK_AFTER_SYNC_S);
                if fresh {
                    continue;
                }
                let previous = known.get(&book.document).and_then(|r| r.position.as_ref());
                match backend.pull_progress(&book.document) {
                    Ok(progress) => {
                        let position = progress.map(|p| Position::pulled(&p, &device_id, previous));
                        checked.push((book.document.clone(), Remote { position, checked_at: now }));
                    }
                    Err(e) => {
                        check_error = Some(e);
                        break;
                    }
                }
            }
        }

        let mut s = self.lock();
        s.in_flight = None;
        s.companion.outbox.merge_unsent(outbox);
        for (document, remote) in checked {
            record_remote(&mut s.remote, document, remote);
        }
        for update in &to_push[..report.progress_sent] {
            s.send_anyway.retain(|d| d != &update.document);
        }
        let error = report.error.or(check_error);
        s.contact.record(error.as_ref().map_or(Ok(()), Err), now);
        self.save(&s)?;
        Ok(SyncResult {
            stats_sent: report.stats_sent as u32,
            progress_sent: report.progress_sent as u32,
            unmatched: report.unmatched,
            retryable: error.as_ref().is_some_and(|e| e.is_retryable()),
            error: error.map(|e| e.to_string()),
            held_back,
        })
    }

    /// Check where BookOrbit has the books: the current slot's, or every slot's with
    /// `all_slots`. Books checked less than `max_age_seconds` ago are skipped (`0` always
    /// asks). Network errors do not fail the call: the view's `problem` says what went wrong,
    /// and the last known positions stay.
    pub fn refresh_remote(&self, connection: Connection, max_age_seconds: u32, all_slots: bool) -> Result<BookmarkView> {
        self.refresh_remote_with(&mut client(&connection, &self.device_id()), max_age_seconds, all_slots, now_unix())
    }

    pub(crate) fn refresh_remote_with<B: ProgressSync>(
        &self,
        backend: &mut B,
        max_age_seconds: u32,
        all_slots: bool,
        now: i64,
    ) -> Result<BookmarkView> {
        let (wanted, device_id, known) = {
            let s = self.lock();
            let current = s.companion.book(s.bookmark.slot).map(|b| b.document.clone());
            let mut wanted: Vec<String> = if all_slots { slot_books(&s).into_iter().map(|b| b.document).collect() } else { current.into_iter().collect() };
            wanted.retain(|d| s.remote.get(d).is_none_or(|r| now - r.checked_at >= i64::from(max_age_seconds)));
            (wanted, s.device_id.clone(), s.remote.clone())
        };
        if wanted.is_empty() {
            return Ok(self.view_at(now));
        }
        let mut checked = Vec::new();
        let mut result = Ok(());
        for document in wanted {
            let previous = known.get(&document).and_then(|r| r.position.as_ref());
            match backend.pull_progress(&document) {
                Ok(progress) => {
                    let position = progress.map(|p| Position::pulled(&p, &device_id, previous));
                    checked.push((document, Remote { position, checked_at: now }));
                }
                Err(e) => {
                    result = Err(e);
                    break;
                }
            }
        }
        let mut s = self.lock();
        for (document, remote) in checked {
            record_remote(&mut s.remote, document, remote);
        }
        s.contact.record(result.as_ref().copied(), now);
        self.save(&s)?;
        Ok(view_of(&s, now))
    }

    /// "Move bookmark to page N": the ebook is ahead, so put the on-screen bookmark on the
    /// ebook's page. Not reading time, and nothing is sent (BookOrbit already has it).
    #[frb(sync)]
    pub fn follow_ebook(&self) -> Result<BookmarkView> {
        self.follow_ebook_at(now_unix())
    }

    pub(crate) fn follow_ebook_at(&self, now: i64) -> Result<BookmarkView> {
        let mut s = self.lock();
        if s.hardware_source() {
            bail!("the paired SyncMark is the page source; turn it to the ebook's page on the bookmark");
        }
        let slot = s.bookmark.slot;
        let page = ebook_of(&s, slot).page.context("BookOrbit has no position for this book")?;
        let mut state = s.bookmark;
        state.pages[usize::from(slot)] = page;
        state.page_since_s = (now - state.epoch_unix).max(0) as u32;
        s.bookmark = state;
        s.companion.caught_up_with_remote(slot, page);
        if let Some(document) = s.companion.book(slot).map(|b| b.document.clone()) {
            s.send_anyway.retain(|d| d != &document);
        }
        self.save(&s)?;
        Ok(view_of(&s, now))
    }

    /// "Send page": queue the current paper page for BookOrbit even if it was sent before, e.g.
    /// to move the ebook back to the paper book on purpose. Sync afterwards.
    #[frb(sync)]
    pub fn send_page(&self) -> Result<BookmarkView> {
        let mut s = self.lock();
        let slot = s.bookmark.slot;
        if s.hardware_source() && s.device.as_ref().is_none_or(|d| d.status.is_none()) {
            bail!("the bookmark has not synced yet, so its page is not known");
        }
        let page = page_of(&s, slot);
        if !s.companion.send_page(slot, page) {
            bail!("there is no book in this slot");
        }
        // The reader chose this page over the ebook's: the next sync pushes it even if the ebook
        // is further on.
        if let Some(document) = s.companion.book(slot).map(|b| b.document.clone()) {
            if !s.send_anyway.contains(&document) {
                s.send_anyway.push(document);
            }
        }
        self.save(&s)?;
        Ok(view_of(&s, now_unix()))
    }

    /// Keep an ebook's table of contents (from [`fetch_outline`]) to name the chapter the ebook
    /// is in. Only books in a slot (and this one) are kept.
    #[frb(sync)]
    pub fn remember_outline(&self, document: String, entries: Vec<OutlineItem>) -> Result<()> {
        let mut s = self.lock();
        let document = document.to_ascii_lowercase();
        let chapters = entries.into_iter().map(|e| Chapter { title: e.title, depth: e.depth, start: e.start }).collect();
        s.chapters.insert(document.clone(), chapters);
        let in_slots: Vec<String> = slot_books(&s).into_iter().map(|b| b.document).collect();
        s.chapters.retain(|d, _| *d == document || in_slots.contains(d));
        self.save(&s)
    }

    /// For the paired bookmark, after the titles: where the ebook is for every slot, as a
    /// RemotePage control message (page 0 when unknown or the slot is empty).
    #[frb(sync)]
    pub fn remote_page_controls(&self) -> Vec<Vec<u8>> {
        let s = self.lock();
        (0..SLOTS as u8)
            .map(|slot| {
                let ebook = ebook_of(&s, slot);
                // The device shows "ebook ahead" for any page past its own and "in sync" only
                // for its own page. So in sync (one page either way, or our own push read back)
                // sends the paper page itself; otherwise never more than the paper page unless
                // the ebook is really ahead.
                let paper = |p: u16| (i32::from(p) - ebook.pages_apart).clamp(1, i32::from(u16::MAX)) as u16;
                let page = match (ebook.state, ebook.page) {
                    (EbookState::EbookAhead, Some(p)) => p,
                    (EbookState::InSync, Some(p)) => paper(p),
                    (_, Some(p)) => p.min(paper(p)),
                    (_, None) => 0,
                };
                let mut buf = [0u8; protocol::MAX_CONTROL];
                RemotePage { slot, page }.encode(&mut buf).to_vec()
            })
            .collect()
    }

    // --- SyncMark hardware --------------------------------------------------------------------

    /// Remember the bonded bookmark. `id` is the BLE plugin's identifier (iOS: CoreBluetooth
    /// UUID, Android: MAC address). Pages then come from the hardware.
    #[frb(sync)]
    pub fn pair_device(&self, id: String, name: String) -> Result<BookmarkView> {
        let mut s = self.lock();
        let same = s.device.as_ref().is_some_and(|d| d.id == id);
        if !same {
            s.device = Some(PairedDevice { id, name, status: None });
        }
        s.use_phone_as_bookmark = false;
        // The hardware is the page source now: no lock-screen session.
        s.session = None;
        self.save(&s)?;
        Ok(view_of(&s, now_unix()))
    }

    /// Forget the paired bookmark (the OS bond is removed by the Dart side). The on-screen
    /// bookmark becomes the page source again.
    #[frb(sync)]
    pub fn unpair_device(&self) -> Result<BookmarkView> {
        let mut s = self.lock();
        s.device = None;
        s.use_phone_as_bookmark = false;
        self.resume_virtual(&mut s, now_unix());
        self.save(&s)?;
        Ok(view_of(&s, now_unix()))
    }

    /// Use the on-screen bookmark (`true`) or the paired hardware (`false`) as the page source.
    #[frb(sync)]
    pub fn set_use_phone_as_bookmark(&self, enabled: bool) -> Result<BookmarkView> {
        let mut s = self.lock();
        if enabled && !s.use_phone_as_bookmark {
            // Time spent with the hardware as source is not phone reading time.
            self.resume_virtual(&mut s, now_unix());
        }
        if !enabled && s.device.is_some() {
            s.session = None;
        }
        s.use_phone_as_bookmark = enabled;
        self.save(&s)?;
        Ok(view_of(&s, now_unix()))
    }

    fn resume_virtual(&self, s: &mut Saved, now: i64) {
        let mut bookmark = VirtualBookmark::restore(s.bookmark);
        bookmark.resume(now);
        s.bookmark = bookmark.state();
    }

    /// A new BLE connection to the bookmark: drop any half-received sync.
    #[frb(sync)]
    pub fn begin_hardware_sync(&self) {
        *self.receiver() = SyncReceiver::default();
    }

    /// Feed one `frames` notification. When the sync is complete it is accepted into the
    /// companion and the state file is saved *before* the Ack is returned, so acknowledged
    /// events are never lost.
    #[frb(sync)]
    pub fn receive_frame(&self, frame: Vec<u8>) -> FrameOutcome {
        self.receive_frame_at(&frame, now_unix())
    }

    fn receive_frame_at(&self, frame: &[u8], now: i64) -> FrameOutcome {
        let failed = |error: String| FrameOutcome {
            control: Some(control_bytes(Control::SyncFailed)),
            titles: Vec::new(),
            summary: None,
            error: Some(error),
        };
        // Bind first: a guard in the match scrutinee would live through the arms.
        let received = self.receiver().receive(frame);
        let completed = match received {
            Ok(None) => return FrameOutcome { control: None, titles: Vec::new(), summary: None, error: None },
            Ok(Some(completed)) => completed,
            Err(e) => {
                *self.receiver() = SyncReceiver::default();
                return failed(e.to_string());
            }
        };

        let mut s = self.lock();
        let before = (s.companion.clone(), s.device.clone());
        let accepted = s.companion.accept(&completed, now);
        let status = HardwareStatus {
            synced_at: now,
            slot: completed.status.slot,
            pages: completed.status.pages.to_vec(),
            battery_mv: accepted.battery_mv,
            events: completed.events.len() as u32,
            dropped_on_device: accepted.dropped_on_device,
            clock_resets: accepted.clock_resets,
        };
        if let Some(device) = s.device.as_mut() {
            device.status = Some(status);
        }
        if let Err(e) = self.save(&s) {
            // Not saved, so not acknowledged: the bookmark keeps the events and sends them again.
            (s.companion, s.device) = before;
            return failed(format!("{e:#}"));
        }
        let titles = (0..SLOTS as u8)
            .map(|slot| {
                let title = s.companion.book(slot).map_or(Title::empty(slot), |b| Title::new(slot, &b.title));
                let mut buf = [0u8; protocol::MAX_CONTROL];
                title.encode(&mut buf).to_vec()
            })
            .collect();
        FrameOutcome {
            control: Some(control_bytes(Control::Ack { count: accepted.ack })),
            titles,
            summary: Some(HardwareSyncSummary {
                events: completed.events.len() as u32,
                stats_queued: accepted.stats_queued as u32,
                held: accepted.held as u32,
                battery_mv: accepted.battery_mv,
                clock_resets: accepted.clock_resets,
                dropped_on_device: accepted.dropped_on_device,
            }),
            error: None,
        }
    }

    fn receiver(&self) -> std::sync::MutexGuard<'_, SyncReceiver> {
        self.inner.receiver.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    #[cfg(test)]
    pub(crate) fn queued(&self) -> Outbox {
        self.lock().companion.outbox.clone()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Saved> {
        // A panic while holding the lock leaves consistent-enough data; keep going.
        self.inner.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn save(&self, saved: &Saved) -> Result<()> {
        let path = &self.inner.path;
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec(saved)?).with_context(|| format!("writing {}", tmp.display()))?;
        std::fs::rename(&tmp, path).with_context(|| format!("saving {}", path.display()))?;
        Ok(())
    }
}

/// The page to show for `slot`: the hardware's from its last sync when it is the page source,
/// otherwise the on-screen bookmark's.
fn page_of(s: &Saved, slot: u8) -> u16 {
    let hardware_page = s.device.as_ref().and_then(|d| d.status.as_ref()).and_then(|st| st.pages.get(usize::from(slot)).copied());
    match (s.hardware_source(), hardware_page) {
        (true, Some(page)) => page,
        // Paired but never synced: the page is unknown until the first sync; show 1.
        (true, None) => 1,
        (false, _) => s.bookmark.pages[usize::from(slot)],
    }
}

/// After a sync, books checked more recently than this are not asked about again.
const RECHECK_AFTER_SYNC_S: i64 = 60;

/// The books in the slots, each once.
fn slot_books(s: &Saved) -> Vec<Book> {
    let mut books: Vec<Book> = Vec::new();
    for slot in 0..SLOTS as u8 {
        if let Some(book) = s.companion.book(slot) {
            if !books.iter().any(|b| b.document == book.document) {
                books.push(book.clone());
            }
        }
    }
    books
}

/// Keep `remote` unless something newer is known already (a push that finished while this
/// pull was on its way).
fn record_remote(known: &mut HashMap<String, Remote>, document: String, remote: Remote) {
    if known.get(&document).is_none_or(|old| old.checked_at <= remote.checked_at) {
        known.insert(document, remote);
    }
}

/// How `slot`'s paper page compares with the ebook, as last checked.
fn ebook_of(s: &Saved, slot: u8) -> EbookView {
    let mut view = EbookView {
        state: EbookState::NoBook,
        page: None,
        pages_apart: 0,
        percentage: None,
        chapter: None,
        device: None,
        moved_at: None,
        checked_at: None,
        queued: false,
    };
    let Some(book) = s.companion.book(slot) else { return view };
    let has = |o: &Outbox| o.pending_progress().iter().any(|p| p.document == book.document);
    view.queued = has(&s.companion.outbox) || s.in_flight.as_ref().is_some_and(has);
    let Some(remote) = s.remote.get(&book.document) else {
        view.state = if view.queued { EbookState::PaperAhead } else { EbookState::NotChecked };
        return view;
    };
    view.checked_at = Some(remote.checked_at);
    let Some(position) = &remote.position else {
        // Checked: BookOrbit has nothing for the book yet.
        view.state = EbookState::PaperAhead;
        return view;
    };
    let paper = page_of(s, slot);
    let page = position.page(book);
    view.page = Some(page);
    view.pages_apart = i32::from(page) - i32::from(paper);
    view.percentage = Some(position.percentage);
    view.chapter = s.chapters.get(&book.document).and_then(|c| chapter_at(c, position.percentage)).map(str::to_owned);
    view.device = position.device.clone();
    view.moved_at = position.updated_at;
    let paper_unknown = s.hardware_source() && s.device.as_ref().is_none_or(|d| d.status.is_none());
    view.state = match position.compare(book, paper) {
        _ if paper_unknown => EbookState::NotChecked,
        Compared::EbookAhead if s.send_anyway.contains(&book.document) => EbookState::PaperAhead,
        // A page turned since the check is not "in sync" yet, even one page from the ebook.
        Compared::InSync if view.queued && page != paper => EbookState::PaperAhead,
        Compared::InSync => EbookState::InSync,
        Compared::PaperAhead => EbookState::PaperAhead,
        Compared::EbookAhead => EbookState::EbookAhead,
    };
    view
}

fn view_of(s: &Saved, now: i64) -> BookmarkView {
    let slot = s.bookmark.slot;
    let page = page_of(s, slot);
    let book = s.companion.book(slot);
    let in_flight = s.in_flight.as_ref();
    let slots = (0..SLOTS as u8)
        .map(|i| {
            let page = page_of(s, i);
            let book = s.companion.book(i);
            SlotSummary {
                title: book.map(|b| b.title.clone()),
                document: book.map(|b| b.document.clone()),
                book_id: book.and_then(|b| b.book_id),
                page,
                percentage: book.map(|b| b.percentage(page)),
                ebook: ebook_of(s, i),
            }
        })
        .collect();
    BookmarkView {
        slot,
        slots,
        page,
        percentage: book.map(|b| b.percentage(page)),
        book: book.map(|b| SlotBook {
            title: b.title.clone(),
            document: b.document.clone(),
            total_pages: b.total_pages,
            page_offset: b.page_offset,
            story_first_page: b.story().map(|s| s.paper_first),
            story_last_page: b.story().map(|s| s.paper_last),
            checkpoints: b.anchors().len() as u32,
            book_id: b.book_id,
        }),
        pending_stats: (s.companion.outbox.pending_stats() + in_flight.map_or(0, Outbox::pending_stats)) as u32,
        pending_progress: (s.companion.outbox.pending_progress().len() + in_flight.map_or(0, |o| o.pending_progress().len())) as u32,
        pending_reading_seconds: u32::try_from(s.companion.outbox.pending_seconds() + in_flight.map_or(0, Outbox::pending_seconds))
            .unwrap_or(u32::MAX),
        sync_in_progress: in_flight.is_some(),
        hardware_source: s.hardware_source(),
        use_phone_as_bookmark: s.use_phone_as_bookmark,
        device: s.device.as_ref().map(|d| DeviceView {
            id: d.id.clone(),
            name: d.name.clone(),
            last_sync: d.status.as_ref().map(|st| st.synced_at),
            status: d.status.clone(),
        }),
        session: s.session_at(now).map(|session| SessionView {
            started_at: session.started_at,
            page_started_at: s.bookmark.epoch_unix + i64::from(s.bookmark.page_since_s),
            last_activity: session.last_activity,
            ends_at: session.ends_at(s.idle_limit()),
        }),
        ebook: ebook_of(s, slot),
        problem: s.contact.problem.clone(),
        last_contact: s.contact.ok_at,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T0: i64 = 1_800_000_000;
    const DOC: &str = "0123456789abcdef0123456789abcdef";

    #[test]
    fn state_survives_reopen_and_unfinished_sync_is_recovered() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("syncmark.json").to_string_lossy().into_owned();

        let app = SyncMarkApp::open_at(path.clone(), T0).unwrap();
        app.assign_book(DOC.into(), "Dune".into(), 400, 0, None, None, None).unwrap();
        app.press_at(Button::Up, T0 + 60).unwrap();
        let view = app.press_at(Button::Up, T0 + 120).unwrap();
        assert_eq!((view.page, view.pending_stats, view.pending_progress), (3, 2, 1));
        let device_id = app.device_id();

        // Simulate a crash mid-sync: the outbox was moved to in_flight and saved.
        {
            let mut s = app.lock();
            let outbox = std::mem::take(&mut s.companion.outbox);
            s.in_flight = Some(outbox);
            app.save(&s).unwrap();
        }
        drop(app);

        let app = SyncMarkApp::open_at(path, T0 + 500).unwrap();
        let view = app.view();
        assert_eq!((view.page, view.pending_stats, view.pending_progress, view.sync_in_progress), (3, 2, 1, false));
        assert_eq!(view.book.unwrap().title, "Dune");
        assert_eq!(app.device_id(), device_id);
    }

    #[test]
    fn view_summarises_every_slot_and_the_reading_time_to_send() {
        let dir = tempfile::tempdir().unwrap();
        let app = SyncMarkApp::open_at(dir.path().join("s.json").to_string_lossy().into_owned(), T0).unwrap();
        app.assign_book(DOC.into(), "Dune".into(), 400, 0, None, None, None).unwrap();
        app.press_at(Button::Up, T0 + 60).unwrap();
        let view = app.press_at(Button::Up, T0 + 150).unwrap();
        assert_eq!(view.pending_reading_seconds, 60 + 90, "the gaps between page turns");

        let view = app.select_slot(2).unwrap();
        assert_eq!(view.slots.len(), 4);
        let dune = &view.slots[0];
        assert_eq!((dune.title.as_deref(), dune.document.as_deref(), dune.page), (Some("Dune"), Some(DOC), 3));
        assert_eq!(dune.percentage, Some(3.0 / 400.0));
        assert!(view.slots[2].title.is_none() && view.slots[2].percentage.is_none());
        assert_eq!(view.slots[2].page, view.page, "the current slot's summary matches the view");
    }

    #[test]
    fn select_slot_and_reject_bad_document() {
        let dir = tempfile::tempdir().unwrap();
        let app = SyncMarkApp::open_at(dir.path().join("s.json").to_string_lossy().into_owned(), T0).unwrap();
        assert_eq!(app.select_slot(2).unwrap().slot, 2);
        assert!(app.select_slot(9).is_err());
        assert!(app.assign_book("nope".into(), "x".into(), 10, 0, None, None, None).is_err());
    }

    #[test]
    fn story_mapping_is_applied_and_validated() {
        let dir = tempfile::tempdir().unwrap();
        let app = SyncMarkApp::open_at(dir.path().join("s.json").to_string_lossy().into_owned(), T0).unwrap();
        let story = |first, last| StorySetup { paper_first: first, paper_last: last, ebook_start: 0.125, ebook_end: 0.75 };
        let view = app.assign_book(DOC.into(), "Dune".into(), 320, 0, Some(story(11, 250)), None, None).unwrap();
        let book = view.book.unwrap();
        assert_eq!((book.story_first_page, book.story_last_page), (Some(11), Some(250)));

        let view = app.set_page(251).unwrap();
        assert_eq!(view.percentage, Some(0.75), "first page after the story = end of the ebook's story");
        assert!(app.assign_book(DOC.into(), "Dune".into(), 320, 0, Some(story(250, 11)), None, None).is_err());
        assert!(app.assign_book(DOC.into(), "Dune".into(), 320, 0, Some(story(11, 400)), None, None).is_err());
    }

    fn err_text<T>(result: Result<T>) -> String {
        match result {
            Ok(_) => panic!("expected an error"),
            Err(e) => e.to_string(),
        }
    }

    fn story_11_250() -> StorySetup {
        StorySetup { paper_first: 11, paper_last: 250, ebook_start: 0.125, ebook_end: 0.75 }
    }

    #[test]
    fn book_settings_round_trip_with_the_download_url() {
        let dir = tempfile::tempdir().unwrap();
        let (app, path) = temp_app(&dir);
        assert!(app.book_settings().is_none());
        app.assign_book(DOC.into(), "Dune".into(), 320, 0, Some(story_11_250()), Some("/api/v1/books/7/download".into()), Some(7)).unwrap();
        let settings = app.book_settings().unwrap();
        assert_eq!((settings.document.as_str(), settings.title.as_str(), settings.total_pages), (DOC, "Dune", 320));
        assert_eq!(settings.story, Some(story_11_250()));
        assert!(settings.checkpoints.is_empty());
        assert_eq!(settings.download_url.as_deref(), Some("/api/v1/books/7/download"));

        // Kept across a reopen.
        drop(app);
        let app = SyncMarkApp::open_at(path, T0).unwrap();
        let settings = app.book_settings().unwrap();
        assert_eq!((settings.download_url.as_deref(), settings.book_id), (Some("/api/v1/books/7/download"), Some(7)));
        let view = app.view();
        assert_eq!((view.book.unwrap().book_id, view.slots[0].book_id, view.slots[1].book_id), (Some(7), Some(7), None));
        assert!(app.select_slot(1).unwrap().book.is_none());
        assert!(app.book_settings().is_none(), "the current slot's book only");
    }

    #[test]
    fn covers_are_cached_next_to_the_state_file_and_pruned() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = temp_app(&dir);
        let covers = dir.path().join("covers");
        app.assign_book(DOC.into(), "Dune".into(), 320, 0, None, None, Some(7)).unwrap();
        assert_eq!(app.cover_path(7), None);
        for id in [7, 8, 9] {
            crate::covers::refresh(&covers, id, T0, 86_400, |_| {
                Ok(syncmark_companion::Cover::Image { bytes: vec![1], content_type: "image/jpeg".into(), etag: Some("\"5\"".into()) })
            })
            .unwrap();
        }
        assert_eq!(app.cover_path(7), Some(covers.join("7-5.jpg").to_string_lossy().into_owned()));
        // 8 is still in the library, 7 is in a slot, 9 is gone.
        app.prune_covers(vec![8]).unwrap();
        assert!(app.cover_path(7).is_some() && app.cover_path(8).is_some() && app.cover_path(9).is_none());
        // Offline: the cached cover stays.
        let offline =
            Connection { server_url: "http://127.0.0.1:9".into(), username: "u".into(), key: "k".into(), device_model: "t".into() };
        assert!(app.refresh_cover(offline, 7, 0).is_err());
        assert!(app.cover_path(7).is_some());
    }

    #[test]
    fn books_saved_before_download_urls_load_without_one() {
        let dir = tempfile::tempdir().unwrap();
        let (app, path) = temp_app(&dir);
        app.assign_book(DOC.into(), "Dune".into(), 320, 0, None, Some("/d".into()), None).unwrap();
        drop(app);
        // Strip the new fields, as an older app version saved them.
        let json = std::fs::read_to_string(&path).unwrap().replace(r#","download_url":"/d""#, "");
        assert!(!json.contains("download_url") && !json.contains("anchors"));
        std::fs::write(&path, json).unwrap();
        let app = SyncMarkApp::open_at(path, T0).unwrap();
        let settings = app.book_settings().unwrap();
        assert_eq!((settings.download_url, settings.checkpoints.len(), settings.total_pages), (None, 0, 320));
    }

    #[test]
    fn adjusting_sync_keeps_page_and_history_and_queues_the_corrected_position() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = temp_app(&dir);
        app.assign_book(DOC.into(), "Dune".into(), 320, 0, Some(story_11_250()), Some("/d".into()), None).unwrap();
        app.set_page_at(130, T0 + 10).unwrap();
        app.press_at(Button::Up, T0 + 70).unwrap();
        let before = app.press_at(Button::Up, T0 + 130).unwrap();
        assert_eq!((before.page, before.pending_stats, before.pending_progress), (132, 2, 1));

        // Page 131 is where chapter 12 starts in the ebook (60 %), not 43.75 % as the story says.
        let view =
            app.update_book_settings(320, 0, Some(story_11_250()), vec![Checkpoint { paper_page: 131, ebook: 0.6 }], None, None).unwrap();
        assert_eq!((view.page, view.pending_stats, view.pending_progress), (132, 2, 1), "page and reading time kept");
        assert_eq!(view.book.as_ref().unwrap().checkpoints, 1);
        let expected = 0.6 + (0.75 - 0.6) / (250.0 - 130.0);
        assert!((view.percentage.unwrap() - expected).abs() < 1e-12);
        let queued = app.queued();
        assert_eq!(queued.pending_progress()[0].page, 132);
        assert_eq!(queued.pending_progress()[0].percentage, view.percentage.unwrap(), "the corrected position is queued");
        assert_eq!(app.book_settings().unwrap().download_url.as_deref(), Some("/d"), "kept when not given");

        // Add and remove single checkpoints.
        let view = app.add_checkpoint(200, 0.7).unwrap();
        assert_eq!(view.book.unwrap().checkpoints, 2);
        let pages: Vec<u16> = app.book_settings().unwrap().checkpoints.iter().map(|c| c.paper_page).collect();
        assert_eq!(pages, [131, 200]);
        let err = err_text(app.add_checkpoint(150, 0.75));
        assert!(err.contains("inside the ebook's story"), "{err}");
        let err = err_text(app.add_checkpoint(150, 0.72));
        assert!(err.contains("same order"), "{err}");
        assert!(err_text(app.add_checkpoint(131, 0.61)).contains("already a checkpoint on page 131"));
        assert_eq!(app.remove_checkpoint(131).unwrap().book.unwrap().checkpoints, 1);
        assert!(app.remove_checkpoint(131).is_err());
        assert_eq!(app.view().pending_stats, 2);

        // Invalid settings change nothing.
        assert!(app
            .update_book_settings(320, 0, Some(story_11_250()), vec![Checkpoint { paper_page: 5, ebook: 0.6 }], None, None)
            .is_err());
        assert_eq!(app.book_settings().unwrap().checkpoints, vec![Checkpoint { paper_page: 200, ebook: 0.7 }]);

        // Settings can drop the story and keep checkpoints, and set a download URL.
        app.update_book_settings(300, 0, None, vec![Checkpoint { paper_page: 151, ebook: 0.25 }], Some("/new".into()), None).unwrap();
        let settings = app.book_settings().unwrap();
        assert_eq!((settings.total_pages, settings.story, settings.download_url.as_deref()), (300, None, Some("/new")));
        assert_eq!(app.view().percentage, Some(131.0 / 150.0 * 0.25), "page 132: 131 pages behind, before the checkpoint");
    }

    #[test]
    fn adjusting_sync_needs_a_book_and_a_known_page() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = temp_app(&dir);
        assert!(app.update_book_settings(300, 0, None, vec![], None, None).is_err());
        assert!(app.add_checkpoint(10, 0.1).is_err());

        // A paired bookmark that never synced: the page is unknown, so nothing is queued.
        app.assign_book(DOC.into(), "Dune".into(), 300, 0, None, None, None).unwrap();
        app.pair_device("AA".into(), "SyncMark".into()).unwrap();
        let view = app.add_checkpoint(100, 0.5).unwrap();
        assert_eq!(view.pending_progress, 0);
    }

    #[test]
    fn preview_checks_settings_without_saving() {
        assert_eq!(preview_percentage(320, 0, Some(story_11_250()), vec![Checkpoint { paper_page: 131, ebook: 0.6 }], 131, None).unwrap(), 0.6);
        assert_eq!(preview_percentage(400, 0, None, vec![], 100, None).unwrap(), 0.25);
        let err = preview_percentage(320, 0, Some(story_11_250()), vec![Checkpoint { paper_page: 300, ebook: 0.6 }], 1, None).unwrap_err();
        assert!(err.to_string().contains("page from 12 to 250"), "{err}");
        assert!(preview_percentage(0, 0, None, vec![], 1, None).is_err());
    }

    struct NoDisplay;
    impl syncmark_core::Display for NoDisplay {
        fn show(&mut self, _: &syncmark_core::Screen) {}
    }

    /// The BLE notifications a real bookmark sends on a Sync press.
    #[derive(Default)]
    struct Notifications(Vec<Vec<u8>>);
    impl syncmark_core::Transmitter for Notifications {
        type Error = ();
        fn send(&mut self, frame: &[u8]) -> Result<(), ()> {
            self.0.push(frame.to_vec());
            Ok(())
        }
    }

    fn temp_app(dir: &tempfile::TempDir) -> (SyncMarkApp, String) {
        let path = dir.path().join("s.json").to_string_lossy().into_owned();
        (SyncMarkApp::open_at(path.clone(), T0).unwrap(), path)
    }

    #[test]
    fn hardware_sync_round_trip_clears_the_bookmark_and_queues_stats() {
        use syncmark_core::Bookmark;

        let dir = tempfile::tempdir().unwrap();
        let (app, path) = temp_app(&dir);
        app.assign_book(DOC.into(), "Dune".into(), 400, 0, None, None, None).unwrap();
        app.pair_device("AA:BB:CC:DD:EE:FF".into(), "SyncMark".into()).unwrap();

        // The hardware: 30 page turns a minute apart (more than one Events frame), then Sync.
        let mut bookmark = Bookmark::<64>::new(0);
        let mut link = Notifications::default();
        for n in 1..=30 {
            bookmark.handle(Input::Up, n * 60, &mut NoDisplay, &mut link);
        }
        bookmark.set_battery_mv(3900);
        bookmark.handle(Input::Sync, 30 * 60 + 5, &mut NoDisplay, &mut link);
        assert_eq!(link.0.len(), 3, "status + 2 events frames");
        assert_eq!(bookmark.pending().len(), 31);

        // The phone: every notification through the FFI; only the last one completes the sync.
        app.begin_hardware_sync();
        let mut outcomes: Vec<FrameOutcome> = link.0.iter().map(|f| app.receive_frame_at(f, T0 + 10_000)).collect();
        let last = outcomes.pop().unwrap();
        assert!(outcomes.iter().all(|o| o.control.is_none() && o.error.is_none()));
        assert!(last.error.is_none(), "{:?}", last.error);
        let summary = last.summary.unwrap();
        // 30 pages read; the 5 s between the last turn and the Sync ended in no page turn, so they
        // are not reading (see syncmark_companion::reading).
        assert_eq!((summary.events, summary.stats_queued, summary.battery_mv), (31, 30, Some(3900)));

        // Every slot's title goes along: the book in slot 1, empty for the others.
        let titles: Vec<Title> = last.titles.iter().map(|t| Title::decode(t).unwrap()).collect();
        assert_eq!(titles.iter().map(|t| (t.slot, t.as_str())).collect::<Vec<_>>(), [(0, "Dune"), (1, ""), (2, ""), (3, "")]);
        assert!(outcomes.iter().all(|o| o.titles.is_empty()), "only with the answer");

        // Back on the bookmark: the Ack clears what was synced.
        let control = Control::decode(&last.control.unwrap()).unwrap();
        assert_eq!(control, Control::Ack { count: 31 });
        bookmark.handle(control.input(), 30 * 60 + 6, &mut NoDisplay, &mut link);
        assert!(bookmark.pending().is_empty());

        // The phone saved before acking: a fresh open sees the stats and the hardware status.
        drop(app);
        let app = SyncMarkApp::open_at(path, T0 + 20_000).unwrap();
        let view = app.view();
        assert_eq!((view.pending_stats, view.pending_progress), (30, 1));
        assert!(view.hardware_source);
        assert_eq!(view.page, 31, "the hardware's page, not the on-screen bookmark's");
        let device = view.device.unwrap();
        assert_eq!(device.id, "AA:BB:CC:DD:EE:FF");
        assert_eq!(device.last_sync, Some(T0 + 10_000));
        let status = device.status.unwrap();
        assert_eq!((status.pages, status.battery_mv, status.events), (vec![31, 1, 1, 1], Some(3900), 31));
    }

    #[test]
    fn undecodable_frame_answers_sync_failed() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = temp_app(&dir);
        let outcome = app.receive_frame_at(&[9, 9, 9], T0);
        assert_eq!(outcome.control.as_deref(), Some(&sync_failed_control()[..]));
        assert_eq!(Control::decode(&sync_failed_control()), Ok(Control::SyncFailed));
        assert!(outcome.error.is_some() && outcome.summary.is_none());
        assert_eq!(app.view().pending_stats, 0);
    }

    #[test]
    fn unsaved_sync_is_not_acked() {
        use syncmark_core::Bookmark;

        let dir = tempfile::tempdir().unwrap();
        let (app, _) = temp_app(&dir);
        app.assign_book(DOC.into(), "Dune".into(), 400, 0, None, None, None).unwrap();
        let mut bookmark = Bookmark::<8>::new(0);
        let mut link = Notifications::default();
        bookmark.handle(Input::Up, 60, &mut NoDisplay, &mut link);
        bookmark.handle(Input::Sync, 120, &mut NoDisplay, &mut link);

        // The state file cannot be written: its directory is gone.
        drop(dir);
        let mut last = None;
        for frame in &link.0 {
            last = Some(app.receive_frame_at(frame, T0 + 500));
        }
        let last = last.unwrap();
        assert_eq!(Control::decode(&last.control.unwrap()), Ok(Control::SyncFailed));
        assert!(last.error.is_some());
        assert_eq!(app.view().pending_stats, 0, "the in-memory accept was rolled back");
    }

    #[test]
    fn page_source_follows_pairing_and_the_toggle() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = temp_app(&dir);
        app.press_at(Button::Up, T0 + 60).unwrap();
        assert!(!app.view().hardware_source);

        let view = app.pair_device("ios-uuid".into(), "SyncMark".into()).unwrap();
        assert!(view.hardware_source && !view.use_phone_as_bookmark);
        assert!(app.press_at(Button::Up, T0 + 120).is_err(), "on-screen buttons are off");
        assert!(app.set_page(5).is_err());
        assert_eq!(app.select_slot(2).unwrap().slot, 2, "slots can still be chosen");
        assert_eq!(app.view().pending_stats, 0, "choosing a slot is not reading");

        let view = app.set_use_phone_as_bookmark(true).unwrap();
        assert!(!view.hardware_source && view.use_phone_as_bookmark);
        assert!(app.press_at(Button::Up, T0 + 180).is_ok());

        let view = app.unpair_device().unwrap();
        assert!(view.device.is_none() && !view.hardware_source && !view.use_phone_as_bookmark);
    }

    #[test]
    fn one_shared_instance_per_state_file() {
        let dir = tempfile::tempdir().unwrap();
        let (a, path) = temp_app(&dir);
        let b = SyncMarkApp::open_at(path.clone(), T0).unwrap();
        assert!(Arc::ptr_eq(&a.inner, &b.inner));
        a.press_at(Button::Up, T0 + 60).unwrap();
        assert_eq!(b.view_at(T0 + 61).page, 2, "a press through one handle is seen by the other");

        let other = SyncMarkApp::open_at(dir.path().join("other.json").to_string_lossy().into_owned(), T0).unwrap();
        assert!(!Arc::ptr_eq(&a.inner, &other.inner));

        // Once every handle is gone, the next open reads the file again.
        drop((a, b));
        let c = SyncMarkApp::open_at(path, T0 + 100).unwrap();
        assert_eq!(c.view_at(T0 + 100).page, 2);
    }

    #[test]
    fn session_starts_on_a_press_or_start_and_lapses_after_the_max_gap() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = temp_app(&dir);
        app.assign_book(DOC.into(), "Dune".into(), 400, 0, None, None, None).unwrap();
        assert!(app.view_at(T0).session.is_none());
        assert!(app.press_at(Button::NextSlot, T0 + 1).unwrap().session.is_none(), "changing slot is not reading");
        app.select_slot(0).unwrap();

        let view = app.press_at(Button::Up, T0 + 60).unwrap();
        let session = view.session.unwrap();
        assert_eq!((session.started_at, session.page_started_at, session.ends_at), (T0 + 60, T0 + 60, T0 + 660));

        let session = app.set_page_at(40, T0 + 300).unwrap().session.unwrap();
        assert_eq!((session.started_at, session.last_activity, session.page_started_at), (T0 + 60, T0 + 300, T0 + 300));
        assert!(app.view_at(T0 + 900).session.is_some());
        assert!(app.view_at(T0 + 901).session.is_none(), "idle longer than the reading policy's max gap");

        // "Start reading" begins a session and does not count the time away as reading.
        let session = app.start_session_at(T0 + 5000).unwrap().session.unwrap();
        assert_eq!((session.started_at, session.page_started_at), (T0 + 5000, T0 + 5000));
        app.press_at(Button::Up, T0 + 5030).unwrap();
        assert!(app.end_session_at(T0 + 5040).unwrap().session.is_none());

        // The hardware as page source ends the session and refuses to start one.
        app.press_at(Button::Up, T0 + 5100).unwrap();
        assert!(app.pair_device("AA".into(), "SyncMark".into()).unwrap().session.is_none());
        assert!(app.start_session_at(T0 + 5200).is_err());
    }

    /// A kosync server: remembers each document's position with the device that saved it.
    #[derive(Default)]
    struct Server {
        positions: HashMap<String, syncmark_companion::RemoteProgress>,
        stats: syncmark_companion::bookorbit::MemoryBackend,
        pushes: Vec<syncmark_companion::ProgressUpdate>,
        pulls: usize,
        offline: bool,
        /// EPUBs by download URL.
        ebooks: HashMap<String, Vec<u8>>,
        downloads: usize,
        heads: usize,
        /// The phone's device id, as the real client sends it with each push.
        phone: String,
    }

    impl Server {
        fn for_app(app: &SyncMarkApp) -> Self {
            Server { phone: app.device_id(), ..Default::default() }
        }

        /// Another reader (KOReader) saves a position.
        fn read_elsewhere(&mut self, document: &str, percentage: f64) {
            self.positions.insert(
                document.into(),
                syncmark_companion::RemoteProgress {
                    document: document.into(),
                    percentage,
                    progress: Some("/body/DocFragment[12]".into()),
                    device: Some("KOReader".into()),
                    device_id: Some("kobo-1".into()),
                    timestamp: Some(T0 + 5),
                },
            );
        }

        fn check(&self) -> Result<(), SyncError> {
            if self.offline {
                return Err(SyncError::Transport("offline".into()));
            }
            Ok(())
        }
    }

    impl ProgressSync for Server {
        fn push_progress(&mut self, update: &syncmark_companion::ProgressUpdate) -> Result<(), SyncError> {
            self.check()?;
            self.pushes.push(update.clone());
            // Stored with fewer digits than sent, as a float column might.
            let stored = f64::from(update.percentage as f32);
            self.positions.insert(
                update.document.clone(),
                syncmark_companion::RemoteProgress {
                    document: update.document.clone(),
                    percentage: stored,
                    progress: None,
                    device: Some("SyncMark".into()),
                    device_id: Some(self.phone.clone()),
                    timestamp: Some(T0),
                },
            );
            Ok(())
        }

        fn pull_progress(&mut self, document: &str) -> Result<Option<syncmark_companion::RemoteProgress>, SyncError> {
            self.check()?;
            self.pulls += 1;
            Ok(self.positions.get(document).cloned())
        }
    }

    impl EbookFiles for Server {
        fn ebook_head(&mut self, download_url: &str, len: usize) -> Result<Vec<u8>, SyncError> {
            self.check()?;
            self.heads += 1;
            let file = self.ebooks.get(download_url).ok_or(SyncError::Http { status: 404, body: "no such file".into() })?;
            Ok(file[..len.min(file.len())].to_vec())
        }

        fn download_ebook(&mut self, download_url: &str) -> Result<Vec<u8>, SyncError> {
            self.check()?;
            self.downloads += 1;
            self.ebooks.get(download_url).cloned().ok_or(SyncError::Http { status: 404, body: "no such file".into() })
        }
    }

    /// An EPUB of `chapters` chapters, each its own spine document, the first chapter
    /// `first_words` long and the others 1000 words: pages map unevenly by text, unlike by
    /// percentage.
    fn epub(chapters: usize, first_words: usize) -> Vec<u8> {
        use std::io::Write;
        let mut buf = std::io::Cursor::new(Vec::new());
        let mut zip = zip::ZipWriter::new(&mut buf);
        let stored = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        zip.start_file("mimetype", stored).unwrap();
        zip.write_all(b"application/epub+zip").unwrap();
        zip.start_file("META-INF/container.xml", stored).unwrap();
        zip.write_all(br#"<?xml version="1.0"?><container xmlns="urn:oasis:names:tc:opendocument:xmlns:container" version="1.0"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#).unwrap();
        let (mut manifest, mut spine, mut nav) = (String::new(), String::new(), String::new());
        for i in 0..chapters {
            let words = if i == 0 { first_words } else { 1000 };
            let body: String = (0..words / 10).map(|p| format!("<p>Chapter {i} paragraph {p} has ten words in it, more or less.</p>")).collect();
            let name = format!("text/c{i}.xhtml");
            zip.start_file(format!("OEBPS/{name}"), stored).unwrap();
            write!(zip, r#"<?xml version="1.0"?><html xmlns="http://www.w3.org/1999/xhtml"><head><title>Chapter {i}</title></head><body><h1 id="h">Chapter {i}</h1>{body}</body></html>"#).unwrap();
            manifest += &format!(r#"<item id="c{i}" href="{name}" media-type="application/xhtml+xml"/>"#);
            spine += &format!(r#"<itemref idref="c{i}"/>"#);
            nav += &format!(r#"<li><a href="../{name}#h">Chapter {i}</a></li>"#);
        }
        zip.start_file("OEBPS/nav.xhtml", stored).unwrap();
        write!(zip, r#"<?xml version="1.0"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><body><nav epub:type="toc"><ol>{nav}</ol></nav></body></html>"#).unwrap();
        zip.start_file("OEBPS/content.opf", stored).unwrap();
        write!(zip, r#"<?xml version="1.0"?><package xmlns="http://www.idpf.org/2007/opf" version="3.0"><manifest><item id="nav" href="nav.xhtml" properties="nav" media-type="application/xhtml+xml"/>{manifest}</manifest><spine>{spine}</spine></package>"#).unwrap();
        zip.finish().unwrap();
        buf.into_inner()
    }

    #[test]
    fn a_foreign_position_is_placed_by_its_xpointer() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = temp_app(&dir);
        let url = "/api/v1/koreader/books/8/download";
        let layout = syncmark_companion::epub::layout(&epub(6, 3000)).unwrap();
        fetched_layouts().lock().unwrap().insert(url.into(), layout);
        app.assign_book(DOC.into(), "Dune".into(), 300, 0, None, Some(url.into()), None).unwrap();
        app.set_page_at(100, T0).unwrap();
        let mut server = Server::for_app(&app);
        app.sync_with(&mut server, T0 + 10).unwrap();

        // The setup preview shows what was sent, by text; without the link, by size.
        let sent = server.pushes.last().unwrap().percentage;
        assert_eq!(preview_percentage(300, 0, None, vec![], 100, Some(url.into())).unwrap(), sent);
        assert_ne!(preview_percentage(300, 0, None, vec![], 100, None).unwrap(), sent);
        // Kept with the book too, once the outline cache is gone (e.g. after a restart).
        fetched_layouts().lock().unwrap().remove(url);
        assert_eq!(preview_percentage(300, 0, None, vec![], 100, Some(url.into())).unwrap(), sent);

        // KOReader is on the paragraph of page 150, and reports a percentage in its own units
        // that alone would put it near page 60.
        let book = app.lock().companion.book(0).unwrap().clone();
        let xpointer = book.position(150).xpointer.expect("a book with a layout has xpointers");
        assert!(book.page_at(0.2) < 70);
        server.read_elsewhere(DOC, 0.2);
        server.positions.get_mut(DOC).unwrap().progress = Some(xpointer);
        let view = app.refresh_remote_with(&mut server, 0, false, T0 + 20).unwrap();
        assert_eq!(view.ebook.state, EbookState::EbookAhead);
        let page = view.ebook.page.unwrap();
        assert!((149..=150).contains(&page), "placed by the xpointer: {page}");

        // Without an xpointer the percentage is all there is (the ebook is behind).
        server.positions.get_mut(DOC).unwrap().progress = None;
        let view = app.refresh_remote_with(&mut server, 0, false, T0 + 30).unwrap();
        assert_eq!(view.ebook.page, Some(book.page_at(0.2)));
    }

    #[test]
    fn books_set_up_before_text_mapping_get_it_after_a_sync() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.json").to_string_lossy().into_owned();
        let url = "/api/v1/koreader/books/7/download";
        let mut server = Server::default();
        {
            // Saved by an older app: the download link is kept, but no layout. Page 100 was
            // pushed, and BookOrbit still has it.
            let app = SyncMarkApp::open_at(path.clone(), T0).unwrap();
            app.assign_book(DOC.into(), "Dune".into(), 300, 0, None, Some(url.into()), Some(7)).unwrap();
            app.add_checkpoint(150, 0.5).unwrap();
            app.set_page(100).unwrap();
            server.phone = app.device_id();
            app.sync_with(&mut server, T0 + 5).unwrap();
            assert_eq!(server.pushes.len(), 1);
            server.pushes.clear();
            assert!(app.lock().companion.book(0).unwrap().layout().is_none());
        }

        // A sync does not fetch it (it would hold up the pushes). After it, the EPUB cannot be
        // fetched: the book is unchanged, and it is not asked for again this run.
        let app = SyncMarkApp::open_at(path.clone(), T0 + 10).unwrap();
        server.ebooks.insert(url.into(), epub(6, 3000));
        server.offline = true;
        assert!(!app.add_text_layouts_with(&mut server));
        server.offline = false;
        assert!(!app.add_text_layouts_with(&mut server));
        assert_eq!((server.heads, server.downloads), (0, 0), "once per run");
        assert!(app.lock().companion.book(0).unwrap().layout().is_none());
        assert!(app.lock().no_text_layout.is_empty(), "a network error is not remembered");
        drop(app);

        // Next run: the layout is kept with the book, settings unchanged, and page 100 (where
        // this phone left the ebook) is pushed again under the text mapping.
        let app = SyncMarkApp::open_at(path, T0 + 100).unwrap();
        let before = app.book_settings().unwrap();
        assert!(!before.text_layout);
        let percentage_before = Book::percentage(app.lock().companion.book(0).unwrap(), 100);
        assert_eq!(app.sync_with(&mut server, T0 + 105).unwrap().progress_sent, 0);
        assert_eq!(server.downloads, 0);
        assert!(app.add_text_layouts_with(&mut server), "a corrected position to send");
        assert_eq!((server.heads, server.downloads), (1, 1));
        let after = app.book_settings().unwrap();
        assert!(after.text_layout);
        assert_eq!((after.download_url.as_deref(), after.book_id), (Some(url), Some(7)));
        assert_eq!(
            (after.total_pages, after.page_offset, after.story.is_some(), after.checkpoints),
            (before.total_pages, before.page_offset, before.story.is_some(), before.checkpoints),
            "offset, story and checkpoints kept"
        );
        let result = app.sync_with(&mut server, T0 + 110).unwrap();
        assert_eq!((result.error, result.progress_sent), (None, 1));
        let pushed = server.pushes.last().unwrap();
        assert_eq!(pushed.page, 100);
        assert_ne!(pushed.percentage, percentage_before, "moved to the place the text puts page 100");
        assert_eq!(app.view().ebook.state, EbookState::InSync);

        // Nothing more to do later.
        assert!(!app.add_text_layouts_with(&mut server));
        assert_eq!((server.downloads, server.pushes.len()), (1, 1));
    }

    #[test]
    fn a_page_the_ebook_is_already_on_is_not_pushed_back_to_its_start() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = temp_app(&dir);
        app.assign_book(DOC.into(), "Dune".into(), 400, 0, None, None, None).unwrap();
        let mut server = Server::for_app(&app);
        // KOReader is part-way down page 143 (and one reader a page further on).
        for (i, (ebook, paper)) in [(143.6, 143), (145.3, 144)].into_iter().enumerate() {
            let t = T0 + 100 * i as i64;
            server.read_elsewhere(DOC, ebook / 400.0);
            // The bookmark is put on that page (an X4 jump, or typing it in).
            app.set_page_at(paper, t).unwrap();
            assert_eq!(app.view().pending_progress, 1);
            let result = app.sync_with(&mut server, t + 10).unwrap();
            assert_eq!((result.progress_sent, result.held_back, server.pushes.len()), (0, 1, 0), "ebook at {ebook}");
            let view = app.view();
            assert_eq!((view.ebook.state, view.pending_progress, view.ebook.queued), (EbookState::InSync, 0, false));
        }
        // A page that starts past the ebook's position goes out.
        app.set_page_at(147, T0 + 300).unwrap();
        assert_eq!(app.sync_with(&mut server, T0 + 310).unwrap().progress_sent, 1);
    }

    #[test]
    fn a_text_layout_does_not_move_an_ebook_read_elsewhere() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = temp_app(&dir);
        let url = "/api/v1/koreader/books/7/download";
        // Finished on paper at 350 long ago; now re-read in KOReader, at about page 40.
        app.assign_book(DOC.into(), "Dune".into(), 400, 0, None, Some(url.into()), None).unwrap();
        app.set_page_at(350, T0).unwrap();
        let mut server = Server::for_app(&app);
        app.sync_with(&mut server, T0 + 10).unwrap();
        server.read_elsewhere(DOC, 0.1);
        app.refresh_remote_with(&mut server, 0, true, T0 + 20).unwrap();
        server.ebooks.insert(url.into(), epub(6, 3000));

        assert!(!app.add_text_layouts_with(&mut server), "nothing to send");
        assert!(app.book_settings().unwrap().text_layout);
        assert_eq!(app.view().pending_progress, 0);
        let pushes = server.pushes.len();
        app.sync_with(&mut server, T0 + 30).unwrap();
        assert_eq!(server.pushes.len(), pushes, "the ebook stays where KOReader left it");
    }

    #[test]
    fn a_book_that_is_not_an_epub_is_not_downloaded_again() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.json").to_string_lossy().into_owned();
        let url = "/api/v1/koreader/books/9/download";
        let mut server = Server::default();
        server.ebooks.insert(url.into(), b"%PDF-1.7\n%\xe2\xe3\xcf\xd3 a large scanned book".to_vec());
        {
            let app = SyncMarkApp::open_at(path.clone(), T0).unwrap();
            app.assign_book(DOC.into(), "Dune".into(), 300, 0, None, Some(url.into()), None).unwrap();
            assert!(!app.add_text_layouts_with(&mut server));
            // Told from the first bytes: the file itself is never downloaded.
            assert_eq!((server.heads, server.downloads), (1, 0));
            assert!(!app.book_settings().unwrap().text_layout);
        }
        // Remembered across runs.
        let app = SyncMarkApp::open_at(path.clone(), T0 + 100).unwrap();
        assert!(!app.add_text_layouts_with(&mut server));
        assert_eq!(server.heads, 1);
        // Adjusting the book (e.g. after picking its ebook again) tries once more.
        app.update_book_settings(300, 0, None, vec![], None, None).unwrap();
        server.ebooks.insert(url.into(), epub(4, 1000));
        app.add_text_layouts_with(&mut server);
        assert_eq!((server.heads, server.downloads), (2, 1));
        assert!(app.book_settings().unwrap().text_layout);
        assert!(app.lock().no_text_layout.is_empty());
    }

    #[test]
    fn epubs_are_told_from_other_files_by_their_first_bytes() {
        assert!(looks_like_epub(&epub(1, 10)[..EPUB_HEAD]));
        assert!(!looks_like_epub(b"%PDF-1.7\n"));
        assert!(!looks_like_epub(b"ID3\x04\x00\x00 an mp3"));
        assert!(!looks_like_epub(b""));
        // A ZIP of something else that says so.
        let mut cbz = b"PK\x03\x04".to_vec();
        cbz.extend([0u8; 26]);
        cbz.extend(b"mimetypeapplication/vnd.comicbook+zip");
        assert!(!looks_like_epub(&cbz));
    }

    impl syncmark_companion::ReadingStatsSync for Server {
        fn upload_page_stats(
            &mut self,
            books: &[syncmark_companion::BookStats],
        ) -> Result<syncmark_companion::StatsUploadResult, SyncError> {
            self.check()?;
            self.stats.upload_page_stats(books)
        }
    }

    fn mapped(app: &SyncMarkApp) {
        app.assign_book(DOC.into(), "Dune".into(), 412, 0, Some(StorySetup { paper_first: 13, paper_last: 398, ebook_start: 0.0371, ebook_end: 0.9512 }), None, None)
            .unwrap();
    }

    #[test]
    fn a_page_we_pushed_reads_back_as_in_sync_on_that_page() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = temp_app(&dir);
        mapped(&app);
        let mut server = Server::for_app(&app);
        assert_eq!(app.view().ebook.state, EbookState::NotChecked);

        for (i, page) in [131u16, 187, 250, 399].into_iter().enumerate() {
            let t = T0 + 1000 * i as i64;
            app.set_page_at(page, t + 10).unwrap();
            assert_eq!(app.view().ebook.state, EbookState::PaperAhead);
            assert!(app.view().ebook.queued);
            let result = app.sync_with(&mut server, t + 20).unwrap();
            assert_eq!((result.progress_sent, result.held_back), (1, 0));
            let ebook = app.view().ebook;
            assert_eq!((ebook.state, ebook.page, ebook.pages_apart, ebook.queued), (EbookState::InSync, Some(page), 0, false));
            assert_eq!(ebook.checked_at, Some(t + 20));

            // Pulled back later (rounded by the server, our device id): still exactly that page.
            let view = app.refresh_remote_with(&mut server, 0, true, t + 100).unwrap();
            assert_eq!((view.ebook.state, view.ebook.page, view.ebook.device), (EbookState::InSync, Some(page), None), "page {page}");
        }
        assert_eq!(app.view().last_contact, Some(T0 + 3100));
    }

    #[test]
    fn ebook_ahead_is_not_pushed_back_and_the_bookmark_can_follow_it() {
        let dir = tempfile::tempdir().unwrap();
        let (app, path) = temp_app(&dir);
        app.assign_book(DOC.into(), "Dune".into(), 400, 0, None, None, None).unwrap();
        let mut server = Server::for_app(&app);
        app.set_page_at(120, T0 + 10).unwrap();
        app.sync_with(&mut server, T0 + 20).unwrap();

        // Read on in the ebook to page 143; meanwhile 11 more pages on paper.
        server.read_elsewhere(DOC, 143.0 / 400.0);
        for n in 1..=11 {
            app.press_at(Button::Up, T0 + 100 + n * 60).unwrap();
        }
        let result = app.sync_with(&mut server, T0 + 1000).unwrap();
        assert_eq!((result.stats_sent, result.progress_sent, result.held_back), (11, 0, 1), "reading time goes, the page does not");
        assert_eq!(server.pushes.len(), 1, "only the first push");
        let view = app.view();
        let ebook = &view.ebook;
        assert_eq!((ebook.state, ebook.page, ebook.pages_apart, ebook.queued), (EbookState::EbookAhead, Some(143), 12, false));
        assert_eq!((ebook.device.as_deref(), ebook.moved_at), (Some("KOReader"), Some(T0 + 5)));
        assert_eq!(view.slots[0].ebook, view.ebook);

        // Known offline, after a restart.
        drop((app, view));
        let app = SyncMarkApp::open_at(path, T0 + 2000).unwrap();
        assert_eq!(app.view().ebook.state, EbookState::EbookAhead);

        // "Move bookmark to page 143": in sync, nothing to send, no reading time for the jump.
        let view = app.follow_ebook_at(T0 + 2010).unwrap();
        assert_eq!((view.page, view.ebook.state, view.pending_progress, view.pending_stats), (143, EbookState::InSync, 0, 0));
        // Reading on from there pushes as usual.
        let view = app.press_at(Button::Up, T0 + 2070).unwrap();
        assert_eq!((view.ebook.state, view.ebook.queued), (EbookState::PaperAhead, true), "one page on, not sent yet");
        app.sync_with(&mut server, T0 + 2100).unwrap();
        assert_eq!(server.pushes.last().unwrap().page, 144);
        assert_eq!(app.view().ebook.state, EbookState::InSync);
    }

    #[test]
    fn send_page_moves_the_ebook_back_on_purpose() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = temp_app(&dir);
        app.assign_book(DOC.into(), "Dune".into(), 400, 0, None, None, None).unwrap();
        let mut server = Server::for_app(&app);
        server.read_elsewhere(DOC, 0.5);
        app.set_page_at(120, T0 + 10).unwrap();
        assert_eq!(app.sync_with(&mut server, T0 + 20).unwrap().held_back, 1);
        assert_eq!(app.view().ebook.state, EbookState::EbookAhead);

        let view = app.send_page().unwrap();
        assert_eq!((view.ebook.state, view.ebook.queued), (EbookState::PaperAhead, true));
        let result = app.sync_with(&mut server, T0 + 40).unwrap();
        assert_eq!((result.progress_sent, result.held_back), (1, 0));
        assert_eq!(app.view().ebook.state, EbookState::InSync);
        assert_eq!(app.view().ebook.page, Some(120));
    }

    #[test]
    fn offline_keeps_the_last_known_position_and_says_why() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = temp_app(&dir);
        app.assign_book(DOC.into(), "Dune".into(), 400, 0, None, None, None).unwrap();
        let mut server = Server::for_app(&app);
        app.set_page_at(100, T0).unwrap();
        app.sync_with(&mut server, T0 + 10).unwrap();

        server.offline = true;
        // Nothing to send, but the check of where the ebook is fails: said so.
        let result = app.sync_with(&mut server, T0 + 200).unwrap();
        assert!(result.error.is_some() && app.view().problem.is_some());
        app.press_at(Button::Up, T0 + 60).unwrap();
        let result = app.sync_with(&mut server, T0 + 70).unwrap();
        assert!(result.error.is_some() && result.retryable);
        let view = app.view();
        assert_eq!((view.ebook.state, view.ebook.page, view.ebook.queued), (EbookState::PaperAhead, Some(100), true));
        assert_eq!(view.ebook.checked_at, Some(T0 + 10));
        let problem = view.problem.unwrap();
        assert!(problem.retryable && problem.at == T0 + 70);
        assert_eq!(view.last_contact, Some(T0 + 10));
        // A refresh offline does not fail the call either.
        assert!(app.refresh_remote_with(&mut server, 0, true, T0 + 80).unwrap().problem.is_some());

        server.offline = false;
        app.sync_with(&mut server, T0 + 90).unwrap();
        let view = app.view();
        assert!(view.problem.is_none());
        assert_eq!((view.ebook.state, view.ebook.page), (EbookState::InSync, Some(101)));
    }

    #[test]
    fn refresh_asks_at_most_once_per_max_age() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = temp_app(&dir);
        app.assign_book(DOC.into(), "Dune".into(), 400, 0, None, None, None).unwrap();
        app.select_slot(1).unwrap();
        app.assign_book("ffffffffffffffffffffffffffffffff".into(), "Emma".into(), 300, 0, None, None, None).unwrap();
        let mut server = Server::for_app(&app);
        server.read_elsewhere(DOC, 0.25);

        app.refresh_remote_with(&mut server, 300, false, T0).unwrap();
        assert_eq!(server.pulls, 1, "the current slot only");
        let view = app.refresh_remote_with(&mut server, 300, true, T0 + 10).unwrap();
        assert_eq!(server.pulls, 2, "the other slot; the current one is fresh");
        assert_eq!(view.ebook.state, EbookState::PaperAhead, "checked: BookOrbit has nothing for Emma");
        assert_eq!((view.ebook.page, view.ebook.checked_at), (None, Some(T0)));
        assert_eq!((view.slots[0].ebook.state, view.slots[0].ebook.page), (EbookState::EbookAhead, Some(100)));
        app.refresh_remote_with(&mut server, 300, true, T0 + 200).unwrap();
        assert_eq!(server.pulls, 2);
        app.refresh_remote_with(&mut server, 0, true, T0 + 200).unwrap();
        assert_eq!(server.pulls, 4);
    }

    #[test]
    fn names_the_ebook_chapter_once_the_outline_is_known() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = temp_app(&dir);
        app.assign_book(DOC.into(), "Dune".into(), 400, 0, None, None, None).unwrap();
        let mut server = Server::for_app(&app);
        server.read_elsewhere(DOC, 0.55);
        let chapter = |title: &str, start| OutlineItem { title: title.into(), depth: 0, start, end: 1.0 };
        app.remember_outline(DOC.to_uppercase(), vec![chapter("Book One", 0.0), chapter("Book Two", 0.5), chapter("Appendix", 0.9)]).unwrap();
        app.remember_outline("ffffffffffffffffffffffffffffffff".into(), vec![chapter("Elsewhere", 0.0)]).unwrap();
        let view = app.refresh_remote_with(&mut server, 0, false, T0).unwrap();
        assert_eq!(view.ebook.chapter.as_deref(), Some("Book Two"));
        assert_eq!(app.lock().chapters.len(), 2, "this book and the one just looked at");
    }

    #[test]
    fn the_bookmark_gets_the_ebook_page_of_every_slot() {
        use syncmark_core::Bookmark;

        let dir = tempfile::tempdir().unwrap();
        let (app, _) = temp_app(&dir);
        app.assign_book(DOC.into(), "Dune".into(), 400, 0, None, None, None).unwrap();
        app.pair_device("AA".into(), "SyncMark".into()).unwrap();
        let mut server = Server::for_app(&app);
        server.read_elsewhere(DOC, 150.0 / 400.0);

        // Read 20 pages on the bookmark, then Sync.
        let mut bookmark = Bookmark::<64>::new(0);
        let mut link = Notifications::default();
        for n in 1..=20 {
            bookmark.handle(Input::Up, n * 60, &mut NoDisplay, &mut link);
        }
        bookmark.handle(Input::Sync, 20 * 60 + 5, &mut NoDisplay, &mut link);
        app.begin_hardware_sync();
        let last = link.0.iter().map(|f| app.receive_frame_at(f, T0 + 10_000)).last().unwrap();
        assert!(last.summary.is_some());
        // Before BookOrbit is asked: unknown.
        let pages = |app: &SyncMarkApp| -> Vec<(u8, u16)> {
            app.remote_page_controls().iter().map(|c| RemotePage::decode(c).unwrap()).map(|r| (r.slot, r.page)).collect()
        };
        assert_eq!(pages(&app), [(0, 0), (1, 0), (2, 0), (3, 0)]);

        // The phone syncs before answering: the bookmark's page 21 is not pushed over the
        // ebook's 150, and the bookmark is told where the ebook is.
        let result = app.sync_with(&mut server, T0 + 10_001).unwrap();
        assert_eq!((result.progress_sent, result.held_back), (0, 1));
        assert_eq!(pages(&app), [(0, 150), (1, 0), (2, 0), (3, 0)]);
        let view = app.view();
        assert_eq!((view.page, view.ebook.state, view.ebook.pages_apart), (21, EbookState::EbookAhead, 129));
        assert!(app.follow_ebook().is_err(), "the bookmark is turned on the device");

        // In sync, the bookmark gets its own page back.
        server.read_elsewhere(DOC, 21.0 / 400.0);
        app.refresh_remote_with(&mut server, 0, true, T0 + 10_100).unwrap();
        assert_eq!(app.view().ebook.state, EbookState::InSync);
        assert_eq!(pages(&app)[0], (0, 21));

        // One page on is still in sync: the device (which shows any later page as ahead) gets
        // the paper page, not "1 page ahead".
        server.read_elsewhere(DOC, 22.0 / 400.0);
        app.refresh_remote_with(&mut server, 0, true, T0 + 10_200).unwrap();
        assert_eq!((app.view().ebook.state, app.view().ebook.page), (EbookState::InSync, Some(22)));
        assert_eq!(pages(&app)[0], (0, 21));
        // So is one page back: the device matches its own page exactly.
        server.read_elsewhere(DOC, 20.0 / 400.0);
        app.refresh_remote_with(&mut server, 0, true, T0 + 10_250).unwrap();
        assert_eq!((app.view().ebook.state, app.view().ebook.page), (EbookState::InSync, Some(20)));
        assert_eq!(pages(&app)[0], (0, 21));

        // Behind: the ebook's page goes as it is.
        server.read_elsewhere(DOC, 10.0 / 400.0);
        app.refresh_remote_with(&mut server, 0, true, T0 + 10_300).unwrap();
        assert_eq!(app.view().ebook.state, EbookState::PaperAhead);
        assert_eq!(pages(&app)[0], (0, 10));
    }

    #[test]
    fn state_saved_before_ebook_tracking_loads() {
        let dir = tempfile::tempdir().unwrap();
        let (app, path) = temp_app(&dir);
        app.assign_book(DOC.into(), "Dune".into(), 400, 0, None, None, None).unwrap();
        drop(app);
        let mut json: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        for key in ["remote", "contact", "chapters", "send_anyway"] {
            assert!(json.as_object_mut().unwrap().remove(key).is_some(), "{key}");
        }
        std::fs::write(&path, serde_json::to_vec(&json).unwrap()).unwrap();
        let app = SyncMarkApp::open_at(path, T0).unwrap();
        let view = app.view();
        assert_eq!((view.ebook.state, view.problem, view.last_contact), (EbookState::NotChecked, None, None));
    }

    #[test]
    fn failed_sync_keeps_everything_queued() {
        let dir = tempfile::tempdir().unwrap();
        let app = SyncMarkApp::open_at(dir.path().join("s.json").to_string_lossy().into_owned(), T0).unwrap();
        app.assign_book(DOC.into(), "Dune".into(), 400, 0, None, None, None).unwrap();
        app.press_at(Button::Up, T0 + 60).unwrap();
        let result = app
            .sync_now(Connection {
                server_url: "http://127.0.0.1:9".into(),
                username: "u".into(),
                key: credential_key("p".into()),
                device_model: "test".into(),
            })
            .unwrap();
        assert!(result.error.is_some() && result.retryable);
        let view = app.view();
        assert_eq!((view.pending_stats, view.pending_progress, view.sync_in_progress), (1, 1, false));
    }
}
