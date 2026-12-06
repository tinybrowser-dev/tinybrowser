mod ax;
mod context;
mod host_transport;
mod input;
mod protocol;
mod runtime;
mod tab;

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use net::SameSite;
use renderer::{ConsoleLevel, RemoteValue};

#[expect(
    unsafe_code,
    clippy::same_length_and_capacity,
    clippy::mem_forget,
    reason = "wit-bindgen maintains the generated component ABI implementation"
)]
mod bindings {
    use super::Component;

    wit_bindgen::generate!({ world: "browser" });
    export!(Component with_types_in self);
}

use crate::bindings::exports::tinybrowser::browser::engine::{
    ConsoleLevel as WitConsoleLevel, Cookie, Guest, OriginStorage, StorageEntry,
};
use crate::bindings::tinybrowser::browser::types::{FetchError, FetchResponse};
use crate::context::Context;
use crate::protocol::{CdpSession, WebdriverCore};
use crate::tab::Tab;

struct Component;

impl Guest for Component {
    type Context = Context;
    type Tab = Tab;
    type CdpSession = CdpSession;
    type WebdriverCore = WebdriverCore;

    fn register_font(data: Vec<u8>) -> u32 {
        let count = renderer::Fonts::default().register_fallback_font(data.clone());
        if count == 0 {
            return 0;
        }
        match runtime::handle() {
            Ok(browser) => {
                let _ = browser.register_font(data);
                u32::try_from(count).unwrap_or(u32::MAX)
            }
            Err(_) => 0,
        }
    }

    fn step() -> Option<u64> {
        runtime::step_all()
    }

    fn cdp_version(ws_host: String) -> String {
        protocol::cdp_version(&ws_host)
    }

    fn cdp_list(ws_host: String) -> String {
        protocol::cdp_list(&ws_host)
    }

    fn cdp_protocol() -> String {
        protocol::cdp_protocol()
    }

    fn complete_fetch(id: u64, result: Result<FetchResponse, FetchError>) -> bool {
        if !runtime::shared_transport().complete(id, result) {
            return false;
        }
        let _ = runtime::pump();
        true
    }
}

fn same_site_name(same_site: SameSite) -> &'static str {
    match same_site {
        SameSite::Strict => "Strict",
        SameSite::Lax => "Lax",
        SameSite::None => "None",
        SameSite::Default => "Default",
    }
}

fn parse_same_site(spec: &str) -> Result<SameSite, String> {
    match spec {
        "Strict" => Ok(SameSite::Strict),
        "Lax" => Ok(SameSite::Lax),
        "None" => Ok(SameSite::None),
        "Default" => Ok(SameSite::Default),
        other => Err(format!("invalid cookie same-site: {other}")),
    }
}

fn unix_seconds(time: SystemTime) -> Option<i64> {
    match time.duration_since(UNIX_EPOCH) {
        Ok(after) => i64::try_from(after.as_secs()).ok(),
        Err(before) => {
            let elapsed = before.duration();
            let whole = i64::try_from(elapsed.as_secs()).ok()?;
            let seconds = if elapsed.subsec_nanos() == 0 {
                whole
            } else {
                whole.checked_add(1)?
            };
            seconds.checked_neg()
        }
    }
}

fn system_time_from_unix_seconds(seconds: i64) -> Option<SystemTime> {
    if seconds >= 0 {
        UNIX_EPOCH.checked_add(Duration::from_secs(u64::try_from(seconds).ok()?))
    } else {
        UNIX_EPOCH.checked_sub(Duration::from_secs(seconds.unsigned_abs()))
    }
}

fn cookie_from_record(record: net::Cookie) -> Cookie {
    Cookie {
        name: record.name,
        value: record.value,
        domain: record.domain.host().to_owned(),
        path: record.path,
        host_only: record.domain.is_host_only(),
        secure: record.secure,
        http_only: record.http_only,
        same_site: same_site_name(record.same_site).to_owned(),
        expires: record.expiry.and_then(unix_seconds),
        partition_key: record.partition_key.map(|site| site.to_string()),
    }
}

fn origin_storage_from(storage: browser::OriginStorage) -> OriginStorage {
    OriginStorage {
        origin: storage.origin,
        entries: storage
            .entries
            .into_iter()
            .map(|(key, value)| StorageEntry { key, value })
            .collect(),
    }
}

fn storage_rows_from(storage: Vec<OriginStorage>) -> Vec<browser::OriginStorage> {
    storage
        .into_iter()
        .map(|group| browser::OriginStorage {
            origin: group.origin,
            entries: group
                .entries
                .into_iter()
                .map(|entry| (entry.key, entry.value))
                .collect(),
        })
        .collect()
}

fn format_remote_value(value: &RemoteValue) -> String {
    match value {
        RemoteValue::Undefined => "undefined".to_owned(),
        RemoteValue::Null => "null".to_owned(),
        RemoteValue::Bool(flag) => flag.to_string(),
        RemoteValue::Number(number) => number.to_string(),
        RemoteValue::String(text) => text.clone(),
        RemoteValue::List(items) => {
            let parts: Vec<String> = items.iter().map(format_remote_value).collect();
            format!("[{}]", parts.join(", "))
        }
        RemoteValue::Map(entries) => {
            let parts: Vec<String> = entries
                .iter()
                .map(|(key, item)| format!("{key}: {}", format_remote_value(item)))
                .collect();
            format!("{{{}}}", parts.join(", "))
        }
        RemoteValue::Node(id) => format!("[Node #{id}]"),
    }
}

fn console_level(level: ConsoleLevel) -> WitConsoleLevel {
    match level {
        ConsoleLevel::Log => WitConsoleLevel::Log,
        ConsoleLevel::Debug => WitConsoleLevel::Debug,
        ConsoleLevel::Info => WitConsoleLevel::Info,
        ConsoleLevel::Warning => WitConsoleLevel::Warning,
        ConsoleLevel::Error => WitConsoleLevel::Error,
        ConsoleLevel::Assert => WitConsoleLevel::Assert,
        ConsoleLevel::Trace => WitConsoleLevel::Trace,
        ConsoleLevel::Dir => WitConsoleLevel::Dir,
        ConsoleLevel::Table => WitConsoleLevel::Table,
        ConsoleLevel::StartGroup => WitConsoleLevel::StartGroup,
        ConsoleLevel::StartGroupCollapsed => WitConsoleLevel::StartGroupCollapsed,
        ConsoleLevel::EndGroup => WitConsoleLevel::EndGroup,
    }
}
