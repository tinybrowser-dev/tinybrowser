// https://w3c.github.io/webdriver-bidi/#module-network
// https://chromedevtools.github.io/devtools-protocol/tot/Network/
// https://chromedevtools.github.io/devtools-protocol/tot/Fetch/

use rt::SyncMutex;
use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use renderer::FrameId;
use tokio::sync::{broadcast, oneshot};
use url::Url;

pub use net::wildcard_matches;

use crate::actor::TabId;
use crate::automation::AutomationSessionId;
use crate::context::UserContextId;

const NETWORK_EVENT_CAPACITY: usize = 1024;
const MAX_CACHED_BODIES: usize = 64;
pub(crate) const MAX_CACHED_BODY_BYTES: usize = 4 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq, PartialOrd, Ord)]
pub struct NetworkRequestId(u64);

impl NetworkRequestId {
    #[must_use]
    pub const fn new(raw: u64) -> Self {
        Self(raw)
    }

    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }
}

impl fmt::Display for NetworkRequestId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq, PartialOrd, Ord)]
pub struct InterceptId(u64);

impl InterceptId {
    #[must_use]
    pub const fn new(raw: u64) -> Self {
        Self(raw)
    }

    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }
}

impl fmt::Display for InterceptId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "intercept-{}", self.0)
    }
}

// https://w3c.github.io/webdriver-bidi/#type-network-InterceptPhase
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum InterceptPhase {
    BeforeRequestSent,
    ResponseStarted,
    AuthRequired,
}

// https://w3c.github.io/webdriver-bidi/#type-network-AuthCredentials
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthCredentials {
    pub username: String,
    pub password: String,
}

// https://w3c.github.io/webdriver-bidi/#command-network-continueWithAuth
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AuthAction {
    ProvideCredentials(AuthCredentials),
    Default,
    Cancel,
}

// https://w3c.github.io/webdriver-bidi/#type-network-AuthChallenge
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthChallenge {
    pub scheme: String,
    pub realm: String,
}

// https://w3c.github.io/webdriver-bidi/#extract-challenges
#[must_use]
pub fn extract_auth_challenges(
    status: u16,
    headers: &[(String, String)],
) -> Option<Vec<AuthChallenge>> {
    let header_name = match status {
        401 => "www-authenticate",
        407 => "proxy-authenticate",
        _ => return None,
    };
    let mut challenges = Vec::new();
    for (name, value) in headers {
        if name.eq_ignore_ascii_case(header_name) {
            let first = challenges.len();
            parse_challenges(value, &mut challenges, first);
        }
    }
    Some(challenges)
}

// https://www.rfc-editor.org/rfc/rfc9110#name-challenge-and-response
fn parse_challenges(value: &str, out: &mut Vec<AuthChallenge>, first: usize) {
    let mut items = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    let mut escaped = false;
    for ch in value.chars() {
        if in_quotes {
            current.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_quotes = false;
            }
            continue;
        }
        match ch {
            '"' => {
                in_quotes = true;
                current.push(ch);
            }
            ',' => items.push(std::mem::take(&mut current)),
            _ => current.push(ch),
        }
    }
    items.push(current);
    for item in items {
        let item = item.trim_matches([' ', '\t']);
        if item.is_empty() {
            continue;
        }
        let token_end = item.find([' ', '\t', '=']).unwrap_or(item.len());
        let rest = item[token_end..].trim_start_matches([' ', '\t']);
        let param = if rest.starts_with('=') {
            Some(item)
        } else {
            out.push(AuthChallenge {
                scheme: item[..token_end].to_owned(),
                realm: String::new(),
            });
            (!rest.is_empty()).then_some(rest)
        };
        let Some(param) = param else {
            continue;
        };
        let Some((name, raw)) = param.split_once('=') else {
            continue;
        };
        if !name
            .trim_end_matches([' ', '\t'])
            .eq_ignore_ascii_case("realm")
        {
            continue;
        }
        if out.len() > first
            && let Some(challenge) = out.last_mut()
        {
            challenge.realm = unquote(raw.trim_matches([' ', '\t']));
        }
    }
}

fn unquote(raw: &str) -> String {
    let Some(inner) = raw.strip_prefix('"').and_then(|r| r.strip_suffix('"')) else {
        return raw.to_owned();
    };
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            if let Some(next) = chars.next() {
                out.push(next);
            }
        } else {
            out.push(ch);
        }
    }
    out
}

// https://w3c.github.io/webdriver-bidi/#type-network-UrlPattern
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UrlPattern {
    Pattern {
        protocol: Option<String>,
        hostname: Option<String>,
        port: Option<String>,
        pathname: Option<String>,
        search: Option<String>,
    },
    Wildcard(String),
}

impl UrlPattern {
    // https://w3c.github.io/webdriver-bidi/#match-url-pattern
    #[must_use]
    pub fn matches(&self, url: &Url) -> bool {
        match self {
            Self::Pattern {
                protocol,
                hostname,
                port,
                pathname,
                search,
            } => {
                if let Some(proto) = protocol
                    && url.scheme() != proto
                {
                    return false;
                }
                if let Some(host) = hostname
                    && url.host_str().unwrap_or_default() != host
                {
                    return false;
                }
                if let Some(port_pattern) = port {
                    let actual = match url.port() {
                        Some(p) => Some(p.to_string()),
                        None if url.port_or_known_default().is_some() => Some(String::new()),
                        None => None,
                    };
                    if actual.as_deref() != Some(port_pattern.as_str()) {
                        return false;
                    }
                }
                if let Some(path_pattern) = pathname
                    && url.path() != path_pattern
                {
                    return false;
                }
                if let Some(search_pattern) = search
                    && url.query().unwrap_or_default() != search_pattern
                {
                    return false;
                }
                true
            }
            Self::Wildcard(pattern) => wildcard_matches(pattern, url.as_str()),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InterceptScope {
    Global,
    Tabs(Vec<TabId>),
    UserContexts(Vec<UserContextId>),
}

#[derive(Clone, Debug)]
pub struct InterceptRule {
    pub id: InterceptId,
    pub owner: AutomationSessionId,
    pub phases: Vec<InterceptPhase>,
    pub scope: InterceptScope,
    pub patterns: Vec<UrlPattern>,
}

impl InterceptRule {
    fn matches(
        &self,
        phase: InterceptPhase,
        tab: Option<TabId>,
        user_context: &UserContextId,
        url: &Url,
    ) -> bool {
        if !self.phases.contains(&phase) {
            return false;
        }
        match &self.scope {
            InterceptScope::Global => {}
            InterceptScope::Tabs(tabs) => {
                let Some(tab) = tab else {
                    return false;
                };
                if !tabs.contains(&tab) {
                    return false;
                }
            }
            InterceptScope::UserContexts(user_contexts) => {
                if !user_contexts.contains(user_context) {
                    return false;
                }
            }
        }
        if self.patterns.is_empty() {
            return true;
        }
        self.patterns.iter().any(|pattern| pattern.matches(url))
    }
}

// https://chromedevtools.github.io/devtools-protocol/tot/Network/#type-ResourceType
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ResourceType {
    Document,
    Stylesheet,
    Image,
    Font,
    Script,
    Fetch,
    Ping,
    Other,
}

#[derive(Clone, Debug)]
pub(crate) struct RequestMeta {
    pub(crate) request_id: NetworkRequestId,
    pub(crate) tab: Option<TabId>,
    pub(crate) user_context: UserContextId,
    pub(crate) frame: FrameId,
    pub(crate) is_navigation: bool,
    pub(crate) url: Url,
    pub(crate) method: String,
    pub(crate) headers: Vec<(String, String)>,
    pub(crate) cookies: Vec<net::Cookie>,
    pub(crate) resource_type: ResourceType,
    // https://w3c.github.io/webdriver-bidi/#type-network-request-data
    pub(crate) initiator_type: Option<net::RequestInitiator>,
    pub(crate) body_size: Option<u64>,
}

#[derive(Clone, Debug)]
pub(crate) struct ResponseMeta {
    pub(crate) url: Url,
    pub(crate) status: u16,
    pub(crate) status_text: String,
    pub(crate) headers: Vec<(String, String)>,
    pub(crate) mime_type: String,
    pub(crate) from_cache: bool,
}

#[derive(Clone, Debug)]
pub enum NetworkEvent {
    BeforeRequestSent {
        request_id: NetworkRequestId,
        tab: Option<TabId>,
        frame: FrameId,
        is_navigation: bool,
        url: String,
        method: String,
        headers: Vec<(String, String)>,
        request_cookies: Vec<net::Cookie>,
        resource_type: ResourceType,
        initiator_type: Option<net::RequestInitiator>,
        body_size: Option<u64>,
        timestamp_ms: u64,
        is_blocked: bool,
        intercepts: Vec<InterceptId>,
    },
    ResponseStarted {
        request_id: NetworkRequestId,
        tab: Option<TabId>,
        frame: FrameId,
        is_navigation: bool,
        url: String,
        method: String,
        request_headers: Vec<(String, String)>,
        request_cookies: Vec<net::Cookie>,
        resource_type: ResourceType,
        initiator_type: Option<net::RequestInitiator>,
        body_size: Option<u64>,
        status: u16,
        status_text: String,
        headers: Vec<(String, String)>,
        mime_type: String,
        from_cache: bool,
        timestamp_ms: u64,
        is_blocked: bool,
        intercepts: Vec<InterceptId>,
    },
    AuthRequired {
        request_id: NetworkRequestId,
        tab: Option<TabId>,
        frame: FrameId,
        is_navigation: bool,
        url: String,
        method: String,
        request_headers: Vec<(String, String)>,
        request_cookies: Vec<net::Cookie>,
        resource_type: ResourceType,
        initiator_type: Option<net::RequestInitiator>,
        body_size: Option<u64>,
        status: u16,
        status_text: String,
        headers: Vec<(String, String)>,
        mime_type: String,
        challenge: AuthChallenge,
        challenger_origin: String,
        timestamp_ms: u64,
        is_blocked: bool,
        intercepts: Vec<InterceptId>,
    },
    ResponseCompleted {
        request_id: NetworkRequestId,
        tab: Option<TabId>,
        frame: FrameId,
        is_navigation: bool,
        url: String,
        method: String,
        request_headers: Vec<(String, String)>,
        request_cookies: Vec<net::Cookie>,
        resource_type: ResourceType,
        initiator_type: Option<net::RequestInitiator>,
        body_size: Option<u64>,
        status: u16,
        status_text: String,
        headers: Vec<(String, String)>,
        mime_type: String,
        from_cache: bool,
        encoded_data_length: usize,
        timestamp_ms: u64,
    },
    FetchError {
        request_id: NetworkRequestId,
        tab: Option<TabId>,
        frame: FrameId,
        is_navigation: bool,
        url: String,
        method: String,
        request_headers: Vec<(String, String)>,
        request_cookies: Vec<net::Cookie>,
        resource_type: ResourceType,
        initiator_type: Option<net::RequestInitiator>,
        body_size: Option<u64>,
        error_text: String,
        timestamp_ms: u64,
    },
}

#[derive(Clone, Debug)]
pub enum InterceptDecision {
    ContinueRequest {
        url: Option<String>,
        method: Option<String>,
        headers: Option<Vec<(String, String)>>,
        body: Option<Vec<u8>>,
        cookie_header: Option<String>,
    },
    ContinueResponse {
        status: Option<u16>,
        reason_phrase: Option<String>,
        headers: Option<Vec<(String, String)>>,
        cookies: Option<Vec<String>>,
        credentials: Option<AuthCredentials>,
    },
    ProvideResponse {
        status: u16,
        reason_phrase: String,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
    },
    FailRequest,
    ContinueWithAuth(AuthAction),
}

impl InterceptDecision {
    // https://w3c.github.io/webdriver-bidi/#update-the-response
    // https://w3c.github.io/webdriver-bidi/#command-network-failRequest
    // https://w3c.github.io/webdriver-bidi/#command-network-continueWithAuth
    const fn allowed_in(&self, phase: InterceptPhase) -> bool {
        match self {
            Self::ContinueRequest { .. } => matches!(phase, InterceptPhase::BeforeRequestSent),
            Self::ContinueResponse { .. } => !matches!(phase, InterceptPhase::BeforeRequestSent),
            Self::ProvideResponse { .. } => true,
            Self::FailRequest => !matches!(phase, InterceptPhase::AuthRequired),
            Self::ContinueWithAuth(_) => matches!(phase, InterceptPhase::AuthRequired),
        }
    }
}

pub(crate) enum AuthOutcome {
    Deliver,
    Retry(AuthCredentials),
    ProvideResponse {
        status: u16,
        reason_phrase: String,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
    },
}

// https://fetch.spec.whatwg.org/#http-network-or-cache-fetch
#[derive(Clone, Copy)]
pub(crate) struct AuthPromptEligibility {
    pub(crate) include_credentials: bool,
    pub(crate) cors_tainted: bool,
    pub(crate) user_prompts: bool,
}

impl AuthPromptEligibility {
    // https://fetch.spec.whatwg.org/#http-network-or-cache-fetch
    pub(crate) fn for_response(
        origin: &url::Origin,
        credentials: net::cors::CredentialsMode,
        response_url: &Url,
        tainting: net::cors::ResponseType,
        user_prompts: bool,
    ) -> Self {
        Self {
            include_credentials: net::cors::credentials_admitted(
                credentials,
                *origin != web_origin::from_url(response_url),
            ),
            cors_tainted: tainting == net::cors::ResponseType::Cors,
            user_prompts,
        }
    }

    const fn prompts(self) -> bool {
        self.include_credentials && !self.cors_tainted && self.user_prompts
    }
}

// https://w3c.github.io/webdriver-bidi/#update-the-response
fn with_set_cookies(
    headers: Option<Vec<(String, String)>>,
    cookies: Option<Vec<String>>,
    original: &[(String, String)],
) -> Option<Vec<(String, String)>> {
    let Some(cookies) = cookies else {
        return headers;
    };
    let mut list = headers.unwrap_or_else(|| {
        original
            .iter()
            .filter(|(name, _)| !name.eq_ignore_ascii_case("set-cookie"))
            .cloned()
            .collect()
    });
    list.extend(
        cookies
            .into_iter()
            .map(|value| ("Set-Cookie".to_owned(), value)),
    );
    Some(list)
}

pub(crate) enum BeforeRequestAction {
    Proceed,
    Continue {
        url: Option<String>,
        method: Option<String>,
        headers: Option<Vec<(String, String)>>,
        body: Option<Vec<u8>>,
        cookie_header: Option<String>,
    },
    ProvideResponse {
        status: u16,
        reason_phrase: String,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
    },
    Fail,
}

pub(crate) enum ResponseAction {
    Proceed,
    Modify {
        status: Option<u16>,
        reason_phrase: Option<String>,
        headers: Option<Vec<(String, String)>>,
    },
    ProvideResponse {
        status: u16,
        reason_phrase: String,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
    },
    Fail,
}

enum PendingDecision {
    Resolved(InterceptDecision),
    Unblocked,
}

struct PendingIntercept {
    tab: Option<TabId>,
    phase: InterceptPhase,
    intercepts: Vec<(InterceptId, AutomationSessionId)>,
    responder: oneshot::Sender<PendingDecision>,
}

struct PendingGuard<'a> {
    broker: &'a NetworkBroker,
    request_id: NetworkRequestId,
}

impl Drop for PendingGuard<'_> {
    fn drop(&mut self) {
        self.broker.state.lock().pending.remove(&self.request_id);
    }
}

struct CachedBody {
    request_id: NetworkRequestId,
    tab: Option<TabId>,
    bytes: Vec<u8>,
}

#[derive(Default)]
struct BrokerState {
    intercepts: Vec<InterceptRule>,
    pending: HashMap<NetworkRequestId, PendingIntercept>,
    blocked_urls: HashMap<(AutomationSessionId, TabId), Vec<String>>,
    bodies: VecDeque<CachedBody>,
    request_bodies: VecDeque<CachedBody>,
}

impl BrokerState {
    fn drain_unblocked_where(
        &mut self,
        mut remove_entry: impl FnMut(InterceptId, AutomationSessionId) -> bool,
    ) -> Vec<PendingIntercept> {
        let mut unblocked = Vec::new();
        let mut kept = HashMap::new();
        for (req_id, mut pending) in self.pending.drain() {
            pending
                .intercepts
                .retain(|(id, owner)| !remove_entry(*id, *owner));
            if pending.intercepts.is_empty() {
                unblocked.push(pending);
            } else {
                kept.insert(req_id, pending);
            }
        }
        self.pending = kept;
        unblocked
    }
}

fn continue_unblocked(unblocked: Vec<PendingIntercept>) {
    for pending in unblocked {
        let decision = match pending.phase {
            InterceptPhase::BeforeRequestSent => {
                PendingDecision::Resolved(InterceptDecision::ContinueRequest {
                    url: None,
                    method: None,
                    headers: None,
                    body: None,
                    cookie_header: None,
                })
            }
            InterceptPhase::ResponseStarted => {
                PendingDecision::Resolved(InterceptDecision::ContinueResponse {
                    status: None,
                    reason_phrase: None,
                    headers: None,
                    cookies: None,
                    credentials: None,
                })
            }
            InterceptPhase::AuthRequired => PendingDecision::Unblocked,
        };
        let _ = pending.responder.send(decision);
    }
}

pub struct NetworkBroker {
    next_request: AtomicU64,
    next_intercept: AtomicU64,
    state: SyncMutex<BrokerState>,
    events: broadcast::Sender<NetworkEvent>,
}

impl Default for NetworkBroker {
    fn default() -> Self {
        Self::new()
    }
}

impl NetworkBroker {
    #[must_use]
    pub fn new() -> Self {
        let (events, _) = broadcast::channel(NETWORK_EVENT_CAPACITY);
        Self {
            next_request: AtomicU64::new(1),
            next_intercept: AtomicU64::new(1),
            state: SyncMutex::new(BrokerState::default()),
            events,
        }
    }

    #[must_use]
    pub fn subscribe(&self) -> broadcast::Receiver<NetworkEvent> {
        self.events.subscribe()
    }

    #[must_use]
    pub fn next_request_id(&self) -> NetworkRequestId {
        NetworkRequestId(self.next_request.fetch_add(1, Ordering::Relaxed))
    }

    #[must_use]
    pub fn is_active(&self) -> bool {
        if self.events.receiver_count() > 0 {
            return true;
        }
        let state = self.state.lock();
        !state.intercepts.is_empty() || !state.blocked_urls.is_empty()
    }

    pub fn add_intercept(
        &self,
        owner: AutomationSessionId,
        phases: Vec<InterceptPhase>,
        scope: InterceptScope,
        patterns: Vec<UrlPattern>,
    ) -> InterceptId {
        let id = InterceptId(self.next_intercept.fetch_add(1, Ordering::Relaxed));
        self.state.lock().intercepts.push(InterceptRule {
            id,
            owner,
            phases,
            scope,
            patterns,
        });
        id
    }

    pub fn remove_intercept(&self, owner: AutomationSessionId, id: InterceptId) -> bool {
        let (removed, unblocked) = {
            let mut state = self.state.lock();
            let before = state.intercepts.len();
            state
                .intercepts
                .retain(|rule| !(rule.id == id && rule.owner == owner));
            let removed = state.intercepts.len() < before;
            let unblocked = if removed {
                state.drain_unblocked_where(|item_id, item_owner| {
                    item_id == id && item_owner == owner
                })
            } else {
                Vec::new()
            };
            (removed, unblocked)
        };
        continue_unblocked(unblocked);
        removed
    }

    pub fn clear_owner_intercepts(&self, owner: AutomationSessionId) {
        let unblocked = {
            let mut state = self.state.lock();
            state.intercepts.retain(|rule| rule.owner != owner);
            state.drain_unblocked_where(|_, item_owner| item_owner == owner)
        };
        continue_unblocked(unblocked);
    }

    pub fn clear_owner_tab(&self, owner: AutomationSessionId, tab: TabId) {
        let unblocked = {
            let mut state = self.state.lock();
            state.blocked_urls.remove(&(owner, tab));
            let mut removed_ids = Vec::new();
            state.intercepts.retain(|rule| {
                let drop_rule = rule.owner == owner
                    && matches!(&rule.scope, InterceptScope::Tabs(tabs) if tabs.len() == 1 && tabs[0] == tab);
                if drop_rule {
                    removed_ids.push(rule.id);
                    false
                } else {
                    true
                }
            });
            if removed_ids.is_empty() {
                Vec::new()
            } else {
                state.drain_unblocked_where(|item_id, item_owner| {
                    item_owner == owner && removed_ids.contains(&item_id)
                })
            }
        };
        continue_unblocked(unblocked);
    }

    pub fn clear_owner(&self, owner: AutomationSessionId) {
        let unblocked = {
            let mut state = self.state.lock();
            state.intercepts.retain(|rule| rule.owner != owner);
            state
                .blocked_urls
                .retain(|(rule_owner, _), _| *rule_owner != owner);
            state.drain_unblocked_where(|_, item_owner| item_owner == owner)
        };
        continue_unblocked(unblocked);
    }

    pub fn set_blocked_urls(&self, owner: AutomationSessionId, tab: TabId, patterns: Vec<String>) {
        let mut state = self.state.lock();
        if patterns.is_empty() {
            state.blocked_urls.remove(&(owner, tab));
        } else {
            state.blocked_urls.insert((owner, tab), patterns);
        }
    }

    #[must_use]
    pub fn is_blocked_url(&self, tab: Option<TabId>, url: &str) -> bool {
        let Some(tab) = tab else {
            return false;
        };
        let state = self.state.lock();
        state.blocked_urls.iter().any(|((_, rule_tab), patterns)| {
            *rule_tab == tab
                && patterns
                    .iter()
                    .any(|pattern| wildcard_matches(pattern, url))
        })
    }

    pub fn pending_intercept_phase(
        &self,
        owner: AutomationSessionId,
        request_id: NetworkRequestId,
    ) -> Result<InterceptPhase, InterceptResolveError> {
        let state = self.state.lock();
        owned_pending_phase(&state, owner, request_id)
    }

    pub fn resolve_intercept(
        &self,
        owner: AutomationSessionId,
        request_id: NetworkRequestId,
        decision: InterceptDecision,
    ) -> Result<(), InterceptResolveError> {
        let mut state = self.state.lock();
        let phase = owned_pending_phase(&state, owner, request_id)?;
        if !decision.allowed_in(phase) {
            return Err(InterceptResolveError::WrongPhase);
        }
        if let Some(pending) = state.pending.remove(&request_id) {
            let _ = pending.responder.send(PendingDecision::Resolved(decision));
        }
        Ok(())
    }

    #[must_use]
    pub fn response_body_with_tab(
        &self,
        request_id: NetworkRequestId,
    ) -> Option<(Option<TabId>, Vec<u8>)> {
        let state = self.state.lock();
        state
            .bodies
            .iter()
            .find(|entry| entry.request_id == request_id)
            .map(|entry| (entry.tab, entry.bytes.clone()))
    }

    pub fn record_body(&self, request_id: NetworkRequestId, tab: Option<TabId>, body: &[u8]) {
        if self.events.receiver_count() == 0 || body.len() > MAX_CACHED_BODY_BYTES {
            return;
        }
        let mut state = self.state.lock();
        if state.bodies.len() >= MAX_CACHED_BODIES {
            state.bodies.pop_front();
        }
        state.bodies.push_back(CachedBody {
            request_id,
            tab,
            bytes: body.to_vec(),
        });
    }

    // https://w3c.github.io/webdriver-bidi/#command-network-getData
    pub fn record_request_body(
        &self,
        request_id: NetworkRequestId,
        tab: Option<TabId>,
        request: &net::DialRequest,
    ) {
        if self.events.receiver_count() == 0
            || !request.has_body()
            || request.body.len() > MAX_CACHED_BODY_BYTES
        {
            return;
        }
        let mut state = self.state.lock();
        if state.request_bodies.len() >= MAX_CACHED_BODIES {
            state.request_bodies.pop_front();
        }
        state
            .request_bodies
            .retain(|entry| entry.request_id != request_id);
        state.request_bodies.push_back(CachedBody {
            request_id,
            tab,
            bytes: request.body.clone(),
        });
    }

    // https://w3c.github.io/webdriver-bidi/#command-network-getData
    pub fn request_body_with_tab(
        &self,
        request_id: NetworkRequestId,
    ) -> Option<(Option<TabId>, Vec<u8>)> {
        let state = self.state.lock();
        state
            .request_bodies
            .iter()
            .find(|entry| entry.request_id == request_id)
            .map(|entry| (entry.tab, entry.bytes.clone()))
    }

    pub fn clear_tab(&self, tab: TabId) {
        let removed: Vec<PendingIntercept> = {
            let mut state = self.state.lock();
            state
                .blocked_urls
                .retain(|(_, rule_tab), _| *rule_tab != tab);
            let mut removed = Vec::new();
            let mut kept = HashMap::new();
            for (key, pending) in state.pending.drain() {
                if pending.tab == Some(tab) {
                    removed.push(pending);
                } else {
                    kept.insert(key, pending);
                }
            }
            state.pending = kept;
            removed
        };
        for pending in removed {
            let decision = match pending.phase {
                // https://fetch.spec.whatwg.org/#http-network-or-cache-fetch
                InterceptPhase::AuthRequired => PendingDecision::Unblocked,
                InterceptPhase::BeforeRequestSent | InterceptPhase::ResponseStarted => {
                    PendingDecision::Resolved(InterceptDecision::FailRequest)
                }
            };
            let _ = pending.responder.send(decision);
        }
    }

    pub(crate) fn emit_before_request_unblocked(&self, meta: &RequestMeta) {
        let _ = self.events.send(NetworkEvent::BeforeRequestSent {
            request_id: meta.request_id,
            tab: meta.tab,
            frame: meta.frame,
            is_navigation: meta.is_navigation,
            url: meta.url.to_string(),
            method: meta.method.clone(),
            headers: meta.headers.clone(),
            request_cookies: meta.cookies.clone(),
            resource_type: meta.resource_type,
            initiator_type: meta.initiator_type,
            body_size: meta.body_size,
            timestamp_ms: now_millis(),
            is_blocked: false,
            intercepts: Vec::new(),
        });
    }

    pub(crate) async fn before_request_sent(&self, meta: &RequestMeta) -> BeforeRequestAction {
        let (matching, rx) = {
            let mut state = self.state.lock();
            let matched_rules: Vec<(InterceptId, AutomationSessionId)> = state
                .intercepts
                .iter()
                .filter(|rule| {
                    rule.matches(
                        InterceptPhase::BeforeRequestSent,
                        meta.tab,
                        &meta.user_context,
                        &meta.url,
                    )
                })
                .map(|rule| (rule.id, rule.owner))
                .collect();
            let matching: Vec<InterceptId> = matched_rules.iter().map(|(id, _)| *id).collect();
            let rx = if matched_rules.is_empty() {
                None
            } else {
                let (tx, rx) = oneshot::channel();
                state.pending.insert(
                    meta.request_id,
                    PendingIntercept {
                        tab: meta.tab,
                        phase: InterceptPhase::BeforeRequestSent,
                        intercepts: matched_rules,
                        responder: tx,
                    },
                );
                Some(rx)
            };
            (matching, rx)
        };
        let is_blocked = !matching.is_empty();
        let _guard = rx.as_ref().map(|_| PendingGuard {
            broker: self,
            request_id: meta.request_id,
        });
        let _ = self.events.send(NetworkEvent::BeforeRequestSent {
            request_id: meta.request_id,
            tab: meta.tab,
            frame: meta.frame,
            is_navigation: meta.is_navigation,
            url: meta.url.to_string(),
            method: meta.method.clone(),
            headers: meta.headers.clone(),
            request_cookies: meta.cookies.clone(),
            resource_type: meta.resource_type,
            initiator_type: meta.initiator_type,
            body_size: meta.body_size,
            timestamp_ms: now_millis(),
            is_blocked,
            intercepts: matching,
        });
        let Some(rx) = rx else {
            return BeforeRequestAction::Proceed;
        };
        match rx.await {
            Ok(PendingDecision::Resolved(InterceptDecision::ContinueRequest {
                url,
                method,
                headers,
                body,
                cookie_header,
            })) => BeforeRequestAction::Continue {
                url,
                method,
                headers,
                body,
                cookie_header,
            },
            Ok(PendingDecision::Resolved(InterceptDecision::ProvideResponse {
                status,
                reason_phrase,
                headers,
                body,
            })) => BeforeRequestAction::ProvideResponse {
                status,
                reason_phrase,
                headers,
                body,
            },
            Ok(PendingDecision::Resolved(InterceptDecision::FailRequest)) => {
                BeforeRequestAction::Fail
            }
            Ok(
                PendingDecision::Resolved(
                    InterceptDecision::ContinueResponse { .. }
                    | InterceptDecision::ContinueWithAuth(_),
                )
                | PendingDecision::Unblocked,
            )
            | Err(_) => BeforeRequestAction::Proceed,
        }
    }

    pub(crate) fn emit_response_started_unblocked(&self, req: &RequestMeta, resp: &ResponseMeta) {
        let _ = self.events.send(NetworkEvent::ResponseStarted {
            request_id: req.request_id,
            tab: req.tab,
            frame: req.frame,
            is_navigation: req.is_navigation,
            url: resp.url.to_string(),
            method: req.method.clone(),
            request_headers: req.headers.clone(),
            request_cookies: req.cookies.clone(),
            resource_type: req.resource_type,
            initiator_type: req.initiator_type,
            body_size: req.body_size,
            status: resp.status,
            status_text: resp.status_text.clone(),
            headers: resp.headers.clone(),
            mime_type: resp.mime_type.clone(),
            from_cache: resp.from_cache,
            timestamp_ms: now_millis(),
            is_blocked: false,
            intercepts: Vec::new(),
        });
    }

    pub(crate) async fn response_started(
        &self,
        req: &RequestMeta,
        resp: &ResponseMeta,
    ) -> ResponseAction {
        let (matching, rx) = {
            let mut state = self.state.lock();
            let matched_rules: Vec<(InterceptId, AutomationSessionId)> = state
                .intercepts
                .iter()
                .filter(|rule| {
                    rule.matches(
                        InterceptPhase::ResponseStarted,
                        req.tab,
                        &req.user_context,
                        &resp.url,
                    )
                })
                .map(|rule| (rule.id, rule.owner))
                .collect();
            let matching: Vec<InterceptId> = matched_rules.iter().map(|(id, _)| *id).collect();
            let rx = if matched_rules.is_empty() {
                None
            } else {
                let (tx, rx) = oneshot::channel();
                state.pending.insert(
                    req.request_id,
                    PendingIntercept {
                        tab: req.tab,
                        phase: InterceptPhase::ResponseStarted,
                        intercepts: matched_rules,
                        responder: tx,
                    },
                );
                Some(rx)
            };
            (matching, rx)
        };
        let is_blocked = !matching.is_empty();
        let _guard = rx.as_ref().map(|_| PendingGuard {
            broker: self,
            request_id: req.request_id,
        });
        let _ = self.events.send(NetworkEvent::ResponseStarted {
            request_id: req.request_id,
            tab: req.tab,
            frame: req.frame,
            is_navigation: req.is_navigation,
            url: resp.url.to_string(),
            method: req.method.clone(),
            request_headers: req.headers.clone(),
            request_cookies: req.cookies.clone(),
            resource_type: req.resource_type,
            initiator_type: req.initiator_type,
            body_size: req.body_size,
            status: resp.status,
            status_text: resp.status_text.clone(),
            headers: resp.headers.clone(),
            mime_type: resp.mime_type.clone(),
            from_cache: resp.from_cache,
            timestamp_ms: now_millis(),
            is_blocked,
            intercepts: matching,
        });
        let Some(rx) = rx else {
            return ResponseAction::Proceed;
        };
        match rx.await {
            Ok(PendingDecision::Resolved(InterceptDecision::ContinueResponse {
                status,
                reason_phrase,
                headers,
                cookies,
                ..
            })) => ResponseAction::Modify {
                status,
                reason_phrase,
                headers: with_set_cookies(headers, cookies, &resp.headers),
            },
            Ok(PendingDecision::Resolved(InterceptDecision::ProvideResponse {
                status,
                reason_phrase,
                headers,
                body,
            })) => ResponseAction::ProvideResponse {
                status,
                reason_phrase,
                headers,
                body,
            },
            Ok(PendingDecision::Resolved(InterceptDecision::FailRequest)) => ResponseAction::Fail,
            Ok(
                PendingDecision::Resolved(
                    InterceptDecision::ContinueRequest { .. }
                    | InterceptDecision::ContinueWithAuth(_),
                )
                | PendingDecision::Unblocked,
            )
            | Err(_) => ResponseAction::Proceed,
        }
    }

    fn block_for_auth(
        &self,
        req: &RequestMeta,
        url: &Url,
    ) -> (Vec<InterceptId>, Option<oneshot::Receiver<PendingDecision>>) {
        let mut state = self.state.lock();
        let matched_rules: Vec<(InterceptId, AutomationSessionId)> = state
            .intercepts
            .iter()
            .filter(|rule| {
                rule.matches(
                    InterceptPhase::AuthRequired,
                    req.tab,
                    &req.user_context,
                    url,
                )
            })
            .map(|rule| (rule.id, rule.owner))
            .collect();
        let matching: Vec<InterceptId> = matched_rules.iter().map(|(id, _)| *id).collect();
        if matched_rules.is_empty() {
            return (matching, None);
        }
        let (tx, rx) = oneshot::channel();
        state.pending.insert(
            req.request_id,
            PendingIntercept {
                tab: req.tab,
                phase: InterceptPhase::AuthRequired,
                intercepts: matched_rules,
                responder: tx,
            },
        );
        (matching, Some(rx))
    }

    // https://w3c.github.io/webdriver-bidi/#webdriver-bidi-auth-required
    pub(crate) async fn auth_required(
        &self,
        req: &RequestMeta,
        resp: &ResponseMeta,
        eligibility: AuthPromptEligibility,
    ) -> AuthOutcome {
        // https://fetch.spec.whatwg.org/#http-network-or-cache-fetch
        if resp.status != 401 || !eligibility.prompts() {
            return AuthOutcome::Deliver;
        }
        let Some(challenge) = extract_auth_challenges(resp.status, &resp.headers)
            .and_then(|challenges| challenges.into_iter().next())
        else {
            return AuthOutcome::Deliver;
        };
        loop {
            let (matching, rx) = self.block_for_auth(req, &resp.url);
            let is_blocked = !matching.is_empty();
            let _guard = rx.as_ref().map(|_| PendingGuard {
                broker: self,
                request_id: req.request_id,
            });
            let _ = self.events.send(NetworkEvent::AuthRequired {
                request_id: req.request_id,
                tab: req.tab,
                frame: req.frame,
                is_navigation: req.is_navigation,
                url: resp.url.to_string(),
                method: req.method.clone(),
                request_headers: req.headers.clone(),
                request_cookies: req.cookies.clone(),
                resource_type: req.resource_type,
                initiator_type: req.initiator_type,
                body_size: req.body_size,
                status: resp.status,
                status_text: resp.status_text.clone(),
                headers: resp.headers.clone(),
                mime_type: resp.mime_type.clone(),
                challenge: challenge.clone(),
                challenger_origin: resp.url.origin().ascii_serialization(),
                timestamp_ms: now_millis(),
                is_blocked,
                intercepts: matching,
            });
            // https://fetch.spec.whatwg.org/#http-network-or-cache-fetch
            let Some(rx) = rx else {
                return AuthOutcome::Deliver;
            };
            match rx.await {
                Ok(PendingDecision::Resolved(
                    InterceptDecision::ContinueWithAuth(AuthAction::ProvideCredentials(
                        credentials,
                    ))
                    | InterceptDecision::ContinueResponse {
                        credentials: Some(credentials),
                        ..
                    },
                )) => return AuthOutcome::Retry(credentials),
                // https://fetch.spec.whatwg.org/#http-network-or-cache-fetch — UA-defined: "default" re-prompts, so matching intercepts block the challenge again
                Ok(PendingDecision::Resolved(
                    InterceptDecision::ContinueWithAuth(AuthAction::Default)
                    | InterceptDecision::ContinueResponse {
                        credentials: None, ..
                    },
                )) => {}
                Ok(PendingDecision::Resolved(InterceptDecision::ProvideResponse {
                    status,
                    reason_phrase,
                    headers,
                    body,
                })) => {
                    return AuthOutcome::ProvideResponse {
                        status,
                        reason_phrase,
                        headers,
                        body,
                    };
                }
                Ok(
                    PendingDecision::Resolved(
                        InterceptDecision::ContinueWithAuth(AuthAction::Cancel)
                        | InterceptDecision::ContinueRequest { .. }
                        | InterceptDecision::FailRequest,
                    )
                    | PendingDecision::Unblocked,
                )
                | Err(_) => return AuthOutcome::Deliver,
            }
        }
    }

    pub(crate) fn response_completed(
        &self,
        req: &RequestMeta,
        resp: &ResponseMeta,
        encoded_data_length: usize,
    ) {
        let _ = self.events.send(NetworkEvent::ResponseCompleted {
            request_id: req.request_id,
            tab: req.tab,
            frame: req.frame,
            is_navigation: req.is_navigation,
            url: resp.url.to_string(),
            method: req.method.clone(),
            request_headers: req.headers.clone(),
            request_cookies: req.cookies.clone(),
            resource_type: req.resource_type,
            initiator_type: req.initiator_type,
            body_size: req.body_size,
            status: resp.status,
            status_text: resp.status_text.clone(),
            headers: resp.headers.clone(),
            mime_type: resp.mime_type.clone(),
            from_cache: resp.from_cache,
            encoded_data_length,
            timestamp_ms: now_millis(),
        });
    }

    pub(crate) fn fetch_error(&self, req: &RequestMeta, url: &Url, error_text: &str) {
        let _ = self.events.send(NetworkEvent::FetchError {
            request_id: req.request_id,
            tab: req.tab,
            frame: req.frame,
            is_navigation: req.is_navigation,
            url: url.to_string(),
            method: req.method.clone(),
            request_headers: req.headers.clone(),
            request_cookies: req.cookies.clone(),
            resource_type: req.resource_type,
            initiator_type: req.initiator_type,
            body_size: req.body_size,
            error_text: error_text.to_owned(),
            timestamp_ms: now_millis(),
        });
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InterceptResolveError {
    NotFound,
    NotOwned,
    WrongPhase,
}

fn owned_pending_phase(
    state: &BrokerState,
    owner: AutomationSessionId,
    request_id: NetworkRequestId,
) -> Result<InterceptPhase, InterceptResolveError> {
    let Some(pending) = state.pending.get(&request_id) else {
        return Err(InterceptResolveError::NotFound);
    };
    if !pending
        .intercepts
        .iter()
        .any(|(_, rule_owner)| *rule_owner == owner)
    {
        return Err(InterceptResolveError::NotOwned);
    }
    Ok(pending.phase)
}

#[must_use]
pub fn now_millis() -> u64 {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    u64::try_from(millis).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    // https://w3c.github.io/webdriver-bidi/#command-network-getData
    #[test]
    fn request_bodies_are_cached_only_when_the_request_has_one() {
        let broker = NetworkBroker::new();
        let _events = broker.subscribe();
        let url = Url::parse("http://example.test/upload").expect("url");
        let origin = url.origin();
        let policy = renderer::RequestPolicy::Fetch(renderer::CorsRequest {
            mode: renderer::CorsMode::Cors,
            credentials: net::cors::CredentialsMode::Omit,
            redirect: net::cors::RedirectMode::Follow,
        });
        let mut request = net::DialRequest::new(policy, &url, &origin);
        let id = NetworkRequestId::new(1);
        broker.record_request_body(id, None, &request);
        assert_eq!(
            broker.request_body_with_tab(id),
            None,
            "a request without a body has no request data"
        );
        request.body_len = Some(11);
        request.body = b"hello=world".to_vec();
        broker.record_request_body(id, None, &request);
        assert_eq!(
            broker.request_body_with_tab(id),
            Some((None, b"hello=world".to_vec()))
        );
        request.body = b"second".to_vec();
        broker.record_request_body(id, None, &request);
        assert_eq!(
            broker.request_body_with_tab(id),
            Some((None, b"second".to_vec())),
            "recording the same request again replaces its body"
        );
    }

    fn meta(id: u64, tab: TabId, user_context: UserContextId, url: &str) -> RequestMeta {
        RequestMeta {
            request_id: NetworkRequestId::new(id),
            tab: Some(tab),
            user_context,
            frame: FrameId::MAIN,
            is_navigation: false,
            url: Url::parse(url).expect("url"),
            method: "GET".to_owned(),
            headers: Vec::new(),
            cookies: Vec::new(),
            resource_type: ResourceType::Fetch,
            initiator_type: None,
            body_size: None,
        }
    }

    #[test]
    fn empty_port_pattern_matches_only_the_default_port() {
        let any_default = UrlPattern::Pattern {
            protocol: None,
            hostname: None,
            port: Some(String::new()),
            pathname: None,
            search: None,
        };
        assert!(any_default.matches(&Url::parse("https://example.test:443/").expect("url")));
        assert!(!any_default.matches(&Url::parse("https://example.test:8443/").expect("url")));
        assert!(!any_default.matches(&Url::parse("foo://example.test/").expect("url")));
    }

    #[test]
    fn an_explicit_port_pattern_matches_only_that_port() {
        let port_80 = UrlPattern::Pattern {
            protocol: None,
            hostname: Some("example.test".to_owned()),
            port: Some("80".to_owned()),
            pathname: None,
            search: None,
        };
        assert!(port_80.matches(&Url::parse("https://example.test:80/").expect("url")));
        assert!(!port_80.matches(&Url::parse("https://example.test:443/").expect("url")));
    }

    #[test]
    fn set_cookies_replace_received_set_cookie_headers_unless_headers_given() {
        let received = vec![
            ("Content-Type".to_owned(), "text/html".to_owned()),
            ("Set-Cookie".to_owned(), "old=1".to_owned()),
        ];
        let cookie = || Some(vec!["new=2;Path=/".to_owned()]);
        assert_eq!(
            with_set_cookies(None, cookie(), &received),
            Some(vec![
                ("Content-Type".to_owned(), "text/html".to_owned()),
                ("Set-Cookie".to_owned(), "new=2;Path=/".to_owned()),
            ])
        );
        let given = vec![("Set-Cookie".to_owned(), "kept=3".to_owned())];
        assert_eq!(
            with_set_cookies(Some(given), cookie(), &received),
            Some(vec![
                ("Set-Cookie".to_owned(), "kept=3".to_owned()),
                ("Set-Cookie".to_owned(), "new=2;Path=/".to_owned()),
            ])
        );
        assert_eq!(with_set_cookies(None, None, &received), None);
    }

    #[tokio::test]
    async fn resolve_intercept_rejects_non_owner_and_user_context_scope_matches_dynamically() {
        let broker = std::sync::Arc::new(NetworkBroker::new());
        let owner_a = AutomationSessionId::new(1);
        let owner_b = AutomationSessionId::new(2);
        let uc_a = UserContextId::parse("user-context-a").expect("uc a");
        let uc_b = UserContextId::parse("user-context-b").expect("uc b");

        broker.add_intercept(
            owner_a,
            vec![InterceptPhase::BeforeRequestSent],
            InterceptScope::UserContexts(vec![uc_a.clone()]),
            vec![UrlPattern::Wildcard("*".to_owned())],
        );

        let unblocked = broker
            .before_request_sent(&meta(1, TabId::new(2), uc_b, "http://example.test/b"))
            .await;
        assert!(matches!(unblocked, BeforeRequestAction::Proceed));

        let broker_task = std::sync::Arc::clone(&broker);
        let request = meta(2, TabId::new(1), uc_a, "http://example.test/a");
        let pending = rt::spawn(async move { broker_task.before_request_sent(&request).await });

        tokio::task::yield_now().await;
        assert_eq!(
            broker.resolve_intercept(
                owner_b,
                NetworkRequestId::new(2),
                InterceptDecision::FailRequest,
            ),
            Err(InterceptResolveError::NotOwned)
        );
        assert_eq!(
            broker.resolve_intercept(
                owner_a,
                NetworkRequestId::new(2),
                InterceptDecision::FailRequest,
            ),
            Ok(())
        );
        let outcome = pending.await.expect("join");
        assert!(matches!(outcome, BeforeRequestAction::Fail));
    }

    #[tokio::test]
    async fn clear_owner_unblocks_pending_intercepts_and_removes_blocked_urls() {
        let broker = std::sync::Arc::new(NetworkBroker::new());
        let owner = AutomationSessionId::new(7);
        let tab = TabId::new(3);
        let uc = UserContextId::default_context();

        broker.set_blocked_urls(owner, tab, vec!["*blocked*".to_owned()]);
        assert!(broker.is_blocked_url(Some(tab), "http://example.test/blocked"));

        broker.add_intercept(
            owner,
            vec![InterceptPhase::BeforeRequestSent],
            InterceptScope::Tabs(vec![tab]),
            vec![UrlPattern::Wildcard("*".to_owned())],
        );

        let broker_task = std::sync::Arc::clone(&broker);
        let request = meta(10, tab, uc, "http://example.test/ok");
        let pending = rt::spawn(async move { broker_task.before_request_sent(&request).await });
        tokio::task::yield_now().await;

        broker.clear_owner(owner);
        assert!(!broker.is_blocked_url(Some(tab), "http://example.test/blocked"));
        let outcome = pending.await.expect("join");
        assert!(matches!(outcome, BeforeRequestAction::Continue { .. }));
    }

    fn challenge(scheme: &str, realm: &str) -> AuthChallenge {
        AuthChallenge {
            scheme: scheme.to_owned(),
            realm: realm.to_owned(),
        }
    }

    #[test]
    fn extract_auth_challenges_parses_rfc9110_challenges() {
        let headers = vec![
            (
                "WWW-Authenticate".to_owned(),
                r#"Basic realm="a, \"b\"", charset="UTF-8", Digest realm=bar, nonce="x""#
                    .to_owned(),
            ),
            ("www-authenticate".to_owned(), "Negotiate abc==".to_owned()),
            (
                "Proxy-Authenticate".to_owned(),
                "Basic realm=proxy".to_owned(),
            ),
        ];
        assert_eq!(
            extract_auth_challenges(401, &headers),
            Some(vec![
                challenge("Basic", "a, \"b\""),
                challenge("Digest", "bar"),
                challenge("Negotiate", ""),
            ])
        );
        assert_eq!(
            extract_auth_challenges(407, &headers),
            Some(vec![challenge("Basic", "proxy")])
        );
        assert_eq!(extract_auth_challenges(200, &headers), None);
        assert_eq!(extract_auth_challenges(401, &[]), Some(Vec::new()));
    }

    #[test]
    fn a_header_that_starts_with_realm_does_not_borrow_the_previous_challenge() {
        let headers = vec![
            (
                "WWW-Authenticate".to_owned(),
                r#"Basic realm="first""#.to_owned(),
            ),
            (
                "WWW-Authenticate".to_owned(),
                r#"realm="wrong", Digest realm="second""#.to_owned(),
            ),
        ];
        assert_eq!(
            extract_auth_challenges(401, &headers),
            Some(vec![
                challenge("Basic", "first"),
                challenge("Digest", "second"),
            ])
        );
    }

    fn unauthorized(url: &str) -> ResponseMeta {
        ResponseMeta {
            url: Url::parse(url).expect("url"),
            status: 401,
            status_text: "Unauthorized".to_owned(),
            headers: vec![(
                "WWW-Authenticate".to_owned(),
                r#"Basic realm="test""#.to_owned(),
            )],
            mime_type: "text/plain".to_owned(),
            from_cache: false,
        }
    }

    fn eligible() -> AuthPromptEligibility {
        AuthPromptEligibility {
            include_credentials: true,
            cors_tainted: false,
            user_prompts: true,
        }
    }

    #[tokio::test]
    async fn auth_required_blocks_until_continue_with_auth() {
        let broker = std::sync::Arc::new(NetworkBroker::new());
        let owner = AutomationSessionId::new(1);
        let tab = TabId::new(1);
        let url = "http://example.test/auth";
        broker.add_intercept(
            owner,
            vec![InterceptPhase::AuthRequired],
            InterceptScope::Global,
            Vec::new(),
        );
        let mut events = broker.subscribe();

        let broker_task = std::sync::Arc::clone(&broker);
        let request = meta(5, tab, UserContextId::default_context(), url);
        let pending = rt::spawn(async move {
            broker_task
                .auth_required(&request, &unauthorized(url), eligible())
                .await
        });
        let Ok(NetworkEvent::AuthRequired { is_blocked, .. }) = events.recv().await else {
            panic!("expected authRequired");
        };
        assert!(is_blocked);

        let id = NetworkRequestId::new(5);
        assert_eq!(
            broker.resolve_intercept(owner, id, InterceptDecision::FailRequest),
            Err(InterceptResolveError::WrongPhase)
        );
        // https://fetch.spec.whatwg.org/#http-network-or-cache-fetch — UA-defined: "default" re-prompts, so matching intercepts block the challenge again
        assert_eq!(
            broker.resolve_intercept(
                owner,
                id,
                InterceptDecision::ContinueWithAuth(AuthAction::Default)
            ),
            Ok(())
        );
        let Ok(NetworkEvent::AuthRequired { is_blocked, .. }) = events.recv().await else {
            panic!("expected a second authRequired");
        };
        assert!(is_blocked);
        let credentials = AuthCredentials {
            username: "user".to_owned(),
            password: "password".to_owned(),
        };
        assert_eq!(
            broker.resolve_intercept(
                owner,
                id,
                InterceptDecision::ContinueWithAuth(AuthAction::ProvideCredentials(
                    credentials.clone()
                )),
            ),
            Ok(())
        );
        let outcome = pending.await.expect("join");
        assert!(matches!(outcome, AuthOutcome::Retry(c) if c == credentials));
        assert_eq!(
            broker.resolve_intercept(
                owner,
                id,
                InterceptDecision::ContinueWithAuth(AuthAction::Cancel)
            ),
            Err(InterceptResolveError::NotFound)
        );
    }

    #[tokio::test]
    async fn auth_required_without_intercept_delivers_the_response() {
        let broker = NetworkBroker::new();
        let mut events = broker.subscribe();
        let url = "http://example.test/auth";
        let request = meta(6, TabId::new(1), UserContextId::default_context(), url);
        let outcome = broker
            .auth_required(&request, &unauthorized(url), eligible())
            .await;
        assert!(matches!(outcome, AuthOutcome::Deliver));
        assert!(matches!(
            events.try_recv(),
            Ok(NetworkEvent::AuthRequired {
                is_blocked: false,
                ..
            })
        ));

        let mut plain = unauthorized(url);
        plain.headers.clear();
        let outcome = broker.auth_required(&request, &plain, eligible()).await;
        assert!(matches!(outcome, AuthOutcome::Deliver));
        assert!(events.try_recv().is_err());
    }

    #[tokio::test]
    async fn auth_required_does_not_prompt_when_credentials_are_omitted() {
        let broker = NetworkBroker::new();
        let mut events = broker.subscribe();
        let url = "http://example.test/auth";
        let request = meta(7, TabId::new(1), UserContextId::default_context(), url);
        let omitted = AuthPromptEligibility {
            include_credentials: false,
            ..eligible()
        };
        let outcome = broker
            .auth_required(&request, &unauthorized(url), omitted)
            .await;
        assert!(matches!(outcome, AuthOutcome::Deliver));
        assert!(events.try_recv().is_err());
    }

    #[tokio::test]
    async fn auth_required_does_not_prompt_for_workers_or_cors_responses() {
        let url = "http://example.test/auth";
        let request = meta(9, TabId::new(1), UserContextId::default_context(), url);
        let ineligible = [
            AuthPromptEligibility {
                user_prompts: false,
                ..eligible()
            },
            AuthPromptEligibility {
                cors_tainted: true,
                ..eligible()
            },
        ];
        for eligibility in ineligible {
            let broker = NetworkBroker::new();
            let mut events = broker.subscribe();
            let outcome = broker
                .auth_required(&request, &unauthorized(url), eligibility)
                .await;
            assert!(matches!(outcome, AuthOutcome::Deliver));
            assert!(events.try_recv().is_err());
        }
    }

    #[tokio::test]
    async fn removing_the_intercept_delivers_without_a_second_auth_required() {
        let broker = std::sync::Arc::new(NetworkBroker::new());
        let owner = AutomationSessionId::new(1);
        let url = "http://example.test/auth";
        let intercept = broker.add_intercept(
            owner,
            vec![InterceptPhase::AuthRequired],
            InterceptScope::Global,
            Vec::new(),
        );
        let mut events = broker.subscribe();

        let broker_task = std::sync::Arc::clone(&broker);
        let request = meta(8, TabId::new(1), UserContextId::default_context(), url);
        let pending = rt::spawn(async move {
            broker_task
                .auth_required(&request, &unauthorized(url), eligible())
                .await
        });
        let Ok(NetworkEvent::AuthRequired { is_blocked, .. }) = events.recv().await else {
            panic!("expected authRequired");
        };
        assert!(is_blocked);

        assert!(broker.remove_intercept(owner, intercept));
        let outcome = pending.await.expect("join");
        assert!(matches!(outcome, AuthOutcome::Deliver));
        assert!(events.try_recv().is_err());
    }
}
