use std::time::{Duration, Instant};

use crate::fixture::{
    Fixture, TestServer, attach, attach_target, create_target, evaluate, ok, pid_alive,
    renderer_children, start_daemon,
};
use serde_json::{Value, json};

fn create(client: &mut cdp::Client) -> String {
    let result = client
        .call("Target.createTarget", &json!({"url": "about:blank"}), None)
        .expect("createTarget");
    result["targetId"].as_str().expect("targetId").to_owned()
}

fn close(client: &mut cdp::Client, target: &str) {
    client
        .call("Target.closeTarget", &json!({"targetId": target}), None)
        .expect("closeTarget");
}

fn eval(client: &mut cdp::Client, target: &str, script: &str) -> Result<String, String> {
    let session = attach_target(client, target);
    let result = client
        .call(
            "Runtime.evaluate",
            &json!({"expression": script, "returnByValue": true}),
            Some(&session),
        )
        .map_err(|error| error.to_string())?;
    if let Some(text) = result
        .pointer("/exceptionDetails/text")
        .and_then(Value::as_str)
    {
        return Err(text.to_owned());
    }
    let preview = result.get("result").cloned().unwrap_or(Value::Null);
    Ok(match preview.get("value") {
        Some(value) => value.to_string(),
        None => preview
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("undefined")
            .to_owned(),
    })
}

fn daemon_pid(fixture: &Fixture) -> u32 {
    u32::try_from(fixture.wait_json()["pid"].as_u64().expect("daemon pid")).expect("pid")
}

fn wait_for_renderers(daemon: u32, expect_empty: bool, timeout: Duration) {
    test_support::wait_until(
        &format!(
            "the renderer children to be {}",
            if expect_empty { "absent" } else { "present" }
        ),
        timeout,
        || (renderer_children(daemon).is_empty() == expect_empty).then_some(()),
    );
}

fn wait_for_renderer_count(daemon: u32, expected: usize, timeout: Duration) {
    test_support::wait_until(
        &format!("the renderer count to reach {expected}"),
        timeout,
        || (renderer_children(daemon).len() == expected).then_some(()),
    );
}

fn target_ids(client: &mut cdp::Client) -> Vec<String> {
    client
        .call("Target.getTargets", &json!({}), None)
        .expect("targets")["targetInfos"]
        .as_array()
        .expect("targetInfos")
        .iter()
        .map(|info| info["targetId"].as_str().expect("targetId").to_owned())
        .collect()
}

fn spawn(fixture: &mut Fixture) -> (cdp::Client, String) {
    fixture.spawn_daemon();
    let _ = fixture.wait_json();
    let mut client = fixture.connect();
    let created = create(&mut client);
    assert!(!created.is_empty(), "create id");
    (client, created)
}

#[test]
fn renderer_process_survives_non_finite_results() {
    let mut fixture = Fixture::new("tinybrowser-renderer");
    let (mut client, created) = spawn(&mut fixture);
    let session = attach_target(&mut client, &created);

    let infinity = client
        .call(
            "Runtime.evaluate",
            &json!({"expression": "1/0", "returnByValue": true}),
            Some(&session),
        )
        .expect("infinity");
    assert_eq!(infinity["result"]["unserializableValue"], json!("Infinity"));
    assert!(infinity["result"].get("value").is_none());

    assert_eq!(eval(&mut client, &created, "2+2").unwrap(), "4");
    close(&mut client, &created);
}

#[test]
fn close_interrupts_a_running_script_in_the_renderer_process() {
    let mut fixture = Fixture::new("tinybrowser-renderer");
    let (mut client, created) = spawn(&mut fixture);

    let endpoint = fixture.endpoint();
    let target = created.clone();
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    let runner = std::thread::spawn(move || {
        let mut runner = cdp::Client::connect(endpoint).expect("runner connect");
        let result = eval(&mut runner, &target, "while(true){}");
        let _ = done_tx.send(result);
    });
    std::thread::sleep(Duration::from_millis(300));

    let started = Instant::now();
    close(&mut client, &created);
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "close waited on the running script: {:?}",
        started.elapsed()
    );
    let _ = done_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("running eval never returned after close");
    runner.join().expect("runner");
}

#[test]
fn aborted_tab_releases_its_assignment() {
    let server = TestServer::start(
        vec![("/", ok("text/html", b"<!doctype html><title>abort</title>"))],
        None,
    );
    let address = server.address();

    let mut fixture = Fixture::new("tinybrowser-renderer-abort");
    fixture.spawn_daemon_with_env("TINYBROWSER_LOG", "debug");
    let _ = fixture.wait_json();
    let mut client = fixture.connect();
    let target = create(&mut client);
    let session = attach_target(&mut client, &target);
    client
        .call("Page.enable", &json!({}), Some(&session))
        .expect("enable");
    client
        .call(
            "Page.navigate",
            &json!({"url": format!("http://{address}/")}),
            Some(&session),
        )
        .expect("navigate");
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match client
            .read_event(Duration::from_millis(500))
            .expect("event read")
        {
            cdp::ClientEvent::Event(event) if event["method"] == json!("Page.loadEventFired") => {
                break;
            }
            cdp::ClientEvent::Event(_) | cdp::ClientEvent::Idle => {}
            cdp::ClientEvent::Closed => panic!("cdp connection closed before the page loaded"),
        }
        assert!(Instant::now() < deadline, "page did not load");
    }

    let endpoint = fixture.endpoint();
    let blocked = target.clone();
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    let runner = std::thread::spawn(move || {
        let mut runner = cdp::Client::connect(endpoint).expect("runner connect");
        let result = eval(&mut runner, &blocked, "while(true){}");
        let _ = done_tx.send(result);
    });
    std::thread::sleep(Duration::from_millis(300));
    close(&mut client, &target);
    let _ = done_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("blocked eval never returned after close");
    runner.join().expect("runner");

    let path = fixture.data().join("tinybrowser/logs/default.log");
    test_support::wait_until(
        "the aborted coordinator to release its assignment",
        Duration::from_secs(5),
        || {
            let text = std::fs::read_to_string(&path).unwrap_or_default();
            text.contains("assignment released").then_some(())
        },
    );
}

#[test]
fn a_wedged_renderer_is_interrupted_and_the_tab_recovers() {
    let server = TestServer::start(
        vec![(
            "/",
            ok("text/html", b"<!doctype html><title>timeout</title>"),
        )],
        None,
    );
    let address = server.address();

    let request_timeout = Duration::from_secs(2);
    let mut fixture = Fixture::new("tinybrowser-renderer-timeout");
    fixture.spawn_daemon_with_env(
        "TINYBROWSER_RENDERER_REQUEST_TIMEOUT_MS",
        &request_timeout.as_millis().to_string(),
    );
    let _ = fixture.wait_json();
    let mut client = fixture.connect();
    let target = create(&mut client);
    let session = attach_target(&mut client, &target);
    client
        .call("Page.enable", &json!({}), Some(&session))
        .expect("enable");
    let url = format!("http://{address}/");
    client
        .call("Page.navigate", &json!({"url": url}), Some(&session))
        .expect("navigate");
    crate::fixture::wait_for_load(&mut client, &session, Duration::from_secs(5));

    let started = Instant::now();
    let blocked = eval(&mut client, &target, "(() => { while(true){} })()");
    assert!(blocked.is_err(), "wedged eval must fail: {blocked:?}");
    assert!(
        started.elapsed() + Duration::from_millis(100) >= request_timeout,
        "eval returned before the request deadline: {:?}",
        started.elapsed()
    );
    assert!(
        started.elapsed() < request_timeout + Duration::from_secs(3),
        "wedged eval did not time out: {:?}",
        started.elapsed()
    );

    client
        .call("Page.navigate", &json!({"url": url}), Some(&session))
        .expect("renavigate");
    crate::fixture::wait_for_load(&mut client, &session, Duration::from_secs(10));
    assert_eq!(eval(&mut client, &target, "2+2").unwrap(), "4");
}

#[test]
fn post_message_to_a_busy_tab_does_not_block_the_sender() {
    let server = TestServer::start(
        vec![(
            "/",
            ok("text/html", b"<!doctype html><title>sender</title>"),
        )],
        None,
    );
    let address = server.address();

    let (peer_port, _peer_server) = serve_page("peer");
    let mut fixture = Fixture::new("tinybrowser-renderer-messaging");
    fixture.spawn_daemon_with_env("TINYBROWSER_LOG", "debug");
    let _ = fixture.wait_json();
    let mut client = fixture.connect();
    let initial = target_ids(&mut client);
    let sender = create(&mut client);
    let session = attach_target(&mut client, &sender);
    client
        .call("Page.enable", &json!({}), Some(&session))
        .expect("enable");
    client
        .call(
            "Page.navigate",
            &json!({"url": format!("http://{address}/")}),
            Some(&session),
        )
        .expect("navigate");
    crate::fixture::wait_for_load(&mut client, &session, Duration::from_secs(5));
    assert_eq!(
        eval(
            &mut client,
            &sender,
            &format!(
                "window.__peer = window.open('http://localhost:{peer_port}/', 'peer'); !!window.__peer"
            )
        )
        .unwrap(),
        "true"
    );
    let receiver = target_ids(&mut client)
        .into_iter()
        .find(|target| *target != sender && !initial.contains(target))
        .expect("opened target");

    let endpoint = fixture.endpoint();
    let blocked_target = receiver.clone();
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    let blocking_thread = std::thread::spawn(move || {
        let mut runner = cdp::Client::connect(endpoint).expect("runner connect");
        let result = eval(&mut runner, &blocked_target, "(() => { while(true){} })()");
        let _ = done_tx.send(result);
    });
    std::thread::sleep(Duration::from_millis(300));
    let endpoint = fixture.endpoint();
    let probed_target = receiver.clone();
    let (probe_tx, probe_rx) = std::sync::mpsc::channel();
    let probing_thread = std::thread::spawn(move || {
        let mut runner = cdp::Client::connect(endpoint).expect("runner connect");
        let result = eval(&mut runner, &probed_target, "1");
        let _ = probe_tx.send(result);
    });
    assert!(
        probe_rx.recv_timeout(Duration::from_millis(500)).is_err(),
        "receiver answered while wedged"
    );

    let started = Instant::now();
    let sent = eval(&mut client, &sender, "window.__peer.postMessage('ping')");
    assert!(sent.is_ok(), "postMessage failed: {sent:?}");
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "postMessage blocked on the busy receiver: {:?}",
        started.elapsed()
    );

    let path = fixture.data().join("tinybrowser/logs/default.log");
    test_support::wait_until(
        "delivery to reach the mailbox",
        Duration::from_secs(5),
        || {
            let text = std::fs::read_to_string(&path).unwrap_or_default();
            text.contains("window message queued for tab").then_some(())
        },
    );

    assert_eq!(eval(&mut client, &sender, "2+2").unwrap(), "4");

    close(&mut client, &receiver);
    close(&mut client, &sender);
    let _ = done_rx.recv_timeout(Duration::from_secs(5));
    blocking_thread.join().expect("blocking thread");
    let _ = probe_rx.recv_timeout(Duration::from_secs(5));
    probing_thread.join().expect("probing thread");
}

#[test]
fn window_messages_are_limited_to_related_tabs() {
    let server = TestServer::start(
        vec![(
            "/",
            ok("text/html", b"<!doctype html><title>related</title>"),
        )],
        None,
    );
    let address = server.address();

    let (peer_port, _peer_server) = serve_page("peer");
    let mut fixture = Fixture::new("tinybrowser-renderer-related");
    fixture.spawn_daemon_with_env("TINYBROWSER_LOG", "debug");
    let _ = fixture.wait_json();
    let mut client = fixture.connect();
    let sender = create(&mut client);
    let session = attach_target(&mut client, &sender);
    client
        .call("Page.enable", &json!({}), Some(&session))
        .expect("enable");
    client
        .call(
            "Page.navigate",
            &json!({"url": format!("http://{address}/")}),
            Some(&session),
        )
        .expect("navigate");
    crate::fixture::wait_for_load(&mut client, &session, Duration::from_secs(5));

    assert_eq!(
        eval(
            &mut client,
            &sender,
            "typeof __tbWindowPostMessage === 'undefined'"
        )
        .unwrap(),
        "true"
    );
    std::thread::sleep(Duration::from_millis(300));
    let path = fixture.data().join("tinybrowser/logs/default.log");
    let log = std::fs::read_to_string(&path).unwrap_or_default();
    assert!(
        !log.contains("window message queued"),
        "an unrelated target received a message: {log}"
    );
    assert_eq!(eval(&mut client, &sender, "2+2").unwrap(), "4");

    assert_eq!(
        eval(
            &mut client,
            &sender,
            &format!(
                "window.__peer = window.open('http://localhost:{peer_port}/', 'peer'); !!window.__peer"
            )
        )
        .unwrap(),
        "true"
    );
    eval(&mut client, &sender, "window.__peer.postMessage('ping')").unwrap();
    test_support::wait_until(
        "the related delivery to reach the mailbox",
        Duration::from_secs(5),
        || {
            let text = std::fs::read_to_string(&path).unwrap_or_default();
            text.contains("window message queued").then_some(())
        },
    );
}

#[test]
fn legal_storage_values_do_not_kill_the_renderer() {
    let server = TestServer::start(
        vec![(
            "/",
            ok("text/html", b"<!doctype html><title>storage</title>"),
        )],
        None,
    );
    let address = server.address();

    let mut fixture = Fixture::new("tinybrowser-renderer-storage");
    fixture.spawn_daemon();
    let _ = fixture.wait_json();
    let mut client = fixture.connect();
    let target = create(&mut client);
    let session = attach_target(&mut client, &target);
    client
        .call("Page.enable", &json!({}), Some(&session))
        .expect("enable");
    client
        .call(
            "Page.navigate",
            &json!({"url": format!("http://{address}/")}),
            Some(&session),
        )
        .expect("navigate");
    crate::fixture::wait_for_load(&mut client, &session, Duration::from_secs(5));

    assert_eq!(
        eval(
            &mut client,
            &target,
            "localStorage.setItem('big', '\"'.repeat(2500000)); localStorage.getItem('big').length"
        )
        .unwrap(),
        "2500000"
    );
    assert_eq!(eval(&mut client, &target, "2+2").unwrap(), "4");
}

fn serve_page(title: &'static str) -> (u16, TestServer) {
    let body = format!("<!doctype html><title>{title}</title>");
    let server = TestServer::start(vec![("/", ok("text/html", body.as_bytes()))], None);
    let port = server.address().port();
    (port, server)
}

#[test]
fn blank_targets_stay_virtual_and_idle_processes_collapse_to_one_spare() {
    let mut fixture = Fixture::new("tinybrowser-renderer");
    fixture.spawn_daemon();
    let _ = fixture.wait_json();
    let mut client = fixture.connect();
    let daemon = daemon_pid(&fixture);
    wait_for_renderers(daemon, false, Duration::from_secs(5));
    let initial_targets = target_ids(&mut client);
    assert_eq!(
        initial_targets.len(),
        1,
        "daemon starts with one initial tab"
    );
    let before = renderer_children(daemon).len();

    let created = create(&mut client);
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(
        renderer_children(daemon).len(),
        before,
        "creating a blank target must not consume the spare"
    );

    assert_eq!(eval(&mut client, &created, "2+2").unwrap(), "4");
    wait_for_renderer_count(daemon, before + 1, Duration::from_secs(5));
    close(&mut client, &created);
    wait_for_renderer_count(daemon, before, Duration::from_secs(5));

    close(&mut client, &initial_targets[0]);
    wait_for_renderer_count(daemon, before, Duration::from_secs(5));
}

#[test]
fn renderers_exit_when_the_daemon_is_killed() {
    let mut fixture = Fixture::new("tinybrowser-renderer");
    fixture.spawn_daemon();
    let _ = fixture.wait_json();
    let daemon = daemon_pid(&fixture);
    wait_for_renderers(daemon, false, Duration::from_secs(5));
    let renderers = renderer_children(daemon);
    assert!(!renderers.is_empty(), "initial tab must have a renderer");

    let killed = std::process::Command::new("kill")
        .args(["-9", &daemon.to_string()])
        .status()
        .expect("kill");
    assert!(killed.success(), "SIGKILL daemon");

    test_support::wait_until(
        "the renderers to exit with their daemon",
        Duration::from_secs(5),
        || (!renderers.iter().any(|pid| pid_alive(*pid))).then_some(()),
    );
}

#[test]
fn log_level_reaches_the_daemon_file() {
    let mut fixture = Fixture::new("tinybrowser-log-file");
    fixture.spawn_daemon_with_env("TINYBROWSER_LOG", "debug");
    let _ = fixture.wait_json();
    let mut client = fixture.connect();
    let created = create(&mut client);

    let path = fixture.data().join("tinybrowser/logs/default.log");
    test_support::wait_until(
        "the daemon log to record the renderer ready",
        Duration::from_secs(5),
        || {
            let read = std::fs::read_to_string(&path).ok()?;
            (read.contains(" DEBUG daemon ") && read.contains(" INFO renderer ready")).then_some(())
        },
    );
    close(&mut client, &created);
}

fn navigate(client: &mut cdp::Client, session: &str, url: &str) {
    let _ = client.call("Page.navigate", &json!({"url": url}), Some(session));
}

fn wait_for_url(client: &mut cdp::Client, target: &str, url: &str, what: &str) {
    test_support::wait_until(what, Duration::from_secs(5), || {
        eval(client, target, "document.URL")
            .ok()
            .and_then(|loaded| (loaded == format!("\"{url}\"")).then_some(()))
    });
}

fn set_and_assert_timezone(client: &mut cdp::Client, target: &str, session: &str, tz: &str) {
    client
        .call(
            "Emulation.setTimezoneOverride",
            &json!({"timezoneId": tz}),
            Some(session),
        )
        .expect("set timezone");
    assert_eq!(
        eval(
            client,
            target,
            "Intl.DateTimeFormat().resolvedOptions().timeZone"
        )
        .unwrap(),
        format!("\"{tz}\"")
    );
}

// https://chromium.googlesource.com/chromium/src/+/main/docs/process_model_and_site_isolation.md#process-locks
// https://html.spec.whatwg.org/multipage/document-sequences.html#browsing-context-group
#[test]
fn same_site_tabs_share_one_renderer_with_isolated_groups_and_timezones() {
    let server = TestServer::start(
        vec![(
            "/",
            ok("text/html", b"<!doctype html><title>shared-site</title>"),
        )],
        None,
    );
    let address = server.address();
    let url = format!("http://{address}/");

    let mut fixture = Fixture::new("tinybrowser-renderer-shared-site");
    fixture.spawn_daemon();
    let _ = fixture.wait_json();
    let daemon = daemon_pid(&fixture);
    wait_for_renderer_count(daemon, 1, Duration::from_secs(5));
    let mut client = fixture.connect();
    let first = create(&mut client);
    let first_session = attach_target(&mut client, &first);
    client
        .call("Page.enable", &json!({}), Some(&first_session))
        .expect("enable");
    navigate(&mut client, &first_session, &url);
    wait_for_url(&mut client, &first, &url, "the first page to load");
    wait_for_renderer_count(daemon, 2, Duration::from_secs(5));

    let known = target_ids(&mut client);
    assert_eq!(
        eval(
            &mut client,
            &first,
            &format!("window.__popup = window.open('{url}'); !!window.__popup")
        )
        .unwrap(),
        "true"
    );
    let popup = test_support::wait_until("the popup target", Duration::from_secs(5), || {
        target_ids(&mut client)
            .into_iter()
            .find(|id| !known.contains(id))
    });
    wait_for_url(&mut client, &popup, &url, "the popup to load");
    assert_eq!(renderer_children(daemon).len(), 2);
    assert_eq!(
        eval(&mut client, &first, "window.marker = 41").unwrap(),
        "41"
    );
    assert_eq!(
        eval(&mut client, &popup, "typeof window.marker").unwrap(),
        "\"undefined\""
    );

    let second = create(&mut client);
    let second_session = attach_target(&mut client, &second);
    client
        .call("Page.enable", &json!({}), Some(&second_session))
        .expect("enable");
    navigate(&mut client, &second_session, &url);
    wait_for_url(&mut client, &second, &url, "the second page to load");
    assert_eq!(
        renderer_children(daemon).len(),
        2,
        "independent same-site tabs share one renderer process"
    );
    assert_eq!(
        eval(&mut client, &second, "typeof window.marker").unwrap(),
        "\"undefined\""
    );

    set_and_assert_timezone(&mut client, &first, &first_session, "Asia/Tokyo");
    set_and_assert_timezone(&mut client, &second, &second_session, "UTC");
    assert_eq!(
        eval(
            &mut client,
            &first,
            "Intl.DateTimeFormat().resolvedOptions().timeZone"
        )
        .unwrap(),
        "\"Asia/Tokyo\""
    );

    close(&mut client, &first);
    assert_eq!(eval(&mut client, &popup, "2+2").unwrap(), "4");
    assert_eq!(eval(&mut client, &second, "2+2").unwrap(), "4");
    close(&mut client, &popup);
    close(&mut client, &second);
    wait_for_renderer_count(daemon, 1, Duration::from_secs(5));
}

// https://html.spec.whatwg.org/multipage/document-sequences.html#destroy-a-top-level-traversable
#[test]
fn closing_a_tab_while_its_cross_site_frame_loads_keeps_its_neighbor_alive() {
    let server = TestServer::start(
        vec![
            (
                "/neighbor",
                ok("text/html", b"<!doctype html><script>self.marker = 41</script>"),
            ),
            (
                "/embedder",
                ok(
                    "text/html",
                    b"<!doctype html><script>addEventListener('message', () => { self.busy = true });\
                      const frame = document.createElement('iframe');\
                      frame.src = `http://frame.test:${location.port}/busy`;\
                      document.documentElement.append(frame);</script>",
                ),
            ),
            (
                "/busy",
                ok(
                    "text/html",
                    b"<!doctype html><script>let count = 0; setInterval(() => {\
                      const script = document.createElement('script');\
                      script.src = '/script?' + count++; document.head.append(script); }, 0);\
                      parent.postMessage('busy', '*');</script>",
                ),
            ),
            ("/script", ok("text/javascript", b"")),
        ],
        None,
    );
    let port = server.address().port();
    let (_fixture, mut client) = start_daemon(
        "tinybrowser-renderer-closed-neighbor",
        &["--resolve", "*.test=127.0.0.1"],
    );
    let neighbor = create_target(&mut client, &format!("http://page.test:{port}/neighbor"));
    test_support::wait_until("the neighbor to load", Duration::from_secs(5), || {
        (eval(&mut client, &neighbor, "self.marker").ok()? == "41").then_some(())
    });
    for round in 0..10 {
        let embedder = create_target(&mut client, &format!("http://page.test:{port}/embedder"));
        test_support::wait_until("the frame to load scripts", Duration::from_secs(5), || {
            (eval(&mut client, &embedder, "self.busy").ok()? == "true").then_some(())
        });
        close(&mut client, &embedder);
        assert_eq!(
            eval(&mut client, &neighbor, "self.marker"),
            Ok("41".to_owned()),
            "round {round}"
        );
    }
}

// https://tc39.es/ecma262/#sec-agents
#[test]
fn the_js_heap_limit_stops_a_page_and_the_default_leaves_room() {
    const ALLOCATE: &str = "(() => { try { return new ArrayBuffer(200 * 1024 * 1024).byteLength > 0; } \
                            catch (error) { return error.name; } })()";
    for (name, arguments, expected) in [
        (
            "tinybrowser-heap-small",
            &["--js-heap-limit", "64"][..],
            false,
        ),
        ("tinybrowser-heap-default", &[][..], true),
    ] {
        let (_fixture, mut client) = start_daemon(name, arguments);
        let target = create_target(&mut client, "about:blank");
        let session = attach(&mut client, &target);
        assert_eq!(
            evaluate(&mut client, &session, ALLOCATE) == json!(true),
            expected,
            "{name}"
        );
        assert_eq!(
            evaluate(&mut client, &session, "1 + 1"),
            json!(2),
            "{name}: the page goes on"
        );
    }
}
