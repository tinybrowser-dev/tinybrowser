use std::collections::VecDeque;
use std::time::Duration;

use url::Url;

use super::Task;
use crate::protocol::{FrameId, PolicyContainer, ResponseHead, ResponseSource, StreamId, TimerId};
use crate::task_queue::TaskSource;

// https://html.spec.whatwg.org/multipage/semantics.html#attr-meta-http-equiv-refresh
#[derive(Default)]
pub(super) enum RefreshState {
    #[default]
    Idle,
    Pending {
        target: Url,
        delay: Duration,
    },
    Armed {
        timer: TimerId,
        target: Url,
    },
    Fired,
}

impl RefreshState {
    pub(super) fn is_scheduled(&self) -> bool {
        !matches!(self, Self::Idle)
    }

    pub(super) fn schedule(&mut self, target: Url, delay: Duration) {
        if matches!(self, Self::Idle) {
            *self = Self::Pending { target, delay };
        }
    }

    pub(super) fn arm(&mut self, schedule_timer: impl FnOnce(Duration) -> TimerId) {
        let Self::Pending { target, delay } = std::mem::take(self) else {
            return;
        };
        let timer = schedule_timer(delay);
        *self = Self::Armed { timer, target };
    }

    pub(super) fn take_due(&mut self, id: TimerId) -> Option<Url> {
        let Self::Armed { timer, .. } = self else {
            return None;
        };
        if *timer != id {
            return None;
        }
        let Self::Armed { target, .. } = std::mem::replace(self, Self::Fired) else {
            return None;
        };
        Some(target)
    }

    pub(super) fn reset(&mut self) -> Option<TimerId> {
        match std::mem::take(self) {
            Self::Armed { timer, .. } => Some(timer),
            Self::Idle | Self::Pending { .. } | Self::Fired => None,
        }
    }
}

#[derive(Default)]
pub(super) struct CspState {
    pub(super) pending_events: VecDeque<(TaskSource, Task)>,
    pub(super) reporting_endpoints: Vec<(String, String)>,
    pub(super) http_status: u16,
    pub(super) embedder_reports: Vec<(FrameId, Vec<net::csp::Violation>)>,
}

impl CspState {
    pub(super) fn set_reporting_endpoints(&mut self, endpoints: Option<&str>) {
        self.reporting_endpoints =
            endpoints.map_or_default(net::csp::parse_reporting_endpoints_value);
    }

    pub(super) fn clear_pending_events(&mut self) {
        self.pending_events.clear();
    }
}

// https://html.spec.whatwg.org/multipage/document-lifecycle.html#navigate-html
pub(super) struct DocumentBody {
    pub(super) stream: StreamId,
    pub(super) received: u64,
    pub(super) timing: Option<Box<super::ContainerTiming>>,
}

pub(super) struct ResponseStage {
    pub(super) container_timing: Option<Box<super::ContainerTiming>>,
    pub(super) body: Option<DocumentBody>,
    pub(super) character_set: &'static encoding_rs::Encoding,
    pub(super) content_type: Option<String>,
    pub(super) policy: Option<PolicyContainer>,
    pub(super) creator_secure_context: Option<bool>,
    pub(super) creator_cross_origin_isolated: Option<bool>,
    pub(super) inherited_policy: Option<PolicyContainer>,
    pub(super) sniff_header: Vec<u8>,
    pub(super) apply_mime_sniff: bool,
    pub(super) mime_guard: crate::sniff::MimeGuard,
}

impl Default for ResponseStage {
    fn default() -> Self {
        Self {
            container_timing: None,
            body: None,
            character_set: encoding_rs::UTF_8,
            content_type: None,
            policy: None,
            creator_secure_context: None,
            creator_cross_origin_isolated: None,
            inherited_policy: None,
            sniff_header: Vec::new(),
            apply_mime_sniff: false,
            mime_guard: crate::sniff::MimeGuard::default(),
        }
    }
}

impl ResponseStage {
    pub(super) fn reset_for_parse(&mut self) {
        self.content_type = None;
        self.policy = None;
        self.sniff_header.clear();
        self.apply_mime_sniff = false;
        self.mime_guard = crate::sniff::MimeGuard::default();
        self.character_set = encoding_rs::UTF_8;
    }

    pub(super) fn stage_head(&mut self, head: &ResponseHead, top_level: bool) {
        let policy = head.source.policy();
        self.content_type.clone_from(&head.content_type);
        let creator_secure_context = match &head.source {
            ResponseSource::Http(_) => self.creator_secure_context,
            ResponseSource::Local { inherited } => inherited
                .as_ref()
                .map(|p| p.secure_context)
                .or(self.creator_secure_context),
        };
        let creator = match creator_secure_context {
            None => secure_context::CreatorContext::None,
            Some(true) => secure_context::CreatorContext::Secure,
            Some(false) => secure_context::CreatorContext::Insecure,
        };
        let secure_context = secure_context::is_secure_environment(&head.url, creator);
        let creator_isolated = match &head.source {
            ResponseSource::Http(_) => self.creator_cross_origin_isolated,
            ResponseSource::Local { inherited } => inherited
                .as_ref()
                .map(|p| p.cross_origin_isolated)
                .or(self.creator_cross_origin_isolated),
        };
        let cross_origin_isolated = match &head.source {
            ResponseSource::Local { .. } => policy.cross_origin_isolated,
            ResponseSource::Http(_) => {
                secure_context
                    && policy.cross_origin_embedder_policy.compatible()
                    && (if top_level {
                        matches!(
                            policy.cross_origin_opener_policy,
                            crate::protocol::CrossOriginOpenerPolicy::SameOrigin
                                | crate::protocol::CrossOriginOpenerPolicy::SameOriginPlusCoep
                        )
                    } else {
                        creator_isolated.unwrap_or(false)
                    })
            }
        };
        self.policy = Some(PolicyContainer {
            csp: policy.csp.clone(),
            required_csp: policy.required_csp.clone(),
            sandbox: policy.sandbox,
            referrer_policy: policy.referrer_policy,
            secure_context,
            cross_origin_opener_policy: policy.cross_origin_opener_policy,
            cross_origin_embedder_policy: policy.cross_origin_embedder_policy,
            cross_origin_isolated,
            address_space: policy.address_space,
        });
        self.apply_mime_sniff = true;
        self.mime_guard = crate::sniff::MimeGuard {
            no_sniff: head.source.no_sniff(),
            http: head.source.is_http(),
        };
    }

    pub(super) fn push_sniff_bytes(&mut self, bytes: &[u8]) {
        if self.sniff_header.len() < crate::sniff::RESOURCE_HEADER_LEN {
            let room = crate::sniff::RESOURCE_HEADER_LEN - self.sniff_header.len();
            self.sniff_header.extend(bytes.iter().copied().take(room));
        }
    }

    pub(super) fn sniff_content_type(&mut self) {
        if !self.apply_mime_sniff {
            return;
        }
        let raw = self.content_type.as_deref();
        let supplied = raw.and_then(crate::sniff::extract_mime_type);
        let apache = self.mime_guard.http && raw.is_some_and(crate::sniff::apache_bug_content_type);
        self.content_type = Some(crate::sniff::sniff_mime(
            &self.sniff_header,
            supplied.as_ref(),
            self.mime_guard.no_sniff,
            apache,
        ));
    }
}

// https://html.spec.whatwg.org/multipage/browsers.html#creating-a-new-browsing-context
pub(super) struct InitialBlank {
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate — false once a navigation starts, even while the initial about:blank is still the active document.
    pub(super) active: bool,
    pub(super) origin: Option<super::InheritedOrigin>,
    // https://html.spec.whatwg.org/multipage/document-lifecycle.html#initialise-the-document-object
    pub(super) window: crate::js::world::WindowObject,
}

impl InitialBlank {
    pub(super) const fn new() -> Self {
        Self {
            active: true,
            origin: None,
            window: crate::js::world::WindowObject::New,
        }
    }
}
