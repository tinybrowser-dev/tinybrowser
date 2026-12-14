use std::fmt;

use url::{Host, Url};

use crate::error::MatchPatternError;

// https://source.chromium.org/chromium/chromium/src/+/main:extensions/common/url_pattern.cc — kValidSchemes in url::IsStandard order.
const VALID_SCHEMES: [&str; 11] = [
    "http",
    "https",
    "file",
    "ftp",
    "chrome",
    "chrome-extension",
    "filesystem",
    "ws",
    "wss",
    "data",
    "uuid-in-package",
];

const PORT_SCHEMES: [&str; 5] = ["http", "https", "ftp", "ws", "wss"];

// https://source.chromium.org/chromium/chromium/src/+/main:extensions/common/user_script.cc — `kValidUserScriptSchemes` without chrome:// URLs allowed.
const CONTENT_SCRIPT_SCHEMES: [&str; 5] = ["http", "https", "file", "ftp", "uuid-in-package"];

const ALL_URLS: &str = "<all_urls>";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scheme {
    AllUrls,
    Wildcard,
    Literal(&'static str),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Port {
    Any,
    Exact(u16),
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Glob {
    Star,
    Any,
    Literal(char),
}

// https://developer.chrome.com/docs/extensions/develop/concepts/match-patterns
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MatchPattern {
    scheme: Scheme,
    host: Option<String>,
    match_subdomains: bool,
    port: Port,
    path: String,
    matching_path: Vec<Glob>,
    raw_path: Vec<Glob>,
    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/common/url_pattern.h — valid_schemes_: the schemes the pattern was parsed for, which bound what <all_urls> and * match.
    valid_schemes: &'static [&'static str],
    source: String,
}

impl MatchPattern {
    pub fn parse(value: &str) -> Result<Self, MatchPatternError> {
        Self::parse_allowing(value, &VALID_SCHEMES)
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/common/manifest_handlers/permissions_parser.cc — host permissions parse with `Extension::kValidHostPermissionSchemes`, and `CanSpecifyHostPermission` then refuses a chrome:// host that is not <all_urls>.
    #[must_use]
    pub fn is_valid_host_permission(&self) -> bool {
        match self.scheme {
            Scheme::AllUrls | Scheme::Wildcard => true,
            Scheme::Literal(scheme) => matches!(
                scheme,
                "http" | "https" | "file" | "ftp" | "ws" | "wss" | "uuid-in-package"
            ),
        }
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/common/user_script.cc — a content script pattern accepts only the schemes `ValidUserScriptSchemes` lists.
    pub fn parse_content_script(value: &str) -> Result<Self, MatchPatternError> {
        Self::parse_allowing(value, &CONTENT_SCRIPT_SCHEMES)
    }

    fn parse_allowing(
        value: &str,
        schemes: &'static [&'static str],
    ) -> Result<Self, MatchPatternError> {
        if value == ALL_URLS {
            return Ok(Self {
                scheme: Scheme::AllUrls,
                host: None,
                match_subdomains: true,
                port: Port::Any,
                path: "/*".to_owned(),
                matching_path: compile_glob("/*"),
                raw_path: compile_glob("/*"),
                valid_schemes: schemes,
                source: value.to_owned(),
            });
        }

        let (scheme_text, standard_separator, after_scheme) = match value.find("://") {
            Some(position) => (&value[..position], true, &value[position + 3..]),
            None => match value.find(':') {
                Some(position) => (&value[..position], false, &value[position + 1..]),
                None => return Err(MatchPatternError::MissingSchemeSeparator),
            },
        };
        let scheme = if scheme_text == "*" {
            Scheme::Wildcard
        } else {
            Scheme::Literal(valid_scheme(scheme_text, schemes)?)
        };
        let standard = match scheme {
            Scheme::AllUrls | Scheme::Wildcard => true,
            Scheme::Literal(scheme) => is_standard_scheme(scheme),
        };
        if standard != standard_separator {
            return Err(MatchPatternError::WrongSchemeSeparator(
                scheme_text.to_owned(),
            ));
        }
        if after_scheme.is_empty() {
            return Err(MatchPatternError::EmptyHost);
        }

        let (host, match_subdomains, port, path) = match scheme {
            Scheme::Literal("file") => {
                let path = match after_scheme.find('/') {
                    None => format!("/{after_scheme}"),
                    Some(index) => after_scheme[index..].to_owned(),
                };
                (None, false, Port::Any, path)
            }
            Scheme::Literal(scheme) if !is_standard_scheme(scheme) => {
                (None, false, Port::Any, after_scheme.to_owned())
            }
            Scheme::AllUrls | Scheme::Wildcard | Scheme::Literal(_) => {
                let host_end = after_scheme.find('/').ok_or(MatchPatternError::EmptyPath)?;
                if host_end == 0 {
                    return Err(MatchPatternError::EmptyHost);
                }
                let (host, match_subdomains, port) =
                    parse_host(&after_scheme[..host_end], port_scheme(scheme))?;
                (
                    host,
                    match_subdomains,
                    port,
                    after_scheme[host_end..].to_owned(),
                )
            }
        };

        let raw_path = compile_glob(&escape_path(&path));
        let matching_path = match percent_decode(&escape_path(&path)) {
            Some(decoded) => compile_glob(&decoded),
            None => raw_path.clone(),
        };

        Ok(Self {
            scheme,
            host,
            match_subdomains,
            port,
            path,
            matching_path,
            raw_path,
            valid_schemes: schemes,
            source: value.to_owned(),
        })
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.source
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/common/url_pattern.cc — `path` is the pattern's path component, which `match_origin_as_fallback` requires to be `/*`.
    #[must_use]
    pub fn path(&self) -> &str {
        &self.path
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/common/url_pattern.cc
    #[must_use]
    pub fn matches(&self, url: &Url) -> bool {
        if !self.scheme_matches(url.scheme()) {
            return false;
        }
        if self.scheme == Scheme::AllUrls {
            return true;
        }
        if self.scheme != Scheme::Literal("file") && !self.host_matches(url) {
            return false;
        }
        if !self.port_matches(url) {
            return false;
        }
        let mut path = url.path().to_owned();
        if let Some(query) = url.query() {
            path.push('?');
            path.push_str(query);
        }
        self.path_matches(&path)
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/common/url_pattern.cc — URLPattern::Contains: every URL the other pattern matches, this one matches too.
    #[must_use]
    pub fn contains(&self, other: &Self) -> bool {
        if self.scheme == Scheme::AllUrls
            && other
                .valid_schemes
                .iter()
                .all(|scheme| self.valid_schemes.contains(scheme))
        {
            return true;
        }
        other
            .explicit_schemes()
            .iter()
            .all(|scheme| self.scheme_matches(scheme))
            && self.host_contains(other.host.as_deref().unwrap_or_default())
            && (!other.match_subdomains || self.match_subdomains)
            && (self.port == Port::Any || self.port == other.port)
            && self.path_matches(other.path.strip_suffix('*').unwrap_or(&other.path))
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/common/url_pattern.cc — GetExplicitSchemes: a wildcard scheme stands for http and https, and <all_urls> for every valid scheme.
    fn explicit_schemes(&self) -> Vec<&'static str> {
        match self.scheme {
            Scheme::AllUrls => self.valid_schemes.to_vec(),
            Scheme::Wildcard => ["http", "https"]
                .into_iter()
                .filter(|scheme| self.valid_schemes.contains(scheme))
                .collect(),
            Scheme::Literal(scheme) => vec![scheme],
        }
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/common/url_pattern.cc — MatchesHost(const std::string&): the other pattern's host is a subdomain of this one, or this one names every host.
    fn host_contains(&self, test: &str) -> bool {
        let host = self.host.as_deref().unwrap_or_default();
        if test == host {
            return true;
        }
        if !self.match_subdomains {
            return false;
        }
        if host.is_empty() {
            return true;
        }
        test.len() > host.len()
            && test.ends_with(host)
            && test.as_bytes()[test.len() - host.len() - 1] == b'.'
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/common/url_pattern.cc — MatchesScheme: a scheme outside valid_schemes_ never matches.
    fn scheme_matches(&self, scheme: &str) -> bool {
        if !self.valid_schemes.contains(&scheme) {
            return false;
        }
        match self.scheme {
            Scheme::AllUrls => true,
            Scheme::Wildcard => matches!(scheme, "http" | "https"),
            Scheme::Literal(pattern) => scheme == pattern,
        }
    }

    fn host_matches(&self, url: &Url) -> bool {
        let Some(pattern) = &self.host else {
            return self.match_subdomains;
        };
        let Some(host) = url.host_str() else {
            return false;
        };
        let pattern = pattern.trim_end_matches('.');
        let host = host.trim_end_matches('.');
        if host == pattern {
            return true;
        }
        if !self.match_subdomains || !matches!(url.host(), Some(Host::Domain(_))) {
            return false;
        }
        host.len() > pattern.len()
            && host.ends_with(pattern)
            && host.as_bytes()[host.len() - pattern.len() - 1] == b'.'
    }

    fn port_matches(&self, url: &Url) -> bool {
        match self.port {
            Port::Any => true,
            Port::Exact(port) => url.port_or_known_default() == Some(port),
        }
    }

    fn path_matches(&self, path: &str) -> bool {
        if let Some(decoded) = percent_decode(path) {
            let text: Vec<char> = decoded.chars().collect();
            if match_glob(&self.matching_path, &text) {
                return true;
            }
        }
        let text: Vec<char> = path.chars().collect();
        match_glob(&self.raw_path, &text)
    }
}

impl fmt::Display for MatchPattern {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.source)
    }
}

fn valid_scheme(scheme: &str, schemes: &[&str]) -> Result<&'static str, MatchPatternError> {
    VALID_SCHEMES
        .iter()
        .filter(|valid| schemes.contains(valid))
        .find(|valid| **valid == scheme)
        .copied()
        .ok_or_else(|| MatchPatternError::InvalidScheme(scheme.to_owned()))
}

// https://source.chromium.org/chromium/chromium/src/+/main:extensions/common/url_pattern.cc — IsStandardScheme is url::IsStandard, and Chrome registers chrome (content/common/url_schemes.cc) and chrome-extension (chrome/common/chrome_content_client.cc) as standard schemes with a host.
fn is_standard_scheme(scheme: &str) -> bool {
    matches!(
        scheme,
        "http" | "https" | "file" | "ftp" | "ws" | "wss" | "chrome" | "chrome-extension"
    )
}

fn port_scheme(scheme: Scheme) -> bool {
    match scheme {
        Scheme::AllUrls => false,
        Scheme::Wildcard => true,
        Scheme::Literal(scheme) => PORT_SCHEMES.contains(&scheme),
    }
}

fn parse_host(
    host_and_port: &str,
    port_allowed: bool,
) -> Result<(Option<String>, bool, Port), MatchPatternError> {
    let port_separator = if host_and_port.starts_with('[') {
        let close = host_and_port
            .find(']')
            .ok_or_else(|| MatchPatternError::InvalidHost(host_and_port.to_owned()))?;
        if close == 1 {
            return Err(MatchPatternError::EmptyHost);
        }
        if close < host_and_port.len() - 1 {
            if host_and_port.as_bytes().get(close + 1) != Some(&b':') {
                return Err(MatchPatternError::InvalidHost(host_and_port.to_owned()));
            }
            Some(close + 1)
        } else {
            None
        }
    } else {
        host_and_port.find(':')
    };

    let port = match port_separator {
        Some(separator) => parse_port(&host_and_port[separator + 1..], port_allowed)?,
        None => Port::Any,
    };
    let host_piece = &host_and_port[..port_separator.unwrap_or(host_and_port.len())];
    if host_piece.is_empty() {
        return Err(MatchPatternError::EmptyHost);
    }
    let (host_piece, match_subdomains) = if host_piece == "*" {
        ("", true)
    } else if let Some(rest) = host_piece.strip_prefix("*.") {
        if rest.is_empty() {
            return Err(MatchPatternError::EmptyHost);
        }
        (rest, true)
    } else {
        (host_piece, false)
    };
    if host_piece.contains('*') {
        return Err(MatchPatternError::InvalidHostWildcard(
            host_piece.to_owned(),
        ));
    }
    if host_piece.is_empty() {
        return Ok((None, match_subdomains, port));
    }
    let canonical = host_piece.trim_end_matches('.');
    if canonical.is_empty() {
        return Err(MatchPatternError::EmptyHost);
    }
    let host = Host::parse(canonical)
        .map_err(|_| MatchPatternError::InvalidHost(host_piece.to_owned()))?;
    Ok((Some(host.to_string()), match_subdomains, port))
}

fn parse_port(port: &str, allowed: bool) -> Result<Port, MatchPatternError> {
    if port == "*" {
        return Ok(Port::Any);
    }
    if !allowed {
        return Err(MatchPatternError::InvalidPort(port.to_owned()));
    }
    port.parse::<u16>()
        .map(Port::Exact)
        .map_err(|_| MatchPatternError::InvalidPort(port.to_owned()))
}

// https://source.chromium.org/chromium/chromium/src/+/main:extensions/common/url_pattern.cc — SetPath escapes the path before glob matching.
fn escape_path(path: &str) -> String {
    let mut escaped = String::with_capacity(path.len());
    for character in path.chars() {
        match character {
            '\\' => escaped.push_str("\\\\"),
            '?' => escaped.push_str("\\?"),
            other => escaped.push(other),
        }
    }
    escaped
}

fn percent_decode(value: &str) -> Option<String> {
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            let high = hex_value(bytes[index + 1]);
            let low = hex_value(bytes[index + 2]);
            if let (Some(high), Some(low)) = (high, low) {
                decoded.push(high << 4 | low);
                index += 3;
                continue;
            }
        }
        decoded.push(bytes[index]);
        index += 1;
    }
    String::from_utf8(decoded).ok()
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

// https://source.chromium.org/chromium/chromium/src/+/main:base/strings/pattern.cc
fn compile_glob(pattern: &str) -> Vec<Glob> {
    let mut globs = Vec::with_capacity(pattern.len());
    let mut characters = pattern.chars();
    while let Some(character) = characters.next() {
        match character {
            '*' => globs.push(Glob::Star),
            '?' => globs.push(Glob::Any),
            '\\' => match characters.next() {
                Some(escaped) => globs.push(Glob::Literal(escaped)),
                None => globs.push(Glob::Literal('\\')),
            },
            other => globs.push(Glob::Literal(other)),
        }
    }
    globs
}

// https://source.chromium.org/chromium/chromium/src/+/main:base/strings/pattern.cc
fn match_glob(pattern: &[Glob], text: &[char]) -> bool {
    let mut pattern_index = 0;
    let mut text_index = 0;
    let mut star: Option<usize> = None;
    let mut star_text = 0;
    while text_index < text.len() {
        let step = match pattern.get(pattern_index) {
            Some(Glob::Star) => {
                star = Some(pattern_index + 1);
                star_text = text_index;
                pattern_index += 1;
                continue;
            }
            Some(Glob::Any) => true,
            Some(Glob::Literal(character)) => *character == text[text_index],
            None => false,
        };
        if step {
            pattern_index += 1;
            text_index += 1;
            continue;
        }
        let Some(after_star) = star else {
            return false;
        };
        star_text += 1;
        if star_text > text.len() {
            return false;
        }
        text_index = star_text;
        pattern_index = after_star;
    }
    while pattern.get(pattern_index) == Some(&Glob::Star) {
        pattern_index += 1;
    }
    pattern_index == pattern.len()
}

#[cfg(test)]
mod tests {
    use super::MatchPattern;
    use url::Url;

    fn url(value: &str) -> Url {
        Url::parse(value).expect("url")
    }

    fn matches(pattern: &str, value: &str) -> bool {
        MatchPattern::parse(pattern)
            .expect("pattern")
            .matches(&url(value))
    }

    fn contains(outer: &str, inner: &str) -> bool {
        MatchPattern::parse(outer)
            .expect("outer pattern")
            .contains(&MatchPattern::parse(inner).expect("inner pattern"))
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/common/url_pattern_unittest.cc — the Contains cases
    #[test]
    fn a_pattern_contains_the_patterns_it_covers() {
        assert!(contains("<all_urls>", "*://*.site.test/*"));
        assert!(contains("<all_urls>", "file:///tmp/*"));
        assert!(contains("*://*/*", "https://a.test/*"));
        assert!(contains("*://*/*", "*://*.site.test/*"));
        assert!(!contains("*://*/*", "file:///tmp/*"));
        assert!(contains("https://*.a.test/*", "https://b.a.test/x/*"));
        assert!(contains("https://*.a.test/*", "https://a.test/*"));
        assert!(!contains("https://a.test/*", "https://*.a.test/*"));
        assert!(!contains("https://a.test/x/*", "https://a.test/*"));
        assert!(!contains("https://a.test:8080/*", "https://a.test/*"));
        assert!(contains("https://a.test/*", "https://a.test:8080/*"));
        assert!(!contains("https://*.site.test/*", "*://*.site.test/*"));
    }

    #[test]
    fn wildcard_scheme_matches_http_and_https_only() {
        assert!(matches("http://*/*", "http://example.com/"));
        assert!(!matches("http://*/*", "https://example.com/"));
        assert!(matches("*://*/*", "https://example.com/"));
        assert!(!matches("*://*/*", "file:///tmp/a"));
    }

    #[test]
    fn host_wildcard_matches_the_apex_and_subdomains() {
        assert!(matches("https://*.example.com/*", "https://example.com/"));
        assert!(matches(
            "https://*.example.com/*",
            "https://a.b.example.com/"
        ));
        assert!(!matches(
            "https://*.example.com/*",
            "https://notexample.com/"
        ));
        assert!(!matches("https://example.com/*", "https://a.example.com/"));
    }

    #[test]
    fn all_urls_matches_any_valid_extension_scheme() {
        let pattern = MatchPattern::parse("<all_urls>").expect("pattern");
        assert!(pattern.matches(&url("https://example.com/x")));
        assert!(pattern.matches(&url("file:///tmp/x")));
        assert!(!pattern.matches(&url("blob:https://example.com/id")));
        assert!(pattern.matches(&url("chrome-extension://abc/popup.html")));
    }

    #[test]
    fn a_content_script_pattern_matches_only_user_script_schemes() {
        let pattern = MatchPattern::parse_content_script("<all_urls>").expect("pattern");
        assert!(pattern.matches(&url("https://example.com/x")));
        assert!(pattern.matches(&url("file:///tmp/x")));
        assert!(!pattern.matches(&url("chrome-extension://abc/popup.html")));
        assert!(!pattern.matches(&url("chrome://settings/")));
        assert!(!pattern.matches(&url("ws://example.com/")));
        let host = MatchPattern::parse("<all_urls>").expect("pattern");
        assert!(host.contains(&pattern));
        assert!(!pattern.contains(&host));
    }

    #[test]
    fn path_glob_covers_the_query_and_percent_encoding() {
        assert!(matches(
            "https://example.com/a*b",
            "https://example.com/axxb"
        ));
        assert!(matches(
            "https://example.com/a*c",
            "https://example.com/a%63"
        ));
        assert!(matches(
            "https://example.com/*",
            "https://example.com/x?q=1"
        ));
        assert!(!matches("https://example.com/a", "https://example.com/a/b"));
    }

    #[test]
    fn explicit_port_must_equal_the_effective_port() {
        assert!(matches("https://example.com:443/*", "https://example.com/"));
        assert!(!matches(
            "https://example.com:8443/*",
            "https://example.com/"
        ));
        assert!(matches(
            "https://example.com:8443/*",
            "https://example.com:8443/"
        ));
    }

    #[test]
    fn parse_reports_the_typed_error_for_each_malformed_shape() {
        use crate::error::MatchPatternError;
        assert_eq!(
            MatchPattern::parse("http://*").expect_err("no path"),
            MatchPatternError::EmptyPath
        );
        assert_eq!(
            MatchPattern::parse("foo://*/*").expect_err("scheme"),
            MatchPatternError::InvalidScheme("foo".to_owned())
        );
        assert_eq!(
            MatchPattern::parse("http://*foo/bar").expect_err("host wildcard"),
            MatchPatternError::InvalidHostWildcard("*foo".to_owned())
        );
        assert_eq!(
            MatchPattern::parse("http:/bar").expect_err("separator"),
            MatchPatternError::WrongSchemeSeparator("http".to_owned())
        );
        assert_eq!(
            MatchPattern::parse("https://example.com:notaport/*").expect_err("port"),
            MatchPatternError::InvalidPort("notaport".to_owned())
        );
    }

    // https://developer.chrome.com/docs/extensions/reference/api/tabs#method-query
    #[test]
    fn extension_page_patterns_use_the_standard_separator() {
        assert!(matches(
            "chrome-extension://abcdefghijklmnopabcdefghijklmnop/report.html",
            "chrome-extension://abcdefghijklmnopabcdefghijklmnop/report.html"
        ));
        assert!(!matches(
            "chrome-extension://abcdefghijklmnopabcdefghijklmnop/report.html",
            "chrome-extension://ponmlkjihgfedcbaponmlkjihgfedcba/report.html"
        ));
        assert!(matches("chrome://*/*", "chrome://settings/"));
        assert_eq!(
            MatchPattern::parse("chrome-extension:abcdefghijklmnopabcdefghijklmnop/x")
                .expect_err("separator"),
            crate::error::MatchPatternError::WrongSchemeSeparator("chrome-extension".to_owned())
        );
    }

    #[test]
    fn file_patterns_ignore_the_host() {
        assert!(matches("file:///*", "file:///tmp/x"));
        assert!(matches("file://*", "file:///tmp/x"));
    }
}
