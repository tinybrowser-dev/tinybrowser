use std::io;
use std::path::{Path, PathBuf};

use tokio::io::AsyncWriteExt;

// https://html.spec.whatwg.org/multipage/links.html#handle-as-a-download — UA-defined: a taken name gets a " (n)" suffix, as in Chromium, up to this many tries.
const MAX_NAME_ATTEMPTS: u32 = 1000;

pub(in crate::download) const CAN_SAVE_FILES: bool = true;

// https://w3c.github.io/webdriver-bidi/#get-download-behavior — UA-defined: the default folder is private to this user, so no other account can read a saved file.
pub(in crate::download) fn default_folder() -> Option<PathBuf> {
    let folder = std::env::temp_dir().join("tinybrowser-downloads");
    match private_dir(&folder) {
        Ok(()) => Some(folder),
        Err(error) => {
            logging::warn!(target: "browser::download", "default download folder failed: {error}");
            None
        }
    }
}

#[cfg(unix)]
fn private_dir(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))
}

#[cfg(not(unix))]
fn private_dir(path: &Path) -> io::Result<()> {
    std::fs::create_dir_all(path)
}

fn numbered_name(name: &str, index: u32) -> String {
    if index == 0 {
        return name.to_owned();
    }
    match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => format!("{stem} ({index}).{extension}"),
        Some(_) | None => format!("{name} ({index})"),
    }
}

pub(in crate::download) struct DownloadFile {
    file: tokio::fs::File,
    partial: PartialPath,
    folder: PathBuf,
    name: String,
}

struct PartialPath(PathBuf);

impl Drop for PartialPath {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

impl DownloadFile {
    pub(in crate::download) async fn create(folder: &Path, name: &str) -> io::Result<Self> {
        tokio::fs::create_dir_all(folder).await?;
        let folder = std::path::absolute(folder)?;
        for index in 0..MAX_NAME_ATTEMPTS {
            let partial = folder.join(format!("{}.part", numbered_name(name, index)));
            match tokio::fs::File::create_new(&partial).await {
                Ok(file) => {
                    return Ok(Self {
                        file,
                        partial: PartialPath(partial),
                        folder,
                        name: name.to_owned(),
                    });
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        }
        Err(io::Error::from(io::ErrorKind::AlreadyExists))
    }

    pub(in crate::download) async fn write(&mut self, chunk: &[u8]) -> io::Result<()> {
        self.file.write_all(chunk).await
    }

    // https://w3c.github.io/webdriver-bidi/#event-browsingContext-downloadEnd — link the finished body into place, so the saved path never holds a zero-byte placeholder.
    pub(in crate::download) async fn finish(mut self) -> io::Result<PathBuf> {
        self.file.flush().await?;
        for index in 0..MAX_NAME_ATTEMPTS {
            let path = self.folder.join(numbered_name(&self.name, index));
            match tokio::fs::hard_link(&self.partial.0, &path).await {
                Ok(()) => return Ok(path),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        }
        Err(io::Error::from(io::ErrorKind::AlreadyExists))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // https://w3c.github.io/webdriver-bidi/#command-browser-setDownloadBehavior
    #[tokio::test]
    async fn files_get_unique_names_and_partial_files_are_removed() {
        let folder = std::env::temp_dir().join(format!(
            "tinybrowser-download-test-{}",
            crate::download::DownloadId::mint()
        ));
        let mut first = DownloadFile::create(&folder, "a.txt")
            .await
            .expect("create");
        first.write(b"one").await.expect("write");
        let first = first.finish().await.expect("finish");
        assert!(first.ends_with("a.txt"));
        let second = DownloadFile::create(&folder, "a.txt")
            .await
            .expect("create")
            .finish()
            .await
            .expect("finish");
        assert!(second.ends_with("a (1).txt"));
        let partial_path = {
            let mut partial = DownloadFile::create(&folder, "b.txt")
                .await
                .expect("create");
            partial.write(b"half").await.expect("write");
            let path = partial.partial.0.clone();
            assert!(path.exists());
            assert!(!folder.join("b.txt").exists());
            path
        };
        assert!(!partial_path.exists());
        assert_eq!(std::fs::read(&first).expect("read"), b"one");
        assert_eq!(std::fs::read_dir(&folder).expect("folder").count(), 2);
        let _ = std::fs::remove_dir_all(&folder);
    }
}
