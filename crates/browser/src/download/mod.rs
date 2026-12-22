mod file;

use std::collections::HashMap;
use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use renderer::FrameId;
use rt::{SyncMutex, SyncRwLock};
use tokio::sync::{broadcast, watch};
use url::Url;

use self::file::DownloadFile;
use crate::actor::{NavigationId, NavigationInitiator, TabId};
use crate::context::UserContextId;
use crate::emulation::{Scoped, Target};
use crate::network::{DownloadResponse, NavBody, TabNetworkHandle};

const EVENT_CAPACITY: usize = 256;

// https://source.chromium.org/chromium/chromium/src/+/main:components/download/internal/common/download_file_impl.cc — kUpdatePeriodMs
const PROGRESS_PERIOD: Duration = Duration::from_millis(500);

// https://w3c.github.io/webdriver-bidi/#download-behavior-struct
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DownloadBehavior {
    Allowed {
        destination_folder: PathBuf,
        naming: DownloadNaming,
    },
    Denied,
}

impl DownloadBehavior {
    #[must_use]
    pub fn is_supported(&self) -> bool {
        match self {
            Self::Allowed { .. } => file::CAN_SAVE_FILES,
            Self::Denied => true,
        }
    }
}

// https://chromedevtools.github.io/devtools-protocol/tot/Browser/#method-setDownloadBehavior
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DownloadNaming {
    SuggestedFilename,
    DownloadId,
}

// https://w3c.github.io/webdriver-bidi/#type-browsingContext-Download
// https://chromedevtools.github.io/devtools-protocol/tot/Browser/#event-downloadWillBegin — the guid names the saved file under allowAndName, so it is unique across browser runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DownloadId([u8; 16]);

impl DownloadId {
    // https://www.rfc-editor.org/rfc/rfc9562#name-uuid-version-4
    #[must_use]
    pub(crate) fn mint() -> Self {
        let mut bytes = [0; 16];
        getrandom::fill(&mut bytes).expect("the system random source is available");
        bytes[6] = (bytes[6] & 0x0f) | 0x40;
        bytes[8] = (bytes[8] & 0x3f) | 0x80;
        Self(bytes)
    }

    // https://www.rfc-editor.org/rfc/rfc9562#name-uuid-format
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let groups: Vec<&str> = text.split('-').collect();
        if groups.iter().map(|group| group.len()).ne([8, 4, 4, 4, 12]) {
            return None;
        }
        let digits = groups.concat();
        if !digits.bytes().all(|digit| digit.is_ascii_hexdigit()) {
            return None;
        }
        u128::from_str_radix(&digits, 16)
            .ok()
            .map(|value| Self(value.to_be_bytes()))
    }
}

impl fmt::Display for DownloadId {
    // https://www.rfc-editor.org/rfc/rfc9562#name-uuid-format
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (index, byte) in self.0.iter().enumerate() {
            if matches!(index, 4 | 6 | 8 | 10) {
                formatter.write_str("-")?;
            }
            write!(formatter, "{byte:02x}")?;
        }
        Ok(())
    }
}

// https://w3c.github.io/webdriver-bidi/#event-browsingContext-downloadWillBegin
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Download {
    pub id: DownloadId,
    pub tab: TabId,
    pub frame: FrameId,
    // https://html.spec.whatwg.org/multipage/document-sequences.html#the-rules-for-choosing-a-navigable — the tab that was opened only for this download; `tab` is its opener.
    pub opened_tab: Option<TabId>,
    pub user_context: UserContextId,
    // https://w3c.github.io/webdriver-bidi/#type-browsingContext-Navigation
    pub navigation: Option<NavigationId>,
    pub url: String,
}

// https://chromedevtools.github.io/devtools-protocol/tot/Browser/#event-downloadProgress
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DownloadProgress {
    pub received_bytes: u64,
    pub total_bytes: Option<u64>,
}

// https://w3c.github.io/webdriver-bidi/#event-browsingContext-downloadEnd
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DownloadOutcome {
    Complete { filepath: PathBuf },
    Canceled,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DownloadEvent {
    // https://w3c.github.io/webdriver-bidi/#event-browsingContext-downloadWillBegin
    WillBegin {
        download: Arc<Download>,
        suggested_filename: String,
    },
    // https://chromedevtools.github.io/devtools-protocol/tot/Browser/#event-downloadProgress
    Progress {
        download: Arc<Download>,
        progress: DownloadProgress,
    },
    // https://w3c.github.io/webdriver-bidi/#event-browsingContext-downloadEnd
    End {
        download: Arc<Download>,
        progress: DownloadProgress,
        outcome: DownloadOutcome,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DownloadControl {
    Running,
    Paused,
    Canceled,
}

struct ActiveDownload {
    user_context: UserContextId,
    control: watch::Sender<DownloadControl>,
}

pub(crate) struct DownloadRequest {
    pub(crate) tab: TabId,
    pub(crate) frame: FrameId,
    pub(crate) opened_tab: Option<TabId>,
    pub(crate) user_context: UserContextId,
    pub(crate) navigation: Option<NavigationId>,
    pub(crate) url: Url,
    pub(crate) source: DownloadSource,
}

pub(crate) enum DownloadSource {
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#populating-a-session-history-entry
    NavigationResponse {
        network: TabNetworkHandle,
        response: Box<DownloadResponse>,
    },
    // https://html.spec.whatwg.org/multipage/links.html#downloading-hyperlinks
    Hyperlink {
        network: TabNetworkHandle,
        initiator: Box<NavigationInitiator>,
        filename: Option<String>,
    },
    // https://html.spec.whatwg.org/multipage/links.html#handle-as-a-download
    Local {
        body: Option<Vec<u8>>,
        suggested_filename: String,
    },
}

// https://source.chromium.org/chromium/chromium/src/+/main:content/browser/download/download_manager_impl.cc — downloads belong to the browser profile, so a download outlives the tab that started it.
pub(crate) struct DownloadManager {
    policy: SyncRwLock<Scoped<DownloadBehavior>>,
    active: SyncMutex<HashMap<DownloadId, ActiveDownload>>,
    events: broadcast::Sender<DownloadEvent>,
}

impl Default for DownloadManager {
    fn default() -> Self {
        Self {
            policy: SyncRwLock::default(),
            active: SyncMutex::default(),
            events: broadcast::Sender::new(EVENT_CAPACITY),
        }
    }
}

impl DownloadManager {
    pub(crate) fn set_behavior(&self, target: Target, behavior: Option<DownloadBehavior>) {
        self.policy.write().store(target, behavior);
    }

    #[must_use]
    pub(crate) fn behavior(
        &self,
        tab: Option<TabId>,
        user_context: &UserContextId,
    ) -> Option<DownloadBehavior> {
        self.policy.read().resolve(tab, user_context).cloned()
    }

    pub(crate) fn forget_tab(&self, tab: TabId) {
        self.policy.write().forget_tab(tab);
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:content/browser/download/download_manager_impl.cc — destroying a profile shuts its download manager down, which cancels every running download.
    pub(crate) fn forget_user_context(&self, user_context: &UserContextId) {
        self.policy.write().forget_user_context(user_context);
        for download in self.active.lock().values() {
            if download.user_context == *user_context {
                download.control.send_replace(DownloadControl::Canceled);
            }
        }
    }

    pub(crate) fn cancel_all(&self) {
        for download in self.active.lock().values() {
            download.control.send_replace(DownloadControl::Canceled);
        }
    }

    #[must_use]
    pub(crate) fn subscribe(&self) -> broadcast::Receiver<DownloadEvent> {
        self.events.subscribe()
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Browser/#method-cancelDownload
    #[must_use]
    pub(crate) fn cancel(&self, id: DownloadId) -> bool {
        self.control(id, DownloadControl::Canceled)
    }

    #[must_use]
    pub(crate) fn pause(&self, id: DownloadId) -> bool {
        self.control(id, DownloadControl::Paused)
    }

    #[must_use]
    pub(crate) fn resume(&self, id: DownloadId) -> bool {
        self.control(id, DownloadControl::Running)
    }

    fn control(&self, id: DownloadId, next: DownloadControl) -> bool {
        let active = self.active.lock();
        let Some(download) = active.get(&id) else {
            return false;
        };
        download.control.send_if_modified(|control| {
            let changes = *control != DownloadControl::Canceled && *control != next;
            if changes {
                *control = next;
            }
            changes
        });
        true
    }

    // https://html.spec.whatwg.org/multipage/links.html#handle-as-a-download
    pub(crate) fn start(self: &Arc<Self>, request: DownloadRequest) {
        let DownloadRequest {
            tab,
            frame,
            opened_tab,
            user_context,
            navigation,
            url,
            source,
        } = request;
        let id = DownloadId::mint();
        let destination = Destination::resolve(self.behavior(Some(tab), &user_context), id);
        let (control, control_rx) = watch::channel(DownloadControl::Running);
        self.active.lock().insert(
            id,
            ActiveDownload {
                user_context: user_context.clone(),
                control,
            },
        );
        let job = DownloadJob {
            manager: Arc::clone(self),
            download: Arc::new(Download {
                id,
                tab,
                frame,
                opened_tab,
                user_context,
                navigation,
                url: url.to_string(),
            }),
            control: control_rx,
            progress: DownloadProgress::default(),
        };
        rt::spawn(job.run(url, source, destination));
    }
}

struct Destination {
    folder: PathBuf,
    name: Option<String>,
}

impl Destination {
    // https://w3c.github.io/webdriver-bidi/#get-download-behavior — unset is implementation-defined: save into the default download folder.
    fn resolve(behavior: Option<DownloadBehavior>, id: DownloadId) -> Option<Self> {
        match behavior {
            Some(DownloadBehavior::Denied) => None,
            Some(DownloadBehavior::Allowed {
                destination_folder,
                naming,
            }) => Some(Self {
                folder: destination_folder,
                name: match naming {
                    DownloadNaming::SuggestedFilename => None,
                    DownloadNaming::DownloadId => Some(id.to_string()),
                },
            }),
            None => file::default_folder().map(|folder| Self { folder, name: None }),
        }
    }

    async fn create(&self, suggested_filename: &str) -> Result<DownloadFile, Interrupted> {
        let name = self.name.as_deref().unwrap_or(suggested_filename);
        Ok(DownloadFile::create(&self.folder, name).await?)
    }
}

enum Interrupted {
    Canceled,
    Denied,
    HttpStatus(u16),
    Network(String),
    File(std::io::Error),
}

impl From<std::io::Error> for Interrupted {
    fn from(error: std::io::Error) -> Self {
        Self::File(error)
    }
}

impl fmt::Display for Interrupted {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Canceled => formatter.write_str("canceled"),
            Self::Denied => formatter.write_str("denied by the download behavior"),
            Self::HttpStatus(status) => write!(formatter, "the server answered {status}"),
            Self::Network(error) => write!(formatter, "the network failed: {error}"),
            Self::File(error) => write!(formatter, "the file could not be saved: {error}"),
        }
    }
}

struct DownloadJob {
    manager: Arc<DownloadManager>,
    download: Arc<Download>,
    control: watch::Receiver<DownloadControl>,
    progress: DownloadProgress,
}

impl DownloadJob {
    async fn run(mut self, url: Url, source: DownloadSource, destination: Option<Destination>) {
        let result = match source {
            DownloadSource::NavigationResponse { network, response } => {
                let suggested_filename = suggested_filename(
                    attachment_filename(&response.headers).as_deref(),
                    None,
                    &response.final_url,
                );
                self.begin(&suggested_filename);
                self.save_response(&network, *response, destination, &suggested_filename)
                    .await
            }
            DownloadSource::Hyperlink {
                network,
                initiator,
                filename,
            } => {
                self.fetch_hyperlink(&network, &url, &initiator, filename.as_deref(), destination)
                    .await
            }
            DownloadSource::Local {
                body,
                suggested_filename,
            } => {
                self.begin(&suggested_filename);
                self.save_local(body, destination, &suggested_filename)
                    .await
            }
        };
        let outcome = match result {
            Ok(filepath) => DownloadOutcome::Complete { filepath },
            Err(reason) => {
                logging::warn!(target: "browser::download", "download {} ended early: {reason}", self.download.id);
                DownloadOutcome::Canceled
            }
        };
        self.manager.active.lock().remove(&self.download.id);
        self.publish(DownloadEvent::End {
            download: Arc::clone(&self.download),
            progress: self.progress,
            outcome,
        });
    }

    fn publish(&self, event: DownloadEvent) {
        let _no_subscribers = self.manager.events.send(event);
    }

    fn begin(&self, suggested_filename: &str) {
        self.publish(DownloadEvent::WillBegin {
            download: Arc::clone(&self.download),
            suggested_filename: suggested_filename.to_owned(),
        });
    }

    // https://html.spec.whatwg.org/multipage/links.html#downloading-hyperlinks
    async fn fetch_hyperlink(
        &mut self,
        network: &TabNetworkHandle,
        url: &Url,
        initiator: &NavigationInitiator,
        attribute: Option<&str>,
        destination: Option<Destination>,
    ) -> Result<PathBuf, Interrupted> {
        let payload = renderer::NavigationPayload::get();
        let response = if destination.is_none() {
            Err(Interrupted::Denied)
        } else {
            tokio::select! {
                biased;
                () = canceled(&mut self.control) => Err(Interrupted::Canceled),
                response = network.navigate(url, Some(initiator), &payload) => {
                    response.map_err(|failure| Interrupted::Network(format!("{failure:?}")))
                }
            }
        };
        match response {
            Ok(response) => {
                let suggested_filename = suggested_filename(
                    attachment_filename(&response.headers).as_deref(),
                    attribute,
                    &response.final_url,
                );
                self.begin(&suggested_filename);
                self.save_response(network, response.into(), destination, &suggested_filename)
                    .await
            }
            Err(reason) => {
                self.begin(&suggested_filename(None, attribute, url));
                Err(reason)
            }
        }
    }

    async fn save_local(
        &mut self,
        body: Option<Vec<u8>>,
        destination: Option<Destination>,
        suggested_filename: &str,
    ) -> Result<PathBuf, Interrupted> {
        let destination = destination.ok_or(Interrupted::Denied)?;
        let body = body.ok_or_else(|| Interrupted::Network("the URL has no body".to_owned()))?;
        self.progress.total_bytes = Some(byte_count(&body));
        let mut file = destination.create(suggested_filename).await?;
        file.write(&body).await?;
        self.progress.received_bytes = byte_count(&body);
        Ok(file.finish().await?)
    }

    async fn save_response(
        &mut self,
        network: &TabNetworkHandle,
        response: DownloadResponse,
        destination: Option<Destination>,
        suggested_filename: &str,
    ) -> Result<PathBuf, Interrupted> {
        let meta = crate::intercept::ResponseMeta {
            url: response.final_url.clone(),
            status: response.status,
            status_text: response.status_text.clone(),
            mime_type: crate::network::mime_from_headers(&response.headers),
            headers: response.headers.clone(),
            from_cache: false,
        };
        let request = response
            .request_meta
            .clone()
            .filter(|_| matches!(response.body, NavBody::Stream(_)));
        let saved = self
            .save_body(response, destination, suggested_filename)
            .await;
        if let Some(request) = request {
            match saved {
                Ok(_) => network.broker().response_completed(
                    &request,
                    &meta,
                    usize::try_from(self.progress.received_bytes).unwrap_or(usize::MAX),
                ),
                Err(_) => network
                    .broker()
                    .fetch_error(&request, &meta.url, "net::ERR_ABORTED"),
            }
        }
        saved
    }

    // https://html.spec.whatwg.org/multipage/links.html#handle-as-a-download — an HTTP error status cancels the download, as in Chromium.
    async fn save_body(
        &mut self,
        response: DownloadResponse,
        destination: Option<Destination>,
        suggested_filename: &str,
    ) -> Result<PathBuf, Interrupted> {
        let destination = destination.ok_or(Interrupted::Denied)?;
        if !(200..300).contains(&response.status) {
            return Err(Interrupted::HttpStatus(response.status));
        }
        match response.body {
            NavBody::Bytes(body) => {
                self.save_local(Some(body), Some(destination), suggested_filename)
                    .await
            }
            NavBody::Stream(body) => {
                self.progress.total_bytes = expected_length(&response.headers);
                let file = destination.create(suggested_filename).await?;
                self.save_stream(file, body).await
            }
        }
    }

    async fn save_stream(
        &mut self,
        mut file: DownloadFile,
        mut body: net::Body,
    ) -> Result<PathBuf, Interrupted> {
        body.lift_deadline();
        let mut reported = Instant::now();
        loop {
            running(&mut self.control).await?;
            let chunk = tokio::select! {
                biased;
                _changed = self.control.changed() => continue,
                chunk = body.read_chunk() => chunk,
            };
            match chunk.map_err(|error| Interrupted::Network(error.to_string()))? {
                Some(chunk) => {
                    file.write(&chunk).await?;
                    self.progress.received_bytes += byte_count(&chunk);
                }
                None => return Ok(file.finish().await?),
            }
            if reported.elapsed() >= PROGRESS_PERIOD {
                reported = Instant::now();
                self.publish(DownloadEvent::Progress {
                    download: Arc::clone(&self.download),
                    progress: self.progress,
                });
            }
        }
    }
}

fn byte_count(bytes: &[u8]) -> u64 {
    u64::try_from(bytes.len()).unwrap_or(u64::MAX)
}

async fn canceled(control: &mut watch::Receiver<DownloadControl>) {
    let _state = control
        .wait_for(|control| *control == DownloadControl::Canceled)
        .await;
}

async fn running(control: &mut watch::Receiver<DownloadControl>) -> Result<(), Interrupted> {
    match control
        .wait_for(|control| *control != DownloadControl::Paused)
        .await
        .as_deref()
    {
        Ok(DownloadControl::Running) => Ok(()),
        Ok(DownloadControl::Paused | DownloadControl::Canceled) | Err(_) => {
            Err(Interrupted::Canceled)
        }
    }
}

// https://httpwg.org/specs/rfc9110.html#field.content-length — the length counts encoded bytes, so it says nothing about the size of a decoded body.
fn expected_length(headers: &[(String, String)]) -> Option<u64> {
    let field = |wanted: &str| {
        headers
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(wanted))
            .map(|(_, value)| value.trim())
    };
    if field("content-encoding").is_some() {
        return None;
    }
    field("content-length")?.parse().ok()
}

// https://httpwg.org/specs/rfc6266.html#disposition.type
#[must_use]
pub(crate) fn is_attachment(headers: &[(String, String)]) -> bool {
    net::ContentDisposition::from_headers(headers).is_some_and(|disposition| disposition.attachment)
}

// https://httpwg.org/specs/rfc6266.html#disposition.parameter.filename — only an attachment's filename names the saved file.
#[must_use]
pub(crate) fn attachment_filename(headers: &[(String, String)]) -> Option<String> {
    net::ContentDisposition::from_headers(headers)
        .filter(|disposition| disposition.attachment)
        .and_then(|disposition| disposition.filename)
}

fn percent_decode(input: &str) -> Option<String> {
    percent_encoding::percent_decode_str(input)
        .decode_utf8()
        .ok()
        .map(std::borrow::Cow::into_owned)
}

// https://html.spec.whatwg.org/multipage/links.html#handle-as-a-download — the response's Content-Disposition filename wins over the download attribute, then the URL's last path segment.
#[must_use]
pub(crate) fn suggested_filename(
    disposition: Option<&str>,
    attribute: Option<&str>,
    url: &Url,
) -> String {
    let from_disposition = disposition.map(str::trim).filter(|name| !name.is_empty());
    let from_attribute = attribute.map(str::trim).filter(|name| !name.is_empty());
    let from_url = || {
        if matches!(url.scheme(), "data" | "blob" | "about") {
            return None;
        }
        url.path_segments()
            .and_then(|mut segments| segments.next_back())
            .filter(|segment| !segment.is_empty())
            .and_then(percent_decode)
    };
    let name = from_disposition
        .or(from_attribute)
        .map(str::to_owned)
        .or_else(from_url)
        .unwrap_or_default();
    sanitize(&name)
}

// https://html.spec.whatwg.org/multipage/links.html#handle-as-a-download — UA-defined: never let a suggested name leave the destination folder.
fn sanitize(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|ch| {
            if ch.is_control() || matches!(ch, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
            {
                '_'
            } else {
                ch
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches(|ch: char| ch == '.' || ch.is_whitespace());
    if trimmed.is_empty() {
        "download".to_owned()
    } else {
        trimmed.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(value: &str) -> Vec<(String, String)> {
        vec![("Content-Disposition".to_owned(), value.to_owned())]
    }

    // https://httpwg.org/specs/rfc6266.html#disposition.type
    #[test]
    fn only_attachment_dispositions_download() {
        assert!(is_attachment(&header("attachment; filename=a.txt")));
        assert!(!is_attachment(&header("inline; filename=a.txt")));
        assert!(!is_attachment(&[]));
    }

    // https://html.spec.whatwg.org/multipage/links.html#handle-as-a-download
    #[test]
    fn suggested_filename_prefers_the_response_then_the_attribute_then_the_url() {
        let url = Url::parse("https://example.test/dir/report%20one.pdf").expect("url");
        assert_eq!(
            suggested_filename(Some("header.txt"), Some("attr.txt"), &url),
            "header.txt"
        );
        assert_eq!(suggested_filename(None, Some("attr.txt"), &url), "attr.txt");
        assert_eq!(suggested_filename(None, Some(" "), &url), "report one.pdf");
        assert_eq!(suggested_filename(None, None, &url), "report one.pdf");
        let data = Url::parse("data:text/plain,hi").expect("url");
        assert_eq!(suggested_filename(None, None, &data), "download");
    }

    // https://html.spec.whatwg.org/multipage/links.html#handle-as-a-download
    #[test]
    fn suggested_filename_cannot_escape_the_folder() {
        let url = Url::parse("https://example.test/").expect("url");
        assert_eq!(
            suggested_filename(None, Some("../../etc/passwd"), &url),
            "_.._etc_passwd"
        );
        assert_eq!(suggested_filename(None, Some(".."), &url), "download");
    }

    // https://www.rfc-editor.org/rfc/rfc9562#name-uuid-format
    #[test]
    fn a_download_id_reads_back_from_its_text() {
        let id = DownloadId::mint();
        let text = id.to_string();
        assert_eq!(text.len(), 36, "{text}");
        assert_eq!(text.as_bytes()[14], b'4', "a version 4 UUID: {text}");
        assert_eq!(DownloadId::parse(&text), Some(id));
        for malformed in [
            "",
            "1",
            &text[1..],
            &text.replace('-', ""),
            &text.replace('4', "g"),
        ] {
            assert_eq!(DownloadId::parse(malformed), None, "{malformed}");
        }
    }

    // https://w3c.github.io/webdriver-bidi/#get-download-behavior
    // https://chromedevtools.github.io/devtools-protocol/tot/Browser/#method-setDownloadBehavior
    #[test]
    fn the_behavior_picks_the_folder_and_the_file_name() {
        let id = DownloadId::mint();
        let resolve = |behavior| Destination::resolve(behavior, id);
        assert!(resolve(Some(DownloadBehavior::Denied)).is_none());
        let folder = PathBuf::from("/tmp/x");
        let named = |naming| {
            let destination = resolve(Some(DownloadBehavior::Allowed {
                destination_folder: folder.clone(),
                naming,
            }))
            .expect("allowed");
            assert_eq!(destination.folder, folder);
            destination.name
        };
        assert_eq!(named(DownloadNaming::SuggestedFilename), None);
        assert_eq!(named(DownloadNaming::DownloadId), Some(id.to_string()));
        assert!(resolve(None).is_some());
    }

    // https://httpwg.org/specs/rfc9110.html#field.content-length
    #[test]
    fn only_an_unencoded_body_has_a_known_length() {
        let length = ("Content-Length".to_owned(), "12".to_owned());
        assert_eq!(expected_length(std::slice::from_ref(&length)), Some(12));
        let encoding = ("Content-Encoding".to_owned(), "gzip".to_owned());
        assert_eq!(expected_length(&[length, encoding]), None);
        assert_eq!(expected_length(&[]), None);
    }

    fn local_request(user_context: &UserContextId, body: &[u8]) -> DownloadRequest {
        DownloadRequest {
            tab: TabId::new(1),
            frame: FrameId::MAIN,
            opened_tab: None,
            user_context: user_context.clone(),
            navigation: None,
            url: Url::parse("data:text/plain,hi").expect("url"),
            source: DownloadSource::Local {
                body: Some(body.to_owned()),
                suggested_filename: "hi.txt".to_owned(),
            },
        }
    }

    // https://w3c.github.io/webdriver-bidi/#event-browsingContext-downloadWillBegin
    // https://w3c.github.io/webdriver-bidi/#event-browsingContext-downloadEnd
    #[tokio::test]
    async fn a_download_reports_its_start_and_its_end() {
        let manager = Arc::new(DownloadManager::default());
        let context = UserContextId::default_context();
        let folder =
            std::env::temp_dir().join(format!("tinybrowser-download-{}", DownloadId::mint()));
        let mut events = manager.subscribe();
        manager.set_behavior(
            Target::Global,
            Some(DownloadBehavior::Allowed {
                destination_folder: folder.clone(),
                naming: DownloadNaming::DownloadId,
            }),
        );
        manager.start(local_request(&context, b"hi"));
        let DownloadEvent::WillBegin {
            download,
            suggested_filename,
        } = events.recv().await.expect("begin")
        else {
            panic!("a download starts with its begin event");
        };
        assert_eq!(suggested_filename, "hi.txt");
        let DownloadEvent::End {
            download: ended,
            progress,
            outcome: DownloadOutcome::Complete { filepath },
        } = events.recv().await.expect("end")
        else {
            panic!("the download completes");
        };
        assert_eq!(ended, download);
        assert_eq!(progress.received_bytes, 2);
        assert_eq!(filepath, folder.join(download.id.to_string()));
        assert_eq!(std::fs::read(&filepath).expect("saved"), b"hi");
        assert!(!manager.cancel(download.id), "a finished download is gone");
        let _ = std::fs::remove_dir_all(&folder);

        manager.set_behavior(Target::Global, Some(DownloadBehavior::Denied));
        manager.start(local_request(&context, b"hi"));
        assert!(matches!(
            events.recv().await.expect("begin"),
            DownloadEvent::WillBegin { .. }
        ));
        assert!(matches!(
            events.recv().await.expect("end"),
            DownloadEvent::End {
                outcome: DownloadOutcome::Canceled,
                ..
            }
        ));
    }

    #[tokio::test]
    async fn a_paused_download_waits_and_a_canceled_one_stays_canceled() {
        let manager = DownloadManager::default();
        let id = DownloadId::mint();
        let context = UserContextId::parse("ctx-1".to_owned()).expect("ctx");
        let (control, mut state) = watch::channel(DownloadControl::Running);
        manager.active.lock().insert(
            id,
            ActiveDownload {
                user_context: context.clone(),
                control,
            },
        );
        assert!(running(&mut state).await.is_ok());
        assert!(manager.pause(id));
        assert!(
            rt::timeout(Duration::from_millis(20), running(&mut state))
                .await
                .is_err(),
            "a paused download reads nothing"
        );
        assert!(manager.resume(id));
        assert!(running(&mut state).await.is_ok());
        manager.forget_user_context(&context);
        assert!(manager.resume(id), "the download is still winding down");
        assert!(matches!(
            running(&mut state).await,
            Err(Interrupted::Canceled)
        ));
    }

    #[test]
    fn download_manager_resolves_and_forgets_scoped_behavior() {
        let manager = DownloadManager::default();
        let ctx = UserContextId::parse("ctx-1".to_owned()).expect("ctx");
        let tab = TabId::new(42);
        assert_eq!(manager.behavior(Some(tab), &ctx), None);

        manager.set_behavior(Target::Global, Some(DownloadBehavior::Denied));
        assert_eq!(
            manager.behavior(Some(tab), &ctx),
            Some(DownloadBehavior::Denied)
        );

        let folder = PathBuf::from("/tmp/dl");
        manager.set_behavior(
            Target::UserContext(ctx.clone()),
            Some(DownloadBehavior::Allowed {
                destination_folder: folder.clone(),
                naming: DownloadNaming::SuggestedFilename,
            }),
        );
        assert_eq!(
            manager.behavior(Some(tab), &ctx),
            Some(DownloadBehavior::Allowed {
                destination_folder: folder,
                naming: DownloadNaming::SuggestedFilename,
            })
        );

        manager.set_behavior(Target::Tab(tab), Some(DownloadBehavior::Denied));
        assert_eq!(
            manager.behavior(Some(tab), &ctx),
            Some(DownloadBehavior::Denied)
        );

        manager.forget_tab(tab);
        assert!(matches!(
            manager.behavior(Some(tab), &ctx),
            Some(DownloadBehavior::Allowed { .. })
        ));

        manager.forget_user_context(&ctx);
        assert_eq!(
            manager.behavior(Some(tab), &ctx),
            Some(DownloadBehavior::Denied)
        );
    }
}
