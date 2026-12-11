// https://websockets.spec.whatwg.org/#concept-websocket-connection

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError, Weak};
use std::time::{Duration, Instant};

use net::{WireWebSocket, WireWebSocketPayload, WireWebSocketReceived};
use tokio::sync::mpsc;
use tokio::sync::mpsc::UnboundedSender;

use crate::link::RendererHandle;
use renderer::{WebSocketEvent, WebSocketPayload};

// https://websockets.spec.whatwg.org/#websocket-opening-handshake — UA-defined: the cap bounds one message's memory before it becomes a renderer event.
pub(crate) const MAX_MESSAGE_BYTES: u64 = 64 * 1024 * 1024;

// https://websockets.spec.whatwg.org/#close-handshake — UA-defined: after this long waiting for the peer's Close frame the client drops the connection, which reports close code 1006.
const CLOSE_TIMEOUT: Duration = Duration::from_secs(30);

pub(crate) enum SocketCommand {
    Send(WebSocketPayload),
    // https://websockets.spec.whatwg.org/#dom-websocket-close
    Close { code: u16, reason: String },
}

// https://websockets.spec.whatwg.org/#concept-websocket-connection — every socket belongs to one renderer assignment, so releasing the assignment drops every command sender and ends the drivers.
#[derive(Default)]
pub(crate) struct WebSocketRegistry {
    sockets: Mutex<HashMap<renderer::WebSocketId, UnboundedSender<SocketCommand>>>,
}

impl WebSocketRegistry {
    pub(crate) fn insert(
        &self,
        id: renderer::WebSocketId,
        sender: UnboundedSender<SocketCommand>,
    ) -> bool {
        let mut sockets = self.sockets.lock().unwrap_or_else(PoisonError::into_inner);
        match sockets.entry(id) {
            std::collections::hash_map::Entry::Occupied(_) => false,
            std::collections::hash_map::Entry::Vacant(slot) => {
                slot.insert(sender);
                true
            }
        }
    }

    pub(crate) fn remove(&self, id: renderer::WebSocketId) -> bool {
        self.sockets
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&id)
            .is_some()
    }

    pub(crate) fn send(&self, id: renderer::WebSocketId, command: SocketCommand) -> bool {
        let sockets = self.sockets.lock().unwrap_or_else(PoisonError::into_inner);
        sockets
            .get(&id)
            .is_some_and(|sender| sender.send(command).is_ok())
    }
}

// https://websockets.spec.whatwg.org/#feedback-from-the-protocol
pub(crate) async fn drive(
    process: std::sync::Arc<RendererHandle>,
    assignment: crate::wire::RendererAssignmentId,
    target: renderer::WebSocketTarget,
    id: renderer::WebSocketId,
    mut socket: WireWebSocket,
    mut commands: mpsc::UnboundedReceiver<SocketCommand>,
    registry: Weak<WebSocketRegistry>,
) {
    notify(
        &process,
        assignment,
        target,
        id,
        WebSocketEvent::Open {
            protocol: socket.protocol.clone(),
            extensions: socket.extensions.clone(),
        },
    )
    .await;
    let mut closing: Option<Instant> = None;
    loop {
        let deadline = closing.map(|start| start + CLOSE_TIMEOUT);
        tokio::select! {
            biased;
            command = commands.recv() => match command {
                Some(SocketCommand::Send(payload)) => {
                    if closing.is_some() {
                        continue;
                    }
                    let bytes = payload_bytes(&payload);
                    if socket.send(wire_payload(&payload)).await.is_err() {
                        notify_failure(&process, assignment, target, id).await;
                        break;
                    }
                    notify(&process, assignment, target, id, WebSocketEvent::Sent { bytes }).await;
                }
                Some(SocketCommand::Close { code, reason }) => {
                    if closing.is_none() {
                        closing = Some(Instant::now());
                        socket.close(code, &reason).await;
                    }
                }
                None => {
                    socket.close(1001, "").await;
                    break;
                }
            },
            received = socket.next() => match received {
                Some(Ok(WireWebSocketReceived::Message(payload))) => {
                    notify(
                        &process,
                        assignment,
                        target,
                        id,
                        WebSocketEvent::Message(match payload {
                            WireWebSocketPayload::Text(text) => WebSocketPayload::Text(text),
                            WireWebSocketPayload::Binary(bytes) => WebSocketPayload::Binary(bytes),
                        }),
                    )
                    .await;
                }
                Some(Ok(WireWebSocketReceived::Close { code, reason, clean })) => {
                    notify(
                        &process,
                        assignment,
                        target,
                        id,
                        WebSocketEvent::Close { code, reason, clean },
                    )
                    .await;
                    break;
                }
                Some(Err(_)) | None => {
                    notify_failure(&process, assignment, target, id).await;
                    break;
                }
            },
            () = wait(deadline) => {
                notify_failure(&process, assignment, target, id).await;
                break;
            }
        }
    }
    if let Some(registry) = registry.upgrade() {
        let _removed = registry.remove(id);
    }
}

async fn notify(
    process: &RendererHandle,
    assignment: crate::wire::RendererAssignmentId,
    target: renderer::WebSocketTarget,
    id: renderer::WebSocketId,
    event: WebSocketEvent,
) {
    let _sent = process
        .notify(crate::wire::HostNotice::WebSocketEvent {
            assignment,
            target,
            id,
            event,
        })
        .await;
}

async fn notify_failure(
    process: &RendererHandle,
    assignment: crate::wire::RendererAssignmentId,
    target: renderer::WebSocketTarget,
    id: renderer::WebSocketId,
) {
    notify(process, assignment, target, id, WebSocketEvent::Fail).await;
    notify(
        process,
        assignment,
        target,
        id,
        WebSocketEvent::Close {
            code: 1006,
            reason: String::new(),
            clean: false,
        },
    )
    .await;
}

async fn wait(deadline: Option<Instant>) {
    match deadline {
        Some(deadline) => rt::sleep_until(deadline).await,
        None => std::future::pending().await,
    }
}

fn wire_payload(payload: &WebSocketPayload) -> WireWebSocketPayload {
    match payload {
        WebSocketPayload::Text(text) => WireWebSocketPayload::Text(text.clone()),
        WebSocketPayload::Binary(bytes) => WireWebSocketPayload::Binary(bytes.clone()),
    }
}

// https://websockets.spec.whatwg.org/#dom-websocket-bufferedamount
fn payload_bytes(payload: &WebSocketPayload) -> u64 {
    match payload {
        WebSocketPayload::Text(text) => u64::try_from(text.len()).unwrap_or(u64::MAX),
        WebSocketPayload::Binary(bytes) => u64::try_from(bytes.len()).unwrap_or(u64::MAX),
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_routes_only_live_ids() {
        let registry = WebSocketRegistry::default();
        let (sender, mut receiver) = mpsc::unbounded_channel();
        assert!(registry.insert(renderer::WebSocketId(1), sender));
        assert!(!registry.insert(renderer::WebSocketId(1), mpsc::unbounded_channel().0));
        assert!(registry.send(
            renderer::WebSocketId(1),
            SocketCommand::Send(WebSocketPayload::Text("hi".to_owned()))
        ));
        assert!(matches!(receiver.try_recv(), Ok(SocketCommand::Send(_))));
        assert!(registry.remove(renderer::WebSocketId(1)));
        assert!(!registry.send(
            renderer::WebSocketId(1),
            SocketCommand::Close {
                code: 1000,
                reason: String::new(),
            }
        ));
    }

    #[test]
    fn buffered_amount_counts_utf8_bytes() {
        assert_eq!(payload_bytes(&WebSocketPayload::Text("hé".to_owned())), 3);
        assert_eq!(payload_bytes(&WebSocketPayload::Binary(vec![0; 7])), 7);
    }
}
