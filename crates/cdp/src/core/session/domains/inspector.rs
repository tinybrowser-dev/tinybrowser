use cdp_protocol::inspector as cdp;

use crate::core::dispatch::{DispatchError, Outcome, reply};
use crate::core::session::PageSession;

impl PageSession {
    pub(super) async fn inspector(&self, command: cdp::Command) -> Outcome {
        match command {
            cdp::Command::Enable(_) => {
                self.inspector_enable().await?;
                reply::<cdp::EnableParams>(cdp::EnableResult {})
            }
            // https://chromedevtools.github.io/devtools-protocol/tot/Inspector/#method-disable — Chromium keeps reporting crashes after Inspector.disable.
            cdp::Command::Disable(_) => reply::<cdp::DisableParams>(cdp::DisableResult {}),
        }
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Inspector/#method-enable — a session attached after the crash learns about it here, once.
    async fn inspector_enable(&self) -> Result<(), DispatchError> {
        if self
            .tab
            .is_crashed()
            .await
            .map_err(|error| DispatchError::Failed(error.to_string()))?
        {
            self.state().report_crash();
        }
        Ok(())
    }
}
