# agent-usage

**Language / 语言:** [English](README.md) · [中文](README.zh-CN.md)

Cross-platform monitor for **Grok Build CLI usage** and **Codex subscription quota**.

| Surface | What it shows |
|---------|----------------|
| **Grok subscription** | Weekly limit % from the official billing API |
| **Codex quota** | Dynamic primary/secondary and additional model windows from ChatGPT |
| **Grok token cost** | in / out / cached + USD (server ticks, else API price table) |
| **UI** | Compact combined menu bar (`G 27% · C 37%`) + tray dropdown; CLI for scripts |

**Stack:** Rust core + CLI + tray (macOS menu bar + Windows notification area). Logic is shared in `agent-usage-core`.

```text
crates/
  agent-usage-core/   # Grok + Codex auth/quota, sessions, cache, pricing, format
  agent-usage-cli/    # `agent-usage` binary
  agent-usage-tray/   # menu bar dropdown
scripts/
  package-macos-app.sh   # build .app + install to ~/Applications
  generate-icons.py      # rebuild provider-neutral app/tray icons (Pillow + iconutil)
  check-upstream-usage.sh  # diff usage code vs open-source Grok Build pin
docs/
  UPSTREAM.md        # concept map + GitHub permalinks into xai-org/grok-build
  CODEX.md           # pinned Codex quota protocol/references and risks
upstream.json        # verified commit SHA for usage semantics
prices.json          # fallback API $/1M rates (embedded)
LICENSE              # MIT
```

Not an official xAI or OpenAI product.

**Upstream tracking:** usage reconstruction is pinned to open-source [xai-org/grok-build](https://github.com/xai-org/grok-build). See [docs/UPSTREAM.md](docs/UPSTREAM.md) for file-level hyperlinks and how to re-sync when the CLI changes.

---

## Requirements

- Rust 1.88+ (edition 2021)
- `grok login` so `~/.grok/auth.json` exists (optional if using Codex only)
- `codex login` so `~/.codex/auth.json` exists (optional if using Grok only)
- macOS 13+ for the menu-bar app / `.app`
- Windows 10+ for the system-tray binary (`agent-usage-tray.exe`)
- CLI works on other platforms without a tray

## Build & run

```bash
cd agent-usage
cargo build --release

# CLI
./target/release/agent-usage status
./target/release/agent-usage status --json

# Menu bar / tray binary
./target/release/agent-usage-tray
# Windows: target\release\agent-usage-tray.exe
```

Dev:

```bash
cargo run -p agent-usage-cli -- status
cargo run -p agent-usage-tray
```

### Windows tray notes

Windows has **no menu-bar title** next to the tray icon (`tray-icon` documents `set_title` as unsupported). This app compensates by:

| Surface | Content |
|---------|---------|
| **Tooltip** (hover) | Compact: app name + `G 27% · C 37%` + resets/cost (≤127 UTF-16 units) |
| **Menu headline** | Same combined % as the first (disabled) row |
| **Icon tint** | Color mark (`icon-32.png`); amber ≥70%, red ≥90% used |

If the icon is hidden: **Settings → Personalization → Taskbar → Other system tray icons** and enable **Agent Usage**. Release builds hide the console (`windows_subsystem`).

## GitHub Actions / Releases

| Workflow | Trigger | What it does |
|----------|---------|----------------|
| **CI** | push / PR | `cargo test` + release build on **macOS** and **Windows** |
| **Release** | tag `v*` | Build + zip both platforms → **GitHub Release** assets |

Publish a release:

```bash
# bump version in Cargo.toml workspace.package if needed, then:
git tag v0.2.0
git push origin v0.2.0
```

Assets (example for `v0.2.0`):

| File | Contents |
|------|----------|
| `agent-usage-0.2.0-macos-aarch64.zip` | CLI + tray + `Agent Usage.app` |
| `agent-usage-0.2.0-windows-x64.zip` | `agent-usage.exe` + `agent-usage-tray.exe` |
| `SHA256SUMS.txt` | checksums |

Manual run: **Actions → Release → Run workflow** (check *publish* only when the ref is a `v*` tag).

Local packaging helpers:

```bash
INSTALL_APP=0 ./scripts/package-macos-app.sh
pwsh ./scripts/package-windows.ps1
```

| Flag | Meaning |
|------|---------|
| `--json` | Machine-readable snapshot |
| `--no-sub` | Skip billing API |
| `--no-tokens` | Skip Grok session token scan |
| `--no-codex` | Skip the Codex quota API |
| `--no-cache` | Re-parse all `updates.jsonl` |
| `--prices PATH` | Override fallback price table |
| `--proxy URL` | Override CLI chat proxy base |

Env: `GROK_HOME` overrides `~/.grok`; `CODEX_HOME` overrides `~/.codex`.

---

## Packaging the macOS app

Produces a double-clickable **Agent Usage.app**. **Does not** add a login item (no boot auto-start).

### One-shot (recommended)

```bash
cd agent-usage
chmod +x scripts/package-macos-app.sh
./scripts/package-macos-app.sh

# Build dist only; do not copy into ~/Applications
INSTALL_APP=0 ./scripts/package-macos-app.sh
```

The renamed bundle does not delete an existing `~/Applications/Grok Usage.app`; remove the old app manually after confirming **Agent Usage.app** works.

What the script does:

1. `cargo build --release -p agent-usage-tray`
2. Assemble `dist/Agent Usage.app`:
   - `Contents/MacOS/agent-usage-tray` ← release binary
   - `Contents/Resources/AppIcon.icns` ← tray assets  
   - `Contents/Info.plist` (`LSUIElement=true` menu-bar agent, bundle id `dev.selftool.agent-usage`)
3. Ad-hoc `codesign --sign -` for local use
4. Install (overwrite if present): **`~/Applications/Agent Usage.app` only**
   (personal menu-bar app — not copied into system `/Applications`)

### Manual steps (same result)

```bash
cd agent-usage
cargo build --release -p agent-usage-tray

APP="dist/Agent Usage.app"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"

cp target/release/agent-usage-tray "$APP/Contents/MacOS/"
chmod +x "$APP/Contents/MacOS/agent-usage-tray"
cp crates/agent-usage-tray/assets/AppIcon.icns "$APP/Contents/Resources/AppIcon.icns"

# Write Info.plist (see scripts/package-macos-app.sh for the full template)
# Required keys: CFBundleExecutable=agent-usage-tray, CFBundleIconFile=AppIcon,
# CFBundleIdentifier=dev.selftool.agent-usage, LSUIElement=true

codesign --force --deep --sign - "$APP"

cp -R "$APP" "$HOME/Applications/"
```

### Launch after packaging

```bash
open "$HOME/Applications/Agent Usage.app"
# or: open -a "Agent Usage"
```

| Path | Role |
|------|------|
| `dist/Agent Usage.app` | Build output in the repo |
| `~/Applications/Agent Usage.app` | **Only** install location (per-user) |

Notes:

- Menu-bar agent: little/no Dock icon; look at the status bar for **%** and the app icon.
- After reboot, **open the app again manually** — packaging never configures Login Items.
- First open may require **System Settings → Privacy & Security** (“Open Anyway”) because of ad-hoc signature / unsigned-local build.
- Rebuild + re-run the package script after code changes to refresh the installed app.

---

## Menu bar & dropdown

- **Title:** active provider percentages (e.g. `G 27% · C 37%`); Grok-only keeps the original `27%` form
- **Icon:** packaged mark (`crates/agent-usage-tray/assets/`, `AppIcon.icns`)
- **Dropdown:** Grok Weekly limit; Codex dynamic windows/additional model limits/reset credits; Grok token cost for **Weekly limit period / This month / Today**; last update; Refresh / Quit
- **Token display:** compact units (`11.4M`, `84.2K`)
- Auto-refresh ~60s (or Refresh)

### Weekly limit period = same clock as quota %

Token **Weekly limit period** uses billing `period_start` … `period_end` — the **same** interval as subscription Weekly limit / ~7-day reset.

| Window | Meaning |
|--------|---------|
| **Weekly limit period** | Same as Weekly limit pool from billing |
| **This month** | Local calendar month |
| **Today** | Local calendar day |

---

## How monitoring works

```text
~/.grok/auth.json  ──►  Bearer for Grok billing API
~/.codex/auth.json ──►  Bearer + account id for read-only Codex quota API
~/.grok/sessions/**/updates.jsonl  ──►  sum every turn_completed.usage (per-turn, not cumulative)
prices.json (fallback)  ──►  only if Grok costUsdTicks is missing
```

No process injection. Each collect independently reads the configured providers; one provider failing does not hide the other. OAuth tokens are never logged, cached, refreshed, or rewritten.

**Important:** Grok Build writes `usage` on each `turn_completed` for **that turn only** (frozen `prompt_usage`; session ledger is in-memory only). This tool sums all turns whose timestamp falls in the window (`today` / weekly period / month). Taking only the last turn under-counts multi-turn sessions badly. Details and upstream links: [docs/UPSTREAM.md](docs/UPSTREAM.md).

### Session cache

| Item | Detail |
|------|--------|
| Path | `~/.grok/usage-cache/sessions.json` |
| Key | Absolute path of `updates.jsonl` |
| Value | Per-turn usage rows (cache v3) + optional tray `uiLocale` |
| Invalidate | Session entries: `mtime` + `size` / version; **`uiLocale` is kept** across version bumps |
| Disable | `--no-cache` (session reparse only; locale still in the same file) |

Tray language (EN / 中文 / 日本語): defaults to the system locale; switching via the **文A** menu writes `uiLocale` into the same cache file (no second store).

---

## Cost calculation basis

Subscription **%** and token **$** are different systems.

### Priority

| Priority | Source | Formula |
|----------|--------|---------|
| **1** | Session `costUsdTicks` (when trustworthy) | `usd = ticks / 1e10` (same as Grok Build) |
| **2** | `prices.json` from [docs.x.ai pricing](https://docs.x.ai/developers/pricing) | uncached×in + cached×cache + out×out per 1M — **not** used if incomplete/partial |

Fail-closed (matches Grok Build `scrub_untrustworthy_costs`): if wire has `usageIsIncomplete` or `costIsPartial`, **drop cost** for that turn (tokens still count). Absence of $ means untrusted, not free.

`cost_source`: `server_ticks` | `server_ticks_partial_window` | `price_table` | `mixed_or_price_table` | `scrubbed_untrustworthy`.

### Fallback rates (short context &lt; 200k), USD / 1M tokens

| Model | In | Cached | Out |
|-------|---:|-------:|----:|
| grok-4.5 | 2.00 | 0.30 | 6.00 |
| grok-4.3 / 4.20 | 1.25 | 0.20 | 2.50 |
| grok-build-0.1 | 1.00 | 0.20 | 2.00 |

Long context (≥ 200k): 2× those rates. Aliases live in `prices.json`.

### Grok subscription

`GET https://cli-chat-proxy.grok.com/v1/billing?format=credits` with OAuth from `~/.grok/auth.json`.

### Codex subscription quota

`GET https://chatgpt.com/backend-api/wham/usage` with the ChatGPT OAuth access token and account id from `~/.codex/auth.json`. Window labels come from `limit_window_seconds`; missing slots remain unknown rather than becoming `0%`. This is a read-only internal ChatGPT endpoint: the app never consumes reset credits. Protocol details, pinned source links, auth compatibility, and stability risks are in [docs/CODEX.md](docs/CODEX.md).

### Not claimed

- Not an invoice or official billing UI  
- Fallback estimates can diverge from true charges  
- Incomplete sessions under-count until `turn_completed` is written  
- Grok subscription **%** covers Chat / Imagine / Voice / Build; local **$** is Build CLI sessions only
- Codex quota is not OpenAI Platform API billing and the internal endpoint may change


---

## Roadmap

- [x] Grok core + CLI + session cache
- [x] read-only Codex subscription quota + multi-provider failure isolation
- [x] macOS tray + **Agent Usage.app** packaging
- [ ] Linux / Windows tray  
- [ ] Optional Grok Build plugin wrapping `agent-usage status`

---

## License

[MIT](LICENSE) — Copyright (c) 2026 youfun.

---

**Language / 语言:** [English](README.md) · [中文](README.zh-CN.md)
