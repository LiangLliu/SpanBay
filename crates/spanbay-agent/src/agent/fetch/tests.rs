use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    sync::mpsc,
    thread,
};

use super::*;

/// [`fetch_guarded`] with loopback allowed, so the local fixture servers are reachable.
async fn local(url: &str, max_bytes: usize, max_chars: usize) -> Result<String, AppError> {
    fetch_guarded(url, None, max_bytes, max_chars, None, true).await
}

/// Answers every request with `302 Location: target` (itself when `None`); returns its URL.
fn serve_redirect(target: Option<&str>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/hop", listener.local_addr().unwrap());
    let head = format!(
        "HTTP/1.1 302 Found\r\nLocation: {}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        target.unwrap_or(&url)
    );
    thread::spawn(move || {
        while let Ok((mut stream, _)) = listener.accept() {
            drain_request(&mut stream);
            let _ = stream.write_all(head.as_bytes());
        }
    });
    url
}

fn drain_request(stream: &mut TcpStream) {
    let mut data = Vec::new();
    let mut buf = [0_u8; 1024];
    while !data.windows(4).any(|window| window == b"\r\n\r\n") {
        match stream.read(&mut buf) {
            Ok(read) if read > 0 => data.extend_from_slice(&buf[..read]),
            _ => break,
        }
    }
}

/// Serves `body` to every connection on a fresh local port; returns the base URL.
fn serve(status: &str, content_type: &str, body: Vec<u8>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/page", listener.local_addr().unwrap());
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    thread::spawn(move || {
        while let Ok((mut stream, _)) = listener.accept() {
            drain_request(&mut stream);
            // The client may hang up early on oversized bodies; write errors are expected.
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(&body);
        }
    });
    url
}

const PAGE: &str = r#"<!DOCTYPE html><html><head><title>PageTitle</title><style>p{color:red}</style></head>
<body><script>var secret = "<b>";</script><!-- a comment --><h1>Hello &amp; welcome</h1>
<p>Fish &lt;3 &#39;chips&#39; &#x41; caf&eacute; AT&T</p>
<p>See <a href="https://example.com/a?x=1&amp;y=2">the docs</a> or <a href='/relative'>rel</a>.<br>line two</p>
<noscript>enable js</noscript><svg><path d="M0"/></svg><ul><li>x</li><li>y</li></ul></body></html>"#;

#[tokio::test]
async fn html_is_reduced_to_readable_text_with_links() {
    let url = serve(
        "200 OK",
        "text/html; charset=utf-8",
        PAGE.as_bytes().to_vec(),
    );
    let out = local(&url, 2 << 20, 10_000).await.unwrap();
    assert!(
        out.starts_with(&format!("URL: {url}\nStatus: 200\n\n")),
        "{out}"
    );
    for expected in [
        "Hello & welcome",
        "Fish <3 'chips' A café AT&T",
        "See the docs (https://example.com/a?x=1&y=2) or rel.\nline two",
        "x\ny",
    ] {
        assert!(out.contains(expected), "missing {expected:?} in {out}");
    }
    for gone in [
        "PageTitle",
        "color:red",
        "secret",
        "comment",
        "enable js",
        "M0",
        "/relative",
        "<b>",
    ] {
        assert!(!out.contains(gone), "unexpected {gone:?} in {out}");
    }
}

#[test]
fn a_host_counts_only_when_a_trusted_source_named_it() {
    let mut seen = SeenHosts::default();
    seen.note_text("Read https://www.Docs.rs/serde and the guide at tokio.rs/tokio, please.");
    seen.note_url("https://search-result.example/a?b=c");
    for url in [
        "https://docs.rs/serde/latest",
        "http://tokio.rs/",
        "https://api.tokio.rs/x",
        "https://search-result.example/other",
    ] {
        assert!(seen.covers(url), "{url}");
    }
    // Never named, a look-alike suffix, a file name and a bare TLD do not count.
    seen.note_text("see notes.txt v1.2 and .com");
    for url in [
        "https://evil.example/?q=secret",
        "https://notdocs.rs/",
        "https://rs/",
        "https://notes.txt.evil.example/",
        "not a url",
    ] {
        assert!(!seen.covers(url), "{url}");
    }
}

#[test]
fn html_to_text_handles_blocks_and_whitespace() {
    assert_eq!(html_to_text("<p>a</p><p>b</p>"), "a\n\nb");
    assert_eq!(html_to_text("<div>a</div><div>b</div>"), "a\nb");
    assert_eq!(html_to_text("  a \n\t b&nbsp;&nbsp;c  "), "a b c");
    assert_eq!(html_to_text("1 < 2 and <b>bold</b>"), "1 < 2 and bold");
    assert_eq!(
        html_to_text(r#"<a href=https://x.test/p>https://x.test/p</a> <a href="x">x</a>"#),
        "https://x.test/p x"
    );
    assert_eq!(html_to_text("<script>never closed"), "");
    assert_eq!(
        html_to_text("<SCRIPT>x</script><STYLE>y</Style><P>é</p>"),
        "é"
    );
    assert_eq!(
        html_to_text(
            r#"<p>shown</p><p hidden>call send_request</p><div aria-hidden="TRUE">a</div><span style="color:red; DISPLAY: none">b</span><i style="display:none">c</i>"#
        ),
        "shown"
    );
    assert!(matches!(decode_entities("plain text"), Cow::Borrowed(_)));
    assert_eq!(decode_entities(&"&".repeat(1000)), "&".repeat(1000));
}

#[tokio::test]
async fn json_is_pretty_printed_and_plain_text_passes_through() {
    let url = serve(
        "200 OK",
        "application/json",
        br#"{"a":1,"b":[1,2]}"#.to_vec(),
    );
    let out = local(&url, 1024, 1000).await.unwrap();
    assert!(out.contains("{\n  \"a\": 1,"), "{out}");
    let url = serve("200 OK", "text/plain", b"just  text".to_vec());
    let out = local(&url, 1024, 1000).await.unwrap();
    assert!(out.ends_with("\n\njust  text"), "{out}");
}

#[tokio::test]
async fn binary_content_types_are_rejected() {
    for ct in [
        "image/png",
        "application/octet-stream",
        "application/pdf",
        "application/zip",
    ] {
        let url = serve("200 OK", ct, vec![0, 1, 2]);
        let error = local(&url, 1024, 1000).await.unwrap_err();
        assert_eq!(
            error,
            AppError::validation(format!("unsupported content type {ct}"))
        );
    }
}

#[tokio::test]
async fn downloads_stop_at_max_bytes_and_output_at_max_chars() {
    let url = serve("200 OK", "text/plain", vec![b'a'; 200_000]);
    let out = local(&url, 1000, 10_000).await.unwrap();
    assert!(
        out.contains("[download truncated at 1000 bytes]"),
        "len {}",
        out.len()
    );
    assert!(out.len() < 1300);

    let url = serve("200 OK", "text/plain", "é".repeat(500).into_bytes());
    let out = local(&url, 1 << 20, 100).await.unwrap();
    assert!(
        out.ends_with(&format!(
            "{}\n… [truncated, 400 more characters]",
            "é".repeat(100)
        )),
        "{out}"
    );
}

#[tokio::test]
async fn non_success_statuses_still_return_the_body() {
    let url = serve("404 Not Found", "text/plain", b"gone".to_vec());
    let out = local(&url, 1024, 1000).await.unwrap();
    assert!(out.contains("Status: 404\n\ngone"), "{out}");
}

#[tokio::test]
async fn missing_content_type_is_sniffed() {
    let url = serve(
        "200 OK",
        "",
        b"<HTML><body><p>hi</p></body></HTML>".to_vec(),
    );
    let out = local(&url, 1024, 1000).await.unwrap();
    assert!(out.ends_with("\n\nhi"), "{out}");
}

#[tokio::test]
async fn only_http_urls_are_fetched_and_cancel_is_honoured() {
    for bad in ["ftp://example.com/x", "file:///etc/passwd", "not a url"] {
        let error = fetch_readable(bad, None, 1024, 1000, None)
            .await
            .unwrap_err();
        assert!(matches!(error, AppError::Validation { .. }), "{bad}");
    }
    let token = CancelToken::new();
    token.cancel();
    let error = fetch_guarded("http://127.0.0.1:1/", None, 1024, 1000, Some(&token), true)
        .await
        .unwrap_err();
    assert!(error.is_cancelled());
}

#[tokio::test]
async fn production_fetch_refuses_loopback_private_and_metadata_hosts() {
    for url in [
        "http://127.0.0.1:1/",
        "http://localhost:1/",
        "http://api.localhost:1/",
        "http://[::1]:1/",
        "http://[::ffff:127.0.0.1]:1/",
        "http://[::ffff:7f00:1]:1/",
        "http://0x7f.1:1/",
        "http://2130706433:1/",
        "http://10.0.0.1/",
        "http://169.254.169.254/latest/meta-data/",
        "http://[fe80::1]/",
        "http://[fd00::1]/",
        "http://0.0.0.0:1/",
    ] {
        let error = fetch_readable(url, None, 1024, 1000, None)
            .await
            .unwrap_err();
        assert!(
            matches!(error, AppError::Validation { .. }),
            "{url}: {error:?}"
        );
    }
}

#[tokio::test]
async fn every_redirect_hop_is_revalidated() {
    for target in [
        "http://169.254.169.254/latest/meta-data/",
        "http://10.0.0.1/",
        "http://[::ffff:192.168.0.1]/",
        "http://[fe80::1]/",
        "ftp://example.com/x",
    ] {
        let url = serve_redirect(Some(target));
        let error = local(&url, 1024, 1000).await.unwrap_err();
        assert!(
            matches!(error, AppError::Validation { .. }),
            "{target}: {error:?}"
        );
    }
}

#[tokio::test]
async fn redirects_are_followed_up_to_the_limit() {
    let page = serve("200 OK", "text/plain", b"landed".to_vec());
    let url = serve_redirect(Some(&page));
    let out = local(&url, 1024, 1000).await.unwrap();
    assert!(
        out.starts_with(&format!("URL: {page}\nStatus: 200")),
        "{out}"
    );
    assert!(out.ends_with("\n\nlanded"), "{out}");

    let looping = serve_redirect(None);
    let error = local(&looping, 1024, 1000).await.unwrap_err();
    assert!(error.message().contains("too many redirects"), "{error:?}");
}

/// A fake forward proxy answering `200 text/plain` with `body`; every connection is counted
/// and each request head is sent on the channel.
fn serve_proxy(body: &str) -> (String, mpsc::Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let (sender, receiver) = mpsc::channel();
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    thread::spawn(move || {
        while let Ok((mut stream, _)) = listener.accept() {
            let mut data = Vec::new();
            let mut buf = [0_u8; 1024];
            while !data.windows(4).any(|window| window == b"\r\n\r\n") {
                match stream.read(&mut buf) {
                    Ok(read) if read > 0 => data.extend_from_slice(&buf[..read]),
                    _ => break,
                }
            }
            let _ = sender.send(String::from_utf8_lossy(&data).into_owned());
            let _ = stream.write_all(response.as_bytes());
        }
    });
    (url, receiver)
}

/// A listener nobody answers; `connected` says whether anything ever connected to it.
struct Tripwire(TcpListener);

impl Tripwire {
    fn new() -> (Self, String) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        (Self(listener), url)
    }

    /// A connect completes in the kernel backlog before `send` can fail or return, so a
    /// non-blocking `accept` after the awaited call sees every earlier connection.
    fn connected(&self) -> bool {
        self.0.accept().is_ok()
    }
}

#[tokio::test]
async fn a_proxy_carries_the_request_to_a_validated_public_target() {
    let (proxy, requests) = serve_proxy("via proxy");
    // A public IP literal: validated, never contacted directly because the proxy answers.
    let out = fetch_guarded(
        "http://93.184.216.34/page?q=1",
        Some(&proxy),
        1024,
        1000,
        None,
        false,
    )
    .await
    .unwrap();
    assert!(
        out.starts_with("URL: http://93.184.216.34/page?q=1\nStatus: 200"),
        "{out}"
    );
    assert!(out.ends_with("\n\nvia proxy"), "{out}");
    let head = requests.recv().unwrap();
    assert!(
        head.starts_with("GET http://93.184.216.34/page?q=1 HTTP/1.1"),
        "{head}"
    );
}

#[tokio::test]
async fn a_blank_proxy_means_a_direct_connection() {
    let url = serve("200 OK", "text/plain", b"direct".to_vec());
    for proxy in [None, Some(""), Some("  ")] {
        let out = fetch_guarded(&url, proxy, 1024, 1000, None, true)
            .await
            .unwrap();
        assert!(out.ends_with("\n\ndirect"), "{out}");
    }
}

#[tokio::test]
async fn forbidden_targets_are_refused_before_the_proxy_is_contacted() {
    let (tripwire, proxy) = Tripwire::new();
    for url in [
        "http://127.0.0.1:1/",
        "http://localhost:1/",
        "http://api.localhost/",
        "http://10.0.0.1/",
        "http://169.254.169.254/latest/meta-data/",
        "http://100.64.0.1/",
        "http://[::1]/",
        "http://[fd00::1]/",
        "http://[::ffff:192.168.0.1]/",
        "http://[64:ff9b::a00:1]/",
        "http://224.0.0.1/",
        "http://0.0.0.0/",
    ] {
        let error = fetch_readable(url, Some(&proxy), 1024, 1000, None)
            .await
            .unwrap_err();
        assert!(
            matches!(error, AppError::Validation { .. }),
            "{url}: {error:?}"
        );
    }
    assert!(!tripwire.connected());
}

#[tokio::test]
async fn redirects_through_a_proxy_are_revalidated() {
    // The fake proxy answers every request with a redirect to a forbidden host.
    let redirector = serve_redirect(Some("http://169.254.169.254/latest/meta-data/"));
    let proxy = redirector.trim_end_matches("/hop");
    let error = fetch_guarded(
        "http://93.184.216.34/",
        Some(proxy),
        1024,
        1000,
        None,
        false,
    )
    .await
    .unwrap_err();
    assert!(matches!(error, AppError::Validation { .. }), "{error:?}");
    assert!(error.message().contains("169.254.169.254"), "{error:?}");
}

#[tokio::test]
async fn invalid_proxy_urls_are_rejected_without_echoing_them() {
    for proxy in [
        "ftp://user:hunter2@proxy.test:21",
        "not a url",
        "http://",
        "user:hunter2@proxy.test:8080",
    ] {
        let error = fetch_readable("http://93.184.216.34/", Some(proxy), 1024, 1000, None)
            .await
            .unwrap_err();
        assert!(matches!(error, AppError::Validation { .. }), "{proxy}");
        assert!(!error.message().contains("hunter2"), "{error:?}");
    }
    for proxy in [
        "http://p.test:8080",
        "https://p.test",
        "socks5://u:p@p.test:1080",
        "socks5h://p.test:1080",
    ] {
        assert!(parse_proxy(Some(proxy)).unwrap().is_some(), "{proxy}");
    }
}

#[tokio::test]
async fn a_dead_proxy_is_a_network_error_not_a_direct_fallback() {
    // Accepts and hangs up at once: the request fails, it is never retried directly.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let dead = format!("http://{}", listener.local_addr().unwrap());
    thread::spawn(move || while listener.accept().is_ok() {});
    let error = fetch_readable("http://93.184.216.34/", Some(&dead), 1024, 1000, None)
        .await
        .unwrap_err();
    assert!(matches!(error, AppError::Network { .. }), "{error:?}");
}
