// https://w3c.github.io/webdriver/#dfn-wait-for-navigation-to-complete

use std::time::{Duration, Instant};

use browser::{FrameId, TabError, TabEvent, TabHandle};
use tokio::sync::mpsc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReadinessError {
    TimedOut,
    Failed,
}

pub(crate) struct LoadWait {
    pub(crate) timed_out: bool,
    pub(crate) navigation_failed: Result<bool, TabError>,
}

pub(crate) async fn wait_interactive(
    frame: FrameId,
    rx: &mut mpsc::Receiver<TabEvent>,
    timeout: Duration,
) -> Result<(), ReadinessError> {
    let deadline = Instant::now() + timeout;
    loop {
        match rt::timeout_at(deadline, rx.recv()).await {
            Ok(Some(TabEvent::DomContentLoaded | TabEvent::Load)) if frame == FrameId::MAIN => {
                return Ok(());
            }
            Ok(Some(
                TabEvent::FrameDomContentLoaded { frame: ready, .. }
                | TabEvent::FrameLoad { frame: ready, .. },
            )) if ready == frame => return Ok(()),
            // https://w3c.github.io/webdriver-bidi/#event-browsingContext-fragmentNavigated
            Ok(Some(TabEvent::SameDocumentNavigation { frame: ready, .. })) if ready == frame => {
                return Ok(());
            }
            Ok(Some(TabEvent::NavigationFailed { .. })) if frame == FrameId::MAIN => {
                return Err(ReadinessError::Failed);
            }
            Ok(Some(_)) => {}
            Ok(None) => return Ok(()),
            Err(_) => return Err(ReadinessError::TimedOut),
        }
    }
}

pub(crate) async fn wait_complete(
    tab: &TabHandle,
    timeout: Duration,
) -> Result<LoadWait, TabError> {
    let loaded = tab.run_until_load_timeout(timeout).await?;
    if !loaded {
        return Ok(LoadWait {
            timed_out: true,
            navigation_failed: Ok(false),
        });
    }
    Ok(LoadWait {
        timed_out: false,
        navigation_failed: tab.last_navigation_failed().await,
    })
}
