use crate::id::ExtensionId;

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ExtensionIdError {
    #[error("extension id must be 32 characters, got {0}")]
    Length(usize),
    #[error("extension id characters must be a..p, found {0:?}")]
    Character(char),
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PackagePathError {
    #[error("path is empty")]
    Empty,
    #[error("path {0:?} is absolute")]
    Absolute(String),
    #[error("path {0:?} escapes the package root")]
    ParentEscape(String),
    #[error("path {0:?} contains a backslash")]
    Backslash(String),
    #[error("path {0:?} contains a NUL byte")]
    Nul(String),
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SourceError {
    #[error("unpacked extension root {0:?} is not an absolute path")]
    RootNotAbsolute(String),
    #[error("browser version {0:?} is not a dotted numeric version")]
    InvalidProductVersion(String),
    #[error("url: {0}")]
    Url(#[source] url::ParseError),
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum MatchPatternError {
    #[error("missing scheme separator")]
    MissingSchemeSeparator,
    #[error("scheme {0:?} is not valid for extensions")]
    InvalidScheme(String),
    #[error("scheme {0:?} does not match its separator")]
    WrongSchemeSeparator(String),
    #[error("host is empty")]
    EmptyHost,
    #[error("host {0:?} contains a wildcard outside the first label")]
    InvalidHostWildcard(String),
    #[error("path is empty")]
    EmptyPath,
    #[error("port {0:?} is invalid for this scheme")]
    InvalidPort(String),
    #[error("host {0:?} is invalid")]
    InvalidHost(String),
}

impl MatchPatternError {
    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/common/url_pattern.cc — `GetParseResultString` is the text the extension API reports after `matches[i]:`.
    #[must_use]
    pub fn reason(&self) -> &'static str {
        match self {
            Self::MissingSchemeSeparator => "Missing scheme separator.",
            Self::InvalidScheme(_) => "Invalid scheme.",
            Self::WrongSchemeSeparator(_) => "Wrong scheme type.",
            Self::EmptyHost => "Host can not be empty.",
            Self::InvalidHostWildcard(_) => "Invalid host wildcard.",
            Self::EmptyPath => "Empty path.",
            Self::InvalidPort(_) => "Invalid port.",
            Self::InvalidHost(_) => "Invalid host.",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum WireError {
    #[error("truncated protobuf field")]
    Truncated,
    #[error("protobuf varint exceeds 10 bytes")]
    VarintOverflow,
    #[error("protobuf wire type {0} is unsupported")]
    UnsupportedWireType(u8),
    #[error("protobuf field number 0 is invalid")]
    ZeroFieldNumber,
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum CrxError {
    #[error("crx is shorter than its 12 byte preamble")]
    TruncatedPreamble,
    #[error("crx magic is not Cr24")]
    BadMagic,
    #[error("crx version {0} is unsupported, only 3 is")]
    UnsupportedVersion(u32),
    #[error("crx header of {length} bytes does not fit in the file")]
    HeaderOutOfBounds { length: u64 },
    #[error("crx header embeds a zip end-of-central-directory record")]
    HeaderContainsZipEnd,
    #[error("crx header protobuf is invalid: {0}")]
    MalformedHeader(#[source] WireError),
    #[error("crx header has no {0}")]
    MissingHeaderField(&'static str),
    #[error("crx signed data protobuf is invalid: {0}")]
    MalformedSignedData(#[source] WireError),
    #[error("crx id is {0} bytes, expected 16")]
    InvalidCrxIdLength(usize),
    #[error("crx declares id {declared} but no proof key derives it")]
    PublicKeyIdMismatch { declared: ExtensionId },
    #[error("crx {kind} public key is not a valid subject public key info")]
    InvalidPublicKey { kind: &'static str },
    #[error("crx {kind} signature is not valid DER")]
    InvalidSignatureEncoding { kind: &'static str },
    #[error("crx {kind} signature does not verify")]
    SignatureMismatch { kind: &'static str },
    #[error("crx has no Chrome Web Store publisher proof")]
    MissingWebStorePublisherProof,
    #[error("crx id {package} does not match the requested Web Store id {requested}")]
    WebStoreIdMismatch {
        requested: ExtensionId,
        package: ExtensionId,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ZipError {
    #[error("zip end of central directory record not found")]
    MissingEndOfCentralDirectory,
    #[error("zip central directory is truncated")]
    TruncatedCentralDirectory,
    #[error("zip central directory record has signature {0:#010x}")]
    BadCentralDirectorySignature(u32),
    #[error("zip central directory lies outside the archive")]
    CentralDirectoryOutOfBounds,
    #[error("zip entry {0:?} local header is malformed")]
    MalformedLocalHeader(String),
    #[error("zip local header name {local:?} does not match central directory name {central:?}")]
    LocalNameMismatch { local: String, central: String },
    #[error("zip entry {0:?} is encrypted")]
    Encrypted(String),
    #[error("zip entry {path:?} uses unsupported compression method {method}")]
    UnsupportedCompression { path: String, method: u16 },
    #[error("zip entry {0:?} does not inflate: {1}")]
    Inflate(String, &'static str),
    #[error("zip entry {path:?} has {actual} bytes, central directory says {expected}")]
    SizeMismatch {
        path: String,
        expected: u64,
        actual: usize,
    },
    #[error("zip entry {0:?} fails its crc32 check")]
    CrcMismatch(String),
    #[error("zip entry name is not valid UTF-8")]
    NonUtf8Name,
    #[error("zip entry path {0:?} is invalid: {1}")]
    InvalidPath(String, #[source] PackagePathError),
    #[error("zip contains duplicate path {0:?}")]
    DuplicatePath(String),
    #[error("zip entry {0:?} has a truncated zip64 extra field")]
    TruncatedZip64Extra(String),
    #[error("zip end of central directory record declares zip64 but has no zip64 record")]
    MissingZip64EndRecord,
}

#[derive(Debug, thiserror::Error)]
pub enum I18nError {
    #[error("messages.json is not valid JSON: {0}")]
    Json(#[source] serde_json::Error),
    #[error("messages.json is not a JSON object")]
    NotAnObject,
    #[error("messages.json entry {0:?} is not an object")]
    InvalidEntry(String),
    #[error("messages.json entry {0:?} has no message string")]
    MissingMessage(String),
    #[error("messages.json placeholder {0:?} has no content string")]
    InvalidPlaceholder(String),
    #[error("messages.json declares the reserved message {0:?}")]
    ReservedMessage(String),
}

#[derive(Debug, thiserror::Error)]
pub enum ManifestError {
    #[error("manifest.json is not valid JSON: {0}")]
    Json(#[source] serde_json::Error),
    #[error("manifest.json is not a JSON object")]
    NotAnObject,
    #[error("manifest is missing key {0:?}")]
    MissingKey(String),
    #[error("manifest key {key:?} must be {expected}")]
    InvalidType { key: String, expected: &'static str },
    #[error("manifest_version is {0}, only 3 is supported")]
    UnsupportedManifestVersion(u64),
    #[error("extension version {0:?} is invalid")]
    InvalidVersion(String),
    #[error("manifest key {0:?} requires manifest version 2")]
    ManifestV2Key(&'static str),
    #[error("locale {0:?} is not a locale name")]
    InvalidLocale(String),
    #[error("manifest uses __MSG_*__ but has no default_locale")]
    MissingDefaultLocale,
    #[error("icon size {value:?} in key {key:?} is not a positive integer")]
    InvalidIconSize { key: String, value: String },
    #[error("icon path {0:?} does not resolve inside the package")]
    InvalidResourcePath(String),
    #[error("match pattern {0:?} in {1:?} is invalid: {2}")]
    MatchPattern(String, &'static str, #[source] MatchPatternError),
    #[error("background.type {0:?} is not \"module\"")]
    UnsupportedBackgroundType(String),
    #[error("background.persistent is true, which a service worker does not allow")]
    PersistentBackground,
    #[error("incognito {0:?} is not spanning, split, or not_allowed")]
    InvalidIncognito(String),
    #[error("content_scripts.run_at {0:?} is invalid")]
    InvalidRunAt(String),
    #[error("content_scripts.world {0:?} is invalid")]
    InvalidWorld(String),
    #[error("manifest key {0:?} is not valid base64")]
    InvalidKey(&'static str),
    #[error("declarative_net_request rule resource id {0:?} is invalid")]
    InvalidRuleResourceId(String),
    #[error("extension id {0:?} in web_accessible_resources is invalid: {1}")]
    InvalidExtensionId(String, #[source] ExtensionIdError),
    #[error("web_accessible_resources entry has neither matches nor extension_ids")]
    WebAccessibleResourceWithoutScope,
}

#[derive(Debug, thiserror::Error)]
pub enum InstallError {
    #[error("crx: {0}")]
    Crx(#[from] CrxError),
    #[error("zip: {0}")]
    Zip(#[from] ZipError),
    #[error("manifest: {0}")]
    Manifest(#[from] ManifestError),
    #[error("i18n: {0}")]
    I18n(#[from] I18nError),
    #[error("package has no manifest.json")]
    MissingManifest,
    #[error("package has no _locales/{0}/messages.json")]
    MissingDefaultLocaleMessages(String),
    #[error("zip archive has no manifest \"key\" to derive an extension id")]
    MissingManifestKey,
    #[error("archive is neither CRX3 nor zip")]
    UnknownArchiveFormat,
    #[error("package id {package} does not match manifest key id {manifest}")]
    ManifestKeyMismatch {
        package: ExtensionId,
        manifest: ExtensionId,
    },
}
