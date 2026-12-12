use std::collections::BTreeMap;

use serde_json::Value;

use crate::error::I18nError;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct LocalizedMessage {
    message: String,
    placeholders: BTreeMap<String, String>,
}

// https://developer.chrome.com/docs/extensions/reference/api/i18n
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct I18nMessages {
    messages: BTreeMap<String, LocalizedMessage>,
}

impl I18nMessages {
    pub fn parse(json: &[u8]) -> Result<Self, I18nError> {
        let value: Value = serde_json::from_slice(json).map_err(I18nError::Json)?;
        let Value::Object(object) = value else {
            return Err(I18nError::NotAnObject);
        };
        let mut messages = BTreeMap::new();
        for (key, value) in object {
            if RESERVED_MESSAGES.contains(&key.to_lowercase().as_str()) {
                return Err(I18nError::ReservedMessage(key));
            }
            let Value::Object(entry) = value else {
                return Err(I18nError::InvalidEntry(key));
            };
            let Some(Value::String(message)) = entry.get("message") else {
                return Err(I18nError::MissingMessage(key));
            };
            let placeholders = match entry.get("placeholders") {
                None => BTreeMap::new(),
                Some(Value::Object(placeholders)) => {
                    let mut parsed = BTreeMap::new();
                    for (name, value) in placeholders {
                        let Value::Object(value) = value else {
                            return Err(I18nError::InvalidPlaceholder(name.clone()));
                        };
                        let Some(Value::String(content)) = value.get("content") else {
                            return Err(I18nError::InvalidPlaceholder(name.clone()));
                        };
                        parsed.insert(name.to_lowercase(), content.clone());
                    }
                    parsed
                }
                Some(_) => return Err(I18nError::InvalidEntry(key)),
            };
            messages.insert(
                key.to_lowercase(),
                LocalizedMessage {
                    message: message.clone(),
                    placeholders,
                },
            );
        }
        Ok(Self { messages })
    }

    // https://developer.chrome.com/docs/extensions/reference/api/i18n — message names are case-insensitive.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<&str> {
        self.messages
            .get(&key.to_lowercase())
            .map(|message| message.message.as_str())
    }

    // https://developer.chrome.com/docs/extensions/reference/api/i18n#method-getMessage
    #[must_use]
    pub fn resolve(&self, key: &str, substitutions: &[String]) -> Option<String> {
        let message = self.messages.get(&key.to_lowercase())?;
        Some(substitute_message(message, substitutions))
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.messages.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.messages.is_empty()
    }
}

// https://source.chromium.org/chromium/chromium/src/+/main:extensions/common/message_bundle.cc — the browser appends these names to every bundle, and a bundle that declares one fails to load.
const RESERVED_MESSAGES: [&str; 6] = [
    "@@extension_id",
    "@@ui_locale",
    "@@bidi_dir",
    "@@bidi_reversed_dir",
    "@@bidi_start_edge",
    "@@bidi_end_edge",
];

// https://source.chromium.org/chromium/chromium/src/+/main:extensions/common/message_bundle.cc — AppendReservedMessagesForLocale answers the UI locale with underscores and the text direction it implies; the renderer adds @@extension_id.
#[must_use]
pub fn reserved_message(name: &str, extension_id: &str, ui_language: &str) -> Option<String> {
    let rtl = is_right_to_left(ui_language);
    let value = match name.to_lowercase().as_str() {
        "@@extension_id" => extension_id.to_owned(),
        "@@ui_locale" => ui_language.replace('-', "_"),
        "@@bidi_dir" => (if rtl { "rtl" } else { "ltr" }).to_owned(),
        "@@bidi_reversed_dir" => (if rtl { "ltr" } else { "rtl" }).to_owned(),
        "@@bidi_start_edge" => (if rtl { "right" } else { "left" }).to_owned(),
        "@@bidi_end_edge" => (if rtl { "left" } else { "right" }).to_owned(),
        _ => return None,
    };
    Some(value)
}

// https://source.chromium.org/chromium/chromium/src/+/main:base/i18n/rtl.cc — GetTextDirectionForLocale asks ICU for the orientation of the language's likely script.
fn is_right_to_left(language: &str) -> bool {
    let primary = language
        .split(['-', '_'])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    matches!(
        primary.as_str(),
        "ar" | "ckb"
            | "dv"
            | "fa"
            | "he"
            | "iw"
            | "ks"
            | "lrc"
            | "mzn"
            | "ps"
            | "sd"
            | "ug"
            | "ur"
            | "yi"
    )
}

// https://source.chromium.org/chromium/chromium/src/+/main:extensions/common/message_bundle.cc — $1..$9 are substitutions, $name$ is a placeholder whose content is itself a template, and $$ is a literal dollar sign.
fn substitute_message(message: &LocalizedMessage, substitutions: &[String]) -> String {
    substitute(&message.message, substitutions, &message.placeholders, 0)
}

fn substitute(
    template: &str,
    substitutions: &[String],
    placeholders: &BTreeMap<String, String>,
    depth: usize,
) -> String {
    if depth > 8 {
        return template.to_owned();
    }
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(index) = rest.find('$') {
        out.push_str(&rest[..index]);
        let after = &rest[index + 1..];
        if let Some(tail) = after.strip_prefix('$') {
            out.push('$');
            rest = tail;
            continue;
        }
        if let Some((name, tail)) = placeholder_name(after) {
            if let Some(content) = placeholders.get(&name.to_lowercase()) {
                out.push_str(&substitute(content, substitutions, placeholders, depth + 1));
            } else {
                out.push('$');
                out.push_str(name);
                out.push('$');
            }
            rest = tail;
            continue;
        }
        let digit = after.as_bytes().first().copied();
        if let Some(digit) = digit.filter(u8::is_ascii_digit) {
            let position = usize::from(digit - b'0');
            if position > 0
                && let Some(substitution) = substitutions.get(position - 1)
            {
                out.push_str(substitution);
            }
            rest = &after[1..];
            continue;
        }
        out.push('$');
        rest = after;
    }
    out.push_str(rest);
    out
}

fn placeholder_name(after: &str) -> Option<(&str, &str)> {
    let end = after.find('$')?;
    let name = &after[..end];
    if name.is_empty()
        || !name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
    {
        return None;
    }
    Some((name, &after[end + 1..]))
}

#[cfg(test)]
mod tests {
    use super::{I18nMessages, reserved_message};

    #[test]
    fn parses_messages_case_insensitively() {
        let messages = I18nMessages::parse(
            br#"{"appName": {"message": "uBlock Origin Lite"}, "extDesc": {"message": "Blocks ads"}}"#,
        )
        .expect("messages");
        assert_eq!(messages.get("appName"), Some("uBlock Origin Lite"));
        assert_eq!(messages.get("APPNAME"), Some("uBlock Origin Lite"));
        assert_eq!(messages.get("missing"), None);
        assert_eq!(messages.len(), 2);
    }

    #[test]
    fn rejects_an_entry_without_a_message() {
        assert!(I18nMessages::parse(br#"{"appName": {"description": "name"}}"#).is_err());
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/common/message_bundle.cc
    #[test]
    fn reserved_messages_follow_the_ui_locale_and_cannot_be_declared() {
        assert_eq!(
            reserved_message("@@ui_locale", "abc", "en-US"),
            Some("en_US".to_owned())
        );
        assert_eq!(
            reserved_message("@@EXTENSION_ID", "abc", "en-US"),
            Some("abc".to_owned())
        );
        assert_eq!(
            reserved_message("@@bidi_dir", "abc", "en-US"),
            Some("ltr".to_owned())
        );
        assert_eq!(
            reserved_message("@@bidi_start_edge", "abc", "ar-EG"),
            Some("right".to_owned())
        );
        assert_eq!(reserved_message("@@unknown", "abc", "en-US"), None);
        assert!(I18nMessages::parse(br#"{"@@ui_locale": {"message": "x"}}"#).is_err());
    }

    #[test]
    fn rejects_a_non_object_document() {
        assert!(I18nMessages::parse(b"[]").is_err());
    }

    // https://developer.chrome.com/docs/extensions/reference/api/i18n#method-getMessage
    #[test]
    fn substitutions_and_placeholders_follow_the_message_bundle_rules() {
        let messages = I18nMessages::parse(
            br#"{
                "greeting": {
                    "message": "Hello $1, open $URL$ ($$5)",
                    "placeholders": {"url": {"content": "$2"}}
                },
                "missingSubstitution": {"message": "value [$3]"},
                "orphanPlaceholder": {"message": "keep $NOPE$"}
            }"#,
        )
        .expect("messages");
        assert_eq!(
            messages.resolve(
                "greeting",
                &["Ada".to_owned(), "https://a.test/".to_owned()]
            ),
            Some("Hello Ada, open https://a.test/ ($5)".to_owned())
        );
        assert_eq!(
            messages.resolve("missingSubstitution", &[]),
            Some("value []".to_owned())
        );
        assert_eq!(
            messages.resolve("orphanPlaceholder", &[]),
            Some("keep $NOPE$".to_owned())
        );
        assert_eq!(messages.resolve("absent", &[]), None);
    }
}
