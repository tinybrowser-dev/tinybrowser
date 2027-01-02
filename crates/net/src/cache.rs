// https://fetch.spec.whatwg.org/#http-network-or-cache-fetch
// https://www.rfc-editor.org/rfc/rfc9111

use std::collections::HashMap;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::task::{Context, Poll};
use std::time::{Instant, SystemTime};

use bytes::Bytes;
use cookies::Site;
use http::header::{self, HeaderValue};
use http_body::{Body as _, Frame};
use http_body_util::BodyExt as _;
use rt::{Clock, SyncMutex};
use url::Url;

use crate::AddressSpace;
use crate::error::NetError;
use crate::fetch::RequestCache;
use crate::protocol::{
    HeaderMap, Method, combined_header, get_decode_split, isomorphic_decode, split_header_value,
};
use crate::transport::{WireBody, WireResponse, buffered_body};

const MAX_ENTRIES: usize = 1024;
const MAX_BYTES: usize = 64 * 1024 * 1024;
// https://source.chromium.org/chromium/chromium/src/+/main:net/disk_cache/memory/mem_backend_impl.cc — one entry holds at most an eighth of the cache
const MAX_ENTRY_BYTES: usize = MAX_BYTES / 8;

// https://fetch.spec.whatwg.org/#determine-the-http-cache-partition
// https://github.com/whatwg/fetch/issues/1253 — Chrome and Firefox keep responses fetched with and without credentials apart
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
struct CacheKey {
    partition: Site,
    credentialed: bool,
    url: Url,
}

pub(crate) struct CacheRequest<'a> {
    pub(crate) method: &'a Method,
    pub(crate) url: &'a Url,
    pub(crate) headers: &'a HeaderMap,
    pub(crate) partition: Option<Site>,
    pub(crate) credentialed: bool,
    pub(crate) mode: RequestCache,
    // https://wicg.github.io/private-network-access/#integration-with-fetch
    pub(crate) required_space: AddressSpace,
}

impl CacheRequest<'_> {
    fn key(&self, url: &Url) -> Option<CacheKey> {
        Some(CacheKey {
            partition: self.partition.clone()?,
            credentialed: self.credentialed,
            url: url.clone(),
        })
    }

    fn has_page_conditional(&self) -> bool {
        CONDITIONAL_HEADERS
            .iter()
            .any(|name| self.headers.get(name).is_some())
    }

    // https://w3c.github.io/webappsec-clear-site-data/#clear-response
    fn clears_cache(&self, response: &HeaderMap) -> bool {
        self.credentialed
            && secure_context::is_potentially_trustworthy(self.url)
            && get_decode_split(response, "clear-site-data").is_some_and(|types| {
                types
                    .iter()
                    .any(|kind| matches!(kind.as_str(), "\"cache\"" | "\"*\""))
            })
    }

    // https://fetch.spec.whatwg.org/#http-network-or-cache-fetch
    fn effective_mode(&self) -> RequestCache {
        match self.mode {
            RequestCache::Default if self.has_page_conditional() => RequestCache::NoStore,
            mode => mode,
        }
    }
}

// https://fetch.spec.whatwg.org/#http-network-or-cache-fetch
const CONDITIONAL_HEADERS: [&str; 5] = [
    "if-modified-since",
    "if-none-match",
    "if-unmodified-since",
    "if-match",
    "if-range",
];

// https://www.rfc-editor.org/rfc/rfc9111#section-3
#[derive(Clone)]
struct StoredHead {
    status: u16,
    headers: HeaderMap,
    control: CacheControl,
    // https://www.rfc-editor.org/rfc/rfc9111#section-4.1
    request_headers: HeaderMap,
    http2: bool,
    // https://wicg.github.io/private-network-access/#ip-address-space
    address_space: AddressSpace,
    stored_at: Instant,
    stored_wall: SystemTime,
}

impl StoredHead {
    fn is_encoded(&self) -> bool {
        get_decode_split(&self.headers, "content-encoding").is_some_and(|codings| {
            codings
                .iter()
                .any(|coding| !coding.is_empty() && !coding.eq_ignore_ascii_case("identity"))
        })
    }
}

struct StoredResponse {
    head: StoredHead,
    body: Bytes,
    last_used: AtomicU64,
}

impl StoredResponse {
    fn weight(&self) -> usize {
        self.body.len()
            + header_bytes(&self.head.headers)
            + header_bytes(&self.head.request_headers)
    }

    fn length(&self) -> Option<u64> {
        u64::try_from(self.body.len()).ok()
    }
}

fn header_bytes(headers: &HeaderMap) -> usize {
    headers
        .iter()
        .map(|(name, value)| name.len() + value.len())
        .sum()
}

struct Answer {
    status: u16,
    headers: HeaderMap,
    body: Bytes,
}

impl Answer {
    fn whole(stored: &StoredResponse) -> Self {
        Self {
            status: stored.head.status,
            headers: stored.head.headers.clone(),
            body: stored.body.clone(),
        }
    }

    fn into_wire(self, head: &StoredHead) -> WireResponse {
        WireResponse {
            status: self.status,
            headers: self.headers,
            body: buffered_body(self.body),
            http2: head.http2,
            address_space: head.address_space,
        }
    }
}

// https://www.rfc-editor.org/rfc/rfc9111#section-5.2
#[derive(Clone, Debug, Default)]
struct CacheControl {
    directives: HashMap<String, Option<String>>,
}

enum DeltaSeconds {
    Absent,
    Invalid,
    Seconds(u64),
}

impl CacheControl {
    fn parse(headers: &HeaderMap) -> Self {
        let mut directives: HashMap<String, Option<String>> = HashMap::new();
        for directive in get_decode_split(headers, "cache-control").unwrap_or_default() {
            let (name, value) = directive
                .split_once('=')
                .map_or((directive.as_str(), None), |(name, value)| {
                    (name, Some(value))
                });
            // https://www.rfc-editor.org/rfc/rfc9111#section-4.2.1
            directives
                .entry(name.trim().to_ascii_lowercase())
                .or_insert_with(|| value.map(|value| unquote(value.trim()).to_owned()));
        }
        Self { directives }
    }

    fn has(&self, name: &str) -> bool {
        self.directives.contains_key(name)
    }

    fn seconds(&self, name: &str) -> Option<u64> {
        match self.delta_seconds(name) {
            DeltaSeconds::Seconds(seconds) => Some(seconds),
            DeltaSeconds::Absent | DeltaSeconds::Invalid => None,
        }
    }

    // https://www.rfc-editor.org/rfc/rfc9111#section-1.2.2
    fn delta_seconds(&self, name: &str) -> DeltaSeconds {
        match self.directives.get(name) {
            None => DeltaSeconds::Absent,
            Some(Some(value)) => match value.parse::<u64>() {
                Ok(seconds) => DeltaSeconds::Seconds(seconds),
                Err(_) => DeltaSeconds::Invalid,
            },
            Some(None) => DeltaSeconds::Invalid,
        }
    }
}

// https://www.rfc-editor.org/rfc/rfc9110#section-5.6.4
fn unquote(value: &str) -> &str {
    value
        .strip_prefix('"')
        .and_then(|value| value.strip_suffix('"'))
        .unwrap_or(value)
}

#[derive(Default)]
struct Entries {
    variants: HashMap<CacheKey, Vec<Arc<StoredResponse>>>,
    count: usize,
    bytes: usize,
}

impl Entries {
    fn remove_url(&mut self, url: &Url, partition: &Site) {
        self.remove_where(|key| key.url == *url && key.partition == *partition);
    }

    // https://w3c.github.io/webappsec-clear-site-data/#clear-cache — Chrome and Firefox clear only the partition the response was fetched in
    fn remove_host(&mut self, url: &Url, partition: &Site) {
        self.remove_where(|key| key.url.host() == url.host() && key.partition == *partition);
    }

    fn remove_where(&mut self, matches: impl Fn(&CacheKey) -> bool) {
        let (mut count, mut bytes) = (0, 0);
        self.variants.retain(|key, variants| {
            let keep = !matches(key);
            if !keep {
                count += variants.len();
                bytes += variants.iter().map(|entry| entry.weight()).sum::<usize>();
            }
            keep
        });
        self.count -= count;
        self.bytes -= bytes;
    }

    // https://www.rfc-editor.org/rfc/rfc9111#section-4.1
    fn insert(&mut self, key: CacheKey, entry: Arc<StoredResponse>) {
        self.bytes += entry.weight();
        let variants = self.variants.entry(key).or_default();
        if let Some(slot) = variants
            .iter_mut()
            .find(|existing| same_representation(&existing.head, &entry.head))
        {
            self.bytes -= slot.weight();
            *slot = entry;
        } else {
            variants.push(entry);
            self.count += 1;
        }
        while self.count > MAX_ENTRIES || self.bytes > MAX_BYTES {
            self.evict_least_recent();
        }
    }

    fn evict_least_recent(&mut self) {
        let oldest = self
            .variants
            .iter()
            .flat_map(|(key, variants)| variants.iter().enumerate().map(move |at| (key, at)))
            .min_by_key(|(_, (_, entry))| entry.last_used.load(Ordering::Relaxed))
            .map(|(key, (index, _))| (key.clone(), index));
        let (key, index) = oldest.expect("an over-full cache holds an entry");
        let variants = self
            .variants
            .get_mut(&key)
            .expect("the evicted key is present");
        let evicted = variants.remove(index);
        if variants.is_empty() {
            self.variants.remove(&key);
        }
        self.count -= 1;
        self.bytes -= evicted.weight();
    }
}

// https://www.rfc-editor.org/rfc/rfc9111#section-4.3.1
enum Refresh {
    Validate {
        etag: Option<HeaderValue>,
        last_modified: Option<HeaderValue>,
    },
    // https://www.rfc-editor.org/rfc/rfc9111#section-3.4
    Complete {
        range: HeaderValue,
        etag: Option<HeaderValue>,
    },
}

pub(crate) struct Revalidation {
    stored: Arc<StoredResponse>,
    refresh: Refresh,
}

impl Revalidation {
    // https://www.rfc-editor.org/rfc/rfc9111#section-4.3.1
    fn validate(stored: Arc<StoredResponse>) -> Option<Self> {
        let etag = stored.head.headers.value("etag").cloned();
        let last_modified = stored.head.headers.value("last-modified").cloned();
        (etag.is_some() || last_modified.is_some()).then_some(Self {
            stored,
            refresh: Refresh::Validate {
                etag,
                last_modified,
            },
        })
    }

    // https://www.rfc-editor.org/rfc/rfc9111#section-3.4
    fn complete(stored: Arc<StoredResponse>) -> Option<Self> {
        let (start, total) = content_range(&stored.head.headers)?;
        let length = stored.length()?;
        if start != 0 || length >= total || stored.head.is_encoded() {
            return None;
        }
        let range = HeaderValue::from_str(&format!("bytes={length}-")).ok()?;
        let etag = stored
            .head
            .headers
            .value("etag")
            .filter(|etag| !is_weak(&isomorphic_decode(etag.as_bytes())))
            .cloned();
        Some(Self {
            stored,
            refresh: Refresh::Complete { range, etag },
        })
    }

    pub(crate) fn apply(&self, headers: &mut HeaderMap) {
        match &self.refresh {
            Refresh::Validate {
                etag,
                last_modified,
            } => {
                if let Some(etag) = etag {
                    headers.append_header(header::IF_NONE_MATCH, etag.clone());
                }
                if let Some(modified) = last_modified {
                    headers.append_header(header::IF_MODIFIED_SINCE, modified.clone());
                }
            }
            Refresh::Complete { range, etag } => {
                headers.append_header(header::RANGE, range.clone());
                // https://www.rfc-editor.org/rfc/rfc9110#section-13.1.5
                if let Some(etag) = etag {
                    headers.append_header(header::IF_RANGE, etag.clone());
                }
            }
        }
    }
}

pub(crate) enum Lookup {
    Stored(WireResponse),
    // https://fetch.spec.whatwg.org/#concept-request-cache-mode
    NetworkError,
    Fetch(Option<Revalidation>),
}

pub(crate) struct Received {
    pub(crate) response: WireResponse,
    pub(crate) recording: Option<SharedRecording>,
    // https://w3c.github.io/webdriver-bidi/#type-network-ResponseData
    pub(crate) from_cache: bool,
}

impl Received {
    pub(crate) fn stored(response: WireResponse) -> Self {
        Self {
            response,
            recording: None,
            from_cache: true,
        }
    }

    fn passed(response: WireResponse) -> Self {
        Self {
            response,
            recording: None,
            from_cache: false,
        }
    }
}

// https://www.rfc-editor.org/rfc/rfc9111#section-3.3 — a response is stored once its whole body has been read
impl std::fmt::Debug for Recording {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("Recording").finish_non_exhaustive()
    }
}

pub(crate) struct Recording {
    cache: Arc<HttpCache>,
    key: CacheKey,
    head: StoredHead,
    body: Vec<u8>,
}

impl Recording {
    pub(crate) fn commit(self) {
        self.cache.insert(self.key, self.head, self.body.into());
    }
}

pub(crate) type SharedRecording = Arc<SyncMutex<Option<Recording>>>;

struct RecordedBody {
    prefix: Option<Bytes>,
    inner: WireBody,
    recording: SharedRecording,
}

impl RecordedBody {
    fn record(&self, data: &Bytes) {
        let mut slot = self.recording.lock();
        if let Some(recording) = slot.as_mut() {
            if recording.body.len() + data.len() > MAX_ENTRY_BYTES {
                *slot = None;
            } else {
                recording.body.extend_from_slice(data);
            }
        }
    }
}

impl http_body::Body for RecordedBody {
    type Data = Bytes;
    type Error = NetError;

    fn poll_frame(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, NetError>>> {
        let this = self.get_mut();
        if let Some(prefix) = this.prefix.take() {
            this.record(&prefix);
            return Poll::Ready(Some(Ok(Frame::data(prefix))));
        }
        let polled = Pin::new(&mut this.inner).poll_frame(cx);
        match &polled {
            Poll::Ready(Some(Ok(frame))) => {
                if let Some(data) = frame.data_ref() {
                    this.record(data);
                }
            }
            Poll::Ready(Some(Err(_))) => *this.recording.lock() = None,
            Poll::Ready(None) | Poll::Pending => {}
        }
        polled
    }
}

// https://w3c.github.io/webappsec-clear-site-data/#clear-cache — told which partition a response cleared, for caches outside the network layer
pub type CacheCleared = Arc<dyn Fn(&Site) + Send + Sync>;

pub struct HttpCache {
    clock: Clock,
    cleared: Option<CacheCleared>,
    entries: SyncMutex<Entries>,
    uses: AtomicU64,
    disabled: AtomicBool,
}

impl HttpCache {
    pub(crate) fn new(clock: Clock, cleared: Option<CacheCleared>) -> Self {
        Self {
            clock,
            cleared,
            entries: SyncMutex::new(Entries::default()),
            uses: AtomicU64::new(0),
            disabled: AtomicBool::new(false),
        }
    }

    pub fn set_disabled(&self, disabled: bool) {
        self.disabled.store(disabled, Ordering::Relaxed);
    }

    fn is_disabled(&self) -> bool {
        self.disabled.load(Ordering::Relaxed)
    }

    pub fn clear(&self) {
        *self.entries.lock() = Entries::default();
    }

    // https://fetch.spec.whatwg.org/#http-network-or-cache-fetch
    // https://www.rfc-editor.org/rfc/rfc9111#section-4
    pub(crate) fn lookup(&self, request: &CacheRequest<'_>) -> Lookup {
        let mode = request.effective_mode();
        let directives = RequestDirectives::parse(request.headers);
        let stored = if self.is_disabled() {
            None
        } else {
            self.select(request)
        };
        if mode == RequestCache::OnlyIfCached {
            return stored
                .and_then(|entry| self.serve(&entry, request))
                .map_or(Lookup::NetworkError, Lookup::Stored);
        }
        // https://www.rfc-editor.org/rfc/rfc9111#section-5.2.1.7
        if directives.only_if_cached {
            return Lookup::Stored(
                stored
                    .filter(|entry| usable(&entry.head, &directives, &self.clock))
                    .and_then(|entry| self.serve(&entry, request))
                    .unwrap_or_else(gateway_timeout),
            );
        }
        // https://www.rfc-editor.org/rfc/rfc9111#section-5.2.1.5
        if directives.no_store {
            return Lookup::Fetch(None);
        }
        let Some(entry) = stored else {
            return Lookup::Fetch(None);
        };
        let reusable = match mode {
            RequestCache::NoStore | RequestCache::Reload => return Lookup::Fetch(None),
            RequestCache::NoCache => false,
            // https://www.rfc-editor.org/rfc/rfc9111#section-5.2.1.4
            RequestCache::ForceCache | RequestCache::OnlyIfCached => !directives.no_cache,
            RequestCache::Default => usable(&entry.head, &directives, &self.clock),
        };
        if answer(&entry, request.headers).is_none() {
            // https://www.rfc-editor.org/rfc/rfc9111#section-3.4
            let completable = reusable && request.headers.get("range").is_none();
            return Lookup::Fetch(completable.then(|| Revalidation::complete(entry)).flatten());
        }
        if reusable && let Some(response) = self.serve(&entry, request) {
            return Lookup::Stored(response);
        }
        Lookup::Fetch(Revalidation::validate(entry))
    }

    // https://www.rfc-editor.org/rfc/rfc9111#section-4
    fn serve(&self, entry: &StoredResponse, request: &CacheRequest<'_>) -> Option<WireResponse> {
        let mut answer = answer(entry, request.headers)?;
        answer.headers.set(
            header::AGE,
            HeaderValue::from(current_age(&entry.head, &self.clock)),
        );
        entry
            .last_used
            .store(self.uses.fetch_add(1, Ordering::Relaxed), Ordering::Relaxed);
        Some(answer.into_wire(&entry.head))
    }

    // https://fetch.spec.whatwg.org/#http-network-or-cache-fetch — None asks for the request to be sent again without the cache's own headers, because the reply cannot be combined with the stored response
    pub(crate) fn receive(
        self: &Arc<Self>,
        request: &CacheRequest<'_>,
        revalidation: Option<Revalidation>,
        response: WireResponse,
    ) -> Option<Received> {
        // https://w3c.github.io/webappsec-clear-site-data/#fetch-integration
        if request.clears_cache(&response.headers)
            && let Some(partition) = &request.partition
        {
            self.entries.lock().remove_host(request.url, partition);
            if let Some(cleared) = &self.cleared {
                cleared(partition);
            }
        }
        if !request.method.is_safe() {
            self.invalidate(request, &response);
            return Some(self.record(request, None, response));
        }
        let Some(Revalidation { stored, refresh }) = revalidation else {
            return Some(self.record(request, None, response));
        };
        match (refresh, response.status) {
            (Refresh::Validate { etag, .. }, 304) => {
                self.freshen(request, &stored, etag.as_ref(), &response)
            }
            (Refresh::Complete { .. }, 206) => self.join(request, &stored, response),
            (Refresh::Complete { .. }, 304 | 416) => None,
            (Refresh::Validate { .. } | Refresh::Complete { .. }, _) => {
                Some(self.record(request, None, response))
            }
        }
    }

    // https://www.rfc-editor.org/rfc/rfc9111#section-4.3.4
    fn freshen(
        &self,
        request: &CacheRequest<'_>,
        stored: &StoredResponse,
        sent: Option<&HeaderValue>,
        response: &WireResponse,
    ) -> Option<Received> {
        if let (Some(sent), Some(fresh)) = (sent, response.headers.value("etag"))
            && opaque_tag(&isomorphic_decode(sent.as_bytes()))
                != opaque_tag(&isomorphic_decode(fresh.as_bytes()))
        {
            return None;
        }
        let headers = merged_headers(&stored.head.headers, &response.headers);
        let head = StoredHead {
            control: CacheControl::parse(&headers),
            headers,
            request_headers: stored.head.request_headers.clone(),
            stored_at: self.clock.monotonic(),
            stored_wall: self.clock.now(),
            ..stored.head
        };
        let fresh = StoredResponse {
            head,
            body: stored.body.clone(),
            last_used: AtomicU64::new(0),
        };
        let answer = answer(&fresh, request.headers)?;
        let wire = answer.into_wire(&fresh.head);
        if !fresh.head.control.has("no-store")
            && !request.clears_cache(&response.headers)
            && let Some(key) = request.key(request.url)
        {
            self.insert(key, fresh.head, fresh.body);
        }
        Some(Received::stored(wire))
    }

    // https://www.rfc-editor.org/rfc/rfc9111#section-3.4
    fn join(
        self: &Arc<Self>,
        request: &CacheRequest<'_>,
        stored: &StoredResponse,
        response: WireResponse,
    ) -> Option<Received> {
        let (stored_start, stored_total) = content_range(&stored.head.headers)?;
        let (start, total) = content_range(&response.headers)?;
        let known = field(&stored.head.headers, "etag")?;
        let fresh = field(&response.headers, "etag")?;
        if stored_start != 0
            || Some(start) != stored.length()
            || total != stored_total
            || !strong_match(&known, &fresh)
        {
            return None;
        }
        let mut headers = merged_headers(&stored.head.headers, &response.headers);
        headers.remove("content-range");
        headers.set(header::CONTENT_LENGTH, HeaderValue::from(total));
        Some(self.record(
            request,
            Some(stored.body.clone()),
            WireResponse {
                status: 200,
                headers,
                ..response
            },
        ))
    }

    // https://www.rfc-editor.org/rfc/rfc9111#section-3
    fn record(
        self: &Arc<Self>,
        request: &CacheRequest<'_>,
        prefix: Option<Bytes>,
        response: WireResponse,
    ) -> Received {
        let storable = self.storable(request, &response);
        // https://fetch.spec.whatwg.org/#http-redirect-fetch — the body of a redirect is never read
        if matches!(response.status, 301 | 302 | 303 | 307 | 308)
            && response.headers.get("location").is_some()
        {
            if let Some((key, head)) = storable {
                self.insert(key, head, Bytes::new());
            }
            return Received::passed(response);
        }
        // https://www.rfc-editor.org/rfc/rfc9111#section-3.3 — a response without content is complete with its header section.
        if prefix.is_none() && response.body.is_end_stream() {
            if let Some((key, head)) = storable {
                self.insert(key, head, Bytes::new());
            }
            return Received::passed(response);
        }
        let too_long = field(&response.headers, "content-length")
            .and_then(|length| length.parse::<usize>().ok())
            .is_some_and(|length| length > MAX_ENTRY_BYTES);
        let recording = storable.filter(|_| !too_long).map(|(key, head)| Recording {
            cache: Arc::clone(self),
            key,
            head,
            body: Vec::new(),
        });
        if recording.is_none() && prefix.is_none() {
            return Received::passed(response);
        }
        let recording = Arc::new(SyncMutex::new(recording));
        let body = RecordedBody {
            prefix,
            inner: response.body,
            recording: Arc::clone(&recording),
        }
        .boxed_unsync();
        Received {
            response: WireResponse { body, ..response },
            recording: Some(recording),
            from_cache: false,
        }
    }

    // https://www.rfc-editor.org/rfc/rfc9111#section-3
    fn storable(
        &self,
        request: &CacheRequest<'_>,
        response: &WireResponse,
    ) -> Option<(CacheKey, StoredHead)> {
        let target = if *request.method == Method::GET {
            (!request.has_page_conditional()).then(|| request.url.clone())
        } else if request.method.is_safe() || !(200..400).contains(&response.status) {
            None
        } else {
            // https://www.rfc-editor.org/rfc/rfc9110#section-8.7
            response_url(&response.headers, "content-location", request.url)
        }?;
        let control = CacheControl::parse(&response.headers);
        if self.is_disabled()
            || request.effective_mode() == RequestCache::NoStore
            || RequestDirectives::parse(request.headers).no_store
            || request.clears_cache(&response.headers)
            || !storable_response(response.status, &response.headers, &control)
        {
            return None;
        }
        let mut request_headers = request.headers.clone();
        if *request.method != Method::GET {
            for name in CONDITIONAL_HEADERS {
                request_headers.remove(name);
            }
            request_headers.remove("range");
        }
        let head = StoredHead {
            status: response.status,
            headers: response.headers.clone(),
            control,
            request_headers,
            http2: response.http2,
            address_space: response.address_space,
            stored_at: self.clock.monotonic(),
            stored_wall: self.clock.now(),
        };
        Some((request.key(&target)?, head))
    }

    fn insert(&self, key: CacheKey, head: StoredHead, body: Bytes) {
        if self.is_disabled() {
            return;
        }
        let entry = Arc::new(StoredResponse {
            head,
            body,
            last_used: AtomicU64::new(self.uses.fetch_add(1, Ordering::Relaxed)),
        });
        self.entries.lock().insert(key, entry);
    }

    // https://www.rfc-editor.org/rfc/rfc9111#section-4.4
    fn invalidate(&self, request: &CacheRequest<'_>, response: &WireResponse) {
        let Some(partition) = &request.partition else {
            return;
        };
        if !(200..400).contains(&response.status) {
            return;
        }
        let mut entries = self.entries.lock();
        entries.remove_url(request.url, partition);
        for name in ["location", "content-location"] {
            if let Some(target) = response_url(&response.headers, name, request.url) {
                entries.remove_url(&target, partition);
            }
        }
    }

    // https://www.rfc-editor.org/rfc/rfc9111#section-4.1
    fn select(&self, request: &CacheRequest<'_>) -> Option<Arc<StoredResponse>> {
        if *request.method != Method::GET {
            return None;
        }
        let key = request.key(request.url)?;
        let entries = self.entries.lock();
        let matches = |entry: &&Arc<StoredResponse>| {
            vary_matches(&entry.head, request.headers)
                && request.required_space.permits(entry.head.address_space)
        };
        if let Some(variants) = entries.variants.get(&key)
            && let Some(entry) = newest(variants.iter().filter(matches))
        {
            return Some(Arc::clone(entry));
        }
        // https://wicg.github.io/nav-speculation/no-vary-search.html
        entries
            .variants
            .iter()
            .filter(|(stored, _)| {
                stored.partition == key.partition
                    && stored.credentialed == key.credentialed
                    && same_path(&stored.url, &key.url)
            })
            .find_map(|(stored, variants)| {
                newest(variants.iter().filter(|entry| {
                    no_vary_matches(&stored.url, &key.url, &entry.head.headers) && matches(entry)
                }))
            })
            .cloned()
    }
}

// https://www.rfc-editor.org/rfc/rfc9111#section-5.2.1.7
fn gateway_timeout() -> WireResponse {
    WireResponse {
        status: 504,
        headers: HeaderMap::new(),
        body: buffered_body(Bytes::new()),
        http2: false,
        address_space: AddressSpace::Public,
    }
}

// https://www.rfc-editor.org/rfc/rfc9111#section-5.2.1
#[derive(Default)]
struct RequestDirectives {
    only_if_cached: bool,
    no_store: bool,
    no_cache: bool,
    max_age: Option<u64>,
    min_fresh: Option<u64>,
    max_stale: MaxStale,
}

#[derive(Default)]
enum MaxStale {
    #[default]
    Unset,
    Unbounded,
    Limit(u64),
}

impl RequestDirectives {
    fn parse(headers: &HeaderMap) -> Self {
        let control = CacheControl::parse(headers);
        let max_stale = if control.has("max-stale") {
            match control.delta_seconds("max-stale") {
                DeltaSeconds::Seconds(limit) => MaxStale::Limit(limit),
                // https://www.rfc-editor.org/rfc/rfc9111#section-5.2.1.2
                DeltaSeconds::Absent | DeltaSeconds::Invalid => MaxStale::Unbounded,
            }
        } else {
            MaxStale::Unset
        };
        Self {
            only_if_cached: control.has("only-if-cached"),
            no_store: control.has("no-store"),
            no_cache: control.has("no-cache"),
            max_age: control.seconds("max-age"),
            min_fresh: control.seconds("min-fresh"),
            max_stale,
        }
    }
}

fn field(headers: &HeaderMap, name: &str) -> Option<String> {
    let values: Vec<String> = headers.get_all(name).map(isomorphic_decode).collect();
    combined_header(values.iter().map(String::as_str))
}

fn header_time(headers: &HeaderMap, name: &str) -> Option<SystemTime> {
    httpdate::parse_http_date(&field(headers, name)?).ok()
}

// https://www.rfc-editor.org/rfc/rfc9111#section-4.2
fn usable(entry: &StoredHead, request: &RequestDirectives, clock: &Clock) -> bool {
    if request.no_cache {
        return false;
    }
    let age = current_age(entry, clock);
    if request.max_age.is_some_and(|max_age| age >= max_age) {
        return false;
    }
    let Some(lifetime) = freshness_lifetime(entry) else {
        return stale_usable(entry, request, age, 0);
    };
    if request
        .min_fresh
        .is_some_and(|min_fresh| lifetime.saturating_sub(age) < min_fresh)
    {
        return false;
    }
    if age < lifetime {
        return true;
    }
    stale_usable(entry, request, age, lifetime)
}

fn stale_usable(entry: &StoredHead, request: &RequestDirectives, age: u64, lifetime: u64) -> bool {
    if entry.control.has("no-cache") || entry.control.has("must-revalidate") {
        return false;
    }
    match request.max_stale {
        MaxStale::Unbounded => true,
        MaxStale::Limit(limit) => age.saturating_sub(lifetime) <= limit,
        MaxStale::Unset => false,
    }
}

// https://www.rfc-editor.org/rfc/rfc9111#section-4.2.3
fn current_age(entry: &StoredHead, clock: &Clock) -> u64 {
    let resident = clock
        .monotonic()
        .saturating_duration_since(entry.stored_at)
        .as_secs();
    let date = header_time(&entry.headers, "date").unwrap_or(entry.stored_wall);
    let apparent = entry
        .stored_wall
        .duration_since(date)
        .map_or(0, |duration| duration.as_secs());
    let age_value = field(&entry.headers, "age")
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(0);
    apparent.max(age_value).saturating_add(resident)
}

// https://www.rfc-editor.org/rfc/rfc9111#section-4.2.1
fn freshness_lifetime(entry: &StoredHead) -> Option<u64> {
    let headers = &entry.headers;
    // https://www.rfc-editor.org/rfc/rfc9111#section-5.2.2.4
    if entry.control.has("no-cache") || pragma_no_cache(entry) {
        return Some(0);
    }
    match entry.control.delta_seconds("max-age") {
        DeltaSeconds::Seconds(seconds) => return Some(seconds),
        // https://www.rfc-editor.org/rfc/rfc9111#section-4.2.1
        DeltaSeconds::Invalid => return Some(0),
        DeltaSeconds::Absent => {}
    }
    if headers.get("expires").is_some() {
        // https://www.rfc-editor.org/rfc/rfc9111#section-5.3
        let Some(expires) = header_time(headers, "expires") else {
            return Some(0);
        };
        let date = header_time(headers, "date").unwrap_or(entry.stored_wall);
        return expires
            .duration_since(date)
            .ok()
            .map(|duration| duration.as_secs());
    }
    heuristic_lifetime(entry)
}

// https://www.rfc-editor.org/rfc/rfc9111#section-5.4
fn pragma_no_cache(entry: &StoredHead) -> bool {
    if entry.control.has("immutable") {
        return false;
    }
    get_decode_split(&entry.headers, "pragma").is_some_and(|values| {
        values
            .iter()
            .any(|value| value.eq_ignore_ascii_case("no-cache"))
    })
}

// https://www.rfc-editor.org/rfc/rfc9111#section-4.2.2
fn heuristic_lifetime(entry: &StoredHead) -> Option<u64> {
    let headers = &entry.headers;
    if !entry.control.has("public") && !heuristically_cacheable(entry.status) {
        return None;
    }
    let modified = header_time(headers, "last-modified")?;
    let date = header_time(headers, "date").unwrap_or(entry.stored_wall);
    let interval = date.duration_since(modified).ok()?;
    Some(interval.as_secs() / 10)
}

// https://www.rfc-editor.org/rfc/rfc9110#section-15.1
fn heuristically_cacheable(status: u16) -> bool {
    matches!(
        status,
        200 | 203 | 204 | 300 | 301 | 308 | 404 | 405 | 410 | 414 | 501
    )
}

// https://www.rfc-editor.org/rfc/rfc9111#section-3
fn storable_response(status: u16, headers: &HeaderMap, control: &CacheControl) -> bool {
    (200..600).contains(&status)
        && status != 304
        && !control.has("no-store")
        && !vary_fields(headers).iter().any(|field| field == "*")
        && (control.has("max-age")
            || headers.get("expires").is_some()
            || control.has("public")
            || heuristically_cacheable(status))
}

// https://www.rfc-editor.org/rfc/rfc9111#section-4.1
fn vary_fields(headers: &HeaderMap) -> Vec<String> {
    let mut fields = get_decode_split(headers, "vary").unwrap_or_default();
    fields.retain(|field| !field.is_empty());
    fields
}

// https://www.rfc-editor.org/rfc/rfc9111#section-4.1
fn vary_matches(entry: &StoredHead, headers: &HeaderMap) -> bool {
    vary_fields(&entry.headers)
        .iter()
        .all(|name| name != "*" && field(&entry.request_headers, name) == field(headers, name))
}

fn same_representation(a: &StoredHead, b: &StoredHead) -> bool {
    let mut fields = vary_fields(&a.headers);
    if fields.is_empty() {
        fields = vary_fields(&b.headers);
    }
    fields
        .iter()
        .all(|name| field(&a.request_headers, name) == field(&b.request_headers, name))
}

// https://www.rfc-editor.org/rfc/rfc9111#section-4
fn newest<'a>(
    variants: impl Iterator<Item = &'a Arc<StoredResponse>>,
) -> Option<&'a Arc<StoredResponse>> {
    variants.max_by_key(|entry| {
        (
            header_time(&entry.head.headers, "date"),
            entry.head.stored_at,
        )
    })
}

// https://www.rfc-editor.org/rfc/rfc9111#section-3.2
fn merged_headers(stored: &HeaderMap, update: &HeaderMap) -> HeaderMap {
    let mut merged = stored.clone();
    // https://www.rfc-editor.org/rfc/rfc9111#section-4.2.3
    merged.remove("age");
    merged.merge_from(update, &MERGE_PROTECTED);
    merged
}

// https://www.rfc-editor.org/rfc/rfc9111#section-3.2
const MERGE_PROTECTED: [&str; 4] = [
    "content-length",
    "content-encoding",
    "content-range",
    "transfer-encoding",
];

fn is_weak(tag: &str) -> bool {
    tag.trim_start().starts_with("W/")
}

// https://www.rfc-editor.org/rfc/rfc9110#section-8.8.3
fn opaque_tag(tag: &str) -> &str {
    let tag = tag.trim();
    tag.strip_prefix("W/").unwrap_or(tag)
}

// https://www.rfc-editor.org/rfc/rfc9110#section-8.8.3.2
fn strong_match(a: &str, b: &str) -> bool {
    !is_weak(a) && !is_weak(b) && a.trim() == b.trim()
}

// https://www.rfc-editor.org/rfc/rfc9110#section-14.2
fn answer(entry: &StoredResponse, sent: &HeaderMap) -> Option<Answer> {
    let stored = complete_partial(entry);
    let Some(range) = field(sent, "range") else {
        return (stored.status != 206).then_some(stored);
    };
    // https://www.rfc-editor.org/rfc/rfc9110#section-13.1.5
    if let Some(condition) = field(sent, "if-range")
        && !is_weak(&condition)
    {
        let matches = field(&stored.headers, "etag")
            .is_some_and(|etag| strong_match(&etag, &condition))
            || field(&stored.headers, "last-modified")
                .is_some_and(|modified| modified.trim() == condition.trim());
        if !matches {
            return (stored.status != 206).then_some(stored);
        }
    }
    // https://www.rfc-editor.org/rfc/rfc9111#section-3.3
    if stored.status == 206
        && field(&entry.head.request_headers, "range").as_deref() == Some(range.trim())
    {
        return Some(stored);
    }
    if entry.head.is_encoded() {
        return None;
    }
    ranged(stored, &range)
}

// https://www.rfc-editor.org/rfc/rfc9111#section-3.3
fn complete_partial(entry: &StoredResponse) -> Answer {
    let mut whole = Answer::whole(entry);
    if whole.status == 206
        && let Some((0, total)) = content_range(&whole.headers)
        && entry.length() == Some(total)
    {
        whole.status = 200;
        whole.headers.remove("content-range");
    }
    whole
}

// https://www.rfc-editor.org/rfc/rfc9110#section-14.2
fn ranged(stored: Answer, value: &str) -> Option<Answer> {
    let length = u64::try_from(stored.body.len()).ok()?;
    let (stored_start, total) = match stored.status {
        200 => (0, length),
        206 => content_range(&stored.headers)?,
        _ => return None,
    };
    let stored_end = stored_start.checked_add(length)?;
    let (start, end) = parse_range(value, stored_end)?;
    if start < stored_start {
        return None;
    }
    let from = usize::try_from(start - stored_start).ok()?;
    let to = usize::try_from(end - stored_start).ok()?;
    let body = stored.body.slice(from..=to);
    let mut headers = stored.headers;
    headers.set(
        header::CONTENT_RANGE,
        HeaderValue::from_str(&format!("bytes {start}-{end}/{total}")).ok()?,
    );
    headers.set(header::CONTENT_LENGTH, HeaderValue::from(body.len()));
    Some(Answer {
        status: 206,
        headers,
        body,
    })
}

fn content_range(headers: &HeaderMap) -> Option<(u64, u64)> {
    let value = field(headers, "content-range")?;
    let (unit, rest) = value.split_once(' ')?;
    if !unit.eq_ignore_ascii_case("bytes") {
        return None;
    }
    let (range, total) = rest.split_once('/')?;
    let (start, _) = range.split_once('-')?;
    Some((start.trim().parse().ok()?, total.trim().parse().ok()?))
}

fn parse_range(value: &str, total: u64) -> Option<(u64, u64)> {
    let spec = value.trim().strip_prefix("bytes=")?.trim();
    if spec.contains(',') {
        return None;
    }
    let (start, end) = spec.split_once('-')?;
    let (start, end) = (start.trim(), end.trim());
    if start.is_empty() {
        let suffix: u64 = end.parse().ok()?;
        if suffix == 0 || total == 0 {
            return None;
        }
        return Some((total.saturating_sub(suffix), total - 1));
    }
    let start: u64 = start.parse().ok()?;
    if start >= total {
        return None;
    }
    let end: u64 = if end.is_empty() {
        total - 1
    } else {
        end.parse::<u64>().ok()?.min(total - 1)
    };
    (start <= end).then_some((start, end))
}

fn same_path(stored: &Url, requested: &Url) -> bool {
    stored.scheme() == requested.scheme()
        && stored.username() == requested.username()
        && stored.password() == requested.password()
        && stored.host_str() == requested.host_str()
        && stored.port_or_known_default() == requested.port_or_known_default()
        && stored.path() == requested.path()
}

// https://wicg.github.io/nav-speculation/no-vary-search.html
fn no_vary_matches(stored: &Url, requested: &Url, headers: &HeaderMap) -> bool {
    field(headers, "no-vary-search")
        .and_then(|header| NoVarySearch::parse(&header))
        .is_some_and(|rule| rule.query_matches(stored.query(), requested.query()))
}

enum VaryingParams {
    All,
    Except(Vec<String>),
    Only(Vec<String>),
}

struct NoVarySearch {
    params: VaryingParams,
    key_order: bool,
}

impl NoVarySearch {
    fn parse(value: &str) -> Option<Self> {
        let mut params: Option<Option<Vec<String>>> = None;
        let mut except = Vec::new();
        let mut key_order = false;
        for member in split_header_value(value) {
            let (name, argument) = member
                .split_once('=')
                .map_or((member.as_str(), None), |(name, argument)| {
                    (name, Some(argument.trim()))
                });
            match name.trim().to_ascii_lowercase().as_str() {
                "params" => {
                    params = Some(match argument {
                        None | Some("?1") => None,
                        Some(argument) => Some(parse_param_list(argument)?),
                    });
                }
                "except" => except = parse_param_list(argument?)?,
                "key-order" => match argument {
                    None | Some("?1") => key_order = true,
                    Some("?0") => key_order = false,
                    Some(_) => return None,
                },
                // https://www.ietf.org/archive/id/draft-ietf-httpbis-no-vary-search-03.html#section-3
                _ => {}
            }
        }
        let params = match (params, except) {
            (None, except) if except.is_empty() => VaryingParams::All,
            (Some(None), except) => VaryingParams::Except(except),
            (Some(Some(list)), except) if except.is_empty() => VaryingParams::Only(list),
            (None | Some(Some(_)), _) => return None,
        };
        Some(Self { params, key_order })
    }

    fn query_matches(&self, stored: Option<&str>, requested: Option<&str>) -> bool {
        // https://www.ietf.org/archive/id/draft-ietf-httpbis-no-vary-search-03.html#section-6
        if self.is_default() {
            return stored == requested;
        }
        let mut stored = self.kept_params(stored);
        let mut requested = self.kept_params(requested);
        if self.key_order {
            stored.sort();
            requested.sort();
        }
        stored == requested
    }

    fn is_default(&self) -> bool {
        matches!(self.params, VaryingParams::All) && !self.key_order
    }

    fn kept_params(&self, query: Option<&str>) -> Vec<(String, String)> {
        url::form_urlencoded::parse(query.unwrap_or_default().as_bytes())
            .filter(|(name, _)| match &self.params {
                VaryingParams::All => true,
                VaryingParams::Except(kept) => kept.iter().any(|candidate| candidate == name),
                VaryingParams::Only(ignored) => !ignored.iter().any(|candidate| candidate == name),
            })
            .map(|(name, value)| (name.into_owned(), value.into_owned()))
            .collect()
    }
}

// https://www.ietf.org/archive/id/draft-ietf-httpbis-no-vary-search-03.html#section-5.3
fn parse_param_list(value: &str) -> Option<Vec<String>> {
    let inner = value.strip_prefix('(')?.strip_suffix(')')?;
    let mut names = Vec::new();
    let mut rest = inner.trim_matches([' ', '\t']);
    while !rest.is_empty() {
        let quoted = rest.strip_prefix('"')?;
        let end = quoted.find('"')?;
        names.push(parse_key(&quoted[..end]));
        rest = quoted[end + 1..].trim_matches([' ', '\t']);
    }
    Some(names)
}

// https://www.ietf.org/archive/id/draft-ietf-httpbis-no-vary-search-03.html#section-5.3
fn parse_key(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'+' => {
                decoded.push(b' ');
                index += 1;
            }
            b'%' if index + 2 < bytes.len() => {
                let hex = |byte: u8| u8::try_from(char::from(byte).to_digit(16)?).ok();
                if let (Some(high), Some(low)) = (hex(bytes[index + 1]), hex(bytes[index + 2])) {
                    decoded.push(high * 16 + low);
                    index += 3;
                } else {
                    decoded.push(b'%');
                    index += 1;
                }
            }
            byte => {
                decoded.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

// https://www.rfc-editor.org/rfc/rfc9111#section-4.4
fn response_url(headers: &HeaderMap, name: &str, base: &Url) -> Option<Url> {
    let mut target = base.join(field(headers, name)?.trim()).ok()?;
    target.set_fragment(None);
    (target.origin() == base.origin()).then_some(target)
}
