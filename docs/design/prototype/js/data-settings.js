/* SpanBay Prototype — Settings Registry (5 Groups / 20 Real Pages) */
window.PD = window.PD || {};

(() => {
  const sw = (on) => `<button type="button" class="switch-ui${on ? " on" : ""}" data-action="toggle-switch" aria-pressed="${on}"></button>`;
  const seg = (opts, idx = 0) => `<div class="seg">${opts.map((o, i) => `<button type="button" class="${i === idx ? "active" : ""}" data-action="seg-pick">${o}</button>`).join("")}</div>`;
  const num = (v, unit = "") => `<div class="input-box" style="width:128px"><input value="${v}" class="text-right" />${unit ? `<span class="text-muted fs-2xs">${unit}</span>` : ""}</div>`;
  const row = (label, desc, ctl, meta = "") => `<div class="set-row"><div class="set-row-info"><span class="set-row-label">${label}${meta ? `<span class="set-meta-pill">${meta}</span>` : ""}</span>${desc ? `<span class="set-row-desc">${desc}</span>` : ""}</div><div>${ctl}</div></div>`;
  const sec = (title, body, reset = true, padded = false) => `<div class="set-section"><div class="set-section-head"><span class="set-section-title">${title}</span>${reset ? `<button class="btn btn-sm btn-ghost" data-modal="restore-page">恢复本区默认值</button>` : ""}</div><div class="set-card${padded ? " set-card-pad" : ""}">${body}</div></div>`;

  window.PD.ui = { sw, seg, num, row, sec };

  window.PD.SETTINGS_PAGES = {
    general: {
      group: "通用", title: "通用", changed: 0,
      html: () => [
        sec("语言与启动", [
          row("界面语言", "立即切换界面文案语言；AI 模型的回复语言始终跟随你的输入语言。", seg(["简体中文", "English"], 0)),
          row("启动时恢复上次会话", "重新打开上次退出前的工作区与请求标签页。", sw(true)),
        ].join("")),
        sec("后台提醒", [
          row("失焦时发送系统通知", "仅在窗口不在前台时推送，通知正文绝不包含命令、路径或秘密内容。", seg(["关闭", "仅需要你时", "需要你与结束"], 1)),
          row("程序坞图标跳动提醒", "窗口不在前台且有待审批门控或长运行（≥ 30秒）结束时跳动一次图标；角标数字始终显示待审批数。", sw(true)),
        ].join("")),
      ].join(""),
    },
    appearance: { group: "通用", title: "外观", changed: 1 },
    shortcuts: {
      group: "通用", title: "快捷键", changed: 0,
      html: () => `
        <div class="row-center">
          <div class="input-box sunken flex-1"><input data-filter-rows="#shortcuts-rows .set-row" placeholder="筛选命令或快捷键…" /></div>
          <button class="btn btn-sm" data-modal="restore-page">恢复全部默认</button>
        </div>
        <div id="shortcuts-rows">${sec("全局与窗口", [
          row("打开命令面板", "搜索请求、工作区、设置页面与快捷动作。", `<span class="kbd">⌘K</span>`),
          row("折叠或展开侧栏", "在完整导航栏与紧凑图标窄轨之间切换。", `<span class="kbd">⌘B</span>`),
          row("打开设置", "快速进入全局设置或返回之前所在模块。", `<span class="kbd">⌘,</span>`),
          row("切换底部控制台", "展开或收起请求工作台底部的执行与脚本日志控制台。", `<span class="kbd">⌘J</span>`),
          row("发送当前请求", "在请求工作台立即执行当前 HTTP / GraphQL / AI 标签页。", `<span class="kbd">⌘↵</span>`),
          row("关闭浮层与弹窗", "关闭命令面板、工具浮层或当前确认对话框。", `<span class="kbd">Esc</span>`),
        ].join(""), false)}</div>`,
    },
    requests: {
      group: "请求与数据", title: "请求默认值", changed: 0,
      html: () => [
        sec("HTTP 请求默认值", [
          row("默认请求超时", "新建请求继承此超时（1–3,600,000 ms，默认 30,000 ms）；也用于 OAuth 与 pm.sendRequest。", num("30000", "ms")),
          row("传输失败重试次数", "发生网络层失败时的自动重试次数（0–10，默认 0）。", num("0", "次")),
          row("首选 HTTP 版本", "默认由 ALPN 自动协商，也可强制指定协议版本。", `<button class="select-pill" data-toast="首选 HTTP 版本：自动（ALPN）">自动 ▾</button>`),
          row("自动跟随重定向", "遇到 3xx 响应时自动跟踪 Location 目标地址。", sw(true)),
          row("最大重定向跳数", "单次请求允许的最大重定向次数（0–50，默认 10）。", num("10", "次")),
          row("校验 TLS 证书", "建议始终保持开启；如需信任内网自签名证书，请在「网络」页配置自定义 CA 证书包。", sw(true)),
        ].join("")),
        sec("编辑器与高亮", [
          row("Tab 缩进宽度", "请求正文、JSON 与脚本编辑器按下 Tab 插入的空格数。", num("2", "空格")),
          row("自动换行", "在编辑器和响应查看器中自动折行显示超长文本。", sw(true)),
          row("请求编辑器语法高亮上限", "超过此大小的请求正文将回退为纯文本以保证流畅编辑（1–65,536 KiB，默认 1,024 KiB）。", num("1024", "KiB")),
          row("响应查看器语法高亮上限", "超过此大小的响应正文不执行语法着色（1–65,536 KiB，默认 512 KiB）。", num("512", "KiB")),
        ].join("")),
        sec("响应体与大报文阈值", [
          row("单次响应读取上限", "单次响应最多读取入内存的字节数，超出部分截断（1–512 MiB，默认 10 MiB）。", num("10", "MiB")),
          row("内联传输阈值", "小于此大小的响应直接内联展示，更大响应按句柄分块加载（1–65,536 KiB，默认 1,024 KiB）。", num("1024", "KiB")),
          row("大响应初始预览大小", "超过内联阈值时默认首屏加载的预览字节数，不能大于上方内联阈值（默认 64 KiB）。", num("64", "KiB")),
        ].join("")),
      ].join(""),
    },
    network: {
      group: "请求与数据", title: "网络", changed: 0,
      html: () => [
        sec("出站代理", [
          row("代理模式", "应用于 HTTP 请求、AI 服务商调用、模型目录与内置搜索（单条请求或服务商可单独覆写）。", seg(["跟随系统", "自定义", "直连"], 0)),
          row("自定义代理 URL", "支持 http://、https://、socks5://、socks5h://。若含认证密码，密码单独保存在本地 0600 明文保险库中，界面与导出文件均以 **** 掩码显示。", `<div class="row-center"><div class="input-box" style="width:220px"><input placeholder="http://127.0.0.1:7890" /></div><button class="btn btn-sm" data-toast="连接成功：经由 自定义 路由访问 api.openai.com，耗时 14 ms">测试连接</button></div>`),
          row("绕过代理的主机（No Proxy）", "匹配的主机直接连接而不走全局代理；支持 *.suffix 通配（最多 64项，逗号分隔可批量添加）。", `<div class="input-box" style="width:220px"><input value="localhost, 127.0.0.1, *.local" /></div>`),
        ].join("")),
        sec("自定义受信任 CA 证书包", row("自定义受信任 CA 证书包", "用于企业自签名根证书或公司内网 HTTPS 代理（PEM 格式，最大 8 MiB，需填写绝对路径）。", `<button class="btn btn-sm" data-toast="选择 PEM 根证书包">选择文件…</button>`, "仅这台电脑")),
      ].join(""),
    },
    mock: {
      group: "请求与数据", title: "Mock 服务", changed: 0,
      html: () => [
        sec("Mock 服务默认值", [
          row("默认起始端口", "新建 Mock 服务器优先尝试此端口（1024–65535，默认 3001，不能与 AI 网关端口相同）。", num("3001"), "AI 网关端口：4141"),
          row("默认模拟延迟", "新建 Mock 服务响应前附加的人工延迟（0–60,000 ms，默认 0 ms）。", num("0", "ms")),
          row("默认启用 CORS 响应头", "新建 Mock 服务自动允许跨域预检（OPTIONS）与常见响应头。", sw(true)),
          row("内存请求日志容量", "每个运行中的 Mock 实例保留的最近请求记录条数（10–5,000，默认 200）。", num("200", "条")),
        ].join("")),
      ].join(""),
    },
    data: {
      group: "请求与数据", title: "数据与同步", changed: 0,
      html: () => [
        sec("本地存储与维护", [
          row("数据目录", "备份会同时复制数据库与同目录的 0600 明文 .secrets 保险库副本（目标路径必须位于 SpanBay 数据目录之外）。", `<div class="row-center"><span class="tag mono">42.6 MB</span><button class="btn btn-sm" data-toast="已打开目录 ~/Library/Application Support/com.spanbay.desktop">打开目录</button></div>`, "仅这台电脑"),
          row("对话附件", "清理对话附件文件，不影响对话文字与历史记录。", `<div class="row-center"><span class="tag mono">11.2 MB</span><button class="btn btn-sm" data-toast="已清理 11.2 MB 附件文件">清理全部附件…</button></div>`),
        ].join(""), false),
        sec("历史与对话保留策略", [
          row("每个工作区请求历史上限", "超出上限时自动淘汰最早的请求历史记录（10–100,000条，默认 2,000）。", num("2000", "条")),
          row("对话自动过期天数", "启动时及每日自动清理超过该天数未使用的对话；已置顶或运行中的对话始终保留。", `<button class="select-pill" data-toast="当前策略：90 天">90天 ▾</button>`),
        ].join("")),
        sec("本地文件夹同步", [
          row("同步目录", "将工作区、集合、环境、流程、Mock、服务商配置与设置导出为可读文件，不经过任何云服务。", `<button class="btn btn-sm" data-toast="选择本地同步文件夹">选择文件夹…</button>`, "仅这台电脑"),
          row("变更后自动导出", "每次修改配置后后台增量写入；若检测到其他设备更新过目录内容会自动暂停并提示先导入。", sw(false)),
        ].join("")),
      ].join(""),
    },
    "ai/agent": {
      group: "智能体", title: "默认", changed: 0,
      html: () => [
        sec("新对话默认配置", [
          row("默认模型", "新建对话时自动选中的主模型或网关别名。", `<button class="select-pill mono" data-popover="chat-model">deepseek-v4-pro ▾</button>`),
          row("主备用链", "主模型失败或超时后的自动回退顺序。", `<span class="tag mono">kimi-k2.6</span> <span class="text-faint">→</span> <span class="tag mono">claude-sonnet-5-5</span>`),
          row("默认思考力度", "支持推理强度的模型按此默认档位运行。", seg(["自动", "低", "中", "高"], 0)),
          row("默认项目目录", "新对话自动绑定的工作目录；未设置时仅在对话中按需绑定。", `<button class="btn btn-sm" data-toast="选择新对话默认文件夹">~/me/SpanBay</button>`, "仅这台电脑"),
          row("自动命名对话", "首轮对话结束后自动生成简短标题。", sw(true)),
        ].join("")),
        sec("上下文窗口", [
          row("自动压缩上下文", "接近模型上下文上限时自动摘要早期对话。", sw(true)),
          row("触发压缩阈值", "上下文占用超过该比例时启动压缩。", num("80", "%")),
          row("保留最近轮数", "压缩时完整保留的最近对话轮数。", num("6", "轮")),
        ].join("")),
        sec("运行限制与费用上限", [
          row("单轮最大工具调用步数", "防止无限工具循环的安全上限。", num("30", "次")),
          row("最大并发顶层运行数", "同时在后台运行的对话上限。", num("3", "个")),
          row("单次运行费用暂停上限", "留空表示关闭；触发后弹出费用门禁由你决定是否继续。", `<div class="row-center">${num("2.0", "USD")}${num("15.0", "CNY")}</div>`),
        ].join("")),
      ].join(""),
    },
    "ai/personalization": {
      group: "智能体", title: "个性化", changed: 0,
      html: () => sec("我的说明（全局指令）", `
        <p class="set-row-desc">每个新对话和已有对话都会带上这段话，放在项目说明和对话说明之前。</p>
        <textarea class="code-box w-full" style="height:140px;resize:vertical;outline:none">回答优先使用简洁中文；涉及接口排错时先给出根因定位，再给出最小复现步骤与修改建议。</textarea>
        <div class="row-between fs-2xs text-muted"><span>46 / 4000 字符</span><button class="btn btn-sm" data-toast="已保存全局个性化说明">立即保存</button></div>`, false, true),
    },
    "ai/memory": {
      group: "智能体", title: "项目指令与信任", changed: 0,
      html: () => sec("已信任的项目目录", `
        <p class="set-row-desc">对话选了文件夹时，SpanBay 读取其中的 AGENTS.md（没有就读 CLAUDE.md，只读前 32 KB）和文件夹里的技能，前提是这个文件夹已被信任；文件内容变了会再问一次。</p>
        <table class="kv-table">
          <thead><tr><th>目录路径</th><th>读取内容</th><th>授权时间</th><th style="width:92px">操作</th></tr></thead>
          <tbody>
            <tr><td class="mono">~/me/SpanBay</td><td><span class="tag">AGENTS.md</span> <span class="tag">2项技能</span></td><td class="text-muted">今天 09:10</td><td><button class="btn btn-sm btn-danger" data-toast="已撤销对 ~/me/SpanBay 的信任" data-toast-tone="warn">撤销信任</button></td></tr>
            <tr><td class="mono">~/work/billing-api</td><td><span class="tag">AGENTS.md</span></td><td class="text-muted">3 天前</td><td><button class="btn btn-sm btn-danger" data-toast="已撤销对 ~/work/billing-api 的信任" data-toast-tone="warn">撤销信任</button></td></tr>
          </tbody>
        </table>`, false, true),
    },
    "ai/subagents": {
      group: "智能体", title: "子智能体", changed: 0,
      html: () => [
        sec("并发与内置类型", [
          row("单次运行最大子智能体数", "限制主智能体一次可派生的并发子任务数量。", num("4", "个")),
          row("Explore（只读探索）", "仅具备搜索、读文件等只读工具，无网络写入权限。", `<button class="select-pill mono" data-popover="chat-model">deepseek-v4-flash ▾</button>`),
          row("General（通用执行）", "继承主对话权限评估顺序与沙箱约束。", `<button class="select-pill mono" data-popover="chat-model">跟随主模型 ▾</button>`),
        ].join("")),
      ].join(""),
    },
    "ai/tools": {
      group: "智能体", title: "工具", changed: 0,
      html: () => [
        sec("内置工具审批策略", `
          <table class="kv-table">
            <thead><tr><th>工具</th><th>用途说明</th><th style="width:150px">默认策略</th></tr></thead>
            <tbody>
              <tr><td class="mono">read_file / grep</td><td>读取对话文件夹内的文件 / 在文件夹中搜索文件内容</td><td><button class="select-pill" data-toast="策略可选：跟随模式 / 允许 / 始终询问 / 阻止">跟随模式 ▾</button></td></tr>
              <tr><td class="mono">edit_file / write_file</td><td>用补丁改动文件的一部分 / 创建或完整替换文件</td><td><button class="select-pill" data-toast="策略可选：跟随模式 / 允许 / 始终询问 / 阻止">跟随模式 ▾</button></td></tr>
              <tr><td class="mono">shell</td><td>在沙箱内、于文件夹中运行命令（串联命令总是会询问）</td><td><button class="select-pill" data-toast="shell 默认策略：始终询问">始终询问 ▾</button></td></tr>
              <tr><td class="mono">send_request</td><td>发送已保存或新建的请求并读取响应</td><td><button class="select-pill" data-toast="send_request 默认策略：跟随模式">跟随模式 ▾</button></td></tr>
            </tbody>
          </table>`, false, true),
        sec("联网搜索", row("搜索后端", "配置 web_search 工具的检索提供方。", `<button class="select-pill" data-toast="当前搜索后端：DuckDuckGo / 本地配置">DuckDuckGo / 本地配置 ▾</button>`)),
      ].join(""),
    },
    "ai/permissions": {
      group: "智能体", title: "权限", changed: 0,
      html: () => [
        sec("固定权限评估顺序（从上到下，命中即止）", `
          <div class="perm-order" style="margin-top:0">
            <div class="perm-step"><span class="perm-ix">1</span><b>硬阻止</b><span class="text-muted">敏感系统路径、越界写入等不可覆盖的安全底线</span><span class="tag">内置</span></div>
            <div class="perm-step"><span class="perm-ix">2</span><b>阻止规则</b><span class="text-muted">工具页设为“阻止”的工具，以及存下的阻止规则</span><span class="tag">0条</span></div>
            <div class="perm-step"><span class="perm-ix">3</span><b>强制询问</b><span class="text-muted">写受保护的文件、未受信任的 MCP、生产环境、没人提过的网址</span><span class="tag">内置</span></div>
            <div class="perm-step"><span class="perm-ix">4</span><b>文件夹内允许</b><span class="text-muted">下方记住的规则</span><button class="tag tag-accent" data-toast="当前共 2 条作用域规则（可在明细中逐条撤销）">2条</button></div>
            <div class="perm-step"><span class="perm-ix">5</span><b>单工具允许</b><span class="text-muted">工具页设为“允许”的工具</span><span class="tag">1条</span></div>
            <div class="perm-step"><span class="perm-ix">6</span><b>模式默认</b><span class="text-muted">新对话：自动批准只读</span><span class="text-faint">—</span></div>
          </div>
          <p class="set-row-desc">完全权限不降低前三层，也不关闭沙箱。</p>`, false, true),
        sec("默认权限与沙箱", [
          row("新对话默认权限模式", "可在单个对话底部模式芯片临时切换。", seg(["每次询问", "自动批准只读"], 1)),
          row("无人应答审批超时", "超时后自动标记为超时未运行（不记作拒绝）。", num("600", "秒")),
          row("Shell 命令执行超时", "单条沙箱命令最长执行时间。", num("120", "秒")),
        ].join("")),
      ].join(""),
    },
    "ai/mcp": {
      group: "智能体", title: "MCP 服务器", changed: 0,
      html: () => sec("外部工具服务器", `
        <div class="row-center"><button class="btn btn-sm btn-primary" data-modal="add-mcp">+ 添加 MCP 服务器</button><button class="btn btn-sm" data-modal="mcp-json">编辑 JSON…</button></div>
        <table class="kv-table">
          <thead><tr><th>服务器</th><th>传输</th><th>状态</th><th style="width:90px">启用 / 操作</th></tr></thead>
          <tbody>
            <tr>
              <td><div class="row-center" style="gap:6px"><b>github</b><span class="tag tag-warn" title="运行期间其引用的全局变量或全局网络配置已更新，重启该 MCP 服务器后生效。">需重启生效</span></div><div class="fs-2xs text-faint mono">Authorization: Bearer {{global.GITHUB_MCP_TOKEN}}</div></td>
              <td class="mono">HTTP</td>
              <td><span class="tag tag-ok">● 运行中 · 14个工具</span> <button class="btn btn-sm btn-ghost" data-toast="已重启 github MCP 服务器并应用最新全局上下文">重启服务器</button></td>
              <td>${sw(true)}</td>
            </tr>
            <tr><td><b>filesystem</b></td><td class="mono">stdio</td><td><span class="tag tag-ok">● 已连接 · 8 个工具</span></td><td>${sw(true)}</td></tr>
            <tr><td><b>linear</b></td><td class="mono">HTTP</td><td><span class="tag">已停用</span></td><td>${sw(false)}</td></tr>
          </tbody>
        </table>`, false, true),
    },
    "ai/skills": {
      group: "智能体", title: "技能", changed: 0,
      html: () => sec("技能目录与扫描", `
        <div class="row-center">
          <button class="btn btn-sm" data-toast="重新扫描完成：发现 2 项有效技能">重新扫描</button>
          <button class="btn btn-sm btn-primary" data-toast="已打开目录选择器以添加技能目录">+ 添加目录</button>
          <button class="btn btn-sm" data-modal="import-export">导入技能…</button>
        </div>
        <table class="kv-table">
          <thead><tr><th>技能名称</th><th>来源目录</th><th>触发方式</th></tr></thead>
          <tbody>
            <tr><td><b>api-contract-audit</b></td><td class="mono">~/.spanbay/skills</td><td><span class="tag mono">/api-contract-audit</span></td></tr>
            <tr><td><b>sql-migration-review</b></td><td class="mono">~/me/SpanBay/.skills</td><td><span class="tag">项目信任目录</span></td></tr>
          </tbody>
        </table>`, false, true),
    },
    "ai/routing": {
      group: "模型", title: "重试与故障转移", changed: 0,
      html: () => sec("网关重试与超时", [
        row("单次调用最大重试与故障转移次数", "首个内容事件发出前允许的上游重试与备用密钥切换次数（0–10，默认 4）。", num("4", "次")),
        row("首字节等待超时", "等待上游返回首个响应字节的最长时间（1–600秒，默认 30秒）。", num("30", "s")),
        row("流式静默超时", "流式输出中途无新数据到达的断开超时（1–3,600秒，默认 60秒）。", num("60", "s")),
        row("本地 AI 网关", "按主模型配置的有序故障转移链位于「本地网关 › 备用路由」。", `<button class="btn btn-sm" data-nav-to="gateway" data-tab-jump="gw-main:rules">前往本地网关</button>`),
      ].join("")),
    },
    "ai/catalog": {
      group: "模型", title: "模型与价格", changed: 0,
      sub: "同步模型上下文窗口与单价目录，或手动维护自定义与未收录模型报价。",
      html: () => [
        sec("同步", row(
          `<span class="dot dot-ok"></span> models.dev · 上次同步 2 小时前`,
          "2,148个模型、4,812条目录报价，自建 3个（离线时继续使用本地缓存）。",
          `<div class="row-center" style="gap:8px"><span class="fs-xs text-muted">自动同步</span>${sw(true)}<button class="select-pill" data-toast="同步周期：每 7 天">每 7 天 ▾</button><button class="btn btn-sm" data-toast="已从 models.dev 同步完成（新增 4 · 更新 12 · 无变化 2,132）">立即同步</button></div>`
        ), false),
        `<div class="set-section">
          <div class="set-card">
            <div class="cat-tab-head">
              <div class="tabs-row">
                <button class="tab-btn active" data-cat-tab="catalog">目录价格 (2,148)</button>
                <button class="tab-btn" data-cat-tab="unlisted">未收录模型 (12)</button>
              </div>
              <div class="cat-tab-suffix">
                <span class="tag tag-warn">9个未定价</span>
                <button class="btn btn-sm btn-primary" data-drawer="catalog-model">+ 添加自建模型</button>
              </div>
            </div>

            <div id="cat-pane-catalog">
              <div class="set-row-block" style="gap:8px">
                <div class="row-between" style="gap:10px;flex-wrap:wrap">
                  <div class="input-box sunken" style="width:320px"><input data-filter-rows="#catalog-rows tr" placeholder="按名称、ID、厂商或分发商搜索…" /></div>
                  <div class="row-center" style="gap:6px">
                    <button class="tag" data-toast="切换筛选：只看在用的">⚡ 只看在用的</button>
                    <button class="tag" data-toast="切换筛选：显示分发商条目">🌐 分发商条目</button>
                  </div>
                </div>
                <div class="row-between" style="gap:8px;flex-wrap:wrap">
                  <div class="row-center" style="gap:6px;flex-wrap:wrap">
                    <button class="select-pill" data-toast="筛选厂商：全部厂商">全部厂商 ▾</button>
                    <button class="select-pill" data-toast="筛选类型：全部类型">全部类型 ▾</button>
                    <button class="select-pill" data-toast="筛选来源：全部来源">全部来源 ▾</button>
                    <button class="select-pill" data-toast="筛选计价：全部计价">全部计价 ▾</button>
                  </div>
                  <span class="fs-xs text-faint">已显示 50个，共 2,148个</span>
                </div>
              </div>
              <table class="kv-table" style="border:0;border-radius:0">
                <thead><tr><th>模型 / 能力</th><th>上下文 / 输出</th><th class="text-right">输入 / 1M</th><th class="text-right">输出 / 1M</th><th class="text-right">缓存 读 / 写</th><th class="text-right">计价</th></tr></thead>
                <tbody id="catalog-rows">
                  <tr class="clickable" data-drawer="catalog-model"><td><b class="text-accent">Claude Sonnet 5.5</b> <span class="text-faint fs-2xs">Anthropic</span><div class="row-center fs-2xs text-muted" style="gap:4px"><span class="mono">claude-sonnet-5-5</span><span class="tag tag-ok" style="height:17px">在用</span><span class="tag" style="height:17px">推理</span><span class="tag" style="height:17px">视觉</span></div></td><td class="mono">200K / 64K</td><td class="mono text-right">$3.00</td><td class="mono text-right">$15.00</td><td class="mono text-right text-muted">$0.30 / $3.75</td><td class="text-right"><span class="tag">跟随目录</span></td></tr>
                  <tr class="clickable" data-drawer="catalog-model"><td><b class="text-accent">DeepSeek V4 Pro</b> <span class="text-faint fs-2xs">DeepSeek</span><div class="row-center fs-2xs text-muted" style="gap:4px"><span class="mono">deepseek-v4-pro</span><span class="tag tag-ok" style="height:17px">在用</span><span class="tag tag-warn" style="height:17px">1家另计</span><span class="tag" style="height:17px">推理</span></div></td><td class="mono">128K / 16K</td><td class="mono text-right">¥2.00</td><td class="mono text-right">¥8.00</td><td class="mono text-right text-muted">¥0.50 / —</td><td class="text-right"><span class="tag tag-accent">自定义</span></td></tr>
                  <tr class="clickable" data-drawer="catalog-model"><td><b class="text-accent">DeepSeek V4 Flash</b> <span class="text-faint fs-2xs">DeepSeek</span><div class="row-center fs-2xs text-muted" style="gap:4px"><span class="mono">deepseek-v4-flash</span><span class="tag tag-ok" style="height:17px">在用</span><span class="tag" style="height:17px">工具</span></div></td><td class="mono">128K / 8K</td><td class="mono text-right">¥0.50</td><td class="mono text-right">¥2.00</td><td class="mono text-right text-muted">¥0.10 / —</td><td class="text-right"><span class="tag">跟随目录</span></td></tr>
                  <tr class="clickable" data-drawer="catalog-model"><td><b class="text-accent">Kimi K2.6</b> <span class="text-faint fs-2xs">Moonshot</span><div class="row-center fs-2xs text-muted" style="gap:4px"><span class="mono">kimi-k2.6</span><span class="tag tag-ok" style="height:17px">在用</span><span class="tag" style="height:17px">工具</span></div></td><td class="mono">256K / 16K</td><td class="mono text-right">¥4.00</td><td class="mono text-right">¥16.00</td><td class="mono text-right text-muted">¥1.00 / —</td><td class="text-right"><span class="tag">跟随目录</span></td></tr>
                </tbody>
              </table>
              <div class="pg-bar" data-pg-bar="cat-catalog" data-pg-total="2148" data-pg-size="50" data-pg-page="1">
                <span class="pg-summary">显示第 1–50 条，共 2,148 条</span>
                <div class="pg-controls">
                  <div class="pg-sizes"><button class="active" data-pg-size="50">50/页</button><button data-pg-size="100">100/页</button><button data-pg-size="200">200/页</button></div>
                  <div class="pg-nav"><button disabled data-pg-btn="first">«</button><button disabled data-pg-btn="prev">‹</button><span class="pg-page-num">1 / 43</span><button data-pg-btn="next">›</button><button data-pg-btn="last">»</button></div>
                </div>
              </div>
            </div>

            <div id="cat-pane-unlisted" hidden>
              <div class="set-row-block">
                <div class="row-between" style="gap:8px;flex-wrap:wrap">
                  <div class="row-center" style="gap:8px;flex-wrap:wrap">
                    <div class="input-box sunken" style="width:270px"><input id="cat-unlisted-search" data-filter-unlisted="1" placeholder="搜索未收录模型 ID 或服务商…" /></div>
                    <button id="cat-unlisted-prov-btn" class="select-pill" data-popover="cat-unlisted-prov">全部服务商 ▾</button>
                  </div>
                  <div class="row-center" style="gap:6px" data-unlisted-status-group>
                    <button class="tag tag-accent" data-unlisted-status="all">全部 (12)</button>
                    <button class="tag" data-unlisted-status="unpriced">待定价 (9)</button>
                    <button class="tag" data-unlisted-status="priced">已定价 (3)</button>
                  </div>
                </div>
              </div>
              <table class="kv-table" style="border:0;border-radius:0">
                <thead><tr><th>模型 ID</th><th>所属服务商</th><th>价格</th><th class="text-right" style="width:110px">操作</th></tr></thead>
                <tbody id="unlisted-rows">
                  <tr class="clickable" data-drawer="catalog-unlisted" data-prov="relay.acme.dev" data-priced="0"><td class="mono text-accent">gemini-4-neon</td><td>relay.acme.dev</td><td><span class="tag tag-warn">未定价</span></td><td class="text-right"><button class="btn btn-sm" data-drawer="catalog-unlisted">设置价格 / 指认</button></td></tr>
                  <tr class="clickable" data-drawer="catalog-unlisted" data-prov="relay.acme.dev" data-priced="0"><td class="mono text-accent">deepseek-v4-exp</td><td>relay.acme.dev</td><td><span class="tag tag-warn">未定价</span></td><td class="text-right"><button class="btn btn-sm" data-drawer="catalog-unlisted">设置价格 / 指认</button></td></tr>
                  <tr class="clickable" data-drawer="catalog-unlisted" data-prov="relay.acme.dev" data-priced="0"><td class="mono text-accent">custom/gpt-6-luna-preview</td><td>relay.acme.dev</td><td><span class="tag tag-warn">未定价</span></td><td class="text-right"><button class="btn btn-sm" data-drawer="catalog-unlisted">设置价格 / 指认</button></td></tr>
                  <tr class="clickable" data-drawer="catalog-unlisted" data-prov="Company Gateway" data-priced="1"><td class="mono text-accent">internal-coder-32b</td><td>Company Gateway</td><td><span class="mono">$0.40 / $1.20</span> <span class="fs-2xs text-faint">· 手动</span></td><td class="text-right"><button class="btn btn-sm" data-drawer="catalog-unlisted">设置价格 / 指认</button></td></tr>
                  <tr class="clickable" data-drawer="catalog-unlisted" data-prov="Company Gateway" data-priced="1"><td class="mono text-accent">internal-embed-v3</td><td>Company Gateway</td><td><span class="mono">$0.05 / $0.00</span> <span class="fs-2xs text-faint">· 手动</span></td><td class="text-right"><button class="btn btn-sm" data-drawer="catalog-unlisted">设置价格 / 指认</button></td></tr>
                </tbody>
              </table>
              <div class="pg-bar" data-pg-bar="cat-unlisted" data-pg-total="12" data-pg-size="50" data-pg-page="1">
                <span class="pg-summary">显示第 1–12 条，共 12 条</span>
                <div class="pg-controls">
                  <div class="pg-sizes"><button class="active" data-pg-size="50">50/页</button><button data-pg-size="100">100/页</button><button data-pg-size="200">200/页</button></div>
                  <div class="pg-nav"><button disabled data-pg-btn="first">«</button><button disabled data-pg-btn="prev">‹</button><span class="pg-page-num">1 / 1</span><button disabled data-pg-btn="next">›</button><button disabled data-pg-btn="last">»</button></div>
                </div>
              </div>
            </div>
          </div>
          <p id="cat-tab-footnote" class="fs-xs text-faint" style="padding:0 4px">价格按每百万 token 计（不跨币种换算）；点击任意行编辑默认价、查看分发商报价或设置服务商覆盖。</p>
        </div>`,
      ].join(""),
    },
    "ai/usage": {
      group: "模型", title: "用量统计", changed: 0,
      html: () => sec("用量汇总与余额刷新", [
        row("单次调用用量保留天数", "本地保存每次 AI 调用 Token 与费用的天数（30–3,650天，默认 365天）。", `<button class="select-pill" data-toast="日志保留期限：365天">365天 ▾</button>`),
        row("服务商余额自动刷新间隔", "0 表示仅手动点击刷新；开启自动刷新可设 5–1,440分钟。", `<button class="select-pill" data-toast="余额轮询间隔：15分">15分 ▾</button>`),
      ].join("")),
    },
    advanced: {
      group: "系统", title: "高级", changed: 0,
      html: () => [
        sec("脚本沙箱安全限制", [
          row("脚本循环迭代上限", "防止前置/测试脚本死循环卡死执行器（1,000–100,000,000，默认 5,000,000）。", num("5000000")),
          row("脚本最大递归深度", "单次脚本调用栈允许的最大深度（16–4,096，默认 256）。", num("256")),
          row("单脚本 pm.sendRequest 上限", "单个请求脚本最多发起的子 HTTP 请求次数（0–1,000，默认 50）。", num("50", "次")),
        ].join("")),
        sec("控制台与断言输出上限", [
          row("单次运行控制台最大条数", "单次请求执行保留的 console.log 条目上限（10–100,000，默认 1,000）。", num("1000", "条")),
          row("单条控制台消息体积上限", "单条 console 输出或脚本错误保留的最大字节数（1–4,096 KiB，默认 64 KiB）。", num("64", "KiB")),
          row("单次运行 pm.test 结果上限", "单次请求运行记录的断言测试结果上限（10–100,000，默认 1,000）。", num("1000", "条")),
        ].join("")),
        sec("危险操作", row("重置全部设置", "将所有设置恢复为出厂默认值（不删除工作区、历史、对话、密钥、保留策略与同步目录绑定；操作后 60秒内支持撤销）。", `<button class="btn btn-sm btn-danger" data-modal="reset-all">全部重置…</button>`), false),
      ].join(""),
    },
    about: {
      group: "系统", title: "关于", changed: 0,
      html: () => `
        <div class="set-card set-card-pad">
          <div class="row-center" style="gap:14px">
            <div style="width:48px;height:48px;border-radius:12px;background:var(--accent);color:var(--on-accent);display:grid;place-items:center;font-weight:700;font-size:19px">P</div>
            <div>
              <div style="font-size:16px;font-weight:600">SpanBay <span class="tag">Desktop</span></div>
              <div class="fs-xs text-muted">本地优先桌面 API 工作台、AI 网关与编码智能体宿主。</div>
              <div class="fs-2xs text-faint">无账号 · 无云同步 · 无遥测</div>
            </div>
          </div>
        </div>
        ${sec("运行环境", [
          row("系统", "", `<span class="mono fs-xs">macOS · GPUI (Metal) + Rust 2024</span>`),
          row("诊断信息", "版本、系统、沙箱、网关状态与服务商数，用于反馈。不含密钥、服务商名称或主机名，也不会自动发送。", `<button class="btn btn-sm" data-toast="已复制诊断信息">复制</button>`),
        ].join(""), false)}`,
    },
  };
})();
