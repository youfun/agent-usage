# Codex quota integration

`agent-usage` v0.2 adds a **read-only** Codex subscription quota collector. It is
independent of Grok billing/session collection, so Grok-only, Codex-only, and
combined installations all remain usable.

## Wire contract

```http
GET https://chatgpt.com/backend-api/wham/usage
Authorization: Bearer <tokens.access_token>
chatgpt-account-id: <tokens.account_id>
originator: Codex Desktop
Accept: application/json
```

The request also sends the language/fetch/priority headers used by the reference
implementations. The endpoint returns a nullable main `rate_limit`, optional
additional feature/model limits, and reset-credit metadata. Each rate limit can
contain nullable `primary_window` and `secondary_window` values:

```json
{
  "plan_type": "plus",
  "rate_limit": {
    "allowed": true,
    "limit_reached": false,
    "primary_window": {
      "used_percent": 12,
      "limit_window_seconds": 18000,
      "reset_after_seconds": 1234,
      "reset_at": 1730000000
    },
    "secondary_window": null
  }
}
```

The UI derives `5h`, `7d`, and other labels from `limit_window_seconds`; it does
not assume that a response slot always has one fixed duration. `reset_at` is a
Unix timestamp in seconds and is preferred for display. `used_percent` means
**used**, not remaining.

## Credential loading

Default path: `~/.codex/auth.json`. `CODEX_HOME` overrides `~/.codex`.

The official nested shape is supported directly:

```json
{
  "tokens": {
    "access_token": "…",
    "id_token": "…",
    "account_id": "…"
  }
}
```

For compatibility with import/export tools, common flat snake_case/camelCase
aliases are also accepted. An explicit account id wins; otherwise the loader can
read `chatgpt_account_id` from the JWT object keyed by
`https://api.openai.com/auth` (or from the top level) in the locally stored
ID/access token. JWT payload decoding is identity metadata extraction, not
signature verification.

Tokens are held only in memory. They are never printed, logged, cached, or
written back. This project deliberately does **not** refresh OAuth tokens or
consume rate-limit reset credits. Codex CLI remains the owner of `auth.json`; if
the usage call returns 401, use/run Codex or execute `codex login` again.

## Reference implementations

Implementation research was pinned to these local/open-source revisions:

- OpenAI Codex `7ec480dda5792b8d54286c72f3e36bbdb267d0c3`
  - [`rate_limit_resets.rs`](https://github.com/openai/codex/blob/7ec480dda5792b8d54286c72f3e36bbdb267d0c3/codex-rs/backend-client/src/client/rate_limit_resets.rs#L80-L84) selects `/wham/usage` for the ChatGPT API path.
  - [`rate_limit_window_snapshot.rs`](https://github.com/openai/codex/blob/7ec480dda5792b8d54286c72f3e36bbdb267d0c3/codex-rs/codex-backend-openapi-models/src/models/rate_limit_window_snapshot.rs#L13-L22) defines `used_percent`, window seconds, and reset fields.
  - [`rate_limit_status_payload.rs`](https://github.com/openai/codex/blob/7ec480dda5792b8d54286c72f3e36bbdb267d0c3/codex-rs/codex-backend-openapi-models/src/models/rate_limit_status_payload.rs#L13-L53) confirms nullable rate-limit, credits, spend-control, and additional-limit fields.
- sub2api `4a5665da5b2c6b83c4597844ea6e573746c821b1`
  - [`openai_quota_service.go`](https://github.com/Wei-Shaw/sub2api/blob/4a5665da5b2c6b83c4597844ea6e573746c821b1/backend/internal/service/openai_quota_service.go#L16-L76) provides the endpoint and narrow response DTO.
  - [request headers and timeout](https://github.com/Wei-Shaw/sub2api/blob/4a5665da5b2c6b83c4597844ea6e573746c821b1/backend/internal/service/openai_quota_service.go#L112-L156)
  - [Codex auth import aliases/JWT fallback](https://github.com/Wei-Shaw/sub2api/blob/4a5665da5b2c6b83c4597844ea6e573746c821b1/backend/internal/handler/admin/account_codex_import.go#L469-L680)
- auth2api_ex local checkout `c3b7d83f8c61d93e6cb2f8f57e0501b4665795ea`
  - `lib/auth2api_ex/openai_quota_service.ex` independently confirms the same read endpoint and headers.
  - `lib/auth2api_ex/auth/codex_oauth.ex` documents the namespaced account-id claim.
  - The checkout's GitHub remote is not publicly readable, so these are recorded as local evidence rather than broken public permalinks.

The Rust `reqwest` request was also smoke-tested against the endpoint with the
local Codex login and received HTTP 200 with a parsed quota snapshot. No identity
or token values are recorded here.

## Stability and failure behavior

`/backend-api/wham/usage` is a ChatGPT internal endpoint, not a public,
versioned OpenAI API. It can change or be blocked by upstream anti-bot/TLS
controls. Failures are visible as `codexError`; they are never converted to
`0%`. A Codex failure does not suppress Grok data, and a missing Grok login does
not suppress Codex data.

Covered fixtures/tests include:

- official nested and compatible flat auth shapes;
- JWT account-id fallback;
- nullable/dynamic main and additional windows;
- required Authorization/account/originator request headers;
- a local mock HTTP response;
- a real read-only HTTP smoke test during development.
