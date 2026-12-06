// https://w3c.github.io/webdriver/#dfn-wait-for-navigation-to-complete
// https://w3c.github.io/webdriver-bidi/#command-browsingContext-navigate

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
            Ok(Some(TabEvent::NavigationFailed(_))) if frame == FrameId::MAIN => {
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

pub(crate) async fn wait_frame_load(
    frame: FrameId,
    rx: &mut mpsc::Receiver<TabEvent>,
    timeout: Duration,
) -> Result<(), ReadinessError> {
    let deadline = Instant::now() + timeout;
    loop {
        match rt::timeout_at(deadline, rx.recv()).await {
            Ok(Some(
                TabEvent::FrameLoad { frame: ready, .. }
                | TabEvent::SameDocumentNavigation { frame: ready, .. },
            )) if ready == frame => return Ok(()),
            Ok(Some(_)) => {}
            Ok(None) => return Ok(()),
            Err(_) => return Err(ReadinessError::TimedOut),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fragment(frame: FrameId) -> TabEvent {
        TabEvent::SameDocumentNavigation {
            frame,
            url: "https://example.test/page#fragment".to_owned(),
        }
    }

    #[tokio::test]
    async fn interactive_completes_on_a_main_frame_fragment_navigation() {
        let (tx, mut rx) = mpsc::channel(1);
        tx.send(fragment(FrameId::MAIN)).await.expect("send");
        let result = wait_interactive(FrameId::MAIN, &mut rx, Duration::from_secs(5)).await;
        assert_eq!(result, Ok(()));
    }

    #[tokio::test]
    async fn interactive_completes_on_a_child_frame_fragment_navigation() {
        let frame = FrameId::new(1);
        let (tx, mut rx) = mpsc::channel(1);
        tx.send(fragment(frame)).await.expect("send");
        let result = wait_interactive(frame, &mut rx, Duration::from_secs(5)).await;
        assert_eq!(result, Ok(()));
    }

    #[tokio::test]
    async fn interactive_ignores_a_fragment_navigation_in_another_frame() {
        let frame = FrameId::new(1);
        let (tx, mut rx) = mpsc::channel(1);
        tx.send(fragment(FrameId::new(2))).await.expect("send");
        let result = wait_interactive(frame, &mut rx, Duration::from_millis(20)).await;
        assert_eq!(result, Err(ReadinessError::TimedOut));
    }

    #[tokio::test]
    async fn complete_for_a_child_frame_completes_on_a_fragment_navigation() {
        let frame = FrameId::new(1);
        let (tx, mut rx) = mpsc::channel(1);
        tx.send(fragment(frame)).await.expect("send");
        let result = wait_frame_load(frame, &mut rx, Duration::from_secs(5)).await;
        assert_eq!(result, Ok(()));
    }
}
