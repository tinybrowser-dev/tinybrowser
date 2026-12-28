// https://w3c.github.io/FileAPI/#blob-url-store

use rt::SyncMutex;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::{Arc, MutexGuard};

use serde::{Deserialize, Serialize};

// https://w3c.github.io/FileAPI/#blob-url-store — spec leaves quota to the user agent; tinybrowser caps a partition's blob store at 8 MiB.
pub const MAX_OBJECT_URL_BYTES: usize = 8 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObjectUrlError {
    QuotaExceeded,
    TooLarge,
    EntropyUnavailable,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlobRecord {
    #[serde(with = "net::wire_bytes::vec_u8")]
    pub contents: Vec<u8>,
    pub content_type: String,
}

// https://url.spec.whatwg.org/#concept-url-blob-entry — what a navigation keeps of the entry its URL named, so that a later revocation does not affect it
#[derive(Clone, Debug)]
pub struct NavigationBlob {
    pub contents: Arc<[u8]>,
    pub content_type: Arc<str>,
    pub origin: Option<url::Origin>,
}

// https://w3c.github.io/FileAPI/#blob-url-obtain-object
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum BlobRequester {
    Environment,
    TopLevelSelfFetch,
}

// https://w3c.github.io/FileAPI/#blob-url-entry-environment
#[derive(Clone, Debug)]
pub struct BlobEnvironment<Owner, TopLevelSite> {
    pub owner: Owner,
    pub scope: u64,
    pub origin: Option<url::Origin>,
    pub top_level_site: TopLevelSite,
}

impl<Owner: Eq, TopLevelSite: Eq> BlobEnvironment<Owner, TopLevelSite> {
    // https://html.spec.whatwg.org/multipage/browsers.html#same-origin
    fn is_same_origin(&self, other: &Self) -> bool {
        match (&self.origin, &other.origin) {
            (Some(own), Some(other)) => own == other,
            (None, None) => self.owner == other.owner && self.scope == other.scope,
            _ => false,
        }
    }

    // https://w3c.github.io/FileAPI/#check-for-same-partition-blob-url-usage
    // https://storage.spec.whatwg.org/#obtain-a-storage-key-for-non-storage-purposes — the key is only the origin there; Chromium and Firefox add the top-level site and WPT expects it.
    fn is_same_partition(&self, other: &Self) -> bool {
        self.is_same_origin(other) && self.top_level_site == other.top_level_site
    }
}

#[derive(Clone, Debug)]
struct BlobEntry<Owner, TopLevelSite> {
    contents: Arc<[u8]>,
    content_type: Arc<str>,
    environment: BlobEnvironment<Owner, TopLevelSite>,
}

#[derive(Debug)]
struct BlobTable<Owner, TopLevelSite> {
    entries: HashMap<String, BlobEntry<Owner, TopLevelSite>>,
    bytes: usize,
}

impl<Owner, TopLevelSite> Default for BlobTable<Owner, TopLevelSite> {
    fn default() -> Self {
        Self {
            entries: HashMap::new(),
            bytes: 0,
        }
    }
}

#[derive(Debug)]
pub struct ObjectUrlStore<Owner, TopLevelSite> {
    table: SyncMutex<BlobTable<Owner, TopLevelSite>>,
}

impl<Owner, TopLevelSite> Default for ObjectUrlStore<Owner, TopLevelSite> {
    fn default() -> Self {
        Self {
            table: SyncMutex::new(BlobTable::default()),
        }
    }
}

// https://w3c.github.io/FileAPI/#blob-url-store
#[must_use]
pub fn object_url_key(url: &str) -> &str {
    url.split_once('#').map_or(url, |(head, _)| head)
}

// https://w3c.github.io/FileAPI/#dfn-createObjectURL
fn object_url_id() -> Option<String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).ok()?;
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let mut id = String::with_capacity(36);
    for (index, byte) in bytes.iter().enumerate() {
        if matches!(index, 4 | 6 | 8 | 10) {
            id.push('-');
        }
        let _ = write!(id, "{byte:02x}");
    }
    Some(id)
}

impl<Owner: Copy + Eq, TopLevelSite: Eq> ObjectUrlStore<Owner, TopLevelSite> {
    fn lock(&self) -> MutexGuard<'_, BlobTable<Owner, TopLevelSite>> {
        self.table.lock()
    }

    // https://w3c.github.io/FileAPI/#dfn-createObjectURL
    pub fn create(
        &self,
        environment: BlobEnvironment<Owner, TopLevelSite>,
        contents: Vec<u8>,
        content_type: String,
    ) -> Result<String, ObjectUrlError> {
        let length = contents
            .len()
            .checked_add(content_type.len())
            .filter(|length| *length <= MAX_OBJECT_URL_BYTES)
            .ok_or(ObjectUrlError::TooLarge)?;
        let mut table = self.lock();
        let total = table
            .bytes
            .checked_add(length)
            .ok_or(ObjectUrlError::QuotaExceeded)?;
        if total > MAX_OBJECT_URL_BYTES {
            return Err(ObjectUrlError::QuotaExceeded);
        }
        let id = object_url_id().ok_or(ObjectUrlError::EntropyUnavailable)?;
        let serialized = environment
            .origin
            .as_ref()
            .map_or_else(|| "null".to_owned(), web_origin::serialize);
        let url = format!("blob:{serialized}/{id}");
        table.entries.insert(
            url.clone(),
            BlobEntry {
                contents: Arc::from(contents),
                content_type: Arc::from(content_type),
                environment,
            },
        );
        table.bytes = total;
        Ok(url)
    }

    // https://w3c.github.io/FileAPI/#blob-url-obtain-object
    #[must_use]
    pub fn resolve(
        &self,
        environment: &BlobEnvironment<Owner, TopLevelSite>,
        requester: BlobRequester,
        url: &str,
    ) -> Option<BlobRecord> {
        let table = self.lock();
        table
            .entries
            .get(object_url_key(url))
            .filter(|entry| match requester {
                BlobRequester::Environment => entry.environment.is_same_partition(environment),
                BlobRequester::TopLevelSelfFetch => entry.environment.origin == environment.origin,
            })
            .map(|entry| BlobRecord {
                contents: entry.contents.to_vec(),
                content_type: entry.content_type.to_string(),
            })
    }

    // https://url.spec.whatwg.org/#concept-url-origin
    #[must_use]
    pub fn is_same_origin(
        &self,
        environment: &BlobEnvironment<Owner, TopLevelSite>,
        url: &str,
    ) -> bool {
        self.lock()
            .entries
            .get(object_url_key(url))
            .is_some_and(|entry| entry.environment.is_same_origin(environment))
    }

    // https://w3c.github.io/FileAPI/#blob-url-resolve
    #[must_use]
    pub fn resolve_navigation(&self, url: &str) -> Option<NavigationBlob> {
        let table = self.lock();
        let entry = table.entries.get(object_url_key(url))?;
        Some(NavigationBlob {
            contents: Arc::clone(&entry.contents),
            content_type: Arc::clone(&entry.content_type),
            origin: entry.environment.origin.clone(),
        })
    }

    // https://w3c.github.io/FileAPI/#dfn-revokeObjectURL
    pub fn revoke(&self, environment: &BlobEnvironment<Owner, TopLevelSite>, url: &str) {
        let key = object_url_key(url);
        let mut table = self.lock();
        let allowed = table
            .entries
            .get(key)
            .is_some_and(|entry| entry.environment.is_same_partition(environment));
        if !allowed {
            return;
        }
        if let Some(removed) = table.entries.remove(key) {
            let released = removed.contents.len() + removed.content_type.len();
            table.bytes = table.bytes.saturating_sub(released);
        }
    }

    // https://w3c.github.io/FileAPI/#lifeTime
    pub fn unload_scope(&self, owner: Owner, scope: u64) {
        let mut table = self.lock();
        let mut released = 0usize;
        table.entries.retain(|_, entry| {
            if entry.environment.owner == owner && entry.environment.scope == scope {
                released = released.saturating_add(entry.contents.len() + entry.content_type.len());
                false
            } else {
                true
            }
        });
        table.bytes = table.bytes.saturating_sub(released);
    }

    // https://w3c.github.io/FileAPI/#lifeTime
    pub fn unload_owner(&self, owner: Owner) {
        let mut table = self.lock();
        let mut released = 0usize;
        table.entries.retain(|_, entry| {
            if entry.environment.owner == owner {
                released = released.saturating_add(entry.contents.len() + entry.content_type.len());
                false
            } else {
                true
            }
        });
        table.bytes = table.bytes.saturating_sub(released);
    }
}
