// https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest

mod engine;
mod headers;
mod index;
mod json;
mod regex;
mod rule;
mod url_filter;

pub use engine::{
    ActionKind, ActionMatch, DocumentKind, Engine, EngineError, Evaluation, Extension, FrameId,
    FrameState, HostAccess, MatchedRule, Request, RequestState, ResponseHeaders,
};
pub use extensions::ExtensionId;
pub use headers::{
    HeaderList, HeaderOperation, HeaderOperationRecord, HeaderTarget, request_append_separator,
};
pub use json::{
    ParseOutcome, RuleError, Ruleset, RulesetError, RulesetId, RulesetKind, ValidationError,
    parse_rule_values, parse_ruleset,
};
pub use regex::{RegexSupport, regex_support};
pub use rule::{
    Action, DomainType, Method, ModifyHeaderInfo, Redirect, ResourceType, Rule, RuleId,
};
