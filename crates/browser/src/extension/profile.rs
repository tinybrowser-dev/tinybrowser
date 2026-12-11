use std::io;
use std::path::Path;
use std::sync::Arc;

use ::extensions::ExtensionId;

use crate::Profile;
use crate::extension::{
    ExtensionInstallError, ExtensionInstallSource, ExtensionRegistry, ExtensionRequirements,
    ExtensionUninstallError, GrantedPermissions, InstallLifetime, InstalledExtension,
};
use crate::network::TransportConfig;
use crate::profile::disk::ProfileStore;
use crate::profile::store::ProfileStorage;

// https://developer.chrome.com/docs/extensions/develop/concepts/declare-permissions — the CLI reads what a source declares before it decides whether a grant was given
pub async fn extension_requirements(
    source: ExtensionInstallSource,
) -> Result<ExtensionRequirements, ExtensionInstallError> {
    let transport = TransportConfig::Native(net::NativeOptions::default()).build();
    let agent = net::Agent::with_transport(net::AgentOptions::default(), transport);
    ExtensionRegistry::requirements_for(agent, source).await
}

// https://w3c.github.io/webdriver-bidi/#command-webExtension-install — a surface without a running browser edits the same profile the daemon reads
pub struct ExtensionProfile {
    registry: ExtensionRegistry,
}

impl ExtensionProfile {
    pub fn open(data_home: &Path, profile: &Profile) -> Result<Self, io::Error> {
        let store: Arc<dyn ProfileStorage> = Arc::new(ProfileStore::open_in(data_home, profile)?);
        let transport = TransportConfig::Native(net::NativeOptions::default()).build();
        let registry = ExtensionRegistry::open(
            store,
            net::Agent::with_transport(net::AgentOptions::default(), transport),
        )?;
        Ok(Self { registry })
    }

    pub async fn install(
        &self,
        source: ExtensionInstallSource,
        granted: GrantedPermissions,
        lifetime: InstallLifetime,
    ) -> Result<ExtensionId, ExtensionInstallError> {
        self.registry
            .install(source, granted, lifetime)
            .await
            .map(|(id, _)| id)
    }

    pub async fn install_declared(
        &self,
        source: ExtensionInstallSource,
        lifetime: InstallLifetime,
    ) -> Result<ExtensionId, ExtensionInstallError> {
        self.registry
            .install_declared(source, lifetime)
            .await
            .map(|(id, _)| id)
    }

    pub fn uninstall(&self, id: ExtensionId) -> Result<(), ExtensionUninstallError> {
        self.registry.uninstall(id)
    }

    #[must_use]
    pub fn installed(&self) -> Vec<InstalledExtension> {
        self.registry.installed()
    }
}
