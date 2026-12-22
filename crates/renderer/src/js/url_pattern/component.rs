use std::fmt::Write as _;

use super::PatternResult;
use super::canonicalize::Encoding;
use super::parser::{Modifier, Part, PartType, parse};
use super::tokenizer::is_valid_name_code_point;

// https://urlpattern.spec.whatwg.org/#full-wildcard-regexp-value
pub(super) const FULL_WILDCARD: &str = ".*";

// https://urlpattern.spec.whatwg.org/#options
pub(super) struct Options {
    delimiter: &'static str,
    pub(super) prefix: &'static str,
}

impl Options {
    // https://urlpattern.spec.whatwg.org/#default-options
    // https://urlpattern.spec.whatwg.org/#hostname-options
    // https://urlpattern.spec.whatwg.org/#pathname-options
    fn of(encoding: Encoding) -> Self {
        let (delimiter, prefix) = match encoding {
            Encoding::Hostname | Encoding::Ipv6Hostname => (".", ""),
            Encoding::Pathname => ("/", "/"),
            Encoding::Protocol
            | Encoding::Username
            | Encoding::Password
            | Encoding::Port
            | Encoding::OpaquePathname
            | Encoding::Search
            | Encoding::Hash => ("", ""),
        };
        Self { delimiter, prefix }
    }
}

// https://urlpattern.spec.whatwg.org/#component
pub(super) struct Component {
    pub(super) pattern: String,
    pub(super) regexp: String,
    pub(super) group_names: Vec<String>,
    pub(super) has_regexp_groups: bool,
}

impl Component {
    // https://urlpattern.spec.whatwg.org/#compile-a-component
    pub(super) fn compile(input: &str, encoding: Encoding) -> PatternResult<Self> {
        let options = Options::of(encoding);
        let parts = parse(input, &options, encoding)?;
        let (regexp, group_names) = regular_expression(&parts, &options);
        Ok(Self {
            pattern: pattern_string(&parts, &options),
            regexp,
            group_names,
            has_regexp_groups: parts.iter().any(|part| part.kind == PartType::Regexp),
        })
    }
}

// https://urlpattern.spec.whatwg.org/#hostname-pattern-is-an-ipv6-address
pub(super) fn is_ipv6_hostname_pattern(input: &str) -> bool {
    input.len() >= 2
        && ["[", "{[", "\\["]
            .iter()
            .any(|start| input.starts_with(start))
}

// https://urlpattern.spec.whatwg.org/#generate-a-segment-wildcard-regexp
pub(super) fn segment_wildcard(options: &Options) -> String {
    format!("[^{}]+?", escape_regexp(options.delimiter))
}

// https://urlpattern.spec.whatwg.org/#generate-a-regular-expression-and-name-list
fn regular_expression(parts: &[Part], options: &Options) -> (String, Vec<String>) {
    let mut result = String::from("^");
    let mut names = Vec::new();
    for part in parts {
        let modifier = part.modifier.as_str();
        if part.kind == PartType::FixedText {
            let value = escape_regexp(&part.value);
            if part.modifier == Modifier::None {
                result.push_str(&value);
            } else {
                let _ = write!(result, "(?:{value}){modifier}");
            }
            continue;
        }
        names.push(part.name.clone());
        let value = match part.kind {
            PartType::SegmentWildcard => segment_wildcard(options),
            PartType::FullWildcard => FULL_WILDCARD.to_owned(),
            PartType::FixedText | PartType::Regexp => part.value.clone(),
        };
        let repeats = matches!(part.modifier, Modifier::ZeroOrMore | Modifier::OneOrMore);
        let prefix = escape_regexp(&part.prefix);
        let suffix = escape_regexp(&part.suffix);
        if part.prefix.is_empty() && part.suffix.is_empty() {
            let _ = if repeats {
                write!(result, "((?:{value}){modifier})")
            } else {
                write!(result, "({value}){modifier}")
            };
            continue;
        }
        if !repeats {
            let _ = write!(result, "(?:{prefix}({value}){suffix}){modifier}");
            continue;
        }
        let _ = write!(
            result,
            "(?:{prefix}((?:{value})(?:{suffix}{prefix}(?:{value}))*){suffix})"
        );
        if part.modifier == Modifier::ZeroOrMore {
            result.push('?');
        }
    }
    result.push('$');
    (result, names)
}

// https://urlpattern.spec.whatwg.org/#generate-a-pattern-string
fn pattern_string(parts: &[Part], options: &Options) -> String {
    let mut result = String::new();
    for (index, part) in parts.iter().enumerate() {
        let previous = index.checked_sub(1).and_then(|index| parts.get(index));
        let modifier = part.modifier.as_str();
        if part.kind == PartType::FixedText {
            let value = escape_pattern(&part.value);
            if part.modifier == Modifier::None {
                result.push_str(&value);
            } else {
                let _ = write!(result, "{{{value}}}{modifier}");
            }
            continue;
        }
        let custom_name = part.has_custom_name();
        let needs_grouping = needs_grouping(part, previous, parts.get(index + 1), options);
        if needs_grouping {
            result.push('{');
        }
        result.push_str(&escape_pattern(&part.prefix));
        if custom_name {
            result.push(':');
            result.push_str(&part.name);
        }
        match part.kind {
            PartType::Regexp => {
                let _ = write!(result, "({})", part.value);
            }
            PartType::SegmentWildcard if !custom_name => {
                let _ = write!(result, "({})", segment_wildcard(options));
            }
            PartType::FullWildcard => {
                let bare = !custom_name
                    && (needs_grouping
                        || !part.prefix.is_empty()
                        || previous.is_none_or(|previous| {
                            previous.kind == PartType::FixedText
                                || previous.modifier != Modifier::None
                        }));
                if bare {
                    result.push('*');
                } else {
                    let _ = write!(result, "({FULL_WILDCARD})");
                }
            }
            PartType::SegmentWildcard | PartType::FixedText => {}
        }
        if part.kind == PartType::SegmentWildcard
            && custom_name
            && part
                .suffix
                .starts_with(|first| is_valid_name_code_point(first, false))
        {
            result.push('\\');
        }
        result.push_str(&escape_pattern(&part.suffix));
        if needs_grouping {
            result.push('}');
        }
        result.push_str(modifier);
    }
    result
}

// https://urlpattern.spec.whatwg.org/#generate-a-pattern-string
fn needs_grouping(
    part: &Part,
    previous: Option<&Part>,
    next: Option<&Part>,
    options: &Options,
) -> bool {
    if !part.suffix.is_empty() || (!part.prefix.is_empty() && part.prefix != options.prefix) {
        return true;
    }
    if part.has_custom_name()
        && part.kind == PartType::SegmentWildcard
        && part.modifier == Modifier::None
        && let Some(next) = next
        && next.prefix.is_empty()
        && next.suffix.is_empty()
    {
        let joins_name = if next.kind == PartType::FixedText {
            next.value
                .starts_with(|first| is_valid_name_code_point(first, false))
        } else {
            !next.has_custom_name()
        };
        if joins_name {
            return true;
        }
    }
    part.prefix.is_empty()
        && !options.prefix.is_empty()
        && previous.is_some_and(|previous| {
            previous.kind == PartType::FixedText && previous.value.ends_with(options.prefix)
        })
}

// https://urlpattern.spec.whatwg.org/#escape-a-regexp-string
fn escape_regexp(input: &str) -> String {
    escape(
        input,
        &[
            '.', '+', '*', '?', '^', '$', '{', '}', '(', ')', '[', ']', '|', '/', '\\',
        ],
    )
}

// https://urlpattern.spec.whatwg.org/#escape-a-pattern-string
pub(super) fn escape_pattern(input: &str) -> String {
    escape(input, &['+', '*', '?', ':', '{', '}', '(', ')', '\\'])
}

fn escape(input: &str, special: &[char]) -> String {
    let mut result = String::with_capacity(input.len());
    for code_point in input.chars() {
        if special.contains(&code_point) {
            result.push('\\');
        }
        result.push(code_point);
    }
    result
}
