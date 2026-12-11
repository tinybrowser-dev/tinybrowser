use std::time::{Duration, Instant};

use net::{
    AddressSpace, Agent, AgentOptions, Destination, NativeOptions, NetError, TransportError,
    WebSocketRequest,
};
use url::Url;

use super::common::TestServer;

fn agent() -> Agent {
    Agent::new(AgentOptions::default(), &NativeOptions::default())
}

fn socket_url(server: &TestServer) -> Url {
    let mut url = server.url("/socket");
    url.set_scheme("ws").expect("ws is a special scheme");
    url
}

fn request(url: Url, deadline: Option<Instant>) -> WebSocketRequest {
    WebSocketRequest {
        url,
        origin: Url::parse("http://example.test/")
            .expect("origin URL")
            .origin(),
        protocols: Vec::new(),
        initiator_space: AddressSpace::Local,
        destination: Destination::Subresource,
        partition_key: None,
        owner: None,
        header_modifications: Vec::new(),
        cookie_header: None,
        deadline,
        max_message_bytes: 64 * 1024 * 1024,
    }
}

// https://websockets.spec.whatwg.org/#websocket-opening-handshake
// https://fetch.spec.whatwg.org/#http-redirect-fetch — redirect mode "error" turns a 3xx handshake response into a network error
#[tokio::test]
async fn a_redirected_handshake_fails_the_socket() {
    let server = TestServer::start(|connection| {
        let request = connection.read_request();
        assert_eq!(request.header("upgrade"), Some("websocket"));
        connection
            .write_all(
                b"HTTP/1.1 302 Found\r\nLocation: ws://example.test/elsewhere\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            )
            .expect("write redirect");
    });
    let started = Instant::now();
    let result = tokio::time::timeout(
        Duration::from_secs(5),
        agent().websocket(request(socket_url(&server), None)),
    )
    .await
    .expect("a 3xx handshake must not hang");
    let Err(error) = result else {
        panic!("a 3xx handshake must fail the socket instead of opening it");
    };
    assert!(
        matches!(error, NetError::Transport(_)),
        "a 3xx handshake is a network error: {error:?}"
    );
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "the failure must be prompt"
    );
    server.assert_clean();
}

// https://wicg.github.io/private-network-access/#integration-with-fetch
#[tokio::test]
async fn a_public_initiator_cannot_reach_a_loopback_literal() {
    let server = TestServer::start(|connection| {
        let _request = connection.read_request();
        let _ = connection.write_all(
            b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        );
    });
    let mut public = request(socket_url(&server), None);
    public.initiator_space = AddressSpace::Public;
    let Err(error) = agent().websocket(public).await else {
        panic!("a public initiator cannot dial a loopback literal");
    };
    assert!(matches!(error, NetError::RejectedRequest), "{error:?}");
    assert!(
        server.requests().is_empty(),
        "the address-space check runs before any TCP connection"
    );

    let local = request(socket_url(&server), None);
    assert!(matches!(
        agent().websocket(local).await,
        Err(NetError::Transport(_))
    ));
    assert_eq!(
        server.requests().len(),
        1,
        "a local initiator reaches the loopback literal"
    );
    server.assert_clean();
}

// https://websockets.spec.whatwg.org/#websocket-opening-handshake — a server that never answers the handshake must not hold the socket forever
#[tokio::test]
async fn a_stalled_handshake_respects_the_deadline() {
    let server = TestServer::start(|connection| {
        connection.read_request();
        std::thread::sleep(Duration::from_millis(1_000));
    });
    let started = Instant::now();
    let result = agent()
        .websocket(request(
            socket_url(&server),
            Some(Instant::now() + Duration::from_millis(100)),
        ))
        .await;
    let Err(error) = result else {
        panic!("a stalled handshake must time out instead of opening");
    };
    assert!(
        matches!(error, NetError::Transport(TransportError::Timeout(_))),
        "a stalled handshake is a timeout: {error:?}"
    );
    assert!(
        started.elapsed() < Duration::from_millis(800),
        "the deadline must cut the wait: {:?}",
        started.elapsed()
    );
    server.assert_clean();
}
