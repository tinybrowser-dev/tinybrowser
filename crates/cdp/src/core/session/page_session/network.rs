use std::collections::{HashMap, VecDeque};
use std::num::NonZeroUsize;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use browser::{InterceptId, NavigationId, NetworkEvent, NetworkRequestId};
use cdp_protocol as protocol;
use serde_json::Value;

use super::PageState;
use crate::core::dispatch::byte_count;

// https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-getResponseBody
const MAX_DOCUMENT_BODIES: usize = 32;
const MAX_DOCUMENT_BODY_BYTES: usize = 4 * 1024 * 1024;

// https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-getResponseBody — a document's request id is its loader id, so the session remembers which network request carried the body.
#[derive(Default)]
pub(in crate::core::session) struct DocumentBodies {
    requests: HashMap<String, NetworkRequestId>,
    order: VecDeque<String>,
}

impl DocumentBodies {
    pub(in crate::core::session) fn request(&self, request_id: &str) -> Option<NetworkRequestId> {
        self.requests.get(request_id).copied()
    }

    fn insert(&mut self, request_id: String, request: NetworkRequestId) {
        if self.requests.insert(request_id.clone(), request).is_some() {
            return;
        }
        if self.order.len() >= MAX_DOCUMENT_BODIES
            && let Some(oldest) = self.order.pop_front()
        {
            self.requests.remove(&oldest);
        }
        self.order.push_back(request_id);
    }
}

pub(super) struct NavigationResponse {
    pub(super) navigation: NavigationId,
    pub(super) status: u16,
    pub(super) status_text: String,
    pub(super) url: String,
    pub(super) headers: Vec<(String, String)>,
    pub(super) request_id: Option<NetworkRequestId>,
    pub(super) body_len: usize,
}

impl PageState {
    // https://chromedevtools.github.io/devtools-protocol/tot/Network/#event-requestWillBeSent
    pub(super) fn navigation_requested(
        &mut self,
        navigation: NavigationId,
        url: String,
        timestamp: f64,
    ) {
        self.current_loader = Some(navigation);
        let loader_id = navigation.to_string();
        self.push_event(&protocol::network::RequestWillBeSentEvent {
            request_id: protocol::network::RequestId(loader_id.clone()),
            loader_id: protocol::network::LoaderId(loader_id),
            document_url: url.clone(),
            request: network_request(url, "GET".to_owned(), Vec::new(), PostData::default()),
            timestamp: protocol::network::MonotonicTime(timestamp),
            wall_time: wall_time(),
            initiator: other_initiator(),
            redirect_has_extra_info: false,
            redirect_response: None,
            r#type: Some(protocol::network::ResourceType::Document),
            frame_id: Some(self.main_frame_id()),
            has_user_gesture: None,
            render_blocking_behavior: None,
        });
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Network/#event-responseReceived
    pub(super) fn navigation_responded(&mut self, response: NavigationResponse, timestamp: f64) {
        self.current_loader = Some(response.navigation);
        let request_id = response.navigation.to_string();
        if let Some(network_request) = response.request_id
            && response.body_len <= MAX_DOCUMENT_BODY_BYTES
        {
            self.document_bodies
                .insert(request_id.clone(), network_request);
        }
        let mime_type = browser::mime_from_headers(&response.headers);
        let charset = response_charset(&response.headers);
        let security_state = response_security_state(&response.url);
        let encoded_data_length = byte_count(response.body_len);
        self.push_event(&protocol::network::ResponseReceivedEvent {
            request_id: protocol::network::RequestId(request_id.clone()),
            loader_id: protocol::network::LoaderId(request_id.clone()),
            timestamp: protocol::network::MonotonicTime(timestamp),
            r#type: protocol::network::ResourceType::Document,
            response: protocol::network::Response {
                from_prefetch_cache: Some(false),
                timing: Some(navigation_timing(timestamp)),
                ..network_response(
                    response.url,
                    i64::from(response.status),
                    response.status_text,
                    response.headers,
                    mime_type,
                    charset,
                    encoded_data_length,
                    security_state,
                )
            },
            has_extra_info: false,
            frame_id: None,
        });
        self.push_event(&protocol::network::LoadingFinishedEvent {
            request_id: protocol::network::RequestId(request_id),
            timestamp: protocol::network::MonotonicTime(timestamp),
            encoded_data_length,
            encoded_body_length: None,
        });
    }

    pub(super) fn handle_network_event(&mut self, event: NetworkEvent, timestamp: f64) {
        match event {
            NetworkEvent::BeforeRequestSent { .. } => {
                self.push_before_request_sent(event, timestamp);
            }
            NetworkEvent::ResponseStarted { .. } => self.push_response_started(event),
            NetworkEvent::ResponseCompleted { .. } => {
                self.push_response_completed(event, timestamp);
            }
            NetworkEvent::AuthRequired { .. } => self.push_auth_required(event),
            NetworkEvent::FetchError {
                request_id,
                is_navigation,
                resource_type,
                error_text,
                ..
            } => {
                if is_navigation || !self.network_enabled {
                    return;
                }
                self.push_event(&protocol::network::LoadingFailedEvent {
                    request_id: network_request_id(request_id),
                    timestamp: protocol::network::MonotonicTime(timestamp),
                    r#type: resource_type_of(resource_type),
                    error_text,
                    canceled: None,
                    blocked_reason: None,
                    cors_error_status: None,
                });
            }
        }
    }

    fn push_before_request_sent(&mut self, event: NetworkEvent, timestamp: f64) {
        let NetworkEvent::BeforeRequestSent {
            request_id,
            frame,
            is_navigation,
            url,
            method,
            headers,
            resource_type,
            body,
            is_blocked,
            intercepts,
            ..
        } = event
        else {
            return;
        };
        let frame_id = self.protocol_frame_id(frame);
        let resource_type = resource_type_of(resource_type);
        if self.owns_fetch_pause(is_blocked, &intercepts) {
            self.push_event(&protocol::fetch::RequestPausedEvent {
                request_id: fetch_request_id(request_id),
                request: network_request(
                    url.clone(),
                    method.clone(),
                    headers.clone(),
                    PostData::of(body.as_deref(), None),
                ),
                frame_id: frame_id.clone(),
                resource_type,
                response_error_reason: None,
                response_status_code: None,
                response_status_text: None,
                response_headers: None,
                network_id: None,
                redirected_request_id: None,
            });
        }
        if !is_navigation && self.network_enabled {
            self.push_event(&protocol::network::RequestWillBeSentEvent {
                request_id: network_request_id(request_id),
                loader_id: protocol::network::LoaderId(self.current_loader_id()),
                document_url: url.clone(),
                request: network_request(
                    url,
                    method,
                    headers,
                    PostData::of(body.as_deref(), self.max_post_data_size),
                ),
                timestamp: protocol::network::MonotonicTime(timestamp),
                wall_time: wall_time(),
                initiator: other_initiator(),
                redirect_has_extra_info: false,
                redirect_response: None,
                r#type: Some(resource_type),
                frame_id: Some(frame_id),
                has_user_gesture: None,
                render_blocking_behavior: None,
            });
        }
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Fetch/#event-requestPaused
    fn push_response_started(&mut self, event: NetworkEvent) {
        let NetworkEvent::ResponseStarted {
            request_id,
            frame,
            url,
            method,
            request_headers,
            resource_type,
            body,
            status,
            status_text,
            headers,
            is_blocked,
            intercepts,
            ..
        } = event
        else {
            return;
        };
        if !self.owns_fetch_pause(is_blocked, &intercepts) {
            return;
        }
        self.push_event(&protocol::fetch::RequestPausedEvent {
            request_id: fetch_request_id(request_id),
            request: network_request(
                url,
                method,
                request_headers,
                PostData::of(body.as_deref(), None),
            ),
            frame_id: self.protocol_frame_id(frame),
            resource_type: resource_type_of(resource_type),
            response_error_reason: None,
            response_status_code: Some(i64::from(status)),
            response_status_text: Some(status_text),
            response_headers: Some(
                headers
                    .into_iter()
                    .map(|(name, value)| protocol::fetch::HeaderEntry { name, value })
                    .collect(),
            ),
            network_id: None,
            redirected_request_id: None,
        });
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Fetch/#event-authRequired
    fn push_auth_required(&mut self, event: NetworkEvent) {
        let NetworkEvent::AuthRequired {
            request_id,
            frame,
            url,
            method,
            request_headers,
            resource_type,
            body,
            challenge,
            challenger_origin,
            is_blocked,
            intercepts,
            ..
        } = event
        else {
            return;
        };
        if !self.owns_fetch_pause(is_blocked, &intercepts) {
            return;
        }
        self.push_event(&protocol::fetch::AuthRequiredEvent {
            request_id: fetch_request_id(request_id),
            request: network_request(
                url,
                method,
                request_headers,
                PostData::of(body.as_deref(), None),
            ),
            frame_id: self.protocol_frame_id(frame),
            resource_type: resource_type_of(resource_type),
            auth_challenge: protocol::fetch::AuthChallenge {
                source: Some(protocol::fetch::AuthChallengeSource::Server),
                origin: challenger_origin,
                scheme: challenge.scheme,
                realm: challenge.realm,
            },
        });
    }

    fn owns_fetch_pause(&self, is_blocked: bool, intercepts: &[InterceptId]) -> bool {
        is_blocked
            && intercepts
                .iter()
                .any(|id| self.fetch_intercepts.contains(id))
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Network/#event-responseReceived
    fn push_response_completed(&mut self, event: NetworkEvent, timestamp: f64) {
        let NetworkEvent::ResponseCompleted {
            request_id,
            frame,
            is_navigation,
            url,
            resource_type,
            status,
            status_text,
            headers,
            mime_type,
            from_cache,
            encoded_data_length,
            ..
        } = event
        else {
            return;
        };
        if is_navigation || !self.network_enabled {
            return;
        }
        let charset = response_charset(&headers);
        let security_state = response_security_state(&url);
        let encoded_data_length = byte_count(encoded_data_length);
        self.push_event(&protocol::network::ResponseReceivedEvent {
            request_id: network_request_id(request_id),
            loader_id: protocol::network::LoaderId(self.current_loader_id()),
            timestamp: protocol::network::MonotonicTime(timestamp),
            r#type: resource_type_of(resource_type),
            response: protocol::network::Response {
                from_disk_cache: Some(from_cache),
                from_prefetch_cache: Some(false),
                ..network_response(
                    url,
                    i64::from(status),
                    status_text,
                    headers,
                    mime_type,
                    charset,
                    encoded_data_length,
                    security_state,
                )
            },
            has_extra_info: false,
            frame_id: Some(self.protocol_frame_id(frame)),
        });
        self.push_event(&protocol::network::LoadingFinishedEvent {
            request_id: network_request_id(request_id),
            timestamp: protocol::network::MonotonicTime(timestamp),
            encoded_data_length,
            encoded_body_length: None,
        });
    }
}

// https://chromium.googlesource.com/chromium/src/+/main:third_party/blink/renderer/core/inspector/inspector_network_agent.cc — BuildObjectForResourceResponse maps the response SecurityStyle to Security.SecurityState
fn response_security_state(url: &str) -> protocol::security::SecurityState {
    match url::Url::parse(url).map(|url| url.scheme().to_owned()) {
        Ok(scheme) if scheme == "https" || scheme == "wss" => {
            protocol::security::SecurityState::Secure
        }
        Ok(scheme) if scheme == "http" || scheme == "ws" => {
            protocol::security::SecurityState::Insecure
        }
        _ => protocol::security::SecurityState::Neutral,
    }
}

// https://chromium.googlesource.com/chromium/src/+/main:third_party/blink/renderer/core/inspector/inspector_network_agent.cc — BuildObjectForResourceResponse reports ResourceResponse::TextEncodingName()
fn response_charset(headers: &[(String, String)]) -> String {
    headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("content-type"))
        .and_then(|(_, value)| net::mime::extract_mime_type(value))
        .and_then(|mime| mime.parameter("charset").map(str::to_owned))
        .unwrap_or_default()
}

// https://chromium.googlesource.com/chromium/src/+/main:third_party/blink/renderer/core/inspector/inspector_network_agent.cc — FormDataToString: a body over the session's limit is only announced, so the client asks for it with getRequestPostData
#[derive(Default)]
struct PostData {
    present: bool,
    text: Option<String>,
    entries: Option<Vec<protocol::network::PostDataEntry>>,
}

impl PostData {
    fn of(body: Option<&[u8]>, limit: Option<NonZeroUsize>) -> Self {
        let Some(body) = body.filter(|body| !body.is_empty()) else {
            return Self::default();
        };
        if limit.is_some_and(|limit| body.len() > limit.get()) {
            return Self {
                present: true,
                ..Self::default()
            };
        }
        Self {
            present: true,
            text: Some(String::from_utf8_lossy(body).into_owned()),
            entries: Some(vec![protocol::network::PostDataEntry {
                bytes: Some(BASE64_STANDARD.encode(body)),
            }]),
        }
    }
}

// https://chromedevtools.github.io/devtools-protocol/tot/Network/#type-Request
fn network_request(
    url: String,
    method: String,
    headers: Vec<(String, String)>,
    post_data: PostData,
) -> protocol::network::Request {
    protocol::network::Request {
        url,
        url_fragment: None,
        method,
        headers: request_header_object(headers),
        post_data: post_data.text,
        has_post_data: post_data.present.then_some(true),
        post_data_entries: post_data.entries,
        mixed_content_type: None,
        // https://chromium.googlesource.com/chromium/src/+/main:third_party/blink/renderer/core/inspector/inspector_network_agent.cc — ResourcePriorityJSON; this engine has no priority scheduler, so every request reports Blink's default kMedium
        initial_priority: protocol::network::ResourcePriority::Medium,
        referrer_policy: referrer_policy(net::ReferrerPolicy::default()),
        is_link_preload: None,
        trust_token_params: None,
        is_same_site: None,
        is_ad_related: None,
        ad_provenance: None,
    }
}

// https://chromedevtools.github.io/devtools-protocol/tot/Network/#type-Response
#[expect(
    clippy::too_many_arguments,
    reason = "each argument is a required Network.Response field without a default"
)]
fn network_response(
    url: String,
    status: i64,
    status_text: String,
    headers: Vec<(String, String)>,
    mime_type: String,
    charset: String,
    encoded_data_length: f64,
    security_state: protocol::security::SecurityState,
) -> protocol::network::Response {
    protocol::network::Response {
        url,
        status,
        status_text,
        headers: header_object(headers),
        headers_text: None,
        mime_type,
        charset,
        request_headers: None,
        request_headers_text: None,
        connection_reused: false,
        connection_id: 0.0,
        remote_ip_address: None,
        remote_port: None,
        from_disk_cache: Some(false),
        from_service_worker: None,
        from_prefetch_cache: None,
        from_early_hints: None,
        service_worker_router_info: None,
        encoded_data_length,
        timing: None,
        service_worker_response_source: None,
        response_time: None,
        cache_storage_cache_name: None,
        protocol: None,
        alternate_protocol_usage: None,
        security_state,
        security_details: None,
    }
}

// https://chromedevtools.github.io/devtools-protocol/tot/Network/#type-ResourceTiming — -1 marks a phase the load never went through
fn navigation_timing(request_time: f64) -> protocol::network::ResourceTiming {
    protocol::network::ResourceTiming {
        request_time,
        proxy_start: -1.0,
        proxy_end: -1.0,
        dns_start: -1.0,
        dns_end: -1.0,
        connect_start: -1.0,
        connect_end: -1.0,
        ssl_start: -1.0,
        ssl_end: -1.0,
        worker_start: -1.0,
        worker_ready: -1.0,
        worker_fetch_start: -1.0,
        worker_respond_with_settled: -1.0,
        worker_router_evaluation_start: None,
        worker_cache_lookup_start: None,
        send_start: 0.0,
        send_end: 0.0,
        push_start: 0.0,
        push_end: 0.0,
        receive_headers_start: 0.0,
        receive_headers_end: 0.0,
    }
}

// https://chromedevtools.github.io/devtools-protocol/tot/Network/#type-Headers
fn canonical_request_header_name(name: &str) -> String {
    // https://chromium.googlesource.com/chromium/src/+/main:third_party/blink/renderer/core/inspector/inspector_network_agent.cc — Blink reports standard HTTP/1.1 request header names in Title-Case (e.g. `User-Agent`, `Accept-Language`)
    match name {
        "user-agent" => "User-Agent".to_owned(),
        "accept" => "Accept".to_owned(),
        "accept-language" => "Accept-Language".to_owned(),
        "accept-encoding" => "Accept-Encoding".to_owned(),
        "authorization" => "Authorization".to_owned(),
        "content-length" => "Content-Length".to_owned(),
        "content-type" => "Content-Type".to_owned(),
        "cookie" => "Cookie".to_owned(),
        "origin" => "Origin".to_owned(),
        "referer" => "Referer".to_owned(),
        "upgrade-insecure-requests" => "Upgrade-Insecure-Requests".to_owned(),
        _ => name.to_owned(),
    }
}

fn request_header_object(headers: Vec<(String, String)>) -> protocol::network::Headers {
    headers
        .into_iter()
        .map(|(name, value)| (canonical_request_header_name(&name), Value::String(value)))
        .collect()
}

fn header_object(headers: Vec<(String, String)>) -> protocol::network::Headers {
    headers
        .into_iter()
        .map(|(name, value)| (name, Value::String(value)))
        .collect()
}

// https://chromedevtools.github.io/devtools-protocol/tot/Network/#type-Initiator
fn other_initiator() -> protocol::network::Initiator {
    protocol::network::Initiator {
        r#type: protocol::network::InitiatorType::Other,
        stack: None,
        url: None,
        line_number: None,
        column_number: None,
        request_id: None,
    }
}

// https://chromedevtools.github.io/devtools-protocol/tot/Network/#type-RequestId
fn network_request_id(id: NetworkRequestId) -> protocol::network::RequestId {
    protocol::network::RequestId(format!("net-{id}"))
}

// https://chromedevtools.github.io/devtools-protocol/tot/Fetch/#type-RequestId
fn fetch_request_id(id: NetworkRequestId) -> protocol::fetch::RequestId {
    protocol::fetch::RequestId(format!("net-{id}"))
}

// https://chromedevtools.github.io/devtools-protocol/tot/Network/#type-ResourceType
fn resource_type_of(resource_type: browser::ResourceType) -> protocol::network::ResourceType {
    match resource_type {
        browser::ResourceType::Document => protocol::network::ResourceType::Document,
        browser::ResourceType::Stylesheet => protocol::network::ResourceType::Stylesheet,
        browser::ResourceType::Image => protocol::network::ResourceType::Image,
        browser::ResourceType::Font => protocol::network::ResourceType::Font,
        browser::ResourceType::Script => protocol::network::ResourceType::Script,
        browser::ResourceType::Fetch => protocol::network::ResourceType::Fetch,
        browser::ResourceType::Ping => protocol::network::ResourceType::Ping,
        browser::ResourceType::Other => protocol::network::ResourceType::Other,
    }
}

// https://chromedevtools.github.io/devtools-protocol/tot/Network/#type-Request — referrerPolicy
fn referrer_policy(policy: net::ReferrerPolicy) -> protocol::network::RequestReferrerPolicy {
    match policy {
        net::ReferrerPolicy::NoReferrer => protocol::network::RequestReferrerPolicy::NoReferrer,
        net::ReferrerPolicy::NoReferrerWhenDowngrade => {
            protocol::network::RequestReferrerPolicy::NoReferrerWhenDowngrade
        }
        net::ReferrerPolicy::SameOrigin => protocol::network::RequestReferrerPolicy::SameOrigin,
        net::ReferrerPolicy::Origin => protocol::network::RequestReferrerPolicy::Origin,
        net::ReferrerPolicy::StrictOrigin => protocol::network::RequestReferrerPolicy::StrictOrigin,
        net::ReferrerPolicy::OriginWhenCrossOrigin => {
            protocol::network::RequestReferrerPolicy::OriginWhenCrossOrigin
        }
        net::ReferrerPolicy::StrictOriginWhenCrossOrigin => {
            protocol::network::RequestReferrerPolicy::StrictOriginWhenCrossOrigin
        }
        net::ReferrerPolicy::UnsafeUrl => protocol::network::RequestReferrerPolicy::UnsafeUrl,
    }
}

// https://chromedevtools.github.io/devtools-protocol/tot/Network/#type-TimeSinceEpoch
fn wall_time() -> protocol::network::TimeSinceEpoch {
    protocol::network::TimeSinceEpoch(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0.0, |elapsed| elapsed.as_secs_f64()),
    )
}
