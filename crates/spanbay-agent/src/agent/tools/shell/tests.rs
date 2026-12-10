//! Tests of the `shell` tool: pure helpers (truncation, throttling, environment, workspace
//! validation) and real processes (unix).

use std::path::PathBuf;
use std::sync::Mutex;

use serde_json::json;

use spanbay_store::{Db, secrets::SqliteSecretStore};

use super::*;
use crate::agent::tools::TestParts;

const CAP: usize = 100 * 1024;
const HEAD_BYTES: usize = CAP / 2;
const TAIL_BYTES: usize = CAP - HEAD_BYTES;

struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Self {
        static COUNTER: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "spanbay-shell-{tag}-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        Self(std::fs::canonicalize(dir).unwrap())
    }

    fn dir(&self, name: &str) -> PathBuf {
        let dir = self.0.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn env_vars() -> Vec<(OsString, OsString)> {
    scrub_env(std::env::vars_os(), None, &[])
}

async fn run(
    command: &str,
    workspace: &Path,
    limit: Duration,
    cancel: &CancelToken,
) -> (ToolOutput, Vec<(OutputStream, String)>) {
    run_with(command, workspace, limit, &env_vars(), cancel).await
}

async fn run_with(
    command: &str,
    workspace: &Path,
    limit: Duration,
    env: &[(OsString, OsString)],
    cancel: &CancelToken,
) -> (ToolOutput, Vec<(OutputStream, String)>) {
    let events = Mutex::new(Vec::new());
    let sink =
        |stream: OutputStream, text: &str| events.lock().unwrap().push((stream, text.to_owned()));
    let request = RunRequest {
        command,
        workspace,
        timeout: limit,
        env,
        output_cap: CAP,
        ledger: None,
        label: "c",
    };
    let output = run_command(&request, cancel, Some(&sink), None).await;
    (output, events.into_inner().unwrap())
}

#[test]
fn pure_helpers_handle_utf8_capture_lane_workspace_and_args() {
    assert_eq!(incomplete_tail_len(b""), 0);
    assert_eq!(incomplete_tail_len(&"€".as_bytes()[..2]), 2);
    assert_eq!(incomplete_tail_len("€".as_bytes()), 0);
    assert_eq!(incomplete_tail_len(&[0xFF]), 0);

    let mut capture = Capture::new(CAP);
    let head_pad = "a".repeat(HEAD_BYTES - 1);
    let text = format!(
        "{head_pad}€{}€{}",
        "b".repeat(200_000),
        "c".repeat(TAIL_BYTES - 2)
    );
    capture.push(&text);
    let rendered = capture.render();
    assert!(!rendered.contains('\u{FFFD}') && rendered.contains("[output truncated:"));

    let start = Instant::now();
    let mut lane = Lane::new();
    assert_eq!(lane.push(b"one", start).as_deref(), Some("one"));
    assert_eq!(lane.push(b"two", start + Duration::from_millis(5)), None);
    assert_eq!(lane.tick(start + FLUSH_INTERVAL).as_deref(), Some("two"));
    let mut split_lane = Lane::new();
    let euro = "€".as_bytes();
    assert_eq!(split_lane.push(&euro[..2], start), None);
    assert_eq!(
        split_lane
            .push(&euro[2..], start + Duration::from_millis(1))
            .as_deref(),
        Some("€")
    );
    assert_eq!(
        lane.push(
            &vec![b'x'; FLUSH_BYTES],
            start + FLUSH_INTERVAL + Duration::from_millis(2)
        )
        .unwrap()
        .len(),
        FLUSH_BYTES
    );
    lane.push(
        &euro[..1],
        start + FLUSH_INTERVAL + Duration::from_millis(3),
    );
    assert_eq!(
        lane.finish(start + FLUSH_INTERVAL + Duration::from_millis(4))
            .as_deref(),
        Some("\u{FFFD}")
    );

    let scratch = Scratch::new("ws");
    let ws = scratch.dir("ws");
    let host = HostPaths::default();
    assert_eq!(validate_workspace(Some(&ws), &host).unwrap(), ws);
    assert!(validate_workspace(None, &host).is_err());
    assert!(validate_workspace(Some(Path::new("/")), &host).is_err());
    let home = HostPaths {
        home: Some(ws.clone()),
        ..HostPaths::default()
    };
    assert!(validate_workspace(Some(&ws), &home).is_err());
    #[cfg(unix)]
    {
        let link = scratch.0.join("link");
        std::os::unix::fs::symlink(&ws, &link).unwrap();
        assert!(validate_workspace(Some(&link), &home).is_err());
    }

    let max = Duration::from_secs(120);
    assert_eq!(effective_timeout(Some(0), max), Duration::from_secs(1));
    assert_eq!(effective_timeout(Some(9999), max), max);
    assert!(ShellArgs::parse(&json!({"command": "  "})).is_err());
    assert_eq!(
        ShellArgs::parse(&json!({"command": "ls", "timeout_s": 5}))
            .unwrap()
            .timeout_s,
        Some(5)
    );
}

struct Harness {
    db: Db,
    secrets: SqliteSecretStore,
    settings: Settings,
    cancel: CancelToken,
    parts: TestParts,
}

impl Harness {
    fn new() -> Self {
        let db = Db::open_in_memory().unwrap();
        let secrets = SqliteSecretStore::new(db.clone());
        Self {
            db,
            secrets,
            settings: Settings::default(),
            cancel: CancelToken::new(),
            parts: TestParts::default(),
        }
    }

    fn ctx<'a>(&'a self, workspace: Option<&'a Path>) -> ToolContext<'a> {
        ToolContext {
            workspace_dir: workspace,
            db: Some(&self.db),
            secrets: Some(&self.secrets),
            ..ToolContext::for_test(None, &self.settings, &self.cancel, &self.parts)
        }
    }
}

#[tokio::test]
async fn inspect_and_call_validate_workspace_and_run_commands() {
    let scratch = Scratch::new("inspect");
    let ws = scratch.dir("ws");
    let harness = Harness::new();
    let tool = ShellTool::new();
    let args = json!({"command": "rm -rf build"});

    let inspected = tool.inspect(&harness.ctx(Some(&ws)), &args).unwrap();
    assert!(!inspected.read_only && inspected.destructive);
    assert_eq!(
        inspected.preview,
        Some(ToolApprovalPreview::Command {
            cmd: "rm -rf build".to_owned(),
            cwd: ws.to_string_lossy().into_owned(),
        })
    );
    assert!(tool.inspect(&harness.ctx(None), &args).is_err());

    let refused = tool
        .call(
            &harness.ctx(Some(Path::new("/"))),
            json!({"command": "echo no"}),
        )
        .await;
    assert!(refused.is_error);

    #[cfg(unix)]
    {
        let ok = tool
            .call(&harness.ctx(Some(&ws)), json!({"command": "pwd; echo hi"}))
            .await;
        assert!(!ok.is_error && ok.text_content().ends_with("hi\n[exit code: 0]"));
        assert_eq!(ok.exit_code, Some(0));
    }
}

#[cfg(unix)]
fn group_alive(pgid: u32) -> bool {
    std::process::Command::new("/bin/kill")
        .args(["-0", "--", &format!("-{pgid}")])
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

#[cfg(unix)]
async fn assert_group_gone(pgid: u32) {
    for _ in 0..1500 {
        if !group_alive(pgid) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("process group {pgid} survived");
}

#[cfg(unix)]
#[tokio::test]
async fn unix_execution_streams_truncates_scrubs_env_and_kills_process_groups() {
    let scratch = Scratch::new("unix");
    let ws = scratch.dir("ws");
    let cancel = CancelToken::new();
    let limit = Duration::from_secs(10);

    let (failed, _) = run("echo bad; exit 1", &ws, limit, &cancel).await;
    assert!(failed.is_error && failed.text_content() == "bad\n[exit code: 1]");
    assert_eq!(failed.exit_code, Some(1));

    let (mixed, _) = run("printf 'a\\377b'; echo err >&2", &ws, limit, &cancel).await;
    assert!(mixed.text_content().contains("a\u{FFFD}b") && mixed.text_content().contains("err"));

    // Orphan background child holding pipe does not hang and is killed.
    let (orphan, _) = run("echo $$; sleep 30 &", &ws, limit, &cancel).await;
    assert!(!orphan.is_error);
    let orphan_pgid: u32 = orphan
        .text_content()
        .lines()
        .next()
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert_group_gone(orphan_pgid).await;

    // Timeout kills the process group.
    let (timed_out, _) = run(
        "echo $$; sleep 30",
        &ws,
        Duration::from_millis(400),
        &cancel,
    )
    .await;
    assert!(timed_out.is_error && timed_out.text_content().contains("timed out"));
    assert_eq!(timed_out.exit_code, None);
    let timeout_pgid: u32 = timed_out
        .text_content()
        .lines()
        .next()
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert_group_gone(timeout_pgid).await;

    // Env scrubbing drops secrets and honours scratch TMPDIR.
    let tmp = scratch.dir("tmp");
    let planted = [("OPENAI_API_KEY", "leak-2"), ("GITHUB_TOKEN", "leak-3")]
        .map(|(n, v)| (OsString::from(n), OsString::from(v)));
    let env = scrub_env(std::env::vars_os().chain(planted), Some(&tmp), &[]);
    let (env_out, _) = run_with("env", &ws, limit, &env, &cancel).await;
    assert!(
        !env_out.text_content().contains("leak-")
            && env_out.text_content().contains(tmp.to_str().unwrap())
    );
}

#[cfg(unix)]
#[tokio::test]
async fn cancelled_background_shell_spawns_nothing_and_drop_cleans_up_in_transit_process() {
    let scratch = Scratch::new("bg-cancel");
    let ws = scratch.dir("ws");
    let registry = crate::agent::tools::process::ProcessRegistry::new();
    let env = env_vars();
    let request = RunRequest {
        command: "sleep 30",
        workspace: &ws,
        timeout: Duration::from_secs(10),
        env: &env,
        output_cap: CAP,
        ledger: None,
        label: "bg-cancel",
    };

    // 1. Pre-cancelled token: returns cancelled error and never spawns or registers.
    let pre_cancel = CancelToken::new();
    pre_cancel.cancel();
    let out = start_background(&registry, "s1", &request, &pre_cancel).await;
    assert!(out.is_error, "{}", out.text_content());
    assert!(registry.list(None).is_empty());

    // 2. Dropping an in-transit PendingBackground tears down its process group and entry.
    let (mut command, _) = request.build();
    let started = registry
        .start_in("s1", "sleep 30", None, Some(&ws), || command.spawn())
        .unwrap();
    let pid = started.pid.expect("spawned pid");
    let pending = PendingBackground {
        registry: registry.clone(),
        handle: tokio::runtime::Handle::current(),
        process: Some(started),
    };
    drop(pending);
    assert_group_gone(pid).await;
    for _ in 0..100 {
        if registry.list(None).is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(
        registry.list(None).is_empty(),
        "dropped PendingBackground must remove the registry entry"
    );
}

#[test]
fn inspect_fails_closed_when_secret_store_is_missing_from_context() {
    let scratch = Scratch::new("missing-secrets");
    let ws = scratch.dir("ws");
    let harness = Harness::new();
    let mut ctx = harness.ctx(Some(&ws));
    ctx.secrets = None;
    let inspected = ShellTool::new()
        .inspect(&ctx, &json!({"command": "echo hi"}))
        .unwrap();
    assert!(
        inspected
            .hard_block
            .as_deref()
            .is_some_and(|msg| msg.contains("secret store is unavailable")),
        "expected fail-closed hard block when ctx.secrets is None, got: {:?}",
        inspected.hard_block
    );
}
