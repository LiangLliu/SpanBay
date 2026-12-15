# AGENTS.md

写给在本仓库工作的编码智能体：架构边界、核心约束与验证命令。

## 项目概览

SpanBay 是纯 Rust 本地优先的桌面 API 工作台、LLM 网关与编码智能体宿主。应用基于 Rust 2024、GPUI 与 `gpui-kit` 构建，无账号、云同步、遥测、WebView、IPC 或 Node.js 运行时。

仓库文档使用中文编写，源码注释使用英文编写。从 `docs/README.md` 进入，修改代码前先读 `docs/architecture/system-and-crates.md`、`docs/architecture/storage-security-and-sync.md` 与 `docs/reference/development.md`。

源码、测试与实际运行输出定义当前实现，`docs/overview.md`、`docs/workbench/` 与 `docs/ai/` 定义产品与架构契约。两者冲突时先判断是代码缺陷、文档滞后还是需求缺口，不要直接用现状降低验收要求。

## 常用命令

```bash
# 启动与构建（调试构建写 com.spanbay.desktop.dev，与发布版数据隔离）
SPANBAY_DATA_DIR="$(mktemp -d)" cargo run --locked -p spanbay-gpui   # 临时空库启动
cargo run --locked -p spanbay-gpui                                     # 调试数据目录启动
cargo build --release -p spanbay-gpui --locked                         # 发布构建 -> target/release/spanbay
cargo xtask bundle                                                      # 组装 macOS .app / Linux 分发包

# 检查套件（与 CI 保持一致）
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo test -p spanbay-gpui --features test-support --locked            # 无头 GPUI 集成测试
cargo deny check advisories bans sources
RUSTDOCFLAGS="-D warnings -A rustdoc::private_intra_doc_links" cargo doc --workspace --no-deps --locked --document-private-items   # 修改 rustdoc 或注释后运行
cargo xtask check-arch                                                  # 4 层架构依赖与视图行数检查
cargo xtask check-i18n                                                  # locales/ 中英键对齐、占位符与排版检查
cargo xtask check-tokens                                                # tokens/tokens.json 色域、对比度与原型 CSS 同步
cargo xtask gen-tokens-css                                              # 重新生成 prototype/styles/tokens.css
cargo xtask check-version                                               # Cargo.toml 版本号校验
cargo xtask docs                                                        # 文档链接、锚点、路径、运行限制表与文风检查
```

按目标运行单个测试：

```bash
cargo test -p spanbay-desktop --locked                                 # 无头桌面宿主与 Reducer 测试
cargo test -p spanbay-gpui --features test-support --locked -- --nocapture
cargo test -p spanbay-app --locked <名称片段>                           # 单个 crate 内按名称过滤
cargo test -p spanbay-core --test rule_conformance --locked            # 跨 crate 规则一致性集成测试
```

按改动范围执行的最小检查集（完整矩阵见 `docs/reference/development.md`）：

- 单个 crate：先跑 `cargo test -p <crate> --locked`，提交前补齐 workspace 格式、静态检查与全量测试。
- 桌面宿主与状态机：`cargo test -p spanbay-desktop --locked` 加 `cargo xtask check-arch`。
- GPUI 视图、交互与主题：先更新 `prototype/`，再跑 `node --check prototype/js/*.js`、`cargo test -p spanbay-gpui --features test-support --locked`、`cargo xtask check-arch` 与 `cargo xtask docs`。
- 色板与多语言词表：`cargo xtask check-tokens` 加 `cargo xtask check-i18n`。
- 启动、数据库 schema、Mock、网关与秘密存储：编译 release 后运行 `scripts/smoke.sh target/release/spanbay`。若二进制比源码旧，第一步会因 schema 指纹不匹配报错，需先重新编译。

## 架构与分层

### 四层结构

四层边界由 Cargo 依赖图与 CI 中的 `cargo xtask check-arch` 共同守护：

1. Layer 0：包含 `tokens/tokens.json`、`locales/<area>/{en,zh-CN}.json`、`assets/icons/` 与 `assets/licenses/`。
2. Layer 1：`crates/` 下 19 个核心 crate 经 `crates/spanbay-core` 导出，开启 `#![forbid(unsafe_code)]` 且无 UI 依赖。跨 crate 的 `pub use` 只在 `spanbay-core`、`spanbay-llm` 与桌面 `core`，接入指南只生成配置片段。
3. Layer 2：`crates/spanbay-desktop` 负责 Tokio 运行时、单实例锁、合帧通道、OS 服务、OKLCH 主题、嵌入式 i18n、JSON 持久化与无头 Reducer。它禁止直接依赖 `gpui*`、`tauri*` 或 `objc2*`。
4. Layer 3：`crates/spanbay-gpui` 产出二进制 `spanbay`。仅 `src/ui/` 与 `src/app/` 启动代码可引入 `gpui_kit::component::*`。`src/views/**` 只经 `crate::ui::*` 与 `crate::bridge::*` 访问状态，单文件非测试代码 ≤ 600 行。

### Rust 工作区依赖图

箭头代表“调用方 → 直接依赖”：

```text
spanbay-gpui → spanbay-desktop → spanbay-core（运行时装配、跨领域聚合、门面与集成测试）
spanbay-core → app-sync, app-agent, app-llm, app, app-state, agent, agent-policy, llm, workbench, executor, store, attachments, response, model, base
app-sync → app-agent, app-llm, app, app-state, llm, store, model, base
app-agent → app-llm, app, app-state, agent, agent-policy, llm, executor, store, attachments, response, model, base
app-llm → app-state, llm, store, model, base     app → app-state, agent, llm, workbench, executor, store, attachments, response, model, base
app-state → agent, llm, workbench, store, attachments, model, base（组合根 AppState、设置、运行计数、撤销暂存与正文缓存）
agent → agent-policy, llm, store, attachments, model, base     agent-policy → model, base（权限、路径、秘密与信封的纯策略）
llm → llm-ops, llm-domain, llm-protocol, store, attachments, model, base
llm-ops → llm-domain, llm-protocol, response, model, base     workbench → executor, model, base
store → llm-domain, model, base     llm-domain → response, model, base
executor → response, model, base     llm-protocol → model, base     attachments → base
model → response, base     response → (leaf)
```

### 存储、执行与安全规则

- SQLite 封装在 `spanbay-store`：全工作区只有该 crate 直接依赖 `rusqlite`。DDL 与全部 SQL 读写位于 `workspace::*`、`agent::*`、`secrets::*` 与 `llm::{store,catalog}::*` 自由函数中，读函数接收 `&Connection`，写函数接收 `&Tx`。
- 连接池与连接初始化：连接经 `Db::conn()` 借出为 `DbConn`。文件库用空闲上限 8 的连接池，内存库用单连接，归还时回滚遗留事务。`db::configure` 设 5 秒 `busy_timeout`、WAL 与 `secure_delete = FAST`，附着 `vault`，设 64 条语句缓存并注册 `pd_unicode_casefold`。
- 单一基线 schema：`db/schema.rs` 在单事务中建出完整表结构，把指纹 `CURRENT_SCHEMA_VERSION` 写入 `user_version`。启动时若非空库指纹不符，`Db::open_or_set_aside` 会把主库、`.secrets`、WAL/SHM 与 `attachments` 改名为 `.bak-<UTC时间>`，再新建空库。
- 类型化写事务 `Tx`：仅由 `spanbay_store::write` 创建，自动提交连接上跑 `BEGIN IMMEDIATE`，事务内用 savepoint 嵌套。`read` 开启只读快照，快照内调 `write` 返回 `WriteInReadTransaction`。
- 禁止持连接跨 `.await`：`AppState`、`LlmRuntime` 与 `SqliteSecretStore` 共用同一 `Db`。用例经 `db()` 或 `db_blocking()` 取一次连接向下传，`DbConn` 受 clippy `await-holding-invalid-types` 拦截。内存库同线程二次借用报 `NestedBorrow`。
- 并发写入、乐观锁与压缩等待：写操作在 SQLite 内按 5 秒忙超时排队；在线 `VACUUM` 最多等待在途写者 60 秒，压缩期间其他写者最多等待 5 秒忙超时。保存环境、全局变量、全局配置、全局变量库、集合、文件夹、请求、服务商与密钥时核对版本号，冲突时返回 `Conflict`（`stale_write`）。
- 明文秘密保险库：秘密值存于主库旁的 `<db>.secrets`，Unix 权限为 `0600`，`secure_delete = ON`。代码与文案均如实描述其为明文 SQLite 保险库。
- HTTP 与 AI 执行管线：请求发送、草稿、集合运行、流程与智能体 `send_request` 共用 `app/execution_service` 与 `executor`；AI 服务商目标走 `app/ai_run_service`。流程采用 `Persistence::HistoryOnly`，写历史而隔离内存 Cookie。取消只停后续步骤，已提交变量与远端副作用保留。
- 独立服务器运行时：Mock 管理器与本地网关管理器各有一个两线程 Tokio 运行时。网关校验顺序、同协议直通与跨协议转换见 `docs/ai/providers-and-gateway.md`。
- 信任边界与六层权限：外部输入、导入内容、网络响应、模型输出与 MCP 结果均需核心重新校验归属、目标、权限与路径。智能体权限按硬阻止 → 规则阻止 → 强制询问 → 范围允许 → 单工具允许 → 模式默认顺序判定，见 `docs/ai/agent-and-boards.md`。
- 内存流式通道：对话、调用日志、流程与集合运行经 `spanbay-desktop` 的 `ChannelSink` 与 `CoalescingSink` 传输，由 `ChatThreadState` 负责序号去重与缺口重读。
- Lint 纪律：开启 `unsafe_code = forbid`；`unwrap_used`、`expect_used`、`panic`、`todo`、`unimplemented`、`unreachable`、`dbg_macro` 与 `print_stderr` 设为 `deny`，日志走 `spanbay_base::logging::log_line`。

### `xtask` 自动化门禁

- `cargo xtask check-arch`：校验四层依赖隔离，禁止 `spanbay-store` 以外直接依赖 `rusqlite` 或在产品代码中写 DDL，并确保 `spanbay-agent-policy` 不直接依赖网络、数据库、模型或 Tokio。
- 视图与安全守卫：`check-arch` 同时检查余额模块统一用 `spanbay_base::secrets` 脱敏，校验 `dynamic_variable_names()` 分支一致，并限制 `crates/spanbay-gpui/src/views/` 单文件 ≤ 600 行且不直接引用 `gpui_kit::component`、`store`、`tokio` 或 `.db()`。
- `cargo xtask check-i18n`：检查 `locales/` 下 14 个域的中英键集合、占位符、复数格式与中英间距，拦截虚假加密文案与视图硬编码文案。
- `cargo xtask check-tokens`：校验 `tokens/tokens.json` 中 4 套色系 8 个变体的 OKLCH 色域、WCAG ≥ 4.5 对比度及原型 `tokens.css` 同步状态。
- `cargo xtask docs`：校验文档相对链接、标题锚点、章节引用、反引号仓库路径、Rust 测试函数名、`docs/ai/agent-and-boards.md` 中的规范运行限制表与中文技术写作规范，并拦截源码中的文档章节号引用。

## 工程与性能准则

- 界面改动先改原型：涉及布局、交互流程、浮层弹窗、导航或视觉样式的改动，先更新 `prototype/` 离线原型，再修改 `crates/spanbay-gpui`。
- 复用原语与成熟库：GPUI 视图复用 `crates/spanbay-gpui/src/ui/` 原语与 OKLCH 令牌。实现通用功能前先查 `Cargo.lock` 已有依赖，如 `sha2`、`hmac`、`md-5`、`chrono`、`memchr`、`similar`、`ignore`、`globset` 与 `gpui-kit`；仅在第三方库无法满足硬性安全上限时自研。
- SQLite 语句缓存：固定形状的高频 SQL 使用 `prepare_cached`，每连接缓存 64 条。动态拼接 `WHERE`/`IN` 的查询使用 `prepare` 以免挤占缓存。
- 热路径零冗余拷贝：流式扫描与字节处理优先使用 `memchr`、移动语义与合帧通道，性能结论需附同会话实测数据。
- 高信噪比测试：测试聚焦可观测契约、边界条件、错误分支与安全规则，不写跨层纯转发测试、默认值回显测试或永真断言。

## 测试与环境安全

- 切勿调大全局测试超时；机器负载高时缩小测试过滤范围或降低并发数。
- 切勿使用 `pkill` 或 `killall` 终止非本会话启动的进程，只清理自己启动的作业或 PID。
- 遇到 `"Too many open files"` 时不要并行叠跑多个测试或构建，也不要调高全局 `ulimit`。
- 手工启动桌面端或运行冒烟脚本时，务必将 `HOME` 与 `CFFIXED_USER_HOME`（Linux 另含 `XDG_*`）指向同一个 `mktemp -d` 临时目录，严禁触碰真实的用户数据目录 `~/Library/Application Support/com.spanbay.desktop`。
