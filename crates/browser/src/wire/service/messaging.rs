use renderer::SerializedOrigin;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BroadcastPost {
    pub origin: SerializedOrigin,
    pub name: String,
    pub payload: String,
    pub channel: u64,
}

