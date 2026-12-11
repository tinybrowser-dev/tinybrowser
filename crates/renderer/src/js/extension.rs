use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use rquickjs::prelude::Func;
use rquickjs::{Ctx, Exception};
use serde_json::{Value, json};

use crate::js::World;
use crate::js::bridge;
use crate::{
    AlarmCreateInfo, AlarmsApiCall, DeclarativeNetRequestApiCall, ExtensionActionOptions,
    ExtensionApiCall, ExtensionApiReply, ExtensionContext, I18nApiCall, Method, PermissionsApiCall,
    PermissionsSet, RegexOptions, ResourceType, RuntimeApiCall, StorageApiCall, StorageAreaName,
    StorageQuery, StructuredValue, TabActionCountUpdate, TestApiCall, TestMatchRequest,
    UpdateRuleOptions, UpdateRulesetOptions, UpdateStaticRulesOptions, WakeableEvent,
};

// https://developer.chrome.com/docs/extensions/reference/api
pub(crate) fn install(
    ctx: &Ctx<'_>,
    world: &Rc<RefCell<World>>,
    context: ExtensionContext,
) -> rquickjs::Result<()> {
    let host = bridge::object(ctx)?;
    host.set("__tbExtensionOrigin", true)?;
    if let ExtensionContext::ContentScript { extension } = context {
        host.set("__tbExtensionId", extension.to_string())?;
        host.set("__tbContentScript", true)?;
    }
    let call_world = Rc::clone(world);
    host.set(
        "__tbExtensionCall",
        Func::from(
            move |ctx: Ctx<'_>, namespace: String, method: String, args: String| {
                let args = parse_args(&ctx, &args)?;
                let call = parse_call(&ctx, &namespace, &method, &args)?;
                let frame = call_world.borrow().frame();
                let reply = call_world
                    .borrow()
                    .runtime
                    .services
                    .extension_call(context, frame, call);
                Ok::<_, rquickjs::Error>(reply_json(&reply).to_string())
            },
        ),
    )?;
    Ok(())
}

fn parse_args(ctx: &Ctx<'_>, args: &str) -> rquickjs::Result<Vec<Value>> {
    serde_json::from_str(args)
        .map_err(|_| Exception::throw_type(ctx, "extension arguments are not JSON"))
}

fn no_signature(ctx: &Ctx<'_>, namespace: &str, method: &str) -> rquickjs::Error {
    Exception::throw_type(
        ctx,
        &format!("Error in invocation of chrome.{namespace}.{method}(...): No matching signature."),
    )
}

fn parse_call(
    ctx: &Ctx<'_>,
    namespace: &str,
    method: &str,
    args: &[Value],
) -> rquickjs::Result<ExtensionApiCall> {
    match namespace {
        "runtime" => parse_runtime(ctx, method, args),
        "storage" => parse_storage(ctx, method, args),
        "i18n" => parse_i18n(ctx, method, args),
        "alarms" => parse_alarms(ctx, method, args),
        "permissions" => parse_permissions(ctx, method, args),
        "declarativeNetRequest" => parse_declarative_net_request(ctx, method, args),
        "test" => parse_test(ctx, method, args),
        _ => Err(no_signature(ctx, namespace, method)),
    }
}

fn parse_runtime(
    ctx: &Ctx<'_>,
    method: &str,
    args: &[Value],
) -> rquickjs::Result<ExtensionApiCall> {
    let invalid = || no_signature(ctx, "runtime", method);
    match method {
        "getPlatformInfo" => Ok(ExtensionApiCall::Runtime(RuntimeApiCall::GetPlatformInfo)),
        "getManifest" => Ok(ExtensionApiCall::Runtime(RuntimeApiCall::GetManifest)),
        "getURL" => Ok(ExtensionApiCall::Runtime(RuntimeApiCall::GetUrl {
            path: string_arg(args, 0).ok_or_else(invalid)?,
        })),
        "setUninstallURL" => Ok(ExtensionApiCall::Runtime(RuntimeApiCall::SetUninstallUrl {
            url: optional_string(args.first()),
        })),
        "openOptionsPage" => Ok(ExtensionApiCall::Runtime(RuntimeApiCall::OpenOptionsPage)),
        "takeStartupEvents" => Ok(ExtensionApiCall::Runtime(RuntimeApiCall::TakeStartupEvents)),
        "listenerRegistered" => {
            let name = string_arg(args, 0).ok_or_else(invalid)?;
            let event = WakeableEvent::parse(&name).ok_or_else(invalid)?;
            let added = args.get(1).and_then(Value::as_bool).ok_or_else(invalid)?;
            Ok(ExtensionApiCall::Runtime(
                RuntimeApiCall::ListenerRegistered { event, added },
            ))
        }
        "reload" => Ok(ExtensionApiCall::Runtime(RuntimeApiCall::Reload)),
        "sendMessage" => Ok(ExtensionApiCall::Runtime(RuntimeApiCall::SendMessage {
            message: structured(args.first().ok_or_else(invalid)?),
        })),
        "sendResponse" => {
            let request_id = u64_arg(args, 0).ok_or_else(invalid)?;
            Ok(ExtensionApiCall::Runtime(RuntimeApiCall::SendResponse {
                request_id,
                response: args.get(1).filter(|value| !value.is_null()).map(structured),
                handled: args.get(2).and_then(Value::as_bool).unwrap_or(true),
            }))
        }
        "connect" => Ok(ExtensionApiCall::Runtime(RuntimeApiCall::Connect {
            name: optional_string(args.first()),
        })),
        "postPortMessage" => {
            let endpoint = u64_arg(args, 0).ok_or_else(invalid)?;
            Ok(ExtensionApiCall::Runtime(RuntimeApiCall::PostPortMessage {
                endpoint,
                message: structured(args.get(1).ok_or_else(invalid)?),
            }))
        }
        "disconnectPort" => Ok(ExtensionApiCall::Runtime(RuntimeApiCall::DisconnectPort {
            endpoint: u64_arg(args, 0).ok_or_else(invalid)?,
        })),
        _ => Err(invalid()),
    }
}

fn parse_storage(
    ctx: &Ctx<'_>,
    method: &str,
    args: &[Value],
) -> rquickjs::Result<ExtensionApiCall> {
    let invalid = || no_signature(ctx, "storage", method);
    match method {
        "get" => Ok(ExtensionApiCall::Storage(StorageApiCall::Get {
            area: area_arg(args, 0).ok_or_else(invalid)?,
            query: storage_query(args.get(1)).ok_or_else(invalid)?,
        })),
        "set" => Ok(ExtensionApiCall::Storage(StorageApiCall::Set {
            area: area_arg(args, 0).ok_or_else(invalid)?,
            items: object_arg(args.get(1)).ok_or_else(invalid)?,
        })),
        "remove" => Ok(ExtensionApiCall::Storage(StorageApiCall::Remove {
            area: area_arg(args, 0).ok_or_else(invalid)?,
            keys: keys_arg(args.get(1)).ok_or_else(invalid)?,
        })),
        "clear" => Ok(ExtensionApiCall::Storage(StorageApiCall::Clear {
            area: area_arg(args, 0).ok_or_else(invalid)?,
        })),
        "getBytesInUse" => Ok(ExtensionApiCall::Storage(StorageApiCall::GetBytesInUse {
            area: area_arg(args, 0).ok_or_else(invalid)?,
            keys: match args.get(1) {
                None | Some(Value::Null) => None,
                Some(value) => Some(keys_arg(Some(value)).ok_or_else(invalid)?),
            },
        })),
        "getKeys" => Ok(ExtensionApiCall::Storage(StorageApiCall::GetKeys {
            area: area_arg(args, 0).ok_or_else(invalid)?,
        })),
        _ => Err(invalid()),
    }
}

fn parse_i18n(ctx: &Ctx<'_>, method: &str, args: &[Value]) -> rquickjs::Result<ExtensionApiCall> {
    let invalid = || no_signature(ctx, "i18n", method);
    match method {
        "getMessage" => Ok(ExtensionApiCall::I18n(I18nApiCall::GetMessage {
            name: string_arg(args, 0).ok_or_else(invalid)?,
            substitutions: substitutions_arg(args.get(1)).ok_or_else(invalid)?,
        })),
        "getUILanguage" => Ok(ExtensionApiCall::I18n(I18nApiCall::GetUILanguage)),
        "getAcceptLanguages" => Ok(ExtensionApiCall::I18n(I18nApiCall::GetAcceptLanguages)),
        "detectLanguage" => Ok(ExtensionApiCall::I18n(I18nApiCall::DetectLanguage {
            text: string_arg(args, 0).ok_or_else(invalid)?,
        })),
        _ => Err(invalid()),
    }
}

fn parse_alarms(ctx: &Ctx<'_>, method: &str, args: &[Value]) -> rquickjs::Result<ExtensionApiCall> {
    let invalid = || no_signature(ctx, "alarms", method);
    match method {
        "create" => Ok(ExtensionApiCall::Alarms(AlarmsApiCall::Create {
            name: optional_string(args.first()).unwrap_or_default(),
            info: alarm_info(args.get(1)).ok_or_else(invalid)?,
        })),
        "get" => Ok(ExtensionApiCall::Alarms(AlarmsApiCall::Get {
            name: optional_string(args.first()).unwrap_or_default(),
        })),
        "getAll" => Ok(ExtensionApiCall::Alarms(AlarmsApiCall::GetAll)),
        "clear" => Ok(ExtensionApiCall::Alarms(AlarmsApiCall::Clear {
            name: optional_string(args.first()).unwrap_or_default(),
        })),
        "clearAll" => Ok(ExtensionApiCall::Alarms(AlarmsApiCall::ClearAll)),
        _ => Err(invalid()),
    }
}

fn parse_permissions(
    ctx: &Ctx<'_>,
    method: &str,
    args: &[Value],
) -> rquickjs::Result<ExtensionApiCall> {
    let invalid = || no_signature(ctx, "permissions", method);
    match method {
        "contains" => Ok(ExtensionApiCall::Permissions(
            PermissionsApiCall::Contains {
                requested: permissions_arg(args.first()).ok_or_else(invalid)?,
            },
        )),
        "getAll" => Ok(ExtensionApiCall::Permissions(PermissionsApiCall::GetAll)),
        "request" => Ok(ExtensionApiCall::Permissions(PermissionsApiCall::Request {
            requested: permissions_arg(args.first()).ok_or_else(invalid)?,
            user_gesture: args.get(1).and_then(Value::as_bool).unwrap_or(false),
        })),
        "remove" => Ok(ExtensionApiCall::Permissions(PermissionsApiCall::Remove {
            requested: permissions_arg(args.first()).ok_or_else(invalid)?,
        })),
        _ => Err(invalid()),
    }
}

fn parse_declarative_net_request(
    ctx: &Ctx<'_>,
    method: &str,
    args: &[Value],
) -> rquickjs::Result<ExtensionApiCall> {
    let invalid = || no_signature(ctx, "declarativeNetRequest", method);
    let call = match method {
        "updateDynamicRules" => DeclarativeNetRequestApiCall::UpdateDynamicRules(
            update_rule_options(args.first()).ok_or_else(invalid)?,
        ),
        "getDynamicRules" => DeclarativeNetRequestApiCall::GetDynamicRules {
            rule_ids: get_rules_filter(args.first()).ok_or_else(invalid)?.rule_ids,
        },
        "updateSessionRules" => DeclarativeNetRequestApiCall::UpdateSessionRules(
            update_rule_options(args.first()).ok_or_else(invalid)?,
        ),
        "getSessionRules" => DeclarativeNetRequestApiCall::GetSessionRules {
            rule_ids: get_rules_filter(args.first()).ok_or_else(invalid)?.rule_ids,
        },
        "updateEnabledRulesets" => DeclarativeNetRequestApiCall::UpdateEnabledRulesets(
            update_ruleset_options(args.first()).ok_or_else(invalid)?,
        ),
        "getEnabledRulesets" => DeclarativeNetRequestApiCall::GetEnabledRulesets,
        "updateStaticRules" => DeclarativeNetRequestApiCall::UpdateStaticRules(
            update_static_rules_options(args.first()).ok_or_else(invalid)?,
        ),
        "getDisabledRuleIds" => DeclarativeNetRequestApiCall::GetDisabledRuleIds {
            ruleset_id: get_disabled_rule_ids_options(args.first()).ok_or_else(invalid)?,
        },
        "getAvailableStaticRuleCount" => DeclarativeNetRequestApiCall::GetAvailableStaticRuleCount,
        "isRegexSupported" => DeclarativeNetRequestApiCall::IsRegexSupported(
            regex_options(args.first()).ok_or_else(invalid)?,
        ),
        "testMatchOutcome" => DeclarativeNetRequestApiCall::TestMatchOutcome(
            test_match_request(args.first()).ok_or_else(invalid)?,
        ),
        "setExtensionActionOptions" => DeclarativeNetRequestApiCall::SetExtensionActionOptions(
            extension_action_options(args.first()).ok_or_else(invalid)?,
        ),
        _ => return Err(invalid()),
    };
    Ok(ExtensionApiCall::DeclarativeNetRequest(call))
}

fn update_rule_options(value: Option<&Value>) -> Option<UpdateRuleOptions> {
    let object = match value {
        None | Some(Value::Null) => return Some(UpdateRuleOptions::default()),
        Some(Value::Object(object)) => object,
        Some(_) => return None,
    };
    Some(UpdateRuleOptions {
        remove_rule_ids: u32_list(object.get("removeRuleIds"))?,
        add_rules: match object.get("addRules") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(values)) => values.iter().map(StructuredValue::from_json).collect(),
            Some(_) => return None,
        },
    })
}

#[derive(Default)]
struct GetRulesFilter {
    rule_ids: Option<Vec<u32>>,
}

fn get_rules_filter(value: Option<&Value>) -> Option<GetRulesFilter> {
    let object = match value {
        None | Some(Value::Null) => return Some(GetRulesFilter::default()),
        Some(Value::Object(object)) => object,
        Some(_) => return None,
    };
    Some(GetRulesFilter {
        rule_ids: match object.get("ruleIds") {
            None | Some(Value::Null) => None,
            Some(value) => Some(u32_list(Some(value))?),
        },
    })
}

fn update_ruleset_options(value: Option<&Value>) -> Option<UpdateRulesetOptions> {
    let object = match value {
        None | Some(Value::Null) => return Some(UpdateRulesetOptions::default()),
        Some(Value::Object(object)) => object,
        Some(_) => return None,
    };
    Some(UpdateRulesetOptions {
        disable_ruleset_ids: string_list(object.get("disableRulesetIds"))?,
        enable_ruleset_ids: string_list(object.get("enableRulesetIds"))?,
    })
}

fn update_static_rules_options(value: Option<&Value>) -> Option<UpdateStaticRulesOptions> {
    let Value::Object(object) = value? else {
        return None;
    };
    Some(UpdateStaticRulesOptions {
        ruleset_id: object.get("rulesetId")?.as_str()?.to_owned(),
        disable_rule_ids: u32_list(object.get("disableRuleIds"))?,
        enable_rule_ids: u32_list(object.get("enableRuleIds"))?,
    })
}

fn get_disabled_rule_ids_options(value: Option<&Value>) -> Option<String> {
    let Value::Object(object) = value? else {
        return None;
    };
    Some(object.get("rulesetId")?.as_str()?.to_owned())
}

fn regex_options(value: Option<&Value>) -> Option<RegexOptions> {
    let Value::Object(object) = value? else {
        return None;
    };
    Some(RegexOptions {
        regex: object.get("regex")?.as_str()?.to_owned(),
        is_case_sensitive: optional_bool(object.get("isCaseSensitive")).unwrap_or(true),
        require_capturing: optional_bool(object.get("requireCapturing")).unwrap_or(false),
    })
}

fn test_match_request(value: Option<&Value>) -> Option<TestMatchRequest> {
    let Value::Object(object) = value? else {
        return None;
    };
    Some(TestMatchRequest {
        url: object.get("url")?.as_str()?.to_owned(),
        initiator: optional_string(object.get("initiator")),
        method: match object.get("method") {
            None | Some(Value::Null) => Method::Get,
            Some(value) => Method::parse(value.as_str()?)?,
        },
        resource_type: ResourceType::parse(object.get("type")?.as_str()?)?,
        tab_id: match object.get("tabId") {
            None | Some(Value::Null) => None,
            Some(value) => Some(value.as_i64()?),
        },
        top_url: optional_string(object.get("topUrl")),
        response_headers: match object.get("responseHeaders") {
            None | Some(Value::Null) => None,
            Some(Value::Object(headers)) => {
                let mut parsed = BTreeMap::new();
                for (name, values) in headers {
                    let Value::Array(values) = values else {
                        return None;
                    };
                    let values = values
                        .iter()
                        .map(|value| value.as_str().map(ToOwned::to_owned))
                        .collect::<Option<Vec<String>>>()?;
                    parsed.insert(name.clone(), values);
                }
                Some(parsed)
            }
            Some(_) => return None,
        },
    })
}

fn extension_action_options(value: Option<&Value>) -> Option<ExtensionActionOptions> {
    let Value::Object(object) = value? else {
        return None;
    };
    let tab_update = match object.get("tabUpdate") {
        None | Some(Value::Null) => None,
        Some(Value::Object(update)) => Some(TabActionCountUpdate {
            tab_id: update.get("tabId")?.as_i64()?,
            increment: update.get("increment")?.as_i64()?,
        }),
        Some(_) => return None,
    };
    Some(ExtensionActionOptions {
        display_action_count_as_badge_text: optional_bool(
            object.get("displayActionCountAsBadgeText"),
        ),
        tab_update,
    })
}

fn optional_bool(value: Option<&Value>) -> Option<bool> {
    value.and_then(Value::as_bool)
}

fn u32_list(value: Option<&Value>) -> Option<Vec<u32>> {
    match value {
        None | Some(Value::Null) => Some(Vec::new()),
        Some(Value::Array(values)) => values
            .iter()
            .map(|value| u32::try_from(value.as_u64()?).ok())
            .collect(),
        Some(_) => None,
    }
}

fn string_list(value: Option<&Value>) -> Option<Vec<String>> {
    match value {
        None | Some(Value::Null) => Some(Vec::new()),
        Some(Value::Array(values)) => values
            .iter()
            .map(|value| value.as_str().map(ToOwned::to_owned))
            .collect(),
        Some(_) => None,
    }
}

fn parse_test(ctx: &Ctx<'_>, method: &str, args: &[Value]) -> rquickjs::Result<ExtensionApiCall> {
    let invalid = || no_signature(ctx, "test", method);
    match method {
        "isEnabled" => Ok(ExtensionApiCall::Test(TestApiCall::IsEnabled)),
        "getConfig" => Ok(ExtensionApiCall::Test(TestApiCall::GetConfig)),
        "notifyPass" => Ok(ExtensionApiCall::Test(TestApiCall::NotifyPass {
            message: optional_string(args.first()),
        })),
        "notifyFail" => Ok(ExtensionApiCall::Test(TestApiCall::NotifyFail {
            message: string_arg(args, 0).ok_or_else(invalid)?,
        })),
        "sendMessage" => Ok(ExtensionApiCall::Test(TestApiCall::SendMessage {
            message: string_arg(args, 0).ok_or_else(invalid)?,
        })),
        "log" => Ok(ExtensionApiCall::Test(TestApiCall::Log {
            message: string_arg(args, 0).ok_or_else(invalid)?,
        })),
        "sendScriptResult" => Ok(ExtensionApiCall::Test(TestApiCall::SendScriptResult {
            result: structured(args.first().ok_or_else(invalid)?),
        })),
        "notifyTestStarted" => Ok(ExtensionApiCall::Test(TestApiCall::NotifyTestStarted {
            test_name: string_arg(args, 0).ok_or_else(invalid)?,
        })),
        "notifyTestFinished" => Ok(ExtensionApiCall::Test(TestApiCall::NotifyTestFinished {
            test_name: string_arg(args, 0).ok_or_else(invalid)?,
            passed: args.get(1).and_then(Value::as_bool).ok_or_else(invalid)?,
            remaining_tests: u64_arg(args, 2).ok_or_else(invalid)?,
            assertion_description: string_arg(args, 3).ok_or_else(invalid)?,
            message: optional_string(args.get(4)),
        })),
        _ => Err(invalid()),
    }
}

fn string_arg(args: &[Value], index: usize) -> Option<String> {
    args.get(index)
        .and_then(Value::as_str)
        .map(ToOwned::to_owned)
}

fn optional_string(value: Option<&Value>) -> Option<String> {
    match value {
        Some(Value::String(value)) => Some(value.clone()),
        None | Some(_) => None,
    }
}

fn u64_arg(args: &[Value], index: usize) -> Option<u64> {
    args.get(index).and_then(Value::as_u64)
}

fn area_arg(args: &[Value], index: usize) -> Option<StorageAreaName> {
    args.get(index)
        .and_then(Value::as_str)
        .and_then(StorageAreaName::parse)
}

fn structured(value: &Value) -> StructuredValue {
    StructuredValue::from_json(value)
}

fn object_arg(value: Option<&Value>) -> Option<BTreeMap<String, StructuredValue>> {
    let Value::Object(values) = value? else {
        return None;
    };
    Some(
        values
            .iter()
            .map(|(key, value)| (key.clone(), structured(value)))
            .collect(),
    )
}

fn keys_arg(value: Option<&Value>) -> Option<Vec<String>> {
    match value? {
        Value::String(value) => Some(vec![value.clone()]),
        Value::Array(values) => values
            .iter()
            .map(|value| value.as_str().map(ToOwned::to_owned))
            .collect(),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::Object(_) => None,
    }
}

fn storage_query(value: Option<&Value>) -> Option<StorageQuery> {
    match value {
        None | Some(Value::Null) => Some(StorageQuery::All),
        Some(Value::String(value)) => Some(StorageQuery::Keys(vec![value.clone()])),
        Some(Value::Array(_)) => keys_arg(value).map(StorageQuery::Keys),
        Some(value @ Value::Object(_)) => object_arg(Some(value)).map(StorageQuery::Defaults),
        Some(Value::Bool(_) | Value::Number(_)) => None,
    }
}

fn substitutions_arg(value: Option<&Value>) -> Option<Vec<String>> {
    match value {
        None | Some(Value::Null) => Some(Vec::new()),
        Some(Value::String(value)) => Some(vec![value.clone()]),
        Some(Value::Array(values)) => values
            .iter()
            .map(|value| value.as_str().map(ToOwned::to_owned))
            .collect(),
        Some(Value::Bool(_) | Value::Number(_) | Value::Object(_)) => None,
    }
}

fn alarm_info(value: Option<&Value>) -> Option<AlarmCreateInfo> {
    let value = value?;
    if value.is_null() {
        return Some(AlarmCreateInfo {
            when: None,
            delay_in_minutes: None,
            period_in_minutes: None,
        });
    }
    let Value::Object(object) = value else {
        return None;
    };
    let number = |key: &str| -> Option<Option<f64>> {
        match object.get(key) {
            Some(Value::Number(value)) => Some(Some(value.as_f64()?)),
            None | Some(Value::Null) => Some(None),
            Some(_) => None,
        }
    };
    Some(AlarmCreateInfo {
        when: number("when")?,
        delay_in_minutes: number("delayInMinutes")?,
        period_in_minutes: number("periodInMinutes")?,
    })
}

fn permissions_arg(value: Option<&Value>) -> Option<PermissionsSet> {
    let value = value?;
    if value.is_null() {
        return Some(PermissionsSet::default());
    }
    let Value::Object(object) = value else {
        return None;
    };
    let strings = |key: &str| -> Option<Vec<String>> {
        match object.get(key) {
            None | Some(Value::Null) => Some(Vec::new()),
            Some(Value::Array(values)) => values
                .iter()
                .map(|value| value.as_str().map(ToOwned::to_owned))
                .collect(),
            Some(Value::String(value)) => Some(vec![value.clone()]),
            Some(Value::Bool(_) | Value::Number(_) | Value::Object(_)) => None,
        }
    };
    Some(PermissionsSet {
        permissions: strings("permissions")?,
        origins: strings("origins")?,
    })
}

fn reply_json(reply: &ExtensionApiReply) -> Value {
    match reply {
        ExtensionApiReply::Value(value) => json!({"status": "value", "value": value.to_json()}),
        ExtensionApiReply::Pending(id) => json!({"status": "pending", "id": id}),
        ExtensionApiReply::Error { message } => {
            json!({"status": "error", "message": message})
        }
    }
}
