// https://w3c.github.io/webdriver-bidi/#command-input-setFiles
// https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-setFileInputFiles

use std::collections::HashMap;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll, Waker};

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
use crate::input::MAX_UPLOAD_BYTES;

type FilesAnswer = Result<Vec<(String, Vec<u8>)>, WireFileReadError>;
type ExtensionAnswer = Result<ExtensionFiles, WireFileReadError>;

struct Slot<T> {
    answer: Option<T>,
    waker: Option<Waker>,
}

struct Exchange<T> {
    slot: Mutex<Slot<T>>,
}

impl<T> Exchange<T> {
    fn new() -> Self {
        Self {
            slot: Mutex::new(Slot {
                answer: None,
                waker: None,
            }),
        }
    }
}

#[derive(Clone)]
pub(crate) struct HostFiles {
    inner: Arc<Exchanges>,
}

struct Exchanges {
    files: Mutex<HashMap<u64, Arc<Exchange<FilesAnswer>>>>,
    extensions: Mutex<HashMap<u64, Arc<Exchange<ExtensionAnswer>>>>,
    next_id: AtomicU64,
}

impl HostFiles {
    pub(crate) fn new() -> Self {
        Self {
            inner: Arc::new(Exchanges {
                files: Mutex::new(HashMap::new()),
                extensions: Mutex::new(HashMap::new()),
                next_id: AtomicU64::new(1),
            }),
        }
    }

    pub(crate) fn complete_files(&self, id: u64, answer: FilesAnswer) -> bool {
        let Some(exchange) = lock(&self.inner.files).remove(&id) else {
            return false;
        };
        settle(&exchange, answer)
    }

    pub(crate) fn complete_extension(&self, id: u64, answer: ExtensionAnswer) -> bool {
        let Some(exchange) = lock(&self.inner.extensions).remove(&id) else {
            return false;
        };
        settle(&exchange, answer)
    }

    async fn read(self, paths: Vec<String>) -> Result<Vec<(String, Vec<u8>)>, FileReadError> {
        let id = self.inner.next_id.fetch_add(1, Ordering::Relaxed);
        let exchange = Arc::new(Exchange::new());
        lock(&self.inner.files).insert(id, Arc::clone(&exchange));
        if !host::read_files(id, &paths) {
            let _removed = lock(&self.inner.files).remove(&id);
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
        lock(&self.inner.extensions).insert(id, Arc::clone(&exchange));
        if !host::read_extension_directory(id, &path) {
            let _removed = lock(&self.inner.extensions).remove(&id);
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
    exchanges: &'a Mutex<HashMap<u64, Arc<Exchange<T>>>>,
    exchange: &'a Exchange<T>,
    done: bool,
}

impl<T> Future for SlotFuture<'_, T> {
    type Output = T;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<T> {
        let mut slot = lock(&self.exchange.slot);
        if let Some(answer) = slot.answer.take() {
            drop(slot);
            self.done = true;
            Poll::Ready(answer)
        } else {
            slot.waker = Some(cx.waker().clone());
            Poll::Pending
        }
    }
}

impl<T> Drop for SlotFuture<'_, T> {
    fn drop(&mut self) {
        if !self.done {
            let _removed = lock(self.exchanges).remove(&self.id);
        }
    }
}

fn settle<T>(exchange: &Exchange<T>, answer: T) -> bool {
    let waker = {
        let mut slot = lock(&exchange.slot);
        slot.answer = Some(answer);
        slot.waker.take()
    };
    if let Some(waker) = waker {
        waker.wake();
    }
    true
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::task::Wake;

    use super::*;

    struct FlagWaker(AtomicBool);

    impl Wake for FlagWaker {
        fn wake(self: Arc<Self>) {
            self.0.store(true, Ordering::SeqCst);
        }

        fn wake_by_ref(self: &Arc<Self>) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    #[test]
    fn a_completion_wakes_the_registered_waker_and_settles_once() {
        let files = HostFiles::new();
        let exchange = Arc::new(Exchange::new());
        lock(&files.inner.files).insert(7, Arc::clone(&exchange));

        let flag = Arc::new(FlagWaker(AtomicBool::new(false)));
        let waker = Waker::from(Arc::clone(&flag));
        let mut context = Context::from_waker(&waker);
        let mut slot = SlotFuture {
            id: 7,
            exchanges: &files.inner.files,
            exchange: &exchange,
            done: false,
        };
        assert!(Pin::new(&mut slot).poll(&mut context).is_pending());
        assert!(!flag.0.load(Ordering::SeqCst));

        let answer = vec![("note.txt".to_owned(), vec![104, 105])];
        assert!(files.complete_files(7, Ok(answer.clone())));
        assert!(flag.0.load(Ordering::SeqCst));
        assert!(matches!(
            Pin::new(&mut slot).poll(&mut context),
            Poll::Ready(Ok(entries)) if entries == answer
        ));

        assert!(!files.complete_files(7, Ok(answer)));
        assert!(
            !files.complete_extension(7, Err(WireFileReadError::NotFound("/missing".to_owned())),)
        );
    }

    #[test]
    fn a_dropped_slot_stops_accepting_completions() {
        let files = HostFiles::new();
        let exchange = Arc::new(Exchange::new());
        lock(&files.inner.extensions).insert(9, Arc::clone(&exchange));
        let mut slot = SlotFuture {
            id: 9,
            exchanges: &files.inner.extensions,
            exchange: &exchange,
            done: false,
        };
        assert!(
            Pin::new(&mut slot)
                .poll(&mut Context::from_waker(Waker::noop()))
                .is_pending()
        );
        drop(slot);
        assert!(!files.complete_extension(9, Err(WireFileReadError::Failed("io".to_owned())),));
    }

    #[test]
    fn host_errors_map_to_file_read_errors() {
        assert!(matches!(
            wire_error(WireFileReadError::NotFound("/x".to_owned())),
            FileReadError::Invalid(ref message) if message == "file not found: /x"
        ));
        assert!(matches!(
            wire_error(WireFileReadError::Failed("io".to_owned())),
            FileReadError::Failed(ref message) if message == "io"
        ));
    }

    #[test]
    fn upload_entries_carry_the_file_name_and_optional_path() {
        assert_eq!(
            upload_json("/tmp/note.txt", b"hi"),
            json!({
                "name": "note.txt",
                "data": "aGk=",
                "type": "",
                "lastModified": 0,
            })
        );
        assert_eq!(
            upload_json_with_path("/tmp/note.txt", b"hi"),
            json!({
                "name": "note.txt",
                "path": "/tmp/note.txt",
                "data": "aGk=",
                "type": "",
                "lastModified": 0,
            })
        );
    }
}
