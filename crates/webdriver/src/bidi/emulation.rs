// https://w3c.github.io/webdriver-bidi/#module-emulation

use crate::bidi::protocol::encode;
use serde_json::Value;
use std::future::Future;
use std::sync::Arc;

use bidi_protocol::browser::UserContext;
use bidi_protocol::browsing_context::BrowsingContext;
use bidi_protocol::emulation::{
    ForcedColorsModeTheme, ScreenOrientationNatural, ScreenOrientationType,
    SetForcedColorsModeThemeOverrideParameters, SetGeolocationOverrideParameters,
    SetLocaleOverrideParameters, SetMediaFeaturesOverrideParameters,
    SetNetworkConditionsParameters, SetScreenOrientationOverrideParameters,
    SetScriptingEnabledParameters, SetScriptingEnabledParametersEnabled,
    SetTimezoneOverrideParameters, SetTouchOverrideParameters, SetUserAgentOverrideParameters,
};
use bidi_protocol::permissions::SetPermissionParameters;
use bidi_protocol::{EmptyResult, JsUint, NonEmpty, Nullable};
use browser::{
    BrowserHandle, EmulationUpdate, FrameId, LanguageTag, MediaFeature, Override, TabHandle,
    Target, UserAgent, UserContextId, ValidIdentity,
};

use crate::bidi::BidiState;
use crate::bidi::browsing_context::{resolve_context, resolve_user_contexts};
use crate::bidi::protocol::{BidiError, BidiResult};

// https://w3c.github.io/permissions/#webdriver-bidi
pub(crate) async fn dispatch_permissions(
    state: &Arc<BidiState>,
    command: bidi_protocol::permissions::Command,
) -> BidiResult<Value> {
    match command {
        bidi_protocol::permissions::Command::SetPermission(params) => {
            encode(set_permission(state, params).await)
        }
    }
}

// https://w3c.github.io/webdriver-bidi/#module-emulation
pub(crate) async fn dispatch(
    state: &Arc<BidiState>,
    command: bidi_protocol::emulation::Command,
) -> BidiResult<Value> {
    match command {
        bidi_protocol::emulation::Command::SetUserAgentOverride(params) => {
            encode(set_user_agent_override(state, params).await)
        }
        bidi_protocol::emulation::Command::SetScriptingEnabled(params) => {
            encode(set_scripting_enabled(state, params).await)
        }
        bidi_protocol::emulation::Command::SetNetworkConditions(params) => {
            encode(set_network_conditions(state, params).await)
        }
        bidi_protocol::emulation::Command::SetTimezoneOverride(params) => {
            encode(set_timezone_override(state, params).await)
        }
        bidi_protocol::emulation::Command::SetLocaleOverride(params) => {
            encode(set_locale_override(state, params).await)
        }
        bidi_protocol::emulation::Command::SetGeolocationOverride(params) => {
            encode(set_geolocation_override(state, params).await)
        }
        bidi_protocol::emulation::Command::SetForcedColorsModeThemeOverride(params) => {
            encode(set_forced_colors_mode_theme_override(state, params).await)
        }
        bidi_protocol::emulation::Command::SetScreenOrientationOverride(params) => {
            encode(set_screen_orientation_override(state, params).await)
        }
        bidi_protocol::emulation::Command::SetMediaFeaturesOverride(params) => {
            encode(set_media_features_override(state, params).await)
        }
        bidi_protocol::emulation::Command::SetTouchOverride(params) => {
            encode(set_touch_override(state, params).await)
        }
    }
}

pub(crate) enum Targets {
    Contexts(Vec<TabHandle>),
    UserContexts(Vec<UserContextId>),
}

// https://w3c.github.io/webdriver-bidi/#store-webdriver-configuration
async fn resolve_targets(
    state: &Arc<BidiState>,
    contexts: Option<&NonEmpty<BrowsingContext>>,
    user_contexts: Option<&NonEmpty<UserContext>>,
) -> Result<Targets, BidiError> {
    resolve_configuration_targets(state, contexts, user_contexts)
        .await?
        .ok_or_else(|| BidiError::invalid_argument("contexts or userContexts is required"))
}

// https://w3c.github.io/webdriver-bidi/#store-webdriver-configuration
pub(crate) async fn resolve_configuration_targets(
    state: &Arc<BidiState>,
    contexts: Option<&NonEmpty<BrowsingContext>>,
    user_contexts: Option<&NonEmpty<UserContext>>,
) -> Result<Option<Targets>, BidiError> {
    match (contexts, user_contexts) {
        (Some(_), Some(_)) => Err(BidiError::invalid_argument(
            "cannot specify both contexts and userContexts",
        )),
        (Some(contexts), None) => {
            let mut tabs = Vec::with_capacity(contexts.as_slice().len());
            for context in contexts.as_slice() {
                let (tab, frame) = resolve_context(state, &context.0).await?;
                if frame != FrameId::MAIN {
                    return Err(BidiError::invalid_argument(
                        "emulation context must be top-level",
                    ));
                }
                tabs.push(tab);
            }
            Ok(Some(Targets::Contexts(tabs)))
        }
        (None, Some(user_contexts)) => Ok(Some(Targets::UserContexts(resolve_user_contexts(
            state,
            user_contexts,
        )?))),
        // https://w3c.github.io/webdriver-bidi/#webdriver-configuration-global
        (None, None) => Ok(None),
    }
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
        browser::BrowserError::UnsupportedUserContextOption(_) => {
            BidiError::unsupported_operation(error.to_string())
        }
        browser::BrowserError::UnknownTab
        | browser::BrowserError::UnknownWindow
        | browser::BrowserError::InvalidOrigin
        | browser::BrowserError::InvalidStorageState
        | browser::BrowserError::PersistFailed
        | browser::BrowserError::TabIdExhausted
        | browser::BrowserError::TooManyTabs
        | browser::BrowserError::InvalidTimeZone
        | browser::BrowserError::OffscreenExists
        | browser::BrowserError::UnknownDownload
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

async fn apply_tabs<F, Fut>(
    tabs: impl IntoIterator<Item = TabHandle>,
    mut apply: F,
) -> BidiResult<EmptyResult>
where
    F: FnMut(TabHandle) -> Fut,
    Fut: Future<Output = Result<(), browser::TabError>>,
{
    let mut failure = None;
    for tab in tabs {
        if let Err(error) = apply(tab).await {
            failure.get_or_insert(error);
        }
    }
    match failure {
        Some(error) => Err(BidiError::unknown_error(error.to_string())),
        None => Ok(EmptyResult::default()),
    }
}

// https://w3c.github.io/webdriver-bidi/#store-webdriver-configuration
#[derive(Clone)]
pub(crate) enum Configuration {
    Emulation(EmulationUpdate),
    // https://w3c.github.io/webdriver-bidi/#command-emulation-setLocaleOverride
    Locale(Option<LanguageTag>),
    // https://w3c.github.io/webdriver-bidi/#command-browser-setDownloadBehavior
    DownloadBehavior(Option<browser::DownloadBehavior>),
}

impl Configuration {
    // https://w3c.github.io/webdriver-bidi/#store-webdriver-configuration
    fn store(&self, browser: &BrowserHandle, target: Target) -> Result<(), browser::BrowserError> {
        match self {
            Self::Emulation(update) => browser.store_emulation(target, update.clone()),
            Self::Locale(locale) => browser.store_locale(target, locale.clone()),
            Self::DownloadBehavior(behavior) => {
                browser.set_download_behavior(target, behavior.clone())
            }
        }
    }

    // https://w3c.github.io/webdriver-bidi/#webdriver-bidi-emulated-language
    async fn sync(&self, tab: TabHandle) -> Result<(), browser::TabError> {
        match self {
            Self::Emulation(_) => tab.sync_emulation().await,
            Self::Locale(_) => tab.sync_identity().await,
            Self::DownloadBehavior(_) => Ok(()),
        }
    }
}

// https://w3c.github.io/webdriver-bidi/#store-webdriver-configuration
pub(crate) async fn store_configuration(
    state: &Arc<BidiState>,
    targets: Option<Targets>,
    configuration: Configuration,
) -> BidiResult<EmptyResult> {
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
    apply_tabs(affected, |tab| {
        let configuration = configuration.clone();
        async move { configuration.sync(tab).await }
    })
    .await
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
        Configuration::DownloadBehavior(_) => session.global_overrides.download_behavior = true,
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
pub(crate) async fn set_user_agent_override(
    state: &Arc<BidiState>,
    params: SetUserAgentOverrideParameters,
) -> BidiResult<EmptyResult> {
    let user_agent = match params.user_agent {
        Nullable::Null => None,
        Nullable::Value(user_agent) => Some(
            UserAgent::parse(&user_agent)
                .map_err(|err| BidiError::invalid_argument(err.to_string()))?,
        ),
    };
    match resolve_configuration_targets(
        state,
        params.contexts.as_ref(),
        params.user_contexts.as_ref(),
    )
    .await?
    {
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
            return apply_tabs(
                all_tabs(state),
                |tab| async move { tab.sync_identity().await },
            )
            .await;
        }
    }
    Ok(EmptyResult::default())
}

// https://w3c.github.io/webdriver-bidi/#command-emulation-setScriptingEnabled
pub(crate) async fn set_scripting_enabled(
    state: &Arc<BidiState>,
    params: SetScriptingEnabledParameters,
) -> BidiResult<EmptyResult> {
    let disabled = match params.enabled {
        Nullable::Null => None,
        Nullable::Value(SetScriptingEnabledParametersEnabled::False) => Some(true),
    };
    let targets = resolve_targets(
        state,
        params.contexts.as_ref(),
        params.user_contexts.as_ref(),
    )
    .await?;
    store_configuration(
        state,
        Some(targets),
        Configuration::Emulation(EmulationUpdate::ScriptingDisabled(disabled)),
    )
    .await
}

// https://w3c.github.io/webdriver-bidi/#command-emulation-setNetworkConditions
pub(crate) async fn set_network_conditions(
    state: &Arc<BidiState>,
    params: SetNetworkConditionsParameters,
) -> BidiResult<EmptyResult> {
    let offline = match params.network_conditions {
        Nullable::Null => None,
        Nullable::Value(_) => Some(true),
    };
    let targets = resolve_configuration_targets(
        state,
        params.contexts.as_ref(),
        params.user_contexts.as_ref(),
    )
    .await?;
    store_configuration(
        state,
        targets,
        Configuration::Emulation(EmulationUpdate::Offline(offline)),
    )
    .await
}

// https://w3c.github.io/webdriver-bidi/#command-emulation-setTimezoneOverride
pub(crate) async fn set_timezone_override(
    state: &Arc<BidiState>,
    params: SetTimezoneOverrideParameters,
) -> BidiResult<EmptyResult> {
    let time_zone = match params.timezone {
        Nullable::Null => None,
        Nullable::Value(identifier) if identifier.is_empty() => {
            return Err(BidiError::invalid_argument(
                "timezone must be a non-empty string or null",
            ));
        }
        Nullable::Value(identifier) => Some(
            browser::TimeZone::parse(&identifier)
                .map_err(|error| BidiError::invalid_argument(error.to_string()))?,
        ),
    };
    let override_ = time_zone.map_or(Override::Clear, Override::Set);
    match resolve_targets(
        state,
        params.contexts.as_ref(),
        params.user_contexts.as_ref(),
    )
    .await?
    {
        Targets::Contexts(tabs) => {
            apply_tabs(tabs, |tab| {
                let value = override_.clone();
                async move { tab.set_time_zone(value).await }
            })
            .await
        }
        Targets::UserContexts(user_contexts) => {
            record_emulated_user_contexts(state, &user_contexts).await;
            let mut tabs = Vec::new();
            for user_context in user_contexts {
                state
                    .browser
                    .set_user_context_time_zone(&user_context, override_.clone())
                    .map_err(|error| user_context_error(error, &user_context))?;
                tabs.extend(tabs_in(state, &user_context));
            }
            apply_tabs(tabs, |tab| async move { tab.sync_time_zone().await }).await
        }
    }
}

// https://w3c.github.io/webdriver-bidi/#command-emulation-setLocaleOverride
pub(crate) async fn set_locale_override(
    state: &Arc<BidiState>,
    params: SetLocaleOverrideParameters,
) -> BidiResult<EmptyResult> {
    let locale = match params.locale {
        Nullable::Null => None,
        Nullable::Value(tag) if browser::is_structurally_valid_language_tag(&tag) => {
            Some(LanguageTag::parse(&tag).map_err(|error| {
                BidiError::invalid_argument(format!(
                    "locale is not an Accept-Language tag: {error}"
                ))
            })?)
        }
        Nullable::Value(_) => {
            return Err(BidiError::invalid_argument(
                "locale must be a structurally valid language tag or null",
            ));
        }
    };
    let targets = resolve_targets(
        state,
        params.contexts.as_ref(),
        params.user_contexts.as_ref(),
    )
    .await?;
    store_configuration(state, Some(targets), Configuration::Locale(locale)).await
}

fn nullable<T>(value: Option<Nullable<T>>) -> Option<T> {
    match value {
        Some(Nullable::Value(value)) => Some(value),
        Some(Nullable::Null) | None => None,
    }
}

// https://w3c.github.io/webdriver-bidi/#command-emulation-setGeolocationOverride
fn geolocation_coordinates(
    coords: bidi_protocol::emulation::GeolocationCoordinates,
) -> Result<browser::GeolocationCoordinates, BidiError> {
    let finite = |name: &str, value: f64| {
        browser::FiniteF64::new(value)
            .ok_or_else(|| BidiError::invalid_argument(format!("{name} must be a finite number")))
    };
    let finite_option = |name: &str, value: Option<f64>| match value {
        Some(value) => finite(name, value).map(Some),
        None => Ok(None),
    };
    let latitude = finite("latitude", coords.latitude.get())?;
    let longitude = finite("longitude", coords.longitude.get())?;
    let accuracy = finite_option(
        "accuracy",
        coords
            .accuracy
            .map(bidi_protocol::emulation::GeolocationCoordinatesAccuracy::get),
    )?
    .unwrap_or_else(|| browser::FiniteF64::new(1.0).expect("one is finite"));
    let altitude = finite_option("altitude", nullable(coords.altitude))?;
    let altitude_accuracy = finite_option(
        "altitudeAccuracy",
        nullable(coords.altitude_accuracy)
            .map(bidi_protocol::emulation::GeolocationCoordinatesAltitudeAccuracy::get),
    )?;
    if altitude_accuracy.is_some() && altitude.is_none() {
        return Err(BidiError::invalid_argument(
            "altitudeAccuracy requires altitude",
        ));
    }
    let heading = finite_option(
        "heading",
        nullable(coords.heading).map(bidi_protocol::emulation::GeolocationCoordinatesHeading::get),
    )?;
    let speed = finite_option(
        "speed",
        nullable(coords.speed).map(bidi_protocol::emulation::GeolocationCoordinatesSpeed::get),
    )?;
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
pub(crate) async fn set_geolocation_override(
    state: &Arc<BidiState>,
    params: SetGeolocationOverrideParameters,
) -> BidiResult<EmptyResult> {
    let (emulated, contexts, user_contexts) = match params {
        SetGeolocationOverrideParameters::Coordinates(params) => {
            let emulated = match params.coordinates {
                Nullable::Null => None,
                Nullable::Value(coordinates) => Some(browser::GeolocationEmulation::Position(
                    Box::new(geolocation_coordinates(coordinates)?),
                )),
            };
            (emulated, params.contexts, params.user_contexts)
        }
        SetGeolocationOverrideParameters::Error(params) => (
            Some(browser::GeolocationEmulation::PositionUnavailable),
            params.contexts,
            params.user_contexts,
        ),
    };
    let targets =
        resolve_configuration_targets(state, contexts.as_ref(), user_contexts.as_ref()).await?;
    store_configuration(
        state,
        targets,
        Configuration::Emulation(EmulationUpdate::Geolocation(emulated)),
    )
    .await
}

// https://w3c.github.io/permissions/#webdriver-bidi
pub(crate) async fn set_permission(
    state: &Arc<BidiState>,
    params: SetPermissionParameters,
) -> BidiResult<EmptyResult> {
    if params.descriptor.name.is_empty() {
        return Err(BidiError::invalid_argument(
            "descriptor.name must be a non-empty string",
        ));
    }
    if let Some(raw) = &params.user_context {
        let Some(user_context) = UserContextId::parse(raw) else {
            return Err(BidiError::no_such_user_context(raw.clone()));
        };
        let known = state.browser.user_contexts().unwrap_or_default();
        if !known.contains(&user_context) {
            return Err(BidiError::no_such_user_context(raw.clone()));
        }
    }
    let sid = state.session_id().await;
    if let Some(sid) = sid {
        let mut guard = state.sessions.lock().await;
        if let Some(session) = guard.open.get_mut(&sid) {
            session
                .permissions
                .insert(params.descriptor.name, params.state.as_str().to_owned());
        }
    }
    Ok(EmptyResult::default())
}

// https://w3c.github.io/webdriver-bidi/#command-emulation-setForcedColorsModeThemeOverride
pub(crate) async fn set_forced_colors_mode_theme_override(
    state: &Arc<BidiState>,
    params: SetForcedColorsModeThemeOverrideParameters,
) -> BidiResult<EmptyResult> {
    let theme = match params.theme {
        Nullable::Null => None,
        Nullable::Value(ForcedColorsModeTheme::Light) => Some(browser::ForcedColorsTheme::Light),
        Nullable::Value(ForcedColorsModeTheme::Dark) => Some(browser::ForcedColorsTheme::Dark),
    };
    let targets = resolve_configuration_targets(
        state,
        params.contexts.as_ref(),
        params.user_contexts.as_ref(),
    )
    .await?;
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
    params: SetScreenOrientationOverrideParameters,
) -> BidiResult<EmptyResult> {
    let orientation = match params.screen_orientation {
        Nullable::Null => None,
        Nullable::Value(orientation) => {
            let natural_portrait = match orientation.natural {
                ScreenOrientationNatural::Portrait => true,
                ScreenOrientationNatural::Landscape => false,
            };
            let kind = match orientation.r#type {
                ScreenOrientationType::PortraitPrimary => browser::OrientationType::PortraitPrimary,
                ScreenOrientationType::PortraitSecondary => {
                    browser::OrientationType::PortraitSecondary
                }
                ScreenOrientationType::LandscapePrimary => {
                    browser::OrientationType::LandscapePrimary
                }
                ScreenOrientationType::LandscapeSecondary => {
                    browser::OrientationType::LandscapeSecondary
                }
            };
            Some(browser::ScreenOrientation::new(kind, natural_portrait))
        }
    };
    let targets = resolve_targets(
        state,
        params.contexts.as_ref(),
        params.user_contexts.as_ref(),
    )
    .await?;
    store_configuration(
        state,
        Some(targets),
        Configuration::Emulation(EmulationUpdate::ScreenOrientation(orientation)),
    )
    .await
}

// https://w3c.github.io/webdriver-bidi/#command-emulation-setMediaFeaturesOverride
fn insert_integer(
    features: &mut browser::MediaFeatures,
    feature: MediaFeature,
    value: Option<&Nullable<JsUint>>,
) {
    if let Some(Nullable::Value(value)) = value
        && let Some(value) = feature.integer_value(value.get())
    {
        features.insert(feature, value);
    }
}

// https://w3c.github.io/webdriver-bidi/#command-emulation-setMediaFeaturesOverride
fn insert_keyword<T>(
    features: &mut browser::MediaFeatures,
    feature: MediaFeature,
    value: Option<Nullable<T>>,
    keyword: fn(T) -> &'static str,
) {
    if let Some(Nullable::Value(value)) = value
        && let Some(value) = feature.keyword_value(keyword(value))
    {
        features.insert(feature, value);
    }
}

// https://w3c.github.io/webdriver-bidi/#command-emulation-setMediaFeaturesOverride
#[expect(
    clippy::too_many_lines,
    reason = "one conversion per media feature field keeps the generated table auditable"
)]
fn browser_media_features(
    features: bidi_protocol::emulation::MediaFeatures,
) -> browser::MediaFeatures {
    let mut converted = browser::MediaFeatures::new();
    insert_keyword(
        &mut converted,
        MediaFeature::AnyHover,
        features.any_hover,
        bidi_protocol::emulation::MediaFeaturesAnyHover::as_str,
    );
    insert_keyword(
        &mut converted,
        MediaFeature::AnyPointer,
        features.any_pointer,
        bidi_protocol::emulation::MediaFeaturesAnyPointer::as_str,
    );
    insert_integer(&mut converted, MediaFeature::Color, features.color.as_ref());
    insert_keyword(
        &mut converted,
        MediaFeature::ColorGamut,
        features.color_gamut,
        bidi_protocol::emulation::MediaFeaturesColorGamut::as_str,
    );
    insert_integer(
        &mut converted,
        MediaFeature::ColorIndex,
        features.color_index.as_ref(),
    );
    insert_keyword(
        &mut converted,
        MediaFeature::DisplayMode,
        features.display_mode,
        bidi_protocol::emulation::MediaFeaturesDisplayMode::as_str,
    );
    insert_keyword(
        &mut converted,
        MediaFeature::DynamicRange,
        features.dynamic_range,
        bidi_protocol::emulation::MediaFeaturesDynamicRange::as_str,
    );
    insert_keyword(
        &mut converted,
        MediaFeature::EnvironmentBlending,
        features.environment_blending,
        bidi_protocol::emulation::MediaFeaturesEnvironmentBlending::as_str,
    );
    insert_keyword(
        &mut converted,
        MediaFeature::ForcedColors,
        features.forced_colors,
        bidi_protocol::emulation::MediaFeaturesForcedColors::as_str,
    );
    if let Some(Nullable::Value(grid)) = features.grid {
        let value = match grid {
            bidi_protocol::emulation::MediaFeaturesGrid::V0 => 0,
            bidi_protocol::emulation::MediaFeaturesGrid::V1 => 1,
        };
        if let Some(value) = MediaFeature::Grid.integer_value(value) {
            converted.insert(MediaFeature::Grid, value);
        }
    }
    insert_integer(
        &mut converted,
        MediaFeature::HorizontalViewportSegments,
        features.horizontal_viewport_segments.as_ref(),
    );
    insert_keyword(
        &mut converted,
        MediaFeature::Hover,
        features.hover,
        bidi_protocol::emulation::MediaFeaturesHover::as_str,
    );
    insert_keyword(
        &mut converted,
        MediaFeature::InvertedColors,
        features.inverted_colors,
        bidi_protocol::emulation::MediaFeaturesInvertedColors::as_str,
    );
    insert_integer(
        &mut converted,
        MediaFeature::Monochrome,
        features.monochrome.as_ref(),
    );
    insert_keyword(
        &mut converted,
        MediaFeature::NavControls,
        features.nav_controls,
        bidi_protocol::emulation::MediaFeaturesNavControls::as_str,
    );
    insert_keyword(
        &mut converted,
        MediaFeature::OverflowBlock,
        features.overflow_block,
        bidi_protocol::emulation::MediaFeaturesOverflowBlock::as_str,
    );
    insert_keyword(
        &mut converted,
        MediaFeature::OverflowInline,
        features.overflow_inline,
        bidi_protocol::emulation::MediaFeaturesOverflowInline::as_str,
    );
    insert_keyword(
        &mut converted,
        MediaFeature::Pointer,
        features.pointer,
        bidi_protocol::emulation::MediaFeaturesPointer::as_str,
    );
    insert_keyword(
        &mut converted,
        MediaFeature::PrefersColorScheme,
        features.prefers_color_scheme,
        bidi_protocol::emulation::MediaFeaturesPrefersColorScheme::as_str,
    );
    insert_keyword(
        &mut converted,
        MediaFeature::PrefersContrast,
        features.prefers_contrast,
        bidi_protocol::emulation::MediaFeaturesPrefersContrast::as_str,
    );
    insert_keyword(
        &mut converted,
        MediaFeature::PrefersReducedData,
        features.prefers_reduced_data,
        bidi_protocol::emulation::MediaFeaturesPrefersReducedData::as_str,
    );
    insert_keyword(
        &mut converted,
        MediaFeature::PrefersReducedMotion,
        features.prefers_reduced_motion,
        bidi_protocol::emulation::MediaFeaturesPrefersReducedMotion::as_str,
    );
    insert_keyword(
        &mut converted,
        MediaFeature::PrefersReducedTransparency,
        features.prefers_reduced_transparency,
        bidi_protocol::emulation::MediaFeaturesPrefersReducedTransparency::as_str,
    );
    insert_keyword(
        &mut converted,
        MediaFeature::Scan,
        features.scan,
        bidi_protocol::emulation::MediaFeaturesScan::as_str,
    );
    insert_keyword(
        &mut converted,
        MediaFeature::Scripting,
        features.scripting,
        bidi_protocol::emulation::MediaFeaturesScripting::as_str,
    );
    insert_keyword(
        &mut converted,
        MediaFeature::Update,
        features.update,
        bidi_protocol::emulation::MediaFeaturesUpdate::as_str,
    );
    insert_integer(
        &mut converted,
        MediaFeature::VerticalViewportSegments,
        features.vertical_viewport_segments.as_ref(),
    );
    insert_keyword(
        &mut converted,
        MediaFeature::VideoColorGamut,
        features.video_color_gamut,
        bidi_protocol::emulation::MediaFeaturesVideoColorGamut::as_str,
    );
    insert_keyword(
        &mut converted,
        MediaFeature::VideoDynamicRange,
        features.video_dynamic_range,
        bidi_protocol::emulation::MediaFeaturesVideoDynamicRange::as_str,
    );
    converted
}

// https://w3c.github.io/webdriver-bidi/#command-emulation-setMediaFeaturesOverride
pub(crate) async fn set_media_features_override(
    state: &Arc<BidiState>,
    params: SetMediaFeaturesOverrideParameters,
) -> BidiResult<EmptyResult> {
    let features = match params.features {
        Nullable::Null => None,
        Nullable::Value(features) => Some(browser_media_features(features)),
    };
    let targets = resolve_configuration_targets(
        state,
        params.contexts.as_ref(),
        params.user_contexts.as_ref(),
    )
    .await?;
    store_configuration(
        state,
        targets,
        Configuration::Emulation(EmulationUpdate::MediaFeatures(features)),
    )
    .await
}

// https://w3c.github.io/webdriver-bidi/#command-emulation-setTouchOverride
pub(crate) async fn set_touch_override(
    state: &Arc<BidiState>,
    params: SetTouchOverrideParameters,
) -> BidiResult<EmptyResult> {
    let max_touch_points = match params.max_touch_points {
        Nullable::Null => None,
        Nullable::Value(max_touch_points) => {
            Some(u32::try_from(max_touch_points.get()).unwrap_or(u32::MAX))
        }
    };
    let targets = resolve_configuration_targets(
        state,
        params.contexts.as_ref(),
        params.user_contexts.as_ref(),
    )
    .await?;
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
        AgentOptions, Browser, BrowserConfig, BrowserOptions, IdentitySpec, MediaFeatureValue,
        MediaKeyword, NativeOptions, Profile, ProfilePersistence, RendererCallPolicy,
        RendererCarrier, RendererLink, TransportConfig, UserContextOptions,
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
            persistence: ProfilePersistence::memory(),
            transport: TransportConfig::native(NativeOptions::default()),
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
            persistence: ProfilePersistence::memory(),
            transport: TransportConfig::native(NativeOptions::default()),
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
        assert_eq!(error.code.as_str(), "no such user context");
        browser.close().await.expect("close");
    }

    // https://w3c.github.io/webdriver-bidi/#command-emulation-setGeolocationOverride
    #[test]
    fn geolocation_altitude_accuracy_requires_altitude() {
        let coordinates =
            |altitude: Option<Nullable<f64>>| bidi_protocol::emulation::GeolocationCoordinates {
                latitude: bidi_protocol::emulation::GeolocationCoordinatesLatitude::new(1.0)
                    .expect("latitude"),
                longitude: bidi_protocol::emulation::GeolocationCoordinatesLongitude::new(2.0)
                    .expect("longitude"),
                accuracy: None,
                altitude,
                altitude_accuracy: Some(Nullable::Value(
                    bidi_protocol::emulation::GeolocationCoordinatesAltitudeAccuracy::new(2.0)
                        .expect("accuracy"),
                )),
                heading: Some(Nullable::Value(
                    bidi_protocol::emulation::GeolocationCoordinatesHeading::new(10.0)
                        .expect("heading"),
                )),
                speed: None,
            };
        let error = geolocation_coordinates(coordinates(None))
            .expect_err("altitudeAccuracy without altitude");
        assert_eq!(error.message, "altitudeAccuracy requires altitude");
        let converted = geolocation_coordinates(coordinates(Some(Nullable::Value(3.0))))
            .expect("altitudeAccuracy with altitude");
        assert_eq!(
            converted.accuracy,
            browser::FiniteF64::new(1.0).expect("one")
        );
        assert_eq!(
            converted.altitude_accuracy,
            Some(browser::FiniteF64::new(2.0).expect("two"))
        );
        assert_eq!(
            converted.heading,
            Some(browser::FiniteF64::new(10.0).expect("heading"))
        );
    }

    // https://w3c.github.io/webdriver-bidi/#command-emulation-setMediaFeaturesOverride
    #[test]
    fn media_features_are_converted_into_the_typed_table() {
        let features = bidi_protocol::emulation::MediaFeatures {
            color: Some(Nullable::Value(JsUint::new(8).expect("eight"))),
            grid: Some(Nullable::Value(
                bidi_protocol::emulation::MediaFeaturesGrid::V1,
            )),
            hover: Some(Nullable::Value(
                bidi_protocol::emulation::MediaFeaturesHover::Hover,
            )),
            prefers_color_scheme: Some(Nullable::Null),
            ..Default::default()
        };
        assert_eq!(
            browser_media_features(features),
            browser::MediaFeatures::from([
                (MediaFeature::Color, MediaFeatureValue::Integer(8)),
                (MediaFeature::Grid, MediaFeatureValue::Integer(1)),
                (
                    MediaFeature::Hover,
                    MediaFeatureValue::Keyword(MediaKeyword::Hover)
                ),
            ])
        );
    }
}
