// https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#type-ModifyHeaderInfo

use crate::rule::RuleId;
use extensions::ExtensionId;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeaderOperation {
    Append,
    Set,
    Remove,
}

impl HeaderOperation {
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "append" => Self::Append,
            "set" => Self::Set,
            "remove" => Self::Remove,
            _ => return None,
        })
    }

    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Append => "append",
            Self::Set => "set",
            Self::Remove => "remove",
        }
    }
}

// https://source.chromium.org/chromium/chromium/src/+/main:base/strings/pattern.cc — `*` spans any run, `?` exactly one character, a backslash escapes the next character
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ValuePattern {
    source: String,
    pattern: Vec<u8>,
}

impl ValuePattern {
    pub(crate) fn new(pattern: &str) -> Self {
        Self {
            source: pattern.to_owned(),
            pattern: pattern.as_bytes().to_vec(),
        }
    }

    pub(crate) fn source(&self) -> &str {
        &self.source
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/declarative_net_request/request_params.cc;l=78
    pub(crate) fn matches(&self, value: &str) -> bool {
        let text = value.as_bytes();
        let pattern = &self.pattern;
        let (mut pattern_index, mut text_index) = (0, 0);
        let mut star = None;
        while text_index < text.len() {
            if pattern_index < pattern.len() {
                match pattern[pattern_index] {
                    b'*' => {
                        star = Some((pattern_index + 1, text_index));
                        pattern_index += 1;
                        continue;
                    }
                    b'?' => {
                        pattern_index += 1;
                        text_index += 1;
                        continue;
                    }
                    b'\\' => {
                        if let Some(escaped) = pattern.get(pattern_index + 1) {
                            if escaped.eq_ignore_ascii_case(&text[text_index]) {
                                pattern_index += 2;
                                text_index += 1;
                                continue;
                            }
                        } else {
                            return false;
                        }
                    }
                    literal => {
                        if literal.eq_ignore_ascii_case(&text[text_index]) {
                            pattern_index += 1;
                            text_index += 1;
                            continue;
                        }
                    }
                }
            }
            let Some((star_pattern, star_text)) = star else {
                return false;
            };
            pattern_index = star_pattern;
            text_index = star_text + 1;
            star = Some((star_pattern, star_text + 1));
        }
        while pattern.get(pattern_index) == Some(&b'*') {
            pattern_index += 1;
        }
        pattern_index == pattern.len()
    }
}

// https://source.chromium.org/chromium/chromium/src/+/main:net/http/http_util.cc — header names are RFC 9110 tokens
#[must_use]
pub(crate) fn is_valid_header_name(name: &str) -> bool {
    !name.is_empty() && name.bytes().all(is_token_byte)
}

fn is_token_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric()
        || matches!(
            byte,
            b'!' | b'#'
                | b'$'
                | b'%'
                | b'&'
                | b'\''
                | b'*'
                | b'+'
                | b'-'
                | b'.'
                | b'^'
                | b'_'
                | b'`'
                | b'|'
                | b'~'
        )
}

// https://source.chromium.org/chromium/chromium/src/+/main:net/http/http_util.cc
#[must_use]
pub(crate) fn is_valid_header_value(value: &str) -> bool {
    !value.bytes().any(|byte| matches!(byte, 0 | b'\r' | b'\n'))
}

// https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/declarative_net_request/constants.h;l=317 — request `append` is limited to these names, joined with the value's separator
#[must_use]
pub(crate) fn request_append_separator(header: &str) -> Option<&'static str> {
    Some(match header {
        "accept"
        | "accept-encoding"
        | "accept-language"
        | "access-control-request-headers"
        | "cache-control"
        | "connection"
        | "content-language"
        | "forwarded"
        | "if-match"
        | "if-none-match"
        | "keep-alive"
        | "range"
        | "te"
        | "transfer-encoding"
        | "upgrade"
        | "via"
        | "want-digest"
        | "x-forwarded-for" => ", ",
        "cookie" => "; ",
        "trailer" => "",
        "user-agent" => " ",
        _ => return None,
    })
}

// https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#header_modification — outside the request allowlist, a response append joins with a comma except for cookie headers, which stay separate entries
#[must_use]
pub(crate) fn response_append_separator(header: &str) -> Option<&'static str> {
    if header.eq_ignore_ascii_case("set-cookie") || header.eq_ignore_ascii_case("set-cookie2") {
        None
    } else {
        Some(", ")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeaderTarget {
    Request,
    Response,
}

// https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#type-ModifyHeaderInfo
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeaderOperationRecord {
    pub extension_id: ExtensionId,
    // https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#rule-evaluation — rules from a more recently installed extension apply before an older extension's rules
    pub install_order: u64,
    pub rule_id: RuleId,
    pub index_priority: u64,
    pub header: String,
    pub operation: HeaderOperation,
    pub value: Option<String>,
    pub target: HeaderTarget,
    pub(crate) separator: Option<&'static str>,
}

// https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#rule-evaluation — request and response headers are ordered name/value pairs
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HeaderList {
    entries: Vec<(String, String)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Slot {
    Untouched,
    Appended,
    Set(ExtensionId),
    Removed,
}

impl HeaderList {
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
            entries: pairs
                .into_iter()
                .map(|(name, value)| (name.into().to_ascii_lowercase(), value.into()))
                .collect(),
        }
    }

    #[must_use]
    pub fn entries(&self) -> &[(String, String)] {
        &self.entries
    }

    #[must_use]
    pub fn into_entries(self) -> Vec<(String, String)> {
        self.entries
    }

    pub fn push(&mut self, name: impl Into<String>, value: impl Into<String>) {
        self.entries
            .push((name.into().to_ascii_lowercase(), value.into()));
    }

    #[must_use]
    pub fn has(&self, header: &str) -> bool {
        self.entries
            .iter()
            .any(|(name, _)| name.eq_ignore_ascii_case(header))
    }

    pub fn values<'a>(&'a self, header: &'a str) -> impl Iterator<Item = &'a str> + 'a {
        self.entries
            .iter()
            .filter(move |(name, _)| name.eq_ignore_ascii_case(header))
            .map(|(_, value)| value.as_str())
    }

    // https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#rule-evaluation
    pub fn apply(&mut self, operations: &[HeaderOperationRecord]) {
        let mut slots: Vec<(&str, Slot)> = Vec::new();
        for operation in operations {
            let index =
                if let Some(index) = slots.iter().position(|(name, _)| *name == operation.header) {
                    index
                } else {
                    slots.push((&operation.header, Slot::Untouched));
                    slots.len() - 1
                };
            match operation.operation {
                HeaderOperation::Append => {
                    let allowed = match slots[index].1 {
                        Slot::Untouched | Slot::Appended => true,
                        Slot::Set(extension) => extension == operation.extension_id,
                        Slot::Removed => false,
                    };
                    if !allowed {
                        continue;
                    }
                    let Some(value) = operation.value.as_deref() else {
                        continue;
                    };
                    append_value(
                        &mut self.entries,
                        &operation.header,
                        value,
                        operation.separator,
                    );
                    if slots[index].1 == Slot::Untouched {
                        slots[index].1 = Slot::Appended;
                    }
                }
                HeaderOperation::Set => {
                    if slots[index].1 != Slot::Untouched {
                        continue;
                    }
                    let Some(value) = operation.value.as_deref() else {
                        continue;
                    };
                    self.entries
                        .retain(|(name, _)| !name.eq_ignore_ascii_case(&operation.header));
                    self.entries
                        .push((operation.header.clone(), value.to_owned()));
                    slots[index].1 = Slot::Set(operation.extension_id);
                }
                HeaderOperation::Remove => {
                    if slots[index].1 != Slot::Untouched {
                        continue;
                    }
                    self.entries
                        .retain(|(name, _)| !name.eq_ignore_ascii_case(&operation.header));
                    slots[index].1 = Slot::Removed;
                }
            }
        }
    }
}

fn append_value(
    entries: &mut Vec<(String, String)>,
    header: &str,
    value: &str,
    separator: Option<&str>,
) {
    if let Some(separator) = separator
        && let Some(entry) = entries
            .iter_mut()
            .find(|(name, _)| name.eq_ignore_ascii_case(header))
    {
        entry.1.push_str(separator);
        entry.1.push_str(value);
        return;
    }
    entries.push((header.to_owned(), value.to_owned()));
}

#[cfg(test)]
mod tests {
    use super::{ValuePattern, is_valid_header_name, is_valid_header_value};

    fn matches(pattern: &str, value: &str) -> bool {
        ValuePattern::new(pattern).matches(value)
    }

    #[test]
    fn catches_reading_question_mark_as_zero_or_one() {
        assert!(matches("a*c", "abbbc"));
        assert!(matches("a*c", "ac"));
        assert!(matches("a?c", "abc"));
        assert!(!matches("a?c", "ac"));
        assert!(!matches("a?c", "abbc"));
    }

    #[test]
    fn catches_treating_a_backslash_as_a_literal() {
        assert!(matches(r"a\*c", "a*c"));
        assert!(!matches(r"a\*c", "abc"));
        assert!(matches(r"a\\c", r"a\c"));
    }

    #[test]
    fn catches_comparing_globs_case_sensitively() {
        assert!(matches("TEXT/*", "text/html"));
        assert!(matches("A*", "a"));
    }

    #[test]
    fn catches_requiring_a_character_after_a_trailing_star() {
        assert!(matches("abc*", "abc"));
        assert!(!matches("abc*", "ab"));
        assert!(matches("*", ""));
    }

    #[test]
    fn catches_accepting_a_non_token_header_name() {
        assert!(is_valid_header_name("x-a_b"));
        assert!(!is_valid_header_name(""));
        assert!(!is_valid_header_name("x a"));
        assert!(!is_valid_header_name("x:a"));
    }

    #[test]
    fn catches_accepting_a_header_value_with_a_line_break() {
        assert!(is_valid_header_value("a b"));
        assert!(!is_valid_header_value("a\r\nb"));
        assert!(!is_valid_header_value("a\0b"));
    }
}
