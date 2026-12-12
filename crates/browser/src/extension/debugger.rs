use std::sync::Arc;

use ::extensions::{Debuggee, DetachReason, ExtensionApiEvent, ExtensionId, StructuredValue};
use serde_json::Value;

use super::api::ExtensionApi;
use crate::actor::TabId;

// https://developer.chrome.com/docs/extensions/reference/api/debugger — the browser owns the extension-facing session; the transport owns the protocol connection below it.
pub trait DebuggerTransport: Send + Sync {
    fn attach(
        &self,
        tab: TabId,
        extension: ExtensionId,
        request_id: u64,
        sink: Arc<dyn DebuggerSink>,
    ) -> Result<(), String>;
    fn detach(&self, tab: TabId, extension: ExtensionId, request_id: u64) -> Result<(), String>;
    fn send(
        &self,
        tab: TabId,
        extension: ExtensionId,
        request_id: u64,
        session_id: Option<&str>,
        method: &str,
        params: Option<&Value>,
    ) -> Result<(), String>;
    fn targets(&self, request_id: u64, sink: Arc<dyn DebuggerSink>);
    fn detach_extension(&self, extension: ExtensionId);
}

// https://developer.chrome.com/docs/extensions/reference/api/debugger#event-onEvent — a transport reports protocol messages and their replies without naming an extension.
pub trait DebuggerSink: Send + Sync {
    fn debugger_event(&self, method: &str, params: Option<Value>, session_id: Option<&str>);
    fn command_result(&self, request_id: u64, result: Option<Value>, error: Option<String>);
    fn detached(&self, reason: DetachReason);
}

pub(crate) struct ExtensionDebuggerSink {
    api: Arc<ExtensionApi>,
    extension: ExtensionId,
    target: Debuggee,
}

impl ExtensionDebuggerSink {
    pub(crate) fn new(api: Arc<ExtensionApi>, extension: ExtensionId, target: Debuggee) -> Self {
        Self {
            api,
            extension,
            target,
        }
    }
}

impl DebuggerSink for ExtensionDebuggerSink {
    fn debugger_event(&self, method: &str, params: Option<Value>, session_id: Option<&str>) {
        let event = ExtensionApiEvent::Debugger(::extensions::DebuggerApiEvent::Event {
            target: self.target.clone(),
            session_id: session_id.map(ToOwned::to_owned),
            method: method.to_owned(),
            params: params.map(|params| StructuredValue::from_json(&params)),
        });
        let _delivered = self.api.broadcast(self.extension, None, &event);
    }

    fn command_result(&self, request_id: u64, result: Option<Value>, error: Option<String>) {
        let event = ExtensionApiEvent::Debugger(::extensions::DebuggerApiEvent::CommandResult {
            request_id,
            result: result.map(|result| StructuredValue::from_json(&result)),
            error,
        });
        let _delivered = self.api.broadcast(self.extension, None, &event);
    }

    fn detached(&self, reason: DetachReason) {
        let event = ExtensionApiEvent::Debugger(::extensions::DebuggerApiEvent::Detach {
            target: self.target.clone(),
            reason,
        });
        let _delivered = self.api.broadcast(self.extension, None, &event);
    }
}
