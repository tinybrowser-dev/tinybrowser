use browser::{BrowserHandle, FrameId};

pub struct TargetEntry {
    pub id: String,
    pub target_type: &'static str,
    pub url: String,
    pub title: String,
}

pub async fn page_targets(browser: &BrowserHandle) -> Vec<TargetEntry> {
    let mut targets = Vec::new();
    for id in browser.all_tabs().unwrap_or_default() {
        let (url, title) = match browser.tab(id) {
            Ok(tab) => (
                tab.document_url(FrameId::MAIN)
                    .await
                    .unwrap_or_else(|_| "about:blank".into()),
                tab.document_title(FrameId::MAIN).await.unwrap_or_default(),
            ),
            Err(_) => ("about:blank".into(), String::new()),
        };
        targets.push(TargetEntry {
            id: id.to_string(),
            target_type: "page",
            url,
            title,
        });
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
