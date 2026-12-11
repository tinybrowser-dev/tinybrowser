// https://w3c.github.io/webdriver-bidi/#protocol-modules
// https://developer.chrome.com/docs/extensions/reference/api/test

use std::sync::Arc;

use browser::{ExtensionTestConfig, ExtensionTestEvent};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::broadcast;

use crate::bidi::BidiState;
use crate::bidi::protocol::{BidiError, BidiResult};

pub(crate) const MODULE: &str = "tinybrowser:extensionTest";

const RESULT: &str = "tinybrowser:extensionTest.result";
const MESSAGE: &str = "tinybrowser:extensionTest.message";
const SCRIPT_RESULT: &str = "tinybrowser:extensionTest.scriptResult";
const LOG: &str = "tinybrowser:extensionTest.log";
const STARTED: &str = "tinybrowser:extensionTest.started";
const FINISHED: &str = "tinybrowser:extensionTest.finished";

pub(crate) const EVENTS: [&str; 6] = [RESULT, MESSAGE, SCRIPT_RESULT, LOG, STARTED, FINISHED];

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Configure {
    #[serde(default)]
    custom_arg: Option<String>,
    #[serde(default)]
    test_server_port: Option<u16>,
    #[serde(default)]
    test_data_directory: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ReplyMessage {
    id: u64,
    #[serde(default)]
    response: Option<String>,
    #[serde(default)]
    error: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SendMessage {
    extension: String,
    message: String,
    last_message: bool,
}

pub(crate) fn configure(state: &Arc<BidiState>, params: &Value) -> BidiResult {
    require_enabled(state)?;
    let params: Configure = parse(params)?;
    state.browser.configure_extension_test(ExtensionTestConfig {
        custom_arg: params.custom_arg,
        test_server_port: params.test_server_port,
        test_data_directory: params.test_data_directory,
    });
    Ok(json!({}))
}

pub(crate) fn reply_message(state: &Arc<BidiState>, params: &Value) -> BidiResult {
    require_enabled(state)?;
    let params: ReplyMessage = parse(params)?;
    if params.response.is_some() && params.error.is_some() {
        return Err(BidiError::invalid_argument(
            "a reply carries a response or an error, not both",
        ));
    }
    if state
        .browser
        .reply_extension_test_message(params.id, params.response, params.error)
    {
        Ok(json!({}))
    } else {
        Err(BidiError::invalid_argument(format!(
            "no pending extension test message {}",
            params.id
        )))
    }
}

pub(crate) fn send_message(state: &Arc<BidiState>, params: &Value) -> BidiResult {
    require_enabled(state)?;
    let params: SendMessage = parse(params)?;
    let id = browser::ExtensionId::parse(&params.extension)
        .map_err(|error| BidiError::invalid_argument(format!("extension: {error}")))?;
    if !state.browser.has_extension(id) {
        return Err(BidiError::no_such_web_extension(format!(
            "no extension {} is installed",
            params.extension
        )));
    }
    if state
        .browser
        .send_extension_test_message(id, params.message, params.last_message)
    {
        Ok(json!({}))
    } else {
        Err(BidiError::invalid_argument(
            "the extension has no context listening for test messages",
        ))
    }
}

pub(crate) async fn forward(
    state: Arc<BidiState>,
    mut events: broadcast::Receiver<ExtensionTestEvent>,
) {
    loop {
        match events.recv().await {
            Ok(event) => {
                let (method, params) = event_json(event);
                state.emit(method, None, params).await;
            }
            Err(broadcast::error::RecvError::Lagged(skipped)) => {
                logging::warn!(
                    target: "bidi",
                    "extension test broadcast lagged by {skipped} events"
                );
            }
            Err(broadcast::error::RecvError::Closed) => break,
        }
    }
}

fn require_enabled(state: &Arc<BidiState>) -> Result<(), BidiError> {
    if state.browser.extension_test_enabled() {
        Ok(())
    } else {
        Err(BidiError::unsupported_operation(
            "the extension test API is not enabled; start the daemon with --extension-test-api",
        ))
    }
}

fn parse<T: serde::de::DeserializeOwned>(params: &Value) -> Result<T, BidiError> {
    serde_json::from_value(params.clone())
        .map_err(|error| BidiError::invalid_argument(error.to_string()))
}

fn event_json(event: ExtensionTestEvent) -> (&'static str, Value) {
    match event {
        ExtensionTestEvent::Result { passed, message } => {
            (RESULT, json!({ "passed": passed, "message": message }))
        }
        ExtensionTestEvent::Message { id, message } => {
            (MESSAGE, json!({ "id": id, "message": message }))
        }
        ExtensionTestEvent::ScriptResult { result } => {
            (SCRIPT_RESULT, json!({ "result": result.to_json() }))
        }
        ExtensionTestEvent::Log { message } => (LOG, json!({ "message": message })),
        ExtensionTestEvent::TestStarted { test_name } => {
            (STARTED, json!({ "testName": test_name }))
        }
        ExtensionTestEvent::TestFinished {
            test_name,
            passed,
            remaining_tests,
            assertion_description,
            message,
        } => (
            FINISHED,
            json!({
                "testName": test_name,
                "passed": passed,
                "remainingTests": remaining_tests,
                "assertionDescription": assertion_description,
                "message": message,
            }),
        ),
    }
}
