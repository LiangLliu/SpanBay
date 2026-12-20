# 系统架构与 Crate 边界

SpanBay 运行在单一原生 Rust 桌面进程内，由 GPU 渲染壳层 `spanbay-gpui`、无界面依赖的桌面宿主 `spanbay-desktop` 以及业务核心 `spanbay-core` 组成。进程内部同时管理本地 HTTP 监听器、出站网络执行器与外部子进程，各子系统持有独立的异步运行时与取消树。

## 1. 系统上下文与信任边界

```mermaid
flowchart LR
  U[用户] --> UI[GPUI 渲染壳层<br/>spanbay-gpui]
  UI -->|进程内强类型调用| DH[桌面宿主<br/>spanbay-desktop]
  DH --> APP[组合根与应用服务<br/>spanbay-core]
  APP --> DB[(主 SQLite 与<br/>附着 .secrets 保险库)]
  APP --> FS[附件 / 工具输出 /<br/>编辑前快照 / 同步目录]
  APP --> NET[HTTP 与 LLM 上游]
  CLI[本地或局域网客户端] --> GW[本地网关]
  GW --> NET
  GW --> DB
  LOCAL[本地 API 调用方] --> MOCK[Mock 监听器]
  MOCK -->|可选代理与回调| NET
  APP --> AG[智能体工具宿主]
  AG --> SHELL[本地 shell 命令]
  AG --> MCP[外部 MCP 进程或服务]
```

跨入核心的数据与请求都经过显式校验：

- 进程内调用校验：界面层经强类型 Rust 结构体调用核心，核心在入口处重新核对对象归属、目标地址、权限规则与文件路径。
- 文件路径授权：视图层仅能通过原生文件对话框或拖放事件获得文件读取授权，智能体文件工具由 `PathGuard` 限制在绑定的项目文件夹内。
- 操作系统用户边界：工作区用于隔离 SpanBay 内部的集合、环境与历史，应用数据文件、shell 命令与 MCP 进程均以当前系统用户身份运行。
- 四类网络入口政策：用户主动发起的 API 调试、本地网关入站与转发、智能体网页工具以及服务商调用各自执行独立的网络与证书策略，详见[存储、安全与配置同步](storage-security-and-sync.md#5-网络ssrf-与证书策略)。

## 2. 四层架构与依赖规则

仓库按职责划分为四层，由 `cargo xtask check-arch` 在编译期与 CI 中强制检查：

| 层级 | 目录与 Crate | 核心职责与依赖边界 |
| --- | --- | --- |
| Layer 0 静态资产 | `tokens/`、`locales/`、`assets/` | 5 套 OKLCH 色板与 10 个明暗变体、14 个领域的双语词表、应用图标及 `assets/data/` 内置定义。 |
| Layer 1 业务核心 | `spanbay-core` 及 18 个核心 crate | 领域模型、SQLite、HTTP/Flow/Mock、LLM 网关、智能体与同步，无界面依赖。 |
| Layer 2 桌面宿主 | `spanbay-desktop` | 运行时、单实例锁、合帧流、OKLCH 主题、i18n 与状态机，禁引 `gpui*`。 |
| Layer 3 GPUI 壳层 | `spanbay-gpui` | `src/ui/` 封装组件原语，`src/views/` 渲染 11 个模块（单文件 ≤ 600 行）。 |

## 3. 工作区 21 个 Crate 的依赖 DAG

图中箭头表示调用方指向直接路径依赖：

```mermaid
flowchart TD
  GP[spanbay-gpui] --> DH[spanbay-desktop]
  DH --> C[spanbay-core]
  C --> Y[spanbay-app-sync] & G[spanbay-app-agent] & U[spanbay-app-llm] & P[spanbay-app] & X[spanbay-app-state]
  C --> A[spanbay-agent] & K[spanbay-agent-policy] & L[spanbay-llm] & W[spanbay-workbench] & E[spanbay-executor] & S[spanbay-store]
  C --> T[spanbay-attachments] & R[spanbay-response] & M[spanbay-model] & B[spanbay-base]
  Y --> G & U & P & X & L & S & M & B
  G --> U & P & X & A & K & L & E & S & T & R & M & B
  U --> X & L & S & M & B
  P --> X & A & L & W & E & S & T & R & M & B
  X --> A & L & W & S & T & M & B
  A --> K & L & S & T & M & B
  K --> M & B
  L --> O[spanbay-llm-ops] & D[spanbay-llm-domain] & Q[spanbay-llm-protocol] & S & T & M & B
  O --> D & Q & R & M & B
  W --> E & M & B
  S --> D & M & B
  D --> R & M & B
  E --> R & M & B
  Q --> M & B
  T --> B
  M --> R & B
```

### Crate 职责一览

| Crate | 主要职责与架构约束 |
| --- | --- |
| `spanbay-base` | 错误码注册表、脱敏与秘密接口、取消令牌、`DataDirs`、CA 缓存、SSRF 守卫、代理与日志。 |
| `spanbay-response` | 保留词法的 JSON 格式化、容错 XML/HTML 排版与统一 JSONPath 求值器（纯叶 crate）。 |
| `spanbay-attachments` | 内容寻址附件存储、MIME 嗅探与跨流 64 MiB 上限的 PDF 文本提取，无 SQLite 依赖。 |
| `spanbay-model` | 领域实体、纯工厂函数、生产环境方法守卫、URL 同步、设置注册表、凭据规则与协议枚举。 |
| `spanbay-llm-protocol` | Chat、Responses、Messages 与 Gemini 协议互转编解码及 8 MiB 上限 SSE 解析器。 |
| `spanbay-llm-domain` | 服务商与模型记录、预设表、纯探测规划、健康状态计算、计价优先级与模型目录结构。 |
| `spanbay-llm-ops` | 端点扫描、余额查询、`models.dev` 目录下载、抓包脱敏与带 SSRF 守卫的 HTTP 传输。 |
| `spanbay-store` | 唯一依赖 `rusqlite` 与编写 DDL 的仓储层：基线 schema、连接池、保险库与类型化事务。 |
| `spanbay-executor` | HTTP 变量渲染、认证注入、重试与重定向、Boa（`boa_engine`）脚本沙箱、断言与 OAuth 2.0。 |
| `spanbay-workbench` | 多格式集合导入导出、代码片段渲染、本地 Mock 引擎与 Flow DAG 并行波次调度器。 |
| `spanbay-llm` | 模型路由、密钥轮换与冷却、故障转移执行、探测运行器与基于 hyper 的本地网关。 |
| `spanbay-agent-policy` | 纯策略 crate：六层权限、`PathGuard`、敏感文件拦截、秘密检查、数据信封与主机出处。 |
| `spanbay-agent` | 智能体回合循环、固定顺序工具管线、MCP 客户端、技能加载、文件与 shell 工具、崩溃恢复及运行限制常量。 |
| `spanbay-app-state` | 组合根 `AppState`、设置服务、活动运行计数、单槽撤销暂存区与大响应内存缓存 `BodyStore`。 |
| `spanbay-app` | 工作区、集合、请求、环境、Flow、Mock 服务、历史、Cookie 与数据库维护用例。 |
| `spanbay-app-llm` | 服务商、扫描编排、探测持久化、本地网关生命周期、客户端令牌、接入指南片段、目录同步、余额与用量用例。 |
| `spanbay-app-agent` | 对话会话、智能体运行、运行看板、MCP 服务、技能、附件打开、联网搜索检测与工作台工具用例。 |
| `spanbay-app-sync` | 文件夹配置同步、预览比对、时间戳冲突判定与敏感字段剥离用例。 |
| `spanbay-core` | 两阶段启动与有序退出编排、跨领域 `ai_config_service` 聚合、对外统一门面与跨 crate 集成测试。 |
| `spanbay-desktop` | 无头桌面宿主、单实例锁、合帧流、系统通知与剪贴板、OKLCH 主题、编译期 `Tr` 多语言表及视图状态机。 |
| `spanbay-gpui` | GPUI 窗口壳层、组件适配层 `src/ui/` 与 11 个业务模块视图 `src/views/`。 |

跨 crate 的 `pub use` 重导出仅限 `spanbay-core/src/lib.rs`、`spanbay-llm/src/llm/mod.rs` 与 `spanbay-desktop` 的 `core` 门面。其余 crate 直接从定义处引用类型，保持路径唯一。

`spanbay-agent-policy` 仅依赖 `spanbay-model` 与 `spanbay-base`。`cargo xtask check-arch` 禁止该 crate 引入网络、数据库、LLM 或 Tokio 依赖。

## 4. 组合根、两阶段启动与有序退出

### 4.1 `AppState` 组合根

`spanbay-app-state` 中的 `AppState` 是基于 `Arc` 的可克隆状态句柄。它集中装配数据库句柄 `Db`、秘密存储、设置快照、LLM 与智能体运行时、同步运行时、Mock 管理器、历史写入器、取消注册表与 `BodyStore`。后台任务直接持有克隆后的 `AppState`，生命周期独立于发起调用的界面视图。

### 4.2 两阶段启动流程

启动过程由 `spanbay-core` 划分为建窗前的同步准备阶段与窗口可见后的异步收尾阶段：

1. 第一阶段先用 `File::try_lock` 对 `spanbay.lock` 加独占建议锁；若锁已被占用，立即弹窗提示并以 `0` 退出。
2. 拿到锁后依次打开诊断日志与 SQLite，核对基线 schema 指纹，结算中断运行、待处理关卡与文件编辑日志，并在空文件库中建立默认工作区。
3. 第二阶段在窗口显示后异步执行：按进程账本收割遗留子进程，清理孤立凭据、附件、技能快照与过期工具输出。
4. 随后预热登录 shell 的 `PATH`，并启动网关自启、模型目录自动同步检查与余额刷新；异常记入日志并推入 `startup_notices` 横幅。

### 4.3 任务归属与有序退出

| 子系统持有者 | 管理的运行资源 | 停止与退出职责 |
| --- | --- | --- |
| 桌面异步运行时 | Tokio 运行时与阻塞线程池 | 协调关窗检查，将 SQLite 与文件 I/O 派发到阻塞池。 |
| 智能体运行时 | `RunRegistry`、关卡 `GateHold`、MCP、子进程组 | 经 `agent_work_stop` 挂起运行并保留关卡，关闭 MCP 与子进程组。 |
| Mock 管理器 | 惰性独立 Tokio 运行时、监听任务与回调客户端 | 停止端口监听，取消在途连接并冲刷命中历史。 |
| 网关管理器 | 独立 Tokio 运行时与 HTTP 连接任务 | 常规停止先排空在途请求，强制停止立即中断并释放端口。 |
| LLM 运行时 | 调用日志写线程、路由表与共享 HTTP 客户端 | 网关停止期间继续服务应用内调用，退出时排空日志队列。 |
| 同步运行时 | 带防抖的后台导出线程 | 跟随 `AppState` 生命周期，将暂停原因写入 `sync_export_files`。 |

窗口关闭按钮、`⌘Q` 与托盘退出统一走 `AppShell::handle_window_close_request` 与 `QuitMode::LastWindowClosed`。存在未保存草稿或活动任务时弹窗列出受影响项，空闲时写出草稿并调用 `shutdown_blocking()`。

Unix 下的 `SIGTERM` 与 `SIGINT` 经 `HostCommand::Terminate` 触发同一套有序关闭，第二次收到信号时立即退出。

## 5. 桌面宿主与界面状态边界

### 5.1 按需挂载与阻塞派发

`views/shell` 注册 10 个主导航模块与设置页，经 `ModuleHost` 在首次访问时实例化视图。切换模块仅隐藏当前视图，保留其内存状态与流订阅。阻塞型 SQLite 读写与文件操作经 `crates/spanbay-gpui/src/bridge` 派发至 Tokio 阻塞池，尚未开始执行即被新请求取代的读取任务会自动跳过。

### 5.2 合帧流、序号去重与虚拟化渲染

高频流式事件经带连续序号与回放环的通道传输：

- 约 33 ms 合帧批处理：`spanbay-desktop` 的 `CoalescingSink` 将高频增量按约 33 ms 帧间隔合并后再唤醒 GPUI，并在信封上保留覆盖的序号区间。状态切换与终态事件使用 `with_bypass` 立即冲刷待发增量。
- 会话流重同步：`ChatThreadState` 按运行跟踪 `seq` 基线。检测到序号缺口时在 1,024 条上限内暂存后续事件并重读快照，`finish_resync` 保留已加载的早期消息分页后重放尾部缓冲。流断开后依次按 1 秒、3 秒、9 秒退避重连，随后显示降级横幅并每 60 秒重试一次。
- 回合缓存与大响应渲染：`TurnViewCache` 按 `messages_version` 缓存当前活动回合之前的已完成回合，流式增量到来时只重建尾部回合。超过 1 MiB 的 HTTP 响应体存入 `BodyStore`，由原生 Rope 编辑器按可见行窗口渲染。
- 树级运行槽位：智能体父运行及其派生的子智能体与运行看板节点共享同一个顶层并发槽位与费用账本。整棵运行树全部停在人类关卡上等待用户操作时，自动释放顶层并发槽位。

### 5.3 本机 JSON 状态与持久草稿

界面布局偏好 `ui_state.json` 与对话输入草稿 `chat_drafts.json` 由 `spanbay-desktop` 以 `0600` 权限原子写入数据目录。请求标签草稿由核心按工作区存入 SQLite。

关闭 `general.restore_session` 时，启动跳过恢复上次的工作区、模块、环境与干净标签页，但始终恢复未保存的请求草稿。草稿中的未保存代理口令在落盘时掩码，恢复后标记 `proxy_password_lost` 并提示重新输入。

## 6. 设置模型与注册表

设置按 10 个领域分区定义在 `spanbay-model` 中，涵盖 `general`、`appearance`、`editor`、`network`、`data`、`mock`、`ai`、`shortcuts`、`sync` 与 `advanced`，每个已保存分区在 `app_settings` 表中存为一行完整 JSON 对象：

- 稀疏补丁与注册表校验：更新请求采用稀疏 JSON 补丁，仅允许修改已在分区 schema 中登记的字段，保存时合并写出整个分区对象。读取时缺失字段自动回退到代码默认值，因此修改代码默认值仅作用于尚未保存过该分区的数据库。
- 事务写入与快照发布：保存设置时先执行字段范围与跨对象引用校验，随后在同一 SQLite 事务内写入 `app_settings` 行与保险库中的代理口令，最后向内存订阅者发布新快照。
- 即时生效与重启生效：主题、字号、超时、代理选路与智能体权限在快照发布后立即生效。修改运行中 Mock 服务的端口或路径前缀，以及修改运行中网关的监听范围，会标记该服务需重启生效，保持当前连接不断开。
- 仅留本机的安全字段：网关局域网监听、令牌开关、额外主机、TLS 校验、代理地址、数据保留期、智能体默认权限与费用上限均标为本机专有。文件夹同步在导入与导出时都会跳过这些字段。
