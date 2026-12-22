use std::collections::{BTreeMap, HashMap};

use crate::actor::TabId;
use crate::context::UserContextId;

// https://w3c.github.io/webdriver-bidi/#store-webdriver-configuration
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Global,
    UserContext(UserContextId),
    Tab(TabId),
}

// https://w3c.github.io/webdriver-bidi/#get-webdriver-configuration-value
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Scoped<T> {
    global: Option<T>,
    user_contexts: HashMap<UserContextId, T>,
    tabs: HashMap<TabId, T>,
}

impl<T> Default for Scoped<T> {
    fn default() -> Self {
        Self {
            global: None,
            user_contexts: HashMap::new(),
            tabs: HashMap::new(),
        }
    }
}

impl<T> Scoped<T> {
    // https://w3c.github.io/webdriver-bidi/#store-webdriver-configuration
    pub(crate) fn store(&mut self, target: Target, value: Option<T>) {
        match (target, value) {
            (Target::Global, value) => self.global = value,
            (Target::UserContext(user_context), Some(value)) => {
                self.user_contexts.insert(user_context, value);
            }
            (Target::UserContext(user_context), None) => {
                self.user_contexts.remove(&user_context);
            }
            (Target::Tab(tab), Some(value)) => {
                self.tabs.insert(tab, value);
            }
            (Target::Tab(tab), None) => {
                self.tabs.remove(&tab);
            }
        }
    }

    // https://w3c.github.io/webdriver-bidi/#get-webdriver-configuration-value
    #[must_use]
    pub(crate) fn resolve(&self, tab: Option<TabId>, user_context: &UserContextId) -> Option<&T> {
        tab.and_then(|tab| self.tabs.get(&tab))
            .or_else(|| self.user_contexts.get(user_context))
            .or(self.global.as_ref())
    }

    pub(crate) fn forget_tab(&mut self, tab: TabId) {
        self.tabs.remove(&tab);
    }

    pub(crate) fn forget_user_context(&mut self, user_context: &UserContextId) {
        self.user_contexts.remove(user_context);
    }
}

// https://w3c.github.io/webdriver-bidi/#webdriver-bidi-media-feature-value
pub type MediaFeatures = BTreeMap<renderer::MediaFeature, renderer::MediaFeatureValue>;

// https://w3c.github.io/webdriver-bidi/#module-emulation
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EmulationUpdate {
    // https://w3c.github.io/webdriver-bidi/#command-emulation-setScriptingEnabled
    ScriptingDisabled(Option<bool>),
    // https://w3c.github.io/webdriver-bidi/#command-emulation-setGeolocationOverride
    Geolocation(Option<renderer::GeolocationEmulation>),
    // https://w3c.github.io/webdriver-bidi/#command-emulation-setScreenOrientationOverride
    ScreenOrientation(Option<renderer::ScreenOrientation>),
    // https://w3c.github.io/webdriver-bidi/#command-emulation-setForcedColorsModeThemeOverride
    ForcedColors(Option<renderer::ForcedColorsTheme>),
    // https://w3c.github.io/webdriver-bidi/#webdriver-bidi-csp-is-bypassed
    BypassCsp(Option<bool>),
    // https://w3c.github.io/webdriver-bidi/#command-emulation-setMediaFeaturesOverride
    MediaFeatures(Option<MediaFeatures>),
    // https://w3c.github.io/webdriver-bidi/#command-emulation-setTouchOverride
    MaxTouchPoints(Option<u32>),
    // https://w3c.github.io/webdriver-bidi/#command-emulation-setNetworkConditions
    Offline(Option<bool>),
}

impl EmulationUpdate {
    // https://w3c.github.io/webdriver-bidi/#webdriver-configuration — clearing a stored value unset that configuration for its target
    #[must_use]
    pub fn cleared(&self) -> Self {
        match self {
            Self::ScriptingDisabled(_) => Self::ScriptingDisabled(None),
            Self::Geolocation(_) => Self::Geolocation(None),
            Self::ScreenOrientation(_) => Self::ScreenOrientation(None),
            Self::ForcedColors(_) => Self::ForcedColors(None),
            Self::BypassCsp(_) => Self::BypassCsp(None),
            Self::MediaFeatures(_) => Self::MediaFeatures(None),
            Self::MaxTouchPoints(_) => Self::MaxTouchPoints(None),
            Self::Offline(_) => Self::Offline(None),
        }
    }
}

// https://w3c.github.io/webdriver-bidi/#webdriver-configuration
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EmulationConfig {
    // https://w3c.github.io/webdriver-bidi/#scripting-enabled-overrides-map
    scripting_disabled: Scoped<bool>,
    // https://w3c.github.io/webdriver-bidi/#geolocation-override-configuration
    geolocation: Scoped<renderer::GeolocationEmulation>,
    // https://w3c.github.io/webdriver-bidi/#screen-orientation-overrides-map
    screen_orientation: Scoped<renderer::ScreenOrientation>,
    // https://w3c.github.io/webdriver-bidi/#forced-colors-mode-theme-override-configuration
    forced_colors: Scoped<renderer::ForcedColorsTheme>,
    // https://w3c.github.io/webdriver-bidi/#locale-overrides-map
    locale: Scoped<net::LanguageTag>,
    // https://w3c.github.io/webdriver-bidi/#bypass-csp-configuration
    bypass_csp: Scoped<bool>,
    // https://w3c.github.io/webdriver-bidi/#media-features-override-configuration
    media_features: Scoped<MediaFeatures>,
    // https://w3c.github.io/webdriver-bidi/#session-emulated-maxtouchpoints
    max_touch_points: Scoped<u32>,
    // https://w3c.github.io/webdriver-bidi/#emulated-network-conditions-struct
    offline: Scoped<bool>,
    // https://w3c.github.io/webdriver-bidi/#session-emulated-user-agent
    identity: Scoped<net::ValidIdentity>,
}

impl EmulationConfig {
    // https://w3c.github.io/webdriver-bidi/#store-webdriver-configuration
    pub(crate) fn store(&mut self, target: Target, update: EmulationUpdate) {
        match update {
            EmulationUpdate::ScriptingDisabled(disabled) => {
                self.scripting_disabled.store(target, disabled);
            }
            EmulationUpdate::Geolocation(geolocation) => {
                self.geolocation.store(target, geolocation);
            }
            EmulationUpdate::ScreenOrientation(orientation) => {
                self.screen_orientation.store(target, orientation);
            }
            EmulationUpdate::ForcedColors(theme) => self.forced_colors.store(target, theme),
            EmulationUpdate::BypassCsp(bypass) => self.bypass_csp.store(target, bypass),
            EmulationUpdate::MediaFeatures(features) => {
                self.media_features.store(target, features);
            }
            EmulationUpdate::MaxTouchPoints(points) => {
                self.max_touch_points.store(target, points);
            }
            EmulationUpdate::Offline(offline) => {
                self.offline.store(target, offline);
            }
        }
    }

    // https://w3c.github.io/webdriver-bidi/#webdriver-bidi-network-is-offline
    #[must_use]
    pub(crate) fn offline(&self, tab: Option<TabId>, user_context: &UserContextId) -> bool {
        self.offline
            .resolve(tab, user_context)
            .copied()
            .unwrap_or(false)
    }

    // https://w3c.github.io/webdriver-bidi/#command-emulation-setUserAgentOverride
    pub(crate) fn store_identity(&mut self, target: Target, identity: Option<net::ValidIdentity>) {
        self.identity.store(target, identity);
    }

    // https://w3c.github.io/webdriver-bidi/#get-webdriver-configuration-value
    #[must_use]
    pub(crate) fn identity(&self, user_context: &UserContextId) -> Option<net::ValidIdentity> {
        self.identity.resolve(None, user_context).cloned()
    }

    // https://w3c.github.io/webdriver-bidi/#store-webdriver-configuration
    pub(crate) fn store_locale(&mut self, target: Target, locale: Option<net::LanguageTag>) {
        self.locale.store(target, locale);
    }

    // https://w3c.github.io/webdriver-bidi/#get-webdriver-configuration-value
    #[must_use]
    pub(crate) fn resolve(
        &self,
        tab: Option<TabId>,
        user_context: &UserContextId,
    ) -> renderer::Emulation {
        // https://w3c.github.io/webdriver-bidi/#webdriver-bidi-scripting-is-enabled
        let scripting_disabled = self
            .scripting_disabled
            .resolve(tab, user_context)
            .copied()
            .unwrap_or(false);
        renderer::Emulation {
            scripting_disabled,
            geolocation: self.geolocation.resolve(tab, user_context).cloned(),
            screen_orientation: self.screen_orientation.resolve(tab, user_context).copied(),
            forced_colors: self.forced_colors.resolve(tab, user_context).copied(),
            bypass_csp: self
                .bypass_csp
                .resolve(tab, user_context)
                .copied()
                .unwrap_or(false),
            media_features: self
                .media_features
                .resolve(tab, user_context)
                .cloned()
                .unwrap_or_default(),
            max_touch_points: self.max_touch_points.resolve(tab, user_context).copied(),
            offline: self.offline(tab, user_context),
        }
    }

    // https://w3c.github.io/webdriver-bidi/#webdriver-bidi-emulated-language
    #[must_use]
    pub(crate) fn locale(
        &self,
        tab: Option<TabId>,
        user_context: &UserContextId,
    ) -> Option<net::LanguageTag> {
        self.locale.resolve(tab, user_context).cloned()
    }

    pub(crate) fn forget_tab(&mut self, tab: TabId) {
        self.scripting_disabled.forget_tab(tab);
        self.geolocation.forget_tab(tab);
        self.screen_orientation.forget_tab(tab);
        self.forced_colors.forget_tab(tab);
        self.locale.forget_tab(tab);
        self.bypass_csp.forget_tab(tab);
        self.media_features.forget_tab(tab);
        self.max_touch_points.forget_tab(tab);
        self.offline.forget_tab(tab);
    }

    pub(crate) fn forget_user_context(&mut self, user_context: &UserContextId) {
        self.scripting_disabled.forget_user_context(user_context);
        self.geolocation.forget_user_context(user_context);
        self.screen_orientation.forget_user_context(user_context);
        self.forced_colors.forget_user_context(user_context);
        self.locale.forget_user_context(user_context);
        self.bypass_csp.forget_user_context(user_context);
        self.media_features.forget_user_context(user_context);
        self.max_touch_points.forget_user_context(user_context);
        self.offline.forget_user_context(user_context);
    }
}
