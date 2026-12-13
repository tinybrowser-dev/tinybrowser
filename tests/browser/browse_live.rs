use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::fixture::{Fixture, PIXEL, TestServer, ok};

const PAGE: &[u8] = b"<!doctype html><title>Browse live</title><h1>Browse live</h1>\
    <button id=go>Press</button><input id=name aria-label=Your name>";

const JSON_BODY: &[u8] = b"{\"ok\":true}";

fn browse_binary() -> Option<String> {
    if let Ok(path) = std::env::var("BROWSE_BIN") {
        return Some(path);
    }
    Command::new("browse")
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .ok()
        .filter(std::process::ExitStatus::success)
        .map(|_| "browse".to_owned())
}

fn browse(env: &[(&str, String)], args: &[&str]) -> String {
    let (succeeded, output) = browse_status(env, args);
    assert!(succeeded, "browse {args:?} failed\n{output}");
    output
}

fn browse_failure(env: &[(&str, String)], args: &[&str]) -> String {
    let (succeeded, output) = browse_status(env, args);
    assert!(!succeeded, "browse {args:?} was expected to fail\n{output}");
    output
}

fn browse_status(env: &[(&str, String)], args: &[&str]) -> (bool, String) {
    let binary = env
        .iter()
        .find_map(|(key, value)| (*key == "BROWSE_BIN").then_some(value.clone()))
        .unwrap_or_else(|| "browse".to_owned());
    let mut command = Command::new(&binary);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (key, value) in env {
        command.env(key, value);
    }
    let mut child = command.spawn().expect("spawn browse");
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        if child.try_wait().expect("browse wait").is_some() {
            let output = child.wait_with_output().expect("browse output");
            let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
            let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
            return (output.status.success(), stdout + &stderr);
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            panic!("browse {args:?} did not exit within 120s");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn json(text: &str) -> Value {
    serde_json::from_str(text.trim()).unwrap_or_else(|error| {
        panic!("expected JSON from browse: {error}\n{text}");
    })
}

fn tab_id(text: &str) -> String {
    let marker = "\"tab\":";
    let start = text.find(marker).unwrap_or_else(|| {
        panic!("browse printed no tab id\n{text}");
    });
    let digits: String = text[start + marker.len()..]
        .chars()
        .skip_while(|ch| ch.is_whitespace())
        .take_while(char::is_ascii_digit)
        .collect();
    assert!(!digits.is_empty(), "browse printed no tab id\n{text}");
    digits
}

fn browse_dir(fixture: &Fixture) -> PathBuf {
    let root = fixture
        .runtime()
        .parent()
        .expect("fixture root")
        .join("browse");
    for name in ["home", "config", "data", "state", "cache", "run", "tmp"] {
        std::fs::create_dir_all(root.join(name)).expect("browse state dir");
    }
    root
}

fn browse_env(fixture: &Fixture, binary: &str) -> Vec<(&'static str, String)> {
    let root = browse_dir(fixture);
    let listener = TcpListener::bind("127.0.0.1:0").expect("relay port");
    let port = listener.local_addr().expect("relay address").port();
    drop(listener);
    vec![
        ("BROWSE_BIN", binary.to_owned()),
        ("HOME", root.join("home").display().to_string()),
        ("XDG_CONFIG_HOME", root.join("config").display().to_string()),
        ("XDG_DATA_HOME", root.join("data").display().to_string()),
        ("XDG_STATE_HOME", root.join("state").display().to_string()),
        ("XDG_CACHE_HOME", root.join("cache").display().to_string()),
        ("XDG_RUNTIME_DIR", root.join("run").display().to_string()),
        ("TMPDIR", root.join("tmp").display().to_string()),
        ("OPENCODE_BROWSER_PORT", port.to_string()),
    ]
}

// https://w3c.github.io/webdriver-bidi/#command-emulation-setNetworkConditions
#[expect(
    clippy::disallowed_methods,
    reason = "the live run stops its relay subprocess before rethrowing the body's panic, so a failing assertion cannot leave Browse running"
)]
#[test]
fn browse_drives_tinybrowser_over_webdriver_bidi() {
    if std::env::var("TINYBROWSER_BROWSE_LIVE").as_deref() != Ok("1") {
        return;
    }
    let Some(binary) = browse_binary() else {
        eprintln!("skipping: put the @opencode/browse binary on PATH or set BROWSE_BIN");
        return;
    };
    let mut fixture = Fixture::new("tinybrowser-browse");
    fixture.spawn_daemon();
    let endpoint = fixture.endpoint().to_string();
    let server = TestServer::start(
        vec![
            ("/", ok("text/html", PAGE)),
            ("/data.json", ok("application/json", JSON_BODY)),
            ("/pixel.png", ok("image/png", PIXEL)),
            ("/upload", ok("text/plain", b"ok")),
        ],
        None,
    );
    let page = format!("http://{}/", server.address());
    let env = browse_env(&fixture, &binary);
    let relay = Relay::for_env(&fixture, &env);
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        drive_browse(&fixture, &env, &page, &endpoint);
    }));
    relay.stop();
    if let Err(payload) = outcome {
        std::panic::resume_unwind(payload);
    }
}

fn drive_browse(fixture: &Fixture, env: &[(&str, String)], page: &str, endpoint: &str) {
    let connected = browse(
        env,
        &["firefox", "--url", &format!("ws://{endpoint}/session")],
    );
    assert!(connected.contains("Connected"), "{connected}");

    let tab = tab_id(&browse(env, &["navigate", page]));
    let tab_arg = tab.as_str();
    let evaluated = browse(env, &["eval", "document.title", "--tab", tab_arg]);
    assert!(evaluated.contains("Browse live"), "{evaluated}");

    assert_network_capture(env, tab_arg);

    browse(env, &["emulate", "--offline", "--tab", tab_arg]);
    assert_eq!(
        browse_eval(env, tab_arg, "fetch('/data.json').then(r => r.text())"),
        "\"offline\""
    );
    browse(env, &["emulate", "--offline", "false", "--tab", tab_arg]);
    assert_eq!(
        browse_eval(env, tab_arg, "fetch('/data.json').then(r => r.text())"),
        "\"online\""
    );

    let screenshot = browse_dir(fixture).join("shot.png");
    let printed = browse(
        env,
        &[
            "screenshot",
            "--tab",
            tab_arg,
            "--output",
            &screenshot.display().to_string(),
        ],
    );
    assert!(printed.contains("width"), "{printed}");
    assert!(
        std::fs::metadata(&screenshot).is_ok_and(|meta| meta.len() > 0),
        "browse wrote a screenshot"
    );

    // https://html.spec.whatwg.org/multipage/document-lifecycle.html#navigate-ua-inline — a refused connection must end the navigation instead of leaving the tab loading.
    let started = Instant::now();
    let refused = browse_failure(env, &["navigate", "http://127.0.0.1:1/", "--tab", tab_arg]);
    assert!(refused.contains("failed"), "{refused}");
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "a refused navigation fails fast, took {:?}",
        started.elapsed()
    );

    let closed = browse(env, &["tabs", "close", "--tab", tab_arg]);
    assert!(closed.contains(&tab), "{closed}");
}

struct Relay {
    state: PathBuf,
    port: String,
}

impl Relay {
    fn for_env(fixture: &Fixture, env: &[(&str, String)]) -> Self {
        let port = env
            .iter()
            .find_map(|(key, value)| (*key == "OPENCODE_BROWSER_PORT").then_some(value.clone()))
            .expect("the relay port");
        Self {
            state: browse_dir(fixture).join("state").join("browse"),
            port,
        }
    }

    fn stop(&self) {
        let path = self
            .state
            .join("relays")
            .join(&self.port)
            .join("relay.json");
        let Ok(text) = std::fs::read_to_string(path) else {
            return;
        };
        let Ok(state) = serde_json::from_str::<Value>(&text) else {
            return;
        };
        let Some(pid) = state["pid"].as_u64() else {
            return;
        };
        let pid = pid.to_string();
        if !is_relay(&pid) {
            return;
        }
        for signal in ["-TERM", "-KILL"] {
            if !Path::new(&format!("/proc/{pid}")).exists() {
                return;
            }
            let _ = Command::new("kill").arg(signal).arg(&pid).status();
            if wait_for_exit(&pid) {
                return;
            }
        }
    }
}

fn is_relay(pid: &str) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/cmdline"))
        .is_ok_and(|cmdline| cmdline.contains("browse\u{0}serve"))
}

fn wait_for_exit(pid: &str) -> bool {
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if !Path::new(&format!("/proc/{pid}")).exists() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    false
}

fn browse_eval(env: &[(&str, String)], tab: &str, script: &str) -> String {
    let script = format!("{script}.then(() => 'online').catch(() => 'offline')");
    let output = browse(env, &["eval", &script, "--tab", tab]);
    output
        .lines()
        .find(|line| line.trim_start().starts_with('"'))
        .unwrap_or(&output)
        .trim()
        .to_owned()
}

fn assert_network_capture(env: &[(&str, String)], tab: &str) {
    browse(env, &["network", tab, "start"]);
    let fetched = browse(
        env,
        &[
            "eval",
            "document.cookie = 'a=1'; Promise.all([fetch('/data.json').then(r => r.text()), \
             fetch('/upload', {method: 'POST', headers: {'Content-Type': 'application/x-www-form-urlencoded'}, \
             body: 'hello=world'}).then(r => r.text()), \
             new Promise(resolve => { \
             const image = new Image(); image.onload = resolve; image.onerror = resolve; \
             image.src = '/pixel.png'; })]).then(() => 'fetched')",
            "--tab",
            tab,
        ],
    );
    assert!(fetched.contains("fetched"), "{fetched}");
    let capture = json(&browse(env, &["network", tab, "stop"]));
    let exchanges = capture["exchanges"].as_array().expect("exchanges");
    let data = exchanges
        .iter()
        .find(|entry| {
            entry["request"]["url"]
                .as_str()
                .is_some_and(|url| url.ends_with("/data.json"))
        })
        .expect("the JSON fetch is captured");
    assert_eq!(
        data["response"]["body"]["text"], "{\"ok\":true}",
        "a streamed response body is collected: {data}"
    );
    // https://w3c.github.io/webdriver-bidi/#type-network-RequestData — the request events name the headers the network stack actually sends.
    let headers = data["request"]["headers"]
        .as_array()
        .expect("the captured request headers");
    let header = |name: &str| {
        headers
            .iter()
            .find(|entry| {
                entry["name"]
                    .as_str()
                    .is_some_and(|header| header.eq_ignore_ascii_case(name))
            })
            .and_then(|entry| entry["value"].as_str())
            .map(str::to_owned)
    };
    assert!(
        header("User-Agent").is_some_and(|value| value.contains("tinybrowser")),
        "the request carries the user agent it sends: {data}"
    );
    assert!(
        header("Accept").is_some(),
        "the request carries an accept header: {data}"
    );
    assert!(
        header("Cookie").is_some_and(|value| value.starts_with("a=")),
        "the request carries the cookie the page set: {data}"
    );
    let image = exchanges
        .iter()
        .find(|entry| {
            entry["request"]["url"]
                .as_str()
                .is_some_and(|url| url.ends_with("/pixel.png"))
        })
        .expect("the image is captured");
    assert_eq!(
        image["request"]["resourceType"], "Image",
        "the request destination names an image: {image}"
    );
    // https://w3c.github.io/webdriver-bidi/#command-network-getData — a request body is collected like a response body.
    let upload = exchanges
        .iter()
        .find(|entry| {
            entry["request"]["url"]
                .as_str()
                .is_some_and(|url| url.ends_with("/upload"))
        })
        .expect("the upload is captured");
    assert_eq!(
        upload["request"]["body"]["text"], "hello=world",
        "the request body is collected: {upload}"
    );
}
