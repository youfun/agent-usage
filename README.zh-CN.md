# agent-usage

**语言 / Language:** [中文](README.zh-CN.md) · [English](README.md)

**Grok Build CLI 用量**与 **Codex 订阅额度**监控（跨平台架构，macOS 菜单栏优先）。

| 能力 | 说明 |
|------|------|
| **Grok 订阅额度** | 官方 billing API 的 Weekly limit 百分比 |
| **Codex 额度** | ChatGPT 动态主/次窗口与附加模型额度 |
| **Grok Token 费用** | in / out / cached + 美元（优先服务端 ticks，否则价表估算） |
| **界面** | 菜单栏组合显示 `G 27% · C 37%` + 下拉详情；CLI 供脚本 |

**技术栈：** Rust core + CLI + tray（macOS 菜单栏 + Windows 通知区域）。业务逻辑集中在 core。

```text
crates/
  agent-usage-core/   # Grok + Codex 鉴权/额度、会话扫描、缓存、计价、格式化
  agent-usage-cli/    # `agent-usage` 命令行
  agent-usage-tray/   # 菜单栏下拉
scripts/
  package-macos-app.sh   # 打 .app 并安装到 ~/Applications
  generate-icons.py      # 重建 provider 中立的 app/tray 图标（Pillow + iconutil）
  check-upstream-usage.sh  # 对照开源 Grok Build pin 做 usage 路径 diff
docs/
  UPSTREAM.md        # 与 xai-org/grok-build 的概念映射 + 源码超链接
  CODEX.md           # Codex 额度协议、固定版本参考与风险
upstream.json        # 已核对的 commit SHA（usage 语义）
prices.json          # API 兜底单价（编译期嵌入）
LICENSE              # MIT
```

非 xAI 或 OpenAI 官方产品。

**上游追踪：** 用量还原逻辑锚定开源 [xai-org/grok-build](https://github.com/xai-org/grok-build)。文件级超链接与 CLI 更新后如何重核，见 [docs/UPSTREAM.md](docs/UPSTREAM.md)。

---

## 环境要求

- Rust 1.88+（edition 2021）
- 已执行 `grok login`，存在 `~/.grok/auth.json`（仅使用 Codex 时可选）
- 已执行 `codex login`，存在 `~/.codex/auth.json`（仅使用 Grok 时可选）
- macOS 13+（菜单栏 / `.app`）
- Windows 10+（系统托盘 `agent-usage-tray.exe`）
- CLI 可在其他系统使用

## 构建与运行

```bash
cd agent-usage
cargo build --release

# 命令行
./target/release/agent-usage status
./target/release/agent-usage status --json

# 直接跑菜单栏 / 托盘二进制
./target/release/agent-usage-tray
# Windows: target\release\agent-usage-tray.exe
```

开发调试：

```bash
cargo run -p agent-usage-cli -- status
cargo run -p agent-usage-tray
```

### Windows 托盘说明

Windows **没有**图标旁常驻文字（`tray-icon` 上 `set_title` 不支持）。本应用用下列方式补偿：

| 表面 | 内容 |
|------|------|
| **Tooltip（悬停）** | 压缩摘要：应用名 + `G 27% · C 37%` + 重置/费用（≤127 个 UTF-16 单元） |
| **菜单首行** | 同样的组合百分比（禁用项 headline） |
| **图标着色** | 彩色图标（`icon-32.png`）；用量 ≥70% 琥珀、≥90% 红色 |

若图标被收进溢出区：**设置 → 个性化 → 任务栏 → 其他系统托盘图标**，打开 **Agent Usage**。Release 构建会隐藏控制台窗口（`windows_subsystem`）。

## GitHub Actions / Release

| Workflow | 触发 | 作用 |
|----------|------|------|
| **CI** | push / PR | 在 **macOS** 与 **Windows** 上 `cargo test` + release 编译 |
| **Release** | 标签 `v*` | 双平台打包 zip → 上传 **GitHub Release** |

发布：

```bash
# 如需先改 Cargo.toml workspace.package version
git tag v0.2.0
git push origin v0.2.0
```

产物示例（`v0.2.0`）：

| 文件 | 内容 |
|------|------|
| `agent-usage-0.2.0-macos-aarch64.zip` | CLI + tray + `Agent Usage.app` |
| `agent-usage-0.2.0-windows-x64.zip` | `agent-usage.exe` + `agent-usage-tray.exe` |
| `SHA256SUMS.txt` | 校验和 |

也可在 **Actions → Release → Run workflow** 手动跑（仅当当前 ref 是 `v*` 标签且勾选 publish 时才发版）。

本地打包：

```bash
INSTALL_APP=0 ./scripts/package-macos-app.sh
pwsh ./scripts/package-windows.ps1
```

| 参数 | 含义 |
|------|------|
| `--json` | JSON 快照 |
| `--no-sub` | 跳过订阅 API |
| `--no-tokens` | 跳过 Grok 会话 token 扫描 |
| `--no-codex` | 跳过 Codex 额度 API |
| `--no-cache` | 强制重解析全部 `updates.jsonl` |
| `--prices PATH` | 自定义兜底价表 |
| `--proxy URL` | 覆盖 CLI chat proxy |

环境变量：`GROK_HOME` 可覆盖 `~/.grok`；`CODEX_HOME` 可覆盖 `~/.codex`。

---

## macOS 应用打包流程

生成可双击的 **Agent Usage.app**。**不会**写入登录项，**默认不开机自启**。

### 一键打包（推荐）

```bash
cd agent-usage
chmod +x scripts/package-macos-app.sh
./scripts/package-macos-app.sh

# 仅生成 dist，不复制到 ~/Applications
INSTALL_APP=0 ./scripts/package-macos-app.sh
```

新名称的 bundle 不会删除已有的 `~/Applications/Grok Usage.app`；确认 **Agent Usage.app** 正常后再手动删除旧应用。

脚本步骤：

1. `cargo build --release -p agent-usage-tray`
2. 组装 `dist/Agent Usage.app`：
   - `Contents/MacOS/agent-usage-tray` ← release 二进制
   - `Contents/Resources/AppIcon.icns` ← 图标  
   - `Contents/Info.plist`（`LSUIElement=true` 菜单栏 Agent，Bundle ID `dev.selftool.agent-usage`）
3. 本地 ad-hoc 签名：`codesign --sign -`
4. 安装（覆盖旧版）：**仅** `~/Applications/Agent Usage.app`
   （个人菜单栏工具，不写入系统 `/Applications`）

### 手动打包（与脚本等价）

```bash
cd agent-usage
cargo build --release -p agent-usage-tray

APP="dist/Agent Usage.app"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"

cp target/release/agent-usage-tray "$APP/Contents/MacOS/"
chmod +x "$APP/Contents/MacOS/agent-usage-tray"
cp crates/agent-usage-tray/assets/AppIcon.icns "$APP/Contents/Resources/AppIcon.icns"

# 编写 Info.plist（完整模板见 scripts/package-macos-app.sh）
# 关键字段：CFBundleExecutable=agent-usage-tray、CFBundleIconFile=AppIcon、
# CFBundleIdentifier=dev.selftool.agent-usage、LSUIElement=true

codesign --force --deep --sign - "$APP"

cp -R "$APP" "$HOME/Applications/"
```

### 打包后启动

```bash
open "$HOME/Applications/Agent Usage.app"
# 或: open -a "Agent Usage"
```

| 路径 | 说明 |
|------|------|
| `dist/Agent Usage.app` | 仓库内构建产物 |
| `~/Applications/Agent Usage.app` | **唯一**安装位置（用户级） |

说明：

- 菜单栏 Agent：Dock 通常不常驻，看状态栏 **百分比** 与图标。
- **重启电脑后需手动再打开一次**——打包流程**从不**配置「登录时打开」。
- 首次打开若被拦截：系统设置 → 隐私与安全性 → 仍要打开（ad-hoc / 本地签名常见提示）。
- 改代码后请重新执行打包脚本，再覆盖安装，才会更新 App 内二进制。

---

## 菜单栏与下拉

- **标题：** 已启用 provider 的额度百分比（如 `G 27% · C 37%`）；只有 Grok 时仍显示原来的 `27%`
- **图标：** `crates/agent-usage-tray/assets/`、`AppIcon.icns`
- **下拉：** Grok Weekly limit；Codex 动态窗口、附加模型额度与重置次数；Grok **本周期 / 本月 / 今日** token 费用；上次刷新；刷新 / 退出
- **Token 展示：** `11.4M`、`84.2K` 等紧凑单位  
- 约 60 秒自动刷新（或点 Refresh）

### 「本周期」= Weekly limit 同一时间段

**Weekly limit period** 使用 billing 的 `period_start` … `period_end`，与订阅 Weekly limit / 约 7 天重置**同一套时钟**。

| 窗口 | 含义 |
|------|------|
| **Weekly limit period** | 与订阅额度池同一周期 |
| **This month** | 本地自然月 |
| **Today** | 本地自然日 |

---

## 监控原理

```text
~/.grok/auth.json  ──►  Grok billing 鉴权
~/.codex/auth.json ──►  Codex 只读额度 API 的 Bearer + account id
~/.grok/sessions/**/updates.jsonl  ──►  累加每一次 turn_completed.usage（按 turn，非会话累计）
prices.json（兜底）  ──►  仅当 Grok 缺少 costUsdTicks
```

不注入 Grok/Codex 进程。每次采集独立读取已配置的 provider，一个失败不会遮住另一个。OAuth token 不会被日志记录、缓存、刷新或回写。

**重要：** Grok Build 在每次 `turn_completed` 上写的 `usage` 是**当次用户 prompt 的冻结账单**（`prompt_usage`），不是会话累计（`session_usage` 只在内存）。本工具对时间窗内（今日 / 周期 / 本月）的所有 turn 求和。若只取最后一次 turn，多轮会话会严重少计。源码对照见 [docs/UPSTREAM.md](docs/UPSTREAM.md)。

### 会话缓存

| 项 | 说明 |
|----|------|
| 路径 | `~/.grok/usage-cache/sessions.json` |
| 键 | `updates.jsonl` 绝对路径 |
| 值 | 按 turn 的 usage（缓存 v3）+ 可选托盘 `uiLocale` |
| 失效 | 会话条目：`mtime` + `size` / 版本；**`uiLocale` 在版本升级时会保留** |
| 关闭 | `--no-cache`（仅强制重扫会话；语言仍写在同一文件） |

托盘语言（EN / 中文 / 日本語）：默认跟系统语言；用 **文A** 菜单切换后写入同一 cache 的 `uiLocale`（不另建存储）。

---

## 费用计算基准

订阅 **%** 与 token **$** 是两套体系。

### 优先级

| 优先级 | 来源 | 公式 |
|--------|------|------|
| **1** | 会话 `costUsdTicks`（可信时） | `usd = ticks / 1e10`（与 Grok Build 一致） |
| **2** | `prices.json`（[官方定价](https://docs.x.ai/developers/pricing)） | 未缓存 in + cached + out — **incomplete/partial 时不用** |

Fail-closed（对齐官方 `scrub_untrustworthy_costs`）：wire 带 `usageIsIncomplete` 或 `costIsPartial` 时**丢弃该 turn 费用**（token 仍计）。没有 $ 表示不可信，不是免费。

`cost_source`：`server_ticks` | `server_ticks_partial_window` | `price_table` | `mixed_or_price_table` | `scrubbed_untrustworthy`。

### 兜底单价（短上下文 &lt; 200k，USD / 1M tokens）

| 模型 | In | Cached | Out |
|------|---:|-------:|----:|
| grok-4.5 | 2.00 | 0.30 | 6.00 |
| grok-4.3 / 4.20 | 1.25 | 0.20 | 2.50 |
| grok-build-0.1 | 1.00 | 0.20 | 2.00 |

长上下文（≥ 200k）为上表 2 倍。别名见 `prices.json`。

### Grok 订阅

`GET https://cli-chat-proxy.grok.com/v1/billing?format=credits`，OAuth 来自 `~/.grok/auth.json`。

### Codex 订阅额度

使用 `~/.codex/auth.json` 中的 ChatGPT OAuth access token 与 account id 请求：

`GET https://chatgpt.com/backend-api/wham/usage`

窗口名称按 `limit_window_seconds` 动态生成；缺失窗口保持未知，不会误报为 `0%`。这是只读的 ChatGPT 内部接口，本工具不会消费额度重置次数。协议、固定版本源码链接、auth 兼容格式与稳定性风险见 [docs/CODEX.md](docs/CODEX.md)。

### 不声明

- 非官方账单 / 发票  
- 兜底估价可能与真实扣费有偏差  
- 未写入 `turn_completed` 的会话会少计  
- Grok 订阅 **%** 覆盖 Chat / Imagine / Voice / Build；本地 **$** 只统计 Build CLI 会话
- Codex 额度不是 OpenAI Platform API 账单，内部接口可能变化


---

## 路线图

- [x] Grok core + CLI + 会话缓存
- [x] Codex 只读订阅额度 + 多 provider 故障隔离
- [x] macOS 托盘 + **Agent Usage.app** 打包
- [ ] Linux / Windows 托盘  
- [ ] 可选 Grok Build 插件调用 `agent-usage status`

---

## 许可证

[MIT](LICENSE) — Copyright (c) 2026 youfun.

---

**语言 / Language:** [中文](README.zh-CN.md) · [English](README.md)
