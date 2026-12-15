# 开发、验证与打包指南

开发与发版阶段的环境准备、数据目录隔离、`xtask` 门禁检查、无头测试、性能压测与问题排查均按以下流程执行。

## 1. 环境准备与数据目录隔离

Rust 工具链版本由仓库根目录的 `rust-toolchain.toml` 固定（包含 `clippy` 与 `rustfmt`）。整个桌面应用基于纯 Rust（`gpui` + `gpui-kit`）构建，编译与运行均免除 Node.js 依赖。

- Linux 系统依赖：需安装 X11、Wayland、Vulkan、XKB 与 Fontconfig 开发包，完整包名列表位于 `.github/actions/setup-linux-deps/action.yml`。
- 冒烟测试工具：`scripts/smoke.sh` 依赖 `sqlite3` 与 `curl`；在无显示器的 Linux 环境中还需 `xvfb-run` 与 `xdotool`（或 `wmctrl`）。

### 数据目录选择规则

启动应用前请先确认目标数据目录：

- 调试构建（`cargo run -p spanbay-gpui`）：默认写入系统应用支持目录下的 `com.spanbay.desktop.dev`，并在启动时向 `stderr` 打印 `INFO startup data directory: <路径>`。
- 发布构建（`target/release/spanbay`）：默认写入 `com.spanbay.desktop`。
- 环境变量覆盖（`SPANBAY_DATA_DIR`）：传入绝对路径时在调试与发布构建中均最高优先（相对路径与空字符串自动忽略），目录缺失时按 `0700` 权限新建。
- 发布构建手工隔离测试：手工启动发布二进制时，务必将 `HOME` 与 `CFFIXED_USER_HOME`（以及 Linux 下的 `XDG_*`）指向新建的 `mktemp -d` 临时目录，保护本机真实使用的 `~/Library/Application Support/com.spanbay.desktop` 目录。

常用开发与构建命令：

```bash
# 使用一次性临时空库启动调试构建
SPANBAY_DATA_DIR="$(mktemp -d)" cargo run --locked -p spanbay-gpui

# 使用默认调试数据目录（com.spanbay.desktop.dev）启动
cargo run --locked -p spanbay-gpui

# 编译发布版本二进制 -> target/release/spanbay
cargo build --release -p spanbay-gpui --locked

# 组装平台分发产物（macOS SpanBay.app / Linux 分发目录）
cargo xtask bundle
```

## 2. 工作区结构与门禁检查

### 2.1 四层工作区地图

| 路径或 Crate | 所属层级与核心职责 |
| --- | --- |
| `tokens/`、`locales/`、`assets/` | Layer 0：4 套 OKLCH 色系、14 域双语 JSON 词表、应用图标与许可清单。 |
| `spanbay-base` | Layer 1：错误码、脱敏契约、取消令牌、`DataDirs`、CA 缓存、SSRF 守卫、代理与日志。 |
| `spanbay-response` | Layer 1：保留词法的 JSON 格式化、容错 XML/HTML 排版与 JSONPath 求值器。 |
| `spanbay-attachments` | Layer 1：内容寻址附件存储（CAS）、MIME 嗅探与 64 MiB 上限 PDF 文本提取。 |
| `spanbay-model` | Layer 1：核心实体、工厂、生产守卫、URL 同步、设置注册表与凭据位置规则。 |
| `spanbay-llm-protocol` | Layer 1：多协议与 hub 互转编解码及 8 MiB 上限的增量 SSE 解析。 |
| `spanbay-llm-domain` | Layer 1：服务商与模型记录、预设表、纯探测规划、健康账本、计价与目录类型。 |
| `spanbay-llm-ops` | Layer 1：端点扫描、余额查询、目录下载、抓包脱敏与 SSRF 守卫传输。 |
| `spanbay-store` | Layer 1：唯一 SQLite 仓储 crate，含基线 schema、连接池、保险库与事务。 |
| `spanbay-executor` | Layer 1：HTTP 发送、重定向、重试、认证、Boa（`boa_engine`）沙箱、断言与 OAuth 2.0。 |
| `spanbay-workbench` | Layer 1：集合导入导出、代码片段渲染、Mock 服务引擎与 Flow DAG 调度器。 |
| `spanbay-llm` | Layer 1：模型路由、密钥轮换与冷却、探测执行器与本地网关。 |
| `spanbay-agent-policy` | Layer 1：六层权限评估、`PathGuard`、敏感文件规则、秘密检查与外部数据信封。 |
| `spanbay-agent` | Layer 1：回合循环、固定顺序工具管线、MCP 客户端、技能、文件/shell 工具与限额。 |
| `spanbay-app-state` | Layer 1：`AppState` 组合根、设置服务、活动运行计数、单槽撤销暂存与 `BodyStore`。 |
| `spanbay-app` | Layer 1：工作区、集合、请求、环境、Flow、Mock、历史、Cookie 与维护服务。 |
| `spanbay-app-llm` | Layer 1：服务商、扫描、探测、网关管理、客户端令牌、接入片段、目录、余额与用量。 |
| `spanbay-app-agent` | Layer 1：对话、智能体运行、运行看板、MCP、技能、附件打开与工作台工具服务。 |
| `spanbay-app-sync` | Layer 1：文件夹配置同步、预览比对、冲突判定与机密剥离服务。 |
| `spanbay-core` | Layer 1：启动与退出编排、跨领域 `ai_config_service`、统一对外门面与集成测试。 |
| `spanbay-desktop` | Layer 2：Tokio 运行时、`spanbay.lock`、合帧流、系统服务、主题、i18n 与状态机。 |
| `spanbay-gpui` | Layer 3：`src/ui/` 组件封装与 `src/views/` 11 个模块视图，单文件上限 600 行。 |
| `xtask` | 构建、门禁校验与打包工具（运行 `cargo xtask help` 查看子命令）。 |

生产代码禁止直接调用 `eprintln!`。工作区开启 `clippy::print_stderr` 拦截（测试模块豁免），所有运行诊断统一经 `spanbay_base::logging::log_line` 脱敏后写入 `<数据目录>/logs/spanbay.log`。

### 2.2 `xtask` 门禁子命令

| 命令 | 检查范围 |
| --- | --- |
| `cargo xtask check-arch` | 校验四层依赖方向、`spanbay-store` 独占 SQLite/DDL 与视图 600 行上限。 |
| `cargo xtask check-i18n` | 校验 `locales/` 下 14 域双语键对齐、占位符、中英间距、零死键与零硬编码。 |
| `cargo xtask check-tokens` | 校验 `tokens/tokens.json` 结构、OKLCH 色值解析与 8 套主题 WCAG 对比度。 |
| `cargo xtask gen-tokens-css` | 从 `tokens/tokens.json` 重新生成离线原型的 `tokens.css`。 |
| `cargo xtask check-version` | 校验工作区 `Cargo.toml` 与发布元数据的版本号一致性。 |
| `cargo xtask schema-fingerprint` | 计算主库与保险库基线 DDL 的 32 位指纹（`CURRENT_SCHEMA_VERSION`）。 |
| `cargo xtask docs` | 校验文档链接、锚点、路径、运行限制表与文风，并拦截源码中的文档章节号引用。 |

### 2.3 改动触发验证矩阵

执行 `cargo` 命令时保持单任务串行，且省略自定义 `CARGO_TARGET_DIR` 以复用增量编译缓存：

| 改动范围 | 必跑验证命令 |
| --- | --- |
| 单个 Rust crate | `cargo test -p <crate> --locked`，提交前跑全工作区三件套 |
| SQLite 基线 schema | `cargo test -p spanbay-store --locked`，再用新目录跑冒烟 |
| LLM 领域记录与规则 | `cargo test -p spanbay-llm-domain -p spanbay-store --locked` |
| 服务商预设余额适配器 | `cargo test -p spanbay-llm-domain -p spanbay-llm-ops` |
| 响应体格式化与 JSONPath | `cargo test -p spanbay-response -p spanbay-executor` |
| 智能体策略 | `cargo test -p spanbay-agent-policy`、`check-arch` |
| 桌面宿主与状态机 | `cargo test -p spanbay-desktop --locked`、`check-arch` |
| GPUI 视图与主题组件 | `cargo test -p spanbay-gpui --features test-support` |
| 离线交互原型 JS | `node --check prototype/js/*.js`、`docs` |
| 多语言词表（`locales/`） | `cargo xtask check-i18n`、`cargo test -p spanbay-desktop` |
| 颜色令牌（`tokens/`） | `gen-tokens-css`、`check-tokens` 与 `spanbay-desktop` 测试 |
| 启动、数据库、Mock、秘密、网关 | 发布构建后运行 `scripts/smoke.sh`，并走查 [`smoke-checklist.md`](smoke-checklist.md) |
| 文档与 `xtask` | `cargo xtask docs`、`cargo test -p xtask --locked` |
| Rustdoc 与源码文档注释 | 执行下方 `cargo doc` 检查命令（CI 在 Ubuntu 上执行） |

修改运行限额表时需额外运行 `cargo test -p spanbay-agent --locked`。修改 Rustdoc 或源码注释后运行：

```bash
RUSTDOCFLAGS="-D warnings -A rustdoc::private_intra_doc_links" cargo doc --workspace --no-deps --locked --document-private-items
```

全工作区标准验证三件套：

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

## 3. 测试准则、夹具与性能压测

### 3.1 Rust 测试编写准则

新增测试聚焦于三类契约：

1. 安全边界约束：SSRF 守卫、六层权限评估、`PathGuard` 路径越界与符号链接拦截、秘密脱敏、外部数据信封与保险库隔离。
2. 存储与线格式契约：SQLite 基线 DDL、乐观并发（`stale_write`）、导入导出格式互转与本地网关协议转码。
3. 业务逻辑主路径与错误路径：每个业务用例覆盖一条端到端正常路径加一条典型错误路径。

省略回显默认值、单纯测试参数转发或断言硬编码界面文案的冗余测试。表驱动测试统一采用普通 `for` 循环编写。

### 3.2 无头桌面与 GPUI 集成测试

- Layer 2 无头测试：`cargo test -p spanbay-desktop --locked` 在无窗口、无 GPU 环境下验证 OKLCH 主题、双语 `Tr`、`0600` 写入、命令面板排序、`CoalescingSink` 合帧与 `ChatThreadState` 状态机。
- Layer 3 无头 GPUI 测试：`cargo test -p spanbay-gpui --features test-support --locked` 在 `crates/spanbay-gpui/src/ui_tests/` 挂载 `AppShell`，验证 11 个模块、8 套主题与 20 个设置页，`TestBoundsRegistry` 每帧清空旧坐标。
- 共享测试辅助：提供 `spanbay_store::test_support` 的 `memory_db` 与 `memory_db_with_workspace`、`spanbay_model::test_support` 的名称往返断言，以及 `spanbay_base::test_support` 的 `MemorySecretStore` 与 `TempDir`。

### 3.3 跨模块一致性夹具（`fixtures/`）

仓库根目录的 `fixtures/`（含 `fixtures/rule-conformance/`）由 `crates/spanbay-core/tests/rule_conformance/` 校验。

`fixtures/snippet-cases.json` 中每个用例的 `request` 在加载时合并到顶层 `base_request`。`fixtures/factories-cases.json` 中带 `"$base": "<模板名>"` 的对象在加载时合并到 `$templates` 中的同名模板。

### 3.4 性能压测命令

- 10 MiB 响应体原生格式化压测（发布构建预算 ≤ 1.5 秒）：

```bash
cargo test -p spanbay-response --release --locked -- --ignored ten_mib --nocapture
```

- 本地网关直通与流式首包延迟测试：

```bash
cargo test -p spanbay-core --release --locked --test gateway_latency -- --ignored --nocapture
```

## 4. 打包与 CI/CD 管线

### 4.1 平台打包（`cargo xtask bundle`）

```bash
cargo build --release -p spanbay-gpui --locked
cargo xtask bundle
```

- macOS 产物位于 `target/release/bundle/SpanBay.app`，图标源文件存放在 `assets/icons/`。
- Linux 产物位于 `target/release/bundle/spanbay-linux/`，包含可执行文件、`.desktop` 启动器与图标。
- 依赖许可更新：`Cargo.lock` 变更后运行 `cargo about generate --frozen --fail -o assets/licenses/rust.txt about.hbs` 刷新 `assets/licenses/rust.txt`。

### 4.2 CI 与发布工作流

- `.github/workflows/ci.yml`：PR 按路径分流，并行执行 `xtask`、`cargo-deny`、双平台 `clippy`、`nextest` 与无头 GPUI 测试。合入主分支时跑双平台全量测试与 `scripts/smoke.sh`；勾选 `run_nightly` 时追加 10 MiB 压测、`cargo audit` 与 `cargo machete`。
- `.github/workflows/release.yml`：推送 `v*.*.*` 标签或手动预演时触发。核对版本号后并行构建 macOS 与 Linux 产物，执行 `scripts/smoke.sh`，生成 SHA-256 校验和并创建草稿 Release。

## 5. 常见故障排查

| 现象 | 原因与处理步骤 |
| --- | --- |
| 启动提示 `"SpanBay started with a new database"` | `user_version` 指纹不符，库与伴随文件已改名为 `.bak-<UTC>`；如需回退可改回原名。 |
| 启动时报错拒绝打开数据库 | 指纹不符的库文件改名失败；手动移走库与 `.secrets` 或用 `SPANBAY_DATA_DIR` 换目录。 |
| 启动弹窗提示 `"SpanBay is already running"` | 同目录已有进程持有 `spanbay.lock`；切到已有窗口或换 `SPANBAY_DATA_DIR` 启动。 |
| `scripts/smoke.sh` 拒绝启动 | 当前机器已有 `spanbay` 进程在运行；先正常退出该进程再执行冒烟脚本。 |
| `scripts/smoke.sh` 第一步报 schema 版本不符 | 发布二进制比源码陈旧；先重新编译 `spanbay-gpui` 发布版。 |
| 点击关闭按钮时弹出确认对话框 | 存在未保存修改或运行中的任务与服务；确认停止后退出，或点取消继续工作。 |
| 本地网关或 Mock 服务启动报端口冲突 | 端口被占用，或修改了 Mock 端口与前缀后未重启；换端口或重启该服务。 |
| `cargo xtask check-arch` 失败 | 检查四层依赖边界、视图是否直引 `gpui_kit::component`、文件超 600 行或测试位置。 |
