use rt::SyncMutex;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc as std_mpsc;

use crate::exchange::{Direction, Error, Frame, Queue, RequestId};

pub(crate) struct BlockingSender<T> {
    control: std_mpsc::SyncSender<T>,
    data: std_mpsc::SyncSender<T>,
    wake: std_mpsc::Sender<()>,
    closed: Arc<AtomicBool>,
}

impl<T> Clone for BlockingSender<T> {
    fn clone(&self) -> Self {
        Self {
            control: self.control.clone(),
            data: self.data.clone(),
            wake: self.wake.clone(),
            closed: Arc::clone(&self.closed),
        }
    }
}

impl<T> BlockingSender<T> {
    fn channel(&self, queue: Queue) -> &std_mpsc::SyncSender<T> {
        match queue {
            Queue::Control => &self.control,
            Queue::Data => &self.data,
        }
    }

    fn disconnect(&self) {
        self.closed.store(true, Ordering::Release);
        let _result = self.wake.send(());
    }

    fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Acquire)
    }

    fn send(&self, value: T, queue: Queue) -> Result<(), Error> {
        if self.is_closed() {
            return Err(Error::Closed);
        }
        self.channel(queue).send(value).map_err(|_| Error::Closed)?;
        let _result = self.wake.send(());
        Ok(())
    }

    pub(crate) fn try_send(&self, value: T, queue: Queue) -> Result<(), Error> {
        if self.is_closed() {
            return Err(Error::Closed);
        }
        match self.channel(queue).try_send(value) {
            Ok(()) => {
                let _result = self.wake.send(());
                Ok(())
            }
            Err(std_mpsc::TrySendError::Disconnected(_)) => Err(Error::Closed),
            Err(std_mpsc::TrySendError::Full(_)) => {
                self.disconnect();
                Err(Error::Closed)
            }
        }
    }
}

pub(crate) struct BlockingReceiver<T> {
    control: std_mpsc::Receiver<T>,
    data: std_mpsc::Receiver<T>,
    wake: std_mpsc::Receiver<()>,
    closed: Arc<AtomicBool>,
}

impl<T> BlockingReceiver<T> {
    pub(crate) fn recv(&self) -> Option<T> {
        loop {
            if self.closed.load(Ordering::Acquire) {
                return None;
            }
            if let Ok(value) = self.control.try_recv() {
                return Some(value);
            }
            if let Ok(value) = self.data.try_recv() {
                return Some(value);
            }
            if self.wake.recv().is_err() {
                return self
                    .control
                    .try_recv()
                    .ok()
                    .or_else(|| self.data.try_recv().ok());
            }
        }
    }
}

pub(crate) fn blocking_pair<T>(
    control: usize,
    data: usize,
) -> (BlockingSender<T>, BlockingReceiver<T>) {
    let (control_tx, control_rx) = std_mpsc::sync_channel(control);
    let (data_tx, data_rx) = std_mpsc::sync_channel(data);
    let (wake_tx, wake_rx) = std_mpsc::channel();
    let closed = Arc::new(AtomicBool::new(false));
    (
        BlockingSender {
            control: control_tx,
            data: data_tx,
            wake: wake_tx,
            closed: Arc::clone(&closed),
        },
        BlockingReceiver {
            control: control_rx,
            data: data_rx,
            wake: wake_rx,
            closed,
        },
    )
}

enum BlockingPending<R> {
    Wait(std_mpsc::SyncSender<Result<R, Error>>),
    Callback(Box<dyn FnOnce(Result<R, Error>) + Send>),
}

pub(crate) struct BlockingClient<Out: Direction, In: Direction> {
    tx: BlockingSender<Frame<Out::Call, Out::Reply, Out::Notice>>,
    pending: SyncMutex<HashMap<RequestId, BlockingPending<In::Reply>>>,
    next: AtomicU64,
}

impl<Out: Direction, In: Direction> BlockingClient<Out, In> {
    pub(crate) fn new(tx: BlockingSender<Frame<Out::Call, Out::Reply, Out::Notice>>) -> Self {
        Self {
            tx,
            pending: SyncMutex::new(HashMap::new()),
            next: AtomicU64::new(1),
        }
    }

    pub(crate) fn call(&self, body: Out::Call, queue: Queue) -> Result<In::Reply, Error> {
        let (reply_tx, reply_rx) = std_mpsc::sync_channel(1);
        self.start(body, queue, BlockingPending::Wait(reply_tx))?;
        reply_rx.recv().unwrap_or(Err(Error::Closed))
    }

    pub(crate) fn call_with(
        &self,
        body: Out::Call,
        queue: Queue,
        callback: impl FnOnce(Result<In::Reply, Error>) + Send + 'static,
    ) -> Option<RequestId> {
        self.start(body, queue, BlockingPending::Callback(Box::new(callback)))
            .ok()
    }

    pub(crate) fn deliver(&self, id: RequestId, body: In::Reply) {
        let waiting = self.pending.lock().remove(&id);
        match waiting {
            Some(BlockingPending::Wait(reply)) => {
                let _result = reply.send(Ok(body));
            }
            Some(BlockingPending::Callback(callback)) => callback(Ok(body)),
            None => {}
        }
    }

    pub(crate) fn close(&self) {
        self.tx.disconnect();
        for waiting in self.pending.lock().drain().map(|(_, waiting)| waiting) {
            match waiting {
                BlockingPending::Wait(reply) => {
                    let _result = reply.send(Err(Error::Closed));
                }
                BlockingPending::Callback(callback) => callback(Err(Error::Closed)),
            }
        }
    }

    fn start(
        &self,
        body: Out::Call,
        queue: Queue,
        pending: BlockingPending<In::Reply>,
    ) -> Result<RequestId, Error> {
        let id = RequestId::new(self.next.fetch_add(1, Ordering::Relaxed));
        self.pending.lock().insert(id, pending);
        if self.tx.send(Frame::Call { id, body }, queue).is_err() {
            let waiting = self.pending.lock().remove(&id);
            if let Some(BlockingPending::Callback(callback)) = waiting {
                callback(Err(Error::Closed));
            }
            return Err(Error::Closed);
        }
        Ok(id)
    }
}
