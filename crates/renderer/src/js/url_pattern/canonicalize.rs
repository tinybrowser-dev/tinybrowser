use percent_encoding::{CONTROLS, utf8_percent_encode};
use url::{Url, quirks};

use super::init::special_scheme_default_port;
use super::{PatternError, PatternResult};
use crate::js::url_parts::strip_ascii_tab_newline;

// https://urlpattern.spec.whatwg.org/#encoding-callback
#[derive(Clone, Copy)]
pub(super) enum Encoding {
    Protocol,
    Username,
    Password,
    Hostname,
    Ipv6Hostname,
    Port,
    Pathname,
    OpaquePathname,
    Search,
    Hash,
}

impl Encoding {
    pub(super) fn encode(self, value: &str) -> PatternResult<String> {
        if value.is_empty() {
            return Ok(String::new());
        }
        match self {
            Self::Protocol => protocol(value),
            Self::Username => username(value),
            Self::Password => password(value),
            Self::Hostname => hostname(value),
            Self::Ipv6Hostname => ipv6_hostname(value),
            Self::Port => port(value, ""),
            Self::Pathname => Ok(pathname(value)),
            Self::OpaquePathname => Ok(opaque_pathname(value)),
            Self::Search => Ok(search(value)),
            Self::Hash => Ok(hash(value)),
        }
    }
}

// https://urlpattern.spec.whatwg.org/#create-a-dummy-url
fn dummy_url() -> Url {
    Url::parse("https://dummy.invalid/").expect("the dummy URL is valid")
}

fn invalid(component: &str, value: &str) -> PatternError {
    PatternError::invalid(format!("Invalid {component}: '{value}'"))
}

// https://urlpattern.spec.whatwg.org/#canonicalize-a-protocol
fn protocol(value: &str) -> PatternResult<String> {
    Url::parse(&format!("{value}://dummy.invalid/"))
        .map(|url| url.scheme().to_owned())
        .map_err(|_| invalid("protocol", value))
}

// https://urlpattern.spec.whatwg.org/#canonicalize-a-username
fn username(value: &str) -> PatternResult<String> {
    let mut url = dummy_url();
    quirks::set_username(&mut url, value).map_err(|()| invalid("username", value))?;
    Ok(url.username().to_owned())
}

// https://urlpattern.spec.whatwg.org/#canonicalize-a-password
fn password(value: &str) -> PatternResult<String> {
    let mut url = dummy_url();
    quirks::set_password(&mut url, value).map_err(|()| invalid("password", value))?;
    Ok(url.password().unwrap_or_default().to_owned())
}

// https://urlpattern.spec.whatwg.org/#canonicalize-a-hostname
fn hostname(value: &str) -> PatternResult<String> {
    let mut url = dummy_url();
    quirks::set_hostname(&mut url, &strip_ascii_tab_newline(value))
        .map_err(|()| invalid("hostname", value))?;
    Ok(url.host_str().unwrap_or_default().to_owned())
}

// https://urlpattern.spec.whatwg.org/#canonicalize-an-ipv6-hostname
fn ipv6_hostname(value: &str) -> PatternResult<String> {
    if value
        .chars()
        .all(|code_point| code_point.is_ascii_hexdigit() || matches!(code_point, '[' | ']' | ':'))
    {
        return Ok(value.to_ascii_lowercase());
    }
    Err(invalid("hostname", value))
}

// https://urlpattern.spec.whatwg.org/#canonicalize-a-port
pub(super) fn port(value: &str, protocol: &str) -> PatternResult<String> {
    if value.is_empty() {
        return Ok(String::new());
    }
    // https://url.spec.whatwg.org/#port-state
    let digits: String = strip_ascii_tab_newline(value)
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    let port: u16 = digits.parse().map_err(|_| invalid("port", value))?;
    let port = port.to_string();
    if special_scheme_default_port(protocol) == Some(port.as_str()) {
        return Ok(String::new());
    }
    Ok(port)
}

// https://urlpattern.spec.whatwg.org/#canonicalize-a-pathname
pub(super) fn pathname(value: &str) -> String {
    let mut url = dummy_url();
    if value.starts_with('/') {
        url.set_path(value);
        return url.path().to_owned();
    }
    url.set_path(&format!("/-{value}"));
    url.path().get(2..).unwrap_or_default().to_owned()
}

// https://urlpattern.spec.whatwg.org/#canonicalize-an-opaque-pathname
// https://url.spec.whatwg.org/#cannot-be-a-base-url-path-state
pub(super) fn opaque_pathname(value: &str) -> String {
    let value = strip_ascii_tab_newline(value);
    let path = value.split(['?', '#']).next().unwrap_or_default();
    let terminated = path.len() < value.len();
    match path.strip_suffix(' ') {
        Some(path) if terminated => format!("{}%20", utf8_percent_encode(path, CONTROLS)),
        _ => utf8_percent_encode(path, CONTROLS).to_string(),
    }
}

// https://urlpattern.spec.whatwg.org/#canonicalize-a-search
fn search(value: &str) -> String {
    let mut url = dummy_url();
    url.set_query(Some(value));
    url.query().unwrap_or_default().to_owned()
}

// https://urlpattern.spec.whatwg.org/#canonicalize-a-hash
fn hash(value: &str) -> String {
    let mut url = dummy_url();
    url.set_fragment(Some(value));
    url.fragment().unwrap_or_default().to_owned()
}
