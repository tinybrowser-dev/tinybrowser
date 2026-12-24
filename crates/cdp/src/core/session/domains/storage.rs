use browser::{BrowserHandle, DomReply, DomRequest, TabHandle};
use cdp_protocol::storage as cdp;

use super::network::{cookie_record, set_cookies};
use crate::core::dispatch::{DispatchError, Outcome, Target, dom_request, reply};
use crate::core::session::resolve_user_context;

pub(in crate::core::session) async fn execute(
    command: cdp::Command,
    browser: &BrowserHandle,
    target: &Target,
) -> Outcome {
    let fallback = target.user_context();
    match command {
        cdp::Command::GetStorageKey(_) => {
            let tab = target.page()?;
            reply::<cdp::GetStorageKeyParams>(storage_key(tab).await?)
        }
        // https://chromedevtools.github.io/devtools-protocol/tot/Storage/#method-getCookies
        cdp::Command::GetCookies(params) => {
            let user_context = resolve_user_context(
                browser,
                params.browser_context_id.as_ref().map(|id| id.0.as_str()),
                &fallback,
            )?;
            let cookies = browser
                .all_cookie_records(&user_context)
                .map_err(|error| DispatchError::Failed(error.to_string()))?
                .iter()
                .map(cookie_record)
                .collect::<Result<Vec<_>, DispatchError>>()?;
            reply::<cdp::GetCookiesParams>(cdp::GetCookiesResult { cookies })
        }
        // https://chromedevtools.github.io/devtools-protocol/tot/Storage/#method-setCookies
        cdp::Command::SetCookies(params) => {
            let user_context = resolve_user_context(
                browser,
                params.browser_context_id.as_ref().map(|id| id.0.as_str()),
                &fallback,
            )?;
            set_cookies(browser, &user_context, &params.cookies, None)?;
            reply::<cdp::SetCookiesParams>(cdp::SetCookiesResult {})
        }
        // https://chromedevtools.github.io/devtools-protocol/tot/Storage/#method-clearCookies
        cdp::Command::ClearCookies(params) => {
            let user_context = resolve_user_context(
                browser,
                params.browser_context_id.as_ref().map(|id| id.0.as_str()),
                &fallback,
            )?;
            browser
                .clear_cookies(&user_context)
                .map_err(|error| DispatchError::Failed(error.to_string()))?;
            reply::<cdp::ClearCookiesParams>(cdp::ClearCookiesResult {})
        }
    }
}

// https://chromedevtools.github.io/devtools-protocol/tot/Storage/#method-getStorageKey
async fn storage_key(tab: &TabHandle) -> Result<cdp::GetStorageKeyResult, DispatchError> {
    let reply = dom_request(tab, DomRequest::GetStorageKey).await?;
    let DomReply::StorageKey { key } = reply else {
        return Err(DispatchError::BadHelperReply("Storage.getStorageKey"));
    };
    Ok(cdp::GetStorageKeyResult {
        storage_key: cdp::SerializedStorageKey(key),
    })
}
