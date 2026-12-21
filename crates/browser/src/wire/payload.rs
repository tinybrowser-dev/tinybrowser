use renderer::TabError;
use serde::Serialize;
use serde::de::DeserializeOwned;

// https://docs.rs/postcard/latest/postcard/fn.to_allocvec.html — every reply type derives Serialize over sized fields, so encoding fails only on a serializer bug; the empty payload then fails to decode on the other side, which reports the mismatch.
pub(crate) fn encode<T: Serialize, E: Serialize>(result: &Result<T, E>) -> Vec<u8> {
    match postcard::to_allocvec(result) {
        Ok(bytes) => bytes,
        Err(error) => {
            logging::error!(target: "browser::wire", "reply did not encode: {error}");
            Vec::new()
        }
    }
}

pub(crate) fn decode<T: DeserializeOwned, E: DeserializeOwned>(
    bytes: &[u8],
) -> Result<Result<T, E>, ReplyMismatch> {
    let mismatch = |detail: String| ReplyMismatch {
        message: format!(
            "reply did not decode as {}: {detail}",
            std::any::type_name::<T>()
        ),
    };
    match postcard::take_from_bytes::<Result<T, E>>(bytes) {
        Ok((result, [])) => Ok(result),
        Ok((_, trailing)) => Err(mismatch(format!("{} trailing bytes", trailing.len()))),
        Err(error) => Err(mismatch(error.to_string())),
    }
}

// https://source.chromium.org/chromium/chromium/src/+/main:content/browser/bad_message.h — a reply that does not match its request is a protocol violation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplyMismatch {
    pub message: String,
}

impl From<ReplyMismatch> for TabError {
    fn from(ReplyMismatch { message }: ReplyMismatch) -> Self {
        Self::ProtocolMismatch { message }
    }
}
