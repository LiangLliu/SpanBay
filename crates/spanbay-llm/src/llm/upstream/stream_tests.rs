//! Tests of `UpstreamStream` over scripted byte streams on paused time: the idle limit counts
//! SSE events (not keep-alive bytes), `prime` is bounded, and an undecodable frame is the
//! upstream's retryable fault.

use std::time::Duration;

use bytes::Bytes;
use futures_util::StreamExt;
use futures_util::stream::{self, BoxStream};
use tokio::time::Instant;

use super::*;

type Raw = BoxStream<'static, Result<Bytes, reqwest::Error>>;

const COMMENT: &str = ": PROCESSING\n\n";
const EVENT: &str =
    "data: {\"id\":\"c\",\"model\":\"m\",\"choices\":[{\"delta\":{\"content\":\"hi\"}}]}\n\n";
const USAGE_ONLY: &str =
    "data: {\"id\":\"c\",\"model\":\"m\",\"usage\":{\"prompt_tokens\":1,\"total_tokens\":1}}\n\n";

/// Yields each `(delay, text)` after its delay, then stays silent forever.
fn script(steps: Vec<(Duration, String)>) -> Raw {
    stream::unfold(steps.into_iter(), |mut steps| async move {
        match steps.next() {
            Some((delay, text)) => {
                tokio::time::sleep(delay).await;
                Some((Ok(Bytes::from(text)), steps))
            }
            None => std::future::pending().await,
        }
    })
    .boxed()
}

fn secs(seconds: u64) -> Duration {
    Duration::from_secs(seconds)
}

fn upstream(steps: Vec<(Duration, String)>, idle: Duration) -> UpstreamStream {
    UpstreamStream::over(script(steps), Protocol::OpenaiChat, idle, None).unwrap()
}

#[tokio::test(start_paused = true)]
async fn keep_alive_comments_do_not_restart_the_idle_limit() {
    let start = Instant::now();
    let steps = (0..10).map(|_| (secs(10), COMMENT.to_owned())).collect();
    let mut stream = upstream(steps, secs(25));
    assert!(stream.next_chunk().await.unwrap().is_ok());
    assert!(stream.next_chunk().await.unwrap().is_ok());
    let error = stream.next_chunk().await.unwrap().unwrap_err();
    assert!(matches!(error, AttemptError::Timeout), "{error:?}");
    assert_eq!(start.elapsed(), secs(25));
}

#[tokio::test(start_paused = true)]
async fn an_event_restarts_the_idle_limit() {
    let start = Instant::now();
    let steps = vec![
        (secs(20), EVENT.to_owned()),
        (secs(10), COMMENT.to_owned()),
        (secs(10), COMMENT.to_owned()),
        (secs(10), COMMENT.to_owned()),
    ];
    let mut stream = upstream(steps, secs(25));
    for _ in 0..3 {
        assert!(stream.next_chunk().await.unwrap().is_ok());
    }
    // The comments after the event at t=20 give 20 + 25 = 45 s; the third one would arrive at 50.
    let error = stream.next_chunk().await.unwrap().unwrap_err();
    assert!(matches!(error, AttemptError::Timeout), "{error:?}");
    assert_eq!(start.elapsed(), secs(45));
}

#[tokio::test(start_paused = true)]
async fn prime_gives_up_on_a_stream_of_usage_events_without_content() {
    let steps = (0..MAX_PRIME_CHUNKS + 10)
        .map(|_| (Duration::ZERO, USAGE_ONLY.to_owned()))
        .collect();
    let mut stream = upstream(steps, secs(30));
    let error = stream.prime(secs(600)).await.unwrap_err();
    assert!(matches!(error, AttemptError::BadBody(_)), "{error:?}");
    assert!(error.retryable());
    assert!(error.message().contains("without any content"), "{error:?}");
}

#[tokio::test(start_paused = true)]
async fn prime_gives_up_on_keep_alive_bytes_past_the_byte_cap() {
    let comment = format!(": {}\n\n", "x".repeat(128 * 1024));
    let steps = (0..40).map(|_| (Duration::ZERO, comment.clone())).collect();
    let mut stream = upstream(steps, secs(30));
    let error = stream.prime(secs(600)).await.unwrap_err();
    assert!(matches!(error, AttemptError::BadBody(_)), "{error:?}");
}

#[tokio::test(start_paused = true)]
async fn prime_still_commits_at_the_first_content_event() {
    let steps = vec![
        (Duration::ZERO, COMMENT.to_owned()),
        (Duration::ZERO, USAGE_ONLY.to_owned()),
        (Duration::ZERO, EVENT.to_owned()),
    ];
    let mut stream = upstream(steps, secs(30));
    let buffered = stream.prime(secs(600)).await.unwrap();
    assert_eq!(buffered.len(), 3);
}

#[tokio::test(start_paused = true)]
async fn a_frame_the_decoder_rejects_is_a_retryable_bad_body() {
    let steps = vec![(Duration::ZERO, "data: <html>oops</html>\n\n".to_owned())];
    let mut stream = upstream(steps, secs(30));
    let error = stream.prime(secs(600)).await.unwrap_err();
    assert!(matches!(error, AttemptError::BadBody(_)), "{error:?}");
    assert!(error.retryable());
    assert_eq!(error.kind(), FailureKind::ProtocolMismatch);
}

#[test]
fn bad_json_and_a_bad_body_are_the_upstreams_fault_and_retryable() {
    let error = parse_json(b"<html>captive portal</html>").unwrap_err();
    assert!(matches!(error, AttemptError::BadBody(_)), "{error:?}");
    assert!(error.retryable());
    assert!(
        !AttemptError::Invalid(AppError::validation("local")).retryable(),
        "a local fault stays final"
    );
}

fn ending(frames: &[&str]) -> UpstreamStream {
    let frames: Vec<Result<Bytes, reqwest::Error>> = frames
        .iter()
        .map(|frame| Ok(Bytes::from(frame.to_string())))
        .collect();
    UpstreamStream::over(
        stream::iter(frames).boxed(),
        Protocol::OpenaiChat,
        secs(30),
        None,
    )
    .unwrap()
}

// A stream that closes cleanly after the third frame without its end marker ends with a
// truncated error, never as a complete answer; one with its end closes normally.
#[tokio::test(start_paused = true)]
async fn a_clean_close_without_the_end_marker_is_a_truncated_answer() {
    let mut cut = ending(&[EVENT, EVENT, EVENT]);
    let mut finishes = 0;
    let error = loop {
        match cut.next_chunk().await {
            Some(Ok(chunk)) => {
                finishes += chunk
                    .events
                    .iter()
                    .filter(|event| matches!(event, HubEvent::Finish { .. }))
                    .count();
            }
            Some(Err(error)) => break error,
            None => panic!("a cut stream must not end cleanly"),
        }
    };
    assert_eq!(finishes, 0);
    assert_eq!(error.kind(), FailureKind::Truncated);
    assert!(cut.next_chunk().await.is_none());

    let done = "data: {\"id\":\"c\",\"model\":\"m\",\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n";
    let mut whole = ending(&[EVENT, done]);
    while let Some(chunk) = whole.next_chunk().await {
        assert!(chunk.is_ok());
    }

    // A compatible upstream that ends with `[DONE]` and never sends a finish reason is complete.
    let mut bare = ending(&[EVENT, "data: [DONE]\n\n"]);
    while let Some(chunk) = bare.next_chunk().await {
        assert!(chunk.is_ok());
    }
}

#[tokio::test(start_paused = true)]
async fn passthrough_reports_sse_overflow_even_after_content() {
    let huge = format!("data: {}\n\n", "x".repeat(8 * 1024 * 1024 + 1));
    let mut stream = ending(&[EVENT, &huge]).lenient();
    assert!(stream.prime(secs(30)).await.is_ok());
    let error = stream.next_chunk().await.unwrap().unwrap_err();
    assert!(error.message().contains("8 MiB"), "{error:?}");

    let mut before_content = ending(&[&huge]).lenient();
    assert!(
        before_content
            .prime(secs(30))
            .await
            .unwrap_err()
            .message()
            .contains("8 MiB")
    );
}

#[tokio::test(start_paused = true)]
async fn content_then_error_in_one_chunk_commits_to_the_original_target() {
    let both = format!(
        "{EVENT}data: {{\"error\":{{\"message\":\"failed\",\"type\":\"server_error\"}}}}\n\n"
    );
    let mut stream = ending(&[&both]);
    let chunks = stream.prime(secs(30)).await.unwrap();
    assert!(chunks[0].events.iter().any(carries_content));
    assert!(
        chunks[0]
            .events
            .iter()
            .any(|event| matches!(event, HubEvent::Error { .. }))
    );
    assert!(stream.next_chunk().await.unwrap().is_ok());
    assert!(stream.next_chunk().await.is_none());
}

#[tokio::test(start_paused = true)]
async fn passthrough_holds_partial_error_frames_at_every_byte_boundary() {
    let ordinary = format!("{COMMENT}{EVENT}");
    let error = "event: error\r\ndata: {\"error\":{\"message\":\"credential 雪\",\"type\":\"server_error\"}}\r\n\r\n";
    for split in 0..=error.len() {
        let raw = stream::iter(vec![
            Ok(Bytes::from(ordinary.clone())),
            Ok(Bytes::from(error.as_bytes()[..split].to_vec())),
            Ok(Bytes::from(error.as_bytes()[split..].to_vec())),
        ])
        .boxed();
        let mut upstream = UpstreamStream::over(raw, Protocol::OpenaiChat, secs(30), None)
            .unwrap()
            .lenient();
        let first = upstream.next_chunk().await.unwrap().unwrap();
        assert_eq!(&first.raw[..], ordinary.as_bytes());
        let before = upstream.next_chunk().await.unwrap().unwrap();
        if split <= error.len() - 2 {
            assert!(
                before.raw.is_empty(),
                "released an incomplete error frame at byte {split}"
            );
            assert!(before.events.is_empty());
        }
        let mut bytes = Vec::new();
        let mut marked = Vec::new();
        let mut chunks = vec![before];
        while let Some(chunk) = upstream.next_chunk().await {
            chunks.push(chunk.unwrap());
        }
        for chunk in chunks {
            for (raw, events) in &chunk.error_frames {
                marked.extend_from_slice(&chunk.raw[raw.clone()]);
                assert!(chunk.events[events.clone()].iter().any(|event| matches!(event, HubEvent::Error { message, .. } if message == "credential 雪")));
            }
            bytes.extend_from_slice(&chunk.raw);
        }
        assert_eq!(bytes, error.as_bytes(), "lost bytes at split {split}");
        // A CR at the end of a chunk already terminates the blank line; its following LF may
        // belong to the next read. Both spellings identify the same complete error frame.
        assert_eq!(
            marked.strip_suffix(b"\n").unwrap_or(&marked),
            error.as_bytes().strip_suffix(b"\n").unwrap()
        );
    }
}

#[tokio::test(start_paused = true)]
async fn passthrough_releases_keep_alives_without_renewing_idle() {
    let start = Instant::now();
    let mut stream = upstream(
        vec![
            (Duration::ZERO, EVENT.to_owned()),
            (secs(10), ": still alive\n".to_owned()),
        ],
        secs(30),
    )
    .lenient();
    stream.prime(secs(30)).await.unwrap();
    let comment = stream.next_chunk().await.unwrap().unwrap();
    assert_eq!(&comment.raw[..], b": still alive\n");
    assert!(comment.events.is_empty());
    let error = stream.next_chunk().await.unwrap().unwrap_err();
    assert!(matches!(error, AttemptError::Timeout));
    assert_eq!(start.elapsed(), secs(30));
}

#[tokio::test(start_paused = true)]
async fn lenient_event_error_frames_never_pass_through_unmarked() {
    for (protocol, frame, want_msg) in [
        (
            Protocol::OpenaiChat,
            "event: error\ndata: invalid key sk-plain-secret\n\n",
            "invalid key sk-plain-secret",
        ),
        (
            Protocol::OpenaiChat,
            "event: ERROR\ndata: {\"message\":\"odd shape sk-odd-secret\"}\n\n",
            "{\"message\":\"odd shape sk-odd-secret\"}",
        ),
        (
            Protocol::Gemini,
            "data: {\"error\":\"gemini string sk-gem-secret\"}\n\n",
            "gemini string sk-gem-secret",
        ),
        (
            Protocol::AnthropicMessages,
            "event: error\ndata: plain eof secret",
            "plain eof secret",
        ),
    ] {
        let raw = stream::iter(vec![Ok(Bytes::from(frame))]).boxed();
        let mut stream = UpstreamStream::over(raw, protocol, secs(30), None)
            .unwrap()
            .lenient();
        let mut saw_error = false;
        let mut saw_marked = false;
        while let Some(chunk) = stream.next_chunk().await {
            let chunk = chunk.unwrap();
            if !chunk.error_frames.is_empty() {
                saw_marked = true;
            }
            if chunk
                .events
                .iter()
                .any(|e| matches!(e, HubEvent::Error { message, .. } if message == want_msg))
            {
                saw_error = true;
            }
        }
        assert!(
            saw_error,
            "{protocol:?}: missing HubEvent::Error for {frame}"
        );
        assert!(
            saw_marked,
            "{protocol:?}: missing error_frames mark for {frame}"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn eof_error_frame_after_complete_frame_preserves_preceding_bytes_and_isolates_error_range() {
    let chunk_bytes = concat!(
        "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"m1\",\"type\":\"message\",\"role\":\"assistant\",\"model\":\"claude\",\"content\":[],\"usage\":{\"input_tokens\":1,\"output_tokens\":1}}}\n\n",
        "event: error\ndata: plain eof error secret"
    );
    let raw = stream::iter(vec![Ok(Bytes::from(chunk_bytes))]).boxed();
    let mut stream = UpstreamStream::over(raw, Protocol::AnthropicMessages, secs(30), None)
        .unwrap()
        .lenient();
    let first = stream.next_chunk().await.unwrap().unwrap();
    assert!(
        !first.raw.is_empty(),
        "complete first frame bytes are preserved"
    );
    assert!(first.error_frames.is_empty());

    let eof = stream.next_chunk().await.unwrap().unwrap();
    assert_eq!(eof.error_frames.len(), 1);
    let (_, event_range) = &eof.error_frames[0];
    assert!(
        eof.events[event_range.clone()]
            .iter()
            .all(|e| matches!(e, HubEvent::Error { .. })),
        "EOF error_frames event_range must start at the Error event: {:?}",
        eof.events
    );
}

/// Yields each `(delay, text)` after its delay, then ends cleanly (EOF).
fn timed_body(steps: Vec<(Duration, String)>) -> Raw {
    stream::unfold(steps.into_iter(), |mut steps| async move {
        let (delay, text) = steps.next()?;
        tokio::time::sleep(delay).await;
        Some((Ok(Bytes::from(text)), steps))
    })
    .boxed()
}

#[tokio::test(start_paused = true)]
async fn a_slow_non_streaming_body_past_15s_finishes_within_request_timeout() {
    let start = Instant::now();
    let body = timed_body(vec![
        (secs(20), "{\"ok\":".to_owned()),
        (secs(20), "true}".to_owned()),
    ]);
    let bytes = read_body_stream(body, secs(300), None).await.unwrap();
    assert_eq!(&bytes[..], br#"{"ok":true}"#);
    assert_eq!(start.elapsed(), secs(40));

    let start = Instant::now();
    let too_slow = timed_body(vec![
        (secs(20), "{\"ok\":".to_owned()),
        (secs(20), "true}".to_owned()),
    ]);
    let err = read_body_stream(too_slow, secs(30), None)
        .await
        .unwrap_err();
    assert!(matches!(err, AttemptError::Timeout), "{err:?}");
    assert_eq!(start.elapsed(), secs(30));
}

#[tokio::test(start_paused = true)]
async fn an_error_text_read_resets_idle_on_progress_and_caps_total_duration() {
    let start = Instant::now();
    let steps = vec![
        (secs(10), "part1-".to_owned()),
        (secs(10), "part2".to_owned()),
        (secs(10), String::new()),
    ];
    let text = read_text_stream(
        script(steps),
        1024,
        ERROR_READ_TIMEOUT,
        ERROR_TOTAL_TIMEOUT,
        None,
    )
    .await;
    assert_eq!(text, "part1-part2");
    // Empty chunk at t=30 must not extend the 15s idle window started at t=20.
    assert_eq!(start.elapsed(), secs(35));

    // Slow trickle (1 byte every 10s < 15s idle) is cut off by the 60s total ceiling.
    let start = Instant::now();
    let trickle = (0..20).map(|_| (secs(10), "x".to_owned())).collect();
    let text = read_text_stream(
        script(trickle),
        1024,
        ERROR_READ_TIMEOUT,
        ERROR_TOTAL_TIMEOUT,
        None,
    )
    .await;
    assert_eq!(text, "xxxxxx");
    assert_eq!(start.elapsed(), secs(60));
}
