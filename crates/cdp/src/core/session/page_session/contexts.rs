use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicI64, Ordering};

use browser::{FrameId, FrameInfo};
use cdp_protocol as protocol;
use cdp_protocol::runtime::ExecutionContextId;
use serde_json::{Value, json};

use super::PageState;
use crate::core::dispatch::{
    frame_object, is_potentially_trustworthy, secure_context_type, url_security_origin,
};

// https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#type-ExecutionContextId
#[derive(Default)]
pub(in crate::core::session) struct ExecutionContexts {
    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#event-executionContextCreated
    frames: HashMap<FrameId, ExecutionContextId>,
    isolated: HashMap<ExecutionContextId, (FrameId, String)>,
    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-createIsolatedWorld — a named world is recreated for every document its frame loads.
    isolated_worlds: HashMap<FrameId, Vec<String>>,
}

impl ExecutionContexts {
    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#event-consoleAPICalled
    pub(super) fn main(&self) -> Option<ExecutionContextId> {
        self.frames.get(&FrameId::MAIN).copied()
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-resolveNode
    pub(in crate::core::session) fn isolated_world(
        &self,
        context: ExecutionContextId,
    ) -> Option<String> {
        self.isolated.get(&context).map(|(_, name)| name.clone())
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-evaluate — contextId
    pub(in crate::core::session) fn resolve(
        &self,
        context: Option<ExecutionContextId>,
    ) -> (FrameId, Option<String>) {
        let Some(id) = context else {
            return (FrameId::MAIN, None);
        };
        if let Some((frame, name)) = self.isolated.get(&id) {
            return (*frame, Some(name.clone()));
        }
        let frame = self
            .frames
            .iter()
            .find(|(_, context)| **context == id)
            .map_or(FrameId::MAIN, |(frame, _)| *frame);
        (frame, None)
    }

    fn remove_frame(&mut self, frame: FrameId) -> Vec<ExecutionContextId> {
        let mut removed: Vec<ExecutionContextId> = self.frames.remove(&frame).into_iter().collect();
        self.isolated.retain(|context, (owner, _)| {
            let kept = *owner != frame;
            if !kept {
                removed.push(*context);
            }
            kept
        });
        removed
    }
}

// https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#type-ExecutionContextDescription — two sessions never share an id, so a uniqueId names one context.
fn next_context_id() -> ExecutionContextId {
    static NEXT: AtomicI64 = AtomicI64::new(1000);
    ExecutionContextId(NEXT.fetch_add(1, Ordering::Relaxed))
}

// https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#type-ExecutionContextDescription — uniqueId
fn context_unique_id(id: ExecutionContextId) -> String {
    format!("ctx-{}", id.0)
}

// https://source.chromium.org/chromium/chromium/src/+/main:third_party/blink/renderer/core/inspector/main_thread_debugger.cc — ContextGroupId auxData carries isDefault, type and frameId
fn context_aux_data(default: bool, frame_id: &str) -> serde_json::Map<String, Value> {
    let mut aux_data = serde_json::Map::new();
    aux_data.insert("isDefault".to_owned(), json!(default));
    aux_data.insert(
        "type".to_owned(),
        json!(if default { "default" } else { "isolated" }),
    );
    aux_data.insert("frameId".to_owned(), json!(frame_id));
    aux_data
}

impl PageState {
    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-enable
    pub(in crate::core::session) fn report_frame_contexts(&mut self, frame: FrameId, url: &str) {
        self.frame_urls.insert(frame, url.to_owned());
        self.replace_frame_contexts(frame, url);
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-createIsolatedWorld
    pub(in crate::core::session) fn create_isolated_world(
        &mut self,
        frame: FrameId,
        name: String,
    ) -> ExecutionContextId {
        let id = next_context_id();
        if !name.is_empty() {
            let worlds = self.contexts.isolated_worlds.entry(frame).or_default();
            if !worlds.contains(&name) {
                worlds.push(name.clone());
            }
            self.contexts.isolated.insert(id, (frame, name.clone()));
        }
        self.push_context_created(id, frame, false, name, "://".to_owned());
        id
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#event-executionContextsCleared
    pub(super) fn replace_all_contexts(&mut self, url: &str) {
        self.push_event(&protocol::runtime::ExecutionContextsClearedEvent {});
        self.contexts.frames.clear();
        self.contexts.isolated.clear();
        self.create_frame_contexts(FrameId::MAIN, url);
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#event-executionContextCreated
    fn replace_frame_contexts(&mut self, frame: FrameId, url: &str) {
        self.destroy_frame_contexts(frame);
        self.create_frame_contexts(frame, url);
    }

    fn create_frame_contexts(&mut self, frame: FrameId, url: &str) {
        let id = next_context_id();
        self.contexts.frames.insert(frame, id);
        self.push_context_created(id, frame, true, String::new(), url_security_origin(url));
        let worlds = self
            .contexts
            .isolated_worlds
            .get(&frame)
            .cloned()
            .unwrap_or_default();
        for world in worlds {
            self.create_world_context(frame, world, url);
        }
        // https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts#work-in-isolated-worlds — every extension world the document hosts has its own execution context.
        for world in self.tab.content_scripts(frame) {
            self.create_world_context(frame, world.name, url);
        }
    }

    fn create_world_context(&mut self, frame: FrameId, world: String, url: &str) {
        let id = next_context_id();
        self.contexts.isolated.insert(id, (frame, world.clone()));
        self.push_context_created(id, frame, false, world, url_security_origin(url));
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#event-executionContextCreated
    pub(super) fn push_content_script_context(&mut self, frame: FrameId, world: String) {
        let known = self
            .contexts
            .isolated
            .values()
            .any(|(owner, name)| *owner == frame && *name == world);
        if known {
            return;
        }
        let url = self.frame_urls.get(&frame).cloned().unwrap_or_default();
        self.create_world_context(frame, world, &url);
    }

    fn push_context_created(
        &mut self,
        id: ExecutionContextId,
        frame: FrameId,
        default: bool,
        name: String,
        origin: String,
    ) {
        let frame_id = self.protocol_frame_id(frame).0;
        self.push_event(&protocol::runtime::ExecutionContextCreatedEvent {
            context: protocol::runtime::ExecutionContextDescription {
                id,
                origin,
                name,
                unique_id: context_unique_id(id),
                aux_data: Some(context_aux_data(default, &frame_id)),
            },
        });
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#event-executionContextDestroyed
    fn destroy_frame_contexts(&mut self, frame: FrameId) {
        for id in self.contexts.remove_frame(frame) {
            self.push_event(&protocol::runtime::ExecutionContextDestroyedEvent {
                execution_context_id: id,
                execution_context_unique_id: context_unique_id(id),
            });
        }
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#event-frameAttached
    pub(super) fn frame_attached(&mut self, frame: FrameId, parent: FrameId) {
        self.frame_parents.insert(frame, parent);
        self.push_event(&protocol::page::FrameAttachedEvent {
            frame_id: self.protocol_frame_id(frame),
            parent_frame_id: self.protocol_frame_id(parent),
            stack: None,
        });
        self.report_frame_contexts(frame, "about:blank");
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#event-frameNavigated
    pub(super) fn frame_navigated(&mut self, frame: FrameId, parent: FrameId, url: &str) {
        self.frame_parents.insert(frame, parent);
        self.push_event(&protocol::page::FrameNavigatedEvent {
            frame: frame_object(
                &self.protocol_frame_id(frame).0,
                Some(&self.protocol_frame_id(parent).0),
                "",
                url,
                secure_context_type(url, self.has_insecure_ancestor(frame)),
            ),
            r#type: protocol::page::NavigationType::Navigation,
        });
        self.report_frame_contexts(frame, url);
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#event-frameDetached
    pub(super) fn frame_detached(&mut self, frame: FrameId, descendants: &[FrameInfo]) {
        self.push_event(&protocol::page::FrameDetachedEvent {
            frame_id: self.protocol_frame_id(frame),
            reason: protocol::page::FrameDetachedReason::Remove,
        });
        self.destroy_frame_contexts(frame);
        self.forget_frames(frame, descendants);
    }

    fn forget_frames(&mut self, frame: FrameId, descendants: &[FrameInfo]) {
        for id in descendants
            .iter()
            .map(|descendant| descendant.id)
            .chain([frame])
        {
            self.frame_urls.remove(&id);
            self.frame_parents.remove(&id);
        }
    }

    // https://w3c.github.io/webappsec-secure-contexts/#is-origin-trustworthy
    fn has_insecure_ancestor(&self, frame: FrameId) -> bool {
        let mut visited = HashSet::new();
        let mut parent = self.frame_parents.get(&frame).copied();
        while let Some(id) = parent {
            if !visited.insert(id) {
                return false;
            }
            if self
                .frame_urls
                .get(&id)
                .is_some_and(|url| !is_potentially_trustworthy(url))
            {
                return true;
            }
            parent = self.frame_parents.get(&id).copied();
        }
        false
    }
}
