use std::collections::BTreeSet;
use std::fmt;
use std::io;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use ::extensions::{
    ExtensionId, ExtensionPackage, ExtensionSource, ExtensionVersion, InstallError, Manifest,
    MatchPattern, Permission, SourceError, web_store_download_url,
};
use url::Url;

use super::dnr::{
    DnrApiError, ExtensionDnr, GUARANTEED_MINIMUM_STATIC_RULES, MAX_STATIC_RULES_PER_PROFILE,
    RulesetSummary, StaticRulesetError, StaticRulesetLoad,
};
use super::grant::GrantedPermissions;
use super::protocol::{
    ExtensionUrl, content_type_for_path, parse_extension_url, resource_headers,
    resource_is_web_accessible,
};
use super::source::{ExtensionInstallSource, ExtensionSourceKind};
use super::store::{ExtensionState, InstallLifetime, StoredExtension};
use crate::profile::store::ProfileStorage;

// https://source.chromium.org/chromium/chromium/src/+/main:components/update_client/protocol_serializer.cc — `prodversion` is the Chrome version the package must support; the update service answers 204 with no package for a version it does not recognize as Chrome
const WEB_STORE_PRODUCT_VERSION: &str = net::CHROME_FULL_VERSION;

// https://source.chromium.org/chromium/chromium/src/+/main:components/crx_file/crx_verifier.cc — the service hands back one package; a larger body is not a package this browser holds in memory
const MAX_EXTENSION_BODY_BYTES: usize = 64 * 1024 * 1024;

#[derive(Debug)]
pub struct MissingExtensionPermissions {
    pub api: Vec<Permission>,
    pub hosts: Vec<MatchPattern>,
}

impl fmt::Display for MissingExtensionPermissions {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match (self.api.is_empty(), self.hosts.is_empty()) {
            (false, false) => write!(
                formatter,
                "API permissions [{}] and host permissions [{}]",
                joined(self.api.iter().map(|permission| permission.name())),
                joined(self.hosts.iter().map(MatchPattern::as_str)),
            ),
            (false, true) => write!(
                formatter,
                "API permissions [{}]",
                joined(self.api.iter().map(|permission| permission.name()))
            ),
            (true, false) => write!(
                formatter,
                "host permissions [{}]",
                joined(self.hosts.iter().map(MatchPattern::as_str))
            ),
            (true, true) => formatter.write_str("no permissions"),
        }
    }
}

fn joined<'a>(items: impl Iterator<Item = &'a str>) -> String {
    items.collect::<Vec<_>>().join(", ")
}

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
    #[error("the grant does not cover what the manifest requires: {0}")]
    MissingPermissions(MissingExtensionPermissions),
    #[error("extension profile write failed: {0}")]
    Persist(#[source] io::Error),
    #[error("declarative net request: {0}")]
    DeclarativeRules(#[from] StaticRulesetError),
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
    pub source: ExtensionSourceKind,
    pub granted: GrantedPermissions,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExtensionRequirements {
    pub name: String,
    pub api: Vec<Permission>,
    pub hosts: Vec<MatchPattern>,
}

#[cfg(not(target_family = "wasm"))]
impl ExtensionRequirements {
    fn from_manifest(name: String, manifest: &Manifest) -> Self {
        Self {
            name,
            api: manifest.permissions.api.clone(),
            hosts: manifest
                .permissions
                .hosts
                .iter()
                .chain(manifest.host_permissions.hosts.iter())
                .cloned()
                .collect(),
        }
    }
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
    dnr_revision: AtomicU64,
    next_install_order: AtomicU64,
    engine: Mutex<Option<(u64, Arc<dnr::Engine>)>>,
}

impl ExtensionRegistry {
    // https://w3c.github.io/webdriver-bidi/#command-webExtension-install — the CLI reads a manifest before it asks for a grant; no profile is opened, so a running daemon's lock is irrelevant
    #[cfg(not(target_family = "wasm"))]
    pub(crate) async fn requirements_for(
        agent: net::Agent,
        source: ExtensionInstallSource,
    ) -> Result<ExtensionRequirements, ExtensionInstallError> {
        let registry = Self {
            state: ExtensionState::default(),
            profile: Arc::new(crate::profile::store::MemoryProfileStorage),
            web_store: agent,
            dnr_revision: AtomicU64::new(0),
            next_install_order: AtomicU64::new(1),
            engine: Mutex::new(None),
        };
        registry.requirements(source).await
    }

    pub(crate) fn open(
        profile: Arc<dyn ProfileStorage>,
        web_store: net::Agent,
    ) -> io::Result<Self> {
        let registry = Self {
            state: ExtensionState::default(),
            profile,
            web_store,
            dnr_revision: AtomicU64::new(0),
            next_install_order: AtomicU64::new(1),
            engine: Mutex::new(None),
        };
        registry.profile.load_extensions(&registry.state)?;
        let next = registry
            .state
            .installed()
            .iter()
            .map(|stored| stored.dnr.install_order())
            .max()
            .map_or(1, |order| order.saturating_add(1));
        registry.next_install_order.store(next, Ordering::Release);
        Ok(registry)
    }

    pub(crate) async fn install(
        &self,
        source: ExtensionInstallSource,
        granted: GrantedPermissions,
        lifetime: InstallLifetime,
    ) -> Result<(ExtensionId, Option<String>), ExtensionInstallError> {
        let kind = source.kind();
        let resolved = self.resolve(source).await?;
        let package = ExtensionPackage::parse(resolved)?;
        self.insert(package, granted, lifetime, kind)
    }

    // https://w3c.github.io/webdriver-bidi/#command-webExtension-install — the command has no grant field, so the install grants exactly what the package declares
    pub(crate) async fn install_declared(
        &self,
        source: ExtensionInstallSource,
        lifetime: InstallLifetime,
    ) -> Result<(ExtensionId, Option<String>), ExtensionInstallError> {
        let kind = source.kind();
        let resolved = self.resolve(source).await?;
        let package = ExtensionPackage::parse(resolved)?;
        let granted = GrantedPermissions::declared(package.manifest());
        self.insert(package, granted, lifetime, kind)
    }

    #[cfg(not(target_family = "wasm"))]
    pub(crate) async fn requirements(
        &self,
        source: ExtensionInstallSource,
    ) -> Result<ExtensionRequirements, ExtensionInstallError> {
        let package = self.parse_package(source).await?;
        Ok(ExtensionRequirements::from_manifest(
            package.display_name(),
            package.manifest(),
        ))
    }

    #[cfg(not(target_family = "wasm"))]
    async fn parse_package(
        &self,
        source: ExtensionInstallSource,
    ) -> Result<ExtensionPackage, ExtensionInstallError> {
        let resolved = self.resolve(source).await?;
        Ok(ExtensionPackage::parse(resolved)?)
    }

    fn insert(
        &self,
        package: ExtensionPackage,
        granted: GrantedPermissions,
        lifetime: InstallLifetime,
        source: ExtensionSourceKind,
    ) -> Result<(ExtensionId, Option<String>), ExtensionInstallError> {
        check_grant(package.manifest(), &granted)?;
        let id = package.id();
        let previous_version = self
            .state
            .get(id)
            .map(|stored| stored.package.manifest().version.to_string());
        let order = self.next_install_order.fetch_add(1, Ordering::AcqRel);
        let package = Arc::new(package);
        let dnr = ExtensionDnr::for_package(
            Arc::clone(&package),
            granted.api(),
            granted.hosts(),
            order,
            StaticRulesetLoad::ValidateAll,
        )?;
        self.state.insert(StoredExtension {
            dnr: Arc::new(dnr),
            package,
            granted,
            lifetime,
            source,
        });
        self.bump_dnr();
        if let Err(error) = self.persist() {
            self.state.remove(id);
            self.state.mark_clean();
            self.bump_dnr();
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
        self.bump_dnr();
        if let Err(error) = self.profile.save_extensions(&self.state) {
            self.state.insert_loaded(removed);
            self.state.mark_clean();
            self.bump_dnr();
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
                source: stored.source,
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
    fn stored_dnr(&self, id: ExtensionId) -> Result<Arc<ExtensionDnr>, DnrApiError> {
        self.state
            .get(id)
            .map(|stored| Arc::clone(&stored.dnr))
            .ok_or(DnrApiError::UnknownExtension(id))
    }

    pub(crate) fn get_dynamic_rules(&self, id: ExtensionId) -> Result<Vec<dnr::Rule>, DnrApiError> {
        Ok(self.stored_dnr(id)?.get_dynamic_rules())
    }

    pub(crate) fn update_dynamic_rules(
        &self,
        id: ExtensionId,
        remove: &[dnr::RuleId],
        add: Vec<dnr::Rule>,
    ) -> Result<(), DnrApiError> {
        let dnr = self.stored_dnr(id)?;
        let previous = dnr.persisted();
        dnr.update_dynamic_rules(remove, add)?;
        self.bump_dnr();
        self.state.mark_dirty();
        if let Err(error) = self.profile.save_extensions(&self.state) {
            dnr.restore(&previous);
            self.state.mark_clean();
            self.bump_dnr();
            return Err(DnrApiError::Persist(error));
        }
        Ok(())
    }

    pub(crate) fn get_session_rules(&self, id: ExtensionId) -> Result<Vec<dnr::Rule>, DnrApiError> {
        Ok(self.stored_dnr(id)?.get_session_rules())
    }

    pub(crate) fn update_session_rules(
        &self,
        id: ExtensionId,
        remove: &[dnr::RuleId],
        add: Vec<dnr::Rule>,
    ) -> Result<(), DnrApiError> {
        let dnr = self.stored_dnr(id)?;
        dnr.update_session_rules(remove, add)?;
        self.bump_dnr();
        Ok(())
    }

    pub(crate) fn static_rulesets(
        &self,
        id: ExtensionId,
    ) -> Result<Vec<RulesetSummary>, DnrApiError> {
        Ok(self.stored_dnr(id)?.static_rulesets()?)
    }

    pub(crate) fn enabled_static_rulesets(
        &self,
        id: ExtensionId,
    ) -> Result<Vec<String>, DnrApiError> {
        Ok(self.stored_dnr(id)?.enabled_static_ruleset_ids())
    }

    pub(crate) fn update_enabled_rulesets(
        &self,
        id: ExtensionId,
        enable: &[String],
        disable: &[String],
    ) -> Result<(), DnrApiError> {
        let dnr = self.stored_dnr(id)?;
        let previous = dnr.persisted();
        dnr.update_enabled_rulesets(enable, disable)?;
        self.bump_dnr();
        self.state.mark_dirty();
        if let Err(error) = self.profile.save_extensions(&self.state) {
            dnr.restore(&previous);
            self.state.mark_clean();
            self.bump_dnr();
            return Err(DnrApiError::Persist(error));
        }
        Ok(())
    }

    // https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#method-updateStaticRules
    pub(crate) fn update_static_rules(
        &self,
        id: ExtensionId,
        ruleset_id: &str,
        disable: &[dnr::RuleId],
        enable: &[dnr::RuleId],
    ) -> Result<(), DnrApiError> {
        let dnr = self.stored_dnr(id)?;
        let previous = dnr.persisted();
        if !dnr.update_static_rules(ruleset_id, disable, enable)? {
            return Ok(());
        }
        self.bump_dnr();
        self.state.mark_dirty();
        if let Err(error) = self.profile.save_extensions(&self.state) {
            dnr.restore(&previous);
            self.state.mark_clean();
            self.bump_dnr();
            return Err(DnrApiError::Persist(error));
        }
        Ok(())
    }

    // https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#method-getDisabledRuleIds
    pub(crate) fn disabled_rule_ids(
        &self,
        id: ExtensionId,
        ruleset_id: &str,
    ) -> Result<Vec<dnr::RuleId>, DnrApiError> {
        self.stored_dnr(id)?.disabled_rule_ids(ruleset_id)
    }

    // https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#method-getAvailableStaticRuleCount
    pub(crate) fn available_static_rule_count(
        &self,
        id: ExtensionId,
    ) -> Result<usize, DnrApiError> {
        let own = self.stored_dnr(id)?.enabled_static_rule_count()?;
        // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/declarative_net_request/global_rules_tracker.cc;l=113 — the global pool only tracks each extension's count above the guaranteed minimum
        let mut allocated = 0;
        for stored in self.state.installed() {
            if stored.dnr.is_declarative() {
                allocated += stored
                    .dnr
                    .enabled_static_rule_count()?
                    .saturating_sub(GUARANTEED_MINIMUM_STATIC_RULES);
            }
        }
        let own_allocation = own.saturating_sub(GUARANTEED_MINIMUM_STATIC_RULES);
        let available_allocation = MAX_STATIC_RULES_PER_PROFILE
            .saturating_sub(allocated)
            .saturating_add(own_allocation);
        Ok(if own < GUARANTEED_MINIMUM_STATIC_RULES {
            (GUARANTEED_MINIMUM_STATIC_RULES - own) + available_allocation
        } else {
            available_allocation.saturating_sub(own - GUARANTEED_MINIMUM_STATIC_RULES)
        })
    }

    // https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#method-testMatchOutcome
    pub(crate) fn test_match_outcome(
        &self,
        id: ExtensionId,
        request: &dnr::Request,
        response_headers: Option<&dnr::ResponseHeaders>,
    ) -> Result<Vec<dnr::MatchedRule>, DnrApiError> {
        self.stored_dnr(id)?
            .test_match_outcome(request, response_headers)
    }

    pub(crate) fn dnr_engine(&self) -> Result<Arc<dnr::Engine>, DnrApiError> {
        let revision = self.dnr_revision.load(Ordering::Acquire);
        {
            let cached = self.engine.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some((cached_revision, engine)) = cached.as_ref()
                && *cached_revision == revision
            {
                return Ok(Arc::clone(engine));
            }
        }
        let mut extensions = Vec::new();
        for stored in self.state.installed() {
            if stored.dnr.is_declarative() {
                extensions.push(stored.dnr.extension()?);
            }
        }
        let engine = Arc::new(dnr::Engine::new(extensions)?);
        let mut cached = self.engine.lock().unwrap_or_else(PoisonError::into_inner);
        *cached = Some((revision, Arc::clone(&engine)));
        Ok(engine)
    }

    fn bump_dnr(&self) {
        self.dnr_revision.fetch_add(1, Ordering::AcqRel);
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
    let api: Vec<Permission> = manifest
        .permissions
        .api
        .iter()
        .copied()
        .filter(|permission| !granted.allows_api(*permission))
        .collect();
    let hosts: Vec<MatchPattern> = manifest
        .permissions
        .hosts
        .iter()
        .chain(manifest.host_permissions.hosts.iter())
        .filter(|pattern| !granted.allows_host(pattern))
        .cloned()
        .collect();
    if api.is_empty() && hosts.is_empty() {
        return Ok(());
    }
    Err(ExtensionInstallError::MissingPermissions(
        MissingExtensionPermissions { api, hosts },
    ))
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
    use crate::extension::source::{ExtensionInstallSource, ExtensionSourceKind};
    use crate::extension::store::InstallLifetime;
    use crate::extension::test_support::{dnr_id, dnr_install_source, install_source, test_id};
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
        assert_eq!(installed[0].source, ExtensionSourceKind::Unpacked);
        assert_eq!(
            installed[0].granted.api().collect::<Vec<_>>(),
            vec![Permission::Scripting, Permission::Storage]
        );
    }

    #[tokio::test]
    async fn a_grant_that_misses_anything_lists_every_missing_permission() {
        let registry = registry();
        let error = registry
            .install(
                install_source(),
                GrantedPermissions::new([Permission::Storage], []),
                InstallLifetime::Persistent,
            )
            .await
            .expect_err("scripting and the host pattern are in the manifest but not the grant");
        let ExtensionInstallError::MissingPermissions(missing) = &error else {
            panic!("{error}");
        };
        assert_eq!(missing.api, vec![Permission::Scripting]);
        assert_eq!(missing.hosts.len(), 1);
        assert_eq!(missing.hosts[0].as_str(), "https://a.test/*");
        assert!(
            registry.installed().is_empty(),
            "a rejected install stores nothing"
        );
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
    async fn dynamic_rules_and_enabled_rulesets_survive_a_reopen() {
        let data_home = std::env::temp_dir().join(format!(
            "tinybrowser-dnr-persist-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::create_dir_all(&data_home).expect("temp dir");
        let open = || {
            let store = crate::profile::disk::ProfileStore::open_in(
                &data_home,
                &crate::profile::Profile::default_named(),
            )
            .expect("profile store");
            ExtensionRegistry::open(
                Arc::new(store),
                net::Agent::with_transport(net::AgentOptions::default(), Arc::new(Unreachable)),
            )
            .expect("registry")
        };
        let registry = open();
        let (id, _) = registry
            .install(
                dnr_install_source(),
                GrantedPermissions::new(
                    [Permission::DeclarativeNetRequest],
                    [MatchPattern::parse("<all_urls>").expect("pattern")],
                ),
                InstallLifetime::Persistent,
            )
            .await
            .expect("install");
        assert_eq!(id, dnr_id());
        let dynamic = dnr::parse_rule_values(
            dnr::RulesetKind::Dynamic,
            &Url::parse("chrome-extension://abcdefghijklmnopqrstuvwxyzabcdef/")
                .expect("extension base"),
            &[serde_json::json!({
                "id": 7,
                "unknown": true,
                "action": {"type": "block"},
                "condition": {"urlFilter": "||example.test/"}
            })],
        )
        .expect("valid dynamic rules");
        registry
            .update_dynamic_rules(id, &[], dynamic)
            .expect("dynamic rules");
        registry
            .update_enabled_rulesets(id, &[], &["main".to_owned()])
            .expect("disable the static ruleset");
        drop(registry);

        let reopened = open();
        let rules = reopened.get_dynamic_rules(id).expect("dynamic rules");
        assert_eq!(rules.len(), 1);
        assert_eq!(rules[0].id().get(), 7);
        assert!(matches!(rules[0].action(), dnr::Action::Block));
        assert!(
            rules[0].to_value().get("unknown").is_none(),
            "the stored dynamic rule is the typed API shape"
        );
        let rulesets = reopened.static_rulesets(id).expect("static rulesets");
        assert_eq!(rulesets.len(), 1);
        assert!(!rulesets[0].enabled, "{rulesets:?}");
        assert!(
            reopened
                .get_session_rules(id)
                .expect("session rules")
                .is_empty(),
            "session rules stay in memory"
        );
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
