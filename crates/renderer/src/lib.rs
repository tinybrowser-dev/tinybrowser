use std::sync::Arc;

pub use ::dom::dom;
pub use ::dom::{
    DocumentLoadState, INVALID_BASE_URL, Parsed, ReadyState, RedirectGate, ScheduleState, csp, css,
    documents, dom_string, emulation, html_parse, integrity_verifies, names, parse_html, protocol,
    sniff, xml,
};
mod document;
mod engine;
mod history_url;
mod js;
mod links;
mod locale;
mod messaging;
mod remote;
mod render;
mod storage;
pub(crate) mod task_queue;
#[cfg(test)]
mod test_services;
mod time_zone;
mod timers;
mod window_features;
mod worker;

pub use document::EventOverflow;
pub use engine::{
    DEFAULT_VIEWPORT, Engine, EngineGroup, Override, ScriptInstallTiming, decode_data_url,
    decode_data_url_bounded,
};
pub use history_url::can_have_url_rewritten;
pub use locale::is_structurally_valid_language_tag;
pub use render::RgbaImage;
pub use worker::WorkerHosting;

static BUILTIN_FALLBACK_FONT: &[u8] = include_bytes!("../assets/fallback-sans.woff2");

const FALLBACK_GENERICS: [parley::fontique::GenericFamily; 4] = [
    parley::fontique::GenericFamily::SansSerif,
    parley::fontique::GenericFamily::Serif,
    parley::fontique::GenericFamily::Monospace,
    parley::fontique::GenericFamily::SystemUi,
];

fn install_builtin_fallback(
    font_ctx: &mut parley::FontContext,
) -> Option<parley::fontique::FamilyId> {
    let decoded = crate::js::fonts::decode_font(BUILTIN_FALLBACK_FONT.to_vec());
    if decoded.is_empty() {
        return None;
    }
    let registered = font_ctx
        .collection
        .register_fonts(parley::fontique::Blob::new(Arc::new(decoded)), None);
    let id = registered.first().map(|(id, _)| *id)?;
    for generic in FALLBACK_GENERICS {
        font_ctx
            .collection
            .set_generic_families(generic, std::iter::once(id));
    }
    Some(id)
}

#[derive(Clone)]
pub struct Fonts {
    ctx: parley::FontContext,
    builtin_fallback: Option<parley::fontique::FamilyId>,
}

impl Fonts {
    #[cfg(not(target_os = "linux"))]
    #[must_use]
    pub fn system() -> Self {
        let mut font_ctx = parley::FontContext::default();
        font_ctx.collection.make_shared();
        let builtin_fallback = if font_ctx.collection.family_ids().next().is_none() {
            install_builtin_fallback(&mut font_ctx)
        } else {
            None
        };
        Self {
            ctx: font_ctx,
            builtin_fallback,
        }
    }

    #[cfg(target_os = "linux")]
    #[must_use]
    pub fn system() -> Self {
        LINUX_SYSTEM_FONTS
            .get_or_init(load_linux_system_fonts)
            .0
            .clone()
    }
}

#[cfg(target_os = "linux")]
static LINUX_SYSTEM_FONTS: std::sync::OnceLock<(Fonts, Vec<std::path::PathBuf>)> =
    std::sync::OnceLock::new();

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FontConfig {
    pub config_file: Option<std::path::PathBuf>,
    pub dirs: Option<Vec<std::path::PathBuf>>,
    pub user_dirs: Vec<std::path::PathBuf>,
}

#[cfg(target_os = "linux")]
static FONT_CONFIG: std::sync::OnceLock<FontConfig> = std::sync::OnceLock::new();

#[cfg(target_os = "linux")]
pub fn install_font_config(config: FontConfig) {
    let _ = FONT_CONFIG.set(config);
}

#[cfg(not(target_os = "linux"))]
pub fn install_font_config(_config: FontConfig) {}

#[must_use]
pub fn font_config() -> &'static FontConfig {
    static DEFAULT: FontConfig = FontConfig {
        config_file: None,
        dirs: None,
        user_dirs: Vec::new(),
    };
    #[cfg(target_os = "linux")]
    {
        FONT_CONFIG.get().unwrap_or(&DEFAULT)
    }
    #[cfg(not(target_os = "linux"))]
    {
        &DEFAULT
    }
}

#[must_use]
pub fn preload_system_fonts() -> Vec<std::path::PathBuf> {
    #[cfg(target_os = "linux")]
    {
        LINUX_SYSTEM_FONTS
            .get_or_init(load_linux_system_fonts)
            .1
            .clone()
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = Fonts::system();
        Vec::new()
    }
}

#[cfg(target_os = "linux")]
const LINUX_GENERIC_FAMILIES: [(&str, parley::fontique::GenericFamily, &[&str]); 9] = {
    use parley::fontique::GenericFamily;
    [
        (
            "sans-serif",
            GenericFamily::SansSerif,
            &["DejaVu Sans", "Liberation Sans", "Noto Sans", "FreeSans"],
        ),
        (
            "serif",
            GenericFamily::Serif,
            &[
                "DejaVu Serif",
                "Liberation Serif",
                "Noto Serif",
                "FreeSerif",
            ],
        ),
        (
            "monospace",
            GenericFamily::Monospace,
            &[
                "DejaVu Sans Mono",
                "Liberation Mono",
                "Noto Sans Mono",
                "FreeMono",
            ],
        ),
        (
            "system-ui",
            GenericFamily::SystemUi,
            &["DejaVu Sans", "Liberation Sans", "Noto Sans", "FreeSans"],
        ),
        (
            "cursive",
            GenericFamily::Cursive,
            &["DejaVu Sans", "Liberation Sans", "Noto Sans"],
        ),
        (
            "fantasy",
            GenericFamily::Fantasy,
            &["DejaVu Serif", "Liberation Serif", "Noto Serif"],
        ),
        (
            "emoji",
            GenericFamily::Emoji,
            &[
                "Noto Color Emoji",
                "Twemoji",
                "EmojiOne Color",
                "Noto Emoji",
                "Symbola",
                "DejaVu Sans",
            ],
        ),
        (
            "math",
            GenericFamily::Math,
            &[
                "STIX Two Math",
                "Latin Modern Math",
                "Libertinus Math",
                "Noto Sans Math",
                "DejaVu Math TeX Gyre",
                "Cambria Math",
                "FreeSerif",
                "DejaVu Sans",
            ],
        ),
        (
            "fangsong",
            GenericFamily::FangSong,
            &[
                "Noto Serif CJK SC",
                "Noto Sans CJK SC",
                "WenQuanYi Zen Hei",
                "AR PL UMing CN",
            ],
        ),
    ]
};

#[cfg(target_os = "linux")]
const LINUX_SCRIPT_FALLBACKS: [([u8; 4], &[&str], &[&str]); 10] = [
    (
        *b"Arab",
        &[
            "Noto Sans Arabic",
            "Noto Naskh Arabic",
            "Amiri",
            "DejaVu Sans",
            "FreeSans",
        ],
        &["arabic", "naskh", "unifont"],
    ),
    (
        *b"Hebr",
        &[
            "Noto Sans Hebrew",
            "Noto Serif Hebrew",
            "DejaVu Sans",
            "FreeSans",
        ],
        &["hebrew", "unifont"],
    ),
    (
        *b"Deva",
        &[
            "Noto Sans Devanagari",
            "Noto Serif Devanagari",
            "Lohit Devanagari",
            "FreeSans",
            "DejaVu Sans",
        ],
        &["devanagari", "unifont"],
    ),
    (
        *b"Beng",
        &[
            "Noto Sans Bengali",
            "Noto Serif Bengali",
            "Lohit Bengali",
            "FreeSans",
        ],
        &["bengali", "unifont"],
    ),
    (
        *b"Thai",
        &[
            "Noto Sans Thai",
            "Noto Serif Thai",
            "Loma",
            "Waree",
            "Garuda",
            "FreeSans",
            "DejaVu Sans",
        ],
        &["thai", "unifont"],
    ),
    (
        *b"Tibt",
        &["Noto Serif Tibetan", "Noto Sans Tibetan", "Jomolhari"],
        &["tibetan", "unifont"],
    ),
    (
        *b"Ethi",
        &["Noto Sans Ethiopic", "Abyssinica SIL", "FreeSerif"],
        &["ethiopic", "unifont"],
    ),
    (
        *b"Cyrl",
        &["DejaVu Sans", "Liberation Sans", "Noto Sans", "FreeSans"],
        &["unifont"],
    ),
    (
        *b"Grek",
        &["DejaVu Sans", "Liberation Sans", "Noto Sans", "FreeSans"],
        &["unifont"],
    ),
    (
        *b"Latn",
        &["DejaVu Sans", "Liberation Sans", "Noto Sans", "FreeSans"],
        &["unifont"],
    ),
];

#[cfg(target_os = "linux")]
const LINUX_CJK_SIMPLIFIED: (&[&str], &[&str]) = (
    &[
        "Noto Sans CJK SC",
        "Noto Serif CJK SC",
        "Source Han Sans SC",
        "Source Han Serif SC",
        "WenQuanYi Zen Hei",
        "WenQuanYi Micro Hei",
        "Droid Sans Fallback",
        "Noto Sans CJK JP",
        "Noto Sans CJK TC",
        "Noto Sans CJK KR",
    ],
    &["cjk sc", "han sans sc", "wqy", "cjk", "unifont"],
);

#[cfg(target_os = "linux")]
const LINUX_CJK_TRADITIONAL: (&[&str], &[&str]) = (
    &[
        "Noto Sans CJK TC",
        "Noto Serif CJK TC",
        "Source Han Sans TC",
        "Noto Sans CJK HK",
        "Noto Sans CJK SC",
        "Droid Sans Fallback",
    ],
    &["cjk tc", "cjk hk", "cjk", "unifont"],
);

#[cfg(target_os = "linux")]
const LINUX_CJK_HONG_KONG: (&[&str], &[&str]) = (
    &[
        "Noto Sans CJK HK",
        "Noto Serif CJK HK",
        "Noto Sans CJK TC",
        "Noto Sans CJK SC",
        "Droid Sans Fallback",
    ],
    &["cjk hk", "cjk tc", "cjk", "unifont"],
);

#[cfg(target_os = "linux")]
const LINUX_CJK_JAPANESE: (&[&str], &[&str]) = (
    &[
        "Noto Sans CJK JP",
        "Noto Serif CJK JP",
        "Source Han Sans JP",
        "IPAGothic",
        "IPAexGothic",
        "VL Gothic",
        "TakaoPGothic",
        "Noto Sans CJK SC",
        "Droid Sans Fallback",
    ],
    &["cjk jp", "han sans jp", "ipa", "cjk", "unifont"],
);

#[cfg(target_os = "linux")]
const LINUX_CJK_KOREAN: (&[&str], &[&str]) = (
    &[
        "Noto Sans CJK KR",
        "Noto Serif CJK KR",
        "Source Han Sans KR",
        "NanumGothic",
        "UnDotum",
        "Baekmuk Gulim",
        "Noto Sans CJK SC",
        "Droid Sans Fallback",
    ],
    &["cjk kr", "han sans kr", "nanum", "hangul", "cjk", "unifont"],
);

#[cfg(target_os = "linux")]
const LINUX_COMMON_FALLBACKS: (&[&str], &[&str]) = (
    &[
        "DejaVu Sans",
        "Noto Sans",
        "Noto Sans Symbols",
        "Noto Sans Symbols 2",
        "Noto Sans Math",
        "STIX Two Math",
        "Latin Modern Math",
        "Libertinus Math",
        "DejaVu Math TeX Gyre",
        "Noto Color Emoji",
        "Noto Emoji",
        "Symbola",
        "FreeSerif",
        "FreeSans",
    ],
    &["symbol", "math", "emoji", "unifont"],
);

#[cfg(target_os = "linux")]
fn apply_linux_generic_families(
    font_ctx: &mut parley::FontContext,
    aliases: &[fontconfig_parser::Alias],
    first_family: Option<parley::fontique::FamilyId>,
) {
    for (name, generic, fallbacks) in LINUX_GENERIC_FAMILIES {
        let mut ids = Vec::new();
        for alias in aliases {
            if alias.alias.eq_ignore_ascii_case(name) {
                for candidate in alias
                    .prefer
                    .iter()
                    .chain(alias.accept.iter())
                    .chain(alias.default.iter())
                {
                    if let Some(id) = font_ctx.collection.family_id(candidate)
                        && !ids.contains(&id)
                    {
                        ids.push(id);
                    }
                }
            }
        }
        for candidate in fallbacks {
            if let Some(id) = font_ctx.collection.family_id(candidate)
                && !ids.contains(&id)
            {
                ids.push(id);
            }
        }
        if ids.is_empty()
            && let Some(id) = first_family
        {
            ids.push(id);
        }
        if !ids.is_empty() {
            font_ctx
                .collection
                .set_generic_families(generic, ids.into_iter());
        }
    }
}

#[cfg(target_os = "linux")]
fn collect_matching_families(
    font_ctx: &mut parley::FontContext,
    installed: &[(parley::fontique::FamilyId, String)],
    exact: &[&str],
    substrings: &[&str],
) -> Vec<parley::fontique::FamilyId> {
    let mut ids = Vec::new();
    for name in exact {
        if let Some(id) = font_ctx.collection.family_id(name)
            && !ids.contains(&id)
        {
            ids.push(id);
        }
    }
    for needle in substrings {
        let needle_lower = needle.to_ascii_lowercase();
        for (id, family) in installed {
            if family.to_ascii_lowercase().contains(&needle_lower) && !ids.contains(id) {
                ids.push(*id);
            }
        }
    }
    ids
}

#[cfg(target_os = "linux")]
fn set_fallback_if_nonempty(
    font_ctx: &mut parley::FontContext,
    key: parley::fontique::FallbackKey,
    ids: &[parley::fontique::FamilyId],
) {
    if !ids.is_empty() {
        font_ctx.collection.set_fallbacks(key, ids.iter().copied());
    }
}

#[cfg(target_os = "linux")]
fn apply_linux_cjk_fallbacks(
    font_ctx: &mut parley::FontContext,
    installed: &[(parley::fontique::FamilyId, String)],
) {
    use parley::fontique::{FallbackKey, Script};

    let simplified = collect_matching_families(
        font_ctx,
        installed,
        LINUX_CJK_SIMPLIFIED.0,
        LINUX_CJK_SIMPLIFIED.1,
    );
    let traditional = collect_matching_families(
        font_ctx,
        installed,
        LINUX_CJK_TRADITIONAL.0,
        LINUX_CJK_TRADITIONAL.1,
    );
    let hong_kong = collect_matching_families(
        font_ctx,
        installed,
        LINUX_CJK_HONG_KONG.0,
        LINUX_CJK_HONG_KONG.1,
    );
    let japanese = collect_matching_families(
        font_ctx,
        installed,
        LINUX_CJK_JAPANESE.0,
        LINUX_CJK_JAPANESE.1,
    );
    let korean =
        collect_matching_families(font_ctx, installed, LINUX_CJK_KOREAN.0, LINUX_CJK_KOREAN.1);

    let hani = Script::from_bytes(*b"Hani");
    for (key, ids) in [
        (FallbackKey::new(hani, None), simplified.as_slice()),
        (FallbackKey::from((hani, "zh-TW")), traditional.as_slice()),
        (FallbackKey::from((hani, "zh-HK")), hong_kong.as_slice()),
        (FallbackKey::from((hani, "zh-MO")), hong_kong.as_slice()),
        (FallbackKey::from((hani, "zh-SG")), simplified.as_slice()),
        (FallbackKey::from((hani, "ja")), japanese.as_slice()),
        (FallbackKey::from((hani, "ko")), korean.as_slice()),
        (
            FallbackKey::new(Script::from_bytes(*b"Hira"), None),
            japanese.as_slice(),
        ),
        (
            FallbackKey::new(Script::from_bytes(*b"Kana"), None),
            japanese.as_slice(),
        ),
        (
            FallbackKey::new(Script::from_bytes(*b"Hang"), None),
            korean.as_slice(),
        ),
    ] {
        set_fallback_if_nonempty(font_ctx, key, ids);
    }
}

#[cfg(target_os = "linux")]
fn apply_linux_script_fallbacks(
    font_ctx: &mut parley::FontContext,
    aliases: &[fontconfig_parser::Alias],
) {
    use parley::fontique::{FallbackKey, Script};

    let installed: Vec<(parley::fontique::FamilyId, String)> = font_ctx
        .collection
        .family_ids()
        .collect::<Vec<_>>()
        .into_iter()
        .filter_map(|id| Some((id, font_ctx.collection.family_name(id)?.to_owned())))
        .collect();

    let mut alias_families = Vec::new();
    for alias in aliases {
        if alias.alias.eq_ignore_ascii_case("sans-serif")
            || alias.alias.eq_ignore_ascii_case("serif")
        {
            for candidate in alias
                .prefer
                .iter()
                .chain(alias.accept.iter())
                .chain(alias.default.iter())
            {
                if let Some(id) = font_ctx.collection.family_id(candidate)
                    && !alias_families.contains(&id)
                {
                    alias_families.push(id);
                }
            }
        }
    }

    apply_linux_cjk_fallbacks(font_ctx, &installed);

    for (tag, exact, substrings) in LINUX_SCRIPT_FALLBACKS {
        let mut ids = collect_matching_families(font_ctx, &installed, exact, substrings);
        for id in &alias_families {
            if !ids.contains(id) {
                ids.push(*id);
            }
        }
        set_fallback_if_nonempty(
            font_ctx,
            FallbackKey::new(Script::from_bytes(tag), None),
            &ids,
        );
    }

    let mut common = collect_matching_families(
        font_ctx,
        &installed,
        LINUX_COMMON_FALLBACKS.0,
        LINUX_COMMON_FALLBACKS.1,
    );
    for id in &alias_families {
        if !common.contains(id) {
            common.push(*id);
        }
    }
    for tag in [*b"Zyyy", *b"Zinh"] {
        set_fallback_if_nonempty(
            font_ctx,
            FallbackKey::new(Script::from_bytes(tag), None),
            &common,
        );
    }
}

#[cfg(target_os = "linux")]
fn discover_linux_fonts() -> (Vec<std::path::PathBuf>, Vec<fontconfig_parser::Alias>) {
    use std::collections::HashSet;
    use std::path::PathBuf;

    let config = font_config();
    let mut fontconfig = fontconfig_parser::FontConfig::default();
    let config_path = config
        .config_file
        .clone()
        .unwrap_or_else(|| PathBuf::from("/etc/fonts/fonts.conf"));
    let _ = fontconfig.merge_config(&config_path);

    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(provided) = &config.dirs {
        dirs.extend(provided.iter().cloned());
    } else {
        dirs.extend(fontconfig.dirs.into_iter().map(|dir| dir.path));
        dirs.push(PathBuf::from("/usr/share/fonts"));
        dirs.push(PathBuf::from("/usr/local/share/fonts"));
        dirs.extend(config.user_dirs.iter().cloned());
    }

    let mut seen_dirs = HashSet::new();
    let mut unique_dirs = Vec::new();
    for dir in dirs {
        if let Ok(canonical) = std::fs::canonicalize(&dir)
            && seen_dirs.insert(canonical.clone())
        {
            unique_dirs.push(canonical);
        }
    }
    (unique_dirs, fontconfig.aliases)
}

#[cfg(target_os = "linux")]
fn load_linux_system_fonts() -> (Fonts, Vec<std::path::PathBuf>) {
    let (unique_dirs, aliases) = discover_linux_fonts();
    let mut font_ctx = parley::FontContext::default();
    font_ctx.collection.make_shared();
    font_ctx.collection.load_fonts_from_paths(&unique_dirs);
    let first_family = font_ctx.collection.family_ids().next();
    let builtin_fallback = if first_family.is_none() {
        install_builtin_fallback(&mut font_ctx)
    } else {
        apply_linux_generic_families(&mut font_ctx, &aliases, first_family);
        apply_linux_script_fallbacks(&mut font_ctx, &aliases);
        None
    };
    (
        Fonts {
            ctx: font_ctx,
            builtin_fallback,
        },
        unique_dirs,
    )
}

impl Fonts {
    pub(crate) fn font_context(&self) -> parley::FontContext {
        self.ctx.clone()
    }

    pub(crate) fn into_font_context(self) -> parley::FontContext {
        self.ctx
    }

    #[must_use]
    pub fn has_families(&mut self) -> bool {
        self.ctx
            .collection
            .family_ids()
            .any(|id| Some(id) != self.builtin_fallback)
    }

    pub fn register_font(&mut self, data: Arc<dyn AsRef<[u8]> + Send + Sync>) -> usize {
        self.ctx
            .collection
            .register_fonts(parley::fontique::Blob::new(data), None)
            .len()
    }

    pub fn register_fallback_font(&mut self, data: Vec<u8>) -> usize {
        use parley::fontique::Blob;

        let decoded = crate::js::fonts::decode_font(data);
        if decoded.is_empty() {
            return 0;
        }
        let registered = self
            .ctx
            .collection
            .register_fonts(Blob::new(Arc::new(decoded)), None);
        let families: Vec<_> = registered.iter().map(|(id, _)| *id).collect();
        if !families.is_empty() {
            for generic in FALLBACK_GENERICS {
                if let Some(builtin) = self.builtin_fallback {
                    let mut ordered: Vec<_> = self
                        .ctx
                        .collection
                        .generic_families(generic)
                        .filter(|&id| id != builtin)
                        .collect();
                    for &id in &families {
                        if !ordered.contains(&id) {
                            ordered.push(id);
                        }
                    }
                    ordered.push(builtin);
                    self.ctx
                        .collection
                        .set_generic_families(generic, ordered.into_iter());
                } else {
                    self.ctx
                        .collection
                        .append_generic_families(generic, families.iter().copied());
                }
            }
        }
        families.len()
    }
}

pub use extensions::{
    ActionApiCall, ActionColor, ActionIcon, ActionIconPath, Alarm, AlarmCreateInfo, AlarmsApiCall,
    AlarmsApiEvent, ApiResultEvent, CommandInfo, CommandsApiCall, CommandsApiEvent,
    ContentScriptInjection, ContentScriptRequest, CookieGetAllDetails, CookieGetDetails,
    CookiePartitionKey, CookieRemoveDetails, CookieSetDetails, CookiesApiCall, CssInjection,
    Debuggee, DebuggerApiCall, DebuggerSession, DeclarativeNetRequestApiCall,
    ExtensionActionOptions, ExtensionApiCall, ExtensionApiEvent, ExtensionApiReply,
    ExtensionContext, ExtensionNamespaceApiCall, GetFrameDetails, I18nApiCall, ImageFormat,
    InjectionTarget, InstallReason, InstalledDetails, MessageSender, Method, NotificationOptions,
    NotificationsApiCall, OffscreenApiCall, PermissionsApiCall, PermissionsApiEvent,
    PermissionsSet, RegexOptions, RegisteredContentScript, RegisteredUserScript, ResourceType,
    RunAt, RuntimeApiCall, RuntimeApiEvent, ScriptInjection, ScriptingApiCall, StorageAccessLevel,
    StorageApiCall, StorageApiEvent, StorageAreaName, StorageQuery, StorageValueChange,
    StructuredValue, StyleOrigin, Tab, TabActionCountUpdate, TabChangeInfo, TabCreateProperties,
    TabGroupColor, TabGroupCreateProperties, TabGroupMove, TabGroupOptions, TabGroupQuery,
    TabGroupUpdate, TabGroupsApiCall, TabMessageOptions, TabMoveProperties, TabQuery, TabStatus,
    TabUpdateProperties, TabsApiCall, TabsApiEvent, TestApiCall, TestApiEvent, TestMatchRequest,
    UpdateRuleOptions, UpdateRulesetOptions, UpdateStaticRulesOptions, UserScriptInjection,
    UserScriptSource, UserScriptWorld, UserScriptsApiCall, WakeableEvent, WebNavigationApiCall,
    Window, WindowCreateData, WindowState, WindowType, WindowUpdateInfo, WindowsApiCall, World,
    WorldProperties,
};
pub use js::{Stop, TURN_SCRIPT_BUDGET};
pub use protocol::{
    AxNode, AxProperty, AxPropertyValue, AxTreeOptions, BlobRecord, BodyDelivery, BrowserEvent,
    BrowserServices, BrowsingContextHost, ConsoleLevel, ContextName, CorsMode, CorsRequest,
    DeviceScaleFactor, DialCancellation, DialCompletion, DialFailure, DialKind, DialOutcome,
    DialRequest, DomBoxModel, DomNode, DomNodeState, DomRect, DomRemoteNode, DomReply, DomRequest,
    DomStyleSheet, DownloadRequest, Emulation, EntryId, ExtensionHost, FiniteF64,
    ForcedColorsTheme, FrameId, FrameKind, GeolocationCoordinates, GeolocationEmulation,
    HistoryHandling, HistorySnapshot, HistoryUpdateKind, HttpHead, LocalWindowInit,
    LocalWindowScripts, MAX_HISTORY_STATE_BYTES, MAX_HISTORY_URL_BYTES, MAX_RESPONSE_BODY_BYTES,
    MediaFeature, MediaFeatureValue, MediaKeyword, MediaMatch, MessagingHost, Mount, NameChange,
    NavigationPayload, NavigationSource, NetworkHost, NoExtensionHost, OpenedWindow, OpenerPolicy,
    OrientationType, PolicyContainer, PostedMessage, PromptKind, PromptOutcome, ReferrerRequest,
    RendererEvent, RequestCache, RequestInitiator, RequestPolicy, ResourceLimit, ResponseBody,
    ResponseHead, ResponseSource, STORAGE_QUOTA_BYTES, SandboxFlags, ScreenOrientation,
    ScreencastFormat, ScreencastFrame, ScreencastMetadata, ScreencastOptions, ScreenshotClip,
    ScreenshotFormat, ScreenshotRequest, ScriptCookie, ScriptFailure, ScriptSource,
    SerializedOrigin, ServiceWorkerClient, ServiceWorkerHost, ServiceWorkerOutcome, StackFrame,
    StorageChange, StorageError, StorageHost, StorageKey, StorageKind, StreamId, TabError,
    TabState, TargetName, TargetOrigin, TimeZone, TimerId, UnloadCheck, Viewport, WebSocketEvent,
    WebSocketId, WebSocketOpenRequest, WebSocketPayload, WebSocketTarget, WindowId, WorkerStart,
};
pub use remote::RemoteValue;
pub use storage::PendingStorageEvent;

#[cfg(test)]
mod shared_font_tests {
    use super::{FALLBACK_GENERICS, Fonts, install_builtin_fallback};
    use std::sync::Arc;

    static REGISTERED: &[u8] = include_bytes!("../testdata/tiny.ttf");
    static FALLBACK: &[u8] = include_bytes!("../testdata/tiny-fallback.ttf");

    fn empty_fonts_with_builtin_fallback() -> Fonts {
        let mut font_ctx = parley::FontContext {
            collection: parley::fontique::Collection::new(parley::fontique::CollectionOptions {
                shared: true,
                system_fonts: false,
            }),
            source_cache: parley::fontique::SourceCache::default(),
        };
        let builtin_fallback = install_builtin_fallback(&mut font_ctx);
        Fonts {
            ctx: font_ctx,
            builtin_fallback,
        }
    }

    #[test]
    fn a_clone_sees_fonts_registered_after_system() {
        let mut fonts = Fonts::system();
        let mut clone = fonts.clone();
        assert!(
            clone
                .ctx
                .collection
                .family_by_name("Tinybrowser Test")
                .is_none(),
            "the fixture family starts unregistered"
        );
        let data: Arc<dyn AsRef<[u8]> + Send + Sync> = Arc::new(REGISTERED);
        assert_eq!(fonts.register_font(data), 1);
        assert!(
            clone
                .ctx
                .collection
                .family_by_name("Tinybrowser Test")
                .is_some()
        );
        assert!(clone.has_families());
    }

    #[test]
    fn a_clone_sees_fallback_fonts_registered_after_system() {
        let mut fonts = Fonts::system();
        let mut clone = fonts.clone();
        assert!(
            clone
                .ctx
                .collection
                .family_by_name("Tinybrowser Fallback")
                .is_none(),
            "the fixture family starts unregistered"
        );
        assert_eq!(fonts.register_fallback_font(FALLBACK.to_vec()), 1);
        assert!(
            clone
                .ctx
                .collection
                .family_by_name("Tinybrowser Fallback")
                .is_some()
        );
    }

    #[test]
    fn builtin_fallback_yields_priority_to_user_registered_fonts() {
        let mut fonts = empty_fonts_with_builtin_fallback();
        let mut clone = fonts.clone();
        let builtin_id = fonts
            .builtin_fallback
            .expect("embedded fallback font decodes");
        assert!(!fonts.has_families());
        assert_eq!(
            fonts.ctx.collection.family_name(builtin_id),
            Some("TinyBrowser Sans")
        );
        for generic in FALLBACK_GENERICS {
            let list: Vec<_> = clone.ctx.collection.generic_families(generic).collect();
            assert_eq!(list, vec![builtin_id]);
        }

        assert_eq!(fonts.register_fallback_font(FALLBACK.to_vec()), 1);
        assert!(clone.has_families());
        let user_id = clone
            .ctx
            .collection
            .family_id("Tinybrowser Fallback")
            .expect("user fallback family registered");
        for generic in FALLBACK_GENERICS {
            let list: Vec<_> = clone.ctx.collection.generic_families(generic).collect();
            assert_eq!(list, vec![user_id, builtin_id]);
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    #[test]
    fn linux_system_fonts_configure_script_fallbacks() {
        let mut fonts = super::Fonts::system();
        let installed: Vec<(parley::fontique::FamilyId, String)> = fonts
            .ctx
            .collection
            .family_ids()
            .collect::<Vec<_>>()
            .into_iter()
            .filter_map(|id| Some((id, fonts.ctx.collection.family_name(id)?.to_owned())))
            .collect();
        if installed.is_empty() {
            return;
        }
        let has_cjk = installed.iter().any(|(_, name)| {
            let name = name.to_ascii_lowercase();
            name.contains("cjk") || name.contains("han") || name.contains("wqy")
        });
        if has_cjk {
            let has_hani = fonts
                .ctx
                .collection
                .fallback_families(parley::fontique::FallbackKey::new(
                    parley::fontique::Script::from_bytes(*b"Hani"),
                    None,
                ))
                .next()
                .is_some();
            assert!(has_hani, "Linux font loader must configure Hani fallbacks");
        }
        let has_common_source = installed.iter().any(|(_, name)| {
            super::LINUX_COMMON_FALLBACKS
                .0
                .iter()
                .any(|candidate| name.eq_ignore_ascii_case(candidate))
        });
        if has_common_source {
            let has_common = fonts
                .ctx
                .collection
                .fallback_families(parley::fontique::FallbackKey::new(
                    parley::fontique::Script::from_bytes(*b"Zyyy"),
                    None,
                ))
                .next()
                .is_some();
            assert!(
                has_common,
                "Linux font loader must configure Common (Zyyy) fallbacks"
            );
        }
    }
}
