use std::path::Path;

use crate::extension::{ExtensionInstallSource, UnpackedExtensionError};

// https://w3c.github.io/webdriver-bidi/#command-webExtension-install — "path" names a directory entry; the native surface reads every regular file below it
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
