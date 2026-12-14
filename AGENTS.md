# AGENTS.md

写给在本仓库工作的编码智能体：架构边界、工程准则与验证规则。

## 项目是什么

SpanBay 是纯 Rust 本地优先的桌面 API 工作台与 AI 网关/智能体宿主（Rust 2024 + GPUI + `gpui-kit`，无账号、无云同步、无遥测、无 WebView、无 IPC、无 Node.js 运行时）。

文档用中文写，代码注释用英文。从 `docs/README.md` 进入；动手前先读 `docs/architecture.md`（机制与信任边界）和 `docs/development.md`（启动、检查命令、§2.4 的“改什么必须跑什么”触发矩阵）。代码、测试和真实运行输出定义“现在是什么”，`docs/product/PRD.md` 定义“应该做到什么”：两者冲突时先判断是实现缺陷、文档过期还是需求缺口，不要让现状自动降低验收要求。

## 常用命令

```bash
# 运行（调试构建写 com.spanbay.desktop.dev，不碰发布版数据）
SPANBAY_DATA_DIR="$(mktemp -d)" cargo run --locked -p spanbay-gpui   # 临时空库启动
cargo run --locked -p spanbay-gpui                                     # 调试数据目录启动
cargo build --release -p spanbay-gpui --locked                         # 发布构建 -> target/release/spanbay
cargo xtask bundle                                                      # 组装 macOS .app / Linux 分发包

# 检查（与 CI 一致）
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo test -p spanbay-gpui --features test-support --locked            # 无头 GPUI UI 集成测试
cargo deny check advisories bans sources
RUSTDOCFLAGS="-D warnings -A rustdoc::private_intra_doc_links" cargo doc --workspace --no-deps --locked --document-private-items   # 改 rustdoc 或注释后跑；CI 只在 Ubuntu 跑
cargo xtask check-arch                                                  # 4 层架构解耦与视图行数守卫
cargo xtask check-i18n                                                  # locales/ 中英键对齐、占位符与排版守卫
cargo xtask check-tokens                                                # tokens/tokens.json OKLCH 色域、WCAG 对比度与原型 CSS 同步
cargo xtask gen-tokens-css                                              # 从 tokens/tokens.json 重新生成原型 styles/tokens.css
cargo xtask check-version                                               # Cargo.toml 版本号校验
cargo xtask docs                                                        # 文档链接、章节引用、路径、PRD 运行限制与文风
```

单个测试：

```bash
cargo test -p spanbay-desktop --locked                                 # 无头桌面宿主与 Reducer 测试
cargo test -p spanbay-gpui --features test-support --locked -- --nocapture
cargo test -p spanbay-app --locked <名称片段>                           # 某个 crate 内按名称过滤
cargo test -p spanbay-core --test rule_conformance --locked           # 跨 crate 集成测试目标
```

改动后的最小检查集（完整矩阵见 `docs/development.md` §2.4）：

- 单个 crate：`cargo test -p <crate> --locked`，提交前再跑 workspace 三件套。
- 桌面宿主与状态机：`cargo test -p spanbay-desktop --locked` + `cargo xtask check-arch`。
- GPUI 视图、交互与主题：同步更新 `docs/design/prototype/` 后跑 `node --check docs/design/prototype/js/*.js` + `cargo test -p spanbay-gpui --features test-support --locked` + `cargo xtask check-arch` + `cargo xtask docs`。
- 色板与多语言：`cargo xtask check-tokens` + `cargo xtask check-i18n`。
- 启动、迁移、Mock、网关、秘密：release 构建后跑 `scripts/smoke.sh target/release/spanbay`。二进制比源码旧时第一步就会因 schema 版本不符失败，需要先重建。

## 架构

### 四层结构

四层边界由 Cargo 依赖图和 CI 里的 `cargo xtask check-arch` 强制：

1. Layer 0（资产与契约）：`tokens/tokens.json`（4 套 OKLCH 色系）、`locales/<area>/{en,zh-CN}.json`（14 域双语词表）、`assets/icons/`、`assets/licenses/`。
2. Layer 1（业务核心）：`crates/` 下 19 个 crate，对外经 `crates/spanbay-core` 门面，`#![forbid(unsafe_code)]`，不依赖 UI、窗口或 GPUI。按约定（D-391），跨 crate 的 `pub use` 只出现在 `spanbay-core`、`spanbay-llm` 门面与 `spanbay-desktop` 的 `core`，不受 xtask 检查。SpanBay 不读写任何第三方客户端的配置文件，接入只给可复制的配置片段（D-392）。
3. Layer 2（UI 无关桌面宿主）：`crates/spanbay-desktop`（`#![forbid(unsafe_code)]`），负责 Tokio 运行时、启停与单实例锁、流合帧、OS 服务、OKLCH 主题、嵌入式 i18n、原子 JSON 持久化和无头 ViewModel/Reducer。它不得直接依赖 `gpui*`、`tauri*`、`objc2*`，`rfd`/`arboard` 间接引入的 `objc2` 不算。
4. Layer 3（GPUI 渲染壳）：`crates/spanbay-gpui`（`#![forbid(unsafe_code)]`，产出二进制 `spanbay`）。只有 `src/ui/`（以及 `src/app/` 启动代码）能引入 `gpui_kit::component::*`；`src/views/**` 只经 `crate::ui::*` 和 `crate::bridge::*` 读 `spanbay-desktop` 状态、派发意图，单文件非测试代码 ≤ 600 行。

### Rust 工作区 DAG

箭头是“调用方 → 直接依赖”，这是有分支的 DAG，不是线性分层：

```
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

- SQLite 只在 `spanbay-store`：只有它直接依赖 `rusqlite`，DDL 与全部 SQL 读写是 `workspace::*`、`agent::*`、`secrets::*` 与 `llm::{store,catalog}::*` 下的自由函数，读收 `&Connection`、写收 `&Tx`。
- 连接一律经 `Db::conn()` 借出 `DbConn`：文件库用空闲上限 8、借出不限的连接池，内存库只有单连接，归还时回滚遗留事务。新连接统一在 `db::configure` 里设 5 秒 `busy_timeout`、WAL 与 `secure_delete = FAST`，附着 `vault`，设语句缓存 64 并注册 `pd_unicode_casefold`。
- 存储采用从头建立的单一基线（`db/schema.rs`）：新建库在单一事务中建出完整 schema，把基线 DDL（含 `vault` 列定义）的指纹 `CURRENT_SCHEMA_VERSION` 写进 `user_version`。指纹相同的库直接打开，不执行迁移，也不保留历史增量迁移步骤。
- `Tx` 只能由 `spanbay_store::write`（`db/tx.rs`）创建：自动提交的连接上 `BEGIN IMMEDIATE`，已在事务内时用 savepoint 嵌套。`read` 在一个快照里读，快照里调用 `write` 返回 `WriteInReadTransaction`。
- 指纹不同的非空库不打开：启动时连同 `.secrets`、两者的 `-wal`/`-shm`/`-journal` 与 `attachments` 目录改名为 `<文件>.bak-<UTC 时间>` 移到一旁，新建空库并通知备份位置（`Db::open_or_set_aside`）。
- `AppState`（`spanbay-app-state`）、`LlmRuntime` 与 `SqliteSecretStore` 共用同一个 `Db`，用例的入口是 `AppState::db()` 和 `db_blocking()`（文件库在阻塞线程池借自己的连接）。用例只取一次连接并向下传；连接与事务不跨 `.await`（`write`/`read` 闭包同步，`DbConn` 受 clippy `await-holding-invalid-types` 拦截）。内存库同线程二次借用返回 `NestedBorrow`。
- 没有进程内的全局写锁，写者在 SQLite 里排队：`VACUUM` 期间其他写者最多等 5 秒，超时报 `DatabaseBusy`。环境、Globals、集合、目录、请求、服务商与密钥的保存带上读到的版本，被别处先改过就报 `Conflict`（`stale_write`），不静默覆盖。
- 门面是 `spanbay_core::store`；`StorageError` 是存储层唯一的错误类型，LLM 路径上的数据库错误消息带 `sqlite storage error:` 前缀。
- `spanbay-store/src` 布局：连接与事务在 `db/{pool,tx,schema,maintenance,vault,functions}.rs`，另有 `error.rs`、`sql.rs`、`secrets.rs` 和 `test-support` 特性下的 `test_support.rs`；单元测试放 `<模块>/tests.rs`。
- 秘密值在主库旁的 `<db>.secrets`（以 `vault` 附着）。它是明文 SQLite，Unix 模式 0600；代码和文案都不能称它“加密”。
- HTTP 执行：Send/草稿/Runner/Flow/原生 `send_request` 共用 `app/execution_service` + `executor`；AI 服务商目标另走 `app/ai_run_service`。Flow 用 `Persistence::HistoryOnly`（写历史、不写响应 Cookie）。历史与 Cookie 不在同一事务，取消不回滚已提交的变量和远端副作用。
- Mock 管理器与网关管理器各自拥有独立的两线程 Tokio 运行时。网关的 Host/Origin 与令牌校验顺序、同协议直通与跨协议转码、“首个内容事件后锁定当前目标”这一提交点，见 `docs/architecture.md` §8。
- 信任边界：外部输入、导入内容、网络响应、模型输出、MCP 结果都不是授权，核心要重新验证对象归属、目标、权限与路径。智能体权限评估顺序固定（硬阻止 → 规则 Block → 强制询问 → 作用域 Allow → 单工具 Allow → 模式默认），Full access 不降低前三层（§11.2）。
- 长流（Chat、日志、Flow、Runner）直接走 `spanbay-desktop` 的类型化内存通道（`ChannelSink` / `CoalescingSink`）与有序回放；`ChatThreadState` 负责序号去重与缺口重读，无需 JSON IPC 序列化。
- Lint 策略：`unsafe_code = forbid`；clippy 对 `unwrap_used`、`expect_used`、`panic`、`todo`、`unimplemented`、`unreachable`、`dbg_macro`、`print_stderr` 设为 deny（测试内豁免，见 `clippy.toml`）。失败与提示走 `spanbay_base::logging::log_line` 写诊断日志，不用 `eprintln!`。

### 由 `xtask` 强制的仓库规则

- `cargo xtask check-arch`：验证 4 层 crate 的直接依赖隔离，识别 `package = …` 改名；除 `spanbay-store` 外任何 crate 不得直接依赖 `rusqlite`，产品代码（测试文件与 `#[cfg(test)]` 模块除外）不得写 DDL。
- `cargo xtask check-arch` 还要求 `spanbay-agent-policy` 不直接依赖 `reqwest*`、`rusqlite`、`spanbay-store`、`spanbay-llm*` 或 `tokio*`，权限、路径、秘密与信封的判定碰不到网络、数据库、模型和异步运行时（D-404）。
- `cargo xtask check-arch` 另检查余额代码（`spanbay-llm-domain` 的 `balance_state`、`spanbay-llm-ops` 的 `balance`）不自带脱敏规则、只用 `spanbay_base::secrets`，以及 `spanbay-model` 的 `dynamic_variable_names()` 与 `dynamic_variable` 的分支一致。
- `cargo xtask check-arch` 另拦截 `crates/spanbay-gpui/src/views/` 中直接引用 `gpui_kit::component`、`gpui_component::`、`spanbay_core::store`、`spanbay_desktop::core::store`、`core::store`、`core::{...store...}`、`spanbay_store::`、任何 `tokio` 路径、`.db()` 或 `.db_blocking()`；视图文件非测试代码 ≤ 600 行。
- `cargo xtask check-i18n`：`locales/` 下 14 域的 `en.json` 与 `zh-CN.json` 键完全对齐、占位符与复数一致、中英文间距合规，拒绝虚假的加密或系统钥匙串说法，并拦截视图里硬编码的中文与英文文案。
- `cargo xtask check-tokens`：`tokens/tokens.json` 中 4 套色系（8 变体）在 OKLCH 色域内、所有配对 WCAG 对比度 ≥ 4.5，且与原型 `tokens.css` 一致。
- PRD 运行限制表：标题、英文行键、值单元格和表后锚点句不能移动或改写，维护规则见 `docs/product/PRD.md` §6。
- 文档章节号：源码注释只引用 `docs/{design,development,architecture,product,decisions}.md` 的章节号与 `docs/decisions.md` 里的 `D-nnn` 与 §12 收录的旧编号。重排章节时保留编号。

### 平台与运行时

- macOS 面向 13.0+（Metal GPU 渲染），Linux 面向 X11/Wayland + Vulkan。Windows 不在 CI 构建或测试范围内，不要把 macOS/Linux 的结论外推过去。
- CI 在 Ubuntu 与 macOS 上跑全套纯 Rust 检查，另有 `cargo deny check advisories bans sources`。

## 工程与性能准则

- UI 改动先改原型：界面布局、交互流程、浮层/弹窗、导航或视觉元素的改动，必须先更新 `docs/design/prototype/` 离线原型（HTML / CSS / JS），再改 `crates/spanbay-gpui`。
- 原型与 GPUI 实现的视觉和交互保持一致：GPUI 侧复用 `crates/spanbay-gpui/src/ui/` 的语义原语与 OKLCH 色板令牌，不写散落的硬编码样式或一次性控件。
- 先用现成库：实现通用能力前先查 `Cargo.lock` 已有依赖（如 `sha2`/`hmac`/`md-5`、`chrono`、`memchr`、`similar`、`ignore`/`globset`、`gpui-kit`）。只有逻辑很小，或开源库满足不了硬性安全预算（如 PDF 跨流 64 MiB 总解压上限）时才自己实现，实现要有界，并在文档写明理由。
- SQLite：固定形状的高频查询用 `prepare_cached`（每连接缓存 64 条）；动态拼接 `WHERE`/`IN`、变体数可能超过缓存的查询用 `prepare`，避免 LRU 抖动。
- 流式与字节处理：优先 `memchr` 扫描、所有权移动与零拷贝合帧通道，热路径不多拷贝。
- 性能结论要有同会话实测数据，不凭估算报优化幅度。
- 测试只覆盖可观测的行为契约、边界条件、错误路径与安全不变量；不写跨层纯转发的重复测试、默认值或字面量回显测试和永真断言。

## 测试与环境守则

- 不要提高全局测试超时；机器忙时缩小范围或降低并发。
- 不要 `pkill`/`killall` 不是你启动的进程，只停自己启动的 job 或 PID。
- `cargo test` 报 “Too many open files” 时，不要叠跑多个套件或构建，也不要靠提高全局 `ulimit` 掩盖；测试自身已经有连接数和 harness 上限。
- 手工启动桌面应用或跑冒烟时必须用隔离数据目录：`HOME` 与 `CFFIXED_USER_HOME` 指向同一个 `mktemp -d`，Linux 另设 `XDG_*`，写法见 `docs/development.md` §4。绝不能动真实的 `~/Library/Application Support/com.spanbay.desktop`。`scripts/smoke.sh` 需要 `sqlite3` 与 `curl`，已有 `spanbay` 进程在运行时会拒绝启动。
