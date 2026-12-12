use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, PoisonError};

use browser::ExtensionId;
use browser::FrameId;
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

type Sessions = Arc<Mutex<BTreeMap<(ExtensionId, TabId), mpsc::UnboundedSender<TaskCommand>>>>;

struct CdpDebuggerTransport {
    browser: BrowserHandle,
    sessions: Sessions,
}

enum TaskCommand {
    Send {
        request_id: u64,
        session_id: Option<String>,
        method: String,
        params: Option<Value>,
    },
    Detach {
        request_id: u64,
    },
    Close,
}

enum Step {
    Command(Option<TaskCommand>),
    Messages(Vec<String>),
    Lifecycle(Result<BrowserLifecycleEvent, tokio::sync::broadcast::error::RecvError>),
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
        {
            let sessions = self.sessions.lock().unwrap_or_else(PoisonError::into_inner);
            // https://source.chromium.org/chromium/chromium/src/+/main:chrome/browser/extensions/api/debugger/debugger_api.cc — a target carries one extension debugger client, whichever extension asks second.
            if sessions.keys().any(|(_, attached)| *attached == tab) {
                return Err(format!(
                    "Another debugger is already attached to the tab with id: {}.",
                    tab.get()
                ));
            }
        }
        let (commands, receiver) = mpsc::unbounded_channel();
        self.sessions
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(key, commands.clone());
        rt::spawn(run_session(
            self.browser.clone(),
            tab,
            extension,
            request_id,
            sink,
            receiver,
            Registration {
                sessions: Arc::clone(&self.sessions),
                key,
                sender: commands,
            },
        ));
        Ok(())
    }

    fn detach(&self, tab: TabId, extension: ExtensionId, request_id: u64) -> Result<(), String> {
        let Some(commands) = self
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
        let _ = commands.send(TaskCommand::Detach { request_id });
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
        let Some(commands) = sessions.get(&(extension, tab)) else {
            return Err(format!(
                "Debugger is not attached to the tab with id: {}.",
                tab.get()
            ));
        };
        let _ = commands.send(TaskCommand::Send {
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
                let Ok(raw) = target.id.parse::<u64>() else {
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

    fn detach_extension(&self, extension: ExtensionId) {
        let mut sessions = self.sessions.lock().unwrap_or_else(PoisonError::into_inner);
        let keys: Vec<(ExtensionId, TabId)> = sessions
            .keys()
            .filter(|(owner, _)| *owner == extension)
            .copied()
            .collect();
        for key in keys {
            if let Some(commands) = sessions.remove(&key) {
                let _ = commands.send(TaskCommand::Close);
            }
        }
    }
}

async fn run_session(
    browser: BrowserHandle,
    tab: TabId,
    extension: ExtensionId,
    attach_request_id: u64,
    sink: Arc<dyn DebuggerSink>,
    commands: mpsc::UnboundedReceiver<TaskCommand>,
    registration: Registration,
) {
    session_loop(browser, tab, extension, attach_request_id, sink, commands).await;
    let Registration {
        sessions,
        key,
        sender,
    } = registration;
    let mut sessions = sessions.lock().unwrap_or_else(PoisonError::into_inner);
    if sessions
        .get(&key)
        .is_some_and(|held| held.same_channel(&sender))
    {
        sessions.remove(&key);
    }
}

struct Registration {
    sessions: Sessions,
    key: (ExtensionId, TabId),
    sender: mpsc::UnboundedSender<TaskCommand>,
}

async fn session_loop(
    browser: BrowserHandle,
    tab: TabId,
    extension: ExtensionId,
    attach_request_id: u64,
    sink: Arc<dyn DebuggerSink>,
    mut commands: mpsc::UnboundedReceiver<TaskCommand>,
) {
    let Ok(handle) = browser.tab(tab) else {
        sink.command_result(
            attach_request_id,
            None,
            Some(format!("No tab with given id {}.", tab.get())),
        );
        return;
    };
    let url = handle
        .document_url(FrameId::MAIN)
        .await
        .unwrap_or_else(|_| "about:blank".to_owned());
    if let Err(message) = check_attachable(extension, &url) {
        sink.command_result(attach_request_id, None, Some(message));
        return;
    }
    let mut session = Session::new(browser.clone(), Some(handle), Arc::new(NoFiles));
    sink.command_result(attach_request_id, Some(json!({})), None);
    let mut lifecycle = browser.subscribe();
    let mut outstanding = BTreeSet::new();
    loop {
        let step = tokio::select! {
            command = commands.recv() => Step::Command(command),
            messages = session.wait() => Step::Messages(messages),
            event = lifecycle.recv() => Step::Lifecycle(event),
        };
        match step {
            Step::Command(None | Some(TaskCommand::Close))
            | Step::Lifecycle(Err(tokio::sync::broadcast::error::RecvError::Closed)) => {
                fail_outstanding(&sink, &mut outstanding);
                return;
            }
            Step::Command(Some(TaskCommand::Detach { request_id })) => {
                sink.command_result(request_id, Some(json!({})), None);
                fail_outstanding(&sink, &mut outstanding);
                return;
            }
            Step::Command(Some(TaskCommand::Send {
                request_id,
                session_id,
                method,
                params,
            })) => {
                let mut message = json!({"id": request_id, "method": method});
                if let Some(params) = params {
                    message["params"] = params;
                }
                if let Some(session_id) = session_id {
                    message["sessionId"] = json!(session_id);
                }
                outstanding.insert(request_id);
                let reply = session.handle(&message.to_string()).await;
                forward(&sink, &mut outstanding, reply.messages);
                if session.is_done() {
                    sink.detached(DetachReason::TargetClosed);
                    fail_outstanding(&sink, &mut outstanding);
                    return;
                }
            }
            Step::Messages(messages) => {
                forward(&sink, &mut outstanding, messages);
                if session.is_done() {
                    sink.detached(DetachReason::TargetClosed);
                    fail_outstanding(&sink, &mut outstanding);
                    return;
                }
            }
            Step::Lifecycle(Ok(BrowserLifecycleEvent::TabClosed { tab: closed, .. }))
                if closed == tab =>
            {
                sink.detached(DetachReason::TargetClosed);
                fail_outstanding(&sink, &mut outstanding);
                return;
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
        if let Some(error) = message.get("error") {
            let text = error
                .get("message")
                .and_then(Value::as_str)
                .map_or_else(|| error.to_string(), ToOwned::to_owned);
            sink.command_result(id, None, Some(text));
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

// https://source.chromium.org/chromium/chromium/src/+/main:chrome/browser/extensions/api/debugger/debugger_api.cc — about:blank, the time-out page and its own extension pages are reachable; another extension's pages and browser UI are not.
fn check_attachable(extension: ExtensionId, url: &str) -> Result<(), String> {
    if url.is_empty() || url == "about:" || url == "about:blank" {
        return Ok(());
    }
    let Ok(parsed) = url::Url::parse(url) else {
        return Err("Cannot attach to this target.".to_owned());
    };
    match parsed.scheme() {
        "chrome" | "chrome-untrusted" | "devtools" => {
            Err("Cannot access a chrome:// URL".to_owned())
        }
        "chrome-extension" => {
            let own = extension.to_string();
            if parsed.host_str() == Some(own.as_str()) {
                Ok(())
            } else {
                Err(format!(
                    "Cannot access contents of url \"{url}\". Extension manifest must request permission to access this host."
                ))
            }
        }
        _ => Ok(()),
    }
}

struct NoFiles;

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
