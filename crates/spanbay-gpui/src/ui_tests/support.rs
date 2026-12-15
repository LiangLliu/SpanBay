//! Shared harness of the headless GPUI tests: an in-memory runtime on the bridge, the mounted
//! shell, redraws, and polling by wall-clock deadline instead of by iteration count.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::{Duration, Instant};

pub(super) use std::sync::Arc;

use gpui_kit::{App, Bounds, Entity, Focusable as _, Pixels, VisualTestContext, Window};
pub(super) use gpui_kit::{AppContext as _, TestAppContext};
use spanbay_desktop::core::agent::approvals::ApprovalTicket;
use spanbay_desktop::core::agent::attention::PendingApprovalSummary;
use spanbay_desktop::core::agent::dto::ContextRef;
use spanbay_desktop::core::app::{
    EnvironmentDto, SaveEnvironmentInput, SaveRequestInput, agent_queue_add, agent_session_create,
    environment_save, llm_provider_save, request_save,
};
pub(super) use spanbay_desktop::core::app::{settings_get, workspace_create};
use spanbay_desktop::core::llm::providers::Provider;
use spanbay_desktop::core::llm::wire::{AuthStyle, Protocol, ProviderEndpoint};
use spanbay_desktop::core::model::agent::approvals::RuleContext;
use spanbay_desktop::core::model::agent::board::BoardMode;
use spanbay_desktop::core::model::agent::{
    AgentMessage, AgentRole, AgentSession, AgentSessionInput, ApprovalScope, LiveApprovalRequest,
    QueuedTurn, RiskLevel, ToolClass,
};
use spanbay_desktop::core::model::ai_request::RequestMode;
use spanbay_desktop::core::model::hub::HubPart;
use spanbay_desktop::core::model::{
    AuthConfig, EnvColor, HttpMethod, NetworkOptions, ProtocolKind, Request, RequestBody,
};
pub(super) use spanbay_desktop::runtime::DesktopRuntime;
use spanbay_desktop::state::{ComposerChipMeta, LiveApproval};
pub(super) use spanbay_desktop::state::{NavModule, SettingsSection, UtilityDialog};
use spanbay_desktop::streams::StreamReceiver;
pub(super) use spanbay_desktop::theme::PaletteId;

pub(super) use crate::bridge::CoreBridge;
pub(super) use crate::platform::GpuiHostWindow;
use crate::platform::HostCommand;
use crate::ui::{InlineToken, InputContent};
pub(super) use crate::ui::{Root, apply_palette, palette};
use crate::views::environments::state::EditableVarRow;
pub(super) use crate::views::shell::AppShell;

/// How long a poll waits for background work (Tokio blocking saves, reloads) to reach GPUI.
const POLL_BUDGET: Duration = Duration::from_secs(10);
/// Pause between polls, so Tokio threads get to run.
const TICK: Duration = Duration::from_millis(10);

/// Binds `rt` to the GPUI bridge with the Slate palette (`dark` picks the variant).
pub(super) fn bind_runtime(cx: &mut TestAppContext, rt: &Arc<DesktopRuntime>, dark: bool) {
    // Real Tokio tasks wake GPUI foreground futures from Tokio threads: opt into parking mode.
    cx.background_executor.allow_parking();
    let settings = settings_get(rt.state());
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(CoreBridge::new(Arc::clone(rt)));
        apply_palette(PaletteId::Slate, dark, &settings.appearance, cx);
    });
}

/// An in-memory runtime bound to the GPUI bridge, with the default Slate light palette applied.
pub(super) fn open_runtime(cx: &mut TestAppContext) -> Arc<DesktopRuntime> {
    let rt = Arc::new(DesktopRuntime::open_in_memory().expect("in-memory runtime"));
    bind_runtime(cx, &rt, false);
    rt
}

/// [`open_runtime`] over an on-disk database (needed by the gateway and file-backed blobs).
pub(super) fn open_disk_runtime(cx: &mut TestAppContext, db_path: &Path) -> Arc<DesktopRuntime> {
    let rt = Arc::new(DesktopRuntime::open_at(db_path).expect("disk runtime"));
    bind_runtime(cx, &rt, false);
    rt
}

/// Binds the default app shortcuts (no overrides).
pub(super) fn bind_default_shortcuts(cx: &mut TestAppContext) {
    cx.update(|cx| crate::app::actions::bind_app_shortcuts(&BTreeMap::new(), cx));
}

/// The platform's secondary-modifier keystroke: `cmd-<tail>` on macOS, `ctrl-<tail>` elsewhere.
pub(super) fn sec_key(tail: &str) -> String {
    if cfg!(target_os = "macos") {
        format!("cmd-{tail}")
    } else {
        format!("ctrl-{tail}")
    }
}

/// Focuses the shell and repaints, so the next keystrokes dispatch from the shell context.
pub(super) fn focus_shell(shell: &Entity<AppShell>, visual: &mut VisualTestContext) {
    visual.update(|window, cx| {
        shell.read(cx).focus_handle(cx).focus(window, cx);
        redraw(window, cx);
    });
}

/// Mounts an `AppShell` under `Root` in a test window.
pub(super) fn mount_shell(cx: &mut TestAppContext) -> (Entity<AppShell>, &mut VisualTestContext) {
    mount_shell_with(cx, GpuiHostWindow::pair())
}

/// [`mount_shell`] over a host pair the test keeps a handle to.
pub(super) fn mount_shell_with(
    cx: &mut TestAppContext,
    (host, rx): (Arc<GpuiHostWindow>, StreamReceiver<HostCommand>),
) -> (Entity<AppShell>, &mut VisualTestContext) {
    let mut shell = None;
    let (_root, visual) = cx.add_window_view(|window, cx| {
        let s = cx.new(|cx| AppShell::new(rx, host, window, cx));
        shell = Some(s.clone());
        Root::new(s, window, cx)
    });
    (shell.expect("mounted AppShell"), visual)
}

/// Lays out and paints the window once, so render code runs.
pub(super) fn redraw(window: &mut Window, cx: &mut App) {
    cx.default_global::<crate::ui::TestBoundsRegistry>()
        .clear_window(window.window_handle().window_id());
    window.refresh();
    window.draw(cx).clear(cx);
}

/// [`redraw`] from outside an update.
pub(super) fn draw(visual: &mut VisualTestContext) {
    visual.update(redraw);
}

/// Bounds a view registered for `selector` while it painted in `visual`'s current frame.
pub(super) fn test_bounds(
    visual: &mut VisualTestContext,
    selector: &str,
) -> Option<Bounds<Pixels>> {
    visual.update(|window, cx| {
        cx.try_global::<crate::ui::TestBoundsRegistry>()?
            .get(window.window_handle().window_id(), selector)
    })
}

/// Polls `done` until it holds or the budget runs out; `false` on timeout.
pub(super) fn poll_until(
    visual: &mut VisualTestContext,
    mut done: impl FnMut(&mut VisualTestContext) -> bool,
) -> bool {
    poll(visual, false, &mut done)
}

/// [`poll_until`], advancing the fake clock 20 ms per round so GPUI timers (debounces) fire.
pub(super) fn poll_until_ticking(
    visual: &mut VisualTestContext,
    mut done: impl FnMut(&mut VisualTestContext) -> bool,
) -> bool {
    poll(visual, true, &mut done)
}

/// Waits for an app-state predicate while refreshing the window.
pub(super) fn wait_for(visual: &mut VisualTestContext, pred: &dyn Fn(&App) -> bool) -> bool {
    wait_for_refresh(visual, pred)
}

/// [`wait_for`] accepting an owned predicate.
pub(super) fn wait_for_refresh(
    visual: &mut VisualTestContext,
    pred: impl Fn(&App) -> bool,
) -> bool {
    poll_until(visual, |visual| {
        visual.update(|window, cx| {
            window.refresh();
            pred(cx)
        })
    })
}

/// Waits for an app-state predicate while advancing GPUI's fake clock.
pub(super) fn wait_for_ticking(
    visual: &mut VisualTestContext,
    pred: &dyn Fn(&App) -> bool,
) -> bool {
    poll_until_ticking(visual, |visual| visual.update(|_, cx| pred(cx)))
}

fn poll(
    visual: &mut VisualTestContext,
    tick: bool,
    done: &mut dyn FnMut(&mut VisualTestContext) -> bool,
) -> bool {
    let deadline = Instant::now() + POLL_BUDGET;
    loop {
        if tick {
            visual
                .background_executor
                .advance_clock(Duration::from_millis(20));
        }
        visual.run_until_parked();
        if done(visual) {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(TICK);
    }
}

/// Waits until `done` holds; fails at the caller after the budget.
#[track_caller]
pub(super) fn expect_soon(
    visual: &mut VisualTestContext,
    done: impl FnMut(&mut VisualTestContext) -> bool,
) {
    assert!(poll_until(visual, done), "timed out after {POLL_BUDGET:?}");
}

/// A stored chat session with an optional title, bound folder and SpanBay workspace.
pub(super) fn seed_chat_session(
    rt: &DesktopRuntime,
    title: Option<&str>,
    workspace_dir: Option<&Path>,
    spanbay_workspace: Option<&str>,
) -> AgentSession {
    agent_session_create(
        rt.state(),
        AgentSessionInput {
            title: title.map(str::to_owned),
            workspace_dir: workspace_dir.map(|p| p.to_string_lossy().into_owned()),
            spanbay_workspace_id: spanbay_workspace.map(str::to_owned),
            ..AgentSessionInput::default()
        },
    )
    .expect("create session")
}

/// Appends a queued turn to `session_id`; returns the queue after the add.
pub(super) fn seed_queued_turn(
    rt: &DesktopRuntime,
    session_id: &str,
    parts: Vec<HubPart>,
    contexts: &[ContextRef],
) -> Vec<QueuedTurn> {
    rt.tokio_handle()
        .block_on(agent_queue_add(
            rt.state(),
            session_id,
            parts,
            Vec::new(),
            contexts,
            BoardMode::Auto,
        ))
        .expect("seed queued turn")
}

/// A stored HTTP request with no params, headers, auth or body.
pub(super) fn seed_http_request(
    rt: &DesktopRuntime,
    workspace_id: &str,
    id: &str,
    name: &str,
    method: HttpMethod,
    url: &str,
) -> Request {
    request_save(
        rt.state(),
        SaveRequestInput {
            id: id.into(),
            workspace_id: workspace_id.into(),
            collection_id: None,
            folder_id: None,
            name: name.into(),
            protocol: ProtocolKind::HttpRest,
            method,
            url: url.into(),
            query_params: Vec::new(),
            path_variables: Vec::new(),
            headers: Vec::new(),
            auth: AuthConfig::None,
            body: RequestBody::None,
            network_options: NetworkOptions::default(),
            assertions: Vec::new(),
            description: String::new(),
            pre_request_script: String::new(),
            test_script: String::new(),
            position: 0,
            mode: RequestMode::Http,
            ai: None,
            examples: None,
        },
    )
    .expect("seed request")
}

/// A stored environment with no variables and no send guard.
pub(super) fn seed_environment(
    rt: &DesktopRuntime,
    id: &str,
    workspace_id: &str,
    name: &str,
    color: Option<EnvColor>,
) -> EnvironmentDto {
    environment_save(
        rt.state(),
        SaveEnvironmentInput {
            id: id.into(),
            workspace_id: workspace_id.into(),
            name: name.into(),
            color,
            proxy_url: None,
            variables: Vec::new(),
            confirm_before_send: Some(false),
            confirm_safe_methods: Some(false),
            declared_hosts: Some(Vec::new()),
            base_revision: None,
        },
    )
    .expect("seed environment")
}

/// A stored provider with one enabled OpenAI Chat endpoint under `/v1`.
pub(super) fn seed_openai_provider(
    rt: &DesktopRuntime,
    name: &str,
    category: &str,
    base_url: &str,
    auth: AuthStyle,
) -> Provider {
    llm_provider_save(
        rt.state(),
        Provider {
            name: name.to_owned(),
            category: category.to_owned(),
            base_url: base_url.to_owned(),
            auth,
            endpoints: vec![ProviderEndpoint {
                protocol: Protocol::OpenaiChat,
                path_prefix: "/v1".to_owned(),
                auth: None,
                url_mode: Default::default(),
                enabled: true,
            }],
            ..Provider::default()
        },
    )
    .expect("seed provider")
}

/// An enabled draft variable row; a secret row carries its value as a pending secret.
pub(super) fn var_row(key: &str, value: &str, is_secret: bool) -> EditableVarRow {
    EditableVarRow {
        id: None,
        key: key.into(),
        value: Some(value.into()),
        local_value: None,
        is_secret,
        has_secret: is_secret,
        secret_hint: None,
        enabled: true,
        note: String::new(),
    }
}

/// A finished chat message with no usage, cost or attachments, created at `seq` seconds.
pub(super) fn chat_msg(
    id: &str,
    session_id: &str,
    run_id: Option<&str>,
    seq: i64,
    role: AgentRole,
    parts: Vec<HubPart>,
) -> AgentMessage {
    AgentMessage {
        id: id.to_owned(),
        session_id: session_id.to_owned(),
        run_id: run_id.map(str::to_owned),
        seq,
        role,
        parts,
        attachments: Vec::new(),
        model: None,
        usage: None,
        partial: false,
        cost_micro_usd: 0,
        cost_currency: None,
        meta: Default::default(),
        error: None,
        created_at_ms: seq * 1_000,
    }
}

/// Registers a `shell` approval in the core (so answers are accepted) and returns its ticket
/// with the matching card the chat shows.
pub(super) fn register_shell_approval(
    rt: &DesktopRuntime,
    session_id: &str,
    run_id: &str,
    call_id: &str,
    pattern: Option<&str>,
    offered: Vec<ApprovalScope>,
) -> (ApprovalTicket, LiveApproval) {
    let ticket = rt
        .state()
        .agent
        .approvals
        .register(
            PendingApprovalSummary {
                run_id: run_id.to_owned(),
                session_id: session_id.to_owned(),
                call_id: call_id.to_owned(),
                tool: "shell".to_owned(),
                reason: "mode".to_owned(),
                preview: None,
                requested_ms: 1_000,
                risk: "medium".to_owned(),
                summary: "Run cargo test".to_owned(),
                full_text: None,
                card: None,
            },
            RuleContext {
                session_id: session_id.to_owned(),
                workspace_dir: None,
                tool: "shell".to_owned(),
                pattern: pattern.map(str::to_owned),
                offered,
            },
        )
        .expect("register approval");
    let card = LiveApproval::new(
        run_id.to_owned(),
        call_id.to_owned(),
        "shell".to_owned(),
        LiveApprovalRequest {
            arguments: r#"{"command":"cargo test"}"#.to_owned(),
            class: ToolClass::Exec,
            read_only: false,
            destructive: false,
            reason: "mode".to_owned(),
            preview: None,
            risk: RiskLevel::Medium,
            summary: "Run cargo test".to_owned(),
            full_text: None,
            card: None,
            requested_at_ms: 1_000,
        },
    );
    (ticket, card)
}

/// Composer content `@<path> <suffix>` whose leading `@<path>` is one atomic file chip.
pub(super) fn file_chip_content(path: &str, suffix: &str) -> InputContent {
    let meta = ComposerChipMeta::File {
        path: path.into(),
        line_start: None,
        line_end: None,
        bytes: Some(42),
    };
    let raw = meta.raw_text();
    let tok = InlineToken::new(meta.to_token_id(), raw.clone()).with_label(meta.base_label());
    InputContent::new(format!("{raw} {suffix}"))
        .with_token(0..raw.len(), tok)
        .expect("valid file chip")
}
