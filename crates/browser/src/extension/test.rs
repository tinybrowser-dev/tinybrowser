use rt::SyncMutex;
use std::collections::BTreeMap;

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
    config: SyncMutex<ExtensionTestConfig>,
    pending: SyncMutex<BTreeMap<u64, PendingTestMessage>>,
}

impl TestState {
    pub(crate) fn config(&self) -> ExtensionTestConfig {
        self.config.lock().clone()
    }

    pub(crate) fn set_config(&self, config: ExtensionTestConfig) {
        *self.config.lock() = config;
    }

    pub(crate) fn insert_pending(&self, id: u64, extension: ExtensionId) {
        self.pending
            .lock()
            .insert(id, PendingTestMessage { extension });
    }

    pub(crate) fn remove_pending(&self, id: u64) -> Option<PendingTestMessage> {
        self.pending.lock().remove(&id)
    }
}
