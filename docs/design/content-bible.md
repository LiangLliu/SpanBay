# 演示数据契约（Content Bible）

离线交互原型与测试夹具共用同一份虚构种子数据，使所有页面、状态视图与一致性断言保持统一的数据上下文。

这份数据契约在仓库中的消费位置如下：

- `prototype/index.html` 与 `prototype/js/`：11 个模块的离线交互原型与对话状态评审视图
- `assets/data/`：运行时内置预设与余额适配器，其中 `llm-presets.json` 仅提供协议端点与认证方式
- `fixtures/`（含 `fixtures/rule-conformance/`）：响应格式化、JSONPath 与行为一致性测试夹具
- `crates/spanbay-core/tests/rule_conformance/` 及各 crate 单元测试：复用相同虚构实体 ID 的 Rust 测试

## 1. 使用范围与安全规则

| 使用场景 | 范围说明 |
| --- | --- |
| 离线交互原型 | `prototype/index.html`，纯静态 HTML/CSS/JS，刷新即回到初始种子 |
| 原型视图参数 | `?module=`、`?set=`、`?chat=`、`?palette=qin|han|tang|song|ming`、`?mode=`、`?lang=` |
| 测试夹具与用例 | `fixtures/` 与 `crates/` 中的纯 Rust 单元测试及一致性测试 |
| 桌面生产环境 | 真实运行数据保存在用户数据目录，与虚构种子完全隔离 |

虚构数据卫生规则：

- 业务域名、客户、账单、日志与附件全部为虚构数据。`https://api.deepseek.com`、`https://api.anthropic.com` 等厂商地址仅作为服务商预设的基础 URL 展示，种子测试从不向其发起网络请求；虚构业务 API 使用 `*.acme.dev` 域名与回环地址 `127.0.0.1`。
- 样例中的机密变量值统一为空字符串 `""`，网关客户端令牌统一显示为 `pdk_c_••••` 加 4 位十六进制尾号。
- 禁止将真实用户密钥、生产业务域名或真实请求日志复制进 `fixtures/` 或原型代码中。

## 2. 端到端种子场景

```mermaid
flowchart LR
  W["SpanBay 工作区<br/>ws_billing Billing platform"] --> C["集合 col_billing_api<br/>4 个文件夹 / 17 个请求"]
  C --> R["核心请求定义<br/>req_auth / req_create_invoice<br/>req_refund / req_list_invoices"]
  W --> E["环境<br/>Local / Staging 当前 / Production 守卫"]
  W --> M["Mock 服务<br/>Billing stub 4010<br/>Webhook sink 4011 / Legacy 4012"]
  W --> FL["流程<br/>flow_create_invoice_refund"]
  W --> H["执行历史<br/>请求 / Mock 命中 / 流程 / 集合运行 / 智能体"]
  FL -. "引用" .-> R
  R --> H
  FL --> H
  M --> H
  APP["应用级范围"] --> P["服务商与密钥<br/>6 个服务商"]
  APP --> FC["网关备用链<br/>DeepSeek/v4-pro 与 v4-flash"]
  APP --> G["网关客户端<br/>Claude Code / Codex / Zed"]
  FC --> P
  CH["对话<br/>ses_open 429s from the gateway"] -. "绑定工作区" .-> W
  CH --> P
```

该场景串联请求编辑与发送、环境变量解析、Mock 路由匹配、流程断言失败、历史钻取、服务商与备用链、调用日志以及对话审批。

## 3. 实体数据清单

### 3.1 工作区、集合与请求

| 项目 | 标准值 |
| --- | --- |
| 工作区 | `ws_billing`，名称 `Billing platform`，同步状态 `LocalOnly` |
| 集合 | `col_billing_api`，名称 `Billing API` |
| 文件夹（4 个） | Invoices (5)、Customers (4)、Refunds (4)、Webhooks (4) |
| 文件夹 ID | `f_invoices`、`f_customers`、`f_refunds`、`f_webhooks` |
| 请求总数 | 17 |
| 核心请求 ID | `req_auth、req_create_invoice、req_refund、req_list_invoices` |
| 示例标签页 | `tab_list_invoices`、`tab_create_invoice`、`tab_get_invoice` |

三个示例标签页依次为当前激活、含未保存更改与预览状态，第四个标签页为草稿 `tab_create_refund`。

精简请求列表展示 6 行：`GET /invoices`、`POST /invoices`、`GET /invoices/{id}`、`PATCH /invoices/{id}/finalize`、`POST /refunds` 与 `GET /customers?email=`。

### 3.2 环境

| 环境名称 | ID | 关键属性 |
| --- | --- | --- |
| `Local` | `env_local` | 无变量覆盖，发送免确认 |
| `Staging` | `env_staging` | 当前激活环境，含 10 个变量，发送免确认 |
| `Production` | `env_production` | `confirmBeforeSend = true`，默认保护非安全方法，可开启安全方法确认 |

`Staging`（`env_staging`）的 10 个变量按夹具顺序排列如下：

| 键名 | 值与状态 |
| --- | --- |
| `base_url` | `https://billing.staging.acme.dev` |
| `api_version` | `2026-10-01` |
| `token` | 机密变量，值为空字符串 |
| `tenant_id` | 空字符串，用于演示未填写变量 |
| `webhook_secret` | 机密变量，值为空字符串 |
| `currency` | `USD` |
| `timeout_ms` | `8000` |
| `mock_base_url` | `http://127.0.0.1:4010/v1`，含 `/v1` 前缀 |
| `idempotency_prefix` | 停用 |
| `page_size` | `50` |

### 3.3 Mock 服务

| 名称 | ID | 端口 | 路由数 | 启动状态 | 种子命中数 |
| --- | --- | ---: | ---: | --- | ---: |
| `Billing stub` | `mock_billing_stub` | 4010 | 7 | 运行中 | 128 |
| `Webhook sink` | `mock_webhook_sink` | 4011 | 3 | 运行中 | 54 |
| `Legacy v1` | `mock_legacy_v1` | 4012 | 12 | 已停止 | 0 |

`mock_billing_stub` 的核心路由与行为：

- `GET /invoices` 返回空数组，`POST /invoices` 返回 `201`。
- 回调 `cb_refund_created` 指向 `http://127.0.0.1:4011/hooks/refund-created`，延迟 `500 ms` 发送；数据桶包含 `invoices` 与 `customers`。
- `POST /refunds` 按顺序配置 `422`、`409`、`201` 三个响应：缺少 `invoice_id` 返回 `422`，请求头 `Idempotency-Key: dup-1` 返回 `409`，其余命中默认 `201` 并带 `x-mock-route: refunds.create`（`422` 与 `201` 的 `latency_ms` 为 `120`）。

### 3.4 流程（Flow）

| 项目 | 标准值 |
| --- | --- |
| ID 与名称 | `flow_create_invoice_refund` — `Create invoice then refund` |
| 请求步骤（3 步） | `step_auth`、`step_invoice`、`step_refund` |
| 界面展示行（5 行） | `Auth`、`Create invoice`、`Assert 201`、`Refund`、`Assert 200` |
| 失败运行记录 | `run_failed`，总耗时 `512 ms`，末尾断言 `expected 200, got 202` |
| 重试与变量提取 | Refund 重试 2 次（间隔 `500 ms`），全程提取 4 个运行时变量 |

流程依次从各步响应中提取 `token`、`invoice_id`、`amount_total` 与 `refund_id` 四个变量。

步骤详情：`step_auth` 发送 `POST req_auth`；`step_invoice` 发送 `POST req_create_invoice` 并断言 `201`；`step_refund` 发送 `POST req_refund` 并断言 `200`，重试条件含 `status_5xx` 与 `status_429`。

流程运行期间每次实际发出的请求尝试都会写入一条 `source=flow` 的历史记录，且响应 Cookie 仅留在当次运行的内存会话中。

### 3.5 服务商、密钥、模型与备用链

六个服务商按卡片展示顺序排列如下：

| ID | 名称 | 基础 URL | 启用协议 | 密钥 ID | 余额与延迟 |
| --- | --- | --- | --- | --- | --- |
| `deepseek` | `DeepSeek` | `https://api.deepseek.com` | Chat、Messages（`/anthropic/v1`） | `key_deepseek_main`、`key_deepseek_backup` | `¥86.40 CNY`；TTFT `412`/`438 ms` |
| `anthropic` | `Anthropic` | `https://api.anthropic.com` | Messages | `key_anthropic_main` | 无余额接口；`690 ms` |
| `openai` | `OpenAI` | `https://api.openai.com` | Chat、Responses、Embeddings | `key_openai_main` | 无余额接口；`540 ms` |
| `moonshot` | `Moonshot` | `https://api.moonshot.cn/v1` | Chat | `key_moonshot_main` | `¥49.59 CNY`；`520 ms` |
| `relay-acme-dev` | `relay.acme.dev` | `https://relay.acme.dev` | `new-api 0.9.7` | `key_relay_main` | `$12.40 USD`；38 个模型（`36/38`） |
| `ollama` | `Ollama`（本地） | `http://127.0.0.1:11434` | Chat | 无 | 本地免费；`38 ms` |

`relay.acme.dev` 的模型与扫描明细：

- 38 个模型构成：31 个对话模型、3 个嵌入模型、4 个图像模型；其中 4 个已停用、3 个为新增模型（`gemini-3.3-flash`、`gpt-6.2`、`deepseek-v4-lite`）、1 个上游已下线（`llama-3.3-70b`）。
- 2 个探测失败项：`gemini-3.2-pro` 返回 `403`（模型未对该密钥启用），`glm-5` 发生 `30 s` 超时。
- 状态原因按 34 个已启用模型统计，写作 `"2 of 34 models failed the last test"`，由 `fixtures/rule-conformance/provider-status.json` 校验。
- 扫描证据样例：针对 `https://relay.acme.dev` 与掩码密钥 `sk-…7f3c`，包含 `identify`、`models`、`routes`、`balance`、`key` 五阶段，`/api/status` 识别出 `new-api 0.9.7` 与 `quota_per_unit 500000`。真实服务商扫描与测试台会发起请求并消耗 token。

模型对外引用格式为 `服务商名/模型ID`，备用链测试夹具使用 `provider_id/model`：

| 主模型 | 第一顺位备用 | 第二顺位备用 |
| --- | --- | --- |
| `prov_deepseek/deepseek-v4-flash` | `prov_moonshot/kimi-k2.6` | — |
| `prov_deepseek/deepseek-v4-pro` | `prov_moonshot/kimi-k2.6` | `prov_anthropic/claude-sonnet-5-5` |

### 3.6 本地网关、客户端与调用日志

| 项目 | 标准值 |
| --- | --- |
| 监听地址与状态 | `http://127.0.0.1:4141`，运行 3h 12m，自启开，LAN 关，开启令牌 |
| 捕获策略 | `errors_only`，请求与响应体保留 7 天 |
| 今日汇总 | `1,284` 请求，`37` 失败，`2.41M` 输入 / `318k` 输出 token，约 `$4.82` |

三个网关客户端样例：

| 客户端名称 | 运行时 ID | 默认模型 | 令牌掩码显示 | 今日请求 | 最后活动 |
| --- | --- | --- | --- | ---: | --- |
| `Claude Code` | `client_claude_code` | `DeepSeek/deepseek-v4-pro` | `pdk_c_••••9d2f` | 842 | 2 分钟前 |
| `Codex` | `client_codex` | `Anthropic/claude-sonnet-5-5` | `pdk_c_••••41ab` | 311 | 14 分钟前 |
| `Zed` | `client_zed` | `DeepSeek/deepseek-v4-flash` | `pdk_c_••••c07e` | 131 | 1 小时前 |

六条调用日志样例：

| 时间 | 客户端 | 请求模型 | 实际目标 | 协议 | 状态 | 备注 |
| --- | --- | --- | --- | --- | ---: | --- |
| `14:32:08` | `Claude Code` | `DeepSeek/deepseek-v4-pro` | `deepseek-v4-pro` | Messages | 200 | TTFT `412 ms`，总 `15.4 s`，`18,204`/`912` token，`$0.0231` |
| `14:32:01` | `Claude Code` | `DeepSeek/deepseek-v4-pro` | `deepseek-v4-pro` | Messages | 429 | `retry-after 2`，等待一次后成功返回 |
| `14:31:47` | `Codex` | `Anthropic/claude-sonnet-5-5` | `claude-sonnet-5-5` | Responses | 200 | TTFT `690 ms` |
| `14:31:20` | `Zed` | `DeepSeek/deepseek-v4-flash` | `deepseek-v4-flash` | Chat | 200 | TTFT `233 ms` |
| `14:30:55` | `Claude Code` | `DeepSeek/deepseek-v4-pro` | `kimi-k2.6` | Messages | 200 | 故障转移，TTFT `1.1 s`，总 `3.2 s`，`17,950`/`112` token，`$0.0094` |
| `14:28:40` | `Zed` | `DeepSeek/deepseek-v4-flash` | `deepseek-v4-flash` | Chat | 500 | 上游返回错误 |

调用详情抽屉对应记录 `rq_9c41e0b7`（`14:30:55`）：首次尝试 `deepseek-v4-pro` 在 `148 ms` 后返回 `429` 与 `retry-after 2`，第二次故障转移至 `kimi-k2.6` 并返回 `200`。

时序瀑布各段为 queue `3 ms`、Connect + TLS `49 ms`、wait `880 ms`、首 token `20 ms`、stream `2,100 ms`，合计 `3,200 ms`。

### 3.7 对话录制脚本与原型评审态

| 项目 | 标准值 |
| --- | --- |
| 项目文件夹与分支 | `~/me/SpanBay`，分支 `main` |
| 当前打开的对话 | `ses_open`，标题 `429s from the gateway`，推理强度 `low` |
| 附件 1 | `gateway-429.png`：`183,204 B`，尺寸 `1440×900` |
| 附件 2 | `gateway-log-1106.json`：`214,016 B` |
| 工具执行轨迹 | 思考 6 s、读 `router.rs`、查日志、搜 3 源、改 +18 −4、跑测试与审批 |
| 其余对话列表 | `ses_compare` 等 6 条（含置顶 `Gateway failover rules`） |
| MCP 服务器 | `github`（14 工具）、`filesystem-docs`（4 工具）、`linear`（缺令牌） |
| 技能（3 个） | `rust-review`、`changelog-writer`、`api-test-author` |
| 原型触发态（`/`） | `slash`、`slash-filter`、`slash-nomatch`、`chips` |

- 用户提问原文：网关这两天老是 429，日志在附件里，截图是 Claude Code 那边的报错，帮查是上游限流还是 router 熔断太敏感。
- 其余 6 条对话标题：`Compare TTFT across relays`（`ses_compare`）、`Summarise today's request trace`、`Write assertions for /invoices`、新 relay 为什么没有余额接口、`Mock the refunds API`、`Gateway failover rules`（置顶）。
- 原型 `?chat=` 会话与协作态：会话态含 `welcome`、`running`、`turn`、`review`、`shell`、`approval`、`plan`、`question`；协作态含 `subagents`、`todos`、`cost`、`error`、`history`、`hover`、`composer`、`legend`。
- 原型 `@` 触发态：`at`、`at-files`、`at-folder`、`at-loading`、`at-empty`、`at-nodir`。

`gateway-log-1106.json` 仅含 `{"requests":412,"failed":37}` 摘要。

### 3.8 AI 请求与测试台样例

- AI 请求：服务商 `DeepSeek`、模型 `deepseek-v4-flash`、Chat Completions、流式开。system 为 `"You are a terse assistant."`，user 为 `"Reply with the single word pong."`。
- AI 回复结果：回复 `"pong"`，TTFT `233 ms`、总计 `612 ms`、`9` 输入 / `2` 输出 token、费用 `¥0.00002`。
- 三模型对比运行：`deepseek-v4-flash`（`233 ms`）、`kimi-k2.6`（`520 ms`）与本地 `qwen3-coder:30b`（`38 ms`）。
- 测试台：服务商 `relay.acme.dev`，副标题 `"Last run 36/38 ok"`，在 38 个模型中展示 12 行，检查列包含 `Connectivity`、`Auth`、`Chat`、`Stream TTFT`、`tok/s`、`Tools`、`JSON schema`、`Vision`、`Reasoning` 与 `Cache`。

## 4. 数据一致性约束

| 约束项 | 校验要求 |
| --- | --- |
| 工作区与请求 | `ws_billing`、4 文件夹、6 行请求、3 环境、Staging 10 变量与 Production 确认一致 |
| Mock、Flow 与网关 | 3 台 Mock、Flow 5 行、6 服务商、2 备用链、`[842,311,131]` 与 6 条日志一致 |
| 引用完整性 | 备用链、网关客户端与调用日志引用的模型均存在于对应服务商集合，且各类 ID 全局唯一 |
| 凭据掩码格式 | 所有机密变量值恒为空字符串，所有客户端令牌显示值匹配正则 `^pdk_c_••••[0-9a-f]{4}$` |
| 数字与金额格式 | `2.41M`、`318K`、`241万`、`31.8万`；`$0.0010`、`$0.0094`、`$12.4000` |
| 瀑布耗时加和 | 故障转移日志行 `rq_9c41e0b7` 的各阶段时序宽度之和等于总时长 `3,200 ms` |
