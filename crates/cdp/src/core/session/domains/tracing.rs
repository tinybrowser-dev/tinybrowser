use cdp_protocol::tracing as cdp;
use serde_json::json;

use crate::core::dispatch::{Outcome, reply};
use crate::core::session::PageSession;

impl PageSession {
    pub(super) fn tracing(&self, command: &cdp::Command) -> Outcome {
        match command {
            // https://chromedevtools.github.io/devtools-protocol/tot/Tracing/#method-end
            cdp::Command::End(_) => {
                let mut state = self.state();
                let mut metadata = serde_json::Map::new();
                metadata.insert("name".to_owned(), json!("process_name"));
                metadata.insert("ph".to_owned(), json!("M"));
                metadata.insert("args".to_owned(), json!({"name": "tinybrowser"}));
                state.push_event(&cdp::DataCollectedEvent {
                    value: vec![metadata],
                });
                state.push_event(&cdp::TracingCompleteEvent {
                    data_loss_occurred: false,
                    stream: None,
                    trace_format: None,
                    stream_compression: None,
                });
                reply::<cdp::EndParams>(cdp::EndResult {})
            }
        }
    }
}
