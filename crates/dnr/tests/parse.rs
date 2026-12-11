use dnr::{ParseOutcome, RulesetKind, ValidationError, parse_ruleset};
use url::Url;

fn base() -> Url {
    Url::parse("chrome-extension://abcdefghijklmnopqrstuvwxyzabcdef/").expect("base url")
}

fn parse(json: &str) -> ParseOutcome {
    parse_ruleset(RulesetKind::Static, &base(), json.as_bytes())
}

fn only_error(outcome: &ParseOutcome) -> &ValidationError {
    assert_eq!(outcome.errors.len(), 1, "expected exactly one error");
    &outcome.errors[0].reason
}

#[test]
fn catches_rejecting_a_minimal_rule() {
    let outcome = parse(r#"[{"id": 1, "action": {"type": "block"}, "condition": {}}]"#);
    assert!(outcome.ruleset_error.is_none());
    assert!(outcome.errors.is_empty());
    assert_eq!(outcome.rules.len(), 1);
    assert_eq!(outcome.rules[0].id().get(), 1);
    assert_eq!(outcome.rules[0].priority(), 1);
}

#[test]
fn catches_accepting_a_duplicate_id() {
    let outcome = parse(
        r#"[{"id": 7, "action": {"type": "block"}, "condition": {}},
             {"id": 7, "action": {"type": "allow"}, "condition": {}}]"#,
    );
    assert_eq!(outcome.rules.len(), 1);
    assert_eq!(
        only_error(&outcome),
        &ValidationError::DuplicateId(7),
        "the second rule with id 7 must be reported"
    );
    assert_eq!(outcome.errors[0].index, 1);
}

#[test]
fn catches_accepting_a_zero_id_or_priority() {
    let outcome = parse(r#"[{"id": 0, "action": {"type": "block"}, "condition": {}}]"#);
    assert_eq!(only_error(&outcome), &ValidationError::InvalidRuleId);
    let outcome =
        parse(r#"[{"id": 1, "priority": 0, "action": {"type": "block"}, "condition": {}}]"#);
    assert_eq!(only_error(&outcome), &ValidationError::InvalidPriority);
}

#[test]
fn catches_accepting_a_non_object_rule() {
    let outcome = parse(r"[3]");
    assert_eq!(only_error(&outcome), &ValidationError::NotAnObject);
}

#[test]
fn catches_accepting_a_non_array_ruleset() {
    let outcome = parse(r#"{"rules": []}"#);
    assert_eq!(outcome.ruleset_error, Some(dnr::RulesetError::NotAnArray));
    let outcome = parse("not json");
    assert_eq!(outcome.ruleset_error, Some(dnr::RulesetError::InvalidJson));
}

#[test]
fn catches_accepting_an_unknown_action_type() {
    let outcome = parse(r#"[{"id": 1, "action": {"type": "explode"}, "condition": {}}]"#);
    assert_eq!(
        only_error(&outcome),
        &ValidationError::UnknownValue {
            key: "action type",
            value: "explode".to_owned(),
        }
    );
}

#[test]
fn catches_accepting_both_filters() {
    let outcome = parse(
        r#"[{"id": 1, "action": {"type": "block"},
             "condition": {"urlFilter": "a.com", "regexFilter": "a\\.com"}}]"#,
    );
    assert_eq!(
        only_error(&outcome),
        &ValidationError::MultipleFiltersSpecified
    );
}

#[test]
fn catches_accepting_an_empty_or_non_ascii_url_filter() {
    let outcome =
        parse(r#"[{"id": 1, "action": {"type": "block"}, "condition": {"urlFilter": ""}}]"#);
    assert_eq!(only_error(&outcome), &ValidationError::EmptyUrlFilter);
    let outcome =
        parse(r#"[{"id": 1, "action": {"type": "block"}, "condition": {"urlFilter": "é"}}]"#);
    assert_eq!(
        only_error(&outcome),
        &ValidationError::NonAscii("urlFilter")
    );
}

#[test]
fn catches_accepting_a_subdomain_anchor_before_a_wildcard() {
    let outcome =
        parse(r#"[{"id": 1, "action": {"type": "block"}, "condition": {"urlFilter": "||*foo"}}]"#);
    assert_eq!(only_error(&outcome), &ValidationError::InvalidUrlFilter);
}

#[test]
fn catches_accepting_an_invalid_or_non_ascii_regex() {
    let outcome = parse(
        r#"[{"id": 1, "action": {"type": "block"}, "condition": {"regexFilter": "(?=lookahead)"}}]"#,
    );
    assert_eq!(only_error(&outcome), &ValidationError::InvalidRegexFilter);
    let outcome =
        parse(r#"[{"id": 1, "action": {"type": "block"}, "condition": {"regexFilter": "é"}}]"#);
    assert_eq!(
        only_error(&outcome),
        &ValidationError::NonAscii("regexFilter")
    );
}

#[test]
fn catches_accepting_a_substitution_without_a_filter() {
    let outcome = parse(
        r#"[{"id": 1, "action": {"type": "redirect", "redirect": {"regexSubstitution": "x"}},
             "condition": {"urlFilter": "a.com"}}]"#,
    );
    assert_eq!(
        only_error(&outcome),
        &ValidationError::RegexSubstitutionWithoutFilter
    );
}

#[test]
fn catches_accepting_an_empty_domain_list() {
    let outcome =
        parse(r#"[{"id": 1, "action": {"type": "block"}, "condition": {"domains": []}}]"#);
    assert_eq!(only_error(&outcome), &ValidationError::EmptyList("domains"));
    let outcome =
        parse(r#"[{"id": 1, "action": {"type": "block"}, "condition": {"excludedDomains": []}}]"#);
    assert!(outcome.errors.is_empty());
    assert_eq!(outcome.rules.len(), 1);
}

#[test]
fn catches_accepting_domains_with_initiator_domains() {
    let outcome = parse(
        r#"[{"id": 1, "action": {"type": "block"},
             "condition": {"domains": ["a.com"], "initiatorDomains": ["b.com"]}}]"#,
    );
    assert_eq!(
        only_error(&outcome),
        &ValidationError::DomainsAndInitiatorDomainsBothSpecified
    );
}

#[test]
fn catches_accepting_allow_all_requests_on_a_script() {
    let outcome = parse(
        r#"[{"id": 1, "action": {"type": "allowAllRequests"},
             "condition": {"resourceTypes": ["script"]}}]"#,
    );
    assert_eq!(
        only_error(&outcome),
        &ValidationError::InvalidAllowAllRequestsResourceType
    );
}

#[test]
fn catches_accepting_tab_ids_on_a_static_ruleset() {
    let outcome =
        parse(r#"[{"id": 1, "action": {"type": "block"}, "condition": {"tabIds": [3]}}]"#);
    assert_eq!(
        only_error(&outcome),
        &ValidationError::TabIdsOnNonSessionRule
    );
}

#[test]
fn catches_accepting_an_arbitrary_appended_request_header() {
    let outcome = parse(
        r#"[{"id": 1, "action": {"type": "modifyHeaders",
             "requestHeaders": [{"header": "x-custom", "operation": "append", "value": "v"}]}, "condition": {}}]"#,
    );
    assert_eq!(
        only_error(&outcome),
        &ValidationError::AppendInvalidRequestHeader
    );
    let outcome = parse(
        r#"[{"id": 1, "action": {"type": "modifyHeaders",
             "requestHeaders": [{"header": "accept", "operation": "append", "value": "v"}]}, "condition": {}}]"#,
    );
    assert!(outcome.errors.is_empty());
}

#[test]
fn catches_accepting_a_missing_or_extra_header_value() {
    let outcome = parse(
        r#"[{"id": 1, "action": {"type": "modifyHeaders",
             "responseHeaders": [{"header": "x-a", "operation": "remove", "value": "v"}]}, "condition": {}}]"#,
    );
    assert_eq!(only_error(&outcome), &ValidationError::HeaderValuePresent);
    let outcome = parse(
        r#"[{"id": 1, "action": {"type": "modifyHeaders",
             "responseHeaders": [{"header": "x-a", "operation": "set"}]}, "condition": {}}]"#,
    );
    assert_eq!(
        only_error(&outcome),
        &ValidationError::HeaderValueNotSpecified
    );
}

#[test]
fn catches_accepting_a_request_header_modification_on_a_response_header_rule() {
    let outcome = parse(
        r#"[{"id": 1, "action": {"type": "modifyHeaders",
             "requestHeaders": [{"header": "accept", "operation": "remove"}]},
             "condition": {"responseHeaders": [{"header": "x-a"}]}}]"#,
    );
    assert_eq!(
        only_error(&outcome),
        &ValidationError::ResponseHeaderRuleCannotModifyRequestHeaders
    );
}

#[test]
fn catches_accepting_a_response_header_matched_twice() {
    let outcome = parse(
        r#"[{"id": 1, "action": {"type": "block"},
             "condition": {"responseHeaders": [{"header": "x-a"}],
                           "excludedResponseHeaders": [{"header": "x-a"}]}}]"#,
    );
    assert_eq!(
        only_error(&outcome),
        &ValidationError::MatchingResponseHeaderDuplicated
    );
}

#[test]
fn catches_accepting_a_cross_origin_extension_path() {
    let outcome = parse(
        r#"[{"id": 1, "action": {"type": "redirect", "redirect": {"extensionPath": "/a.html"}},
             "condition": {}}]"#,
    );
    assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
    assert_eq!(outcome.rules.len(), 1);
    let outcome = parse(
        r#"[{"id": 1, "action": {"type": "redirect",
             "redirect": {"extensionPath": "https://evil.test/a.html"}}, "condition": {}}]"#,
    );
    assert_eq!(only_error(&outcome), &ValidationError::InvalidExtensionPath);
}

const ROUND_TRIP_RULES: &str = r##"[
    {"id": 1, "action": {"type": "block"}, "condition": {}},
    {"id": 2, "priority": 3, "action": {"type": "allow"},
     "condition": {"excludedResourceTypes": ["main_frame"]}},
    {"id": 3, "action": {"type": "allowAllRequests"},
     "condition": {"resourceTypes": ["main_frame", "sub_frame"]}},
    {"id": 4, "action": {"type": "upgradeScheme"},
     "condition": {"urlFilter": "||example.test/", "requestDomains": ["example.test"]}},
    {"id": 5, "priority": 7,
     "action": {"type": "redirect", "redirect": {"transform": {
         "scheme": "https", "host": "redirect.test", "port": "", "path": "/new",
         "query": "?a=1", "fragment": "#frag", "username": "u", "password": "p"}}},
     "condition": {
         "urlFilter": "||Example.test/path^", "isUrlFilterCaseSensitive": true,
         "initiatorDomains": ["a.test", "B.test"],
         "excludedInitiatorDomains": ["excluded.test"],
         "requestDomains": ["request.test"], "excludedRequestDomains": ["other.test"],
         "topDomains": ["top.test"], "excludedTopDomains": ["nottop.test"],
         "resourceTypes": ["script", "image"], "requestMethods": ["get", "post"],
         "domainType": "thirdParty",
         "responseHeaders": [{"header": "content-type", "values": ["text/*"],
                              "excludedValues": ["text/html"]}],
         "excludedResponseHeaders": [{"header": "cache-control"}]}},
    {"id": 6, "action": {"type": "redirect", "redirect": {"extensionPath": "/page.html"}},
     "condition": {"regexFilter": "^https://example\\.test/(.*)",
                   "regexSubstitution": "\\1"}},
    {"id": 7,
     "action": {"type": "modifyHeaders",
                "requestHeaders": [{"header": "x-remove", "operation": "remove"},
                                   {"header": "x-set", "operation": "set", "value": "one"}],
                "responseHeaders": [{"header": "x-append", "operation": "append",
                                     "value": "two"}]},
     "condition": {"urlFilter": "/path"}},
    {"id": 8, "action": {"type": "redirect", "redirect": {"url": "https://redirect.test/"}},
     "condition": {"excludedRequestMethods": ["get", "post"], "tabIds": [1, 2]}}
]"##;

#[test]
fn a_serialized_rule_parses_back_to_the_same_rule() {
    let values: Vec<serde_json::Value> =
        serde_json::from_str(ROUND_TRIP_RULES).expect("rules json");
    let rules =
        dnr::parse_rule_values(RulesetKind::Session, &base(), &values).expect("valid rules");
    let serialized: Vec<serde_json::Value> = rules.iter().map(dnr::Rule::to_value).collect();
    let reparsed = dnr::parse_rule_values(RulesetKind::Session, &base(), &serialized)
        .expect("serialized rules parse");
    assert_eq!(reparsed, rules);
}

#[test]
fn serializing_a_rule_drops_keys_the_idl_does_not_define() {
    let outcome = parse(
        r#"[{"id": 1, "unknown": 1,
             "action": {"type": "block", "unknown": 2},
             "condition": {"unknown": 3}}]"#,
    );
    assert!(outcome.errors.is_empty());
    let value = outcome.rules[0].to_value();
    assert!(value.get("unknown").is_none());
    assert!(value["action"].get("unknown").is_none());
    assert!(value["condition"].get("unknown").is_none());
}
