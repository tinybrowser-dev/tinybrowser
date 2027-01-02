use std::io;
use std::sync::Arc;
use std::time::Instant;

use tokio::sync::Notify;

use super::{KillSwitch, Uplink};
use crate::exchange;
use crate::prompt::PromptHandler;
use crate::renderer_session::{HostClient, Session, SessionSetup};
use crate::wire::ToRenderer;

// https://html.spec.whatwg.org/multipage/browsers.html#top-level-browsing-context — deep DOM and layout walks recurse past Rust's 2 MiB default thread stack, so a renderer thread reserves room for a tree at the depth limits (MAX_TREE_DEPTH, MAX_RENDERED_DEPTH). The system only backs the pages a walk touches.
const RENDERER_STACK_BYTES: usize = 64 * 1024 * 1024;

#[derive(Clone)]
pub struct RendererOptions {
    // https://html.spec.whatwg.org/multipage/webappapis.html#event-loop-processing-model — a host that drives the clock must regain control between page turns.
    pub turn_budget: std::time::Duration,
    // https://testutils.spec.whatwg.org/#the-testutils-namespace — test harnesses opt in to exposing `globalThis.gc` so WPT GC crash tests invoke QuickJS GC directly.
    pub expose_gc: bool,
    // https://html.spec.whatwg.org/multipage/timers-and-user-prompts.html#simple-dialogs
    pub prompt_handler: Option<Arc<PromptHandler>>,
}

impl Default for RendererOptions {
    fn default() -> Self {
        Self {
            turn_budget: renderer::TURN_SCRIPT_BUDGET,
            expose_gc: false,
            prompt_handler: None,
        }
    }
}

pub(super) struct RendererThread {
    pub(super) inbox: exchange::Receiver<ToRenderer>,
    pub(super) uplink: Uplink,
    pub(super) host: Arc<dyn HostClient>,
    pub(super) kill: KillSwitch,
    pub(super) identity: net::ValidIdentity,
    pub(super) js_heap_limit: renderer::JsHeapLimit,
    pub(super) turn_budget: std::time::Duration,
}

struct KillOnExit(KillSwitch);

impl Drop for KillOnExit {
    fn drop(&mut self) {
        self.0.trigger();
    }
}

impl RendererThread {
    // https://fetch.spec.whatwg.org/#concept-stream — a page may block its thread, so native gives every renderer its own while the browser keeps running.
    pub(super) fn spawn(self) -> io::Result<rt::JoinHandle<()>> {
        rt::spawn_event_loop("tinybrowser-renderer", RENDERER_STACK_BYTES, move || {
            self.run()
        })
    }

    async fn run(self) {
        let Self {
            mut inbox,
            uplink,
            host,
            kill,
            identity,
            js_heap_limit,
            turn_budget,
        } = self;
        rt::contain_panics_on_this_thread();
        let _exit = KillOnExit(kill.clone());
        let wake = Arc::new(Notify::new());
        // https://w3c.github.io/hr-time/#dfn-monotonic-clock
        let manual = host.clock().is_manual();
        let mut session = Session::new(SessionSetup {
            identity,
            js_heap_limit,
            turn_budget,
            stop: Arc::clone(kill.stop()),
            wake: Arc::clone(&wake),
            client: host,
        });
        let mut out = |frame| uplink.deliver(frame);
        loop {
            // https://html.spec.whatwg.org/multipage/webappapis.html#event-loop-processing-model — host commands are queued tasks; drain every ready one before the next page turn
            if !drain_ready_inbox(&mut inbox, &kill, &mut session, &mut out).await {
                break;
            }
            let pumped = session.pump(Instant::now(), &mut out, &mut || {
                inbox.has_pending() || kill.is_triggered()
            });
            if pumped.failed {
                break;
            }
            if pumped.ran {
                // https://html.spec.whatwg.org/multipage/webappapis.html#event-loop-processing-model — a busy page must yield between slices so timers, host commands and the clock advance
                tokio::task::yield_now().await;
                continue;
            }
            let deadline = pumped.next_deadline;
            let alive = tokio::select! {
                biased;
                () = kill.triggered() => false,
                received = inbox.recv() => session.handle(received, &mut out),
                () = wake.notified() => true,
                () = wait_for_deadline(deadline, manual) => true,
            };
            if !alive {
                break;
            }
        }
        session.shutdown();
    }
}

async fn drain_ready_inbox(
    inbox: &mut exchange::Receiver<ToRenderer>,
    kill: &KillSwitch,
    session: &mut Session,
    out: &mut impl FnMut(crate::wire::FromRenderer) -> bool,
) -> bool {
    loop {
        if kill.is_triggered() {
            return false;
        }
        let received = tokio::select! {
            biased;
            received = inbox.recv() => Some(received),
            () = std::future::ready(()) => None,
        };
        match received {
            Some(frame) => {
                if !session.handle(frame, out) {
                    return false;
                }
            }
            None => return true,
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

    use renderer::{ExecutionTarget, FrameId, RemoteValue, ScriptSource};
    use tokio::task::LocalSet;

    use super::RendererOptions;
    use crate::actor::{ExecuteScriptOptions, GotoOutcome, RunUntilJsTrueOptions, TabEvent};
    use crate::browser::{Browser, BrowserOptions};
    use crate::config::{BrowserConfig, ServiceWorkerIdleTimeout};
    use crate::context::UserContextId;
    use crate::link::RendererCallPolicy;
    use crate::network::TransportConfig;
    use crate::profile::{Profile, ProfilePersistence};
    use crate::prompt::{PromptHandler, PromptRequest};

    const FALLBACK_FONT: &[u8] = include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../renderer/assets/fallback-sans.woff2"
    ));

    fn transport() -> TransportConfig {
        TransportConfig::Custom(Arc::new(|| {
            Arc::new(TestTransport) as Arc<dyn net::Transport>
        }))
    }

    fn open(renderer: RendererOptions) -> Browser {
        Browser::new(BrowserOptions {
            config: BrowserConfig {
                profile: Profile::default(),
                network: net::AgentOptions::default(),
                renderer_call_policy: RendererCallPolicy::default(),
                ..BrowserConfig::default()
            },
            persistence: ProfilePersistence::memory(),
            transport: transport(),
            renderer,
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

    #[tokio::test(flavor = "current_thread")]
    async fn pages_make_synchronous_host_calls_without_blocking_the_browser() {
        run_embedded(
            Duration::from_secs(30),
            async {
                    let browser = open(RendererOptions::default());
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
                        "ok",
                        "a synchronous XHR loads while the browser keeps running"
                    );

                    browser.close().await.expect("browser closes");
                },
            "a synchronous service call deadlocked",
        )
        .await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_worker_websocket_open_runs_on_the_browser_runtime() {
        run_embedded(
            Duration::from_secs(30),
            async {
                let browser = open(RendererOptions::default());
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
            persistence: ProfilePersistence::memory(),
            transport: TransportConfig::Custom(Arc::new(|| {
                Arc::new(WorkerScriptTransport) as Arc<dyn net::Transport>
            })),
            renderer: RendererOptions::default(),
            permission_request: None,
            extension_test: false,
        })
        .expect("browser opens")
    }

    // https://html.spec.whatwg.org/multipage/workers.html#worker-processing-model — a worker thread's blocking module and importScripts loads settle through the session thread's reply routing, so each worker reports its message instead of failing its script load.
    #[tokio::test(flavor = "current_thread")]
    async fn workers_load_network_scripts_on_worker_threads() {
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
    async fn evaluate_returns_the_javascript_string_coercion() {
        run_embedded(
            Duration::from_secs(60),
            async {
                let browser = open(RendererOptions::default());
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
            "evaluate did not answer the caller",
        )
        .await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn render_document_generation_and_fonts() {
        run_embedded(
            Duration::from_secs(60),
            async {
                let browser = open(RendererOptions::default());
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
                    .expect("the browser registers a fallback font");
                browser.close().await.expect("browser closes");
            },
            "render failed, document generation, or font registration",
        )
        .await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn prompt_handler_answers_synchronously() {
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
                let browser = open(RendererOptions {
                    prompt_handler: Some(handler),
                    ..RendererOptions::default()
                });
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
                let browser = open(RendererOptions::default());
                let tab = browser
                    .handle()
                    .create_tab(&UserContextId::default_context())
                    .await
                    .expect("tab");
                assert!(matches!(
                    tab.goto("https://example.test/a#first")
                        .await
                        .expect("first page"),
                    GotoOutcome::CrossDocument(_)
                ));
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

                tab.reload(crate::ReloadCache::Revalidate)
                    .await
                    .expect("reload");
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
                let browser = open(RendererOptions::default());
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

                tab.reload(crate::ReloadCache::Revalidate)
                    .await
                    .expect("reload");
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
            persistence: ProfilePersistence::memory(),
            transport: TransportConfig::Custom(Arc::new(move || {
                Arc::new(ServiceWorkerTransport {
                    script_fetches: Arc::clone(&script_fetches),
                }) as Arc<dyn net::Transport>
            })),
            renderer: RendererOptions::default(),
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
                for round in 0..=8 {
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

    // https://html.spec.whatwg.org/multipage/document-sequences.html#browsing-context-group — independent same-site tabs share one renderer while keeping separate agent clusters, and a popup joins its opener's group.
    #[tokio::test(flavor = "current_thread")]
    async fn a_popup_and_unrelated_tabs_of_one_site_load_and_close() {
        run_embedded(
            Duration::from_secs(60),
            async {
                let browser = open(RendererOptions::default());
                let handle = browser.handle();
                let first = open_page(&browser, "https://example.test/a").await;
                let second = open_page(&browser, "https://example.test/b").await;
                let third = open_page(&browser, "https://example.test/a").await;

                first
                    .execute_script(page(
                        "window.__marker = 41; window.__popup = window.open('https://example.test/a'); !!window.__popup",
                    ))
                    .await
                    .expect("the popup opens");
                let popup_id = handle
                    .all_tabs()
                    .expect("tabs")
                    .into_iter()
                    .find(|id| *id != first.id() && *id != second.id() && *id != third.id())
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
                assert!(loaded, "the popup loads");
                assert_eq!(
                    third
                        .execute_script(page("typeof window.__marker"))
                        .await
                        .expect("third marker"),
                    RemoteValue::String("undefined".to_owned())
                );
                handle.close_tab(popup.id()).await.expect("the popup closes");
                handle.close_tab(first.id()).await.expect("the first tab closes");
                handle.close_tab(second.id()).await.expect("the second tab closes");
                handle.close_tab(third.id()).await.expect("the third tab closes");
                browser.close().await.expect("browser closes");
            },
            "tabs of one site did not load and close",
        )
        .await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_panic_ends_one_renderer_and_its_tab_recovers() {
        run_embedded(
            Duration::from_secs(60),
            async {
                let browser = open(RendererOptions {
                    prompt_handler: Some(Arc::new(|_| panic!("renderer panic probe"))),
                    ..RendererOptions::default()
                });
                let broken = open_page(&browser, "https://example.test/a").await;
                let neighbor = open_page(&browser, "https://example.test/b").await;
                neighbor
                    .execute_script(page("window.marker = 'kept'"))
                    .await
                    .expect("the neighbor marks its page");

                broken
                    .execute_script(page("alert('x')"))
                    .await
                    .expect_err("the panicking renderer answers nothing");
                assert!(broken.is_crashed().await.expect("the tab answers"));
                assert_eq!(
                    string(
                        neighbor
                            .execute_script(page("window.marker"))
                            .await
                            .expect("the neighbor still runs")
                    ),
                    "kept"
                );

                broken
                    .goto("https://example.test/b")
                    .await
                    .expect("the tab loads in a new renderer");
                assert_eq!(
                    string(
                        broken
                            .execute_script(page("document.title"))
                            .await
                            .expect("the new page runs")
                    ),
                    "b"
                );
                browser.close().await.expect("browser closes");
            },
            "a renderer panic reached the rest of the browser",
        )
        .await;
    }

    // https://html.spec.whatwg.org/multipage/window-object.html#dom-opener — only an auxiliary browsing context has an opener; an iframe inside a popup does not inherit its tab's opener.
    #[tokio::test(flavor = "current_thread")]
    async fn an_iframe_inside_a_popup_has_no_opener() {
        run_embedded(
            Duration::from_secs(60),
            async {
                let browser = open(RendererOptions::default());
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
