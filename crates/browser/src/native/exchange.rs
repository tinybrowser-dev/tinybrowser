use rt::{SyncCondvar, SyncMutex};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, mpsc as std_mpsc};

use crate::exchange::{Direction, Error, Frame, Queue, RequestId};

const RETAINED_CAPACITY: usize = 32;

struct BoundedQueue<T> {
    values: VecDeque<T>,
    limit: usize,
}

impl<T> BoundedQueue<T> {
    const fn new(limit: usize) -> Self {
        Self {
            values: VecDeque::new(),
            limit,
        }
    }

    fn is_full(&self) -> bool {
        self.values.len() >= self.limit
    }

    fn pop(&mut self) -> Option<T> {
        let value = self.values.pop_front()?;
        if self.values.is_empty() {
            self.values.shrink_to(RETAINED_CAPACITY);
        }
        Some(value)
    }
}

struct Queues<T> {
    control: BoundedQueue<T>,
    data: BoundedQueue<T>,
    senders: usize,
    closed: bool,
}

impl<T> Queues<T> {
    fn queue(&mut self, queue: Queue) -> &mut BoundedQueue<T> {
        match queue {
            Queue::Control => &mut self.control,
            Queue::Data => &mut self.data,
        }
    }
}

struct Shared<T> {
    queues: SyncMutex<Queues<T>>,
    readable: SyncCondvar,
    writable: SyncCondvar,
}

impl<T> Shared<T> {
    fn close(&self) {
        self.queues.lock().closed = true;
        self.readable.notify_all();
        self.writable.notify_all();
    }
}

pub(crate) struct BlockingSender<T> {
    shared: Arc<Shared<T>>,
}

impl<T> Clone for BlockingSender<T> {
    fn clone(&self) -> Self {
        self.shared.queues.lock().senders += 1;
        Self {
            shared: Arc::clone(&self.shared),
        }
    }
}

impl<T> Drop for BlockingSender<T> {
    fn drop(&mut self) {
        let mut queues = self.shared.queues.lock();
        queues.senders -= 1;
        let last = queues.senders == 0;
        drop(queues);
        if last {
            self.shared.readable.notify_all();
        }
    }
}

impl<T> BlockingSender<T> {
    fn disconnect(&self) {
        self.shared.close();
    }

    fn send(&self, value: T, queue: Queue) -> Result<(), Error> {
        let mut queues = self.shared.queues.lock();
        while !queues.closed && queues.queue(queue).is_full() {
            queues = self.shared.writable.wait(queues);
        }
        if queues.closed {
            return Err(Error::Closed);
        }
        queues.queue(queue).values.push_back(value);
        drop(queues);
        self.shared.readable.notify_one();
        Ok(())
    }

    pub(crate) fn try_send(&self, value: T, queue: Queue) -> Result<(), Error> {
        let mut queues = self.shared.queues.lock();
        if queues.closed {
            return Err(Error::Closed);
        }
        if queues.queue(queue).is_full() {
            drop(queues);
            self.disconnect();
            return Err(Error::Closed);
        }
        queues.queue(queue).values.push_back(value);
        drop(queues);
        self.shared.readable.notify_one();
        Ok(())
    }
}

pub(crate) struct BlockingReceiver<T> {
    shared: Arc<Shared<T>>,
}

impl<T> Drop for BlockingReceiver<T> {
    fn drop(&mut self) {
        self.shared.close();
    }
}

impl<T> BlockingReceiver<T> {
    pub(crate) fn recv(&self) -> Option<T> {
        let mut queues = self.shared.queues.lock();
        loop {
            if queues.closed {
                return None;
            }
            if let Some(value) = queues.control.pop().or_else(|| queues.data.pop()) {
                drop(queues);
                self.shared.writable.notify_all();
                return Some(value);
            }
            if queues.senders == 0 {
                return None;
            }
            queues = self.shared.readable.wait(queues);
        }
    }
}

pub(crate) fn blocking_pair<T>(
    control: usize,
    data: usize,
) -> (BlockingSender<T>, BlockingReceiver<T>) {
    let shared = Arc::new(Shared {
        queues: SyncMutex::new(Queues {
            control: BoundedQueue::new(control),
            data: BoundedQueue::new(data),
            senders: 1,
            closed: false,
        }),
        readable: SyncCondvar::new(),
        writable: SyncCondvar::new(),
    });
    (
        BlockingSender {
            shared: Arc::clone(&shared),
        },
        BlockingReceiver { shared },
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
