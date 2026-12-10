use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use renderer::FrameId;
use url::Url;

use crate::emulation::DownloadBehavior;

// https://w3c.github.io/webdriver-bidi/#type-browsingContext-Download
static NEXT_DOWNLOAD: AtomicU64 = AtomicU64::new(1);

// https://w3c.github.io/webdriver-bidi/#type-browsingContext-Download
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DownloadId(u64);

impl DownloadId {
    pub(crate) fn next() -> Self {
        Self(NEXT_DOWNLOAD.fetch_add(1, Ordering::Relaxed))
    }

    #[must_use]
    pub fn new(raw: u64) -> Self {
        Self(raw)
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
#[must_use]
pub(crate) fn destination(behavior: Option<DownloadBehavior>) -> Option<PathBuf> {
    match behavior {
        Some(DownloadBehavior::Denied) => None,
        Some(DownloadBehavior::Allowed { destination_folder }) => Some(destination_folder),
        None => Some(default_folder()),
    }
}

fn default_folder() -> PathBuf {
    std::env::temp_dir().join("tinybrowser-downloads")
}

// https://httpwg.org/specs/rfc6266.html#disposition.type
#[must_use]
pub(crate) fn is_attachment(headers: &[(String, String)]) -> bool {
    net::ContentDisposition::from_headers(headers).is_some_and(|disposition| disposition.attachment)
}

fn percent_decode(input: &str) -> Option<String> {
    percent_encoding::percent_decode_str(input)
        .decode_utf8()
        .ok()
        .map(std::borrow::Cow::into_owned)
}

// https://html.spec.whatwg.org/multipage/links.html#as-a-download — the download attribute or Content-Disposition filename wins, then the URL's last path segment.
#[must_use]
pub(crate) fn suggested_filename(preferred: Option<&str>, url: &Url) -> String {
    let from_attribute = preferred.map(str::trim).filter(|name| !name.is_empty());
    let from_url = || {
        if matches!(url.scheme(), "data" | "blob" | "about") {
            return None;
        }
        url.path_segments()
            .and_then(|mut segments| segments.next_back())
            .filter(|segment| !segment.is_empty())
            .and_then(percent_decode)
    };
    let name = from_attribute
        .map(str::to_owned)
        .or_else(from_url)
        .unwrap_or_default();
    sanitize(&name)
}

// https://html.spec.whatwg.org/multipage/links.html#as-a-download — UA-defined: never let a suggested name leave the destination folder.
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

// https://html.spec.whatwg.org/multipage/links.html#as-a-download — UA-defined: a taken name gets a " (n)" suffix, as in Chromium, up to this many tries.
const MAX_NAME_ATTEMPTS: u32 = 1000;

fn numbered_name(name: &str, index: u32) -> String {
    if index == 0 {
        return name.to_owned();
    }
    match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => format!("{stem} ({index}).{extension}"),
        Some(_) | None => format!("{name} ({index})"),
    }
}

pub(crate) struct DownloadFile {
    path: PathBuf,
    file: Option<std::fs::File>,
}

impl DownloadFile {
    pub(crate) fn create(folder: &Path, name: &str) -> std::io::Result<Self> {
        std::fs::create_dir_all(folder)?;
        let folder = std::path::absolute(folder)?;
        for index in 0..MAX_NAME_ATTEMPTS {
            let path = folder.join(numbered_name(name, index));
            match std::fs::File::create_new(&path) {
                Ok(file) => {
                    return Ok(Self {
                        path,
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

    pub(crate) fn finish(mut self) -> std::io::Result<String> {
        if let Some(mut file) = self.file.take() {
            file.flush()?;
        }
        Ok(self.path.to_string_lossy().into_owned())
    }
}

impl Drop for DownloadFile {
    fn drop(&mut self) {
        if self.file.take().is_some() {
            let _ = std::fs::remove_file(&self.path);
        }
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

    // https://html.spec.whatwg.org/multipage/links.html#as-a-download
    #[test]
    fn suggested_filename_prefers_the_given_name_then_the_url() {
        let url = Url::parse("https://example.test/dir/report%20one.pdf").expect("url");
        assert_eq!(suggested_filename(Some("attr.txt"), &url), "attr.txt");
        assert_eq!(suggested_filename(Some(" "), &url), "report one.pdf");
        assert_eq!(suggested_filename(None, &url), "report one.pdf");
        let data = Url::parse("data:text/plain,hi").expect("url");
        assert_eq!(suggested_filename(None, &data), "download");
    }

    // https://html.spec.whatwg.org/multipage/links.html#as-a-download
    #[test]
    fn suggested_filename_cannot_escape_the_folder() {
        let url = Url::parse("https://example.test/").expect("url");
        assert_eq!(
            suggested_filename(Some("../../etc/passwd"), &url),
            "_.._etc_passwd"
        );
        assert_eq!(suggested_filename(Some(".."), &url), "download");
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
            let partial = DownloadFile::create(&folder, "b.txt").expect("create");
            partial.path.clone()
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
}
