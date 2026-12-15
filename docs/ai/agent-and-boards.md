# 编码智能体宿主、对话与运行看板

「对话」（`⌘6`）与「运行看板」（`⌘7`）模块提供交互式编码智能体与多阶段有向无环图任务编排，核心实现在 `spanbay-agent`、`spanbay-agent-policy` 与 `spanbay-app-agent`。

---

## 1. 对话会话、上下文芯片与发送控制（`⌘6`）

### 线性消息序列与上下文封装

每条对话维护按序号（`seq`）递增的线性消息列表、所选模型、执行模式、对话说明（上限 2,000 字符）、可选的**项目文件夹**（`workspace_dir`）以及绑定的**工作区**与**环境**。模型写成 `服务商名/模型ID`，启用推理档位时加 `:档位` 后缀，如 `openai/gpt-6.1-sol:high`。
- 编辑与重试截断：编辑历史消息或重试某一轮会在单事务内截断后续消息并启动新运行，同时保留历史文件改动记录，仍可在右侧**审查面板**（`⇧⌘D`）中撤销。删除、编辑或重试消息均不回滚磁盘文件。
- `/` 与 `@` 输入触发补全：在行首、空白字符或 `(`、`[`、`{` 之后输入 `/` 或 `@` 会弹出最多 8 行的补全浮层：
  - `/`（动作与技能）：先列出 6 个快捷动作，再列出已安装技能（`SKILL.md`）。选中技能插入 `/skill-name` 芯片；发送时技能正文按 SHA-256 存入 `skill-snapshots/`，后续编辑 `SKILL.md` 不影响已发消息与提示缓存前缀。
  - `@` 提及补全：列出绑定文件夹下遵循 `.gitignore` 的普通文件与目录，单消息最多 20 项、单文件 ≤ 100 KiB、总计 ≤ 256 KiB，敏感文件走 `read_file` 审批。同时列出请求、历史、环境、流程、Mock 与对话 6 类对象（≤ 8 KiB）。
- 防伪造上下文分段存储：附加对象与「问智能体」交接内容（`ContextUse::AskAgent`）分段存于 `meta.contexts`，正文内的 `</context>` 转义为 `<\/context>`。这防止模型输出伪造上下文芯片，且交接内容中的网址不进 `SeenHosts`。

### 执行模式、待发队列与插队引导

对话底栏常驻 `+`、`/`、执行模式芯片、上下文占用环、模型与推理选择器及「发送 / 停止」按钮。按 `⇧⌘O` 在「自动批准只读」「每次询问」与「计划」三档间轮换，跳过需确认框的「完全权限」：
- 空闲或队列已暂停时：按 `↵`、`⌘↵` 或 `⇧⌘↵` 均立即发送。
- 运行进行中：按 `↵` 排队（上限 `QUEUE_MESSAGES = 5`），按 `⌘↵` 发送下一步生效的**引导**（Steer），按 `⇧⌘↵` **停止并发送**，按 `⌘.` 停止运行；输入框 `Esc` 只关浮层。审批等待期间 `⌘↵` 无动作，菜单提供「引导并取消这次批准」。
- 队列暂停条：用户主动停止、达到步数/费用/上下文上限或无可用模型时，待发队列进入暂停状态并显示整行暂停条，提供「继续发送」与「清空待发并发送」操作。

### 系统提示词组装与步骤边界压缩

系统提示词按固定顺序拼接以最大化提示缓存命中率：
`基础指令 → 节点职能模板 → 全局「我的说明」与对话说明 → 工具定义 → 执行模式 → 安全规则与看板开关 → 角色表 → 已附加技能 → 受信任项目说明（AGENTS.md 或 CLAUDE.md） → 已连接 MCP 服务器 → 环境状态块（固定在最末）`。

水位修剪与步骤边界上下文压缩：
- 每次运行按「当前会话从超限错误读到的窗口 → 模型目录窗口 → 默认常量 `UNKNOWN_WINDOW_TOKENS`（`128,000`）」确定上下文窗口。
- 估算输入 token 越过 `PRUNE_AT_PCT`（`50%`）且修剪可腾出至少 `10%` 窗口时，运行器修剪较早且 `> 8 KiB` 的工具输出，将脱敏全文存至 `tool-output/` 并留 `2,000 B` 预览。修剪豁免每路径最新一次 `read_file` 与控制工具，并保护最近 `2` 轮用户对话或 `4` 个工具步骤中较少的一段。
- 修剪后若估算输入 token 仍超过 `AUTO_COMPACT_PCT`（`85%`），运行器触发步骤边界摘要压缩，保留最近 `KEEP_RECENT_TURNS`（`2`）轮对话或 `4` 个工具步骤。
- 压缩切点严格落在工具步骤之间，绝不拆开同一个调用与其结果。历史转录稿总结后包入 `<compaction_summary>` 信封，末尾附上当前回合原始用户请求（最多 8,000 字符）；若上游仍超限则缩减工具结果预算重压一次，仍放不下则以「上下文已满」结束。
- 回合收尾与计费保护：到达最末步（`max_steps`）时禁用工具并要求模型总结已完成与剩余工作（`wrap_up_last_step`）。模型以 `Length` 结束时拒绝截断的工具调用 JSON，`run_probe` 花费按调用比例计入运行费用上限。

---

## 2. 六层权限策略与路径安全守卫

权限评估、路径守卫、秘密拦截、主机出处与外部数据信封集中在纯策略 crate `crates/spanbay-agent-policy` 中，`cargo xtask check-arch` 强制其零网络、数据库、模型与 Tokio 依赖。

### 固定六层权限评估顺序

每次工具调用均按以下六层顺序依次判定，并在审计行与审批卡上标明决定出处：

| 层级 | 名称 | 判定规则 |
| ---: | --- | --- |
| 1 | 硬阻止（`HardBlock`） | 拦截计划模式下的写工具、越界路径、未绑定工作台工具、越出看板 `writes` 的写入及策略读取失败 |
| 2 | 规则阻止（`ToolBlock`） | 匹配用户「阻止」工具策略或 `Block` 规则，排在询问前直接拒绝 |
| 3 | 强制询问（`ForcedAsk`） | 对敏感凭据文件、畸形命令、含秘密的 URL、未见远端主机、受保护环境请求及续跑重复副作用逐次询问 |
| 4 | 范围允许（`StoredRule`） | 仅在本对话或本文件夹生效的记住允许规则，每次匹配时重检复合命令与高风险目标 |
| 5 | 单工具允许（`ToolAllow`） | 工具级允许策略；高风险工具与未受信任 MCP 工具禁止设置整工具允许 |
| 6 | 模式默认（`ModeDefault`） | 按每次询问、自动批准只读或完全权限处理；完全权限仅维持到重启且保留前三层约束 |

强制询问与单工具限制细则：
- 敏感凭据文件：涵盖 `.env*`、`.git/config`、`.git-credentials`、`.npmrc`、`.pypirc`、`.netrc`、`.docker/config.json` 与 `*.pem`/`*.p12`/`*.pfx`，读写删移均触发强制询问。
  - 7 类 OpenSSH 私钥名（`id_rsa`、`id_dsa`、`id_ecdsa`、`id_ecdsa_sk`、`id_ed25519`、`id_ed25519_sk`、`id_xmss`，排除 `.pub`）同属敏感凭据文件。
- 受保护路径与繁忙目录：写 `.git/hooks`、`.cargo/config*`、`.claude/`、`.agents/`、`.cursor/`、`.husky/`、`.vscode/`、`.idea/` 及 shell/direnv 启动文件触发强制询问，其余 `.git/` 写入属 `HardBlock`。文件夹含后台进程或并行运行时触发 `folder_busy` 强制询问。
- 远端命令出处检查覆盖 `curl`、`wget`、`nc`、`ssh`、`scp`、远端 `rsync` 与 `git push`/`fetch`/`pull`/`clone`/`ls-remote`，遇到未在 `SeenHosts` 登记的主机、无显式主机或带代理/跳板参数时触发 `shell_remote` 强制询问。
- 禁止配置整工具允许（`ToolAllow`）的高风险工具包括 `shell`、`run_probe`、`send_request`、`create_request`、`delete_file`、`move_file` 以及未受信任的 MCP 工具。

### `PathGuard`、`SeenHosts` 与外部数据信封

- `PathGuard` 与目录句柄守卫：将文件工具限制在绑定的 `workspace_dir` 内，拒绝符号链接跳出并经 `cap-std` 逐级打开父目录防御 TOCTOU 竞争。同时硬阻止访问 `$HOME` 凭据与浏览器目录、应用数据目录，以及将 `/`、`$HOME` 或凭据目录绑为 `workspace_dir`。
- `SeenHosts` 网址出处规则：`SeenHosts` 记录顶层用户消息、对子运行的直接引导、用户纯文本附件、`web_search` 结果 URL、已批准的 `fetch_url` 目标 URL 与已批准的 `shell` 远端主机。抓取到的网页正文、`@` 与「问智能体」上下文芯片以及模型编写的 `task` 或看板节点说明均排除在外。
- `<external_data>` 隔离信封：网页、MCP、`send_request`、子智能体报告、压缩摘要、`@` 提及与未受信任文件夹的工具结果，进入模型前均显形隐藏字符并包入 `<external_data>` 信封。`AGENTS.md` 与项目技能仅在受信任文件夹注入。

---

## 3. 十步工具调用管线、人类关卡与改动审查

### 固定十步执行管线（`runner::pipeline`）

每次工具调用在 `crates/spanbay-agent/src/agent/runner/pipeline.rs` 中严格按十步顺序执行：

`1. 参数与边界检查 → 2. 六层权限评估 → 3. 人类关卡等待 → 4. 执行工具 → 5. 流式脱敏（StreamRedactor） → 6. 超限落盘（tool-output/） → 7. 外部数据信封包裹 → 8. 持久化结果 → 9. 写入审计记录 → 10. 推送实时事件`

- 跨分块流式脱敏（`StreamRedactor`）：实时 shell 与工具输出流经贯穿整次调用的状态机脱敏器，即使 8 字符以上的秘密值恰好被切分在两个数据块边界也会被完整掩码。若运行期间 `.secrets` 保险库不可读，工具输出立即替换为固定安全提示并将调用记为失败，直至保险库恢复。
- 循环停滞检测（`ProgressProbe`）：同一调用连续返回相同结果达 `REPEAT_NOTICE_AFTER`（`3`）次时追加提醒；提醒后仍在重复则以「没有进展」终止并暂停队列。
- 统一子运行收尾（`run_to_end`）：主运行、`task` 子智能体与看板节点运行共用 `run_to_end` 生命周期封装，确保子运行退出前先终止并回收其启动的全部 shell 进程组。单次调用实时流式输出进入回放缓冲的上限为 `256 KiB`，命令完成折叠后保留 `16 KiB`。
- 内置工具首行 JSON 契约：桌面层仅对内置工具解析结果首行 JSON，`submit_plan` 首行输出 `{"plan":{"outcome":"approved|revise|timed_out"}}`。
  - 失败的内置工具首行输出 `{"error":{"code":"not_bound|workspace_deleted|tool_unavailable|invalid_arguments|timeout|outside_folder"}}`，次行起附英文错误说明。

### 人类关卡与停靠关卡区

工具审批、`ask_user` 提问、`submit_plan` 计划确认、费用/token 上限暂停与看板确认节点共用 `GateHold` 注册表，并写穿持久化至 `agent_pending_gates` 表：
- 所有待处理卡片统一停靠在输入框正上方的**关卡区**（计入侧栏与列表的「需要你」计数）。窄视口下折叠为单行的命令审批卡，仅当整条单行命令完整可见且未被截断时才显示「允许一次」按钮；多行或被截断的命令、差异与参数必须先展开后才能批准。
- 仅当对话挂载了活动视图且应用主窗口持有系统焦点时，该对话才算**前台有人值守**（不超时）。窗口失焦或切离对话期间按无人值守超时 `APPROVAL_TIMEOUT_S`（`600 s`）倒计时，窗口重新获焦即清零计时。

### 文件改动日志与审查面板（`⇧⌘D`）

- `write_file`、`edit_file`、`delete_file` 与 `move_file` 落盘前先将原始字节存入附件库，并在 `agent_file_changes` 写入 `applying` 记录。`edit_file` 支持多处原子修改，`create_request` 同事务记为 `spanbay-request://<工作区>/<请求>`。
- 右侧**审查面板**（`⇧⌘D`）支持切换「当前轮 / 全部对话」与「净变更 / 逐次编辑」，提供行内 `@path:line` 批注芯片、单文件撤销与**逐块回滚**。逐块回滚（`agent_change_revert_hunk`）会先校验文件哈希，一致时在内存逆向打补丁并原子写回，已被外部改动则报 `Conflict`。
- 针对 `shell` 与 MCP 调用，宿主在首次调用前与运行结束时各扫描一次遵循 `.gitignore` 的目录元数据（上限 20,000 项），将差集通过 `untracked_changes` 提示列出。

---

## 4. MCP 服务器与技能

`shell` 命令与 `stdio` 传输的 MCP 服务器均以当前操作系统用户权限在净化后的环境变量与受控目录中运行，依靠六层权限审批与 `PathGuard` 控制边界。
- 三种 MCP 传输方式：支持 `stdio`、`Streamable HTTP` 与传统 `HTTP+SSE`（`2024-11-05`）。启用 `stdio` 前展示完整命令与目录；`HTTP+SSE` 强制校验 `endpoint` 同源、禁重定向并锁定凭据；切换传输类型时自动重置信任与工具指纹。
- 信任状态与超时延长：MCP 分未受信任、受信任与待复核三态，工具变化或收到 `list_changed` 即回逐次询问。`tools/call` 超时按服务器或 `ai.agent.mcp_call_timeout_s`（`5–3,600 s`，默认 `120 s`）配置，经 `progressToken` 续期至 30 分钟，并映射只读 `mcp__<服务器>__resources`。

---

## 5. 多阶段运行看板（`⌘7` / `⇧⌘A`）

面对包含两个以上阶段、三个以上有依赖节点或需要并行的复杂任务，主运行可建立一张**运行看板**（`board_create`）。每个对话至多一张，输入框的「看板」开关可强制指定建板或只用待办清单。

### 串行阶段与阶段内有向无环图

- 拓扑结构：一张看板包含最多 `BOARD_STAGES`（`10`）个串行阶段与合计最多 `BOARD_NODES`（`50`）个节点，存储在四张外键级联的 SQLite 表中。核心在落库前校验无跨阶段依赖且阶段内无环；前一阶段全部节点均处于「完成」或「已跳过」后才启动下一阶段。
- 模型角色与节点职能分离：
  - 模型角色（`ai.agent.role_models`）：含快速、深度思考、看图三个基础角色，以及任务、图像、PDF、轻量四个用途角色；用途角色未配置时依次回退基础角色与对话模型。若看板节点所配角色的模型不可用，该节点直接记为失败。
  - 节点职能：包含规划、调研、实现、审查、测试、文档六种模板，仅切换提示词与工具子集，绝不放宽权限（规划职能不可作为执行节点）。
- 写文件集防冲突与写入范围强制：调度器 `crates/spanbay-app-agent/src/agent_service/board_scheduler.rs` 按并发上限 `MAX_BOARD_NODES` 派发就绪节点，整板占一个顶层槽位。重叠 `writes` 的节点自动串行等待，写声明外路径会在第一层 `HardBlock` 被拦截。
- 不超时的人工确认节点（`Gate`）：确认节点不启动子智能体，而是在根运行上开启不超时提问关卡（`GateTimeout::None`），等待用户在「节点详情」中确认或拒绝。

### 结构化 `<node_facts>` 交接与单节点控制

- 16,000 字上游产出交接预算：节点结束或撞上限保留部分产出（由 `end.is_partial()` 推导）时生成 `NodeOutput`，含宿主核实的 `<node_facts>` 与 `<external_data>` 总结报告。下游接收的上游产出合计 ≤ `16,000` 字、单上游 ≤ `4,000` 字，优先保留 `<node_facts>`（≤ 1,000 字）再裁剪报告。
- 整体与单节点控制：支持对整板暂停、继续或停止，也支持在「节点详情」中单独停止、引导、附指引重试、撤销文件改动并重试或跳过所选节点。运行中修改看板（`board_propose_change`）或替换看板（`board_create`）需先在关卡区确认变更卡，已完成阶段与产出保持不变。

---

## 6. 智能体运行资源限制

资源限制用于防止无人响应的审批、排队消息与后台子进程无限占用本机资源；未知价格模型、已发请求与外部工具费用以服务商实际账单为准。

#### Run limits (normative)

| Limit | Value | Range or owner |
|---|---|---|
| Concurrent top-level runs | 3 | Settings › Agent › Defaults, 1–8 (`MAX_CONCURRENT_RUNS`) |
| Sub-agents (`task` calls) per run | 3 | Settings › Agent › Subagents, 1–8 (`MAX_SUBAGENTS`) |
| Steps per run (each sub-agent has its own) | 20 | Settings › Agent › Defaults, 1–100 (`MAX_STEPS`) |
| Concurrent nodes per run board | 3 | Settings › Agent › Subagents, 1–8 (`MAX_BOARD_NODES`) |
| Stages per run board | 10 | 常量 `BOARD_STAGES` |
| Nodes per run board | 50 | 常量 `BOARD_NODES` |
| Approval wait, foreground chat | none | 前台已打开的对话不超时 |
| Approval wait, run with no attached UI | 600 s | Settings › Agent › Permissions，60–3,600 s：APPROVAL_TIMEOUT_S |
| Model stream stall | 90 s without a byte | 常量：唤醒后 10 s，`STALL_TIMEOUT` / `WAKE_STALL_TIMEOUT` |
| Auto-compact threshold | 85 % of the model's maximum input | 50%–95%，保留最近 2 轮，范围 1–20：AUTO_COMPACT_PCT/KEEP_RECENT_TURNS |
| Replay buffer per run | 4,096 events or 1 MiB, whichever is smaller | 常量：结束后留 10 分钟，`REPLAY_EVENTS` / `REPLAY_BYTES` |
| Background processes | 4 per chat, 8 app-wide, 8 hours each | `PROCESSES_PER_CHAT`/`PROCESSES_TOTAL`/`PROCESS_LIFETIME` |
| Queue | 5 messages per chat | 常量 `QUEUE_MESSAGES` |
| Cost cap per run | off | Settings › Agent › Defaults，按 USD / CNY 分别配置 |
| One tool result in the model context | min(256 KiB, 8 % window × 4 B) | 常量：单轮总和 ≤ 25% 窗口 × 4 B，未知按 128,000 token 计 |
| Transient retries of a model call before content | 2 | 常量：2 s、6 s ±25% 或 `Retry-After`（≤ 30 s），`TRANSIENT_RETRIES` |
| Identical tool calls before a notice to the model | 3 | 常量：连续 3 次同参同结果追加提醒，`REPEAT_NOTICE_AFTER` |
| Full output kept per tool call | 8 MiB | 常量：脱敏全文存 `tool-output/`，`TOOL_OUTPUT_FILE_BYTES` |
| Full output kept per chat | 64 MiB | 全应用 2 GiB：`TOOL_OUTPUT_CHAT_BYTES`/`TOOL_OUTPUT_TOTAL_BYTES` |
| Unknown context window | 128,000 tokens | 常量 `UNKNOWN_WINDOW_TOKENS` |
| `send_request` calls per run | 20 | 常量 `SENDS_PER_RUN` |
| Web fetches per run | 40 | 常量 `FETCHES_PER_RUN` |
| Tokens per run | off | 设置 `ai.agent.max_run_tokens`，到达时暂停等待决定 |
| Request body returned by `get_request` | 8 KiB | 常量 `GET_REQUEST_BODY_BYTES`，超限返回 `read_output` 句柄 |
| Resumes per interrupted run | 3 | 常量 `MAX_RESUMES`，用完后只能放弃续跑 |

A run that is waiting for an approval does not hold one of the concurrent slots.

`cargo xtask check-docs` 自动解析英文行键，比对值单元格与 `crates/spanbay-agent/src/agent/limits.rs` 中的常量；`limits.rs` 单元测试同时比对常量与设置默认值。修改限制数值时需同步更新 `limits.rs`、`AiAgentSettings::default()` 与此表。

---

## 7. 崩溃恢复与手动续跑

当应用在运行期间退出或崩溃时，启动恢复例程 `crates/spanbay-agent/src/agent/recovery.rs` 会核对遗留进程组（同时校验 PID 与启动时间），结算文件改动日志，并将未结束的运行标为「已中断」。可恢复的运行支持由用户手动点击**继续**，沿 `resumed_from_run_id` 链最多续跑 `MAX_RESUMES = 3` 次。

### 工具重放分类（`ReplayClass`）

用户触发续跑时，系统在同一对话内启动新运行，接续原运行链的步数、工具计数、花费与暂停次数，并按 `ReplayClass` 结算中断步骤中的工具调用：

| 重放类别 | 涵盖工具范围 | 续跑结算规则 |
| --- | --- | --- |
| 纯只读（`Pure`） | 只读文件、搜索、工作台读取、网页与只读 MCP 工具 | 若中断时未完成，续跑时安全地重新执行 |
| 人类关卡（`Gate`） | `ask_user`、`submit_plan` | 从 `agent_pending_gates` 恢复，用户答复后直接交付结论 |
| 日志核对（`Journaled`） | `write_file`、`edit_file`、`delete_file`、`move_file` | 对照 `agent_file_changes` 与磁盘文件 SHA-256 哈希结算 |
| 委派子运行（`Delegated`） | `task` 子智能体调用 | 对照子智能体运行记录的终态或中断状态结算 |
| 外部副作用（`SideEffect`） | `shell`、写/发请求、探测、看板变更及非只读 MCP 工具 | 已落开始标记且无活动关卡时不重做，结果记为「未知」，重复调用触发 `resume_repeat` 强制询问 |

- `Pure` 类别包含 `read_file`、`grep`、`glob`、`list_dir`、`read_output`、`todo_write`、`list_requests`、`get_request`、`list_environments`、`get_trace`、`query_logs`、`web_search`、`fetch_url` 与只读 MCP 工具。
- `SideEffect` 类别包含 `shell`、`send_request`、`create_request`、`run_probe`、`board_create`、`board_propose_change` 与非只读 MCP 工具，执行前会先写入开始标记。

### 持久化待处理关卡（`agent_pending_gates`）与看板续跑

- 写穿式人类关卡：打开的审批、提问、计划确认、费用暂停与看板确认实时写入 `agent_pending_gates` 表，关闭即删除。正常退出时挂起等待关卡的运行并保留卡片与未执行工具占位；重启后留存卡不超时，按 `(run_id, gate_id)` 状态比较交换答复一次即唤醒续跑。
- 未送达引导保留：退出前尚未在步骤边界消费的引导（Steer）会持久化入库，在续跑第一步自动注入。若用户点「不继续」则转入待发队列，直接发新消息、编辑或重试即放弃续跑。
- 运行看板续跑：中断的看板等待用户手动点击「继续」。恢复时，未完成的节点优先在其原有的子智能体会话内续跑；无法接续的节点则从头派发新子智能体，并在节点说明中附带上次尝试已修改文件的 `<node_facts>` 摘要。
