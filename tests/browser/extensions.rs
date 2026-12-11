use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use browser::{
    Browser, BrowserConfig, BrowserOptions, ExtensionInstallSource, FontConfig, GrantedPermissions,
    InstallLifetime, NativeOptions, ProcessCarrier, ProcessCarrierOptions, Profile,
    ProfilePersistence, RendererSandbox, TransportConfig,
};
use extensions::{ExtensionId, FileMap, MatchPattern, PackagePath, Permission, UnpackedRootPath};
use logging::Level;
use serde_json::json;

use crate::fixture::{Fixture, PIXEL, TestServer, attach, evaluate, load_page, ok, request_header};

const ROOT: &str = "/tmp/tinybrowser-e2e-extension";

fn insert(files: &mut FileMap, path: &str, bytes: &[u8]) {
    files
        .insert(
            PackagePath::parse(path).expect("package path"),
            bytes.to_vec(),
        )
        .expect("unique path");
}

fn fixture_files() -> FileMap {
    let mut files = FileMap::new();
    insert(
        &mut files,
        "manifest.json",
        br#"{"manifest_version": 3, "name": "Fixture Extension", "version": "1.0",
            "web_accessible_resources": [{"resources": ["shared.js"], "matches": ["http://127.0.0.1/*"]}]}"#,
    );
    insert(
        &mut files,
        "page.html",
        b"<!doctype html><title>Fixture page</title><script src=\"page.js\"></script>",
    );
    insert(
        &mut files,
        "page.js",
        b"document.documentElement.dataset.loaded = 'yes';",
    );
    insert(&mut files, "shared.js", b"globalThis.shared = 'shared';");
    files
}

// https://w3c.github.io/webdriver-bidi/#command-webExtension-install
fn install(fixture: &Fixture) -> ExtensionId {
    install_with(fixture, fixture_files(), GrantedPermissions::none())
}

fn install_with(fixture: &Fixture, files: FileMap, granted: GrantedPermissions) -> ExtensionId {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    let id = runtime.block_on(async {
        let browser = Browser::new(BrowserOptions {
            config: BrowserConfig {
                profile: Profile::default_named(),
                ..BrowserConfig::default()
            },
            persistence: ProfilePersistence::File {
                data_home: fixture.data().to_path_buf(),
            },
            transport: TransportConfig::Native(NativeOptions::default()),
            carrier: Arc::new(ProcessCarrier::new(ProcessCarrierOptions {
                sandbox: RendererSandbox::Disabled,
                process_limit: 1,
                fonts: FontConfig::default(),
                env: Vec::new(),
                log_level: Level::Info,
            })),
            permission_request: None,
            extension_test: false,
        })
        .expect("browser");
        let source = ExtensionInstallSource::UnpackedFiles {
            root_path_for_id: UnpackedRootPath::new(ROOT.into()).expect("root"),
            files,
        };
        let id = browser
            .handle()
            .install_extension(source, granted, InstallLifetime::Persistent)
            .await
            .expect("install");
        browser.close().await.expect("close");
        id
    });
    drop(runtime);
    id
}

fn api_files() -> FileMap {
    let mut files = FileMap::new();
    insert(
        &mut files,
        "manifest.json",
        br#"{"manifest_version": 3, "name": "Api Extension", "version": "1.2.3",
            "default_locale": "en",
            "permissions": ["storage", "alarms"],
            "optional_permissions": ["tabs"],
            "options_page": "options.html"}"#,
    );
    insert(
        &mut files,
        "_locales/en/messages.json",
        br#"{"greeting": {"message": "Hello $1"}, "plain": {"message": "Plain"}}"#,
    );
    insert(
        &mut files,
        "receiver.html",
        b"<!doctype html><title>Receiver</title><script src=\"receiver.js\"></script>",
    );
    insert(&mut files, "receiver.js", RECEIVER_SCRIPT.as_bytes());
    insert(
        &mut files,
        "sender.html",
        b"<!doctype html><title>Sender</title>",
    );
    insert(
        &mut files,
        "options.html",
        b"<!doctype html><title>Options</title>",
    );
    files
}

const RECEIVER_SCRIPT: &str = r"chrome.runtime.onMessage.addListener((message, sender, sendResponse) => {
  sendResponse({echo: message.value, path: location.pathname, from: sender.id});
  return true;
});
globalThis.__storageChanges = [];
chrome.storage.onChanged.addListener((changes, area) => {
  globalThis.__storageChanges.push({area, changes});
});";

const SENDER_STATE_SCRIPT: &str = r"(async () => {
  const manifest = chrome.runtime.getManifest();
  await new Promise((resolve, reject) => {
    chrome.storage.local.set({greeting: 'hello'}, () => {
      if (chrome.runtime.lastError !== undefined) {
        reject(new Error(chrome.runtime.lastError.message));
        return;
      }
      resolve();
    });
  });
  const local = await chrome.storage.local.get('greeting');
  const bytes = await chrome.storage.local.getBytesInUse();
  await chrome.storage.session.set({token: 'abc'});
  const managed = await chrome.storage.managed.get();
  const quota = await chrome.storage.sync
    .set({big: 'x'.repeat(9000)})
    .then(() => 'ok', error => error.message);
  chrome.alarms.create('tick', {periodInMinutes: 1});
  const alarm = await chrome.alarms.get('tick');
  const platform = await chrome.runtime.getPlatformInfo();
  return {
    id: chrome.runtime.id,
    manifestName: manifest.name,
    manifestVersion: manifest.version,
    url: chrome.runtime.getURL('page.html'),
    greeting: local.greeting,
    bytes,
    managedKeys: Object.keys(managed).length,
    quota,
    alarmName: alarm.name,
    alarmPeriod: alarm.periodInMinutes,
    alarmDelay: alarm.scheduledTime - Date.now(),
    storagePermission: await chrome.permissions.contains({permissions: ['storage']}),
    tabsPermission: await chrome.permissions.contains({permissions: ['tabs']}),
    all: await chrome.permissions.getAll(),
    message: chrome.i18n.getMessage('greeting', ['world']),
    missingMessage: chrome.i18n.getMessage('absent'),
    language: chrome.i18n.getUILanguage(),
    platformKeys: Object.keys(platform).sort(),
  };
})()";

const RECEIVER_STATE_SCRIPT: &str = r"(async () => {
  const session = await chrome.storage.session.get('token');
  for (let attempt = 0; attempt < 500 && globalThis.__storageChanges.length === 0; attempt += 1) {
    await new Promise(resolve => setTimeout(resolve, 10));
  }
  return {
    token: session.token,
    changes: globalThis.__storageChanges.filter(change => change.area === 'local'),
  };
})()";

const MESSAGE_SCRIPT: &str = r"(async () => {
  const promiseReply = await chrome.runtime.sendMessage({value: 7});
  const callbackReply = await new Promise(resolve => {
    chrome.runtime.sendMessage({value: 9}, response => {
      resolve({response, noError: chrome.runtime.lastError === undefined});
    });
  });
  const gesture = await chrome.permissions
    .request({permissions: ['tabs']})
    .then(() => 'ok', error => error.message);
  return {promiseReply, callbackReply, gesture};
})()";

#[test]
fn the_chrome_api_reads_the_browser_owned_state() {
    let mut fixture = Fixture::new("tinybrowser-extension-api");
    let id = install_with(
        &fixture,
        api_files(),
        GrantedPermissions::new([Permission::Storage, Permission::Alarms], []),
    );
    fixture.spawn_daemon();
    let _ = fixture.wait_json();
    let mut client = fixture.connect();

    let receiver = load_page(
        &mut client,
        &format!("chrome-extension://{id}/receiver.html"),
        Duration::from_secs(10),
    );
    let sender = load_page(
        &mut client,
        &format!("chrome-extension://{id}/sender.html"),
        Duration::from_secs(10),
    );

    let page = format!("chrome-extension://{id}/page.html");
    let sender_state = evaluate(&mut client, &sender, SENDER_STATE_SCRIPT);
    assert_eq!(sender_state["id"], json!(format!("{id}")));
    assert_eq!(sender_state["manifestName"], json!("Api Extension"));
    assert_eq!(sender_state["manifestVersion"], json!("1.2.3"));
    assert_eq!(sender_state["url"], json!(page));
    assert_eq!(sender_state["greeting"], json!("hello"));
    assert!(sender_state["bytes"].as_f64().expect("bytes") > 0.0);
    assert_eq!(sender_state["managedKeys"], json!(0));
    assert_eq!(
        sender_state["quota"],
        json!("QUOTA_BYTES_PER_ITEM quota exceeded")
    );
    assert_eq!(sender_state["alarmName"], json!("tick"));
    assert_eq!(sender_state["alarmPeriod"], json!(1));
    let delay = sender_state["alarmDelay"].as_f64().expect("alarm delay");
    assert!(
        (55_000.0..=61_000.0).contains(&delay),
        "a 1 minute alarm fires in about a minute, got {delay}"
    );
    assert_eq!(sender_state["storagePermission"], json!(true));
    assert_eq!(sender_state["tabsPermission"], json!(false));
    let permissions = sender_state["all"]["permissions"]
        .as_array()
        .expect("permission list");
    assert!(permissions.contains(&json!("storage")));
    assert!(permissions.contains(&json!("alarms")));
    assert_eq!(sender_state["message"], json!("Hello world"));
    assert_eq!(sender_state["missingMessage"], json!(""));
    assert!(
        sender_state["language"]
            .as_str()
            .is_some_and(|language| !language.is_empty())
    );
    assert_eq!(sender_state["platformKeys"], json!(["arch", "os"]));

    let receiver_state = evaluate(&mut client, &receiver, RECEIVER_STATE_SCRIPT);
    assert_eq!(receiver_state["token"], json!("abc"));
    let changes = receiver_state["changes"]
        .as_array()
        .expect("storage changes");
    assert_eq!(changes.len(), 1, "one writer, one change event");
    assert_eq!(changes[0]["area"], json!("local"));
    assert_eq!(
        changes[0]["changes"]["greeting"]["newValue"],
        json!("hello"),
        "the other context sees the new value"
    );

    let reply = evaluate(&mut client, &sender, MESSAGE_SCRIPT);
    assert_eq!(reply["promiseReply"]["echo"], json!(7));
    assert_eq!(reply["promiseReply"]["path"], json!("/receiver.html"));
    assert_eq!(reply["promiseReply"]["from"], json!(format!("{id}")));
    assert_eq!(reply["callbackReply"]["response"]["echo"], json!(9));
    assert_eq!(reply["callbackReply"]["noError"], json!(true));
    assert_eq!(
        reply["gesture"],
        json!("This function must be called during a user gesture.")
    );
}

#[test]
fn an_installed_extension_serves_its_pages_and_only_listed_resources() {
    let mut fixture = Fixture::new("tinybrowser-extension");
    let id = install(&fixture);
    fixture.spawn_daemon();
    let _ = fixture.wait_json();
    let mut client = fixture.connect();

    let page = format!("chrome-extension://{id}/page.html");
    let session = load_page(&mut client, &page, Duration::from_secs(10));
    assert_eq!(
        evaluate(&mut client, &session, "document.title"),
        json!("Fixture page")
    );
    assert_eq!(
        evaluate(
            &mut client,
            &session,
            "document.documentElement.dataset.loaded"
        ),
        json!("yes"),
        "an extension page runs its own scripts"
    );
    assert_eq!(
        evaluate(&mut client, &session, "location.origin"),
        json!(format!("chrome-extension://{id}"))
    );
    assert_eq!(
        evaluate(&mut client, &session, "location.href"),
        json!(page)
    );

    let server = TestServer::start(
        vec![("/", ok("text/html", b"<!doctype html><title>Web</title>"))],
        None,
    );
    let web = format!("http://{}/", server.address());
    let session = load_page(&mut client, &web, Duration::from_secs(10));
    let shared = evaluate(
        &mut client,
        &session,
        &format!("fetch('chrome-extension://{id}/shared.js').then(response => response.text())"),
    );
    assert_eq!(
        shared,
        json!("globalThis.shared = 'shared';"),
        "a listed resource is reachable from a web page"
    );
    let hidden = evaluate(
        &mut client,
        &session,
        &format!(
            "fetch('chrome-extension://{id}/page.html').then(() => 'loaded', () => 'blocked')"
        ),
    );
    assert_eq!(
        hidden,
        json!("blocked"),
        "a web page cannot read an unlisted extension resource"
    );
}

fn write_popup_extension(root: &Path) {
    std::fs::create_dir_all(root).expect("extension dir");
    std::fs::write(
        root.join("manifest.json"),
        br#"{"manifest_version": 3, "name": "Popup Extension", "version": "1.0",
            "action": {"default_popup": "popup.html"}}"#,
    )
    .expect("manifest");
    std::fs::write(
        root.join("popup.html"),
        b"<!doctype html><title>Popup page</title><p id=popup>open</p>",
    )
    .expect("popup");
}

fn write_storage_extension(root: &Path, name: &str) {
    std::fs::create_dir_all(root).expect("extension dir");
    std::fs::write(
        root.join("manifest.json"),
        format!(
            r#"{{"manifest_version": 3, "name": "{name}", "version": "1.0",
                "permissions": ["storage"], "action": {{"default_popup": "popup.html"}}}}"#
        ),
    )
    .expect("manifest");
    std::fs::write(
        root.join("popup.html"),
        b"<!doctype html><title>Storage popup</title><p id=popup>open</p>",
    )
    .expect("popup");
}

fn write_declaring_extension(root: &Path) {
    std::fs::create_dir_all(root).expect("extension dir");
    std::fs::write(
        root.join("manifest.json"),
        br#"{"manifest_version": 3, "name": "Declaring Extension", "version": "1.0",
            "permissions": ["storage"], "host_permissions": ["https://example.test/*"]}"#,
    )
    .expect("manifest");
}

fn write_archive_extension(path: &Path) {
    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;

    let key = BASE64_STANDARD.encode(b"a development public key in DER");
    let manifest = format!(
        r#"{{"manifest_version": 3, "name": "Archive Extension", "version": "1.0", "key": "{key}"}}"#
    );
    let archive = crate::fixture::extension_archive(&[
        ("manifest.json", manifest.as_bytes()),
        ("page.html", b"<!doctype html><title>Archive page</title>"),
    ]);
    std::fs::write(path, archive).expect("archive");
}

fn extension_ids(client: &mut cdp::Client) -> Vec<String> {
    let reply = client
        .call("Extensions.getExtensions", &json!({}), None)
        .expect("getExtensions");
    reply["extensions"]
        .as_array()
        .expect("extensions")
        .iter()
        .map(|entry| entry["id"].as_str().expect("id").to_owned())
        .collect()
}

// https://developer.chrome.com/docs/extensions/reference/api/action
#[test]
fn daemon_startup_extension_opens_its_popup_for_the_triggering_tab() {
    let mut fixture = Fixture::new("tinybrowser-extension-popup");
    let root = fixture.data().join("popup-extension");
    write_popup_extension(&root);
    fixture.spawn_daemon_args(
        &[
            "--extension",
            root.to_str().expect("utf8 path"),
            "--extension-grant-declared",
        ],
        &[],
    );
    fixture.wait_json();
    let mut client = fixture.connect();

    let ids = extension_ids(&mut client);
    assert_eq!(ids.len(), 1, "{ids:?}");
    let extension = ids[0].clone();

    let created = client
        .call("Target.createTarget", &json!({"url": "about:blank"}), None)
        .expect("create");
    let tab = created["targetId"].as_str().expect("target id").to_owned();

    let triggered = client
        .call(
            "Extensions.triggerAction",
            &json!({"id": extension, "targetId": tab}),
            None,
        )
        .expect("triggerAction");
    let popup = triggered["targetId"]
        .as_str()
        .expect("popup target id")
        .to_owned();
    assert_ne!(popup, tab);

    let session = attach(&mut client, &popup);
    assert_eq!(
        evaluate(&mut client, &session, "document.title"),
        json!("Popup page")
    );
    assert_eq!(
        evaluate(&mut client, &session, "location.origin"),
        json!(format!("chrome-extension://{extension}"))
    );
    assert_eq!(
        evaluate(&mut client, &session, "location.pathname"),
        json!("/popup.html")
    );
}

// https://chromedevtools.github.io/devtools-protocol/tot/Extensions/#method-triggerAction — Chrome replies with no target when the action has no popup
#[test]
fn trigger_action_without_a_popup_replies_with_an_empty_object() {
    let mut fixture = Fixture::new("tinybrowser-extension-no-popup");
    let root = fixture.data().join("no-popup-extension");
    std::fs::create_dir_all(&root).expect("extension dir");
    std::fs::write(
        root.join("manifest.json"),
        br#"{"manifest_version": 3, "name": "No Popup", "version": "1.0"}"#,
    )
    .expect("manifest");
    fixture.spawn_daemon_args(
        &[
            "--extension",
            root.to_str().expect("utf8 path"),
            "--extension-grant-declared",
        ],
        &[],
    );
    fixture.wait_json();
    let mut client = fixture.connect();
    let ids = extension_ids(&mut client);
    let created = client
        .call("Target.createTarget", &json!({"url": "about:blank"}), None)
        .expect("create");
    let tab = created["targetId"].as_str().expect("target id").to_owned();

    let triggered = client
        .call(
            "Extensions.triggerAction",
            &json!({"id": ids[0], "targetId": tab}),
            None,
        )
        .expect("triggerAction");
    assert_eq!(triggered, json!({}));
}

// https://chromedevtools.github.io/devtools-protocol/tot/Extensions/#method-loadUnpacked
#[test]
fn load_unpacked_installs_from_a_directory_and_uninstall_removes_it() {
    let fixture = Fixture::new("tinybrowser-extension-load");
    let root = fixture.data().join("load-extension");
    write_popup_extension(&root);
    let mut fixture = fixture;
    fixture.spawn_daemon();
    let _ = fixture.wait_json();
    let mut client = fixture.connect();

    let installed = client
        .call("Extensions.loadUnpacked", &json!({"path": root}), None)
        .expect("loadUnpacked");
    let id = installed["id"].as_str().expect("id").to_owned();
    assert!(extension_ids(&mut client).contains(&id));

    let page = format!("chrome-extension://{id}/popup.html");
    let session = load_page(&mut client, &page, Duration::from_secs(10));
    assert_eq!(
        evaluate(&mut client, &session, "document.title"),
        json!("Popup page")
    );

    client
        .call("Extensions.uninstall", &json!({"id": id}), None)
        .expect("uninstall");
    assert!(!extension_ids(&mut client).contains(&id));
    let missing = client
        .call("Page.navigate", &json!({"url": page}), Some(&session))
        .expect("navigate after uninstall");
    assert!(
        missing.get("error").is_some() || missing["frameId"].is_string(),
        "the uninstalled page is gone: {missing}"
    );
}

fn run_cli(fixture: &Fixture, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_tinybrowser"))
        .args(args)
        .env("XDG_RUNTIME_DIR", fixture.runtime())
        .env("XDG_DATA_HOME", fixture.data())
        .output()
        .expect("run tinybrowser")
}

fn cli_stdout(output: &std::process::Output) -> String {
    assert!(
        output.status.success(),
        "command failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

fn cli_list(fixture: &Fixture) -> serde_json::Value {
    let listed = cli_stdout(&run_cli(fixture, &["extension", "list", "--json"]));
    serde_json::from_str(&listed).expect("json list")
}

fn assert_listed(rows: &serde_json::Value, id: &str, name: &str, lifetime: &str, source: &str) {
    assert!(
        rows.as_array()
            .is_some_and(|rows| rows.iter().any(|row| row["id"] == json!(id)
                && row["name"] == json!(name)
                && row["version"] == json!("1.0")
                && row["lifetime"] == json!(lifetime)
                && row["source"] == json!(source))),
        "{rows}"
    );
}

// https://developer.chrome.com/docs/webstore/using_webstore_api — a stopped profile stores the package on disk
#[test]
fn the_cli_installs_lists_and_uninstalls_into_a_stopped_profile() {
    let fixture = Fixture::new("tinybrowser-extension-cli-profile");
    let root = fixture.data().join("cli-extension");
    write_popup_extension(&root);
    let path = root.to_str().expect("utf8 path");

    let id = cli_stdout(&run_cli(
        &fixture,
        &["extension", "install", "--path", path, "--grant-declared"],
    ));
    assert_eq!(id.len(), 32, "{id}");

    let rows = cli_list(&fixture);
    assert_listed(&rows, &id, "Popup Extension", "persistent", "unpacked");
    let text = cli_stdout(&run_cli(&fixture, &["extension", "list"]));
    assert!(
        text.contains("LIFETIME") && text.contains("SOURCE") && text.contains("persistent"),
        "{text}"
    );

    cli_stdout(&run_cli(&fixture, &["extension", "uninstall", &id]));
    assert_eq!(cli_list(&fixture), json!([]));
}

// https://developer.chrome.com/docs/extensions/develop/concepts/declare-permissions — no grant flag exits 2 before anything is installed
#[test]
fn the_cli_refuses_an_install_with_no_grant_and_lists_what_the_manifest_declares() {
    let fixture = Fixture::new("tinybrowser-extension-cli-no-grant");
    let root = fixture.data().join("declaring-extension");
    write_declaring_extension(&root);

    let output = run_cli(
        &fixture,
        &[
            "extension",
            "install",
            "--path",
            root.to_str().expect("utf8 path"),
        ],
    );
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("no grant was given"), "{stderr}");
    assert!(stderr.contains("Declaring Extension"), "{stderr}");
    assert!(stderr.contains("API permissions: storage"), "{stderr}");
    assert!(
        stderr.contains("host permissions: https://example.test/*"),
        "{stderr}"
    );
    assert!(stderr.contains("--grant-declared"), "{stderr}");
    assert!(stderr.contains("--grant <PERM>"), "{stderr}");
    assert_eq!(cli_list(&fixture), json!([]));

    let started = fixture.run_cli(&[
        "daemon",
        "start",
        "--extension",
        root.to_str().expect("utf8 path"),
    ]);
    assert_eq!(started.status.code(), Some(2), "{started:?}");
    let stderr = String::from_utf8_lossy(&started.stderr);
    assert!(stderr.contains("--extension-grant-declared"), "{stderr}");
    assert!(stderr.contains("API permissions: storage"), "{stderr}");
}

// https://chromedevtools.github.io/devtools-protocol/tot/Extensions/#method-loadUnpacked — the CLI install is persistent even through a running daemon, and the list is the same in both states
#[test]
fn the_cli_installs_and_triggers_through_a_running_daemon() {
    let mut fixture = Fixture::new("tinybrowser-extension-cli-daemon");
    let root = fixture.data().join("daemon-extension");
    write_popup_extension(&root);
    fixture.spawn_daemon();
    let _ = fixture.wait_json();
    let mut client = fixture.connect();

    let id = cli_stdout(&run_cli(
        &fixture,
        &[
            "extension",
            "install",
            "--path",
            root.to_str().expect("utf8 path"),
            "--grant-declared",
        ],
    ));

    let listed = cli_stdout(&run_cli(&fixture, &["extension", "list", "--json"]));
    let rows: serde_json::Value = serde_json::from_str(&listed).expect("json list");
    assert_listed(&rows, &id, "Popup Extension", "persistent", "unpacked");

    let created = client
        .call("Target.createTarget", &json!({"url": "about:blank"}), None)
        .expect("create");
    let tab = created["targetId"].as_str().expect("target id").to_owned();
    let popup = cli_stdout(&run_cli(
        &fixture,
        &["extension", "trigger-action", &id, "--tab", &tab],
    ));
    let session = attach(&mut client, &popup);
    assert_eq!(
        evaluate(&mut client, &session, "document.title"),
        json!("Popup page")
    );

    let stopped = run_cli(&fixture, &["daemon", "stop"]);
    assert!(stopped.status.success(), "{stopped:?}");
    let listed_without_daemon = cli_stdout(&run_cli(&fixture, &["extension", "list", "--json"]));
    assert_eq!(
        listed, listed_without_daemon,
        "list output must not depend on whether a daemon is running"
    );

    cli_stdout(&run_cli(&fixture, &["extension", "uninstall", &id]));
    assert_eq!(cli_list(&fixture), json!([]));
}

// https://developer.chrome.com/docs/webstore/using_webstore_api — every source installs the same way through a daemon and stays in the profile after it stops
#[test]
fn the_cli_installs_an_archive_and_a_listed_grant_through_a_daemon_and_both_persist() {
    let mut fixture = Fixture::new("tinybrowser-extension-cli-sources");
    let archive = fixture.data().join("archive-extension.zip");
    write_archive_extension(&archive);
    let listed_root = fixture.data().join("storage-extension");
    write_storage_extension(&listed_root, "Storage Extension");
    fixture.spawn_daemon();
    let _ = fixture.wait_json();

    let archive_id = cli_stdout(&run_cli(
        &fixture,
        &[
            "extension",
            "install",
            "--archive",
            archive.to_str().expect("utf8 path"),
            "--grant-declared",
        ],
    ));
    let listed_id = cli_stdout(&run_cli(
        &fixture,
        &[
            "extension",
            "install",
            "--path",
            listed_root.to_str().expect("utf8 path"),
            "--grant",
            "storage",
        ],
    ));

    let with_daemon = cli_list(&fixture);
    assert_listed(
        &with_daemon,
        &archive_id,
        "Archive Extension",
        "persistent",
        "archive",
    );
    assert_listed(
        &with_daemon,
        &listed_id,
        "Storage Extension",
        "persistent",
        "unpacked",
    );

    let stopped = run_cli(&fixture, &["daemon", "stop"]);
    assert!(stopped.status.success(), "{stopped:?}");
    let without_daemon = cli_list(&fixture);
    assert_eq!(with_daemon, without_daemon);

    fixture.spawn_daemon();
    let _ = fixture.wait_json();
    let mut client = fixture.connect();
    let ids = extension_ids(&mut client);
    assert!(ids.contains(&archive_id), "{ids:?}");
    assert!(ids.contains(&listed_id), "{ids:?}");
    let page = format!("chrome-extension://{archive_id}/page.html");
    let session = load_page(&mut client, &page, Duration::from_secs(10));
    assert_eq!(
        evaluate(&mut client, &session, "document.title"),
        json!("Archive page")
    );
}

fn dnr_files(redirect_url: &str) -> FileMap {
    let mut files = FileMap::new();
    insert(
        &mut files,
        "manifest.json",
        br#"{"manifest_version": 3, "name": "DNR Fixture", "version": "1.0",
            "permissions": ["declarativeNetRequest"],
            "host_permissions": ["<all_urls>"],
            "declarative_net_request": {"rule_resources": [
                {"id": "main", "enabled": true, "path": "rules.json"}
            ]}}"#,
    );
    insert(
        &mut files,
        "rules.json",
        format!(
            r#"[
                {{"id": 1, "priority": 1, "action": {{"type": "block"}},
                  "condition": {{"urlFilter": "/blocked.js", "resourceTypes": ["script"]}}}},
                {{"id": 2, "priority": 1,
                  "action": {{"type": "redirect", "redirect": {{"url": "{redirect_url}"}}}},
                  "condition": {{"urlFilter": "/original.png", "resourceTypes": ["image"]}}}},
                {{"id": 3, "priority": 1,
                  "action": {{"type": "modifyHeaders",
                             "requestHeaders": [{{"header": "x-dnr", "operation": "remove"}}]}},
                  "condition": {{"urlFilter": "/header"}}}}
            ]"#
        )
        .as_bytes(),
    );
    files
}

fn install_dnr(fixture: &Fixture, redirect_url: &str) -> ExtensionId {
    install_with(
        fixture,
        dnr_files(redirect_url),
        GrantedPermissions::new(
            [Permission::DeclarativeNetRequest],
            [MatchPattern::parse("<all_urls>").expect("pattern")],
        ),
    )
}

#[test]
fn declarative_rules_block_redirect_and_strip_headers_before_the_network() {
    let mut fixture = Fixture::new("tinybrowser-extension-dnr");
    let server = TestServer::start(
        vec![
            (
                "/page",
                ok(
                    "text/html",
                    b"<!doctype html><title>DNR</title><script src=\"/blocked.js\"></script><script src=\"/allowed.js\"></script><img src=\"/original.png\"><script>fetch('/header', {headers: {'x-dnr': 'gone', 'x-keep': 'yes'}})</script>",
                ),
            ),
            (
                "/allowed.js",
                ok(
                    "text/javascript",
                    b"document.documentElement.dataset.allowed = 'yes';",
                ),
            ),
            ("/redirected.png", ok("image/png", PIXEL)),
            ("/header", ok("text/plain", b"ok")),
        ],
        None,
    );
    let redirect = format!("http://{}/redirected.png", server.address());
    let _ = install_dnr(&fixture, &redirect);
    fixture.spawn_daemon();
    let _ = fixture.wait_json();
    let mut client = fixture.connect();
    let page = format!("http://{}/page", server.address());
    let session = load_page(&mut client, &page, Duration::from_secs(10));

    let _ = server.wait("/allowed.js");
    assert!(
        !server.requested("/blocked.js"),
        "a blocked script never reaches the server"
    );
    assert_eq!(
        evaluate(
            &mut client,
            &session,
            "document.documentElement.dataset.allowed"
        ),
        json!("yes"),
        "the allowed script still runs"
    );

    let _ = server.wait("/redirected.png");
    assert!(
        !server.requested("/original.png"),
        "the redirect is applied before the request leaves the browser"
    );

    let head = server.wait("/header");
    assert_eq!(
        request_header(&head, "x-dnr"),
        None,
        "the extension removed the request header"
    );
    assert_eq!(
        request_header(&head, "x-keep"),
        Some("yes"),
        "the page's other header still arrives"
    );
}
