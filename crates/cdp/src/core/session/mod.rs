use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::Instant;

use browser::{BrowserHandle, TabHandle, UserContextId};
use cdp_protocol as protocol;
use rt::SyncMutex;
use serde_json::Value;
use tokio::sync::mpsc;

use crate::core::dispatch::{DispatchError, Request, Target};
use crate::core::files::FileReader;

mod browser_target;
mod domains;
mod page_session;

use browser_target::{BrowserCommand, BrowserTarget};
use page_session::{PageCommand, PageInput, PageSession, Screencast};

const DEFAULT_BROWSER_CONTEXT_ID: &str = "tinybrowser-default";

const OUTPUT_CAPACITY: usize = 256;

fn cdp_context_id(uc: &UserContextId) -> String {
    if uc.is_default() {
        DEFAULT_BROWSER_CONTEXT_ID.to_owned()
    } else {
        uc.as_str().to_owned()
    }
}

fn user_context_from_cdp(id: &str) -> Option<UserContextId> {
    if id == DEFAULT_BROWSER_CONTEXT_ID {
        Some(UserContextId::default_context())
    } else {
        UserContextId::parse(id)
    }
}

fn resolve_user_context(
    browser: &BrowserHandle,
    raw: Option<&str>,
    fallback: &UserContextId,
) -> Result<UserContextId, DispatchError> {
    let Some(id) = raw else {
        return Ok(fallback.clone());
    };
    let known = browser
        .user_contexts()
        .map_err(|error| DispatchError::Failed(error.to_string()))?;
    user_context_from_cdp(id)
        .filter(|user_context| known.contains(user_context))
        .ok_or_else(|| DispatchError::InvalidParams("browserContextId".to_owned()))
}

struct Connection {
    browser: BrowserHandle,
    files: Arc<dyn FileReader>,
    clock_origin: Instant,
}

// https://chromedevtools.github.io/devtools-protocol/tot/Target/#type-SessionID — the connection's own target has no session id.
type SessionRoutes = Arc<SyncMutex<HashMap<Option<String>, Route>>>;

#[derive(Clone)]
enum Route {
    Browser,
    Page {
        tab: TabHandle,
        inputs: mpsc::UnboundedSender<PageInput>,
    },
}

#[derive(Debug, PartialEq, Eq)]
#[must_use]
pub enum SessionOutput {
    Message(String),
    // https://chromedevtools.github.io/devtools-protocol/tot/Browser/#method-close
    CloseBrowser,
}

// https://source.chromium.org/chromium/chromium/src/+/main:content/browser/devtools/devtools_session.cc — one client connection. `send` only routes a command: the browser target and every attached page run their own commands, and all of them answer through `next`. Dropping the session ends every target it attached.
pub struct Session {
    browser: BrowserHandle,
    routes: SessionRoutes,
    browser_commands: mpsc::UnboundedSender<BrowserCommand>,
    rejected: VecDeque<String>,
    output: mpsc::Receiver<SessionOutput>,
}

impl Session {
    #[must_use]
    pub fn new(browser: BrowserHandle, tab: Option<TabHandle>, files: Arc<dyn FileReader>) -> Self {
        let (browser_commands, commands) = mpsc::unbounded_channel();
        let (output_sender, output) = mpsc::channel(OUTPUT_CAPACITY);
        let routes = SessionRoutes::default();
        let connection = Arc::new(Connection {
            browser: browser.clone(),
            files,
            clock_origin: Instant::now(),
        });
        let mut target = BrowserTarget::new(connection, Arc::clone(&routes), output_sender);
        match tab {
            Some(tab) => target.attach_own_page(tab),
            None => target.attach_browser(None),
        }
        rt::spawn(target.run(commands));
        Self {
            browser,
            routes,
            browser_commands,
            rejected: VecDeque::new(),
            output,
        }
    }

    pub fn send(&mut self, text: &str) {
        if let Err(reply) = self.route(text) {
            self.rejected.push_back(reply.to_string());
        }
    }

    // https://docs.rs/tokio/latest/tokio/macro.select.html#cancellation-safety — a dropped call loses no output. `None` means the connection's target is gone.
    pub async fn next(&mut self) -> Option<SessionOutput> {
        match self.rejected.pop_front() {
            Some(reply) => Some(SessionOutput::Message(reply)),
            None => self.output.recv().await,
        }
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:content/browser/devtools/devtools_session.cc — the browser process handles the Browser and Target domains for every session, so a busy page delays neither.
    fn route(&self, text: &str) -> Result<(), Value> {
        let (request, params) = Request::parse(text)?;
        let (command, route) = match self.resolve(&request, params.as_ref()) {
            Ok(resolved) => resolved,
            Err(error) => return Err(request.reply(Err(error))),
        };
        let target = match route {
            Route::Browser => Target::Browser,
            Route::Page { tab, inputs } => {
                if !matches!(
                    *command,
                    protocol::Command::Browser(_) | protocol::Command::Target(_)
                ) {
                    let _ = inputs.send(PageInput::Command(PageCommand { request, command }));
                    return Ok(());
                }
                Target::Page(tab)
            }
        };
        let _ = self.browser_commands.send(BrowserCommand {
            request,
            command,
            target,
        });
        Ok(())
    }

    fn resolve(
        &self,
        request: &Request,
        params: Option<&Value>,
    ) -> Result<(Box<protocol::Command>, Route), DispatchError> {
        if self.browser.is_closed() {
            return Err(DispatchError::Failed("browser closed".into()));
        }
        let route = self
            .routes
            .lock()
            .get(&request.session().map(str::to_owned))
            .cloned();
        let route = match (route, request.session()) {
            (Some(route), _) => route,
            (None, Some(_)) => return Err(DispatchError::Failed("unknown session".into())),
            (None, None) => return Err(DispatchError::TargetClosed),
        };
        let command = protocol::Command::parse(request.method(), params)?;
        Ok((Box::new(command), route))
    }
}
