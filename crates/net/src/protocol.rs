use std::fmt;

use http::header::{HeaderName, HeaderValue};

// https://fetch.spec.whatwg.org/#concept-header-list-combine
// https://fetch.spec.whatwg.org/#example-header-value-get-decode-and-split
#[must_use]
pub fn combined_header<'a>(values: impl Iterator<Item = &'a str>) -> Option<String> {
    let values: Vec<&str> = values
        .map(|value| value.trim_matches([' ', '\t']))
        .collect();
    if values.is_empty() {
        None
    } else {
        Some(values.join(", "))
    }
}

// https://fetch.spec.whatwg.org/#concept-header-list-get
#[must_use]
pub fn combined_header_in(headers: &[(String, String)], name: &str) -> Option<String> {
    combined_header(
        headers
            .iter()
            .filter(|(header, _)| header.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str()),
    )
}

// https://fetch.spec.whatwg.org/#header-value-get-decode-and-split
// https://infra.spec.whatwg.org/#isomorphic-decode
#[must_use]
pub fn split_header_value(value: &str) -> Vec<String> {
    let mut values = Vec::new();
    let mut member = String::new();
    let mut characters = value.chars();
    while let Some(character) = characters.next() {
        match character {
            ',' => {
                values.push(member.trim_matches([' ', '\t']).to_owned());
                member.clear();
            }
            '"' => {
                member.push(character);
                collect_quoted_string(&mut characters, &mut member);
            }
            _ => member.push(character),
        }
    }
    values.push(member.trim_matches([' ', '\t']).to_owned());
    values
}

// https://fetch.spec.whatwg.org/#collect-an-http-quoted-string
fn collect_quoted_string(characters: &mut std::str::Chars<'_>, member: &mut String) {
    while let Some(character) = characters.next() {
        member.push(character);
        match character {
            '"' => return,
            '\\' => {
                if let Some(escaped) = characters.next() {
                    member.push(escaped);
                }
            }
            _ => {}
        }
    }
}

// https://webidl.spec.whatwg.org/#es-ByteString
// https://infra.spec.whatwg.org/#isomorphic-encode
#[must_use]
pub fn isomorphic_encode(value: &str) -> Option<Vec<u8>> {
    value
        .chars()
        .map(|character| u8::try_from(character).ok())
        .collect()
}

// https://infra.spec.whatwg.org/#isomorphic-decode
#[must_use]
pub fn isomorphic_decode(bytes: &[u8]) -> String {
    bytes.iter().map(|&byte| char::from(byte)).collect()
}

// https://fetch.spec.whatwg.org/#header-value-get-decode-and-split
#[must_use]
pub fn get_decode_split(headers: &HeaderMap, name: &str) -> Option<Vec<String>> {
    let mut combined = Vec::new();
    let mut found = false;
    for value in headers.get_all(name) {
        if found {
            combined.extend_from_slice(b", ");
        }
        combined.extend_from_slice(value);
        found = true;
    }
    found.then(|| split_header_value(&isomorphic_decode(&combined)))
}

// https://fetch.spec.whatwg.org/#header-value-get-decode-and-split
#[must_use]
pub fn get_decode_split_decoded(headers: &[(String, String)], name: &str) -> Option<Vec<String>> {
    combined_header_in(headers, name).map(|value| split_header_value(&value))
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum HeaderError {
    #[error("invalid header name: {0:?}")]
    InvalidName(Box<str>),
    #[error("invalid header value: {0:?}")]
    InvalidValue(Box<str>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum StoredHeaderValue {
    Typed(HeaderValue),
    Raw(Box<[u8]>),
}

impl StoredHeaderValue {
    fn as_bytes(&self) -> &[u8] {
        match self {
            Self::Typed(value) => value.as_bytes(),
            Self::Raw(bytes) => bytes,
        }
    }

    const fn as_typed(&self) -> Option<&HeaderValue> {
        match self {
            Self::Typed(value) => Some(value),
            Self::Raw(_) => None,
        }
    }
}

#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub struct HeaderMap {
    entries: Vec<(HeaderName, StoredHeaderValue)>,
}

impl HeaderMap {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    // https://httpwg.org/specs/rfc9110.html#field.names
    pub fn append(&mut self, name: &str, value: impl Into<Vec<u8>>) -> Result<(), HeaderError> {
        let name = HeaderName::from_bytes(name.as_bytes())
            .map_err(|_| HeaderError::InvalidName(name.into()))?;
        let value = value.into();
        let value = HeaderValue::from_bytes(&value).map_err(|_| {
            HeaderError::InvalidValue(String::from_utf8_lossy(&value).into_owned().into())
        })?;
        self.entries.push((name, StoredHeaderValue::Typed(value)));
        Ok(())
    }

    // https://fetch.spec.whatwg.org/#header-value — wire responses may contain obsolete bytes such as 0x0b, 0x0c, or bare 0x0d that http::HeaderValue rejects.
    pub fn append_response(
        &mut self,
        name: &str,
        value: impl Into<Vec<u8>>,
    ) -> Result<(), HeaderError> {
        let name = HeaderName::from_bytes(name.as_bytes())
            .map_err(|_| HeaderError::InvalidName(name.into()))?;
        let value = value.into();
        if value.contains(&0) || value.contains(&b'\n') {
            return Err(HeaderError::InvalidValue(
                String::from_utf8_lossy(&value).into_owned().into(),
            ));
        }
        let stored = match HeaderValue::from_bytes(&value) {
            Ok(typed) => StoredHeaderValue::Typed(typed),
            Err(_) => StoredHeaderValue::Raw(value.into_boxed_slice()),
        };
        self.entries.push((name, stored));
        Ok(())
    }

    // https://fetch.spec.whatwg.org/#concept-header-list-append
    pub(crate) fn append_header(&mut self, name: HeaderName, value: HeaderValue) {
        self.entries.push((name, StoredHeaderValue::Typed(value)));
    }

    // https://www.rfc-editor.org/rfc/rfc9111#section-3.2
    pub(crate) fn merge_from(&mut self, update: &Self, skip: &[&str]) {
        let updates: Vec<&(HeaderName, StoredHeaderValue)> = update
            .entries
            .iter()
            .filter(|(name, _)| !skip.contains(&name.as_str()))
            .collect();
        for (name, _) in &updates {
            self.remove(name.as_str());
        }
        for (name, value) in updates {
            self.entries.push((name.clone(), value.clone()));
        }
    }

    // https://fetch.spec.whatwg.org/#concept-header-list-set
    pub fn set(&mut self, name: HeaderName, value: HeaderValue) {
        let mut replacement = Some(StoredHeaderValue::Typed(value));
        self.entries.retain_mut(|(existing_name, existing_value)| {
            if existing_name != &name {
                return true;
            }
            match replacement.take() {
                Some(value) => {
                    *existing_name = name.clone();
                    *existing_value = value;
                    true
                }
                None => false,
            }
        });
        if let Some(value) = replacement {
            self.entries.push((name, value));
        }
    }

    pub fn remove(&mut self, name: &str) {
        self.entries
            .retain(|(field, _)| !field.as_str().eq_ignore_ascii_case(name));
    }

    #[must_use]
    pub fn get(&self, name: &str) -> Option<&[u8]> {
        self.get_all(name).next()
    }

    pub(crate) fn value(&self, name: &str) -> Option<&HeaderValue> {
        self.entries
            .iter()
            .find(|(field, _)| field.as_str().eq_ignore_ascii_case(name))
            .and_then(|(_, value)| value.as_typed())
    }

    pub fn get_all<'s>(&'s self, name: &str) -> impl Iterator<Item = &'s [u8]> {
        self.entries
            .iter()
            .filter(move |(field, _)| field.as_str().eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_bytes())
    }

    pub fn typed_iter(&self) -> impl Iterator<Item = (&HeaderName, &HeaderValue)> {
        self.entries
            .iter()
            .filter_map(|(name, value)| Some((name, value.as_typed()?)))
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &[u8])> {
        self.entries
            .iter()
            .map(|(name, value)| (name.as_str(), value.as_bytes()))
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/web_request/web_request_api_helpers.cc — ModifyRequestHeadersForAction joins an appended value to the header the request already carries
    pub fn apply_modifications(
        &mut self,
        modifications: &[crate::HeaderModification],
    ) -> Result<(), HeaderError> {
        for modification in modifications {
            let name = modification.name.as_str();
            match &modification.operation {
                crate::HeaderModificationOperation::Remove => self.remove(name),
                crate::HeaderModificationOperation::Set { value } => {
                    self.remove(name);
                    self.append(name, value.as_bytes())?;
                }
                crate::HeaderModificationOperation::Append { separator, value } => {
                    let joined = match self.get(name) {
                        Some(existing) => {
                            [existing, separator.as_bytes(), value.as_bytes()].concat()
                        }
                        None => value.as_bytes().to_vec(),
                    };
                    self.remove(name);
                    self.append(name, joined)?;
                }
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("invalid HTTP method: {0:?}")]
pub struct InvalidMethod(Box<str>);

// https://www.rfc-editor.org/rfc/rfc7617#section-2
#[must_use]
pub fn basic_authorization(username: &str, password: &str) -> String {
    use base64::Engine as _;
    format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(format!("{username}:{password}"))
    )
}

// https://www.rfc-editor.org/rfc/rfc9110#section-9
// https://fetch.spec.whatwg.org/#methods
#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Method(http::Method);

impl Method {
    pub const GET: Self = Self(http::Method::GET);
    pub const HEAD: Self = Self(http::Method::HEAD);
    pub const POST: Self = Self(http::Method::POST);
    pub const PUT: Self = Self(http::Method::PUT);
    pub const DELETE: Self = Self(http::Method::DELETE);
    pub const OPTIONS: Self = Self(http::Method::OPTIONS);
    pub const PATCH: Self = Self(http::Method::PATCH);

    // https://fetch.spec.whatwg.org/#methods
    pub fn parse(token: &str) -> Result<Self, InvalidMethod> {
        let standard = [
            Self::GET,
            Self::HEAD,
            Self::POST,
            Self::PUT,
            Self::DELETE,
            Self::OPTIONS,
        ]
        .into_iter()
        .find(|method| token.eq_ignore_ascii_case(method.as_str()));
        if let Some(method) = standard {
            return Ok(method);
        }
        http::Method::from_bytes(token.as_bytes())
            .map(Self)
            .map_err(|_| InvalidMethod(token.into()))
    }

    // https://www.rfc-editor.org/rfc/rfc9110#section-9.2.1
    #[must_use]
    pub fn is_safe(&self) -> bool {
        self.0.is_safe()
    }

    // https://www.rfc-editor.org/rfc/rfc9110#section-9.2.2
    #[must_use]
    pub fn is_idempotent(&self) -> bool {
        self.0.is_idempotent()
    }

    // https://fetch.spec.whatwg.org/#forbidden-method
    #[must_use]
    pub fn is_forbidden(&self) -> bool {
        ["CONNECT", "TRACE", "TRACK"]
            .iter()
            .any(|forbidden| self.0.as_str().eq_ignore_ascii_case(forbidden))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }

    #[must_use]
    pub(crate) fn as_http(&self) -> &http::Method {
        &self.0
    }
}

impl fmt::Display for Method {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl TryFrom<String> for Method {
    type Error = InvalidMethod;

    fn try_from(token: String) -> Result<Self, Self::Error> {
        Self::parse(&token)
    }
}

impl From<Method> for String {
    fn from(method: Method) -> Self {
        method.0.as_str().to_owned()
    }
}
