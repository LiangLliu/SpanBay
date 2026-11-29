/* SpanBay Prototype — Composer "/" & "@" Trigger Autocomplete + Inline Atomic Chips.
   Implements approved trigger boundaries, fuzzy grouping, folder drill-in, 200ms anti-flicker loading,
   no-dir SpanBay-only fallback, inline atomic chips with disambiguation, and hover tooltips. */
window.PD = window.PD || {};

(() => {
  const esc = (s) => String(s ?? "").replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;").replace(/'/g, "&#39;");
  const CS = () => window.PD.CS;
  const lang = () => CS()?.lang || "zh";
  const bi = (zh, en) => (lang() === "en" ? en : zh);
  const tr = (k, a) => CS()?.t(k, a) || k;

  // ── Crisp 16px Lucide SVG icons (docs/design.md §4) ──────────────────────
  const svg = (paths, cls = "ct-ico") =>
    `<svg class="${cls}" viewBox="0 0 24 24" aria-hidden="true">${paths}</svg>`;
  const ICONS = {
    action: (c) => svg('<polygon points="13 2 3 14 12 14 11 22 21 10 12 10 13 2"/>', c),
    plus: (c) => svg('<path d="M5 12h14"/><path d="M12 5v14"/>', c),
    compact: (c) => svg('<path d="m4 14 6-6 6 6"/><path d="m4 20 6-6 6 6"/>', c),
    plan: (c) => svg('<rect x="3" y="4" width="18" height="16" rx="2"/><path d="M8 9h8"/><path d="M8 13h5"/>', c),
    review: (c) => svg('<path d="M12 3v18"/><path d="M5 8h4"/><path d="M7 6v4"/><path d="M15 16h4"/>', c),
    density: (c) => svg('<path d="M3 6h18"/><path d="M3 12h12"/><path d="M3 18h8"/>', c),
    trash: (c) => svg('<path d="M3 6h18"/><path d="M8 6V4h8v2"/><path d="M6 6l1 14h10l1-14"/>', c),
    skill: (c) => svg('<path d="m12 3 1.9 5.8L20 11l-6.1 2.2L12 19l-1.9-5.8L4 11l6.1-2.2z"/>', c),
    file: (c) => svg('<path d="M15 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V7z"/><path d="M14 2v4a2 2 0 0 0 2 2h4"/>', c),
    code: (c) => svg('<path d="M15 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V7z"/><path d="M14 2v4a2 2 0 0 0 2 2h4"/><path d="m10 13-2 2 2 2"/><path d="m14 13 2 2-2 2"/>', c),
    folder: (c) => svg('<path d="M4 20h16a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.7-.9l-.8-1.2A2 2 0 0 0 7.9 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2z"/>', c),
    request: (c) => svg('<path d="M3.7 3a.5.5 0 0 0-.7.6l2.8 7.6a2 2 0 0 1 0 1.4L3 20.4a.5.5 0 0 0 .7.6l18-8.5a.5.5 0 0 0 0-.9z"/><path d="M6 12h15"/>', c),
    history: (c) => svg('<path d="M3 12a9 9 0 1 0 9-9 9.7 9.7 0 0 0-6.7 2.7L3 8"/><path d="M3 3v5h5"/><path d="M12 7v5l4 2"/>', c),
    env: (c) => svg('<path d="M12 2 2 7l10 5 10-5-10-5z"/><path d="m2 17 10 5 10-5"/><path d="m2 12 10 5 10-5"/>', c),
    flow: (c) => svg('<rect width="7" height="7" x="3" y="3" rx="1.5"/><path d="M6.5 10v4a2 2 0 0 0 2 2H13"/><rect width="7" height="7" x="14" y="14" rx="1.5"/>', c),
    mock: (c) => svg('<line x1="22" x2="2" y1="12" y2="12"/><path d="M5.5 5.1 2 12v6a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2v-6l-3.5-6.9A2 2 0 0 0 16.8 4H7.2a2 2 0 0 0-1.7 1.1z"/>', c),
    chat: (c) => svg('<path d="M21 15a2 2 0 0 1-2 2H7l-4 4V5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2z"/>', c),
    folderOff: (c) => svg('<path d="M2 2l20 20"/><path d="M4 20h15"/><path d="M4 4h4l2 2h10a2 2 0 0 1 2 2v8"/>', c),
  };

  // ── Bilingual Dataset (Actions, Skills, Workspace Files, SpanBay Objects) ─
  const ACTIONS = [
    { id: "new", icon: "plus", zh: "新建对话", en: "New chat", descZh: "开启空白对话并保留当前绑定", descEn: "Start a new chat keeping current bindings", aliases: ["new", "clear", "xinjian", "新建"] },
    { id: "compact", icon: "compact", zh: "压缩上下文", en: "Compact context", descZh: "压缩早期轮次以释放上下文窗口", descEn: "Compact earlier turns to free context window", aliases: ["compact", "compress", "yasuo", "压缩"] },
    { id: "plan", icon: "plan", zh: "计划", en: "Plan", descZh: "仅分析与规划方案，确认后再改文件", descEn: "Analyze and plan first before editing files", aliases: ["plan", "jihua", "计划"] },
    { id: "open-review", icon: "review", zh: "打开审查", en: "Open review", descZh: "开关右侧改动审查面板", descEn: "Toggle right-side changes review panel", aliases: ["review", "diff", "shencha", "审查"] },
    { id: "density", icon: "density", zh: "过程详略", en: "Trace detail", descZh: "轮换紧凑 / 常规 / 详细过程视图", descEn: "Cycle Compact, Normal and Verbose trace views", aliases: ["density", "verbose", "compact", "detail", "详略"] },
    { id: "clear-queue", icon: "trash", zh: "清空队列", en: "Clear queue", descZh: "移除全部待发消息", descEn: "Remove all pending messages", aliases: ["clear-queue", "queue", "qingkong", "队列"] },
  ];

  const SKILLS = [
    { id: "rust-review", name: "rust-review", descZh: "Rust 安全、性能与所有权审查清单", descEn: "Rust safety, performance and ownership checklist", path: "~/.agents/skills/rust-review/SKILL.md" },
    { id: "api-test-author", name: "api-test-author", descZh: "依据 OpenAPI 与失败响应生成断言脚本", descEn: "Generate assertion tests from OpenAPI and failures", path: "~/.agents/skills/api-test-author/SKILL.md" },
    { id: "gateway-429-triage", name: "gateway-429-triage", descZh: "排查上游 429 限流与 Retry-After 退避策略", descEn: "Triage upstream 429 limits and Retry-After backoff", path: "~/me/SpanBay/.agents/skills/gateway-429-triage/SKILL.md" },
    { id: "sql-migration-audit", name: "sql-migration-audit", descZh: "核查 SQLite 基线 schema 与热点索引", descEn: "Audit SQLite baseline schema and hot query indexes", path: "~/.claude/skills/sql-migration-audit/SKILL.md" },
    { id: "i18n-sync", name: "i18n-sync", descZh: "校验 locales 中英键对齐与排版间距", descEn: "Verify zh-CN / en locale key parity and spacing", path: "~/me/SpanBay/.agents/skills/i18n-sync/SKILL.md" },
  ];

  // Gitignore-aware bound directory tree (excludes .git/, target/, node_modules/)
  const WORKSPACE_ENTRIES = [
    { kind: "folder", path: "src/", top: true, metaZh: "7 个条目", metaEn: "7 items" },
    { kind: "folder", path: "crates/", top: true, metaZh: "4 个 crate", metaEn: "4 crates" },
    { kind: "folder", path: "docs/", top: true, metaZh: "设计、架构与手册", metaEn: "Design, architecture and manual" },
    { kind: "folder", path: "locales/", top: true, metaZh: "双语词表", metaEn: "Bilingual locales" },
    { kind: "folder", path: "logs/", top: true, metaZh: "1 个文件", metaEn: "1 file" },
    { kind: "file", path: "Cargo.toml", top: true, bytes: 4300 },
    { kind: "file", path: "AGENTS.md", top: true, bytes: 11880 },
    // Direct children of src/
    { kind: "folder", path: "src/llm/", parent: "src/", metaZh: "4 个文件", metaEn: "4 files" },
    { kind: "folder", path: "src/storage/", parent: "src/", metaZh: "3 个文件", metaEn: "3 files" },
    { kind: "folder", path: "src/views/", parent: "src/", metaZh: "3 个文件", metaEn: "3 files" },
    { kind: "file", path: "src/router.rs", parent: "src/", bytes: 14540 },
    { kind: "file", path: "src/config.rs", parent: "src/", bytes: 8910 },
    { kind: "file", path: "src/main.rs", parent: "src/", bytes: 3480 },
    { kind: "file", path: "src/mod.rs", parent: "src/", bytes: 2150 },
    // Direct children of src/llm/, src/storage/, src/views/
    { kind: "file", path: "src/llm/router.rs", parent: "src/llm/", bytes: 14540 },
    { kind: "file", path: "src/llm/failover.rs", parent: "src/llm/", bytes: 9830 },
    { kind: "file", path: "src/llm/retry_after.rs", parent: "src/llm/", bytes: 6240 },
    { kind: "file", path: "src/llm/mod.rs", parent: "src/llm/", bytes: 1840 },
    { kind: "file", path: "src/storage/schema.rs", parent: "src/storage/", bytes: 7620 },
    { kind: "file", path: "src/storage/pool.rs", parent: "src/storage/", bytes: 5180 },
    { kind: "file", path: "src/storage/secrets.rs", parent: "src/storage/", bytes: 4120 },
    { kind: "file", path: "src/views/chat.rs", parent: "src/views/", bytes: 11200 },
    { kind: "file", path: "src/views/composer.rs", parent: "src/views/", bytes: 8450 },
    { kind: "file", path: "src/views/mod.rs", parent: "src/views/", bytes: 1920 },
    // Direct children of crates/ and nested workspace crates
    { kind: "folder", path: "crates/spanbay-core/", parent: "crates/", metaZh: "2 个条目", metaEn: "2 items" },
    { kind: "folder", path: "crates/spanbay-app-agent/", parent: "crates/", metaZh: "1 个目录", metaEn: "1 folder" },
    { kind: "folder", path: "crates/spanbay-gpui/", parent: "crates/", metaZh: "1 个目录", metaEn: "1 folder" },
    { kind: "folder", path: "crates/spanbay-store/", parent: "crates/", metaZh: "1 个目录", metaEn: "1 folder" },
    { kind: "file", path: "crates/spanbay-core/Cargo.toml", parent: "crates/spanbay-core/", bytes: 2410 },
    { kind: "folder", path: "crates/spanbay-core/src/", parent: "crates/spanbay-core/", metaZh: "2 个条目", metaEn: "2 items" },
    { kind: "file", path: "crates/spanbay-core/src/lib.rs", parent: "crates/spanbay-core/src/", bytes: 4860 },
    { kind: "folder", path: "crates/spanbay-core/src/llm/", parent: "crates/spanbay-core/src/", metaZh: "2 个文件", metaEn: "2 files" },
    { kind: "file", path: "crates/spanbay-core/src/llm/router.rs", parent: "crates/spanbay-core/src/llm/", bytes: 14540 },
    { kind: "file", path: "crates/spanbay-core/src/llm/tests.rs", parent: "crates/spanbay-core/src/llm/", bytes: 9120 },
    { kind: "folder", path: "crates/spanbay-app-agent/src/", parent: "crates/spanbay-app-agent/", metaZh: "1 个目录", metaEn: "1 folder" },
    { kind: "folder", path: "crates/spanbay-app-agent/src/agent_service/", parent: "crates/spanbay-app-agent/src/", metaZh: "2 个文件", metaEn: "2 files" },
    { kind: "file", path: "crates/spanbay-app-agent/src/agent_service/router_failover_policy.rs", parent: "crates/spanbay-app-agent/src/agent_service/", bytes: 18840 },
    { kind: "file", path: "crates/spanbay-app-agent/src/agent_service/context_payload.rs", parent: "crates/spanbay-app-agent/src/agent_service/", bytes: 16690 },
    { kind: "folder", path: "crates/spanbay-gpui/src/", parent: "crates/spanbay-gpui/", metaZh: "1 个目录", metaEn: "1 folder" },
    { kind: "folder", path: "crates/spanbay-gpui/src/views/", parent: "crates/spanbay-gpui/src/", metaZh: "1 个目录", metaEn: "1 folder" },
    { kind: "folder", path: "crates/spanbay-gpui/src/views/chat/", parent: "crates/spanbay-gpui/src/views/", metaZh: "1 个文件", metaEn: "1 file" },
    { kind: "file", path: "crates/spanbay-gpui/src/views/chat/composer_triggers.rs", parent: "crates/spanbay-gpui/src/views/chat/", bytes: 12390 },
    { kind: "folder", path: "crates/spanbay-store/src/", parent: "crates/spanbay-store/", metaZh: "1 个目录", metaEn: "1 folder" },
    { kind: "folder", path: "crates/spanbay-store/src/storage/", parent: "crates/spanbay-store/src/", metaZh: "2 个目录", metaEn: "2 folders" },
    { kind: "folder", path: "crates/spanbay-store/src/storage/a/", parent: "crates/spanbay-store/src/storage/", metaZh: "1 个文件", metaEn: "1 file" },
    { kind: "folder", path: "crates/spanbay-store/src/storage/b/", parent: "crates/spanbay-store/src/storage/", metaZh: "1 个文件", metaEn: "1 file" },
    { kind: "file", path: "crates/spanbay-store/src/storage/a/mod.rs", parent: "crates/spanbay-store/src/storage/a/", bytes: 4920 },
    { kind: "file", path: "crates/spanbay-store/src/storage/b/mod.rs", parent: "crates/spanbay-store/src/storage/b/", bytes: 5430 },
    // Direct children of docs/, locales/, logs/
    { kind: "file", path: "docs/design.md", parent: "docs/", bytes: 35200 },
    { kind: "file", path: "docs/product.md", parent: "docs/", bytes: 55600 },
    { kind: "file", path: "docs/architecture.md", parent: "docs/", bytes: 61400 },
    { kind: "folder", path: "docs/reference/", parent: "docs/", metaZh: "1 个文件", metaEn: "1 file" },
    { kind: "file", path: "docs/reference/glossary.md", parent: "docs/reference/", bytes: 19400 },
    { kind: "folder", path: "locales/chat/", parent: "locales/", metaZh: "2 个文件", metaEn: "2 files" },
    { kind: "folder", path: "locales/common/", parent: "locales/", metaZh: "2 个文件", metaEn: "2 files" },
    { kind: "file", path: "locales/chat/zh-CN.json", parent: "locales/chat/", bytes: 28600 },
    { kind: "file", path: "locales/chat/en.json", parent: "locales/chat/", bytes: 26400 },
    { kind: "file", path: "locales/common/zh-CN.json", parent: "locales/common/", bytes: 8200 },
    { kind: "file", path: "locales/common/en.json", parent: "locales/common/", bytes: 7800 },
    { kind: "file", path: "logs/gateway-log-1106.json", parent: "logs/", bytes: 214016 },
  ];

  const OBJECT_GROUPS = [
    {
      id: "requests", icon: "request", zh: "请求", en: "Requests", badgeZh: "请求", badgeEn: "Request",
      items: [
        { id: "req-refunds", method: "POST", name: "/refunds", secZh: "Billing · Staging · https://api.acme.dev/v1/refunds", secEn: "Billing · Staging · https://api.acme.dev/v1/refunds" },
        { id: "req-route", method: "GET", name: "/v1/gateway/routes", secZh: "Gateway · Local · http://127.0.0.1:4141/v1/gateway/routes", secEn: "Gateway · Local · http://127.0.0.1:4141/v1/gateway/routes" },
        { id: "req-invoices", method: "GET", name: "/v1/invoices/:id", secZh: "Billing · Staging · https://api.acme.dev/v1/invoices/:id", secEn: "Billing · Staging · https://api.acme.dev/v1/invoices/:id" },
      ],
    },
    {
      id: "history", icon: "history", zh: "历史", en: "History", badgeZh: "历史", badgeEn: "History",
      items: [
        { id: "hist-429", name: "POST /refunds · 429", secZh: "2 分钟前 · 812ms · retry-after: 2", secEn: "2m ago · 812ms · retry-after: 2" },
        { id: "hist-200", name: "GET /v1/invoices/inv_91 · 200", secZh: "14 分钟前 · 142ms · 4.1 KB", secEn: "14m ago · 142ms · 4.1 KB" },
      ],
    },
    {
      id: "environments", icon: "env", zh: "环境", en: "Environments", badgeZh: "环境", badgeEn: "Env",
      items: [
        { id: "env-staging", name: "Staging", secZh: "10 个变量 · 2 个机密 · 当前生效", secEn: "10 vars · 2 secrets · Active" },
        { id: "env-prod", name: "Production", secZh: "8 个变量 · 3 个机密 · 发送前确认", secEn: "8 vars · 3 secrets · Confirm send" },
        { id: "env-local", name: "Local", secZh: "默认基准 · 继承全局变量", secEn: "Default baseline · inherits Globals" },
      ],
    },
    {
      id: "flows", icon: "flow", zh: "流程", en: "Flows", badgeZh: "流程", badgeEn: "Flow",
      items: [
        { id: "flow-refund", name: "Refund Retry Smoke", secZh: "4 步 · Staging · 上次通过", secEn: "4 steps · Staging · Last passed" },
        { id: "flow-route", name: "Gateway Router Failover", secZh: "6 步 · Local · 429 回归", secEn: "6 steps · Local · 429 regression" },
      ],
    },
    {
      id: "mocks", icon: "mock", zh: "Mock 服务", en: "Mock servers", badgeZh: "Mock", badgeEn: "Mock",
      items: [
        { id: "mock-stripe", name: "Stripe Sandbox", secZh: "127.0.0.1:4020 · 运行中 · 12 路由", secEn: "127.0.0.1:4020 · Running · 12 routes" },
        { id: "mock-429", name: "Upstream 429 Sim", secZh: "127.0.0.1:4021 · 运行中 · Retry-After", secEn: "127.0.0.1:4021 · Running · Retry-After" },
      ],
    },
    {
      id: "chats", icon: "chat", zh: "对话", en: "Chat", badgeZh: "对话", badgeEn: "Chat",
      items: [
        { id: "chat-route", nameZh: "网关备用路由切换规则", nameEn: "Gateway fallback routing rules", secZh: "1 小时前 · 已置顶 · 8 轮", secEn: "1h ago · Pinned · 8 turns" },
        { id: "chat-ttft", nameZh: "中转站首 token 延迟对比分析", nameEn: "Relay TTFT latency comparison", secZh: "2 分钟前 · 4 轮", secEn: "2m ago · 4 turns" },
      ],
    },
  ];

  // ── Path Elision & Fuzzy Matching Helpers ─────────────────────────────────
  function splitFilePath(p) {
    const clean = p.endsWith("/") ? p.slice(0, -1) : p;
    const idx = clean.lastIndexOf("/");
    const name = (idx >= 0 ? clean.slice(idx + 1) : clean) + (p.endsWith("/") ? "/" : "");
    const dir = idx >= 0 ? clean.slice(0, idx) : "";
    return { name, dir };
  }

  /** Elide middle directories on long parent paths while keeping the file name intact. */
  function elideMiddleDir(dir, maxLen = 36) {
    if (!dir || dir.length <= maxLen) return dir;
    const parts = dir.split("/").filter(Boolean);
    if (parts.length <= 2) return dir;
    let first = parts[0];
    let last = parts[parts.length - 1];
    let candidate = `${first}/…/${last}`;
    if (parts.length > 3 && `${first}/…/${parts[parts.length - 2]}/${last}`.length <= maxLen) {
      candidate = `${first}/…/${parts[parts.length - 2]}/${last}`;
    }
    return candidate;
  }

  function formatKiB(bytes) {
    if (!bytes) return "";
    const kib = bytes / 1024;
    return kib >= 100 ? `${Math.round(kib)} KiB` : `${kib.toFixed(1)} KiB`;
  }

  /** Returns { score, strong, indices } or null if no subsequence match. */
  function fuzzyMatch(text, query) {
    const q = query.trim().toLowerCase();
    if (!q) return { score: 1, strong: true, indices: [] };
    const t = text.toLowerCase();
    const exactIdx = t.indexOf(q);
    if (exactIdx !== -1) {
      const indices = [];
      for (let i = 0; i < q.length; i++) indices.push(exactIdx + i);
      const isPrefix = exactIdx === 0 || /[\s/_.:-]/.test(t[exactIdx - 1]);
      const score = exactIdx === 0 ? 120 - t.length * 0.1 : isPrefix ? 95 - exactIdx * 0.2 : 75 - exactIdx * 0.2;
      return { score, strong: true, indices };
    }
    // Subsequence match
    let qi = 0;
    const indices = [];
    for (let ti = 0; ti < t.length && qi < q.length; ti++) {
      if (t[ti] === q[qi]) {
        indices.push(ti);
        qi++;
      }
    }
    if (qi < q.length) return null;
    let consecutive = 0;
    let wordStarts = 0;
    let totalGap = 0;
    for (let i = 0; i < indices.length; i++) {
      const idx = indices[i];
      if (idx === 0 || /[\s/_.:-]/.test(t[idx - 1])) wordStarts++;
      if (i > 0) {
        const gap = idx - indices[i - 1] - 1;
        totalGap += gap;
        if (gap === 0) consecutive++;
      }
    }
    const score = 30 + wordStarts * 12 + consecutive * 8 - totalGap * 2.2 - indices[0] * 0.4;
    // Strong match requires contiguous run or multi-word initials without huge scatter
    const strong = (wordStarts >= Math.min(2, q.length) && totalGap <= q.length * 4) || (consecutive >= q.length - 1 && totalGap <= 2);
    return { score, strong, indices };
  }

  function highlightText(text, indices) {
    if (!indices || !indices.length) return esc(text);
    const set = new Set(indices);
    let out = "";
    let inMark = false;
    for (let i = 0; i < text.length; i++) {
      const hit = set.has(i);
      if (hit && !inMark) { out += '<mark class="ct-hl">'; inMark = true; }
      else if (!hit && inMark) { out += "</mark>"; inMark = false; }
      out += esc(text[i]);
    }
    if (inMark) out += "</mark>";
    return out;
  }

  // ── Trigger Boundary & Line-Range Parsers (Parity with GPUI composer_triggers.rs) ─
  const OPEN_BRACKETS = "([{（【「『";
  const RIGHT_BOUNDARY_RE = /[\s)\]},;!?，。、；！？）】」』]/;
  const MATCHING_OPENER = { ")": "(", "]": "[", "}": "{", "）": "（", "】": "【", "」": "「", "』": "『" };

  function hasUnmatchedCloser(query) {
    let toScan = query;
    if (query.startsWith('"')) {
      const close = query.indexOf('"', 1);
      if (close === -1) return false;
      toScan = query.slice(close + 1);
    }
    const stack = [];
    for (const ch of toScan) {
      if (OPEN_BRACKETS.includes(ch)) stack.push(ch);
      else if (MATCHING_OPENER[ch]) {
        if (stack[stack.length - 1] === MATCHING_OPENER[ch]) stack.pop();
        else return true;
      }
    }
    return false;
  }

  function isBoundaryChar(ch) {
    return !ch || /\s/.test(ch) || OPEN_BRACKETS.includes(ch);
  }

  function isRightBoundaryChar(ch) {
    return !ch || RIGHT_BOUNDARY_RE.test(ch);
  }

  function findActiveQuotedAtStart(s) {
    const atQ = s.lastIndexOf('@"');
    if (atQ === -1) return -1;
    const inside = s.slice(atQ + 2);
    if (inside.includes("\n") || inside.includes("\r")) return -1;
    const close = inside.indexOf('"');
    if (close !== -1 && close + 1 !== inside.length) return -1;
    return atQ;
  }

  function unescapeAtQuery(raw) {
    const trimmed = String(raw ?? "").trim();
    let unquoted = trimmed;
    if (trimmed.startsWith('"')) {
      unquoted = trimmed.length >= 2 && trimmed.endsWith('"') ? trimmed.slice(1, -1) : trimmed.slice(1);
    }
    return unquoted.replace(/\\ /g, " ");
  }

  function looksLikeFilePathForRange(prefix) {
    if (!prefix || prefix.includes("://") || prefix.startsWith("[")) return false;
    if (prefix.includes(".") && !prefix.includes("/") && prefix.split(".").every((seg) => /^\d+$/.test(seg))) {
      return false;
    }
    if (prefix.includes("/")) return !prefix.startsWith("//") && !prefix.endsWith("/");
    const dot = prefix.lastIndexOf(".");
    if (dot <= 0) return false;
    const stem = prefix.slice(0, dot);
    const ext = prefix.slice(dot + 1);
    if (!stem || !ext || ext.length > 10 || !/^[a-z0-9]+$/i.test(ext) || !/[a-z]/i.test(ext)) {
      return false;
    }
    return !["com", "net", "org", "dev", "local", "internal", "localhost", "lan", "corp"].includes(ext.toLowerCase());
  }

  function parseAtQuery(rawQuery) {
    const trimmed = unescapeAtQuery(rawQuery);
    const colon = trimmed.lastIndexOf(":");
    let base = trimmed;
    let lineStart = null;
    let lineEnd = null;
    let rangeDisplay = "";
    if (colon !== -1) {
      const prefix = trimmed.slice(0, colon);
      const suffix = trimmed.slice(colon + 1);
      if (looksLikeFilePathForRange(prefix)) {
        if (/^\d+-\d+$/.test(suffix)) {
          const [sRaw, eRaw] = suffix.split("-");
          const s = Number(sRaw);
          const e = Number(eRaw);
          if (s >= 1 && e >= 1 && s <= e) {
            base = prefix;
            lineStart = s;
            lineEnd = e;
            rangeDisplay = s === e ? String(s) : `${s}-${e}`;
          }
        } else if (/^\d+$/.test(suffix)) {
          const n = Number(suffix);
          if (n >= 1) {
            base = prefix;
            lineStart = n;
            lineEnd = n;
            rangeDisplay = String(n);
          }
        }
      }
    }
    const slash = base.startsWith("/") ? -1 : base.lastIndexOf("/");
    const dirPrefix = slash >= 0 ? base.slice(0, slash + 1) : "";
    return { searchQuery: base, dirPrefix, lineStart, lineEnd, rangeDisplay };
  }

  /** Parse active `/` or `@` trigger directly before caret in a text string. */
  function parseTriggerToken(textBeforeCaret, prevBoundary = false, textAfterCaret = "", allowEmptyBeforeSpace = false) {
    if (typeof prevBoundary === "number") {
      const full = String(textBeforeCaret ?? "");
      const cursor = Math.max(0, Math.min(prevBoundary, full.length));
      allowEmptyBeforeSpace = Boolean(textAfterCaret);
      textAfterCaret = full.slice(cursor);
      textBeforeCaret = full.slice(0, cursor);
      prevBoundary = false;
    }
    if (!textBeforeCaret) return null;
    if (textAfterCaret && !isRightBoundaryChar(textAfterCaret[0])) return null;

    let wordStart = 0;
    const quoteStart = findActiveQuotedAtStart(textBeforeCaret);
    if (quoteStart !== -1) {
      wordStart = quoteStart;
    } else {
      let i = textBeforeCaret.length - 1;
      while (i >= 0) {
        if (/\s/.test(textBeforeCaret[i])) {
          if (textBeforeCaret[i] === " " && i > 0 && textBeforeCaret[i - 1] === "\\") {
            i -= 2;
            continue;
          }
          wordStart = i + 1;
          break;
        }
        i--;
      }
    }
    const word = textBeforeCaret.slice(wordStart);
    if (!word) return null;

    let trigRel = 0;
    while (trigRel < word.length && OPEN_BRACKETS.includes(word[trigRel])) {
      trigRel++;
    }
    let trigOffset = -1;
    if (word[trigRel] === "/" || word[trigRel] === "@") {
      trigOffset = trigRel;
    } else {
      for (let i = word.length - 1; i >= 0; i--) {
        if (OPEN_BRACKETS.includes(word[i]) && (word[i + 1] === "/" || word[i + 1] === "@")) {
          trigOffset = i + 1;
          break;
        }
      }
    }
    if (trigOffset === -1) return null;

    const ch = word[trigOffset];
    const absStart = wordStart + trigOffset;
    const boundaryHint = prevBoundary === true ? " " : prevBoundary === false ? "" : String(prevBoundary || "");
    const prevChar = absStart > 0 ? textBeforeCaret[absStart - 1] : boundaryHint;
    if (!isBoundaryChar(prevChar)) return null;

    const query = word.slice(trigOffset + 1);
    if (!allowEmptyBeforeSpace && query === "" && textAfterCaret && /\s/.test(textAfterCaret[0])) {
      return null;
    }
    if (ch === "/" && (query.includes("/") || /\s/.test(query))) return null;
    if (ch === "@" && query.startsWith("@")) return null;

    if (hasUnmatchedCloser(query)) return null;
    if (/https?:$/i.test(textBeforeCaret.slice(0, absStart))) return null;

    const fullTok = ch + query;
    let occurrence = 0;
    let pos = 0;
    while ((pos = textBeforeCaret.indexOf(fullTok, pos)) !== -1 && pos < absStart) {
      occurrence++;
      pos += fullTok.length;
    }
    return { trigger: ch, query, start: absStart, end: textBeforeCaret.length, occurrence };
  }

  // ── Controller Factory ────────────────────────────────────────────────────
  function createController(opts) {
    const editor = opts.editor;
    const popup = opts.popup;
    const tooltip = opts.tooltip;
    const onAction = opts.onAction || (() => {});
    const onBindDir = opts.onBindDir || (() => {});

    let dirBound = true;
    let activeTrigger = null; // { trigger, query, start, end, occurrence, node }
    let items = [];           // flat navigable rows
    let groups = [];          // rendered groups
    let activeIdx = 0;        // -1 means no pre-highlight (weak match / no match / loading)
    let dismissed = null;     // { trigger, query, start, tokenText, occurrence, node }
    let loadingState = { active: false, shown: false, timer: null };
    let pinnedTooltipChip = null;
    let currentTipChip = null;
    let tipHideTimer = null;
    let catFilter = null;     // when drilling into a SpanBay category from empty `@`
    let presetMode = null;    // locked UI preset overrides for review states
    let composing = false;    // IME composition guard
    let allowEmptySlashBeforeSpace = false;
    let lastCaretRange = null;

    const getSlashBtn = () => opts.slashBtn || document.getElementById("chat-skills-btn");
    function syncSlashButtonState() {
      const btn = getSlashBtn();
      if (!btn) return;
      const trig = presetMode?.trigger || activeTrigger?.trigger;
      const isSlashOpen = !popup.hidden && trig === "/";
      btn.classList.toggle("active", isSlashOpen);
      btn.setAttribute("aria-pressed", String(isSlashOpen));
    }
    const boundSlashBtn = getSlashBtn();
    if (boundSlashBtn && !boundSlashBtn.dataset.ctSlashBound) {
      boundSlashBtn.dataset.ctSlashBound = "1";
      boundSlashBtn.addEventListener("mousedown", (e) => { e.preventDefault(); });
    }
    // ── Value / Placeholder Compatibility Bridge for app.js & chat-states.js ─
    const isBlockTag = (tag) => /^(DIV|P|LI|BLOCKQUOTE|H[1-6])$/.test(tag);
    function extractNodeText(node) {
      if (node.nodeType === Node.TEXT_NODE) return node.textContent || "";
      if (node.nodeType !== Node.ELEMENT_NODE) return "";
      if (node.classList.contains("ct-chip")) return node.dataset.ctRaw || node.textContent || "";
      if (node.tagName === "BR") return "\n";

      const children = [...node.childNodes];
      // Normalize single trailing sentinel <br> inserted by contenteditable
      let end = children.length;
      while (end > 0) {
        const last = children[end - 1];
        if (last.nodeType === Node.TEXT_NODE && last.textContent === "") { end--; continue; }
        if (last.nodeType === Node.ELEMENT_NODE && last.tagName === "BR") { end--; break; }
        break;
      }

      let out = "";
      for (let i = 0; i < end; i++) {
        const c = children[i];
        if (c.nodeType === Node.ELEMENT_NODE && isBlockTag(c.tagName)) {
          if (out.length > 0 && !out.endsWith("\n")) out += "\n";
          out += extractNodeText(c);
          if (i < end - 1 && !out.endsWith("\n")) out += "\n";
        } else {
          out += extractNodeText(c);
        }
      }
      return out;
    }
    function getPlainText() {
      return extractNodeText(editor);
    }
    function setPlainText(str) {
      editor.textContent = str || "";
      if (document.activeElement === editor) {
        const r = document.createRange();
        r.selectNodeContents(editor);
        r.collapse(false);
        const s = window.getSelection();
        s?.removeAllRanges();
        s?.addRange(r);
      }
      syncEmptyAttr();
      closePopup(false);
    }
    function syncEmptyAttr() {
      const hasChip = Boolean(editor.querySelector(".ct-chip"));
      const text = getPlainText();
      if (!hasChip && text.length === 0 && editor.firstChild) {
        editor.innerHTML = "";
      }
      const hasContent = hasChip || text.length > 0;
      editor.dataset.empty = hasContent ? "0" : "1";
    }
    if (!Object.getOwnPropertyDescriptor(editor, "value")) {
      Object.defineProperty(editor, "value", {
        get: () => getPlainText(),
        set: (v) => setPlainText(v),
        configurable: true,
      });
      Object.defineProperty(editor, "placeholder", {
        get: () => editor.dataset.placeholder || "",
        set: (v) => { editor.dataset.placeholder = v || ""; },
        configurable: true,
      });
    }

    // ── Inline Atomic Chip Builder & Same-Name Disambiguation ───────────────
    function buildChipEl(spec) {
      const span = document.createElement("span");
      span.className = `ct-chip ct-chip-${spec.kind}`;
      span.setAttribute("contenteditable", "false");
      span.dataset.ctChip = spec.kind;
      span.dataset.ctPath = spec.path || spec.name || "";
      span.dataset.ctName = spec.name || "";
      if (spec.range) span.dataset.ctRange = spec.range;
      if (spec.bytes) span.dataset.ctBytes = String(spec.bytes);
      if (spec.method) span.dataset.ctMethod = spec.method;
      if (spec.secZh) span.dataset.ctSecZh = spec.secZh;
      if (spec.secEn) span.dataset.ctSecEn = spec.secEn;
      if (spec.descZh) span.dataset.ctDescZh = spec.descZh;
      if (spec.descEn) span.dataset.ctDescEn = spec.descEn;
      if (spec.pinnedTip) span.dataset.ctPinTip = "1";
      const rangeSuffix = spec.kind === "file" && spec.range ? `:${spec.range}` : "";
      span.dataset.ctRaw = spec.kind === "skill" ? `/${spec.name}` : `@${spec.path || spec.name}${rangeSuffix}`;
      renderChipInner(span, spec.displayLabel);
      return span;
    }

    function createSvgIcon(iconFn, cls) {
      const tmp = document.createElement("span");
      tmp.innerHTML = iconFn(cls);
      return tmp.firstElementChild;
    }

    function renderChipInner(span, labelOverride) {
      const kind = span.dataset.ctChip;
      const range = span.dataset.ctRange ? `:${span.dataset.ctRange}` : "";
      const nodes = [];
      if (kind === "skill") {
        nodes.push(createSvgIcon(ICONS.skill, "ct-chip-ico"));
        const lbl = document.createElement("span");
        lbl.className = "ct-chip-lbl";
        lbl.textContent = `/${span.dataset.ctName || ""}`;
        nodes.push(lbl);
      } else if (kind === "request") {
        const m = (span.dataset.ctMethod || "GET").toUpperCase();
        const mCls = `m-${m.toLowerCase().replace(/[^a-z0-9-]/g, "")}`;
        const mEl = document.createElement("span");
        mEl.className = `${mCls} ct-chip-method`;
        mEl.textContent = m;
        const lbl = document.createElement("span");
        lbl.className = "ct-chip-lbl";
        lbl.textContent = span.dataset.ctName || "";
        nodes.push(mEl, lbl);
      } else if (kind === "folder") {
        nodes.push(createSvgIcon(ICONS.folder, "ct-chip-ico"));
        const lbl = document.createElement("span");
        lbl.className = "ct-chip-lbl";
        lbl.textContent = labelOverride || span.dataset.ctPath || "";
        nodes.push(lbl);
      } else if (kind === "file") {
        const base = labelOverride || splitFilePath(span.dataset.ctPath || "").name;
        nodes.push(createSvgIcon(ICONS.code, "ct-chip-ico"));
        const lbl = document.createElement("span");
        lbl.className = "ct-chip-lbl";
        lbl.textContent = base;
        if (range) {
          const rEl = document.createElement("span");
          rEl.className = "ct-chip-range";
          rEl.textContent = range;
          lbl.appendChild(rEl);
        }
        nodes.push(lbl);
      } else {
        const icoKey = kind === "env" ? "env" : ICONS[kind] ? kind : "request";
        nodes.push(createSvgIcon(ICONS[icoKey], "ct-chip-ico"));
        const lbl = document.createElement("span");
        lbl.className = "ct-chip-lbl";
        lbl.textContent = labelOverride || span.dataset.ctName || "";
        nodes.push(lbl);
      }
      span.replaceChildren(...nodes);
    }

    /** Recompute minimal disambiguating path labels only for distinct paths sharing a basename. */
    function recomputeDisambiguation() {
      const fileChips = [...editor.querySelectorAll('.ct-chip[data-ct-chip="file"]')];
      const byBase = new Map();
      fileChips.forEach((chip) => {
        const base = splitFilePath(chip.dataset.ctPath).name;
        if (!byBase.has(base)) byBase.set(base, []);
        byBase.get(base).push(chip);
      });
      byBase.forEach((list, base) => {
        const uniquePaths = [...new Set(list.map((c) => c.dataset.ctPath))];
        if (uniquePaths.length <= 1) {
          list.forEach((c) => renderChipInner(c, base));
          return;
        }
        // Compute minimal trailing segments that distinguish distinct file paths in this group
        const segsByPath = new Map(uniquePaths.map((p) => [p, p.split("/").filter(Boolean)]));
        list.forEach((c) => {
          const myPath = c.dataset.ctPath;
          const segs = segsByPath.get(myPath);
          let take = 2;
          while (take < segs.length) {
            const label = segs.slice(-take).join("/");
            const dup = uniquePaths.some((op) => op !== myPath && segsByPath.get(op).slice(-take).join("/") === label);
            if (!dup) break;
            take++;
          }
          renderChipInner(c, segs.slice(-take).join("/"));
        });
      });
    }

    // ── Hover Tooltip (Decision #5 & #6: Payload Note ONLY in Tooltip) ───────
    function setTooltipContent(chip) {
      const kind = chip.dataset.ctChip;
      const path = chip.dataset.ctPath || "";
      const range = chip.dataset.ctRange || "";
      const pathDiv = document.createElement("div");
      pathDiv.className = "ct-tip-path";
      const metaDiv = document.createElement("div");
      metaDiv.className = "ct-tip-meta";

      if (kind === "file") {
        const bytes = Number(chip.dataset.ctBytes || 0);
        const overLimit = bytes > 100 * 1024;
        const sizeStr = formatKiB(bytes);
        const payloadNote = overLimit
          ? bi("超过 100 KiB，发送时仅附路径", "Over 100 KiB — attaches path only")
          : bi("≤100 KiB，发送时附加文件内容", "≤100 KiB — attaches file content");
        pathDiv.classList.add("mono");
        pathDiv.textContent = `${path}${range ? `:${range}` : ""}`;
        const sz = document.createElement("span");
        sz.textContent = sizeStr;
        const sep = document.createElement("span");
        sep.className = "ct-tip-sep";
        sep.textContent = "·";
        const noteEl = document.createElement("span");
        noteEl.className = overLimit ? "text-warn" : "text-ok";
        noteEl.textContent = payloadNote;
        metaDiv.append(sz, sep, noteEl);
        tooltip.replaceChildren(pathDiv, metaDiv);
      } else if (kind === "folder") {
        pathDiv.classList.add("mono");
        pathDiv.textContent = `~/me/SpanBay/${path}`;
        metaDiv.textContent = bi("项目文件夹 · 发送时附目录清单", "Project folder · attaches directory listing");
        tooltip.replaceChildren(pathDiv, metaDiv);
      } else if (kind === "skill") {
        const desc = bi(chip.dataset.ctDescZh || "", chip.dataset.ctDescEn || "");
        pathDiv.classList.add("mono");
        pathDiv.textContent = `/${chip.dataset.ctName || ""}`;
        metaDiv.textContent = desc || bi("技能 · 发送时展开 SKILL.md", "Skill · expands SKILL.md on send");
        tooltip.replaceChildren(pathDiv, metaDiv);
      } else if (kind === "request") {
        const sec = bi(chip.dataset.ctSecZh || "", chip.dataset.ctSecEn || "");
        pathDiv.classList.add("mono");
        pathDiv.textContent = `${chip.dataset.ctMethod || "GET"} ${chip.dataset.ctName || ""}`;
        metaDiv.textContent = sec;
        tooltip.replaceChildren(pathDiv, metaDiv);
      } else {
        const sec = bi(chip.dataset.ctSecZh || "", chip.dataset.ctSecEn || "");
        pathDiv.textContent = chip.dataset.ctName || path;
        if (sec) {
          metaDiv.textContent = sec;
          tooltip.replaceChildren(pathDiv, metaDiv);
        } else {
          tooltip.replaceChildren(pathDiv);
        }
      }
    }

    function showTooltipFor(chip) {
      if (!chip || !tooltip) return;
      if (!popup.hidden) {
        tooltip.hidden = true;
        currentTipChip = null;
        return;
      }
      if (currentTipChip !== chip || tooltip.hidden) {
        currentTipChip = chip;
        setTooltipContent(chip);
        tooltip.hidden = false;
      }
      const card = editor.closest(".composer-card");
      if (!card) return;
      const cardRect = card.getBoundingClientRect();
      const edRect = editor.getBoundingClientRect();
      const chipRect = chip.getBoundingClientRect();
      const tipW = tooltip.offsetWidth || 260;
      let left = chipRect.left - cardRect.left + chipRect.width / 2 - tipW / 2;
      left = Math.max(8, Math.min(left, cardRect.width - tipW - 8));
      const anchorTop = Math.min(chipRect.top, edRect.top);
      const bottom = cardRect.bottom - anchorTop + 10;
      tooltip.style.left = `${Math.round(left)}px`;
      tooltip.style.bottom = `${Math.round(bottom)}px`;
    }

    function hideTooltip() {
      if (!tooltip) return;
      if (popup.hidden && pinnedTooltipChip && editor.contains(pinnedTooltipChip)) {
        showTooltipFor(pinnedTooltipChip);
        return;
      }
      currentTipChip = null;
      tooltip.hidden = true;
    }

    // ── Candidate Filtering & Grouping ───────────────────────────────────────
    function buildSlashGroups(query) {
      const q = query.trim();
      const actRows = [];
      ACTIONS.forEach((a) => {
        const name = bi(a.zh, a.en);
        const desc = bi(a.descZh, a.descEn);
        if (!q) {
          actRows.push({ type: "action", id: a.id, icon: a.icon, name, nameHtml: esc(name), sec: desc, badge: bi("动作", "Action"), score: 100, strong: true, data: a });
          return;
        }
        const mPrimary = fuzzyMatch(name, q);
        const mId = fuzzyMatch(a.id, q);
        let best = mPrimary;
        if (mId && (!best || mId.score - 4 > best.score)) best = { score: mId.score - 4, strong: mId.strong, indices: [] };
        a.aliases.forEach((al) => {
          const ma = fuzzyMatch(al, q);
          if (ma && (!best || ma.score - 28 > best.score)) best = { score: ma.score - 28, strong: ma.strong, indices: [] };
        });
        if (best) {
          const hl = mPrimary ? highlightText(name, mPrimary.indices) : esc(name);
          actRows.push({ type: "action", id: a.id, icon: a.icon, name, nameHtml: hl, sec: desc, badge: bi("动作", "Action"), score: best.score, strong: best.strong, data: a });
        }
      });

      const skillRows = [];
      SKILLS.forEach((sk) => {
        const desc = bi(sk.descZh, sk.descEn);
        if (!q) {
          skillRows.push({ type: "skill", id: sk.id, icon: "skill", name: `/${sk.name}`, nameHtml: esc(`/${sk.name}`), sec: desc, badge: bi("技能", "Skill"), score: 90, strong: true, data: sk });
          return;
        }
        const mName = fuzzyMatch(sk.name, q);
        const mDesc = fuzzyMatch(desc, q);
        let best = mName ? { score: mName.score + 2, strong: mName.strong, indices: mName.indices } : null;
        if (mDesc && (!best || mDesc.score - 20 > best.score)) {
          best = { score: mDesc.score - 20, strong: false, indices: [] };
        }
        if (best) {
          const hl = mName ? `/${highlightText(sk.name, mName.indices)}` : esc(`/${sk.name}`);
          skillRows.push({ type: "skill", id: sk.id, icon: "skill", name: `/${sk.name}`, nameHtml: hl, sec: desc, badge: bi("技能", "Skill"), score: best.score, strong: best.strong, data: sk });
        }
      });

      actRows.sort((a, b) => (b.strong ? 1 : 0) - (a.strong ? 1 : 0) || b.score - a.score);
      skillRows.sort((a, b) => (b.strong ? 1 : 0) - (a.strong ? 1 : 0) || b.score - a.score);

      const out = [];
      if (actRows.length) out.push({ id: "actions", label: bi("动作", "Actions"), hasStrong: actRows.some((r) => r.strong), bestScore: actRows[0].score, rows: actRows });
      if (skillRows.length) out.push({ id: "skills", label: bi("技能", "Skills"), hasStrong: skillRows.some((r) => r.strong), bestScore: skillRows[0].score, rows: skillRows });

      // Empty query: fixed order (Actions then Skills). With query: strong group with best match first.
      if (q && out.length > 1) {
        out.sort((a, b) => (b.hasStrong ? 1 : 0) - (a.hasStrong ? 1 : 0) || b.bestScore - a.bestScore);
      }
      return out;
    }

    function buildAtGroups(rawQuery) {
      const parsed = parseAtQuery(rawQuery);
      const q = parsed.searchQuery.trim();
      const lineRange = parsed.rangeDisplay;
      // Category drill-in (selected a SpanBay category from empty `@`)
      if (catFilter) {
        const grp = OBJECT_GROUPS.find((g) => g.id === catFilter);
        if (grp) {
          const rows = grp.items
            .map((it) => {
              const name = it.name || bi(it.nameZh, it.nameEn);
              const sec = bi(it.secZh, it.secEn);
              const m = q ? fuzzyMatch(`${it.method || ""} ${name}`, q) : { score: 100, strong: true, indices: [] };
              if (!m) return null;
              const nameM = q ? fuzzyMatch(name, q) : null;
              return {
                type: "object", objKind: grp.id === "requests" ? "request" : grp.id === "environments" ? "env" : grp.id.replace(/s$/, ""),
                icon: grp.icon, name, method: it.method,
                nameHtml: nameM ? highlightText(name, nameM.indices) : esc(name),
                sec, badge: bi(grp.badgeZh, grp.badgeEn), score: m.score, strong: m.strong, data: it,
              };
            })
            .filter(Boolean);
          return rows.length ? [{ id: grp.id, label: bi(grp.zh, grp.en), bestScore: 100, rows }] : [];
        }
        catFilter = null;
      }

      // Folder drill-in mode: stay scoped to known folder prefix when dirBound
      if (dirBound && parsed.dirPrefix) {
        const dirPrefix = parsed.dirPrefix;
        const subQuery = q.slice(dirPrefix.length);
        const isKnownFolder = WORKSPACE_ENTRIES.some((e) => e.kind === "folder" && e.path === dirPrefix);
        const directChildren = WORKSPACE_ENTRIES.filter((e) => e.parent === dirPrefix);
        if (isKnownFolder || directChildren.length) {
          const rows = [];
          directChildren.forEach((e) => {
            const { name } = splitFilePath(e.path);
            const m = subQuery ? fuzzyMatch(name, subQuery) : { score: e.kind === "folder" ? 110 : 100, strong: true, indices: [] };
            if (!m) return;
            rows.push({
              type: e.kind, icon: e.kind === "folder" ? "folder" : "code",
              path: e.path, range: e.kind === "file" ? lineRange : "",
              name, nameHtml: subQuery ? highlightText(name, m.indices) : esc(name),
              sec: e.kind === "folder" ? bi(e.metaZh, e.metaEn) : dirPrefix,
              badge: e.kind === "folder" ? bi("文件夹", "Folder") : bi("文件", "File"),
              score: m.score + (e.kind === "folder" ? 5 : 0), strong: m.strong, data: e,
            });
          });
          rows.sort((a, b) => (b.strong ? 1 : 0) - (a.strong ? 1 : 0) || b.score - a.score);
          return rows.length
            ? [{ id: "folder-children", label: `${bi("目录内容", "Inside")} ${dirPrefix}`, hasStrong: rows.some((r) => r.strong), bestScore: rows[0].score, rows }]
            : [];
        }
      }

      // Empty query (`@`)
      if (!q) {
        const out = [];
        if (dirBound) {
          const topRows = WORKSPACE_ENTRIES.filter((e) => e.top).map((e) => {
            const { name } = splitFilePath(e.path);
            return {
              type: e.kind, icon: e.kind === "folder" ? "folder" : "code",
              path: e.path, name, nameHtml: esc(name),
              sec: e.kind === "folder" ? bi(e.metaZh, e.metaEn) : "~/me/SpanBay",
              badge: e.kind === "folder" ? bi("文件夹", "Folder") : bi("文件", "File"),
              score: 100, strong: true, data: e,
            };
          });
          out.push({ id: "files", label: bi("文件与文件夹", "Files and folders"), bestScore: 100, rows: topRows });
          const catRows = OBJECT_GROUPS.map((g) => {
            const cnt = g.items.length;
            return {
              type: "category", catId: g.id, icon: g.icon,
              name: bi(g.zh, g.en), nameHtml: esc(bi(g.zh, g.en)),
              sec: bi(`${cnt} 项 · 按 Tab 或 ↵ 进入`, `${cnt} ${cnt === 1 ? "item" : "items"} · Tab or ↵ to browse`),
              badge: `${cnt} ›`, score: 80, strong: true, data: g,
            };
          });
          out.push({ id: "spanbay-cats", label: bi("SpanBay 对象", "SpanBay objects"), bestScore: 80, rows: catRows });
        } else {
          // No directory bound: show SpanBay objects directly (expanded by group)
          OBJECT_GROUPS.forEach((g) => {
            const rows = g.items.map((it) => {
              const name = it.name || bi(it.nameZh, it.nameEn);
              return {
                type: "object", objKind: g.id === "requests" ? "request" : g.id === "environments" ? "env" : g.id.replace(/s$/, ""),
                icon: g.icon, name, method: it.method, nameHtml: esc(name),
                sec: bi(it.secZh, it.secEn), badge: bi(g.badgeZh, g.badgeEn), score: 80, strong: true, data: it,
              };
            });
            out.push({ id: g.id, label: bi(g.zh, g.en), bestScore: 80, rows });
          });
        }
        return out;
      }

      // Non-empty query: fuzzy filter files+folders (when dirBound) + all SpanBay object groups
      const out = [];
      if (dirBound) {
        const fileRows = [];
        WORKSPACE_ENTRIES.forEach((e) => {
          const { name, dir } = splitFilePath(e.path);
          const mName = fuzzyMatch(name, q);
          const mPath = fuzzyMatch(e.path, q);
          if (!mName && !mPath) return;
          const best = mName && (!mPath || mName.score + 15 >= mPath.score)
            ? { score: mName.score + 15, strong: mName.strong, indices: mName.indices }
            : { score: mPath.score, strong: mPath.strong, indices: [] };
          if (best.score < 32) return;
          const secDir = dir ? `${elideMiddleDir(dir, 34)}/` : "~/me/SpanBay";
          fileRows.push({
            type: e.kind, icon: e.kind === "folder" ? "folder" : "code",
            path: e.path, range: e.kind === "file" ? lineRange : "",
            name, nameHtml: mName ? highlightText(name, mName.indices) : esc(name),
            sec: e.kind === "folder" ? `${secDir} · ${bi(e.metaZh, e.metaEn)}` : secDir,
            badge: e.kind === "folder" ? bi("文件夹", "Folder") : bi("文件", "File"),
            score: best.score, strong: best.strong, data: e,
          });
        });
        fileRows.sort((a, b) => (b.strong ? 1 : 0) - (a.strong ? 1 : 0) || b.score - a.score);
        if (fileRows.length) {
          out.push({ id: "files", label: bi("文件与文件夹", "Files and folders"), hasStrong: fileRows.some((r) => r.strong), bestScore: fileRows[0].score, rows: fileRows });
        }
      }

      OBJECT_GROUPS.forEach((g) => {
        const detailStrong = g.id === "requests" || g.id === "history";
        const rows = [];
        g.items.forEach((it) => {
          const name = it.name || bi(it.nameZh, it.nameEn);
          const sec = bi(it.secZh, it.secEn);
          const mName = fuzzyMatch(name, q);
          const mMethod = it.method ? fuzzyMatch(`${it.method} ${name}`, q) : null;
          const mSec = sec ? fuzzyMatch(sec, q) : null;
          const cands = [
            mName ? { score: mName.score + 10, strong: mName.strong } : null,
            mMethod ? { score: mMethod.score + 8, strong: mMethod.strong } : null,
            mSec ? { score: mSec.score - 12, strong: detailStrong && mSec.strong } : null,
          ].filter(Boolean);
          if (!cands.length) return;
          cands.sort((a, b) => (b.strong ? 1 : 0) - (a.strong ? 1 : 0) || b.score - a.score);
          const best = cands[0];
          if (best.score < 32) return;
          rows.push({
            type: "object", objKind: g.id === "requests" ? "request" : g.id === "environments" ? "env" : g.id.replace(/s$/, ""),
            icon: g.icon, name, method: it.method,
            nameHtml: mName ? highlightText(name, mName.indices) : esc(name),
            sec, badge: bi(g.badgeZh, g.badgeEn), score: best.score, strong: best.strong, data: it,
          });
        });
        rows.sort((a, b) => (b.strong ? 1 : 0) - (a.strong ? 1 : 0) || b.score - a.score);
        if (rows.length) {
          out.push({ id: g.id, label: bi(g.zh, g.en), hasStrong: rows.some((r) => r.strong), bestScore: rows[0].score, rows });
        }
      });

      out.sort((a, b) => (b.hasStrong ? 1 : 0) - (a.hasStrong ? 1 : 0) || b.bestScore - a.bestScore);
      return out;
    }

    // ── Popup Rendering ──────────────────────────────────────────────────────
    function renderPopup() {
      if (!activeTrigger && !presetMode) {
        popup.hidden = true;
        return;
      }
      clearTimeout(tipHideTimer);
      tipHideTimer = null;
      if (tooltip) { tooltip.hidden = true; currentTipChip = null; }

      const trig = presetMode?.trigger || activeTrigger.trigger;
      const query = presetMode?.query ?? activeTrigger.query;
      const showNoDirBanner = trig === "@" && !dirBound;
      const isLoadingShown = presetMode?.loading || loadingState.shown;
      const activeCat = trig === "@" && catFilter ? OBJECT_GROUPS.find((g) => g.id === catFilter) : null;
      const parsedAt = trig === "@" ? parseAtQuery(query) : null;
      const dirPrefix = trig === "@" && dirBound && !activeCat ? (parsedAt?.dirPrefix || "") : "";
      const inFolderDrill = Boolean(dirPrefix) && (
        WORKSPACE_ENTRIES.some((e) => e.kind === "folder" && e.path === dirPrefix) ||
        groups.some((g) => g.id === "folder-children")
      );

      let flatIdx = 0;
      items = [];
      let listHtml = "";

      if (showNoDirBanner) {
        listHtml += `
          <div class="ct-nodir-row">
            ${ICONS.folderOff("ct-ico ct-nodir-ico")}
            <span class="ct-nodir-text">${esc(bi("绑定项目文件夹后可引用文件", "Bind a project folder to mention files"))}</span>
            <button type="button" class="btn btn-sm ct-nodir-btn" data-ct="bind-dir">${esc(bi("绑定文件夹…", "Bind folder…"))}</button>
          </div>`;
      }

      if (groups.length === 0) {
        let emptyText;
        let emptySub;
        if (activeCat && activeCat.items.length === 0) {
          emptyText = bi(`「${activeCat.zh}」暂无可用项`, `No items in ${activeCat.en}`);
          emptySub = bi("按 Backspace 返回上一级，或按 Esc 关闭", "Press Backspace to go back, or Esc to close");
        } else if (activeCat) {
          emptyText = bi(`「${activeCat.zh}」中没有匹配「${query}」`, `No matches for "${query}" in ${activeCat.en}`);
          emptySub = bi("按 Backspace 修改关键词或返回上一级", "Press Backspace to edit query or go back");
        } else {
          emptyText = bi(`没有匹配「${trig}${query}」`, `No matches for "${trig}${query}"`);
          emptySub = trig === "/"
            ? bi("按 ↵ 将按原文发送，按 Esc 关闭", "Press ↵ to send as plain text, or Esc to close")
            : bi("换个文件名片段或 SpanBay 对象名称试试", "Try another file fragment or SpanBay object name");
        }
        listHtml += `
          <div class="ct-empty">
            <div class="ct-empty-title">${esc(emptyText)}</div>
            <div class="ct-empty-sub">${esc(emptySub)}</div>
          </div>`;
      } else {
        groups.forEach((g) => {
          listHtml += `<div class="ct-group-head"><span>${esc(g.label)}</span><span class="ct-group-cnt">${g.rows.length}</span></div>`;
          g.rows.forEach((r) => {
            const idx = flatIdx++;
            items.push(r);
            const active = idx === activeIdx;
            const mCls = r.method ? `m-${String(r.method).toLowerCase().replace(/[^a-z0-9-]/g, "")}` : "";
            const methodHtml = r.method ? `<span class="${mCls} ct-row-method">${esc(r.method)}</span>` : "";
            const icoHtml = (ICONS[r.icon] || ICONS.file)("ct-ico");
            const rangeHtml = r.range ? `<span class="ct-row-range">:${esc(r.range)}</span>` : "";
            listHtml += `
              <button type="button" class="ct-row ${active ? "active" : ""}" role="option" aria-selected="${active}" data-ct-idx="${idx}">
                ${icoHtml}
                <span class="ct-name ${r.type === "file" || r.type === "folder" || r.type === "skill" || r.method ? "mono" : ""}">${methodHtml}${r.nameHtml}${rangeHtml}</span>
                <span class="ct-sec ${r.type === "file" || r.type === "folder" ? "mono" : ""}">${esc(r.sec)}</span>
                <span class="ct-kind">${esc(r.badge)}</span>
              </button>`;
          });
        });
      }

      const loadingBar = isLoadingShown
        ? `<div class="ct-loading-bar"><span class="dot dot-run" aria-hidden="true"></span><span>${esc(bi("正在搜索项目文件夹…（先显示已有结果）", "Searching project folder… (showing previous results)"))}</span></div>`
        : "";

      const weakNote = items.length > 0 && activeIdx === -1
        ? `<span class="ct-weak-pill">${esc(bi("无强匹配 · ↵ 按原文发送", "Weak match · ↵ sends text"))}</span>`
        : "";

      let crumbBar = "";
      if (activeCat) {
        crumbBar = `<div class="ct-crumb-bar"><button type="button" class="btn btn-sm btn-ghost ct-back-btn" data-ct="cat-back">← ${esc(bi("返回", "Back"))}</button><span class="fw-600">${esc(bi(activeCat.zh, activeCat.en))}</span><span class="text-faint ml-auto">${esc(bi("Backspace 返回上一级", "Backspace to go back"))}</span></div>`;
      } else if (inFolderDrill) {
        crumbBar = `<div class="ct-crumb-bar"><span class="mono">@${esc(query)}</span><span class="text-faint">${esc(bi("Tab 钻入子目录 · ↵ 选中当前项", "Tab opens subfolder · ↵ selects item"))}</span></div>`;
      }

      const hint = bi("↑↓ 移动 · Tab 补全/进入文件夹 · ↵ 确认 · Esc 关闭", "↑↓ move · Tab complete or open folder · ↵ confirm · Esc close");

      popup.innerHTML = `
        ${loadingBar}
        ${crumbBar}
        <div class="ct-list" role="presentation">${listHtml}</div>
        <div class="ct-foot">
          <span class="ct-hint">${esc(hint)}</span>
          ${weakNote}
        </div>`;
      popup.hidden = false;
      syncSlashButtonState();

      // Ensure highlighted row is visible inside scroll viewport
      const activeRow = popup.querySelector(".ct-row.active");
      activeRow?.scrollIntoView({ block: "nearest" });
    }

    function updateFromQuery(trig, query, { keepOldOnLoading = false, forceWeak = false } = {}) {
      const nextGroups = trig === "/" ? buildSlashGroups(query) : buildAtGroups(query);
      if (!keepOldOnLoading || nextGroups.length > 0) {
        groups = nextGroups;
      }
      const flat = groups.flatMap((g) => g.rows);
      if (!flat.length || forceWeak) {
        activeIdx = -1;
      } else {
        activeIdx = flat.findIndex((r) => r.strong);
      }
      renderPopup();
    }

    function closePopup(recordDismiss = false) {
      if (recordDismiss && activeTrigger) {
        dismissed = {
          trigger: activeTrigger.trigger,
          query: activeTrigger.query,
          start: activeTrigger.start,
          tokenText: `${activeTrigger.trigger}${activeTrigger.query}`,
          occurrence: activeTrigger.occurrence,
          node: activeTrigger.node,
        };
      }
      clearTimeout(loadingState.timer);
      loadingState = { active: false, shown: false, timer: null };
      activeTrigger = null;
      catFilter = null;
      presetMode = null;
      allowEmptySlashBeforeSpace = false;
      popup.hidden = true;
      syncSlashButtonState();
      if (pinnedTooltipChip && editor.contains(pinnedTooltipChip)) {
        requestAnimationFrame(() => { if (popup.hidden) showTooltipFor(pinnedTooltipChip); });
      }
    }

    // ── Caret & Token Manipulation ───────────────────────────────────────────
    function prevBoundaryForTextNode(node) {
      let prev = node.previousSibling;
      while (prev && prev.nodeType === Node.TEXT_NODE && prev.textContent === "") prev = prev.previousSibling;
      if (!prev) return "";
      if (prev.nodeType === Node.TEXT_NODE) return prev.textContent.slice(-1);
      if (prev.nodeType === Node.ELEMENT_NODE && prev.classList?.contains("ct-chip")) return " ";
      return "";
    }

    function getCaretContext() {
      const sel = window.getSelection();
      if (!sel || !sel.rangeCount) return null;
      const range = sel.getRangeAt(0);
      if (!range.collapsed) return null;
      if (!editor.contains(range.startContainer)) return null;
      if (range.startContainer.nodeType === Node.TEXT_NODE) {
        const node = range.startContainer;
        const textAfterOwn = node.textContent.slice(range.startOffset);
        const textAfterSib = !textAfterOwn && node.nextSibling?.nodeType === Node.TEXT_NODE ? node.nextSibling.textContent : "";
        return {
          node,
          offset: range.startOffset,
          textBefore: node.textContent.slice(0, range.startOffset),
          textAfter: textAfterOwn || textAfterSib,
          prevBoundary: prevBoundaryForTextNode(node),
        };
      }
      if (range.startContainer === editor && range.startOffset > 0) {
        const prev = editor.childNodes[range.startOffset - 1];
        if (prev?.nodeType === Node.TEXT_NODE) {
          const next = editor.childNodes[range.startOffset] || null;
          return {
            node: prev,
            offset: prev.textContent.length,
            textBefore: prev.textContent,
            textAfter: next?.nodeType === Node.TEXT_NODE ? next.textContent : "",
            prevBoundary: prevBoundaryForTextNode(prev),
          };
        }
      }
      return null;
    }

    function placeCaretAfter(node) {
      const sel = window.getSelection();
      if (!sel) return;
      const range = document.createRange();
      if (node.nodeType === Node.TEXT_NODE) {
        range.setStart(node, node.textContent.length);
      } else {
        range.setStartAfter(node);
      }
      range.collapse(true);
      sel.removeAllRanges();
      sel.addRange(range);
    }

    function replaceActiveToken(insertFn) {
      if (!activeTrigger || !activeTrigger.node || !editor.contains(activeTrigger.node)) {
        // Fallback for preset demo clicks: clear editor or append
        const textNode = [...editor.childNodes].reverse().find((n) => n.nodeType === Node.TEXT_NODE);
        if (textNode) {
          const m = textNode.textContent.match(/([/@][^\s]*)$/);
          if (m) {
            textNode.textContent = textNode.textContent.slice(0, textNode.textContent.length - m[0].length);
          }
        }
        insertFn(null);
        syncEmptyAttr();
        return;
      }
      const { node, start, end } = activeTrigger;
      const before = node.textContent.slice(0, start);
      const after = node.textContent.slice(end);
      node.textContent = before;
      const afterNode = document.createTextNode(after);
      node.after(afterNode);
      insertFn(node, afterNode);
      syncEmptyAttr();
    }

    function applySelection(idx, isTab) {
      const item = items[idx];
      if (!item) return;

      // Category row in empty `@` -> drill into category keeping popup open
      if (item.type === "category") {
        catFilter = item.catId;
        presetMode = null;
        if (activeTrigger?.node && editor.contains(activeTrigger.node)) {
          editor.focus();
          const r = document.createRange();
          r.setStart(activeTrigger.node, activeTrigger.end);
          r.collapse(true);
          const sel = window.getSelection();
          sel?.removeAllRanges();
          sel?.addRange(r);
        }
        updateFromQuery("@", activeTrigger?.query || "", {});
        return;
      }

      // Folder + Tab -> drill into folder (`@src/` stays open)
      if (item.type === "folder" && isTab) {
        presetMode = null;
        if (activeTrigger && activeTrigger.node && editor.contains(activeTrigger.node)) {
          const { node, start, end } = activeTrigger;
          const nextTok = `@${item.path}`;
          node.textContent = node.textContent.slice(0, start) + nextTok + node.textContent.slice(end);
          const sel = window.getSelection();
          const r = document.createRange();
          r.setStart(node, start + nextTok.length);
          r.collapse(true);
          sel.removeAllRanges();
          sel.addRange(r);
          activeTrigger = { ...activeTrigger, query: item.path, end: start + nextTok.length };
        } else {
          editor.textContent = `@${item.path}`;
          activeTrigger = { trigger: "@", query: item.path, start: 0, end: item.path.length + 1, occurrence: 0, node: editor.firstChild };
          placeCaretAfter(editor.firstChild);
        }
        updateFromQuery("@", item.path, {});
        return;
      }

      // `/` Action -> execute only on Enter/click, never on Tab
      if (item.type === "action") {
        if (isTab) return;
        replaceActiveToken((beforeNode) => {
          if (beforeNode) placeCaretAfter(beforeNode);
        });
        closePopup(false);
        onAction(item.id, item);
        return;
      }
      // Insert inline atomic chip (Skill, File, Folder, or SpanBay Object)
      let spec;
      if (item.type === "skill") {
        spec = { kind: "skill", name: item.data.name, descZh: item.data.descZh, descEn: item.data.descEn };
      } else if (item.type === "file") {
        spec = { kind: "file", path: item.path, range: item.range || "", bytes: item.data.bytes };
      } else if (item.type === "folder") {
        spec = { kind: "folder", path: item.path };
      } else {
        spec = {
          kind: item.objKind || "request",
          name: item.name,
          method: item.method,
          secZh: item.data.secZh,
          secEn: item.data.secEn,
        };
      }

      const chipEl = buildChipEl(spec);
      replaceActiveToken((beforeNode, afterNode) => {
        if (beforeNode) {
          beforeNode.after(chipEl);
          const space = document.createTextNode(afterNode && /^\s/.test(afterNode.textContent) ? "" : " ");
          chipEl.after(space);
          placeCaretAfter(space.textContent ? space : chipEl);
        } else {
          editor.appendChild(chipEl);
          const space = document.createTextNode(" ");
          editor.appendChild(space);
          placeCaretAfter(space);
        }
      });
      recomputeDisambiguation();
      closePopup(false);
      editor.focus();
    }

    function isDismissedStillPresent(d) {
      if (!d || !d.node || !editor.contains(d.node)) return false;
      const text = d.node.textContent || "";
      if (d.start < 0 || d.start > text.length) return false;
      const rest = text.slice(d.start);
      if (!rest.startsWith(d.tokenText)) return false;
      const afterCh = rest[d.tokenText.length] || "";
      return isRightBoundaryChar(afterCh);
    }

    function saveCaretIfInside() {
      const sel = window.getSelection();
      if (!sel || !sel.rangeCount) return;
      const r = sel.getRangeAt(0);
      if (editor.contains(r.startContainer)) {
        lastCaretRange = r.cloneRange();
      }
    }

    function detectFromEditor() {
      presetMode = null;
      recomputeDisambiguation();
      syncEmptyAttr();
      saveCaretIfInside();
      if (dismissed && !isDismissedStillPresent(dismissed)) {
        dismissed = null;
      }
      const ctx = getCaretContext();
      if (!ctx) {
        allowEmptySlashBeforeSpace = false;
        if (!popup.hidden) closePopup(false);
        return;
      }
      const tok = parseTriggerToken(ctx.textBefore, ctx.prevBoundary, ctx.textAfter, allowEmptySlashBeforeSpace);
      if (!tok) {
        allowEmptySlashBeforeSpace = false;
        if (!popup.hidden) closePopup(false);
        return;
      }
      if (tok.trigger !== "/" || tok.query !== "") {
        allowEmptySlashBeforeSpace = false;
      }
      if (
        dismissed &&
        dismissed.trigger === tok.trigger &&
        dismissed.query === tok.query &&
        dismissed.occurrence === tok.occurrence &&
        dismissed.start === tok.start &&
        dismissed.node === ctx.node
      ) {
        if (!popup.hidden) closePopup(false);
        return;
      }
      dismissed = null;
      activeTrigger = { ...tok, node: ctx.node };
      updateFromQuery(tok.trigger, tok.query, {});
    }

    function syncCaretInOpenPopup() {
      saveCaretIfInside();
      if (popup.hidden || composing) return;
      if (document.activeElement !== editor) return;
      const ctx = getCaretContext();
      if (!ctx) {
        closePopup(false);
        return;
      }
      const tok = parseTriggerToken(ctx.textBefore, ctx.prevBoundary, ctx.textAfter, allowEmptySlashBeforeSpace);
      if (!tok) {
        closePopup(false);
        return;
      }
      if (
        presetMode &&
        tok.trigger === presetMode.trigger &&
        tok.query === presetMode.query
      ) {
        return;
      }
      if (
        !activeTrigger ||
        tok.trigger !== activeTrigger.trigger ||
        tok.query !== activeTrigger.query ||
        tok.start !== activeTrigger.start ||
        ctx.node !== activeTrigger.node
      ) {
        detectFromEditor();
      }
    }

    // ── Event Listeners ──────────────────────────────────────────────────────
    editor.addEventListener("compositionstart", () => { composing = true; });
    editor.addEventListener("compositionend", () => {
      composing = false;
      detectFromEditor();
    });
    editor.addEventListener("input", (e) => {
      if (composing || e.isComposing) return;
      detectFromEditor();
    });
    editor.addEventListener("click", () => {
      if (composing) return;
      saveCaretIfInside();
      if (presetMode) {
        const ctx = getCaretContext();
        const tok = ctx ? parseTriggerToken(ctx.textBefore, ctx.prevBoundary, ctx.textAfter, allowEmptySlashBeforeSpace) : null;
        if (!tok) { closePopup(false); return; }
        if (tok.trigger === presetMode.trigger && tok.query === presetMode.query) return;
      }
      detectFromEditor();
    });
    editor.addEventListener("keyup", (e) => {
      if (composing || e.isComposing || e.keyCode === 229) return;
      if (!popup.hidden && (e.key === "ArrowUp" || e.key === "ArrowDown")) return;
      if (["ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown", "Home", "End", "PageUp", "PageDown"].includes(e.key)) {
        if (!popup.hidden) syncCaretInOpenPopup();
        else saveCaretIfInside();
      }
    });
    document.addEventListener("selectionchange", syncCaretInOpenPopup);

    // Plain-text only paste inside contenteditable composer
    editor.addEventListener("paste", (e) => {
      e.preventDefault();
      const raw = e.clipboardData?.getData("text/plain") ?? "";
      const text = raw.replace(/\r\n?/g, "\n");
      if (!text) return;
      const sel = window.getSelection();
      let range;
      if (sel && sel.rangeCount && editor.contains(sel.getRangeAt(0).startContainer)) {
        range = sel.getRangeAt(0);
      } else {
        range = document.createRange();
        range.selectNodeContents(editor);
        range.collapse(false);
        sel?.removeAllRanges();
        sel?.addRange(range);
      }
      range.deleteContents();
      if (range.startContainer.nodeType === Node.TEXT_NODE) {
        const node = range.startContainer;
        const off = range.startOffset;
        node.textContent = node.textContent.slice(0, off) + text + node.textContent.slice(off);
        const r = document.createRange();
        r.setStart(node, off + text.length);
        r.collapse(true);
        sel?.removeAllRanges();
        sel?.addRange(r);
      } else {
        const container = range.startContainer;
        const idx = range.startOffset;
        const prev = idx > 0 ? container.childNodes[idx - 1] : null;
        const next = container.childNodes[idx] || null;
        if (prev?.nodeType === Node.TEXT_NODE) {
          const off = prev.textContent.length;
          const tail = next?.nodeType === Node.TEXT_NODE ? next.textContent : "";
          if (next?.nodeType === Node.TEXT_NODE) next.remove();
          prev.textContent += text + tail;
          const r = document.createRange();
          r.setStart(prev, off + text.length);
          r.collapse(true);
          sel?.removeAllRanges();
          sel?.addRange(r);
        } else if (next?.nodeType === Node.TEXT_NODE) {
          next.textContent = text + next.textContent;
          const r = document.createRange();
          r.setStart(next, text.length);
          r.collapse(true);
          sel?.removeAllRanges();
          sel?.addRange(r);
        } else {
          const tNode = document.createTextNode(text);
          range.insertNode(tNode);
          placeCaretAfter(tNode);
        }
      }
      recomputeDisambiguation();
      detectFromEditor();
    });

    editor.addEventListener("keydown", (e) => {
      if (composing || e.isComposing || e.keyCode === 229) return;
      const plain = !e.shiftKey && !e.metaKey && !e.ctrlKey && !e.altKey;

      // Backspace on empty sub-query inside SpanBay category drill-in returns to top level
      if (e.key === "Backspace" && plain && !popup.hidden && catFilter) {
        const ctx = getCaretContext();
        const tok = ctx ? parseTriggerToken(ctx.textBefore, ctx.prevBoundary, ctx.textAfter, allowEmptySlashBeforeSpace) : null;
        if (tok && tok.trigger === "@" && tok.query === "") {
          e.preventDefault();
          catFilter = null;
          updateFromQuery("@", "", {});
          return;
        }
      }

      // Atomic chip deletion on Backspace
      if (e.key === "Backspace" && plain) {
        const sel = window.getSelection();
        if (sel && sel.isCollapsed && sel.rangeCount) {
          const r = sel.getRangeAt(0);
          let chipToRemove = null;
          if (r.startContainer === editor && r.startOffset > 0) {
            let prev = editor.childNodes[r.startOffset - 1];
            while (prev && prev.nodeType === Node.TEXT_NODE && prev.textContent === "") prev = prev.previousSibling;
            if (prev?.classList?.contains("ct-chip")) chipToRemove = prev;
          } else if (r.startContainer.nodeType === Node.TEXT_NODE && r.startOffset === 0) {
            let prev = r.startContainer.previousSibling;
            while (prev && prev.nodeType === Node.TEXT_NODE && prev.textContent === "") prev = prev.previousSibling;
            if (prev?.classList?.contains("ct-chip")) chipToRemove = prev;
          }
          if (chipToRemove) {
            e.preventDefault();
            if (chipToRemove === pinnedTooltipChip) pinnedTooltipChip = null;
            if (chipToRemove === currentTipChip) currentTipChip = null;
            chipToRemove.remove();
            recomputeDisambiguation();
            hideTooltip();
            syncEmptyAttr();
            return;
          }
        }
      }

      // Keyboard navigation when trigger popup is open (never hijack Shift+Tab or Cmd+Enter)
      if (!popup.hidden) {
        const isDown = (e.key === "ArrowDown" && plain) || (e.ctrlKey && !e.metaKey && !e.altKey && !e.shiftKey && e.key.toLowerCase() === "n");
        const isUp = (e.key === "ArrowUp" && plain) || (e.ctrlKey && !e.metaKey && !e.altKey && !e.shiftKey && e.key.toLowerCase() === "p");
        if (isDown) {
          if (items.length) {
            e.preventDefault();
            activeIdx = activeIdx < 0 ? 0 : (activeIdx + 1) % items.length;
            renderPopup();
          }
          return;
        }
        if (isUp) {
          if (items.length) {
            e.preventDefault();
            activeIdx = activeIdx <= 0 ? items.length - 1 : activeIdx - 1;
            renderPopup();
          }
          return;
        }
        if (e.key === "Escape" && plain) {
          e.preventDefault();
          e.stopImmediatePropagation();
          closePopup(true);
          return;
        }
        if (e.key === "Tab" && plain) {
          if (items.length) {
            e.preventDefault();
            const pick = activeIdx >= 0 ? activeIdx : 0;
            applySelection(pick, true);
          }
          return;
        }
        if (e.key === "Enter" && plain) {
          if (activeIdx >= 0 && items[activeIdx]) {
            e.preventDefault();
            e.stopImmediatePropagation();
            applySelection(activeIdx, false);
            return;
          }
          // Weak/no match -> close popup and let Enter fall through to normal submit routing
          closePopup(false);
          return;
        }
      }
    });

    popup.addEventListener("mousedown", (e) => {
      // Prevent blur of editor when clicking popup items
      e.preventDefault();
    });
    popup.addEventListener("click", (e) => {
      e.stopPropagation();
      if (e.target.closest('[data-ct="cat-back"]')) {
        catFilter = null;
        updateFromQuery("@", activeTrigger?.query || "", {});
        return;
      }
      const bindBtn = e.target.closest('[data-ct="bind-dir"]');
      if (bindBtn) {
        dirBound = true;
        presetMode = null;
        onBindDir();
        if (activeTrigger) {
          if (activeTrigger.node && editor.contains(activeTrigger.node)) {
            editor.focus();
            const r = document.createRange();
            r.setStart(activeTrigger.node, activeTrigger.end);
            r.collapse(true);
            const sel = window.getSelection();
            sel?.removeAllRanges();
            sel?.addRange(r);
          }
          updateFromQuery("@", activeTrigger.query, {});
        } else {
          openPreset({ trigger: "@", query: "", dirBound: true });
        }
        return;
      }
      const row = e.target.closest(".ct-row[data-ct-idx]");
      if (row) {
        applySelection(Number(row.dataset.ctIdx), false);
      }
    });
    popup.addEventListener("mousemove", (e) => {
      const row = e.target.closest(".ct-row[data-ct-idx]");
      if (!row) return;
      const idx = Number(row.dataset.ctIdx);
      if (idx !== activeIdx) {
        activeIdx = idx;
        popup.querySelectorAll(".ct-row").forEach((r, i) => {
          r.classList.toggle("active", i === activeIdx);
          r.setAttribute("aria-selected", String(i === activeIdx));
        });
      }
    });

    // Hover tooltip on inline chips (debounced hide avoids flicker across adjacent chips)
    editor.addEventListener("mouseover", (e) => {
      const chip = e.target.closest(".ct-chip");
      if (chip) {
        clearTimeout(tipHideTimer);
        tipHideTimer = null;
        showTooltipFor(chip);
      }
    });
    editor.addEventListener("mouseout", (e) => {
      const chip = e.target.closest(".ct-chip");
      if (chip && !chip.contains(e.relatedTarget)) {
        if (e.relatedTarget?.closest?.(".ct-chip")) return;
        clearTimeout(tipHideTimer);
        tipHideTimer = setTimeout(() => {
          tipHideTimer = null;
          hideTooltip();
        }, 80);
      }
    });
    editor.addEventListener("mouseleave", () => {
      clearTimeout(tipHideTimer);
      tipHideTimer = setTimeout(() => {
        tipHideTimer = null;
        hideTooltip();
      }, 80);
    });

    document.addEventListener("click", (e) => {
      if (!popup.hidden && !e.target.closest("#chat-trigger-popup") && !e.target.closest("#chat-composer-input") && !e.target.closest("#chat-skills-btn")) {
        closePopup(false);
      }
    });
    // ── Public API for chat-states.js Review States & Footer "/" Button ──────
    function insertSlashFromButton() {
      const activeKind = presetMode?.trigger || activeTrigger?.trigger;
      if (!popup.hidden && activeKind === "/") {
        editor.focus();
        if (lastCaretRange && editor.contains(lastCaretRange.startContainer)) {
          const sel = window.getSelection();
          sel?.removeAllRanges();
          sel?.addRange(lastCaretRange);
        }
        return;
      }
      presetMode = null;
      dismissed = null;
      editor.focus();

      const sel = window.getSelection();
      let range = null;
      if (sel && sel.rangeCount && editor.contains(sel.getRangeAt(0).startContainer)) {
        range = sel.getRangeAt(0);
      } else if (lastCaretRange && editor.contains(lastCaretRange.startContainer)) {
        range = lastCaretRange.cloneRange();
        sel?.removeAllRanges();
        sel?.addRange(range);
      } else {
        range = document.createRange();
        range.selectNodeContents(editor);
        range.collapse(false);
        sel?.removeAllRanges();
        sel?.addRange(range);
      }

      if (!range.collapsed) {
        range.deleteContents();
      }

      const existingCtx = getCaretContext();
      if (existingCtx) {
        const existingTok = parseTriggerToken(existingCtx.textBefore, existingCtx.prevBoundary, existingCtx.textAfter, true);
        if (existingTok && existingTok.trigger === "/" && existingTok.query === "") {
          allowEmptySlashBeforeSpace = true;
          detectFromEditor();
          return;
        }
      }

      if (!editor.querySelector(".ct-chip") && getPlainText().length === 0 && editor.firstChild) {
        editor.replaceChildren();
        range = document.createRange();
        range.selectNodeContents(editor);
        range.collapse(false);
        sel?.removeAllRanges();
        sel?.addRange(range);
      }

      let tNode;
      let caretOff;
      if (range.startContainer.nodeType === Node.TEXT_NODE) {
        tNode = range.startContainer;
        const off = range.startOffset;
        const before = tNode.textContent.slice(0, off);
        const after = tNode.textContent.slice(off);
        const prevCh = before.length > 0 ? before[before.length - 1] : prevBoundaryForTextNode(tNode);
        const precededByChip = before.length === 0 && prevCh === " " && (() => {
          let p = tNode.previousSibling;
          while (p && p.nodeType === Node.TEXT_NODE && p.textContent === "") p = p.previousSibling;
          return Boolean(p?.classList?.contains("ct-chip"));
        })();
        const needsSpace = before.length > 0
          ? !isBoundaryChar(prevCh)
          : (prevCh !== "" && !precededByChip && !isBoundaryChar(prevCh));
        const nextCh = after.length > 0 ? after[0] : (tNode.nextSibling?.nodeType === Node.TEXT_NODE ? tNode.nextSibling.textContent[0] || "" : "");
        const needsTrail = nextCh !== "" && !isRightBoundaryChar(nextCh);
        const ins = needsSpace ? " /" : "/";
        const trail = needsTrail ? " " : "";
        tNode.textContent = before + ins + trail + after;
        caretOff = before.length + ins.length;
      } else {
        const container = range.startContainer;
        const idx = range.startOffset;
        const prev = idx > 0 ? container.childNodes[idx - 1] : null;
        const next = container.childNodes[idx] || null;
        const prevIsChip = Boolean(prev?.classList?.contains?.("ct-chip"));
        const prevText = prev?.nodeType === Node.TEXT_NODE ? prev.textContent : "";
        const nextText = next?.nodeType === Node.TEXT_NODE ? next.textContent : "";
        const prevCh = prevText ? prevText[prevText.length - 1] : "";
        const needsSpace = prevText.length > 0 && !isBoundaryChar(prevCh) && !prevIsChip;
        const nextCh = nextText ? nextText[0] : "";
        const needsTrail = nextCh !== "" && !isRightBoundaryChar(nextCh);
        const ins = needsSpace ? " /" : "/";
        const trail = needsTrail ? " " : "";
        if (prev?.nodeType === Node.TEXT_NODE) {
          const baseLen = prev.textContent.length;
          prev.textContent = prev.textContent + ins + trail;
          tNode = prev;
          caretOff = baseLen + ins.length;
        } else {
          tNode = document.createTextNode(ins + trail);
          if (next) container.insertBefore(tNode, next);
          else container.appendChild(tNode);
          caretOff = ins.length;
        }
      }

      const nextRange = document.createRange();
      nextRange.setStart(tNode, caretOff);
      nextRange.collapse(true);
      sel?.removeAllRanges();
      sel?.addRange(nextRange);
      lastCaretRange = nextRange.cloneRange();

      allowEmptySlashBeforeSpace = true;
      syncEmptyAttr();
      detectFromEditor();
    }

    function openPreset(cfg) {
      clearTimeout(tipHideTimer);
      tipHideTimer = null;
      closePopup(false);
      pinnedTooltipChip = null;
      currentTipChip = null;
      tooltip.hidden = true;
      dirBound = cfg.dirBound !== false;
      const text = cfg.text ?? `${cfg.trigger}${cfg.query || ""}`;
      editor.textContent = text;
      syncEmptyAttr();
      const firstNode = editor.firstChild;
      const trigPos = text.lastIndexOf(cfg.trigger);
      activeTrigger = {
        trigger: cfg.trigger,
        query: cfg.query || "",
        start: trigPos >= 0 ? trigPos : 0,
        end: text.length,
        occurrence: 0,
        node: firstNode,
      };
      presetMode = { trigger: cfg.trigger, query: cfg.query || "", loading: Boolean(cfg.loading) };

      if (cfg.loading) {
        // Seed stale results (`@rou`) while typing `@failover` >200ms loading — never pre-highlight!
        groups = buildAtGroups(cfg.oldQuery || "rou").map((g) => ({
          ...g,
          hasStrong: false,
          rows: g.rows.map((r) => ({ ...r, strong: false, stale: true })),
        }));
        activeIdx = -1;
        renderPopup();
      } else {
        updateFromQuery(cfg.trigger, cfg.query || "", { forceWeak: Boolean(cfg.weak) });
      }
    }

    function setRichContent(parts) {
      clearTimeout(tipHideTimer);
      tipHideTimer = null;
      closePopup(false);
      pinnedTooltipChip = null;
      currentTipChip = null;
      tooltip.hidden = true;
      editor.innerHTML = "";
      parts.forEach((p) => {
        if (typeof p === "string") {
          editor.appendChild(document.createTextNode(p));
        } else {
          const chipEl = buildChipEl(p);
          editor.appendChild(chipEl);
          if (p.pinnedTip) pinnedTooltipChip = chipEl;
        }
      });
      recomputeDisambiguation();
      syncEmptyAttr();
      if (pinnedTooltipChip) {
        requestAnimationFrame(() => showTooltipFor(pinnedTooltipChip));
      }
    }

    function reset() {
      clearTimeout(tipHideTimer);
      tipHideTimer = null;
      closePopup(false);
      pinnedTooltipChip = null;
      currentTipChip = null;
      tooltip.hidden = true;
      dirBound = true;
      editor.innerHTML = "";
      syncEmptyAttr();
    }

    syncEmptyAttr();

    return {
      insertSlashFromButton,
      openPreset,
      setRichContent,
      reset,
      closePopup,
      setDirBound: (b) => { dirBound = Boolean(b); },
      isOpen: () => !popup.hidden,
      hasSelection: () => !popup.hidden && activeIdx >= 0 && Boolean(items[activeIdx]),
      isComposing: () => composing,
      parseTriggerToken,
      parseAtQuery,
    };
  }

  window.PD.ChatTriggers = { createController, parseTriggerToken, parseAtQuery, elideMiddleDir, fuzzyMatch };
})();
