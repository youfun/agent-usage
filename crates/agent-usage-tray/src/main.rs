//! macOS / cross-platform tray shell around `agent-usage-core`.
//!
//! Menu bar: compact Grok + Codex quota percentages.
//! Dropdown: provider quotas + Grok tokens/cost + language (文A · EN/中文/日本語).

mod i18n;

use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use agent_usage_core::{
    collect_snapshot, format_token_trio, format_tokens, format_usd, load_ui_locale, save_ui_locale,
    CodexRateLimit, CodexRateLimitWindow, CollectOptions, GrokPaths, Snapshot, TokenWindow,
};
use i18n::{Locale, LANG_MENU_MARK};
use muda::{Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};
use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::window::WindowId;

const REFRESH_SECS: u64 = 60;
const MAX_MODEL_ROWS: usize = 12;

/// Stable menu ids — muda's `MenuEvent::set_event_handler` uses OnceCell and
/// only installs **once**, so item ids must not change across menu rebuilds.
const ID_REFRESH: &str = "agent-usage.refresh";
const ID_QUIT: &str = "agent-usage.quit";
const ID_LANG_EN: &str = "agent-usage.lang.en";
const ID_LANG_ZH: &str = "agent-usage.lang.zh";
const ID_LANG_JA: &str = "agent-usage.lang.ja";

enum AppEvent {
    Snapshot(Box<Result<Snapshot, String>>),
    MenuRefresh,
    MenuQuit,
    MenuLocale(Locale),
}

struct App {
    tray: Option<TrayIcon>,
    tx: mpsc::Sender<AppEvent>,
    rx: mpsc::Receiver<AppEvent>,
    last_refresh: Instant,
    collecting: bool,
    locale: Locale,
    last_result: Option<Result<Snapshot, String>>,
}

impl App {
    fn new(_event_loop: &EventLoop<AppEvent>) -> Self {
        let locale = load_saved_or_system_locale();
        let (tx, rx) = mpsc::channel();
        // Install once with stable ids (see ID_* constants).
        install_menu_event_handler(tx.clone());

        let menu = build_loading_menu(locale);

        let icon = make_icon();
        let t = locale.text();
        let tray = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_tooltip(t.app_name)
            .with_title("…")
            .with_icon(icon)
            .with_icon_as_template(true)
            .build()
            .ok();

        Self {
            tray,
            tx,
            rx,
            last_refresh: Instant::now() - Duration::from_secs(REFRESH_SECS),
            collecting: false,
            locale,
            last_result: None,
        }
    }

    fn request_refresh(&mut self) {
        if self.collecting {
            return;
        }
        self.collecting = true;
        let tx = self.tx.clone();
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
            let _ = tx.send(AppEvent::Snapshot(Box::new(result)));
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
        let locale = self.locale;
        let menu = match &self.last_result {
            Some(Ok(snap)) => build_snapshot_menu(snap, locale),
            Some(Err(e)) => build_error_menu(e, locale),
            None => build_loading_menu(locale),
        };

        if let Some(tray) = &self.tray {
            match &self.last_result {
                Some(Ok(snap)) => {
                    tray.set_title(Some(snap.menu_title()));
                    let _ = tray.set_tooltip(Some(tooltip_for(snap, locale)));
                }
                Some(Err(_)) => {
                    tray.set_title(Some("?%"));
                    let _ = tray.set_tooltip(Some(locale.text().app_name));
                }
                None => {
                    tray.set_title(Some("…"));
                    let _ = tray.set_tooltip(Some(locale.text().app_name));
                }
            }
            tray.set_menu(Some(Box::new(menu)));
        }
    }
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

fn tooltip_for(snap: &Snapshot, locale: Locale) -> String {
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
            lines.push(format!("{}: {end}", t.resets));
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
                    reset.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M")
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

/// Install menu click handler once. muda's handler is OnceCell — do not rebind.
fn install_menu_event_handler(tx: mpsc::Sender<AppEvent>) {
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
            let _ = tx.send(msg);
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

fn build_loading_menu(locale: Locale) -> Menu {
    let t = locale.text();
    let menu = Menu::new();
    let _ = menu.append(&MenuItem::new(t.loading, false, None));
    let _ = menu.append(&PredefinedMenuItem::separator());
    append_actions(&menu, locale);
    menu
}

fn build_error_menu(err: &str, locale: Locale) -> Menu {
    let t = locale.text();
    let menu = Menu::new();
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
        let reset = reset
            .with_timezone(&chrono::Local)
            .format("%Y-%m-%d %H:%M")
            .to_string();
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

    if let Some(s) = &snap.subscription {
        let pct = s
            .percent
            .map(|p| format!("{p:.1}%"))
            .unwrap_or_else(|| "—".into());
        let label = locale.subscription_label(&s.label);
        let _ = menu.append(&MenuItem::new(format!("{label}: {pct}"), false, None));
        if let Some(end) = &s.period_end {
            let _ = menu.append(&MenuItem::new(
                format!("  {} {}", t.reset, short_ts(end)),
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

fn short_ts(s: &str) -> String {
    if s.len() >= 16 {
        let d = &s[..10];
        let t = &s[11..16];
        format!("{d} {t}")
    } else {
        s.to_string()
    }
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
    fn resumed(&mut self, _event_loop: &ActiveEventLoop) {}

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
        while let Ok(ev) = self.rx.try_recv() {
            match ev {
                AppEvent::Snapshot(r) => self.apply_snapshot(*r),
                AppEvent::MenuRefresh => self.request_refresh(),
                AppEvent::MenuQuit => {
                    event_loop.exit();
                    return;
                }
                AppEvent::MenuLocale(loc) => self.set_locale(loc),
            }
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

/// Menu-bar / tray icon from packaged assets (generated app mark).
fn make_icon() -> Icon {
    const ICON_PNG: &[u8] = include_bytes!("../assets/tray-template-64.png");
    if let Ok(img) = image::load_from_memory(ICON_PNG) {
        let rgba = img.into_rgba8();
        let (w, h) = rgba.dimensions();
        if let Ok(icon) = Icon::from_rgba(rgba.into_raw(), w, h) {
            return icon;
        }
    }
    let size = 32u32;
    let mut rgba = vec![0u8; (size * size * 4) as usize];
    for y in 0..size {
        for x in 0..size {
            let i = ((y * size + x) * 4) as usize;
            rgba[i] = 40;
            rgba[i + 1] = 44;
            rgba[i + 2] = 48;
            rgba[i + 3] = 255;
            if (10..22).contains(&x) && (8..24).contains(&y) {
                rgba[i] = 120;
                rgba[i + 1] = 220;
                rgba[i + 2] = 160;
            }
        }
    }
    Icon::from_rgba(rgba, size, size).expect("icon")
}

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn")),
        )
        .with_writer(std::io::stderr)
        .init();

    let event_loop = EventLoop::<AppEvent>::with_user_event()
        .build()
        .expect("event loop");

    let mut app = App::new(&event_loop);
    app.request_refresh();
    event_loop.run_app(&mut app).expect("run");
}
