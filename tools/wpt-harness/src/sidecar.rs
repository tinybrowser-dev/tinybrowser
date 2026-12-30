use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use bytes::Bytes;
use http_body::Frame;
use http_body_util::BodyExt as _;
use net::{NetError, RequestBody, SocketSlot, TransportError, WireBody, WireRequest};
use tokio::sync::{mpsc, oneshot};
use url::Url;

const SIDECAR_TIMEOUT: Duration = Duration::from_secs(10);

const BODY_CHUNK_BYTES: usize = 64 * 1024;

pub const H2_PORT: u16 = 9000;

const QUEUED_BODY_CHUNKS: usize = 4;

#[derive(Clone, Copy, Debug)]
pub struct Sidecar {
    address: SocketAddr,
}

pub struct SidecarResponse {
    pub status: u16,
    pub headers: net::HeaderMap,
    pub body: WireBody,
}

// https://fetch.spec.whatwg.org/#concept-body-stream
struct SidecarBody {
    chunks: mpsc::Receiver<Result<Bytes, NetError>>,
    slot: Option<SocketSlot>,
}

impl http_body::Body for SidecarBody {
    type Data = Bytes;
    type Error = NetError;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, NetError>>> {
        let chunk = std::task::ready!(self.chunks.poll_recv(context));
        if !matches!(chunk, Some(Ok(_))) {
            self.slot = None;
        }
        Poll::Ready(chunk.map(|chunk| chunk.map(Frame::data)))
    }
}

struct ResponseHead {
    status: u16,
    headers: net::HeaderMap,
    framing: BodyFraming,
}

// https://httpwg.org/specs/rfc9112.html#message.body.length
#[derive(Clone)]
enum BodyFraming {
    Empty,
    Chunked,
    Length(u64),
    UntilClose,
}

impl Sidecar {
    #[must_use]
    pub fn new(address: SocketAddr) -> Self {
        Self { address }
    }

    fn connect_and_send(
        &self,
        request: &WireRequest,
        body: Option<&Bytes>,
    ) -> Result<BufReader<DeadlineStream>, NetError> {
        let deadline = Instant::now() + SIDECAR_TIMEOUT;
        let mut stream = TcpStream::connect_timeout(&self.address, SIDECAR_TIMEOUT)
            .map_err(|error| transport(&format!("sidecar connect: {error}")))?;
        stream
            .set_write_timeout(Some(SIDECAR_TIMEOUT))
            .map_err(|error| transport(&format!("sidecar timeout: {error}")))?;
        let head = request_head(request, body);
        stream
            .write_all(&head)
            .map_err(|error| transport(&format!("sidecar write: {error}")))?;
        if let Some(body) = body {
            stream
                .write_all(body)
                .map_err(|error| transport(&format!("sidecar write: {error}")))?;
        }
        stream
            .flush()
            .map_err(|error| transport(&format!("sidecar flush: {error}")))?;
        Ok(BufReader::new(DeadlineStream { stream, deadline }))
    }

    fn exchange_blocking(
        &self,
        request: &WireRequest,
        request_body: Option<&Bytes>,
        head: oneshot::Sender<Result<ResponseHead, NetError>>,
        body: &mpsc::Sender<Result<Bytes, NetError>>,
    ) {
        let sent = self.connect_and_send(request, request_body);
        let received = sent.and_then(|mut reader| {
            let received = read_head(&mut reader, request)?;
            Ok((reader, received))
        });
        let (mut reader, received) = match received {
            Ok(received) => received,
            Err(error) => {
                let _ = head.send(Err(error));
                return;
            }
        };
        let framing = received.framing.clone();
        if head.send(Ok(received)).is_err() {
            return;
        }
        if let Err(error) = send_body(&mut reader, &framing, body) {
            let _ = body.blocking_send(Err(error));
        }
    }

    // https://fetch.spec.whatwg.org/#concept-fetch — a wptserve handler may block for its whole client timeout, and the browser's runtime is single-threaded, so the socket is only read on a blocking thread, which stops when the browser drops the body.
    pub async fn exchange(
        &self,
        request: WireRequest,
        request_body: Option<Bytes>,
        slot: Option<SocketSlot>,
    ) -> Result<SidecarResponse, NetError> {
        let sidecar = *self;
        let (head, received) = oneshot::channel();
        let (sender, chunks) = mpsc::channel(QUEUED_BODY_CHUNKS);
        let _thread = tokio::task::spawn_blocking(move || {
            sidecar.exchange_blocking(&request, request_body.as_ref(), head, &sender);
        });
        let head = received
            .await
            .map_err(|error| transport(&format!("sidecar thread: {error}")))??;
        let body = match head.framing {
            BodyFraming::Empty | BodyFraming::Length(0) => http_body_util::Empty::new()
                .map_err(|never| match never {})
                .boxed_unsync(),
            BodyFraming::Chunked | BodyFraming::Length(_) | BodyFraming::UntilClose => {
                SidecarBody { chunks, slot }.boxed_unsync()
            }
        };
        Ok(SidecarResponse {
            status: head.status,
            headers: head.headers,
            body,
        })
    }
}

// https://fetch.spec.whatwg.org/#concept-http-network-fetch — a body with a null source is a network error on an HTTP/1.x connection, and wptserve speaks HTTP/2 only on its own port.
pub async fn read_request_body(
    url: &Url,
    body: Option<RequestBody>,
) -> Result<Option<Bytes>, NetError> {
    match body {
        None => Ok(None),
        Some(RequestBody::Bytes(bytes)) => Ok(Some(bytes)),
        Some(RequestBody::Stream(stream)) if url.port() == Some(H2_PORT) => {
            let body = stream
                .into_body()
                .collect()
                .await
                .map_err(|error| transport(&error.to_string()))?;
            Ok(Some(body.to_bytes()))
        }
        Some(RequestBody::Stream(_)) => Err(transport("a streamed request body needs HTTP/2")),
    }
}

fn request_head(request: &WireRequest, body: Option<&Bytes>) -> Vec<u8> {
    let mut target = request.url.path().to_owned();
    if let Some(query) = request.url.query() {
        target.push('?');
        target.push_str(query);
    }
    let host = request.url.host_str().unwrap_or("web-platform.test");
    let host = match request.url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_owned(),
    };
    let mut out = Vec::new();
    let _ = write!(out, "{} {target} HTTP/1.1\r\n", request.method);
    let _ = write!(out, "Host: {host}\r\n");
    let _ = write!(out, "X-WPT-Scheme: {}\r\n", request.url.scheme());
    for (name, value) in request.headers.iter() {
        if matches!(
            name.to_ascii_lowercase().as_str(),
            "host" | "connection" | "content-length" | "transfer-encoding"
        ) {
            continue;
        }
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(b": ");
        out.extend_from_slice(value);
        out.extend_from_slice(b"\r\n");
    }
    let _ = write!(out, "Connection: close\r\n");
    match body {
        Some(body) => {
            let _ = write!(out, "Content-Length: {}\r\n\r\n", body.len());
        }
        None => out.extend_from_slice(b"\r\n"),
    }
    out
}

// https://fetch.spec.whatwg.org/#concept-fetch — a host handler may never finish, and a read timeout is per call, so every read carries the exchange's absolute deadline.
struct DeadlineStream {
    stream: TcpStream,
    deadline: Instant,
}

impl Read for DeadlineStream {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let now = Instant::now();
        if now >= self.deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "sidecar deadline elapsed",
            ));
        }
        // https://man7.org/linux/man-pages/man7/socket.7.html — SO_RCVTIMEO of zero means no timeout, so the remaining budget never rounds down to it.
        self.stream
            .set_read_timeout(Some((self.deadline - now).max(Duration::from_millis(1))))?;
        self.stream.read(buffer)
    }
}

fn read_head(reader: &mut impl BufRead, request: &WireRequest) -> Result<ResponseHead, NetError> {
    let status_line = read_line(reader)?;
    let status = status_line
        .as_bytes()
        .split(|byte| *byte == b' ')
        .nth(1)
        .and_then(|code| std::str::from_utf8(code).ok())
        .and_then(|code| code.parse::<u16>().ok())
        .ok_or_else(|| transport("sidecar sent no status line"))?;
    let mut headers = net::HeaderMap::new();
    let mut chunked = false;
    let mut content_length = None;
    loop {
        let line = read_line(reader)?;
        if line.is_empty() {
            break;
        }
        let Some((name, value)) = split_header(line.as_bytes()) else {
            return Err(transport("sidecar sent a malformed header"));
        };
        let lower = name.to_ascii_lowercase();
        if lower == "transfer-encoding" && value.eq_ignore_ascii_case("chunked") {
            chunked = true;
        } else if lower == "content-length" {
            content_length = value.trim().parse::<u64>().ok();
        }
        headers
            .append_response(&name, value.as_bytes().to_vec())
            .map_err(|_| transport("sidecar sent an invalid header"))?;
    }
    let framing = if request.method.as_str() == "HEAD" || matches!(status, 100..=199 | 204 | 304) {
        BodyFraming::Empty
    } else if chunked {
        BodyFraming::Chunked
    } else {
        content_length.map_or(BodyFraming::UntilClose, BodyFraming::Length)
    };
    Ok(ResponseHead {
        status,
        headers,
        framing,
    })
}

fn send_body(
    reader: &mut impl BufRead,
    framing: &BodyFraming,
    body: &mpsc::Sender<Result<Bytes, NetError>>,
) -> Result<(), NetError> {
    match framing {
        BodyFraming::Empty => Ok(()),
        BodyFraming::Chunked => send_chunked(reader, body),
        BodyFraming::Length(length) => {
            let _open = send_exactly(reader, *length, body)?;
            Ok(())
        }
        BodyFraming::UntilClose => loop {
            let chunk = read_chunk(reader, BODY_CHUNK_BYTES)?;
            if chunk.is_empty() || body.blocking_send(Ok(chunk)).is_err() {
                return Ok(());
            }
        },
    }
}

fn read_chunk(reader: &mut impl BufRead, limit: usize) -> Result<Bytes, NetError> {
    let mut chunk = vec![0; limit.min(BODY_CHUNK_BYTES)];
    let read = reader
        .read(&mut chunk)
        .map_err(|error| transport(&format!("sidecar body: {error}")))?;
    chunk.truncate(read);
    Ok(Bytes::from(chunk))
}

fn send_exactly(
    reader: &mut impl BufRead,
    length: u64,
    body: &mpsc::Sender<Result<Bytes, NetError>>,
) -> Result<bool, NetError> {
    let mut remaining = length;
    while remaining > 0 {
        let chunk = read_chunk(reader, usize::try_from(remaining).unwrap_or(usize::MAX))?;
        if chunk.is_empty() {
            return Err(transport("sidecar body: the connection closed early"));
        }
        remaining -= u64::try_from(chunk.len()).unwrap_or(remaining);
        if body.blocking_send(Ok(chunk)).is_err() {
            return Ok(false);
        }
    }
    Ok(true)
}

fn read_line(reader: &mut impl BufRead) -> Result<String, NetError> {
    let mut line = Vec::new();
    reader
        .read_until(b'\n', &mut line)
        .map_err(|error| transport(&format!("sidecar read: {error}")))?;
    while line
        .last()
        .is_some_and(|byte| matches!(byte, b'\r' | b'\n'))
    {
        let _ = line.pop();
    }
    Ok(String::from_utf8_lossy(&line).into_owned())
}

fn split_header(line: &[u8]) -> Option<(String, String)> {
    let colon = line.iter().position(|byte| *byte == b':')?;
    // https://httpwg.org/specs/rfc9110.html#whitespace
    let name = String::from_utf8_lossy(&line[..colon])
        .trim_matches([' ', '\t'])
        .to_owned();
    let value = String::from_utf8_lossy(&line[colon + 1..])
        .trim_matches([' ', '\t'])
        .to_owned();
    (!name.is_empty()).then_some((name, value))
}

// https://httpwg.org/specs/rfc9112.html#chunked.encoding
fn send_chunked(
    reader: &mut impl BufRead,
    body: &mpsc::Sender<Result<Bytes, NetError>>,
) -> Result<(), NetError> {
    loop {
        let size = read_line(reader)?;
        let size = size.split(';').next().unwrap_or_default().trim();
        let size = u64::from_str_radix(size, 16)
            .map_err(|_| transport("sidecar sent a bad chunk size"))?;
        if size == 0 {
            while !read_line(reader)?.is_empty() {}
            return Ok(());
        }
        if !send_exactly(reader, size, body)? {
            return Ok(());
        }
        let _end = read_line(reader)?;
    }
}

fn transport(reason: &str) -> NetError {
    NetError::Transport(TransportError::Connect(reason.into()))
}
