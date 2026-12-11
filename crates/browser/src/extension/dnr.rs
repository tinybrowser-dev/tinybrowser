// https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest

use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{PoisonError, RwLock};

use ::extensions::{ExtensionId, ExtensionPackage, MatchPattern, Permission};
use dnr::{Extension, HostAccess, Rule, RuleId, Ruleset, RulesetId, RulesetKind, parse_ruleset};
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
    #[error("rule at index {index}: {reason}")]
    InvalidRule { index: usize, reason: String },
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
    #[error("static ruleset {0} is specified as both enabled and disabled")]
    ConflictingRuleset(String),
    #[error(
        "the extension would enable more than {MAX_NUMBER_OF_ENABLED_STATIC_RULESETS} static rulesets"
    )]
    TooManyEnabledRulesets,
    #[error("extension profile write failed: {0}")]
    Persist(#[source] std::io::Error),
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
}

struct StaticRuleset {
    id: RulesetId,
    rules: Vec<Rule>,
    enabled: bool,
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
        package: &ExtensionPackage,
        api_permissions: impl Iterator<Item = Permission>,
        host_permissions: &[MatchPattern],
        install_order: u64,
    ) -> Result<Self, StaticRulesetError> {
        let permissions: Vec<Permission> = api_permissions.collect();
        let plain = permissions.contains(&Permission::DeclarativeNetRequest);
        let host_access = permissions.contains(&Permission::DeclarativeNetRequestWithHostAccess);
        let base_url = Url::parse(&format!("{}/", package.id().host()))
            .expect("an extension host is a valid url");
        let static_rulesets = static_rulesets(package, &base_url)?;
        Ok(Self {
            id: package.id(),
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

    pub(crate) fn extension(&self) -> Extension {
        let rules = self.rules.read().unwrap_or_else(PoisonError::into_inner);
        let mut rulesets = Vec::new();
        for static_ruleset in &rules.static_rulesets {
            if static_ruleset.enabled {
                rulesets.push(Ruleset::new(
                    static_ruleset.id.clone(),
                    RulesetKind::Static,
                    static_ruleset.rules.clone(),
                ));
            }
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
        Extension::new(
            self.id,
            self.install_order(),
            rulesets,
            HostAccess::new(
                self.host_permissions_always_required,
                self.host_permissions.clone(),
            ),
        )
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
        let (list, rule_limit, unsafe_limit) = match kind {
            RulesetKind::Dynamic => (
                &mut rules.dynamic,
                MAX_NUMBER_OF_DYNAMIC_RULES,
                MAX_NUMBER_OF_UNSAFE_DYNAMIC_RULES,
            ),
            RulesetKind::Session => (
                &mut rules.session,
                MAX_NUMBER_OF_SESSION_RULES,
                MAX_NUMBER_OF_UNSAFE_SESSION_RULES,
            ),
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
        let mut regex = 0;
        let mut unsafe_rules = 0;
        for entry in list
            .entries
            .iter()
            .filter(|entry| !remove.contains(&entry.id()))
            .chain(add.iter())
        {
            if entry.uses_regex() {
                regex += 1;
            }
            if !entry.is_safe() {
                unsafe_rules += 1;
            }
        }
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
        list.update(remove, add);
        Ok(())
    }

    pub(crate) fn static_rulesets(&self) -> Vec<RulesetSummary> {
        self.rules
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .static_rulesets
            .iter()
            .map(|ruleset| RulesetSummary {
                id: ruleset.id.as_str().to_owned(),
                enabled: ruleset.enabled,
                rule_count: ruleset.rules.len(),
            })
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
        for id in enable {
            if disable.iter().any(|disabled| disabled == id) {
                return Err(DnrApiError::ConflictingRuleset(id.clone()));
            }
        }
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
                ruleset.enabled = true;
            } else if disable.iter().any(|id| id == ruleset.id.as_str()) {
                ruleset.enabled = false;
            }
        }
        Ok(())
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
        reason: error.reason.to_string(),
    })
}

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
        let bytes =
            package
                .resource(&resource.path)
                .ok_or_else(|| StaticRulesetError::InvalidRule {
                    ruleset: resource.id.clone(),
                    reason: format!("missing file {}", resource.path),
                })?;
        let outcome = parse_ruleset(RulesetKind::Static, base_url, bytes);
        if outcome.ruleset_error == Some(dnr::RulesetError::InvalidJson) {
            return Err(StaticRulesetError::InvalidJson {
                ruleset: resource.id.clone(),
            });
        }
        if outcome.ruleset_error == Some(dnr::RulesetError::NotAnArray) {
            return Err(StaticRulesetError::NotAnArray {
                ruleset: resource.id.clone(),
            });
        }
        if let Some(error) = outcome.errors.first() {
            return Err(StaticRulesetError::InvalidRule {
                ruleset: resource.id.clone(),
                reason: error.to_string(),
            });
        }
        parsed.push(StaticRuleset {
            id: RulesetId::new(resource.id.clone()),
            rules: outcome.rules,
            enabled: resource.enabled,
        });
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
