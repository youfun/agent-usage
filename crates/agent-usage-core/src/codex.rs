//! Read-only Codex subscription quota support.
//!
//! Codex CLI stores OAuth credentials in `~/.codex/auth.json`. The ChatGPT
//! backend exposes the active rate-limit windows at `/backend-api/wham/usage`.
//! This module only reads the credential file and queries that endpoint; it
//! never refreshes, rewrites, logs, or persists tokens.

use std::fs;
use std::path::Path;
use std::time::Duration;

use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD};
use base64::Engine;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::paths::CodexPaths;

pub const CODEX_USAGE_URL: &str = "https://chatgpt.com/backend-api/wham/usage";

#[derive(Debug, Error)]
pub enum CodexAuthError {
    #[error("Codex auth file not found: {0} (run `codex login`)")]
    Missing(String),
    #[error("failed to read Codex auth file: {0}")]
    Io(#[from] std::io::Error),
    #[error("failed to parse Codex auth.json: {0}")]
    Parse(#[from] serde_json::Error),
    #[error("no usable OAuth access token in Codex auth.json (run `codex login`)")]
    MissingAccessToken,
    #[error("no ChatGPT account id in Codex auth.json (run `codex login` again)")]
    MissingAccountId,
}

/// Credentials loaded from the official Codex CLI auth file.
#[derive(Clone)]
pub struct CodexAuth {
    pub access_token: String,
    pub account_id: String,
}

impl CodexAuth {
    pub fn load(paths: &CodexPaths) -> Result<Self, CodexAuthError> {
        Self::load_from_path(&paths.auth_json)
    }

    /// Parse the official nested format plus the common flat aliases accepted
    /// by sub2api/auth2api-style importers.
    pub fn load_from_path(path: &Path) -> Result<Self, CodexAuthError> {
        if !path.is_file() {
            return Err(CodexAuthError::Missing(path.display().to_string()));
        }
        let raw = fs::read_to_string(path)?;
        let value: serde_json::Value = serde_json::from_str(&raw)?;

        let access_token = first_string(
            &value,
            &[
                &["tokens", "access_token"],
                &["tokens", "accessToken"],
                &["access_token"],
                &["accessToken"],
                &["token"],
            ],
        )
        .ok_or(CodexAuthError::MissingAccessToken)?;

        let explicit_account_id = first_string(
            &value,
            &[
                &["tokens", "account_id"],
                &["tokens", "chatgpt_account_id"],
                &["tokens", "chatgptAccountId"],
                &["chatgpt_account_id"],
                &["chatgptAccountId"],
                &["account_id"],
                &["accountId"],
                &["account", "account_id"],
                &["account", "chatgpt_account_id"],
                &["organization_id"],
                &["organizationId"],
            ],
        );
        let id_token = first_string(
            &value,
            &[
                &["tokens", "id_token"],
                &["tokens", "idToken"],
                &["id_token"],
                &["idToken"],
            ],
        );
        let account_id = explicit_account_id
            .or_else(|| id_token.as_deref().and_then(jwt_account_id))
            .or_else(|| jwt_account_id(&access_token))
            .ok_or(CodexAuthError::MissingAccountId)?;

        Ok(Self {
            access_token,
            account_id,
        })
    }
}

fn first_string(value: &serde_json::Value, paths: &[&[&str]]) -> Option<String> {
    paths.iter().find_map(|path| {
        let mut current = value;
        for key in *path {
            current = current.get(*key)?;
        }
        current
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    })
}

/// Decode identity metadata from a locally stored JWT payload. This does not
/// verify the signature and is used only as an account-id fallback for the
/// already selected OAuth token, matching the reference importers.
fn jwt_account_id(token: &str) -> Option<String> {
    let payload = token.split('.').nth(1)?;
    let bytes = URL_SAFE_NO_PAD
        .decode(payload)
        .or_else(|_| URL_SAFE.decode(payload))
        .or_else(|_| STANDARD_NO_PAD.decode(payload))
        .or_else(|_| STANDARD.decode(payload))
        .ok()?;
    let claims: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    first_string(
        &claims,
        &[
            &["https://api.openai.com/auth", "chatgpt_account_id"],
            &["chatgpt_account_id"],
        ],
    )
}

fn deserialize_null_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de> + Default,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

#[derive(Debug, Error)]
pub enum CodexUsageError {
    #[error("Codex usage HTTP error: {0}")]
    Http(#[from] reqwest::Error),
    #[error("Codex usage API returned {status}: {body}")]
    Status { status: u16, body: String },
    #[error("failed to parse Codex usage response: {0}")]
    Parse(#[from] serde_json::Error),
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all(serialize = "camelCase", deserialize = "snake_case"))]
pub struct CodexRateLimitWindow {
    pub used_percent: f64,
    pub limit_window_seconds: i64,
    pub reset_after_seconds: i64,
    pub reset_at: i64,
}

impl CodexRateLimitWindow {
    /// Stable label derived from the actual upstream window, not from whether
    /// it happened to occupy the primary or secondary response slot.
    pub fn window_label(&self) -> String {
        format_window_seconds(self.limit_window_seconds)
    }

    pub fn reset_at_utc(&self) -> Option<DateTime<Utc>> {
        (self.reset_at > 0)
            .then(|| DateTime::from_timestamp(self.reset_at, 0))
            .flatten()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all(serialize = "camelCase", deserialize = "snake_case"))]
pub struct CodexRateLimit {
    #[serde(default)]
    pub allowed: bool,
    #[serde(default)]
    pub limit_reached: bool,
    #[serde(default)]
    pub primary_window: Option<CodexRateLimitWindow>,
    #[serde(default)]
    pub secondary_window: Option<CodexRateLimitWindow>,
}

impl CodexRateLimit {
    pub fn headline_window(&self) -> Option<&CodexRateLimitWindow> {
        self.primary_window
            .as_ref()
            .or(self.secondary_window.as_ref())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all(serialize = "camelCase", deserialize = "snake_case"))]
pub struct CodexAdditionalRateLimit {
    #[serde(default)]
    pub limit_name: String,
    #[serde(default)]
    pub metered_feature: String,
    #[serde(default)]
    pub rate_limit: Option<CodexRateLimit>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all(serialize = "camelCase", deserialize = "snake_case"))]
pub struct CodexResetCredits {
    #[serde(default)]
    pub available_count: i64,
    #[serde(default)]
    pub applicable_available_count: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all(serialize = "camelCase", deserialize = "snake_case"))]
pub struct CodexCredits {
    #[serde(default)]
    pub has_credits: Option<bool>,
    #[serde(default)]
    pub unlimited: Option<bool>,
    #[serde(default)]
    pub overage_limit_reached: Option<bool>,
    #[serde(default)]
    pub balance: Option<serde_json::Value>,
}

/// Typed, narrow projection of the read-only `/wham/usage` response.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all(serialize = "camelCase", deserialize = "snake_case"))]
pub struct CodexUsage {
    #[serde(default)]
    pub user_id: Option<String>,
    #[serde(default)]
    pub account_id: Option<String>,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub plan_type: Option<String>,
    #[serde(default)]
    pub rate_limit: Option<CodexRateLimit>,
    #[serde(default)]
    pub code_review_rate_limit: Option<CodexRateLimit>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub additional_rate_limits: Vec<CodexAdditionalRateLimit>,
    #[serde(default)]
    pub rate_limit_reset_credits: Option<CodexResetCredits>,
    #[serde(default)]
    pub credits: Option<CodexCredits>,
}

impl CodexUsage {
    pub fn headline_window(&self) -> Option<&CodexRateLimitWindow> {
        self.rate_limit.as_ref()?.headline_window()
    }
}

/// Query the active Codex subscription rate-limit windows.
pub fn fetch_codex_usage(auth: &CodexAuth) -> Result<CodexUsage, CodexUsageError> {
    fetch_codex_usage_from_url(auth, CODEX_USAGE_URL)
}

fn fetch_codex_usage_from_url(
    auth: &CodexAuth,
    usage_url: &str,
) -> Result<CodexUsage, CodexUsageError> {
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()?;

    let response = client
        .get(usage_url)
        .bearer_auth(&auth.access_token)
        .header("chatgpt-account-id", &auth.account_id)
        .header("originator", "Codex Desktop")
        .header("oai-language", "zh-CN")
        .header("accept", "application/json")
        .header("sec-fetch-site", "none")
        .header("sec-fetch-mode", "no-cors")
        .header("sec-fetch-dest", "empty")
        .header("priority", "u=4, i")
        .header(
            "user-agent",
            format!("codex_cli_rs/agent-usage-{}", env!("CARGO_PKG_VERSION")),
        )
        .send()?;

    let status = response.status();
    let body = response.text()?;
    if !status.is_success() {
        return Err(CodexUsageError::Status {
            status: status.as_u16(),
            body: body.chars().take(500).collect(),
        });
    }

    Ok(serde_json::from_str(&body)?)
}

fn format_window_seconds(seconds: i64) -> String {
    if seconds <= 0 {
        return "window".into();
    }
    const DAY: i64 = 24 * 60 * 60;
    const HOUR: i64 = 60 * 60;
    const MINUTE: i64 = 60;
    if seconds % DAY == 0 {
        format!("{}d", seconds / DAY)
    } else if seconds % HOUR == 0 {
        format!("{}h", seconds / HOUR)
    } else if seconds % MINUTE == 0 {
        format!("{}m", seconds / MINUTE)
    } else {
        format!("{seconds}s")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;
    use tempfile::NamedTempFile;

    #[test]
    fn loads_official_nested_auth_format() {
        let mut file = NamedTempFile::new().unwrap();
        write!(
            file,
            r#"{{"auth_mode":"chatgpt","tokens":{{"access_token":"at-secret","account_id":"acct-123"}}}}"#
        )
        .unwrap();

        let auth = CodexAuth::load_from_path(file.path()).unwrap();
        assert_eq!(auth.access_token, "at-secret");
        assert_eq!(auth.account_id, "acct-123");
    }

    #[test]
    fn loads_flat_import_aliases() {
        let mut file = NamedTempFile::new().unwrap();
        write!(
            file,
            r#"{{"accessToken":"at-flat","chatgpt_account_id":"acct-flat"}}"#
        )
        .unwrap();

        let auth = CodexAuth::load_from_path(file.path()).unwrap();
        assert_eq!(auth.access_token, "at-flat");
        assert_eq!(auth.account_id, "acct-flat");
    }

    #[test]
    fn falls_back_to_namespaced_jwt_account_id() {
        let claims = URL_SAFE_NO_PAD
            .encode(br#"{"https://api.openai.com/auth":{"chatgpt_account_id":"acct-jwt"}}"#);
        let id_token = format!("header.{claims}.signature");
        let mut file = NamedTempFile::new().unwrap();
        write!(
            file,
            r#"{{"tokens":{{"access_token":"at-jwt","id_token":"{id_token}"}}}}"#
        )
        .unwrap();

        let auth = CodexAuth::load_from_path(file.path()).unwrap();
        assert_eq!(auth.account_id, "acct-jwt");
    }

    #[test]
    fn rejects_window_missing_required_usage_fields() {
        let result = serde_json::from_str::<CodexUsage>(
            r#"{"plan_type":"plus","rate_limit":{"allowed":true,"limit_reached":false,"primary_window":{"limit_window_seconds":18000,"reset_after_seconds":60,"reset_at":1800000000},"secondary_window":null}}"#,
        );
        assert!(result.is_err());
    }

    #[test]
    fn nonpositive_absolute_reset_is_absent() {
        let window = CodexRateLimitWindow {
            used_percent: 12.0,
            limit_window_seconds: 18_000,
            reset_after_seconds: 60,
            reset_at: 0,
        };
        assert!(window.reset_at_utc().is_none());
        assert_eq!(window.reset_after_seconds, 60);
    }

    #[test]
    fn treats_null_additional_limits_as_empty() {
        let usage: CodexUsage = serde_json::from_str(
            r#"{"plan_type":"plus","rate_limit":null,"additional_rate_limits":null}"#,
        )
        .unwrap();
        assert!(usage.additional_rate_limits.is_empty());
        assert!(usage.rate_limit.is_none());
    }

    #[test]
    fn parses_dynamic_windows_and_additional_limits() {
        let usage: CodexUsage = serde_json::from_str(
            r#"{
              "plan_type":"plus",
              "rate_limit":{"allowed":true,"limit_reached":false,
                "primary_window":{"used_percent":12,"limit_window_seconds":18000,"reset_after_seconds":60,"reset_at":1800000000},
                "secondary_window":{"used_percent":34.5,"limit_window_seconds":604800,"reset_after_seconds":120,"reset_at":1800000060}},
              "additional_rate_limits":[{"limit_name":"Spark","metered_feature":"spark","rate_limit":{"allowed":true,"limit_reached":false,"primary_window":{"used_percent":2,"limit_window_seconds":604800,"reset_after_seconds":30,"reset_at":1800000030},"secondary_window":null}}],
              "rate_limit_reset_credits":{"available_count":3,"applicable_available_count":1}
            }"#,
        )
        .unwrap();

        let primary = usage.headline_window().unwrap();
        assert_eq!(primary.window_label(), "5h");
        assert_eq!(primary.used_percent, 12.0);
        assert_eq!(
            usage
                .rate_limit
                .as_ref()
                .unwrap()
                .secondary_window
                .as_ref()
                .unwrap()
                .window_label(),
            "7d"
        );
        assert_eq!(usage.additional_rate_limits.len(), 1);
        assert_eq!(usage.rate_limit_reset_credits.unwrap().available_count, 3);
    }

    #[test]
    fn request_uses_codex_account_headers() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            let mut buffer = [0u8; 1024];
            loop {
                let count = stream.read(&mut buffer).unwrap();
                if count == 0 {
                    break;
                }
                request.extend_from_slice(&buffer[..count]);
                if request.windows(4).any(|w| w == b"\r\n\r\n") {
                    break;
                }
            }
            let request = String::from_utf8_lossy(&request).to_ascii_lowercase();
            assert!(request.contains("authorization: bearer at-test"));
            assert!(request.contains("chatgpt-account-id: acct-test"));
            assert!(request.contains("originator: codex desktop"));

            let body = r#"{"plan_type":"plus","rate_limit":{"allowed":true,"limit_reached":false,"primary_window":{"used_percent":9,"limit_window_seconds":604800,"reset_after_seconds":1,"reset_at":1800000000},"secondary_window":null}}"#;
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            )
            .unwrap();
        });

        let auth = CodexAuth {
            access_token: "at-test".into(),
            account_id: "acct-test".into(),
        };
        let usage = fetch_codex_usage_from_url(&auth, &format!("http://{address}/usage")).unwrap();
        server.join().unwrap();
        assert_eq!(usage.plan_type.as_deref(), Some("plus"));
        assert_eq!(usage.headline_window().unwrap().used_percent, 9.0);
    }
}
