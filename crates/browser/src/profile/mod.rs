pub(crate) mod save;
pub(crate) mod store;

use std::fmt;
use std::io;
use std::sync::Arc;

use store::{MemoryProfileStorage, ProfileStorage};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Profile {
    name: ProfileName,
}

impl Profile {
    #[must_use]
    pub fn default_named() -> Self {
        Self {
            name: ProfileName::default_named(),
        }
    }

    #[must_use]
    pub fn named(name: ProfileName) -> Self {
        Self { name }
    }

    pub fn parse(raw: &str) -> Result<Self, ProfileError> {
        Ok(Self {
            name: ProfileName::parse(raw)?,
        })
    }

    #[must_use]
    pub fn name(&self) -> &ProfileName {
        &self.name
    }
}

impl Default for Profile {
    fn default() -> Self {
        Self::default_named()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ProfileName(String);

impl ProfileName {
    pub fn parse(raw: &str) -> Result<Self, ProfileError> {
        let name = raw.trim();
        if name.is_empty() {
            return Ok(Self::default_named());
        }
        if name == "."
            || name == ".."
            || name.contains('/')
            || name.contains('\\')
            || name.contains('\0')
        {
            return Err(ProfileError::InvalidName);
        }
        Ok(Self(name.to_owned()))
    }

    #[must_use]
    pub fn default_named() -> Self {
        Self("default".into())
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ProfileName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

pub(crate) trait ProfileSource: fmt::Debug + Send + Sync {
    fn open(&self, profile: &Profile) -> io::Result<Arc<dyn ProfileStorage>>;
}

#[derive(Clone, Debug)]
pub struct ProfilePersistence(pub(crate) Arc<dyn ProfileSource>);

impl ProfilePersistence {
    #[must_use]
    pub fn memory() -> Self {
        Self(Arc::new(MemoryProfileSource))
    }

    pub(crate) fn open(&self, profile: &Profile) -> io::Result<Arc<dyn ProfileStorage>> {
        self.0.open(profile)
    }
}

#[derive(Debug)]
struct MemoryProfileSource;

impl ProfileSource for MemoryProfileSource {
    fn open(&self, _profile: &Profile) -> io::Result<Arc<dyn ProfileStorage>> {
        Ok(Arc::new(MemoryProfileStorage))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProfileError {
    InvalidName,
}

impl fmt::Display for ProfileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidName => f.write_str("invalid profile name"),
        }
    }
}

impl std::error::Error for ProfileError {}
