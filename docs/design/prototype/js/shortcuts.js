/* SpanBay Prototype — Single Shortcut Registry, Platform Formatter, ⌘/ Cheatsheet & Settings Key Recorder */
window.PD = window.PD || {};

(() => {
  const esc = (s) =>
    String(s ?? "")
      .replace(/&/g, "&amp;")
      .replace(/</g, "&lt;")
      .replace(/>/g, "&gt;")
      .replace(/"/g, "&quot;")
      .replace(/'/g, "&#39;");

  const GROUPS = [
    { id: "global", zh: "全局与窗口", en: "Global & Window", scopeZh: "全局", scopeEn: "Global", ctx: "SpanBay" },
    { id: "navigation", zh: "导航与模块", en: "Navigation & Modules", scopeZh: "导航", scopeEn: "Navigation", ctx: "SpanBay" },
    { id: "editing", zh: "通用编辑与执行", en: "Common Edit & Run", scopeZh: "通用", scopeEn: "Common", ctx: "SpanBay" },
    { id: "requests", zh: "请求工作台", en: "Requests Workbench", scopeZh: "请求", scopeEn: "Requests", ctx: "Requests" },
    { id: "chat", zh: "AI 智能体对话", en: "AI Chat Agent", scopeZh: "对话", scopeEn: "Chat", ctx: "Chat" },
    { id: "chat_context", zh: "对话上下文与关卡交互", en: "Chat Context & Gates", scopeZh: "固定", scopeEn: "Fixed", ctx: "ChatContext", readonlyGroup: true },
  ];

  // Canonical single source of truth — matches .overhaul/shortcuts-redesign-spec.md §3.3
  const SPECS = [
    // ── Global & Window ──
    { id: "app.palette", group: "global", scope: "global", mac: "secondary-k", linux: "secondary-k", rebindable: true, zh: "搜索与快速跳转", en: "Quick Jump & Palette", zhDesc: "搜索请求、对话、流程、服务商、设置页与命令（键入 > 仅搜命令）。", enDesc: "Search requests, chats, flows, providers, settings, and commands (type > for commands)." },
    { id: "app.command_palette", group: "global", scope: "global", mac: "secondary-shift-p", linux: "secondary-shift-p", rebindable: true, zh: "打开命令面板", en: "Command Palette", zhDesc: "直接进入命令过滤模式（预填 >），执行任意应用命令与向导。", enDesc: "Open palette pre-filtered to commands (>)." },
    { id: "app.shortcuts", group: "global", scope: "global", mac: "secondary-/", linux: "secondary-/", rebindable: true, zh: "键盘快捷键速查表", en: "Keyboard Shortcuts Cheatsheet", zhDesc: "随时呼出分组速查浮层，实时展示当前平台与已自定义键位。", enDesc: "Toggle grouped cheatsheet reflecting active platform and custom overrides." },
    { id: "app.sidebar", group: "global", scope: "global", mac: "secondary-b", linux: "secondary-b", rebindable: true, zh: "折叠或展开侧栏", en: "Toggle Sidebar", zhDesc: "在完整导航栏与紧凑图标窄轨之间切换，状态跨启动保留。", enDesc: "Collapse or expand the left navigation sidebar." },
    { id: "app.settings", group: "global", scope: "global", mac: "secondary-,", linux: "secondary-,", rebindable: true, zh: "打开或返回设置", en: "Toggle Settings", zhDesc: "进入全局设置；已在设置页时再按返回此前所在模块。", enDesc: "Open Settings, or press again to return to the previous module." },
    { id: "app.diagnostics", group: "global", scope: "global", mac: "secondary-shift-j", linux: "secondary-shift-j", rebindable: true, zh: "诊断与日志抽屉", en: "Diagnostics & Logs Drawer", zhDesc: "开关顶栏右侧的全局诊断、脱敏日志与性能快照抽屉。", enDesc: "Toggle the global Diagnostics & Logs slide-over drawer." },
    { id: "app.zoom_in", group: "global", scope: "global", mac: "secondary-=", linux: "secondary-=", rebindable: true, zh: "放大界面字号", en: "Zoom In", zhDesc: "界面字号与等宽字号同步放大一档。", enDesc: "Increase UI and monospace font scale by one step." },
    { id: "app.zoom_out", group: "global", scope: "global", mac: "secondary--", linux: "secondary--", rebindable: true, zh: "缩小界面字号", en: "Zoom Out", zhDesc: "界面字号与等宽字号同步缩小一档。", enDesc: "Decrease UI and monospace font scale by one step." },
    { id: "app.zoom_reset", group: "global", scope: "global", mac: "secondary-0", linux: "secondary-0", rebindable: true, zh: "重置界面缩放", en: "Reset Zoom", zhDesc: "恢复默认界面与等宽字号。", enDesc: "Restore default UI font scale." },
    { id: "app.hide", group: "global", scope: "global", mac: "cmd-h", linux: "", rebindable: false, macOnly: true, zh: "隐藏窗口（macOS）", en: "Hide Window (macOS)", zhDesc: "隐藏主窗口并保持后台 Mock 与网关监听；Linux 保留 Ctrl+H 给编辑器替换。", enDesc: "Hide window while services keep running (macOS only; Linux preserves Ctrl+H Replace)." },
    { id: "app.quit", group: "global", scope: "global", mac: "secondary-q", linux: "secondary-q", rebindable: false, zh: "退出 SpanBay", en: "Quit SpanBay", zhDesc: "触发统一退出检查，有未保存更改或运行中任务时先确认。", enDesc: "Run unified quit guard before exiting." },
    { id: "app.close_overlay", group: "global", scope: "global", mac: "escape", linux: "escape", rebindable: false, zh: "关闭最上层浮层", en: "Close Top Overlay", zhDesc: "严格按 IME → 补全弹窗 → 弹出层 → 模态 → 卡片 → 设置顺序逐层剥离。", enDesc: "Peel strictly from IME → popup → popover → modal → card → leave Settings." },

    // ── Navigation & Modules (strictly matching sidebar order) ──
    { id: "nav.back", group: "navigation", scope: "global", mac: "cmd-[", linux: "alt-left", rebindable: true, zh: "返回上一模块", en: "Navigate Back", zhDesc: "跨模块交接或跳转后返回来源；macOS 代码编辑器内自动让位于取消缩进。", enDesc: "Return to previous module; yields to Outdent inside macOS code editors." },
    { id: "nav.forward", group: "navigation", scope: "global", mac: "cmd-]", linux: "alt-right", rebindable: true, zh: "前进到下一模块", en: "Navigate Forward", zhDesc: "在导航历史中前进一步。", enDesc: "Step forward in navigation history." },
    { id: "nav.1", group: "navigation", scope: "global", mac: "secondary-1", linux: "secondary-1", rebindable: true, zh: "切换到「请求」", en: "Switch to Requests", zhDesc: "侧栏第 1 项：HTTP / GraphQL / AI 协议调试工作台。", enDesc: "Sidebar #1: HTTP / GraphQL / AI requests workbench." },
    { id: "nav.2", group: "navigation", scope: "global", mac: "secondary-2", linux: "secondary-2", rebindable: true, zh: "切换到「Mock 服务」", en: "Switch to Mock Servers", zhDesc: "侧栏第 2 项：本地 Mock 监听与回调规则。", enDesc: "Sidebar #2: Local mock servers and routes." },
    { id: "nav.3", group: "navigation", scope: "global", mac: "secondary-3", linux: "secondary-3", rebindable: true, zh: "切换到「流程」", en: "Switch to Flows", zhDesc: "侧栏第 3 项：多步骤请求编排与执行图。", enDesc: "Sidebar #3: Multi-step request chaining flows." },
    { id: "nav.4", group: "navigation", scope: "global", mac: "secondary-4", linux: "secondary-4", rebindable: true, zh: "切换到「历史」", en: "Switch to History", zhDesc: "侧栏第 4 项：已发请求记录与回放。", enDesc: "Sidebar #4: Sent request history." },
    { id: "nav.5", group: "navigation", scope: "global", mac: "secondary-5", linux: "secondary-5", rebindable: true, zh: "切换到「环境」", en: "Switch to Environments", zhDesc: "侧栏第 5 项：环境变量、全局情景与全局变量库。", enDesc: "Sidebar #5: Environments, Global Profiles, and Global Vault." },
    { id: "nav.6", group: "navigation", scope: "global", mac: "secondary-6", linux: "secondary-6", rebindable: true, zh: "切换到「对话」", en: "Switch to AI Chat", zhDesc: "侧栏第 6 项：AI 编码与调试智能体对话。", enDesc: "Sidebar #6: AI coding & debugging agent chat." },
    { id: "nav.7", group: "navigation", scope: "global", mac: "secondary-7", linux: "secondary-7", rebindable: true, zh: "切换到「运行看板」", en: "Switch to Runs", zhDesc: "侧栏第 7 项：全局并发运行监控与执行图（严格对齐侧栏顺序）。", enDesc: "Sidebar #7: Global Runs monitor (aligned with sidebar order)." },
    { id: "nav.8", group: "navigation", scope: "global", mac: "secondary-8", linux: "secondary-8", rebindable: true, zh: "切换到「服务商」", en: "Switch to Providers", zhDesc: "侧栏第 8 项：AI 服务商、密钥探测与定价倍率。", enDesc: "Sidebar #8: AI providers, probing, and pricing." },
    { id: "nav.9", group: "navigation", scope: "global", mac: "secondary-9", linux: "secondary-9", rebindable: true, zh: "切换到「本地网关」", en: "Switch to Local Gateway", zhDesc: "侧栏第 9 项：本地代理入口、客户端令牌与备用链。", enDesc: "Sidebar #9: Local AI gateway, tokens, and fallback routes." },
    { id: "nav.usage", group: "navigation", scope: "global", mac: "", linux: "", rebindable: true, optional: true, zh: "切换到「用量与日志」", en: "Switch to Usage & Logs", zhDesc: "侧栏第 10 项：默认经 ⌘K 跳转（不占 ⌘0 重置缩放与 Ctrl+Shift+U IBus 键），可按需自绑。", enDesc: "Sidebar #10: Unbound by default (preserves ⌘0 Zoom Reset & Linux IBus); bind here if desired." },

    // ── Common Edit & Run Verbs ──
    { id: "edit.new", group: "editing", scope: "global", mac: "secondary-n", linux: "secondary-n", rebindable: true, zh: "新建当前模块对象", en: "New Item (Active Module)", zhDesc: "按模块新建主对象：请求弹窗 / 新对话 / 新 Mock / 新流程 / 新环境 / 新服务商。", enDesc: "Create primary item in current module (request modal, new chat, mock, flow, env, provider)." },
    { id: "edit.save", group: "editing", scope: "global", mac: "secondary-s", linux: "secondary-s", rebindable: true, zh: "保存当前文档", en: "Save Active Document", zhDesc: "跨模块统一保存请求、环境或立即落盘当前配置更改。", enDesc: "Save active request/environment or flush pending config edits." },
    { id: "edit.find", group: "editing", scope: "global", mac: "secondary-f", linux: "secondary-f", rebindable: true, zh: "页内查找 / 聚焦筛选", en: "Find in View / Focus Filter", zhDesc: "聚焦当前模块搜索筛选框；焦点在代码/响应编辑器内时优先打开编辑器查找。", enDesc: "Focus module filter bar, or open in-editor search when a code/response editor is focused." },
    { id: "edit.duplicate", group: "editing", scope: "non_input", mac: "secondary-d", linux: "secondary-d", rebindable: true, zh: "复制选中条目", en: "Duplicate Selected Item", zhDesc: "复制当前选中的请求、Mock 路由、流程或环境（仅非输入焦点生效）。", enDesc: "Duplicate selected request, mock route, flow, or environment (non-input focus)." },
    { id: "edit.rename", group: "editing", scope: "non_input", mac: "f2", linux: "f2", rebindable: true, zh: "重命名选中条目", en: "Rename Selected Item", zhDesc: "就地编辑选中条目标题，避开裸 Enter 与打开/发送的冲突。", enDesc: "Inline rename selected item without colliding with Enter." },
    { id: "run.primary", group: "editing", scope: "req_flows", mac: "secondary-enter", linux: "secondary-enter", rebindable: true, zh: "发送请求 / 运行流程", en: "Send Request / Run Flow", zhDesc: "请求页发送请求、流程页运行流程；Mock 与本地网关启停不绑此键以防误断在线客户端（对话页由 ⌘↵ 引导独立承接）。", enDesc: "Send request (Requests) or run flow (Flows); Mock/Gateway start-stop stays on explicit buttons + ⌘K." },
    { id: "run.stop", group: "editing", scope: "stop_modules", mac: "secondary-.", linux: "secondary-.", rebindable: true, zh: "停止运行中的任务", en: "Stop Active Execution", zhDesc: "无歧义取消在途 HTTP 请求、停止流程运行或中断 AI 生成（保留输入草稿）。", enDesc: "Cancel in-flight request, stop flow, or stop AI generation while preserving draft." },

    // ── Requests Workbench ──
    { id: "req.new_tab", group: "requests", scope: "requests", mac: "secondary-t", linux: "secondary-t", rebindable: true, zh: "新建空白请求标签", en: "New Request Tab", zhDesc: "立即打开一个空白 HTTP GET 标签页（与 ⌘N 新建弹窗分离）。", enDesc: "Open a blank HTTP GET tab immediately." },
    { id: "req.close_tab", group: "requests", scope: "requests", mac: "secondary-w", linux: "secondary-w", rebindable: true, zh: "关闭当前请求标签", en: "Close Request Tab", zhDesc: "关闭当前标签页（含未保存守卫，不关闭应用窗口）。", enDesc: "Close active request tab with unsaved guard." },
    { id: "req.next_tab", group: "requests", scope: "requests_chat", mac: "ctrl-tab", linux: "ctrl-tab", altMac: "cmd-shift-]", altLinux: "ctrl-pagedown", rebindable: true, zh: "下一个标签 / 会话", en: "Next Tab / Session", zhDesc: "在请求工作台切下一标签，在对话模块切下一最近会话（macOS 另支持 ⇧⌘]，Linux 支持 Ctrl+PgDn）。", enDesc: "Next request tab or recent chat session (also ⇧⌘] on macOS / Ctrl+PgDn on Linux)." },
    { id: "req.prev_tab", group: "requests", scope: "requests_chat", mac: "ctrl-shift-tab", linux: "ctrl-shift-tab", altMac: "cmd-shift-[", altLinux: "ctrl-pageup", rebindable: true, zh: "上一个标签 / 会话", en: "Previous Tab / Session", zhDesc: "切回上一请求标签或最近会话（macOS 另支持 ⇧⌘[，Linux 支持 Ctrl+PgUp）。", enDesc: "Previous request tab or recent chat session (also ⇧⌘[ on macOS / Ctrl+PgUp on Linux)." },
    { id: "req.focus_url", group: "requests", scope: "requests", mac: "secondary-l", linux: "secondary-l", rebindable: true, zh: "聚焦 URL 地址栏", en: "Focus URL Bar", zhDesc: "光标直达并全选当前请求 URL 输入框。", enDesc: "Focus and select the request URL bar." },
    { id: "req.console", group: "requests", scope: "requests", mac: "secondary-j", linux: "secondary-j", rebindable: true, zh: "切换请求底部控制台", en: "Toggle Requests Console", zhDesc: "展开或收起请求页底部的 HTTP 与脚本日志控制台（不再与顶栏诊断抽屉混淆）。", enDesc: "Toggle bottom execution & script console drawer in Requests." },
    { id: "req.copy_curl", group: "requests", scope: "requests", mac: "secondary-shift-c", linux: "secondary-shift-c", rebindable: true, zh: "复制为脱敏 cURL", en: "Copy Request as cURL", zhDesc: "复制已脱敏的 cURL 命令到剪贴板，并在 toast 附代码片段入口。", enDesc: "Copy redacted cURL command to clipboard." },
    { id: "req.save_as", group: "requests", scope: "requests", mac: "secondary-shift-s", linux: "secondary-shift-s", rebindable: true, zh: "请求另存为…", en: "Save Request As…", zhDesc: "将当前请求或草稿另存到指定集合。", enDesc: "Save active request or draft into a collection." },

    // ── AI Chat Agent ──
    { id: "chat.focus_composer", group: "chat", scope: "chat", mac: "secondary-l", linux: "secondary-l", rebindable: true, zh: "聚焦对话输入框", en: "Focus Chat Composer", zhDesc: "从线程、审批卡或审查面板快速回到对话输入框（与请求页 ⌘L 同构）。", enDesc: "Return focus to the chat composer (mirrors ⌘L in Requests)." },
    { id: "chat.steer_or_send", group: "chat", scope: "chat", mac: "secondary-enter", linux: "secondary-enter", rebindable: false, zh: "运行中插队引导 / 发送", en: "Steer Active Run / Send", zhDesc: "运行中在当前工具结束后插队引导，空闲时发送（仅 ChatComposer 作用域，不再被请求发送吞噬）。", enDesc: "Steer running agent after current tool, or send when idle." },
    { id: "chat.stop_and_send", group: "chat", scope: "chat", mac: "secondary-shift-enter", linux: "secondary-shift-enter", rebindable: true, zh: "停止并立即发送", en: "Stop & Send Immediately", zhDesc: "运行中先停止当前回合，立即发出输入框内容。", enDesc: "Stop active turn and send composer input immediately." },
    { id: "chat.cycle_mode", group: "chat", scope: "chat", mac: "secondary-shift-o", linux: "secondary-shift-o", rebindable: true, zh: "轮换执行与权限模式", en: "Cycle Execution Mode", zhDesc: "在「自动批准只读 → 每次询问 → 计划」之间切换（跳过需危险确认的完全权限）。", enDesc: "Cycle Auto-approve read-only → Ask every time → Plan (skips Full Access)." },
    { id: "chat.toggle_review", group: "chat", scope: "chat", mac: "secondary-shift-d", linux: "secondary-shift-d", rebindable: true, zh: "开关代码改动审查面板", en: "Toggle Review Panel", zhDesc: "展开或收起对话右侧的净改动 / 单次编辑审查面板。", enDesc: "Show or hide the right-side code review & diff panel." },
    { id: "chat.workflow_modal", group: "chat", scope: "chat", mac: "secondary-shift-a", linux: "secondary-shift-a", rebindable: true, zh: "打开对话工作流模态", en: "Toggle Chat Workflow Modal", zhDesc: "在当前对话上弹出 90% 视口工作流执行图、时间轴与改动视图。", enDesc: "Toggle the 90% viewport workflow monitor modal for current chat." },
    { id: "chat.cycle_density", group: "chat", scope: "chat", mac: "ctrl-o", linux: "ctrl-o", rebindable: true, zh: "切换过程详略档位", en: "Cycle Transcript Density", zhDesc: "在紧凑、常规、详细三档过程视图间循环（全平台统一 Ctrl+O）。", enDesc: "Cycle Compact → Normal → Verbose transcript detail." },

    // ── Read-only contextual keys (shown in ⌘/ cheatsheet only) ──
    { id: "ctx.composer_send", group: "chat_context", scope: "chat_ctx", mac: "enter", linux: "enter", rebindable: false, cheatsheetOnly: true, zh: "发送消息 / 排队 / 修订计划", en: "Send / Queue / Revise Plan", zhDesc: "空闲发送，运行中排队；IME 组合态优先上屏。", enDesc: "Send when idle, queue while running; IME composition always wins." },
    { id: "ctx.composer_newline", group: "chat_context", scope: "chat_ctx", mac: "shift-enter", linux: "shift-enter", rebindable: false, cheatsheetOnly: true, zh: "输入框内换行", en: "Insert Newline", zhDesc: "在对话输入框插入换行符。", enDesc: "Insert a newline inside the chat composer." },
    { id: "ctx.composer_popup", group: "chat_context", scope: "chat_ctx", mac: "tab", linux: "tab", rebindable: false, cheatsheetOnly: true, zh: "/ 与 @ 补全弹窗：补全或钻入文件夹", en: "/ & @ Popup: Complete / Drill Folder", zhDesc: "配合 ↑↓ / ⌃N ⌃P 选行、↵ 执行或插芯片、⌫ 退回分类、Esc 关闭。", enDesc: "With ↑↓ / Ctrl+N P move, Enter confirm, Backspace parent, Esc close." },
    { id: "ctx.approval_allow", group: "chat_context", scope: "chat_ctx", mac: "enter", linux: "enter", rebindable: false, cheatsheetOnly: true, zh: "审批卡：允许一次（⇧↵ 选允许范围）", en: "Approval Card: Allow Once (⇧↵ Scope)", zhDesc: "焦点在审批卡上时优先触发。", enDesc: "Applies when approval card holds focus." },
    { id: "ctx.approval_feedback", group: "chat_context", scope: "chat_ctx", mac: "tab", linux: "tab", rebindable: false, cheatsheetOnly: true, zh: "审批卡：展开拒绝反馈输入框", en: "Approval Card: Open Deny Feedback", zhDesc: "ChatApprovalCard 作用域优先于全局焦点移动；Esc 先收起理由框再直接拒绝。", enDesc: "Takes precedence over Root Tab; Esc closes box then denies." },
    { id: "ctx.gate_options", group: "chat_context", scope: "chat_ctx", mac: "1", linux: "1", displayOverride: "1–9", rebindable: false, cheatsheetOnly: true, zh: "提问卡：数字键快速勾选选项", en: "Question Card: Toggle Options 1–9", zhDesc: "仅提问卡非输入聚焦时有效，↵ 提交回答，Esc 跳过。", enDesc: "Active only on focused question gate; Enter submits, Esc skips." },
  ];

  const byId = (id) => document.getElementById(id);
  const specMap = new Map(SPECS.map((s) => [s.id, s]));
  const overrides = {}; // id -> canonical keystroke string ("" means explicitly unbound for optional)
  let recordingId = null;
  let recorderDraft = "";
  let recorderErr = null; // { level: "bad" | "warn", msg: string }
  let cheatsheetQuery = "";
  let settingsQuery = "";

  const getLang = () => (window.PD?.CS?.lang === "en" ? "en" : "zh");
  const getPlatform = () => (byId("app-window")?.dataset.platform || "macos");
  const getModule = () => document.querySelector(".module-view.active")?.dataset.module || "requests";

  function canonicalDefault(spec, platform) {
    return platform === "macos" ? spec.mac : spec.linux;
  }

  function effectiveKey(spec, platform = getPlatform()) {
    if (Object.prototype.hasOwnProperty.call(overrides, spec.id)) {
      return overrides[spec.id];
    }
    return canonicalDefault(spec, platform);
  }

  // Platform-accurate key formatter (Apple HIG ⌃⌥⇧⌘ vs Linux Ctrl+Alt+Shift+Super)
  function formatKey(raw, platform = getPlatform()) {
    if (!raw) return getLang() === "en" ? "Unassigned" : "未绑定";
    const isMac = platform === "macos";
    const parts = raw.toLowerCase().split("-").filter(Boolean);
    let ctrl = false, alt = false, shift = false, cmd = false, key = "";
    // handle trailing '-' as minus key (e.g. "secondary--")
    if (raw.endsWith("--")) {
      key = "-";
      parts.pop();
    }
    for (const tok of parts) {
      if (tok === "secondary") { if (isMac) cmd = true; else ctrl = true; }
      else if (tok === "cmd" || tok === "super" || tok === "win") cmd = true;
      else if (tok === "ctrl" || tok === "control") ctrl = true;
      else if (tok === "alt" || tok === "opt" || tok === "option") alt = true;
      else if (tok === "shift") shift = true;
      else key = tok;
    }
    if (!key && raw.endsWith("-")) key = "-";

    const keyLabel = (k) => {
      const macMap = {
        enter: "↵", return: "↵", escape: "Esc", esc: "Esc", backspace: "⌫", delete: "⌦",
        tab: "⇥", space: "Space", up: "↑", down: "↓", left: "←", right: "→",
        pageup: "⇞", pagedown: "⇟", "=": "+",
      };
      const linMap = {
        enter: "Enter", return: "Enter", escape: "Esc", esc: "Esc", backspace: "Backspace",
        delete: "Delete", tab: "Tab", space: "Space", up: "Up", down: "Down",
        left: "Left", right: "Right", pageup: "PgUp", pagedown: "PgDn", "=": "+",
      };
      const m = isMac ? macMap : linMap;
      if (m[k]) return m[k];
      if (/^f\d+$/.test(k)) return k.toUpperCase();
      return k.length === 1 ? k.toUpperCase() : k;
    };

    if (isMac) {
      // Apple HIG order: ⌃ ⌥ ⇧ ⌘
      return `${ctrl ? "⌃" : ""}${alt ? "⌥" : ""}${shift ? "⇧" : ""}${cmd ? "⌘" : ""}${keyLabel(key)}`;
    }
    const out = [];
    if (ctrl) out.push("Ctrl");
    if (alt) out.push("Alt");
    if (shift) out.push("Shift");
    if (cmd) out.push(platform === "windows" ? "Win" : "Super");
    out.push(keyLabel(key));
    return out.join("+");
  }

  function displayKey(id, platform = getPlatform()) {
    const spec = specMap.get(id);
    if (!spec) return "";
    if (spec.displayOverride) return spec.displayOverride;
    const raw = effectiveKey(spec, platform);
    return raw ? formatKey(raw, platform) : (getLang() === "en" ? "Unassigned" : "未绑定");
  }

  // OS-reserved denylist matching spec §6
  function checkOsReserved(canonical, platform = getPlatform()) {
    if (!canonical) return null;
    const isMac = platform === "macos";
    const isEn = getLang() === "en";
    const hasMod = /(secondary|cmd|ctrl|alt|super|win)-/.test(canonical);
    const isFKey = /^f([1-9]|1[0-2])$/.test(canonical);

    if (!hasMod && !isFKey) {
      return {
        level: "bad",
        msg: isEn
          ? "Unmodified or Shift-only printable keys are blocked to protect text typing."
          : "不允许绑定无修饰或仅 Shift 的字符键，以免破坏文本输入。",
      };
    }
    const universal = new Set([
      "secondary-c", "secondary-x", "secondary-v", "secondary-a",
      "secondary-z", "secondary-shift-z", "escape",
    ]);
    if (universal.has(canonical)) {
      return {
        level: "bad",
        msg: isEn
          ? `${formatKey(canonical, platform)} is reserved for standard text editing / Escape.`
          : `${formatKey(canonical, platform)} 属于标准文本编辑/逃生键，禁止覆盖。`,
      };
    }
    if (isMac) {
      const macBlock = new Set([
        "secondary-space", "cmd-space", "secondary-tab", "cmd-tab",
        "secondary-shift-tab", "secondary-alt-escape", "secondary-m",
        "secondary-`", "secondary-shift-3", "secondary-shift-4", "secondary-shift-5",
        "secondary-ctrl-f", "secondary-q", "secondary-h", "cmd-h",
      ]);
      if (macBlock.has(canonical)) {
        return {
          level: "bad",
          msg: isEn
            ? `${formatKey(canonical, platform)} is reserved by macOS (Spotlight / App Switch / System).`
            : `${formatKey(canonical, platform)} 为 macOS 系统保留快捷键（Spotlight / 切换应用 / 窗口管理），不可占用。`,
        };
      }
      if (canonical === "ctrl-space" || /^ctrl-[1-9]$/.test(canonical)) {
        return {
          level: "warn",
          msg: isEn
            ? `${formatKey(canonical, platform)} may conflict with macOS Input Source or Mission Control Spaces.`
            : `${formatKey(canonical, platform)} 可能与 macOS 输入法切换或 Mission Control 桌面切换冲突。`,
        };
      }
    } else {
      const linBlock = new Set([
        "ctrl-alt-delete", "ctrl-alt-backspace", "alt-tab", "alt-shift-tab",
        "alt-f4", "alt-space", "secondary-shift-u", "ctrl-shift-u",
      ]);
      if (canonical.startsWith("super-") || canonical.startsWith("win-") || linBlock.has(canonical)) {
        return {
          level: "bad",
          msg: isEn
            ? `${formatKey(canonical, platform)} is reserved on Linux (WM / Super / IBus Unicode input).`
            : `${formatKey(canonical, platform)} 为 Linux 系统保留键（窗口管理器 / Super / IBus Unicode 输入），禁止占用。`,
        };
      }
      if (canonical.startsWith("ctrl-alt-") || canonical === "ctrl-space") {
        return {
          level: "warn",
          msg: isEn
            ? `${formatKey(canonical, platform)} commonly conflicts with GNOME/KDE WM or Fcitx/IBus.`
            : `${formatKey(canonical, platform)} 常见于 GNOME/KDE 桌面环境或输入法热键，请谨慎使用。`,
        };
      }
    }
    return null;
  }

  function scopesOverlap(a, b) {
    if (a === "global" || b === "global") return true;
    if (a === b) return true;
    const expand = (s) => {
      if (s === "requests_chat") return ["requests", "chat"];
      if (s === "req_flows") return ["requests", "flows"];
      if (s === "stop_modules") return ["requests", "flows", "chat"];
      if (s === "non_input") return ["requests", "mock", "flows", "environments", "chat"];
      return [s];
    };
    const sa = expand(a);
    const sb = expand(b);
    return sa.some((x) => sb.includes(x));
  }

  function normalizeForCompare(canonical, platform) {
    if (!canonical) return "";
    const isMac = platform === "macos";
    return canonical
      .toLowerCase()
      .split("-")
      .map((t) => (t === "secondary" ? (isMac ? "cmd" : "ctrl") : t))
      .join("-");
  }

  function checkScopeConflict(specId, canonical, platform = getPlatform()) {
    if (!canonical) return null;
    const target = specMap.get(specId);
    if (!target) return null;
    const normNew = normalizeForCompare(canonical, platform);
    const isEn = getLang() === "en";
    for (const other of SPECS) {
      if (other.id === specId || other.cheatsheetOnly) continue;
      if (!scopesOverlap(target.scope, other.scope)) continue;
      const otherKey = effectiveKey(other, platform);
      if (otherKey && normalizeForCompare(otherKey, platform) === normNew) {
        return {
          level: "warn",
          conflictId: other.id,
          msg: isEn
            ? `Conflicts with "${other.en}" (${formatKey(canonical, platform)}) in overlapping scope.`
            : `与同作用域命令「${other.zh}」（${formatKey(canonical, platform)}）冲突，请换一个组合键。`,
        };
      }
    }
    return null;
  }

  function captureEventToCanonical(e, platform = getPlatform()) {
    const rawKey = e.key;
    if (["Meta", "Control", "Alt", "Shift", "OS"].includes(rawKey)) return null;
    const isMac = platform === "macos";
    const mods = [];
    const primaryHeld = isMac ? e.metaKey : e.ctrlKey;
    if (primaryHeld) mods.push("secondary");
    if (isMac && e.ctrlKey) mods.push("ctrl");
    if (!isMac && e.metaKey) mods.push("super");
    if (e.altKey) mods.push("alt");
    if (e.shiftKey) mods.push("shift");

    const keyNorm = (() => {
      if (rawKey === " ") return "space";
      if (rawKey === "Enter") return "enter";
      if (rawKey === "Escape") return "escape";
      if (rawKey === "Backspace") return "backspace";
      if (rawKey === "Delete") return "delete";
      if (rawKey === "Tab") return "tab";
      if (rawKey === "ArrowUp") return "up";
      if (rawKey === "ArrowDown") return "down";
      if (rawKey === "ArrowLeft") return "left";
      if (rawKey === "ArrowRight") return "right";
      if (rawKey === "PageUp") return "pageup";
      if (rawKey === "PageDown") return "pagedown";
      if (rawKey === "+") return "=";
      return rawKey.toLowerCase();
    })();
    return mods.length ? `${mods.join("-")}-${keyNorm}` : keyNorm;
  }

  // ── Sync all UI chips, tooltips & palette rows from the single registry ──
  function syncAllHints() {
    const platform = getPlatform();
    const isEn = getLang() === "en";

    document.querySelectorAll("[data-kbd-id]").forEach((el) => {
      const id = el.dataset.kbdId;
      const spec = specMap.get(id);
      if (!spec) return;
      el.textContent = displayKey(id, platform);
    });

    document.querySelectorAll("[data-kbd-title-id]").forEach((el) => {
      const id = el.dataset.kbdTitleId;
      const base = isEn && el.dataset.kbdTitleEn ? el.dataset.kbdTitleEn : (el.dataset.kbdTitleZh || el.dataset.kbdTitleBase || "");
      const key = displayKey(id, platform);
      if (base) el.title = key ? `${base} (${key})` : base;
    });

    // Update Settings › Shortcuts if currently visible
    const scHost = byId("sc-settings-root");
    if (scHost) renderSettingsInto(scHost);

    // Update Cheatsheet overlay if open
    const modal = byId("shortcuts-modal");
    if (modal && !modal.hidden) renderCheatsheet();
  }

  // ── Settings › Shortcuts Page Renderer (Grouped + Key Recorder + Validation) ──
  function renderSettingsHtml() {
    return `<div id="sc-settings-root"></div>`;
  }

  function renderSettingsInto(host) {
    if (!host) return;
    const platform = getPlatform();
    const isEn = getLang() === "en";
    const isMac = platform === "macos";
    const customIds = Object.keys(overrides);
    const q = settingsQuery.trim().toLowerCase();

    const scopeLabel = (spec) => {
      const map = {
        global: isEn ? "Global" : "全局",
        requests: isEn ? "Requests" : "请求",
        chat: isEn ? "Chat" : "对话",
        requests_chat: isEn ? "Requests · Chat" : "请求 · 对话",
        req_flows: isEn ? "Requests · Flows" : "请求 · 流程",
        stop_modules: isEn ? "Req · Flow · Chat" : "请求·流程·对话",
        non_input: isEn ? "Non-input" : "非输入态",
      };
      return map[spec.scope] || (isEn ? "Global" : "全局");
    };

    const toolbar = `
      <div class="sc-toolbar">
        <div class="input-box sunken flex-1" style="max-width:320px">
          <svg class="icon icon-sm" viewBox="0 0 24 24"><circle cx="11" cy="11" r="8"/><line x1="21" y1="21" x2="16.65" y2="16.65"/></svg>
          <input id="sc-set-filter" value="${esc(settingsQuery)}" placeholder="${isEn ? "Filter command, scope, or shortcut…" : "筛选命令、作用域或快捷键…"}" />
        </div>
        <div class="seg" role="group" aria-label="${isEn ? "Preview platform" : "键帽平台预览"}">
          <button type="button" class="${isMac ? "active" : ""}" data-set-platform="macos">macOS ⌘</button>
          <button type="button" class="${!isMac ? "active" : ""}" data-set-platform="linux">Linux Ctrl+</button>
        </div>
        ${customIds.length ? `<span class="tag tag-accent">${isEn ? `${customIds.length} customized` : `已自定义 ${customIds.length} 项`}</span>` : ""}
        <button type="button" class="btn btn-sm btn-ghost" data-action="open-shortcuts">${isEn ? "Cheatsheet" : "速查浮层"} <span class="kbd">${esc(displayKey("app.shortcuts", platform))}</span></button>
        <button type="button" class="btn btn-sm" data-sc-reset-all ${customIds.length ? "" : "disabled"}>${isEn ? "Restore Defaults" : "恢复全部默认"}</button>
      </div>`;

    const sections = [];
    for (const g of GROUPS) {
      if (g.readonlyGroup) continue;
      const items = SPECS.filter((s) => s.group === g.id && !s.cheatsheetOnly).filter((s) => {
        if (!q) return true;
        const disp = displayKey(s.id, platform).toLowerCase();
        return (
          s.zh.toLowerCase().includes(q) ||
          s.en.toLowerCase().includes(q) ||
          s.zhDesc.toLowerCase().includes(q) ||
          s.enDesc.toLowerCase().includes(q) ||
          s.id.toLowerCase().includes(q) ||
          disp.includes(q)
        );
      });
      if (!items.length) continue;

      const rowsHtml = items
        .map((spec) => {
          const isCustom = Object.prototype.hasOwnProperty.call(overrides, spec.id);
          const isRec = recordingId === spec.id;
          const activeRaw = effectiveKey(spec, platform);
          const disp = activeRaw ? formatKey(activeRaw, platform) : (isEn ? "Unassigned" : "未绑定");
          const altRaw = isMac ? spec.altMac : spec.altLinux;
          const altDisp = altRaw ? formatKey(altRaw, platform) : "";
          const title = isEn ? spec.en : spec.zh;
          const desc = isEn ? spec.enDesc : spec.zhDesc;

          let ctl = "";
          if (isRec) {
            const draftDisp = recorderDraft ? formatKey(recorderDraft, platform) : "";
            const sampleConflict = isMac ? "⌘K" : "Ctrl+K";
            const sampleReserved = isMac ? "⌘Space" : "Ctrl+Shift+U";
            ctl = `
              <div class="sc-rec-wrap">
                <div class="sc-recorder" tabindex="0" data-sc-recorder="${esc(spec.id)}">
                  ${draftDisp ? `<span class="kbd sc-kbd-accent">${esc(draftDisp)}</span>` : `<span class="text-accent fw-600">${isEn ? "Press new shortcut… (Esc cancels)" : "请直接按下新组合键…（Esc 取消）"}</span>`}
                </div>
                <button type="button" class="btn btn-sm btn-ghost" data-sc-sim="conflict" title="${isEn ? "Simulate conflict with Quick Jump" : "模拟与「搜索与快速跳转」冲突"}">${isEn ? `Test ${sampleConflict}` : `测冲突 ${sampleConflict}`}</button>
                <button type="button" class="btn btn-sm btn-ghost" data-sc-sim="reserved" title="${isEn ? "Simulate OS-reserved key block" : "模拟系统保留键拦截"}">${isEn ? `Test ${sampleReserved}` : `测系统键 ${sampleReserved}`}</button>
                <button type="button" class="btn btn-sm btn-primary" data-sc-save="${esc(spec.id)}" ${!recorderDraft || recorderErr?.level === "bad" || recorderErr?.conflictId ? "disabled" : ""}>${isEn ? "Save" : "保存"}</button>
                <button type="button" class="btn btn-sm btn-ghost" data-sc-cancel>${isEn ? "Cancel" : "取消"}</button>
              </div>`;
          } else {
            const lockedBadge = !spec.rebindable
              ? `<span class="set-meta-pill">${isEn ? "System" : "固定"}</span>`
              : "";
            const keyCap = spec.rebindable
              ? `<button type="button" class="sc-key-btn${isCustom ? " custom" : ""}${!activeRaw ? " empty" : ""}" data-sc-edit="${esc(spec.id)}" title="${isEn ? "Click to record new shortcut" : "点击录制新快捷键"}"><span class="kbd${isCustom ? " sc-kbd-accent" : ""}">${esc(disp)}</span>${altDisp ? `<span class="text-faint fs-2xs">/ ${esc(altDisp)}</span>` : ""}</button>`
              : `<span class="kbd">${esc(disp)}</span>`;
            ctl = `
              <div class="row-center" style="gap:6px">
                ${keyCap}
                ${lockedBadge}
                ${spec.rebindable ? `<button type="button" class="btn btn-sm btn-ghost" data-sc-edit="${esc(spec.id)}">${isEn ? "Record" : "录制"}</button>` : ""}
                ${isCustom ? `<button type="button" class="btn-icon" data-sc-reset="${esc(spec.id)}" title="${isEn ? "Restore default" : "恢复默认"}">↺</button>` : ""}
              </div>`;
          }

          const errRow = isRec && recorderErr
            ? `<div class="sc-inline-err ${recorderErr.level === "bad" ? "bad" : "warn"}">${recorderErr.level === "bad" ? "◆" : "▲"} ${esc(recorderErr.msg)}</div>`
            : "";

          return `
            <div class="set-row sc-set-row${isRec ? " recording" : ""}" data-sc-row="${esc(spec.id)}">
              <div class="set-row-info">
                <span class="set-row-label">
                  <span>${esc(title)}</span>
                  <span class="sc-scope-pill">${esc(scopeLabel(spec))}</span>
                  ${isCustom ? `<span class="tag tag-accent" style="height:17px;padding:0 5px;font-size:10px">${isEn ? "Custom" : "已自定义"}</span>` : ""}
                </span>
                <span class="set-row-desc">${esc(desc)}</span>
                ${errRow}
              </div>
              <div style="flex:none">${ctl}</div>
            </div>`;
        })
        .join("");

      sections.push(`
        <div class="set-section">
          <div class="set-section-head">
            <span class="set-section-title">${esc(isEn ? g.en : g.zh)} <span class="text-faint fw-400">(${items.length})</span></span>
          </div>
          <div class="set-card">${rowsHtml}</div>
        </div>`);
    }

    const emptyState = !sections.length
      ? `<div class="card-panel" style="align-items:flex-start"><b class="text-ink1">${isEn ? "No matching shortcuts" : "没有匹配的快捷键"}</b><span class="fs-xs text-muted">${isEn ? "Try another keyword or clear the filter." : "请尝试其他关键词或清空筛选条件。"}</span><button type="button" class="btn btn-sm" data-sc-clear-filter>${isEn ? "Clear filter" : "清除筛选"}</button></div>`
      : "";

    const footerNote = `
      <div class="fs-2xs text-muted" style="padding:2px 4px">
        ${isEn
          ? "All shortcuts share one registry: custom bindings immediately update menus, Command Palette, tooltips, and the ⌘/ cheatsheet. Primary modifier saves as secondary- so macOS (⌘) and Linux (Ctrl) stay portable."
          : "所有快捷键共享单一注册表：改绑后菜单栏、命令面板、悬停提示与 ⌘/ 速查表即时同步更新。主修饰键统一按 secondary- 存储，在 macOS（⌘）与 Linux（Ctrl）间本地同步无缝互通。"}
      </div>`;

    host.innerHTML = `${toolbar}<div class="col-stack" style="gap:16px;margin-top:14px">${sections.join("")}${emptyState}${footerNote}</div>`;

    // Keep filter cursor intact or focus recorder
    if (recordingId) {
      host.querySelector(`[data-sc-recorder="${recordingId}"]`)?.focus();
    }
  }

  // ── ⌘/ Cheatsheet Overlay ──
  function renderCheatsheet() {
    const modal = byId("shortcuts-modal");
    if (!modal) return;
    const platform = getPlatform();
    const isMac = platform === "macos";
    const isEn = getLang() === "en";
    const activeMod = getModule();
    const q = cheatsheetQuery.trim().toLowerCase();

    // Prioritize current module's group first
    const orderedGroups = [...GROUPS].sort((a, b) => {
      const score = (g) => {
        if (g.id === activeMod) return 0;
        if (activeMod === "chat" && g.id === "chat_context") return 1;
        if (g.id === "global") return 2;
        if (g.id === "editing") return 3;
        if (g.id === "navigation") return 4;
        return 5;
      };
      return score(a) - score(b);
    });

    const cards = [];
    for (const g of orderedGroups) {
      const items = SPECS.filter((s) => s.group === g.id)
        .filter((s) => !(s.macOnly && !isMac))
        .filter((s) => {
          if (!q) return true;
          const disp = displayKey(s.id, platform).toLowerCase();
          return (
            s.zh.toLowerCase().includes(q) ||
            s.en.toLowerCase().includes(q) ||
            s.zhDesc.toLowerCase().includes(q) ||
            s.enDesc.toLowerCase().includes(q) ||
            s.id.toLowerCase().includes(q) ||
            disp.includes(q)
          );
        });
      if (!items.length) continue;

      const isCurrentMod = g.id === activeMod || (activeMod === "chat" && g.id === "chat_context");
      const rows = items
        .map((s) => {
          const disp = displayKey(s.id, platform);
          const altRaw = isMac ? s.altMac : s.altLinux;
          const altDisp = altRaw ? formatKey(altRaw, platform) : "";
          const isCustom = Object.prototype.hasOwnProperty.call(overrides, s.id);
          return `
            <div class="sc-cs-row">
              <span class="sc-cs-name">${esc(isEn ? s.en : s.zh)}</span>
              <span class="sc-cs-keys">
                <span class="kbd${isCustom ? " sc-kbd-accent" : ""}">${esc(disp)}</span>
                ${altDisp ? `<span class="text-faint fs-2xs">${esc(altDisp)}</span>` : ""}
              </span>
            </div>`;
        })
        .join("");

      cards.push(`
        <section class="sc-group-card${isCurrentMod ? " active-scope" : ""}">
          <div class="sc-group-head">
            <span>${esc(isEn ? g.en : g.zh)}</span>
            ${isCurrentMod ? `<span class="tag tag-accent" style="height:17px;padding:0 5px;font-size:10px">${isEn ? "Current module" : "当前模块"}</span>` : ""}
          </div>
          <div class="sc-group-body">${rows}</div>
        </section>`);
    }

    const bodyHtml = cards.length
      ? `<div class="sc-grid">${cards.join("")}</div>`
      : `<div class="card-panel" style="align-items:center;padding:28px"><span class="text-muted fs-xs">${isEn ? "No matching shortcuts" : "没有找到匹配的快捷键"}</span></div>`;

    const existingInput = byId("sc-cs-search");
    const keepFocus = document.activeElement === existingInput;
    const selStart = existingInput?.selectionStart ?? null;

    modal.innerHTML = `
      <div class="dialog-box sc-overlay-box" role="dialog" aria-modal="true" aria-label="${isEn ? "Keyboard Shortcuts" : "键盘快捷键速查表"}">
        <div class="dialog-head">
          <span class="dialog-title">
            ${isEn ? "Keyboard Shortcuts" : "键盘快捷键速查表"}
            <span class="kbd">${esc(displayKey("app.shortcuts", platform))}</span>
          </span>
          <div class="row-center" style="gap:8px">
            <div class="seg" role="group" aria-label="Platform">
              <button type="button" class="${isMac ? "active" : ""}" data-set-platform="macos">macOS ⌘</button>
              <button type="button" class="${!isMac ? "active" : ""}" data-set-platform="linux">Linux Ctrl+</button>
            </div>
            <div class="seg" role="group" aria-label="Language">
              <button type="button" class="${!isEn ? "active" : ""}" data-cs-lang="zh">中文</button>
              <button type="button" class="${isEn ? "active" : ""}" data-cs-lang="en">EN</button>
            </div>
            <button type="button" class="btn-icon" data-action="close-shortcuts" title="${isEn ? "Close (Esc)" : "关闭 (Esc)"}">×</button>
          </div>
        </div>
        <div class="sc-cs-searchbar">
          <div class="input-box sunken flex-1">
            <svg class="icon icon-sm" viewBox="0 0 24 24"><circle cx="11" cy="11" r="8"/><line x1="21" y1="21" x2="16.65" y2="16.65"/></svg>
            <input id="sc-cs-search" value="${esc(cheatsheetQuery)}" placeholder="${isEn ? "Search commands or keys (e.g. send, review, Ctrl+L)…" : "搜索命令或键位（如 发送、审查、⌘L）…"}" />
            ${cheatsheetQuery ? `<button type="button" class="btn-icon" style="width:20px;height:20px" data-sc-cs-clear>×</button>` : `<span class="kbd">Esc</span>`}
          </div>
        </div>
        <div class="dialog-body sc-cs-body">${bodyHtml}</div>
        <div class="dialog-foot">
          <span class="dialog-foot-note">${isEn ? "Derived live from the unified ShortcutSpec registry · Esc peels one layer at a time" : "由统一 ShortcutSpec 注册表实时派生 · Esc 严格逐层剥离不误伤运行"}</span>
          <button type="button" class="btn btn-sm" data-sc-open-settings>${isEn ? "Customize in Settings…" : "在「设置 › 快捷键」中自定义…"}</button>
          <button type="button" class="btn btn-sm btn-primary" data-action="close-shortcuts">${isEn ? "Done" : "完成"}</button>
        </div>
      </div>`;

    if (keepFocus) {
      const inp = byId("sc-cs-search");
      if (inp) {
        inp.focus();
        if (selStart !== null) inp.setSelectionRange(selStart, selStart);
      }
    }
  }

  function toggleCheatsheet(open) {
    const modal = byId("shortcuts-modal");
    if (!modal) return;
    const show = open ?? modal.hidden;
    modal.hidden = !show;
    if (show) {
      cheatsheetQuery = "";
      renderCheatsheet();
      setTimeout(() => byId("sc-cs-search")?.focus(), 10);
    }
  }

  function isCheatsheetOpen() {
    const modal = byId("shortcuts-modal");
    return Boolean(modal && !modal.hidden);
  }

  function isRecording() {
    return recordingId !== null;
  }

  function applyDraftValidation(specId, canonical) {
    const platform = getPlatform();
    recorderDraft = canonical;
    recorderErr = checkOsReserved(canonical, platform) || checkScopeConflict(specId, canonical, platform);
    renderSettingsInto(byId("sc-settings-root"));
  }

  // ── Event Delegation for Cheatsheet & Settings Key Recorder ──
  document.addEventListener("input", (e) => {
    if (e.target?.id === "sc-cs-search") {
      cheatsheetQuery = e.target.value;
      renderCheatsheet();
    } else if (e.target?.id === "sc-set-filter") {
      settingsQuery = e.target.value;
      const curPos = e.target.selectionStart;
      renderSettingsInto(byId("sc-settings-root"));
      const inp = byId("sc-set-filter");
      if (inp) {
        inp.focus();
        if (curPos !== null) inp.setSelectionRange(curPos, curPos);
      }
    }
  });

  document.addEventListener("click", (e) => {
    const t = e.target.closest("[data-action='open-shortcuts'], [data-action='close-shortcuts'], [data-sc-cs-clear], [data-sc-open-settings], [data-sc-edit], [data-sc-cancel], [data-sc-save], [data-sc-reset], [data-sc-reset-all], [data-sc-sim], [data-sc-clear-filter]");
    if (e.target?.id === "shortcuts-modal") {
      toggleCheatsheet(false);
      return;
    }
    if (!t) return;

    if (t.dataset.action === "open-shortcuts") { toggleCheatsheet(true); return; }
    if (t.dataset.action === "close-shortcuts") { toggleCheatsheet(false); return; }
    if (t.hasAttribute("data-sc-cs-clear")) { cheatsheetQuery = ""; renderCheatsheet(); byId("sc-cs-search")?.focus(); return; }
    if (t.hasAttribute("data-sc-open-settings")) {
      toggleCheatsheet(false);
      document.querySelector('[data-nav-to="settings"]')?.click();
      document.querySelector('[data-set-page="shortcuts"]')?.click();
      return;
    }
    if (t.hasAttribute("data-sc-clear-filter")) {
      settingsQuery = "";
      renderSettingsInto(byId("sc-settings-root"));
      return;
    }
    if (t.dataset.scEdit) {
      recordingId = t.dataset.scEdit;
      recorderDraft = "";
      recorderErr = null;
      renderSettingsInto(byId("sc-settings-root"));
      return;
    }
    if (t.hasAttribute("data-sc-cancel")) {
      recordingId = null;
      recorderDraft = "";
      recorderErr = null;
      renderSettingsInto(byId("sc-settings-root"));
      return;
    }
    if (t.dataset.scSim && recordingId) {
      const platform = getPlatform();
      if (t.dataset.scSim === "conflict") {
        applyDraftValidation(recordingId, recordingId === "app.palette" ? "secondary-b" : "secondary-k");
      } else {
        applyDraftValidation(recordingId, platform === "macos" ? "secondary-space" : "secondary-shift-u");
      }
      return;
    }
    if (t.dataset.scSave) {
      const id = t.dataset.scSave;
      if (!recorderDraft || recorderErr?.level === "bad" || recorderErr?.conflictId) return;
      const spec = specMap.get(id);
      const def = spec ? canonicalDefault(spec, getPlatform()) : "";
      if (recorderDraft === def) delete overrides[id];
      else overrides[id] = recorderDraft;
      recordingId = null;
      recorderDraft = "";
      recorderErr = null;
      syncAllHints();
      const label = spec ? (getLang() === "en" ? spec.en : spec.zh) : id;
      window.SpanBayOverlays?.toast(
        getLang() === "en"
          ? `Updated "${label}" → ${displayKey(id)} (synced to palette, tooltips & cheatsheet)`
          : `已更新「${label}」→ ${displayKey(id)}（命令面板、提示与速查表已同步）`,
        { tone: "ok" }
      );
      return;
    }
    if (t.dataset.scReset) {
      const id = t.dataset.scReset;
      delete overrides[id];
      if (recordingId === id) { recordingId = null; recorderDraft = ""; recorderErr = null; }
      syncAllHints();
      window.SpanBayOverlays?.toast(getLang() === "en" ? "Restored default shortcut" : "已恢复默认快捷键");
      return;
    }
    if (t.hasAttribute("data-sc-reset-all")) {
      Object.keys(overrides).forEach((k) => delete overrides[k]);
      recordingId = null;
      recorderDraft = "";
      recorderErr = null;
      syncAllHints();
      window.SpanBayOverlays?.toast(getLang() === "en" ? "Restored all default shortcuts" : "已恢复全部默认快捷键");
    }
  });

  // Capture real keystrokes while the Key Recorder box is active (capture phase!)
  document.addEventListener(
    "keydown",
    (e) => {
      if (!recordingId) return;
      if (e.isComposing || e.keyCode === 229) return;
      e.preventDefault();
      e.stopImmediatePropagation();
      if (e.key === "Escape") {
        recordingId = null;
        recorderDraft = "";
        recorderErr = null;
        renderSettingsInto(byId("sc-settings-root"));
        return;
      }
      const canonical = captureEventToCanonical(e, getPlatform());
      if (!canonical) return;
      applyDraftValidation(recordingId, canonical);
    },
    true
  );

  window.PD.Shortcuts = {
    GROUPS,
    SPECS,
    overrides,
    formatKey,
    displayKey,
    effectiveKey,
    syncAllHints,
    renderSettingsHtml,
    renderSettingsInto,
    toggleCheatsheet,
    isCheatsheetOpen,
    isRecording,
  };
})();
