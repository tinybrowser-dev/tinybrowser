use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

use crate::fixture::{
    Fixture, Response, TestServer, attach_target, bidi_runtime, create_target, ok, poll_until,
    read_request_head, server, start_daemon,
};
use crate::webdriver::{Bidi, start};

const BODY: &[u8] = b"downloaded body";

fn attachment() -> Response {
    ok("text/plain", BODY).header("Content-Disposition", "attachment; filename=\"report.txt\"")
}

fn download_folder(prefix: &str) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("time")
        .as_nanos();
    std::env::temp_dir().join(format!("tinybrowser-{prefix}-{stamp}"))
}

async fn save_into(bidi: &mut Bidi, folder: &Path) {
    bidi.ok(
        "browser.setDownloadBehavior",
        json!({
            "downloadBehavior": {
                "type": "allowed",
                "destinationFolder": folder.to_string_lossy().into_owned(),
            },
        }),
    )
    .await;
}

async fn subscribe(bidi: &mut Bidi) {
    bidi.subscribe(&[
        "browsingContext.downloadWillBegin",
        "browsingContext.downloadEnd",
    ])
    .await;
}

async fn download_events(bidi: &mut Bidi) -> Vec<(String, Value)> {
    bidi.events(
        &[
            "browsingContext.downloadWillBegin",
            "browsingContext.downloadEnd",
        ],
        Duration::from_secs(5),
    )
    .await
}

fn split(events: &[(String, Value)]) -> (Vec<&Value>, Vec<&Value>) {
    (
        events
            .iter()
            .filter(|(method, _)| method == "browsingContext.downloadWillBegin")
            .map(|(_, params)| params)
            .collect(),
        events
            .iter()
            .filter(|(method, _)| method == "browsingContext.downloadEnd")
            .map(|(_, params)| params)
            .collect(),
    )
}

// https://w3c.github.io/webdriver-bidi/#command-browser-setDownloadBehavior
// https://w3c.github.io/webdriver-bidi/#event-browsingContext-downloadWillBegin
#[test]
fn a_content_disposition_attachment_downloads_and_reports_both_events() {
    let server = TestServer::start(vec![("/attachment", attachment())], None);
    let (addr, _fixture) = start(Vec::new());
    let folder = download_folder("bidi-download");

    bidi_runtime().block_on(async {
        let mut bidi = Bidi::connect(&addr).await;
        save_into(&mut bidi, &folder).await;
        subscribe(&mut bidi).await;
        let context = bidi.context().await;
        bidi.navigate(&context, &format!("http://{}/attachment", server.address()))
            .await;
        let events = download_events(&mut bidi).await;
        let (begin, end) = split(&events);
        assert_eq!(begin.len(), 1, "{events:?}");
        assert_eq!(end.len(), 1, "{events:?}");
        let begin = begin[0];
        let end = end[0];
        assert_eq!(begin["suggestedFilename"], json!("report.txt"));
        assert_eq!(begin["context"], json!(context));
        assert!(begin["navigation"].is_string(), "{begin}");
        assert_eq!(end["download"], begin["download"]);
        assert_eq!(end["status"], json!("complete"), "{end}");
        let filepath = end["filepath"].as_str().expect("filepath");
        assert!(filepath.ends_with("report.txt"), "{filepath}");
        assert_eq!(std::fs::read(filepath).expect("saved file"), BODY);
        assert_eq!(std::fs::read_dir(&folder).expect("folder").count(), 1);
    });

    let _ = std::fs::remove_dir_all(&folder);
}

// https://html.spec.whatwg.org/multipage/browsers.html#sandboxed-downloads-browsing-context-flag
#[test]
fn a_sandboxed_frame_without_allow_downloads_cannot_download() {
    let page = b"<!doctype html><iframe sandbox src=\"/attachment\"></iframe>\
        <iframe sandbox=\"allow-downloads\" src=\"/attachment\"></iframe>";
    let server = TestServer::start(
        vec![
            ("/page", ok("text/html", page)),
            ("/attachment", attachment()),
        ],
        None,
    );
    let (addr, _fixture) = start(Vec::new());
    let folder = download_folder("bidi-download-sandboxed");

    bidi_runtime().block_on(async {
        let mut bidi = Bidi::connect(&addr).await;
        save_into(&mut bidi, &folder).await;
        subscribe(&mut bidi).await;
        let context = bidi.context().await;
        bidi.ok(
            "browsingContext.navigate",
            json!({
                "context": context,
                "url": format!("http://{}/page", server.address()),
                "wait": "none",
            }),
        )
        .await;
        let events = download_events(&mut bidi).await;
        let (begin, end) = split(&events);
        assert_eq!(
            begin.len(),
            1,
            "only the allow-downloads frame downloads: {events:?}"
        );
        assert_eq!(end.len(), 1, "{events:?}");
        assert_eq!(end[0]["status"], json!("complete"), "{end:?}");
        assert_eq!(std::fs::read_dir(&folder).expect("folder").count(), 1);
    });

    let _ = std::fs::remove_dir_all(&folder);
}

const FIRST_HALF: &[u8] = b"first half, ";
const SECOND_HALF: &[u8] = b"second half";

struct SlowDownload {
    address: std::net::SocketAddr,
    finish: mpsc::Sender<()>,
}

impl SlowDownload {
    fn start() -> Self {
        let (listener, address) = server();
        let (finish, finished) = mpsc::channel();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("download request");
            stream
                .set_read_timeout(Some(Duration::from_millis(100)))
                .expect("read timeout");
            read_request_head(&mut stream).expect("request head");
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Disposition: attachment; filename=slow.txt\r\n\
                 Content-Length: {}\r\n\r\n",
                FIRST_HALF.len() + SECOND_HALF.len()
            )
            .expect("head");
            stream.write_all(FIRST_HALF).expect("first half");
            if finished.recv().is_ok() {
                stream.write_all(SECOND_HALF).expect("second half");
            }
        });
        Self { address, finish }
    }

    fn url(&self) -> String {
        format!("http://{}/slow", self.address)
    }
}

// https://w3c.github.io/webdriver-bidi/#event-browsingContext-downloadEnd
#[test]
fn a_download_outlives_the_tab_that_started_it() {
    let slow = SlowDownload::start();
    let (addr, _fixture) = start(Vec::new());
    let folder = download_folder("bidi-download-closed-tab");

    bidi_runtime().block_on(async {
        let mut bidi = Bidi::connect(&addr).await;
        save_into(&mut bidi, &folder).await;
        subscribe(&mut bidi).await;
        let context = bidi
            .ok("browsingContext.create", json!({"type": "tab"}))
            .await["context"]
            .as_str()
            .expect("context")
            .to_owned();
        bidi.navigate(&context, &slow.url()).await;
        let begin = bidi.event("browsingContext.downloadWillBegin").await;
        bidi.ok("browsingContext.close", json!({"context": context}))
            .await;
        slow.finish.send(()).expect("finish the body");
        let end = bidi.event("browsingContext.downloadEnd").await;
        assert_eq!(end["status"], json!("complete"), "{end}");
        assert_eq!(end["download"], begin["download"]);
        assert_eq!(end["navigation"], begin["navigation"]);
        assert_eq!(end["context"], json!(context));
        let saved = std::fs::read(end["filepath"].as_str().expect("filepath")).expect("saved");
        assert_eq!(saved, [FIRST_HALF, SECOND_HALF].concat());
    });

    let _ = std::fs::remove_dir_all(&folder);
}

// https://html.spec.whatwg.org/multipage/document-sequences.html#the-rules-for-choosing-a-navigable
#[test]
fn a_new_tab_that_only_downloads_closes_and_reports_on_its_opener() {
    let page = b"<!doctype html><a id=link target=_blank href=\"/attachment\">save</a>";
    let server = TestServer::start(
        vec![
            ("/page", ok("text/html", page)),
            ("/attachment", attachment()),
        ],
        None,
    );
    let (addr, _fixture) = start(Vec::new());
    let folder = download_folder("bidi-download-new-tab");

    bidi_runtime().block_on(async {
        let mut bidi = Bidi::connect(&addr).await;
        save_into(&mut bidi, &folder).await;
        subscribe(&mut bidi).await;
        bidi.subscribe(&[
            "browsingContext.contextCreated",
            "browsingContext.contextDestroyed",
            "browsingContext.navigationStarted",
        ])
        .await;
        let context = bidi.context().await;
        bidi.navigate(&context, &format!("http://{}/page", server.address()))
            .await;
        let _existing = bidi.event("browsingContext.contextCreated").await;
        bidi.ok(
            "script.evaluate",
            json!({
                "expression": "link.click()",
                "target": {"context": context},
                "awaitPromise": false,
                "userActivation": true,
            }),
        )
        .await;
        let created = bidi.event("browsingContext.contextCreated").await;
        let begin = bidi.event("browsingContext.downloadWillBegin").await;
        assert_eq!(begin["context"], json!(context), "{begin}");
        let mut started = bidi.event("browsingContext.navigationStarted").await;
        while started["context"] != json!(context) || started["url"] != begin["url"] {
            started = bidi.event("browsingContext.navigationStarted").await;
        }
        assert_eq!(started["navigation"], begin["navigation"], "{started}");
        let end = bidi.event("browsingContext.downloadEnd").await;
        assert_eq!(end["status"], json!("complete"), "{end}");
        let destroyed = bidi.event("browsingContext.contextDestroyed").await;
        assert_eq!(destroyed["context"], created["context"]);
    });

    let _ = std::fs::remove_dir_all(&folder);
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#populating-a-session-history-entry
#[test]
fn a_page_started_navigation_downloads_whatever_its_status_and_site() {
    let page = b"<!doctype html><a id=missing href=\"/missing\">missing</a><a id=other>other</a>\
        <script>other.href = `http://localhost:${location.port}/attachment`</script>";
    let server = TestServer::start(
        vec![
            ("/page", ok("text/html", page)),
            ("/attachment", attachment()),
            ("/missing", attachment().status(404, "Not Found")),
        ],
        None,
    );
    let (addr, _fixture) = start(Vec::new());
    let folder = download_folder("bidi-download-page-started");

    bidi_runtime().block_on(async {
        let mut bidi = Bidi::connect(&addr).await;
        save_into(&mut bidi, &folder).await;
        subscribe(&mut bidi).await;
        let context = bidi.context().await;
        let page_url = format!("http://{}/page", server.address());
        bidi.navigate(&context, &page_url).await;
        for (link, status) in [("missing", "canceled"), ("other", "complete")] {
            bidi.ok(
                "script.evaluate",
                json!({
                    "expression": format!("{link}.click()"),
                    "target": {"context": context},
                    "awaitPromise": false,
                }),
            )
            .await;
            let begin = bidi.event("browsingContext.downloadWillBegin").await;
            assert_eq!(begin["context"], json!(context), "{begin}");
            assert!(begin["navigation"].is_string(), "{begin}");
            let end = bidi.event("browsingContext.downloadEnd").await;
            assert_eq!(end["status"], json!(status), "{end}");
        }
        let tree = bidi.ok("browsingContext.getTree", json!({})).await;
        assert_eq!(
            tree["contexts"][0]["url"],
            json!(page_url),
            "a download keeps the document"
        );
    });

    let _ = std::fs::remove_dir_all(&folder);
}

fn cdp_event(client: &mut cdp::Client, method: &str) -> Value {
    poll_until(method, || {
        match client
            .read_event(Duration::from_millis(100))
            .expect("read event")
        {
            cdp::ClientEvent::Event(event) if event["method"] == json!(method) => {
                Some(event["params"].clone())
            }
            cdp::ClientEvent::Event(_) | cdp::ClientEvent::Idle => None,
            cdp::ClientEvent::Closed => panic!("cdp connection closed"),
        }
    })
}

// https://chromedevtools.github.io/devtools-protocol/tot/Browser/#method-setDownloadBehavior
// https://chromedevtools.github.io/devtools-protocol/tot/Browser/#event-downloadProgress
// https://chromedevtools.github.io/devtools-protocol/tot/Browser/#method-cancelDownload
#[test]
fn cdp_names_reports_and_cancels_downloads() {
    let folder = download_folder("cdp-download-events");
    let mut fixture = Fixture::new("tinybrowser-cdp-download-events");
    fixture.spawn_daemon();
    let _ = fixture.wait_json();
    let mut client = fixture.connect();
    client
        .call(
            "Browser.setDownloadBehavior",
            &json!({
                "behavior": "allowAndName",
                "downloadPath": folder.to_string_lossy(),
                "eventsEnabled": true,
            }),
            None,
        )
        .expect("behavior");
    let target = create_target(&mut client, "about:blank");
    let session = attach_target(&mut client, &target);

    let slow = SlowDownload::start();
    let reply = client
        .call("Page.navigate", &json!({"url": slow.url()}), Some(&session))
        .expect("navigate");
    assert_eq!(reply["isDownload"], json!(true), "{reply}");
    let begin = cdp_event(&mut client, "Browser.downloadWillBegin");
    assert_eq!(begin["frameId"], json!(target));
    assert_eq!(begin["suggestedFilename"], json!("slow.txt"));
    slow.finish.send(()).expect("finish the body");
    let done = cdp_event(&mut client, "Browser.downloadProgress");
    assert_eq!(done["guid"], begin["guid"]);
    assert_eq!(done["state"], json!("completed"), "{done}");
    assert_eq!(done["receivedBytes"], json!(23.0));
    assert_eq!(done["totalBytes"], json!(23.0));
    let saved = folder.join(begin["guid"].as_str().expect("guid"));
    assert_eq!(
        std::fs::read(&saved).expect("a file named by its guid"),
        [FIRST_HALF, SECOND_HALF].concat()
    );
    std::fs::remove_file(saved).expect("remove");

    let slow = SlowDownload::start();
    client
        .call("Page.navigate", &json!({"url": slow.url()}), Some(&session))
        .expect("navigate");
    let begin = cdp_event(&mut client, "Browser.downloadWillBegin");
    client
        .call(
            "Browser.cancelDownload",
            &json!({"guid": begin["guid"]}),
            None,
        )
        .expect("cancel");
    let canceled = cdp_event(&mut client, "Browser.downloadProgress");
    assert_eq!(canceled["guid"], begin["guid"]);
    assert_eq!(canceled["state"], json!("canceled"), "{canceled}");
    assert_eq!(
        std::fs::read_dir(&folder).expect("folder").count(),
        0,
        "a canceled download leaves no partial file"
    );
    assert!(
        client
            .call(
                "Browser.cancelDownload",
                &json!({"guid": begin["guid"]}),
                None,
            )
            .is_err(),
        "a finished download cannot be canceled"
    );
    let _ = std::fs::remove_dir_all(&folder);
}

// https://html.spec.whatwg.org/multipage/links.html#handle-as-a-download
// https://www.rfc-editor.org/rfc/rfc6266#section-4.3
#[test]
fn a_server_chosen_name_stays_in_the_folder_and_replaces_nothing() {
    let names = [
        (
            "/up",
            "attachment; filename=\"../../escaped.txt\"",
            "_.._escaped.txt",
        ),
        ("/dots", "attachment; filename=\"..\"", "download"),
        (
            "/absolute",
            "attachment; filename=\"/etc/passwd\"",
            "_etc_passwd",
        ),
        (
            "/extended",
            "attachment; filename=\"plain.txt\"; filename*=UTF-8''na%C3%AFve%2F..%2Fname.txt",
            "na\u{ef}ve_.._name.txt",
        ),
        ("/report%20one.pdf", "attachment", "report one.pdf"),
    ];
    let server = TestServer::start(
        names
            .iter()
            .map(|(path, disposition, _)| {
                (
                    *path,
                    ok("text/plain", path.as_bytes()).header("Content-Disposition", disposition),
                )
            })
            .collect(),
        None,
    );
    let root = download_folder("download-names");
    let folder = root.join("inner/folder");
    std::fs::create_dir_all(&folder).expect("download folder");
    let (_fixture, mut client) = start_daemon("tinybrowser-download-names", &[]);
    client
        .call(
            "Browser.setDownloadBehavior",
            &json!({
                "behavior": "allow",
                "downloadPath": folder.to_string_lossy(),
                "eventsEnabled": true,
            }),
            None,
        )
        .expect("behavior");
    let target = create_target(&mut client, "about:blank");
    let session = attach_target(&mut client, &target);
    let mut download = |path: &str| {
        let url = format!("http://{}{path}", server.address());
        client
            .call("Page.navigate", &json!({"url": url}), Some(&session))
            .expect("navigate");
        let begin = cdp_event(&mut client, "Browser.downloadWillBegin");
        let done = cdp_event(&mut client, "Browser.downloadProgress");
        assert_eq!(done["state"], json!("completed"), "{path}: {done}");
        begin["suggestedFilename"].clone()
    };
    for (path, disposition, saved) in names {
        assert_eq!(download(path), json!(saved), "{disposition}");
        assert_eq!(
            std::fs::read(folder.join(saved)).unwrap_or_else(|error| panic!("{saved}: {error}")),
            path.as_bytes(),
            "{disposition}"
        );
    }
    let first = folder.join("report one.pdf");
    std::fs::write(&first, b"kept").expect("overwrite the first copy");
    download("/report%20one.pdf");
    assert_eq!(std::fs::read(&first).expect("the first copy"), b"kept");
    assert_eq!(
        std::fs::read_dir(&folder).expect("folder").count(),
        names.len() + 1,
        "the second copy gets its own name"
    );
    assert_eq!(
        std::fs::read_dir(&root).expect("root").count(),
        1,
        "nothing is written outside the folder"
    );
    let _ = std::fs::remove_dir_all(&root);
}
