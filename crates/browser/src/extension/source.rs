use std::io;
use std::path::PathBuf;

#[cfg(not(target_family = "wasm"))]
use std::path::Path;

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

    #[must_use]
    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn parse(text: &str) -> Option<Self> {
        match text {
            "unpacked" => Some(Self::Unpacked),
            "archive" => Some(Self::Archive),
            "web-store" | "webStore" => Some(Self::WebStore),
            _ => None,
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

// https://w3c.github.io/webdriver-bidi/#command-webExtension-install — "path" names a directory entry; the native surface reads every regular file below it
#[cfg(not(target_family = "wasm"))]
pub fn read_unpacked_extension(
    root: &Path,
) -> Result<ExtensionInstallSource, UnpackedExtensionError> {
    let mut files = Vec::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(directory) = pending.pop() {
        let entries = match std::fs::read_dir(&directory) {
            Ok(entries) => entries,
            Err(source) => {
                return Err(UnpackedExtensionError::Io {
                    path: directory,
                    source,
                });
            }
        };
        for entry in entries {
            let path = entry
                .map_err(|source| UnpackedExtensionError::Io {
                    path: directory.clone(),
                    source,
                })?
                .path();
            let metadata =
                std::fs::symlink_metadata(&path).map_err(|source| UnpackedExtensionError::Io {
                    path: path.clone(),
                    source,
                })?;
            if metadata.is_dir() {
                pending.push(path);
                continue;
            }
            if !metadata.is_file() {
                continue;
            }
            let relative = path
                .strip_prefix(root)
                .map_err(|_| UnpackedExtensionError::NotBelowRoot(path.display().to_string()))?;
            let relative = relative
                .to_str()
                .ok_or_else(|| UnpackedExtensionError::NotUtf8(path.display().to_string()))?
                .replace(std::path::MAIN_SEPARATOR, "/");
            let bytes = std::fs::read(&path).map_err(|source| UnpackedExtensionError::Io {
                path: path.clone(),
                source,
            })?;
            files.push((relative, bytes));
        }
    }
    ExtensionInstallSource::unpacked(root.to_path_buf(), files)
}
