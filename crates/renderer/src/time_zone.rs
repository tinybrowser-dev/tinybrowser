use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InvalidTimeZone;

impl fmt::Display for InvalidTimeZone {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("invalid time zone identifier")
    }
}

impl std::error::Error for InvalidTimeZone {}

// https://tc39.es/ecma262/#sec-time-zone-identifiers
#[derive(Clone, Debug)]
pub struct TimeZone {
    identifier: String,
    rules: jiff::tz::TimeZone,
}

impl TimeZone {
    // https://tc39.es/ecma262/#sec-parsetimezoneidentifier
    pub fn parse(identifier: &str) -> Result<Self, InvalidTimeZone> {
        if identifier.starts_with(['+', '-']) {
            return Self::from_offset_minutes(parse_offset_minutes(identifier)?);
        }
        let rules = jiff::tz::TimeZone::get(identifier).map_err(|_| InvalidTimeZone)?;
        let identifier = rules.iana_name().ok_or(InvalidTimeZone)?.to_owned();
        Ok(Self { identifier, rules })
    }

    // https://tc39.es/ecma262/#sec-systemtimezoneidentifier
    #[must_use]
    pub fn host() -> Self {
        match jiff::tz::TimeZone::try_system() {
            Ok(rules) => Self::from_system(rules, jiff::Timestamp::now()),
            Err(_) => Self::utc(),
        }
    }

    // https://tc39.es/ecma262/#sec-systemtimezoneidentifier
    fn from_system(rules: jiff::tz::TimeZone, now: jiff::Timestamp) -> Self {
        if let Some(name) = rules.iana_name() {
            return Self {
                identifier: name.to_owned(),
                rules,
            };
        }
        Self::from_offset_minutes(rules.to_offset(now).seconds() / 60)
            .expect("a host offset truncated to minutes stays in range")
    }

    // https://tc39.es/ecma262/#sec-systemtimezoneidentifier
    #[must_use]
    pub fn utc() -> Self {
        Self {
            identifier: "UTC".to_owned(),
            rules: jiff::tz::TimeZone::UTC,
        }
    }

    // https://tc39.es/ecma262/#sec-formatoffsettimezoneidentifier
    fn from_offset_minutes(minutes: i32) -> Result<Self, InvalidTimeZone> {
        let offset = jiff::tz::Offset::from_seconds(minutes * 60).map_err(|_| InvalidTimeZone)?;
        let sign = if minutes < 0 { '-' } else { '+' };
        let magnitude = minutes.unsigned_abs();
        Ok(Self {
            identifier: format!("{sign}{:02}:{:02}", magnitude / 60, magnitude % 60),
            rules: jiff::tz::TimeZone::fixed(offset),
        })
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.identifier
    }

    // https://tc39.es/ecma262/#sec-getnamedtimezoneoffsetnanoseconds
    #[must_use]
    pub fn offset_seconds(&self, epoch_ms: i64) -> i32 {
        let timestamp = jiff::Timestamp::from_millisecond(epoch_ms).unwrap_or(if epoch_ms < 0 {
            jiff::Timestamp::MIN
        } else {
            jiff::Timestamp::MAX
        });
        self.rules.to_offset(timestamp).seconds()
    }
}

// https://tc39.es/ecma262/#prod-UTCOffset
fn parse_offset_minutes(text: &str) -> Result<i32, InvalidTimeZone> {
    let (sign, rest) = match text.as_bytes().split_first() {
        Some((b'+', rest)) => (1, rest),
        Some((b'-', rest)) => (-1, rest),
        _ => return Err(InvalidTimeZone),
    };
    let (hour, minute) = match rest {
        [h1, h2] => (two_digits(*h1, *h2)?, 0),
        [h1, h2, m1, m2] | [h1, h2, b':', m1, m2] => (two_digits(*h1, *h2)?, two_digits(*m1, *m2)?),
        _ => return Err(InvalidTimeZone),
    };
    if hour > 23 || minute > 59 {
        return Err(InvalidTimeZone);
    }
    Ok(sign * (hour * 60 + minute))
}

fn two_digits(tens: u8, ones: u8) -> Result<i32, InvalidTimeZone> {
    if !tens.is_ascii_digit() || !ones.is_ascii_digit() {
        return Err(InvalidTimeZone);
    }
    Ok(i32::from(tens - b'0') * 10 + i32::from(ones - b'0'))
}

impl PartialEq for TimeZone {
    fn eq(&self, other: &Self) -> bool {
        self.identifier == other.identifier
    }
}

impl Eq for TimeZone {}

impl Serialize for TimeZone {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.identifier)
    }
}

impl<'de> Deserialize<'de> for TimeZone {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let identifier = String::deserialize(deserializer)?;
        Self::parse(&identifier).map_err(serde::de::Error::custom)
    }
}

use rt::SyncRwLock;
use std::sync::{Arc, RwLockReadGuard};

// https://tc39.es/ecma262/#sec-local-time-zone-adjustment
pub(crate) type TimeZoneCell = Arc<SyncRwLock<TimeZone>>;

pub(crate) fn time_zone_cell(zone: TimeZone) -> TimeZoneCell {
    Arc::new(SyncRwLock::new(zone))
}

pub(crate) fn read_time_zone(cell: &TimeZoneCell) -> RwLockReadGuard<'_, TimeZone> {
    cell.read()
}

pub(crate) fn write_time_zone(cell: &TimeZoneCell, zone: TimeZone) {
    *cell.write() = zone;
}
