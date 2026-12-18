//! Shared loopback HTTP test server helpers for agent and app-agent tests.
#![expect(
    clippy::unwrap_used,
    reason = "compiled only under test or test-support for local fixture servers"
)]

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc;
use std::thread;

/// Reads a single HTTP/1.1 request (headers and any `Content-Length` body) from `stream`.
pub fn read_http_request(stream: &mut TcpStream) -> String {
    let mut data = Vec::new();
    let mut buf = [0_u8; 1024];
    loop {
        let read = stream.read(&mut buf).unwrap_or(0);
        if read == 0 {
            break;
        }
        data.extend_from_slice(&buf[..read]);
        if let Some(end) = data.windows(4).position(|window| window == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&data[..end]).to_lowercase();
            let length = head
                .lines()
                .find_map(|line| line.strip_prefix("content-length:"))
                .and_then(|value| value.trim().parse::<usize>().ok())
                .unwrap_or(0);
            if data.len() >= end + 4 + length {
                break;
            }
        }
    }
    String::from_utf8_lossy(&data).into_owned()
}

/// Serves `status`, `content_type`, and `body` to every accepted connection on a fresh loopback
/// port, sending each raw request on the returned receiver.
pub fn serve_loop(
    status: &str,
    content_type: &str,
    body: impl Into<Vec<u8>>,
) -> (String, mpsc::Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let (sender, receiver) = mpsc::channel();
    let body = body.into();
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    thread::spawn(move || {
        while let Ok((mut stream, _)) = listener.accept() {
            let _ = sender.send(read_http_request(&mut stream));
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(&body);
        }
    });
    (url, receiver)
}

/// Serves one HTTP response (`status`, `content_type`, `body`) on a fresh loopback port and
/// sends the received request on the returned receiver.
pub fn serve_once(
    status: &str,
    content_type: &str,
    body: impl Into<Vec<u8>>,
) -> (String, mpsc::Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let (sender, receiver) = mpsc::channel();
    let body = body.into();
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let _ = sender.send(read_http_request(&mut stream));
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(&body);
        }
    });
    (url, receiver)
}

/// Answers every request with `302 Found` pointing to `target` (or to its own `/hop` URL when
/// `None`).
pub fn serve_redirect(target: Option<&str>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/hop", listener.local_addr().unwrap());
    let head = format!(
        "HTTP/1.1 302 Found\r\nLocation: {}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        target.unwrap_or(&url)
    );
    thread::spawn(move || {
        while let Ok((mut stream, _)) = listener.accept() {
            let _ = read_http_request(&mut stream);
            let _ = stream.write_all(head.as_bytes());
        }
    });
    url
}
