// https://w3c.github.io/webdriver/
// https://w3c.github.io/webdriver-bidi/

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use browser::BrowserHandle;
use serde_json::Value;
use tokio::sync::Mutex;

use crate::bidi::Connection;
use crate::classic;
use crate::session::Sessions;

pub type UploadFuture = Pin<Box<dyn Future<Output = Result<Vec<Value>, String>> + Send + 'static>>;

pub trait Uploads: Send + Sync {
    fn read(&self, paths: Vec<String>) -> UploadFuture;
}

pub type ExtensionSourceFuture = Pin<
    Box<
        dyn Future<Output = Result<browser::ExtensionInstallSource, ExtensionSourceError>>
            + Send
            + 'static,
    >,
>;

#[derive(Debug)]
pub enum ExtensionSourceError {
    Unsupported(String),
    Failed(String),
}

// https://w3c.github.io/webdriver-bidi/#command-webExtension-install — "path" and "archivePath" name files on the remote end; a host without a filesystem rejects them
pub trait ExtensionSources: Send + Sync {
    fn read_directory(&self, path: String) -> ExtensionSourceFuture;
    fn read_archive(&self, path: String) -> ExtensionSourceFuture;
    fn read_web_store(&self, id: String) -> ExtensionSourceFuture;
}

pub trait Endpoint: Send + Sync {
    #[must_use]
    fn web_socket_url(&self, session_id: &str) -> Option<String>;
}

#[derive(Clone, Default)]
pub struct Flow {
    shutdown: Arc<AtomicBool>,
}

impl Flow {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub(crate) fn request_shutdown(&self) {
        self.shutdown.store(true, Ordering::SeqCst);
    }

    #[must_use]
    pub fn shutdown_requested(&self) -> bool {
        self.shutdown.load(Ordering::SeqCst)
    }
}

pub struct Core {
    sessions: Arc<Mutex<Sessions>>,
    flow: Flow,
}

impl Core {
    #[must_use]
    pub fn new(
        browser: BrowserHandle,
        endpoint: Arc<dyn Endpoint>,
        uploads: Arc<dyn Uploads>,
        extensions: Arc<dyn ExtensionSources>,
    ) -> Self {
        Self {
            sessions: Arc::new(Mutex::new(Sessions::new(
                browser, endpoint, uploads, extensions,
            ))),
            flow: Flow::new(),
        }
    }

    pub async fn classic(&self, method: &str, path: &str, body: &str) -> (u16, Value) {
        classic::dispatch(method, path, body, &self.sessions).await
    }

    #[must_use]
    pub fn shutdown_requested(&self) -> bool {
        self.flow.shutdown_requested()
    }

    pub async fn has_session(&self, session_id: &str) -> bool {
        self.sessions.lock().await.open.contains_key(session_id)
    }

    pub async fn connection(&self, initial_session: Option<String>) -> Connection {
        Connection::new(
            Arc::clone(&self.sessions),
            self.flow.clone(),
            initial_session,
        )
        .await
    }
}
