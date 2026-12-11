use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

use ::extensions::{ExtensionId, StructuredValue};

// https://developer.chrome.com/docs/extensions/reference/api/test#method-getConfig
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExtensionTestConfig {
    pub custom_arg: Option<String>,
    pub test_server_port: Option<u16>,
    pub test_data_directory: Option<String>,
}

impl ExtensionTestConfig {
    #[must_use]
    pub fn to_structured(&self) -> StructuredValue {
        let mut object = BTreeMap::new();
        if let Some(custom_arg) = &self.custom_arg {
            object.insert(
                "customArg".to_owned(),
                StructuredValue::String(custom_arg.clone()),
            );
        }
        if let Some(port) = self.test_server_port {
            let mut server = BTreeMap::new();
            server.insert("port".to_owned(), StructuredValue::from(u64::from(port)));
            object.insert("testServer".to_owned(), StructuredValue::Object(server));
        }
        if let Some(directory) = &self.test_data_directory {
            object.insert(
                "testDataDirectory".to_owned(),
                StructuredValue::String(directory.clone()),
            );
        }
        StructuredValue::Object(object)
    }
}

// https://source.chromium.org/chromium/chromium/src/+/main:extensions/test/result_catcher.cc
// https://source.chromium.org/chromium/chromium/src/+/main:extensions/test/extension_test_message_listener.cc
#[derive(Clone, Debug, PartialEq)]
pub enum ExtensionTestEvent {
    Result {
        passed: bool,
        message: Option<String>,
    },
    Message {
        id: u64,
        message: String,
    },
    ScriptResult {
        result: StructuredValue,
    },
    Log {
        message: String,
    },
    TestStarted {
        test_name: String,
    },
    TestFinished {
        test_name: String,
        passed: bool,
        remaining_tests: u64,
        assertion_description: String,
        message: Option<String>,
    },
}

#[derive(Clone, Debug)]
pub(crate) struct PendingTestMessage {
    pub(crate) extension: ExtensionId,
}

#[derive(Default)]
pub(crate) struct TestState {
    config: Mutex<ExtensionTestConfig>,
    pending: Mutex<BTreeMap<u64, PendingTestMessage>>,
}

impl TestState {
    pub(crate) fn config(&self) -> ExtensionTestConfig {
        self.config
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub(crate) fn set_config(&self, config: ExtensionTestConfig) {
        *self.config.lock().unwrap_or_else(PoisonError::into_inner) = config;
    }

    pub(crate) fn insert_pending(&self, id: u64, extension: ExtensionId) {
        self.pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(id, PendingTestMessage { extension });
    }

    pub(crate) fn remove_pending(&self, id: u64) -> Option<PendingTestMessage> {
        self.pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&id)
    }
}

#[cfg(test)]
mod tests {
    use ::extensions::{ExtensionId, StructuredValue};

    use super::{ExtensionTestConfig, TestState};

    #[test]
    fn config_maps_to_the_documented_object() {
        let config = ExtensionTestConfig {
            custom_arg: Some("value".to_owned()),
            test_server_port: Some(8080),
            test_data_directory: Some("file:///test-data/".to_owned()),
        };
        assert_eq!(
            config.to_structured(),
            StructuredValue::Object(
                [
                    (
                        "customArg".to_owned(),
                        StructuredValue::String("value".to_owned()),
                    ),
                    (
                        "testServer".to_owned(),
                        StructuredValue::Object(
                            [("port".to_owned(), StructuredValue::Number(8080.0))]
                                .into_iter()
                                .collect(),
                        ),
                    ),
                    (
                        "testDataDirectory".to_owned(),
                        StructuredValue::String("file:///test-data/".to_owned()),
                    ),
                ]
                .into_iter()
                .collect(),
            )
        );
    }

    #[test]
    fn empty_config_omits_every_optional_field() {
        assert_eq!(
            ExtensionTestConfig::default().to_structured(),
            StructuredValue::Object(std::collections::BTreeMap::new())
        );
    }

    #[test]
    fn a_pending_message_is_taken_once() {
        let state = TestState::default();
        let extension = ExtensionId::from_bytes(b"extension");
        state.insert_pending(7, extension);
        assert_eq!(
            state.remove_pending(7).map(|pending| pending.extension),
            Some(extension)
        );
        assert!(state.remove_pending(7).is_none());
    }
}
