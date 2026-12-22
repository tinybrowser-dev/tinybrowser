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
        let mut sent = sent_headers(&outbound)?;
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
