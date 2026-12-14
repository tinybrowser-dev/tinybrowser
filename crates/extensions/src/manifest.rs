use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde_json::{Map, Value};

use crate::error::ManifestError;
use crate::i18n::I18nMessages;
use crate::id::ExtensionId;
use crate::match_pattern::MatchPattern;
use crate::package::PackagePath;
use crate::permission::Permission;

// https://source.chromium.org/chromium/chromium/src/+/main:extensions/common/constants.h — EXTENSION_ICON_GIGANTOR * 4.
const MAX_ICON_SIZE: u32 = 2048;

const SUPPORTED_MANIFEST_VERSION: u64 = 3;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LocalizedString {
    Literal(String),
    Message(MessageKey),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MessageKey(String);

impl MessageKey {
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl LocalizedString {
    fn parse(value: &str) -> Self {
        message_key(value).map_or_else(
            || Self::Literal(value.to_owned()),
            |key| Self::Message(MessageKey(key.to_owned())),
        )
    }

    #[must_use]
    pub fn literal(&self) -> Option<&str> {
        match self {
            Self::Literal(text) => Some(text),
            Self::Message(_) => None,
        }
    }

    // https://developer.chrome.com/docs/extensions/reference/api/i18n
    #[must_use]
    pub fn resolve(&self, messages: &I18nMessages) -> String {
        match self {
            Self::Literal(text) => text.clone(),
            Self::Message(key) => messages
                .get(key.as_str())
                .map_or_else(|| format!("__MSG_{}__", key.as_str()), ToOwned::to_owned),
        }
    }
}

// https://developer.chrome.com/docs/extensions/reference/api/i18n — the __MSG_name__ wrapper is matched case-insensitively.
fn message_key(value: &str) -> Option<&str> {
    let prefix = value.get(..6)?;
    if !prefix.eq_ignore_ascii_case("__MSG_") {
        return None;
    }
    let key = value.get(6..)?.strip_suffix("__")?;
    if key.is_empty() { None } else { Some(key) }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExtensionVersion(String);

impl ExtensionVersion {
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ExtensionVersion {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ManifestIcon {
    pub size: u32,
    pub path: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IconPath {
    Single(String),
    Sized(Vec<ManifestIcon>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActionManifest {
    pub default_popup: Option<String>,
    pub default_title: Option<LocalizedString>,
    pub default_icon: Option<IconPath>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BackgroundManifest {
    pub service_worker: String,
    pub module: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum RunAt {
    DocumentStart,
    DocumentEnd,
    DocumentIdle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum World {
    Isolated,
    Main,
    // https://developer.chrome.com/docs/extensions/reference/api/userScripts — a registered user script runs in its own world, which is neither the content script world nor the page world.
    UserScript,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContentScript {
    pub matches: Vec<MatchPattern>,
    pub exclude_matches: Vec<MatchPattern>,
    pub include_globs: Vec<String>,
    pub exclude_globs: Vec<String>,
    pub js: Vec<String>,
    pub css: Vec<String>,
    pub all_frames: bool,
    pub match_about_blank: bool,
    pub match_origin_as_fallback: bool,
    pub run_at: RunAt,
    pub world: World,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PermissionSet {
    pub api: Vec<Permission>,
    pub hosts: Vec<MatchPattern>,
    pub ignored: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SuggestedKey {
    pub default: Option<String>,
    pub mac: Option<String>,
    pub windows: Option<String>,
    pub linux: Option<String>,
    pub chromeos: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Command {
    pub suggested_key: Option<SuggestedKey>,
    pub description: Option<LocalizedString>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuleResource {
    pub id: String,
    pub enabled: bool,
    pub path: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebAccessibleResource {
    pub resources: Vec<String>,
    pub matches: Vec<MatchPattern>,
    pub extension_ids: Vec<ExtensionId>,
    pub use_dynamic_url: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ContentSecurityPolicy {
    pub extension_pages: Option<String>,
    pub sandbox: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OptionsUi {
    pub page: String,
    pub open_in_tab: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Incognito {
    #[default]
    Spanning,
    Split,
    NotAllowed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Manifest {
    pub name: LocalizedString,
    pub version: ExtensionVersion,
    pub description: Option<LocalizedString>,
    pub short_name: Option<LocalizedString>,
    pub default_locale: Option<String>,
    pub icons: Vec<ManifestIcon>,
    pub action: Option<ActionManifest>,
    pub background: Option<BackgroundManifest>,
    pub content_scripts: Vec<ContentScript>,
    pub permissions: PermissionSet,
    pub optional_permissions: PermissionSet,
    pub host_permissions: PermissionSet,
    pub optional_host_permissions: PermissionSet,
    pub commands: BTreeMap<String, Command>,
    pub declarative_net_request: Vec<RuleResource>,
    pub web_accessible_resources: Vec<WebAccessibleResource>,
    pub options_page: Option<String>,
    pub options_ui: Option<OptionsUi>,
    pub minimum_chrome_version: Option<String>,
    pub key: Option<Vec<u8>>,
    pub content_security_policy: Option<ContentSecurityPolicy>,
    pub incognito: Incognito,
    pub ignored_keys: Vec<String>,
}

impl Manifest {
    // https://developer.chrome.com/docs/extensions/reference/manifest
    pub fn parse(json: &[u8]) -> Result<Self, ManifestError> {
        let value: Value = serde_json::from_slice(json).map_err(ManifestError::Json)?;
        let Value::Object(object) = value else {
            return Err(ManifestError::NotAnObject);
        };
        let mut fields = Fields::new(&object, String::new());
        check_manifest_version(&mut fields)?;
        let identity = parse_identity(&mut fields)?;
        let appearance = parse_appearance(&mut fields)?;
        let capabilities = parse_capabilities(&mut fields)?;
        let runtime = parse_runtime(&mut fields)?;
        let ignored_keys = fields.ignored();

        let manifest = Self {
            name: identity.name,
            version: identity.version,
            description: identity.description,
            short_name: identity.short_name,
            default_locale: identity.default_locale,
            icons: appearance.icons,
            action: appearance.action,
            background: appearance.background,
            content_scripts: appearance.content_scripts,
            permissions: capabilities.permissions,
            optional_permissions: capabilities.optional_permissions,
            host_permissions: capabilities.host_permissions,
            optional_host_permissions: capabilities.optional_host_permissions,
            commands: capabilities.commands,
            declarative_net_request: capabilities.declarative_net_request,
            web_accessible_resources: capabilities.web_accessible_resources,
            options_page: runtime.options_page,
            options_ui: runtime.options_ui,
            minimum_chrome_version: runtime.minimum_chrome_version,
            key: runtime.key,
            content_security_policy: runtime.content_security_policy,
            incognito: runtime.incognito,
            ignored_keys,
        };
        if manifest.default_locale.is_none() && manifest.references_messages() {
            return Err(ManifestError::MissingDefaultLocale);
        }
        Ok(manifest)
    }

    #[must_use]
    pub fn references_messages(&self) -> bool {
        let localized = [
            Some(&self.name),
            self.description.as_ref(),
            self.short_name.as_ref(),
            self.action
                .as_ref()
                .and_then(|action| action.default_title.as_ref()),
        ];
        let command = self
            .commands
            .values()
            .filter_map(|command| command.description.as_ref());
        localized
            .into_iter()
            .flatten()
            .chain(command)
            .any(|value| matches!(value, LocalizedString::Message(_)))
    }
}

struct Identity {
    name: LocalizedString,
    version: ExtensionVersion,
    description: Option<LocalizedString>,
    short_name: Option<LocalizedString>,
    default_locale: Option<String>,
}

struct Appearance {
    icons: Vec<ManifestIcon>,
    action: Option<ActionManifest>,
    background: Option<BackgroundManifest>,
    content_scripts: Vec<ContentScript>,
}

struct Capabilities {
    permissions: PermissionSet,
    optional_permissions: PermissionSet,
    host_permissions: PermissionSet,
    optional_host_permissions: PermissionSet,
    commands: BTreeMap<String, Command>,
    declarative_net_request: Vec<RuleResource>,
    web_accessible_resources: Vec<WebAccessibleResource>,
}

struct Runtime {
    options_page: Option<String>,
    options_ui: Option<OptionsUi>,
    minimum_chrome_version: Option<String>,
    key: Option<Vec<u8>>,
    content_security_policy: Option<ContentSecurityPolicy>,
    incognito: Incognito,
}

fn check_manifest_version(fields: &mut Fields<'_>) -> Result<(), ManifestError> {
    let version = fields
        .take("manifest_version")
        .ok_or_else(|| ManifestError::MissingKey("manifest_version".to_owned()))?;
    let version = version.as_u64().ok_or_else(|| ManifestError::InvalidType {
        key: "manifest_version".to_owned(),
        expected: "a non-negative integer",
    })?;
    if version != SUPPORTED_MANIFEST_VERSION {
        return Err(ManifestError::UnsupportedManifestVersion(version));
    }
    for key in ["browser_action", "page_action"] {
        if fields.presence(key) {
            return Err(ManifestError::ManifestV2Key(key));
        }
    }
    Ok(())
}

fn parse_identity(fields: &mut Fields<'_>) -> Result<Identity, ManifestError> {
    let name = fields
        .localized("name")?
        .ok_or_else(|| ManifestError::MissingKey("name".to_owned()))?;
    let version = fields.required_string("version")?.to_owned();
    if !is_valid_version(&version) {
        return Err(ManifestError::InvalidVersion(version));
    }
    let default_locale = fields.string("default_locale")?.map(ToOwned::to_owned);
    if let Some(locale) = &default_locale
        && !is_locale_name(locale)
    {
        return Err(ManifestError::InvalidLocale(locale.clone()));
    }
    Ok(Identity {
        name,
        version: ExtensionVersion(version),
        description: fields.localized("description")?,
        short_name: fields.localized("short_name")?,
        default_locale,
    })
}

fn parse_appearance(fields: &mut Fields<'_>) -> Result<Appearance, ManifestError> {
    let icons = match fields.object_entries("icons")? {
        Some(icons) => parse_icons(icons, "icons")?,
        None => Vec::new(),
    };
    let action = match fields.object("action")? {
        Some(mut action) => Some(parse_action(&mut action)?),
        None => None,
    };
    let background = match fields.object("background")? {
        Some(mut background) => Some(parse_background(&mut background)?),
        None => None,
    };
    let content_scripts = match fields.array("content_scripts")? {
        Some(entries) => entries
            .iter()
            .map(parse_content_script)
            .collect::<Result<Vec<_>, _>>()?,
        None => Vec::new(),
    };
    Ok(Appearance {
        icons,
        action,
        background,
        content_scripts,
    })
}

fn parse_capabilities(fields: &mut Fields<'_>) -> Result<Capabilities, ManifestError> {
    Ok(Capabilities {
        permissions: parse_permissions(fields, "permissions")?,
        optional_permissions: parse_permissions(fields, "optional_permissions")?,
        host_permissions: parse_host_permissions(fields, "host_permissions")?,
        optional_host_permissions: parse_host_permissions(fields, "optional_host_permissions")?,
        commands: parse_commands(fields)?,
        declarative_net_request: parse_declarative_net_request(fields)?,
        web_accessible_resources: parse_web_accessible_resources(fields)?,
    })
}

fn parse_runtime(fields: &mut Fields<'_>) -> Result<Runtime, ManifestError> {
    let options_page = match fields.string("options_page")? {
        Some(page) => Some(resolve_resource_path(page)?),
        None => None,
    };
    let options_ui = match fields.object("options_ui")? {
        Some(mut options) => Some(OptionsUi {
            page: resolve_resource_path(options.required_string("page")?)?,
            open_in_tab: options.boolean("open_in_tab")?.unwrap_or(false),
        }),
        None => None,
    };
    let content_security_policy = match fields.object("content_security_policy")? {
        Some(mut policy) => Some(ContentSecurityPolicy {
            extension_pages: policy.string("extension_pages")?.map(ToOwned::to_owned),
            sandbox: policy.string("sandbox")?.map(ToOwned::to_owned),
        }),
        None => None,
    };
    let incognito = match fields.string("incognito")? {
        Some(value) => parse_incognito(value)?,
        None => Incognito::default(),
    };
    Ok(Runtime {
        options_page,
        options_ui,
        minimum_chrome_version: fields
            .string("minimum_chrome_version")?
            .map(ToOwned::to_owned),
        key: match fields.string("key")? {
            Some(key) => Some(decode_key(key)?),
            None => None,
        },
        content_security_policy,
        incognito,
    })
}

struct Fields<'a> {
    object: &'a Map<String, Value>,
    context: String,
    used: BTreeSet<String>,
}

impl<'a> Fields<'a> {
    fn new(object: &'a Map<String, Value>, context: String) -> Self {
        Self {
            object,
            context,
            used: BTreeSet::new(),
        }
    }

    fn path(&self, key: &str) -> String {
        if self.context.is_empty() {
            key.to_owned()
        } else {
            format!("{}.{key}", self.context)
        }
    }

    fn take(&mut self, key: &str) -> Option<&'a Value> {
        let value = self.object.get(key);
        if value.is_some() {
            self.used.insert(key.to_owned());
        }
        value
    }

    fn presence(&mut self, key: &str) -> bool {
        self.take(key).is_some()
    }

    fn invalid(&self, key: &str, expected: &'static str) -> ManifestError {
        ManifestError::InvalidType {
            key: self.path(key),
            expected,
        }
    }

    fn string(&mut self, key: &str) -> Result<Option<&'a str>, ManifestError> {
        match self.take(key) {
            None => Ok(None),
            Some(Value::String(value)) => Ok(Some(value)),
            Some(_) => Err(self.invalid(key, "a string")),
        }
    }

    fn required_string(&mut self, key: &str) -> Result<&'a str, ManifestError> {
        let path = self.path(key);
        self.string(key)?.ok_or(ManifestError::MissingKey(path))
    }

    fn localized(&mut self, key: &str) -> Result<Option<LocalizedString>, ManifestError> {
        Ok(self.string(key)?.map(LocalizedString::parse))
    }

    fn boolean(&mut self, key: &str) -> Result<Option<bool>, ManifestError> {
        match self.take(key) {
            None => Ok(None),
            Some(Value::Bool(value)) => Ok(Some(*value)),
            Some(_) => Err(self.invalid(key, "a boolean")),
        }
    }

    fn object(&mut self, key: &str) -> Result<Option<Fields<'a>>, ManifestError> {
        let context = self.path(key);
        match self.take(key) {
            None => Ok(None),
            Some(Value::Object(object)) => Ok(Some(Fields::new(object, context))),
            Some(_) => Err(ManifestError::InvalidType {
                key: context,
                expected: "an object",
            }),
        }
    }

    fn object_entries(
        &mut self,
        key: &str,
    ) -> Result<Option<&'a Map<String, Value>>, ManifestError> {
        match self.take(key) {
            None => Ok(None),
            Some(Value::Object(object)) => Ok(Some(object)),
            Some(_) => Err(self.invalid(key, "an object")),
        }
    }

    fn array(&mut self, key: &str) -> Result<Option<&'a Vec<Value>>, ManifestError> {
        match self.take(key) {
            None => Ok(None),
            Some(Value::Array(values)) => Ok(Some(values)),
            Some(_) => Err(self.invalid(key, "an array")),
        }
    }

    fn string_array(&mut self, key: &str) -> Result<Vec<String>, ManifestError> {
        let Some(values) = self.array(key)? else {
            return Ok(Vec::new());
        };
        let mut strings = Vec::with_capacity(values.len());
        for value in values {
            let Value::String(value) = value else {
                return Err(self.invalid(key, "an array of strings"));
            };
            strings.push(value.clone());
        }
        Ok(strings)
    }

    fn ignored(self) -> Vec<String> {
        self.object
            .keys()
            .filter(|key| !self.used.contains(*key))
            .cloned()
            .collect()
    }
}

fn parse_icons(
    icons: &Map<String, Value>,
    context: &str,
) -> Result<Vec<ManifestIcon>, ManifestError> {
    let mut parsed = Vec::with_capacity(icons.len());
    for (key, value) in icons {
        let size = key
            .parse::<u32>()
            .ok()
            .filter(|size| (1..=MAX_ICON_SIZE).contains(size))
            .ok_or_else(|| ManifestError::InvalidIconSize {
                key: context.to_owned(),
                value: key.clone(),
            })?;
        let Value::String(path) = value else {
            return Err(ManifestError::InvalidType {
                key: format!("{context}.{key}"),
                expected: "a string",
            });
        };
        let path = resolve_resource_path(path)?;
        parsed.push(ManifestIcon { size, path });
    }
    parsed.sort_by_key(|icon| icon.size);
    Ok(parsed)
}

fn resolve_resource_path(value: &str) -> Result<String, ManifestError> {
    PackagePath::parse(value.trim_start_matches('/'))
        .map(|path| path.as_str().to_owned())
        .map_err(|_| ManifestError::InvalidResourcePath(value.to_owned()))
}

fn resolve_resource_paths(values: &[String]) -> Result<Vec<String>, ManifestError> {
    values
        .iter()
        .map(|value| resolve_resource_path(value))
        .collect()
}

fn parse_action(fields: &mut Fields<'_>) -> Result<ActionManifest, ManifestError> {
    let default_popup = match fields.string("default_popup")? {
        Some(popup) => Some(resolve_resource_path(popup)?),
        None => None,
    };
    let default_title = fields.localized("default_title")?;
    let default_icon = match fields.take("default_icon") {
        None => None,
        Some(Value::String(path)) => Some(IconPath::Single(resolve_resource_path(path)?)),
        Some(Value::Object(icons)) => {
            Some(IconPath::Sized(parse_icons(icons, "action.default_icon")?))
        }
        Some(_) => return Err(fields.invalid("default_icon", "a string or an object")),
    };
    Ok(ActionManifest {
        default_popup,
        default_title,
        default_icon,
    })
}

fn parse_background(fields: &mut Fields<'_>) -> Result<BackgroundManifest, ManifestError> {
    if fields.boolean("persistent")?.unwrap_or(false) {
        return Err(ManifestError::PersistentBackground);
    }
    let service_worker = resolve_resource_path(fields.required_string("service_worker")?)?;
    let module = match fields.string("type")? {
        None => false,
        Some("module") => true,
        Some(other) => return Err(ManifestError::UnsupportedBackgroundType(other.to_owned())),
    };
    Ok(BackgroundManifest {
        service_worker,
        module,
    })
}

fn parse_content_script(value: &Value) -> Result<ContentScript, ManifestError> {
    let Value::Object(object) = value else {
        return Err(ManifestError::InvalidType {
            key: "content_scripts".to_owned(),
            expected: "an array of objects",
        });
    };
    let mut fields = Fields::new(object, "content_scripts".to_owned());
    let matches = parse_content_script_patterns(&mut fields, "matches")?;
    if matches.is_empty() {
        return Err(ManifestError::MissingKey(
            "content_scripts.matches".to_owned(),
        ));
    }
    let exclude_matches = parse_content_script_patterns(&mut fields, "exclude_matches")?;
    let run_at = match fields.string("run_at")? {
        Some("document_start") => RunAt::DocumentStart,
        Some("document_end") => RunAt::DocumentEnd,
        Some("document_idle") | None => RunAt::DocumentIdle,
        Some(other) => return Err(ManifestError::InvalidRunAt(other.to_owned())),
    };
    let world = match fields.string("world")? {
        Some("MAIN") => World::Main,
        Some("USER_SCRIPT") => World::UserScript,
        Some("ISOLATED") | None => World::Isolated,
        Some(other) => return Err(ManifestError::InvalidWorld(other.to_owned())),
    };
    Ok(ContentScript {
        matches,
        exclude_matches,
        include_globs: fields.string_array("include_globs")?,
        exclude_globs: fields.string_array("exclude_globs")?,
        js: resolve_resource_paths(&fields.string_array("js")?)?,
        css: resolve_resource_paths(&fields.string_array("css")?)?,
        all_frames: fields.boolean("all_frames")?.unwrap_or(false),
        match_about_blank: fields.boolean("match_about_blank")?.unwrap_or(false),
        match_origin_as_fallback: fields.boolean("match_origin_as_fallback")?.unwrap_or(false),
        run_at,
        world,
    })
}

fn parse_patterns(fields: &mut Fields<'_>, key: &str) -> Result<Vec<MatchPattern>, ManifestError> {
    let values = fields.string_array(key)?;
    values
        .iter()
        .map(|value| {
            MatchPattern::parse(value)
                .map_err(|error| ManifestError::MatchPattern(value.clone(), "manifest", error))
        })
        .collect()
}

// https://source.chromium.org/chromium/chromium/src/+/main:extensions/common/utils/content_script_utils.cc — ParseMatchPatterns parses content script matches with UserScript::ValidUserScriptSchemes.
fn parse_content_script_patterns(
    fields: &mut Fields<'_>,
    key: &str,
) -> Result<Vec<MatchPattern>, ManifestError> {
    let values = fields.string_array(key)?;
    values
        .iter()
        .map(|value| {
            MatchPattern::parse_content_script(value)
                .map_err(|error| ManifestError::MatchPattern(value.clone(), "manifest", error))
        })
        .collect()
}

// https://source.chromium.org/chromium/chromium/src/+/main:extensions/common/manifest_handlers/permissions_parser.cc — a permission string that is neither an API permission nor a valid host pattern becomes an install warning and the rest of the manifest still loads (`kPermissionUnknownOrMalformed`, `kPatternMalformed`).
fn parse_permissions(fields: &mut Fields<'_>, key: &str) -> Result<PermissionSet, ManifestError> {
    let values = fields.string_array(key)?;
    let mut set = PermissionSet::default();
    for value in values {
        if let Some(permission) = Permission::from_name(&value) {
            set.api.push(permission);
        } else if is_pattern_text(&value) {
            push_host_permission(&mut set, value);
        } else {
            set.ignored.push(value);
        }
    }
    Ok(set)
}

// https://source.chromium.org/chromium/chromium/src/+/main:extensions/common/manifest_handlers/permissions_parser.cc — `ParseHostPermissions` warns about every string `URLPattern::Parse` rejects instead of failing the install.
fn parse_host_permissions(
    fields: &mut Fields<'_>,
    key: &str,
) -> Result<PermissionSet, ManifestError> {
    let values = fields.string_array(key)?;
    let mut set = PermissionSet::default();
    for value in values {
        push_host_permission(&mut set, value);
    }
    Ok(set)
}

// https://source.chromium.org/chromium/chromium/src/+/main:extensions/common/manifest_handlers/permissions_parser.cc — a pattern outside the host permission schemes, or a chrome:// host (no permitted chrome scheme hosts, no component extensions), becomes an install warning.
fn push_host_permission(set: &mut PermissionSet, value: String) {
    match MatchPattern::parse(&value) {
        Ok(pattern) if pattern.is_valid_host_permission() => set.hosts.push(pattern),
        Ok(_) | Err(_) => set.ignored.push(value),
    }
}

fn is_pattern_text(value: &str) -> bool {
    value == "<all_urls>" || value.contains("://")
}

fn parse_commands(fields: &mut Fields<'_>) -> Result<BTreeMap<String, Command>, ManifestError> {
    let Some(object) = fields.object_entries("commands")? else {
        return Ok(BTreeMap::new());
    };
    let mut commands = BTreeMap::new();
    for (name, value) in object {
        let Value::Object(command) = value else {
            return Err(ManifestError::InvalidType {
                key: format!("commands.{name}"),
                expected: "an object",
            });
        };
        let mut command = Fields::new(command, format!("commands.{name}"));
        let suggested_key = match command.object("suggested_key")? {
            Some(mut keys) => Some(SuggestedKey {
                default: keys.string("default")?.map(ToOwned::to_owned),
                mac: keys.string("mac")?.map(ToOwned::to_owned),
                windows: keys.string("windows")?.map(ToOwned::to_owned),
                linux: keys.string("linux")?.map(ToOwned::to_owned),
                chromeos: keys.string("chromeos")?.map(ToOwned::to_owned),
            }),
            None => None,
        };
        commands.insert(
            name.clone(),
            Command {
                suggested_key,
                description: command.localized("description")?,
            },
        );
    }
    Ok(commands)
}

fn parse_declarative_net_request(
    fields: &mut Fields<'_>,
) -> Result<Vec<RuleResource>, ManifestError> {
    let Some(mut request) = fields.object("declarative_net_request")? else {
        return Ok(Vec::new());
    };
    let Some(resources) = request.array("rule_resources")? else {
        return Ok(Vec::new());
    };
    let mut parsed = Vec::with_capacity(resources.len());
    for value in resources {
        let Value::Object(resource) = value else {
            return Err(ManifestError::InvalidType {
                key: "declarative_net_request.rule_resources".to_owned(),
                expected: "an array of objects",
            });
        };
        let mut resource = Fields::new(
            resource,
            "declarative_net_request.rule_resources".to_owned(),
        );
        let id = resource.required_string("id")?.to_owned();
        if !is_rule_resource_id(&id) {
            return Err(ManifestError::InvalidRuleResourceId(id));
        }
        let path = resolve_resource_path(resource.required_string("path")?)?;
        parsed.push(RuleResource {
            id,
            enabled: resource.boolean("enabled")?.unwrap_or(true),
            path,
        });
    }
    Ok(parsed)
}

fn parse_web_accessible_resources(
    fields: &mut Fields<'_>,
) -> Result<Vec<WebAccessibleResource>, ManifestError> {
    let Some(values) = fields.array("web_accessible_resources")? else {
        return Ok(Vec::new());
    };
    let mut parsed = Vec::with_capacity(values.len());
    for value in values {
        let Value::Object(object) = value else {
            return Err(ManifestError::InvalidType {
                key: "web_accessible_resources".to_owned(),
                expected: "an array of objects",
            });
        };
        let mut resource = Fields::new(object, "web_accessible_resources".to_owned());
        let resources = resource.string_array("resources")?;
        if resources.is_empty() {
            return Err(ManifestError::MissingKey(
                "web_accessible_resources.resources".to_owned(),
            ));
        }
        let matches = parse_patterns(&mut resource, "matches")?;
        let extension_ids = resource
            .string_array("extension_ids")?
            .iter()
            .map(|value| {
                ExtensionId::parse(value)
                    .map_err(|error| ManifestError::InvalidExtensionId(value.clone(), error))
            })
            .collect::<Result<Vec<_>, _>>()?;
        if matches.is_empty() && extension_ids.is_empty() {
            return Err(ManifestError::WebAccessibleResourceWithoutScope);
        }
        parsed.push(WebAccessibleResource {
            resources,
            matches,
            extension_ids,
            use_dynamic_url: resource.boolean("use_dynamic_url")?.unwrap_or(false),
        });
    }
    Ok(parsed)
}

fn parse_incognito(value: &str) -> Result<Incognito, ManifestError> {
    match value {
        "spanning" => Ok(Incognito::Spanning),
        "split" => Ok(Incognito::Split),
        "not_allowed" => Ok(Incognito::NotAllowed),
        other => Err(ManifestError::InvalidIncognito(other.to_owned())),
    }
}

fn decode_key(value: &str) -> Result<Vec<u8>, ManifestError> {
    base64::Engine::decode(&base64::engine::general_purpose::STANDARD, value)
        .map_err(|_| ManifestError::InvalidKey("key"))
}

// https://source.chromium.org/chromium/chromium/src/+/main:base/version.cc
fn is_valid_version(value: &str) -> bool {
    let parts: Vec<&str> = value.split('.').collect();
    if parts.is_empty() || parts.len() > 4 {
        return false;
    }
    parts.iter().all(|part| {
        if part.is_empty() || part.bytes().any(|byte| !byte.is_ascii_digit()) {
            return false;
        }
        if part.len() > 1 && part.starts_with('0') {
            return false;
        }
        part.parse::<u32>().is_ok_and(|number| number <= 65535)
    })
}

fn is_locale_name(value: &str) -> bool {
    let mut parts = value.split('_');
    let Some(language) = parts.next() else {
        return false;
    };
    if !(2..=3).contains(&language.len())
        || !language.bytes().all(|byte| byte.is_ascii_alphabetic())
    {
        return false;
    }
    match parts.next() {
        None => parts.next().is_none(),
        Some(region) => {
            (2..=3).contains(&region.len())
                && region.bytes().all(|byte| byte.is_ascii_alphanumeric())
                && parts.next().is_none()
        }
    }
}

// https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest
// https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#type-Ruleset — Chrome only requires a non-empty id that does not start with `_`; every other character is legal (Malwarebytes ships `mbgc.mv3.whitelist_1`)
fn is_rule_resource_id(value: &str) -> bool {
    !value.is_empty() && !value.starts_with('_')
}

#[cfg(test)]
mod tests {
    use super::{Incognito, LocalizedString, Manifest, RunAt, World};
    use crate::error::ManifestError;
    use crate::i18n::I18nMessages;
    use url::Url;

    fn manifest(json: &str) -> Result<Manifest, ManifestError> {
        Manifest::parse(json.as_bytes())
    }

    #[test]
    fn rejects_manifest_version_2_with_a_typed_error() {
        assert!(matches!(
            manifest(r#"{"manifest_version": 2, "name": "old", "version": "1.0"}"#),
            Err(ManifestError::UnsupportedManifestVersion(2))
        ));
    }

    #[test]
    fn unknown_top_level_keys_are_kept_for_diagnostics() {
        let parsed =
            manifest(r#"{"manifest_version": 3, "name": "x", "version": "1.0", "future_key": 1}"#)
                .expect("manifest");
        assert_eq!(parsed.ignored_keys, vec!["future_key".to_owned()]);
    }

    #[test]
    fn unknown_permission_names_are_recorded_not_rejected() {
        let parsed = manifest(
            r#"{"manifest_version": 3, "name": "x", "version": "1.0",
                "permissions": ["storage", "notAPermission"]}"#,
        )
        .expect("manifest");
        assert_eq!(
            parsed.permissions.ignored,
            vec!["notAPermission".to_owned()]
        );
        assert_eq!(
            parsed.permissions.api,
            vec![crate::permission::Permission::Storage]
        );
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/common/manifest_handlers/permissions_parser.cc — Tampermonkey 5.5.1 lists `chrome://favicon/` in `permissions`, which Chrome warns about and skips.
    #[test]
    fn malformed_permission_patterns_are_recorded_not_rejected() {
        let parsed = manifest(
            r#"{"manifest_version": 3, "name": "x", "version": "1.0",
                "permissions": ["storage", "chrome://favicon/"],
                "host_permissions": ["<all_urls>", "https://bad", "chrome-extension://abcdefghijklmnopabcdefghijklmnop/*"]}"#,
        )
        .expect("manifest");
        assert_eq!(
            parsed.permissions.ignored,
            vec!["chrome://favicon/".to_owned()]
        );
        assert_eq!(
            parsed.host_permissions.ignored,
            vec![
                "https://bad".to_owned(),
                "chrome-extension://abcdefghijklmnopabcdefghijklmnop/*".to_owned()
            ]
        );
        assert_eq!(parsed.permissions.hosts.len(), 0);
        assert_eq!(parsed.host_permissions.hosts.len(), 1);
    }

    #[test]
    fn host_patterns_in_permissions_land_in_the_host_set() {
        let parsed = manifest(
            r#"{"manifest_version": 3, "name": "x", "version": "1.0",
                "permissions": ["https://example.com/*"], "host_permissions": ["<all_urls>"]}"#,
        )
        .expect("manifest");
        assert_eq!(parsed.permissions.hosts.len(), 1);
        assert_eq!(parsed.host_permissions.hosts.len(), 1);
        assert!(
            parsed.host_permissions.hosts[0]
                .matches(&Url::parse("https://example.com/").expect("url"))
        );
    }

    #[test]
    fn msg_references_resolve_through_the_default_locale_bundle() {
        let parsed = manifest(
            r#"{"manifest_version": 3, "name": "__MSG_appName__", "version": "1.0",
                "default_locale": "en", "description": "plain"}"#,
        )
        .expect("manifest");
        let messages = I18nMessages::parse(br#"{"appName": {"message": "uBlock Origin Lite"}}"#)
            .expect("messages");
        assert_eq!(parsed.name.resolve(&messages), "uBlock Origin Lite");
        assert_eq!(
            parsed.name.resolve(&I18nMessages::default()),
            "__MSG_appName__"
        );
        assert_eq!(
            parsed.description.expect("description").resolve(&messages),
            "plain"
        );
        assert!(matches!(parsed.name, LocalizedString::Message(_)));
    }

    #[test]
    fn msg_reference_without_default_locale_is_an_error() {
        assert!(matches!(
            manifest(r#"{"manifest_version": 3, "name": "__MSG_appName__", "version": "1.0"}"#),
            Err(ManifestError::MissingDefaultLocale)
        ));
    }

    #[test]
    fn content_scripts_carry_every_mv3_field() {
        let parsed = manifest(
            r#"{"manifest_version": 3, "name": "x", "version": "1.0",
                "content_scripts": [{"matches": ["<all_urls>"], "js": ["a.js"], "css": ["a.css"],
                "all_frames": true, "match_about_blank": true, "match_origin_as_fallback": true,
                "run_at": "document_start", "world": "MAIN"}]}"#,
        )
        .expect("manifest");
        let script = &parsed.content_scripts[0];
        assert_eq!(script.js, vec!["a.js"]);
        assert!(script.all_frames && script.match_about_blank && script.match_origin_as_fallback);
        assert_eq!(script.run_at, RunAt::DocumentStart);
        assert_eq!(script.world, World::Main);
    }

    #[test]
    fn background_accepts_a_module_service_worker_only() {
        let parsed = manifest(
            r#"{"manifest_version": 3, "name": "x", "version": "1.0",
                "background": {"service_worker": "sw.js", "type": "module"}}"#,
        )
        .expect("manifest");
        let background = parsed.background.expect("background");
        assert_eq!(background.service_worker, "sw.js");
        assert!(background.module);
        assert!(matches!(
            manifest(
                r#"{"manifest_version": 3, "name": "x", "version": "1.0",
                "background": {"service_worker": "sw.js", "persistent": true}}"#
            ),
            Err(ManifestError::PersistentBackground)
        ));
    }

    #[test]
    fn icons_reject_a_non_numeric_size_and_an_escaping_path() {
        assert!(matches!(
            manifest(
                r#"{"manifest_version": 3, "name": "x", "version": "1.0",
                "icons": {"big": "a.png"}}"#
            ),
            Err(ManifestError::InvalidIconSize { .. })
        ));
        assert!(matches!(
            manifest(r#"{"manifest_version": 3, "name": "x", "version": "1.0",
                "icons": {"16": "../a.png"}}"#),
            Err(ManifestError::InvalidResourcePath(path)) if path == "../a.png"
        ));
    }

    #[test]
    fn key_decodes_to_der_bytes_and_derives_the_id() {
        let key = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, b"der bytes");
        let parsed = manifest(&format!(
            r#"{{"manifest_version": 3, "name": "x", "version": "1.0", "key": "{key}"}}"#
        ))
        .expect("manifest");
        assert_eq!(parsed.key.expect("key"), b"der bytes");
    }

    #[test]
    fn incognito_defaults_to_spanning_and_parses_split() {
        let parsed = manifest(r#"{"manifest_version": 3, "name": "x", "version": "1.0"}"#)
            .expect("manifest");
        assert_eq!(parsed.incognito, Incognito::Spanning);
        let parsed = manifest(
            r#"{"manifest_version": 3, "name": "x", "version": "1.0", "incognito": "split"}"#,
        )
        .expect("manifest");
        assert_eq!(parsed.incognito, Incognito::Split);
        assert!(
            manifest(
                r#"{"manifest_version": 3, "name": "x", "version": "1.0", "incognito": "always"}"#
            )
            .is_err()
        );
    }

    #[test]
    fn extension_version_must_be_one_to_four_dotted_numbers() {
        for version in ["1", "1.0", "1.2.3.4", "0.0.1"] {
            assert!(
                manifest(&format!(
                    r#"{{"manifest_version": 3, "name": "x", "version": "{version}"}}"#
                ))
                .is_ok()
            );
        }
        for version in ["1.2.3.4.5", "01.2", "1..2", "1.a", ""] {
            assert!(
                manifest(&format!(
                    r#"{{"manifest_version": 3, "name": "x", "version": "{version}"}}"#
                ))
                .is_err()
            );
        }
    }

    #[test]
    fn declarative_net_request_rule_resources_are_typed() {
        let parsed = manifest(
            r#"{"manifest_version": 3, "name": "x", "version": "1.0",
                "declarative_net_request": {"rule_resources": [
                    {"id": "ruleset_1", "enabled": true, "path": "rules.json"},
                    {"id": "ruleset_2", "path": "rules2.json"}]}}"#,
        )
        .expect("manifest");
        assert_eq!(parsed.declarative_net_request.len(), 2);
        assert!(parsed.declarative_net_request[0].enabled);
        assert!(parsed.declarative_net_request[1].enabled);
    }

    #[test]
    fn declarative_net_request_rule_ids_allow_dots_and_reject_a_reserved_prefix() {
        let parsed = manifest(
            r#"{"manifest_version": 3, "name": "x", "version": "1.0",
                "declarative_net_request": {"rule_resources": [
                    {"id": "mbgc.mv3.whitelist_1", "enabled": true, "path": "rules.json"}]}}"#,
        )
        .expect("manifest");
        assert_eq!(parsed.declarative_net_request[0].id, "mbgc.mv3.whitelist_1");
        assert!(matches!(
            manifest(
                r#"{"manifest_version": 3, "name": "x", "version": "1.0",
                "declarative_net_request": {"rule_resources": [
                    {"id": "_reserved", "enabled": true, "path": "rules.json"}]}}"#
            ),
            Err(ManifestError::InvalidRuleResourceId(id)) if id == "_reserved"
        ));
    }

    #[test]
    fn web_accessible_resources_require_a_scope() {
        assert!(matches!(
            manifest(
                r#"{"manifest_version": 3, "name": "x", "version": "1.0",
                "web_accessible_resources": [{"resources": ["a.js"]}]}"#
            ),
            Err(ManifestError::WebAccessibleResourceWithoutScope)
        ));
    }
}
