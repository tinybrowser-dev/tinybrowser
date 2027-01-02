use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};

use crate::extensions::restart_daemon;
use crate::fixture::{
    Fixture, TestServer, attach, create_target, evaluate, load_page, ok, open_browser_context,
    poll_until, start_daemon,
};

const LOAD: Duration = Duration::from_secs(10);
const RESOLVE_TEST_HOSTS: &[&str] = &["--resolve", "*.test=127.0.0.1"];

fn padded(source: &str) -> Vec<u8> {
    format!("{source}\n/*{}*/", " ".repeat(8192)).into_bytes()
}

fn script(source: &str) -> crate::fixture::Response {
    ok("text/javascript", &padded(source))
}

fn page(body: &str) -> crate::fixture::Response {
    ok("text/html", format!("<!doctype html>{body}").as_bytes())
}

fn saved_scripts(fixture: &Fixture) -> Vec<PathBuf> {
    fn collect(dir: &Path, files: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).into_iter().flatten() {
            let path = entry.expect("directory entry").path();
            if path.is_dir() {
                collect(&path, files);
            } else if path.file_name().is_some_and(|name| name != "unfinished") {
                files.push(path);
            }
        }
    }
    let mut files = Vec::new();
    collect(
        &fixture
            .data()
            .join("tinybrowser/profiles/default/script-cache"),
        &mut files,
    );
    files.sort();
    files
}

fn wait_for_saved_scripts(fixture: &Fixture, count: usize) -> Vec<PathBuf> {
    poll_until(&format!("{count} saved scripts"), || {
        Some(saved_scripts(fixture)).filter(|files| files.len() == count)
    })
}

fn swap(first: &Path, second: &Path) {
    let (a, b) = (
        std::fs::read(first).expect("first entry"),
        std::fs::read(second).expect("second entry"),
    );
    std::fs::write(first, b).expect("write the first entry");
    std::fs::write(second, a).expect("write the second entry");
}

fn result_of(client: &mut cdp::Client, url: &str) -> Value {
    let session = load_page(client, url, LOAD);
    evaluate(client, &session, "self.result")
}

fn one_or_two() -> TestServer {
    TestServer::start(
        vec![
            ("/one", page("<script src=/one.js></script>")),
            ("/two", page("<script src=/two.js></script>")),
            ("/one.js", script("self.result = (() => 'one')()")),
            ("/two.js", script("self.result = (() => 'two')()")),
        ],
        None,
    )
}

// https://html.spec.whatwg.org/multipage/webappapis.html#creating-a-classic-script
// https://tc39.es/ecma262/#sec-function.prototype.tostring
#[test]
fn saved_scripts_run_like_new_ones_in_every_environment() {
    let server = TestServer::start(
        vec![
            (
                "/",
                page(
                    "<script>self.results = {}</script><script src=/classic.js></script>\
                     <script type=module src=/module.js></script>",
                ),
            ),
            (
                "/classic.js",
                script(
                    "// \u{3c0}\nfunction named(x) { return x + 1 }\n\
                     results.source = named.toString();\n\
                     results.tag = (strings => [Object.isFrozen(strings), strings.raw[0]])`\\n`;\n\
                     results.sloppy = (function () { return this === self })();\n\
                     self.onerror = (message, url, line, column) => {\n\
                       results.error = [message, new URL(url).pathname, line, column] };\n\
                     class Counter { #count = 0; next() { return ++this.#count } }\n\
                     const counter = new Counter(); counter.next(); results.count = counter.next();\n\
                     setTimeout(() => { throw new Error('late') })",
                ),
            ),
            (
                "/module.js",
                script(
                    "import data from '/data.json' with { type: 'json' };\n\
                     import { value } from '/dependency.js';\n\
                     const answer = await new Promise(resolve => {\n\
                       new Worker('/worker.js').onmessage = event => resolve(event.data) });\n\
                     results.module = [data, value, new URL(import.meta.url).pathname, answer];",
                ),
            ),
            ("/data.json", ok("application/json", b"{\"a\":1}")),
            (
                "/dependency.js",
                script("export const value = 'dependency'"),
            ),
            ("/worker.js", script("postMessage(self.constructor.name)")),
        ],
        None,
    );
    let url = format!("http://{}/", server.address());
    let (mut fixture, mut client) = start_daemon("tinybrowser-script-cache-environments", &[]);
    let expected = json!({
        "source": "function named(x) { return x + 1 }",
        "tag": [true, "\\n"],
        "sloppy": true,
        "error": ["Uncaught Error: late", "/classic.js", 10, 30],
        "count": 2,
        "module": [{"a": 1}, "dependency", "/module.js", "DedicatedWorkerGlobalScope"],
    });
    let results = |client: &mut cdp::Client| {
        let session = load_page(client, &url, LOAD);
        poll_until("the scripts to run", || {
            let results = evaluate(client, &session, "results");
            (results["module"].is_array() && results["error"].is_array()).then_some(results)
        })
    };
    assert_eq!(results(&mut client), expected, "compiled");
    let saved = wait_for_saved_scripts(&fixture, 4);
    assert_eq!(results(&mut client), expected, "loaded in the same browser");
    restart_daemon(&mut fixture, &[], &[]);
    let mut client = fixture.connect();
    assert_eq!(results(&mut client), expected, "loaded in a new browser");
    assert_eq!(saved_scripts(&fixture), saved);
}

// https://chromium.googlesource.com/chromium/src/+/main/docs/process_model_and_site_isolation.md#process-locks
#[test]
fn saved_scripts_are_private_to_one_site() {
    let server = one_or_two();
    let port = server.address().port();
    let (fixture, mut client) = start_daemon("tinybrowser-script-cache-sites", RESOLVE_TEST_HOSTS);
    let url = |host: &str, path: &str| format!("http://{host}:{port}/{path}");
    assert_eq!(result_of(&mut client, &url("a.site.test", "one")), "one");
    assert_eq!(result_of(&mut client, &url("a.site.test", "two")), "two");
    let saved = wait_for_saved_scripts(&fixture, 2);
    swap(&saved[0], &saved[1]);
    assert_eq!(
        result_of(&mut client, &url("b.site.test", "one")),
        "two",
        "another origin of the site runs the saved bytecode"
    );
    assert_eq!(
        result_of(&mut client, &url("a.other.test", "one")),
        "one",
        "another site compiles the script itself"
    );
    assert_eq!(
        wait_for_saved_scripts(&fixture, 3)
            .iter()
            .filter(|file| saved.contains(file))
            .count(),
        2
    );
    let (_context, session) = open_browser_context(&mut client);
    crate::fixture::navigate(&mut client, &session, &url("a.site.test", "one"), LOAD);
    assert_eq!(
        evaluate(&mut client, &session, "self.result"),
        "one",
        "another profile compiles the script itself"
    );
    assert_eq!(saved_scripts(&fixture).len(), 3);
}

#[test]
fn a_damaged_saved_script_is_compiled_again() {
    let server = one_or_two();
    let url = format!("http://{}/one", server.address());
    let (fixture, mut client) = start_daemon("tinybrowser-script-cache-damage", &[]);
    assert_eq!(result_of(&mut client, &url), "one");
    let saved = wait_for_saved_scripts(&fixture, 1);
    let intact = std::fs::read(&saved[0]).expect("saved script");
    let mut flipped = intact.clone();
    *flipped.last_mut().expect("bytecode") ^= 1;
    for damaged in [flipped, intact[..intact.len() / 2].to_vec(), Vec::new()] {
        std::fs::write(&saved[0], damaged).expect("damage the entry");
        assert_eq!(result_of(&mut client, &url), "one");
        poll_until("the entry to be repaired", || {
            (std::fs::read(&saved[0]).ok()? == intact).then_some(())
        });
    }
}

// https://w3c.github.io/webappsec-clear-site-data/#clear-cache
// https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-clearBrowserCache
#[test]
fn clearing_the_cache_removes_saved_scripts() {
    let server = TestServer::start(
        vec![
            ("/one", page("<script src=/one.js></script>")),
            ("/one.js", script("self.result = 'one'")),
            ("/clear", page("").header("Clear-Site-Data", "\"cache\"")),
        ],
        None,
    );
    let port = server.address().port();
    let (fixture, mut client) = start_daemon("tinybrowser-script-cache-clear", RESOLVE_TEST_HOSTS);
    for host in ["localhost", "a.site.test"] {
        assert_eq!(
            result_of(&mut client, &format!("http://{host}:{port}/one")),
            "one"
        );
    }
    let saved = wait_for_saved_scripts(&fixture, 2);
    load_page(&mut client, &format!("http://localhost:{port}/clear"), LOAD);
    let kept = wait_for_saved_scripts(&fixture, 1);
    assert!(saved.contains(&kept[0]), "the other site keeps its scripts");
    let target = create_target(&mut client, "about:blank");
    let session = attach(&mut client, &target);
    client
        .call("Network.clearBrowserCache", &json!({}), Some(&session))
        .expect("Network.clearBrowserCache");
    wait_for_saved_scripts(&fixture, 0);
}
