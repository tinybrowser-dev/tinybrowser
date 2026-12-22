// https://html.spec.whatwg.org/multipage/links.html#url-decomposition-idl-attributes

use rquickjs::{Ctx, Result, Value};

use std::borrow::Cow;
use std::fmt::Write as _;

use encoding_rs::{EncoderResult, Encoding};
use url::quirks;

const PROTOCOL: u32 = 0;
const USERNAME: u32 = 1;
const PASSWORD: u32 = 2;
const HOST: u32 = 3;
const HOSTNAME: u32 = 4;
const PORT: u32 = 5;
const PATHNAME: u32 = 6;
const SEARCH: u32 = 7;
const HASH: u32 = 8;

pub(super) fn install(ctx: &Ctx<'_>) -> Result<()> {
    let bridge = super::bridge::object(ctx)?;
    crate::js::host_fn::register_host_fns!(
        bridge,
        ctx,
        [
            ("__tbUrlParts", 2, wrap_url_parts),
            ("__tbUrlSetPart", 4, wrap_url_set_part),
            ("__tbElementUrlParts", 2, wrap_element_url_parts),
            ("__tbElementUrlSetPart", 4, wrap_element_url_set_part),
            ("__tbParseParams", 1, wrap_url_parse_params),
            ("__tbSerializeParams", 1, wrap_url_serialize_params),
        ],
    );
    Ok(())
}

// https://url.spec.whatwg.org/#concept-url-parser
fn url_parts(spec: String, base: String) -> Option<Vec<String>> {
    parts(&spec, &base, encoding_rs::UTF_8)
}

// https://url.spec.whatwg.org/#concept-url-parser
fn url_set_part(spec: String, base: String, part: u32, value: String) -> Option<String> {
    set_part(&spec, &base, part, &value, encoding_rs::UTF_8)
}

// https://html.spec.whatwg.org/multipage/urls-and-fetching.html#resolving-urls
fn element_url_parts<'js>(ctx: Ctx<'js>, element: Value<'js>, spec: String) -> Option<Vec<String>> {
    let (base, encoding) = element_document_url(&ctx, &element)?;
    parts(&spec, &base, encoding)
}

// https://html.spec.whatwg.org/multipage/urls-and-fetching.html#resolving-urls
fn element_url_set_part<'js>(
    ctx: Ctx<'js>,
    element: Value<'js>,
    spec: String,
    part: u32,
    value: String,
) -> Option<String> {
    let (base, encoding) = element_document_url(&ctx, &element)?;
    set_part(&spec, &base, part, &value, encoding)
}

// https://html.spec.whatwg.org/multipage/urls-and-fetching.html#resolving-urls
fn element_document_url<'js>(
    ctx: &Ctx<'js>,
    element: &Value<'js>,
) -> Option<(String, &'static Encoding)> {
    let id = crate::js::bindings::host_node_id(ctx, element)?;
    let world = crate::js::bindings::world(ctx).ok()?;
    let world = world.borrow();
    let encoding = world.document(id)?.character_set;
    Some((world.document_base_url_of(id), encoding))
}

fn url_parse_params(input: String) -> Vec<Vec<String>> {
    parse_params(&input)
}

fn url_serialize_params(pairs: Vec<Vec<String>>) -> String {
    serialize_params(&pairs)
}

crate::js::host_fn::host_fn!(wrap_url_parts = url_parts(spec: String, base: String) -> Option<Vec<String>>);
crate::js::host_fn::host_fn!(wrap_url_set_part = url_set_part(spec: String, base: String, part: u32, value: String) -> Option<String>);
crate::js::host_fn::host_fn!(wrap_element_url_parts = element_url_parts(ctx, element: Value<'js>, spec: String) -> Option<Vec<String>>);
crate::js::host_fn::host_fn!(wrap_element_url_set_part = element_url_set_part(ctx, element: Value<'js>, spec: String, part: u32, value: String) -> Option<String>);
crate::js::host_fn::host_fn!(wrap_url_parse_params = url_parse_params(input: String) -> Vec<Vec<String>>);
crate::js::host_fn::host_fn!(wrap_url_serialize_params = url_serialize_params(pairs: Vec<Vec<String>>) -> String);

// https://url.spec.whatwg.org/#concept-urlencoded-parser
fn parse_params(input: &str) -> Vec<Vec<String>> {
    url::form_urlencoded::parse(input.as_bytes())
        .into_owned()
        .map(|(name, value)| vec![name, value])
        .collect()
}

// https://url.spec.whatwg.org/#concept-urlencoded-serializer
fn serialize_params(pairs: &[Vec<String>]) -> String {
    let mut serializer = url::form_urlencoded::Serializer::new(String::new());
    serializer.extend_pairs(pairs.iter().filter_map(|pair| {
        let (name, rest) = pair.split_first()?;
        Some((name.as_str(), rest.first().map_or("", String::as_str)))
    }));
    serializer.finish()
}

fn parts(spec: &str, base: &str, encoding: &'static encoding_rs::Encoding) -> Option<Vec<String>> {
    let url = resolve(spec, base, encoding)?;
    Some(vec![
        format!("{}:", url.scheme()),
        url.username().to_owned(),
        url.password().unwrap_or_default().to_owned(),
        host(&url),
        url.host_str().unwrap_or_default().to_owned(),
        url.port().map_or_else(String::new, |port| port.to_string()),
        url.path().to_owned(),
        // https://url.spec.whatwg.org/#dom-url-search
        url.query()
            .filter(|query| !query.is_empty())
            .map_or_else(String::new, |query| format!("?{query}")),
        url.fragment()
            .filter(|fragment| !fragment.is_empty())
            .map_or_else(String::new, |fragment| format!("#{fragment}")),
        web_origin::serialize(&web_origin::from_url(&url)),
    ])
}

// https://url.spec.whatwg.org/#concept-basic-url-parser
fn set_part(
    spec: &str,
    base: &str,
    part: u32,
    value: &str,
    encoding: &'static encoding_rs::Encoding,
) -> Option<String> {
    let mut url = resolve(spec, base, encoding)?;
    // https://url.spec.whatwg.org/#concept-basic-url-parser
    let stripped = strip_ascii_tab_newline(value);
    let changed = match part {
        PROTOCOL => quirks::set_protocol(&mut url, &stripped).is_ok(),
        USERNAME => quirks::set_username(&mut url, value).is_ok(),
        PASSWORD => quirks::set_password(&mut url, value).is_ok(),
        HOST => set_host(&mut url, &stripped, true),
        HOSTNAME => set_host(&mut url, &stripped, false),
        PORT => {
            // https://url.spec.whatwg.org/#dom-url-port
            if !value.is_empty() && stripped.is_empty() {
                false
            } else {
                quirks::set_port(&mut url, &stripped).is_ok()
            }
        }
        PATHNAME => {
            quirks::set_pathname(&mut url, &stripped);
            true
        }
        SEARCH => {
            quirks::set_search(&mut url, &stripped);
            true
        }
        HASH => {
            quirks::set_hash(&mut url, &stripped);
            true
        }
        _ => false,
    };
    changed.then(|| url.to_string())
}

// https://url.spec.whatwg.org/#concept-host-setter
fn set_host(url: &mut url::Url, value: &str, with_port: bool) -> bool {
    if url.scheme() == "file" && with_port && value.contains(':') {
        return false;
    }
    let changed = if with_port {
        quirks::set_host(url, value)
    } else {
        quirks::set_hostname(url, value)
    };
    if changed.is_err() {
        return false;
    }
    if url.scheme() == "file" && url.host_str() == Some("localhost") {
        return quirks::set_host(url, "").is_ok();
    }
    true
}

// https://url.spec.whatwg.org/#concept-basic-url-parser
pub(super) fn strip_ascii_tab_newline(value: &str) -> Cow<'_, str> {
    if !value.contains(['\t', '\n', '\r']) {
        return Cow::Borrowed(value);
    }
    Cow::Owned(
        value
            .chars()
            .filter(|character| !matches!(character, '\t' | '\n' | '\r'))
            .collect(),
    )
}

// https://url.spec.whatwg.org/#concept-basic-url-parser
fn resolve(spec: &str, base: &str, encoding: &'static encoding_rs::Encoding) -> Option<url::Url> {
    url::Url::parse(base)
        .ok()
        .and_then(|base| encoding_parse_url(spec, &base, encoding))
        .or_else(|| url::Url::parse(spec).ok())
}

// https://url.spec.whatwg.org/#concept-url-parser
// https://html.spec.whatwg.org/multipage/urls-and-fetching.html#parse-a-url
pub(super) fn encoding_parse_url(
    href: &str,
    base: &url::Url,
    encoding: &'static encoding_rs::Encoding,
) -> Option<url::Url> {
    let mut url = base.join(href).ok()?;
    // https://url.spec.whatwg.org/#query-state
    if encoding == encoding_rs::UTF_8 || !matches!(url.scheme(), "ftp" | "file" | "http" | "https")
    {
        return Some(url);
    }
    let before_fragment = href.split('#').next().unwrap_or_default();
    let Some((_, raw)) = before_fragment.split_once('?') else {
        return Some(url);
    };
    // https://url.spec.whatwg.org/#string-percent-encode-after-encoding
    let mut encoder = encoding.new_encoder();
    let mut query = String::with_capacity(raw.len());
    let mut remaining = raw;
    let mut buffer = [0u8; 256];
    loop {
        let (result, read, written) =
            encoder.encode_from_utf8_without_replacement(remaining, &mut buffer, true);
        // https://url.spec.whatwg.org/#percent-encode
        query.push_str(
            &percent_encoding::percent_encode(
                &buffer[..written],
                &percent_encoding::AsciiSet::EMPTY,
            )
            .to_string(),
        );
        remaining = &remaining[read..];
        match result {
            EncoderResult::InputEmpty => break,
            EncoderResult::OutputFull => {}
            EncoderResult::Unmappable(ch) => {
                let _ = write!(query, "%26%23{}%3B", ch as u32);
            }
        }
    }
    url.set_query(Some(&query));
    Some(url)
}

// https://url.spec.whatwg.org/#concept-url-host
fn host(url: &url::Url) -> String {
    let mut host = match url.host() {
        Some(url::Host::Ipv6(address)) => format!("[{address}]"),
        _ => url.host_str().unwrap_or_default().to_owned(),
    };
    if let Some(port) = url.port() {
        host.push(':');
        host.push_str(&port.to_string());
    }
    host
}
