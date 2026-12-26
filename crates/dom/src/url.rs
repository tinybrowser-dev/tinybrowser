use std::ops::Deref;
use std::str::FromStr;
use std::sync::Arc;

use url::Url;

#[derive(Clone, Debug)]
pub struct DocumentUrl {
    base_url: Arc<Url>,
}

impl DocumentUrl {
    #[must_use]
    pub fn shared(&self) -> Arc<Url> {
        Arc::clone(&self.base_url)
    }

    #[must_use]
    pub fn resolve_relative(&self, raw: &str) -> Option<Url> {
        if cfg!(windows)
            && let Some(path) = windows_absolute_path_as_url_path(raw)
        {
            return self.base_url.join(&path).ok();
        }
        self.base_url.join(raw).ok()
    }
}

impl Default for DocumentUrl {
    fn default() -> Self {
        Self::from(
            Url::parse("data:text/css;charset=utf-8;base64,")
                .expect("built-in default document URL is valid"),
        )
    }
}

impl FromStr for DocumentUrl {
    type Err = <Url as FromStr>::Err;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Ok(Self::from(Url::parse(s)?))
    }
}

impl From<Url> for DocumentUrl {
    fn from(base_url: Url) -> Self {
        Self {
            base_url: Arc::new(base_url),
        }
    }
}

impl From<Arc<Url>> for DocumentUrl {
    fn from(base_url: Arc<Url>) -> Self {
        Self { base_url }
    }
}

impl Deref for DocumentUrl {
    type Target = Url;
    fn deref(&self) -> &Self::Target {
        &self.base_url
    }
}

fn windows_absolute_path_as_url_path(raw: &str) -> Option<String> {
    let bytes = raw.as_bytes();
    let is_windows_path = bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/');
    is_windows_path.then(|| format!("/{}", raw.replace('\\', "/")))
}
