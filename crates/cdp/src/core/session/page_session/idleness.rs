use std::collections::HashSet;
use std::time::{Duration, Instant};

use browser::{NetworkEvent, NetworkRequestId};

// https://chromium.googlesource.com/chromium/src/+/main:third_party/blink/renderer/core/loader/idleness_detector.h — kNetworkQuietWindow and the two active-request thresholds
const NETWORK_QUIET_WINDOW: Duration = Duration::from_millis(500);
const NETWORK_ALMOST_IDLE_REQUESTS: usize = 2;

pub(super) struct IdlePeriod {
    pub(super) lifecycle_name: &'static str,
    pub(super) since: Instant,
}

// https://chromium.googlesource.com/chromium/src/+/main:third_party/blink/renderer/core/loader/idleness_detector.cc — a per-frame network idleness detector restarted by every commit and by DOMContentLoaded
#[derive(Default)]
pub(super) struct IdlenessDetector {
    in_flight: HashSet<NetworkRequestId>,
    dom_content_loaded: bool,
    almost_idle_period: bool,
    idle_period: bool,
    almost_quiet_since: Option<Instant>,
    idle_quiet_since: Option<Instant>,
}

impl IdlenessDetector {
    // https://chromium.googlesource.com/chromium/src/+/main:third_party/blink/renderer/core/loader/idleness_detector.cc — DomContentLoadedEventFired starts the detector, and Start observes the active request count
    pub(super) fn start(&mut self, now: Instant) {
        self.dom_content_loaded = true;
        self.almost_idle_period = true;
        self.idle_period = true;
        self.almost_quiet_since = None;
        self.idle_quiet_since = None;
        self.observe_quiet(now);
    }

    // https://chromium.googlesource.com/chromium/src/+/main:third_party/blink/renderer/core/loader/idleness_detector.cc — WillCommitLoad resets both quiet periods for the new document
    pub(super) fn reset(&mut self) {
        *self = Self::default();
    }

    // https://chromium.googlesource.com/chromium/src/+/main:third_party/blink/renderer/core/loader/idleness_detector.cc — OnWillSendRequest resets a quiet timestamp whose threshold the new request crosses, and OnDidLoadResource observes the count after every request that ends
    pub(super) fn observe(&mut self, event: &NetworkEvent, now: Instant) {
        match event {
            NetworkEvent::BeforeRequestSent { request_id, .. } => {
                self.in_flight.insert(*request_id);
                if self.almost_idle_period && self.in_flight.len() > NETWORK_ALMOST_IDLE_REQUESTS {
                    self.almost_quiet_since = None;
                }
                if self.idle_period {
                    self.idle_quiet_since = None;
                }
            }
            NetworkEvent::ResponseCompleted { request_id, .. }
            | NetworkEvent::FetchError { request_id, .. } => {
                self.in_flight.remove(request_id);
                self.observe_quiet(now);
            }
            NetworkEvent::ResponseStarted { .. } | NetworkEvent::AuthRequired { .. } => {}
        }
    }

    // https://chromium.googlesource.com/chromium/src/+/main:third_party/blink/renderer/core/loader/idleness_detector.cc — OnDidLoadResource arranges at most two active requests for networkAlmostIdle and none for networkIdle
    fn observe_quiet(&mut self, now: Instant) {
        let in_flight = self.in_flight.len();
        if !self.dom_content_loaded || in_flight > NETWORK_ALMOST_IDLE_REQUESTS {
            return;
        }
        if self.almost_idle_period
            && (in_flight == NETWORK_ALMOST_IDLE_REQUESTS || self.almost_quiet_since.is_none())
        {
            self.almost_quiet_since = Some(now);
        }
        if self.idle_period && in_flight == 0 {
            self.idle_quiet_since = Some(now);
        }
    }

    // https://chromium.googlesource.com/chromium/src/+/main:third_party/blink/renderer/core/loader/idleness_detector.cc — Blink fires on the next task after the window; this engine wakes at the boundary, so the comparison includes it
    pub(super) fn take_elapsed(&mut self, now: Instant) -> Vec<IdlePeriod> {
        let elapsed = |since: &mut Option<Instant>| {
            since.take_if(|since| now.saturating_duration_since(*since) >= NETWORK_QUIET_WINDOW)
        };
        let mut periods = Vec::new();
        if self.almost_idle_period
            && let Some(since) = elapsed(&mut self.almost_quiet_since)
        {
            self.almost_idle_period = false;
            periods.push(IdlePeriod {
                lifecycle_name: "networkAlmostIdle",
                since,
            });
        }
        if self.idle_period
            && let Some(since) = elapsed(&mut self.idle_quiet_since)
        {
            self.idle_period = false;
            periods.push(IdlePeriod {
                lifecycle_name: "networkIdle",
                since,
            });
        }
        periods.sort_by_key(|period| period.since);
        periods
    }

    pub(super) fn deadline(&self) -> Option<Instant> {
        let almost_quiet = self.almost_quiet_since.filter(|_| self.almost_idle_period);
        let idle_quiet = self.idle_quiet_since.filter(|_| self.idle_period);
        almost_quiet
            .into_iter()
            .chain(idle_quiet)
            .map(|since| since + NETWORK_QUIET_WINDOW)
            .min()
    }
}
