// https://httpwg.org/http-extensions/draft-ietf-httpbis-rfc6265bis.html

use std::time::Duration;

use serde_json::{Value, json};

use crate::extensions::restart_daemon;
use crate::fixture::{
    Response, TLS_CA_FLAG, TestServer, evaluate, load_page, navigate, ok, open_browser_context,
    request_header, request_target, start_daemon,
};

const LOAD: Duration = Duration::from_secs(10);
const RESOLVE_TEST_HOSTS: &[&str] = &["--resolve", "*.test=127.0.0.1"];

const PAGE: &[u8] = b"<!doctype html><title>page</title>";

fn cookie_server(lines: &'static [&'static str]) -> impl Fn(&str) -> Response {
    move |head| {
        let target = request_target(head).unwrap_or_default();
        if target.starts_with("/set") {
            return lines.iter().fold(ok("text/html", PAGE), |response, line| {
                response.header("Set-Cookie", line)
            });
        }
        ok("text/html", PAGE)
    }
}

fn sent_names(server: &TestServer, client: &mut cdp::Client, url: &str, path: &str) -> Vec<String> {
    load_page(client, url, LOAD);
    let head = server
        .history(path)
        .pop()
        .unwrap_or_else(|| panic!("no request for {path}"));
    request_header(&head, "cookie")
        .unwrap_or_default()
        .split("; ")
        .filter(|pair| !pair.is_empty())
        .map(|pair| pair.split('=').next().unwrap_or_default().to_owned())
        .collect()
}

// https://httpwg.org/http-extensions/draft-ietf-httpbis-rfc6265bis.html#name-cookie-name-prefixes
#[test]
fn a_prefixed_cookie_is_stored_only_with_the_attributes_its_name_promises() {
    let lines: &[&str] = &[
        "__Host-good=1; Secure; Path=/",
        "__Host-path=1; Secure; Path=/set",
        "__Host-nopath=1; Secure",
        "__Host-plain=1; Path=/",
        "__Secure-good=1; Secure; Path=/",
        "__Secure-plain=1; Path=/",
        "__host-lowercase=1; Path=/",
        "=__Host-nameless=1; Path=/",
        "plain=1; Path=/",
        "secure=1; Secure; Path=/",
    ];
    let secure = TestServer::start_tls(cookie_server(lines));
    let insecure = TestServer::start_with(cookie_server(lines));
    let (_fixture, mut client) = start_daemon(
        "tinybrowser-cookie-prefixes",
        &[TLS_CA_FLAG, "--resolve", "*.test=127.0.0.1"],
    );

    let origin = format!("https://{}", secure.address());
    load_page(&mut client, &format!("{origin}/set/x"), LOAD);
    assert_eq!(
        sent_names(&secure, &mut client, &format!("{origin}/read"), "/read"),
        ["__Host-good", "__Secure-good", "plain", "secure"],
        "over TLS"
    );

    let origin = format!("http://page.test:{}", insecure.address().port());
    load_page(&mut client, &format!("{origin}/set/x"), LOAD);
    assert_eq!(
        sent_names(&insecure, &mut client, &format!("{origin}/read"), "/read"),
        ["plain"],
        "over plain HTTP"
    );

    let session = load_page(&mut client, &format!("{origin}/read"), LOAD);
    assert_eq!(
        evaluate(
            &mut client,
            &session,
            "document.cookie = '__Secure-script=1; Path=/';\
             document.cookie = '__Host-script=1; Path=/; Secure';\
             document.cookie = 'script=1; Path=/';\
             document.cookie",
        ),
        json!("plain=1; script=1"),
        "a script follows the same rules"
    );
}

// https://httpwg.org/http-extensions/draft-ietf-httpbis-rfc6265bis.html#name-domain-matching
// https://httpwg.org/http-extensions/draft-ietf-httpbis-rfc6265bis.html#name-paths-and-path-match
#[test]
fn a_cookie_reaches_only_the_hosts_and_paths_it_names() {
    let server = TestServer::start_with(cookie_server(&[
        "host=1; Path=/",
        "domain=1; Path=/; Domain=site.test",
        "dotted=1; Path=/; Domain=.site.test",
        "foreign=1; Path=/; Domain=other.test",
        "narrower=1; Path=/; Domain=deep.www.site.test",
        "suffix=1; Path=/; Domain=test",
        "default=1",
        "scoped=1; Path=/set/dir",
    ]));
    let port = server.address().port();
    let (_fixture, mut client) = start_daemon("tinybrowser-cookie-scope", RESOLVE_TEST_HOSTS);
    load_page(
        &mut client,
        &format!("http://www.site.test:{port}/set/dir/page"),
        LOAD,
    );
    let mut expect = |host: &str, path: &str, names: &[&str]| {
        let mut sent = sent_names(
            &server,
            &mut client,
            &format!("http://{host}:{port}{path}"),
            path,
        );
        sent.sort();
        assert_eq!(sent, names, "{host}{path}");
    };

    expect("www.site.test", "/root", &["domain", "dotted", "host"]);
    expect("site.test", "/apex", &["domain", "dotted"]);
    expect("deep.www.site.test", "/deep", &["domain", "dotted"]);
    expect("notsite.test", "/lookalike", &[]);
    expect("other.test", "/foreign", &[]);
}

// https://httpwg.org/http-extensions/draft-ietf-httpbis-rfc6265bis.html#name-the-path-attribute
#[test]
fn a_cookie_path_matches_whole_segments() {
    let server = TestServer::start_with(|head| {
        let target = request_target(head).unwrap_or_default();
        let page = ok("text/html", PAGE);
        if target == "/a/b/seed" {
            page.header("Set-Cookie", "default=1")
                .header("Set-Cookie", "deep=1; Path=/a/b/c")
                .header("Set-Cookie", "slash=1; Path=/a/b/c/")
        } else {
            page
        }
    });
    let port = server.address().port();
    let (_fixture, mut client) = start_daemon("tinybrowser-cookie-path", RESOLVE_TEST_HOSTS);
    load_page(
        &mut client,
        &format!("http://page.test:{port}/a/b/seed"),
        LOAD,
    );
    for (path, names) in [
        ("/a", &[] as &[&str]),
        ("/a/bc", &[]),
        ("/a/b", &["default"]),
        ("/a/b/", &["default"]),
        ("/a/b/cd", &["default"]),
        ("/a/b/c", &["deep", "default"]),
        ("/a/b/c/d", &["slash", "deep", "default"]),
    ] {
        assert_eq!(
            sent_names(
                &server,
                &mut client,
                &format!("http://page.test:{port}{path}"),
                path,
            ),
            names,
            "{path}: longer paths come first"
        );
    }
}

fn stored(client: &mut cdp::Client, context: Option<&str>) -> Vec<Value> {
    let params = context.map_or_else(|| json!({}), |id| json!({"browserContextId": id}));
    let mut cookies = client
        .call("Storage.getCookies", &params, None)
        .expect("Storage.getCookies")["cookies"]
        .as_array()
        .expect("cookies")
        .clone();
    for cookie in &mut cookies {
        cookie["expires"] = json!(cookie["expires"].as_f64().expect("expires").round());
    }
    cookies.sort_by_key(|cookie| cookie["name"].as_str().unwrap_or_default().to_owned());
    cookies
}

fn names(cookies: &[Value]) -> Vec<&str> {
    cookies
        .iter()
        .map(|cookie| cookie["name"].as_str().expect("cookie name"))
        .collect()
}

// https://httpwg.org/http-extensions/draft-ietf-httpbis-rfc6265bis.html#name-storage-model
#[test]
fn a_restart_keeps_persistent_cookies_whole_and_drops_the_session() {
    let server = TestServer::start_with(cookie_server(&[
        "kept=value; Path=/scoped; Max-Age=3600; HttpOnly; SameSite=Strict",
        "wide=1; Path=/; Domain=site.test; Max-Age=3600; SameSite=Lax",
        "session=1; Path=/",
        "gone=1; Path=/; Max-Age=3600",
    ]));
    let port = server.address().port();
    let (mut fixture, mut client) = start_daemon("tinybrowser-cookie-restart", RESOLVE_TEST_HOSTS);
    let session = load_page(
        &mut client,
        &format!("http://www.site.test:{port}/set"),
        LOAD,
    );
    let before = stored(&mut client, None);
    assert_eq!(names(&before), ["gone", "kept", "session", "wide"]);
    evaluate(
        &mut client,
        &session,
        "document.cookie = 'gone=1; Path=/; Max-Age=0'",
    );

    let (context, isolated) = open_browser_context(&mut client);
    navigate(
        &mut client,
        &isolated,
        &format!("http://www.site.test:{port}/isolated"),
        LOAD,
    );
    evaluate(
        &mut client,
        &isolated,
        "document.cookie = 'private=1; Path=/; Max-Age=3600'",
    );
    let head = server.wait("/isolated");
    assert_eq!(request_header(&head, "cookie"), None, "{head}");
    assert_eq!(names(&stored(&mut client, Some(&context))), ["private"]);
    assert_eq!(
        names(&stored(&mut client, None)),
        ["kept", "session", "wide"],
        "a context's cookies stay in it"
    );

    restart_daemon(&mut fixture, RESOLVE_TEST_HOSTS, &[]);
    let mut client = fixture.connect();
    let after = stored(&mut client, None);
    let expected: Vec<Value> = before
        .into_iter()
        .filter(|cookie| cookie["name"] == "kept" || cookie["name"] == "wide")
        .collect();
    assert_eq!(after, expected, "every attribute survives the restart");
    assert_eq!(
        sent_names(
            &server,
            &mut client,
            &format!("http://www.site.test:{port}/scoped/page"),
            "/scoped/page",
        ),
        ["kept", "wide"]
    );
}
