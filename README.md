# SpanBay

SpanBay 是本地优先的桌面 API 工作台、LLM 网关与编码智能体宿主。

你可以在同一个原生窗口里调试 HTTP、GraphQL 与 AI 请求，启动本地 Mock 服务，编排多步流程，检索历史并管理环境变量。在 AI 侧，应用支持接入多家 LLM 服务商，开启本地网关连接 Claude Code、Codex 与 Zed，并在对话中驱动智能体读写代码与调度看板。

全部工作区数据、历史与配置都保存在这台电脑的 SQLite 数据库和本地文件中。应用基于纯 Rust 2024 与 GPUI（`gpui-kit`）原生 GPU 渲染构建，无需账号、云同步、遥测、WebView、IPC 或 Node.js 运行时。

## 平台与构建前提

- 当前版本 `0.1.0`，从源码编译并通过 `cargo xtask bundle` 打包。
- 支持 macOS 13.0 及以上版本，以及基于 X11/Wayland 与 Vulkan 的 Linux。Windows 不在 CI 构建与测试范围内。
- 工具链仅需 `rust-toolchain.toml` 固定的 Rust `1.100.1`（含 `clippy` 与 `rustfmt`）。Linux 另需安装 X11、Wayland、Vulkan、XKB 与 Fontconfig 开发包，详见[开发指南](docs/reference/development.md)。

## 快速开始

调试构建默认写入独立的 `com.spanbay.desktop.dev` 目录，与发布版数据隔离。若要用临时空库启动，可将 `SPANBAY_DATA_DIR` 指向新建的临时目录：

```bash
SPANBAY_DATA_DIR="$(mktemp -d)" cargo run --locked -p spanbay-gpui   # 使用临时空库启动桌面端
```

窗口打开后，可在「请求」模块导入 Postman、OpenAPI、HAR 或 cURL 集合，或直接新建请求并点击「发送」。

编译发布构建、组装当前平台分发包，并运行自带隔离目录的冒烟脚本：

```bash
cargo build --release -p spanbay-gpui --locked
cargo xtask bundle
scripts/smoke.sh target/release/spanbay
```

## 功能模块

| 模块 | 主要职责 |
| --- | --- |
| 请求 | 调试 HTTP、GraphQL 与 AI 请求，管理继承认证、前后置脚本、断言、代码片段与集合运行 |
| Mock 服务 | 启动本机回环 HTTP/1.1 服务，按 Mockoon 规则匹配响应，渲染模板、转发录制并记录流量 |
| 流程 | 编排顺序或有向无环图请求步骤，执行条件分支、变量提取、断言校验与失败重试 |
| 历史 | 统一查询请求、流程、集合运行、Mock 命中与智能体调用的往返记录及实时追踪 |
| 环境 | 管理全局配置、全局变量库、工作区环境、机密打码、Cookie、TLS 证书与生产发送守卫 |
| 对话 | 运行编码智能体，提供流式 Markdown、六层工具权限审批、文件改动审查、MCP 与技能 |
| 运行看板 | 为复杂对话建立多阶段节点依赖图，跟踪子智能体进度、人工确认关卡与单节点控制 |
| 服务商 | 配置服务商端点、多密钥轮换与冷却、模型能力探测、账户余额与模型测试台 |
| 本地网关 | 提供本机或局域网 LLM 代理、跨协议转换、备用路由、客户端令牌限额与接入配置片段 |
| 用量与日志 | 统计调用量、失败拆分、token、预估费用与首字延迟，并提供可筛选的调用日志 |
| 设置 | 管理通用、外观（4 套色系 8 个明暗变体）、代码与编辑器、快捷键、网络、同步与智能体配置 |

## 安全与使用边界

- 秘密值保存在主数据库旁的 `<db>.secrets` 保险库中，文件格式为明文 SQLite，Unix 权限为 `0600`。勾选包含凭据导出的文件同样为明文。
- 服务商扫描、能力探测与测试台会向上游发送真实网络请求，可能消耗 token 并产生费用。
- 本地网关使用明文 HTTP 协议。开启局域网模式后，客户端令牌在局域网内以明文传输。
- 本机打包的 macOS 应用未签名与公证，分发到其他机器时会被 Gatekeeper 拦截。

## 文档导航

完整文档目录见 [`docs/README.md`](docs/README.md)。在本仓库工作的编码智能体请先阅读 [`AGENTS.md`](AGENTS.md)。

## 许可证

SpanBay 采用 [MIT 许可证](LICENSE)。Rust 第三方依赖许可清单位于 `assets/licenses/rust.txt`。
