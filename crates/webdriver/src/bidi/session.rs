// https://w3c.github.io/webdriver-bidi/#module-session

use std::sync::Arc;

use browser::{FrameInfo, TabId, UserContextId};
use serde_json::{Value, json};

use crate::bidi::browsing_context::navigable_info;
use crate::bidi::protocol::{BidiError, BidiResult, event_message, require_object};
use crate::bidi::{BidiState, is_known_event_or_module};
use crate::session::{CapabilityError, parse_context_id, process_capabilities};

// https://w3c.github.io/webdriver-bidi/#command-session-status
pub(crate) async fn status(state: &Arc<BidiState>) -> BidiResult {
    let readiness = crate::session::status(&state.sessions).await;
    Ok(json!({
        "ready": readiness.ready(),
        "message": readiness.to_string(),
    }))
}

// https://w3c.github.io/webdriver-bidi/#command-session-new
pub(crate) async fn new(state: &Arc<BidiState>, params: &Value) -> BidiResult {
    if state.has_session().await {
        return Err(BidiError::session_not_created(
            "this connection already has a session",
        ));
    }
    let matched = match process_capabilities(params) {
        Ok(caps) => caps,
        Err(CapabilityError::InvalidArgument(msg)) => return Err(BidiError::invalid_argument(msg)),
        Err(CapabilityError::SessionNotCreated(msg)) => {
            return Err(BidiError::session_not_created(msg));
        }
    };
    let (id, capabilities) = crate::session::create_session(
        &state.sessions,
        matched,
        crate::session::CapabilityFlavor::Bidi,
        crate::session::SessionPolicy::PerConnection,
    )
    .await
    .map_err(BidiError::session_not_created)?;
    state.attach_session(id.clone()).await;
    state.attach_all_existing_tabs();
    Ok(json!({
        "sessionId": id,
        "capabilities": capabilities,
    }))
}

// https://w3c.github.io/webdriver-bidi/#command-session-end
pub(crate) async fn end(state: &Arc<BidiState>) -> BidiResult {
    state.automation.clear_intercepts();
    let sid = state.take_session_id().await;
    if let Some(sid) = sid {
        let removed = {
            let mut guard = state.sessions.lock().await;
            guard.sync_windows(&sid);
            guard.open.remove(&sid)
        };
        if let Some(session) = removed {
            crate::session::teardown_session(&state.browser, session).await;
        }
    }
    Ok(json!({}))
}

// https://w3c.github.io/webdriver-bidi/#command-session-subscribe
pub(crate) async fn subscribe(state: &Arc<BidiState>, params: &Value) -> BidiResult {
    let map = require_object(params, "params")?;
    let events = parse_event_list(map)?;
    let contexts = parse_optional_contexts(state, map)?;
    let user_contexts = parse_optional_user_contexts(state, map)?;
    if contexts.is_some() && user_contexts.is_some() {
        return Err(BidiError::invalid_argument(
            "cannot specify both contexts and userContexts",
        ));
    }
    let subscription_id = crate::session::random_id().unwrap_or_else(|_| "sub-1".to_owned());
    let subscribes_log = crate::bidi::expand_events(&events)
        .iter()
        .any(|e| e == "log.entryAdded");
    let context_tabs_before = enabled_tabs(state, CONTEXT_CREATED).await;
    let realm_tabs_before = enabled_tabs(state, REALM_CREATED).await;
    state.subscriptions.lock().await.subscribe(
        subscription_id.clone(),
        &events,
        contexts.as_deref(),
        user_contexts.as_deref(),
    );
    // https://w3c.github.io/webdriver-bidi/#command-session-subscribe — subscribe steps run in priority order: contextCreated (1), then realmCreated (2).
    let new_context_tabs: Vec<TabId> = enabled_tabs(state, CONTEXT_CREATED)
        .await
        .into_iter()
        .filter(|tab| !context_tabs_before.contains(tab))
        .collect();
    emit_existing_contexts(state, &new_context_tabs).await;
    // https://w3c.github.io/webdriver-bidi/#event-script-realmCreated
    let newly_enabled: Vec<TabId> = enabled_tabs(state, REALM_CREATED)
        .await
        .into_iter()
        .filter(|tab| !realm_tabs_before.contains(tab))
        .collect();
    crate::bidi::realm::emit_existing(state, &newly_enabled).await;
    state.attach_all_existing_tabs();
    if subscribes_log {
        let mut buf = state.log_buffer.lock().await;
        let mut remaining = std::collections::VecDeque::new();
        while let Some(entry) = buf.pop_front() {
            let matches = if let Some(ref ctxs) = contexts {
                ctxs.contains(&entry.tab)
            } else if let Some(ref ucs) = user_contexts {
                ucs.contains(&entry.user_context)
            } else {
                true
            };
            if matches {
                let _ = state.out_tx.send(crate::bidi::protocol::event_message(
                    "log.entryAdded",
                    &entry.params,
                ));
            } else {
                remaining.push_back(entry);
            }
        }
        *buf = remaining;
    }
    Ok(json!({ "subscription": subscription_id }))
}

const CONTEXT_CREATED: &str = "browsingContext.contextCreated";
const REALM_CREATED: &str = "script.realmCreated";

// https://w3c.github.io/webdriver-bidi/#ref-for-remote-end-subscribe-steps
// https://w3c.github.io/webdriver-bidi/#recursively-emit-context-created-events
async fn emit_existing_contexts(state: &Arc<BidiState>, tabs: &[TabId]) {
    for &tab_id in tabs {
        let Ok(tab) = state.browser.tab(tab_id) else {
            continue;
        };
        let Ok(frames) = tab.frames().await else {
            continue;
        };
        let opener = state.browser.original_opener(tab_id);
        let user_context = tab.user_context().as_str();
        let mut stack: Vec<&FrameInfo> = frames.iter().filter(|f| f.parent.is_none()).collect();
        stack.reverse();
        while let Some(frame) = stack.pop() {
            let info = navigable_info(tab_id, user_context, opener, frame, &frames, Some(0), 0);
            let _ = state.out_tx.send(event_message(CONTEXT_CREATED, &info));
            let children = frames.iter().filter(|f| f.parent == Some(frame.id));
            stack.extend(children.rev());
        }
    }
}

// https://w3c.github.io/webdriver-bidi/#set-of-top-level-traversables-for-which-an-event-is-enabled
async fn enabled_tabs(state: &Arc<BidiState>, event: &str) -> Vec<TabId> {
    let tabs = state.browser.all_tabs().unwrap_or_default();
    let subscriptions = state.subscriptions.lock().await;
    tabs.into_iter()
        .filter(|&tab| {
            let user_context = state
                .browser
                .tab(tab)
                .ok()
                .map(|h| h.user_context().clone());
            subscriptions.matches(event, Some(tab), user_context.as_ref())
        })
        .collect()
}

// https://w3c.github.io/webdriver-bidi/#command-session-unsubscribe
pub(crate) async fn unsubscribe(state: &Arc<BidiState>, params: &Value) -> BidiResult {
    let map = require_object(params, "params")?;
    let has_subs = map.contains_key("subscriptions");
    let has_events = map.contains_key("events");
    if has_subs && has_events {
        return Err(BidiError::invalid_argument(
            "cannot specify both subscriptions and events",
        ));
    }
    if has_subs {
        if map.contains_key("contexts") {
            return Err(BidiError::invalid_argument(
                "cannot specify both subscriptions and contexts",
            ));
        }
        let Some(subs) = map.get("subscriptions").and_then(Value::as_array) else {
            return Err(BidiError::invalid_argument(
                "subscriptions must be an array",
            ));
        };
        if subs.is_empty() {
            return Err(BidiError::invalid_argument(
                "subscriptions must not be empty",
            ));
        }
        let mut ids = Vec::with_capacity(subs.len());
        for item in subs {
            let Some(id) = item.as_str() else {
                return Err(BidiError::invalid_argument(
                    "subscription id must be a string",
                ));
            };
            ids.push(id.to_owned());
        }
        state.subscriptions.lock().await.unsubscribe_by_ids(&ids)?;
        return Ok(json!({}));
    }
    let events = parse_event_list(map)?;
    let contexts = parse_optional_contexts(state, map)?;
    state
        .subscriptions
        .lock()
        .await
        .unsubscribe_by_events(&events, contexts.as_deref())?;
    Ok(json!({}))
}

fn parse_event_list(map: &serde_json::Map<String, Value>) -> Result<Vec<String>, BidiError> {
    let Some(arr) = map.get("events").and_then(Value::as_array) else {
        return Err(BidiError::invalid_argument("events must be an array"));
    };
    if arr.is_empty() {
        return Err(BidiError::invalid_argument("events must not be empty"));
    }
    let mut events = Vec::with_capacity(arr.len());
    for item in arr {
        let Some(name) = item.as_str() else {
            return Err(BidiError::invalid_argument("event name must be a string"));
        };
        if !is_known_event_or_module(name) {
            return Err(BidiError::invalid_argument(format!(
                "unknown event: {name}"
            )));
        }
        events.push(name.to_owned());
    }
    Ok(events)
}

fn parse_optional_contexts(
    state: &Arc<BidiState>,
    map: &serde_json::Map<String, Value>,
) -> Result<Option<Vec<TabId>>, BidiError> {
    let Some(val) = map.get("contexts") else {
        return Ok(None);
    };
    let Some(arr) = val.as_array() else {
        return Err(BidiError::invalid_argument("contexts must be an array"));
    };
    if arr.is_empty() {
        return Err(BidiError::invalid_argument("contexts must not be empty"));
    }
    let live_tabs = state.browser.all_tabs().unwrap_or_default();
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let Some(raw) = item.as_str() else {
            return Err(BidiError::invalid_argument("context id must be a string"));
        };
        let Some((tab, _)) = parse_context_id(raw) else {
            return Err(BidiError::no_such_frame(format!("unknown context: {raw}")));
        };
        if !live_tabs.contains(&tab) {
            return Err(BidiError::no_such_frame(format!("unknown context: {raw}")));
        }
        out.push(tab);
    }
    Ok(Some(out))
}

fn parse_optional_user_contexts(
    state: &Arc<BidiState>,
    map: &serde_json::Map<String, Value>,
) -> Result<Option<Vec<UserContextId>>, BidiError> {
    let Some(val) = map.get("userContexts") else {
        return Ok(None);
    };
    let Some(arr) = val.as_array() else {
        return Err(BidiError::invalid_argument("userContexts must be an array"));
    };
    if arr.is_empty() {
        return Err(BidiError::invalid_argument(
            "userContexts must not be empty",
        ));
    }
    let known = state.browser.user_contexts().unwrap_or_default();
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let Some(raw) = item.as_str() else {
            return Err(BidiError::invalid_argument(
                "userContext id must be a string",
            ));
        };
        let Some(uc) = UserContextId::parse(raw) else {
            return Err(BidiError::no_such_user_context(format!(
                "unknown user context: {raw}"
            )));
        };
        if !known.contains(&uc) {
            return Err(BidiError::no_such_user_context(format!(
                "unknown user context: {raw}"
            )));
        }
        out.push(uc);
    }
    Ok(Some(out))
}
