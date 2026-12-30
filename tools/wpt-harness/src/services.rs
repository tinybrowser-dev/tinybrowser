use std::collections::HashMap;
use std::future::Future;
use std::path::{Component, Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;

use bytes::Bytes;
use http_body_util::BodyExt;
use net::{ConnectionKey, NetError, SocketLimit, TransportError, WireRequest, WireResponse};
use url::Url;

use crate::manual_clock::ManualClock;
use crate::sidecar::{self, Sidecar};
use crate::template::{self, Context};
use crate::trickle::Trickle;
use crate::wrapper::Wrapper;

pub const BASE: &str = "http://web-platform.test:8000/";

pub const HTTPS_BASE: &str = "https://web-platform.test:8443/";

pub const H2_BASE: &str = "https://web-platform.test:9000/";

fn flags(relative: &str) -> Vec<String> {
    let (path, query) = relative.split_once('?').unwrap_or((relative, ""));
    let name = path.rsplit('/').next().unwrap_or(path);
    let mut flags: Vec<String> = Vec::new();
    let mut segments = name.split('.');
    let _ = segments.next();
    let mut tail: Vec<&str> = segments.collect();
    let _ = tail.pop();
    flags.extend(tail.into_iter().map(str::to_owned));
    for (key, value) in url::form_urlencoded::parse(query.as_bytes()) {
        if key == "wpt_flags" {
            flags.extend(value.split('|').map(str::to_owned));
        }
    }
    flags
}

// https://web-platform-tests.org/running-tests/from-local-system.html — wptrunner leaves these variants out unless --enable-websocket-h3 is given
#[must_use]
pub fn needs_websocket_h3(relative: &str) -> bool {
    flags(relative).iter().any(|flag| flag == "websocket-h3")
}

#[must_use]
pub fn base_for(relative: &str) -> &'static str {
    let flags = flags(relative);
    if flags.iter().any(|flag| flag == "h2") {
        H2_BASE
    } else if flags.iter().any(|flag| {
        matches!(
            flag.as_str(),
            "https" | "serviceworker" | "serviceworker-module"
        )
    }) {
        HTTPS_BASE
    } else {
        BASE
    }
}

const REPORT: &str = r#"
(function () {
  var reported = new WeakMap();
  var completed = new WeakSet();
  function isReportedTest(test) {
    return test !== null && typeof test === 'object' &&
        'index' in test && 'status' in test;
  }
  addEventListener('message', function (event) {
    var source = event.source;
    var data = event.data;
    if (!source || !data || typeof data !== 'object') {
      return;
    }
    if (data.type === 'result' && isReportedTest(data.test)) {
      var seen = reported.get(source);
      if (!seen) {
        seen = new Set();
        reported.set(source, seen);
      }
      if (seen.has(data.test.name)) {
        event.stopImmediatePropagation();
        return;
      }
      seen.add(data.test.name);
    } else if (data.type === 'complete' && Array.isArray(data.tests) &&
               data.status && typeof data.status === 'object') {
      if (completed.has(source)) {
        event.stopImmediatePropagation();
        return;
      }
      completed.add(source);
    }
  }, true);
  add_completion_callback(function (tests, harness_status) {
    const serialized = JSON.stringify({
      status: harness_status.status,
      message: harness_status.message,
      stack: harness_status.stack,
      tests: tests.map(function (test) {
        return {
          name: test.name,
          status: test.status,
          message: test.message,
          stack: test.stack
        };
      })
    });
    window.__tinybrowser_result = serialized;
    if (typeof window.__tinybrowser_report === 'function') {
      window.__tinybrowser_report(serialized);
    }
  });
  setup({output: 0, timeout_multiplier: 1, explicit_timeout: false, debug: false,
         message_events: ["completion"]});
})();
"#;

const TESTDRIVER_VENDOR: &str = r"
(function () {
  const internal = window.test_driver_internal = window.test_driver_internal || {};
  const pairs = () => String(document.cookie || '')
    .split('; ')
    .filter(pair => pair.length !== 0);
  internal.get_all_cookies = async function (_context) {
    return pairs().map(pair => {
      const equals = pair.indexOf('=');
      return {
        name: equals < 0 ? pair : pair.slice(0, equals),
        value: equals < 0 ? '' : pair.slice(equals + 1),
      };
    });
  };
  internal.delete_all_cookies = async function (_context) {
    for (const pair of pairs()) {
      const equals = pair.indexOf('=');
      const name = equals < 0 ? pair : pair.slice(0, equals);
      document.cookie = name + '=; expires=Thu, 01 Jan 1970 00:00:00 GMT; path=/';
    }
  };
})();
";

#[derive(Debug)]
enum Unserved {
    Handler,
    Missing,
}

pub(crate) struct Headers {
    pub(crate) content_type: Option<String>,
    pub(crate) list: Vec<(String, String)>,
}

pub(crate) struct RequestContext<'a> {
    pub(crate) url: &'a Url,
    pub(crate) headers: &'a [(String, String)],
}

struct Served {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    trickle: Option<Trickle>,
}

impl Served {
    fn script(source: &str) -> Self {
        Self {
            status: 200,
            headers: vec![("content-type".to_owned(), "text/javascript".to_owned())],
            body: source.as_bytes().to_vec(),
            trickle: None,
        }
    }

    fn pipe_error(message: String) -> Self {
        eprintln!("wpt-harness: {message}");
        Self {
            status: 500,
            headers: with_content_type(Vec::new(), "text/plain".to_owned()),
            body: message.into_bytes(),
            trickle: None,
        }
    }
}

pub(crate) struct Origin {
    root: PathBuf,
    content_types: HashMap<String, String>,
}

impl Origin {
    pub(crate) fn new(root: PathBuf, content_types: HashMap<String, String>) -> Self {
        Self {
            root,
            content_types,
        }
    }

    fn content_type_for(&self, file: &Path) -> String {
        file.extension()
            .and_then(|extension| extension.to_str())
            .and_then(|extension| self.content_types.get(extension))
            .cloned()
            .unwrap_or_else(|| "application/octet-stream".to_owned())
    }

    fn headers_for(file: &Path, request: &RequestContext<'_>) -> Headers {
        let mut list = Vec::new();
        if let Some(directory) = file.parent() {
            Self::load_headers(&directory.join("__dir__"), request, &mut list);
        }
        Self::load_headers(file, request, &mut list);
        let content_type = list
            .iter()
            .rev()
            .find(|(name, _)| name == "content-type")
            .map(|(_, value)| value.clone());
        list.retain(|(name, _)| name != "content-type");
        Headers { content_type, list }
    }

    fn load_headers(base: &Path, request: &RequestContext<'_>, list: &mut Vec<(String, String)>) {
        let sub = path_with_suffix(base, ".sub.headers");
        let plain = path_with_suffix(base, ".headers");
        let (path, expand) = if sub.is_file() {
            (sub, true)
        } else if plain.is_file() {
            (plain, false)
        } else {
            return;
        };
        let Ok(bytes) = std::fs::read(&path) else {
            return;
        };
        let text = if expand {
            let context = Context {
                url: request.url,
                headers: request.headers,
            };
            match template::substitute(&String::from_utf8_lossy(&bytes), &context) {
                Ok(text) => text,
                Err(error) => {
                    eprintln!("wpt-harness: {}: {error}", path.display());
                    return;
                }
            }
        } else {
            String::from_utf8_lossy(&bytes).into_owned()
        };
        let mut file_headers = Vec::new();
        for line in text.lines() {
            if line.is_empty() {
                continue;
            }
            let Some((name, value)) = line.split_once(':') else {
                continue;
            };
            file_headers.push((
                name.trim().to_ascii_lowercase(),
                value.trim_matches([' ', '\t']).to_owned(),
            ));
        }
        // https://web-platform-tests.org/writing-tests/file-names.html#headers — a file's `.headers` overrides `__dir__.headers`, while repeated lines inside one `.headers` file are preserved.
        list.retain(|(existing, _)| !file_headers.iter().any(|(name, _)| name == existing));
        list.extend(file_headers);
    }

    fn respond(&self, url: &Url, request_headers: &[(String, String)]) -> Result<Served, Unserved> {
        let path = percent_encoding::percent_decode_str(url.path())
            .decode_utf8()
            .map_err(|_| Unserved::Missing)?;
        if path == "/resources/testharnessreport.js" {
            return Ok(Served::script(REPORT));
        }
        if path == "/resources/testdriver-vendor.js" {
            return Ok(Served::script(TESTDRIVER_VENDOR));
        }
        let relative = Path::new(path.trim_start_matches('/'));
        if relative
            .components()
            .any(|component| component == Component::ParentDir)
        {
            return Err(Unserved::Missing);
        }
        if relative
            .extension()
            .is_some_and(|extension| extension == "py")
        {
            return Err(Unserved::Handler);
        }
        let context = RequestContext {
            url,
            headers: request_headers,
        };
        let pipes = match Pipes::from_url(url) {
            Ok(pipes) => pipes,
            Err(error) => return Ok(Served::pipe_error(format!("{path}: {error}"))),
        };
        if let Some((wrapper, source)) = Wrapper::for_url(&path) {
            let file = self.root.join(&source);
            let Ok(body) = std::fs::read(&file) else {
                return Err(Unserved::Missing);
            };
            let mut headers = Self::headers_for(&file, &context);
            pipes.apply(&mut headers.list);
            let js_url = &url.path()[..url.path().len() - ".html".len()];
            let html = wrapper.render(&body, &format!("{js_url}.js"));
            let content_type = headers
                .content_type
                .unwrap_or_else(|| "text/html".to_owned());
            return Ok(Served {
                status: 200,
                headers: with_content_type(headers.list, content_type),
                body: html.into_bytes(),
                trickle: pipes.trickle,
            });
        }
        let file = self.root.join(relative);
        let Ok(body) = std::fs::read(&file) else {
            return Err(Unserved::Missing);
        };
        let mut headers = Self::headers_for(&file, &context);
        let content_type = headers
            .content_type
            .clone()
            .unwrap_or_else(|| self.content_type_for(&file));
        let sub_pipe = pipes.apply(&mut headers.list);
        let substitute = sub_pipe || path.contains(".sub.");
        let body = if substitute {
            let text = String::from_utf8_lossy(&body);
            let template_context = Context {
                url: context.url,
                headers: context.headers,
            };
            match template::substitute_escaped(
                &text,
                &template_context,
                template::Escape::for_path(&path),
            ) {
                Ok(expanded) => expanded.into_bytes(),
                Err(error) => {
                    eprintln!("wpt-harness: {path}: {error}");
                    return Ok(Served {
                        status: 500,
                        headers: with_content_type(headers.list, content_type),
                        body: error.into_bytes(),
                        trickle: None,
                    });
                }
            }
        } else {
            body
        };
        Ok(Served {
            status: 200,
            headers: with_content_type(headers.list, content_type),
            body,
            trickle: pipes.trickle,
        })
    }
}

// https://web-platform-tests.org/writing-tests/server-pipes.html#header
struct HeaderPipe {
    name: String,
    value: String,
    append: bool,
}

impl HeaderPipe {
    fn parse(arguments: &str) -> Option<Self> {
        let mut arguments = pipe_arguments(arguments).into_iter();
        Some(Self {
            name: arguments.next()?.trim().to_owned(),
            value: arguments.next()?.trim_matches([' ', '\t']).to_owned(),
            append: arguments
                .next()
                .is_some_and(|append| append.eq_ignore_ascii_case("true") || append == "1"),
        })
    }

    fn apply(&self, list: &mut Vec<(String, String)>) {
        if !self.append {
            list.retain(|(name, _)| !name.eq_ignore_ascii_case(&self.name));
        }
        list.push((self.name.clone(), self.value.clone()));
    }
}

// https://github.com/web-platform-tests/wpt/blob/master/tools/wptserve/wptserve/pipes.py — PipeTokenizer
fn pipe_arguments(text: &str) -> Vec<String> {
    let mut arguments = vec![String::new()];
    let mut characters = text.chars();
    while let Some(character) = characters.next() {
        let argument = match character {
            ',' => {
                arguments.push(String::new());
                continue;
            }
            '\\' => match characters.next() {
                Some('n') => '\n',
                Some('r') => '\r',
                Some('t') => '\t',
                Some(escaped) => escaped,
                None => break,
            },
            character => character,
        };
        if let Some(last) = arguments.last_mut() {
            last.push(argument);
        }
    }
    arguments
}

struct Pipes {
    headers: Vec<HeaderPipe>,
    substitute: bool,
    trickle: Option<Trickle>,
}

impl Pipes {
    fn from_url(url: &Url) -> Result<Self, String> {
        let mut pipes = Self {
            headers: Vec::new(),
            substitute: false,
            trickle: None,
        };
        for (key, value) in url.query_pairs() {
            if key != "pipe" {
                continue;
            }
            for pipe in value.split('|') {
                if pipe == "sub" {
                    pipes.substitute = true;
                } else if let Some(steps) = pipe
                    .strip_prefix("trickle(")
                    .and_then(|rest| rest.strip_suffix(')'))
                {
                    pipes.trickle = Some(Trickle::parse(steps)?);
                } else if let Some(arguments) = pipe
                    .strip_prefix("header(")
                    .and_then(|rest| rest.strip_suffix(')'))
                    && let Some(header) = HeaderPipe::parse(arguments)
                {
                    pipes.headers.push(header);
                }
            }
        }
        Ok(pipes)
    }

    fn apply(&self, list: &mut Vec<(String, String)>) -> bool {
        for header in &self.headers {
            header.apply(list);
        }
        // https://web-platform-tests.org/writing-tests/server-pipes.html#trickle — a trickled response is not cached unless its own headers say otherwise.
        let cached = ["cache-control", "pragma", "expires"].iter().any(|cache| {
            list.iter()
                .any(|(name, _)| name.eq_ignore_ascii_case(cache))
        });
        if self.trickle.is_some() && !cached {
            for (name, value) in [
                ("cache-control", "no-cache, no-store, must-revalidate"),
                ("pragma", "no-cache"),
                ("expires", "0"),
            ] {
                list.push((name.to_owned(), value.to_owned()));
            }
        }
        self.substitute
    }
}

fn with_content_type(
    mut list: Vec<(String, String)>,
    content_type: String,
) -> Vec<(String, String)> {
    if !list
        .iter()
        .any(|(name, _)| name.eq_ignore_ascii_case("content-type"))
    {
        list.push(("content-type".to_owned(), content_type));
    }
    list
}

fn connect(reason: &str) -> NetError {
    NetError::Transport(TransportError::Connect(reason.into()))
}

pub(crate) struct FrameTransport {
    origin: Arc<Origin>,
    sidecar: Option<Sidecar>,
    sockets: SocketLimit<ConnectionKey>,
    clock: Option<Arc<ManualClock>>,
}

impl FrameTransport {
    pub(crate) fn new(
        origin: Arc<Origin>,
        sidecar: Option<Sidecar>,
        clock: Option<Arc<ManualClock>>,
    ) -> Self {
        Self {
            origin,
            sidecar,
            sockets: SocketLimit::http1(),
            clock,
        }
    }
}

impl net::Transport for FrameTransport {
    fn exchange(
        &self,
        mut request: WireRequest,
        _budget: net::HopBudget,
    ) -> Pin<Box<dyn Future<Output = Result<WireResponse, NetError>> + Send + '_>> {
        Box::pin(async move {
            let body = sidecar::read_request_body(&request.url, request.body.take()).await?;
            let headers: Vec<(String, String)> = request
                .headers
                .iter()
                .map(|(name, value)| (name.to_owned(), net::isomorphic_decode(value)))
                .collect();
            let served = match self.origin.respond(&request.url, &headers) {
                Ok(served) => served,
                Err(Unserved::Handler | Unserved::Missing) => {
                    let Some(sidecar) = self.sidecar else {
                        return Err(connect("wptserve is not running"));
                    };
                    // https://www.rfc-editor.org/rfc/rfc9113#section-5.1.2 — HTTP/2 carries every request on one connection.
                    let slot = if request.url.port() == Some(sidecar::H2_PORT) {
                        None
                    } else {
                        let key = ConnectionKey {
                            scope: request.connection.clone(),
                            origin: request.url.origin().ascii_serialization(),
                        };
                        Some(self.sockets.acquire(&key).await)
                    };
                    let served = sidecar.exchange(request, body, slot).await?;
                    return Ok(WireResponse {
                        status: served.status,
                        headers: served.headers,
                        body: served.body,
                        http2: false,
                        address_space: net::AddressSpace::Public,
                    });
                }
            };
            let mut mapped = net::HeaderMap::new();
            for (name, value) in served.headers {
                mapped
                    .append_response(&name, value)
                    .map_err(|_| connect("invalid response header"))?;
            }
            let content = Bytes::from(served.body);
            let body = match served.trickle {
                Some(trickle) => trickle
                    .body(content, self.clock.clone())
                    .map_err(|infallible| match infallible {})
                    .boxed_unsync(),
                None => http_body_util::Full::new(content)
                    .map_err(|infallible| match infallible {})
                    .boxed_unsync(),
            };
            Ok(WireResponse {
                status: served.status,
                headers: mapped,
                body,
                http2: false,
                address_space: net::AddressSpace::Public,
            })
        })
    }

    // https://websockets.spec.whatwg.org/#websocket-opening-handshake — the in-process harness serves the checkout over its own exchange, which cannot carry an upgraded connection.
    fn websocket(
        &self,
        _request: net::WireWebSocketRequest,
        _budget: net::HopBudget,
    ) -> Pin<Box<dyn Future<Output = Result<net::WireWebSocket, NetError>> + Send + '_>> {
        Box::pin(async { Err(connect("the in-process harness has no websocket transport")) })
    }
}

fn path_with_suffix(base: &Path, suffix: &str) -> PathBuf {
    PathBuf::from(format!("{}{suffix}", base.display()))
}
