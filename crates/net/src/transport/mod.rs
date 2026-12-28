// https://fetch.spec.whatwg.org/#concept-http-network-fetch

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use bytes::Bytes;
use http_body_util::BodyExt as _;
use http_body_util::Full;
use rt::Clock;
use url::Url;

use crate::error::{NetError, TimeoutKind};
use crate::protocol::{HeaderMap, Method};

#[cfg(feature = "native")]
mod ca_native;
#[cfg(feature = "native")]
pub use ca_native::{InvalidCa, TrustedCa};
#[cfg(not(feature = "native"))]
mod ca_stub;
#[cfg(not(feature = "native"))]
pub use ca_stub::{InvalidCa, TrustedCa};
#[cfg(feature = "native")]
pub(crate) mod native;
#[cfg(feature = "native")]
mod resolve;
#[cfg(feature = "native")]
pub(crate) mod sockets;
#[cfg(feature = "native")]
pub(crate) mod websocket;

#[derive(Clone, Debug)]
pub(crate) struct CallBudget {
    global: Option<Instant>,
    per_call: Option<Duration>,
    clock: Clock,
}

impl CallBudget {
    pub(crate) fn new(
        timeout_global: Option<Duration>,
        timeout_per_call: Option<Duration>,
        clock: Clock,
    ) -> Self {
        Self {
            global: timeout_global.map(|limit| clock.monotonic() + limit),
            per_call: timeout_per_call,
            clock,
        }
    }

    pub(crate) fn tighten_global(&mut self, deadline: Instant) {
        self.global = Some(self.global.map_or(deadline, |global| global.min(deadline)));
    }

    pub(crate) fn start_hop(&self) -> HopBudget {
        HopBudget {
            global: self.global,
            hop: self.per_call.map(|limit| self.clock.monotonic() + limit),
            clock: self.clock.clone(),
            lifted: Arc::new(AtomicBool::new(false)),
        }
    }

    pub(crate) fn is_expired(&self) -> bool {
        self.global.is_some_and(|end| self.clock.monotonic() >= end)
    }
}

// https://fetch.spec.whatwg.org/#determine-the-network-partition-key
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum NetworkPartition {
    Site(crate::Site),
    // https://html.spec.whatwg.org/multipage/browsers.html#concept-site-same-site — an opaque top-level site is the same site as itself only, and the owner of its requests stands for it
    Opaque { owner: u64 },
    // https://fetch.spec.whatwg.org/#determine-the-network-partition-key — "Return null": the request has no top-level site
    Null,
}

// https://fetch.spec.whatwg.org/#concept-connection — the origin of the connection key is the origin of the request URL
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ConnectionScope {
    pub partition: NetworkPartition,
    pub credentials: bool,
}

// https://fetch.spec.whatwg.org/#concept-http-network-fetch
pub struct WireRequest {
    pub method: Method,
    pub url: Url,
    pub headers: HeaderMap,
    pub body: Option<crate::RequestBody>,
    // https://wicg.github.io/private-network-access/#ip-address-space
    pub initiator_space: crate::AddressSpace,
    // https://fetch.spec.whatwg.org/#concept-request-destination
    pub destination: crate::Destination,
    pub owner: Option<u64>,
    pub connection: ConnectionScope,
}

impl std::fmt::Debug for WireRequest {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("WireRequest")
            .field("method", &self.method)
            .field("url", &self.url)
            .field("headers", &self.headers)
            .field("has_body", &self.body.is_some())
            .field("initiator_space", &self.initiator_space)
            .field("destination", &self.destination)
            .field("owner", &self.owner)
            .field("connection", &self.connection)
            .finish()
    }
}

pub type WireBody = http_body_util::combinators::UnsyncBoxBody<Bytes, NetError>;

#[must_use]
pub fn buffered_body(bytes: Bytes) -> WireBody {
    Full::new(bytes)
        .map_err(|never| match never {})
        .boxed_unsync()
}

pub struct WireResponse {
    pub status: u16,
    pub headers: HeaderMap,
    pub body: WireBody,
    // https://www.rfc-editor.org/rfc/rfc9113#section-8.3.2
    pub http2: bool,
    // https://wicg.github.io/private-network-access/#ip-address-space
    pub address_space: crate::AddressSpace,
}

impl std::fmt::Debug for WireResponse {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("WireResponse")
            .field("status", &self.status)
            .field("headers", &self.headers)
            .field("http2", &self.http2)
            .field("address_space", &self.address_space)
            .finish_non_exhaustive()
    }
}

// https://fetch.spec.whatwg.org/#concept-http-network-fetch
pub trait Transport: Send + Sync + 'static {
    fn exchange(
        &self,
        request: WireRequest,
        budget: HopBudget,
    ) -> Pin<Box<dyn Future<Output = Result<WireResponse, NetError>> + Send + '_>>;

    // https://websockets.spec.whatwg.org/#websocket-opening-handshake
    fn websocket(
        &self,
        request: crate::websocket::WireWebSocketRequest,
        budget: HopBudget,
    ) -> Pin<Box<dyn Future<Output = Result<crate::websocket::WireWebSocket, NetError>> + Send + '_>>;
}

#[derive(Clone, Debug)]
pub struct HopBudget {
    global: Option<Instant>,
    hop: Option<Instant>,
    clock: Clock,
    lifted: Arc<AtomicBool>,
}

impl HopBudget {
    pub(crate) fn lift_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.lifted)
    }

    #[must_use]
    pub fn deadline(&self) -> Option<Instant> {
        if self.lifted.load(Ordering::Acquire) {
            return None;
        }
        match (self.global, self.hop) {
            (Some(global), Some(hop)) => Some(global.min(hop)),
            (global, hop) => global.or(hop),
        }
    }

    #[must_use]
    pub fn is_expired(&self) -> bool {
        self.remaining() == Some(Duration::ZERO)
    }

    #[must_use]
    pub fn remaining(&self) -> Option<Duration> {
        self.deadline()
            .map(|end| end.saturating_duration_since(self.clock.monotonic()))
    }

    #[must_use]
    pub fn timeout_kind(&self, fallback: TimeoutKind) -> TimeoutKind {
        let now = self.clock.monotonic();
        if self.global.is_some_and(|end| now >= end) {
            TimeoutKind::Global
        } else if self.hop.is_some_and(|end| now >= end) {
            TimeoutKind::PerCall
        } else {
            fallback
        }
    }
}
