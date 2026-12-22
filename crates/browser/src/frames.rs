// https://html.spec.whatwg.org/multipage/browsers.html#determining-the-creation-sandboxing-flags
// https://w3c.github.io/webappsec-csp/#sandbox

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};

use ::extensions::ExtensionId;
use renderer::{ContextName, FrameId, FrameKind, SandboxFlags, SerializedOrigin};
use url::Url;

use crate::site::Site;
use crate::wire::RendererAssignmentId;

// https://developer.chrome.com/docs/extensions/reference/api/scripting#type-InjectionResult — a document id names one committed document, and a new commit gets a new id.
static NEXT_DOCUMENT_ID: AtomicU64 = AtomicU64::new(1);

fn new_document_id() -> String {
    format!("{:032x}", NEXT_DOCUMENT_ID.fetch_add(1, Ordering::Relaxed))
}

// https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts#work-in-isolated-worlds — one isolated world per extension per frame, named after the extension.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContentScriptWorld {
    pub extension: ExtensionId,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrameInfo {
    pub id: FrameId,
    pub parent: Option<FrameId>,
    pub url: String,
    pub document_id: String,
    pub name: Option<ContextName>,
    pub content_scripts: Vec<ContentScriptWorld>,
}

#[derive(Clone, Debug)]
struct FrameEntry {
    parent: FrameId,
    document_id: String,
    creation: SandboxFlags,
    active: SandboxFlags,
    origin: Option<url::Origin>,
    site: Option<Site>,
    url: String,
    name: Option<ContextName>,
    order: u64,
    // https://wicg.github.io/private-network-access/#integration-with-html
    space: Option<net::AddressSpace>,
    // https://chromium.googlesource.com/chromium/src/+/main/docs/process_model_and_site_isolation.md#process-locks — the renderer that created the frame is the only one that may speak for it.
    host: Option<RendererAssignmentId>,
    // https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts#work-in-isolated-worlds
    content_scripts: Vec<ContentScriptWorld>,
}

// https://wicg.github.io/private-network-access/#integration-with-html
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MainSpace {
    Inherit,
    Set(net::AddressSpace),
}

impl MainSpace {
    pub(crate) fn resolve(self, inherited: net::AddressSpace) -> net::AddressSpace {
        match self {
            Self::Inherit => inherited,
            Self::Set(space) => space,
        }
    }
}

// https://html.spec.whatwg.org/multipage/browsers.html#determining-the-origin
// https://wicg.github.io/private-network-access/#integration-with-html
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct MainDocument {
    origin: Option<url::Origin>,
    space: net::AddressSpace,
}

impl MainDocument {
    pub(crate) fn new(url: &Url, space: MainSpace, previous: &Self) -> Self {
        Self {
            origin: if url.scheme() == "about" {
                previous.origin.clone()
            } else {
                // https://url.spec.whatwg.org/#origin — a chrome-extension URL has the tuple origin this browser assigns it, not the opaque origin `Url::origin` returns for unknown schemes
                Some(web_origin::from_url(url))
            },
            space: space.resolve(previous.space),
        }
    }

    pub(crate) fn space(&self) -> net::AddressSpace {
        self.space
    }
}

#[derive(Default)]
pub(crate) struct FrameTree {
    popup_sandbox: SandboxFlags,
    main_csp: SandboxFlags,
    main_url: String,
    main_document_id: String,
    main: MainDocument,
    // https://chromium.googlesource.com/chromium/src/+/main/docs/process_model_and_site_isolation.md#process-locks — the renderer that committed the document is the only one that may speak for it.
    main_host: Option<RendererAssignmentId>,
    next_order: u64,
    children: HashMap<FrameId, FrameEntry>,
    // https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts#work-in-isolated-worlds
    main_content_scripts: Vec<ContentScriptWorld>,
    // https://w3c.github.io/webdriver-bidi/#event-browsingContext-contextDestroyed
    detached: HashMap<FrameId, (u64, FrameInfo)>,
}

impl FrameTree {
    pub(crate) fn set_main_url(&mut self, url: String) {
        self.main_url = url;
    }

    #[must_use]
    pub(crate) fn main_url(&self) -> String {
        self.main_url.clone()
    }

    // https://html.spec.whatwg.org/multipage/browsers.html#determining-the-origin
    // https://wicg.github.io/private-network-access/#integration-with-html
    pub(crate) fn commit_main_document(
        &mut self,
        url: &Url,
        space: MainSpace,
        host: Option<RendererAssignmentId>,
    ) {
        self.main = MainDocument::new(url, space, &self.main);
        // https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts#run-time — the browser matches this document against its own committed URL, never one the renderer names later.
        self.main_url = url.to_string();
        self.main_document_id = new_document_id();
        self.main_host = host;
        self.main_content_scripts.clear();
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#finalize-a-cross-document-navigation — advancing the URL of the document already mounted keeps that document, so its host and the worlds it hosts stay recorded.
    pub(crate) fn advance_main_document(&mut self, url: &Url) {
        self.main = MainDocument::new(url, MainSpace::Inherit, &self.main);
        self.main_url = url.to_string();
    }

    // https://chromium.googlesource.com/chromium/src/+/main/docs/process_model_and_site_isolation.md#process-locks
    pub(crate) fn set_main_host(&mut self, host: RendererAssignmentId) {
        self.main_host = Some(host);
    }

    #[must_use]
    pub(crate) fn hosts_frame(&self, host: RendererAssignmentId, frame: FrameId) -> bool {
        self.frame_host(frame) == Some(host)
    }

    #[must_use]
    pub(crate) fn frame_host(&self, frame: FrameId) -> Option<RendererAssignmentId> {
        if frame == FrameId::MAIN {
            return self.main_host;
        }
        self.children.get(&frame).and_then(|entry| entry.host)
    }

    pub(crate) fn main_document_id(&self) -> &str {
        &self.main_document_id
    }

    pub(crate) fn main_document(&self) -> MainDocument {
        self.main.clone()
    }

    pub(crate) fn restore_main_document(&mut self, main: MainDocument) {
        self.main = main;
    }

    // https://wicg.github.io/private-network-access/#integration-with-html
    pub(crate) fn address_space(&self, frame: FrameId) -> Option<net::AddressSpace> {
        let mut current = frame;
        for _ in 0..=self.children.len() {
            if current == FrameId::MAIN {
                return Some(self.main.space);
            }
            let entry = self.children.get(&current)?;
            if let Some(space) = entry.space {
                return Some(space);
            }
            current = entry.parent;
        }
        None
    }

    // https://wicg.github.io/private-network-access/#integration-with-fetch
    pub(crate) fn address_space_for(&self, initiator: &url::Origin) -> net::AddressSpace {
        let mut spaces = Vec::new();
        if !initiator.is_tuple() || self.main.origin.as_ref() == Some(initiator) {
            spaces.push(self.main.space);
        }
        for (&frame, entry) in &self.children {
            let matches = !initiator.is_tuple() || entry.origin.as_ref() == Some(initiator);
            if matches && let Some(space) = self.address_space(frame) {
                spaces.push(space);
            }
        }
        spaces
            .into_iter()
            .max()
            .unwrap_or(net::AddressSpace::Public)
    }

    pub(crate) fn set_child_url(&mut self, frame: FrameId, url: String) {
        if let Some(entry) = self.children.get_mut(&frame) {
            entry.url = url;
        }
    }

    #[must_use]
    pub(crate) fn parent_of(&self, frame: FrameId) -> Option<FrameId> {
        self.children.get(&frame).map(|entry| entry.parent)
    }

    #[must_use]
    pub(crate) fn frame_url(&self, frame: FrameId) -> Option<String> {
        if frame == FrameId::MAIN {
            return Some(if self.main_url.is_empty() {
                "about:blank".to_owned()
            } else {
                self.main_url.clone()
            });
        }
        self.children.get(&frame).map(|entry| entry.url.clone())
    }

    #[must_use]
    pub(crate) fn snapshot(&self, main_name: Option<ContextName>) -> Vec<FrameInfo> {
        let mut out = Vec::with_capacity(self.children.len() + 1);
        out.push(FrameInfo {
            id: FrameId::MAIN,
            parent: None,
            url: if self.main_url.is_empty() {
                "about:blank".to_owned()
            } else {
                self.main_url.clone()
            },
            document_id: self.main_document_id.clone(),
            name: main_name,
            content_scripts: self.main_content_scripts.clone(),
        });
        let mut ordered: Vec<(FrameId, &FrameEntry)> = self
            .children
            .iter()
            .map(|(&id, entry)| (id, entry))
            .collect();
        ordered.sort_by_key(|(_, entry)| entry.order);
        for (id, entry) in ordered {
            out.push(FrameInfo {
                id,
                parent: Some(entry.parent),
                url: entry.url.clone(),
                document_id: entry.document_id.clone(),
                name: entry.name.clone(),
                content_scripts: entry.content_scripts.clone(),
            });
        }
        out
    }

    // https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts#work-in-isolated-worlds
    pub(crate) fn set_content_scripts(&mut self, frame: FrameId, worlds: Vec<ContentScriptWorld>) {
        if frame == FrameId::MAIN {
            self.main_content_scripts = worlds;
        } else if let Some(entry) = self.children.get_mut(&frame) {
            entry.content_scripts = worlds;
        }
    }

    #[must_use]
    pub(crate) fn content_scripts(&self, frame: FrameId) -> Vec<ContentScriptWorld> {
        if frame == FrameId::MAIN {
            self.main_content_scripts.clone()
        } else {
            self.children
                .get(&frame)
                .map_or_else(Vec::new, |entry| entry.content_scripts.clone())
        }
    }

    pub(crate) fn ancestor_origins(&self, frame: FrameId) -> Vec<url::Origin> {
        let mut ancestors = Vec::new();
        let mut current = self.children.get(&frame).map(|entry| entry.parent);
        let mut steps = 0usize;
        while let Some(parent) = current {
            if steps > self.children.len() {
                break;
            }
            steps += 1;
            if parent == FrameId::MAIN {
                if let Some(origin) = &self.main.origin {
                    ancestors.push(origin.clone());
                }
                break;
            }
            let Some(entry) = self.children.get(&parent) else {
                break;
            };
            if let Some(origin) = &entry.origin {
                ancestors.push(origin.clone());
            }
            current = Some(entry.parent);
        }
        ancestors
    }
    // https://html.spec.whatwg.org/multipage/browsers.html#popup-sandboxing-flag-set
    pub(crate) fn set_popup_sandbox(&mut self, sandbox: SandboxFlags) {
        self.popup_sandbox = sandbox;
    }

    #[cfg(test)]
    pub(crate) fn popup_sandbox(&self) -> SandboxFlags {
        self.popup_sandbox
    }

    pub(crate) fn main_csp(&self) -> SandboxFlags {
        self.main_csp
    }

    pub(crate) fn reset_main_csp(&mut self, csp: SandboxFlags) {
        self.main_csp = csp;
    }

    pub(crate) fn register(
        &mut self,
        frame: FrameId,
        parent: FrameId,
        kind: FrameKind,
        reported: SandboxFlags,
        host: RendererAssignmentId,
    ) -> bool {
        if frame == FrameId::MAIN || self.children.contains_key(&frame) {
            return false;
        }
        let parent_active = match self.children.get(&parent) {
            Some(parent_record) => parent_record.active,
            None if parent == FrameId::MAIN => self.popup_sandbox.union(self.main_csp),
            None => return false,
        };
        let creation = match kind {
            FrameKind::Child => parent_active.union(reported),
            FrameKind::Auxiliary => parent_active.auxiliary_flags(),
        };
        let order = self.next_order;
        self.next_order = self.next_order.saturating_add(1);
        self.children.insert(
            frame,
            FrameEntry {
                parent,
                document_id: new_document_id(),
                creation,
                active: creation,
                origin: None,
                site: None,
                url: "about:blank".to_owned(),
                name: None,
                order,
                space: None,
                host: Some(host),
                content_scripts: Vec::new(),
            },
        );
        true
    }

    pub(crate) fn sandbox(&self, frame: FrameId) -> Option<SandboxFlags> {
        if frame == FrameId::MAIN {
            return Some(self.popup_sandbox.union(self.main_csp));
        }
        self.children.get(&frame).map(|entry| entry.active)
    }

    // https://html.spec.whatwg.org/multipage/browsers.html#determining-the-origin — only an http(s) document's origin is its URL's origin; about/blank/data omits here so the caller asks the actor, whose renderer reports the inherited or opaque origin.
    pub(crate) fn origin(&self, frame: FrameId) -> Option<url::Origin> {
        if self.sandbox(frame)?.origin_is_opaque() {
            return Some(url::Origin::new_opaque());
        }
        let url = Url::parse(&self.frame_url(frame)?).ok()?;
        if !matches!(url.scheme(), "http" | "https") {
            return None;
        }
        if frame == FrameId::MAIN {
            return self.main.origin.clone();
        }
        self.children
            .get(&frame)
            .and_then(|entry| entry.origin.clone())
    }

    pub(crate) fn commit_child(
        &mut self,
        frame: FrameId,
        url: &Url,
        csp: SandboxFlags,
        space: net::AddressSpace,
    ) {
        if frame == FrameId::MAIN {
            return;
        }
        if let Some(entry) = self.children.get_mut(&frame) {
            entry.active = entry.creation.union(csp);
            entry.document_id = new_document_id();
            entry.url = url.to_string();
            entry.space = Some(space);
            entry.content_scripts.clear();
            if entry.active.origin_is_opaque() {
                entry.origin = Some(url::Origin::new_opaque());
                entry.site = None;
            } else {
                entry.origin = Some(web_origin::from_url(url));
                entry.site = Site::for_url(url);
            }
        }
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#attempt-to-populate-the-history-entry's-document — a failed or blocked navigation shows a document of an opaque origin.
    pub(crate) fn commit_child_error(&mut self, frame: FrameId, url: &Url) {
        if let Some(entry) = self.children.get_mut(&frame) {
            entry.active = entry.creation;
            entry.document_id = new_document_id();
            entry.url = url.to_string();
            entry.space = None;
            entry.content_scripts.clear();
            entry.origin = Some(url::Origin::new_opaque());
            entry.site = None;
        }
    }

    pub(crate) fn remove(&mut self, frame: FrameId) -> bool {
        if frame == FrameId::MAIN {
            return false;
        }
        let mut stack = vec![frame];
        while let Some(target) = stack.pop() {
            self.detach(target);
            let children: Vec<FrameId> = self
                .children
                .iter()
                .filter_map(|(id, entry)| (entry.parent == target).then_some(*id))
                .collect();
            stack.extend(children);
        }
        true
    }

    pub(crate) fn clear(&mut self) {
        self.children.clear();
        self.detached.clear();
    }

    pub(crate) fn detach_children(&mut self) {
        let ids: Vec<FrameId> = self.children.keys().copied().collect();
        for id in ids {
            self.detach(id);
        }
    }

    fn detach(&mut self, frame: FrameId) {
        if let Some(entry) = self.children.remove(&frame) {
            let info = FrameInfo {
                id: frame,
                parent: Some(entry.parent),
                url: entry.url,
                document_id: entry.document_id,
                name: entry.name,
                content_scripts: Vec::new(),
            };
            self.detached.insert(frame, (entry.order, info));
        }
    }

    // https://w3c.github.io/webdriver-bidi/#event-browsingContext-contextDestroyed — the destroyed frame first, then its destroyed descendants in creation order.
    pub(crate) fn take_detached(&mut self, frame: FrameId) -> Option<Vec<FrameInfo>> {
        let (_, root) = self.detached.remove(&frame)?;
        let mut descendants: Vec<(u64, FrameInfo)> = Vec::new();
        let mut stack = vec![frame];
        while let Some(target) = stack.pop() {
            let children: Vec<FrameId> = self
                .detached
                .iter()
                .filter(|(_, (_, info))| info.parent == Some(target))
                .map(|(id, _)| *id)
                .collect();
            for id in children {
                let Some((order, info)) = self.detached.remove(&id) else {
                    continue;
                };
                stack.push(id);
                descendants.push((order, info));
            }
        }
        descendants.sort_by_key(|(order, _)| *order);
        let mut out = Vec::with_capacity(descendants.len() + 1);
        out.push(root);
        out.extend(descendants.into_iter().map(|(_, info)| info));
        Some(out)
    }

    pub(crate) fn authorize_origin(
        &self,
        main: &Site,
        claim: &SerializedOrigin,
    ) -> Option<url::Origin> {
        main.authorize_origin(claim).or_else(|| {
            self.children
                .values()
                .filter_map(|entry| entry.site.as_ref())
                .find_map(|site| site.authorize_origin(claim))
        })
    }

    // https://chromium.googlesource.com/chromium/src/+/main/docs/process_model_and_site_isolation.md#process-locks
    pub(crate) fn hosted_sites(&self) -> impl Iterator<Item = &Site> {
        self.children
            .values()
            .filter_map(|entry| entry.site.as_ref())
    }

    pub(crate) fn allows_url(&self, main: &Site, url: &Url) -> bool {
        main.allows_url(url)
            || self
                .children
                .values()
                .filter_map(|entry| entry.site.as_ref())
                .any(|site| site.allows_url(url))
    }

    pub(crate) fn allows_message_origin(&self, main: &Site, claim: &SerializedOrigin) -> bool {
        main.allows_message_origin(claim)
            || self
                .children
                .values()
                .filter_map(|entry| entry.site.as_ref())
                .any(|site| site.allows_message_origin(claim))
    }
}

#[cfg(test)]
mod tests {
    use super::{FrameId, FrameTree, MainSpace};
    use crate::wire::RendererAssignmentId;
    use renderer::{FrameKind, SandboxFlags};
    use url::Url;

    // https://html.spec.whatwg.org/multipage/browsers.html#determining-the-origin
    // https://wicg.github.io/private-network-access/#integration-with-html
    #[test]
    fn a_main_document_stamp_inherits_or_replaces_the_space() {
        let mut tree = FrameTree::default();
        let local = Url::parse("http://intranet.test/").expect("url");
        tree.commit_main_document(&local, MainSpace::Set(net::AddressSpace::Local), None);
        assert_eq!(
            tree.address_space(FrameId::MAIN),
            Some(net::AddressSpace::Local)
        );

        let about = Url::parse("about:blank").expect("url");
        tree.commit_main_document(&about, MainSpace::Inherit, None);
        assert_eq!(
            tree.address_space(FrameId::MAIN),
            Some(net::AddressSpace::Local),
            "about:blank keeps the committed space"
        );
        assert_eq!(
            tree.address_space_for(&local.origin()),
            net::AddressSpace::Local,
            "about:blank keeps the committed origin"
        );

        let public = Url::parse("https://public.example/").expect("url");
        tree.commit_main_document(&public, MainSpace::Set(net::AddressSpace::Public), None);
        assert_eq!(
            tree.address_space(FrameId::MAIN),
            Some(net::AddressSpace::Public)
        );
        assert_eq!(
            tree.address_space_for(&public.origin()),
            net::AddressSpace::Public,
            "a new document replaces the origin and the space together"
        );
    }

    // https://url.spec.whatwg.org/#origin
    // https://wicg.github.io/private-network-access/#integration-with-html
    #[test]
    fn an_extension_document_keeps_its_tuple_origin_and_loopback_space() {
        let page = Url::parse("chrome-extension://abcdefghijklmnopabcdefghijklmnop/page.html")
            .expect("url");
        let renderer_origin = url::Origin::Tuple(
            "chrome-extension".to_owned(),
            url::Host::Domain("abcdefghijklmnopabcdefghijklmnop".to_owned()),
            0,
        );
        let mut tree = FrameTree::default();
        tree.commit_main_document(&page, MainSpace::Set(net::AddressSpace::Local), None);
        assert_eq!(
            tree.address_space_for(&renderer_origin),
            net::AddressSpace::Local,
            "the renderer's extension origin names the committed document"
        );
    }

    // https://chromium.googlesource.com/chromium/src/+/main/docs/process_model_and_site_isolation.md#process-locks
    #[test]
    fn only_the_renderer_that_committed_a_frame_may_speak_for_it() {
        let mut tree = FrameTree::default();
        let url = Url::parse("https://site.example/").expect("url");
        let first = RendererAssignmentId::new(1);
        let second = RendererAssignmentId::new(2);
        tree.commit_main_document(&url, MainSpace::Inherit, Some(first));
        assert!(tree.hosts_frame(first, FrameId::MAIN));
        assert!(
            !tree.hosts_frame(second, FrameId::MAIN),
            "another renderer cannot speak for this tab's document"
        );

        let child = FrameId::new(4);
        assert!(tree.register(
            child,
            FrameId::MAIN,
            FrameKind::Child,
            SandboxFlags::empty(),
            first,
        ));
        assert!(tree.hosts_frame(first, child));
        assert!(
            !tree.hosts_frame(second, child),
            "another renderer cannot speak for a frame it did not create"
        );
        assert!(
            !tree.hosts_frame(first, FrameId::new(5)),
            "a frame this tab never registered is not hosted"
        );
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#finalize-a-cross-document-navigation
    #[test]
    fn advancing_the_document_keeps_its_host() {
        let mut tree = FrameTree::default();
        let host = RendererAssignmentId::new(1);
        let start = Url::parse("https://site.example/start").expect("url");
        tree.commit_main_document(&start, MainSpace::Inherit, Some(host));
        let next = Url::parse("https://site.example/next").expect("url");
        tree.advance_main_document(&next);
        assert!(
            tree.hosts_frame(host, FrameId::MAIN),
            "a same-document URL change does not hand the document to another renderer"
        );
        assert_eq!(
            tree.frame_url(FrameId::MAIN).as_deref(),
            Some(next.as_str())
        );
    }
}
