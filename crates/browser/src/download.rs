use std::collections::HashMap;
use std::future::Future;
#[cfg(not(target_family = "wasm"))]
use std::io::Write;
#[cfg(not(target_family = "wasm"))]
use std::path::Path;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, RwLock};

use renderer::FrameId;
use url::Url;

use crate::actor::TabId;
use crate::context::UserContextId;
use crate::emulation::{Scoped, Target};

// https://w3c.github.io/webdriver-bidi/#download-behavior-struct
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DownloadBehavior {
    Allowed { destination_folder: PathBuf },
    Denied,
}

// https://source.chromium.org/chromium/chromium/src/+/main:content/browser/download/download_manager_impl.cc — downloads belong to the browser profile so policy and in-flight jobs outlive individual tabs and cancel cleanly on shutdown.
#[derive(Default)]
pub(crate) struct DownloadManager {
    policy: RwLock<Scoped<DownloadBehavior>>,
    active: Mutex<HashMap<DownloadId, rt::JoinHandle<()>>>,
}

impl DownloadManager {
    pub(crate) fn set_behavior(&self, target: Target, behavior: Option<DownloadBehavior>) {
        self.policy
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .store(target, behavior);
    }

    #[must_use]
    pub(crate) fn behavior(
        &self,
        tab: Option<TabId>,
        user_context: &UserContextId,
    ) -> Option<DownloadBehavior> {
        self.policy
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .resolve(tab, user_context)
            .cloned()
    }

    pub(crate) fn forget_tab(&self, tab: TabId) {
        self.policy
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .forget_tab(tab);
    }

    pub(crate) fn forget_user_context(&self, user_context: &UserContextId) {
        self.policy
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .forget_user_context(user_context);
    }

    pub(crate) fn spawn<F>(self: &Arc<Self>, id: DownloadId, future: F)
    where
        F: Future<Output = ()> + Send + 'static,
    {
        let manager = Arc::clone(self);
        let handle = rt::spawn(async move {
            future.await;
            manager.complete(id);
        });
        let mut active = self.active.lock().unwrap_or_else(PoisonError::into_inner);
        active.retain(|_, existing| !existing.is_finished());
        if let Some(previous) = active.insert(id, handle) {
            previous.abort();
        }
    }

    fn complete(&self, id: DownloadId) {
        self.active
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&id);
    }

    pub(crate) fn cancel_all(&self) {
        let mut active = self.active.lock().unwrap_or_else(PoisonError::into_inner);
        for (_, handle) in active.drain() {
            handle.abort();
        }
    }
}

impl Drop for DownloadManager {
    fn drop(&mut self) {
        self.cancel_all();
    }
}

// https://w3c.github.io/webdriver-bidi/#type-browsingContext-Download
static NEXT_DOWNLOAD: AtomicU64 = AtomicU64::new(1);

// https://w3c.github.io/webdriver-bidi/#type-browsingContext-Download
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DownloadId(u64);

impl DownloadId {
    #[must_use]
    pub fn next() -> Self {
        Self(NEXT_DOWNLOAD.fetch_add(1, Ordering::Relaxed))
    }

    #[must_use]
    pub fn get(self) -> u64 {
        self.0
    }
}

// https://w3c.github.io/webdriver-bidi/#event-browsingContext-downloadWillBegin
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DownloadStarted {
    pub frame: FrameId,
    pub download: DownloadId,
    pub url: String,
    pub suggested_filename: String,
    pub navigation: bool,
}

// https://w3c.github.io/webdriver-bidi/#event-browsingContext-downloadEnd
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DownloadFinished {
    pub frame: FrameId,
    pub download: DownloadId,
    pub url: String,
    pub outcome: DownloadOutcome,
}

// https://w3c.github.io/webdriver-bidi/#event-browsingContext-downloadEnd
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DownloadOutcome {
    Complete { filepath: Option<String> },
    Canceled,
}

// https://w3c.github.io/webdriver-bidi/#get-download-behavior — unset is implementation-defined: save into the default download folder.
#[cfg(target_family = "wasm")]
#[must_use]
pub(crate) fn destination(_behavior: Option<DownloadBehavior>) -> Option<PathBuf> {
    None
}

// https://w3c.github.io/webdriver-bidi/#get-download-behavior — unset is implementation-defined: save into the default download folder.
#[cfg(not(target_family = "wasm"))]
#[must_use]
pub(crate) fn destination(behavior: Option<DownloadBehavior>) -> Option<PathBuf> {
    match behavior {
        Some(DownloadBehavior::Denied) => None,
        Some(DownloadBehavior::Allowed { destination_folder }) => Some(destination_folder),
        None => default_folder(),
    }
}

// https://w3c.github.io/webdriver-bidi/#get-download-behavior — UA-defined: the default folder is private to this user, so no other account can read a saved file.
#[cfg(not(target_family = "wasm"))]
fn default_folder() -> Option<PathBuf> {
    let folder = std::env::temp_dir().join("tinybrowser-downloads");
    match private_dir(&folder) {
        Ok(()) => Some(folder),
        Err(error) => {
            logging::warn!(target: "browser::tab", "default download folder failed: {error}");
            None
        }
    }
}

#[cfg(all(unix, not(target_family = "wasm")))]
fn private_dir(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))
}

#[cfg(all(not(unix), not(target_family = "wasm")))]
fn private_dir(path: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(path)
}

// https://httpwg.org/specs/rfc6266.html#disposition.type
#[must_use]
pub(crate) fn is_attachment(headers: &[(String, String)]) -> bool {
    net::ContentDisposition::from_headers(headers).is_some_and(|disposition| disposition.attachment)
}

// https://httpwg.org/specs/rfc6266.html#disposition.parameter.filename — only an attachment's filename names the saved file.
#[must_use]
pub(crate) fn attachment_filename(headers: &[(String, String)]) -> Option<String> {
    net::ContentDisposition::from_headers(headers)
        .filter(|disposition| disposition.attachment)
        .and_then(|disposition| disposition.filename)
}

fn percent_decode(input: &str) -> Option<String> {
    percent_encoding::percent_decode_str(input)
        .decode_utf8()
        .ok()
        .map(std::borrow::Cow::into_owned)
}

// https://html.spec.whatwg.org/multipage/links.html#handle-as-a-download — the response's Content-Disposition filename wins over the download attribute, then the URL's last path segment.
#[must_use]
pub(crate) fn suggested_filename(
    disposition: Option<&str>,
    attribute: Option<&str>,
    url: &Url,
) -> String {
    let from_disposition = disposition.map(str::trim).filter(|name| !name.is_empty());
    let from_attribute = attribute.map(str::trim).filter(|name| !name.is_empty());
    let from_url = || {
        if matches!(url.scheme(), "data" | "blob" | "about") {
            return None;
        }
        url.path_segments()
            .and_then(|mut segments| segments.next_back())
            .filter(|segment| !segment.is_empty())
            .and_then(percent_decode)
    };
    let name = from_disposition
        .or(from_attribute)
        .map(str::to_owned)
        .or_else(from_url)
        .unwrap_or_default();
    sanitize(&name)
}

// https://html.spec.whatwg.org/multipage/links.html#handle-as-a-download — UA-defined: never let a suggested name leave the destination folder.
fn sanitize(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|ch| {
            if ch.is_control() || matches!(ch, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
            {
                '_'
            } else {
                ch
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches(|ch: char| ch == '.' || ch.is_whitespace());
    if trimmed.is_empty() {
        "download".to_owned()
    } else {
        trimmed.to_owned()
    }
}

// https://html.spec.whatwg.org/multipage/links.html#handle-as-a-download — UA-defined: a taken name gets a " (n)" suffix, as in Chromium, up to this many tries.
#[cfg(not(target_family = "wasm"))]
const MAX_NAME_ATTEMPTS: u32 = 1000;

#[cfg(not(target_family = "wasm"))]
fn numbered_name(name: &str, index: u32) -> String {
    if index == 0 {
        return name.to_owned();
    }
    match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => format!("{stem} ({index}).{extension}"),
        Some(_) | None => format!("{name} ({index})"),
    }
}

#[cfg(not(target_family = "wasm"))]
pub(crate) struct DownloadFile {
    folder: PathBuf,
    name: String,
    partial: PathBuf,
    file: Option<std::fs::File>,
}

#[cfg(not(target_family = "wasm"))]
impl DownloadFile {
    pub(crate) fn create(folder: &Path, name: &str) -> std::io::Result<Self> {
        std::fs::create_dir_all(folder)?;
        let folder = std::path::absolute(folder)?;
        for index in 0..MAX_NAME_ATTEMPTS {
            let partial = folder.join(format!("{}.part", numbered_name(name, index)));
            match std::fs::File::create_new(&partial) {
                Ok(file) => {
                    return Ok(Self {
                        folder,
                        name: name.to_owned(),
                        partial,
                        file: Some(file),
                    });
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        }
        Err(std::io::Error::from(std::io::ErrorKind::AlreadyExists))
    }

    pub(crate) fn write(&mut self, chunk: &[u8]) -> std::io::Result<()> {
        match self.file.as_mut() {
            Some(file) => file.write_all(chunk),
            None => Err(std::io::Error::other("download already finished")),
        }
    }

    // https://w3c.github.io/webdriver-bidi/#event-browsingContext-downloadEnd — link the finished body into place, so the saved path never holds a zero-byte placeholder.
    pub(crate) fn finish(mut self) -> std::io::Result<String> {
        if let Some(file) = self.file.as_mut() {
            file.flush()?;
        }
        if self.file.take().is_none() {
            return Err(std::io::Error::other("download already finished"));
        }
        for index in 0..MAX_NAME_ATTEMPTS {
            let path = self.folder.join(numbered_name(&self.name, index));
            match std::fs::hard_link(&self.partial, &path) {
                Ok(()) => {
                    let _ = std::fs::remove_file(&self.partial);
                    return Ok(path.to_string_lossy().into_owned());
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        }
        Err(std::io::Error::from(std::io::ErrorKind::AlreadyExists))
    }
}

#[cfg(not(target_family = "wasm"))]
impl Drop for DownloadFile {
    fn drop(&mut self) {
        self.file.take();
        let _ = std::fs::remove_file(&self.partial);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(value: &str) -> Vec<(String, String)> {
        vec![("Content-Disposition".to_owned(), value.to_owned())]
    }

    // https://httpwg.org/specs/rfc6266.html#disposition.type
    #[test]
    fn only_attachment_dispositions_download() {
        assert!(is_attachment(&header("attachment; filename=a.txt")));
        assert!(!is_attachment(&header("inline; filename=a.txt")));
        assert!(!is_attachment(&[]));
    }

    // https://html.spec.whatwg.org/multipage/links.html#handle-as-a-download
    #[test]
    fn suggested_filename_prefers_the_response_then_the_attribute_then_the_url() {
        let url = Url::parse("https://example.test/dir/report%20one.pdf").expect("url");
        assert_eq!(
            suggested_filename(Some("header.txt"), Some("attr.txt"), &url),
            "header.txt"
        );
        assert_eq!(suggested_filename(None, Some("attr.txt"), &url), "attr.txt");
        assert_eq!(suggested_filename(None, Some(" "), &url), "report one.pdf");
        assert_eq!(suggested_filename(None, None, &url), "report one.pdf");
        let data = Url::parse("data:text/plain,hi").expect("url");
        assert_eq!(suggested_filename(None, None, &data), "download");
    }

    // https://html.spec.whatwg.org/multipage/links.html#handle-as-a-download
    #[test]
    fn suggested_filename_cannot_escape_the_folder() {
        let url = Url::parse("https://example.test/").expect("url");
        assert_eq!(
            suggested_filename(None, Some("../../etc/passwd"), &url),
            "_.._etc_passwd"
        );
        assert_eq!(suggested_filename(None, Some(".."), &url), "download");
    }

    // https://w3c.github.io/webdriver-bidi/#command-browser-setDownloadBehavior
    #[test]
    fn files_get_unique_names_and_partial_files_are_removed() {
        let folder = std::env::temp_dir().join(format!(
            "tinybrowser-download-test-{}",
            DownloadId::next().get()
        ));
        let mut first = DownloadFile::create(&folder, "a.txt").expect("create");
        first.write(b"one").expect("write");
        let first = first.finish().expect("finish");
        assert!(first.ends_with("a.txt"));
        let second = DownloadFile::create(&folder, "a.txt")
            .expect("create")
            .finish()
            .expect("finish");
        assert!(second.ends_with("a (1).txt"));
        let partial_path = {
            let mut partial = DownloadFile::create(&folder, "b.txt").expect("create");
            partial.write(b"half").expect("write");
            let path = partial.partial.clone();
            assert!(path.exists());
            assert!(!folder.join("b.txt").exists());
            path
        };
        assert!(!partial_path.exists());
        assert_eq!(std::fs::read(&first).expect("read"), b"one");
        let _ = std::fs::remove_dir_all(&folder);
    }

    // https://w3c.github.io/webdriver-bidi/#get-download-behavior
    #[test]
    fn denied_behavior_has_no_destination() {
        assert_eq!(destination(Some(DownloadBehavior::Denied)), None);
        assert_eq!(
            destination(Some(DownloadBehavior::Allowed {
                destination_folder: PathBuf::from("/tmp/x"),
            })),
            Some(PathBuf::from("/tmp/x"))
        );
        assert!(destination(None).is_some());
    }

    #[test]
    fn download_manager_resolves_and_forgets_scoped_behavior() {
        let manager = DownloadManager::default();
        let ctx = UserContextId::parse("ctx-1".to_owned()).expect("ctx");
        let tab = TabId::new(42);
        assert_eq!(manager.behavior(Some(tab), &ctx), None);

        manager.set_behavior(Target::Global, Some(DownloadBehavior::Denied));
        assert_eq!(
            manager.behavior(Some(tab), &ctx),
            Some(DownloadBehavior::Denied)
        );

        let folder = PathBuf::from("/tmp/dl");
        manager.set_behavior(
            Target::UserContext(ctx.clone()),
            Some(DownloadBehavior::Allowed {
                destination_folder: folder.clone(),
            }),
        );
        assert_eq!(
            manager.behavior(Some(tab), &ctx),
            Some(DownloadBehavior::Allowed {
                destination_folder: folder,
            })
        );

        manager.set_behavior(Target::Tab(tab), Some(DownloadBehavior::Denied));
        assert_eq!(
            manager.behavior(Some(tab), &ctx),
            Some(DownloadBehavior::Denied)
        );

        manager.forget_tab(tab);
        assert!(matches!(
            manager.behavior(Some(tab), &ctx),
            Some(DownloadBehavior::Allowed { .. })
        ));

        manager.forget_user_context(&ctx);
        assert_eq!(
            manager.behavior(Some(tab), &ctx),
            Some(DownloadBehavior::Denied)
        );
    }
}
