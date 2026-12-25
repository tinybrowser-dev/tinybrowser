use std::sync::Arc;

use cdp_protocol as protocol;

use crate::core::dispatch::{DispatchError, DispatchResult, Request, Target, reply};
use crate::core::session::PageSession;
use crate::core::session::browser_target::{BrowserReply, BrowserTarget};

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

pub(super) use page::stop_screencast;

impl PageSession {
    // https://chromedevtools.github.io/devtools-protocol/
    pub(super) async fn execute(
        &self,
        command: protocol::Command,
    ) -> Result<DispatchResult, DispatchError> {
        let tab = &self.tab;
        let browser = &self.connection.browser;
        let result = match command {
            protocol::Command::Page(command) => return self.page(command).await,
            protocol::Command::Runtime(command) => return self.runtime(command).await,
            protocol::Command::Accessibility(command) => accessibility::execute(command, tab).await,
            protocol::Command::Css(command) => self.css(command).await,
            protocol::Command::Dom(command) => self.dom(command).await,
            protocol::Command::Emulation(command) => self.emulation(command).await,
            protocol::Command::Extensions(command) => {
                extensions::execute(command, browser, Arc::clone(&self.connection.files)).await
            }
            protocol::Command::Fetch(command) => self.fetch(command),
            protocol::Command::Input(command) => input::execute(command, tab).await,
            protocol::Command::Inspector(command) => self.inspector(command).await,
            protocol::Command::Log(command) => log::execute(&command),
            protocol::Command::Network(command) => self.network(command).await,
            protocol::Command::Overlay(command) => overlay::execute(&command),
            protocol::Command::Storage(command) => {
                storage::execute(command, browser, &Target::Page(tab.clone())).await
            }
            protocol::Command::Tracing(command) => self.tracing(&command),
            // https://source.chromium.org/chromium/chromium/src/+/main:content/browser/devtools/devtools_session.cc — the session routes both domains to the browser target.
            protocol::Command::Browser(_) | protocol::Command::Target(_) => {
                Err(DispatchError::MethodNotFound)
            }
        };
        result.map(DispatchResult::Immediate)
    }
}

impl BrowserTarget {
    // https://chromedevtools.github.io/devtools-protocol/tot/Target/#type-TargetInfo — a target type without the command's domain answers as if the method did not exist
    pub(super) async fn execute(
        &mut self,
        command: protocol::Command,
        target: &Target,
        request: &Request,
    ) -> Result<BrowserReply, DispatchError> {
        let outcome = match command {
            protocol::Command::Browser(command) => {
                target.browser()?;
                return self.browser_domain(command, request).await;
            }
            protocol::Command::Target(command) => {
                return self.target_domain(command, target, request).await;
            }
            protocol::Command::Emulation(
                protocol::emulation::Command::SetFocusEmulationEnabled(_),
            ) => reply::<protocol::emulation::SetFocusEmulationEnabledParams>(
                protocol::emulation::SetFocusEmulationEnabledResult {},
            ),
            protocol::Command::Extensions(command) => {
                let files = Arc::clone(&self.connection.files);
                extensions::execute(command, &self.connection.browser, files).await
            }
            protocol::Command::Log(command) => log::execute(&command),
            protocol::Command::Network(command) => {
                network::execute(command, &self.connection.browser, target).await
            }
            protocol::Command::Overlay(command) => overlay::execute(&command),
            protocol::Command::Storage(command) => {
                storage::execute(command, &self.connection.browser, target).await
            }
            protocol::Command::Accessibility(_)
            | protocol::Command::Css(_)
            | protocol::Command::Dom(_)
            | protocol::Command::Emulation(_)
            | protocol::Command::Fetch(_)
            | protocol::Command::Input(_)
            | protocol::Command::Inspector(_)
            | protocol::Command::Page(_)
            | protocol::Command::Runtime(_)
            | protocol::Command::Tracing(_) => Err(DispatchError::MethodNotFound),
        };
        outcome.map(BrowserReply::Immediate)
    }
}
