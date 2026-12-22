use renderer::{DialFailure, DialOutcome, FrameId};
use url::Url;

use super::DialTask;
use crate::actor::{PageNavigation, TabId};
use crate::browser::BrowserServices;
use crate::download;
use crate::network::{DialSource, DownloadResponse, NavigationResponse};
use crate::site::Site;

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#populating-a-session-history-entry — the browser settles every response to a navigation a page started; the renderer only installs the document it is given.
pub(super) struct NavigationTask {
    dial: DialTask,
    browser: BrowserServices,
    site: Site,
    tab: TabId,
    frame: FrameId,
    document_id: Option<String>,
}

impl NavigationTask {
    pub(super) fn new(
        dial: DialTask,
        browser: BrowserServices,
        site: Site,
        tab: TabId,
        frame: FrameId,
    ) -> Self {
        let document_id = dial.tabs.main_document_id(tab);
        Self {
            dial,
            browser,
            site,
            tab,
            frame,
            document_id,
        }
    }

    pub(super) async fn run(mut self) -> Result<DialOutcome, DialFailure> {
        let result = self.fetch().await;
        if self.dial.is_stopped() {
            if let Ok(response) = result {
                response.abort("net::ERR_ABORTED");
            }
            return Err(DialFailure::Cancelled);
        }
        if self.frame == FrameId::MAIN {
            self.settle_main(result).await
        } else {
            self.settle_child(result?).await
        }
    }

    async fn fetch(&mut self) -> Result<NavigationResponse, DialFailure> {
        let result = self.exchange().await;
        // https://www.rfc-editor.org/rfc/rfc9110#section-15.5.20
        if self.dial.request.method.is_idempotent()
            && matches!(&result, Ok(response) if response.outcome.status == 421)
        {
            return self.exchange().await;
        }
        result
    }

    async fn exchange(&mut self) -> Result<NavigationResponse, DialFailure> {
        let top_frame = self.dial.top_frame();
        let DialTask {
            network,
            request,
            initiator,
            initiator_space,
            assignment,
            kill,
            cancel,
            ..
        } = &mut self.dial;
        let source = DialSource {
            initiator: dial::Initiator {
                origin: initiator,
                space: *initiator_space,
            },
            owner: *assignment,
            top_frame: top_frame.as_ref(),
        };
        // https://fetch.spec.whatwg.org/#fetch-controller-abort — poll the dial first so a request aborted as it starts still begins and reports its abort
        tokio::select! {
            biased;
            result = Box::pin(network.dial_page_navigation(request, source)) => result,
            _ = kill.changed() => Err(DialFailure::Cancelled),
            _ = cancel.changed() => Err(DialFailure::Cancelled),
        }
    }

    async fn read(&mut self, response: NavigationResponse) -> Result<DialOutcome, DialFailure> {
        tokio::select! {
            biased;
            result = Box::pin(response.read()) => result,
            _ = self.dial.kill.changed() => Err(DialFailure::Cancelled),
            _ = self.dial.cancel.changed() => Err(DialFailure::Cancelled),
        }
    }

    // https://chromium.googlesource.com/chromium/src/+/main/docs/process_model_and_site_isolation.md#process-locks — a page's renderer installs only documents of its own site; the tab settles every other response.
    async fn settle_main(
        mut self,
        result: Result<NavigationResponse, DialFailure>,
    ) -> Result<DialOutcome, DialFailure> {
        let response = match result {
            Ok(response) if renderer_installs(&self.site, &response.outcome) => response,
            result => {
                self.settle_in_tab(result);
                return Err(DialFailure::Cancelled);
            }
        };
        let outcome = match self.read(response).await {
            Ok(outcome) => outcome,
            Err(failure) => {
                if !self.dial.is_stopped() {
                    self.settle_in_tab(Err(failure));
                }
                return Err(DialFailure::Cancelled);
            }
        };
        self.dial
            .tabs
            .commit_main_document(
                self.tab,
                &outcome.final_url,
                crate::frames::MainSpace::Set(outcome.address_space),
                Some(self.dial.assignment),
            )
            .map_err(|_| DialFailure::Cancelled)?;
        self.record_document(&outcome, dnr::ResourceType::MainFrame);
        Ok(outcome)
    }

    fn settle_in_tab(&self, result: Result<NavigationResponse, DialFailure>) {
        let Ok(tab) = self.browser.tab(self.tab) else {
            return;
        };
        let navigation = PageNavigation {
            document_id: self.document_id.clone(),
            url: self.dial.request.url.clone(),
            initiator: self.dial.initiator.clone(),
            result,
        };
        let pending = tab.begin_pending_navigation();
        rt::spawn(async move {
            let _pending = pending;
            if let Err(error) = tab.settle_page_navigation(navigation).await {
                logging::debug!(target: "browser::link", "page navigation was not settled: {error}");
            }
        });
    }

    async fn settle_child(
        mut self,
        response: NavigationResponse,
    ) -> Result<DialOutcome, DialFailure> {
        let head = &response.outcome;
        // https://html.spec.whatwg.org/multipage/document-lifecycle.html#check-a-navigation-response's-adherence-to-x-frame-options
        let ancestors = self.dial.tabs.ancestor_origins(self.tab, self.frame);
        if frame_blocked_by_headers(&head.headers, &head.final_url, &ancestors) {
            response.abort("net::ERR_BLOCKED_BY_RESPONSE");
            self.dial.network.dnr_forget_frame(self.frame);
            return Err(DialFailure::Cancelled);
        }
        if download::is_attachment(&head.headers) {
            Box::pin(self.download(response)).await;
            return Err(DialFailure::Cancelled);
        }
        let keeps_document = keeps_document(head.status);
        let outcome = self.read(response).await?;
        if keeps_document {
            return Err(DialFailure::Cancelled);
        }
        // https://w3c.github.io/webappsec-csp/#sandbox
        // https://wicg.github.io/private-network-access/#integration-with-html
        self.dial
            .tabs
            .commit_child_frame(
                self.tab,
                self.frame,
                &outcome.final_url,
                renderer::SandboxFlags::from_csp_headers(&outcome.headers),
                outcome.address_space,
            )
            .map_err(|_| DialFailure::Cancelled)?;
        if let Some(assignment) = self.dial.registry.resolve(self.dial.assignment) {
            assignment.refresh_grants(&self.dial.tabs);
        }
        self.record_document(&outcome, dnr::ResourceType::SubFrame);
        Ok(outcome)
    }

    // https://html.spec.whatwg.org/multipage/links.html#handle-as-a-download
    async fn download(&self, response: NavigationResponse) {
        // https://html.spec.whatwg.org/multipage/browsers.html#sandboxed-downloads-browsing-context-flag
        let allowed = self
            .dial
            .tabs
            .frame_sandbox(self.tab, self.frame)
            .is_some_and(|sandbox| !sandbox.contains(net::SandboxFlag::Downloads));
        let (true, Ok(tab)) = (allowed, self.browser.tab(self.tab)) else {
            response.abort("net::ERR_ABORTED");
            return;
        };
        let frame = self.frame;
        let response = DownloadResponse::from_navigation(response).await;
        rt::spawn(async move {
            if let Err(error) = tab.download_frame_navigation(frame, response).await {
                logging::debug!(target: "browser::link", "frame download did not start: {error}");
            }
        });
    }

    // https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#rule-evaluation
    fn record_document(&self, outcome: &DialOutcome, resource_type: dnr::ResourceType) {
        let request = self.dial.network.dnr_request(
            outcome.final_url.clone(),
            &outcome.final_method,
            resource_type,
            crate::network::origin_url(&self.dial.initiator).as_ref(),
            self.dial.top_frame().as_ref(),
            Some(self.frame),
        );
        self.dial.network.dnr_record_document(
            self.frame,
            self.dial.tabs.parent_of(self.tab, self.frame),
            dnr::DocumentKind::Committed,
            &request,
            &outcome.headers,
        );
    }
}

fn renderer_installs(site: &Site, outcome: &DialOutcome) -> bool {
    site.allows_url(&outcome.final_url)
        && !keeps_document(outcome.status)
        && !download::is_attachment(&outcome.headers)
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#populating-a-session-history-entry
fn keeps_document(status: u16) -> bool {
    matches!(status, 204 | 205)
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#check-a-navigation-response's-adherence-to-x-frame-options
// https://w3c.github.io/webappsec-csp/#directive-frame-ancestors
fn frame_blocked_by_headers(
    headers: &[(String, String)],
    url: &Url,
    ancestors: &[url::Origin],
) -> bool {
    let target_origin = web_origin::from_url(url);
    let mut has_frame_ancestors = false;
    for (name, value) in headers {
        if !name.eq_ignore_ascii_case("content-security-policy") {
            continue;
        }
        for policy in value.split(',') {
            for directive in policy.split(';') {
                let mut tokens = directive.split_ascii_whitespace();
                let Some(directive_name) = tokens.next() else {
                    continue;
                };
                if !directive_name.eq_ignore_ascii_case("frame-ancestors") {
                    continue;
                }
                let sources: Vec<&str> = tokens.collect();
                has_frame_ancestors = true;
                if ancestors.iter().any(|ancestor| {
                    !sources
                        .iter()
                        .any(|source| ancestor_matches_source(ancestor, &target_origin, source))
                }) {
                    return true;
                }
            }
        }
    }
    if has_frame_ancestors {
        return false;
    }
    for (name, value) in headers {
        if !name.eq_ignore_ascii_case("x-frame-options") {
            continue;
        }
        let trimmed = value.trim();
        if trimmed.eq_ignore_ascii_case("deny") {
            return true;
        }
        if trimmed.eq_ignore_ascii_case("sameorigin")
            && ancestors.iter().any(|ancestor| ancestor != &target_origin)
        {
            return true;
        }
    }
    false
}

fn ancestor_matches_source(
    ancestor: &url::Origin,
    target_origin: &url::Origin,
    source: &str,
) -> bool {
    if source.eq_ignore_ascii_case("'none'") {
        return false;
    }
    if source.eq_ignore_ascii_case("'self'") {
        return ancestor == target_origin;
    }
    let url::Origin::Tuple(scheme, host, port) = ancestor else {
        return false;
    };
    if source == "*" {
        return matches!(scheme.as_str(), "http" | "https");
    }
    if let Some(required_scheme) = source.strip_suffix(':') {
        return scheme.eq_ignore_ascii_case(required_scheme);
    }
    let (required_scheme, rest) = match source.split_once("://") {
        Some((s, r)) => (Some(s), r),
        None => (None, source),
    };
    if let Some(required) = required_scheme {
        if !scheme.eq_ignore_ascii_case(required) {
            return false;
        }
    } else if let url::Origin::Tuple(target_scheme, _, _) = target_origin {
        let scheme_ok = scheme == target_scheme || (target_scheme == "http" && scheme == "https");
        if !scheme_ok {
            return false;
        }
    } else {
        return false;
    }
    let authority = rest.split('/').next().unwrap_or(rest);
    let (host_pattern, required_port) = match authority.rsplit_once(':') {
        Some((h, p)) if !h.contains(']') => (h, Some(p)),
        _ => (authority, None),
    };
    if let Some(req_port) = required_port {
        if req_port != "*" && req_port.parse::<u16>().ok() != Some(*port) {
            return false;
        }
    } else {
        let default_port = match scheme.as_str() {
            "http" => Some(80u16),
            "https" => Some(443u16),
            _ => None,
        };
        if default_port != Some(*port) {
            return false;
        }
    }
    let host_str = host.to_string();
    if let Some(suffix) = host_pattern.strip_prefix("*.") {
        let suffix = suffix.to_ascii_lowercase();
        let host_lower = host_str.to_ascii_lowercase();
        host_lower.ends_with(&format!(".{suffix}"))
    } else {
        host_str.eq_ignore_ascii_case(host_pattern)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#populating-a-session-history-entry
    // https://chromium.googlesource.com/chromium/src/+/main/docs/process_model_and_site_isolation.md#process-locks
    #[test]
    fn a_renderer_installs_only_documents_of_its_own_site() {
        let site =
            Site::for_url(&Url::parse("https://public.example/").expect("url")).expect("site");
        let installs = |url: &str, status: u16, headers: &[(&str, &str)]| {
            let outcome = DialOutcome {
                status,
                status_text: String::new(),
                final_url: Url::parse(url).expect("url"),
                final_method: net::Method::GET,
                content_type: None,
                headers: headers
                    .iter()
                    .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
                    .collect(),
                body: renderer::ResponseBody::Bytes(Vec::new()),
                response_type: net::cors::ResponseType::Basic,
                crossed_origin: false,
                redirect_count: 0,
                cookies_stored: false,
                referrer: None,
                address_space: net::AddressSpace::Public,
                upgraded_redirect: None,
            };
            renderer_installs(&site, &outcome)
        };
        let attachment = [("Content-Disposition", "attachment")];
        assert!(installs("https://public.example/", 200, &[]));
        assert!(installs("https://sub.public.example/", 404, &[]));
        assert!(!installs("http://127.0.0.1:8080/secret", 200, &[]));
        assert!(!installs("https://public.example/", 204, &[]));
        assert!(!installs("https://public.example/", 205, &[]));
        assert!(!installs("https://public.example/", 200, &attachment));
        assert!(!installs("https://public.example/", 404, &attachment));
    }

    // https://w3c.github.io/webappsec-csp/#directive-frame-ancestors
    // https://html.spec.whatwg.org/multipage/document-lifecycle.html#the-x-frame-options-header
    #[test]
    fn frame_ancestors_and_xfo_enforce_exact_ancestor_chain() {
        let target = url::Url::parse("https://app.example.test/embed").expect("target");
        let same_origin = target.origin();
        let same_site_other = url::Url::parse("https://other.example.test/")
            .expect("url")
            .origin();
        let partner = url::Url::parse("https://partner.test/")
            .expect("url")
            .origin();
        let sub_partner = url::Url::parse("https://sub.partner.test/")
            .expect("url")
            .origin();
        let evil = url::Url::parse("https://evilpartner.test/")
            .expect("url")
            .origin();

        let csp_self = vec![(
            "content-security-policy".to_owned(),
            "frame-ancestors 'self'".to_owned(),
        )];
        assert!(!frame_blocked_by_headers(
            &csp_self,
            &target,
            std::slice::from_ref(&same_origin),
        ));
        assert!(frame_blocked_by_headers(
            &csp_self,
            &target,
            std::slice::from_ref(&same_site_other),
        ));

        let csp_allow = vec![(
            "content-security-policy".to_owned(),
            "frame-ancestors https://partner.test *.partner.test".to_owned(),
        )];
        assert!(!frame_blocked_by_headers(
            &csp_allow,
            &target,
            &[partner, sub_partner],
        ));
        assert!(frame_blocked_by_headers(
            &csp_allow,
            &target,
            std::slice::from_ref(&evil),
        ));

        let permissive_fa_overrides_xfo = vec![
            (
                "content-security-policy".to_owned(),
                "frame-ancestors 'self'".to_owned(),
            ),
            ("x-frame-options".to_owned(), "DENY".to_owned()),
        ];
        assert!(!frame_blocked_by_headers(
            &permissive_fa_overrides_xfo,
            &target,
            std::slice::from_ref(&same_origin),
        ));

        let xfo_sameorigin = vec![("x-frame-options".to_owned(), "SAMEORIGIN".to_owned())];
        assert!(!frame_blocked_by_headers(
            &xfo_sameorigin,
            &target,
            std::slice::from_ref(&same_origin),
        ));
        assert!(frame_blocked_by_headers(
            &xfo_sameorigin,
            &target,
            &[same_origin, evil],
        ));
        assert!(frame_blocked_by_headers(
            &xfo_sameorigin,
            &target,
            &[same_site_other],
        ));

        let schemeless = vec![(
            "content-security-policy".to_owned(),
            "frame-ancestors partner.test".to_owned(),
        )];
        let http_partner = url::Url::parse("http://partner.test/")
            .expect("url")
            .origin();
        let alt_port_partner = url::Url::parse("https://partner.test:8443/")
            .expect("url")
            .origin();
        assert!(frame_blocked_by_headers(
            &schemeless,
            &target,
            std::slice::from_ref(&http_partner),
        ));
        assert!(frame_blocked_by_headers(
            &schemeless,
            &target,
            std::slice::from_ref(&alt_port_partner),
        ));
        let http_target = url::Url::parse("http://app.example.test/embed").expect("target");
        let secure_partner = url::Url::parse("https://partner.test/")
            .expect("url")
            .origin();
        assert!(!frame_blocked_by_headers(
            &schemeless,
            &http_target,
            &[http_partner, secure_partner],
        ));
    }

    // https://w3c.github.io/webappsec-csp/#directive-frame-ancestors
    #[test]
    fn empty_frame_ancestors_blocks_embedding() {
        let target = url::Url::parse("https://app.example.test/embed").expect("target");
        let same_origin = target.origin();
        let empty = vec![(
            "content-security-policy".to_owned(),
            "frame-ancestors".to_owned(),
        )];
        assert!(frame_blocked_by_headers(
            &empty,
            &target,
            std::slice::from_ref(&same_origin),
        ));
    }
}
