use rt::SyncMutex;
use std::collections::HashMap;
use std::future::Future;
use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use renderer::{DialCancellation, DialCompletion, DialFailure, DialRequest, Stop};
use tokio::sync::{Notify, watch};

use crate::carrier::{FRAME_CAPACITY, RendererCarrier, RendererLink};
use crate::exchange::{self, Frame, Queue, RequestId};
use crate::prompt::PromptHandler;
use crate::renderer_session::{HostClient, Session, SyncServiceHost};
use crate::wire::{
    BrowserCall, FromRenderer, NetworkCall, RendererAssignmentId, RendererNotice, ServiceCall,
    ServicePayload, ToRenderer,
    service::{network, websocket},
};

// https://html.spec.whatwg.org/multipage/webappapis.html#integration-with-the-javascript-agent-cluster-construct — UA-defined: each embedded renderer is one OS thread with its own event loop and stack, so the cap bounds the stack and event-loop state the embedded carrier reserves.
const EMBEDDED_RENDERER_LIMIT: usize = 8;

// https://html.spec.whatwg.org/multipage/workers.html#worker-processing-model
// https://html.spec.whatwg.org/multipage/webappapis.html#event-loop-processing-model
#[cfg(target_family = "wasm")]
const RENDERER_WORKER_HOSTING: renderer::WorkerHosting = renderer::WorkerHosting::Cooperative;
#[cfg(not(target_family = "wasm"))]
const RENDERER_WORKER_HOSTING: renderer::WorkerHosting = renderer::WorkerHosting::Threads;

// https://html.spec.whatwg.org/multipage/browsers.html#top-level-browsing-context — a page runs the same Rust DOM and layout code on an embedded renderer thread as in the renderer process, whose main thread gets the platform default stack, so this thread reserves the same amount: deep document walks and serializations recurse past a smaller one.
#[cfg(not(target_family = "wasm"))]
const EMBEDDED_RENDERER_STACK_BYTES: usize = 8 * 1024 * 1024;

pub struct EmbeddedCarrier {
    prompt_handler: Option<Arc<PromptHandler>>,
    turn_budget: std::time::Duration,
    expose_gc: bool,
}

impl Default for EmbeddedCarrier {
    fn default() -> Self {
        Self::new()
    }
}

impl EmbeddedCarrier {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            prompt_handler: None,
            turn_budget: renderer::TURN_SCRIPT_BUDGET,
            expose_gc: false,
        }
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#event-loop-processing-model — a host that drives the clock must regain control between page turns.
    #[must_use]
    pub const fn with_turn_budget(mut self, turn_budget: std::time::Duration) -> Self {
        self.turn_budget = turn_budget;
        self
    }

    // https://testutils.spec.whatwg.org/#the-testutils-namespace — test harnesses opt in to exposing `globalThis.gc` so WPT GC crash tests invoke QuickJS GC directly.
    #[must_use]
    pub const fn with_expose_gc(mut self, expose_gc: bool) -> Self {
        self.expose_gc = expose_gc;
        self
    }

    // https://html.spec.whatwg.org/multipage/timers-and-user-prompts.html#simple-dialogs
    #[must_use]
    pub fn with_prompt_handler(mut self, handler: Arc<PromptHandler>) -> Self {
        self.prompt_handler = Some(handler);
        self
    }
}

impl RendererCarrier for EmbeddedCarrier {
    fn renderer_limit(&self) -> usize {
        EMBEDDED_RENDERER_LIMIT
    }

    fn prompt_handler(&self) -> Option<Arc<PromptHandler>> {
        self.prompt_handler.clone()
    }

    fn spawn(
        &self,
        kill: watch::Receiver<bool>,
    ) -> Pin<Box<dyn Future<Output = io::Result<RendererLink>> + Send + '_>> {
        let turn_budget = self.turn_budget;
        let expose_gc = self.expose_gc;
        Box::pin(async move {
            let (to_renderer, to_renderer_rx) = exchange::pair(FRAME_CAPACITY, FRAME_CAPACITY);
            let (from_renderer_tx, from_renderer) = exchange::pair(FRAME_CAPACITY, FRAME_CAPACITY);
            let (broken, broken_rx) = watch::channel(false);
            let (services, services_rx) = tokio::sync::oneshot::channel();
            let stop = Arc::new(Stop::new());
            // https://fetch.spec.whatwg.org/#concept-stream — a renderer reads a body synchronously, so native gives it its own thread while the browser keeps streaming.
            #[cfg(target_family = "wasm")]
            let task = rt::spawn_local(
                Drive {
                    inbox: to_renderer_rx,
                    from_renderer: from_renderer_tx,
                    services: services_rx,
                    stop,
                    wake: Arc::new(Notify::new()),
                    kill,
                    broken,
                    turn_budget,
                    expose_gc,
                }
                .run(),
            );
            #[cfg(not(target_family = "wasm"))]
            let task = {
                let (exited, exit) = tokio::sync::oneshot::channel();
                std::thread::Builder::new()
                    .name("tinybrowser-renderer".to_owned())
                    .stack_size(EMBEDDED_RENDERER_STACK_BYTES)
                    .spawn(move || {
                        let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
                            .enable_all()
                            .build()
                        else {
                            let _ = broken.send(true);
                            let _ = exited.send(());
                            return;
                        };
                        let local = tokio::task::LocalSet::new();
                        runtime.block_on(
                            local.run_until(
                                Drive {
                                    inbox: to_renderer_rx,
                                    from_renderer: from_renderer_tx,
                                    services: services_rx,
                                    stop,
                                    wake: Arc::new(Notify::new()),
                                    kill,
                                    broken,
                                    turn_budget,
                                    expose_gc,
                                }
                                .run(),
                            ),
                        );
                        let _ = exited.send(());
                    })
                    .map_err(io::Error::other)?;
                rt::spawn(async move {
                    let _ = exit.await;
                })
            };
            Ok(RendererLink {
                to_renderer,
                from_renderer,
                broken: broken_rx,
                tasks: vec![task],
                services: Some(services),
            })
        })
    }
}

struct EmbeddedClient {
    inner: Arc<ClientInner>,
    expose_gc: bool,
}

type Pending = Box<dyn FnOnce(Result<ServicePayload, exchange::Error>) + Send + 'static>;

struct ClientInner {
    from_renderer: exchange::Sender<FromRenderer>,
    services: Arc<dyn SyncServiceHost>,
    pending: SyncMutex<HashMap<RequestId, Pending>>,
    next: AtomicU64,
    #[cfg(not(target_family = "wasm"))]
    session_thread: std::thread::ThreadId,
}

impl ClientInner {
    fn deliver(&self, id: RequestId, body: ServicePayload) {
        if let Some(callback) = self.pending.lock().remove(&id) {
            callback(Ok(body));
        }
    }

    fn close(&self) {
        let waiting: Vec<Pending> = self
            .pending
            .lock()
            .drain()
            .map(|(_, callback)| callback)
            .collect();
        for callback in waiting {
            callback(Err(exchange::Error::Closed));
        }
    }

    fn send_with(
        &self,
        assignment: RendererAssignmentId,
        call: ServiceCall,
        callback: Pending,
    ) -> Option<RequestId> {
        let id = RequestId::new(self.next.fetch_add(1, Ordering::Relaxed));
        self.pending.lock().insert(id, callback);
        if self
            .from_renderer
            .try_send(
                Frame::Call {
                    id,
                    body: BrowserCall { assignment, call },
                },
                Queue::Data,
            )
            .is_err()
        {
            if let Some(callback) = self.pending.lock().remove(&id) {
                callback(Err(exchange::Error::Closed));
            }
            return None;
        }
        Some(id)
    }
}

impl HostClient for EmbeddedClient {
    fn call(&self, assignment: RendererAssignmentId, call: ServiceCall) -> Option<ServicePayload> {
        // https://websockets.spec.whatwg.org/#concept-websocket-establish — the dial spawns on the runtime that owns the network stack, so a worker's synchronous host call must take the renderer's asynchronous service path instead of running the dial on the worker thread.
        if matches!(call, ServiceCall::WebSocket(_)) {
            return self
                .inner
                .send_with(assignment, call, Box::new(|_| {}))
                .map(|_| ServicePayload::reply::<websocket::Open>(&()));
        }
        self.inner.services.call(assignment, call)
    }

    fn clock(&self) -> rt::Clock {
        self.inner.services.clock()
    }

    fn expose_gc(&self) -> bool {
        self.expose_gc
    }

    fn start_dial(
        &self,
        assignment: RendererAssignmentId,
        request: DialRequest,
        completion: DialCompletion,
    ) -> DialCancellation {
        let id = self.inner.send_with(
            assignment,
            ServiceCall::Network(NetworkCall::Dial(network::Dial(Box::new(request)))),
            Box::new(
                move |reply| match reply.map(|payload| payload.decode::<network::Dial>()) {
                    Ok(Ok(Ok(outcome))) => completion(outcome),
                    Ok(Ok(Err(_))) => completion(Err(DialFailure::Cancelled)),
                    Ok(Err(_)) | Err(_) => completion(Err(DialFailure::Connect)),
                },
            ),
        );
        let inner = Arc::clone(&self.inner);
        Box::new(move || {
            if let Some(id) = id {
                let _sent = inner.send_with(
                    assignment,
                    ServiceCall::Network(NetworkCall::CancelDial(network::CancelDial { id })),
                    Box::new(|_| {}),
                );
            }
        })
    }

    // https://fetch.spec.whatwg.org/#synchronous-flag — the session thread routes dial replies to their completions, so a network blocking dial issued on it can never be settled and fails now instead of waiting out the deadline; a worker thread blocks on its own completion while the session thread keeps routing.
    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/extension_protocols.cc — an extension package is already in memory, so a module worker's blocking import is served from it without a network round trip.
    #[cfg(target_family = "wasm")]
    fn dial_blocking(
        &self,
        assignment: RendererAssignmentId,
        request: DialRequest,
        _timeout: std::time::Duration,
    ) -> Result<renderer::DialOutcome, DialFailure> {
        if request.url.scheme() != crate::extension::EXTENSION_SCHEME {
            return Err(DialFailure::Connect);
        }
        match self.inner.services.call(
            assignment,
            ServiceCall::Network(NetworkCall::Dial(network::Dial(Box::new(request)))),
        ) {
            Some(payload) => match payload.decode::<network::Dial>() {
                Ok(Ok(outcome)) => outcome,
                Ok(Err(_)) => Err(DialFailure::Cancelled),
                Err(_) => Err(DialFailure::Connect),
            },
            None => Err(DialFailure::Connect),
        }
    }

    // https://fetch.spec.whatwg.org/#synchronous-flag — the session thread routes dial replies to their completions, so a network blocking dial issued on it can never be settled and fails now instead of waiting out the deadline; a worker thread blocks on its own completion while the session thread keeps routing.
    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/extension_protocols.cc — an extension package is already in memory, so a module worker's blocking import is served from it without a network round trip.
    #[cfg(not(target_family = "wasm"))]
    fn dial_blocking(
        &self,
        assignment: RendererAssignmentId,
        request: DialRequest,
        timeout: std::time::Duration,
    ) -> Result<renderer::DialOutcome, DialFailure> {
        if std::thread::current().id() == self.inner.session_thread {
            if request.url.scheme() != crate::extension::EXTENSION_SCHEME {
                return Err(DialFailure::Connect);
            }
            return match self.inner.services.call(
                assignment,
                ServiceCall::Network(NetworkCall::Dial(network::Dial(Box::new(request)))),
            ) {
                Some(payload) => match payload.decode::<network::Dial>() {
                    Ok(Ok(outcome)) => outcome,
                    Ok(Err(_)) => Err(DialFailure::Cancelled),
                    Err(_) => Err(DialFailure::Connect),
                },
                None => Err(DialFailure::Connect),
            };
        }
        let (send, receive) = std::sync::mpsc::sync_channel(1);
        let cancel = self.start_dial(
            assignment,
            request,
            Box::new(move |outcome| {
                let _ = send.send(outcome);
            }),
        );
        if let Ok(outcome) = receive.recv_timeout(timeout) {
            outcome
        } else {
            cancel();
            Err(DialFailure::Timeout)
        }
    }
}

struct Drive {
    inbox: exchange::Receiver<ToRenderer>,
    from_renderer: exchange::Sender<FromRenderer>,
    services: tokio::sync::oneshot::Receiver<Arc<dyn SyncServiceHost>>,
    stop: Arc<Stop>,
    wake: Arc<Notify>,
    kill: watch::Receiver<bool>,
    broken: watch::Sender<bool>,
    turn_budget: std::time::Duration,
    expose_gc: bool,
}

impl Drive {
    async fn run(self) {
        let Self {
            inbox,
            from_renderer,
            services,
            stop,
            wake,
            mut kill,
            broken,
            turn_budget,
            expose_gc,
        } = self;
        let mut inbox = inbox;
        let Ok(services) = services.await else {
            let _ = broken.send(true);
            return;
        };
        let client = Arc::new(EmbeddedClient {
            inner: Arc::new(ClientInner {
                from_renderer: from_renderer.clone(),
                services,
                pending: SyncMutex::new(HashMap::new()),
                next: AtomicU64::new(1),
                #[cfg(not(target_family = "wasm"))]
                session_thread: std::thread::current().id(),
            }),
            expose_gc,
        });
        let mut session = Session::new(
            Arc::clone(&stop),
            Arc::clone(&wake),
            Arc::clone(&client) as Arc<dyn HostClient>,
            RENDERER_WORKER_HOSTING,
        )
        .with_turn_budget(turn_budget);
        let mut out = |message| from_renderer.try_send(message, Queue::Data).is_ok();
        let _ready = from_renderer.try_send(Frame::Notify(RendererNotice::Ready), Queue::Data);
        // https://w3c.github.io/hr-time/#dfn-monotonic-clock
        let manual = client.clock().is_manual();
        loop {
            if stop.is_set() || *kill.borrow() {
                stop.request();
                break;
            }
            // https://html.spec.whatwg.org/multipage/webappapis.html#event-loop-processing-model — host commands and service replies are queued tasks; drain every ready one before running a page turn, so a page with continuous work cannot delay a command by a turn.
            let mut alive = true;
            while alive {
                match poll_frame(&mut inbox, &mut kill).await {
                    Polled::Frame(frame) => match *frame {
                        Some(frame) => {
                            alive = route(frame, &mut session, &client, &mut out);
                        }
                        None => alive = false,
                    },
                    Polled::Killed => alive = false,
                    Polled::Empty => break,
                }
            }
            if !alive {
                stop.request();
                break;
            }
            let pumped = session.pump(
                Instant::now(),
                &mut out,
                from_renderer.room(Queue::Data) > 1,
            );
            if pumped.failed {
                stop.request();
                break;
            }
            if pumped.ran {
                // https://html.spec.whatwg.org/multipage/webappapis.html#event-loop-processing-model — a busy page must yield between slices so timers, host commands and the clock driver run.
                tokio::task::yield_now().await;
                continue;
            }
            let deadline = pumped.next_deadline;
            let alive = tokio::select! {
                biased;
                () = wait_signal(&mut kill) => false,
                received = inbox.recv() => match received {
                    Some(frame) => route(frame, &mut session, &client, &mut out),
                    None => false,
                },
                () = wake.notified() => true,
                () = wait_for_deadline(deadline, manual) => true,
            };
            if !alive {
                stop.request();
                break;
            }
        }
        session.shutdown();
        client.inner.close();
        let _ = broken.send(true);
    }
}

fn route(
    frame: ToRenderer,
    session: &mut Session,
    client: &EmbeddedClient,
    out: &mut impl FnMut(FromRenderer) -> bool,
) -> bool {
    match frame {
        Frame::Reply { id, body } => {
            client.inner.deliver(id, body);
            true
        }
        other => session.handle(Some(other), out),
    }
}

enum Polled {
    Frame(Box<Option<ToRenderer>>),
    Empty,
    Killed,
}

async fn poll_frame(
    inbox: &mut exchange::Receiver<ToRenderer>,
    kill: &mut watch::Receiver<bool>,
) -> Polled {
    tokio::select! {
        biased;
        () = wait_signal(kill) => Polled::Killed,
        received = inbox.recv() => Polled::Frame(Box::new(received)),
        () = std::future::ready(()) => Polled::Empty,
    }
}

async fn wait_signal(signal: &mut watch::Receiver<bool>) {
    loop {
        if *signal.borrow_and_update() {
            return;
        }
        if signal.changed().await.is_err() {
            return;
        }
    }
}

async fn wait_for_deadline(deadline: Option<Instant>, manual: bool) {
    if manual {
        // https://w3c.github.io/hr-time/#dfn-monotonic-clock — only the manual clock's driver moves virtual time, so sleeping on it would wait out the wall clock.
        std::future::pending::<()>().await;
        return;
    }
    match deadline {
        Some(deadline) => rt::sleep_until(deadline).await,
        None => std::future::pending().await,
    }
}

#[cfg(test)]
mod tests {
    use std::future::Future;
    use std::pin::Pin;
    use std::sync::Arc;
    use std::time::Duration;

    use renderer::{ExecutionTarget, FrameId, RemoteValue, ScriptSource, TabError};
    use tokio::sync::watch;
    use tokio::task::LocalSet;

    use super::{EMBEDDED_RENDERER_LIMIT, EmbeddedCarrier};
    use crate::actor::{ExecuteScriptOptions, GotoOutcome, RunUntilJsTrueOptions, TabEvent};
    use crate::browser::{Browser, BrowserOptions};
    use crate::carrier::{RendererCarrier, RendererLink};
    use crate::config::{BrowserConfig, ServiceWorkerIdleTimeout};
    use crate::context::UserContextId;
    use crate::exchange::{Frame, Queue, RequestId};
    use crate::link::RendererCallPolicy;
    use crate::network::TransportConfig;
    use crate::profile::{Profile, ProfilePersistence};
    use crate::prompt::{PromptHandler, PromptRequest};
    use crate::renderer_session::SyncServiceHost;
    use crate::wire::{
        Command, RendererAssignmentId, RendererCall, ServiceCall, ServicePayload, ToRenderer,
    };

    const FALLBACK_FONT: &[u8] = include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../renderer/assets/fallback-sans.woff2"
    ));

    fn transport() -> TransportConfig {
        TransportConfig::Custom(Arc::new(|| {
            Arc::new(TestTransport) as Arc<dyn net::Transport>
        }))
    }

    fn open(carrier: Arc<dyn RendererCarrier>) -> Browser {
        Browser::new(BrowserOptions {
            config: BrowserConfig {
                profile: Profile::default(),
                network: net::AgentOptions::default(),
                renderer_call_policy: RendererCallPolicy::default(),
                ..BrowserConfig::default()
            },
            persistence: ProfilePersistence::Memory,
            transport: transport(),
            carrier,
            permission_request: None,
            extension_test: false,
        })
        .expect("browser opens")
    }

    fn run_embedded<'a, F>(
        timeout: Duration,
        future: F,
        message: &'a str,
    ) -> Pin<Box<dyn Future<Output = ()> + 'a>>
    where
        F: Future<Output = ()> + 'a,
    {
        Box::pin(async move {
            let local = LocalSet::new();
            let _entered = local.enter();
            let completed = rt::timeout(timeout, local.run_until(future)).await;
            assert!(completed.is_ok(), "{message}");
        })
    }

    async fn open_page(browser: &Browser, url: &str) -> crate::actor::TabHandle {
        let tab = browser
            .handle()
            .create_tab(&UserContextId::default_context())
            .await
            .expect("tab");
        tab.goto(url).await.expect("page");
        tab
    }

    struct TestTransport;

    impl net::Transport for TestTransport {
        fn exchange(
            &self,
            request: net::WireRequest,
            _budget: net::HopBudget,
        ) -> Pin<Box<dyn Future<Output = Result<net::WireResponse, net::NetError>> + Send + '_>>
        {
            Box::pin(async move {
                let body = match request.url.path() {
                    "/a" => "<!doctype html><title>a</title>",
                    "/b" => "<!doctype html><title>b</title>",
                    "/popup" => "<!doctype html><iframe src=\"/frame\"></iframe>",
                    "/frame" => {
                        "<!doctype html><script>parent.__iframe_opener_null = window.opener === null;</script>"
                    }
                    _ => "<!doctype html><title>test</title>",
                };
                let mut headers = net::HeaderMap::new();
                headers
                    .append("content-type", "text/html; charset=utf-8")
                    .expect("a valid content type");
                Ok(net::WireResponse {
                    status: 200,
                    headers,
                    body: net::buffered_body(bytes::Bytes::from_static(body.as_bytes())),
                    http2: false,
                    address_space: net::AddressSpace::Public,
                })
            })
        }

        fn websocket(
            &self,
            _request: net::WireWebSocketRequest,
            _budget: net::HopBudget,
        ) -> Pin<Box<dyn Future<Output = Result<net::WireWebSocket, net::NetError>> + Send + '_>>
        {
            Box::pin(async {
                Err(net::NetError::Transport(net::TransportError::Connect(
                    "the test transport has no sockets".into(),
                )))
            })
        }
    }

    fn page(source: &str) -> ExecuteScriptOptions<'_> {
        ExecuteScriptOptions {
            target: ExecutionTarget::MAIN,
            source: ScriptSource::Page(source),
            timeout: None,
        }
    }

    fn string(value: RemoteValue) -> String {
        match value {
            RemoteValue::String(text) => text,
            other => panic!("expected a string, got {other:?}"),
        }
    }

    struct NullServices;

    impl SyncServiceHost for NullServices {
        fn call(
            &self,
            _assignment: RendererAssignmentId,
            _call: ServiceCall,
        ) -> Option<ServicePayload> {
            None
        }

        fn clock(&self) -> rt::Clock {
            rt::Clock::default()
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn embedded_carrier_answers_synchronous_host_calls_on_one_thread() {
        run_embedded(
            Duration::from_secs(30),
            async {
                    let browser = open(Arc::new(EmbeddedCarrier::new()));
                    let first = open_page(&browser, "https://example.test/a").await;
                    let second = open_page(&browser, "https://example.test/b").await;

                    second
                        .execute_script(page(
                            "window.received = null; new BroadcastChannel('sync').onmessage = (event) => { window.received = event.data; };",
                        ))
                        .await
                        .expect("listener installs");
                    first
                        .execute_script(page(
                            "localStorage.setItem('key', 'value'); document.cookie = 'session=abc; path=/'; new BroadcastChannel('sync').postMessage('hello');",
                        ))
                        .await
                        .expect("synchronous writes complete");

                    let stored = first
                        .execute_script(page("localStorage.getItem('key')"))
                        .await
                        .expect("localStorage read");
                    assert_eq!(string(stored), "value");
                    let cookie = first
                        .execute_script(page("document.cookie"))
                        .await
                        .expect("cookie read");
                    assert!(
                        string(cookie).contains("session=abc"),
                        "the engine reads its own cookie back"
                    );

                    let received = second
                        .run_until_js_true(RunUntilJsTrueOptions {
                            target: ExecutionTarget::MAIN,
                            source: ScriptSource::Page("window.received === 'hello'"),
                            timeout: Some(Duration::from_secs(10)),
                        })
                        .await
                        .expect("broadcast arrives");
                    assert!(
                        received,
                        "the second tab receives the BroadcastChannel message"
                    );
                    let value = second
                        .execute_script(page("window.received"))
                        .await
                        .expect("broadcast read");
                    assert_eq!(string(value), "hello");

                    let sync = first
                        .execute_script(page(
                            "(() => { const xhr = new XMLHttpRequest(); xhr.open('GET', 'https://example.test/missing', false); try { xhr.send(); return 'ok'; } catch (error) { return error.name; } })()",
                        ))
                        .await
                        .expect("sync XHR returns");
                    assert_eq!(
                        string(sync),
                        "NetworkError",
                        "a synchronous XHR fails instead of blocking the shared thread"
                    );

                    browser.close().await.expect("browser closes");
                },
            "the embedded carrier deadlocked a synchronous service call",
        )
        .await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_worker_websocket_open_runs_on_the_browser_runtime() {
        run_embedded(
            Duration::from_secs(30),
            async {
                let browser = open(Arc::new(EmbeddedCarrier::new()));
                let tab = open_page(&browser, "https://example.test/a").await;

                tab.execute_script(page(
                    r"
                    window.workerMessage = null;
                    const source = `
                        const socket = new WebSocket('wss://example.test/socket');
                        socket.onerror = () => postMessage('error');
                        socket.onclose = () => postMessage('close');
                        socket.onopen = () => postMessage('open');
                    `;
                    const worker = new Worker('data:text/javascript,' + encodeURIComponent(source));
                    worker.onmessage = (event) => { window.workerMessage = event.data; };
                    ",
                ))
                .await
                .expect("the worker starts");

                let answered = tab
                    .run_until_js_true(RunUntilJsTrueOptions {
                        target: ExecutionTarget::MAIN,
                        source: ScriptSource::Page("window.workerMessage !== null"),
                        timeout: Some(Duration::from_secs(10)),
                    })
                    .await
                    .expect("the worker's socket reports an outcome");
                assert!(answered, "the worker's socket never reported an outcome");
                let message = string(
                    tab.execute_script(page("window.workerMessage"))
                        .await
                        .expect("the worker's message"),
                );
                assert!(
                    message == "error" || message == "close",
                    "a failed dial reports an error or close event, got {message}"
                );

                browser.close().await.expect("browser closes");
            },
            "a worker's WebSocket open panicked or never reached the browser runtime",
        )
        .await;
    }

    // https://html.spec.whatwg.org/multipage/workers.html#worker-processing-model
    struct WorkerScriptTransport;

    impl net::Transport for WorkerScriptTransport {
        fn exchange(
            &self,
            request: net::WireRequest,
            _budget: net::HopBudget,
        ) -> Pin<Box<dyn Future<Output = Result<net::WireResponse, net::NetError>> + Send + '_>>
        {
            Box::pin(async move {
                let (body, content_type) = match request.url.path() {
                    "/mod.js" => (
                        "postMessage('module-ok');",
                        "text/javascript; charset=utf-8",
                    ),
                    "/classic.js" => (
                        "importScripts('https://example.test/imported.js'); postMessage(globalThis.imported);",
                        "text/javascript; charset=utf-8",
                    ),
                    "/imported.js" => (
                        "globalThis.imported = 'classic-ok';",
                        "text/javascript; charset=utf-8",
                    ),
                    "/shared.js" => (
                        "onconnect = (event) => { const port = event.ports[0]; port.onmessage = () => port.postMessage('shared-ok'); };",
                        "text/javascript; charset=utf-8",
                    ),
                    _ => (
                        "<!doctype html><title>page</title>",
                        "text/html; charset=utf-8",
                    ),
                };
                let mut headers = net::HeaderMap::new();
                headers
                    .append("content-type", content_type)
                    .expect("a valid content type");
                Ok(net::WireResponse {
                    status: 200,
                    headers,
                    body: net::buffered_body(bytes::Bytes::from_static(body.as_bytes())),
                    http2: false,
                    address_space: net::AddressSpace::Public,
                })
            })
        }

        fn websocket(
            &self,
            _request: net::WireWebSocketRequest,
            _budget: net::HopBudget,
        ) -> Pin<Box<dyn Future<Output = Result<net::WireWebSocket, net::NetError>> + Send + '_>>
        {
            Box::pin(async {
                Err(net::NetError::Transport(net::TransportError::Connect(
                    "the test transport has no sockets".into(),
                )))
            })
        }
    }

    fn open_worker_scripts() -> Browser {
        Browser::new(BrowserOptions {
            config: BrowserConfig {
                profile: Profile::default(),
                network: net::AgentOptions::default(),
                renderer_call_policy: RendererCallPolicy::default(),
                ..BrowserConfig::default()
            },
            persistence: ProfilePersistence::Memory,
            transport: TransportConfig::Custom(Arc::new(|| {
                Arc::new(WorkerScriptTransport) as Arc<dyn net::Transport>
            })),
            carrier: Arc::new(EmbeddedCarrier::new()),
            permission_request: None,
            extension_test: false,
        })
        .expect("browser opens")
    }

    // https://html.spec.whatwg.org/multipage/workers.html#worker-processing-model — a worker thread's blocking module and importScripts loads settle through the session thread's reply routing, so each worker reports its message instead of failing its script load.
    #[tokio::test(flavor = "current_thread")]
    async fn embedded_workers_load_network_scripts_on_worker_threads() {
        run_embedded(
            Duration::from_secs(30),
            async {
                let browser = open_worker_scripts();
                let tab = open_page(&browser, "https://example.test/page").await;
                tab.execute_script(page(
                    r"
                    window.moduleResult = null;
                    window.classicResult = null;
                    window.sharedResult = null;
                    const moduleWorker = new Worker('https://example.test/mod.js', { type: 'module' });
                    moduleWorker.onmessage = (event) => { window.moduleResult = event.data; };
                    moduleWorker.onerror = (event) => { window.moduleResult = 'error:' + event.message; };
                    const classicWorker = new Worker('https://example.test/classic.js');
                    classicWorker.onmessage = (event) => { window.classicResult = event.data; };
                    classicWorker.onerror = (event) => { window.classicResult = 'error:' + event.message; };
                    const sharedWorker = new SharedWorker('https://example.test/shared.js', { type: 'module' });
                    sharedWorker.port.onmessage = (event) => { window.sharedResult = event.data; };
                    sharedWorker.onerror = (event) => { window.sharedResult = 'error:' + event.message; };
                    sharedWorker.port.start();
                    sharedWorker.port.postMessage('ping');
                    ",
                ))
                .await
                .expect("the workers start");

                let answered = tab
                    .run_until_js_true(RunUntilJsTrueOptions {
                        target: ExecutionTarget::MAIN,
                        source: ScriptSource::Page(
                            "window.moduleResult !== null && window.classicResult !== null && window.sharedResult !== null",
                        ),
                        timeout: Some(Duration::from_secs(10)),
                    })
                    .await
                    .expect("the workers report");
                assert!(answered, "a worker never reported its message");
                assert_eq!(
                    string(
                        tab.execute_script(page("window.moduleResult"))
                            .await
                            .expect("the module result")
                    ),
                    "module-ok"
                );
                assert_eq!(
                    string(
                        tab.execute_script(page("window.classicResult"))
                            .await
                            .expect("the classic result")
                    ),
                    "classic-ok"
                );
                assert_eq!(
                    string(
                        tab.execute_script(page("window.sharedResult"))
                            .await
                            .expect("the shared result")
                    ),
                    "shared-ok"
                );

                browser.close().await.expect("browser closes");
            },
            "an embedded worker script load hung or failed",
        )
        .await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn kill_breaks_the_embedded_session_and_fails_requests() {
        run_embedded(
            Duration::from_secs(10),
            async {
                let (kill, kill_rx) = watch::channel(false);
                let carrier = EmbeddedCarrier::new();
                let RendererLink {
                    to_renderer,
                    mut from_renderer,
                    mut broken,
                    tasks,
                    services,
                } = carrier.spawn(kill_rx).await.expect("spawn");
                let installed = services
                    .expect("embedded carriers install services")
                    .send(Arc::new(NullServices));
                assert!(installed.is_ok(), "the session accepts services");
                let _sent = kill.send(true);
                for task in tasks {
                    task.await.expect("the session stops on kill");
                }
                while from_renderer.recv().await.is_some() {}
                let request: ToRenderer = Frame::Call {
                    id: RequestId::new(1),
                    body: RendererCall::Command {
                        assignment: RendererAssignmentId::new(1),
                        command: Command::ContentSize(crate::wire::command::ContentSize {
                            frame: FrameId::MAIN,
                        }),
                    },
                };
                assert!(
                    to_renderer.try_send(request, Queue::Data).is_err(),
                    "a killed session cannot accept requests"
                );
                loop {
                    if *broken.borrow_and_update() {
                        break;
                    }
                    if broken.changed().await.is_err() {
                        break;
                    }
                }
                assert!(
                    *broken.borrow_and_update(),
                    "the killed session reports itself broken"
                );
            },
            "kill did not stop the embedded session",
        )
        .await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn evaluate_returns_the_javascript_string_coercion() {
        run_embedded(
            Duration::from_secs(60),
            async {
                let browser = open(Arc::new(EmbeddedCarrier::new()));
                let tab = open_page(&browser, "https://example.test/a").await;

                let cases = [
                    ("null", ""),
                    ("undefined", ""),
                    ("[1, 2]", "1,2"),
                    ("({ a: 1 })", "[object Object]"),
                    ("1e21", "1e+21"),
                ];
                for (source, expected) in cases {
                    assert_eq!(
                        tab.evaluate_text(FrameId::MAIN, source)
                            .await
                            .expect(source),
                        expected,
                        "{source} coerces with ToString"
                    );
                }
                assert_eq!(
                    tab.evaluate_text(FrameId::MAIN, "document.title")
                        .await
                        .expect("title"),
                    "a",
                    "evaluate-in reads the requested frame"
                );

                browser.close().await.expect("browser closes");
            },
            "evaluate did not answer through the embedded carrier",
        )
        .await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn embedded_render_document_generation_and_fonts() {
        run_embedded(
            Duration::from_secs(60),
            async {
                let browser = open(Arc::new(EmbeddedCarrier::new()));
                let handle = browser.handle();
                let tab = open_page(&browser, "https://example.test/a").await;
                let first = tab
                    .document_generation(FrameId::MAIN)
                    .await
                    .expect("first generation");
                tab.set_viewport(renderer::Viewport::new(
                    64,
                    48,
                    renderer::DeviceScaleFactor::DEFAULT,
                ))
                .await
                .expect("viewport");
                let frame = tab.render(FrameId::MAIN).await.expect("render");
                assert_eq!(frame.width, 64, "render uses the tab viewport width");
                assert_eq!(frame.height, 48, "render uses the tab viewport height");
                assert_eq!(
                    frame.pixels.len(),
                    64 * 48 * 4,
                    "one tightly packed RGBA pixel per device pixel"
                );
                assert!(
                    frame.pixels.iter().any(|pixel| *pixel != 0),
                    "the rendered frame has painted pixels"
                );

                tab.set_viewport(renderer::Viewport::new(
                    2100,
                    2000,
                    renderer::DeviceScaleFactor::DEFAULT,
                ))
                .await
                .expect("large viewport");
                let large = tab.render(FrameId::MAIN).await.expect("streamed render");
                assert_eq!(
                    large.pixels.len(),
                    2100 * 2000 * 4,
                    "a frame past the control-frame cap streams every pixel"
                );

                tab.goto("https://example.test/b")
                    .await
                    .expect("second page");
                let second = tab
                    .document_generation(FrameId::MAIN)
                    .await
                    .expect("second generation");
                assert!(
                    second > first,
                    "a new document advances the generation: {first} -> {second}"
                );

                handle
                    .register_font(FALLBACK_FONT.to_vec())
                    .await
                    .expect("the browser registers a fallback font");
                browser.close().await.expect("browser closes");
            },
            "the embedded carrier failed render, document generation, or font registration",
        )
        .await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn embedded_prompt_handler_answers_synchronously() {
        run_embedded(
            Duration::from_secs(30),
            async {
                let seen = Arc::new(rt::SyncMutex::new(Vec::new()));
                let handler: Arc<PromptHandler> = {
                    let seen = Arc::clone(&seen);
                    Arc::new(move |request: PromptRequest| {
                        let answer = match request.kind {
                            renderer::PromptKind::Prompt => renderer::PromptOutcome::Accepted {
                                text: Some("typed".to_owned()),
                            },
                            renderer::PromptKind::Confirm => {
                                renderer::PromptOutcome::Accepted { text: None }
                            }
                            renderer::PromptKind::Alert | renderer::PromptKind::BeforeUnload => {
                                renderer::PromptOutcome::Dismissed
                            }
                        };
                        seen.lock().push(request);
                        answer
                    })
                };
                let browser = open(Arc::new(
                    EmbeddedCarrier::new().with_prompt_handler(handler),
                ));
                let tab = open_page(&browser, "https://example.test/a").await;

                let answer = tab
                    .execute_script(page("window.prompt('name?')"))
                    .await
                    .expect("prompt returns");
                match answer {
                    RemoteValue::String(text) => assert_eq!(text, "typed"),
                    other => panic!("window.prompt returned {other:?}"),
                }
                let confirmed = tab
                    .execute_script(page("window.confirm('ok?')"))
                    .await
                    .expect("confirm returns");
                assert_eq!(
                    confirmed,
                    RemoteValue::Bool(true),
                    "confirm returns the handler's acceptance"
                );

                {
                    let seen = seen.lock();
                    assert_eq!(seen.len(), 2, "each dialog reached the handler once");
                    assert_eq!(seen[0].kind, renderer::PromptKind::Prompt);
                    assert_eq!(seen[0].message, "name?");
                    assert_eq!(seen[1].kind, renderer::PromptKind::Confirm);
                }
                browser.close().await.expect("browser closes");
            },
            "the synchronous prompt handler deadlocked or was ignored",
        )
        .await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn fragment_goto_is_reported_and_reload_remounts_a_hashed_document() {
        run_embedded(
            Duration::from_secs(60),
            async {
                let browser = open(Arc::new(EmbeddedCarrier::new()));
                let tab = browser
                    .handle()
                    .create_tab(&UserContextId::default_context())
                    .await
                    .expect("tab");
                assert_eq!(
                    tab.goto("https://example.test/a#first")
                        .await
                        .expect("first page"),
                    GotoOutcome::CrossDocument
                );
                assert!(
                    tab.run_until_load_timeout(Duration::from_secs(10))
                        .await
                        .expect("first load"),
                    "the first document loads"
                );
                let first = tab
                    .document_generation(FrameId::MAIN)
                    .await
                    .expect("first generation");

                tab.reload().await.expect("reload");
                assert!(
                    tab.run_until_load_timeout(Duration::from_secs(10))
                        .await
                        .expect("reload load"),
                    "reload on a hashed URL loads a new document"
                );
                let reloaded = tab
                    .document_generation(FrameId::MAIN)
                    .await
                    .expect("reload generation");
                assert!(reloaded > first, "reload remounts the document");
                assert_eq!(
                    tab.document_url(FrameId::MAIN).await.expect("reload url"),
                    "https://example.test/a#first",
                    "reload keeps the fragment"
                );

                let mut events = tab.subscribe().expect("events");
                assert_eq!(
                    tab.goto("https://example.test/a#second")
                        .await
                        .expect("fragment page"),
                    GotoOutcome::Fragment
                );
                rt::timeout(Duration::from_secs(10), async {
                    loop {
                        match events.recv().await {
                            Some(TabEvent::SameDocumentNavigation { frame, .. })
                                if frame == FrameId::MAIN =>
                            {
                                break;
                            }
                            Some(_) => {}
                            None => panic!("events closed before the fragment navigation"),
                        }
                    }
                })
                .await
                .expect("the fragment navigation is reported");
                assert_eq!(
                    tab.document_url(FrameId::MAIN).await.expect("fragment url"),
                    "https://example.test/a#second"
                );
                assert_eq!(
                    tab.document_generation(FrameId::MAIN)
                        .await
                        .expect("fragment generation"),
                    reloaded,
                    "a fragment navigation keeps the reloaded document"
                );
                browser.close().await.expect("browser closes");
            },
            "the fragment navigation or reload hung",
        )
        .await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn reload_after_a_fragment_navigation_keeps_a_live_document() {
        run_embedded(
            Duration::from_secs(60),
            async {
                let browser = open(Arc::new(EmbeddedCarrier::new()));
                let tab = open_page(&browser, "https://example.test/a").await;
                assert!(
                    tab.run_until_load_timeout(Duration::from_secs(10))
                        .await
                        .expect("first load")
                );
                tab.execute_script(page("window.marker = 'first'"))
                    .await
                    .expect("marker installs");

                let mut events = tab.subscribe().expect("events");
                assert_eq!(
                    tab.goto("https://example.test/a#a")
                        .await
                        .expect("fragment page"),
                    GotoOutcome::Fragment
                );
                rt::timeout(Duration::from_secs(10), async {
                    loop {
                        match events.recv().await {
                            Some(TabEvent::SameDocumentNavigation { frame, .. })
                                if frame == FrameId::MAIN =>
                            {
                                break;
                            }
                            Some(_) => {}
                            None => panic!("events closed before the fragment navigation"),
                        }
                    }
                })
                .await
                .expect("the fragment navigation is reported");

                tab.reload().await.expect("reload");
                assert!(
                    tab.run_until_load_timeout(Duration::from_secs(10))
                        .await
                        .expect("reload load"),
                    "reload after a fragment navigation loads a new document"
                );
                assert_eq!(
                    string(
                        tab.execute_script(page("location.hash + ':' + typeof window.marker"))
                            .await
                            .expect("document evaluates after reload"),
                    ),
                    "#a:undefined",
                    "the reload commits a fresh document at the fragment URL"
                );
                browser.close().await.expect("browser closes");
            },
            "the reload hung",
        )
        .await;
    }

    // https://w3c.github.io/ServiceWorker/#dom-serviceworker-postmessage — the worker answers the client that posted.
    struct ServiceWorkerTransport {
        script_fetches: Arc<std::sync::atomic::AtomicUsize>,
    }

    impl net::Transport for ServiceWorkerTransport {
        fn exchange(
            &self,
            request: net::WireRequest,
            _budget: net::HopBudget,
        ) -> Pin<Box<dyn Future<Output = Result<net::WireResponse, net::NetError>> + Send + '_>>
        {
            if request.url.path() == "/sw.js" {
                self.script_fetches
                    .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            }
            Box::pin(async move {
                let (body, content_type) = match request.url.path() {
                    "/sw.js" => (
                        "self.addEventListener('message', (event) => { event.source.postMessage('reply:' + event.data); });",
                        "text/javascript; charset=utf-8",
                    ),
                    _ => (
                        "<!doctype html><title>page</title>",
                        "text/html; charset=utf-8",
                    ),
                };
                let mut headers = net::HeaderMap::new();
                headers
                    .append("content-type", content_type)
                    .expect("a valid content type");
                Ok(net::WireResponse {
                    status: 200,
                    headers,
                    body: net::buffered_body(bytes::Bytes::from_static(body.as_bytes())),
                    http2: false,
                    address_space: net::AddressSpace::Public,
                })
            })
        }

        fn websocket(
            &self,
            _request: net::WireWebSocketRequest,
            _budget: net::HopBudget,
        ) -> Pin<Box<dyn Future<Output = Result<net::WireWebSocket, net::NetError>> + Send + '_>>
        {
            Box::pin(async {
                Err(net::NetError::Transport(net::TransportError::Connect(
                    "the test transport has no sockets".into(),
                )))
            })
        }
    }

    fn open_service_workers() -> (Browser, Arc<std::sync::atomic::AtomicUsize>) {
        open_service_workers_with(
            ServiceWorkerIdleTimeout::with_millis(100).expect("100 milliseconds is positive"),
        )
    }

    fn open_service_workers_with(
        idle_timeout: ServiceWorkerIdleTimeout,
    ) -> (Browser, Arc<std::sync::atomic::AtomicUsize>) {
        let script_fetches = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counter = Arc::clone(&script_fetches);
        let browser = Browser::new(BrowserOptions {
            config: BrowserConfig {
                profile: Profile::default(),
                network: net::AgentOptions::default(),
                renderer_call_policy: RendererCallPolicy::default(),
                service_worker_idle_timeout: idle_timeout,
                ..BrowserConfig::default()
            },
            persistence: ProfilePersistence::Memory,
            transport: TransportConfig::Custom(Arc::new(move || {
                Arc::new(ServiceWorkerTransport {
                    script_fetches: Arc::clone(&script_fetches),
                }) as Arc<dyn net::Transport>
            })),
            carrier: Arc::new(EmbeddedCarrier::new()),
            permission_request: None,
            extension_test: false,
        })
        .expect("browser opens");
        (browser, counter)
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_service_worker_answers_a_message_after_its_page_closes() {
        run_embedded(
            Duration::from_secs(60),
            async {
                let (browser, script_fetches) = open_service_workers();
                let handle = browser.handle();
                let first = open_page(&browser, "https://example.test/page").await;
                first
                    .execute_script(page(
                        "window.ready = false; navigator.serviceWorker.register('/sw.js').then(() => navigator.serviceWorker.ready).then(() => { window.ready = true; });",
                    ))
                    .await
                    .expect("registration starts");
                assert!(
                    first
                        .run_until_js_true(RunUntilJsTrueOptions {
                            target: ExecutionTarget::MAIN,
                            source: ScriptSource::Page("window.ready === true"),
                            timeout: Some(Duration::from_secs(30)),
                        })
                        .await
                        .expect("the worker activates"),
                    "the registration reaches an active worker"
                );
                first
                    .execute_script(page(
                        "window.reply = null; navigator.serviceWorker.addEventListener('message', (event) => { window.reply = event.data; }); navigator.serviceWorker.getRegistration().then((registration) => registration.active.postMessage('before'));",
                    ))
                    .await
                    .expect("first message posts");
                assert!(
                    first
                        .run_until_js_true(RunUntilJsTrueOptions {
                            target: ExecutionTarget::MAIN,
                            source: ScriptSource::Page("window.reply === 'reply:before'"),
                            timeout: Some(Duration::from_secs(10)),
                        })
                        .await
                        .expect("first worker answers"),
                    "an open page receives the worker reply"
                );
                handle.close_tab(first.id()).await.expect("first tab closes");
                rt::sleep(Duration::from_millis(500)).await;

                let second = open_page(&browser, "https://example.test/page").await;
                second
                    .execute_script(page(
                        "window.reply = null; navigator.serviceWorker.addEventListener('message', (event) => { window.reply = event.data; }); navigator.serviceWorker.getRegistration().then((registration) => registration.active.postMessage('ping'));",
                    ))
                    .await
                    .expect("the message posts");
                assert!(
                    second
                        .run_until_js_true(RunUntilJsTrueOptions {
                            target: ExecutionTarget::MAIN,
                            source: ScriptSource::Page("window.reply === 'reply:ping'"),
                            timeout: Some(Duration::from_secs(30)),
                        })
                        .await
                        .expect("the worker answers"),
                    "a worker registered by a closed page answers a new page"
                );
                assert_eq!(
                    script_fetches.load(std::sync::atomic::Ordering::SeqCst),
                    2,
                    "the idle worker restarted from its script for the new message"
                );
                browser.close().await.expect("browser closes");
            },
            "the service worker message hung",
        )
        .await;
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:content/browser/service_worker/service_worker_context_wrapper.cc — destroying a user context stops its service workers, so each worker's renderer assignment dies with the partition instead of spending the browser's renderer budget for the rest of the session. A worker kept alive by its idle timer would otherwise hold its renderer until that timer fires.
    #[tokio::test(flavor = "current_thread")]
    async fn removing_a_user_context_releases_the_renderers_of_its_service_workers() {
        run_embedded(
            Duration::from_secs(20),
            async {
                let (browser, _) = open_service_workers_with(
                    ServiceWorkerIdleTimeout::with_millis(60_000)
                        .expect("60 seconds is positive"),
                );
                let handle = browser.handle();
                for round in 0..=EMBEDDED_RENDERER_LIMIT {
                    let context = handle.create_user_context().await.expect("a user context");
                    let tab = handle
                        .create_tab(&context)
                        .await
                        .unwrap_or_else(|error| {
                            panic!("round {round} still has a renderer to open a tab: {error}")
                        });
                    tab.goto("https://example.test/page")
                        .await
                        .expect("the page loads");
                    tab.execute_script(page(
                        "window.ready = false; navigator.serviceWorker.register('/sw.js').then(() => navigator.serviceWorker.ready).then(() => { window.ready = true; });",
                    ))
                    .await
                    .expect("registration starts");
                    assert!(
                        tab.run_until_js_true(RunUntilJsTrueOptions {
                            target: ExecutionTarget::MAIN,
                            source: ScriptSource::Page("window.ready === true"),
                            timeout: Some(Duration::from_secs(30)),
                        })
                        .await
                        .expect("the worker activates"),
                        "round {round} reaches an active worker"
                    );
                    handle.close_tab(tab.id()).await.expect("the tab closes");
                    handle
                        .remove_user_context(&context)
                        .await
                        .expect("the context closes");
                }
                browser.close().await.expect("browser closes");
            },
            "removing a user context kept its service workers' renderers busy",
        )
        .await;
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:content/browser/renderer_host/render_process_host_impl.cc — a navigation waits for a renderer process that is being torn down, because that teardown is bounded and the process is already gone.
    #[tokio::test(flavor = "current_thread")]
    async fn a_page_waits_for_a_renderer_slot_instead_of_failing_its_navigation() {
        run_embedded(
            Duration::from_secs(30),
            async {
                let browser = open(Arc::new(EmbeddedCarrier::new()));
                let handle = browser.handle();
                let mut tabs = Vec::new();
                for _ in 0..EMBEDDED_RENDERER_LIMIT {
                    let context = handle.create_user_context().await.expect("a user context");
                    let tab = handle.create_tab(&context).await.expect("a tab");
                    tab.goto("https://example.test/a").await.expect("a page");
                    let loaded = tab
                        .run_until_js_true(RunUntilJsTrueOptions {
                            target: ExecutionTarget::MAIN,
                            source: ScriptSource::Page("document.URL === 'https://example.test/a'"),
                            timeout: Some(Duration::from_secs(10)),
                        })
                        .await
                        .expect("the first page loads");
                    assert!(loaded, "the first page loads");
                    tabs.push((context, tab));
                }
                let (busy_context, busy) = tabs.remove(0);
                let script = rt::spawn({
                    let busy = busy.clone();
                    async move {
                        busy.execute_script(ExecuteScriptOptions {
                            target: ExecutionTarget::MAIN,
                            source: ScriptSource::Page("while (true) {}"),
                            timeout: Some(Duration::from_millis(300)),
                        })
                        .await
                    }
                });
                rt::sleep(Duration::from_millis(20)).await;
                handle
                    .close_tab(busy.id())
                    .await
                    .expect("the busy tab closes");
                let context = handle.create_user_context().await.expect("a user context");
                let waiting = handle.create_tab(&context).await.expect("a waiting tab");
                let outcome = waiting.goto("https://example.test/b").await;
                let loaded = waiting
                    .run_until_js_true(RunUntilJsTrueOptions {
                        target: ExecutionTarget::MAIN,
                        source: ScriptSource::Page("document.URL === 'https://example.test/b'"),
                        timeout: Some(Duration::from_secs(5)),
                    })
                    .await;
                assert!(
                    matches!(outcome, Ok(GotoOutcome::CrossDocument)) && matches!(loaded, Ok(true)),
                    "a page waits for the slot the busy tab releases: {outcome:?} {loaded:?}"
                );
                let interrupted = script.await.expect("the busy script task ran");
                assert!(
                    interrupted.is_err(),
                    "the busy script is cut by its timeout"
                );
                handle
                    .close_tab(waiting.id())
                    .await
                    .expect("the waiting tab closes");
                handle
                    .remove_user_context(&context)
                    .await
                    .expect("the context closes");
                handle
                    .remove_user_context(&busy_context)
                    .await
                    .expect("the busy context closes");
                browser.close().await.expect("browser closes");
            },
            "a page failed its navigation while another renderer was being torn down",
        )
        .await;
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:content/browser/renderer_host/render_process_host_impl.cc — a live renderer never gives its slot back, so a page that finds every slot held by one must fail its navigation at once instead of waiting for a release that never comes.
    #[tokio::test(flavor = "current_thread")]
    async fn a_page_fails_at_once_when_live_renderers_hold_every_slot() {
        run_embedded(
            Duration::from_secs(20),
            async {
                let browser = open(Arc::new(EmbeddedCarrier::new()));
                let handle = browser.handle();
                let mut tabs = Vec::new();
                for _ in 0..EMBEDDED_RENDERER_LIMIT {
                    let context = handle.create_user_context().await.expect("a user context");
                    let tab = handle.create_tab(&context).await.expect("a tab");
                    tab.goto("https://example.test/a").await.expect("a page");
                    let loaded = tab
                        .run_until_js_true(RunUntilJsTrueOptions {
                            target: ExecutionTarget::MAIN,
                            source: ScriptSource::Page("document.URL === 'https://example.test/a'"),
                            timeout: Some(Duration::from_secs(10)),
                        })
                        .await
                        .expect("the page loads");
                    assert!(loaded, "the page loads");
                    tabs.push((context, tab));
                }
                let context = handle.create_user_context().await.expect("a user context");
                let waiting = handle.create_tab(&context).await.expect("a waiting tab");
                let outcome = rt::timeout(Duration::from_secs(2), async {
                    let _ = waiting.goto("https://example.test/b").await;
                    waiting
                        .run_until_js_true(RunUntilJsTrueOptions {
                            target: ExecutionTarget::MAIN,
                            source: ScriptSource::Page("document.URL === 'https://example.test/b'"),
                            timeout: Some(Duration::from_secs(2)),
                        })
                        .await
                })
                .await;
                assert!(
                    matches!(outcome, Ok(Err(TabError::RendererUnavailable { .. }))),
                    "a full budget of live renderers fails the page at once: {outcome:?}"
                );
                handle
                    .close_tab(waiting.id())
                    .await
                    .expect("the waiting tab closes");
                handle
                    .remove_user_context(&context)
                    .await
                    .expect("the context closes");
                for (context, tab) in tabs {
                    handle.close_tab(tab.id()).await.expect("the tab closes");
                    handle
                        .remove_user_context(&context)
                        .await
                        .expect("the context closes");
                }
                browser.close().await.expect("browser closes");
            },
            "a full budget of live renderers hung the page",
        )
        .await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_browser_registration_without_a_client_observes_activation() {
        run_embedded(
            Duration::from_secs(60),
            async {
                let (browser, script_fetches) = open_service_workers();
                let registration = browser
                    .handle()
                    .register_service_worker(
                        &UserContextId::default_context(),
                        "https://example.test",
                        service_workers::RegisterInput {
                            script_url: url::Url::parse("https://example.test/sw.js")
                                .expect("a valid script URL"),
                            scope: None,
                            worker_type: service_workers::WorkerType::Classic,
                            update_via_cache: service_workers::UpdateViaCache::Imports,
                            service_worker_allowed: None,
                        },
                    )
                    .await
                    .expect("the browser registers the worker");
                assert!(
                    registration.active.is_some(),
                    "a browser-owned registration reaches an active worker"
                );
                assert_eq!(
                    script_fetches.load(std::sync::atomic::Ordering::SeqCst),
                    1,
                    "the browser starts the worker once"
                );
                browser.close().await.expect("browser closes");
            },
            "the browser-owned registration hung",
        )
        .await;
    }

    struct LimitedCarrier(EmbeddedCarrier, usize);

    impl RendererCarrier for LimitedCarrier {
        fn renderer_limit(&self) -> usize {
            self.1
        }

        fn prompt_handler(&self) -> Option<Arc<PromptHandler>> {
            self.0.prompt_handler()
        }

        fn spawn(
            &self,
            kill: watch::Receiver<bool>,
        ) -> Pin<Box<dyn Future<Output = std::io::Result<RendererLink>> + Send + '_>> {
            self.0.spawn(kill)
        }
    }

    // https://html.spec.whatwg.org/multipage/document-sequences.html#browsing-context-group — independently created tabs spend one renderer each, a popup shares its opener's renderer, and closing tabs return their slots to the budget.
    #[tokio::test(flavor = "current_thread")]
    async fn independent_tabs_spend_a_renderer_each_and_closing_reclaims_it() {
        run_embedded(
            Duration::from_secs(60),
            async {
                let browser = open(Arc::new(LimitedCarrier(EmbeddedCarrier::new(), 2)));
                let handle = browser.handle();
                let first = open_page(&browser, "https://example.test/a").await;
                let second = open_page(&browser, "https://example.test/b").await;

                first
                    .execute_script(page(
                        "window.__popup = window.open('https://example.test/a'); !!window.__popup",
                    ))
                    .await
                    .expect("the popup opens");
                let popup_id = handle
                    .all_tabs()
                    .expect("tabs")
                    .into_iter()
                    .find(|id| *id != first.id() && *id != second.id())
                    .expect("the popup is a tab");
                let popup = handle.tab(popup_id).expect("the popup handle");
                let loaded = popup
                    .run_until_js_true(RunUntilJsTrueOptions {
                        target: ExecutionTarget::MAIN,
                        source: ScriptSource::Page("document.title === 'a'"),
                        timeout: Some(Duration::from_secs(10)),
                    })
                    .await
                    .expect("the popup loads");
                assert!(
                    loaded,
                    "a popup shares its opener's renderer even when the budget is full"
                );

                let third = handle
                    .create_tab(&UserContextId::default_context())
                    .await
                    .expect("a third tab");
                let _begun = third.goto("https://example.test/a").await;
                let blocked = third
                    .run_until_js_true(RunUntilJsTrueOptions {
                        target: ExecutionTarget::MAIN,
                        source: ScriptSource::Page(
                            "document.URL === 'https://example.test/a'",
                        ),
                        timeout: Some(Duration::from_secs(2)),
                    })
                    .await;
                assert!(
                    matches!(blocked, Err(TabError::RendererUnavailable { .. })),
                    "an independent tab cannot share a renderer across browsing context groups: {blocked:?}"
                );

                handle.close_tab(popup.id()).await.expect("the popup closes");
                handle.close_tab(first.id()).await.expect("the first tab closes");
                let outcome = third.goto("https://example.test/a").await;
                assert!(
                    matches!(outcome, Ok(GotoOutcome::CrossDocument)),
                    "closing tabs reclaim their renderer for the waiting tab: {outcome:?}"
                );
                let loaded = third
                    .run_until_js_true(RunUntilJsTrueOptions {
                        target: ExecutionTarget::MAIN,
                        source: ScriptSource::Page("document.title === 'a'"),
                        timeout: Some(Duration::from_secs(10)),
                    })
                    .await
                    .expect("the third tab loads");
                assert!(loaded, "the third tab loads on the reclaimed renderer");
                browser.close().await.expect("browser closes");
            },
            "independent tabs did not spend or reclaim renderers by browsing context group",
        )
        .await;
    }

    // https://html.spec.whatwg.org/multipage/window-object.html#dom-opener — only an auxiliary browsing context has an opener; an iframe inside a popup does not inherit its tab's opener.
    #[tokio::test(flavor = "current_thread")]
    async fn an_iframe_inside_a_popup_has_no_opener() {
        run_embedded(
            Duration::from_secs(60),
            async {
                let browser = open(Arc::new(EmbeddedCarrier::new()));
                let handle = browser.handle();
                let first = open_page(&browser, "https://example.test/a").await;

                first
                    .execute_script(page(
                        "window.__popup = window.open('https://example.test/popup'); !!window.__popup",
                    ))
                    .await
                    .expect("the popup opens");
                let popup_id = handle
                    .all_tabs()
                    .expect("tabs")
                    .into_iter()
                    .find(|id| *id != first.id())
                    .expect("the popup is a tab");
                let popup = handle.tab(popup_id).expect("the popup handle");
                let opener = popup
                    .execute_script(page("window.opener !== null"))
                    .await
                    .expect("the popup opener is readable");
                assert!(
                    matches!(opener, RemoteValue::Bool(true)),
                    "the popup top-level window has an opener: {opener:?}"
                );
                let loaded = popup
                    .run_until_js_true(RunUntilJsTrueOptions {
                        target: ExecutionTarget::MAIN,
                        source: ScriptSource::Page("window.__iframe_opener_null === true"),
                        timeout: Some(Duration::from_secs(10)),
                    })
                    .await
                    .expect("the popup iframe loads");
                assert!(loaded, "an iframe inside a popup has no opener");
                browser.close().await.expect("browser closes");
            },
            "an iframe inside a popup inherited its tab's opener",
        )
        .await;
    }
}
