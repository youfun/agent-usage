//! Tray UI strings: English / 中文 / 日本語.
//!
//! Language control uses the script mark **文A** (not national flags — EN/ZH
//! are multi-country languages). Preference is stored in the existing
//! `~/.grok/usage-cache/sessions.json` field `uiLocale`.

use std::env;

/// Supported tray locales.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Locale {
    En,
    Zh,
    Ja,
}

impl Locale {
    pub fn code(self) -> &'static str {
        match self {
            Locale::En => "en",
            Locale::Zh => "zh",
            Locale::Ja => "ja",
        }
    }

    pub fn from_code(s: &str) -> Option<Self> {
        let s = s.trim().to_ascii_lowercase();
        // Accept BCP-47 prefixes: en-US, zh-CN, zh-Hans, ja-JP, …
        let primary = s.split(['-', '_']).next().unwrap_or(&s);
        match primary {
            "en" => Some(Locale::En),
            "zh" => Some(Locale::Zh),
            "ja" => Some(Locale::Ja),
            _ => None,
        }
    }

    /// Native endonym for the language menu (no flags).
    pub fn endonym(self) -> &'static str {
        match self {
            Locale::En => "English",
            Locale::Zh => "中文",
            Locale::Ja => "日本語",
        }
    }

    /// System preferred language → supported locale (fallback English).
    pub fn from_system() -> Self {
        for key in ["LC_ALL", "LC_MESSAGES", "LANG"] {
            if let Ok(v) = env::var(key) {
                if v.is_empty() || v == "C" || v.eq_ignore_ascii_case("POSIX") {
                    continue;
                }
                if let Some(loc) = Self::from_code(&v) {
                    return loc;
                }
            }
        }
        // macOS often sets LANG; also try AppleLanguages via defaults is heavy — skip.
        Locale::En
    }

    /// Prefer saved `uiLocale`; else system.
    pub fn resolve(saved: Option<&str>) -> Self {
        saved
            .and_then(Self::from_code)
            .unwrap_or_else(Self::from_system)
    }
}

/// Non-flag language control label: 文 (CJK) + A (Latin).
pub const LANG_MENU_MARK: &str = "文A";

pub struct UiText {
    pub loading: &'static str,
    pub refresh: &'static str,
    pub quit: &'static str,
    pub error: &'static str,
    pub last_update: &'static str,
    pub last_update_failed: &'static str,
    pub subscription_error: &'static str,
    pub subscription_none: &'static str,
    pub codex_error: &'static str,
    pub codex_none: &'static str,
    pub plan: &'static str,
    pub main_limit: &'static str,
    pub secondary_limit: &'static str,
    pub code_review: &'static str,
    pub reset_credits: &'static str,
    pub reset: &'static str,
    pub tokens_error: &'static str,
    pub tokens_none: &'static str,
    pub by_model: &'static str,
    pub by_model_none: &'static str,
    pub more: &'static str,
    pub calls: &'static str,
    pub sess: &'static str,
    pub today: &'static str,
    pub this_month: &'static str,
    pub weekly_limit: &'static str,
    pub weekly_limit_period: &'static str,
    pub period_fallback: &'static str,
    pub app_name: &'static str,
    pub quota: &'static str,
    pub resets: &'static str,
    pub period_cost: &'static str,
    pub month_cost: &'static str,
    pub auto_refresh: &'static str,
}

impl Locale {
    pub fn text(self) -> UiText {
        match self {
            Locale::En => UiText {
                loading: "Loading…",
                refresh: "Refresh",
                quit: "Quit",
                error: "Error",
                last_update: "Last update",
                last_update_failed: "Last update (failed)",
                subscription_error: "Grok subscription: error",
                subscription_none: "Grok subscription: —",
                codex_error: "Codex quota: error",
                codex_none: "Codex quota: —",
                plan: "plan",
                main_limit: "Main",
                secondary_limit: "Secondary",
                code_review: "Code review",
                reset_credits: "Reset credits",
                reset: "reset",
                tokens_error: "Tokens: error",
                tokens_none: "Tokens: —",
                by_model: "By model",
                by_model_none: "By model: (none)",
                more: "more",
                calls: "calls",
                sess: "sess",
                today: "Today",
                this_month: "This month",
                weekly_limit: "Weekly limit",
                weekly_limit_period: "Weekly limit period",
                period_fallback: "Period",
                app_name: "Agent Usage",
                quota: "Quota",
                resets: "Resets",
                period_cost: "Period cost",
                month_cost: "Month cost",
                auto_refresh: "auto-refresh",
            },
            Locale::Zh => UiText {
                loading: "加载中…",
                refresh: "刷新",
                quit: "退出",
                error: "错误",
                last_update: "上次更新",
                last_update_failed: "上次更新（失败）",
                subscription_error: "Grok 订阅：错误",
                subscription_none: "Grok 订阅：—",
                codex_error: "Codex 额度：错误",
                codex_none: "Codex 额度：—",
                plan: "套餐",
                main_limit: "主额度",
                secondary_limit: "次额度",
                code_review: "代码审查",
                reset_credits: "重置次数",
                reset: "重置",
                tokens_error: "Token：错误",
                tokens_none: "Token：—",
                by_model: "按模型",
                by_model_none: "按模型：（无）",
                more: "更多",
                calls: "次调用",
                sess: "会话",
                today: "今日",
                this_month: "本月",
                weekly_limit: "每周额度",
                weekly_limit_period: "每周额度周期",
                period_fallback: "周期",
                app_name: "Agent Usage",
                quota: "额度",
                resets: "重置时间",
                period_cost: "本周期费用",
                month_cost: "本月费用",
                auto_refresh: "自动刷新",
            },
            Locale::Ja => UiText {
                loading: "読み込み中…",
                refresh: "更新",
                quit: "終了",
                error: "エラー",
                last_update: "最終更新",
                last_update_failed: "最終更新（失敗）",
                subscription_error: "Grok サブスク：エラー",
                subscription_none: "Grok サブスク：—",
                codex_error: "Codex 上限：エラー",
                codex_none: "Codex 上限：—",
                plan: "プラン",
                main_limit: "メイン",
                secondary_limit: "サブ",
                code_review: "コードレビュー",
                reset_credits: "リセット回数",
                reset: "リセット",
                tokens_error: "トークン：エラー",
                tokens_none: "トークン：—",
                by_model: "モデル別",
                by_model_none: "モデル別：（なし）",
                more: "件",
                calls: "回",
                sess: "セッション",
                today: "今日",
                this_month: "今月",
                weekly_limit: "週間上限",
                weekly_limit_period: "週間上限の期間",
                period_fallback: "期間",
                app_name: "Agent Usage",
                quota: "枠",
                resets: "リセット",
                period_cost: "期間の費用",
                month_cost: "今月の費用",
                auto_refresh: "自動更新",
            },
        }
    }

    /// Localize subscription / window label from core English ids or API text.
    pub fn window_label(self, id: &str, fallback: &str) -> String {
        let t = self.text();
        match id {
            "today" => t.today.into(),
            "month" => t.this_month.into(),
            "period" => {
                // Core uses "Weekly limit period" or billing-derived label.
                if fallback.to_ascii_lowercase().contains("weekly") || fallback.contains("Weekly") {
                    t.weekly_limit_period.into()
                } else if fallback.is_empty() {
                    t.period_fallback.into()
                } else {
                    // Keep custom billing labels but map common ones.
                    self.subscription_label(fallback)
                }
            }
            _ => fallback.to_string(),
        }
    }

    pub fn subscription_label(self, raw: &str) -> String {
        let t = self.text();
        let lower = raw.to_ascii_lowercase();
        if lower.contains("weekly") {
            t.weekly_limit.into()
        } else if lower.contains("monthly") {
            t.this_month.into()
        } else if raw == "Usage" {
            t.quota.into()
        } else {
            raw.to_string()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codex_code_review_label_is_localized() {
        assert_eq!(Locale::En.text().code_review, "Code review");
        assert_eq!(Locale::Zh.text().code_review, "代码审查");
        assert_eq!(Locale::Ja.text().code_review, "コードレビュー");
    }
}
