use std::future::Future;
use std::io;
use std::pin::Pin;
use std::process::Stdio;

use tokio::io::AsyncBufReadExt;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::process::{Child, Command};
use tokio::sync::watch;

use crate::carrier::{FRAME_CAPACITY, RendererCarrier, RendererLink};
use crate::exchange::{self, Frame, Lane, RequestId};
use crate::sandbox::RendererSandbox;
use crate::wire::{FromRenderer, ToRenderer};

pub(crate) mod channel;

const MAX_STDERR_LINE_BYTES: usize = 16 * 1024;

pub struct ProcessCarrierOptions {
    pub sandbox: RendererSandbox,
    pub process_limit: usize,
    pub fonts: renderer::FontConfig,
    pub env: Vec<(String, String)>,
    pub log_level: logging::Level,
}

pub struct ProcessCarrier {
    options: ProcessCarrierOptions,
}

impl ProcessCarrier {
    #[must_use]
    pub fn new(options: ProcessCarrierOptions) -> Self {
        if options.sandbox == RendererSandbox::Disabled {
            logging::warn!(
                target: "browser::sandbox",
                "renderer OS sandbox disabled via --no-sandbox"
            );
        }
        Self { options }
    }
}

impl RendererCarrier for ProcessCarrier {
    fn renderer_limit(&self) -> usize {
        self.options.process_limit
    }

    fn spawn(
        &self,
        kill: watch::Receiver<bool>,
    ) -> Pin<Box<dyn Future<Output = io::Result<RendererLink>> + Send + '_>> {
        let options = &self.options;
        Box::pin(async move {
            let SpawnedRenderer {
                mut child,
                reader,
                writer,
                #[cfg(windows)]
                job,
            } = spawn_transport(options)?;
            let Some(stderr) = child.stderr.take() else {
                let _ = child.start_kill();
                return Err(io::Error::other("renderer stderr missing"));
            };
            let (to_renderer, to_renderer_rx) = exchange::pair(FRAME_CAPACITY, FRAME_CAPACITY);
            let (from_renderer_tx, from_renderer) = exchange::pair(FRAME_CAPACITY, FRAME_CAPACITY);
            let (broken, broken_rx) = watch::channel(false);
            let tasks = vec![
                rt::spawn(forward_stderr(stderr)),
                rt::spawn(write_frames(
                    to_renderer_rx,
                    writer,
                    kill.clone(),
                    broken.clone(),
                )),
                rt::spawn(read_frames(reader, from_renderer_tx, broken.clone())),
                rt::spawn(child_task(
                    child,
                    kill,
                    broken,
                    #[cfg(windows)]
                    job,
                )),
            ];
            Ok(RendererLink {
                to_renderer,
                from_renderer,
                broken: broken_rx,
                tasks,
                services: None,
            })
        })
    }
}

async fn write_frames(
    mut frames: exchange::Receiver<ToRenderer>,
    mut writer: Box<dyn AsyncWrite + Send + Unpin>,
    mut kill: watch::Receiver<bool>,
    broken: watch::Sender<bool>,
) {
    loop {
        let message = tokio::select! {
            biased;
            message = frames.recv() => match message {
                Some(message) => message,
                None => return,
            },
            () = wait_signal(&mut kill) => return,
        };
        if write_to_renderer(&mut *writer, &message).await.is_err() {
            let _ = broken.send(true);
            return;
        }
    }
}

async fn write_to_renderer<W>(writer: &mut W, message: &ToRenderer) -> io::Result<()>
where
    W: AsyncWrite + Unpin + ?Sized,
{
    match message {
        Frame::RequestChunk { id, bytes } => {
            channel::write_frame_async(writer, channel::FrameKind::RequestChunk, id.get(), bytes)
                .await
        }
        Frame::ResponseChunk { id, bytes } => {
            channel::write_frame_async(writer, channel::FrameKind::ResponseChunk, id.get(), bytes)
                .await
        }
        _ => channel::write_control_async(writer, message).await,
    }
}

async fn read_frames(
    mut reader: Box<dyn AsyncRead + Send + Unpin>,
    frames: exchange::Sender<FromRenderer>,
    broken: watch::Sender<bool>,
) {
    let mut buffer = Vec::new();
    loop {
        let frame = match channel::read_frame_async(&mut *reader, &mut buffer).await {
            Ok(Some(frame)) => frame,
            Ok(None) => break,
            Err(error) => {
                logging::error!(target: "browser::link", "bad renderer message: {error}");
                break;
            }
        };
        let message = match frame.kind {
            channel::FrameKind::Control => match channel::decode_control::<FromRenderer>(&buffer) {
                Ok(message) => message,
                Err(error) => {
                    logging::error!(target: "browser::link", "bad renderer message: {error}");
                    break;
                }
            },
            channel::FrameKind::RequestChunk => Frame::RequestChunk {
                id: RequestId::new(frame.request),
                bytes: std::mem::take(&mut buffer),
            },
            channel::FrameKind::ResponseChunk => Frame::ResponseChunk {
                id: RequestId::new(frame.request),
                bytes: std::mem::take(&mut buffer),
            },
        };
        let queue = message.queue();
        if frames.send(message, queue).await.is_err() {
            break;
        }
    }
    let _ = broken.send(true);
}

async fn wait_signal(signal: &mut watch::Receiver<bool>) {
    loop {
        if *signal.borrow_and_update() {
            return;
        }
        if signal.changed().await.is_err() {
            return;
        }
    }
}

async fn read_bounded_line<R: tokio::io::AsyncBufRead + Unpin>(
    reader: &mut R,
    out: &mut Vec<u8>,
) -> io::Result<Option<bool>> {
    out.clear();
    let mut saw_any = false;
    let mut truncated = false;
    loop {
        let available = reader.fill_buf().await?;
        if available.is_empty() {
            return Ok(saw_any.then_some(truncated));
        }
        saw_any = true;
        let newline = available.iter().position(|&b| b == b'\n');
        let take = newline.map_or(available.len(), |pos| pos + 1);
        let remaining = MAX_STDERR_LINE_BYTES.saturating_sub(out.len());
        let copy = take.min(remaining);
        out.extend_from_slice(&available[..copy]);
        if take > copy {
            truncated = true;
        }
        reader.consume(take);
        if newline.is_some() {
            return Ok(Some(truncated));
        }
    }
}

async fn forward_stderr(stderr: tokio::process::ChildStderr) {
    let mut reader = tokio::io::BufReader::new(stderr);
    let mut bytes = Vec::new();
    while let Ok(Some(truncated)) = read_bounded_line(&mut reader, &mut bytes).await {
        let text = String::from_utf8_lossy(&bytes);
        if truncated {
            logging::log_forwarded(&format!("{text} [truncated]\n"));
        } else {
            logging::log_forwarded(&text);
        }
    }
}

struct SpawnedRenderer {
    child: Child,
    reader: Box<dyn AsyncRead + Send + Unpin>,
    writer: Box<dyn AsyncWrite + Send + Unpin>,
    #[cfg(windows)]
    job: Option<crate::native::child::sandbox::ProcessJob>,
}

#[cfg(unix)]
fn spawn_transport(options: &ProcessCarrierOptions) -> io::Result<SpawnedRenderer> {
    let mut command = renderer_command(options)?;
    let (host, child_end) = std::os::unix::net::UnixStream::pair()?;
    command
        .stdin(Stdio::from(std::os::fd::OwnedFd::from(child_end)))
        .stdout(Stdio::null());
    let child = command.spawn()?;
    let writer_std = host.try_clone()?;
    host.set_nonblocking(true)?;
    writer_std.set_nonblocking(true)?;
    let reader = tokio::net::UnixStream::from_std(host)?;
    let writer = tokio::net::UnixStream::from_std(writer_std)?;
    Ok(SpawnedRenderer {
        child,
        reader: Box::new(reader),
        writer: Box::new(writer),
    })
}

#[cfg(not(unix))]
fn spawn_transport(options: &ProcessCarrierOptions) -> io::Result<SpawnedRenderer> {
    let mut command = renderer_command(options)?;
    command.stdin(Stdio::piped()).stdout(Stdio::piped());
    let mut child = command.spawn()?;
    #[cfg(windows)]
    let job = match child
        .raw_handle()
        .ok_or_else(|| io::Error::other("renderer process handle missing"))
        .and_then(|handle| {
            crate::native::child::sandbox::ProcessJob::assign(handle, options.sandbox)
        }) {
        Ok(job) => Some(job),
        Err(error) => {
            let _ = child.start_kill();
            return Err(error);
        }
    };
    let Some(stdin) = child.stdin.take() else {
        let _ = child.start_kill();
        return Err(io::Error::other("renderer stdin missing"));
    };
    let Some(stdout) = child.stdout.take() else {
        let _ = child.start_kill();
        return Err(io::Error::other("renderer stdout missing"));
    };
    Ok(SpawnedRenderer {
        child,
        reader: Box::new(stdout),
        writer: Box::new(stdin),
        #[cfg(windows)]
        job,
    })
}

fn renderer_command(options: &ProcessCarrierOptions) -> io::Result<Command> {
    let mut command = Command::new(std::env::current_exe()?);
    command.arg("--renderer");
    match options.sandbox {
        RendererSandbox::Enabled => {}
        RendererSandbox::Disabled => {
            command.arg("--no-sandbox");
        }
    }
    if let Some(path) = &options.fonts.config_file {
        command.arg("--renderer-font-config").arg(path);
    }
    if let Some(dirs) = &options.fonts.dirs {
        for dir in dirs {
            command.arg("--renderer-font-dir").arg(dir);
        }
        command.arg("--renderer-font-dirs-override");
    }
    for dir in &options.fonts.user_dirs {
        command.arg("--renderer-font-user-dir").arg(dir);
    }
    command
        .env_clear()
        .env("TINYBROWSER_LOG", options.log_level.as_str())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    command.process_group(0);
    for (key, value) in &options.env {
        command.env(key, value);
    }
    Ok(command)
}

async fn child_task(
    mut child: Child,
    mut kill: watch::Receiver<bool>,
    broken: watch::Sender<bool>,
    #[cfg(windows)] _job: Option<crate::native::child::sandbox::ProcessJob>,
) {
    let mut broken_rx = broken.subscribe();
    let status = tokio::select! {
        biased;
        () = wait_signal(&mut kill) => None,
        () = wait_signal(&mut broken_rx) => None,
        status = child.wait() => Some(status),
    };
    match status {
        None => {
            let _ = child.start_kill();
            let _ = child.wait().await;
        }
        Some(Ok(status)) if status.success() => {}
        Some(Ok(status)) => {
            logging::error!(target: "browser::link", "renderer exited: {status}");
        }
        Some(Err(error)) => {
            logging::error!(target: "browser::link", "renderer wait failed: {error}");
        }
    }
    let _ = broken.send(true);
}

#[cfg(test)]
mod tests {
    use super::MAX_STDERR_LINE_BYTES;
    use super::read_bounded_line;

    #[tokio::test]
    async fn read_bounded_line_caps_unbounded_stderr_and_recovers() {
        let mut input = vec![b'a'; MAX_STDERR_LINE_BYTES + 4096];
        input.push(b'\n');
        input.extend_from_slice(b"next line\n");
        let mut reader = tokio::io::BufReader::new(std::io::Cursor::new(input));
        let mut buf = Vec::new();
        assert_eq!(
            read_bounded_line(&mut reader, &mut buf)
                .await
                .expect("first line"),
            Some(true)
        );
        assert_eq!(buf.len(), MAX_STDERR_LINE_BYTES);
        assert_eq!(
            read_bounded_line(&mut reader, &mut buf)
                .await
                .expect("second line"),
            Some(false)
        );
        assert_eq!(buf, b"next line\n");
        assert_eq!(
            read_bounded_line(&mut reader, &mut buf).await.expect("eof"),
            None
        );
    }
}
