// https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, PoisonError, RwLock};

use ::extensions::{ExtensionId, ExtensionPackage, MatchPattern, Permission};
use dnr::{
    Extension, HostAccess, MatchedRule, Request, ResponseHeaders, Rule, RuleId, Ruleset, RulesetId,
    RulesetKind, parse_ruleset,
};
use serde_json::Value;
use url::Url;

// https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#constants
pub const GUARANTEED_MINIMUM_STATIC_RULES: usize = 30_000;
pub const MAX_NUMBER_OF_DYNAMIC_RULES: usize = 30_000;
pub const MAX_NUMBER_OF_UNSAFE_DYNAMIC_RULES: usize = 5_000;
pub const MAX_NUMBER_OF_SESSION_RULES: usize = 5_000;
pub const MAX_NUMBER_OF_UNSAFE_SESSION_RULES: usize = 5_000;
pub const MAX_NUMBER_OF_REGEX_RULES: usize = 1_000;
pub const MAX_NUMBER_OF_ENABLED_STATIC_RULESETS: usize = 50;
pub const MAX_NUMBER_OF_STATIC_RULESETS: usize = 100;

// https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/declarative_net_request/constants.h;l=297 — kMaxStaticRulesPerProfile
pub(crate) const MAX_STATIC_RULES_PER_PROFILE: usize = 300_000;
// https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/declarative_net_request/constants.h;l=300 — kMaxDisabledStaticRules
const MAX_DISABLED_STATIC_RULES: usize = 5_000;

pub const DYNAMIC_RULESET_ID: &str = "_dynamic";
pub const SESSION_RULESET_ID: &str = "_session";

#[derive(Debug, thiserror::Error)]
pub enum StaticRulesetError {
    #[error("static ruleset {ruleset} is not valid JSON")]
    InvalidJson { ruleset: String },
    #[error("static ruleset {ruleset} is not an array of rules")]
    NotAnArray { ruleset: String },
    #[error("static ruleset {ruleset}: {reason}")]
    InvalidRule { ruleset: String, reason: String },
    #[error("static ruleset {ruleset} is declared more than once")]
    Duplicate { ruleset: String },
    #[error("static ruleset id {ruleset} is reserved")]
    Reserved { ruleset: String },
    #[error(
        "the extension declares {count} static rulesets, more than {MAX_NUMBER_OF_STATIC_RULESETS}"
    )]
    TooMany { count: usize },
}

#[derive(Debug, thiserror::Error)]
pub enum DnrApiError {
    #[error("no extension {0} is installed")]
    UnknownExtension(ExtensionId),
    #[error("{message}")]
    InvalidRule { index: usize, message: String },
    #[error("rule id {0} is not unique")]
    DuplicateRuleId(RuleId),
    #[error("the extension has {count} {kind} rules, more than {limit}")]
    RuleLimit {
        kind: &'static str,
        count: usize,
        limit: usize,
    },
    #[error("the extension has {count} {kind} regular expression rules, more than {limit}")]
    RegexLimit {
        kind: &'static str,
        count: usize,
        limit: usize,
    },
    #[error("the extension has {count} unsafe {kind} rules, more than {limit}")]
    UnsafeLimit {
        kind: &'static str,
        count: usize,
        limit: usize,
    },
    #[error("the extension has no static ruleset {0}")]
    UnknownRuleset(String),
    #[error(
        "the extension would enable more than {MAX_NUMBER_OF_ENABLED_STATIC_RULESETS} static rulesets"
    )]
    TooManyEnabledRulesets,
    #[error("the extension would disable more than {MAX_DISABLED_STATIC_RULES} static rules")]
    TooManyDisabledStaticRules,
    #[error("extension profile write failed: {0}")]
    Persist(#[source] std::io::Error),
    #[error("declarative net request engine: {0}")]
    Engine(#[from] dnr::EngineError),
    #[error(transparent)]
    StaticRuleset(#[from] StaticRulesetError),
}

impl DnrApiError {
    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/declarative_net_request/constants.cc;l=100
    #[must_use]
    pub(crate) fn api_message(&self) -> String {
        match self {
            Self::UnknownExtension(_) => "Extension context invalidated.".to_owned(),
            Self::InvalidRule { message, .. } => message.clone(),
            Self::DuplicateRuleId(id) => format!("Rule with id {id} does not have a unique ID."),
            Self::RuleLimit { kind, .. } => match *kind {
                "dynamic" => "Dynamic rule count exceeded.".to_owned(),
                "session" => "Session rule count exceeded.".to_owned(),
                _ => "Rule count exceeded.".to_owned(),
            },
            Self::RegexLimit { kind, .. } => match *kind {
                "dynamic" => "Dynamic rule count for regex rules exceeded.".to_owned(),
                "session" => "Session rule count for regex rules exceeded.".to_owned(),
                _ => "Rule count for regex rules exceeded.".to_owned(),
            },
            Self::UnsafeLimit { kind, .. } => match *kind {
                "dynamic" => "Dynamic unsafe rule count exceeded.".to_owned(),
                "session" => "Session unsafe rule count exceeded.".to_owned(),
                _ => "Unsafe rule count exceeded.".to_owned(),
            },
            Self::UnknownRuleset(id) => format!("Invalid ruleset id: {id}."),
            Self::TooManyEnabledRulesets => {
                "The number of enabled static rulesets exceeds the enabled ruleset count limit."
                    .to_owned()
            }
            Self::TooManyDisabledStaticRules => {
                "The number of disabled static rules exceeds the disabled rule count limit."
                    .to_owned()
            }
            Self::Persist(_) | Self::Engine(_) | Self::StaticRuleset(_) => {
                "Internal error while updating dynamic rules.".to_owned()
            }
        }
    }

    #[must_use]
    pub(crate) fn enabled_rulesets_message(&self) -> String {
        match self {
            Self::Persist(_) | Self::Engine(_) | Self::StaticRuleset(_) => {
                "Internal error.".to_owned()
            }
            other => other.api_message(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RulesetSummary {
    pub id: String,
    pub enabled: bool,
    pub rule_count: usize,
}

#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(crate) struct PersistedDnr {
    pub(crate) install_order: u64,
    pub(crate) dynamic: Vec<Value>,
    pub(crate) enabled_static_rulesets: Vec<String>,
    pub(crate) disabled_static_rules: BTreeMap<String, Vec<u32>>,
}

struct StaticRuleset {
    id: RulesetId,
    path: String,
    rules: Option<Vec<Rule>>,
    enabled: bool,
    disabled: BTreeSet<RuleId>,
}

impl StaticRuleset {
    fn parsed(
        &mut self,
        package: &ExtensionPackage,
        base_url: &Url,
    ) -> Result<&[Rule], StaticRulesetError> {
        if self.rules.is_none() {
            let bytes =
                package
                    .resource(&self.path)
                    .ok_or_else(|| StaticRulesetError::InvalidRule {
                        ruleset: self.id.as_str().to_owned(),
                        reason: format!("missing file {}", self.path),
                    })?;
            let outcome = parse_ruleset(RulesetKind::Static, base_url, bytes);
            if outcome.ruleset_error == Some(dnr::RulesetError::InvalidJson) {
                return Err(StaticRulesetError::InvalidJson {
                    ruleset: self.id.as_str().to_owned(),
                });
            }
            if outcome.ruleset_error == Some(dnr::RulesetError::NotAnArray) {
                return Err(StaticRulesetError::NotAnArray {
                    ruleset: self.id.as_str().to_owned(),
                });
            }
            // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/declarative_net_request/ruleset_source.cc;l=140 — a static ruleset is indexed with no parse-error flag, so an invalid rule (an oversized regex, say) is skipped instead of failing the ruleset
            self.rules = Some(outcome.rules);
        }
        Ok(self.rules.as_deref().unwrap_or_default())
    }
}

#[derive(Default)]
struct RuleList {
    entries: Vec<Rule>,
}

impl RuleList {
    fn rules(&self) -> Vec<Rule> {
        self.entries.clone()
    }

    fn values(&self) -> Vec<Value> {
        self.entries.iter().map(Rule::to_value).collect()
    }

    fn update(&mut self, remove: &[RuleId], add: Vec<Rule>) {
        self.entries.retain(|entry| !remove.contains(&entry.id()));
        self.entries.extend(add);
    }
}

struct DnrRules {
    static_rulesets: Vec<StaticRuleset>,
    dynamic: RuleList,
    session: RuleList,
}

pub(crate) struct ExtensionDnr {
    id: ExtensionId,
    package: Arc<ExtensionPackage>,
    base_url: Url,
    install_order: AtomicU64,
    enabled: bool,
    host_permissions_always_required: bool,
    host_permissions: Vec<MatchPattern>,
    rules: RwLock<DnrRules>,
}

impl ExtensionDnr {
    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/declarative_net_request/rules_monitor_service.cc;l=156 — `declarativeNetRequest` grants implicit block and allow access; `declarativeNetRequestWithHostAccess` requires host access for every action
    pub(crate) fn for_package(
        package: Arc<ExtensionPackage>,
        api_permissions: impl Iterator<Item = Permission>,
        host_permissions: &[MatchPattern],
        install_order: u64,
    ) -> Result<Self, StaticRulesetError> {
        let permissions: Vec<Permission> = api_permissions.collect();
        let plain = permissions.contains(&Permission::DeclarativeNetRequest);
        let host_access = permissions.contains(&Permission::DeclarativeNetRequestWithHostAccess);
        let base_url = Url::parse(&format!("{}/", package.id().host()))
            .expect("an extension host is a valid url");
        let static_rulesets = static_rulesets(&package, &base_url)?;
        Ok(Self {
            id: package.id(),
            package,
            base_url,
            install_order: AtomicU64::new(install_order),
            enabled: plain || host_access,
            host_permissions_always_required: !plain && host_access,
            host_permissions: host_permissions.to_vec(),
            rules: RwLock::new(DnrRules {
                static_rulesets,
                dynamic: RuleList::default(),
                session: RuleList::default(),
            }),
        })
    }

    pub(crate) fn install_order(&self) -> u64 {
        self.install_order.load(Ordering::Acquire)
    }

    pub(crate) fn set_install_order(&self, order: u64) {
        self.install_order.store(order, Ordering::Release);
    }

    pub(crate) fn is_declarative(&self) -> bool {
        self.enabled
    }

    pub(crate) fn extension(&self) -> Result<Extension, StaticRulesetError> {
        let mut rules = self.rules.write().unwrap_or_else(PoisonError::into_inner);
        let mut rulesets = Vec::new();
        for static_ruleset in &mut rules.static_rulesets {
            if !static_ruleset.enabled {
                continue;
            }
            static_ruleset.parsed(&self.package, &self.base_url)?;
            let parsed = static_ruleset.rules.as_deref().unwrap_or_default();
            let disabled = &static_ruleset.disabled;
            rulesets.push(Ruleset::new(
                static_ruleset.id.clone(),
                RulesetKind::Static,
                parsed
                    .iter()
                    .filter(|rule| !disabled.contains(&rule.id()))
                    .cloned()
                    .collect(),
            ));
        }
        if !rules.dynamic.entries.is_empty() {
            rulesets.push(Ruleset::new(
                RulesetId::new(DYNAMIC_RULESET_ID),
                RulesetKind::Dynamic,
                rules.dynamic.rules(),
            ));
        }
        if !rules.session.entries.is_empty() {
            rulesets.push(Ruleset::new(
                RulesetId::new(SESSION_RULESET_ID),
                RulesetKind::Session,
                rules.session.rules(),
            ));
        }
        Ok(Extension::new(
            self.id,
            self.install_order(),
            rulesets,
            HostAccess::new(
                self.host_permissions_always_required,
                self.host_permissions.clone(),
            ),
        ))
    }

    pub(crate) fn get_dynamic_rules(&self) -> Vec<dnr::Rule> {
        self.rules
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .dynamic
            .entries
            .clone()
    }

    pub(crate) fn get_session_rules(&self) -> Vec<dnr::Rule> {
        self.rules
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .session
            .entries
            .clone()
    }

    pub(crate) fn update_dynamic_rules(
        &self,
        remove: &[RuleId],
        add: Vec<dnr::Rule>,
    ) -> Result<(), DnrApiError> {
        self.update_rules(RulesetKind::Dynamic, remove, add)
    }

    pub(crate) fn update_session_rules(
        &self,
        remove: &[RuleId],
        add: Vec<dnr::Rule>,
    ) -> Result<(), DnrApiError> {
        self.update_rules(RulesetKind::Session, remove, add)
    }

    // https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#method-updateDynamicRules
    fn update_rules(
        &self,
        kind: RulesetKind,
        remove: &[RuleId],
        add: Vec<dnr::Rule>,
    ) -> Result<(), DnrApiError> {
        let mut rules = self.rules.write().unwrap_or_else(PoisonError::into_inner);
        let (rule_limit, unsafe_limit) = match kind {
            RulesetKind::Dynamic => (
                MAX_NUMBER_OF_DYNAMIC_RULES,
                MAX_NUMBER_OF_UNSAFE_DYNAMIC_RULES,
            ),
            RulesetKind::Session => (
                MAX_NUMBER_OF_SESSION_RULES,
                MAX_NUMBER_OF_UNSAFE_SESSION_RULES,
            ),
            RulesetKind::Static => unreachable!("static rulesets are owned by the package"),
        };
        let (list, other) = match kind {
            RulesetKind::Dynamic => (&rules.dynamic, &rules.session),
            RulesetKind::Session => (&rules.session, &rules.dynamic),
            RulesetKind::Static => unreachable!("static rulesets are owned by the package"),
        };
        let removed = list
            .entries
            .iter()
            .filter(|entry| remove.contains(&entry.id()))
            .count();
        let total = list.entries.len() - removed + add.len();
        if total > rule_limit {
            return Err(DnrApiError::RuleLimit {
                kind: kind_name(kind),
                count: total,
                limit: rule_limit,
            });
        }
        // https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#method-updateDynamicRules — every added rule needs an id that is not already in the ruleset after the removals
        let mut ids: HashSet<RuleId> = list
            .entries
            .iter()
            .filter(|entry| !remove.contains(&entry.id()))
            .map(dnr::Rule::id)
            .collect();
        for entry in &add {
            if !ids.insert(entry.id()) {
                return Err(DnrApiError::DuplicateRuleId(entry.id()));
            }
        }
        // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/declarative_net_request/rules_monitor_service.cc;l=781 — the regex limit is shared between the dynamic and session rulesets
        let regex = other
            .entries
            .iter()
            .filter(|entry| entry.uses_regex())
            .count()
            + list
                .entries
                .iter()
                .filter(|entry| !remove.contains(&entry.id()) && entry.uses_regex())
                .count()
            + add.iter().filter(|entry| entry.uses_regex()).count();
        let unsafe_rules = list
            .entries
            .iter()
            .filter(|entry| !remove.contains(&entry.id()))
            .chain(add.iter())
            .filter(|entry| !entry.is_safe())
            .count();
        if regex > MAX_NUMBER_OF_REGEX_RULES {
            return Err(DnrApiError::RegexLimit {
                kind: kind_name(kind),
                count: regex,
                limit: MAX_NUMBER_OF_REGEX_RULES,
            });
        }
        if unsafe_rules > unsafe_limit {
            return Err(DnrApiError::UnsafeLimit {
                kind: kind_name(kind),
                count: unsafe_rules,
                limit: unsafe_limit,
            });
        }
        match kind {
            RulesetKind::Dynamic => rules.dynamic.update(remove, add),
            RulesetKind::Session => rules.session.update(remove, add),
            RulesetKind::Static => unreachable!("static rulesets are owned by the package"),
        }
        Ok(())
    }

    pub(crate) fn static_rulesets(&self) -> Result<Vec<RulesetSummary>, StaticRulesetError> {
        let mut rules = self.rules.write().unwrap_or_else(PoisonError::into_inner);
        let mut summaries = Vec::with_capacity(rules.static_rulesets.len());
        for ruleset in &mut rules.static_rulesets {
            ruleset.parsed(&self.package, &self.base_url)?;
            summaries.push(RulesetSummary {
                id: ruleset.id.as_str().to_owned(),
                enabled: ruleset.enabled,
                rule_count: ruleset.rules.as_ref().map_or(0, Vec::len),
            });
        }
        Ok(summaries)
    }

    pub(crate) fn enabled_static_ruleset_ids(&self) -> Vec<String> {
        self.rules
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .static_rulesets
            .iter()
            .filter(|ruleset| ruleset.enabled)
            .map(|ruleset| ruleset.id.as_str().to_owned())
            .collect()
    }

    // https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#method-updateEnabledRulesets
    pub(crate) fn update_enabled_rulesets(
        &self,
        enable: &[String],
        disable: &[String],
    ) -> Result<(), DnrApiError> {
        let mut rules = self.rules.write().unwrap_or_else(PoisonError::into_inner);
        for id in enable.iter().chain(disable) {
            if !rules
                .static_rulesets
                .iter()
                .any(|ruleset| ruleset.id.as_str() == id)
            {
                return Err(DnrApiError::UnknownRuleset(id.clone()));
            }
        }
        // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/declarative_net_request/declarative_net_request_api.cc;l=416 — an id in both lists is enabled
        let enabled_after = rules
            .static_rulesets
            .iter()
            .filter(|ruleset| {
                if enable.iter().any(|id| id == ruleset.id.as_str()) {
                    true
                } else if disable.iter().any(|id| id == ruleset.id.as_str()) {
                    false
                } else {
                    ruleset.enabled
                }
            })
            .count();
        if enabled_after > MAX_NUMBER_OF_ENABLED_STATIC_RULESETS {
            return Err(DnrApiError::TooManyEnabledRulesets);
        }
        for ruleset in &mut rules.static_rulesets {
            if enable.iter().any(|id| id == ruleset.id.as_str()) {
                ruleset.parsed(&self.package, &self.base_url)?;
            }
        }
        for ruleset in &mut rules.static_rulesets {
            if enable.iter().any(|id| id == ruleset.id.as_str()) {
                ruleset.enabled = true;
            } else if disable.iter().any(|id| id == ruleset.id.as_str()) {
                ruleset.enabled = false;
            }
        }
        Ok(())
    }

    // https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#method-updateStaticRules
    pub(crate) fn update_static_rules(
        &self,
        ruleset_id: &str,
        disable: &[RuleId],
        enable: &[RuleId],
    ) -> Result<bool, DnrApiError> {
        let mut rules = self.rules.write().unwrap_or_else(PoisonError::into_inner);
        let Some(index) = rules
            .static_rulesets
            .iter()
            .position(|ruleset| ruleset.id.as_str() == ruleset_id)
        else {
            return Err(DnrApiError::UnknownRuleset(ruleset_id.to_owned()));
        };
        // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/declarative_net_request/prefs_helper.cc;l=163 — disable wins over enable for the same id
        let mut disabled = rules.static_rulesets[index].disabled.clone();
        for id in enable {
            disabled.remove(id);
        }
        for id in disable {
            disabled.insert(*id);
        }
        if disabled == rules.static_rulesets[index].disabled {
            return Ok(false);
        }
        let total = disabled.len()
            + rules
                .static_rulesets
                .iter()
                .enumerate()
                .filter(|(other, _)| *other != index)
                .map(|(_, ruleset)| ruleset.disabled.len())
                .sum::<usize>();
        if total > MAX_DISABLED_STATIC_RULES {
            return Err(DnrApiError::TooManyDisabledStaticRules);
        }
        rules.static_rulesets[index].disabled = disabled;
        Ok(true)
    }

    // https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#method-getDisabledRuleIds
    pub(crate) fn disabled_rule_ids(&self, ruleset_id: &str) -> Result<Vec<RuleId>, DnrApiError> {
        self.rules
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .static_rulesets
            .iter()
            .find(|ruleset| ruleset.id.as_str() == ruleset_id)
            .map(|ruleset| ruleset.disabled.iter().copied().collect())
            .ok_or_else(|| DnrApiError::UnknownRuleset(ruleset_id.to_owned()))
    }

    pub(crate) fn enabled_static_rule_count(&self) -> Result<usize, StaticRulesetError> {
        let mut rules = self.rules.write().unwrap_or_else(PoisonError::into_inner);
        let mut total = 0;
        for ruleset in &mut rules.static_rulesets {
            if !ruleset.enabled {
                continue;
            }
            let parsed = ruleset.parsed(&self.package, &self.base_url)?.len();
            total += parsed.saturating_sub(ruleset.disabled.len());
        }
        Ok(total)
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/declarative_net_request/declarative_net_request_api.cc;l=937
    pub(crate) fn test_match_outcome(
        &self,
        request: &Request,
        response_headers: Option<&ResponseHeaders>,
    ) -> Result<Vec<MatchedRule>, DnrApiError> {
        let engine = dnr::Engine::new(vec![self.extension()?])?;
        let frames = dnr::FrameState::new();
        let mut state = dnr::RequestState::new();
        let before = StageRules::new(engine.evaluate(request, &frames, &mut state));
        let mut before_rules = before.rules;
        let Some(response_headers) = response_headers else {
            return Ok(before_rules);
        };
        if before.intercepted {
            return Ok(before_rules);
        }
        let response = StageRules::new(engine.evaluate_response(
            request,
            response_headers,
            &frames,
            &mut state,
        ));
        before_rules.retain(|rule| rule.priority >= response.allow_priority.unwrap_or(0));
        let response_rules = response.rules;
        if before_rules.is_empty() || response.intercepted {
            return Ok(response_rules);
        }
        if response_rules.is_empty() {
            return Ok(before_rules);
        }
        if before.allow_priority.is_some() {
            return Ok(response_rules);
        }
        if response.allow_priority.is_some() {
            return Ok(before_rules);
        }
        let mut merged = before_rules;
        merged.extend(response_rules);
        merged.sort_by_key(|rule| std::cmp::Reverse(rule.priority));
        Ok(merged)
    }

    pub(crate) fn persisted(&self) -> PersistedDnr {
        let rules = self.rules.read().unwrap_or_else(PoisonError::into_inner);
        PersistedDnr {
            install_order: self.install_order(),
            dynamic: rules.dynamic.values(),
            enabled_static_rulesets: rules
                .static_rulesets
                .iter()
                .filter(|ruleset| ruleset.enabled)
                .map(|ruleset| ruleset.id.as_str().to_owned())
                .collect(),
            disabled_static_rules: rules
                .static_rulesets
                .iter()
                .filter(|ruleset| !ruleset.disabled.is_empty())
                .map(|ruleset| {
                    (
                        ruleset.id.as_str().to_owned(),
                        ruleset.disabled.iter().map(|id| id.get()).collect(),
                    )
                })
                .collect(),
        }
    }

    pub(crate) fn restore(&self, persisted: &PersistedDnr) {
        self.set_install_order(persisted.install_order);
        let added =
            match parse_added_rules(RulesetKind::Dynamic, &self.base_url, &persisted.dynamic) {
                Ok(added) => added,
                Err(error) => {
                    logging::warn!(
                        target: "browser::extension",
                        "ignoring stored dynamic rules for {}: {error}",
                        self.id
                    );
                    return;
                }
            };
        let mut rules = self.rules.write().unwrap_or_else(PoisonError::into_inner);
        rules.dynamic.entries = added;
        for ruleset in &mut rules.static_rulesets {
            ruleset.enabled = persisted
                .enabled_static_rulesets
                .iter()
                .any(|id| id == ruleset.id.as_str());
            ruleset.disabled = persisted
                .disabled_static_rules
                .get(ruleset.id.as_str())
                .map_or_else(BTreeSet::new, |ids| {
                    ids.iter().filter_map(|id| RuleId::new(*id)).collect()
                });
        }
    }
}

struct StageRules {
    rules: Vec<MatchedRule>,
    allow_priority: Option<u32>,
    intercepted: bool,
}

impl StageRules {
    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/declarative_net_request/declarative_net_request_api.cc;l=1088 — a stage reports either its single action or its modifyHeaders rules, never both
    fn new(evaluation: dnr::Evaluation) -> Self {
        let dnr::Evaluation {
            action,
            mut matched_rules,
            ..
        } = evaluation;
        let allow = action.as_ref().is_some_and(dnr::ActionMatch::is_allow);
        let allow_priority = if allow && matched_rules.len() == 1 {
            action.as_ref().map(|action| action.priority)
        } else {
            None
        };
        if allow && matched_rules.len() > 1 {
            matched_rules.remove(0);
        }
        Self {
            rules: matched_rules,
            allow_priority,
            intercepted: action
                .as_ref()
                .is_some_and(dnr::ActionMatch::is_request_modifying),
        }
    }
}

fn parse_added_rules(
    kind: RulesetKind,
    base_url: &Url,
    add: &[Value],
) -> Result<Vec<dnr::Rule>, DnrApiError> {
    dnr::parse_rule_values(kind, base_url, add).map_err(|error| DnrApiError::InvalidRule {
        index: error.index,
        message: error.api_message(),
    })
}

// https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/declarative_net_request/rules_monitor_service.cc;l=581 — only an enabled ruleset is loaded at extension load; a disabled one is parsed when updateEnabledRulesets enables it
fn static_rulesets(
    package: &ExtensionPackage,
    base_url: &Url,
) -> Result<Vec<StaticRuleset>, StaticRulesetError> {
    let resources = &package.manifest().declarative_net_request;
    if resources.len() > MAX_NUMBER_OF_STATIC_RULESETS {
        return Err(StaticRulesetError::TooMany {
            count: resources.len(),
        });
    }
    let mut seen = HashSet::new();
    let mut parsed = Vec::with_capacity(resources.len());
    for resource in resources {
        if resource.id == DYNAMIC_RULESET_ID || resource.id == SESSION_RULESET_ID {
            return Err(StaticRulesetError::Reserved {
                ruleset: resource.id.clone(),
            });
        }
        if !seen.insert(resource.id.clone()) {
            return Err(StaticRulesetError::Duplicate {
                ruleset: resource.id.clone(),
            });
        }
        if package.resource(&resource.path).is_none() {
            return Err(StaticRulesetError::InvalidRule {
                ruleset: resource.id.clone(),
                reason: format!("missing file {}", resource.path),
            });
        }
        let mut ruleset = StaticRuleset {
            id: RulesetId::new(resource.id.clone()),
            path: resource.path.clone(),
            rules: None,
            enabled: resource.enabled,
            disabled: BTreeSet::new(),
        };
        if ruleset.enabled {
            ruleset.parsed(package, base_url)?;
        }
        parsed.push(ruleset);
    }
    Ok(parsed)
}

fn kind_name(kind: RulesetKind) -> &'static str {
    match kind {
        RulesetKind::Static => "static",
        RulesetKind::Dynamic => "dynamic",
        RulesetKind::Session => "session",
    }
}
