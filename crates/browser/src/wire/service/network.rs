use renderer::{DialRequest, StreamId};
use serde::{Deserialize, Serialize};

use crate::exchange::RequestId;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Dial(pub Box<DialRequest>);

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CancelDial {
    pub id: RequestId,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DialRead {
    pub id: StreamId,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CancelStream {
    pub id: StreamId,
}
