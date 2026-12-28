use std::collections::HashSet;
use std::num::NonZeroUsize;
use std::time::{Duration, UNIX_EPOCH};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use browser::{
    BrowserHandle, Cookie, CookieDomain, CookieFilter, DirectCookie, FrameId, NetworkRequestId,
    SameSite, TabHandle, UserContextId,
};
use cdp_protocol::network as cdp;

use super::emulation::{UserAgentOverride, user_agent_override};
use crate::core::dispatch::{DispatchError, Outcome, Target, protocol_integer, reply};
use crate::core::session::PageSession;

impl PageSession {
    pub(super) async fn network(&self, command: cdp::Command) -> Outcome {
        match command {
            // https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-enable
            cdp::Command::Enable(params) => {
                let max_post_data_size = params
                    .max_post_data_size
                    .map(|size| {
                        usize::try_from(size)
                            .map_err(|_| DispatchError::InvalidParams("maxPostDataSize".to_owned()))
                    })
                    .transpose()?
                    .and_then(NonZeroUsize::new);
                {
                    let mut state = self.state();
                    state.subscribe()?;
                    state.network_enabled = true;
                    state.max_post_data_size = max_post_data_size;
                }
                self.update_network_subscription();
                reply::<cdp::EnableParams>(cdp::EnableResult {})
            }
            // https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-disable
            cdp::Command::Disable(_) => {
                {
                    let mut state = self.state();
                    state.network_enabled = false;
                    if !state.page_enabled() {
                        state.unsubscribe();
                    }
                }
                self.update_network_subscription();
                reply::<cdp::DisableParams>(cdp::DisableResult {})
            }
            cdp::Command::GetRequestPostData(params) => {
                reply::<cdp::GetRequestPostDataParams>(self.request_post_data(&params)?)
            }
            cdp::Command::GetResponseBody(params) => {
                reply::<cdp::GetResponseBodyParams>(self.response_body(&params)?)
            }
            cdp::Command::SetBlockedUrLs(params) => {
                self.set_blocked_urls(params)?;
                reply::<cdp::SetBlockedUrLsParams>(cdp::SetBlockedUrLsResult {})
            }
            command => {
                let target = Target::Page(self.tab.clone());
                execute(command, &self.connection.browser, &target).await
            }
        }
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-setBlockedURLs
    fn set_blocked_urls(&self, params: cdp::SetBlockedUrLsParams) -> Result<(), DispatchError> {
        if params.url_patterns.is_some() {
            return Err(DispatchError::Failed(
                "Network.setBlockedURLs urlPatterns is not supported by the CDP surface".to_owned(),
            ));
        }
        self.automation
            .set_blocked_urls(self.tab.id(), params.urls.unwrap_or_default());
        Ok(())
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-getRequestPostData
    fn request_post_data(
        &self,
        params: &cdp::GetRequestPostDataParams,
    ) -> Result<cdp::GetRequestPostDataResult, DispatchError> {
        let request = params
            .request_id
            .0
            .strip_prefix("net-")
            .and_then(|number| number.parse::<u64>().ok())
            .ok_or_else(|| {
                DispatchError::Failed("No resource with given id was found".to_owned())
            })?;
        let body = self
            .connection
            .browser
            .network_broker()
            .request_body_with_tab(NetworkRequestId::new(request))
            .filter(|(owner, body)| *owner == Some(self.tab.id()) && !body.is_empty())
            .map(|(_, body)| body)
            .ok_or_else(|| {
                DispatchError::Failed("No post data available for the request".to_owned())
            })?;
        Ok(match std::str::from_utf8(&body) {
            Ok(text) => cdp::GetRequestPostDataResult {
                post_data: text.to_owned(),
                base_64_encoded: false,
            },
            Err(_) => cdp::GetRequestPostDataResult {
                post_data: BASE64_STANDARD.encode(&body),
                base_64_encoded: true,
            },
        })
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-getResponseBody
    fn response_body(
        &self,
        params: &cdp::GetResponseBodyParams,
    ) -> Result<cdp::GetResponseBodyResult, DispatchError> {
        let not_found = || DispatchError::Failed("No resource with given identifier found".into());
        let request = match params.request_id.0.strip_prefix("net-") {
            Some(number) => number.parse::<u64>().ok().map(NetworkRequestId::new),
            None => self.state().document_bodies.request(&params.request_id.0),
        };
        let (owner, bytes) = request
            .and_then(|request| {
                self.connection
                    .browser
                    .network_broker()
                    .response_body_with_tab(request)
            })
            .ok_or_else(not_found)?;
        if owner != Some(self.tab.id()) {
            return Err(not_found());
        }
        Ok(cdp::GetResponseBodyResult {
            body: BASE64_STANDARD.encode(&bytes),
            base_64_encoded: true,
        })
    }
}

// https://chromedevtools.github.io/devtools-protocol/tot/Network/ — the commands that need no session state
pub(in crate::core::session) async fn execute(
    command: cdp::Command,
    browser: &BrowserHandle,
    target: &Target,
) -> Outcome {
    match command {
        // https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-clearBrowserCookies
        cdp::Command::ClearBrowserCookies(_) => {
            browser
                .clear_cookies(&target.user_context())
                .map_err(|error| DispatchError::Failed(error.to_string()))?;
            reply::<cdp::ClearBrowserCookiesParams>(cdp::ClearBrowserCookiesResult {})
        }
        // https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-clearBrowserCache
        cdp::Command::ClearBrowserCache(_) => {
            browser
                .clear_cache(&target.user_context())
                .map_err(|error| DispatchError::Failed(error.to_string()))?;
            reply::<cdp::ClearBrowserCacheParams>(cdp::ClearBrowserCacheResult {})
        }
        // https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-setCacheDisabled
        cdp::Command::SetCacheDisabled(params) => {
            browser
                .set_cache_disabled(&target.user_context(), params.cache_disabled)
                .map_err(|error| DispatchError::Failed(error.to_string()))?;
            reply::<cdp::SetCacheDisabledParams>(cdp::SetCacheDisabledResult {})
        }
        // https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-enable — the browser target loads nothing of its own
        cdp::Command::Enable(_) => reply::<cdp::EnableParams>(cdp::EnableResult {}),
        cdp::Command::Disable(_) => reply::<cdp::DisableParams>(cdp::DisableResult {}),
        cdp::Command::GetRequestPostData(_)
        | cdp::Command::GetResponseBody(_)
        | cdp::Command::SetBlockedUrLs(_) => Err(DispatchError::MethodNotFound),
        cdp::Command::SetExtraHttpHeaders(params) => {
            let tab = target.page()?;
            set_extra_http_headers(tab, params).await?;
            reply::<cdp::SetExtraHttpHeadersParams>(cdp::SetExtraHttpHeadersResult {})
        }
        cdp::Command::GetCookies(params) => {
            let tab = target.page()?;
            reply::<cdp::GetCookiesParams>(page_cookies(browser, tab, params).await?)
        }
        // https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-getAllCookies
        cdp::Command::GetAllCookies(_) => {
            let tab = target.page()?;
            reply::<cdp::GetAllCookiesParams>(all_cookies(browser, tab)?)
        }
        // https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-setCookie
        cdp::Command::SetCookie(params) => {
            let tab = target.page()?;
            reply::<cdp::SetCookieParams>(set_cookie(browser, tab, params).await?)
        }
        // https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-setCookies
        cdp::Command::SetCookies(params) => {
            let tab = target.page()?;
            let current_url = tab.document_url(FrameId::MAIN).await.ok();
            set_cookies(
                browser,
                tab.user_context(),
                &params.cookies,
                current_url.as_deref(),
            )?;
            reply::<cdp::SetCookiesParams>(cdp::SetCookiesResult {})
        }
        cdp::Command::DeleteCookies(params) => {
            let tab = target.page()?;
            delete_cookies(browser, tab.user_context(), &params)?;
            reply::<cdp::DeleteCookiesParams>(cdp::DeleteCookiesResult {})
        }
        // https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-setBypassServiceWorker — both settings follow normal fetch until service workers can intercept requests (#301).
        cdp::Command::SetBypassServiceWorker(_) => {
            target.page()?;
            reply::<cdp::SetBypassServiceWorkerParams>(cdp::SetBypassServiceWorkerResult {})
        }
        // https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-setUserAgentOverride
        cdp::Command::SetUserAgentOverride(params) => {
            let tab = target.page()?;
            user_agent_override(
                tab,
                UserAgentOverride {
                    user_agent: params.user_agent,
                    accept_language: params.accept_language,
                    platform: params.platform,
                    metadata: params.user_agent_metadata,
                },
            )
            .await?;
            reply::<cdp::SetUserAgentOverrideParams>(cdp::SetUserAgentOverrideResult {})
        }
    }
}

// https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-setExtraHTTPHeaders
async fn set_extra_http_headers(
    tab: &TabHandle,
    params: cdp::SetExtraHttpHeadersParams,
) -> Result<(), DispatchError> {
    let mut headers = Vec::with_capacity(params.headers.len());
    for (name, value) in params.headers {
        let serde_json::Value::String(text) = value else {
            return Err(DispatchError::InvalidParams("headers".to_owned()));
        };
        headers.push((name, text));
    }
    tab.set_extra_headers(headers)
        .await
        .map_err(|error| DispatchError::InvalidParams(error.to_string()))
}

// https://chromedevtools.github.io/devtools-protocol/tot/Network/#type-Cookie
pub(super) fn cookie_record(record: &Cookie) -> Result<cdp::Cookie, DispatchError> {
    let expires = record.expiry.map_or(-1.0, |expiry| {
        expiry
            .duration_since(UNIX_EPOCH)
            .map_or(0.0, |since| since.as_secs_f64())
    });
    let same_site = match record.same_site {
        SameSite::Strict => cdp::CookieSameSite::Strict,
        SameSite::Lax => cdp::CookieSameSite::Lax,
        SameSite::None | SameSite::Default => cdp::CookieSameSite::None,
    };
    let size = record.name.len().saturating_add(record.value.len());
    Ok(cdp::Cookie {
        name: record.name.clone(),
        value: record.value.clone(),
        domain: record.domain.host().to_owned(),
        path: record.path.clone(),
        expires,
        size: protocol_integer(size)?,
        http_only: record.http_only,
        secure: record.secure,
        session: record.expiry.is_none(),
        same_site: Some(same_site),
        priority: cdp::CookiePriority::Medium,
        source_scheme: if record.secure {
            cdp::CookieSourceScheme::Secure
        } else {
            cdp::CookieSourceScheme::NonSecure
        },
        source_port: if record.secure { 443 } else { 80 },
        partition_key: None,
        partition_key_opaque: None,
    })
}

// https://chromedevtools.github.io/devtools-protocol/tot/Network/#type-CookieParam
fn direct_cookie(
    param: &cdp::CookieParam,
    fallback_url: Option<&str>,
) -> Result<DirectCookie, DispatchError> {
    let url = param
        .url
        .as_deref()
        .or(fallback_url)
        .and_then(|url| url::Url::parse(url).ok());
    let domain = if let Some(domain) = &param.domain {
        CookieDomain::from_attribute(domain)
            .ok_or_else(|| DispatchError::InvalidParams("cookie domain".to_owned()))?
    } else if let Some(host) = url.as_ref().and_then(url::Url::host_str) {
        CookieDomain::HostOnly(host.to_ascii_lowercase())
    } else {
        return Err(DispatchError::InvalidParams(
            "cookie requires domain or url".to_owned(),
        ));
    };
    let path = param
        .path
        .clone()
        .or_else(|| url.as_ref().map(|url| url.path().to_owned()))
        .unwrap_or_else(|| "/".to_owned());
    let secure = param
        .secure
        .unwrap_or_else(|| url.as_ref().is_some_and(|url| url.scheme() == "https"));
    let same_site = match param.same_site {
        None => SameSite::Default,
        Some(cdp::CookieSameSite::Strict) => SameSite::Strict,
        Some(cdp::CookieSameSite::Lax) => SameSite::Lax,
        Some(cdp::CookieSameSite::None) => SameSite::None,
    };
    let expiry = param.expires.and_then(|expires| {
        if expires.0 < 0.0 || !expires.0.is_finite() {
            None
        } else {
            Duration::try_from_secs_f64(expires.0)
                .ok()
                .and_then(|since| UNIX_EPOCH.checked_add(since))
        }
    });
    Ok(DirectCookie {
        name: param.name.clone(),
        value: param.value.clone(),
        domain,
        path,
        secure,
        http_only: param.http_only.unwrap_or(false),
        same_site,
        expiry,
        partition_key: None,
    })
}

pub(super) fn set_cookies(
    browser: &BrowserHandle,
    user_context: &UserContextId,
    cookies: &[cdp::CookieParam],
    fallback_url: Option<&str>,
) -> Result<bool, DispatchError> {
    let mut all_stored = true;
    for param in cookies {
        let cookie = direct_cookie(param, fallback_url)?;
        let stored = browser
            .set_direct_cookie(user_context, &cookie)
            .map_err(|error| DispatchError::Failed(error.to_string()))?;
        all_stored &= stored;
    }
    Ok(all_stored)
}

// https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-deleteCookies
fn delete_cookies(
    browser: &BrowserHandle,
    user_context: &UserContextId,
    params: &cdp::DeleteCookiesParams,
) -> Result<(), DispatchError> {
    let url = params
        .url
        .as_deref()
        .and_then(|url| url::Url::parse(url).ok());
    let domain = params.domain.clone().or_else(|| {
        url.as_ref()
            .and_then(url::Url::host_str)
            .map(str::to_ascii_lowercase)
    });
    let filter = CookieFilter {
        name: Some(params.name.clone()),
        domain,
        path: params.path.clone(),
        ..CookieFilter::default()
    };
    browser
        .delete_cookies(user_context, &filter)
        .map_err(|error| DispatchError::Failed(error.to_string()))?;
    Ok(())
}

// https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-getCookies
async fn page_cookies(
    browser: &BrowserHandle,
    tab: &TabHandle,
    params: cdp::GetCookiesParams,
) -> Result<cdp::GetCookiesResult, DispatchError> {
    let urls = match params.urls {
        Some(urls) => urls,
        None => vec![tab.document_url(FrameId::MAIN).await.unwrap_or_default()],
    };
    let mut seen = HashSet::new();
    let mut cookies = Vec::new();
    for raw in urls {
        let Ok(url) = url::Url::parse(&raw) else {
            continue;
        };
        let Ok(records) = browser.cookie_records(tab.user_context(), &url) else {
            continue;
        };
        for record in records {
            let key = (
                record.name.clone(),
                record.domain.clone(),
                record.path.clone(),
            );
            if seen.insert(key) {
                cookies.push(cookie_record(&record)?);
            }
        }
    }
    Ok(cdp::GetCookiesResult { cookies })
}

// https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-getAllCookies
fn all_cookies(
    browser: &BrowserHandle,
    tab: &TabHandle,
) -> Result<cdp::GetAllCookiesResult, DispatchError> {
    let cookies = browser
        .all_cookie_records(tab.user_context())
        .map_err(|error| DispatchError::Failed(error.to_string()))?
        .iter()
        .map(cookie_record)
        .collect::<Result<Vec<_>, DispatchError>>()?;
    Ok(cdp::GetAllCookiesResult { cookies })
}

// https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-setCookie
async fn set_cookie(
    browser: &BrowserHandle,
    tab: &TabHandle,
    params: cdp::SetCookieParams,
) -> Result<cdp::SetCookieResult, DispatchError> {
    let cookie = cdp::CookieParam {
        name: params.name,
        value: params.value,
        url: params.url,
        domain: params.domain,
        path: params.path,
        secure: params.secure,
        http_only: params.http_only,
        same_site: params.same_site,
        expires: params.expires,
        priority: params.priority,
        source_scheme: params.source_scheme,
        source_port: params.source_port,
        partition_key: params.partition_key,
    };
    let current_url = tab.document_url(FrameId::MAIN).await.ok();
    let success = set_cookies(
        browser,
        tab.user_context(),
        &[cookie],
        current_url.as_deref(),
    )?;
    Ok(cdp::SetCookieResult { success })
}
