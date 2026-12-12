use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::api::StructuredValue;
use crate::manifest::{RunAt, World};

// https://developer.chrome.com/docs/extensions/reference/api/scripting
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ScriptingApiCall {
    ExecuteScript(ScriptInjection),
    InsertCss(CssInjection),
    RemoveCss(CssInjection),
    RegisterContentScripts {
        scripts: Vec<RegisteredContentScript>,
    },
    GetRegisteredContentScripts {
        ids: Option<Vec<String>>,
    },
    UpdateContentScripts {
        scripts: Vec<RegisteredContentScript>,
    },
    UnregisterContentScripts {
        ids: Option<Vec<String>>,
    },
}

// https://developer.chrome.com/docs/extensions/reference/api/scripting#type-InjectionTarget
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InjectionTarget {
    pub tab_id: i64,
    pub all_frames: bool,
    pub frame_ids: Option<Vec<i64>>,
    pub document_ids: Option<Vec<String>>,
}

// https://developer.chrome.com/docs/extensions/reference/api/scripting#type-ScriptInjection
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ScriptInjection {
    pub target: InjectionTarget,
    pub files: Option<Vec<String>>,
    // https://developer.chrome.com/docs/extensions/reference/api/scripting#type-ScriptInjection — `func` is the current name and `function` the deprecated alias; both are the function's source text, which the renderer serialized.
    pub func: Option<String>,
    pub function: Option<String>,
    pub args: Option<Vec<StructuredValue>>,
    pub world: World,
    pub inject_immediately: bool,
}

// https://developer.chrome.com/docs/extensions/reference/api/scripting#type-CSSInjection
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CssInjection {
    pub target: InjectionTarget,
    pub css: Option<String>,
    pub files: Option<Vec<String>>,
    pub origin: StyleOrigin,
}

// https://developer.chrome.com/docs/extensions/reference/api/scripting#type-StyleOrigin
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum StyleOrigin {
    Author,
    User,
}

impl StyleOrigin {
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Author => "AUTHOR",
            Self::User => "USER",
        }
    }
}

// https://developer.chrome.com/docs/extensions/reference/api/scripting#type-RegisteredContentScript
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RegisteredContentScript {
    pub id: String,
    pub matches: Option<Vec<String>>,
    pub exclude_matches: Option<Vec<String>>,
    pub include_globs: Option<Vec<String>>,
    pub exclude_globs: Option<Vec<String>>,
    pub js: Option<Vec<String>>,
    pub css: Option<Vec<String>>,
    pub all_frames: Option<bool>,
    pub match_origin_as_fallback: Option<bool>,
    pub run_at: Option<RunAt>,
    pub world: Option<World>,
    pub persist_across_sessions: Option<bool>,
}

impl RegisteredContentScript {
    // https://developer.chrome.com/docs/extensions/reference/api/scripting#method-getRegisteredContentScripts
    #[must_use]
    pub fn to_structured(&self) -> StructuredValue {
        let mut object = BTreeMap::new();
        object.insert("id".to_owned(), self.id.as_str().into());
        let matches = self.matches.clone().unwrap_or_default();
        object.insert("matches".to_owned(), StructuredValue::from(matches));
        let exclude_matches = self.exclude_matches.clone().unwrap_or_default();
        if !exclude_matches.is_empty() {
            object.insert(
                "excludeMatches".to_owned(),
                StructuredValue::from(exclude_matches),
            );
        }
        let include_globs = self.include_globs.clone().unwrap_or_default();
        if !include_globs.is_empty() {
            object.insert(
                "includeGlobs".to_owned(),
                StructuredValue::from(include_globs),
            );
        }
        let exclude_globs = self.exclude_globs.clone().unwrap_or_default();
        if !exclude_globs.is_empty() {
            object.insert(
                "excludeGlobs".to_owned(),
                StructuredValue::from(exclude_globs),
            );
        }
        let js = self.js.clone().unwrap_or_default();
        if !js.is_empty() {
            object.insert("js".to_owned(), StructuredValue::from(js));
        }
        let css = self.css.clone().unwrap_or_default();
        if !css.is_empty() {
            object.insert("css".to_owned(), StructuredValue::from(css));
        }
        object.insert(
            "allFrames".to_owned(),
            self.all_frames.unwrap_or(false).into(),
        );
        object.insert(
            "matchOriginAsFallback".to_owned(),
            self.match_origin_as_fallback.unwrap_or(false).into(),
        );
        object.insert(
            "runAt".to_owned(),
            run_at_name(self.run_at.unwrap_or(RunAt::DocumentIdle)).into(),
        );
        object.insert(
            "world".to_owned(),
            world_name(self.world.unwrap_or(World::Isolated)).into(),
        );
        object.insert(
            "persistAcrossSessions".to_owned(),
            self.persist_across_sessions.unwrap_or(true).into(),
        );
        StructuredValue::Object(object)
    }
}

// https://developer.chrome.com/docs/extensions/reference/api/userScripts
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum UserScriptsApiCall {
    Register { scripts: Vec<RegisteredUserScript> },
    GetScripts { ids: Option<Vec<String>> },
    Unregister { ids: Option<Vec<String>> },
    Update { scripts: Vec<RegisteredUserScript> },
    ConfigureWorld { properties: WorldProperties },
    GetWorldConfigurations,
    ResetWorldConfiguration { world_id: Option<String> },
    Execute(UserScriptInjection),
}

// https://developer.chrome.com/docs/extensions/reference/api/userScripts#type-ScriptSource
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserScriptSource {
    pub code: Option<String>,
    pub file: Option<String>,
}

// https://developer.chrome.com/docs/extensions/reference/api/userScripts#type-ExecutionWorld
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum UserScriptWorld {
    Main,
    UserScript,
}

impl UserScriptWorld {
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Main => "MAIN",
            Self::UserScript => "USER_SCRIPT",
        }
    }
}

// https://developer.chrome.com/docs/extensions/reference/api/userScripts#type-RegisteredUserScript
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RegisteredUserScript {
    pub id: String,
    pub matches: Option<Vec<String>>,
    pub exclude_matches: Option<Vec<String>>,
    pub include_globs: Option<Vec<String>>,
    pub exclude_globs: Option<Vec<String>>,
    pub js: Option<Vec<UserScriptSource>>,
    pub css: Option<Vec<String>>,
    pub all_frames: Option<bool>,
    pub match_origin_as_fallback: Option<bool>,
    pub run_at: Option<RunAt>,
    pub world: Option<UserScriptWorld>,
    pub world_id: Option<String>,
}

impl RegisteredUserScript {
    // https://developer.chrome.com/docs/extensions/reference/api/userScripts#method-getScripts
    #[must_use]
    pub fn to_structured(&self) -> StructuredValue {
        let mut object = BTreeMap::new();
        object.insert("id".to_owned(), self.id.as_str().into());
        let matches = self.matches.clone().unwrap_or_default();
        object.insert("matches".to_owned(), StructuredValue::from(matches));
        let exclude_matches = self.exclude_matches.clone().unwrap_or_default();
        if !exclude_matches.is_empty() {
            object.insert(
                "excludeMatches".to_owned(),
                StructuredValue::from(exclude_matches),
            );
        }
        let include_globs = self.include_globs.clone().unwrap_or_default();
        if !include_globs.is_empty() {
            object.insert(
                "includeGlobs".to_owned(),
                StructuredValue::from(include_globs),
            );
        }
        let exclude_globs = self.exclude_globs.clone().unwrap_or_default();
        if !exclude_globs.is_empty() {
            object.insert(
                "excludeGlobs".to_owned(),
                StructuredValue::from(exclude_globs),
            );
        }
        let js = self.js.clone().unwrap_or_default();
        if !js.is_empty() {
            object.insert(
                "js".to_owned(),
                StructuredValue::Array(js.iter().map(UserScriptSource::to_structured).collect()),
            );
        }
        let css = self.css.clone().unwrap_or_default();
        if !css.is_empty() {
            object.insert("css".to_owned(), StructuredValue::from(css));
        }
        object.insert(
            "allFrames".to_owned(),
            self.all_frames.unwrap_or(false).into(),
        );
        object.insert(
            "runAt".to_owned(),
            run_at_name(self.run_at.unwrap_or(RunAt::DocumentIdle)).into(),
        );
        object.insert(
            "world".to_owned(),
            self.world
                .unwrap_or(UserScriptWorld::UserScript)
                .name()
                .into(),
        );
        if let Some(world_id) = &self.world_id {
            object.insert("worldId".to_owned(), world_id.as_str().into());
        }
        if self.match_origin_as_fallback.unwrap_or(false) {
            object.insert("matchOriginAsFallback".to_owned(), true.into());
        }
        StructuredValue::Object(object)
    }
}

impl UserScriptSource {
    #[must_use]
    pub fn to_structured(&self) -> StructuredValue {
        let mut object = BTreeMap::new();
        if let Some(code) = &self.code {
            object.insert("code".to_owned(), code.as_str().into());
        }
        if let Some(file) = &self.file {
            object.insert("file".to_owned(), file.as_str().into());
        }
        StructuredValue::Object(object)
    }
}

// https://developer.chrome.com/docs/extensions/reference/api/userScripts#type-UserScriptInjection
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UserScriptInjection {
    pub target: InjectionTarget,
    pub js: Vec<UserScriptSource>,
    pub world_id: Option<String>,
}

// https://developer.chrome.com/docs/extensions/reference/api/userScripts#type-WorldProperties
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorldProperties {
    pub csp: Option<String>,
    pub messaging: bool,
    // https://developer.chrome.com/docs/extensions/reference/api/userScripts — an absent or empty `worldId` names the default user script world.
    pub world_id: Option<String>,
}

impl WorldProperties {
    #[must_use]
    pub fn to_structured(&self) -> StructuredValue {
        let mut object = BTreeMap::new();
        if let Some(csp) = &self.csp {
            object.insert("csp".to_owned(), csp.as_str().into());
        }
        object.insert("messaging".to_owned(), self.messaging.into());
        if let Some(world_id) = &self.world_id {
            object.insert("worldId".to_owned(), world_id.as_str().into());
        }
        StructuredValue::Object(object)
    }
}

// https://developer.chrome.com/docs/extensions/reference/api/scripting#type-InjectionResult
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct InjectionResult {
    pub document_id: String,
    pub frame_id: u64,
    pub result: Option<StructuredValue>,
    pub error: Option<String>,
}

impl InjectionResult {
    #[must_use]
    pub fn to_structured(&self) -> StructuredValue {
        let mut object = BTreeMap::new();
        object.insert("documentId".to_owned(), self.document_id.as_str().into());
        object.insert("frameId".to_owned(), self.frame_id.into());
        match (&self.result, &self.error) {
            (_, Some(error)) => {
                object.insert("error".to_owned(), error.as_str().into());
            }
            (Some(result), None) => {
                object.insert("result".to_owned(), result.clone());
            }
            (None, None) => {}
        }
        StructuredValue::Object(object)
    }
}

// https://developer.chrome.com/docs/extensions/reference/api/offscreen
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum OffscreenApiCall {
    CreateDocument {
        url: String,
        reasons: Vec<String>,
        justification: String,
    },
    CloseDocument,
    HasDocument,
}

// https://developer.chrome.com/docs/extensions/reference/api/scripting#method-getRegisteredContentScripts — both registries answer a filter and share the identifier rules.
pub trait RegisteredScript {
    fn id(&self) -> &str;
}

impl RegisteredScript for RegisteredContentScript {
    fn id(&self) -> &str {
        &self.id
    }
}

impl RegisteredScript for RegisteredUserScript {
    fn id(&self) -> &str {
        &self.id
    }
}

#[must_use]
pub fn filter_scripts<T: RegisteredScript + Clone>(
    scripts: Vec<T>,
    ids: Option<&[String]>,
) -> Vec<T> {
    match ids {
        Some(ids) => scripts
            .into_iter()
            .filter(|script| ids.iter().any(|id| id == script.id()))
            .collect(),
        None => scripts,
    }
}

// https://developer.chrome.com/docs/extensions/reference/api/userScripts#type-ExecutionWorld — a user script world is named after the extension and the configured world id.
#[must_use]
pub fn user_script_world_name(extension_name: &str, world_id: Option<&str>) -> String {
    match world_id {
        Some(world_id) => format!("{extension_name} (user script: {world_id})"),
        None => format!("{extension_name} (user script)"),
    }
}

#[must_use]
pub fn run_at_name(run_at: RunAt) -> &'static str {
    match run_at {
        RunAt::DocumentStart => "document_start",
        RunAt::DocumentEnd => "document_end",
        RunAt::DocumentIdle => "document_idle",
    }
}

#[must_use]
pub fn world_name(world: World) -> &'static str {
    match world {
        World::Isolated => "ISOLATED",
        World::Main => "MAIN",
        World::UserScript => "USER_SCRIPT",
    }
}
