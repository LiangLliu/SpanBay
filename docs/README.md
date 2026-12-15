# SpanBay 文档中心

欢迎查阅 SpanBay 参考文档。若需了解项目概览、平台要求与快速启动命令，请先阅读仓库根目录的 [`README.md`](../README.md)。

## 按读者角色进入

- 使用 SpanBay：先按 [`../README.md`](../README.md) 启动应用，阅读 [`overview.md`](overview.md) 了解工作区与数据模型，再按模块查阅 [`workbench/`](workbench/requests-and-environments.md) 与 [`ai/`](ai/providers-and-gateway.md) 指南。
- 参与开发与维护：阅读 [`reference/development.md`](reference/development.md) 掌握构建模式与检查矩阵，动手修改代码前先读 [`architecture/system-and-crates.md`](architecture/system-and-crates.md) 与 [`architecture/storage-security-and-sync.md`](architecture/storage-security-and-sync.md)。
- 编码智能体：从 [`../AGENTS.md`](../AGENTS.md) 开始，其中汇总了工作区依赖图、`xtask` 门禁规则与改动触发命令。

## 任务导览表

| 想要了解的内容 | 对应文档 |
| --- | --- |
| 工作区、环境、对话、运行五级范围，保存语义，跨模块交接与性能目标 | [`overview.md`](overview.md) |
| HTTP/GraphQL/AI 请求、认证、脚本、断言、变量、环境、Cookie、证书与导入导出 | [`workbench/requests-and-environments.md`](workbench/requests-and-environments.md) |
| 本地 Mock 服务、有向无环图流程、集合运行以及历史与追踪查看 | [`workbench/mock-flows-and-history.md`](workbench/mock-flows-and-history.md) |
| LLM 服务商、密钥轮换、能力探测、目录定价、本地网关、接入指南与用量日志 | [`ai/providers-and-gateway.md`](ai/providers-and-gateway.md) |
| 编码智能体、六层权限、MCP、技能、运行看板、崩溃续跑与规范运行限制表 | [`ai/agent-and-boards.md`](ai/agent-and-boards.md) |
| 四层架构、21 个 crate 依赖图、启停生命周期、流式通道与设置注册表 | [`architecture/system-and-crates.md`](architecture/system-and-crates.md) |
| SQLite 基线 schema、`.secrets` 保险库、正文缓存、SSRF/代理/脱敏与文件夹同步 | [`architecture/storage-security-and-sync.md`](architecture/storage-security-and-sync.md) |
| OKLCH 视觉色板、状态形状、焦点与 `Esc` 层级、保存撤销确认与不可信内容渲染 | [`design/ui-and-interaction.md`](design/ui-and-interaction.md) |
| 覆盖 11 个模块与主题色板的离线交互原型 | [`../prototype/index.html`](../prototype/index.html) |
| 离线原型与 Rust 测试夹具共用的虚构演示数据契约 | [`design/content-bible.md`](design/content-bible.md) |
| 编译启动、数据隔离、改动触发矩阵、无头 GPUI 测试、压测、打包与故障排查 | [`reference/development.md`](reference/development.md) |
| 自动化冒烟脚本契约与发布前 21 项人工走查清单 | [`reference/smoke-checklist.md`](reference/smoke-checklist.md) |
| 中英文双语界面术语表与文案排版规则 | [`reference/glossary.md`](reference/glossary.md) |

## 文档结构说明

1. 全局概览（`overview.md`）：定义核心领域模型、五级数据范围、持久化边界、乐观并发、机密掩码、跨模块跳转规则与性能设计目标。
2. API 工作台（`workbench/`）：涵盖请求定义与执行、脚本沙箱、断言、环境变量、Mock 服务、多步流程、集合运行与历史追踪。
3. AI 网关与智能体宿主（`ai/`）：涵盖服务商管理、路由与故障转移、跨协议转换、网关安全、智能体对话、运行看板、手动续跑与运行资源限制表。
4. 系统架构（`architecture/`）：涵盖四层 crate 边界、组合根装配、SQLite 事务与连接池、明文保险库、网络安全守卫与文件夹配置同步。
5. 界面与交互设计（`design/`）：涵盖视觉语言、组件边界、键盘焦点、确认对话框、离线交互原型与演示数据契约。
6. 开发与参考（`reference/`）：涵盖维护者操作手册、发布前冒烟清单与双语术语标准。

## 事实与契约优先级

- 代码、自动化测试与实际运行输出决定系统的当前表现；参考文档定义目标行为、架构约束与安全边界。
- 当实现与文档出现分歧时，先按原因分类：属于实现缺陷的修复代码，属于设计演进的同步更新文档，属于需求缺口的补充规格说明。现有代码行为不会自动降低验收要求。
- [`../prototype/index.html`](../prototype/index.html) 作为视觉与交互参考，[`design/content-bible.md`](design/content-bible.md) 定义与 `fixtures/` 共享的虚构种子数据。功能验收始终在原生桌面构建与 Rust 测试套件上执行。
- `cargo xtask docs` 自动校验文档相对链接、标题锚点、反引号仓库路径、Rust 测试函数名、[`ai/agent-and-boards.md`](ai/agent-and-boards.md#run-limits-normative) 中的运行限制表以及中文技术文风。
