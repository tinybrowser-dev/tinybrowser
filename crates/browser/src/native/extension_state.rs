use std::sync::Arc;
use std::sync::atomic::Ordering;

use ::extensions::{ExtensionId, ExtensionPackage};

use crate::extension::dnr::ExtensionDnr;
use crate::extension::{ExtensionSourceKind, ExtensionState, GrantedPermissions, InstallLifetime};

#[derive(Clone)]
pub(crate) struct PersistentExtension {
    pub(crate) id: ExtensionId,
    pub(crate) package: Arc<ExtensionPackage>,
    pub(crate) granted: GrantedPermissions,
    pub(crate) source: ExtensionSourceKind,
    pub(crate) dnr: Arc<ExtensionDnr>,
}

impl ExtensionState {
    pub(crate) fn persistent(&self) -> Vec<PersistentExtension> {
        self.records
            .read()
            .iter()
            .filter(|(_, stored)| stored.lifetime == InstallLifetime::Persistent)
            .map(|(id, stored)| PersistentExtension {
                id: *id,
                package: Arc::clone(&stored.package),
                granted: stored.granted.clone(),
                source: stored.source,
                dnr: Arc::clone(&stored.dnr),
            })
            .collect()
    }

    pub(crate) fn is_dirty(&self) -> bool {
        self.dirty.load(Ordering::Acquire)
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:chrome/browser/extensions/updater/local_extension_cache.cc — an installed package is content-addressed and never rewritten in place; only its metadata and rules change afterwards
    pub(crate) fn packages_changed(&self) -> bool {
        self.packages_dirty.load(Ordering::Acquire)
    }
}

impl ExtensionSourceKind {
    #[must_use]
    pub(crate) fn parse(text: &str) -> Option<Self> {
        match text {
            "unpacked" => Some(Self::Unpacked),
            "archive" => Some(Self::Archive),
            "web-store" | "webStore" => Some(Self::WebStore),
            _ => None,
        }
    }
}
