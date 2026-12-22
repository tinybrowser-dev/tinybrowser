use std::io;
use std::path::{Path, PathBuf};

pub(in crate::download) const CAN_SAVE_FILES: bool = false;

// https://w3c.github.io/webdriver-bidi/#get-download-behavior — UA-defined: an embedder without a file system has no default folder, so its downloads are canceled.
pub(in crate::download) fn default_folder() -> Option<PathBuf> {
    None
}

pub(in crate::download) enum DownloadFile {}

impl DownloadFile {
    pub(in crate::download) async fn create(_folder: &Path, _name: &str) -> io::Result<Self> {
        Err(io::Error::from(io::ErrorKind::Unsupported))
    }

    pub(in crate::download) async fn write(&mut self, _chunk: &[u8]) -> io::Result<()> {
        match *self {}
    }

    pub(in crate::download) async fn finish(self) -> io::Result<PathBuf> {
        match self {}
    }
}
