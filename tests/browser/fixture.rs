use std::fmt::Write as _;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

const CLI_TIMEOUT: Duration = Duration::from_secs(60);

pub(crate) type BidiSocket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

pub(crate) async fn bidi_call(
    socket: &mut BidiSocket,
    next_id: &mut u64,
    method: &str,
    params: Value,
) -> Value {
    use futures_util::{SinkExt as _, StreamExt as _};

    let id = *next_id;
    *next_id += 1;
    let payload = json!({"id": id, "method": method, "params": params}).to_string();
    socket
        .send(tokio_tungstenite::tungstenite::Message::text(payload))
        .await
        .expect("send");
    loop {
        let message = socket.next().await.expect("reply").expect("frame");
        if let tokio_tungstenite::tungstenite::Message::Text(text) = message {
            let reply: Value = serde_json::from_str(&text).expect("bidi reply json");
            if reply["id"] == json!(id) {
                return reply;
            }
        }
    }
}

pub(crate) async fn bidi_call_collecting(
    socket: &mut BidiSocket,
    next_id: &mut u64,
    method: &str,
    params: Value,
) -> (Value, Vec<Value>) {
    use futures_util::{SinkExt as _, StreamExt as _};

    let id = *next_id;
    *next_id += 1;
    let payload = json!({"id": id, "method": method, "params": params}).to_string();
    socket
        .send(tokio_tungstenite::tungstenite::Message::text(payload))
        .await
        .expect("send");
    let mut events = Vec::new();
    loop {
        let message = socket.next().await.expect("reply").expect("frame");
        if let tokio_tungstenite::tungstenite::Message::Text(text) = message {
            let reply: Value = serde_json::from_str(&text).expect("bidi json");
            if reply["id"] == json!(id) {
                return (reply, events);
            }
            if reply["type"] == json!("event") {
                events.push(reply);
            }
        }
    }
}

pub(crate) fn bidi_runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime")
}

pub(crate) async fn bidi_connect(fixture: &Fixture) -> (BidiSocket, u64) {
    let url = format!("ws://{}/session", fixture.endpoint());
    let (mut socket, _response) = tokio_tungstenite::connect_async(&url)
        .await
        .expect("bidi websocket");
    let mut next_id = 1;
    let opened = bidi_call(
        &mut socket,
        &mut next_id,
        "session.new",
        json!({"capabilities": {}}),
    )
    .await;
    assert_eq!(opened["type"], json!("success"), "{opened}");
    (socket, next_id)
}

pub(crate) fn png_dimensions(png: &[u8]) -> (u32, u32) {
    assert!(png.len() >= 24, "a truncated PNG");
    (
        u32::from_be_bytes(png[16..20].try_into().expect("four bytes")),
        u32::from_be_bytes(png[20..24].try_into().expect("four bytes")),
    )
}

pub(crate) fn base64_decode(input: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut buf = 0u32;
    let mut bits = 0u8;
    for byte in input.bytes() {
        let val = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' | b'\n' | b'\r' | b' ' => continue,
            other => panic!("invalid base64 byte: {other}"),
        };
        buf = (buf << 6) | u32::from(val);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(u8::try_from(buf >> bits).expect("six bits fit in a byte"));
            buf &= (1 << bits) - 1;
        }
    }
    out
}

pub(crate) struct Screenshot {
    width: u32,
    pixels: Vec<u8>,
}

impl Screenshot {
    pub(crate) fn decode(data: &str) -> Self {
        let png = base64_decode(data);
        let decoder = png::Decoder::new(std::io::Cursor::new(png));
        let mut reader = decoder.read_info().expect("png header");
        let mut pixels = vec![0; reader.output_buffer_size().expect("png buffer size")];
        let info = reader.next_frame(&mut pixels).expect("png frame");
        pixels.truncate(info.buffer_size());
        Self {
            width: info.width,
            pixels,
        }
    }

    pub(crate) fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        let offset = ((y * self.width + x) * 4) as usize;
        self.pixels[offset..offset + 4]
            .try_into()
            .expect("one pixel")
    }

    pub(crate) fn region(&self, x: u32, y: u32, width: u32, height: u32) -> Vec<[u8; 4]> {
        (y..y + height)
            .flat_map(|row| (x..x + width).map(move |column| (column, row)))
            .map(|(column, row)| self.pixel(column, row))
            .collect()
    }
}

pub(crate) fn web_store_reachable() -> bool {
    use std::net::{TcpStream, ToSocketAddrs};
    let Ok(addresses) = "clients2.google.com:443".to_socket_addrs() else {
        return false;
    };
    addresses
        .into_iter()
        .any(|address| TcpStream::connect_timeout(&address, Duration::from_secs(2)).is_ok())
}

pub(crate) fn archive_extension() -> Vec<u8> {
    use base64::Engine as _;
    let key = base64::engine::general_purpose::STANDARD.encode(b"a development public key in DER");
    let manifest = format!(
        r#"{{"manifest_version": 3, "name": "Archive Extension", "version": "1.0", "key": "{key}"}}"#
    );
    extension_archive(&[
        ("manifest.json", manifest.as_bytes()),
        ("page.html", b"<!doctype html><title>Archive page</title>"),
    ])
}

pub(crate) fn read_request_head(stream: &mut impl Read) -> Option<String> {
    let head = read_request_head_bytes(stream)?;
    Some(String::from_utf8_lossy(&head).into_owned())
}

pub(crate) fn read_request_head_bytes(stream: &mut impl Read) -> Option<Vec<u8>> {
    let mut head = Vec::new();
    let mut chunk = [0_u8; 512];
    let deadline = Instant::now() + Duration::from_secs(10);
    while !head.windows(4).any(|window| window == b"\r\n\r\n") {
        if Instant::now() >= deadline {
            return None;
        }
        match stream.read(&mut chunk) {
            Ok(0) => return None,
            Ok(n) => head.extend_from_slice(&chunk[..n]),
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) => {}
            Err(error) => {
                eprintln!("test server read failed: {error}");
                return None;
            }
        }
    }
    Some(head)
}

pub(crate) fn server() -> (TcpListener, std::net::SocketAddr) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("server bind");
    let address = listener.local_addr().expect("server addr");
    (listener, address)
}

const TLS_CERT_PEM: &[u8] = include_bytes!("../fixtures/tls/loopback-127.0.0.1.crt.pem");
const TLS_KEY_PEM: &[u8] = include_bytes!("../fixtures/tls/loopback-127.0.0.1.key.pem");
pub(crate) const TLS_CA_FLAG: &str = concat!(
    "--tls-ca=",
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/tls/loopback-127.0.0.1.crt.pem"
);

#[derive(Clone)]
pub(crate) struct Response {
    status: u16,
    reason: &'static str,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Response {
    pub(crate) fn header(mut self, name: &str, value: &str) -> Self {
        self.headers.push((name.to_owned(), value.to_owned()));
        self
    }

    pub(crate) fn status(mut self, status: u16, reason: &'static str) -> Self {
        self.status = status;
        self.reason = reason;
        self
    }

    pub(crate) fn not_found() -> Self {
        Self {
            status: 404,
            reason: "Not Found",
            headers: Vec::new(),
            body: Vec::new(),
        }
    }

    fn render(&self, head: &str, cors: bool) -> Vec<u8> {
        let mut response = format!(
            "HTTP/1.1 {} {}\r\nContent-Length: {}\r\nConnection: close\r\n",
            self.status,
            self.reason,
            self.body.len()
        );
        for (name, value) in &self.headers {
            let _ = write!(response, "{name}: {value}\r\n");
        }
        if cors {
            match request_header(head, "origin") {
                Some(origin) => {
                    let _ = write!(
                        response,
                        "Access-Control-Allow-Origin: {origin}\r\nAccess-Control-Allow-Credentials: true\r\nVary: Origin\r\n"
                    );
                }
                None => response.push_str("Access-Control-Allow-Origin: *\r\n"),
            }
        }
        response.push_str("\r\n");
        let mut response = response.into_bytes();
        response.extend_from_slice(&self.body);
        response
    }
}

pub(crate) fn ok(content_type: &str, body: &[u8]) -> Response {
    Response {
        status: 200,
        reason: "OK",
        headers: vec![("Content-Type".to_owned(), content_type.to_owned())],
        body: body.to_vec(),
    }
}

pub(crate) fn redirect_status(status: u16, reason: &'static str, location: &str) -> Response {
    Response {
        status,
        reason,
        headers: vec![("Location".to_owned(), location.to_owned())],
        body: Vec::new(),
    }
}

pub(crate) fn redirect(location: &str) -> Response {
    redirect_status(302, "Found", location)
}

pub(crate) const PIXEL: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0xda, 0x63, 0xfc, 0xcf, 0xc0, 0x50,
    0x0f, 0x00, 0x04, 0x85, 0x01, 0x80, 0x84, 0xa9, 0x8c, 0x21, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

pub(crate) struct RecordedRequest {
    pub(crate) path: String,
    pub(crate) head: String,
}

type Handler = Arc<dyn Fn(&str) -> Response + Send + Sync>;

fn route_table(routes: Vec<(&'static str, Response)>) -> Handler {
    Arc::new(move |head| {
        let path = request_target(head);
        routes
            .iter()
            .find(|(route, _)| path == Some(*route))
            .map_or_else(Response::not_found, |(_, response)| response.clone())
    })
}

pub(crate) struct TestServer {
    address: std::net::SocketAddr,
    receiver: Mutex<mpsc::Receiver<RecordedRequest>>,
    history: Mutex<Vec<RecordedRequest>>,
    released: Arc<(Mutex<bool>, Condvar)>,
}

impl TestServer {
    pub(crate) fn start(routes: Vec<(&'static str, Response)>, hold: Option<&'static str>) -> Self {
        Self::with_options(routes, hold, true, Duration::ZERO)
    }

    pub(crate) fn start_with(handler: impl Fn(&str) -> Response + Send + Sync + 'static) -> Self {
        let (listener, _) = server();
        Self::serve(
            listener,
            Arc::new(handler),
            None,
            true,
            Duration::ZERO,
            None,
        )
    }

    // https://fetch.spec.whatwg.org/#cors-check
    pub(crate) fn start_without_cors(routes: Vec<(&'static str, Response)>) -> Self {
        Self::with_options(routes, None, false, Duration::ZERO)
    }

    pub(crate) fn serve_on(listener: TcpListener, routes: Vec<(&'static str, Response)>) -> Self {
        Self::serve(
            listener,
            route_table(routes),
            None,
            true,
            Duration::ZERO,
            None,
        )
    }

    pub(crate) fn serve_on_after(
        listener: TcpListener,
        routes: Vec<(&'static str, Response)>,
        delay: Duration,
    ) -> Self {
        Self::serve(listener, route_table(routes), None, true, delay, None)
    }

    fn with_options(
        routes: Vec<(&'static str, Response)>,
        hold: Option<&'static str>,
        cors: bool,
        delay: Duration,
    ) -> Self {
        let (listener, _) = server();
        Self::serve(listener, route_table(routes), hold, cors, delay, None)
    }

    pub(crate) fn start_tls(handler: impl Fn(&str) -> Response + Send + Sync + 'static) -> Self {
        let (listener, _) = server();
        let identity = native_tls::Identity::from_pkcs8(TLS_CERT_PEM, TLS_KEY_PEM)
            .expect("the test identity parses");
        let acceptor = native_tls::TlsAcceptor::new(identity).expect("tls acceptor");
        Self::serve(
            listener,
            Arc::new(handler),
            None,
            true,
            Duration::ZERO,
            Some(acceptor),
        )
    }

    fn serve(
        listener: TcpListener,
        handler: Handler,
        hold: Option<&'static str>,
        cors: bool,
        delay: Duration,
        tls: Option<native_tls::TlsAcceptor>,
    ) -> Self {
        let address = listener.local_addr().expect("server addr");
        let (sender, receiver) = mpsc::channel();
        let released: Arc<(Mutex<bool>, Condvar)> = Arc::default();
        let flag = Arc::clone(&released);
        thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let sender = sender.clone();
                let flag = Arc::clone(&flag);
                let handler = Arc::clone(&handler);
                let tls = tls.clone();
                thread::spawn(move || {
                    if let Some(acceptor) = tls {
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
                        let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
                        let Ok(mut stream) = acceptor.accept(stream) else {
                            return;
                        };
                        let _ = stream
                            .get_ref()
                            .set_read_timeout(Some(Duration::from_millis(100)));
                        answer(&mut stream, &handler, hold, cors, delay, &sender, &flag);
                        return;
                    }
                    let _ = stream.set_read_timeout(Some(Duration::from_millis(100)));
                    answer(&mut stream, &handler, hold, cors, delay, &sender, &flag);
                });
            }
        });
        Self {
            address,
            receiver: Mutex::new(receiver),
            history: Mutex::new(Vec::new()),
            released,
        }
    }

    pub(crate) fn address(&self) -> std::net::SocketAddr {
        self.address
    }

    pub(crate) fn wait(&self, path: &str) -> String {
        poll_until(&format!("a request for {path}"), || {
            self.drain();
            self.history
                .lock()
                .expect("request history")
                .iter()
                .rev()
                .find(|request| request.path == path)
                .map(|request| request.head.clone())
        })
    }

    pub(crate) fn requested(&self, path: &str) -> bool {
        self.drain();
        self.history
            .lock()
            .expect("request history")
            .iter()
            .any(|request| request.path == path)
    }

    pub(crate) fn wait_count(&self, path: &str, count: usize) -> Vec<String> {
        poll_until(&format!("{count} requests for {path}"), || {
            let heads = self.history(path);
            (heads.len() >= count).then_some(heads)
        })
    }

    pub(crate) fn history(&self, path: &str) -> Vec<String> {
        self.drain();
        self.history
            .lock()
            .expect("request history")
            .iter()
            .filter(|request| request.path == path)
            .map(|request| request.head.clone())
            .collect()
    }

    fn drain(&self) {
        let receiver = self.receiver.lock().expect("request channel");
        while let Ok(recorded) = receiver.try_recv() {
            self.history.lock().expect("request history").push(recorded);
        }
    }

    pub(crate) fn release(&self) {
        let (lock, condvar) = &*self.released;
        *lock.lock().expect("release flag") = true;
        condvar.notify_all();
    }
}

fn answer(
    stream: &mut (impl Read + Write),
    handler: &Handler,
    hold: Option<&str>,
    cors: bool,
    delay: Duration,
    sender: &mpsc::Sender<RecordedRequest>,
    flag: &(Mutex<bool>, Condvar),
) {
    let Some(head) = read_request_head(stream) else {
        return;
    };
    let Some(path) = request_target(&head) else {
        return;
    };
    let _ = sender.send(RecordedRequest {
        path: path.to_owned(),
        head: head.clone(),
    });
    if hold == Some(path) {
        let (lock, condvar) = flag;
        let mut released = lock.lock().expect("release flag");
        while !*released {
            released = condvar.wait(released).expect("release wait");
        }
    }
    if !delay.is_zero() {
        thread::sleep(delay);
    }
    let _ = stream.write_all(&handler(&head).render(&head, cors));
}

pub(crate) fn poll_until<T>(what: &str, probe: impl FnMut() -> Option<T>) -> T {
    test_support::wait_until(what, Duration::from_secs(10), probe)
}

pub(crate) fn pid_alive(pid: u32) -> bool {
    std::path::Path::new("/proc").join(pid.to_string()).exists()
}

pub(crate) fn renderer_children(daemon: u32) -> Vec<u32> {
    let mut children = Vec::new();
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return children;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(pid) = name.to_str().and_then(|name| name.parse::<u32>().ok()) else {
            continue;
        };
        let Ok(cmdline) = std::fs::read(entry.path().join("cmdline")) else {
            continue;
        };
        if !cmdline
            .split(|byte| *byte == 0)
            .any(|arg| arg == b"--renderer")
        {
            continue;
        }
        let Ok(stat) = std::fs::read_to_string(entry.path().join("stat")) else {
            continue;
        };
        let Some((_, after_comm)) = stat.rsplit_once(')') else {
            continue;
        };
        if after_comm
            .split_whitespace()
            .nth(1)
            .and_then(|ppid| ppid.parse::<u32>().ok())
            == Some(daemon)
        {
            children.push(pid);
        }
    }
    children
}

pub(crate) fn request_target(head: &str) -> Option<&str> {
    let line = head.lines().next()?;
    let mut parts = line.split_whitespace();
    let method = parts.next()?;
    let target = parts.next()?;
    let version = parts.next()?;
    (!method.is_empty() && version.starts_with("HTTP/")).then_some(target)
}

pub(crate) fn request_header<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    head.lines().skip(1).find_map(|line| {
        let (header, value) = line.split_once(':')?;
        header.eq_ignore_ascii_case(name).then(|| value.trim())
    })
}

pub(crate) fn create_target(client: &mut cdp::Client, url: &str) -> String {
    let created = client
        .call("Target.createTarget", &json!({"url": url}), None)
        .expect("create");
    created["targetId"].as_str().expect("id").to_owned()
}

pub(crate) fn load_page(client: &mut cdp::Client, url: &str, timeout: Duration) -> String {
    let target_id = create_target(client, "about:blank");
    let session = attach(client, &target_id);
    client
        .call("Page.navigate", &json!({"url": url}), Some(&session))
        .expect("navigate");
    wait_for_load(client, &session, timeout);
    session
}

pub(crate) fn attach_target(client: &mut cdp::Client, target_id: &str) -> String {
    let attached = client
        .call(
            "Target.attachToTarget",
            &json!({"targetId": target_id, "flatten": true}),
            None,
        )
        .expect("attach");
    attached["sessionId"].as_str().expect("session").to_owned()
}

pub(crate) fn attach(client: &mut cdp::Client, target_id: &str) -> String {
    let session = attach_target(client, target_id);
    client
        .call("Page.enable", &json!({}), Some(&session))
        .expect("enable Page events");
    session
}

pub(crate) fn wait_for_load(client: &mut cdp::Client, session: &str, timeout: Duration) {
    let deadline = Instant::now() + timeout;
    loop {
        match client
            .read_event(Duration::from_millis(500))
            .expect("read event")
        {
            cdp::ClientEvent::Event(event)
                if event["method"] == json!("Page.loadEventFired")
                    && event["sessionId"] == json!(session) =>
            {
                return;
            }
            cdp::ClientEvent::Event(_) | cdp::ClientEvent::Idle => {}
            cdp::ClientEvent::Closed => panic!("cdp connection closed before the load event"),
        }
        assert!(Instant::now() < deadline, "no load event for {session}");
    }
}

// https://w3c.github.io/webdriver-bidi/#event-browsingContext-load — a context's URL changes when its navigation commits, so a caller that needs the document reads the frame only after the load that carries that URL.
pub(crate) fn wait_for_page_url(
    client: &mut cdp::Client,
    session: &str,
    url: &str,
    timeout: Duration,
) {
    let deadline = Instant::now() + timeout;
    loop {
        let tree = client
            .call("Page.getFrameTree", &json!({}), Some(session))
            .expect("frame tree");
        if tree["frameTree"]["frame"]["url"] == json!(url) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "no document at {url} in {session}: {tree}"
        );
        wait_for_load(
            client,
            session,
            deadline.saturating_duration_since(Instant::now()),
        );
    }
}

pub(crate) fn evaluate(
    client: &mut cdp::Client,
    session: &str,
    expression: &str,
) -> serde_json::Value {
    client
        .call(
            "Runtime.evaluate",
            &json!({"expression": expression, "returnByValue": true, "awaitPromise": true}),
            Some(session),
        )
        .expect("evaluate")["result"]["value"]
        .clone()
}

pub(crate) struct Page {
    _server: TestServer,
    _fixture: Fixture,
    client: cdp::Client,
    session: String,
}

impl Page {
    pub(crate) fn open(prefix: &str, html: &'static [u8]) -> Self {
        Self::serve(prefix, vec![("/", ok("text/html", html))])
    }

    pub(crate) fn serve(prefix: &str, routes: Vec<(&'static str, Response)>) -> Self {
        let server = TestServer::start(routes, None);
        let (fixture, client, session) =
            open_page(prefix, &format!("http://{}/", server.address()));
        Self {
            _server: server,
            _fixture: fixture,
            client,
            session,
        }
    }

    pub(crate) fn screenshot(&mut self) -> Screenshot {
        let shot = self.call("Page.captureScreenshot", &json!({}));
        Screenshot::decode(shot["data"].as_str().expect("base64 png"))
    }

    pub(crate) fn evaluate(&mut self, expression: &str) -> Value {
        evaluate(&mut self.client, &self.session, expression)
    }

    pub(crate) fn call(&mut self, method: &str, params: &Value) -> Value {
        self.client
            .call(method, params, Some(&self.session))
            .expect("protocol command")
    }

    pub(crate) fn input(&mut self, method: &str, params: &Value) {
        self.call(method, params);
    }

    pub(crate) fn press(&mut self, id: &str, key: &str) -> Value {
        self.evaluate(&format!(
            "document.getElementById('{id}').focus(); globalThis.log = []; 0"
        ));
        for kind in ["keyDown", "keyUp"] {
            self.input("Input.dispatchKeyEvent", &json!({"type": kind, "key": key}));
        }
        self.evaluate("log.join(' ')")
    }

    pub(crate) fn move_to(&mut self, selector: &str) {
        self.mouse("mouseMoved", selector);
    }

    pub(crate) fn click(&mut self, selector: &str) {
        self.mouse("mousePressed", selector);
        self.mouse("mouseReleased", selector);
    }

    pub(crate) fn mouse(&mut self, kind: &str, selector: &str) {
        self.mouse_on(kind, &format!("document.querySelector('{selector}')"));
    }

    pub(crate) fn mouse_on(&mut self, kind: &str, element: &str) {
        let point = self.center(element);
        self.mouse_at(kind, &point, 1);
    }

    pub(crate) fn center(&mut self, element: &str) -> Value {
        self.evaluate(&format!(
            "(() => {{ const r = ({element}).getBoundingClientRect(); \
             return [r.x + r.width / 2, r.y + r.height / 2]; }})()"
        ))
    }

    pub(crate) fn mouse_at(&mut self, kind: &str, point: &Value, click_count: u32) {
        self.input(
            "Input.dispatchMouseEvent",
            &json!({"type": kind, "x": point[0], "y": point[1], "button": "left", "clickCount": click_count}),
        );
    }
}

pub(crate) fn start_daemon(prefix: &str, arguments: &[&str]) -> (Fixture, cdp::Client) {
    let mut fixture = Fixture::new(prefix);
    fixture.spawn_daemon_args(arguments, &[]);
    fixture.wait_json();
    let client = fixture.connect();
    (fixture, client)
}

pub(crate) fn navigate(client: &mut cdp::Client, session: &str, url: &str, timeout: Duration) {
    client
        .call("Page.navigate", &json!({"url": url}), Some(session))
        .expect("Page.navigate");
    wait_for_load(client, session, timeout);
}

pub(crate) fn open_browser_context(client: &mut cdp::Client) -> (String, String) {
    let context = client
        .call("Target.createBrowserContext", &json!({}), None)
        .expect("Target.createBrowserContext")["browserContextId"]
        .as_str()
        .expect("browser context id")
        .to_owned();
    let target = client
        .call(
            "Target.createTarget",
            &json!({"url": "about:blank", "browserContextId": context}),
            None,
        )
        .expect("Target.createTarget")["targetId"]
        .as_str()
        .expect("target id")
        .to_owned();
    let session = attach(client, &target);
    (context, session)
}

pub(crate) fn open_page(prefix: &str, url: &str) -> (Fixture, cdp::Client, String) {
    let mut fixture = Fixture::new(prefix);
    fixture.spawn_daemon();
    fixture.wait_json();
    let mut client = fixture.connect();
    let session = load_page(&mut client, url, Duration::from_secs(10));
    (fixture, client, session)
}

pub struct Fixture {
    runtime: PathBuf,
    data: PathBuf,
    children: Vec<Child>,
}

impl Fixture {
    pub fn runtime(&self) -> &std::path::Path {
        &self.runtime
    }

    pub fn data(&self) -> &std::path::Path {
        &self.data
    }

    pub fn run_cli(&self, args: &[&str]) -> std::process::Output {
        let mut child = self.spawn_cli(args);
        let deadline = Instant::now() + CLI_TIMEOUT;
        loop {
            if child.try_wait().expect("cli wait").is_some() {
                return child.wait_with_output().expect("cli output");
            }
            if Instant::now() >= deadline {
                child.kill().expect("kill cli");
                let output = child.wait_with_output().expect("cli output");
                panic!(
                    "{args:?} did not exit within {}s; stderr: {}",
                    CLI_TIMEOUT.as_secs(),
                    String::from_utf8_lossy(&output.stderr)
                );
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    pub fn spawn_cli(&self, args: &[&str]) -> Child {
        Command::new(env!("CARGO_BIN_EXE_tinybrowser"))
            .args(args)
            .env("XDG_RUNTIME_DIR", &self.runtime)
            .env("XDG_DATA_HOME", &self.data)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn cli")
    }

    pub fn children(&mut self) -> &mut [Child] {
        &mut self.children
    }

    pub fn append_child(&mut self, child: Child) {
        self.children.push(child);
    }

    pub fn new(prefix: &str) -> Self {
        static NEXT_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let id = NEXT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("time")
            .as_nanos();
        let root = std::env::temp_dir().join(format!("{prefix}-{stamp}-{id}"));
        let runtime = root.join("run");
        let data = root.join("data");
        std::fs::create_dir_all(&runtime).expect("runtime");
        std::fs::create_dir_all(&data).expect("data");
        Self {
            runtime,
            data,
            children: Vec::new(),
        }
    }

    pub fn spawn_daemon(&mut self) -> u32 {
        self.spawn_daemon_with(&[])
    }

    pub fn spawn_daemon_with_env(&mut self, key: &str, value: &str) -> u32 {
        self.spawn_daemon_with(&[(key, value)])
    }

    pub fn spawn_daemon_with(&mut self, env: &[(&str, &str)]) -> u32 {
        self.spawn_daemon_args(&[], env)
    }

    pub fn spawn_daemon_args(&mut self, extra: &[&str], env: &[(&str, &str)]) -> u32 {
        let child = Command::new(env!("CARGO_BIN_EXE_tinybrowser"))
            .args(["daemon", "serve", "--profile=default"])
            .args(extra)
            .env("XDG_RUNTIME_DIR", &self.runtime)
            .env("XDG_DATA_HOME", &self.data)
            .envs(env.iter().copied())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn daemon");
        let id = child.id();
        self.children.push(child);
        id
    }

    pub fn wait_json(&self) -> serde_json::Value {
        let path = self.runtime.join("tinybrowser/default/daemon.json");
        test_support::wait_until("daemon.json to appear", Duration::from_secs(5), || {
            std::fs::read_to_string(&path)
                .ok()
                .and_then(|text| serde_json::from_str(&text).ok())
        })
    }

    pub fn endpoint(&self) -> std::net::SocketAddr {
        let info = self.wait_json();
        let port = u16::try_from(info["port"].as_u64().expect("port")).expect("port");
        format!("127.0.0.1:{port}").parse().expect("addr")
    }

    pub fn connect(&self) -> cdp::Client {
        cdp::Client::connect(self.endpoint()).expect("cdp connect")
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        for child in &mut self.children {
            let _ = child.kill();
            let _ = child.wait();
        }
        if let Ok(text) =
            std::fs::read_to_string(self.runtime.join("tinybrowser/default/daemon.json"))
            && let Ok(value) = serde_json::from_str::<serde_json::Value>(&text)
            && let Some(pid) = value["pid"].as_u64()
        {
            let _ = Command::new("kill")
                .arg(pid.to_string())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
        if let Some(root) = self.runtime.parent() {
            let _ = std::fs::remove_dir_all(root);
        }
    }
}

// https://pkware.cachefly.net/webdocs/casestudies/APPNOTE.TXT — a stored archive is the smallest thing the package reader accepts
pub(crate) fn extension_archive(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut local = Vec::new();
    let mut central = Vec::new();
    for (name, data) in entries {
        let offset = u32::try_from(local.len()).expect("offset");
        let crc = crc32(data);
        let size = u32::try_from(data.len()).expect("size");
        let name_len = u16::try_from(name.len()).expect("name");
        local.extend_from_slice(&0x0403_4b50_u32.to_le_bytes());
        local.extend_from_slice(&20_u16.to_le_bytes());
        local.extend_from_slice(&0_u16.to_le_bytes());
        local.extend_from_slice(&0_u16.to_le_bytes());
        local.extend_from_slice(&0_u16.to_le_bytes());
        local.extend_from_slice(&0_u16.to_le_bytes());
        local.extend_from_slice(&crc.to_le_bytes());
        local.extend_from_slice(&size.to_le_bytes());
        local.extend_from_slice(&size.to_le_bytes());
        local.extend_from_slice(&name_len.to_le_bytes());
        local.extend_from_slice(&0_u16.to_le_bytes());
        local.extend_from_slice(name.as_bytes());
        local.extend_from_slice(data);

        central.extend_from_slice(&0x0201_4b50_u32.to_le_bytes());
        central.extend_from_slice(&20_u16.to_le_bytes());
        central.extend_from_slice(&20_u16.to_le_bytes());
        central.extend_from_slice(&0_u16.to_le_bytes());
        central.extend_from_slice(&0_u16.to_le_bytes());
        central.extend_from_slice(&0_u16.to_le_bytes());
        central.extend_from_slice(&0_u16.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&name_len.to_le_bytes());
        central.extend_from_slice(&0_u16.to_le_bytes());
        central.extend_from_slice(&0_u16.to_le_bytes());
        central.extend_from_slice(&0_u16.to_le_bytes());
        central.extend_from_slice(&0_u16.to_le_bytes());
        central.extend_from_slice(&0_u32.to_le_bytes());
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name.as_bytes());
    }
    let central_offset = u32::try_from(local.len()).expect("central offset");
    let central_size = u32::try_from(central.len()).expect("central size");
    let count = u16::try_from(entries.len()).expect("count");
    let mut out = local;
    out.extend_from_slice(&central);
    out.extend_from_slice(&0x0605_4b50_u32.to_le_bytes());
    out.extend_from_slice(&0_u16.to_le_bytes());
    out.extend_from_slice(&0_u16.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&central_size.to_le_bytes());
    out.extend_from_slice(&central_offset.to_le_bytes());
    out.extend_from_slice(&0_u16.to_le_bytes());
    out
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0_u32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}
