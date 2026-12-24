use cdp_protocol::browser as cdp;

use crate::core::dispatch::{DispatchError, Request, reply};
use crate::core::session::browser_target::{BrowserReply, BrowserTarget};

impl BrowserTarget {
    pub(super) async fn browser_domain(
        &mut self,
        command: cdp::Command,
        request: &Request,
    ) -> Result<BrowserReply, DispatchError> {
        let outcome = match command {
            // https://chromedevtools.github.io/devtools-protocol/tot/Browser/#method-getVersion
            cdp::Command::GetVersion(_) => reply::<cdp::GetVersionParams>(cdp::GetVersionResult {
                protocol_version: "1.3".to_owned(),
                product: self
                    .connection
                    .browser
                    .identity()
                    .as_identity()
                    .product
                    .clone(),
                revision: "0".to_owned(),
                user_agent: self
                    .connection
                    .browser
                    .identity()
                    .user_agent()
                    .as_str()
                    .to_owned(),
                js_version: "QuickJS".to_owned(),
            }),
            // https://chromedevtools.github.io/devtools-protocol/tot/Browser/#method-close
            cdp::Command::Close(_) => {
                self.close_browser().await?;
                return reply::<cdp::CloseParams>(cdp::CloseResult {})
                    .map(BrowserReply::BrowserClosed);
            }
            // https://chromedevtools.github.io/devtools-protocol/tot/Browser/#method-cancelDownload
            cdp::Command::CancelDownload(params) => {
                let download = browser::DownloadId::parse(&params.guid).ok_or_else(|| {
                    DispatchError::InvalidParams("guid is not a download id".to_owned())
                })?;
                self.connection
                    .browser
                    .cancel_download(download)
                    .map_err(|error| DispatchError::InvalidParams(error.to_string()))?;
                reply::<cdp::CancelDownloadParams>(cdp::CancelDownloadResult {})
            }
            // https://chromedevtools.github.io/devtools-protocol/tot/Browser/#method-setDownloadBehavior
            cdp::Command::SetDownloadBehavior(params) => {
                let target = match params.browser_context_id {
                    Some(id) => {
                        let context = browser::UserContextId::parse(id.0).ok_or_else(|| {
                            DispatchError::InvalidParams(
                                "browserContextId must not be empty".to_owned(),
                            )
                        })?;
                        browser::Target::UserContext(context)
                    }
                    None => browser::Target::Global,
                };
                let behavior = match params.behavior {
                    cdp::SetDownloadBehaviorBehavior::Deny => {
                        Some(browser::DownloadBehavior::Denied)
                    }
                    allowed @ (cdp::SetDownloadBehaviorBehavior::Allow
                    | cdp::SetDownloadBehaviorBehavior::AllowAndName) => {
                        let path = params.download_path.ok_or_else(|| {
                            DispatchError::InvalidParams(
                                "downloadPath is required when behavior is allow or allowAndName"
                                    .to_owned(),
                            )
                        })?;
                        Some(browser::DownloadBehavior::Allowed {
                            destination_folder: std::path::PathBuf::from(path),
                            naming: if allowed == cdp::SetDownloadBehaviorBehavior::AllowAndName {
                                browser::DownloadNaming::DownloadId
                            } else {
                                browser::DownloadNaming::SuggestedFilename
                            },
                        })
                    }
                    cdp::SetDownloadBehaviorBehavior::Default => None,
                };
                self.connection
                    .browser
                    .set_download_behavior(target, behavior)
                    .map_err(|error| DispatchError::Failed(error.to_string()))?;
                self.set_download_events(request.session(), params.events_enabled == Some(true));
                reply::<cdp::SetDownloadBehaviorParams>(cdp::SetDownloadBehaviorResult {})
            }
        };
        outcome.map(BrowserReply::Immediate)
    }
}
