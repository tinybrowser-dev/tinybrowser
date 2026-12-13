// https://w3c.github.io/webdriver-bidi/#module-emulation

use std::sync::Arc;

use browser::{
    BrowserHandle, EmulationUpdate, FrameId, LanguageTag, MediaFeature, MediaFeatureValue,
    Override, TabHandle, Target, UserAgent, UserContextId, ValidIdentity,
};
use serde_json::{Value, json};

use crate::bidi::BidiState;
use crate::bidi::browsing_context::resolve_context;
use crate::bidi::protocol::{BidiError, BidiResult, require_object};

pub(crate) enum Targets {
    Contexts(Vec<TabHandle>),
    UserContexts(Vec<UserContextId>),
}

// https://w3c.github.io/webdriver-bidi/#store-webdriver-configuration
async fn resolve_targets(
    state: &Arc<BidiState>,
    map: &serde_json::Map<String, Value>,
) -> Result<Targets, BidiError> {
    resolve_configuration_targets(state, map)
        .await?
        .ok_or_else(|| BidiError::invalid_argument("contexts or userContexts is required"))
}

// https://w3c.github.io/webdriver-bidi/#store-webdriver-configuration
pub(crate) async fn resolve_configuration_targets(
    state: &Arc<BidiState>,
    map: &serde_json::Map<String, Value>,
) -> Result<Option<Targets>, BidiError> {
    let has_ctx = map.contains_key("contexts");
    let has_uc = map.contains_key("userContexts");
    if has_ctx && has_uc {
        return Err(BidiError::invalid_argument(
            "cannot specify both contexts and userContexts",
        ));
    }
    if let Some(val) = map.get("contexts") {
        let Some(arr) = val.as_array() else {
            return Err(BidiError::invalid_argument("contexts must be an array"));
        };
        if arr.is_empty() {
            return Err(BidiError::invalid_argument("contexts must not be empty"));
        }
        let mut tabs = Vec::with_capacity(arr.len());
        for item in arr {
            let Some(raw) = item.as_str() else {
                return Err(BidiError::invalid_argument("context must be a string"));
            };
            let (tab, frame) = resolve_context(state, raw).await?;
            if frame != FrameId::MAIN {
                return Err(BidiError::invalid_argument(
                    "emulation context must be top-level",
                ));
            }
            tabs.push(tab);
        }
        return Ok(Some(Targets::Contexts(tabs)));
    }
    let Some(val) = map.get("userContexts") else {
        // https://w3c.github.io/webdriver-bidi/#webdriver-configuration-global
        return Ok(None);
    };
    let Some(arr) = val.as_array() else {
        return Err(BidiError::invalid_argument("userContexts must be an array"));
    };
    if arr.is_empty() {
        return Err(BidiError::invalid_argument(
            "userContexts must not be empty",
        ));
    }
    let known = state.browser.user_contexts().unwrap_or_default();
    let mut user_contexts = Vec::with_capacity(arr.len());
    for item in arr {
        let Some(raw) = item.as_str() else {
            return Err(BidiError::invalid_argument("userContext must be a string"));
        };
        let Some(uc) = UserContextId::parse(raw) else {
            return Err(BidiError::no_such_user_context(raw));
        };
        if !known.contains(&uc) {
            return Err(BidiError::no_such_user_context(raw));
        }
        user_contexts.push(uc);
    }
    Ok(Some(Targets::UserContexts(user_contexts)))
}

fn tabs_in(state: &Arc<BidiState>, user_context: &UserContextId) -> Vec<TabHandle> {
    state
        .browser
        .tabs(user_context)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|id| state.browser.tab(id).ok())
        .collect()
}

fn user_context_error(error: browser::BrowserError, user_context: &UserContextId) -> BidiError {
    match error {
        browser::BrowserError::UnknownUserContext => {
            BidiError::no_such_user_context(user_context.as_str())
        }
        browser::BrowserError::UnsupportedUserContextOption => {
            BidiError::unsupported_operation(error.to_string())
        }
        browser::BrowserError::UnknownTab
        | browser::BrowserError::InvalidOrigin
        | browser::BrowserError::InvalidStorageState
        | browser::BrowserError::PersistFailed
        | browser::BrowserError::TabIdExhausted
        | browser::BrowserError::TooManyTabs
        | browser::BrowserError::InvalidTimeZone
        | browser::BrowserError::OffscreenExists
        | browser::BrowserError::ServiceWorker(_)
        | browser::BrowserError::Stopped => BidiError::unknown_error(error.to_string()),
    }
}

fn all_tabs(state: &Arc<BidiState>) -> Vec<TabHandle> {
    state
        .browser
        .all_tabs()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|id| state.browser.tab(id).ok())
        .collect()
}

fn first_failure(results: Vec<Result<(), browser::TabError>>) -> BidiResult {
    match results.into_iter().find_map(Result::err) {
        Some(error) => Err(BidiError::unknown_error(error.to_string())),
        None => Ok(json!({})),
    }
}

// https://w3c.github.io/webdriver-bidi/#store-webdriver-configuration
#[derive(Clone)]
pub(crate) enum Configuration {
    Emulation(EmulationUpdate),
    // https://w3c.github.io/webdriver-bidi/#command-emulation-setLocaleOverride
    Locale(Option<LanguageTag>),
}

impl Configuration {
    // https://w3c.github.io/webdriver-bidi/#store-webdriver-configuration
    fn store(&self, browser: &BrowserHandle, target: Target) -> Result<(), browser::BrowserError> {
        match self {
            Self::Emulation(update) => browser.store_emulation(target, update.clone()),
            Self::Locale(locale) => browser.store_locale(target, locale.clone()),
        }
    }

    // https://w3c.github.io/webdriver-bidi/#webdriver-bidi-emulated-language
    async fn sync(&self, tab: TabHandle) -> Result<(), browser::TabError> {
        match self {
            Self::Emulation(_) => tab.sync_emulation().await,
            Self::Locale(_) => tab.sync_identity().await,
        }
    }
}

// https://w3c.github.io/webdriver-bidi/#store-webdriver-configuration
pub(crate) async fn store_configuration(
    state: &Arc<BidiState>,
    targets: Option<Targets>,
    configuration: Configuration,
) -> BidiResult {
    let mut affected = Vec::new();
    match targets {
        Some(Targets::Contexts(tabs)) => {
            for tab in &tabs {
                configuration
                    .store(&state.browser, Target::Tab(tab.id()))
                    .map_err(|error| BidiError::unknown_error(error.to_string()))?;
            }
            record_emulated_tabs(state, &tabs).await;
            affected = tabs;
        }
        Some(Targets::UserContexts(user_contexts)) => {
            record_emulated_user_contexts(state, &user_contexts).await;
            for user_context in &user_contexts {
                configuration
                    .store(&state.browser, Target::UserContext(user_context.clone()))
                    .map_err(|error| user_context_error(error, user_context))?;
                affected.extend(tabs_in(state, user_context));
            }
        }
        None => {
            configuration
                .store(&state.browser, Target::Global)
                .map_err(|error| BidiError::unknown_error(error.to_string()))?;
            record_global_configuration(state, &configuration).await;
            affected = all_tabs(state);
        }
    }
    let mut results = Vec::with_capacity(affected.len());
    for tab in affected {
        results.push(configuration.sync(tab).await);
    }
    first_failure(results)
}

// https://w3c.github.io/webdriver-bidi/#webdriver-configuration-global — each connection owns its session, so a global value is cleared by the session that stored it
async fn record_global_configuration(state: &Arc<BidiState>, configuration: &Configuration) {
    let Some(sid) = state.session_id().await else {
        return;
    };
    let mut guard = state.sessions.lock().await;
    let Some(session) = guard.open.get_mut(&sid) else {
        return;
    };
    match configuration {
        Configuration::Locale(_) => session.global_overrides.locale = true,
        Configuration::Emulation(update) => {
            session
                .global_emulation
                .retain(|stored| std::mem::discriminant(stored) != std::mem::discriminant(update));
            session.global_emulation.push(update.clone());
        }
    }
}

async fn record_emulated_user_contexts(state: &Arc<BidiState>, user_contexts: &[UserContextId]) {
    let Some(sid) = state.session_id().await else {
        return;
    };
    let mut guard = state.sessions.lock().await;
    if let Some(session) = guard.open.get_mut(&sid) {
        session
            .emulated_user_contexts
            .extend(user_contexts.iter().cloned());
    }
}

async fn record_emulated_tabs(state: &Arc<BidiState>, tabs: &[TabHandle]) {
    let Some(sid) = state.session_id().await else {
        return;
    };
    let mut guard = state.sessions.lock().await;
    if let Some(session) = guard.open.get_mut(&sid) {
        session.emulated_tabs.extend(tabs.iter().map(TabHandle::id));
    }
}

// https://w3c.github.io/webdriver-bidi/#webdriver-configuration-global — each connection owns its session, so a global value is cleared by the session that stored it
async fn record_global_user_agent(state: &Arc<BidiState>) {
    let Some(sid) = state.session_id().await else {
        return;
    };
    let mut guard = state.sessions.lock().await;
    if let Some(session) = guard.open.get_mut(&sid) {
        session.global_overrides.user_agent = true;
    }
}

// https://w3c.github.io/webdriver-bidi/#command-emulation-setUserAgentOverride
fn emulated_identity_from(
    base: &ValidIdentity,
    user_agent: &UserAgent,
) -> Result<ValidIdentity, BidiError> {
    let mut identity = base.as_identity().clone();
    identity.user_agent = user_agent.clone();
    ValidIdentity::try_from(identity).map_err(|err| BidiError::invalid_argument(err.to_string()))
}

// https://w3c.github.io/webdriver-bidi/#command-emulation-setUserAgentOverride
fn emulated_identity(
    browser: &BrowserHandle,
    user_context: &UserContextId,
    user_agent: &UserAgent,
) -> Result<ValidIdentity, BidiError> {
    let base = browser
        .user_context_identity(user_context)
        .map_err(|error| user_context_error(error, user_context))?;
    emulated_identity_from(&base, user_agent)
}

// https://w3c.github.io/webdriver-bidi/#command-emulation-setUserAgentOverride
pub(crate) async fn set_user_agent_override(state: &Arc<BidiState>, params: &Value) -> BidiResult {
    let map = require_object(params, "params")?;
    let user_agent = match map.get("userAgent") {
        Some(Value::Null) => None,
        Some(Value::String(s)) => {
            Some(UserAgent::parse(s).map_err(|err| BidiError::invalid_argument(err.to_string()))?)
        }
        _ => {
            return Err(BidiError::invalid_argument(
                "userAgent must be a string or null",
            ));
        }
    };
    match resolve_configuration_targets(state, map).await? {
        Some(Targets::Contexts(tabs)) => {
            let mut overrides = Vec::with_capacity(tabs.len());
            for tab in &tabs {
                let identity = user_agent
                    .as_ref()
                    .map(|user_agent| {
                        emulated_identity(&state.browser, tab.user_context(), user_agent)
                    })
                    .transpose()?;
                overrides.push((tab, identity));
            }
            for (tab, identity) in overrides {
                let _ = tab
                    .set_identity(identity.map_or(Override::Clear, Override::Set))
                    .await;
            }
            record_emulated_tabs(state, &tabs).await;
        }
        Some(Targets::UserContexts(user_contexts)) => {
            record_emulated_user_contexts(state, &user_contexts).await;
            let mut overrides = Vec::with_capacity(user_contexts.len());
            for user_context in user_contexts {
                let identity = user_agent
                    .as_ref()
                    .map(|user_agent| emulated_identity(&state.browser, &user_context, user_agent))
                    .transpose()?;
                overrides.push((user_context, identity));
            }
            for (user_context, identity) in overrides {
                state
                    .browser
                    .set_user_context_identity_override(
                        &user_context,
                        identity.map_or(Override::Clear, Override::Set),
                    )
                    .map_err(|error| user_context_error(error, &user_context))?;
                for tab in tabs_in(state, &user_context) {
                    let _ = tab.sync_identity().await;
                }
            }
        }
        None => {
            let identity = user_agent
                .as_ref()
                .map(|user_agent| emulated_identity_from(state.browser.identity(), user_agent))
                .transpose()?;
            state
                .browser
                .set_global_identity_override(identity.map_or(Override::Clear, Override::Set))
                .map_err(|error| BidiError::unknown_error(error.to_string()))?;
            record_global_user_agent(state).await;
            let mut results = Vec::new();
            for tab in all_tabs(state) {
                results.push(tab.sync_identity().await);
            }
            return first_failure(results);
        }
    }
    Ok(json!({}))
}

// https://w3c.github.io/webdriver-bidi/#command-emulation-setScriptingEnabled
pub(crate) async fn set_scripting_enabled(state: &Arc<BidiState>, params: &Value) -> BidiResult {
    let map = require_object(params, "params")?;
    let disabled = match map.get("enabled") {
        Some(Value::Bool(enabled)) => Some(!enabled),
        Some(Value::Null) => None,
        _ => {
            return Err(BidiError::invalid_argument(
                "enabled must be a boolean or null",
            ));
        }
    };
    let targets = resolve_targets(state, map).await?;
    store_configuration(
        state,
        Some(targets),
        Configuration::Emulation(EmulationUpdate::ScriptingDisabled(disabled)),
    )
    .await
}

// https://w3c.github.io/webdriver-bidi/#command-emulation-setNetworkConditions
fn parse_network_conditions(
    map: &serde_json::Map<String, Value>,
) -> Result<Option<bool>, BidiError> {
    match map.get("networkConditions") {
        None => Err(BidiError::invalid_argument("networkConditions is required")),
        Some(Value::Null) => Ok(None),
        Some(conditions) => {
            let obj = require_object(conditions, "networkConditions")?;
            match obj.get("type").and_then(Value::as_str) {
                Some("offline") => Ok(Some(true)),
                _ => Err(BidiError::invalid_argument(
                    "networkConditions.type must be 'offline'",
                )),
            }
        }
    }
}

// https://w3c.github.io/webdriver-bidi/#command-emulation-setNetworkConditions
pub(crate) async fn set_network_conditions(state: &Arc<BidiState>, params: &Value) -> BidiResult {
    let map = require_object(params, "params")?;
    let offline = parse_network_conditions(map)?;
    let targets = resolve_configuration_targets(state, map).await?;
    store_configuration(
        state,
        targets,
        Configuration::Emulation(EmulationUpdate::Offline(offline)),
    )
    .await
}

// https://w3c.github.io/webdriver-bidi/#command-emulation-setTimezoneOverride
pub(crate) async fn set_timezone_override(state: &Arc<BidiState>, params: &Value) -> BidiResult {
    let map = require_object(params, "params")?;
    let time_zone = match map.get("timezone") {
        Some(Value::Null) => None,
        Some(Value::String(identifier)) if !identifier.is_empty() => Some(
            browser::TimeZone::parse(identifier)
                .map_err(|error| BidiError::invalid_argument(error.to_string()))?,
        ),
        _ => {
            return Err(BidiError::invalid_argument(
                "timezone must be a non-empty string or null",
            ));
        }
    };
    let tabs = match resolve_targets(state, map).await? {
        Targets::Contexts(tabs) => tabs,
        Targets::UserContexts(user_contexts) => {
            record_emulated_user_contexts(state, &user_contexts).await;
            let mut tabs = Vec::new();
            for user_context in user_contexts {
                state
                    .browser
                    .set_user_context_time_zone(
                        &user_context,
                        time_zone.clone().map_or(Override::Clear, Override::Set),
                    )
                    .map_err(|error| user_context_error(error, &user_context))?;
                tabs.extend(tabs_in(state, &user_context));
            }
            tabs
        }
    };
    let mut failure = None;
    for tab in tabs {
        if let Err(error) = tab
            .set_time_zone(time_zone.clone().map_or(Override::Clear, Override::Set))
            .await
        {
            failure.get_or_insert(error);
        }
    }
    match failure {
        Some(error) => Err(BidiError::unknown_error(error.to_string())),
        None => Ok(json!({})),
    }
}

// https://w3c.github.io/webdriver-bidi/#command-emulation-setLocaleOverride
pub(crate) async fn set_locale_override(state: &Arc<BidiState>, params: &Value) -> BidiResult {
    let map = require_object(params, "params")?;
    // https://w3c.github.io/webdriver-bidi/#command-emulation-setLocaleOverride
    let locale = match map.get("locale") {
        Some(Value::Null) => None,
        Some(Value::String(tag)) if browser::is_structurally_valid_language_tag(tag) => {
            Some(LanguageTag::parse(tag).map_err(|error| {
                BidiError::invalid_argument(format!(
                    "locale is not an Accept-Language tag: {error}"
                ))
            })?)
        }
        _ => {
            return Err(BidiError::invalid_argument(
                "locale must be a structurally valid language tag or null",
            ));
        }
    };
    let targets = resolve_targets(state, map).await?;
    store_configuration(state, Some(targets), Configuration::Locale(locale)).await
}

// https://w3c.github.io/webdriver-bidi/#command-emulation-setGeolocationOverride
fn validate_geolocation_coordinates(
    coords: &Value,
) -> Result<browser::GeolocationCoordinates, BidiError> {
    let obj = require_object(coords, "coordinates")?;
    let number = |name: &str| -> Result<browser::FiniteF64, BidiError> {
        obj.get(name)
            .and_then(Value::as_f64)
            .and_then(browser::FiniteF64::new)
            .ok_or_else(|| BidiError::invalid_argument(format!("{name} must be a finite number")))
    };
    let optional = |name: &str| -> Result<Option<browser::FiniteF64>, BidiError> {
        match obj.get(name) {
            None | Some(Value::Null) => Ok(None),
            Some(_) => number(name).map(Some),
        }
    };
    let latitude = number("latitude")?;
    if !(-90.0..=90.0).contains(&latitude.get()) {
        return Err(BidiError::invalid_argument("latitude must be in [-90, 90]"));
    }
    let longitude = number("longitude")?;
    if !(-180.0..=180.0).contains(&longitude.get()) {
        return Err(BidiError::invalid_argument(
            "longitude must be in [-180, 180]",
        ));
    }
    let accuracy = match optional("accuracy")? {
        Some(accuracy) if accuracy.get() < 0.0 => {
            return Err(BidiError::invalid_argument("accuracy must be non-negative"));
        }
        Some(accuracy) => accuracy,
        None => browser::FiniteF64::new(1.0).expect("one is finite"),
    };
    let altitude = optional("altitude")?;
    let altitude_accuracy = optional("altitudeAccuracy")?;
    if let Some(altitude_accuracy) = altitude_accuracy {
        if altitude.is_none() {
            return Err(BidiError::invalid_argument(
                "altitudeAccuracy requires altitude",
            ));
        }
        if altitude_accuracy.get() < 0.0 {
            return Err(BidiError::invalid_argument(
                "altitudeAccuracy must be non-negative",
            ));
        }
    }
    let heading = optional("heading")?;
    if heading.is_some_and(|heading| !(0.0..360.0).contains(&heading.get())) {
        return Err(BidiError::invalid_argument("heading must be in [0, 360)"));
    }
    let speed = optional("speed")?;
    if speed.is_some_and(|speed| speed.get() < 0.0) {
        return Err(BidiError::invalid_argument("speed must be non-negative"));
    }
    Ok(browser::GeolocationCoordinates {
        latitude,
        longitude,
        accuracy,
        altitude,
        altitude_accuracy,
        heading,
        speed,
    })
}

// https://w3c.github.io/webdriver-bidi/#command-emulation-setGeolocationOverride
pub(crate) async fn set_geolocation_override(state: &Arc<BidiState>, params: &Value) -> BidiResult {
    let map = require_object(params, "params")?;
    let has_coords = map.contains_key("coordinates");
    let has_error = map.contains_key("error");
    if has_coords == has_error {
        return Err(BidiError::invalid_argument(
            "exactly one of coordinates or error must be provided",
        ));
    }
    let mut emulated = None;
    if let Some(coords) = map.get("coordinates")
        && !coords.is_null()
    {
        emulated = Some(browser::GeolocationEmulation::Position(Box::new(
            validate_geolocation_coordinates(coords)?,
        )));
    }
    if let Some(err_val) = map.get("error") {
        let obj = require_object(err_val, "error")?;
        let typ = obj
            .get("type")
            .and_then(Value::as_str)
            .ok_or_else(|| BidiError::invalid_argument("error.type must be a string"))?;
        if typ != "positionUnavailable" {
            return Err(BidiError::invalid_argument(format!(
                "invalid geolocation error type: {typ}"
            )));
        }
        emulated = Some(browser::GeolocationEmulation::PositionUnavailable);
    }
    let targets = resolve_configuration_targets(state, map).await?;
    store_configuration(
        state,
        targets,
        Configuration::Emulation(EmulationUpdate::Geolocation(emulated)),
    )
    .await
}

// https://w3c.github.io/permissions/#webdriver-bidi
pub(crate) async fn set_permission(state: &Arc<BidiState>, params: &Value) -> BidiResult {
    let map = require_object(params, "params")?;
    let desc = map
        .get("descriptor")
        .ok_or_else(|| BidiError::invalid_argument("descriptor is required"))?;
    let desc_obj = require_object(desc, "descriptor")?;
    let name = desc_obj
        .get("name")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| BidiError::invalid_argument("descriptor.name must be a non-empty string"))?;
    let perm_state = map
        .get("state")
        .and_then(Value::as_str)
        .ok_or_else(|| BidiError::invalid_argument("state must be a string"))?;
    if !matches!(perm_state, "granted" | "denied" | "prompt") {
        return Err(BidiError::invalid_argument(format!(
            "invalid permission state: {perm_state}"
        )));
    }
    let _origin = map
        .get("origin")
        .and_then(Value::as_str)
        .ok_or_else(|| BidiError::invalid_argument("origin must be a string"))?;
    if let Some(uc_val) = map.get("userContext") {
        let Some(raw) = uc_val.as_str() else {
            return Err(BidiError::invalid_argument("userContext must be a string"));
        };
        let Some(uc) = UserContextId::parse(raw) else {
            return Err(BidiError::no_such_user_context(raw));
        };
        let known = state.browser.user_contexts().unwrap_or_default();
        if !known.contains(&uc) {
            return Err(BidiError::no_such_user_context(raw));
        }
    }
    let sid = state.session_id().await;
    if let Some(sid) = sid {
        let mut guard = state.sessions.lock().await;
        if let Some(session) = guard.open.get_mut(&sid) {
            session
                .permissions
                .insert(name.to_owned(), perm_state.to_owned());
        }
    }
    Ok(json!({}))
}

// https://w3c.github.io/webdriver-bidi/#command-emulation-setForcedColorsModeThemeOverride
pub(crate) async fn set_forced_colors_mode_theme_override(
    state: &Arc<BidiState>,
    params: &Value,
) -> BidiResult {
    let map = require_object(params, "params")?;
    let theme = match map.get("theme") {
        Some(Value::Null) => None,
        Some(Value::String(s)) if s == "light" => Some(browser::ForcedColorsTheme::Light),
        Some(Value::String(s)) if s == "dark" => Some(browser::ForcedColorsTheme::Dark),
        _ => {
            return Err(BidiError::invalid_argument(
                "theme must be 'light', 'dark', or null",
            ));
        }
    };
    let targets = resolve_configuration_targets(state, map).await?;
    store_configuration(
        state,
        targets,
        Configuration::Emulation(EmulationUpdate::ForcedColors(theme)),
    )
    .await
}

// https://w3c.github.io/webdriver-bidi/#command-emulation-setScreenOrientationOverride
pub(crate) async fn set_screen_orientation_override(
    state: &Arc<BidiState>,
    params: &Value,
) -> BidiResult {
    let map = require_object(params, "params")?;
    let Some(orient) = map.get("screenOrientation") else {
        return Err(BidiError::invalid_argument("screenOrientation is required"));
    };
    let mut orientation = None;
    if !orient.is_null() {
        let obj = require_object(orient, "screenOrientation")?;
        let natural = obj
            .get("natural")
            .and_then(Value::as_str)
            .ok_or_else(|| BidiError::invalid_argument("natural must be a string"))?;
        let natural_portrait = match natural {
            "portrait" => true,
            "landscape" => false,
            _ => return Err(BidiError::invalid_argument("invalid natural orientation")),
        };
        let typ = obj
            .get("type")
            .and_then(Value::as_str)
            .ok_or_else(|| BidiError::invalid_argument("type must be a string"))?;
        let kind = browser::OrientationType::parse(typ)
            .ok_or_else(|| BidiError::invalid_argument("invalid orientation type"))?;
        orientation = Some(browser::ScreenOrientation::new(kind, natural_portrait));
    }
    let targets = resolve_targets(state, map).await?;
    store_configuration(
        state,
        Some(targets),
        Configuration::Emulation(EmulationUpdate::ScreenOrientation(orientation)),
    )
    .await
}

// https://w3c.github.io/webdriver-bidi/#cddl-type-js-uint
fn js_uint(value: &Value) -> Option<u64> {
    value
        .as_u64()
        .filter(|number| *number <= crate::session::MAX_SAFE_INT)
}

// https://w3c.github.io/webdriver-bidi/#command-emulation-setMediaFeaturesOverride
fn parse_media_feature(
    feature: MediaFeature,
    value: &Value,
) -> Result<Option<MediaFeatureValue>, BidiError> {
    if value.is_null() {
        return Ok(None);
    }
    let parsed = match value {
        Value::String(keyword) => feature.keyword_value(keyword),
        _ => js_uint(value).and_then(|number| feature.integer_value(number)),
    };
    parsed.map(Some).ok_or_else(|| {
        BidiError::invalid_argument(format!(
            "invalid value for media feature {}",
            feature.as_str()
        ))
    })
}

// https://w3c.github.io/webdriver-bidi/#command-emulation-setTouchOverride
fn parse_max_touch_points(map: &serde_json::Map<String, Value>) -> Result<Option<u32>, BidiError> {
    match map.get("maxTouchPoints") {
        Some(Value::Null) => Ok(None),
        Some(value) => js_uint(value)
            .filter(|number| *number >= 1)
            .map(|number| u32::try_from(number).unwrap_or(u32::MAX))
            .map(Some)
            .ok_or_else(|| {
                BidiError::invalid_argument("maxTouchPoints must be an integer of at least 1")
            }),
        None => Err(BidiError::invalid_argument("maxTouchPoints is required")),
    }
}

// https://w3c.github.io/webdriver-bidi/#command-emulation-setMediaFeaturesOverride
pub(crate) async fn set_media_features_override(
    state: &Arc<BidiState>,
    params: &Value,
) -> BidiResult {
    let map = require_object(params, "params")?;
    let features = match map.get("features") {
        Some(Value::Null) => None,
        Some(Value::Object(entries)) => {
            let mut features = browser::MediaFeatures::new();
            for (name, value) in entries {
                let feature = MediaFeature::parse(name).ok_or_else(|| {
                    BidiError::invalid_argument(format!("unknown media feature: {name}"))
                })?;
                if let Some(value) = parse_media_feature(feature, value)? {
                    features.insert(feature, value);
                }
            }
            Some(features)
        }
        _ => {
            return Err(BidiError::invalid_argument(
                "features must be an object or null",
            ));
        }
    };
    let targets = resolve_configuration_targets(state, map).await?;
    store_configuration(
        state,
        targets,
        Configuration::Emulation(EmulationUpdate::MediaFeatures(features)),
    )
    .await
}

// https://w3c.github.io/webdriver-bidi/#command-emulation-setTouchOverride
pub(crate) async fn set_touch_override(state: &Arc<BidiState>, params: &Value) -> BidiResult {
    let map = require_object(params, "params")?;
    let max_touch_points = parse_max_touch_points(map)?;
    let targets = resolve_configuration_targets(state, map).await?;
    store_configuration(
        state,
        targets,
        Configuration::Emulation(EmulationUpdate::MaxTouchPoints(max_touch_points)),
    )
    .await
}

#[cfg(test)]
mod tests {
    use std::future::Future;
    use std::io;
    use std::pin::Pin;

    use browser::{
        AgentOptions, Browser, BrowserConfig, BrowserOptions, IdentitySpec, MediaKeyword,
        NativeOptions, Profile, ProfilePersistence, RendererCallPolicy, RendererCarrier,
        RendererLink, TransportConfig, UserContextOptions,
    };
    use tokio::sync::watch;

    use super::*;

    struct NoRenderer;

    impl RendererCarrier for NoRenderer {
        fn renderer_limit(&self) -> usize {
            1
        }

        fn spawn(
            &self,
            _kill: watch::Receiver<bool>,
        ) -> Pin<Box<dyn Future<Output = io::Result<RendererLink>> + Send + '_>> {
            Box::pin(async { Err(io::Error::other("no renderer in this test")) })
        }
    }

    fn custom_identity(user_agent: &str) -> ValidIdentity {
        let mut identity = ValidIdentity::try_from(IdentitySpec::Custom(
            UserAgent::parse(user_agent).expect("user agent"),
        ))
        .expect("identity")
        .as_identity()
        .clone();
        identity.platform = "Context OS".to_owned();
        identity.navigator_platform = "ContextPlatform".to_owned();
        identity.languages = vec!["fr-CA".to_owned()];
        ValidIdentity::try_from(identity).expect("identity")
    }

    // https://w3c.github.io/webdriver-bidi/#command-emulation-setUserAgentOverride
    #[tokio::test]
    async fn a_user_agent_override_keeps_the_user_context_identity() {
        let browser = Browser::new(BrowserOptions {
            config: BrowserConfig {
                profile: Profile::default(),
                network: AgentOptions::default(),
                renderer_call_policy: RendererCallPolicy::default(),
                ..BrowserConfig::default()
            },
            persistence: ProfilePersistence::Memory,
            transport: TransportConfig::Native(NativeOptions::default()),
            carrier: Arc::new(NoRenderer),
            permission_request: None,
            extension_test: false,
        })
        .expect("test browser");
        let handle = browser.handle();
        let context_identity = custom_identity("context-agent/1.0");
        let user_context = handle
            .create_user_context_with(UserContextOptions {
                identity: Some(context_identity.clone()),
                time_zone: None,
                ..UserContextOptions::default()
            })
            .await
            .expect("user context");
        let user_agent = UserAgent::parse("override-agent/2.0").expect("user agent");

        let overridden =
            emulated_identity(handle, &user_context, &user_agent).expect("override identity");

        assert_eq!(overridden.as_identity().user_agent, user_agent);
        let mut expected = context_identity.as_identity().clone();
        expected.user_agent = user_agent.clone();
        assert_eq!(
            overridden.as_identity().clone(),
            expected,
            "only the user agent string changes"
        );
        assert_ne!(
            overridden.as_identity().clone().platform,
            handle.identity().as_identity().platform,
            "the browser default identity is not the base"
        );

        let default_overridden =
            emulated_identity(handle, &UserContextId::default_context(), &user_agent)
                .expect("default override");
        assert_eq!(
            default_overridden.as_identity().platform,
            handle.identity().as_identity().platform
        );
        browser.close().await.expect("close");
    }

    #[tokio::test]
    async fn a_user_agent_override_for_an_unknown_user_context_fails() {
        let browser = Browser::new(BrowserOptions {
            config: BrowserConfig {
                profile: Profile::default(),
                network: AgentOptions::default(),
                renderer_call_policy: RendererCallPolicy::default(),
                ..BrowserConfig::default()
            },
            persistence: ProfilePersistence::Memory,
            transport: TransportConfig::Native(NativeOptions::default()),
            carrier: Arc::new(NoRenderer),
            permission_request: None,
            extension_test: false,
        })
        .expect("test browser");
        let handle = browser.handle();
        let user_context = handle.create_user_context().await.expect("user context");
        handle
            .remove_user_context(&user_context)
            .await
            .expect("remove");
        let user_agent = UserAgent::parse("override-agent/2.0").expect("user agent");

        let error = emulated_identity(handle, &user_context, &user_agent)
            .expect_err("removed user context");
        assert_eq!(error.code, "no such user context");
        browser.close().await.expect("close");
    }

    // https://w3c.github.io/webdriver-bidi/#command-emulation-setMediaFeaturesOverride
    #[test]
    fn media_features_are_parsed_into_the_typed_table() {
        assert_eq!(
            parse_media_feature(MediaFeature::Color, &json!(8)).expect("integer"),
            Some(MediaFeatureValue::Integer(8))
        );
        assert_eq!(
            parse_media_feature(MediaFeature::Color, &json!(null)).expect("null"),
            None
        );
        assert!(parse_media_feature(MediaFeature::Color, &json!("dark")).is_err());
        assert_eq!(
            parse_media_feature(MediaFeature::Hover, &json!("hover")).expect("keyword"),
            Some(MediaFeatureValue::Keyword(MediaKeyword::Hover))
        );
        assert!(parse_media_feature(MediaFeature::Hover, &json!(1)).is_err());
        assert!(parse_media_feature(MediaFeature::Grid, &json!(2)).is_err());
    }

    // https://w3c.github.io/webdriver-bidi/#command-emulation-setNetworkConditions
    #[test]
    fn network_conditions_only_accept_the_offline_type() {
        let map = |value: Option<Value>| {
            let mut map = serde_json::Map::new();
            if let Some(value) = value {
                map.insert("networkConditions".to_owned(), value);
            }
            map
        };
        assert_eq!(
            parse_network_conditions(&map(Some(json!({ "type": "offline" })))).expect("offline"),
            Some(true)
        );
        assert_eq!(
            parse_network_conditions(&map(Some(Value::Null))).expect("clear"),
            None
        );
        assert!(
            parse_network_conditions(&map(None)).is_err(),
            "networkConditions is required"
        );
        assert!(
            parse_network_conditions(&map(Some(json!({ "type": "slow" })))).is_err(),
            "only the offline type is defined"
        );
        assert!(parse_network_conditions(&map(Some(json!({})))).is_err());
    }

    // https://w3c.github.io/webdriver-bidi/#command-emulation-setTouchOverride
    #[test]
    fn max_touch_points_are_validated_and_clamped_to_u32() {
        let map = |value: Value| serde_json::Map::from_iter([("maxTouchPoints".to_owned(), value)]);
        assert_eq!(
            parse_max_touch_points(&map(json!(null))).expect("null"),
            None
        );
        assert!(parse_max_touch_points(&map(json!(0))).is_err());
        assert_eq!(
            parse_max_touch_points(&map(json!(5))).expect("five"),
            Some(5)
        );
        assert_eq!(
            parse_max_touch_points(&map(json!(u64::from(u32::MAX) + 1))).expect("clamp"),
            Some(u32::MAX)
        );
        assert_eq!(
            parse_max_touch_points(&map(json!(crate::session::MAX_SAFE_INT))).expect("safe max"),
            Some(u32::MAX)
        );
        assert!(parse_max_touch_points(&map(json!(-1))).is_err());
        assert!(parse_max_touch_points(&map(json!(1.5))).is_err());
        assert!(parse_max_touch_points(&map(json!(crate::session::MAX_SAFE_INT + 1))).is_err());
        assert!(parse_max_touch_points(&serde_json::Map::new()).is_err());
    }
}
