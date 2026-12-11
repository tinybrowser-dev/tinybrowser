use std::sync::Arc;
use std::time::Duration;

use browser::{
    Browser, BrowserConfig, BrowserOptions, ExtensionInstallSource, FontConfig, GrantedPermissions,
    InstallLifetime, NativeOptions, ProcessCarrier, ProcessCarrierOptions, Profile,
    ProfilePersistence, RendererSandbox, TransportConfig,
};
use extensions::{ExtensionId, FileMap, PackagePath, UnpackedRootPath};
use logging::Level;
use serde_json::json;

use crate::fixture::{Fixture, TestServer, evaluate, load_page, ok};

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
        })
        .expect("browser");
        let source = ExtensionInstallSource::UnpackedFiles {
            root_path_for_id: UnpackedRootPath::new(ROOT.into()).expect("root"),
            files: fixture_files(),
        };
        let id = browser
            .handle()
            .install_extension(
                source,
                GrantedPermissions::none(),
                InstallLifetime::Persistent,
            )
            .await
            .expect("install");
        browser.close().await.expect("close");
        id
    });
    drop(runtime);
    id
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
