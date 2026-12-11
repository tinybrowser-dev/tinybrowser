use std::future::Future;
use std::pin::Pin;

use serde_json::Value;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

#[derive(Debug)]
pub enum FileReadError {
    Failed(String),
    Invalid(String),
}

pub trait FileReader: Send + Sync {
    fn read_files(&self, paths: Vec<String>) -> BoxFuture<'_, Result<Vec<Value>, FileReadError>>;
    // https://w3c.github.io/webdriver-bidi/#command-webExtension-install — "path" names a directory entry; a host without a filesystem rejects it
    fn read_unpacked_extension(
        &self,
        path: String,
    ) -> BoxFuture<'_, Result<browser::ExtensionInstallSource, FileReadError>>;
}
