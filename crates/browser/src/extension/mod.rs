mod action;
mod api;
mod debugger;
mod dnr;
mod events;
mod grant;
mod navigation;
mod prefs;
#[cfg(not(target_family = "wasm"))]
mod profile;
mod protocol;
mod registry;
mod source;
mod store;
mod tab_groups;
mod tabs;
mod test;
mod windows;

pub use action::{
    ExtensionActionClick, ExtensionActionResult, ExtensionActionView, ExtensionTriggerError,
};
pub(crate) use api::validate_world_id;
pub use api::{PermissionRequest, PermissionRequestHandler};
pub use debugger::{DebuggerSink, DebuggerTransport};
pub use dnr::{
    DYNAMIC_RULESET_ID, DnrApiError, GUARANTEED_MINIMUM_STATIC_RULES, MAX_NUMBER_OF_DYNAMIC_RULES,
    MAX_NUMBER_OF_ENABLED_STATIC_RULESETS, MAX_NUMBER_OF_REGEX_RULES, MAX_NUMBER_OF_SESSION_RULES,
    MAX_NUMBER_OF_STATIC_RULESETS, MAX_NUMBER_OF_UNSAFE_DYNAMIC_RULES,
    MAX_NUMBER_OF_UNSAFE_SESSION_RULES, RulesetSummary, SESSION_RULESET_ID,
};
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
pub use test::{ExtensionTestConfig, ExtensionTestEvent};

pub(crate) use api::{
    ExtensionApi, ExtensionCaller, ExtensionContextKind, StorageData, extension_url,
};
pub(crate) use debugger::{DebuggerClient, ExtensionDebuggerSink};
#[cfg(not(target_family = "wasm"))]
pub(crate) use dnr::ExtensionDnr;
pub(crate) use events::{ExtensionEventSubscription, ExtensionListenerKind};
pub(crate) use prefs::ExtensionPrefs;
pub(crate) use protocol::{EXTENSION_SCHEME, extension_id_of_origin, parse_extension_url};
pub(crate) use registry::{ExtensionRegistry, ExtensionRequester, ServedExtension};
#[cfg(not(target_family = "wasm"))]
pub use source::read_unpacked_extension;
pub(crate) use store::ExtensionState;
#[cfg(not(target_family = "wasm"))]
pub(crate) use store::{PersistentExtension, StoredExtension};
pub(crate) use tab_groups::TabGroups;
pub(crate) use tabs::TabsService;
pub(crate) use windows::WindowsService;

pub(crate) trait ExtensionApiReplyExt {
    fn error<M: Into<String>>(message: M) -> ::extensions::ExtensionApiReply;

    fn from_result(
        result: Result<::extensions::StructuredValue, String>,
    ) -> ::extensions::ExtensionApiReply;
}

impl ExtensionApiReplyExt for ::extensions::ExtensionApiReply {
    fn error<M: Into<String>>(message: M) -> Self {
        Self::Error {
            message: message.into(),
        }
    }

    fn from_result(result: Result<::extensions::StructuredValue, String>) -> Self {
        match result {
            Ok(value) => Self::Value(value),
            Err(message) => Self::Error { message },
        }
    }
}

// https://developer.chrome.com/docs/extensions/reference/api/webNavigation#type-Details — a page's process is its renderer: the OS process natively, and the single Wasm process on the Wasm surface.
pub(crate) fn renderer_process_id() -> i64 {
    #[cfg(target_family = "wasm")]
    {
        0
    }
    #[cfg(not(target_family = "wasm"))]
    {
        i64::from(std::process::id())
    }
}

#[cfg(test)]
pub(crate) mod test_support {
    use ::extensions::{
        ExtensionId, ExtensionPackage, ExtensionSource, FileMap, PackagePath, UnpackedRootPath,
    };

    use super::source::ExtensionInstallSource;

    pub(crate) const ROOT: &str = "/tmp/tinybrowser-extension-fixture";
    pub(crate) const DNR_ROOT: &str = "/tmp/tinybrowser-extension-dnr-fixture";

    pub(crate) fn test_id() -> ExtensionId {
        ExtensionId::from_path(std::path::Path::new(ROOT))
    }

    pub(crate) fn dnr_id() -> ExtensionId {
        ExtensionId::from_path(std::path::Path::new(DNR_ROOT))
    }

    pub(crate) fn dnr_files() -> FileMap {
        let mut files = FileMap::new();
        insert(
            &mut files,
            "manifest.json",
            br#"{"manifest_version": 3, "name": "DNRTests", "version": "1.0.0",
                "permissions": ["declarativeNetRequest"],
                "host_permissions": ["<all_urls>"],
                "declarative_net_request": {"rule_resources": [{"id": "main", "enabled": true, "path": "rules.json"}]}}"#,
        );
        insert(&mut files, "rules.json", b"[]");
        files
    }

    pub(crate) fn dnr_install_source() -> ExtensionInstallSource {
        ExtensionInstallSource::UnpackedFiles {
            root_path_for_id: UnpackedRootPath::new(DNR_ROOT.into()).expect("root"),
            files: dnr_files(),
        }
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

    pub(crate) fn dnr(
        package: &ExtensionPackage,
        granted: &super::GrantedPermissions,
    ) -> std::sync::Arc<super::ExtensionDnr> {
        std::sync::Arc::new(
            super::ExtensionDnr::for_package(
                std::sync::Arc::new(package.clone()),
                granted.api(),
                granted.hosts(),
                0,
            )
            .expect("static rulesets"),
        )
    }

    pub(crate) fn install_source() -> ExtensionInstallSource {
        ExtensionInstallSource::UnpackedFiles {
            root_path_for_id: unpacked(),
            files: files(),
        }
    }
}
