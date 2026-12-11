use std::fmt;
use std::fmt::Write as _;
use std::path::Path;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use sha2::{Digest, Sha256};

use crate::error::ExtensionIdError;

const ID_BYTES: usize = 16;
const ID_CHARACTERS: usize = ID_BYTES * 2;

// https://source.chromium.org/chromium/chromium/src/+/main:components/crx_file/id_util.cc — the id is the first 16 SHA-256 bytes in the a..p alphabet, so a host is never numeric.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ExtensionId([u8; ID_BYTES]);

impl ExtensionId {
    #[must_use]
    pub fn from_digest(digest: &[u8; 32]) -> Self {
        let mut bytes = [0; ID_BYTES];
        bytes.copy_from_slice(&digest[..ID_BYTES]);
        Self(bytes)
    }

    #[must_use]
    pub fn from_bytes(bytes: &[u8]) -> Self {
        Self::from_digest(&sha256(bytes))
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:components/crx_file/id_util.cc — an unpacked extension with no manifest key hashes the absolute path bytes.
    #[must_use]
    pub fn from_path(path: &Path) -> Self {
        Self::from_bytes(path.as_os_str().as_encoded_bytes())
    }

    #[must_use]
    pub fn from_crx_id_bytes(bytes: &[u8]) -> Option<Self> {
        let bytes: [u8; ID_BYTES] = bytes.try_into().ok()?;
        Some(Self(bytes))
    }

    pub fn parse(value: &str) -> Result<Self, ExtensionIdError> {
        if value.chars().count() != ID_CHARACTERS {
            return Err(ExtensionIdError::Length(value.chars().count()));
        }
        let mut bytes = [0; ID_BYTES];
        for (index, character) in value.chars().enumerate() {
            let lower = character.to_ascii_lowercase();
            let nibble = match lower {
                'a'..='p' => lower as u8 - b'a',
                other => return Err(ExtensionIdError::Character(other)),
            };
            bytes[index / 2] |= nibble << if index % 2 == 0 { 4 } else { 0 };
        }
        Ok(Self(bytes))
    }

    #[must_use]
    pub fn as_bytes(&self) -> &[u8; ID_BYTES] {
        &self.0
    }

    #[must_use]
    pub fn host(&self) -> String {
        format!("chrome-extension://{self}")
    }
}

fn alphabet(nibble: u8) -> char {
    char::from(b'a' + nibble)
}

#[must_use]
pub(crate) fn sha256(bytes: &[u8]) -> [u8; 32] {
    let digest = Sha256::digest(bytes);
    let mut output = [0; 32];
    output.copy_from_slice(&digest);
    output
}

impl fmt::Display for ExtensionId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        for byte in self.0 {
            formatter.write_char(alphabet(byte >> 4))?;
            formatter.write_char(alphabet(byte & 0x0f))?;
        }
        Ok(())
    }
}

impl Serialize for ExtensionId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for ExtensionId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        Self::parse(&raw).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::ExtensionId;

    #[test]
    fn id_uses_the_a_to_p_alphabet() {
        let id = ExtensionId::parse("abcdefghijklmnopabcdefghijklmnop").expect("id");
        assert_eq!(id.to_string(), "abcdefghijklmnopabcdefghijklmnop");
        assert_eq!(id.as_bytes()[0], 0x01);
        assert_eq!(id.as_bytes()[7], 0xef);
    }

    #[test]
    fn id_parse_accepts_uppercase_and_normalizes() {
        let id = ExtensionId::parse("ABCDEFGHIJKLMNOPABCDEFGHIJKLMNOP").expect("id");
        assert_eq!(id.to_string(), "abcdefghijklmnopabcdefghijklmnop");
    }

    #[test]
    fn id_parse_rejects_other_alphabet_and_length() {
        assert!(ExtensionId::parse("abcdefghijklmnopabcdefghijklmnoq").is_err());
        assert!(ExtensionId::parse("abcdefghijklmnop").is_err());
    }

    #[test]
    fn id_from_digest_takes_the_first_16_bytes() {
        let mut digest = [0; 32];
        digest[..16].copy_from_slice(&[0xab; 16]);
        digest[16..].copy_from_slice(&[0xff; 16]);
        assert_eq!(
            ExtensionId::from_digest(&digest).to_string(),
            "klklklklklklklklklklklklklklklkl"
        );
    }

    #[test]
    fn id_host_is_the_extension_scheme() {
        let id = ExtensionId::parse("abcdefghijklmnopabcdefghijklmnop").expect("id");
        assert_eq!(
            id.host(),
            "chrome-extension://abcdefghijklmnopabcdefghijklmnop"
        );
    }
}
