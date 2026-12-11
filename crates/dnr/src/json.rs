// https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#type-Rule
// https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/declarative_net_request/indexed_rule.cc;l=660

use std::collections::HashSet;
use std::fmt;

use serde_json::{Map, Value};
use url::Url;

use crate::headers::{
    HeaderOperation, is_valid_header_name, is_valid_header_value, request_append_separator,
};
use crate::regex::{Regex, RegexError, valid_rewrite};
use crate::rule::{
    Action, ComponentChange, DomainList, DomainType, Filter, HeaderCondition, METHOD_ANY, Method,
    MethodBits, ModifyHeaderInfo, PortChange, QueryChange, QueryParam, QueryTransform,
    RESOURCE_TYPE_ANY, Redirect, ResourceType, Rule, RuleId, TypeBits, UrlTransform,
};
use crate::url_filter::{UrlFilter, UrlFilterError};

// https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#type-Rule
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RulesetId(String);

impl RulesetId {
    #[must_use]
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for RulesetId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

// https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#rulesets
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RulesetKind {
    Static,
    Dynamic,
    Session,
}

#[derive(Clone, Debug)]
pub struct Ruleset {
    id: RulesetId,
    kind: RulesetKind,
    rules: Vec<Rule>,
}

impl Ruleset {
    #[must_use]
    pub fn new(id: RulesetId, kind: RulesetKind, rules: Vec<Rule>) -> Self {
        Self { id, kind, rules }
    }

    #[must_use]
    pub fn id(&self) -> &RulesetId {
        &self.id
    }

    #[must_use]
    pub fn kind(&self) -> RulesetKind {
        self.kind
    }

    #[must_use]
    pub fn rules(&self) -> &[Rule] {
        &self.rules
    }
}

// https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#type-Rule
#[derive(Clone, Debug, Default)]
pub struct ParseOutcome {
    pub rules: Vec<Rule>,
    pub errors: Vec<RuleError>,
    pub ruleset_error: Option<RulesetError>,
}

// https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/declarative_net_request/declarative_net_request_api.cc;l=300 — getDynamicRules returns `ReadJSONRules()`'s typed `dnr_api::Rule` values, so this parser is the boundary
// https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#method-updateDynamicRules
pub fn parse_rule_values(
    kind: RulesetKind,
    extension_base: &Url,
    values: &[Value],
) -> Result<Vec<Rule>, RuleError> {
    let outcome = parse_rule_array(kind, extension_base, values);
    if let Some(error) = outcome.errors.into_iter().next() {
        return Err(error);
    }
    Ok(outcome.rules)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RulesetError {
    InvalidJson,
    NotAnArray,
}

impl fmt::Display for RulesetError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::InvalidJson => "ruleset is not valid JSON",
            Self::NotAnArray => "ruleset is not an array of rules",
        })
    }
}

#[derive(Clone, Debug)]
pub struct RuleError {
    pub index: usize,
    pub rule_id: Option<RuleId>,
    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/declarative_net_request/utils.cc;l=532 — GetParseError formats the rule id the extension wrote, even when it is not a valid RuleId
    pub rule_id_value: Option<i64>,
    pub reason: ValidationError,
}

impl fmt::Display for RuleError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.rule_id {
            Some(id) => write!(formatter, "rule {} (id {id}): {}", self.index, self.reason),
            None => write!(formatter, "rule at index {}: {}", self.index, self.reason),
        }
    }
}

impl RuleError {
    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/declarative_net_request/utils.cc;l=532
    #[must_use]
    pub fn api_message(&self) -> String {
        let id = self
            .rule_id_value
            .or_else(|| self.rule_id.map(|id| i64::from(id.get())))
            .unwrap_or(0);
        match &self.reason {
            ValidationError::NotAnObject => {
                format!("Rule at index {} is not an object.", self.index)
            }
            ValidationError::DuplicateId(id) => {
                format!("Rule with id {id} does not have a unique ID.")
            }
            reason => {
                let suffix = key_message(reason)
                    .or_else(|| redirect_message(reason))
                    .or_else(|| condition_message(reason))
                    .or_else(|| header_message(reason))
                    .unwrap_or_else(|| unreachable!("every validation error has an API message"));
                format!("Rule with id {id} {suffix}")
            }
        }
    }
}

fn key_message(reason: &ValidationError) -> Option<String> {
    Some(match reason {
        ValidationError::InvalidRuleId => {
            "has an invalid value for id key. This should be greater than or equal to 1.".to_owned()
        }
        ValidationError::InvalidPriority => {
            "has an invalid value for priority key. This should be greater than or equal to 1."
                .to_owned()
        }
        ValidationError::MissingKey(key)
        | ValidationError::InvalidType(key)
        | ValidationError::UnknownValue { key, .. } => {
            format!("specifies an incorrect value for the \"{key}\" key.")
        }
        ValidationError::EmptyList(key) => {
            format!("cannot have an empty list as the value for {key} key.")
        }
        ValidationError::NonAscii(key) => {
            format!("cannot have non-ascii characters as part of \"{key}\" key.")
        }
        _ => return None,
    })
}

fn redirect_message(reason: &ValidationError) -> Option<String> {
    Some(match reason {
        ValidationError::InvalidRedirect => "specifies an incorrect value for the \"redirect\" key.".to_owned(),
        ValidationError::InvalidRedirectUrl => "does not provide a valid URL for redirect.url key.".to_owned(),
        ValidationError::JavascriptRedirect => "specifies an incorrect value for the \"redirect.url\" key. Redirects to javascript urls are not supported.".to_owned(),
        ValidationError::InvalidExtensionPath => "specifies an incorrect value for the \"redirect.extensionPath\" key.".to_owned(),
        ValidationError::InvalidTransformScheme => "specifies an incorrect value for the \"redirect.transform.scheme\" key. Allowed values are: [http, https, ftp, chrome-extension].".to_owned(),
        ValidationError::InvalidTransformPort => "specifies an incorrect value for the \"redirect.transform.port\" key.".to_owned(),
        ValidationError::InvalidTransformQuery => "specifies an incorrect value for the \"redirect.transform.query\" key.".to_owned(),
        ValidationError::InvalidTransformFragment => "specifies an incorrect value for the \"redirect.transform.fragment\" key.".to_owned(),
        ValidationError::QueryAndTransformBothSpecified => "cannot specify both \"redirect.transform.query\" and \"redirect.transform.queryTransform\" keys.".to_owned(),
        ValidationError::InvalidRegexSubstitution => "specifies an incorrect value for the \"redirect.regexSubstitution\" key.".to_owned(),
        _ => return None,
    })
}

fn condition_message(reason: &ValidationError) -> Option<String> {
    Some(match reason {
        ValidationError::DomainsAndInitiatorDomainsBothSpecified => "cannot use deprecated field \"domains\". Use \"initiatorDomains\" instead.".to_owned(),
        ValidationError::ExcludedDomainsAndExcludedInitiatorDomainsBothSpecified => "cannot use deprecated field \"excludedDomains\". Use \"excludedInitiatorDomains\" instead.".to_owned(),
        ValidationError::TabIdsOnNonSessionRule => "specifies a value for \"tabIds\" or \"excludedTabIds\" key. These are only supported for session-scoped rules.".to_owned(),
        ValidationError::TabIdDuplicated => "includes and excludes the same tab ID.".to_owned(),
        ValidationError::EmptyUrlFilter => "cannot have an empty value for urlFilter key.".to_owned(),
        ValidationError::InvalidUrlFilter => "specifies an incorrect value for the \"urlFilter\" key.".to_owned(),
        ValidationError::EmptyRegexFilter => "cannot have an empty value for regexFilter key.".to_owned(),
        ValidationError::InvalidRegexFilter => "specifies an incorrect value for the \"regexFilter\" key.".to_owned(),
        ValidationError::RegexTooLarge => "was skipped as the \"regexFilter\" value exceeded the 2KB memory limit when compiled. Learn more: https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#regex-rules".to_owned(),
        ValidationError::MultipleFiltersSpecified => "can only specify one of \"urlFilter\" or \"regexFilter\" keys.".to_owned(),
        ValidationError::RegexSubstitutionWithoutFilter => "can't specify the \"regexSubstitution\" key without specifying the \"regexFilter\" key.".to_owned(),
        ValidationError::RequestMethodDuplicated => "includes and excludes the same request method.".to_owned(),
        ValidationError::ResourceTypeDuplicated => "includes and excludes the same resource.".to_owned(),
        ValidationError::NoApplicableResourceTypes => "is not applicable to any resource type.".to_owned(),
        ValidationError::InvalidAllowAllRequestsResourceType => "is an \"allowAllRequests\" rule and must specify the \"resourceTypes\" key. It may only include the \"main_frame\" and \"sub_frame\" resource types.".to_owned(),
        _ => return None,
    })
}

fn header_message(reason: &ValidationError) -> Option<String> {
    Some(match reason {
        ValidationError::InvalidMatchingResponseHeaderName => "must specify a valid header name for \"responseHeaders\" key".to_owned(),
        ValidationError::InvalidMatchingExcludedResponseHeaderName => "must specify a valid header name for \"excludedResponseHeaders\" key".to_owned(),
        ValidationError::InvalidMatchingResponseHeaderValue => "must specify a valid header value for \"responseHeaders\" key".to_owned(),
        ValidationError::MatchingResponseHeaderDuplicated => "includes and excludes the same response header.".to_owned(),
        ValidationError::NoHeadersToModifySpecified => "does not specify a value for \"action.requestHeaders\" or \"action.responseHeaders\" key. At least one of these keys must be specified with a non-empty list.".to_owned(),
        ValidationError::ResponseHeaderRuleCannotModifyRequestHeaders => "which matches on response headers cannot modify request headers.".to_owned(),
        ValidationError::InvalidHeaderToModifyName => "must specify a valid header name to be modified.".to_owned(),
        ValidationError::InvalidHeaderToModifyValue => "must provide a valid header value to be appended/set.".to_owned(),
        ValidationError::AppendInvalidRequestHeader => "specifies an invalid request header to be appended. Only standard HTTP request headers that can specify multiple values for a single entry are supported.".to_owned(),
        ValidationError::HeaderValuePresent => "must not provide a header value for a header to be removed.".to_owned(),
        ValidationError::HeaderValueNotSpecified => "must provide a value for a header to be appended/set.".to_owned(),
        ValidationError::UnsupportedHeaderSubstitution => "specifies an incorrect value for the \"action.responseHeaders\" key.".to_owned(),
        _ => return None,
    })
}

impl std::error::Error for RuleError {}

// https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/declarative_net_request/utils.cc;l=520
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ValidationError {
    InvalidRuleId,
    InvalidPriority,
    DuplicateId(u32),
    NotAnObject,
    MissingKey(&'static str),
    InvalidType(&'static str),
    UnknownValue { key: &'static str, value: String },
    EmptyList(&'static str),
    NonAscii(&'static str),
    InvalidRedirect,
    InvalidRedirectUrl,
    JavascriptRedirect,
    InvalidExtensionPath,
    InvalidTransformScheme,
    InvalidTransformPort,
    InvalidTransformQuery,
    InvalidTransformFragment,
    QueryAndTransformBothSpecified,
    DomainsAndInitiatorDomainsBothSpecified,
    ExcludedDomainsAndExcludedInitiatorDomainsBothSpecified,
    TabIdsOnNonSessionRule,
    TabIdDuplicated,
    EmptyUrlFilter,
    InvalidUrlFilter,
    EmptyRegexFilter,
    InvalidRegexFilter,
    RegexTooLarge,
    MultipleFiltersSpecified,
    RegexSubstitutionWithoutFilter,
    InvalidRegexSubstitution,
    RequestMethodDuplicated,
    ResourceTypeDuplicated,
    NoApplicableResourceTypes,
    InvalidAllowAllRequestsResourceType,
    InvalidMatchingResponseHeaderName,
    InvalidMatchingExcludedResponseHeaderName,
    InvalidMatchingResponseHeaderValue,
    MatchingResponseHeaderDuplicated,
    NoHeadersToModifySpecified,
    ResponseHeaderRuleCannotModifyRequestHeaders,
    InvalidHeaderToModifyName,
    AppendInvalidRequestHeader,
    InvalidHeaderToModifyValue,
    HeaderValuePresent,
    HeaderValueNotSpecified,
    UnsupportedHeaderSubstitution,
}

impl fmt::Display for ValidationError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidRuleId => formatter.write_str("id must be greater than 0"),
            Self::InvalidPriority => formatter.write_str("priority must be greater than 0"),
            Self::DuplicateId(id) => write!(formatter, "duplicate rule id {id}"),
            Self::NotAnObject => formatter.write_str("rule is not an object"),
            Self::MissingKey(key) => write!(formatter, "missing key '{key}'"),
            Self::InvalidType(key) => write!(formatter, "invalid value for key '{key}'"),
            Self::UnknownValue { key, value } => write!(formatter, "unknown {key} '{value}'"),
            Self::EmptyList(key) => write!(formatter, "{key} cannot be empty"),
            Self::NonAscii(key) => write!(formatter, "{key} must be ascii"),
            Self::InvalidRedirect => formatter.write_str("invalid redirect"),
            Self::InvalidRedirectUrl => formatter.write_str("invalid redirect url"),
            Self::JavascriptRedirect => {
                formatter.write_str("redirect url cannot be a javascript url")
            }
            Self::InvalidExtensionPath => formatter.write_str("invalid redirect extension path"),
            Self::InvalidTransformScheme => formatter.write_str("invalid transform scheme"),
            Self::InvalidTransformPort => formatter.write_str("invalid transform port"),
            Self::InvalidTransformQuery => formatter.write_str("invalid transform query"),
            Self::InvalidTransformFragment => formatter.write_str("invalid transform fragment"),
            Self::QueryAndTransformBothSpecified => {
                formatter.write_str("query and transform cannot both be specified")
            }
            Self::DomainsAndInitiatorDomainsBothSpecified => {
                formatter.write_str("domains and initiator domains conflict")
            }
            Self::ExcludedDomainsAndExcludedInitiatorDomainsBothSpecified => {
                formatter.write_str("excluded domains and excluded initiator domains conflict")
            }
            Self::TabIdsOnNonSessionRule => {
                formatter.write_str("tab ids are only supported for session rules")
            }
            Self::TabIdDuplicated => formatter.write_str("tab id is both included and excluded"),
            Self::EmptyUrlFilter => formatter.write_str("url filter cannot be empty"),
            Self::InvalidUrlFilter => formatter.write_str("invalid url filter"),
            Self::EmptyRegexFilter => formatter.write_str("regex filter cannot be empty"),
            Self::InvalidRegexFilter => formatter.write_str("invalid regex filter"),
            Self::RegexTooLarge => formatter.write_str("regex filter is too large"),
            Self::MultipleFiltersSpecified => {
                formatter.write_str("only one of url filter or regex filter is allowed")
            }
            Self::RegexSubstitutionWithoutFilter => {
                formatter.write_str("regex substitution requires a regex filter")
            }
            Self::InvalidRegexSubstitution => formatter.write_str("invalid regex substitution"),
            Self::RequestMethodDuplicated => {
                formatter.write_str("request method is both included and excluded")
            }
            Self::ResourceTypeDuplicated => {
                formatter.write_str("resource type is both included and excluded")
            }
            Self::NoApplicableResourceTypes => formatter.write_str("no applicable resource types"),
            Self::InvalidAllowAllRequestsResourceType => {
                formatter.write_str("allowAllRequests supports only frames")
            }
            Self::InvalidMatchingResponseHeaderName => {
                formatter.write_str("invalid response header name")
            }
            Self::InvalidMatchingExcludedResponseHeaderName => {
                formatter.write_str("invalid excluded response header name")
            }
            Self::InvalidMatchingResponseHeaderValue => {
                formatter.write_str("invalid response header value")
            }
            Self::MatchingResponseHeaderDuplicated => {
                formatter.write_str("header matched on both existence and non-existence")
            }
            Self::NoHeadersToModifySpecified => {
                formatter.write_str("no headers to modify specified")
            }
            Self::ResponseHeaderRuleCannotModifyRequestHeaders => {
                formatter.write_str("response header rules cannot modify request headers")
            }
            Self::InvalidHeaderToModifyName => formatter.write_str("invalid header name to modify"),
            Self::AppendInvalidRequestHeader => {
                formatter.write_str("append is only supported for a fixed set of request headers")
            }
            Self::InvalidHeaderToModifyValue => {
                formatter.write_str("invalid header value to modify")
            }
            Self::HeaderValuePresent => formatter.write_str("remove must not specify a value"),
            Self::HeaderValueNotSpecified => {
                formatter.write_str("append and set must specify a value")
            }
            Self::UnsupportedHeaderSubstitution => {
                formatter.write_str("header regex substitutions are not supported")
            }
        }
    }
}

// https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#type-Rule
#[must_use]
pub fn parse_ruleset(kind: RulesetKind, extension_base: &Url, json: &[u8]) -> ParseOutcome {
    let Ok(value) = serde_json::from_slice::<Value>(json) else {
        return ParseOutcome {
            ruleset_error: Some(RulesetError::InvalidJson),
            ..ParseOutcome::default()
        };
    };
    let Value::Array(rules) = value else {
        return ParseOutcome {
            ruleset_error: Some(RulesetError::NotAnArray),
            ..ParseOutcome::default()
        };
    };
    parse_rule_array(kind, extension_base, &rules)
}

fn parse_rule_array(kind: RulesetKind, extension_base: &Url, rules: &[Value]) -> ParseOutcome {
    let mut outcome = ParseOutcome::default();
    let mut ids = HashSet::new();
    for (index, value) in rules.iter().enumerate() {
        let rule_id_value = value.get("id").and_then(Value::as_i64);
        let rule_id = rule_id_value
            .and_then(|id| u32::try_from(id).ok())
            .and_then(RuleId::new);
        match parse_rule(value, kind, extension_base) {
            Ok(rule) => {
                if !ids.insert(rule.id().get()) {
                    outcome.errors.push(RuleError {
                        index,
                        rule_id: Some(rule.id()),
                        rule_id_value,
                        reason: ValidationError::DuplicateId(rule.id().get()),
                    });
                    continue;
                }
                outcome.rules.push(rule);
            }
            Err(reason) => outcome.errors.push(RuleError {
                index,
                rule_id,
                rule_id_value,
                reason,
            }),
        }
    }
    outcome
}

fn parse_rule(
    value: &Value,
    kind: RulesetKind,
    extension_base: &Url,
) -> Result<Rule, ValidationError> {
    let object = value.as_object().ok_or(ValidationError::NotAnObject)?;
    let id = object
        .get("id")
        .ok_or(ValidationError::MissingKey("id"))?
        .as_i64()
        .ok_or(ValidationError::InvalidType("id"))?;
    let id = i32::try_from(id)
        .ok()
        .and_then(|id| u32::try_from(id).ok())
        .and_then(RuleId::new)
        .ok_or(ValidationError::InvalidRuleId)?;
    let priority = match object.get("priority") {
        Some(value) => value
            .as_i64()
            .ok_or(ValidationError::InvalidType("priority"))?,
        None => 1,
    };
    let priority = i32::try_from(priority)
        .ok()
        .and_then(|priority| u32::try_from(priority).ok())
        .filter(|priority| *priority >= 1)
        .ok_or(ValidationError::InvalidPriority)?;
    let condition_value = object
        .get("condition")
        .ok_or(ValidationError::MissingKey("condition"))?;
    let action_value = object
        .get("action")
        .ok_or(ValidationError::MissingKey("action"))?;
    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/declarative_net_request/indexed_rule.cc;l=660 — captures are only required for a regex substitution
    let require_capturing = action_value
        .get("redirect")
        .and_then(|redirect| redirect.get("regexSubstitution"))
        .is_some();
    let condition = parse_condition(condition_value, kind, require_capturing)?;
    let action = parse_action(action_value, extension_base, &condition)?;
    if matches!(action, Action::AllowAllRequests)
        && condition.resource_types
            & !(ResourceType::MainFrame.bit() | ResourceType::SubFrame.bit())
            != 0
    {
        return Err(ValidationError::InvalidAllowAllRequestsResourceType);
    }
    let rank = action.rank();
    Ok(Rule {
        id,
        priority,
        index_priority: (u64::from(priority) << 8) | u64::from(rank),
        filter: condition.filter,
        initiator_domains: condition.initiator_domains,
        excluded_initiator_domains: condition.excluded_initiator_domains,
        request_domains: condition.request_domains,
        excluded_request_domains: condition.excluded_request_domains,
        top_domains: condition.top_domains,
        excluded_top_domains: condition.excluded_top_domains,
        resource_types: condition.resource_types,
        request_methods: condition.request_methods,
        domain_type: condition.domain_type,
        tab_ids: condition.tab_ids,
        excluded_tab_ids: condition.excluded_tab_ids,
        response_headers: condition.response_headers,
        excluded_response_headers: condition.excluded_response_headers,
        action,
    })
}

struct ParsedCondition {
    filter: Filter,
    initiator_domains: DomainList,
    excluded_initiator_domains: DomainList,
    request_domains: DomainList,
    excluded_request_domains: DomainList,
    top_domains: DomainList,
    excluded_top_domains: DomainList,
    resource_types: u16,
    request_methods: u16,
    domain_type: Option<crate::rule::DomainType>,
    tab_ids: Vec<i64>,
    excluded_tab_ids: Vec<i64>,
    response_headers: Vec<HeaderCondition>,
    excluded_response_headers: Vec<HeaderCondition>,
}

impl ParsedCondition {
    fn has_response_header_conditions(&self) -> bool {
        !self.response_headers.is_empty() || !self.excluded_response_headers.is_empty()
    }
}

fn parse_condition(
    value: &Value,
    kind: RulesetKind,
    require_capturing: bool,
) -> Result<ParsedCondition, ValidationError> {
    let object = value.as_object().ok_or(ValidationError::NotAnObject)?;
    let filter_spec = parse_filter_spec(object)?;
    let domains = parse_domain_filters(object)?;
    let filter = compile_filter(&filter_spec, require_capturing)?;
    let resource_types = parse_resource_types(
        object.get("resourceTypes"),
        object.get("excludedResourceTypes"),
    )?;
    let request_methods = parse_request_methods(
        object.get("requestMethods"),
        object.get("excludedRequestMethods"),
    )?;
    let domain_type = parse_domain_type(object.get("domainType"))?;
    let (tab_ids, excluded_tab_ids) = parse_tab_ids(object, kind)?;
    let (response_headers, excluded_response_headers) = parse_response_header_conditions(object)?;
    let domains = domains.resolve()?;
    Ok(ParsedCondition {
        filter,
        initiator_domains: domains.initiator,
        excluded_initiator_domains: domains.excluded_initiator,
        request_domains: domains.request,
        excluded_request_domains: domains.excluded_request,
        top_domains: domains.top,
        excluded_top_domains: domains.excluded_top,
        resource_types,
        request_methods,
        domain_type,
        tab_ids,
        excluded_tab_ids,
        response_headers,
        excluded_response_headers,
    })
}

struct FilterSpec {
    url: Option<String>,
    regex: Option<String>,
    case_sensitive: bool,
}

fn parse_filter_spec(
    object: &serde_json::Map<String, Value>,
) -> Result<FilterSpec, ValidationError> {
    let url = optional_string(object.get("urlFilter"), "urlFilter")?.map(str::to_owned);
    let regex = optional_string(object.get("regexFilter"), "regexFilter")?.map(str::to_owned);
    if url.is_some() && regex.is_some() {
        return Err(ValidationError::MultipleFiltersSpecified);
    }
    let case_sensitive = match object.get("isUrlFilterCaseSensitive") {
        Some(value) => value
            .as_bool()
            .ok_or(ValidationError::InvalidType("isUrlFilterCaseSensitive"))?,
        None => false,
    };
    Ok(FilterSpec {
        url,
        regex,
        case_sensitive,
    })
}

fn compile_filter(spec: &FilterSpec, require_capturing: bool) -> Result<Filter, ValidationError> {
    if let Some(regex_filter) = &spec.regex {
        if regex_filter.is_empty() {
            return Err(ValidationError::EmptyRegexFilter);
        }
        if !regex_filter.is_ascii() {
            return Err(ValidationError::NonAscii("regexFilter"));
        }
        let regex =
            Regex::compile_with_capturing(regex_filter, spec.case_sensitive, require_capturing)
                .map_err(|error| match error {
                    RegexError::Syntax => ValidationError::InvalidRegexFilter,
                    RegexError::TooLarge => ValidationError::RegexTooLarge,
                })?;
        return Ok(Filter::Regex {
            source: regex_filter.clone(),
            regex,
        });
    }
    if let Some(url_filter) = &spec.url {
        if url_filter.is_empty() {
            return Err(ValidationError::EmptyUrlFilter);
        }
        if !url_filter.is_ascii() {
            return Err(ValidationError::NonAscii("urlFilter"));
        }
        let filter = UrlFilter::parse(url_filter, spec.case_sensitive).map_err(
            |UrlFilterError::SubdomainAnchorFollowedByWildcard| ValidationError::InvalidUrlFilter,
        )?;
        return Ok(Filter::Pattern {
            source: url_filter.clone(),
            filter,
        });
    }
    Ok(Filter::All)
}

struct DomainFilters {
    initiator: Option<Vec<String>>,
    excluded_initiator: Option<Vec<String>>,
    request: Option<Vec<String>>,
    excluded_request: Option<Vec<String>>,
    top: Option<Vec<String>>,
    excluded_top: Option<Vec<String>>,
}

struct ResolvedDomains {
    initiator: DomainList,
    excluded_initiator: DomainList,
    request: DomainList,
    excluded_request: DomainList,
    top: DomainList,
    excluded_top: DomainList,
}

fn parse_domain_filters(
    object: &serde_json::Map<String, Value>,
) -> Result<DomainFilters, ValidationError> {
    let domains = optional_string_list(object.get("domains"), "domains")?;
    let initiator = optional_string_list(object.get("initiatorDomains"), "initiatorDomains")?;
    let excluded_domains = optional_string_list(object.get("excludedDomains"), "excludedDomains")?;
    let excluded_initiator = optional_string_list(
        object.get("excludedInitiatorDomains"),
        "excludedInitiatorDomains",
    )?;
    if domains.is_some() && initiator.is_some() {
        return Err(ValidationError::DomainsAndInitiatorDomainsBothSpecified);
    }
    if excluded_domains.is_some() && excluded_initiator.is_some() {
        return Err(ValidationError::ExcludedDomainsAndExcludedInitiatorDomainsBothSpecified);
    }
    if domains.as_ref().is_some_and(Vec::is_empty) {
        return Err(ValidationError::EmptyList("domains"));
    }
    if initiator.as_ref().is_some_and(Vec::is_empty) {
        return Err(ValidationError::EmptyList("initiatorDomains"));
    }
    let request = optional_string_list(object.get("requestDomains"), "requestDomains")?;
    if request.as_ref().is_some_and(Vec::is_empty) {
        return Err(ValidationError::EmptyList("requestDomains"));
    }
    let excluded_request = optional_string_list(
        object.get("excludedRequestDomains"),
        "excludedRequestDomains",
    )?;
    let top = optional_string_list(object.get("topDomains"), "topDomains")?;
    if top.as_ref().is_some_and(Vec::is_empty) {
        return Err(ValidationError::EmptyList("topDomains"));
    }
    let excluded_top =
        optional_string_list(object.get("excludedTopDomains"), "excludedTopDomains")?;
    Ok(DomainFilters {
        initiator: initiator.or(domains),
        excluded_initiator: excluded_initiator.or(excluded_domains),
        request,
        excluded_request,
        top,
        excluded_top,
    })
}

impl DomainFilters {
    fn resolve(self) -> Result<ResolvedDomains, ValidationError> {
        Ok(ResolvedDomains {
            initiator: parse_domain_list(
                self.initiator,
                ValidationError::NonAscii("initiatorDomains"),
            )?,
            excluded_initiator: parse_domain_list(
                self.excluded_initiator,
                ValidationError::NonAscii("excludedInitiatorDomains"),
            )?,
            request: parse_domain_list(self.request, ValidationError::NonAscii("requestDomains"))?,
            excluded_request: parse_domain_list(
                self.excluded_request,
                ValidationError::NonAscii("excludedRequestDomains"),
            )?,
            top: parse_domain_list(self.top, ValidationError::NonAscii("topDomains"))?,
            excluded_top: parse_domain_list(
                self.excluded_top,
                ValidationError::NonAscii("excludedTopDomains"),
            )?,
        })
    }
}

fn parse_domain_type(
    value: Option<&Value>,
) -> Result<Option<crate::rule::DomainType>, ValidationError> {
    match value {
        Some(Value::String(value)) => Ok(Some(match value.as_str() {
            "firstParty" => crate::rule::DomainType::FirstParty,
            "thirdParty" => crate::rule::DomainType::ThirdParty,
            other => {
                return Err(ValidationError::UnknownValue {
                    key: "domain type",
                    value: other.to_owned(),
                });
            }
        })),
        Some(_) => Err(ValidationError::InvalidType("domainType")),
        None => Ok(None),
    }
}

fn parse_tab_ids(
    object: &serde_json::Map<String, Value>,
    kind: RulesetKind,
) -> Result<(Vec<i64>, Vec<i64>), ValidationError> {
    let tab_ids = optional_integer_list(object.get("tabIds"), "tabIds")?.unwrap_or_default();
    if object.get("tabIds").is_some() && tab_ids.is_empty() {
        return Err(ValidationError::EmptyList("tabIds"));
    }
    let mut excluded_tab_ids =
        optional_integer_list(object.get("excludedTabIds"), "excludedTabIds")?.unwrap_or_default();
    if kind != RulesetKind::Session
        && (object.get("tabIds").is_some() || object.get("excludedTabIds").is_some())
    {
        return Err(ValidationError::TabIdsOnNonSessionRule);
    }
    if tab_ids.iter().any(|id| excluded_tab_ids.contains(id)) {
        return Err(ValidationError::TabIdDuplicated);
    }
    if !tab_ids.is_empty() {
        excluded_tab_ids.clear();
    }
    Ok((tab_ids, excluded_tab_ids))
}

fn parse_response_header_conditions(
    object: &serde_json::Map<String, Value>,
) -> Result<(Vec<HeaderCondition>, Vec<HeaderCondition>), ValidationError> {
    let response_headers = match object.get("responseHeaders") {
        Some(value) => {
            let list = value
                .as_array()
                .ok_or(ValidationError::InvalidType("responseHeaders"))?;
            if list.is_empty() {
                return Err(ValidationError::EmptyList("responseHeaders"));
            }
            parse_header_conditions(list, false)?
        }
        None => Vec::new(),
    };
    let excluded_response_headers = match object.get("excludedResponseHeaders") {
        Some(value) => {
            let list = value
                .as_array()
                .ok_or(ValidationError::InvalidType("excludedResponseHeaders"))?;
            if list.is_empty() {
                return Err(ValidationError::EmptyList("excludedResponseHeaders"));
            }
            parse_header_conditions(list, true)?
        }
        None => Vec::new(),
    };
    for excluded in &excluded_response_headers {
        if excluded.has_no_value_conditions()
            && response_headers
                .iter()
                .any(|included| included.header() == excluded.header())
        {
            return Err(ValidationError::MatchingResponseHeaderDuplicated);
        }
    }
    Ok((response_headers, excluded_response_headers))
}
fn parse_domain_list(
    domains: Option<Vec<String>>,
    error: ValidationError,
) -> Result<DomainList, ValidationError> {
    let Some(domains) = domains else {
        return Ok(DomainList::default());
    };
    if domains.iter().any(|domain| !domain.is_ascii()) {
        return Err(error);
    }
    Ok(DomainList::new(&domains))
}

fn parse_resource_types(
    included: Option<&Value>,
    excluded: Option<&Value>,
) -> Result<u16, ValidationError> {
    let include = parse_resource_type_list(included)?;
    let exclude = parse_resource_type_list(excluded)?;
    if let Some(include) = include {
        if include == 0 {
            return Err(ValidationError::EmptyList("resourceTypes"));
        }
        if include & exclude.unwrap_or(0) != 0 {
            return Err(ValidationError::ResourceTypeDuplicated);
        }
        return Ok(include);
    }
    let Some(exclude) = exclude else {
        return Ok(RESOURCE_TYPE_ANY & !ResourceType::MainFrame.bit());
    };
    if exclude == RESOURCE_TYPE_ANY {
        return Err(ValidationError::NoApplicableResourceTypes);
    }
    Ok(RESOURCE_TYPE_ANY & !exclude)
}

fn parse_resource_type_list(value: Option<&Value>) -> Result<Option<u16>, ValidationError> {
    let Some(value) = value else {
        return Ok(None);
    };
    let list = value
        .as_array()
        .ok_or(ValidationError::InvalidType("resourceTypes"))?;
    let mut mask = 0;
    for item in list {
        let Some(name) = item.as_str() else {
            return Err(ValidationError::InvalidType("resourceTypes"));
        };
        let resource_type = ResourceType::parse(name).ok_or(ValidationError::UnknownValue {
            key: "resource type",
            value: name.to_owned(),
        })?;
        mask |= resource_type.bit();
    }
    Ok(Some(mask))
}

fn parse_request_methods(
    included: Option<&Value>,
    excluded: Option<&Value>,
) -> Result<u16, ValidationError> {
    let include = parse_method_list(included)?;
    let exclude = parse_method_list(excluded)?;
    if let Some(include) = include {
        if include == 0 {
            return Err(ValidationError::EmptyList("requestMethods"));
        }
        if include & exclude.unwrap_or(0) != 0 {
            return Err(ValidationError::RequestMethodDuplicated);
        }
        return Ok(include);
    }
    Ok(match exclude {
        Some(exclude) => METHOD_ANY & !exclude,
        None => METHOD_ANY,
    })
}

fn parse_method_list(value: Option<&Value>) -> Result<Option<u16>, ValidationError> {
    let Some(value) = value else {
        return Ok(None);
    };
    let list = value
        .as_array()
        .ok_or(ValidationError::InvalidType("requestMethods"))?;
    let mut mask = 0;
    for item in list {
        let Some(name) = item.as_str() else {
            return Err(ValidationError::InvalidType("requestMethods"));
        };
        let method = Method::parse(name).ok_or(ValidationError::UnknownValue {
            key: "request method",
            value: name.to_owned(),
        })?;
        mask |= method.bit();
    }
    Ok(Some(mask))
}

fn parse_header_conditions(
    list: &[Value],
    excluded: bool,
) -> Result<Vec<HeaderCondition>, ValidationError> {
    let mut conditions = Vec::new();
    for value in list {
        let object = value.as_object().ok_or(ValidationError::NotAnObject)?;
        let header = object
            .get("header")
            .ok_or(ValidationError::MissingKey("header"))?
            .as_str()
            .ok_or(ValidationError::InvalidType("header"))?;
        if !is_valid_header_name(header) {
            return Err(if excluded {
                ValidationError::InvalidMatchingExcludedResponseHeaderName
            } else {
                ValidationError::InvalidMatchingResponseHeaderName
            });
        }
        let values = optional_string_list(object.get("values"), "values")?.unwrap_or_default();
        let excluded_values = optional_string_list(object.get("excludedValues"), "excludedValues")?
            .unwrap_or_default();
        if values
            .iter()
            .chain(excluded_values.iter())
            .any(|value| !is_valid_header_value(value))
        {
            return Err(ValidationError::InvalidMatchingResponseHeaderValue);
        }
        conditions.push(HeaderCondition::new(header, &values, &excluded_values));
    }
    Ok(conditions)
}

fn parse_action(
    value: &Value,
    extension_base: &Url,
    condition: &ParsedCondition,
) -> Result<Action, ValidationError> {
    let object = value.as_object().ok_or(ValidationError::NotAnObject)?;
    let action_type = object
        .get("type")
        .ok_or(ValidationError::MissingKey("type"))?
        .as_str()
        .ok_or(ValidationError::InvalidType("type"))?;
    match action_type {
        "block" => Ok(Action::Block),
        "allow" => Ok(Action::Allow),
        "allowAllRequests" => Ok(Action::AllowAllRequests),
        "upgradeScheme" => Ok(Action::UpgradeScheme),
        "redirect" => {
            let redirect = object
                .get("redirect")
                .ok_or(ValidationError::InvalidRedirect)?;
            Ok(Action::Redirect(parse_redirect(
                redirect,
                extension_base,
                condition,
            )?))
        }
        "modifyHeaders" => {
            if condition.has_response_header_conditions() && object.get("requestHeaders").is_some()
            {
                return Err(ValidationError::ResponseHeaderRuleCannotModifyRequestHeaders);
            }
            parse_modify_headers(object)
        }
        other => Err(ValidationError::UnknownValue {
            key: "action type",
            value: other.to_owned(),
        }),
    }
}

fn parse_redirect(
    value: &Value,
    extension_base: &Url,
    condition: &ParsedCondition,
) -> Result<Redirect, ValidationError> {
    let object = value.as_object().ok_or(ValidationError::NotAnObject)?;
    if let Some(url) = optional_string(object.get("url"), "url")? {
        let url = Url::parse(url).map_err(|_| ValidationError::InvalidRedirectUrl)?;
        if url.scheme() == "javascript" {
            return Err(ValidationError::JavascriptRedirect);
        }
        return Ok(Redirect::Url(url));
    }
    if let Some(path) = optional_string(object.get("extensionPath"), "extensionPath")? {
        if !path.starts_with('/') {
            return Err(ValidationError::InvalidExtensionPath);
        }
        let url = extension_base
            .join(path)
            .map_err(|_| ValidationError::InvalidExtensionPath)?;
        // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/declarative_net_request/indexed_rule.cc;l=858 — the redirect must stay inside the extension's scheme and host; a chrome-extension origin is opaque, so it is compared by parts
        if url.scheme() != extension_base.scheme() || url.host_str() != extension_base.host_str() {
            return Err(ValidationError::InvalidExtensionPath);
        }
        return Ok(Redirect::ExtensionPath {
            url,
            path: path.to_owned(),
        });
    }
    if let Some(transform) = object.get("transform") {
        let transform = parse_transform(transform)?;
        return Ok(Redirect::Transform(transform));
    }
    if let Some(substitution) =
        optional_string(object.get("regexSubstitution"), "regexSubstitution")?
    {
        let Filter::Regex { regex, .. } = &condition.filter else {
            return Err(ValidationError::RegexSubstitutionWithoutFilter);
        };
        if substitution.is_empty() || !valid_rewrite(substitution, regex.capture_group_count()) {
            return Err(ValidationError::InvalidRegexSubstitution);
        }
        return Ok(Redirect::RegexSubstitution(substitution.to_owned()));
    }
    Err(ValidationError::InvalidRedirect)
}

fn parse_transform(value: &Value) -> Result<UrlTransform, ValidationError> {
    let object = value.as_object().ok_or(ValidationError::NotAnObject)?;
    let scheme = optional_string(object.get("scheme"), "scheme")?;
    if let Some(scheme) = scheme
        && !matches!(scheme, "http" | "https" | "ftp" | "chrome-extension")
    {
        return Err(ValidationError::InvalidTransformScheme);
    }
    let host = optional_string(object.get("host"), "host")?;
    let port = match optional_string(object.get("port"), "port")? {
        None => None,
        Some("") => Some(PortChange::Clear),
        Some(port) => {
            let value = port
                .parse::<u16>()
                .map_err(|_| ValidationError::InvalidTransformPort)?;
            Some(PortChange::Set(value))
        }
    };
    let path = match optional_string(object.get("path"), "path")? {
        None => None,
        Some("") => Some(ComponentChange::Clear),
        Some(path) => Some(ComponentChange::Set(path.to_owned())),
    };
    let query_parameter = optional_string(object.get("query"), "query")?;
    let query_transform = object.get("queryTransform");
    if query_parameter.is_some() && query_transform.is_some() {
        return Err(ValidationError::QueryAndTransformBothSpecified);
    }
    let query = match query_parameter {
        None => None,
        Some("") => Some(QueryChange::Clear),
        Some(query) => {
            let Some(query) = query.strip_prefix('?') else {
                return Err(ValidationError::InvalidTransformQuery);
            };
            Some(QueryChange::Set(query.to_owned()))
        }
    };
    let query = match (query, query_transform) {
        (Some(query), None) => Some(query),
        (None, Some(transform)) => Some(QueryChange::Transform(parse_query_transform(transform)?)),
        _ => None,
    };
    let fragment = match optional_string(object.get("fragment"), "fragment")? {
        None => None,
        Some("") => Some(ComponentChange::Clear),
        Some(fragment) => {
            let Some(fragment) = fragment.strip_prefix('#') else {
                return Err(ValidationError::InvalidTransformFragment);
            };
            Some(ComponentChange::Set(fragment.to_owned()))
        }
    };
    Ok(UrlTransform {
        scheme: scheme.map(str::to_owned),
        host: host.map(str::to_owned),
        port,
        path,
        query,
        fragment,
        username: optional_string(object.get("username"), "username")?.map(str::to_owned),
        password: optional_string(object.get("password"), "password")?.map(str::to_owned),
    })
}

fn parse_query_transform(value: &Value) -> Result<QueryTransform, ValidationError> {
    let object = value.as_object().ok_or(ValidationError::NotAnObject)?;
    let remove =
        optional_string_list(object.get("removeParams"), "removeParams")?.unwrap_or_default();
    let mut add_or_replace = Vec::new();
    if let Some(value) = object.get("addOrReplaceParams") {
        let list = value
            .as_array()
            .ok_or(ValidationError::InvalidType("addOrReplaceParams"))?;
        for item in list {
            let object = item.as_object().ok_or(ValidationError::NotAnObject)?;
            let key = object
                .get("key")
                .ok_or(ValidationError::MissingKey("key"))?
                .as_str()
                .ok_or(ValidationError::InvalidType("key"))?;
            let value = object
                .get("value")
                .ok_or(ValidationError::MissingKey("value"))?
                .as_str()
                .ok_or(ValidationError::InvalidType("value"))?;
            let replace_only = match object.get("replaceOnly") {
                Some(value) => value
                    .as_bool()
                    .ok_or(ValidationError::InvalidType("replaceOnly"))?,
                None => false,
            };
            add_or_replace.push(QueryParam {
                key: key.to_owned(),
                value: value.to_owned(),
                replace_only,
            });
        }
    }
    Ok(QueryTransform {
        remove,
        add_or_replace,
    })
}

fn parse_modify_headers(
    object: &serde_json::Map<String, Value>,
) -> Result<Action, ValidationError> {
    let request = object.get("requestHeaders");
    let response = object.get("responseHeaders");
    if request.is_none() && response.is_none() {
        return Err(ValidationError::NoHeadersToModifySpecified);
    }
    let request = match request {
        Some(value) => parse_modify_header_list(value, true)?,
        None => Vec::new(),
    };
    let response = match response {
        Some(value) => parse_modify_header_list(value, false)?,
        None => Vec::new(),
    };
    Ok(Action::ModifyHeaders { request, response })
}

fn parse_modify_header_list(
    value: &Value,
    request_headers: bool,
) -> Result<Vec<ModifyHeaderInfo>, ValidationError> {
    let list = value
        .as_array()
        .ok_or(ValidationError::InvalidType("headers"))?;
    if list.is_empty() {
        return Err(if request_headers {
            ValidationError::EmptyList("requestHeaders")
        } else {
            ValidationError::EmptyList("responseHeaders")
        });
    }
    let mut headers = Vec::new();
    for item in list {
        let object = item.as_object().ok_or(ValidationError::NotAnObject)?;
        let header = object
            .get("header")
            .ok_or(ValidationError::MissingKey("header"))?
            .as_str()
            .ok_or(ValidationError::InvalidType("header"))?
            .to_ascii_lowercase();
        if !is_valid_header_name(&header) {
            return Err(ValidationError::InvalidHeaderToModifyName);
        }
        if object.get("regexFilter").is_some() || object.get("regexSubstitution").is_some() {
            return Err(ValidationError::UnsupportedHeaderSubstitution);
        }
        let operation = object
            .get("operation")
            .ok_or(ValidationError::MissingKey("operation"))?
            .as_str()
            .ok_or(ValidationError::InvalidType("operation"))?;
        let operation =
            HeaderOperation::parse(operation).ok_or_else(|| ValidationError::UnknownValue {
                key: "header operation",
                value: operation.to_owned(),
            })?;
        let value = optional_string(object.get("value"), "value")?;
        if let Some(value) = value
            && !is_valid_header_value(value)
        {
            return Err(ValidationError::InvalidHeaderToModifyValue);
        }
        match operation {
            HeaderOperation::Remove => {
                if value.is_some() {
                    return Err(ValidationError::HeaderValuePresent);
                }
            }
            HeaderOperation::Append | HeaderOperation::Set => {
                if value.is_none() {
                    return Err(ValidationError::HeaderValueNotSpecified);
                }
                if request_headers
                    && operation == HeaderOperation::Append
                    && request_append_separator(&header).is_none()
                {
                    return Err(ValidationError::AppendInvalidRequestHeader);
                }
            }
        }
        headers.push(ModifyHeaderInfo {
            header,
            action: operation,
            value: value.map(str::to_owned),
        });
    }
    Ok(headers)
}

fn optional_string<'a>(
    value: Option<&'a Value>,
    key: &'static str,
) -> Result<Option<&'a str>, ValidationError> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) => Ok(Some(value.as_str())),
        Some(_) => Err(ValidationError::InvalidType(key)),
    }
}

fn optional_string_list(
    value: Option<&Value>,
    key: &'static str,
) -> Result<Option<Vec<String>>, ValidationError> {
    let Some(value) = value else {
        return Ok(None);
    };
    let list = value.as_array().ok_or(ValidationError::InvalidType(key))?;
    let mut strings = Vec::with_capacity(list.len());
    for item in list {
        let Some(item) = item.as_str() else {
            return Err(ValidationError::InvalidType(key));
        };
        strings.push(item.to_owned());
    }
    Ok(Some(strings))
}

fn optional_integer_list(
    value: Option<&Value>,
    key: &'static str,
) -> Result<Option<Vec<i64>>, ValidationError> {
    let Some(value) = value else {
        return Ok(None);
    };
    let list = value.as_array().ok_or(ValidationError::InvalidType(key))?;
    let mut integers = Vec::with_capacity(list.len());
    for item in list {
        let Some(item) = item.as_i64() else {
            return Err(ValidationError::InvalidType(key));
        };
        integers.push(item);
    }
    Ok(Some(integers))
}

// https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/declarative_net_request/declarative_net_request_api.cc;l=300 — getDynamicRules returns `ReadJSONRules()`'s typed `dnr_api::Rule` values, so this serializer is the return shape
// https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/declarative_net_request/file_backed_ruleset_source.cc;l=408 — persisted dynamic rules use the same schema `Rule::ToValue()` shape
// https://source.chromium.org/chromium/chromium/src/+/main:extensions/common/api/declarative_net_request.webidl;l=499
impl Rule {
    #[must_use]
    pub fn to_value(&self) -> Value {
        let mut object = Map::new();
        object.insert("id".to_owned(), Value::from(self.id.get()));
        if self.priority != 1 {
            object.insert("priority".to_owned(), Value::from(self.priority));
        }
        object.insert("condition".to_owned(), self.condition_to_value());
        object.insert("action".to_owned(), self.action_to_value());
        Value::Object(object)
    }

    fn condition_to_value(&self) -> Value {
        let mut condition = Map::new();
        match &self.filter {
            Filter::All => {}
            Filter::Pattern { source, filter } => {
                condition.insert("urlFilter".to_owned(), Value::from(source.clone()));
                if filter.is_case_sensitive() {
                    condition.insert("isUrlFilterCaseSensitive".to_owned(), Value::Bool(true));
                }
            }
            Filter::Regex { source, regex } => {
                condition.insert("regexFilter".to_owned(), Value::from(source.clone()));
                if regex.is_case_sensitive() {
                    condition.insert("isUrlFilterCaseSensitive".to_owned(), Value::Bool(true));
                }
            }
        }
        insert_domains(&mut condition, "initiatorDomains", &self.initiator_domains);
        insert_domains(
            &mut condition,
            "excludedInitiatorDomains",
            &self.excluded_initiator_domains,
        );
        insert_domains(&mut condition, "requestDomains", &self.request_domains);
        insert_domains(
            &mut condition,
            "excludedRequestDomains",
            &self.excluded_request_domains,
        );
        insert_domains(&mut condition, "topDomains", &self.top_domains);
        insert_domains(
            &mut condition,
            "excludedTopDomains",
            &self.excluded_top_domains,
        );
        if self.resource_types != RESOURCE_TYPE_ANY & !ResourceType::MainFrame.bit() {
            condition.insert(
                "resourceTypes".to_owned(),
                Value::Array(
                    ResourceType::ALL
                        .iter()
                        .filter(|resource| self.resource_types & resource.bit() != 0)
                        .map(|resource| Value::from(resource.as_str()))
                        .collect(),
                ),
            );
        }
        insert_request_methods(&mut condition, self.request_methods);
        if let Some(domain_type) = self.domain_type {
            condition.insert(
                "domainType".to_owned(),
                Value::from(match domain_type {
                    DomainType::FirstParty => "firstParty",
                    DomainType::ThirdParty => "thirdParty",
                }),
            );
        }
        if !self.tab_ids.is_empty() {
            condition.insert(
                "tabIds".to_owned(),
                Value::Array(self.tab_ids.iter().map(|id| Value::from(*id)).collect()),
            );
        }
        if !self.excluded_tab_ids.is_empty() {
            condition.insert(
                "excludedTabIds".to_owned(),
                Value::Array(
                    self.excluded_tab_ids
                        .iter()
                        .map(|id| Value::from(*id))
                        .collect(),
                ),
            );
        }
        if !self.response_headers.is_empty() {
            condition.insert(
                "responseHeaders".to_owned(),
                Value::Array(
                    self.response_headers
                        .iter()
                        .map(header_condition_to_value)
                        .collect(),
                ),
            );
        }
        if !self.excluded_response_headers.is_empty() {
            condition.insert(
                "excludedResponseHeaders".to_owned(),
                Value::Array(
                    self.excluded_response_headers
                        .iter()
                        .map(header_condition_to_value)
                        .collect(),
                ),
            );
        }
        Value::Object(condition)
    }

    fn action_to_value(&self) -> Value {
        let mut action = Map::new();
        match &self.action {
            Action::Block => {
                action.insert("type".to_owned(), Value::from("block"));
            }
            Action::Allow => {
                action.insert("type".to_owned(), Value::from("allow"));
            }
            Action::AllowAllRequests => {
                action.insert("type".to_owned(), Value::from("allowAllRequests"));
            }
            Action::UpgradeScheme => {
                action.insert("type".to_owned(), Value::from("upgradeScheme"));
            }
            Action::Redirect(redirect) => {
                action.insert("type".to_owned(), Value::from("redirect"));
                action.insert("redirect".to_owned(), redirect_to_value(redirect));
            }
            Action::ModifyHeaders { request, response } => {
                action.insert("type".to_owned(), Value::from("modifyHeaders"));
                if !request.is_empty() {
                    action.insert(
                        "requestHeaders".to_owned(),
                        Value::Array(request.iter().map(modify_header_to_value).collect()),
                    );
                }
                if !response.is_empty() {
                    action.insert(
                        "responseHeaders".to_owned(),
                        Value::Array(response.iter().map(modify_header_to_value).collect()),
                    );
                }
            }
        }
        Value::Object(action)
    }
}

fn insert_domains(object: &mut Map<String, Value>, key: &str, domains: &DomainList) {
    if domains.is_empty() {
        return;
    }
    object.insert(
        key.to_owned(),
        Value::Array(
            domains
                .domains()
                .iter()
                .map(|domain| Value::from(domain.clone()))
                .collect(),
        ),
    );
}

fn insert_request_methods(condition: &mut Map<String, Value>, methods: u16) {
    if methods == METHOD_ANY {
        return;
    }
    let excluded = methods & Method::NonHttp.bit() != 0;
    let selected: Vec<Value> = Method::ALL
        .iter()
        .filter(|method| {
            if excluded {
                methods & method.bit() == 0
            } else {
                methods & method.bit() != 0
            }
        })
        .map(|method| Value::from(method.as_str()))
        .collect();
    condition.insert(
        if excluded {
            "excludedRequestMethods".to_owned()
        } else {
            "requestMethods".to_owned()
        },
        Value::Array(selected),
    );
}

fn header_condition_to_value(condition: &HeaderCondition) -> Value {
    let mut object = Map::new();
    object.insert("header".to_owned(), Value::from(condition.header()));
    if !condition.values().is_empty() {
        object.insert(
            "values".to_owned(),
            Value::Array(
                condition
                    .values()
                    .iter()
                    .map(|value| Value::from(value.source()))
                    .collect(),
            ),
        );
    }
    if !condition.excluded_values().is_empty() {
        object.insert(
            "excludedValues".to_owned(),
            Value::Array(
                condition
                    .excluded_values()
                    .iter()
                    .map(|value| Value::from(value.source()))
                    .collect(),
            ),
        );
    }
    Value::Object(object)
}

fn redirect_to_value(redirect: &Redirect) -> Value {
    let mut object = Map::new();
    match redirect {
        Redirect::Url(url) => {
            object.insert("url".to_owned(), Value::from(url.as_str()));
        }
        Redirect::ExtensionPath { path, .. } => {
            object.insert("extensionPath".to_owned(), Value::from(path.clone()));
        }
        Redirect::Transform(transform) => {
            object.insert("transform".to_owned(), transform_to_value(transform));
        }
        Redirect::RegexSubstitution(substitution) => {
            object.insert(
                "regexSubstitution".to_owned(),
                Value::from(substitution.clone()),
            );
        }
    }
    Value::Object(object)
}

fn transform_to_value(transform: &UrlTransform) -> Value {
    let mut object = Map::new();
    if let Some(scheme) = &transform.scheme {
        object.insert("scheme".to_owned(), Value::from(scheme.clone()));
    }
    if let Some(host) = &transform.host {
        object.insert("host".to_owned(), Value::from(host.clone()));
    }
    if let Some(port) = &transform.port {
        let port = match port {
            PortChange::Clear => String::new(),
            PortChange::Set(port) => port.to_string(),
        };
        object.insert("port".to_owned(), Value::from(port));
    }
    if let Some(path) = &transform.path {
        let path = match path {
            ComponentChange::Clear => String::new(),
            ComponentChange::Set(path) => path.clone(),
        };
        object.insert("path".to_owned(), Value::from(path));
    }
    if let Some(query) = &transform.query {
        match query {
            QueryChange::Clear => {
                object.insert("query".to_owned(), Value::from(""));
            }
            QueryChange::Set(query) => {
                object.insert("query".to_owned(), Value::from(format!("?{query}")));
            }
            QueryChange::Transform(query) => {
                object.insert("queryTransform".to_owned(), query_transform_to_value(query));
            }
        }
    }
    if let Some(fragment) = &transform.fragment {
        let fragment = match fragment {
            ComponentChange::Clear => String::new(),
            ComponentChange::Set(fragment) => format!("#{fragment}"),
        };
        object.insert("fragment".to_owned(), Value::from(fragment));
    }
    if let Some(username) = &transform.username {
        object.insert("username".to_owned(), Value::from(username.clone()));
    }
    if let Some(password) = &transform.password {
        object.insert("password".to_owned(), Value::from(password.clone()));
    }
    Value::Object(object)
}

fn query_transform_to_value(transform: &QueryTransform) -> Value {
    let mut object = Map::new();
    if !transform.remove.is_empty() {
        object.insert(
            "removeParams".to_owned(),
            Value::Array(
                transform
                    .remove
                    .iter()
                    .map(|param| Value::from(param.clone()))
                    .collect(),
            ),
        );
    }
    if !transform.add_or_replace.is_empty() {
        object.insert(
            "addOrReplaceParams".to_owned(),
            Value::Array(
                transform
                    .add_or_replace
                    .iter()
                    .map(|param| {
                        let mut object = Map::new();
                        object.insert("key".to_owned(), Value::from(param.key.clone()));
                        object.insert("value".to_owned(), Value::from(param.value.clone()));
                        if param.replace_only {
                            object.insert("replaceOnly".to_owned(), Value::Bool(true));
                        }
                        Value::Object(object)
                    })
                    .collect(),
            ),
        );
    }
    Value::Object(object)
}

fn modify_header_to_value(header: &ModifyHeaderInfo) -> Value {
    let mut object = Map::new();
    object.insert("header".to_owned(), Value::from(header.header()));
    object.insert(
        "operation".to_owned(),
        Value::from(header.action().as_str()),
    );
    if let Some(value) = header.value() {
        object.insert("value".to_owned(), Value::from(value));
    }
    Value::Object(object)
}
