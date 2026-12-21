// https://html.spec.whatwg.org/multipage/timers-and-user-prompts.html#simple-dialogs
// https://w3c.github.io/webdriver/#user-prompts
// https://w3c.github.io/webdriver-bidi/#module-browsingContext

use rt::SyncMutex;
use std::collections::HashMap;

use renderer::{FrameId, PromptKind, PromptOutcome};
use tokio::sync::{broadcast, oneshot};

use crate::actor::TabId;
use crate::automation::AutomationSessionId;
use crate::context::UserContextId;

const PROMPT_EVENT_CAPACITY: usize = 256;

// https://w3c.github.io/webdriver/#dfn-user-prompt-handler
// https://w3c.github.io/webdriver-bidi/#type-session-UserPromptHandlerType
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PromptBehavior {
    Accept,
    Dismiss,
    AcceptAndNotify,
    DismissAndNotify,
    Ignore,
}

impl PromptBehavior {
    #[must_use]
    pub const fn notifies(self) -> bool {
        matches!(
            self,
            Self::AcceptAndNotify | Self::DismissAndNotify | Self::Ignore
        )
    }

    #[must_use]
    pub const fn as_bidi_str(self) -> &'static str {
        match self {
            Self::Accept | Self::AcceptAndNotify => "accept",
            Self::Dismiss | Self::DismissAndNotify => "dismiss",
            Self::Ignore => "ignore",
        }
    }
}

// https://w3c.github.io/webdriver/#dfn-valid-prompt-types
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PromptType {
    Alert,
    BeforeUnload,
    Confirm,
    File,
    Prompt,
}

impl From<PromptKind> for PromptType {
    fn from(kind: PromptKind) -> Self {
        match kind {
            PromptKind::Alert => Self::Alert,
            PromptKind::Confirm => Self::Confirm,
            PromptKind::Prompt => Self::Prompt,
            PromptKind::BeforeUnload => Self::BeforeUnload,
        }
    }
}

// https://w3c.github.io/webdriver-bidi/#type-session-UserPromptHandler
// https://w3c.github.io/webdriver/#dfn-user-prompt-handler
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PromptBehaviorMap {
    pub alert: Option<PromptBehavior>,
    pub before_unload: Option<PromptBehavior>,
    pub confirm: Option<PromptBehavior>,
    pub file: Option<PromptBehavior>,
    pub prompt: Option<PromptBehavior>,
    pub default: Option<PromptBehavior>,
    pub fallback_default: Option<PromptBehavior>,
}

impl PromptBehaviorMap {
    // https://w3c.github.io/webdriver/#dfn-deserialize-as-an-unhandled-prompt-behavior
    #[must_use]
    pub const fn uniform(behavior: PromptBehavior) -> Self {
        Self {
            alert: None,
            before_unload: None,
            confirm: None,
            file: None,
            prompt: None,
            default: None,
            fallback_default: Some(behavior),
        }
    }

    const fn specific(self, kind: PromptType) -> Option<PromptBehavior> {
        match kind {
            PromptType::Alert => self.alert,
            PromptType::BeforeUnload => self.before_unload,
            PromptType::Confirm => self.confirm,
            PromptType::File => self.file,
            PromptType::Prompt => self.prompt,
        }
    }

    // https://w3c.github.io/webdriver-bidi/#get-navigables-user-prompt-handler
    #[must_use]
    pub fn override_for(self, kind: PromptType) -> Option<PromptBehavior> {
        self.specific(kind).or(self.default)
    }

    // https://w3c.github.io/webdriver/#dfn-get-the-prompt-handler
    #[must_use]
    pub fn resolve_type(self, kind: PromptType) -> PromptBehavior {
        if let Some(behavior) = self.override_for(kind) {
            return behavior;
        }
        match kind {
            PromptType::BeforeUnload => PromptBehavior::Accept,
            // https://w3c.github.io/webdriver-bidi/#webdriver-bidi-file-dialog-opened — unlike other prompts, a file dialog stays open unless a handler says otherwise.
            PromptType::File => self.fallback_default.unwrap_or(PromptBehavior::Ignore),
            PromptType::Alert | PromptType::Confirm | PromptType::Prompt => self
                .fallback_default
                .unwrap_or(PromptBehavior::DismissAndNotify),
        }
    }

    // https://w3c.github.io/webdriver/#dfn-get-the-prompt-handler
    #[must_use]
    pub fn resolve(self, kind: PromptKind) -> PromptBehavior {
        self.resolve_type(kind.into())
    }
}

// https://html.spec.whatwg.org/multipage/timers-and-user-prompts.html#simple-dialogs
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PromptRequest {
    pub frame: FrameId,
    pub kind: PromptKind,
    pub message: String,
    pub default_value: Option<String>,
}

pub type PromptHandler = dyn Fn(PromptRequest) -> PromptOutcome + Send + Sync;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActivePromptInfo {
    pub tab: TabId,
    pub frame: FrameId,
    pub kind: PromptKind,
    pub message: String,
    pub default_value: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PromptEvent {
    // https://w3c.github.io/webdriver-bidi/#event-browsingContext-userPromptOpened — `held` is true when the prompt stays open until the automation client answers it.
    Opened {
        info: ActivePromptInfo,
        handler: PromptBehavior,
        held: bool,
    },
    Closed {
        tab: TabId,
        frame: FrameId,
        kind: PromptKind,
        accepted: bool,
        user_text: Option<String>,
    },
}

impl PromptEvent {
    fn tab(&self) -> TabId {
        match self {
            Self::Opened { info, .. } => info.tab,
            Self::Closed { tab, .. } => *tab,
        }
    }
}

struct PendingPrompt {
    info: ActivePromptInfo,
    responder: oneshot::Sender<PromptOutcome>,
}

#[derive(Default)]
struct PromptState {
    session_defaults: HashMap<AutomationSessionId, (PromptBehaviorMap, bool)>,
    tab_behaviors: HashMap<(AutomationSessionId, TabId), PromptBehaviorMap>,
    // https://w3c.github.io/webdriver-bidi/#unhandled-prompt-behavior-overrides-map
    user_context_behaviors: HashMap<UserContextId, PromptBehaviorMap>,
    active: HashMap<TabId, PendingPrompt>,
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#finalize-a-cross-document-navigation — while a streamed document is in flight, prompt events that resolve without client input are held until the navigation commits, so a prompt opened by a parser script is reported after the commit its navigation returns.
    gated: std::collections::HashSet<TabId>,
    deferred: HashMap<TabId, Vec<PromptEvent>>,
}

impl PromptState {
    fn newest_default(&self) -> Option<(PromptBehaviorMap, bool)> {
        self.session_defaults
            .iter()
            .max_by_key(|(owner, _)| **owner)
            .map(|(_, entry)| *entry)
    }

    fn resolve_for(
        &self,
        tab: TabId,
        user_context: &UserContextId,
        kind: PromptType,
    ) -> Option<(PromptBehavior, bool)> {
        let mut best_tab: Option<(AutomationSessionId, PromptBehavior)> = None;
        for ((owner, behavior_tab), map) in &self.tab_behaviors {
            if *behavior_tab == tab && best_tab.is_none_or(|(best_owner, _)| *owner > best_owner) {
                best_tab = Some((*owner, map.resolve_type(kind)));
            }
        }
        if let Some((owner, behavior)) = best_tab {
            let hold = self
                .session_defaults
                .get(&owner)
                .is_some_and(|(_, hold)| *hold);
            return Some((behavior, hold));
        }
        let session = self.newest_default();
        // https://w3c.github.io/webdriver-bidi/#get-navigables-user-prompt-handler
        if let Some(behavior) = self
            .user_context_behaviors
            .get(user_context)
            .and_then(|map| map.override_for(kind))
        {
            return Some((behavior, session.is_some_and(|(_, hold)| hold)));
        }
        session.map(|(map, hold)| (map.resolve_type(kind), hold))
    }

    fn tab_has_policy(&self, tab: TabId) -> bool {
        !self.session_defaults.is_empty()
            || !self.user_context_behaviors.is_empty()
            || self
                .tab_behaviors
                .keys()
                .any(|(_, behavior_tab)| *behavior_tab == tab)
    }
}

pub struct PromptBroker {
    state: SyncMutex<PromptState>,
    events: broadcast::Sender<PromptEvent>,
}

impl Default for PromptBroker {
    fn default() -> Self {
        Self::new()
    }
}

impl PromptBroker {
    #[must_use]
    pub fn new() -> Self {
        let (events, _) = broadcast::channel(PROMPT_EVENT_CAPACITY);
        Self {
            state: SyncMutex::new(PromptState::default()),
            events,
        }
    }

    #[must_use]
    pub fn subscribe(&self) -> broadcast::Receiver<PromptEvent> {
        self.events.subscribe()
    }

    pub fn set_default_behavior(
        &self,
        owner: AutomationSessionId,
        behavior: Option<PromptBehaviorMap>,
        hold_for_classic: bool,
    ) {
        let mut state = self.state.lock();
        match behavior {
            Some(map) => {
                state
                    .session_defaults
                    .insert(owner, (map, hold_for_classic));
            }
            None => {
                state.session_defaults.remove(&owner);
            }
        }
    }

    pub fn set_tab_behavior(
        &self,
        owner: AutomationSessionId,
        tab: TabId,
        behavior: Option<PromptBehaviorMap>,
    ) {
        let mut state = self.state.lock();
        match behavior {
            Some(map) => {
                state.tab_behaviors.insert((owner, tab), map);
            }
            None => {
                state.tab_behaviors.remove(&(owner, tab));
            }
        }
    }

    // https://w3c.github.io/webdriver-bidi/#command-browser-createUserContext
    pub fn set_user_context_behavior(
        &self,
        user_context: &UserContextId,
        behavior: Option<PromptBehaviorMap>,
    ) {
        let mut state = self.state.lock();
        match behavior {
            Some(map) => {
                state
                    .user_context_behaviors
                    .insert(user_context.clone(), map);
            }
            None => {
                state.user_context_behaviors.remove(user_context);
            }
        }
    }

    // https://html.spec.whatwg.org/multipage/input.html#show-the-picker,-if-applicable
    // https://w3c.github.io/webdriver-bidi/#get-navigables-user-prompt-handler
    #[must_use]
    pub fn file_dialog_behavior(
        &self,
        tab: TabId,
        user_context: &UserContextId,
    ) -> Option<PromptBehavior> {
        self.state
            .lock()
            .resolve_for(tab, user_context, PromptType::File)
            .map(|(behavior, _)| behavior)
    }

    pub fn clear_owner_tab(&self, owner: AutomationSessionId, tab: TabId) {
        let pending = {
            let mut state = self.state.lock();
            state.tab_behaviors.remove(&(owner, tab));
            if state.tab_has_policy(tab) {
                None
            } else {
                state.active.remove(&tab)
            }
        };
        if let Some(pending) = pending {
            self.dismiss_pending(pending);
        }
    }

    pub fn clear_owner(&self, owner: AutomationSessionId) {
        let orphaned: Vec<PendingPrompt> = {
            let mut state = self.state.lock();
            state.session_defaults.remove(&owner);
            state
                .tab_behaviors
                .retain(|(rule_owner, _), _| *rule_owner != owner);
            let active_tabs: Vec<TabId> = state.active.keys().copied().collect();
            let mut removed = Vec::new();
            for tab in active_tabs {
                if !state.tab_has_policy(tab)
                    && let Some(pending) = state.active.remove(&tab)
                {
                    removed.push(pending);
                }
            }
            removed
        };
        for pending in orphaned {
            self.dismiss_pending(pending);
        }
    }

    #[must_use]
    pub fn active_prompt(&self, tab: TabId) -> Option<ActivePromptInfo> {
        self.state
            .lock()
            .active
            .get(&tab)
            .map(|pending| pending.info.clone())
    }

    pub fn handle_prompt(&self, tab: TabId, accept: bool, user_text: Option<String>) -> bool {
        let pending = self.state.lock().active.remove(&tab);
        let Some(pending) = pending else {
            return false;
        };
        let (outcome, closed_text) = if accept {
            let text = user_text.or_else(|| pending.info.default_value.clone());
            (PromptOutcome::Accepted { text: text.clone() }, text)
        } else {
            (PromptOutcome::Dismissed, None)
        };
        let _ = pending.responder.send(outcome);
        let _ = self.events.send(PromptEvent::Closed {
            tab: pending.info.tab,
            frame: pending.info.frame,
            kind: pending.info.kind,
            accepted: accept,
            user_text: closed_text,
        });
        true
    }

    pub fn dismiss_tab(&self, tab: TabId) {
        let pending = {
            let mut state = self.state.lock();
            state
                .tab_behaviors
                .retain(|(_, behavior_tab), _| *behavior_tab != tab);
            state.gated.remove(&tab);
            state.deferred.remove(&tab);
            state.active.remove(&tab)
        };
        if let Some(pending) = pending {
            self.dismiss_pending(pending);
        }
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#finalize-a-cross-document-navigation
    pub fn gate_prompt_events(&self, tab: TabId) {
        self.state.lock().gated.insert(tab);
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#finalize-a-cross-document-navigation
    pub fn release_prompt_events(&self, tab: TabId) {
        let deferred = {
            let mut state = self.state.lock();
            state.gated.remove(&tab);
            state.deferred.remove(&tab).unwrap_or_default()
        };
        for event in deferred {
            let _ = self.events.send(event);
        }
    }

    fn emit_event(&self, event: PromptEvent) {
        let tab = event.tab();
        {
            let mut state = self.state.lock();
            if state.gated.contains(&tab) {
                state.deferred.entry(tab).or_default().push(event);
                return;
            }
        }
        let _ = self.events.send(event);
    }

    fn dismiss_pending(&self, pending: PendingPrompt) {
        let _ = pending.responder.send(PromptOutcome::Dismissed);
        let _ = self.events.send(PromptEvent::Closed {
            tab: pending.info.tab,
            frame: pending.info.frame,
            kind: pending.info.kind,
            accepted: false,
            user_text: None,
        });
    }

    pub async fn open_prompt(
        &self,
        tab: TabId,
        user_context: &UserContextId,
        frame: FrameId,
        kind: PromptKind,
        message: String,
        default_value: Option<String>,
    ) -> PromptOutcome {
        let info = ActivePromptInfo {
            tab,
            frame,
            kind,
            message,
            default_value: default_value.clone(),
        };
        let (behavior, hold) = {
            let state = self.state.lock();
            match state.resolve_for(tab, user_context, kind.into()) {
                // https://w3c.github.io/webdriver/#dfn-user-prompt-handler — classic sessions always accept beforeunload prompts.
                Some((_, true)) if kind == PromptKind::BeforeUnload => {
                    (PromptBehavior::Accept, false)
                }
                Some((behavior, hold)) => (behavior, hold),
                None if kind == PromptKind::BeforeUnload => {
                    return PromptOutcome::Accepted { text: None };
                }
                None if self.events.receiver_count() > 0 => (PromptBehavior::Ignore, false),
                None => return PromptOutcome::Dismissed,
            }
        };
        if hold || behavior == PromptBehavior::Ignore {
            let (tx, rx) = oneshot::channel();
            {
                let mut state = self.state.lock();
                if let Some(previous) = state.active.insert(
                    tab,
                    PendingPrompt {
                        info: info.clone(),
                        responder: tx,
                    },
                ) {
                    let _ = previous.responder.send(PromptOutcome::Dismissed);
                }
            }
            let _ = self.events.send(PromptEvent::Opened {
                info,
                handler: behavior,
                held: true,
            });
            return rx.await.unwrap_or(PromptOutcome::Dismissed);
        }
        // https://w3c.github.io/webdriver-bidi/#webdriver-bidi-user-prompt-opened
        self.emit_event(PromptEvent::Opened {
            info,
            handler: behavior,
            held: false,
        });
        let accepted = matches!(
            behavior,
            PromptBehavior::Accept | PromptBehavior::AcceptAndNotify
        );
        let user_text = if accepted { default_value } else { None };
        self.emit_event(PromptEvent::Closed {
            tab,
            frame,
            kind,
            accepted,
            user_text: user_text.clone(),
        });
        if accepted {
            PromptOutcome::Accepted { text: user_text }
        } else {
            PromptOutcome::Dismissed
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn user_context(raw: &str) -> UserContextId {
        UserContextId::parse(raw).expect("user context id")
    }

    #[test]
    fn get_the_prompt_handler_follows_the_spec_fallbacks() {
        let string = PromptBehaviorMap::uniform(PromptBehavior::Ignore);
        assert_eq!(
            string.resolve_type(PromptType::Alert),
            PromptBehavior::Ignore
        );
        assert_eq!(
            string.resolve_type(PromptType::File),
            PromptBehavior::Ignore
        );
        assert_eq!(
            string.resolve_type(PromptType::BeforeUnload),
            PromptBehavior::Accept,
            "fallbackDefault does not apply to beforeUnload"
        );
        let map = PromptBehaviorMap {
            default: Some(PromptBehavior::Dismiss),
            ..PromptBehaviorMap::default()
        };
        assert_eq!(
            map.resolve_type(PromptType::BeforeUnload),
            PromptBehavior::Dismiss,
            "default applies to beforeUnload"
        );
        assert_eq!(
            PromptBehaviorMap::default().resolve_type(PromptType::Confirm),
            PromptBehavior::DismissAndNotify
        );
    }

    #[test]
    fn a_user_context_override_beats_the_session_handler() {
        let broker = PromptBroker::new();
        let owner = AutomationSessionId::new(1);
        let tab = TabId::new(7);
        let custom = user_context("user-context-1");
        broker.set_default_behavior(
            owner,
            Some(PromptBehaviorMap::uniform(PromptBehavior::Accept)),
            false,
        );
        broker.set_user_context_behavior(
            &custom,
            Some(PromptBehaviorMap {
                file: Some(PromptBehavior::Ignore),
                ..PromptBehaviorMap::default()
            }),
        );
        assert_eq!(
            broker.file_dialog_behavior(tab, &custom),
            Some(PromptBehavior::Ignore)
        );
        assert_eq!(
            broker.file_dialog_behavior(tab, &UserContextId::default_context()),
            Some(PromptBehavior::Accept)
        );
        let state = broker.state.lock();
        assert_eq!(
            state.resolve_for(tab, &custom, PromptType::Alert),
            Some((PromptBehavior::Accept, false)),
            "a type the override leaves unset uses the session handler"
        );
        drop(state);
        broker.set_user_context_behavior(&custom, None);
        assert_eq!(
            broker.file_dialog_behavior(tab, &custom),
            Some(PromptBehavior::Accept)
        );
    }

    #[test]
    fn a_session_without_a_file_handler_leaves_file_dialogs_open() {
        assert_eq!(
            PromptBehaviorMap::default().resolve_type(PromptType::File),
            PromptBehavior::Ignore
        );
        assert_eq!(
            PromptBehaviorMap::uniform(PromptBehavior::Accept).resolve_type(PromptType::File),
            PromptBehavior::Accept
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn beforeunload_prompts_are_accepted_without_a_bidi_handler() {
        let broker = PromptBroker::new();
        let tab = TabId::new(3);
        let context = UserContextId::default_context();
        let _events = broker.subscribe();
        assert_eq!(
            broker
                .open_prompt(
                    tab,
                    &context,
                    FrameId::MAIN,
                    PromptKind::BeforeUnload,
                    String::new(),
                    None
                )
                .await,
            PromptOutcome::Accepted { text: None },
            "no session"
        );
        broker.set_default_behavior(
            AutomationSessionId::new(1),
            Some(PromptBehaviorMap {
                before_unload: Some(PromptBehavior::Dismiss),
                ..PromptBehaviorMap::default()
            }),
            true,
        );
        assert_eq!(
            broker
                .open_prompt(
                    tab,
                    &context,
                    FrameId::MAIN,
                    PromptKind::BeforeUnload,
                    String::new(),
                    None
                )
                .await,
            PromptOutcome::Accepted { text: None },
            "a classic session"
        );
        broker.set_default_behavior(
            AutomationSessionId::new(1),
            Some(PromptBehaviorMap {
                before_unload: Some(PromptBehavior::Dismiss),
                ..PromptBehaviorMap::default()
            }),
            false,
        );
        assert_eq!(
            broker
                .open_prompt(
                    tab,
                    &context,
                    FrameId::MAIN,
                    PromptKind::BeforeUnload,
                    String::new(),
                    None
                )
                .await,
            PromptOutcome::Dismissed,
            "a BiDi session"
        );
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#finalize-a-cross-document-navigation — a prompt resolved without client input during a gated navigation reports its events only after the gate releases.
    #[tokio::test(flavor = "current_thread")]
    async fn auto_resolved_prompt_events_wait_for_the_navigation_gate() {
        let broker = PromptBroker::new();
        let mut events = broker.subscribe();
        let owner = AutomationSessionId::new(1);
        let gated_tab = TabId::new(3);
        let free_tab = TabId::new(4);
        let context = UserContextId::default_context();
        broker.set_default_behavior(
            owner,
            Some(PromptBehaviorMap::uniform(PromptBehavior::Dismiss)),
            false,
        );
        broker.gate_prompt_events(gated_tab);

        let outcome = broker
            .open_prompt(
                gated_tab,
                &context,
                FrameId::MAIN,
                PromptKind::Alert,
                "held".to_owned(),
                None,
            )
            .await;
        assert_eq!(outcome, PromptOutcome::Dismissed);
        assert!(
            events.try_recv().is_err(),
            "a gated tab's prompt events are deferred"
        );

        let outcome = broker
            .open_prompt(
                free_tab,
                &context,
                FrameId::MAIN,
                PromptKind::Alert,
                "free".to_owned(),
                None,
            )
            .await;
        assert_eq!(outcome, PromptOutcome::Dismissed);
        assert!(
            matches!(
                events.try_recv(),
                Ok(PromptEvent::Opened { info, .. }) if info.tab == free_tab
            ),
            "an ungated tab's prompt events arrive at once"
        );
        let _ = events.try_recv();
        let _ = events.try_recv();

        broker.release_prompt_events(gated_tab);
        assert!(
            matches!(
                events.try_recv(),
                Ok(PromptEvent::Opened { info, .. }) if info.tab == gated_tab
            ),
            "releasing the gate reports the deferred prompt"
        );
        assert!(
            matches!(
                events.try_recv(),
                Ok(PromptEvent::Closed { tab, .. }) if tab == gated_tab
            ),
            "the deferred close follows its open"
        );
    }

    #[test]
    fn no_session_means_no_file_dialog_policy() {
        let broker = PromptBroker::new();
        assert_eq!(
            broker.file_dialog_behavior(TabId::new(1), &UserContextId::default_context()),
            None
        );
    }
}
