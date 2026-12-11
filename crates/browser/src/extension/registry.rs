use std::collections::BTreeSet;
use std::fmt;
use std::io;
use std::sync::Arc;

use ::extensions::{
    ExtensionId, ExtensionPackage, ExtensionSource, ExtensionVersion, InstallError, Manifest,
    MatchPattern, Permission, SourceError, web_store_download_url,
};
use url::Url;

use super::grant::GrantedPermissions;
use super::protocol::{
    ExtensionUrl, content_type_for_path, parse_extension_url, resource_headers,
    resource_is_web_accessible,
};
use super::source::ExtensionInstallSource;
use super::store::{ExtensionState, InstallLifetime, StoredExtension};
use crate::profile::store::ProfileStorage;

// https://source.chromium.org/chromium/chromium/src/+/main:components/update_client/protocol_serializer.cc — `prodversion` is the Chrome version the package must support; the update service answers 204 with no package for a version it does not recognize as Chrome
const WEB_STORE_PRODUCT_VERSION: &str = net::CHROME_FULL_VERSION;

// https://source.chromium.org/chromium/chromium/src/+/main:components/crx_file/crx_verifier.cc — the service hands back one package; a larger body is not a package this browser holds in memory
const MAX_EXTENSION_BODY_BYTES: usize = 64 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum ExtensionInstallError {
    #[error("web store url: {0}")]
    WebStoreUrl(#[from] SourceError),
    #[error("extension download failed: {0}")]
    Download(#[source] net::NetError),
    #[error("extension download body failed: {0}")]
    DownloadBody(#[source] net::NetError),
    #[error("web store answered with status {0}")]
    DownloadStatus(u16),
    #[error("extension download exceeds {0} bytes")]
    DownloadTooLarge(usize),
    #[error("extension package: {0}")]
    Package(#[from] InstallError),
    #[error("the manifest requires the {0} permission, which the caller did not grant")]
    ApiPermissionNotGranted(Permission),
    #[error("the manifest requires the {0} host permission, which the caller did not grant")]
    HostPermissionNotGranted(Box<MatchPattern>),
    #[error("extension profile write failed: {0}")]
    Persist(#[source] io::Error),
}

#[derive(Debug, thiserror::Error)]
pub enum ExtensionUninstallError {
    #[error("no extension {0} is installed")]
    Unknown(ExtensionId),
    #[error("extension profile write failed: {0}")]
    Persist(#[source] io::Error),
}

#[derive(Debug, thiserror::Error)]
pub enum ExtensionActionError {
    #[error("no extension {0} is installed")]
    Unknown(ExtensionId),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstalledExtension {
    pub id: ExtensionId,
    pub name: String,
    pub version: ExtensionVersion,
    pub lifetime: InstallLifetime,
    pub granted: GrantedPermissions,
}

// https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/extension_protocols.cc — AllowExtensionResourceLoad separates a browser-process request from one a page makes
#[derive(Clone, Debug)]
pub(crate) enum ExtensionRequester {
    Embedder,
    Origin(url::Origin),
}

impl ExtensionRequester {
    pub(crate) fn from_initiator(initiator: Option<&url::Origin>) -> Self {
        match initiator {
            Some(origin) => Self::Origin(origin.clone()),
            None => Self::Embedder,
        }
    }

    fn origin(&self) -> Option<&url::Origin> {
        match self {
            Self::Embedder => None,
            Self::Origin(origin) => Some(origin),
        }
    }
}

#[derive(Debug)]
pub(crate) struct ServedExtension {
    pub(crate) content_type: String,
    pub(crate) body: Vec<u8>,
    pub(crate) headers: Vec<(String, String)>,
    // https://fetch.spec.whatwg.org/#concept-request-response-tainting
    pub(crate) crossed_origin: bool,
}

#[derive(Debug)]
pub(crate) enum ExtensionServeError {
    InvalidUrl { url: String },
    UnknownExtension { id: ExtensionId },
    MissingResource { id: ExtensionId, path: String },
    BlockedByClient { id: ExtensionId, path: String },
}

impl ExtensionServeError {
    pub(crate) fn net_error(&self) -> &'static str {
        match self {
            Self::InvalidUrl { .. }
            | Self::UnknownExtension { .. }
            | Self::MissingResource { .. } => "net::ERR_FILE_NOT_FOUND",
            Self::BlockedByClient { .. } => "net::ERR_BLOCKED_BY_CLIENT",
        }
    }
}

impl fmt::Display for ExtensionServeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidUrl { url } => write!(formatter, "{url} is not an extension resource url"),
            Self::UnknownExtension { id } => write!(formatter, "no extension {id} is installed"),
            Self::MissingResource { id, path } => {
                write!(formatter, "extension {id} has no resource {path}")
            }
            Self::BlockedByClient { id, path } => {
                write!(
                    formatter,
                    "extension {id} does not expose {path} to this origin"
                )
            }
        }
    }
}

impl std::error::Error for ExtensionServeError {}

pub(crate) struct ExtensionRegistry {
    state: ExtensionState,
    profile: Arc<dyn ProfileStorage>,
    web_store: net::Agent,
}

impl ExtensionRegistry {
    pub(crate) fn open(
        profile: Arc<dyn ProfileStorage>,
        web_store: net::Agent,
    ) -> io::Result<Self> {
        let registry = Self {
            state: ExtensionState::default(),
            profile,
            web_store,
        };
        registry.profile.load_extensions(&registry.state)?;
        Ok(registry)
    }

    pub(crate) async fn install(
        &self,
        source: ExtensionInstallSource,
        granted: GrantedPermissions,
        lifetime: InstallLifetime,
    ) -> Result<(ExtensionId, Option<String>), ExtensionInstallError> {
        let resolved = self.resolve(source).await?;
        let package = ExtensionPackage::parse(resolved)?;
        self.insert(package, granted, lifetime)
    }

    // https://w3c.github.io/webdriver-bidi/#command-webExtension-install — the command has no grant field, so the install grants the manifest's own declaration
    pub(crate) async fn install_declared(
        &self,
        source: ExtensionInstallSource,
        lifetime: InstallLifetime,
    ) -> Result<ExtensionId, ExtensionInstallError> {
        let resolved = self.resolve(source).await?;
        let package = ExtensionPackage::parse(resolved)?;
        let granted = GrantedPermissions::declared(package.manifest());
        self.insert(package, granted, lifetime)
    }

    fn insert(
        &self,
        package: ExtensionPackage,
        granted: GrantedPermissions,
        lifetime: InstallLifetime,
    ) -> Result<ExtensionId, ExtensionInstallError> {
        check_grant(package.manifest(), &granted)?;
        let id = package.id();
        let previous_version = self
            .state
            .get(id)
            .map(|stored| stored.package.manifest().version.to_string());
        self.state.insert(StoredExtension {
            package: Arc::new(package),
            granted,
            lifetime,
        });
        if let Err(error) = self.persist() {
            self.state.remove(id);
            self.state.mark_clean();
            return Err(error);
        }
        Ok((id, previous_version))
    }

    // https://developer.chrome.com/docs/extensions/reference/api/action — triggerAction opens the manifest popup when it names one
    pub(crate) fn action_popup(
        &self,
        id: ExtensionId,
    ) -> Result<Option<String>, ExtensionActionError> {
        let stored = self
            .state
            .get(id)
            .ok_or(ExtensionActionError::Unknown(id))?;
        Ok(stored
            .package
            .manifest()
            .action
            .as_ref()
            .and_then(|action| action.default_popup.clone()))
    }

    pub(crate) fn contains(&self, id: ExtensionId) -> bool {
        self.state.get(id).is_some()
    }

    pub(crate) fn uninstall(&self, id: ExtensionId) -> Result<(), ExtensionUninstallError> {
        let Some(removed) = self.state.remove(id) else {
            return Err(ExtensionUninstallError::Unknown(id));
        };
        if let Err(error) = self.profile.save_extensions(&self.state) {
            self.state.insert_loaded(removed);
            self.state.mark_clean();
            return Err(ExtensionUninstallError::Persist(error));
        }
        Ok(())
    }

    pub(crate) fn installed(&self) -> Vec<InstalledExtension> {
        self.state
            .installed()
            .into_iter()
            .map(|stored| InstalledExtension {
                id: stored.package.id(),
                name: stored.package.display_name(),
                version: stored.package.manifest().version.clone(),
                lifetime: stored.lifetime,
                granted: stored.granted,
            })
            .collect()
    }

    pub(crate) fn stored(&self, id: ExtensionId) -> Option<StoredExtension> {
        self.state.get(id)
    }

    #[must_use]
    pub(crate) fn package(&self, id: ExtensionId) -> Option<Arc<ExtensionPackage>> {
        self.state.get(id).map(|stored| stored.package)
    }

    pub(crate) fn grant(
        &self,
        id: ExtensionId,
        api: BTreeSet<Permission>,
        origins: Vec<MatchPattern>,
    ) -> Result<(), ExtensionInstallError> {
        let Some(stored) = self.state.get(id) else {
            return Ok(());
        };
        let granted = GrantedPermissions::new(
            stored.granted.api().chain(api),
            stored.granted.hosts().iter().cloned().chain(origins),
        );
        let Some(previous) = self.state.set_granted(id, granted) else {
            return Ok(());
        };
        if let Err(error) = self.persist() {
            self.state.set_granted(id, previous);
            self.state.mark_clean();
            return Err(error);
        }
        Ok(())
    }

    pub(crate) fn revoke(
        &self,
        id: ExtensionId,
        api: &BTreeSet<Permission>,
        origins: &[MatchPattern],
    ) -> Result<(), ExtensionInstallError> {
        let Some(stored) = self.state.get(id) else {
            return Ok(());
        };
        let granted = GrantedPermissions::new(
            stored
                .granted
                .api()
                .filter(|permission| !api.contains(permission)),
            stored
                .granted
                .hosts()
                .iter()
                .filter(|origin| !origins.contains(origin))
                .cloned(),
        );
        let Some(previous) = self.state.set_granted(id, granted) else {
            return Ok(());
        };
        if let Err(error) = self.persist() {
            self.state.set_granted(id, previous);
            self.state.mark_clean();
            return Err(error);
        }
        Ok(())
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/extension_protocols.cc — the browser answers a chrome-extension request from the package, never from the network
    pub(crate) fn serve(
        &self,
        url: &Url,
        requester: &ExtensionRequester,
    ) -> Result<ServedExtension, ExtensionServeError> {
        let ExtensionUrl { id, path } =
            parse_extension_url(url).ok_or_else(|| ExtensionServeError::InvalidUrl {
                url: url.to_string(),
            })?;
        let stored = self
            .state
            .get(id)
            .ok_or(ExtensionServeError::UnknownExtension { id })?;
        let path = resource_path(&path);
        let same_extension = requester
            .origin()
            .is_some_and(|origin| origin == &extension_origin(id));
        let web_accessible = requester.origin().is_some_and(|origin| {
            resource_is_web_accessible(stored.package.manifest(), id, path, origin)
        });
        if requester.origin().is_some() && !same_extension && !web_accessible {
            return Err(ExtensionServeError::BlockedByClient {
                id,
                path: path.to_owned(),
            });
        }
        let body =
            stored
                .package
                .resource(path)
                .ok_or_else(|| ExtensionServeError::MissingResource {
                    id,
                    path: path.to_owned(),
                })?;
        let crossed_origin = web_accessible && !same_extension;
        Ok(ServedExtension {
            content_type: content_type_for_path(path).to_owned(),
            body: body.to_vec(),
            headers: resource_headers(&stored.package, path, crossed_origin),
            crossed_origin,
        })
    }

    async fn resolve(
        &self,
        source: ExtensionInstallSource,
    ) -> Result<ExtensionSource, ExtensionInstallError> {
        Ok(match source {
            ExtensionInstallSource::UnpackedFiles {
                root_path_for_id,
                files,
            } => ExtensionSource::UnpackedFiles {
                root_path_for_id,
                files,
            },
            ExtensionInstallSource::Archive { bytes } => ExtensionSource::Archive { bytes },
            ExtensionInstallSource::WebStore { id } => {
                let url = web_store_download_url(&id, WEB_STORE_PRODUCT_VERSION)?;
                let crx3 = self.download(url).await?;
                ExtensionSource::WebStore { id, crx3 }
            }
        })
    }

    // https://developer.chrome.com/docs/webstore/using_webstore_api — response=redirect sends a redirect to the crx3, which the fetch core follows
    async fn download(&self, url: Url) -> Result<Vec<u8>, ExtensionInstallError> {
        let request = net::Request::new(net::Method::GET, url);
        let response = self
            .web_store
            .send(request)
            .await
            .map_err(ExtensionInstallError::Download)?;
        let status = response.status();
        if !(200..300).contains(&status) {
            return Err(ExtensionInstallError::DownloadStatus(status));
        }
        let mut body = response.into_body().await;
        let mut bytes = Vec::new();
        loop {
            let Some(chunk) = body
                .read_chunk()
                .await
                .map_err(ExtensionInstallError::DownloadBody)?
            else {
                break;
            };
            if bytes.len().saturating_add(chunk.len()) > MAX_EXTENSION_BODY_BYTES {
                return Err(ExtensionInstallError::DownloadTooLarge(
                    MAX_EXTENSION_BODY_BYTES,
                ));
            }
            bytes.extend_from_slice(&chunk);
        }
        Ok(bytes)
    }

    fn persist(&self) -> Result<(), ExtensionInstallError> {
        self.profile
            .save_extensions(&self.state)
            .map_err(ExtensionInstallError::Persist)
    }
}

fn check_grant(
    manifest: &Manifest,
    granted: &GrantedPermissions,
) -> Result<(), ExtensionInstallError> {
    for permission in &manifest.permissions.api {
        if !granted.allows_api(*permission) {
            return Err(ExtensionInstallError::ApiPermissionNotGranted(*permission));
        }
    }
    for pattern in manifest
        .permissions
        .hosts
        .iter()
        .chain(manifest.host_permissions.hosts.iter())
    {
        if !granted.allows_host(pattern) {
            return Err(ExtensionInstallError::HostPermissionNotGranted(Box::new(
                pattern.clone(),
            )));
        }
    }
    Ok(())
}

// https://source.chromium.org/chromium/chromium/src/+/main:url/origin.cc — a tuple origin serializes a non-special scheme as scheme://host
#[must_use]
pub(crate) fn extension_origin(id: ExtensionId) -> url::Origin {
    web_origin::from_url(&extension_origin_url(id))
}

#[must_use]
fn extension_origin_url(id: ExtensionId) -> Url {
    Url::parse(&format!("{}/", id.host())).expect("an extension host is a valid URL")
}

// https://source.chromium.org/chromium/chromium/src/+/main:url/gurl.cc — the package lookup is a path relative to the extension root
fn resource_path(path: &str) -> &str {
    path.trim_start_matches('/')
}

#[cfg(test)]
mod tests {
    use std::future::Future;
    use std::pin::Pin;
    use std::sync::{Arc, Mutex, PoisonError};

    use ::extensions::{ExtensionId, MatchPattern, Permission};
    use bytes::Bytes;
    use url::Url;

    use super::{
        ExtensionInstallError, ExtensionRegistry, ExtensionRequester, ExtensionServeError,
        ExtensionUninstallError, extension_origin,
    };
    use crate::extension::grant::GrantedPermissions;
    use crate::extension::source::ExtensionInstallSource;
    use crate::extension::store::InstallLifetime;
    use crate::extension::test_support::{install_source, test_id};
    use crate::profile::store::MemoryProfileStorage;

    struct Unreachable;

    type ScriptedResponse = (u16, Vec<(&'static str, &'static str)>);

    impl net::Transport for Unreachable {
        fn exchange(
            &self,
            _request: net::WireRequest,
            _budget: net::HopBudget,
        ) -> Pin<Box<dyn Future<Output = Result<net::WireResponse, net::NetError>> + Send + '_>>
        {
            Box::pin(async { Err(net::NetError::RejectedRequest) })
        }

        fn websocket(
            &self,
            _request: net::WireWebSocketRequest,
            _budget: net::HopBudget,
        ) -> Pin<Box<dyn Future<Output = Result<net::WireWebSocket, net::NetError>> + Send + '_>>
        {
            Box::pin(async { Err(net::NetError::RejectedRequest) })
        }
    }

    struct Scripted {
        seen: Arc<Mutex<Vec<Url>>>,
        responses: Mutex<Vec<ScriptedResponse>>,
    }

    impl net::Transport for Scripted {
        fn exchange(
            &self,
            request: net::WireRequest,
            _budget: net::HopBudget,
        ) -> Pin<Box<dyn Future<Output = Result<net::WireResponse, net::NetError>> + Send + '_>>
        {
            self.seen
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(request.url);
            let (status, headers) = self
                .responses
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(0);
            let mut map = net::HeaderMap::new();
            for (name, value) in headers {
                map.append(name, value).expect("a static header value");
            }
            Box::pin(async move {
                Ok(net::WireResponse {
                    status,
                    headers: map,
                    body: net::buffered_body(Bytes::new()),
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
            Box::pin(async { Err(net::NetError::RejectedRequest) })
        }
    }

    fn registry_with(transport: Arc<dyn net::Transport>) -> ExtensionRegistry {
        ExtensionRegistry::open(
            Arc::new(MemoryProfileStorage),
            net::Agent::with_transport(net::AgentOptions::default(), transport),
        )
        .expect("registry")
    }

    fn registry() -> ExtensionRegistry {
        registry_with(Arc::new(Unreachable))
    }

    fn everything_granted() -> GrantedPermissions {
        GrantedPermissions::new(
            [Permission::Storage, Permission::Scripting],
            [MatchPattern::parse("https://a.test/*").expect("pattern")],
        )
    }

    fn web_origin() -> url::Origin {
        Url::parse("https://a.test/page").expect("url").origin()
    }

    fn extension_url(id: ExtensionId, path: &str) -> Url {
        Url::parse(&format!("{}{path}", id.host())).expect("url")
    }

    #[tokio::test]
    async fn install_records_an_extension_and_lists_it() {
        let registry = registry();
        let id = registry
            .install(
                install_source(),
                everything_granted(),
                InstallLifetime::Persistent,
            )
            .await
            .expect("install")
            .0;
        assert_eq!(id, test_id());
        let installed = registry.installed();
        assert_eq!(installed.len(), 1);
        assert_eq!(installed[0].id, id);
        assert_eq!(installed[0].name, "Example");
        assert_eq!(installed[0].version.as_str(), "1.2.3");
        assert_eq!(installed[0].lifetime, InstallLifetime::Persistent);
        assert_eq!(
            installed[0].granted.api().collect::<Vec<_>>(),
            vec![Permission::Scripting, Permission::Storage]
        );
    }

    #[tokio::test]
    async fn an_unrequested_api_permission_fails_the_install_by_name() {
        let registry = registry();
        let error = registry
            .install(
                install_source(),
                GrantedPermissions::new([Permission::Storage], []),
                InstallLifetime::Persistent,
            )
            .await
            .expect_err("scripting is in the manifest but not the grant");
        assert!(
            matches!(
                error,
                ExtensionInstallError::ApiPermissionNotGranted(Permission::Scripting)
            ),
            "{error}"
        );
        assert!(
            registry.installed().is_empty(),
            "a rejected install stores nothing"
        );
    }

    #[tokio::test]
    async fn an_unrequested_host_permission_fails_the_install_by_name() {
        let registry = registry();
        let error = registry
            .install(
                install_source(),
                GrantedPermissions::new([Permission::Storage, Permission::Scripting], []),
                InstallLifetime::Persistent,
            )
            .await
            .expect_err("the manifest host permission was not granted");
        assert!(
            matches!(&error, ExtensionInstallError::HostPermissionNotGranted(pattern)
                if pattern.as_str() == "https://a.test/*"),
            "{error}"
        );
        assert_eq!(registry.installed(), Vec::new());
    }

    #[tokio::test]
    async fn uninstall_forgets_the_extension_and_reports_an_unknown_id() {
        let registry = registry();
        let id = registry
            .install(
                install_source(),
                everything_granted(),
                InstallLifetime::Session,
            )
            .await
            .expect("install")
            .0;
        registry.uninstall(id).expect("uninstall");
        assert_eq!(registry.installed(), Vec::new());
        assert!(matches!(
            registry.uninstall(id),
            Err(ExtensionUninstallError::Unknown(unknown)) if unknown == id
        ));
    }

    #[tokio::test]
    async fn a_package_serves_its_own_resources_with_the_mv3_policy() {
        let registry = registry();
        let id = registry
            .install(
                install_source(),
                everything_granted(),
                InstallLifetime::Session,
            )
            .await
            .expect("install")
            .0;
        let served = registry
            .serve(
                &extension_url(id, "/page.html"),
                &ExtensionRequester::Origin(extension_origin(id)),
            )
            .expect("served");
        assert_eq!(served.content_type, "text/html");
        assert!(String::from_utf8_lossy(&served.body).contains("<title>Example</title>"));
        assert!(served.headers.iter().any(|(name, value)| {
            name == "content-security-policy" && value == "script-src 'self';"
        }));
        assert!(
            !served
                .headers
                .iter()
                .any(|(name, _)| name == "access-control-allow-origin"),
            "a same-extension request needs no CORS grant"
        );
        assert!(!served.crossed_origin);
    }

    #[tokio::test]
    async fn an_embedder_navigation_reaches_any_page_and_a_web_page_only_a_listed_one() {
        let registry = registry();
        let id = registry
            .install(
                install_source(),
                everything_granted(),
                InstallLifetime::Session,
            )
            .await
            .expect("install")
            .0;
        let page = extension_url(id, "/page.html");
        registry
            .serve(&page, &ExtensionRequester::Embedder)
            .expect("an embedder navigation opens any page");

        assert!(matches!(
            registry.serve(&page, &ExtensionRequester::Origin(web_origin())),
            Err(ExtensionServeError::BlockedByClient { .. })
        ));

        let shared = extension_url(id, "/shared.js");
        let served = registry
            .serve(&shared, &ExtensionRequester::Origin(web_origin()))
            .expect("a listed resource is reachable");
        assert!(served.crossed_origin);
        assert!(
            served
                .headers
                .iter()
                .any(|(name, value)| { name == "access-control-allow-origin" && value == "*" })
        );
    }

    #[tokio::test]
    async fn an_unknown_extension_and_a_missing_resource_are_network_errors() {
        let registry = registry();
        let missing = extension_url(test_id(), "/page.html");
        assert!(matches!(
            registry.serve(&missing, &ExtensionRequester::Embedder),
            Err(ExtensionServeError::UnknownExtension { .. })
        ));

        let id = registry
            .install(
                install_source(),
                everything_granted(),
                InstallLifetime::Session,
            )
            .await
            .expect("install")
            .0;
        let absent = extension_url(id, "/absent.html");
        let error = registry
            .serve(&absent, &ExtensionRequester::Embedder)
            .expect_err("no such file");
        assert!(matches!(
            &error,
            ExtensionServeError::MissingResource { .. }
        ));
        assert_eq!(error.net_error(), "net::ERR_FILE_NOT_FOUND");
        assert_eq!(
            ExtensionServeError::BlockedByClient {
                id,
                path: "page.html".to_owned()
            }
            .net_error(),
            "net::ERR_BLOCKED_BY_CLIENT"
        );
        assert_eq!(
            ExtensionServeError::UnknownExtension { id }.net_error(),
            "net::ERR_FILE_NOT_FOUND"
        );
    }

    #[tokio::test]
    async fn a_reinstall_replaces_the_previous_package() {
        let registry = registry();
        let first = registry
            .install(
                install_source(),
                everything_granted(),
                InstallLifetime::Persistent,
            )
            .await
            .expect("install")
            .0;
        let second = registry
            .install(
                install_source(),
                everything_granted(),
                InstallLifetime::Persistent,
            )
            .await
            .expect("reinstall")
            .0;
        assert_eq!(first, second);
        assert_eq!(registry.installed().len(), 1);
    }

    #[tokio::test]
    async fn a_web_store_install_uses_the_transport_and_follows_the_redirect() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let transport = Arc::new(Scripted {
            seen: Arc::clone(&seen),
            responses: Mutex::new(vec![
                (
                    302,
                    vec![("location", "https://redirected.example/extension.crx")],
                ),
                (500, Vec::new()),
            ]),
        });
        let registry = registry_with(transport);
        let error = registry
            .install(
                ExtensionInstallSource::WebStore { id: test_id() },
                everything_granted(),
                InstallLifetime::Persistent,
            )
            .await
            .expect_err("the update service answered 500");
        assert!(
            matches!(error, ExtensionInstallError::DownloadStatus(500)),
            "{error}"
        );
        let seen = seen.lock().unwrap_or_else(PoisonError::into_inner);
        assert_eq!(seen.len(), 2, "the redirect is one more hop");
        assert!(
            seen[0]
                .as_str()
                .starts_with("https://clients2.google.com/service/update2/crx?")
        );
        assert!(seen[0].as_str().contains(&test_id().to_string()));
        assert!(
            seen[0]
                .query_pairs()
                .any(|(key, value)| key == "prodversion" && value == net::CHROME_FULL_VERSION),
            "the update service only serves packages for a Chrome product version: {}",
            seen[0]
        );
        assert_eq!(seen[1].as_str(), "https://redirected.example/extension.crx");
        assert_eq!(registry.installed(), Vec::new());
    }

    #[test]
    fn an_extension_id_is_one_tuple_origin() {
        let id = test_id();
        let url = extension_url(id, "/page.html");
        assert!(matches!(url.origin(), url::Origin::Opaque(_)));
        assert_eq!(extension_origin(id), web_origin::from_url(&url));
        assert_eq!(web_origin::serialize(&extension_origin(id)), id.host());
        assert_eq!(
            crate::extension::extension_id_of_origin(&extension_origin(id)),
            Some(id)
        );
    }
}
