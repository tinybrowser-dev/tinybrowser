use std::collections::BTreeMap;

use serde_json::Value;

use crate::error::I18nError;

// https://developer.chrome.com/docs/extensions/reference/api/i18n
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct I18nMessages {
    messages: BTreeMap<String, String>,
}

impl I18nMessages {
    pub fn parse(json: &[u8]) -> Result<Self, I18nError> {
        let value: Value = serde_json::from_slice(json).map_err(I18nError::Json)?;
        let Value::Object(object) = value else {
            return Err(I18nError::NotAnObject);
        };
        let mut messages = BTreeMap::new();
        for (key, value) in object {
            let Value::Object(entry) = value else {
                return Err(I18nError::InvalidEntry(key));
            };
            let Some(Value::String(message)) = entry.get("message") else {
                return Err(I18nError::MissingMessage(key));
            };
            messages.insert(key.to_lowercase(), message.clone());
        }
        Ok(Self { messages })
    }

    // https://developer.chrome.com/docs/extensions/reference/api/i18n — message names are case-insensitive.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<&str> {
        self.messages.get(&key.to_lowercase()).map(String::as_str)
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

#[cfg(test)]
mod tests {
    use super::I18nMessages;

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

    #[test]
    fn rejects_a_non_object_document() {
        assert!(I18nMessages::parse(b"[]").is_err());
    }
}
