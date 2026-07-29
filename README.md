# grok-usage

**Language / 语言:** [English](README.md) · [中文](README.zh-CN.md)

Cross-platform monitor for **Grok Build CLI** usage.

| Surface | What it shows |
|---------|----------------|
| **Subscription** | Weekly limit % from official billing API |
| **Token cost** | in / out / cached + USD (server ticks, else API price table) |
| **Windows** | Weekly limit period · this month · today |
| **UI** | Compact menu bar (`2%`) + tray dropdown; CLI for scripts |

**Stack:** Rust core + CLI + tray (macOS first). Logic is shared so Linux/Windows trays can reuse the same crate later.

```text
crates/
  grok-usage-core/   # auth, billing, sessions, cache, pricing, format
  grok-usage-cli/    # `grok-usage` binary
  grok-usage-tray/   # menu bar dropdown
scripts/
  package-macos-app.sh   # build .app + install to ~/Applications
  check-upstream-usage.sh  # diff usage code vs open-source Grok Build pin
docs/
  UPSTREAM.md        # concept map + GitHub permalinks into xai-org/grok-build
upstream.json        # verified commit SHA for usage semantics
prices.json          # fallback API $/1M rates (embedded)
LICENSE              # MIT
```

Not an official xAI product.

**Upstream tracking:** usage reconstruction is pinned to open-source [xai-org/grok-build](https://github.com/xai-org/grok-build). See [docs/UPSTREAM.md](docs/UPSTREAM.md) for file-level hyperlinks and how to re-sync when the CLI changes.

---

## Requirements

- Rust 1.75+ (edition 2021)
- `grok login` so `~/.grok/auth.json` exists
- macOS 13+ for the tray / `.app` (CLI works on other platforms)

## Build & run

```bash
cd grok-usage
cargo build --release

# CLI
./target/release/grok-usage status
./target/release/grok-usage status --json

# Menu bar binary (no .app)
./target/release/grok-usage-tray
```

Dev:

```bash
cargo run -p grok-usage-cli -- status
cargo run -p grok-usage-tray
```

| Flag | Meaning |
|------|---------|
| `--json` | Machine-readable snapshot |
| `--no-sub` | Skip billing API |
| `--no-tokens` | Skip session token scan |
| `--no-cache` | Re-parse all `updates.jsonl` |
| `--prices PATH` | Override fallback price table |
| `--proxy URL` | Override CLI chat proxy base |

Env: `GROK_HOME` overrides `~/.grok`.

---

## Packaging the macOS app

Produces a double-clickable **Grok Usage.app**. **Does not** add a login item (no boot auto-start).

### One-shot (recommended)

```bash
cd grok-usage
chmod +x scripts/package-macos-app.sh
./scripts/package-macos-app.sh
```

What the script does:

1. `cargo build --release -p grok-usage-tray`
2. Assemble `dist/Grok Usage.app`:
   - `Contents/MacOS/grok-usage-tray` ← release binary  
   - `Contents/Resources/AppIcon.icns` ← tray assets  
   - `Contents/Info.plist` (`LSUIElement=true` menu-bar agent, bundle id `dev.selftool.grok-usage`)
3. Ad-hoc `codesign --sign -` for local use
4. Install (overwrite if present): **`~/Applications/Grok Usage.app` only**  
   (personal menu-bar app — not copied into system `/Applications`)

### Manual steps (same result)

```bash
cd grok-usage
cargo build --release -p grok-usage-tray

APP="dist/Grok Usage.app"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"

cp target/release/grok-usage-tray "$APP/Contents/MacOS/"
chmod +x "$APP/Contents/MacOS/grok-usage-tray"
cp crates/grok-usage-tray/assets/AppIcon.icns "$APP/Contents/Resources/AppIcon.icns"

# Write Info.plist (see scripts/package-macos-app.sh for the full template)
# Required keys: CFBundleExecutable=grok-usage-tray, CFBundleIconFile=AppIcon,
# CFBundleIdentifier=dev.selftool.grok-usage, LSUIElement=true

codesign --force --deep --sign - "$APP"

cp -R "$APP" "$HOME/Applications/"
```

### Launch after packaging

```bash
open "$HOME/Applications/Grok Usage.app"
# or: open -a "Grok Usage"
```

| Path | Role |
|------|------|
| `dist/Grok Usage.app` | Build output in the repo |
| `~/Applications/Grok Usage.app` | **Only** install location (per-user) |

Notes:

- Menu-bar agent: little/no Dock icon; look at the status bar for **%** and the app icon.
- After reboot, **open the app again manually** — packaging never configures Login Items.
- First open may require **System Settings → Privacy & Security** (“Open Anyway”) because of ad-hoc signature / unsigned-local build.
- Rebuild + re-run the package script after code changes to refresh the installed app.

---

## Menu bar & dropdown

- **Title:** subscription percent only (e.g. `2%`)
- **Icon:** packaged mark (`crates/grok-usage-tray/assets/`, `AppIcon.icns`)
- **Dropdown:** Weekly limit + **reset** time; token cost for **Weekly limit period / This month / Today**; per-model rows (period); last update; Refresh / Quit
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
~/.grok/auth.json  ──►  Bearer for billing API
~/.grok/sessions/**/updates.jsonl  ──►  sum every turn_completed.usage (per-turn, not cumulative)
prices.json (fallback)  ──►  only if costUsdTicks missing
```

No process injection. Each collect re-reads billing + sessions (with disk cache).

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

### Subscription

`GET https://cli-chat-proxy.grok.com/v1/billing?format=credits` with OAuth from `auth.json`.

### Not claimed

- Not an invoice or official billing UI  
- Fallback estimates can diverge from true charges  
- Incomplete sessions under-count until `turn_completed` is written  
- Subscription **%** covers Chat / Imagine / Voice / Build; local **$** is Build CLI sessions only  


---

## Roadmap

- [x] core + CLI + session cache  
- [x] macOS tray + **Grok Usage.app** packaging  
- [ ] Linux / Windows tray  
- [ ] Optional Grok Build plugin wrapping `grok-usage status`  

---

## License

[MIT](LICENSE) — Copyright (c) 2026 youfun.

---

**Language / 语言:** [English](README.md) · [中文](README.zh-CN.md)
