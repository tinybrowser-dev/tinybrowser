use std::collections::BTreeSet;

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
            return self.settle_main(result);
        }
        let settled = match result {
            Ok(response) => self.settle_child(response).await,
            Err(failure) => Err(failure),
        };
        if let Err(failure) = settled
            && failure != DialFailure::Cancelled
        {
            self.commit_child_error()?;
        }
        settled
    }

    // https://html.spec.whatwg.org/multipage/document-lifecycle.html#navigate-html
    fn deliver(&self, response: NavigationResponse) -> Result<DialOutcome, DialFailure> {
        let outcome = Ok(response.into_stream(
            &self.dial.network,
            self.dial.assignment,
            self.dial.request.policy.kind(),
        ));
        if self.dial.registry.resolve(self.dial.assignment).is_none() {
            self.dial.cancel_streamed(&outcome);
        }
        outcome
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
            () = kill.triggered() => Err(DialFailure::Cancelled),
            _ = cancel.changed() => Err(DialFailure::Cancelled),
        }
    }

    async fn read(&mut self, response: NavigationResponse) -> Result<DialOutcome, DialFailure> {
        tokio::select! {
            biased;
            result = Box::pin(response.read()) => result,
            () = self.dial.kill.triggered() => Err(DialFailure::Cancelled),
            _ = self.dial.cancel.changed() => Err(DialFailure::Cancelled),
        }
    }

    // https://chromium.googlesource.com/chromium/src/+/main/docs/process_model_and_site_isolation.md#process-locks — a page's renderer installs only documents of its own site; the tab settles every other response.
    fn settle_main(
        &self,
        result: Result<NavigationResponse, DialFailure>,
    ) -> Result<DialOutcome, DialFailure> {
        let response = match result {
            Ok(response) if renderer_installs(&self.site, &response.outcome) => response,
            result => {
                self.settle_in_tab(result);
                return Err(DialFailure::Cancelled);
            }
        };
        let head = &response.outcome;
        let committed = self.dial.tabs.commit_main_document(
            self.tab,
            &head.final_url,
            crate::frames::MainSpace::Set(head.address_space),
            Some(self.dial.assignment),
        );
        if committed.is_err() {
            response.abort("net::ERR_ABORTED");
            return Err(DialFailure::Cancelled);
        }
        self.record_document(head, dnr::ResourceType::MainFrame);
        self.deliver(response)
    }

    fn settle_in_tab(&self, result: Result<NavigationResponse, DialFailure>) {
        let Ok(tab) = self.browser.tab(self.tab) else {
            return;
        };
        let navigation = PageNavigation {
            document_id: self.document_id.clone(),
            url: self.dial.request.url.clone(),
            payload: renderer::NavigationPayload {
                method: self.dial.request.method.clone(),
                body: self.dial.request.body.clone(),
                content_type: self.dial.request.content_type.clone(),
            },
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

    fn commit_child_error(&self) -> Result<(), DialFailure> {
        self.dial
            .tabs
            .commit_child_error(self.tab, self.frame, &self.dial.request.url)
            .map_err(|_| DialFailure::Cancelled)?;
        if let Some(assignment) = self.dial.registry.resolve(self.dial.assignment) {
            assignment.refresh_grants(&self.dial.tabs);
        }
        Ok(())
    }

    async fn settle_child(
        &mut self,
        response: NavigationResponse,
    ) -> Result<DialOutcome, DialFailure> {
        let head = &response.outcome;
        // https://html.spec.whatwg.org/multipage/document-lifecycle.html#check-a-navigation-response's-adherence-to-x-frame-options
        let ancestors = self.dial.tabs.ancestor_origins(self.tab, self.frame);
        if frame_blocked_by_headers(&head.headers, &head.final_url, &ancestors) {
            response.abort("net::ERR_BLOCKED_BY_RESPONSE");
            self.dial.network.dnr_forget_frame(self.frame);
            return Err(DialFailure::Blocked);
        }
        if download::is_attachment(&head.headers) {
            Box::pin(self.download(response)).await;
            return Err(DialFailure::Cancelled);
        }
        if keeps_document(head.status) {
            self.read(response).await?;
            return Err(DialFailure::Cancelled);
        }
        // https://w3c.github.io/webappsec-csp/#sandbox
        // https://wicg.github.io/private-network-access/#integration-with-html
        let committed = self.dial.tabs.commit_child_frame(
            self.tab,
            self.frame,
            &head.final_url,
            renderer::SandboxFlags::from_csp_headers(&head.headers),
            head.address_space,
        );
        if committed.is_err() {
            response.abort("net::ERR_ABORTED");
            return Err(DialFailure::Cancelled);
        }
        if let Some(assignment) = self.dial.registry.resolve(self.dial.assignment) {
            assignment.refresh_grants(&self.dial.tabs);
        }
        self.record_document(head, dnr::ResourceType::SubFrame);
        self.deliver(response)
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

// https://html.spec.whatwg.org/multipage/document-lifecycle.html#check-a-navigation-response's-adherence-to-x-frame-options
// https://w3c.github.io/webappsec-csp/#frame-ancestors-navigation-response
fn frame_blocked_by_headers(
    headers: &[(String, String)],
    url: &Url,
    ancestors: &[url::Origin],
) -> bool {
    let policy = net::csp::List::from_headers(net::csp::CspHeaders {
        enforce: net::combined_header_in(headers, "content-security-policy").as_deref(),
        report_only: None,
    });
    if let Some(allowed) = policy.enforced_frame_ancestors_allow(url, ancestors) {
        return !allowed;
    }
    let Some(values) = net::get_decode_split_decoded(headers, "x-frame-options") else {
        return false;
    };
    let options: BTreeSet<String> = values
        .into_iter()
        .map(|value| value.to_ascii_lowercase())
        .collect();
    let mut options = options.iter().map(String::as_str);
    match (options.next(), options.next()) {
        (Some("deny"), None) => true,
        (Some("sameorigin"), None) => {
            let origin = web_origin::from_url(url);
            ancestors.iter().any(|ancestor| *ancestor != origin)
        }
        (None | Some(_), None) => false,
        (first, second) => first
            .into_iter()
            .chain(second)
            .chain(options)
            .any(|value| matches!(value, "deny" | "allowall" | "sameorigin")),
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

    // https://html.spec.whatwg.org/multipage/document-lifecycle.html#check-a-navigation-response's-adherence-to-x-frame-options
    #[test]
    fn x_frame_options_is_checked_as_a_set_of_values() {
        let target = url::Url::parse("https://app.example.test/embed").expect("target");
        let blocked = |values: &[&str], ancestor: &str| {
            let headers: Vec<_> = values
                .iter()
                .map(|value| ("X-Frame-Options".to_owned(), (*value).to_owned()))
                .collect();
            let ancestor = url::Url::parse(ancestor).expect("ancestor").origin();
            frame_blocked_by_headers(&headers, &target, &[ancestor])
        };
        let same = "https://app.example.test/";
        let cross = "https://other.test/";
        assert!(blocked(&["SAMEORIGIN, DENY"], same));
        assert!(blocked(&["SAMEORIGIN", "DENY"], same));
        assert!(blocked(&["INVALID", "SAMEORIGIN"], same));
        assert!(blocked(&["ALLOWALL, INVALID"], same));
        assert!(!blocked(&["SAMEORIGIN, sameorigin"], same));
        assert!(blocked(&["SAMEORIGIN, sameorigin"], cross));
        assert!(blocked(&["deny,DENY"], same));
        assert!(!blocked(&["INVALID", "other"], cross));
        assert!(!blocked(&["ALLOWALL"], cross));
        assert!(!blocked(&["\"DENY\""], cross));
        assert!(!blocked(&[], cross));
    }

    // https://html.spec.whatwg.org/multipage/document-lifecycle.html#check-a-navigation-response's-adherence-to-x-frame-options — only an enforced frame-ancestors directive replaces X-Frame-Options
    #[test]
    fn a_report_only_frame_ancestors_does_not_replace_x_frame_options() {
        let target = url::Url::parse("https://app.example.test/embed").expect("target");
        let headers = vec![
            (
                "content-security-policy-report-only".to_owned(),
                "frame-ancestors *".to_owned(),
            ),
            ("x-frame-options".to_owned(), "DENY".to_owned()),
        ];
        assert!(frame_blocked_by_headers(
            &headers,
            &target,
            &[target.origin()],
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
