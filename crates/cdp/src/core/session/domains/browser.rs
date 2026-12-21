use cdp_protocol::browser as cdp;

use crate::core::dispatch::{DispatchError, DispatchResult, Target, reply};
use crate::core::session::Session;

impl Session {
    pub(super) async fn browser_domain(
        &mut self,
        command: cdp::Command,
        target: &Target,
    ) -> Result<DispatchResult, DispatchError> {
        target.browser()?;
        match command {
            // https://chromedevtools.github.io/devtools-protocol/tot/Browser/#method-getVersion
            cdp::Command::GetVersion(_) => reply::<cdp::GetVersionParams>(cdp::GetVersionResult {
                protocol_version: "1.3".to_owned(),
                product: self.browser.identity().as_identity().product.clone(),
                revision: "0".to_owned(),
                user_agent: self.browser.identity().user_agent().as_str().to_owned(),
                js_version: "QuickJS".to_owned(),
            }),
            // https://chromedevtools.github.io/devtools-protocol/tot/Browser/#method-close
            cdp::Command::Close(_) => {
                let result = self.browser.close().await;
                self.screencast.clear();
                self.sessions.clear();
                self.stop_subscriptions();
                self.tab = None;
                result.map_err(|error| DispatchError::Failed(error.to_string()))?;
                reply::<cdp::CloseParams>(cdp::CloseResult {})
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
                    cdp::SetDownloadBehaviorBehavior::Allow
                    | cdp::SetDownloadBehaviorBehavior::AllowAndName => {
                        let path = params.download_path.ok_or_else(|| {
                            DispatchError::InvalidParams(
                                "downloadPath is required when behavior is allow or allowAndName"
                                    .to_owned(),
                            )
                        })?;
                        Some(browser::DownloadBehavior::Allowed {
                            destination_folder: std::path::PathBuf::from(path),
                        })
                    }
                    cdp::SetDownloadBehaviorBehavior::Default => None,
                };
                self.browser
                    .set_download_behavior(target, behavior)
                    .map_err(|error| DispatchError::Failed(error.to_string()))?;
                reply::<cdp::SetDownloadBehaviorParams>(cdp::SetDownloadBehaviorResult {})
            }
        }
    }
}
