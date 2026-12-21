use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, PoisonError};

use browser::ExtensionId;
use browser::{
    BrowserHandle, BrowserLifecycleEvent, DebuggerSink, DebuggerTransport, DetachReason, TabId,
};
use serde_json::{Value, json};
use tokio::sync::mpsc;

use crate::core::files::{FileReadError, FileReader};
use crate::{Session, page_targets};

// https://developer.chrome.com/docs/extensions/reference/api/debugger — the extension-facing session is one CDP client session on one tab; the browser supplies no filesystem to it.
#[must_use]
pub fn debugger_transport(browser: BrowserHandle) -> Arc<dyn DebuggerTransport> {
    Arc::new(CdpDebuggerTransport {
        browser,
        sessions: Arc::new(Mutex::new(BTreeMap::new())),
    })
}

type Sessions = Arc<Mutex<BTreeMap<(ExtensionId, TabId), SessionChannels>>>;

struct CdpDebuggerTransport {
    browser: BrowserHandle,
    sessions: Sessions,
}

// https://source.chromium.org/chromium/chromium/src/+/main:chrome/browser/extensions/api/debugger/debugger_api.cc — a detach ends the client ahead of the commands still queued for it; RespondDetachedToPendingRequests fails them.
struct SessionChannels {
    control: mpsc::UnboundedSender<Control>,
    commands: mpsc::UnboundedSender<Command>,
}

enum Control {
    Detach { request_id: u64 },
    Revoke { reason: DetachReason },
    Close,
}

struct Command {
    request_id: u64,
    session_id: Option<String>,
    method: String,
    params: Option<Value>,
}

enum Step {
    Control(Option<Control>),
    Command(Option<Command>),
    Messages(Vec<String>),
    Lifecycle(Result<BrowserLifecycleEvent, tokio::sync::broadcast::error::RecvError>),
    Closed,
}

impl DebuggerTransport for CdpDebuggerTransport {
    fn attach(
        &self,
        tab: TabId,
        extension: ExtensionId,
        request_id: u64,
        sink: Arc<dyn DebuggerSink>,
    ) -> Result<(), String> {
        let key = (extension, tab);
        let (control, control_receiver) = mpsc::unbounded_channel();
        let (commands, command_receiver) = mpsc::unbounded_channel();
        {
            let mut sessions = self.sessions.lock().unwrap_or_else(PoisonError::into_inner);
            // https://source.chromium.org/chromium/chromium/src/+/main:chrome/browser/extensions/api/debugger/debugger_api.cc — a target carries one extension debugger client, whichever extension asks second.
            if sessions.keys().any(|(_, attached)| *attached == tab) {
                return Err(format!(
                    "Another debugger is already attached to the tab with id: {}.",
                    tab.get()
                ));
            }
            sessions.insert(
                key,
                SessionChannels {
                    control,
                    commands: commands.clone(),
                },
            );
        }
        rt::spawn(run_session(
            self.browser.clone(),
            tab,
            request_id,
            sink,
            Receivers {
                control: control_receiver,
                commands: command_receiver,
            },
            Registration {
                sessions: Arc::clone(&self.sessions),
                key,
                sender: commands,
            },
        ));
        Ok(())
    }

    fn detach(&self, tab: TabId, extension: ExtensionId, request_id: u64) -> Result<(), String> {
        let Some(channels) = self
            .sessions
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&(extension, tab))
        else {
            return Err(format!(
                "Debugger is not attached to the tab with id: {}.",
                tab.get()
            ));
        };
        let _ = channels.control.send(Control::Detach { request_id });
        Ok(())
    }

    fn send(
        &self,
        tab: TabId,
        extension: ExtensionId,
        request_id: u64,
        session_id: Option<&str>,
        method: &str,
        params: Option<&Value>,
    ) -> Result<(), String> {
        let sessions = self.sessions.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(channels) = sessions.get(&(extension, tab)) else {
            return Err(format!(
                "Debugger is not attached to the tab with id: {}.",
                tab.get()
            ));
        };
        let _ = channels.commands.send(Command {
            request_id,
            session_id: session_id.map(ToOwned::to_owned),
            method: method.to_owned(),
            params: params.cloned(),
        });
        Ok(())
    }

    fn targets(&self, request_id: u64, sink: Arc<dyn DebuggerSink>) {
        let browser = self.browser.clone();
        let attached: BTreeSet<TabId> = self
            .sessions
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .keys()
            .map(|(_, tab)| *tab)
            .collect();
        rt::spawn(async move {
            let mut targets = Vec::new();
            for target in page_targets(&browser).await {
                if target.target_type != "page" {
                    continue;
                }
                let Ok(raw) = target.id.parse::<u32>() else {
                    continue;
                };
                let tab = TabId::new(raw);
                targets.push(json!({
                    "type": "page",
                    "id": target.id,
                    "tabId": raw,
                    "attached": attached.contains(&tab),
                    "title": target.title,
                    "url": target.url,
                }));
            }
            sink.command_result(request_id, Some(Value::Array(targets)), None);
        });
    }

    fn attached_client(&self, tab: TabId) -> Option<ExtensionId> {
        self.sessions
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .keys()
            .find(|(_, attached)| *attached == tab)
            .map(|(extension, _)| *extension)
    }

    fn force_detach(&self, tab: TabId, extension: ExtensionId, reason: DetachReason) {
        let removed = self
            .sessions
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&(extension, tab));
        if let Some(channels) = removed {
            let _ = channels.control.send(Control::Revoke { reason });
        }
    }

    fn detach_extension(&self, extension: ExtensionId) {
        let mut sessions = self.sessions.lock().unwrap_or_else(PoisonError::into_inner);
        let keys: Vec<(ExtensionId, TabId)> = sessions
            .keys()
            .filter(|(owner, _)| *owner == extension)
            .copied()
            .collect();
        for key in keys {
            if let Some(channels) = sessions.remove(&key) {
                let _ = channels.control.send(Control::Close);
            }
        }
    }
}

struct Receivers {
    control: mpsc::UnboundedReceiver<Control>,
    commands: mpsc::UnboundedReceiver<Command>,
}

async fn run_session(
    browser: BrowserHandle,
    tab: TabId,
    attach_request_id: u64,
    sink: Arc<dyn DebuggerSink>,
    receivers: Receivers,
    registration: Registration,
) {
    let Receivers {
        control,
        mut commands,
    } = receivers;
    let mut outstanding = BTreeSet::new();
    let ending = session_loop(
        browser,
        tab,
        attach_request_id,
        &sink,
        control,
        &mut commands,
        &mut outstanding,
    )
    .await;
    commands.close();
    while let Ok(command) = commands.try_recv() {
        outstanding.insert(command.request_id);
    }
    fail_outstanding(&sink, &mut outstanding);
    match ending {
        Ending::DetachReply { request_id } => {
            sink.command_result(
                request_id,
                Some(Value::Object(serde_json::Map::new())),
                None,
            );
        }
        Ending::DetachEvent { reason } => sink.detached(reason),
        Ending::Closed => {}
    }
    let Registration {
        sessions,
        key,
        sender,
    } = registration;
    let mut sessions = sessions.lock().unwrap_or_else(PoisonError::into_inner);
    if sessions
        .get(&key)
        .is_some_and(|held| held.commands.same_channel(&sender))
    {
        sessions.remove(&key);
    }
}

// https://source.chromium.org/chromium/chromium/src/+/main:chrome/browser/extensions/api/debugger/debugger_api.cc — AgentHostClosed and DebuggerDetachFunction answer the pending requests before the detach event or the detach reply.
enum Ending {
    DetachReply { request_id: u64 },
    DetachEvent { reason: DetachReason },
    Closed,
}

struct Registration {
    sessions: Sessions,
    key: (ExtensionId, TabId),
    sender: mpsc::UnboundedSender<Command>,
}

async fn session_loop(
    browser: BrowserHandle,
    tab: TabId,
    attach_request_id: u64,
    sink: &Arc<dyn DebuggerSink>,
    mut control: mpsc::UnboundedReceiver<Control>,
    commands: &mut mpsc::UnboundedReceiver<Command>,
    outstanding: &mut BTreeSet<u64>,
) -> Ending {
    let Ok(handle) = browser.tab(tab) else {
        sink.command_result(
            attach_request_id,
            None,
            Some(format!("No tab with given id {}.", tab.get())),
        );
        return Ending::Closed;
    };
    let mut session = Session::new(browser.clone(), Some(handle), Arc::new(NoFiles));
    sink.command_result(
        attach_request_id,
        Some(Value::Object(serde_json::Map::new())),
        None,
    );
    let mut lifecycle = browser.subscribe();
    loop {
        let step = tokio::select! {
            biased;
            control = control.recv() => Step::Control(control),
            command = commands.recv() => Step::Command(command),
            messages = session.wait() => Step::Messages(messages),
            event = lifecycle.recv() => Step::Lifecycle(event),
            () = browser.wait_closed() => Step::Closed,
        };
        match step {
            Step::Control(None | Some(Control::Close))
            | Step::Command(None)
            | Step::Closed
            | Step::Lifecycle(Err(tokio::sync::broadcast::error::RecvError::Closed)) => {
                return Ending::Closed;
            }
            Step::Control(Some(Control::Detach { request_id })) => {
                return Ending::DetachReply { request_id };
            }
            Step::Control(Some(Control::Revoke { reason })) => {
                return Ending::DetachEvent { reason };
            }
            Step::Command(Some(Command {
                request_id,
                session_id,
                method,
                params,
            })) => {
                let message = cdp_protocol::CommandMessage {
                    id: Value::from(request_id),
                    method,
                    params,
                    session_id,
                };
                outstanding.insert(request_id);
                let text = match serde_json::to_string(&cdp_protocol::ToValue::to_value(&message)) {
                    Ok(text) => text,
                    Err(error) => {
                        logging::error!(target: "cdp", "command failed to serialize: {error}");
                        String::new()
                    }
                };
                let reply = session.handle(&text).await;
                forward(sink, outstanding, reply.messages);
                if session.is_done() {
                    return Ending::DetachEvent {
                        reason: DetachReason::TargetClosed,
                    };
                }
            }
            Step::Messages(messages) => {
                forward(sink, outstanding, messages);
                if session.is_done() {
                    return Ending::DetachEvent {
                        reason: DetachReason::TargetClosed,
                    };
                }
            }
            Step::Lifecycle(Ok(BrowserLifecycleEvent::TabClosed { tab: closed, .. }))
                if closed == tab =>
            {
                return Ending::DetachEvent {
                    reason: DetachReason::TargetClosed,
                };
            }
            Step::Lifecycle(Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_))) => {}
        }
    }
}

fn forward(sink: &Arc<dyn DebuggerSink>, outstanding: &mut BTreeSet<u64>, messages: Vec<String>) {
    for message in messages {
        let Ok(message) = serde_json::from_str::<Value>(&message) else {
            continue;
        };
        if let Some(method) = message.get("method").and_then(Value::as_str) {
            let params = message.get("params").cloned();
            let session_id = message.get("sessionId").and_then(Value::as_str);
            sink.debugger_event(method, params, session_id);
            continue;
        }
        let Some(id) = message.get("id").and_then(Value::as_u64) else {
            continue;
        };
        outstanding.remove(&id);
        // https://source.chromium.org/chromium/chromium/src/+/main:chrome/browser/extensions/api/debugger/debugger_api.cc — DebuggerSendCommandFunction::SendResponseBody reports the whole error object as JSON.
        if let Some(error) = message.get("error") {
            sink.command_result(id, None, Some(error.to_string()));
        } else {
            let result = message.get("result").cloned();
            sink.command_result(id, result, None);
        }
    }
}

fn fail_outstanding(sink: &Arc<dyn DebuggerSink>, outstanding: &mut BTreeSet<u64>) {
    for id in std::mem::take(outstanding) {
        sink.command_result(
            id,
            None,
            Some("Detached while handling command.".to_owned()),
        );
    }
}

pub(crate) struct NoFiles;

impl FileReader for NoFiles {
    fn read_files(
        &self,
        _paths: Vec<String>,
    ) -> crate::core::files::BoxFuture<'_, Result<Vec<Value>, FileReadError>> {
        Box::pin(async { Err(FileReadError::Invalid("no filesystem".to_owned())) })
    }

    fn read_unpacked_extension(
        &self,
        _path: String,
    ) -> crate::core::files::BoxFuture<'_, Result<browser::ExtensionInstallSource, FileReadError>>
    {
        Box::pin(async { Err(FileReadError::Invalid("no filesystem".to_owned())) })
    }
}
