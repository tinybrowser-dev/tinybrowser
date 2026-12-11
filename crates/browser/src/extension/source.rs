use ::extensions::{FileMap, UnpackedRootPath, WebStoreExtensionId};

// https://w3c.github.io/webdriver-bidi/#command-webExtension-install — the sources a surface can name; a Web Store install names the id and the registry fetches the package
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExtensionInstallSource {
    UnpackedFiles {
        root_path_for_id: UnpackedRootPath,
        files: FileMap,
    },
    Archive {
        bytes: Vec<u8>,
    },
    WebStore {
        id: WebStoreExtensionId,
    },
}
