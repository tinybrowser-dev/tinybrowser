mod action;
mod api;
mod debugger;
pub(crate) mod dnr;
mod events;
mod grant;
mod navigation;
mod prefs;
mod protocol;
pub(crate) mod registry;
mod source;
pub(crate) mod store;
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
pub(crate) use events::{ExtensionEventSubscription, ExtensionListenerKind};
pub(crate) use prefs::ExtensionPrefs;
pub(crate) use protocol::{EXTENSION_SCHEME, extension_id_of_origin, parse_extension_url};
pub(crate) use registry::{ExtensionRegistry, ExtensionRequester, ServedExtension};
pub(crate) use store::ExtensionState;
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
    i64::from(rt::process_id())
}
