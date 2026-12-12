use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, PoisonError, RwLock};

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

#[cfg(not(target_family = "wasm"))]
#[derive(Clone)]
pub(crate) struct PersistentExtension {
    pub(crate) id: ExtensionId,
    pub(crate) package: Arc<ExtensionPackage>,
    pub(crate) granted: GrantedPermissions,
    pub(crate) source: ExtensionSourceKind,
    pub(crate) dnr: Arc<ExtensionDnr>,
}

#[derive(Default)]
pub(crate) struct ExtensionState {
    records: RwLock<BTreeMap<ExtensionId, StoredExtension>>,
    dirty: AtomicBool,
    // https://source.chromium.org/chromium/chromium/src/+/main:chrome/browser/extensions/updater/local_extension_cache.cc — an installed package is content-addressed and never rewritten in place; only its metadata and rules change afterwards
    packages_dirty: AtomicBool,
}

impl ExtensionState {
    pub(crate) fn insert(&self, stored: StoredExtension) -> Option<StoredExtension> {
        let id = stored.package.id();
        self.mark_dirty();
        self.packages_dirty.store(true, Ordering::Release);
        self.records
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(id, stored)
    }

    pub(crate) fn insert_loaded(&self, stored: StoredExtension) {
        let id = stored.package.id();
        self.records
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(id, stored);
    }

    pub(crate) fn remove(&self, id: ExtensionId) -> Option<StoredExtension> {
        let removed = self
            .records
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&id);
        if removed.is_some() {
            self.mark_dirty();
            self.packages_dirty.store(true, Ordering::Release);
        }
        removed
    }

    pub(crate) fn get(&self, id: ExtensionId) -> Option<StoredExtension> {
        self.records
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&id)
            .cloned()
    }

    // https://developer.chrome.com/docs/extensions/reference/api/permissions — a runtime grant changes what the extension may call, so the profile records it next to the install.
    pub(crate) fn set_granted(
        &self,
        id: ExtensionId,
        granted: GrantedPermissions,
    ) -> Option<GrantedPermissions> {
        let mut records = self.records.write().unwrap_or_else(PoisonError::into_inner);
        let record = records.get_mut(&id)?;
        let previous = record.granted.clone();
        record.granted = granted;
        self.mark_dirty();
        Some(previous)
    }

    pub(crate) fn installed(&self) -> Vec<StoredExtension> {
        self.records
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
            .cloned()
            .collect()
    }

    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn persistent(&self) -> Vec<PersistentExtension> {
        self.records
            .read()
            .unwrap_or_else(PoisonError::into_inner)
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

    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn is_dirty(&self) -> bool {
        self.dirty.load(Ordering::Acquire)
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:chrome/browser/extensions/updater/local_extension_cache.cc — an installed package is content-addressed and never rewritten in place; only its metadata and rules change afterwards
    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn packages_changed(&self) -> bool {
        self.packages_dirty.load(Ordering::Acquire)
    }

    pub(crate) fn mark_dirty(&self) {
        self.dirty.store(true, Ordering::Release);
    }

    pub(crate) fn mark_clean(&self) {
        self.dirty.store(false, Ordering::Release);
        self.packages_dirty.store(false, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::{ExtensionState, InstallLifetime, StoredExtension};
    use crate::extension::grant::GrantedPermissions;
    use crate::extension::source::ExtensionSourceKind;
    use crate::extension::test_support::{dnr, package, test_id};

    fn stored(lifetime: InstallLifetime) -> StoredExtension {
        let package = package();
        let granted = GrantedPermissions::none();
        StoredExtension {
            dnr: dnr(&package, &granted),
            package: Arc::new(package),
            granted,
            lifetime,
            source: ExtensionSourceKind::Unpacked,
        }
    }

    #[test]
    fn a_session_install_is_visible_but_not_persistent() {
        let state = ExtensionState::default();
        state.insert(stored(InstallLifetime::Session));
        state.mark_clean();
        assert_eq!(state.installed().len(), 1);
        assert!(state.persistent().is_empty());
    }

    #[test]
    fn install_and_removal_ask_for_a_profile_write() {
        let state = ExtensionState::default();
        state.mark_clean();
        state.insert(stored(InstallLifetime::Persistent));
        assert!(state.is_dirty());
        state.mark_clean();
        assert!(state.remove(test_id()).is_some());
        assert!(
            state.is_dirty(),
            "removing an extension rewrites the profile"
        );
        assert!(state.get(test_id()).is_none());
    }

    #[test]
    fn a_reload_insert_does_not_ask_for_a_write() {
        let state = ExtensionState::default();
        state.mark_clean();
        state.insert_loaded(stored(InstallLifetime::Persistent));
        assert!(!state.is_dirty());
        assert_eq!(state.persistent().len(), 1);
    }
}
