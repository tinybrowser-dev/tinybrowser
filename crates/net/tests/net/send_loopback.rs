use super::common::{
    TestServer, canned_ok, canned_redirect, loopback_request, read_body, scripted,
};
use std::io::Read;
use std::net::{TcpListener, TcpStream};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::time::{Duration, Instant};

use net::{
    Agent, AgentOptions, Method, NativeOptions, NetError, Proxy, Referrer, ReferrerPolicy,
    ResolveRule, TimeoutKind, TransportError,
};

const OBSERVE_TIMEOUT: Duration = Duration::from_secs(5);
const PROXY_PROBE_FLAG: &str = "NET_CRATE_PROXY_PROBE";

fn default_agent() -> Agent {
    Agent::new(AgentOptions::default(), &NativeOptions::default())
}

#[tokio::test]
async fn http_transcripts_cover_status_headers_framing_limits_and_failures() {
    for status in [201_u16, 302, 404, 500] {
        let server =
            scripted([
                format!("HTTP/1.1 {status} Whatever\r\nContent-Length: 2\r\n\r\nno").into_bytes(),
            ]);
        let response = default_agent()
            .send(loopback_request(Method::GET, server.url("/")))
            .await
            .expect("status is response data");
        assert_eq!(response.status(), status);
        assert_eq!(
            read_body(response.into_body().await).await.expect("body"),
            b"no"
        );
        server.assert_clean();
    }

    let server = scripted([canned_ok(
        &[("Content-Type", "text/plain"), ("X-Mixed-Case", "Value")],
        b"hello",
    )]);
    let requested = server.url("/a/b?c=d");
    let response = default_agent()
        .send(loopback_request(Method::GET, requested.clone()))
        .await
        .expect("GET");
    let request = &server.requests()[0];
    assert_eq!(request.method, "GET");
    assert_eq!(request.target, "/a/b?c=d");
    assert_eq!(request.version, "HTTP/1.1");
    assert_eq!(response.status(), 200);
    assert_eq!(response.final_url(), &requested);
    assert_eq!(
        response.internal_headers().get("CONTENT-TYPE"),
        Some(&b"text/plain"[..])
    );
    assert_eq!(
        read_body(response.into_body().await).await.expect("body"),
        b"hello"
    );
    server.assert_clean();

    let server = scripted([b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n5\r\nhello\r\n6\r\n world\r\n0\r\n\r\n".to_vec()]);
    let body = default_agent()
        .send(loopback_request(Method::GET, server.url("/chunked")))
        .await
        .expect("chunked")
        .into_body()
        .await;
    assert_eq!(read_body(body).await.expect("body"), b"hello world");
    server.assert_clean();

    let dead = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let dead_url = format!("http://{}/", dead.local_addr().expect("address"));
    drop(dead);
    assert!(matches!(
        default_agent()
            .send(loopback_request(
                Method::GET,
                url::Url::parse(&dead_url).expect("url")
            ))
            .await,
        Err(NetError::Transport(_))
    ));

    let server = TestServer::start(|connection| {
        connection.read_request();
        std::thread::sleep(Duration::from_millis(300));
    });
    assert!(matches!(
        Agent::new(
            AgentOptions {
                timeout_global: Some(Duration::from_millis(60)),
                ..AgentOptions::default()
            },
            &NativeOptions::default()
        )
        .send(loopback_request(Method::GET, server.url("/stall")))
        .await,
        Err(NetError::Transport(TransportError::Timeout(
            TimeoutKind::Global
        )))
    ));
    server.assert_clean();
}

fn redirect_server(hop_delay: Duration, redirects: u8) -> (TestServer, Arc<AtomicU8>) {
    let hops = Arc::new(AtomicU8::new(0));
    let server_hops = Arc::clone(&hops);
    let server = TestServer::start(move |connection| {
        connection.read_request();
        std::thread::sleep(hop_delay);
        let number = server_hops.fetch_add(1, Ordering::Relaxed) + 1;
        let payload = if number <= redirects {
            canned_redirect(302, "/next")
        } else {
            canned_ok(&[], b"landed")
        };
        let _ = connection.write_all(&payload);
    });
    (server, hops)
}

#[tokio::test]
async fn timeout_global_covers_every_redirect_hop() {
    let hop_delay = Duration::from_millis(150);
    let global = Duration::from_millis(400);
    let (server, _hops) = redirect_server(hop_delay, 2);
    let started = Instant::now();
    let result = Agent::new(
        AgentOptions {
            timeout_global: Some(global),
            ..AgentOptions::default()
        },
        &NativeOptions::default(),
    )
    .send(loopback_request(Method::GET, server.url("/start")))
    .await;
    let elapsed = started.elapsed();
    assert!(
        matches!(
            &result,
            Err(NetError::Transport(TransportError::Timeout(
                TimeoutKind::Global
            )))
        ),
        "expected global timeout, got {result:?}"
    );
    assert!(
        elapsed < global + hop_delay,
        "absolute deadline waited {elapsed:?}"
    );
    server.assert_clean();
}

#[tokio::test]
async fn timeout_per_call_restarts_on_every_redirect_hop() {
    let hop_delay = Duration::from_millis(100);
    let per_call = Duration::from_millis(500);
    let (server, hops) = redirect_server(hop_delay, 6);
    let result = Agent::new(
        AgentOptions {
            timeout_per_call: Some(per_call),
            ..AgentOptions::default()
        },
        &NativeOptions::default(),
    )
    .send(loopback_request(Method::GET, server.url("/start")))
    .await;
    assert!(
        matches!(&result, Ok(response) if response.status() == 200),
        "each hop gets its own per-call deadline, got {result:?}"
    );
    assert_eq!(
        hops.load(Ordering::Relaxed),
        7,
        "all seven hops must be served"
    );
    server.assert_clean();
}

#[tokio::test]
async fn timeout_per_call_bounds_a_single_slow_hop() {
    let hop_delay = Duration::from_secs(1);
    let per_call = Duration::from_millis(50);
    let (server, _hops) = redirect_server(hop_delay, 0);
    let started = Instant::now();
    let result = Agent::new(
        AgentOptions {
            timeout_per_call: Some(per_call),
            ..AgentOptions::default()
        },
        &NativeOptions::default(),
    )
    .send(loopback_request(Method::GET, server.url("/start")))
    .await;
    let elapsed = started.elapsed();
    assert!(
        elapsed < Duration::from_millis(500),
        "per-call deadline waited {} ms",
        elapsed.as_millis()
    );
    assert!(
        matches!(
            result,
            Err(NetError::Transport(TransportError::Timeout(
                TimeoutKind::PerCall
            )))
        ),
        "a slow hop must fail with the per-call deadline, got {result:?}"
    );
    server.assert_clean();
}

// https://html.spec.whatwg.org/multipage/links.html#handle-as-a-download
#[tokio::test]
async fn a_download_reads_its_body_past_the_fetch_deadline() {
    let per_call = Duration::from_millis(200);
    let read = async |lift: bool| {
        let server = TestServer::start(move |connection| {
            connection.read_request();
            connection
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\nhe")
                .expect("first half");
            std::thread::sleep(per_call * 2);
            let _peer_may_be_gone = connection.write_all(b"ad");
        });
        let mut body = Agent::new(
            AgentOptions {
                timeout_per_call: Some(per_call),
                ..AgentOptions::default()
            },
            &NativeOptions::default(),
        )
        .send(loopback_request(Method::GET, server.url("/slow")))
        .await
        .expect("head")
        .into_body()
        .await;
        if lift {
            body.lift_deadline();
        }
        let mut read = Vec::new();
        loop {
            match body.read_chunk().await {
                Ok(Some(chunk)) => read.extend_from_slice(&chunk),
                Ok(None) => return Ok(read),
                Err(error) => return Err(error),
            }
        }
    };
    assert!(matches!(
        read(false).await,
        Err(NetError::Transport(TransportError::Timeout(_)))
    ));
    assert_eq!(read(true).await.expect("download"), b"head");
}

#[tokio::test]
async fn response_bodies_stream_and_drop_cancels_the_socket() {
    let first_chunk_delivered = Arc::new(AtomicBool::new(false));
    let server_flag = Arc::clone(&first_chunk_delivered);
    let first = vec![b'a'; 1024];
    let rest = vec![b'b'; 99 * 1024];
    let server = TestServer::start(move |connection| {
        connection.read_request();
        connection
            .write_all(
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n",
                    first.len() + rest.len()
                )
                .as_bytes(),
            )
            .expect("head");
        connection.write_all(&first).expect("first chunk");
        let deadline = Instant::now() + OBSERVE_TIMEOUT;
        while !server_flag.load(Ordering::Acquire) {
            assert!(
                Instant::now() < deadline,
                "body was buffered until completion"
            );
            std::thread::yield_now();
        }
        connection.write_all(&rest).expect("remaining body");
    });
    let mut body = default_agent()
        .send(loopback_request(Method::GET, server.url("/stream")))
        .await
        .expect("stream")
        .into_body()
        .await;
    let mut collected = Vec::new();
    let mut chunks = 0;
    while let Some(chunk) = body.read_chunk().await.expect("chunk") {
        collected.extend_from_slice(&chunk);
        chunks += 1;
        first_chunk_delivered.store(true, Ordering::Release);
    }
    assert_eq!(
        collected,
        [vec![b'a'; 1024], vec![b'b'; 99 * 1024]].concat()
    );
    assert!(chunks > 1);
    server.assert_clean();

    let peer_closed = Arc::new(AtomicBool::new(false));
    let server_flag = Arc::clone(&peer_closed);
    let server = TestServer::start(move |connection| {
        connection.read_request();
        connection
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 65536\r\n\r\npartial")
            .expect("partial body");
        server_flag.store(connection.await_peer_close(), Ordering::Release);
    });
    {
        let mut body = default_agent()
            .send(loopback_request(Method::GET, server.url("/cancel")))
            .await
            .expect("cancel")
            .into_body()
            .await;
        let _ = body.read_chunk().await.expect("partial chunk");
    }
    let deadline = Instant::now() + OBSERVE_TIMEOUT;
    while !peer_closed.load(Ordering::Acquire) {
        assert!(
            Instant::now() < deadline,
            "server never observed the client"
        );
        tokio::task::yield_now().await;
    }
    server.assert_clean();
}

#[tokio::test]
async fn request_shaping_custom_method_fragments_and_rejections_are_wire_visible() {
    let server = scripted([b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n".to_vec()]);
    default_agent()
        .send(loopback_request(
            Method::parse("propfind").expect("custom method"),
            server.url("/m"),
        ))
        .await
        .expect("custom method request");
    assert_eq!(server.requests()[0].method, "propfind");
    server.assert_clean();

    let server = scripted([b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n".to_vec()]);
    let agent = Agent::new(
        AgentOptions {
            identity: net::ValidIdentity::try_from(net::Identity {
                user_agent: net::UserAgent::from_static("builder/default"),
                ..net::Identity::default()
            })
            .expect("identity"),
            ..AgentOptions::default()
        },
        &NativeOptions::default(),
    );
    let mut request = loopback_request(Method::POST, server.url("/shape#fragment"));
    request.headers.append("X-Custom", "alpha").expect("header");
    request
        .headers
        .append("User-Agent", "request/wins")
        .expect("header");
    request.body = Some(b"name=value".to_vec());
    agent.send(request).await.expect("shaped request");
    let request = &server.requests()[0];
    assert_eq!(request.target, "/shape");
    assert_eq!(request.body, b"name=value");
    assert_eq!(request.header("user-agent"), Some("request/wins"));
    assert_eq!(request.header("content-length"), Some("10"));
    server.assert_clean();

    let server = TestServer::start(|connection| {
        connection.read_request();
        connection
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")
            .expect("response");
    });
    let mut request = loopback_request(Method::GET, server.url("/invalid"));
    let result = request.headers.append("X-Bad", "line\r\nInjected: yes");
    assert!(matches!(result, Err(net::HeaderError::InvalidValue(_))));
    assert_eq!(server.requests().len(), 0);
    server.assert_clean();
}

#[tokio::test]
async fn max_redirects_cap_returns_a_redirect_limit() {
    let empty = scripted([canned_redirect(302, ""), canned_redirect(302, "")]);
    assert!(matches!(
        Agent::new(
            AgentOptions {
                max_redirects: 1,
                ..AgentOptions::default()
            },
            &NativeOptions::default()
        )
        .send(loopback_request(Method::GET, empty.url("/empty")))
        .await,
        Err(NetError::RedirectLimit)
    ));
    assert_eq!(empty.requests().len(), 2);
    empty.assert_clean();

    let server = scripted(std::iter::repeat_n(canned_redirect(302, "/loop"), 3));
    assert!(matches!(
        Agent::new(
            AgentOptions {
                max_redirects: 2,
                ..AgentOptions::default()
            },
            &NativeOptions::default()
        )
        .send(loopback_request(Method::GET, server.url("/loop")))
        .await,
        Err(NetError::RedirectLimit)
    ));
    assert_eq!(server.requests().len(), 3);
    server.assert_clean();
}

// https://w3c.github.io/webappsec-referrer-policy/#determine-requests-referrer
// https://fetch.spec.whatwg.org/#http-redirect-fetch
#[tokio::test]
async fn redirect_hops_re_determine_the_referrer() {
    let landed = scripted([canned_ok(&[("Content-Type", "text/plain")], b"landed")]);
    let landed_url = landed.url("/landed");
    let start = scripted([canned_redirect(302, landed_url.as_str())]);
    let source = start.url("/page");
    let mut request = loopback_request(Method::GET, start.url("/start"));
    request.referrer = Referrer::Url(source.clone());
    request.referrer_policy = ReferrerPolicy::StrictOriginWhenCrossOrigin;
    default_agent().send(request).await.expect("redirect chain");
    let first = &start.requests()[0];
    assert_eq!(
        first.header("referer"),
        Some(source.as_str()),
        "a same-origin hop sends the stripped source URL"
    );
    let second = &landed.requests()[0];
    let origin = source.join("/").expect("origin URL");
    assert_eq!(
        second.header("referer"),
        Some(origin.as_str()),
        "a cross-origin hop sends only the previous hop's origin"
    );
    start.assert_clean();
    landed.assert_clean();
}

// https://w3c.github.io/webappsec-fetch-metadata/#abstract-opdef-set-site
#[tokio::test]
async fn every_hop_carries_the_fetch_site_relationship() {
    let landed = scripted([canned_ok(&[], b"landed")]);
    let mut cross_site = landed.url("/landed");
    cross_site
        .set_host(Some("localhost"))
        .expect("host is replaceable");
    let start = scripted([canned_redirect(302, cross_site.as_str())]);
    let mut request = loopback_request(Method::GET, start.url("/start"));
    request.initiator = Some(start.url("/page").origin());
    default_agent().send(request).await.expect("redirect chain");
    assert_eq!(
        start.requests()[0].header("sec-fetch-site"),
        Some("same-origin"),
        "the first hop is the initiator's own origin"
    );
    assert_eq!(
        landed.requests()[0].header("sec-fetch-site"),
        Some("cross-site"),
        "the chain keeps the widest relationship"
    );

    let server = scripted([canned_ok(&[], b"none")]);
    let request = loopback_request(Method::GET, server.url("/"));
    default_agent().send(request).await.expect("no initiator");
    assert_eq!(
        server.requests()[0].header("sec-fetch-site"),
        Some("none"),
        "the user agent, not a document, started it"
    );
}

#[tokio::test]
async fn redirect_gate_can_refuse_the_next_hop() {
    let server = scripted([canned_redirect(302, "/landed"), canned_ok(&[], b"landed")]);
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let mut request = loopback_request(Method::GET, server.url("/start"));
    let seen_gate = Arc::clone(&seen);
    request.on_redirect = Some(Arc::new(move |next, redirects, hop_status| {
        seen_gate
            .lock()
            .expect("gate log")
            .push((next.path().to_owned(), redirects, hop_status));
        net::RedirectDecision::Block { url: next.clone() }
    }));
    let error = default_agent()
        .send(request)
        .await
        .expect_err("refused hop");
    assert!(matches!(
        error,
        NetError::RedirectBlocked { url } if url.path() == "/landed"
    ));
    assert_eq!(
        seen.lock().expect("gate log").as_slice(),
        &[("/landed".to_owned(), 1, 302)]
    );
    assert_eq!(server.requests().len(), 1);
    server.assert_clean();
}

// https://fetch.spec.whatwg.org/#forbidden-header-name
#[tokio::test]
async fn cross_origin_redirect_drops_caller_forbidden_headers() {
    let landing = TestServer::start(|connection| {
        let request = connection.read_request();
        assert_ne!(request.header("host"), Some("evil.example"));
        assert!(request.header("content-length").is_none() || request.body.is_empty());
        connection
            .write_all(&canned_ok(&[], b"landed"))
            .expect("landing");
    });
    let first = TestServer::start({
        let location = format!("http://{}/landed", landing.local_addr());
        move |connection| {
            connection.read_request();
            connection
                .write_all(&canned_redirect(302, &location))
                .expect("redirect");
        }
    });
    let mut request = loopback_request(Method::POST, first.url("/start"));
    request
        .headers
        .append("Host", "evil.example")
        .expect("host");
    request
        .headers
        .append("Content-Length", "7")
        .expect("length");
    request.body = Some(b"field=1".to_vec());
    default_agent()
        .send(request)
        .await
        .expect("cross-origin host stripped");
    first.assert_clean();
    landing.assert_clean();
}

// https://fetch.spec.whatwg.org/#http-redirect-fetch
#[tokio::test]
async fn redirect_status_decides_the_method_and_body_of_the_next_hop() {
    let cases = [
        (301, Method::POST, "GET", false),
        (302, Method::POST, "GET", false),
        (303, Method::POST, "GET", false),
        (303, Method::PUT, "GET", false),
        (303, Method::DELETE, "GET", false),
        (301, Method::PUT, "PUT", true),
        (302, Method::DELETE, "DELETE", true),
        (307, Method::POST, "POST", true),
        (308, Method::POST, "POST", true),
        (303, Method::HEAD, "HEAD", false),
    ];
    for (status, method, next_method, body_survives) in cases {
        let landing = scripted([canned_ok(&[], b"landed")]);
        let first = scripted([canned_redirect(status, landing.url("/landed").as_str())]);
        let mut request = loopback_request(method.clone(), first.url("/start"));
        if method != Method::HEAD {
            request
                .headers
                .append("Content-Type", "text/plain")
                .expect("content-type");
            request.body = Some(b"field=1".to_vec());
        }
        let response = default_agent()
            .send(request)
            .await
            .expect("redirect completes");
        assert_eq!(response.status(), 200, "status={status} method={method}");
        let landed = landing.requests();
        assert_eq!(landed.len(), 1, "status={status} method={method}");
        assert_eq!(
            landed[0].method, next_method,
            "status={status} method={method}"
        );
        if body_survives {
            assert_eq!(
                landed[0].body, b"field=1",
                "status={status} method={method}"
            );
            assert_eq!(
                landed[0].header("content-type"),
                Some("text/plain"),
                "status={status} method={method}"
            );
        } else {
            assert!(
                landed[0].body.is_empty(),
                "status={status} method={method}: body must be dropped"
            );
            assert_eq!(
                landed[0].header("content-type"),
                None,
                "status={status} method={method}: content-type must be dropped"
            );
            assert!(
                matches!(landed[0].header("content-length"), None | Some("0")),
                "status={status} method={method}: unexpected content-length {:?}",
                landed[0].header("content-length")
            );
        }
        first.assert_clean();
        landing.assert_clean();
    }
}

#[tokio::test]
async fn connect_proxy_routes_https_and_reports_denials() {
    let proxy = TestServer::start(|connection| {
        let request = connection.read_request();
        assert_eq!(request.method, "CONNECT");
        assert_eq!(request.target, "origin.test:443");
        assert_eq!(
            request.header("proxy-authorization"),
            Some("Basic dXNlcjpwQHNz")
        );
        connection
            .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\nNOT-TLS")
            .expect("connect 200");
        std::thread::sleep(Duration::from_millis(300));
    });
    let proxy_uri = format!("http://user:p%40ss@{}", proxy.local_addr());
    let proxy_config = proxy_uri
        .parse::<Proxy>()
        .expect("percent-encoded credentials");
    let err = Agent::new(
        AgentOptions::default(),
        &NativeOptions {
            proxy: net::ProxyConfig::All(proxy_config),
            ..NativeOptions::default()
        },
    )
    .send(loopback_request(
        Method::GET,
        url::Url::parse("https://origin.test/").expect("https"),
    ))
    .await
    .expect_err("proxy request");
    assert!(
        matches!(
            err,
            NetError::Transport(TransportError::Connect(_) | TransportError::Tls(_))
        ),
        "unexpected proxy error: {err:?}"
    );
    proxy.assert_clean();

    let denied = TestServer::start(|connection| {
        connection.read_request();
        connection
            .write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n")
            .expect("connect 403");
    });
    assert!(matches!(
        Agent::new(
            AgentOptions::default(),
            &NativeOptions {
                proxy: net::ProxyConfig::All(
                    format!("http://{}", denied.local_addr())
                        .parse::<Proxy>()
                        .expect("proxy authority"),
                ),
                ..NativeOptions::default()
            },
        )
        .send(loopback_request(
            Method::GET,
            url::Url::parse("https://origin.test/").expect("https"),
        ))
        .await,
        Err(NetError::Transport(TransportError::Connect(_)))
    ));
    denied.assert_clean();
}

#[test]
fn proxy_parser_rejects_unsupported_or_ambiguous_authorities() {
    for invalid in [
        "",
        "not a uri",
        "socks5://127.0.0.1:1080",
        "ftp://127.0.0.1:8080",
        "http://",
        "http://proxy.test:8080/some/path",
        "http://proxy.test:8080/?x=1",
        "http://proxy.test:8080/#fragment",
        "http://:secret@proxy.test:8080",
    ] {
        assert_eq!(
            invalid.parse::<Proxy>().expect_err("invalid proxy"),
            net::InvalidProxy,
            "{invalid:?}"
        );
    }
}

#[test]
fn proxy_debug_redacts_credentials() {
    let proxy = "http://user:p%40ss@localhost:8080"
        .parse::<Proxy>()
        .expect("proxy");
    let debug = format!("{proxy:?}");
    assert!(!debug.contains("user"), "{debug}");
    assert!(!debug.contains("p@ss"), "{debug}");
    assert!(!debug.contains("p%40ss"), "{debug}");
}

#[tokio::test]
async fn tls_handshake_failure_is_a_transport_tls_error() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("TLS listener");
    let addr = listener.local_addr().expect("address");
    let worker = std::thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            use std::io::Write as _;
            let _ = stream.write_all(b"NOT-TLS");
        }
    });
    assert!(matches!(
        default_agent()
            .send(loopback_request(
                Method::GET,
                url::Url::parse(&format!("https://{addr}/")).expect("https"),
            ))
            .await,
        Err(NetError::Transport(TransportError::Tls(reason))) if !reason.is_empty()
    ));
    worker.join().expect("TLS worker");
}

#[tokio::test]
async fn environment_proxy_variables_are_ignored() {
    if std::env::var(PROXY_PROBE_FLAG).ok().as_deref() == Some("1") {
        let server = TestServer::start(|connection| {
            connection.read_request();
            connection
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")
                .expect("direct response");
        });
        default_agent()
            .send(loopback_request(Method::GET, server.url("/direct")))
            .await
            .expect("environment proxy must be ignored");
        server.assert_clean();
    } else {
        let proxy = std::net::TcpListener::bind("127.0.0.1:0").expect("proxy bind");
        let proxy_uri = format!("http://{}", proxy.local_addr().expect("proxy address"));
        let status = Command::new(std::env::current_exe().expect("test executable"))
            .args([
                "--exact",
                "send_loopback::environment_proxy_variables_are_ignored",
            ])
            .env(PROXY_PROBE_FLAG, "1")
            .env("HTTP_PROXY", &proxy_uri)
            .env("http_proxy", &proxy_uri)
            .env("HTTPS_PROXY", &proxy_uri)
            .env("https_proxy", &proxy_uri)
            .env("ALL_PROXY", &proxy_uri)
            .env("all_proxy", &proxy_uri)
            .env_remove("NO_PROXY")
            .env_remove("no_proxy")
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit())
            .status()
            .expect("proxy probe");
        assert!(status.success());
    }
}

#[tokio::test]
async fn ipv6_loopback_send_and_connect_paths_are_exercised() {
    let server = TestServer::start_v6(|connection| {
        let request = connection.read_request();
        assert_eq!(request.target, "/v6");
        connection
            .write_all(&canned_ok(&[], b"v6"))
            .expect("v6 response");
    });
    let response = default_agent()
        .send(loopback_request(Method::GET, server.url("/v6")))
        .await
        .expect("ipv6 send");
    assert_eq!(
        read_body(response.into_body().await).await.expect("body"),
        b"v6"
    );
    server.assert_clean();
}

#[tokio::test]
async fn url_credentials_and_scheme_rejections_are_wire_visible() {
    let server = TestServer::start(|connection| {
        let request = connection.read_request();
        assert_eq!(request.header("authorization"), Some("Basic dXNlcjpwQHNz"));
        connection
            .write_all(&canned_ok(&[], b"ok"))
            .expect("auth response");
    });
    let mut url = server.url("/");
    url.set_username("user").expect("username");
    url.set_password(Some("p@ss")).expect("password");
    assert_eq!(url.password(), Some("p%40ss"));
    default_agent()
        .send(loopback_request(Method::GET, url))
        .await
        .expect("basic");
    server.assert_clean();

    assert!(matches!(
        default_agent()
            .send(loopback_request(
                Method::GET,
                url::Url::parse("ws://127.0.0.1/").expect("ws"),
            ))
            .await,
        Err(NetError::RejectedRequest)
    ));
}

fn cors_settings(
    mode: net::cors::RequestMode,
    credentials: net::cors::CredentialsMode,
    origin: url::Origin,
) -> net::cors::CorsSettings {
    net::cors::CorsSettings {
        mode,
        credentials,
        redirect: net::cors::RedirectMode::Follow,
        origin,
    }
}

#[tokio::test]
async fn same_origin_mode_rejects_a_cross_origin_request_before_sending() {
    let server = scripted([canned_ok(&[], b"must not arrive")]);
    let origin = url::Url::parse("https://a.test/")
        .expect("origin URL")
        .origin();
    let mut request = loopback_request(Method::GET, server.url("/"));
    request.cors = cors_settings(
        net::cors::RequestMode::SameOrigin,
        net::cors::CredentialsMode::Omit,
        origin,
    );
    assert!(matches!(
        default_agent().send(request).await,
        Err(NetError::RejectedRequest)
    ));
    assert_eq!(server.requests().len(), 0);
    server.assert_clean();
}

#[tokio::test]
async fn same_origin_mode_rejects_a_redirect_that_crosses_origins() {
    let landing = scripted([canned_ok(&[], b"must not arrive")]);
    let location = landing.url("/landed").to_string();
    let first = TestServer::start(move |connection| {
        connection.read_request();
        connection
            .write_all(&canned_redirect(302, &location))
            .expect("redirect response");
    });
    let origin = first.url("/").origin();
    let mut request = loopback_request(Method::GET, first.url("/start"));
    request.cors = cors_settings(
        net::cors::RequestMode::SameOrigin,
        net::cors::CredentialsMode::Omit,
        origin,
    );
    assert!(matches!(
        default_agent().send(request).await,
        Err(NetError::RejectedRequest)
    ));
    assert_eq!(first.requests().len(), 1);
    assert_eq!(landing.requests().len(), 0);
    first.assert_clean();
    landing.assert_clean();
}

#[tokio::test]
async fn same_origin_post_carries_the_origin_header() {
    let server = scripted([canned_ok(&[], b"ok")]);
    let origin = server.url("/").origin();
    let mut request = loopback_request(Method::POST, server.url("/submit"));
    request.cors = cors_settings(
        net::cors::RequestMode::SameOrigin,
        net::cors::CredentialsMode::Include,
        origin.clone(),
    );
    request.body = Some(b"field=1".to_vec());
    default_agent()
        .send(request)
        .await
        .expect("same-origin POST");
    assert_eq!(
        server.requests()[0].header("origin"),
        Some(origin.ascii_serialization().as_str())
    );
    server.assert_clean();
}

#[tokio::test]
async fn opaque_origin_serializes_null_and_taints_the_hop() {
    let server = TestServer::start(|connection| {
        let request = connection.read_request();
        assert_eq!(request.header("origin"), Some("null"));
        connection
            .write_all(&canned_ok(
                &[("Access-Control-Allow-Origin", "null")],
                b"opaque",
            ))
            .expect("cors response");
    });
    let origin = url::Url::parse("data:text/plain,opaque")
        .expect("opaque URL")
        .origin();
    let mut request = loopback_request(Method::GET, server.url("/"));
    request.cors = cors_settings(
        net::cors::RequestMode::Cors,
        net::cors::CredentialsMode::Omit,
        origin,
    );
    let response = default_agent()
        .send(request)
        .await
        .expect("null passes the CORS check");
    assert_eq!(response.response_type(), net::cors::ResponseType::Cors);
    assert_eq!(server.requests().len(), 1);
    server.assert_clean();
}

#[tokio::test]
async fn redirect_taint_serializes_null_and_null_passes_the_cors_check() {
    let origin = url::Url::parse("https://a.test/")
        .expect("origin URL")
        .origin();
    let landing = TestServer::start(|connection| {
        let request = connection.read_request();
        assert_eq!(request.header("origin"), Some("null"));
        connection
            .write_all(&canned_ok(
                &[("Access-Control-Allow-Origin", "null")],
                b"tainted",
            ))
            .expect("tainted landing response");
    });
    let location = landing.url("/landed").to_string();
    let redirect = TestServer::start(move |connection| {
        connection.read_request();
        connection
            .write_all(
                format!(
                    "HTTP/1.1 302 Found\r\nAccess-Control-Allow-Origin: https://a.test\r\nLocation: {location}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                )
                .as_bytes(),
            )
            .expect("tainted redirect response");
    });
    let mut request = loopback_request(Method::GET, redirect.url("/start"));
    request.cors = cors_settings(
        net::cors::RequestMode::Cors,
        net::cors::CredentialsMode::Omit,
        origin.clone(),
    );
    let response = default_agent()
        .send(request)
        .await
        .expect("null origin passes the CORS check");
    assert_eq!(response.response_type(), net::cors::ResponseType::Cors);
    redirect.assert_clean();
    landing.assert_clean();

    let echoing = TestServer::start(|connection| {
        connection.read_request();
        connection
            .write_all(&canned_ok(
                &[("Access-Control-Allow-Origin", "https://a.test")],
                b"unreadable",
            ))
            .expect("echoing response");
    });
    let location = echoing.url("/landed").to_string();
    let redirect = TestServer::start(move |connection| {
        connection.read_request();
        connection
            .write_all(
                format!(
                    "HTTP/1.1 302 Found\r\nAccess-Control-Allow-Origin: https://a.test\r\nLocation: {location}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                )
                .as_bytes(),
            )
            .expect("redirect response");
    });
    let mut request = loopback_request(Method::GET, redirect.url("/start"));
    request.cors = cors_settings(
        net::cors::RequestMode::Cors,
        net::cors::CredentialsMode::Omit,
        origin,
    );
    assert!(matches!(
        default_agent().send(request).await,
        Err(NetError::RejectedRequest)
    ));
    assert_eq!(echoing.requests().len(), 1);
    redirect.assert_clean();
    echoing.assert_clean();
}

#[tokio::test]
async fn resolve_maps_hit_miss_and_fail() {
    assert_eq!(
        "not-a-spec"
            .parse::<ResolveRule>()
            .expect_err("invalid spec")
            .to_string(),
        "resolve spec \"not-a-spec\" must be PATTERN=IPv4 or PATTERN=fail"
    );

    let server = scripted([canned_ok(&[], b"mapped")]);
    let port = server.local_addr().port();
    let mapped = url::Url::parse(&format!("http://web-platform.test:{port}/")).expect("mapped URL");
    let agent = Agent::new(
        AgentOptions::default(),
        &NativeOptions {
            resolve: vec![
                "nonexistent.*.test=fail"
                    .parse::<ResolveRule>()
                    .expect("fail rule"),
                "*.test=127.0.0.1"
                    .parse::<ResolveRule>()
                    .expect("rewrite rule"),
            ],
            ..NativeOptions::default()
        },
    );
    let response = agent
        .send(loopback_request(Method::GET, mapped))
        .await
        .expect("mapped hit");
    assert_eq!(
        read_body(response.into_body().await).await.expect("body"),
        b"mapped"
    );
    assert_eq!(
        server.requests()[0]
            .header("Host")
            .map(|value| value.split(':').next()),
        Some(Some("web-platform.test"))
    );
    server.assert_clean();

    let miss_server = scripted([canned_ok(&[], b"direct")]);
    let miss = agent
        .send(loopback_request(Method::GET, miss_server.url("/")))
        .await
        .expect("unmapped 127.0.0.1 uses libc");
    assert_eq!(
        read_body(miss.into_body().await).await.expect("body"),
        b"direct"
    );
    miss_server.assert_clean();

    let failed = agent.send(loopback_request(
        Method::GET,
        url::Url::parse("http://nonexistent.web-platform.test/").expect("fail URL"),
    ));
    assert!(matches!(
        failed.await,
        Err(NetError::Transport(TransportError::Dns(_)))
    ));
}

#[tokio::test]
async fn request_deadline_expires_with_a_typed_timeout() {
    let server = TestServer::start(|connection| {
        connection.read_request();
        std::thread::sleep(Duration::from_millis(600));
    });
    let mut request = loopback_request(Method::GET, server.url("/stall"));
    request.deadline = Some(Instant::now() + Duration::from_millis(80));
    let error = default_agent()
        .send(request)
        .await
        .expect_err("deadline must expire");
    assert!(
        matches!(error, NetError::Transport(TransportError::Timeout(_))),
        "unexpected error: {error}"
    );
}

#[tokio::test]
async fn https_dials_offer_h2_before_http1_in_alpn() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let address = listener.local_addr().expect("addr");
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept");
        let hello = read_client_hello(&mut stream);
        let protocols = client_hello_alpn(&hello);
        std::thread::sleep(Duration::from_millis(600));
        protocols
    });

    let url = url::Url::parse(&format!("https://{address}/")).expect("absolute url");
    let mut request = loopback_request(Method::GET, url);
    request.deadline = Some(Instant::now() + Duration::from_millis(80));
    let error = default_agent()
        .send(request)
        .await
        .expect_err("the test listener never completes a TLS handshake");
    assert!(
        matches!(error, NetError::Transport(TransportError::Timeout(_))),
        "unexpected error: {error}"
    );
    assert_eq!(
        server.join().expect("server"),
        vec!["h2".to_owned(), "http/1.1".to_owned()]
    );
}

fn read_client_hello(stream: &mut TcpStream) -> Vec<u8> {
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .expect("read timeout is settable");
    let mut bytes = Vec::new();
    let mut chunk = [0_u8; 4096];
    loop {
        if bytes.len() >= 5 {
            let body = usize::from(u16::from_be_bytes([bytes[3], bytes[4]]));
            if bytes.len() >= 5 + body {
                bytes.truncate(5 + body);
                return bytes;
            }
        }
        let read = stream.read(&mut chunk).expect("client hello is readable");
        assert_ne!(read, 0, "client closed before sending a full ClientHello");
        bytes.extend_from_slice(&chunk[..read]);
    }
}

fn client_hello_alpn(hello: &[u8]) -> Vec<String> {
    assert_eq!(hello.first(), Some(&0x16), "not a TLS handshake record");
    assert_eq!(hello.get(5), Some(&0x01), "not a ClientHello");
    let mut at = 9;
    at += 2 + 32;
    at += 1 + usize::from(hello[at]);
    let suites = usize::from(u16::from_be_bytes([hello[at], hello[at + 1]]));
    at += 2 + suites;
    at += 1 + usize::from(hello[at]);
    let extensions = usize::from(u16::from_be_bytes([hello[at], hello[at + 1]]));
    at += 2;
    let end = at + extensions;
    while at + 4 <= end {
        let kind = usize::from(u16::from_be_bytes([hello[at], hello[at + 1]]));
        let length = usize::from(u16::from_be_bytes([hello[at + 2], hello[at + 3]]));
        at += 4;
        if kind == 16 {
            let list = usize::from(u16::from_be_bytes([hello[at], hello[at + 1]]));
            at += 2;
            let mut protocols = Vec::new();
            let mut entry = at;
            while entry < at + list {
                let len = usize::from(hello[entry]);
                entry += 1;
                protocols.push(String::from_utf8_lossy(&hello[entry..entry + len]).into_owned());
                entry += len;
            }
            return protocols;
        }
        at += length;
    }
    Vec::new()
}

// https://fetch.spec.whatwg.org/#concept-internal-response
#[tokio::test]
async fn an_opaque_response_keeps_the_internal_header_list() {
    let server = scripted([canned_ok(
        &[("x-internal", "kept"), ("content-type", "image/png")],
        b"png",
    )]);
    let origin = url::Url::parse("https://a.test/")
        .expect("origin URL")
        .origin();
    let mut request = loopback_request(Method::GET, server.url("/img"));
    request.cors = cors_settings(
        net::cors::RequestMode::NoCors,
        net::cors::CredentialsMode::Include,
        origin,
    );
    let response = default_agent()
        .send(request)
        .await
        .expect("cross-origin no-cors");
    assert_eq!(
        response.response_type(),
        net::cors::ResponseType::Opaque,
        "a cross-origin no-cors response is opaque"
    );
    assert_eq!(
        response.internal_headers().get("x-internal"),
        Some(b"kept".as_slice()),
        "the unsafe response keeps every field the server sent"
    );
    let filtered = response.filtered();
    assert_eq!(filtered.status(), 0, "page script sees no status");
    assert!(
        filtered.headers().is_empty(),
        "page script sees no field of an opaque response"
    );
    assert!(filtered.url().is_none(), "page script sees no URL");
    assert_eq!(
        read_body(response.into_body().await).await.expect("body"),
        b"png",
        "the body still arrives for the engine consumer"
    );
    server.assert_clean();
}

// https://w3c.github.io/webappsec-csp/#report-violation
#[tokio::test]
async fn a_no_cors_error_request_is_sent_and_refuses_a_redirect() {
    let landing = url::Url::parse("https://b.test/landed").expect("landing URL");
    let server = scripted([canned_redirect(302, landing.as_str())]);
    let origin = url::Url::parse("https://a.test/")
        .expect("origin URL")
        .origin();
    let mut request = loopback_request(Method::POST, server.url("/report"));
    request.cors = net::cors::CorsSettings {
        redirect: net::cors::RedirectMode::Error,
        ..cors_settings(
            net::cors::RequestMode::NoCors,
            net::cors::CredentialsMode::SameOrigin,
            origin,
        )
    };
    assert!(
        matches!(
            default_agent().send(request).await,
            Err(NetError::RejectedRequest)
        ),
        "the redirect response is a network error"
    );
    assert_eq!(
        server.requests().len(),
        1,
        "the request still reached the collector"
    );
    server.assert_clean();
}

// https://fetch.spec.whatwg.org/#main-fetch
#[tokio::test]
async fn a_no_cors_manual_request_is_refused_before_sending() {
    let server = scripted([canned_ok(&[], b"must not arrive")]);
    let origin = url::Url::parse("https://a.test/")
        .expect("origin URL")
        .origin();
    let mut request = loopback_request(Method::GET, server.url("/"));
    request.cors = net::cors::CorsSettings {
        redirect: net::cors::RedirectMode::Manual,
        ..cors_settings(
            net::cors::RequestMode::NoCors,
            net::cors::CredentialsMode::Include,
            origin,
        )
    };
    assert!(matches!(
        default_agent().send(request).await,
        Err(NetError::RejectedRequest)
    ));
    assert_eq!(server.requests().len(), 0);
    server.assert_clean();
}

// https://wicg.github.io/ua-client-hints/#http-ua-hints
#[tokio::test]
async fn a_trustworthy_hop_carries_the_identity_and_its_hints() {
    let server = scripted([canned_ok(&[], b"")]);
    let identity = net::ValidIdentity::try_from(net::Identity {
        user_agent: net::UserAgent::parse("probe/1").expect("user agent"),
        ..net::Identity::default()
    })
    .expect("identity");
    let agent = Agent::new(
        AgentOptions {
            identity: identity.clone(),
            ..AgentOptions::default()
        },
        &NativeOptions::default(),
    );
    agent
        .send(loopback_request(Method::GET, server.url("/")))
        .await
        .expect("request");
    let request = &server.requests()[0];
    assert_eq!(
        request.header("user-agent"),
        Some("probe/1"),
        "the header names the configured identity"
    );
    assert_eq!(
        request.header("sec-ch-ua"),
        Some(identity.as_identity().sec_ch_ua().as_str()),
        "the low-entropy brands agree with the user agent"
    );
    assert_eq!(
        request.header("sec-ch-ua-mobile"),
        Some(identity.as_identity().sec_ch_ua_mobile())
    );
    assert_eq!(
        request.header("sec-ch-ua-platform"),
        Some(identity.as_identity().sec_ch_ua_platform().as_str())
    );
    assert_eq!(
        request.header("accept-language"),
        Some("en-US,en;q=0.9"),
        "the language list becomes one header with Chromium's q-values"
    );
    server.assert_clean();
}

// https://www.rfc-editor.org/rfc/rfc1928
fn socks5_server() -> (
    std::net::SocketAddr,
    std::thread::JoinHandle<(String, u16, String)>,
) {
    use std::io::Write as _;
    let listener = TcpListener::bind("127.0.0.1:0").expect("socks bind");
    let addr = listener.local_addr().expect("socks addr");
    let handle = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("socks accept");
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .expect("read timeout");
        let mut greeting = [0u8; 2];
        stream.read_exact(&mut greeting).expect("greeting");
        assert_eq!(greeting[0], 5, "SOCKS version");
        let mut methods = vec![0u8; usize::from(greeting[1])];
        stream.read_exact(&mut methods).expect("methods");
        stream.write_all(&[5, 0]).expect("method choice");
        let mut head = [0u8; 4];
        stream.read_exact(&mut head).expect("request head");
        assert_eq!(&head[..3], &[5, 1, 0], "CONNECT request");
        let host = match head[3] {
            3 => {
                let mut len = [0u8; 1];
                stream.read_exact(&mut len).expect("domain length");
                let mut name = vec![0u8; usize::from(len[0])];
                stream.read_exact(&mut name).expect("domain");
                String::from_utf8(name).expect("utf8 domain")
            }
            1 => {
                let mut ip = [0u8; 4];
                stream.read_exact(&mut ip).expect("ipv4");
                std::net::Ipv4Addr::from(ip).to_string()
            }
            other => panic!("unexpected address type {other}"),
        };
        let mut port = [0u8; 2];
        stream.read_exact(&mut port).expect("port");
        stream
            .write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0])
            .expect("connect reply");
        let mut request = Vec::new();
        let mut chunk = [0u8; 1024];
        while !request.windows(4).any(|w| w == b"\r\n\r\n") {
            let n = stream.read(&mut chunk).expect("http request");
            assert_ne!(n, 0, "closed before the request head");
            request.extend_from_slice(&chunk[..n]);
        }
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
            .expect("response");
        let line = String::from_utf8_lossy(&request)
            .lines()
            .next()
            .unwrap_or_default()
            .to_owned();
        (host, u16::from_be_bytes(port), line)
    });
    (addr, handle)
}

#[tokio::test]
async fn socks5_proxy_rules_route_plain_http_through_the_proxy() {
    let (addr, server) = socks5_server();
    let rules = net::ProxyRules {
        socks: Some(
            net::SocksProxy::new(&addr.to_string(), net::SocksVersion::V5).expect("socks proxy"),
        ),
        ..net::ProxyRules::default()
    };
    let response = Agent::new(
        AgentOptions {
            timeout_global: Some(OBSERVE_TIMEOUT),
            ..AgentOptions::default()
        },
        &NativeOptions {
            proxy: net::ProxyConfig::Rules(Box::new(rules)),
            ..NativeOptions::default()
        },
    )
    .send(loopback_request(
        Method::GET,
        url::Url::parse("http://origin.test/path").expect("http"),
    ))
    .await
    .expect("request through SOCKS5");
    assert_eq!(response.status(), 200);
    let (host, port, line) = server.join().expect("socks server");
    assert_eq!(host, "origin.test");
    assert_eq!(port, 80, "plain http defaults to port 80");
    assert!(line.starts_with("GET /path "), "{line}");
}

// https://www.openssh.com/txt/socks4.protocol
fn socks4_server() -> (
    std::net::SocketAddr,
    std::thread::JoinHandle<(String, u16, String)>,
) {
    use std::io::Write as _;

    let listener = TcpListener::bind("127.0.0.1:0").expect("socks4 listener");
    let addr = listener.local_addr().expect("socks4 addr");
    let handle = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("socks4 accept");
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .expect("read timeout");
        let mut head = [0u8; 8];
        stream.read_exact(&mut head).expect("request head");
        assert_eq!(head[0], 4, "SOCKS version");
        assert_eq!(head[1], 1, "CONNECT command");
        let port = u16::from_be_bytes([head[2], head[3]]);
        let ip = [head[4], head[5], head[6], head[7]];
        let read_cstr = |stream: &mut std::net::TcpStream| {
            let mut buf = Vec::new();
            let mut byte = [0u8; 1];
            loop {
                stream.read_exact(&mut byte).expect("cstr byte");
                if byte[0] == 0 {
                    break;
                }
                buf.push(byte[0]);
            }
            String::from_utf8(buf).expect("utf8 cstr")
        };
        let _userid = read_cstr(&mut stream);
        let host = if ip[0] == 0 && ip[1] == 0 && ip[2] == 0 && ip[3] != 0 {
            read_cstr(&mut stream)
        } else {
            std::net::Ipv4Addr::from(ip).to_string()
        };
        stream
            .write_all(&[0, 90, 0, 0, 0, 0, 0, 0])
            .expect("socks4 reply");
        let mut request = Vec::new();
        let mut chunk = [0u8; 1024];
        while !request.windows(4).any(|w| w == b"\r\n\r\n") {
            let n = stream.read(&mut chunk).expect("http request");
            assert_ne!(n, 0, "closed before the request head");
            request.extend_from_slice(&chunk[..n]);
        }
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
            .expect("response");
        let line = String::from_utf8_lossy(&request)
            .lines()
            .next()
            .unwrap_or_default()
            .to_owned();
        (host, port, line)
    });
    (addr, handle)
}

#[tokio::test]
async fn socks4_proxy_rules_route_plain_http_through_the_proxy() {
    let (addr, server) = socks4_server();
    let rules = net::ProxyRules {
        socks: Some(
            net::SocksProxy::new(&addr.to_string(), net::SocksVersion::V4).expect("socks4 proxy"),
        ),
        ..net::ProxyRules::default()
    };
    let response = Agent::new(
        AgentOptions {
            timeout_global: Some(OBSERVE_TIMEOUT),
            ..AgentOptions::default()
        },
        &NativeOptions {
            proxy: net::ProxyConfig::Rules(Box::new(rules)),
            ..NativeOptions::default()
        },
    )
    .send(loopback_request(
        Method::GET,
        url::Url::parse("http://127.0.0.1:80/v4path").expect("http"),
    ))
    .await
    .expect("request through SOCKS4");
    assert_eq!(response.status(), 200);
    let (host, port, line) = server.join().expect("socks4 server");
    assert_eq!(host, "127.0.0.1");
    assert_eq!(port, 80, "plain http defaults to port 80");
    assert!(line.starts_with("GET /v4path "), "{line}");
}

#[tokio::test]
async fn no_proxy_hosts_bypass_the_proxy_rules() {
    let server = scripted([b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n".to_vec()]);
    let closed = TcpListener::bind("127.0.0.1:0").expect("closed port");
    let unused = closed.local_addr().expect("closed addr");
    drop(closed);
    let rules = net::ProxyRules {
        http: Some(format!("http://{unused}").parse::<Proxy>().expect("proxy")),
        bypass: vec!["127.0.0.1".into()],
        ..net::ProxyRules::default()
    };
    let response = Agent::new(
        AgentOptions {
            timeout_global: Some(OBSERVE_TIMEOUT),
            ..AgentOptions::default()
        },
        &NativeOptions {
            proxy: net::ProxyConfig::Rules(Box::new(rules)),
            ..NativeOptions::default()
        },
    )
    .send(loopback_request(Method::GET, server.url("/")))
    .await
    .expect("noProxy host goes direct");
    assert_eq!(response.status(), 200);
}

#[tokio::test]
async fn no_proxy_star_bypasses_every_host() {
    let server = scripted([b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n".to_vec()]);
    let closed = TcpListener::bind("127.0.0.1:0").expect("closed port");
    let unused = closed.local_addr().expect("closed addr");
    drop(closed);
    let rules = net::ProxyRules {
        http: Some(format!("http://{unused}").parse::<Proxy>().expect("proxy")),
        bypass: vec!["*".into()],
        ..net::ProxyRules::default()
    };
    let response = Agent::new(
        AgentOptions {
            timeout_global: Some(OBSERVE_TIMEOUT),
            ..AgentOptions::default()
        },
        &NativeOptions {
            proxy: net::ProxyConfig::Rules(Box::new(rules)),
            ..NativeOptions::default()
        },
    )
    .send(loopback_request(Method::GET, server.url("/")))
    .await
    .expect("wildcard noProxy host goes direct");
    assert_eq!(response.status(), 200);
}

// https://w3c.github.io/webdriver-bidi/#command-network-continueRequest
#[tokio::test]
async fn cookie_header_override_replaces_the_store_cookies_on_the_first_hop() {
    let server = scripted([
        canned_ok(&[], b""),
        canned_ok(&[], b""),
        canned_redirect(302, "/landed"),
        canned_ok(&[], b""),
    ]);
    let agent = default_agent();
    let url = server.url("/");
    agent.set_cookie("stored=1; Path=/", &url);

    let mut request = loopback_request(Method::GET, url.clone());
    request.cookie_header = Some("sent=2".to_owned());
    let _ = agent.send(request).await.expect("override");
    let mut request = loopback_request(Method::GET, url.clone());
    request.cookie_header = Some(String::new());
    let _ = agent.send(request).await.expect("empty override");
    let mut request = loopback_request(Method::GET, server.url("/redirect"));
    request.cookie_header = Some("sent=2".to_owned());
    let _ = agent.send(request).await.expect("redirected override");

    let requests = server.requests();
    assert_eq!(requests[0].header("cookie"), Some("sent=2"));
    assert_eq!(requests[1].header("cookie"), None);
    assert_eq!(requests[2].header("cookie"), Some("sent=2"));
    assert_eq!(requests[3].header("cookie"), Some("stored=1"));
}

// https://www.rfc-editor.org/rfc/rfc9110#section-5.5
#[tokio::test]
async fn cookie_header_override_with_a_line_break_is_rejected_before_the_wire() {
    let server = scripted([canned_ok(&[], b"must not arrive")]);
    let mut request = loopback_request(Method::GET, server.url("/"));
    request.cookie_header = Some("a=1\r\nX-Injected: 1".to_owned());
    assert!(
        matches!(
            default_agent().send(request).await,
            Err(NetError::RejectedRequest)
        ),
        "a cookie override containing CRLF must fail before dialing"
    );
    assert_eq!(server.requests().len(), 0);
    server.assert_clean();
}
