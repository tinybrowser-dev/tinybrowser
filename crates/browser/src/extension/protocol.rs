use ::extensions::{ExtensionId, ExtensionPackage, Manifest};
use url::Url;

// https://source.chromium.org/chromium/chromium/src/+/main:extensions/common/constants.h — kExtensionScheme
pub(crate) const EXTENSION_SCHEME: &str = "chrome-extension";

// https://source.chromium.org/chromium/chromium/src/+/main:extensions/common/manifest_handlers/csp_info.cc — kDefaultMV3CSP
const DEFAULT_EXTENSION_PAGES_CSP: &str = "script-src 'self';";

// https://source.chromium.org/chromium/chromium/src/+/main:extensions/common/manifest_handlers/csp_info.cc — kMinimumMV3CSP, sent next to the extension pages policy so the two policies intersect
const MINIMUM_MV3_CSP: &str =
    "script-src 'self' 'wasm-unsafe-eval' 'inline-speculation-rules'; object-src 'self';";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ExtensionUrl {
    pub(crate) id: ExtensionId,
    // https://source.chromium.org/chromium/chromium/src/+/main:url/gurl.cc — path() is the unescaped path, so lookups compare against decoded package paths
    pub(crate) path: String,
}

// https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/extension_protocols.cc — the host names the extension and nothing else may vary
#[must_use]
pub(crate) fn parse_extension_url(url: &Url) -> Option<ExtensionUrl> {
    if url.scheme() != EXTENSION_SCHEME
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
    {
        return None;
    }
    let id = ExtensionId::parse(url.host_str()?).ok()?;
    let path = percent_decode(url.path())?;
    Some(ExtensionUrl { id, path })
}

// https://url.spec.whatwg.org/#percent-decode
fn percent_decode(value: &str) -> Option<String> {
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let high = hex_value(bytes.get(index + 1).copied()?)?;
            let low = hex_value(bytes.get(index + 2).copied()?)?;
            decoded.push(high << 4 | low);
            index += 3;
        } else {
            decoded.push(bytes[index]);
            index += 1;
        }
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

// https://developer.chrome.com/docs/extensions/reference/manifest/web-accessible-resources — a page outside the extension reads only resources an entry lists for its origin
#[must_use]
pub(crate) fn resource_is_web_accessible(
    manifest: &Manifest,
    id: ExtensionId,
    path: &str,
    requester: &url::Origin,
) -> bool {
    if !requester.is_tuple() {
        return false;
    }
    let initiator_url = net::origin_url(requester);
    for entry in &manifest.web_accessible_resources {
        if !entry
            .resources
            .iter()
            .any(|pattern| path_matches(pattern, path))
        {
            continue;
        }
        if initiator_url
            .as_ref()
            .is_some_and(|url| entry.matches.iter().any(|pattern| pattern.matches(url)))
        {
            return true;
        }
        // https://source.chromium.org/chromium/chromium/src/+/main:extensions/common/manifest_handlers/web_accessible_resources_info.cc — another extension loads the resource when it is the extension itself or listed in extension_ids
        if extension_id_of_origin(requester).is_some_and(|requester_id| {
            requester_id == id || entry.extension_ids.contains(&requester_id)
        }) {
            return true;
        }
    }
    false
}

// https://source.chromium.org/chromium/chromium/src/+/main:extensions/common/extension_urls.cc
#[must_use]
pub(crate) fn extension_id_of_origin(origin: &url::Origin) -> Option<ExtensionId> {
    let url::Origin::Tuple(scheme, url::Host::Domain(host), _) = origin else {
        return None;
    };
    if scheme != EXTENSION_SCHEME {
        return None;
    }
    ExtensionId::parse(host).ok()
}

// https://source.chromium.org/chromium/chromium/src/+/main:extensions/common/url_pattern.cc — a pattern glob crosses '/', so "*" spans path separators
fn path_matches(pattern: &str, path: &str) -> bool {
    let pattern = pattern.trim_start_matches('/');
    let path = path.trim_start_matches('/');
    let pattern: Vec<char> = pattern.chars().collect();
    let path: Vec<char> = path.chars().collect();
    let mut pattern_index = 0;
    let mut path_index = 0;
    let mut star = None;
    let mut star_path = 0;
    while path_index < path.len() {
        match pattern.get(pattern_index) {
            Some('*') => {
                star = Some(pattern_index + 1);
                star_path = path_index;
                pattern_index += 1;
                continue;
            }
            Some(character) if *character == path[path_index] => {
                pattern_index += 1;
                path_index += 1;
                continue;
            }
            _ => {}
        }
        let Some(after_star) = star else {
            return false;
        };
        star_path += 1;
        path_index = star_path;
        pattern_index = after_star;
    }
    pattern[pattern_index..]
        .iter()
        .all(|character| *character == '*')
}

// https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/extension_protocols.cc — AddMimeTypeHeaders maps the file extension and falls back to application/octet-stream
#[must_use]
pub(crate) fn content_type_for_path(path: &str) -> &'static str {
    let extension = path
        .rsplit('/')
        .next()
        .and_then(|name| name.rsplit_once('.'))
        .map(|(_, extension)| extension.to_ascii_lowercase());
    let Some(extension) = extension else {
        return "application/octet-stream";
    };
    match extension.as_str() {
        "html" | "htm" => "text/html",
        "js" | "mjs" => "text/javascript",
        "css" => "text/css",
        "json" | "map" => "application/json",
        "txt" => "text/plain",
        "xml" => "text/xml",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "bmp" => "image/bmp",
        "ico" => "image/x-icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "wasm" => "application/wasm",
        "pdf" => "application/pdf",
        "mp3" => "audio/mpeg",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "ogg" => "audio/ogg",
        _ => "application/octet-stream",
    }
}

// https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/extension_protocols.cc — BuildHttpHeaders sends the extension pages policy on every resource
#[must_use]
pub(crate) fn resource_headers(
    package: &ExtensionPackage,
    path: &str,
    cross_origin_web_access: bool,
) -> Vec<(String, String)> {
    let extension_pages = package
        .manifest()
        .content_security_policy
        .as_ref()
        .and_then(|policy| policy.extension_pages.as_deref())
        .unwrap_or(DEFAULT_EXTENSION_PAGES_CSP);
    let mut headers = vec![
        (
            "content-type".to_owned(),
            content_type_for_path(path).to_owned(),
        ),
        (
            "content-security-policy".to_owned(),
            extension_pages.to_owned(),
        ),
        (
            "content-security-policy".to_owned(),
            MINIMUM_MV3_CSP.to_owned(),
        ),
    ];
    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/extension_protocols.cc — a web-accessible resource answered outside its extension carries the CORS grant
    if cross_origin_web_access {
        headers.push(("access-control-allow-origin".to_owned(), "*".to_owned()));
        headers.push((
            "cross-origin-resource-policy".to_owned(),
            "cross-origin".to_owned(),
        ));
    }
    headers
}

#[cfg(test)]
mod tests {
    use super::{
        content_type_for_path, parse_extension_url, path_matches, percent_decode,
        resource_is_web_accessible,
    };
    use ::extensions::{ExtensionId, Manifest};
    use url::Url;

    fn id() -> ExtensionId {
        ExtensionId::parse("abcdefghijklmnopabcdefghijklmnop").expect("id")
    }

    fn origin(spec: &str) -> url::Origin {
        web_origin::from_url(&Url::parse(spec).expect("url"))
    }

    fn manifest(web_accessible: &str) -> Manifest {
        Manifest::parse(
            format!(r#"{{"manifest_version": 3, "name": "x", "version": "1.0"{web_accessible}}}"#)
                .as_bytes(),
        )
        .expect("manifest")
    }

    #[test]
    fn extension_urls_need_the_scheme_the_id_and_nothing_else() {
        let parsed = parse_extension_url(
            &Url::parse("chrome-extension://abcdefghijklmnopabcdefghijklmnop/page.html")
                .expect("url"),
        )
        .expect("extension url");
        assert_eq!(parsed.id, id());
        assert_eq!(parsed.path, "/page.html");

        for rejected in [
            "chrome-extension://abcdefghijklmnopabcdefghijklmnoq/page.html",
            "chrome-extension://abcdefghijklmnopabcdefghijklmnop:8080/page.html",
            "chrome-extension://user@abcdefghijklmnopabcdefghijklmnop/page.html",
            "https://abcdefghijklmnopabcdefghijklmnop/page.html",
        ] {
            assert!(
                parse_extension_url(&Url::parse(rejected).expect("url")).is_none(),
                "{rejected}"
            );
        }
    }

    #[test]
    fn the_path_is_percent_decoded_before_the_lookup() {
        let parsed = parse_extension_url(
            &Url::parse("chrome-extension://abcdefghijklmnopabcdefghijklmnop/a%20b/c.js")
                .expect("url"),
        )
        .expect("extension url");
        assert_eq!(parsed.path, "/a b/c.js");
        assert_eq!(percent_decode("%zz"), None);
        assert_eq!(percent_decode("%4"), None);
        assert_eq!(percent_decode("%ff"), None);
    }

    #[test]
    fn wildcard_patterns_span_path_separators() {
        assert!(path_matches("images/*", "/images/a/b.png"));
        assert!(path_matches("/images/*.png", "images/a.png"));
        assert!(path_matches("*", "/anything"));
        assert!(path_matches("a/*/c", "a/b/c"));
        assert!(!path_matches("images/*.png", "/scripts/a.png"));
        assert!(!path_matches("images/a.png", "/images/a.png.bak"));
    }

    #[test]
    fn a_web_page_reaches_only_listed_resources_for_its_origin() {
        let manifest = manifest(
            r#", "web_accessible_resources": [{"resources": ["images/*"], "matches": ["https://a.test/*"]}]"#,
        );
        let allowed = origin("https://a.test/");
        let other = origin("https://b.test/");
        assert!(resource_is_web_accessible(
            &manifest,
            id(),
            "/images/a.png",
            &allowed
        ));
        assert!(!resource_is_web_accessible(
            &manifest,
            id(),
            "/images/a.png",
            &other
        ));
        assert!(!resource_is_web_accessible(
            &manifest,
            id(),
            "/scripts/a.js",
            &allowed
        ));
        assert!(!resource_is_web_accessible(
            &manifest,
            id(),
            "/images/a.png",
            &url::Origin::new_opaque()
        ));
    }

    #[test]
    fn extension_ids_scope_the_entry_to_named_extensions() {
        let manifest = manifest(
            r#", "web_accessible_resources": [{"resources": ["shared.js"], "extension_ids": ["abcdefghijklmnopabcdefghijklmnop"]}]"#,
        );
        let consumer = origin("chrome-extension://abcdefghijklmnopabcdefghijklmnop/page.html");
        let stranger = origin("chrome-extension://ponmlkjihgfedcbaponmlkjihgfedcba/page.html");
        assert!(resource_is_web_accessible(
            &manifest,
            id(),
            "/shared.js",
            &consumer
        ));
        assert!(!resource_is_web_accessible(
            &manifest,
            id(),
            "/shared.js",
            &stranger
        ));
    }

    #[test]
    fn a_resource_listed_for_every_page_is_reachable_from_any_tuple_origin() {
        let empty = manifest("");
        let manifest = manifest(
            r#", "web_accessible_resources": [{"resources": ["all.js"], "matches": ["*://*/*"]}]"#,
        );
        for allowed in ["https://a.test", "http://b.test:8080"] {
            assert!(
                resource_is_web_accessible(&manifest, id(), "/all.js", &origin(allowed)),
                "{allowed}"
            );
        }
        assert!(!resource_is_web_accessible(
            &empty,
            id(),
            "/all.js",
            &origin("https://a.test/")
        ));
    }

    #[test]
    fn mime_types_follow_the_file_extension() {
        assert_eq!(content_type_for_path("/page.html"), "text/html");
        assert_eq!(content_type_for_path("/dir/page.HTML"), "text/html");
        assert_eq!(content_type_for_path("/a.js"), "text/javascript");
        assert_eq!(content_type_for_path("/a.css"), "text/css");
        assert_eq!(content_type_for_path("/a.png"), "image/png");
        assert_eq!(content_type_for_path("/a.woff2"), "font/woff2");
        assert_eq!(
            content_type_for_path("/LICENSE"),
            "application/octet-stream"
        );
        assert_eq!(
            content_type_for_path("/a.unknown"),
            "application/octet-stream"
        );
    }
}
