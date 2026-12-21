use std::fmt;

#[derive(Clone)]
pub struct TrustedCa(native_tls::Certificate);

#[derive(Debug, thiserror::Error)]
#[error("invalid certificate authority: {0}")]
pub struct InvalidCa(#[source] native_tls::Error);

impl TrustedCa {
    pub fn from_pem(pem: &[u8]) -> Result<Self, InvalidCa> {
        native_tls::Certificate::from_pem(pem)
            .map(Self)
            .map_err(InvalidCa)
    }

    pub(crate) fn native(&self) -> native_tls::Certificate {
        self.0.clone()
    }
}

impl fmt::Debug for TrustedCa {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("TrustedCa")
    }
}
