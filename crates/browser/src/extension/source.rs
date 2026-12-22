use std::io;
use std::path::PathBuf;

use ::extensions::{
    FileMap, PackagePath, PackagePathError, SourceError, UnpackedRootPath, WebStoreExtensionId,
};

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

#[derive(Debug, thiserror::Error)]
pub enum UnpackedExtensionError {
    #[error(transparent)]
    Root(#[from] SourceError),
    #[error("extension path {path}: {source}")]
    Path {
        path: String,
        #[source]
        source: PackagePathError,
    },
    #[error("duplicate extension path {0}")]
    Duplicate(String),
    #[error("extension path {0} is not below its root")]
    NotBelowRoot(String),
    #[error("extension path {0} is not valid UTF-8")]
    NotUtf8(String),
    #[error("extension path {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExtensionSourceKind {
    Unpacked,
    Archive,
    WebStore,
}

impl ExtensionSourceKind {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unpacked => "unpacked",
            Self::Archive => "archive",
            Self::WebStore => "web-store",
        }
    }

    // https://w3c.github.io/webdriver-bidi/#protocol-modules — a protocol value follows the camelCase style of BiDi's own fields, such as archivePath
    #[must_use]
    pub fn protocol_name(self) -> &'static str {
        match self {
            Self::Unpacked => "unpacked",
            Self::Archive => "archive",
            Self::WebStore => "webStore",
        }
    }
}

impl ExtensionInstallSource {
    #[must_use]
    pub fn kind(&self) -> ExtensionSourceKind {
        match self {
            Self::UnpackedFiles { .. } => ExtensionSourceKind::Unpacked,
            Self::Archive { .. } => ExtensionSourceKind::Archive,
            Self::WebStore { .. } => ExtensionSourceKind::WebStore,
        }
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/common/extension_l10n_util.cc — an unpacked extension id is the absolute root path, so the surface passes the root it read the files from
    pub fn unpacked(
        root_path_for_id: PathBuf,
        files: impl IntoIterator<Item = (String, Vec<u8>)>,
    ) -> Result<Self, UnpackedExtensionError> {
        let root_path_for_id = UnpackedRootPath::new(root_path_for_id)?;
        let mut map = FileMap::new();
        for (path, bytes) in files {
            let package_path =
                PackagePath::parse(&path).map_err(|source| UnpackedExtensionError::Path {
                    path: path.clone(),
                    source,
                })?;
            map.insert(package_path, bytes)
                .map_err(|duplicate| UnpackedExtensionError::Duplicate(duplicate.to_string()))?;
        }
        Ok(Self::UnpackedFiles {
            root_path_for_id,
            files: map,
        })
    }
}
