use rt::SyncRwLock;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use ::extensions::{ExtensionId, ExtensionPackage};

use super::dnr::ExtensionDnr;
use super::grant::GrantedPermissions;
use super::source::ExtensionSourceKind;

// https://developer.chrome.com/docs/extensions/get-started/tutorial/hello-world — an unpacked install lasts the session; a profile install reloads on start
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstallLifetime {
    Persistent,
    Session,
}

impl InstallLifetime {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Persistent => "persistent",
            Self::Session => "session",
        }
    }

    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "persistent" => Some(Self::Persistent),
            "session" => Some(Self::Session),
            _ => None,
        }
    }
}

#[derive(Clone)]
pub(crate) struct StoredExtension {
    pub(crate) package: Arc<ExtensionPackage>,
    pub(crate) granted: GrantedPermissions,
    pub(crate) lifetime: InstallLifetime,
    pub(crate) source: ExtensionSourceKind,
    pub(crate) dnr: Arc<ExtensionDnr>,
}

#[derive(Default)]
pub(crate) struct ExtensionState {
    pub(crate) records: SyncRwLock<BTreeMap<ExtensionId, StoredExtension>>,
    pub(crate) dirty: AtomicBool,
    // https://source.chromium.org/chromium/chromium/src/+/main:chrome/browser/extensions/updater/local_extension_cache.cc — an installed package is content-addressed and never rewritten in place; only its metadata and rules change afterwards
    pub(crate) packages_dirty: AtomicBool,
}

impl ExtensionState {
    pub(crate) fn insert(&self, stored: StoredExtension) -> Option<StoredExtension> {
        let id = stored.package.id();
        self.mark_dirty();
        self.packages_dirty.store(true, Ordering::Release);
        self.records.write().insert(id, stored)
    }

    pub(crate) fn insert_loaded(&self, stored: StoredExtension) {
        let id = stored.package.id();
        self.records.write().insert(id, stored);
    }

    pub(crate) fn remove(&self, id: ExtensionId) -> Option<StoredExtension> {
        let removed = self.records.write().remove(&id);
        if removed.is_some() {
            self.mark_dirty();
            self.packages_dirty.store(true, Ordering::Release);
        }
        removed
    }

    pub(crate) fn get(&self, id: ExtensionId) -> Option<StoredExtension> {
        self.records.read().get(&id).cloned()
    }

    // https://developer.chrome.com/docs/extensions/reference/api/permissions — a runtime grant changes what the extension may call, so the profile records it next to the install.
    pub(crate) fn set_granted(
        &self,
        id: ExtensionId,
        granted: GrantedPermissions,
    ) -> Option<GrantedPermissions> {
        let mut records = self.records.write();
        let record = records.get_mut(&id)?;
        let previous = record.granted.clone();
        record.granted = granted;
        self.mark_dirty();
        Some(previous)
    }

    pub(crate) fn installed(&self) -> Vec<StoredExtension> {
        self.records.read().values().cloned().collect()
    }

    pub(crate) fn mark_dirty(&self) {
        self.dirty.store(true, Ordering::Release);
    }

    pub(crate) fn mark_clean(&self) {
        self.dirty.store(false, Ordering::Release);
        self.packages_dirty.store(false, Ordering::Release);
    }
}
