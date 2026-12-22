// https://w3c.github.io/webdriver-bidi/#module-log

use std::sync::Arc;
use std::time::Duration;

use bidi_protocol::log::{
    ConsoleLogEntry, ConsoleLogEntryType, Entry, JavascriptLogEntry, JavascriptLogEntryType, Level,
};
use bidi_protocol::script::{
    BigIntValue, BigIntValueType, BooleanValue, BooleanValueType, NullValue, NullValueType,
    NumberValue, NumberValueType, NumberValueValue, PrimitiveProtocolValue, Realm, RemoteValue,
    Source, SpecialNumber, StackTrace, StringValue, StringValueType, UndefinedValue,
    UndefinedValueType,
};
use bidi_protocol::{JsUint, Nullable};
use browser::{ConsoleLevel, FrameId, StackFrame, TabEvent, TabHandle, TabId};
use serde_json::{Value, json};
use tokio::sync::mpsc;

use crate::bidi::BidiState;
use crate::bidi::protocol::{browsing_context_id, runtime_js, user_context_id};
use crate::session::format_context_id;

// https://w3c.github.io/webdriver-bidi/#module-log
pub(crate) enum LogJob {
    Console { event: TabEvent, timestamp: u64 },
    Exception { event: TabEvent, timestamp: u64 },
}

impl LogJob {
    pub(crate) fn console(event: TabEvent, timestamp: u64) -> Self {
        Self::Console { event, timestamp }
    }

    pub(crate) fn exception(event: TabEvent, timestamp: u64) -> Self {
        Self::Exception { event, timestamp }
    }
}

// https://w3c.github.io/webdriver-bidi/#module-log — entries share one per-tab queue so serialization cannot fill the 256-entry tab subscriber channel and log order stays stable.
pub(crate) async fn forward_log_entries(
    state: Arc<BidiState>,
    tab: TabHandle,
    mut jobs: mpsc::UnboundedReceiver<LogJob>,
) {
    while let Some(job) = jobs.recv().await {
        match job {
            LogJob::Console { event, timestamp } => {
                forward_console_call(&state, tab.id(), &tab, event, timestamp).await;
            }
            LogJob::Exception { event, timestamp } => {
                forward_reported_error(&state, tab.id(), &tab, event, timestamp).await;
            }
        }
    }
}

// https://w3c.github.io/webdriver-bidi/#console-steps
pub(crate) async fn forward_console_call(
    state: &Arc<BidiState>,
    tab_id: TabId,
    tab: &TabHandle,
    event: TabEvent,
    timestamp: u64,
) {
    let TabEvent::Console {
        frame,
        level,
        args,
        stack,
        world,
    } = event
    else {
        return;
    };
    let Some((level, method)) = level_and_method(level) else {
        return;
    };
    let raw_args: Vec<Value> = serde_json::from_str(&args).unwrap_or_default();
    let args = serialize_args(tab, tab_id, frame, world.as_deref(), &raw_args).await;
    let realm = source_realm(state, tab_id, frame, world.as_deref()).await;
    let user_context = tab.user_context().clone();
    let entry = Entry::ConsoleLogEntry(ConsoleLogEntry {
        level,
        source: Source {
            realm,
            context: Some(browsing_context_id(tab_id, frame)),
            user_context: Some(user_context_id(&user_context)),
        },
        text: Nullable::Value(console_text(&args)),
        timestamp: JsUint::saturating(timestamp),
        stack_trace: Some(stack_trace(stack)),
        r#type: ConsoleLogEntryType::Console,
        method: method.to_owned(),
        args,
    });
    state.emit_or_buffer_log(tab_id, user_context, entry).await;
}

// https://w3c.github.io/webdriver-bidi/#error-reporting-steps
pub(crate) async fn forward_reported_error(
    state: &Arc<BidiState>,
    tab_id: TabId,
    tab: &TabHandle,
    event: TabEvent,
    timestamp: u64,
) {
    let TabEvent::ExceptionThrown {
        frame,
        text,
        filename,
        line,
        column,
        stack,
    } = event
    else {
        return;
    };
    let text = text.strip_prefix("Uncaught ").unwrap_or(&text).to_owned();
    let mut frames = stack;
    if frames.is_empty() && !filename.is_empty() {
        frames.push(StackFrame {
            function_name: String::new(),
            url: filename,
            line_number: line.saturating_sub(1),
            column_number: column.saturating_sub(1),
        });
    }
    let realm = source_realm(state, tab_id, frame, None).await;
    let user_context = tab.user_context().clone();
    let entry = Entry::JavascriptLogEntry(JavascriptLogEntry {
        level: Level::Error,
        source: Source {
            realm,
            context: Some(browsing_context_id(tab_id, frame)),
            user_context: Some(user_context_id(&user_context)),
        },
        text: Nullable::Value(text),
        timestamp: JsUint::saturating(timestamp),
        stack_trace: Some(stack_trace(frames)),
        r#type: JavascriptLogEntryType::Javascript,
    });
    state.emit_or_buffer_log(tab_id, user_context, entry).await;
}

// https://w3c.github.io/webdriver-bidi/#type-script-StackTrace
pub(crate) fn stack_trace(frames: Vec<StackFrame>) -> StackTrace {
    StackTrace {
        call_frames: frames
            .into_iter()
            .map(|frame| bidi_protocol::script::StackFrame {
                column_number: JsUint::from(frame.column_number),
                function_name: frame.function_name,
                line_number: JsUint::from(frame.line_number),
                url: frame.url,
            })
            .collect(),
    }
}

// https://w3c.github.io/webdriver-bidi/#get-the-source
async fn source_realm(
    state: &Arc<BidiState>,
    tab_id: TabId,
    frame: FrameId,
    world: Option<&str>,
) -> Realm {
    let mut realms = state.realms.lock().await;
    Realm(match world {
        Some(name) => realms.sandbox(tab_id, frame, name).0,
        None => realms.window(tab_id, frame).0,
    })
}

// https://w3c.github.io/webdriver-bidi/#console-steps
pub(crate) fn level_and_method(level: ConsoleLevel) -> Option<(Level, &'static str)> {
    Some(match level {
        ConsoleLevel::Log => (Level::Info, "log"),
        ConsoleLevel::Debug => (Level::Debug, "debug"),
        ConsoleLevel::Info => (Level::Info, "info"),
        ConsoleLevel::Warning => (Level::Warn, "warn"),
        ConsoleLevel::Error => (Level::Error, "error"),
        ConsoleLevel::Assert => (Level::Error, "assert"),
        ConsoleLevel::Trace => (Level::Debug, "trace"),
        ConsoleLevel::Dir => (Level::Info, "dir"),
        ConsoleLevel::DirXml => (Level::Info, "dirxml"),
        ConsoleLevel::Table => (Level::Info, "table"),
        ConsoleLevel::StartGroup => (Level::Info, "group"),
        ConsoleLevel::StartGroupCollapsed => (Level::Info, "groupCollapsed"),
        ConsoleLevel::EndGroup => (Level::Info, "groupEnd"),
        ConsoleLevel::Count => (Level::Info, "count"),
        ConsoleLevel::TimeLog => (Level::Info, "timeLog"),
        ConsoleLevel::TimeEnd => (Level::Info, "timeEnd"),
        ConsoleLevel::Clear => return None,
    })
}

// https://w3c.github.io/webdriver-bidi/#serialize-as-a-remote-value
async fn serialize_args(
    tab: &TabHandle,
    tab_id: TabId,
    frame: FrameId,
    world: Option<&str>,
    raw_args: &[Value],
) -> Vec<RemoteValue> {
    let mut args: Vec<RemoteValue> = raw_args.iter().map(primitive_remote_value).collect();
    let handles: Vec<(usize, &str)> = raw_args
        .iter()
        .enumerate()
        .filter_map(|(index, arg)| Some((index, arg.get("objectId")?.as_str()?)))
        .collect();
    if handles.is_empty() {
        return args;
    }
    let ids: Vec<&str> = handles.iter().map(|(_, id)| *id).collect();
    let runtime = runtime_js();
    let script = format!(
        "(() => {{ {runtime}\n\
         const ids = {ids};\n\
         const contextId = {context};\n\
         return JSON.stringify(ids.map(id => {{\n\
           if (!host.__tb_handles || !(id in host.__tb_handles)) return null;\n\
           try {{ return __tbBidi.serialize(host.__tb_handles[id], null, 0, contextId, 'none'); }}\n\
           catch (_) {{ return null; }}\n\
         }}));\n\
         }})()",
        ids = json!(ids),
        context = json!(format_context_id(tab_id, frame)),
    );
    let source = match world {
        Some(world) => browser::ScriptSource::Isolated {
            world,
            source: script.as_str(),
        },
        None => browser::ScriptSource::BrowserStrict(script.as_str()),
    };
    let serialized = tab
        .execute_script(browser::ExecuteScriptOptions {
            target: browser::ExecutionTarget::Frame(frame),
            source,
            timeout: Some(Duration::from_secs(5)),
        })
        .await;
    let Ok(browser::RemoteValue::String(json_text)) = serialized else {
        return args;
    };
    let values = match serde_json::from_str::<Value>(&json_text)
        .map_err(|error| error.to_string())
        .and_then(|value| {
            <Vec<Option<RemoteValue>> as bidi_protocol::FromValue>::from_value(&value)
                .map_err(|error| error.to_string())
        }) {
        Ok(values) => values,
        Err(error) => {
            logging::error!(target: "bidi", "console arguments are not RemoteValues: {error}");
            return args;
        }
    };
    for ((index, _), value) in handles.iter().zip(values) {
        if let (Some(value), Some(slot)) = (value, args.get_mut(*index)) {
            *slot = value;
        }
    }
    args
}

fn primitive(value: PrimitiveProtocolValue) -> RemoteValue {
    RemoteValue::PrimitiveProtocolValue(value)
}

pub(crate) fn remote_undefined() -> RemoteValue {
    primitive(PrimitiveProtocolValue::UndefinedValue(UndefinedValue {
        r#type: UndefinedValueType::Undefined,
    }))
}

fn remote_number(value: NumberValueValue) -> RemoteValue {
    primitive(PrimitiveProtocolValue::NumberValue(NumberValue {
        r#type: NumberValueType::Number,
        value,
    }))
}

// https://w3c.github.io/webdriver-bidi/#type-script-PrimitiveProtocolValue
fn special_number(text: &str) -> Option<SpecialNumber> {
    match text {
        "NaN" => Some(SpecialNumber::NaN),
        "-0" => Some(SpecialNumber::NegativeZero),
        "Infinity" => Some(SpecialNumber::Infinity),
        "-Infinity" => Some(SpecialNumber::NegativeInfinity),
        _ => None,
    }
}

// https://w3c.github.io/webdriver-bidi/#serialize-primitive-protocol-value
fn primitive_remote_value(val: &Value) -> RemoteValue {
    let typ = val
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("undefined");
    let unserializable = val.get("unserializableValue").and_then(Value::as_str);
    match typ {
        "boolean" => primitive(PrimitiveProtocolValue::BooleanValue(BooleanValue {
            r#type: BooleanValueType::Boolean,
            value: val.get("value").and_then(Value::as_bool).unwrap_or(false),
        })),
        "number" => match unserializable.and_then(special_number) {
            Some(special) => remote_number(NumberValueValue::SpecialNumber(special)),
            None => remote_number(NumberValueValue::Number(
                val.get("value").and_then(Value::as_f64).unwrap_or(0.0),
            )),
        },
        "string" => primitive(PrimitiveProtocolValue::StringValue(StringValue {
            r#type: StringValueType::String,
            value: val
                .get("value")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
        })),
        "bigint" => primitive(PrimitiveProtocolValue::BigIntValue(BigIntValue {
            r#type: BigIntValueType::Bigint,
            value: unserializable
                .unwrap_or("0")
                .trim_end_matches('n')
                .to_owned(),
        })),
        "symbol" => RemoteValue::SymbolRemoteValue(bidi_protocol::script::SymbolRemoteValue {
            r#type: bidi_protocol::script::SymbolRemoteValueType::Symbol,
            handle: None,
            internal_id: None,
        }),
        "function" => {
            RemoteValue::FunctionRemoteValue(bidi_protocol::script::FunctionRemoteValue {
                r#type: bidi_protocol::script::FunctionRemoteValueType::Function,
                handle: None,
                internal_id: None,
            })
        }
        "object" => match val.get("subtype").and_then(Value::as_str) {
            Some("null") => primitive(PrimitiveProtocolValue::NullValue(NullValue {
                r#type: NullValueType::Null,
            })),
            Some("array") => {
                RemoteValue::ArrayRemoteValue(bidi_protocol::script::ArrayRemoteValue {
                    r#type: bidi_protocol::script::ArrayRemoteValueType::Array,
                    handle: None,
                    internal_id: None,
                    value: None,
                })
            }
            Some("node") => RemoteValue::NodeRemoteValue(bidi_protocol::script::NodeRemoteValue {
                r#type: bidi_protocol::script::NodeRemoteValueType::Node,
                shared_id: None,
                handle: None,
                internal_id: None,
                value: None,
            }),
            _ => RemoteValue::ObjectRemoteValue(bidi_protocol::script::ObjectRemoteValue {
                r#type: bidi_protocol::script::ObjectRemoteValueType::Object,
                handle: None,
                internal_id: None,
                value: None,
            }),
        },
        _ => remote_undefined(),
    }
}

// https://w3c.github.io/webdriver-bidi/#console-steps
pub(crate) fn console_text(args: &[RemoteValue]) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut rest = args.iter();
    if let Some(RemoteValue::PrimitiveProtocolValue(PrimitiveProtocolValue::StringValue(first))) =
        args.first()
        && has_format_specifier(&first.value)
    {
        let _ = rest.next();
        parts.push(format_with(&first.value, &mut rest));
    }
    parts.extend(rest.map(arg_text));
    parts.join(" ")
}

// https://console.spec.whatwg.org/#formatting-specifiers
fn has_format_specifier(text: &str) -> bool {
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '%' && matches!(chars.peek(), Some('s' | 'd' | 'i' | 'f' | 'o' | 'O' | 'c')) {
            return true;
        }
    }
    false
}

// https://console.spec.whatwg.org/#formatter
fn format_with<'a>(format: &str, args: &mut impl Iterator<Item = &'a RemoteValue>) -> String {
    let mut out = String::new();
    let mut chars = format.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        let Some(&spec) = chars.peek() else {
            out.push(c);
            continue;
        };
        if !matches!(spec, 's' | 'd' | 'i' | 'f' | 'o' | 'O' | 'c') {
            out.push(c);
            continue;
        }
        let Some(arg) = args.next() else {
            out.push(c);
            continue;
        };
        let _ = chars.next();
        match spec {
            'd' | 'i' => out.push_str(&number_text(arg, true)),
            'f' => out.push_str(&number_text(arg, false)),
            'c' => {}
            _ => out.push_str(&arg_text(arg)),
        }
    }
    out
}

fn number_text(arg: &RemoteValue, integer: bool) -> String {
    match arg {
        RemoteValue::PrimitiveProtocolValue(PrimitiveProtocolValue::NumberValue(number)) => {
            match number.value {
                NumberValueValue::Number(value) if integer => format!("{}", value.trunc()),
                NumberValueValue::Number(value) => format!("{value}"),
                NumberValueValue::SpecialNumber(SpecialNumber::NegativeZero) => "0".to_owned(),
                NumberValueValue::SpecialNumber(special) => special.as_str().to_owned(),
            }
        }
        RemoteValue::PrimitiveProtocolValue(PrimitiveProtocolValue::BigIntValue(bigint))
            if integer =>
        {
            bigint.value.clone()
        }
        _ => "NaN".to_owned(),
    }
}

// https://w3c.github.io/webdriver-bidi/#console-steps
fn arg_text(val: &RemoteValue) -> String {
    match val {
        RemoteValue::PrimitiveProtocolValue(value) => match value {
            PrimitiveProtocolValue::StringValue(StringValue { value, .. })
            | PrimitiveProtocolValue::BigIntValue(BigIntValue { value, .. }) => value.clone(),
            PrimitiveProtocolValue::NumberValue(number) => match number.value {
                NumberValueValue::Number(value) => format!("{value}"),
                NumberValueValue::SpecialNumber(SpecialNumber::NegativeZero) => "0".to_owned(),
                NumberValueValue::SpecialNumber(special) => special.as_str().to_owned(),
            },
            PrimitiveProtocolValue::BooleanValue(boolean) => boolean.value.to_string(),
            PrimitiveProtocolValue::NullValue(_) => "null".to_owned(),
            PrimitiveProtocolValue::UndefinedValue(_) => "undefined".to_owned(),
        },
        RemoteValue::ArrayRemoteValue(array) => sized("Array", array.value.as_ref().map(Vec::len)),
        RemoteValue::ObjectRemoteValue(object) => {
            sized("Object", object.value.as_ref().map(Vec::len))
        }
        RemoteValue::SetRemoteValue(set) => sized("Set", set.value.as_ref().map(Vec::len)),
        RemoteValue::MapRemoteValue(map) => sized("Map", map.value.as_ref().map(Vec::len)),
        RemoteValue::SymbolRemoteValue(_) => "symbol".to_owned(),
        RemoteValue::FunctionRemoteValue(_) => "function".to_owned(),
        RemoteValue::RegExpRemoteValue(_) => "regexp".to_owned(),
        RemoteValue::DateRemoteValue(_) => "date".to_owned(),
        RemoteValue::WeakMapRemoteValue(_) => "weakmap".to_owned(),
        RemoteValue::WeakSetRemoteValue(_) => "weakset".to_owned(),
        RemoteValue::GeneratorRemoteValue(_) => "generator".to_owned(),
        RemoteValue::ErrorRemoteValue(_) => "error".to_owned(),
        RemoteValue::ProxyRemoteValue(_) => "proxy".to_owned(),
        RemoteValue::PromiseRemoteValue(_) => "promise".to_owned(),
        RemoteValue::TypedArrayRemoteValue(_) => "typedarray".to_owned(),
        RemoteValue::ArrayBufferRemoteValue(_) => "arraybuffer".to_owned(),
        RemoteValue::NodeListRemoteValue(_) => "nodelist".to_owned(),
        RemoteValue::HtmlCollectionRemoteValue(_) => "htmlcollection".to_owned(),
        RemoteValue::NodeRemoteValue(_) => "node".to_owned(),
        RemoteValue::WindowProxyRemoteValue(_) => "window".to_owned(),
    }
}

fn sized(name: &str, len: Option<usize>) -> String {
    match len {
        Some(len) => format!("{name}({len})"),
        None => name.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use bidi_protocol::script::RemoteValue;
    use browser::{ConsoleLevel, StackFrame};
    use serde_json::json;

    use super::{console_text, level_and_method, primitive_remote_value, stack_trace};
    use bidi_protocol::log::Level;

    fn values(raw: &serde_json::Value) -> Vec<RemoteValue> {
        bidi_protocol::FromValue::from_value(raw).expect("test values are RemoteValues")
    }

    // https://console.spec.whatwg.org/#method-attributes
    #[test]
    fn console_methods_match_the_console_spec() {
        assert_eq!(
            level_and_method(ConsoleLevel::TimeLog),
            Some((Level::Info, "timeLog"))
        );
        assert_eq!(
            level_and_method(ConsoleLevel::DirXml),
            Some((Level::Info, "dirxml"))
        );
        assert_eq!(
            level_and_method(ConsoleLevel::Warning),
            Some((Level::Warn, "warn"))
        );
        assert_eq!(
            level_and_method(ConsoleLevel::TimeEnd),
            Some((Level::Info, "timeEnd"))
        );
        assert_eq!(level_and_method(ConsoleLevel::Clear), None);
    }

    // https://w3c.github.io/webdriver-bidi/#type-script-StackFrame
    #[test]
    fn stack_frames_serialize_with_bidi_field_names() {
        let frames = vec![StackFrame {
            function_name: "foo".into(),
            url: "https://a.test/".into(),
            line_number: 4,
            column_number: 41,
        }];
        assert_eq!(
            bidi_protocol::ToValue::to_value(&stack_trace(frames)),
            json!({ "callFrames": [{
                "functionName": "foo",
                "url": "https://a.test/",
                "lineNumber": 4,
                "columnNumber": 41,
            }] })
        );
    }

    #[test]
    fn text_joins_primitives_and_summarises_objects() {
        let args = values(&json!([
            {"type": "string", "value": "test2: 0.1 ms"},
            {"type": "string", "value": "foo"},
            {"type": "array", "value": [{"type": "number", "value": 1}]},
            {"type": "number", "value": 42},
            {"type": "number", "value": "-0"},
            {"type": "undefined"},
            {"type": "error"},
        ]));
        assert_eq!(
            console_text(&args),
            "test2: 0.1 ms foo Array(1) 42 0 undefined error"
        );
    }

    #[test]
    fn text_applies_format_specifiers() {
        let args = values(&json!([
            {"type": "string", "value": "%s is %d years and %f%c!"},
            {"type": "string", "value": "Bob"},
            {"type": "number", "value": 42.7},
            {"type": "number", "value": 1.5},
            {"type": "string", "value": "color: red"},
            {"type": "object", "value": [["a", {"type": "number", "value": 1}]]},
        ]));
        assert_eq!(console_text(&args), "Bob is 42 years and 1.5! Object(1)");
        let unused = values(&json!([{"type": "string", "value": "100%s done"}]));
        assert_eq!(console_text(&unused), "100%s done");
    }

    #[test]
    fn primitives_keep_unserializable_numbers() {
        assert_eq!(
            bidi_protocol::ToValue::to_value(&primitive_remote_value(
                &json!({"type": "number", "unserializableValue": "-0"})
            )),
            json!({"type": "number", "value": "-0"})
        );
        assert_eq!(
            bidi_protocol::ToValue::to_value(&primitive_remote_value(
                &json!({"type": "object", "subtype": "null", "value": null})
            )),
            json!({"type": "null"})
        );
    }
}
