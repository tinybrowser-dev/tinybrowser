use std::sync::Arc;

use browser::BrowserHandle;
use cdp_protocol::extensions as cdp;

use crate::core::FileReader;
use crate::core::dispatch::{DispatchError, Outcome, reply, target_id};

// https://chromedevtools.github.io/devtools-protocol/tot/Extensions/
pub(super) async fn execute(
    command: cdp::Command,
    browser: &BrowserHandle,
    files: Arc<dyn FileReader>,
) -> Outcome {
    match command {
        // https://chromedevtools.github.io/devtools-protocol/tot/Extensions/#method-loadUnpacked
        cdp::Command::LoadUnpacked(params) => {
            if params.enable_in_incognito == Some(true) {
                return Err(DispatchError::Failed(
                    "Extensions.loadUnpacked enableInIncognito is not supported by the CDP surface"
                        .to_owned(),
                ));
            }
            let source = files
                .read_unpacked_extension(params.path)
                .await
                .map_err(|error| DispatchError::Failed(format!("{error:?}")))?;
            let id = browser
                .install_extension_declared(source, browser::InstallLifetime::Session)
                .await
                .map_err(|error| DispatchError::Failed(error.to_string()))?;
            reply::<cdp::LoadUnpackedParams>(cdp::LoadUnpackedResult { id: id.to_string() })
        }
        // https://chromedevtools.github.io/devtools-protocol/tot/Extensions/#method-uninstall
        cdp::Command::Uninstall(params) => {
            browser
                .uninstall_extension(extension_id(&params.id)?)
                .map_err(|error| DispatchError::Failed(error.to_string()))?;
            reply::<cdp::UninstallParams>(cdp::UninstallResult {})
        }
        // https://chromedevtools.github.io/devtools-protocol/tot/Extensions/#method-triggerAction — a popup opens as a new page target, reported through the Target domain
        cdp::Command::TriggerAction(params) => {
            let id = extension_id(&params.id)?;
            let tab = target_id(&params.target_id)?;
            browser
                .trigger_extension_action(id, tab)
                .await
                .map_err(|error| DispatchError::Failed(error.to_string()))?;
            reply::<cdp::TriggerActionParams>(cdp::TriggerActionResult {})
        }
        // https://chromedevtools.github.io/devtools-protocol/tot/Extensions/#method-getExtensions — the engine keeps no install path, so path is empty
        cdp::Command::GetExtensions(_) => {
            let extensions = browser
                .extensions()
                .into_iter()
                .map(|extension| cdp::ExtensionInfo {
                    id: extension.id.to_string(),
                    name: extension.name,
                    version: extension.version.as_str().to_owned(),
                    path: String::new(),
                    enabled: true,
                })
                .collect();
            reply::<cdp::GetExtensionsParams>(cdp::GetExtensionsResult { extensions })
        }
        cdp::Command::GetStorageItems(params) => Err(storage_unavailable(
            browser,
            &params.id,
            params.storage_area,
        )?),
        cdp::Command::SetStorageItems(params) => Err(storage_unavailable(
            browser,
            &params.id,
            params.storage_area,
        )?),
        cdp::Command::RemoveStorageItems(params) => Err(storage_unavailable(
            browser,
            &params.id,
            params.storage_area,
        )?),
        cdp::Command::ClearStorageItems(params) => Err(storage_unavailable(
            browser,
            &params.id,
            params.storage_area,
        )?),
    }
}

// https://developer.chrome.com/docs/extensions/reference/api/storage — the extension storage areas land with #576
fn storage_unavailable(
    browser: &BrowserHandle,
    id: &str,
    area: cdp::StorageArea,
) -> Result<DispatchError, DispatchError> {
    let id = extension_id(id)?;
    if !browser.has_extension(id) {
        return Err(DispatchError::Failed(format!(
            "no extension {id} is installed"
        )));
    }
    let area = match area {
        cdp::StorageArea::Session => "session",
        cdp::StorageArea::Local => "local",
        cdp::StorageArea::Sync => "sync",
        cdp::StorageArea::Managed => "managed",
    };
    Ok(DispatchError::Failed(format!(
        "chrome.storage.{area} is not available in this build; extension storage is tracked in #576"
    )))
}

fn extension_id(raw: &str) -> Result<browser::ExtensionId, DispatchError> {
    browser::ExtensionId::parse(raw)
        .map_err(|error| DispatchError::InvalidParams(error.to_string()))
}
