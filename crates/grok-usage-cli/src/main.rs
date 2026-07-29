use clap::{Parser, Subcommand};
use grok_usage_core::{
    CollectOptions, Snapshot, TokenWindow, collect_snapshot, format_token_trio, format_tokens,
    format_usd,
};

#[derive(Parser, Debug)]
#[command(
    name = "grok-usage",
    about = "Monitor Grok CLI subscription quota and token cost",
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
        /// Override CLI chat proxy base URL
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
            proxy,
            prices,
            no_cache,
        } => {
            let opts = CollectOptions {
                proxy_base: proxy,
                skip_subscription: no_sub,
                skip_tokens: no_tokens,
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
    println!("grok-usage");
    println!("menu bar    {}", snap.menu_title());
    println!(
        "updated     {} ({})",
        snap.updated_at_local(),
        snap.updated_at.to_rfc3339()
    );
    if let Some(email) = &snap.auth_email {
        println!("account     {email}");
    }
    println!("home        {}", snap.grok_home);
    println!();

    println!("== Subscription (quota pool) ==");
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
                println!("  period start: {start}");
            }
            if let Some(end) = &s.period_end {
                println!("  period end:   {end}  (reset)");
            }
            if let Some(pre) = s.prepaid_usd {
                println!("  prepaid: ${pre:.2}");
            }
        }
        (None, Some(err)) => println!("  error: {err}"),
        (None, None) => println!("  (skipped)"),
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

fn print_token_window(win: &TokenWindow) {
    println!("== Tokens · {} ==", win.label);
    if let Some(s) = win.since {
        println!("  since: {}", s.to_rfc3339());
    }
    if let Some(u) = win.until {
        println!("  until: {}  (next reset)", u.to_rfc3339());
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
            let cost = b
                .cost_usd
                .map(format_usd)
                .unwrap_or_else(|| "—".into());
            println!(
                "    {model}: {} · cost={cost}",
                format_token_trio(b.input_tokens, b.output_tokens, b.cached_read_tokens)
            );
        }
    }
    if t.cache_hits > 0 || t.cache_misses > 0 {
        println!(
            "  cache: hits={} misses={}",
            t.cache_hits, t.cache_misses
        );
    }
}
