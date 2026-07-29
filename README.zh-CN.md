# grok-usage

**语言 / Language:** [中文](README.zh-CN.md) · [English](README.md)

**Grok Build CLI** 用量监控（跨平台架构，macOS 菜单栏优先）。

| 能力 | 说明 |
|------|------|
| **订阅额度** | 官方 billing API 的 Weekly limit 百分比 |
| **Token 费用** | in / out / cached + 美元（优先服务端 ticks，否则价表估算） |
| **时间窗** | Weekly limit 周期 · 本月 · 今日 |
| **界面** | 菜单栏只显示 `2%` + 下拉详情；CLI 供脚本 |

**技术栈：** Rust core + CLI + tray（先做 macOS）。业务逻辑集中在 core，后续 Linux / Windows 托盘可复用。

```text
crates/
  grok-usage-core/   # 鉴权、billing、会话扫描、缓存、计价、格式化
  grok-usage-cli/    # `grok-usage` 命令行
  grok-usage-tray/   # 菜单栏下拉
scripts/
  package-macos-app.sh   # 打 .app 并安装到 ~/Applications
  check-upstream-usage.sh  # 对照开源 Grok Build pin 做 usage 路径 diff
docs/
  UPSTREAM.md        # 与 xai-org/grok-build 的概念映射 + 源码超链接
upstream.json        # 已核对的 commit SHA（usage 语义）
prices.json          # API 兜底单价（编译期嵌入）
LICENSE              # MIT
```

非 xAI 官方产品。

**上游追踪：** 用量还原逻辑锚定开源 [xai-org/grok-build](https://github.com/xai-org/grok-build)。文件级超链接与 CLI 更新后如何重核，见 [docs/UPSTREAM.md](docs/UPSTREAM.md)。

---

## 环境要求

- Rust 1.75+（edition 2021）
- 已执行 `grok login`（存在 `~/.grok/auth.json`）
- macOS 13+（菜单栏 / `.app`）；CLI 可在其他系统使用

## 构建与运行

```bash
cd grok-usage
cargo build --release

# 命令行
./target/release/grok-usage status
./target/release/grok-usage status --json

# 直接跑菜单栏二进制（非 .app）
./target/release/grok-usage-tray
```

开发调试：

```bash
cargo run -p grok-usage-cli -- status
cargo run -p grok-usage-tray
```

| 参数 | 含义 |
|------|------|
| `--json` | JSON 快照 |
| `--no-sub` | 跳过订阅 API |
| `--no-tokens` | 跳过会话 token 扫描 |
| `--no-cache` | 强制重解析全部 `updates.jsonl` |
| `--prices PATH` | 自定义兜底价表 |
| `--proxy URL` | 覆盖 CLI chat proxy |

环境变量：`GROK_HOME` 可覆盖 `~/.grok`。

---

## macOS 应用打包流程

生成可双击的 **Grok Usage.app**。**不会**写入登录项，**默认不开机自启**。

### 一键打包（推荐）

```bash
cd grok-usage
chmod +x scripts/package-macos-app.sh
./scripts/package-macos-app.sh
```

脚本步骤：

1. `cargo build --release -p grok-usage-tray`
2. 组装 `dist/Grok Usage.app`：
   - `Contents/MacOS/grok-usage-tray` ← release 二进制  
   - `Contents/Resources/AppIcon.icns` ← 图标  
   - `Contents/Info.plist`（`LSUIElement=true` 菜单栏 Agent，Bundle ID `dev.selftool.grok-usage`）
3. 本地 ad-hoc 签名：`codesign --sign -`
4. 安装（覆盖旧版）：**仅** `~/Applications/Grok Usage.app`  
   （个人菜单栏工具，不写入系统 `/Applications`）

### 手动打包（与脚本等价）

```bash
cd grok-usage
cargo build --release -p grok-usage-tray

APP="dist/Grok Usage.app"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"

cp target/release/grok-usage-tray "$APP/Contents/MacOS/"
chmod +x "$APP/Contents/MacOS/grok-usage-tray"
cp crates/grok-usage-tray/assets/AppIcon.icns "$APP/Contents/Resources/AppIcon.icns"

# 编写 Info.plist（完整模板见 scripts/package-macos-app.sh）
# 关键字段：CFBundleExecutable=grok-usage-tray、CFBundleIconFile=AppIcon、
# CFBundleIdentifier=dev.selftool.grok-usage、LSUIElement=true

codesign --force --deep --sign - "$APP"

cp -R "$APP" "$HOME/Applications/"
```

### 打包后启动

```bash
open "$HOME/Applications/Grok Usage.app"
# 或: open -a "Grok Usage"
```

| 路径 | 说明 |
|------|------|
| `dist/Grok Usage.app` | 仓库内构建产物 |
| `~/Applications/Grok Usage.app` | **唯一**安装位置（用户级） |

说明：

- 菜单栏 Agent：Dock 通常不常驻，看状态栏 **百分比** 与图标。
- **重启电脑后需手动再打开一次**——打包流程**从不**配置「登录时打开」。
- 首次打开若被拦截：系统设置 → 隐私与安全性 → 仍要打开（ad-hoc / 本地签名常见提示）。
- 改代码后请重新执行打包脚本，再覆盖安装，才会更新 App 内二进制。

---

## 菜单栏与下拉

- **标题：** 仅订阅百分比（如 `2%`）
- **图标：** `crates/grok-usage-tray/assets/`、`AppIcon.icns`
- **下拉：** Weekly limit + **reset** 时间；**本周期 / 本月 / 今日** token 费用；按模型明细（周期）；上次刷新；Refresh / Quit  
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
~/.grok/auth.json  ──►  billing 鉴权
~/.grok/sessions/**/updates.jsonl  ──►  累加每一次 turn_completed.usage（按 turn，非会话累计）
prices.json（兜底）  ──►  仅当缺少 costUsdTicks
```

不注入 Grok 进程。每次采集重新拉 billing + 扫会话（带磁盘缓存）。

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

### 订阅

`GET https://cli-chat-proxy.grok.com/v1/billing?format=credits`，OAuth 来自 `auth.json`。

### 不声明

- 非官方账单 / 发票  
- 兜底估价可能与真实扣费有偏差  
- 未写入 `turn_completed` 的会话会少计  
- 订阅 **%** 覆盖 Chat / Imagine / Voice / Build；本地 **$** 只统计 Build CLI 会话  


---

## 路线图

- [x] core + CLI + 会话缓存  
- [x] macOS 托盘 + **Grok Usage.app** 打包  
- [ ] Linux / Windows 托盘  
- [ ] 可选 Grok Build 插件调用 `grok-usage status`  

---

## 许可证

[MIT](LICENSE) — Copyright (c) 2026 youfun.

---

**语言 / Language:** [中文](README.zh-CN.md) · [English](README.md)
