use std::fs;
use std::path::Path;

use serde::Deserialize;
use thiserror::Error;

use crate::paths::GrokPaths;

#[derive(Debug, Error)]
pub enum AuthError {
    #[error("auth file not found: {0}")]
    Missing(String),
    #[error("failed to read auth file: {0}")]
    Io(#[from] std::io::Error),
    #[error("failed to parse auth.json: {0}")]
    Parse(#[from] serde_json::Error),
    #[error("no usable OAuth entry in auth.json (run `grok login`)")]
    Empty,
}

/// Credentials loaded from `~/.grok/auth.json`.
#[derive(Debug, Clone)]
pub struct GrokAuth {
    pub access_token: String,
    pub user_id: Option<String>,
    pub email: Option<String>,
    pub expires_at: Option<String>,
    pub entry_key: String,
}

#[derive(Debug, Deserialize)]
struct AuthEntry {
    key: Option<String>,
    user_id: Option<String>,
    email: Option<String>,
    expires_at: Option<String>,
    create_time: Option<String>,
}

impl GrokAuth {
    pub fn load(paths: &GrokPaths) -> Result<Self, AuthError> {
        Self::load_from_path(&paths.auth_json)
    }

    pub fn load_from_path(path: &Path) -> Result<Self, AuthError> {
        if !path.is_file() {
            return Err(AuthError::Missing(path.display().to_string()));
        }
        let raw = fs::read_to_string(path)?;
        let map: serde_json::Map<String, serde_json::Value> = serde_json::from_str(&raw)?;

        // Prefer the entry with the latest create_time / expires_at.
        let mut best: Option<(String, AuthEntry, String)> = None;
        for (entry_key, value) in map {
            let entry: AuthEntry = match serde_json::from_value(value) {
                Ok(e) => e,
                Err(_) => continue,
            };
            let Some(token) = entry.key.clone().filter(|k| !k.is_empty()) else {
                continue;
            };
            let rank = entry
                .create_time
                .clone()
                .or_else(|| entry.expires_at.clone())
                .unwrap_or_default();
            match &best {
                None => best = Some((entry_key, entry, token)),
                Some((_, _, _)) => {
                    let prev_rank = best
                        .as_ref()
                        .and_then(|(_, e, _)| {
                            e.create_time.clone().or_else(|| e.expires_at.clone())
                        })
                        .unwrap_or_default();
                    if rank >= prev_rank {
                        best = Some((entry_key, entry, token));
                    }
                }
            }
        }

        let (entry_key, entry, token) = best.ok_or(AuthError::Empty)?;
        Ok(Self {
            access_token: token,
            user_id: entry.user_id,
            email: entry.email,
            expires_at: entry.expires_at,
            entry_key,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::NamedTempFile;

    #[test]
    fn loads_latest_entry() {
        let mut f = NamedTempFile::new().unwrap();
        write!(
            f,
            r#"{{
              "https://auth.x.ai::old": {{
                "key": "tok-old",
                "user_id": "u1",
                "create_time": "2026-01-01T00:00:00Z"
              }},
              "https://auth.x.ai::new": {{
                "key": "tok-new",
                "user_id": "u2",
                "create_time": "2026-07-01T00:00:00Z"
              }}
            }}"#
        )
        .unwrap();
        let auth = GrokAuth::load_from_path(f.path()).unwrap();
        assert_eq!(auth.access_token, "tok-new");
        assert_eq!(auth.user_id.as_deref(), Some("u2"));
    }
}
