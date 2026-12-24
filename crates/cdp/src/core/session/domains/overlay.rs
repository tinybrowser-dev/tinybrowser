use cdp_protocol::overlay as cdp;

use crate::core::dispatch::{Outcome, reply};

// https://chromedevtools.github.io/devtools-protocol/tot/Overlay/#method-enable — the domain has no events to start
pub(super) fn execute(command: &cdp::Command) -> Outcome {
    match command {
        cdp::Command::Enable(_) => reply::<cdp::EnableParams>(cdp::EnableResult {}),
        cdp::Command::Disable(_) => reply::<cdp::DisableParams>(cdp::DisableResult {}),
    }
}
