// https://w3c.github.io/webdriver-bidi/#module-webExtension

use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use browser::{
    ExtensionId, ExtensionTriggerError, FrameId, GrantedPermissions, InstallLifetime, MatchPattern,
    Permission, TabId,
};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::bidi::BidiState;
use crate::bidi::protocol::{BidiError, BidiResult, require_object, require_str};
use crate::core::{ExtensionSourceError, ExtensionSources};
use crate::session::{format_context_id, parse_context_id};

// https://w3c.github.io/webdriver-bidi/#protocol-modules — a vendor module is prefixed with its vendor name
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct VendorInstall {
    extension_data: ExtensionData,
    grant: Value,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
enum ExtensionData {
    Path { path: String },
    ArchivePath { path: String },
    Base64 { value: String },
    WebStore { id: String },
}

#[derive(Debug)]
enum VendorGrant {
    Declared,
    Listed(ListedGrant),
}

#[derive(Debug)]
struct ListedGrant {
    permissions: Vec<String>,
    host_permissions: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct VendorTrigger {
    extension: String,
    context: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct VendorActionState {
    extension: String,
    tab: Option<u64>,
}

fn parse_params<T: DeserializeOwned>(params: &Value) -> Result<T, BidiError> {
    serde_json::from_value(params.clone())
        .map_err(|error| BidiError::invalid_argument(format!("params: {error}")))
}

// https://w3c.github.io/webdriver-bidi/#command-webExtension-install — "declared" grants the whole manifest; an object grants exactly the named permissions
fn parse_grant(value: &Value) -> Result<VendorGrant, BidiError> {
    if let Some(name) = value.as_str() {
        return if name == "declared" {
            Ok(VendorGrant::Declared)
        } else {
            Err(BidiError::invalid_argument(format!(
                "grant: {name:?} is not a grant; use \"declared\" or an object with permissions and hostPermissions"
            )))
        };
    }
    let map = value
        .as_object()
        .ok_or_else(|| BidiError::invalid_argument("grant must be \"declared\" or an object"))?;
    let mut permissions = None;
    let mut host_permissions = None;
    for (name, field) in map {
        match name.as_str() {
            "permissions" => permissions = Some(string_list(field, "grant.permissions")?),
            "hostPermissions" => {
                host_permissions = Some(string_list(field, "grant.hostPermissions")?);
            }
            other => {
                return Err(BidiError::invalid_argument(format!(
                    "grant has no field {other:?}"
                )));
            }
        }
    }
    Ok(VendorGrant::Listed(ListedGrant {
        permissions: permissions
            .ok_or_else(|| BidiError::invalid_argument("grant.permissions is required"))?,
        host_permissions: host_permissions
            .ok_or_else(|| BidiError::invalid_argument("grant.hostPermissions is required"))?,
    }))
}

fn string_list(value: &Value, field: &str) -> Result<Vec<String>, BidiError> {
    let entries = value
        .as_array()
        .ok_or_else(|| BidiError::invalid_argument(format!("{field} must be an array")))?;
    entries
        .iter()
        .map(|entry| {
            entry
                .as_str()
                .map(ToOwned::to_owned)
                .ok_or_else(|| BidiError::invalid_argument(format!("{field} must hold strings")))
        })
        .collect()
}

// https://w3c.github.io/webdriver-bidi/#command-webExtension-install
pub(crate) async fn install(state: &Arc<BidiState>, params: &Value) -> BidiResult {
    let params = require_object(params, "params")?;
    let data = params
        .get("extensionData")
        .ok_or_else(|| BidiError::invalid_argument("extensionData is required"))?;
    let data = require_object(data, "extensionData")?;
    let source = match require_str(data, "type")? {
        "path" => {
            read(
                &state.extension_sources,
                ExtensionSource::Directory(require_str(data, "path")?),
            )
            .await?
        }
        "archivePath" => {
            read(
                &state.extension_sources,
                ExtensionSource::Archive(require_str(data, "path")?),
            )
            .await?
        }
        "base64" => {
            let value = require_str(data, "value")?;
            let bytes = BASE64_STANDARD.decode(value).map_err(|error| {
                BidiError::invalid_web_extension(format!("value is not base64: {error}"))
            })?;
            browser::ExtensionInstallSource::Archive { bytes }
        }
        other => {
            return Err(BidiError::invalid_argument(format!(
                "extensionData type {other:?} is not valid"
            )));
        }
    };
    let id = state
        .browser
        .install_extension_declared(source, InstallLifetime::Session)
        .await
        .map_err(|error| install_error(&error))?;
    Ok(json!({ "extension": id.to_string() }))
}

// https://w3c.github.io/webdriver-bidi/#command-webExtension-uninstall
pub(crate) fn uninstall(state: &Arc<BidiState>, params: &Value) -> BidiResult {
    let params = require_object(params, "params")?;
    let raw = require_str(params, "extension")?;
    let id = ExtensionId::parse(raw)
        .map_err(|error| BidiError::invalid_web_extension(error.to_string()))?;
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
    Ok(json!({}))
}

// https://w3c.github.io/webdriver-bidi/#command-webExtension-install
pub(crate) async fn vendor_install(state: &Arc<BidiState>, params: &Value) -> BidiResult {
    let params: VendorInstall = parse_params(params)?;
    let source = match params.extension_data {
        ExtensionData::Path { path } => {
            read(&state.extension_sources, ExtensionSource::Directory(&path)).await?
        }
        ExtensionData::ArchivePath { path } => {
            read(&state.extension_sources, ExtensionSource::Archive(&path)).await?
        }
        ExtensionData::Base64 { value } => {
            let bytes = BASE64_STANDARD.decode(value).map_err(|error| {
                BidiError::invalid_argument(format!("extensionData.value is not base64: {error}"))
            })?;
            browser::ExtensionInstallSource::Archive { bytes }
        }
        ExtensionData::WebStore { id } => {
            read(&state.extension_sources, ExtensionSource::WebStore(&id)).await?
        }
    };
    let id = match parse_grant(&params.grant)? {
        VendorGrant::Declared => {
            state
                .browser
                .install_extension_declared(source, InstallLifetime::Persistent)
                .await
        }
        VendorGrant::Listed(listed) => {
            let granted = granted_permissions(&listed)?;
            state
                .browser
                .install_extension(source, granted, InstallLifetime::Persistent)
                .await
        }
    }
    .map_err(|error| install_error(&error))?;
    Ok(json!({ "extension": id.to_string() }))
}

pub(crate) fn vendor_extensions(state: &Arc<BidiState>) -> Value {
    json!({
        "extensions": state
            .browser
            .extensions()
            .into_iter()
            .map(|extension| json!({
                "id": extension.id.to_string(),
                "name": extension.name,
                "version": extension.version.as_str(),
                "lifetime": extension.lifetime.as_str(),
                "source": extension.source.protocol_name(),
            }))
            .collect::<Vec<_>>(),
    })
}

pub(crate) async fn vendor_trigger_action(state: &Arc<BidiState>, params: &Value) -> BidiResult {
    let params: VendorTrigger = parse_params(params)?;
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
        Ok(browser::ExtensionActionResult::Popup(popup)) => Ok(json!({
            "context": format_context_id(popup.id(), FrameId::MAIN),
        })),
        Ok(browser::ExtensionActionResult::Clicked(_)) => Ok(json!({ "context": Value::Null })),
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
pub(crate) fn vendor_action_state(state: &Arc<BidiState>, params: &Value) -> BidiResult {
    let params: VendorActionState = parse_params(params)?;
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
    if let Some(tab) = params.tab
        && !state
            .browser
            .all_tabs()
            .is_ok_and(|tabs| tabs.into_iter().any(|known| known == TabId::new(tab)))
    {
        return Err(BidiError::no_such_frame(format!("no tab with id: {tab}")));
    }
    let view = state
        .browser
        .extension_action_view(id, params.tab.map(TabId::new));
    Ok(json!({
        "extension": view.extension.to_string(),
        "tab": params.tab,
        "badgeText": view.badge_text,
        "badgeBackgroundColor": view.badge_background_color,
        "badgeTextColor": view.badge_text_color,
        "title": view.title,
        "popup": view.popup,
        "enabled": view.enabled,
    }))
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
        ExtensionSourceError::Failed(message) => BidiError::invalid_web_extension(message),
    })
}
