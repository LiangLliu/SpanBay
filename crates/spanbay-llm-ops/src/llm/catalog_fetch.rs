//! Live HTTP download of the models.dev catalog (`api.json`).
//!
//! Pure parsing and error-kind classification live in `spanbay_llm_domain::llm::models_dev`;
//! this module owns only the bounded `reqwest` transfer.

use std::time::Duration;

use spanbay_base::cancel::{CancelToken, until_cancelled};
use spanbay_base::error::AppError;
use spanbay_llm_domain::llm::models_dev::{
    FAILED_PREFIX, HTTP_PREFIX, MAX_BODY_BYTES, NOT_UTF8, TIMED_OUT, TOO_LARGE,
};

/// Whole-request budget of [`download`].
const FETCH_TIMEOUT: Duration = Duration::from_secs(30);

fn transport_error(error: reqwest::Error) -> AppError {
    if error.is_timeout() {
        AppError::network(TIMED_OUT)
    } else {
        AppError::network(format!("{FAILED_PREFIX}{}", error.without_url()))
    }
}

/// The body of `url` fetched with `client`: 30 s for the whole request, at most 16 MiB.
///
/// The caller's client must not follow redirects (the shared upstream client of `spanbay-llm`
/// uses `Policy::none()`); a 3xx answer fails and its message says redirects are not followed.
///
/// # Errors
/// [`AppError::Cancelled`] when `cancel` fires, [`AppError::Network`] on transport, status,
/// size or encoding problems.
pub async fn download(
    client: &reqwest::Client,
    url: &str,
    cancel: Option<&CancelToken>,
) -> Result<String, AppError> {
    until_cancelled(cancel, fetch_body(client, url))
        .await
        .ok_or_else(AppError::cancelled)?
}

async fn fetch_body(client: &reqwest::Client, url: &str) -> Result<String, AppError> {
    let mut response = client
        .get(url)
        .timeout(FETCH_TIMEOUT)
        .send()
        .await
        .map_err(transport_error)?;
    let status = response.status();
    if !status.is_success() {
        let note = if status.is_redirection() {
            " (redirects are not followed)"
        } else {
            ""
        };
        return Err(AppError::network(format!("{HTTP_PREFIX}{status}{note}")));
    }
    let too_large = || AppError::network(TOO_LARGE);
    let announced = response.content_length();
    if announced.is_some_and(|len| len > MAX_BODY_BYTES) {
        return Err(too_large());
    }
    // At most MAX_BODY_BYTES (checked above), so the reservation is bounded.
    let mut body =
        Vec::with_capacity(announced.map_or(0, |len| usize::try_from(len).unwrap_or_default()));
    while let Some(chunk) = response.chunk().await.map_err(transport_error)? {
        if u64::try_from(body.len() + chunk.len()).map_or(true, |len| len > MAX_BODY_BYTES) {
            return Err(too_large());
        }
        body.extend_from_slice(&chunk);
    }
    String::from_utf8(body).map_err(|_| AppError::network(NOT_UTF8))
}

#[cfg(test)]
mod tests {
    use spanbay_llm_domain::llm::models_dev::error_kind;
    use spanbay_model::model_catalog::CatalogSyncErrorKind as K;

    use super::*;

    /// Serves `head` and then `body` once on a loopback port; returns the URL.
    async fn serve_once(head: &'static str, body: Vec<u8>) -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut buffer = [0_u8; 4096];
            let _ = socket.read(&mut buffer).await;
            let _ = socket.write_all(head.as_bytes()).await;
            let _ = socket.write_all(&body).await;
            let _ = socket.shutdown().await;
        });
        format!("http://127.0.0.1:{port}/api.json")
    }

    #[tokio::test]
    async fn download_failures_carry_the_prefix_their_kind_is_read_back_from() {
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .build()
            .unwrap();
        let kind_of = |result: Result<String, AppError>| error_kind(result.unwrap_err().message());

        let url = serve_once(
            "HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\n",
            b"{}".to_vec(),
        )
        .await;
        assert_eq!(download(&client, &url, None).await.unwrap(), "{}");

        let url = serve_once(
            "HTTP/1.1 301 Moved Permanently\r\nlocation: /x\r\ncontent-length: 0\r\n\r\n",
            Vec::new(),
        )
        .await;
        let error = download(&client, &url, None).await.unwrap_err();
        assert!(
            error.message().ends_with("(redirects are not followed)"),
            "{error}"
        );
        assert_eq!(error_kind(error.message()), (K::Http, Some(301)));

        let url = serve_once(
            "HTTP/1.1 200 OK\r\ncontent-length: 16777217\r\n\r\n",
            Vec::new(),
        )
        .await;
        assert_eq!(
            kind_of(download(&client, &url, None).await),
            (K::TooLarge, None)
        );

        // No Content-Length: the running total stops the read.
        let mut chunked = Vec::new();
        let piece = vec![b'a'; 1024 * 1024];
        for _ in 0..17 {
            chunked.extend_from_slice(format!("{:x}\r\n", piece.len()).as_bytes());
            chunked.extend_from_slice(&piece);
            chunked.extend_from_slice(b"\r\n");
        }
        chunked.extend_from_slice(b"0\r\n\r\n");
        let url = serve_once(
            "HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n",
            chunked,
        )
        .await;
        assert_eq!(
            kind_of(download(&client, &url, None).await),
            (K::TooLarge, None)
        );

        let url = serve_once(
            "HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\n",
            vec![0xff, 0xfe],
        )
        .await;
        assert_eq!(
            kind_of(download(&client, &url, None).await),
            (K::Invalid, None)
        );
    }
}
