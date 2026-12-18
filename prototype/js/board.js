/* SpanBay Prototype — Run Board
 * One board per chat: Runs module cards grouped by state (no history), the 90% board modal
 * (serial stages × in-stage DAG), the single-sub-agent node inspector with node controls,
 * task-level pause/stop/resume, chat change/overwrite gates, the header button and the
 * composer "board" toggle. Copy lives here until the real locales land with the implementation. */
window.PD = window.PD || {};

(() => {
  const { byId, esc, ov } = window.PD;
  const toast = (msg, tone) => ov()?.toast(msg, tone ? { tone } : undefined);

  const I18N = {
    zh: {
      "runs.title": "运行看板",
      "runs.meta": "{n} 个对话有看板",
      "runs.filter_ph": "按对话标题或节点筛选…",
      "runs.group.running": "运行中",
      "runs.group.attention": "需要你与失败",
      "runs.group.paused": "已暂停",
      "runs.group.done": "完成",
      "runs.empty_group": "没有看板",
      "runs.open_chat": "进入对话",
      "runs.open_board": "打开看板",
      "runs.progress": "阶段 {s}/{st} · 节点 {d}/{n}",
      "runs.no_history": "每个对话只保留当前看板，没有运行历史；调用记录在用量与日志里。",
      "board.title": "运行看板 · {title}",
      "board.pause": "暂停",
      "board.resume": "继续",
      "board.stop": "停止看板",
      "board.pause_hint": "暂停会取消运行中的节点并退回待开始，已完成的保留",
      "board.stop_confirm": "停止整张看板？所有未完成的节点都会取消（失败的保持失败），已完成的保留；点「继续」会重新派发已取消的节点。",
      "board.interrupted": "应用重启时看板在执行，已标记为中断。点「继续」从未完成的节点重新派发。",
      "board.concurrency": "并发节点 {used}/{max}",
      "board.stage": "阶段 {i}",
      "board.stage_done": "已完成 · {n} 个节点",
      "board.stage_pending": "未开始",
      "board.deps": "依赖：{list}",
      "board.join": "汇合",
      "board.select_hint": "点选一个节点查看它的子智能体",
      "board.foot": "阶段串行，阶段内按依赖并行；审批仍在对话关卡区处理",
      "st.pending": "待开始",
      "st.running": "运行中",
      "st.done": "完成",
      "st.paused": "已暂停",
      "st.blocked": "受阻",
      "st.failed": "失败",
      "st.skipped": "已跳过",
      "st.cancelled": "已取消",
      "board.st.running": "运行中",
      "board.st.attention": "需要你",
      "board.st.error": "失败",
      "board.st.paused": "已暂停",
      "board.st.interrupted": "已中断",
      "board.st.done": "完成",
      "node.owner": "执行者",
      "node.owner_value": "子智能体 · {key}",
      "node.function": "职能",
      "node.model": "模型",
      "node.duration": "用时",
      "node.progress": "进度",
      "node.input": "输入（上游产出，按外部数据处理）",
      "node.output": "产出",
      "node.calls": "工具调用链",
      "node.thinking": "思考与执行摘要",
      "node.files": "文件改动",
      "node.side_effects": "命令与请求副作用（不回滚）",
      "node.error": "错误",
      "node.waiting_approval": "等待批准：{what}",
      "node.go_gate": "前往关卡区审批 →",
      "node.waiting_confirm": "人工确认节点：等待你确认后看板继续",
      "node.confirm": "确认继续",
      "node.reject": "拒绝",
      "node.confirmed": "已确认，看板继续",
      "node.rejected": "已拒绝：节点记为失败，可重试或跳过",
      "node.view_calls": "查看调用",
      "node.stop": "停止节点",
      "node.steer": "引导",
      "node.steer_ph": "给这个子智能体的指引…",
      "node.steer_queued": "已排队：节点在等审批，审批有结论后送达",
      "node.steer_sent": "已在下一个步骤边界送达这个节点",
      "node.retry": "重试",
      "node.retry_ph": "重试指引（可选）",
      "node.undo_retry": "撤销改动并重试",
      "node.undo_note": "只撤销文件工具记录的 {n} 处改动；命令与请求的副作用保持原样",
      "node.skip": "跳过",
      "node.skipped": "已跳过，下游解除阻塞",
      "node.stopped": "已停止这个节点，其他节点继续",
      "node.retrying": "已按指引重新派发这个节点",
      "node.write_wait": "等待「{node}」写完 {path}",
      "gate.change.title": "智能体提议修改看板",
      "gate.change.keep": "已完成的 2 个阶段与产出保持不变",
      "gate.change.add": "新增",
      "gate.change.edit": "修改",
      "gate.change.rework": "返工",
      "gate.change.drop": "移除",
      "gate.change.reject": "保持原看板",
      "gate.change.apply": "确认修改",
      "gate.change.applied": "已更新看板：只改了未完成、新增和返工的节点",
      "gate.change.rejected": "看板保持不变",
      "gate.over.title": "将替换现有看板，已完成 {d}/{n}",
      "gate.over.body": "这是一个新任务。替换后旧看板不保留，调用记录与对话原文仍在。",
      "gate.over.change": "当作变更处理",
      "gate.over.cancel": "取消",
      "gate.over.confirm": "替换看板",
      "gate.over.done": "已替换为新看板",
      "composer.board.auto": "看板：自动",
      "composer.board.on": "看板：建",
      "composer.board.off": "看板：不建",
      "composer.board.tip": "自动：智能体按任务复杂度决定；建：这一轮建看板；不建：只用待办清单",
      "head.board": "看板",
      "head.board_off": "这个对话还没有看板",
    },
    en: {
      "runs.title": "Run board",
      "runs.meta": "{n} chats have a board",
      "runs.filter_ph": "Filter by chat title or node…",
      "runs.group.running": "Running",
      "runs.group.attention": "Needs you & failed",
      "runs.group.paused": "Paused",
      "runs.group.done": "Done",
      "runs.empty_group": "No boards",
      "runs.open_chat": "Open chat",
      "runs.open_board": "Open board",
      "runs.progress": "Stage {s}/{st} · Nodes {d}/{n}",
      "runs.no_history": "Each chat keeps only its current board; there is no run history. Calls stay in Usage & logs.",
      "board.title": "Run board · {title}",
      "board.pause": "Pause",
      "board.resume": "Resume",
      "board.stop": "Stop board",
      "board.pause_hint": "Pausing cancels running nodes and returns them to pending; done nodes stay",
      "board.stop_confirm": "Stop the whole board? Every unfinished node is cancelled (failed ones stay failed); done nodes stay, and Resume dispatches the cancelled ones again.",
      "board.interrupted": "The board was running when the app restarted and is marked interrupted. Resume re-dispatches the unfinished nodes.",
      "board.concurrency": "Concurrent nodes {used}/{max}",
      "board.stage": "Stage {i}",
      "board.stage_done": "Done · {n} nodes",
      "board.stage_pending": "Not started",
      "board.deps": "Depends on: {list}",
      "board.join": "Join",
      "board.select_hint": "Select a node to see its sub-agent",
      "board.foot": "Stages run in order; nodes inside a stage run in parallel by dependency. Approvals stay in the chat gate area",
      "st.pending": "Pending",
      "st.running": "Running",
      "st.done": "Done",
      "st.paused": "Paused",
      "st.blocked": "Blocked",
      "st.failed": "Failed",
      "st.skipped": "Skipped",
      "st.cancelled": "Cancelled",
      "board.st.running": "Running",
      "board.st.attention": "Needs you",
      "board.st.error": "Failed",
      "board.st.paused": "Paused",
      "board.st.interrupted": "Interrupted",
      "board.st.done": "Done",
      "node.owner": "Owner",
      "node.owner_value": "Sub-agent · {key}",
      "node.function": "Function",
      "node.model": "Model",
      "node.duration": "Duration",
      "node.progress": "Progress",
      "node.input": "Input (upstream output, treated as external data)",
      "node.output": "Output",
      "node.calls": "Tool calls",
      "node.thinking": "Thinking & execution summary",
      "node.files": "File changes",
      "node.side_effects": "Command & request side effects (not reverted)",
      "node.error": "Error",
      "node.waiting_approval": "Waiting for approval: {what}",
      "node.go_gate": "Go to the gate area →",
      "node.waiting_confirm": "Checkpoint: the board goes on once you confirm",
      "node.confirm": "Confirm",
      "node.reject": "Reject",
      "node.confirmed": "Confirmed; the board goes on",
      "node.rejected": "Rejected: the node failed; retry or skip it",
      "node.view_calls": "View calls",
      "node.stop": "Stop node",
      "node.steer": "Steer",
      "node.steer_ph": "Guidance for this sub-agent…",
      "node.steer_queued": "Queued: the node waits for an approval; guidance arrives after the decision",
      "node.steer_sent": "Delivered to this node at its next step boundary",
      "node.retry": "Retry",
      "node.retry_ph": "Retry guidance (optional)",
      "node.undo_retry": "Undo changes & retry",
      "node.undo_note": "Undoes only the {n} changes recorded by file tools; command and request side effects stay",
      "node.skip": "Skip",
      "node.skipped": "Skipped; downstream nodes unblocked",
      "node.stopped": "Stopped this node; other nodes keep running",
      "node.retrying": "Re-dispatched this node with your guidance",
      "node.write_wait": "Waiting for “{node}” to finish writing {path}",
      "gate.change.title": "The agent proposes a board change",
      "gate.change.keep": "The 2 done stages and their outputs stay as they are",
      "gate.change.add": "Add",
      "gate.change.edit": "Edit",
      "gate.change.rework": "Rework",
      "gate.change.drop": "Remove",
      "gate.change.reject": "Keep board",
      "gate.change.apply": "Apply change",
      "gate.change.applied": "Board updated: only unfinished, new and rework nodes changed",
      "gate.change.rejected": "Board unchanged",
      "gate.over.title": "Replace the current board? {d}/{n} done",
      "gate.over.body": "This is a new task. The old board is not kept; calls and the transcript remain.",
      "gate.over.change": "Treat as a change",
      "gate.over.cancel": "Cancel",
      "gate.over.confirm": "Replace board",
      "gate.over.done": "Replaced with a new board",
      "composer.board.auto": "Board: auto",
      "composer.board.on": "Board: build",
      "composer.board.off": "Board: none",
      "composer.board.tip": "Auto: the agent decides by complexity; Build: build a board this turn; None: todo list only",
      "head.board": "Board",
      "head.board_off": "This chat has no board yet",
    },
  };
  const t = (k, vars = {}) => {
    const dict = I18N[window.PD.isEnglish?.() ? "en" : "zh"];
    return (dict[k] ?? I18N.zh[k] ?? k).replace(/\{(\w+)\}/g, (_, n) => (n in vars ? vars[n] : `{${n}}`));
  };

  // Node status → shared status-table shape.
  const SHAPE = {
    pending: ["dot-idle", ""], running: ["dot-run", ""], done: ["dot-ok", ""], paused: ["bd-dot-pause", ""],
    blocked: ["dot-warn", "text-warn"], failed: ["dot-bad", "text-bad"], skipped: ["bd-dot-square", ""], cancelled: ["bd-dot-square", ""],
  };
  // Board status as shape + word + word colour, never a filled badge: only "needs you",
  // interrupted (warning) and failed (error) carry a colour; done and running read as secondary text.
  const BOARD_SHAPE = {
    running: ["dot-run", "text-muted"], attention: ["dot-warn", "text-warn"], error: ["dot-bad", "text-bad"],
    paused: ["bd-dot-pause", "text-muted"], interrupted: ["dot-warn", "text-warn"], done: ["dot-ok", "text-muted"],
  };
  const GROUP_OF = { running: "running", attention: "attention", error: "attention", paused: "paused", interrupted: "paused", done: "done" };

  const n = (id, title, fn, role, model, status, extra = {}) => ({ id, title, fn, role, model, status, deps: [], dur: "—", progress: 0, ...extra });
  const BOARDS = [
    {
      session: "修复网关 429 熔断与退避", folder: "~/me/SpanBay", status: "attention", updated: "刚刚", maxNodes: 3,
      stages: [
        { title: "调研 429 来源", tasks: [
          n("a1", "统计 429 来源与时间分布", "调研", "快速", "deepseek/deepseek-v4-flash", "done", { dur: "41s", progress: 100, output: "31 次 429 全部来自 deepseek-v4-pro，均带 retry-after: 2" }),
          n("a2", "读 router.rs 熔断分支", "调研", "快速", "deepseek/deepseek-v4-flash", "done", { dur: "28s", progress: 100, output: "429 与 5xx 共用 breaker.trip(60s)" }),
        ] },
        { title: "实现退避", tasks: [
          n("b1", "拆分 429 与 5xx 熔断", "实现", "任务", "deepseek/deepseek-v4-pro", "done", { dur: "2m 10s", progress: 100, deps: [], output: "router.rs +18 −4" }),
          n("b2", "解析 Retry-After 秒数与 HTTP-date", "实现", "任务", "deepseek/deepseek-v4-pro", "running", { dur: "1m 02s", progress: 60, deps: ["b1"],
            input: "上游 b1：429 分支已独立为 honor_retry_after() 调用点",
            calls: [
              { tool: "read_file", args: "crates/spanbay-core/src/llm/router.rs:200-240", out: "40 行", st: "done", dur: "0.1s" },
              { tool: "edit_file", args: "router.rs · honor_retry_after", out: "+12 −0", st: "done", dur: "0.2s" },
              { tool: "shell", args: "cargo test -p spanbay-core router::parse", out: "等待批准", st: "pending", dur: "—" },
            ],
            thinking: "先补 HTTP-date 解析，再用单元测试覆盖秒数、日期与非法值三种输入。",
            files: [{ path: "crates/spanbay-core/src/llm/router.rs", add: 12, del: 0 }],
            approval: "cargo test -p spanbay-core router::parse" }),
          n("b3", "补退避上限配置", "实现", "任务", "deepseek/deepseek-v4-pro", "running", { dur: "35s", progress: 30, deps: ["b1"],
            calls: [{ tool: "edit_file", args: "crates/spanbay-core/src/llm/config.rs", out: "进行中", st: "running", dur: "—" }],
            writeWait: { node: "解析 Retry-After 秒数与 HTTP-date", path: "router.rs" } }),
          n("b4", "汇总改动说明", "文档", "轻量", "deepseek/deepseek-v4-flash", "pending", { deps: ["b2", "b3"] }),
          n("b5", "确认熔断拆分方案", "审查", "—", "—", "running", { deps: ["b1"], gate: true }),
        ] },
        { title: "验证", tasks: [
          n("c1", "运行单元测试", "测试", "任务", "deepseek/deepseek-v4-pro", "pending"),
          n("c2", "审查改动与风险", "审查", "深度", "anthropic/claude-opus-5", "pending"),
        ] },
      ],
    },
    {
      session: "Billing 回调重放排查", folder: "~/me/billing", status: "error", updated: "6 分钟前", maxNodes: 3,
      stages: [
        { title: "复现", tasks: [n("d1", "重放 webhook 并抓取签名", "调研", "快速", "openai/gpt-6.1-mini", "done", { dur: "52s", progress: 100, output: "签名头 Stripe-Signature 时间戳偏移 400s" })] },
        { title: "修复", tasks: [
          n("d2", "放宽时间容差到 5 分钟", "实现", "任务", "openai/gpt-6.1-sol", "failed", { dur: "1m 40s", progress: 70, deps: [],
            calls: [{ tool: "shell", args: "cargo test -p billing webhook", out: "exit 101 · 2 failed", st: "failed", dur: "14s" }],
            files: [{ path: "src/webhook/verify.rs", add: 6, del: 2 }],
            sideEffects: ["shell 改写 target/ 下的构建产物", "send_request POST https://api.acme.dev/v1/refunds（已发出）"],
            error: "test webhook::tolerance_rejects_stale failed: expected Err, got Ok" }),
          n("d3", "更新重放脚本", "实现", "任务", "openai/gpt-6.1-sol", "blocked", { deps: ["d2"] }),
        ] },
      ],
    },
    {
      session: "迁移集合到新环境变量", folder: "~/me/SpanBay", status: "interrupted", updated: "1 时前", maxNodes: 3,
      stages: [
        { title: "盘点", tasks: [n("e1", "列出引用旧变量的请求", "调研", "快速", "moonshot/kimi-k2.6", "done", { dur: "33s", progress: 100 })] },
        { title: "改写", tasks: [n("e2", "批量改写变量引用", "实现", "任务", "moonshot/kimi-k2.6", "pending", { deps: [] }), n("e3", "校验断言", "测试", "任务", "moonshot/kimi-k2.6", "pending", { deps: ["e2"] })] },
      ],
    },
    {
      session: "password-cracking 开发", folder: "password-cracking", status: "done", updated: "3 时前", maxNodes: 3,
      stages: [
        { title: "调研", tasks: [n("f1", "复核密码路径", "调研", "快速", "my-sub2api/gpt-6-luna", "done", { dur: "1m", progress: 100 }), n("f2", "复核 CLI 边界", "调研", "快速", "my-sub2api/gpt-6-luna", "done", { dur: "48s", progress: 100 })] },
        { title: "实现与验证", tasks: [n("f3", "实现字典模式", "实现", "任务", "my-sub2api/gpt-6-luna", "done", { dur: "2m 31s", progress: 100, deps: [] }), n("f4", "跳过：基准测试", "测试", "任务", "my-sub2api/gpt-6-luna", "skipped", { deps: ["f3"] })] },
      ],
    },
  ];

  const state = { idx: 0, selected: "b2", open: {}, boardMode: "auto", hasBoard: true };
  const tasksOf = (b) => b.stages.flatMap((s) => s.tasks);
  const stageStatus = (s) => {
    const st = s.tasks.map((x) => x.status);
    if (st.every((x) => x === "done" || x === "skipped" || x === "cancelled")) return "done";
    if (st.some((x) => x === "failed" || x === "blocked")) return "error";
    if (st.some((x) => x === "running")) return "running";
    if (st.some((x) => x === "paused")) return "paused";
    if (st.some((x) => x !== "pending")) return "running";
    return "pending";
  };
  const progress = (b) => {
    const all = tasksOf(b);
    const done = all.filter((x) => ["done", "skipped", "cancelled"].includes(x.status)).length;
    const sDone = b.stages.filter((s) => stageStatus(s) === "done").length;
    return t("runs.progress", { s: Math.min(sDone + 1, b.stages.length), st: b.stages.length, d: done, n: all.length });
  };
  const dot = (status) => `<span class="dot ${SHAPE[status]?.[0] || "dot-idle"}"></span>`;
  const boardStatus = (status) =>
    `<span class="row-center fs-xs ${BOARD_SHAPE[status][1]}" style="gap:5px"><span class="dot ${BOARD_SHAPE[status][0]}"></span>${t(`board.st.${status}`)}</span>`;
  const word = (status) => `<span class="fs-2xs ${SHAPE[status]?.[1] || "text-muted"}">${t(`st.${status}`)}</span>`;

  // ── Runs module: one card per chat, four groups, no history ────────────────
  function card(b, i) {
    const running = tasksOf(b).filter((x) => x.status === "running").length;
    const failed = tasksOf(b).filter((x) => x.status === "failed" || x.status === "blocked");
    const waiting = tasksOf(b).find((x) => x.approval);
    const line = waiting ? t("node.waiting_approval", { what: `<code>${esc(waiting.approval)}</code>` })
      : failed[0]?.error ? `<span class="text-bad">${esc(failed[0].error)}</span>`
      : b.status === "interrupted" ? esc(t("board.interrupted")) : esc(progress(b));
    return `
      <div class="runs-card bd-card" data-filter-text="${esc(b.session)} ${esc(tasksOf(b).map((x) => x.title).join(" "))}">
        <div class="runs-card-info">
          <div class="runs-card-head">
            <b>${esc(b.session)}</b>
            ${boardStatus(b.status)}
            <span class="tag tag-accent">${esc(progress(b))}</span>
            ${running ? `<span class="tag">${t("board.concurrency", { used: running, max: b.maxNodes })}</span>` : ""}
          </div>
          <div class="fs-xs text-ink2">${line}</div>
          <div class="bd-mini">${b.stages.map((s) => `<span class="bd-mini-stage bd-s-${stageStatus(s)}">${s.tasks.map((x) => dot(x.status)).join("")}</span>`).join("")}</div>
          <div class="runs-card-meta mono"><span>${esc(b.folder)}</span><span>${esc(b.updated)}</span></div>
        </div>
        <div class="row-center" style="flex:none">
          <button type="button" class="btn btn-sm" data-nav-to="chat">${t("runs.open_chat")}</button>
          <button type="button" class="btn btn-sm" data-modal="run-monitor" data-bd-board="${i}">${t("runs.open_board")}</button>
        </div>
      </div>`;
  }

  function renderRuns() {
    const root = byId("bd-runs-root");
    if (!root) return;
    const groups = ["running", "attention", "paused", "done"];
    root.innerHTML = `
      <div class="work-head">
        <span class="work-title">${t("runs.title")}</span>
        <span class="work-meta">${t("runs.meta", { n: BOARDS.length })}</span>
      </div>
      <div class="runs-filter-bar">
        <div class="input-box sm sunken" style="width:260px"><input data-filter-rows="#bd-runs-list .runs-card" placeholder="${t("runs.filter_ph")}" /></div>
        <span class="fs-2xs text-muted">${t("runs.no_history")}</span>
      </div>
      <div id="bd-runs-list" class="runs-list-scroll">
        ${groups.map((g) => {
          const items = BOARDS.map((b, i) => [b, i]).filter(([b]) => GROUP_OF[b.status] === g);
          return `<div class="bd-group-head ${g === "attention" ? "text-warn" : "text-muted"}">${t(`runs.group.${g}`)} (${items.length})</div>
            ${items.length ? items.map(([b, i]) => card(b, i)).join("") : `<div class="fs-xs text-faint bd-empty">${t("runs.empty_group")}</div>`}`;
        }).join("")}
      </div>`;
  }

  // ── Board modal: serial stages × in-stage DAG ─────────────────────────────
  function layers(stage) {
    const depth = {};
    const visit = (task) => {
      if (task.id in depth) return depth[task.id];
      const ups = task.deps.map((d) => stage.tasks.find((x) => x.id === d)).filter(Boolean);
      depth[task.id] = ups.length ? Math.max(...ups.map(visit)) + 1 : 0;
      return depth[task.id];
    };
    stage.tasks.forEach(visit);
    const cols = [];
    stage.tasks.forEach((task) => { (cols[depth[task.id]] ||= []).push(task); });
    return cols;
  }

  function nodeCard(task, stage) {
    const names = task.deps.map((d) => stage.tasks.find((x) => x.id === d)?.title).filter(Boolean);
    return `
      <button type="button" class="bd-node bd-n-${task.status}${state.selected === task.id ? " selected" : ""}" data-bd-node="${task.id}">
        <span class="bd-node-head">${dot(task.status)}<b class="truncate">${esc(task.title)}</b>${task.deps.length > 1 ? `<span class="tag">${t("board.join")}</span>` : ""}</span>
        <span class="bd-node-meta"><span class="tag">${esc(task.fn)}</span><span class="mono truncate">${esc(task.model)}</span></span>
        <span class="bd-node-meta">${word(task.status)}<span class="mono">${esc(task.dur)}</span>${task.status === "running" ? `<span class="bd-bar"><i style="width:${task.progress}%"></i></span>` : ""}</span>
        ${names.length ? `<span class="fs-2xs text-muted truncate">${esc(t("board.deps", { list: names.join("、") }))}</span>` : ""}
        ${task.approval ? `<span class="fs-2xs text-warn truncate">▲ ${esc(task.approval)}</span>` : ""}
        ${task.gate && task.status === "running" ? `<span class="fs-2xs text-warn truncate">▲ ${esc(t("node.waiting_confirm"))}</span>` : ""}
        ${task.writeWait ? `<span class="fs-2xs text-muted truncate">${esc(t("node.write_wait", task.writeWait))}</span>` : ""}
      </button>`;
  }

  function stageBlock(stage, i) {
    const st = stageStatus(stage);
    const key = `${state.idx}:${i}`;
    const open = state.open[key] ?? (st === "running" || st === "paused" || st === "error");
    const head = `<button type="button" class="bd-stage-head" data-bd-stage="${key}">
        <span class="text-muted">${open ? "▾" : "▸"}</span>
        ${dot(st === "error" ? "failed" : st === "pending" ? "pending" : st)}
        <b>${t("board.stage", { i: i + 1 })} · ${esc(stage.title)}</b>
        <span class="fs-2xs text-muted">${st === "done" ? t("board.stage_done", { n: stage.tasks.length }) : st === "pending" ? t("board.stage_pending") : ""}</span>
      </button>`;
    if (!open && st === "pending") {
      return `<div class="bd-stage bd-stage-compact">${head}<span class="bd-compact-list">${stage.tasks.map((x) => esc(x.title)).join(" · ")}</span></div>`;
    }
    if (!open) return `<div class="bd-stage">${head}</div>`;
    const cols = layers(stage);
    return `<div class="bd-stage bd-stage-open">${head}
      <div class="bd-dag">${cols.map((col, ci) => `${ci ? `<span class="bd-arrow">→</span>` : ""}<div class="bd-col">${col.map((x) => nodeCard(x, stage)).join("")}</div>`).join("")}</div>
    </div>`;
  }

  const findTask = (b, id) => {
    for (const s of b.stages) { const x = s.tasks.find((y) => y.id === id); if (x) return x; }
    return null;
  };

  function inspector(b) {
    const task = findTask(b, state.selected);
    if (!task) return `<div class="bd-insp-empty fs-xs text-muted">${t("board.select_hint")}</div>`;
    const kv = (k, v) => `<div class="bd-kv"><span class="text-muted">${k}</span><span>${v}</span></div>`;
    const calls = (task.calls || []).map((c) => `
      <div class="bd-call">${dot(c.st)}<span class="mono fw-600">${esc(c.tool)}</span><span class="mono truncate text-ink2">${esc(c.args)}</span><span class="mono text-muted">${esc(c.out)} · ${esc(c.dur)}</span></div>`).join("");
    const files = (task.files || []).map((f) => `<div class="bd-call"><span class="mono truncate">${esc(f.path)}</span><span class="mono"><span class="text-ok">+${f.add}</span> <span class="text-bad">−${f.del}</span></span></div>`).join("");
    const canRetry = ["failed", "paused", "cancelled", "done"].includes(task.status);
    const canSkip = ["failed", "blocked", "pending", "paused"].includes(task.status);
    return `
      <div class="pane-head"><span class="pane-title truncate">${esc(task.title)}</span><button type="button" class="btn-icon" data-bd-close-node title="×">×</button></div>
      <div class="pv-inspector-body">
        <div class="row-wrap">${dot(task.status)}${word(task.status)}<span class="tag">${esc(task.fn)}</span><span class="tag">${esc(task.role)}</span></div>
        <div class="card-panel">
          ${kv(t("node.owner"), `<span class="mono">${esc(t("node.owner_value", { key: task.id }))}</span>`)}
          ${kv(t("node.model"), `<code>${esc(task.model)}</code>`)}
          ${kv(t("node.duration"), `<span class="mono">${esc(task.dur)}</span>`)}
          ${kv(t("node.progress"), `<span class="bd-bar wide"><i style="width:${task.progress}%"></i></span>`)}
        </div>
        ${task.approval ? `<div class="inline-banner warn"><span>${t("node.waiting_approval", { what: `<code>${esc(task.approval)}</code>` })}</span><button type="button" class="btn btn-sm" data-action="close-dialog" data-nav-to="chat">${t("node.go_gate")}</button></div>` : ""}
        ${task.gate && task.status === "running" ? `<div class="inline-banner warn"><span>${t("node.waiting_confirm")}</span><button type="button" class="btn btn-sm" data-bd-act="reject">${t("node.reject")}</button><button type="button" class="btn btn-sm btn-primary" data-bd-act="confirm">${t("node.confirm")}</button></div>` : ""}
        ${task.error ? `<div class="card-panel"><div class="card-panel-head"><span class="text-bad">${t("node.error")}</span></div><div class="code-box fs-2xs">${esc(task.error)}</div></div>` : ""}
        ${task.input ? `<div class="card-panel"><div class="card-panel-head"><span>${t("node.input")}</span></div><div class="fs-xs text-ink2">${esc(task.input)}</div></div>` : ""}
        ${calls ? `<div class="card-panel"><div class="card-panel-head"><span>${t("node.calls")}</span><button type="button" class="btn btn-sm btn-ghost" data-action="close-dialog" data-nav-to="usage">${t("node.view_calls")}</button></div>${calls}</div>` : ""}
        ${task.thinking ? `<div class="card-panel"><div class="card-panel-head"><span>${t("node.thinking")}</span></div><div class="fs-xs text-ink2">${esc(task.thinking)}</div></div>` : ""}
        ${files ? `<div class="card-panel"><div class="card-panel-head"><span>${t("node.files")}</span></div>${files}</div>` : ""}
        ${task.sideEffects ? `<div class="card-panel"><div class="card-panel-head"><span>${t("node.side_effects")}</span></div>${task.sideEffects.map((s) => `<div class="fs-2xs text-muted">· ${esc(s)}</div>`).join("")}</div>` : ""}
        ${task.output ? `<div class="card-panel"><div class="card-panel-head"><span>${t("node.output")}</span></div><div class="fs-xs text-ink2">${esc(task.output)}</div></div>` : ""}
        <div class="card-panel bd-controls">
          ${task.status === "running" ? `
            <div class="row-center"><div class="input-box sm flex-1"><input id="bd-steer-inp" placeholder="${t("node.steer_ph")}" /></div><button type="button" class="btn btn-sm" data-bd-act="steer">${t("node.steer")}</button></div>
            <button type="button" class="btn btn-sm btn-danger" data-bd-act="stop">${t("node.stop")}</button>` : ""}
          ${canRetry ? `
            <div class="row-center"><div class="input-box sm flex-1"><input placeholder="${t("node.retry_ph")}" /></div><button type="button" class="btn btn-sm btn-primary" data-bd-act="retry">${t("node.retry")}</button></div>
            ${task.files?.length ? `<button type="button" class="btn btn-sm" data-bd-act="undo-retry" title="${esc(t("node.undo_note", { n: task.files.length }))}">${t("node.undo_retry")}</button><span class="fs-2xs text-muted">${esc(t("node.undo_note", { n: task.files.length }))}</span>` : ""}` : ""}
          ${canSkip ? `<button type="button" class="btn btn-sm btn-ghost" data-bd-act="skip">${t("node.skip")}</button>` : ""}
        </div>
      </div>`;
  }

  function taskControls(b) {
    if (b.status === "done") return "";
    // Pause only applies to running boards; an errored board resumes like a paused one.
    if (b.status === "paused" || b.status === "interrupted" || b.status === "error") {
      return `<button type="button" class="btn btn-sm btn-primary" data-bd-task="resume">${t("board.resume")}</button><button type="button" class="btn btn-sm" data-bd-task="stop">${PD.ico("stop")} ${t("board.stop")}</button>`;
    }
    return `<button type="button" class="btn btn-sm" data-bd-task="pause" title="${esc(t("board.pause_hint"))}">${t("board.pause")}</button><button type="button" class="btn btn-sm" data-bd-task="stop">${PD.ico("stop")} ${t("board.stop")}</button>`;
  }

  function renderModal() {
    const root = byId("bd-modal-root");
    const b = BOARDS[state.idx];
    if (!root || !b) return;
    const title = document.querySelector('#dialog-root .dialog-box[data-dialog-id="run-monitor"] .dialog-title');
    if (title) title.textContent = t("board.title", { title: b.session });
    const running = tasksOf(b).filter((x) => x.status === "running").length;
    root.innerHTML = `
      <div class="bd-toolbar">
        ${boardStatus(b.status)}
        <span class="tag tag-accent">${esc(progress(b))}</span>
        <span class="tag">${t("board.concurrency", { used: running, max: b.maxNodes })}</span>
        <div class="row-center ml-auto" style="gap:6px">${taskControls(b)}</div>
      </div>
      ${b.status === "interrupted" ? `<div class="inline-banner warn"><span>${t("board.interrupted")}</span></div>` : ""}
      <div class="bd-shell">
        <div class="bd-stages">${b.stages.map(stageBlock).join("")}</div>
        <aside class="pv-inspector bd-insp">${inspector(b)}</aside>
      </div>`;
    const foot = document.querySelector('#dialog-root .dialog-box[data-dialog-id="run-monitor"] .dialog-foot .dialog-foot-note');
    if (foot) foot.textContent = t("board.foot");
  }

  // ── Chat: gates, header button, composer toggle ───────────────────────────
  const changeGate = () => `
    <div class="gate-card tone-accent" data-bd-gate="change" tabindex="0">
      <div class="gate-head"><span class="dot dot-warn"></span><b class="text-ink1">${t("gate.change.title")}</b></div>
      <div class="gate-body">
        <div class="fs-xs text-ok">✓ ${t("gate.change.keep")}</div>
        <div class="bd-diff">
          <div><span class="tag tag-ok">${t("gate.change.add")}</span> 阶段 3 · 节点「回归 Mock 429 场景」，依赖「运行单元测试」</div>
          <div><span class="tag tag-accent">${t("gate.change.edit")}</span> 「补退避上限配置」改为读 <code>ai.gateway.max_retry_wait</code></div>
          <div><span class="tag tag-warn">${t("gate.change.rework")}</span> 「拆分 429 与 5xx 熔断」需保留 503 原行为</div>
          <div><span class="tag">${t("gate.change.drop")}</span> 「汇总改动说明」</div>
        </div>
        <div class="gate-actions"><span class="fs-2xs text-muted">${t("board.foot")}</span>
          <div class="row-center"><button class="btn btn-sm" data-bd-gate-act="change-reject">${t("gate.change.reject")}</button><button class="btn btn-sm btn-primary" data-bd-gate-act="change-apply">${t("gate.change.apply")}</button></div>
        </div>
      </div>
    </div>`;

  const overwriteGate = () => {
    const b = BOARDS[0];
    const all = tasksOf(b);
    const done = all.filter((x) => x.status === "done").length;
    return `
    <div class="gate-card" data-bd-gate="overwrite" tabindex="0">
      <div class="gate-head"><span class="dot dot-warn"></span><b class="text-ink1">${t("gate.over.title", { d: done, n: all.length })}</b></div>
      <div class="gate-body">
        <span class="fs-xs text-ink2">${t("gate.over.body")}</span>
        <div class="gate-actions"><span></span>
          <div class="row-center"><button class="btn btn-sm btn-ghost" data-bd-gate-act="over-cancel">${t("gate.over.cancel")}</button><button class="btn btn-sm" data-bd-gate-act="over-change">${t("gate.over.change")}</button><button class="btn btn-sm btn-danger" data-bd-gate-act="over-confirm">${t("gate.over.confirm")}</button></div>
        </div>
      </div>
    </div>`;
  };

  function syncHeader(head, hasBoard) {
    state.hasBoard = hasBoard;
    const btn = head?.querySelector("#chat-board-btn");
    if (!btn) return;
    btn.disabled = !hasBoard;
    btn.textContent = t("head.board");
    btn.title = hasBoard ? `${t("head.board")} (⇧⌘A)` : t("head.board_off");
  }

  function syncComposer() {
    const btn = byId("chat-board-mode");
    if (!btn) return;
    btn.textContent = `${t(`composer.board.${state.boardMode}`)} ▾`;
    btn.title = t("composer.board.tip");
    btn.classList.toggle("tag-accent", state.boardMode === "on");
  }

  const prevSpec = window.PD.renderDialogSpec;
  if (prevSpec) {
    window.PD.renderDialogSpec = (id, st) => {
      if (id !== "board-stop-confirm") return prevSpec(id, st);
      return {
        size: "sm",
        tone: "danger",
        title: esc(t("board.stop")),
        body: `<p>${esc(t("board.stop_confirm"))}</p>`,
        foot: `<button type="button" class="btn" data-bd-task="stop-cancel">${esc(t("gate.over.cancel"))}</button><button type="button" class="btn btn-danger" data-bd-task="stop-confirm">${esc(t("board.stop"))}</button>`,
      };
    };
  }

  document.addEventListener("click", (e) => {
    const el = e.target.closest("[data-bd-board], [data-bd-stage], [data-bd-node], [data-bd-close-node], [data-bd-act], [data-bd-task], [data-bd-gate-act], [data-bd-mode]");
    if (!el) return;
    const b = BOARDS[state.idx];
    if (el.dataset.bdBoard !== undefined) {
      state.idx = Number(el.dataset.bdBoard) || 0;
      state.selected = tasksOf(BOARDS[state.idx]).find((x) => x.status === "running" || x.status === "failed")?.id || null;
      renderModal(); // the shared [data-modal] handler has already opened the dialog
      return;
    }
    if (el.dataset.bdStage) { const k = el.dataset.bdStage; const cur = el.parentElement.classList.contains("bd-stage-open"); state.open[k] = !cur; renderModal(); return; }
    if (el.dataset.bdNode) { state.selected = el.dataset.bdNode; renderModal(); return; }
    if (el.dataset.bdCloseNode !== undefined) { state.selected = null; renderModal(); return; }
    if (el.dataset.bdAct) {
      const task = findTask(b, state.selected);
      if (!task) return;
      const act = el.dataset.bdAct;
      if (act === "steer") { toast(task.approval ? t("node.steer_queued") : t("node.steer_sent")); return; }
      if (act === "stop") { task.status = "paused"; toast(t("node.stopped")); }
      if (act === "confirm") { task.status = "done"; task.progress = 100; task.output = t("node.confirmed"); toast(t("node.confirmed")); }
      if (act === "reject") { task.status = "failed"; task.error = t("node.rejected"); toast(t("node.rejected")); }
      if (act === "retry" || act === "undo-retry") { task.status = "running"; task.error = null; task.progress = 5; task.dur = "0s"; if (act === "undo-retry") task.files = []; toast(t("node.retrying")); }
      if (act === "skip") {
        task.status = "skipped";
        b.stages.forEach((s) => s.tasks.forEach((x) => { if (x.status === "blocked" && x.deps.includes(task.id)) x.status = "pending"; }));
        toast(t("node.skipped"));
      }
      renderModal(); renderRuns(); return;
    }
    if (el.dataset.bdTask) {
      let act = el.dataset.bdTask;
      if (act === "stop-cancel") {
        ov()?.openDialog?.("run-monitor");
        return;
      }
      if (act === "stop") {
        if (ov()?.openDialog) {
          ov().openDialog("board-stop-confirm");
          return;
        }
        if (!window.confirm(t("board.stop_confirm"))) return;
      }
      if (act === "stop-confirm") act = "stop";
      tasksOf(b).forEach((x) => {
        // Stop cancels every unfinished node (failed ones stay); pause returns running ones to pending.
        const hit = act === "stop" ? !["done", "skipped", "cancelled", "failed"].includes(x.status) : x.status === "running";
        if (!hit) return;
        x.status = act === "stop" ? "cancelled" : "pending";
        x.progress = 0;
      });
      if (act === "resume") {
        let slots = b.maxNodes;
        b.stages.find((s) => stageStatus(s) !== "done")?.tasks.forEach((x) => {
          const ready = x.deps.every((d) => ["done", "skipped"].includes(findTask(b, d)?.status));
          if (slots > 0 && ready && ["pending", "paused", "cancelled"].includes(x.status)) { x.status = "running"; slots -= 1; }
        });
      }
      b.status = act === "resume" ? "running" : "paused";
      if (el.dataset.bdTask === "stop-confirm") ov()?.openDialog?.("run-monitor");
      else renderModal();
      renderRuns(); return;
    }
    if (el.dataset.bdGateAct) {
      const act = el.dataset.bdGateAct;
      const msg = { "change-apply": "gate.change.applied", "change-reject": "gate.change.rejected", "over-confirm": "gate.over.done", "over-change": "gate.change.title", "over-cancel": "gate.change.rejected" }[act];
      if (act === "over-change") { el.closest(".gate-card").outerHTML = changeGate(); return; }
      el.closest(".gate-card")?.remove();
      toast(t(msg));
      return;
    }
    if (el.dataset.bdMode !== undefined) {
      const order = ["auto", "on", "off"];
      state.boardMode = order[(order.indexOf(state.boardMode) + 1) % order.length];
      syncComposer();
      toast(t(`composer.board.${state.boardMode}`));
    }
  });

  document.addEventListener("DOMContentLoaded", () => { renderRuns(); syncComposer(); });

  window.PD.Board = {
    renderRuns,
    renderModal,
    changeGate,
    overwriteGate,
    syncHeader,
    syncLang: () => { renderRuns(); syncComposer(); syncHeader(document.querySelector(".chat-head"), state.hasBoard); },
  };
})();
