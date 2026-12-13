use browser::{BrowserHandle, FrameId, TabHandle, UserContextId};

use crate::core::dispatch::{DispatchError, open_url};

pub struct TargetEntry {
    pub id: String,
    pub target_type: &'static str,
    pub url: String,
    pub title: String,
}

async fn page_entry(tab: &TabHandle) -> TargetEntry {
    TargetEntry {
        id: tab.id().to_string(),
        target_type: "page",
        url: tab
            .document_url(FrameId::MAIN)
            .await
            .unwrap_or_else(|_| "about:blank".into()),
        title: tab.document_title(FrameId::MAIN).await.unwrap_or_default(),
    }
}

// https://chromedevtools.github.io/devtools-protocol/tot/Target/#method-createTarget
pub(crate) async fn create_page_target(
    browser: &BrowserHandle,
    user_context: &UserContextId,
    url: &str,
) -> Result<TabHandle, DispatchError> {
    let tab = browser
        .create_tab(user_context)
        .await
        .map_err(|error| DispatchError::Failed(error.to_string()))?;
    let open_result = if url.is_empty() || url == "about:blank" {
        tab.load_html("<!doctype html><title></title>")
            .await
            .map_err(|error| DispatchError::Failed(error.to_string()))
    } else {
        open_url(&tab, url).await.map(|_outcome| ())
    };
    if let Err(error) = open_result {
        let _result = browser.close_tab(tab.id()).await;
        return Err(error);
    }
    Ok(tab)
}

pub async fn page_targets(browser: &BrowserHandle) -> Vec<TargetEntry> {
    let mut targets = Vec::new();
    for id in browser.all_tabs().unwrap_or_default() {
        match browser.tab(id) {
            Ok(tab) => targets.push(page_entry(&tab).await),
            Err(_) => targets.push(TargetEntry {
                id: id.to_string(),
                target_type: "page",
                url: "about:blank".into(),
                title: String::new(),
            }),
        }
    }
    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/service_worker/service_worker_task_queue.cc — an extension worker is an inspector target of its own, named by its script URL
    for worker in browser.extension_service_workers() {
        targets.push(TargetEntry {
            id: format!("service-worker-{}", worker.worker),
            target_type: "service_worker",
            url: worker.script_url,
            title: worker.scope,
        });
    }
    targets
}
