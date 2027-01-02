// https://html.spec.whatwg.org/multipage/parsing.html#speculative-html-parsing

use url::Url;

use super::{DialContext, Document, QueuedDial};
use crate::dom::tree::NodeId;
use layout::preload_scanner::{
    ParserPosition, SpeculativeImage, SpeculativeScript, SpeculativeStylesheet, SpeculativeToken,
};

// https://html.spec.whatwg.org/multipage/parsing.html#start-the-speculative-html-parser — the document state that the unread input will change before its elements fetch
pub(super) struct SpeculativeSettings {
    base_url: Url,
    // https://html.spec.whatwg.org/multipage/semantics.html#frozen-base-url — only the first base element with an href counts
    base_frozen: bool,
    csp: net::csp::List,
    referrer_policy: Option<net::ReferrerPolicy>,
}

// https://html.spec.whatwg.org/multipage/webappapis.html#script-fetch-options
pub(super) struct ClassicScriptRequest {
    pub(super) crossorigin: Option<::dom::request::CorsSetting>,
    pub(super) referrer_policy: net::ReferrerPolicy,
    pub(super) integrity: Option<String>,
    pub(super) csp: net::csp::List,
}

fn cors_setting(value: Option<&str>) -> Option<::dom::request::CorsSetting> {
    value.map(::dom::request::CorsSetting::parse)
}

fn requested_referrer_policy(value: Option<&str>) -> Option<::dom::request::ReferrerPolicy> {
    value.and_then(::dom::request::ReferrerPolicy::parse)
}

impl SpeculativeSettings {
    // https://w3c.github.io/webappsec-referrer-policy/#integration-with-html
    fn resolved_referrer_policy(&self, attribute: Option<&str>) -> net::ReferrerPolicy {
        requested_referrer_policy(attribute)
            .map(crate::protocol::referrer_policy)
            .or(self.referrer_policy)
            .unwrap_or_default()
    }
}

impl Document {
    // https://html.spec.whatwg.org/multipage/scripting.html#prepare-the-script-element
    pub(super) fn classic_script_dial(
        &self,
        context: DialContext,
        url: &Url,
        script: ClassicScriptRequest,
    ) -> QueuedDial {
        let initiator = self.dial_initiator();
        let mut dial = QueuedDial::new(
            context,
            crate::protocol::RequestPolicy::ClassicScript {
                crossorigin: crate::protocol::cross_origin(script.crossorigin),
            },
            url,
            &initiator,
        );
        dial.req.referrer = crate::protocol::ReferrerRequest::Client {
            url: self.referrer_url(),
        };
        dial.req.referrer_policy = script.referrer_policy;
        dial.req.csp = Some(Box::new(crate::RedirectGate::new(
            script.csp,
            &initiator,
            net::csp::Destination::Script,
        )));
        dial.req.integrity = script.integrity;
        dial
    }

    // https://html.spec.whatwg.org/multipage/scripting.html#prepare-the-script-element
    pub(super) fn element_script_dial(
        &self,
        context: DialContext,
        url: &Url,
        element: NodeId,
    ) -> QueuedDial {
        let options = self.world.borrow().subresource_options(element);
        let (csp, inherited) = {
            let world = self.world.borrow();
            let doc = world.doc();
            (doc.policy.csp.clone(), doc.policy.referrer_policy)
        };
        self.classic_script_dial(
            context,
            url,
            ClassicScriptRequest {
                crossorigin: options.crossorigin,
                referrer_policy: options
                    .referrer_policy
                    .map(crate::protocol::referrer_policy)
                    .or(inherited)
                    .unwrap_or_default(),
                integrity: self.script_integrity(element),
                csp,
            },
        )
    }

    fn speculative_settings(&self) -> SpeculativeSettings {
        let world = self.world.borrow();
        let base_frozen = world
            .main_document()
            .is_some_and(|parsed| crate::js::world::first_base_element(parsed.view()).is_some());
        let base_url = world.main_base_url();
        let doc = world.doc();
        SpeculativeSettings {
            base_url,
            base_frozen,
            csp: doc.policy.csp.clone(),
            referrer_policy: doc.policy.referrer_policy,
        }
    }

    // https://html.spec.whatwg.org/multipage/parsing.html#start-the-speculative-html-parser
    pub(super) fn scan_ahead(&mut self, document: u32) {
        let position = {
            let world = self.world.borrow();
            let Some(blocking) = world.doc().state.pending_blocking_script else {
                return;
            };
            world
                .with_main_document(|parsed| {
                    let base = parsed.base();
                    crate::dom::tree::is_connected(base, blocking)
                        .then(|| ParserPosition::after_script(base, blocking))
                })
                .flatten()
        };
        let Some(position) = position else {
            return;
        };
        let Some(scan) = super::parser::scan_preloads(&self.world, document, position) else {
            return;
        };
        if scan.tokens.is_empty() {
            return;
        }
        let mut settings = match self.speculation.take() {
            Some(settings) if !scan.restarted => settings,
            _ => self.speculative_settings(),
        };
        for token in scan.tokens {
            self.speculate(&mut settings, token);
        }
        self.speculation = Some(settings);
    }

    // https://html.spec.whatwg.org/multipage/parsing.html#speculative-fetch
    fn speculate(&mut self, settings: &mut SpeculativeSettings, token: SpeculativeToken) {
        let dial = match token {
            SpeculativeToken::BaseHref(href) => {
                self.speculate_on_base(settings, &href);
                None
            }
            SpeculativeToken::ContentSecurityPolicy(content) => {
                if !self.world.borrow().csp_bypassed() {
                    settings.csp.push_meta(&content);
                }
                None
            }
            SpeculativeToken::ReferrerPolicy(content) => {
                if let Some(policy) = net::ReferrerPolicy::from_meta(&content) {
                    settings.referrer_policy = Some(policy);
                }
                None
            }
            SpeculativeToken::Stylesheet(stylesheet) => {
                self.speculative_stylesheet(settings, stylesheet)
            }
            SpeculativeToken::Script(script) => self.speculative_script(settings, script),
            SpeculativeToken::Image(image) => self.speculative_image(settings, &image),
        };
        if let Some(mut dial) = dial {
            // https://w3c.github.io/webappsec-upgrade-insecure-requests/#upgrade-request
            if settings.csp.upgrades_insecure_requests() {
                Self::upgrade_scheme(&mut dial.req.url);
            }
            self.queue_dial(dial);
        }
    }

    // https://html.spec.whatwg.org/multipage/semantics.html#set-the-frozen-base-url
    fn speculate_on_base(&self, settings: &mut SpeculativeSettings, href: &str) {
        if settings.base_frozen {
            return;
        }
        settings.base_frozen = true;
        let Some(url) = settings
            .base_url
            .join(href)
            .ok()
            .filter(|url| !matches!(url.scheme(), "data" | "javascript"))
        else {
            return;
        };
        let world = self.world.borrow();
        let doc = world.doc();
        let violations = settings
            .csp
            .check_base(&doc.origin, &doc.document_url, &url);
        if !net::csp::blocks(&violations) {
            settings.base_url = url;
        }
    }

    fn speculative_url(&self, settings: &SpeculativeSettings, spec: &str) -> Option<Url> {
        let encoding = self.world.borrow().main_character_set();
        ::dom::encoding_parse_url(spec, &settings.base_url, encoding)
            .filter(|url| matches!(url.scheme(), "http" | "https"))
    }

    // https://w3c.github.io/webappsec-csp/#should-block-request — the element itself reports a violation, so a request that any policy matches is left to it
    fn speculation_allowed(
        &self,
        settings: &SpeculativeSettings,
        url: &Url,
        destination: net::csp::Destination,
        script: Option<net::csp::ScriptRequest<'_>>,
    ) -> bool {
        let world = self.world.borrow();
        let doc = world.doc();
        settings
            .csp
            .check_request(net::csp::RequestCheck {
                origin: &doc.origin,
                document_url: &doc.document_url,
                request_url: url,
                destination,
                script,
            })
            .is_empty()
    }

    // https://html.spec.whatwg.org/multipage/links.html#link-type-stylesheet
    fn speculative_stylesheet(
        &self,
        settings: &SpeculativeSettings,
        stylesheet: SpeculativeStylesheet,
    ) -> Option<QueuedDial> {
        let matches_media = stylesheet.media.as_deref().is_none_or(|media| {
            self.world
                .borrow()
                .main_document_mut()
                .is_some_and(|mut parsed| parsed.base_mut().media_matches(media))
        });
        if !matches_media {
            return None;
        }
        let url = self.speculative_url(settings, &stylesheet.href)?;
        let crossorigin = cors_setting(stylesheet.crossorigin.as_deref());
        if stylesheet.integrity.is_none()
            && self
                .subresource_bytes
                .get(&(url.clone(), crossorigin))
                .is_some()
        {
            return None;
        }
        let mut dial = self.speculative_resource(
            settings,
            &url,
            ::dom::request::RequestKind::Stylesheet,
            crossorigin,
            stylesheet.referrer_policy.as_deref(),
        )?;
        dial.req.integrity = stylesheet.integrity;
        Some(dial)
    }

    // https://html.spec.whatwg.org/multipage/images.html#updating-the-image-data
    fn speculative_image(
        &self,
        settings: &SpeculativeSettings,
        image: &SpeculativeImage,
    ) -> Option<QueuedDial> {
        let crossorigin = cors_setting(image.crossorigin.as_deref());
        let url = {
            let world = self.world.borrow();
            let parsed = world.main_document()?;
            let base = parsed.base();
            let url = base.select_image_source(
                image.src.as_deref(),
                image.srcset.as_deref(),
                |candidate| self.speculative_url(settings, candidate),
            )?;
            if base.holds_image(&layout::ImageKey {
                url: url.clone(),
                crossorigin,
                integrity: None,
                referrer_policy: requested_referrer_policy(image.referrer_policy.as_deref()),
            }) {
                return None;
            }
            url
        };
        let mut dial = self.speculative_resource(
            settings,
            &url,
            ::dom::request::RequestKind::Image,
            crossorigin,
            image.referrer_policy.as_deref(),
        )?;
        if image.srcset.is_some() || image.in_picture {
            dial.req.image_initiator = net::ImageInitiator::Imageset;
        }
        Some(dial)
    }

    fn speculative_resource(
        &self,
        settings: &SpeculativeSettings,
        url: &Url,
        kind: ::dom::request::RequestKind,
        crossorigin: Option<::dom::request::CorsSetting>,
        referrer_policy: Option<&str>,
    ) -> Option<QueuedDial> {
        let (policy, destination) =
            super::subresource_request(kind, crate::protocol::cross_origin(crossorigin));
        let destination = destination?;
        if !self.speculation_allowed(settings, url, destination, None) {
            return None;
        }
        let initiator = self.dial_initiator();
        let mut dial = QueuedDial::new(DialContext::Speculative, policy, url, &initiator);
        dial.req.referrer = crate::protocol::ReferrerRequest::Client {
            url: self.referrer_url(),
        };
        dial.req.referrer_policy = settings.resolved_referrer_policy(referrer_policy);
        dial.req.csp = Some(Box::new(crate::RedirectGate::new(
            settings.csp.clone(),
            &initiator,
            destination,
        )));
        Some(dial)
    }

    // https://html.spec.whatwg.org/multipage/scripting.html#prepare-the-script-element
    fn speculative_script(
        &self,
        settings: &SpeculativeSettings,
        script: SpeculativeScript,
    ) -> Option<QueuedDial> {
        let kind = crate::js::script_type(script.type_.as_deref(), script.language.as_deref())?;
        if script.nomodule && kind == crate::js::ScriptType::Classic {
            return None;
        }
        let url = self.speculative_url(settings, &script.src)?;
        let allowed = self.speculation_allowed(
            settings,
            &url,
            net::csp::Destination::Script,
            Some(net::csp::ScriptRequest {
                nonce: &script.nonce,
                parser_inserted: true,
                integrity: script.integrity.as_deref().unwrap_or_default(),
            }),
        );
        if !allowed {
            return None;
        }
        let crossorigin = cors_setting(script.crossorigin.as_deref());
        let referrer_policy = settings.resolved_referrer_policy(script.referrer_policy.as_deref());
        match kind {
            crate::js::ScriptType::Classic => Some(self.classic_script_dial(
                DialContext::Speculative,
                &url,
                ClassicScriptRequest {
                    crossorigin,
                    referrer_policy,
                    integrity: script.integrity,
                    csp: settings.csp.clone(),
                },
            )),
            crate::js::ScriptType::Module => {
                self.speculative_module(settings, &url, script.nonce, crossorigin, referrer_policy)
            }
            crate::js::ScriptType::ImportMap => None,
        }
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#fetch-a-module-script-tree
    fn speculative_module(
        &self,
        settings: &SpeculativeSettings,
        url: &Url,
        nonce: String,
        crossorigin: Option<::dom::request::CorsSetting>,
        referrer_policy: net::ReferrerPolicy,
    ) -> Option<QueuedDial> {
        let module_type = crate::js::modules::ModuleType::JavaScript;
        let key = crate::js::modules::ModuleKey::new(url.clone(), module_type);
        let world = self.world.borrow();
        if world.doc().state.module_map.get(&key).is_some() || self.module_fetches.is_fetching(&key)
        {
            return None;
        }
        let credentials =
            crate::protocol::cross_origin_credentials(crate::protocol::cross_origin(crossorigin));
        let mut inputs = crate::js::modules::module_fetch_inputs(&world, url.as_str());
        inputs.credentials = credentials;
        inputs.request_policy = crate::protocol::RequestPolicy::ModuleScript { credentials };
        inputs.referrer_policy = referrer_policy;
        inputs.csp = settings.csp.clone();
        inputs.nonce = nonce;
        let mut request = inputs.root_request(url, module_type);
        request.integrity = world.doc().import_map.integrity(url);
        Some(QueuedDial {
            context: DialContext::Speculative,
            req: request,
            started: self.monotonic_now(),
            ancestors: Vec::new(),
        })
    }
}
