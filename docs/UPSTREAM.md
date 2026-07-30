# Upstream tracking — Grok Build CLI

This project is **not** a fork of Grok Build. It **reconstructs** subscription % and Build CLI token cost by reading:

1. Official billing API (same proxy the CLI uses)
2. Local session logs (`~/.grok/sessions/**/updates.jsonl`) written by Grok Build

When xAI changes how usage is ledgered or written to disk, **re-verify against the open-source CLI** and update this pin.

---

## Pin (last verified)

| Field | Value |
|-------|--------|
| **Repo** | [xai-org/grok-build](https://github.com/xai-org/grok-build) |
| **Verified commit** | [`b189869b7755d2b482969acf6c92da3ecfeffd36`](https://github.com/xai-org/grok-build/commit/b189869b7755d2b482969acf6c92da3ecfeffd36) |
| **Commit subject** | Publish harness and TUI open-source (first public OSS drop) |
| **Local machine file** | [`upstream.json`](../upstream.json) (same SHA for scripts) |
| **Verified date** | 2026-07-28 |
| **Verified by** | Source review + live `~/.grok/sessions` cross-check |

Update `upstream.json` + this table whenever you re-verify against a newer commit.

---

## Concept map (official → agent-usage)

| Official concept | Upstream source | Our code |
|------------------|-----------------|----------|
| Per-call fold ledger | [`usage.rs`](https://github.com/xai-org/grok-build/blob/b189869b7755d2b482969acf6c92da3ecfeffd36/crates/codegen/xai-chat-state/src/usage.rs) `UsageLedger` / `UsageTotals` | `TokenBucket` + merge in `sessions.rs` |
| Prompt vs session ledger | [`state.rs`](https://github.com/xai-org/grok-build/blob/b189869b7755d2b482969acf6c92da3ecfeffd36/crates/codegen/xai-chat-state/src/actor/state.rs) `prompt_usage` / `session_usage` | Disk only has **prompt** bills; we **Σ turns** |
| Prompt ledger reset each user turn | [`mutations.rs`](https://github.com/xai-org/grok-build/blob/b189869b7755d2b482969acf6c92da3ecfeffd36/crates/codegen/xai-chat-state/src/actor/mutations.rs) `increment_prompt_index` | Do **not** take last turn only |
| Wire `TurnCompleted.usage` | [`notification.rs`](https://github.com/xai-org/grok-build/blob/b189869b7755d2b482969acf6c92da3ecfeffd36/crates/codegen/xai-grok-shell/src/extensions/notification.rs) `PromptUsage` | Parse `turn_completed` rows in `updates.jsonl` |
| Emit terminal | [`turn_completion.rs`](https://github.com/xai-org/grok-build/blob/b189869b7755d2b482969acf6c92da3ecfeffd36/crates/codegen/xai-grok-shell/src/session/turn_completion.rs) + [`turn_end.rs`](https://github.com/xai-org/grok-build/blob/b189869b7755d2b482969acf6c92da3ecfeffd36/crates/codegen/xai-grok-shell/src/session/acp_session_impl/turn_end.rs) | Same event name `sessionUpdate: turn_completed` |
| Freeze prompt bill | [`turn.rs`](https://github.com/xai-org/grok-build/blob/b189869b7755d2b482969acf6c92da3ecfeffd36/crates/codegen/xai-grok-shell/src/session/acp_session_impl/turn.rs) `freeze_prompt_usage` | One usage object per user turn |
| USD ticks scale | [`notification.rs`](https://github.com/xai-org/grok-build/blob/b189869b7755d2b482969acf6c92da3ecfeffd36/crates/codegen/xai-grok-shell/src/extensions/notification.rs) `USD_TICKS_PER_USD = 1e10` | `pricing::USD_TICKS_PER_USD` |
| Scrub untrustworthy cost | `PromptUsage::scrub_untrustworthy_costs` | Implemented: drop `$` on `usageIsIncomplete` / `costIsPartial`; no price_table fill-in |
| Wire cost capture | [`conversation.rs`](https://github.com/xai-org/grok-build/blob/b189869b7755d2b482969acf6c92da3ecfeffd36/crates/codegen/xai-grok-sampling-types/src/conversation.rs) `reported_cost_ticks` | `costUsdTicks` / null |
| Responses cost metadata | [`client.rs`](https://github.com/xai-org/grok-build/blob/b189869b7755d2b482969acf6c92da3ecfeffd36/crates/codegen/xai-grok-sampler/src/client.rs) `cost_in_usd_ticks` | Server ticks, not local price table |
| Full `inputTokens` includes cache | `PromptUsageModel` docs in `notification.rs` | `input_tokens` is full; show `cached` separately |
| `numTurns` = main loop rounds | `UsageLedger.main_loop_model_calls` | `model_calls` on totals; `turns` = count of `turn_completed` |

### Invariant we rely on (re-check after every CLI upgrade)

```text
session_usage (in memory, not on disk)
  ≈  Σ  TurnCompleted.usage   over all user prompts in the session

Each TurnCompleted.usage is the frozen prompt_usage for that user turn,
NOT a running session cumulative total.
```

If upstream ever writes **session-cumulative** usage on the last turn only, reverse the sum strategy.

---

## Key upstream files (permalinks @ pin)

| Path | Why it matters |
|------|----------------|
| […/xai-chat-state/src/usage.rs](https://github.com/xai-org/grok-build/blob/b189869b7755d2b482969acf6c92da3ecfeffd36/crates/codegen/xai-chat-state/src/usage.rs) | Fold math, cost partial flags |
| […/xai-chat-state/src/actor/mutations.rs](https://github.com/xai-org/grok-build/blob/b189869b7755d2b482969acf6c92da3ecfeffd36/crates/codegen/xai-chat-state/src/actor/mutations.rs) | Record call / subagent / clear prompt |
| […/xai-chat-state/src/actor/state.rs](https://github.com/xai-org/grok-build/blob/b189869b7755d2b482969acf6c92da3ecfeffd36/crates/codegen/xai-chat-state/src/actor/state.rs) | prompt vs session ledgers not persisted |
| […/xai-grok-shell/src/extensions/notification.rs](https://github.com/xai-org/grok-build/blob/b189869b7755d2b482969acf6c92da3ecfeffd36/crates/codegen/xai-grok-shell/src/extensions/notification.rs) | Wire `PromptUsage`, ticks→USD, ACP vs headless |
| […/xai-grok-shell/src/session/turn_completion.rs](https://github.com/xai-org/grok-build/blob/b189869b7755d2b482969acf6c92da3ecfeffd36/crates/codegen/xai-grok-shell/src/session/turn_completion.rs) | Durable terminal shape |
| […/xai-grok-sampling-types/src/conversation.rs](https://github.com/xai-org/grok-build/blob/b189869b7755d2b482969acf6c92da3ecfeffd36/crates/codegen/xai-grok-sampling-types/src/conversation.rs) | `TokenUsage`, `reported_cost_ticks` |
| […/xai-grok-sampler/src/client.rs](https://github.com/xai-org/grok-build/blob/b189869b7755d2b482969acf6c92da3ecfeffd36/crates/codegen/xai-grok-sampler/src/client.rs) | Wire `cost_in_usd_ticks` / cumulative call notes |

Browse the pin tree:  
https://github.com/xai-org/grok-build/tree/b189869b7755d2b482969acf6c92da3ecfeffd36

---

## How to re-sync after a Grok CLI update

### 1. Point at a clone

```bash
# shallow is fine
git clone --filter=blob:none https://github.com/xai-org/grok-build.git /tmp/grok-build
# or use an existing clone
export GROK_BUILD_SRC=/path/to/grok-build
```

### 2. Diff usage-related paths since our pin

```bash
./scripts/check-upstream-usage.sh
# or:
./scripts/check-upstream-usage.sh --src "$GROK_BUILD_SRC" --since "$(jq -r .commit upstream.json)"
```

Inspect:

```bash
git -C "$GROK_BUILD_SRC" log --oneline \
  b189869b7755d2b482969acf6c92da3ecfeffd36..HEAD -- \
  crates/codegen/xai-chat-state/src/usage.rs \
  crates/codegen/xai-chat-state/src/actor/mutations.rs \
  crates/codegen/xai-chat-state/src/actor/state.rs \
  crates/codegen/xai-grok-shell/src/extensions/notification.rs \
  crates/codegen/xai-grok-shell/src/session/turn_completion.rs \
  crates/codegen/xai-grok-shell/src/session/acp_session_impl/turn_end.rs \
  crates/codegen/xai-grok-shell/src/session/acp_session_impl/turn.rs \
  crates/codegen/xai-grok-sampling-types/src/conversation.rs \
  crates/codegen/xai-grok-sampler/src/client.rs
```

### 3. Re-check invariants on a real session

```bash
# After using Grok Build, inspect whether usage is still per-turn:
python3 - <<'PY'
# consecutive turn_completed inputTokens should NOT be monotonic session totals
# (decreases between turns are expected)
PY
./target/release/agent-usage status
```

### 4. Bump the pin

1. Set `upstream.json` → new `commit`, `date`, optional `notes`
2. Update permalink SHAs in this file (search-replace old SHA)
3. Adjust `sessions.rs` / `pricing.rs` if wire or ledger semantics changed
4. Note the change in README / CHANGELOG if you keep one

---

## What we intentionally do **not** track

| Upstream | Why |
|----------|-----|
| Full agent / TUI / tools | Out of scope for usage monitor |
| `session_usage` in memory | Not written to `updates.jsonl` |
| Headless `total_cost_usd` float path | We read ACP-shaped `costUsdTicks` on session logs |
| Chat / Imagine / Voice product usage | Weekly limit % is shared; local `$` is Build CLI only |

---

## Related in this repo

| File | Role |
|------|------|
| [`upstream.json`](../upstream.json) | Machine-readable pin |
| [`scripts/check-upstream-usage.sh`](../scripts/check-upstream-usage.sh) | Diff helper vs pin |
| `crates/agent-usage-core/src/sessions.rs` | Sum-of-turns reconstruction |
| `crates/agent-usage-core/src/pricing.rs` | Ticks scale + fallback rates |
| `crates/agent-usage-core/src/billing.rs` | Subscription weekly % |
