use rt::SyncMutex;
use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, oneshot, watch};

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct RequestId(u64);

impl RequestId {
    pub(crate) const fn new(raw: u64) -> Self {
        Self(raw)
    }

    pub(crate) const fn get(self) -> u64 {
        self.0
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) enum Frame<C, R, N> {
    Call {
        id: RequestId,
        body: C,
    },
    Reply {
        id: RequestId,
        body: R,
    },
    Notify(N),
    RequestChunk {
        id: RequestId,
        #[serde(skip, default)]
        bytes: Vec<u8>,
    },
    RequestEnd {
        id: RequestId,
        error: Option<String>,
    },
    ResponseChunk {
        id: RequestId,
        #[serde(skip, default)]
        bytes: Vec<u8>,
    },
    Cancel {
        id: RequestId,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Error {
    Closed,
    Protocol,
    SubscriberLimit,
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Closed => formatter.write_str("exchange closed"),
            Self::Protocol => formatter.write_str("exchange protocol violation"),
            Self::SubscriberLimit => formatter.write_str("exchange subscriber limit reached"),
        }
    }
}

impl std::error::Error for Error {}

#[derive(Clone, Copy)]
pub(crate) enum Queue {
    Control,
    Data,
}

pub(crate) trait Lane {
    fn queue(&self) -> Queue;
}

pub(crate) trait Direction: 'static {
    type Call: Send + 'static;
    type Reply: Send + 'static;
    type Notice: Clone + Send + 'static;
}

impl<C, R, N> Lane for Frame<C, R, N> {
    fn queue(&self) -> Queue {
        match self {
            Self::Cancel { .. } => Queue::Control,
            Self::Call { .. }
            | Self::Reply { .. }
            | Self::Notify(_)
            | Self::RequestChunk { .. }
            | Self::RequestEnd { .. }
            | Self::ResponseChunk { .. } => Queue::Data,
        }
    }
}

pub(crate) struct Sender<T> {
    control: mpsc::Sender<T>,
    data: mpsc::Sender<T>,
    closed: watch::Sender<bool>,
}

impl<T> Clone for Sender<T> {
    fn clone(&self) -> Self {
        Self {
            control: self.control.clone(),
            data: self.data.clone(),
            closed: self.closed.clone(),
        }
    }
}

impl<T> Sender<T> {
    fn channel(&self, queue: Queue) -> &mpsc::Sender<T> {
        match queue {
            Queue::Control => &self.control,
            Queue::Data => &self.data,
        }
    }

    fn disconnect(&self) {
        let _result = self.closed.send(true);
    }

    pub(crate) fn is_closed(&self) -> bool {
        *self.closed.borrow() || self.control.is_closed()
    }

    pub(crate) async fn send(&self, value: T, queue: Queue) -> Result<(), Error> {
        let mut closed = self.closed.subscribe();
        if *closed.borrow() {
            return Err(Error::Closed);
        }
        tokio::select! {
            biased;
            result = self.channel(queue).send(value) => result.map_err(|_| Error::Closed),
            () = wait_closed(&mut closed) => Err(Error::Closed),
        }
    }

    pub(crate) fn try_send(&self, value: T, queue: Queue) -> Result<(), Error> {
        if self.is_closed() {
            return Err(Error::Closed);
        }
        match self.channel(queue).try_send(value) {
            Ok(()) => Ok(()),
            Err(mpsc::error::TrySendError::Closed(_)) => Err(Error::Closed),
            Err(mpsc::error::TrySendError::Full(_)) => {
                self.disconnect();
                Err(Error::Closed)
            }
        }
    }

    pub(crate) fn try_send_lossy(&self, value: T, queue: Queue) -> Result<(), Error> {
        if self.is_closed() {
            return Err(Error::Closed);
        }
        match self.channel(queue).try_send(value) {
            Err(mpsc::error::TrySendError::Closed(_)) => Err(Error::Closed),
            Ok(()) | Err(mpsc::error::TrySendError::Full(_)) => Ok(()),
        }
    }

    pub(crate) fn try_send_or_back(&self, value: T, queue: Queue) -> Result<Option<T>, Error> {
        if self.is_closed() {
            return Err(Error::Closed);
        }
        match self.channel(queue).try_send(value) {
            Ok(()) => Ok(None),
            Err(mpsc::error::TrySendError::Full(value)) => Ok(Some(value)),
            Err(mpsc::error::TrySendError::Closed(_)) => Err(Error::Closed),
        }
    }

    pub(crate) async fn reserve(&self, queue: Queue) -> Result<mpsc::OwnedPermit<T>, Error> {
        let mut closed = self.closed.subscribe();
        if *closed.borrow() {
            return Err(Error::Closed);
        }
        tokio::select! {
            biased;
            permit = self.channel(queue).clone().reserve_owned() => {
                permit.map_err(|_| Error::Closed)
            }
            () = wait_closed(&mut closed) => Err(Error::Closed),
        }
    }
}

pub(crate) struct Receiver<T> {
    control: mpsc::Receiver<T>,
    data: mpsc::Receiver<T>,
    closed: watch::Receiver<bool>,
}

impl<T> Receiver<T> {
    pub(crate) fn has_pending(&self) -> bool {
        !self.control.is_empty() || !self.data.is_empty() || *self.closed.borrow()
    }

    pub(crate) async fn recv(&mut self) -> Option<T> {
        if *self.closed.borrow() {
            self.control.close();
            self.data.close();
            return None;
        }
        tokio::select! {
            biased;
            frame = self.control.recv() => match frame {
                Some(frame) => Some(frame),
                None => self.data.recv().await,
            },
            frame = self.data.recv() => match frame {
                Some(frame) => Some(frame),
                None => self.control.recv().await,
            },
            () = wait_closed(&mut self.closed) => {
                self.control.close();
                self.data.close();
                None
            },
        }
    }
}

async fn wait_closed(closed: &mut watch::Receiver<bool>) {
    loop {
        if *closed.borrow_and_update() {
            return;
        }
        if closed.changed().await.is_err() {
            return;
        }
    }
}

pub(crate) fn pair<T>(control: usize, data: usize) -> (Sender<T>, Receiver<T>) {
    let (control_tx, control_rx) = mpsc::channel(control);
    let (data_tx, data_rx) = mpsc::channel(data);
    let (closed, closed_rx) = watch::channel(false);
    (
        Sender {
            control: control_tx,
            data: data_tx,
            closed,
        },
        Receiver {
            control: control_rx,
            data: data_rx,
            closed: closed_rx,
        },
    )
}

enum Pending<R> {
    Unary(oneshot::Sender<Result<R, Error>>),
    Download {
        bytes: Vec<u8>,
        limit: usize,
        reply: oneshot::Sender<Result<(R, Vec<u8>), Error>>,
    },
}

type PendingMap<R> = Arc<SyncMutex<HashMap<RequestId, Pending<R>>>>;
struct SubscriberBacklog<N> {
    queue: VecDeque<N>,
    draining: bool,
}

struct Subscriber<N> {
    sender: mpsc::Sender<N>,
    backlog: Arc<SyncMutex<SubscriberBacklog<N>>>,
}

type Subscribers<N> = Arc<SyncMutex<Vec<Subscriber<N>>>>;

pub(crate) struct Client<Out: Direction, In: Direction> {
    tx: Sender<Frame<Out::Call, Out::Reply, Out::Notice>>,
    pending: PendingMap<In::Reply>,
    subscribers: Subscribers<In::Notice>,
    next: Arc<AtomicU64>,
}

impl<Out: Direction, In: Direction> Clone for Client<Out, In> {
    fn clone(&self) -> Self {
        Self {
            tx: self.tx.clone(),
            pending: Arc::clone(&self.pending),
            subscribers: Arc::clone(&self.subscribers),
            next: Arc::clone(&self.next),
        }
    }
}

impl<Out: Direction, In: Direction> Client<Out, In> {
    pub(crate) async fn call(&self, body: Out::Call, queue: Queue) -> Result<In::Reply, Error> {
        let (id, receiver) = self.start_call(body, queue, Pending::Unary).await?;
        let mut cancel =
            CancelOnDrop::<Out, In>::new(id, self.tx.clone(), Arc::clone(&self.pending));
        let result = receiver.await.unwrap_or(Err(Error::Closed));
        cancel.disarm();
        result
    }

    pub(crate) async fn call_download(
        &self,
        body: Out::Call,
        limit: usize,
        queue: Queue,
    ) -> Result<(In::Reply, Vec<u8>), Error> {
        let (id, receiver) = self
            .start_call(body, queue, |reply| Pending::Download {
                bytes: Vec::new(),
                limit,
                reply,
            })
            .await?;
        let mut cancel =
            CancelOnDrop::<Out, In>::new(id, self.tx.clone(), Arc::clone(&self.pending));
        let result = receiver.await.unwrap_or(Err(Error::Closed));
        cancel.disarm();
        result
    }

    pub(crate) async fn begin_upload(
        &self,
        body: Out::Call,
        queue: Queue,
    ) -> Result<Upload<Out, In>, Error> {
        let (id, reply) = self.start_call(body, queue, Pending::Unary).await?;
        Ok(Upload {
            id,
            tx: self.tx.clone(),
            pending: Arc::clone(&self.pending),
            reply: Some(reply),
        })
    }

    pub(crate) fn try_notify(&self, notice: Out::Notice, queue: Queue) -> Result<(), Error> {
        self.tx.try_send(Frame::Notify(notice), queue)
    }

    pub(crate) fn try_notify_lossy(&self, notice: Out::Notice, queue: Queue) -> Result<(), Error> {
        self.tx.try_send_lossy(Frame::Notify(notice), queue)
    }

    pub(crate) fn try_notify_or_back(
        &self,
        notice: Out::Notice,
        queue: Queue,
    ) -> Result<Option<Out::Notice>, Error> {
        match self.tx.try_send_or_back(Frame::Notify(notice), queue)? {
            None => Ok(None),
            Some(Frame::Notify(notice)) => Ok(Some(notice)),
            Some(_) => Err(Error::Protocol),
        }
    }

    pub(crate) async fn notify(&self, notice: Out::Notice, queue: Queue) -> Result<(), Error> {
        self.tx.send(Frame::Notify(notice), queue).await
    }

    pub(crate) fn subscribe(
        &self,
        capacity: usize,
        limit: usize,
    ) -> Result<mpsc::Receiver<In::Notice>, Error> {
        if self.tx.is_closed() {
            return Err(Error::Closed);
        }
        let (tx, rx) = mpsc::channel(capacity);
        let mut subscribers = self.subscribers.lock();
        subscribers.retain(|subscriber| !subscriber.sender.is_closed());
        if subscribers.len() == limit {
            return Err(Error::SubscriberLimit);
        }
        subscribers.push(Subscriber {
            sender: tx,
            backlog: Arc::new(SyncMutex::new(SubscriberBacklog {
                queue: VecDeque::new(),
                draining: false,
            })),
        });
        Ok(rx)
    }

    #[must_use]
    pub(crate) fn is_closed(&self) -> bool {
        self.tx.is_closed()
    }

    #[must_use]
    pub(crate) fn subscriber_probe(&self) -> SubscriberProbe<In> {
        SubscriberProbe {
            subscribers: Arc::clone(&self.subscribers),
        }
    }

    async fn start_call<T>(
        &self,
        body: Out::Call,
        queue: Queue,
        pending: impl FnOnce(oneshot::Sender<Result<T, Error>>) -> Pending<In::Reply>,
    ) -> Result<(RequestId, oneshot::Receiver<Result<T, Error>>), Error> {
        let permit = self.tx.reserve(queue).await?;
        let id = self.next_id();
        let (reply, receiver) = oneshot::channel();
        self.pending.lock().insert(id, pending(reply));
        permit.send(Frame::Call { id, body });
        Ok((id, receiver))
    }

    fn next_id(&self) -> RequestId {
        RequestId::new(self.next.fetch_add(1, Ordering::Relaxed))
    }
}

struct CancelOnDrop<Out: Direction, In: Direction> {
    id: RequestId,
    tx: Sender<Frame<Out::Call, Out::Reply, Out::Notice>>,
    pending: PendingMap<In::Reply>,
    armed: bool,
}

impl<Out: Direction, In: Direction> CancelOnDrop<Out, In> {
    fn new(
        id: RequestId,
        tx: Sender<Frame<Out::Call, Out::Reply, Out::Notice>>,
        pending: PendingMap<In::Reply>,
    ) -> Self {
        Self {
            id,
            tx,
            pending,
            armed: true,
        }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl<Out: Direction, In: Direction> Drop for CancelOnDrop<Out, In> {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        self.pending.lock().remove(&self.id);
        let _result = self
            .tx
            .try_send(Frame::Cancel { id: self.id }, Queue::Control);
    }
}

pub(crate) struct Upload<Out: Direction, In: Direction> {
    id: RequestId,
    tx: Sender<Frame<Out::Call, Out::Reply, Out::Notice>>,
    pending: PendingMap<In::Reply>,
    reply: Option<oneshot::Receiver<Result<In::Reply, Error>>>,
}

impl<Out: Direction, In: Direction> Upload<Out, In> {
    pub(crate) async fn write(&self, bytes: Vec<u8>) -> Result<(), Error> {
        self.tx
            .send(Frame::RequestChunk { id: self.id, bytes }, Queue::Data)
            .await
    }

    pub(crate) async fn finish(self) -> Result<In::Reply, Error> {
        self.end(None).await
    }

    pub(crate) async fn abort(self, message: String) -> Result<In::Reply, Error> {
        self.end(Some(message)).await
    }

    async fn end(mut self, error: Option<String>) -> Result<In::Reply, Error> {
        if self
            .tx
            .send(Frame::RequestEnd { id: self.id, error }, Queue::Data)
            .await
            .is_err()
        {
            self.remove_pending();
            return Err(Error::Closed);
        }
        let Some(receiver) = self.reply.take() else {
            return Err(Error::Protocol);
        };
        let mut cancel =
            CancelOnDrop::<Out, In>::new(self.id, self.tx.clone(), Arc::clone(&self.pending));
        let result = receiver.await.unwrap_or(Err(Error::Closed));
        cancel.disarm();
        result
    }

    fn remove_pending(&self) {
        self.pending.lock().remove(&self.id);
    }
}

impl<Out: Direction, In: Direction> Drop for Upload<Out, In> {
    fn drop(&mut self) {
        if self.reply.is_none() {
            return;
        }
        self.remove_pending();
        let _result = self
            .tx
            .try_send(Frame::Cancel { id: self.id }, Queue::Control);
    }
}

#[derive(Debug)]
pub(crate) enum ServerInput<C, N> {
    Call { id: RequestId, body: C },
    Notify(N),
    RequestChunk,
    RequestEnd,
    Cancel { id: RequestId },
}

impl<C, N> Lane for ServerInput<C, N> {
    fn queue(&self) -> Queue {
        match self {
            Self::Cancel { .. } => Queue::Control,
            Self::Call { .. } | Self::Notify(_) | Self::RequestChunk | Self::RequestEnd => {
                Queue::Data
            }
        }
    }
}

pub(crate) struct Server<Out: Direction, In: Direction> {
    tx: Sender<Frame<Out::Call, Out::Reply, Out::Notice>>,
    rx: Receiver<ServerInput<In::Call, In::Notice>>,
}

pub(crate) struct Notifier<Out: Direction> {
    tx: Sender<Frame<Out::Call, Out::Reply, Out::Notice>>,
}

pub(crate) struct Responder<Out: Direction> {
    tx: Sender<Frame<Out::Call, Out::Reply, Out::Notice>>,
}

impl<Out: Direction> Clone for Responder<Out> {
    fn clone(&self) -> Self {
        Self {
            tx: self.tx.clone(),
        }
    }
}

impl<Out: Direction> Responder<Out> {
    pub(crate) async fn reply(
        &self,
        id: RequestId,
        body: Out::Reply,
        queue: Queue,
    ) -> Result<(), Error> {
        self.tx.send(Frame::Reply { id, body }, queue).await
    }
}

impl<Out: Direction> Clone for Notifier<Out> {
    fn clone(&self) -> Self {
        Self {
            tx: self.tx.clone(),
        }
    }
}

impl<Out: Direction> Notifier<Out> {
    pub(crate) async fn notify(&self, notice: Out::Notice, queue: Queue) -> Result<(), Error> {
        self.tx.send(Frame::Notify(notice), queue).await
    }

    pub(crate) fn try_notify_lossy(&self, notice: Out::Notice, queue: Queue) -> Result<(), Error> {
        self.tx.try_send_lossy(Frame::Notify(notice), queue)
    }
}

impl<Out: Direction, In: Direction> Server<Out, In> {
    pub(crate) async fn recv(&mut self) -> Option<ServerInput<In::Call, In::Notice>> {
        self.rx.recv().await
    }

    pub(crate) async fn reply(
        &self,
        id: RequestId,
        body: Out::Reply,
        queue: Queue,
    ) -> Result<(), Error> {
        self.tx.send(Frame::Reply { id, body }, queue).await
    }

    pub(crate) fn notifier(&self) -> Notifier<Out> {
        Notifier {
            tx: self.tx.clone(),
        }
    }

    pub(crate) fn responder(&self) -> Responder<Out> {
        Responder {
            tx: self.tx.clone(),
        }
    }
}

pub(crate) struct SubscriberProbe<In: Direction> {
    subscribers: Subscribers<In::Notice>,
}

impl<In: Direction> SubscriberProbe<In> {
    #[must_use]
    pub(crate) fn has_subscribers(&self) -> bool {
        self.subscribers
            .lock()
            .iter()
            .any(|subscriber| !subscriber.sender.is_closed())
    }
}

pub(crate) struct Router<In: Direction> {
    pending: PendingMap<In::Reply>,
    subscribers: Subscribers<In::Notice>,
    server: Sender<ServerInput<In::Call, In::Notice>>,
}

impl<In: Direction> Clone for Router<In> {
    fn clone(&self) -> Self {
        Self {
            pending: Arc::clone(&self.pending),
            subscribers: Arc::clone(&self.subscribers),
            server: self.server.clone(),
        }
    }
}

impl<In: Direction> Router<In> {
    pub(crate) fn route(&self, frame: Frame<In::Call, In::Reply, In::Notice>) -> Result<(), Error> {
        match frame {
            Frame::Call { id, body } => self.send_server(ServerInput::Call { id, body }),
            Frame::Reply { id, body } => {
                route_reply(&self.pending, id, body);
                Ok(())
            }
            Frame::Notify(notice) => {
                route_notice(&self.subscribers, &notice);
                let closed_before = self.server.is_closed();
                match self
                    .server
                    .try_send(ServerInput::Notify(notice), Queue::Data)
                {
                    Ok(()) => Ok(()),
                    Err(_) if closed_before => Ok(()),
                    Err(error) => Err(error),
                }
            }
            Frame::RequestChunk { .. } => self.send_server(ServerInput::RequestChunk),
            Frame::RequestEnd { .. } => self.send_server(ServerInput::RequestEnd),
            Frame::ResponseChunk { id, bytes } => route_chunk(&self.pending, id, &bytes),
            Frame::Cancel { id } => self.send_server(ServerInput::Cancel { id }),
        }
    }

    pub(crate) fn close(&self) {
        fail_pending(&self.pending);
        self.server.disconnect();
    }

    fn send_server(&self, input: ServerInput<In::Call, In::Notice>) -> Result<(), Error> {
        let queue = input.queue();
        self.server.try_send(input, queue)
    }
}

type Endpoint<Out, In> = (Client<Out, In>, Server<Out, In>, Router<In>);
type Bound<Out, In> = (Client<Out, In>, Server<Out, In>);
type Local<Out, In> = (Client<Out, In>, Server<In, Out>);

pub(crate) fn endpoint<Out: Direction, In: Direction>(
    tx: Sender<Frame<Out::Call, Out::Reply, Out::Notice>>,
    capacity: usize,
) -> Endpoint<Out, In> {
    let pending = Arc::new(SyncMutex::new(HashMap::new()));
    let subscribers = Arc::new(SyncMutex::new(Vec::new()));
    let (server_tx, server_rx) = pair(capacity, capacity);
    let client = Client {
        tx: tx.clone(),
        pending: Arc::clone(&pending),
        subscribers: Arc::clone(&subscribers),
        next: Arc::new(AtomicU64::new(1)),
    };
    let server = Server { tx, rx: server_rx };
    let router = Router {
        pending,
        subscribers,
        server: server_tx,
    };
    (client, server, router)
}

pub(crate) fn bind<Out: Direction, In: Direction>(
    tx: Sender<Frame<Out::Call, Out::Reply, Out::Notice>>,
    mut rx: Receiver<Frame<In::Call, In::Reply, In::Notice>>,
    capacity: usize,
) -> Bound<Out, In> {
    let closed = tx.closed.clone();
    let (client, server, router) = endpoint(tx, capacity);
    rt::spawn(async move {
        loop {
            let Some(frame) = rx.recv().await else {
                break;
            };
            if router.route(frame).is_err() {
                break;
            }
        }
        router.close();
        let _result = closed.send(true);
    });
    (client, server)
}

pub(crate) fn local<Out: Direction, In: Direction>(capacity: usize) -> Local<Out, In> {
    local_lanes(capacity, capacity)
}

fn local_lanes<Out: Direction, In: Direction>(control: usize, data: usize) -> Local<Out, In> {
    let (to_server, from_client) = pair(control, data);
    let (to_client, from_server) = pair(control, data);
    let (client, _client_server) = bind(to_server, from_server, control.max(data));
    let (_server_client, server) = bind(to_client, from_client, control.max(data));
    (client, server)
}

fn route_reply<R>(pending: &SyncMutex<HashMap<RequestId, Pending<R>>>, id: RequestId, body: R) {
    let waiting = pending.lock().remove(&id);
    match waiting {
        Some(Pending::Unary(reply)) => {
            let _result = reply.send(Ok(body));
        }
        Some(Pending::Download { bytes, reply, .. }) => {
            let _result = reply.send(Ok((body, bytes)));
        }
        None => {}
    }
}

fn route_chunk<R>(
    pending: &SyncMutex<HashMap<RequestId, Pending<R>>>,
    id: RequestId,
    bytes: &[u8],
) -> Result<(), Error> {
    let mut pending = pending.lock();
    match pending.get_mut(&id) {
        Some(Pending::Download {
            bytes: buffer,
            limit,
            ..
        }) => {
            if buffer.len().saturating_add(bytes.len()) > *limit {
                return Err(Error::Protocol);
            }
            buffer.extend_from_slice(bytes);
            Ok(())
        }
        Some(Pending::Unary(_)) => Err(Error::Protocol),
        None => Ok(()),
    }
}

fn route_notice<N: Clone + Send + 'static>(
    subscribers: &SyncMutex<Vec<Subscriber<N>>>,
    notice: &N,
) {
    let mut subscribers = subscribers.lock();
    subscribers.retain(|subscriber| {
        if subscriber.sender.is_closed() {
            return false;
        }
        let mut backlog = subscriber.backlog.lock();
        if backlog.draining || !backlog.queue.is_empty() {
            backlog.queue.push_back(notice.clone());
            if !backlog.draining {
                backlog.draining = true;
                spawn_subscriber_drain(subscriber.sender.clone(), Arc::clone(&subscriber.backlog));
            }
            return true;
        }
        match subscriber.sender.try_send(notice.clone()) {
            Ok(()) => true,
            Err(mpsc::error::TrySendError::Full(value)) => {
                backlog.queue.push_back(value);
                backlog.draining = true;
                spawn_subscriber_drain(subscriber.sender.clone(), Arc::clone(&subscriber.backlog));
                true
            }
            Err(mpsc::error::TrySendError::Closed(_)) => false,
        }
    });
}

fn spawn_subscriber_drain<N: Send + 'static>(
    sender: mpsc::Sender<N>,
    backlog: Arc<SyncMutex<SubscriberBacklog<N>>>,
) {
    rt::spawn(async move {
        loop {
            let next = {
                let mut state = backlog.lock();
                if let Some(item) = state.queue.pop_front() {
                    item
                } else {
                    state.draining = false;
                    return;
                }
            };
            if sender.send(next).await.is_err() {
                let mut state = backlog.lock();
                state.queue.clear();
                state.draining = false;
                return;
            }
        }
    });
}

fn fail_pending<R>(pending: &SyncMutex<HashMap<RequestId, Pending<R>>>) {
    for waiting in pending.lock().drain().map(|(_, waiting)| waiting) {
        match waiting {
            Pending::Unary(reply) => {
                let _result = reply.send(Err(Error::Closed));
            }
            Pending::Download { reply, .. } => {
                let _result = reply.send(Err(Error::Closed));
            }
        }
    }
}
