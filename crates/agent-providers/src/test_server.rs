//! A fake HTTP server for the providers' tests: canned responses served
//! one per request, the requests recorded.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

/// One-shot HTTP responder: each entry answers one request in order and
/// records the request bodies.
pub(crate) fn serve(responses: Vec<String>) -> (String, Arc<Mutex<Vec<String>>>) {
    serve_recording(responses, false)
}

/// The same, recording whole requests so their headers can be asserted.
pub(crate) fn serve_raw(responses: Vec<String>) -> (String, Arc<Mutex<Vec<String>>>) {
    serve_recording(responses, true)
}

fn serve_recording(responses: Vec<String>, whole: bool) -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/v1", listener.local_addr().unwrap());
    let bodies = Arc::new(Mutex::new(Vec::new()));
    let seen = bodies.clone();
    std::thread::spawn(move || {
        for response in responses {
            let Ok((mut stream, _)) = listener.accept() else {
                return;
            };
            let raw = read_request(&mut stream);
            seen.lock()
                .unwrap()
                .push(if whole { raw.clone() } else { body_of(&raw) });
            let _ = stream.write_all(response.as_bytes());
            let _ = stream.flush();
        }
    });
    (url, bodies)
}

/// The body of a raw HTTP request: what follows its blank line.
fn body_of(raw: &str) -> String {
    raw.find("\r\n\r\n")
        .map_or_else(String::new, |end| raw[end + 4..].to_string())
}

/// The whole request, headers included: the caller takes its body.
pub(crate) fn read_request(stream: &mut TcpStream) -> String {
    let mut raw = Vec::new();
    let mut buffer = [0u8; 4096];
    let (header_end, content_length) = loop {
        let n = stream.read(&mut buffer).unwrap();
        raw.extend_from_slice(&buffer[..n]);
        let text = String::from_utf8_lossy(&raw).into_owned();
        if let Some(end) = text.find("\r\n\r\n") {
            let length = text
                .lines()
                .find_map(|l| l.strip_prefix("Content-Length: "))
                .map(|v| v.trim().parse::<usize>().unwrap())
                .unwrap_or(0);
            break (end + 4, length);
        }
    };
    while raw.len() < header_end + content_length {
        let n = stream.read(&mut buffer).unwrap();
        raw.extend_from_slice(&buffer[..n]);
    }
    String::from_utf8_lossy(&raw).into_owned()
}

pub(crate) fn sse(body: &str) -> String {
    format!("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n{body}")
}

pub(crate) fn status(code: u16, body: &str) -> String {
    format!(
        "HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}
