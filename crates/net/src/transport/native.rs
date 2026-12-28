use rt::SyncMutex;
use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::future::Future;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::pin::Pin;
use std::sync::{Arc, OnceLock};
use std::task::{Context, Poll, Waker};
use std::time::{Duration, Instant};

use bytes::Bytes;
use http_body::Body as _;
use http_body_util::combinators::BoxBody;
use http_body_util::{BodyExt, Empty, Full};
use hyper_tls::HttpsConnector;
use hyper_util::client::legacy::Client;
use hyper_util::client::legacy::connect::Connect;
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::client::legacy::connect::dns::{GaiResolver, Name};
use hyper_util::client::legacy::connect::proxy::{SocksV4, SocksV5, Tunnel};
use hyper_util::rt::{TokioExecutor, TokioTimer};
use tower_service::Service;
use url::Url;

use super::resolve::{HostMap, ResolveFailure};
use super::sockets::{ConnectionKey, SocketLimits, SocketSlot};
use super::{
    ConnectionScope, HopBudget, Transport, TrustedCa, WireBody, WireRequest, WireResponse,
};
use crate::AddressSpace;
use crate::config::{
    Proxy, ProxyConfig, ProxyRules, ResolveRule, SocksProxy, SocksVersion, Target,
};
use crate::error::{NetError, TimeoutKind, TransportError};
use crate::fetch::{classify_ip, unwrap_embedded_ipv4};
use crate::protocol::HeaderMap;

#[derive(Clone, Default)]
pub struct NativeOptions {
    pub proxy: ProxyConfig,
    // https://w3c.github.io/webdriver-bidi/#user-context-to-accept-insecure-certificates-override-map
    pub accept_invalid_certs: bool,
    pub resolve: Vec<ResolveRule>,
    pub tls_cas: Vec<TrustedCa>,
}

impl fmt::Debug for NativeOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NativeOptions")
            .field("proxy", &self.proxy)
            .field("accept_invalid_certs", &self.accept_invalid_certs)
            .field("has_resolve", &!self.resolve.is_empty())
            .field("extra_tls_cas", &self.tls_cas.len())
            .finish_non_exhaustive()
    }
}

#[must_use]
pub fn native_transport(options: &NativeOptions) -> Arc<dyn Transport> {
    let rules = match &options.proxy {
        ProxyConfig::None => ProxyRules::default(),
        ProxyConfig::All(proxy) => ProxyRules::all(proxy.clone()),
        ProxyConfig::Rules(rules) => ProxyRules::clone(rules),
    };
    Arc::new(HttpEngine::new(
        rules,
        options.resolve.clone().into(),
        &options.tls_cas,
        options.accept_invalid_certs,
    ))
}

impl crate::Agent {
    #[must_use]
    pub fn new(options: crate::AgentOptions, native: &NativeOptions) -> crate::Agent {
        let transport = native_transport(native);
        crate::Agent::with_transport(options, transport)
    }
}

const MAX_DIAL_GATES: usize = 4096;
const MAX_POOLS: usize = 256;

struct BoundedHostMap<V> {
    map: HashMap<String, V>,
    order: VecDeque<String>,
    cap: usize,
}

impl<V> BoundedHostMap<V> {
    fn new(cap: usize) -> Self {
        Self {
            map: HashMap::new(),
            order: VecDeque::new(),
            cap,
        }
    }

    fn get(&self, key: &str) -> Option<&V> {
        self.map.get(key)
    }

    fn insert(&mut self, key: String, value: V) {
        if let Some(slot) = self.map.get_mut(&key) {
            *slot = value;
            return;
        }
        while self.map.len() >= self.cap {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            self.map.remove(&oldest);
        }
        self.order.push_back(key.clone());
        self.map.insert(key, value);
    }
}

// https://url.spec.whatwg.org/#host-parsing
pub(crate) fn literal_host(url: &Url) -> Option<IpAddr> {
    match url.host()? {
        url::Host::Ipv4(v4) => Some(IpAddr::V4(v4)),
        url::Host::Ipv6(v6) => Some(IpAddr::V6(v6)),
        url::Host::Domain(_) => None,
    }
}

pub(crate) fn is_cloud_metadata(ip: IpAddr) -> bool {
    const IMDS_V4: Ipv4Addr = Ipv4Addr::new(169, 254, 169, 254);
    const ECS_V4: Ipv4Addr = Ipv4Addr::new(169, 254, 170, 2);
    const ALIBABA_V4: Ipv4Addr = Ipv4Addr::new(100, 100, 100, 200);
    const ORACLE_V4: Ipv4Addr = Ipv4Addr::new(192, 0, 0, 192);
    const IMDS_V6: Ipv6Addr = Ipv6Addr::new(0xfd00, 0x0ec2, 0, 0, 0, 0, 0, 0x0254);
    matches!(
        unwrap_embedded_ipv4(ip),
        IpAddr::V4(IMDS_V4 | ECS_V4 | ALIBABA_V4 | ORACLE_V4) | IpAddr::V6(IMDS_V6)
    )
}

// https://wicg.github.io/private-network-access/#integration-with-fetch
#[derive(Clone)]
pub(crate) struct HostResolver<R = GaiResolver> {
    host_map: HostMap,
    system: R,
    initiator: AddressSpace,
}

impl<R> HostResolver<R> {
    pub(crate) fn new(host_map: HostMap, system: R, initiator: AddressSpace) -> Self {
        Self {
            host_map,
            system,
            initiator,
        }
    }
}

// https://www.rfc-editor.org/rfc/rfc6761#section-6.3
// https://source.chromium.org/chromium/chromium/src/+/main:net/dns/host_resolver_manager.cc — ServeLocalhost answers a localhost name with ::1 before 127.0.0.1 and never asks DNS
fn loopback_addresses(host: &str) -> Option<Vec<SocketAddr>> {
    if !crate::is_local_hostname(host) {
        return None;
    }
    let v6 = SocketAddr::new(IpAddr::V6(Ipv6Addr::LOCALHOST), 0);
    let v4 = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0);
    Some(vec![v6, v4])
}

impl<R> Service<Name> for HostResolver<R>
where
    R: Service<Name, Error = std::io::Error> + Clone + Send + 'static,
    R::Response: Iterator<Item = SocketAddr> + Send + 'static,
    R::Future: Send + 'static,
{
    type Response = std::vec::IntoIter<SocketAddr>;
    type Error = ResolveFailure;
    type Future = Pin<Box<dyn Future<Output = Result<Self::Response, Self::Error>> + Send>>;

    fn poll_ready(&mut self, _cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        Poll::Ready(Ok(()))
    }

    // https://wicg.github.io/private-network-access/#integration-with-fetch
    fn call(&mut self, name: Name) -> Self::Future {
        let initiator = self.initiator;
        match self.host_map.lookup(name.as_str()) {
            Some(Target::Addr(ip)) => {
                let allowed =
                    initiator.permits(classify_ip(ip.into())) && !is_cloud_metadata(ip.into());
                Box::pin(async move {
                    if allowed {
                        Ok(vec![SocketAddr::new(ip.into(), 0)].into_iter())
                    } else {
                        Err(ResolveFailure::Denied)
                    }
                })
            }
            Some(Target::Fail) => Box::pin(async move { Err(ResolveFailure::Denied) }),
            None => {
                if let Some(addrs) = loopback_addresses(name.as_str()) {
                    let allowed = addrs
                        .iter()
                        .all(|addr| initiator.permits(classify_ip(addr.ip())));
                    return Box::pin(async move {
                        if allowed {
                            Ok(addrs.into_iter())
                        } else {
                            Err(ResolveFailure::Denied)
                        }
                    });
                }
                let mut system = self.system.clone();
                Box::pin(async move {
                    let addrs = Service::call(&mut system, name)
                        .await
                        .map_err(ResolveFailure::System)?
                        .collect::<Vec<_>>();
                    let target = addrs
                        .iter()
                        .map(|addr| classify_ip(addr.ip()))
                        .min()
                        .unwrap_or(AddressSpace::Public);
                    if !initiator.permits(target)
                        || addrs.iter().any(|addr| is_cloud_metadata(addr.ip()))
                    {
                        return Err(ResolveFailure::Denied);
                    }
                    Ok(addrs.into_iter())
                })
            }
        }
    }
}

type OutboundBody = BoxBody<Bytes, crate::RequestAborted>;

#[derive(Clone)]
struct DefaultPort<C>(C);

impl<C: Service<hyper::Uri>> Service<hyper::Uri> for DefaultPort<C> {
    type Response = C::Response;
    type Error = C::Error;
    type Future = C::Future;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.0.poll_ready(cx)
    }

    // https://www.rfc-editor.org/rfc/rfc9110#section-4.2
    fn call(&mut self, dst: hyper::Uri) -> Self::Future {
        self.0.call(with_default_port(dst))
    }
}

fn with_default_port(dst: hyper::Uri) -> hyper::Uri {
    if dst.port().is_some() {
        return dst;
    }
    let Some(host) = dst.host() else {
        return dst;
    };
    let port = if dst.scheme_str() == Some("http") {
        80
    } else {
        443
    };
    let mut parts = dst.clone().into_parts();
    let Ok(authority) = format!("{host}:{port}").parse() else {
        return dst;
    };
    parts.authority = Some(authority);
    hyper::Uri::from_parts(parts).unwrap_or(dst)
}

type TunnelClient = Client<HttpsConnector<Tunnel<HttpConnector<HostResolver>>>, OutboundBody>;
type Socks4Client =
    Client<HttpsConnector<DefaultPort<SocksV4<HttpConnector<HostResolver>>>>, OutboundBody>;
type Socks5Client =
    Client<HttpsConnector<DefaultPort<SocksV5<HttpConnector<HostResolver>>>>, OutboundBody>;

#[derive(Clone)]
enum ProxiedClient {
    Tunnel(TunnelClient),
    Socks4(Socks4Client),
    Socks5(Socks5Client),
}

impl ProxiedClient {
    async fn request(
        &self,
        request: hyper::Request<OutboundBody>,
    ) -> Result<hyper::Response<hyper::body::Incoming>, hyper_util::client::legacy::Error> {
        match self {
            Self::Tunnel(client) => client.request(request).await,
            Self::Socks4(client) => client.request(request).await,
            Self::Socks5(client) => client.request(request).await,
        }
    }
}

#[derive(Clone, Default)]
struct ProxyRoutes {
    http: Option<ProxiedClient>,
    https: Option<ProxiedClient>,
    socks: Option<ProxiedClient>,
    bypass: ProxyRules,
}

impl ProxyRoutes {
    fn is_active(&self) -> bool {
        self.http.is_some() || self.https.is_some() || self.socks.is_some()
    }

    fn route(&self, url: &Url) -> Option<&ProxiedClient> {
        if !self.is_active() || self.bypass.bypasses(url.host_str().unwrap_or_default()) {
            return None;
        }
        let scheme_proxy = match url.scheme() {
            "http" | "ws" => self.http.as_ref(),
            _ => self.https.as_ref(),
        };
        scheme_proxy.or(self.socks.as_ref())
    }
}

// https://fetch.spec.whatwg.org/#concept-connection-pool — the connections of one network partition key and credentials value; hyper keys them further by origin
struct ConnectionPool {
    clients: PnaClients,
    proxied: ProxyRoutes,
    dial_gates: SyncMutex<BoundedHostMap<Arc<DialGate>>>,
}

struct PooledScope {
    pool: Arc<ConnectionPool>,
    last_used: Instant,
}

#[derive(Clone)]
pub(crate) struct HttpEngine {
    system: GaiResolver,
    tls: tokio_native_tls::TlsConnector,
    pools: Arc<SyncMutex<HashMap<ConnectionScope, PooledScope>>>,
    pub(crate) sockets: Arc<SocketLimits>,
    // https://websockets.spec.whatwg.org/#websocket-opening-handshake — ws switches through the http proxy rules and wss through https, the same mapping the fetch path uses.
    pub(crate) proxy: ProxyRules,
    pub(crate) host_map: HostMap,
    // https://www.rfc-editor.org/rfc/rfc8441#section-4 — a websocket dial speaks HTTP/1.1, so it uses a connector that never negotiates h2
    pub(crate) websocket_tls: tokio_native_tls::TlsConnector,
}

#[derive(Clone)]
struct PnaClients {
    public: Client<HttpsConnector<HttpConnector<HostResolver>>, OutboundBody>,
    private: Client<HttpsConnector<HttpConnector<HostResolver>>, OutboundBody>,
    local: Client<HttpsConnector<HttpConnector<HostResolver>>, OutboundBody>,
}

impl PnaClients {
    fn new(host_map: &HostMap, system: &GaiResolver, tls: &tokio_native_tls::TlsConnector) -> Self {
        Self {
            public: pna_client(AddressSpace::Public, host_map, system, tls),
            private: pna_client(AddressSpace::Private, host_map, system, tls),
            local: pna_client(AddressSpace::Local, host_map, system, tls),
        }
    }

    fn for_space(
        &self,
        space: AddressSpace,
    ) -> &Client<HttpsConnector<HttpConnector<HostResolver>>, OutboundBody> {
        match space {
            AddressSpace::Local => &self.local,
            AddressSpace::Private => &self.private,
            AddressSpace::Public => &self.public,
        }
    }
}

const POOL_IDLE_TIMEOUT: Duration = Duration::from_secs(90);

// https://www.rfc-editor.org/rfc/rfc9113#section-3.3 — 60 s of freshness keeps a possibly closed connection from fanning a burst out into parallel dials
const ESTABLISHED_FRESH: Duration = Duration::from_secs(60);

struct DialGate {
    state: SyncMutex<DialGateState>,
}

struct DialGateState {
    idle: bool,
    established: Option<Instant>,
    multiplexed: bool,
    waiters: Vec<Waker>,
}

struct DialGateGuard<'a> {
    gate: &'a DialGate,
}

impl DialGate {
    fn new() -> Self {
        Self {
            state: SyncMutex::new(DialGateState {
                idle: true,
                established: None,
                multiplexed: false,
                waiters: Vec::new(),
            }),
        }
    }

    fn established_recently(state: &DialGateState) -> bool {
        state
            .established
            .is_some_and(|at| at.elapsed() < ESTABLISHED_FRESH)
    }

    fn poll_enter(&self, cx: &mut Context<'_>) -> Poll<Option<DialGateGuard<'_>>> {
        let mut state = self.state.lock();
        if Self::established_recently(&state) {
            return Poll::Ready(None);
        }
        if state.idle {
            state.idle = false;
            return Poll::Ready(Some(DialGateGuard { gate: self }));
        }
        if !state
            .waiters
            .iter()
            .any(|waiter| waiter.will_wake(cx.waker()))
        {
            state.waiters.push(cx.waker().clone());
        }
        Poll::Pending
    }

    async fn enter(&self) -> Option<DialGateGuard<'_>> {
        std::future::poll_fn(|cx| self.poll_enter(cx)).await
    }

    fn mark_established(&self, version: hyper::Version) {
        let mut state = self.state.lock();
        state.established = Some(Instant::now());
        state.multiplexed = version == hyper::Version::HTTP_2;
    }

    // https://www.rfc-editor.org/rfc/rfc9113#section-5.1.2 — one connection carries every request, and the server limits how many at a time.
    fn is_multiplexed(&self) -> bool {
        self.state.lock().multiplexed
    }

    fn release(&self) {
        let waiters = {
            let mut state = self.state.lock();
            state.idle = true;
            std::mem::take(&mut state.waiters)
        };
        for waiter in waiters {
            waiter.wake();
        }
    }
}

impl Drop for DialGateGuard<'_> {
    fn drop(&mut self) {
        self.gate.release();
    }
}

impl fmt::Debug for HttpEngine {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("HttpEngine")
            .field("has_proxy", &!self.proxy.is_empty())
            .finish_non_exhaustive()
    }
}

fn tls_connector(cas: &[TrustedCa], accept_invalid_certs: bool) -> tokio_native_tls::TlsConnector {
    static DEFAULT_TLS: OnceLock<tokio_native_tls::TlsConnector> = OnceLock::new();
    if cas.is_empty() && !accept_invalid_certs {
        return DEFAULT_TLS
            .get_or_init(|| build_tls_connector(&[], false, &["h2", "http/1.1"]))
            .clone();
    }
    build_tls_connector(cas, accept_invalid_certs, &["h2", "http/1.1"])
}

// https://www.rfc-editor.org/rfc/rfc8441#section-4 — the opening handshake is HTTP/1.1 here, so ALPN must not select h2
fn websocket_tls_connector(
    cas: &[TrustedCa],
    accept_invalid_certs: bool,
) -> tokio_native_tls::TlsConnector {
    static DEFAULT_TLS: OnceLock<tokio_native_tls::TlsConnector> = OnceLock::new();
    if cas.is_empty() && !accept_invalid_certs {
        return DEFAULT_TLS
            .get_or_init(|| build_tls_connector(&[], false, &["http/1.1"]))
            .clone();
    }
    build_tls_connector(cas, accept_invalid_certs, &["http/1.1"])
}

#[cfg(test)]
thread_local! {
    static TLS_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn build_tls_connector(
    cas: &[TrustedCa],
    accept_invalid_certs: bool,
    alpns: &[&str],
) -> tokio_native_tls::TlsConnector {
    #[cfg(test)]
    TLS_BUILDS.set(TLS_BUILDS.get() + 1);
    let mut tls = native_tls::TlsConnector::builder();
    for ca in cas {
        tls.add_root_certificate(ca.native());
    }
    // https://w3c.github.io/webdriver/#dfn-insecure-tls-certificates
    if accept_invalid_certs {
        tls.danger_accept_invalid_certs(true)
            .danger_accept_invalid_hostnames(true);
    }
    let tls = tls
        .request_alpns(alpns)
        .build()
        .expect("openssl tls connector");
    tokio_native_tls::TlsConnector::from(tls)
}

pub(crate) fn origin_key(url: &Url) -> String {
    format!(
        "{}://{}:{}",
        url.scheme(),
        url.host_str().unwrap_or_default(),
        url.port_or_known_default().unwrap_or_default()
    )
}

fn http_client<C>(connector: C) -> Client<C, OutboundBody>
where
    C: Connect + Clone + Send + Sync + 'static,
{
    let mut builder = Client::builder(TokioExecutor::new());
    builder
        .pool_idle_timeout(POOL_IDLE_TIMEOUT)
        .pool_timer(TokioTimer::new())
        // https://www.rfc-editor.org/rfc/rfc9113#section-5.2
        .http2_adaptive_window(true);
    builder.build(connector)
}

fn pna_client(
    initiator: AddressSpace,
    host_map: &HostMap,
    system: &GaiResolver,
    tls: &tokio_native_tls::TlsConnector,
) -> Client<HttpsConnector<HttpConnector<HostResolver>>, OutboundBody> {
    let resolver = HostResolver {
        host_map: host_map.clone(),
        system: system.clone(),
        initiator,
    };
    let mut http = HttpConnector::new_with_resolver(resolver);
    http.enforce_http(false);
    // https://www.rfc-editor.org/rfc/rfc896 — Nagle delays the small h2 frames and handshake records a page load is made of
    http.set_nodelay(true);
    http_client(HttpsConnector::from((http, tls.clone())))
}

impl HttpEngine {
    pub(crate) fn new(
        proxy: ProxyRules,
        host_map: HostMap,
        tls_cas: &[TrustedCa],
        accept_invalid_certs: bool,
    ) -> Self {
        Self {
            system: GaiResolver::new(),
            tls: tls_connector(tls_cas, accept_invalid_certs),
            pools: Arc::default(),
            sockets: Arc::new(SocketLimits::new()),
            proxy,
            host_map,
            websocket_tls: websocket_tls_connector(tls_cas, accept_invalid_certs),
        }
    }

    // https://fetch.spec.whatwg.org/#concept-connection-obtain
    fn pool(&self, scope: &ConnectionScope) -> Arc<ConnectionPool> {
        let now = Instant::now();
        let mut pools = self.pools.lock();
        if let Some(pooled) = pools.get_mut(scope) {
            pooled.last_used = now;
            return Arc::clone(&pooled.pool);
        }
        pools.retain(|_, pooled| {
            Arc::strong_count(&pooled.pool) > 1
                || now.duration_since(pooled.last_used) < POOL_IDLE_TIMEOUT
        });
        if pools.len() >= MAX_POOLS
            && let Some(oldest) = pools
                .iter()
                .min_by_key(|(_, pooled)| pooled.last_used)
                .map(|(scope, _)| scope.clone())
        {
            pools.remove(&oldest);
        }
        let pool = Arc::new(self.open_pool());
        pools.insert(
            scope.clone(),
            PooledScope {
                pool: Arc::clone(&pool),
                last_used: now,
            },
        );
        pool
    }

    fn open_pool(&self) -> ConnectionPool {
        ConnectionPool {
            clients: PnaClients::new(&self.host_map, &self.system, &self.tls),
            proxied: self.proxy_routes(),
            dial_gates: SyncMutex::new(BoundedHostMap::new(MAX_DIAL_GATES)),
        }
    }

    fn proxy_routes(&self) -> ProxyRoutes {
        if self.proxy.is_empty() {
            return ProxyRoutes::default();
        }
        let proxy_resolver = HostResolver {
            host_map: self.host_map.clone(),
            system: self.system.clone(),
            initiator: AddressSpace::Local,
        };
        let mut http = HttpConnector::new_with_resolver(proxy_resolver);
        http.enforce_http(false);
        http.set_nodelay(true);
        let tunnel = |proxy: &Proxy| {
            let mut tunnel = Tunnel::new(proxy.destination().clone(), http.clone());
            if let Some(auth) = proxy.authorization() {
                tunnel = tunnel.with_auth(auth.clone());
            }
            ProxiedClient::Tunnel(http_client(HttpsConnector::from((
                tunnel,
                self.tls.clone(),
            ))))
        };
        let socks = |proxy: &SocksProxy| match proxy.version() {
            SocksVersion::V4 => {
                let socks = SocksV4::new(proxy.destination().clone(), http.clone());
                ProxiedClient::Socks4(http_client(HttpsConnector::from((
                    DefaultPort(socks),
                    self.tls.clone(),
                ))))
            }
            SocksVersion::V5 => {
                let socks = SocksV5::new(proxy.destination().clone(), http.clone());
                ProxiedClient::Socks5(http_client(HttpsConnector::from((
                    DefaultPort(socks),
                    self.tls.clone(),
                ))))
            }
        };
        ProxyRoutes {
            http: self.proxy.http.as_ref().map(tunnel),
            https: self.proxy.https.as_ref().map(tunnel),
            socks: self.proxy.socks.as_ref().map(socks),
            bypass: self.proxy.clone(),
        }
    }
}

impl ConnectionPool {
    fn dial_gate(&self, key: &str) -> Arc<DialGate> {
        let mut gates = self.dial_gates.lock();
        if let Some(gate) = gates.get(key) {
            return Arc::clone(gate);
        }
        let gate = Arc::new(DialGate::new());
        gates.insert(key.to_owned(), Arc::clone(&gate));
        gate
    }
}

// https://fetch.spec.whatwg.org/#concept-http-network-fetch
fn hyper_request(
    method: &crate::Method,
    url: &Url,
    headers: &HeaderMap,
    body: Option<crate::RequestBody>,
) -> Result<hyper::Request<OutboundBody>, NetError> {
    let null_source = body
        .as_ref()
        .is_some_and(crate::RequestBody::has_null_source);
    let request_body = match body {
        Some(crate::RequestBody::Bytes(bytes)) => {
            Full::new(bytes).map_err(|never| match never {}).boxed()
        }
        Some(crate::RequestBody::Stream(stream)) => stream.into_body().boxed(),
        None => Empty::<Bytes>::new()
            .map_err(|never| match never {})
            .boxed(),
    };
    let mut request = hyper::Request::builder()
        .method(method.as_http().clone())
        .uri(
            url.as_str()
                .parse::<hyper::Uri>()
                .map_err(|_| NetError::RejectedRequest)?,
        )
        .body(request_body)
        .map_err(|_| NetError::RejectedRequest)?;
    // https://fetch.spec.whatwg.org/#concept-http-network-fetch — a body with a null source is a network error on an HTTP/1.x connection, which is how the client treats a request that asks for HTTP/2.
    if null_source {
        *request.version_mut() = hyper::Version::HTTP_2;
    }
    // https://www.rfc-editor.org/rfc/rfc9110#section-7.6.1
    if !null_source && url.scheme() == "http" && headers.value("connection").is_none() {
        request.headers_mut().append(
            hyper::header::CONNECTION,
            hyper::header::HeaderValue::from_static("keep-alive"),
        );
    }
    for (name, value) in headers.typed_iter() {
        request.headers_mut().append(name.clone(), value.clone());
    }
    Ok(request)
}

impl Transport for HttpEngine {
    fn exchange(
        &self,
        request: WireRequest,
        budget: HopBudget,
    ) -> Pin<Box<dyn Future<Output = Result<WireResponse, NetError>> + Send + '_>> {
        Box::pin(async move {
            let WireRequest {
                method,
                url: wire_url,
                headers,
                body,
                initiator_space,
                destination,
                owner: _,
                connection,
            } = request;
            if budget.is_expired() {
                return Err(timed_out(budget.timeout_kind(TimeoutKind::Global)));
            }
            let host = wire_url.host_str().unwrap_or_default().to_owned();
            let pool = self.pool(&connection);
            let proxied = pool.proxied.route(&wire_url);
            // https://wicg.github.io/private-network-access/#integration-with-fetch
            let required = if proxied.is_some() {
                AddressSpace::Local
            } else {
                destination.required_space(initiator_space)
            };
            // https://url.spec.whatwg.org/#host-parsing — an IP-literal host skips the DNS resolver, so the connector never sees it
            if let Some(ip) = literal_host(&wire_url)
                && (!required.permits(classify_ip(ip)) || is_cloud_metadata(ip))
            {
                return Err(NetError::RejectedRequest);
            }
            let request = hyper_request(&method, &wire_url, &headers, body)?;

            let key = ConnectionKey {
                scope: connection,
                origin: origin_key(&wire_url),
            };
            let gate = pool.dial_gate(&key.origin);
            let sockets = if proxied.is_some() {
                &self.sockets.proxied
            } else {
                &self.sockets.direct
            };
            // https://www.rfc-editor.org/rfc/rfc9113#section-3.3 — one h2 connection carries every concurrent request to an origin
            let attempt = async {
                let _permit = gate.enter().await;
                let slot = if gate.is_multiplexed() {
                    None
                } else {
                    Some(sockets.acquire(&key).await)
                };
                let response = match proxied {
                    Some(proxied) => proxied.request(request).await,
                    None => pool.clients.for_space(required).request(request).await,
                }?;
                gate.mark_established(response.version());
                let slot = slot.filter(|_| !gate.is_multiplexed());
                Ok((response, slot))
            };
            let (response, slot) = match within(budget.clone(), TimeoutKind::Global, attempt).await
            {
                Ok(Ok(answered)) => answered,
                Ok(Err(error)) => return Err(map_client_error(error, &host)),
                Err(error) => return Err(error),
            };
            // https://wicg.github.io/private-network-access/#integration-with-fetch
            let remote = response
                .extensions()
                .get::<hyper_util::client::legacy::connect::HttpInfo>()
                .map(hyper_util::client::legacy::connect::HttpInfo::remote_addr);
            let address_space = remote.map_or(AddressSpace::Public, |addr| classify_ip(addr.ip()));
            if proxied.is_none()
                && (!required.permits(address_space)
                    || remote.is_some_and(|addr| is_cloud_metadata(addr.ip())))
            {
                return Err(NetError::RejectedRequest);
            }
            // https://www.rfc-editor.org/rfc/rfc9113#section-8.3.2
            let http2 = response.version() == hyper::Version::HTTP_2;
            let status = response.status().as_u16();
            let mut mapped = HeaderMap::new();
            for (name, value) in response.headers() {
                mapped.append_header(name.clone(), value.clone());
            }
            let slot = slot.filter(|_| !response.body().is_end_stream());
            let body = response.into_body().map_err(|error| {
                NetError::Transport(TransportError::Io(std::io::Error::other(error)))
            });
            let body = BodyDeadline {
                inner: body.boxed_unsync(),
                budget,
                timer: None,
                slot,
            }
            .boxed_unsync();
            Ok(WireResponse {
                status,
                headers: mapped,
                body,
                http2,
                address_space,
            })
        })
    }

    // https://websockets.spec.whatwg.org/#websocket-opening-handshake
    fn websocket(
        &self,
        request: crate::websocket::WireWebSocketRequest,
        budget: HopBudget,
    ) -> Pin<Box<dyn Future<Output = Result<crate::websocket::WireWebSocket, NetError>> + Send + '_>>
    {
        Box::pin(self.websocket_inner(request, budget))
    }
}

// https://fetch.spec.whatwg.org/#concept-http-network-fetch
struct BodyDeadline {
    inner: WireBody,
    budget: HopBudget,
    timer: Option<Pin<Box<tokio::time::Sleep>>>,
    // https://www.rfc-editor.org/rfc/rfc9112#section-9.4 — an HTTP/1.1 response owns its connection until the body ends.
    slot: Option<SocketSlot>,
}

impl http_body::Body for BodyDeadline {
    type Data = Bytes;
    type Error = NetError;

    fn poll_frame(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<http_body::Frame<Bytes>, NetError>>> {
        let this = self.get_mut();
        if let Some(deadline) = this.budget.deadline() {
            let timer = this
                .timer
                .get_or_insert_with(|| Box::pin(tokio::time::sleep_until(deadline.into())));
            if timer.as_mut().poll(cx).is_ready() {
                this.slot = None;
                return Poll::Ready(Some(Err(timed_out(
                    this.budget.timeout_kind(TimeoutKind::RecvBody),
                ))));
            }
        }
        let frame = std::task::ready!(Pin::new(&mut this.inner).poll_frame(cx));
        if !matches!(frame, Some(Ok(_))) || this.inner.is_end_stream() {
            this.slot = None;
        }
        Poll::Ready(frame)
    }

    fn is_end_stream(&self) -> bool {
        self.inner.is_end_stream()
    }
}

pub(crate) async fn within<T>(
    budget: HopBudget,
    fallback: TimeoutKind,
    future: impl Future<Output = T>,
) -> Result<T, NetError> {
    match budget.deadline() {
        Some(deadline) => {
            match tokio::time::timeout_at(tokio::time::Instant::from_std(deadline), future).await {
                Ok(value) => Ok(value),
                Err(_) => Err(timed_out(budget.timeout_kind(fallback))),
            }
        }
        None => Ok(future.await),
    }
}

fn timed_out(kind: TimeoutKind) -> NetError {
    NetError::Transport(TransportError::Timeout(kind))
}

fn map_client_error(error: hyper_util::client::legacy::Error, host: &str) -> NetError {
    if error.is_connect() {
        let mut source = std::error::Error::source(&error);
        let mut tls_reason: Option<Box<str>> = None;
        while let Some(cause) = source {
            if cause.downcast_ref::<ResolveFailure>().is_some() {
                return NetError::Transport(TransportError::Dns(host.into()));
            }
            if cause.downcast_ref::<native_tls::Error>().is_some() && tls_reason.is_none() {
                tls_reason = Some(cause.to_string().into());
            }
            if let Some(io) = cause.downcast_ref::<std::io::Error>() {
                if io.kind() == std::io::ErrorKind::NotFound {
                    return NetError::Transport(TransportError::Dns(host.into()));
                }
                let wrapped = io.get_ref().is_some();
                if wrapped && tls_reason.is_none() {
                    tls_reason = Some(io.to_string().into());
                }
            }
            let text = cause.to_string();
            let lowered = text.to_ascii_lowercase();
            if tls_reason.is_none()
                && (lowered.contains("tls")
                    || lowered.contains("certificate")
                    || lowered.contains("handshake"))
            {
                tls_reason = Some(text.into());
            }
            source = cause.source();
        }
        if let Some(reason) = tls_reason {
            return NetError::Transport(TransportError::Tls(reason));
        }
        return NetError::Transport(TransportError::Connect(error.to_string().into()));
    }
    if closed_before_response(&error) {
        return NetError::Transport(TransportError::Closed(error.to_string().into()));
    }
    NetError::Transport(TransportError::Io(std::io::Error::other(error)))
}

// https://www.rfc-editor.org/rfc/rfc9112.html#section-9.3.1
// https://source.chromium.org/chromium/chromium/src/+/main:net/http/http_network_transaction.cc — ShouldResendRequest retries on a reset, closed, aborted or empty connection.
fn closed_before_response(error: &hyper_util::client::legacy::Error) -> bool {
    let mut source = std::error::Error::source(error);
    while let Some(cause) = source {
        if let Some(hyper) = cause.downcast_ref::<hyper::Error>()
            && (hyper.is_incomplete_message() || hyper.is_canceled())
        {
            return true;
        }
        if let Some(io) = cause.downcast_ref::<std::io::Error>()
            && matches!(
                io.kind(),
                std::io::ErrorKind::ConnectionReset
                    | std::io::ErrorKind::ConnectionAborted
                    | std::io::ErrorKind::BrokenPipe
                    | std::io::ErrorKind::UnexpectedEof
            )
        {
            return true;
        }
        source = cause.source();
    }
    false
}

#[cfg(test)]
mod tests {
    use super::super::resolve::HostMap;
    use super::{
        AddressSpace, Context, GaiResolver, HostResolver, HttpConnector, Name, Poll, Service,
        classify_ip, is_cloud_metadata,
    };
    use crate::config::ResolveRule;
    #[test]
    fn no_proxy_entries_match_hosts_and_domains() {
        let rules = super::ProxyRules {
            bypass: vec![
                "127.0.0.1".into(),
                ".example.com".into(),
                "*.test".into(),
                "[::1]".into(),
            ],
            ..super::ProxyRules::default()
        };
        assert!(rules.bypasses("127.0.0.1"));
        assert!(rules.bypasses("example.com"));
        assert!(rules.bypasses("example.com."));
        assert!(rules.bypasses("www.EXAMPLE.com"));
        assert!(rules.bypasses("EXAMPLE.com."));
        assert!(rules.bypasses("a.b.test"));
        assert!(rules.bypasses("[::1]"));
        assert!(!rules.bypasses("notexample.com"));
        assert!(!rules.bypasses("127.0.0.2"));

        let star = super::ProxyRules {
            bypass: vec!["*".into()],
            ..super::ProxyRules::default()
        };
        assert!(star.bypasses("anything.example"));
    }

    // https://w3c.github.io/webdriver/#proxy — a scheme-specific HTTP/HTTPS proxy takes precedence over the fallback SOCKS proxy, and ws:// uses the http proxy.
    #[test]
    fn proxy_routes_map_ws_to_http_and_prefer_scheme_proxy_over_socks() {
        let http_proxy: super::Proxy = "http://127.0.0.1:8080".parse().expect("http proxy");
        let socks_proxy =
            super::SocksProxy::new("127.0.0.1:1080", super::SocksVersion::V5).expect("socks");
        let engine = super::HttpEngine::new(
            super::ProxyRules {
                http: Some(http_proxy),
                https: None,
                socks: Some(socks_proxy),
                bypass: Vec::new(),
            },
            HostMap::default(),
            &[],
            false,
        );
        let ws = super::Url::parse("ws://origin.test/socket").expect("ws");
        assert!(
            matches!(
                engine.proxy_routes().route(&ws),
                Some(super::ProxiedClient::Tunnel(_))
            ),
            "ws:// must select the http proxy over socks"
        );
        let http = super::Url::parse("http://origin.test/page").expect("http");
        assert!(
            matches!(
                engine.proxy_routes().route(&http),
                Some(super::ProxiedClient::Tunnel(_))
            ),
            "http:// must prefer the http proxy over socks"
        );
        let https = super::Url::parse("https://origin.test/page").expect("https");
        assert!(
            matches!(
                engine.proxy_routes().route(&https),
                Some(super::ProxiedClient::Socks5(_))
            ),
            "https:// falls back to socks when no https proxy is set"
        );
    }

    #[test]
    fn socks_destinations_default_to_port_1080() {
        let proxy = super::SocksProxy::new("127.0.0.1", super::SocksVersion::V5).expect("socks");
        assert_eq!(proxy.destination().port_u16(), Some(1080));
        assert!(super::SocksProxy::new("user@host:1", super::SocksVersion::V5).is_err());
    }

    #[test]
    fn default_port_fills_in_the_scheme_port() {
        let http: hyper::Uri = "http://example.com".parse().expect("uri");
        assert_eq!(super::with_default_port(http).port_u16(), Some(80));
        let https: hyper::Uri = "https://example.com".parse().expect("uri");
        assert_eq!(super::with_default_port(https).port_u16(), Some(443));
        let explicit: hyper::Uri = "https://example.com:8443".parse().expect("uri");
        assert_eq!(super::with_default_port(explicit).port_u16(), Some(8443));
    }

    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
    use std::str::FromStr;

    #[test]
    fn the_default_tls_connector_is_built_once_per_process() {
        let before = super::TLS_BUILDS.get();
        super::tls_connector(&[], false);
        super::tls_connector(&[], false);
        assert!(
            super::TLS_BUILDS.get() - before <= 1,
            "two default connectors share one SSL_CTX"
        );
    }

    #[tokio::test]
    async fn concurrent_first_requests_to_an_origin_wait_for_one_dial() {
        let gate = std::sync::Arc::new(super::DialGate::new());
        let first = gate.enter().await;
        assert!(first.is_some(), "the first request dials");
        let waiter = {
            let gate = std::sync::Arc::clone(&gate);
            tokio::spawn(async move { gate.enter().await.is_some() })
        };
        tokio::task::yield_now().await;
        assert!(!waiter.is_finished(), "a second dial is not started");
        gate.mark_established(hyper::Version::HTTP_11);
        drop(first);
        assert!(
            !waiter.await.expect("join"),
            "the waiter joins the established connection instead of dialing"
        );
    }

    #[tokio::test]
    async fn a_failed_dial_hands_the_gate_to_the_next_waiter() {
        let gate = std::sync::Arc::new(super::DialGate::new());
        let first = gate.enter().await;
        assert!(first.is_some(), "the first request dials");
        let waiter = {
            let gate = std::sync::Arc::clone(&gate);
            tokio::spawn(async move { gate.enter().await.is_some() })
        };
        tokio::task::yield_now().await;
        assert!(!waiter.is_finished(), "a second dial is not started");
        drop(first);
        assert!(
            waiter.await.expect("join"),
            "a failed dial lets the next request dial"
        );
    }

    // https://wicg.github.io/private-network-access/#integration-with-fetch
    #[tokio::test]
    async fn the_connector_denies_a_less_private_target_than_its_initiator() {
        async fn resolves_ok(initiator: AddressSpace, host: &str, ip: &str) -> bool {
            let rule = ResolveRule::from_str(&format!("{host}={ip}")).expect("rule");
            let mut resolver = HostResolver {
                host_map: HostMap::from(vec![rule]),
                system: GaiResolver::new(),
                initiator,
            };
            let name = Name::from_str(host).expect("name");
            Service::call(&mut resolver, name).await.is_ok()
        }
        assert!(!resolves_ok(AddressSpace::Public, "intranet.test", "127.0.0.1").await);
        assert!(!resolves_ok(AddressSpace::Public, "intranet.test", "10.0.0.1").await);
        assert!(resolves_ok(AddressSpace::Local, "intranet.test", "127.0.0.1").await);
        assert!(resolves_ok(AddressSpace::Local, "public.test", "93.184.216.34").await);
        assert!(!resolves_ok(AddressSpace::Local, "metadata.test", "169.254.169.254").await);
    }

    #[derive(Clone)]
    struct ScriptedResolver {
        asked: std::sync::Arc<rt::SyncMutex<Vec<String>>>,
        addresses: std::sync::Arc<Vec<std::net::SocketAddr>>,
    }

    impl ScriptedResolver {
        fn new(addresses: Vec<std::net::SocketAddr>) -> Self {
            Self {
                asked: std::sync::Arc::new(rt::SyncMutex::new(Vec::new())),
                addresses: std::sync::Arc::new(addresses),
            }
        }

        fn asked(&self) -> Vec<String> {
            self.asked.lock().clone()
        }
    }

    impl Service<Name> for ScriptedResolver {
        type Response = std::vec::IntoIter<std::net::SocketAddr>;
        type Error = std::io::Error;
        type Future = std::future::Ready<Result<Self::Response, Self::Error>>;

        fn poll_ready(&mut self, _cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
            Poll::Ready(Ok(()))
        }

        fn call(&mut self, name: Name) -> Self::Future {
            self.asked.lock().push(name.as_str().to_owned());
            let addresses = (*self.addresses).clone();
            std::future::ready(Ok(addresses.into_iter()))
        }
    }

    // https://www.rfc-editor.org/rfc/rfc6761#section-6.3
    #[tokio::test]
    async fn a_localhost_name_resolves_to_loopback_without_asking_dns() {
        let scripted = ScriptedResolver::new(vec![std::net::SocketAddr::new(
            IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34)),
            0,
        )]);
        let mut resolver =
            HostResolver::new(HostMap::default(), scripted.clone(), AddressSpace::Local);
        for host in ["localhost", "LOCALHOST.", "app.localhost", "APP.LOCALHOST."] {
            let addrs: Vec<std::net::SocketAddr> =
                Service::call(&mut resolver, Name::from_str(host).expect("name"))
                    .await
                    .expect("loopback")
                    .collect();
            assert_eq!(
                addrs,
                vec![
                    std::net::SocketAddr::new(IpAddr::V6(Ipv6Addr::LOCALHOST), 0),
                    std::net::SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
                ],
                "{host} is loopback"
            );
        }
        assert!(
            scripted.asked().is_empty(),
            "a localhost name never reaches the system resolver: {:?}",
            scripted.asked()
        );

        for host in ["notlocalhost", "localhost.evil.test", "localhost.example"] {
            let _addrs: Vec<std::net::SocketAddr> =
                Service::call(&mut resolver, Name::from_str(host).expect("name"))
                    .await
                    .expect("system")
                    .collect();
        }
        assert_eq!(
            scripted.asked(),
            vec![
                "notlocalhost".to_owned(),
                "localhost.evil.test".to_owned(),
                "localhost.example".to_owned(),
            ],
            "only localhost and *.localhost skip DNS"
        );
    }

    // https://www.rfc-editor.org/rfc/rfc8305#section-3
    #[tokio::test]
    async fn a_connector_tries_the_next_address_after_the_first_refuses() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("listener");
        let port = listener.local_addr().expect("listener address").port();
        let accepted = std::thread::spawn(move || listener.accept().map(|_| ()));
        let scripted = ScriptedResolver::new(vec![
            std::net::SocketAddr::new(IpAddr::V6(Ipv6Addr::LOCALHOST), 0),
            std::net::SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
        ]);
        let resolver = HostResolver::new(HostMap::default(), scripted, AddressSpace::Local);
        let mut connector = HttpConnector::new_with_resolver(resolver);
        let uri: hyper::Uri = format!("http://dial.test:{port}/")
            .parse()
            .expect("dial URI");
        let stream = Service::call(&mut connector, uri)
            .await
            .expect("the IPv4 address answers after IPv6 refuses");
        drop(stream);
        accepted
            .join()
            .expect("accept thread")
            .expect("an address was reached");
    }

    #[test]
    fn ip_address_spaces_and_metadata_are_classified() {
        for (addr, expected) in [
            ("127.0.0.1", AddressSpace::Local),
            ("::1", AddressSpace::Local),
            ("::ffff:127.0.0.1", AddressSpace::Local),
            ("0.0.0.0", AddressSpace::Local),
            ("10.0.0.1", AddressSpace::Private),
            ("172.16.0.1", AddressSpace::Private),
            ("192.168.1.1", AddressSpace::Private),
            ("100.64.0.1", AddressSpace::Private),
            ("192.0.0.1", AddressSpace::Private),
            ("198.18.0.1", AddressSpace::Private),
            ("169.254.169.254", AddressSpace::Private),
            ("::ffff:169.254.169.254", AddressSpace::Private),
            ("64:ff9b::127.0.0.1", AddressSpace::Local),
            ("64:ff9b::10.0.0.1", AddressSpace::Private),
            ("64:ff9b:1::1", AddressSpace::Private),
            ("2001:db8::1", AddressSpace::Private),
            ("2002:7f00:0001::1", AddressSpace::Local),
            (
                "2001:0000:4136:e378:8000:63bf:3fff:fdd2",
                AddressSpace::Public,
            ),
            (
                "2001:0000:4136:e378:8000:63bf:80ff:fffe",
                AddressSpace::Local,
            ),
            ("fc00::1", AddressSpace::Private),
            ("fe80::1", AddressSpace::Private),
            ("93.184.216.34", AddressSpace::Public),
            ("2606:2800:220:1::248", AddressSpace::Public),
        ] {
            let ip: IpAddr = addr.parse().expect("ip");
            assert_eq!(classify_ip(ip), expected, "{addr}");
        }
        assert!(is_cloud_metadata("169.254.169.254".parse().expect("ip")));
        assert!(is_cloud_metadata(
            "::ffff:169.254.169.254".parse().expect("ip")
        ));
        assert!(is_cloud_metadata(
            "64:ff9b::169.254.169.254".parse().expect("ip")
        ));
        assert!(is_cloud_metadata("100.100.100.200".parse().expect("ip")));
        assert!(is_cloud_metadata("192.0.0.192".parse().expect("ip")));
        assert!(is_cloud_metadata("fd00:ec2::254".parse().expect("ip")));
        assert!(!is_cloud_metadata("127.0.0.1".parse().expect("ip")));
    }

    #[test]
    fn bounded_host_map_evicts_oldest_instead_of_wedging() {
        let mut map = super::BoundedHostMap::new(3);
        map.insert("a.test".into(), AddressSpace::Public);
        map.insert("b.test".into(), AddressSpace::Private);
        map.insert("c.test".into(), AddressSpace::Local);
        map.insert("d.test".into(), AddressSpace::Public);
        assert_eq!(map.get("a.test"), None);
        assert_eq!(map.get("b.test"), Some(&AddressSpace::Private));
        assert_eq!(map.get("d.test"), Some(&AddressSpace::Public));
    }
}
