// https://fetch.spec.whatwg.org/#concept-main-fetch

use rt::SyncMutex;
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::Arc;
use std::time::Instant;

use net::{Agent, DialFailure, DialKind, DialOutcome, DialRequest, Request, ResponseBody};
use url::Url;

use crate::body::{BodyEvent, BodyMode, BodyReader};
use crate::cache::{CacheDecision, HttpCache, Validators};
use crate::{DialHead, Initiator, dial_failure, outbound_request, sent_headers, watch_redirects};

// https://fetch.spec.whatwg.org/#http-network-or-cache-fetch
#[derive(Default)]
pub struct DialOptions {
    pub overrides: net::RequestOverrides,
    pub credentials: Option<net::BasicCredentials>,
    // https://developer.chrome.com/docs/extensions/develop/concepts/network-requests — an extension whose manifest grants the host reaches it without a CORS check
    pub cors_exempt: bool,
}

pub trait Admission: Send + Sync {
    type Permit: Send;

    fn acquire(
        &self,
        deadline: Instant,
    ) -> impl Future<Output = Result<Self::Permit, DialFailure>> + Send;
}

pub struct Unlimited;

impl Admission for Unlimited {
    type Permit = ();

    fn acquire(&self, _deadline: Instant) -> impl Future<Output = Result<(), DialFailure>> + Send {
        std::future::ready(Ok(()))
    }
}

pub struct StreamInput<'a, P> {
    pub request: &'a DialRequest,
    pub sent: &'a [(String, String)],
    pub initiator: &'a url::Origin,
    pub partition: u64,
    pub response: Box<net::Response>,
    pub permit: P,
    pub cache: &'a Arc<HttpCache>,
}

pub trait BodyStream<P>: Send + Sync {
    fn start(&self, input: StreamInput<'_, P>) -> DialOutcome;
}

pub enum DialDelivery<'a, P> {
    Buffered,
    Streamed(&'a dyn BodyStream<P>),
}

enum HeadResult<P> {
    Done(Box<DialOutcome>),
    // https://w3c.github.io/webdriver-bidi/#type-network-ResponseData
    Stored(Box<DialOutcome>),
    Response {
        response: Box<net::Response>,
        permit: P,
    },
}

pub struct Dialed {
    pub outcome: DialOutcome,
    // https://w3c.github.io/webdriver-bidi/#type-network-ResponseData
    pub from_cache: bool,
}

#[derive(Clone)]
pub struct Dialer {
    agent: Agent,
    cache: Arc<HttpCache>,
    // https://w3c.github.io/webappsec-referrer-policy/#integration-with-css
    sheets: Arc<SyncMutex<HashMap<url::Origin, HashSet<Url>>>>,
    owner: Option<u64>,
}

impl Dialer {
    #[must_use]
    pub fn new(agent: Agent, cache: Arc<HttpCache>) -> Self {
        Self {
            agent,
            cache,
            sheets: Arc::new(SyncMutex::new(HashMap::new())),
            owner: None,
        }
    }

    #[must_use]
    pub fn with_owner(mut self, owner: u64) -> Self {
        self.owner = Some(owner);
        self
    }

    #[must_use]
    pub fn agent(&self) -> &Agent {
        &self.agent
    }

    #[must_use]
    pub fn cache(&self) -> &Arc<HttpCache> {
        &self.cache
    }

    pub async fn dial<A>(
        &self,
        request: &DialRequest,
        initiator: Initiator<'_>,
        partition: u64,
        options: DialOptions,
        admission: &A,
        delivery: DialDelivery<'_, A::Permit>,
    ) -> Result<Dialed, DialFailure>
    where
        A: Admission,
    {
        let Dialed {
            outcome,
            from_cache,
        } = self
            .dial_unfiltered(request, initiator, partition, options, admission, delivery)
            .await?;
        Ok(Dialed {
            outcome: orb_filter(request, outcome),
            from_cache,
        })
    }

    async fn dial_unfiltered<A>(
        &self,
        request: &DialRequest,
        initiator: Initiator<'_>,
        partition: u64,
        options: DialOptions,
        admission: &A,
        delivery: DialDelivery<'_, A::Permit>,
    ) -> Result<Dialed, DialFailure>
    where
        A: Admission,
    {
        // https://fetch.spec.whatwg.org/#concept-request — the deadline is read against the injected clock, so build it from that clock.
        let deadline = self.agent.clock().monotonic() + crate::budget(request);
        let mut outbound = self.build_outbound(request, initiator, deadline)?;
        outbound.credentials = options.credentials;
        outbound.overrides = options.overrides;
        outbound.owner = self.owner;
        outbound.cors_exempt = options.cors_exempt;
        // https://www.rfc-editor.org/rfc/rfc9111#section-4.1
        let mut sent = sent_headers(&outbound);
        if let Some(cookie) = self.agent.outbound_cookie_header(&outbound) {
            sent.push(("cookie".to_owned(), cookie));
        }
        let mut from_cache = false;
        let result = match self
            .fetch_head(request, &sent, initiator, partition, outbound, admission)
            .await?
        {
            HeadResult::Stored(outcome) => {
                from_cache = true;
                self.cache
                    .remember(request, &sent, initiator.origin, partition, &outcome);
                Ok(*outcome)
            }
            HeadResult::Done(outcome) => {
                self.cache
                    .remember(request, &sent, initiator.origin, partition, &outcome);
                Ok(*outcome)
            }
            HeadResult::Response { response, permit } => match delivery {
                DialDelivery::Buffered => {
                    self.buffer_response(
                        request,
                        &sent,
                        initiator.origin,
                        partition,
                        *response,
                        permit,
                    )
                    .await
                }
                DialDelivery::Streamed(stream) => Ok(stream.start(StreamInput {
                    request,
                    sent: &sent,
                    initiator: initiator.origin,
                    partition,
                    response,
                    permit,
                    cache: &self.cache,
                })),
            },
        };
        if let Ok(outcome) = &result {
            self.remember_sheet(
                request,
                initiator.origin,
                outcome.status,
                &outcome.final_url,
            );
        }
        result.map(|outcome| Dialed {
            outcome,
            from_cache,
        })
    }

    async fn fetch_head<A: Admission>(
        &self,
        request: &DialRequest,
        sent: &[(String, String)],
        initiator: Initiator<'_>,
        partition: u64,
        outbound: Request,
        admission: &A,
    ) -> Result<HeadResult<A::Permit>, DialFailure> {
        // https://www.rfc-editor.org/rfc/rfc9111#section-4.1
        let (stored, validators) =
            match self
                .cache
                .read(request, sent, initiator.origin, partition)?
            {
                CacheDecision::Hit(hit) => return Ok(HeadResult::Stored(Box::new(hit))),
                CacheDecision::Miss {
                    stored, validators, ..
                } => (stored, validators),
            };
        self.send_head(
            request,
            initiator,
            stored.as_ref(),
            &validators,
            outbound,
            admission,
        )
        .await
    }

    async fn send_head<A: Admission>(
        &self,
        request: &DialRequest,
        initiator: Initiator<'_>,
        stored: Option<&DialOutcome>,
        validators: &Validators,
        mut outbound: Request,
        admission: &A,
    ) -> Result<HeadResult<A::Permit>, DialFailure> {
        let deadline = Instant::now() + crate::budget(request);
        let permit = admission.acquire(deadline).await?;
        validators.apply(&mut outbound)?;
        watch_redirects(request, initiator.origin, &mut outbound);
        let response = match self.agent.send(outbound).await {
            Ok(response) => response,
            Err(net::NetError::RedirectBlocked { url }) => {
                return Ok(HeadResult::Done(Box::new(DialOutcome::blocked_by_csp(url))));
            }
            Err(error) => return Err(dial_failure(&error)),
        };
        // https://fetch.spec.whatwg.org/#concept-main-fetch
        if request.integrity.is_some() && response.response_type().is_opaque() {
            return Err(DialFailure::Connect);
        }
        if response.status() == 304
            && let Some(stored) = stored
        {
            // https://www.rfc-editor.org/rfc/rfc9111#section-4.3.4
            let merged = HttpCache::merge_not_modified(stored, &response, validators)
                .ok_or(DialFailure::Connect)?;
            return Ok(HeadResult::Done(Box::new(merged)));
        }
        Ok(HeadResult::Response {
            response: Box::new(response),
            permit,
        })
    }

    async fn buffer_response<P>(
        &self,
        request: &DialRequest,
        sent: &[(String, String)],
        initiator: &url::Origin,
        partition: u64,
        response: net::Response,
        permit: P,
    ) -> Result<DialOutcome, DialFailure> {
        let _permit = permit;
        let head = DialHead::for_policy(request.policy, &response);
        let body = if head.null_body() {
            ResponseBody::Bytes(Vec::new())
        } else {
            read_body(response, request.integrity.clone()).await?
        };
        let outcome = head.into_outcome(body);
        self.cache
            .remember(request, sent, initiator, partition, &outcome);
        Ok(outcome)
    }

    // https://w3c.github.io/webappsec-referrer-policy/#integration-with-css
    fn remember_sheet(
        &self,
        request: &DialRequest,
        initiator: &url::Origin,
        status: u16,
        final_url: &Url,
    ) {
        if request.policy.kind() != DialKind::Stylesheet || !(200..300).contains(&status) {
            return;
        }
        // https://w3c.github.io/webappsec-referrer-policy/#strip-url
        if !initiator.is_tuple() {
            return;
        }
        let mut sheets = self.sheets.lock();
        let loaded = sheets.entry(initiator.clone()).or_default();
        for url in [&request.url, final_url] {
            // https://w3c.github.io/webappsec-referrer-policy/#strip-url
            let mut url = url.clone();
            url.set_fragment(None);
            loaded.insert(url);
        }
    }

    fn build_outbound(
        &self,
        request: &DialRequest,
        initiator: Initiator<'_>,
        deadline: Instant,
    ) -> Result<Request, DialFailure> {
        let sheets = self.sheets.lock();
        outbound_request(request, initiator, deadline, &sheets)
    }
}

// https://fetch.spec.whatwg.org/#body-fully-read
pub async fn read_body(
    response: net::Response,
    integrity: Option<String>,
) -> Result<ResponseBody, DialFailure> {
    let mut reader = BodyReader::new(response, BodyMode::Buffer { integrity }).await;
    loop {
        match reader.next().await {
            BodyEvent::Chunk(_) => {}
            BodyEvent::Done(body) => return Ok(ResponseBody::Bytes(body)),
            BodyEvent::DecodeError => return Ok(ResponseBody::Undecodable),
            BodyEvent::Failed(failure) => return Err(failure),
        }
    }
}

// https://github.com/annevk/orb
#[must_use]
pub fn orb_filter(request: &DialRequest, outcome: DialOutcome) -> DialOutcome {
    if request.policy.exposes_response() || !outcome.response_type.is_opaque() {
        return outcome;
    }
    let nosniff = outcome.headers.iter().any(|(name, value)| {
        name.eq_ignore_ascii_case("x-content-type-options")
            && value
                .split(',')
                .any(|option| option.trim().eq_ignore_ascii_case("nosniff"))
    });
    let body = match &outcome.body {
        ResponseBody::Bytes(bytes) => Some(bytes.as_slice()),
        ResponseBody::Undecodable | ResponseBody::Streamed(_) => None,
    };
    let supplied = outcome
        .content_type
        .as_deref()
        .and_then(net::mime::extract_mime_type);
    let essence = supplied.as_ref().map(net::mime::MimeType::essence);
    if net::orb::blocks(essence, nosniff, body) {
        return DialOutcome {
            content_type: None,
            headers: Vec::new(),
            body: ResponseBody::Bytes(Vec::new()),
            ..outcome
        };
    }
    let headers = outcome
        .headers
        .iter()
        .filter(|(name, _)| {
            name.eq_ignore_ascii_case("content-type")
                || name.eq_ignore_ascii_case("x-content-type-options")
        })
        .cloned()
        .collect();
    DialOutcome { headers, ..outcome }
}

#[cfg(test)]
mod tests {
    use std::pin::Pin;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use bytes::Bytes;
    use net::{
        AgentOptions, CorsMode, CorsRequest, DialRequest, HeaderMap, HopBudget, NetError,
        ReferrerRequest, RequestPolicy, Transport, WireRequest, WireResponse, buffered_body,
    };

    use super::*;

    struct RecordingTransport {
        calls: AtomicUsize,
        last_extra: SyncMutex<Option<String>>,
        last_referer: SyncMutex<Option<String>>,
    }

    impl RecordingTransport {
        fn new() -> Self {
            Self {
                calls: AtomicUsize::new(0),
                last_extra: SyncMutex::new(None),
                last_referer: SyncMutex::new(None),
            }
        }
    }

    impl Transport for RecordingTransport {
        fn exchange(
            &self,
            request: WireRequest,
            _budget: HopBudget,
        ) -> Pin<Box<dyn Future<Output = Result<WireResponse, NetError>> + Send + '_>> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            *self.last_extra.lock() = request
                .headers
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case("x-tab"))
                .map(|(_, value)| net::isomorphic_decode(value));
            *self.last_referer.lock() = request
                .headers
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case("referer"))
                .map(|(_, value)| net::isomorphic_decode(value));
            Box::pin(async move {
                let mut headers = HeaderMap::new();
                headers.append("cache-control", "max-age=60").unwrap();
                headers.append("access-control-allow-origin", "*").unwrap();
                headers
                    .append("access-control-allow-headers", "x-tab")
                    .unwrap();
                headers.append("content-type", "text/css").unwrap();
                Ok(WireResponse {
                    status: 200,
                    headers,
                    body: buffered_body(Bytes::from_static(b"body{}")),
                    http2: false,
                    address_space: net::AddressSpace::Public,
                })
            })
        }

        fn websocket(
            &self,
            _request: net::WireWebSocketRequest,
            _budget: net::HopBudget,
        ) -> Pin<Box<dyn Future<Output = Result<net::WireWebSocket, NetError>> + Send + '_>>
        {
            Box::pin(async {
                Err(NetError::Transport(net::TransportError::Connect(
                    "the recording transport has no sockets".into(),
                )))
            })
        }
    }

    fn test_request(url: &str, policy: RequestPolicy, referrer: ReferrerRequest) -> DialRequest {
        let url = Url::parse(url).unwrap();
        let origin = Url::parse("https://page.test/").unwrap().origin();
        let mut request = DialRequest::new(policy, &url, &origin);
        request.referrer = referrer;
        request.referrer_policy = net::ReferrerPolicy::NoReferrerWhenDowngrade;
        request
    }

    struct RevalidatingTransport {
        calls: AtomicUsize,
        conditional: SyncMutex<Option<String>>,
    }

    impl Transport for RevalidatingTransport {
        fn exchange(
            &self,
            request: WireRequest,
            _budget: HopBudget,
        ) -> Pin<Box<dyn Future<Output = Result<WireResponse, NetError>> + Send + '_>> {
            let call = self.calls.fetch_add(1, Ordering::SeqCst);
            *self.conditional.lock() = request
                .headers
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case("if-none-match"))
                .map(|(_, value)| net::isomorphic_decode(value));
            Box::pin(async move {
                let mut headers = HeaderMap::new();
                headers.append("access-control-allow-origin", "*").unwrap();
                headers.append("etag", "\"e\"").unwrap();
                if call == 0 {
                    headers.append("cache-control", "max-age=0").unwrap();
                    headers.append("content-length", "6").unwrap();
                    Ok(WireResponse {
                        status: 200,
                        headers,
                        body: buffered_body(Bytes::from_static(b"body{}")),
                        http2: false,
                        address_space: net::AddressSpace::Public,
                    })
                } else {
                    headers.append("cache-control", "max-age=60").unwrap();
                    headers.append("content-length", "999").unwrap();
                    Ok(WireResponse {
                        status: 304,
                        headers,
                        body: buffered_body(Bytes::new()),
                        http2: false,
                        address_space: net::AddressSpace::Public,
                    })
                }
            })
        }

        fn websocket(
            &self,
            _request: net::WireWebSocketRequest,
            _budget: net::HopBudget,
        ) -> Pin<Box<dyn Future<Output = Result<net::WireWebSocket, NetError>> + Send + '_>>
        {
            Box::pin(async {
                Err(NetError::Transport(net::TransportError::Connect(
                    "the revalidating transport has no sockets".into(),
                )))
            })
        }
    }

    #[tokio::test]
    async fn a_304_revalidation_merges_the_stored_response() {
        let transport = Arc::new(RevalidatingTransport {
            calls: AtomicUsize::new(0),
            conditional: SyncMutex::new(None),
        });
        let options = AgentOptions::default();
        let cache = Arc::new(HttpCache::new(options.clock.clone()));
        let agent = Agent::with_transport(options, Arc::clone(&transport) as Arc<dyn Transport>);
        let dialer = Dialer::new(agent, cache);
        let origin = Url::parse("https://page.test/").unwrap().origin();
        let initiator = Initiator {
            origin: &origin,
            space: net::AddressSpace::Public,
        };
        let request = test_request(
            "https://page.test/data",
            RequestPolicy::Fetch(CorsRequest {
                mode: CorsMode::Cors,
                credentials: net::cors::CredentialsMode::Include,
                redirect: net::cors::RedirectMode::Follow,
            }),
            ReferrerRequest::Client {
                url: Url::parse("https://page.test/").unwrap(),
            },
        );
        let first = dialer
            .dial(
                &request,
                initiator,
                1,
                DialOptions::default(),
                &Unlimited,
                DialDelivery::Buffered,
            )
            .await
            .expect("first dial");
        assert!(!first.from_cache);
        let first = first.outcome;
        assert_eq!(first.status, 200);
        let revalidated = dialer
            .dial(
                &request,
                initiator,
                1,
                DialOptions::default(),
                &Unlimited,
                DialDelivery::Buffered,
            )
            .await
            .expect("revalidated dial");
        assert!(!revalidated.from_cache, "a 304 is validated, not local");
        let revalidated = revalidated.outcome;
        assert_eq!(transport.conditional.lock().as_deref(), Some("\"e\""));
        assert_eq!(revalidated.status, 200);
        assert!(
            matches!(&revalidated.body, ResponseBody::Bytes(bytes) if bytes == b"body{}"),
            "the stored body survives a 304"
        );
        assert_eq!(
            net::combined_header_in(&revalidated.headers, "cache-control").as_deref(),
            Some("max-age=60")
        );
        assert_eq!(
            net::combined_header_in(&revalidated.headers, "content-length").as_deref(),
            Some("6"),
            "a 304 cannot replace the stored content length"
        );
        let cached = dialer
            .dial(
                &request,
                initiator,
                1,
                DialOptions::default(),
                &Unlimited,
                DialDelivery::Buffered,
            )
            .await
            .expect("cached dial");
        assert!(cached.from_cache);
        let cached = cached.outcome;
        assert!(matches!(&cached.body, ResponseBody::Bytes(bytes) if bytes == b"body{}"));
        assert_eq!(
            transport.calls.load(Ordering::SeqCst),
            2,
            "the merged freshness answers the third dial"
        );
    }

    #[tokio::test]
    async fn dialer_caches_responses_and_forwards_overrides() {
        let transport = Arc::new(RecordingTransport::new());
        let options = AgentOptions::default();
        let cache = Arc::new(HttpCache::new(options.clock.clone()));
        let agent = Agent::with_transport(options, Arc::clone(&transport) as Arc<dyn Transport>);
        let dialer = Dialer::new(agent, cache);
        let origin = Url::parse("https://page.test/").unwrap().origin();
        let initiator = Initiator {
            origin: &origin,
            space: net::AddressSpace::Public,
        };
        let overrides = net::RequestOverrides {
            identity: None,
            extra_headers: net::RequestOverrides::parse_extra_headers(&[(
                "X-Tab".to_owned(),
                "99".to_owned(),
            )])
            .unwrap(),
        };

        let fetch_req = test_request(
            "https://page.test/data",
            RequestPolicy::Fetch(CorsRequest {
                mode: CorsMode::Cors,
                credentials: net::cors::CredentialsMode::Include,
                redirect: net::cors::RedirectMode::Follow,
            }),
            ReferrerRequest::Client {
                url: Url::parse("https://page.test/").unwrap(),
            },
        );
        let first = dialer
            .dial(
                &fetch_req,
                initiator,
                1,
                DialOptions {
                    overrides: overrides.clone(),
                    credentials: None,
                    cors_exempt: false,
                },
                &Unlimited,
                DialDelivery::Buffered,
            )
            .await
            .expect("first dial")
            .outcome;
        assert_eq!(first.status, 200);
        assert_eq!(transport.calls.load(Ordering::SeqCst), 1);
        assert_eq!(transport.last_extra.lock().as_deref(), Some("99"));

        let cached = dialer
            .dial(
                &fetch_req,
                initiator,
                1,
                DialOptions {
                    overrides,
                    credentials: None,
                    cors_exempt: false,
                },
                &Unlimited,
                DialDelivery::Buffered,
            )
            .await
            .expect("cached dial");
        assert!(cached.from_cache);
        assert_eq!(cached.outcome.status, 200);
        assert_eq!(transport.calls.load(Ordering::SeqCst), 1);
    }

    // https://fetch.spec.whatwg.org/#concept-request — the dial deadline must be computed in the injected clock domain rather than Instant::now().
    #[tokio::test]
    async fn a_dial_deadline_is_built_from_the_injected_clock() {
        struct AheadClock {
            wall: std::time::SystemTime,
            monotonic: std::time::Instant,
        }

        impl rt::ClockSource for AheadClock {
            fn wall(&self) -> std::time::SystemTime {
                self.wall
            }

            fn monotonic(&self) -> std::time::Instant {
                self.monotonic
            }

            fn is_manual(&self) -> bool {
                true
            }
        }

        let clock = rt::Clock::new(AheadClock {
            wall: std::time::SystemTime::now(),
            monotonic: std::time::Instant::now() + std::time::Duration::from_secs(3600),
        });
        let transport = Arc::new(RecordingTransport::new());
        let options = AgentOptions {
            clock: clock.clone(),
            ..AgentOptions::default()
        };
        let cache = Arc::new(HttpCache::new(clock));
        let agent = Agent::with_transport(options, Arc::clone(&transport) as Arc<dyn Transport>);
        let dialer = Dialer::new(agent, cache);
        let origin = Url::parse("https://page.test/").unwrap().origin();
        let initiator = Initiator {
            origin: &origin,
            space: net::AddressSpace::Public,
        };
        let fetch_req = test_request(
            "https://page.test/clock",
            RequestPolicy::Fetch(CorsRequest {
                mode: CorsMode::Cors,
                credentials: net::cors::CredentialsMode::Include,
                redirect: net::cors::RedirectMode::Follow,
            }),
            ReferrerRequest::Client {
                url: Url::parse("https://page.test/").unwrap(),
            },
        );
        let response = dialer
            .dial(
                &fetch_req,
                initiator,
                1,
                DialOptions::default(),
                &Unlimited,
                DialDelivery::Buffered,
            )
            .await
            .expect("dial with ahead injected clock must not expire immediately");
        assert_eq!(response.outcome.status, 200);
        assert_eq!(transport.calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn dialer_authorizes_a_sheet_referrer_for_fonts() {
        let transport = Arc::new(RecordingTransport::new());
        let options = AgentOptions::default();
        let cache = Arc::new(HttpCache::new(options.clock.clone()));
        let agent = Agent::with_transport(options, Arc::clone(&transport) as Arc<dyn Transport>);
        let dialer = Dialer::new(agent, cache);
        let origin = Url::parse("https://page.test/").unwrap().origin();
        let initiator = Initiator {
            origin: &origin,
            space: net::AddressSpace::Public,
        };

        let sheet_req = test_request(
            "https://cdn.test/style.css",
            RequestPolicy::Stylesheet {
                crossorigin: Some(net::cors::CrossOrigin::Anonymous),
            },
            ReferrerRequest::Client {
                url: Url::parse("https://page.test/").unwrap(),
            },
        );
        let _sheet = dialer
            .dial(
                &sheet_req,
                initiator,
                1,
                DialOptions::default(),
                &Unlimited,
                DialDelivery::Buffered,
            )
            .await
            .expect("sheet dial")
            .outcome;

        let font_req = test_request(
            "https://cdn.test/font.woff2",
            RequestPolicy::Font,
            ReferrerRequest::Url(Url::parse("https://cdn.test/style.css").unwrap()),
        );
        let _font = dialer
            .dial(
                &font_req,
                initiator,
                1,
                DialOptions::default(),
                &Unlimited,
                DialDelivery::Buffered,
            )
            .await
            .expect("font dial")
            .outcome;
        assert_eq!(
            transport.last_referer.lock().as_deref(),
            Some("https://cdn.test/style.css")
        );
    }

    // https://w3c.github.io/webappsec-fetch-metadata/#sec-fetch-user-header
    #[test]
    fn a_top_level_document_is_typed_once_and_keeps_its_lax_session() {
        let idp = Url::parse("https://idp.example/sso").unwrap();
        let rp = Url::parse("https://rp.example/callback").unwrap();
        let rp_origin = rp.origin();
        let agent = Agent::with_transport(
            AgentOptions::default(),
            Arc::new(RecordingTransport::new()) as Arc<dyn Transport>,
        );
        assert!(agent.store_cookie_http("session=1; SameSite=Lax; Secure", &idp));

        let mut navigation = DialRequest::new(RequestPolicy::FrameLoad, &idp, &rp_origin);
        navigation.frame = Some(net::FrameId::MAIN);
        navigation.destination = net::Destination::Document {
            user_activated: true,
        };
        navigation.partition_key = net::site(&idp).map(|site| site.to_string());
        let outbound = crate::outbound_request(
            &navigation,
            Initiator {
                origin: &rp_origin,
                space: net::AddressSpace::Public,
            },
            Instant::now(),
            &HashMap::new(),
        )
        .expect("navigation request");
        assert!(outbound.destination.is_top_level_navigation());
        assert!(
            outbound.headers.get("sec-fetch-user").is_some(),
            "a user-activated navigation carries Sec-Fetch-User"
        );
        assert_eq!(
            agent.outbound_cookie_header(&outbound).as_deref(),
            Some("session=1"),
            "the idp session cookie survives a cross-site top-level navigation"
        );

        let mut nested = DialRequest::new(RequestPolicy::FrameLoad, &idp, &rp_origin);
        nested.frame = Some(net::FrameId::new(2));
        nested.partition_key = net::site(&rp).map(|site| site.to_string());
        let outbound = crate::outbound_request(
            &nested,
            Initiator {
                origin: &rp_origin,
                space: net::AddressSpace::Public,
            },
            Instant::now(),
            &HashMap::new(),
        )
        .expect("iframe request");
        assert!(!outbound.destination.is_top_level_navigation());
        assert!(
            outbound.headers.get("sec-fetch-user").is_none(),
            "an iframe navigation is not a user-activated top-level document"
        );
        assert_eq!(
            agent.outbound_cookie_header(&outbound),
            None,
            "the same cookie stays out of a cross-site subframe"
        );
    }

    // https://wicg.github.io/user-preference-media-features-headers/#sec-ch-prefers-color-scheme
    #[test]
    fn a_page_started_document_navigation_sends_the_hint_to_a_trustworthy_url() {
        let page = Url::parse("http://page.test/").unwrap().origin();
        let hint = |url: &str, destination: net::Destination| {
            let url = Url::parse(url).unwrap();
            let mut navigation = DialRequest::new(RequestPolicy::FrameLoad, &url, &page);
            navigation.destination = destination;
            crate::outbound_request(
                &navigation,
                Initiator {
                    origin: &page,
                    space: net::AddressSpace::Public,
                },
                Instant::now(),
                &HashMap::new(),
            )
            .expect("navigation request")
            .headers
            .get("sec-ch-prefers-color-scheme")
            .map(<[u8]>::to_vec)
        };
        let document = net::Destination::Document {
            user_activated: false,
        };
        assert_eq!(
            hint("https://other.test/", document).as_deref(),
            Some(b"dark".as_slice())
        );
        assert_eq!(hint("http://other.test/", document), None);
        assert_eq!(hint("https://other.test/", net::Destination::Iframe), None);
    }

    // https://www.w3.org/TR/mixed-content/#should-block-fetch
    #[test]
    fn a_secure_initiator_blocks_insecure_fetch_and_upgrades_insecure_image() {
        let secure = Url::parse("https://example.test/page").unwrap();
        let secure_origin = secure.origin();
        let insecure = Url::parse("http://example.test/data").unwrap();
        let initiator = Initiator {
            origin: &secure_origin,
            space: net::AddressSpace::Public,
        };

        let fetch = DialRequest::new(
            RequestPolicy::Fetch(net::CorsRequest {
                mode: CorsMode::Cors,
                credentials: net::cors::CredentialsMode::Include,
                redirect: net::cors::RedirectMode::Follow,
            }),
            &insecure,
            &secure_origin,
        );
        assert!(
            crate::outbound_request(&fetch, initiator, Instant::now(), &HashMap::new()).is_err(),
            "an https initiator must not fetch http"
        );

        let image = DialRequest::new(
            RequestPolicy::Image { crossorigin: None },
            &insecure,
            &secure_origin,
        );
        let outbound = crate::outbound_request(&image, initiator, Instant::now(), &HashMap::new())
            .expect("an upgradeable image request");
        assert_eq!(outbound.url.scheme(), "https", "the image URL is upgraded");

        let insecure_initiator_page = Url::parse("http://example.test/page").unwrap();
        let insecure_origin = insecure_initiator_page.origin();
        let http_initiator = Initiator {
            origin: &insecure_origin,
            space: net::AddressSpace::Public,
        };
        assert!(
            crate::outbound_request(&fetch, http_initiator, Instant::now(), &HashMap::new())
                .is_ok(),
            "an http initiator may fetch http"
        );
    }
}
