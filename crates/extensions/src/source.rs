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

#[cfg(test)]
mod tests {
    use super::{ExtensionSource, UnpackedRootPath, web_store_download_url};
    use crate::id::ExtensionId;

    fn id() -> ExtensionId {
        ExtensionId::parse("ddkjiahejlhfcafbddmgiahcphecmpfh").expect("id")
    }

    #[test]
    fn web_store_url_names_the_crx3_endpoint_and_the_id() {
        let url = web_store_download_url(&id(), "143.0").expect("url");
        assert_eq!(
            url.as_str(),
            "https://clients2.google.com/service/update2/crx?response=redirect&prodversion=143.0&acceptformat=crx3&x=id%3Dddkjiahejlhfcafbddmgiahcphecmpfh%26uc"
        );
    }

    #[test]
    fn web_store_url_rejects_a_version_that_is_not_numeric() {
        assert!(web_store_download_url(&id(), "143.0&x=evil").is_err());
    }

    #[test]
    fn unpacked_root_rejects_a_relative_path() {
        assert!(UnpackedRootPath::new("extensions/foo".into()).is_err());
        assert!(UnpackedRootPath::new("/extensions/foo".into()).is_ok());
    }

    #[test]
    fn source_variants_hold_typed_roots_and_ids() {
        let source = ExtensionSource::WebStore {
            id: id(),
            crx3: vec![1, 2, 3],
        };
        let ExtensionSource::WebStore { id: source_id, .. } = source else {
            panic!("web store source");
        };
        assert_eq!(source_id, id());
    }
}
