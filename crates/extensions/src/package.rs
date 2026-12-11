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

    #[must_use]
    pub fn get_normalized(&self, path: &PackagePath) -> Option<&[u8]> {
        self.0.get(path).map(Vec::as_slice)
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

    #[must_use]
    pub fn display_short_name(&self) -> String {
        self.manifest
            .short_name
            .as_ref()
            .map_or_else(|| self.display_name(), |name| self.localize(name))
    }

    #[must_use]
    pub fn display_description(&self) -> Option<String> {
        self.manifest
            .description
            .as_ref()
            .map(|description| self.localize(description))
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

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{ExtensionPackage, FileMap, PackagePath};
    use crate::error::InstallError;
    use crate::fixture::{Content, zip};
    use crate::id::ExtensionId;
    use crate::source::{ExtensionSource, UnpackedRootPath};

    const KEY: &[u8] = b"a development public key in DER";

    fn file_map(entries: &[(&str, &[u8])]) -> FileMap {
        let mut files = FileMap::new();
        for (path, bytes) in entries {
            files
                .insert(PackagePath::parse(path).expect("path"), (*bytes).to_vec())
                .expect("insert");
        }
        files
    }

    fn key_base64() -> String {
        base64::Engine::encode(&base64::engine::general_purpose::STANDARD, KEY)
    }

    fn manifest_json(extra: &str) -> Vec<u8> {
        format!(r#"{{"manifest_version": 3, "name": "Example", "version": "1.2.3"{extra}}}"#)
            .into_bytes()
    }

    fn unpacked(files: FileMap) -> ExtensionSource {
        ExtensionSource::UnpackedFiles {
            root_path_for_id: UnpackedRootPath::new("/opt/extensions/example".into())
                .expect("root"),
            files,
        }
    }

    #[test]
    fn package_path_normalizes_dots_and_duplicate_separators() {
        assert_eq!(
            PackagePath::parse("./a//b/c.js").expect("path").as_str(),
            "a/b/c.js"
        );
    }

    #[test]
    fn package_path_rejects_parent_escape_and_absolute_and_backslash() {
        assert!(PackagePath::parse("../secret").is_err());
        assert!(PackagePath::parse("a/../../secret").is_err());
        assert!(PackagePath::parse("/etc/passwd").is_err());
        assert!(PackagePath::parse("a\\b").is_err());
        assert!(PackagePath::parse("").is_err());
        assert!(PackagePath::parse("./").is_err());
    }

    #[test]
    fn file_map_lookup_normalizes_the_query() {
        let mut files = FileMap::new();
        files
            .insert(PackagePath::parse("a/b.js").expect("path"), vec![1])
            .expect("insert");
        assert_eq!(files.get("./a/b.js"), Some([1].as_slice()));
        assert_eq!(files.get("a/../b.js"), None);
    }

    #[test]
    fn file_map_rejects_a_duplicate_path() {
        let mut files = FileMap::new();
        files
            .insert(PackagePath::parse("a/b.js").expect("path"), vec![1])
            .expect("insert");
        assert!(
            files
                .insert(PackagePath::parse("a/b.js").expect("path"), vec![2])
                .is_err()
        );
    }

    #[test]
    fn unpacked_files_without_a_key_derive_the_id_from_the_root_path() {
        let source = unpacked(file_map(&[("manifest.json", &manifest_json(""))]));
        let package = ExtensionPackage::parse(source).expect("package");
        assert_eq!(
            package.id(),
            ExtensionId::from_path(Path::new("/opt/extensions/example"))
        );
    }

    #[test]
    fn unpacked_files_with_a_key_derive_the_id_from_the_key() {
        let key = key_base64();
        let source = unpacked(file_map(&[(
            "manifest.json",
            &manifest_json(&format!(r#", "key": "{key}""#)),
        )]));
        let package = ExtensionPackage::parse(source).expect("package");
        assert_eq!(package.id(), ExtensionId::from_bytes(KEY));
    }

    #[test]
    fn zip_archive_without_a_key_is_rejected() {
        let bytes = zip(&[("manifest.json", Content::Stored(&manifest_json("")))]);
        assert!(matches!(
            ExtensionPackage::parse(ExtensionSource::Archive { bytes }),
            Err(InstallError::MissingManifestKey)
        ));
    }

    #[test]
    fn zip_archive_with_a_key_uses_the_key_id() {
        let key = key_base64();
        let manifest = manifest_json(&format!(r#", "key": "{key}""#));
        let bytes = zip(&[
            ("manifest.json", Content::Stored(&manifest)),
            ("background.js", Content::Deflated(b"console.log(1)")),
        ]);
        let package = ExtensionPackage::parse(ExtensionSource::Archive { bytes }).expect("package");
        assert_eq!(package.id(), ExtensionId::from_bytes(KEY));
        assert_eq!(
            package.resource("background.js"),
            Some(b"console.log(1)".as_slice())
        );
    }

    #[test]
    fn archive_that_is_neither_crx3_nor_zip_is_rejected() {
        assert!(matches!(
            ExtensionPackage::parse(ExtensionSource::Archive {
                bytes: b"not an archive".to_vec()
            }),
            Err(InstallError::UnknownArchiveFormat)
        ));
    }

    #[test]
    fn package_resolves_localized_strings_from_its_locale_directory() {
        let manifest = br#"{"manifest_version": 3, "name": "__MSG_appName__",
            "default_locale": "en", "version": "1.0"}"#
            .to_vec();
        let messages = br#"{"appName": {"message": "Example Extension"}}"#;
        let source = unpacked(file_map(&[
            ("manifest.json", &manifest),
            ("_locales/en/messages.json", messages),
        ]));
        let package = ExtensionPackage::parse(source).expect("package");
        assert_eq!(package.display_name(), "Example Extension");
    }

    #[test]
    fn a_default_locale_without_messages_is_an_error() {
        let manifest = br#"{"manifest_version": 3, "name": "x", "default_locale": "en",
            "version": "1.0"}"#
            .to_vec();
        assert!(matches!(
            ExtensionPackage::parse(unpacked(file_map(&[("manifest.json", &manifest)]))),
            Err(InstallError::MissingDefaultLocaleMessages(locale)) if locale == "en"
        ));
    }

    #[test]
    fn a_package_without_a_manifest_is_rejected() {
        assert!(matches!(
            ExtensionPackage::parse(unpacked(file_map(&[("a.js", b"x")]))),
            Err(InstallError::MissingManifest)
        ));
    }

    #[test]
    fn installed_files_keep_the_verified_id() {
        let files = file_map(&[
            ("manifest.json", &manifest_json("")),
            ("page.html", b"<title>page</title>"),
        ]);
        let id = ExtensionId::from_path(Path::new("/opt/extensions/example"));
        let package = ExtensionPackage::from_installed_files(id, files).expect("package");
        assert_eq!(package.id(), id);
        assert_eq!(
            package.resource("page.html"),
            Some(b"<title>page</title>".as_slice())
        );
    }

    #[test]
    fn installed_files_reject_a_manifest_key_for_another_id() {
        let key = key_base64();
        let files = file_map(&[(
            "manifest.json",
            &manifest_json(&format!(r#", "key": "{key}""#)),
        )]);
        assert!(matches!(
            ExtensionPackage::from_installed_files(
                ExtensionId::from_path(Path::new("/opt/extensions/other")),
                files
            ),
            Err(InstallError::ManifestKeyMismatch { .. })
        ));
    }

    #[test]
    fn resource_lookup_rejects_an_escape() {
        let source = unpacked(file_map(&[
            ("manifest.json", &manifest_json("")),
            ("popup.html", b"<html></html>"),
        ]));
        let package = ExtensionPackage::parse(source).expect("package");
        assert_eq!(
            package.resource("popup.html"),
            Some(b"<html></html>".as_slice())
        );
        assert_eq!(package.resource("../popup.html"), None);
        assert_eq!(package.resource("/popup.html"), None);
        assert_eq!(package.resource("missing.html"), None);
    }
}
