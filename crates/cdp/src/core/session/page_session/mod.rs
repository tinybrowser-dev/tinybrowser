use std::collections::VecDeque;
use std::future::{Future as _, poll_fn};
use std::sync::{Arc, MutexGuard};
use std::task::Poll;
use std::time::Instant;

use browser::{AutomationSession, TabHandle};
use cdp_protocol as protocol;
use rt::SyncMutex;
use tokio::sync::{mpsc, oneshot};

use super::domains::stop_screencast;
use super::{Connection, SessionOutput};
use crate::core::dispatch::{DispatchError, DispatchResult, Request};
use crate::core::files::BoxFuture;

mod contexts;
mod idleness;
mod network;
mod state;

pub(super) use state::{PageState, Screencast};

pub(super) enum PageInput {
    Command(PageCommand),
    Crashed,
    ReloadedAfterCrash,
    TargetClosed,
}

pub(super) struct PageCommand {
    pub(super) request: Request,
    pub(super) command: Box<protocol::Command>,
}

// https://source.chromium.org/chromium/chromium/src/+/main:content/browser/devtools/devtools_session.cc — one client session on one page target. It owns every domain's state and runs its commands in order, so a busy page holds up no other target.
pub(super) struct PageSession {
    pub(super) connection: Arc<Connection>,
    pub(super) tab: TabHandle,
    pub(super) automation: AutomationSession,
    state: SyncMutex<PageState>,
}

struct RunningCommand<'a> {
    request: Request,
    outcome: BoxFuture<'a, Result<DispatchResult, DispatchError>>,
}

enum Wake {
    Finished(Result<DispatchResult, DispatchError>),
    Input(Option<PageInput>),
    Progress,
}

impl PageSession {
    pub(super) fn new(connection: Arc<Connection>, id: Option<String>, tab: TabHandle) -> Self {
        let state = PageState::new(id, tab.clone(), connection.clock_origin);
        Self {
            automation: connection.browser.open_automation_session(),
            connection,
            tab,
            state: SyncMutex::new(state),
        }
    }

    pub(super) fn state(&self) -> MutexGuard<'_, PageState> {
        self.state.lock()
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Target/#method-detachFromTarget — the session ends when its target closes, its client detaches, or the connection goes away. `ended` completes once the client gets nothing more from it.
    pub(super) async fn run(
        self,
        mut inputs: mpsc::UnboundedReceiver<PageInput>,
        output: mpsc::Sender<SessionOutput>,
        ended: oneshot::Sender<()>,
    ) {
        let mut queued = VecDeque::new();
        let mut running: Option<RunningCommand<'_>> = None;
        let target_closed = loop {
            self.send_messages(&output).await;
            if running.is_none() {
                running = self.start_next(&mut queued);
            }
            let idle_deadline = self.state().idle_deadline();
            let wake = tokio::select! {
                biased;
                outcome = finished(&mut running) => Wake::Finished(outcome),
                input = inputs.recv() => Wake::Input(input),
                () = self.progress() => Wake::Progress,
                () = idle_at(idle_deadline) => Wake::Progress,
            };
            match wake {
                Wake::Finished(outcome) => {
                    if let Some(command) = running.take() {
                        self.state().finish_command(command.request, outcome);
                    }
                }
                Wake::Input(Some(PageInput::Command(PageCommand { request, command })))
                    if answers_blocked_page(&command) =>
                {
                    let outcome = self.execute(*command).await;
                    self.state().answer_now(request, outcome);
                }
                Wake::Input(Some(PageInput::Command(command))) => queued.push_back(command),
                Wake::Input(Some(PageInput::Crashed)) => self.state().report_crash(),
                Wake::Input(Some(PageInput::ReloadedAfterCrash)) => {
                    self.state().report_reload_after_crash();
                }
                Wake::Input(Some(PageInput::TargetClosed)) => break true,
                Wake::Input(None) => break false,
                Wake::Progress => {}
            }
        };
        if target_closed {
            let unanswered = running
                .take()
                .map(|command| command.request)
                .into_iter()
                .chain(queued.drain(..).map(|command| command.request));
            self.state().close(unanswered);
            self.send_messages(&output).await;
        }
        self.automation.release();
        self.stop_abandoned_screencast().await;
        drop(output);
        let _ = ended.send(());
        self.finish_unobserved(running, queued).await;
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:third_party/blink/renderer/core/inspector/devtools_session.cc — the renderer has the commands a client sent before it detached, so they still run and nobody hears the answers.
    async fn finish_unobserved(
        &self,
        running: Option<RunningCommand<'_>>,
        queued: VecDeque<PageCommand>,
    ) {
        if let Some(command) = running {
            let _ = command.outcome.await;
        }
        for PageCommand { command, .. } in queued {
            let _ = self.execute(*command).await;
        }
    }

    fn start_next<'a>(&'a self, queued: &mut VecDeque<PageCommand>) -> Option<RunningCommand<'a>> {
        if !self.state().is_settled() {
            return None;
        }
        let PageCommand { request, command } = queued.pop_front()?;
        Some(RunningCommand {
            request,
            outcome: Box::pin(self.execute(*command)),
        })
    }

    async fn progress(&self) {
        poll_fn(|cx| self.state().poll_progress(cx)).await;
    }

    async fn send_messages(&self, output: &mpsc::Sender<SessionOutput>) {
        let messages = self.state().take_messages();
        for message in messages {
            if output
                .send(SessionOutput::Message(message.to_string()))
                .await
                .is_err()
            {
                return;
            }
        }
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-stopScreencast — an ended session leaves no renderer painting for a screencast nobody reads. The tab takes commands in order, so the stop is queued before a later session can start its own, and a busy page does not hold up the end of the session.
    async fn stop_abandoned_screencast(&self) {
        if !self.state().end_screencast() {
            return;
        }
        let mut stop = Box::pin(stop_screencast(self.tab.clone()));
        let queued = poll_fn(|cx| Poll::Ready(stop.as_mut().poll(cx))).await;
        if queued.is_pending() {
            rt::spawn(stop);
        }
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-enable — the broker reports requests only while a session listens.
    pub(super) fn update_network_subscription(&self) {
        let mut state = self.state();
        if !state.needs_network() {
            state.set_network_events(None);
        } else if !state.observes_network() {
            state.set_network_events(Some(self.automation.subscribe_tab_network(self.tab.id())));
        }
    }
}

// https://source.chromium.org/chromium/chromium/src/+/main:content/browser/devtools/devtools_session.cc — the browser process answers these itself. The page can be blocked until one arrives, so they run ahead of the commands that wait for the page.
fn answers_blocked_page(command: &protocol::Command) -> bool {
    matches!(
        command,
        protocol::Command::Page(protocol::page::Command::HandleJavaScriptDialog(_))
            | protocol::Command::Fetch(
                protocol::fetch::Command::ContinueRequest(_)
                    | protocol::fetch::Command::ContinueResponse(_)
                    | protocol::fetch::Command::ContinueWithAuth(_)
                    | protocol::fetch::Command::FailRequest(_)
                    | protocol::fetch::Command::FulfillRequest(_)
            )
    )
}

async fn finished(
    running: &mut Option<RunningCommand<'_>>,
) -> Result<DispatchResult, DispatchError> {
    match running {
        Some(command) => command.outcome.as_mut().await,
        None => std::future::pending().await,
    }
}

// https://chromium.googlesource.com/chromium/src/+/main:third_party/blink/renderer/core/loader/idleness_detector.cc — the quiet window is measured on this engine's clock
async fn idle_at(deadline: Option<Instant>) {
    match deadline {
        Some(deadline) => rt::sleep_until(deadline).await,
        None => std::future::pending().await,
    }
}
