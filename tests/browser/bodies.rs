use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use serde_json::json;

use crate::fixture::{evaluate, open_page, read_request_head, request_target, server};

// https://httpwg.org/specs/rfc9112.html#chunked.encoding
const CHUNKED: &[u8] =
    b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nTransfer-Encoding: chunked\r\n\r\n";

enum Step {
    Closed,
    Opened,
}

struct SlowServer {
    origin: String,
    steps: mpsc::Receiver<(String, Step)>,
}

impl SlowServer {
    fn start() -> Self {
        let (listener, address) = server();
        let (sender, steps) = mpsc::channel();
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let sender = sender.clone();
                thread::spawn(move || serve(stream, &sender));
            }
        });
        Self {
            origin: format!("http://{address}"),
            steps,
        }
    }

    fn wait_closed(&self, path: &str) {
        loop {
            let (closed, step) = self
                .steps
                .recv_timeout(Duration::from_secs(10))
                .expect("the browser closes the connection");
            if closed == path && matches!(step, Step::Closed) {
                return;
            }
        }
    }
}

fn serve(mut stream: TcpStream, steps: &mpsc::Sender<(String, Step)>) {
    let Some(head) = read_request_head(&mut stream) else {
        return;
    };
    let path = request_target(&head).expect("request target").to_owned();
    let _ = steps.send((path.clone(), Step::Opened));
    if path == "/" {
        let _ = stream.write_all(
            b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 15\r\nConnection: close\r\n\r\n<!doctype html>",
        );
        return;
    }
    stream.write_all(CHUNKED).expect("response head");
    stream.write_all(b"5\r\nfirst\r\n").expect("first chunk");
    if path == "/broken" {
        thread::sleep(Duration::from_millis(50));
        let _ = stream.write_all(b"not a chunk\r\n");
        return;
    }
    let _ = stream.read(&mut [0; 1]);
    let _ = steps.send((path, Step::Closed));
}

// https://fetch.spec.whatwg.org/#concept-body-stream
#[test]
fn a_page_keeps_running_while_a_body_waits_for_its_next_chunk() {
    let server = SlowServer::start();
    let (_fixture, mut client, session) = open_page("tinybrowser-slow-body", &server.origin);
    assert_eq!(
        evaluate(
            &mut client,
            &session,
            "(async () => {
              const response = await fetch('/slow');
              const reader = response.body.getReader();
              const first = new TextDecoder().decode((await reader.read()).value);
              let settled = false;
              const second = reader.read().then(result => { settled = true; return result.done; });
              let turns = 0;
              while (turns < 5) await new Promise(resolve => setTimeout(() => { turns++; resolve(); }, 1));
              const waited = !settled;
              await reader.cancel();
              return [first, waited, await second];
            })()",
        ),
        json!(["first", true, true]),
    );
    server.wait_closed("/slow");
}

// https://streams.spec.whatwg.org/#generic-reader-closed
#[test]
fn a_body_that_breaks_errors_its_stream_without_another_read() {
    let server = SlowServer::start();
    let (_fixture, mut client, session) = open_page("tinybrowser-broken-body", &server.origin);
    assert_eq!(
        evaluate(
            &mut client,
            &session,
            "(async () => {
              const reader = (await fetch('/broken')).body.getReader();
              await reader.read();
              return reader.closed.then(() => 'closed', error => error.name);
            })()",
        ),
        json!("TypeError"),
    );
}

// https://fetch.spec.whatwg.org/#concept-http-network-fetch
#[test]
fn a_streamed_upload_to_an_http1_server_rejects_without_waiting_for_the_stream() {
    let server = SlowServer::start();
    let (_fixture, mut client, session) = open_page("tinybrowser-http1-upload", &server.origin);
    assert_eq!(
        evaluate(
            &mut client,
            &session,
            "(async () => {
              const cancelled = new Promise(resolve => {
                globalThis.outcome = fetch('/upload', {
                  method: 'POST',
                  duplex: 'half',
                  body: new ReadableStream({ cancel() { resolve('cancelled'); } }),
                }).catch(error => error.name);
              });
              return [await outcome, await cancelled];
            })()",
        ),
        json!(["TypeError", "cancelled"]),
    );
}
