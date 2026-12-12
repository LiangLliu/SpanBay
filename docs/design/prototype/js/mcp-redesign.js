/* SpanBay Prototype — Settings › Agent › MCP Servers (ZCode-inspired minimal in-place pages)
   No side drawers/sheets, no scopes. All views live in-place inside Settings with centered modals
   for stdio launch confirmation and delete confirmation. Supports zh/en & light/dark.
   Deep-links: ?module=settings&set=mcp&mcp=<state>&lang=zh|en&mode=light|dark */
window.PD = window.PD || {};

(() => {
  const esc = (s) => String(s ?? "")
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;");

  const byId = (id) => document.getElementById(id);
  const ov = () => window.SpanBayOverlays;

  const PLUG_SVG = `<svg class="icon" style="width:17px;height:17px" viewBox="0 0 24 24"><path d="M12 22v-5"/><path d="M9 8V2"/><path d="M15 8V2"/><path d="M18 8v5a6 6 0 0 1-12 0V8z"/></svg>`;
  const SEARCH_SVG = `<svg class="icon icon-sm" viewBox="0 0 24 24"><circle cx="11" cy="11" r="8"/><line x1="21" y1="21" x2="16.65" y2="16.65"/></svg>`;
  const REFRESH_SVG = `<svg class="icon icon-sm" viewBox="0 0 24 24"><polyline points="23 4 23 10 17 10"/><path d="M20.49 15a9 9 0 1 1-2.12-9.36L23 10"/></svg>`;

  // ── Bilingual Dictionary (zh-CN / en; zero false encryption/keychain claims) ─
  const I18N = {
    zh: {
      group: "智能体",
      titleList: "MCP 服务器",
      searchPh: "搜索 MCP 服务器…",
      installed: "已安装",
      btnNew: "+ 新建",
      moreImport: "从 JSON 导入",
      moreExport: "导出 JSON（不含密钥）",
      emptyText: "还没有安装任何 MCP 服务器。点击新建添加本地命令或远程 HTTP 服务器。",
      noMatch: "没有匹配的 MCP 服务器。",
      needReviewRow: (n) => `需复核 ${n} 个新工具`,
      connectingText: "连接中…",
      // New & Detail page header
      backToList: "← 返回列表",
      titleNew: "新建 MCP 服务器",
      subNew: "填写新的 MCP 配置，保存后返回列表。",
      subDetail: "修改配置、管理已发现的工具，或查看脱敏运行日志。",
      tabForm: "表单",
      tabJson: "JSON",
      // Form fields
      fldName: "名称",
      phName: "my-mcp-server",
      fldType: "类型",
      typeStdio: "stdio（本地命令）",
      typeHttp: "HTTP（Streamable HTTP）",
      typeSse: "SSE（Server-Sent Events）",
      hintSse: "旧版 HTTP+SSE 传输，仅用于尚未支持 Streamable HTTP 的服务器。",
      fldTimeout: "超时时间（秒）",
      hintTimeout: "范围 5–3600 秒，留空使用默认值 120 秒。",
      fldCmd: "命令",
      phCmd: "npx",
      hintCmdPaste: "支持直接粘贴完整命令行，将自动拆分为命令与参数。",
      autoSplitOk: "已自动拆分为命令与参数。",
      fldArgs: "参数（空格分隔）",
      phArgs: "-y @modelcontextprotocol/server-memory",
      optEnv: "环境变量（可选）",
      optHdrs: "请求头（可选）",
      btnAddEnv: "+ 添加环境变量",
      envVaultNote: "环境变量的值按服务器 ID 隔离存于本机 0600 保险库（明文 SQLite），编辑时仅显示掩码提示。",
      hdrVaultNote: "请求头的值按服务器 ID 隔离存于本机 0600 保险库（明文 SQLite）；支持 {{global.KEY}} 引用全局变量。",
      savedMask: (hint) => `已保存 ${hint}`,
      btnReplace: "替换",
      btnCancelReplace: "取消",
      btnSave: "保存",
      btnCancel: "取消",
      // JSON mode
      fldFullJson: "完整配置",
      hintFullJson: "支持直接粘贴 {\"server-name\": {...}} 或 {\"mcpServers\": {\"server-name\": {...}}}，也可一次粘贴多个服务器。",
      errJsonInvalid: (msg) => `JSON 语法错误：${msg}`,
      errJsonEmpty: "未检测到可导入的服务器配置，请检查 JSON 结构。",
      errTimeoutRange: "超时时间需在 5 至 3600 秒之间。",
      errHdrJson: "请求头需为合法的 JSON 对象，例如 {\"Authorization\": \"Bearer …\"}。",
      jsonDetected: (names) => `已识别 ${names.length} 个服务器：${names.join("、")}`,
      // Modals
      stdioModalTitle: "允许在本机启动此命令？",
      stdioModalDesc: "SpanBay 会以当前用户权限直接启动以下进程（不经 Shell，无 OS 沙箱）。请确认命令与环境变量键名可信。",
      auditArgv: "完整命令",
      auditCwd: "工作目录",
      auditCwdDefault: "私有 0700 临时目录（默认）",
      auditEnv: "环境变量键",
      auditNone: "无额外变量（仅基础净化环境）",
      btnAllowSave: "允许并保存",
      delModalTitle: "删除服务器？",
      delModalDesc: (name) => `确定要删除「${name}」吗？它的本机保险库凭据、逐工具设置与超时覆盖将被一并移除。`,
      btnDelete: "删除",
      // Detail cards
      errCardTitle: "连接失败",
      btnRetry: "重试连接",
      toolsTitle: "工具",
      toolsEmpty: "服务器尚未连接或暂未返回工具列表。",
      reviewBannerTitle: (n) => `需复核 ${n} 个新/变更工具：`,
      reviewBannerHint: "批准前这些工具每次调用都会强制询问。",
      btnApprove: "批准",
      tagRo: "只读",
      tagWrite: "写",
      tagPending: "待复核",
      logsTitle: "日志",
      logsSummary: (n) => `stderr · 最近 ${n} 行（密钥已脱敏）`,
      logsEmpty: "本次启动后暂无 stderr 输出。",
      btnDeleteServer: "删除服务器",
      // Status badges on detail header
      stRunning: "运行中",
      stIdle: "空闲",
      stDisabled: "已停用",
      stError: "连接错误",
      stReview: (n) => `需复核 ${n} 个新工具`,
      barLabel: "MCP 原型状态",
    },
    en: {
      group: "Agent",
      titleList: "MCP servers",
      searchPh: "Search MCP servers…",
      installed: "Installed",
      btnNew: "+ New",
      moreImport: "Import from JSON",
      moreExport: "Export JSON (no secrets)",
      emptyText: "No MCP servers installed yet. Create one to connect a local command or remote HTTP server.",
      noMatch: "No matching MCP servers.",
      needReviewRow: (n) => `${n} new tool(s) need review`,
      connectingText: "Connecting…",
      backToList: "← Back to list",
      titleNew: "New MCP server",
      subNew: "Fill in the MCP configuration. You will return to the list after saving.",
      subDetail: "Edit configuration, manage discovered tools, or inspect redacted logs.",
      tabForm: "Form",
      tabJson: "JSON",
      fldName: "Name",
      phName: "my-mcp-server",
      fldType: "Type",
      typeStdio: "stdio (Local command)",
      typeHttp: "HTTP (Streamable HTTP)",
      typeSse: "SSE (Server-Sent Events)",
      hintSse: "Legacy HTTP+SSE transport, for servers that don't support Streamable HTTP yet.",
      fldTimeout: "Timeout (seconds)",
      hintTimeout: "5–3600 seconds. Leave blank for the default (120 s).",
      fldCmd: "Command",
      phCmd: "npx",
      hintCmdPaste: "Paste a full command line to automatically split into command and arguments.",
      autoSplitOk: "Split pasted command line into command and arguments.",
      fldArgs: "Arguments (space-separated)",
      phArgs: "-y @modelcontextprotocol/server-memory",
      optEnv: "Environment variables (optional)",
      optHdrs: "Headers (optional)",
      btnAddEnv: "+ Add variable",
      envVaultNote: "Values are stored per server ID in the local 0600 plaintext vault; editing displays masked hints only.",
      hdrVaultNote: "Header values are stored per server ID in the local 0600 plaintext vault; {{global.KEY}} references are supported.",
      savedMask: (hint) => `Saved ${hint}`,
      btnReplace: "Replace",
      btnCancelReplace: "Cancel",
      btnSave: "Save",
      btnCancel: "Cancel",
      fldFullJson: "Full configuration",
      hintFullJson: "Paste {\"server-name\": {...}} or {\"mcpServers\": {\"server-name\": {...}}} directly. Multiple servers are supported in one paste.",
      errJsonInvalid: (msg) => `Invalid JSON: ${msg}`,
      errJsonEmpty: "No server entries found in JSON.",
      errTimeoutRange: "Timeout must be between 5 and 3600 seconds.",
      errHdrJson: "Headers must be a valid JSON object, e.g. {\"Authorization\": \"Bearer …\"}.",
      jsonDetected: (names) => `Detected ${names.length} server(s): ${names.join(", ")}`,
      stdioModalTitle: "Allow running this command locally?",
      stdioModalDesc: "SpanBay will launch this process directly under your user account (no shell, no OS sandbox). Verify the command and environment keys before starting.",
      auditArgv: "Command",
      auditCwd: "Working dir",
      auditCwdDefault: "Private 0700 temp directory (default)",
      auditEnv: "Env keys",
      auditNone: "None (sanitized base environment only)",
      btnAllowSave: "Allow & Save",
      delModalTitle: "Delete server?",
      delModalDesc: (name) => `Remove "${name}"? Its local vault secrets, per-tool settings, and timeout override will also be deleted.`,
      btnDelete: "Delete",
      errCardTitle: "Connection failed",
      btnRetry: "Retry connection",
      toolsTitle: "Tools",
      toolsEmpty: "Server has not connected or returned any tools yet.",
      reviewBannerTitle: (n) => `${n} new/changed tool(s) need review:`,
      reviewBannerHint: "Unreviewed tools ask for confirmation on every call.",
      btnApprove: "Approve",
      tagRo: "Read-only",
      tagWrite: "Write",
      tagPending: "Needs review",
      logsTitle: "Logs",
      logsSummary: (n) => `stderr · last ${n} lines (secrets redacted)`,
      logsEmpty: "No stderr output since SpanBay started.",
      btnDeleteServer: "Delete server",
      stRunning: "Running",
      stIdle: "Idle",
      stDisabled: "Disabled",
      stError: "Error",
      stReview: (n) => `${n} tool(s) need review`,
      barLabel: "MCP Prototype State",
    },
  };

  const SETTINGS_NAV_EN = {
    general: "General", appearance: "Appearance", shortcuts: "Shortcuts",
    requests: "Request defaults", network: "Network", mock: "Mock servers", data: "Data & sync",
    "ai/agent": "Defaults", "ai/personalization": "Personalization", "ai/memory": "Project & trust",
    "ai/subagents": "Subagents & roles", "ai/tools": "Tools", "ai/permissions": "Permissions",
    "ai/mcp": "MCP servers", "ai/skills": "Skills",
    "ai/routing": "Retry & failover", "ai/catalog": "Models & pricing",
    advanced: "Advanced", about: "About",
  };
  const SETTINGS_GROUP_EN = {
    general: "General", workspace: "Requests & Data", agent: "Agent", ai: "Models", system: "System",
  };
  const origNavLabels = {};
  const origGroupLabels = {};

  // ── Seed Servers ───────────────────────────────────────────────────────────
  function seedServers() {
    return [
      {
        id: "mcp_ctx7",
        name: "context7",
        type: "http",
        url: "https://mcp.context7.com/mcp",
        headers: [{ key: "Authorization", savedHint: "••••9f2a", value: "", replacing: false }],
        headersJson: '{\n  "Authorization": "Saved ••••9f2a"\n}',
        timeout: 120,
        enabled: true,
        status: "running",
        reviewTools: [],
        tools: [
          { name: "resolve-library-id", ro: true, enabled: true, descZh: "按包名检索对应的官方文档库 ID", descEn: "Resolve a package name to a documentation library ID" },
          { name: "query-docs", ro: true, enabled: true, descZh: "查询指定库的最新 API 文档与示例", descEn: "Query up-to-date API docs and code examples" },
        ],
        logs: [
          { ts: "14:18:02", src: "sys", text: "[spanbay] connected HTTP https://mcp.context7.com/mcp (164 ms)" },
        ],
      },
      {
        id: "mcp_fs",
        name: "filesystem",
        type: "stdio",
        command: "npx",
        args: "-y @modelcontextprotocol/server-filesystem ~/code",
        cwd: "",
        env: [
          { key: "NODE_ENV", value: "production", savedHint: "", replacing: false },
          { key: "MCP_API_TOKEN", value: "", savedHint: "••••4b9e", replacing: false },
        ],
        timeout: 120,
        enabled: true,
        status: "review",
        reviewTools: ["search_files", "bulk_replace"],
        tools: [
          { name: "read_file", ro: true, enabled: true, descZh: "读取允许目录内文件的完整文本内容", descEn: "Read full UTF-8 contents of an allowed file" },
          { name: "list_directory", ro: true, enabled: true, descZh: "列出指定目录下的文件与子目录", descEn: "List files and subdirectories in a path" },
          { name: "search_files", ro: false, pending: true, enabled: true, descZh: "搜索文件并可选写入索引（只读标记已变更为写）", descEn: "Search files with optional index write (changed read-only → write)" },
          { name: "write_file", ro: false, enabled: true, descZh: "新建或覆写允许目录内的文件", descEn: "Create or overwrite a file in an allowed directory" },
          { name: "bulk_replace", ro: false, pending: true, enabled: false, descZh: "新增工具：跨多个匹配文件执行批量替换", descEn: "New tool: replace text across multiple matched files" },
          { name: "delete_file", ro: false, enabled: false, descZh: "永久删除目标文件", descEn: "Delete a file permanently" },
        ],
        logs: [
          { ts: "14:22:01", src: "sys", text: "[spanbay] spawned stdio `npx` (TMPDIR=/var/folders/.../spanbay-mcp-501/mcp_fs)" },
          { ts: "14:22:01", src: "err", text: "[stderr] Secure MCP Filesystem Server running on stdio" },
          { ts: "14:22:02", src: "sys", text: "[spanbay] tools/list -> 6 tools (2 need review: search_files, bulk_replace)" },
          { ts: "14:22:02", src: "err", text: "[stderr] MCP_API_TOKEN=[REDACTED]" },
        ],
      },
      {
        id: "mcp_mem",
        name: "memory",
        type: "stdio",
        command: "npx",
        args: "-y @modelcontextprotocol/server-memory",
        cwd: "",
        env: [],
        timeout: 120,
        enabled: true,
        status: "running",
        reviewTools: [],
        tools: [
          { name: "read_graph", ro: true, enabled: true, descZh: "读取本地知识图谱中的实体与关系", descEn: "Read entities and relations from the local graph" },
          { name: "create_entities", ro: false, enabled: true, descZh: "向知识图谱写入新的实体节点", descEn: "Add new entity nodes to the knowledge graph" },
        ],
        logs: [
          { ts: "14:10:15", src: "err", text: "[stderr] Knowledge Graph MCP Server running on stdio" },
        ],
      },
      {
        id: "mcp_pg",
        name: "postgres-readonly",
        type: "stdio",
        command: "uvx",
        args: "mcp-server-postgres postgresql://readonly@127.0.0.1:5432/app",
        cwd: "",
        env: [{ key: "PGPASSWORD", value: "", savedHint: "••••7c10", replacing: false }],
        timeout: 60,
        enabled: true,
        status: "error",
        shortErrZh: "未找到可执行文件 uvx",
        shortErrEn: "Executable `uvx` not found",
        fullErrZh: "ENOENT: 未在登录 shell PATH 中找到可执行文件 `uvx`（已检查 /opt/homebrew/bin、/usr/local/bin、~/.local/bin）。请先安装 uv 或将命令改为绝对路径。",
        fullErrEn: "ENOENT: executable `uvx` not found in login shell PATH (checked /opt/homebrew/bin, /usr/local/bin, ~/.local/bin). Install uv or enter an absolute binary path.",
        reviewTools: [],
        tools: [],
        logs: [
          { ts: "14:15:09", src: "bad", text: "[spanbay] spawn failed: ENOENT `uvx` not found in login PATH" },
          { ts: "14:15:09", src: "err", text: "[spanbay] PGPASSWORD=[REDACTED]" },
        ],
      },
      {
        id: "mcp_sse",
        name: "legacy-search",
        type: "sse",
        url: "https://mcp.example.com/sse",
        headers: [{ key: "Authorization", savedHint: "••••3d81", value: "", replacing: false }],
        headersJson: '{\n  "Authorization": "Saved ••••3d81"\n}',
        timeout: 120,
        enabled: true,
        status: "running",
        reviewTools: [],
        tools: [
          { name: "search_docs", ro: true, enabled: true, descZh: "按关键词检索旧版内部文档索引", descEn: "Search internal legacy documentation index" },
        ],
        logs: [
          { ts: "14:19:10", src: "sys", text: "[spanbay] connected SSE https://mcp.example.com/sse -> POST /messages?session=8f2a (182 ms)" },
        ],
      },
      {
        id: "mcp_lin",
        name: "linear",
        type: "http",
        url: "https://mcp.linear.app/mcp",
        headers: [],
        headersJson: "",
        timeout: 120,
        enabled: false,
        status: "idle",
        reviewTools: [],
        tools: [],
        logs: [],
      },
    ];
  }

  const SAMPLE_SINGLE_JSON = JSON.stringify({
    "my-mcp-server": {
      type: "stdio",
      command: "npx",
      args: ["-y", "@modelcontextprotocol/server-memory"],
    },
  }, null, 2);

  const SAMPLE_MULTI_JSON = JSON.stringify({
    mcpServers: {
      "context7-docs": {
        type: "http",
        url: "https://mcp.context7.com/mcp",
        headers: { Authorization: "Bearer ctx7_example_token" },
      },
      "local-notes": {
        type: "stdio",
        command: "npx",
        args: ["-y", "@modelcontextprotocol/server-filesystem", "~/notes"],
      },
      "fetch-web": {
        type: "stdio",
        command: "uvx",
        args: ["mcp-server-fetch"],
      },
    },
  }, null, 2);

  // ── Parsers & Validation ───────────────────────────────────────────────────
  function splitArgs(raw) {
    const out = [];
    let cur = "";
    let q = null;
    const s = (raw || "").trim();
    for (let i = 0; i < s.length; i++) {
      const ch = s[i];
      if (q) {
        if (ch === q) q = null;
        else if (ch === "\\" && q === '"' && i + 1 < s.length) cur += s[++i];
        else cur += ch;
      } else if (ch === "'" || ch === '"') {
        q = ch;
      } else if (/\s/.test(ch)) {
        if (cur) { out.push(cur); cur = ""; }
      } else {
        cur += ch;
      }
    }
    if (cur) out.push(cur);
    return out;
  }

  function validateJsonConfig(raw) {
    const text = (raw || "").trim();
    if (!text) return { ok: false, error: t("errJsonEmpty"), entries: [] };
    let parsed;
    try {
      parsed = JSON.parse(text);
    } catch (err) {
      return { ok: false, error: t("errJsonInvalid", err.message), entries: [] };
    }
    if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
      return { ok: false, error: t("errJsonEmpty"), entries: [] };
    }
    const container = parsed.mcpServers && typeof parsed.mcpServers === "object"
      ? parsed.mcpServers
      : parsed;
    const entries = [];
    for (const [name, cfg] of Object.entries(container)) {
      if (!cfg || typeof cfg !== "object" || Array.isArray(cfg)) continue;
      const typ = String(cfg.type || cfg.transport || "").toLowerCase();
      const isSse = typ === "sse";
      const isHttp = !isSse && (typ === "http" || typ === "streamable-http" || typ === "streamable_http" || Boolean(cfg.url));
      const isRemote = isSse || isHttp;
      if (isRemote && !cfg.url) continue;
      if (!isRemote && !cfg.command) continue;
      entries.push({
        name,
        type: isSse ? "sse" : isHttp ? "http" : "stdio",
        command: cfg.command || "",
        args: Array.isArray(cfg.args) ? cfg.args.join(" ") : "",
        url: cfg.url || "",
        env: cfg.env && typeof cfg.env === "object"
          ? Object.entries(cfg.env).map(([k, v]) => ({ key: k, value: String(v), savedHint: "", replacing: false }))
          : [],
        headers: cfg.headers && typeof cfg.headers === "object"
          ? Object.entries(cfg.headers).map(([k, v]) => ({ key: k, value: String(v), savedHint: "", replacing: false }))
          : [],
        timeout: Number(cfg.timeout) || 120,
      });
    }
    if (!entries.length) return { ok: false, error: t("errJsonEmpty"), entries: [] };
    return { ok: true, error: "", entries };
  }

  function validateForm(f) {
    const name = (f.name || "").trim();
    if (!name) return { valid: false, err: "" };
    const toRaw = String(f.timeout ?? "").trim();
    if (toRaw) {
      const n = Number(toRaw);
      if (!Number.isInteger(n) || n < 5 || n > 3600) return { valid: false, err: t("errTimeoutRange") };
    }
    if (f.type === "http" || f.type === "sse") {
      const u = (f.url || "").trim();
      if (!/^https?:\/\/\S+/i.test(u)) return { valid: false, err: "" };
      if (f.headersOpen && (f.headersJson || "").trim()) {
        try {
          const obj = JSON.parse(f.headersJson);
          if (!obj || typeof obj !== "object" || Array.isArray(obj)) return { valid: false, err: t("errHdrJson") };
        } catch {
          return { valid: false, err: t("errHdrJson") };
        }
      }
      return { valid: true, err: "" };
    }
    if (!(f.command || "").trim()) return { valid: false, err: "" };
    return { valid: true, err: "" };
  }

  function exportSafeJson(list) {
    const map = {};
    list.forEach((s) => {
      if (s.type === "http" || s.type === "sse") {
        const o = { type: s.type, url: s.url };
        if (s.headers?.length) {
          o.headers = {};
          s.headers.forEach((h) => { o.headers[h.key] = `\${env:${h.key.toUpperCase().replace(/[^A-Z0-9]/g, "_")}}`; });
        }
        map[s.name] = o;
      } else {
        const o = { type: "stdio", command: s.command, args: splitArgs(s.args) };
        if (s.env?.length) {
          o.env = {};
          s.env.forEach((e) => { o.env[e.key] = e.savedHint ? `\${env:${e.key}}` : e.value; });
        }
        map[s.name] = o;
      }
    });
    return JSON.stringify({ mcpServers: map }, null, 2);
  }

  // ── Controller State ───────────────────────────────────────────────────────
  const REVIEW_STATES = [
    { id: "empty", zh: "01 · 空列表页", en: "01 · Empty list" },
    { id: "list", zh: "02 · 列表页（混合状态）", en: "02 · Populated list" },
    { id: "new-stdio", zh: "03 · 新建页面（stdio 表单）", en: "03 · New page (stdio)" },
    { id: "new-http", zh: "04 · 新建页面（HTTP + 请求头展开）", en: "04 · New page (HTTP + headers)" },
    { id: "new-sse", zh: "04b · 新建页面（SSE + 请求头展开）", en: "04b · New page (SSE + headers)" },
    { id: "new-json", zh: "05 · 新建页面（JSON 模式）", en: "05 · New page (JSON)" },
    { id: "new-json-multi", zh: "06 · 新建页面（多服务器 JSON）", en: "06 · New page (multi JSON)" },
    { id: "stdio-confirm", zh: "07 · stdio 启动确认弹窗", en: "07 · stdio confirm modal" },
    { id: "detail", zh: "08 · 详情页（2 工具待复核）", en: "08 · Detail (2 tools review)" },
    { id: "detail-error", zh: "09 · 详情页（连接错误）", en: "09 · Detail (error)" },
    { id: "delete-confirm", zh: "10 · 删除确认弹窗", en: "10 · Delete confirm modal" },
  ];

  const st = {
    lang: "zh",
    reviewState: "list",
    view: "list", // "list" | "new" | "detail"
    isEmptyDemo: false,
    search: "",
    moreMenuOpen: false,
    servers: seedServers(),
    // New/Detail page mode & form state
    editMode: "form", // "form" | "json"
    detailId: "mcp_fs",
    logsOpen: false,
    toolsPage: 0,
    logsPage: 0,
    autoSplitHint: false,
    form: {
      name: "",
      type: "stdio",
      timeout: "",
      command: "",
      args: "",
      cwd: "",
      envOpen: false,
      env: [],
      url: "",
      headersOpen: false,
      headers: [],
      headersJson: '{\n  "Authorization": "Bearer your-token"\n}',
    },
    jsonText: SAMPLE_SINGLE_JSON,
    // Centered modal: null | "stdio-confirm" | "delete-confirm"
    modal: null,
    pendingSave: null,
  };

  const t = (key, ...args) => {
    const dict = I18N[st.lang] || I18N.zh;
    const v = dict[key];
    return typeof v === "function" ? v(...args) : (v ?? key);
  };

  function getServers() {
    return st.isEmptyDemo ? [] : st.servers;
  }

  function loadFormFromServer(srv) {
    const hdrObj = {};
    (srv.headers || []).forEach((h) => {
      hdrObj[h.key] = h.savedHint ? t("savedMask", h.savedHint) : h.value;
    });
    st.form = {
      name: srv.name,
      type: srv.type,
      timeout: srv.timeout && srv.timeout !== 120 ? String(srv.timeout) : "",
      command: srv.command || "",
      args: srv.args || "",
      cwd: srv.cwd || "",
      envOpen: Boolean(srv.env && srv.env.length),
      env: (srv.env || []).map((e) => ({ ...e })),
      url: srv.url || "",
      headersOpen: Boolean(srv.headers && srv.headers.length),
      headers: (srv.headers || []).map((h) => ({ ...h })),
      headersJson: Object.keys(hdrObj).length ? JSON.stringify(hdrObj, null, 2) : "",
    };
    st.jsonText = exportSafeJson([srv]);
    st.autoSplitHint = false;
  }

  // ── Chrome & Review Bar Sync ───────────────────────────────────────────────
  function syncSettingsChrome() {
    if (window.PD?.activeSettingsPage !== "ai/mcp") return;
    const isEn = st.lang === "en";
    document.querySelectorAll("#set-nav-list [data-set-page]").forEach((btn) => {
      const key = btn.dataset.setPage;
      const titleEl = btn.querySelector(".list-row-title");
      if (!titleEl) return;
      if (!(key in origNavLabels)) origNavLabels[key] = titleEl.textContent;
      titleEl.textContent = isEn ? (SETTINGS_NAV_EN[key] || origNavLabels[key]) : origNavLabels[key];
      if (key === "ai/mcp") {
        const badge = btn.querySelector(".set-nav-badge");
        if (badge) {
          const attn = getServers().filter((s) => s.enabled && (s.status === "error" || s.status === "review")).length;
          badge.hidden = attn === 0;
          badge.innerHTML = `<span class="dot dot-warn"></span>${isEn ? "Attention" : "需要处理"}`;
        }
      }
    });
    document.querySelectorAll("#set-nav-list [data-set-group]").forEach((grp) => {
      const key = grp.dataset.setGroup;
      const sp = grp.querySelector("span");
      if (!sp) return;
      if (!(key in origGroupLabels)) origGroupLabels[key] = sp.textContent;
      sp.textContent = isEn ? (SETTINGS_GROUP_EN[key] || origGroupLabels[key]) : origGroupLabels[key];
    });
    const crumbG = byId("set-crumb-group");
    const crumbP = byId("set-crumb-page");
    if (crumbG) crumbG.textContent = `${t("group")} ›`;
    if (crumbP) {
      if (st.view === "new") crumbP.textContent = `${t("titleList")} › ${t("titleNew")}`;
      else if (st.view === "detail") {
        const srv = st.servers.find((s) => s.id === st.detailId);
        crumbP.textContent = `${t("titleList")} › ${srv ? srv.name : ""}`;
      } else crumbP.textContent = t("titleList");
    }
    const searchInp = document.querySelector('.module-view[data-module="settings"] .pane-search input');
    if (searchInp) searchInp.placeholder = isEn ? "Search settings…" : "搜索设置项…";
  }

  function ensureReviewBar() {
    let bar = byId("mcp-bar");
    if (!bar) {
      bar = document.createElement("div");
      bar.id = "mcp-bar";
      bar.className = "mcp-bar";
      bar.hidden = true;
      const stage = byId("stage");
      stage?.parentElement?.insertBefore(bar, stage);
    }
    const isEn = st.lang === "en";
    bar.innerHTML = `
      <span class="proto-label">${esc(t("barLabel"))}</span>
      <button class="btn btn-sm" data-mcp-step="-1">‹</button>
      <select id="mcp-state-select" aria-label="MCP state">
        ${REVIEW_STATES.map((r) => `<option value="${r.id}" ${r.id === st.reviewState ? "selected" : ""}>${esc(isEn ? r.en : r.zh)}</option>`).join("")}
      </select>
      <button class="btn btn-sm" data-mcp-step="1">›</button>
      <div class="proto-seg" role="group" aria-label="Language">
        <button class="${st.lang === "zh" ? "active" : ""}" data-mcp-lang="zh">中文</button>
        <button class="${st.lang === "en" ? "active" : ""}" data-mcp-lang="en">English</button>
      </div>
      <span class="mcp-bar-note mono">?module=settings&amp;set=mcp&amp;mcp=${esc(st.reviewState)}${isEn ? "&amp;lang=en" : ""}</span>
    `;
    const sel = byId("mcp-state-select");
    if (sel) sel.onchange = () => applyState(sel.value);
  }

  function syncBarsVisibility() {
    const setMod = document.querySelector('.module-view[data-module="settings"]');
    const chatMod = document.querySelector('.module-view[data-module="chat"]');
    const isFrameless = byId("stage")?.classList.contains("frameless");
    const isMcp = Boolean(setMod?.classList.contains("active")) && window.PD?.activeSettingsPage === "ai/mcp";
    const isChat = Boolean(chatMod?.classList.contains("active"));
    const csBar = byId("cs-bar");
    if (csBar) csBar.hidden = isFrameless || !isChat;
    const mcpBar = byId("mcp-bar");
    if (mcpBar) mcpBar.hidden = isFrameless || !isMcp;
  }

  // ── View 1: List Page (ZCode clean grouped list) ───────────────────────────
  function renderListPage() {
    const all = getServers();
    const q = st.search.trim().toLowerCase();
    const shown = all.filter((s) => {
      if (!q) return true;
      const target = (s.type === "http" || s.type === "sse") ? s.url : `${s.command} ${s.args}`;
      return s.name.toLowerCase().includes(q) || target.toLowerCase().includes(q);
    });

    const cardHtml = all.length === 0
      ? `
        <div class="mcp-card">
          <div class="mcp-empty">
            <div class="mcp-tile">${PLUG_SVG}</div>
            <div class="mcp-empty-text">${esc(t("emptyText"))}</div>
            <button class="btn btn-primary" data-mcp-go-new="form">${esc(t("btnNew"))}</button>
          </div>
        </div>
      `
      : shown.length === 0
        ? `<div class="mcp-card"><div class="mcp-empty"><div class="mcp-empty-text">${esc(t("noMatch"))}</div></div></div>`
        : `
          <div class="mcp-card">
            ${shown.map((s) => {
              const dotClass = !s.enabled ? "idle"
                : s.status === "error" ? "error"
                : s.status === "review" ? "review"
                : s.status === "connecting" ? "connecting"
                : s.status === "running" ? "running" : "idle";
              const target = s.type === "http"
                ? `HTTP · ${s.url}`
                : s.type === "sse"
                  ? `SSE · ${s.url}`
                  : `stdio · ${[s.command, s.args].filter(Boolean).join(" ")}`;
              let subHtml = esc(target);
              let subCls = "mcp-row-sub";
              if (s.enabled && s.status === "error") {
                subCls += " is-error";
                subHtml = esc(st.lang === "en" ? s.shortErrEn : s.shortErrZh);
              } else if (s.enabled && s.status === "connecting") {
                subHtml = `${esc(t("connectingText"))} · ${esc(target)}`;
              } else if (s.enabled && s.status === "review" && s.reviewTools?.length) {
                subHtml = `<span class="mcp-review-text">${esc(t("needReviewRow", s.reviewTools.length))}</span> · ${esc(target)}`;
              }
              return `
                <div class="mcp-row ${s.enabled ? "" : "is-off"}">
                  <div class="mcp-tile">
                    ${PLUG_SVG}
                    <span class="mcp-tile-dot ${dotClass}"></span>
                  </div>
                  <div class="mcp-row-body" data-mcp-open-detail="${esc(s.id)}">
                    <div class="mcp-row-name-line">
                      <span class="mcp-row-name">${esc(s.name)}</span>
                    </div>
                    <div class="${subCls}">${subHtml}</div>
                  </div>
                  <button type="button" class="switch-ui${s.enabled ? " on" : ""}" data-mcp-toggle-srv="${esc(s.id)}" aria-pressed="${s.enabled}"></button>
                </div>
              `;
            }).join("")}
          </div>
        `;

    return `
      <div class="mcp-page">
        <div class="mcp-head">
          <div class="mcp-head-left">
            <h2 class="mcp-title">${esc(t("titleList"))}</h2>
          </div>
        </div>

        <div class="mcp-top-bar">
          <span class="mcp-count-label">MCP <span class="mcp-count-num">${all.length}</span></span>
          <label class="mcp-search">
            ${SEARCH_SVG}
            <input id="mcp-search-inp" value="${esc(st.search)}" placeholder="${esc(t("searchPh"))}" />
          </label>
        </div>

        <div class="mcp-sec-bar">
          <span class="mcp-sec-label">${esc(t("installed"))} <span class="mcp-count-num">${shown.length}</span></span>
          <div class="mcp-sec-actions">
            <div class="mcp-more-wrap">
              <button class="btn-icon" data-mcp-toggle-more="1" title="更多" aria-label="更多">${PD.ico("ellipsis")}</button>
              ${st.moreMenuOpen ? `
                <div class="mcp-more-menu">
                  <button class="pop-opt" data-mcp-go-new="json">${esc(t("moreImport"))}</button>
                  <button class="pop-opt" data-mcp-export-json="1">${esc(t("moreExport"))}</button>
                </div>
              ` : ""}
            </div>
            <button class="btn-icon" data-mcp-refresh="1" title="Refresh">${REFRESH_SVG}</button>
            <button class="btn btn-primary btn-sm" data-mcp-go-new="form">${esc(t("btnNew"))}</button>
          </div>
        </div>

        ${cardHtml}
      </div>
    `;
  }

  // ── Shared Form / JSON Card (used by both New Page and Detail Page) ────────
  function renderConfigCard(isDetail) {
    const f = st.form;
    if (st.editMode === "json") {
      const check = validateJsonConfig(st.jsonText);
      const names = check.entries.map((e) => e.name);
      return `
        <div class="mcp-form-card">
          <div class="mcp-field">
            <label class="mcp-label">${esc(t("fldFullJson"))}</label>
            <textarea id="mcp-json-ta" class="mcp-json-ta tall" spellcheck="false">${esc(st.jsonText)}</textarea>
            <span class="mcp-hint">${esc(t("hintFullJson"))}</span>
            ${check.ok
              ? `<span class="mcp-hint ok">✓ ${esc(t("jsonDetected", names))}</span>`
              : `<span class="mcp-hint bad">${esc(check.error)}</span>`}
          </div>
          <div class="mcp-form-foot">
            <button class="btn btn-ghost" data-mcp-back="1">${esc(t("btnCancel"))}</button>
            <button class="btn btn-primary" data-mcp-save="json" ${check.ok ? "" : "disabled"}>${esc(t("btnSave"))}</button>
          </div>
        </div>
      `;
    }

    const v = validateForm(f);
    const isSse = f.type === "sse";
    const isRemote = f.type === "http" || isSse;

    const envSection = `
      <div class="mcp-disclosure">
        <button type="button" class="mcp-disclosure-btn" data-mcp-toggle-env="1">
          <span>${f.envOpen ? "▾" : "›"}</span>
          <span>${esc(t("optEnv"))}</span>
        </button>
        ${f.envOpen ? `
          <div class="mcp-disclosure-body">
            <div class="mcp-kv-stack">
              ${(f.env || []).map((row, idx) => `
                <div class="mcp-kv-line">
                  <div class="input-box"><input class="mono" value="${esc(row.key)}" placeholder="KEY" data-mcp-env-k="${idx}" /></div>
                  ${(row.savedHint && !row.replacing)
                    ? `<div class="mcp-secret-box">
                        <span class="mono">${esc(t("savedMask", row.savedHint))}</span>
                        <button type="button" class="btn btn-sm btn-ghost" style="height:20px;padding:0 6px" data-mcp-env-replace="${idx}">${esc(t("btnReplace"))}</button>
                      </div>`
                    : `<div class="input-box"><input class="mono" value="${esc(row.value)}" placeholder="value" data-mcp-env-v="${idx}" /></div>`}
                  <button type="button" class="btn-icon" data-mcp-env-del="${idx}" title="Remove">×</button>
                </div>
              `).join("")}
            </div>
            <div class="row-between">
              <button type="button" class="btn btn-sm" data-mcp-env-add="1">${esc(t("btnAddEnv"))}</button>
            </div>
            <span class="mcp-hint">${esc(t("envVaultNote"))}</span>
          </div>
        ` : ""}
      </div>
    `;

    const headersSection = `
      <div class="mcp-disclosure">
        <button type="button" class="mcp-disclosure-btn" data-mcp-toggle-hdrs="1">
          <span>${f.headersOpen ? "▾" : "›"}</span>
          <span>${esc(t("optHdrs"))}</span>
        </button>
        ${f.headersOpen ? `
          <div class="mcp-disclosure-body">
            ${isDetail && f.headers?.some((h) => h.savedHint && !h.replacing) ? `
              <div class="mcp-kv-stack">
                ${f.headers.map((h, idx) => `
                  <div class="mcp-kv-line">
                    <div class="input-box"><input class="mono" value="${esc(h.key)}" readonly /></div>
                    <div class="mcp-secret-box">
                      <span class="mono">${esc(t("savedMask", h.savedHint))}</span>
                      <button type="button" class="btn btn-sm btn-ghost" style="height:20px;padding:0 6px" data-mcp-hdr-replace="${idx}">${esc(t("btnReplace"))}</button>
                    </div>
                    <button type="button" class="btn-icon" data-mcp-hdr-del="${idx}">×</button>
                  </div>
                `).join("")}
              </div>
            ` : `
              <textarea id="mcp-hdrs-ta" class="mcp-json-ta" spellcheck="false" placeholder='{\n  "Authorization": "Bearer your-token"\n}'>${esc(f.headersJson)}</textarea>
            `}
            <span class="mcp-hint">${esc(t("hdrVaultNote"))}</span>
          </div>
        ` : ""}
      </div>
    `;

    return `
      <div class="mcp-form-card">
        <div class="mcp-field mcp-w-name">
          <label class="mcp-label">${esc(t("fldName"))}</label>
          <div class="input-box"><input id="mcp-f-name" value="${esc(f.name)}" placeholder="${esc(t("phName"))}" data-mcp-f="name" /></div>
        </div>

        <div class="mcp-field">
          <label class="mcp-label">${esc(t("fldType"))}</label>
          <select class="mcp-select mcp-w-type" data-mcp-f-type="1">
            <option value="stdio" ${!isRemote ? "selected" : ""}>${esc(t("typeStdio"))}</option>
            <option value="http" ${f.type === "http" ? "selected" : ""}>${esc(t("typeHttp"))}</option>
            <option value="sse" ${isSse ? "selected" : ""}>${esc(t("typeSse"))}</option>
          </select>
          ${isSse ? `<span class="mcp-hint">${esc(t("hintSse"))}</span>` : ""}
        </div>

        <div class="mcp-field">
          <label class="mcp-label">${esc(t("fldTimeout"))}</label>
          <div class="input-box mcp-w-timeout"><input class="mono" value="${esc(f.timeout)}" placeholder="120" data-mcp-f="timeout" /></div>
          <span class="mcp-hint">${esc(t("hintTimeout"))}</span>
        </div>

        ${isRemote ? `
          <div class="mcp-field">
            <label class="mcp-label">URL</label>
            <div class="input-box"><input class="mono" value="${esc(f.url)}" placeholder="${isSse ? "https://mcp.example.com/sse" : "https://mcp.example.com/mcp"}" data-mcp-f="url" /></div>
          </div>
          ${headersSection}
        ` : `
          <div class="mcp-field">
            <label class="mcp-label">${esc(t("fldCmd"))}</label>
            <div class="input-box"><input id="mcp-f-cmd" class="mono" value="${esc(f.command)}" placeholder="${esc(t("phCmd"))}" data-mcp-f="command" /></div>
            ${st.autoSplitHint
              ? `<span class="mcp-hint ok">✓ ${esc(t("autoSplitOk"))}</span>`
              : `<span class="mcp-hint">${esc(t("hintCmdPaste"))}</span>`}
          </div>

          <div class="mcp-field">
            <label class="mcp-label">${esc(t("fldArgs"))}</label>
            <div class="input-box"><input id="mcp-f-args" class="mono" value="${esc(f.args)}" placeholder="${esc(t("phArgs"))}" data-mcp-f="args" /></div>
          </div>
          ${envSection}
        `}

        ${v.err ? `<span class="mcp-hint bad">${esc(v.err)}</span>` : ""}

        <div class="mcp-form-foot">
          <button class="btn btn-ghost" data-mcp-back="1">${esc(t("btnCancel"))}</button>
          <button class="btn btn-primary" data-mcp-save="form" ${v.valid ? "" : "disabled"}>${esc(t("btnSave"))}</button>
        </div>
      </div>
    `;
  }

  // ── View 2: In-place New Page ──────────────────────────────────────────────
  function renderNewPage() {
    return `
      <div class="mcp-page">
        <div class="mcp-head">
          <div class="mcp-head-left">
            <button type="button" class="mcp-back-btn" data-mcp-back="1">${esc(t("backToList"))}</button>
            <h2 class="mcp-title">${esc(t("titleNew"))}</h2>
            <p class="mcp-subtitle">${esc(t("subNew"))}</p>
          </div>
          <div class="mcp-head-right">
            <div class="seg">
              <button type="button" class="${st.editMode === "form" ? "active" : ""}" data-mcp-edit-mode="form">${esc(t("tabForm"))}</button>
              <button type="button" class="${st.editMode === "json" ? "active" : ""}" data-mcp-edit-mode="json">${esc(t("tabJson"))}</button>
            </div>
          </div>
        </div>
        ${renderConfigCard(false)}
      </div>
    `;
  }

  // ── View 3: In-place Detail / Edit Page ────────────────────────────────────
  function renderDetailPage() {
    const srv = st.servers.find((s) => s.id === st.detailId) || st.servers[0];
    if (!srv) return renderListPage();

    const statusBadge = !srv.enabled
      ? `<span class="tag">${esc(t("stDisabled"))}</span>`
      : srv.status === "error"
        ? `<span class="tag tag-bad">${esc(t("stError"))}</span>`
        : srv.status === "review" && srv.reviewTools?.length
          ? `<span class="tag tag-warn">${esc(t("stReview", srv.reviewTools.length))}</span>`
          : `<span class="tag tag-ok">${esc(t("stRunning"))}</span>`;

    const fullErr = st.lang === "en" ? srv.fullErrEn : srv.fullErrZh;
    const tools = srv.tools || [];
    const enabledCount = tools.filter((x) => x.enabled).length;
    const reviewNames = srv.reviewTools || [];
    const logs = srv.logs || [];
    st.toolsPage = Math.min(st.toolsPage, Math.max(0, Math.ceil(tools.length / 50) - 1));
    st.logsPage = Math.min(st.logsPage, Math.max(0, Math.ceil(logs.length / 100) - 1));
    const pageTools = tools.slice(st.toolsPage * 50, (st.toolsPage + 1) * 50);
    const pageLogs = logs.slice(st.logsPage * 100, (st.logsPage + 1) * 100);

    return `
      <div class="mcp-page">
        <div class="mcp-head">
          <div class="mcp-head-left">
            <button type="button" class="mcp-back-btn" data-mcp-back="1">${esc(t("backToList"))}</button>
            <div class="mcp-title-row">
              <h2 class="mcp-title">${esc(srv.name)}</h2>
              ${statusBadge}
            </div>
            <p class="mcp-subtitle">${esc(t("subDetail"))}</p>
          </div>
          <div class="mcp-head-right">
            <div class="seg">
              <button type="button" class="${st.editMode === "form" ? "active" : ""}" data-mcp-edit-mode="form">${esc(t("tabForm"))}</button>
              <button type="button" class="${st.editMode === "json" ? "active" : ""}" data-mcp-edit-mode="json">${esc(t("tabJson"))}</button>
            </div>
            <button type="button" class="switch-ui${srv.enabled ? " on" : ""}" data-mcp-toggle-srv="${esc(srv.id)}" aria-pressed="${srv.enabled}"></button>
          </div>
        </div>

        ${srv.status === "error" && fullErr ? `
          <div class="mcp-err-card">
            <div class="flex-1" style="min-width:0">
              <div class="mcp-err-title">${esc(t("errCardTitle"))}</div>
              <div class="mcp-err-msg">${esc(fullErr)}</div>
            </div>
            <button class="btn btn-sm btn-primary" data-mcp-retry="${esc(srv.id)}">${esc(t("btnRetry"))}</button>
          </div>
        ` : ""}

        ${renderConfigCard(true)}

        <div class="mcp-card">
          <div class="mcp-card-head">
            <span class="mcp-card-title">${esc(t("toolsTitle"))} <span class="mcp-count-num">${tools.length ? `${enabledCount} / ${tools.length}` : "0"}</span></span>
          </div>
          ${reviewNames.length ? `
            <div class="mcp-review-banner">
              <div class="mcp-review-banner-text">
                <b>${esc(t("reviewBannerTitle", reviewNames.length))}</b>
                <span class="mono">${esc(reviewNames.join(", "))}</span>
                <span class="text-muted"> — ${esc(t("reviewBannerHint"))}</span>
              </div>
              <button class="btn btn-sm btn-warning" data-mcp-approve-review="${esc(srv.id)}">${esc(t("btnApprove"))}</button>
            </div>
          ` : ""}
          ${tools.length === 0
            ? `<div class="mcp-empty" style="padding:24px"><div class="mcp-empty-text">${esc(t("toolsEmpty"))}</div></div>`
            : pageTools.map((tl) => `
                <div class="mcp-tool-row ${tl.enabled ? "" : "is-off"}">
                  <div class="col-stack-sm flex-1" style="gap:3px;min-width:0">
                    <div class="row-wrap">
                      <span class="mono fs-xs fw-600 text-ink1">${esc(tl.name)}</span>
                      <span class="tag ${tl.ro ? "tag-ok" : "tag-warn"}">${esc(tl.ro ? t("tagRo") : t("tagWrite"))}</span>
                      ${tl.pending ? `<span class="tag tag-warn">${esc(t("tagPending"))}</span>` : ""}
                    </div>
                    <span class="fs-xs text-muted truncate">${esc(st.lang === "en" ? tl.descEn : tl.descZh)}</span>
                  </div>
                  <button type="button" class="switch-ui${tl.enabled ? " on" : ""}" data-mcp-tool-toggle="${esc(srv.id)}:${esc(tl.name)}" aria-pressed="${tl.enabled}"></button>
                </div>
              `).join("")}
          ${window.PD.ui.pageBar(tools.length, st.toolsPage, 50, "mcp-tools", false, st.lang === "en")}
        </div>

        <div class="mcp-card">
          <button type="button" class="mcp-logs-toggle" data-mcp-toggle-logs="1">
            <span class="row-center" style="gap:6px">
              <span>${st.logsOpen ? "▾" : "›"}</span>
              <span>${esc(t("logsTitle"))}</span>
            </span>
            <span class="fs-xs text-muted">${esc(t("logsSummary", logs.length))}</span>
          </button>
          ${st.logsOpen ? `
            <div class="mcp-logs-body">
              ${logs.length
                ? pageLogs.map((l) => `<div class="mcp-log-line"><span class="mcp-log-ts">${esc(l.ts)}</span><span class="${l.src === "sys" ? "mcp-log-sys" : l.src === "bad" ? "mcp-log-bad" : "mcp-log-err"}">${esc(l.text.split(" ")[0])}</span><span>${esc(l.text.split(" ").slice(1).join(" "))}</span></div>`).join("")
                : `<span class="text-muted">${esc(t("logsEmpty"))}</span>`}
            </div>
            ${window.PD.ui.pageBar(logs.length, st.logsPage, 100, "mcp-logs", true, st.lang === "en")}
          ` : ""}
        </div>

        <div class="mcp-danger-foot">
          <button type="button" class="mcp-danger-link" data-mcp-open-delete="${esc(srv.id)}">${esc(t("btnDeleteServer"))}</button>
        </div>
      </div>
    `;
  }

  // ── Centered Modals (stdio launch confirmation & delete confirmation) ──────
  function renderModal() {
    if (st.modal === "stdio-confirm") {
      const f = st.form;
      const argvText = [f.command || "npx", f.args || ""].filter(Boolean).join(" ");
      const envKeys = (f.env || []).map((e) => e.key).filter(Boolean);
      return `
        <div class="dialog-scrim" data-mcp-modal-scrim="1">
          <div class="dialog-box sm warn" role="dialog" aria-modal="true" style="width:460px">
            <div class="dialog-head">
              <span class="dialog-title"><span class="dot dot-warn"></span>${esc(t("stdioModalTitle"))}</span>
              <button class="btn-icon" data-mcp-close-modal="1">×</button>
            </div>
            <div class="dialog-body">
              <p class="fs-xs text-ink2" style="line-height:1.55">${esc(t("stdioModalDesc"))}</p>
              <div class="mcp-cmd-audit">
                <div class="mcp-cmd-audit-row">
                  <span class="mcp-cmd-audit-k">${esc(t("auditArgv"))}</span>
                  <span class="mcp-cmd-audit-v">${esc(argvText)}</span>
                </div>
                <div class="mcp-cmd-audit-row">
                  <span class="mcp-cmd-audit-k">${esc(t("auditCwd"))}</span>
                  <span class="mcp-cmd-audit-v">${esc(f.cwd || t("auditCwdDefault"))}</span>
                </div>
                <div class="mcp-cmd-audit-row">
                  <span class="mcp-cmd-audit-k">${esc(t("auditEnv"))}</span>
                  <span class="mcp-cmd-audit-v">${esc(envKeys.length ? envKeys.join(", ") : t("auditNone"))}</span>
                </div>
              </div>
            </div>
            <div class="dialog-foot">
              <button class="btn btn-ghost" data-mcp-close-modal="1">${esc(t("btnCancel"))}</button>
              <button class="btn btn-primary" data-mcp-confirm-stdio="1">${esc(t("btnAllowSave"))}</button>
            </div>
          </div>
        </div>
      `;
    }
    if (st.modal === "delete-confirm") {
      const srv = st.servers.find((s) => s.id === st.detailId);
      const name = srv ? srv.name : "filesystem";
      return `
        <div class="dialog-scrim" data-mcp-modal-scrim="1">
          <div class="dialog-box sm danger" role="dialog" aria-modal="true" style="width:430px">
            <div class="dialog-head">
              <span class="dialog-title"><span class="dot dot-bad"></span>${esc(t("delModalTitle"))}</span>
              <button class="btn-icon" data-mcp-close-modal="1">×</button>
            </div>
            <div class="dialog-body">
              <p class="fs-xs text-ink2" style="line-height:1.55">${esc(t("delModalDesc", name))}</p>
            </div>
            <div class="dialog-foot">
              <button class="btn btn-ghost" data-mcp-close-modal="1">${esc(t("btnCancel"))}</button>
              <button class="btn btn-danger" data-mcp-confirm-delete="1">${esc(t("btnDelete"))}</button>
            </div>
          </div>
        </div>
      `;
    }
    return "";
  }

  // ── Page Render Entry ──────────────────────────────────────────────────────
  function renderPageHtml() {
    if (st.view === "new") return renderNewPage();
    if (st.view === "detail") return renderDetailPage();
    return renderListPage();
  }

  function renderAll() {
    const dyn = byId("set-page-dynamic");
    if (dyn && !dyn.hidden && window.PD?.activeSettingsPage === "ai/mcp") {
      dyn.innerHTML = renderPageHtml();
    }
    const dialogRoot = byId("dialog-root");
    if (dialogRoot) {
      if (st.modal) dialogRoot.innerHTML = renderModal();
      else if (dialogRoot.querySelector("[data-mcp-modal-scrim]")) dialogRoot.innerHTML = "";
    }
    ensureReviewBar();
    syncSettingsChrome();
    syncBarsVisibility();
  }

  // ── Deep-Link Presets (10 required states) ─────────────────────────────────
  function applyState(stateId) {
    st.reviewState = stateId;
    st.isEmptyDemo = false;
    st.search = "";
    st.moreMenuOpen = false;
    st.modal = null;
    st.logsOpen = false;
    st.toolsPage = 0;
    st.logsPage = 0;
    st.autoSplitHint = false;
    st.servers = seedServers();

    switch (stateId) {
      case "empty":
        st.view = "list";
        st.isEmptyDemo = true;
        break;
      case "list":
        st.view = "list";
        break;
      case "new-stdio":
        st.view = "new";
        st.editMode = "form";
        st.form = {
          name: "memory",
          type: "stdio",
          timeout: "",
          command: "npx",
          args: "-y @modelcontextprotocol/server-memory",
          cwd: "",
          envOpen: false,
          env: [],
          url: "",
          headersOpen: false,
          headers: [],
          headersJson: "",
        };
        break;
      case "new-http":
        st.view = "new";
        st.editMode = "form";
        st.form = {
          name: "context7",
          type: "http",
          timeout: "",
          command: "",
          args: "",
          cwd: "",
          envOpen: false,
          env: [],
          url: "https://mcp.example.com/mcp",
          headersOpen: true,
          headers: [],
          headersJson: '{\n  "Authorization": "Bearer your-token"\n}',
        };
        break;
      case "new-sse":
        st.view = "new";
        st.editMode = "form";
        st.form = {
          name: "legacy-search",
          type: "sse",
          timeout: "",
          command: "",
          args: "",
          cwd: "",
          envOpen: false,
          env: [],
          url: "https://mcp.example.com/sse",
          headersOpen: true,
          headers: [],
          headersJson: '{\n  "Authorization": "Bearer your-token"\n}',
        };
        break;
      case "new-json":
        st.view = "new";
        st.editMode = "json";
        st.jsonText = SAMPLE_SINGLE_JSON;
        break;
      case "new-json-multi":
        st.view = "new";
        st.editMode = "json";
        st.jsonText = SAMPLE_MULTI_JSON;
        break;
      case "stdio-confirm":
        st.view = "new";
        st.editMode = "form";
        st.form = {
          name: "filesystem",
          type: "stdio",
          timeout: "120",
          command: "npx",
          args: "-y @modelcontextprotocol/server-filesystem ~/code",
          cwd: "",
          envOpen: true,
          env: [{ key: "MCP_API_TOKEN", value: "tok-demo", savedHint: "", replacing: false }],
          url: "",
          headersOpen: false,
          headers: [],
          headersJson: "",
        };
        st.modal = "stdio-confirm";
        break;
      case "detail":
        st.view = "detail";
        st.editMode = "form";
        st.detailId = "mcp_fs";
        st.logsOpen = false;
        loadFormFromServer(st.servers.find((s) => s.id === "mcp_fs"));
        break;
      case "detail-error":
        st.view = "detail";
        st.editMode = "form";
        st.detailId = "mcp_pg";
        st.logsOpen = false;
        loadFormFromServer(st.servers.find((s) => s.id === "mcp_pg"));
        break;
      case "delete-confirm":
        st.view = "detail";
        st.editMode = "form";
        st.detailId = "mcp_fs";
        st.logsOpen = false;
        loadFormFromServer(st.servers.find((s) => s.id === "mcp_fs"));
        st.modal = "delete-confirm";
        break;
      default:
        st.reviewState = "list";
        st.view = "list";
        break;
    }
    renderAll();
  }

  // ── Save & Post-Save Connecting → Running Transition ───────────────────────
  function commitSaveFromForm() {
    const f = st.form;
    const isDetail = st.view === "detail";
    const id = isDetail ? st.detailId : `mcp_${Date.now().toString(36)}`;
    const nextSrv = {
      id,
      name: f.name.trim(),
      type: f.type,
      command: f.command.trim(),
      args: f.args.trim(),
      cwd: (f.cwd || "").trim(),
      env: f.env || [],
      url: (f.url || "").trim(),
      headers: f.headers || [],
      headersJson: f.headersJson || "",
      timeout: Number(f.timeout) || 120,
      enabled: true,
      status: "connecting",
      reviewTools: [],
      tools: [],
      logs: [],
    };
    if (isDetail) {
      const idx = st.servers.findIndex((s) => s.id === id);
      if (idx >= 0) st.servers[idx] = { ...st.servers[idx], ...nextSrv };
    } else {
      st.isEmptyDemo = false;
      st.servers.unshift(nextSrv);
    }
    st.modal = null;
    st.view = "list";
    renderAll();
    setTimeout(() => {
      const row = st.servers.find((s) => s.id === id);
      if (row && row.status === "connecting") {
        row.status = "running";
        renderAll();
      }
    }, 900);
  }

  // ── Events ─────────────────────────────────────────────────────────────────
  document.addEventListener("click", (e) => {
    if (st.moreMenuOpen && !e.target.closest(".mcp-more-wrap")) {
      st.moreMenuOpen = false;
      renderAll();
    }
    const el = e.target.closest(
      "[data-mcp-step], [data-mcp-lang], [data-mcp-toggle-more], [data-mcp-go-new], [data-mcp-export-json], " +
      "[data-mcp-refresh], [data-mcp-open-detail], [data-mcp-toggle-srv], [data-mcp-back], [data-mcp-edit-mode], " +
      "[data-mcp-toggle-env], [data-mcp-toggle-hdrs], [data-mcp-env-add], [data-mcp-env-del], [data-mcp-env-replace], " +
      "[data-mcp-hdr-replace], [data-mcp-hdr-del], [data-mcp-save], [data-mcp-close-modal], [data-mcp-modal-scrim], " +
      "[data-mcp-confirm-stdio], [data-mcp-approve-review], [data-mcp-tool-toggle], [data-mcp-toggle-logs], " +
      "[data-mcp-open-delete], [data-mcp-confirm-delete], [data-mcp-retry], [data-mcp-tools-page], [data-mcp-logs-page]"
    );
    if (!el) return;
    if (el.dataset.mcpModalScrim && e.target !== el) return;

    if (el.dataset.mcpToolsPage !== undefined) { st.toolsPage = Number(el.dataset.mcpToolsPage); renderAll(); return; }
    if (el.dataset.mcpLogsPage !== undefined) { st.logsPage = Number(el.dataset.mcpLogsPage); renderAll(); return; }
    if (el.dataset.mcpStep) {
      const idx = REVIEW_STATES.findIndex((r) => r.id === st.reviewState);
      const next = (idx + Number(el.dataset.mcpStep) + REVIEW_STATES.length) % REVIEW_STATES.length;
      applyState(REVIEW_STATES[next].id);
      return;
    }
    if (el.dataset.mcpLang) { st.lang = el.dataset.mcpLang; renderAll(); return; }
    if (el.dataset.mcpToggleMore) { st.moreMenuOpen = !st.moreMenuOpen; renderAll(); return; }
    if (el.dataset.mcpGoNew) {
      st.moreMenuOpen = false;
      st.view = "new";
      st.editMode = el.dataset.mcpGoNew === "json" ? "json" : "form";
      st.autoSplitHint = false;
      st.form = {
        name: "", type: "stdio", timeout: "", command: "", args: "", cwd: "",
        envOpen: false, env: [], url: "", headersOpen: false, headers: [],
        headersJson: '{\n  "Authorization": "Bearer your-token"\n}',
      };
      st.jsonText = SAMPLE_SINGLE_JSON;
      renderAll();
      return;
    }
    if (el.dataset.mcpExportJson) {
      st.moreMenuOpen = false;
      renderAll();
      ov()?.toast(st.lang === "en" ? "Exported mcpServers JSON (placeholders only, no secrets)" : "已导出脱敏 JSON（不含真实密钥）");
      return;
    }
    if (el.dataset.mcpRefresh) {
      renderAll();
      ov()?.toast(st.lang === "en" ? "Refreshed MCP server status" : "已刷新 MCP 服务器状态");
      return;
    }
    if (el.dataset.mcpOpenDetail) {
      const srv = st.servers.find((s) => s.id === el.dataset.mcpOpenDetail);
      if (srv) {
        st.detailId = srv.id;
        st.view = "detail";
        st.editMode = "form";
        st.logsOpen = false;
        st.toolsPage = 0;
        st.logsPage = 0;
        loadFormFromServer(srv);
        renderAll();
      }
      return;
    }
    if (el.dataset.mcpToggleSrv) {
      const srv = st.servers.find((s) => s.id === el.dataset.mcpToggleSrv);
      if (srv) {
        srv.enabled = !srv.enabled;
        if (!srv.enabled) srv.status = "idle";
        else if (srv.status === "idle") srv.status = "running";
        renderAll();
      }
      return;
    }
    if (el.dataset.mcpBack) { st.view = "list"; st.modal = null; renderAll(); return; }
    if (el.dataset.mcpEditMode) { st.editMode = el.dataset.mcpEditMode; renderAll(); return; }
    if (el.dataset.mcpToggleEnv) {
      st.form.envOpen = !st.form.envOpen;
      if (st.form.envOpen && !st.form.env.length) st.form.env.push({ key: "", value: "", savedHint: "", replacing: false });
      renderAll();
      return;
    }
    if (el.dataset.mcpToggleHdrs) { st.form.headersOpen = !st.form.headersOpen; renderAll(); return; }
    if (el.dataset.mcpEnvAdd) { st.form.env.push({ key: "", value: "", savedHint: "", replacing: false }); renderAll(); return; }
    if (el.dataset.mcpEnvDel !== undefined) { st.form.env.splice(Number(el.dataset.mcpEnvDel), 1); renderAll(); return; }
    if (el.dataset.mcpEnvReplace !== undefined) {
      const row = st.form.env[Number(el.dataset.mcpEnvReplace)];
      if (row) { row.replacing = true; row.value = ""; renderAll(); }
      return;
    }
    if (el.dataset.mcpHdrReplace !== undefined) {
      const row = st.form.headers[Number(el.dataset.mcpHdrReplace)];
      if (row) { row.replacing = true; row.value = ""; renderAll(); }
      return;
    }
    if (el.dataset.mcpHdrDel !== undefined) { st.form.headers.splice(Number(el.dataset.mcpHdrDel), 1); renderAll(); return; }
    if (el.dataset.mcpSave) {
      if (el.dataset.mcpSave === "json") {
        const res = validateJsonConfig(st.jsonText);
        if (!res.ok) return;
        const hasStdio = res.entries.some((x) => x.type === "stdio");
        if (hasStdio && res.entries.length === 1) {
          const only = res.entries[0];
          st.form = { ...st.form, ...only };
          st.modal = "stdio-confirm";
          renderAll();
          return;
        }
        st.isEmptyDemo = false;
        res.entries.forEach((entry) => {
          st.servers.unshift({
            id: `mcp_${Date.now().toString(36)}_${entry.name}`,
            ...entry,
            enabled: false,
            status: "idle",
            reviewTools: [],
            tools: [],
            logs: [],
          });
        });
        st.view = "list";
        renderAll();
        ov()?.toast(st.lang === "en" ? `Imported ${res.entries.length} MCP server(s) (disabled)` : `已导入 ${res.entries.length} 个 MCP 服务器（默认停用）`);
        return;
      }
      if (st.form.type === "stdio") {
        st.modal = "stdio-confirm";
        renderAll();
      } else {
        commitSaveFromForm();
      }
      return;
    }
    if (el.dataset.mcpCloseModal || el.dataset.mcpModalScrim) { st.modal = null; renderAll(); return; }
    if (el.dataset.mcpConfirmStdio) { commitSaveFromForm(); return; }
    if (el.dataset.mcpApproveReview) {
      const srv = st.servers.find((s) => s.id === el.dataset.mcpApproveReview);
      if (srv) {
        srv.reviewTools = [];
        srv.status = "running";
        (srv.tools || []).forEach((x) => { x.pending = false; });
        renderAll();
        ov()?.toast(st.lang === "en" ? "Approved tool definitions & updated pins" : "已批准工具变更并更新指纹");
      }
      return;
    }
    if (el.dataset.mcpToolToggle) {
      const [sid, tname] = el.dataset.mcpToolToggle.split(":");
      const srv = st.servers.find((s) => s.id === sid);
      const tl = srv?.tools?.find((x) => x.name === tname);
      if (tl) { tl.enabled = !tl.enabled; renderAll(); }
      return;
    }
    if (el.dataset.mcpToggleLogs) { st.logsOpen = !st.logsOpen; renderAll(); return; }
    if (el.dataset.mcpOpenDelete) { st.modal = "delete-confirm"; renderAll(); return; }
    if (el.dataset.mcpConfirmDelete) {
      st.servers = st.servers.filter((s) => s.id !== st.detailId);
      st.modal = null;
      st.view = "list";
      renderAll();
      ov()?.toast(st.lang === "en" ? "MCP server deleted" : "已删除 MCP 服务器", { tone: "warn" });
      return;
    }
    if (el.dataset.mcpRetry) {
      ov()?.toast(st.lang === "en" ? "Retrying connection…" : "正在重试连接…");
    }
  });

  document.addEventListener("change", (e) => {
    const el = e.target;
    if (el.dataset?.mcpFType) {
      st.form.type = el.value;
      st.autoSplitHint = false;
      renderAll();
    }
  });

  document.addEventListener("input", (e) => {
    const el = e.target;
    if (el.id === "mcp-search-inp") {
      st.search = el.value;
      const pos = el.selectionStart;
      renderAll();
      const inp = byId("mcp-search-inp");
      if (inp) { inp.focus(); inp.setSelectionRange(pos, pos); }
      return;
    }
    if (el.id === "mcp-json-ta") {
      st.jsonText = el.value;
      const pos = el.selectionStart;
      renderAll();
      const ta = byId("mcp-json-ta");
      if (ta) { ta.focus(); ta.setSelectionRange(pos, pos); }
      return;
    }
    if (el.id === "mcp-hdrs-ta") {
      st.form.headersJson = el.value;
      const pos = el.selectionStart;
      renderAll();
      const ta = byId("mcp-hdrs-ta");
      if (ta) { ta.focus(); ta.setSelectionRange(pos, pos); }
      return;
    }
    if (el.dataset?.mcpF) {
      const k = el.dataset.mcpF;
      st.form[k] = el.value;
      // Smart convenience: auto-split full command line pasted into 命令
      if (k === "command" && /\s/.test(el.value.trim())) {
        const parts = splitArgs(el.value);
        if (parts.length > 1) {
          st.form.command = parts[0];
          st.form.args = parts.slice(1).join(" ");
          st.autoSplitHint = true;
          renderAll();
          byId("mcp-f-args")?.focus();
          return;
        }
      }
      if (k === "command") st.autoSplitHint = false;
      const saveBtn = document.querySelector('[data-mcp-save="form"]');
      if (saveBtn) saveBtn.disabled = !validateForm(st.form).valid;
      return;
    }
    if (el.dataset?.mcpEnvK !== undefined) {
      const row = st.form.env[Number(el.dataset.mcpEnvK)];
      if (row) row.key = el.value;
      return;
    }
    if (el.dataset?.mcpEnvV !== undefined) {
      const row = st.form.env[Number(el.dataset.mcpEnvV)];
      if (row) row.value = el.value;
    }
  });

  document.addEventListener("keydown", (e) => {
    if (e.key === "Escape" && st.modal) {
      st.modal = null;
      renderAll();
      e.stopImmediatePropagation();
    }
  }, true);

  // ── Public Bridge for app.js, overlays.js & data-settings.js ───────────────
  window.PD.McpUi = {
    renderPageHtml,
    applyDeepLink(mcpParam, langParam) {
      if (langParam === "en" || langParam === "zh") st.lang = langParam;
      if (mcpParam) {
        applyState(mcpParam);
      } else if (window.PD?.activeSettingsPage === "ai/mcp") {
        renderAll();
      } else {
        syncBarsVisibility();
      }
    },
    onSettingsNavigate() {
      syncBarsVisibility();
      if (window.PD?.activeSettingsPage === "ai/mcp") {
        ensureReviewBar();
        syncSettingsChrome();
      }
    },
    openNew(mode = "form") {
      st.view = "new";
      st.editMode = mode === "json" ? "json" : "form";
      st.modal = null;
      renderAll();
    },
  };
})();
