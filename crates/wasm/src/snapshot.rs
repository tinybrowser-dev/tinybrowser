use rt::SyncMutex;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Instant;

use browser::{Browser, BrowserHandle};
use logging::Level;

use crate::bindings::exports::tinybrowser::browser::engine::{
    FormatVersionMismatch, InFlightIoCounts, InFlightIoPolicy, OpenResourcesCounts,
    PrepareSnapshotOptions, RestoreSnapshotOptions, RngRestorePolicy, SnapshotError,
    SnapshotManifest, SnapshotMode,
};
use crate::host_files::HostFiles;
use crate::host_transport::HostTransport;
use crate::registry::Registry;
use crate::runtime;

pub(crate) const SNAPSHOT_FORMAT_VERSION: u32 = 2;

const MAX_ABORT_ROUNDS: usize = 16;

pub(crate) struct ProtocolSessions {
    cdp: AtomicU32,
    webdriver: AtomicU32,
}

impl ProtocolSessions {
    pub(crate) const fn new() -> Self {
        Self {
            cdp: AtomicU32::new(0),
            webdriver: AtomicU32::new(0),
        }
    }

    pub(crate) fn track_cdp(self: &Arc<Self>) -> SessionGuard {
        self.cdp.fetch_add(1, Ordering::Relaxed);
        SessionGuard {
            sessions: Arc::clone(self),
            kind: SessionKind::Cdp,
        }
    }

    pub(crate) fn track_webdriver(self: &Arc<Self>) -> SessionGuard {
        self.webdriver.fetch_add(1, Ordering::Relaxed);
        SessionGuard {
            sessions: Arc::clone(self),
            kind: SessionKind::Webdriver,
        }
    }

    fn cdp_count(&self) -> u32 {
        self.cdp.load(Ordering::Relaxed)
    }

    fn webdriver_count(&self) -> u32 {
        self.webdriver.load(Ordering::Relaxed)
    }
}

enum SessionKind {
    Cdp,
    Webdriver,
}

pub(crate) struct SessionGuard {
    sessions: Arc<ProtocolSessions>,
    kind: SessionKind,
}

impl Drop for SessionGuard {
    fn drop(&mut self) {
        let counter = match self.kind {
            SessionKind::Cdp => &self.sessions.cdp,
            SessionKind::Webdriver => &self.sessions.webdriver,
        };
        counter.fetch_sub(1, Ordering::Relaxed);
    }
}

pub(crate) struct LiveBrowser {
    browser: SyncMutex<Option<Browser>>,
    pub(crate) handle: BrowserHandle,
    pub(crate) transport: Arc<HostTransport>,
    pub(crate) files: HostFiles,
    pub(crate) sessions: Arc<ProtocolSessions>,
    pub(crate) registry: Arc<Registry>,
    font_family_count: AtomicU32,
}

impl LiveBrowser {
    pub(crate) fn new(browser: Browser, transport: Arc<HostTransport>) -> Arc<Self> {
        let handle = browser.handle().clone();
        Arc::new(Self {
            browser: SyncMutex::new(Some(browser)),
            handle,
            transport,
            files: HostFiles::new(),
            sessions: Arc::new(ProtocolSessions::new()),
            registry: Arc::new(Registry::new()),
            font_family_count: AtomicU32::new(0),
        })
    }

    pub(crate) fn add_font_families(&self, added: u32) {
        let _previous =
            self.font_family_count
                .try_update(Ordering::Relaxed, Ordering::Relaxed, |count| {
                    Some(count.saturating_add(added))
                });
    }

    pub(crate) fn take_browser(&self) -> Option<Browser> {
        self.browser.lock().take()
    }

    fn in_flight_io(&self) -> InFlightIoCounts {
        InFlightIoCounts {
            fetches: self.transport.pending_fetch_count(),
            websockets: self.transport.open_websocket_count(),
            file_reads: self.files.pending_file_read_count(),
            extension_reads: self.files.pending_extension_read_count(),
        }
    }

    fn open_resources(&self) -> OpenResourcesCounts {
        OpenResourcesCounts {
            user_contexts: self.registry.context_count(),
            tabs: self.registry.tab_count(),
            cdp_sessions: self.sessions.cdp_count(),
            webdriver_sessions: self.sessions.webdriver_count(),
        }
    }
}

struct SnapshotRoot {
    format_version: u32,
    frozen_at: Instant,
    live: Arc<LiveBrowser>,
}

static SNAPSHOT_ROOT: SyncMutex<Option<SnapshotRoot>> = SyncMutex::new(None);

const fn has_in_flight_io(counts: &InFlightIoCounts) -> bool {
    counts.fetches > 0
        || counts.websockets > 0
        || counts.file_reads > 0
        || counts.extension_reads > 0
}

const fn add_io_counts(total: &mut InFlightIoCounts, counts: &InFlightIoCounts) {
    total.fetches = total.fetches.saturating_add(counts.fetches);
    total.websockets = total.websockets.saturating_add(counts.websockets);
    total.file_reads = total.file_reads.saturating_add(counts.file_reads);
    total.extension_reads = total.extension_reads.saturating_add(counts.extension_reads);
}

const fn no_io() -> InFlightIoCounts {
    InFlightIoCounts {
        fetches: 0,
        websockets: 0,
        file_reads: 0,
        extension_reads: 0,
    }
}

fn settle() {
    while runtime::pump() {}
}

fn check_open_resources(live: &LiveBrowser, mode: SnapshotMode) -> Result<(), SnapshotError> {
    let counts = live.open_resources();
    let refused = match mode {
        SnapshotMode::BootOnly => {
            counts.user_contexts > 0
                || counts.tabs > 0
                || counts.cdp_sessions > 0
                || counts.webdriver_sessions > 0
        }
        SnapshotMode::LiveTabs => counts.cdp_sessions > 0 || counts.webdriver_sessions > 0,
    };
    if refused {
        return Err(SnapshotError::OpenResources(counts));
    }
    Ok(())
}

// https://fetch.spec.whatwg.org/#concept-fetch-terminate
// https://websockets.spec.whatwg.org/#fail-the-websocket-connection
fn quiesce_io(
    live: &LiveBrowser,
    policy: InFlightIoPolicy,
) -> Result<InFlightIoCounts, SnapshotError> {
    let mut aborted = no_io();
    for _ in 0..MAX_ABORT_ROUNDS {
        let pending = live.in_flight_io();
        if !has_in_flight_io(&pending) {
            return Ok(aborted);
        }
        if policy == InFlightIoPolicy::FailIfPending {
            return Err(SnapshotError::InFlightIo(pending));
        }
        live.transport.abort_all();
        live.files.abort_all();
        add_io_counts(&mut aborted, &pending);
        settle();
    }
    let pending = live.in_flight_io();
    if has_in_flight_io(&pending) {
        return Err(SnapshotError::InFlightIo(pending));
    }
    Ok(aborted)
}

pub(crate) fn prepare(
    live: &Arc<LiveBrowser>,
    options: PrepareSnapshotOptions,
) -> Result<SnapshotManifest, SnapshotError> {
    if options.drop_render_caches {
        return Err(SnapshotError::Unsupported(
            "drop-render-caches is not supported yet".to_owned(),
        ));
    }
    if runtime::is_frozen() {
        return Err(SnapshotError::AlreadyFrozen);
    }
    settle();
    live.registry.sync_lifecycle();
    check_open_resources(live, options.mode)?;
    let aborted_io = quiesce_io(live, options.in_flight_io)?;
    live.registry.sync_lifecycle();
    check_open_resources(live, options.mode)?;

    let manifest = SnapshotManifest {
        format_version: SNAPSHOT_FORMAT_VERSION,
        mode: options.mode,
        extension_count: u32::try_from(live.handle.extensions().len()).unwrap_or(u32::MAX),
        font_family_count: live.font_family_count.load(Ordering::Relaxed),
        user_contexts: live.registry.manifest(),
        aborted_io,
    };
    runtime::freeze();
    *SNAPSHOT_ROOT.lock() = Some(SnapshotRoot {
        format_version: SNAPSHOT_FORMAT_VERSION,
        frozen_at: Instant::now(),
        live: Arc::clone(live),
    });
    Ok(manifest)
}

pub(crate) fn unfreeze(live: &Arc<LiveBrowser>) -> Result<(), SnapshotError> {
    if !runtime::is_frozen() {
        return Err(SnapshotError::NotFrozen);
    }
    let mut root = SNAPSHOT_ROOT.lock();
    match root.as_ref() {
        Some(snapshot) if Arc::ptr_eq(&snapshot.live, live) => {}
        Some(_) | None => return Err(SnapshotError::NoSnapshotRoot),
    }
    *root = None;
    drop(root);
    runtime::thaw();
    Ok(())
}

pub(crate) fn discard(live: &Arc<LiveBrowser>) {
    let mut root = SNAPSHOT_ROOT.lock();
    if root
        .as_ref()
        .is_some_and(|snapshot| Arc::ptr_eq(&snapshot.live, live))
    {
        *root = None;
        drop(root);
        runtime::thaw();
    }
}

fn restore_seed(policy: RngRestorePolicy) -> Result<Option<u64>, SnapshotError> {
    match policy {
        RngRestorePolicy::KeepFrozen => Ok(None),
        RngRestorePolicy::SetSeed(seed) => Ok(Some(seed)),
        RngRestorePolicy::ReseedFromHost => {
            let mut bytes = [0_u8; 8];
            getrandom::fill(&mut bytes)
                .map_err(|error| SnapshotError::ReseedFailed(error.to_string()))?;
            Ok(Some(u64::from_le_bytes(bytes)))
        }
    }
}

pub(crate) fn restore(options: &RestoreSnapshotOptions) -> Result<Arc<LiveBrowser>, SnapshotError> {
    if options.expected_format_version != SNAPSHOT_FORMAT_VERSION {
        return Err(SnapshotError::FormatVersionMismatch(
            FormatVersionMismatch {
                expected: options.expected_format_version,
                actual: SNAPSHOT_FORMAT_VERSION,
            },
        ));
    }
    let level: Option<Level> = match options.log_level {
        Some(ref value) => Some(
            value
                .parse()
                .map_err(|error| SnapshotError::InvalidOption(format!("logLevel: {error}")))?,
        ),
        None => None,
    };
    let seed = restore_seed(options.rng)?;

    let mut root = SNAPSHOT_ROOT.lock();
    let Some(snapshot) = root.as_ref() else {
        return Err(SnapshotError::NoSnapshotRoot);
    };
    if snapshot.format_version != SNAPSHOT_FORMAT_VERSION {
        return Err(SnapshotError::FormatVersionMismatch(
            FormatVersionMismatch {
                expected: SNAPSHOT_FORMAT_VERSION,
                actual: snapshot.format_version,
            },
        ));
    }
    let now = Instant::now();
    if now < snapshot.frozen_at {
        let regression = snapshot.frozen_at.duration_since(now).as_nanos();
        return Err(SnapshotError::ClockWentBackwards(
            u64::try_from(regression).unwrap_or(u64::MAX),
        ));
    }
    let Some(snapshot) = root.take() else {
        return Err(SnapshotError::NoSnapshotRoot);
    };
    drop(root);

    runtime::thaw();
    if let Some(level) = level {
        logging::set_level(level);
    }
    if let Some(seed) = seed {
        runtime::drive_sync(snapshot.live.handle.reseed_random(seed))
            .map_err(SnapshotError::ReseedFailed)?
            .map_err(|error| SnapshotError::ReseedFailed(error.to_string()))?;
    }
    Ok(snapshot.live)
}
