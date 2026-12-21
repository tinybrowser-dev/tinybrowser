#[derive(Clone, Debug)]
pub struct TrustedCa;

#[derive(Clone, Debug, thiserror::Error)]
#[error("invalid certificate authority")]
pub struct InvalidCa;

impl TrustedCa {
    pub fn from_pem(pem: &[u8]) -> Result<Self, InvalidCa> {
        let text = std::str::from_utf8(pem).map_err(|_| InvalidCa)?;
        if !text.contains("-----BEGIN CERTIFICATE-----") {
            return Err(InvalidCa);
        }
        Ok(Self)
    }
}
