// https://fetch.spec.whatwg.org/#concept-main-fetch

use rt::SyncMutex;
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::Arc;
use std::time::Instant;

use net::{Agent, DialFailure, DialKind, DialOutcome, DialRequest, Request, ResponseBody};
use url::Url;

use crate::body::{BodyEvent, BodyMode, BodyReader};
use crate::{DialHead, Initiator, dial_failure, outbound_request, watch_redirects};

// https://fetch.spec.whatwg.org/#http-network-or-cache-fetch
#[derive(Default)]
pub struct DialOptions {
    pub overrides: net::RequestOverrides,
    pub credentials: Option<net::BasicCredentials>,
    // https://fetch.spec.whatwg.org/#concept-body-source — the stream behind the request's upload.
    pub upload: Option<net::RequestStream>,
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
    pub response: Box<net::Response>,
    pub permit: P,
}

pub trait BodyStream<P>: Send + Sync {
    fn start(&self, input: StreamInput<'_, P>) -> DialOutcome;
}

pub enum DialDelivery<'a, P> {
    Buffered,
    Streamed(&'a dyn BodyStream<P>),
}

pub struct Dialed {
    pub outcome: DialOutcome,
    // https://w3c.github.io/webdriver-bidi/#type-network-ResponseData
    pub from_cache: bool,
}

#[derive(Clone)]
pub struct Dialer {
    agent: Agent,
    // https://w3c.github.io/webappsec-referrer-policy/#integration-with-css
    sheets: Arc<SyncMutex<HashMap<url::Origin, HashSet<Url>>>>,
    owner: Option<u64>,
}

impl Dialer {
    #[must_use]
    pub fn new(agent: Agent) -> Self {
        Self {
            agent,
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

    pub async fn dial<A>(
        &self,
        request: &DialRequest,
        initiator: Initiator<'_>,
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
            .dial_unfiltered(request, initiator, options, admission, delivery)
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
        if let Some(upload) = options.upload {
            outbound.body = Some(net::RequestBody::Stream(upload));
        }
        watch_redirects(request, initiator.origin, &mut outbound);
        let permit = admission
            .acquire(Instant::now() + crate::budget(request))
            .await?;
        let response = match self.agent.send(outbound).await {
            Ok(response) => response,
            Err(net::NetError::RedirectBlocked { url }) => {
                return Ok(Dialed {
                    outcome: DialOutcome::blocked_by_csp(url),
                    from_cache: false,
                });
            }
            Err(error) => return Err(dial_failure(&error)),
        };
        // https://fetch.spec.whatwg.org/#concept-main-fetch
        if request
            .integrity
            .as_deref()
            .is_some_and(|metadata| !metadata.is_empty())
            && response.response_type().is_opaque()
        {
            return Err(DialFailure::Connect);
        }
        let from_cache = response.from_cache();
        let outcome = match delivery {
            DialDelivery::Buffered => buffer_response(request, response, permit).await?,
            DialDelivery::Streamed(stream) => stream.start(StreamInput {
                request,
                response: Box::new(response),
                permit,
            }),
        };
        self.remember_sheet(
            request,
            initiator.origin,
            outcome.status,
            &outcome.final_url,
        );
        Ok(Dialed {
            outcome,
            from_cache,
        })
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

async fn buffer_response<P>(
    request: &DialRequest,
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
    Ok(head.into_outcome(body))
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
