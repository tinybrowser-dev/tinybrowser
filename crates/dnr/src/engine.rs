// https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#rule-evaluation

use std::borrow::Cow;
use std::collections::HashMap;
use std::fmt;

use url::Url;

use cookies::registrable_domain;
use extensions::{ExtensionId, MatchPattern};

use crate::headers::{
    HeaderList, HeaderOperationRecord, HeaderTarget, request_append_separator,
    response_append_separator,
};
use crate::index::{DomainKey, MatcherIndex, PatternIndex, RuleRef, Stage, StageIndex};
use crate::json::{Ruleset, RulesetId};
use crate::rule::{
    Action, ComponentChange, Filter, MatchInput, Method, MethodBits, MethodMask, ModifyHeaderInfo,
    PortChange, QueryChange, QueryTransform, Redirect, ResourceType, Rule, RuleId, TypeBits,
    UrlTransform,
};
use crate::url_filter::ngrams_of;

// https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#property-RuleCondition-urlFilter
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ResponseHeaders {
    entries: HeaderList,
}

impl ResponseHeaders {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn from_pairs<I, K, V>(pairs: I) -> Self
    where
        I: IntoIterator<Item = (K, V)>,
        K: Into<String>,
        V: Into<String>,
    {
        Self {
            entries: HeaderList::from_pairs(pairs),
        }
    }

    pub fn push(&mut self, name: impl Into<String>, value: impl Into<String>) {
        self.entries.push(name, value);
    }

    #[must_use]
    pub fn has(&self, header: &str) -> bool {
        self.entries.has(header)
    }

    pub fn values<'a>(&'a self, header: &'a str) -> impl Iterator<Item = &'a str> + 'a {
        self.entries.values(header)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FrameId(u64);

impl FrameId {
    #[must_use]
    pub fn new(id: u64) -> Self {
        Self(id)
    }

    #[must_use]
    pub fn get(self) -> u64 {
        self.0
    }
}

// https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#type-MatchedRule
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MatchedRule {
    pub extension: ExtensionId,
    pub ruleset: RulesetId,
    pub rule: RuleId,
    pub priority: u32,
}

// https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#rule-evaluation
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ActionKind {
    Block,
    Allow,
    AllowAllRequests,
    UpgradeScheme { url: Url },
    Redirect { url: Url },
}

// https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#rule-evaluation
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActionMatch {
    pub extension: ExtensionId,
    pub ruleset: RulesetId,
    pub rule: RuleId,
    pub priority: u32,
    pub action: ActionKind,
    pub(crate) index_priority: u64,
    pub(crate) ruleset_order: usize,
}

impl ActionMatch {
    #[must_use]
    pub fn is_allow(&self) -> bool {
        matches!(
            self.action,
            ActionKind::Allow | ActionKind::AllowAllRequests
        )
    }

    #[must_use]
    pub fn is_request_modifying(&self) -> bool {
        matches!(
            self.action,
            ActionKind::Block | ActionKind::UpgradeScheme { .. } | ActionKind::Redirect { .. }
        )
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Evaluation {
    pub action: Option<ActionMatch>,
    pub header_operations: Vec<HeaderOperationRecord>,
    pub matched_rules: Vec<MatchedRule>,
}

// https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#type-RequestMethod
#[derive(Clone, Debug)]
pub struct Request {
    url: Url,
    method: Method,
    resource_type: ResourceType,
    initiator: Option<Url>,
    top_frame: Option<Url>,
    tab_id: Option<i64>,
    frame: Option<FrameId>,
}

impl Request {
    #[must_use]
    pub fn new(url: Url, method: Method, resource_type: ResourceType) -> Self {
        Self {
            url,
            method,
            resource_type,
            initiator: None,
            top_frame: None,
            tab_id: None,
            frame: None,
        }
    }

    #[must_use]
    pub fn initiator(mut self, initiator: Url) -> Self {
        self.initiator = Some(initiator);
        self
    }

    #[must_use]
    pub fn top_frame(mut self, top_frame: Url) -> Self {
        self.top_frame = Some(top_frame);
        self
    }

    #[must_use]
    pub fn tab_id(mut self, tab_id: i64) -> Self {
        self.tab_id = Some(tab_id);
        self
    }

    #[must_use]
    pub fn frame(mut self, frame: FrameId) -> Self {
        self.frame = Some(frame);
        self
    }

    #[must_use]
    pub fn url(&self) -> &Url {
        &self.url
    }

    #[must_use]
    pub fn method(&self) -> Method {
        self.method
    }

    #[must_use]
    pub fn resource_type(&self) -> ResourceType {
        self.resource_type
    }

    #[must_use]
    pub fn initiator_url(&self) -> Option<&Url> {
        self.initiator.as_ref()
    }

    #[must_use]
    pub fn frame_id(&self) -> Option<FrameId> {
        self.frame
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/declarative_net_request/ruleset_manager.cc;l=687 — only frame resources are navigations for the host-permission check
    #[must_use]
    pub fn is_navigation(&self) -> bool {
        matches!(
            self.resource_type,
            ResourceType::MainFrame | ResourceType::SubFrame
        )
    }
}

// https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/declarative_net_request/ruleset_manager.cc;l=536 — per-request ruleset state carried from before-request to the response stage
#[derive(Clone, Debug, Default)]
pub struct RequestState {
    allow: Vec<Option<ActionMatch>>,
    response_operations: Vec<HeaderOperationRecord>,
}

impl RequestState {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
}

// https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/declarative_net_request/ruleset_matcher_base.cc;l=232 — allowAllRequests state is per frame and survives across requests
#[derive(Clone, Debug, Default)]
pub struct FrameState {
    frames: HashMap<FrameId, Vec<Option<ActionMatch>>>,
}

impl FrameState {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn is_allowlisted(&self, frame: FrameId, extension: &ExtensionId) -> bool {
        self.frames.get(&frame).is_some_and(|entries| {
            entries
                .iter()
                .flatten()
                .any(|action| &action.extension == extension)
        })
    }

    fn get(&self, frame: Option<FrameId>, index: usize) -> Option<ActionMatch> {
        frame
            .and_then(|frame| self.frames.get(&frame))
            .and_then(|entries| entries.get(index))
            .and_then(Clone::clone)
    }
}

// https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/declarative_net_request/ruleset_matcher_base.cc;l=280 — an error document keeps the failed destination URL and must never grant `allowAllRequests` for its own navigation
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DocumentKind {
    Committed,
    ErrorDocument,
}

#[derive(Clone, Debug)]
pub struct Extension {
    id: ExtensionId,
    install_order: u64,
    rulesets: Vec<Ruleset>,
    host_access: HostAccess,
}

impl Extension {
    #[must_use]
    pub fn new(
        id: ExtensionId,
        install_order: u64,
        rulesets: Vec<Ruleset>,
        host_access: HostAccess,
    ) -> Self {
        Self {
            id,
            install_order,
            rulesets,
            host_access,
        }
    }
}

// https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#permissions
// https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/declarative_net_request/ruleset_manager.cc;l=690
#[derive(Clone, Debug)]
pub struct HostAccess {
    always_required: bool,
    unrestricted: bool,
    patterns: Vec<MatchPattern>,
}

impl HostAccess {
    #[must_use]
    pub fn new(always_required: bool, patterns: Vec<MatchPattern>) -> Self {
        Self {
            always_required,
            unrestricted: false,
            patterns,
        }
    }

    #[must_use]
    pub fn unrestricted() -> Self {
        Self {
            always_required: false,
            unrestricted: true,
            patterns: Vec::new(),
        }
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/web_request/web_request_permissions.cc;l=79 — a subresource request may reach a URL through its initiator; a navigation needs the request URL only
    fn allows(&self, url: &Url, initiator: Option<&Url>, resource_type: ResourceType) -> bool {
        if self.unrestricted {
            return true;
        }
        let request_allowed = self.patterns.iter().any(|pattern| pattern.matches(url));
        if matches!(
            resource_type,
            ResourceType::MainFrame | ResourceType::SubFrame
        ) {
            return request_allowed;
        }
        if request_allowed {
            return true;
        }
        let Some(initiator) = initiator else {
            return false;
        };
        self.patterns
            .iter()
            .any(|pattern| pattern.matches(initiator))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EngineError {
    DuplicateExtension(ExtensionId),
    DuplicateRuleset {
        extension: ExtensionId,
        ruleset: RulesetId,
    },
}

impl fmt::Display for EngineError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DuplicateExtension(extension) => {
                write!(formatter, "duplicate extension id '{extension}'")
            }
            Self::DuplicateRuleset { extension, ruleset } => write!(
                formatter,
                "duplicate ruleset id '{ruleset}' in extension '{extension}'"
            ),
        }
    }
}

impl std::error::Error for EngineError {}

struct CompiledExtension {
    id: ExtensionId,
    id_host: String,
    install_order: u64,
    rulesets: Vec<Ruleset>,
    host_access: HostAccess,
    before_request: StageIndex,
    response: StageIndex,
}

impl CompiledExtension {
    fn stage(&self, stage: Stage) -> &StageIndex {
        match stage {
            Stage::BeforeRequest => &self.before_request,
            Stage::Response => &self.response,
        }
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/declarative_net_request/ruleset_manager.cc;l=687 — a request initiated by another extension is not visible to this extension unless it is a main frame navigation
    fn should_evaluate(&self, request: &Request) -> bool {
        if request.is_navigation() {
            return true;
        }
        request.initiator.as_ref().is_none_or(|initiator| {
            initiator.scheme() != "chrome-extension"
                || initiator.host_str() == Some(self.id_host.as_str())
        })
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/declarative_net_request/ruleset_manager.cc;l=690
    fn page_access(&self, request: &Request) -> bool {
        let initiator = request.initiator.as_ref().filter(|initiator| {
            initiator.scheme() != "chrome-extension"
                || initiator.host_str() != Some(self.id_host.as_str())
        });
        self.host_access
            .allows(&request.url, initiator, request.resource_type)
    }
}

// https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#rulesets
pub struct Engine {
    extensions: Vec<CompiledExtension>,
    order: Vec<usize>,
    needs_third_party: bool,
}

impl Engine {
    pub fn new(extensions: Vec<Extension>) -> Result<Self, EngineError> {
        let mut seen_extensions = Vec::new();
        for extension in &extensions {
            if seen_extensions.contains(&extension.id) {
                return Err(EngineError::DuplicateExtension(extension.id));
            }
            seen_extensions.push(extension.id);
            let mut seen_rulesets = Vec::new();
            for ruleset in &extension.rulesets {
                if seen_rulesets.contains(ruleset.id()) {
                    return Err(EngineError::DuplicateRuleset {
                        extension: extension.id,
                        ruleset: ruleset.id().clone(),
                    });
                }
                seen_rulesets.push(ruleset.id().clone());
            }
        }
        let needs_third_party = extensions.iter().any(|extension| {
            extension.rulesets.iter().any(|ruleset| {
                ruleset
                    .rules()
                    .iter()
                    .any(|rule| rule.domain_type.is_some())
            })
        });
        let compiled = extensions
            .into_iter()
            .map(|mut extension| {
                extension
                    .rulesets
                    .sort_by(|left, right| left.id().cmp(right.id()));
                CompiledExtension {
                    before_request: build_stage(&extension, Stage::BeforeRequest),
                    response: build_stage(&extension, Stage::Response),
                    id_host: extension.id.to_string(),
                    id: extension.id,
                    install_order: extension.install_order,
                    rulesets: extension.rulesets,
                    host_access: extension.host_access,
                }
            })
            .collect();
        let mut engine = Self {
            extensions: compiled,
            order: Vec::new(),
            needs_third_party,
        };
        let mut order: Vec<usize> = (0..engine.extensions.len()).collect();
        order.sort_unstable_by(|left, right| {
            let left = &engine.extensions[*left];
            let right = &engine.extensions[*right];
            right
                .install_order
                .cmp(&left.install_order)
                .then_with(|| right.id.cmp(&left.id))
        });
        engine.order = order;
        Ok(engine)
    }

    #[must_use]
    pub fn evaluate(
        &self,
        request: &Request,
        frames: &FrameState,
        state: &mut RequestState,
    ) -> Evaluation {
        self.evaluate_stage(request, None, frames, state, Stage::BeforeRequest)
    }

    #[must_use]
    pub fn evaluate_response(
        &self,
        request: &Request,
        response_headers: &ResponseHeaders,
        frames: &FrameState,
        state: &mut RequestState,
    ) -> Evaluation {
        self.evaluate_stage(
            request,
            Some(response_headers),
            frames,
            state,
            Stage::Response,
        )
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/declarative_net_request/ruleset_matcher_base.cc;l=261
    pub fn record_navigation(
        &self,
        frames: &mut FrameState,
        frame: FrameId,
        parent: Option<FrameId>,
        document: DocumentKind,
        request: &Request,
        response_headers: Option<&ResponseHeaders>,
    ) {
        let prepared = PreparedRequest::new(request, response_headers, self.needs_third_party);
        let mut ngrams = Vec::new();
        ngrams_of(prepared.lower_spec.as_bytes(), &mut ngrams);
        let input = prepared.input();
        let mut candidates = Vec::new();
        let mut entries = Vec::with_capacity(self.extensions.len());
        let mut any = false;
        for (index, extension) in self.extensions.iter().enumerate() {
            let before = Self::match_allow_all(
                extension,
                Stage::BeforeRequest,
                &input,
                &ngrams,
                &mut candidates,
            );
            let response = response_headers.and_then(|_| {
                Self::match_allow_all(extension, Stage::Response, &input, &ngrams, &mut candidates)
            });
            let own = match document {
                DocumentKind::Committed => max_action(before, response),
                DocumentKind::ErrorDocument => None,
            };
            let inherited = frames.get(parent, index);
            let action = max_action(own, inherited);
            any |= action.is_some();
            entries.push(action);
        }
        if any {
            frames.frames.insert(frame, entries);
        } else {
            frames.frames.remove(&frame);
        }
    }

    pub fn remove_frame(&self, frames: &mut FrameState, frame: FrameId) {
        frames.frames.remove(&frame);
    }

    fn evaluate_stage(
        &self,
        request: &Request,
        response_headers: Option<&ResponseHeaders>,
        frames: &FrameState,
        request_state: &mut RequestState,
        phase: Stage,
    ) -> Evaluation {
        request_state.allow.resize(self.extensions.len(), None);
        let prepared = PreparedRequest::new(request, response_headers, self.needs_third_party);
        let mut ngrams = Vec::new();
        ngrams_of(prepared.lower_spec.as_bytes(), &mut ngrams);
        let input = prepared.input();
        let mut candidates = Vec::new();
        let mut best: Option<(u64, ActionMatch)> = None;
        let mut page_access = vec![false; self.extensions.len()];
        for (index, extension) in self.extensions.iter().enumerate() {
            if !extension.should_evaluate(request) {
                continue;
            }
            let allowed = extension.page_access(request);
            page_access[index] = allowed;
            if extension.host_access.always_required && !allowed {
                continue;
            }
            let matched = Self::match_extension(extension, phase, &input, &ngrams, &mut candidates);
            let matched = match matched {
                Some(action)
                    if matches!(action.action, ActionKind::Redirect { .. }) && !allowed =>
                {
                    None
                }
                other => other,
            };
            let inherited = frames.get(request.frame, index);
            let candidate = max_action(matched, inherited);
            let cached = request_state.allow[index].take();
            let winner = match candidate {
                Some(action)
                    if cached
                        .as_ref()
                        .is_none_or(|cached| action.index_priority > cached.index_priority) =>
                {
                    if action.is_allow() {
                        request_state.allow[index] = Some(action.clone());
                    }
                    action
                }
                _ => match cached {
                    Some(cached) => {
                        request_state.allow[index] = Some(cached.clone());
                        cached
                    }
                    None => continue,
                },
            };
            if best.as_ref().is_none_or(|(order, current)| {
                action_beats(&winner, extension.install_order, current, *order)
            }) {
                best = Some((extension.install_order, winner));
            }
        }
        let Some((_, action)) = best else {
            let (header_operations, matched_rules) =
                self.collect_headers(phase, &input, &ngrams, request_state, &page_access);
            return Evaluation {
                action: None,
                header_operations: stage_operations(phase, request_state, header_operations),
                matched_rules,
            };
        };
        if action.is_request_modifying() {
            return Evaluation {
                action: Some(action.clone()),
                header_operations: Vec::new(),
                matched_rules: vec![matched_rule(&action)],
            };
        }
        let (header_operations, mut matched_rules) =
            self.collect_headers(phase, &input, &ngrams, request_state, &page_access);
        matched_rules.insert(0, matched_rule(&action));
        Evaluation {
            action: Some(action),
            header_operations: stage_operations(phase, request_state, header_operations),
            matched_rules,
        }
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/declarative_net_request/ruleset_matcher.cc;l=260 — the url pattern and regex matchers each pick their own winner, then the two are combined
    fn match_extension(
        extension: &CompiledExtension,
        stage: Stage,
        input: &MatchInput<'_>,
        ngrams: &[u64],
        candidates: &mut Vec<RuleRef>,
    ) -> Option<ActionMatch> {
        let index = extension.stage(stage);
        let pattern = Self::match_matcher(extension, &index.pattern, input, ngrams, candidates);
        let regex = Self::match_matcher(extension, &index.regex, input, ngrams, candidates);
        max_action(pattern, regex)
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/declarative_net_request/extension_url_pattern_index_matcher.cc;l=141
    fn match_matcher(
        extension: &CompiledExtension,
        index: &MatcherIndex,
        input: &MatchInput<'_>,
        ngrams: &[u64],
        candidates: &mut Vec<RuleRef>,
    ) -> Option<ActionMatch> {
        let action = Self::best_matching(extension, &index.actions, input, ngrams, candidates)
            .and_then(|(reference, rule)| build_action(extension, reference, rule, input));
        let allow_all = Self::best_matching(extension, &index.allow_all, input, ngrams, candidates)
            .and_then(|(reference, rule)| build_action(extension, reference, rule, input));
        max_action(action, allow_all)
    }

    fn match_allow_all(
        extension: &CompiledExtension,
        stage: Stage,
        input: &MatchInput<'_>,
        ngrams: &[u64],
        candidates: &mut Vec<RuleRef>,
    ) -> Option<ActionMatch> {
        let index = extension.stage(stage);
        let pattern = Self::best_matching(
            extension,
            &index.pattern.allow_all,
            input,
            ngrams,
            candidates,
        );
        let regex =
            Self::best_matching(extension, &index.regex.allow_all, input, ngrams, candidates);
        let action =
            |reference: RuleRef, rule: &Rule| build_action(extension, reference, rule, input);
        max_action(
            pattern.and_then(|(reference, rule)| action(reference, rule)),
            regex.and_then(|(reference, rule)| action(reference, rule)),
        )
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/declarative_net_request/request_action.cc;l=79 — actions are ordered by index priority, then ruleset id, then rule id
    fn best_matching<'a>(
        extension: &'a CompiledExtension,
        index: &PatternIndex,
        input: &MatchInput<'_>,
        ngrams: &[u64],
        candidates: &mut Vec<RuleRef>,
    ) -> Option<(RuleRef, &'a Rule)> {
        if index.is_empty() {
            return None;
        }
        candidates.clear();
        index.collect(
            ngrams,
            &input.spec[input.host_start..input.host_end],
            input.initiator_host,
            candidates,
        );
        let mut best: Option<(RuleRef, &'a Rule)> = None;
        for reference in candidates.iter().copied() {
            let rule = &extension.rulesets[reference.ruleset].rules()[reference.rule];
            if !rule.matches(input) {
                continue;
            }
            let better = best.is_none_or(|(current, current_rule)| {
                action_order(rule.index_priority, reference.ruleset, rule.id())
                    > action_order(
                        current_rule.index_priority,
                        current.ruleset,
                        current_rule.id(),
                    )
            });
            if better {
                best = Some((reference, rule));
            }
        }
        best
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/declarative_net_request/composite_matcher.cc;l=261
    fn collect_headers(
        &self,
        phase: Stage,
        input: &MatchInput<'_>,
        ngrams: &[u64],
        request_state: &RequestState,
        page_access: &[bool],
    ) -> (Vec<HeaderOperationRecord>, Vec<MatchedRule>) {
        let mut operations = Vec::new();
        let mut matched_rules = Vec::new();
        let mut candidates = Vec::new();
        for index in &self.order {
            let extension = &self.extensions[*index];
            // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/declarative_net_request/ruleset_manager.cc;l=443 — modifyHeaders is skipped when the extension has no host access to the request
            if !page_access[*index] {
                continue;
            }
            let minimum_priority = request_state.allow[*index]
                .as_ref()
                .map_or(0, |action| action.index_priority);
            candidates.clear();
            let stage = extension.stage(phase);
            stage.pattern.modify_headers.collect(
                ngrams,
                &input.spec[input.host_start..input.host_end],
                input.initiator_host,
                &mut candidates,
            );
            stage.regex.modify_headers.collect(
                ngrams,
                &input.spec[input.host_start..input.host_end],
                input.initiator_host,
                &mut candidates,
            );
            candidates.retain(|reference| {
                let rule = &extension.rulesets[reference.ruleset].rules()[reference.rule];
                rule.index_priority > minimum_priority && rule.matches(input)
            });
            candidates.sort_unstable_by(|left, right| {
                let left_rule = &extension.rulesets[left.ruleset].rules()[left.rule];
                let right_rule = &extension.rulesets[right.ruleset].rules()[right.rule];
                action_order(right_rule.index_priority, right.ruleset, right_rule.id()).cmp(
                    &action_order(left_rule.index_priority, left.ruleset, left_rule.id()),
                )
            });
            for reference in candidates.iter().copied() {
                let ruleset = &extension.rulesets[reference.ruleset];
                let rule = &ruleset.rules()[reference.rule];
                let Action::ModifyHeaders { request, response } = rule.action() else {
                    continue;
                };
                if phase == Stage::BeforeRequest {
                    for info in request {
                        operations.push(header_record(
                            extension,
                            rule,
                            info,
                            HeaderTarget::Request,
                        ));
                    }
                }
                for info in response {
                    operations.push(header_record(extension, rule, info, HeaderTarget::Response));
                }
                matched_rules.push(MatchedRule {
                    extension: extension.id,
                    ruleset: ruleset.id().clone(),
                    rule: rule.id(),
                    priority: rule.priority(),
                });
            }
        }
        (operations, matched_rules)
    }
}

// https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/declarative_net_request/declarative_net_request_api.cc;l=937 — a request keeps the response header operations from its before-request actions, merges them with the headers-received actions, and applies them in descending priority
fn stage_operations(
    phase: Stage,
    request_state: &mut RequestState,
    header_operations: Vec<HeaderOperationRecord>,
) -> Vec<HeaderOperationRecord> {
    match phase {
        Stage::BeforeRequest => {
            request_state.response_operations = header_operations
                .iter()
                .filter(|operation| operation.target == HeaderTarget::Response)
                .cloned()
                .collect();
            header_operations
        }
        Stage::Response => {
            let mut operations = std::mem::take(&mut request_state.response_operations);
            operations.extend(header_operations);
            operations.sort_by(|left, right| {
                (right.install_order, right.index_priority, right.rule_id).cmp(&(
                    left.install_order,
                    left.index_priority,
                    left.rule_id,
                ))
            });
            operations
        }
    }
}

fn build_stage(extension: &Extension, phase: Stage) -> StageIndex {
    let mut pattern = MatcherIndexBuilder::default();
    let mut regex = MatcherIndexBuilder::default();
    for (ruleset_index, ruleset) in extension.rulesets.iter().enumerate() {
        for (rule_index, rule) in ruleset.rules().iter().enumerate() {
            if rule.has_response_header_conditions() != (phase == Stage::Response) {
                continue;
            }
            let reference = RuleRef {
                ruleset: ruleset_index,
                rule: rule_index,
            };
            let ngrams = rule.filter.required_ngrams().to_vec();
            let domains = if rule.request_domains.is_empty() {
                if rule.initiator_domains.is_empty() {
                    DomainKey::None
                } else {
                    DomainKey::Initiator(rule.initiator_domains.domains())
                }
            } else {
                DomainKey::Request(rule.request_domains.domains())
            };
            let target = if matches!(rule.filter, Filter::Regex { .. }) {
                &mut regex
            } else {
                &mut pattern
            };
            match rule.action() {
                Action::ModifyHeaders { .. } => {
                    target.modify_headers.push((reference, ngrams, domains));
                }
                Action::AllowAllRequests => target.allow_all.push((reference, ngrams, domains)),
                Action::Block | Action::Allow | Action::Redirect(_) | Action::UpgradeScheme => {
                    target.actions.push((reference, ngrams, domains));
                }
            }
        }
    }
    StageIndex {
        pattern: pattern.build(),
        regex: regex.build(),
    }
}

#[derive(Default)]
struct MatcherIndexBuilder<'a> {
    actions: Vec<(RuleRef, Vec<u64>, DomainKey<'a>)>,
    allow_all: Vec<(RuleRef, Vec<u64>, DomainKey<'a>)>,
    modify_headers: Vec<(RuleRef, Vec<u64>, DomainKey<'a>)>,
}

impl MatcherIndexBuilder<'_> {
    fn build(self) -> MatcherIndex {
        MatcherIndex {
            actions: PatternIndex::build(self.actions),
            allow_all: PatternIndex::build(self.allow_all),
            modify_headers: PatternIndex::build(self.modify_headers),
        }
    }
}

fn build_action(
    extension: &CompiledExtension,
    reference: RuleRef,
    rule: &Rule,
    input: &MatchInput<'_>,
) -> Option<ActionMatch> {
    let action = match rule.action() {
        Action::Block => ActionKind::Block,
        Action::Allow => ActionKind::Allow,
        Action::AllowAllRequests => ActionKind::AllowAllRequests,
        Action::UpgradeScheme => ActionKind::UpgradeScheme {
            url: upgraded_url(input.url)?,
        },
        Action::Redirect(redirect) => {
            if matches!(
                input.resource,
                ResourceType::WebSocket | ResourceType::WebTransport
            ) {
                return None;
            }
            let url = redirect_url(rule, redirect, input.url)?;
            if url == *input.url || url.scheme() == "javascript" {
                return None;
            }
            ActionKind::Redirect { url }
        }
        Action::ModifyHeaders { .. } => return None,
    };
    Some(ActionMatch {
        extension: extension.id,
        ruleset: extension.rulesets[reference.ruleset].id().clone(),
        rule: rule.id(),
        priority: rule.priority(),
        action,
        index_priority: rule.index_priority,
        ruleset_order: reference.ruleset,
    })
}

fn redirect_url(rule: &Rule, redirect: &Redirect, request_url: &Url) -> Option<Url> {
    match redirect {
        Redirect::Url(url) | Redirect::ExtensionPath { url, .. } => Some(url.clone()),
        Redirect::Transform(transform) => transform_url(transform, request_url),
        Redirect::RegexSubstitution(rewrite) => {
            let Filter::Regex { regex, .. } = &rule.filter else {
                return None;
            };
            let replaced = regex.replace_first(request_url.as_str(), rewrite)?;
            Url::parse(&replaced).ok()
        }
    }
}

fn upgraded_url(url: &Url) -> Option<Url> {
    if !matches!(url.scheme(), "http" | "ftp") {
        return None;
    }
    let mut upgraded = url.clone();
    upgraded.set_scheme("https").ok()?;
    Some(upgraded)
}

// https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/declarative_net_request/ruleset_matcher_base.cc;l=155
fn transform_url(transform: &UrlTransform, url: &Url) -> Option<Url> {
    let mut result = url.clone();
    if let Some(scheme) = &transform.scheme {
        result.set_scheme(scheme).ok()?;
    }
    if let Some(host) = &transform.host {
        result.set_host(Some(host)).ok()?;
    }
    match &transform.port {
        Some(PortChange::Clear) => result.set_port(None).ok()?,
        Some(PortChange::Set(port)) => result.set_port(Some(*port)).ok()?,
        None => {}
    }
    match &transform.path {
        Some(ComponentChange::Clear) => result.set_path(""),
        Some(ComponentChange::Set(path)) => result.set_path(path),
        None => {}
    }
    match &transform.query {
        Some(QueryChange::Clear) => result.set_query(None),
        Some(QueryChange::Set(query)) => result.set_query(Some(query)),
        Some(QueryChange::Transform(query)) => {
            if let Some(modified) = modified_query(&result, query) {
                result.set_query(Some(&modified));
            }
        }
        None => {}
    }
    match &transform.fragment {
        Some(ComponentChange::Clear) => result.set_fragment(None),
        Some(ComponentChange::Set(fragment)) => result.set_fragment(Some(fragment)),
        None => {}
    }
    if let Some(password) = &transform.password {
        result.set_password(Some(password)).ok()?;
    }
    if let Some(username) = &transform.username {
        result.set_username(username).ok()?;
    }
    Some(result)
}

// https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/declarative_net_request/ruleset_matcher_base.cc;l=58
fn modified_query(url: &Url, transform: &QueryTransform) -> Option<String> {
    if transform.remove.is_empty() && transform.add_or_replace.is_empty() {
        return None;
    }
    let mut remove: Vec<&str> = transform.remove.iter().map(String::as_str).collect();
    remove.sort_unstable();
    let mut pending: Vec<&crate::rule::QueryParam> = transform.add_or_replace.iter().collect();
    let mut parts = Vec::new();
    let mut changed = false;
    for (key, value) in url.query_pairs() {
        let key = key.as_ref();
        if remove.binary_search(&key).is_ok() {
            changed = true;
            continue;
        }
        if let Some(position) = pending.iter().position(|param| param.key == key) {
            let param = pending.remove(position);
            parts.push(format!("{key}={}", param.value));
            changed = true;
        } else {
            parts.push(format!("{key}={}", value.as_ref()));
        }
    }
    for param in pending {
        if !param.replace_only {
            parts.push(format!("{}={}", param.key, param.value));
            changed = true;
        }
    }
    changed.then(|| parts.join("&"))
}

fn header_record(
    extension: &CompiledExtension,
    rule: &Rule,
    info: &ModifyHeaderInfo,
    target: HeaderTarget,
) -> HeaderOperationRecord {
    let separator = match target {
        HeaderTarget::Request => request_append_separator(&info.header),
        HeaderTarget::Response => response_append_separator(&info.header),
    };
    HeaderOperationRecord {
        extension_id: extension.id,
        install_order: extension.install_order,
        rule_id: rule.id(),
        index_priority: rule.index_priority,
        header: info.header.clone(),
        operation: info.action,
        value: info.value.clone(),
        target,
        separator,
    }
}

fn matched_rule(action: &ActionMatch) -> MatchedRule {
    MatchedRule {
        extension: action.extension,
        ruleset: action.ruleset.clone(),
        rule: action.rule,
        priority: action.priority,
    }
}

// https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/declarative_net_request/request_action.cc;l=79
fn action_order(index_priority: u64, ruleset_order: usize, rule: RuleId) -> (u64, usize, RuleId) {
    (index_priority, ruleset_order, rule)
}

// https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/declarative_net_request/request_action.cc;l=89
fn max_action(left: Option<ActionMatch>, right: Option<ActionMatch>) -> Option<ActionMatch> {
    match (left, right) {
        (None, right) => right,
        (left, None) => left,
        (Some(left), Some(right)) => {
            if action_order(left.index_priority, left.ruleset_order, left.rule)
                >= action_order(right.index_priority, right.ruleset_order, right.rule)
            {
                Some(left)
            } else {
                Some(right)
            }
        }
    }
}

fn action_beats(
    candidate: &ActionMatch,
    candidate_order: u64,
    current: &ActionMatch,
    current_order: u64,
) -> bool {
    (
        action_class(&candidate.action),
        candidate_order,
        candidate.extension,
    ) > (
        action_class(&current.action),
        current_order,
        current.extension,
    )
}

// https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/declarative_net_request/ruleset_manager.cc;l=388
fn action_class(action: &ActionKind) -> u8 {
    match action {
        ActionKind::Block => 3,
        ActionKind::Redirect { .. } | ActionKind::UpgradeScheme { .. } => 2,
        ActionKind::Allow | ActionKind::AllowAllRequests => 1,
    }
}

struct PreparedRequest<'a> {
    request: &'a Request,
    response_headers: Option<&'a ResponseHeaders>,
    lower_spec: Cow<'a, str>,
    host_start: usize,
    host_end: usize,
    is_third_party: bool,
}

impl<'a> PreparedRequest<'a> {
    fn new(
        request: &'a Request,
        response_headers: Option<&'a ResponseHeaders>,
        needs_third_party: bool,
    ) -> Self {
        let spec = request.url.as_str();
        let lower_spec = if spec.bytes().any(|byte| byte.is_ascii_uppercase()) {
            Cow::Owned(spec.to_ascii_lowercase())
        } else {
            Cow::Borrowed(spec)
        };
        let (host_start, host_end) = host_range(&request.url);
        Self {
            request,
            response_headers,
            lower_spec,
            host_start,
            host_end,
            is_third_party: needs_third_party
                && is_third_party(&request.url, request.initiator.as_ref()),
        }
    }

    pub(crate) fn input(&self) -> MatchInput<'_> {
        MatchInput {
            url: &self.request.url,
            spec: self.request.url.as_str(),
            lower_spec: &self.lower_spec,
            host_start: self.host_start,
            host_end: self.host_end,
            initiator_host: self.request.initiator.as_ref().and_then(Url::host_str),
            top_host: self.top_host(),
            method: request_method(&self.request.url, self.request.method),
            resource_type: self.request.resource_type.bit(),
            resource: self.request.resource_type,
            is_third_party: self.is_third_party,
            tab_id: self.request.tab_id,
            response_headers: self.response_headers,
        }
    }

    fn top_host(&self) -> Option<&str> {
        if self.request.resource_type == ResourceType::MainFrame {
            return self.request.url.host_str();
        }
        self.request
            .top_frame
            .as_ref()
            .and_then(Url::host_str)
            .or_else(|| self.request.initiator.as_ref().and_then(Url::host_str))
    }
}

// https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/declarative_net_request/utils.cc;l=842
fn request_method(url: &Url, method: Method) -> MethodMask {
    if matches!(url.scheme(), "http" | "https") {
        method.bit()
    } else {
        Method::NonHttp.bit()
    }
}

// https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/declarative_net_request/request_params.cc;l=268
fn is_third_party(url: &Url, initiator: Option<&Url>) -> bool {
    let Some(initiator) = initiator else {
        return true;
    };
    let (Some(host), Some(initiator_host)) = (url.host_str(), initiator.host_str()) else {
        return true;
    };
    !registrable_domain(host).eq_ignore_ascii_case(&registrable_domain(initiator_host))
}

fn host_range(url: &Url) -> (usize, usize) {
    let Some(host) = url.host_str() else {
        return (0, 0);
    };
    let Some(scheme_end) = url.as_str().find("://") else {
        return (0, 0);
    };
    let start = scheme_end + 3;
    let authority_end = url.as_str()[start..]
        .find(['/', '?', '#'])
        .map_or(url.as_str().len(), |offset| start + offset);
    let authority = &url.as_str()[start..authority_end];
    let host_start = authority.rfind('@').map_or(start, |at| start + at + 1);
    (host_start, host_start + host.len())
}
