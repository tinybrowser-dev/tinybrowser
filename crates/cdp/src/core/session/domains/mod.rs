use std::sync::Arc;

use cdp_protocol as protocol;

use crate::core::dispatch::{DispatchError, DispatchResult, Request, Target};
use crate::core::session::Session;

mod accessibility;
mod browser;
mod css;
mod dom;
mod emulation;
mod extensions;
mod fetch;
mod input;
mod inspector;
mod log;
mod network;
mod overlay;
mod page;
pub(super) mod runtime;
mod storage;
mod target;
mod tracing;

impl Session {
    // https://chromedevtools.github.io/devtools-protocol/
    pub(super) async fn execute(
        &mut self,
        command: protocol::Command,
        target: &Target,
        request: Request<'_>,
    ) -> Result<DispatchResult, DispatchError> {
        match command {
            protocol::Command::Accessibility(command) => {
                accessibility::execute(command, target).await
            }
            protocol::Command::Browser(command) => {
                self.browser_domain(command, target, request).await
            }
            protocol::Command::Css(command) => self.css(command, target, request).await,
            protocol::Command::Dom(command) => self.dom(command, target).await,
            protocol::Command::Emulation(command) => self.emulation(command, target).await,
            protocol::Command::Extensions(command) => {
                extensions::execute(command, &self.browser, Arc::clone(&self.files)).await
            }
            protocol::Command::Fetch(command) => self.fetch(command, target),
            protocol::Command::Input(command) => input::execute(command, target).await,
            protocol::Command::Inspector(command) => self.inspector(command, target, request).await,
            protocol::Command::Log(command) => log::execute(&command),
            protocol::Command::Network(command) => self.network(command, target, request).await,
            protocol::Command::Overlay(command) => overlay::execute(&command),
            protocol::Command::Page(command) => self.page(command, target, request).await,
            protocol::Command::Runtime(command) => self.runtime(command, target, request).await,
            protocol::Command::Storage(command) => self.storage(command, target).await,
            protocol::Command::Target(command) => self.target(command, target, request).await,
            protocol::Command::Tracing(command) => self.tracing(&command, target, request),
        }
    }
}
