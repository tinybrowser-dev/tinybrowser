use std::collections::BTreeMap;
use std::fmt;

use crate::crx::{is_crx3, verify_crx3};
use crate::error::{InstallError, PackagePathError};
use crate::i18n::I18nMessages;
use crate::id::ExtensionId;
use crate::manifest::{LocalizedString, Manifest};
use crate::source::ExtensionSource;
use crate::zip::is_zip;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PackagePath(String);

impl PackagePath {
    pub fn parse(value: &str) -> Result<Self, PackagePathError> {
        if value.contains('\\') {
            return Err(PackagePathError::Backslash(value.to_owned()));
        }
        if value.contains('\0') {
            return Err(PackagePathError::Nul(value.to_owned()));
        }
        if value.starts_with('/') {
            return Err(PackagePathError::Absolute(value.to_owned()));
        }
        let mut components = Vec::new();
        for component in value.split('/') {
            match component {
                "" | "." => {}
                ".." => return Err(PackagePathError::ParentEscape(value.to_owned())),
                component => components.push(component),
            }
        }
        if components.is_empty() {
            return Err(PackagePathError::Empty);
        }
        Ok(Self(components.join("/")))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for PackagePath {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileMap(BTreeMap<PackagePath, Vec<u8>>);

impl FileMap {
    #[must_use]
    pub fn new() -> Self {
        Self(BTreeMap::new())
    }

    pub fn insert(&mut self, path: PackagePath, bytes: Vec<u8>) -> Result<(), PackagePath> {
        match self.0.entry(path) {
            std::collections::btree_map::Entry::Occupied(entry) => Err(entry.key().clone()),
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert(bytes);
                Ok(())
            }
        }
    }

    #[must_use]
    pub fn get(&self, path: &str) -> Option<&[u8]> {
        let path = PackagePath::parse(path).ok()?;
        self.0.get(&path).map(Vec::as_slice)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&PackagePath, &[u8])> {
        self.0.iter().map(|(path, bytes)| (path, bytes.as_slice()))
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExtensionPackage {
    id: ExtensionId,
    manifest: Manifest,
    manifest_value: serde_json::Value,
    files: FileMap,
    messages: I18nMessages,
}

impl ExtensionPackage {
    pub fn parse(source: ExtensionSource) -> Result<Self, InstallError> {
        let (files, id, parsed) = match source {
            ExtensionSource::UnpackedFiles {
                root_path_for_id,
                files,
            } => {
                let parsed = parse_manifest(&files)?;
                let id = match &parsed.manifest.key {
                    Some(key) => ExtensionId::from_bytes(key),
                    None => ExtensionId::from_path(root_path_for_id.as_path()),
                };
                (files, id, parsed)
            }
            ExtensionSource::Archive { bytes } => {
                if is_crx3(&bytes) {
                    let verified = verify_crx3(&bytes, false)?;
                    let files = crate::zip::read_zip(verified.archive)?;
                    let parsed = parse_manifest(&files)?;
                    check_manifest_key(&parsed.manifest, verified.id)?;
                    (files, verified.id, parsed)
                } else if is_zip(&bytes) {
                    let files = crate::zip::read_zip(&bytes)?;
                    let parsed = parse_manifest(&files)?;
                    let key = parsed
                        .manifest
                        .key
                        .as_ref()
                        .ok_or(InstallError::MissingManifestKey)?;
                    (files, ExtensionId::from_bytes(key), parsed)
                } else {
                    return Err(InstallError::UnknownArchiveFormat);
                }
            }
            ExtensionSource::WebStore { id, crx3 } => {
                let verified = verify_crx3(&crx3, true)?;
                if verified.id != id {
                    return Err(InstallError::Crx(
                        crate::error::CrxError::WebStoreIdMismatch {
                            requested: id,
                            package: verified.id,
                        },
                    ));
                }
                let files = crate::zip::read_zip(verified.archive)?;
                let parsed = parse_manifest(&files)?;
                check_manifest_key(&parsed.manifest, verified.id)?;
                (files, verified.id, parsed)
            }
        };
        let messages = load_messages(&parsed.manifest, &files)?;
        Ok(Self {
            id,
            manifest: parsed.manifest,
            manifest_value: parsed.value,
            files,
            messages,
        })
    }

    // https://w3c.github.io/webdriver-bidi/#command-webExtension-install — a browser re-reads a package it already verified from its profile, so the id stays the one the install verified.
    pub fn from_installed_files(id: ExtensionId, files: FileMap) -> Result<Self, InstallError> {
        let parsed = parse_manifest(&files)?;
        check_manifest_key(&parsed.manifest, id)?;
        let messages = load_messages(&parsed.manifest, &files)?;
        Ok(Self {
            id,
            manifest: parsed.manifest,
            manifest_value: parsed.value,
            files,
            messages,
        })
    }

    #[must_use]
    pub fn id(&self) -> ExtensionId {
        self.id
    }

    #[must_use]
    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    // https://developer.chrome.com/docs/extensions/reference/api/runtime#method-getManifest
    #[must_use]
    pub fn manifest_value(&self) -> &serde_json::Value {
        &self.manifest_value
    }

    #[must_use]
    pub fn messages(&self) -> &I18nMessages {
        &self.messages
    }

    #[must_use]
    pub fn files(&self) -> &FileMap {
        &self.files
    }

    #[must_use]
    pub fn resource(&self, path: &str) -> Option<&[u8]> {
        self.files.get(path)
    }

    // https://developer.chrome.com/docs/extensions/reference/api/i18n — a manifest string that names a missing message keeps its __MSG_name__ text.
    #[must_use]
    pub fn localize(&self, value: &LocalizedString) -> String {
        value.resolve(&self.messages)
    }

    #[must_use]
    pub fn display_name(&self) -> String {
        self.localize(&self.manifest.name)
    }
}

struct ParsedManifest {
    manifest: Manifest,
    value: serde_json::Value,
}

fn parse_manifest(files: &FileMap) -> Result<ParsedManifest, InstallError> {
    let bytes = files
        .get("manifest.json")
        .ok_or(InstallError::MissingManifest)?;
    let value = serde_json::from_slice(bytes).map_err(crate::error::ManifestError::Json)?;
    Ok(ParsedManifest {
        manifest: Manifest::parse(bytes)?,
        value,
    })
}

fn check_manifest_key(manifest: &Manifest, package_id: ExtensionId) -> Result<(), InstallError> {
    let Some(key) = &manifest.key else {
        return Ok(());
    };
    let manifest_id = ExtensionId::from_bytes(key);
    if manifest_id == package_id {
        Ok(())
    } else {
        Err(InstallError::ManifestKeyMismatch {
            package: package_id,
            manifest: manifest_id,
        })
    }
}

fn load_messages(manifest: &Manifest, files: &FileMap) -> Result<I18nMessages, InstallError> {
    let Some(locale) = &manifest.default_locale else {
        return Ok(I18nMessages::default());
    };
    let path = format!("_locales/{locale}/messages.json");
    let bytes = files
        .get(&path)
        .ok_or_else(|| InstallError::MissingDefaultLocaleMessages(locale.clone()))?;
    Ok(I18nMessages::parse(bytes)?)
}
