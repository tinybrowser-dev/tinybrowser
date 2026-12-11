use sha2::{Digest, Sha256};

use crate::error::CrxError;
use crate::id::{ExtensionId, sha256};
use crate::wire::{Field, Reader};

pub const CRX3_MAGIC: &[u8; 4] = b"Cr24";

const CRX3_VERSION: u32 = 3;
const PREAMBLE_BYTES: usize = 12;
const CRX_ID_BYTES: usize = 16;

// https://source.chromium.org/chromium/chromium/src/+/main:components/crx_file/crx_file.h — "CRX3 SignedData" plus the NUL octet.
const SIGNATURE_CONTEXT: &[u8] = b"CRX3 SignedData\0";

// https://source.chromium.org/chromium/chromium/src/+/main:components/crx_file/crx_verifier.cc — SHA-256 of the DER SPKI "ecdsa_2017_public" Chrome Web Store publisher key.
const WEB_STORE_PUBLISHER_KEY_SHA256: [u8; 32] = [
    0x61, 0xf7, 0xf2, 0xa6, 0xbf, 0xcf, 0x74, 0xcd, 0x0b, 0xc1, 0xfe, 0x24, 0x97, 0xcc, 0x9b, 0x04,
    0x25, 0x4c, 0x65, 0x8f, 0x79, 0xf2, 0x14, 0x53, 0x92, 0x86, 0x7e, 0xa8, 0x36, 0x63, 0x67, 0xcf,
];

// https://source.chromium.org/chromium/chromium/src/+/main:components/crx_file/crx3.proto
const FIELD_SHA256_WITH_RSA: u64 = 2;
const FIELD_SHA256_WITH_ECDSA: u64 = 3;
const FIELD_SIGNED_HEADER_DATA: u64 = 10000;
const FIELD_PUBLIC_KEY: u64 = 1;
const FIELD_SIGNATURE: u64 = 2;
const FIELD_CRX_ID: u64 = 1;

const ZIP_END_TOKENS: [&[u8; 4]; 3] = [b"PK\x05\x06", b"PK\x06\x07", b"PK\x06\x06"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VerifiedCrx3<'a> {
    pub id: ExtensionId,
    pub public_key: &'a [u8],
    pub archive: &'a [u8],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Proof<'a> {
    public_key: &'a [u8],
    signature: &'a [u8],
}

#[must_use]
pub fn is_crx3(bytes: &[u8]) -> bool {
    bytes.starts_with(CRX3_MAGIC)
}

// https://source.chromium.org/chromium/chromium/src/+/main:components/crx_file/crx_verifier.cc
pub fn verify_crx3(
    bytes: &[u8],
    require_web_store_publisher: bool,
) -> Result<VerifiedCrx3<'_>, CrxError> {
    let publisher_key = require_web_store_publisher.then_some(&WEB_STORE_PUBLISHER_KEY_SHA256);
    verify_with_publisher(bytes, publisher_key)
}

fn verify_with_publisher<'a>(
    bytes: &'a [u8],
    publisher_key_sha256: Option<&[u8; 32]>,
) -> Result<VerifiedCrx3<'a>, CrxError> {
    let preamble = bytes
        .get(..PREAMBLE_BYTES)
        .ok_or(CrxError::TruncatedPreamble)?;
    if !is_crx3(preamble) {
        return Err(CrxError::BadMagic);
    }
    let version = u32::from_le_bytes([preamble[4], preamble[5], preamble[6], preamble[7]]);
    if version != CRX3_VERSION {
        return Err(CrxError::UnsupportedVersion(version));
    }
    let header_length = u32::from_le_bytes([preamble[8], preamble[9], preamble[10], preamble[11]]);
    let header_length =
        usize::try_from(header_length).map_err(|_| CrxError::HeaderOutOfBounds {
            length: u64::from(header_length),
        })?;
    let header_end =
        PREAMBLE_BYTES
            .checked_add(header_length)
            .ok_or(CrxError::HeaderOutOfBounds {
                length: header_length as u64,
            })?;
    let header = bytes
        .get(PREAMBLE_BYTES..header_end)
        .ok_or(CrxError::HeaderOutOfBounds {
            length: header_length as u64,
        })?;
    if ZIP_END_TOKENS
        .iter()
        .any(|token| header.windows(token.len()).any(|window| window == *token))
    {
        return Err(CrxError::HeaderContainsZipEnd);
    }

    let header = parse_header(header)?;
    let declared_id = parse_signed_id(header.signed_header_data)?;

    let mut developer_public_key = None;
    let mut found_publisher_key = false;
    for (kind, proof) in header
        .rsa
        .iter()
        .map(|proof| ("rsa", *proof))
        .chain(header.ecdsa.iter().map(|proof| ("ecdsa", *proof)))
    {
        // https://source.chromium.org/chromium/chromium/src/+/main:components/crx_file/crx_verifier.cc — every proof is checked, and the key that hashes to the declared id is the developer key.
        if ExtensionId::from_bytes(proof.public_key) == declared_id {
            developer_public_key = Some(proof);
        }
        let key_sha256 = sha256(proof.public_key);
        found_publisher_key |= publisher_key_sha256.is_some_and(|expected| *expected == key_sha256);
        check_public_key(kind, proof.public_key)?;
    }
    let developer_public_key = developer_public_key.ok_or(CrxError::PublicKeyIdMismatch {
        declared: declared_id,
    })?;
    if publisher_key_sha256.is_some() && !found_publisher_key {
        return Err(CrxError::MissingWebStorePublisherProof);
    }

    let archive = &bytes[header_end..];
    let signed_header_data = header.signed_header_data;
    let signed_length =
        u32::try_from(signed_header_data.len()).map_err(|_| CrxError::HeaderOutOfBounds {
            length: signed_header_data.len() as u64,
        })?;
    let mut digest = Sha256::new();
    digest.update(SIGNATURE_CONTEXT);
    digest.update(signed_length.to_le_bytes());
    digest.update(signed_header_data);
    digest.update(archive);
    let digest = digest.finalize();

    for proof in &header.rsa {
        verify_rsa(proof, digest.as_slice())?;
    }
    for proof in &header.ecdsa {
        verify_ecdsa(proof, digest.as_slice())?;
    }

    Ok(VerifiedCrx3 {
        id: declared_id,
        public_key: developer_public_key.public_key,
        archive,
    })
}

struct Header<'a> {
    rsa: Vec<Proof<'a>>,
    ecdsa: Vec<Proof<'a>>,
    signed_header_data: &'a [u8],
}

fn parse_header(header: &[u8]) -> Result<Header<'_>, CrxError> {
    let mut rsa = Vec::new();
    let mut ecdsa = Vec::new();
    let mut signed_header_data = None;
    let mut reader = Reader::new(header);
    while let Some((field, value)) = reader.next_field().map_err(CrxError::MalformedHeader)? {
        match (field, value) {
            (FIELD_SHA256_WITH_RSA, Field::LengthDelimited(bytes)) => rsa.push(parse_proof(bytes)?),
            (FIELD_SHA256_WITH_ECDSA, Field::LengthDelimited(bytes)) => {
                ecdsa.push(parse_proof(bytes)?);
            }
            (FIELD_SIGNED_HEADER_DATA, Field::LengthDelimited(bytes)) => {
                signed_header_data = Some(bytes);
            }
            _ => {}
        }
    }
    let signed_header_data =
        signed_header_data.ok_or(CrxError::MissingHeaderField("signed_header_data"))?;
    Ok(Header {
        rsa,
        ecdsa,
        signed_header_data,
    })
}

fn parse_proof(bytes: &[u8]) -> Result<Proof<'_>, CrxError> {
    let mut public_key = None;
    let mut signature = None;
    let mut reader = Reader::new(bytes);
    while let Some((field, value)) = reader.next_field().map_err(CrxError::MalformedHeader)? {
        match (field, value) {
            (FIELD_PUBLIC_KEY, Field::LengthDelimited(bytes)) => public_key = Some(bytes),
            (FIELD_SIGNATURE, Field::LengthDelimited(bytes)) => signature = Some(bytes),
            _ => {}
        }
    }
    Ok(Proof {
        public_key: public_key.ok_or(CrxError::MissingHeaderField("proof.public_key"))?,
        signature: signature.ok_or(CrxError::MissingHeaderField("proof.signature"))?,
    })
}

fn parse_signed_id(signed_header_data: &[u8]) -> Result<ExtensionId, CrxError> {
    let mut crx_id = None;
    let mut reader = Reader::new(signed_header_data);
    while let Some((field, value)) = reader.next_field().map_err(CrxError::MalformedSignedData)? {
        if let (FIELD_CRX_ID, Field::LengthDelimited(bytes)) = (field, value) {
            crx_id = Some(bytes);
        }
    }
    let crx_id = crx_id.ok_or(CrxError::MissingHeaderField("signed_header_data.crx_id"))?;
    if crx_id.len() != CRX_ID_BYTES {
        return Err(CrxError::InvalidCrxIdLength(crx_id.len()));
    }
    ExtensionId::from_crx_id_bytes(crx_id).ok_or(CrxError::InvalidCrxIdLength(crx_id.len()))
}

fn check_public_key(kind: &'static str, public_key_der: &[u8]) -> Result<(), CrxError> {
    match kind {
        "rsa" => rsa_public_key(public_key_der).map(|_| ()),
        "ecdsa" => p256_public_key(public_key_der).map(|_| ()),
        other => Err(CrxError::InvalidPublicKey { kind: other }),
    }
}

fn rsa_public_key(public_key_der: &[u8]) -> Result<rsa::PublicKey, CrxError> {
    use rsa::pkcs8::DecodePublicKey as _;

    rsa::PublicKey::from_public_key_der(public_key_der)
        .map_err(|_| CrxError::InvalidPublicKey { kind: "rsa" })
}

fn p256_public_key(public_key_der: &[u8]) -> Result<p256::ecdsa::VerifyingKey, CrxError> {
    use p256::pkcs8::DecodePublicKey as _;
    p256::ecdsa::VerifyingKey::from_public_key_der(public_key_der)
        .map_err(|_| CrxError::InvalidPublicKey { kind: "ecdsa" })
}

fn verify_rsa(proof: &Proof<'_>, digest: &[u8]) -> Result<(), CrxError> {
    let kind = "rsa";
    rsa_public_key(proof.public_key)?
        .pkcs1v15_verify_prehash::<Sha256>(digest, proof.signature)
        .map_err(|_| CrxError::SignatureMismatch { kind })
}

fn verify_ecdsa(proof: &Proof<'_>, digest: &[u8]) -> Result<(), CrxError> {
    use signature::hazmat::PrehashVerifier as _;

    let kind = "ecdsa";
    let key = p256_public_key(proof.public_key)?;
    let signature = p256::ecdsa::Signature::from_der(proof.signature)
        .map_err(|_| CrxError::InvalidSignatureEncoding { kind })?;
    key.verify_prehash(digest, &signature)
        .map_err(|_| CrxError::SignatureMismatch { kind })
}

#[cfg(test)]
const RSA_KEY_PKCS8: &str = concat!(
    "MIIEvgIBADANBgkqhkiG9w0BAQEFAASCBKgwggSkAgEAAoIBAQDTmxvT8pXzowHDQBweFWPYS4QaG4cIxIbQ1qhLS5Eo/ZXT",
    "7JOyHCL2upgEC78xLIQ9VYVwZh6RRK9AQWrck+k/00uXbp6VsfFrwMZ+35lOaGl4F2Ma6idTTB3AUo32kA2DPFMyyKnJVxUy",
    "5AWURJeSDteU1JI8EqI6y23MPaKu1UNwTeGdgEuf40wqTbs63i1SQtSo/NKdtguwpnPzi/INszPZN8bRccCHkQ7TdKbuFXKZ",
    "q0TucmycUbNc4UE8IqBg1LuTI+woCYEozIvZ/sbw+WYMnCc7mbIIxcHU+ehT5y2ikNXTk846ZvtE3rr2sSsZHAIYUacNZQwc",
    "8yixyuU5AgMBAAECggEAEM1HXaIssWp/TJVV1jatFaLTY65NX88ZBFKTDN18cnSGNcxaYuFUjmI9CU80eG9YNbWJcaYOJcs+",
    "HhxDo62T7vc0UJseOPUm3f8x06el+OGWBEzZF+1BP54y249CifIgvIuo8IaZ4qyJOJ/96Gq03UpT6FOjo+T34DLAbl/zf622",
    "3UI+nnl2evSvLtpndoYWbwHf+UBZkdRYJaO9xRgmZhM8xZI2XLQAz7RZpw3VtPoy+brTB1POUUFOoJj8yqx4AsNtxM3B7cvU",
    "ojSCQm5FLrn27gV65pqOshoIvHzi1pMNW+F6JCz68m+lU8wkEqKyZA9n0J/C9BUglPhOO4xsrQKBgQDyy3U46tkRNrVBTZ3Q",
    "CSLdpVFRqjnj3eFF7uEYvNUMV6bV9jqljFLg1vJcmqM9UBgRbk1HxGUe54BhWmM0dSUF28ua2jDtxGELXW1P2wl2cx9aSopg",
    "SevqiEdRjDIkbn3ZelQ980g9jGqEMibivLw/f/JPOWP3hxBdBZDh5iQETQKBgQDfHWTfHyZArMpqRkSumfx/QUn3PMfiszEz",
    "BTxHL+FXRHMeX2eK68ngO6/ieZWQ4l0RFT02TzcAcS4oW7ocSl28Ap81cmO5vzXDx41n59wPMoOjlnZWDI3GfFAz+EQm2rqq",
    "BMAXWI8z4HfiFoUhc8jp8Ab171Gr1766hkNoqU5KnQKBgQDu9s9GGOdSaO0W/ASiOAvH6SlTXl6h5sUNJqMHzPtHrZF4L2Pj",
    "gmwj/YsHF/AorYcyyMRpKWR5eVLC/sp7W/z3ejA4Fh5oNotpOygWm7gBjCdEn+73/GmlKUJAgeLsNo/JF/yICMWGRoij2hSp",
    "vybsvMpJrWu1uYqic5L4s6GpVQKBgCKYejWmrNXGdTR5ZNj2A5Lv2ro9cHkUdAKHQ0t+fyB6+qaxAGsoGItudd1WIPzwPKIT",
    "ewRa0Bp/cjrLzlXoqhQnC+zLqe75WSrcXG7KIvMwT/0jrYG2PJ2UVRNZ4adsrxkB149HKh1PJwelmksPmw27LDkiPLW6pFZj",
    "zzwBVKR5AoGBALBJk+nbo9VCWA0fLMj3UQi9y3cylAn+jrW/K0vL9mIgiTqxBQWDIkMOiWhRdXubs0lvttQhXepNCVwIucVc",
    "4Okckctlcs4BmDzUO2Dz5YPw7w6mDOMEzjJgWmiekCT0Ck22xaKSOuyEVNpkMLLHJh6o+/Fkz/tcgxn1NeXye/mY",
);

#[cfg(test)]
const ECDSA_KEY_PKCS8: &str = concat!(
    "MIGHAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBG0wawIBAQQgesK3IIRIYC7ROiKUgxxqYxhywtVWS5Aj5jURwgOYVL2hRANC",
    "AARgkmrxD4KpZLEE1fJfgz5p/LFlAbeFolfet2g6Uj1sSX9Z4vP+LVLVTo7N+QswWM6HQ1X9yf/chDtmxBVH1aaB",
);

#[cfg(test)]
mod tests {
    use base64::Engine as _;
    use p256::pkcs8::DecodePrivateKey as _;

    use rsa::pkcs8::EncodePublicKey as _;
    use sha2::{Digest, Sha256};
    use signature::Signer as _;

    use super::{
        CRX3_MAGIC, ECDSA_KEY_PKCS8, RSA_KEY_PKCS8, SIGNATURE_CONTEXT, is_crx3, verify_crx3,
        verify_with_publisher,
    };
    use crate::error::CrxError;
    use crate::id::ExtensionId;

    struct Keys {
        rsa: rsa::PrivateKey,
        ecdsa: p256::SecretKey,
    }

    fn keys() -> Keys {
        let rsa = rsa::PrivateKey::from_pkcs8_der(
            &base64::engine::general_purpose::STANDARD
                .decode(RSA_KEY_PKCS8)
                .expect("rsa der"),
        )
        .expect("rsa key");
        let ecdsa = p256::SecretKey::from_pkcs8_der(
            &base64::engine::general_purpose::STANDARD
                .decode(ECDSA_KEY_PKCS8)
                .expect("ecdsa der"),
        )
        .expect("ecdsa key");
        Keys { rsa, ecdsa }
    }

    fn varint(mut value: u64, out: &mut Vec<u8>) {
        loop {
            let byte = u8::try_from(value & 0x7f).expect("byte");
            value >>= 7;
            if value == 0 {
                out.push(byte);
                return;
            }
            out.push(byte | 0x80);
        }
    }

    fn bytes_field(field: u64, bytes: &[u8], out: &mut Vec<u8>) {
        varint(field << 3 | 2, out);
        varint(u64::try_from(bytes.len()).expect("len"), out);
        out.extend_from_slice(bytes);
    }

    fn signed_data(id: &ExtensionId) -> Vec<u8> {
        let mut data = Vec::new();
        bytes_field(1, id.as_bytes(), &mut data);
        data
    }

    fn proof(public_key: &[u8], signature: &[u8]) -> Vec<u8> {
        let mut proof = Vec::new();
        bytes_field(1, public_key, &mut proof);
        bytes_field(2, signature, &mut proof);
        proof
    }

    fn signed_message(signed_data: &[u8], archive: &[u8]) -> Vec<u8> {
        let mut message = Vec::new();
        message.extend_from_slice(SIGNATURE_CONTEXT);
        message.extend_from_slice(
            &u32::try_from(signed_data.len())
                .expect("signed length")
                .to_le_bytes(),
        );
        message.extend_from_slice(signed_data);
        message.extend_from_slice(archive);
        message
    }

    fn rsa_public_der(key: &rsa::PrivateKey) -> Vec<u8> {
        key.to_public_key()
            .to_public_key_der()
            .expect("public der")
            .as_bytes()
            .to_vec()
    }

    fn ecdsa_public_der(key: &p256::SecretKey) -> Vec<u8> {
        key.public_key()
            .to_public_key_der()
            .expect("public der")
            .as_bytes()
            .to_vec()
    }

    fn rsa_signature(key: &rsa::PrivateKey, message: &[u8]) -> Vec<u8> {
        key.pkcs1v15_sign::<Sha256>(message).expect("rsa sign")
    }

    fn ecdsa_signature(key: &p256::SecretKey, message: &[u8]) -> Vec<u8> {
        let signing = p256::ecdsa::SigningKey::from(key);
        let signature: p256::ecdsa::Signature = signing.sign(message);
        signature.to_der().as_bytes().to_vec()
    }

    #[derive(Clone, Copy)]
    enum Proofs {
        Rsa,
        Ecdsa,
        Both,
    }

    fn build_crx(proofs: Proofs, archive: &[u8]) -> (Vec<u8>, ExtensionId) {
        let keys = keys();
        let signed_id = match proofs {
            Proofs::Ecdsa => ExtensionId::from_bytes(&ecdsa_public_der(&keys.ecdsa)),
            Proofs::Rsa | Proofs::Both => ExtensionId::from_bytes(&rsa_public_der(&keys.rsa)),
        };
        let signed = signed_data(&signed_id);
        let message = signed_message(&signed, archive);
        let mut header = Vec::new();
        if !matches!(proofs, Proofs::Ecdsa) {
            let signature = rsa_signature(&keys.rsa, &message);
            bytes_field(
                2,
                &proof(&rsa_public_der(&keys.rsa), &signature),
                &mut header,
            );
        }
        if !matches!(proofs, Proofs::Rsa) {
            let signature = ecdsa_signature(&keys.ecdsa, &message);
            bytes_field(
                3,
                &proof(&ecdsa_public_der(&keys.ecdsa), &signature),
                &mut header,
            );
        }
        bytes_field(10000, &signed, &mut header);
        let mut file = Vec::new();
        file.extend_from_slice(CRX3_MAGIC);
        file.extend_from_slice(&3_u32.to_le_bytes());
        file.extend_from_slice(&u32::try_from(header.len()).expect("header").to_le_bytes());
        file.extend_from_slice(&header);
        file.extend_from_slice(archive);
        (file, signed_id)
    }

    const ARCHIVE: &[u8] = b"PK\x03\x04 a zip archive would go here";

    #[test]
    fn verifies_a_self_signed_crx3_and_derives_the_id_from_the_proof_key() {
        let (crx, id) = build_crx(Proofs::Rsa, ARCHIVE);
        assert!(is_crx3(&crx));
        let verified = verify_crx3(&crx, false).expect("verify");
        assert_eq!(verified.id, id);
        assert_eq!(verified.public_key, rsa_public_der(&keys().rsa));
        assert_eq!(verified.archive, ARCHIVE);
    }

    #[test]
    fn a_flipped_archive_byte_fails_verification() {
        let (mut crx, _) = build_crx(Proofs::Rsa, ARCHIVE);
        let last = crx.len() - 1;
        crx[last] ^= 0x01;
        assert!(matches!(
            verify_crx3(&crx, false),
            Err(CrxError::SignatureMismatch { kind: "rsa" })
        ));
    }

    #[test]
    fn a_flipped_signature_byte_fails_verification() {
        let (mut crx, _) = build_crx(Proofs::Rsa, ARCHIVE);
        crx[20] ^= 0x01;
        assert!(verify_crx3(&crx, false).is_err());
    }

    #[test]
    fn a_declared_id_that_no_proof_key_matches_is_rejected() {
        let keys = keys();
        let other = ExtensionId::from_bytes(b"another public key");
        let signed = signed_data(&other);
        let message = signed_message(&signed, ARCHIVE);
        let signature = rsa_signature(&keys.rsa, &message);
        let mut header = Vec::new();
        bytes_field(
            2,
            &proof(&rsa_public_der(&keys.rsa), &signature),
            &mut header,
        );
        bytes_field(10000, &signed, &mut header);
        let mut crx = Vec::new();
        crx.extend_from_slice(CRX3_MAGIC);
        crx.extend_from_slice(&3_u32.to_le_bytes());
        crx.extend_from_slice(&u32::try_from(header.len()).expect("header").to_le_bytes());
        crx.extend_from_slice(&header);
        crx.extend_from_slice(ARCHIVE);
        assert!(matches!(
            verify_crx3(&crx, false),
            Err(CrxError::PublicKeyIdMismatch { .. })
        ));
    }

    #[test]
    fn ecdsa_proofs_verify_too() {
        let (crx, id) = build_crx(Proofs::Ecdsa, ARCHIVE);
        let verified = verify_crx3(&crx, false).expect("verify");
        assert_eq!(verified.id, id);
    }

    #[test]
    fn both_proofs_verify_together() {
        let (crx, _) = build_crx(Proofs::Both, ARCHIVE);
        assert!(verify_crx3(&crx, false).is_ok());
    }

    #[test]
    fn a_web_store_requirement_needs_the_publisher_key_hash() {
        let (crx, _) = build_crx(Proofs::Both, ARCHIVE);
        assert!(matches!(
            verify_crx3(&crx, true),
            Err(CrxError::MissingWebStorePublisherProof)
        ));
        let ecdsa_hash: [u8; 32] = Sha256::digest(ecdsa_public_der(&keys().ecdsa)).into();
        assert!(verify_with_publisher(&crx, Some(&ecdsa_hash)).is_ok());
    }

    #[test]
    fn a_header_with_a_zip_end_token_is_rejected() {
        let (crx, _) = build_crx(Proofs::Rsa, ARCHIVE);
        let header_length =
            usize::try_from(u32::from_le_bytes([crx[8], crx[9], crx[10], crx[11]])).expect("len");
        let mut header = crx[12..12 + header_length].to_vec();
        header.extend_from_slice(b"PK\x05\x06");
        let mut rebuilt = Vec::new();
        rebuilt.extend_from_slice(CRX3_MAGIC);
        rebuilt.extend_from_slice(&3_u32.to_le_bytes());
        rebuilt.extend_from_slice(&u32::try_from(header.len()).expect("header").to_le_bytes());
        rebuilt.extend_from_slice(&header);
        rebuilt.extend_from_slice(ARCHIVE);
        assert!(matches!(
            verify_crx3(&rebuilt, false),
            Err(CrxError::HeaderContainsZipEnd)
        ));
    }

    #[test]
    fn a_non_cr24_magic_and_a_non_three_version_are_rejected() {
        let mut crx = Vec::new();
        crx.extend_from_slice(b"NOPE");
        crx.extend_from_slice(&3_u32.to_le_bytes());
        crx.extend_from_slice(&0_u32.to_le_bytes());
        assert!(matches!(verify_crx3(&crx, false), Err(CrxError::BadMagic)));
        let (mut crx, _) = build_crx(Proofs::Rsa, ARCHIVE);
        crx[4] = 2;
        assert!(matches!(
            verify_crx3(&crx, false),
            Err(CrxError::UnsupportedVersion(2))
        ));
    }

    #[test]
    fn a_truncated_preamble_is_rejected() {
        assert!(matches!(
            verify_crx3(b"Cr24\x03", false),
            Err(CrxError::TruncatedPreamble)
        ));
    }
}
