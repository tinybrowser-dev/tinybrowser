use std::collections::HashMap;
use std::sync::Arc;

use rt::SyncMutex;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

// https://www.rfc-editor.org/rfc/rfc9112#section-9.4 — the numbers are Chromium's: https://source.chromium.org/chromium/chromium/src/+/main:net/socket/client_socket_pool_manager.cc
const HTTP_SOCKETS_PER_HOST: usize = 6;
const HTTP_SOCKETS: usize = 256;
const HTTP_SOCKETS_PER_PROXY: usize = 128;
const WEB_SOCKETS_PER_HOST: usize = 255;
const WEB_SOCKETS: usize = 256;

const IDLE_HOSTS: usize = 1024;

pub struct SocketLimit {
    per_host: usize,
    total: Arc<Semaphore>,
    hosts: SyncMutex<HashMap<String, Arc<Semaphore>>>,
}

pub struct SocketSlot {
    _host: OwnedSemaphorePermit,
    _total: OwnedSemaphorePermit,
}

impl SocketLimit {
    // https://www.rfc-editor.org/rfc/rfc9112#section-9.4 — for a transport that opens its own HTTP/1.1 connections.
    #[must_use]
    pub fn http1() -> Self {
        Self::new(HTTP_SOCKETS_PER_HOST, HTTP_SOCKETS)
    }

    fn new(per_host: usize, total: usize) -> Self {
        Self {
            per_host,
            total: Arc::new(Semaphore::new(total)),
            hosts: SyncMutex::new(HashMap::new()),
        }
    }

    fn host(&self, key: &str) -> Arc<Semaphore> {
        let mut hosts = self.hosts.lock();
        if let Some(host) = hosts.get(key) {
            return Arc::clone(host);
        }
        if hosts.len() >= IDLE_HOSTS {
            hosts.retain(|_, host| Arc::strong_count(host) > 1);
        }
        let host = Arc::new(Semaphore::new(self.per_host));
        hosts.insert(key.to_owned(), Arc::clone(&host));
        host
    }

    // https://www.rfc-editor.org/rfc/rfc9112#section-9.4 — the host slot comes first, so a request that waits for its host never keeps another host from the total.
    pub async fn acquire(&self, key: &str) -> SocketSlot {
        let host = self.host(key).acquire_owned().await;
        let total = Arc::clone(&self.total).acquire_owned().await;
        SocketSlot {
            _host: host.expect("the host semaphore is never closed"),
            _total: total.expect("the total semaphore is never closed"),
        }
    }
}

pub(crate) struct SocketLimits {
    pub(crate) direct: SocketLimit,
    pub(crate) proxied: SocketLimit,
    pub(crate) websocket: SocketLimit,
}

impl SocketLimits {
    pub(crate) fn new() -> Self {
        Self {
            direct: SocketLimit::http1(),
            proxied: SocketLimit::new(HTTP_SOCKETS_PER_HOST, HTTP_SOCKETS_PER_PROXY),
            websocket: SocketLimit::new(WEB_SOCKETS_PER_HOST, WEB_SOCKETS),
        }
    }
}
