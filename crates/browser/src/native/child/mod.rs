pub(crate) mod sandbox;

pub(crate) use crate::sandbox::RendererSandbox;

const INBOX_CAPACITY: usize = 256;

const OUTBOX_CONTROL_CAPACITY: usize = 256;

const OUTBOX_DATA_CAPACITY: usize = 4096;

// https://html.spec.whatwg.org/multipage/browsers.html#top-level-browsing-context — deep DOM and layout walks recurse past Rust's 2 MiB default thread stack, so each renderer worker reserves the platform main-thread stack size.
const WORKER_STACK_BYTES: usize = 8 * 1024 * 1024;

use rt::SyncMutex;
use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::num::NonZeroUsize;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Instant;

use renderer::{DialCancellation, DialCompletion, DialRequest, Stop};
use tokio::sync::Notify;

use crate::exchange::{self, Frame, Lane as _, Queue, RequestId};
use crate::native::exchange::{self as blocking, BlockingClient};
use crate::native::process::channel::{FrameKind, decode_control, read_frame, write_frame};
use crate::renderer_session::{
    BrowserToRenderer, HostClient, RendererToBrowser, ServiceCompletion, Session,
};
use crate::wire::{
    BrowserCall, FromRenderer, HostNotice, NetworkCall, RendererAssignmentId, RendererCall,
    RendererGroup, RendererNotice, ServiceCall, ServiceWorkerNotice, ServiceWorkerTarget,
    ToRenderer, service::network,
};

pub fn serve(sandbox: RendererSandbox, fonts: renderer::FontConfig) -> io::Result<()> {
    #[cfg(unix)]
    let (input, mut output) = endpoint()?;
    #[cfg(not(unix))]
    let (input, mut output) = endpoint();
    renderer::install_font_config(fonts);
    let font_dirs = renderer::preload_system_fonts();
    match sandbox {
        RendererSandbox::Enabled => {
            if let Err(error) = sandbox::engage(&font_dirs) {
                send_startup_failed(&mut output, &error.to_string());
                return Err(error);
            }
        }
        RendererSandbox::Disabled => {
            logging::warn!(
                target: "renderer::sandbox",
                "renderer OS sandbox disabled via --no-sandbox"
            );
        }
    }
    let (out_tx, out_rx) = blocking::blocking_pair(OUTBOX_CONTROL_CAPACITY, OUTBOX_DATA_CAPACITY);
    let stop = Arc::new(Stop::new());
    let group_stops = Arc::new(SyncMutex::new(HashMap::<RendererGroup, Arc<Stop>>::new()));
    let client = Arc::new(BlockingClient::new(out_tx.clone()));
    let writer_stop = Arc::clone(&stop);
    let writer_group_stops = Arc::clone(&group_stops);
    let writer_client = Arc::clone(&client);
    let writer = thread::spawn(move || {
        let result = write_messages(&out_rx, output);
        if result.is_err() {
            stop_all(&writer_stop, &writer_group_stops);
            writer_client.close();
        }
        result
    });
    let _ready = out_tx.try_send(Frame::Notify(RendererNotice::Ready), Queue::Data);
    logging::info!(target: "renderer", "ready");
    let mut router = WorkerRouter::new(
        out_tx.clone(),
        Arc::clone(&client),
        Arc::clone(&stop),
        Arc::clone(&group_stops),
    );
    let reader_status = read_messages(input, &mut router, &client, &stop, &group_stops);
    router.shutdown();
    drop(out_tx);
    writer
        .join()
        .map_err(|_| io::Error::other("writer panicked"))??;
    reader_status
}

fn send_startup_failed(output: &mut Box<dyn Write + Send>, message: &str) {
    let notice: FromRenderer = Frame::Notify(RendererNotice::StartupFailed {
        message: message.to_owned(),
    });
    let _ = crate::native::process::channel::write_control(output, &notice);
    let _ = output.flush();
}

fn stop_all(stop: &Stop, group_stops: &SyncMutex<HashMap<RendererGroup, Arc<Stop>>>) {
    stop.request();
    for group_stop in group_stops.lock().values() {
        group_stop.request();
    }
}

#[cfg(unix)]
fn endpoint() -> io::Result<(Box<dyn Read + Send>, Box<dyn Write + Send>)> {
    use std::os::fd::AsFd;
    use std::os::unix::net::UnixStream;

    let descriptor = std::io::stdin().as_fd().try_clone_to_owned()?;
    let stream = UnixStream::from(descriptor);
    let input = stream.try_clone()?;
    Ok((Box::new(input), Box::new(stream)))
}

#[cfg(not(unix))]
fn endpoint() -> (Box<dyn Read + Send>, Box<dyn Write + Send>) {
    (Box::new(std::io::stdin()), Box::new(std::io::stdout()))
}

struct WorkerHandle {
    inbox: exchange::Sender<ToRenderer>,
    wake: Arc<Notify>,
    in_prompt: Arc<AtomicBool>,
    groups: usize,
    join: Option<thread::JoinHandle<()>>,
}

struct WorkerRouter {
    outbox: blocking::BlockingSender<FromRenderer>,
    client: Arc<ServiceClient>,
    stop: Arc<Stop>,
    group_stops: Arc<SyncMutex<HashMap<RendererGroup, Arc<Stop>>>>,
    max_workers: usize,
    workers: Vec<WorkerHandle>,
    group_to_worker: HashMap<RendererGroup, usize>,
    assignment_to_group: HashMap<RendererAssignmentId, RendererGroup>,
    group_assignments: HashMap<RendererGroup, usize>,
    response_to_worker: HashMap<RequestId, usize>,
    hello: Option<(Box<net::ValidIdentity>, renderer::JsHeapLimit)>,
    fonts: Vec<Vec<u8>>,
}

impl WorkerRouter {
    fn new(
        outbox: blocking::BlockingSender<FromRenderer>,
        client: Arc<ServiceClient>,
        stop: Arc<Stop>,
        group_stops: Arc<SyncMutex<HashMap<RendererGroup, Arc<Stop>>>>,
    ) -> Self {
        let max_workers = thread::available_parallelism()
            .map_or(4, NonZeroUsize::get)
            .clamp(2, 16);
        Self {
            outbox,
            client,
            stop,
            group_stops,
            max_workers,
            workers: Vec::new(),
            group_to_worker: HashMap::new(),
            assignment_to_group: HashMap::new(),
            group_assignments: HashMap::new(),
            response_to_worker: HashMap::new(),
            hello: None,
            fonts: Vec::new(),
        }
    }

    fn spawn_worker(&mut self) -> io::Result<usize> {
        let (inbox_tx, inbox_rx) = exchange::pair(INBOX_CAPACITY, INBOX_CAPACITY);
        let wake = Arc::new(Notify::new());
        let in_prompt = Arc::new(AtomicBool::new(false));
        if let Some((identity, js_heap_limit)) = &self.hello {
            let _ = inbox_tx.try_send(
                Frame::Notify(HostNotice::Hello {
                    identity: identity.clone(),
                    js_heap_limit: *js_heap_limit,
                }),
                Queue::Data,
            );
        }
        for bytes in &self.fonts {
            let _ = inbox_tx.try_send(
                Frame::Notify(HostNotice::RegisterFont {
                    bytes: bytes.clone(),
                }),
                Queue::Data,
            );
        }
        let outbox = self.outbox.clone();
        let client: Arc<dyn HostClient> = Arc::new(ProcessHostClient::new(
            Arc::clone(&self.client),
            Arc::clone(&in_prompt),
        ));
        let stop = Arc::clone(&self.stop);
        let group_stops = Arc::clone(&self.group_stops);
        let worker_wake = Arc::clone(&wake);
        let join = thread::Builder::new()
            .name("renderer-worker".to_owned())
            .stack_size(WORKER_STACK_BYTES)
            .spawn(move || {
                let runtime = match tokio::runtime::Builder::new_current_thread()
                    .enable_time()
                    .build()
                {
                    Ok(runtime) => runtime,
                    Err(error) => {
                        logging::error!(
                            target: "renderer::worker",
                            "worker runtime failed: {error}"
                        );
                        return;
                    }
                };
                runtime.block_on(run(
                    inbox_rx,
                    &outbox,
                    client,
                    &stop,
                    group_stops,
                    worker_wake,
                ));
            })?;
        let index = self.workers.len();
        self.workers.push(WorkerHandle {
            inbox: inbox_tx,
            wake,
            in_prompt,
            groups: 0,
            join: Some(join),
        });
        Ok(index)
    }

    // https://html.spec.whatwg.org/multipage/timers-and-user-prompts.html#simple-dialogs — a browsing context group paused in a user prompt never blocks an unrelated group on the same site.
    fn pick_worker_for_group(&mut self, group: RendererGroup) -> io::Result<usize> {
        if let Some(&worker) = self.group_to_worker.get(&group) {
            return Ok(worker);
        }
        let candidate = self
            .workers
            .iter()
            .enumerate()
            .filter(|(_, worker)| !worker.in_prompt.load(Ordering::Acquire))
            .min_by_key(|(_, worker)| worker.groups)
            .map(|(index, worker)| (index, worker.groups));
        let chosen = match candidate {
            Some((index, 0)) => index,
            Some((index, _)) if self.workers.len() >= self.max_workers => index,
            Some(_) | None => self.spawn_worker()?,
        };
        self.group_to_worker.insert(group, chosen);
        self.workers[chosen].groups += 1;
        Ok(chosen)
    }

    fn worker_for_assignment(&self, assignment: RendererAssignmentId) -> Option<usize> {
        let group = self.assignment_to_group.get(&assignment)?;
        self.group_to_worker.get(group).copied()
    }

    fn send_to(&self, worker: usize, message: ToRenderer) -> bool {
        let queue = message.queue();
        let sent = self.workers[worker].inbox.try_send(message, queue).is_ok();
        if sent {
            self.workers[worker].wake.notify_one();
        }
        sent
    }

    fn send_all(&self, message: &ToRenderer, lossy: bool) -> bool {
        for worker in &self.workers {
            let result = if lossy {
                worker.inbox.try_send_lossy(message.clone(), Queue::Data)
            } else {
                worker.inbox.try_send(message.clone(), message.queue())
            };
            if result.is_err() {
                return false;
            }
            worker.wake.notify_one();
        }
        true
    }

    fn route(&mut self, message: ToRenderer) -> bool {
        match message {
            Frame::Notify(notice) => self.route_notice(notice),
            Frame::Call { id, body } => self.route_call(id, body),
            Frame::RequestChunk { id, bytes } => self
                .response_to_worker
                .get(&id)
                .copied()
                .is_none_or(|worker| self.send_to(worker, Frame::RequestChunk { id, bytes })),
            Frame::RequestEnd { id, error } => self
                .response_to_worker
                .remove(&id)
                .is_none_or(|worker| self.send_to(worker, Frame::RequestEnd { id, error })),
            Frame::Cancel { id } => self
                .response_to_worker
                .remove(&id)
                .is_none_or(|worker| self.send_to(worker, Frame::Cancel { id })),
            Frame::Reply { .. } | Frame::ResponseChunk { .. } => true,
        }
    }

    fn route_call(&mut self, id: RequestId, body: RendererCall) -> bool {
        match body {
            RendererCall::Assign { assignment, group } => self.route_assign(id, assignment, group),
            RendererCall::Command {
                assignment,
                command,
            } => self.worker_for_assignment(assignment).is_none_or(|worker| {
                self.send_to(
                    worker,
                    Frame::Call {
                        id,
                        body: RendererCall::Command {
                            assignment,
                            command,
                        },
                    },
                )
            }),
            RendererCall::Response { response } => {
                let Some(worker) = self.worker_for_assignment(response.assignment) else {
                    return true;
                };
                self.response_to_worker.insert(id, worker);
                self.send_to(
                    worker,
                    Frame::Call {
                        id,
                        body: RendererCall::Response { response },
                    },
                )
            }
        }
    }

    fn route_assign(
        &mut self,
        id: RequestId,
        assignment: RendererAssignmentId,
        group: RendererGroup,
    ) -> bool {
        let Ok(worker) = self.pick_worker_for_group(group) else {
            return false;
        };
        if self.assignment_to_group.insert(assignment, group).is_none() {
            *self.group_assignments.entry(group).or_insert(0) += 1;
        }
        self.send_to(
            worker,
            Frame::Call {
                id,
                body: RendererCall::Assign { assignment, group },
            },
        )
    }

    fn route_notice(&mut self, notice: HostNotice) -> bool {
        match notice {
            HostNotice::Hello {
                identity,
                js_heap_limit,
            } => {
                self.hello = Some((identity.clone(), js_heap_limit));
                self.send_all(
                    &Frame::Notify(HostNotice::Hello {
                        identity,
                        js_heap_limit,
                    }),
                    false,
                )
            }
            HostNotice::RegisterFont { bytes } => {
                self.fonts.push(bytes.clone());
                self.send_all(&Frame::Notify(HostNotice::RegisterFont { bytes }), false)
            }
            HostNotice::Shutdown => {
                let _ = self.send_all(&Frame::Notify(HostNotice::Shutdown), false);
                false
            }
            HostNotice::Adopt { assignment, opener } => self.route_adopt(assignment, opener),
            HostNotice::Release { assignment } => self.route_release(assignment),
            HostNotice::WebSocketEvent { assignment, .. }
            | HostNotice::ExtensionEvent {
                target: assignment, ..
            }
            | HostNotice::ServiceWorker(ServiceWorkerNotice {
                target: ServiceWorkerTarget::Worker { assignment, .. },
                ..
            }) => self
                .worker_for_assignment(assignment)
                .is_none_or(|worker| self.send_to(worker, Frame::Notify(notice))),
            HostNotice::StorageEvent { .. } | HostNotice::BroadcastMessage { .. } => {
                self.send_all(&Frame::Notify(notice), true)
            }
            HostNotice::ServiceWorker(ServiceWorkerNotice {
                target: ServiceWorkerTarget::Registration,
                ..
            }) => self.send_all(&Frame::Notify(notice), false),
        }
    }

    fn route_adopt(
        &mut self,
        assignment: RendererAssignmentId,
        opener: RendererAssignmentId,
    ) -> bool {
        let Some(&group) = self.assignment_to_group.get(&opener) else {
            return true;
        };
        let Some(&worker) = self.group_to_worker.get(&group) else {
            return true;
        };
        if self.assignment_to_group.insert(assignment, group).is_none() {
            *self.group_assignments.entry(group).or_insert(0) += 1;
        }
        self.send_to(
            worker,
            Frame::Notify(HostNotice::Adopt { assignment, opener }),
        )
    }

    fn route_release(&mut self, assignment: RendererAssignmentId) -> bool {
        let Some(group) = self.assignment_to_group.remove(&assignment) else {
            return true;
        };
        let worker = self.group_to_worker.get(&group).copied();
        let mut emptied = false;
        if let Some(count) = self.group_assignments.get_mut(&group) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                self.group_assignments.remove(&group);
                emptied = true;
            }
        }
        if emptied {
            if let Some(group_stop) = self.group_stops.lock().get(&group) {
                group_stop.request();
            }
            if let Some(worker_index) = self.group_to_worker.remove(&group) {
                self.workers[worker_index].groups =
                    self.workers[worker_index].groups.saturating_sub(1);
            }
        }
        worker.is_none_or(|worker_index| {
            self.send_to(
                worker_index,
                Frame::Notify(HostNotice::Release { assignment }),
            )
        })
    }

    fn shutdown(&mut self) {
        stop_all(&self.stop, &self.group_stops);
        for worker in &self.workers {
            let _ = worker
                .inbox
                .try_send(Frame::Notify(HostNotice::Shutdown), Queue::Data);
            worker.wake.notify_one();
        }
        for worker in &mut self.workers {
            if let Some(join) = worker.join.take() {
                let _ = join.join();
            }
        }
    }
}

fn read_messages(
    mut input: Box<dyn Read + Send>,
    router: &mut WorkerRouter,
    client: &Arc<ServiceClient>,
    stop: &Arc<Stop>,
    group_stops: &SyncMutex<HashMap<RendererGroup, Arc<Stop>>>,
) -> io::Result<()> {
    let mut buffer = Vec::new();
    let mut greeted = false;
    let mut status = Ok(());
    loop {
        let frame = match read_frame(&mut input, &mut buffer) {
            Ok(Some(frame)) => frame,
            Ok(None) => break,
            Err(error) => {
                logging::error!(target: "renderer::ipc", "bad host message: {error}");
                status = Err(error);
                break;
            }
        };
        let message = match frame.kind {
            FrameKind::Control => match decode_control::<ToRenderer>(&buffer) {
                Ok(message) => message,
                Err(error) => {
                    logging::error!(target: "renderer::ipc", "bad host message: {error}");
                    break;
                }
            },
            FrameKind::RequestChunk => Frame::RequestChunk {
                id: RequestId::new(frame.request),
                bytes: buffer.clone(),
            },
            FrameKind::ResponseChunk => Frame::ResponseChunk {
                id: RequestId::new(frame.request),
                bytes: buffer.clone(),
            },
        };
        if !greeted {
            match message {
                hello @ Frame::Notify(HostNotice::Hello { .. }) => {
                    greeted = true;
                    if !router.route(hello) {
                        break;
                    }
                    continue;
                }
                Frame::Reply { id, body } => {
                    client.deliver(id, body);
                    continue;
                }
                _ => {
                    logging::error!(target: "renderer::ipc", "message before handshake");
                    break;
                }
            }
        }
        match message {
            Frame::Notify(HostNotice::Hello { .. }) => {
                logging::error!(target: "renderer::ipc", "duplicate handshake");
                break;
            }
            Frame::Reply { id, body } => {
                client.deliver(id, body);
            }
            other => {
                if !router.route(other) {
                    break;
                }
            }
        }
    }
    stop_all(stop, group_stops);
    client.close();
    status
}

fn write_messages(
    rx: &blocking::BlockingReceiver<FromRenderer>,
    mut output: Box<dyn Write + Send>,
) -> io::Result<()> {
    while let Some(message) = rx.recv() {
        match message {
            Frame::RequestChunk { id, bytes } => {
                write_frame(&mut output, FrameKind::RequestChunk, id.get(), &bytes)?;
            }
            Frame::ResponseChunk { id, bytes } => {
                write_frame(&mut output, FrameKind::ResponseChunk, id.get(), &bytes)?;
            }
            _ => crate::native::process::channel::write_control(&mut output, &message)?,
        }
    }
    Ok(())
}

pub(crate) type ServiceClient = BlockingClient<RendererToBrowser, BrowserToRenderer>;

struct ProcessHostClient {
    client: Arc<ServiceClient>,
    in_prompt: Arc<AtomicBool>,
}

impl ProcessHostClient {
    fn new(client: Arc<ServiceClient>, in_prompt: Arc<AtomicBool>) -> Self {
        Self { client, in_prompt }
    }
}

struct PromptGuard(Option<Arc<AtomicBool>>);

impl Drop for PromptGuard {
    fn drop(&mut self) {
        if let Some(flag) = &self.0 {
            flag.store(false, Ordering::Release);
        }
    }
}

impl HostClient for ProcessHostClient {
    fn call(
        &self,
        assignment: RendererAssignmentId,
        call: ServiceCall,
    ) -> Option<crate::wire::ServicePayload> {
        let _guard = if matches!(
            call,
            ServiceCall::BrowsingContext(crate::wire::BrowsingContextCall::UserPrompt(_))
        ) {
            self.in_prompt.store(true, Ordering::Release);
            Some(PromptGuard(Some(Arc::clone(&self.in_prompt))))
        } else {
            None
        };
        self.client
            .call(BrowserCall { assignment, call }, Queue::Data)
            .ok()
    }

    fn call_with(
        &self,
        assignment: RendererAssignmentId,
        call: ServiceCall,
        completion: ServiceCompletion,
    ) {
        let _call = self.client.call_with(
            BrowserCall { assignment, call },
            Queue::Data,
            move |reply| completion(reply.ok()),
        );
    }

    fn start_dial(
        &self,
        assignment: RendererAssignmentId,
        request: DialRequest,
        completion: DialCompletion,
    ) -> DialCancellation {
        let id = self.client.call_with(
            BrowserCall {
                assignment,
                call: ServiceCall::Network(NetworkCall::Dial(network::Dial(Box::new(request)))),
            },
            Queue::Data,
            move |reply| match reply.map(|payload| payload.decode::<network::Dial>()) {
                Ok(Ok(Ok(outcome))) => completion(outcome),
                Ok(Ok(Err(_))) => completion(Err(renderer::DialFailure::Cancelled)),
                Ok(Err(_)) | Err(_) => completion(Err(renderer::DialFailure::Connect)),
            },
        );
        let client = Arc::clone(&self.client);
        Box::new(move || {
            if let Some(id) = id {
                let _call = client.call_with(
                    BrowserCall {
                        assignment,
                        call: ServiceCall::Network(NetworkCall::CancelDial(network::CancelDial {
                            id,
                        })),
                    },
                    Queue::Data,
                    |_| {},
                );
            }
        })
    }
}

async fn run(
    mut inbox: exchange::Receiver<ToRenderer>,
    outbox: &blocking::BlockingSender<FromRenderer>,
    client: Arc<dyn HostClient>,
    stop: &Arc<Stop>,
    group_stops: Arc<SyncMutex<HashMap<RendererGroup, Arc<Stop>>>>,
    wake: Arc<Notify>,
) {
    let mut session = Session::with_group_stops(
        Arc::clone(stop),
        group_stops,
        Arc::clone(&wake),
        client,
        renderer::WorkerHosting::Threads,
    );
    let mut out = |message: FromRenderer| {
        let queue = message.queue();
        outbox.try_send(message, queue).is_ok()
    };
    loop {
        if stop.is_set() {
            stop.request();
            break;
        }
        let mut alive = true;
        while alive {
            match poll_inbox(&mut inbox).await {
                Polled::Empty => break,
                Polled::Received(received) => {
                    alive = session.handle(*received, &mut out);
                }
            }
        }
        if !alive {
            stop.request();
            break;
        }
        let pumped = session.pump(Instant::now(), &mut out, &mut || inbox.has_pending());
        if pumped.failed {
            stop.request();
            break;
        }
        if pumped.ran {
            tokio::task::yield_now().await;
        } else {
            let deadline = pumped.next_deadline;
            tokio::select! {
                received = inbox.recv() => {
                    if !session.handle(received, &mut out) {
                        stop.request();
                        break;
                    }
                }
                () = wake.notified() => {}
                () = wait_for_deadline(deadline) => {}
            }
        }
    }
    session.shutdown();
}

enum Polled {
    Empty,
    Received(Box<Option<ToRenderer>>),
}

async fn poll_inbox(inbox: &mut exchange::Receiver<ToRenderer>) -> Polled {
    tokio::select! {
        biased;
        received = inbox.recv() => Polled::Received(Box::new(received)),
        () = std::future::ready(()) => Polled::Empty,
    }
}

async fn wait_for_deadline(deadline: Option<Instant>) {
    match deadline {
        Some(deadline) => rt::sleep_until(deadline).await,
        None => std::future::pending().await,
    }
}
