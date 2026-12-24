use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use browser::{
    AuthAction, AuthCredentials, InterceptDecision, InterceptPhase, InterceptResolveError,
    InterceptScope, NetworkRequestId, UrlPattern,
};
use cdp_protocol::fetch as cdp;

use crate::core::dispatch::{DispatchError, Outcome, reply};
use crate::core::session::PageSession;

impl PageSession {
    pub(super) fn fetch(&self, command: cdp::Command) -> Outcome {
        match command {
            cdp::Command::Enable(params) => {
                self.fetch_enable(params)?;
                reply::<cdp::EnableParams>(cdp::EnableResult {})
            }
            // https://chromedevtools.github.io/devtools-protocol/tot/Fetch/#method-disable
            cdp::Command::Disable(_) => {
                self.clear_fetch_intercepts();
                self.update_network_subscription();
                reply::<cdp::DisableParams>(cdp::DisableResult {})
            }
            cdp::Command::ContinueRequest(params) => {
                self.continue_request(params)?;
                reply::<cdp::ContinueRequestParams>(cdp::ContinueRequestResult {})
            }
            cdp::Command::ContinueResponse(params) => {
                self.continue_response(params)?;
                reply::<cdp::ContinueResponseParams>(cdp::ContinueResponseResult {})
            }
            cdp::Command::FulfillRequest(params) => {
                self.fulfill_request(params)?;
                reply::<cdp::FulfillRequestParams>(cdp::FulfillRequestResult {})
            }
            // https://chromedevtools.github.io/devtools-protocol/tot/Fetch/#method-failRequest
            cdp::Command::FailRequest(params) => {
                let (request_id, _) = self.paused_stage(&params.request_id)?;
                self.resolve(request_id, InterceptDecision::FailRequest)?;
                reply::<cdp::FailRequestParams>(cdp::FailRequestResult {})
            }
            cdp::Command::ContinueWithAuth(params) => {
                self.continue_with_auth(params)?;
                reply::<cdp::ContinueWithAuthParams>(cdp::ContinueWithAuthResult {})
            }
        }
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Fetch/#method-enable
    // https://source.chromium.org/chromium/chromium/src/+/main:content/browser/devtools/protocol/fetch_handler.cc — absent patterns mean one "*" pattern at the Request stage
    fn fetch_enable(&self, params: cdp::EnableParams) -> Result<(), DispatchError> {
        let handle_auth = params.handle_auth_requests.unwrap_or(false);
        let patterns = params.patterns.unwrap_or_else(|| {
            vec![cdp::RequestPattern {
                url_pattern: None,
                resource_type: None,
                request_stage: None,
            }]
        });
        if patterns.is_empty() && handle_auth {
            return Err(DispatchError::Failed(
                "Can't specify empty patterns with handleAuth set".to_owned(),
            ));
        }
        self.clear_fetch_intercepts();
        let ids = patterns
            .into_iter()
            .map(|pattern| {
                let stage = match pattern.request_stage {
                    None | Some(cdp::RequestStage::Request) => InterceptPhase::BeforeRequestSent,
                    Some(cdp::RequestStage::Response) => InterceptPhase::ResponseStarted,
                };
                let phases = if handle_auth {
                    vec![stage, InterceptPhase::AuthRequired]
                } else {
                    vec![stage]
                };
                self.automation.add_intercept(
                    phases,
                    InterceptScope::Tabs(vec![self.tab.id()]),
                    vec![UrlPattern::Wildcard(
                        pattern.url_pattern.unwrap_or_else(|| "*".to_owned()),
                    )],
                )
            })
            .collect();
        self.state().fetch_intercepts = ids;
        self.update_network_subscription();
        Ok(())
    }

    fn clear_fetch_intercepts(&self) {
        let ids = std::mem::take(&mut self.state().fetch_intercepts);
        for id in ids {
            if !self.automation.remove_intercept(id) {
                logging::warn!(target: "cdp", "Fetch intercept {id:?} was already removed");
            }
        }
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Fetch/#method-continueRequest
    fn continue_request(&self, params: cdp::ContinueRequestParams) -> Result<(), DispatchError> {
        let body = params
            .post_data
            .map(|encoded| {
                BASE64_STANDARD
                    .decode(encoded)
                    .map_err(|_| DispatchError::InvalidParams("postData".to_owned()))
            })
            .transpose()?;
        let (request_id, stage) = self.paused_stage(&params.request_id)?;
        let decision = match stage {
            PausedStage::Request => InterceptDecision::ContinueRequest {
                url: params.url,
                method: params.method,
                headers: params.headers.map(header_pairs),
                body,
                cookie_header: None,
            },
            // https://source.chromium.org/chromium/chromium/src/+/main:content/browser/devtools/devtools_url_loader_interceptor.cc — InnerContinueRequest resumes a paused response as is
            PausedStage::Response => InterceptDecision::ContinueResponse {
                status: None,
                reason_phrase: None,
                headers: None,
                cookies: None,
                credentials: None,
            },
        };
        self.resolve(request_id, decision)
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Fetch/#method-continueResponse
    fn continue_response(&self, params: cdp::ContinueResponseParams) -> Result<(), DispatchError> {
        let (request_id, _) = self.paused_stage(&params.request_id)?;
        self.resolve(
            request_id,
            InterceptDecision::ContinueResponse {
                status: params.response_code.map(status_code).transpose()?,
                reason_phrase: params.response_phrase,
                headers: params.response_headers.map(header_pairs),
                cookies: None,
                credentials: None,
            },
        )
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Fetch/#method-fulfillRequest
    fn fulfill_request(&self, params: cdp::FulfillRequestParams) -> Result<(), DispatchError> {
        let body = match params.body {
            Some(encoded) => BASE64_STANDARD
                .decode(encoded)
                .map_err(|_| DispatchError::InvalidParams("body".to_owned()))?,
            None => Vec::new(),
        };
        let (request_id, _) = self.paused_stage(&params.request_id)?;
        self.resolve(
            request_id,
            InterceptDecision::ProvideResponse {
                status: status_code(params.response_code)?,
                reason_phrase: params.response_phrase.unwrap_or_else(|| "OK".to_owned()),
                headers: header_pairs(params.response_headers.unwrap_or_default()),
                body,
            },
        )
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Fetch/#method-continueWithAuth
    fn continue_with_auth(&self, params: cdp::ContinueWithAuthParams) -> Result<(), DispatchError> {
        let (request_id, phase) = self.paused(&params.request_id)?;
        if phase != InterceptPhase::AuthRequired {
            return Err(DispatchError::Failed(
                "authChallengeResponse not expected.".to_owned(),
            ));
        }
        let response = params.auth_challenge_response;
        let action = match response.response {
            // https://source.chromium.org/chromium/chromium/src/+/main:content/browser/devtools/devtools_url_loader_interceptor.cc — Default hands the challenge to the embedder's login delegate, which a headless browser lacks, so it is cancelled
            cdp::AuthChallengeResponseResponse::Default
            | cdp::AuthChallengeResponseResponse::CancelAuth => AuthAction::Cancel,
            cdp::AuthChallengeResponseResponse::ProvideCredentials => {
                AuthAction::ProvideCredentials(AuthCredentials {
                    username: response.username.unwrap_or_default(),
                    password: response.password.unwrap_or_default(),
                })
            }
        };
        self.resolve(request_id, InterceptDecision::ContinueWithAuth(action))
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:content/browser/devtools/devtools_url_loader_interceptor.cc — InnerContinueRequest accepts only continueWithAuth while a request waits for credentials
    fn paused_stage(
        &self,
        request_id: &cdp::RequestId,
    ) -> Result<(NetworkRequestId, PausedStage), DispatchError> {
        let (request_id, phase) = self.paused(request_id)?;
        let stage = match phase {
            InterceptPhase::BeforeRequestSent => PausedStage::Request,
            InterceptPhase::ResponseStarted => PausedStage::Response,
            InterceptPhase::AuthRequired => {
                return Err(DispatchError::Failed(
                    "authChallengeResponse required.".to_owned(),
                ));
            }
        };
        Ok((request_id, stage))
    }

    fn paused(
        &self,
        request_id: &cdp::RequestId,
    ) -> Result<(NetworkRequestId, InterceptPhase), DispatchError> {
        let raw = request_id.0.as_str();
        let number = raw
            .strip_prefix("net-")
            .unwrap_or(raw)
            .parse::<u64>()
            .map_err(|_| DispatchError::InvalidParams("requestId".to_owned()))?;
        let request_id = NetworkRequestId::new(number);
        let phase = self
            .automation
            .pending_intercept_phase(request_id)
            .map_err(resolve_error)?;
        Ok((request_id, phase))
    }

    fn resolve(
        &self,
        request_id: NetworkRequestId,
        decision: InterceptDecision,
    ) -> Result<(), DispatchError> {
        self.automation
            .resolve_intercept(request_id, decision)
            .map_err(resolve_error)
    }
}

enum PausedStage {
    Request,
    Response,
}

// https://source.chromium.org/chromium/chromium/src/+/main:content/browser/devtools/devtools_url_loader_interceptor.cc
fn resolve_error(error: InterceptResolveError) -> DispatchError {
    match error {
        InterceptResolveError::NotFound | InterceptResolveError::NotOwned => {
            DispatchError::Failed("Invalid InterceptionId.".to_owned())
        }
        InterceptResolveError::WrongPhase => {
            DispatchError::Failed("Invalid state for continueInterceptedRequest".to_owned())
        }
    }
}

fn header_pairs(headers: Vec<cdp::HeaderEntry>) -> Vec<(String, String)> {
    headers
        .into_iter()
        .map(|header| (header.name, header.value))
        .collect()
}

fn status_code(code: i64) -> Result<u16, DispatchError> {
    u16::try_from(code).map_err(|_| DispatchError::InvalidParams("responseCode".to_owned()))
}
