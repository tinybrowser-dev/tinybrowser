use renderer::{DialRequest, StreamId, UploadId, UploadPart};
use serde::{Deserialize, Serialize};

use crate::exchange::RequestId;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Dial(pub Box<DialRequest>);

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CancelDial {
    pub id: RequestId,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ReadBody {
    pub id: StreamId,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CancelStream {
    pub id: StreamId,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SendUpload {
    pub id: UploadId,
    pub part: UploadPart,
}
