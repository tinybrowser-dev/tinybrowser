use renderer::ScriptKey;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Load {
    pub key: ScriptKey,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Store {
    pub key: ScriptKey,
    #[serde(with = "net::wire_bytes::vec_u8")]
    pub bytecode: Vec<u8>,
}
