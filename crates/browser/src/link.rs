use rt::SyncMutex;
use std::collections::HashMap;
use std::fmt;
use std::future::Future;
use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use crate::SHUTDOWN_TIMEOUT;
use crate::actor::TabId;
use crate::assignment::{Assignment, AssignmentRegistry};
use crate::broadcast::{BroadcastMessage, ContextEvent, EventSubscription, StorageBroadcast};
use crate::browser::TabRegistry;
use crate::carrier::{FRAME_CAPACITY, RendererCarrier};
use crate::context::{PartitionServices, UserContextId};
use crate::exchange::{self, Frame, Queue, RequestId, ServerInput};
use crate::extension::{
    ExtensionApiReplyExt, ExtensionCaller, ExtensionContextKind, TabsService, WindowsService,
    extension_url, validate_world_id,
};
use crate::manager::RendererId;
use crate::renderer_session::{BrowserToRenderer, RendererToBrowser, SyncServiceHost};
use crate::script_cache::ScriptCache;
use crate::site::Site;
use crate::storage::SessionStorage;
use crate::window::WindowId;
use crate::wire::{
    BrowserCall, BrowsingContextCall, FromRenderer, HostNotice, MessagingCall, NetworkCall,
    RendererAssignmentId, RendererCall, RendererNotice, RendererReply, RendererRequest,
    ReplyMismatch, ReplyPayload, ResponseStart, ScriptCacheCall, ServiceCall, ServicePayload,
    ServiceWorkerCall, ServiceWorkerNotice, ServiceWorkerTarget, StorageCall, WebSocketCall,
    command,
    service::{
        ContentScripts, Extension, browsing, messaging, network, script_cache, storage, websocket,
        worker,
    },
};
use ::extensions::{
    ActionApiCall, CssInjection, ExtensionApiCall, ExtensionApiReply, ExtensionContext,
    InjectionResult, InjectionTarget, OffscreenApiCall, RuntimeApiCall, ScriptInjection,
    ScriptingApiCall, StructuredValue, StyleOrigin, UserScriptInjection, UserScriptsApiCall, World,
    user_script_world_name,
};
use renderer::{
    ExecutionTarget, FrameId, Mount, RendererEvent, StorageChange, StorageKey, StorageKind,
    TabError,
};
use rt::JoinHandle;
use rt::timeout;
use tokio::sync::{oneshot, watch};
use url::Url;

pub(crate) mod embedded;
mod navigation;

pub const DEFAULT_RENDERER_REQUEST_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RendererCallPolicy {
    request_timeout: Duration,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ZeroRendererRequestTimeout;

impl fmt::Display for ZeroRendererRequestTimeout {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("expected a positive number of milliseconds")
    }
}

impl std::error::Error for ZeroRendererRequestTimeout {}

impl RendererCallPolicy {
    pub fn with_request_timeout_millis(millis: u64) -> Result<Self, ZeroRendererRequestTimeout> {
        if millis == 0 {
            return Err(ZeroRendererRequestTimeout);
        }
        Ok(Self {
            request_timeout: Duration::from_millis(millis),
        })
    }

    #[must_use]
    pub const fn request_timeout(&self) -> Duration {
        self.request_timeout
    }
}

impl Default for RendererCallPolicy {
    fn default() -> Self {
        Self {
            request_timeout: DEFAULT_RENDERER_REQUEST_TIMEOUT,
        }
    }
}

const MAX_RENDERER_STREAM_BYTES: usize = 64 * 1024 * 1024;

const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);

// https://html.spec.whatwg.org/multipage/nav-history-apis.html#window-open-steps — a window open from an embedded renderer runs on that renderer's own thread, so it has its own bound: a call that outlives it is a stalled browser or a shutdown, never progress.
const SYNC_HOST_CALL_TIMEOUT: Duration = Duration::from_secs(10);

type RendererClient = exchange::Client<BrowserToRenderer, RendererToBrowser>;
type BrowserServiceServer = exchange::Server<BrowserToRenderer, RendererToBrowser>;
type BrowserServiceResponder = exchange::Responder<BrowserToRenderer>;
type RendererRouter = exchange::Router<RendererToBrowser>;
type ResponseUpload = exchange::Upload<BrowserToRenderer, RendererToBrowser>;

// https://chromium.googlesource.com/chromium/src/+/main/docs/process_model_and_site_isolation.md#process-locks
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct RendererLock {
    pub(crate) user_context: UserContextId,
    pub(crate) site: Site,
}

pub(crate) struct RendererHandle {
    pub(crate) id: RendererId,
    client: RendererClient,
    pub(crate) alive: Arc<AtomicBool>,
    kill: watch::Sender<bool>,
    tasks: SyncMutex<Vec<JoinHandle<()>>>,
    pub(crate) assignments: AtomicUsize,
    events: SyncMutex<Option<EventSubscription>>,
    policy: RendererCallPolicy,
}

pub(crate) struct ResponseWriter {
    assignment: RendererAssignmentId,
    process: Arc<RendererHandle>,
    upload: ResponseUpload,
}

impl ResponseWriter {
    pub(crate) async fn write(&self, payload: Vec<u8>) -> Result<(), TabError> {
        if payload.len() <= crate::wire::MAX_BODY_CHUNK_BYTES {
            return self.send(payload).await;
        }
        for chunk in payload.chunks(crate::wire::MAX_BODY_CHUNK_BYTES) {
            self.send(chunk.to_vec()).await?;
        }
        Ok(())
    }

    async fn send(&self, payload: Vec<u8>) -> Result<(), TabError> {
        self.process.bounded(self.upload.write(payload)).await
    }

    pub(crate) async fn finish(self) -> Result<(), TabError> {
        let Self {
            assignment,
            process,
            upload,
        } = self;
        let response = process.bounded(upload.finish()).await?;
        settle_reply(
            &process.kill,
            assigned_reply(assignment, &response).and_then(ReplyPayload::decode_unit),
        )
    }

    pub(crate) async fn abort(self, failure: renderer::DialFailure) -> Result<(), TabError> {
        let Self {
            assignment,
            process,
            upload,
        } = self;
        let response = process
            .bounded(upload.abort(format!("{failure:?}")))
            .await?;
        settle_reply(
            &process.kill,
            assigned_reply(assignment, &response).and_then(ReplyPayload::decode_unit),
        )
    }
}

impl RendererHandle {
    async fn bounded<T>(
        &self,
        future: impl Future<Output = Result<T, exchange::Error>>,
    ) -> Result<T, TabError> {
        let started = Instant::now();
        match timeout(self.policy.request_timeout(), future).await {
            Ok(Ok(value)) => Ok(value),
            Ok(Err(_)) => Err(TabError::ActorStopped),
            Err(_) => {
                self.interrupt();
                Err(TabError::RequestTimedOut {
                    elapsed: started.elapsed(),
                })
            }
        }
    }

    // https://chromium.googlesource.com/chromium/src/+/main/docs/process_model_and_site_isolation.md#process-locks — a spare has no lock until a page takes it; the manager's lock map is the only record of the lock it gets.
    pub(crate) fn bind_spare(
        &self,
        partition: &PartitionServices,
        registry: &Arc<AssignmentRegistry>,
    ) {
        let subscription =
            subscribe_renderer_events(partition, &self.client, &self.kill, self.id, registry);
        *self.events.lock() = Some(subscription);
        let detach = attach_service_workers(
            &partition.service_workers,
            self.id,
            &self.client,
            &self.kill,
        );
        self.tasks.lock().push(detach);
    }

    pub(crate) async fn assign(
        &self,
        assignment: RendererAssignmentId,
        group: crate::wire::RendererGroup,
    ) -> Result<(), TabError> {
        let response = self
            .bounded(
                self.client
                    .call(RendererCall::Assign { assignment, group }, Queue::Data),
            )
            .await?;
        settle_reply(
            &self.kill,
            assigned_reply(assignment, &response).and_then(ReplyPayload::decode_unit),
        )
    }

    pub(crate) fn notify_lossy(&self, notice: HostNotice) -> bool {
        self.client.try_notify_lossy(notice, Queue::Data).is_ok()
    }

    // https://developer.chrome.com/docs/extensions/reference/api — an event a context waits on must not be dropped when the bounded queue is full, so delivery waits for room instead.
    pub(crate) fn notify_reliable(&self, notice: HostNotice) -> bool {
        notify_reliable_client(&self.client, notice)
    }

    // https://websockets.spec.whatwg.org/#feedback-from-the-protocol — an event a page waits on must not be dropped when the bounded queue is full, so the driver waits for room.
    pub(crate) async fn notify(&self, notice: HostNotice) -> bool {
        self.client.notify(notice, Queue::Data).await.is_ok()
    }

    pub(crate) fn try_notify_release(&self, assignment: RendererAssignmentId) {
        let notice = HostNotice::Release { assignment };
        if rt::available() {
            let client = self.client.clone();
            rt::spawn(async move {
                let _ = client.notify(notice, Queue::Data).await;
            });
        } else {
            let _ = self.client.try_notify_lossy(notice, Queue::Data);
        }
    }

    pub(crate) async fn request<R: RendererRequest>(
        &self,
        assignment: RendererAssignmentId,
        request: R,
    ) -> Result<R::Reply, TabError> {
        let response = self
            .bounded(self.client.call(
                RendererCall::Command {
                    assignment,
                    command: request.into(),
                },
                Queue::Data,
            ))
            .await?;
        settle_reply(
            &self.kill,
            assigned_reply(assignment, &response).and_then(ReplyPayload::decode::<R>),
        )
    }

    pub(crate) async fn request_bytes(
        &self,
        assignment: RendererAssignmentId,
        request: command::Screenshot,
    ) -> Result<Vec<u8>, TabError> {
        let (response, bytes) = self
            .bounded(self.client.call_download(
                RendererCall::Command {
                    assignment,
                    command: request.into(),
                },
                MAX_RENDERER_STREAM_BYTES,
                Queue::Data,
            ))
            .await?;
        let expected = settle_reply(
            &self.kill,
            assigned_reply(assignment, &response)
                .and_then(ReplyPayload::decode::<command::Screenshot>),
        )?;
        if usize::try_from(expected).ok() == Some(bytes.len()) {
            Ok(bytes)
        } else {
            settle_reply(
                &self.kill,
                Err(ReplyMismatch {
                    message: "screenshot stream length mismatch".into(),
                }),
            )
        }
    }

    pub(crate) async fn request_rgba(
        &self,
        assignment: RendererAssignmentId,
        request: command::Render,
    ) -> Result<crate::wire::RgbaFrame, TabError> {
        let (response, bytes) = self
            .bounded(self.client.call_download(
                RendererCall::Command {
                    assignment,
                    command: request.into(),
                },
                MAX_RENDERER_STREAM_BYTES,
                Queue::Data,
            ))
            .await?;
        let size = settle_reply(
            &self.kill,
            assigned_reply(assignment, &response).and_then(ReplyPayload::decode::<command::Render>),
        )?;
        let expected = usize::try_from(size.width)
            .ok()
            .zip(usize::try_from(size.height).ok())
            .and_then(|(width, height)| width.checked_mul(height))
            .and_then(|pixels| pixels.checked_mul(4));
        if expected == Some(bytes.len()) {
            Ok(crate::wire::RgbaFrame {
                width: size.width,
                height: size.height,
                pixels: bytes,
            })
        } else {
            settle_reply(
                &self.kill,
                Err(ReplyMismatch {
                    message: "rendered frame stream length mismatch".into(),
                }),
            )
        }
    }

    pub(crate) async fn request_rgba_delta(
        &self,
        assignment: RendererAssignmentId,
        request: command::RenderDelta,
    ) -> Result<renderer::FrameDelta, TabError> {
        let (response, bytes) = self
            .bounded(self.client.call_download(
                RendererCall::Command {
                    assignment,
                    command: request.into(),
                },
                MAX_RENDERER_STREAM_BYTES,
                Queue::Data,
            ))
            .await?;
        let header = settle_reply(
            &self.kill,
            assigned_reply(assignment, &response)
                .and_then(ReplyPayload::decode::<command::RenderDelta>),
        )?;
        let mut patches = Vec::with_capacity(header.rects.len());
        let mut cursor = 0usize;
        for rect in header.rects {
            let Some(len) = usize::try_from(rect.width)
                .ok()
                .zip(usize::try_from(rect.height).ok())
                .and_then(|(w, h)| w.checked_mul(h))
                .and_then(|px| px.checked_mul(4))
            else {
                return settle_reply(
                    &self.kill,
                    Err(ReplyMismatch {
                        message: "rendered delta patch size overflow".into(),
                    }),
                );
            };
            let Some(end) = cursor.checked_add(len).filter(|&end| end <= bytes.len()) else {
                return settle_reply(
                    &self.kill,
                    Err(ReplyMismatch {
                        message: "rendered delta stream truncated".into(),
                    }),
                );
            };
            patches.push(renderer::RgbaPatch {
                x: rect.x,
                y: rect.y,
                width: rect.width,
                height: rect.height,
                data: bytes[cursor..end].to_vec(),
            });
            cursor = end;
        }
        if cursor != bytes.len() {
            return settle_reply(
                &self.kill,
                Err(ReplyMismatch {
                    message: "rendered delta stream length mismatch".into(),
                }),
            );
        }
        Ok(renderer::FrameDelta {
            width: header.width,
            height: header.height,
            full_frame: header.full_frame,
            scroll_dx: header.scroll_dx,
            scroll_dy: header.scroll_dy,
            patches,
        })
    }

    pub(crate) async fn mount(
        self: &Arc<Self>,
        assignment: RendererAssignmentId,
        frame: FrameId,
        generation: u64,
        mount: Mount,
    ) -> Result<(), TabError> {
        let response = self
            .start_response(assignment, frame, generation, &mount)
            .await?;
        let Mount { body, .. } = mount;
        response.write(body).await?;
        response.finish().await
    }

    pub(crate) async fn start_response(
        self: &Arc<Self>,
        assignment: RendererAssignmentId,
        frame: FrameId,
        generation: u64,
        mount: &Mount,
    ) -> Result<ResponseWriter, TabError> {
        let start = Box::new(ResponseStart {
            assignment,
            frame,
            generation,
            head: mount.head.clone(),
            tab: mount.tab.clone(),
        });
        let upload = self
            .bounded(
                self.client
                    .begin_upload(RendererCall::Response { response: start }, Queue::Data),
            )
            .await?;
        Ok(ResponseWriter {
            assignment,
            process: Arc::clone(self),
            upload,
        })
    }

    pub(crate) fn interrupt(&self) {
        let _ = self.kill.send(true);
    }

    pub(crate) fn request_shutdown(&self) {
        let _result = self.client.try_notify(HostNotice::Shutdown, Queue::Data);
    }

    pub(crate) async fn shutdown(&self) {
        self.request_shutdown();
        self.interrupt();
        let tasks = std::mem::take(&mut *self.tasks.lock());
        // https://html.spec.whatwg.org/multipage/webappapis.html#event-loop-processing-model — a page turn that ignores its deadline only ends with the thread, so teardown as a whole is capped; after that, waiting on the remaining tasks buys nothing.
        let deadline = Instant::now() + SHUTDOWN_TIMEOUT;
        for mut task in tasks {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() || timeout(remaining, &mut task).await.is_err() {
                task.abort();
                let remaining = deadline.saturating_duration_since(Instant::now());
                let _ = timeout(remaining, &mut task).await;
            }
        }
    }
}

fn assigned_reply(
    assignment: RendererAssignmentId,
    response: &RendererReply,
) -> Result<&ReplyPayload, ReplyMismatch> {
    if response.assignment == assignment {
        Ok(&response.reply)
    } else {
        Err(ReplyMismatch {
            message: format!(
                "reply for assignment {:?} arrived on assignment {assignment:?}",
                response.assignment
            ),
        })
    }
}

// https://source.chromium.org/chromium/chromium/src/+/main:content/browser/bad_message.cc — a renderer that breaks the reply protocol is terminated, as for any other violation.
fn settle_reply<T>(
    kill: &watch::Sender<bool>,
    decoded: Result<Result<T, TabError>, ReplyMismatch>,
) -> Result<T, TabError> {
    match decoded {
        Ok(result) => result,
        Err(mismatch) => {
            let _sent = kill.send(true);
            Err(mismatch.into())
        }
    }
}

impl Drop for RendererHandle {
    fn drop(&mut self) {
        for task in std::mem::take(&mut *self.tasks.lock()) {
            task.abort();
        }
    }
}

struct RendererViolation;

#[derive(Clone)]
struct LinkFailure {
    router: RendererRouter,
    alive: Arc<AtomicBool>,
    kill: watch::Sender<bool>,
    renderer: RendererId,
    registry: Arc<AssignmentRegistry>,
}

impl LinkFailure {
    fn trigger(&self) {
        self.alive.store(false, Ordering::Relaxed);
        self.router.close();
        self.registry.close_renderer(self.renderer);
        let _ = self.kill.send(true);
    }
}

struct ActiveDial {
    assignment: RendererAssignmentId,
    cancel: watch::Sender<bool>,
}

#[derive(Clone)]
struct ServiceContext {
    responder: BrowserServiceResponder,
    renderer: RendererId,
    registry: Arc<AssignmentRegistry>,
    clock: rt::Clock,
    tabs: TabRegistry,
    sessions: Arc<SessionStorage>,
    kill: watch::Sender<bool>,
    browser: crate::browser::BrowserServices,
    dials: Arc<SyncMutex<HashMap<RequestId, ActiveDial>>>,
    prompt: Option<Arc<crate::prompt::PromptHandler>>,
    extension_api: Arc<crate::extension::ExtensionApi>,
}

async fn reader_task(
    mut from_renderer: exchange::Receiver<FromRenderer>,
    mut broken: watch::Receiver<bool>,
    failure: LinkFailure,
    ready: Option<oneshot::Sender<Result<(), String>>>,
) {
    let mut ready = ready;
    loop {
        let message = tokio::select! {
            biased;
            message = from_renderer.recv() => match message {
                Some(message) => message,
                None => break,
            },
            _ = broken.changed() => break,
        };
        if let Some(ready_tx) = ready.take() {
            match message {
                Frame::Notify(RendererNotice::Ready) => {
                    let _ = ready_tx.send(Ok(()));
                    continue;
                }
                Frame::Notify(RendererNotice::StartupFailed { message }) => {
                    let _ = ready_tx.send(Err(message));
                    break;
                }
                Frame::Call { .. }
                | Frame::Reply { .. }
                | Frame::Notify(_)
                | Frame::RequestChunk { .. }
                | Frame::RequestEnd { .. }
                | Frame::ResponseChunk { .. }
                | Frame::Cancel { .. } => {
                    let _ =
                        ready_tx.send(Err("unexpected message during renderer handshake".into()));
                    break;
                }
            }
        }
        // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#event-consoleAPICalled — deliver renderer events synchronously in reader order before the following reply wakes callers.
        match message {
            Frame::Notify(RendererNotice::Events {
                assignment,
                generation,
                events,
            }) => {
                if route_events(
                    &failure.registry,
                    failure.renderer,
                    assignment,
                    generation,
                    events,
                )
                .is_err()
                {
                    break;
                }
            }
            Frame::Notify(RendererNotice::WaiterSettled {
                assignment,
                id,
                value,
            }) => {
                if route_waiter_settled(&failure.registry, failure.renderer, assignment, id, value)
                    .is_err()
                {
                    break;
                }
            }
            Frame::Notify(RendererNotice::ScreencastFrame { assignment, frame }) => {
                if route_screencast_frame(&failure.registry, failure.renderer, assignment, frame)
                    .is_err()
                {
                    break;
                }
            }
            other => {
                if failure.router.route(other).is_err() {
                    break;
                }
            }
        }
    }
    if let Some(ready_tx) = ready {
        let _ = ready_tx.send(Err("renderer exited before completing handshake".into()));
    }
    failure.trigger();
}

async fn service_task(mut server: BrowserServiceServer, context: ServiceContext) {
    while let Some(input) = server.recv().await {
        let result = match input {
            ServerInput::Call {
                id,
                body: BrowserCall { assignment, call },
            } => route_service_call(&context, id, assignment, call).await,
            ServerInput::Notify(
                RendererNotice::Events { .. }
                | RendererNotice::WaiterSettled { .. }
                | RendererNotice::ScreencastFrame { .. }
                | RendererNotice::Ready
                | RendererNotice::StartupFailed { .. },
            )
            | ServerInput::RequestChunk
            | ServerInput::RequestEnd
            | ServerInput::Cancel { .. } => Err(RendererViolation),
        };
        if result.is_err() {
            if !*context.kill.borrow() {
                logging::error!(
                    target: "browser::link",
                    "stopping renderer {:?}: it made a call it may not make",
                    context.renderer
                );
            }
            let _result = context.kill.send(true);
            return;
        }
    }
}

fn route_events(
    registry: &AssignmentRegistry,
    renderer: RendererId,
    assignment: RendererAssignmentId,
    generation: u64,
    events: Vec<(FrameId, RendererEvent)>,
) -> Result<(), RendererViolation> {
    let Some(assignment) = live_assignment(registry, renderer, assignment)? else {
        return Ok(());
    };
    if assignment.publish_events(generation, events) {
        Err(RendererViolation)
    } else {
        Ok(())
    }
}

fn route_waiter_settled(
    registry: &AssignmentRegistry,
    renderer: RendererId,
    assignment: RendererAssignmentId,
    id: u64,
    value: renderer::RemoteValue,
) -> Result<(), RendererViolation> {
    if let Some(assignment) = live_assignment(registry, renderer, assignment)?
        && assignment.publish_waiter_settled(id, value)
    {
        return Err(RendererViolation);
    }
    Ok(())
}

// https://chromedevtools.github.io/devtools-protocol/tot/Page/#event-screencastFrame
fn route_screencast_frame(
    registry: &AssignmentRegistry,
    renderer: RendererId,
    assignment: RendererAssignmentId,
    frame: renderer::ScreencastFrame,
) -> Result<(), RendererViolation> {
    let Some(assignment) = live_assignment(registry, renderer, assignment)? else {
        return Ok(());
    };
    if assignment.publish_screencast_frame(frame) {
        Err(RendererViolation)
    } else {
        Ok(())
    }
}

fn live_assignment(
    registry: &AssignmentRegistry,
    renderer: RendererId,
    assignment: RendererAssignmentId,
) -> Result<Option<Arc<Assignment>>, RendererViolation> {
    let Some(assignment) = registry
        .resolve(assignment)
        .filter(|assignment| assignment.hosted_by(renderer))
    else {
        return if registry.was_released(assignment) {
            Ok(None)
        } else {
            Err(RendererViolation)
        };
    };
    Ok(Some(assignment))
}

struct DialTask {
    network: crate::network::TabNetworkHandle,
    request: Box<renderer::DialRequest>,
    initiator: url::Origin,
    initiator_space: net::AddressSpace,
    assignment: RendererAssignmentId,
    kill: watch::Receiver<bool>,
    cancel: watch::Receiver<bool>,
    registry: Arc<AssignmentRegistry>,
    tabs: TabRegistry,
    tab_id: Option<TabId>,
}

impl DialTask {
    fn top_frame(&self) -> Option<Url> {
        let url = self.tabs.frame_url(self.tab_id?, FrameId::MAIN)?;
        Url::parse(&url).ok()
    }

    fn is_stopped(&self) -> bool {
        *self.cancel.borrow()
            || *self.kill.borrow()
            || self.registry.resolve(self.assignment).is_none()
    }

    async fn race(&mut self) -> Result<renderer::DialOutcome, renderer::DialFailure> {
        let top_frame = self.top_frame();
        // https://fetch.spec.whatwg.org/#fetch-controller-abort — poll the dial first so a request aborted as it starts still begins and reports its abort
        tokio::select! {
            biased;
            result = Box::pin(self.network.dial_request(
                &self.request,
                &self.initiator,
                self.initiator_space,
                self.assignment,
                top_frame.as_ref(),
            )) => result,
            _ = self.kill.changed() => Err(renderer::DialFailure::Cancelled),
            _ = self.cancel.changed() => Err(renderer::DialFailure::Cancelled),
        }
    }

    async fn run(mut self) -> Result<renderer::DialOutcome, renderer::DialFailure> {
        let mut outcome = self.race().await;
        // https://www.rfc-editor.org/rfc/rfc9110#section-15.5.20
        if self.request.method.is_idempotent() && matches!(&outcome, Ok(head) if head.status == 421)
        {
            self.cancel_streamed(&outcome);
            outcome = self.race().await;
        }
        if self.registry.resolve(self.assignment).is_none() {
            self.cancel_streamed(&outcome);
        }
        outcome
    }

    fn cancel_streamed(&self, outcome: &Result<renderer::DialOutcome, renderer::DialFailure>) {
        if let Ok(head) = outcome
            && let renderer::ResponseBody::Streamed(stream) = &head.body
        {
            self.network.cancel_stream(self.assignment, *stream);
        }
    }
}

async fn route_service_call(
    context: &ServiceContext,
    id: RequestId,
    assignment_id: RendererAssignmentId,
    call: ServiceCall,
) -> Result<(), RendererViolation> {
    let Some(assignment) = live_assignment(&context.registry, context.renderer, assignment_id)?
    else {
        return send_released_reply(&context.responder, id).await;
    };
    let routed = route_assignment_call(context, id, &assignment, call).await;
    // https://html.spec.whatwg.org/multipage/document-sequences.html#destroy-a-top-level-traversable — closing a tab forgets its frames while their last calls are still on the way, so a refused call of a closed tab is no violation
    let closed = assignment
        .tab()
        .is_some_and(|tab| !context.tabs.is_registered(tab));
    if routed.is_err() && closed {
        return send_released_reply(&context.responder, id).await;
    }
    routed
}

async fn route_assignment_call(
    context: &ServiceContext,
    id: RequestId,
    assignment: &Arc<Assignment>,
    call: ServiceCall,
) -> Result<(), RendererViolation> {
    let assignment_id = assignment.id();
    match call {
        ServiceCall::Network(NetworkCall::Dial(network::Dial(request))) => {
            return route_dial_call(context, id, assignment_id, assignment, request);
        }
        ServiceCall::Network(NetworkCall::ReadBody(network::ReadBody { id: stream })) => {
            route_body_read(context, id, assignment_id, assignment, stream);
        }
        ServiceCall::Network(NetworkCall::SendUpload(network::SendUpload { id: upload, part })) => {
            route_upload(context, id, assignment_id, assignment, upload, part);
        }
        ServiceCall::Network(NetworkCall::CancelStream(network::CancelStream { id: stream })) => {
            assignment.network.cancel_stream(assignment_id, stream);
            send_typed_reply::<network::CancelStream>(&context.responder, id, &()).await?;
        }
        ServiceCall::Network(NetworkCall::CancelDial(network::CancelDial { id: target })) => {
            if let Some(dial) = context.dials.lock().get(&target) {
                if dial.assignment != assignment_id {
                    return Err(RendererViolation);
                }
                let _sent = dial.cancel.send(true);
            }
            send_typed_reply::<network::CancelDial>(&context.responder, id, &()).await?;
        }
        ServiceCall::ServiceWorker(call) => {
            logging::trace!(target: "browser::service_worker", "async call {:?}", call);
            let reply = route_service_worker_call(context, assignment, call)?;
            send_reply(&context.responder, id, reply).await?;
        }
        ServiceCall::Messaging(MessagingCall::BroadcastPost(messaging::BroadcastPost {
            origin,
            name,
            payload,
            channel,
        })) => {
            let origin = assignment
                .storage_key(&context.tabs, &origin)
                .ok_or(RendererViolation)?;
            assignment
                .partition
                .events
                .broadcast(&ContextEvent::Broadcast(BroadcastMessage {
                    origin,
                    name,
                    payload,
                    source: (assignment_id, channel),
                }));
            send_typed_reply::<messaging::BroadcastPost>(&context.responder, id, &()).await?;
        }
        ServiceCall::Storage(call) => {
            return route_storage_call(context, assignment_id, assignment, id, call).await;
        }
        ServiceCall::BrowsingContext(call) => {
            return route_window_call(context, assignment, id, call).await;
        }
        ServiceCall::ScriptCache(call) => {
            route_script_cache_call(context, id, assignment, call);
        }
        ServiceCall::WebSocket(call) => {
            return route_websocket_call(context, id, assignment_id, assignment, call).await;
        }
        ServiceCall::Extension(Extension {
            context: extension_context,
            caller,
            call,
        }) => {
            let reply = context.extension_call(assignment, extension_context, caller, call);
            send_typed_reply::<Extension>(&context.responder, id, &reply).await?;
        }
        ServiceCall::ContentScripts(ContentScripts { frame, url }) => {
            let injections = context.document_content_scripts(assignment, frame, &url);
            send_typed_reply::<ContentScripts>(&context.responder, id, &injections).await?;
        }
    }
    Ok(())
}

// https://fetch.spec.whatwg.org/#concept-request-destination
fn destination_matches_policy(request: &renderer::DialRequest) -> bool {
    match request.policy {
        renderer::RequestPolicy::FrameLoad if request.frame == Some(renderer::FrameId::MAIN) => {
            request.destination.is_top_level_navigation()
        }
        renderer::RequestPolicy::FrameLoad => {
            matches!(request.destination, net::Destination::Iframe)
        }
        renderer::RequestPolicy::Fetch(_)
        | renderer::RequestPolicy::Ping(_)
        | renderer::RequestPolicy::ClassicScript { .. }
        | renderer::RequestPolicy::WorkerScript
        | renderer::RequestPolicy::ModuleWorkerScript { .. }
        | renderer::RequestPolicy::ModuleScript { .. }
        | renderer::RequestPolicy::Stylesheet { .. }
        | renderer::RequestPolicy::Image { .. }
        | renderer::RequestPolicy::Font { .. }
        | renderer::RequestPolicy::Object
        | renderer::RequestPolicy::CspReportTo
        | renderer::RequestPolicy::CspReportUri => {
            matches!(request.destination, net::Destination::Subresource)
        }
    }
}

// https://github.com/privacycg/CHIPS#computing-the-cookie-partition-key
fn partition_key_for(request: &renderer::DialRequest, top_level: Option<String>) -> Option<String> {
    match request.destination {
        net::Destination::Document { .. } => net::site(&request.url).map(|site| site.to_string()),
        net::Destination::Iframe | net::Destination::Subresource => top_level,
    }
}

// https://html.spec.whatwg.org/multipage/browsers.html#determining-the-origin — the browser records the URL of every response it served. Only a data:, blob:, about:blank or about:srcdoc document is committed inside the renderer, and its reported URL may only stand in for a frame the browser has not committed.
#[derive(Clone, Copy)]
enum CssAction {
    Insert,
    Remove,
}

// https://developer.chrome.com/docs/extensions/reference/api/scripting#method-executeScript — Chrome words a host denial differently for a document target than for a user script target.
#[derive(Clone, Copy)]
enum AccessKind {
    Host,
    Page,
}

impl AccessKind {
    fn message(self, url: &str) -> String {
        match self {
            Self::Host => format!(
                "Cannot access contents of url \"{url}\". Extension manifest must request permission to access this host."
            ),
            Self::Page => "Cannot access contents of the page. Extension manifest must request permission to access the respective host.".to_owned(),
        }
    }
}

fn api_error(message: String) -> ExtensionApiReply {
    ExtensionApiReply::error(message)
}

fn content_script_unavailable() -> ExtensionApiReply {
    api_error("This API is not available to content scripts.".to_owned())
}

fn structured_value(value: renderer::RemoteValue) -> StructuredValue {
    match value {
        renderer::RemoteValue::Undefined
        | renderer::RemoteValue::Null
        | renderer::RemoteValue::Node(_) => StructuredValue::Null,
        renderer::RemoteValue::Bool(value) => StructuredValue::Bool(value),
        renderer::RemoteValue::Number(value) => StructuredValue::Number(value),
        renderer::RemoteValue::String(value) => StructuredValue::String(value),
        renderer::RemoteValue::List(values) => {
            StructuredValue::Array(values.into_iter().map(structured_value).collect())
        }
        renderer::RemoteValue::Map(values) => StructuredValue::Object(
            values
                .into_iter()
                .map(|(key, value)| (key, structured_value(value)))
                .collect(),
        ),
    }
}

// https://developer.chrome.com/docs/extensions/reference/api/scripting#method-executeScript — the renderer evaluates the browser-injected string as an expression, so a text script travels through an indirect eval, which returns the script's completion value like an injected file.
fn eval_script(body: &str) -> Result<String, String> {
    serde_json::to_string(body)
        .map(|encoded| format!("(0, eval)({encoded})"))
        .map_err(|_| "Could not serialize the script source.".to_owned())
}

// https://developer.chrome.com/docs/extensions/reference/api/scripting#method-removeCSS — an insertion is identified by the extension, the origin and the exact text or file name, so removing different CSS or a different origin matches nothing.
fn css_id(extension: ::extensions::ExtensionId, origin: StyleOrigin, parts: &[&str]) -> u64 {
    let mut bytes = extension.to_string().into_bytes();
    bytes.push(0);
    bytes.extend_from_slice(origin.name().as_bytes());
    bytes.push(0);
    for part in parts {
        bytes.extend_from_slice(part.as_bytes());
        bytes.push(0);
    }
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

async fn apply_css(
    browser: &crate::browser::BrowserServices,
    tab: TabId,
    frames: &[crate::frames::FrameInfo],
    items: &[(u64, String)],
    origin: StyleOrigin,
    action: CssAction,
) -> Option<String> {
    let Ok(handle) = browser.tab(tab) else {
        return Some(format!("No tab with id: {}", tab.get()));
    };
    for frame in frames {
        for (id, css) in items {
            let result = match action {
                CssAction::Insert => handle.insert_content_css(frame.id, *id, css, origin).await,
                CssAction::Remove => handle.remove_content_css(frame.id, *id).await,
            };
            if result.is_err() {
                return Some("Could not inject the style sheet.".to_owned());
            }
        }
    }
    None
}

// https://developer.chrome.com/docs/extensions/reference/api/offscreen#method-createDocument — the URL is relative to the extension or an absolute URL of that same extension.
fn offscreen_url(extension: ::extensions::ExtensionId, url: &str) -> Option<Url> {
    let parsed = match Url::parse(url) {
        Ok(url) => url,
        Err(_) => Url::parse(&format!(
            "{}/{}",
            extension.host(),
            url.trim_start_matches('/')
        ))
        .ok()?,
    };
    if parsed.scheme() != "chrome-extension" {
        return None;
    }
    if parsed.host_str() != Some(extension.to_string().as_str()) {
        return None;
    }
    Some(parsed)
}

fn content_script_url(recorded: &Url, reported: &Url, initiator: Option<&Url>) -> Option<Url> {
    if recorded == reported {
        return Some(recorded.clone());
    }
    // https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts#run-time — the committed document is the one that runs, so a renderer cannot rewrite it.
    if recorded.as_str() != "about:blank" {
        return Some(recorded.clone());
    }
    // https://html.spec.whatwg.org/multipage/browsers.html#determining-the-origin — a data: document has an opaque origin, so it makes no origin claim to check.
    if reported.scheme() == "data" {
        return Some(reported.clone());
    }
    if reported.scheme() == "about" && matches!(reported.path(), "blank" | "srcdoc") {
        return Some(reported.clone());
    }
    // https://w3c.github.io/FileAPI/#blob-url-resolve — a blob: URL names the origin of the document that minted it, which must be the creator's site.
    if reported.scheme() == "blob" {
        let creator = initiator.and_then(Site::for_url);
        let claimed = Site::for_origin(&reported.origin());
        return match (creator, claimed) {
            (Some(creator), Some(claimed)) if creator == claimed => Some(reported.clone()),
            _ => None,
        };
    }
    None
}

async fn route_websocket_call(
    context: &ServiceContext,
    id: RequestId,
    _assignment_id: RendererAssignmentId,
    assignment: &Assignment,
    call: WebSocketCall,
) -> Result<(), RendererViolation> {
    let reply = websocket_control(context, assignment, call)?;
    send_reply(&context.responder, id, reply).await
}

// https://websockets.spec.whatwg.org/#the-websocket-interface
fn websocket_control(
    context: &ServiceContext,
    assignment: &Assignment,
    call: WebSocketCall,
) -> Result<ServicePayload, RendererViolation> {
    match call {
        WebSocketCall::Open(open) => {
            open_websocket(context, assignment, *open)?;
            Ok(ServicePayload::reply::<websocket::Open>(&()))
        }
        WebSocketCall::Send(websocket::Send { id, payload }) => {
            let _sent = assignment
                .websockets
                .send(id, crate::websocket::SocketCommand::Send(payload));
            Ok(ServicePayload::reply::<websocket::Send>(&()))
        }
        WebSocketCall::Close(websocket::Close { id, code, reason }) => {
            let _sent = assignment
                .websockets
                .send(id, crate::websocket::SocketCommand::Close { code, reason });
            Ok(ServicePayload::reply::<websocket::Close>(&()))
        }
        WebSocketCall::Cancel(websocket::Cancel { id }) => {
            let _removed = assignment.websockets.remove(id);
            Ok(ServicePayload::reply::<websocket::Cancel>(&()))
        }
    }
}

// https://websockets.spec.whatwg.org/#concept-websocket-establish
fn open_websocket(
    context: &ServiceContext,
    assignment: &Assignment,
    open: websocket::Open,
) -> Result<(), RendererViolation> {
    let initiator = match assignment.site.authorize_origin(&open.initiator) {
        Some(initiator) => initiator,
        None if open.initiator.is_opaque() => url::Origin::new_opaque(),
        None => return Err(RendererViolation),
    };
    // https://websockets.spec.whatwg.org/#dom-websocket-websocket
    if !matches!(open.url.scheme(), "ws" | "wss") || open.url.fragment().is_some() {
        fail_websocket(assignment, open.target, open.id);
        return Ok(());
    }
    // https://www.w3.org/TR/mixed-content/#should-block-fetch
    let secure_client = open.ancestor_restricts_mixed_content
        || secure_context::is_potentially_trustworthy(&initiator_url(&initiator));
    if secure_client && !secure_context::is_potentially_trustworthy(&open.url) {
        fail_websocket(assignment, open.target, open.id);
        return Ok(());
    }
    let space = assignment.address_space(&context.tabs, &initiator);
    let process = Arc::clone(assignment.process());
    let network = assignment.network.clone();
    let registry = Arc::downgrade(&assignment.websockets);
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    if !assignment.websockets.insert(open.id, tx) {
        return Err(RendererViolation);
    }
    let assignment_id = assignment.id();
    let target = open.target;
    let frame = match target {
        renderer::WebSocketTarget::Document { frame, .. } => Some(frame),
        renderer::WebSocketTarget::Worker { .. } => None,
    };
    let id = open.id;
    let request = net::WebSocketRequest {
        url: open.url,
        origin: initiator,
        protocols: open.protocols,
        initiator_space: space,
        destination: net::Destination::Subresource,
        partition_key: assignment.partition_key(&context.tabs),
        owner: Some(assignment_id.get()),
        header_modifications: Vec::new(),
        cookie_header: None,
        deadline: None,
        max_message_bytes: crate::websocket::MAX_MESSAGE_BYTES,
    };
    rt::spawn(async move {
        // https://websockets.spec.whatwg.org/#feedback-from-the-protocol
        let notify = |event: renderer::WebSocketEvent| {
            let process = Arc::clone(&process);
            async move {
                let _sent = process
                    .notify(crate::wire::HostNotice::WebSocketEvent {
                        assignment: assignment_id,
                        target,
                        id,
                        event,
                    })
                    .await;
            }
        };
        if let Ok(socket) = network.websocket(request, frame).await {
            crate::websocket::drive(process, assignment_id, target, id, socket, rx, registry).await;
        } else {
            notify(renderer::WebSocketEvent::Fail).await;
            notify(renderer::WebSocketEvent::Close {
                code: 1006,
                reason: String::new(),
                clean: false,
            })
            .await;
            if let Some(registry) = registry.upgrade() {
                let _removed = registry.remove(id);
            }
        }
    });
    Ok(())
}

// https://websockets.spec.whatwg.org/#feedback-from-the-protocol
fn fail_websocket(
    assignment: &Assignment,
    target: renderer::WebSocketTarget,
    id: renderer::WebSocketId,
) {
    let process = Arc::clone(assignment.process());
    let assignment_id = assignment.id();
    rt::spawn(async move {
        for event in [
            renderer::WebSocketEvent::Fail,
            renderer::WebSocketEvent::Close {
                code: 1006,
                reason: String::new(),
                clean: false,
            },
        ] {
            let _sent = process
                .notify(crate::wire::HostNotice::WebSocketEvent {
                    assignment: assignment_id,
                    target,
                    id,
                    event,
                })
                .await;
        }
    });
}

fn initiator_url(origin: &url::Origin) -> Url {
    match origin {
        url::Origin::Tuple(..) => {
            Url::parse(&origin.ascii_serialization()).unwrap_or_else(|_| net::about_blank())
        }
        url::Origin::Opaque(_) => net::about_blank(),
    }
}

// https://fetch.spec.whatwg.org/#concept-http-network-fetch — the wait for a chunk runs in parallel, so it never delays the renderer's other calls, such as the one that cancels this body.
fn route_body_read(
    context: &ServiceContext,
    id: RequestId,
    assignment_id: RendererAssignmentId,
    assignment: &Assignment,
    stream: renderer::StreamId,
) {
    let network = assignment.network.clone();
    reply_in_parallel::<network::ReadBody>(context, id, async move {
        network.read_stream(assignment_id, stream).await
    });
}

// https://source.chromium.org/chromium/chromium/src/+/main:content/browser/renderer_host/code_cache_host_impl.cc — the browser names the partition, the renderer only the script
fn route_script_cache_call(
    context: &ServiceContext,
    id: RequestId,
    assignment: &Assignment,
    call: ScriptCacheCall,
) {
    let partition = assignment.partition_key(&context.tabs);
    let cache = Arc::clone(&assignment.partition.script_cache);
    match call {
        ScriptCacheCall::Load(script_cache::Load { key }) => {
            reply_in_parallel::<script_cache::Load>(context, id, async move {
                rt::run_blocking(move || load_script(&*cache, partition.as_deref(), &key))
                    .await
                    .unwrap_or(renderer::ScriptLookup::Unavailable)
            });
        }
        ScriptCacheCall::Store(script_cache::Store { key, bytecode }) => {
            reply_in_parallel::<script_cache::Store>(context, id, std::future::ready(()));
            rt::spawn(rt::run_blocking(move || {
                store_script(&*cache, partition.as_deref(), &key, bytecode);
            }));
        }
    }
}

fn load_script(
    cache: &dyn ScriptCache,
    partition: Option<&str>,
    key: &renderer::ScriptKey,
) -> renderer::ScriptLookup {
    let Some(partition) = partition else {
        return renderer::ScriptLookup::Unavailable;
    };
    cache
        .load(partition, key)
        .map_or(renderer::ScriptLookup::Miss, renderer::ScriptLookup::Hit)
}

fn store_script(
    cache: &dyn ScriptCache,
    partition: Option<&str>,
    key: &renderer::ScriptKey,
    bytecode: Vec<u8>,
) {
    if let Some(partition) = partition {
        cache.store(partition, key, bytecode);
    }
}

// https://fetch.spec.whatwg.org/#concept-request-transmit-body
fn route_upload(
    context: &ServiceContext,
    id: RequestId,
    assignment_id: RendererAssignmentId,
    assignment: &Assignment,
    upload: renderer::UploadId,
    part: renderer::UploadPart,
) {
    let network = assignment.network.clone();
    reply_in_parallel::<network::SendUpload>(context, id, async move {
        network.send_upload(assignment_id, upload, part).await
    });
}

fn reply_in_parallel<C: crate::wire::ServiceRequest>(
    context: &ServiceContext,
    id: RequestId,
    reply: impl Future<Output = C::Reply> + Send + 'static,
) {
    let responder = context.responder.clone();
    let kill = context.kill.clone();
    rt::spawn(async move {
        let reply = ServicePayload::reply::<C>(&reply.await);
        if send_reply(&responder, id, reply).await.is_err() {
            let _result = kill.send(true);
        }
    });
}

fn route_dial_call(
    context: &ServiceContext,
    id: RequestId,
    assignment_id: RendererAssignmentId,
    assignment: &Assignment,
    mut request: Box<renderer::DialRequest>,
) -> Result<(), RendererViolation> {
    // https://fetch.spec.whatwg.org/#concept-request-origin
    let initiator = match assignment.authorize_origin(&context.tabs, &request.initiator) {
        Some(initiator) => initiator,
        None if request.initiator.is_opaque() => url::Origin::new_opaque(),
        None => return Err(RendererViolation),
    };
    if !destination_matches_policy(&request) {
        return Err(RendererViolation);
    }
    // https://wicg.github.io/private-network-access/#integration-with-fetch
    let initiator_space = assignment.address_space(&context.tabs, &initiator);
    request.partition_key = partition_key_for(&request, assignment.partition_key(&context.tabs));
    let worker_network = assignment.network.clone();
    let responder = context.responder.clone();
    let worker_kill = context.kill.clone();
    let kill = context.kill.subscribe();
    let (cancel_tx, cancel_rx) = watch::channel(false);
    context.dials.lock().insert(
        id,
        ActiveDial {
            assignment: assignment_id,
            cancel: cancel_tx,
        },
    );
    let dials = context.dials.clone();
    let task = DialTask {
        network: worker_network,
        request,
        initiator,
        initiator_space,
        assignment: assignment_id,
        kill,
        cancel: cancel_rx,
        registry: context.registry.clone(),
        tabs: context.tabs.clone(),
        tab_id: assignment.tab(),
    };
    let browser = context.browser.clone();
    let site = assignment.site.clone();
    let uploads = assignment.network.clone();
    let upload = task.request.upload;
    if let Some(upload) = upload {
        uploads.open_upload(assignment_id, upload);
    }
    rt::spawn(async move {
        let outcome = match (task.request.policy, task.request.frame, task.tab_id) {
            (renderer::RequestPolicy::FrameLoad, Some(frame), Some(tab)) => {
                navigation::NavigationTask::new(task, browser, site, tab, frame)
                    .run()
                    .await
            }
            _ => task.run().await,
        };
        dials.lock().remove(&id);
        if let Some(upload) = upload {
            uploads.settle_upload(assignment_id, upload, outcome.is_err());
        }
        if responder
            .reply(
                id,
                ServicePayload::reply::<network::Dial>(&outcome),
                Queue::Data,
            )
            .await
            .is_err()
        {
            let _result = worker_kill.send(true);
        }
    });
    Ok(())
}

fn message_related(context: &ServiceContext, assignment: &Assignment, target: TabId) -> bool {
    let Some(tab) = assignment.tab() else {
        return false;
    };
    if target == tab {
        return true;
    }
    if context.tabs.browsing_context_group(target) != context.tabs.browsing_context_group(tab) {
        return false;
    }
    context.tabs.opener(target) == Some(tab) || context.tabs.opener(tab) == Some(target)
}

// https://html.spec.whatwg.org/multipage/nav-history-apis.html#script-closable
fn spawn_window_close(
    browser: crate::browser::BrowserServices,
    tabs: TabRegistry,
    caller: TabId,
    target: TabId,
) {
    rt::spawn(async move {
        if target != caller
            && (tabs.opener(target) != Some(caller)
                || tabs.browsing_context_group(target) != tabs.browsing_context_group(caller))
        {
            return;
        }
        let Ok(tab) = browser.tab(target) else {
            return;
        };
        let script_closable = tabs.is_script_created(target)
            || matches!(
                tab.history().await,
                Ok(history) if history.entries().len() == 1
            );
        if !script_closable {
            return;
        }
        if let Err(error) = browser.close_tab_unless_canceled(target).await {
            logging::warn!(target: "browser::link", "window.close kept tab {target:?} open: {error}");
        }
    });
}

// https://html.spec.whatwg.org/multipage/nav-history-apis.html#window-open-steps
fn navigable_popup_url(url: Url) -> Option<Url> {
    matches!(url.scheme(), "about" | "blob" | "http" | "https").then_some(url)
}

fn window_initiator(
    tabs: &TabRegistry,
    assignment: &Assignment,
    source: renderer::NavigationSource,
    opener: renderer::OpenerPolicy,
) -> Result<crate::actor::NavigationInitiator, RendererViolation> {
    let renderer::NavigationSource {
        origin: claim,
        referrer,
        referrer_policy,
        frame: _,
        secure_context,
        user_activated,
    } = source;
    // https://w3c.github.io/webappsec-referrer-policy/#determine-requests-referrer
    let origin = match assignment.authorize_origin(tabs, &claim) {
        Some(origin) => origin,
        None if claim.is_opaque() => url::Origin::new_opaque(),
        None => return Err(RendererViolation),
    };
    let referrer = assignment
        .allows_url(tabs, &referrer)
        .then_some(referrer)
        .filter(|referrer| referrer.origin() == origin);
    // https://html.spec.whatwg.org/multipage/nav-history-apis.html#window-open-steps
    let referrer_policy = if opener == renderer::OpenerPolicy::NoReferrer {
        net::ReferrerPolicy::NoReferrer
    } else {
        referrer_policy
    };
    Ok(crate::actor::NavigationInitiator {
        client: origin.clone(),
        origin,
        referrer,
        referrer_policy,
        secure_context,
        user_activated,
        download: false,
    })
}

#[derive(Clone, Copy)]
struct WindowRouter<'a> {
    context: &'a ServiceContext,
    assignment: &'a Arc<Assignment>,
    request: RequestId,
}

enum WindowOpenPlan {
    Refused,
    Open(Box<crate::browser::OpenWindowOptions>),
}

// https://html.spec.whatwg.org/multipage/nav-history-apis.html#window-open-steps
struct WindowOpenRequest {
    url: Option<Url>,
    // https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#submit-as-entity-body
    payload: renderer::NavigationPayload,
    target: renderer::TargetName,
    opener: renderer::OpenerPolicy,
    source: renderer::NavigationSource,
}

fn plan_window_open(
    context: &ServiceContext,
    assignment: &Assignment,
    request: WindowOpenRequest,
    opener_assignment: Option<Arc<Assignment>>,
) -> Result<WindowOpenPlan, RendererViolation> {
    let WindowOpenRequest {
        url,
        payload,
        target,
        opener,
        source,
    } = request;
    if matches!(
        target,
        renderer::TargetName::Current | renderer::TargetName::Parent | renderer::TargetName::Top
    ) || !target.is_canonical()
    {
        return Err(RendererViolation);
    }
    // https://html.spec.whatwg.org/multipage/browsers.html#sandboxed-auxiliary-navigation-browsing-context-flag
    let Some(tab) = assignment.tab() else {
        return Err(RendererViolation);
    };
    let Some(active) = context
        .tabs
        .caller_sandbox(tab, assignment.id(), source.frame)
    else {
        return Ok(WindowOpenPlan::Refused);
    };
    if active.blocks_auxiliary_navigation() {
        logging::debug!(
            target: "browser::tabs",
            "window.open refused: the browser's sandbox set blocks auxiliary navigation"
        );
        return Err(RendererViolation);
    }
    let url = match url {
        Some(url) => {
            let Some(url) = navigable_popup_url(url) else {
                return Ok(WindowOpenPlan::Refused);
            };
            Some(assignment.page_url(url))
        }
        None => None,
    };
    let calling_frame = source.frame;
    let initiator = window_initiator(&context.tabs, assignment, source, opener)?;
    // https://html.spec.whatwg.org/multipage/browsers.html#sandbox-propagates-to-auxiliary-browsing-contexts-flag
    let popup_sandbox = active.auxiliary_flags();
    Ok(WindowOpenPlan::Open(Box::new(
        crate::browser::OpenWindowOptions {
            url,
            payload,
            target,
            source: Some(tab),
            source_frame: calling_frame,
            opener,
            initiator,
            popup_sandbox,
            opener_assignment,
        },
    )))
}

async fn open_browser_window(
    context: &ServiceContext,
    assignment: &Assignment,
    options: Box<crate::browser::OpenWindowOptions>,
) -> Option<renderer::OpenedWindow> {
    let window = context
        .browser
        .open_window(*options)
        .await
        .ok()
        .map(|opened| renderer::OpenedWindow {
            id: opened.handle.id().window(),
            local: opened.local,
        });
    if let (Some(opened), Some(tab)) = (&window, assignment.tab()) {
        context
            .tabs
            .emit(tab, crate::actor::TabEvent::WindowOpened(opened.id.get()));
    }
    window
}

fn sync_window_open(
    context: &ServiceContext,
    assignment: &Arc<Assignment>,
    url: Option<Url>,
    payload: renderer::NavigationPayload,
    target: renderer::TargetName,
    opener: renderer::OpenerPolicy,
    source: renderer::NavigationSource,
) -> Option<ServicePayload> {
    let plan = plan_window_open(
        context,
        assignment,
        WindowOpenRequest {
            url,
            payload,
            target,
            opener,
            source,
        },
        Some(Arc::clone(assignment)),
    )
    .ok()?;
    match plan {
        WindowOpenPlan::Refused => Some(ServicePayload::reply::<browsing::WindowOpen>(&None)),
        WindowOpenPlan::Open(options) => {
            // https://html.spec.whatwg.org/multipage/nav-history-apis.html#window-open-steps — an embedded renderer waits for the browser to create the popup's tab instead of dropping the window.
            let window = wait_for_host(
                &context.kill,
                Some(SYNC_HOST_CALL_TIMEOUT),
                open_browser_window(context, assignment, options),
            )
            .flatten();
            Some(ServicePayload::reply::<browsing::WindowOpen>(&window))
        }
    }
}

// https://html.spec.whatwg.org/multipage/webappapis.html#event-loop-processing-model — a browser that is shutting down must end the wait instead of leaking the renderer thread.
fn wait_for_host<T>(
    kill: &watch::Sender<bool>,
    limit: Option<Duration>,
    future: impl Future<Output = T>,
) -> Option<T> {
    rt::block_on_until(future, limit.map(|limit| Instant::now() + limit), || {
        *kill.borrow()
    })
}

impl WindowRouter<'_> {
    async fn open(
        self,
        url: Option<Url>,
        payload: renderer::NavigationPayload,
        target: renderer::TargetName,
        opener: renderer::OpenerPolicy,
        source: renderer::NavigationSource,
    ) -> Result<(), RendererViolation> {
        let Self {
            context,
            assignment,
            request: id,
        } = self;
        let plan = plan_window_open(
            context,
            assignment,
            WindowOpenRequest {
                url,
                payload,
                target,
                opener,
                source,
            },
            Some(Arc::clone(assignment)),
        )?;
        match plan {
            WindowOpenPlan::Refused => {
                send_reply(
                    &context.responder,
                    id,
                    ServicePayload::reply::<browsing::WindowOpen>(&None),
                )
                .await
            }
            WindowOpenPlan::Open(options) => {
                let window = open_browser_window(context, assignment, options).await;
                send_reply(
                    &context.responder,
                    id,
                    ServicePayload::reply::<browsing::WindowOpen>(&window),
                )
                .await
            }
        }
    }

    async fn navigate(
        self,
        name: renderer::ContextName,
        url: Option<Url>,
        payload: renderer::NavigationPayload,
        opener: renderer::OpenerPolicy,
        source: renderer::NavigationSource,
    ) -> Result<(), RendererViolation> {
        let Self {
            context,
            assignment,
            request: id,
        } = self;
        let Some(caller) = assignment.tab() else {
            return Err(RendererViolation);
        };
        let Some(target) = context.tabs.find_by_name(caller, &name) else {
            return send_reply(
                &context.responder,
                id,
                ServicePayload::reply::<browsing::NavigateNamed>(&None),
            )
            .await;
        };
        if let Some(url) = url.and_then(navigable_popup_url) {
            // https://html.spec.whatwg.org/multipage/browsers.html#sandboxed-navigation-browsing-context-flag
            let Some(active) = context
                .tabs
                .caller_sandbox(caller, assignment.id(), source.frame)
            else {
                return send_reply(
                    &context.responder,
                    id,
                    ServicePayload::reply::<browsing::NavigateNamed>(&None),
                )
                .await;
            };
            let created_by_caller = context.tabs.opener(target) == Some(caller)
                && context.tabs.opener_frame(target) == Some(source.frame);
            if target != caller && active.blocks_navigation() && !created_by_caller {
                logging::debug!(
                    target: "browser::tabs",
                    "window.open navigation refused: a sandboxed document cannot navigate another browsing context"
                );
            } else {
                let initiator = window_initiator(&context.tabs, assignment, source, opener)?;
                if let Ok(handle) = context.browser.tab(target) {
                    let url = assignment.page_url(url);
                    rt::spawn(async move {
                        let _result = handle.goto_from(url, initiator, payload).await;
                    });
                }
            }
        }
        let tab = target.window();
        send_reply(
            &context.responder,
            id,
            ServicePayload::reply::<browsing::NavigateNamed>(&Some(tab)),
        )
        .await
    }
}

async fn route_window_call(
    context: &ServiceContext,
    assignment: &Arc<Assignment>,
    id: RequestId,
    call: BrowsingContextCall,
) -> Result<(), RendererViolation> {
    // https://w3c.github.io/ServiceWorker/#service-worker-lifetime — a client-less worker owns no browsing context, so it cannot open, name, navigate or close one.
    let Some(tab) = assignment.tab() else {
        return Err(RendererViolation);
    };
    match call {
        BrowsingContextCall::WindowOpen(browsing::WindowOpen {
            url,
            payload,
            target,
            opener,
            source,
        }) => {
            WindowRouter {
                context,
                assignment,
                request: id,
            }
            .open(url, payload, target, opener, source)
            .await?;
        }
        BrowsingContextCall::WindowName(browsing::WindowName { change }) => {
            // https://html.spec.whatwg.org/multipage/document-sequences.html#the-rules-for-choosing-a-navigable
            match context.tabs.rename(tab, change) {
                Ok(())
                | Err(
                    crate::browser::RegistryError::UnknownTab(_)
                    | crate::browser::RegistryError::TabClosed(_),
                ) => {}
            }
            send_typed_reply::<browsing::WindowName>(&context.responder, id, &()).await?;
        }
        BrowsingContextCall::NavigateNamed(browsing::NavigateNamed {
            name,
            url,
            payload,
            opener,
            source,
        }) => {
            WindowRouter {
                context,
                assignment,
                request: id,
            }
            .navigate(name, url, payload, opener, source)
            .await?;
        }
        BrowsingContextCall::FrameCreated(browsing::FrameCreated {
            frame,
            parent,
            sandbox,
        }) => {
            route_frame_created(context, assignment, id, frame, parent, sandbox).await?;
        }
        BrowsingContextCall::FrameDestroyed(browsing::FrameDestroyed { frame }) => {
            route_frame_destroyed(context, assignment, id, frame).await?;
        }
        BrowsingContextCall::WindowClose(browsing::WindowClose { window }) => {
            // https://html.spec.whatwg.org/multipage/window-object.html#dom-window-close
            send_typed_reply::<browsing::WindowClose>(&context.responder, id, &()).await?;
            if let Ok(target) = TabId::try_from(window) {
                spawn_window_close(context.browser.clone(), context.tabs.clone(), tab, target);
            }
        }
        BrowsingContextCall::WindowClosed(browsing::WindowClosed { window }) => {
            let closed = TabId::try_from(window)
                .map_or(true, |target| context.tabs.is_window_closed(tab, target));
            send_typed_reply::<browsing::WindowClosed>(&context.responder, id, &closed).await?;
        }
        BrowsingContextCall::Opener(_) => {
            let opener = context.tabs.window_opener(tab).map(TabId::window);
            send_typed_reply::<browsing::Opener>(&context.responder, id, &opener).await?;
        }
        BrowsingContextCall::DisownOpener(_) => {
            context.tabs.disown_opener(tab);
            send_typed_reply::<browsing::DisownOpener>(&context.responder, id, &()).await?;
        }
        BrowsingContextCall::Creator(_) => {
            let creator = context.tabs.opener(tab).map(TabId::window);
            send_typed_reply::<browsing::Creator>(&context.responder, id, &creator).await?;
        }
        BrowsingContextCall::WindowMessage(browsing::WindowMessage { window, message }) => {
            route_window_message(context, assignment, tab, id, window, message).await?;
        }
        BrowsingContextCall::UserPrompt(browsing::UserPrompt {
            frame,
            kind,
            message,
            default_value,
        }) => {
            spawn_user_prompt(context, tab, id, frame, kind, message, default_value);
        }
    }
    Ok(())
}

async fn route_window_message(
    context: &ServiceContext,
    assignment: &Assignment,
    sender: TabId,
    id: RequestId,
    window: renderer::WindowId,
    message: renderer::PostedMessage,
) -> Result<(), RendererViolation> {
    if !assignment.allows_message_origin(&context.tabs, &message.origin) {
        return Err(RendererViolation);
    }
    if let Ok(target) = TabId::try_from(window)
        && message_related(context, assignment, target)
    {
        let _queued = context.tabs.deliver(
            target,
            crate::actor::RemoteWindowMessage { sender, message },
        );
    }
    send_reply(
        &context.responder,
        id,
        ServicePayload::reply::<browsing::WindowMessage>(&()),
    )
    .await
}

fn spawn_user_prompt(
    context: &ServiceContext,
    tab: TabId,
    id: RequestId,
    frame: FrameId,
    kind: renderer::PromptKind,
    message: String,
    default_value: Option<String>,
) {
    // https://html.spec.whatwg.org/multipage/timers-and-user-prompts.html#simple-dialogs
    let broker = Arc::clone(context.browser.prompt_broker());
    let user_context = context.tabs.user_context(tab);
    let responder = context.responder.clone();
    let kill = context.kill.clone();
    rt::spawn(async move {
        let outcome = broker
            .open_prompt(tab, &user_context, frame, kind, message, default_value)
            .await;
        if responder
            .reply(
                id,
                ServicePayload::reply::<browsing::UserPrompt>(&outcome),
                Queue::Data,
            )
            .await
            .is_err()
        {
            let _ = kill.send(true);
        }
    });
}

async fn route_frame_created(
    context: &ServiceContext,
    assignment: &Assignment,
    id: RequestId,
    frame: FrameId,
    parent: FrameId,
    sandbox: renderer::SandboxFlags,
) -> Result<(), RendererViolation> {
    let Some(tab) = assignment.tab() else {
        return Err(RendererViolation);
    };
    match context
        .tabs
        .register_frame(tab, frame, parent, sandbox, assignment.id())
    {
        Ok(false) => return Err(RendererViolation),
        Ok(true)
        | Err(
            crate::browser::RegistryError::UnknownTab(_)
            | crate::browser::RegistryError::TabClosed(_),
        ) => {}
    }
    send_reply(
        &context.responder,
        id,
        ServicePayload::reply::<browsing::FrameCreated>(&()),
    )
    .await
}

async fn route_frame_destroyed(
    context: &ServiceContext,
    assignment: &Assignment,
    id: RequestId,
    frame: FrameId,
) -> Result<(), RendererViolation> {
    let Some(tab) = assignment.tab() else {
        return Err(RendererViolation);
    };
    match context.tabs.remove_frame(tab, frame) {
        Ok(true) => assignment.refresh_grants(&context.tabs),
        Ok(false) => return Err(RendererViolation),
        Err(
            crate::browser::RegistryError::UnknownTab(_)
            | crate::browser::RegistryError::TabClosed(_),
        ) => {}
    }
    send_reply(
        &context.responder,
        id,
        ServicePayload::reply::<browsing::FrameDestroyed>(&()),
    )
    .await
}

struct StorageRouter<'a> {
    context: &'a ServiceContext,
    assignment: RendererAssignmentId,
    authority: &'a Assignment,
}

impl StorageRouter<'_> {
    fn route(&self, call: StorageCall) -> Result<ServicePayload, RendererViolation> {
        match call {
            StorageCall::Get(storage::Get { kind, origin, key }) => {
                let origin = self.key(&origin)?;
                Ok(self.get(kind, &origin, &key))
            }
            StorageCall::Keys(storage::Keys { kind, origin }) => {
                let origin = self.key(&origin)?;
                Ok(self.keys(kind, &origin))
            }
            StorageCall::Set(storage::Set {
                kind,
                origin,
                url,
                key,
                value,
                source,
            }) => {
                let origin = self.key(&origin)?;
                self.set(kind, &origin, &url, &key, &value, source)
            }
            StorageCall::Remove(storage::Remove {
                kind,
                origin,
                url,
                key,
                source,
            }) => {
                let origin = self.key(&origin)?;
                self.remove(kind, &origin, &url, &key, source)
            }
            StorageCall::Clear(storage::Clear {
                kind,
                origin,
                url,
                source,
            }) => {
                let origin = self.key(&origin)?;
                self.clear(kind, &origin, &url, source)
            }
            StorageCall::RemoteSessionGet(storage::RemoteSessionGet {
                window,
                origin,
                key,
            }) => {
                let origin = self.key(&origin)?;
                Ok(self.remote_session_get(window, &origin, &key))
            }
            StorageCall::CookieGet(storage::CookieGet {
                url,
                partition_key: _,
            }) => self.cookie_get(&url),
            StorageCall::CookieSet(storage::CookieSet {
                value,
                url,
                partition_key: _,
            }) => self.cookie_set(&value, &url),
            StorageCall::CookieStoreGet(storage::CookieStoreGet {
                url,
                partition_key: _,
            }) => self.cookie_store_get(&url),
            StorageCall::CookieStoreSet(storage::CookieStoreSet {
                write,
                url,
                partition_key: _,
            }) => self.cookie_store_set(&write, &url),
            StorageCall::BlobCreate(storage::BlobCreate {
                scope,
                origin,
                contents,
                content_type,
            }) => self.blob_create(scope, &origin, contents, content_type),
            StorageCall::BlobResolve(storage::BlobResolve {
                scope,
                origin,
                requester,
                url,
            }) => self.blob_resolve(scope, &origin, requester, &url),
            StorageCall::BlobSameOrigin(storage::BlobSameOrigin { scope, origin, url }) => {
                self.blob_same_origin(scope, &origin, &url)
            }
            StorageCall::BlobRevoke(storage::BlobRevoke { scope, origin, url }) => {
                self.blob_revoke(scope, &origin, &url)
            }
            StorageCall::BlobUnload(storage::BlobUnload { scope }) => Ok(self.blob_unload(scope)),
        }
    }

    fn blob_create(
        &self,
        scope: u64,
        origin: &renderer::SerializedOrigin,
        contents: Vec<u8>,
        content_type: String,
    ) -> Result<ServicePayload, RendererViolation> {
        let environment = self.blob_environment(scope, origin)?;
        let url = self
            .authority
            .partition
            .object_urls
            .create(environment, contents, content_type)
            .ok();
        Ok(ServicePayload::reply::<storage::BlobCreate>(&url))
    }

    fn blob_resolve(
        &self,
        scope: u64,
        origin: &renderer::SerializedOrigin,
        requester: renderer::BlobRequester,
        url: &str,
    ) -> Result<ServicePayload, RendererViolation> {
        let environment = self.blob_environment(scope, origin)?;
        let record = self
            .authority
            .partition
            .object_urls
            .resolve(&environment, requester, url);
        Ok(ServicePayload::reply::<storage::BlobResolve>(&record))
    }

    fn blob_same_origin(
        &self,
        scope: u64,
        origin: &renderer::SerializedOrigin,
        url: &str,
    ) -> Result<ServicePayload, RendererViolation> {
        let environment = self.blob_environment(scope, origin)?;
        let same_origin = self
            .authority
            .partition
            .object_urls
            .is_same_origin(&environment, url);
        Ok(ServicePayload::reply::<storage::BlobSameOrigin>(
            &same_origin,
        ))
    }

    fn blob_revoke(
        &self,
        scope: u64,
        origin: &renderer::SerializedOrigin,
        url: &str,
    ) -> Result<ServicePayload, RendererViolation> {
        let environment = self.blob_environment(scope, origin)?;
        self.authority
            .partition
            .object_urls
            .revoke(&environment, url);
        Ok(ServicePayload::reply::<storage::BlobRevoke>(&()))
    }

    fn blob_unload(&self, scope: u64) -> ServicePayload {
        self.authority
            .partition
            .object_urls
            .unload_scope(self.assignment, scope);
        ServicePayload::reply::<storage::BlobUnload>(&())
    }

    // https://w3c.github.io/FileAPI/#blob-url-entry-environment
    fn blob_environment(
        &self,
        scope: u64,
        claim: &renderer::SerializedOrigin,
    ) -> Result<
        webstorage::BlobEnvironment<crate::wire::RendererAssignmentId, Site>,
        RendererViolation,
    > {
        let origin = match self.authority.authorize_origin(&self.context.tabs, claim) {
            Some(origin) => Some(origin),
            None if claim.is_opaque() => None,
            None => return Err(RendererViolation),
        };
        Ok(webstorage::BlobEnvironment {
            owner: self.assignment,
            scope,
            origin,
            top_level_site: self.authority.site.clone(),
        })
    }

    fn remote_session_get(
        &self,
        window: renderer::WindowId,
        origin: &StorageKey,
        key: &str,
    ) -> ServicePayload {
        let value = TabId::try_from(window)
            .ok()
            .filter(|target| message_related(self.context, self.authority, *target))
            .and_then(|target| self.context.sessions.get(target, origin, key));
        ServicePayload::reply::<storage::RemoteSessionGet>(&value)
    }

    // https://chromium.googlesource.com/chromium/src/+/main/docs/process_model_and_site_isolation.md#process-locks
    // https://privacycg.github.io/CHIPS/
    fn cookie_get(&self, url: &str) -> Result<ServicePayload, RendererViolation> {
        let url = self.authorize_cookie_url(url)?;
        let partition_key = self.authority.partition_key(&self.context.tabs);
        let cookies = self
            .authority
            .partition
            .cookies
            .cookies_for(&url, partition_key.as_deref());
        Ok(ServicePayload::reply::<storage::CookieGet>(&cookies))
    }

    fn cookie_set(&self, value: &str, url: &str) -> Result<ServicePayload, RendererViolation> {
        let url = self.authorize_cookie_url(url)?;
        let partition_key = self.authority.partition_key(&self.context.tabs);
        self.authority
            .partition
            .cookies
            .set_cookie(value, &url, partition_key.as_deref());
        Ok(ServicePayload::reply::<storage::CookieSet>(&()))
    }

    fn cookie_store_get(&self, url: &str) -> Result<ServicePayload, RendererViolation> {
        let url = self.authorize_cookie_url(url)?;
        let partition_key = self.authority.partition_key(&self.context.tabs);
        let records = self
            .authority
            .partition
            .cookies
            .cookie_store_records(&url, partition_key.as_deref());
        Ok(ServicePayload::reply::<storage::CookieStoreGet>(&records))
    }

    fn cookie_store_set(
        &self,
        write: &net::ScriptCookieWrite,
        url: &str,
    ) -> Result<ServicePayload, RendererViolation> {
        let url = self.authorize_cookie_url(url)?;
        let partition_key = self.authority.partition_key(&self.context.tabs);
        self.authority
            .partition
            .cookies
            .cookie_store_store(write, &url, partition_key.as_deref());
        Ok(ServicePayload::reply::<storage::CookieStoreSet>(&()))
    }

    fn key(&self, origin: &renderer::SerializedOrigin) -> Result<StorageKey, RendererViolation> {
        self.authority
            .storage_key(&self.context.tabs, origin)
            .ok_or(RendererViolation)
    }

    fn authorize_cookie_url(&self, url: &str) -> Result<Url, RendererViolation> {
        Url::parse(url)
            .ok()
            .filter(|parsed| self.authority.allows_url(&self.context.tabs, parsed))
            .ok_or(RendererViolation)
    }

    fn authorize_storage_event_url(&self, url: &str) -> Result<(), RendererViolation> {
        Url::parse(url)
            .ok()
            .filter(|parsed| {
                matches!(parsed.scheme(), "about" | "data")
                    || self.authority.allows_url(&self.context.tabs, parsed)
            })
            .map(|_| ())
            .ok_or(RendererViolation)
    }

    fn get(&self, kind: StorageKind, origin: &StorageKey, key: &str) -> ServicePayload {
        let value = match kind {
            StorageKind::Local => self.authority.partition.local_storage.get(origin, key),
            StorageKind::Session => self
                .authority
                .tab()
                .and_then(|tab| self.context.sessions.get(tab, origin, key)),
            StorageKind::IndexedDb => self.authority.partition.indexed_db.get(origin, key),
        };
        ServicePayload::reply::<storage::Get>(&value)
    }

    fn keys(&self, kind: StorageKind, origin: &StorageKey) -> ServicePayload {
        let keys = match kind {
            StorageKind::Local => self.authority.partition.local_storage.keys(origin),
            StorageKind::Session => self
                .authority
                .tab()
                .map_or_else(Vec::new, |tab| self.context.sessions.keys(tab, origin)),
            StorageKind::IndexedDb => self.authority.partition.indexed_db.keys(origin),
        };
        ServicePayload::reply::<storage::Keys>(&keys)
    }

    fn set(
        &self,
        kind: StorageKind,
        origin: &StorageKey,
        url: &str,
        key: &str,
        value: &str,
        source: ExecutionTarget,
    ) -> Result<ServicePayload, RendererViolation> {
        self.authorize_storage_event_url(url)?;
        let change = match kind {
            StorageKind::Local => self
                .authority
                .partition
                .local_storage
                .set(origin, key, value),
            StorageKind::Session => {
                let tab = self.authority.tab().ok_or(RendererViolation)?;
                self.context.sessions.set(tab, origin, key, value)
            }
            StorageKind::IndexedDb => self.authority.partition.indexed_db.set(origin, key, value),
        };
        self.publish(
            source,
            kind,
            origin,
            url,
            change.as_ref().ok().and_then(Option::as_ref),
        );
        Ok(ServicePayload::reply::<storage::Set>(&change))
    }

    fn remove(
        &self,
        kind: StorageKind,
        origin: &StorageKey,
        url: &str,
        key: &str,
        source: ExecutionTarget,
    ) -> Result<ServicePayload, RendererViolation> {
        self.authorize_storage_event_url(url)?;
        let change = match kind {
            StorageKind::Local => self.authority.partition.local_storage.remove(origin, key),
            StorageKind::Session => {
                let tab = self.authority.tab().ok_or(RendererViolation)?;
                self.context.sessions.remove(tab, origin, key)
            }
            StorageKind::IndexedDb => self.authority.partition.indexed_db.remove(origin, key),
        };
        self.publish(source, kind, origin, url, change.as_ref());
        Ok(ServicePayload::reply::<storage::Remove>(&change))
    }

    fn clear(
        &self,
        kind: StorageKind,
        origin: &StorageKey,
        url: &str,
        source: ExecutionTarget,
    ) -> Result<ServicePayload, RendererViolation> {
        self.authorize_storage_event_url(url)?;
        let change = match kind {
            StorageKind::Local => self.authority.partition.local_storage.clear(origin),
            StorageKind::Session => {
                let tab = self.authority.tab().ok_or(RendererViolation)?;
                self.context.sessions.clear(tab, origin)
            }
            StorageKind::IndexedDb => self.authority.partition.indexed_db.clear(origin),
        };
        self.publish(source, kind, origin, url, change.as_ref());
        Ok(ServicePayload::reply::<storage::Clear>(&change))
    }

    fn publish(
        &self,
        source: ExecutionTarget,
        kind: StorageKind,
        origin: &StorageKey,
        url: &str,
        change: Option<&StorageChange>,
    ) {
        let Some(change) = change else {
            return;
        };
        if kind == StorageKind::Local {
            broadcast_local_storage_event(
                &self.authority.partition,
                self.assignment,
                source,
                origin,
                url,
                change,
            );
        }
    }
}

async fn route_storage_call(
    context: &ServiceContext,
    assignment: RendererAssignmentId,
    authority: &Assignment,
    id: RequestId,
    call: StorageCall,
) -> Result<(), RendererViolation> {
    let reply = StorageRouter {
        context,
        assignment,
        authority,
    }
    .route(call)?;
    send_reply(&context.responder, id, reply).await
}

struct SyncRouter {
    context: ServiceContext,
}

impl SyncServiceHost for SyncRouter {
    fn call(&self, assignment: RendererAssignmentId, call: ServiceCall) -> Option<ServicePayload> {
        self.context.sync_call(assignment, call)
    }

    fn clock(&self) -> rt::Clock {
        self.context.clock.clone()
    }
}

impl ServiceContext {
    fn sync_call(
        &self,
        assignment: RendererAssignmentId,
        call: ServiceCall,
    ) -> Option<ServicePayload> {
        let authority = self
            .registry
            .resolve(assignment)
            .filter(|authority| authority.hosted_by(self.renderer));
        let Some(authority) = authority else {
            return Some(ServicePayload::released());
        };
        match call {
            ServiceCall::Storage(call) => StorageRouter {
                context: self,
                assignment,
                authority: &authority,
            }
            .route(call)
            .ok(),
            ServiceCall::Messaging(MessagingCall::BroadcastPost(messaging::BroadcastPost {
                origin,
                name,
                payload,
                channel,
            })) => {
                let origin = authority.storage_key(&self.tabs, &origin)?;
                authority
                    .partition
                    .events
                    .broadcast(&ContextEvent::Broadcast(BroadcastMessage {
                        origin,
                        name,
                        payload,
                        source: (assignment, channel),
                    }));
                Some(ServicePayload::reply::<messaging::BroadcastPost>(&()))
            }
            ServiceCall::ServiceWorker(call) => {
                route_service_worker_call(self, &authority, call).ok()
            }
            ServiceCall::BrowsingContext(call) => self.sync_window_call(&authority, call),
            ServiceCall::ScriptCache(call) => {
                let partition = authority.partition_key(&self.tabs);
                let cache = &*authority.partition.script_cache;
                Some(match call {
                    ScriptCacheCall::Load(script_cache::Load { key }) => ServicePayload::reply::<
                        script_cache::Load,
                    >(
                        &load_script(cache, partition.as_deref(), &key),
                    ),
                    ScriptCacheCall::Store(script_cache::Store { key, bytecode }) => {
                        store_script(cache, partition.as_deref(), &key, bytecode);
                        ServicePayload::reply::<script_cache::Store>(&())
                    }
                })
            }
            // https://websockets.spec.whatwg.org/#concept-websocket-establish — establishment spawns on the browser runtime, so a synchronous host call leaves it to the asynchronous service path.
            ServiceCall::WebSocket(_)
            | ServiceCall::Network(NetworkCall::ReadBody(_) | NetworkCall::SendUpload(_)) => None,
            ServiceCall::Extension(Extension {
                context: extension_context,
                caller,
                call,
            }) => Some(ServicePayload::reply::<Extension>(&self.extension_call(
                &authority,
                extension_context,
                caller,
                call,
            ))),
            ServiceCall::ContentScripts(ContentScripts { frame, url }) => {
                Some(ServicePayload::reply::<ContentScripts>(
                    &self.document_content_scripts(&authority, frame, &url),
                ))
            }
            ServiceCall::Network(NetworkCall::CancelStream(network::CancelStream { id })) => {
                authority.network.cancel_stream(assignment, id);
                Some(ServicePayload::reply::<network::CancelStream>(&()))
            }
            // https://fetch.spec.whatwg.org/#concept-http-network-fetch — a chunk may take arbitrarily long to move, so bodies only pass through the asynchronous service path.
            ServiceCall::Network(NetworkCall::Dial(network::Dial(request))) => {
                if request.url.scheme() != crate::extension::EXTENSION_SCHEME
                    || !destination_matches_policy(&request)
                    || request.policy == renderer::RequestPolicy::FrameLoad
                {
                    return Some(ServicePayload::reply::<network::Dial>(&Err(
                        renderer::DialFailure::Connect,
                    )));
                }
                let initiator = match authority.authorize_origin(&self.tabs, &request.initiator) {
                    Some(initiator) => initiator,
                    None if request.initiator.is_opaque() => url::Origin::new_opaque(),
                    None => {
                        return Some(ServicePayload::reply::<network::Dial>(&Err(
                            renderer::DialFailure::Connect,
                        )));
                    }
                };
                Some(ServicePayload::reply::<network::Dial>(
                    &authority.network.extension_dial_sync(&request, &initiator),
                ))
            }
            ServiceCall::Network(NetworkCall::CancelDial(_)) => {
                Some(ServicePayload::reply::<network::CancelDial>(&()))
            }
        }
    }

    fn sync_frame_created(
        &self,
        assignment: &Assignment,
        frame: FrameId,
        parent: FrameId,
        sandbox: renderer::SandboxFlags,
    ) -> Option<ServicePayload> {
        // https://w3c.github.io/ServiceWorker/#service-worker-lifetime — a client-less worker owns no browsing context.
        let tab = assignment.tab()?;
        match self
            .tabs
            .register_frame(tab, frame, parent, sandbox, assignment.id())
        {
            Ok(true)
            | Err(
                crate::browser::RegistryError::UnknownTab(_)
                | crate::browser::RegistryError::TabClosed(_),
            ) => Some(ServicePayload::reply::<browsing::FrameCreated>(&())),
            Ok(false) => None,
        }
    }

    fn sync_frame_destroyed(
        &self,
        assignment: &Assignment,
        frame: FrameId,
    ) -> Option<ServicePayload> {
        let tab = assignment.tab()?;
        match self.tabs.remove_frame(tab, frame) {
            Ok(true) => {
                assignment.refresh_grants(&self.tabs);
                Some(ServicePayload::reply::<browsing::FrameDestroyed>(&()))
            }
            Err(
                crate::browser::RegistryError::UnknownTab(_)
                | crate::browser::RegistryError::TabClosed(_),
            ) => Some(ServicePayload::reply::<browsing::FrameDestroyed>(&())),
            Ok(false) => None,
        }
    }

    fn extension_call(
        &self,
        assignment: &Arc<Assignment>,
        context: ExtensionContext,
        target: ExecutionTarget,
        call: ExtensionApiCall,
    ) -> ExtensionApiReply {
        let caller = match self.extension_caller(assignment, context, target) {
            Ok(caller) => caller,
            Err(reply) => return reply,
        };
        let extension = caller.extension;
        let kind = caller.kind;
        let reply = match call {
            // https://developer.chrome.com/docs/extensions/reference/api/scripting — a call that targets a tab names its frames against the browser's own commit records, so the browser answers it where it can reach the tab registry.
            ExtensionApiCall::Scripting(ScriptingApiCall::ExecuteScript(injection)) => {
                self.scripting_execute(&caller, &injection)
            }
            ExtensionApiCall::Scripting(ScriptingApiCall::InsertCss(injection)) => {
                self.scripting_css(&caller, &injection, CssAction::Insert)
            }
            ExtensionApiCall::Scripting(ScriptingApiCall::RemoveCss(injection)) => {
                self.scripting_css(&caller, &injection, CssAction::Remove)
            }
            ExtensionApiCall::UserScripts(UserScriptsApiCall::Execute(injection)) => {
                self.user_scripts_execute(&caller, &injection)
            }
            ExtensionApiCall::Offscreen(OffscreenApiCall::CreateDocument {
                url,
                reasons,
                justification,
            }) => self.offscreen_create(&caller, &url, &reasons, &justification),
            ExtensionApiCall::Offscreen(OffscreenApiCall::CloseDocument) => {
                self.offscreen_close(&caller)
            }
            ExtensionApiCall::Offscreen(OffscreenApiCall::HasDocument) => {
                self.offscreen_has(&caller)
            }
            // https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts#understand-content-script-capabilities — a content script never sees the browser's tab or window surface.
            ExtensionApiCall::Tabs(_)
            | ExtensionApiCall::Windows(_)
            | ExtensionApiCall::Action(_)
                if kind == ExtensionContextKind::ContentScript =>
            {
                ExtensionApiReply::error("This API is not available to content scripts.")
            }
            ExtensionApiCall::Tabs(call) => TabsService {
                registry: &self.tabs,
                browser: &self.browser,
                api: &self.extension_api,
            }
            .call(&caller, call),
            ExtensionApiCall::Windows(call) => WindowsService {
                registry: &self.tabs,
                browser: &self.browser,
                api: &self.extension_api,
            }
            .call(&caller, call),
            ExtensionApiCall::Action(ActionApiCall::OpenPopup { window_id }) => {
                self.open_action_popup(&caller, window_id)
            }
            // https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts#understand-content-script-capabilities — a content script never opens the options page or reloads the extension.
            ExtensionApiCall::Runtime(RuntimeApiCall::OpenOptionsPage)
                if kind != ExtensionContextKind::ContentScript =>
            {
                self.open_options_page(extension, assignment)
            }
            ExtensionApiCall::Runtime(RuntimeApiCall::Reload)
                if kind != ExtensionContextKind::ContentScript =>
            {
                self.reload_extension(extension);
                ExtensionApiReply::Value(::extensions::StructuredValue::Null)
            }
            call => self.extension_api.dispatch(&caller, call),
        };
        assignment
            .partition
            .service_workers
            .touch_assignment(assignment.id());
        reply
    }

    fn extension_caller(
        &self,
        assignment: &Arc<Assignment>,
        context: ExtensionContext,
        target: ExecutionTarget,
    ) -> Result<ExtensionCaller, ExtensionApiReply> {
        let tab = assignment.tab();
        let (extension, kind, url, sender_frame) = match context {
            ExtensionContext::Page => {
                let Site::Extension(extension) = assignment.site else {
                    return Err(ExtensionApiReply::error("Extension context invalidated."));
                };
                // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/service_worker/service_worker_task_queue.cc — a worker owns no frame, and the browser knows which assignment it is.
                if assignment
                    .partition
                    .service_workers
                    .is_extension_worker(extension, assignment.id())
                {
                    (
                        extension,
                        ExtensionContextKind::ServiceWorker,
                        Some(extension_url(extension, "/")),
                        None,
                    )
                } else {
                    // https://developer.chrome.com/docs/extensions/reference/api/runtime#type-MessageSender — only the page's own top-level document speaks as the page.
                    let (Some(tab), ExecutionTarget::MAIN) = (tab, target) else {
                        return Err(ExtensionApiReply::error("Extension context invalidated."));
                    };
                    // https://chromium.googlesource.com/chromium/src/+/main/docs/process_model_and_site_isolation.md#process-locks — a renderer may only speak for a frame it committed in this tab.
                    let Some(hosted) = self.tabs.hosted_frame(tab, assignment.id(), FrameId::MAIN)
                    else {
                        return Err(ExtensionApiReply::error("Extension context invalidated."));
                    };
                    // https://developer.chrome.com/docs/extensions/reference/api/runtime#type-MessageSender — a document sender names the tab, not a subframe.
                    (extension, ExtensionContextKind::Document, hosted.url, None)
                }
            }
            // https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts — a web-page renderer may only speak for an extension this frame actually hosts.
            ExtensionContext::ContentScript { extension } => {
                let (Some(tab), ExecutionTarget::Frame(frame)) = (tab, target) else {
                    return Err(ExtensionApiReply::error("Extension context invalidated."));
                };
                let Some(hosted) = self.tabs.hosted_frame(tab, assignment.id(), frame) else {
                    return Err(ExtensionApiReply::error("Extension context invalidated."));
                };
                let hosted_here = hosted
                    .content_scripts
                    .iter()
                    .any(|world| world.extension == extension);
                if !hosted_here {
                    return Err(ExtensionApiReply::error("Extension context invalidated."));
                }
                // https://developer.chrome.com/docs/extensions/reference/api/runtime#type-MessageSender — only a content script sender names its frame.
                (
                    extension,
                    ExtensionContextKind::ContentScript,
                    hosted.url,
                    Some(frame.get()),
                )
            }
        };
        Ok(ExtensionCaller {
            extension,
            assignment: assignment.id(),
            tab,
            frame: sender_frame,
            url,
            kind,
        })
    }
    // https://developer.chrome.com/docs/extensions/reference/api/scripting#method-executeScript
    fn scripting_execute(
        &self,
        caller: &ExtensionCaller,
        injection: &ScriptInjection,
    ) -> ExtensionApiReply {
        if caller.kind == ExtensionContextKind::ContentScript {
            return content_script_unavailable();
        }
        if let Err(reply) = self.extension_api.require_scripting(caller) {
            return reply;
        }
        let extension = caller.extension;
        let (tab, frames) =
            match self.scripting_frames(extension, &injection.target, AccessKind::Host) {
                Ok(frames) => frames,
                Err(message) => return api_error(message),
            };
        let source = match self.script_source(extension, injection) {
            Ok(source) => source,
            Err(message) => return api_error(message),
        };
        let world = match injection.world {
            World::Main => renderer::ScriptSource::Page(source),
            World::Isolated => renderer::ScriptSource::ExtensionIsolated {
                extension,
                world: self.extension_api.extension_name(extension),
                source,
            },
            World::UserScript => {
                return api_error(
                    "The USER_SCRIPT world is only available to user scripts.".to_owned(),
                );
            }
        };
        self.spawn_script(extension, tab, frames, world)
    }

    // https://developer.chrome.com/docs/extensions/reference/api/userScripts#method-execute
    fn user_scripts_execute(
        &self,
        caller: &ExtensionCaller,
        injection: &UserScriptInjection,
    ) -> ExtensionApiReply {
        if caller.kind == ExtensionContextKind::ContentScript {
            return content_script_unavailable();
        }
        if let Err(reply) = self.extension_api.require_user_scripts(caller) {
            return reply;
        }
        let extension = caller.extension;
        if let Err(message) = validate_world_id(injection.world_id.as_deref()) {
            return api_error(message);
        }
        let (tab, frames) =
            match self.scripting_frames(extension, &injection.target, AccessKind::Page) {
                Ok(frames) => frames,
                Err(message) => return api_error(message),
            };
        let sources = match self
            .extension_api
            .resolve_user_script_sources(extension, &injection.js)
        {
            Ok(sources) => sources,
            Err(message) => return api_error(message),
        };
        let world = renderer::ScriptSource::ExtensionUserScript {
            extension,
            world: user_script_world_name(
                &self.extension_api.extension_name(extension),
                injection.world_id.as_deref().filter(|id| !id.is_empty()),
            ),
            source: match eval_script(&sources.join("\n")) {
                Ok(source) => source,
                Err(message) => return api_error(message),
            },
        };
        self.spawn_script(extension, tab, frames, world)
    }

    // https://developer.chrome.com/docs/extensions/reference/api/scripting#method-insertCSS
    fn scripting_css(
        &self,
        caller: &ExtensionCaller,
        injection: &CssInjection,
        action: CssAction,
    ) -> ExtensionApiReply {
        if caller.kind == ExtensionContextKind::ContentScript {
            return content_script_unavailable();
        }
        if let Err(reply) = self.extension_api.require_scripting(caller) {
            return reply;
        }
        let extension = caller.extension;
        let (tab, frames) =
            match self.scripting_frames(extension, &injection.target, AccessKind::Host) {
                Ok(frames) => frames,
                Err(message) => return api_error(message),
            };
        let items = match self.css_items(extension, injection) {
            Ok(items) => items,
            Err(message) => return api_error(message),
        };
        let origin = injection.origin;
        let request_id = self.extension_api.next_id();
        let api = Arc::clone(&self.extension_api);
        let browser = self.browser.clone();
        rt::spawn(async move {
            let error = apply_css(&browser, tab, &frames, &items, origin, action).await;
            match error {
                Some(message) => api.resolve_pending(extension, request_id, None, Some(message)),
                None => api.resolve_pending(
                    extension,
                    request_id,
                    Some(::extensions::StructuredValue::Null),
                    None,
                ),
            }
        });
        ExtensionApiReply::Pending(request_id)
    }

    fn css_items(
        &self,
        extension: ::extensions::ExtensionId,
        injection: &CssInjection,
    ) -> Result<Vec<(u64, String)>, String> {
        let origin = injection.origin;
        match (&injection.css, &injection.files) {
            (Some(_), Some(_)) | (None, None) => {
                Err("Exactly one of 'css' and 'files' must be specified.".to_owned())
            }
            (Some(css), None) => Ok(vec![(
                css_id(extension, origin, &[css.as_str()]),
                css.clone(),
            )]),
            (None, Some(files)) => {
                if files.is_empty() {
                    return Err("At least one file must be specified.".to_owned());
                }
                check_duplicate_files(files)?;
                let bodies = self.extension_api.resolve_script_files(extension, files)?;
                let mut items = Vec::with_capacity(files.len());
                for (file, body) in files.iter().zip(bodies) {
                    items.push((css_id(extension, origin, &[file.as_str()]), body));
                }
                Ok(items)
            }
        }
    }

    fn script_source(
        &self,
        extension: ::extensions::ExtensionId,
        injection: &ScriptInjection,
    ) -> Result<String, String> {
        if injection.func.is_some() && injection.function.is_some() {
            return Err(
                "Both 'func' and 'function' were specified. Only 'func' should be used.".to_owned(),
            );
        }
        let function = injection.func.as_deref().or(injection.function.as_deref());
        match (function, &injection.files) {
            (Some(function), None) => {
                let args = injection.args.clone().unwrap_or_default();
                let args = serde_json::to_string(&args)
                    .map_err(|_| "Could not serialize the arguments.".to_owned())?;
                Ok(format!("({function}).apply(undefined, {args})"))
            }
            (Some(_), Some(_)) => {
                Err("Exactly one of 'func' and 'files' must be specified".to_owned())
            }
            (None, Some(files)) => {
                if files.is_empty() {
                    return Err("At least one file must be specified.".to_owned());
                }
                if injection.args.as_ref().is_some_and(|args| !args.is_empty()) {
                    return Err("'args' may not be used with file injections.".to_owned());
                }
                check_duplicate_files(files)?;
                let body = self
                    .extension_api
                    .resolve_script_files(extension, files)?
                    .join("\n");
                eval_script(&body)
            }
            (None, None) => Err("Exactly one of 'func' and 'files' must be specified".to_owned()),
        }
    }

    // https://developer.chrome.com/docs/extensions/reference/api/scripting#type-InjectionTarget — a target names frames by the browser's own commit records, never by a value the renderer supplies.
    fn scripting_frames(
        &self,
        extension: ::extensions::ExtensionId,
        target: &InjectionTarget,
        access: AccessKind,
    ) -> Result<(TabId, Vec<crate::frames::FrameInfo>), String> {
        let tab_id = target.tab_id;
        let tab = TabId::try_from(tab_id)
            .ok()
            .ok_or_else(|| format!("No tab with id: {tab_id}"))?;
        if self.browser.tab(tab).is_err() {
            return Err(format!("No tab with id: {tab_id}"));
        }
        let frames = self.tabs.frame_snapshot(tab);
        let Some(main) = frames.iter().find(|frame| frame.id == FrameId::MAIN) else {
            return Err(format!("No tab with id: {tab_id}"));
        };
        if !self.scripting_frame_allowed(extension, tab, &main.url) {
            return Err(access.message(&main.url));
        }
        if target.all_frames && (target.frame_ids.is_some() || target.document_ids.is_some()) {
            return Err(
                "Cannot specify 'allFrames' if either 'frameIds' or 'documentIds' is specified."
                    .to_owned(),
            );
        }
        if target.frame_ids.is_some() && target.document_ids.is_some() {
            return Err("Cannot specify both 'frameIds' and 'documentIds'.".to_owned());
        }
        if let Some(ids) = &target.frame_ids {
            let mut selected = Vec::with_capacity(ids.len());
            for id in ids {
                let frame = frames
                    .iter()
                    .find(|frame| frame.id.to_wire() == *id)
                    .ok_or_else(|| format!("No frame with id {id} in tab with id {tab_id}"))?;
                if !self.scripting_frame_allowed(extension, tab, &frame.url) {
                    return Err(access.message(&frame.url));
                }
                if !selected
                    .iter()
                    .any(|existing: &crate::frames::FrameInfo| existing.id == frame.id)
                {
                    selected.push(frame.clone());
                }
            }
            return Ok((tab, selected));
        }
        if let Some(ids) = &target.document_ids {
            let mut selected = Vec::with_capacity(ids.len());
            for id in ids {
                let frame = frames
                    .iter()
                    .find(|frame| frame.document_id == *id)
                    .ok_or_else(|| format!("No document with id {id} in tab with id {tab_id}"))?;
                if !self.scripting_frame_allowed(extension, tab, &frame.url) {
                    return Err(access.message(&frame.url));
                }
                if !selected
                    .iter()
                    .any(|existing: &crate::frames::FrameInfo| existing.id == frame.id)
                {
                    selected.push(frame.clone());
                }
            }
            return Ok((tab, selected));
        }
        if target.all_frames {
            return Ok((
                tab,
                frames
                    .into_iter()
                    .filter(|frame| self.scripting_frame_allowed(extension, tab, &frame.url))
                    .collect(),
            ));
        }
        Ok((tab, vec![main.clone()]))
    }

    fn scripting_frame_allowed(
        &self,
        extension: ::extensions::ExtensionId,
        tab: TabId,
        url: &str,
    ) -> bool {
        let Ok(url) = Url::parse(url) else {
            return false;
        };
        self.extension_api
            .scripting_frame_allowed(extension, tab, &url)
    }

    fn spawn_script(
        &self,
        extension: ::extensions::ExtensionId,
        tab: TabId,
        frames: Vec<crate::frames::FrameInfo>,
        source: renderer::ScriptSource<String>,
    ) -> ExtensionApiReply {
        // https://developer.chrome.com/docs/extensions/reference/api/scripting#method-executeScript — a script injected into the isolated world joins that extension's content-script worlds, so its chrome.runtime calls name a context the browser hosts and tabs.sendMessage reaches the listeners it registers.
        if let renderer::ScriptSource::ExtensionIsolated { .. } = &source {
            let world = crate::frames::ContentScriptWorld {
                extension,
                name: self.extension_api.extension_name(extension),
            };
            for frame in &frames {
                let mut worlds = self.tabs.content_scripts(tab, frame.id);
                if !worlds.contains(&world) {
                    worlds.push(world.clone());
                    if self.tabs.set_content_scripts(tab, frame.id, worlds).is_ok() {
                        self.tabs.emit(
                            tab,
                            crate::actor::TabEvent::ContentScriptWorld {
                                frame: frame.id,
                                extension,
                                name: world.name.clone(),
                            },
                        );
                    }
                }
                if let Some(host) = self.tabs.frame_host(tab, frame.id)
                    && let Some(assignment) = self.registry.live_assignment(host)
                {
                    assignment.subscribe_content_script(extension);
                }
            }
        }
        let request_id = self.extension_api.next_id();
        let api = Arc::clone(&self.extension_api);
        let browser = self.browser.clone();
        rt::spawn(async move {
            let mut results = Vec::with_capacity(frames.len());
            for frame in frames {
                let frame_id = frame.id.get();
                let entry = match browser.tab(tab) {
                    Ok(handle) => match handle
                        .execute_script(crate::actor::ExecuteScriptOptions {
                            target: ExecutionTarget::Frame(frame.id),
                            source: source.as_ref(),
                            timeout: None,
                        })
                        .await
                    {
                        Ok(value) => InjectionResult {
                            document_id: frame.document_id.clone(),
                            frame_id,
                            result: Some(structured_value(value)),
                            error: None,
                        },
                        // https://developer.chrome.com/docs/extensions/reference/api/scripting#method-executeScript — a script that throws still answers that frame, with a null result.
                        Err(TabError::Script(_)) => InjectionResult {
                            document_id: frame.document_id.clone(),
                            frame_id,
                            result: Some(StructuredValue::Null),
                            error: None,
                        },
                        Err(_) => InjectionResult {
                            document_id: frame.document_id.clone(),
                            frame_id,
                            result: None,
                            error: Some("Could not execute the script.".to_owned()),
                        },
                    },
                    Err(_) => InjectionResult {
                        document_id: frame.document_id.clone(),
                        frame_id,
                        result: None,
                        error: Some(format!("No tab with id: {}", tab.get())),
                    },
                };
                results.push(entry.to_structured());
            }
            api.resolve_pending(
                extension,
                request_id,
                Some(StructuredValue::Array(results)),
                None,
            );
        });
        ExtensionApiReply::Pending(request_id)
    }

    // https://developer.chrome.com/docs/extensions/reference/api/offscreen#method-createDocument
    fn offscreen_create(
        &self,
        caller: &ExtensionCaller,
        url: &str,
        reasons: &[String],
        _justification: &str,
    ) -> ExtensionApiReply {
        if caller.kind == ExtensionContextKind::ContentScript {
            return content_script_unavailable();
        }
        if let Err(reply) = self.extension_api.require_offscreen(caller) {
            return reply;
        }
        let extension = caller.extension;
        let Some(url) = offscreen_url(extension, url) else {
            return api_error("Invalid URL.".to_owned());
        };
        if reasons.is_empty() {
            return api_error("A reason must be provided.".to_owned());
        }
        if self.browser.has_offscreen_document(extension) {
            return api_error("Only a single offscreen document may be created.".to_owned());
        }
        let request_id = self.extension_api.next_id();
        let api = Arc::clone(&self.extension_api);
        let browser = self.browser.clone();
        rt::spawn(async move {
            match browser.create_offscreen_document(extension, url).await {
                Ok(_) => {
                    api.resolve_pending(extension, request_id, Some(StructuredValue::Null), None);
                }
                Err(crate::browser::BrowserError::OffscreenExists) => api.resolve_pending(
                    extension,
                    request_id,
                    None,
                    Some("Only a single offscreen document may be created.".to_owned()),
                ),
                Err(_) => api.resolve_pending(
                    extension,
                    request_id,
                    None,
                    Some("Failed to create the offscreen document.".to_owned()),
                ),
            }
        });
        ExtensionApiReply::Pending(request_id)
    }

    // https://developer.chrome.com/docs/extensions/reference/api/offscreen#method-closeDocument
    fn offscreen_close(&self, caller: &ExtensionCaller) -> ExtensionApiReply {
        if caller.kind == ExtensionContextKind::ContentScript {
            return content_script_unavailable();
        }
        if let Err(reply) = self.extension_api.require_offscreen(caller) {
            return reply;
        }
        let extension = caller.extension;
        if !self.browser.has_offscreen_document(extension) {
            return api_error("No current offscreen document.".to_owned());
        }
        let request_id = self.extension_api.next_id();
        let api = Arc::clone(&self.extension_api);
        let browser = self.browser.clone();
        rt::spawn(async move {
            let _closed = browser.close_offscreen_document(extension).await;
            api.resolve_pending(extension, request_id, Some(StructuredValue::Null), None);
        });
        ExtensionApiReply::Pending(request_id)
    }

    // https://developer.chrome.com/docs/extensions/reference/api/offscreen#method-hasDocument
    fn offscreen_has(&self, caller: &ExtensionCaller) -> ExtensionApiReply {
        if caller.kind == ExtensionContextKind::ContentScript {
            return content_script_unavailable();
        }
        if let Err(reply) = self.extension_api.require_offscreen(caller) {
            return reply;
        }
        ExtensionApiReply::Value(StructuredValue::Bool(
            self.browser.has_offscreen_document(caller.extension),
        ))
    }

    // https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts — the browser matches the document its own commit recorded against every installed declaration, and only then records the worlds a frame hosts.
    fn document_content_scripts(
        &self,
        assignment: &Arc<Assignment>,
        frame: FrameId,
        reported_url: &Url,
    ) -> Vec<::extensions::ContentScriptInjection> {
        let Some(tab) = assignment.tab() else {
            return Vec::new();
        };
        // https://chromium.googlesource.com/chromium/src/+/main/docs/process_model_and_site_isolation.md#process-locks — a renderer may only speak for a frame it committed in this tab.
        let Some(recorded) = self
            .tabs
            .hosted_frame(tab, assignment.id(), frame)
            .and_then(|hosted| hosted.url)
            .and_then(|url| Url::parse(&url).ok())
        else {
            return Vec::new();
        };
        let initiator = self.frame_initiator(tab, frame);
        let Some(document_url) = content_script_url(&recorded, reported_url, initiator.as_ref())
        else {
            return Vec::new();
        };
        let request = ::extensions::ContentScriptRequest {
            url: document_url,
            // https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts#inject-into-related-frames — only the tab's own document is the top frame, whatever the renderer names.
            top_frame: frame == FrameId::MAIN,
        };
        let injections = self
            .extension_api
            .content_scripts(&request, initiator.as_ref());
        let mut worlds: Vec<crate::frames::ContentScriptWorld> = Vec::new();
        for injection in &injections {
            assignment.subscribe_content_script(injection.extension);
            let world = crate::frames::ContentScriptWorld {
                extension: injection.extension,
                name: injection.name.clone(),
            };
            if !worlds.contains(&world) {
                worlds.push(world);
            }
        }
        if self
            .tabs
            .set_content_scripts(tab, frame, worlds.clone())
            .is_ok()
        {
            for world in worlds {
                self.tabs.emit(
                    tab,
                    crate::actor::TabEvent::ContentScriptWorld {
                        frame,
                        extension: world.extension,
                        name: world.name,
                    },
                );
            }
        }
        injections
    }

    // https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts#inject-into-related-frames — the initiator is the nearest ancestor document, skipping the intermediate about:blank frames an iframe starts in.
    fn frame_initiator(&self, tab: TabId, frame: FrameId) -> Option<Url> {
        let mut parent = self.tabs.frame_parent(tab, frame);
        while let Some(current) = parent {
            let url = self.tabs.frame_url(tab, current)?;
            let parsed = Url::parse(&url).ok()?;
            if parsed.scheme() != "about" {
                return Some(parsed);
            }
            parent = self.tabs.frame_parent(tab, current);
        }
        None
    }

    // https://developer.chrome.com/docs/extensions/reference/api/action#method-openPopup — the popup opens as a normal page tied to the active tab of the named window.
    fn open_action_popup(
        &self,
        caller: &ExtensionCaller,
        window_id: Option<i64>,
    ) -> ExtensionApiReply {
        let tab = {
            let windows = self.tabs.windows();
            let window = match window_id {
                Some(window_id) => {
                    let window = WindowId::from_wire(window_id);
                    if windows.state(window).is_none() {
                        return ExtensionApiReply::error(format!(
                            "No window with id: {window_id}."
                        ));
                    }
                    Some(window)
                }
                None => caller
                    .tab
                    .and_then(|tab| windows.window_of(tab))
                    .or_else(|| windows.last_focused()),
            };
            window.and_then(|window| windows.selected_tab(window))
        };
        let Some(tab) = tab else {
            return ExtensionApiReply::error("Could not find an active browser window.");
        };
        if self
            .extension_api
            .action_view(caller.extension, Some(tab))
            .popup
            .is_none()
        {
            return ExtensionApiReply::error("Extension does not have a popup on the active tab.");
        }
        let browser = self.browser.clone();
        let api = std::sync::Arc::clone(&self.extension_api);
        let extension = caller.extension;
        let assignment = caller.assignment;
        let request_id = api.next_id();
        rt::spawn(async move {
            let reply = ExtensionApiReply::from_result(
                browser
                    .trigger_extension_action(extension, tab)
                    .await
                    .map(|_| ::extensions::StructuredValue::Null)
                    .map_err(|error| error.to_string()),
            );
            api.respond(extension, assignment, request_id, reply);
        });
        ExtensionApiReply::Pending(request_id)
    }

    // https://developer.chrome.com/docs/extensions/reference/api/runtime#method-openOptionsPage
    fn open_options_page(
        &self,
        extension: ::extensions::ExtensionId,
        assignment: &Assignment,
    ) -> ExtensionApiReply {
        let Some(page) = self.extension_api.options_page(extension) else {
            return ExtensionApiReply::error("Could not create an options page.");
        };
        let url = extension_url(extension, &page);
        let user_context = assignment
            .tab()
            .map_or_else(crate::context::UserContextId::default_context, |tab| {
                self.tabs.user_context(tab)
            });
        let browser = self.browser.clone();
        rt::spawn(async move {
            if let Ok(tab) = browser.create_tab(&user_context).await {
                let _result = tab.goto(&url).await;
            }
        });
        ExtensionApiReply::Value(::extensions::StructuredValue::Null)
    }

    // https://developer.chrome.com/docs/extensions/reference/api/runtime#method-reload — every context of the extension reloads, which is each tab the extension owns.
    fn reload_extension(&self, extension: ::extensions::ExtensionId) {
        let mut tabs: Vec<TabId> = self
            .registry
            .assignments_for_site(&Site::Extension(extension))
            .into_iter()
            .filter_map(|assignment| assignment.tab())
            .collect();
        tabs.sort_unstable();
        tabs.dedup();
        for tab in tabs {
            if let Ok(handle) = self.browser.tab(tab) {
                rt::spawn(async move {
                    let _result = handle.reload(crate::ReloadCache::Revalidate).await;
                });
            }
        }
    }

    fn sync_window_call(
        &self,
        assignment: &Arc<Assignment>,
        call: BrowsingContextCall,
    ) -> Option<ServicePayload> {
        // https://w3c.github.io/ServiceWorker/#service-worker-lifetime — a client-less worker owns no browsing context.
        let caller = assignment.tab()?;
        match call {
            BrowsingContextCall::WindowName(browsing::WindowName { change }) => {
                match self.tabs.rename(caller, change) {
                    Ok(())
                    | Err(
                        crate::browser::RegistryError::UnknownTab(_)
                        | crate::browser::RegistryError::TabClosed(_),
                    ) => {}
                }
                Some(ServicePayload::reply::<browsing::WindowName>(&()))
            }
            BrowsingContextCall::NavigateNamed(browsing::NavigateNamed {
                name,
                url,
                payload,
                opener,
                source,
            }) => {
                let target = self.tabs.find_by_name(caller, &name)?;
                if let Some(url) = url.and_then(navigable_popup_url) {
                    let active = self
                        .tabs
                        .caller_sandbox(caller, assignment.id(), source.frame)?;
                    let created_by_caller = self.tabs.opener(target) == Some(caller)
                        && self.tabs.opener_frame(target) == Some(source.frame);
                    if target == caller || !active.blocks_navigation() || created_by_caller {
                        let initiator =
                            window_initiator(&self.tabs, assignment, source, opener).ok()?;
                        if let Ok(handle) = self.browser.tab(target) {
                            let guard = handle.begin_pending_navigation();
                            let url = assignment.page_url(url);
                            rt::spawn(async move {
                                let _guard = guard;
                                let _result = handle.goto_from(url, initiator, payload).await;
                            });
                        }
                    }
                }
                Some(ServicePayload::reply::<browsing::NavigateNamed>(&Some(
                    target.window(),
                )))
            }
            BrowsingContextCall::FrameCreated(browsing::FrameCreated {
                frame,
                parent,
                sandbox,
            }) => self.sync_frame_created(assignment, frame, parent, sandbox),
            BrowsingContextCall::FrameDestroyed(browsing::FrameDestroyed { frame }) => {
                self.sync_frame_destroyed(assignment, frame)
            }
            BrowsingContextCall::WindowClose(browsing::WindowClose { window }) => {
                if let Ok(target) = TabId::try_from(window) {
                    spawn_window_close(self.browser.clone(), self.tabs.clone(), caller, target);
                }
                Some(ServicePayload::reply::<browsing::WindowClose>(&()))
            }
            BrowsingContextCall::WindowClosed(browsing::WindowClosed { window }) => {
                let closed = TabId::try_from(window)
                    .map_or(true, |target| self.tabs.is_window_closed(caller, target));
                Some(ServicePayload::reply::<browsing::WindowClosed>(&closed))
            }
            BrowsingContextCall::Opener(_) => Some(ServicePayload::reply::<browsing::Opener>(
                &self.tabs.window_opener(caller).map(TabId::window),
            )),
            BrowsingContextCall::DisownOpener(_) => {
                self.tabs.disown_opener(caller);
                Some(ServicePayload::reply::<browsing::DisownOpener>(&()))
            }
            BrowsingContextCall::Creator(_) => Some(ServicePayload::reply::<browsing::Creator>(
                &self.tabs.opener(caller).map(TabId::window),
            )),
            BrowsingContextCall::WindowMessage(browsing::WindowMessage { window, message }) => {
                self.sync_window_message(assignment, caller, window, message)
            }
            BrowsingContextCall::WindowOpen(browsing::WindowOpen {
                url,
                payload,
                target,
                opener,
                source,
            }) => sync_window_open(self, assignment, url, payload, target, opener, source),
            BrowsingContextCall::UserPrompt(browsing::UserPrompt {
                frame,
                kind,
                message,
                default_value,
            }) => Some(self.sync_user_prompt(frame, kind, message, default_value)),
        }
    }

    fn sync_window_message(
        &self,
        assignment: &Assignment,
        sender: TabId,
        window: renderer::WindowId,
        message: renderer::PostedMessage,
    ) -> Option<ServicePayload> {
        if !assignment.allows_message_origin(&self.tabs, &message.origin) {
            return None;
        }
        if let Ok(target) = TabId::try_from(window)
            && message_related(self, assignment, target)
        {
            let _queued = self.tabs.deliver(
                target,
                crate::actor::RemoteWindowMessage { sender, message },
            );
        }
        Some(ServicePayload::reply::<browsing::WindowMessage>(&()))
    }

    fn sync_user_prompt(
        &self,
        frame: FrameId,
        kind: renderer::PromptKind,
        message: String,
        default_value: Option<String>,
    ) -> ServicePayload {
        ServicePayload::reply::<browsing::UserPrompt>(
            &(match &self.prompt {
                Some(handler) => handler(crate::prompt::PromptRequest {
                    frame,
                    kind,
                    message,
                    default_value,
                }),
                // https://html.spec.whatwg.org/multipage/browsing-the-web.html#checking-if-unloading-is-canceled
                None if kind == renderer::PromptKind::BeforeUnload => {
                    renderer::PromptOutcome::Accepted { text: None }
                }
                None => renderer::PromptOutcome::Dismissed,
            }),
        )
    }
}

// https://developer.chrome.com/docs/extensions/reference/api/scripting#method-executeScript — a file named twice is one injection, so Chrome rejects the call.
fn check_duplicate_files(files: &[String]) -> Result<(), String> {
    let mut seen: Vec<String> = Vec::with_capacity(files.len());
    for file in files {
        let normalized = file.trim_start_matches('/').to_owned();
        if seen.contains(&normalized) {
            return Err(format!("Duplicate file specified: '{file}'."));
        }
        seen.push(normalized);
    }
    Ok(())
}

fn broadcast_local_storage_event(
    partition: &PartitionServices,
    assignment: RendererAssignmentId,
    source: ExecutionTarget,
    origin: &StorageKey,
    url: &str,
    change: &StorageChange,
) {
    partition
        .events
        .broadcast(&ContextEvent::Storage(StorageBroadcast {
            origin: origin.clone(),
            kind: StorageKind::Local,
            key: change.key().map(str::to_owned),
            old_value: change.old_value().map(str::to_owned),
            new_value: change.new_value().map(str::to_owned),
            url: url.to_owned(),
            source: source.frame().map(|frame| (assignment, frame)),
        }));
}

async fn send_released_reply(
    responder: &BrowserServiceResponder,
    id: RequestId,
) -> Result<(), RendererViolation> {
    send_reply(responder, id, ServicePayload::released()).await
}

async fn send_typed_reply<C: crate::wire::ServiceRequest>(
    responder: &BrowserServiceResponder,
    id: RequestId,
    value: &C::Reply,
) -> Result<(), RendererViolation> {
    send_reply(responder, id, ServicePayload::reply::<C>(value)).await
}

async fn send_reply(
    responder: &BrowserServiceResponder,
    id: RequestId,
    reply: ServicePayload,
) -> Result<(), RendererViolation> {
    responder
        .reply(id, reply, Queue::Data)
        .await
        .map_err(|_| RendererViolation)
}

fn subscribe_renderer_events(
    partition: &PartitionServices,
    client: &RendererClient,
    kill: &watch::Sender<bool>,
    renderer: RendererId,
    registry: &Arc<AssignmentRegistry>,
) -> EventSubscription {
    let client = client.clone();
    let kill = kill.clone();
    partition.events.subscribe(Box::new({
        let registry = Arc::clone(registry);
        move |event| {
            // https://chromium.googlesource.com/chromium/src/+/main/docs/process_model_and_site_isolation.md#process-locks
            if !registry.renderer_hosts_origin(renderer, event.origin().origin()) {
                return true;
            }
            let notice = match event {
                ContextEvent::Storage(event) => HostNotice::StorageEvent {
                    origin: event.origin.clone(),
                    kind: event.kind,
                    key: event.key.clone(),
                    old_value: event.old_value.clone(),
                    new_value: event.new_value.clone(),
                    url: event.url.clone(),
                    source: event.source,
                },
                ContextEvent::Broadcast(message) => HostNotice::BroadcastMessage {
                    origin: message.origin.clone(),
                    name: message.name.clone(),
                    payload: message.payload.clone(),
                    source: Some(message.source),
                },
            };
            if client.try_notify_lossy(notice, Queue::Data).is_ok() {
                true
            } else {
                let _result = kill.send(true);
                false
            }
        }
    }))
}

#[derive(Clone)]
pub(crate) struct RendererSetup {
    pub(crate) identity: net::ValidIdentity,
    pub(crate) js_heap_limit: renderer::JsHeapLimit,
}

pub(crate) struct RendererServices {
    pub(crate) setup: RendererSetup,
    pub(crate) clock: rt::Clock,
    pub(crate) sessions: Arc<SessionStorage>,
    pub(crate) browser: crate::browser::BrowserServices,
    pub(crate) registry: Arc<AssignmentRegistry>,
    pub(crate) tabs: TabRegistry,
    pub(crate) carrier: Arc<dyn RendererCarrier>,
    pub(crate) policy: RendererCallPolicy,
    pub(crate) extension_api: Arc<crate::extension::ExtensionApi>,
}

pub(crate) async fn spawn_process(
    id: RendererId,
    bound: Option<(RendererLock, PartitionServices)>,
    services: RendererServices,
) -> io::Result<RendererHandle> {
    let RendererServices {
        setup,
        clock,
        sessions,
        browser,
        registry,
        tabs,
        carrier,
        policy,
        extension_api,
    } = services;
    let prompt = carrier.prompt_handler();
    let (kill, kill_rx) = watch::channel(false);
    let crate::carrier::RendererLink {
        to_renderer,
        from_renderer,
        broken,
        tasks: carrier_tasks,
        services: services_install,
    } = carrier.spawn(kill_rx).await?;
    let (client, server, router) = exchange::endpoint(to_renderer, FRAME_CAPACITY);
    let (lock, events, service_workers) = match bound {
        Some((lock, partition)) => {
            let subscription = subscribe_renderer_events(&partition, &client, &kill, id, &registry);
            (
                Some(lock),
                Some(subscription),
                Some(Arc::clone(&partition.service_workers)),
            )
        }
        None => (None, None, None),
    };
    let detach = service_workers.map(|broker| attach_service_workers(&broker, id, &client, &kill));
    let alive = Arc::new(AtomicBool::new(true));
    let (ready_tx, ready_rx) = oneshot::channel();
    let failure = LinkFailure {
        router,
        alive: Arc::clone(&alive),
        kill: kill.clone(),
        renderer: id,
        registry: Arc::clone(&registry),
    };
    let service_context = ServiceContext {
        responder: server.responder(),
        renderer: id,
        registry,
        clock,
        tabs,
        sessions,
        kill: kill.clone(),
        browser,
        dials: Arc::new(SyncMutex::new(HashMap::new())),
        prompt,
        extension_api,
    };
    if let Some(install) = services_install {
        let _ = install.send(Arc::new(SyncRouter {
            context: service_context.clone(),
        }));
    }
    let reader_task = rt::spawn(reader_task(from_renderer, broken, failure, Some(ready_tx)));
    let service_task = rt::spawn(service_task(server, service_context));
    let mut tasks = vec![reader_task, service_task];
    if let Some(detach) = detach {
        tasks.push(detach);
    }
    tasks.extend(carrier_tasks);
    if let Err(error) = complete_handshake(&client, setup, ready_rx).await {
        let _ = kill.send(true);
        for task in tasks {
            let _result = task.await;
        }
        return Err(error);
    }
    logging::debug!(
        target: "browser::link",
        "renderer {id:?} ready for site lock {lock:?}"
    );
    Ok(RendererHandle {
        id,
        client,
        alive,
        kill,
        tasks: SyncMutex::new(tasks),
        assignments: AtomicUsize::new(0),
        events: SyncMutex::new(events),
        policy,
    })
}

// https://w3c.github.io/ServiceWorker/#service-worker-registration-lifetime — the sink lives as long as the renderer link, so a dead renderer stops receiving its workers' events.
fn attach_service_workers(
    broker: &Arc<crate::service_worker::ServiceWorkerBroker>,
    renderer: RendererId,
    client: &RendererClient,
    kill: &watch::Sender<bool>,
) -> JoinHandle<()> {
    let mut released = kill.subscribe();
    let detach_broker = Arc::clone(broker);
    let detach = rt::spawn(async move {
        loop {
            if released.changed().await.is_err() || *released.borrow() {
                detach_broker.detach(renderer);
                return;
            }
        }
    });
    broker.attach(
        renderer,
        Arc::new(LinkServiceWorkerPort {
            client: client.clone(),
            kill: kill.clone(),
        }),
    );
    detach
}

struct LinkServiceWorkerPort {
    client: RendererClient,
    kill: watch::Sender<bool>,
}

// https://developer.chrome.com/docs/extensions/reference/api — an event a context waits on must not be dropped when the bounded queue is full, so delivery waits for room instead.
fn notify_reliable_client(client: &RendererClient, notice: HostNotice) -> bool {
    match client.try_notify_or_back(notice, Queue::Data) {
        Ok(None) => true,
        Ok(Some(notice)) => {
            if rt::available() {
                let client = client.clone();
                rt::spawn(async move {
                    let _result = client.notify(notice, Queue::Data).await;
                });
                true
            } else {
                false
            }
        }
        Err(_) => false,
    }
}

// https://w3c.github.io/ServiceWorker/#service-worker-registration-lifetime — a closed link is a renderer that can no longer run or reach its workers.
impl crate::service_worker::ServiceWorkerPort for LinkServiceWorkerPort {
    fn worker_event(
        &self,
        assignment: RendererAssignmentId,
        client: Option<ExecutionTarget>,
        event: service_workers::ServiceWorkerEvent,
    ) -> bool {
        notify_reliable_client(
            &self.client,
            HostNotice::ServiceWorker(ServiceWorkerNotice {
                target: ServiceWorkerTarget::Worker { assignment, client },
                event,
            }),
        )
    }

    // https://developer.chrome.com/docs/extensions/reference/api — an extension event reaches the worker global exactly as it reaches an extension page.
    fn extension_event(
        &self,
        assignment: RendererAssignmentId,
        extension: ::extensions::ExtensionId,
        event: ::extensions::ExtensionApiEvent,
    ) -> bool {
        notify_reliable_client(
            &self.client,
            HostNotice::ExtensionEvent {
                extension,
                target: assignment,
                frame: None,
                event,
            },
        )
    }

    // https://w3c.github.io/ServiceWorker/#update-worker-state-algorithm
    fn registration_event(&self, event: service_workers::ServiceWorkerEvent) -> bool {
        notify_reliable_client(
            &self.client,
            HostNotice::ServiceWorker(ServiceWorkerNotice {
                target: ServiceWorkerTarget::Registration,
                event,
            }),
        )
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/service_worker/service_worker_task_queue.cc — the worker's renderer evaluates a devtools expression in the global it hosts
    fn execute_script(
        &self,
        assignment: RendererAssignmentId,
        worker: u64,
        source: renderer::ScriptSource,
        timeout: Option<std::time::Duration>,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<renderer::RemoteValue, TabError>> + Send>,
    > {
        let client = self.client.clone();
        let kill = self.kill.clone();
        let request = command::ExecuteServiceWorkerScript {
            worker,
            source,
            timeout_ms: timeout
                .map(|timeout| u64::try_from(timeout.as_millis()).unwrap_or(u64::MAX)),
        };
        Box::pin(async move { worker_request(&client, &kill, assignment, request).await })
    }

    // https://w3c.github.io/webdriver-bidi/#command-script-evaluate — the worker's renderer owns the wait and reports it settled
    fn wait_for_js(
        &self,
        assignment: RendererAssignmentId,
        worker: u64,
        id: u64,
        source: renderer::ScriptSource,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), TabError>> + Send>> {
        let client = self.client.clone();
        let kill = self.kill.clone();
        let request = command::WaitForServiceWorkerJs { id, worker, source };
        Box::pin(async move { worker_request(&client, &kill, assignment, request).await })
    }

    fn schedule_state(
        &self,
        assignment: RendererAssignmentId,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<renderer::ScheduleState, TabError>> + Send>,
    > {
        let client = self.client.clone();
        let kill = self.kill.clone();
        Box::pin(
            async move { worker_request(&client, &kill, assignment, command::ScheduleState).await },
        )
    }

    // https://tc39.es/ecma262/#sec-math.random
    fn reseed_random(
        &self,
        assignment: RendererAssignmentId,
        seed: u64,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), TabError>> + Send>> {
        let client = self.client.clone();
        let kill = self.kill.clone();
        let request = command::ReseedRandom { seed };
        Box::pin(async move { worker_request(&client, &kill, assignment, request).await })
    }
}

async fn worker_request<R: RendererRequest>(
    client: &RendererClient,
    kill: &watch::Sender<bool>,
    assignment: RendererAssignmentId,
    request: R,
) -> Result<R::Reply, TabError> {
    let response = client
        .call(
            RendererCall::Command {
                assignment,
                command: request.into(),
            },
            Queue::Data,
        )
        .await
        .map_err(|_| TabError::RendererCrashed)?;
    settle_reply(
        kill,
        assigned_reply(assignment, &response).and_then(ReplyPayload::decode::<R>),
    )
}

async fn complete_handshake(
    client: &RendererClient,
    setup: RendererSetup,
    ready_rx: oneshot::Receiver<Result<(), String>>,
) -> io::Result<()> {
    client
        .notify(
            HostNotice::Hello {
                identity: Box::new(setup.identity),
                js_heap_limit: setup.js_heap_limit,
            },
            Queue::Data,
        )
        .await
        .map_err(|_| io::Error::other("renderer handshake failed: channel closed"))?;
    match timeout(HANDSHAKE_TIMEOUT, ready_rx).await {
        Ok(Ok(Ok(()))) => Ok(()),
        Ok(Ok(Err(message))) => Err(io::Error::other(format!(
            "renderer handshake failed: {message}"
        ))),
        Ok(Err(_)) => Err(io::Error::other("renderer handshake failed")),
        Err(_) => Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "renderer handshake timed out",
        )),
    }
}

// https://w3c.github.io/ServiceWorker/#serviceworkercontainer-interface
fn route_service_worker_call(
    context: &ServiceContext,
    assignment: &Assignment,
    call: ServiceWorkerCall,
) -> Result<ServicePayload, RendererViolation> {
    let broker = Arc::clone(&assignment.partition.service_workers);
    match call {
        ServiceWorkerCall::Register(worker::Register {
            client,
            script_url,
            scope,
            worker_type,
            update_via_cache,
            client_url,
        }) => {
            let door = ServiceWorkerDoor::open(context, assignment, &broker, client, &client_url)?;
            let outcome =
                door.register(&script_url, scope.as_deref(), worker_type, update_via_cache)?;
            Ok(ServicePayload::reply::<worker::Register>(&outcome))
        }
        ServiceWorkerCall::GetRegistration(worker::GetRegistration { client, client_url }) => {
            let door = ServiceWorkerDoor::open(context, assignment, &broker, client, &client_url)?;
            Ok(ServicePayload::reply::<worker::GetRegistration>(
                &door.registration(),
            ))
        }
        ServiceWorkerCall::GetRegistrations(worker::GetRegistrations { client, client_url }) => {
            let door = ServiceWorkerDoor::open(context, assignment, &broker, client, &client_url)?;
            Ok(ServicePayload::reply::<worker::GetRegistrations>(
                &door.registrations(),
            ))
        }
        ServiceWorkerCall::Update(worker::Update {
            client,
            scope,
            client_url,
        }) => {
            let door = ServiceWorkerDoor::open(context, assignment, &broker, client, &client_url)?;
            Ok(ServicePayload::reply::<worker::Update>(
                &door.update(&scope)?,
            ))
        }
        ServiceWorkerCall::Unregister(worker::Unregister {
            client,
            scope,
            client_url,
        }) => {
            let door = ServiceWorkerDoor::open(context, assignment, &broker, client, &client_url)?;
            Ok(ServicePayload::reply::<worker::Unregister>(
                &door.unregister(&scope)?,
            ))
        }
        ServiceWorkerCall::PostMessage(worker::PostMessage {
            client,
            scope,
            data,
            client_url,
            ports,
            worker_id,
        }) => {
            let door = ServiceWorkerDoor::open(context, assignment, &broker, client, &client_url)?;
            Ok(ServicePayload::reply::<worker::PostMessage>(
                &door.post_message(&scope, data, ports, worker_id)?,
            ))
        }
        ServiceWorkerCall::PortRegister(worker::PortRegister {
            client,
            client_url,
            endpoint,
        }) => {
            let door = ServiceWorkerDoor::open(context, assignment, &broker, client, &client_url)?;
            Ok(ServicePayload::reply::<worker::PortRegister>(&Some(
                door.register_port(endpoint),
            )))
        }
        ServiceWorkerCall::WorkerPortRegister(worker::WorkerPortRegister {
            worker,
            client,
            endpoint,
        }) => Ok(ServicePayload::reply::<worker::WorkerPortRegister>(
            &broker.register_worker_port(worker, &client, endpoint, context.renderer),
        )),
        ServiceWorkerCall::PortPost(worker::PortPost { token, data }) => {
            broker.post_port(&token, data, context.renderer, assignment.id());
            Ok(ServicePayload::reply::<worker::PortPost>(&()))
        }
        ServiceWorkerCall::FocusFrame(worker::FocusFrame { frame }) => {
            broker.focus_frame(context.renderer, assignment.id(), frame);
            Ok(ServicePayload::reply::<worker::FocusFrame>(&()))
        }
        other => route_service_worker_worker_call(context, assignment, &broker, other),
    }
}

fn route_service_worker_worker_call(
    context: &ServiceContext,
    assignment: &Assignment,
    broker: &Arc<crate::service_worker::ServiceWorkerBroker>,
    call: ServiceWorkerCall,
) -> Result<ServicePayload, RendererViolation> {
    match call {
        // https://w3c.github.io/ServiceWorker/#service-workerglobalscope-interface
        ServiceWorkerCall::ClientCreated(worker::ClientCreated {
            frame,
            client_url,
            frame_type,
            focused,
            visibility_state,
        }) => {
            let Some(door) = ServiceWorkerDoor::open_client(
                context,
                assignment,
                broker,
                ExecutionTarget::Frame(frame),
                &client_url,
            ) else {
                return Ok(ServicePayload::reply::<worker::ClientCreated>(&None));
            };
            Ok(ServicePayload::reply::<worker::ClientCreated>(&Some(
                door.client_created(&frame_type, focused, &visibility_state),
            )))
        }
        ServiceWorkerCall::Clients(worker::Clients {
            worker,
            include_uncontrolled,
            client_type,
        }) => Ok(ServicePayload::reply::<worker::Clients>(
            &broker.clients_for_worker(
                worker,
                context.renderer,
                include_uncontrolled,
                client_type.as_deref(),
            ),
        )),
        ServiceWorkerCall::WorkerClientCreated(worker::WorkerClientCreated {
            client,
            client_url,
            client_type,
        }) => {
            let Some(door) =
                ServiceWorkerDoor::open_client(context, assignment, broker, client, &client_url)
            else {
                return Ok(ServicePayload::reply::<worker::WorkerClientCreated>(&None));
            };
            Ok(ServicePayload::reply::<worker::WorkerClientCreated>(&Some(
                door.worker_client_created(&client_type),
            )))
        }
        ServiceWorkerCall::Claim(worker::Claim { worker }) => {
            broker.claim(worker, context.renderer);
            Ok(ServicePayload::reply::<worker::Claim>(&()))
        }
        ServiceWorkerCall::SkipWaiting(worker::SkipWaiting { worker }) => {
            broker.skip_waiting(worker, context.renderer);
            Ok(ServicePayload::reply::<worker::SkipWaiting>(&()))
        }
        ServiceWorkerCall::ClientMessage(worker::ClientMessage {
            worker,
            client,
            data,
            ports,
        }) => {
            broker.client_message(worker, &client, data, ports, context.renderer);
            Ok(ServicePayload::reply::<worker::ClientMessage>(&()))
        }
        ServiceWorkerCall::ScriptLoaded(worker::ScriptLoaded { worker, loaded }) => {
            broker.script_loaded(worker, loaded, context.renderer);
            Ok(ServicePayload::reply::<worker::ScriptLoaded>(&()))
        }
        ServiceWorkerCall::InstallFinished(worker::InstallFinished { worker, success }) => {
            broker.install_finished(worker, success, context.renderer);
            Ok(ServicePayload::reply::<worker::InstallFinished>(&()))
        }
        ServiceWorkerCall::ActivateFinished(worker::ActivateFinished { worker }) => {
            broker.activate_finished(worker, context.renderer);
            Ok(ServicePayload::reply::<worker::ActivateFinished>(&()))
        }
        ServiceWorkerCall::WorkerStopped(worker::WorkerStopped { worker }) => {
            broker.worker_stopped(worker, context.renderer);
            Ok(ServicePayload::reply::<worker::WorkerStopped>(&()))
        }
        // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/service_worker/service_worker_task_queue.cc — DidDispatchEvent resets the idle timer once the task has reached the worker
        ServiceWorkerCall::ExtensionEventDispatched(worker::ExtensionEventDispatched {
            worker,
        }) => {
            broker.extension_event_dispatched(worker, context.renderer);
            Ok(ServicePayload::reply::<worker::ExtensionEventDispatched>(
                &(),
            ))
        }
        ServiceWorkerCall::Register(_)
        | ServiceWorkerCall::GetRegistration(_)
        | ServiceWorkerCall::GetRegistrations(_)
        | ServiceWorkerCall::Update(_)
        | ServiceWorkerCall::Unregister(_)
        | ServiceWorkerCall::PostMessage(_)
        | ServiceWorkerCall::PortRegister(_)
        | ServiceWorkerCall::WorkerPortRegister(_)
        | ServiceWorkerCall::PortPost(_)
        | ServiceWorkerCall::FocusFrame(_) => Err(RendererViolation),
    }
}

// https://w3c.github.io/ServiceWorker/#service-worker-client-concept — a container call names one document frame this renderer owns, and the storage key its origin reaches.
struct ServiceWorkerDoor {
    broker: Arc<crate::service_worker::ServiceWorkerBroker>,
    client: crate::service_worker::ClientRef,
    storage: Option<service_workers::StorageKey>,
    client_url: String,
}

impl ServiceWorkerDoor {
    fn open(
        context: &ServiceContext,
        assignment: &Assignment,
        broker: &Arc<crate::service_worker::ServiceWorkerBroker>,
        client: ExecutionTarget,
        client_url: &str,
    ) -> Result<Self, RendererViolation> {
        let Some(tab) = assignment.tab() else {
            return Err(RendererViolation);
        };
        if let ExecutionTarget::Frame(frame) = client
            && frame != FrameId::MAIN
            && context.tabs.frame_parent(tab, frame).is_none()
        {
            return Err(RendererViolation);
        }
        let url = Url::parse(client_url).map_err(|_| RendererViolation)?;
        // https://wicg.github.io/private-network-access/#integration-with-service-workers — the worker inherits the address space of the same-origin client that registers it.
        let space = assignment.address_space(&context.tabs, &web_origin::from_url(&url));
        Ok(Self {
            broker: Arc::clone(broker),
            client: crate::service_worker::ClientRef {
                renderer: context.renderer,
                assignment: assignment.id(),
                target: client,
                space,
            },
            storage: service_worker_storage(&context.tabs, assignment, client_url)?,
            client_url: client_url.to_owned(),
        })
    }

    // https://w3c.github.io/ServiceWorker/#service-worker-client-concept — realm bootstrap registers its client before the async FrameAttached notice reaches TabRegistry, so an unattached child frame must not be treated as a renderer violation.
    fn open_client(
        context: &ServiceContext,
        assignment: &Assignment,
        broker: &Arc<crate::service_worker::ServiceWorkerBroker>,
        client: ExecutionTarget,
        client_url: &str,
    ) -> Option<Self> {
        assignment.tab()?;
        let url = Url::parse(client_url).ok()?;
        let space = assignment.address_space(&context.tabs, &web_origin::from_url(&url));
        let storage = service_worker_storage(&context.tabs, assignment, client_url).ok()?;
        Some(Self {
            broker: Arc::clone(broker),
            client: crate::service_worker::ClientRef {
                renderer: context.renderer,
                assignment: assignment.id(),
                target: client,
                space,
            },
            storage,
            client_url: client_url.to_owned(),
        })
    }

    // https://w3c.github.io/ServiceWorker/#start-register-algorithm
    fn register(
        self,
        script_url: &str,
        scope: Option<&str>,
        worker_type: service_workers::WorkerType,
        update_via_cache: service_workers::UpdateViaCache,
    ) -> Result<Result<renderer::ServiceWorkerOutcome, service_workers::JobError>, RendererViolation>
    {
        let Some(storage_key) = self.storage else {
            return Ok(Err(service_workers::JobError::Security));
        };
        let input = service_workers::RegisterInput {
            script_url: parse_service_worker_url(script_url)?,
            scope: scope.map(parse_service_worker_url).transpose()?,
            worker_type,
            update_via_cache,
            service_worker_allowed: None,
        };
        Ok(self
            .broker
            .register(&storage_key, &self.client_url, input, self.client))
    }

    // https://w3c.github.io/ServiceWorker/#get-registration-algorithm
    fn registration(&self) -> Option<service_workers::RegistrationSnapshot> {
        self.storage
            .as_ref()
            .and_then(|storage_key| self.broker.registration(storage_key, &self.client_url))
    }

    // https://w3c.github.io/ServiceWorker/#get-registrations-algorithm
    fn registrations(&self) -> Vec<service_workers::RegistrationSnapshot> {
        self.storage.as_ref().map_or_else(Vec::new, |storage_key| {
            self.broker.registrations(storage_key)
        })
    }

    // https://w3c.github.io/ServiceWorker/#update-algorithm
    fn update(
        &self,
        scope: &str,
    ) -> Result<Result<u64, service_workers::JobError>, RendererViolation> {
        let Some(storage_key) = self.storage.as_ref() else {
            return Ok(Err(service_workers::JobError::Security));
        };
        let scope = parse_service_worker_url(scope)?;
        Ok(self.broker.update(storage_key, &scope, self.client))
    }

    // https://w3c.github.io/ServiceWorker/#unregister-algorithm
    fn unregister(
        &self,
        scope: &str,
    ) -> Result<Result<u64, service_workers::JobError>, RendererViolation> {
        let Some(storage_key) = self.storage.as_ref() else {
            return Ok(Err(service_workers::JobError::Security));
        };
        let scope = parse_service_worker_url(scope)?;
        Ok(Ok(self.broker.unregister(storage_key, &scope, self.client)))
    }

    // https://w3c.github.io/ServiceWorker/#service-worker-client-concept
    fn client_created(
        self,
        frame_type: &str,
        focused: bool,
        visibility_state: &str,
    ) -> service_workers::RegisteredClient {
        self.broker.client_created(
            self.storage.as_ref(),
            self.client,
            &self.client_url,
            crate::service_worker::ClientShape {
                frame_type,
                client_type: "window",
                visibility_state: Some(visibility_state.to_owned()),
                focused: Some(focused),
            },
        )
    }

    // https://w3c.github.io/ServiceWorker/#service-worker-client-concept
    fn worker_client_created(self, client_type: &str) -> service_workers::RegisteredClient {
        self.broker.client_created(
            self.storage.as_ref(),
            self.client,
            &self.client_url,
            crate::service_worker::ClientShape {
                frame_type: "none",
                client_type,
                visibility_state: None,
                focused: None,
            },
        )
    }

    // https://html.spec.whatwg.org/multipage/web-messaging.html#messageport
    fn register_port(self, endpoint: Option<u64>) -> String {
        self.broker.register_port(
            self.storage.as_ref(),
            self.client,
            &self.client_url,
            endpoint,
        )
    }

    // https://w3c.github.io/ServiceWorker/#service-worker-postmessage
    fn post_message(
        self,
        scope: &str,
        data: String,
        ports: Vec<String>,
        worker_id: Option<u64>,
    ) -> Result<bool, RendererViolation> {
        let Some(storage_key) = self.storage else {
            return Ok(false);
        };
        let scope = parse_service_worker_url(scope)?;
        Ok(self.broker.post_message(
            &storage_key,
            &scope,
            &self.client_url,
            data,
            ports,
            worker_id,
            self.client,
        ))
    }
}

// https://w3c.github.io/ServiceWorker/#dfn-storage-key
fn service_worker_storage(
    tabs: &crate::browser::TabRegistry,
    assignment: &Assignment,
    client_url: &str,
) -> Result<Option<service_workers::StorageKey>, RendererViolation> {
    let url = Url::parse(client_url).map_err(|_| RendererViolation)?;
    let claim = renderer::SerializedOrigin::from(&web_origin::from_url(&url));
    let Some(origin) = assignment.authorize_origin(tabs, &claim) else {
        return Ok(None);
    };
    Ok(StorageKey::from_origin(&origin)
        .map(|key| service_workers::StorageKey::new(key.to_string())))
}

fn parse_service_worker_url(raw: &str) -> Result<Url, RendererViolation> {
    Url::parse(raw).map_err(|_| RendererViolation)
}

#[cfg(test)]
mod tests {
    use renderer::SandboxFlags;
    use url::Url;

    use std::future::pending;
    use std::time::{Duration, Instant};
    use tokio::sync::watch;

    fn assert_kill_ends_wait(message: &str, wait: impl FnOnce(&watch::Sender<bool>) -> Option<u8>) {
        let (killed, _receiver) = watch::channel(false);
        let sender = killed.clone();
        let handle = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(20));
            let _ = sender.send(true);
        });
        let started = Instant::now();
        assert_eq!(wait(&killed), None, "{message}");
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "{message}: the kill signal ends the wait promptly"
        );
        handle.join().expect("kill thread");
    }

    #[test]
    fn a_host_call_ends_at_its_bound_and_at_the_kill_signal() {
        let (kill, _receiver) = watch::channel(false);
        assert_eq!(
            super::wait_for_host(&kill, Some(Duration::from_secs(1)), async { 7 }),
            Some(7),
            "a ready call returns its value"
        );
        let started = Instant::now();
        assert_eq!(
            super::wait_for_host(&kill, Some(Duration::from_millis(20)), pending::<u8>()),
            None,
            "a call that never settles ends at its bound"
        );
        assert!(started.elapsed() >= Duration::from_millis(20));
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "the bound ends the call promptly, not at some longer internal default"
        );

        assert_kill_ends_wait(
            "a killed renderer stops waiting long before its bound",
            |killed| super::wait_for_host(killed, Some(Duration::from_secs(30)), pending::<u8>()),
        );
    }

    #[test]
    fn a_body_read_waits_for_the_producer_and_ends_at_the_kill_signal() {
        let (kill, _receiver) = watch::channel(false);
        let (sender, mut receiver) = tokio::sync::mpsc::channel(1);
        let producer = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            let _ = sender.blocking_send(7u8);
        });
        let started = Instant::now();
        assert_eq!(
            super::wait_for_host(&kill, None, async move { receiver.recv().await }),
            Some(Some(7)),
            "a chunk that arrives after a host call would have ended still reaches the renderer"
        );
        assert!(started.elapsed() >= Duration::from_millis(100));
        producer.join().expect("producer thread");

        assert_kill_ends_wait(
            "a killed browser ends the read instead of leaking the renderer thread",
            |killed| super::wait_for_host(killed, None, pending::<u8>()),
        );
    }

    // https://html.spec.whatwg.org/multipage/browsers.html#sandboxing
    #[test]
    fn a_source_can_add_sandbox_flags_but_never_remove_the_tabs() {
        let tab = SandboxFlags::parse(Some("allow-scripts allow-popups"));
        assert!(tab.propagates_to_auxiliary());
        assert_eq!(
            tab.union(SandboxFlags::empty()).auxiliary_flags(),
            tab,
            "an empty claim cannot widen what the browser knows"
        );
        assert_eq!(
            tab.union(tab).auxiliary_flags(),
            tab,
            "an honest renderer sends its active set, which already contains the tab's"
        );

        let stricter = tab.union(SandboxFlags::parse(Some("")));
        assert_eq!(
            tab.union(stricter).auxiliary_flags(),
            stricter,
            "a claim that adds a flag the browser cannot see is kept"
        );

        let escaping = SandboxFlags::parse(Some(
            "allow-scripts allow-popups allow-popups-to-escape-sandbox",
        ));
        assert!(!escaping.propagates_to_auxiliary());
        assert_eq!(
            escaping.auxiliary_flags(),
            SandboxFlags::empty(),
            "the escaping set is the one legitimate release"
        );
        assert_eq!(
            SandboxFlags::empty()
                .union(SandboxFlags::empty())
                .auxiliary_flags(),
            SandboxFlags::empty(),
            "an unsandboxed tab's popup starts unsandboxed"
        );
        assert_eq!(
            SandboxFlags::empty().union(tab).auxiliary_flags(),
            tab,
            "an iframe's flags reach its popup through the claim"
        );
    }

    // https://github.com/privacycg/CHIPS#computing-the-cookie-partition-key
    #[test]
    fn the_partition_key_follows_the_typed_destination() {
        let site =
            crate::site::Site::for_url(&url::Url::parse("https://old.example/").expect("url"))
                .expect("site");
        let idp = url::Url::parse("https://idp.example/sso").expect("url");
        let origin = url::Url::parse("https://old.example/")
            .expect("url")
            .origin();
        let mut request =
            renderer::DialRequest::new(renderer::RequestPolicy::FrameLoad, &idp, &origin);
        request.frame = Some(renderer::FrameId::MAIN);
        request.destination = net::Destination::Document {
            user_activated: false,
        };
        assert!(super::destination_matches_policy(&request));
        assert_eq!(
            super::partition_key_for(&request, site.as_partition_key()).as_deref(),
            Some("https://idp.example"),
            "a top-level navigation is partitioned under its target site"
        );

        request.frame = Some(renderer::FrameId::new(2));
        request.destination = net::Destination::Iframe;
        assert!(super::destination_matches_policy(&request));
        assert_eq!(
            super::partition_key_for(&request, site.as_partition_key()).as_deref(),
            Some("https://old.example"),
            "a subframe stays in the tab's partition"
        );

        request.destination = net::Destination::Subresource;
        assert!(
            !super::destination_matches_policy(&request),
            "a subresource cannot claim a frame navigation"
        );
    }

    // https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts#run-time — a document the browser committed runs against the browser's URL.
    #[test]
    fn a_renderer_cannot_replace_the_committed_document_url() {
        let recorded = Url::parse("https://site.example/page").expect("url");
        let claimed = Url::parse("https://other.example/page").expect("url");
        assert_eq!(
            super::content_script_url(&recorded, &claimed, None),
            Some(recorded.clone()),
            "a claim from another site never becomes the match URL"
        );
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#finalize-a-cross-document-navigation
    #[test]
    fn a_renderer_cannot_name_a_committed_url_for_an_uncommitted_frame() {
        let recorded = Url::parse("about:blank").expect("url");
        let claimed = Url::parse("https://other.example/page").expect("url");
        assert_eq!(
            super::content_script_url(&recorded, &claimed, None),
            None,
            "the browser has not committed an http document for this frame"
        );
    }

    // https://html.spec.whatwg.org/multipage/browsers.html#determining-the-origin
    // https://w3c.github.io/FileAPI/#blob-url-resolve
    #[test]
    fn a_local_document_may_name_its_inherited_or_opaque_origin() {
        let recorded = Url::parse("about:blank").expect("url");
        let creator = Url::parse("https://site.example/frame").expect("url");

        let srcdoc = Url::parse("about:srcdoc").expect("url");
        assert_eq!(
            super::content_script_url(&recorded, &srcdoc, Some(&creator)),
            Some(srcdoc)
        );

        let data = Url::parse("data:text/html,<p>").expect("url");
        assert_eq!(
            super::content_script_url(&recorded, &data, Some(&creator)),
            Some(data)
        );

        let same_site_blob = Url::parse("blob:https://site.example/2f3a").expect("blob URL");
        assert_eq!(
            super::content_script_url(&recorded, &same_site_blob, Some(&creator)),
            Some(same_site_blob)
        );

        let other_site_blob = Url::parse("blob:https://other.example/2f3a").expect("blob URL");
        assert_eq!(
            super::content_script_url(&recorded, &other_site_blob, Some(&creator)),
            None,
            "a blob: claim names the creator's site, so another site is refused"
        );
    }
}
