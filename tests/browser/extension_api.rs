use std::time::Duration;

use serde_json::{Value, json};

use crate::extensions::{restart_daemon, write_extension_dir};
use crate::fixture::{
    Fixture, TestServer, attach, create_target, evaluate, load_page, ok, poll_until, request_target,
};

const LOAD: Duration = Duration::from_secs(10);
const PAGE: &[u8] = b"<!doctype html><title>page</title>";

struct Extension {
    fixture: Fixture,
    client: cdp::Client,
    id: String,
    session: String,
}

fn install(fixture: &Fixture, name: &str, files: &[(&str, &[u8])]) -> String {
    let root = fixture.data().join(name);
    let mut files = files.to_vec();
    files.push(("control.html", b"<!doctype html><title>control</title>"));
    write_extension_dir(&root, &files);
    let path = root.to_str().expect("utf8 path");
    let output = fixture.run_cli(&["extension", "install", "--path", path, "--grant-declared"]);
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout)
        .expect("utf8 id")
        .trim()
        .to_owned()
}

impl Extension {
    fn start(name: &str, files: &[(&str, &[u8])], arguments: &[&str]) -> Self {
        let mut fixture = Fixture::new(&format!("tinybrowser-extension-{name}"));
        let id = install(&fixture, name, files);
        fixture.spawn_daemon_args(arguments, &[]);
        fixture.wait_json();
        let mut client = fixture.connect();
        let session = open_control(&mut client, &id);
        Self {
            fixture,
            client,
            id,
            session,
        }
    }

    fn restart(&mut self) {
        restart_daemon(&mut self.fixture, &[], &[]);
        self.client = self.fixture.connect();
        self.session = open_control(&mut self.client, &self.id);
    }

    fn run(&mut self, expression: &str) -> Value {
        evaluate(&mut self.client, &self.session, expression)
    }

    fn error(&mut self, call: &str) -> Value {
        self.run(&format!("{call}.then(() => 'ok', error => error.message)"))
    }
}

fn open_control(client: &mut cdp::Client, id: &str) -> String {
    load_page(
        client,
        &format!("chrome-extension://{id}/control.html"),
        LOAD,
    )
}

const FRAMED: &str = "<!doctype html><title>framed</title>\
<iframe src=\"/child\"></iframe><iframe srcdoc=\"blank\"></iframe>\
<iframe src=\"data:text/html,<title>data</title>\"></iframe>";

// https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts#exclude-matches-and-globs
// https://developer.chrome.com/docs/extensions/reference/manifest/content-scripts#frames
#[test]
fn a_content_script_runs_only_in_the_frames_its_declaration_names() {
    let scripts = [
        ("host", r#""matches": ["http://*.site.test/*"]"#),
        ("path", r#""matches": ["*://*/section/*"]"#),
        (
            "excluded",
            r#""matches": ["*://*/*"], "exclude_matches": ["*://*/section/private*"]"#,
        ),
        (
            "glob",
            r#""matches": ["*://*/*"], "include_globs": ["*site.test*/???s/*"], "exclude_globs": ["*draft*"]"#,
        ),
        ("frames", r#""matches": ["*://*/*"], "all_frames": true"#),
        (
            "blank",
            r#""matches": ["*://*/*"], "all_frames": true, "match_about_blank": true"#,
        ),
        (
            "last",
            r#""matches": ["*://*/*"], "all_frames": true, "match_about_blank": true, "match_origin_as_fallback": true"#,
        ),
    ];
    let declared: Vec<String> = scripts
        .iter()
        .map(|(name, condition)| format!(r#"{{{condition}, "js": ["{name}.js"]}}"#))
        .collect();
    let manifest = format!(
        r#"{{"manifest_version": 3, "name": "Matching", "version": "1.0", "content_scripts": [{}]}}"#,
        declared.join(",")
    );
    let sources: Vec<(String, String)> = scripts
        .iter()
        .map(|(name, _)| {
            (
                format!("{name}.js"),
                format!(
                    "chrome.runtime.sendMessage('{name} ' + (location.protocol === 'http:' ? location.pathname : location.protocol));"
                ),
            )
        })
        .collect();
    let mut files: Vec<(&str, &[u8])> = vec![("manifest.json", manifest.as_bytes())];
    files.extend(
        sources
            .iter()
            .map(|(path, source)| (path.as_str(), source.as_bytes())),
    );
    let mut extension = Extension::start("matching", &files, &["--resolve", "*.test=127.0.0.1"]);
    extension.run(
        "globalThis.marks = [];\
         chrome.runtime.onMessage.addListener(message => void marks.push(message));",
    );
    let server = TestServer::start_with(|head| {
        if request_target(head) == Some("/child") {
            ok("text/html", PAGE)
        } else {
            ok("text/html", FRAMED.as_bytes())
        }
    });
    let port = server.address().port();
    let everywhere = [
        "blank /child",
        "blank about:",
        "frames /child",
        "last /child",
        "last about:",
        "last data:",
    ];
    for (host, path, own) in [
        (
            "www.site.test",
            "/arts/a",
            &["excluded", "glob", "host"] as &[&str],
        ),
        ("site.test", "/arts/draft", &["excluded", "host"]),
        ("notsite.test", "/art/a", &["excluded"]),
        ("other.test", "/section/a", &["excluded", "path"]),
        ("other.test", "/section/private", &["path"]),
    ] {
        let url = format!("http://{host}:{port}{path}");
        extension.run("marks.length = 0");
        load_page(&mut extension.client, &url, LOAD);
        let mut marks = poll_until("the last script in all four frames", || {
            let marks: Vec<String> = serde_json::from_value(extension.run("marks")).expect("marks");
            let finished = marks
                .iter()
                .filter(|mark| mark.starts_with("last "))
                .count();
            (finished == 4).then_some(marks)
        });
        marks.sort();
        let mut expected: Vec<String> = everywhere.iter().map(ToString::to_string).collect();
        expected.extend(
            own.iter()
                .chain(&["blank", "frames", "last"])
                .map(|name| format!("{name} {path}")),
        );
        expected.sort();
        assert_eq!(marks, expected, "{url}");
    }
}

// https://developer.chrome.com/docs/extensions/reference/api/storage
#[test]
fn storage_areas_keep_their_own_limits_lifetimes_and_audience() {
    let manifest = br#"{"manifest_version": 3, "name": "Storage", "version": "1.0",
        "permissions": ["storage"],
        "content_scripts": [{"matches": ["http://127.0.0.1/*"], "js": ["content.js"]}]}"#;
    let content = br"
        const read = area => chrome.storage[area].get('key').then(
          items => String(items.key), error => 'refused');
        Promise.all([read('local'), read('session')]).then(values => {
          document.documentElement.dataset.areas = values.join();
        });";
    let mut extension = Extension::start(
        "storage",
        &[("manifest.json", manifest), ("content.js", content)],
        &[],
    );
    assert_eq!(
        extension.run(
            r"(async () => {
              const seen = [];
              chrome.storage.onChanged.addListener((changes, area) =>
                seen.push([area, changes.key.oldValue ?? null, changes.key.newValue ?? null]));
              await chrome.storage.local.set({ key: 'local' });
              await chrome.storage.sync.set({ key: 'sync' });
              await chrome.storage.session.set({ key: 'session' });
              await chrome.storage.local.set({ key: 'again' });
              await chrome.storage.sync.remove('key');
              while (seen.length < 5) await new Promise(resolve => setTimeout(resolve, 10));
              return seen;
            })()"
        ),
        json!([
            ["local", null, "local"],
            ["sync", null, "sync"],
            ["session", null, "session"],
            ["local", "local", "again"],
            ["sync", "sync", null],
        ])
    );
    assert_eq!(
        extension.error("chrome.storage.sync.set({ big: 'x'.repeat(9000) })"),
        json!("QUOTA_BYTES_PER_ITEM quota exceeded")
    );
    assert_eq!(
        extension.run("chrome.storage.sync.get(null)"),
        json!({}),
        "a rejected write stores nothing"
    );
    assert_eq!(extension.run("chrome.storage.managed.get(null)"), json!({}));
    assert_ne!(
        extension.error("chrome.storage.managed.set({ key: 1 })"),
        json!("ok"),
        "managed storage is read-only"
    );

    let server = TestServer::start(vec![("/", ok("text/html", PAGE))], None);
    let page = load_page(
        &mut extension.client,
        &format!("http://{}/", server.address()),
        LOAD,
    );
    let areas = poll_until("the content script's reads", || {
        let areas = evaluate(
            &mut extension.client,
            &page,
            "document.documentElement.dataset.areas",
        );
        areas.is_string().then_some(areas)
    });
    assert_eq!(
        areas,
        json!("again,refused"),
        "the session area is closed to content scripts by default"
    );

    extension.run("chrome.storage.sync.set({ key: 'sync' })");
    extension.restart();
    assert_eq!(
        extension.run(
            "Promise.all(['local', 'sync', 'session'].map(area => \
               chrome.storage[area].get('key').then(items => items.key ?? null)))"
        ),
        json!(["again", "sync", null]),
        "only the session area ends with the browser"
    );
}

// https://developer.chrome.com/docs/extensions/reference/api/permissions
#[test]
fn an_optional_permission_needs_a_declaration_a_gesture_and_consent() {
    let manifest = br#"{"manifest_version": 3, "name": "Permissions", "version": "1.0",
        "permissions": ["storage"], "host_permissions": ["http://granted.test/*"],
        "optional_permissions": ["tabs"], "optional_host_permissions": ["http://optional.test/*"]}"#;
    let mut extension = Extension::start("permissions", &[("manifest.json", manifest)], &[]);
    let contains = |extension: &mut Extension, permissions: &str| {
        extension.run(&format!("chrome.permissions.contains({permissions})"))
    };
    let tabs = "{ permissions: ['tabs'] }";
    assert_eq!(
        extension.run("chrome.permissions.getAll()"),
        json!({"origins": ["http://granted.test/*"], "permissions": ["storage"]})
    );
    assert_eq!(contains(&mut extension, tabs), json!(false));
    assert_eq!(
        contains(&mut extension, "{ origins: ['http://granted.test/path'] }"),
        json!(true)
    );
    assert_eq!(
        contains(&mut extension, "{ origins: ['http://optional.test/*'] }"),
        json!(false)
    );
    assert_eq!(
        extension.error(&format!("chrome.permissions.request({tabs})")),
        json!("This function must be called during a user gesture.")
    );
    let with_gesture = |extension: &mut Extension, permissions: &str| {
        extension.run(&format!(
            "globalThis.answer = undefined;\
             document.onclick = () => chrome.permissions.request({permissions}).then(\
               granted => {{ answer = granted; }}, error => {{ answer = error.message; }});"
        ));
        for kind in ["mousePressed", "mouseReleased"] {
            extension
                .client
                .call(
                    "Input.dispatchMouseEvent",
                    &json!({"type": kind, "x": 5, "y": 5, "button": "left", "clickCount": 1}),
                    Some(&extension.session),
                )
                .expect("Input.dispatchMouseEvent");
        }
        poll_until("the answer to the request", || {
            let answer = extension.run("answer");
            (!answer.is_null()).then_some(answer)
        })
    };
    assert_eq!(
        with_gesture(&mut extension, "{ permissions: ['history'] }"),
        json!("Only permissions specified in the manifest may be requested.")
    );
    assert_eq!(
        with_gesture(&mut extension, tabs),
        json!(false),
        "nobody can consent in a headless daemon"
    );
    assert_eq!(contains(&mut extension, tabs), json!(false));
    for required in [
        "{ permissions: ['storage'] }",
        "{ origins: ['http://granted.test/*'] }",
    ] {
        assert_eq!(
            extension.error(&format!("chrome.permissions.remove({required})")),
            json!("You cannot remove required permissions."),
            "{required}"
        );
    }
}

// https://developer.chrome.com/docs/extensions/reference/api/i18n
#[test]
fn messages_resolve_substitutions_placeholders_and_reserved_names() {
    let manifest = br#"{"manifest_version": 3, "name": "__MSG_appName__", "version": "1.0",
        "default_locale": "en"}"#;
    let english = br#"{
        "appName": {"message": "English name"},
        "greeting": {"message": "Hello $1, open $URL$ ($$5)",
                     "placeholders": {"url": {"content": "$2"}}}}"#;
    let mut extension = Extension::start(
        "i18n",
        &[
            ("manifest.json", manifest),
            ("_locales/en/messages.json", english),
        ],
        &[],
    );
    let id = extension.id.clone();
    assert_eq!(
        extension.run(
            "[['appName'], ['greeting', ['Ada', 'https://a.test/']], ['GREETING', ['Ada']],\
              ['missing'], ['@@extension_id'], ['@@ui_locale']]\
               .map(call => chrome.i18n.getMessage(...call))"
        ),
        json!([
            "English name",
            "Hello Ada, open https://a.test/ ($5)",
            "Hello Ada, open  ($5)",
            "",
            id,
            "en_US",
        ])
    );
}

// https://developer.chrome.com/docs/extensions/develop/concepts/messaging#port-lifetime
#[test]
fn a_port_carries_messages_both_ways_until_its_tab_closes() {
    let manifest = br#"{"manifest_version": 3, "name": "Ports", "version": "1.0",
        "content_scripts": [{"matches": ["http://127.0.0.1/start"], "js": ["content.js"]}]}"#;
    let content = br"
        const port = chrome.runtime.connect({ name: 'channel' });
        port.onMessage.addListener(message => {
          document.documentElement.dataset.answer = JSON.stringify(message);
        });
        port.postMessage({ hello: [1, 'two', null] });";
    let mut extension = Extension::start(
        "ports",
        &[("manifest.json", manifest), ("content.js", content)],
        &[],
    );
    extension.run(
        "globalThis.log = [];\
         chrome.runtime.onConnect.addListener(port => {\
           log.push(['connect', port.name, port.sender.url, port.sender.frameId]);\
           port.onMessage.addListener(message => {\
             log.push(['message', message]);\
             port.postMessage({ echo: message.hello });\
           });\
           port.onDisconnect.addListener(() => log.push(['disconnect']));\
         });",
    );
    let server = TestServer::start(vec![("/start", ok("text/html", PAGE))], None);
    let start = format!("http://{}/start", server.address());
    let target = create_target(&mut extension.client, &start);
    let page = attach(&mut extension.client, &target);
    let answer = poll_until("the echo", || {
        let answer = evaluate(
            &mut extension.client,
            &page,
            "document.documentElement.dataset.answer",
        );
        answer.is_string().then_some(answer)
    });
    assert_eq!(answer, json!(r#"{"echo":[1,"two",null]}"#));
    let opened = json!([
        ["connect", "channel", start, 0],
        ["message", {"hello": [1, "two", null]}],
    ]);
    assert_eq!(extension.run("log"), opened);

    extension
        .client
        .call("Target.closeTarget", &json!({"targetId": target}), None)
        .expect("Target.closeTarget");
    let closed = poll_until("the page's port to disconnect", || {
        let log = extension.run("log.slice(2)");
        (log != json!([])).then_some(log)
    });
    assert_eq!(closed, json!([["disconnect"]]));
}

// https://developer.chrome.com/docs/extensions/reference/api/scripting#method-registerContentScripts
#[test]
fn a_bad_registered_script_names_its_fault_and_registers_nothing() {
    let manifest = br#"{"manifest_version": 3, "name": "Register", "version": "1.0",
        "permissions": ["scripting"], "host_permissions": ["<all_urls>"]}"#;
    let mut extension = Extension::start(
        "register",
        &[("manifest.json", manifest), ("a.js", b"")],
        &[],
    );
    for (script, message) in [
        (
            "{ matches: ['invalid**match////'] }",
            "Script with ID 's' has invalid value for matches[0]: Missing scheme separator.",
        ),
        (
            "{ matches: ['*://a.test/*'], excludeMatches: ['chrome://newtab/'] }",
            "Script with ID 's' has invalid value for exclude_matches[0]: Invalid scheme.",
        ),
        (
            "{ matches: ['https://a.test/path'], matchOriginAsFallback: true }",
            "The path component for scripts with 'match_origin_as_fallback' must be '*'.",
        ),
    ] {
        assert_eq!(
            extension.error(&format!(
                "chrome.scripting.registerContentScripts([\
                   {{ id: 'good', js: ['a.js'], matches: ['*://a.test/*'] }},\
                   Object.assign({{ id: 's', js: ['a.js'] }}, {script}),\
                 ])"
            )),
            json!(message)
        );
        assert_eq!(
            extension.run("chrome.scripting.getRegisteredContentScripts()"),
            json!([]),
            "{script}"
        );
    }
}
