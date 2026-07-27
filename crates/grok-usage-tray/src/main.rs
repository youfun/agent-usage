//! macOS / cross-platform tray shell around `grok-usage-core`.
//!
//! Menu bar: subscription percent only.
//! Dropdown: quota + tokens for reset period / month / today + per-model (period).

use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use grok_usage_core::{
    CollectOptions, Snapshot, TokenWindow, collect_snapshot, format_token_trio, format_tokens,
    format_usd,
};
use muda::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};
use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::window::WindowId;

const REFRESH_SECS: u64 = 60;
const MAX_MODEL_ROWS: usize = 12;

enum AppEvent {
    Snapshot(Result<Snapshot, String>),
    MenuRefresh,
    MenuQuit,
}

struct App {
    tray: Option<TrayIcon>,
    tx: mpsc::Sender<AppEvent>,
    rx: mpsc::Receiver<AppEvent>,
    last_refresh: Instant,
    collecting: bool,
}

impl App {
    fn new(_event_loop: &EventLoop<AppEvent>) -> Self {
        let (tx, rx) = mpsc::channel();
        let (menu, refresh, quit) = build_loading_menu();
        bind_menu_actions(tx.clone(), refresh, quit);

        let icon = make_icon();
        let tray = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_tooltip("Grok Usage")
            .with_title("…")
            .with_icon(icon)
            .build()
            .ok();

        Self {
            tray,
            tx,
            rx,
            last_refresh: Instant::now() - Duration::from_secs(REFRESH_SECS),
            collecting: false,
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
                prices_path: None,
                no_cache: false,
                cache_path: None,
            };
            let result = collect_snapshot(&opts).map_err(|e| e.to_string());
            let _ = tx.send(AppEvent::Snapshot(result));
        });
    }

    fn apply_snapshot(&mut self, result: Result<Snapshot, String>) {
        self.collecting = false;
        self.last_refresh = Instant::now();

        let (menu, refresh, quit) = match &result {
            Ok(snap) => build_snapshot_menu(snap),
            Err(e) => build_error_menu(e),
        };
        bind_menu_actions(self.tx.clone(), refresh, quit);

        if let Some(tray) = &self.tray {
            match &result {
                Ok(snap) => {
                    let _ = tray.set_title(Some(snap.menu_title()));
                    let tip = tooltip_for(snap);
                    let _ = tray.set_tooltip(Some(tip));
                }
                Err(_) => {
                    let _ = tray.set_title(Some("?%"));
                }
            }
            let _ = tray.set_menu(Some(Box::new(menu)));
        }
    }
}

fn tooltip_for(snap: &Snapshot) -> String {
    let mut lines = vec![
        "Grok Usage".into(),
        format!("Last update: {}", snap.updated_at_local()),
    ];
    if let Some(s) = &snap.subscription {
        if let Some(p) = s.percent {
            lines.push(format!("Quota: {p:.0}%"));
        }
        if let Some(end) = &s.period_end {
            lines.push(format!("Resets: {end}"));
        }
    }
    if let Some(w) = &snap.tokens_period {
        if let Some(c) = w.totals.totals.cost_usd {
            lines.push(format!("Period cost: {}", format_usd(c)));
        }
    }
    if let Some(w) = &snap.tokens_month {
        if let Some(c) = w.totals.totals.cost_usd {
            lines.push(format!("Month cost: {}", format_usd(c)));
        }
    }
    lines.push(format!("(auto-refresh ~{REFRESH_SECS}s)"));
    lines.join("\n")
}

fn bind_menu_actions(tx: mpsc::Sender<AppEvent>, refresh: MenuItem, quit: MenuItem) {
    let refresh_id = refresh.id().clone();
    let quit_id = quit.id().clone();
    let _keep = (refresh, quit);
    MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
        if event.id == refresh_id {
            let _ = tx.send(AppEvent::MenuRefresh);
        } else if event.id == quit_id {
            let _ = tx.send(AppEvent::MenuQuit);
        }
    }));
}

fn build_loading_menu() -> (Menu, MenuItem, MenuItem) {
    let menu = Menu::new();
    let loading = MenuItem::new("Loading…", false, None);
    let refresh = MenuItem::new("Refresh", true, None);
    let quit = MenuItem::new("Quit", true, None);
    let _ = menu.append(&loading);
    let _ = menu.append(&PredefinedMenuItem::separator());
    let _ = menu.append(&refresh);
    let _ = menu.append(&quit);
    (menu, refresh, quit)
}

fn build_error_menu(err: &str) -> (Menu, MenuItem, MenuItem) {
    let menu = Menu::new();
    let title = MenuItem::new("Error", false, None);
    let detail = MenuItem::new(format!("  {}", truncate(err, 60)), false, None);
    let updated = MenuItem::new(
        format!(
            "Last update: {} (failed)",
            chrono::Local::now().format("%Y-%m-%d %H:%M:%S")
        ),
        false,
        None,
    );
    let refresh = MenuItem::new("Refresh", true, None);
    let quit = MenuItem::new("Quit", true, None);
    let _ = menu.append(&title);
    let _ = menu.append(&detail);
    let _ = menu.append(&PredefinedMenuItem::separator());
    let _ = menu.append(&updated);
    let _ = menu.append(&PredefinedMenuItem::separator());
    let _ = menu.append(&refresh);
    let _ = menu.append(&quit);
    (menu, refresh, quit)
}

fn append_window_summary(menu: &Menu, win: &TokenWindow) {
    let t = &win.totals.totals;
    let cost = t.cost_usd.map(format_usd).unwrap_or_else(|| "—".into());
    let _ = menu.append(&MenuItem::new(
        format!("{} · {cost}", win.label),
        false,
        None,
    ));
    // Compact SI token units (11.4M / 84.2K) — same style as LLM dashboards.
    let _ = menu.append(&MenuItem::new(
        format!(
            "  {} · sess={}",
            format_token_trio(t.input_tokens, t.output_tokens, t.cached_read_tokens),
            win.totals.sessions
        ),
        false,
        None,
    ));
}

fn append_by_model(menu: &Menu, win: &TokenWindow) {
    let t = &win.totals;
    if t.by_model.is_empty() {
        let _ = menu.append(&MenuItem::new("By model: (none)", false, None));
        return;
    }
    let _ = menu.append(&MenuItem::new(
        format!("By model · {} ({}):", win.label, t.by_model.len()),
        false,
        None,
    ));
    let mut rows: Vec<_> = t.by_model.iter().collect();
    rows.sort_by(|a, b| {
        let ca = a.1.cost_usd.unwrap_or(0.0);
        let cb = b.1.cost_usd.unwrap_or(0.0);
        cb.partial_cmp(&ca)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.0.cmp(b.0))
    });
    for (i, (model, b)) in rows.into_iter().enumerate() {
        if i >= MAX_MODEL_ROWS {
            let more = t.by_model.len().saturating_sub(MAX_MODEL_ROWS);
            let _ = menu.append(&MenuItem::new(format!("  … +{more} more"), false, None));
            break;
        }
        let cost = b.cost_usd.map(format_usd).unwrap_or_else(|| "—".into());
        let name = short_model_name(model);
        let _ = menu.append(&MenuItem::new(
            format!("  {name} · {cost}"),
            false,
            None,
        ));
        let _ = menu.append(&MenuItem::new(
            format!(
                "    {} · {} calls",
                format_token_trio(b.input_tokens, b.output_tokens, b.cached_read_tokens),
                format_tokens(b.model_calls)
            ),
            false,
            None,
        ));
    }
}

fn build_snapshot_menu(snap: &Snapshot) -> (Menu, MenuItem, MenuItem) {
    let menu = Menu::new();

    // --- Subscription / reset ---
    if let Some(s) = &snap.subscription {
        let pct = s
            .percent
            .map(|p| format!("{p:.1}%"))
            .unwrap_or_else(|| "—".into());
        let _ = menu.append(&MenuItem::new(
            format!("{}: {pct}", s.label),
            false,
            None,
        ));
        if let Some(end) = &s.period_end {
            let _ = menu.append(&MenuItem::new(
                format!("  reset {}", short_ts(end)),
                false,
                None,
            ));
        }
        if let Some(tier) = &s.subscription_tier {
            let _ = menu.append(&MenuItem::new(format!("  {tier}"), false, None));
        }
    } else if let Some(err) = &snap.subscription_error {
        let _ = menu.append(&MenuItem::new("Subscription: error", false, None));
        let _ = menu.append(&MenuItem::new(
            format!("  {}", truncate(err, 60)),
            false,
            None,
        ));
    } else {
        let _ = menu.append(&MenuItem::new("Subscription: —", false, None));
    }

    let _ = menu.append(&PredefinedMenuItem::separator());

    // --- Token windows: period → month → today ---
    if let Some(w) = &snap.tokens_period {
        append_window_summary(&menu, w);
    }
    if let Some(w) = &snap.tokens_month {
        append_window_summary(&menu, w);
    }
    if let Some(w) = &snap.tokens_today {
        append_window_summary(&menu, w);
    }
    if snap.tokens_period.is_none() && snap.tokens_month.is_none() && snap.tokens_today.is_none() {
        if let Some(err) = &snap.tokens_error {
            let _ = menu.append(&MenuItem::new("Tokens: error", false, None));
            let _ = menu.append(&MenuItem::new(
                format!("  {}", truncate(err, 60)),
                false,
                None,
            ));
        } else {
            let _ = menu.append(&MenuItem::new("Tokens: —", false, None));
        }
    }

    // Per-model for **reset period** (matches weekly quota)
    if let Some(w) = &snap.tokens_period {
        let _ = menu.append(&PredefinedMenuItem::separator());
        append_by_model(&menu, w);
    }

    let _ = menu.append(&PredefinedMenuItem::separator());
    let _ = menu.append(&MenuItem::new(
        format!("Last update: {}", snap.updated_at_local()),
        false,
        None,
    ));
    let _ = menu.append(&PredefinedMenuItem::separator());

    let refresh = MenuItem::new("Refresh", true, None);
    let quit = MenuItem::new("Quit", true, None);
    let _ = menu.append(&refresh);
    let _ = menu.append(&quit);
    (menu, refresh, quit)
}

fn short_ts(s: &str) -> String {
    // 2026-08-02T11:58:55.347849+00:00 → 2026-08-02 11:58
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
            AppEvent::Snapshot(r) => self.apply_snapshot(r),
            AppEvent::MenuRefresh => self.request_refresh(),
            AppEvent::MenuQuit => event_loop.exit(),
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
                AppEvent::Snapshot(r) => self.apply_snapshot(r),
                AppEvent::MenuRefresh => self.request_refresh(),
                AppEvent::MenuQuit => {
                    event_loop.exit();
                    return;
                }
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
/// Prefers 64px color PNG; falls back to a tiny procedural glyph if decode fails.
fn make_icon() -> Icon {
    // Retina-friendly 64×64; tray-icon scales for the status bar.
    const ICON_PNG: &[u8] = include_bytes!("../assets/icon-64.png");
    if let Ok(img) = image::load_from_memory(ICON_PNG) {
        let rgba = img.into_rgba8();
        let (w, h) = rgba.dimensions();
        if let Ok(icon) = Icon::from_rgba(rgba.into_raw(), w, h) {
            return icon;
        }
    }
    // Fallback: mint "G" block (should not normally run).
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
