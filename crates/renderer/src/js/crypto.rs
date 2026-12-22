use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use rquickjs::{Ctx, Exception, Result, TypedArray};

use crate::js::JsError;
use crate::js::bindings::buffer_source_copy;

type Bytes<'js> = TypedArray<'js, u8>;

pub(super) fn install(ctx: &Ctx<'_>) -> std::result::Result<(), JsError> {
    let host = crate::js::bridge::object(ctx)?;
    crate::js::host_fn::register_host_fns!(
        host,
        ctx,
        [
            ("__tbRandomBytes", 1, wrap_random_bytes),
            ("__tbCryptoDigest", 2, wrap_digest),
            ("__tbCryptoHmacSign", 3, wrap_hmac_sign),
            ("__tbCryptoHmacVerify", 4, wrap_hmac_verify),
            ("__tbCryptoHkdf", 5, wrap_hkdf),
            ("__tbCryptoPbkdf2", 5, wrap_pbkdf2),
            ("__tbCryptoAesCbcEncrypt", 3, wrap_aes_cbc_encrypt),
            ("__tbCryptoAesCbcDecrypt", 3, wrap_aes_cbc_decrypt),
            ("__tbCryptoAesCtr", 4, wrap_aes_ctr),
            ("__tbCryptoAesGcmEncrypt", 5, wrap_aes_gcm_encrypt),
            ("__tbCryptoAesGcmDecrypt", 5, wrap_aes_gcm_decrypt),
            ("__tbCryptoAesKeyWrap", 2, wrap_aes_key_wrap),
            ("__tbCryptoAesKeyUnwrap", 2, wrap_aes_key_unwrap),
            ("__tbCryptoBase64UrlEncode", 1, wrap_base64url_encode),
            ("__tbCryptoBase64UrlDecode", 1, wrap_base64url_decode),
            ("__tbCryptoImportEcdsaP256", 2, wrap_import_ecdsa_p256),
            ("__tbCryptoVerifyEcdsaP256", 4, wrap_verify_ecdsa_p256),
            ("__tbCryptoGenerateEcdhP256", 0, wrap_generate_ecdh_p256),
            ("__tbCryptoImportEcdhP256", 1, wrap_import_ecdh_p256),
            ("__tbCryptoEcdhDeriveP256", 2, wrap_derive_ecdh_p256),
        ],
    );
    Ok(())
}

// https://w3c.github.io/webcrypto/#sha-registration
#[derive(Clone, Copy)]
enum Hash {
    Sha1,
    Sha256,
    Sha384,
    Sha512,
}

impl Hash {
    fn from_name(ctx: &Ctx<'_>, name: &str) -> Result<Self> {
        match name {
            "SHA-1" => Ok(Self::Sha1),
            "SHA-256" => Ok(Self::Sha256),
            "SHA-384" => Ok(Self::Sha384),
            "SHA-512" => Ok(Self::Sha512),
            _ => Err(Exception::throw_range(ctx, "unsupported hash algorithm")),
        }
    }
}

macro_rules! with_hash {
    ($hash:expr, $digest:ident => $body:expr) => {
        match $hash {
            Hash::Sha1 => {
                type $digest = sha1::Sha1;
                $body
            }
            Hash::Sha256 => {
                type $digest = sha2::Sha256;
                $body
            }
            Hash::Sha384 => {
                type $digest = sha2::Sha384;
                $body
            }
            Hash::Sha512 => {
                type $digest = sha2::Sha512;
                $body
            }
        }
    };
}

// https://w3c.github.io/webcrypto/#Crypto-method-getRandomValues
fn random_bytes(ctx: Ctx<'_>, length: usize) -> Result<Bytes<'_>> {
    if length > 65_536 {
        return Err(Exception::throw_range(&ctx, "random byte quota exceeded"));
    }
    let mut bytes = vec![0; length];
    getrandom::fill(&mut bytes)
        .map_err(|error| Exception::throw_internal(&ctx, &error.to_string()))?;
    TypedArray::new(ctx, bytes)
}

// https://w3c.github.io/webcrypto/#sha-operations-digest
fn digest_bytes(hash: Hash, message: &[u8]) -> Vec<u8> {
    use sha2::Digest as _;
    with_hash!(hash, D => D::digest(message).to_vec())
}

fn digest<'js>(ctx: Ctx<'js>, hash: String, data: Bytes<'js>) -> Result<Bytes<'js>> {
    let hash = Hash::from_name(&ctx, &hash)?;
    TypedArray::new(ctx, digest_bytes(hash, &buffer_source_copy(&data)))
}

// https://w3c.github.io/webcrypto/#hmac-operations-sign
fn hmac_sign<'js>(
    ctx: Ctx<'js>,
    hash: String,
    key: Bytes<'js>,
    data: Bytes<'js>,
) -> Result<Bytes<'js>> {
    use hmac::{Hmac, KeyInit as _, Mac as _};
    let hash = Hash::from_name(&ctx, &hash)?;
    let key = buffer_source_copy(&key);
    let data = buffer_source_copy(&data);
    let mac = with_hash!(hash, D => {
        let mut mac = Hmac::<D>::new_from_slice(&key).expect("HMAC accepts any key length");
        mac.update(&data);
        mac.finalize().into_bytes().to_vec()
    });
    TypedArray::new(ctx, mac)
}

// https://w3c.github.io/webcrypto/#hmac-operations-verify
fn hmac_verify(
    ctx: Ctx<'_>,
    hash: String,
    key: Bytes<'_>,
    signature: Bytes<'_>,
    data: Bytes<'_>,
) -> Result<bool> {
    use hmac::{Hmac, KeyInit as _, Mac as _};
    let hash = Hash::from_name(&ctx, &hash)?;
    let key = buffer_source_copy(&key);
    let data = buffer_source_copy(&data);
    let signature = buffer_source_copy(&signature);
    Ok(with_hash!(hash, D => {
        let mut mac = Hmac::<D>::new_from_slice(&key).expect("HMAC accepts any key length");
        mac.update(&data);
        mac.verify_slice(&signature).is_ok()
    }))
}

// https://w3c.github.io/webcrypto/#hkdf-operations-derive-bits
fn hkdf<'js>(
    ctx: Ctx<'js>,
    hash: String,
    key: Bytes<'js>,
    salt: Bytes<'js>,
    info: Bytes<'js>,
    length: usize,
) -> Result<Option<Bytes<'js>>> {
    let hash = Hash::from_name(&ctx, &hash)?;
    let key = buffer_source_copy(&key);
    let salt = buffer_source_copy(&salt);
    let info = buffer_source_copy(&info);
    let derived = with_hash!(hash, D => {
        // https://www.rfc-editor.org/rfc/rfc5869#section-2.3
        if length > 255 * <D as sha2::Digest>::output_size() {
            None
        } else {
            let mut output = vec![0; length];
            hkdf::Hkdf::<D>::new(Some(&salt), &key)
                .expand(&info, &mut output)
                .is_ok()
                .then_some(output)
        }
    });
    derived.map(|bytes| TypedArray::new(ctx, bytes)).transpose()
}

const PBKDF2_MAX_OUTPUT: usize = 1024 * 1024;

// https://w3c.github.io/webcrypto/#pbkdf2-operations-derive-bits
fn pbkdf2<'js>(
    ctx: Ctx<'js>,
    hash: String,
    password: Bytes<'js>,
    salt: Bytes<'js>,
    iterations: u32,
    length: usize,
) -> Result<Option<Bytes<'js>>> {
    let hash = Hash::from_name(&ctx, &hash)?;
    if length > PBKDF2_MAX_OUTPUT {
        return Ok(None);
    }
    let password = buffer_source_copy(&password);
    let salt = buffer_source_copy(&salt);
    let mut output = vec![0; length];
    with_hash!(hash, D => pbkdf2::pbkdf2_hmac::<D>(&password, &salt, iterations, &mut output));
    TypedArray::new(ctx, output).map(Some)
}

macro_rules! with_aes {
    ($ctx:expr, $key:expr, $cipher:ident => $body:expr) => {
        match $key.len() {
            16 => {
                type $cipher = aes::Aes128;
                $body
            }
            24 => {
                type $cipher = aes::Aes192;
                $body
            }
            32 => {
                type $cipher = aes::Aes256;
                $body
            }
            _ => return Err(Exception::throw_range($ctx, "invalid AES key length")),
        }
    };
}

fn invalid_iv(ctx: &Ctx<'_>) -> rquickjs::Error {
    Exception::throw_range(ctx, "invalid AES initialization vector length")
}

// https://w3c.github.io/webcrypto/#aes-cbc-operations-encrypt
fn aes_cbc_encrypt<'js>(
    ctx: Ctx<'js>,
    key: Bytes<'js>,
    iv: Bytes<'js>,
    plaintext: Bytes<'js>,
) -> Result<Bytes<'js>> {
    use aes::cipher::{BlockModeEncrypt as _, KeyIvInit as _, block_padding::Pkcs7};
    let key = buffer_source_copy(&key);
    let iv = buffer_source_copy(&iv);
    let plaintext = buffer_source_copy(&plaintext);
    let ciphertext = with_aes!(&ctx, key, C => cbc::Encryptor::<C>::new_from_slices(&key, &iv)
        .map_err(|_| invalid_iv(&ctx))?
        .encrypt_padded_vec::<Pkcs7>(&plaintext));
    TypedArray::new(ctx, ciphertext)
}

// https://w3c.github.io/webcrypto/#aes-cbc-operations-decrypt
fn aes_cbc_decrypt<'js>(
    ctx: Ctx<'js>,
    key: Bytes<'js>,
    iv: Bytes<'js>,
    ciphertext: Bytes<'js>,
) -> Result<Option<Bytes<'js>>> {
    use aes::cipher::{BlockModeDecrypt as _, KeyIvInit as _, block_padding::Pkcs7};
    let key = buffer_source_copy(&key);
    let iv = buffer_source_copy(&iv);
    let ciphertext = buffer_source_copy(&ciphertext);
    let plaintext = with_aes!(&ctx, key, C => cbc::Decryptor::<C>::new_from_slices(&key, &iv)
        .map_err(|_| invalid_iv(&ctx))?
        .decrypt_padded_vec::<Pkcs7>(&ciphertext));
    plaintext
        .ok()
        .map(|plaintext| TypedArray::new(ctx, plaintext))
        .transpose()
}

// https://w3c.github.io/webcrypto/#aes-ctr-operations-encrypt
// https://w3c.github.io/webcrypto/#aes-ctr-operations-decrypt
fn aes_ctr<'js>(
    ctx: Ctx<'js>,
    key: Bytes<'js>,
    counter: Bytes<'js>,
    counter_bits: u32,
    data: Bytes<'js>,
) -> Result<Option<Bytes<'js>>> {
    use aes::cipher::{KeyIvInit as _, StreamCipher as _};
    let key = buffer_source_copy(&key);
    let counter = buffer_source_copy(&counter);
    let mut bytes = buffer_source_copy(&data);
    macro_rules! apply {
        ($mode:ident) => {
            with_aes!(&ctx, key, C => ctr::$mode::<C>::new_from_slices(&key, &counter)
                .map_err(|_| invalid_iv(&ctx))?
                .try_apply_keystream(&mut bytes))
        };
    }
    let applied = match counter_bits {
        32 => apply!(Ctr32BE),
        64 => apply!(Ctr64BE),
        128 => apply!(Ctr128BE),
        _ => {
            return Err(Exception::throw_range(
                &ctx,
                "unsupported AES counter length",
            ));
        }
    };
    applied
        .ok()
        .map(|()| TypedArray::new(ctx, bytes))
        .transpose()
}

macro_rules! with_nonce_size {
    ($ctx:expr, $iv:expr, $size:ident => $body:expr) => {
        match $iv.len() {
            12 => {
                type $size = aes::cipher::consts::U12;
                $body
            }
            16 => {
                type $size = aes::cipher::consts::U16;
                $body
            }
            32 => {
                type $size = aes::cipher::consts::U32;
                $body
            }
            _ => return Err(invalid_iv($ctx)),
        }
    };
}

macro_rules! with_tag_size {
    ($ctx:expr, $length:expr, $size:ident => $body:expr) => {
        with_tag_size!(@match $ctx, $length, $size, $body, 4 U4, 8 U8, 12 U12, 13 U13, 14 U14, 15 U15, 16 U16)
    };
    (@match $ctx:expr, $length:expr, $size:ident, $body:expr, $($bytes:literal $name:ident),+) => {
        match $length {
            $($bytes => {
                type $size = aes::cipher::consts::$name;
                $body
            })+
            _ => return Err(Exception::throw_range($ctx, "invalid AES-GCM tag length")),
        }
    };
}

// https://w3c.github.io/webcrypto/#aes-gcm-operations-encrypt
fn aes_gcm_encrypt<'js>(
    ctx: Ctx<'js>,
    key: Bytes<'js>,
    iv: Bytes<'js>,
    additional_data: Bytes<'js>,
    tag_length: usize,
    plaintext: Bytes<'js>,
) -> Result<Option<Bytes<'js>>> {
    aes_gcm(
        ctx,
        &key,
        &iv,
        &additional_data,
        tag_length,
        &plaintext,
        true,
    )
}

// https://w3c.github.io/webcrypto/#aes-gcm-operations-decrypt
fn aes_gcm_decrypt<'js>(
    ctx: Ctx<'js>,
    key: Bytes<'js>,
    iv: Bytes<'js>,
    additional_data: Bytes<'js>,
    tag_length: usize,
    ciphertext: Bytes<'js>,
) -> Result<Option<Bytes<'js>>> {
    aes_gcm(
        ctx,
        &key,
        &iv,
        &additional_data,
        tag_length,
        &ciphertext,
        false,
    )
}

fn aes_gcm<'js>(
    ctx: Ctx<'js>,
    key: &Bytes<'js>,
    iv: &Bytes<'js>,
    additional_data: &Bytes<'js>,
    tag_length: usize,
    data: &Bytes<'js>,
    encrypt: bool,
) -> Result<Option<Bytes<'js>>> {
    use aes_gcm::aead::{Aead as _, KeyInit as _, Payload};
    let key = buffer_source_copy(key);
    let iv = buffer_source_copy(iv);
    let additional_data = buffer_source_copy(additional_data);
    let data = buffer_source_copy(data);
    let payload = Payload {
        msg: &data,
        aad: &additional_data,
    };
    let output = with_aes!(&ctx, key, C => {
        with_nonce_size!(&ctx, iv, N => with_tag_size!(&ctx, tag_length, T => {
            let cipher = aes_gcm::AesGcm::<C, N, T>::new_from_slice(&key)
                .map_err(|_| Exception::throw_range(&ctx, "invalid AES key length"))?;
            let nonce = aes_gcm::Nonce::<N>::try_from(iv.as_slice()).map_err(|_| invalid_iv(&ctx))?;
            if encrypt {
                cipher.encrypt(&nonce, payload)
            } else {
                cipher.decrypt(&nonce, payload)
            }
        }))
    });
    output
        .ok()
        .map(|output| TypedArray::new(ctx, output))
        .transpose()
}

// https://www.rfc-editor.org/rfc/rfc3394#section-2 — the key data is at least two 64-bit blocks.
const MIN_WRAPPED_KEY: usize = 2 * aes_kw::IV_LEN;

// https://w3c.github.io/webcrypto/#aes-kw-operations-wrap-key
fn aes_key_wrap<'js>(
    ctx: Ctx<'js>,
    key: Bytes<'js>,
    plaintext: Bytes<'js>,
) -> Result<Option<Bytes<'js>>> {
    use aes_kw::cipher::KeyInit as _;
    let key = buffer_source_copy(&key);
    let plaintext = buffer_source_copy(&plaintext);
    if plaintext.len() < MIN_WRAPPED_KEY {
        return Ok(None);
    }
    let mut wrapped = vec![0; plaintext.len() + aes_kw::IV_LEN];
    let result = with_aes!(&ctx, key, C => aes_kw::AesKw::<C>::new_from_slice(&key)
        .map_err(|_| Exception::throw_range(&ctx, "invalid AES key length"))?
        .wrap_key(&plaintext, &mut wrapped)
        .is_ok());
    result.then(|| TypedArray::new(ctx, wrapped)).transpose()
}

// https://w3c.github.io/webcrypto/#aes-kw-operations-unwrap-key
fn aes_key_unwrap<'js>(
    ctx: Ctx<'js>,
    key: Bytes<'js>,
    ciphertext: Bytes<'js>,
) -> Result<Option<Bytes<'js>>> {
    use aes_kw::cipher::KeyInit as _;
    let key = buffer_source_copy(&key);
    let ciphertext = buffer_source_copy(&ciphertext);
    let length = ciphertext.len().saturating_sub(aes_kw::IV_LEN);
    if length < MIN_WRAPPED_KEY {
        return Ok(None);
    }
    let mut unwrapped = vec![0; length];
    let result = with_aes!(&ctx, key, C => aes_kw::AesKw::<C>::new_from_slice(&key)
        .map_err(|_| Exception::throw_range(&ctx, "invalid AES key length"))?
        .unwrap_key(&ciphertext, &mut unwrapped)
        .is_ok());
    result.then(|| TypedArray::new(ctx, unwrapped)).transpose()
}

// https://www.rfc-editor.org/rfc/rfc7518#section-6.4.1
fn base64url_encode(data: Bytes<'_>) -> String {
    URL_SAFE_NO_PAD.encode(buffer_source_copy(&data))
}

fn base64url_decode(ctx: Ctx<'_>, text: String) -> Result<Option<Bytes<'_>>> {
    URL_SAFE_NO_PAD
        .decode(text)
        .ok()
        .map(|bytes| TypedArray::new(ctx, bytes))
        .transpose()
}

// https://w3c.github.io/webcrypto/#ecdsa-operations-import-key
fn import_ecdsa_p256<'js>(
    ctx: Ctx<'js>,
    format: String,
    data: Bytes<'js>,
) -> Result<Option<Bytes<'js>>> {
    use p256::ecdsa::VerifyingKey;
    use p256::pkcs8::DecodePublicKey as _;
    let bytes = buffer_source_copy(&data);
    let key = match format.as_str() {
        "spki" => VerifyingKey::from_public_key_der(&bytes).ok(),
        "raw" => VerifyingKey::from_sec1_bytes(&bytes).ok(),
        _ => return Err(Exception::throw_range(&ctx, "unsupported key format")),
    };
    key.map(|key| TypedArray::new(ctx, key.to_sec1_point(false).as_bytes().to_vec()))
        .transpose()
}

// https://w3c.github.io/webcrypto/#ecdsa-operations-verify
fn verify_ecdsa_p256(
    ctx: Ctx<'_>,
    public_key: Bytes<'_>,
    hash: String,
    signature: Bytes<'_>,
    data: Bytes<'_>,
) -> Result<bool> {
    use p256::ecdsa::{Signature, VerifyingKey, signature::hazmat::PrehashVerifier as _};
    let hash = Hash::from_name(&ctx, &hash)?;
    let key = VerifyingKey::from_sec1_bytes(&buffer_source_copy(&public_key))
        .map_err(|_| Exception::throw_type(&ctx, "invalid public key"))?;
    let Ok(signature) = Signature::from_slice(&buffer_source_copy(&signature)) else {
        return Ok(false);
    };
    let digest = digest_bytes(hash, &buffer_source_copy(&data));
    Ok(key.verify_prehash(&digest, &signature).is_ok())
}

// https://w3c.github.io/webcrypto/#ecdh-operations-generate-key — the P-256 private scalar followed by its uncompressed SEC1 public key.
fn generate_ecdh_p256(ctx: Ctx<'_>) -> Result<Bytes<'_>> {
    loop {
        let mut scalar = [0_u8; 32];
        getrandom::fill(&mut scalar)
            .map_err(|error| Exception::throw_internal(&ctx, &error.to_string()))?;
        let Ok(secret) = p256::SecretKey::from_slice(&scalar) else {
            continue;
        };
        let public = p256::Sec1Point::from(secret.public_key());
        let mut bytes = scalar.to_vec();
        bytes.extend_from_slice(public.as_ref());
        return TypedArray::new(ctx, bytes);
    }
}

// https://w3c.github.io/webcrypto/#ecdh-operations-import-key
fn import_ecdh_p256<'js>(ctx: Ctx<'js>, data: Bytes<'js>) -> Result<Option<Bytes<'js>>> {
    p256::PublicKey::from_sec1_bytes(&buffer_source_copy(&data))
        .ok()
        .map(|key| TypedArray::new(ctx, p256::Sec1Point::from(key).as_ref().to_vec()))
        .transpose()
}

// https://w3c.github.io/webcrypto/#ecdh-operations-derive-bits — the shared secret is the x-coordinate of the P-256 point.
fn derive_ecdh_p256<'js>(
    ctx: Ctx<'js>,
    private_key: Bytes<'js>,
    public_key: Bytes<'js>,
) -> Result<Bytes<'js>> {
    let secret = p256::SecretKey::from_slice(&buffer_source_copy(&private_key))
        .map_err(|_| Exception::throw_type(&ctx, "invalid private key"))?;
    let peer = p256::PublicKey::from_sec1_bytes(&buffer_source_copy(&public_key))
        .map_err(|_| Exception::throw_type(&ctx, "invalid public key"))?;
    let shared = p256::ecdh::diffie_hellman(secret.to_nonzero_scalar(), peer.as_affine());
    TypedArray::new(ctx, shared.raw_secret_bytes().to_vec())
}

crate::js::host_fn::host_fn!(wrap_random_bytes = random_bytes(ctx, length: usize) -> try Bytes<'js>);
crate::js::host_fn::host_fn!(wrap_digest = digest(ctx, hash: String, data: Bytes<'js>) -> try Bytes<'js>);
crate::js::host_fn::host_fn!(wrap_hmac_sign = hmac_sign(ctx, hash: String, key: Bytes<'js>, data: Bytes<'js>) -> try Bytes<'js>);
crate::js::host_fn::host_fn!(wrap_hmac_verify = hmac_verify(ctx, hash: String, key: Bytes<'js>, signature: Bytes<'js>, data: Bytes<'js>) -> try bool);
crate::js::host_fn::host_fn!(wrap_hkdf = hkdf(ctx, hash: String, key: Bytes<'js>, salt: Bytes<'js>, info: Bytes<'js>, length: usize) -> try Option<Bytes<'js>>);
crate::js::host_fn::host_fn!(wrap_pbkdf2 = pbkdf2(ctx, hash: String, password: Bytes<'js>, salt: Bytes<'js>, iterations: u32, length: usize) -> try Option<Bytes<'js>>);
crate::js::host_fn::host_fn!(wrap_aes_cbc_encrypt = aes_cbc_encrypt(ctx, key: Bytes<'js>, iv: Bytes<'js>, plaintext: Bytes<'js>) -> try Bytes<'js>);
crate::js::host_fn::host_fn!(wrap_aes_cbc_decrypt = aes_cbc_decrypt(ctx, key: Bytes<'js>, iv: Bytes<'js>, ciphertext: Bytes<'js>) -> try Option<Bytes<'js>>);
crate::js::host_fn::host_fn!(wrap_aes_ctr = aes_ctr(ctx, key: Bytes<'js>, counter: Bytes<'js>, counter_bits: u32, data: Bytes<'js>) -> try Option<Bytes<'js>>);
crate::js::host_fn::host_fn!(wrap_aes_gcm_encrypt = aes_gcm_encrypt(ctx, key: Bytes<'js>, iv: Bytes<'js>, additional_data: Bytes<'js>, tag_length: usize, plaintext: Bytes<'js>) -> try Option<Bytes<'js>>);
crate::js::host_fn::host_fn!(wrap_aes_gcm_decrypt = aes_gcm_decrypt(ctx, key: Bytes<'js>, iv: Bytes<'js>, additional_data: Bytes<'js>, tag_length: usize, ciphertext: Bytes<'js>) -> try Option<Bytes<'js>>);
crate::js::host_fn::host_fn!(wrap_aes_key_wrap = aes_key_wrap(ctx, key: Bytes<'js>, plaintext: Bytes<'js>) -> try Option<Bytes<'js>>);
crate::js::host_fn::host_fn!(wrap_aes_key_unwrap = aes_key_unwrap(ctx, key: Bytes<'js>, ciphertext: Bytes<'js>) -> try Option<Bytes<'js>>);
crate::js::host_fn::host_fn!(wrap_base64url_encode = base64url_encode(data: Bytes<'js>) -> String);
crate::js::host_fn::host_fn!(wrap_base64url_decode = base64url_decode(ctx, text: String) -> try Option<Bytes<'js>>);
crate::js::host_fn::host_fn!(wrap_import_ecdsa_p256 = import_ecdsa_p256(ctx, format: String, data: Bytes<'js>) -> try Option<Bytes<'js>>);
crate::js::host_fn::host_fn!(wrap_verify_ecdsa_p256 = verify_ecdsa_p256(ctx, public_key: Bytes<'js>, hash: String, signature: Bytes<'js>, data: Bytes<'js>) -> try bool);
crate::js::host_fn::host_fn!(wrap_generate_ecdh_p256 = generate_ecdh_p256(ctx) -> try Bytes<'js>);
crate::js::host_fn::host_fn!(wrap_import_ecdh_p256 = import_ecdh_p256(ctx, data: Bytes<'js>) -> try Option<Bytes<'js>>);
crate::js::host_fn::host_fn!(wrap_derive_ecdh_p256 = derive_ecdh_p256(ctx, private_key: Bytes<'js>, public_key: Bytes<'js>) -> try Bytes<'js>);
