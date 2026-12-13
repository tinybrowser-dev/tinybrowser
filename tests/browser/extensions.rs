use std::collections::VecDeque;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use browser::{
    Browser, BrowserConfig, BrowserOptions, ExtensionInstallError, ExtensionInstallSource,
    FontConfig, GrantedPermissions, InstallLifetime, NativeOptions, ProcessCarrier,
    ProcessCarrierOptions, Profile, ProfilePersistence, RendererSandbox, TransportConfig,
};
use extensions::{ExtensionId, FileMap, MatchPattern, PackagePath, Permission, UnpackedRootPath};
use logging::Level;
use serde_json::json;

use crate::fixture::{
    BidiSocket, Fixture, PIXEL, TestServer, attach, bidi_call, evaluate, load_page, ok, poll_until,
    request_header, wait_for_load, wait_for_page_url,
};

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
    try_install_with(fixture, files, granted).expect("install")
}

fn try_install_with(
    fixture: &Fixture,
    files: FileMap,
    granted: GrantedPermissions,
) -> Result<ExtensionId, ExtensionInstallError> {
    try_install_all(
        fixture,
        vec![UnpackedInstall {
            root: ROOT,
            files,
            granted,
        }],
    )
    .pop()
    .expect("one install result")
}

struct UnpackedInstall {
    root: &'static str,
    files: FileMap,
    granted: GrantedPermissions,
}

fn try_install_all(
    fixture: &Fixture,
    installs: Vec<UnpackedInstall>,
) -> Vec<Result<ExtensionId, ExtensionInstallError>> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    let result = runtime.block_on(async {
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
        let mut installed = Vec::with_capacity(installs.len());
        for install in installs {
            let source = ExtensionInstallSource::UnpackedFiles {
                root_path_for_id: UnpackedRootPath::new(install.root.into()).expect("root"),
                files: install.files,
            };
            installed.push(
                browser
                    .handle()
                    .install_extension(source, install.granted, InstallLifetime::Persistent)
                    .await,
            );
        }
        browser.close().await.expect("close");
        installed
    });
    drop(runtime);
    result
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

fn surface_files() -> FileMap {
    let mut files = FileMap::new();
    insert(
        &mut files,
        "manifest.json",
        br#"{"manifest_version": 3, "name": "Surface Extension", "version": "1.0",
            "permissions": ["tabs"]}"#,
    );
    insert(
        &mut files,
        "page.html",
        b"<!doctype html><title>Surface</title>",
    );
    insert(
        &mut files,
        "receiver.html",
        b"<!doctype html><title>Receiver</title><script src=\"receiver.js\"></script>",
    );
    insert(&mut files, "receiver.js", SENDER_TAB_SCRIPT.as_bytes());
    files
}

const SENDER_TAB_SCRIPT: &str = r"chrome.runtime.onMessage.addListener((message, sender, sendResponse) => {
  sendResponse({tab: sender.tab});
});";

const SURFACE_SCRIPT: &str = r"(async () => {
  const before = await chrome.tabs.query({});
  const current = await chrome.tabs.getCurrent();
  const reply = await chrome.runtime.sendMessage({probe: 'sender'});
  const groupId = await chrome.tabs.group({tabIds: before.map(tab => tab.id)});
  const grouped = await chrome.tabs.query({});
  await chrome.tabs.ungroup(before[0].id);
  const afterUngroup = await chrome.tabs.query({});
  const moved = await chrome.tabs.move(before[1].id, {index: 0});
  const movedToEnd = await chrome.tabs.move(before[1].id, {index: -1});
  let invalidIndex = '';
  try {
    chrome.tabs.move(before[1].id, {index: -2});
  } catch (error) {
    invalidIndex = error.message;
  }
  const windows = await chrome.windows.getAll({populate: true});
  const lastFocused = await chrome.windows.getLastFocused({populate: true});
  const currentWindow = await chrome.windows.getCurrent();
  const created = await Promise.race([
    chrome.windows.create({url: ['about:blank', 'about:blank']}),
    new Promise(resolve => setTimeout(() => resolve('pending'), 10000)),
  ]);
  return {
    tabCount: before.length,
    groupId,
    groupedIds: grouped.map(tab => tab.groupId),
    ungroupedId: afterUngroup.find(tab => tab.id === before[0].id).groupId,
    movedIndex: moved.index,
    movedId: moved.id,
    movedToEndIndex: movedToEnd.index,
    invalidIndex,
    createdTabs: typeof created === 'string' ? created : created.tabs.length,
    windowCount: windows.length,
    windowId: lastFocused.id,
    windowTabCount: lastFocused.tabs.length,
    windowFocused: lastFocused.focused,
    currentWindowId: currentWindow.id,
    fileAccess: await chrome.extension.isAllowedFileSchemeAccess(),
    incognitoAccess: await chrome.extension.isAllowedIncognitoAccess(),
    attachedEvent: typeof chrome.tabs.onAttached.addListener,
    detachedEvent: typeof chrome.tabs.onDetached.addListener,
    senderTabId: reply.tab.id,
    senderTabUrl: reply.tab.url,
    currentTabId: current.id,
    currentTabUrl: current.url,
  };
})()";

#[test]
fn the_windows_tab_groups_and_extension_namespace_read_browser_state() {
    let mut fixture = Fixture::new("tinybrowser-extension-surface");
    let id = install_with(
        &fixture,
        surface_files(),
        GrantedPermissions::new([Permission::Tabs], []),
    );
    fixture.spawn_daemon();
    let _ = fixture.wait_json();
    let mut client = fixture.connect();

    let receiver = load_page(
        &mut client,
        &format!("chrome-extension://{id}/receiver.html"),
        Duration::from_secs(10),
    );
    let page_url = format!("chrome-extension://{id}/page.html");
    let page = load_page(&mut client, &page_url, Duration::from_secs(10));
    let _ = receiver;

    let state = evaluate(&mut client, &page, SURFACE_SCRIPT);
    let tab_count = state["tabCount"].as_u64().expect("tab count");
    assert!(tab_count >= 2, "the fixture has its own tab and two more");
    assert!(
        state["groupId"].as_i64().is_some_and(|id| id >= 0),
        "a new group has a non-negative id, got {}",
        state["groupId"]
    );
    let grouped = state["groupedIds"].as_array().expect("group ids");
    assert_eq!(grouped.len() as u64, tab_count);
    assert!(
        grouped.iter().all(|id| *id == state["groupId"]),
        "every grouped tab carries the new group id"
    );
    assert_eq!(state["ungroupedId"], json!(-1));
    assert_eq!(state["movedIndex"], json!(0));
    assert!(state["movedId"].as_u64().is_some());
    assert_eq!(
        state["movedToEndIndex"].as_u64(),
        tab_count.checked_sub(1),
        "an index of -1 puts the tab at the end of the strip"
    );
    assert_eq!(
        state["invalidIndex"],
        json!(
            "Error in invocation of tabs.move([integer|array] tabIds, object moveProperties, optional function callback): Error at parameter 'moveProperties': Error at property 'index': Value must be at least -1."
        )
    );
    assert!(
        state["createdTabs"]
            .as_u64()
            .is_some_and(|count| count >= 2),
        "windows.create must answer the window with its new tabs, got {}",
        state["createdTabs"]
    );
    assert_eq!(state["windowCount"], json!(1));
    assert_eq!(state["windowId"], json!(1));
    assert_eq!(state["currentWindowId"], json!(1));
    assert_eq!(state["windowTabCount"].as_u64(), Some(tab_count));
    assert_eq!(state["windowFocused"], json!(true));
    assert_eq!(state["fileAccess"], json!(false));
    assert_eq!(state["incognitoAccess"], json!(false));
    assert_eq!(state["attachedEvent"], json!("function"));
    assert_eq!(state["detachedEvent"], json!("function"));
    assert_eq!(state["senderTabId"], state["currentTabId"]);
    assert_eq!(state["senderTabUrl"], json!(page_url));
    assert_eq!(state["currentTabUrl"], json!(page_url));
}

// https://developer.chrome.com/docs/extensions/reference/api/windows#event-onRemoved — closing a window tells every extension context which window went away.
#[test]
fn closing_a_window_announces_it() {
    let mut fixture = Fixture::new("tinybrowser-extension-window-removed");
    let id = install_with(
        &fixture,
        surface_files(),
        GrantedPermissions::new([Permission::Tabs], []),
    );
    fixture.spawn_daemon();
    let _ = fixture.wait_json();
    let mut client = fixture.connect();

    let context = client
        .call("Target.createBrowserContext", &json!({}), None)
        .expect("browser context");
    let context_id = context["browserContextId"]
        .as_str()
        .expect("browser context id")
        .to_owned();
    client
        .call(
            "Target.createTarget",
            &json!({"url": "about:blank", "browserContextId": context_id}),
            None,
        )
        .expect("a tab in the other window");

    let page = load_page(
        &mut client,
        &format!("chrome-extension://{id}/page.html"),
        Duration::from_secs(10),
    );
    let state = evaluate(
        &mut client,
        &page,
        r"(async () => {
          const current = await chrome.windows.getCurrent();
          const others = (await chrome.windows.getAll()).map(window => window.id).filter(id => id !== current.id);
          const removed = [];
          chrome.windows.onRemoved.addListener(windowId => removed.push(windowId));
          if (others.length > 0) await chrome.windows.remove(others[0]);
          await new Promise(resolve => setTimeout(resolve, 500));
          return { others, removed };
        })()",
    );
    let others = state["others"].as_array().expect("other windows");
    assert_eq!(others.len(), 1, "{state}");
    assert_eq!(state["removed"], json!([others[0].clone()]), "{state}");
}

// https://developer.chrome.com/docs/extensions/develop/concepts/service-workers/lifecycle — the worker's top-level code runs before the browser records it as running, so the reply it awaits must still arrive.
const WINDOW_CREATE_WORKER: &str = r"chrome.windows.create({url: ['about:blank', 'about:blank']})
  .then(reply => chrome.storage.local.set({windowProbe: {id: reply.id, tabs: reply.tabs.length}}))
  .catch(error => chrome.storage.local.set({windowProbe: {error: String(error)}}));";

fn write_worker_reply_extension(root: &Path) {
    std::fs::create_dir_all(root).expect("extension dir");
    std::fs::write(
        root.join("manifest.json"),
        br#"{"manifest_version": 3, "name": "Worker Reply", "version": "1.0",
            "permissions": ["storage"],
            "background": {"service_worker": "worker.js"}}"#,
    )
    .expect("manifest");
    std::fs::write(root.join("worker.js"), WINDOW_CREATE_WORKER.as_bytes()).expect("worker");
    std::fs::write(
        root.join("page.html"),
        b"<!doctype html><title>Worker reply</title>",
    )
    .expect("page");
}

#[test]
fn a_service_worker_receives_the_reply_to_its_window_create() {
    let mut fixture = Fixture::new("tinybrowser-extension-worker-reply");
    fixture.spawn_daemon();
    let _ = fixture.wait_json();
    let root = fixture.data().join("worker-reply-extension");
    write_worker_reply_extension(&root);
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
    assert_eq!(id.len(), 32, "{id}");
    let mut client = fixture.connect();
    let page = load_page(
        &mut client,
        &format!("chrome-extension://{id}/page.html"),
        Duration::from_secs(10),
    );
    let probe = poll_until("the worker's windows.create reply", || {
        let reply = evaluate(
            &mut client,
            &page,
            "chrome.storage.local.get('windowProbe').then(value => JSON.stringify(value.windowProbe ?? null))",
        );
        let probe: serde_json::Value = serde_json::from_str(reply.as_str()?).ok()?;
        (!probe.is_null()).then_some(probe)
    });
    assert!(probe.get("error").is_none(), "{probe}");
    assert!(probe["id"].as_i64().is_some_and(|id| id > 0), "{probe}");
    assert!(
        probe["tabs"].as_u64().is_some_and(|tabs| tabs >= 2),
        "{probe}"
    );
}

// https://developer.chrome.com/docs/extensions/develop/concepts/messaging#connect — a port whose other end has no runtime.onConnect listener fires onDisconnect at the opener instead of staying silent.
#[test]
fn a_runtime_connect_without_a_listener_fires_on_disconnect_at_the_opener() {
    let mut fixture = Fixture::new("tinybrowser-extension-connect-no-receiver");
    let mut files = FileMap::new();
    insert(
        &mut files,
        "manifest.json",
        br#"{"manifest_version": 3, "name": "Connect No Receiver", "version": "1.0"}"#,
    );
    insert(
        &mut files,
        "probe.html",
        b"<!doctype html><title>Probe</title>",
    );
    insert(
        &mut files,
        "opener.html",
        b"<!doctype html><title>Opener</title>",
    );
    let id = install_with(&fixture, files, GrantedPermissions::none());

    fixture.spawn_daemon();
    let _ = fixture.wait_json();
    let mut client = fixture.connect();
    let _probe = load_page(
        &mut client,
        &format!("chrome-extension://{id}/probe.html"),
        Duration::from_secs(10),
    );
    let opener = load_page(
        &mut client,
        &format!("chrome-extension://{id}/opener.html"),
        Duration::from_secs(10),
    );
    let state = evaluate(
        &mut client,
        &opener,
        r"(async () => {
          const port = chrome.runtime.connect({name: 'probe'});
          const outcome = await new Promise(resolve => {
            port.onDisconnect.addListener(() => resolve({
              disconnected: true,
              error: chrome.runtime.lastError === undefined ? null : chrome.runtime.lastError.message,
            }));
            setTimeout(() => resolve({disconnected: false, error: null}), 2000);
          });
          return outcome;
        })()",
    );
    assert_eq!(state["disconnected"], json!(true), "{state}");
    assert_eq!(
        state["error"],
        json!("Could not establish connection. Receiving end does not exist."),
        "{state}"
    );
}

struct BrowserMcpPaths {
    extension: PathBuf,
    package: PathBuf,
}

fn browser_mcp_paths() -> Option<BrowserMcpPaths> {
    let extension = std::env::var_os("TINYBROWSER_BROWSER_MCP_EXTENSION").map(PathBuf::from);
    let package = std::env::var_os("TINYBROWSER_BROWSER_MCP_PACKAGE").map(PathBuf::from);
    let (Some(extension), Some(package)) = (extension, package) else {
        eprintln!(
            "skipped the live Browser MCP flow: set TINYBROWSER_BROWSER_MCP_EXTENSION to the unpacked extension directory and TINYBROWSER_BROWSER_MCP_PACKAGE to its dist/index.js"
        );
        return None;
    };
    if !extension.join("manifest.json").is_file() {
        eprintln!(
            "skipped the live Browser MCP flow: {} has no manifest.json",
            extension.display()
        );
        return None;
    }
    if !package.is_file() {
        eprintln!(
            "skipped the live Browser MCP flow: {} is not a file",
            package.display()
        );
        return None;
    }
    if !package.with_file_name("daemon.js").is_file() {
        eprintln!(
            "skipped the live Browser MCP flow: {} has no daemon.js beside it",
            package.display()
        );
        return None;
    }
    let node = Command::new("node").arg("--version").output();
    if !node.is_ok_and(|output| output.status.success()) {
        eprintln!("skipped the live Browser MCP flow: node is not on PATH");
        return None;
    }
    Some(BrowserMcpPaths { extension, package })
}

fn mcp_reply(lines: &std::sync::mpsc::Receiver<String>, id: u64) -> serde_json::Value {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        let line = lines.recv_timeout(remaining).expect("MCP reply");
        let Ok(message) = serde_json::from_str::<serde_json::Value>(&line) else {
            continue;
        };
        if message["id"] != json!(id) {
            continue;
        }
        return message;
    }
}

fn mcp_send(
    stdin: &mut std::process::ChildStdin,
    lines: &std::sync::mpsc::Receiver<String>,
    id: u64,
    method: &str,
    params: &serde_json::Value,
) -> serde_json::Value {
    let request = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
    writeln!(stdin, "{request}").expect("write MCP request");
    stdin.flush().expect("flush MCP request");
    mcp_reply(lines, id)
}

fn start_browser_mcp(
    fixture: &mut Fixture,
    paths: &BrowserMcpPaths,
    id: &str,
) -> (
    std::process::ChildStdin,
    std::sync::mpsc::Receiver<String>,
    u16,
) {
    let mcp_home = fixture.data().join("browser-mcp-home");
    let mcp_state = mcp_home.join(".browsermcp");
    std::fs::create_dir_all(&mcp_state).expect("mcp state");
    std::fs::write(mcp_state.join("dev-extension-ids"), format!("{id}\n"))
        .expect("register the development extension id");
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("free relay port");
    let port = listener.local_addr().expect("relay port").port();
    drop(listener);
    let daemon = Command::new("node")
        .arg(paths.package.with_file_name("daemon.js"))
        .args(["--port", &port.to_string()])
        .env("HOME", &mcp_home)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn the Browser MCP daemon");
    fixture.append_child(daemon);
    let info = mcp_state.join(format!("daemon-{port}.json"));
    test_support::wait_until(
        &format!("the Browser MCP daemon to write {}", info.display()),
        Duration::from_secs(15),
        || info.is_file().then_some(()),
    );
    let mut mcp = Command::new("node")
        .arg(&paths.package)
        .args(["--port", &port.to_string()])
        .env("HOME", &mcp_home)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn the Browser MCP server");
    let mcp_stdin = mcp.stdin.take().expect("mcp stdin");
    let mcp_stdout = mcp.stdout.take().expect("mcp stdout");
    let (line_sender, lines) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        use std::io::BufRead as _;
        for line in std::io::BufReader::new(mcp_stdout)
            .lines()
            .map_while(Result::ok)
        {
            if line_sender.send(line).is_err() {
                break;
            }
        }
    });
    fixture.append_child(mcp);
    (mcp_stdin, lines, port)
}

fn wait_for_popup_text(client: &mut cdp::Client, popup: &str, needle: &str, failure: &str) {
    test_support::wait_until(failure, Duration::from_secs(30), || {
        let text = evaluate(client, popup, "document.body.innerText");
        let text = text.as_str().unwrap_or_default();
        text.contains(needle).then_some(())
    });
}

// https://developer.chrome.com/docs/extensions/reference/api/runtime#type-MessageSender — the popup speaks to the worker, which owns the pairing state.
fn pair_browser_mcp(client: &mut cdp::Client, id: &str, port: u16) {
    let popup_url = format!("chrome-extension://{id}/popup.html");
    let popup = load_page(client, &popup_url, Duration::from_secs(10));
    test_support::wait_until(
        &format!("the popup to point the extension at port {port}"),
        Duration::from_secs(30),
        || {
            let reply = evaluate(
                client,
                &popup,
                &format!(
                    "chrome.runtime.sendMessage({{browserControl: 'setRelayPort', input: {{port: {port}}}}}).then(reply => JSON.stringify(reply)).catch(error => 'error: ' + error.message)"
                ),
            );
            (reply == json!("{\"ok\":true}")).then_some(())
        },
    );
    wait_for_popup_text(
        client,
        &popup,
        "Code:",
        "the popup never offered the pairing code",
    );
    let clicked = evaluate(
        client,
        &popup,
        "[...document.querySelectorAll('button')].find(button => button.textContent.trim() === 'Allow').click(); 'clicked'",
    );
    assert_eq!(clicked, json!("clicked"));
    wait_for_popup_text(
        client,
        &popup,
        "Connected to the Browser MCP server",
        "the popup never reported a paired connection",
    );
}

// https://modelcontextprotocol.io/specification/2024-11-05/basic/lifecycle
#[test]
fn the_browser_mcp_extension_drives_a_browser_over_mcp() {
    let Some(paths) = browser_mcp_paths() else {
        return;
    };
    let mut fixture = Fixture::new("tinybrowser-extension-browser-mcp");
    fixture.spawn_daemon();
    let _ = fixture.wait_json();
    let installed = run_cli(
        &fixture,
        &[
            "extension",
            "install",
            "--path",
            paths.extension.to_str().expect("utf8 path"),
            "--grant-declared",
        ],
    );
    let id = cli_stdout(&installed);
    assert_eq!(id.len(), 32, "{id}");
    let mut client = fixture.connect();

    let (mut mcp_stdin, lines, port) = start_browser_mcp(&mut fixture, &paths, &id);
    let initialized = mcp_send(
        &mut mcp_stdin,
        &lines,
        1,
        "initialize",
        &json!({
            "protocolVersion": "2024-11-05",
            "capabilities": {},
            "clientInfo": {"name": "tinybrowser", "version": "0"},
        }),
    );
    assert_eq!(
        initialized["result"]["serverInfo"]["name"],
        json!("Browser MCP")
    );
    writeln!(
        mcp_stdin,
        "{}",
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"})
    )
    .expect("initialized notification");
    mcp_stdin.flush().expect("flush notification");

    let listed = mcp_send(&mut mcp_stdin, &lines, 2, "tools/list", &json!({}));
    assert!(
        listed["result"]["tools"]
            .as_array()
            .is_some_and(|tools| tools.iter().any(|tool| tool["name"] == json!("browser"))),
        "{listed}"
    );

    pair_browser_mcp(&mut client, &id, port);

    let server = TestServer::start(
        vec![(
            "/",
            ok(
                "text/html",
                b"<!doctype html><title>MCP Form</title><label>Name <input id=name></label><button id=go>Submit</button><p id=out>idle</p><script>document.getElementById('go').addEventListener('click', () => { document.getElementById('out').textContent = 'submitted:' + document.getElementById('name').value; });</script>",
            ),
        )],
        None,
    );
    let url = format!("http://{}/", server.address());
    let commands = format!(
        "goto {url}\nsnapshot -i\nclick getByLabel('Name')\ntype \"Ada Lovelace\"\nclick getByRole('button', {{ name: 'Submit' }})\nscreenshot",
    );
    let called = mcp_send(
        &mut mcp_stdin,
        &lines,
        3,
        "tools/call",
        &json!({"name": "browser", "arguments": {"commands": commands}}),
    );
    let content = called["result"]["content"]
        .as_array()
        .expect("tool content");
    let text = content
        .iter()
        .find_map(|block| block["text"].as_str())
        .expect("tool text");
    assert!(text.contains("✓ goto"), "{text}");
    assert!(text.contains("✓ snapshot -i"), "{text}");
    assert!(text.contains("textbox \"Name\""), "{text}");
    assert!(text.contains("✓ click"), "{text}");
    assert!(text.contains("✓ type"), "{text}");
    assert!(text.contains("✓ screenshot"), "{text}");
    assert!(text.contains(&format!("Page: {url}")), "{text}");
    assert!(
        content
            .iter()
            .any(|block| block["mimeType"] == json!("image/jpeg")),
        "{content:?}"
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

// https://developer.chrome.com/docs/extensions/develop/concepts/network-requests — an extension origin whose manifest grants the host reads a cross-origin response that has no Access-Control-Allow-Origin, while a web page cannot
#[test]
fn an_extension_with_host_permission_reads_a_cross_origin_response() {
    let mut fixture = Fixture::new("tinybrowser-extension-cors");
    let api = TestServer::start_without_cors(vec![
        ("/data", ok("text/plain", b"ok")),
        ("/web", ok("text/plain", b"ok")),
    ]);
    let api_url = format!("http://{}/data", api.address());
    let web_url = format!("http://{}/web", api.address());
    let web_page = format!(
        "<!doctype html><script>fetch('{web_url}').then(response => response.text()).then(\
         text => {{ document.documentElement.dataset.result = text; }}, () => {{\
         document.documentElement.dataset.result = 'blocked'; }});</script>"
    );
    let web = TestServer::start(vec![("/", ok("text/html", web_page.as_bytes()))], None);

    let mut files = FileMap::new();
    insert(
        &mut files,
        "manifest.json",
        br#"{"manifest_version": 3, "name": "CORS Extension", "version": "1.0",
            "host_permissions": ["http://127.0.0.1/*"]}"#,
    );
    insert(
        &mut files,
        "page.html",
        b"<!doctype html><title>CORS</title><script src=\"page.js\"></script>",
    );
    insert(
        &mut files,
        "page.js",
        format!(
            "fetch('{api_url}').then(response => response.text()).then(text => {{\
             document.documentElement.dataset.result = text; }}, () => {{\
             document.documentElement.dataset.result = 'blocked'; }});"
        )
        .as_bytes(),
    );
    let id = install_with(
        &fixture,
        files,
        GrantedPermissions::new(
            [],
            [MatchPattern::parse("http://127.0.0.1/*").expect("host pattern")],
        ),
    );
    fixture.spawn_daemon();
    let _ = fixture.wait_json();
    let mut client = fixture.connect();

    let page = load_page(
        &mut client,
        &format!("chrome-extension://{id}/page.html"),
        Duration::from_secs(10),
    );
    let result = poll_until("the extension fetch", || {
        let result = evaluate(
            &mut client,
            &page,
            "document.documentElement.dataset.result",
        );
        (result == json!("ok")).then_some(result)
    });
    assert_eq!(result, json!("ok"), "the host grant admits the response");

    let session = load_page(
        &mut client,
        &format!("http://{}/", web.address()),
        Duration::from_secs(10),
    );
    let result = poll_until("the web page fetch", || {
        let result = evaluate(
            &mut client,
            &session,
            "document.documentElement.dataset.result",
        );
        (result == json!("blocked")).then_some(result)
    });
    assert_eq!(result, json!("blocked"), "a web page still needs CORS");
}

const SURFACE_POPUP_SCRIPT: &str = r"
globalThis.surface = (async () => {
  const probe = {
    windows: typeof chrome.windows,
    commands: typeof chrome.commands,
    hasOnCommand: chrome.commands !== undefined &&
      chrome.commands.onCommand instanceof Object,
  };
  const all = await chrome.windows.getAll({ populate: true });
  probe.windowCount = all.length;
  probe.populated = all.every((window) => Array.isArray(window.tabs));
  probe.types = all.map((window) => window.type);
  const current = await chrome.windows.getCurrent();
  probe.currentType = current.type;
  probe.currentFocused = current.focused;
  probe.getById = (await chrome.windows.get(current.id)).id === current.id;
  probe.missing = await chrome.windows.get(999).then(() => null, (error) => error.message);
  probe.badUpdate = await chrome.windows.update(current.id, { state: 'maximized' })
    .then(() => null, (error) => error.message);
  const commands = await chrome.commands.getAll();
  probe.commandNames = commands.map((command) => command.name);
  probe.commandDescriptions = commands.map((command) => command.description);
  probe.commandShortcut = commands[0] ? commands[0].shortcut : null;
  const level = await chrome.storage.session.setAccessLevel({
    accessLevel: 'TRUSTED_AND_UNTRUSTED_CONTEXTS',
  });
  probe.setAccessLevel = level === undefined || level === null;
  probe.popupUrl = chrome.runtime.getURL('popup.html');
  const allTabs = await chrome.tabs.query({});
  const active = await chrome.tabs.query({ active: true, currentWindow: true });
  probe.tabUrls = allTabs.map((tab) => tab.url);
  probe.activeUrls = active.map((tab) => tab.url);
  probe.activeCount = active.length;
  probe.popupWindows = (await chrome.windows.getAll({ windowTypes: ['popup'] })).length;
  probe.normalWindows = (await chrome.windows.getAll({ windowTypes: ['normal'] })).length;
  const created = await chrome.windows.create({ url: ['about:blank'] });
  probe.createdType = created.type;
  probe.createdHasTabs = Array.isArray(created.tabs) && created.tabs.length >= 1;
  probe.removeMissing = await chrome.windows.remove(999)
    .then(() => null, (error) => error.message);
  return JSON.stringify(probe);
})().catch((error) => JSON.stringify({ failed: String(error) }));
";

const SURFACE_BACKGROUND_SCRIPT: &str = r"
chrome.commands.onCommand.addListener((command) => {
  chrome.storage.session.set({ command });
});
chrome.runtime.onInstalled.addListener((details) => {
  chrome.storage.session.set({ installedReason: details.reason });
});
";

fn write_api_surface_extension(root: &Path) {
    std::fs::create_dir_all(root).expect("extension dir");
    std::fs::write(
        root.join("manifest.json"),
        br#"{"manifest_version": 3, "name": "API Surface Extension", "version": "1.0",
            "permissions": ["storage", "tabs"],
            "background": {"service_worker": "background.js", "type": "module"},
            "commands": {"probe-command": {
                "suggested_key": {"default": "Ctrl+Shift+Y"},
                "description": "Run the probe"
            }},
            "action": {"default_popup": "popup.html"}}"#,
    )
    .expect("manifest");
    std::fs::write(
        root.join("popup.html"),
        b"<!doctype html><title>Surface popup</title><script src=\"popup.js\"></script>",
    )
    .expect("popup");
    std::fs::write(root.join("popup.js"), SURFACE_POPUP_SCRIPT.as_bytes()).expect("popup script");
    std::fs::write(
        root.join("background.js"),
        SURFACE_BACKGROUND_SCRIPT.as_bytes(),
    )
    .expect("background script");
}

fn trigger_popup(client: &mut cdp::Client, extension: &str, tab: &str) -> (String, String) {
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
    let session = attach(client, &popup);
    wait_for_page_url(
        client,
        &session,
        &format!("chrome-extension://{extension}/popup.html"),
        Duration::from_secs(10),
    );
    (popup, session)
}

// https://developer.chrome.com/docs/extensions/reference/api/windows — uBOL reads every window, and its popup asks tabs.query for the tab that opened it.
#[test]
fn the_windows_and_commands_namespaces_answer_and_the_popup_queries_its_source_tab() {
    let mut fixture = Fixture::new("tinybrowser-extension-surface");
    let root = fixture.data().join("surface-extension");
    write_api_surface_extension(&root);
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
    let (_, session) = trigger_popup(&mut client, &extension, &tab);

    let probe = poll_until("the API surface probe", || {
        let value = evaluate(
            &mut client,
            &session,
            "globalThis.surface === undefined ? null : globalThis.surface",
        );
        let probe: serde_json::Value = serde_json::from_str(value.as_str()?).expect("probe json");
        probe["failed"].is_null().then_some(probe)
    });
    assert_eq!(probe["windows"], json!("object"), "{probe}");
    assert_eq!(probe["commands"], json!("object"), "{probe}");
    assert_eq!(probe["hasOnCommand"], json!(true), "{probe}");
    assert!(probe["windowCount"].as_i64().unwrap_or(0) >= 1, "{probe}");
    assert_eq!(probe["populated"], json!(true), "{probe}");
    assert_eq!(probe["types"], json!(["normal"]), "{probe}");
    assert_eq!(probe["currentType"], json!("normal"), "{probe}");
    assert_eq!(probe["currentFocused"], json!(true), "{probe}");
    assert_eq!(probe["getById"], json!(true), "{probe}");
    assert_eq!(
        probe["missing"],
        json!("No window with id: 999."),
        "{probe}"
    );
    assert!(
        probe["badUpdate"]
            .as_str()
            .is_some_and(|message| message.contains("state")),
        "{probe}"
    );
    assert_eq!(probe["commandNames"], json!(["probe-command"]), "{probe}");
    assert_eq!(
        probe["commandDescriptions"],
        json!(["Run the probe"]),
        "{probe}"
    );
    assert_eq!(probe["commandShortcut"], json!(""), "{probe}");
    assert_eq!(probe["setAccessLevel"], json!(true), "{probe}");
    assert_eq!(probe["activeCount"], json!(1), "{probe}");
    assert_eq!(probe["activeUrls"], json!(["about:blank"]), "{probe}");
    let popup_url = probe["popupUrl"].as_str().expect("popup url");
    assert!(
        probe["tabUrls"]
            .as_array()
            .expect("tab urls")
            .iter()
            .all(|url| url.as_str() != Some(popup_url)),
        "a popup is not a tab: {probe}"
    );
    assert_eq!(probe["popupWindows"], json!(0), "{probe}");
    assert_eq!(probe["normalWindows"], json!(1), "{probe}");
    assert_eq!(probe["createdType"], json!("normal"), "{probe}");
    assert_eq!(probe["createdHasTabs"], json!(true), "{probe}");
    assert_eq!(
        probe["removeMissing"],
        json!("No window with id: 999."),
        "{probe}"
    );
}

const CAPTURE_POPUP_SCRIPT: &str = r"
globalThis.capture = (async () => {
  const active = await chrome.tabs.query({ active: true, currentWindow: true });
  const tab = active[0];
  const probe = { activeUrl: tab === undefined || tab.url === undefined ? null : tab.url };
  probe.zoom = await chrome.tabs.getZoom(tab.id).then(
    (factor) => factor,
    (error) => error.message);
  probe.capture = await chrome.tabs.captureVisibleTab().then(
    (dataUrl) => (typeof dataUrl === 'string' ? dataUrl.slice(0, 30) : null),
    (error) => error.message);
  return JSON.stringify(probe);
})().catch((error) => JSON.stringify({ failed: String(error) }));
";

fn write_capture_popup_extension(root: &Path) {
    std::fs::create_dir_all(root).expect("extension dir");
    std::fs::write(
        root.join("manifest.json"),
        br#"{"manifest_version": 3, "name": "Capture Popup", "version": "1.0",
            "permissions": ["tabs"], "host_permissions": ["<all_urls>"],
            "action": {"default_popup": "popup.html"}}"#,
    )
    .expect("manifest");
    std::fs::write(
        root.join("popup.html"),
        b"<!doctype html><title>Capture popup</title><script src=\"popup.js\"></script>",
    )
    .expect("popup");
    std::fs::write(root.join("popup.js"), CAPTURE_POPUP_SCRIPT.as_bytes()).expect("popup script");
}

// https://developer.chrome.com/docs/extensions/reference/api/tabs#method-captureVisibleTab — a popup is not a tab, so it captures the page it covers and receives the image as a data URL.
#[test]
fn a_popup_captures_the_tab_it_covers_as_a_data_url() {
    let mut fixture = Fixture::new("tinybrowser-extension-capture-popup");
    let root = fixture.data().join("capture-popup-extension");
    write_capture_popup_extension(&root);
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

    let server = TestServer::start(
        vec![(
            "/",
            ok("text/html", b"<!doctype html><title>Capture page</title>"),
        )],
        None,
    );
    let page = format!("http://{}/", server.address());
    let created = client
        .call("Target.createTarget", &json!({"url": "about:blank"}), None)
        .expect("create");
    let tab = created["targetId"].as_str().expect("target id").to_owned();
    let web = attach(&mut client, &tab);
    client
        .call("Page.navigate", &json!({"url": &page}), Some(&web))
        .expect("navigate");
    crate::fixture::wait_for_load(&mut client, &web, Duration::from_secs(10));

    let (_, popup) = trigger_popup(&mut client, &extension, &tab);
    let probe = poll_until("the capture popup", || {
        let value = evaluate(
            &mut client,
            &popup,
            "globalThis.capture === undefined ? null : globalThis.capture",
        );
        let probe: serde_json::Value = serde_json::from_str(value.as_str()?).expect("probe json");
        probe["failed"].is_null().then_some(probe)
    });
    assert_eq!(probe["activeUrl"], json!(page), "{probe}");
    assert_eq!(probe["zoom"].as_f64(), Some(1.0), "{probe}");
    assert!(
        probe["capture"]
            .as_str()
            .is_some_and(|url| url.starts_with("data:image/png;base64,")),
        "captureVisibleTab returns a PNG data URL: {probe}"
    );
}

// https://developer.chrome.com/docs/extensions/reference/api/commands#event-onCommand — an install recorded while the browser was stopped delivers onInstalled when the profile loads.

#[test]
fn a_cli_install_activates_on_the_next_daemon_start() {
    let mut fixture = Fixture::new("tinybrowser-extension-pending-install");
    let root = fixture.data().join("pending-extension");
    write_api_surface_extension(&root);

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
    assert_eq!(id.len(), 32, "{id}");

    fixture.spawn_daemon();
    fixture.wait_json();
    let mut client = fixture.connect();
    let ids = extension_ids(&mut client);
    assert!(ids.contains(&id), "{ids:?}");

    let created = client
        .call("Target.createTarget", &json!({"url": "about:blank"}), None)
        .expect("create");
    let tab = created["targetId"].as_str().expect("target id").to_owned();
    let (_, session) = trigger_popup(&mut client, &id, &tab);

    let stored = poll_until("the pending install", || {
        let value = evaluate(
            &mut client,
            &session,
            "chrome.storage.session.get(null).then((items) => JSON.stringify(items))",
        );
        let items: serde_json::Value = serde_json::from_str(value.as_str()?).expect("storage json");
        (items["installedReason"] == json!("install")).then_some(items)
    });
    assert_eq!(stored["installedReason"], json!("install"));
}

fn web_store_reachable() -> bool {
    use std::net::{TcpStream, ToSocketAddrs};
    let Ok(addresses) = "clients2.google.com:443".to_socket_addrs() else {
        return false;
    };
    addresses
        .into_iter()
        .any(|address| TcpStream::connect_timeout(&address, Duration::from_secs(2)).is_ok())
}

const UBOL: &str = "ddkjiahejlhfcafbddmgiahcphecmpfh";

struct Ubol {
    client: cdp::Client,
    server: TestServer,
    tab: String,
    web: String,
    page_url: String,
}

// https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest — uBlock Origin Lite installs from the Web Store, its rules block an ad request, its complete mode hides a generic ad element, and its popup turns filtering off for the site.
#[test]
fn ublock_origin_lite_blocks_ads_hides_elements_and_disables_the_site() {
    if !web_store_reachable() {
        eprintln!(
            "skipping the live uBlock Origin Lite test: clients2.google.com:443 is unreachable"
        );
        return;
    }
    let mut fixture = Fixture::new("tinybrowser-extension-ubol");
    let mut run = ubol_start(&mut fixture);
    ubol_ad_blocked(&mut run);
    let popup = ubol_enable_complete(&mut run);
    ubol_turn_off(&mut run, &popup);
}

fn ubol_start(fixture: &mut Fixture) -> Ubol {
    let install = run_cli(
        fixture,
        &[
            "extension",
            "install",
            "--web-store",
            UBOL,
            "--grant-declared",
        ],
    );
    assert!(
        install.status.success(),
        "the Web Store install failed: {}",
        String::from_utf8_lossy(&install.stderr)
    );
    assert_eq!(cli_stdout(&install), UBOL);

    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("the uBOL test listener");
    let port = listener
        .local_addr()
        .expect("the uBOL test listener address")
        .port();
    let page = format!(
        r#"<!doctype html><title>uBOL page</title>
<div id="ad-banner-1" style="width:20px;height:20px;background:red">ad</div>
<script src="http://doubleclick.net:{port}/ads.js"
  onerror="document.documentElement.dataset.ad='blocked'"
  onload="document.documentElement.dataset.ad='loaded'"></script>
<script>
  addEventListener('load', () => setTimeout(() => {{
    if (window.__adLoaded !== true) {{
      document.documentElement.dataset.ad = 'blocked';
    }}
  }}, 500));
</script>"#
    );
    let server = TestServer::serve_on(
        listener,
        vec![
            ("/", ok("text/html", page.as_bytes())),
            (
                "/ads.js",
                ok(
                    "text/javascript",
                    b"window.__adLoaded = true; document.documentElement.dataset.ad = 'loaded';",
                ),
            ),
        ],
    );
    let page_url = format!("http://127.0.0.1:{port}/");

    fixture.spawn_daemon_args(&["--resolve=doubleclick.net=127.0.0.1"], &[]);
    fixture.wait_json();
    let mut client = fixture.connect();
    wait_for_service_worker(
        &mut client,
        Some(&format!("chrome-extension://{UBOL}/js/background.js")),
        "uBlock Origin Lite's service worker never started",
    );

    let created = client
        .call("Target.createTarget", &json!({"url": "about:blank"}), None)
        .expect("create");
    let tab = created["targetId"].as_str().expect("target id").to_owned();
    let web = attach(&mut client, &tab);
    client
        .call("Page.navigate", &json!({"url": &page_url}), Some(&web))
        .expect("navigate");
    crate::fixture::wait_for_load(&mut client, &web, Duration::from_secs(15));

    Ubol {
        client,
        server,
        tab,
        web,
        page_url,
    }
}

fn ubol_ad_blocked(run: &mut Ubol) {
    let ad = poll_until("the uBlock Origin Lite ad request outcome", || {
        let value = evaluate(
            &mut run.client,
            &run.web,
            "document.documentElement.dataset.ad || ''",
        );
        (value.as_str() == Some("blocked")).then_some(value)
    });
    assert_eq!(ad, json!("blocked"), "uBOL never blocked the ad script");
    assert_eq!(
        run.server.history("/ads.js").len(),
        0,
        "the blocked ad script reached the network"
    );
}

fn ubol_enable_complete(run: &mut Ubol) -> String {
    let (_, popup) = trigger_popup(&mut run.client, UBOL, &run.tab);
    let level = poll_until("the uBlock Origin Lite popup toggle", || {
        let value = evaluate(
            &mut run.client,
            &popup,
            "(() => { const s = document.querySelector('.filteringModeSlider'); return s ? s.dataset.level : null; })()",
        );
        value.as_str().map(ToOwned::to_owned)
    });
    assert!(
        matches!(level.as_str(), "0" | "1" | "2" | "3"),
        "the popup did not show a filtering level: {level}"
    );
    assert_eq!(
        evaluate(
            &mut run.client,
            &popup,
            "document.querySelector('#hostname').textContent"
        ),
        json!("127.0.0.1"),
        "the popup did not show the site"
    );

    click_popup_level(&mut run.client, &popup, 3);
    poll_until("uBlock Origin Lite complete filtering", || {
        let value = evaluate(
            &mut run.client,
            &popup,
            "chrome.runtime.sendMessage({ what: 'getFilteringMode', hostname: '127.0.0.1' })",
        );
        (value == json!(3)).then_some(value)
    });
    // https://developer.chrome.com/docs/extensions/reference/api/scripting#method-registerContentScripts — uBOL injects cosmetic filters through a registered content script, so wait for the registration before loading the page.
    poll_until("uBlock Origin Lite registered content scripts", || {
        let value = evaluate(
            &mut run.client,
            &popup,
            "chrome.runtime.sendMessage({ what: 'getRegisteredContentScripts' })",
        );
        value
            .as_array()
            .is_some_and(|scripts| scripts.contains(&json!("css-generic-some")))
            .then_some(value)
    });
    let filtered = load_page(&mut run.client, &run.page_url, Duration::from_secs(15));
    assert_eq!(
        evaluate(
            &mut run.client,
            &filtered,
            "document.documentElement.dataset.ad"
        ),
        json!("blocked"),
        "uBOL did not block the ad script in complete mode"
    );
    poll_until("the uBlock Origin Lite cosmetic filter", || {
        let value = evaluate(
            &mut run.client,
            &filtered,
            "getComputedStyle(document.getElementById('ad-banner-1')).display",
        );
        (value == json!("none")).then_some(value)
    });
    popup
}

fn ubol_turn_off(run: &mut Ubol, popup: &str) {
    let requested = run.server.history("/ads.js").len();
    click_popup_level(&mut run.client, popup, 0);
    poll_until("uBlock Origin Lite filtering off for the site", || {
        let value = evaluate(
            &mut run.client,
            popup,
            "chrome.runtime.sendMessage({ what: 'getFilteringMode', hostname: '127.0.0.1' })",
        );
        (value == json!(0)).then_some(value)
    });
    // https://developer.chrome.com/docs/extensions/reference/api/scripting#method-unregisterContentScripts — uBOL drops the cosmetic injector for the site before the popup reloads the tab.
    poll_until(
        "uBlock Origin Lite to drop the site's cosmetic injector",
        || {
            let value = evaluate(
                &mut run.client,
                popup,
                "chrome.runtime.sendMessage({ what: 'getRegisteredContentScripts' })",
            );
            value
                .as_array()
                .is_some_and(|scripts| !scripts.contains(&json!("css-generic-some")))
                .then_some(value)
        },
    );
    let unfiltered = load_page(&mut run.client, &run.page_url, Duration::from_secs(15));
    let ad = poll_until("the unfiltered ad request", || {
        let value = evaluate(
            &mut run.client,
            &unfiltered,
            "document.documentElement.dataset.ad",
        );
        (value == json!("loaded")).then_some(value)
    });
    assert_eq!(
        ad,
        json!("loaded"),
        "the ad still failed after filtering was off"
    );
    assert!(
        run.server.history("/ads.js").len() > requested,
        "the unfiltered ad script never reached the network"
    );
    assert_ne!(
        evaluate(
            &mut run.client,
            &unfiltered,
            "getComputedStyle(document.getElementById('ad-banner-1')).display"
        ),
        json!("none"),
        "the ad element stayed hidden after filtering was off"
    );
}

fn click_popup_level(client: &mut cdp::Client, session: &str, level: u8) {
    let rect = evaluate(
        client,
        session,
        &format!(
            "(() => {{ const el = document.querySelector('.filteringModeSlider span[data-level=\"{level}\"]'); const r = el.getBoundingClientRect(); return {{ x: r.left + r.width / 2, y: r.top + r.height / 2 }}; }})()"
        ),
    );
    let x = rect["x"].as_f64().expect("the toggle x coordinate");
    let y = rect["y"].as_f64().expect("the toggle y coordinate");
    for kind in ["mousePressed", "mouseReleased"] {
        client
            .call(
                "Input.dispatchMouseEvent",
                &json!({"type": kind, "x": x, "y": y, "button": "left", "clickCount": 1}),
                Some(session),
            )
            .expect("dispatch the popup click");
    }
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
    wait_for_page_url(
        &mut client,
        &session,
        &format!("chrome-extension://{extension}/popup.html"),
        Duration::from_secs(10),
    );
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

// https://developer.chrome.com/docs/extensions/reference/api — daemon.json may still name the process `daemon stop` just ended, so drop the record before waiting for the replacement.
fn restart_daemon(fixture: &mut Fixture, extra: &[&str], env: &[(&str, &str)]) {
    let stopped = run_cli(fixture, &["daemon", "stop"]);
    assert!(stopped.status.success(), "{stopped:?}");
    let _ = std::fs::remove_file(fixture.runtime().join("tinybrowser/default/daemon.json"));
    fixture.spawn_daemon_args(extra, env);
    let _ = fixture.wait_json();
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

    let status = cli_stdout(&run_cli(&fixture, &["daemon", "status"]));
    assert!(
        status.contains("\"ready\":true") || status.contains("\"ready\": true"),
        "daemon status reads readiness over BiDi: {status}"
    );
    let removed = client.call("Tinybrowser.getExtensions", &json!({}), None);
    assert!(
        removed.is_err(),
        "the Tinybrowser CDP domain is gone: {removed:?}"
    );

    let created = client
        .call("Target.createTarget", &json!({"url": "about:blank"}), None)
        .expect("create");
    let tab = created["targetId"].as_str().expect("target id").to_owned();
    let popup = cli_stdout(&run_cli(
        &fixture,
        &["extension", "trigger-action", &id, "--tab", &tab],
    ));
    let session = attach(&mut client, &popup);
    wait_for_page_url(
        &mut client,
        &session,
        &format!("chrome-extension://{id}/popup.html"),
        Duration::from_secs(10),
    );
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

// https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#type-RuleAction — an allowAllRequests rule covers every subresource request made from the frame it matched.
#[test]
fn declarative_allow_all_requests_rules_allow_a_frames_subresources() {
    let mut fixture = Fixture::new("tinybrowser-extension-dnr-allow-all");
    let server = TestServer::start(
        vec![
            (
                "/page",
                ok(
                    "text/html",
                    b"<!doctype html><title>Allow all</title><script src=\"/blocked.js\"></script>",
                ),
            ),
            (
                "/blocked.js",
                ok(
                    "text/javascript",
                    b"document.documentElement.dataset.blocked = 'loaded';",
                ),
            ),
        ],
        None,
    );
    let root = fixture.data().join("allow-all-extension");
    write_allow_all_extension(&root);
    fixture.spawn_daemon_args(
        &[
            "--extension",
            root.to_str().expect("utf8 path"),
            "--extension-grant-declared",
        ],
        &[],
    );
    let _ = fixture.wait_json();
    let mut client = fixture.connect();
    let id = extension_ids(&mut client)
        .into_iter()
        .next()
        .expect("the extension id");
    let popup = load_page(
        &mut client,
        &format!("chrome-extension://{id}/popup.html"),
        Duration::from_secs(10),
    );
    let page = format!("http://{}/page", server.address());
    let host = server.address().ip().to_string();

    assert_eq!(
        allow_all_page_state(&mut client, &page),
        json!("blocked"),
        "the static rule blocks the script"
    );
    assert!(
        !server.requested("/blocked.js"),
        "the blocked script reached the server"
    );

    let added = evaluate(
        &mut client,
        &popup,
        &format!(
            "chrome.declarativeNetRequest.updateDynamicRules({{addRules: [{{
                id: 1, priority: 2, action: {{type: 'allowAllRequests'}},
                condition: {{requestDomains: ['{host}'], resourceTypes: ['main_frame']}}
            }}]}}).then(() => 'ok', error => error.message)"
        ),
    );
    assert_eq!(added, json!("ok"), "the allow-all rule was rejected");

    assert_eq!(
        allow_all_page_state(&mut client, &page),
        json!("loaded"),
        "the frame's allow list did not reach its script request"
    );
    assert_eq!(
        server.history("/blocked.js").len(),
        1,
        "the allowed script did not reach the server"
    );

    evaluate(
        &mut client,
        &popup,
        "chrome.declarativeNetRequest.updateDynamicRules({removeRuleIds: [1]})",
    );
    assert_eq!(
        allow_all_page_state(&mut client, &page),
        json!("blocked"),
        "removing the allow-all rule restores the block"
    );
    assert_eq!(
        server.history("/blocked.js").len(),
        1,
        "the script loaded again after the allow-all rule was removed"
    );
}

fn allow_all_page_state(client: &mut cdp::Client, page: &str) -> serde_json::Value {
    let session = load_page(client, page, Duration::from_secs(10));
    evaluate(
        client,
        &session,
        "document.documentElement.dataset.blocked || 'blocked'",
    )
}

fn write_allow_all_extension(root: &Path) {
    std::fs::create_dir_all(root).expect("extension dir");
    std::fs::write(
        root.join("manifest.json"),
        br#"{"manifest_version": 3, "name": "Allow All Extension", "version": "1.0",
            "permissions": ["declarativeNetRequest"],
            "host_permissions": ["<all_urls>"],
            "action": {"default_popup": "popup.html"},
            "declarative_net_request": {"rule_resources": [
                {"id": "main", "enabled": true, "path": "rules.json"}]}}"#,
    )
    .expect("manifest");
    std::fs::write(
        root.join("rules.json"),
        br#"[{"id": 2, "priority": 1, "action": {"type": "block"},
             "condition": {"urlFilter": "/blocked.js", "resourceTypes": ["script"]}}]"#,
    )
    .expect("rules");
    std::fs::write(
        root.join("popup.html"),
        b"<!doctype html><title>Allow All popup</title>",
    )
    .expect("popup");
}

// https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest
// https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/declarative_net_request/rules_monitor_service.cc;l=581 — a disabled ruleset is not parsed until it is enabled, so its invalid JSON does not fail the load
#[test]
fn declarative_net_request_api_updates_rulesets_and_the_namespace_needs_the_permission() {
    let mut fixture = Fixture::new("tinybrowser-extension-dnr-api");
    let server = TestServer::start(
        vec![
            (
                "/page",
                ok(
                    "text/html",
                    b"<!doctype html><title>DNR API</title><img src=\"/static-blocked.png\"><img src=\"/dynamic-blocked.png\">",
                ),
            ),
            ("/static-blocked.png", ok("image/png", PIXEL)),
            ("/dynamic-blocked.png", ok("image/png", PIXEL)),
        ],
        None,
    );
    let dnr_root = fixture.data().join("dnr-api-extension");
    write_dnr_api_extension(&dnr_root);
    let plain_root = fixture.data().join("plain-extension");
    write_popup_extension(&plain_root);
    fixture.spawn_daemon_args(
        &[
            "--extension",
            dnr_root.to_str().expect("utf8 path"),
            "--extension",
            plain_root.to_str().expect("utf8 path"),
            "--extension-grant-declared",
        ],
        &[],
    );
    let _ = fixture.wait_json();
    let mut client = fixture.connect();

    let mut dnr_popup = None;
    let mut plain_popup = None;
    for id in extension_ids(&mut client) {
        let url = format!("chrome-extension://{id}/popup.html");
        let session = load_page(&mut client, &url, Duration::from_secs(10));
        let name = evaluate(&mut client, &session, "chrome.runtime.getManifest().name");
        match name.as_str() {
            Some("DNR API Extension") => dnr_popup = Some(session),
            Some("Popup Extension") => plain_popup = Some(session),
            _ => panic!("unexpected extension name: {name}"),
        }
    }
    let dnr_popup = dnr_popup.expect("the DNR extension popup");
    let plain_popup = plain_popup.expect("the plain extension popup");
    assert_eq!(
        evaluate(
            &mut client,
            &plain_popup,
            "typeof chrome.declarativeNetRequest",
        ),
        json!("undefined"),
        "a manifest without a DNR permission has no namespace"
    );

    let page = format!("http://{}/page", server.address());
    let _ = load_page(&mut client, &page, Duration::from_secs(10));
    let _ = server.wait_count("/dynamic-blocked.png", 1);
    assert!(
        !server.requested("/static-blocked.png"),
        "the enabled static ruleset blocks the image"
    );

    let state = evaluate(&mut client, &dnr_popup, DNR_API_SCRIPT);
    assert_dnr_api_state(&state);

    let _ = load_page(&mut client, &page, Duration::from_secs(10));
    let _ = server.wait_count("/static-blocked.png", 1);
    assert_eq!(
        server.history("/dynamic-blocked.png").len(),
        1,
        "the dynamic rule blocks the image on the next load"
    );
}

fn assert_dnr_api_state(state: &serde_json::Value) {
    assert_eq!(state["present"], json!(true));
    assert_eq!(
        state["constants"],
        json!([30000, 5000, 5000, 5000, 1000, 30000, 100, 50])
    );
    assert_eq!(
        state["dynamicRules"],
        json!([{
            "id": 1,
            "action": {"type": "block"},
            "condition": {"urlFilter": "/dynamic-blocked", "resourceTypes": ["image"]},
        }]),
        "dynamic rules read back in the normalized form"
    );
    assert_eq!(state["filtered"], state["dynamicRules"]);
    assert_eq!(state["emptyFilter"], json!([]));
    assert_eq!(state["beforeEnable"], json!(["main"]));
    assert_eq!(
        state["afterEnable"],
        json!(["extra", "main"]),
        "a manifest-disabled ruleset enables and reads back"
    );
    assert_eq!(
        state["extraMatched"],
        json!({"matchedRules": [{"ruleId": 1, "rulesetId": "extra"}]}),
        "the rules of a ruleset that was disabled at load are applied once it is enabled"
    );
    assert_eq!(state["disabled"], json!([1]));
    assert_eq!(
        state["unknownRuleset"],
        json!("Invalid ruleset id: missing.")
    );
    assert_eq!(state["enabled"], json!([]));
    assert_eq!(state["available"], json!(330_000));
    assert_eq!(state["supported"], json!({"isSupported": true}));
    assert_eq!(
        state["syntax"],
        json!({"isSupported": false, "reason": "syntaxError"})
    );
    assert_eq!(
        state["memory"],
        json!({"isSupported": false, "reason": "memoryLimitExceeded"})
    );
    assert_eq!(
        state["matched"],
        json!({"matchedRules": [{"ruleId": 1, "rulesetId": "_dynamic"}]})
    );
    assert_eq!(state["invalidUrl"], json!("Invalid test request URL."));
    assert_eq!(
        state["tabUpdate"],
        json!("Cannot increment action count unless displaying action count as badge text.")
    );
    assert_eq!(state["limit"], json!("Dynamic unsafe rule count exceeded."));
}

fn write_dnr_api_extension(root: &Path) {
    std::fs::create_dir_all(root).expect("extension dir");
    std::fs::write(
        root.join("manifest.json"),
        br#"{"manifest_version": 3, "name": "DNR API Extension", "version": "1.0",
            "permissions": ["declarativeNetRequest"],
            "host_permissions": ["<all_urls>"],
            "action": {"default_popup": "popup.html"},
            "declarative_net_request": {"rule_resources": [
                {"id": "main", "enabled": true, "path": "rules.json"},
                {"id": "extra", "enabled": false, "path": "extra-rules.json"},
                {"id": "broken", "enabled": false, "path": "broken-rules.json"}]}}"#,
    )
    .expect("manifest");
    std::fs::write(
        root.join("rules.json"),
        br#"[{"id": 1, "priority": 1, "action": {"type": "block"},
             "condition": {"urlFilter": "/static-blocked", "resourceTypes": ["image"]}}]"#,
    )
    .expect("rules");
    std::fs::write(
        root.join("extra-rules.json"),
        br#"[{"id": 1, "priority": 1, "action": {"type": "block"},
             "condition": {"urlFilter": "/extra-blocked", "resourceTypes": ["image"]}}]"#,
    )
    .expect("extra rules");
    std::fs::write(root.join("broken-rules.json"), b"not json").expect("broken rules");
    std::fs::write(
        root.join("popup.html"),
        b"<!doctype html><title>DNR popup</title>",
    )
    .expect("popup");
}

const DNR_API_SCRIPT: &str = r"(async () => {
  const dnr = chrome.declarativeNetRequest;
  const present = typeof dnr === 'object' && dnr !== null;
  if (!present) {
    return {present};
  }
  const constants = [
    dnr.MAX_NUMBER_OF_DYNAMIC_RULES,
    dnr.MAX_NUMBER_OF_UNSAFE_DYNAMIC_RULES,
    dnr.MAX_NUMBER_OF_SESSION_RULES,
    dnr.MAX_NUMBER_OF_UNSAFE_SESSION_RULES,
    dnr.MAX_NUMBER_OF_REGEX_RULES,
    dnr.GUARANTEED_MINIMUM_STATIC_RULES,
    dnr.MAX_NUMBER_OF_STATIC_RULESETS,
    dnr.MAX_NUMBER_OF_ENABLED_STATIC_RULESETS,
  ];
  await dnr.updateDynamicRules({addRules: [{
    id: 1,
    priority: 1,
    action: {type: 'block'},
    condition: {urlFilter: '/dynamic-blocked', resourceTypes: ['image']},
  }]});
  const dynamicRules = await dnr.getDynamicRules();
  const filtered = await dnr.getDynamicRules({ruleIds: [1]});
  const emptyFilter = await dnr.getDynamicRules({ruleIds: []});
  const beforeEnable = await dnr.getEnabledRulesets();
  await dnr.updateEnabledRulesets({enableRulesetIds: ['extra']});
  const afterEnable = (await dnr.getEnabledRulesets()).sort();
  const extraMatched = await dnr.testMatchOutcome({
    url: 'https://extra-blocked.example/path',
    type: 'image',
    method: 'get',
  });
  await dnr.updateStaticRules({rulesetId: 'main', disableRuleIds: [1]});
  const disabled = await dnr.getDisabledRuleIds({rulesetId: 'main'});
  const unknownRuleset = await dnr.getDisabledRuleIds({rulesetId: 'missing'})
      .then(() => null, error => error.message);
  await dnr.updateEnabledRulesets({disableRulesetIds: ['main', 'extra']});
  const enabled = await dnr.getEnabledRulesets();
  const available = await dnr.getAvailableStaticRuleCount();
  const supported = await dnr.isRegexSupported({regex: '[0-9]+'});
  const syntax = await dnr.isRegexSupported({regex: '[a-9]+'});
  const memory = await dnr.isRegexSupported({regex: '[0-9]+'.repeat(1000)});
  const matched = await dnr.testMatchOutcome({
    url: 'https://dynamic-blocked.example/path',
    type: 'image',
    method: 'get',
  });
  const invalidUrl = await dnr.testMatchOutcome({url: 'http:://x.example', type: 'image'})
      .then(() => null, error => error.message);
  await dnr.setExtensionActionOptions({displayActionCountAsBadgeText: true});
  const tabUpdate = await dnr.setExtensionActionOptions({
    displayActionCountAsBadgeText: true,
    tabUpdate: {tabId: 1, increment: 1},
  }).then(() => null, error => error.message);
  const unsafe = Array.from({length: 5001}, (_, index) => ({
    id: index + 2,
    action: {type: 'redirect', redirect: {url: 'https://example.test/'}},
    condition: {urlFilter: 'x'},
  }));
  const limit = await dnr.updateDynamicRules({addRules: unsafe})
      .then(() => null, error => error.message);
  return {
    present,
    constants,
    dynamicRules,
    filtered,
    emptyFilter,
    beforeEnable,
    afterEnable,
    extraMatched,
    disabled,
    unknownRuleset,
    enabled,
    available,
    supported,
    syntax,
    memory,
    matched,
    invalidUrl,
    tabUpdate,
    limit,
  };
})()";

fn bidi_runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime")
}

async fn bidi_connect(fixture: &Fixture) -> (BidiSocket, u64) {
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

// https://w3c.github.io/webdriver-bidi/#protocol-modules — a vendor-prefixed module carries the install grant and the listing fields no standard command has
#[test]
fn the_bidi_vendor_commands_install_list_trigger_and_uninstall() {
    let mut fixture = Fixture::new("tinybrowser-extension-bidi");
    let root = fixture.data().join("bidi-extension");
    write_popup_extension(&root);
    fixture.spawn_daemon();
    let _ = fixture.wait_json();

    bidi_runtime().block_on(async {
        let (mut socket, mut next_id) = bidi_connect(&fixture).await;
        let installed = bidi_call(
            &mut socket,
            &mut next_id,
            "tinybrowser:webExtension.install",
            json!({
                "extensionData": {"type": "path", "path": root.to_str().expect("utf8 path")},
                "grant": "declared",
            }),
        )
        .await;
        let extension = installed["result"]["extension"]
            .as_str()
            .unwrap_or_else(|| panic!("install failed: {installed}"))
            .to_owned();
        assert_eq!(extension.len(), 32, "{installed}");

        let listed = bidi_call(
            &mut socket,
            &mut next_id,
            "tinybrowser:webExtension.getExtensions",
            json!({}),
        )
        .await;
        let entries = listed["result"]["extensions"]
            .as_array()
            .expect("extensions");
        assert_eq!(entries.len(), 1, "{listed}");
        assert_eq!(entries[0]["id"], json!(extension));
        assert_eq!(entries[0]["name"], json!("Popup Extension"));
        assert_eq!(entries[0]["version"], json!("1.0"));
        assert_eq!(entries[0]["lifetime"], json!("persistent"));
        assert_eq!(entries[0]["source"], json!("unpacked"));

        let created = bidi_call(
            &mut socket,
            &mut next_id,
            "browsingContext.create",
            json!({"type": "tab"}),
        )
        .await;
        let context = created["result"]["context"]
            .as_str()
            .expect("context")
            .to_owned();
        let popup = bidi_trigger_action(&mut socket, &mut next_id, &extension, &context).await;
        let popup_url = format!("chrome-extension://{extension}/popup.html");
        assert_trigger_rejects_a_frame_context(&mut socket, &mut next_id, &extension, &context)
            .await;

        let tree = bidi_call(
            &mut socket,
            &mut next_id,
            "browsingContext.getTree",
            json!({}),
        )
        .await;
        let contexts = tree["result"]["contexts"].as_array().expect("contexts");
        let opened = contexts
            .iter()
            .find(|entry| entry["context"] == json!(popup))
            .expect("the popup is a browsing context");
        let url = opened["url"].as_str().expect("popup url");
        assert_eq!(url, popup_url, "{tree}");

        let uninstalled = bidi_call(
            &mut socket,
            &mut next_id,
            "webExtension.uninstall",
            json!({"extension": extension}),
        )
        .await;
        assert_eq!(uninstalled["type"], json!("success"), "{uninstalled}");
        let empty = bidi_call(
            &mut socket,
            &mut next_id,
            "tinybrowser:webExtension.getExtensions",
            json!({}),
        )
        .await;
        assert_eq!(empty["result"]["extensions"], json!([]), "{empty}");

        let ended = bidi_call(&mut socket, &mut next_id, "session.end", json!({})).await;
        assert_eq!(ended["type"], json!("success"), "{ended}");
    });
}

// https://w3c.github.io/webdriver-bidi/#command-webExtension-install — a grant that misses a declared permission names every missing API and host permission
#[test]
fn the_bidi_vendor_install_rejects_a_grant_that_misses_what_the_manifest_declares() {
    let mut fixture = Fixture::new("tinybrowser-extension-bidi-grant");
    let root = fixture.data().join("bidi-declaring-extension");
    write_declaring_extension(&root);
    fixture.spawn_daemon();
    let _ = fixture.wait_json();

    bidi_runtime().block_on(async {
        let (mut socket, mut next_id) = bidi_connect(&fixture).await;
        let rejected = bidi_call(
            &mut socket,
            &mut next_id,
            "tinybrowser:webExtension.install",
            json!({
                "extensionData": {"type": "path", "path": root.to_str().expect("utf8 path")},
                "grant": {"permissions": [], "hostPermissions": []},
            }),
        )
        .await;
        assert_eq!(rejected["error"], json!("invalid argument"), "{rejected}");
        let message = rejected["message"].as_str().expect("message");
        assert!(
            message.contains("API permissions [storage]"),
            "the error names every missing API permission: {message}"
        );
        assert!(
            message.contains("host permissions [https://example.test/*]"),
            "the error names every missing host permission: {message}"
        );

        let listed = bidi_call(
            &mut socket,
            &mut next_id,
            "tinybrowser:webExtension.getExtensions",
            json!({}),
        )
        .await;
        assert_eq!(listed["result"]["extensions"], json!([]), "{listed}");
        bidi_call(&mut socket, &mut next_id, "session.end", json!({})).await;
    });
}

// https://w3c.github.io/webdriver-bidi/#command-session-end — a client's short-lived session must not close the browser or another client's tabs
#[test]
fn a_cli_session_leaves_a_concurrent_bidi_session_and_its_tab_open() {
    let mut fixture = Fixture::new("tinybrowser-extension-bidi-concurrent");
    fixture.spawn_daemon();
    let _ = fixture.wait_json();

    bidi_runtime().block_on(async {
        let (mut socket, mut next_id) = bidi_connect(&fixture).await;
        let created = bidi_call(
            &mut socket,
            &mut next_id,
            "browsingContext.create",
            json!({"type": "tab"}),
        )
        .await;
        let context = created["result"]["context"]
            .as_str()
            .expect("context")
            .to_owned();

        let listed = cli_stdout(&run_cli(&fixture, &["extension", "list", "--json"]));
        assert_eq!(listed, "[]");

        let tree = bidi_call(
            &mut socket,
            &mut next_id,
            "browsingContext.getTree",
            json!({}),
        )
        .await;
        let contexts = tree["result"]["contexts"].as_array().expect("contexts");
        assert!(
            contexts
                .iter()
                .any(|entry| entry["context"] == json!(context)),
            "the CLI session.end must not close another session's tab: {tree}"
        );
        let status = bidi_call(&mut socket, &mut next_id, "session.status", json!({})).await;
        assert_eq!(status["result"]["ready"], json!(true), "{status}");
        bidi_call(&mut socket, &mut next_id, "session.end", json!({})).await;
    });

    let status = cli_stdout(&run_cli(&fixture, &["daemon", "status"]));
    assert!(
        status.contains("\"state\":\"running\""),
        "the daemon survives a client session.end: {status}"
    );
}

// https://w3c.github.io/webdriver-bidi/#event-browsingContext-load — triggerAction opens the popup as a new context before its document commits, so the popup URL is read only after the load that carries it.
async fn bidi_trigger_action(
    socket: &mut BidiSocket,
    next_id: &mut u64,
    extension: &str,
    context: &str,
) -> String {
    let subscribed = bidi_call(
        socket,
        next_id,
        "session.subscribe",
        json!({"events": ["browsingContext.load"]}),
    )
    .await;
    assert_eq!(subscribed["type"], json!("success"), "{subscribed}");
    let (triggered, events) = bidi_call_collecting(
        socket,
        next_id,
        "tinybrowser:webExtension.triggerAction",
        json!({"extension": extension, "context": context}),
    )
    .await;
    let popup = triggered["result"]["context"]
        .as_str()
        .unwrap_or_else(|| panic!("no popup: {triggered}"))
        .to_owned();
    assert_ne!(popup, context);
    let url = format!("chrome-extension://{extension}/popup.html");
    if !bidi_load_for(&events, &popup, &url) {
        bidi_wait_for_load(socket, &popup, &url, Duration::from_secs(10)).await;
    }
    popup
}

async fn assert_trigger_rejects_a_frame_context(
    socket: &mut BidiSocket,
    next_id: &mut u64,
    extension: &str,
    context: &str,
) {
    let framed = bidi_call(
        socket,
        next_id,
        "tinybrowser:webExtension.triggerAction",
        json!({"extension": extension, "context": format!("{context}:f1")}),
    )
    .await;
    assert_eq!(framed["error"], json!("invalid argument"), "{framed}");
}

async fn bidi_call_collecting(
    socket: &mut BidiSocket,
    next_id: &mut u64,
    method: &str,
    params: serde_json::Value,
) -> (serde_json::Value, Vec<serde_json::Value>) {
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
            let reply: serde_json::Value = serde_json::from_str(&text).expect("bidi json");
            if reply["id"] == json!(id) {
                return (reply, events);
            }
            if reply["type"] == json!("event") {
                events.push(reply);
            }
        }
    }
}

async fn bidi_event_within(socket: &mut BidiSocket, window: Duration) -> Option<serde_json::Value> {
    use futures_util::StreamExt as _;

    loop {
        let next = tokio::time::timeout(window, socket.next()).await.ok()?;
        let message = next?.expect("frame");
        if let tokio_tungstenite::tungstenite::Message::Text(text) = message {
            let value: serde_json::Value = serde_json::from_str(&text).expect("bidi json");
            if value["type"] == json!("event") {
                return Some(value);
            }
        }
    }
}

async fn bidi_event_for_context(
    socket: &mut BidiSocket,
    context: &str,
    window: Duration,
) -> serde_json::Value {
    loop {
        let event = bidi_event_within(socket, window)
            .await
            .unwrap_or_else(|| panic!("no event for {context}"));
        if event["params"]["context"] == json!(context) {
            return event;
        }
    }
}

fn bidi_load_in(events: &[serde_json::Value], context: &str) -> bool {
    events.iter().any(|event| {
        event["method"] == json!("browsingContext.load")
            && event["params"]["context"] == json!(context)
    })
}

// https://w3c.github.io/webdriver-bidi/#event-browsingContext-load — the event names the document that committed, so a test looking for one URL does not accept an earlier one for the same context.
fn bidi_load_for(events: &[serde_json::Value], context: &str, url: &str) -> bool {
    events.iter().any(|event| {
        event["method"] == json!("browsingContext.load")
            && event["params"]["context"] == json!(context)
            && event["params"]["url"] == json!(url)
    })
}

async fn bidi_wait_for_load(socket: &mut BidiSocket, context: &str, url: &str, window: Duration) {
    let deadline = Instant::now() + window;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        let Some(event) = bidi_event_within(socket, remaining).await else {
            panic!("no browsingContext.load for {context} at {url}");
        };
        if event["method"] == json!("browsingContext.load")
            && event["params"]["context"] == json!(context)
            && event["params"]["url"] == json!(url)
        {
            return;
        }
    }
}

async fn bidi_value(
    socket: &mut BidiSocket,
    next_id: &mut u64,
    context: &str,
    expression: &str,
) -> serde_json::Value {
    let evaluated = bidi_call(
        socket,
        next_id,
        "script.evaluate",
        json!({
            "expression": expression,
            "target": {"context": context},
            "awaitPromise": false,
            "resultOwnership": "none",
        }),
    )
    .await;
    assert_eq!(evaluated["type"], json!("success"), "{evaluated}");
    evaluated["result"]["result"]["value"].clone()
}

async fn bidi_ok(
    socket: &mut BidiSocket,
    next_id: &mut u64,
    method: &str,
    params: serde_json::Value,
) -> serde_json::Value {
    let reply = bidi_call(socket, next_id, method, params).await;
    assert_eq!(reply["type"], json!("success"), "{reply}");
    reply["result"].clone()
}

struct ConcurrentSessions {
    a: BidiSocket,
    a_id: u64,
    a_tab: String,
    b: BidiSocket,
    b_id: u64,
    b_tab: String,
    b_own_tab: String,
}

async fn open_concurrent_sessions(fixture: &Fixture) -> ConcurrentSessions {
    let (mut a, mut a_id) = bidi_connect(fixture).await;
    bidi_ok(
        &mut a,
        &mut a_id,
        "session.subscribe",
        json!({"events": ["browsingContext.load"]}),
    )
    .await;
    let a_tab = bidi_ok(
        &mut a,
        &mut a_id,
        "browsingContext.create",
        json!({"type": "tab"}),
    )
    .await["context"]
        .as_str()
        .expect("context")
        .to_owned();
    bidi_ok(
        &mut a,
        &mut a_id,
        "emulation.setForcedColorsModeThemeOverride",
        json!({"theme": "dark"}),
    )
    .await;
    bidi_ok(
        &mut a,
        &mut a_id,
        "script.addPreloadScript",
        json!({"functionDeclaration": "() => { window.fromConcurrentSession = 'a'; }"}),
    )
    .await;

    let before = bidi_ok(&mut a, &mut a_id, "browsingContext.getTree", json!({})).await;
    let before: Vec<&str> = before["contexts"]
        .as_array()
        .expect("contexts")
        .iter()
        .filter_map(|entry| entry["context"].as_str())
        .collect();

    let (mut b, mut b_id) = bidi_connect(fixture).await;
    let b_tree = bidi_ok(&mut b, &mut b_id, "browsingContext.getTree", json!({})).await;
    let b_own_tab = b_tree["contexts"]
        .as_array()
        .expect("contexts")
        .iter()
        .filter_map(|entry| entry["context"].as_str())
        .find(|context| !before.contains(context))
        .expect("B's own session tab")
        .to_owned();
    let b_tab = bidi_ok(
        &mut b,
        &mut b_id,
        "browsingContext.create",
        json!({"type": "tab"}),
    )
    .await["context"]
        .as_str()
        .expect("context")
        .to_owned();

    ConcurrentSessions {
        a,
        a_id,
        a_tab,
        b,
        b_id,
        b_tab,
        b_own_tab,
    }
}

async fn navigate_and_expect_load(
    socket: &mut BidiSocket,
    next_id: &mut u64,
    context: &str,
    url: &str,
) {
    let (navigated, mut events) = bidi_call_collecting(
        socket,
        next_id,
        "browsingContext.navigate",
        json!({"context": context, "url": url, "wait": "complete"}),
    )
    .await;
    assert_eq!(navigated["type"], json!("success"), "{navigated}");
    if !bidi_load_in(&events, context) {
        events.push(bidi_event_for_context(socket, context, Duration::from_secs(10)).await);
    }
    assert!(
        bidi_load_in(&events, context),
        "{context} delivers a load: {events:?}"
    );
}

fn forced_colors_probe() -> &'static str {
    "String(matchMedia('(forced-colors: active)').matches)"
}

// https://w3c.github.io/webdriver-bidi/#event-browsingContext-load — subscriptions belong to one connection; another connection never sees their events
#[test]
fn concurrent_bidi_sessions_keep_subscriptions_per_connection() {
    let server = TestServer::start(
        vec![
            ("/", ok("text/html", b"<!doctype html><title>first</title>")),
            (
                "/later",
                ok("text/html", b"<!doctype html><title>later</title>"),
            ),
        ],
        None,
    );
    let origin = format!("http://{}", server.address());
    let mut fixture = Fixture::new("tinybrowser-bidi-two-sessions-subscribe");
    fixture.spawn_daemon();
    let _ = fixture.wait_json();

    bidi_runtime().block_on(async {
        let mut sessions = open_concurrent_sessions(&fixture).await;
        navigate_and_expect_load(
            &mut sessions.a,
            &mut sessions.a_id,
            &sessions.a_tab,
            &format!("{origin}/"),
        )
        .await;
        assert!(
            bidi_event_within(&mut sessions.b, Duration::from_millis(500))
                .await
                .is_none(),
            "B has no subscription, so A's event never reaches it"
        );

        let (navigated, b_events) = bidi_call_collecting(
            &mut sessions.b,
            &mut sessions.b_id,
            "browsingContext.navigate",
            json!({"context": sessions.b_tab, "url": format!("{origin}/later"), "wait": "complete"}),
        )
        .await;
        assert_eq!(navigated["type"], json!("success"), "{navigated}");
        assert!(
            b_events.is_empty(),
            "B receives no events of its own without a subscription: {b_events:?}"
        );
        assert!(
            bidi_event_within(&mut sessions.b, Duration::from_millis(500))
                .await
                .is_none(),
            "B still receives nothing after its load"
        );
        let seen =
            bidi_event_for_context(&mut sessions.a, &sessions.b_tab, Duration::from_secs(10)).await;
        assert_eq!(
            seen["method"],
            json!("browsingContext.load"),
            "A's global subscription covers B's tab: {seen}"
        );

        bidi_ok(
            &mut sessions.a,
            &mut sessions.a_id,
            "session.end",
            json!({}),
        )
        .await;
        bidi_ok(
            &mut sessions.b,
            &mut sessions.b_id,
            "session.end",
            json!({}),
        )
        .await;
    });
}

// https://w3c.github.io/webdriver-bidi/#webdriver-configuration-global — session.end clears only the global configuration the ending session stored
#[test]
fn concurrent_bidi_sessions_keep_global_overrides_per_session() {
    let server = TestServer::start(
        vec![
            ("/", ok("text/html", b"<!doctype html><title>first</title>")),
            (
                "/after",
                ok("text/html", b"<!doctype html><title>after</title>"),
            ),
        ],
        None,
    );
    let origin = format!("http://{}", server.address());
    let mut fixture = Fixture::new("tinybrowser-bidi-two-sessions-override");
    fixture.spawn_daemon();
    let _ = fixture.wait_json();

    bidi_runtime().block_on(async {
        let mut sessions = open_concurrent_sessions(&fixture).await;
        navigate_and_expect_load(
            &mut sessions.a,
            &mut sessions.a_id,
            &sessions.a_tab,
            &format!("{origin}/"),
        )
        .await;
        assert_eq!(
            bidi_value(
                &mut sessions.a,
                &mut sessions.a_id,
                &sessions.a_tab,
                forced_colors_probe()
            )
            .await,
            json!("true"),
            "A's global forced-colors override applies"
        );

        bidi_ok(
            &mut sessions.b,
            &mut sessions.b_id,
            "session.end",
            json!({}),
        )
        .await;
        let tree = bidi_ok(
            &mut sessions.a,
            &mut sessions.a_id,
            "browsingContext.getTree",
            json!({}),
        )
        .await;
        let contexts = tree["contexts"].as_array().expect("contexts");
        assert!(
            contexts
                .iter()
                .any(|entry| entry["context"] == json!(sessions.a_tab)),
            "A's tab survives B's session.end: {tree}"
        );
        assert!(
            !contexts
                .iter()
                .any(|entry| entry["context"] == json!(sessions.b_own_tab)),
            "B's own user context goes away with its session: {tree}"
        );

        navigate_and_expect_load(
            &mut sessions.a,
            &mut sessions.a_id,
            &sessions.a_tab,
            &format!("{origin}/after"),
        )
        .await;
        assert!(
            server.requested("/after"),
            "A navigates to /after after B ends"
        );
        assert_eq!(
            bidi_value(
                &mut sessions.a,
                &mut sessions.a_id,
                &sessions.a_tab,
                forced_colors_probe()
            )
            .await,
            json!("true"),
            "A's global forced-colors override survives B's session.end"
        );

        bidi_ok(
            &mut sessions.a,
            &mut sessions.a_id,
            "session.end",
            json!({}),
        )
        .await;
    });
}

// https://w3c.github.io/webdriver-bidi/#command-script-addPreloadScript — preload scripts, realms and shared ids belong to the connection, not the browser
#[test]
fn concurrent_bidi_sessions_keep_preloads_and_shared_ids_per_session() {
    let server = TestServer::start(
        vec![
            ("/", ok("text/html", b"<!doctype html><title>first</title>")),
            (
                "/after",
                ok("text/html", b"<!doctype html><title>after</title>"),
            ),
        ],
        None,
    );
    let origin = format!("http://{}", server.address());
    let mut fixture = Fixture::new("tinybrowser-bidi-two-sessions-script");
    fixture.spawn_daemon();
    let _ = fixture.wait_json();

    bidi_runtime().block_on(async {
        let mut sessions = open_concurrent_sessions(&fixture).await;
        navigate_and_expect_load(
            &mut sessions.a,
            &mut sessions.a_id,
            &sessions.a_tab,
            &format!("{origin}/"),
        )
        .await;
        assert_eq!(
            bidi_value(
                &mut sessions.a,
                &mut sessions.a_id,
                &sessions.a_tab,
                "window.fromConcurrentSession",
            )
            .await,
            json!("a"),
            "A's preload script runs"
        );

        let body = bidi_ok(
            &mut sessions.a,
            &mut sessions.a_id,
            "script.evaluate",
            json!({
                "expression": "document.body",
                "target": {"context": sessions.a_tab},
                "awaitPromise": false,
            }),
        )
        .await;
        let shared_id = body["result"]["sharedId"]
            .as_str()
            .expect("sharedId")
            .to_owned();

        bidi_ok(
            &mut sessions.b,
            &mut sessions.b_id,
            "session.end",
            json!({}),
        )
        .await;

        let called = bidi_ok(
            &mut sessions.a,
            &mut sessions.a_id,
            "script.callFunction",
            json!({
                "functionDeclaration": "(node) => node.tagName",
                "arguments": [{"type": "node", "sharedId": shared_id}],
                "target": {"context": sessions.a_tab},
                "awaitPromise": false,
                "resultOwnership": "none",
            }),
        )
        .await;
        assert_eq!(
            called["result"]["value"],
            json!("BODY"),
            "A's shared id still resolves after B ends: {called}"
        );

        navigate_and_expect_load(
            &mut sessions.a,
            &mut sessions.a_id,
            &sessions.a_tab,
            &format!("{origin}/after"),
        )
        .await;
        assert_eq!(
            bidi_value(
                &mut sessions.a,
                &mut sessions.a_id,
                &sessions.a_tab,
                "window.fromConcurrentSession",
            )
            .await,
            json!("a"),
            "A's preload script still runs after B ends"
        );

        bidi_ok(
            &mut sessions.a,
            &mut sessions.a_id,
            "session.end",
            json!({}),
        )
        .await;
    });
}

fn write_worker_extension(root: &Path) {
    std::fs::create_dir_all(root).expect("extension dir");
    std::fs::write(
        root.join("manifest.json"),
        br#"{"manifest_version": 3, "name": "Worker Extension", "version": "1.0",
            "permissions": ["storage", "alarms"],
            "background": {"service_worker": "worker.js"}}"#,
    )
    .expect("manifest");
    std::fs::write(
        root.join("worker.js"),
        br"chrome.runtime.onInstalled.addListener(() => {
  chrome.storage.local.set({installed: 1});
  chrome.test.log('the background worker installed');
  chrome.alarms.create('wake', {when: Date.now() + 800});
});
chrome.alarms.onAlarm.addListener((alarm) => {
  chrome.storage.local.get({alarms: 0}).then(value =>
    chrome.storage.local.set({alarms: value.alarms + 1, lastAlarm: alarm.name}));
});
chrome.runtime.onStartup.addListener(() => {
  chrome.storage.local.get({startups: 0}).then(value =>
    chrome.storage.local.set({startups: value.startups + 1}));
});
chrome.runtime.onMessage.addListener((message, sender, sendResponse) => {
  chrome.storage.local.get({pings: 0}).then(value => {
    const pings = (value.pings || 0) + 1;
    return chrome.storage.local.set({pings}).then(() => pings);
  }).then(pings => {
    sendResponse({pong: pings});
  }, error => {
    sendResponse({error: String(error)});
  });
  return true;
});",
    )
    .expect("worker");
    std::fs::write(
        root.join("page.html"),
        b"<!doctype html><title>worker page</title><script src=\"page.js\"></script>",
    )
    .expect("page");
    std::fs::write(
        root.join("probe.html"),
        b"<!doctype html><title>worker probe</title>",
    )
    .expect("probe");
    std::fs::write(
        root.join("page.js"),
        br"(async () => {
  try {
    const reply = await chrome.runtime.sendMessage({ping: 1});
    const state = await chrome.storage.local.get(['installed', 'pings']);
    document.title = 'reply:' + JSON.stringify({reply, state});
  } catch (error) {
    document.title = 'error:' + String(error && error.message ? error.message : error);
  }
})();",
    )
    .expect("page script");
}

fn write_busy_alarm_extension(root: &Path) {
    std::fs::create_dir_all(root).expect("extension dir");
    std::fs::write(
        root.join("manifest.json"),
        br#"{"manifest_version": 3, "name": "Busy Alarm Extension", "version": "1.0",
            "permissions": ["storage", "alarms"],
            "background": {"service_worker": "worker.js"}}"#,
    )
    .expect("manifest");
    // https://developer.chrome.com/docs/extensions/reference/api/alarms — the alarm becomes due while the message handler still blocks the worker's event loop
    std::fs::write(
        root.join("worker.js"),
        br"chrome.runtime.onInstalled.addListener(() => {
  chrome.storage.local.set({installed: 1});
});
chrome.runtime.onMessage.addListener((message, sender, sendResponse) => {
  if (message.action !== 'busy') return false;
  chrome.alarms.create('busy', {when: Date.now() + 100});
  const end = Date.now() + 600;
  while (Date.now() < end) {}
  sendResponse({done: true});
  return true;
});
chrome.alarms.onAlarm.addListener((alarm) => {
  chrome.storage.local.get({alarms: 0}).then(value =>
    chrome.storage.local.set({alarms: value.alarms + 1, lastAlarm: alarm.name}));
});",
    )
    .expect("worker");
    std::fs::write(
        root.join("page.html"),
        b"<!doctype html><title>busy alarm page</title>",
    )
    .expect("page");
}

fn write_import_scripts_extension(root: &Path) {
    std::fs::create_dir_all(root).expect("extension dir");
    std::fs::write(
        root.join("manifest.json"),
        br#"{"manifest_version": 3, "name": "Import Scripts Extension", "version": "1.0",
            "permissions": ["storage"],
            "background": {"service_worker": "background.js"}}"#,
    )
    .expect("manifest");
    std::fs::write(root.join("lib.js"), b"self.__lib = (self.__lib || 0) + 1;").expect("lib");
    std::fs::write(
        root.join("background.js"),
        b"importScripts('lib.js');\nchrome.storage.local.set({background: self.__lib});",
    )
    .expect("background");
    std::fs::write(
        root.join("dedicated.js"),
        b"importScripts('lib.js');\nonmessage = () => postMessage(self.__lib);",
    )
    .expect("dedicated");
    std::fs::write(
        root.join("page.html"),
        b"<!doctype html><title>import scripts page</title><script src=\"page.js\"></script>",
    )
    .expect("page");
    std::fs::write(
        root.join("page.js"),
        br"(async () => {
  try {
    const worker = new Worker('dedicated.js');
    const reply = await new Promise((resolve, reject) => {
      worker.onmessage = (event) => resolve(event.data);
      worker.onerror = (event) => reject(new Error(event.message));
      worker.postMessage('go');
    });
    const state = await chrome.storage.local.get('background');
    document.title = 'reply:' + JSON.stringify({reply, state});
  } catch (error) {
    document.title = 'error:' + String(error && error.message ? error.message : error);
  }
})();",
    )
    .expect("page script");
}

// https://html.spec.whatwg.org/multipage/workers.html#dom-workerglobalscope-importscripts — an extension worker imports a packaged script from the installed extension without a network round trip
#[test]
fn an_extension_worker_imports_a_packaged_script() {
    let mut fixture = Fixture::new("tinybrowser-extension-import-scripts");
    let root = fixture.data().join("import-scripts-extension");
    write_import_scripts_extension(&root);
    fixture.spawn_daemon_args(&["--extension-test-api"], &[]);
    let _ = fixture.wait_json();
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
    let mut client = fixture.connect();
    let session = load_page(
        &mut client,
        &format!("chrome-extension://{id}/page.html"),
        Duration::from_secs(10),
    );
    let reply = wait_for_title(&mut client, &session, "reply:");
    assert_eq!(
        reply,
        json!({"reply": 1, "state": {"background": 1}}),
        "the dedicated worker and the background worker each imported the packaged script"
    );
    drop(client);
    let stopped = run_cli(&fixture, &["daemon", "stop"]);
    assert!(stopped.status.success(), "{stopped:?}");
}

fn service_worker_targets(client: &mut cdp::Client) -> Vec<String> {
    client
        .call("Target.getTargets", &json!({}), None)
        .expect("targets")["targetInfos"]
        .as_array()
        .expect("target infos")
        .iter()
        .filter(|info| info["type"] == json!("service_worker"))
        .map(|info| info["url"].as_str().unwrap_or_default().to_owned())
        .collect()
}

fn wait_for_service_worker(client: &mut cdp::Client, url: Option<&str>, message: &str) {
    poll_until(message, || {
        let targets = service_worker_targets(client);
        let matched = url.map_or(targets.is_empty(), |url| {
            targets.iter().any(|target| target == url)
        });
        matched.then_some(())
    });
}

fn wait_for_title(client: &mut cdp::Client, session: &str, prefix: &str) -> serde_json::Value {
    poll_until(&format!("the page to report {prefix}"), || {
        let title = evaluate(client, session, "document.title");
        if let Some(raw) = title.as_str()
            && let Some(rest) = raw.strip_prefix(prefix)
        {
            return Some(serde_json::from_str(rest).expect("title JSON"));
        }
        if let Some(raw) = title.as_str()
            && let Some(error) = raw.strip_prefix("error:")
        {
            panic!("page reported {error}");
        }
        None
    })
}

// https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/service_worker/service_worker_task_queue.cc — install registers the manifest worker, an event wakes it after the idle stop, and its listener set survives the restart
#[test]
fn the_background_service_worker_runs_answers_messages_and_restarts() {
    let mut fixture = Fixture::new("tinybrowser-extension-worker");
    let root = fixture.data().join("worker-extension");
    write_worker_extension(&root);
    fixture.spawn_daemon_args(
        &["--extension-test-api"],
        &[("TINYBROWSER_SERVICE_WORKER_IDLE_MS", "300")],
    );
    let _ = fixture.wait_json();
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
    let mut client = fixture.connect();

    let worker_url = format!("chrome-extension://{id}/worker.js");
    let session = load_page(
        &mut client,
        &format!("chrome-extension://{id}/page.html"),
        Duration::from_secs(10),
    );
    let first = wait_for_title(&mut client, &session, "reply:");
    assert_eq!(first["reply"], json!({"pong": 1}), "the worker answers");
    assert_eq!(first["state"]["installed"], json!(1), "onInstalled ran");

    wait_for_service_worker(&mut client, None, "the worker never stopped");

    test_support::wait_until(
        "the alarm to wake the worker",
        Duration::from_secs(10),
        || {
            let alarms = evaluate(
                &mut client,
                &session,
                "chrome.storage.local.get({alarms: 0, lastAlarm: null})",
            );
            (alarms["alarms"] == json!(1)).then(|| {
                assert_eq!(alarms["lastAlarm"], json!("wake"));
            })
        },
    );

    wait_for_service_worker(&mut client, None, "the worker never stopped again");

    let second = evaluate(
        &mut client,
        &session,
        "(async () => { const reply = await chrome.runtime.sendMessage({ping: 2}); return reply; })()",
    );
    assert_eq!(
        second,
        json!({"pong": 2}),
        "a stopped worker wakes for a listener its last run registered"
    );
    wait_for_service_worker(&mut client, Some(&worker_url), "the worker never restarted");

    drop(client);
    let stopped = run_cli(&fixture, &["daemon", "stop"]);
    assert!(stopped.status.success(), "{stopped:?}");
    fixture.spawn_daemon_args(
        &["--extension-test-api"],
        &[("TINYBROWSER_SERVICE_WORKER_IDLE_MS", "300")],
    );
    let _ = fixture.wait_json();
    let mut client = fixture.connect();
    let probe = load_page(
        &mut client,
        &format!("chrome-extension://{id}/probe.html"),
        Duration::from_secs(10),
    );
    test_support::wait_until(
        "the profile start to wake the worker for onStartup",
        Duration::from_secs(10),
        || {
            let startups = evaluate(
                &mut client,
                &probe,
                "chrome.storage.local.get({startups: 0})",
            );
            (startups["startups"] == json!(1)).then_some(())
        },
    );
}

// https://developer.chrome.com/blog/longer-esw-lifetimes — the idle timeout does not occur while an event is pending, so an alarm queued behind a busy event still reaches the listener
#[test]
fn an_alarm_queued_for_a_busy_worker_is_not_lost_to_the_idle_stop() {
    let mut fixture = Fixture::new("tinybrowser-extension-busy-alarm");
    let root = fixture.data().join("busy-alarm-extension");
    write_busy_alarm_extension(&root);
    fixture.spawn_daemon_args(
        &["--extension-test-api"],
        &[("TINYBROWSER_SERVICE_WORKER_IDLE_MS", "300")],
    );
    let _ = fixture.wait_json();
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
    let mut client = fixture.connect();
    let session = load_page(
        &mut client,
        &format!("chrome-extension://{id}/page.html"),
        Duration::from_secs(10),
    );
    test_support::wait_until("the worker to install", Duration::from_secs(10), || {
        let installed = evaluate(
            &mut client,
            &session,
            "chrome.storage.local.get({installed: 0})",
        );
        (installed["installed"] == json!(1)).then_some(())
    });
    evaluate(
        &mut client,
        &session,
        "void chrome.runtime.sendMessage({action: 'busy'}).catch(() => {});",
    );
    test_support::wait_until(
        "the alarm queued behind the busy worker to run",
        Duration::from_secs(10),
        || {
            let alarms = evaluate(
                &mut client,
                &session,
                "chrome.storage.local.get({alarms: 0, lastAlarm: null})",
            );
            (alarms["alarms"] == json!(1)).then(|| {
                assert_eq!(alarms["lastAlarm"], json!("busy"));
            })
        },
    );

    drop(client);
    let stopped = run_cli(&fixture, &["daemon", "stop"]);
    assert!(stopped.status.success(), "{stopped:?}");
}

const CONTENT_START_SCRIPT: &str = r"(() => {
  const root = document.documentElement;
  const native = Element.prototype.getAttribute;
  Element.prototype.getAttribute = function (name) {
    return name === 'data-marker' ? 'patched' : native.call(this, name);
  };
  window.__contentPatch = 'patched';
  chrome.storage.onChanged.addListener(() => {
    root.dataset.storageEvents = String((Number(root.dataset.storageEvents) || 0) + 1);
  });
  document.addEventListener('DOMContentLoaded', () => {
    window.__contentDcl = 'fired';
  });
  chrome.storage.local.set({start: {
    href: location.href,
    readyState: document.readyState,
    page: root === null ? null : (root.dataset.page || null),
    rootNull: String(root === null),
    bodyNull: String(document.body === null),
    pageOnly: typeof window.pageOnly,
    extensionId: chrome.runtime.id,
    extensionUrl: chrome.runtime.getURL('x.js'),
    alarms: typeof chrome.alarms,
    permissions: typeof chrome.permissions,
  }});
  chrome.runtime.sendMessage({kind: 'start'}).then(reply => {
    chrome.storage.local.set({reply: reply && reply.echo});
  });
})();";

const CONTENT_END_SCRIPT: &str = r"chrome.storage.local.set({end: {
  readyState: document.readyState,
  dcl: window.__contentDcl || 'pending',
}});";

const CONTENT_IDLE_SCRIPT: &str = r"(() => {
  const root = document.documentElement;
  chrome.storage.local.set({idle: {
    readyState: document.readyState,
    dcl: window.__contentDcl || 'pending',
    pageDcl: root.dataset.pageDcl || 'no',
    pageOnly: typeof window.pageOnly,
    marker: document.getElementById('target').getAttribute('data-marker'),
    pageGetAttribute: root.dataset.pageGetAttribute || 'missing',
    isolatedVisible: root.dataset.isolatedVisible || 'missing',
  }});
})();";

const CONTENT_MAIN_SCRIPT: &str = r"window.__mainWorld = String(window.pageOnly);";

const CONTENT_FRAME_SCRIPT: &str = r"document.documentElement.dataset.frameScript = 'yes';";

const CONTENT_RECEIVER_SCRIPT: &str = r"globalThis.__last = null;
chrome.runtime.onMessage.addListener((message, sender, sendResponse) => {
  globalThis.__last = {message, sender};
  sendResponse({echo: message.kind});
  return true;
});";

fn content_script_files() -> FileMap {
    let mut files = FileMap::new();
    insert(
        &mut files,
        "manifest.json",
        br#"{"manifest_version": 3, "name": "Content Extension", "version": "1.0",
            "permissions": ["storage"],
            "content_scripts": [
              {"matches": ["http://127.0.0.1/*"], "exclude_matches": ["http://127.0.0.1/excluded/*"],
               "js": ["start.js"], "css": ["style.css"], "run_at": "document_start"},
              {"matches": ["http://127.0.0.1/*"], "exclude_matches": ["http://127.0.0.1/excluded/*"],
               "js": ["end.js"], "run_at": "document_end"},
              {"matches": ["http://127.0.0.1/*"], "exclude_matches": ["http://127.0.0.1/excluded/*"],
               "js": ["idle.js"], "run_at": "document_idle"},
              {"matches": ["http://127.0.0.1/*"], "exclude_matches": ["http://127.0.0.1/excluded/*"],
               "js": ["main.js"], "world": "MAIN", "run_at": "document_idle"},
              {"matches": ["http://127.0.0.1/*"], "exclude_matches": ["http://127.0.0.1/excluded/*"],
               "js": ["frame.js"], "all_frames": true, "run_at": "document_end"}
            ]}"#,
    );
    insert(
        &mut files,
        "receiver.html",
        b"<!doctype html><title>Receiver</title><script src=\"receiver.js\"></script>",
    );
    insert(
        &mut files,
        "receiver.js",
        CONTENT_RECEIVER_SCRIPT.as_bytes(),
    );
    insert(&mut files, "start.js", CONTENT_START_SCRIPT.as_bytes());
    insert(&mut files, "end.js", CONTENT_END_SCRIPT.as_bytes());
    insert(&mut files, "idle.js", CONTENT_IDLE_SCRIPT.as_bytes());
    insert(&mut files, "main.js", CONTENT_MAIN_SCRIPT.as_bytes());
    insert(&mut files, "frame.js", CONTENT_FRAME_SCRIPT.as_bytes());
    insert(
        &mut files,
        "style.css",
        b"#target { color: rgb(1, 2, 3) !important; }",
    );
    files
}

const CONTENT_PAGE: &[u8] = br#"<!doctype html><title>Content</title>
<style>#target { color: rgb(9, 9, 9) !important; }</style>
<p id="target" data-marker="page">target</p>
<iframe src="/frame.html"></iframe>
<script>
  const root = document.documentElement;
  window.pageOnly = 'page';
  root.dataset.pageGetAttribute = Element.prototype.getAttribute.toString().includes('patched') ? 'patched' : 'native';
  root.dataset.isolatedVisible = String(window.__contentPatch);
  addEventListener('DOMContentLoaded', () => { root.dataset.pageDcl = 'yes'; });
</script>"#;

// https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts#run-time — the document, its frame and an excluded sibling the extension must skip.
fn content_script_page_server() -> TestServer {
    TestServer::start(
        vec![
            ("/", ok("text/html", CONTENT_PAGE)),
            (
                "/frame.html",
                ok(
                    "text/html",
                    b"<!doctype html><title>Frame</title><p id=\"frame\">frame</p>",
                ),
            ),
            (
                "/excluded/page",
                ok(
                    "text/html",
                    b"<!doctype html><title>Excluded</title><p id=\"target\">excluded</p>",
                ),
            ),
        ],
        None,
    )
}

// https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts#work-in-isolated-worlds
fn assert_isolated_worlds(client: &mut cdp::Client, web: &str) {
    // https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts#run-time — document_idle runs once the page has loaded, so its markers arrive after the load event that brought the test here.
    poll_until("the MAIN world content script", || {
        let main = evaluate(client, web, "window.__mainWorld");
        (main == json!("page")).then_some(main)
    });
    assert_eq!(
        evaluate(
            client,
            web,
            "document.getElementById('target').getAttribute('data-marker')"
        ),
        json!("page"),
        "the isolated world's getAttribute patch never reaches the page"
    );
    assert_eq!(
        evaluate(
            client,
            web,
            "document.documentElement.dataset.pageGetAttribute"
        ),
        json!("native"),
        "the page sees the unpatched prototype"
    );
    let frame_script = poll_until("the frame content script", || {
        let frame = evaluate(
            client,
            web,
            "document.querySelector('iframe').contentDocument.documentElement.dataset.frameScript",
        );
        (frame == json!("yes")).then_some(frame)
    });
    assert_eq!(
        frame_script,
        json!("yes"),
        "all_frames reaches a child frame"
    );
    assert_eq!(
        evaluate(
            client,
            web,
            "getComputedStyle(document.getElementById('target')).color"
        ),
        json!("rgb(1, 2, 3)"),
        "content script CSS lands in the user origin and beats an author !important rule"
    );
}

// https://developer.chrome.com/docs/extensions/develop/concepts/messaging#sender — the browser fills the sender for a content script message.
fn assert_message_sender(
    last: &serde_json::Value,
    id: ExtensionId,
    page: &str,
    server: &TestServer,
) {
    assert_eq!(last["message"]["kind"], json!("start"));
    assert_eq!(last["sender"]["id"], json!(format!("{id}")));
    assert_eq!(last["sender"]["frameId"], json!(0));
    assert_eq!(last["sender"]["url"], json!(page));
    assert_eq!(
        last["sender"]["origin"],
        json!(format!("http://{}", server.address()))
    );
    assert!(
        last["sender"]["tab"]["id"].is_number(),
        "a content script sender carries its tab as a tabs.Tab: {last}"
    );
    assert_eq!(last["sender"]["tab"]["url"], json!(page));
}

// https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts#run-time — document_start runs once the document element exists and before the page script.
fn assert_start_stage(stored: &serde_json::Value, id: ExtensionId, page: &str) {
    assert_eq!(stored["start"]["href"], json!(page));
    assert_eq!(stored["start"]["readyState"], json!("loading"));
    assert_eq!(
        stored["start"]["page"],
        json!(null),
        "document_start runs before the page's own script"
    );
    assert_eq!(
        stored["start"]["rootNull"],
        json!("false"),
        "document_start runs with the document element in place"
    );
    assert_eq!(
        stored["start"]["bodyNull"],
        json!("true"),
        "document_start runs before the body is parsed"
    );
    assert_eq!(
        stored["start"]["pageOnly"],
        json!("undefined"),
        "the page globals are invisible from the isolated world"
    );
    assert_eq!(stored["start"]["extensionId"], json!(format!("{id}")));
    assert_eq!(
        stored["start"]["extensionUrl"],
        json!(format!("chrome-extension://{id}/x.js"))
    );
    assert_eq!(
        stored["start"]["alarms"],
        json!("undefined"),
        "a content script sees only the documented subset"
    );
    assert_eq!(stored["start"]["permissions"], json!("undefined"));
}

fn assert_later_stages(stored: &serde_json::Value) {
    assert_eq!(stored["end"]["readyState"], json!("interactive"));
    assert_eq!(
        stored["end"]["dcl"],
        json!("pending"),
        "document_end runs before DOMContentLoaded"
    );
    assert_eq!(stored["idle"]["dcl"], json!("fired"));
    assert_eq!(stored["idle"]["pageDcl"], json!("yes"));
    assert_eq!(
        stored["idle"]["pageOnly"],
        json!("undefined"),
        "the isolated world keeps its own globals"
    );
    assert_eq!(
        stored["idle"]["marker"],
        json!("patched"),
        "the isolated world keeps its own patched prototype"
    );
    assert_eq!(stored["idle"]["pageGetAttribute"], json!("native"));
    assert_eq!(
        stored["idle"]["isolatedVisible"],
        json!("undefined"),
        "the page cannot see the content script's globals"
    );
}

// https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts — declared scripts run in an isolated world at their stage, only on matching documents, and reach the extension through runtime messaging.
#[test]
fn content_scripts_run_isolated_at_their_stage_and_message_the_extension() {
    let mut fixture = Fixture::new("tinybrowser-content-scripts");
    let id = install_with(
        &fixture,
        content_script_files(),
        GrantedPermissions::new([Permission::Storage], []),
    );
    fixture.spawn_daemon();
    let _ = fixture.wait_json();
    let mut client = fixture.connect();

    let receiver = load_page(
        &mut client,
        &format!("chrome-extension://{id}/receiver.html"),
        Duration::from_secs(10),
    );

    let server = content_script_page_server();
    let page = format!("http://{}/", server.address());
    let web = load_page(&mut client, &page, Duration::from_secs(10));

    assert_isolated_worlds(&mut client, &web);

    let last = poll_until("the content script message", || {
        let value = evaluate(&mut client, &receiver, "globalThis.__last");
        value.is_object().then_some(value)
    });
    assert_message_sender(&last, id, &page, &server);

    let stored = poll_until("the content script stage state", || {
        let value = evaluate(
            &mut client,
            &receiver,
            "(async () => await chrome.storage.local.get(['start', 'end', 'idle']))()",
        );
        (value["start"].is_object() && value["end"].is_object() && value["idle"].is_object())
            .then_some(value)
    });
    assert_start_stage(&stored, id, &page);
    assert_later_stages(&stored);

    let reply = poll_until("the extension page's answer", || {
        let value = evaluate(
            &mut client,
            &receiver,
            "(async () => await chrome.storage.local.get(['reply']))()",
        );
        value["reply"].is_string().then(|| value["reply"].clone())
    });
    assert_eq!(
        reply,
        json!("start"),
        "the extension page answered the content script"
    );

    poll_until("a storage change delivered to the content script", || {
        let value = evaluate(
            &mut client,
            &web,
            "document.documentElement.dataset.storageEvents",
        );
        value
            .as_str()
            .and_then(|count| count.parse::<u32>().ok())
            .filter(|count| *count >= 1)
    });

    let excluded = format!("http://{}/excluded/page", server.address());
    let session = load_page(&mut client, &excluded, Duration::from_secs(10));
    assert_eq!(
        evaluate(
            &mut client,
            &session,
            "document.documentElement.dataset.frameScript"
        ),
        json!(null),
        "an excluded document runs no content script"
    );
    let stored = evaluate(
        &mut client,
        &receiver,
        "(async () => await chrome.storage.local.get(['start']))()",
    );
    assert_eq!(
        stored["start"]["href"],
        json!(page),
        "the excluded document did not overwrite the injection record"
    );
}

const TABS_PROBE_SCRIPT: &str = r"
(async () => {
  const tabs = await chrome.tabs.query({});
  const current = await chrome.tabs.getCurrent();
  const currentCallback = await new Promise((resolve) => {
    chrome.tabs.getCurrent((tab) => resolve(tab === undefined ? null : tab.id));
  });
  const missing = await chrome.tabs.get(999999).then(
    (tab) => ({ ok: true, tab }),
    (error) => ({ ok: false, message: error.message }));
  const badQuery = await chrome.tabs.query({ url: 'not a pattern' }).then(
    () => ({ ok: true }),
    (error) => ({ ok: false, message: error.message }));
  const missingUpdate = await chrome.tabs.update(999999, { active: true }).then(
    () => ({ ok: true }),
    (error) => ({ ok: false, message: error.message }));
  const missingRemove = await chrome.tabs.remove([999999]).then(
    () => ({ ok: true }),
    (error) => ({ ok: false, message: error.message }));
  const missingReload = await chrome.tabs.reload(999999).then(
    () => ({ ok: true }),
    (error) => ({ ok: false, message: error.message }));
  const missingMessage = await chrome.tabs.sendMessage(999999, { ping: true }).then(
    () => ({ ok: true }),
    (error) => ({ ok: false, message: error.message }));
  const noReceiver = await chrome.tabs.sendMessage(current.id, { ping: true }).then(
    () => ({ ok: true }),
    (error) => ({ ok: false, message: error.message }));
  const created = await chrome.tabs.create({ url: 'about:blank', active: false });
  await chrome.tabs.remove(created.id);
  const badUrl = await chrome.tabs.create({ url: 'javascript:void 0' }).then(
    () => ({ ok: true }),
    (error) => ({ ok: false, message: error.message }));
  const capture = await chrome.tabs.captureVisibleTab().then(
    () => ({ ok: true }),
    (error) => ({ ok: false, message: error.message }));
  await chrome.action.setBadgeText({ text: '9' });
  const badge = await chrome.action.getBadgeText({});
  const backgroundDefault = await chrome.action.getBadgeBackgroundColor({});
  await chrome.action.setBadgeBackgroundColor({ color: '#ff0000' });
  const background = await chrome.action.getBadgeBackgroundColor({});
  const badColor = await chrome.action.setBadgeBackgroundColor({ color: 'nonsense' }).then(
    () => ({ ok: true }),
    (error) => ({ ok: false, message: error.message }));
  const title = await chrome.action.getTitle({});
  await chrome.action.disable();
  const disabled = await chrome.action.isEnabled();
  await chrome.action.enable();
  const enabled = await chrome.action.isEnabled();
  const popup = await chrome.action.getPopup({});
  const openPopup = await chrome.action.openPopup().then(
    () => ({ ok: true }),
    (error) => ({ ok: false, message: error.message }));
  const settings = await chrome.action.getUserSettings();
  globalThis.probe = {
    ids: tabs.map((tab) => tab.id),    urls: tabs.map((tab) => (tab.url === undefined ? null : tab.url)),
    titles: tabs.map((tab) => (tab.title === undefined ? null : tab.title)),
    currentId: current === undefined ? null : current.id,
    currentCallback,
    missing,
    badQuery,
    missingUpdate,
    missingRemove,
    missingReload,
    missingMessage,
    noReceiver,
    badUrl,
    capture,
    badge,
    backgroundDefault,
    background,
    badColor,
    title,
    disabled,
    enabled,
    popup,
    openPopup,
    settings,
  };
})().catch((error) => {
  globalThis.probe = { failed: String(error) };
});
";

fn write_tabs_extension(root: &Path, name: &str, tabs_permission: bool) {
    std::fs::create_dir_all(root).expect("extension dir");
    let permissions = if tabs_permission {
        r#""permissions": ["tabs"],"#
    } else {
        ""
    };
    std::fs::write(
        root.join("manifest.json"),
        format!(
            r#"{{"manifest_version": 3, "name": "{name}", "version": "1.0", {permissions}
                "action": {{"default_title": "Probe Title"}}}}"#
        ),
    )
    .expect("manifest");
    std::fs::write(
        root.join("probe.html"),
        b"<!doctype html><title>Probe</title><script src=\"probe.js\"></script>",
    )
    .expect("probe page");
    std::fs::write(root.join("probe.js"), TABS_PROBE_SCRIPT.as_bytes()).expect("probe script");
}

fn probe_extension(fixture: &Fixture, id: ExtensionId) -> serde_json::Value {
    let mut client = fixture.connect();
    let session = load_page(
        &mut client,
        &format!("chrome-extension://{id}/probe.html"),
        Duration::from_secs(10),
    );
    poll_until("the tabs probe", || {
        let value = evaluate(
            &mut client,
            &session,
            "globalThis.probe === undefined ? null : JSON.stringify(globalThis.probe)",
        );
        value
            .as_str()
            .map(|text| serde_json::from_str(text).expect("probe json"))
    })
}

// https://developer.chrome.com/docs/extensions/reference/api/tabs — every method answers, and the failed calls use Chromium's messages.
#[test]
fn the_tabs_and_action_namespaces_answer_every_call() {
    let mut fixture = Fixture::new("tinybrowser-extension-tabs");
    let root = fixture.data().join("tabs-extension");
    write_tabs_extension(&root, "Tabs Probe", true);
    let id = install_extension_root(&fixture, &root, ["tabs"]);
    fixture.spawn_daemon();
    let _ = fixture.wait_json();

    let probe = probe_extension(&fixture, id);
    let counts = probe["ids"].as_array().unwrap_or_else(|| panic!("{probe}"));
    assert!(!counts.is_empty(), "{probe}");
    assert!(
        probe["urls"]
            .as_array()
            .expect("urls")
            .iter()
            .all(serde_json::Value::is_string),
        "the tabs permission reveals every url: {probe}"
    );
    assert!(
        probe["ids"]
            .as_array()
            .expect("ids")
            .contains(&probe["currentId"]),
        "getCurrent names the calling tab: {probe}"
    );
    assert_eq!(
        probe["currentCallback"], probe["currentId"],
        "the callback form names the calling tab: {probe}"
    );
    assert_eq!(
        probe["missing"]["message"],
        json!("No tab with id: 999999.")
    );
    assert_eq!(
        probe["missingUpdate"]["message"],
        json!("No tab with id: 999999.")
    );
    assert_eq!(
        probe["missingRemove"]["message"],
        json!("No tab with id: 999999.")
    );
    assert_eq!(
        probe["missingReload"]["message"],
        json!("No tab with id: 999999.")
    );
    assert_eq!(
        probe["missingMessage"]["message"],
        json!("Could not establish connection. Receiving end does not exist.")
    );
    assert_eq!(
        probe["noReceiver"]["message"],
        json!("Could not establish connection. Receiving end does not exist.")
    );
    assert_eq!(
        probe["badUrl"]["message"],
        json!(
            "JavaScript URLs are not allowed in API based extension navigations. Use chrome.scripting.executeScript instead."
        )
    );
    assert_eq!(
        probe["capture"]["message"],
        json!("Either the '<all_urls>' or 'activeTab' permission is required.")
    );
    assert_eq!(probe["badQuery"]["ok"], json!(false), "{probe}");
    assert!(
        probe["badQuery"]["message"]
            .as_str()
            .is_some_and(|message| !message.is_empty()),
        "{probe}"
    );
    assert_eq!(probe["badge"], json!("9"));
    assert_eq!(probe["backgroundDefault"], json!([0, 0, 0, 0]));
    assert_eq!(probe["background"], json!([255, 0, 0, 255]));
    assert_eq!(
        probe["badColor"]["message"],
        json!("The color specification could not be parsed.")
    );
    assert_eq!(probe["title"], json!("Probe Title"));
    assert_eq!(probe["disabled"], json!(false));
    assert_eq!(probe["enabled"], json!(true));
    assert_eq!(probe["popup"], json!(""));
    assert_eq!(
        probe["openPopup"]["message"],
        json!("Extension does not have a popup on the active tab.")
    );
    assert_eq!(probe["settings"], json!({"isOnToolbar": true}));
}

// https://developer.chrome.com/docs/extensions/reference/api/tabs#type-Tab — url, title and pendingUrl stay absent without the tabs permission or a matching host permission.
#[test]
fn tab_urls_are_redacted_without_the_tabs_permission() {
    let mut fixture = Fixture::new("tinybrowser-extension-tabs-redacted");
    let root = fixture.data().join("redacted-extension");
    write_tabs_extension(&root, "Redacted Probe", false);
    let id = install_extension_root(&fixture, &root, []);
    fixture.spawn_daemon();
    let _ = fixture.wait_json();

    let probe = probe_extension(&fixture, id);
    assert!(
        !probe["ids"]
            .as_array()
            .unwrap_or_else(|| panic!("{probe}"))
            .is_empty(),
        "{probe}"
    );
    assert!(
        probe["urls"]
            .as_array()
            .expect("urls")
            .iter()
            .all(|url| url == &json!(null)),
        "every url is redacted: {probe}"
    );
    assert!(
        probe["titles"]
            .as_array()
            .expect("titles")
            .iter()
            .all(|title| title == &json!(null)),
        "every title is redacted: {probe}"
    );
}

// https://developer.chrome.com/docs/extensions/develop/concepts/activeTab — invoking the action grants the tab's origin until that tab navigates to another origin.
#[test]
fn triggering_the_action_grants_the_active_tab_origin_until_it_navigates() {
    let mut fixture = Fixture::new("tinybrowser-extension-active-tab");
    let root = fixture.data().join("active-tab-extension");
    write_active_tab_extension(&root);
    fixture.spawn_daemon();
    let _ = fixture.wait_json();

    let target = TestServer::start(
        vec![(
            "/",
            ok("text/html", b"<!doctype html><title>Target</title>"),
        )],
        None,
    );
    let elsewhere = TestServer::start(
        vec![(
            "/",
            ok("text/html", b"<!doctype html><title>Elsewhere</title>"),
        )],
        None,
    );
    let target_url = format!("http://{}/", target.address());
    let elsewhere_url = format!("http://{}/", elsewhere.address());

    bidi_runtime().block_on(async {
        let (mut socket, mut next_id) = bidi_connect(&fixture).await;
        let extension = bidi_install_path(&mut socket, &mut next_id, &root).await;
        let target_context = bidi_open_tab(&mut socket, &mut next_id, &target_url).await;
        let probe_url = format!("chrome-extension://{extension}/probe.html");
        let probe_context = bidi_open_tab(&mut socket, &mut next_id, &probe_url).await;
        let visible = active_tab_visibility(bidi_tab_id(&target_context));

        assert_eq!(
            bidi_await_value(&mut socket, &mut next_id, &probe_context, &visible).await,
            json!(null),
            "no grant before the action is invoked"
        );

        bidi_ok(
            &mut socket,
            &mut next_id,
            "tinybrowser:webExtension.triggerAction",
            json!({"extension": extension, "context": target_context}),
        )
        .await;
        assert_eq!(
            bidi_await_value(&mut socket, &mut next_id, &probe_context, &visible).await,
            json!(target_url),
            "the action grants the target origin"
        );

        bidi_ok(
            &mut socket,
            &mut next_id,
            "browsingContext.navigate",
            json!({
                "context": target_context,
                "url": elsewhere_url,
                "wait": "complete",
            }),
        )
        .await;
        assert_eq!(
            bidi_await_value(&mut socket, &mut next_id, &probe_context, &visible).await,
            json!(null),
            "navigating to another origin ends the grant"
        );

        assert_action_state(&mut socket, &mut next_id, &extension, None).await;
        assert_action_state(
            &mut socket,
            &mut next_id,
            &extension,
            Some(bidi_tab_id(&target_context)),
        )
        .await;

        bidi_ok(&mut socket, &mut next_id, "session.end", json!({})).await;
    });
}

fn write_active_tab_extension(root: &Path) {
    std::fs::create_dir_all(root).expect("extension dir");
    std::fs::write(
        root.join("manifest.json"),
        br#"{"manifest_version": 3, "name": "Active Tab Probe", "version": "1.0",
            "permissions": ["activeTab"], "action": {"default_title": "Active"}}"#,
    )
    .expect("manifest");
    std::fs::write(
        root.join("probe.html"),
        b"<!doctype html><title>Active probe</title>",
    )
    .expect("probe page");
}

async fn bidi_install_path(socket: &mut BidiSocket, next_id: &mut u64, root: &Path) -> String {
    let installed = bidi_call(
        socket,
        next_id,
        "tinybrowser:webExtension.install",
        json!({
            "extensionData": {"type": "path", "path": root.to_str().expect("utf8 path")},
            "grant": "declared",
        }),
    )
    .await;
    installed["result"]["extension"]
        .as_str()
        .unwrap_or_else(|| panic!("install failed: {installed}"))
        .to_owned()
}

async fn bidi_open_tab(socket: &mut BidiSocket, next_id: &mut u64, url: &str) -> String {
    let context = bidi_ok(
        socket,
        next_id,
        "browsingContext.create",
        json!({"type": "tab"}),
    )
    .await["context"]
        .as_str()
        .expect("context")
        .to_owned();
    bidi_ok(
        socket,
        next_id,
        "browsingContext.navigate",
        json!({"context": context, "url": url, "wait": "complete"}),
    )
    .await;
    context
}

fn active_tab_visibility(target_id: u64) -> String {
    format!(
        r"(async () => {{
            const tabs = await chrome.tabs.query({{}});
            const tab = tabs.find((entry) => entry.id === {target_id});
            return tab.url === undefined ? null : tab.url;
        }})()"
    )
}

async fn assert_action_state(
    socket: &mut BidiSocket,
    next_id: &mut u64,
    extension: &str,
    tab: Option<u64>,
) {
    let state = bidi_ok(
        socket,
        next_id,
        "tinybrowser:webExtension.actionState",
        match tab {
            Some(tab) => json!({"extension": extension, "tab": tab}),
            None => json!({"extension": extension}),
        },
    )
    .await;
    assert_eq!(state["enabled"], json!(true), "{state}");
    assert_eq!(state["title"], json!("Active"), "{state}");
    assert_eq!(state["tab"].as_u64(), tab, "{state}");
}

fn bidi_tab_id(context: &str) -> u64 {
    context
        .strip_prefix('t')
        .and_then(|raw| raw.parse::<u64>().ok())
        .unwrap_or_else(|| panic!("context {context} is not a tab"))
}

fn install_extension_root<const N: usize>(
    fixture: &Fixture,
    root: &Path,
    permissions: [&str; N],
) -> ExtensionId {
    let mut files = FileMap::new();
    for entry in walk_extension(root) {
        insert(&mut files, &entry.0, &entry.1);
    }
    let granted = GrantedPermissions::new(
        permissions
            .iter()
            .filter_map(|name| Permission::from_name(name)),
        Vec::<MatchPattern>::new(),
    );
    install_with(fixture, files, granted)
}

fn walk_extension(root: &Path) -> Vec<(String, Vec<u8>)> {
    let mut files = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(directory) = stack.pop() {
        for entry in std::fs::read_dir(&directory).expect("read extension dir") {
            let entry = entry.expect("extension entry");
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else {
                let relative = path
                    .strip_prefix(root)
                    .expect("relative path")
                    .to_string_lossy()
                    .replace('\\', "/");
                files.push((relative, std::fs::read(&path).expect("extension file")));
            }
        }
    }
    files
}

async fn bidi_await_value(
    socket: &mut BidiSocket,
    next_id: &mut u64,
    context: &str,
    expression: &str,
) -> serde_json::Value {
    let evaluated = bidi_call(
        socket,
        next_id,
        "script.evaluate",
        json!({
            "expression": expression,
            "target": {"context": context},
            "awaitPromise": true,
            "resultOwnership": "none",
        }),
    )
    .await;
    assert_eq!(evaluated["type"], json!("success"), "{evaluated}");
    evaluated["result"]["result"]["value"].clone()
}

// https://developer.chrome.com/docs/extensions/reference/api/scripting — the scripting surface reaches a committed tab, names its frames, and honours the host grant.
fn scripting_files() -> FileMap {
    let mut files = FileMap::new();
    insert(
        &mut files,
        "manifest.json",
        br#"{"manifest_version": 3, "name": "Scripting Extension", "version": "1.0",
            "permissions": ["scripting", "userScripts", "offscreen", "storage"],
            "host_permissions": ["http://127.0.0.1/*"]}"#,
    );
    insert(
        &mut files,
        "page.html",
        b"<!doctype html><title>Extension page</title>",
    );
    insert(
        &mut files,
        "inject.js",
        b"document.documentElement.dataset.fileInjected = 'yes';",
    );
    insert(
        &mut files,
        "dynamic.js",
        b"document.documentElement.dataset.dynamic = 'yes';",
    );
    insert(
        &mut files,
        "offscreen.html",
        b"<!doctype html><script src=\"offscreen.js\"></script>",
    );
    insert(
        &mut files,
        "offscreen.js",
        b"chrome.runtime.onMessage.addListener((message, sender, sendResponse) => { if (message && message.kind === 'ping') { sendResponse({pong: true}); } });",
    );
    files
}

const SCRIPTING_PAGE: &[u8] = br#"<!doctype html><title>Scripting target</title>
<style>#target { color: rgb(9, 9, 9) !important; }</style>
<p id="target">target</p>
<iframe src="/scripting-frame"></iframe>
<script>window.pageOnly = 'page';</script>"#;

fn scripting_server() -> TestServer {
    TestServer::start(
        vec![
            ("/scripting-target", ok("text/html", SCRIPTING_PAGE)),
            (
                "/scripting-frame",
                ok(
                    "text/html",
                    b"<!doctype html><title>Scripting frame</title><p id=\"frame\">frame</p>",
                ),
            ),
            (
                "/scripting-next",
                ok(
                    "text/html",
                    b"<!doctype html><title>Scripting next</title><p id=\"target\">next</p>",
                ),
            ),
        ],
        None,
    )
}

fn scripting_grant() -> GrantedPermissions {
    GrantedPermissions::new(
        [
            Permission::Scripting,
            Permission::UserScripts,
            Permission::Offscreen,
            Permission::Storage,
        ],
        [MatchPattern::parse("http://127.0.0.1/*").expect("host pattern")],
    )
}

// https://developer.chrome.com/docs/extensions/reference/api/scripting#type-InjectionTarget — an extension has no tabs API yet, so the test finds the tab whose document reports the token.
fn scripting_tab_id(client: &mut cdp::Client, session: &str, needle: &str) -> i64 {
    let expression = format!(
        r"(async () => {{
            for (let id = 1; id < 64; id++) {{
                let results;
                try {{
                    results = await chrome.scripting.executeScript({{target: {{tabId: id}}, func: () => location.href}});
                }} catch (error) {{
                    continue;
                }}
                if (results.some((result) => typeof result.result === 'string' && result.result.includes({needle:?}))) {{
                    return id;
                }}
            }}
            return -1;
        }})()"
    );
    evaluate(client, session, &expression)
        .as_i64()
        .expect("tab id")
}

struct ScriptingFixture {
    fixture: Fixture,
    client: cdp::Client,
    server: TestServer,
    id: String,
    page: String,
    session: String,
    target: String,
    tab: i64,
}

fn scripting_fixture(prefix: &str) -> ScriptingFixture {
    let mut fixture = Fixture::new(prefix);
    let id = install_with(&fixture, scripting_files(), scripting_grant()).to_string();
    fixture.spawn_daemon();
    let _ = fixture.wait_json();
    let mut client = fixture.connect();
    let server = scripting_server();
    let page = load_page(
        &mut client,
        &format!("chrome-extension://{id}/page.html"),
        Duration::from_secs(10),
    );
    let target = format!("http://{}/scripting-target", server.address());
    let session = load_page(&mut client, &target, Duration::from_secs(10));
    let tab = scripting_tab_id(&mut client, &page, "/scripting-target");
    assert!(tab > 0, "the target tab was not found");
    ScriptingFixture {
        fixture,
        client,
        server,
        id,
        page,
        session,
        target,
        tab,
    }
}

#[test]
fn scripting_execute_script_reaches_isolated_and_main_worlds() {
    let mut scripting = scripting_fixture("tinybrowser-scripting");
    let tab = scripting.tab;
    let target = scripting.session.clone();
    let isolated = evaluate(
        &mut scripting.client,
        &scripting.page,
        &format!(
            r"(async () => {{
                const results = await chrome.scripting.executeScript({{
                    target: {{tabId: {tab}, allFrames: true}},
                    func: () => ({{ href: location.href, marker: (globalThis.__scriptingIsolated = 'iso') }}),
                }});
                return results.map((result) => ({{ frameId: result.frameId, documentId: result.documentId, result: result.result }}));
            }})()"
        ),
    );
    let frames = isolated.as_array().expect("results");
    assert_eq!(frames.len(), 2, "the main frame and its child: {isolated}");
    assert_eq!(frames[0]["frameId"], json!(0));
    assert_eq!(frames[0]["result"]["href"], json!(scripting.target));
    assert_eq!(frames[0]["result"]["marker"], json!("iso"));
    assert!(
        frames[1]["result"]["href"]
            .as_str()
            .is_some_and(|href| href.ends_with("/scripting-frame")),
        "the child frame ran the same function: {isolated}"
    );
    assert_ne!(
        frames[0]["documentId"], frames[1]["documentId"],
        "each committed document has its own id"
    );
    assert_eq!(
        evaluate(
            &mut scripting.client,
            &target,
            "typeof globalThis.__scriptingIsolated"
        ),
        json!("undefined"),
        "the ISOLATED world is not the page world"
    );

    // https://developer.chrome.com/docs/extensions/reference/api/scripting#method-executeScript — a script injected into the ISOLATED world runs in the extension's world, so chrome.* names the extension and the listeners it registers receive extension messages.
    let injected_id = evaluate(
        &mut scripting.client,
        &scripting.page,
        &format!(
            r"(async () => {{
                const results = await chrome.scripting.executeScript({{
                    target: {{tabId: {tab}}},
                    func: () => {{
                        const id = chrome.runtime.id;
                        chrome.runtime.onMessage.addListener((message, sender, sendResponse) => {{
                            if (message && message.kind === 'ping') {{
                                sendResponse({{ id, pong: true }});
                            }}
                        }});
                        return id;
                    }},
                }});
                return results[0].result;
            }})()"
        ),
    );
    assert_eq!(injected_id, json!(scripting.id));
    let reply = evaluate(
        &mut scripting.client,
        &scripting.page,
        &format!("chrome.tabs.sendMessage({tab}, {{kind: 'ping'}})"),
    );
    assert_eq!(
        reply["pong"],
        json!(true),
        "tabs.sendMessage reaches the injected isolated world: {reply}"
    );

    evaluate(
        &mut scripting.client,
        &scripting.page,
        &format!(
            "chrome.scripting.executeScript({{target: {{tabId: {tab}}}, world: 'MAIN', func: () => {{ window.__scriptingMain = 'main'; }}}})"
        ),
    );
    assert_eq!(
        evaluate(&mut scripting.client, &target, "window.__scriptingMain"),
        json!("main"),
        "the MAIN world shares the page globals"
    );

    let file_results = evaluate(
        &mut scripting.client,
        &scripting.page,
        &format!(
            "chrome.scripting.executeScript({{target: {{tabId: {tab}}}, files: ['inject.js']}})"
        ),
    );
    assert_eq!(
        evaluate(
            &mut scripting.client,
            &target,
            "document.documentElement.dataset.fileInjected"
        ),
        json!("yes"),
        "a declared file resolves against the extension root: {file_results}"
    );
}

#[test]
fn scripting_execute_script_denies_a_host_without_a_grant() {
    let mut scripting = scripting_fixture("tinybrowser-scripting-host");
    // https://developer.chrome.com/docs/extensions/reference/api/scripting#method-executeScript — a host the manifest does not request is denied with the committed URL.
    load_page(
        &mut scripting.client,
        "data:text/html,<title>denied</title>",
        Duration::from_secs(10),
    );
    let message = evaluate(
        &mut scripting.client,
        &scripting.page,
        r"(async () => {
            for (let id = 1; id < 64; id++) {
                try {
                    await chrome.scripting.executeScript({target: {tabId: id}, func: () => 1});
                } catch (error) {
                    if (error.message.includes('data:text/html')) {
                        return error.message;
                    }
                }
            }
            return null;
        })()",
    );
    assert!(
        message.as_str().is_some_and(
            |message| message.starts_with("Cannot access contents of url \"data:text/html")
        ),
        "a denied frame reports the committed URL: {message}"
    );
}

#[test]
fn scripting_css_injection_honours_the_origin() {
    let mut scripting = scripting_fixture("tinybrowser-scripting-css");
    let tab = scripting.tab;
    // https://developer.chrome.com/docs/extensions/reference/api/scripting#method-insertCSS — a USER-origin sheet outranks the author's own !important rule.
    let css = "#target { color: rgb(4, 5, 6) !important; }";
    evaluate(
        &mut scripting.client,
        &scripting.page,
        &format!(
            "chrome.scripting.insertCSS({{target: {{tabId: {tab}}}, css: {css:?}, origin: 'USER'}})"
        ),
    );
    let probe = evaluate(
        &mut scripting.client,
        &scripting.session,
        r"(() => {
            const element = document.getElementById('target');
            return { present: element !== null, href: location.href, color: element === null ? null : getComputedStyle(element).color };
        })()",
    );
    assert_eq!(
        probe["color"],
        json!("rgb(4, 5, 6)"),
        "a USER-origin sheet beats an author !important declaration: {probe}"
    );
    evaluate(
        &mut scripting.client,
        &scripting.page,
        &format!(
            "chrome.scripting.removeCSS({{target: {{tabId: {tab}}}, css: {css:?}, origin: 'USER'}})"
        ),
    );
    assert_eq!(
        evaluate(
            &mut scripting.client,
            &scripting.session,
            "getComputedStyle(document.getElementById('target')).color"
        ),
        json!("rgb(9, 9, 9)"),
        "removeCSS withdraws the named insertion"
    );
    let author_css = "#target { color: rgb(4, 5, 6); }";
    evaluate(
        &mut scripting.client,
        &scripting.page,
        &format!(
            "chrome.scripting.insertCSS({{target: {{tabId: {tab}}}, css: {author_css:?}, origin: 'AUTHOR'}})"
        ),
    );
    assert_eq!(
        evaluate(
            &mut scripting.client,
            &scripting.session,
            "getComputedStyle(document.getElementById('target')).color"
        ),
        json!("rgb(9, 9, 9)"),
        "an AUTHOR-origin normal declaration loses to the author's !important rule"
    );
    evaluate(
        &mut scripting.client,
        &scripting.page,
        &format!(
            "chrome.scripting.removeCSS({{target: {{tabId: {tab}}}, css: {author_css:?}, origin: 'AUTHOR'}})"
        ),
    );
}

#[test]
fn scripting_dynamic_content_scripts_run_on_later_navigation_and_survive_a_restart() {
    let ScriptingFixture {
        mut fixture,
        mut client,
        server,
        page,
        ..
    } = scripting_fixture("tinybrowser-scripting-dynamic");
    let target = load_page(&mut client, "about:blank", Duration::from_secs(10));

    let registered = evaluate(
        &mut client,
        &page,
        r"(async () => {
            await chrome.scripting.registerContentScripts([{
                id: 'dynamic',
                matches: ['http://127.0.0.1/*'],
                js: ['dynamic.js'],
                runAt: 'document_end',
            }]);
            return await chrome.scripting.getRegisteredContentScripts();
        })()",
    );
    assert_eq!(registered[0]["id"], json!("dynamic"));
    assert_eq!(registered[0]["persistAcrossSessions"], json!(true));
    assert_eq!(registered[0]["runAt"], json!("document_end"));

    client
        .call(
            "Page.navigate",
            &json!({"url": format!("http://{}/scripting-next", server.address())}),
            Some(&target),
        )
        .expect("navigate");
    crate::fixture::wait_for_load(&mut client, &target, Duration::from_secs(10));
    assert_eq!(
        evaluate(
            &mut client,
            &target,
            "document.documentElement.dataset.dynamic"
        ),
        json!("yes"),
        "a registered script runs on a later navigation"
    );

    drop(client);
    restart_daemon(&mut fixture, &[], &[]);
    let mut client = fixture.connect();
    let restarted = format!("http://{}/scripting-target", server.address());
    let target = load_page(&mut client, &restarted, Duration::from_secs(10));
    assert_eq!(
        evaluate(
            &mut client,
            &target,
            "document.documentElement.dataset.dynamic"
        ),
        json!("yes"),
        "persistAcrossSessions keeps the registration across a restart"
    );
}

#[test]
fn user_scripts_stay_off_until_the_embedder_enables_them() {
    let mut scripting = scripting_fixture("tinybrowser-user-scripts");
    let denied = evaluate(
        &mut scripting.client,
        &scripting.page,
        r"(async () => {
            try {
                await chrome.userScripts.register([{id: 'user', matches: ['http://127.0.0.1/*'], js: [{code: '1'}]}]);
                return null;
            } catch (error) {
                return error.message;
            }
        })()",
    );
    assert!(
        denied
            .as_str()
            .is_some_and(|message| message.contains("userScripts API is not available")),
        "the API is off by default: {denied}"
    );

    let ScriptingFixture {
        mut fixture,
        client,
        server,
        id,
        ..
    } = scripting;
    drop(client);
    restart_daemon(&mut fixture, &["--allow-user-scripts"], &[]);
    let mut client = fixture.connect();
    let extension = load_page(
        &mut client,
        &format!("chrome-extension://{id}/page.html"),
        Duration::from_secs(10),
    );
    let page = format!("http://{}/scripting-target", server.address());
    let target = load_page(&mut client, &page, Duration::from_secs(10));
    let tab = scripting_tab_id(&mut client, &extension, "/scripting-target");
    assert!(tab > 0, "the target tab was not found");

    let executed = evaluate(
        &mut client,
        &extension,
        &format!(
            r#"(async () => {{
                await chrome.userScripts.register([{{
                    id: 'user',
                    matches: ['http://127.0.0.1/*'],
                    js: [{{code: 'document.documentElement.dataset.userScript = "yes";'}}],
                }}]);
                const scripts = await chrome.userScripts.getScripts();
                await chrome.userScripts.execute({{
                    target: {{tabId: {tab}}},
                    js: [{{code: 'document.documentElement.dataset.userExecute = "yes";'}}],
                }});
                return scripts.map((script) => script.id);
            }})()"#
        ),
    );
    assert_eq!(executed, json!(["user"]));
    assert_eq!(
        evaluate(
            &mut client,
            &target,
            "document.documentElement.dataset.userExecute"
        ),
        json!("yes"),
        "userScripts.execute runs in the USER_SCRIPT world"
    );
    assert_eq!(
        evaluate(
            &mut client,
            &target,
            "document.documentElement.dataset.userScript"
        ),
        json!(null),
        "a registration waits for a later navigation"
    );
}

#[test]
fn offscreen_a_document_is_hidden_answers_messages_and_closes_with_the_extension() {
    let mut scripting = scripting_fixture("tinybrowser-offscreen");
    let extension = scripting.page.clone();
    let created = evaluate(
        &mut scripting.client,
        &extension,
        r"(async () => {
            await chrome.offscreen.createDocument({
                url: 'offscreen.html',
                reasons: ['TESTING'],
                justification: 'the test needs a hidden page',
            });
            return await chrome.offscreen.hasDocument();
        })()",
    );
    assert_eq!(created, json!(true), "the document was created");
    assert_eq!(
        evaluate(
            &mut scripting.client,
            &extension,
            "document.visibilityState"
        ),
        json!("visible"),
        "the extension page is unaffected by the hidden document"
    );
    assert_eq!(
        evaluate(
            &mut scripting.client,
            &extension,
            r"(async () => {
                try {
                    await chrome.offscreen.createDocument({url: 'offscreen.html', reasons: ['TESTING'], justification: 'again'});
                    return 'created';
                } catch (error) {
                    return error.message;
                }
            })()"
        ),
        json!("Only a single offscreen document may be created."),
        "an extension owns at most one offscreen document"
    );

    let reply = poll_until("the offscreen document answers a runtime message", || {
        let value = evaluate(
            &mut scripting.client,
            &extension,
            "(async () => { try { return await chrome.runtime.sendMessage({kind: 'ping'}); } catch (error) { return String(error); } })()",
        );
        value
            .as_object()
            .filter(|reply| reply.get("pong") == Some(&json!(true)))
            .map(|_| value.clone())
    });
    assert_eq!(reply["pong"], json!(true), "the hidden page answered");

    let closed = evaluate(
        &mut scripting.client,
        &extension,
        r"(async () => {
            await chrome.offscreen.closeDocument();
            const open = await chrome.offscreen.hasDocument();
            let refused = null;
            try {
                await chrome.offscreen.closeDocument();
            } catch (error) {
                refused = error.message;
            }
            return {open, refused};
        })()",
    );
    assert_eq!(closed["open"], json!(false));
    assert_eq!(closed["refused"], json!("No current offscreen document."));
}

fn debugger_files() -> FileMap {
    let mut files = FileMap::new();
    insert(
        &mut files,
        "manifest.json",
        br#"{"manifest_version": 3, "name": "Debugger Extension", "version": "1.0",
            "permissions": ["debugger"]}"#,
    );
    insert(
        &mut files,
        "page.html",
        b"<!doctype html><title>Debugger page</title>",
    );
    files
}

// https://developer.chrome.com/docs/extensions/reference/api/debugger — an extension speaks CDP to the tab through the browser's own session, one client per target.
#[test]
#[expect(
    clippy::too_many_lines,
    reason = "the protocol walk reads as one ordered script from targets to detach"
)]
fn the_debugger_namespace_drives_a_tab_through_the_protocol() {
    let mut fixture = Fixture::new("tinybrowser-extension-debugger");
    let id = install_with(
        &fixture,
        debugger_files(),
        GrantedPermissions::new([Permission::Debugger], []),
    );
    fixture.spawn_daemon_args(&["--no-sandbox"], &[]);
    let _ = fixture.wait_json();
    let mut client = fixture.connect();

    let server = TestServer::start(
        vec![(
            "/",
            ok(
                "text/html",
                b"<!doctype html><title>Debug target</title><p>target</p>",
            ),
        )],
        None,
    );
    let web = format!("http://{}/", server.address());
    let _web_session = load_page(&mut client, &web, Duration::from_secs(10));
    let page = format!("chrome-extension://{id}/page.html");
    let extension = load_page(&mut client, &page, Duration::from_secs(10));

    let targets = evaluate(
        &mut client,
        &extension,
        "(async () => await chrome.debugger.getTargets())()",
    );
    let target = targets
        .as_array()
        .expect("target list")
        .iter()
        .find(|target| target["url"].as_str() == Some(web.as_str()))
        .expect("the page target");
    assert!(
        target["tabId"].is_i64(),
        "getTargets names the live page target: {targets}"
    );
    let tab_id = target["tabId"].as_i64().expect("tab id");

    let attached = evaluate(
        &mut client,
        &extension,
        &format!(r"(async () => await chrome.debugger.attach({{tabId: {tab_id}}}, '1.3'))()"),
    );
    assert_eq!(attached, json!({}));
    let again = evaluate(
        &mut client,
        &extension,
        &format!(
            r"(async () => await chrome.debugger.attach({{tabId: {tab_id}}}, '1.3')
                .then(() => null, error => error.message))()"
        ),
    );
    assert_eq!(
        again,
        json!(format!(
            "Another debugger is already attached to the tab with id: {tab_id}."
        )),
        "one target accepts one debugger client"
    );

    let info = evaluate(
        &mut client,
        &extension,
        &format!(
            r"(async () => await chrome.debugger.sendCommand({{tabId: {tab_id}}}, 'Target.getTargetInfo'))()"
        ),
    );
    assert_eq!(
        info["targetInfo"]["targetId"],
        json!(tab_id.to_string()),
        "the command answers from the target's own session"
    );

    let evaluated = evaluate(
        &mut client,
        &extension,
        &format!(
            r"(async () => await chrome.debugger.sendCommand({{tabId: {tab_id}}},
                'Runtime.evaluate', {{expression: '6 * 7', returnByValue: true}}))()"
        ),
    );
    assert_eq!(evaluated["result"]["value"], json!(42));

    let unsupported = evaluate(
        &mut client,
        &extension,
        &format!(
            r"(async () => await chrome.debugger.attach({{tabId: {tab_id}}}, '9.9')
                .then(() => null, error => error.message))()"
        ),
    );
    assert_eq!(
        unsupported,
        json!("Requested protocol version is not supported: 9.9.")
    );

    let loaded = evaluate(
        &mut client,
        &extension,
        &format!(
            r"(async () => {{
  const loaded = new Promise(resolve => {{
    const listener = (source, method, params) => {{
      if (method !== 'Page.loadEventFired') {{
        return;
      }}
      chrome.debugger.onEvent.removeListener(listener);
      resolve({{source, method, params}});
    }};
    chrome.debugger.onEvent.addListener(listener);
  }});
  await chrome.debugger.sendCommand({{tabId: {tab_id}}}, 'Page.enable');
  await chrome.debugger.sendCommand({{tabId: {tab_id}}}, 'Page.reload');
  return Promise.race([loaded, new Promise(resolve => setTimeout(() => resolve(null), 5000))]);
}})()"
        ),
    );
    assert_eq!(loaded["method"], json!("Page.loadEventFired"));
    assert_eq!(loaded["source"]["tabId"], json!(tab_id));
    assert!(loaded["params"]["timestamp"].is_number());

    let detached = evaluate(
        &mut client,
        &extension,
        &format!(r"(async () => await chrome.debugger.detach({{tabId: {tab_id}}}))()"),
    );
    assert_eq!(detached, json!({}));
    let after_detach = evaluate(
        &mut client,
        &extension,
        &format!(
            r"(async () => await chrome.debugger.sendCommand({{tabId: {tab_id}}},
                'Runtime.evaluate', {{expression: '1'}}).then(() => null, error => error.message))()"
        ),
    );
    assert_eq!(
        after_detach,
        json!(format!(
            "Debugger is not attached to the tab with id: {tab_id}."
        )),
        "a detached session answers no more commands"
    );

    let missing = evaluate(
        &mut client,
        &extension,
        "(async () => await chrome.debugger.attach({tabId: 999999}, '1.3').then(() => null, error => error.message))()",
    );
    assert_eq!(missing, json!("No tab with given id 999999."));
}

const OTHER_ROOT: &str = "/tmp/tinybrowser-e2e-extension-other";

fn other_extension_files() -> FileMap {
    let mut files = FileMap::new();
    insert(
        &mut files,
        "manifest.json",
        br#"{"manifest_version": 3, "name": "Other Extension", "version": "1.0",
            "permissions": ["storage"]}"#,
    );
    insert(
        &mut files,
        "page.html",
        b"<!doctype html><title>Other page</title>",
    );
    files
}

struct AttachedDebugger {
    client: cdp::Client,
    web: String,
    web_session: String,
    extension: String,
    other: ExtensionId,
    tab_id: i64,
    _server: TestServer,
    _fixture: Fixture,
}

// https://developer.chrome.com/docs/extensions/reference/api/debugger — one extension attaches to an ordinary page while a second extension is installed beside it.
fn attach_debugger_beside_another_extension(name: &str) -> AttachedDebugger {
    let mut fixture = Fixture::new(name);
    let installed: Vec<ExtensionId> = try_install_all(
        &fixture,
        vec![
            UnpackedInstall {
                root: ROOT,
                files: debugger_files(),
                granted: GrantedPermissions::new([Permission::Debugger], []),
            },
            UnpackedInstall {
                root: OTHER_ROOT,
                files: other_extension_files(),
                granted: GrantedPermissions::new([Permission::Storage], []),
            },
        ],
    )
    .into_iter()
    .map(|installed| installed.expect("install"))
    .collect();
    let [id, other] = installed[..] else {
        panic!("two installs answer two ids: {installed:?}");
    };
    assert_ne!(id, other, "the two extensions have their own ids");
    fixture.spawn_daemon_args(&["--no-sandbox"], &[]);
    let _ = fixture.wait_json();
    let mut client = fixture.connect();
    let server = TestServer::start(
        vec![(
            "/",
            ok("text/html", b"<!doctype html><title>Debug target</title>"),
        )],
        None,
    );
    let web = format!("http://{}/", server.address());
    let web_session = load_page(&mut client, &web, Duration::from_secs(10));
    let extension = load_page(
        &mut client,
        &format!("chrome-extension://{id}/page.html"),
        Duration::from_secs(10),
    );
    let targets = evaluate(
        &mut client,
        &extension,
        "(async () => await chrome.debugger.getTargets())()",
    );
    let tab_id = targets
        .as_array()
        .expect("target list")
        .iter()
        .find(|target| target["url"].as_str() == Some(web.as_str()))
        .and_then(|target| target["tabId"].as_i64())
        .expect("the page target");
    let attached = evaluate(
        &mut client,
        &extension,
        &format!(
            r"(async () => {{
  globalThis.__detached = [];
  chrome.debugger.onDetach.addListener((source, reason) => globalThis.__detached.push({{source, reason}}));
  return await chrome.debugger.attach({{tabId: {tab_id}}}, '1.3');
}})()"
        ),
    );
    assert_eq!(attached, json!({}));
    AttachedDebugger {
        _fixture: fixture,
        client,
        web,
        web_session,
        extension,
        other,
        tab_id,
        _server: server,
    }
}

impl AttachedDebugger {
    fn send_command(&mut self, method: &str, params: &serde_json::Value) -> serde_json::Value {
        evaluate(
            &mut self.client,
            &self.extension,
            &format!(
                r"(async () => await chrome.debugger.sendCommand({{tabId: {}}}, {}, {})
                    .then(result => ({{result}}), error => ({{error: error.message}})))()",
                self.tab_id,
                json!(method),
                params,
            ),
        )
    }

    fn wait_for_detach(&mut self) -> serde_json::Value {
        let client = &mut self.client;
        let extension = self.extension.as_str();
        poll_until("chrome.debugger.onDetach", || {
            let detached = evaluate(client, extension, "globalThis.__detached");
            detached
                .as_array()
                .is_some_and(|events| !events.is_empty())
                .then_some(detached)
        })
    }

    fn assert_still_attached(&mut self) {
        let href = self.send_command(
            "Runtime.evaluate",
            &json!({"expression": "location.href", "returnByValue": true}),
        );
        assert_eq!(
            href["result"]["result"]["value"],
            json!(self.web),
            "the session stays on the page it was allowed to debug: {href}"
        );
        assert_eq!(
            evaluate(&mut self.client, &self.extension, "globalThis.__detached"),
            json!([]),
            "a refused command does not end the session"
        );
    }

    fn assert_detached_from_tab(&mut self) {
        let detached = self.wait_for_detach();
        assert_eq!(
            detached,
            json!([{"source": {"tabId": self.tab_id}, "reason": "target_closed"}]),
            "the client hears onDetach once, with target_closed"
        );
        let after = self.send_command(
            "Runtime.evaluate",
            &json!({"expression": "1", "returnByValue": true}),
        );
        assert_eq!(
            after,
            json!({"error": format!("Debugger is not attached to the tab with id: {}.", self.tab_id)}),
            "the detached session answers no more commands"
        );
    }
}

// https://source.chromium.org/chromium/chromium/src/+/main:content/browser/devtools/render_frame_devtools_agent_host.cc — a navigation to a URL the client may not attach to detaches it before the document can answer.
#[test]
fn a_debugger_detaches_when_its_tab_navigates_to_another_extension() {
    let mut debugger =
        attach_debugger_beside_another_extension("tinybrowser-extension-debugger-navigation");
    let other_page = format!("chrome-extension://{}/page.html", debugger.other);
    let web_session = debugger.web_session.clone();
    debugger
        .client
        .call(
            "Page.navigate",
            &json!({"url": other_page}),
            Some(&web_session),
        )
        .expect("navigate the debugged tab");
    debugger.assert_detached_from_tab();
}

// https://source.chromium.org/chromium/chromium/src/+/main:content/browser/devtools/protocol/page_handler.cc — PageHandler::CheckNavigationAllowed refuses the command before the navigation starts; target_handler.cc refuses Target commands to an untrusted client.
#[test]
fn a_debugger_cannot_navigate_or_open_targets_into_another_extension() {
    let mut debugger =
        attach_debugger_beside_another_extension("tinybrowser-extension-debugger-navigate-command");
    let other_page = format!("chrome-extension://{}/page.html", debugger.other);
    let navigated = debugger.send_command("Page.navigate", &json!({"url": other_page}));
    assert_eq!(
        navigated,
        json!({"error": r#"{"code":-32000,"message":"Not allowed"}"#}),
        "Page.navigate to another extension's page is refused"
    );
    let created = debugger.send_command("Target.createTarget", &json!({"url": other_page}));
    assert_eq!(
        created,
        json!({"error": r#"{"code":-32000,"message":"Not allowed"}"#}),
        "an extension client cannot open targets"
    );
    let attached = debugger.send_command(
        "Target.attachToTarget",
        &json!({"targetId": debugger.tab_id.to_string(), "flatten": true}),
    );
    assert_eq!(
        attached,
        json!({"error": r#"{"code":-32000,"message":"Not allowed"}"#}),
        "an extension client cannot attach to other targets"
    );
    debugger.assert_still_attached();
}

// https://source.chromium.org/chromium/chromium/src/+/main:chrome/browser/extensions/api/debugger/debugger_api.cc — MayReadLocalFiles is util::AllowFileAccess, which this engine never grants.
#[test]
fn a_debugger_never_reaches_file_urls() {
    let mut debugger =
        attach_debugger_beside_another_extension("tinybrowser-extension-debugger-file");
    let navigated = debugger.send_command("Page.navigate", &json!({"url": "file:///etc/hosts"}));
    assert_eq!(
        navigated,
        json!({"error": r#"{"code":-32000,"message":"Navigating to local URL is not allowed"}"#}),
        "Page.navigate to a file URL is refused"
    );
    let view_source = debugger.send_command(
        "Page.navigate",
        &json!({"url": "view-source:file:///etc/hosts"}),
    );
    assert_eq!(
        view_source,
        json!({"error": r#"{"code":-32000,"message":"Navigating to local URL is not allowed"}"#}),
        "view-source: is checked by the URL it wraps"
    );
    debugger.assert_still_attached();
}

// https://developer.chrome.com/docs/extensions/reference/api/webNavigation — the events the extension hears follow the frame tree.
fn navigation_probe() -> String {
    r"(() => {
  globalThis.__nav = [];
  for (const name of [
    'onBeforeNavigate', 'onCommitted', 'onDOMContentLoaded', 'onCompleted',
    'onErrorOccurred', 'onHistoryStateUpdated', 'onReferenceFragmentUpdated',
    'onCreatedNavigationTarget',
  ]) {
    chrome.webNavigation[name].addListener(details => {
      globalThis.__nav.push({name, details});
    });
  }
  return true;
})()"
        .to_owned()
}

fn navigation_files() -> FileMap {
    let mut files = FileMap::new();
    insert(
        &mut files,
        "manifest.json",
        br#"{"manifest_version": 3, "name": "Navigation Extension", "version": "1.0",
            "permissions": ["webNavigation"]}"#,
    );
    insert(
        &mut files,
        "page.html",
        b"<!doctype html><title>Navigation page</title>",
    );
    files
}

// https://developer.chrome.com/docs/extensions/reference/api/webNavigation — the frame tree the events describe is the tree the query API returns.
#[test]
fn web_navigation_reports_frames_and_answers_queries_from_the_same_state() {
    let mut fixture = Fixture::new("tinybrowser-extension-web-navigation");
    let id = install_with(
        &fixture,
        navigation_files(),
        GrantedPermissions::new(
            [Permission::WebNavigation],
            [MatchPattern::parse("<all_urls>").expect("pattern")],
        ),
    );
    fixture.spawn_daemon();
    let _ = fixture.wait_json();
    let mut client = fixture.connect();

    let page = format!("chrome-extension://{id}/page.html");
    let extension = load_page(&mut client, &page, Duration::from_secs(10));
    assert_eq!(
        evaluate(&mut client, &extension, &navigation_probe()),
        json!(true)
    );

    let server = TestServer::start(
        vec![(
            "/first",
            ok(
                "text/html",
                b"<!doctype html><title>First</title><p>first</p>",
            ),
        )],
        None,
    );
    let web = format!("http://{}/first", server.address());
    let _web_session = load_page(&mut client, &web, Duration::from_secs(10));

    let committed = poll_until("a committed navigation", || {
        let value = evaluate(
            &mut client,
            &extension,
            "(() => { const entry = globalThis.__nav.find(entry => entry.name === 'onCommitted'); return entry ? entry.details : null; })()",
        );
        value.is_object().then_some(value)
    });
    let completed = poll_until("a completed navigation", || {
        let value = evaluate(
            &mut client,
            &extension,
            "(() => { const entry = globalThis.__nav.find(entry => entry.name === 'onCompleted'); return entry ? entry.details : null; })()",
        );
        value.is_object().then_some(value)
    });
    assert_eq!(committed["url"], json!(web));
    assert_eq!(committed["frameId"], json!(0));
    assert_eq!(completed["url"], json!(web));
    assert_eq!(
        completed["documentId"], committed["documentId"],
        "one document across the event steps"
    );
    let before = evaluate(
        &mut client,
        &extension,
        "(() => { const entry = globalThis.__nav.find(entry => entry.name === 'onBeforeNavigate'); return entry ? entry.details.url : null; })()",
    );
    assert_eq!(before, json!(web));

    let tab_id = completed["tabId"].as_i64().expect("tab id");
    let mut query = |script: String| evaluate(&mut client, &extension, &script);
    let frames = query(format!(
        r"(async () => await chrome.webNavigation.getAllFrames({{tabId: {tab_id}}}))()"
    ));
    let frames = frames.as_array().expect("frame list");
    assert_eq!(frames.len(), 1, "the page has a single frame: {frames:?}");
    assert_eq!(frames[0]["frameId"], json!(0));
    assert_eq!(frames[0]["url"], json!(web));
    assert_eq!(frames[0]["documentId"], committed["documentId"]);
    assert_eq!(frames[0]["parentFrameId"], json!(-1));

    let frame = query(format!(
        r"(async () => await chrome.webNavigation.getFrame({{documentId: {:?}}}))()",
        completed["documentId"].as_str().expect("document id")
    ));
    assert_eq!(frame["url"], json!(web));
    assert_eq!(frame["frameId"], json!(0));

    let by_ids = query(format!(
        r"(async () => await chrome.webNavigation.getFrame({{tabId: {tab_id}, frameId: 0}}))()"
    ));
    assert_eq!(by_ids["documentId"], committed["documentId"]);
}

fn cookies_files() -> FileMap {
    let mut files = FileMap::new();
    insert(
        &mut files,
        "manifest.json",
        br#"{"manifest_version": 3, "name": "Cookies Extension", "version": "1.0",
            "permissions": ["cookies"]}"#,
    );
    insert(
        &mut files,
        "page.html",
        b"<!doctype html><title>Cookies page</title>",
    );
    files
}

fn cookies_probe(url: &str, site: &str) -> String {
    format!(
        r"(async () => {{
  const url = {url:?};
  globalThis.__cookieChanges = [];
  chrome.cookies.onChanged.addListener(change => globalThis.__cookieChanges.push(change));
  const set = await chrome.cookies.set({{
    url, name: 'token', value: 'abc', expirationDate: Date.now() / 1000 + 3600,
  }});
  const got = await chrome.cookies.get({{url, name: 'token'}});
  const all = await chrome.cookies.getAll({{url}});
  const stores = await chrome.cookies.getAllCookieStores();
  const partitioned = await chrome.cookies.set({{
    url, name: 'partitioned', value: 'yes', secure: true,
    partitionKey: {{topLevelSite: {site:?}, hasCrossSiteAncestor: false}},
  }});
  const partitionAll = await chrome.cookies.getAll({{
    partitionKey: {{topLevelSite: {site:?}}},
  }});
  const removed = await chrome.cookies.remove({{url, name: 'token'}});
  const after = await chrome.cookies.get({{url, name: 'token'}});
  const badUrl = await chrome.cookies.get({{url: 'not a url', name: 'token'}})
      .then(() => null, error => error.message);
  const badHost = await chrome.cookies.get({{url: 'https://example.com/', name: 'token'}})
      .then(() => null, error => error.message);
  const badStore = await chrome.cookies
      .get({{url, name: 'token', storeId: 'bogus'}})
      .then(() => null, error => error.message);
  return {{
    set, got, all, stores, partitioned, partitionAll, removed, after,
    badUrl, badHost, badStore,
  }};
}})()"
    )
}

// https://developer.chrome.com/docs/extensions/reference/api/cookies — the extension reads and writes the same jar the pages use, scoped by store, partition and host permission.
#[test]
fn cookies_read_and_write_the_page_jar() {
    let mut fixture = Fixture::new("tinybrowser-extension-cookies");
    let id = install_with(
        &fixture,
        cookies_files(),
        GrantedPermissions::new(
            [Permission::Cookies],
            [MatchPattern::parse("*://127.0.0.1/*").expect("pattern")],
        ),
    );
    fixture.spawn_daemon();
    let _ = fixture.wait_json();
    let mut client = fixture.connect();

    let server = TestServer::start(
        vec![(
            "/",
            ok(
                "text/html",
                b"<!doctype html><title>Cookies target</title><p>target</p>",
            ),
        )],
        None,
    );
    let web = format!("http://{}/", server.address());
    let web_session = load_page(&mut client, &web, Duration::from_secs(10));
    let page = format!("chrome-extension://{id}/page.html");
    let extension = load_page(&mut client, &page, Duration::from_secs(10));

    let site = format!("http://{}", server.address().ip());
    let probe = evaluate(&mut client, &extension, &cookies_probe(&web, &site));
    assert_eq!(probe["set"]["name"], json!("token"));
    assert_eq!(probe["set"]["value"], json!("abc"));
    assert_eq!(probe["set"]["storeId"], json!("0"));
    assert_eq!(probe["set"]["hostOnly"], json!(true));
    assert_eq!(probe["got"]["value"], json!("abc"));
    assert_eq!(
        probe["all"]
            .as_array()
            .expect("cookie list")
            .iter()
            .map(|cookie| cookie["name"].clone())
            .collect::<Vec<_>>(),
        vec![json!("token")]
    );
    let stores = probe["stores"].as_array().expect("store list");
    assert_eq!(stores.len(), 1);
    assert_eq!(stores[0]["id"], json!("0"));
    assert!(
        stores[0]["tabIds"]
            .as_array()
            .is_some_and(|tabs| tabs.len() >= 2),
        "the default store lists its tabs: {stores:?}"
    );
    assert_eq!(probe["partitioned"]["value"], json!("yes"));
    assert!(
        probe["partitionAll"]
            .as_array()
            .is_some_and(|cookies| cookies
                .iter()
                .any(|cookie| cookie["name"] == json!("partitioned"))),
        "a partitioned read sees the partitioned jar: {probe}"
    );
    assert_eq!(probe["removed"]["name"], json!("token"));
    assert_eq!(probe["after"], json!(null));
    assert_eq!(probe["badUrl"], json!("Invalid url: \"not a url\"."));
    assert_eq!(
        probe["badHost"],
        json!("No host permissions for cookies at url: \"https://example.com/\".")
    );
    assert_eq!(
        probe["badStore"],
        json!("Invalid cookie store id: \"bogus\".")
    );
    let changes = poll_until("the cookie change events", || {
        let value = evaluate(&mut client, &extension, "globalThis.__cookieChanges");
        let changes = value.as_array()?;
        changes
            .iter()
            .any(|change| change["removed"] == json!(true))
            .then_some(value)
    });
    assert!(
        changes.as_array().is_some_and(|changes| changes
            .iter()
            .any(|change| change["removed"] == json!(false)
                && change["cookie"]["name"] == json!("token"))),
        "onChanged reported the write: {changes:?}"
    );
    assert!(
        changes.as_array().is_some_and(|changes| changes
            .iter()
            .any(|change| change["removed"] == json!(true)
                && change["cookie"]["name"] == json!("token"))),
        "onChanged reported the removal: {changes:?}"
    );

    let visible = evaluate(&mut client, &web_session, "document.cookie");
    assert_eq!(
        visible,
        json!("partitioned=yes"),
        "the page sees the extension's cookie, minus the removed one"
    );
}

fn tab_groups_files() -> FileMap {
    let mut files = FileMap::new();
    insert(
        &mut files,
        "manifest.json",
        br#"{"manifest_version": 3, "name": "Groups Extension", "version": "1.0",
            "permissions": ["tabGroups"]}"#,
    );
    insert(
        &mut files,
        "page.html",
        b"<!doctype html><title>Groups page</title>",
    );
    files
}

// https://developer.chrome.com/docs/extensions/reference/api/tabGroups — with no tab strip, a group still has the id, window and index model, and every miss names the id.
#[test]
fn tab_groups_answer_from_the_group_model_and_name_the_missing_id() {
    let mut fixture = Fixture::new("tinybrowser-extension-tab-groups");
    let id = install_with(
        &fixture,
        tab_groups_files(),
        GrantedPermissions::new([Permission::TabGroups], []),
    );
    fixture.spawn_daemon();
    let _ = fixture.wait_json();
    let mut client = fixture.connect();
    let page = format!("chrome-extension://{id}/page.html");
    let extension = load_page(&mut client, &page, Duration::from_secs(10));

    let script = r"(async () => {
  const empty = await chrome.tabGroups.query({});
  const byColor = await chrome.tabGroups.query({color: 'blue'});
  const missing = await chrome.tabGroups.get(7).then(() => null, error => error.message);
  const update = await chrome.tabGroups
      .update(7, {collapsed: true}).then(() => null, error => error.message);
  const move = await chrome.tabGroups
      .move(7, {index: 0}).then(() => null, error => error.message);
  return {empty, byColor, missing, update, move, limit: chrome.tabGroups.TAB_GROUP_ID_NONE};
})()";
    let probe = evaluate(&mut client, &extension, script);
    assert_eq!(probe["empty"], json!([]));
    assert_eq!(probe["byColor"], json!([]));
    assert_eq!(probe["missing"], json!("No group with id: 7."));
    assert_eq!(probe["update"], json!("No group with id: 7."));
    assert_eq!(probe["move"], json!("No group with id: 7."));
    assert_eq!(probe["limit"], json!(-1));
}

fn denied_files() -> FileMap {
    let mut files = FileMap::new();
    insert(
        &mut files,
        "manifest.json",
        br#"{"manifest_version": 3, "name": "Denied Extension", "version": "1.0",
            "permissions": ["debugger", "webNavigation", "cookies", "tabGroups", "notifications"]}"#,
    );
    insert(
        &mut files,
        "page.html",
        b"<!doctype html><title>Denied page</title>",
    );
    files
}

// https://developer.chrome.com/docs/extensions/reference/api — an API the manifest does not declare is absent, and the browser will not install an extension whose grant does not cover its declaration.
#[test]
fn a_namespace_the_manifest_does_not_declare_is_absent() {
    let mut fixture = Fixture::new("tinybrowser-extension-denied");
    let error = try_install_with(&fixture, denied_files(), GrantedPermissions::none())
        .expect_err("an ungranted declaration is refused");
    match error {
        ExtensionInstallError::MissingPermissions(missing) => {
            assert!(
                missing.api.contains(&Permission::Debugger)
                    && missing.api.contains(&Permission::WebNavigation)
                    && missing.api.contains(&Permission::Cookies)
                    && missing.api.contains(&Permission::TabGroups),
                "the install names every ungranted API: {missing:?}"
            );
        }
        other => panic!("unexpected install result: {other:?}"),
    }

    let id = install(&fixture);
    fixture.spawn_daemon();
    let _ = fixture.wait_json();
    let mut client = fixture.connect();
    let page = format!("chrome-extension://{id}/page.html");
    let extension = load_page(&mut client, &page, Duration::from_secs(10));
    let types = evaluate(
        &mut client,
        &extension,
        "['debugger', 'webNavigation', 'cookies', 'tabGroups', 'notifications'].map(name => typeof chrome[name])",
    );
    assert_eq!(
        types,
        json!([
            "undefined",
            "undefined",
            "undefined",
            "undefined",
            "undefined"
        ]),
        "an undeclared namespace is not installed"
    );
}

// https://developer.chrome.com/docs/extensions/reference/api/notifications — an extension that declares the permission creates, names and clears notifications, and nothing outlives its clear.
#[test]
fn the_notifications_namespace_creates_and_clears_notifications() {
    let mut files = FileMap::new();
    insert(
        &mut files,
        "manifest.json",
        br#"{"manifest_version": 3, "name": "Notification Extension", "version": "1.0",
            "permissions": ["notifications"]}"#,
    );
    insert(
        &mut files,
        "page.html",
        b"<!doctype html><title>Notification page</title>",
    );
    let mut fixture = Fixture::new("tinybrowser-extension-notifications");
    let id = install_with(
        &fixture,
        files,
        GrantedPermissions::new([Permission::Notifications], []),
    );
    fixture.spawn_daemon();
    let _ = fixture.wait_json();
    let mut client = fixture.connect();
    let page = format!("chrome-extension://{id}/page.html");
    let extension = load_page(&mut client, &page, Duration::from_secs(10));
    let results = evaluate(
        &mut client,
        &extension,
        r"(async () => {
          const results = [];
          results.push(await chrome.notifications.getPermissionLevel());
          const generated = await chrome.notifications.create({
            type: 'basic', iconUrl: chrome.runtime.getURL('icon.png'),
            title: 'Browse', message: 'An agent needs you', contextMessage: 'sign in',
            requireInteraction: true, priority: 2,
          });
          results.push(typeof generated === 'string' && generated.length > 0);
          results.push(await chrome.notifications.clear(generated));
          results.push(await chrome.notifications.clear(generated));
          const named = await chrome.notifications.create('browse-1', {
            type: 'basic', iconUrl: chrome.runtime.getURL('icon.png'),
            title: 'Browse', message: 'Named',
          });
          results.push(named);
          results.push(await chrome.notifications.clear(named));
          const listener = () => {};
          chrome.notifications.onClicked.addListener(listener);
          results.push(chrome.notifications.onClicked.hasListener(listener));
          try {
            await chrome.notifications.create({
              type: 'basic', iconUrl: '', title: 'Browse', message: 'Missing icon',
            });
            results.push('no throw');
          } catch (error) {
            results.push(error.message.includes('iconUrl'));
          }
          return JSON.stringify(results);
        })()",
    );
    let results: Vec<serde_json::Value> =
        serde_json::from_str(results.as_str().expect("JSON text")).expect("notification results");
    assert_eq!(
        results,
        vec![
            json!("granted"),
            json!(true),
            json!(true),
            json!(false),
            json!("browse-1"),
            json!(true),
            json!(true),
            json!(true),
        ],
        "notifications answer as Chrome does"
    );
}

const OPENCODE_BROWSE: &str = "mfnicocicmmlkpjnaffgihfjhdgjkdjg";
const OPENCODE_BROWSE_VERSION: &str = "0.4.0";
const MCP_PROTOCOL: &str = "2026-07-28";

fn tcp_reachable(host: &str, port: u16) -> bool {
    use std::net::{TcpStream, ToSocketAddrs};
    let Ok(addresses) = (host, port).to_socket_addrs() else {
        return false;
    };
    addresses
        .into_iter()
        .any(|address| TcpStream::connect_timeout(&address, Duration::from_secs(2)).is_ok())
}

// https://www.npmjs.com/package/@opencode/browse — the relay only takes a port in its own range from a pairing link.
fn free_browse_port() -> u16 {
    (19990..=19997)
        .find(|port| std::net::TcpListener::bind(("127.0.0.1", *port)).is_ok())
        .expect("a free browse relay port")
}

// https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#event-exceptionThrown — subscribe before the navigation so a throw during the bundle's own evaluation is queued.
fn load_page_recording(client: &mut cdp::Client, url: &str, timeout: Duration) -> String {
    let created = client
        .call("Target.createTarget", &json!({"url": "about:blank"}), None)
        .expect("create");
    let target_id = created["targetId"].as_str().expect("id").to_owned();
    let session = attach(client, &target_id);
    client
        .call("Runtime.enable", &json!({}), Some(&session))
        .expect("enable Runtime events");
    client
        .call("Page.navigate", &json!({"url": url}), Some(&session))
        .expect("navigate");
    wait_for_load(client, &session, timeout);
    session
}

fn onboarding_failure(client: &mut cdp::Client, session: &str) -> String {
    let mut report = Vec::new();
    loop {
        match client.read_event(Duration::from_millis(1)) {
            Ok(cdp::ClientEvent::Event(event)) => match event["method"].as_str() {
                Some("Runtime.exceptionThrown") => {
                    report.push(format!("exception: {}", event["params"]));
                }
                Some("Runtime.consoleAPICalled") => {
                    report.push(format!("console: {}", event["params"]));
                }
                _ => {}
            },
            Ok(cdp::ClientEvent::Idle | cdp::ClientEvent::Closed) => break,
            Err(error) => {
                report.push(format!("cdp event read failed: {error}"));
                break;
            }
        }
    }
    let state = client.call(
        "Runtime.evaluate",
        &json!({
            "expression": "({ready: document.readyState, text: document.body === null ? null : document.body.innerText, html: document.documentElement === null ? 0 : document.documentElement.outerHTML.length})",
            "returnByValue": true,
        }),
        Some(session),
    );
    match state {
        Ok(value) => report.push(format!("document: {value}")),
        Err(error) => report.push(format!("document could not be read: {error}")),
    }
    report.join("\n")
}

fn browse_command(binary: &Path, home: &Path, port: u16) -> Command {
    let mut command = Command::new(binary);
    command
        .env("HOME", home)
        .env("XDG_DATA_HOME", home.join("data"))
        .env("XDG_CONFIG_HOME", home.join("config"))
        .env("XDG_STATE_HOME", home.join("state"))
        .env("XDG_CACHE_HOME", home.join("cache"))
        .env("XDG_RUNTIME_DIR", home.join("run"))
        .env("OPENCODE_BROWSER_HOME", home.join("browse"))
        .env("OPENCODE_BROWSER_PORT", port.to_string())
        .env("OPENCODE_BROWSER_AUTOSTART", "0")
        .env("OPENCODE_BROWSER_AUTO_UPDATE", "off")
        .env("OPENCODE_BROWSER_UPDATE_CHECK", "0")
        .env("OPENCODE_BROWSER_FILE_ROOTS", home.join("files"));
    command
}

fn browse_binary(home: &Path) -> PathBuf {
    let prefix = home.join("npm");
    let installed = Command::new("npm")
        .arg("install")
        .arg("--prefix")
        .arg(&prefix)
        .args(["--no-audit", "--no-fund", "--loglevel=error"])
        .arg(format!("@opencode/browse@{OPENCODE_BROWSE_VERSION}"))
        .env("HOME", home)
        .env("npm_config_cache", home.join("npm-cache"))
        .env("npm_config_update_notifier", "false")
        .stdin(Stdio::null())
        .output()
        .expect("npm is installed");
    assert!(
        installed.status.success(),
        "npm install @opencode/browse@{OPENCODE_BROWSE_VERSION} failed: {}",
        String::from_utf8_lossy(&installed.stderr)
    );
    let native = prefix.join("node_modules/@opencode/browse-linux-x64/bin/browse");
    if native.is_file() {
        return native;
    }
    let launcher = prefix.join("node_modules/.bin/browse");
    assert!(
        launcher.exists(),
        "the npm install has no browse executable"
    );
    launcher
}

struct BrowseLines {
    child: std::process::Child,
    lines: std::sync::mpsc::Receiver<String>,
    stdout_tail: Arc<Mutex<VecDeque<String>>>,
    stderr_tail: Arc<Mutex<VecDeque<String>>>,
    relay_log: PathBuf,
}

const BROWSE_TAIL_LINES: usize = 20;

fn remember_line(tail: &Mutex<VecDeque<String>>, line: String) {
    let mut tail = tail.lock().unwrap_or_else(PoisonError::into_inner);
    if tail.len() == BROWSE_TAIL_LINES {
        tail.pop_front();
    }
    tail.push_back(line);
}

fn tail_lines(tail: &Mutex<VecDeque<String>>) -> Vec<String> {
    tail.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .cloned()
        .collect()
}

fn tail_of_file(path: &Path, lines: usize) -> String {
    let Ok(text) = std::fs::read_to_string(path) else {
        return format!("<{} is missing>", path.display());
    };
    let all: Vec<&str> = text.lines().collect();
    all[all.len().saturating_sub(lines)..].join("\n")
}

fn daemon_log_tail(fixture: &Fixture, lines: usize) -> String {
    tail_of_file(&fixture.data().join("tinybrowser/logs/default.log"), lines)
}

fn browse_pairing_failure(client: &mut cdp::Client, session: &str, fixture: &Fixture) -> String {
    format!(
        "{}\ndaemon log (last {BROWSE_TAIL_LINES} lines):\n{}",
        onboarding_failure(client, session),
        daemon_log_tail(fixture, BROWSE_TAIL_LINES),
    )
}

impl BrowseLines {
    fn spawn(binary: &Path, args: &[&str], home: &Path, port: u16) -> Self {
        let mut command = browse_command(binary, home, port);
        command
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command.spawn().expect("browse starts");
        let stdout = child.stdout.take().expect("browse stdout");
        let stderr = child.stderr.take().expect("browse stderr");
        let (sender, lines) = std::sync::mpsc::channel();
        let stdout_tail = Arc::new(Mutex::new(VecDeque::new()));
        let reader_tail = Arc::clone(&stdout_tail);
        std::thread::spawn(move || {
            use std::io::BufRead as _;
            for line in std::io::BufReader::new(stdout)
                .lines()
                .map_while(Result::ok)
            {
                remember_line(&reader_tail, line.clone());
                if sender.send(line).is_err() {
                    break;
                }
            }
        });
        let stderr_tail = Arc::new(Mutex::new(VecDeque::new()));
        let writer_tail = Arc::clone(&stderr_tail);
        std::thread::spawn(move || {
            use std::io::BufRead as _;
            for line in std::io::BufReader::new(stderr)
                .lines()
                .map_while(Result::ok)
            {
                remember_line(&writer_tail, line);
            }
        });
        Self {
            child,
            lines,
            stdout_tail,
            stderr_tail,
            relay_log: home.join("browse/logs/relay.log"),
        }
    }

    fn wait_for(&mut self, prefix: &str, timeout: Duration) -> String {
        self.wait_for_with(prefix, timeout, String::new)
    }

    fn wait_for_with(
        &mut self,
        prefix: &str,
        timeout: Duration,
        context: impl FnOnce() -> String,
    ) -> String {
        let deadline = Instant::now() + timeout;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            match self.lines.recv_timeout(remaining) {
                Ok(line) => {
                    if let Some(rest) = line.trim().strip_prefix(prefix) {
                        return rest.trim().to_owned();
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => self.fail(
                    &format!(
                        "never printed a line starting {prefix:?} within {}s",
                        timeout.as_secs()
                    ),
                    &context(),
                ),
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => self.fail(
                    &format!("exited without printing a line starting {prefix:?}"),
                    &context(),
                ),
            }
        }
    }

    fn fail(&mut self, why: &str, context: &str) -> ! {
        let status = match self.child.try_wait() {
            Ok(Some(status)) => format!("{status}"),
            Ok(None) => "still running".to_owned(),
            Err(error) => format!("<could not read: {error}>"),
        };
        let stdout = tail_lines(&self.stdout_tail);
        let stderr = tail_lines(&self.stderr_tail);
        let mut message = format!(
            "browse {why}\n\
             pair exit status: {status}\n\
             pair stdout (last {} lines):\n{}\n\
             pair stderr (last {} lines):\n{}\n\
             relay log {} (last {BROWSE_TAIL_LINES} lines):\n{}",
            stdout.len(),
            stdout.join("\n"),
            stderr.len(),
            stderr.join("\n"),
            self.relay_log.display(),
            tail_of_file(&self.relay_log, BROWSE_TAIL_LINES),
        );
        if !context.is_empty() {
            message.push_str("\nonboarding page:\n");
            message.push_str(context);
        }
        panic!("{message}");
    }
}

impl Drop for BrowseLines {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct BrowseMcp {
    child: std::process::Child,
    stdin: std::process::ChildStdin,
    lines: std::sync::mpsc::Receiver<String>,
    next_id: u64,
}

impl BrowseMcp {
    fn start(binary: &Path, home: &Path, port: u16) -> Self {
        let mut command = browse_command(binary, home, port);
        command
            .arg("mcp")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut child = command.spawn().expect("browse mcp starts");
        let stdin = child.stdin.take().expect("mcp stdin");
        let stdout = child.stdout.take().expect("mcp stdout");
        let (sender, lines) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            use std::io::BufRead as _;
            for line in std::io::BufReader::new(stdout)
                .lines()
                .map_while(Result::ok)
            {
                if sender.send(line).is_err() {
                    break;
                }
            }
        });
        Self {
            child,
            stdin,
            lines,
            next_id: 1,
        }
    }

    fn meta() -> serde_json::Value {
        json!({
            "io.modelcontextprotocol/protocolVersion": MCP_PROTOCOL,
            "io.modelcontextprotocol/clientCapabilities": {},
            "io.modelcontextprotocol/clientInfo": {"name": "opencode", "version": "test"},
        })
    }

    fn request(&mut self, method: &str, params: &serde_json::Value) -> serde_json::Value {
        let id = self.next_id;
        self.next_id += 1;
        let reply = mcp_send(&mut self.stdin, &self.lines, id, method, params);
        assert!(reply.get("error").is_none(), "{method} failed: {reply}");
        reply["result"].clone()
    }

    fn call(&mut self, tool: &str, arguments: &serde_json::Value) -> serde_json::Value {
        let mut params = json!({"name": tool, "arguments": arguments});
        params["_meta"] = Self::meta();
        let result = self.request("tools/call", &params);
        assert_ne!(result["isError"], json!(true), "{tool} failed: {result}");
        result
    }

    fn text(&mut self, tool: &str, arguments: &serde_json::Value) -> String {
        let result = self.call(tool, arguments);
        result["content"][0]["text"]
            .as_str()
            .unwrap_or_else(|| panic!("{tool} returned no text: {result}"))
            .to_owned()
    }

    fn json(&mut self, tool: &str, arguments: &serde_json::Value) -> serde_json::Value {
        let text = self.text(tool, arguments);
        serde_json::from_str(&text)
            .unwrap_or_else(|error| panic!("{tool} did not return JSON ({error}): {text}"))
    }
}

impl Drop for BrowseMcp {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn snapshot_ref(snapshot: &str, needle: &str) -> String {
    let line = snapshot
        .lines()
        .find(|line| line.contains(needle))
        .unwrap_or_else(|| panic!("no {needle:?} in the snapshot:\n{snapshot}"));
    let start = line
        .find("[ref=")
        .unwrap_or_else(|| panic!("no ref on the {needle:?} line: {line}"));
    let rest = &line[start + 5..];
    rest[..rest.find(']').expect("a ref ends with ]")].to_owned()
}

fn browse_mcp_surface(mcp: &mut BrowseMcp) {
    let discover = mcp.request("server/discover", &json!({"_meta": BrowseMcp::meta()}));
    assert_eq!(discover["resultType"], json!("complete"), "{discover}");
    let tools = mcp.request("tools/list", &json!({"_meta": BrowseMcp::meta()}));
    let names: Vec<&str> = tools["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .filter_map(|tool| tool["name"].as_str())
        .collect();
    for tool in [
        "navigate",
        "snapshot",
        "click",
        "type",
        "screenshot",
        "network",
        "eval",
    ] {
        assert!(
            names.contains(&tool),
            "the MCP surface is missing {tool}: {names:?}"
        );
    }
    let status = poll_until("the paired browse extension", || {
        let status = mcp.json("status", &json!({}));
        (status["connected"] == json!(true)).then_some(status)
    });
    assert_eq!(status["pairingState"], json!("connected"), "{status}");
}

fn browse_drives_page(
    mcp: &mut BrowseMcp,
    page_url: &str,
    server: &TestServer,
) -> serde_json::Value {
    let opened = mcp.json("navigate", &json!({"url": page_url}));
    let tab = opened["tab"].clone();
    assert!(tab.is_i64(), "navigate returned no tab id: {opened}");
    assert_eq!(opened["url"], json!(page_url), "{opened}");

    let network = mcp.json(
        "network",
        &json!({"tab": tab, "action": "start", "urlFilter": "/api/"}),
    );
    assert_eq!(network["active"], json!(true), "{network}");
    let reloaded = mcp.json("navigate", &json!({"tab": tab, "url": page_url}));
    assert_eq!(reloaded["tab"], tab, "{reloaded}");
    let captured = mcp.json("network", &json!({"tab": tab, "action": "stop"}));
    let exchanges = captured["exchanges"].as_array().expect("exchanges");
    let api = exchanges
        .iter()
        .find(|exchange| {
            exchange["request"]["url"]
                .as_str()
                .is_some_and(|url| url.ends_with("/api/data"))
        })
        .unwrap_or_else(|| panic!("the network capture missed /api/data: {captured}"));
    assert_eq!(api["response"]["status"], json!(200), "{captured}");

    let snapshot = mcp.text("snapshot", &json!({"tab": tab}));
    assert!(snapshot.contains("Browse MCP target"), "{snapshot}");
    let name = snapshot_ref(&snapshot, "\"Your name\"");
    let save = snapshot_ref(&snapshot, "\"Save answer\"");
    mcp.json("type", &json!({"tab": tab, "ref": name, "text": "Ada"}));
    mcp.json("click", &json!({"tab": tab, "ref": save}));

    let state = poll_until("the clicked button", || {
        let state = mcp.json(
            "eval",
            &json!({
                "tab": tab,
                "expression": "({out: document.getElementById('out').textContent, name: document.getElementById('name').value, api: document.getElementById('api').textContent})",
                "world": "main",
            }),
        );
        (state["out"] == json!("saved Ada")).then_some(state)
    });
    assert_eq!(state["name"], json!("Ada"), "{state}");
    assert_eq!(state["api"], json!("from the api"), "{state}");
    assert!(
        server.history("/api/data").len() >= 2,
        "the page fetched /api/data on every load"
    );
    tab
}

fn browse_screenshot(mcp: &mut BrowseMcp, tab: &serde_json::Value) -> Vec<u8> {
    use base64::Engine as _;
    let shot = mcp.call("screenshot", &json!({"tab": tab, "format": "png"}));
    let image = shot["content"]
        .as_array()
        .and_then(|content| {
            content
                .iter()
                .find(|item| item["type"] == json!("image"))
                .cloned()
        })
        .unwrap_or_else(|| panic!("screenshot returned no image: {shot}"));
    assert_eq!(image["mimeType"], json!("image/png"), "{shot}");
    let data = image["data"].as_str().expect("image data");
    base64::engine::general_purpose::STANDARD
        .decode(data)
        .expect("base64 image")
}

// https://developer.chrome.com/docs/extensions/reference/api/debugger — the OpenCode Browse extension pairs with the pinned npm relay and its MCP server drives the browser through chrome.debugger, so the native browser has to answer the CDP the relay sends and serve a real page.
#[test]
fn opencode_browse_pairs_and_drives_a_page_through_mcp() {
    if !web_store_reachable() {
        eprintln!("skipping the live OpenCode Browse flow: clients2.google.com:443 is unreachable");
        return;
    }
    if !tcp_reachable("registry.npmjs.org", 443) {
        eprintln!("skipping the live OpenCode Browse flow: registry.npmjs.org:443 is unreachable");
        return;
    }

    let mut fixture = Fixture::new("tinybrowser-extension-browse");
    let home = fixture.data().join("browse-home");
    std::fs::create_dir_all(home.join("files")).expect("browse home");
    let binary = browse_binary(&home);
    let port = free_browse_port();

    let mut serve = browse_command(&binary, &home, port);
    serve
        .arg("serve")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    fixture.append_child(serve.spawn().expect("browse serve starts"));
    test_support::wait_until(
        "the browse relay to listen",
        Duration::from_secs(60),
        || {
            std::net::TcpStream::connect(("127.0.0.1", port))
                .is_ok()
                .then_some(())
        },
    );

    let mut pair = BrowseLines::spawn(&binary, &["pair", "--wait-seconds", "180"], &home, port);
    let code = pair.wait_for("Pairing code: ", Duration::from_secs(90));

    let id = cli_stdout(&run_cli(
        &fixture,
        &[
            "extension",
            "install",
            "--web-store",
            OPENCODE_BROWSE,
            "--grant-declared",
        ],
    ));
    assert_eq!(id, OPENCODE_BROWSE);

    fixture.spawn_daemon();
    fixture.wait_json();
    let mut client = fixture.connect();
    let onboarding = format!("chrome-extension://{id}/onboarding.html#code={code}&port={port}");
    let onboarding_session = load_page_recording(&mut client, &onboarding, Duration::from_secs(15));
    let _ = pair.wait_for_with("✓ Paired", Duration::from_secs(180), || {
        browse_pairing_failure(&mut client, &onboarding_session, &fixture)
    });

    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("test server");
    let page_url = format!(
        "http://127.0.0.1:{}/",
        listener.local_addr().expect("test server address").port()
    );
    let page = br#"<!doctype html><title>Browse MCP target</title>
<h1>Browse MCP target</h1>
<label>Your name <input id="name" aria-label="Your name"></label>
<button id="save" type="button">Save answer</button>
<p id="api">loading</p>
<p id="out"></p>
<script>
  document.getElementById('save').addEventListener('click', () => {
    document.getElementById('out').textContent = 'saved ' + document.getElementById('name').value;
  });
  fetch('/api/data').then((response) => response.json()).then((data) => {
    document.getElementById('api').textContent = data.value;
  });
</script>"#;
    let server = TestServer::serve_on(
        listener,
        vec![
            ("/", ok("text/html", page)),
            (
                "/api/data",
                ok("application/json", br#"{"value":"from the api"}"#),
            ),
        ],
    );

    let mut mcp = BrowseMcp::start(&binary, &home, port);
    browse_mcp_surface(&mut mcp);
    let tab = browse_drives_page(&mut mcp, &page_url, &server);
    assert!(
        browse_screenshot(&mut mcp, &tab).starts_with(&[0x89, b'P', b'N', b'G']),
        "not a PNG"
    );

    let closed = mcp.json("tabs", &json!({"action": "close", "tab": tab}));
    assert!(
        closed["closed"]
            .as_array()
            .is_some_and(|closed| !closed.is_empty()),
        "{closed}"
    );
    drop(mcp);
    drop(pair);
    drop(server);
    let _ = std::fs::remove_dir_all(home);
}
