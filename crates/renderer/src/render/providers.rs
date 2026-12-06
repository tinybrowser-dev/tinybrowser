use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

pub(crate) struct BlitzFetch {
    pub id: u64,
    pub request: blitz_traits::net::Request,
}

pub(crate) type BlitzHandler = Box<dyn blitz_traits::net::NetHandler>;

pub(crate) struct TinyNetProvider {
    tx: tokio::sync::mpsc::UnboundedSender<(BlitzFetch, BlitzHandler)>,
    settle_tx: std::sync::mpsc::Sender<blitz_dom::ImageSettlement>,
}

impl TinyNetProvider {
    pub(crate) fn new(
        tx: tokio::sync::mpsc::UnboundedSender<(BlitzFetch, BlitzHandler)>,
        settle_tx: std::sync::mpsc::Sender<blitz_dom::ImageSettlement>,
    ) -> Self {
        Self { tx, settle_tx }
    }
}

impl blitz_dom::ImageSettleObserver for TinyNetProvider {
    fn settled(&self, settlement: blitz_dom::ImageSettlement) {
        let _ = self.settle_tx.send(settlement);
    }
}

impl blitz_traits::net::NetProvider for TinyNetProvider {
    fn fetch(
        &self,
        _doc_id: usize,
        request: blitz_traits::net::Request,
        handler: Box<dyn blitz_traits::net::NetHandler>,
    ) {
        static NEXT_ID: AtomicU64 = AtomicU64::new(1);
        let id = NEXT_ID.fetch_add(1, Ordering::SeqCst);
        let _ = self.tx.send((BlitzFetch { id, request }, handler));
    }
}

pub(crate) struct TinyShell {
    redraw: AtomicBool,
}

impl TinyShell {
    pub(crate) fn new() -> Self {
        Self {
            redraw: AtomicBool::new(false),
        }
    }

    pub(crate) fn take_redraw(&self) -> bool {
        self.redraw.swap(false, Ordering::SeqCst)
    }
}

impl blitz_traits::shell::ShellProvider for TinyShell {
    fn request_redraw(&self) {
        self.redraw.store(true, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::TinyNetProvider;
    use blitz_traits::net::{NetHandler, NetProvider};

    struct VecHandler {
        tx: std::sync::mpsc::Sender<(String, Vec<u8>)>,
    }

    impl NetHandler for VecHandler {
        fn bytes(self: Box<Self>, resolved_url: String, bytes: blitz_traits::net::Bytes) {
            let _ = self.tx.send((resolved_url, bytes.to_vec()));
        }
    }

    #[test]
    fn fetch_enqueues_and_delivery_reaches_the_handler() {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let (settle_tx, _settle_rx) = std::sync::mpsc::channel();
        let provider = TinyNetProvider::new(tx, settle_tx);
        let (reply_tx, reply_rx) = std::sync::mpsc::channel();
        assert!(rx.is_empty());
        provider.fetch(
            1,
            blitz_traits::net::Request::get("http://127.0.0.1/a.css".parse().expect("url")),
            Box::new(VecHandler { tx: reply_tx }),
        );
        assert!(!rx.is_empty());
        let (fetch, handler) = rx.try_recv().expect("enqueued");
        assert!(rx.is_empty());
        assert_eq!(fetch.request.url.as_str(), "http://127.0.0.1/a.css");
        handler.bytes(
            fetch.request.url.as_str().to_owned(),
            blitz_traits::net::Bytes::from_static(b"div{color:red}"),
        );
        let (resolved, bytes) = reply_rx.try_recv().expect("delivered");
        assert_eq!(resolved, "http://127.0.0.1/a.css");
        assert_eq!(bytes, b"div{color:red}");
    }
}
