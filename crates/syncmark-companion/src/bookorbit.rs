//! BookOrbit's KOReader-compatible API: kosync progress plus the KOReader plugin's page-stats upload.
//!
//! Routes (under `<server>/api/v1/koreader`, all authenticated with `x-auth-user` / `x-auth-key`):
//! - `GET  users/auth`
//! - `PUT  syncs/progress` — `percentage` is required, `progress` (an xpointer or page) is optional;
//!   BookOrbit converts an EPUB xpointer to the web reader's position (a CFI) and hands it to
//!   KOReader as is; without one, KOReader is told `progress: ""` and its kosync plugin stays put
//! - `GET  syncs/progress/:document` — `{}` when nothing is stored
//! - `POST plugin/page-stats` — per-page reading time; the server de-duplicates, so retries are safe
//!
//! The plugin routes are BookOrbit's private interface to its own KOReader plugin and may change
//! between releases. Pin the BookOrbit version and keep the integration test running.

use std::io::Read as _;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::reading::PageStat;

const ACCEPT: &str = "application/vnd.koreader.v1+json";
/// BookOrbit rejects page-stats uploads above these.
pub const MAX_STAT_EVENTS_PER_UPLOAD: usize = 500;
pub const MAX_BOOKS_PER_UPLOAD: usize = 50;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProgressUpdate {
    pub document: String,
    pub percentage: f64,
    /// Print page, kept locally for display; it is not sent as kosync `progress`, because
    /// KOReader reads that field as an xpointer for EPUBs.
    pub page: u16,
    /// A KOReader xpointer to the place in the EPUB, sent as kosync `progress`: KOReader jumps
    /// to it (it ignores the percentage for EPUBs) and BookOrbit's web reader opens there.
    /// Without one only the percentage is sent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub xpointer: Option<String>,
}

impl ProgressUpdate {
    /// Where `page` is in `book`.
    pub fn for_page(book: &crate::Book, page: u16) -> Self {
        let position = book.position(page);
        Self { document: book.document.clone(), percentage: position.percentage, page, xpointer: position.xpointer }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct RemoteProgress {
    pub document: String,
    pub percentage: f64,
    #[serde(default)]
    pub progress: Option<String>,
    #[serde(default)]
    pub device: Option<String>,
    #[serde(default)]
    pub device_id: Option<String>,
    #[serde(default)]
    pub timestamp: Option<i64>,
}

/// Reading time for one book in one upload.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BookStats {
    pub hash: String,
    pub events: Vec<PageStat>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct StatsUploadResult {
    #[serde(default)]
    pub results: Vec<BookStatsResult>,
    /// Hashes BookOrbit could not match to a book file the user can see.
    #[serde(default)]
    pub unmatched: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct BookStatsResult {
    pub hash: String,
    pub accepted: u32,
    pub duplicates: u32,
}

#[derive(Debug, thiserror::Error)]
pub enum SyncError {
    #[error("BookOrbit rejected the KOReader credentials")]
    Unauthorized,
    #[error("BookOrbit refused the request: {0}")]
    Forbidden(String),
    #[error("too many failed logins; retry after {retry_after_s:?} s")]
    RateLimited { retry_after_s: Option<u64> },
    #[error("BookOrbit returned HTTP {status}: {body}")]
    Http { status: u16, body: String },
    #[error("could not reach BookOrbit: {0}")]
    Transport(String),
    #[error("unexpected response from BookOrbit: {0}")]
    Decode(String),
}

impl SyncError {
    /// Whether trying again later could succeed without the user changing anything.
    pub fn is_retryable(&self) -> bool {
        match self {
            Self::Transport(_) | Self::RateLimited { .. } => true,
            Self::Http { status, .. } => *status >= 500,
            _ => false,
        }
    }
}

pub trait ProgressSync {
    fn push_progress(&mut self, update: &ProgressUpdate) -> Result<(), SyncError>;
    fn pull_progress(&mut self, document: &str) -> Result<Option<RemoteProgress>, SyncError>;
}

pub trait ReadingStatsSync {
    fn upload_page_stats(&mut self, books: &[BookStats]) -> Result<StatsUploadResult, SyncError>;
}

/// The KOReader sync login created in BookOrbit under Settings > KOReader.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Credentials {
    pub username: String,
    /// MD5 of the password, as KOReader sends it.
    pub key: String,
}

impl Credentials {
    pub fn from_password(username: &str, password: &str) -> Self {
        Self { username: username.to_owned(), key: format!("{:x}", md5::compute(password)) }
    }
}

/// How this phone identifies itself to BookOrbit; it shows up in BookOrbit's device list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceInfo {
    pub name: String,
    /// Stable per install; `[A-Za-z0-9_-]{1,100}`.
    pub id: String,
    pub model: String,
}

pub struct BookOrbitClient {
    server: String,
    root: String,
    credentials: Credentials,
    device: DeviceInfo,
    agent: ureq::Agent,
}

impl BookOrbitClient {
    /// `server_url` is the BookOrbit base URL, e.g. `https://books.example.com`.
    pub fn new(server_url: &str, credentials: Credentials, device: DeviceInfo) -> Self {
        let server = server_url.trim_end_matches('/').to_owned();
        let root = format!("{server}/api/v1/koreader");
        let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(20)).build();
        Self { server, root, credentials, device, agent }
    }

    /// Check the credentials (BookOrbit also checks the `koreader_sync` permission here).
    pub fn authorize(&self) -> Result<(), SyncError> {
        self.call(self.request("GET", "users/auth").call()).map(drop)
    }

    fn request(&self, method: &str, path: &str) -> ureq::Request {
        self.agent
            .request(method, &format!("{}/{path}", self.root))
            .set("Accept", ACCEPT)
            .set("x-auth-user", &self.credentials.username)
            .set("x-auth-key", &self.credentials.key)
    }

    fn call(&self, result: Result<ureq::Response, ureq::Error>) -> Result<ureq::Response, SyncError> {
        match result {
            Ok(response) => Ok(response),
            Err(ureq::Error::Status(status, response)) => {
                let retry_after_s = response.header("Retry-After").and_then(|v| v.parse().ok());
                let body = response.into_string().unwrap_or_default();
                Err(match status {
                    401 => SyncError::Unauthorized,
                    403 => SyncError::Forbidden(body),
                    429 => SyncError::RateLimited { retry_after_s },
                    _ => SyncError::Http { status, body },
                })
            }
            Err(error) => Err(SyncError::Transport(error.to_string())),
        }
    }

    /// One page of the user's library from the KOReader catalog, for the book picker.
    /// Pass the previous page's `next_cursor` to continue.
    pub fn catalog_page(&self, cursor: Option<&str>) -> Result<CatalogPage, SyncError> {
        let mut request = self.request("GET", "plugin/catalog/manifest").query("size", "200");
        if let Some(cursor) = cursor {
            request = request.query("cursor", cursor);
        }
        let response = self.call(request.call())?;
        response.into_json().map_err(|e| SyncError::Decode(e.to_string()))
    }

    /// Download a catalog file (its `download_url`, a server path) with the KOReader login.
    pub fn download(&self, download_url: &str) -> Result<Vec<u8>, SyncError> {
        const LIMIT: u64 = 300 * 1024 * 1024;
        if !download_url.starts_with("/api/v1/koreader/") {
            return Err(SyncError::Decode(format!("unexpected download path {download_url}")));
        }
        let request = self
            .agent
            .get(&format!("{}{download_url}", self.server))
            .timeout(Duration::from_secs(120))
            .set("x-auth-user", &self.credentials.username)
            .set("x-auth-key", &self.credentials.key);
        let response = self.call(request.call())?;
        let mut bytes = Vec::new();
        std::io::Read::take(response.into_reader(), LIMIT).read_to_end(&mut bytes).map_err(|e| SyncError::Transport(e.to_string()))?;
        Ok(bytes)
    }

    /// The first `len` bytes of a catalog file, to tell its format before downloading all of it
    /// (asked as a range; the rest is not read if the server sends the whole file).
    pub fn download_head(&self, download_url: &str, len: usize) -> Result<Vec<u8>, SyncError> {
        if !download_url.starts_with("/api/v1/koreader/") {
            return Err(SyncError::Decode(format!("unexpected download path {download_url}")));
        }
        let request = self
            .agent
            .get(&format!("{}{download_url}", self.server))
            .timeout(Duration::from_secs(20))
            .set("range", &format!("bytes=0-{}", len.saturating_sub(1)))
            .set("x-auth-user", &self.credentials.username)
            .set("x-auth-key", &self.credentials.key);
        let response = self.call(request.call())?;
        let mut bytes = Vec::new();
        std::io::Read::take(response.into_reader(), len as u64)
            .read_to_end(&mut bytes)
            .map_err(|e| SyncError::Transport(e.to_string()))?;
        Ok(bytes)
    }

    /// The cover of catalog book `book_id` ([`CatalogBook::id`]). With the `etag` of a cached
    /// copy, BookOrbit answers [`Cover::NotModified`] when it has not changed.
    pub fn cover(&self, book_id: i64, etag: Option<&str>) -> Result<Cover, SyncError> {
        const LIMIT: u64 = 10 * 1024 * 1024;
        let mut request = self
            .agent
            .get(&format!("{}/plugin/catalog/books/{book_id}/thumbnail", self.root))
            .set("x-auth-user", &self.credentials.username)
            .set("x-auth-key", &self.credentials.key);
        if let Some(etag) = etag {
            request = request.set("If-None-Match", etag);
        }
        let response = match self.call(request.call()) {
            Err(SyncError::Http { status: 404, .. }) => return Ok(Cover::NoCover),
            other => other?,
        };
        if response.status() == 304 {
            return Ok(Cover::NotModified);
        }
        let content_type = response.content_type().to_owned();
        let etag = response.header("ETag").map(str::to_owned);
        let mut bytes = Vec::new();
        std::io::Read::take(response.into_reader(), LIMIT).read_to_end(&mut bytes).map_err(|e| SyncError::Transport(e.to_string()))?;
        if bytes.is_empty() {
            return Ok(Cover::NoCover);
        }
        Ok(Cover::Image { bytes, content_type, etag })
    }
}

/// A book cover from [`BookOrbitClient::cover`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cover {
    Image {
        bytes: Vec<u8>,
        /// e.g. `image/jpeg`.
        content_type: String,
        /// Send it back as `If-None-Match` to revalidate.
        etag: Option<String>,
    },
    /// The cached copy (its ETag was sent) is still current.
    NotModified,
    /// The book has no cover.
    NoCover,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogPage {
    pub items: Vec<CatalogBook>,
    #[serde(default)]
    pub next_cursor: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct CatalogBook {
    pub id: i64,
    pub title: String,
    #[serde(default)]
    pub authors: Vec<String>,
    #[serde(default)]
    pub files: Vec<CatalogFile>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogFile {
    pub format: String,
    /// The KOReader document hash; `None` for derived downloads.
    #[serde(default)]
    pub file_hash: Option<String>,
    /// Server path to download the file with the KOReader login.
    #[serde(default)]
    pub download_url: Option<String>,
}

impl CatalogBook {
    /// The document id to sync progress against: the EPUB when there is one, else the first
    /// hashed file.
    pub fn document(&self) -> Option<&str> {
        self.document_file().and_then(|f| f.file_hash.as_deref())
    }

    /// The file [`Self::document`] refers to.
    pub fn document_file(&self) -> Option<&CatalogFile> {
        let hashed = || self.files.iter().filter(|f| f.file_hash.is_some());
        hashed().find(|f| f.format.eq_ignore_ascii_case("epub")).or_else(|| hashed().next())
    }
}

impl ProgressSync for BookOrbitClient {
    fn push_progress(&mut self, update: &ProgressUpdate) -> Result<(), SyncError> {
        let mut body = json!({
            "document": update.document,
            "percentage": update.percentage,
            "device": self.device.name,
            "device_id": self.device.id,
        });
        if let Some(xpointer) = &update.xpointer {
            body["progress"] = json!(xpointer);
        }
        self.call(self.request("PUT", "syncs/progress").send_json(body)).map(drop)
    }

    fn pull_progress(&mut self, document: &str) -> Result<Option<RemoteProgress>, SyncError> {
        let response = self.call(self.request("GET", &format!("syncs/progress/{document}")).call())?;
        let value: serde_json::Value = response.into_json().map_err(|e| SyncError::Decode(e.to_string()))?;
        if value.get("percentage").is_none_or(serde_json::Value::is_null) {
            return Ok(None);
        }
        serde_json::from_value(value).map(Some).map_err(|e| SyncError::Decode(e.to_string()))
    }
}

impl ReadingStatsSync for BookOrbitClient {
    fn upload_page_stats(&mut self, books: &[BookStats]) -> Result<StatsUploadResult, SyncError> {
        let body = json!({
            "deviceId": self.device.id,
            "deviceModel": self.device.model,
            "pluginVersion": concat!("syncmark-", env!("CARGO_PKG_VERSION")),
            "books": books,
        });
        let response = self.call(self.request("POST", "plugin/page-stats").send_json(body))?;
        response.into_json().map_err(|e| SyncError::Decode(e.to_string()))
    }
}

/// In-memory backend for tests and for running the app without a server.
#[derive(Default)]
pub struct MemoryBackend {
    pub progress: std::collections::HashMap<String, ProgressUpdate>,
    pub pushes: Vec<ProgressUpdate>,
    pub uploads: Vec<Vec<BookStats>>,
    /// Hashes to report as unmatched.
    pub unknown_books: Vec<String>,
    /// Fail this many upcoming calls with a transport error.
    pub fail_next: usize,
}

impl MemoryBackend {
    fn maybe_fail(&mut self) -> Result<(), SyncError> {
        if self.fail_next > 0 {
            self.fail_next -= 1;
            return Err(SyncError::Transport("offline".into()));
        }
        Ok(())
    }
}

impl ProgressSync for MemoryBackend {
    fn push_progress(&mut self, update: &ProgressUpdate) -> Result<(), SyncError> {
        self.maybe_fail()?;
        self.pushes.push(update.clone());
        self.progress.insert(update.document.clone(), update.clone());
        Ok(())
    }

    fn pull_progress(&mut self, document: &str) -> Result<Option<RemoteProgress>, SyncError> {
        self.maybe_fail()?;
        Ok(self.progress.get(document).map(|p| RemoteProgress {
            document: p.document.clone(),
            percentage: p.percentage,
            progress: p.xpointer.clone(),
            device: None,
            device_id: None,
            timestamp: None,
        }))
    }
}

impl ReadingStatsSync for MemoryBackend {
    fn upload_page_stats(&mut self, books: &[BookStats]) -> Result<StatsUploadResult, SyncError> {
        self.maybe_fail()?;
        self.uploads.push(books.to_vec());
        let (unmatched, matched): (Vec<_>, Vec<_>) = books.iter().partition(|b| self.unknown_books.contains(&b.hash));
        Ok(StatsUploadResult {
            results: matched
                .iter()
                .map(|b| BookStatsResult { hash: b.hash.clone(), accepted: b.events.len() as u32, duplicates: 0 })
                .collect(),
            unmatched: unmatched.into_iter().map(|b| b.hash.clone()).collect(),
        })
    }
}

#[cfg(test)]
mod tests {
    use mockito::{Matcher, Server};

    use super::*;

    const DOC: &str = "0123456789abcdef0123456789abcdef";

    fn client(server: &Server) -> BookOrbitClient {
        BookOrbitClient::new(
            &format!("{}/", server.url()),
            Credentials::from_password("max", "secret"),
            DeviceInfo { name: "SyncMark".into(), id: "sm-test-1".into(), model: "Pixel".into() },
        )
    }

    fn authed(mock: mockito::Mock) -> mockito::Mock {
        mock.match_header("x-auth-user", "max")
            .match_header("x-auth-key", "5ebe2294ecd0e0f08eab7690d2a6ee69")
            .match_header("accept", ACCEPT)
    }

    #[test]
    fn key_is_md5_of_password() {
        assert_eq!(Credentials::from_password("max", "secret").key, "5ebe2294ecd0e0f08eab7690d2a6ee69");
    }

    #[test]
    fn pushes_percentage_only_progress() {
        let mut server = Server::new();
        let m = authed(server.mock("PUT", "/api/v1/koreader/syncs/progress"))
            .match_body(Matcher::Json(json!({
                "document": DOC, "percentage": 0.25, "device": "SyncMark", "device_id": "sm-test-1"
            })))
            .with_body(format!(r#"{{"document":"{DOC}","timestamp":1797446896}}"#))
            .create();
        client(&server).push_progress(&ProgressUpdate { document: DOC.into(), percentage: 0.25, page: 100, xpointer: None }).unwrap();
        m.assert();
    }

    #[test]
    fn pushes_the_xpointer_as_progress() {
        let mut server = Server::new();
        let m = authed(server.mock("PUT", "/api/v1/koreader/syncs/progress"))
            .match_body(Matcher::Json(json!({
                "document": DOC, "percentage": 0.25, "progress": "/body/DocFragment[5]/body/div/p[12]",
                "device": "SyncMark", "device_id": "sm-test-1"
            })))
            .with_body(format!(r#"{{"document":"{DOC}","timestamp":1797446896}}"#))
            .create();
        let update = ProgressUpdate {
            document: DOC.into(),
            percentage: 0.25,
            page: 100,
            xpointer: Some("/body/DocFragment[5]/body/div/p[12]".into()),
        };
        client(&server).push_progress(&update).unwrap();
        m.assert();
    }

    #[test]
    fn saved_updates_without_an_xpointer_still_load() {
        let old = format!(r#"{{"document":"{DOC}","percentage":0.5,"page":3}}"#);
        let update: ProgressUpdate = serde_json::from_str(&old).unwrap();
        assert_eq!(update.xpointer, None);
        assert_eq!(serde_json::to_string(&update).unwrap(), old, "nothing new written without one");
    }

    #[test]
    fn pulls_progress_and_treats_empty_object_as_none() {
        let mut server = Server::new();
        // Shapes captured from the reference kosync server.
        server
            .mock("GET", format!("/api/v1/koreader/syncs/progress/{DOC}").as_str())
            .with_body(format!(
                r#"{{"device":"KOReader","device_id":"X1","progress":"/body/DocFragment[12]","document":"{DOC}","percentage":0.5,"timestamp":1797446896}}"#
            ))
            .create();
        server.mock("GET", "/api/v1/koreader/syncs/progress/none").with_body("{}").create();
        let mut c = client(&server);
        let got = c.pull_progress(DOC).unwrap().unwrap();
        assert_eq!((got.percentage, got.device.as_deref()), (0.5, Some("KOReader")));
        assert_eq!(c.pull_progress("none").unwrap(), None);
    }

    #[test]
    fn uploads_page_stats_in_plugin_shape() {
        let mut server = Server::new();
        let m = authed(server.mock("POST", "/api/v1/koreader/plugin/page-stats"))
            .match_body(Matcher::PartialJson(json!({
                "deviceId": "sm-test-1",
                "deviceModel": "Pixel",
                "books": [{"hash": DOC, "events": [{"page": 12, "startTime": 1800000100, "durationSeconds": 75, "totalPages": 300}]}]
            })))
            .with_body(format!(r#"{{"results":[{{"hash":"{DOC}","accepted":1,"duplicates":0,"watermark":1800000100}}],"unmatched":[]}}"#))
            .create();
        let books = [BookStats {
            hash: DOC.into(),
            events: vec![PageStat { page: 12, start_time: 1_800_000_100, duration_seconds: 75, total_pages: 300 }],
        }];
        let result = client(&server).upload_page_stats(&books).unwrap();
        assert_eq!(result.results[0].accepted, 1);
        m.assert();
    }

    #[test]
    fn maps_error_statuses() {
        let mut server = Server::new();
        server.mock("GET", "/api/v1/koreader/users/auth").with_status(401).create();
        assert!(matches!(client(&server).authorize(), Err(SyncError::Unauthorized)));

        server.reset();
        server.mock("GET", "/api/v1/koreader/users/auth").with_status(429).with_header("Retry-After", "30").create();
        let err = client(&server).authorize().unwrap_err();
        assert!(matches!(err, SyncError::RateLimited { retry_after_s: Some(30) }) && err.is_retryable());

        server.reset();
        server.mock("GET", "/api/v1/koreader/users/auth").with_status(403).with_body("Sync is disabled").create();
        assert!(matches!(client(&server).authorize(), Err(SyncError::Forbidden(b)) if b.contains("disabled")));
    }

    #[test]
    fn reads_catalog_and_prefers_the_epub_hash() {
        let mut server = Server::new();
        let m = authed(server.mock("GET", "/api/v1/koreader/plugin/catalog/manifest"))
            .match_query(Matcher::AllOf(vec![
                Matcher::UrlEncoded("size".into(), "200".into()),
                Matcher::UrlEncoded("cursor".into(), "abc".into()),
            ]))
            .with_body(
                r#"{"items":[{"id":7,"title":"Dune","authors":["Frank Herbert"],"seriesName":null,"seriesIndex":null,
                "formats":["m4b","epub"],"files":[
                  {"id":1,"format":"m4b","downloadVariant":"original","sizeBytes":1,"contentVersion":"x","fileHash":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","downloadUrl":"/d","devicePath":"p"},
                  {"id":2,"format":"epub","downloadVariant":"original","sizeBytes":1,"contentVersion":"x","fileHash":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","downloadUrl":"/d","devicePath":"p"}]}],
                "hasNext":false,"nextCursor":null,"manifestVersion":"v","restartRequired":false}"#,
            )
            .create();
        let page = client(&server).catalog_page(Some("abc")).unwrap();
        m.assert();
        assert_eq!(page.next_cursor, None);
        assert_eq!(page.items[0].authors, ["Frank Herbert"]);
        assert_eq!(page.items[0].document(), Some("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"));
    }

    #[test]
    fn fetches_covers_and_revalidates_with_the_etag() {
        let mut server = Server::new();
        let path = "/api/v1/koreader/plugin/catalog/books/7/thumbnail";
        let fresh = server
            .mock("GET", path)
            .match_header("x-auth-user", "max")
            .match_header("x-auth-key", "5ebe2294ecd0e0f08eab7690d2a6ee69")
            .match_header("if-none-match", Matcher::Missing)
            .with_header("content-type", "image/png")
            .with_header("etag", "\"1767225600000\"")
            .with_header("cache-control", "no-cache")
            .with_body([0x89, b'P', b'N', b'G'])
            .create();
        let cached = server
            .mock("GET", path)
            .match_header("x-auth-user", "max")
            .match_header("if-none-match", "\"1767225600000\"")
            .with_status(304)
            .create();
        server.mock("GET", "/api/v1/koreader/plugin/catalog/books/8/thumbnail").with_status(404).create();
        server.mock("GET", "/api/v1/koreader/plugin/catalog/books/9/thumbnail").with_status(401).create();

        let c = client(&server);
        let cover = c.cover(7, None).unwrap();
        assert_eq!(
            cover,
            Cover::Image { bytes: vec![0x89, b'P', b'N', b'G'], content_type: "image/png".into(), etag: Some("\"1767225600000\"".into()) }
        );
        assert_eq!(c.cover(7, Some("\"1767225600000\"")).unwrap(), Cover::NotModified);
        assert_eq!(c.cover(8, None).unwrap(), Cover::NoCover);
        assert!(matches!(c.cover(9, None), Err(SyncError::Unauthorized)));
        fresh.assert();
        cached.assert();
    }

    #[test]
    fn unreachable_server_is_retryable() {
        let c = BookOrbitClient::new(
            "http://127.0.0.1:9",
            Credentials::from_password("a", "b"),
            DeviceInfo { name: "n".into(), id: "i".into(), model: "m".into() },
        );
        assert!(c.authorize().unwrap_err().is_retryable());
    }
}
