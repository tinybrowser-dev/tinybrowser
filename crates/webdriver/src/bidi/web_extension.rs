// https://w3c.github.io/webdriver-bidi/#module-webExtension

use crate::bidi::protocol::encode;
use serde_json::Value;
use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use bidi_protocol::tinybrowser_web_extension::{
    ActionStateParameters, ActionStateResult, ExtensionData as VendorExtensionData, ExtensionInfo,
    ExtensionInfoLifetime, ExtensionInfoSource, GetExtensionsResult, Grant,
    InstallResult as VendorInstallResult, ListedGrant, TriggerActionResult,
};
use bidi_protocol::web_extension::{
    Extension as WebExtensionId, ExtensionData, InstallParameters, InstallResult,
    UninstallParameters,
};
use bidi_protocol::{EmptyResult, JsUint, Nullable};
use browser::{
    ExtensionId, ExtensionSourceKind, ExtensionTriggerError, FrameId, GrantedPermissions,
    InstallLifetime, MatchPattern, Permission, TabId,
};

use crate::bidi::BidiState;
use crate::bidi::protocol::{BidiError, BidiResult};
use crate::core::{ExtensionSourceError, ExtensionSources};
use crate::session::{format_context_id, parse_context_id};

// https://w3c.github.io/webdriver-bidi/#module-webExtension
pub(crate) async fn dispatch(
    state: &Arc<BidiState>,
    command: bidi_protocol::web_extension::Command,
) -> BidiResult<Value> {
    match command {
        bidi_protocol::web_extension::Command::Install(params) => {
            encode(install(state, params).await)
        }
        bidi_protocol::web_extension::Command::Uninstall(params) => {
            encode(uninstall(state, &params))
        }
    }
}

// https://w3c.github.io/webdriver-bidi/#protocol-modules — vendor-prefixed extension module commands
pub(crate) async fn dispatch_vendor(
    state: &Arc<BidiState>,
    command: bidi_protocol::tinybrowser_web_extension::Command,
) -> BidiResult<Value> {
    match command {
        bidi_protocol::tinybrowser_web_extension::Command::Install(params) => {
            encode(vendor_install(state, params).await)
        }
        bidi_protocol::tinybrowser_web_extension::Command::GetExtensions(_) => {
            encode(Ok(vendor_extensions(state)))
        }
        bidi_protocol::tinybrowser_web_extension::Command::TriggerAction(params) => {
            encode(vendor_trigger_action(state, params).await)
        }
        bidi_protocol::tinybrowser_web_extension::Command::ActionState(params) => {
            encode(vendor_action_state(state, &params))
        }
    }
}

fn decode_archive(value: &str) -> Result<browser::ExtensionInstallSource, base64::DecodeError> {
    BASE64_STANDARD
        .decode(value)
        .map(|bytes| browser::ExtensionInstallSource::Archive { bytes })
}

// https://w3c.github.io/webdriver-bidi/#command-webExtension-install
pub(crate) async fn install(
    state: &Arc<BidiState>,
    params: InstallParameters,
) -> BidiResult<InstallResult> {
    let source = match params.extension_data {
        ExtensionData::ExtensionPath(data) => {
            read(
                &state.extension_sources,
                ExtensionSource::Directory(&data.path),
            )
            .await?
        }
        ExtensionData::ExtensionArchivePath(data) => {
            read(
                &state.extension_sources,
                ExtensionSource::Archive(&data.path),
            )
            .await?
        }
        ExtensionData::ExtensionBase64Encoded(data) => {
            // https://github.com/web-platform-tests/wpt/blob/master/webdriver/tests/bidi/web_extension/install/invalid.py — WPT, Chrome and Firefox answer unknown error where the spec's expand step returns null.
            decode_archive(&data.value).map_err(|error| {
                BidiError::unknown_error(format!("value is not base64: {error}"))
            })?
        }
    };
    let id = state
        .browser
        .install_extension_declared(source, InstallLifetime::Session)
        .await
        .map_err(|error| install_error(&error))?;
    Ok(InstallResult {
        extension: WebExtensionId(id.to_string()),
    })
}

// https://w3c.github.io/webdriver-bidi/#command-webExtension-uninstall
pub(crate) fn uninstall(
    state: &Arc<BidiState>,
    params: &UninstallParameters,
) -> BidiResult<EmptyResult> {
    let id = ExtensionId::parse(&params.extension.0)
        .map_err(|error| BidiError::no_such_web_extension(error.to_string()))?;
    state
        .browser
        .uninstall_extension(id)
        .map_err(|error| match error {
            browser::ExtensionUninstallError::Unknown(_) => {
                BidiError::no_such_web_extension(error.to_string())
            }
            browser::ExtensionUninstallError::Persist(_) => {
                BidiError::unknown_error(error.to_string())
            }
        })?;
    Ok(EmptyResult::default())
}

// https://w3c.github.io/webdriver-bidi/#command-webExtension-install — "declared" grants the whole manifest; an object grants exactly the named permissions
pub(crate) async fn vendor_install(
    state: &Arc<BidiState>,
    params: bidi_protocol::tinybrowser_web_extension::InstallParameters,
) -> BidiResult<VendorInstallResult> {
    let source = match params.extension_data {
        VendorExtensionData::ExtensionPath(data) => {
            read(
                &state.extension_sources,
                ExtensionSource::Directory(&data.path),
            )
            .await?
        }
        VendorExtensionData::ExtensionArchivePath(data) => {
            read(
                &state.extension_sources,
                ExtensionSource::Archive(&data.path),
            )
            .await?
        }
        VendorExtensionData::ExtensionBase64(data) => {
            decode_archive(&data.value).map_err(|error| {
                BidiError::invalid_argument(format!("extensionData.value is not base64: {error}"))
            })?
        }
        VendorExtensionData::ExtensionWebStore(data) => {
            read(
                &state.extension_sources,
                ExtensionSource::WebStore(&data.id),
            )
            .await?
        }
    };
    let id = match params.grant {
        Grant::Declared => {
            state
                .browser
                .install_extension_declared(source, InstallLifetime::Persistent)
                .await
        }
        Grant::ListedGrant(listed) => {
            let granted = granted_permissions(&listed)?;
            state
                .browser
                .install_extension(source, granted, InstallLifetime::Persistent)
                .await
        }
    }
    .map_err(|error| install_error(&error))?;
    Ok(VendorInstallResult {
        extension: id.to_string(),
    })
}

pub(crate) fn vendor_extensions(state: &Arc<BidiState>) -> GetExtensionsResult {
    GetExtensionsResult {
        extensions: state
            .browser
            .extensions()
            .into_iter()
            .map(|extension| ExtensionInfo {
                id: extension.id.to_string(),
                name: extension.name,
                version: extension.version.as_str().to_owned(),
                lifetime: match extension.lifetime {
                    InstallLifetime::Persistent => ExtensionInfoLifetime::Persistent,
                    InstallLifetime::Session => ExtensionInfoLifetime::Session,
                },
                source: match extension.source {
                    ExtensionSourceKind::Unpacked => ExtensionInfoSource::Unpacked,
                    ExtensionSourceKind::Archive => ExtensionInfoSource::Archive,
                    ExtensionSourceKind::WebStore => ExtensionInfoSource::WebStore,
                },
            })
            .collect(),
    }
}

pub(crate) async fn vendor_trigger_action(
    state: &Arc<BidiState>,
    params: bidi_protocol::tinybrowser_web_extension::TriggerActionParameters,
) -> BidiResult<TriggerActionResult> {
    let id = ExtensionId::parse(&params.extension)
        .map_err(|error| BidiError::invalid_argument(error.to_string()))?;
    let (tab, frame) = parse_context_id(&params.context)
        .ok_or_else(|| BidiError::no_such_frame(params.context.clone()))?;
    // https://developer.chrome.com/docs/extensions/reference/api/action#method-openPopup — an action belongs to a tab, so only a top-level browsing context names one
    if frame != FrameId::MAIN {
        return Err(BidiError::invalid_argument(format!(
            "context {} is not a top-level browsing context",
            params.context
        )));
    }
    match state.browser.trigger_extension_action(id, tab).await {
        Ok(browser::ExtensionActionResult::Popup(popup)) => Ok(TriggerActionResult {
            context: Nullable::Value(format_context_id(popup.id(), FrameId::MAIN)),
        }),
        Ok(browser::ExtensionActionResult::Clicked(_)) => Ok(TriggerActionResult {
            context: Nullable::Null,
        }),
        Err(ExtensionTriggerError::Extension(browser::ExtensionActionError::Unknown(_))) => {
            Err(BidiError::no_such_web_extension(format!(
                "no extension {} is installed",
                params.extension
            )))
        }
        Err(error) => Err(BidiError::unknown_error(error.to_string())),
    }
}

// https://developer.chrome.com/docs/extensions/reference/api/action — the embedder (a WebDriver client) reads the effective state it should draw.
pub(crate) fn vendor_action_state(
    state: &Arc<BidiState>,
    params: &ActionStateParameters,
) -> BidiResult<ActionStateResult> {
    let id = ExtensionId::parse(&params.extension)
        .map_err(|error| BidiError::invalid_argument(error.to_string()))?;
    if state
        .browser
        .extensions()
        .iter()
        .all(|extension| extension.id != id)
    {
        return Err(BidiError::no_such_web_extension(format!(
            "no extension {} is installed",
            params.extension
        )));
    }
    let tab = match params.tab {
        Some(raw) => Some(
            TabId::try_from(raw.get())
                .ok()
                .filter(|tab| {
                    state
                        .browser
                        .all_tabs()
                        .is_ok_and(|tabs| tabs.contains(tab))
                })
                .ok_or_else(|| {
                    BidiError::no_such_frame(format!("no tab with id: {}", raw.get()))
                })?,
        ),
        None => None,
    };
    let view = state.browser.extension_action_view(id, tab);
    Ok(ActionStateResult {
        extension: view.extension.to_string(),
        tab: params.tab.map_or(Nullable::Null, Nullable::Value),
        badge_text: view.badge_text,
        badge_background_color: nullable_color(view.badge_background_color),
        badge_text_color: nullable_color(view.badge_text_color),
        title: view.title.map_or(Nullable::Null, Nullable::Value),
        popup: view.popup.map_or(Nullable::Null, Nullable::Value),
        enabled: view.enabled,
    })
}

fn nullable_color(color: Option<[u8; 4]>) -> Nullable<(JsUint, JsUint, JsUint, JsUint)> {
    match color {
        Some([red, green, blue, alpha]) => Nullable::Value((
            JsUint::from(u32::from(red)),
            JsUint::from(u32::from(green)),
            JsUint::from(u32::from(blue)),
            JsUint::from(u32::from(alpha)),
        )),
        None => Nullable::Null,
    }
}

fn install_error(error: &browser::ExtensionInstallError) -> BidiError {
    match error {
        browser::ExtensionInstallError::MissingPermissions(_) => {
            BidiError::invalid_argument(error.to_string())
        }
        browser::ExtensionInstallError::WebStoreUrl(_)
        | browser::ExtensionInstallError::Package(_)
        | browser::ExtensionInstallError::DeclarativeRules(_) => {
            BidiError::invalid_web_extension(error.to_string())
        }
        browser::ExtensionInstallError::Download(_)
        | browser::ExtensionInstallError::DownloadBody(_)
        | browser::ExtensionInstallError::DownloadStatus(_)
        | browser::ExtensionInstallError::DownloadTooLarge(_)
        | browser::ExtensionInstallError::Persist(_) => BidiError::unknown_error(error.to_string()),
    }
}

fn granted_permissions(listed: &ListedGrant) -> Result<GrantedPermissions, BidiError> {
    let api = listed
        .permissions
        .iter()
        .map(|name| {
            Permission::from_name(name).ok_or_else(|| {
                BidiError::invalid_argument(format!(
                    "grant.permissions: {name:?} is not a permission"
                ))
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    let hosts = listed
        .host_permissions
        .iter()
        .map(|pattern| {
            MatchPattern::parse(pattern).map_err(|error| {
                BidiError::invalid_argument(format!("grant.hostPermissions: {pattern:?}: {error}"))
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(GrantedPermissions::new(api, hosts))
}

enum ExtensionSource<'a> {
    Directory(&'a str),
    Archive(&'a str),
    WebStore(&'a str),
}

async fn read(
    sources: &Arc<dyn ExtensionSources>,
    source: ExtensionSource<'_>,
) -> Result<browser::ExtensionInstallSource, BidiError> {
    let result = match source {
        ExtensionSource::Directory(path) => sources.read_directory(path.to_owned()).await,
        ExtensionSource::Archive(path) => sources.read_archive(path.to_owned()).await,
        ExtensionSource::WebStore(id) => sources.read_web_store(id.to_owned()).await,
    };
    result.map_err(|error| match error {
        ExtensionSourceError::Unsupported(message) => BidiError::unsupported_operation(message),
        ExtensionSourceError::Missing(message) => BidiError::unknown_error(message),
        ExtensionSourceError::Failed(message) => BidiError::invalid_web_extension(message),
    })
}
