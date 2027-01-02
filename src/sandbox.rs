#[cfg(any(target_os = "linux", target_os = "android"))]
mod linux;
#[cfg(any(target_os = "linux", target_os = "android"))]
use linux as platform;

#[cfg(not(any(target_os = "linux", target_os = "android")))]
mod unsupported;
#[cfg(not(any(target_os = "linux", target_os = "android")))]
use unsupported as platform;

use std::io;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Sandbox {
    Enabled,
    Disabled,
}

impl Sandbox {
    pub(crate) fn engage(self) -> io::Result<()> {
        match self {
            Self::Enabled => platform::engage(),
            Self::Disabled => {
                logging::warn!(
                    target: "sandbox",
                    "browser sandbox disabled via --no-sandbox"
                );
                Ok(())
            }
        }
    }
}
