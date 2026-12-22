use browser::{NewTabOptions, TabId, TabPlacement, UserContextId};
use cdp_protocol::browser::BrowserContextId;
use cdp_protocol::target as cdp;

use crate::core::dispatch::{
    DispatchError, DispatchResult, Request, Target, reply, target_id, target_info,
};
use crate::core::session::{Session, cdp_context_id, user_context_from_cdp};
use crate::core::targets::create_page_target;

impl Session {
    pub(super) async fn target(
        &mut self,
        command: cdp::Command,
        target: &Target,
        request: Request<'_>,
    ) -> Result<DispatchResult, DispatchError> {
        match command {
            cdp::Command::SetAutoAttach(params) => {
                // https://chromedevtools.github.io/devtools-protocol/tot/Target/#method-setAutoAttach — a page has no child targets to attach
                if let Target::Browser = target {
                    self.set_auto_attach(&params, request.session);
                }
                reply::<cdp::SetAutoAttachParams>(cdp::SetAutoAttachResult {})
            }
            cdp::Command::SetDiscoverTargets(params) => {
                self.set_discover_targets(&params, request.session);
                reply::<cdp::SetDiscoverTargetsParams>(cdp::SetDiscoverTargetsResult {})
            }
            cdp::Command::GetTargetInfo(params) => {
                reply::<cdp::GetTargetInfoParams>(self.target_info_for(target, params)?)
            }
            cdp::Command::GetTargets(_) => reply::<cdp::GetTargetsParams>(self.target_list()?),
            cdp::Command::CreateTarget(params) => {
                reply::<cdp::CreateTargetParams>(self.create_target(params, request.session).await?)
            }
            // https://chromedevtools.github.io/devtools-protocol/tot/Target/#method-closeTarget
            cdp::Command::CloseTarget(params) => {
                let id = target_id(&params.target_id.0)?;
                self.close_tab_id(id, request.session).await?;
                reply::<cdp::CloseTargetParams>(cdp::CloseTargetResult { success: true })
            }
            // https://chromedevtools.github.io/devtools-protocol/tot/Target/#method-createBrowserContext
            cdp::Command::CreateBrowserContext(_) => {
                target.browser()?;
                let user_context = self
                    .browser
                    .create_user_context()
                    .await
                    .map_err(|error| DispatchError::Failed(error.to_string()))?;
                reply::<cdp::CreateBrowserContextParams>(cdp::CreateBrowserContextResult {
                    browser_context_id: BrowserContextId(user_context.as_str().to_owned()),
                })
            }
            cdp::Command::DisposeBrowserContext(params) => {
                target.browser()?;
                self.dispose_browser_context(&params, request.session)
                    .await?;
                reply::<cdp::DisposeBrowserContextParams>(cdp::DisposeBrowserContextResult {})
            }
            // https://chromedevtools.github.io/devtools-protocol/tot/Target/#method-getBrowserContexts
            cdp::Command::GetBrowserContexts(_) => {
                target.browser()?;
                let mut ids: Vec<String> = self
                    .browser
                    .user_contexts()
                    .map_err(|error| DispatchError::Failed(error.to_string()))?
                    .into_iter()
                    .filter(|user_context| !user_context.is_default())
                    .map(|user_context| user_context.as_str().to_owned())
                    .collect();
                ids.sort();
                reply::<cdp::GetBrowserContextsParams>(cdp::GetBrowserContextsResult {
                    browser_context_ids: ids.into_iter().map(BrowserContextId).collect(),
                    default_browser_context_id: None,
                })
            }
            // https://chromedevtools.github.io/devtools-protocol/tot/Target/#method-attachToTarget
            cdp::Command::AttachToTarget(params) => {
                let id = target_id(&params.target_id.0)?;
                if params.flatten != Some(true) {
                    return Err(DispatchError::Failed(
                        "attachToTarget requires flatten".into(),
                    ));
                }
                let tab = self
                    .browser
                    .tab(id)
                    .map_err(|error| DispatchError::Failed(error.to_string()))?;
                let session_id = self.mint(Target::Page(tab));
                reply::<cdp::AttachToTargetParams>(cdp::AttachToTargetResult {
                    session_id: cdp::SessionId(session_id),
                })
            }
            // https://chromedevtools.github.io/devtools-protocol/tot/Target/#method-attachToBrowserTarget
            cdp::Command::AttachToBrowserTarget(_) => {
                target.browser()?;
                let session_id = self.mint(Target::Browser);
                reply::<cdp::AttachToBrowserTargetParams>(cdp::AttachToBrowserTargetResult {
                    session_id: cdp::SessionId(session_id),
                })
            }
            cdp::Command::DetachFromTarget(params) => {
                if let Some(session) = params.session_id {
                    self.detach_session(&session.0).await;
                }
                reply::<cdp::DetachFromTargetParams>(cdp::DetachFromTargetResult {})
            }
        }
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Target/#method-setAutoAttach
    fn set_auto_attach(&mut self, params: &cdp::SetAutoAttachParams, session: Option<&str>) {
        self.auto_attach = params.auto_attach;
        self.auto_attach_reply_to = session.map(str::to_owned);
        if !params.auto_attach {
            return;
        }
        for id in self.browser.all_tabs().unwrap_or_default() {
            if self.auto_attached_tabs.contains(&id) {
                continue;
            }
            if let Ok(tab) = self.browser.tab(id) {
                let session_id = self.mint(Target::Page(tab.clone()));
                self.auto_attached_tabs.insert(id);
                self.push_attached(session, &session_id, &tab);
            }
        }
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Target/#method-setDiscoverTargets
    fn set_discover_targets(
        &mut self,
        params: &cdp::SetDiscoverTargetsParams,
        session: Option<&str>,
    ) {
        self.discover_targets = params.discover;
        self.discover_targets_reply_to = if params.discover {
            session.map(str::to_owned)
        } else {
            None
        };
        if !params.discover {
            return;
        }
        for id in self.browser.all_tabs().unwrap_or_default() {
            let context_id = self.context_of(id);
            let target_info = target_info(&self.browser, id, &context_id);
            self.push_event(session, &cdp::TargetCreatedEvent { target_info });
        }
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Target/#method-getTargetInfo
    fn target_info_for(
        &self,
        target: &Target,
        params: cdp::GetTargetInfoParams,
    ) -> Result<cdp::GetTargetInfoResult, DispatchError> {
        if let Target::Page(tab) = target {
            let mut target_info =
                target_info(&self.browser, tab.id(), &cdp_context_id(tab.user_context()));
            target_info.attached = true;
            return Ok(cdp::GetTargetInfoResult { target_info });
        }
        let Some(raw) = params.target_id else {
            return Ok(cdp::GetTargetInfoResult {
                target_info: cdp::TargetInfo {
                    target_id: cdp::TargetId("browser".to_owned()),
                    r#type: "browser".to_owned(),
                    title: String::new(),
                    url: String::new(),
                    attached: true,
                    can_access_opener: false,
                    ..empty_target_info()
                },
            });
        };
        if let Some(worker) = raw.0.strip_prefix("service-worker-")
            && let Ok(worker) = worker.parse::<u64>()
            && let Some(service_worker) = self
                .browser
                .extension_service_workers()
                .into_iter()
                .find(|candidate| candidate.worker == worker)
        {
            return Ok(cdp::GetTargetInfoResult {
                target_info: service_worker_info(raw.0.clone(), service_worker),
            });
        }
        let id = raw
            .0
            .parse::<u32>()
            .map(TabId::new)
            .map_err(|_| DispatchError::InvalidParams("targetId".to_owned()))?;
        let context_id = self.context_of(id);
        Ok(cdp::GetTargetInfoResult {
            target_info: target_info(&self.browser, id, &context_id),
        })
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Target/#method-getTargets
    fn target_list(&self) -> Result<cdp::GetTargetsResult, DispatchError> {
        let mut target_infos = Vec::new();
        for id in self
            .browser
            .all_tabs()
            .map_err(|error| DispatchError::Failed(error.to_string()))?
        {
            let context_id = self.context_of(id);
            target_infos.push(target_info(&self.browser, id, &context_id));
        }
        for service_worker in self.browser.extension_service_workers() {
            let id = format!("service-worker-{}", service_worker.worker);
            target_infos.push(service_worker_info(id, service_worker));
        }
        Ok(cdp::GetTargetsResult { target_infos })
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Target/#method-createTarget
    async fn create_target(
        &mut self,
        params: cdp::CreateTargetParams,
        session: Option<&str>,
    ) -> Result<cdp::CreateTargetResult, DispatchError> {
        let user_context = self.resolve_user_context(
            params.browser_context_id.as_ref().map(|id| id.0.as_str()),
            &UserContextId::default_context(),
        )?;
        let options = NewTabOptions {
            user_context,
            placement: if params.new_window == Some(true) {
                TabPlacement::NewWindow
            } else {
                TabPlacement::CurrentWindow
            },
            active: params.background != Some(true),
            index: None,
        };
        let tab = create_page_target(&self.browser, options, &params.url).await?;
        if self.auto_attach {
            let session_id = self.mint(Target::Page(tab.clone()));
            self.auto_attached_tabs.insert(tab.id());
            self.push_attached(session, &session_id, &tab);
        }
        Ok(cdp::CreateTargetResult {
            target_id: cdp::TargetId(tab.id().to_string()),
        })
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Target/#method-disposeBrowserContext
    async fn dispose_browser_context(
        &mut self,
        params: &cdp::DisposeBrowserContextParams,
        session: Option<&str>,
    ) -> Result<(), DispatchError> {
        let raw = params.browser_context_id.0.as_str();
        let Some(user_context) = user_context_from_cdp(raw) else {
            return Err(DispatchError::Failed(format!(
                "unknown browser context: {raw}"
            )));
        };
        if user_context.is_default() {
            return Err(DispatchError::Failed(
                "cannot dispose default browser context".to_owned(),
            ));
        }
        for id in self.browser.tabs(&user_context).unwrap_or_default() {
            if let Err(error) = self.close_tab_id(id, session).await {
                logging::warn!(
                    target: "cdp",
                    "closing tab {id} of a disposed browser context failed: {}",
                    error.message("Target.disposeBrowserContext")
                );
            }
        }
        self.browser
            .remove_user_context(&user_context)
            .await
            .map_err(|error| DispatchError::Failed(error.to_string()))
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Target/#method-detachFromTarget
    async fn detach_session(&mut self, session: &str) {
        if let Some(target) = self.sessions.remove(session)
            && let Target::Page(tab) = target
        {
            self.stop_owned_screencast(&tab, Some(session)).await;
            self.crashed_sessions
                .remove(&(tab.id(), Some(session.to_owned())));
        }
        self.unsubscribe_session(session);
    }
}

fn empty_target_info() -> cdp::TargetInfo {
    cdp::TargetInfo {
        target_id: cdp::TargetId(String::new()),
        r#type: String::new(),
        title: String::new(),
        url: String::new(),
        attached: false,
        parent_id: None,
        opener_id: None,
        can_access_opener: false,
        opener_frame_id: None,
        parent_frame_id: None,
        browser_context_id: None,
        subtype: None,
        embedder_data: None,
    }
}

// https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/service_worker/service_worker_task_queue.cc — an extension worker is an inspector target of its own, named by its script URL
fn service_worker_info(id: String, worker: browser::ExtensionServiceWorker) -> cdp::TargetInfo {
    cdp::TargetInfo {
        target_id: cdp::TargetId(id),
        r#type: "service_worker".to_owned(),
        title: worker.scope,
        url: worker.script_url,
        attached: false,
        can_access_opener: false,
        ..empty_target_info()
    }
}
