use renderer::{ExecutionTarget, SerializedOrigin, StorageKind, WindowId};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Get {
    pub kind: StorageKind,
    pub origin: SerializedOrigin,
    pub key: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Keys {
    pub kind: StorageKind,
    pub origin: SerializedOrigin,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Set {
    pub kind: StorageKind,
    pub origin: SerializedOrigin,
    pub url: String,
    pub key: String,
    pub value: String,
    pub source: ExecutionTarget,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Remove {
    pub kind: StorageKind,
    pub origin: SerializedOrigin,
    pub url: String,
    pub key: String,
    pub source: ExecutionTarget,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Clear {
    pub kind: StorageKind,
    pub origin: SerializedOrigin,
    pub url: String,
    pub source: ExecutionTarget,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RemoteSessionGet {
    pub window: WindowId,
    pub origin: SerializedOrigin,
    pub key: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CookieGet {
    pub url: String,
    pub partition_key: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CookieSet {
    pub value: String,
    pub url: String,
    pub partition_key: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CookieStoreGet {
    pub url: String,
    pub partition_key: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CookieStoreSet {
    pub write: net::ScriptCookieWrite,
    pub url: String,
    pub partition_key: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BlobCreate {
    pub scope: u64,
    pub origin: SerializedOrigin,
    #[serde(with = "net::wire_bytes::vec_u8")]
    pub contents: Vec<u8>,
    pub content_type: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BlobResolve {
    pub scope: u64,
    pub origin: SerializedOrigin,
    pub requester: renderer::BlobRequester,
    pub url: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BlobSameOrigin {
    pub scope: u64,
    pub origin: SerializedOrigin,
    pub url: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BlobRevoke {
    pub scope: u64,
    pub origin: SerializedOrigin,
    pub url: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BlobUnload {
    pub scope: u64,
}
