/* SpanBay Prototype — Settings Registry (5 Groups / 20 Real Pages) */
window.PD = window.PD || {};

(() => {
  const sw = (on) => `<button type="button" class="switch-ui${on ? " on" : ""}" data-action="toggle-switch" aria-pressed="${on}"></button>`;
  const seg = (opts, idx = 0) => `<div class="seg">${opts.map((o, i) => `<button type="button" class="${i === idx ? "active" : ""}" data-action="seg-pick">${o}</button>`).join("")}</div>`;
  const num = (v, unit = "") => `<div class="input-box" style="width:128px"><input value="${v}" class="text-right" />${unit ? `<span class="text-muted fs-2xs">${unit}</span>` : ""}</div>`;
  const row = (label, desc, ctl, meta = "") => `<div class="set-row"><div class="set-row-info"><span class="set-row-label">${label}${meta ? `<span class="set-meta-pill">${meta}</span>` : ""}</span>${desc ? `<span class="set-row-desc">${desc}</span>` : ""}</div><div>${ctl}</div></div>`;
  const sec = (title, body, reset = true, padded = false, rightExtra = "") => `<div class="set-section"><div class="set-section-head"><span class="set-section-title">${title}</span>${rightExtra || (reset ? `<button class="btn btn-sm btn-ghost" data-modal="restore-page">↺ 恢复默认</button>` : "")}</div><div class="set-card${padded ? " set-card-pad" : ""}">${body}</div></div>`;

  const pageBar = (total, page, size, key, compact = false, english = window.PD.isEnglish?.()) => {
    if (total <= size) return "";
    const pages = Math.max(1, Math.ceil(total / size));
    const current = Math.min(page, pages - 1);
    const start = current * size + 1;
    const end = Math.min(total, start + size - 1);
    const summary = compact
      ? (english ? `${current + 1}/${pages} · ${total}` : `${current + 1}/${pages} 页 · 共 ${total}条`)
      : (english ? `${start}–${end} of ${total}` : `第 ${start}–${end}条 · 共 ${total}条`);
    const button = (label, target, disabled, title) => `<button type="button" data-${key}-page="${target}"${disabled ? " disabled" : ""} title="${title}">${label}</button>`;
    const first = !compact || current > 1 ? button("«", 0, current === 0, english ? "First page" : "首页") : "";
    const prev = button("‹", Math.max(0, current - 1), current === 0, english ? "Previous page" : "上一页");
    const next = button("›", Math.min(pages - 1, current + 1), current + 1 === pages, english ? "Next page" : "下一页");
    const last = compact ? "" : button("»", pages - 1, current + 1 === pages, english ? "Last page" : "末页");
    return `<div class="pg-bar${compact ? " compact" : ""}"><span>${summary}</span><div class="pg-nav">${first}${prev}${compact ? "" : `<span class="pg-page-num">${current + 1} / ${pages}</span>`}${next}${last}</div></div>`;
  };

  window.PD.ui = { sw, seg, num, row, sec, pageBar };

  window.PD.SETTINGS_PAGES = {
    general: {
      group: "通用", title: "通用", changed: 0,
      html: () => {
        const langLabels = { system: window.PD.isEnglish?.() ? "Follow system" : "跟随系统", "zh-CN": "中文", en: "English" };
        const curLang = window.PD.generalLang || "system";
        return [
          sec("语言与启动", [
            row("界面语言", "立即切换界面文案语言；AI 模型的回复语言始终跟随你的输入语言。", `<button id="set-lang-btn" type="button" class="select-pill" data-popover="set-language">${langLabels[curLang] || langLabels.system} ▾</button>`),
            row("启动时恢复上次会话", "重新打开上次退出前的工作区与请求标签页。", sw(true)),
          ].join("")),
          sec("后台提醒", [
            row("失焦时发送系统通知", "仅在窗口不在前台时推送，通知正文绝不包含命令、路径或秘密内容。", seg(["关闭", "仅需要你时", "需要你与结束"], 1)),
            row("程序坞图标跳动提醒", "窗口不在前台且有待审批门控或长运行（≥ 30秒）结束时跳动一次图标；角标数字始终显示待审批数。", sw(true)),
          ].join("")),
        ].join("");
      },
    },
    appearance: { group: "通用", title: "外观", changed: 1 },
    editor: { group: "通用", title: "代码与编辑器", changed: 0 },
    shortcuts: {
      group: "通用", title: "快捷键", changed: 0,
      sub: "点击任意键帽直接按下组合键录制；自动检测同作用域冲突与系统保留键，保存后立即同步菜单、命令面板、悬停提示与速查浮层。",
      html: () => window.PD?.Shortcuts?.renderSettingsHtml?.() || "",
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
          row("校验 TLS 证书", "建议始终保持开启；如需信任内网自签名证书，请在「网络」页配置自定义 CA 证书包。", sw(true), "仅这台电脑"),
          row("单次响应读取上限", "单次响应最多读取入内存的字节数，超出部分截断（1–64 MiB，默认 10 MiB）。", num("10", "MiB")),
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
        sec("历史、对话与用量保留期", [
          row("每个工作区请求历史上限", "超出上限时自动淘汰最早的请求历史记录（10–100,000条，默认 2,000）。", num("2000", "条")),
          row("对话自动过期天数", "启动时及每日自动清理超过该天数未使用的对话；已置顶或运行中的对话始终保留。", `<button class="select-pill" data-toast="当前策略：90 天">90天 ▾</button>`),
          row("每日用量汇总保留期", "仅控制按天统计的 token 与费用汇总（单次调用日志固定保留最近 30天 / 5,000条）。当前占用约 148 KB。", `<div class="row-center" style="gap:6px"><button type="button" class="btn btn-sm btn-ghost" data-toast="已清理超出保留期的历史用量汇总">立即清理</button><button id="data-usage-ret-btn" type="button" class="select-pill" data-popover="usage-retention">1 年 ▾</button></div>`, "仅这台电脑"),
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
          row("默认模型", "新建对话时自动选中的主模型；“上次使用”跟随最近选择。", `<button type="button" class="select-pill" data-model-picker="agent-default">上次使用 ▾</button>`),
          row("主备用链", "主模型失败（限流、服务端错误、超时、模型不存在）时的自动回退顺序，最多 5 个。", `<button type="button" class="select-pill" data-model-picker="agent-fallback">+ 添加备用 ▾</button>`),
          row("默认思考力度", "支持推理强度的模型按此默认档位运行，自动按模型支持范围裁剪。", seg(["自动", "低", "中", "高"], 0)),
          row("默认项目目录", "新对话自动绑定的工作目录（文件工具仅限目录内操作）；未设置时仅在对话中按需绑定。", `<button class="btn btn-sm" data-toast="选择新对话默认文件夹">每次询问</button>`, "仅这台电脑"),
          row("自动命名对话", "首轮对话结束后自动生成简短标题。", sw(true)),
          row("提示缓存", "“自动”在支持缓存的目标上把提示前缀标为可缓存；“关闭”不发送缓存标记。", seg(["自动", "关闭"], 0)),
        ].join("")),
        sec("上下文窗口", [
          row("自动压缩上下文", "接近模型上下文上限时自动摘要早期对话，保持长对话可继续运行。", sw(true)),
          row("触发压缩阈值", "上下文占用超过该比例（50–95%）时启动压缩。", num("85", "%")),
          row("保留最近轮数", "压缩时原文保留的最近对话轮数（1–20 轮）。", num("2", "轮")),
        ].join("")),
        sec("运行限制与费用上限", `
          <button type="button" class="set-row w-full" style="border:0;text-align:left" data-action="toggle-agent-limits">
            <div class="row-center" style="gap:8px;min-width:0">
              <span id="agent-limits-arrow" class="text-muted">▸</span>
              <span class="set-row-label">高级运行与费用护栏</span>
              <span class="tag">单轮 20步 · 3并发 · 费用不限</span>
            </div>
            <span id="agent-limits-toggle-lbl" class="fs-xs text-muted">展开配置</span>
          </button>
          <div id="agent-limits-body" hidden style="border-top:1px solid var(--border-subtle)">
            ${row("单轮最大工具调用步数", "防止无限工具循环的安全上限（1–100次），触发后暂停并询问是否继续。", num("20", "次"), "仅这台电脑")}
            ${row("最大并发顶层运行数", "同时在后台运行的对话上限（1–8个），超出的运行自动排队。", num("3", "个"), "仅这台电脑")}
            ${row("单次运行费用暂停上限", "留空表示关闭；触发后弹出费用门禁由你决定是否继续。", `<div class="row-center">${num("", "USD")}${num("", "CNY")}</div>`, "仅这台电脑")}
            ${row("每次运行的 Token 上限", "输入加输出 token 达到该值时暂停并询问；留空表示关闭。", num("", "token"), "仅这台电脑")}
            ${row("最后一步写总结", "允许的最后一步不调用工具，让模型总结当前进展与停在哪里。", sw(true))}
            ${row("附件体积上限", "图片上限（1–20 MB）与文件上限（1–100 MB），超限附件将被拒绝。", `<div class="row-center">${num("10", "MB 图")}${num("20", "MB 文件")}</div>`)}
          </div>`),
      ].join(""),
    },
    "ai/personalization": {
      group: "智能体", title: "个性化", changed: 0,
      html: () => [
        sec("我的说明（全局指令）", `
          <p class="set-row-desc">每个新对话和已有对话都会带上这段话，放在项目说明和对话说明之前。</p>
          <textarea class="code-box w-full" style="height:280px;resize:vertical;outline:none" placeholder="例如：用中文回答；先给结论；改代码前先说计划。"></textarea>
          <div class="row-between fs-2xs text-muted"><span>0 / 4000 字符</span><div class="row-center" style="gap:8px"><button class="btn btn-sm btn-ghost" data-toast="已清空全局说明">清空</button><button class="btn btn-sm btn-primary" disabled data-toast="已保存全局个性化说明">立即保存</button></div></div>`, false, true),
        `<p class="set-row-desc" style="padding:0 4px">单个对话的说明在对话右侧的「说明」面板里写，两段都会生效。</p>`,
      ].join(""),
    },
    "ai/memory": {
      group: "智能体", title: "项目指令与信任", changed: 0,
      html: () => [
        sec("已信任的项目目录", `
          <p class="set-row-desc">对话选了文件夹时，SpanBay 读取其中的 AGENTS.md（没有就读 CLAUDE.md，只读前 32 KB）和文件夹里的技能，前提是这个文件夹已被信任；文件内容变了会再问一次。</p>
          <div class="set-sub-well" style="margin:0;align-items:center;text-align:center;padding:28px 16px">
            <div class="fw-600">还没有信任的项目目录</div>
            <div class="set-row-desc">还没有信任的文件夹，第一次在某个文件夹里对话时会询问。</div>
          </div>`, false, true, `<button class="btn btn-sm btn-primary" data-toast="选择要信任的项目文件夹">+ 信任文件夹…</button>`),
      ].join(""),
    },
    "ai/subagents": {
      group: "智能体", title: "子智能体与角色", changed: 0,
      html: () => [
        sec("并发与内置类型", [
          row("单次运行最大子智能体数", "没有看板的对话里，主智能体一次运行可派生的子智能体数量（1–8个），所有角色共用。", num("3", "个"), "仅这台电脑"),
          row("每张看板并发节点数", "一张看板同时运行的节点上限（1–8个）。看板节点不计上一项；整张看板只占一个顶层并发槽位。", num("3", "个"), "仅这台电脑"),
          row("Explore（只读探索）", "只能读文件、搜索和列目录。设置了“快速”角色时，用它的模型。", `<span class="tag">跟随主模型</span>`, "内置"),
          row("General（通用执行）", "和主智能体用同样的工具（task 除外）。", `<span class="tag">跟随主模型或指定角色</span>`, "内置"),
        ].join("")),
        sec("模型角色", [
          row("快速", "查找、摘要、批量小改", `<button type="button" class="select-pill" data-model-picker="role-fast">DeepSeek/deepseek-v4-flash ▾</button>`),
          row("深度思考", "难题推理、方案、复核", `<button type="button" class="select-pill" data-model-picker="role-think">跟随主模型（未设置） ▾</button>`),
          row("看图", "截图、界面图、图表", `<button type="button" class="select-pill" data-model-picker="role-vision">跟随主模型（未设置） ▾</button>`),
          `<div class="set-row-desc" style="padding:6px 0 2px">用途角色：未单独指定时跟随右侧的基础角色，基础角色也未设置时用对话模型。</div>`,
          row("任务", "看板节点与 task 子智能体的默认模型", `<button type="button" class="select-pill" data-model-picker="role-task">跟随「快速」（DeepSeek/deepseek-v4-flash） ▾</button>`, "用途"),
          row("图像", "对话模型读不了图片附件时转述图片", `<button type="button" class="select-pill" data-model-picker="role-image">跟随主模型（「看图」未设置） ▾</button>`, "用途"),
          row("PDF", "扫描件与图表多的 PDF 按页转述", `<button type="button" class="select-pill" data-model-picker="role-pdf">Anthropic/claude-sonnet-5 ▾</button>`, "用途"),
          row("轻量", "自动标题、上下文压缩摘要与节点产出摘要", `<button type="button" class="select-pill" data-model-picker="role-small">跟随「快速」（DeepSeek/deepseek-v4-flash） ▾</button>`, "用途"),
        ].join(""), false, false, `<div class="row-center" style="gap:6px"><button class="btn btn-sm" data-toast="已按能力推荐填入角色模型">按能力推荐</button><button class="btn btn-sm btn-ghost" data-modal="restore-page">↺ 恢复默认</button></div>`),
        sec("看板节点职能", [
          row("规划", "主智能体建看板、拆阶段、提出变更；不作为节点派发", `<span class="tag">深度 · 只读工具</span>`, "内置"),
          row("调研", "只读检索与阅读，产出事实清单", `<span class="tag">快速 · 只读工具</span>`, "内置"),
          row("实现", "按节点说明改文件或请求", `<span class="tag">任务 · 对话权限内的全部工具</span>`, "内置"),
          row("审查", "复核上游改动与差异，列出问题", `<span class="tag">深度 · 只读工具</span>`, "内置"),
          row("测试", "运行检查命令与请求断言，报告通过与失败", `<span class="tag">任务 · 不含文件写入</span>`, "内置"),
          row("文档", "写说明与变更摘要", `<span class="tag">快速 · 文件读写</span>`, "内置"),
        ].join("") + `<p class="set-row-desc" style="padding:6px 4px 0">职能只换提示词、默认模型角色与可用工具的子集，不放宽权限；审批仍按对话的权限模式。</p>`, false),
      ].join(""),
    },
    "ai/tools": {
      group: "智能体", title: "工具", changed: 0,
      html: () => [
        sec("内置工具审批策略", `
          <table class="kv-table">
            <thead><tr><th>工具</th><th>用途说明</th><th style="width:150px">默认策略</th></tr></thead>
            <tbody>
              <tr><td class="mono">read_file <span class="tag">只读</span></td><td>读取对话文件夹内的文件。</td><td><button class="select-pill" data-toast="策略可选：跟随模式 / 允许 / 始终询问 / 阻止">跟随模式 ▾</button></td></tr>
              <tr><td class="mono">grep <span class="tag">只读</span></td><td>在文件夹中搜索文件内容。</td><td><button class="select-pill" data-toast="策略可选：跟随模式 / 允许 / 始终询问 / 阻止">跟随模式 ▾</button></td></tr>
              <tr><td class="mono">edit_file</td><td>用补丁改动文件的一部分。</td><td><button class="select-pill" data-toast="策略可选：跟随模式 / 允许 / 始终询问 / 阻止">跟随模式 ▾</button></td></tr>
              <tr><td class="mono">write_file</td><td>创建文件，或完整替换一个文件。</td><td><button class="select-pill" data-toast="策略可选：跟随模式 / 允许 / 始终询问 / 阻止">跟随模式 ▾</button></td></tr>
              <tr><td class="mono">shell</td><td>在文件夹中运行命令。串联命令总是会询问。</td><td><button class="select-pill" data-toast="shell 默认策略：跟随模式">跟随模式 ▾</button></td></tr>
              <tr><td class="mono">send_request</td><td>发送已保存或新建的请求并读取响应。</td><td><button class="select-pill" data-toast="send_request 默认策略：跟随模式">跟随模式 ▾</button></td></tr>
              <tr><td class="mono">web_search <span class="tag">只读</span></td><td>搜索网页并返回标题、链接和摘要。查询词可能带出数据，所以默认会询问。</td><td><button class="select-pill" data-toast="web_search 默认策略：跟随模式">跟随模式 ▾</button></td></tr>
            </tbody>
          </table>`, false, true),
        `<p class="set-row-desc" style="padding:0 4px">这里的设置对所有对话生效，单个对话只能更严格。“跟随模式”按对话的权限模式决定是否询问。运行命令、创建请求或探测模型的工具不能设为允许，可改用已记住的规则或完全权限。</p>`,
        `<p class="set-row-desc" style="padding:0 4px">始终可用，不需要批准：shell_kill、shell_output、task、todo_write</p>`,
        sec("联网搜索", [
          row("搜索后端", "网页搜索工具的搜索来源。自动会使用已配置的密钥或地址。", `<div class="row-center" style="gap:8px"><button class="select-pill" data-toast="当前搜索后端：自动（尽力而为）">自动（尽力而为） ▾</button><button class="btn btn-sm" data-toast="搜索后端不可用">测试搜索</button></div>`),
          row("Tavily 密钥", "未设置", `<div class="row-center" style="gap:6px"><div class="input-box sm" style="width:176px"><input type="password" placeholder="tvly-…" /></div><button class="btn btn-sm" data-toast="已保存搜索密钥">保存密钥</button></div>`, "仅这台电脑"),
          row("Brave 密钥", "未设置", `<div class="row-center" style="gap:6px"><div class="input-box sm" style="width:176px"><input type="password" placeholder="BSA…" /></div><button class="btn btn-sm" data-toast="已保存搜索密钥">保存密钥</button></div>`, "仅这台电脑"),
          row("SearXNG 地址", "你的 SearXNG 实例地址。", `<div class="input-box sm" style="width:240px"><input placeholder="http://127.0.0.1:8080" /></div>`, "仅这台电脑"),
          row("没有搜索密钥时使用 DuckDuckGo", "没有设置搜索密钥或地址时，把你的搜索文字发送给 DuckDuckGo。结果可能较少或失败。", sw(false), "仅这台电脑"),
        ].join("")),
      ].join(""),
    },
    "ai/permissions": {
      group: "智能体", title: "权限", changed: 0,
      html: () => [
        sec("固定权限评估顺序（从上到下，命中即止）", `
          <div class="perm-order" style="margin-top:0">
            <div class="perm-step"><span class="perm-ix">1</span><b>硬阻止</b><span class="text-muted">删除系统目录、读密钥文件等安全规则，完全权限也不放行</span><span class="tag">内置 · 0条</span></div>
            <div class="perm-step"><span class="perm-ix">2</span><b>阻止规则</b><span class="text-muted">工具页设为“阻止”的工具，以及存下的阻止规则</span><span class="tag">0条</span></div>
            <div class="perm-step"><span class="perm-ix">3</span><b>强制询问</b><span class="text-muted">写受保护的文件、未受信任的 MCP、生产环境、没人提过的网址</span><span class="tag">内置</span></div>
            <div class="perm-step"><span class="perm-ix">4</span><b>文件夹内允许</b><span class="text-muted">下方记住的规则</span><span class="tag">0条</span></div>
            <div class="perm-step"><span class="perm-ix">5</span><b>单工具允许</b><span class="text-muted">工具页设为“允许”的工具</span><span class="tag">0条</span></div>
            <div class="perm-step"><span class="perm-ix">6</span><b>模式默认</b><span class="text-muted">新对话：自动批准只读（见下方）</span><span class="tag">自动批准只读</span></div>
          </div>`, false, true),
        `<p class="set-row-desc" style="padding:0 4px">完全权限不降低前三层。</p>`,
        sec("默认权限", [
          row("新对话默认权限模式", "每个对话可以在输入框下方单独改；计划模式只能在对话里开。", seg(["每次询问", "自动批准只读"], 1), "仅这台电脑"),
          row("无人应答审批超时", "只适用于没有打开对话窗口的运行。你看得到的对话不会超时。", num("600", "秒")),
          row("Shell 命令执行超时", "命令默认最长运行多久。", num("120", "秒")),
          row("安全规则（尽力而为）", "匹配的命令在每种权限模式下都会被拒绝。* 匹配任意参数。这只是对命令文本的过滤，可以被绕过。", `<div class="row-center" style="gap:6px"><div class="input-box sm" style="width:190px"><input placeholder="git push *" /></div><button class="btn btn-sm" data-toast="已添加安全规则">添加规则</button></div>`, "仅这台电脑"),
          row("额外的 shell 变量", "命令在清理过的环境里运行，不含服务商密钥和网关令牌；这里列出的变量名会传进去。", `<div class="row-center" style="gap:6px"><div class="input-box sm" style="width:190px"><input placeholder="NODE_ENV" /></div><button class="btn btn-sm" data-toast="已添加变量">添加变量</button></div>`, "仅这台电脑"),
        ].join("")),
        sec("已记住的规则", `<div class="fs-xs text-muted">没有已记住的规则。审批时选择“始终允许”会在这里添加一条。</div>`, false, true),
        `<p class="set-row-desc" style="padding:0 4px">审批时点“始终允许”留下的规则，只匹配命令开头、每次重新检查；串联命令和高风险调用不受它影响，“阻止”优先。</p>`,
      ].join(""),
    },
    "ai/mcp": {
      group: "智能体", title: "MCP 服务器", changed: 0,
      sub: "配置外部工具服务器、实时状态、工具策略与变更复核。",
      html: () => window.PD.McpUi?.renderPageHtml?.() || "",
    },
    "ai/skills": {
      group: "智能体", title: "技能", changed: 0,
      html: () => {
        const rows = [
          `<tr><td><b>api-contract-audit</b></td><td><span class="tag tag-accent">已导入</span></td><td><span class="tag mono">/api-contract-audit</span></td><td style="text-align:right"><div class="row-center" style="justify-content:flex-end;gap:6px"><button class="btn btn-sm btn-danger" data-toast="确认永久移除？">移除</button>${sw(true)}</div></td></tr>`,
          `<tr><td><b>sql-migration-review</b></td><td class="mono">~/.agents/skills</td><td><span class="tag mono">/sql-migration-review</span></td><td style="text-align:right">${sw(true)}</td></tr>`,
        ];
        const page = Math.min(window.PD.skillsPage || 0, Math.max(0, Math.ceil(rows.length / 50) - 1));
        return [
        sec(`技能目录与扫描 <span class="set-meta-pill">仅这台电脑</span>`, `
          <table class="kv-table">
            <tbody>
              <tr><td class="mono">~/.claude/skills</td><td><span class="tag">没有技能</span></td><td style="text-align:right"><button class="btn btn-sm btn-ghost">打开文件夹</button><button class="btn btn-sm btn-ghost">移除</button></td></tr>
              <tr><td class="mono">~/.agents/skills</td><td><span class="tag tag-accent">1个技能</span></td><td style="text-align:right"><button class="btn btn-sm btn-ghost">打开文件夹</button><button class="btn btn-sm btn-ghost">移除</button></td></tr>
            </tbody>
          </table>`, false, true, `<div class="row-center" style="gap:8px"><button class="btn btn-sm" data-toast="扫描完成：找到 2 个技能">重新扫描</button><button class="btn btn-sm btn-primary" data-toast="选择技能文件夹">+ 添加目录</button><button class="btn btn-sm" data-toast="选择包含 SKILL.md 的文件夹">导入技能…</button><button class="btn btn-sm btn-ghost" data-modal="restore-page">↺ 恢复默认</button></div>`),
        `<p class="set-row-desc" style="padding:0 4px">打开此页、开始对话和点重新扫描时读取这些文件夹，只读，不会改动磁盘上的文件。每个启用的技能都是对话里的 /名称 命令；想要自己的命令，就写一个技能。</p>`,
        sec(`已发现技能（${rows.length}）`, `
          <table class="kv-table">
            <thead><tr><th>技能名称</th><th>来源目录</th><th>触发方式</th><th style="width:110px;text-align:right">已启用</th></tr></thead>
            <tbody>
              ${rows.slice(page * 50, (page + 1) * 50).join("")}
            </tbody>
          </table>${pageBar(rows.length, page, 50, "skills")}`, false, true),
        `<p class="set-row-desc" style="padding:0 4px">停用的技能不会出现在 / 列表中，智能体也看不到。</p>`,
        ].join("");
      },
    },
    "ai/routing": {
      group: "模型", title: "调用与容错", changed: 0,
      sub: "配置对话与本地网关共用的上游重试、流式超时与熔断保护，修改后立即生效（无需重启网关）。",
      html: () => {
        const retryPreset = window.PD.routingRetryPreset || "4";
        const cbPreset = window.PD.routingCbPreset || "standard";
        const cbOpen = Boolean(window.PD.routingCbAdvOpen || cbPreset === "custom");
        const cbSummary = cbPreset === "relaxed"
          ? "5次失败 / 60s窗口 · 冷却 15s → 120s"
          : cbPreset === "strict"
            ? "2次失败 / 30s窗口 · 冷却 60s → 600s"
            : "3次失败 / 30s窗口 · 冷却 30s → 300s";
        return [
          sec("重试与超时", [
            row(
              "最大重试与换键次数",
              "首个内容事件发出前允许的上游重试次数；切换备用密钥也会计入该次数。选择「关闭」禁用自动重试。",
              `<div class="seg"><button type="button" class="${retryPreset === "0" ? "active" : ""}" data-action="seg-pick" data-routing-retry="0">关闭</button><button type="button" class="${retryPreset === "2" ? "active" : ""}" data-action="seg-pick" data-routing-retry="2">2次</button><button type="button" class="${retryPreset === "4" ? "active" : ""}" data-action="seg-pick" data-routing-retry="4">4次</button><button type="button" class="${retryPreset === "6" ? "active" : ""}" data-action="seg-pick" data-routing-retry="6">6次</button><button type="button" class="${retryPreset === "custom" ? "active" : ""}" data-action="seg-pick" data-routing-retry="custom">自定义</button></div>`
            ),
            `<div id="routing-retry-custom-row"${retryPreset === "custom" ? "" : " hidden"}>${row("自定义重试次数", "范围 0–10 次。", num("4", "次"))}</div>`,
            row("流式首字节超时", "等待上游返回首个响应字节的时限（1–600秒；推理模式自动保底 120秒，非流式请求固定 300秒）。", `<button class="select-pill" data-toast="流式首字节超时：30秒">30秒 ▾</button>`),
            row("流式静默超时", "流式输出中途无新数据到达的断开时限（本地网关支持至 3,600秒；对话模式封顶 90秒防卡死）。", `<button class="select-pill" data-toast="流式静默超时：60秒">60秒 ▾</button>`),
          ].join(""), true),
          `<p class="set-row-desc" style="padding:0 4px">故障转移触发条件：认证/额度/限流（401 / 402 / 403 / 429）、超时/服务端错误（408 / 5xx）及模型不可用（404）。</p>`,
          sec("熔断保护", [
            row(
              "熔断灵敏度",
              "上游端点连续失败时短暂跳过该端点，避免请求反复等待超时。",
              `<div class="seg"><button type="button" class="${cbPreset === "relaxed" ? "active" : ""}" data-action="seg-pick" data-cb-preset="relaxed">宽松</button><button type="button" class="${cbPreset === "standard" ? "active" : ""}" data-action="seg-pick" data-cb-preset="standard">标准</button><button type="button" class="${cbPreset === "strict" ? "active" : ""}" data-action="seg-pick" data-cb-preset="strict">敏感</button><button type="button" class="${cbPreset === "custom" ? "active" : ""}" data-action="seg-pick" data-cb-preset="custom">自定义</button></div>`
            ),
            `<div class="set-row"><div class="set-row-info"><button type="button" class="btn btn-sm btn-ghost" style="padding-left:0" data-cb-toggle-adv="1">${cbOpen ? "▾ 收起高级阈值" : "▸ 展开高级阈值"} <span class="text-faint" style="font-weight:400;margin-left:6px">${cbSummary}</span></button></div></div>`,
            `<div id="routing-cb-adv"${cbOpen ? "" : " hidden"}>${[
              row("连续失败阈值", "统计窗口内达到该失败次数即触发熔断（1–100，默认 3）。", num("3", "次")),
              row("失败统计窗口", "统计连续失败的滑动时间窗（1–3,600秒，默认 30秒）。", num("30", "s")),
              row("初始熔断冷却", "首次熔断后的冷却等待时长，必须 ≤ 最大退避冷却（5–3,600秒，默认 30秒）。", num("30", "s")),
              row("最大退避冷却", "指数退避冷却上限（5–86,400秒，默认 300秒）。", num("300", "s")),
            ].join("")}</div>`,
          ].join(""), true),
        ].join("");
      },
    },
    "ai/catalog": {
      group: "模型", title: "模型与价格", changed: 0,
      sub: "管理目录模型、目录映射与价格覆盖；未设覆盖时默认跟随目录。",
      html: () => window.PD.ModelsUi?.renderPageHtml?.() || "",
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
        ].join(""), false)}`,
    },
  };
  document.addEventListener("click", (event) => {
    const button = event.target.closest("[data-skills-page]");
    if (!button || window.PD.activeSettingsPage !== "ai/skills") return;
    window.PD.skillsPage = Number(button.dataset.skillsPage);
    window.PD.setSettingsPage?.("ai/skills");
  });
})();
