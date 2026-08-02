//! Cross-platform tray shell around `agent-usage-core`.
//!
//! - **macOS:** menu-bar title `G 27% · C 37%` + template icon + dropdown.
//! - **Windows:** notification-area icon only (no title API); status via
//!   tooltip, menu headline, and quota-tinted color icon.
//!
//! Dropdown: provider quotas + Grok tokens/cost + language (文A · EN/中文/日本語).

// Hide the console window in release builds (Windows tray agent).
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod i18n;

use std::thread;
use std::time::{Duration, Instant};

use agent_usage_core::{
    collect_snapshot, format_local_dt_short, format_local_ts, format_token_trio, format_tokens,
    format_usd, load_ui_locale, save_ui_locale, CodexRateLimit, CodexRateLimitWindow,
    CollectOptions, GrokPaths, Snapshot, TokenWindow,
};
use i18n::{Locale, LANG_MENU_MARK};
use muda::{Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};
use winit::application::ApplicationHandler;
use winit::event::{StartCause, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop, EventLoopProxy};
use winit::window::WindowId;

const REFRESH_SECS: u64 = 60;
const MAX_MODEL_ROWS: usize = 12;

/// Quota visual thresholds (max of Grok / Codex used %).
const WARN_PCT: f64 = 70.0;
const DANGER_PCT: f64 = 90.0;

/// Windows `NOTIFYICONDATA.szTip` is 128 UTF-16 units (incl. NUL).
#[cfg(windows)]
const WIN_TOOLTIP_MAX_UNITS: usize = 127;

/// Stable menu ids — muda's `MenuEvent::set_event_handler` uses OnceCell and
/// only installs **once**, so item ids must not change across menu rebuilds.
const ID_REFRESH: &str = "agent-usage.refresh";
const ID_QUIT: &str = "agent-usage.quit";
const ID_LANG_EN: &str = "agent-usage.lang.en";
const ID_LANG_ZH: &str = "agent-usage.lang.zh";
const ID_LANG_JA: &str = "agent-usage.lang.ja";

/// Glanceable tray status used for icon tint (and future badges).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum QuotaStatus {
    Loading,
    Ok,
    Warn,
    Danger,
    Error,
}

enum AppEvent {
    Snapshot(Box<Result<Snapshot, String>>),
    MenuRefresh,
    MenuQuit,
    MenuLocale(Locale),
}

struct App {
    tray: Option<TrayIcon>,
    proxy: EventLoopProxy<AppEvent>,
    last_refresh: Instant,
    collecting: bool,
    locale: Locale,
    last_result: Option<Result<Snapshot, String>>,
    last_icon_status: Option<QuotaStatus>,
    /// Defer tray creation until the event loop is running (required on some platforms).
    tray_ready: bool,
    /// Keeps the single-instance guard alive (mutex / lock file).
    _instance: SingleInstanceGuard,
}

impl App {
    fn new(event_loop: &EventLoop<AppEvent>, instance: SingleInstanceGuard) -> Self {
        let locale = load_saved_or_system_locale();
        let proxy = event_loop.create_proxy();
        // Install once with stable ids (see ID_* constants). Wake the winit loop.
        install_menu_event_handler(proxy.clone());

        Self {
            tray: None,
            proxy,
            last_refresh: Instant::now() - Duration::from_secs(REFRESH_SECS),
            collecting: false,
            locale,
            last_result: None,
            last_icon_status: None,
            tray_ready: false,
            _instance: instance,
        }
    }

    /// Create / re-create the tray icon. Safe to call after the event loop starts.
    fn ensure_tray(&mut self) {
        if self.tray.is_some() {
            return;
        }
        let status = status_from_result(self.last_result.as_ref());
        let menu = match &self.last_result {
            Some(Ok(snap)) => build_snapshot_menu(snap, self.locale),
            Some(Err(e)) => build_error_menu(e, self.locale),
            None => build_loading_menu(self.locale),
        };
        let icon = make_icon(status);
        let t = self.locale.text();
        let tooltip = match &self.last_result {
            Some(Ok(snap)) => tooltip_for(snap, self.locale),
            Some(Err(e)) => error_tooltip(e, self.locale),
            None => t.app_name.into(),
        };

        let builder = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_tooltip(tooltip)
            .with_icon(icon)
            .with_menu_on_left_click(true);
        #[cfg(target_os = "macos")]
        let builder = {
            let title = match &self.last_result {
                Some(Ok(snap)) => snap.menu_title(),
                Some(Err(_)) => "?%".into(),
                None => "…".into(),
            };
            builder.with_title(title).with_icon_as_template(true)
        };

        match builder.build() {
            Ok(tray) => {
                if let Err(e) = tray.set_visible(true) {
                    tracing::warn!(error = %e, "tray set_visible failed");
                }
                tracing::info!("tray icon created");
                eprintln!("agent-usage-tray: tray icon created (check notification area / ^ overflow)");
                self.last_icon_status = Some(status);
                self.tray = Some(tray);
            }
            Err(e) => {
                tracing::error!(error = %e, "failed to create tray icon");
                eprintln!("agent-usage-tray: FAILED to create tray icon: {e}");
            }
        }
    }

    fn request_refresh(&mut self) {
        if self.collecting {
            return;
        }
        self.collecting = true;
        let proxy = self.proxy.clone();
        thread::spawn(move || {
            let opts = CollectOptions {
                proxy_base: None,
                skip_subscription: false,
                skip_tokens: false,
                skip_codex: false,
                prices_path: None,
                no_cache: false,
                cache_path: None,
            };
            let result = collect_snapshot(&opts).map_err(|e| e.to_string());
            let _ = proxy.send_event(AppEvent::Snapshot(Box::new(result)));
        });
    }

    fn set_locale(&mut self, locale: Locale) {
        if self.locale == locale {
            return;
        }
        self.locale = locale;
        persist_locale(locale);
        // Rebuild menu immediately from last snapshot (or loading/error shell).
        self.rebuild_menu();
    }

    fn apply_snapshot(&mut self, result: Result<Snapshot, String>) {
        self.collecting = false;
        self.last_refresh = Instant::now();
        self.last_result = Some(result);
        self.rebuild_menu();
    }

    fn rebuild_menu(&mut self) {
        self.ensure_tray();
        let locale = self.locale;
        let status = status_from_result(self.last_result.as_ref());
        let menu = match &self.last_result {
            Some(Ok(snap)) => build_snapshot_menu(snap, locale),
            Some(Err(e)) => build_error_menu(e, locale),
            None => build_loading_menu(locale),
        };

        let Some(tray) = &self.tray else {
            return;
        };
        match &self.last_result {
            Some(Ok(snap)) => {
                let title = snap.menu_title();
                set_tray_title(tray, Some(&title));
                let _ = tray.set_tooltip(Some(tooltip_for(snap, locale)));
            }
            Some(Err(e)) => {
                set_tray_title(tray, Some("?%"));
                let _ = tray.set_tooltip(Some(error_tooltip(e, locale)));
            }
            None => {
                set_tray_title(tray, Some("…"));
                let _ = tray.set_tooltip(Some(locale.text().app_name));
            }
        }

        // Only recreate HICON when the visual band changes.
        if self.last_icon_status != Some(status) {
            if let Err(err) = tray.set_icon(Some(make_icon(status))) {
                tracing::warn!(error = %err, "failed to set tray icon");
            } else {
                self.last_icon_status = Some(status);
            }
        }

        tray.set_menu(Some(Box::new(menu)));
    }
}

/// macOS menu-bar title; no-op on Windows (API unsupported).
fn set_tray_title(tray: &TrayIcon, title: Option<&str>) {
    #[cfg(target_os = "macos")]
    tray.set_title(title);
    #[cfg(not(target_os = "macos"))]
    let _ = (tray, title);
}

fn cache_path() -> Option<std::path::PathBuf> {
    GrokPaths::resolve().ok().map(|p| p.usage_cache)
}

fn load_saved_or_system_locale() -> Locale {
    let saved = cache_path().and_then(|p| load_ui_locale(&p));
    Locale::resolve(saved.as_deref())
}

fn persist_locale(locale: Locale) {
    if let Some(path) = cache_path() {
        if let Err(e) = save_ui_locale(&path, locale.code()) {
            tracing::warn!(error = %e, "failed to save uiLocale");
        }
    }
}

fn status_from_result(result: Option<&Result<Snapshot, String>>) -> QuotaStatus {
    match result {
        None => QuotaStatus::Loading,
        Some(Err(_)) => QuotaStatus::Error,
        Some(Ok(snap)) => status_from_snapshot(snap),
    }
}

/// Highest used % across Grok weekly + Codex headline windows.
fn status_from_snapshot(snap: &Snapshot) -> QuotaStatus {
    let mut max_pct: Option<f64> = None;

    if let Some(s) = &snap.subscription {
        if let Some(p) = s.percent {
            max_pct = Some(max_pct.map_or(p, |m| m.max(p)));
        }
    }
    if let Some(usage) = &snap.codex {
        if let Some(window) = usage.headline_window() {
            let p = window.used_percent;
            max_pct = Some(max_pct.map_or(p, |m| m.max(p)));
        }
        if let Some(limit) = &usage.rate_limit {
            if limit.limit_reached {
                return QuotaStatus::Danger;
            }
        }
    }

    // No numeric quota but hard API errors on both sides → Error tint.
    if max_pct.is_none()
        && snap.subscription.is_none()
        && snap.codex.is_none()
        && (snap.subscription_error.is_some() || snap.codex_error.is_some())
    {
        return QuotaStatus::Error;
    }

    match max_pct {
        Some(p) if p >= DANGER_PCT => QuotaStatus::Danger,
        Some(p) if p >= WARN_PCT => QuotaStatus::Warn,
        _ => QuotaStatus::Ok,
    }
}

fn tooltip_for(snap: &Snapshot, locale: Locale) -> String {
    #[cfg(windows)]
    {
        return clamp_win_tooltip(&tooltip_for_windows(snap, locale));
    }
    #[cfg(not(windows))]
    {
        tooltip_for_detailed(snap, locale)
    }
}

/// Compact tip for Windows (128 wchar cap): headline first, then a few lines.
#[cfg(windows)]
fn tooltip_for_windows(snap: &Snapshot, locale: Locale) -> String {
    let t = locale.text();
    let mut lines = vec![t.app_name.into(), snap.menu_title()];

    if let Some(s) = &snap.subscription {
        if let Some(end) = &s.period_end {
            lines.push(format!("{}: {}", t.resets, format_local_ts(end)));
        }
    }
    if let Some(usage) = &snap.codex {
        if let Some(window) = usage.headline_window() {
            if let Some(reset) = window.reset_at_utc() {
                lines.push(format!(
                    "Codex {}: {}",
                    t.resets,
                    format_local_dt_short(reset)
                ));
            }
        }
    }
    if let Some(w) = &snap.tokens_period {
        if let Some(c) = w.totals.totals.cost_usd {
            lines.push(format!("{}: {}", t.period_cost, format_usd(c)));
        }
    }
    if let Some(w) = &snap.tokens_month {
        if let Some(c) = w.totals.totals.cost_usd {
            lines.push(format!("{}: {}", t.month_cost, format_usd(c)));
        }
    }
    lines.push(format!("{}: {}", t.last_update, snap.updated_at_local()));
    lines.push(format!("({} ~{REFRESH_SECS}s)", t.auto_refresh));
    lines.join("\n")
}

/// Full multi-line tooltip (macOS / others).
#[cfg(not(windows))]
fn tooltip_for_detailed(snap: &Snapshot, locale: Locale) -> String {
    let t = locale.text();
    let mut lines = vec![
        t.app_name.into(),
        format!("{}: {}", t.last_update, snap.updated_at_local()),
    ];
    if let Some(s) = &snap.subscription {
        if let Some(p) = s.percent {
            lines.push(format!("{}: {p:.0}%", t.quota));
        }
        if let Some(end) = &s.period_end {
            lines.push(format!("{}: {}", t.resets, format_local_ts(end)));
        }
    }
    if let Some(usage) = &snap.codex {
        if let Some(window) = usage.headline_window() {
            lines.push(format!(
                "Codex · {}: {:.0}%",
                window.window_label(),
                window.used_percent
            ));
            if let Some(reset) = window.reset_at_utc() {
                lines.push(format!(
                    "Codex {}: {}",
                    t.resets,
                    format_local_dt_short(reset)
                ));
            }
        }
    }
    if let Some(w) = &snap.tokens_period {
        if let Some(c) = w.totals.totals.cost_usd {
            lines.push(format!("{}: {}", t.period_cost, format_usd(c)));
        }
    }
    if let Some(w) = &snap.tokens_month {
        if let Some(c) = w.totals.totals.cost_usd {
            lines.push(format!("{}: {}", t.month_cost, format_usd(c)));
        }
    }
    lines.push(format!("({} ~{REFRESH_SECS}s)", t.auto_refresh));
    lines.join("\n")
}

fn error_tooltip(err: &str, locale: Locale) -> String {
    let t = locale.text();
    let raw = format!("{}\n{}: {}", t.app_name, t.error, truncate(err, 80));
    #[cfg(windows)]
    {
        return clamp_win_tooltip(&raw);
    }
    #[cfg(not(windows))]
    {
        raw
    }
}

/// Trim to Windows tray tip capacity (UTF-16 code units, excl. NUL).
#[cfg(windows)]
fn clamp_win_tooltip(s: &str) -> String {
    let mut units = 0usize;
    let mut out = String::new();
    for ch in s.chars() {
        let u = ch.len_utf16();
        if units + u > WIN_TOOLTIP_MAX_UNITS {
            break;
        }
        units += u;
        out.push(ch);
    }
    out
}

/// Install menu click handler once. muda's handler is OnceCell — do not rebind.
fn install_menu_event_handler(proxy: EventLoopProxy<AppEvent>) {
    MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
        let id = event.id.as_ref();
        let msg = match id {
            ID_REFRESH => Some(AppEvent::MenuRefresh),
            ID_QUIT => Some(AppEvent::MenuQuit),
            ID_LANG_EN => Some(AppEvent::MenuLocale(Locale::En)),
            ID_LANG_ZH => Some(AppEvent::MenuLocale(Locale::Zh)),
            ID_LANG_JA => Some(AppEvent::MenuLocale(Locale::Ja)),
            _ => None,
        };
        if let Some(msg) = msg {
            let _ = proxy.send_event(msg);
        }
    }));
}

/// Radio-style language row: only the active locale gets a leading mark.
fn lang_item_label(locale: Locale, item: Locale) -> String {
    if locale == item {
        format!("✓  {}", item.endonym())
    } else {
        format!("    {}", item.endonym())
    }
}

fn language_submenu(locale: Locale) -> Submenu {
    // 文A only — script mark, not a flag.
    let sub = Submenu::new(LANG_MENU_MARK, true);
    let en = MenuItem::with_id(ID_LANG_EN, lang_item_label(locale, Locale::En), true, None);
    let zh = MenuItem::with_id(ID_LANG_ZH, lang_item_label(locale, Locale::Zh), true, None);
    let ja = MenuItem::with_id(ID_LANG_JA, lang_item_label(locale, Locale::Ja), true, None);
    let _ = sub.append(&en);
    let _ = sub.append(&zh);
    let _ = sub.append(&ja);
    sub
}

fn append_actions(menu: &Menu, locale: Locale) {
    let t = locale.text();
    let _ = menu.append(&language_submenu(locale));
    let _ = menu.append(&PredefinedMenuItem::separator());
    let _ = menu.append(&MenuItem::with_id(ID_REFRESH, t.refresh, true, None));
    let _ = menu.append(&MenuItem::with_id(ID_QUIT, t.quit, true, None));
}

/// Menu headline — critical on Windows (no bar title); harmless on macOS.
fn append_status_headline(menu: &Menu, title: &str) {
    let _ = menu.append(&MenuItem::new(title, false, None));
    let _ = menu.append(&PredefinedMenuItem::separator());
}

fn build_loading_menu(locale: Locale) -> Menu {
    let t = locale.text();
    let menu = Menu::new();
    append_status_headline(&menu, "…");
    let _ = menu.append(&MenuItem::new(t.loading, false, None));
    let _ = menu.append(&PredefinedMenuItem::separator());
    append_actions(&menu, locale);
    menu
}

fn build_error_menu(err: &str, locale: Locale) -> Menu {
    let t = locale.text();
    let menu = Menu::new();
    append_status_headline(&menu, "?%");
    let _ = menu.append(&MenuItem::new(t.error, false, None));
    let _ = menu.append(&MenuItem::new(
        format!("  {}", truncate(err, 60)),
        false,
        None,
    ));
    let _ = menu.append(&PredefinedMenuItem::separator());
    let _ = menu.append(&MenuItem::new(
        format!(
            "{}: {}",
            t.last_update_failed,
            chrono::Local::now().format("%Y-%m-%d %H:%M:%S")
        ),
        false,
        None,
    ));
    let _ = menu.append(&PredefinedMenuItem::separator());
    append_actions(&menu, locale);
    menu
}

fn append_window_summary(menu: &Menu, win: &TokenWindow, locale: Locale) {
    let t = locale.text();
    let label = locale.window_label(&win.id, &win.label);
    let cost = win
        .totals
        .totals
        .cost_usd
        .map(format_usd)
        .unwrap_or_else(|| "—".into());
    let tot = &win.totals.totals;
    let _ = menu.append(&MenuItem::new(format!("{label} · {cost}"), false, None));
    let _ = menu.append(&MenuItem::new(
        format!(
            "  {} · {}={}",
            format_token_trio(tot.input_tokens, tot.output_tokens, tot.cached_read_tokens),
            t.sess,
            win.totals.sessions
        ),
        false,
        None,
    ));
}

fn append_by_model(menu: &Menu, win: &TokenWindow, locale: Locale) {
    let t = locale.text();
    let by = &win.totals;
    if by.by_model.is_empty() {
        let _ = menu.append(&MenuItem::new(t.by_model_none, false, None));
        return;
    }
    let label = locale.window_label(&win.id, &win.label);
    let _ = menu.append(&MenuItem::new(
        format!("{} · {} ({}):", t.by_model, label, by.by_model.len()),
        false,
        None,
    ));
    let mut rows: Vec<_> = by.by_model.iter().collect();
    rows.sort_by(|a, b| {
        let ca = a.1.cost_usd.unwrap_or(0.0);
        let cb = b.1.cost_usd.unwrap_or(0.0);
        cb.partial_cmp(&ca)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.0.cmp(b.0))
    });
    for (i, (model, b)) in rows.into_iter().enumerate() {
        if i >= MAX_MODEL_ROWS {
            let more = by.by_model.len().saturating_sub(MAX_MODEL_ROWS);
            let _ = menu.append(&MenuItem::new(
                format!("  … +{more} {}", t.more),
                false,
                None,
            ));
            break;
        }
        let cost = b.cost_usd.map(format_usd).unwrap_or_else(|| "—".into());
        let name = short_model_name(model);
        let _ = menu.append(&MenuItem::new(format!("  {name} · {cost}"), false, None));
        let _ = menu.append(&MenuItem::new(
            format!(
                "    {} · {} {}",
                format_token_trio(b.input_tokens, b.output_tokens, b.cached_read_tokens),
                format_tokens(b.model_calls),
                t.calls
            ),
            false,
            None,
        ));
    }
}

fn append_codex_window(
    menu: &Menu,
    label: &str,
    window: &CodexRateLimitWindow,
    limit_reached: bool,
    locale: Locale,
) {
    let t = locale.text();
    let reached = if limit_reached || window.used_percent >= 100.0 {
        " !"
    } else {
        ""
    };
    let _ = menu.append(&MenuItem::new(
        format!(
            "  {label} · {}: {:.1}%{reached}",
            window.window_label(),
            window.used_percent
        ),
        false,
        None,
    ));
    if let Some(reset) = window.reset_at_utc() {
        let reset = format_local_dt_short(reset);
        let _ = menu.append(&MenuItem::new(
            format!("    {} {reset}", t.reset),
            false,
            None,
        ));
    } else if window.reset_after_seconds > 0 {
        let _ = menu.append(&MenuItem::new(
            format!("    {} +{}s", t.reset, window.reset_after_seconds),
            false,
            None,
        ));
    }
}

fn append_codex_limit(menu: &Menu, label: &str, limit: &CodexRateLimit, locale: Locale) {
    let t = locale.text();
    if let Some(window) = &limit.primary_window {
        append_codex_window(menu, label, window, limit.limit_reached, locale);
    }
    if let Some(window) = &limit.secondary_window {
        let secondary = if label == t.main_limit {
            t.secondary_limit
        } else {
            label
        };
        append_codex_window(menu, secondary, window, limit.limit_reached, locale);
    }
}

fn append_codex_summary(menu: &Menu, snap: &Snapshot, locale: Locale) {
    let t = locale.text();
    match (&snap.codex, &snap.codex_error) {
        (Some(usage), _) => {
            let heading = usage
                .plan_type
                .as_deref()
                .map(|plan| format!("Codex · {}: {plan}", t.plan))
                .unwrap_or_else(|| "Codex".into());
            let _ = menu.append(&MenuItem::new(heading, false, None));

            match &usage.rate_limit {
                Some(limit)
                    if limit.primary_window.is_some() || limit.secondary_window.is_some() =>
                {
                    append_codex_limit(menu, t.main_limit, limit, locale);
                }
                _ => {
                    let _ = menu.append(&MenuItem::new(
                        format!("  {}: —", t.main_limit),
                        false,
                        None,
                    ));
                }
            }
            if let Some(limit) = &usage.code_review_rate_limit {
                append_codex_limit(menu, t.code_review, limit, locale);
            }
            for additional in &usage.additional_rate_limits {
                if let Some(limit) = &additional.rate_limit {
                    let label = if additional.limit_name.is_empty() {
                        additional.metered_feature.as_str()
                    } else {
                        additional.limit_name.as_str()
                    };
                    append_codex_limit(menu, label, limit, locale);
                }
            }
            if let Some(credits) = &usage.rate_limit_reset_credits {
                let _ = menu.append(&MenuItem::new(
                    format!("  {}: {}", t.reset_credits, credits.available_count),
                    false,
                    None,
                ));
            }
        }
        (None, Some(error)) => {
            let _ = menu.append(&MenuItem::new(t.codex_error, false, None));
            let _ = menu.append(&MenuItem::new(
                format!("  {}", truncate(error, 60)),
                false,
                None,
            ));
        }
        (None, None) => {
            let _ = menu.append(&MenuItem::new(t.codex_none, false, None));
        }
    }
}

fn build_snapshot_menu(snap: &Snapshot, locale: Locale) -> Menu {
    let t = locale.text();
    let menu = Menu::new();

    // Compact combined % (Windows primary glance surface after opening menu).
    append_status_headline(&menu, &snap.menu_title());

    if let Some(s) = &snap.subscription {
        let pct = s
            .percent
            .map(|p| format!("{p:.1}%"))
            .unwrap_or_else(|| "—".into());
        let label = locale.subscription_label(&s.label);
        let _ = menu.append(&MenuItem::new(format!("{label}: {pct}"), false, None));
        if let Some(end) = &s.period_end {
            let _ = menu.append(&MenuItem::new(
                format!("  {} {}", t.reset, format_local_ts(end)),
                false,
                None,
            ));
        }
        if let Some(tier) = &s.subscription_tier {
            let _ = menu.append(&MenuItem::new(format!("  {tier}"), false, None));
        }
    } else if let Some(err) = &snap.subscription_error {
        let _ = menu.append(&MenuItem::new(t.subscription_error, false, None));
        let _ = menu.append(&MenuItem::new(
            format!("  {}", truncate(err, 60)),
            false,
            None,
        ));
    } else {
        let _ = menu.append(&MenuItem::new(t.subscription_none, false, None));
    }

    let _ = menu.append(&PredefinedMenuItem::separator());
    append_codex_summary(&menu, snap, locale);
    let _ = menu.append(&PredefinedMenuItem::separator());

    if let Some(w) = &snap.tokens_period {
        append_window_summary(&menu, w, locale);
    }
    if let Some(w) = &snap.tokens_month {
        append_window_summary(&menu, w, locale);
    }
    if let Some(w) = &snap.tokens_today {
        append_window_summary(&menu, w, locale);
    }
    if snap.tokens_period.is_none() && snap.tokens_month.is_none() && snap.tokens_today.is_none() {
        if let Some(err) = &snap.tokens_error {
            let _ = menu.append(&MenuItem::new(t.tokens_error, false, None));
            let _ = menu.append(&MenuItem::new(
                format!("  {}", truncate(err, 60)),
                false,
                None,
            ));
        } else {
            let _ = menu.append(&MenuItem::new(t.tokens_none, false, None));
        }
    }

    if let Some(w) = &snap.tokens_period {
        let _ = menu.append(&PredefinedMenuItem::separator());
        append_by_model(&menu, w, locale);
    }

    let _ = menu.append(&PredefinedMenuItem::separator());
    let _ = menu.append(&MenuItem::new(
        format!("{}: {}", t.last_update, snap.updated_at_local()),
        false,
        None,
    ));
    let _ = menu.append(&PredefinedMenuItem::separator());
    append_actions(&menu, locale);
    menu
}

fn short_model_name(model: &str) -> String {
    let s = model.strip_prefix("grok-").unwrap_or(model);
    if s.chars().count() > 28 {
        let t: String = s.chars().take(27).collect();
        format!("{t}…")
    } else {
        s.to_string()
    }
}

impl ApplicationHandler<AppEvent> for App {
    fn new_events(&mut self, _event_loop: &ActiveEventLoop, cause: StartCause) {
        // Earliest safe point with winit: create tray once the loop is live.
        if matches!(cause, StartCause::Init) && !self.tray_ready {
            self.tray_ready = true;
            self.ensure_tray();
            self.request_refresh();
        }
    }

    fn resumed(&mut self, _event_loop: &ActiveEventLoop) {
        // Some backends only hit resumed; ensure tray exists.
        if !self.tray_ready {
            self.tray_ready = true;
            self.ensure_tray();
            self.request_refresh();
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: AppEvent) {
        match event {
            AppEvent::Snapshot(r) => self.apply_snapshot(*r),
            AppEvent::MenuRefresh => self.request_refresh(),
            AppEvent::MenuQuit => event_loop.exit(),
            AppEvent::MenuLocale(loc) => self.set_locale(loc),
        }
    }

    fn window_event(
        &mut self,
        _event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        _event: WindowEvent,
    ) {
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        // Retry tray if creation failed earlier (e.g. explorer not ready).
        if self.tray.is_none() {
            self.ensure_tray();
        }

        if !self.collecting && self.last_refresh.elapsed() >= Duration::from_secs(REFRESH_SECS) {
            self.request_refresh();
        }

        event_loop.set_control_flow(winit::event_loop::ControlFlow::WaitUntil(
            Instant::now() + Duration::from_millis(500),
        ));
    }
}

fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let t: String = s.chars().take(max.saturating_sub(1)).collect();
        format!("{t}…")
    }
}

#[cfg(target_os = "macos")]
fn icon_from_png(bytes: &[u8]) -> Option<Icon> {
    let img = image::load_from_memory(bytes).ok()?;
    let rgba = img.into_rgba8();
    let (w, h) = rgba.dimensions();
    Icon::from_rgba(rgba.into_raw(), w, h).ok()
}

/// High-contrast disc for Windows notification area (dark taskbar friendly).
///
/// The packaged `icon-32.png` is near-black (~RGB 43) and disappears on Win11 dark trays.
fn windows_status_icon(status: QuotaStatus) -> Icon {
    let size = 32u32;
    let accent = match status {
        QuotaStatus::Ok => [0u8, 220, 130],
        QuotaStatus::Loading => [170u8, 175, 185],
        QuotaStatus::Warn => [255u8, 185, 30],
        QuotaStatus::Danger => [255u8, 70, 70],
        QuotaStatus::Error => [230u8, 90, 90],
    };
    let border = [255u8, 255, 255];
    let mut rgba = vec![0u8; (size * size * 4) as usize];
    let cx = (size as f32 - 1.0) / 2.0;
    let cy = cx;
    let r_outer = size as f32 * 0.46;
    let r_inner = size as f32 * 0.34;
    for y in 0..size {
        for x in 0..size {
            let dx = x as f32 - cx;
            let dy = y as f32 - cy;
            let d = (dx * dx + dy * dy).sqrt();
            let i = ((y * size + x) * 4) as usize;
            if d <= r_inner {
                rgba[i] = accent[0];
                rgba[i + 1] = accent[1];
                rgba[i + 2] = accent[2];
                rgba[i + 3] = 255;
            } else if d <= r_outer {
                // Soft white ring for contrast on any taskbar theme.
                let t = ((r_outer - d) / (r_outer - r_inner)).clamp(0.0, 1.0);
                rgba[i] = border[0];
                rgba[i + 1] = border[1];
                rgba[i + 2] = border[2];
                rgba[i + 3] = (220.0 * t + 35.0) as u8;
            }
        }
    }
    Icon::from_rgba(rgba, size, size).expect("windows tray icon")
}

/// Platform tray icon.
///
/// - **macOS:** monochrome template (system tints for light/dark menu bar).
/// - **Windows / others:** bright status disc (green → amber → red).
fn make_icon(status: QuotaStatus) -> Icon {
    #[cfg(target_os = "macos")]
    {
        const ICON_PNG: &[u8] = include_bytes!("../assets/tray-template-64.png");
        if let Some(icon) = icon_from_png(ICON_PNG) {
            return icon;
        }
        return windows_status_icon(status);
    }

    #[cfg(not(target_os = "macos"))]
    {
        windows_status_icon(status)
    }
}

// ── Single-instance guard ─────────────────────────────────────────────

/// Process-lifetime exclusive ownership. Dropping releases the OS lock.
struct SingleInstanceGuard {
    #[cfg(windows)]
    _mutex: windows_sys::Win32::Foundation::HANDLE,
    #[cfg(unix)]
    _file: std::fs::File,
}

/// Acquire exclusive ownership. `Err` means another tray is already running.
fn acquire_single_instance() -> Result<SingleInstanceGuard, String> {
    #[cfg(windows)]
    {
        acquire_single_instance_windows()
    }
    #[cfg(unix)]
    {
        acquire_single_instance_unix()
    }
    #[cfg(not(any(windows, unix)))]
    {
        // Unknown platform: do not block startup.
        Ok(SingleInstanceGuard {})
    }
}

/// Named mutex — reliable for Win32 tray apps (file locks are easy to get wrong).
#[cfg(windows)]
fn acquire_single_instance_windows() -> Result<SingleInstanceGuard, String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS, HANDLE};
    use windows_sys::Win32::System::Threading::CreateMutexW;

    // Local\ = per-user session; avoids needing admin for Global\.
    const NAME: &str = "Local\\dev.selftool.agent-usage-tray";
    let wide: Vec<u16> = std::ffi::OsStr::new(NAME)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    let handle: HANDLE = unsafe { CreateMutexW(std::ptr::null(), 1, wide.as_ptr()) };
    if handle.is_null() {
        return Err(format!(
            "CreateMutexW failed: {}",
            std::io::Error::last_os_error()
        ));
    }
    let err = unsafe { GetLastError() };
    if err == ERROR_ALREADY_EXISTS {
        // We still got a handle to the existing mutex — close it and refuse to run.
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(handle);
        }
        return Err("another agent-usage-tray is already running".into());
    }
    Ok(SingleInstanceGuard { _mutex: handle })
}

#[cfg(windows)]
impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self._mutex);
        }
    }
}

/// Lock file under `~/.grok/usage-cache/` (or temp).
#[cfg(unix)]
fn acquire_single_instance_unix() -> Result<SingleInstanceGuard, String> {
    use fs4::fs_std::FileExt;
    use std::fs::{self, OpenOptions};
    use std::io::Write;
    use std::path::PathBuf;

    let path: PathBuf = GrokPaths::resolve()
        .map(|p| p.usage_cache.with_file_name("agent-usage-tray.lock"))
        .unwrap_or_else(|_| std::env::temp_dir().join("agent-usage-tray.lock"));
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("create lock dir: {e}"))?;
    }
    let mut file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(&path)
        .map_err(|e| format!("open lock {}: {e}", path.display()))?;
    file.try_lock_exclusive().map_err(|e| {
        format!(
            "another agent-usage-tray is already running (lock {}): {e}",
            path.display()
        )
    })?;
    let _ = file.set_len(0);
    let _ = writeln!(file, "{}", std::process::id());
    let _ = file.flush();
    Ok(SingleInstanceGuard { _file: file })
}

/// Windows release builds have no console — show a small dialog.
#[cfg(windows)]
fn notify_already_running(msg: &str) {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        MessageBoxW, MB_ICONINFORMATION, MB_OK, MB_SETFOREGROUND,
    };
    let text: Vec<u16> = std::ffi::OsStr::new(msg)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let caption: Vec<u16> = std::ffi::OsStr::new("Agent Usage")
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            caption.as_ptr(),
            MB_OK | MB_ICONINFORMATION | MB_SETFOREGROUND,
        );
    }
}

#[cfg(not(windows))]
fn notify_already_running(msg: &str) {
    eprintln!("{msg}");
}

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .with_writer(std::io::stderr)
        .init();

    let instance = match acquire_single_instance() {
        Ok(g) => g,
        Err(e) => {
            tracing::warn!("{e}");
            eprintln!("agent-usage-tray: {e}");
            // Set AGENT_USAGE_TRAY_SILENT=1 to skip the Win32 dialog (tests/scripts).
            if std::env::var_os("AGENT_USAGE_TRAY_SILENT").is_none() {
                notify_already_running(
                    "Agent Usage is already running.\n\nCheck the system tray / notification area.",
                );
            }
            // Exit 0: double-clicking the shortcut is not an error.
            std::process::exit(0);
        }
    };
    tracing::info!("single-instance lock acquired");
    eprintln!("agent-usage-tray: starting…");

    let event_loop = EventLoop::<AppEvent>::with_user_event()
        .build()
        .expect("event loop");

    let mut app = App::new(&event_loop, instance);
    event_loop.run_app(&mut app).expect("run");
}
