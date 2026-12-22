// https://httpwg.org/http-extensions/draft-ietf-httpbis-rfc6265bis.html

use std::collections::HashMap;
use std::fmt;
use std::sync::OnceLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use publicsuffix::Psl;
use serde::{Deserialize, Serialize};
use url::{Host, Origin, Url};

// https://httpwg.org/http-extensions/draft-ietf-httpbis-rfc6265bis.html#name-cookie-lifetime-limits
const MAX_LIFETIME: Duration = Duration::from_hours(9600);
// https://httpwg.org/http-extensions/draft-ietf-httpbis-rfc6265bis.html#name-storage-model
const MAX_COOKIES_PER_DOMAIN: usize = 50;
const MAX_COOKIES: usize = 3000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum InitiatorKind {
    Navigation,
    Fetch,
}

// https://httpwg.org/http-extensions/draft-ietf-httpbis-rfc6265bis.html#name-the-samesite-attribute
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SameSite {
    Strict,
    Lax,
    None,
    #[default]
    Default,
}

// https://privacycg.github.io/saa-non-cookie-storage/#shared-worker
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SameSiteCookiePolicy {
    All,
    NoneOnly,
}

impl SameSiteCookiePolicy {
    // https://privacycg.github.io/saa-non-cookie-storage/#shared-worker
    #[must_use]
    pub fn parse_shared_worker(value: &str) -> Option<Self> {
        match value {
            "all" => Some(Self::All),
            "none" => Some(Self::NoneOnly),
            _ => None,
        }
    }
}

// https://html.spec.whatwg.org/multipage/browsers.html#site
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Site {
    scheme: SiteScheme,
    domain: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum SiteScheme {
    Http,
    Https,
}

impl SiteScheme {
    fn for_scheme(scheme: &str) -> Option<Self> {
        match scheme {
            "http" | "ws" => Some(Self::Http),
            "https" | "wss" => Some(Self::Https),
            _ => None,
        }
    }

    const fn as_str(self) -> &'static str {
        match self {
            Self::Http => "http",
            Self::Https => "https",
        }
    }
}

impl Site {
    // https://html.spec.whatwg.org/multipage/browsers.html#obtain-a-site
    #[must_use]
    pub fn for_url(url: &Url) -> Option<Self> {
        let scheme = SiteScheme::for_scheme(url.scheme())?;
        Some(Self {
            scheme,
            domain: registrable_domain(&canonicalize_host(url)?),
        })
    }

    // https://html.spec.whatwg.org/multipage/browsers.html#obtain-a-site
    #[must_use]
    pub fn for_origin(origin: &Origin) -> Option<Self> {
        let Origin::Tuple(scheme, host, _) = origin else {
            return None;
        };
        Some(Self {
            scheme: SiteScheme::for_scheme(scheme)?,
            domain: registrable_domain(&canonical_host(host)),
        })
    }

    // https://html.spec.whatwg.org/multipage/browsers.html#site
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        let (scheme, domain) = raw.split_once("://")?;
        let scheme = SiteScheme::for_scheme(scheme)?;
        let host = Host::parse(domain).ok()?;
        Some(Self {
            scheme,
            domain: registrable_domain(&canonical_host(&host)),
        })
    }
}

impl fmt::Display for Site {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}://{}", self.scheme.as_str(), self.domain)
    }
}

impl Serialize for Site {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_string())
    }
}

impl<'de> Deserialize<'de> for Site {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        Self::parse(&raw).ok_or_else(|| serde::de::Error::custom("a partition key is a site"))
    }
}

// https://httpwg.org/http-extensions/draft-ietf-httpbis-rfc6265bis.html#name-the-domain-attribute
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CookieDomain {
    HostOnly(String),
    Domain(String),
}

impl CookieDomain {
    #[must_use]
    pub fn host(&self) -> &str {
        match self {
            Self::HostOnly(host) | Self::Domain(host) => host,
        }
    }

    #[must_use]
    pub fn is_host_only(&self) -> bool {
        matches!(self, Self::HostOnly(_))
    }

    // https://httpwg.org/http-extensions/draft-ietf-httpbis-rfc6265bis.html#name-the-domain-attribute
    #[must_use]
    pub fn from_attribute(raw: &str) -> Option<Self> {
        let host_only = !raw.starts_with('.');
        let domain = canonicalize_domain_attr(raw)?;
        Some(if host_only {
            Self::HostOnly(domain)
        } else {
            Self::Domain(domain)
        })
    }
}

// https://httpwg.org/http-extensions/draft-ietf-httpbis-rfc6265bis.html#name-storage-model
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cookie {
    pub name: String,
    pub value: String,
    pub expiry: Option<SystemTime>,
    pub domain: CookieDomain,
    pub path: String,
    pub created: SystemTime,
    pub last_access: SystemTime,
    pub secure: bool,
    pub http_only: bool,
    pub same_site: SameSite,
    // https://github.com/privacycg/CHIPS
    pub partition_key: Option<Site>,
}

impl Cookie {
    // https://cookiestore.spec.whatwg.org/#cookie-list-item
    #[must_use]
    pub fn key(&self) -> CookieKey {
        CookieKey {
            name: self.name.clone(),
            domain: self.domain.clone(),
            path: self.path.clone(),
            partition_key: self.partition_key.clone(),
        }
    }

    // https://cookiestore.spec.whatwg.org/#cookie-list-item
    #[must_use]
    pub fn state(&self) -> CookieState {
        CookieState {
            value: self.value.clone(),
            secure: self.secure,
            http_only: self.http_only,
            same_site: self.same_site,
            expiry: self.expiry,
            created: self.created,
        }
    }
}

// https://cookiestore.spec.whatwg.org/#cookie-list-item
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CookieKey {
    pub name: String,
    pub domain: CookieDomain,
    pub path: String,
    pub partition_key: Option<Site>,
}

// https://cookiestore.spec.whatwg.org/#cookie-list-item
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CookieState {
    pub value: String,
    pub secure: bool,
    pub http_only: bool,
    pub same_site: SameSite,
    pub expiry: Option<SystemTime>,
    pub created: SystemTime,
}

#[derive(Clone, Default)]
pub struct CookieJar {
    cookies: Vec<Cookie>,
    revision: u64,
    clean_revision: u64,
}

impl fmt::Debug for CookieJar {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CookieJar")
            .field("len", &self.cookies.len())
            .finish_non_exhaustive()
    }
}

// https://www.rfc-editor.org/rfc/rfc9110#section-9.2.1
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MethodSafety {
    Safe,
    Unsafe,
}

// https://httpwg.org/http-extensions/draft-ietf-httpbis-rfc6265bis.html#name-same-site-requests
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RedirectContext {
    FirstParty,
    CrossSite,
}

#[derive(Clone)]
pub struct CookieOp<'a> {
    pub url: &'a Url,
    pub now: SystemTime,
    pub kind: RetrievalKind,
    pub initiator_kind: InitiatorKind,
    pub method_safety: MethodSafety,
    pub initiator: Option<&'a Origin>,
    pub redirect_context: RedirectContext,
    pub same_site_policy: SameSiteCookiePolicy,
    // https://github.com/privacycg/CHIPS#algorithm
    pub partition_key: Option<Site>,
}

#[derive(Clone, Copy)]
pub enum RetrievalKind {
    Http,
    NonHttp,
}

// https://httpwg.org/http-extensions/draft-ietf-httpbis-rfc6265bis.html#name-same-site-requests
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SiteContext {
    SameSite,
    SafeNavigation,
    CrossSite,
}

impl CookieJar {
    pub fn store(&mut self, set_cookie: &str, op: &CookieOp<'_>) -> bool {
        let Some(write) = parse_set_cookie(set_cookie) else {
            return false;
        };
        self.store_write(write, op)
    }

    // https://cookiestore.spec.whatwg.org/#set-a-cookie
    pub fn store_cookie_store_write(
        &mut self,
        write: &ScriptCookieWrite,
        op: &CookieOp<'_>,
    ) -> bool {
        self.store_write(write.clone().into_cookie_store_write(), op)
    }

    fn store_write(&mut self, write: CookieWrite, op: &CookieOp<'_>) -> bool {
        self.evict_expired(op.now);
        let trustworthy = secure_context::is_potentially_trustworthy(op.url);
        let Some(stored) = receive_cookie(write, op, &self.cookies, trustworthy) else {
            return false;
        };
        // https://privacycg.github.io/saa-non-cookie-storage/#shared-worker
        if op.same_site_policy == SameSiteCookiePolicy::NoneOnly
            && stored.same_site != SameSite::None
        {
            return false;
        }
        self.admit(stored, op.now)
    }

    fn mark_dirty(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }

    #[must_use]
    pub fn is_dirty(&self) -> bool {
        self.revision != self.clean_revision
    }

    #[must_use]
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn mark_clean(&mut self) {
        self.clean_revision = self.revision;
    }

    pub fn mark_clean_at(&mut self, revision: u64) {
        if self.revision == revision {
            self.clean_revision = revision;
        }
    }

    // https://httpwg.org/http-extensions/draft-ietf-httpbis-rfc6265bis.html#name-storage-model
    fn admit(&mut self, cookie: Cookie, now: SystemTime) -> bool {
        if !valid_cookie(&cookie) {
            return false;
        }
        let key = cookie.key();
        let mut removed_persistent = false;
        self.cookies.retain(|old| {
            let keep = old.key() != key;
            if !keep && old.expiry.is_some() {
                removed_persistent = true;
            }
            keep
        });
        let added_persistent = if cookie.expiry.is_none_or(|exp| exp > now) {
            let persistent = cookie.expiry.is_some();
            self.cookies.push(cookie);
            self.evict_excess();
            persistent
        } else {
            false
        };
        if removed_persistent || added_persistent {
            self.mark_dirty();
        }
        true
    }

    // https://httpwg.org/http-extensions/draft-ietf-httpbis-rfc6265bis.html#name-cookie-header
    fn sorted_matches(&mut self, op: &CookieOp<'_>) -> Vec<usize> {
        self.evict_expired(op.now);
        let Some(host) = canonicalize_host(op.url) else {
            return Vec::new();
        };
        let path = op.url.path();
        let trustworthy = secure_context::is_potentially_trustworthy(op.url);
        let mut matched: Vec<usize> = self
            .cookies
            .iter()
            .enumerate()
            .filter(|(_, cookie)| cookie.matches(&host, path, op, trustworthy))
            .map(|(i, _)| i)
            .collect();
        let mut touched_persistent = false;
        for &i in &matched {
            self.cookies[i].last_access = op.now;
            if self.cookies[i].expiry.is_some() {
                touched_persistent = true;
            }
        }
        if touched_persistent {
            self.mark_dirty();
        }
        matched.sort_by(|&a, &b| {
            let left = &self.cookies[a];
            let right = &self.cookies[b];
            right
                .path
                .len()
                .cmp(&left.path.len())
                .then_with(|| left.created.cmp(&right.created))
        });
        matched
    }

    pub fn cookie_header_and_touch(&mut self, op: &CookieOp<'_>) -> String {
        let matched = self.sorted_matches(op);
        cookie_header(matched.iter().map(|&index| &self.cookies[index]))
    }

    // https://w3c.github.io/webdriver-bidi/#event-network-beforeRequestSent
    pub fn cookie_header_and_records_and_touch(
        &mut self,
        op: &CookieOp<'_>,
    ) -> (String, Vec<Cookie>) {
        let matched = self.sorted_matches(op);
        let header = cookie_header(matched.iter().map(|&index| &self.cookies[index]));
        let records = matched
            .iter()
            .map(|&index| self.cookies[index].clone())
            .collect();
        (header, records)
    }

    // https://w3c.github.io/webdriver/#get-all-cookies
    // https://cookiestore.spec.whatwg.org/#query-cookies
    // https://httpwg.org/http-extensions/draft-ietf-httpbis-rfc6265bis.html#section-5.4
    pub fn records_for_and_touch(&mut self, op: &CookieOp<'_>) -> Vec<Cookie> {
        self.evict_expired(op.now);
        let Some(host) = canonicalize_host(op.url) else {
            return Vec::new();
        };
        let path = op.url.path();
        let trustworthy = secure_context::is_potentially_trustworthy(op.url);
        let mut matched: Vec<&Cookie> = self
            .cookies
            .iter()
            .filter(|cookie| cookie.matches(&host, path, op, trustworthy))
            .collect();
        matched.sort_by(|left, right| {
            right
                .path
                .len()
                .cmp(&left.path.len())
                .then_with(|| left.created.cmp(&right.created))
        });
        matched.into_iter().cloned().collect()
    }

    // https://w3c.github.io/webdriver/#delete-all-cookies
    pub fn clear(&mut self) {
        if self.cookies.iter().any(|cookie| cookie.expiry.is_some()) {
            self.mark_dirty();
        }
        self.cookies.clear();
    }

    fn evict_expired(&mut self, now: SystemTime) {
        let before = self.cookies.len();
        self.cookies
            .retain(|cookie| cookie.expiry.is_none_or(|exp| exp > now));
        if self.cookies.len() != before {
            self.mark_dirty();
        }
    }

    fn evict_excess(&mut self) {
        while let Some(domain) = over_quota_domain(&self.cookies) {
            let Some(evicted) = evict_one(&mut self.cookies, Some(&domain)) else {
                break;
            };
            if evicted.expiry.is_some() {
                self.mark_dirty();
            }
        }
        while self.cookies.len() > MAX_COOKIES {
            let Some(evicted) = evict_one(&mut self.cookies, None) else {
                break;
            };
            if evicted.expiry.is_some() {
                self.mark_dirty();
            }
        }
    }

    // https://w3c.github.io/webdriver/#get-all-cookies
    pub fn all_records(&mut self, now: SystemTime) -> Vec<Cookie> {
        self.evict_expired(now);
        self.cookies.clone()
    }

    // https://w3c.github.io/webdriver-bidi/#command-storage-getCookies
    pub fn matching_records(&mut self, filter: &CookieFilter, now: SystemTime) -> Vec<Cookie> {
        self.evict_expired(now);
        self.cookies
            .iter()
            .filter(|cookie| filter.matches(cookie))
            .cloned()
            .collect()
    }

    // https://w3c.github.io/webdriver-bidi/#command-storage-setCookie
    pub fn set_direct(&mut self, cookie: DirectCookie, now: SystemTime) -> bool {
        self.evict_expired(now);
        let Some(cookie) = cookie.into_cookie(now) else {
            return false;
        };
        self.admit(cookie, now)
    }

    // https://w3c.github.io/webdriver-bidi/#command-storage-deleteCookies
    pub fn delete_matching(&mut self, filter: &CookieFilter, now: SystemTime) -> usize {
        self.evict_expired(now);
        let before = self.cookies.len();
        let mut removed_persistent = false;
        self.cookies.retain(|cookie| {
            let keep = !filter.matches(cookie);
            if !keep && cookie.expiry.is_some() {
                removed_persistent = true;
            }
            keep
        });
        if removed_persistent {
            self.mark_dirty();
        }
        before.saturating_sub(self.cookies.len())
    }

    // https://w3c.github.io/webdriver/#delete-cookie
    // https://w3c.github.io/webdriver/#delete-all-cookies
    pub fn delete_for_url(&mut self, op: &CookieOp<'_>, name: Option<&str>) -> usize {
        self.evict_expired(op.now);
        let Some(host) = canonicalize_host(op.url) else {
            return 0;
        };
        let path = op.url.path();
        let trustworthy = secure_context::is_potentially_trustworthy(op.url);
        let before = self.cookies.len();
        let mut removed_persistent = false;
        self.cookies.retain(|cookie| {
            let matches_url = cookie.matches(&host, path, op, trustworthy);
            let matches_name = name.is_none_or(|target| cookie.name == target);
            let keep = !(matches_url && matches_name);
            if !keep && cookie.expiry.is_some() {
                removed_persistent = true;
            }
            keep
        });
        if removed_persistent {
            self.mark_dirty();
        }
        before.saturating_sub(self.cookies.len())
    }

    #[must_use]
    pub fn snapshot(&self) -> Vec<Cookie> {
        self.cookies
            .iter()
            .filter(|cookie| cookie.expiry.is_some())
            .cloned()
            .collect()
    }

    pub fn restore(&mut self, records: Vec<Cookie>, now: SystemTime) {
        self.evict_expired(now);
        let mut changed_persistent = false;
        for record in records {
            let Some(stored) = self.sanitize(record, now) else {
                continue;
            };
            let key = stored.key();
            self.cookies.retain(|old| {
                let keep = old.key() != key;
                if !keep && old.expiry.is_some() {
                    changed_persistent = true;
                }
                keep
            });
            if stored.expiry.is_some() {
                changed_persistent = true;
            }
            self.cookies.push(stored);
        }
        if changed_persistent {
            self.mark_dirty();
        }
        self.evict_excess();
    }

    // https://httpwg.org/http-extensions/draft-ietf-httpbis-rfc6265bis.html#name-storage-model
    #[must_use]
    pub fn validate_restore(&self, records: &[Cookie], now: SystemTime) -> bool {
        let mut scratch = Self::default();
        for record in records {
            if record.expiry.is_some_and(|expiry| expiry <= now) {
                continue;
            }
            let Some(stored) = scratch.sanitize(record.clone(), now) else {
                return false;
            };
            let key = stored.key();
            scratch.cookies.retain(|old| old.key() != key);
            scratch.cookies.push(stored);
        }
        true
    }

    fn sanitize(&self, record: Cookie, now: SystemTime) -> Option<Cookie> {
        if record.expiry.is_some_and(|expiry| expiry <= now) {
            return None;
        }
        let domain = match &record.domain {
            CookieDomain::HostOnly(host) => {
                let canonical = canonical_domain(host)?;
                if canonical != *host {
                    return None;
                }
                CookieDomain::HostOnly(canonical)
            }
            CookieDomain::Domain(domain) => {
                let canonical = canonicalize_domain_attr(domain)?;
                if canonical != *domain {
                    return None;
                }
                if is_ip(&canonical) || is_public_suffix(&canonical) {
                    return None;
                }
                CookieDomain::Domain(canonical)
            }
        };
        let stored = Cookie {
            domain,
            expiry: record.expiry.map(|expiry| clamp_expiry(expiry, now)),
            ..record
        };
        if !valid_cookie(&stored) {
            return None;
        }
        if overlays_secure_cookie(
            &self.cookies,
            &stored.name,
            &stored.domain,
            &stored.path,
            stored.secure,
            stored.partition_key.as_ref(),
        ) {
            return None;
        }
        Some(stored)
    }
}

// https://w3c.github.io/webdriver-bidi/#type-storage-PartialCookie
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirectCookie {
    pub name: String,
    pub value: String,
    pub domain: CookieDomain,
    pub path: String,
    pub secure: bool,
    pub http_only: bool,
    pub same_site: SameSite,
    pub expiry: Option<SystemTime>,
    pub partition_key: Option<Site>,
}

impl DirectCookie {
    fn into_cookie(self, now: SystemTime) -> Option<Cookie> {
        let host = self.domain.host().to_owned();
        // https://w3c.github.io/webdriver-bidi/#command-storage-setCookie
        let host_only = self.domain.is_host_only() || is_ip(&host) || is_public_suffix(&host);
        let domain = if host_only {
            CookieDomain::HostOnly(host)
        } else {
            CookieDomain::Domain(host)
        };
        if self.path.len() > 1024 {
            return None;
        }
        let path = if self.path.starts_with('/') {
            self.path
        } else {
            "/".to_owned()
        };
        Some(Cookie {
            name: self.name,
            value: self.value,
            expiry: self.expiry.map(|expiry| clamp_expiry(expiry, now)),
            domain,
            path,
            created: now,
            last_access: now,
            secure: self.secure,
            http_only: self.http_only,
            same_site: self.same_site,
            partition_key: self.partition_key,
        })
    }
}

// https://w3c.github.io/webdriver-bidi/#type-storage-CookieFilter
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CookieFilter {
    pub name: Option<String>,
    pub value: Option<String>,
    pub domain: Option<String>,
    pub path: Option<String>,
    pub size: Option<usize>,
    pub http_only: Option<bool>,
    pub secure: Option<bool>,
    pub same_site: Option<SameSite>,
    pub expiry: Option<u64>,
    pub partition_key: Option<Option<Site>>,
}

impl CookieFilter {
    fn matches(&self, cookie: &Cookie) -> bool {
        if let Some(name) = &self.name
            && &cookie.name != name
        {
            return false;
        }
        if let Some(value) = &self.value
            && &cookie.value != value
        {
            return false;
        }
        if let Some(domain) = &self.domain
            && cookie.domain.host() != domain
        {
            return false;
        }
        if let Some(path) = &self.path
            && &cookie.path != path
        {
            return false;
        }
        if let Some(size) = self.size
            && cookie.name.len() + cookie.value.len() != size
        {
            return false;
        }
        if let Some(http_only) = self.http_only
            && cookie.http_only != http_only
        {
            return false;
        }
        if let Some(secure) = self.secure
            && cookie.secure != secure
        {
            return false;
        }
        if let Some(same_site) = self.same_site
            && cookie.same_site != same_site
        {
            return false;
        }
        if let Some(expiry) = self.expiry {
            let actual = cookie
                .expiry
                .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                .map(|dur| dur.as_secs());
            if actual != Some(expiry) {
                return false;
            }
        }
        if let Some(partition_key) = &self.partition_key
            && &cookie.partition_key != partition_key
        {
            return false;
        }
        true
    }
}

// https://cookiestore.spec.whatwg.org/#set-a-cookie
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScriptLifetime {
    Expiry(SystemTime),
    MaxAge(i64),
}

// https://cookiestore.spec.whatwg.org/#set-a-cookie
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScriptCookieWrite {
    pub name: String,
    pub value: String,
    pub lifetime: Option<ScriptLifetime>,
    pub domain: Option<String>,
    pub path: String,
    pub same_site: SameSite,
    pub partitioned: bool,
}

impl ScriptCookieWrite {
    #[must_use]
    pub fn new(
        name: String,
        value: String,
        lifetime: Option<ScriptLifetime>,
        domain: Option<String>,
        path: String,
        same_site: SameSite,
        partitioned: bool,
    ) -> Option<Self> {
        if !valid_pair(&name, &value) || !valid_path_attr(&path) {
            return None;
        }
        if domain.as_ref().is_some_and(|domain| domain.len() > 1024) {
            return None;
        }
        Some(Self {
            name,
            value,
            lifetime,
            domain,
            path,
            same_site,
            partitioned,
        })
    }

    fn into_cookie_store_write(self) -> CookieWrite {
        let (expiry, max_age) = match self.lifetime {
            Some(ScriptLifetime::Expiry(time)) => (Some(time), None),
            Some(ScriptLifetime::MaxAge(seconds)) => (None, Some(seconds)),
            None => (None, None),
        };
        CookieWrite {
            name: self.name,
            value: self.value,
            expiry,
            max_age,
            domain: self.domain,
            path: Some(self.path),
            secure: true,
            http_only: false,
            same_site: self.same_site,
            partitioned: self.partitioned,
        }
    }
}

// https://cookiestore.spec.whatwg.org/#set-a-cookie
#[derive(Serialize, Deserialize)]
struct RawScriptCookieWrite {
    name: String,
    value: String,
    expires_millis: Option<i64>,
    max_age: Option<i64>,
    domain: Option<String>,
    path: String,
    same_site: SameSite,
    partitioned: bool,
}

impl Serialize for ScriptCookieWrite {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let (expires_millis, max_age) = match self.lifetime {
            Some(ScriptLifetime::Expiry(time)) => (Some(system_millis(time)), None),
            Some(ScriptLifetime::MaxAge(seconds)) => (None, Some(seconds)),
            None => (None, None),
        };
        RawScriptCookieWrite {
            name: self.name.clone(),
            value: self.value.clone(),
            expires_millis,
            max_age,
            domain: self.domain.clone(),
            path: self.path.clone(),
            same_site: self.same_site,
            partitioned: self.partitioned,
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for ScriptCookieWrite {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = RawScriptCookieWrite::deserialize(deserializer)?;
        let lifetime = match (raw.expires_millis, raw.max_age) {
            (Some(_), Some(_)) => {
                return Err(serde::de::Error::custom(
                    "a cookie write cannot have both expiry and max-age",
                ));
            }
            (Some(millis), None) => Some(ScriptLifetime::Expiry(
                unix_millis(millis)
                    .ok_or_else(|| serde::de::Error::custom("cookie expiry is out of range"))?,
            )),
            (None, Some(seconds)) => Some(ScriptLifetime::MaxAge(seconds)),
            (None, None) => None,
        };
        Self::new(
            raw.name,
            raw.value,
            lifetime,
            raw.domain,
            raw.path,
            raw.same_site,
            raw.partitioned,
        )
        .ok_or_else(|| serde::de::Error::custom("invalid cookie write"))
    }
}

// https://httpwg.org/http-extensions/draft-ietf-httpbis-rfc6265bis.html#name-cookie-parsing
struct CookieWrite {
    name: String,
    value: String,
    max_age: Option<i64>,
    expiry: Option<SystemTime>,
    domain: Option<String>,
    path: Option<String>,
    secure: bool,
    http_only: bool,
    same_site: SameSite,
    partitioned: bool,
}

// https://httpwg.org/http-extensions/draft-ietf-httpbis-rfc6265bis.html#name-cookie-header
fn cookie_header<'a>(cookies: impl Iterator<Item = &'a Cookie>) -> String {
    let mut out = String::new();
    for (index, cookie) in cookies.enumerate() {
        if index > 0 {
            out.push_str("; ");
        }
        if !cookie.name.is_empty() {
            out.push_str(&cookie.name);
            out.push('=');
        }
        out.push_str(&cookie.value);
    }
    out
}

fn over_quota_domain(cookies: &[Cookie]) -> Option<String> {
    if cookies.len() <= MAX_COOKIES_PER_DOMAIN {
        return None;
    }
    let mut counts = HashMap::new();
    for cookie in cookies {
        let count = counts.entry(cookie.domain.host()).or_insert(0_usize);
        *count += 1;
        if *count > MAX_COOKIES_PER_DOMAIN {
            return Some(cookie.domain.host().to_owned());
        }
    }
    None
}

fn evict_one(cookies: &mut Vec<Cookie>, domain: Option<&str>) -> Option<Cookie> {
    let victim = cookies
        .iter()
        .enumerate()
        .filter(|(_, cookie)| domain.is_none_or(|d| cookie.domain.host() == d))
        .min_by(|(_, a), (_, b)| {
            let by_age = a
                .last_access
                .cmp(&b.last_access)
                .then_with(|| a.created.cmp(&b.created));
            if domain.is_none() {
                return by_age;
            }
            match (a.secure, b.secure) {
                (false, true) => std::cmp::Ordering::Less,
                (true, false) => std::cmp::Ordering::Greater,
                _ => by_age,
            }
        })
        .map(|(i, _)| i);
    victim.map(|i| cookies.remove(i))
}

fn parse_set_cookie(input: &str) -> Option<CookieWrite> {
    // https://httpwg.org/http-extensions/draft-ietf-httpbis-rfc6265bis.html#name-cookie-parsing
    if has_ctl_excluding_htab(input) {
        return None;
    }
    let (pair, attrs) = match input.split_once(';') {
        Some((pair, rest)) => (pair, rest),
        None => (input, ""),
    };
    let pair = pair.trim();
    let (name, value) = match pair.split_once('=') {
        Some((n, v)) => (n.trim().to_owned(), v.trim().to_owned()),
        None => (String::new(), pair.to_owned()),
    };
    if name.is_empty() && value.is_empty() {
        return None;
    }
    if name.len() + value.len() > 4096 {
        return None;
    }

    let mut parsed = CookieWrite {
        name,
        value,
        max_age: None,
        expiry: None,
        domain: None,
        path: None,
        secure: false,
        http_only: false,
        same_site: SameSite::Default,
        partitioned: false,
    };
    for av in attrs.split(';') {
        let av = av.trim();
        if av.is_empty() {
            continue;
        }
        let (aname, avalue) = match av.split_once('=') {
            Some((n, v)) => (n.trim(), v.trim()),
            None => (av, ""),
        };
        if aname.eq_ignore_ascii_case("Max-Age") {
            if let Some(n) = parse_max_age(avalue) {
                parsed.max_age = Some(n);
            }
        } else if aname.eq_ignore_ascii_case("Expires") {
            if let Some(t) = parse_cookie_date(avalue) {
                parsed.expiry = Some(t);
            }
        } else if aname.eq_ignore_ascii_case("Domain") {
            // https://httpwg.org/http-extensions/draft-ietf-httpbis-rfc6265bis.html#name-storage-model
            let d = avalue.strip_prefix('.').unwrap_or(avalue);
            if d.len() <= 1024 {
                parsed.domain = (!d.is_empty()).then(|| d.to_ascii_lowercase());
            }
        } else if aname.eq_ignore_ascii_case("Path") {
            if avalue.len() <= 1024 && avalue.starts_with('/') {
                parsed.path = Some(avalue.to_owned());
            }
        } else if aname.eq_ignore_ascii_case("Secure") {
            parsed.secure = true;
        } else if aname.eq_ignore_ascii_case("HttpOnly") {
            parsed.http_only = true;
        } else if aname.eq_ignore_ascii_case("Partitioned") {
            parsed.partitioned = true;
        } else if aname.eq_ignore_ascii_case("SameSite") {
            parsed.same_site = parse_same_site(avalue);
        }
    }
    Some(parsed)
}

// https://httpwg.org/http-extensions/draft-ietf-httpbis-rfc6265bis.html#name-the-samesite-attribute
fn parse_same_site(value: &str) -> SameSite {
    if value.eq_ignore_ascii_case("Strict") {
        SameSite::Strict
    } else if value.eq_ignore_ascii_case("Lax") {
        SameSite::Lax
    } else if value.eq_ignore_ascii_case("None") {
        SameSite::None
    } else {
        SameSite::Default
    }
}

fn parse_max_age(value: &str) -> Option<i64> {
    let digits = value.strip_prefix('-').unwrap_or(value);
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    Some(value.parse().unwrap_or(if value.starts_with('-') {
        i64::MIN
    } else {
        i64::MAX
    }))
}

fn receive_cookie(
    parsed: CookieWrite,
    op: &CookieOp<'_>,
    existing: &[Cookie],
    trustworthy: bool,
) -> Option<Cookie> {
    let request_url = op.url;
    let now = op.now;
    let kind = op.kind;
    let host = canonicalize_host(request_url)?;
    let expiry = cookie_expiry(&parsed, now);
    let (domain, path) = cookie_scope(
        parsed.domain.as_deref(),
        parsed.path.as_deref(),
        request_url,
        &host,
    )?;
    let secure = parsed.secure;
    if secure && !trustworthy {
        return None;
    }
    let http_only = parsed.http_only;
    if http_only && matches!(kind, RetrievalKind::NonHttp) {
        return None;
    }
    // https://github.com/privacycg/CHIPS#using-set-cookie-with-partitioned
    let partition_key = if parsed.partitioned {
        if !secure {
            return None;
        }
        Some(op.partition_key.clone()?)
    } else {
        None
    };
    // https://httpwg.org/http-extensions/draft-ietf-httpbis-rfc6265bis.html#name-storage-model
    if !trustworthy
        && overlays_secure_cookie(
            existing,
            &parsed.name,
            &domain,
            &path,
            secure,
            partition_key.as_ref(),
        )
    {
        return None;
    }
    if parsed.same_site != SameSite::None
        && !op.is_same_site_request()
        && op.initiator_kind != InitiatorKind::Navigation
    {
        return None;
    }
    if !cookie_prefixes_ok(
        &parsed.name,
        &parsed.value,
        secure,
        domain.is_host_only(),
        parsed.path.as_deref(),
    ) {
        return None;
    }
    let identity = CookieKey {
        name: parsed.name.clone(),
        domain: domain.clone(),
        path: path.clone(),
        partition_key: partition_key.clone(),
    };
    let created = match existing.iter().find(|old| old.key() == identity) {
        Some(old) => {
            if matches!(kind, RetrievalKind::NonHttp) && old.http_only {
                return None;
            }
            old.created
        }
        None => now,
    };
    Some(Cookie {
        name: parsed.name,
        value: parsed.value,
        expiry,
        domain,
        path,
        created,
        last_access: now,
        secure,
        http_only,
        same_site: parsed.same_site,
        partition_key,
    })
}

fn cookie_expiry(parsed: &CookieWrite, now: SystemTime) -> Option<SystemTime> {
    if let Some(max_age) = parsed.max_age {
        Some(expiry_from_max_age(max_age, now))
    } else {
        parsed.expiry.map(|expires| clamp_expiry(expires, now))
    }
}

// https://httpwg.org/http-extensions/draft-ietf-httpbis-rfc6265bis.html#name-the-max-age-attribute
fn expiry_from_max_age(max_age: i64, now: SystemTime) -> SystemTime {
    if max_age <= 0 {
        return now;
    }
    let requested = now.checked_add(Duration::from_secs(max_age.unsigned_abs()));
    match now.checked_add(MAX_LIFETIME) {
        Some(cap) => requested.map_or(cap, |requested| requested.min(cap)),
        None => requested.unwrap_or(now),
    }
}

fn clamp_expiry(expiry: SystemTime, now: SystemTime) -> SystemTime {
    now.checked_add(MAX_LIFETIME)
        .map_or(expiry, |cap| expiry.min(cap))
}

fn cookie_scope(
    domain: Option<&str>,
    path: Option<&str>,
    request_url: &Url,
    host: &str,
) -> Option<(CookieDomain, String)> {
    let mut domain_attr = match domain {
        Some(raw) => canonicalize_domain_attr(raw)?,
        None => String::new(),
    };
    if !domain_attr.is_empty() {
        if is_ip(host) || is_public_suffix(&domain_attr) {
            if domain_attr != host {
                return None;
            }
            domain_attr.clear();
        } else if !domain_match(host, &domain_attr) {
            return None;
        }
    }
    let domain = if domain_attr.is_empty() {
        CookieDomain::HostOnly(host.to_owned())
    } else {
        CookieDomain::Domain(domain_attr)
    };
    let path = path.map_or_else(|| default_path(request_url.path()), str::to_owned);
    Some((domain, path))
}

fn overlays_secure_cookie(
    existing: &[Cookie],
    name: &str,
    domain: &CookieDomain,
    path: &str,
    secure: bool,
    partition_key: Option<&Site>,
) -> bool {
    !secure
        && existing.iter().any(|old| {
            old.secure
                && old.partition_key.as_ref() == partition_key
                && old.name == name
                && (domain_match(old.domain.host(), domain.host())
                    || domain_match(domain.host(), old.domain.host()))
                && path_match(path, &old.path)
        })
}

fn valid_pair(name: &str, value: &str) -> bool {
    if name.is_empty() && value.is_empty() {
        return false;
    }
    if name.len() + value.len() > 4096 {
        return false;
    }
    // https://httpwg.org/http-extensions/draft-ietf-httpbis-rfc6265bis.html#name-cookie-name
    !has_ctl_excluding_htab(name)
        && !has_ctl_excluding_htab(value)
        && !name.contains([';', '='])
        && !value.contains(';')
}

fn valid_path_attr(path: &str) -> bool {
    path.starts_with('/')
        && path.len() <= 1024
        && !has_ctl_excluding_htab(path)
        && !path.contains(';')
}

// https://httpwg.org/http-extensions/draft-ietf-httpbis-rfc6265bis.html#name-paths-and-path-match
fn valid_stored_path(path: &str) -> bool {
    path.starts_with('/') && !has_ctl_excluding_htab(path) && !path.contains(';')
}

fn valid_cookie(cookie: &Cookie) -> bool {
    if !valid_pair(&cookie.name, &cookie.value) || !valid_stored_path(&cookie.path) {
        return false;
    }
    if cookie.same_site == SameSite::None && !cookie.secure {
        return false;
    }
    // https://github.com/privacycg/CHIPS#partitioned-requires-secure
    if cookie.partition_key.is_some() && !cookie.secure {
        return false;
    }
    if !cookie.domain.is_host_only()
        && (is_ip(cookie.domain.host()) || is_public_suffix(cookie.domain.host()))
    {
        return false;
    }
    cookie_prefixes_ok(
        &cookie.name,
        &cookie.value,
        cookie.secure,
        cookie.domain.is_host_only(),
        Some(&cookie.path),
    )
}

fn cookie_prefixes_ok(
    name: &str,
    value: &str,
    secure: bool,
    host_only: bool,
    path_attr: Option<&str>,
) -> bool {
    // https://httpwg.org/http-extensions/draft-ietf-httpbis-rfc6265bis.html#name-storage-model
    if name.is_empty() {
        let lvalue = value.to_ascii_lowercase();
        return !lvalue.starts_with("__secure-") && !lvalue.starts_with("__host-");
    }
    let prefix = name.to_ascii_lowercase();
    if prefix.starts_with("__secure-") && !secure {
        return false;
    }
    if prefix.starts_with("__host-") && !(secure && host_only && path_attr == Some("/")) {
        return false;
    }
    true
}

impl Cookie {
    fn matches(
        &self,
        host: &str,
        request_path: &str,
        op: &CookieOp<'_>,
        trustworthy: bool,
    ) -> bool {
        let host_ok = if self.domain.is_host_only() {
            self.domain.host() == host
        } else {
            domain_match(host, self.domain.host())
        };
        if !host_ok {
            return false;
        }
        if !path_match(request_path, &self.path) {
            return false;
        }
        // https://github.com/privacycg/CHIPS#attaching-a-partitioned-cookie-to-a-request
        if let Some(key) = &self.partition_key
            && Some(key) != op.partition_key.as_ref()
        {
            return false;
        }
        if self.secure && !trustworthy {
            return false;
        }
        if self.http_only && !matches!(op.kind, RetrievalKind::Http) {
            return false;
        }
        samesite_allows(self.same_site, op.site_context())
            && (op.same_site_policy == SameSiteCookiePolicy::All
                || self.same_site == SameSite::None)
    }
}

// https://httpwg.org/http-extensions/draft-ietf-httpbis-rfc6265bis.html#name-same-site-requests
fn samesite_allows(same_site: SameSite, context: SiteContext) -> bool {
    match same_site {
        SameSite::None => true,
        SameSite::Strict => context == SiteContext::SameSite,
        SameSite::Lax | SameSite::Default => {
            matches!(context, SiteContext::SameSite | SiteContext::SafeNavigation)
        }
    }
}

impl CookieOp<'_> {
    // https://httpwg.org/http-extensions/draft-ietf-httpbis-rfc6265bis.html#name-same-site-and-cross-site
    fn site_context(&self) -> SiteContext {
        if self.redirect_context == RedirectContext::CrossSite {
            return SiteContext::CrossSite;
        }
        if self.initiator_kind == InitiatorKind::Fetch
            && let Some(top_site) = &self.partition_key
            && Site::for_url(self.url).as_ref() != Some(top_site)
        {
            return SiteContext::CrossSite;
        }
        match self.initiator {
            None => SiteContext::SameSite,
            Some(from) => {
                if origins_same_site(from, &self.url.origin()) {
                    SiteContext::SameSite
                } else if self.initiator_kind == InitiatorKind::Navigation
                    && self.method_safety == MethodSafety::Safe
                {
                    SiteContext::SafeNavigation
                } else {
                    SiteContext::CrossSite
                }
            }
        }
    }

    // https://httpwg.org/http-extensions/draft-ietf-httpbis-rfc6265bis.html#name-same-site-and-cross-site
    fn is_same_site_request(&self) -> bool {
        self.site_context() == SiteContext::SameSite
    }
}

// https://httpwg.org/http-extensions/draft-ietf-httpbis-rfc6265bis.html#name-same-site-and-cross-site
#[must_use]
pub fn schemeful_same_site(a: &Url, b: &Url) -> bool {
    match (Site::for_url(a), Site::for_url(b)) {
        (Some(left), Some(right)) => left == right,
        _ => false,
    }
}

// https://w3c.github.io/webappsec-fetch-metadata/#abstract-opdef-set-site
// https://html.spec.whatwg.org/multipage/nav-history-apis.html#get-noopener-for-window-open
#[must_use]
pub fn origins_same_site(a: &Origin, b: &Origin) -> bool {
    match (Site::for_origin(a), Site::for_origin(b)) {
        (Some(left), Some(right)) => left == right,
        _ => false,
    }
}

// https://html.spec.whatwg.org/multipage/browsers.html#site
#[must_use]
pub fn site(url: &Url) -> Option<Site> {
    Site::for_url(url)
}

// https://html.spec.whatwg.org/multipage/browsers.html#site
#[must_use]
pub fn site_for_origin(origin: &Origin) -> Option<Site> {
    Site::for_origin(origin)
}

// https://source.chromium.org/chromium/chromium/src/+/main:net/base/registry_controlled_domains/registry_controlled_domain.cc — DNR `domainType` and cookie partitioning both compare eTLD+1
#[must_use]
pub fn registrable_domain(host: &str) -> String {
    if is_ip(host) {
        return host.to_owned();
    }
    let host = host.trim_matches('.');
    suffix_list()
        .domain(host.as_bytes())
        .and_then(|domain| std::str::from_utf8(domain.as_bytes()).ok())
        .map_or_else(|| host.to_owned(), str::to_owned)
}

// https://www.rfc-editor.org/rfc/rfc3339#section-5.6
#[must_use]
pub fn unix_millis(millis: i64) -> Option<SystemTime> {
    let magnitude = Duration::from_millis(millis.unsigned_abs());
    if millis < 0 {
        UNIX_EPOCH.checked_sub(magnitude)
    } else {
        UNIX_EPOCH.checked_add(magnitude)
    }
}

fn system_millis(time: SystemTime) -> i64 {
    match time.duration_since(UNIX_EPOCH) {
        Ok(elapsed) => i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX),
        Err(error) => {
            i64::try_from(error.duration().as_millis()).map_or(i64::MIN, |millis| -millis)
        }
    }
}

// https://httpwg.org/http-extensions/draft-ietf-httpbis-rfc6265bis.html#section-5.1.3
#[must_use]
pub fn is_public_suffix(domain: &str) -> bool {
    let d = domain.trim_matches('.');
    !d.is_empty()
        && suffix_list()
            .suffix(d.as_bytes())
            .is_some_and(|suffix| suffix.as_bytes() == d.as_bytes())
}

// https://publicsuffix.org/list/
fn suffix_list() -> &'static publicsuffix::List {
    static LIST: OnceLock<publicsuffix::List> = OnceLock::new();
    LIST.get_or_init(|| {
        let mut bytes = Vec::new();
        brotli_decompressor::BrotliDecompress(
            &mut &include_bytes!(concat!(env!("OUT_DIR"), "/public_suffix_list.br"))[..],
            &mut bytes,
        )
        .expect("the vendored public suffix list decompresses");
        publicsuffix::List::from_bytes(&bytes).expect("the vendored public suffix list is valid")
    })
}

// https://httpwg.org/http-extensions/draft-ietf-httpbis-rfc6265bis.html#section-5.1.3
pub(crate) fn domain_match(host: &str, domain: &str) -> bool {
    if host.eq_ignore_ascii_case(domain) {
        return true;
    }
    if is_ip(host) {
        return false;
    }
    let (host, domain) = (host.as_bytes(), domain.as_bytes());
    host.len() > domain.len()
        && host[host.len() - domain.len() - 1] == b'.'
        && host[host.len() - domain.len()..].eq_ignore_ascii_case(domain)
}

// https://httpwg.org/http-extensions/draft-ietf-httpbis-rfc6265bis.html#section-5.1.4
pub(crate) fn path_match(request_path: &str, cookie_path: &str) -> bool {
    if request_path == cookie_path {
        return true;
    }
    if request_path.starts_with(cookie_path) {
        if cookie_path.ends_with('/') {
            return true;
        }
        return request_path.as_bytes().get(cookie_path.len()) == Some(&b'/');
    }
    false
}

// https://httpwg.org/http-extensions/draft-ietf-httpbis-rfc6265bis.html#name-paths-and-path-match
fn default_path(uri_path: &str) -> String {
    match uri_path.rfind('/') {
        Some(end) if end > 0 && uri_path.starts_with('/') => uri_path[..end].to_owned(),
        _ => "/".to_owned(),
    }
}

fn canonicalize_host(url: &Url) -> Option<String> {
    url.host().map(|host| canonical_host(&host))
}

fn canonical_host<T: AsRef<str>>(host: &Host<T>) -> String {
    match host {
        Host::Domain(domain) => domain.as_ref().to_ascii_lowercase(),
        Host::Ipv4(ip) => ip.to_string(),
        Host::Ipv6(ip) => ip.to_string(),
    }
}

fn canonical_domain(raw: &str) -> Option<String> {
    if raw.len() > 1024 {
        return None;
    }
    if let Ok(ip) = raw.parse::<std::net::IpAddr>() {
        return Some(ip.to_string());
    }
    match Host::parse(raw).ok()? {
        Host::Domain(domain) => Some(domain),
        Host::Ipv4(ip) => Some(ip.to_string()),
        Host::Ipv6(ip) => Some(ip.to_string()),
    }
}

fn canonicalize_domain_attr(raw: &str) -> Option<String> {
    canonical_domain(raw.strip_prefix('.').unwrap_or(raw))
}

fn is_ip(host: &str) -> bool {
    host.parse::<std::net::IpAddr>().is_ok()
}

fn has_ctl_excluding_htab(s: &str) -> bool {
    s.bytes().any(|b| (b < 0x20 && b != b'\t') || b == 0x7F)
}

// https://httpwg.org/http-extensions/draft-ietf-httpbis-rfc6265bis.html#name-dates
fn parse_cookie_date(s: &str) -> Option<SystemTime> {
    let mut hour = None;
    let mut min = None;
    let mut sec = None;
    let mut day = None;
    let mut month = None;
    let mut year = None;

    for token in cookie_date_tokens(s) {
        if hour.is_none()
            && let Some((h, m, s)) = parse_time_token(token)
        {
            hour = Some(h);
            min = Some(m);
            sec = Some(s);
            continue;
        }
        if day.is_none()
            && let Some(d) = parse_day_token(token)
        {
            day = Some(d);
            continue;
        }
        if month.is_none()
            && let Some(m) = Month::parse(token)
        {
            month = Some(m);
            continue;
        }
        if year.is_none()
            && let Some(y) = parse_year_token(token)
        {
            year = Some(y);
        }
    }

    let year = year?;
    let month = month?;
    let day = day?;
    let hour = hour?;
    let min = min?;
    let sec = sec?;
    if year < 1601 || day == 0 || day > month.days(year) {
        return None;
    }
    civil_to_system(year, month, day, hour, min, sec)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Month {
    January,
    February,
    March,
    April,
    May,
    June,
    July,
    August,
    September,
    October,
    November,
    December,
}

impl Month {
    fn parse(token: &str) -> Option<Self> {
        let bytes = token.as_bytes();
        if bytes.len() < 3 {
            return None;
        }
        let key = [
            bytes[0].to_ascii_lowercase(),
            bytes[1].to_ascii_lowercase(),
            bytes[2].to_ascii_lowercase(),
        ];
        Some(match &key {
            b"jan" => Self::January,
            b"feb" => Self::February,
            b"mar" => Self::March,
            b"apr" => Self::April,
            b"may" => Self::May,
            b"jun" => Self::June,
            b"jul" => Self::July,
            b"aug" => Self::August,
            b"sep" => Self::September,
            b"oct" => Self::October,
            b"nov" => Self::November,
            b"dec" => Self::December,
            _ => return None,
        })
    }

    const fn number(self) -> i64 {
        match self {
            Self::January => 1,
            Self::February => 2,
            Self::March => 3,
            Self::April => 4,
            Self::May => 5,
            Self::June => 6,
            Self::July => 7,
            Self::August => 8,
            Self::September => 9,
            Self::October => 10,
            Self::November => 11,
            Self::December => 12,
        }
    }

    const fn days(self, year: i32) -> u32 {
        match self {
            Self::January
            | Self::March
            | Self::May
            | Self::July
            | Self::August
            | Self::October
            | Self::December => 31,
            Self::April | Self::June | Self::September | Self::November => 30,
            Self::February => {
                if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) {
                    29
                } else {
                    28
                }
            }
        }
    }
}

fn is_cookie_date_delimiter(b: u8) -> bool {
    matches!(b, 0x09 | 0x20..=0x2F | 0x3B..=0x40 | 0x5B..=0x60 | 0x7B..=0x7E)
}

fn cookie_date_tokens(s: &str) -> impl Iterator<Item = &str> {
    s.split(|c| u8::try_from(c).is_ok_and(is_cookie_date_delimiter))
        .filter(|token| !token.is_empty())
}

fn parse_day_token(token: &str) -> Option<u32> {
    let (n, rest) = take_ascii_digits(token.as_bytes(), 1, 2)?;
    if rest.first().is_some_and(u8::is_ascii_digit) {
        return None;
    }
    u32::try_from(n).ok()
}

fn parse_time_token(token: &str) -> Option<(u32, u32, u32)> {
    let bytes = token.as_bytes();
    let (hour, rest) = take_ascii_digits(bytes, 1, 2)?;
    let rest = rest.strip_prefix(b":")?;
    let (min, rest) = take_ascii_digits(rest, 1, 2)?;
    let rest = rest.strip_prefix(b":")?;
    let (sec, rest) = take_ascii_digits(rest, 1, 2)?;
    if rest.first().is_some_and(u8::is_ascii_digit) {
        return None;
    }
    if hour > 23 || min > 59 || sec > 59 {
        return None;
    }
    Some((
        u32::try_from(hour).ok()?,
        u32::try_from(min).ok()?,
        u32::try_from(sec).ok()?,
    ))
}

fn parse_year_token(token: &str) -> Option<i32> {
    let (n, rest) = take_ascii_digits(token.as_bytes(), 2, 4)?;
    if rest.first().is_some_and(u8::is_ascii_digit) {
        return None;
    }
    Some(if (70..=99).contains(&n) {
        n + 1900
    } else if (0..=69).contains(&n) {
        n + 2000
    } else {
        n
    })
}

fn take_ascii_digits(bytes: &[u8], min: usize, max: usize) -> Option<(i32, &[u8])> {
    let mut n = 0usize;
    while n < bytes.len() && n < max && bytes[n].is_ascii_digit() {
        n += 1;
    }
    if n < min {
        return None;
    }
    let value = std::str::from_utf8(&bytes[..n]).ok()?.parse().ok()?;
    Some((value, &bytes[n..]))
}

fn civil_to_system(
    year: i32,
    month: Month,
    day: u32,
    hour: u32,
    min: u32,
    sec: u32,
) -> Option<SystemTime> {
    let month = month.number();
    let y = i64::from(if month <= 2 { year - 1 } else { year });
    let era = y.div_euclid(400);
    let yoe = u64::try_from(y.rem_euclid(400)).ok()?;
    let mp = u64::try_from(if month > 2 { month - 3 } else { month + 9 }).ok()?;
    let doy = (153 * mp + 2) / 5 + u64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era
        .checked_mul(146_097)?
        .checked_add(i64::try_from(doe).ok()?)?
        - 719_468;
    let secs = days
        .checked_mul(86_400)?
        .checked_add(i64::from(hour) * 3600 + i64::from(min) * 60 + i64::from(sec))?;
    if secs >= 0 {
        UNIX_EPOCH.checked_add(Duration::from_secs(u64::try_from(secs).ok()?))
    } else {
        UNIX_EPOCH.checked_sub(Duration::from_secs(u64::try_from(-secs).ok()?))
    }
}
