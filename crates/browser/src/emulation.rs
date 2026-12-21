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

#[cfg(test)]
mod tests {
    use super::{EmulationConfig, EmulationUpdate, Scoped, Target};
    use crate::actor::TabId;
    use crate::context::UserContextId;
    use crate::{MediaFeature, MediaFeatureValue, MediaKeyword};
    use std::collections::BTreeMap;

    fn context_id(name: &str) -> UserContextId {
        UserContextId::parse(name).expect("user context")
    }

    // https://w3c.github.io/webdriver-bidi/#get-webdriver-configuration-value
    #[test]
    fn resolve_prefers_the_tab_then_its_user_context_then_global() {
        let tab = TabId::new(1);
        let other = TabId::new(2);
        let user_context = context_id("work");
        let mut scoped = Scoped::default();
        assert_eq!(scoped.resolve(Some(tab), &user_context), None);
        scoped.store(Target::Global, Some("global"));
        scoped.store(Target::UserContext(user_context.clone()), Some("context"));
        scoped.store(Target::Tab(tab), Some("tab"));
        assert_eq!(scoped.resolve(Some(tab), &user_context), Some(&"tab"));
        assert_eq!(scoped.resolve(Some(other), &user_context), Some(&"context"));
        assert_eq!(
            scoped.resolve(Some(other), &context_id("guest")),
            Some(&"global")
        );
        scoped.store(Target::Tab(tab), None);
        assert_eq!(scoped.resolve(Some(tab), &user_context), Some(&"context"));
        scoped.store(Target::UserContext(user_context.clone()), None);
        assert_eq!(scoped.resolve(Some(tab), &user_context), Some(&"global"));
    }

    // https://w3c.github.io/webdriver-bidi/#get-webdriver-configuration-value
    #[test]
    fn forgetting_a_tab_or_user_context_drops_only_its_own_values() {
        let tab = TabId::new(1);
        let user_context = context_id("work");
        let mut scoped = Scoped::default();
        scoped.store(Target::Global, Some("global"));
        scoped.store(Target::UserContext(user_context.clone()), Some("context"));
        scoped.store(Target::Tab(tab), Some("tab"));
        scoped.forget_tab(tab);
        assert_eq!(scoped.resolve(Some(tab), &user_context), Some(&"context"));
        scoped.forget_user_context(&user_context);
        assert_eq!(scoped.resolve(Some(tab), &user_context), Some(&"global"));
    }

    // https://w3c.github.io/webdriver-bidi/#webdriver-bidi-scripting-is-enabled
    #[test]
    fn scripting_disabled_resolves_per_navigable_and_can_be_re_enabled() {
        let tab = TabId::new(1);
        let user_context = context_id("work");
        let mut config = EmulationConfig::default();
        assert!(!config.resolve(Some(tab), &user_context).scripting_disabled);
        config.store(
            Target::UserContext(user_context.clone()),
            EmulationUpdate::ScriptingDisabled(Some(true)),
        );
        assert!(config.resolve(Some(tab), &user_context).scripting_disabled);
        config.store(
            Target::Tab(tab),
            EmulationUpdate::ScriptingDisabled(Some(false)),
        );
        assert!(!config.resolve(Some(tab), &user_context).scripting_disabled);
        config.store(Target::Tab(tab), EmulationUpdate::ScriptingDisabled(None));
        assert!(config.resolve(Some(tab), &user_context).scripting_disabled);
    }

    // https://w3c.github.io/webdriver-bidi/#webdriver-bidi-csp-is-bypassed
    #[test]
    fn bypass_csp_resolves_per_navigable_and_can_be_unset() {
        let tab = TabId::new(1);
        let other = TabId::new(2);
        let user_context = context_id("work");
        let mut config = EmulationConfig::default();
        assert!(!config.resolve(Some(tab), &user_context).bypass_csp);
        config.store(
            Target::UserContext(user_context.clone()),
            EmulationUpdate::BypassCsp(Some(true)),
        );
        assert!(config.resolve(Some(tab), &user_context).bypass_csp);
        assert!(
            !config.resolve(Some(other), &context_id("guest")).bypass_csp,
            "a tab in another user context keeps CSP"
        );
        config.store(Target::Global, EmulationUpdate::BypassCsp(Some(true)));
        assert!(config.resolve(Some(other), &context_id("guest")).bypass_csp);
        config.store(Target::Global, EmulationUpdate::BypassCsp(None));
        config.store(
            Target::UserContext(user_context.clone()),
            EmulationUpdate::BypassCsp(None),
        );
        assert!(!config.resolve(Some(tab), &user_context).bypass_csp);
        assert!(!config.resolve(Some(other), &context_id("guest")).bypass_csp);
    }

    // https://w3c.github.io/webdriver-bidi/#webdriver-configuration-store
    #[test]
    fn forgetting_a_closed_tab_or_removed_user_context_clears_bypass_csp() {
        let tab = TabId::new(1);
        let other = TabId::new(2);
        let user_context = context_id("work");
        let mut config = EmulationConfig::default();
        config.store(Target::Global, EmulationUpdate::BypassCsp(Some(true)));
        config.store(
            Target::UserContext(user_context.clone()),
            EmulationUpdate::BypassCsp(Some(false)),
        );
        config.store(Target::Tab(tab), EmulationUpdate::BypassCsp(Some(true)));
        assert!(config.resolve(Some(tab), &user_context).bypass_csp);
        config.forget_tab(tab);
        assert!(
            !config.resolve(Some(tab), &user_context).bypass_csp,
            "the closed tab falls back to its user context value"
        );
        config.forget_user_context(&user_context);
        assert!(
            config.resolve(Some(other), &user_context).bypass_csp,
            "the removed user context falls back to the global value"
        );
    }

    // https://w3c.github.io/webdriver-bidi/#webdriver-bidi-emulated-language
    #[test]
    fn an_emulated_locale_follows_the_same_precedence() {
        let tab = TabId::new(1);
        let user_context = context_id("work");
        let mut config = EmulationConfig::default();
        let context_locale = net::LanguageTag::parse("de-DE").expect("locale");
        let tab_locale = net::LanguageTag::parse("fr-CA").expect("locale");
        config.store_locale(
            Target::UserContext(user_context.clone()),
            Some(context_locale.clone()),
        );
        assert_eq!(
            config.locale(Some(tab), &user_context),
            Some(context_locale)
        );
        config.store_locale(Target::Tab(tab), Some(tab_locale.clone()));
        assert_eq!(config.locale(Some(tab), &user_context), Some(tab_locale));
        config.store_locale(Target::Tab(tab), None);
        assert_eq!(
            config.locale(Some(tab), &user_context),
            Some(net::LanguageTag::parse("de-DE").expect("locale"))
        );
        config.forget_tab(tab);
        config.forget_user_context(&user_context);
        assert_eq!(config.locale(Some(tab), &user_context), None);
    }

    fn keyword(value: MediaKeyword) -> MediaFeatureValue {
        MediaFeatureValue::Keyword(value)
    }

    // https://w3c.github.io/webdriver-bidi/#webdriver-bidi-media-feature-value
    #[test]
    fn media_features_shadow_lower_scopes_as_a_whole_map() {
        let tab = TabId::new(1);
        let user_context = context_id("work");
        let mut config = EmulationConfig::default();
        config.store(
            Target::Global,
            EmulationUpdate::MediaFeatures(Some(BTreeMap::from([
                (MediaFeature::Color, MediaFeatureValue::Integer(8)),
                (MediaFeature::Monochrome, MediaFeatureValue::Integer(1)),
            ]))),
        );
        config.store(
            Target::UserContext(user_context.clone()),
            EmulationUpdate::MediaFeatures(Some(BTreeMap::from([(
                MediaFeature::Hover,
                keyword(MediaKeyword::None),
            )]))),
        );
        config.store(
            Target::Tab(tab),
            EmulationUpdate::MediaFeatures(Some(BTreeMap::from([(
                MediaFeature::Color,
                MediaFeatureValue::Integer(4),
            )]))),
        );
        let resolved = config.resolve(Some(tab), &user_context);
        assert_eq!(
            resolved.media_features,
            BTreeMap::from([(MediaFeature::Color, MediaFeatureValue::Integer(4))]),
            "the most specific map wins as a whole"
        );

        config.store(
            Target::Tab(tab),
            EmulationUpdate::MediaFeatures(Some(BTreeMap::new())),
        );
        assert!(
            config
                .resolve(Some(tab), &user_context)
                .media_features
                .is_empty(),
            "an empty map still shadows the less specific scopes"
        );

        config.store(Target::Tab(tab), EmulationUpdate::MediaFeatures(None));
        assert_eq!(
            config.resolve(Some(tab), &user_context).media_features,
            BTreeMap::from([(MediaFeature::Hover, keyword(MediaKeyword::None))]),
            "clearing the tab falls through to the user context"
        );
    }

    // https://w3c.github.io/webdriver-bidi/#webdriver-bidi-emulated-max-touch-points
    #[test]
    fn max_touch_points_fall_back_and_are_forgotten_per_scope() {
        let tab = TabId::new(1);
        let user_context = context_id("work");
        let mut config = EmulationConfig::default();
        config.store(Target::Global, EmulationUpdate::MaxTouchPoints(Some(6)));
        config.store(
            Target::UserContext(user_context.clone()),
            EmulationUpdate::MaxTouchPoints(Some(5)),
        );
        config.store(Target::Tab(tab), EmulationUpdate::MaxTouchPoints(Some(4)));
        assert_eq!(
            config.resolve(Some(tab), &user_context).max_touch_points,
            Some(4)
        );
        config.store(Target::Tab(tab), EmulationUpdate::MaxTouchPoints(None));
        assert_eq!(
            config.resolve(Some(tab), &user_context).max_touch_points,
            Some(5)
        );
        config.forget_tab(tab);
        assert_eq!(
            config.resolve(Some(tab), &user_context).max_touch_points,
            Some(5)
        );
        config.store(
            Target::UserContext(user_context.clone()),
            EmulationUpdate::MaxTouchPoints(None),
        );
        assert_eq!(
            config.resolve(Some(tab), &user_context).max_touch_points,
            Some(6)
        );
        config.forget_user_context(&user_context);
        assert_eq!(
            config.resolve(Some(tab), &user_context).max_touch_points,
            Some(6)
        );
        config.store(Target::Global, EmulationUpdate::MaxTouchPoints(None));
        assert_eq!(
            config.resolve(Some(tab), &user_context).max_touch_points,
            None
        );
    }

    // https://w3c.github.io/webdriver-bidi/#command-emulation-setNetworkConditions
    #[test]
    fn offline_conditions_follow_the_same_scope_precedence() {
        let tab = TabId::new(1);
        let other = TabId::new(2);
        let user_context = context_id("work");
        let mut config = EmulationConfig::default();
        assert!(!config.offline(Some(tab), &user_context));
        config.store(Target::Global, EmulationUpdate::Offline(Some(true)));
        assert!(config.offline(Some(tab), &user_context));
        assert!(
            config.resolve(Some(tab), &user_context).offline,
            "the renderer sees the offline state for navigator.onLine"
        );
        config.store(
            Target::UserContext(user_context.clone()),
            EmulationUpdate::Offline(Some(false)),
        );
        assert!(!config.offline(Some(tab), &user_context));
        config.store(Target::Tab(tab), EmulationUpdate::Offline(Some(true)));
        assert!(config.offline(Some(tab), &user_context));
        assert!(
            !config.offline(Some(other), &user_context),
            "a tab override does not leak to its user context"
        );
        config.store(Target::Tab(tab), EmulationUpdate::Offline(None));
        assert!(!config.offline(Some(tab), &user_context));
        config.store(
            Target::UserContext(user_context.clone()),
            EmulationUpdate::Offline(None),
        );
        assert!(config.offline(Some(tab), &user_context));
        config.store(Target::Global, EmulationUpdate::Offline(None));
        assert!(!config.offline(Some(tab), &user_context));
    }
}
