// https://w3c.github.io/webdriver-bidi/#command-input-setFiles
// https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-setFileInputFiles

use rt::SyncMutex;
use std::collections::HashMap;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::task::{Context, Poll};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use browser::ExtensionInstallSource;
use cdp::{FileReadError, FileReader};
use serde_json::{Value, json};
use webdriver::{
    ExtensionSourceError, ExtensionSourceFuture, ExtensionSources, UploadFuture, Uploads,
};

use crate::bindings::tinybrowser::browser::host;
use crate::bindings::tinybrowser::browser::types::{
    ExtensionFiles, FileReadError as WireFileReadError,
};
use crate::exchange::Exchange;
use crate::input::MAX_UPLOAD_BYTES;

type FilesAnswer = Result<Vec<(String, Vec<u8>)>, WireFileReadError>;
type ExtensionAnswer = Result<ExtensionFiles, WireFileReadError>;

const ABORTED: &str = "the read was aborted for a snapshot";

#[derive(Clone)]
pub(crate) struct HostFiles {
    inner: Arc<Exchanges>,
}

struct Exchanges {
    files: SyncMutex<HashMap<u64, Arc<Exchange<FilesAnswer>>>>,
    extensions: SyncMutex<HashMap<u64, Arc<Exchange<ExtensionAnswer>>>>,
    next_id: AtomicU64,
}

impl HostFiles {
    pub(crate) fn new() -> Self {
        Self {
            inner: Arc::new(Exchanges {
                files: SyncMutex::new(HashMap::new()),
                extensions: SyncMutex::new(HashMap::new()),
                next_id: AtomicU64::new(1),
            }),
        }
    }

    pub(crate) fn complete_files(&self, id: u64, answer: FilesAnswer) -> bool {
        let Some(exchange) = self.inner.files.lock().remove(&id) else {
            return false;
        };
        exchange.complete(answer);
        true
    }

    pub(crate) fn complete_extension(&self, id: u64, answer: ExtensionAnswer) -> bool {
        let Some(exchange) = self.inner.extensions.lock().remove(&id) else {
            return false;
        };
        exchange.complete(answer);
        true
    }

    pub(crate) fn pending_file_read_count(&self) -> u32 {
        u32::try_from(self.inner.files.lock().len()).unwrap_or(u32::MAX)
    }

    pub(crate) fn pending_extension_read_count(&self) -> u32 {
        u32::try_from(self.inner.extensions.lock().len()).unwrap_or(u32::MAX)
    }

    pub(crate) fn abort_all(&self) {
        let files: Vec<Arc<Exchange<FilesAnswer>>> = self
            .inner
            .files
            .lock()
            .drain()
            .map(|(_, exchange)| exchange)
            .collect();
        for exchange in files {
            exchange.complete(Err(WireFileReadError::Failed(ABORTED.to_owned())));
        }
        let extensions: Vec<Arc<Exchange<ExtensionAnswer>>> = self
            .inner
            .extensions
            .lock()
            .drain()
            .map(|(_, exchange)| exchange)
            .collect();
        for exchange in extensions {
            exchange.complete(Err(WireFileReadError::Failed(ABORTED.to_owned())));
        }
    }

    async fn read(self, paths: Vec<String>) -> Result<Vec<(String, Vec<u8>)>, FileReadError> {
        let id = self.inner.next_id.fetch_add(1, Ordering::Relaxed);
        let exchange = Arc::new(Exchange::new());
        self.inner.files.lock().insert(id, Arc::clone(&exchange));
        if !host::read_files(id, &paths) {
            let _removed = self.inner.files.lock().remove(&id);
            return Err(FileReadError::Failed(
                "the host refused the file read".to_owned(),
            ));
        }
        let answer = SlotFuture {
            id,
            exchanges: &self.inner.files,
            exchange: &exchange,
            done: false,
        }
        .await;
        let files = answer.map_err(wire_error)?;
        for (path, bytes) in &files {
            if bytes.len() > MAX_UPLOAD_BYTES {
                return Err(FileReadError::Invalid(format!(
                    "file exceeds maximum upload size: {path}"
                )));
            }
        }
        Ok(files)
    }

    // https://w3c.github.io/webdriver-bidi/#command-webExtension-install
    async fn read_extension(self, path: String) -> Result<ExtensionFiles, FileReadError> {
        let id = self.inner.next_id.fetch_add(1, Ordering::Relaxed);
        let exchange = Arc::new(Exchange::new());
        self.inner
            .extensions
            .lock()
            .insert(id, Arc::clone(&exchange));
        if !host::read_extension_directory(id, &path) {
            let _removed = self.inner.extensions.lock().remove(&id);
            return Err(FileReadError::Failed(
                "the host refused the extension read".to_owned(),
            ));
        }
        let answer = SlotFuture {
            id,
            exchanges: &self.inner.extensions,
            exchange: &exchange,
            done: false,
        }
        .await;
        answer.map_err(wire_error)
    }
}

impl FileReader for HostFiles {
    fn read_files(
        &self,
        paths: Vec<String>,
    ) -> Pin<Box<dyn Future<Output = Result<Vec<Value>, FileReadError>> + Send + '_>> {
        let files = self.clone();
        Box::pin(async move {
            let entries = files.read(paths).await?;
            Ok(entries
                .into_iter()
                .map(|(path, bytes)| upload_json(&path, &bytes))
                .collect())
        })
    }

    // https://w3c.github.io/webdriver-bidi/#command-webExtension-install
    fn read_unpacked_extension(
        &self,
        path: String,
    ) -> Pin<
        Box<
            dyn Future<Output = Result<browser::ExtensionInstallSource, FileReadError>> + Send + '_,
        >,
    > {
        let files = self.clone();
        Box::pin(async move {
            let read = files.read_extension(path).await?;
            unpacked_extension(&read).map_err(|error| FileReadError::Invalid(error.to_string()))
        })
    }
}

impl Uploads for HostFiles {
    fn read(&self, paths: Vec<String>) -> UploadFuture {
        let files = self.clone();
        Box::pin(async move {
            let entries = files.read(paths).await.map_err(message)?;
            Ok(entries
                .into_iter()
                .map(|(path, bytes)| upload_json_with_path(&path, &bytes))
                .collect())
        })
    }
}

impl ExtensionSources for HostFiles {
    // https://w3c.github.io/webdriver-bidi/#command-webExtension-install
    fn read_directory(&self, path: String) -> ExtensionSourceFuture {
        let files = self.clone();
        Box::pin(async move {
            let read = files
                .read_extension(path)
                .await
                .map_err(|error| match error {
                    FileReadError::Failed(message) | FileReadError::Invalid(message) => {
                        ExtensionSourceError::Failed(message)
                    }
                })?;
            unpacked_extension(&read)
                .map_err(|error| ExtensionSourceError::Failed(error.to_string()))
        })
    }

    fn read_archive(&self, _path: String) -> ExtensionSourceFuture {
        Box::pin(async {
            Err(ExtensionSourceError::Unsupported(
                "webExtension.install extensionData type \"archivePath\" is not supported by the wasm surface; send type \"base64\" instead".to_owned(),
            ))
        })
    }

    fn read_web_store(&self, _id: String) -> ExtensionSourceFuture {
        Box::pin(async {
            Err(ExtensionSourceError::Unsupported(
                "webExtension.install extensionData type \"webStore\" is not supported by the wasm surface; send type \"base64\" instead".to_owned(),
            ))
        })
    }
}

// https://source.chromium.org/chromium/chromium/src/+/main:extensions/common/extension_l10n_util.cc — an unpacked extension id is the absolute root path, so the host answers with the root it read the files from
fn unpacked_extension(
    files: &ExtensionFiles,
) -> Result<ExtensionInstallSource, browser::UnpackedExtensionError> {
    ExtensionInstallSource::unpacked(
        PathBuf::from(&files.root_path_for_id),
        files.files.iter().cloned(),
    )
}

fn wire_error(error: WireFileReadError) -> FileReadError {
    match error {
        WireFileReadError::NotFound(path) => {
            FileReadError::Invalid(format!("file not found: {path}"))
        }
        WireFileReadError::Failed(message) => FileReadError::Failed(message),
    }
}

fn message(error: FileReadError) -> String {
    match error {
        FileReadError::Failed(message) | FileReadError::Invalid(message) => message,
    }
}

// https://w3c.github.io/webdriver/#element-send-keys
fn upload_json(path: &str, bytes: &[u8]) -> Value {
    json!({
        "name": file_name(path),
        "data": BASE64_STANDARD.encode(bytes),
        "type": "",
        "lastModified": 0,
    })
}

// https://w3c.github.io/webdriver-bidi/#command-input-setFiles
fn upload_json_with_path(path: &str, bytes: &[u8]) -> Value {
    let mut file = upload_json(path, bytes);
    file["path"] = Value::String(path.to_owned());
    file
}

fn file_name(path: &str) -> String {
    PathBuf::from(path)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(path)
        .to_owned()
}

struct SlotFuture<'a, T> {
    id: u64,
    exchanges: &'a SyncMutex<HashMap<u64, Arc<Exchange<T>>>>,
    exchange: &'a Exchange<T>,
    done: bool,
}

impl<T> Future for SlotFuture<'_, T> {
    type Output = T;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<T> {
        match self.exchange.poll(cx) {
            Poll::Ready(answer) => {
                self.done = true;
                Poll::Ready(answer)
            }
            Poll::Pending => Poll::Pending,
        }
    }
}

impl<T> Drop for SlotFuture<'_, T> {
    fn drop(&mut self) {
        if !self.done {
            let _removed = self.exchanges.lock().remove(&self.id);
        }
    }
}
