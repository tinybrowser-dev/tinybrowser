mod action;
mod api;
mod events;
mod grant;
#[cfg(not(target_family = "wasm"))]
mod profile;
mod protocol;
mod registry;
mod source;
mod store;

pub use action::{ExtensionActionClick, ExtensionActionResult, ExtensionTriggerError};
pub use api::{PermissionRequest, PermissionRequestHandler};
pub use grant::GrantedPermissions;
#[cfg(not(target_family = "wasm"))]
pub use profile::ExtensionProfile;
#[cfg(not(target_family = "wasm"))]
pub use profile::extension_requirements;
pub use registry::{
    ExtensionActionError, ExtensionInstallError, ExtensionRequirements, ExtensionUninstallError,
    InstalledExtension, MissingExtensionPermissions,
};
pub use source::{ExtensionInstallSource, ExtensionSourceKind, UnpackedExtensionError};
pub use store::InstallLifetime;

pub(crate) use action::ExtensionActionState;
pub(crate) use api::{ExtensionApi, ExtensionCaller, StorageData, extension_url};
pub(crate) use events::ExtensionEventSubscription;
pub(crate) use protocol::{EXTENSION_SCHEME, extension_id_of_origin, parse_extension_url};
pub(crate) use registry::{ExtensionRegistry, ExtensionRequester};
#[cfg(not(target_family = "wasm"))]
pub use source::read_unpacked_extension;
pub(crate) use store::ExtensionState;
#[cfg(not(target_family = "wasm"))]
pub(crate) use store::{PersistentExtension, StoredExtension};

#[cfg(test)]
pub(crate) mod test_support {
    use ::extensions::{
        ExtensionId, ExtensionPackage, ExtensionSource, FileMap, PackagePath, UnpackedRootPath,
    };

    use super::source::ExtensionInstallSource;

    pub(crate) const ROOT: &str = "/tmp/tinybrowser-extension-fixture";

    pub(crate) fn test_id() -> ExtensionId {
        ExtensionId::from_path(std::path::Path::new(ROOT))
    }

    fn insert(files: &mut FileMap, path: &str, bytes: &[u8]) {
        files
            .insert(
                PackagePath::parse(path).expect("package path"),
                bytes.to_vec(),
            )
            .expect("unique path");
    }

    pub(crate) fn files() -> FileMap {
        let mut files = FileMap::new();
        insert(
            &mut files,
            "manifest.json",
            br#"{"manifest_version": 3, "name": "Example", "version": "1.2.3",
                "permissions": ["storage", "scripting"],
                "host_permissions": ["https://a.test/*"],
                "web_accessible_resources": [{"resources": ["shared.js"], "matches": ["https://a.test/*"]}]}"#,
        );
        insert(
            &mut files,
            "page.html",
            b"<!doctype html><title>Example</title><script src=\"page.js\"></script>",
        );
        insert(
            &mut files,
            "page.js",
            b"document.body.dataset.loaded = 'yes';",
        );
        insert(&mut files, "shared.js", b"globalThis.shared = true;");
        files
    }

    pub(crate) fn unpacked() -> UnpackedRootPath {
        UnpackedRootPath::new(ROOT.into()).expect("root")
    }

    pub(crate) fn source() -> ExtensionSource {
        ExtensionSource::UnpackedFiles {
            root_path_for_id: unpacked(),
            files: files(),
        }
    }

    pub(crate) fn package() -> ExtensionPackage {
        ExtensionPackage::parse(source()).expect("package")
    }

    pub(crate) fn install_source() -> ExtensionInstallSource {
        ExtensionInstallSource::UnpackedFiles {
            root_path_for_id: unpacked(),
            files: files(),
        }
    }
}
