use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::time::Duration;

use browser::{
    ExecuteScriptOptions, ExecutionTarget, FrameId, RemoteValue, RunUntilJsTrueOptions,
    ScriptInstallTiming, TabError, TabEvent, TabHandle,
};
use cdp_protocol::Method;
use cdp_protocol::runtime as cdp;
use serde_json::{Value, json};
use tokio::sync::mpsc;

use crate::core::dispatch::{
    DispatchError, DispatchResult, evaluation_reply, immediate, isolated_world_of_handle,
    json_string, reply,
};
use crate::core::session::PageSession;

// https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-evaluate
const AWAIT_PROMISE_TIMEOUT: Duration = Duration::from_secs(30);

// https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-callFunctionOn
const MISSING_HANDLE: &str = "Could not find object with given id";

const MAX_COMPILED_SCRIPTS: usize = 256;

impl PageSession {
    pub(super) async fn runtime(
        &self,
        command: cdp::Command,
    ) -> Result<DispatchResult, DispatchError> {
        let tab = &self.tab;
        match command {
            cdp::Command::Enable(_) => {
                self.runtime_enable().await?;
                immediate::<cdp::EnableParams>(cdp::EnableResult {})
            }
            cdp::Command::Disable(_) => immediate::<cdp::DisableParams>(cdp::DisableResult {}),
            // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-runIfWaitingForDebugger — no target ever waits for a debugger
            cdp::Command::RunIfWaitingForDebugger(_) => {
                immediate::<cdp::RunIfWaitingForDebuggerParams>(
                    cdp::RunIfWaitingForDebuggerResult {},
                )
            }
            cdp::Command::Evaluate(params) => {
                let options = RuntimeOptions {
                    return_by_value: params.return_by_value.unwrap_or(false),
                    await_promise: params.await_promise.unwrap_or(false),
                    object_group: params.object_group.unwrap_or_default(),
                    context: params.context_id,
                    timeout: params.timeout.map(|timeout| timeout.0),
                    allow_unsafe_eval: params.allow_unsafe_eval_blocked_by_csp.unwrap_or(true),
                    activation: UserActivation::requested(params.user_gesture),
                };
                let source = RuntimeSource::Evaluate {
                    expression: params.expression,
                };
                self.evaluate::<cdp::EvaluateParams>(source, options).await
            }
            cdp::Command::CallFunctionOn(params) => {
                let options = RuntimeOptions {
                    return_by_value: params.return_by_value.unwrap_or(false),
                    await_promise: params.await_promise.unwrap_or(false),
                    object_group: params.object_group.unwrap_or_default(),
                    context: params.execution_context_id,
                    timeout: None,
                    allow_unsafe_eval: true,
                    activation: UserActivation::requested(params.user_gesture),
                };
                let source = RuntimeSource::CallFunctionOn {
                    declaration: params.function_declaration,
                    object_id: params.object_id.map(|id| id.0),
                    arguments: params.arguments.unwrap_or_default(),
                };
                self.evaluate::<cdp::CallFunctionOnParams>(source, options)
                    .await
            }
            // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-runScript
            cdp::Command::RunScript(params) => {
                let expression = self
                    .state()
                    .compiled_scripts
                    .get(&params.script_id)
                    .ok_or_else(|| DispatchError::Failed("unknown scriptId".to_owned()))?;
                let options = RuntimeOptions {
                    return_by_value: params.return_by_value.unwrap_or(false),
                    await_promise: params.await_promise.unwrap_or(false),
                    object_group: params.object_group.unwrap_or_default(),
                    context: params.execution_context_id,
                    timeout: None,
                    allow_unsafe_eval: true,
                    activation: UserActivation::Unchanged,
                };
                let source = RuntimeSource::Evaluate { expression };
                self.evaluate::<cdp::RunScriptParams>(source, options).await
            }
            cdp::Command::CompileScript(params) => {
                immediate::<cdp::CompileScriptParams>(self.compile_script(params).await?)
            }
            cdp::Command::GetProperties(params) => {
                immediate::<cdp::GetPropertiesParams>(properties(tab, &params).await?)
            }
            // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-addBinding
            cdp::Command::AddBinding(params) => {
                tab.add_binding(&params.name, ScriptInstallTiming::AlsoCurrentDocument)
                    .await
                    .map_err(|error| DispatchError::Failed(error.to_string()))?;
                immediate::<cdp::AddBindingParams>(cdp::AddBindingResult {})
            }
            // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-releaseObject
            cdp::Command::ReleaseObject(params) => {
                let script = RUNTIME_RELEASE.replace(
                    "__ARGS__",
                    &json!({"objectId": params.object_id.0}).to_string(),
                );
                execute_in(tab, isolated_world_of_handle(&params.object_id.0), &script).await?;
                immediate::<cdp::ReleaseObjectParams>(cdp::ReleaseObjectResult {})
            }
            // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-releaseObjectGroup
            cdp::Command::ReleaseObjectGroup(params) => {
                let script = RUNTIME_RELEASE.replace(
                    "__ARGS__",
                    &json!({"objectGroup": params.object_group}).to_string(),
                );
                execute_in(tab, None, &script).await?;
                immediate::<cdp::ReleaseObjectGroupParams>(cdp::ReleaseObjectGroupResult {})
            }
        }
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-enable
    async fn runtime_enable(&self) -> Result<(), DispatchError> {
        self.state().subscribe()?;
        let url = self
            .tab
            .document_url(FrameId::MAIN)
            .await
            .unwrap_or_default();
        self.state().report_frame_contexts(FrameId::MAIN, &url);
        let frames = self.tab.frames().await.unwrap_or_default();
        let mut state = self.state();
        for frame in frames.iter().filter(|frame| frame.id != FrameId::MAIN) {
            state.report_frame_contexts(frame.id, &frame.url);
        }
        Ok(())
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-compileScript
    async fn compile_script(
        &self,
        params: cdp::CompileScriptParams,
    ) -> Result<cdp::CompileScriptResult, DispatchError> {
        let check = format!(
            "(() => {{ try {{ new Function({}); return ''; }} catch (e) {{ return String(e && e.message ? e.message : e); }} }})()",
            json_string(&format!("{}\n", params.expression))
        );
        let error = match self
            .tab
            .execute_script(ExecuteScriptOptions {
                target: ExecutionTarget::MAIN,
                source: browser::ScriptSource::DriverEval(browser::DriverScript::new(&check)),
                timeout: None,
            })
            .await
        {
            Ok(RemoteValue::String(error)) if !error.is_empty() => error,
            Ok(_) => {
                let script_id = params
                    .persist_script
                    .then(|| self.state().compiled_scripts.insert(params.expression));
                return Ok(cdp::CompileScriptResult {
                    script_id,
                    exception_details: None,
                });
            }
            Err(error) => error.to_string(),
        };
        Ok(cdp::CompileScriptResult {
            script_id: None,
            exception_details: Some(cdp::ExceptionDetails {
                url: Some(params.source_url),
                ..exception_details(&error)
            }),
        })
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-evaluate
    async fn evaluate<M: EvaluationMethod>(
        &self,
        source: RuntimeSource,
        options: RuntimeOptions,
    ) -> Result<DispatchResult, DispatchError> {
        let tab = &self.tab;
        let (frame, context_world) = {
            let mut state = self.state();
            let resolved = state.contexts.resolve(options.context);
            state.begin_evaluation(resolved.0);
            resolved
        };
        let await_timeout = match options.timeout.filter(|millis| *millis > 0.0) {
            Some(millis) => Duration::try_from_secs_f64(millis / 1000.0)
                .map_err(|_| DispatchError::InvalidParams("timeout".to_owned()))?,
            None => AWAIT_PROMISE_TIMEOUT,
        };
        let isolated_world = context_world.or_else(|| source.isolated_world());
        let script = source.script(options.activation);
        let target = RuntimeTarget {
            tab,
            frame,
            isolated_world: isolated_world.as_deref(),
            allow_unsafe_eval: options.allow_unsafe_eval,
        };
        if !options.return_by_value && !options.await_promise {
            return evaluation_reply::<M>(
                frame,
                M::result(runtime_handle(&target, &script, &options.object_group).await?),
            );
        }
        let evaluation = NEXT_EVALUATION.fetch_add(1, Ordering::Relaxed);
        let eval_id = json_string(&evaluation.to_string());
        let return_by_value = options.return_by_value;
        let make = if return_by_value {
            "host.remoteObject(v, { __proto__: null, returnByValue: true })".to_owned()
        } else {
            format!(
                "{{ __proto__: null, value: host.remoteObject(v, {{ __proto__: null, objectGroup: {} }}) }}",
                json_string(&options.object_group)
            )
        };
        match schedule_runtime_slot(&target, &script, &make, &eval_id).await {
            Ok(RuntimeSchedule::Evaluation) => {}
            Ok(RuntimeSchedule::MissingHandle) => {
                return Err(DispatchError::Failed(MISSING_HANDLE.to_owned()));
            }
            Err(thrown) => return evaluation_reply::<M>(frame, M::result(thrown.into())),
        }
        match try_read_runtime_slot(tab, frame, &eval_id).await {
            Ok(Some(settled)) => {
                return evaluation_reply::<M>(
                    frame,
                    M::result(settled_evaluation(settled, return_by_value)?),
                );
            }
            Err(thrown) => return evaluation_reply::<M>(frame, M::result(thrown.into())),
            Ok(None) => {}
        }
        let tab = tab.clone();
        let outcome = async move {
            let evaluation =
                match wait_and_read_runtime_slot(&tab, frame, await_timeout, &eval_id).await {
                    Ok(settled) => settled_evaluation(settled, return_by_value)?,
                    Err(thrown) => thrown.into(),
                };
            reply::<M>(M::result(evaluation))
        };
        Ok(DispatchResult::DeferredEvaluation {
            frame,
            outcome: Box::pin(outcome),
        })
    }
}

// https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-compileScript
#[derive(Default)]
pub(in crate::core::session) struct CompiledScripts {
    expressions: HashMap<String, String>,
    order: VecDeque<String>,
}

impl CompiledScripts {
    fn get(&self, id: &cdp::ScriptId) -> Option<String> {
        self.expressions.get(&id.0).cloned()
    }

    fn insert(&mut self, expression: String) -> cdp::ScriptId {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        if self.order.len() >= MAX_COMPILED_SCRIPTS
            && let Some(oldest) = self.order.pop_front()
        {
            self.expressions.remove(&oldest);
        }
        let id = format!("script-{}", NEXT.fetch_add(1, Ordering::Relaxed));
        self.expressions.insert(id.clone(), expression);
        self.order.push_back(id.clone());
        cdp::ScriptId(id)
    }
}

static NEXT_EVALUATION: AtomicU64 = AtomicU64::new(1);

struct RuntimeOptions {
    return_by_value: bool,
    await_promise: bool,
    object_group: String,
    context: Option<cdp::ExecutionContextId>,
    timeout: Option<f64>,
    allow_unsafe_eval: bool,
    activation: UserActivation,
}

// https://html.spec.whatwg.org/multipage/interaction.html#activation-notification
#[derive(Clone, Copy, PartialEq, Eq)]
enum UserActivation {
    Unchanged,
    Notify,
}

impl UserActivation {
    fn requested(user_gesture: Option<bool>) -> Self {
        if user_gesture == Some(true) {
            Self::Notify
        } else {
            Self::Unchanged
        }
    }

    fn statement(self) -> &'static str {
        match self {
            Self::Unchanged => "",
            Self::Notify => "host.__tbActivateUser();",
        }
    }
}

enum RuntimeSource {
    Evaluate {
        expression: String,
    },
    CallFunctionOn {
        declaration: String,
        object_id: Option<String>,
        arguments: Vec<cdp::CallArgument>,
    },
}

impl RuntimeSource {
    fn isolated_world(&self) -> Option<String> {
        match self {
            Self::Evaluate { .. } => None,
            Self::CallFunctionOn { object_id, .. } => object_id
                .as_deref()
                .and_then(isolated_world_of_handle)
                .map(str::to_owned),
        }
    }

    fn script(self, activation: UserActivation) -> RuntimeScript {
        match self {
            Self::Evaluate { expression } => RuntimeScript {
                source: format!("host.evaluatePage({})", json_string(&expression)),
                missing: "false".to_owned(),
                activation,
            },
            Self::CallFunctionOn {
                declaration,
                object_id,
                arguments,
            } => {
                let missing = missing_handles_expression(object_id.as_deref(), &arguments);
                let receiver = object_id.map_or_else(
                    || "undefined".to_owned(),
                    |id| format!("host.__tb_handles[{}]", json_string(&id)),
                );
                RuntimeScript {
                    source: format!(
                        "host.apply(host.evaluatePage({}), {receiver}, {})",
                        json_string(&format!("({declaration})")),
                        arguments_expression(&arguments)
                    ),
                    missing,
                    activation,
                }
            }
        }
    }
}

struct RuntimeScript {
    source: String,
    missing: String,
    activation: UserActivation,
}

enum RuntimeSchedule {
    Evaluation,
    MissingHandle,
}

struct RuntimeTarget<'a> {
    tab: &'a TabHandle,
    frame: FrameId,
    isolated_world: Option<&'a str>,
    allow_unsafe_eval: bool,
}

impl RuntimeTarget<'_> {
    async fn execute(&self, script: &str) -> Result<RemoteValue, Thrown> {
        self.tab
            .execute_script(ExecuteScriptOptions {
                target: ExecutionTarget::Frame(self.frame),
                source: self.script_source(script),
                timeout: None,
            })
            .await
            .map_err(|error| Thrown(error.to_string()))
    }

    fn script_source<'a>(&'a self, script: &'a str) -> browser::ScriptSource<&'a str> {
        match self.isolated_world {
            Some(world) => browser::ScriptSource::Isolated {
                world,
                source: script,
            },
            None if !self.allow_unsafe_eval => browser::ScriptSource::BrowserStrict(script),
            None => browser::ScriptSource::DriverEval(browser::DriverScript::new(script)),
        }
    }
}

// https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-evaluate — evaluate, callFunctionOn, and runScript answer with the same result and exceptionDetails pair
struct Evaluation {
    result: cdp::RemoteObject,
    exception_details: Option<cdp::ExceptionDetails>,
}

trait EvaluationMethod: Method {
    fn result(evaluation: Evaluation) -> Self::Result;
}

impl EvaluationMethod for cdp::EvaluateParams {
    fn result(evaluation: Evaluation) -> cdp::EvaluateResult {
        cdp::EvaluateResult {
            result: evaluation.result,
            exception_details: evaluation.exception_details,
        }
    }
}

impl EvaluationMethod for cdp::CallFunctionOnParams {
    fn result(evaluation: Evaluation) -> cdp::CallFunctionOnResult {
        cdp::CallFunctionOnResult {
            result: evaluation.result,
            exception_details: evaluation.exception_details,
        }
    }
}

impl EvaluationMethod for cdp::RunScriptParams {
    fn result(evaluation: Evaluation) -> cdp::RunScriptResult {
        cdp::RunScriptResult {
            result: evaluation.result,
            exception_details: evaluation.exception_details,
        }
    }
}

// https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#type-ExceptionDetails
pub(in crate::core::session) fn next_exception_id() -> i64 {
    static NEXT: AtomicI64 = AtomicI64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

fn exception_details(text: &str) -> cdp::ExceptionDetails {
    cdp::ExceptionDetails {
        exception_id: next_exception_id(),
        text: text.to_owned(),
        line_number: 0,
        column_number: 0,
        script_id: None,
        url: None,
        stack_trace: None,
        exception: None,
        execution_context_id: None,
        exception_meta_data: None,
    }
}

fn undefined_object() -> cdp::RemoteObject {
    cdp::RemoteObject {
        r#type: cdp::RemoteObjectType::Undefined,
        subtype: None,
        class_name: None,
        value: None,
        unserializable_value: None,
        description: None,
        deep_serialized_value: None,
        object_id: None,
        preview: None,
        custom_preview: None,
    }
}

// https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#type-ExceptionDetails — text of an evaluation that threw or could not run
struct Thrown(String);

impl From<Thrown> for Evaluation {
    fn from(thrown: Thrown) -> Self {
        failed_evaluation(&thrown.0)
    }
}

fn failed_evaluation(text: &str) -> Evaluation {
    Evaluation {
        result: undefined_object(),
        exception_details: Some(exception_details(text)),
    }
}

fn remote_object(value: &Value) -> Result<cdp::RemoteObject, DispatchError> {
    <cdp::RemoteObject as cdp_protocol::FromValue>::from_value(value).map_err(|error| {
        DispatchError::HelperShape {
            helper: "Runtime",
            error,
        }
    })
}

fn settled_evaluation(settled: Value, return_by_value: bool) -> Result<Evaluation, DispatchError> {
    let result = if return_by_value {
        settled
    } else {
        let Value::Object(mut settled) = settled else {
            return Ok(failed_evaluation("unexpected script result"));
        };
        settled.remove("value").unwrap_or(Value::Null)
    };
    Ok(Evaluation {
        result: remote_object(&result)?,
        exception_details: None,
    })
}

async fn runtime_handle(
    target: &RuntimeTarget<'_>,
    script: &RuntimeScript,
    object_group: &str,
) -> Result<Evaluation, DispatchError> {
    let handle_script = RUNTIME_HANDLE
        .replace("__MISSING__", &script.missing)
        .replace("__ACTIVATION__", script.activation.statement())
        .replace("__GROUP__", &json_string(object_group))
        .replace("__SOURCE__", &script.source);
    let value = match target.execute(&handle_script).await {
        Ok(value) => value,
        Err(thrown) => return Ok(thrown.into()),
    };
    let RemoteValue::String(text) = value else {
        return Ok(failed_evaluation("unexpected script result"));
    };
    if text == "missing-handle" {
        return Err(DispatchError::Failed(MISSING_HANDLE.to_owned()));
    }
    let Ok(parsed) = serde_json::from_str::<Value>(&text) else {
        return Ok(failed_evaluation("unexpected script result"));
    };
    Ok(Evaluation {
        result: remote_object(&parsed)?,
        exception_details: None,
    })
}

async fn schedule_runtime_slot(
    target: &RuntimeTarget<'_>,
    script: &RuntimeScript,
    make: &str,
    id: &str,
) -> Result<RuntimeSchedule, Thrown> {
    let schedule = RUNTIME_SCHEDULE
        .replace("__MISSING__", &script.missing)
        .replace("__ACTIVATION__", script.activation.statement())
        .replace("__ID__", id)
        .replace("__MAKE__", make)
        .replace("__SOURCE__", &script.source);
    match target.execute(&schedule).await? {
        RemoteValue::String(text) if text == "missing-handle" => Ok(RuntimeSchedule::MissingHandle),
        _ => Ok(RuntimeSchedule::Evaluation),
    }
}

async fn try_read_runtime_slot(
    tab: &TabHandle,
    frame: FrameId,
    id: &str,
) -> Result<Option<Value>, Thrown> {
    let read = RUNTIME_READ.replace("__ID__", id);
    let value = tab
        .execute_script(ExecuteScriptOptions {
            target: ExecutionTarget::Frame(frame),
            source: browser::ScriptSource::BrowserStrict(&read),
            timeout: None,
        })
        .await
        .map_err(|error| Thrown(error.to_string()))?;
    let RemoteValue::String(text) = value else {
        return Err(Thrown("unexpected script result".to_owned()));
    };
    let Ok(parsed) = serde_json::from_str::<Value>(&text) else {
        return Err(Thrown("unexpected script result".to_owned()));
    };
    if parsed.get("destroyed").and_then(Value::as_bool) == Some(true) {
        return Err(Thrown("execution context was destroyed".to_owned()));
    }
    if parsed.get("pending").and_then(Value::as_bool) == Some(true) {
        return Ok(None);
    }
    if let Some(error) = parsed.get("error").and_then(Value::as_str) {
        return Err(Thrown(error.to_owned()));
    }
    Ok(Some(parsed))
}

async fn wait_and_read_runtime_slot(
    tab: &TabHandle,
    frame: FrameId,
    timeout: Duration,
    id: &str,
) -> Result<Value, Thrown> {
    let ready = format!("!host.__tbEvaluationPending({id})");
    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-callFunctionOn
    let mut events = tab.subscribe().ok();
    let run = tab.run_until_js_true(RunUntilJsTrueOptions {
        target: ExecutionTarget::Frame(frame),
        source: browser::ScriptSource::BrowserStrict(&ready),
        timeout: Some(timeout),
    });
    tokio::pin!(run);
    let settled = loop {
        tokio::select! {
            biased;
            result = &mut run => break result,
            event = next_tab_event(&mut events) => match event {
                Some(TabEvent::Navigated { .. }) if frame == FrameId::MAIN => {
                    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-callFunctionOn — a result that settled before the navigation is still the reply the client is owed; only an unfinished evaluation is destroyed.
                    return match try_read_runtime_slot(tab, frame, id).await {
                        Ok(Some(parsed)) => Ok(parsed),
                        _ => Err(Thrown("execution context was destroyed".to_owned())),
                    };
                }
                Some(_) => {}
                None => events = None,
            },
        }
    };
    match settled {
        Ok(true) => {}
        // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-callFunctionOn — a navigation settles the wait early, and a result that settled before it is still the reply the client is owed; only the wait that ran out of time is a timeout.
        Ok(false) => match try_read_runtime_slot(tab, frame, id).await {
            Ok(Some(parsed)) => return Ok(parsed),
            Err(thrown) => return Err(thrown),
            Ok(None) => {
                cancel_evaluation(tab, frame, id).await;
                return Err(Thrown("awaitPromise timed out".to_owned()));
            }
        },
        Err(error) => return Err(Thrown(error.to_string())),
    }
    match try_read_runtime_slot(tab, frame, id).await? {
        Some(parsed) => Ok(parsed),
        None => Err(Thrown("unexpected script result".to_owned())),
    }
}

async fn next_tab_event(receiver: &mut Option<mpsc::Receiver<TabEvent>>) -> Option<TabEvent> {
    match receiver {
        Some(receiver) => receiver.recv().await,
        None => std::future::pending().await,
    }
}

async fn cancel_evaluation(tab: &TabHandle, frame: FrameId, id: &str) {
    let cancel = format!("(() => {{ host.__tbCancelEvaluation({id}); }})()");
    if let Err(error) = tab
        .execute_script(ExecuteScriptOptions {
            target: ExecutionTarget::Frame(frame),
            source: browser::ScriptSource::BrowserStrict(&cancel),
            timeout: None,
        })
        .await
    {
        logging::warn!(target: "cdp", "cancelling a timed-out evaluation failed: {error}");
    }
}

async fn execute_in(
    tab: &TabHandle,
    world: Option<&str>,
    script: &str,
) -> Result<RemoteValue, DispatchError> {
    let source = match world {
        Some(world) => browser::ScriptSource::Isolated {
            world,
            source: script,
        },
        None => browser::ScriptSource::BrowserStrict(script),
    };
    tab.execute_script(ExecuteScriptOptions {
        target: ExecutionTarget::MAIN,
        source,
        timeout: None,
    })
    .await
    .map_err(|error: TabError| DispatchError::Failed(error.to_string()))
}

// https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-getProperties
async fn properties(
    tab: &TabHandle,
    params: &cdp::GetPropertiesParams,
) -> Result<cdp::GetPropertiesResult, DispatchError> {
    if params.object_id.0.is_empty() {
        return Err(DispatchError::InvalidParams("objectId".to_owned()));
    }
    let script = get_properties_script(params);
    let value = execute_in(tab, isolated_world_of_handle(&params.object_id.0), &script).await?;
    let RemoteValue::String(text) = value else {
        return Err(DispatchError::BadHelperReply("browser"));
    };
    let reply: Value =
        serde_json::from_str(&text).map_err(|error| DispatchError::Failed(error.to_string()))?;
    match reply.get("ok").and_then(Value::as_bool) {
        Some(true) => <cdp::GetPropertiesResult as cdp_protocol::FromValue>::from_value(
            reply.get("value").unwrap_or(&Value::Null),
        )
        .map_err(|error| DispatchError::HelperShape {
            helper: "Runtime.getProperties",
            error,
        }),
        Some(false) => Err(DispatchError::Failed(
            reply
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("Runtime.getProperties failed")
                .to_owned(),
        )),
        None => Err(DispatchError::Failed(
            "Runtime.getProperties returned a malformed reply".into(),
        )),
    }
}

fn get_properties_script(params: &cdp::GetPropertiesParams) -> String {
    let arguments = json!({
        "objectId": params.object_id.0,
        "objectGroup": "",
        "ownProperties": params.own_properties.unwrap_or(false),
        "nonIndexedPropertiesOnly": params.non_indexed_properties_only.unwrap_or(false),
        "accessorPropertiesOnly": params.accessor_properties_only.unwrap_or(false),
        "generatePreview": params.generate_preview.unwrap_or(false),
    });
    RUNTIME_GET_PROPERTIES.replace("__ARGS__", &arguments.to_string())
}

fn arguments_expression(arguments: &[cdp::CallArgument]) -> String {
    let parts: Vec<String> = arguments.iter().map(argument_expression).collect();
    format!("[{}]", parts.join(", "))
}

fn missing_handles_expression(object_id: Option<&str>, arguments: &[cdp::CallArgument]) -> String {
    let checks: Vec<String> = object_id
        .into_iter()
        .chain(
            arguments
                .iter()
                .filter_map(|argument| argument.object_id.as_ref().map(|id| id.0.as_str())),
        )
        .map(|id| format!("host.__tb_handles[{}] === undefined", json_string(id)))
        .collect();
    if checks.is_empty() {
        "false".to_owned()
    } else {
        checks.join(" || ")
    }
}

// https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#type-CallArgument
fn argument_expression(argument: &cdp::CallArgument) -> String {
    if let Some(object_id) = &argument.object_id {
        return format!("host.__tb_handles[{}]", json_string(&object_id.0));
    }
    if let Some(value) = &argument.unserializable_value {
        return unserializable_literal(&value.0);
    }
    argument
        .value
        .as_ref()
        .map_or_else(|| "undefined".to_owned(), Value::to_string)
}

// https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#type-UnserializableValue
fn unserializable_literal(value: &str) -> String {
    match value {
        "NaN" | "Infinity" | "-Infinity" | "-0" => value.to_owned(),
        _ => match value.strip_suffix('n') {
            Some(digits) if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) => {
                value.to_owned()
            }
            _ => "undefined".to_owned(),
        },
    }
}

const RUNTIME_SCHEDULE: &str = r#"(() => {
  if (__MISSING__) return "missing-handle";
  __ACTIVATION__
  const settle = (id, make) => {
    let text;
    try { text = host.stringify(make()); }
    catch (e) { text = host.stringify({ __proto__: null, error: String((e && e.message) || e) }); }
    host.__tbCompleteEvaluation(id, text);
  };
  const id = __ID__;
  const promise = Promise.resolve((__SOURCE__));
  host.__tbBeginEvaluation(id);
  promise.then(
    (v) => settle(id, () => (__MAKE__)),
    (e) => settle(id, () => ({ __proto__: null, error: String((e && e.message) || e) })),
  );
  return "scheduled";
})()"#;

const RUNTIME_HANDLE: &str = r#"(() => {
  if (__MISSING__) return "missing-handle";
  __ACTIVATION__
  const v = (__SOURCE__);
  return host.stringify(host.remoteObject(v, { __proto__: null, objectGroup: __GROUP__ }));
})()"#;

// https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-evaluate — replies live outside the realm: a document.open() step replaces it mid-evaluation.
const RUNTIME_READ: &str = "host.__tbTakeEvaluation(__ID__)";

const RUNTIME_RELEASE: &str = r#"(() => {
  const args = __ARGS__;
  if (args.objectGroup !== undefined) host.__tb_release_group(args.objectGroup);
  else host.__tb_release_handle(args.objectId);
  return "released";
})()"#;

const RUNTIME_GET_PROPERTIES: &str = r#"(() => {
  const args = __ARGS__;
  const objectId = args.objectId;
  if (!(objectId in host.__tb_handles))
    return host.stringify({ __proto__: null, ok: false, error: "Could not find object with given id" });
  const target = host.__tb_handles[objectId];
  const ownProperties = args.ownProperties;
  const accessorsOnly = args.accessorPropertiesOnly;
  const generatePreview = args.generatePreview;
  const remote = (value, preview) => host.remoteObject(value, {
    __proto__: null,
    objectGroup: args.objectGroup,
    generatePreview: preview,
  });
  const result = [];
  const pushDescriptor = (name, descriptor, symbol, isOwn) => {
    const accessor = !('value' in descriptor);
    if (accessorsOnly && !accessor) return;
    const entry = { __proto__: null,
      name: name,
      configurable: !!descriptor.configurable,
      enumerable: !!descriptor.enumerable,
    };
    if (symbol) entry.symbol = remote(symbol, false);
    if (accessor) {
      if (descriptor.get) entry.get = remote(descriptor.get, false);
      if (descriptor.set) entry.set = remote(descriptor.set, false);
    } else {
      entry.value = remote(descriptor.value, generatePreview);
      entry.writable = !!descriptor.writable;
    }
    if (!ownProperties) entry.isOwn = isOwn;
    result[result.length] = entry;
  };
  const seenNames = { __proto__: null };
  const seenSymbols = new host.__tb_set();
  for (let object = target; object !== null && object !== undefined;
       object = host.__tb_getPrototypeOf(object)) {
    const isOwn = object === target;
    const names = host.__tb_getOwnPropertyNames(object);
    for (let index = 0; index < names.length; index++) {
      const name = names[index];
      if (seenNames[name]) continue;
      seenNames[name] = true;
      const descriptor = host.__tb_getOwnPropertyDescriptor(object, name);
      if (descriptor) pushDescriptor(name, descriptor, null, isOwn);
    }
    const symbols = host.__tb_getOwnPropertySymbols(object);
    for (let index = 0; index < symbols.length; index++) {
      const symbol = symbols[index];
      if (host.apply(host.__tb_set_has, seenSymbols, [symbol])) continue;
      host.apply(host.__tb_set_add, seenSymbols, [symbol]);
      const descriptor = host.__tb_getOwnPropertyDescriptor(object, symbol);
      if (descriptor) {
        const name = host.apply(host.__tb_symbolToString, symbol, []);
        pushDescriptor(name, descriptor, symbol, isOwn);
      }
    }
    if (ownProperties) break;
  }
  const internal = [];
  if (!accessorsOnly) {
    internal[internal.length] = { __proto__: null,
      name: "[[Prototype]]",
      value: remote(host.__tb_getPrototypeOf(target), false),
    };
  }
  return host.stringify({ __proto__: null, ok: true, value: {
    __proto__: null,
    result: result,
    internalProperties: internal,
  }});
})()"#;
