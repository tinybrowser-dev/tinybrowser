use url::Url;

use crate::error::SourceError;
use crate::id::ExtensionId;
use crate::package::FileMap;

pub type WebStoreExtensionId = ExtensionId;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnpackedRootPath(std::path::PathBuf);

impl UnpackedRootPath {
    pub fn new(path: std::path::PathBuf) -> Result<Self, SourceError> {
        if !path.is_absolute() {
            return Err(SourceError::RootNotAbsolute(path.display().to_string()));
        }
        Ok(Self(path))
    }

    #[must_use]
    pub fn as_path(&self) -> &std::path::Path {
        &self.0
    }
}

// https://w3c.github.io/webdriver-bidi/#command-webExtension-install
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExtensionSource {
    UnpackedFiles {
        root_path_for_id: UnpackedRootPath,
        files: FileMap,
    },
    Archive {
        bytes: Vec<u8>,
    },
    WebStore {
        id: WebStoreExtensionId,
        crx3: Vec<u8>,
    },
}

// https://developer.chrome.com/docs/webstore/using_webstore_api
pub fn web_store_download_url(
    id: &WebStoreExtensionId,
    product_version: &str,
) -> Result<Url, SourceError> {
    if !is_product_version(product_version) {
        return Err(SourceError::InvalidProductVersion(
            product_version.to_owned(),
        ));
    }
    let url = format!(
        "https://clients2.google.com/service/update2/crx?response=redirect&prodversion={product_version}&acceptformat=crx3&x=id%3D{id}%26uc"
    );
    Url::parse(&url).map_err(SourceError::Url)
}

fn is_product_version(value: &str) -> bool {
    let mut parts = 0;
    for part in value.split('.') {
        if part.is_empty() || !part.bytes().all(|byte| byte.is_ascii_digit()) {
            return false;
        }
        parts += 1;
    }
    parts <= 4
}
