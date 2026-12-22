// https://w3c.github.io/webdriver-bidi/#module-session

use crate::bidi::protocol::encode;
use std::sync::Arc;

use bidi_protocol::EmptyResult;
use bidi_protocol::EventMethod as _;
use bidi_protocol::browsing_context::{ContextCreated, ContextCreatedParameters};
use bidi_protocol::log::EntryAdded;
use bidi_protocol::script::RealmCreated;
use bidi_protocol::session::{
    NewParameters, NewResult, StatusResult, SubscribeParameters, SubscribeResult, Subscription,
    UnsubscribeParameters,
};
use browser::{FrameInfo, TabId, UserContextId};
use serde_json::Value;

use crate::bidi::browsing_context::{navigable_info, resolve_context, resolve_user_contexts};
use crate::bidi::protocol::{BidiError, BidiResult};
use crate::bidi::{BidiState, expand_events, is_known_event_or_module};
use crate::session::{CapabilityError, process_capabilities};

// https://w3c.github.io/webdriver-bidi/#module-session
pub(crate) async fn dispatch(
    state: &Arc<BidiState>,
    command: bidi_protocol::session::Command,
) -> BidiResult<Value> {
    match command {
        bidi_protocol::session::Command::Status(_) => encode(status(state).await),
        bidi_protocol::session::Command::New(params) => encode(new(state, params).await),
        bidi_protocol::session::Command::End(_) => encode(end(state).await),
        bidi_protocol::session::Command::Subscribe(params) => {
            encode(subscribe(state, params).await)
        }
        bidi_protocol::session::Command::Unsubscribe(params) => {
            encode(unsubscribe(state, params).await)
        }
    }
}

// https://w3c.github.io/webdriver-bidi/#command-session-status
pub(crate) async fn status(state: &Arc<BidiState>) -> BidiResult<StatusResult> {
    let readiness = crate::session::status(&state.sessions).await;
    Ok(StatusResult {
        ready: readiness.ready(),
        message: readiness.to_string(),
    })
}

// https://w3c.github.io/webdriver-bidi/#command-session-new
pub(crate) async fn new(state: &Arc<BidiState>, params: NewParameters) -> BidiResult<NewResult> {
    if state.has_session().await {
        return Err(BidiError::session_not_created(
            "this connection already has a session",
        ));
    }
    let mut body = serde_json::Map::new();
    body.insert(
        "capabilities".to_owned(),
        bidi_protocol::ToValue::to_value(&params.capabilities),
    );
    let matched = match process_capabilities(&Value::Object(body)) {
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
    let capabilities = bidi_protocol::FromValue::from_value(&capabilities)
        .map_err(|error| BidiError::unknown_error(error.to_string()))?;
    Ok(NewResult {
        session_id: id,
        capabilities,
    })
}

// https://w3c.github.io/webdriver-bidi/#command-session-end
pub(crate) async fn end(state: &Arc<BidiState>) -> BidiResult<EmptyResult> {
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
    Ok(EmptyResult::default())
}

fn validate_events(events: &[String]) -> Result<(), BidiError> {
    for name in events {
        if !is_known_event_or_module(name) {
            return Err(BidiError::invalid_argument(format!(
                "unknown event: {name}"
            )));
        }
    }
    Ok(())
}

// https://w3c.github.io/webdriver-bidi/#command-session-subscribe
pub(crate) async fn subscribe(
    state: &Arc<BidiState>,
    params: SubscribeParameters,
) -> BidiResult<SubscribeResult> {
    validate_events(params.events.as_slice())?;
    let events: Vec<String> = params.events.as_slice().to_vec();
    let contexts: Option<Vec<TabId>> = match params.contexts.as_ref() {
        None => None,
        Some(list) => {
            let mut out = Vec::with_capacity(list.as_slice().len());
            for ctx in list.as_slice() {
                let (tab, _frame) = resolve_context(state, &ctx.0).await?;
                out.push(tab.id());
            }
            Some(out)
        }
    };
    let user_contexts: Option<Vec<UserContextId>> = match params.user_contexts.as_ref() {
        None => None,
        Some(list) => Some(resolve_user_contexts(state, list)?),
    };
    if contexts.is_some() && user_contexts.is_some() {
        return Err(BidiError::invalid_argument(
            "cannot specify both contexts and userContexts",
        ));
    }
    let subscription_id = crate::session::random_id().unwrap_or_else(|_| "sub-1".to_owned());
    let subscribes_log = expand_events(&events)
        .iter()
        .any(|e| e == EntryAdded::METHOD);
    let context_tabs_before = enabled_tabs(state, ContextCreated::METHOD).await;
    let realm_tabs_before = enabled_tabs(state, RealmCreated::METHOD).await;
    state.subscriptions.lock().await.subscribe(
        subscription_id.clone(),
        &events,
        contexts.as_deref(),
        user_contexts.as_deref(),
    );
    // https://w3c.github.io/webdriver-bidi/#command-session-subscribe — subscribe steps run in priority order: contextCreated (1), then realmCreated (2).
    let new_context_tabs: Vec<TabId> = enabled_tabs(state, ContextCreated::METHOD)
        .await
        .into_iter()
        .filter(|tab| !context_tabs_before.contains(tab))
        .collect();
    emit_existing_contexts(state, &new_context_tabs).await;
    // https://w3c.github.io/webdriver-bidi/#event-script-realmCreated
    let newly_enabled: Vec<TabId> = enabled_tabs(state, RealmCreated::METHOD)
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
                state.send_event::<EntryAdded>(&entry.entry);
            } else {
                remaining.push_back(entry);
            }
        }
        *buf = remaining;
    }
    Ok(SubscribeResult {
        subscription: Subscription(subscription_id),
    })
}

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
        let Some(window) = state.browser.window_of(tab_id) else {
            continue;
        };
        let opener = state.browser.original_opener(tab_id);
        let mut stack: Vec<&FrameInfo> = frames.iter().filter(|f| f.parent.is_none()).collect();
        stack.reverse();
        while let Some(frame) = stack.pop() {
            let info = navigable_info(
                (tab_id, window),
                tab.user_context(),
                opener,
                frame,
                &frames,
                Some(0),
                0,
            );
            // https://w3c.github.io/webdriver-bidi/#event-browsingContext-contextCreated
            let params = ContextCreatedParameters {
                children: info.children,
                client_window: info.client_window,
                context: info.context,
                original_opener: info.original_opener,
                url: info.url,
                user_context: info.user_context,
                parent: info.parent,
                title: info.title,
                has_planned_navigation: false,
            };
            state.send_event::<ContextCreated>(&params);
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
pub(crate) async fn unsubscribe(
    state: &Arc<BidiState>,
    params: UnsubscribeParameters,
) -> BidiResult<EmptyResult> {
    match params {
        UnsubscribeParameters::UnsubscribeByIdRequest(request) => {
            let ids: Vec<String> = request
                .subscriptions
                .as_slice()
                .iter()
                .map(|subscription| subscription.0.clone())
                .collect();
            state.subscriptions.lock().await.unsubscribe_by_ids(&ids)?;
        }
        UnsubscribeParameters::UnsubscribeByAttributesRequest(request) => {
            validate_events(request.events.as_slice())?;
            let events = request.events.into_vec();
            state
                .subscriptions
                .lock()
                .await
                .unsubscribe_by_events(&events, None)?;
        }
    }
    Ok(EmptyResult::default())
}

#[cfg(test)]
mod tests {
    use bidi_protocol::FromValue as _;
    use bidi_protocol::session::UnsubscribeParameters;
    use serde_json::json;

    #[test]
    fn unsubscribe_prefers_subscriptions_over_events_and_contexts() {
        let parsed = UnsubscribeParameters::from_value(&json!({
            "subscriptions": ["sub-1"],
            "events": ["log.entryAdded"],
            "contexts": ["ctx-1"],
        }))
        .expect("unsubscribe parameters should parse");

        match parsed {
            UnsubscribeParameters::UnsubscribeByIdRequest(request) => {
                assert_eq!(request.subscriptions.as_slice().len(), 1);
                assert_eq!(request.subscriptions.as_slice()[0].0, "sub-1");
            }
            UnsubscribeParameters::UnsubscribeByAttributesRequest(_) => {
                panic!("expected UnsubscribeByIdRequest when subscriptions is present");
            }
        }
    }
}
