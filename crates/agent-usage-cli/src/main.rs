use agent_usage_core::{
    collect_snapshot, format_local_dt, format_local_dt_short, format_local_ts_full,
    format_token_trio, format_tokens, format_usd, CodexRateLimit, CodexRateLimitWindow,
    CollectOptions, Snapshot, TokenWindow,
};
use clap::{Parser, Subcommand};

#[derive(Parser, Debug)]
#[command(
    name = "agent-usage",
    about = "Monitor Grok CLI usage and Codex subscription quota",
    version
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// Collect and print usage snapshot
    Status {
        /// Output JSON
        #[arg(long)]
        json: bool,
        /// Skip subscription billing API
        #[arg(long)]
        no_sub: bool,
        /// Skip session token scan
        #[arg(long)]
        no_tokens: bool,
        /// Skip the Codex quota API
        #[arg(long)]
        no_codex: bool,
        /// Override Grok CLI chat proxy base URL
        #[arg(long)]
        proxy: Option<String>,
        /// Custom prices.json path
        #[arg(long)]
        prices: Option<std::path::PathBuf>,
        /// Disable session usage cache (always re-parse updates.jsonl)
        #[arg(long)]
        no_cache: bool,
    },
}

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn")),
        )
        .with_writer(std::io::stderr)
        .init();

    let cli = Cli::parse();
    match cli.command {
        Commands::Status {
            json,
            no_sub,
            no_tokens,
            no_codex,
            proxy,
            prices,
            no_cache,
        } => {
            let opts = CollectOptions {
                proxy_base: proxy,
                skip_subscription: no_sub,
                skip_tokens: no_tokens,
                skip_codex: no_codex,
                prices_path: prices,
                no_cache,
                cache_path: None,
            };
            match collect_snapshot(&opts) {
                Ok(snap) => {
                    if json {
                        println!("{}", serde_json::to_string_pretty(&snap).unwrap());
                    } else {
                        print_human(&snap);
                    }
                }
                Err(e) => {
                    eprintln!("error: {e}");
                    std::process::exit(1);
                }
            }
        }
    }
}

fn print_human(snap: &Snapshot) {
    println!("agent-usage");
    println!("menu bar    {}", snap.menu_title());
    println!(
        "updated     {} ({})",
        snap.updated_at_local(),
        snap.updated_at.to_rfc3339()
    );
    if let Some(email) = &snap.auth_email {
        println!("account     {email}");
    }
    println!("grok home   {}", snap.grok_home);
    println!("codex home  {}", snap.codex_home);
    println!();

    println!("== Grok subscription (quota pool) ==");
    match (&snap.subscription, &snap.subscription_error) {
        (Some(s), _) => {
            if let Some(p) = s.percent {
                println!("  {}: {:.1}%", s.label, p);
            } else {
                println!("  {}: (unknown %)", s.label);
            }
            if let Some(tier) = &s.subscription_tier {
                println!("  tier: {tier}");
            }
            if let (Some(u), Some(l)) = (s.used_usd, s.limit_usd) {
                println!("  used/limit: ${u:.2} / ${l:.2}");
            }
            if let Some(start) = &s.period_start {
                println!("  period start: {}", format_local_ts_full(start));
            }
            if let Some(end) = &s.period_end {
                println!("  period end:   {}  (reset, local)", format_local_ts_full(end));
            }
            if let Some(pre) = s.prepaid_usd {
                println!("  prepaid: ${pre:.2}");
            }
        }
        (None, Some(err)) => println!("  error: {err}"),
        (None, None) => println!("  (not configured or skipped)"),
    }
    println!();

    println!("== Codex subscription quota ==");
    match (&snap.codex, &snap.codex_error) {
        (Some(usage), _) => {
            if let Some(email) = &usage.email {
                println!("  account: {email}");
            }
            if let Some(plan) = &usage.plan_type {
                println!("  plan: {plan}");
            }
            if let Some(limit) = &usage.rate_limit {
                print_codex_limit("main", limit);
            }
            if let Some(limit) = &usage.code_review_rate_limit {
                print_codex_limit("code review", limit);
            }
            for additional in &usage.additional_rate_limits {
                if let Some(limit) = &additional.rate_limit {
                    let label = if additional.limit_name.is_empty() {
                        additional.metered_feature.as_str()
                    } else {
                        additional.limit_name.as_str()
                    };
                    print_codex_limit(label, limit);
                }
            }
            if let Some(credits) = &usage.rate_limit_reset_credits {
                println!("  reset credits: {}", credits.available_count);
            }
        }
        (None, Some(error)) => println!("  error: {error}"),
        (None, None) => println!("  (not configured or skipped)"),
    }
    println!();

    if let Some(err) = &snap.tokens_error {
        println!("== Tokens error ==\n  {err}\n");
    }

    for win in [
        snap.tokens_period.as_ref(),
        snap.tokens_month.as_ref(),
        snap.tokens_today.as_ref(),
    ]
    .into_iter()
    .flatten()
    {
        print_token_window(win);
        println!();
    }
}

fn print_codex_limit(label: &str, limit: &CodexRateLimit) {
    if let Some(window) = &limit.primary_window {
        print_codex_window(label, window);
    }
    if let Some(window) = &limit.secondary_window {
        print_codex_window(label, window);
    }
    if limit.limit_reached {
        println!("    limit reached");
    }
}

fn print_codex_window(label: &str, window: &CodexRateLimitWindow) {
    println!(
        "  {label} · {}: {:.1}% used",
        window.window_label(),
        window.used_percent
    );
    if let Some(reset) = window.reset_at_utc() {
        println!("    reset: {}  (local)", format_local_dt_short(reset));
    } else if window.reset_after_seconds > 0 {
        println!("    reset in: {}s", window.reset_after_seconds);
    }
}

fn print_token_window(win: &TokenWindow) {
    println!("== Tokens · {} ==", win.label);
    if let Some(s) = win.since {
        println!("  since: {}", format_local_dt(s));
    }
    if let Some(u) = win.until {
        println!("  until: {}  (next reset, local)", format_local_dt(u));
    }
    let t = &win.totals;
    let tot = &t.totals;
    println!(
        "  sessions: {}  model_calls: {}",
        t.sessions, tot.model_calls
    );
    println!(
        "  {}",
        format_token_trio(tot.input_tokens, tot.output_tokens, tot.cached_read_tokens)
    );
    println!("  total {}", format_tokens(tot.total_tokens));
    match (tot.cost_usd, &tot.cost_source) {
        (Some(c), Some(src)) => println!("  cost: {}  ({src})", format_usd(c)),
        (Some(c), None) => println!("  cost: {}", format_usd(c)),
        (None, Some(src)) if src == "scrubbed_untrustworthy" => {
            println!("  cost: —  (scrubbed incomplete/partial)");
        }
        _ => println!("  cost: (unknown)"),
    }
    if t.turns_cost_scrubbed > 0 {
        println!(
            "  cost_scrubbed_turns: {}  (usageIsIncomplete/costIsPartial)",
            t.turns_cost_scrubbed
        );
    }
    if !t.by_model.is_empty() {
        println!("  by model:");
        for (model, b) in &t.by_model {
            let cost = b.cost_usd.map(format_usd).unwrap_or_else(|| "—".into());
            println!(
                "    {model}: {} · cost={cost}",
                format_token_trio(b.input_tokens, b.output_tokens, b.cached_read_tokens)
            );
        }
    }
    if t.cache_hits > 0 || t.cache_misses > 0 {
        println!("  cache: hits={} misses={}", t.cache_hits, t.cache_misses);
    }
}
