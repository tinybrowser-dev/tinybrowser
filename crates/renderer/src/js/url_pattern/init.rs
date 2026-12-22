use url::Url;

use super::canonicalize::{self, Encoding};
use super::component::escape_pattern;
use super::{
    COMPONENTS, HASH, HOSTNAME, PASSWORD, PATHNAME, PORT, PROTOCOL, PatternError, PatternResult,
    SEARCH, USERNAME,
};

// https://urlpattern.spec.whatwg.org/#dictdef-urlpatterninit
#[derive(Default)]
pub(super) struct UrlPatternInit {
    pub(super) components: [Option<String>; COMPONENTS],
    pub(super) base_url: Option<String>,
}

impl UrlPatternInit {
    fn contains_none(&self, components: &[usize]) -> bool {
        components
            .iter()
            .all(|component| self.components[*component].is_none())
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Pattern,
    Url,
}

// https://url.spec.whatwg.org/#special-scheme
pub(super) fn special_scheme_default_port(scheme: &str) -> Option<&'static str> {
    match scheme {
        "ftp" => Some("21"),
        "http" | "ws" => Some("80"),
        "https" | "wss" => Some("443"),
        _ => None,
    }
}

// https://url.spec.whatwg.org/#special-scheme
fn is_special_scheme(scheme: &str) -> bool {
    scheme == "file" || special_scheme_default_port(scheme).is_some()
}

// https://urlpattern.spec.whatwg.org/#process-a-urlpatterninit
pub(super) fn process(
    init: &UrlPatternInit,
    kind: Kind,
    mut result: [Option<String>; COMPONENTS],
) -> PatternResult<[Option<String>; COMPONENTS]> {
    let base_url = init
        .base_url
        .as_ref()
        .map(|base_url| {
            Url::parse(base_url)
                .map_err(|_| PatternError::invalid(format!("Invalid base URL: '{base_url}'")))
        })
        .transpose()?;
    if let Some(base_url) = &base_url {
        inherit(init, kind, base_url, &mut result);
    }
    if let Some(protocol) = &init.components[PROTOCOL] {
        let stripped = protocol.strip_suffix(':').unwrap_or(protocol);
        result[PROTOCOL] = Some(process_component(stripped, kind, Encoding::Protocol)?);
    }
    for (component, encoding) in [
        (USERNAME, Encoding::Username),
        (PASSWORD, Encoding::Password),
        (HOSTNAME, Encoding::Hostname),
    ] {
        if let Some(value) = &init.components[component] {
            result[component] = Some(process_component(value, kind, encoding)?);
        }
    }
    let protocol = result[PROTOCOL].clone().unwrap_or_default();
    if let Some(port) = &init.components[PORT] {
        // https://urlpattern.spec.whatwg.org/#process-port-for-init
        result[PORT] = Some(match kind {
            Kind::Pattern => port.clone(),
            Kind::Url => canonicalize::port(port, &protocol)?,
        });
    }
    if let Some(pathname) = &init.components[PATHNAME] {
        let mut pathname = pathname.clone();
        if let Some(base_url) = &base_url
            && !base_url.cannot_be_a_base()
            && !is_absolute_pathname(&pathname, kind)
        {
            let base_path = process_base_url_string(base_url.path(), kind);
            if let Some((directory, _)) = base_path.rsplit_once('/') {
                pathname = format!("{directory}/{pathname}");
            }
        }
        // https://urlpattern.spec.whatwg.org/#process-pathname-for-init
        let encoding = if protocol.is_empty() || is_special_scheme(&protocol) {
            Encoding::Pathname
        } else {
            Encoding::OpaquePathname
        };
        result[PATHNAME] = Some(process_component(&pathname, kind, encoding)?);
    }
    if let Some(search) = &init.components[SEARCH] {
        let stripped = search.strip_prefix('?').unwrap_or(search);
        result[SEARCH] = Some(process_component(stripped, kind, Encoding::Search)?);
    }
    if let Some(hash) = &init.components[HASH] {
        let stripped = hash.strip_prefix('#').unwrap_or(hash);
        result[HASH] = Some(process_component(stripped, kind, Encoding::Hash)?);
    }
    Ok(result)
}

// https://urlpattern.spec.whatwg.org/#process-a-urlpatterninit
fn inherit(
    init: &UrlPatternInit,
    kind: Kind,
    base_url: &Url,
    result: &mut [Option<String>; COMPONENTS],
) {
    let inherited = |value: &str| Some(process_base_url_string(value, kind));
    if init.contains_none(&[PROTOCOL]) {
        result[PROTOCOL] = inherited(base_url.scheme());
    }
    if kind != Kind::Pattern && init.contains_none(&[PROTOCOL, HOSTNAME, PORT, USERNAME]) {
        result[USERNAME] = inherited(base_url.username());
    }
    if kind != Kind::Pattern && init.contains_none(&[PROTOCOL, HOSTNAME, PORT, USERNAME, PASSWORD])
    {
        result[PASSWORD] = inherited(base_url.password().unwrap_or_default());
    }
    if init.contains_none(&[PROTOCOL, HOSTNAME]) {
        result[HOSTNAME] = inherited(base_url.host_str().unwrap_or_default());
    }
    if init.contains_none(&[PROTOCOL, HOSTNAME, PORT]) {
        let port = base_url.port().map(|port| port.to_string());
        result[PORT] = Some(port.unwrap_or_default());
    }
    if init.contains_none(&[PROTOCOL, HOSTNAME, PORT, PATHNAME]) {
        result[PATHNAME] = inherited(base_url.path());
    }
    if init.contains_none(&[PROTOCOL, HOSTNAME, PORT, PATHNAME, SEARCH]) {
        result[SEARCH] = inherited(base_url.query().unwrap_or_default());
    }
    if init.contains_none(&[PROTOCOL, HOSTNAME, PORT, PATHNAME, SEARCH, HASH]) {
        result[HASH] = inherited(base_url.fragment().unwrap_or_default());
    }
}

fn process_component(value: &str, kind: Kind, encoding: Encoding) -> PatternResult<String> {
    match kind {
        Kind::Pattern => Ok(value.to_owned()),
        Kind::Url => encoding.encode(value),
    }
}

// https://urlpattern.spec.whatwg.org/#process-a-base-url-string
fn process_base_url_string(input: &str, kind: Kind) -> String {
    match kind {
        Kind::Pattern => escape_pattern(input),
        Kind::Url => input.to_owned(),
    }
}

// https://urlpattern.spec.whatwg.org/#is-an-absolute-pathname
fn is_absolute_pathname(input: &str, kind: Kind) -> bool {
    input.starts_with('/')
        || (kind == Kind::Pattern && (input.starts_with("\\/") || input.starts_with("{/")))
}
