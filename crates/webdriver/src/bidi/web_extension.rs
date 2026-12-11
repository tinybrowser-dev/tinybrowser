// https://w3c.github.io/webdriver-bidi/#module-webExtension

use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use browser::InstallLifetime;
use serde_json::{Value, json};

use crate::bidi::BidiState;
use crate::bidi::protocol::{BidiError, BidiResult, require_object, require_str};
use crate::core::{ExtensionSourceError, ExtensionSources};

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
        .map_err(|error| match error {
            browser::ExtensionInstallError::Download(_)
            | browser::ExtensionInstallError::DownloadBody(_)
            | browser::ExtensionInstallError::DownloadStatus(_)
            | browser::ExtensionInstallError::DownloadTooLarge(_)
            | browser::ExtensionInstallError::Persist(_) => {
                BidiError::unknown_error(error.to_string())
            }
            _ => BidiError::invalid_web_extension(error.to_string()),
        })?;
    Ok(json!({ "extension": id.to_string() }))
}

// https://w3c.github.io/webdriver-bidi/#command-webExtension-uninstall
pub(crate) fn uninstall(state: &Arc<BidiState>, params: &Value) -> BidiResult {
    let params = require_object(params, "params")?;
    let raw = require_str(params, "extension")?;
    let id = browser::ExtensionId::parse(raw)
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

enum ExtensionSource<'a> {
    Directory(&'a str),
    Archive(&'a str),
}

async fn read(
    sources: &Arc<dyn ExtensionSources>,
    source: ExtensionSource<'_>,
) -> Result<browser::ExtensionInstallSource, BidiError> {
    let result = match source {
        ExtensionSource::Directory(path) => sources.read_directory(path.to_owned()).await,
        ExtensionSource::Archive(path) => sources.read_archive(path.to_owned()).await,
    };
    result.map_err(|error| match error {
        ExtensionSourceError::Unsupported(message) => BidiError::unsupported_operation(message),
        ExtensionSourceError::Failed(message) => BidiError::invalid_web_extension(message),
    })
}
