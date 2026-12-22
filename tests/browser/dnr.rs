// https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest

use std::path::PathBuf;
use std::time::Duration;

use serde_json::{Value, json};

use crate::extensions::{extension_ids, restart_daemon, write_extension_dir};
use crate::fixture::{
    Fixture, TLS_CA_FLAG, TestServer, evaluate, load_page, ok, poll_until, redirect,
    request_header, request_target,
};
use crate::webdriver::https_server;

const LOAD: Duration = Duration::from_secs(10);
const ANY_HOST: &str = r#"["<all_urls>"]"#;

struct ExtensionSpec {
    name: &'static str,
    permissions: &'static str,
    hosts: &'static str,
}

struct DnrBrowser {
    fixture: Fixture,
    arguments: Vec<String>,
    server: TestServer,
    client: cdp::Client,
    extensions: Vec<String>,
    page: String,
}

fn echo_server() -> TestServer {
    TestServer::start_with(|head| {
        let target = request_target(head).unwrap_or_default();
        if target == "/bounce" {
            let host = request_header(head, "host").unwrap_or_default();
            let port = host.rsplit(':').next().unwrap_or_default();
            return redirect(&format!("http://ads.test:{port}/landed"));
        }
        let content_type = if target == "/page" {
            "text/html"
        } else {
            "text/plain"
        };
        ok(content_type, target.as_bytes())
            .header("Access-Control-Expose-Headers", "*, x-served, x-secret")
            .header("X-Served", "server")
            .header("X-Secret", "server")
    })
}

fn write_extension(fixture: &Fixture, spec: &ExtensionSpec) -> PathBuf {
    let root = fixture.data().join(spec.name);
    let manifest = format!(
        r#"{{"manifest_version": 3, "name": "{}", "version": "1.0",
            "permissions": {}, "host_permissions": {},
            "web_accessible_resources": [{{"resources": ["stub.txt", "control.html"], "matches": ["<all_urls>"]}}]}}"#,
        spec.name, spec.permissions, spec.hosts
    );
    write_extension_dir(
        &root,
        &[
            ("manifest.json", manifest.as_bytes()),
            ("control.html", b"<!doctype html><title>control</title>"),
            ("stub.txt", b"packaged stub"),
        ],
    );
    root
}

impl DnrBrowser {
    fn start(prefix: &str, specs: &[ExtensionSpec]) -> Self {
        Self::start_with(prefix, specs, &[])
    }

    fn start_with(prefix: &str, specs: &[ExtensionSpec], extra: &[&str]) -> Self {
        let fixture = Fixture::new(prefix);
        let mut arguments = Vec::new();
        for spec in specs {
            let root = write_extension(&fixture, spec);
            arguments.push("--extension".to_owned());
            arguments.push(root.to_str().expect("utf8 path").to_owned());
        }
        arguments.extend(extra.iter().map(|argument| (*argument).to_owned()));
        Self::launch(fixture, arguments, specs.len())
    }

    fn start_installed(prefix: &str, spec: &ExtensionSpec) -> Self {
        let fixture = Fixture::new(prefix);
        let root = write_extension(&fixture, spec);
        let path = root.to_str().expect("utf8 path");
        let installed =
            fixture.run_cli(&["extension", "install", "--path", path, "--grant-declared"]);
        assert!(installed.status.success(), "{installed:?}");
        Self::launch(fixture, Vec::new(), 1)
    }

    fn launch(mut fixture: Fixture, extra: Vec<String>, extensions: usize) -> Self {
        let mut arguments = vec![
            "--resolve".to_owned(),
            "*.test=127.0.0.1".to_owned(),
            "--extension-grant-declared".to_owned(),
        ];
        arguments.extend(extra);
        let borrowed: Vec<&str> = arguments.iter().map(String::as_str).collect();
        fixture.spawn_daemon_args(&borrowed, &[]);
        fixture.wait_json();
        let mut client = fixture.connect();
        let server = echo_server();
        let extensions = open_controls(&mut client, extensions);
        let page = open_probe(&mut client, &server);
        Self {
            fixture,
            arguments,
            server,
            client,
            extensions,
            page,
        }
    }

    fn restart(&mut self) {
        let borrowed: Vec<&str> = self.arguments.iter().map(String::as_str).collect();
        restart_daemon(&mut self.fixture, &borrowed, &[]);
        self.client = self.fixture.connect();
        self.extensions = open_controls(&mut self.client, self.extensions.len());
        self.page = open_probe(&mut self.client, &self.server);
    }

    fn url(&self, host: &str, path: &str) -> String {
        format!("http://{host}:{}{path}", self.server.address().port())
    }

    fn extension(&mut self, index: usize, expression: &str) -> Value {
        evaluate(&mut self.client, &self.extensions[index], expression)
    }

    fn update(&mut self, index: usize, method: &str, options: &Value) -> Value {
        self.extension(
            index,
            &format!(
                "chrome.declarativeNetRequest.{method}({options}).then(() => 'ok', error => error.message)"
            ),
        )
    }

    fn set_rules(&mut self, index: usize, rules: &Value) {
        let removed = self.extension(
            index,
            "chrome.declarativeNetRequest.getSessionRules().then(rules => rules.map(rule => rule.id))",
        );
        assert_eq!(
            self.update(
                index,
                "updateSessionRules",
                &json!({"removeRuleIds": removed, "addRules": rules}),
            ),
            json!("ok"),
            "{rules}"
        );
    }

    fn fetch(&mut self, url: &str) -> Value {
        self.fetch_with(url, &json!({}))
    }

    fn fetch_with(&mut self, url: &str, init: &Value) -> Value {
        evaluate(
            &mut self.client,
            &self.page,
            &format!(
                "fetch({url:?}, {init}).then(async response => ({{\
                   url: response.url,\
                   body: await response.text(),\
                   served: response.headers.get('x-served'),\
                   secret: response.headers.get('x-secret'),\
                   added: response.headers.get('x-added'),\
                 }}), () => 'blocked')"
            ),
        )
    }

    fn assert_loads(&mut self, url: &str, context: &str) {
        let answer = self.fetch(url);
        assert_eq!(answer["url"], json!(url), "{context}: {url} must load");
    }

    fn assert_blocked(&mut self, url: &str, context: &str) {
        assert_eq!(
            self.fetch(url),
            json!("blocked"),
            "{context}: {url} must be blocked"
        );
    }
}

fn open_controls(client: &mut cdp::Client, count: usize) -> Vec<String> {
    let ids = extension_ids(client);
    assert_eq!(ids.len(), count, "every extension is installed: {ids:?}");
    let mut controls: Vec<(String, String)> = ids
        .into_iter()
        .map(|id| {
            let session = load_page(
                client,
                &format!("chrome-extension://{id}/control.html"),
                LOAD,
            );
            let name = evaluate(client, &session, "chrome.runtime.getManifest().name");
            (name.as_str().expect("name").to_owned(), session)
        })
        .collect();
    controls.sort();
    controls.into_iter().map(|(_, session)| session).collect()
}

fn open_probe(client: &mut cdp::Client, server: &TestServer) -> String {
    load_page(
        client,
        &format!("http://page.test:{}/page", server.address().port()),
        LOAD,
    )
}

fn full_access(name: &'static str) -> ExtensionSpec {
    ExtensionSpec {
        name,
        permissions: r#"["declarativeNetRequest", "tabs"]"#,
        hosts: ANY_HOST,
    }
}

fn block(condition: &Value) -> Value {
    json!([{"id": 1, "action": {"type": "block"}, "condition": condition}])
}

struct Case {
    condition: Value,
    blocked: &'static [(&'static str, &'static str)],
    loaded: &'static [(&'static str, &'static str)],
}

fn assert_conditions(browser: &mut DnrBrowser, cases: &[Case]) {
    for case in cases {
        browser.set_rules(0, &block(&case.condition));
        let context = case.condition.to_string();
        for (host, path) in case.blocked {
            let url = browser.url(host, path);
            browser.assert_blocked(&url, &context);
            assert!(
                !browser.server.requested(path),
                "{context}: {url} must not reach the server"
            );
        }
        for (host, path) in case.loaded {
            let url = browser.url(host, path);
            browser.assert_loads(&url, &context);
        }
    }
}

// https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#property-RuleCondition-urlFilter
#[test]
fn url_filters_and_regexes_match_only_what_their_syntax_names() {
    let mut browser = DnrBrowser::start("tinybrowser-dnr-filters", &[full_access("filters")]);
    assert_conditions(
        &mut browser,
        &[
            Case {
                condition: json!({"urlFilter": "tracker"}),
                blocked: &[("page.test", "/a/tracker.js"), ("ads.test", "/xtrackery")],
                loaded: &[("page.test", "/track")],
            },
            Case {
                condition: json!({"urlFilter": "||ads.test^"}),
                blocked: &[("ads.test", "/domain-1"), ("sub.ads.test", "/domain-2")],
                loaded: &[
                    ("badads.test", "/domain-3"),
                    ("page.test", "/domain-4?u=ads.test/"),
                ],
            },
            Case {
                condition: json!({"urlFilter": "|http://left.test"}),
                blocked: &[("left.test", "/left-1")],
                loaded: &[("page.test", "/left-2?u=http://left.test")],
            },
            Case {
                condition: json!({"urlFilter": "/end|"}),
                blocked: &[("page.test", "/end")],
                loaded: &[("page.test", "/end/more"), ("page.test", "/end?x")],
            },
            Case {
                condition: json!({"urlFilter": "/sep^"}),
                blocked: &[
                    ("page.test", "/sep/x"),
                    ("page.test", "/sep?x"),
                    ("page.test", "/sep"),
                ],
                loaded: &[
                    ("page.test", "/separate"),
                    ("page.test", "/sep-x"),
                    ("page.test", "/sep_x"),
                    ("page.test", "/sep.x"),
                    ("page.test", "/sep%20"),
                ],
            },
            Case {
                condition: json!({"urlFilter": "/wild*card"}),
                blocked: &[("page.test", "/wild/any/card")],
                loaded: &[("page.test", "/wildcat")],
            },
            Case {
                condition: json!({"urlFilter": "/Folded"}),
                blocked: &[("page.test", "/folded"), ("page.test", "/FOLDED")],
                loaded: &[],
            },
            Case {
                condition: json!({"urlFilter": "/Exact", "isUrlFilterCaseSensitive": true}),
                blocked: &[("page.test", "/Exact")],
                loaded: &[("page.test", "/exact")],
            },
            Case {
                condition: json!({"regexFilter": "/re/[0-9]+$"}),
                blocked: &[("page.test", "/re/42")],
                loaded: &[("page.test", "/re/42x"), ("page.test", "/re/")],
            },
            Case {
                condition: json!({"regexFilter": "^http://left\\.test:[0-9]+/(one|two)$"}),
                blocked: &[("left.test", "/one"), ("left.test", "/two")],
                loaded: &[("left.test", "/three"), ("leftxtest.test", "/one")],
            },
        ],
    );
}

// https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#type-RuleCondition
#[test]
fn domains_types_methods_and_tabs_narrow_a_rule() {
    let mut browser = DnrBrowser::start("tinybrowser-dnr-conditions", &[full_access("conditions")]);
    assert_conditions(
        &mut browser,
        &[
            Case {
                condition: json!({
                    "requestDomains": ["ads.test"],
                    "excludedRequestDomains": ["safe.ads.test"],
                }),
                blocked: &[("ads.test", "/rd-1"), ("sub.ads.test", "/rd-2")],
                loaded: &[("safe.ads.test", "/rd-3"), ("badads.test", "/rd-4")],
            },
            Case {
                condition: json!({"excludedRequestDomains": ["page.test"]}),
                blocked: &[("ads.test", "/xrd-1")],
                loaded: &[("page.test", "/xrd-2"), ("sub.page.test", "/xrd-3")],
            },
            Case {
                condition: json!({"initiatorDomains": ["page.test"]}),
                blocked: &[("ads.test", "/id-1"), ("page.test", "/id-2")],
                loaded: &[],
            },
            Case {
                condition: json!({"initiatorDomains": ["other.test"]}),
                blocked: &[],
                loaded: &[("other.test", "/id-3")],
            },
            Case {
                condition: json!({"excludedInitiatorDomains": ["page.test"]}),
                blocked: &[],
                loaded: &[("ads.test", "/xid-1")],
            },
            Case {
                condition: json!({"domainType": "thirdParty"}),
                blocked: &[("ads.test", "/dt-1")],
                loaded: &[("page.test", "/dt-2"), ("sub.page.test", "/dt-3")],
            },
            Case {
                condition: json!({"domainType": "firstParty"}),
                blocked: &[("page.test", "/dt-4"), ("sub.page.test", "/dt-5")],
                loaded: &[("ads.test", "/dt-6")],
            },
            Case {
                condition: json!({"resourceTypes": ["xmlhttprequest"]}),
                blocked: &[("page.test", "/rt-1")],
                loaded: &[],
            },
            Case {
                condition: json!({"resourceTypes": ["script", "image"]}),
                blocked: &[],
                loaded: &[("page.test", "/rt-2")],
            },
            Case {
                condition: json!({"excludedResourceTypes": ["xmlhttprequest"]}),
                blocked: &[],
                loaded: &[("page.test", "/rt-3")],
            },
        ],
    );

    let url = browser.url("page.test", "/method");
    browser.set_rules(0, &block(&json!({"requestMethods": ["post"]})));
    browser.assert_loads(&url, "a GET against a POST rule");
    assert_eq!(
        browser.fetch_with(&url, &json!({"method": "POST", "body": "x"})),
        json!("blocked")
    );
    browser.set_rules(0, &block(&json!({"excludedRequestMethods": ["post"]})));
    browser.assert_blocked(&url, "a GET against an excluded POST");
    assert_eq!(
        browser.fetch_with(&url, &json!({"method": "POST", "body": "x"}))["url"],
        json!(url)
    );

    let tab = browser.extension(
        0,
        "chrome.tabs.query({}).then(tabs => tabs.find(tab => tab.url.endsWith('/page')).id)",
    );
    let url = browser.url("page.test", "/tab");
    browser.set_rules(0, &block(&json!({"tabIds": [tab]})));
    browser.assert_blocked(&url, "the rule's own tab");
    browser.set_rules(0, &block(&json!({"excludedTabIds": [tab]})));
    browser.assert_loads(&url, "an excluded tab");
}

// https://developer.chrome.com/docs/extensions/develop/concepts/network-requests#prioritization
#[test]
fn priority_then_action_decides_which_rule_wins() {
    let mut browser = DnrBrowser::start(
        "tinybrowser-dnr-priority",
        &[full_access("a-older"), full_access("b-newer")],
    );
    let source = browser.url("page.test", "/source");
    let target = browser.url("page.test", "/target");
    let other = browser.url("page.test", "/other");
    let condition = json!({"urlFilter": "/source"});
    let rule = |id: u32, priority: u32, action: &Value| json!({"id": id, "priority": priority, "action": action, "condition": condition});
    let allow = json!({"type": "allow"});
    let deny = json!({"type": "block"});
    let redirect = json!({"type": "redirect", "redirect": {"url": target}});
    let mark = json!({
        "type": "modifyHeaders",
        "responseHeaders": [{"header": "x-added", "operation": "set", "value": "yes"}],
    });

    browser.set_rules(0, &json!([rule(1, 1, &deny), rule(2, 1, &allow)]));
    browser.assert_loads(&source, "allow beats block at one priority");

    browser.set_rules(0, &json!([rule(1, 1, &redirect), rule(2, 1, &deny)]));
    browser.assert_blocked(&source, "block beats redirect at one priority");

    browser.set_rules(0, &json!([rule(1, 2, &deny), rule(2, 1, &allow)]));
    browser.assert_blocked(&source, "a higher block beats a lower allow");

    browser.set_rules(0, &json!([rule(1, 2, &redirect), rule(2, 1, &deny)]));
    assert_eq!(
        browser.fetch(&source)["url"],
        json!(target),
        "a higher redirect beats a lower block"
    );

    browser.set_rules(0, &json!([rule(1, 5, &allow), rule(2, 1, &mark)]));
    assert_eq!(
        browser.fetch(&source)["added"],
        Value::Null,
        "an allow rule stops header rules below it"
    );
    browser.set_rules(0, &json!([rule(1, 1, &allow), rule(2, 5, &mark)]));
    assert_eq!(browser.fetch(&source)["added"], json!("yes"));

    browser.set_rules(0, &json!([rule(1, 1, &redirect)]));
    browser.set_rules(
        1,
        &json!([rule(
            1,
            1,
            &json!({"type": "redirect", "redirect": {"url": other}})
        )]),
    );
    assert_eq!(
        browser.fetch(&source)["url"],
        json!(other),
        "the newest extension wins between equal actions"
    );
    browser.set_rules(0, &json!([rule(1, 1, &deny)]));
    browser.set_rules(1, &json!([rule(1, 900, &redirect)]));
    browser.assert_blocked(
        &source,
        "a block of any extension beats another extension's higher redirect",
    );
}

// https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#type-Redirect
#[test]
fn redirects_rewrite_the_url_before_the_request_leaves() {
    let (secure, _tls) = https_server();
    let mut browser = DnrBrowser::start_with(
        "tinybrowser-dnr-redirect",
        &[full_access("redirects")],
        &[TLS_CA_FLAG],
    );
    let redirect = |condition: &Value, redirect: &Value| {
        json!([{
            "id": 1,
            "action": {"type": "redirect", "redirect": redirect},
            "condition": condition,
        }])
    };

    browser.set_rules(
        0,
        &redirect(
            &json!({"urlFilter": "/query"}),
            &json!({"transform": {
                "host": "cdn.test",
                "queryTransform": {
                    "removeParams": ["drop"],
                    "addOrReplaceParams": [
                        {"key": "keep", "value": "new"},
                        {"key": "add", "value": "1"},
                    ],
                },
            }}),
        ),
    );
    let url = browser.url("page.test", "/query?keep=old&drop=1&other=2");
    let expected = browser.url("cdn.test", "/query?keep=new&other=2&add=1");
    assert_eq!(browser.fetch(&url)["url"], json!(expected));
    assert!(browser.server.requested("/query?keep=new&other=2&add=1"));
    assert!(
        !browser.server.requested("/query?keep=old&drop=1&other=2"),
        "the original URL never reaches a server"
    );

    browser.set_rules(
        0,
        &redirect(
            &json!({"regexFilter": "^(http://page\\.test:[0-9]+)/old/([a-z]+)/([0-9]+)"}),
            &json!({"regexSubstitution": "\\1/new/\\3/\\2"}),
        ),
    );
    let url = browser.url("page.test", "/old/item/7");
    let expected = browser.url("page.test", "/new/7/item");
    assert_eq!(browser.fetch(&url)["url"], json!(expected));

    browser.set_rules(
        0,
        &redirect(
            &json!({"urlFilter": "/packaged"}),
            &json!({"extensionPath": "/stub.txt"}),
        ),
    );
    let url = browser.url("page.test", "/packaged");
    assert_eq!(browser.fetch(&url)["body"], json!("packaged stub"));

    browser.set_rules(
        0,
        &json!([{
            "id": 1,
            "action": {"type": "redirect", "redirect": {"extensionPath": "/control.html"}},
            "condition": {"urlFilter": "/warned", "resourceTypes": ["main_frame"]},
        }]),
    );
    let url = browser.url("page.test", "/warned");
    let warning = load_page(&mut browser.client, &url, LOAD);
    assert_eq!(
        evaluate(
            &mut browser.client,
            &warning,
            "[location.protocol, location.pathname, chrome.runtime.getManifest().name].join()",
        ),
        json!("chrome-extension:,/control.html,redirects"),
        "a navigation lands on the packaged page with its extension API"
    );
    assert!(!browser.server.requested("/warned"));

    browser.set_rules(
        0,
        &json!([{
            "id": 1,
            "action": {"type": "upgradeScheme"},
            "condition": {"urlFilter": "|http://127.0.0.1"},
        }]),
    );
    let plain = secure.replacen("https://", "http://", 1);
    assert_eq!(
        browser.fetch(&plain)["url"],
        json!(secure),
        "the request goes out over TLS on the same port"
    );
}

struct HeaderRule {
    side: &'static str,
    header: &'static str,
    operation: &'static str,
    value: Option<&'static str>,
}

impl HeaderRule {
    const fn request(header: &'static str, operation: &'static str, value: &'static str) -> Self {
        Self {
            side: "requestHeaders",
            header,
            operation,
            value: Some(value),
        }
    }

    const fn response(header: &'static str, operation: &'static str, value: &'static str) -> Self {
        Self {
            side: "responseHeaders",
            header,
            operation,
            value: Some(value),
        }
    }

    const fn remove(side: &'static str, header: &'static str) -> Self {
        Self {
            side,
            header,
            operation: "remove",
            value: None,
        }
    }
}

fn header_rules(highest_first: &[HeaderRule]) -> Value {
    let count = highest_first.len();
    highest_first
        .iter()
        .enumerate()
        .map(|(index, rule)| {
            let mut change = json!({"header": rule.header, "operation": rule.operation});
            if let Some(value) = rule.value {
                change["value"] = json!(value);
            }
            json!({
                "id": index + 1,
                "priority": count - index,
                "action": {"type": "modifyHeaders", rule.side: [change]},
                "condition": {"urlFilter": "/headers"},
            })
        })
        .collect()
}

// https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#type-ModifyHeaderInfo
#[test]
fn header_rules_change_the_request_on_the_wire_and_the_response_the_page_reads() {
    let mut browser = DnrBrowser::start("tinybrowser-dnr-headers", &[full_access("dnr-headers")]);
    let url = browser.url("page.test", "/headers");
    browser.set_rules(
        0,
        &header_rules(&[
            HeaderRule::request("x-request", "set", "rule"),
            HeaderRule::remove("requestHeaders", "accept-language"),
            HeaderRule::request("accept", "append", "text/rule"),
            HeaderRule::request("user-agent", "append", "rule/1.0"),
            HeaderRule::remove("requestHeaders", "referer"),
            HeaderRule::request("origin", "set", "http://rule.test"),
            HeaderRule::response("x-served", "set", "rule"),
            HeaderRule::remove("responseHeaders", "x-secret"),
            HeaderRule::response("x-added", "append", "rule"),
        ]),
    );
    let answer = browser.fetch_with(
        &url,
        &json!({"method": "POST", "headers": {"x-request": "page", "accept": "text/page"}}),
    );
    assert_eq!(answer["served"], json!("rule"), "{answer}");
    assert_eq!(answer["secret"], Value::Null, "{answer}");
    assert_eq!(answer["added"], json!("rule"), "{answer}");

    let head = browser
        .server
        .history("/headers")
        .pop()
        .expect("the request");
    for (name, expected) in [
        ("x-request", Some("rule")),
        ("accept-language", None),
        ("accept", Some("text/page, text/rule")),
        ("referer", None),
        ("origin", Some("http://rule.test")),
    ] {
        assert_eq!(request_header(&head, name), expected, "{name} in {head}");
    }
    let agent = request_header(&head, "user-agent").expect("a user agent");
    assert!(
        agent.len() > "rule/1.0".len() && agent.ends_with(" rule/1.0"),
        "{head}"
    );
}

// https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#header_modification
#[test]
fn header_rules_on_one_header_combine_by_priority_and_install_order() {
    let mut browser = DnrBrowser::start(
        "tinybrowser-dnr-header-order",
        &[full_access("a-older"), full_access("b-newer")],
    );
    let url = browser.url("page.test", "/headers");
    browser.set_rules(
        0,
        &header_rules(&[
            HeaderRule::response("x-served", "set", "first"),
            HeaderRule::response("x-served", "append", "second"),
            HeaderRule::remove("responseHeaders", "x-secret"),
            HeaderRule::response("x-secret", "append", "back"),
        ]),
    );
    let answer = browser.fetch(&url);
    assert_eq!(
        answer["served"],
        json!("first, second"),
        "one extension may append below its own set"
    );
    assert_eq!(
        answer["secret"],
        Value::Null,
        "a removed header stays removed"
    );

    browser.set_rules(
        1,
        &header_rules(&[HeaderRule::response("x-served", "append", "newer")]),
    );
    browser.set_rules(
        0,
        &header_rules(&[HeaderRule::response("x-served", "set", "older")]),
    );
    assert_eq!(
        browser.fetch(&url)["served"],
        json!("server, newer"),
        "an older extension cannot set a header a newer one appended to"
    );
}

// https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#property-RuleCondition-responseHeaders
#[test]
fn a_response_header_rule_blocks_after_the_headers_arrive() {
    let mut browser = DnrBrowser::start("tinybrowser-dnr-response", &[full_access("response")]);
    let url = browser.url("page.test", "/response");
    let condition = |header: &Value| json!({"urlFilter": "/response", "responseHeaders": [header]});

    browser.set_rules(
        0,
        &block(&condition(
            &json!({"header": "x-served", "values": ["serv*"]}),
        )),
    );
    browser.assert_blocked(&url, "a matching header value");
    assert_eq!(
        browser.server.history("/response").len(),
        1,
        "the rule can only decide once the server answered"
    );

    browser.set_rules(
        0,
        &block(&condition(
            &json!({"header": "x-served", "values": ["other"]}),
        )),
    );
    browser.assert_loads(&url, "another header value");
    browser.set_rules(0, &block(&condition(&json!({"header": "x-absent"}))));
    browser.assert_loads(&url, "an absent header");
    browser.set_rules(
        0,
        &json!([
            {"id": 1, "priority": 1, "action": {"type": "block"},
             "condition": condition(&json!({"header": "x-served"}))},
            {"id": 2, "priority": 2, "action": {"type": "allow"},
             "condition": {"urlFilter": "/response"}},
        ]),
    );
    browser.assert_loads(&url, "a higher allow from the request stage still holds");
}

// https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#permissions
#[test]
fn rules_act_only_within_the_permission_and_host_access_granted() {
    let mut browser = DnrBrowser::start(
        "tinybrowser-dnr-access",
        &[
            ExtensionSpec {
                name: "a-plain",
                permissions: r#"["declarativeNetRequest"]"#,
                hosts: "[]",
            },
            ExtensionSpec {
                name: "b-with-host",
                permissions: r#"["declarativeNetRequestWithHostAccess"]"#,
                hosts: r#"["http://page.test/*", "http://ads.test/*"]"#,
            },
        ],
    );
    let url = browser.url("ads.test", "/access");
    let target = browser.url("ads.test", "/elsewhere");
    let filter = json!({"urlFilter": "/access"});
    let redirect = json!([{
        "id": 1,
        "action": {"type": "redirect", "redirect": {"url": target}},
        "condition": filter,
    }]);

    browser.set_rules(0, &block(&filter));
    browser.assert_blocked(&url, "the plain permission may block any host");
    browser.set_rules(0, &redirect);
    browser.assert_loads(&url, "the plain permission may not redirect without a host");
    browser.set_rules(
        0,
        &json!([{
            "id": 1,
            "action": {"type": "modifyHeaders",
                       "responseHeaders": [{"header": "x-served", "operation": "remove"}]},
            "condition": filter,
        }]),
    );
    assert_eq!(
        browser.fetch(&url)["served"],
        json!("server"),
        "the plain permission may not change headers without a host"
    );
    browser.set_rules(0, &json!([]));

    browser.set_rules(1, &block(&filter));
    browser.assert_blocked(&url, "host access to the initiator and to the request");
    let ungranted = browser.url("other.test", "/access");
    browser.assert_loads(&ungranted, "no host access to the request");
    browser.set_rules(1, &redirect);
    assert_eq!(browser.fetch(&url)["url"], json!(target));
    let foreign = browser.url("foreign.test", "/page");
    browser.page = load_page(&mut browser.client, &foreign, LOAD);
    browser.assert_loads(&url, "no host access to the initiator");
}

// https://developer.chrome.com/docs/extensions/develop/concepts/network-requests#dynamic-and-session-scoped-rules
#[test]
fn dynamic_rules_outlive_the_browser_and_session_rules_do_not() {
    let mut browser =
        DnrBrowser::start_installed("tinybrowser-dnr-lifetime", &full_access("lifetime"));
    let dynamic = browser.url("page.test", "/dynamic");
    let session = browser.url("page.test", "/session");
    let rule = |id: u32, filter: &str| json!({"id": id, "action": {"type": "block"}, "condition": {"urlFilter": filter}});
    assert_eq!(
        browser.update(
            0,
            "updateDynamicRules",
            &json!({"addRules": [rule(1, "/dynamic")]})
        ),
        json!("ok")
    );
    browser.set_rules(0, &json!([rule(1, "/session")]));
    browser.assert_blocked(&dynamic, "a dynamic rule");
    browser.assert_blocked(&session, "a session rule");

    browser.restart();
    browser.assert_blocked(&dynamic, "a dynamic rule after a restart");
    browser.assert_loads(&session, "a session rule after a restart");

    let rejected = browser.update(
        0,
        "updateDynamicRules",
        &json!({"removeRuleIds": [1], "addRules": [rule(2, "/x"), rule(2, "/y")]}),
    );
    assert_ne!(rejected, json!("ok"));
    browser.assert_blocked(&dynamic, "a rejected update changes nothing");
    assert_eq!(
        browser.update(0, "updateDynamicRules", &json!({"removeRuleIds": [1]})),
        json!("ok")
    );
    browser.assert_loads(&dynamic, "a removed dynamic rule");
}

// https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/declarative_net_request/indexed_rule.cc
#[test]
fn invalid_rules_are_rejected_and_leave_the_rule_set_alone() {
    let mut browser = DnrBrowser::start("tinybrowser-dnr-invalid", &[full_access("invalid")]);
    let blocked = json!({"type": "block"});
    let headers = |side: &str, header: &Value| json!({"type": "modifyHeaders", side: [header]});
    let any = json!({"urlFilter": "x"});
    for rule in [
        json!({"id": 0, "action": blocked, "condition": any}),
        json!({"id": 1.5, "action": blocked, "condition": any}),
        json!({"id": 1, "priority": 0, "action": blocked, "condition": any}),
        json!({"id": 1, "action": {"type": "explode"}, "condition": any}),
        json!({"id": 1, "action": blocked, "condition": {"urlFilter": ""}}),
        json!({"id": 1, "action": blocked, "condition": {"urlFilter": "ü"}}),
        json!({"id": 1, "action": blocked, "condition": {"urlFilter": "||*x"}}),
        json!({"id": 1, "action": blocked, "condition": {"urlFilter": "x", "regexFilter": "x"}}),
        json!({"id": 1, "action": blocked, "condition": {"regexFilter": "(x"}}),
        json!({"id": 1, "action": blocked, "condition": {"requestDomains": []}}),
        json!({"id": 1, "action": blocked, "condition": {"requestDomains": ["ü.test"]}}),
        json!({"id": 1, "action": blocked, "condition": {"resourceTypes": []}}),
        json!({"id": 1, "action": {"type": "redirect"}, "condition": any}),
        json!({"id": 1, "action": {"type": "redirect", "redirect": {"url": "javascript:0"}},
               "condition": any}),
        json!({"id": 1, "action": {"type": "redirect",
                                   "redirect": {"extensionPath": "//evil.test/x"}},
               "condition": any}),
        json!({"id": 1, "action": {"type": "redirect", "redirect": {"regexSubstitution": "\\1"}},
               "condition": any}),
        json!({"id": 1, "action": {"type": "allowAllRequests"},
               "condition": {"resourceTypes": ["script"]}}),
        json!({"id": 1, "action": headers("requestHeaders",
                   &json!({"header": "x-custom", "operation": "append", "value": "v"})),
               "condition": any}),
        json!({"id": 1, "action": headers("requestHeaders",
                   &json!({"header": "x-custom", "operation": "set"})),
               "condition": any}),
        json!({"id": 1, "action": headers("requestHeaders",
                   &json!({"header": "x-custom", "operation": "set", "value": "a\r\nX-Evil: 1"})),
               "condition": any}),
        json!({"id": 1, "action": headers("requestHeaders",
                   &json!({"header": "bad name", "operation": "set", "value": "v"})),
               "condition": any}),
    ] {
        let answer = browser.update(0, "updateSessionRules", &json!({"addRules": [rule]}));
        assert_ne!(answer, json!("ok"), "accepted {rule}");
        assert!(answer.is_string(), "{rule} must reject: {answer}");
    }
    assert_eq!(
        browser.extension(0, "chrome.declarativeNetRequest.getSessionRules()"),
        json!([])
    );
}

// https://fetch.spec.whatwg.org/#http-redirect-fetch
#[test]
fn a_credential_a_rule_adds_stays_with_the_origin_it_was_added_for() {
    let mut browser = DnrBrowser::start("tinybrowser-dnr-credential", &[full_access("credential")]);
    browser.set_rules(
        0,
        &json!([{
            "id": 1,
            "action": {"type": "modifyHeaders", "requestHeaders": [
                {"header": "authorization", "operation": "set", "value": "Bearer secret"},
            ]},
            "condition": {"urlFilter": "/bounce"},
        }]),
    );
    let url = browser.url("page.test", "/bounce");
    let landed = browser.url("ads.test", "/landed");
    assert_eq!(browser.fetch(&url)["url"], json!(landed));
    let first = browser.server.wait("/bounce");
    assert_eq!(
        request_header(&first, "authorization"),
        Some("Bearer secret"),
        "{first}"
    );
    let second = browser.server.wait("/landed");
    assert_eq!(request_header(&second, "authorization"), None, "{second}");
}

// https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/declarative_net_request/ruleset_manager.cc
#[test]
fn a_debugger_intercepts_the_request_the_rules_left() {
    let mut browser = DnrBrowser::start("tinybrowser-dnr-fetch", &[full_access("fetch")]);
    let blocked = browser.url("page.test", "/blocked");
    let source = browser.url("page.test", "/source");
    let target = browser.url("page.test", "/target");
    browser.set_rules(
        0,
        &json!([
            {"id": 1, "action": {"type": "block"}, "condition": {"urlFilter": "/blocked"}},
            {"id": 2, "action": {"type": "redirect", "redirect": {"url": target}},
             "condition": {"urlFilter": "/source"}},
        ]),
    );
    browser
        .client
        .call("Fetch.enable", &json!({}), Some(&browser.page))
        .expect("Fetch.enable");
    browser.assert_blocked(&blocked, "a blocked request never pauses");
    evaluate(
        &mut browser.client,
        &browser.page,
        &format!(
            "void fetch({source:?}).then(async response => {{\
               globalThis.answer = [response.url, await response.text()];\
             }})"
        ),
    );
    let paused = poll_until("the paused request", || {
        match browser.client.read_event(Duration::from_millis(100)) {
            Ok(cdp::ClientEvent::Event(event)) if event["method"] == "Fetch.requestPaused" => {
                Some(event["params"].clone())
            }
            _ => None,
        }
    });
    assert_eq!(paused["request"]["url"], json!(target));
    browser
        .client
        .call(
            "Fetch.fulfillRequest",
            &json!({"requestId": paused["requestId"], "responseCode": 200, "body": "bW9jaw=="}),
            Some(&browser.page),
        )
        .expect("Fetch.fulfillRequest");
    let answer = poll_until("the fulfilled response", || {
        let answer = evaluate(&mut browser.client, &browser.page, "globalThis.answer");
        answer.is_array().then_some(answer)
    });
    assert_eq!(answer, json!([target, "mock"]));
    assert!(!browser.server.requested("/source") && !browser.server.requested("/target"));
}
