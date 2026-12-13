use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use rquickjs::prelude::Func;
use rquickjs::{Ctx, Exception};
use serde_json::{Value, json};

use crate::js::World as JsWorld;
use crate::js::bridge;
use crate::{
    ActionApiCall, ActionColor, ActionIcon, ActionIconPath, AlarmCreateInfo, AlarmsApiCall,
    CommandsApiCall, CookieGetAllDetails, CookieGetDetails, CookiePartitionKey,
    CookieRemoveDetails, CookieSetDetails, CookiesApiCall, CssInjection, Debuggee, DebuggerApiCall,
    DebuggerSession, DeclarativeNetRequestApiCall, ExtensionActionOptions, ExtensionApiCall,
    ExtensionApiReply, ExtensionContext, ExtensionNamespaceApiCall, GetFrameDetails, I18nApiCall,
    ImageFormat, InjectionTarget, Method, NotificationOptions, NotificationsApiCall,
    OffscreenApiCall, PermissionsApiCall, PermissionsSet, RegexOptions, RegisteredContentScript,
    RegisteredUserScript, ResourceType, RunAt, RuntimeApiCall, ScriptInjection, ScriptingApiCall,
    StorageAccessLevel, StorageApiCall, StorageAreaName, StorageQuery, StructuredValue,
    StyleOrigin, TabActionCountUpdate, TabCreateProperties, TabGroupCreateProperties, TabGroupMove,
    TabGroupOptions, TabGroupQuery, TabGroupUpdate, TabGroupsApiCall, TabMessageOptions,
    TabMoveProperties, TabQuery, TabStatus, TabUpdateProperties, TabsApiCall, TestApiCall,
    TestMatchRequest, UpdateRuleOptions, UpdateRulesetOptions, UpdateStaticRulesOptions,
    UserScriptInjection, UserScriptSource, UserScriptWorld, UserScriptsApiCall, WakeableEvent,
    WebNavigationApiCall, WindowCreateData, WindowState, WindowType, WindowUpdateInfo,
    WindowsApiCall, World, WorldProperties,
};

// https://developer.chrome.com/docs/extensions/reference/api
pub(crate) fn install(
    ctx: &Ctx<'_>,
    world: &Rc<RefCell<JsWorld>>,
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
        "tabs" => parse_tabs(ctx, method, args),
        "windows" => parse_windows(ctx, method, args),
        "extension" => parse_extension_namespace(ctx, method, args),
        "commands" => parse_commands(ctx, method, args),
        "action" => parse_action(ctx, method, args),
        "notifications" => parse_notifications(ctx, method, args),
        "scripting" => parse_scripting(ctx, method, args),
        "userScripts" => parse_user_scripts(ctx, method, args),
        "offscreen" => parse_offscreen(ctx, method, args),
        "debugger" => parse_debugger(ctx, method, args),
        "webNavigation" => parse_web_navigation(ctx, method, args),
        "cookies" => parse_cookies(ctx, method, args),
        "tabGroups" => parse_tab_groups(ctx, method, args),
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
        "setAccessLevel" => Ok(ExtensionApiCall::Storage(StorageApiCall::SetAccessLevel {
            area: area_arg(args, 0).ok_or_else(invalid)?,
            access_level: args
                .get(1)
                .and_then(Value::as_str)
                .and_then(StorageAccessLevel::parse)
                .ok_or_else(invalid)?,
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

fn parse_tabs(ctx: &Ctx<'_>, method: &str, args: &[Value]) -> rquickjs::Result<ExtensionApiCall> {
    let invalid = || no_signature(ctx, "tabs", method);
    let call = match method {
        "get" => TabsApiCall::Get {
            tab_id: i64_arg(args, 0).ok_or_else(invalid)?,
        },
        "getCurrent" => TabsApiCall::GetCurrent,
        "query" => TabsApiCall::Query {
            query: tab_query(args.first()).ok_or_else(invalid)?,
        },
        "create" => TabsApiCall::Create {
            properties: tab_create_properties(args.first()).ok_or_else(invalid)?,
        },
        "update" => TabsApiCall::Update {
            tab_id: optional_i64(args.first()),
            properties: tab_update_properties(args.get(1)).ok_or_else(invalid)?,
        },
        "remove" => TabsApiCall::Remove {
            tab_ids: i64_list(args.first()).ok_or_else(invalid)?,
        },
        "reload" => TabsApiCall::Reload {
            tab_id: optional_i64(args.first()),
            bypass_cache: args.get(1).and_then(Value::as_bool).unwrap_or(false),
        },
        "sendMessage" => TabsApiCall::SendMessage {
            tab_id: i64_arg(args, 0).ok_or_else(invalid)?,
            message: structured(args.get(1).ok_or_else(invalid)?),
            options: tab_message_options(args.get(2)).ok_or_else(invalid)?,
        },
        "connect" => TabsApiCall::Connect {
            tab_id: i64_arg(args, 0).ok_or_else(invalid)?,
            name: optional_string(args.get(1)),
            frame_id: args.get(2).and_then(Value::as_f64).map(js_u64),
            document_id: optional_string(args.get(3)),
        },
        "captureVisibleTab" => TabsApiCall::CaptureVisibleTab {
            window_id: optional_i64(args.first()),
            format: image_format(args.get(1)).ok_or_else(invalid)?,
            quality: args
                .get(2)
                .and_then(Value::as_f64)
                .map(|value| js_u8(value.clamp(0.0, 100.0))),
        },
        "getZoom" => TabsApiCall::GetZoom {
            tab_id: optional_i64(args.first()),
        },
        "group" => TabsApiCall::Group {
            options: tab_group_options(args.first()).ok_or_else(invalid)?,
        },
        "ungroup" => TabsApiCall::Ungroup {
            tab_ids: i64_list(args.first()).ok_or_else(invalid)?,
        },
        "move" => TabsApiCall::Move {
            tab_ids: i64_list(args.first()).ok_or_else(invalid)?,
            properties: tab_move_properties(args.get(1)).ok_or_else(invalid)?,
        },
        _ => return Err(invalid()),
    };
    Ok(ExtensionApiCall::Tabs(call))
}

fn parse_commands(
    ctx: &Ctx<'_>,
    method: &str,
    _args: &[Value],
) -> rquickjs::Result<ExtensionApiCall> {
    let invalid = || no_signature(ctx, "commands", method);
    match method {
        "getAll" => Ok(ExtensionApiCall::Commands(CommandsApiCall::GetAll)),
        _ => Err(invalid()),
    }
}

fn parse_windows(
    ctx: &Ctx<'_>,
    method: &str,
    args: &[Value],
) -> rquickjs::Result<ExtensionApiCall> {
    let invalid = || no_signature(ctx, "windows", method);
    let call = match method {
        "get" => WindowsApiCall::Get {
            window_id: i64_arg(args, 0).ok_or_else(invalid)?,
            populate: window_get_info(args.get(1)).ok_or_else(invalid)?,
        },
        "getCurrent" => WindowsApiCall::GetCurrent {
            populate: window_get_info(args.first()).ok_or_else(invalid)?,
        },
        "getLastFocused" => WindowsApiCall::GetLastFocused {
            populate: window_get_info(args.first()).ok_or_else(invalid)?,
        },
        "getAll" => WindowsApiCall::GetAll {
            populate: window_get_info(args.first()).ok_or_else(invalid)?,
            window_types: window_types(args.first()).ok_or_else(invalid)?,
        },
        "create" => WindowsApiCall::Create(window_create_data(args.first()).ok_or_else(invalid)?),
        "update" => WindowsApiCall::Update {
            window_id: i64_arg(args, 0).ok_or_else(invalid)?,
            info: window_update_info(args.get(1)).ok_or_else(invalid)?,
        },
        "remove" => WindowsApiCall::Remove {
            window_id: i64_arg(args, 0).ok_or_else(invalid)?,
        },
        _ => return Err(invalid()),
    };
    Ok(ExtensionApiCall::Windows(call))
}

fn window_get_info(value: Option<&Value>) -> Option<bool> {
    match value {
        None | Some(Value::Null) => Some(false),
        Some(Value::Object(object)) => Some(optional_bool(object.get("populate")).unwrap_or(false)),
        Some(_) => None,
    }
}

fn window_types(value: Option<&Value>) -> Option<Vec<WindowType>> {
    let Some(Value::Object(object)) = value else {
        return Some(Vec::new());
    };
    match object.get("windowTypes") {
        None | Some(Value::Null) => Some(Vec::new()),
        Some(Value::Array(values)) => values
            .iter()
            .map(|value| value.as_str().and_then(WindowType::parse))
            .collect(),
        Some(_) => None,
    }
}

fn window_create_data(value: Option<&Value>) -> Option<WindowCreateData> {
    let object = match value {
        None | Some(Value::Null) => return Some(WindowCreateData::default()),
        Some(Value::Object(object)) => object,
        Some(_) => return None,
    };
    Some(WindowCreateData {
        tab_id: optional_i64(object.get("tabId")),
        kind: optional_name(object.get("type"), WindowType::parse)?,
        url: match object.get("url") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::String(url)) => vec![url.clone()],
            Some(Value::Array(values)) => values
                .iter()
                .map(|value| value.as_str().map(str::to_owned))
                .collect::<Option<Vec<_>>>()?,
            Some(_) => return None,
        },
        focused: optional_bool(object.get("focused")),
        incognito: optional_bool(object.get("incognito")),
        left: optional_i64(object.get("left")),
        top: optional_i64(object.get("top")),
        width: optional_i64(object.get("width")),
        height: optional_i64(object.get("height")),
        state: optional_name(object.get("state"), WindowState::parse)?,
        set_self_as_opener: optional_bool(object.get("setSelfAsOpener")),
    })
}

fn window_update_info(value: Option<&Value>) -> Option<WindowUpdateInfo> {
    let object = match value {
        None | Some(Value::Null) => return Some(WindowUpdateInfo::default()),
        Some(Value::Object(object)) => object,
        Some(_) => return None,
    };
    Some(WindowUpdateInfo {
        focused: optional_bool(object.get("focused")),
        draw_attention: optional_bool(object.get("drawAttention")),
        state: optional_name(object.get("state"), WindowState::parse)?,
        left: optional_i64(object.get("left")),
        top: optional_i64(object.get("top")),
        width: optional_i64(object.get("width")),
        height: optional_i64(object.get("height")),
    })
}

#[expect(
    clippy::option_option,
    reason = "an invalid name and an absent name are different answers"
)]
fn optional_name<T>(value: Option<&Value>, parse: fn(&str) -> Option<T>) -> Option<Option<T>> {
    match value {
        None | Some(Value::Null) => Some(None),
        Some(Value::String(name)) => parse(name).map(Some),
        Some(_) => None,
    }
}

fn parse_action(ctx: &Ctx<'_>, method: &str, args: &[Value]) -> rquickjs::Result<ExtensionApiCall> {
    let invalid = || no_signature(ctx, "action", method);
    let call = match method {
        "setBadgeText" => ActionApiCall::SetBadgeText {
            tab_id: optional_i64(args.first()),
            text: args.get(1).and_then(Value::as_str).map(str::to_owned),
        },
        "getBadgeText" => ActionApiCall::GetBadgeText {
            tab_id: optional_i64(args.first()),
        },
        "setBadgeBackgroundColor" => ActionApiCall::SetBadgeBackgroundColor {
            tab_id: optional_i64(args.first()),
            color: action_color(args.get(1)).ok_or_else(invalid)?,
        },
        "getBadgeBackgroundColor" => ActionApiCall::GetBadgeBackgroundColor {
            tab_id: optional_i64(args.first()),
        },
        "setBadgeTextColor" => ActionApiCall::SetBadgeTextColor {
            tab_id: optional_i64(args.first()),
            color: action_color(args.get(1)).ok_or_else(invalid)?,
        },
        "getBadgeTextColor" => ActionApiCall::GetBadgeTextColor {
            tab_id: optional_i64(args.first()),
        },
        "setIcon" => ActionApiCall::SetIcon {
            tab_id: optional_i64(args.first()),
            icon: action_icon(args.get(1)).ok_or_else(invalid)?,
        },
        "setTitle" => ActionApiCall::SetTitle {
            tab_id: optional_i64(args.first()),
            title: string_arg(args, 1).ok_or_else(invalid)?,
        },
        "getTitle" => ActionApiCall::GetTitle {
            tab_id: optional_i64(args.first()),
        },
        "setPopup" => ActionApiCall::SetPopup {
            tab_id: optional_i64(args.first()),
            popup: optional_string(args.get(1)).unwrap_or_default(),
        },
        "getPopup" => ActionApiCall::GetPopup {
            tab_id: optional_i64(args.first()),
        },
        "enable" => ActionApiCall::Enable {
            tab_id: optional_i64(args.first()),
        },
        "disable" => ActionApiCall::Disable {
            tab_id: optional_i64(args.first()),
        },
        "isEnabled" => ActionApiCall::IsEnabled {
            tab_id: optional_i64(args.first()),
        },
        "getUserSettings" => ActionApiCall::GetUserSettings,
        "openPopup" => ActionApiCall::OpenPopup {
            window_id: optional_i64(args.first()),
        },
        _ => return Err(invalid()),
    };
    Ok(ExtensionApiCall::Action(call))
}

// https://developer.chrome.com/docs/extensions/reference/api/notifications
fn parse_notifications(
    ctx: &Ctx<'_>,
    method: &str,
    args: &[Value],
) -> rquickjs::Result<ExtensionApiCall> {
    let invalid = || no_signature(ctx, "notifications", method);
    let call = match method {
        "create" => NotificationsApiCall::Create {
            notification_id: optional_string(args.first()),
            options: args
                .get(1)
                .and_then(|value| serde_json::from_value::<NotificationOptions>(value.clone()).ok())
                .ok_or_else(invalid)?,
        },
        "clear" => NotificationsApiCall::Clear {
            notification_id: string_arg(args, 0).ok_or_else(invalid)?,
        },
        "getPermissionLevel" => NotificationsApiCall::GetPermissionLevel,
        _ => return Err(invalid()),
    };
    Ok(ExtensionApiCall::Notifications(call))
}

// https://developer.chrome.com/docs/extensions/reference/api/tabs — a tab, window or frame id is a non-negative integral JavaScript number.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the binding validated the argument as a non-negative integral JavaScript number"
)]
fn js_u64(value: f64) -> u64 {
    value as u64
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "the binding validated the argument as an integral JavaScript number"
)]
fn js_i64(value: f64) -> i64 {
    value as i64
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the binding clamped the channel to 0..=255 before converting"
)]
fn js_u8(value: f64) -> u8 {
    value as u8
}

fn i64_arg(args: &[Value], index: usize) -> Option<i64> {
    args.get(index).and_then(Value::as_f64).map(js_i64)
}

fn optional_i64(value: Option<&Value>) -> Option<i64> {
    value.and_then(Value::as_f64).map(js_i64)
}

fn i64_list(value: Option<&Value>) -> Option<Vec<i64>> {
    match value {
        Some(Value::Number(number)) => Some(vec![js_i64(number.as_f64()?)]),
        Some(Value::Array(values)) => values
            .iter()
            .map(|value| value.as_f64().map(js_i64))
            .collect(),
        None | Some(_) => None,
    }
}

#[expect(
    clippy::option_option,
    reason = "an invalid filter and an absent filter are different answers"
)]
fn tab_status(value: Option<&Value>) -> Option<Option<TabStatus>> {
    match value {
        None | Some(Value::Null) => Some(None),
        Some(Value::String(name)) => TabStatus::parse(name).map(Some),
        Some(_) => None,
    }
}

fn tab_query(value: Option<&Value>) -> Option<TabQuery> {
    let object = match value {
        None | Some(Value::Null) => return Some(TabQuery::default()),
        Some(Value::Object(object)) => object,
        Some(_) => return None,
    };
    Some(TabQuery {
        active: optional_bool(object.get("active")),
        pinned: optional_bool(object.get("pinned")),
        audible: optional_bool(object.get("audible")),
        muted: optional_bool(object.get("muted")),
        highlighted: optional_bool(object.get("highlighted")),
        frozen: optional_bool(object.get("frozen")),
        discarded: optional_bool(object.get("discarded")),
        auto_discardable: optional_bool(object.get("autoDiscardable")),
        current_window: optional_bool(object.get("currentWindow")),
        last_focused_window: optional_bool(object.get("lastFocusedWindow")),
        status: tab_status(object.get("status"))?,
        title: optional_string(object.get("title")),
        url: match object.get("url") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::String(url)) => vec![url.clone()],
            Some(Value::Array(values)) => values
                .iter()
                .map(|value| value.as_str().map(str::to_owned))
                .collect::<Option<Vec<_>>>()?,
            Some(_) => return None,
        },
        group_id: optional_i64(object.get("groupId")),
        split_view_id: optional_i64(object.get("splitViewId")),
        window_id: optional_i64(object.get("windowId")),
        window_type: optional_string(object.get("windowType")),
        index: optional_i64(object.get("index")),
    })
}

fn tab_create_properties(value: Option<&Value>) -> Option<TabCreateProperties> {
    let object = match value {
        None | Some(Value::Null) => return Some(TabCreateProperties::default()),
        Some(Value::Object(object)) => object,
        Some(_) => return None,
    };
    Some(TabCreateProperties {
        window_id: optional_i64(object.get("windowId")),
        index: optional_i64(object.get("index")),
        url: optional_string(object.get("url")),
        active: optional_bool(object.get("active")),
        pinned: optional_bool(object.get("pinned")),
        opener_tab_id: optional_i64(object.get("openerTabId")),
    })
}

fn tab_update_properties(value: Option<&Value>) -> Option<TabUpdateProperties> {
    let object = match value {
        None | Some(Value::Null) => return Some(TabUpdateProperties::default()),
        Some(Value::Object(object)) => object,
        Some(_) => return None,
    };
    Some(TabUpdateProperties {
        url: optional_string(object.get("url")),
        active: optional_bool(object.get("active")),
        highlighted: optional_bool(object.get("highlighted")),
        pinned: optional_bool(object.get("pinned")),
        muted: optional_bool(object.get("muted")),
        opener_tab_id: optional_i64(object.get("openerTabId")),
        auto_discardable: optional_bool(object.get("autoDiscardable")),
    })
}

fn tab_message_options(value: Option<&Value>) -> Option<TabMessageOptions> {
    match value {
        None | Some(Value::Null) => Some(TabMessageOptions::default()),
        Some(Value::Object(object)) => Some(TabMessageOptions {
            frame_id: object.get("frameId").and_then(Value::as_f64).map(js_u64),
            document_id: optional_string(object.get("documentId")),
        }),
        Some(_) => None,
    }
}

fn tab_group_options(value: Option<&Value>) -> Option<TabGroupOptions> {
    let Some(Value::Object(object)) = value else {
        return None;
    };
    let create_properties = match object.get("createProperties") {
        None | Some(Value::Null) => None,
        Some(Value::Object(properties)) => Some(TabGroupCreateProperties {
            window_id: optional_i64(properties.get("windowId")),
        }),
        Some(_) => return None,
    };
    Some(TabGroupOptions {
        tab_ids: i64_list(object.get("tabIds"))?,
        group_id: optional_i64(object.get("groupId")),
        create_properties,
    })
}

fn tab_move_properties(value: Option<&Value>) -> Option<TabMoveProperties> {
    let Some(Value::Object(object)) = value else {
        return None;
    };
    Some(TabMoveProperties {
        window_id: optional_i64(object.get("windowId")),
        index: optional_i64(object.get("index"))?,
    })
}

fn parse_extension_namespace(
    ctx: &Ctx<'_>,
    method: &str,
    _args: &[Value],
) -> rquickjs::Result<ExtensionApiCall> {
    let call = match method {
        "isAllowedFileSchemeAccess" => ExtensionNamespaceApiCall::IsAllowedFileSchemeAccess,
        "isAllowedIncognitoAccess" => ExtensionNamespaceApiCall::IsAllowedIncognitoAccess,
        _ => return Err(no_signature(ctx, "extension", method)),
    };
    Ok(ExtensionApiCall::ExtensionNamespace(call))
}

fn image_format(value: Option<&Value>) -> Option<ImageFormat> {
    match value {
        None | Some(Value::Null) => Some(ImageFormat::Png),
        Some(Value::String(format)) => match format.as_str() {
            "png" => Some(ImageFormat::Png),
            "jpeg" => Some(ImageFormat::Jpeg),
            _ => None,
        },
        Some(_) => None,
    }
}

fn action_color(value: Option<&Value>) -> Option<ActionColor> {
    match value {
        Some(Value::Array(values)) => {
            let channels: Vec<u8> = values
                .iter()
                .map(|value| value.as_f64().map(|number| js_u8(number.clamp(0.0, 255.0))))
                .collect::<Option<Vec<_>>>()?;
            match channels.as_slice() {
                [red, green, blue] => Some(ActionColor::Rgba([*red, *green, *blue, 255])),
                [red, green, blue, alpha] => Some(ActionColor::Rgba([*red, *green, *blue, *alpha])),
                _ => None,
            }
        }
        Some(Value::String(color)) => Some(ActionColor::Css(color.clone())),
        None | Some(_) => None,
    }
}

fn action_icon(value: Option<&Value>) -> Option<ActionIcon> {
    let Some(Value::Object(object)) = value else {
        return None;
    };
    let path = match object.get("path") {
        None | Some(Value::Null) => None,
        Some(Value::String(path)) => Some(ActionIconPath::Single(path.clone())),
        Some(Value::Object(paths)) => Some(ActionIconPath::Sized(
            paths
                .iter()
                .map(|(size, path)| Some((size.clone(), path.as_str()?.to_owned())))
                .collect::<Option<BTreeMap<_, _>>>()?,
        )),
        Some(_) => return None,
    };
    Some(ActionIcon {
        path,
        image_data: object
            .get("imageData")
            .filter(|value| !value.is_null())
            .map(structured),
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

fn parse_scripting(
    ctx: &Ctx<'_>,
    method: &str,
    args: &[Value],
) -> rquickjs::Result<ExtensionApiCall> {
    let invalid = || no_signature(ctx, "scripting", method);
    let call = match method {
        "executeScript" => ScriptingApiCall::ExecuteScript(ScriptInjection {
            target: injection_target(args.first().and_then(|value| value.get("target")))
                .ok_or_else(invalid)?,
            files: string_list_opt(args.first().and_then(|value| value.get("files")))
                .ok_or_else(invalid)?,
            func: optional_string(args.first().and_then(|value| value.get("func"))),
            function: optional_string(args.first().and_then(|value| value.get("function"))),
            args: structured_list_opt(args.first().and_then(|value| value.get("args")))
                .ok_or_else(invalid)?,
            world: execution_world(args.first().and_then(|value| value.get("world")))
                .ok_or_else(invalid)?,
            inject_immediately: args
                .first()
                .and_then(|value| value.get("injectImmediately"))
                .and_then(Value::as_bool)
                .unwrap_or(false),
        }),
        "insertCSS" => {
            ScriptingApiCall::InsertCss(css_injection(args.first()).ok_or_else(invalid)?)
        }
        "removeCSS" => {
            ScriptingApiCall::RemoveCss(css_injection(args.first()).ok_or_else(invalid)?)
        }
        "registerContentScripts" => ScriptingApiCall::RegisterContentScripts {
            scripts: registered_content_scripts(args.first()).ok_or_else(invalid)?,
        },
        "getRegisteredContentScripts" => ScriptingApiCall::GetRegisteredContentScripts {
            ids: content_script_filter(args.first()).ok_or_else(invalid)?,
        },
        "updateContentScripts" => ScriptingApiCall::UpdateContentScripts {
            scripts: registered_content_scripts(args.first()).ok_or_else(invalid)?,
        },
        "unregisterContentScripts" => ScriptingApiCall::UnregisterContentScripts {
            ids: content_script_filter(args.first()).ok_or_else(invalid)?,
        },
        _ => return Err(invalid()),
    };
    Ok(ExtensionApiCall::Scripting(call))
}

fn parse_user_scripts(
    ctx: &Ctx<'_>,
    method: &str,
    args: &[Value],
) -> rquickjs::Result<ExtensionApiCall> {
    let invalid = || no_signature(ctx, "userScripts", method);
    let call = match method {
        "register" => UserScriptsApiCall::Register {
            scripts: registered_user_scripts(args.first()).ok_or_else(invalid)?,
        },
        "getScripts" => UserScriptsApiCall::GetScripts {
            ids: content_script_filter(args.first()).ok_or_else(invalid)?,
        },
        "unregister" => UserScriptsApiCall::Unregister {
            ids: content_script_filter(args.first()).ok_or_else(invalid)?,
        },
        "update" => UserScriptsApiCall::Update {
            scripts: registered_user_scripts(args.first()).ok_or_else(invalid)?,
        },
        "configureWorld" => UserScriptsApiCall::ConfigureWorld {
            properties: world_properties(args.first()).ok_or_else(invalid)?,
        },
        "getWorldConfigurations" => UserScriptsApiCall::GetWorldConfigurations,
        "resetWorldConfiguration" => UserScriptsApiCall::ResetWorldConfiguration {
            world_id: optional_string(args.first()),
        },
        "execute" => {
            UserScriptsApiCall::Execute(user_script_injection(args.first()).ok_or_else(invalid)?)
        }
        _ => return Err(invalid()),
    };
    Ok(ExtensionApiCall::UserScripts(call))
}

fn parse_offscreen(
    ctx: &Ctx<'_>,
    method: &str,
    args: &[Value],
) -> rquickjs::Result<ExtensionApiCall> {
    let invalid = || no_signature(ctx, "offscreen", method);
    let call = match method {
        "createDocument" => {
            let value = args.first().ok_or_else(invalid)?;
            OffscreenApiCall::CreateDocument {
                url: value
                    .get("url")
                    .and_then(|value| value.as_str().map(ToOwned::to_owned))
                    .ok_or_else(invalid)?,
                reasons: value
                    .get("reasons")
                    .and_then(|reasons| string_list(Some(reasons)))
                    .ok_or_else(invalid)?,
                justification: value
                    .get("justification")
                    .and_then(|value| value.as_str().map(ToOwned::to_owned))
                    .ok_or_else(invalid)?,
            }
        }
        "closeDocument" => OffscreenApiCall::CloseDocument,
        "hasDocument" => OffscreenApiCall::HasDocument,
        _ => return Err(invalid()),
    };
    Ok(ExtensionApiCall::Offscreen(call))
}

fn injection_target(value: Option<&Value>) -> Option<InjectionTarget> {
    let Value::Object(object) = value? else {
        return None;
    };
    Some(InjectionTarget {
        tab_id: object.get("tabId")?.as_i64()?,
        all_frames: optional_bool(object.get("allFrames")).unwrap_or(false),
        frame_ids: match object.get("frameIds") {
            None | Some(Value::Null) => None,
            Some(Value::Array(values)) => Some(
                values
                    .iter()
                    .map(Value::as_i64)
                    .collect::<Option<Vec<i64>>>()?,
            ),
            Some(_) => return None,
        },
        document_ids: match object.get("documentIds") {
            None | Some(Value::Null) => None,
            Some(Value::Array(values)) => Some(
                values
                    .iter()
                    .map(|value| value.as_str().map(ToOwned::to_owned))
                    .collect::<Option<Vec<String>>>()?,
            ),
            Some(_) => return None,
        },
    })
}

fn execution_world(value: Option<&Value>) -> Option<World> {
    match value {
        None | Some(Value::Null) => Some(World::Isolated),
        Some(Value::String(world)) if world == "ISOLATED" => Some(World::Isolated),
        Some(Value::String(world)) if world == "MAIN" => Some(World::Main),
        Some(_) => None,
    }
}

fn style_origin(value: Option<&Value>) -> Option<StyleOrigin> {
    match value {
        None | Some(Value::Null) => Some(StyleOrigin::Author),
        Some(Value::String(origin)) if origin == "AUTHOR" => Some(StyleOrigin::Author),
        Some(Value::String(origin)) if origin == "USER" => Some(StyleOrigin::User),
        Some(_) => None,
    }
}

fn css_injection(value: Option<&Value>) -> Option<CssInjection> {
    let value = value?;
    Some(CssInjection {
        target: injection_target(value.get("target"))?,
        css: optional_string(value.get("css")),
        files: string_list_opt(value.get("files"))?,
        origin: style_origin(value.get("origin"))?,
    })
}

#[expect(
    clippy::option_option,
    reason = "an absent property and a rejected property are different answers, so the outer Option reports a parse failure"
)]
fn string_list_opt(value: Option<&Value>) -> Option<Option<Vec<String>>> {
    match value {
        None | Some(Value::Null) => Some(None),
        Some(value) => Some(Some(string_list(Some(value))?)),
    }
}

#[expect(
    clippy::option_option,
    reason = "an absent property and a rejected property are different answers, so the outer Option reports a parse failure"
)]
fn structured_list_opt(value: Option<&Value>) -> Option<Option<Vec<StructuredValue>>> {
    match value {
        None | Some(Value::Null) => Some(None),
        Some(Value::Array(values)) => Some(Some(values.iter().map(structured).collect())),
        Some(_) => None,
    }
}

#[expect(
    clippy::option_option,
    reason = "an absent filter and a rejected filter are different answers, so the outer Option reports a parse failure"
)]
fn content_script_filter(value: Option<&Value>) -> Option<Option<Vec<String>>> {
    match value {
        None | Some(Value::Null) => Some(None),
        Some(Value::Object(object)) => match object.get("ids") {
            None | Some(Value::Null) => Some(None),
            Some(Value::Array(_)) => Some(Some(string_list(object.get("ids"))?)),
            Some(_) => None,
        },
        Some(_) => None,
    }
}

fn registered_content_scripts(value: Option<&Value>) -> Option<Vec<RegisteredContentScript>> {
    let Value::Array(values) = value? else {
        return None;
    };
    values
        .iter()
        .map(|value| {
            let Value::Object(object) = value else {
                return None;
            };
            Some(RegisteredContentScript {
                id: object.get("id")?.as_str()?.to_owned(),
                matches: string_list_opt(object.get("matches"))?,
                exclude_matches: string_list_opt(object.get("excludeMatches"))?,
                include_globs: string_list_opt(object.get("includeGlobs"))?,
                exclude_globs: string_list_opt(object.get("excludeGlobs"))?,
                js: string_list_opt(object.get("js"))?,
                css: string_list_opt(object.get("css"))?,
                all_frames: optional_bool(object.get("allFrames")),
                match_origin_as_fallback: optional_bool(object.get("matchOriginAsFallback")),
                run_at: match object.get("runAt") {
                    None | Some(Value::Null) => None,
                    Some(Value::String(run_at)) if run_at == "document_start" => {
                        Some(RunAt::DocumentStart)
                    }
                    Some(Value::String(run_at)) if run_at == "document_end" => {
                        Some(RunAt::DocumentEnd)
                    }
                    Some(Value::String(run_at)) if run_at == "document_idle" => {
                        Some(RunAt::DocumentIdle)
                    }
                    Some(_) => return None,
                },
                world: match object.get("world") {
                    None | Some(Value::Null) => None,
                    Some(Value::String(world)) if world == "ISOLATED" => Some(World::Isolated),
                    Some(Value::String(world)) if world == "MAIN" => Some(World::Main),
                    Some(_) => return None,
                },
                persist_across_sessions: optional_bool(object.get("persistAcrossSessions")),
            })
        })
        .collect()
}

fn registered_user_scripts(value: Option<&Value>) -> Option<Vec<RegisteredUserScript>> {
    let Value::Array(values) = value? else {
        return None;
    };
    values
        .iter()
        .map(|value| {
            let Value::Object(object) = value else {
                return None;
            };
            Some(RegisteredUserScript {
                id: object.get("id")?.as_str()?.to_owned(),
                matches: string_list_opt(object.get("matches"))?,
                exclude_matches: string_list_opt(object.get("excludeMatches"))?,
                include_globs: string_list_opt(object.get("includeGlobs"))?,
                exclude_globs: string_list_opt(object.get("excludeGlobs"))?,
                js: user_script_sources(object.get("js"))?,
                css: string_list_opt(object.get("css"))?,
                all_frames: optional_bool(object.get("allFrames")),
                match_origin_as_fallback: optional_bool(object.get("matchOriginAsFallback")),
                run_at: match object.get("runAt") {
                    None | Some(Value::Null) => None,
                    Some(Value::String(run_at)) if run_at == "document_start" => {
                        Some(RunAt::DocumentStart)
                    }
                    Some(Value::String(run_at)) if run_at == "document_end" => {
                        Some(RunAt::DocumentEnd)
                    }
                    Some(Value::String(run_at)) if run_at == "document_idle" => {
                        Some(RunAt::DocumentIdle)
                    }
                    Some(_) => return None,
                },
                world: match object.get("world") {
                    None | Some(Value::Null) => None,
                    Some(Value::String(world)) if world == "MAIN" => Some(UserScriptWorld::Main),
                    Some(Value::String(world)) if world == "USER_SCRIPT" => {
                        Some(UserScriptWorld::UserScript)
                    }
                    Some(_) => return None,
                },
                world_id: optional_string(object.get("worldId")),
            })
        })
        .collect()
}

#[expect(
    clippy::option_option,
    reason = "an absent `js` member and a rejected `js` member are different answers, so the outer Option reports a parse failure"
)]
fn user_script_sources(value: Option<&Value>) -> Option<Option<Vec<UserScriptSource>>> {
    match value {
        None | Some(Value::Null) => Some(None),
        Some(Value::Array(values)) => Some(Some(
            values
                .iter()
                .map(|value| {
                    let Value::Object(object) = value else {
                        return None;
                    };
                    Some(UserScriptSource {
                        code: optional_string(object.get("code")),
                        file: optional_string(object.get("file")),
                    })
                })
                .collect::<Option<Vec<_>>>()?,
        )),
        Some(_) => None,
    }
}

fn user_script_injection(value: Option<&Value>) -> Option<UserScriptInjection> {
    let value = value?;
    Some(UserScriptInjection {
        target: injection_target(value.get("target"))?,
        js: user_script_sources(value.get("js"))??,
        world_id: optional_string(value.get("worldId")),
    })
}

fn world_properties(value: Option<&Value>) -> Option<WorldProperties> {
    let Value::Object(object) = value? else {
        return None;
    };
    let world_id = optional_string(object.get("worldId")).filter(|world_id| !world_id.is_empty());
    Some(WorldProperties {
        csp: optional_string(object.get("csp")),
        messaging: optional_bool(object.get("messaging")).unwrap_or(false),
        world_id,
    })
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

fn parse_debugger(
    ctx: &Ctx<'_>,
    method: &str,
    args: &[Value],
) -> rquickjs::Result<ExtensionApiCall> {
    let invalid = || no_signature(ctx, "debugger", method);
    match method {
        "attach" => {
            let target = debuggee(args.first()).ok_or_else(invalid)?;
            let required_version = string_arg(args, 1).ok_or_else(invalid)?;
            Ok(ExtensionApiCall::Debugger(DebuggerApiCall::Attach {
                target,
                required_version,
            }))
        }
        "detach" => {
            let target = debuggee(args.first()).ok_or_else(invalid)?;
            Ok(ExtensionApiCall::Debugger(DebuggerApiCall::Detach {
                target,
            }))
        }
        "sendCommand" => {
            let target = debugger_session(args.first()).ok_or_else(invalid)?;
            let method = string_arg(args, 1).ok_or_else(invalid)?;
            let params = match args.get(2) {
                None | Some(Value::Null) => None,
                Some(value @ Value::Object(_)) => Some(structured(value)),
                Some(_) => return Err(invalid()),
            };
            Ok(ExtensionApiCall::Debugger(DebuggerApiCall::SendCommand {
                target,
                method,
                params,
            }))
        }
        "getTargets" => Ok(ExtensionApiCall::Debugger(DebuggerApiCall::GetTargets)),
        _ => Err(invalid()),
    }
}

fn debuggee(value: Option<&Value>) -> Option<Debuggee> {
    let object = object_fields(value)?;
    Some(Debuggee {
        tab_id: optional_i64_field(object.get("tabId"))?,
        extension_id: optional_string_field(object.get("extensionId"))?,
        target_id: optional_string_field(object.get("targetId"))?,
    })
}

fn debugger_session(value: Option<&Value>) -> Option<DebuggerSession> {
    let object = object_fields(value)?;
    Some(DebuggerSession {
        debuggee: debuggee(value)?,
        session_id: optional_string_field(object.get("sessionId"))?,
    })
}

fn parse_web_navigation(
    ctx: &Ctx<'_>,
    method: &str,
    args: &[Value],
) -> rquickjs::Result<ExtensionApiCall> {
    let invalid = || no_signature(ctx, "webNavigation", method);
    match method {
        "getFrame" => {
            let details = frame_details(args.first()).ok_or_else(invalid)?;
            Ok(ExtensionApiCall::WebNavigation(
                WebNavigationApiCall::GetFrame { details },
            ))
        }
        "getAllFrames" => {
            let details = frame_details(args.first()).ok_or_else(invalid)?;
            let tab_id = details.tab_id.ok_or_else(invalid)?;
            Ok(ExtensionApiCall::WebNavigation(
                WebNavigationApiCall::GetAllFrames { tab_id },
            ))
        }
        _ => Err(invalid()),
    }
}

fn frame_details(value: Option<&Value>) -> Option<GetFrameDetails> {
    let object = object_fields(value)?;
    Some(GetFrameDetails {
        document_id: optional_string_field(object.get("documentId"))?,
        tab_id: optional_i64_field(object.get("tabId"))?,
        frame_id: optional_i64_field(object.get("frameId"))?,
    })
}

fn parse_cookies(
    ctx: &Ctx<'_>,
    method: &str,
    args: &[Value],
) -> rquickjs::Result<ExtensionApiCall> {
    let invalid = || no_signature(ctx, "cookies", method);
    let call = match method {
        "get" => {
            let object = object_fields(args.first()).ok_or_else(invalid)?;
            CookiesApiCall::Get(CookieGetDetails {
                url: required_string(object.get("url")).ok_or_else(invalid)?,
                name: required_string(object.get("name")).ok_or_else(invalid)?,
                store_id: optional_string_field(object.get("storeId")).ok_or_else(invalid)?,
                partition_key: optional_partition_key(object.get("partitionKey"))
                    .ok_or_else(invalid)?,
            })
        }
        "getAll" => {
            let details = match args.first() {
                None | Some(Value::Null) => CookieGetAllDetails::default(),
                Some(_) => {
                    let object = object_fields(args.first()).ok_or_else(invalid)?;
                    CookieGetAllDetails {
                        url: optional_string_field(object.get("url")).ok_or_else(invalid)?,
                        name: optional_string_field(object.get("name")).ok_or_else(invalid)?,
                        domain: optional_string_field(object.get("domain")).ok_or_else(invalid)?,
                        path: optional_string_field(object.get("path")).ok_or_else(invalid)?,
                        secure: optional_bool_field(object.get("secure")).ok_or_else(invalid)?,
                        session: optional_bool_field(object.get("session")).ok_or_else(invalid)?,
                        store_id: optional_string_field(object.get("storeId"))
                            .ok_or_else(invalid)?,
                        partition_key: optional_partition_key(object.get("partitionKey"))
                            .ok_or_else(invalid)?,
                    }
                }
            };
            CookiesApiCall::GetAll(details)
        }
        "set" => {
            let object = object_fields(args.first()).ok_or_else(invalid)?;
            CookiesApiCall::Set(CookieSetDetails {
                url: required_string(object.get("url")).ok_or_else(invalid)?,
                name: required_string(object.get("name")).ok_or_else(invalid)?,
                value: required_string(object.get("value")).ok_or_else(invalid)?,
                domain: optional_string_field(object.get("domain")).ok_or_else(invalid)?,
                path: optional_string_field(object.get("path")).ok_or_else(invalid)?,
                secure: optional_bool_field(object.get("secure")).ok_or_else(invalid)?,
                http_only: optional_bool_field(object.get("httpOnly")).ok_or_else(invalid)?,
                same_site: optional_enum(object.get("sameSite")).ok_or_else(invalid)?,
                expiration_date: optional_number(object.get("expirationDate"))
                    .ok_or_else(invalid)?,
                store_id: optional_string_field(object.get("storeId")).ok_or_else(invalid)?,
                partition_key: optional_partition_key(object.get("partitionKey"))
                    .ok_or_else(invalid)?,
            })
        }
        "remove" => {
            let object = object_fields(args.first()).ok_or_else(invalid)?;
            CookiesApiCall::Remove(CookieRemoveDetails {
                url: required_string(object.get("url")).ok_or_else(invalid)?,
                name: required_string(object.get("name")).ok_or_else(invalid)?,
                store_id: optional_string_field(object.get("storeId")).ok_or_else(invalid)?,
                partition_key: optional_partition_key(object.get("partitionKey"))
                    .ok_or_else(invalid)?,
            })
        }
        "getAllCookieStores" => CookiesApiCall::GetAllCookieStores,
        _ => return Err(invalid()),
    };
    Ok(ExtensionApiCall::Cookies(call))
}

#[expect(
    clippy::option_option,
    reason = "the outer Option marks a supplied argument; the inner one a set field, so omitted and null both read as absent while a wrong type is a signature error"
)]
fn optional_partition_key(value: Option<&Value>) -> Option<Option<CookiePartitionKey>> {
    match value {
        None | Some(Value::Null) => Some(None),
        Some(Value::Object(object)) => Some(Some(CookiePartitionKey {
            top_level_site: optional_string_field(object.get("topLevelSite"))?,
            has_cross_site_ancestor: optional_bool_field(object.get("hasCrossSiteAncestor"))?,
        })),
        Some(_) => None,
    }
}

fn parse_tab_groups(
    ctx: &Ctx<'_>,
    method: &str,
    args: &[Value],
) -> rquickjs::Result<ExtensionApiCall> {
    let invalid = || no_signature(ctx, "tabGroups", method);
    let call = match method {
        "get" => TabGroupsApiCall::Get {
            group_id: i64_arg(args, 0).ok_or_else(invalid)?,
        },
        "query" => {
            let query = match args.first() {
                None | Some(Value::Null) => TabGroupQuery::default(),
                Some(_) => {
                    let object = object_fields(args.first()).ok_or_else(invalid)?;
                    TabGroupQuery {
                        collapsed: optional_bool_field(object.get("collapsed"))
                            .ok_or_else(invalid)?,
                        color: optional_enum(object.get("color")).ok_or_else(invalid)?,
                        title: optional_string_field(object.get("title")).ok_or_else(invalid)?,
                        window_id: optional_i64_field(object.get("windowId"))
                            .ok_or_else(invalid)?,
                        shared: optional_bool_field(object.get("shared")).ok_or_else(invalid)?,
                    }
                }
            };
            TabGroupsApiCall::Query { query }
        }
        "update" => {
            let object = object_fields(args.get(1)).ok_or_else(invalid)?;
            TabGroupsApiCall::Update {
                group_id: i64_arg(args, 0).ok_or_else(invalid)?,
                update: TabGroupUpdate {
                    collapsed: optional_bool_field(object.get("collapsed")).ok_or_else(invalid)?,
                    color: optional_enum(object.get("color")).ok_or_else(invalid)?,
                    title: optional_string_field(object.get("title")).ok_or_else(invalid)?,
                },
            }
        }
        "move" => {
            let object = object_fields(args.get(1)).ok_or_else(invalid)?;
            TabGroupsApiCall::Move {
                group_id: i64_arg(args, 0).ok_or_else(invalid)?,
                mov: TabGroupMove {
                    window_id: optional_i64_field(object.get("windowId")).ok_or_else(invalid)?,
                    index: required_i64(object.get("index")).ok_or_else(invalid)?,
                },
            }
        }
        _ => return Err(invalid()),
    };
    Ok(ExtensionApiCall::TabGroups(call))
}

fn object_fields(value: Option<&Value>) -> Option<&serde_json::Map<String, Value>> {
    match value? {
        Value::Object(object) => Some(object),
        _ => None,
    }
}

fn required_string(value: Option<&Value>) -> Option<String> {
    match value? {
        Value::String(value) => Some(value.clone()),
        _ => None,
    }
}

fn required_i64(value: Option<&Value>) -> Option<i64> {
    value?.as_i64()
}

#[expect(
    clippy::option_option,
    reason = "the outer Option marks a supplied argument; the inner one a set field, so omitted and null both read as absent while a wrong type is a signature error"
)]
fn optional_string_field(value: Option<&Value>) -> Option<Option<String>> {
    match value {
        None | Some(Value::Null) => Some(None),
        Some(Value::String(value)) => Some(Some(value.clone())),
        Some(_) => None,
    }
}

#[expect(
    clippy::option_option,
    reason = "the outer Option marks a supplied argument; the inner one a set field, so omitted and null both read as absent while a wrong type is a signature error"
)]
fn optional_i64_field(value: Option<&Value>) -> Option<Option<i64>> {
    match value {
        None | Some(Value::Null) => Some(None),
        Some(Value::Number(value)) => value.as_i64().map(Some),
        Some(_) => None,
    }
}

#[expect(
    clippy::option_option,
    reason = "the outer Option marks a supplied argument; the inner one a set field, so omitted and null both read as absent while a wrong type is a signature error"
)]
fn optional_number(value: Option<&Value>) -> Option<Option<f64>> {
    match value {
        None | Some(Value::Null) => Some(None),
        Some(Value::Number(value)) => value.as_f64().map(Some),
        Some(_) => None,
    }
}

#[expect(
    clippy::option_option,
    reason = "the outer Option marks a supplied argument; the inner one a set field, so omitted and null both read as absent while a wrong type is a signature error"
)]
fn optional_bool_field(value: Option<&Value>) -> Option<Option<bool>> {
    match value {
        None | Some(Value::Null) => Some(None),
        Some(Value::Bool(value)) => Some(Some(*value)),
        Some(_) => None,
    }
}

#[expect(
    clippy::option_option,
    reason = "the outer Option marks a supplied argument; the inner one a set field, so omitted and null both read as absent while a wrong type is a signature error"
)]
fn optional_enum<T: serde::de::DeserializeOwned>(value: Option<&Value>) -> Option<Option<T>> {
    match value {
        None | Some(Value::Null) => Some(None),
        Some(value) => serde_json::from_value(value.clone()).ok().map(Some),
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
