use std::borrow::Cow;
use std::cmp::Ordering;
use std::fmt;
use std::hash::{Hash, Hasher};

// https://infra.spec.whatwg.org/#string
#[derive(Clone, Debug)]
pub struct DomString(Repr);

#[derive(Clone, Debug)]
struct Utf16Repr {
    units: Box<[u16]>,
    lossy: Box<str>,
}

#[derive(Clone, Debug)]
enum Repr {
    Empty,
    Utf8(String),
    Utf16(Box<Utf16Repr>),
}

impl Default for DomString {
    fn default() -> Self {
        Self(Repr::Empty)
    }
}

impl PartialEq for DomString {
    fn eq(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (Repr::Empty, Repr::Empty) => true,
            (Repr::Utf8(a), Repr::Utf8(b)) => a == b,
            (Repr::Utf16(a), Repr::Utf16(b)) => a.units == b.units,
            _ => false,
        }
    }
}

impl Eq for DomString {}

impl PartialEq<str> for DomString {
    fn eq(&self, other: &str) -> bool {
        match &self.0 {
            Repr::Empty => other.is_empty(),
            Repr::Utf8(text) => text == other,
            Repr::Utf16(_) => false,
        }
    }
}

impl PartialEq<&str> for DomString {
    fn eq(&self, other: &&str) -> bool {
        self == *other
    }
}

impl PartialEq<String> for DomString {
    fn eq(&self, other: &String) -> bool {
        self == other.as_str()
    }
}

impl PartialOrd for DomString {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for DomString {
    fn cmp(&self, other: &Self) -> Ordering {
        match (&self.0, &other.0) {
            (Repr::Empty, Repr::Empty) => Ordering::Equal,
            (Repr::Empty, _) => Ordering::Less,
            (_, Repr::Empty) => Ordering::Greater,
            (Repr::Utf8(a), Repr::Utf8(b)) => a.cmp(b),
            (Repr::Utf16(a), Repr::Utf16(b)) => a.units.cmp(&b.units),
            _ => self.units().cmp(&other.units()),
        }
    }
}

impl Hash for DomString {
    fn hash<H: Hasher>(&self, state: &mut H) {
        match &self.0 {
            Repr::Empty => 0u8.hash(state),
            Repr::Utf8(text) => {
                1u8.hash(state);
                text.hash(state);
            }
            Repr::Utf16(repr) => {
                2u8.hash(state);
                repr.units.hash(state);
            }
        }
    }
}

impl DomString {
    #[must_use]
    pub fn from_utf16(units: impl Into<Vec<u16>>) -> Self {
        let units = units.into();
        if units.is_empty() {
            return Self::default();
        }
        match String::from_utf16(&units) {
            Ok(text) => Self(Repr::Utf8(text)),
            Err(_) => {
                let lossy = String::from_utf16_lossy(&units).into_boxed_str();
                Self(Repr::Utf16(Box::new(Utf16Repr {
                    units: units.into_boxed_slice(),
                    lossy,
                })))
            }
        }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        matches!(self.0, Repr::Empty)
    }

    // https://infra.spec.whatwg.org/#javascript-string-convert
    #[must_use]
    pub fn has_unpaired_surrogate(&self) -> bool {
        matches!(self.0, Repr::Utf16(_))
    }

    #[must_use]
    pub fn len(&self) -> usize {
        match &self.0 {
            Repr::Empty => 0,
            Repr::Utf8(text) => text.encode_utf16().count(),
            Repr::Utf16(repr) => repr.units.len(),
        }
    }

    #[must_use]
    pub fn units(&self) -> Cow<'_, [u16]> {
        match &self.0 {
            Repr::Empty => Cow::Borrowed(&[]),
            Repr::Utf8(text) => Cow::Owned(text.encode_utf16().collect()),
            Repr::Utf16(repr) => Cow::Borrowed(&repr.units),
        }
    }

    #[must_use]
    pub fn as_lossy_str(&self) -> &str {
        match &self.0 {
            Repr::Empty => "",
            Repr::Utf8(text) => text.as_str(),
            Repr::Utf16(repr) => &repr.lossy,
        }
    }

    #[must_use]
    pub fn to_string_lossy(&self) -> Cow<'_, str> {
        Cow::Borrowed(self.as_lossy_str())
    }

    pub fn clear(&mut self) {
        self.0 = Repr::Empty;
    }

    pub fn set_str(&mut self, value: &str) {
        if value.is_empty() {
            self.0 = Repr::Empty;
            return;
        }
        match &mut self.0 {
            Repr::Utf8(text) => {
                text.clear();
                text.push_str(value);
            }
            _ => self.0 = Repr::Utf8(value.to_owned()),
        }
    }

    pub fn push_str(&mut self, extra: &str) {
        if extra.is_empty() {
            return;
        }
        match &mut self.0 {
            Repr::Empty => self.0 = Repr::Utf8(extra.to_owned()),
            Repr::Utf8(text) => text.push_str(extra),
            Repr::Utf16(repr) => {
                let mut units = Vec::with_capacity(repr.units.len() + extra.len());
                units.extend_from_slice(&repr.units);
                units.extend(extra.encode_utf16());
                *self = Self::from_utf16(units);
            }
        }
    }

    pub fn push_dom(&mut self, extra: &Self) {
        match &extra.0 {
            Repr::Empty => {}
            Repr::Utf8(text) => self.push_str(text),
            Repr::Utf16(repr) => match &mut self.0 {
                Repr::Empty => self.0 = Repr::Utf16(repr.clone()),
                Repr::Utf8(text) => {
                    let mut merged: Vec<u16> = text.encode_utf16().collect();
                    merged.extend_from_slice(&repr.units);
                    *self = Self::from_utf16(merged);
                }
                Repr::Utf16(existing) => {
                    let mut merged = Vec::with_capacity(existing.units.len() + repr.units.len());
                    merged.extend_from_slice(&existing.units);
                    merged.extend_from_slice(&repr.units);
                    *self = Self::from_utf16(merged);
                }
            },
        }
    }

    // https://infra.spec.whatwg.org/#strip-and-collapse-ascii-whitespace
    #[must_use]
    pub fn strip_and_collapse_ascii_whitespace(&self) -> Self {
        let mut units = Vec::new();
        let mut pending_space = false;
        for unit in self.units().iter().copied() {
            if matches!(unit, 0x09 | 0x0a | 0x0c | 0x0d | 0x20) {
                pending_space = !units.is_empty();
                continue;
            }
            if pending_space {
                units.push(0x20);
                pending_space = false;
            }
            units.push(unit);
        }
        Self::from_utf16(units)
    }
}

impl AsRef<str> for DomString {
    fn as_ref(&self) -> &str {
        self.as_lossy_str()
    }
}

impl From<&str> for DomString {
    fn from(text: &str) -> Self {
        if text.is_empty() {
            Self::default()
        } else {
            Self(Repr::Utf8(text.to_owned()))
        }
    }
}

impl From<String> for DomString {
    fn from(text: String) -> Self {
        if text.is_empty() {
            Self::default()
        } else {
            Self(Repr::Utf8(text))
        }
    }
}

impl From<&String> for DomString {
    fn from(text: &String) -> Self {
        Self::from(text.as_str())
    }
}

impl From<Vec<u16>> for DomString {
    fn from(units: Vec<u16>) -> Self {
        Self::from_utf16(units)
    }
}

impl From<&[u16]> for DomString {
    fn from(units: &[u16]) -> Self {
        Self::from_utf16(units.to_vec())
    }
}

impl From<DomString> for String {
    fn from(value: DomString) -> Self {
        match value.0 {
            Repr::Empty => String::new(),
            Repr::Utf8(text) => text,
            Repr::Utf16(repr) => repr.lossy.into_string(),
        }
    }
}

impl fmt::Display for DomString {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_lossy_str())
    }
}
