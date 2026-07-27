use std::path::PathBuf;

use thiserror::Error;

#[derive(Debug, Error)]
pub enum PathsError {
    #[error("could not resolve home directory")]
    NoHome,
}

/// Resolved Grok home paths (`GROK_HOME` or `~/.grok`).
#[derive(Debug, Clone)]
pub struct GrokPaths {
    pub home: PathBuf,
    pub auth_json: PathBuf,
    pub sessions_dir: PathBuf,
    /// Lightweight session usage cache (`~/.grok/usage-cache/sessions.json`).
    pub usage_cache: PathBuf,
}

impl GrokPaths {
    pub fn resolve() -> Result<Self, PathsError> {
        let home = if let Ok(p) = std::env::var("GROK_HOME") {
            PathBuf::from(p)
        } else {
            let user_home = dirs::home_dir().ok_or(PathsError::NoHome)?;
            user_home.join(".grok")
        };
        Ok(Self {
            auth_json: home.join("auth.json"),
            sessions_dir: home.join("sessions"),
            usage_cache: home.join("usage-cache").join("sessions.json"),
            home,
        })
    }
}
