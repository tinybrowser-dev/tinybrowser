// https://w3c.github.io/webdriver-bidi/#module-script

use crate::bidi::protocol::encode;
use std::sync::Arc;
use std::time::Duration;

use bidi_protocol::script::{
    AddPreloadScriptParameters, AddPreloadScriptResult, CallFunctionParameters, ChannelValue,
    DisownParameters, EvaluateParameters, EvaluationResult, GetRealmsParameters, GetRealmsResult,
    PreloadScript, RemovePreloadScriptParameters, ResultOwnership, SerializationOptions,
    SerializationOptionsIncludeShadowTree, Target,
};
use bidi_protocol::{EmptyResult, Nullable};
use browser::{FrameId, RemoteValue, ScriptInstallTiming, TabHandle, TabId, UserContextId};
use serde_json::{Value, json};

use crate::bidi::browsing_context::{resolve_context, resolve_user_contexts};
use crate::bidi::protocol::{BidiError, BidiResult, runtime_js};
use crate::bidi::{BIDI_CHANNEL_BINDING, BidiState, realm};
use crate::session::{PreloadScriptEntry, format_context_id, random_id};

// https://w3c.github.io/webdriver-bidi/#module-script
pub(crate) async fn dispatch(
    state: &Arc<BidiState>,
    command: bidi_protocol::script::Command,
) -> BidiResult<Value> {
    match command {
        bidi_protocol::script::Command::Evaluate(params) => encode(evaluate(state, params).await),
        bidi_protocol::script::Command::CallFunction(params) => {
            encode(call_function(state, params).await)
        }
        bidi_protocol::script::Command::AddPreloadScript(params) => {
            encode(add_preload_script(state, params).await)
        }
        bidi_protocol::script::Command::RemovePreloadScript(params) => {
            encode(remove_preload_script(state, params).await)
        }
        bidi_protocol::script::Command::Disown(params) => encode(disown(state, params).await),
        bidi_protocol::script::Command::GetRealms(params) => {
            encode(get_realms(state, params).await)
        }
    }
}

struct ResolvedTarget {
    tab: Option<TabHandle>,
    frame: FrameId,
    context: String,
    sandbox: Option<String>,
    realm: String,
    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/service_worker/service_worker_task_queue.cc — a service worker realm has no tab, so evaluation goes to the worker broker
    service_worker: Option<u64>,
}

impl ResolvedTarget {
    fn context(&self) -> &str {
        &self.context
    }

    fn realm(&self) -> &str {
        &self.realm
    }

    async fn execute(
        &self,
        state: &Arc<BidiState>,
        source: browser::ScriptSource<&str>,
        timeout: Duration,
    ) -> Result<RemoteValue, BidiError> {
        if let Some(worker) = self.service_worker {
            state
                .browser
                .execute_extension_worker_script(worker, source.into_owned(), Some(timeout))
                .await
                .map_err(|err| BidiError::unknown_error(err.to_string()))
        } else {
            let tab = self
                .tab
                .as_ref()
                .ok_or_else(|| BidiError::no_such_frame("realm has no context".to_owned()))?;
            tab.execute_script(browser::ExecuteScriptOptions {
                frame: self.frame,
                source,
                timeout: Some(timeout),
            })
            .await
            .map_err(|err| BidiError::unknown_error(err.to_string()))
        }
    }
}

// https://w3c.github.io/webdriver-bidi/#get-a-realm-from-a-target
async fn resolve_target(
    state: &Arc<BidiState>,
    target: &Target,
) -> Result<ResolvedTarget, BidiError> {
    match target {
        Target::RealmTarget(target) => {
            let realm = target.realm.0.as_str();
            let found = state.realms.lock().await.resolve(realm);
            let Some(found) = found else {
                return Err(BidiError::no_such_frame(format!("unknown realm: {realm}")));
            };
            match found {
                realm::RealmTarget::Document {
                    tab,
                    frame,
                    sandbox,
                } => {
                    let tab = state
                        .browser
                        .tab(tab)
                        .map_err(|_| BidiError::no_such_frame(format!("unknown realm: {realm}")))?;
                    let context = format_context_id(tab.id(), frame);
                    Ok(ResolvedTarget {
                        tab: Some(tab),
                        frame,
                        context,
                        sandbox,
                        realm: realm.to_owned(),
                        service_worker: None,
                    })
                }
                realm::RealmTarget::ServiceWorker { worker } => Ok(ResolvedTarget {
                    tab: None,
                    frame: FrameId::worker(worker),
                    context: String::new(),
                    sandbox: None,
                    realm: realm.to_owned(),
                    service_worker: Some(worker),
                }),
            }
        }
        Target::ContextTarget(target) => {
            let context = target.context.0.as_str();
            let sandbox = target.sandbox.as_deref().filter(|name| !name.is_empty());
            let (tab, frame) = resolve_context(state, context).await?;
            // https://w3c.github.io/webdriver-bidi/#get-or-create-a-sandbox-realm
            let (realm, created) = {
                let mut realms = state.realms.lock().await;
                match sandbox {
                    Some(name) => realms.sandbox(tab.id(), frame, name),
                    None => realms.window(tab.id(), frame),
                }
            };
            if created {
                realm::emit_created(state, &tab, frame, &realm, sandbox).await;
            }
            Ok(ResolvedTarget {
                tab: Some(tab),
                frame,
                context: context.to_owned(),
                sandbox: sandbox.map(str::to_owned),
                realm,
                service_worker: None,
            })
        }
    }
}

// https://w3c.github.io/webdriver-bidi/#type-script-ResultOwnership
fn ownership(ownership: Option<ResultOwnership>) -> &'static str {
    ownership.unwrap_or(ResultOwnership::None).as_str()
}

// https://w3c.github.io/webdriver-bidi/#type-script-SerializationOptions
pub(crate) struct SerializationDefaults {
    pub(crate) max_object_depth: Value,
    pub(crate) max_dom_depth: Value,
    pub(crate) include_shadow_tree: &'static str,
}

// https://w3c.github.io/webdriver-bidi/#type-script-SerializationOptions
pub(crate) fn serialization_options(
    options: Option<&SerializationOptions>,
) -> SerializationDefaults {
    let depth = |depth: Option<&Nullable<bidi_protocol::JsUint>>, default: Value| match depth {
        None => default,
        Some(Nullable::Null) => Value::Null,
        Some(Nullable::Value(depth)) => json!(depth.get()),
    };
    SerializationDefaults {
        max_object_depth: depth(
            options.and_then(|options| options.max_object_depth.as_ref()),
            Value::Null,
        ),
        max_dom_depth: depth(
            options.and_then(|options| options.max_dom_depth.as_ref()),
            json!(0),
        ),
        include_shadow_tree: options
            .and_then(|options| options.include_shadow_tree)
            .unwrap_or(SerializationOptionsIncludeShadowTree::None)
            .as_str(),
    }
}

fn local_values_json<T: bidi_protocol::ToValue + ?Sized>(values: &T) -> Value {
    values.to_value()
}

// https://w3c.github.io/webdriver-bidi/#command-script-evaluate
pub(crate) async fn evaluate(
    state: &Arc<BidiState>,
    params: EvaluateParameters,
) -> BidiResult<EvaluationResult> {
    let ownership = ownership(params.result_ownership);
    let SerializationDefaults {
        max_object_depth,
        max_dom_depth,
        include_shadow_tree,
    } = serialization_options(params.serialization_options.as_ref());
    let user_activation = params.user_activation.unwrap_or(false);
    let resolved = resolve_target(state, &params.target).await?;
    // https://w3c.github.io/webdriver-bidi/#command-script-evaluate — the Bidi channel binding is a document channel; a worker uses the bridge host directly.
    if let Some(tab) = &resolved.tab {
        let _ = tab
            .add_binding(
                BIDI_CHANNEL_BINDING,
                ScriptInstallTiming::AlsoCurrentDocument,
            )
            .await;
    }

    let slot_id = {
        let mut guard = state.sessions.lock().await;
        guard.next_call_slot()
    };
    let runtime = runtime_js();
    let run_script = format!(
        "(() => {{ {runtime}\n\
         if (!host.__tbBidiSlots) host.__tbBidiSlots = {{ __proto__: null }};\n\
         const slot = {{ __proto__: null, done: false, result: null }};\n\
         host.__tbBidiSlots[{slot_id}] = slot;\n\
         // https://w3c.github.io/webdriver-bidi/#command-script-evaluate\n\
         if ({user_activation} && host.__tbWebDriverActivateUser) host.__tbWebDriverActivateUser();\n\
         const contextId = {};\n\
         const realmId = {};\n\
         const ownership = {};\n\
         const maxObjDepth = {};\n\
         const maxDomDepth = {};\n\
         const includeShadow = {};\n\
         const awaitPromise = {};\n\
         function finishOk(val) {{\n\
           try {{\n\
             slot.result = __tbBidi.stringify({{\n\
               __proto__: null,\n\
               type: 'success',\n\
               realm: realmId,\n\
               result: __tbBidi.serialize(val, maxObjDepth, maxDomDepth, contextId, ownership, undefined, undefined, includeShadow),\n\
             }});\n\
           }} catch (err) {{\n\
             finishErr(err);\n\
             return;\n\
           }}\n\
           slot.done = true;\n\
         }}\n\
         function finishErr(err) {{\n\
           slot.result = __tbBidi.stringify({{\n\
             __proto__: null,\n\
             type: 'exception',\n\
             realm: realmId,\n\
             exceptionDetails: __tbBidi.exceptionDetails(err, contextId, ownership),\n\
           }});\n\
           slot.done = true;\n\
         }}\n\
         try {{\n\
           const value = host.evaluatePage({});\n\
           if (!awaitPromise || !__tbBidi.awaitPromise(value, finishOk, finishErr)) {{\n\
             finishOk(value);\n\
           }}\n\
         }} catch (err) {{\n\
           finishErr(err);\n\
         }}\n\
         return slot.done ? slot.result : null;\n\
         }})()",
        json!(resolved.context()),
        json!(resolved.realm()),
        json!(ownership),
        max_object_depth,
        max_dom_depth,
        json!(include_shadow_tree),
        json!(params.await_promise),
        json!(params.expression)
    );
    execute_and_collect(state, &resolved, &run_script, slot_id).await
}

// https://w3c.github.io/webdriver-bidi/#command-script-callFunction
pub(crate) async fn call_function(
    state: &Arc<BidiState>,
    params: CallFunctionParameters,
) -> BidiResult<EvaluationResult> {
    let ownership = ownership(params.result_ownership);
    let SerializationDefaults {
        max_object_depth,
        max_dom_depth,
        include_shadow_tree,
    } = serialization_options(params.serialization_options.as_ref());
    let user_activation = params.user_activation.unwrap_or(false);
    let arguments = local_values_json(&params.arguments.unwrap_or_default());
    let this_arg = match &params.this {
        Some(this) => local_values_json(this),
        None => Value::Null,
    };
    let resolved = resolve_target(state, &params.target).await?;
    // https://w3c.github.io/webdriver-bidi/#command-script-evaluate — the Bidi channel binding is a document channel; a worker uses the bridge host directly.
    if let Some(tab) = &resolved.tab {
        let _ = tab
            .add_binding(
                BIDI_CHANNEL_BINDING,
                ScriptInstallTiming::AlsoCurrentDocument,
            )
            .await;
    }

    let slot_id = {
        let mut guard = state.sessions.lock().await;
        guard.next_call_slot()
    };
    let wrapped_fn = format!("({})", params.function_declaration);
    let runtime = runtime_js();
    let run_script = format!(
        "(() => {{ {runtime}\n\
         if (!host.__tbBidiSlots) host.__tbBidiSlots = {{ __proto__: null }};\n\
         const slot = {{ __proto__: null, done: false, result: null }};\n\
         host.__tbBidiSlots[{slot_id}] = slot;\n\
         // https://w3c.github.io/webdriver-bidi/#command-script-callFunction\n\
         if ({user_activation} && host.__tbWebDriverActivateUser) host.__tbWebDriverActivateUser();\n\
         const contextId = {};\n\
         const realmId = {};\n\
         const ownership = {};\n\
         const maxObjDepth = {};\n\
         const maxDomDepth = {};\n\
         const includeShadow = {};\n\
         const awaitPromise = {};\n\
         const rawArgs = {};\n\
         const rawThis = {};\n\
         function finishOk(val) {{\n\
           try {{\n\
             slot.result = __tbBidi.stringify({{\n\
               __proto__: null,\n\
               type: 'success',\n\
               realm: realmId,\n\
               result: __tbBidi.serialize(val, maxObjDepth, maxDomDepth, contextId, ownership, undefined, undefined, includeShadow),\n\
             }});\n\
           }} catch (err) {{\n\
             finishErr(err);\n\
             return;\n\
           }}\n\
           slot.done = true;\n\
         }}\n\
         function finishErr(err) {{\n\
           slot.result = __tbBidi.stringify({{\n\
             __proto__: null,\n\
             type: 'exception',\n\
             realm: realmId,\n\
             exceptionDetails: __tbBidi.exceptionDetails(err, contextId, ownership),\n\
           }});\n\
           slot.done = true;\n\
         }}\n\
         let decodedArgs, decodedThis;\n\
         try {{\n\
           decodedArgs = __tbBidi.mapItems(rawArgs, a => __tbBidi.deserialize(a, contextId, realmId));\n\
           decodedThis = rawThis === null ? undefined : __tbBidi.deserialize(rawThis, contextId, realmId);\n\
         }} catch (err) {{\n\
           slot.result = __tbBidi.stringify({{ __proto__: null, __tbBidiError: host.__tbIntrinsics.String(err && err.message ? err.message : err) }});\n\
           slot.done = true;\n\
           return slot.result;\n\
         }}\n\
         try {{\n\
           const fn = host.evaluatePage({});\n\
           const value = host.apply(fn, decodedThis, decodedArgs);\n\
           if (!awaitPromise || !__tbBidi.awaitPromise(value, finishOk, finishErr)) {{\n\
             finishOk(value);\n\
           }}\n\
         }} catch (err) {{\n\
           finishErr(err);\n\
         }}\n\
         return slot.done ? slot.result : null;\n\
         }})()",
        json!(resolved.context()),
        json!(resolved.realm()),
        json!(ownership),
        max_object_depth,
        max_dom_depth,
        json!(include_shadow_tree),
        json!(params.await_promise),
        arguments,
        this_arg,
        json!(wrapped_fn)
    );
    execute_and_collect(state, &resolved, &run_script, slot_id).await
}

// https://w3c.github.io/webdriver-bidi/#command-script-evaluate
fn evaluation_source<'a>(
    sandbox: Option<&'a str>,
    source: &'a str,
) -> browser::ScriptSource<&'a str> {
    match sandbox {
        Some(world) => browser::ScriptSource::Isolated { world, source },
        None => browser::ScriptSource::DriverEval(browser::DriverScript::new(source)),
    }
}

// https://w3c.github.io/webdriver-bidi/#command-script-evaluate
fn internal_source<'a>(
    sandbox: Option<&'a str>,
    source: &'a str,
) -> browser::ScriptSource<&'a str> {
    match sandbox {
        Some(world) => browser::ScriptSource::Isolated { world, source },
        None => browser::ScriptSource::BrowserStrict(source),
    }
}

// https://w3c.github.io/webdriver-bidi/#command-script-evaluate
// https://w3c.github.io/webdriver-bidi/#event-script-realmDestroyed
async fn collect_worker_promise(
    state: &Arc<BidiState>,
    target: &ResolvedTarget,
    realm: &str,
    slot_id: u64,
) -> Result<String, BidiError> {
    let Some(worker) = target.service_worker else {
        return Err(BidiError::unknown_error("missing service worker"));
    };
    let done_expr = format!(
        "Boolean(host.__tbBidiSlots && host.__tbBidiSlots[{slot_id}] && host.__tbBidiSlots[{slot_id}].done)"
    );
    let done_source = internal_source(None, &done_expr).into_owned();
    let realm_lost = state.realms.lock().await.watch(realm, slot_id);
    let settled = match realm_lost {
        None => Ok(false),
        Some(realm_lost) => {
            let settled = tokio::select! {
                settled = state.browser.wait_for_extension_worker_js(worker, done_source) =>
                    settled.map_err(|err| BidiError::unknown_error(err.to_string())),
                _ = realm_lost => Ok(false),
            };
            state.realms.lock().await.unwatch(realm, slot_id);
            settled
        }
    };
    if !settled? {
        return Err(BidiError::unknown_error(format!(
            "realm {realm} was destroyed before the awaited promise settled"
        )));
    }
    let read_expr = format!("host.__tbBidiSlots[{slot_id}].result");
    let read_source = internal_source(None, &read_expr);
    match target
        .execute(state, read_source, Duration::from_secs(10))
        .await
    {
        Ok(RemoteValue::String(s)) => Ok(s),
        Ok(_) => Err(BidiError::unknown_error("missing script result")),
        Err(err) => Err(err),
    }
}

async fn execute_and_collect(
    state: &Arc<BidiState>,
    target: &ResolvedTarget,
    script: &str,
    slot_id: u64,
) -> BidiResult<EvaluationResult> {
    let sandbox = target.sandbox.clone();
    let realm = &target.realm;
    let source = evaluation_source(sandbox.as_deref(), script);
    let initial = target
        .execute(state, source, Duration::from_secs(30))
        .await?;

    let raw_result = if let RemoteValue::String(s) = initial {
        Ok(s)
    } else if target.service_worker.is_some() {
        collect_worker_promise(state, target, realm, slot_id).await
    } else {
        let Some(tab) = &target.tab else {
            return Err(BidiError::unknown_error(format!(
                "realm {realm} has no context"
            )));
        };
        let realm_lost = state.realms.lock().await.watch(realm, slot_id);
        let settled = match realm_lost {
            None => Ok(false),
            Some(realm_lost) => {
                let done_expr = format!(
                    "Boolean(host.__tbBidiSlots && host.__tbBidiSlots[{slot_id}] && host.__tbBidiSlots[{slot_id}].done)"
                );
                let done_source = internal_source(sandbox.as_deref(), &done_expr);
                let settled = tokio::select! {
                    settled = tab.run_until_js_true(browser::RunUntilJsTrueOptions {
                        frame: target.frame,
                        source: done_source,
                        timeout: None,
                    }) => settled.map_err(|err| BidiError::unknown_error(err.to_string())),
                    _ = realm_lost => Ok(false),
                };
                state.realms.lock().await.unwatch(realm, slot_id);
                settled
            }
        };
        match settled {
            Ok(true) => {
                let read_expr = format!("host.__tbBidiSlots[{slot_id}].result");
                let read_source = internal_source(sandbox.as_deref(), &read_expr);
                match target
                    .execute(state, read_source, Duration::from_secs(10))
                    .await
                {
                    Ok(RemoteValue::String(s)) => Ok(s),
                    Ok(_) => Err(BidiError::unknown_error("missing script result")),
                    Err(err) => Err(err),
                }
            }
            Ok(false) => Err(BidiError::unknown_error(format!(
                "realm {realm} was destroyed before the awaited promise settled"
            ))),
            Err(err) => Err(err),
        }
    };
    let cleanup = format!("host.__tbBidiSlots && delete host.__tbBidiSlots[{slot_id}]");
    let cleanup_source = internal_source(sandbox.as_deref(), &cleanup);
    let _ = target
        .execute(state, cleanup_source, Duration::from_secs(5))
        .await;
    let raw = raw_result?;

    let parsed: Value =
        serde_json::from_str(&raw).map_err(|err| BidiError::unknown_error(err.to_string()))?;
    if let Some(err_str) = parsed.get("__tbBidiError").and_then(Value::as_str) {
        if let Some(msg) = err_str.strip_prefix("__tb_bidi_no_such_node:") {
            return Err(BidiError::no_such_node(msg));
        }
        if let Some(msg) = err_str.strip_prefix("__tb_bidi_no_such_handle:") {
            return Err(BidiError::no_such_handle(msg));
        }
        let msg = err_str
            .strip_prefix("__tb_bidi_invalid:")
            .unwrap_or(err_str);
        return Err(BidiError::invalid_argument(msg));
    }
    bidi_protocol::FromValue::from_value(&parsed).map_err(|error| {
        BidiError::unknown_error(format!(
            "the script result is not an EvaluationResult: {error}"
        ))
    })
}

// https://w3c.github.io/webdriver-bidi/#command-script-addPreloadScript
async fn preload_contexts(
    state: &Arc<BidiState>,
    contexts: &bidi_protocol::NonEmpty<bidi_protocol::browsing_context::BrowsingContext>,
) -> Result<Vec<TabId>, BidiError> {
    let mut list = Vec::with_capacity(contexts.as_slice().len());
    for context in contexts.as_slice() {
        let (tab, frame) = resolve_context(state, &context.0).await?;
        if frame != FrameId::MAIN {
            return Err(BidiError::invalid_argument(
                "preload script context must be top-level",
            ));
        }
        if !list.contains(&tab.id()) {
            list.push(tab.id());
        }
    }
    Ok(list)
}

// https://w3c.github.io/webdriver-bidi/#run-webdriver-bidi-preload-scripts
fn preload_script_source(
    fn_decl: &str,
    arguments: &[ChannelValue],
    sandbox: Option<&str>,
) -> browser::ScriptSource {
    let mut arguments = local_values_json(arguments);
    for argument in arguments.as_array_mut().into_iter().flatten() {
        if let Some(value) = argument.get_mut("value").and_then(Value::as_object_mut) {
            value.insert(PRELOAD_SANDBOX_KEY.to_owned(), json!(sandbox));
        }
    }
    let runtime = runtime_js();
    let script = format!(
        "(() => {{ {runtime}\n\
         try {{\n\
           const args = __tbBidi.mapItems({}, a => __tbBidi.deserialize(a, __tbBidi.ownContextId(), null));\n\
           const fn = host.evaluatePage({});\n\
           host.apply(fn, undefined, args);\n\
         }} catch (err) {{\n\
           // https://html.spec.whatwg.org/multipage/webappapis.html#report-an-exception\n\
           if (typeof host.__tbReportException === 'function') host.__tbReportException(err, null);\n\
         }}\n\
         return undefined;\n\
         }})()",
        arguments,
        json!(format!("({fn_decl}\n)")),
    );
    match sandbox {
        Some(world) => browser::ScriptSource::Isolated {
            world: world.to_owned(),
            source: script,
        },
        None => browser::ScriptSource::DriverEval(browser::DriverScript::new(script)),
    }
}

// https://w3c.github.io/webdriver-bidi/#command-script-addPreloadScript — an empty sandbox names the default realm, as in `resolve_target`.
fn preload_sandbox(sandbox: Option<&str>) -> Option<&str> {
    sandbox.filter(|sandbox| !sandbox.is_empty())
}

pub(crate) const PRELOAD_SANDBOX_KEY: &str = "__tbPreloadSandbox";

// https://w3c.github.io/webdriver-bidi/#event-script-message — a channel names its sandbox, so only one a preload script scoped to this tab registered counts.
pub(crate) fn registered_sandbox(
    scripts: &[(String, PreloadScriptEntry)],
    claimed: Option<&str>,
    tab: TabId,
    user_context: &UserContextId,
) -> Option<String> {
    let claimed = claimed?;
    scripts
        .iter()
        .any(|(_, entry)| {
            entry.sandbox.as_deref() == Some(claimed)
                && entry
                    .contexts
                    .as_ref()
                    .is_none_or(|contexts| contexts.contains(&tab))
                && entry
                    .user_contexts
                    .as_ref()
                    .is_none_or(|contexts| contexts.contains(user_context))
        })
        .then(|| claimed.to_owned())
}

// https://w3c.github.io/webdriver-bidi/#command-browser-createUserContext — preload scripts with neither contexts nor userContexts apply to user contexts created later.
fn global_preload_scripts(
    scripts: &[(String, PreloadScriptEntry)],
) -> Vec<(String, PreloadScriptEntry)> {
    scripts
        .iter()
        .filter(|(_, entry)| entry.contexts.is_none() && entry.user_contexts.is_none())
        .cloned()
        .collect()
}

// https://w3c.github.io/webdriver-bidi/#command-script-addPreloadScript
pub(crate) async fn add_preload_script(
    state: &Arc<BidiState>,
    params: AddPreloadScriptParameters,
) -> BidiResult<AddPreloadScriptResult> {
    let sandbox = preload_sandbox(params.sandbox.as_deref());
    if params.contexts.is_some() && params.user_contexts.is_some() {
        return Err(BidiError::invalid_argument(
            "cannot specify both contexts and userContexts",
        ));
    }
    let contexts = match &params.contexts {
        Some(contexts) => Some(preload_contexts(state, contexts).await?),
        None => None,
    };
    let user_contexts = match &params.user_contexts {
        Some(user_contexts) => {
            let mut list: Vec<UserContextId> = Vec::new();
            for user_context in resolve_user_contexts(state, user_contexts)? {
                if !list.contains(&user_context) {
                    list.push(user_context);
                }
            }
            Some(list)
        }
        None => None,
    };
    let arguments = params.arguments.unwrap_or_default();

    let script_id = random_id().unwrap_or_else(|_| "preload-1".to_owned());
    let source = preload_script_source(&params.function_declaration, &arguments, sandbox);
    let mut entry = PreloadScriptEntry {
        source,
        sandbox: sandbox.map(str::to_owned),
        contexts,
        user_contexts,
        context_script_ids: Vec::new(),
        tab_script_ids: Vec::new(),
    };
    if let Some(tabs) = entry.contexts.clone() {
        for tab_id in tabs {
            if let Ok(tab) = state.browser.tab(tab_id) {
                let user_context = tab.user_context().clone();
                install_context_preload_script(state, &mut entry, &user_context, Some(tab_id))
                    .await;
            }
        }
    } else {
        let targets = entry
            .user_contexts
            .clone()
            .unwrap_or_else(|| state.browser.user_contexts().unwrap_or_default());
        for user_context in targets {
            install_context_preload_script(state, &mut entry, &user_context, None).await;
        }
    }
    let sid = state.session_id().await;
    if let Some(sid) = sid {
        let mut guard = state.sessions.lock().await;
        if let Some(session) = guard.open.get_mut(&sid) {
            session.preload_scripts.push((script_id.clone(), entry));
        }
    }
    Ok(AddPreloadScriptResult {
        script: PreloadScript(script_id),
    })
}

// https://w3c.github.io/webdriver-bidi/#command-script-addPreloadScript — the user context carries the script into every tab it creates later, in the order scripts were added; with `only`, into one top-level traversable.
async fn install_context_preload_script(
    state: &Arc<BidiState>,
    entry: &mut PreloadScriptEntry,
    user_context: &UserContextId,
    only: Option<TabId>,
) {
    let _ = state
        .browser
        .add_context_binding(user_context, BIDI_CHANNEL_BINDING);
    if let Some(tab_id) = only {
        let Ok(tab) = state.browser.tab(tab_id) else {
            return;
        };
        let _ = tab
            .add_binding(BIDI_CHANNEL_BINDING, ScriptInstallTiming::OnlyNextDocument)
            .await;
        if let Ok(id) = tab
            .add_init_script_source(entry.source.clone(), ScriptInstallTiming::OnlyNextDocument)
            .await
        {
            entry.tab_script_ids.push((tab_id, id));
        }
        return;
    }
    let Ok(id) = state
        .browser
        .add_context_init_script_source(user_context, entry.source.clone())
    else {
        return;
    };
    entry.context_script_ids.push((user_context.clone(), id));
    for tab_id in state.browser.all_tabs().unwrap_or_default() {
        let Ok(tab) = state.browser.tab(tab_id) else {
            continue;
        };
        if tab.user_context() != user_context {
            continue;
        }
        let _ = tab
            .add_binding(BIDI_CHANNEL_BINDING, ScriptInstallTiming::OnlyNextDocument)
            .await;
        let _ = tab.mount_init_script(id, entry.source.clone()).await;
    }
}

// https://w3c.github.io/webdriver-bidi/#command-browser-createUserContext
pub(crate) async fn apply_global_preload_scripts(
    state: &Arc<BidiState>,
    user_context: &UserContextId,
) {
    let sid = state.session_id().await;
    let Some(sid) = sid else {
        return;
    };
    let globals = {
        let guard = state.sessions.lock().await;
        guard.open.get(&sid).map_or_else(Vec::new, |session| {
            global_preload_scripts(&session.preload_scripts)
        })
    };
    for (script_id, mut entry) in globals {
        let before = entry.context_script_ids.len();
        install_context_preload_script(state, &mut entry, user_context, None).await;
        let added = entry.context_script_ids.split_off(before);
        let mut guard = state.sessions.lock().await;
        if let Some(stored) = guard.open.get_mut(&sid).and_then(|session| {
            session
                .preload_scripts
                .iter_mut()
                .find(|(id, _)| id == &script_id)
                .map(|(_, entry)| entry)
        }) {
            stored.context_script_ids.extend(added);
        }
    }
}

// https://w3c.github.io/webdriver-bidi/#command-script-removePreloadScript
pub(crate) async fn remove_preload_script(
    state: &Arc<BidiState>,
    params: RemovePreloadScriptParameters,
) -> BidiResult<EmptyResult> {
    let script_id = params.script.0.as_str();
    let removed = {
        let sid = state.session_id().await;
        let mut guard = state.sessions.lock().await;
        sid.and_then(|id| guard.open.get_mut(&id))
            .and_then(|session| {
                let index = session
                    .preload_scripts
                    .iter()
                    .position(|(id, _)| id == script_id)?;
                Some(session.preload_scripts.remove(index).1)
            })
    };
    let Some(entry) = removed else {
        return Err(BidiError::no_such_script(format!(
            "unknown preload script: {script_id}"
        )));
    };
    for (tab_id, id) in entry.tab_script_ids {
        if let Ok(tab) = state.browser.tab(tab_id) {
            let _ = tab.remove_init_script(id).await;
        }
    }
    for (user_context, id) in entry.context_script_ids {
        let _ = state.browser.remove_context_init_script(&user_context, id);
        for tab_id in state.browser.all_tabs().unwrap_or_default() {
            if let Ok(tab) = state.browser.tab(tab_id)
                && tab.user_context() == &user_context
            {
                let _ = tab.remove_init_script(id.get()).await;
            }
        }
    }
    Ok(EmptyResult::default())
}

// https://w3c.github.io/webdriver-bidi/#command-script-disown
pub(crate) async fn disown(
    state: &Arc<BidiState>,
    params: DisownParameters,
) -> BidiResult<EmptyResult> {
    let resolved = resolve_target(state, &params.target).await?;
    let script = format!(
        "(() => {{\n\
           if (host.__tbBidiState && host.__tbBidiState.handles) {{\n\
             for (const h of {}) delete host.__tbBidiState.handles[h];\n\
           }}\n\
         }})()",
        local_values_json(&params.handles)
    );
    let source = internal_source(resolved.sandbox.as_deref(), script.as_str());
    let _ = resolved
        .execute(state, source, Duration::from_secs(10))
        .await;
    Ok(EmptyResult::default())
}

// https://w3c.github.io/webdriver-bidi/#command-script-getRealms
pub(crate) async fn get_realms(
    state: &Arc<BidiState>,
    params: GetRealmsParameters,
) -> BidiResult<GetRealmsResult> {
    let filter_ctx = params.context.as_ref().map(|context| context.0.as_str());
    let mut realms = Vec::new();
    if let Some(ctx) = filter_ctx {
        let (tab, frame) = resolve_context(state, ctx).await?;
        realms.extend(realm::tab_realms(state, &tab, Some(frame)).await);
    } else if let Ok(ids) = state.browser.all_tabs() {
        for id in ids {
            if let Ok(tab) = state.browser.tab(id) {
                realms.extend(realm::tab_realms(state, &tab, None).await);
            }
        }
    }
    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/service_worker/service_worker_task_queue.cc — an extension worker has no browsing context, so it is listed only without a context filter
    if filter_ctx.is_none() {
        let workers: Vec<(u64, String)> = state
            .browser
            .extension_service_workers()
            .into_iter()
            .map(|worker| (worker.worker, worker.script_url))
            .collect();
        realms.extend(state.realms.lock().await.service_worker_infos(&workers));
    }
    if let Some(realm_type) = params.r#type {
        realms.retain(|info| realm::realm_type(info) == realm_type);
    }
    Ok(GetRealmsResult { realms })
}

#[cfg(test)]
mod tests {
    use super::*;

    // https://www.rfc-editor.org/rfc/rfc8610#section-3.5.1
    // https://w3c.github.io/webdriver-bidi/#type-script-Target — WPT script/evaluate/target.py::test_target_context_and_realm takes the context and ignores the realm.
    #[test]
    fn a_target_takes_the_context_before_the_realm() {
        assert!(matches!(
            <Target as bidi_protocol::FromValue>::from_value(
                &json!({"context": "ctx-1", "realm": "realm-1"})
            ),
            Ok(Target::ContextTarget(_))
        ));
        assert!(matches!(
            <Target as bidi_protocol::FromValue>::from_value(&json!({"realm": "realm-1"})),
            Ok(Target::RealmTarget(_))
        ));
        for raw in [json!({"context": 123, "realm": "realm-1"}), json!({})] {
            assert!(
                <Target as bidi_protocol::FromValue>::from_value(&raw).is_err(),
                "{raw} is not a script.Target"
            );
        }
    }

    fn entry(sandbox: Option<&str>) -> PreloadScriptEntry {
        PreloadScriptEntry {
            source: browser::ScriptSource::Page(String::new()),
            sandbox: sandbox.map(str::to_owned),
            contexts: None,
            user_contexts: None,
            context_script_ids: Vec::new(),
            tab_script_ids: Vec::new(),
        }
    }

    // https://w3c.github.io/webdriver-bidi/#command-script-addPreloadScript
    #[test]
    fn an_empty_preload_sandbox_names_the_default_realm() {
        let sandbox = preload_sandbox(Some(""));
        assert_eq!(sandbox, None, "an empty sandbox is the default realm");
        assert!(
            matches!(
                preload_script_source("() => {}", &[], sandbox),
                browser::ScriptSource::DriverEval(_)
            ),
            "an empty sandbox runs with browser privileges"
        );

        let sandbox = preload_sandbox(Some("preload"));
        assert!(
            matches!(
                preload_script_source("() => {}", &[], sandbox),
                browser::ScriptSource::Isolated { ref world, .. } if world == "preload"
            ),
            "a named sandbox runs in its own world"
        );
    }

    // https://w3c.github.io/webdriver-bidi/#command-script-addPreloadScript
    #[test]
    fn a_preload_channel_serializes_against_its_own_context() {
        let source = preload_script_source("() => {}", &[], None);
        let browser::ScriptSource::DriverEval(source) = source else {
            panic!("a preload without a sandbox runs with browser privileges");
        };
        let source = source.as_str();
        assert!(
            source.contains("__tbBidi.ownContextId()"),
            "a node serialized by a channel needs the tab and frame ids: {source}"
        );
        assert!(
            source.contains("__tbBidi.mapItems("),
            "the arguments keep their order through the intrinsics funnel: {source}"
        );
    }

    // https://w3c.github.io/webdriver-bidi/#command-browser-createUserContext
    #[test]
    fn global_preload_scripts_keep_the_order_they_were_added_in() {
        let mut scoped = entry(None);
        scoped.contexts = Some(vec![TabId::new(1)]);
        let scripts = vec![
            ("first".to_owned(), entry(None)),
            ("scoped".to_owned(), scoped),
            ("second".to_owned(), entry(None)),
        ];
        let ids: Vec<String> = global_preload_scripts(&scripts)
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        assert_eq!(
            ids,
            vec!["first".to_owned(), "second".to_owned()],
            "a user context created later runs the global scripts in insertion order"
        );
    }

    // https://w3c.github.io/webdriver-bidi/#event-script-message
    #[test]
    fn a_channel_cannot_name_an_unregistered_preload_sandbox() {
        let tab = TabId::new(3);
        let other = TabId::new(4);
        let user_context = UserContextId::default();
        let scripts = vec![("script".to_owned(), entry(Some("preload")))];
        assert_eq!(
            registered_sandbox(&scripts, Some("preload"), tab, &user_context),
            Some("preload".to_owned()),
            "a sandbox its preload script registered is trusted"
        );
        assert_eq!(
            registered_sandbox(&scripts, Some("forged"), tab, &user_context),
            None,
            "an unregistered sandbox is not a realm"
        );
        assert_eq!(
            registered_sandbox(&scripts, None, tab, &user_context),
            None,
            "a channel without a sandbox marker names no sandbox"
        );
        let mut scoped = entry(Some("scoped"));
        scoped.contexts = Some(vec![other]);
        assert_eq!(
            registered_sandbox(
                &[("scoped".to_owned(), scoped)],
                Some("scoped"),
                tab,
                &user_context
            ),
            None,
            "a sandbox registered for another tab is not trusted"
        );
    }
}
