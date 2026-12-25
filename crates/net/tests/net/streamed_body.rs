// https://docs.rs/native-tls/0.2/native_tls/struct.TlsAcceptorBuilder.html#method.accept_alpn — the macOS backend ignores it, so a test server there never negotiates HTTP/2.
#![cfg(not(target_os = "macos"))]

use std::convert::Infallible;

use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::service::service_fn;
use hyper_util::rt::{TokioExecutor, TokioIo};
use native_tls::{Identity, TlsAcceptor};
use net::{Agent, AgentOptions, Method, NativeOptions, NetError, RequestBody, TrustedCa};
use tokio::net::TcpListener;
use url::Url;

use super::common::{TestServer, loopback_request, read_body};

const TLS_CERT_PEM: &str =
    include_str!("../../../../tests/fixtures/tls/loopback-127.0.0.1.crt.pem");
const TLS_KEY_PEM: &str = include_str!("../../../../tests/fixtures/tls/loopback-127.0.0.1.key.pem");

fn response(status: u16, header: Option<(&str, &str)>, body: Bytes) -> http::Response<Full<Bytes>> {
    let mut response = http::Response::builder().status(status);
    if let Some((name, value)) = header {
        response = response.header(name, value);
    }
    response.body(Full::new(body)).expect("response")
}

const TOGETHER: usize = 20;
static ARRIVED: std::sync::LazyLock<tokio::sync::Barrier> =
    std::sync::LazyLock::new(|| tokio::sync::Barrier::new(TOGETHER));

async fn answer(
    request: http::Request<Incoming>,
) -> Result<http::Response<Full<Bytes>>, Infallible> {
    Ok(match request.uri().path() {
        "/together" => {
            let _ = ARRIVED.wait().await;
            response(200, None, Bytes::new())
        }
        "/early" => response(200, None, Bytes::from_static(b"early")),
        "/307" => response(307, Some(("location", "/echo")), Bytes::new()),
        "/303" => response(303, Some(("location", "/echo")), Bytes::new()),
        "/401" => response(
            401,
            Some(("www-authenticate", "Basic realm=x")),
            Bytes::new(),
        ),
        _ => {
            let method = request.method().to_string();
            let body = match request.into_body().collect().await {
                Ok(body) => body.to_bytes(),
                Err(error) => Bytes::from(error.to_string()),
            };
            response(200, Some(("x-method", &method)), body)
        }
    })
}

async fn h2_server() -> Url {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let address = listener.local_addr().expect("local addr");
    let identity = Identity::from_pkcs8(TLS_CERT_PEM.as_bytes(), TLS_KEY_PEM.as_bytes())
        .expect("the test identity parses");
    let acceptor = TlsAcceptor::builder(identity)
        .accept_alpn(&["h2"])
        .build()
        .expect("tls acceptor");
    let acceptor = tokio_native_tls::TlsAcceptor::from(acceptor);
    let _server = tokio::spawn(async move {
        loop {
            let (stream, _) = listener.accept().await.expect("accept");
            let stream = acceptor.accept(stream).await.expect("tls handshake");
            let _connection = tokio::spawn(
                hyper::server::conn::http2::Builder::new(TokioExecutor::new())
                    .serve_connection(TokioIo::new(stream), service_fn(answer)),
            );
        }
    });
    Url::parse(&format!("https://{address}/")).expect("url")
}

fn agent() -> Agent {
    Agent::new(
        AgentOptions::default(),
        &NativeOptions {
            tls_cas: vec![TrustedCa::from_pem(TLS_CERT_PEM.as_bytes()).expect("ca")],
            ..NativeOptions::default()
        },
    )
}

fn upload(url: &Url, path: &str) -> (tokio::sync::mpsc::Sender<net::RequestChunk>, net::Request) {
    let (sender, stream) = net::request_stream();
    let mut request = loopback_request(Method::POST, url.join(path).expect("path"));
    request.cors = net::cors::CorsSettings {
        mode: net::cors::RequestMode::Cors,
        credentials: net::cors::CredentialsMode::SameOrigin,
        redirect: net::cors::RedirectMode::Follow,
        origin: url.origin(),
    };
    request.body = Some(RequestBody::Stream(stream));
    (sender, request)
}

// https://fetch.spec.whatwg.org/#concept-request-transmit-body
#[tokio::test]
async fn a_streamed_body_is_sent_while_the_page_still_writes_it() {
    let url = h2_server().await;
    let (sender, request) = upload(&url, "/echo");
    let _page = tokio::spawn(async move {
        for chunk in ["first ", "second ", "third"] {
            sender
                .send(Ok(Bytes::from_static(chunk.as_bytes())))
                .await
                .expect("the transport reads the stream");
        }
    });
    let response = agent().send(request).await.expect("upload");
    assert_eq!(response.status(), 200);
    assert_eq!(
        read_body(response.into_body().await).await.expect("body"),
        b"first second third".as_slice()
    );
}

// https://fetch.spec.whatwg.org/#concept-http-network-fetch
#[tokio::test]
async fn a_response_may_arrive_before_a_streamed_body_ends() {
    let url = h2_server().await;
    let (_open, request) = upload(&url, "/early");
    let response = agent().send(request).await.expect("early response");
    assert_eq!(response.status(), 200);
}

// https://fetch.spec.whatwg.org/#fetch-controller-terminate
#[tokio::test]
async fn an_aborted_streamed_body_fails_the_request() {
    let url = h2_server().await;
    let (sender, request) = upload(&url, "/echo");
    let _page = tokio::spawn(async move {
        sender
            .send(Ok(Bytes::from_static(b"first")))
            .await
            .expect("the transport reads the stream");
        let _ = sender.send(Err(net::RequestAborted)).await;
    });
    assert!(matches!(
        agent().send(request).await,
        Err(NetError::Transport(_))
    ));
}

// https://fetch.spec.whatwg.org/#http-redirect-fetch
// https://fetch.spec.whatwg.org/#http-network-or-cache-fetch
#[tokio::test]
async fn a_streamed_body_is_never_sent_twice() {
    let url = h2_server().await;
    for path in ["/307", "/401"] {
        let (_open, request) = upload(&url, path);
        assert!(
            matches!(agent().send(request).await, Err(NetError::RejectedRequest)),
            "{path}"
        );
    }
    let (_open, request) = upload(&url, "/303");
    let response = agent().send(request).await.expect("a 303 drops the body");
    assert_eq!(response.final_url().path(), "/echo");
}

// https://fetch.spec.whatwg.org/#concept-http-network-fetch
#[tokio::test]
async fn an_http1_connection_refuses_a_streamed_body() {
    let server = TestServer::start(|connection| {
        let _ = connection.await_peer_close();
    });
    let url = server.url("/");
    let (_open, request) = upload(&url, "/echo");
    assert!(matches!(
        agent().send(request).await,
        Err(NetError::Transport(_))
    ));
    assert!(server.requests().is_empty());
}

// https://www.rfc-editor.org/rfc/rfc9113#section-5.1.2 — the server answers none of them before all of them arrive, so a client that sends fewer at a time never finishes.
#[tokio::test]
async fn an_http2_connection_carries_more_requests_than_an_http1_host_may_open() {
    let url = h2_server().await;
    let agent = agent();
    let first = loopback_request(Method::GET, url.join("/early").expect("path"));
    assert_eq!(agent.send(first).await.expect("first").status(), 200);
    let mut requests = tokio::task::JoinSet::new();
    for _ in 0..TOGETHER {
        let agent = agent.clone();
        let request = loopback_request(Method::GET, url.join("/together").expect("path"));
        requests.spawn(async move { agent.send(request).await.map(|response| response.status()) });
    }
    let statuses = tokio::time::timeout(std::time::Duration::from_secs(10), requests.join_all())
        .await
        .expect("every request is in flight at once");
    assert!(
        statuses.iter().all(|status| matches!(status, Ok(200))),
        "{statuses:?}"
    );
}
