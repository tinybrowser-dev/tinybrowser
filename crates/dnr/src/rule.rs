// https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#type-Rule

use std::fmt;

use url::Url;

use crate::engine::ResponseHeaders;
use crate::headers::{HeaderOperation, ValuePattern};
use crate::regex::Regex;
use crate::url_filter::UrlFilter;

pub(crate) type TypeMask = u16;
pub(crate) type MethodMask = u16;

// https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/declarative_net_request/indexed_rule.cc;l=418
const ACTION_RANK_ALLOW: u8 = 5;
const ACTION_RANK_ALLOW_ALL_REQUESTS: u8 = 4;
const ACTION_RANK_BLOCK: u8 = 3;
const ACTION_RANK_UPGRADE_SCHEME: u8 = 2;
const ACTION_RANK_REDIRECT: u8 = 1;
const ACTION_RANK_MODIFY_HEADERS: u8 = 0;

// https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#property-Rule-id
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RuleId(u32);

impl RuleId {
    #[must_use]
    pub fn new(value: u32) -> Option<Self> {
        (value >= 1).then_some(Self(value))
    }

    #[must_use]
    pub fn get(self) -> u32 {
        self.0
    }
}

impl fmt::Display for RuleId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}", self.0)
    }
}

// https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#type-ResourceType
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u16)]
pub enum ResourceType {
    MainFrame = 0,
    SubFrame = 1,
    Stylesheet = 2,
    Script = 3,
    Image = 4,
    Font = 5,
    Object = 6,
    XmlHttpRequest = 7,
    Ping = 8,
    CspReport = 9,
    Media = 10,
    WebSocket = 11,
    WebTransport = 12,
    WebBundle = 13,
    Other = 14,
}

impl ResourceType {
    pub const ALL: [Self; 15] = [
        Self::MainFrame,
        Self::SubFrame,
        Self::Stylesheet,
        Self::Script,
        Self::Image,
        Self::Font,
        Self::Object,
        Self::XmlHttpRequest,
        Self::Ping,
        Self::CspReport,
        Self::Media,
        Self::WebSocket,
        Self::WebTransport,
        Self::WebBundle,
        Self::Other,
    ];

    pub(crate) const fn bit(self) -> TypeMask {
        1 << (self as TypeMask)
    }

    pub(crate) const fn any() -> TypeMask {
        (1 << Self::ALL.len()) - 1
    }

    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "main_frame" => Self::MainFrame,
            "sub_frame" => Self::SubFrame,
            "stylesheet" => Self::Stylesheet,
            "script" => Self::Script,
            "image" => Self::Image,
            "font" => Self::Font,
            "object" => Self::Object,
            "xmlhttprequest" => Self::XmlHttpRequest,
            "ping" => Self::Ping,
            "csp_report" => Self::CspReport,
            "media" => Self::Media,
            "websocket" => Self::WebSocket,
            "webtransport" => Self::WebTransport,
            "webbundle" => Self::WebBundle,
            "other" => Self::Other,
            _ => return None,
        })
    }

    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::MainFrame => "main_frame",
            Self::SubFrame => "sub_frame",
            Self::Stylesheet => "stylesheet",
            Self::Script => "script",
            Self::Image => "image",
            Self::Font => "font",
            Self::Object => "object",
            Self::XmlHttpRequest => "xmlhttprequest",
            Self::Ping => "ping",
            Self::CspReport => "csp_report",
            Self::Media => "media",
            Self::WebSocket => "websocket",
            Self::WebTransport => "webtransport",
            Self::WebBundle => "webbundle",
            Self::Other => "other",
        }
    }
}

// https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#type-RequestMethod
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u16)]
pub enum Method {
    NonHttp = 0,
    Connect = 1,
    Delete = 2,
    Get = 3,
    Head = 4,
    Options = 5,
    Patch = 6,
    Post = 7,
    Put = 8,
    Other = 9,
}

impl Method {
    pub const ALL: [Self; 10] = [
        Self::NonHttp,
        Self::Connect,
        Self::Delete,
        Self::Get,
        Self::Head,
        Self::Options,
        Self::Patch,
        Self::Post,
        Self::Put,
        Self::Other,
    ];

    pub(crate) const fn bit(self) -> MethodMask {
        1 << (self as MethodMask)
    }

    pub(crate) const fn any() -> MethodMask {
        (1 << 10) - 1
    }

    #[must_use]
    pub fn from_http_name(name: &str) -> Self {
        match name.to_ascii_uppercase().as_str() {
            "CONNECT" => Self::Connect,
            "DELETE" => Self::Delete,
            "GET" => Self::Get,
            "HEAD" => Self::Head,
            "OPTIONS" => Self::Options,
            "PATCH" => Self::Patch,
            "POST" => Self::Post,
            "PUT" => Self::Put,
            _ => Self::Other,
        }
    }

    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "connect" => Self::Connect,
            "delete" => Self::Delete,
            "get" => Self::Get,
            "head" => Self::Head,
            "options" => Self::Options,
            "patch" => Self::Patch,
            "post" => Self::Post,
            "put" => Self::Put,
            "other" => Self::Other,
            _ => return None,
        })
    }

    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NonHttp => "non-http",
            Self::Connect => "connect",
            Self::Delete => "delete",
            Self::Get => "get",
            Self::Head => "head",
            Self::Options => "options",
            Self::Patch => "patch",
            Self::Post => "post",
            Self::Put => "put",
            Self::Other => "other",
        }
    }
}

// https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#type-DomainType
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DomainType {
    FirstParty,
    ThirdParty,
}

// https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#type-ModifyHeaderInfo
#[derive(Clone, Debug, PartialEq)]
pub struct ModifyHeaderInfo {
    pub(crate) header: String,
    pub(crate) action: HeaderOperation,
    pub(crate) value: Option<String>,
}

// https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#type-QueryKeyValue
#[derive(Clone, Debug, PartialEq)]
pub struct QueryParam {
    pub(crate) key: String,
    pub(crate) value: String,
    pub(crate) replace_only: bool,
}

// https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#type-QueryTransform
#[derive(Clone, Debug, Default, PartialEq)]
pub struct QueryTransform {
    pub(crate) remove: Vec<String>,
    pub(crate) add_or_replace: Vec<QueryParam>,
}

// https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#type-URLTransform
#[derive(Clone, Debug, Default, PartialEq)]
pub struct UrlTransform {
    pub(crate) scheme: Option<String>,
    pub(crate) host: Option<String>,
    pub(crate) port: Option<PortChange>,
    pub(crate) path: Option<ComponentChange>,
    pub(crate) query: Option<QueryChange>,
    pub(crate) fragment: Option<ComponentChange>,
    pub(crate) username: Option<String>,
    pub(crate) password: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum PortChange {
    Clear,
    Set(u16),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum ComponentChange {
    Clear,
    Set(String),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum QueryChange {
    Clear,
    Set(String),
    Transform(QueryTransform),
}

// https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#type-Redirect
#[derive(Clone, Debug, PartialEq)]
pub enum Redirect {
    Url(Url),
    ExtensionPath { url: Url, path: String },
    Transform(UrlTransform),
    RegexSubstitution(String),
}

// https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#type-RuleAction
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Block,
    Allow,
    AllowAllRequests,
    UpgradeScheme,
    Redirect(Redirect),
    ModifyHeaders {
        request: Vec<ModifyHeaderInfo>,
        response: Vec<ModifyHeaderInfo>,
    },
}

impl Action {
    pub(crate) const fn rank(&self) -> u8 {
        match self {
            Self::Allow => ACTION_RANK_ALLOW,
            Self::AllowAllRequests => ACTION_RANK_ALLOW_ALL_REQUESTS,
            Self::Block => ACTION_RANK_BLOCK,
            Self::UpgradeScheme => ACTION_RANK_UPGRADE_SCHEME,
            Self::Redirect(_) => ACTION_RANK_REDIRECT,
            Self::ModifyHeaders { .. } => ACTION_RANK_MODIFY_HEADERS,
        }
    }
}

// https://source.chromium.org/chromium/chromium/src/+/main:components/url_pattern_index/url_pattern.cc;l=80 — domains match a host that equals the entry or is a subdomain of it
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct DomainList {
    domains: Vec<String>,
}

impl DomainList {
    pub(crate) fn new(domains: &[String]) -> Self {
        let mut domains: Vec<String> = domains
            .iter()
            .map(|domain| {
                let mut trimmed = domain.trim_end_matches('.');
                if trimmed.is_empty() {
                    trimmed = domain;
                }
                trimmed.to_ascii_lowercase()
            })
            .collect();
        domains.sort();
        domains.dedup();
        Self { domains }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.domains.is_empty()
    }

    pub(crate) fn domains(&self) -> &[String] {
        &self.domains
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:net/base/url_util.cc;l=693 — `DomainIs` matches the host itself or any label-aligned suffix
    pub(crate) fn longest_match(&self, host: &str) -> usize {
        if self.domains.is_empty() {
            return 0;
        }
        let mut remaining = host.trim_end_matches('.');
        while !remaining.is_empty() {
            if self
                .domains
                .binary_search_by(|domain| domain.as_str().cmp(remaining))
                .is_ok()
            {
                return remaining.len();
            }
            match remaining.find('.') {
                Some(dot) => remaining = &remaining[dot + 1..],
                None => break,
            }
        }
        0
    }
}

// https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#type-HeaderInfo
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct HeaderCondition {
    header: String,
    values: Vec<ValuePattern>,
    excluded_values: Vec<ValuePattern>,
}

impl HeaderCondition {
    pub(crate) fn new(header: &str, values: &[String], excluded_values: &[String]) -> Self {
        Self {
            header: header.to_owned(),
            values: values
                .iter()
                .map(|value| ValuePattern::new(value))
                .collect(),
            excluded_values: excluded_values
                .iter()
                .map(|value| ValuePattern::new(value))
                .collect(),
        }
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/declarative_net_request/request_params.cc;l=98
    pub(crate) fn matches(&self, headers: &ResponseHeaders) -> bool {
        if !headers.has(&self.header) {
            return false;
        }
        if self.has_no_value_conditions() {
            return true;
        }
        if self.excluded_values.iter().any(|pattern| {
            headers
                .values(&self.header)
                .any(|value| pattern.matches(value))
        }) {
            return false;
        }
        self.values.is_empty()
            || self.values.iter().any(|pattern| {
                headers
                    .values(&self.header)
                    .any(|value| pattern.matches(value))
            })
    }

    pub(crate) fn header(&self) -> &str {
        &self.header
    }

    pub(crate) fn values(&self) -> &[ValuePattern] {
        &self.values
    }

    pub(crate) fn excluded_values(&self) -> &[ValuePattern] {
        &self.excluded_values
    }

    pub(crate) fn has_no_value_conditions(&self) -> bool {
        self.values.is_empty() && self.excluded_values.is_empty()
    }
}

// https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/declarative_net_request/indexed_rule.cc;l=275 — the filter is parsed once into an anchor/pattern pair
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Filter {
    All,
    Pattern { source: String, filter: UrlFilter },
    Regex { source: String, regex: Regex },
}

impl Filter {
    pub(crate) fn required_ngrams(&self) -> &[u64] {
        match self {
            Self::All => &[],
            Self::Pattern { filter, .. } => filter.required_ngrams(),
            Self::Regex { regex, .. } => regex.required_ngrams(),
        }
    }
}

// https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#type-Rule
#[derive(Clone, Debug, PartialEq)]
pub struct Rule {
    pub(crate) id: RuleId,
    pub(crate) priority: u32,
    pub(crate) index_priority: u64,
    pub(crate) filter: Filter,
    pub(crate) initiator_domains: DomainList,
    pub(crate) excluded_initiator_domains: DomainList,
    pub(crate) request_domains: DomainList,
    pub(crate) excluded_request_domains: DomainList,
    pub(crate) top_domains: DomainList,
    pub(crate) excluded_top_domains: DomainList,
    pub(crate) resource_types: TypeMask,
    pub(crate) request_methods: MethodMask,
    pub(crate) domain_type: Option<DomainType>,
    pub(crate) tab_ids: Vec<i64>,
    pub(crate) excluded_tab_ids: Vec<i64>,
    pub(crate) response_headers: Vec<HeaderCondition>,
    pub(crate) excluded_response_headers: Vec<HeaderCondition>,
    pub(crate) action: Action,
}

impl Rule {
    #[must_use]
    pub fn id(&self) -> RuleId {
        self.id
    }

    #[must_use]
    pub fn priority(&self) -> u32 {
        self.priority
    }

    #[must_use]
    pub fn action(&self) -> &Action {
        &self.action
    }

    // https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#rules-that-use-regular-expressions
    #[must_use]
    pub fn uses_regex(&self) -> bool {
        matches!(self.filter, Filter::Regex { .. })
    }

    // https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#safe_rules
    #[must_use]
    pub fn is_safe(&self) -> bool {
        matches!(
            self.action,
            Action::Block | Action::Allow | Action::AllowAllRequests | Action::UpgradeScheme
        )
    }

    pub(crate) fn has_response_header_conditions(&self) -> bool {
        !self.response_headers.is_empty() || !self.excluded_response_headers.is_empty()
    }
}

pub(crate) struct MatchInput<'a> {
    pub(crate) url: &'a Url,
    pub(crate) spec: &'a str,
    pub(crate) lower_spec: &'a str,
    pub(crate) host_start: usize,
    pub(crate) host_end: usize,
    pub(crate) initiator_host: Option<&'a str>,
    pub(crate) top_host: Option<&'a str>,
    pub(crate) method: MethodMask,
    pub(crate) resource_type: TypeMask,
    pub(crate) resource: ResourceType,
    pub(crate) is_third_party: bool,
    pub(crate) tab_id: Option<i64>,
    pub(crate) response_headers: Option<&'a ResponseHeaders>,
}

impl Rule {
    // https://source.chromium.org/chromium/chromium/src/+/main:components/url_pattern_index/url_pattern_index.cc;l=633
    pub(crate) fn matches(&self, input: &MatchInput<'_>) -> bool {
        if self.resource_types & input.resource_type == 0 {
            return false;
        }
        if self.request_methods & input.method == 0 {
            return false;
        }
        if let Some(domain_type) = self.domain_type {
            let third_party = input.is_third_party;
            match domain_type {
                DomainType::FirstParty if third_party => return false,
                DomainType::ThirdParty if !third_party => return false,
                DomainType::FirstParty | DomainType::ThirdParty => {}
            }
        }
        let url_matches = match &self.filter {
            Filter::All => true,
            Filter::Pattern { filter, .. } => filter.matches(input),
            Filter::Regex { regex, .. } => {
                if regex.is_case_sensitive() {
                    regex.is_match(input.spec.as_bytes())
                } else {
                    regex.is_match(input.lower_spec.as_bytes())
                }
            }
        };
        if !url_matches {
            return false;
        }
        if !self.initiator_matches(input.initiator_host) {
            return false;
        }
        if !self.request_domains_match(input) {
            return false;
        }
        if !self.top_domains_match(input.top_host) {
            return false;
        }
        if !self.tab_matches(input.tab_id) {
            return false;
        }
        self.response_headers_match(input.response_headers)
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:components/url_pattern_index/url_pattern_index.cc;l=853
    fn initiator_matches(&self, initiator_host: Option<&str>) -> bool {
        let Some(host) = initiator_host else {
            return self.initiator_domains.is_empty() && self.excluded_initiator_domains.is_empty();
        };
        let included = if self.initiator_domains.is_empty() {
            1
        } else {
            self.initiator_domains.longest_match(host)
        };
        if included == 0 {
            return false;
        }
        self.excluded_initiator_domains.longest_match(host) < included
    }

    fn request_domains_match(&self, input: &MatchInput<'_>) -> bool {
        let host = &input.spec[input.host_start..input.host_end];
        let included = if self.request_domains.is_empty() {
            1
        } else {
            self.request_domains.longest_match(host)
        };
        if included == 0 {
            return false;
        }
        self.excluded_request_domains.longest_match(host) < included
    }

    fn top_domains_match(&self, top_host: Option<&str>) -> bool {
        let Some(host) = top_host else {
            return self.top_domains.is_empty();
        };
        let included = if self.top_domains.is_empty() {
            1
        } else {
            self.top_domains.longest_match(host)
        };
        if included == 0 {
            return false;
        }
        self.excluded_top_domains.longest_match(host) < included
    }

    fn tab_matches(&self, tab_id: Option<i64>) -> bool {
        let tab_id = tab_id.unwrap_or(-1);
        if !self.tab_ids.is_empty() {
            return self.tab_ids.contains(&tab_id);
        }
        !self.excluded_tab_ids.contains(&tab_id)
    }

    fn response_headers_match(&self, headers: Option<&ResponseHeaders>) -> bool {
        if !self.has_response_header_conditions() {
            return true;
        }
        let Some(headers) = headers else {
            return false;
        };
        if self
            .excluded_response_headers
            .iter()
            .any(|condition| condition.matches(headers))
        {
            return false;
        }
        self.response_headers.is_empty()
            || self
                .response_headers
                .iter()
                .any(|condition| condition.matches(headers))
    }
}

impl ModifyHeaderInfo {
    #[must_use]
    pub fn header(&self) -> &str {
        &self.header
    }

    #[must_use]
    pub fn action(&self) -> HeaderOperation {
        self.action
    }

    #[must_use]
    pub fn value(&self) -> Option<&str> {
        self.value.as_deref()
    }
}
