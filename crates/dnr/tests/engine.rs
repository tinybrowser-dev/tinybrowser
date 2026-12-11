use dnr::{
    ActionKind, DocumentKind, Engine, Evaluation, Extension, ExtensionId, FrameId, FrameState,
    HeaderList, HostAccess, Method, Request, RequestState, ResourceType, ResponseHeaders, Rule,
    Ruleset, RulesetId, RulesetKind, parse_ruleset,
};
use url::Url;

const BASE: &str = "chrome-extension://abcdefghijklmnopqrstuvwxyzabcdef/";

fn rules(json: &str) -> Vec<Rule> {
    let outcome = parse_ruleset(
        RulesetKind::Static,
        &Url::parse(BASE).expect("base"),
        json.as_bytes(),
    );
    assert_eq!(outcome.ruleset_error, None, "{:?}", outcome.ruleset_error);
    assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
    outcome.rules
}

fn id(letter: char) -> ExtensionId {
    ExtensionId::parse(&letter.to_string().repeat(32)).expect("valid extension id")
}

fn extension(letter: char, install_order: u64, rulesets: &[(&str, &str)]) -> Extension {
    Extension::new(
        id(letter),
        install_order,
        rulesets
            .iter()
            .map(|(id, json)| Ruleset::new(RulesetId::new(*id), RulesetKind::Static, rules(json)))
            .collect(),
        HostAccess::unrestricted(),
    )
}

fn build(extensions: Vec<Extension>) -> Engine {
    Engine::new(extensions).expect("valid engine")
}

fn url(text: &str) -> Url {
    Url::parse(text).expect("valid url")
}

fn request(text: &str, resource_type: ResourceType) -> Request {
    Request::new(url(text), Method::Get, resource_type)
}

fn evaluate(engine: &Engine, request: &Request) -> Evaluation {
    let mut state = RequestState::new();
    engine.evaluate(request, &FrameState::new(), &mut state)
}

fn expect_block(evaluation: &Evaluation) {
    let action = evaluation.action.as_ref().expect("an action");
    assert!(
        matches!(action.action, ActionKind::Block),
        "expected block, got {:?}",
        action.action
    );
}

fn expect_allow(evaluation: &Evaluation) {
    let action = evaluation.action.as_ref().expect("an action");
    assert!(action.is_allow(), "expected allow, got {:?}", action.action);
}

#[test]
fn catches_ignoring_the_allow_rank_at_equal_priority() {
    let engine = build(vec![extension(
        'a',
        1,
        &[(
            "r",
            r#"[{"id": 1, "action": {"type": "block"}, "condition": {"urlFilter": "example.com"}},
                {"id": 2, "action": {"type": "allow"}, "condition": {"urlFilter": "example.com"}}]"#,
        )],
    )]);
    let evaluation = evaluate(
        &engine,
        &request("https://example.com/a", ResourceType::Image),
    );
    expect_allow(&evaluation);
    assert_eq!(evaluation.action.expect("action").rule.get(), 2);
}

#[test]
fn catches_comparing_the_action_rank_before_the_rule_priority() {
    let engine = build(vec![extension(
        'a',
        1,
        &[(
            "r",
            r#"[{"id": 1, "priority": 2, "action": {"type": "block"},
                 "condition": {"urlFilter": "example.com"}},
                {"id": 2, "priority": 1, "action": {"type": "allow"},
                 "condition": {"urlFilter": "example.com"}}]"#,
        )],
    )]);
    expect_block(&evaluate(
        &engine,
        &request("https://example.com/a", ResourceType::Image),
    ));
}

#[test]
fn catches_comparing_rule_priority_across_extensions() {
    let engine = build(vec![
        extension(
            'a',
            1,
            &[(
                "r",
                r#"[{"id": 1, "action": {"type": "block"}, "condition": {"urlFilter": "example.com"}}]"#,
            )],
        ),
        extension(
            'b',
            2,
            &[(
                "r",
                r#"[{"id": 1, "priority": 9, "action": {"type": "allow"},
                     "condition": {"urlFilter": "example.com"}}]"#,
            )],
        ),
    ]);
    expect_block(&evaluate(
        &engine,
        &request("https://example.com/a", ResourceType::Image),
    ));
}

#[test]
fn catches_preferring_the_older_extension_on_an_action_class_tie() {
    let engine = build(vec![
        extension(
            'a',
            1,
            &[(
                "r",
                r#"[{"id": 1, "action": {"type": "redirect",
                     "redirect": {"url": "https://older.test/"}},
                     "condition": {"urlFilter": "example.com"}}]"#,
            )],
        ),
        extension(
            'b',
            2,
            &[(
                "r",
                r#"[{"id": 1, "action": {"type": "redirect",
                     "redirect": {"url": "https://newer.test/"}},
                     "condition": {"urlFilter": "example.com"}}]"#,
            )],
        ),
    ]);
    let evaluation = evaluate(
        &engine,
        &request("https://example.com/a", ResourceType::Image),
    );
    let action = evaluation.action.expect("action");
    assert_eq!(action.extension, id('b'));
    assert_eq!(
        action.action,
        ActionKind::Redirect {
            url: url("https://newer.test/")
        }
    );
}

#[test]
fn catches_matching_allow_all_requests_without_frame_scope() {
    let engine = build(vec![extension(
        'a',
        1,
        &[(
            "r",
            r#"[{"id": 1, "action": {"type": "block"}, "condition": {"urlFilter": "cdn.test"}},
                {"id": 2, "action": {"type": "allowAllRequests"},
                  "condition": {"urlFilter": "example.com", "resourceTypes": ["main_frame"]}}]"#,
        )],
    )]);
    let navigation = request("https://example.com/", ResourceType::MainFrame);
    let mut frames = FrameState::new();
    engine.record_navigation(
        &mut frames,
        FrameId::new(1),
        None,
        DocumentKind::Committed,
        &navigation,
        None,
    );
    assert!(frames.is_allowlisted(FrameId::new(1), &id('a')));

    let image = request("https://cdn.test/a.png", ResourceType::Image)
        .frame(FrameId::new(1))
        .initiator(url("https://example.com/"));
    let mut state = RequestState::new();
    let evaluation = engine.evaluate(&image, &frames, &mut state);
    expect_allow(&evaluation);

    let other = request("https://cdn.test/a.png", ResourceType::Image)
        .frame(FrameId::new(2))
        .initiator(url("https://other.test/"));
    let mut state = RequestState::new();
    expect_block(&engine.evaluate(&other, &frames, &mut state));
}

#[test]
fn catches_sharing_an_allow_all_requests_allowlist_across_extensions() {
    let engine = build(vec![
        extension(
            'a',
            1,
            &[(
                "r",
                r#"[{"id": 1, "action": {"type": "allowAllRequests"},
                     "condition": {"urlFilter": "example.com", "resourceTypes": ["main_frame"]}}]"#,
            )],
        ),
        extension(
            'b',
            2,
            &[(
                "r",
                r#"[{"id": 1, "action": {"type": "block"}, "condition": {"urlFilter": "cdn.test"}}]"#,
            )],
        ),
    ]);
    let navigation = request("https://example.com/", ResourceType::MainFrame);
    let mut frames = FrameState::new();
    engine.record_navigation(
        &mut frames,
        FrameId::new(1),
        None,
        DocumentKind::Committed,
        &navigation,
        None,
    );

    let image = request("https://cdn.test/a.png", ResourceType::Image)
        .frame(FrameId::new(1))
        .initiator(url("https://example.com/"));
    let mut state = RequestState::new();
    expect_block(&engine.evaluate(&image, &frames, &mut state));
}

#[test]
fn catches_dropping_the_parent_allowlist_on_a_child_navigation() {
    let engine = build(vec![extension(
        'a',
        1,
        &[(
            "r",
            r#"[{"id": 1, "action": {"type": "allowAllRequests"},
                 "condition": {"urlFilter": "example.com",
                               "resourceTypes": ["main_frame", "sub_frame"]}}]"#,
        )],
    )]);
    let navigation = request("https://example.com/", ResourceType::MainFrame);
    let mut frames = FrameState::new();
    engine.record_navigation(
        &mut frames,
        FrameId::new(1),
        None,
        DocumentKind::Committed,
        &navigation,
        None,
    );

    let child = request("https://example.com/child", ResourceType::SubFrame)
        .frame(FrameId::new(2))
        .top_frame(url("https://example.com/"));
    engine.record_navigation(
        &mut frames,
        FrameId::new(2),
        Some(FrameId::new(1)),
        DocumentKind::Committed,
        &child,
        None,
    );
    assert!(frames.is_allowlisted(FrameId::new(2), &id('a')));
}

#[test]
fn catches_granting_allow_all_requests_to_an_error_document() {
    let engine = build(vec![extension(
        'a',
        1,
        &[(
            "r",
            r#"[{"id": 1, "action": {"type": "block"}, "condition": {"urlFilter": "cdn.test"}},
                {"id": 2, "action": {"type": "allowAllRequests"},
                  "condition": {"urlFilter": "example.com",
                                "resourceTypes": ["main_frame", "sub_frame"]}}]"#,
        )],
    )]);
    let mut frames = FrameState::new();
    let failed = request("https://example.com/", ResourceType::MainFrame);
    engine.record_navigation(
        &mut frames,
        FrameId::new(1),
        None,
        DocumentKind::ErrorDocument,
        &failed,
        None,
    );
    assert!(!frames.is_allowlisted(FrameId::new(1), &id('a')));

    let image = request("https://cdn.test/a.png", ResourceType::Image)
        .frame(FrameId::new(1))
        .initiator(url("https://example.com/"));
    let mut state = RequestState::new();
    expect_block(&engine.evaluate(&image, &frames, &mut state));

    let parent = request("https://example.com/", ResourceType::MainFrame);
    engine.record_navigation(
        &mut frames,
        FrameId::new(3),
        None,
        DocumentKind::Committed,
        &parent,
        None,
    );
    engine.record_navigation(
        &mut frames,
        FrameId::new(4),
        Some(FrameId::new(3)),
        DocumentKind::ErrorDocument,
        &failed,
        None,
    );
    assert!(frames.is_allowlisted(FrameId::new(4), &id('a')));
}

#[test]
fn catches_indexing_response_header_rules_for_the_before_request_stage() {
    let engine = build(vec![extension(
        'a',
        1,
        &[(
            "r",
            r#"[{"id": 1, "action": {"type": "block"},
                 "condition": {"urlFilter": "example.com",
                               "responseHeaders": [{"header": "x-block"}]}}]"#,
        )],
    )]);
    let request = request("https://example.com/a", ResourceType::Image);
    let mut state = RequestState::new();
    assert!(
        engine
            .evaluate(&request, &FrameState::new(), &mut state)
            .action
            .is_none()
    );

    let headers = ResponseHeaders::from_pairs([("x-block", "1")]);
    let mut state = RequestState::new();
    let evaluation = engine.evaluate_response(&request, &headers, &FrameState::new(), &mut state);
    expect_block(&evaluation);
}

#[test]
fn catches_ignoring_response_header_values() {
    let engine = build(vec![extension(
        'a',
        1,
        &[(
            "r",
            r#"[{"id": 1, "action": {"type": "block"},
                 "condition": {"responseHeaders": [{"header": "x-a", "values": ["bad*"]}]}}]"#,
        )],
    )]);
    let request = request("https://example.com/a", ResourceType::Image);
    let with_bad = ResponseHeaders::from_pairs([("X-A", "BAD value")]);
    let mut state = RequestState::new();
    expect_block(&engine.evaluate_response(&request, &with_bad, &FrameState::new(), &mut state));
    let with_good = ResponseHeaders::from_pairs([("x-a", "good")]);
    let mut state = RequestState::new();
    assert!(
        engine
            .evaluate_response(&request, &with_good, &FrameState::new(), &mut state)
            .action
            .is_none()
    );
}

#[test]
fn catches_dropping_the_cached_allow_between_stages() {
    let engine = build(vec![extension(
        'a',
        1,
        &[(
            "r",
            r#"[{"id": 1, "priority": 3, "action": {"type": "allow"},
                 "condition": {"urlFilter": "example.com"}},
                {"id": 2, "priority": 2, "action": {"type": "block"},
                 "condition": {"urlFilter": "example.com",
                               "responseHeaders": [{"header": "x-a"}]}}]"#,
        )],
    )]);
    let request = request("https://example.com/a", ResourceType::Image);
    let mut state = RequestState::new();
    expect_allow(&engine.evaluate(&request, &FrameState::new(), &mut state));
    let headers = ResponseHeaders::from_pairs([("x-a", "1")]);
    expect_allow(&engine.evaluate_response(&request, &headers, &FrameState::new(), &mut state));
}

#[test]
fn catches_applying_a_set_after_another_extensions_append() {
    let engine = build(vec![
        extension(
            'b',
            2,
            &[(
                "r",
                r#"[{"id": 1, "action": {"type": "modifyHeaders",
                     "responseHeaders": [{"header": "x-a", "operation": "append", "value": "b"}]},
                     "condition": {"urlFilter": "example.com"}}]"#,
            )],
        ),
        extension(
            'a',
            1,
            &[(
                "r",
                r#"[{"id": 1, "action": {"type": "modifyHeaders",
                     "responseHeaders": [{"header": "x-a", "operation": "set", "value": "c"}]},
                     "condition": {"urlFilter": "example.com"}}]"#,
            )],
        ),
    ]);
    let evaluation = evaluate(
        &engine,
        &request("https://example.com/a", ResourceType::Image),
    );
    let mut headers = HeaderList::from_pairs([("x-a", "a")]);
    headers.apply(&evaluation.header_operations);
    assert_eq!(headers.values("x-a").collect::<Vec<_>>(), ["a, b"]);
}

#[test]
fn catches_rejecting_a_same_extension_append_after_a_set() {
    let engine = build(vec![extension(
        'a',
        1,
        &[(
            "r",
            r#"[{"id": 2, "priority": 2, "action": {"type": "modifyHeaders",
                 "responseHeaders": [{"header": "x-a", "operation": "set", "value": "b"}]},
                 "condition": {"urlFilter": "example.com"}},
                {"id": 1, "priority": 1, "action": {"type": "modifyHeaders",
                 "responseHeaders": [{"header": "x-a", "operation": "append", "value": "c"}]},
                 "condition": {"urlFilter": "example.com"}}]"#,
        )],
    )]);
    let evaluation = evaluate(
        &engine,
        &request("https://example.com/a", ResourceType::Image),
    );
    let mut headers = HeaderList::from_pairs([("x-a", "a")]);
    headers.apply(&evaluation.header_operations);
    assert_eq!(headers.values("x-a").collect::<Vec<_>>(), ["b, c"]);
}

#[test]
fn catches_resurrecting_a_removed_header() {
    let engine = build(vec![extension(
        'a',
        1,
        &[(
            "r",
            r#"[{"id": 2, "priority": 2, "action": {"type": "modifyHeaders",
                 "responseHeaders": [{"header": "x-a", "operation": "remove"}]},
                 "condition": {"urlFilter": "example.com"}},
                {"id": 1, "priority": 1, "action": {"type": "modifyHeaders",
                 "responseHeaders": [{"header": "x-a", "operation": "append", "value": "c"}]},
                 "condition": {"urlFilter": "example.com"}}]"#,
        )],
    )]);
    let evaluation = evaluate(
        &engine,
        &request("https://example.com/a", ResourceType::Image),
    );
    let mut headers = HeaderList::from_pairs([("x-a", "a")]);
    headers.apply(&evaluation.header_operations);
    assert_eq!(
        headers.values("x-a").collect::<Vec<_>>(),
        Vec::<&str>::new()
    );
}

#[test]
fn catches_dropping_a_response_header_operation_from_the_before_request_actions() {
    let engine = build(vec![extension(
        'a',
        1,
        &[(
            "r",
            r#"[{"id": 1, "action": {"type": "modifyHeaders",
                 "responseHeaders": [{"header": "x-a", "operation": "set", "value": "b"}]},
                 "condition": {"urlFilter": "example.com"}}]"#,
        )],
    )]);
    let request = request("https://example.com/a", ResourceType::Image);
    let mut state = RequestState::new();
    let before = engine.evaluate(&request, &FrameState::new(), &mut state);
    assert_eq!(
        before.header_operations.len(),
        1,
        "the rule matches before the request and carries its response operation"
    );
    let headers = ResponseHeaders::from_pairs([("x-a", "a")]);
    let response = engine.evaluate_response(&request, &headers, &FrameState::new(), &mut state);
    let mut list = HeaderList::from_pairs([("x-a", "a")]);
    list.apply(&response.header_operations);
    assert_eq!(list.values("x-a").collect::<Vec<_>>(), ["b"]);
}

#[test]
fn catches_requiring_host_access_for_a_plain_declarative_net_request_block() {
    let engine = Engine::new(vec![Extension::new(
        id('a'),
        1,
        vec![Ruleset::new(
            RulesetId::new("r"),
            RulesetKind::Static,
            rules(
                r#"[{"id": 1, "action": {"type": "block"}, "condition": {"urlFilter": "example.com"}}]"#,
            ),
        )],
        HostAccess::new(false, Vec::new()),
    )])
    .expect("valid engine");
    let evaluation = evaluate(
        &engine,
        &request("https://example.com/a", ResourceType::Image),
    );
    expect_block(&evaluation);
}

#[test]
fn catches_granting_a_plain_declarative_net_request_redirect_without_host_access() {
    let engine = Engine::new(vec![Extension::new(
        id('a'),
        1,
        vec![Ruleset::new(
            RulesetId::new("r"),
            RulesetKind::Static,
            rules(
                r#"[{"id": 1, "action": {"type": "redirect", "redirect": {"url": "https://example.org/"}},
                     "condition": {"urlFilter": "example.com"}}]"#,
            ),
        )],
        HostAccess::new(false, Vec::new()),
    )])
    .expect("valid engine");
    let evaluation = evaluate(
        &engine,
        &request("https://example.com/a", ResourceType::Image),
    );
    assert!(evaluation.action.is_none(), "{evaluation:?}");
}

#[test]
fn catches_applying_plain_declarative_net_request_headers_without_host_access() {
    let engine = Engine::new(vec![Extension::new(
        id('a'),
        1,
        vec![Ruleset::new(
            RulesetId::new("r"),
            RulesetKind::Static,
            rules(
                r#"[{"id": 1, "action": {"type": "modifyHeaders",
                     "requestHeaders": [{"header": "x-a", "operation": "set", "value": "b"}]},
                     "condition": {"urlFilter": "example.com"}}]"#,
            ),
        )],
        HostAccess::new(false, Vec::new()),
    )])
    .expect("valid engine");
    let evaluation = evaluate(
        &engine,
        &request("https://example.com/a", ResourceType::Image),
    );
    assert!(evaluation.header_operations.is_empty(), "{evaluation:?}");
}

#[test]
fn catches_granting_a_with_host_access_block_without_host_access() {
    let engine = Engine::new(vec![Extension::new(
        id('a'),
        1,
        vec![Ruleset::new(
            RulesetId::new("r"),
            RulesetKind::Static,
            rules(
                r#"[{"id": 1, "action": {"type": "block"}, "condition": {"urlFilter": "example.com"}}]"#,
            ),
        )],
        HostAccess::new(true, Vec::new()),
    )])
    .expect("valid engine");
    let evaluation = evaluate(
        &engine,
        &request("https://example.com/a", ResourceType::Image),
    );
    assert!(evaluation.action.is_none(), "{evaluation:?}");
}

#[test]
fn catches_reading_subresource_access_from_the_initiator_only() {
    let pattern = extensions::MatchPattern::parse("https://sub.example.com/*").expect("pattern");
    let engine = Engine::new(vec![Extension::new(
        id('a'),
        1,
        vec![Ruleset::new(
            RulesetId::new("r"),
            RulesetKind::Static,
            rules(
                r#"[{"id": 1, "action": {"type": "block"}, "condition": {"urlFilter": "cdn.test"}}]"#,
            ),
        )],
        HostAccess::new(true, vec![pattern]),
    )])
    .expect("valid engine");
    let subresource = request("https://cdn.test/a.js", ResourceType::Script)
        .initiator(url("https://sub.example.com/page"));
    expect_block(&evaluate(&engine, &subresource));

    let navigation = request("https://cdn.test/a.js", ResourceType::MainFrame)
        .initiator(url("https://sub.example.com/page"));
    assert!(
        evaluate(&engine, &navigation).action.is_none(),
        "a navigation needs the request URL, not the initiator"
    );
}

#[test]
fn catches_matching_a_request_initiated_by_another_extension() {
    let engine = build(vec![extension(
        'a',
        1,
        &[(
            "r",
            r#"[{"id": 1, "action": {"type": "block"},
                 "condition": {"urlFilter": "cdn.test", "resourceTypes": ["main_frame", "script"]}}]"#,
        )],
    )]);
    let foreign = request("https://cdn.test/a.js", ResourceType::Script).initiator(url(
        "chrome-extension://bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb/a.js",
    ));
    assert!(
        evaluate(&engine, &foreign).action.is_none(),
        "another extension's request is invisible"
    );

    let own = request("https://cdn.test/a.js", ResourceType::Script).initiator(url(
        "chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/a.js",
    ));
    assert!(
        evaluate(&engine, &own).action.is_some(),
        "an extension's own request is visible"
    );

    let navigation = request("https://cdn.test/", ResourceType::MainFrame)
        .initiator(url("chrome-extension://bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb/"));
    assert!(
        evaluate(&engine, &navigation).action.is_some(),
        "a main frame navigation is visible to every extension"
    );
}

#[test]
fn catches_ignoring_the_allow_priority_in_header_collection() {
    let engine = build(vec![extension(
        'a',
        1,
        &[(
            "r",
            r#"[{"id": 1, "priority": 5, "action": {"type": "allow"},
                 "condition": {"urlFilter": "example.com"}},
                {"id": 2, "priority": 1, "action": {"type": "modifyHeaders",
                 "responseHeaders": [{"header": "x-a", "operation": "set", "value": "b"}]},
                 "condition": {"urlFilter": "example.com"}}]"#,
        )],
    )]);
    let evaluation = evaluate(
        &engine,
        &request("https://example.com/a", ResourceType::Image),
    );
    assert_eq!(evaluation.header_operations.len(), 0);
}

#[test]
fn catches_emitting_request_header_operations_in_the_response_stage() {
    let engine = build(vec![extension(
        'a',
        1,
        &[(
            "r",
            r#"[{"id": 1, "action": {"type": "modifyHeaders",
                 "requestHeaders": [{"header": "accept", "operation": "append",
                                     "value": "text/plain"}]},
                 "condition": {"urlFilter": "example.com"}}]"#,
        )],
    )]);
    let request = request("https://example.com/a", ResourceType::Image);
    let mut state = RequestState::new();
    let evaluation = engine.evaluate(&request, &FrameState::new(), &mut state);
    assert_eq!(evaluation.header_operations.len(), 1);

    let headers = ResponseHeaders::new();
    let mut state = RequestState::new();
    let evaluation = engine.evaluate_response(&request, &headers, &FrameState::new(), &mut state);
    assert_eq!(evaluation.header_operations.len(), 0);
}

#[test]
fn catches_leaving_the_query_untouched_in_a_transform() {
    let engine = build(vec![extension(
        'a',
        1,
        &[(
            "r",
            r#"[{"id": 1, "action": {"type": "redirect", "redirect": {"transform": {
                 "host": "cdn.test", "queryTransform": {
                   "removeParams": ["drop"],
                   "addOrReplaceParams": [{"key": "keep", "value": "new"},
                                          {"key": "add", "value": "1"}]}}}},
                 "condition": {"urlFilter": "example.com"}}]"#,
        )],
    )]);
    let evaluation = evaluate(
        &engine,
        &request(
            "https://example.com/a?keep=old&drop=1&other=2",
            ResourceType::Image,
        ),
    );
    let action = evaluation.action.expect("action");
    assert_eq!(
        action.action,
        ActionKind::Redirect {
            url: url("https://cdn.test/a?keep=new&other=2&add=1")
        }
    );
}

#[test]
fn catches_rewriting_every_regex_match() {
    let engine = build(vec![extension(
        'a',
        1,
        &[(
            "r",
            r#"[{"id": 1, "action": {"type": "redirect",
                 "redirect": {"regexSubstitution": "https://cdn.test/\\1"}},
                 "condition": {"regexFilter": "^https://(example\\.com/a)"}}]"#,
        )],
    )]);
    let evaluation = evaluate(
        &engine,
        &request("https://example.com/a", ResourceType::Image),
    );
    let action = evaluation.action.expect("action");
    assert_eq!(
        action.action,
        ActionKind::Redirect {
            url: url("https://cdn.test/example.com/a")
        }
    );
}

#[test]
fn catches_upgrading_a_non_http_scheme() {
    let engine = build(vec![extension(
        'a',
        1,
        &[(
            "r",
            r#"[{"id": 1, "action": {"type": "upgradeScheme"}, "condition": {}}]"#,
        )],
    )]);
    let evaluation = evaluate(
        &engine,
        &request("http://example.com/a", ResourceType::Image),
    );
    assert_eq!(
        evaluation.action.expect("action").action,
        ActionKind::UpgradeScheme {
            url: url("https://example.com/a")
        }
    );
    let evaluation = evaluate(
        &engine,
        &request("ws://example.com/a", ResourceType::WebSocket),
    );
    assert!(evaluation.action.is_none());
}

#[test]
fn catches_dropping_a_url_filter_anchor_or_the_case_fold() {
    let engine = build(vec![extension(
        'a',
        1,
        &[(
            "r",
            r#"[{"id": 1, "action": {"type": "block"}, "condition": {"urlFilter": "||EXAMPLE.com^"}},
                {"id": 2, "action": {"type": "block"}, "condition": {"urlFilter": "|https://other.test/"}},
                {"id": 3, "action": {"type": "block"}, "condition": {"urlFilter": "/end|"}}]"#,
        )],
    )]);
    expect_block(&evaluate(
        &engine,
        &request("https://EXAMPLE.com/path", ResourceType::Image),
    ));
    let evaluation = evaluate(
        &engine,
        &request("https://notexample.com/", ResourceType::Image),
    );
    assert!(evaluation.action.is_none(), "{:?}", evaluation.action);
    let evaluation = evaluate(
        &engine,
        &request("https://other.test/x", ResourceType::Image),
    );
    expect_block(&evaluation);
    let evaluation = evaluate(
        &engine,
        &request("http://other.test/x", ResourceType::Image),
    );
    assert_ne!(
        evaluation.action.map(|action| action.rule.get()),
        Some(2),
        "a left-anchored filter must not match a different prefix"
    );
    expect_block(&evaluate(
        &engine,
        &request("https://z.test/end", ResourceType::Image),
    ));
    let evaluation = evaluate(
        &engine,
        &request("https://z.test/end/more", ResourceType::Image),
    );
    assert_ne!(evaluation.action.map(|action| action.rule.get()), Some(3));
}

#[test]
fn catches_treating_every_domain_as_first_party() {
    let engine = build(vec![extension(
        'a',
        1,
        &[(
            "r",
            r#"[{"id": 1, "action": {"type": "block"},
                 "condition": {"domainType": "thirdParty"}},
                {"id": 2, "priority": 2, "action": {"type": "block"},
                 "condition": {"domainType": "firstParty", "urlFilter": "same.test"}}]"#,
        )],
    )]);
    let third_party = request("https://cdn.same.test/a", ResourceType::Image)
        .initiator(url("https://www.same.test/"));
    let evaluation = evaluate(&engine, &third_party);
    assert_eq!(evaluation.action.expect("action").rule.get(), 2);

    let first_party = request("https://cdn.other.test/a", ResourceType::Image)
        .initiator(url("https://www.same.test/"));
    let evaluation = evaluate(&engine, &first_party);
    assert_eq!(evaluation.action.expect("action").rule.get(), 1);
}

#[test]
fn catches_letting_an_excluded_domain_veto_a_longer_match() {
    let engine = build(vec![extension(
        'a',
        1,
        &[(
            "r",
            r#"[{"id": 1, "action": {"type": "block"},
                 "condition": {"requestDomains": ["example.com"],
                               "excludedRequestDomains": ["safe.example.com"]}}]"#,
        )],
    )]);
    expect_block(&evaluate(
        &engine,
        &request("https://example.com/a", ResourceType::Image),
    ));
    let safe = request("https://safe.example.com/a", ResourceType::Image);
    assert!(evaluate(&engine, &safe).action.is_none());
}

#[test]
fn catches_matching_a_method_on_a_non_http_request() {
    let engine = build(vec![extension(
        'a',
        1,
        &[(
            "r",
            r#"[{"id": 1, "action": {"type": "block"},
                 "condition": {"requestMethods": ["post"]}}]"#,
        )],
    )]);
    let get = request("https://example.com/a", ResourceType::Image);
    assert!(evaluate(&engine, &get).action.is_none());
    let post = Request::new(
        url("https://example.com/a"),
        Method::Post,
        ResourceType::Image,
    );
    expect_block(&evaluate(&engine, &post));
    let engine = build(vec![extension(
        'a',
        1,
        &[(
            "r",
            r#"[{"id": 1, "action": {"type": "block"}, "condition": {"requestMethods": ["get"]}}]"#,
        )],
    )]);
    let websocket = request("wss://example.com/a", ResourceType::WebSocket);
    assert!(evaluate(&engine, &websocket).action.is_none());
}

#[test]
fn catches_ignoring_tab_ids() {
    let rules = parse_ruleset(
        RulesetKind::Session,
        &Url::parse(BASE).expect("base"),
        br#"[{"id": 1, "action": {"type": "block"}, "condition": {"tabIds": [3]}}]"#,
    );
    assert!(rules.errors.is_empty(), "{:?}", rules.errors);
    let engine = build(vec![Extension::new(
        id('a'),
        1,
        vec![Ruleset::new(
            RulesetId::new("r"),
            RulesetKind::Session,
            rules.rules,
        )],
        HostAccess::unrestricted(),
    )]);
    let matched = request("https://example.com/a", ResourceType::Image).tab_id(3);
    expect_block(&evaluate(&engine, &matched));
    let unmatched = request("https://example.com/a", ResourceType::Image).tab_id(4);
    assert!(evaluate(&engine, &unmatched).action.is_none());
}

#[test]
fn catches_reporting_only_the_winning_rule() {
    let engine = build(vec![extension(
        'a',
        1,
        &[(
            "r",
            r#"[{"id": 1, "action": {"type": "allow"}, "condition": {"urlFilter": "example.com"}},
                {"id": 2, "priority": 2, "action": {"type": "modifyHeaders",
                 "responseHeaders": [{"header": "x-a", "operation": "set", "value": "b"}]},
                 "condition": {"urlFilter": "example.com"}}]"#,
        )],
    )]);
    let evaluation = evaluate(
        &engine,
        &request("https://example.com/a", ResourceType::Image),
    );
    let ids: Vec<u32> = evaluation
        .matched_rules
        .iter()
        .map(|rule| rule.rule.get())
        .collect();
    assert_eq!(ids, [1, 2]);
}

#[test]
fn catches_dropping_a_request_domain_only_rule_from_the_index() {
    let engine = build(vec![extension(
        'a',
        1,
        &[(
            "r",
            r#"[{"id": 1, "action": {"type": "block"},
                 "condition": {"requestDomains": ["ads.example"]}}]"#,
        )],
    )]);
    expect_block(&evaluate(
        &engine,
        &request("https://cdn.ads.example/a", ResourceType::Image),
    ));
    assert!(
        evaluate(
            &engine,
            &request("https://badads.example/a", ResourceType::Image)
        )
        .action
        .is_none()
    );
}

#[test]
fn catches_dropping_an_initiator_domain_only_rule_from_the_index() {
    let engine = build(vec![extension(
        'a',
        1,
        &[(
            "r",
            r#"[{"id": 1, "action": {"type": "block"},
                 "condition": {"initiatorDomains": ["publisher.test"]}}]"#,
        )],
    )]);
    let matched = request("https://cdn.other.test/a", ResourceType::Image)
        .initiator(url("https://www.publisher.test/"));
    expect_block(&evaluate(&engine, &matched));
    let unmatched = request("https://cdn.other.test/a", ResourceType::Image)
        .initiator(url("https://www.elsewhere.test/"));
    assert!(evaluate(&engine, &unmatched).action.is_none());
}

#[test]
fn catches_skipping_the_fallback_for_a_rule_with_only_an_excluded_domain() {
    let engine = build(vec![extension(
        'a',
        1,
        &[(
            "r",
            r#"[{"id": 1, "action": {"type": "block"},
                 "condition": {"excludedRequestDomains": ["safe.example"]}}]"#,
        )],
    )]);
    expect_block(&evaluate(
        &engine,
        &request("https://ads.example/a", ResourceType::Image),
    ));
    assert!(
        evaluate(
            &engine,
            &request("https://safe.example/a", ResourceType::Image)
        )
        .action
        .is_none()
    );
}

#[test]
fn rejects_a_duplicate_ruleset_id_within_an_extension() {
    let duplicate = Extension::new(
        id('a'),
        1,
        vec![
            Ruleset::new(RulesetId::new("r"), RulesetKind::Static, Vec::new()),
            Ruleset::new(RulesetId::new("r"), RulesetKind::Static, Vec::new()),
        ],
        HostAccess::unrestricted(),
    );
    assert!(matches!(
        Engine::new(vec![duplicate]),
        Err(dnr::EngineError::DuplicateRuleset { .. })
    ));
}

#[test]
fn rejects_a_duplicate_extension_id() {
    let extensions = vec![extension('a', 1, &[]), extension('a', 2, &[])];
    assert!(matches!(
        Engine::new(extensions),
        Err(dnr::EngineError::DuplicateExtension(_))
    ));
}
