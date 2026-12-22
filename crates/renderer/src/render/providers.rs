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
