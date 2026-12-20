# 发布前冒烟验证清单

发布前的端到端验证由自动化脚本 `scripts/smoke.sh` 与 21 项人工界面走查共同组成。在开始人工场景前，先对发布构建执行自动化冒烟脚本：

```bash
scripts/smoke.sh target/release/spanbay
```

## 1. 自动化冒烟脚本契约（`scripts/smoke.sh`）

`scripts/smoke.sh`（可选传入二进制路径参数）默认读取 `$SPANBAY_BIN`，未设置时使用 `target/release/spanbay`。脚本全程在 `mktemp -d` 创建的临时 `HOME` 中运行，当检测到主机上已有 `spanbay` 进程时直接拒绝启动。

脚本按顺序验证以下 11 项断言：

1. 首次启动在隔离数据目录下成功创建 `spanbay.sqlite3`，且 `PRAGMA user_version` 与 `cargo xtask schema-fingerprint` 输出的 `CURRENT_SCHEMA_VERSION` 一致。
2. 首次启动在窗口就绪后保持存活，收到窗口关闭指令（macOS `NSRunningApplication.terminate` 或 Linux `WM_DELETE_WINDOW`）后以退出码 `0` 正常退出。
3. 通过 `sqlite3` 向主库写入种子工作区 `ws-smoke-seed`、本地网关开机自启（随机空闲端口）以及智能体全局说明与默认权限模式。
4. 第二次启动在驻留观察期后保持进程存活。
5. 本地网关随应用自动启动，`GET http://127.0.0.1:<port>/health` 返回 HTTP `200`。
6. 数据目录下所有子目录权限均为 `0700`，所有数据库、保险库与日志文件权限均为 `0600`。
7. 第二次启动收到终止信号后以退出码 `0` 正常退出。
8. 进程退出后网关监听端口立即释放，再次请求 `/health` 连接失败。
9. 第三次启动后，通过只读 SQLite 查询能完整读回种子工作区名称 `Smoke seeded workspace`。
10. 第三次启动后，智能体的全局说明与默认权限模式跨启动完整保留，且进程随后以退出码 `0` 正常退出。
11. 在 macOS 上，纯 Rust GPUI 壳层在整个生命周期内零 WebKit 网站数据写入，隔离 `HOME` 与宿主机 `~/Library/WebKit/spanbay` 均无新增文件。

## 2. 人工走查环境准备

### 2.1 记录构建标识

在仓库根目录记录本次验证的构建指纹、操作系统版本与签名状态：

```bash
# 干净工作树记录 Git 提交短哈希
git rev-parse --short HEAD

# 构建产物二进制的 SHA-256 前 12 位（macOS 用 shasum，Linux 可用 sha256sum）
shasum -a 256 target/release/spanbay | cut -c1-12
```

### 2.2 启动隔离数据目录

先创建临时目录变量，再通过 `env` 传入环境变量启动发布包，确保宿主机真实的 `~/Library/Application Support/com.spanbay.desktop` 目录零改动：

```bash
SMOKE_HOME=$(mktemp -d) || exit 1
env -u SPANBAY_DATA_DIR \
    HOME="$SMOKE_HOME" \
    CFFIXED_USER_HOME="$SMOKE_HOME" \
    XDG_DATA_HOME="$SMOKE_HOME/.local/share" \
    XDG_CONFIG_HOME="$SMOKE_HOME/.config" \
    XDG_CACHE_HOME="$SMOKE_HOME/.cache" \
    target/release/bundle/SpanBay.app/Contents/MacOS/spanbay
```

Linux 环境直接运行 `target/release/spanbay`，macOS 环境可运行 `target/release/spanbay` 或打包后的 `target/release/bundle/SpanBay.app/Contents/MacOS/spanbay`。

### 2.3 启动本地假上游服务（供服务商、网关与对话场景使用）

以下 Python 脚本在 `127.0.0.1:4999` 监听，实现 `GET /v1/models` 与支持流式或非流式的 `POST /v1/chat/completions`：

```bash
python3 - <<'PY'
import json
from http.server import BaseHTTPRequestHandler, HTTPServer
from urllib.parse import urlparse

class Handler(BaseHTTPRequestHandler):
    def do_GET(self):
        if urlparse(self.path).path == "/v1/models":
            body = json.dumps({"object": "list", "data": [{"id": "fake-1", "object": "model"}]}).encode()
            self.send_response(200)
            self.send_header("content-type", "application/json")
            self.end_headers()
            self.wfile.write(body)
            return
        self.send_response(404)
        self.send_header("content-type", "application/json")
        self.end_headers()
        self.wfile.write(b'{"error":{"message":"not found"}}')

    def do_POST(self):
        if urlparse(self.path).path != "/v1/chat/completions":
            self.send_response(404)
            self.send_header("content-type", "application/json")
            self.end_headers()
            self.wfile.write(b'{"error":{"message":"not found"}}')
            return
        length = int(self.headers.get("content-length", "0"))
        raw = self.rfile.read(length) if length else b"{}"
        try:
            stream = json.loads(raw or b"{}").get("stream") is True
        except Exception:
            self.send_response(400)
            self.send_header("content-type", "application/json")
            self.end_headers()
            self.wfile.write(b'{"error":{"message":"invalid JSON"}}')
            return
        content = "Hello from the fake"
        if not stream:
            body = json.dumps({
                "id": "chatcmpl-fake",
                "object": "chat.completion",
                "choices": [{"index": 0, "message": {"role": "assistant", "content": content}, "finish_reason": "stop"}],
            }).encode()
            self.send_response(200)
            self.send_header("content-type", "application/json")
            self.end_headers()
            self.wfile.write(body)
            return
        self.send_response(200)
        self.send_header("content-type", "text/event-stream")
        self.send_header("cache-control", "no-cache")
        self.end_headers()
        def chunk(delta, finish=None):
            payload = {"id": "chatcmpl-fake", "object": "chat.completion.chunk", "choices": [{"index": 0, "delta": delta, "finish_reason": finish}]}
            self.wfile.write(f"data: {json.dumps(payload)}\n\n".encode())
        chunk({"role": "assistant", "content": ""})
        for i, part in enumerate(content.split(" ")):
            chunk({"content": part if i == 0 else f" {part}"})
        chunk({}, "stop")
        self.wfile.write(b"data: [DONE]\n\n")

print("fake upstream on http://127.0.0.1:4999/v1", flush=True)
HTTPServer(("127.0.0.1", 4999), Handler).serve_forever()
PY
```

配置服务商时基础 URL 填写 `http://127.0.0.1:4999/v1`，API 密钥填写测试值 `sk-FAKE-SMOKE-DO-NOT-USE-0001`。

## 3. 21 项人工验证场景

### 3.1 启动、工作区、窄屏与退出

- `#1` 空目录首次启动：使用隔离目录启动应用。主窗口正常渲染「请求」模块，自动选中默认工作区；数据目录权限为 `0700`，主库与 `.secrets` 为 `0600`。
- `#2` 工作区生命周期与重启：新建第二个工作区并发送请求，重启后核对数据完好。测试重命名生效；有脏标签时删除仅弹警告 toast，保存后再删弹危险确认框；仅剩唯一工作区时提示「至少保留一个工作区」。
- `#3` Schema 指纹不符隔离恢复：将隔离目录中 `spanbay.sqlite3` 的 `PRAGMA user_version` 改成错误值后重启。主库、`.secrets`、WAL 与 `attachments/` 改名为 `.bak-<UTC 时间>`，同时新建空白库并列出备份路径。
- `#4` 窄屏、缩放、快捷键与主题：窗口缩至 `980 × 680`，测试 `⌘=`、`⌘-`、`⌘0`、两次 `⌘B`、`⌘1`–`⌘9`、`⌘K`、`⇧⌘P`、`⌘/`、两次 `⌘,`、`Esc` 与 `Tab`。在「设置 › 通用 › 外观」切换 5 套色板，点标题栏主题图标切换浅/深色并重启，核对状态持久保持。
- `#5` 退出确认与单实例锁：空闲时关窗直接退出。留未保存修改或运行中服务时关窗弹确认框，确认后写出草稿退出；同目录用 `open -n` 起第二份时弹出 `"SpanBay is already running"` 并以 `0` 退出。

### 3.2 请求、Mock、流程、历史与环境

- `#6` Mock 命中与请求历史：新建 Mock 服务，配 `GET /ping`（返回 `200` 与 `{"id":"smoke-1"}`）及 `/cookie` 路由并启动。在「请求」模块发送 `GET http://127.0.0.1:<port>/ping`，核对状态栏、「历史」与 Mock「流量」同步生成记录。
- `#7` 四类保存语义与草稿恢复：修改设置项、修改 Mock 路由并按 `⌘S` 保存、留请求脏草稿、改 `Staging` 变量不保存。发送请求时未保存环境变量不参与解析；重启后请求标签草稿完整恢复。
- `#8` 流程变量提取、断言失败与取消：在 `#6` 的 Mock 上加 `GET /smoke` 与延迟 `1500 ms` 的 `GET /smoke/use`（返回 `201` 与 Cookie）。建两步流程提取 `id` 并断言 `200`；运行一次核对断言失败详情，再运行并中途停止，核对 `source=flow` 历史及工作区 Cookie 隔离。
- `#9` 机密脱敏与生产环境守卫：在环境中存入长机密哨兵并发带 `{{token}}` 头的请求，核对历史与日志仅显掩码。在 `Production` 环境分别测试 `GET`、`POST`、前置脚本把 `GET` 改成 `POST` 及 `pm.sendRequest` 子请求，确认受保护方法均触发确认守卫。
- `#10` 跨模块交接与大响应处理：从失败响应和调用日志点「问智能体」，核对展示上下文芯片且发送前零模型调用。向大响应路由发送超上限及 10 MiB JSON 请求，核对截断提示、真实大小与「发送并保存到文件」。

### 3.3 服务商、本地网关、模型目录与用量

- `#11` 网关备用路由与客户端令牌鉴权：用本地假上游建立主备服务商并配置备用路由，启动回环网关并建受限客户端。测试有效令牌、已吊销令牌（`401`）、未知令牌（`401`）与越权模型（`403`），停用主密钥后验证自动故障转移。
- `#12` 接入指南与首请求检测：在「本地网关 › 接入指南」切换 8 种客户端、地址与模型，点「创建令牌并填入」并发一次请求。核对 `$SMOKE_HOME` 下无外部配置文件变动，收到首请求后显示「已收到首个请求 · 200」，切页返回后令牌变回占位符。
- `#13` 密钥就地管理、分组轮询与冷却：在服务商「概览」增删密钥、编辑备注、限时查看明文，配置密钥分组与轮询策略。核对 30 秒或切页后明文恢复掩码，且「配置」标签页无重复的密钥或端点表单。
- `#14` 模型目录空态、默认自动同步与失败提示：断网首次打开「设置 › 模型 › 模型与价格」，验证初始为空目录、自动同步默认开启且每 7 天检查一次，失败时展示错误横幅与「立即同步」。联网后点「立即同步」，测试中途取消与重试，确认现有目录与自定义价格完好保留。
- `#15` 目录映射、计价优先级与待定价队列：在「服务商 › 配置」绑定目录基准分发商，切到「待定价」范围并点进详情页。通过「这是哪个模型？」搜索并关联目录模型，验证条目移出「待定价」且按计价优先级计算费用。
- `#16` 用量与日志窗口及未路由隔离：打开「用量与日志」切换各时间窗口，从服务商与本地网关点查看用量跳转。制造一次网关 `401` 拒绝后刷新，确认该记录留在「调用」日志中，且不计入「统计」页的服务商调用总数与失败率。

### 3.4 对话、智能体与权限

- `#17` 命令审批、切页保活、计划模式与路径边界：在「每次询问」下让智能体执行 shell，测试允许一次、拒绝及等待期间切页再切回。切到「计划」模式验证写工具被拒，并测试读写项目文件夹外部路径被 `PathGuard` 拦截。
- `#18` 用途角色、子智能体、我的说明与完全权限：在「设置 › 智能体 › 子智能体与角色」配快速角色与备用链并派发只读子任务。在「个性化」验证「我的说明」超 4,000 字拦截与 `⌘S` 保存；在单条对话中开启「完全权限」并核对危险确认框。
- `#19` macOS Finder 启动与 `npx` MCP 服务器：在 macOS 上从 Finder 双击启动打包后的 `SpanBay.app`。在「设置 › 智能体 › MCP 服务器」测试 `npx` 与不存在的 `npx-missing`，核对 `PATH` 预热生效且报错列出已搜索的 `PATH`。

### 3.5 设置页与文件夹配置同步

- `#20` 设置 20 页结构、数据库维护、快捷键与关于页：核对 5 组 20 个设置页，在「数据与同步」查看路径、执行压缩与备份数据库。在「快捷键」测试冲突拦截与 `⌘/` 速查表同步；在「关于」核对版本、`CURRENT_SCHEMA_VERSION`、GPUI 与明文 `.secrets` 说明。
- `#21` 文件夹配置同步预览、冲突与损坏文件拦截：向 `$SMOKE_HOME` 内目录导出配置，修改外部文件后执行预览与导入，验证本地较新项默认保留。随后放入损坏的 JSON 文件再次预览，确认整次读取报错中止且零本地实体被误判删除。

## 4. 结果记录格式

每条人工场景验证完毕后按统一行格式归档：

```text
#<编号> <pass | fail: 现象描述 | n/a: 原因 | accepted: 已知偏离与影响范围>  build=<指纹>  os=<系统版本>
```
