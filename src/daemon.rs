use std::ffi::OsString;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, BufRead as _, Read as _, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use browser::{
    AgentOptions, Browser, BrowserHandle, BrowserOptions, NativeOptions, ProcessCarrier, Profile,
    ProfileName, ProfilePersistence, RendererSandbox, RendererState, TransportConfig,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use server::{Method, Request, Response, Shutdown, StatusCode};

const START_TIMEOUT: Duration = Duration::from_secs(15);
const START_LOCK_TIMEOUT: Duration = Duration::from_secs(16);
const STOP_GRACE: Duration = Duration::from_secs(2);
const STOP_KILL_TIMEOUT: Duration = Duration::from_secs(2);
const ENDPOINT_WAIT_TIMEOUT: Duration = Duration::from_secs(5);
const PROBE_TIMEOUT: Duration = Duration::from_secs(2);
const HANDSHAKE_ENV: &str = "TINYBROWSER_START_HANDSHAKE";
const CONTROL_STATUS_PATH: &str = "/_tinybrowser/status";
const CONTROL_STOP_PATH: &str = "/_tinybrowser/stop";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DaemonEndpoint {
    pub pid: u32,
    pub host: String,
    pub port: u16,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct DaemonReady {
    profile: String,
    pid: u32,
    host: String,
    port: u16,
    url: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct ControlStatus {
    ready: bool,
    message: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum DaemonStatusState {
    Stopped,
    Starting,
    Running,
    Crashed,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct DaemonStatusOutput {
    running: bool,
    state: DaemonStatusState,
    #[serde(skip_serializing_if = "Option::is_none")]
    ready: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    crash_log: Option<PathBuf>,
    profile: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pid: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    host: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    port: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    url: Option<String>,
}

#[derive(Clone, Debug)]
enum DaemonState {
    Running(DaemonEndpoint),
    Starting,
    Crashed {
        endpoint: DaemonEndpoint,
        crash_log: Option<PathBuf>,
    },
    Stopped,
}

#[derive(Clone, Copy)]
enum TerminateSignal {
    Graceful,
    Force,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum StartHandshake {
    Ready(DaemonReady),
    Failed { message: String },
}

pub struct HandshakeChannel {
    writer: Box<dyn Write + Send>,
}

impl HandshakeChannel {
    pub fn from_env() -> Option<Self> {
        std::env::var_os(HANDSHAKE_ENV)?;
        #[cfg(unix)]
        {
            use std::os::fd::AsFd as _;
            use std::os::unix::net::UnixStream;

            let fd = io::stdin().as_fd().try_clone_to_owned().ok()?;
            let stream = UnixStream::from(fd);
            Some(Self {
                writer: Box::new(stream),
            })
        }
        #[cfg(not(unix))]
        {
            Some(Self {
                writer: Box::new(io::stdout()),
            })
        }
    }

    fn send_ready(mut self, ready: &DaemonReady) {
        if let Ok(line) = serde_json::to_string(&StartHandshake::Ready(ready.clone())) {
            let _ = writeln!(self.writer, "{line}");
            let _ = self.writer.flush();
        }
    }

    pub fn send_failed(mut self, message: &str) {
        let payload = StartHandshake::Failed {
            message: message.to_owned(),
        };
        if let Ok(line) = serde_json::to_string(&payload) {
            let _ = writeln!(self.writer, "{line}");
            let _ = self.writer.flush();
        }
    }
}

impl DaemonEndpoint {
    fn addr(&self) -> io::Result<SocketAddr> {
        format!("{}:{}", self.host, self.port)
            .parse()
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, format!("{error}")))
    }

    fn url(&self) -> String {
        format!("http://{}:{}", self.host, self.port)
    }

    fn to_ready(&self, profile: &ProfileName) -> DaemonReady {
        DaemonReady {
            profile: profile.as_str().to_owned(),
            pid: self.pid,
            host: self.host.clone(),
            port: self.port,
            url: self.url(),
        }
    }
}

pub async fn serve(
    profile: &Profile,
    data_home: &Path,
    port: Option<u16>,
    network: AgentOptions,
    native: NativeOptions,
    sandbox: RendererSandbox,
    mut handshake: Option<HandshakeChannel>,
) -> io::Result<()> {
    let result = serve_inner(
        profile,
        data_home,
        port,
        network,
        native,
        sandbox,
        &mut handshake,
    )
    .await;
    if let Err(ref error) = result
        && let Some(channel) = handshake.take()
    {
        channel.send_failed(&error.to_string());
    }
    result
}

async fn serve_inner(
    profile: &Profile,
    data_home: &Path,
    port: Option<u16>,
    network: AgentOptions,
    native: NativeOptions,
    sandbox: RendererSandbox,
    handshake: &mut Option<HandshakeChannel>,
) -> io::Result<()> {
    let runtime = profile_runtime_dir(profile.name(), data_home);
    fs::create_dir_all(&runtime)?;
    restrict_dir(&runtime)?;
    let Some(_lock) = acquire_lock(&runtime)? else {
        let existing = wait_for_endpoint(&runtime, ENDPOINT_WAIT_TIMEOUT)?;
        check_port_conflict(profile.name(), port, &existing)?;
        logging::info!(
            target: "daemon",
            "profile {} already has a running daemon on {}:{}",
            profile.name().as_str(),
            existing.host,
            existing.port
        );
        announce_ready(handshake, &existing.to_ready(profile.name()));
        return Ok(());
    };
    remove_endpoint(&runtime);
    logging::debug!(target: "daemon", "runtime dir {}", runtime.display());
    let listener = TcpListener::bind(("127.0.0.1", port.unwrap_or(0)))
        .map_err(|error| io::Error::new(error.kind(), format!("bind failed: {error}")))?;
    let addr = listener.local_addr()?;
    logging::info!(
        target: "daemon",
        "serving profile {} on 127.0.0.1:{}",
        profile.name().as_str(),
        addr.port()
    );
    let browser = Browser::new(BrowserOptions {
        persistence: ProfilePersistence::File {
            data_home: Some(data_home.to_path_buf()),
        },
        profile: profile.clone(),
        network,
        transport: TransportConfig::Native(native),
        carrier: Arc::new(ProcessCarrier::new(sandbox)),
    })
    .map_err(io::Error::from)?;
    if let Err(error) = browser.handle().ensure_renderer_ready().await {
        let _ = browser.close().await;
        return Err(io::Error::other(format!(
            "renderer failed to start: {error}"
        )));
    }
    let initial = match browser.handle().create_tab().await {
        Ok(tab) => tab,
        Err(error) => {
            let _ = browser.close().await;
            return Err(io::Error::other(error.to_string()));
        }
    };
    if let Err(error) = initial.load_html("<!doctype html><title></title>").await {
        let _ = browser.close().await;
        return Err(io::Error::other(error.to_string()));
    }
    let endpoint = DaemonEndpoint {
        pid: std::process::id(),
        host: "127.0.0.1".into(),
        port: addr.port(),
    };
    if let Err(error) = write_endpoint(&runtime, &endpoint) {
        let _ = browser.close().await;
        return Err(error);
    }
    announce_ready(handshake, &endpoint.to_ready(profile.name()));
    let result = serve_http(&listener, browser.handle()).await;
    remove_endpoint(&runtime);
    let close = browser.close().await;
    result.and(close)
}

fn announce_ready(handshake: &mut Option<HandshakeChannel>, ready: &DaemonReady) {
    if let Some(channel) = handshake.take() {
        channel.send_ready(ready);
    } else {
        emit_serialized(ready);
    }
}

pub fn start(
    profile: &Profile,
    data_home: &Path,
    port: Option<u16>,
    serve_args: &[OsString],
) -> io::Result<()> {
    let runtime = profile_runtime_dir(profile.name(), data_home);
    fs::create_dir_all(&runtime)?;
    restrict_dir(&runtime)?;
    let _start = acquire_start_lock(&runtime)?;
    match daemon_state(&runtime, data_home, profile.name())? {
        DaemonState::Running(existing) => {
            check_port_conflict(profile.name(), port, &existing)?;
            let _ = probe_control_status(&existing)?;
            emit_serialized(&existing.to_ready(profile.name()));
            return Ok(());
        }
        DaemonState::Starting => {
            let existing = wait_for_endpoint(&runtime, START_TIMEOUT)?;
            check_port_conflict(profile.name(), port, &existing)?;
            let _ = probe_control_status(&existing)?;
            emit_serialized(&existing.to_ready(profile.name()));
            return Ok(());
        }
        DaemonState::Crashed {
            endpoint,
            crash_log,
        } => {
            remove_endpoint(&runtime);
            match crash_log {
                Some(path) => eprintln!(
                    "warning: daemon for profile '{}' (pid {}) crashed; crash log: {}",
                    profile.name().as_str(),
                    endpoint.pid,
                    path.display()
                ),
                None => eprintln!(
                    "warning: daemon for profile '{}' (pid {}) crashed",
                    profile.name().as_str(),
                    endpoint.pid
                ),
            }
        }
        DaemonState::Stopped => {}
    }
    let mut command = Command::new(std::env::current_exe()?);
    command.args(serve_args).env(HANDSHAKE_ENV, "1");
    detach_command(&mut command);
    spawn_and_await_handshake(command)
}

#[cfg(unix)]
fn spawn_and_await_handshake(mut command: Command) -> io::Result<()> {
    use std::os::fd::OwnedFd;
    use std::os::unix::net::UnixStream;

    let (parent_end, child_end) = UnixStream::pair()?;
    command
        .stdin(Stdio::from(OwnedFd::from(child_end)))
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut child = command.spawn()?;
    parent_end.set_read_timeout(Some(START_TIMEOUT))?;
    let mut reader = io::BufReader::new(parent_end);
    let mut line = String::new();
    match reader.read_line(&mut line) {
        Ok(0) => {
            let status = child.wait()?;
            Err(io::Error::other(format!(
                "daemon exited before completing startup handshake ({status})"
            )))
        }
        Ok(_) => decode_handshake_line(line.trim(), &mut child),
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
            ) =>
        {
            let _ = child.kill();
            let _ = child.wait();
            Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "timed out waiting for daemon to start",
            ))
        }
        Err(error) => {
            let _ = child.kill();
            let _ = child.wait();
            Err(error)
        }
    }
}

#[cfg(not(unix))]
fn spawn_and_await_handshake(mut command: Command) -> io::Result<()> {
    use std::sync::mpsc;

    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = command.spawn()?;
    let Some(stdout) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return Err(io::Error::other("daemon handshake pipe missing"));
    };
    let (ready_tx, ready_rx) = mpsc::channel();
    let _reader = thread::spawn(move || {
        let mut reader = io::BufReader::new(stdout);
        let mut line = String::new();
        let result = reader.read_line(&mut line).map(|_| line);
        let _ = ready_tx.send(result);
    });
    match ready_rx.recv_timeout(START_TIMEOUT) {
        Ok(Ok(line)) if !line.trim().is_empty() => decode_handshake_line(line.trim(), &mut child),
        Ok(Ok(_) | Err(_)) | Err(mpsc::RecvTimeoutError::Disconnected) => {
            let status = child.wait()?;
            Err(io::Error::other(format!(
                "daemon exited before completing startup handshake ({status})"
            )))
        }
        Err(mpsc::RecvTimeoutError::Timeout) => {
            let _ = child.kill();
            let _ = child.wait();
            Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "timed out waiting for daemon to start",
            ))
        }
    }
}

fn decode_handshake_line(trimmed: &str, child: &mut std::process::Child) -> io::Result<()> {
    let parsed: StartHandshake = serde_json::from_str(trimmed)
        .map_err(|error| io::Error::other(format!("invalid daemon startup response: {error}")))?;
    match parsed {
        StartHandshake::Ready(ready) => {
            emit_serialized(&ready);
            Ok(())
        }
        StartHandshake::Failed { message } => {
            let _ = child.wait();
            Err(io::Error::other(message))
        }
    }
}

pub fn status(profile: &Profile, data_home: &Path) -> io::Result<bool> {
    let runtime = profile_runtime_dir(profile.name(), data_home);
    match daemon_state(&runtime, data_home, profile.name())? {
        DaemonState::Stopped => {
            emit_serialized(&stopped_status(profile.name()));
            Ok(false)
        }
        DaemonState::Crashed {
            endpoint,
            crash_log,
        } => {
            let message = match &crash_log {
                Some(path) => format!("daemon crashed; see {}", path.display()),
                None => "daemon crashed".to_owned(),
            };
            emit_serialized(&DaemonStatusOutput {
                running: false,
                state: DaemonStatusState::Crashed,
                ready: Some(false),
                message: Some(message),
                crash_log,
                profile: profile.name().as_str().to_owned(),
                pid: Some(endpoint.pid),
                host: Some(endpoint.host.clone()),
                port: Some(endpoint.port),
                url: Some(endpoint.url()),
            });
            Ok(false)
        }
        DaemonState::Starting => {
            emit_serialized(&DaemonStatusOutput {
                running: true,
                state: DaemonStatusState::Starting,
                ready: Some(false),
                message: Some("daemon is starting".to_owned()),
                crash_log: None,
                profile: profile.name().as_str().to_owned(),
                pid: None,
                host: None,
                port: None,
                url: None,
            });
            Ok(false)
        }
        DaemonState::Running(endpoint) => {
            let (ready, message) = match probe_control_status(&endpoint) {
                Ok(control) => (control.ready, control.message),
                Err(error) => (false, error.to_string()),
            };
            emit_serialized(&DaemonStatusOutput {
                running: true,
                state: DaemonStatusState::Running,
                ready: Some(ready),
                message: Some(message),
                crash_log: None,
                profile: profile.name().as_str().to_owned(),
                pid: Some(endpoint.pid),
                host: Some(endpoint.host.clone()),
                port: Some(endpoint.port),
                url: Some(endpoint.url()),
            });
            Ok(ready)
        }
    }
}

fn stopped_status(profile: &ProfileName) -> DaemonStatusOutput {
    DaemonStatusOutput {
        running: false,
        state: DaemonStatusState::Stopped,
        ready: None,
        message: None,
        crash_log: None,
        profile: profile.as_str().to_owned(),
        pid: None,
        host: None,
        port: None,
        url: None,
    }
}

pub fn stop(profile: &Profile, data_home: &Path) -> io::Result<()> {
    let runtime = profile_runtime_dir(profile.name(), data_home);
    if !runtime.exists() {
        emit_json(&json!({
            "stopped": false,
            "state": "stopped",
            "profile": profile.name().as_str(),
        }));
        return Ok(());
    }
    match daemon_state(&runtime, data_home, profile.name())? {
        DaemonState::Stopped => {
            emit_json(&json!({
                "stopped": false,
                "state": "stopped",
                "profile": profile.name().as_str(),
            }));
            Ok(())
        }
        DaemonState::Crashed {
            endpoint,
            crash_log,
        } => {
            remove_endpoint(&runtime);
            emit_json(&json!({
                "stopped": false,
                "state": "crashed",
                "profile": profile.name().as_str(),
                "pid": endpoint.pid,
                "crash_log": crash_log.as_ref().map(|path| path.display().to_string()),
            }));
            Ok(())
        }
        DaemonState::Starting => {
            if let Some(endpoint) = wait_for_endpoint_while_locked(&runtime, START_TIMEOUT)? {
                stop_live(&runtime, profile.name(), &endpoint)
            } else {
                remove_endpoint(&runtime);
                emit_json(&json!({
                    "stopped": false,
                    "state": "stopped",
                    "profile": profile.name().as_str(),
                }));
                Ok(())
            }
        }
        DaemonState::Running(endpoint) => stop_live(&runtime, profile.name(), &endpoint),
    }
}

fn stop_live(runtime: &Path, profile: &ProfileName, endpoint: &DaemonEndpoint) -> io::Result<()> {
    let _ = request_control_stop(endpoint);
    if wait_for_lock_release(runtime, STOP_GRACE)? {
        finish_stop(runtime, profile, endpoint);
        return Ok(());
    }
    terminate_process(endpoint.pid, TerminateSignal::Graceful)?;
    if wait_for_lock_release(runtime, STOP_KILL_TIMEOUT)? {
        finish_stop(runtime, profile, endpoint);
        return Ok(());
    }
    terminate_process(endpoint.pid, TerminateSignal::Force)?;
    if wait_for_lock_release(runtime, STOP_KILL_TIMEOUT)? {
        finish_stop(runtime, profile, endpoint);
        return Ok(());
    }
    Err(io::Error::new(
        io::ErrorKind::TimedOut,
        format!(
            "daemon for profile '{}' (pid {}) survived SIGTERM and SIGKILL",
            profile.as_str(),
            endpoint.pid
        ),
    ))
}

fn finish_stop(runtime: &Path, profile: &ProfileName, endpoint: &DaemonEndpoint) {
    remove_endpoint(runtime);
    emit_json(&json!({
        "stopped": true,
        "state": "stopped",
        "profile": profile.as_str(),
        "pid": endpoint.pid,
    }));
}

fn wait_for_lock_release(runtime: &Path, timeout: Duration) -> io::Result<bool> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(lock) = acquire_lock(runtime)? {
            drop(lock);
            return Ok(true);
        }
        if Instant::now() >= deadline {
            return Ok(false);
        }
        thread::sleep(Duration::from_millis(20));
    }
}

fn wait_for_endpoint_while_locked(
    runtime: &Path,
    timeout: Duration,
) -> io::Result<Option<DaemonEndpoint>> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(lock) = acquire_lock(runtime)? {
            drop(lock);
            return Ok(None);
        }
        match read_endpoint(runtime) {
            Ok(endpoint) => return Ok(Some(endpoint)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        if Instant::now() >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                format!(
                    "daemon is starting but published no endpoint within {}s",
                    timeout.as_secs()
                ),
            ));
        }
        thread::sleep(Duration::from_millis(20));
    }
}

#[cfg(unix)]
fn terminate_process(pid: u32, signal: TerminateSignal) -> io::Result<()> {
    let pid = i32::try_from(pid)
        .ok()
        .and_then(rustix::process::Pid::from_raw)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid pid"))?;
    let signal = match signal {
        TerminateSignal::Graceful => rustix::process::Signal::TERM,
        TerminateSignal::Force => rustix::process::Signal::KILL,
    };
    match rustix::process::kill_process(pid, signal) {
        Ok(()) | Err(rustix::io::Errno::SRCH) => Ok(()),
        Err(error) => Err(error.into()),
    }
}

#[cfg(windows)]
fn terminate_process(pid: u32, _signal: TerminateSignal) -> io::Result<()> {
    const PROCESS_NOT_FOUND: i32 = 128;
    let status = Command::new("taskkill")
        .args(["/PID", &pid.to_string(), "/F"])
        .status()?;
    if status.success() || status.code() == Some(PROCESS_NOT_FOUND) {
        return Ok(());
    }
    Err(io::Error::other(format!(
        "taskkill failed for pid {pid}: {status}"
    )))
}

#[cfg(unix)]
fn detach_command(command: &mut Command) {
    use std::os::unix::process::CommandExt as _;
    command.process_group(0);
}

#[cfg(windows)]
fn detach_command(command: &mut Command) {
    use std::os::windows::process::CommandExt as _;
    const DETACHED_PROCESS: u32 = 0x0000_0008;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    command.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
}

#[cfg(not(any(unix, windows)))]
fn detach_command(_command: &mut Command) {}

fn emit_serialized<T: Serialize>(value: &T) {
    if let Ok(line) = serde_json::to_string(value) {
        let stdout = io::stdout();
        let mut out = stdout.lock();
        let _ = writeln!(out, "{line}");
        let _ = out.flush();
    }
}

fn emit_json(value: &Value) {
    let stdout = io::stdout();
    let mut out = stdout.lock();
    let _ = writeln!(out, "{value}");
    let _ = out.flush();
}

fn check_port_conflict(
    profile: &ProfileName,
    requested: Option<u16>,
    existing: &DaemonEndpoint,
) -> io::Result<()> {
    if let Some(port) = requested
        && port != 0
        && port != existing.port
    {
        return Err(io::Error::new(
            io::ErrorKind::AddrInUse,
            format!(
                "profile '{}' is already running on {}:{} (stop it first or use --profile <NAME>)",
                profile.as_str(),
                existing.host,
                existing.port
            ),
        ));
    }
    Ok(())
}

fn control_http_request(
    endpoint: &DaemonEndpoint,
    method: &str,
    path: &str,
) -> io::Result<Vec<u8>> {
    let addr = endpoint.addr()?;
    let mut stream = TcpStream::connect_timeout(&addr, PROBE_TIMEOUT)?;
    stream.set_read_timeout(Some(PROBE_TIMEOUT))?;
    stream.set_write_timeout(Some(PROBE_TIMEOUT))?;
    write!(
        stream,
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    )?;
    let mut response = Vec::new();
    stream.read_to_end(&mut response)?;
    let split = response
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "invalid control response"))?;
    Ok(response[split + 4..].to_vec())
}

fn probe_control_status(endpoint: &DaemonEndpoint) -> io::Result<ControlStatus> {
    let body = control_http_request(endpoint, "GET", CONTROL_STATUS_PATH)?;
    serde_json::from_slice(&body)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, format!("{error}")))
}

fn request_control_stop(endpoint: &DaemonEndpoint) -> io::Result<()> {
    let _ = control_http_request(endpoint, "POST", CONTROL_STOP_PATH)?;
    Ok(())
}

#[derive(Clone)]
struct CombinedRouter {
    browser: BrowserHandle,
    shutdown: Shutdown,
    cdp: cdp::Router,
    webdriver: webdriver::Router,
}

async fn serve_http(listener: &TcpListener, browser: &BrowserHandle) -> io::Result<()> {
    let bound = listener.local_addr()?;
    let shutdown = Shutdown::new();
    spawn_signal_watcher(shutdown.clone());
    let router = CombinedRouter {
        browser: browser.clone(),
        shutdown: shutdown.clone(),
        cdp: cdp::Router::new(browser.clone(), bound, shutdown.clone()),
        webdriver: webdriver::Router::with_endpoint(browser.clone(), bound, shutdown.clone()),
    };
    server::serve(listener, shutdown, router, serve_request).await
}

fn spawn_signal_watcher(shutdown: Shutdown) {
    tokio::spawn(async move {
        #[cfg(unix)]
        {
            use tokio::signal::unix::{SignalKind, signal};
            let mut term = signal(SignalKind::terminate()).ok();
            tokio::select! {
                _ = tokio::signal::ctrl_c() => shutdown.request(),
                () = async {
                    if let Some(ref mut stream) = term {
                        let _ = stream.recv().await;
                    } else {
                        std::future::pending::<()>().await;
                    }
                } => shutdown.request(),
                () = shutdown.wait() => {}
            }
        }
        #[cfg(not(unix))]
        {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => shutdown.request(),
                () = shutdown.wait() => {}
            }
        }
    });
}

async fn serve_request(request: Request, router: CombinedRouter) -> Response {
    match request.uri().path() {
        CONTROL_STATUS_PATH => serve_control_status(&request, &router.browser).await,
        CONTROL_STOP_PATH => serve_control_stop(&request, &router.shutdown),
        path if is_webdriver_path(path) => router.webdriver.handle(request).await,
        _ => router.cdp.handle(request).await,
    }
}

fn check_control_guards(request: &Request) -> Option<Response> {
    if !server::is_loopback_host(request) {
        return Some(server::text(
            StatusCode::FORBIDDEN,
            "non-loopback Host header rejected",
        ));
    }
    if server::has_origin(request) {
        return Some(server::text(
            StatusCode::FORBIDDEN,
            "Origin header rejected",
        ));
    }
    if server::has_browser_fetch_metadata(request) {
        return Some(server::text(
            StatusCode::FORBIDDEN,
            "Sec-Fetch-* header rejected",
        ));
    }
    None
}

async fn serve_control_status(request: &Request, browser: &BrowserHandle) -> Response {
    if let Some(rejected) = check_control_guards(request) {
        return rejected;
    }
    if request.method() != Method::GET && request.method() != Method::HEAD {
        return server::method_not_allowed("GET,HEAD");
    }
    let status = control_status(browser.renderer_health().await);
    match serde_json::to_value(&status) {
        Ok(value) => server::json(StatusCode::OK, &value),
        Err(_) => server::text(StatusCode::INTERNAL_SERVER_ERROR, "status encode failed"),
    }
}

fn control_status(state: RendererState) -> ControlStatus {
    match state {
        RendererState::Live | RendererState::Starting => ControlStatus {
            ready: true,
            message: "ready".to_owned(),
        },
        RendererState::NoneLive => ControlStatus {
            ready: false,
            message: "no live renderer".to_owned(),
        },
        RendererState::Failed(error) => ControlStatus {
            ready: false,
            message: error.to_string(),
        },
    }
}

fn serve_control_stop(request: &Request, shutdown: &Shutdown) -> Response {
    if let Some(rejected) = check_control_guards(request) {
        return rejected;
    }
    if request.method() != Method::POST {
        return server::method_not_allowed("POST");
    }
    shutdown.request();
    server::json(StatusCode::OK, &json!({ "stopping": true }))
}

fn is_webdriver_path(path: &str) -> bool {
    matches!(
        path.split('/').find(|segment| !segment.is_empty()),
        Some("status" | "session")
    )
}

fn profile_runtime_dir(name: &ProfileName, data_home: &Path) -> PathBuf {
    if let Some(dir) = env_runtime_dir() {
        return dir.join("tinybrowser").join(name.as_str());
    }
    data_home
        .join("tinybrowser")
        .join("run")
        .join(name.as_str())
}

pub(crate) fn profile_log_file(name: &ProfileName, data_home: &Path) -> PathBuf {
    data_home
        .join("tinybrowser")
        .join("logs")
        .join(format!("{}.log", name.as_str()))
}

fn daemon_state(
    runtime: &Path,
    data_home: &Path,
    profile: &ProfileName,
) -> io::Result<DaemonState> {
    if !runtime.exists() {
        return Ok(DaemonState::Stopped);
    }
    match acquire_lock(runtime)? {
        Some(lock) => {
            drop(lock);
            match read_endpoint(runtime) {
                Ok(endpoint) => {
                    let log = profile_log_file(profile, data_home);
                    let crash_log = log.exists().then_some(log);
                    Ok(DaemonState::Crashed {
                        endpoint,
                        crash_log,
                    })
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(DaemonState::Stopped),
                Err(error) => Err(error),
            }
        }
        None => match read_endpoint(runtime) {
            Ok(endpoint) => Ok(DaemonState::Running(endpoint)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(DaemonState::Starting),
            Err(error) => Err(error),
        },
    }
}

fn env_runtime_dir() -> Option<PathBuf> {
    std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

fn acquire_lock(runtime: &Path) -> io::Result<Option<File>> {
    let path = runtime.join("lock");
    let file = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(&path)?;
    restrict_file(&path)?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(error)) => Err(error),
    }
}

fn acquire_start_lock(runtime: &Path) -> io::Result<File> {
    let path = runtime.join("start.lock");
    let file = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(&path)?;
    restrict_file(&path)?;
    let deadline = Instant::now() + START_LOCK_TIMEOUT;
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(file),
            Err(TryLockError::WouldBlock) if Instant::now() < deadline => {
                thread::sleep(Duration::from_millis(20));
            }
            Err(TryLockError::WouldBlock) => {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    format!(
                        "another daemon start held the profile startup lock for {}s",
                        START_LOCK_TIMEOUT.as_secs()
                    ),
                ));
            }
            Err(TryLockError::Error(error)) => return Err(error),
        }
    }
}

fn read_endpoint(runtime: &Path) -> io::Result<DaemonEndpoint> {
    let path = runtime.join("daemon.json");
    let text = fs::read_to_string(&path)?;
    serde_json::from_str(&text)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, format!("{error}")))
}

fn wait_for_endpoint(runtime: &Path, timeout: Duration) -> io::Result<DaemonEndpoint> {
    let deadline = Instant::now() + timeout;
    loop {
        match read_endpoint(runtime) {
            Ok(endpoint) => return Ok(endpoint),
            Err(error) if Instant::now() >= deadline => return Err(error),
            Err(_) => thread::sleep(Duration::from_millis(20)),
        }
    }
}

fn remove_endpoint(runtime: &Path) {
    let _ = fs::remove_file(runtime.join("daemon.json"));
}

fn restrict_dir(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
    Ok(())
}

fn restrict_file(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
    Ok(())
}

fn write_endpoint(runtime: &Path, endpoint: &DaemonEndpoint) -> io::Result<()> {
    let path = runtime.join("daemon.json");
    let tmp = runtime.join(format!("daemon.{}.tmp", endpoint.pid));
    let body = serde_json::to_string(endpoint)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, format!("{error}")))?;
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let write_result = (|| -> io::Result<()> {
        let mut file = options.open(&tmp)?;
        restrict_file(&tmp)?;
        file.write_all(body.as_bytes())?;
        file.sync_all()?;
        fs::rename(&tmp, &path)?;
        restrict_file(&path)
    })();
    if let Err(error) = write_result {
        let _removed = fs::remove_file(&tmp);
        return Err(error);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(prefix: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "tinybrowser-{prefix}-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_nanos()
            ));
            std::fs::create_dir_all(&dir).expect("temp dir");
            Self(dir)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn endpoint() -> DaemonEndpoint {
        DaemonEndpoint {
            pid: 4242,
            host: "127.0.0.1".to_owned(),
            port: 4242,
        }
    }

    #[test]
    fn profile_lock_is_exclusive() {
        let dir = TempDir::new("daemon-lock");
        let runtime = dir.path().join("run");
        std::fs::create_dir_all(&runtime).expect("runtime");
        let first = acquire_lock(&runtime).expect("lock").expect("first lock");
        assert!(
            acquire_lock(&runtime).expect("second lock").is_none(),
            "a second daemon must not take the held profile lock"
        );
        drop(first);
        assert!(
            acquire_lock(&runtime).expect("third lock").is_some(),
            "the profile lock must be reusable after release"
        );
    }

    #[test]
    fn endpoint_without_a_held_lock_is_a_crash() {
        let dir = TempDir::new("daemon-crashed");
        let runtime = dir.path().join("run");
        let data = dir.path().join("data");
        std::fs::create_dir_all(&runtime).expect("runtime");
        std::fs::create_dir_all(&data).expect("data");
        write_endpoint(&runtime, &endpoint()).expect("endpoint");
        let name = Profile::default_named().name().clone();
        let log = profile_log_file(&name, &data);
        std::fs::create_dir_all(log.parent().expect("log parent")).expect("log dir");
        std::fs::write(&log, "crash\n").expect("log");
        match daemon_state(&runtime, &data, &name).expect("state") {
            DaemonState::Crashed {
                endpoint: crashed,
                crash_log,
            } => {
                assert_eq!(crashed.pid, endpoint().pid);
                assert_eq!(crash_log.as_ref(), Some(&log));
            }
            other => panic!("expected crashed, got {other:?}"),
        }
    }

    #[test]
    fn held_lock_with_an_endpoint_is_running() {
        let dir = TempDir::new("daemon-running");
        let runtime = dir.path().join("run");
        let data = dir.path().join("data");
        std::fs::create_dir_all(&runtime).expect("runtime");
        std::fs::create_dir_all(&data).expect("data");
        let lock = acquire_lock(&runtime).expect("lock").expect("held");
        write_endpoint(&runtime, &endpoint()).expect("endpoint");
        let name = Profile::default_named().name().clone();
        match daemon_state(&runtime, &data, &name).expect("state") {
            DaemonState::Running(running) => assert_eq!(running.pid, endpoint().pid),
            other => panic!("expected running, got {other:?}"),
        }
        drop(lock);
    }

    #[test]
    fn held_lock_without_an_endpoint_is_starting() {
        let dir = TempDir::new("daemon-starting");
        let runtime = dir.path().join("run");
        let data = dir.path().join("data");
        std::fs::create_dir_all(&runtime).expect("runtime");
        std::fs::create_dir_all(&data).expect("data");
        let lock = acquire_lock(&runtime).expect("lock").expect("held");
        let name = Profile::default_named().name().clone();
        match daemon_state(&runtime, &data, &name).expect("state") {
            DaemonState::Starting => {}
            other => panic!("expected starting, got {other:?}"),
        }
        drop(lock);
    }

    #[test]
    fn no_live_renderer_is_not_ready() {
        let status = control_status(RendererState::NoneLive);
        assert!(!status.ready);
        assert_eq!(status.message, "no live renderer");
    }
}
