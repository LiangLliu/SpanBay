/* SpanBay Prototype — Overlay Templates (Popovers, Dialogs/Wizards, Slide-Over Drawers) */
window.PD = window.PD || {};

window.PD.POPOVER_TEMPLATES = {
  "global-proxy": () => {
    const curProf = window.PD?.envUi?.activeProfileId ?? "corp-vpn";
    const curMode = window.PD?.envUi?.quickProxyMode || "system";
    return `
      <div class="pop-head"><span>全局情景与出站网络</span><button class="text-accent" data-nav-to="environments" data-env-tab="global-profiles">管理情景 ↗</button></div>
      <button class="pop-opt${curProf === "" ? " active" : ""}" data-pick-profile="" data-profile-name="默认" data-profile-color="slate">
        <span class="ec-dot ec-slate"></span>
        <div class="pop-opt-col"><span>默认（无情景）</span><span class="pop-opt-sub">沿用设置 › 网络默认代理与全局变量库</span></div>
        ${curProf === "" ? "<span>✓</span>" : ""}
      </button>
      <button class="pop-opt${curProf === "corp-vpn" ? " active" : ""}" data-pick-profile="corp-vpn" data-profile-name="公司 VPN" data-profile-color="teal">
        <span class="ec-dot ec-teal"></span>
        <div class="pop-opt-col"><span>公司 VPN</span><span class="pop-opt-sub mono">socks5://10.0.0.2:1080 · 2 项变量覆盖</span></div>
        ${curProf === "corp-vpn" ? "<span>✓</span>" : ""}
      </button>
      <button class="pop-opt${curProf === "charles-debug" ? " active" : ""}" data-pick-profile="charles-debug" data-profile-name="Charles 抓包" data-profile-color="amber">
        <span class="ec-dot ec-amber"></span>
        <div class="pop-opt-col"><span>Charles 抓包</span><span class="pop-opt-sub mono">127.0.0.1:8888 · API 忽略 TLS（AI 仍强制）</span></div>
        ${curProf === "charles-debug" ? "<span>✓</span>" : ""}
      </button>
      <div class="pop-sep"></div>
      <button class="pop-opt" data-nav-to="environments" data-env-tab="global-vault"><span>全局变量库（4 项 · 供 {{global.KEY}} 复用）</span><span class="ml-auto text-faint">↗</span></button>
      <button class="pop-opt" data-nav-to="settings" data-set-page="network"><span>网络设置（默认代理 / no_proxy / CA）</span><span class="ml-auto text-faint">↗</span></button>
      <div class="pop-sub-well">
        <div class="row-between"><span class="fs-2xs fw-600 text-muted">快捷默认代理（无情景时生效）</span><span class="tag" style="height:17px">全出站</span></div>
        <div class="seg" style="width:100%">
          <button class="${curMode === "system" ? "active" : ""}" style="flex:1" data-pick-proxy="系统代理" data-proxy-mode="system">跟随系统</button>
          <button class="${curMode === "direct" ? "active" : ""}" style="flex:1" data-pick-proxy="直连" data-proxy-mode="direct">直连</button>
          <button class="${curMode === "custom" ? "active" : ""}" style="flex:1" data-pick-proxy="127.0.0.1:7890" data-proxy-mode="custom">自定义</button>
        </div>
        <div class="row-center" style="gap:6px">
          <div class="input-box sm flex-1"><input id="tb-quick-proxy-inp" value="http://127.0.0.1:7890" placeholder="http://127.0.0.1:7890" /></div>
          <button class="btn btn-sm btn-primary" data-pick-proxy="127.0.0.1:7890" data-proxy-mode="custom">应用</button>
        </div>
        <div class="row-between">
          <span class="fs-2xs text-muted">支持 http / https / socks5</span>
          <button class="btn btn-sm" data-pop-toast="代理连通测试通过 · socks5://10.0.0.2:1080 (38 ms)">测试连通性</button>
        </div>
      </div>`;
  },
  workspace: () => `
    <div class="pop-head"><span>切换工作区</span><span class="tag">本地存储</span></div>
    <button class="pop-opt active" data-pop-toast="当前工作区：Billing platform"><span class="ws-badge" style="width:18px;height:18px;font-size:10px">B</span><div class="pop-opt-col"><span>Billing platform</span><span class="pop-opt-sub">17 个请求 · 3 个环境 · 仅本机</span></div><span>✓</span></button>
    <button class="pop-opt" data-pop-toast="已切换至工作区：Internal Gateway"><span class="ws-badge" style="width:18px;height:18px;font-size:10px;background:var(--accent)">I</span><div class="pop-opt-col"><span>Internal Gateway</span><span class="pop-opt-sub">9 个请求 · 2 个环境 · 文件夹同步</span></div></button>
    <div class="pop-sep"></div>
    <button class="pop-opt" data-modal="new-workspace">+ 新建工作区…</button>
    <button class="pop-opt" data-modal="import-export">导入 / 导出工作区…</button>`,
  running: () => `
    <div class="pop-head"><span>后台工作与需要关注</span><span class="tag">实时</span></div>
    <button class="pop-opt" data-nav-to="chat"><span class="dot dot-warn"></span><div class="pop-opt-col"><span>等待你批准 · cargo clippy</span><span class="pop-opt-sub">对话：429s from the gateway</span></div><span class="tag tag-warn">去处理</span></button>
    <button class="pop-opt" data-nav-to="gateway"><span class="dot dot-live"></span><div class="pop-opt-col"><span>本地网关运行中</span><span class="pop-opt-sub">http://127.0.0.1:4141</span></div><span class="mono">:4141</span></button>
    <button class="pop-opt" data-nav-to="mock"><span class="dot dot-live"></span><div class="pop-opt-col"><span>Mock 服务运行中</span><span class="pop-opt-sub">Billing stub (:4010)、Webhook sink (:4011)</span></div><span class="mono">2</span></button>
    <button class="pop-opt" data-nav-to="providers" data-sub-view="relay"><span class="dot dot-warn"></span><div class="pop-opt-col"><span>需要关注的服务商</span><span class="pop-opt-sub">relay.acme.dev · 2/34 模型测试失败</span></div><span class="mono">1</span></button>
    <div class="pop-sep"></div>
    <button class="pop-opt" data-nav-to="flows"><span class="dot dot-run"></span><div class="pop-opt-col"><span>流程运行中</span><span class="pop-opt-sub">Nightly billing smoke · 第 3 步 / 6</span></div></button>`,
  method: () => ["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS"].map((m) =>
    `<button class="pop-opt" data-pick-method="${m}"><span class="m-${m.toLowerCase()}" style="width:52px">${m}</span><span class="text-muted">${m === "GET" ? "读取资源" : m === "POST" ? "创建/提交" : m === "PUT" ? "全量替换" : m === "PATCH" ? "局部更新" : m === "DELETE" ? "删除资源" : "元信息/预检"}</span></button>`
  ).join(""),
  "env-pick": () => {
    const cur = window.PD?.envUi?.activeEnv || "Staging";
    return `
      <div class="pop-head"><span>当前工作区环境（单源同步）</span><button class="text-accent" data-nav-to="environments">管理 ↗</button></div>
      <button class="pop-opt${cur === "" ? " active" : ""}" data-pick-env="" data-env-color="slate"><span class="dot dot-idle"></span><div class="pop-opt-col"><span>无环境</span><span class="pop-opt-sub">仅使用全局与工作区全局变量</span></div>${cur === "" ? "<span>✓</span>" : ""}</button>
      <button class="pop-opt${cur === "Local" ? " active" : ""}" data-pick-env="Local" data-env-color="slate"><span class="ec-dot ec-slate"></span><div class="pop-opt-col"><span>Local</span><span class="pop-opt-sub">无变量覆盖</span></div>${cur === "Local" ? "<span>✓</span>" : ""}</button>
      <button class="pop-opt${cur === "Staging" ? " active" : ""}" data-pick-env="Staging" data-env-color="green"><span class="ec-dot ec-green"></span><div class="pop-opt-col"><span>Staging</span><span class="pop-opt-sub">10 个变量 · 含 1 项本机覆盖</span></div>${cur === "Staging" ? "<span>✓</span>" : ""}</button>
      <button class="pop-opt${cur === "Production" ? " active" : ""}" data-pick-env="Production" data-env-color="red"><span class="ec-dot ec-red"></span><div class="pop-opt-col"><span>Production</span><span class="pop-opt-sub">环境代理已设 · 发送前确认</span></div><span class="tag tag-warn">确认</span></button>`;
  },
  "flow-env-pick": () => {
    const ui = window.PD?.envUi || { activeEnv: "Staging", flowPinned: false, flowEnv: "Staging" };
    return `
      <div class="pop-head"><span>流程运行环境</span><span class="tag">${ui.flowPinned ? "已固定" : "跟随工作区"}</span></div>
      <button class="pop-opt${!ui.flowPinned ? " active" : ""}" data-pick-flow-env="__follow__"><span class="dot dot-live"></span><div class="pop-opt-col"><span>跟随工作区当前环境（${ui.activeEnv || "无环境"}）</span><span class="pop-opt-sub">工作区切换激活环境时自动同步</span></div>${!ui.flowPinned ? "<span>✓</span>" : ""}</button>
      <button class="pop-opt${ui.flowPinned && ui.flowEnv === "" ? " active" : ""}" data-pick-flow-env=""><span class="dot dot-idle"></span><div class="pop-opt-col"><span>固定为：无环境</span></div></button>
      <div class="pop-sep"></div>
      <button class="pop-opt${ui.flowPinned && ui.flowEnv === "Local" ? " active" : ""}" data-pick-flow-env="Local" data-env-color="slate"><span class="ec-dot ec-slate"></span><span class="flex-1">Local</span>${ui.flowPinned && ui.flowEnv === "Local" ? `<span class="tag tag-accent">已固定</span>` : ""}</button>
      <button class="pop-opt${ui.flowPinned && ui.flowEnv === "Staging" ? " active" : ""}" data-pick-flow-env="Staging" data-env-color="green"><span class="ec-dot ec-green"></span><span class="flex-1">Staging</span>${ui.flowPinned && ui.flowEnv === "Staging" ? `<span class="tag tag-accent">已固定</span>` : ""}</button>
      <button class="pop-opt${ui.flowPinned && ui.flowEnv === "Production" ? " active" : ""}" data-pick-flow-env="Production" data-env-color="red"><span class="ec-dot ec-red"></span><span class="flex-1">Production</span><span class="tag tag-warn">确认</span></button>`;
  },
  "global-ref-pick": () => `
    <div class="pop-head"><span>插入全局变量引用 {{global.KEY}}</span><button class="text-accent" data-nav-to="environments" data-env-tab="global-vault">管理 ↗</button></div>
    <button class="pop-opt" data-insert-global-ref="RELAY_BASE_URL"><div class="pop-opt-col"><span class="mono">{{global.RELAY_BASE_URL}}</span><span class="pop-opt-sub">https://relay.internal.acme.dev（公司 VPN 覆盖）</span></div></button>
    <button class="pop-opt" data-insert-global-ref="RELAY_API_KEY"><div class="pop-opt-col"><span class="mono">{{global.RELAY_API_KEY}}</span><span class="pop-opt-sub">••••••7f3c</span></div><span class="tag tag-warn">机密</span></button>
    <button class="pop-opt" data-insert-global-ref="GITHUB_MCP_TOKEN"><div class="pop-opt-col"><span class="mono">{{global.GITHUB_MCP_TOKEN}}</span><span class="pop-opt-sub">••••••4b9e</span></div><span class="tag tag-warn">机密</span></button>
    <button class="pop-opt" data-insert-global-ref="CORP_TENANT"><div class="pop-opt-col"><span class="mono">{{global.CORP_TENANT}}</span><span class="pop-opt-sub">acme-hq</span></div></button>`,
  "chat-perm": () => `
    <div class="pop-head"><span>此对话权限模式</span><button class="text-accent" data-nav-to="settings" data-set-page="ai/permissions">评估顺序 ↗</button></div>
    <button class="pop-opt" data-pick-perm="每次询问" data-perm-tone=""><span class="dot dot-idle"></span><div class="pop-opt-col"><span>每次询问</span><span class="pop-opt-sub">所有读写与命令工具均先由你批准</span></div></button>
    <button class="pop-opt active" data-pick-perm="自动批准只读" data-perm-tone="ok"><span class="dot dot-ok"></span><div class="pop-opt-col"><span>自动批准只读</span><span class="pop-opt-sub">读文件/搜索自动放行，修改与命令须确认</span></div><span>✓</span></button>
    <button class="pop-opt" data-pick-perm="计划（只读）" data-perm-tone="accent"><span class="dot" style="background:var(--accent)"></span><div class="pop-opt-col"><span>计划</span><span class="pop-opt-sub">仅做只读分析，先产出可编辑方案，待你批准后再动手</span></div></button>
    <div class="pop-sep"></div>
    <button class="pop-opt" data-modal="full-access"><span class="dot dot-warn"></span><div class="pop-opt-col"><span class="text-warn fw-600">完全权限（Full access）…</span><span class="pop-opt-sub">仍保留硬阻止与强制询问</span></div></button>`,
  "chat-model": () => `
    <div class="pop-head"><span>选择模型（服务商/模型）</span><span class="tag">TTFT</span></div>
    <button class="pop-opt active" data-pick-model="DeepSeek/deepseek-v4-pro"><div class="pop-opt-col"><span class="mono">DeepSeek/deepseek-v4-pro</span><span class="pop-opt-sub">128K · 推理 + 工具</span></div><span class="mono text-muted">412ms</span></button>
    <button class="pop-opt" data-pick-model="Anthropic/claude-sonnet-5-5"><div class="pop-opt-col"><span class="mono">Anthropic/claude-sonnet-5-5</span><span class="pop-opt-sub">200K · Messages</span></div><span class="mono text-muted">690ms</span></button>
    <button class="pop-opt" data-pick-model="DeepSeek/deepseek-v4-flash"><div class="pop-opt-col"><span class="mono">DeepSeek/deepseek-v4-flash</span><span class="pop-opt-sub">128K · 快速低价</span></div><span class="mono text-muted">233ms</span></button>
    <button class="pop-opt" data-pick-model="Ollama/qwen3-coder:30b"><div class="pop-opt-col"><span class="mono">Ollama/qwen3-coder:30b</span><span class="pop-opt-sub">本地免费 · 127.0.0.1</span></div><span class="mono text-muted">38ms</span></button>`,
  "chat-ws": () => `
    <div class="pop-head"><span>对话上下文绑定</span></div>
    <div style="padding:6px 8px;font-size:11.5px;color:var(--ink-3);line-height:1.5">已绑定工作区 <b class="text-ink1">Billing platform</b> 与项目文件夹 <code class="text-ink1">~/me/SpanBay</code>。跨工作区读取将触发强制询问。</div>
    <div class="pop-sep"></div>
    <button class="pop-opt" data-pop-toast="已打开项目文件夹选择器（仅桌面端）">更改项目文件夹…</button>
    <button class="pop-opt" data-nav-to="settings" data-set-page="ai/memory">管理已信任目录 ↗</button>`,
  "ai-protocol": () => ["Chat Completions", "OpenAI Responses", "Anthropic Messages", "Gemini", "Embeddings"].map((p) =>
    `<button class="pop-opt" data-pick-ai-proto="${p}"><span>${p}</span></button>`
  ).join(""),
  "var-inspect": () => {
    const ui = window.PD?.envUi || { activeEnv: "Staging", qvTab: "all", qvTenantResolved: false };
    const rows = [
      { key: "base_url", val: "http://127.0.0.1:4010", src: "环境", scope: "env", tone: "tag-accent", editable: true },
      { key: "token", val: "•••••• (0600)", src: "机密", scope: "env", tone: "tag-warn", editable: false },
      { key: "api_version", val: "2026-10-01", src: "环境", scope: "env", tone: "tag-accent", editable: true },
      { key: "trace_header", val: "pd-mac-local", src: "工作区全局", scope: "global", tone: "", editable: true },
      { key: "global.CORP_TENANT", val: "acme-hq", src: "全局情景", scope: "global", tone: "tag-accent", editable: false },
    ].filter((r) => ui.qvTab === "all" || r.scope === ui.qvTab);
    return `
      <div class="pop-head"><span>变量快改（${ui.activeEnv || "无环境"}）</span><button class="text-accent" data-nav-to="environments">管理 ↗</button></div>
      <div class="row-center" style="gap:6px;padding:2px 2px 4px">
        <div class="seg">
          <button class="${ui.qvTab === "all" ? "active" : ""}" data-qv-tab="all">全部</button>
          <button class="${ui.qvTab === "env" ? "active" : ""}" data-qv-tab="env">环境</button>
          <button class="${ui.qvTab === "global" ? "active" : ""}" data-qv-tab="global">全局</button>
        </div>
        <div class="input-box sm sunken flex-1"><input placeholder="搜索变量…" /></div>
      </div>
      ${ui.qvTenantResolved ? "" : `
        <div class="pop-warn-box">
          <span class="fs-2xs fw-600 text-warn">当前请求存在未解析变量</span>
          <div class="row-between" style="gap:6px">
            <span class="tag tag-warn mono">{{tenant_id}}</span>
            <div class="row-center" style="gap:4px">
              <button class="btn btn-sm" style="height:22px" data-qv-define="env">+ 环境</button>
              <button class="btn btn-sm" style="height:22px" data-qv-define="global">+ 全局</button>
            </div>
          </div>
        </div>`}
      <div class="col-stack-sm" style="max-height:210px;overflow-y:auto">
        ${rows.map((r) => `
          <div class="pop-var-row">
            <div class="pop-opt-col"><span class="mono fs-xs fw-600">${r.key}</span><span class="pop-opt-sub mono">${r.val}</span></div>
            <span class="tag ${r.tone}" style="height:18px">${r.src}</span>
            ${r.editable ? `<button class="btn-icon" style="width:22px;height:22px" data-pop-toast="已快速保存变量「${r.key}」" title="就地快速编辑">✎</button>` : ""}
          </div>`).join("")}
      </div>
      <div class="pop-sep"></div>
      <div class="fs-2xs text-warn" style="padding:2px 6px">机密值仅在发送时由核心直接注入，不回显到界面。</div>`;
  },
  "usage-range": () => ["今天", "本月", "上月", "1h", "24h", "7d", "30d", "90d", "全部"].map((r, i) =>
    `<button class="pop-opt${i === 5 ? " active" : ""}" data-pick-range="${r}"><span>${r}</span>${i === 5 ? `<span class="ml-auto">✓</span>` : ""}</button>`
  ).join(""),
  "set-language": () => {
    const cur = window.PD?.generalLang || "system";
    const followLbl = window.PD?.isEnglish?.() ? "Follow system" : "跟随系统";
    const opts = [
      ["system", followLbl],
      ["zh-CN", "中文"],
      ["en", "English"],
    ];
    return opts.map(([id, label]) =>
      `<button type="button" class="pop-opt${cur === id ? " active" : ""}" data-pick-lang="${id}" data-lang-label="${label}"><span>${label}</span>${cur === id ? `<span class="ml-auto">✓</span>` : ""}</button>`
    ).join("");
  },
  "prov-pricing-basis": () => `
    <div class="pop-head"><span>选择目录基准价</span><span class="tag">即时生效</span></div>
    <button class="pop-opt" data-pick-basis="" data-basis-label="跟随官方价"><span>跟随官方价</span></button>
    <button class="pop-opt active" data-pick-basis="openrouter" data-basis-label="OpenRouter"><span class="text-accent fw-600">OpenRouter（推荐）</span><span class="ml-auto">✓</span></button>
    <button class="pop-opt" data-pick-basis="anthropic" data-basis-label="Anthropic"><span>Anthropic (28)</span></button>
    <button class="pop-opt" data-pick-basis="deepseek" data-basis-label="DeepSeek"><span>DeepSeek (12)</span></button>
    <button class="pop-opt" data-pick-basis="openai" data-basis-label="OpenAI"><span>OpenAI (64)</span></button>
    <button class="pop-opt" data-pick-basis="google" data-basis-label="Google"><span>Google (36)</span></button>`,
  "prov-pricing-curr": () => `
    <div class="pop-head"><span>结算币种</span></div>
    <button class="pop-opt" data-pick-curr="" data-curr-label="沿用目录币种"><span>沿用目录币种</span></button>
    ${["USD", "CNY", "EUR", "GBP", "JPY"].map((c) => `<button class="pop-opt${c === "CNY" ? " active" : ""}" data-pick-curr="${c}" data-curr-label="${c}"><span>${c}</span>${c === "CNY" ? `<span class="ml-auto">✓</span>` : ""}</button>`).join("")}`,
  "cat-unlisted-prov": () => `
    <div class="pop-head"><span>按服务商筛选</span></div>
    <button class="pop-opt active" data-pick-unlisted-prov=""><span>全部服务商</span><span class="ml-auto">✓</span></button>
    <button class="pop-opt" data-pick-unlisted-prov="relay.acme.dev"><span>relay.acme.dev (8)</span></button>
    <button class="pop-opt" data-pick-unlisted-prov="Company Gateway"><span>Company Gateway (4)</span></button>`,
  "flow-runs": () => {
    const ctrl = window.PD?.flowUi;
    const runs = ctrl?.getRuns?.() || [];
    const cur = ctrl?.getRunIndex?.() ?? 0;
    return `
      <div class="pop-head"><span>流程历史运行回放</span><span class="tag">HistoryOnly</span></div>
      ${runs.map((r, i) => `
        <button class="pop-opt${i === cur ? " active" : ""}" data-pick-flow-run="${i}">
          <span class="dot dot-${r.status === "bad" ? "bad" : "ok"}"></span>
          <div class="pop-opt-col"><span>${r.label}</span><span class="pop-opt-sub">${r.summary} · ${r.time}</span></div>
          ${i === cur ? "<span>✓</span>" : ""}
        </button>`).join("")}`;
  },
  "req-new": () => {
    const kbdT = window.PD?.Shortcuts?.displayKey?.("req.new_tab") || "⌘T";
    const hasCols = window.PD?.envUi?.hasCollections !== false
      && !!document.querySelector("#req-tree-list [data-toggle-folder^='col-']");
    return `
      <div class="pop-head"><span>新建请求</span></div>
      <button type="button" class="pop-opt active" data-new-req="http" role="menuitem">
        <svg class="pop-ico" viewBox="0 0 24 24"><circle cx="12" cy="12" r="10"/><path d="M2 12h20"/><path d="M12 2a15.3 15.3 0 0 1 4 10 15.3 15.3 0 0 1-4 10 15.3 15.3 0 0 1-4-10 15.3 15.3 0 0 1 4-10z"/></svg>
        <span class="flex-1">HTTP 请求</span>
        <span class="kbd" data-kbd-id="req.new_tab">${kbdT}</span>
      </button>
      <button type="button" class="pop-opt" data-new-req="graphql" role="menuitem">
        <svg class="pop-ico" viewBox="0 0 24 24"><path d="M2.7 10.3a2.41 2.41 0 0 0 0 3.41l7.59 7.59a2.41 2.41 0 0 0 3.41 0l7.59-7.59a2.41 2.41 0 0 0 0-3.41l-7.59-7.59a2.41 2.41 0 0 0-3.41 0Z"/></svg>
        <span class="flex-1">GraphQL 请求</span>
      </button>
      <button type="button" class="pop-opt" data-new-req="ai" role="menuitem">
        <svg class="pop-ico" viewBox="0 0 24 24"><path d="M9.937 15.5A2 2 0 0 0 8.5 14.063l-6.135-1.582a.5.5 0 0 1 0-.962L8.5 9.936A2 2 0 0 0 9.937 8.5l1.582-6.135a.5.5 0 0 1 .963 0L14.063 8.5A2 2 0 0 0 15.5 9.937l6.135 1.581a.5.5 0 0 1 0 .964L15.5 14.063a2 2 0 0 0-1.437 1.437l-1.582 6.135a.5.5 0 0 1-.963 0z"/></svg>
        <span class="flex-1">AI API 调试</span>
      </button>
      <div class="pop-sep"></div>
      <div class="pop-head"><span>组织容器</span></div>
      <button type="button" class="pop-opt" data-modal="new-collection" role="menuitem">
        <svg class="pop-ico" viewBox="0 0 24 24"><path d="M12 2L2 7l10 5 10-5-10-5z"/><path d="m2 17 10 5 10-5"/><path d="m2 12 10 5 10-5"/></svg>
        <span class="flex-1">集合…</span>
      </button>
      ${hasCols
        ? `<button type="button" class="pop-opt" data-modal="new-folder" role="menuitem">
            <svg class="pop-ico" viewBox="0 0 24 24"><path d="M20 20a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.69-.9L9.6 3.9A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2Z"/></svg>
            <span class="flex-1">文件夹…</span>
          </button>`
        : `<button type="button" class="pop-opt disabled" disabled aria-disabled="true" title="请先创建一个集合" role="menuitem">
            <svg class="pop-ico" viewBox="0 0 24 24"><path d="M20 20a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.69-.9L9.6 3.9A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2Z"/></svg>
            <div class="pop-opt-col"><span>文件夹…</span><span class="pop-opt-sub">请先创建一个集合</span></div>
          </button>`}`;
  },
};

window.PD.renderDialogSpec = (id, state) => {
  const {
    sniffStep,
    sniffName = "relay.acme.dev",
    sniffUrl = "https://relay.acme.dev",
    sniffKey = "sk-demo-7f3c",
    sniffKeyVisible = false,
    sniffAdvOpen = false,
    sniffPresetUrl = "https://relay.acme.dev",
    connectTool,
    snippetLang,
    importTab,
    mockName,
    mockPort = "3001",
  } = state;
  const isEn = window.PD?.isEnglish?.() === true;
  const defaultMockName = isEn ? "Local Mock 1" : "本地 Mock 服务 1";
  const curMockName = mockName === undefined ? defaultMockName : mockName;
  const curMockPort = String(mockPort ?? "3001").trim();
  const mockPortNum = /^\d+$/.test(curMockPort) ? Number(curMockPort) : 0;
  const mockPortValid = Number.isInteger(mockPortNum) && mockPortNum >= 1 && mockPortNum <= 65535;
  const mockNameValid = curMockName.trim().length > 0;
  const mockCanCreate = mockNameValid && mockPortValid;
  const escAttr = (s) =>
    String(s ?? "")
      .replace(/&/g, "&amp;")
      .replace(/</g, "&lt;")
      .replace(/>/g, "&gt;")
      .replace(/"/g, "&quot;")
      .replace(/'/g, "&#39;");
  let sniffOrigin = "";
  try {
    if (sniffUrl.trim()) sniffOrigin = new URL(sniffUrl.trim()).origin;
  } catch {
    sniffOrigin = "";
  }
  const sniffMissing = !sniffName.trim() || !sniffUrl.trim();
  const sniffDisplayName = sniffName.trim() || "未命名服务商";
  const SNIFF_PRESETS = [
    { name: "DeepSeek", url: "https://api.deepseek.com" },
    { name: "Moonshot Kimi", url: "https://api.moonshot.cn/v1" },
    { name: "SiliconFlow", url: "https://api.siliconflow.cn/v1" },
    { name: "OpenRouter", url: "https://openrouter.ai/api/v1" },
    { name: "OpenAI", url: "https://api.openai.com/v1" },
    { name: "Anthropic", url: "https://api.anthropic.com" },
    { name: "Google Gemini", url: "https://generativelanguage.googleapis.com" },
    { name: "Ollama", url: "http://127.0.0.1:11434" },
    { name: "new-api 中转站", url: "https://relay.acme.dev" },
  ];
  const D = {
    "new-collection": {
      size: "sm",
      title: "新建集合",
      body: `
        <div class="field-col"><span class="field-label">名称</span><div class="input-box"><input id="new-col-name" placeholder="输入名称…" /></div></div>
        <p class="set-row-desc">集合用于组织接口、共享认证、集合变量和前置/后置脚本。</p>`,
      foot: `<button class="btn" data-action="close-dialog">取消</button><button id="new-col-submit" class="btn btn-primary" data-dialog-done="已创建新集合" disabled>创建</button>`,
    },
    "new-folder": {
      size: "sm",
      title: "新建文件夹",
      body: `
        <div class="field-col"><span class="field-label">名称</span><div class="input-box"><input id="new-fld-name" placeholder="输入名称…" /></div></div>
        <div class="field-col"><span class="field-label">所属集合</span><div class="input-box sunken"><input value="Billing API" readonly /></div></div>
        <div class="field-col"><span class="field-label">所属文件夹（可选）</span><div class="input-box sunken"><input value="集合根目录" readonly /></div></div>
        <p class="set-row-desc">文件夹在所属集合下分组接口，支持多层嵌套与认证继承。</p>`,
      foot: `<button class="btn" data-action="close-dialog">取消</button><button id="new-fld-submit" class="btn btn-primary" data-dialog-done="已创建新文件夹" disabled>创建</button>`,
    },
    "save-as": {
      size: "sm",
      title: "保存请求到…",
      body: `
        <div class="field-col"><span class="field-label">请求名称</span><div class="input-box"><input id="save-as-name" value="List invoices" /></div></div>
        <div class="field-col"><span class="field-label">保存位置</span><div class="input-box sunken"><input value="Billing API / Invoices" readonly /></div></div>`,
      foot: `<button class="btn" data-action="close-dialog">取消</button><button class="btn btn-primary" data-dialog-done="已另存请求到 Billing API / Invoices">保存</button>`,
    },
    "new-workspace": {
      title: "新建工作区",
      body: `
        <div class="field-col"><span class="field-label">工作区名称</span><div class="input-box"><input placeholder="例如：Payments API" /></div></div>
        <p class="set-row-desc">工作区隔离集合、环境、Mock 与流程；AI 服务商、网关与对话在所有工作区之间共用。</p>`,
      foot: `<button class="btn" data-action="close-dialog">取消</button><button class="btn btn-primary" data-dialog-done="已创建新工作区">创建工作区</button>`,
    },
    "import-export": {
      size: "lg",
      tone: importTab === "secrets" ? "warn" : "",
      title: "导入与导出工作区数据",
      body: `
        <div class="seg" style="align-self:flex-start">
          <button class="${importTab === "import" ? "active" : ""}" data-import-tab="import">导入预览</button>
          <button class="${importTab === "export" ? "active" : ""}" data-import-tab="export">导出 JSON（脱敏）</button>
          <button class="${importTab === "secrets" ? "active" : ""}" data-import-tab="secrets">明文含机密导出…</button>
        </div>
        ${importTab === "import" ? `
        <div class="card-panel">
          <div class="card-panel-head"><span>支持的格式</span><span class="tag">先预览，不直接覆盖</span></div>
          <div class="row-wrap"><span class="tag tag-accent">OpenAPI 3.1</span><span class="tag">Postman Collection v2.1</span><span class="tag">cURL 命令</span><span class="tag">SpanBay 同步包</span></div>
          <div class="code-box" style="height:105px;white-space:pre">检测到 OpenAPI 3.1 规范：Billing API v2
  + 新增 4 个请求（/subscriptions, /coupons…）
  ~ 保留已有 17 个请求（按路径去重，不覆盖本地脚本）
  • 环境变量默认跳过机密值（0 个机密写入）</div>
        </div>` : importTab === "export" ? `
        <div class="card-panel">
          <div class="card-panel-head"><span>导出内容摘要 · Billing platform</span><span class="tag tag-ok">安全：不含机密值</span></div>
          <table class="kv-table">
            <thead><tr><th>对象类型</th><th>数量</th><th>导出处理</th></tr></thead>
            <tbody>
              <tr><td>集合与请求</td><td class="mono">1 集合 · 17 请求</td><td>完整导出</td></tr>
              <tr><td>环境与变量</td><td class="mono">3 环境 · 18 变量</td><td>2 个机密变量自动置空</td></tr>
              <tr><td>Mock 服务与流程</td><td class="mono">3 Mock · 4 流程</td><td>完整导出（不含运行日志）</td></tr>
            </tbody>
          </table>
        </div>` : `
        <div class="card-panel" style="border-color:var(--warn-border)">
          <div class="card-panel-head"><span class="text-warn">▲ 导出文件将包含 2 个明文机密值</span><span class="tag tag-warn">请勿提交至公开仓库</span></div>
          <p class="set-row-desc">包含 <code>Staging.token</code> 与 <code>Production.token</code> 的明文内容，仅建议用于本机离线迁移或加密归档。</p>
          <label class="check-row" style="background:var(--warn-soft);border-color:var(--warn-border)"><input id="secret-export-ack" type="checkbox" /><span>我确认将妥善保管导出的明文 JSON 文件。</span></label>
        </div>`}`,
      foot: importTab === "import"
        ? `<span class="dialog-foot-note">不可信导入内容不会自动执行脚本或发起网络请求</span><button class="btn" data-action="close-dialog">取消</button><button class="btn btn-primary" data-dialog-done="已导入 4 个请求到 Billing API">确认应用导入</button>`
        : importTab === "export"
          ? `<span class="dialog-foot-note">导出格式兼容 SpanBay 文件夹同步规范</span><button class="btn" data-action="close-dialog">取消</button><button class="btn btn-primary" data-dialog-done="已导出 billing-platform.spanbay.json（已脱敏）">导出脱敏 JSON</button>`
          : `<span class="dialog-foot-note">仅单次导出生效，不会修改默认同步设置</span><button class="btn" data-action="close-dialog">取消</button><button class="btn btn-danger" id="secret-export-confirm" disabled data-dialog-done="已导出含明文机密的备份文件" data-toast-tone="warn">导出含机密 JSON</button>`,
    },
    "code-snippets": {
      size: "lg",
      title: "生成请求代码片段 · GET List invoices",
      body: `
        <div class="seg" style="align-self:flex-start">
          <button class="${snippetLang === "curl" ? "active" : ""}" data-snippet-lang="curl">cURL</button>
          <button class="${snippetLang === "fetch" ? "active" : ""}" data-snippet-lang="fetch">TypeScript fetch</button>
          <button class="${snippetLang === "python" ? "active" : ""}" data-snippet-lang="python">Python httpx</button>
          <button class="${snippetLang === "rust" ? "active" : ""}" data-snippet-lang="rust">Rust reqwest</button>
        </div>
        <div class="code-box" style="padding:12px 14px;white-space:pre-wrap">${
          snippetLang === "curl"
            ? `curl --request GET \\\n  --url 'https://billing.staging.acme.dev/invoices?status=open&amp;limit=25' \\\n  --header 'Accept: application/json' \\\n  --header 'Authorization: Bearer &lt;token&gt;'`
            : snippetLang === "fetch"
              ? `const res = await fetch("https://billing.staging.acme.dev/invoices?status=open&amp;limit=25", {\n  headers: { Accept: "application/json", Authorization: "Bearer &lt;token&gt;" },\n});\nconst data = await res.json();`
              : snippetLang === "python"
                ? `import httpx\n\nresp = httpx.get(\n    "https://billing.staging.acme.dev/invoices",\n    params={"status": "open", "limit": 25},\n    headers={"Authorization": "Bearer &lt;token&gt;"},\n)`
                : `let resp = reqwest::Client::new()\n    .get("https://billing.staging.acme.dev/invoices?status=open&amp;limit=25")\n    .bearer_auth("&lt;token&gt;")\n    .send()\n    .await?;`
        }</div>
        <span class="set-row-desc">机密变量 <code>{{token}}</code> 已自动脱敏为占位符 <code>&lt;token&gt;</code>，避免复制泄漏。</span>`,
      foot: `<button class="btn" data-action="close-dialog">关闭</button><button class="btn btn-primary" data-dialog-done="已复制代码片段到剪贴板">复制代码</button>`,
    },
    "new-mock": {
      size: "sm",
      title: isEn ? "New Mock Server" : "新建 Mock 服务",
      subtitle: isEn
        ? "Starts with a default GET route ready to launch or hot-edit."
        : "创建后默认包含一条 GET 路由，可立即启动或热编辑。",
      body: `
        <div class="field-col" style="gap:6px">
          <span class="field-label" style="font-size:12.5px;color:var(--ink-1)">${isEn ? "Server Name" : "服务名称"}</span>
          <div class="input-box"><input id="new-mock-name" value="${escAttr(curMockName)}" placeholder="Payment Mock API" autofocus /></div>
        </div>
        <div class="field-col" style="gap:6px">
          <span class="field-label" style="font-size:12.5px;color:var(--ink-1)">${isEn ? "Listen Port" : "监听端口"}</span>
          <div id="new-mock-port-box" class="input-box${mockPortValid ? "" : " invalid"}">
            <span class="input-prefix">127.0.0.1 :</span>
            <input id="new-mock-port" class="mono" value="${escAttr(mockPort)}" placeholder="3001" inputmode="numeric" />
          </div>
          <span id="new-mock-port-err" class="field-err"${mockPortValid ? " hidden" : ""}><span class="dot dot-bad"></span><span>${isEn ? "Enter a port between 1 and 65535" : "请输入 1–65535 之间的端口"}</span></span>
        </div>`,
      foot: `<button class="btn" data-action="close-dialog">${isEn ? "Cancel" : "取消"}</button><button id="new-mock-submit" class="btn btn-primary"${mockCanCreate ? "" : " disabled"} data-dialog-done="${escAttr(isEn ? `Created mock server "${curMockName.trim() || defaultMockName}" (127.0.0.1:${mockPortValid ? mockPortNum : 3001})` : `已新建 Mock 服务「${curMockName.trim() || defaultMockName}」(127.0.0.1:${mockPortValid ? mockPortNum : 3001})`)}">${isEn ? "Create Server" : "创建服务"}</button>`,
    },
    "new-flow": {
      title: "新建流程",
      body: `
        <div class="field-col"><span class="field-label">流程名称</span><div class="input-box"><input placeholder="例如：Checkout smoke test" /></div></div>
        <div class="field-col"><span class="field-label">默认运行环境</span><div class="select-pill w-full">Staging (billing.staging.acme.dev) ▾</div></div>`,
      foot: `<button class="btn" data-action="close-dialog">取消</button><button class="btn btn-primary" data-dialog-done="已创建新流程">创建流程</button>`,
    },
    "new-env": {
      title: "新建工作区环境",
      body: `
        <div class="field-col"><span class="field-label">环境名称</span><div class="input-box"><input placeholder="例如：QA / Sandbox" /></div></div>
        <div class="set-row" style="border:0;padding:4px 0"><div class="set-row-info"><span class="set-row-label">发送前二次确认（生产保护）</span><span class="set-row-desc">开启后，对 POST / PUT / PATCH / DELETE 发送前强制弹窗确认。</span></div><button type="button" class="switch-ui" data-action="toggle-switch"></button></div>`,
      foot: `<button class="btn" data-action="close-dialog">取消</button><button class="btn btn-primary" data-dialog-done="已创建新环境">创建环境</button>`,
    },
    "new-profile": {
      title: "新建全局情景（Global Profile）",
      body: `
        <div class="field-col"><span class="field-label">情景名称</span><div class="input-box"><input placeholder="例如：办公室代理 / 抓包调试 / 无代理直连" /></div></div>
        <div class="set-row" style="border:0;padding:4px 0"><div class="set-row-info"><span class="set-row-label">代理模式</span><span class="set-row-desc">激活后统一应用于 HTTP、服务商、本地网关、MCP 与智能体网页工具。</span></div><div class="seg"><button class="active" data-action="seg-pick">继承设置</button><button data-action="seg-pick">直连</button><button data-action="seg-pick">自定义</button></div></div>`,
      foot: `<button class="btn" data-action="close-dialog">取消</button><button class="btn btn-primary" data-dialog-done="已创建全局情景">创建情景</button>`,
    },
    "unsaved-env-guard": {
      size: "sm", tone: "warn",
      title: "存在未保存的更改",
      body: `<p>当前草稿还有尚未保存的更改。直接切换将丢失未保存的变量与网络配置。</p>`,
      foot: `<button class="btn" data-action="close-dialog">取消</button><button class="btn btn-danger" data-action="env-guard-discard">放弃并切换</button><button class="btn btn-primary" data-action="env-guard-save">保存并切换</button>`,
    },
    "global-host-confirm": {
      size: "sm", tone: "danger",
      title: "确认更改服务商解析主机？",
      body: `<p>更改全局变量 <code>{{global.RELAY_BASE_URL}}</code> 会导致服务商 <b>relay.acme.dev</b> 的解析目标主机发生变化。</p><p class="text-bad fw-600">为防止密钥泄露到新主机，确认后将自动重置该服务商的直存密钥并要求重新配置（全局引用密钥不受影响）。</p>`,
      foot: `<button class="btn" data-action="close-dialog">取消</button><button class="btn btn-danger" data-dialog-done="已确认主机更改并保存全局变量库" data-toast-tone="warn">确认主机更改并保存</button>`,
    },
    "clear-history": {
      size: "sm", tone: "danger",
      title: "清空全部请求历史？",
      body: `<p>此操作会永久删除当前工作区 <b>Billing platform</b> 下的 48 条请求记录及关联响应缓存。</p><p class="text-bad fw-600">此操作不能撤销。</p>`,
      foot: `<button class="btn btn-danger" data-dialog-done="已清空工作区历史" data-toast-tone="warn">永久清空</button><button class="btn btn-primary" data-action="close-dialog">取消</button>`,
    },
    "full-access": {
      size: "sm", tone: "danger",
      title: "切换到「完全权限（Full access）」？",
      body: `
        <p>在当前对话中，所有未命中禁止规则的读写、网络与终端工具将不再逐次弹窗询问。</p>
        <p class="fs-xs text-muted">安全底线不变：<b>硬阻止</b>、<b>工具禁止</b>与<b>强制询问</b>仍然生效。</p>
        <label class="check-row"><input id="full-access-ack" type="checkbox" /><span>我已了解风险，并确认此授权仅作用于当前对话。</span></label>`,
      foot: `<button class="btn btn-danger" id="full-access-confirm" disabled data-dialog-done="当前对话已切换为「完全权限」" data-toast-tone="warn" data-set-full-access="1">开启完全权限</button><button class="btn btn-primary" data-action="close-dialog">取消</button>`,
    },
    "add-provider": {
      size: "lg",
      title: "添加 AI 服务商（智能扫描）",
      body: `
        <div class="stepper">
          <span class="step-pill ${sniffStep === 1 ? "active" : "done"}"><span class="step-n">${sniffStep > 1 ? "✓" : "1"}</span>地址与密钥</span>
          <span class="step-arrow">›</span>
          <span class="step-pill ${sniffStep === 2 ? "active" : sniffStep > 2 ? "done" : ""}"><span class="step-n">${sniffStep > 2 ? "✓" : "2"}</span>协议扫描证据</span>
          <span class="step-arrow">›</span>
          <span class="step-pill ${sniffStep === 3 ? "active" : ""}"><span class="step-n">3</span>审核模型并保存</span>
        </div>
        ${sniffStep === 1 ? `
          <div class="field-col">
            <div class="row-between">
              <span class="field-label">服务商名称 <span class="text-bad fw-600">*</span></span>
              <span class="fs-2xs text-faint truncate">将作为 AI 对话与网关中的「服务商 / 模型」显示前缀</span>
            </div>
            <div class="input-box"><input id="sniff-name" value="${escAttr(sniffName)}" placeholder="例如：DeepSeek / 公司中转 / 个人主力（必填）" required /></div>
          </div>
          <div class="field-col">
            <div class="row-between">
              <span class="field-label">服务商地址（Base URL） <span class="text-bad fw-600">*</span></span>
              <span id="sniff-origin-pill" class="tag mono" ${sniffOrigin ? "" : "hidden"}>Origin: ${escAttr(sniffOrigin)}</span>
            </div>
            <div class="input-box"><input id="sniff-base-url" value="${escAttr(sniffUrl)}" placeholder="https://api.deepseek.com or relay Base URL…" required /></div>
            <div class="col-stack-sm" style="gap:5px;padding-top:4px">
              <span class="fs-2xs text-faint fw-600">快速预设</span>
              <div class="row-wrap">
                ${SNIFF_PRESETS.map((p) => `<button type="button" class="tag ${sniffPresetUrl === p.url ? "tag-accent" : ""}" data-sniff-preset="${escAttr(p.url)}" data-sniff-preset-name="${escAttr(p.name)}">${escAttr(p.name)}</button>`).join("")}
              </div>
            </div>
          </div>
          <div class="field-col">
            <span class="field-label">API 密钥（明文 0600 保险库，仅存本机）</span>
            <div class="input-box">
              <input id="sniff-api-key" type="${sniffKeyVisible ? "text" : "password"}" value="${escAttr(sniffKey)}" placeholder="API 密钥（可选，仅存本机）" />
              <button type="button" class="btn-icon sniff-eye-btn" data-sniff-toggle-key="1" title="${sniffKeyVisible ? "隐藏密钥" : "显示密钥"}">${sniffKeyVisible ? "隐藏" : "显示"}</button>
            </div>
          </div>
          <div class="col-stack-sm" style="gap:8px">
            <button type="button" class="sniff-adv-toggle" data-sniff-toggle-adv="1">
              <span>${sniffAdvOpen ? "▾" : "▸"}</span>
              <span>高级选项</span>
            </button>
            ${sniffAdvOpen ? `
              <div class="card-panel" style="gap:0;padding:4px 12px">
                <div class="set-row" style="padding:7px 0"><span class="fs-xs text-ink2">扩展扫描（更多路径变体，上限 20 请求）</span><button type="button" class="switch-ui" data-action="toggle-switch" aria-label="扩展扫描"></button></div>
                <div class="set-row" style="padding:7px 0"><span class="fs-xs text-ink2">用真实请求验证路由（可能产生极少量费用）</span><button type="button" class="switch-ui" data-action="toggle-switch" aria-label="真实请求验证"></button></div>
                <div class="set-row" style="padding:7px 0"><span class="fs-xs text-ink2">自定义模型列表路径</span><div class="input-box sm" style="width:220px"><input placeholder="/v1/models (optional)" /></div></div>
                <div class="set-row" style="padding:7px 0;border:0"><span class="fs-xs text-ink2">独立代理</span><div class="input-box sm" style="width:220px"><input placeholder="direct or http://127.0.0.1:7890" /></div></div>
              </div>
            ` : ""}
          </div>
          <span class="set-row-desc">扫描会向目标地址发送少量探测请求，可能消耗极少量 token 或产生费用。</span>
        ` : sniffStep === 2 ? `
          <div class="card-panel">
            <div class="card-panel-head"><span>扫描完成 · 已识别为 new-api 0.9.7</span><span class="tag tag-ok">密钥有效</span></div>
            <div class="row-between" style="padding:4px 0;border-bottom:1px solid var(--border-subtle)">
              <span class="field-label">服务商名称 <span class="text-bad fw-600">*</span></span>
              <div class="input-box sm" style="width:240px"><input id="sniff-name-step2" value="${escAttr(sniffName)}" placeholder="必填" required /></div>
            </div>
            <table class="kv-table">
              <thead><tr><th>探测阶段</th><th>证据结果</th><th>状态</th></tr></thead>
              <tbody>
                <tr><td class="mono">identify</td><td><code>/api/status</code> · quota_per_unit = 500000</td><td><span class="tag tag-ok">已确认</span></td></tr>
                <tr><td class="mono">routes</td><td>Chat / Messages / Gemini / Embeddings 路由存在（Responses 404）</td><td><span class="tag tag-ok">4/5 协议</span></td></tr>
                <tr><td class="mono">models</td><td>发现 38 个模型（31 Chat / 3 Embed / 4 Image）</td><td><span class="tag tag-ok">38 个</span></td></tr>
                <tr><td class="mono">balance</td><td>读取到账户余额 $12.40 USD</td><td><span class="tag tag-ok">支持查询</span></td></tr>
              </tbody>
            </table>
          </div>
        ` : `
          <div class="card-panel">
            <div class="card-panel-head"><span>审核导入的模型列表（38 个）</span><span class="tag">3 个新模型 · 4 个已停用</span></div>
            <table class="kv-table">
              <thead><tr><th style="width:32px"></th><th>模型 ID</th><th>协议</th><th>备注</th></tr></thead>
              <tbody>
                <tr><td><span class="check-box checked">✓</span></td><td class="mono">deepseek-v4-lite</td><td>Chat</td><td><span class="tag tag-accent">新增</span></td></tr>
                <tr><td><span class="check-box checked">✓</span></td><td class="mono">gpt-6.2</td><td>Chat</td><td><span class="tag tag-accent">新增</span></td></tr>
                <tr><td><span class="check-box checked">✓</span></td><td class="mono">gemini-3.3-flash</td><td>Gemini / Chat</td><td><span class="tag tag-accent">新增</span></td></tr>
              </tbody>
            </table>
          </div>`}`,
      foot: sniffStep === 1
        ? `<button type="button" id="sniff-unverified-btn" class="btn btn-ghost" style="margin-right:auto" ${sniffMissing ? "disabled" : ""} data-dialog-done="已添加未验证服务商「${escAttr(sniffDisplayName)}」">不扫描直接添加</button><button type="button" class="btn" data-action="close-dialog">取消</button><button type="button" id="sniff-go-btn" class="btn btn-primary" ${sniffMissing ? "disabled" : ""} data-sniff-step="2">开始扫描探测 →</button>`
        : sniffStep === 2
          ? `<button type="button" class="btn" style="margin-right:auto" data-sniff-step="1">← 返回修改</button><button type="button" id="sniff-next-3-btn" class="btn btn-primary" ${!sniffName.trim() ? "disabled" : ""} data-sniff-step="3">下一步：审核模型 →</button>`
          : `<button type="button" class="btn" style="margin-right:auto" data-sniff-step="2">← 上一步</button><button type="button" class="btn" data-action="close-dialog">取消</button><button type="button" class="btn btn-primary" ${!sniffName.trim() ? "disabled" : ""} data-dialog-done="已添加服务商「${escAttr(sniffDisplayName)}」及 38 个模型">保存服务商</button>`,
    },
    "connect-client": {
      size: "lg",
      title: "一键接入本地 AI 编码工具",
      body: `
        <div class="row-between" style="flex-wrap:wrap;gap:12px;align-items:flex-start">
          <div class="field-col" style="gap:5px">
            <span class="field-label">自动配置（备份后写入）</span>
            <div class="seg">
              <button class="${connectTool === "claude" ? "active" : ""}" data-connect-tool="claude">Claude Code</button>
              <button class="${connectTool === "codex" ? "active" : ""}" data-connect-tool="codex">Codex</button>
              <button class="${connectTool === "opencode" ? "active" : ""}" data-connect-tool="opencode">OpenCode</button>
              <button class="${connectTool === "gemini" ? "active" : ""}" data-connect-tool="gemini">Gemini CLI</button>
            </div>
          </div>
          <div class="field-col" style="gap:5px">
            <span class="field-label">手动片段（复制配置）</span>
            <div class="seg">
              <button class="${connectTool === "cursor" ? "active" : ""}" data-connect-tool="cursor">Cursor</button>
              <button class="${connectTool === "zed" ? "active" : ""}" data-connect-tool="zed">Zed</button>
              <button class="${connectTool === "cherry" ? "active" : ""}" data-connect-tool="cherry">Cherry Studio</button>
              <button class="${connectTool === "env" ? "active" : ""}" data-connect-tool="env">环境变量</button>
            </div>
          </div>
        </div>
        <div class="field-grid">
          <div class="field-col"><span class="field-label">${["claude", "codex", "opencode", "gemini"].includes(connectTool) ? "目标配置文件" : "网关入口地址"}</span><div class="input-box sunken"><input value="${connectTool === "claude" ? "~/.claude/settings.json" : connectTool === "codex" ? "~/.codex/config.toml" : connectTool === "opencode" ? "~/.config/opencode/opencode.json" : connectTool === "gemini" ? "~/.gemini/settings.json" : "http://127.0.0.1:4141/v1"}" readonly /></div></div>
          <div class="field-col"><span class="field-label">默认模型</span><div class="select-pill w-full mono">${connectTool === "codex" ? "Anthropic/claude-sonnet-5-5" : "DeepSeek/deepseek-v4-pro"} ▾</div></div>
        </div>
        <div class="fs-xs text-muted">▸ 高级选项（客户端名称 · 已有配置冲突策略 · 未知模型回退）</div>
        <div class="diff-box">
          <div class="diff-head"><span>${["claude", "codex", "opencode", "gemini"].includes(connectTool) ? "写入前差异预览（写入前自动创建时间戳备份，支持一键还原）" : "配置片段预览（签发独立客户端令牌后自动填入）"}</span><span class="tag tag-ok">自动生成独立客户端令牌</span></div>
          ${connectTool === "claude" ? `
          <div class="diff-row del">-  "ANTHROPIC_BASE_URL": "https://api.anthropic.com"</div>
          <div class="diff-row add">+  "ANTHROPIC_BASE_URL": "http://127.0.0.1:4141"</div>
          <div class="diff-row add">+  "ANTHROPIC_AUTH_TOKEN": "pdk_c_••••8a1f"</div>` : connectTool === "codex" ? `
          <div class="diff-row del">-  base_url = "https://api.openai.com/v1"</div>
          <div class="diff-row add">+  base_url = "http://127.0.0.1:4141/v1"</div>
          <div class="diff-row add">+  experimental_bearer_token = "pdk_c_••••4c02"</div>` : connectTool === "opencode" ? `
          <div class="diff-row add">+  "baseURL": "http://127.0.0.1:4141/v1",</div>
          <div class="diff-row add">+  "apiKey": "pdk_c_••••2f9a"</div>` : connectTool === "gemini" ? `
          <div class="diff-row add">+  GOOGLE_GEMINI_BASE_URL=http://127.0.0.1:4141</div>
          <div class="diff-row add">+  GEMINI_API_KEY=pdk_c_••••6e1d</div>` : `
          <div class="diff-row add">Base URL: http://127.0.0.1:4141/v1</div>
          <div class="diff-row add">API Key:  pdk_c_••••9e7b</div>`}
        </div>`,
      foot: `<span class="dialog-foot-note">写入后可执行连通性验证</span><button class="btn" data-action="close-dialog">取消</button><button class="btn btn-primary" data-dialog-done="${["claude", "codex", "opencode", "gemini"].includes(connectTool) ? "已写入配置并备份原文件（可随时一键还原）" : "已生成独立客户端令牌并填入配置片段"}">${["claude", "codex", "opencode", "gemini"].includes(connectTool) ? "备份并写入配置" : "创建客户端令牌并填入代码片段"}</button>`,
    },
    "benchmark-cost": {
      size: "sm", tone: "warn",
      title: "确认探测全部模型？",
      body: `
        <p>将向 <b>relay.acme.dev</b> 下的 <b>34 个已启用模型</b>发送短探针请求，以测量可用性、首 token 延迟（TTFT）与吞吐速度。</p>
        <div class="card-panel" style="padding:9px 12px;font-size:12px">
          <div class="row-between"><span>预估消耗</span><b class="mono text-warn">约 ¥0.12（≈ $0.017）</b></div>
          <div class="text-muted fs-2xs">依据：34 个模型 × 约 40 输入/输出 token × 本地目录单价</div>
        </div>`,
      foot: `<button class="btn btn-primary" data-dialog-done="已开始探测全部模型（可在服务商页实时查看进度）">开始探测（约 ¥0.12）</button><button class="btn" data-action="close-dialog">取消</button>`,
    },
    "add-mcp": {
      title: "添加 MCP 服务器",
      body: `
        <div class="field-grid">
          <div class="field-col"><span class="field-label">服务器名称</span><div class="input-box"><input placeholder="postgres-readonly" /></div></div>
          <div class="field-col"><span class="field-label">传输方式</span><div class="seg" style="align-self:flex-start"><button class="active" data-action="seg-pick">stdio</button><button data-action="seg-pick">Streamable HTTP</button></div></div>
        </div>
        <div class="field-col"><span class="field-label">启动命令</span><div class="input-box"><input placeholder="npx" /></div></div>
        <div class="field-col"><span class="field-label">命令参数（每行一个）</span><textarea class="code-box w-full" style="height:64px" placeholder="-y&#10;@modelcontextprotocol/server-filesystem&#10;/path"></textarea></div>
        <div class="field-col"><span class="field-label">工作目录（可选，绝对路径）</span><div class="row-center" style="gap:6px"><div class="input-box flex-1"><input placeholder="/absolute/working/dir (optional)" /></div><button class="btn btn-sm">选择…</button></div></div>
        <div class="field-col">
          <span class="field-label">环境变量（每行 KEY=VALUE，存入本机保险库）</span>
          <textarea class="code-box w-full" style="height:64px">GITHUB_MCP_TOKEN={{global.GITHUB_MCP_TOKEN}}</textarea>
          <div class="row-between fs-2xs text-muted"><span>支持使用 {{global.KEY}} 引用全局凭据库变量（连接时动态展开）。</span><button class="btn btn-sm" data-popover="global-ref-pick" data-insert-target="mcp-env-inp">🌐 全局变量</button></div>
        </div>
        <div class="field-col"><span class="field-label">调用超时（秒，留空默认 120）</span><div class="input-box" style="width:120px"><input placeholder="120" /></div></div>
        <div class="set-row" style="border:0;padding:4px 0"><div class="set-row-info"><span class="set-row-label">信任此服务器</span><span class="set-row-desc">允许不经询问运行其标记为只读的工具；未信任服务器的工具每次都会询问。</span></div><button type="button" class="switch-ui" data-action="toggle-switch"></button></div>
        <div class="set-row" style="border:0;padding:4px 0"><div class="set-row-info"><span class="set-row-label">保存后立即启用</span></div><button type="button" class="switch-ui on" data-action="toggle-switch"></button></div>`,
      foot: `<button class="btn" style="margin-right:auto" data-toast="测试连接成功">测试连接</button><button class="btn" data-action="close-dialog">取消</button><button class="btn btn-primary" data-dialog-done="已保存 MCP 服务器">保存</button>`,
    },
    "mcp-json": {
      size: "lg",
      title: "编辑 MCP JSON 配置",
      body: `
        <span class="set-row-desc">粘贴 Claude Desktop 或 Cursor 的 mcpServers JSON 格式。导入的服务器默认停用且未受信任，秘密值以占位符或本机保险库存管。</span>
        <div class="code-box" style="height:210px;white-space:pre">{
  "mcpServers": {
    "github": { "url": "https://api.githubcopilot.com/mcp/", "enabled": true, "trusted": true },
    "filesystem": { "command": "npx", "args": ["-y", "@modelcontextprotocol/server-filesystem", "~/me/SpanBay"], "enabled": false, "trusted": false }
  }
}</div>`,
      foot: `<button class="btn" data-action="close-dialog">取消</button><button class="btn btn-primary" data-dialog-done="已保存 MCP 配置">校验并导入</button>`,
    },
    "restore-page": {
      size: "sm",
      title: "恢复当前页的默认值？",
      body: `<p>当前页面的已更改设置项将回到出厂默认值，业务记录不会被删除。确认后 8 秒内可以撤销。</p>`,
      foot: `<button class="btn" data-action="close-dialog">取消</button><button class="btn btn-primary" data-dialog-undo="已恢复本页默认值">恢复默认值</button>`,
    },
    "flow-vars": {
      size: "lg",
      title: "流程变量 · 初始输入与运行时提取",
      body: `
        <div class="card-panel">
          <div class="card-panel-head"><span>初始运行变量（优先级高于环境）</span><span class="tag">4 项</span></div>
          <table class="kv-table">
            <thead><tr><th>变量名</th><th>当前值</th><th>来源 / 类型</th></tr></thead>
            <tbody>
              <tr><td class="mono">amount</td><td class="mono">299</td><td><span class="tag">初始输入</span></td></tr>
              <tr><td class="mono">currency</td><td class="mono">CNY</td><td><span class="tag">初始输入</span></td></tr>
              <tr><td class="mono">token</td><td class="mono text-muted">••••••9kQ</td><td><span class="tag tag-warn">提取 · 机密</span></td></tr>
              <tr><td class="mono">order_id</td><td class="mono">ord_20261127_881</td><td><span class="tag tag-accent">提取 · 文本</span></td></tr>
            </tbody>
          </table>
        </div>
        <span class="set-row-desc">机密提取项自动在记录中脱敏，不写入运行摘要。</span>`,
      foot: `<button class="btn" data-action="close-dialog">关闭</button><button class="btn btn-primary" data-dialog-done="已保存流程初始变量">保存变量</button>`,
    },
    "flow-opts": {
      title: "流程运行与排版选项",
      body: `
        <div class="set-row" style="border:0;padding:4px 0"><div class="set-row-info"><span class="set-row-label">运行内隔离 Cookie 会话</span><span class="set-row-desc">仅在本次流程运行内传递 Set-Cookie，结束后丢弃，不写入工作区 Cookie（HistoryOnly）。</span></div><button type="button" class="switch-ui on" data-action="toggle-switch"></button></div>
        <div class="set-row" style="padding:8px 0"><div class="set-row-info"><span class="set-row-label">并行分支上限</span><span class="set-row-desc">DAG 并行波次最大并发请求数（内置硬上限 8），完成后按步骤序确定性合并变量。</span></div><span class="tag mono">MAX = 8</span></div>
        <div class="set-row" style="padding:8px 0;border-bottom:0"><div class="set-row-info"><span class="set-row-label">智能默认排版</span><span class="set-row-desc">线性 5 步以上自动采用 4 步折行；含分支/并行/泳道默认横排居中。</span></div><span class="tag tag-accent">已启用</span></div>`,
      foot: `<button class="btn" data-action="close-dialog">关闭</button><button class="btn btn-primary" data-dialog-done="已保存流程运行选项">应用</button>`,
    },
    "run-monitor": {
      size: "xl",
      title: "工作流监控 · 统一 ProcessView",
      body: `
        <div id="rm-canvas-root" class="rm-canvas">
          <div class="row-between" style="flex-wrap:wrap;gap:8px">
            <div class="pv-hist-nav">
              <button type="button" data-rm-run-prev title="上一条运行">‹</button>
              <span id="rm-run-label" style="padding:0 8px;font-size:12px;font-weight:600;color:var(--ink-1)">#4 修复网关 429 熔断 · 待审批</span>
              <button type="button" data-rm-run-next title="下一条运行">›</button>
            </div>
            <div id="rm-kpis" class="row-center" style="gap:8px;flex-wrap:wrap"></div>
          </div>

          <div class="pv-bar" style="margin:0 -18px;padding:7px 18px">
            <div class="seg" data-rm-view-bar>
              <button type="button" data-rm-view="steps">步骤</button>
              <button type="button" class="active" data-rm-view="graph">执行图</button>
              <button type="button" data-rm-view="timeline">时间轴</button>
              <button type="button" data-rm-view="changes">改动 <span class="tab-cnt">1</span></button>
            </div>
            <span class="pv-bar-sep"></span>
            <div class="seg" data-rm-dir-bar>
              <button type="button" class="active" data-rm-dir="lr">横排</button>
              <button type="button" data-rm-dir="tb">竖排</button>
              <button type="button" data-rm-dir="serpentine">折行</button>
            </div>
            <button type="button" id="rm-toggle-lanes" class="tag tag-accent" data-rm-toggle="lanes">泳道</button>
            <button type="button" id="rm-toggle-align" class="tag tag-accent" data-rm-toggle="align">居中</button>
            <button type="button" id="rm-reset-layout" class="btn btn-sm" hidden data-rm-reset>↺ 重置排版</button>
            <div class="row-center ml-auto" style="gap:4px">
              <button type="button" class="btn-icon" data-rm-zoom="-0.15" title="缩小">−</button>
              <span id="rm-zoom-lbl" class="mono fs-2xs text-muted" style="min-width:36px;text-align:center">100%</span>
              <button type="button" class="btn-icon" data-rm-zoom="0.15" title="放大">+</button>
            </div>
          </div>

          <div class="pv-stage-shell" style="margin:0 -18px -16px;border-top:0">
            <div id="rm-stage-main" class="pv-main-pane"></div>
            <aside id="rm-node-detail" class="pv-inspector"></aside>
          </div>
        </div>`,
      foot: `<span class="dialog-foot-note">与 HTTP 流程共用同一套 ProcessView 引擎（拖拽调位 · 泳道 · 横/竖/折行 · 瀑布时间轴）；审批统一在对话关卡区处理</span><button class="btn" data-action="close-dialog">关闭 (Esc)</button>`,
    },
    "reset-all": {
      size: "sm", tone: "danger",
      title: "重置全部设置？",
      body: `<p>全部设置将恢复为出厂默认值（不删除工作区、集合、环境、服务商与历史）。</p><p class="text-muted fs-xs">重置后 60 秒内可在右下角通知条一键撤销。</p>`,
      foot: `<button class="btn btn-danger" data-dialog-undo="已将全部设置恢复出厂默认值">确认重置全部</button><button class="btn btn-primary" data-action="close-dialog">取消</button>`,
    },
  };
  return D[id] || null;
};

window.PD.DRAWER_SPECS = {
  "mock-try": {
    title: "试一下 · 向 Billing stub (:4010) 发送测试请求",
    body: `
      <div class="url-field" style="flex:none;height:34px">
        <span class="url-method"><span class="m-post">POST</span></span>
        <span class="url-text">http://127.0.0.1:4010/v1/refunds</span>
      </div>
      <div class="field-col">
        <span class="field-label">测试请求体（JSON）</span>
        <div class="code-box" style="height:110px;white-space:pre">{
  "invoice_id": "inv_01J9X3K2P8",
  "amount": 12400
}</div>
      </div>
      <div class="row-center" style="justify-content:flex-end"><button class="btn btn-primary" data-action="run-mock-try">发送本地测试</button></div>
      <div id="mock-try-out" class="card-panel">
        <div class="card-panel-head"><span>上次命中结果</span><span class="tag tag-ok">● 201 · 回调 200 · 126 ms</span></div>
        <div class="code-box" style="height:120px;white-space:pre">{
  "id": "re_01J9Y2K8A1",
  "status": "succeeded",
  "route": "refunds.create"
}</div>
      </div>`,
  },
  "mock-hit-detail": {
    title: "Mock 命中与回调详情 · POST /v1/refunds",
    body: `
      <div class="row-wrap"><span class="tag tag-ok">● 201 Created</span><span class="tag">分支 3 · 默认命中</span><span class="tag mono">耗时 128 ms</span></div>
      <div class="card-panel">
        <div class="card-panel-head"><span>收到的客户端请求</span><span class="mono fs-2xs text-muted">14:32:11.084</span></div>
        <div class="code-box" style="height:96px;white-space:pre">POST /v1/refunds HTTP/1.1
Host: 127.0.0.1:4010
Content-Type: application/json

{"invoice_id":"inv_01J9X3K2P8","amount":12400}</div>
      </div>
      <div class="card-panel">
        <div class="card-panel-head"><span>数据桶写入与异步回调结果</span><span class="tag tag-ok">回调 200 OK</span></div>
        <div class="fs-xs text-muted">1. 已向内存数据桶 <code>refunds</code> 写入记录 <code>re_01J9Y2K8A1</code></div>
        <div class="fs-xs text-muted">2. 延迟 500 ms 后向 <code>http://127.0.0.1:4011/hooks/refund-created</code> 投递 Webhook → 收到 200 OK (18 ms)</div>
      </div>`,
    foot: `<button class="btn" data-action="close-drawer">关闭</button><button class="btn btn-primary" data-nav-to="requests" data-action="close-drawer">保存为请求草稿</button>`,
  },
  "usage-call": {
    title: "调用详情 · call_01J9X8M2Q4",
    body: `
      <div class="row-wrap"><span class="tag tag-ok">● 200 OK</span><span class="tag mono">deepseek-v4-pro</span><span class="tag">来源：本地网关 (Claude Code)</span></div>
      <div class="card-panel">
        <div class="card-panel-head"><span>延迟与费用拆解</span><span class="mono fw-600">¥0.0184</span></div>
        <div class="grid-2col fs-xs">
          <div class="col-stack-sm" style="gap:2px"><span class="fs-2xs text-muted">首 token 延迟 (TTFT)</span><b class="mono">412 ms</b></div>
          <div class="col-stack-sm" style="gap:2px"><span class="fs-2xs text-muted">总耗时</span><b class="mono">2.84 s</b></div>
          <div class="col-stack-sm" style="gap:2px"><span class="fs-2xs text-muted">输入 token</span><b class="mono">6,420 <span class="text-muted" style="font-weight:400">(缓存 2,100)</span></b></div>
          <div class="col-stack-sm" style="gap:2px"><span class="fs-2xs text-muted">输出 token</span><b class="mono">840</b></div>
        </div>
      </div>
      <div class="field-col">
        <span class="field-label">响应摘要（已脱敏）</span>
        <div class="code-box" style="height:150px;white-space:pre-wrap">已定位到 router.rs：在收到上游 429 时直接触发了 60s 熔断，建议先解析 Retry-After 响应头。</div>
      </div>
      <div class="row-center">
        <button class="btn btn-sm" data-nav-to="requests" data-sub-view="ai" data-action="close-drawer">在 AI 请求中打开</button>
        <button class="btn btn-sm btn-primary" data-nav-to="chat" data-action="close-drawer">交给智能体排查</button>
      </div>`,
  },
  "catalog-model": {
    size: "wide",
    title: "编辑模型参数与单价 · deepseek-v4-pro",
    body: `
      <div class="field-grid">
        <div class="field-col"><span class="field-label">上下文窗口</span><div class="input-box"><input value="128000" /></div></div>
        <div class="field-col"><span class="field-label">最大输出 token</span><div class="input-box"><input value="16384" /></div></div>
      </div>
      <div class="field-grid">
        <div class="field-col"><span class="field-label">输入单价（¥ / 1M）</span><div class="input-box"><input value="2.00" /></div></div>
        <div class="field-col"><span class="field-label">输出单价（¥ / 1M）</span><div class="input-box"><input value="8.00" /></div></div>
      </div>
      <div class="field-col"><span class="field-label">能力标记</span><div class="row-wrap"><span class="tag tag-accent">文本输入</span><span class="tag tag-accent">推理思考</span><span class="tag tag-accent">工具调用</span><span class="tag">视觉输入</span></div></div>`,
    foot: `<button class="btn" data-action="close-drawer">取消</button><button class="btn btn-primary" data-drawer-done="已保存 deepseek-v4-pro 单价覆盖">保存更改</button>`,
  },
  "catalog-unlisted": {
    size: "wide",
    title: "gemini-4-neon",
    subtitle: "未收录 · relay.acme.dev",
    body: `
      <div class="col-stack-sm">
        <b class="text-ink1">这是哪个模型？</b>
        <span class="set-row-desc">之后这个 ID 按所选模型计价，只对 relay.acme.dev 生效。</span>
        <div class="input-box"><input data-filter-rows="#which-model-list .which-opt" placeholder="搜索目录模型" /></div>
        <div id="which-model-list" class="which-list" role="listbox" aria-label="搜索目录模型">
          <button class="which-opt" data-pick-which="tencent/hy4"><span class="which-opt-name">Hy4</span><span class="which-opt-key">tencent/hy4</span></button>
          <button class="which-opt" data-pick-which="openai/gpt-6.1-terra"><span class="which-opt-name">GPT-6.1 Terra</span><span class="which-opt-key">openai/gpt-6.1-terra</span></button>
          <button class="which-opt" data-pick-which="moonshotai/kimi-k3.1-pro"><span class="which-opt-name">Kimi K3.1 Pro</span><span class="which-opt-key">moonshotai/kimi-k3.1-pro</span></button>
          <button class="which-opt" data-pick-which="minimax/minimax-m3.1-flash"><span class="which-opt-name">MiniMax-M3.1-Flash</span><span class="which-opt-key">minimax/minimax-m3.1-flash</span></button>
          <button class="which-opt" data-pick-which="deepseek/deepseek-v4.1-flash-1017"><span class="which-opt-name">DeepSeek V4.1 Flash 1017</span><span class="which-opt-key">deepseek/deepseek-v4.1-flash-1017</span></button>
          <button class="which-opt" data-pick-which="nvidia/nemotron-3.5-super-vl-120b-a12b"><span class="which-opt-name">Nemotron 3.5 Super VL 120B A12B</span><span class="which-opt-key">nvidia/nemotron-3.5-super-vl-120b-a12b</span></button>
          <button class="which-opt active" data-pick-which="google/gemini-4-argon"><span class="which-opt-name">Gemini 4 Argon</span><span class="which-opt-key">google/gemini-4-argon</span></button>
          <button class="which-opt" data-pick-which="anthropic/claude-haiku-5-5"><span class="which-opt-name">Claude Haiku 5.5</span><span class="which-opt-key">anthropic/claude-haiku-5-5</span></button>
        </div>
      </div>
      <div class="col-stack-sm">
        <b class="text-ink1">或直接设置单模型价格</b>
        <div class="seg" style="align-self:flex-start"><button class="active" data-action="seg-pick">目录</button><button data-action="seg-pick">自定义</button><button data-action="seg-pick">按次</button></div>
        <span class="set-row-desc">仅作用于 relay.acme.dev 下的 gemini-4-neon；服务商整体基准价与中转倍率请在「服务商 › 配置 › 计价与费率」设置。</span>
        <div class="inline-banner warn"><span>▲ 尚未关联目录模型且未设置自定义价格，费用将显示为未知。</span></div>
      </div>`,
    foot: `<button class="btn btn-ghost" style="margin-right:auto" data-toast="已恢复默认定价">恢复默认</button><button class="btn" data-action="close-drawer">取消</button><button class="btn btn-primary" data-drawer-done="已保存未收录模型 gemini-4-neon 的关联与定价">保存</button>`,
  },
};
