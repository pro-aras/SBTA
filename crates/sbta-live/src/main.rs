// edit: OpenCode (DeepSeek V4.1 Flash), 2026-12-30 13:35 +0400 — SBTA V2 live runner: Binance Spot Testnet read-only market data + signed account status, bounded paper-twin session, persisted events/snapshot/journal/report, deterministic replay verification; no order placement; live mode never requested.

use sbta_adapters::{
    AccountSnapshot, BinanceTestnetClient, CurlTransport, EnvFile, SymbolRules, TESTNET_BASE_URL,
    TESTNET_KEY_VAR, TESTNET_SECRET_VAR, TestnetCredentials,
};
use sbta_aras::{
    Aras, ArasConfig, Bar, HeartbeatReport, JournalEntry, Mode, ReplayEvent, ScreenDecision,
    ScreenedCoinsRegistry, FORMAT_VERSION,
};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, VecDeque};
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const DEFAULT_MAX_GREEN_POOL: usize = 6;
const MIN_WARMUP_BARS: u32 = 25;
const MAX_WARMUP_BARS: u32 = 900;

struct Args {
    env_file: PathBuf,
    registry_path: Option<PathBuf>,
    symbols: Option<Vec<String>>,
    warmup_bars: u32,
    minutes: u64,
    poll_secs: u64,
    heartbeat_secs: u64,
    starting_cash_usdt: f64,
    out_dir: Option<PathBuf>,
    aras_id: String,
    horizon_bars: u32,
    max_hold_bars: u32,
    fee_bps: Option<f64>,
    slippage_bps: f64,
}

impl Default for Args {
    fn default() -> Self {
        Self {
            env_file: std::env::var("SBTA_ENV_FILE")
                .map(PathBuf::from)
                .unwrap_or_else(|_| PathBuf::from(".env")),
            registry_path: None,
            symbols: None,
            warmup_bars: 200,
            minutes: 3,
            poll_secs: 5,
            heartbeat_secs: 30,
            starting_cash_usdt: 10_000.0,
            out_dir: None,
            aras_id: "aras-live-paper".to_string(),
            horizon_bars: 5,
            max_hold_bars: 10,
            // None => derive fee from the verified testnet account taker commission.
            fee_bps: None,
            slippage_bps: 2.0,
        }
    }
}

fn usage() -> &'static str {
    "Usage: sbta-live [--env-file PATH] [--symbols A,B,C] [--warmup-bars N]\n\
     \x20                [--minutes N] [--poll-secs N] [--heartbeat-secs N]\n\
     \x20                [--cash-usdt F] [--horizon-bars N] [--max-hold-bars N]\n\
     \x20                [--fee-bps F] [--slippage-bps F]\n\
     \x20                [--out-dir PATH] [--id NAME]\n\
     \n\
     Reads Binance Spot Testnet public market data and a signed read-only account\n\
     snapshot, feeds closed 1m bars into the SBTA V2 paper-twin intelligence core,\n\
     and writes events/snapshot/journal/report under the out dir. It never places\n\
     orders and never uses live API credentials."
}

fn next_value(it: &mut impl Iterator<Item = String>, flag: &str) -> Result<String, String> {
    it.next()
        .ok_or_else(|| format!("missing value for {flag}"))
}

fn parse_args() -> Result<Args, String> {
    let mut args = Args::default();
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--env-file" => args.env_file = PathBuf::from(next_value(&mut it, &a)?),
            "--registry" => args.registry_path = Some(PathBuf::from(next_value(&mut it, &a)?)),
            "--symbols" => {
                let raw = next_value(&mut it, &a)?;
                let mut seen = std::collections::BTreeSet::new();
                let mut list = Vec::new();
                for part in raw.split(',') {
                    let s = part.trim().to_uppercase();
                    if s.is_empty() {
                        continue;
                    }
                    if !s.chars().all(|c| c.is_ascii_alphanumeric()) {
                        return Err(format!("invalid symbol in --symbols: {s}"));
                    }
                    if seen.insert(s.clone()) {
                        list.push(s);
                    }
                }
                if list.is_empty() {
                    return Err("--symbols resolved to an empty list".to_string());
                }
                args.symbols = Some(list);
            }
            "--warmup-bars" => {
                let v: u32 = next_value(&mut it, &a)?
                    .parse()
                    .map_err(|_| "--warmup-bars must be an integer".to_string())?;
                if !(MIN_WARMUP_BARS..=MAX_WARMUP_BARS).contains(&v) {
                    return Err(format!(
                        "--warmup-bars must be {MIN_WARMUP_BARS}..={MAX_WARMUP_BARS}"
                    ));
                }
                args.warmup_bars = v;
            }
            "--minutes" => {
                let v: u64 = next_value(&mut it, &a)?
                    .parse()
                    .map_err(|_| "--minutes must be an integer".to_string())?;
                if v > 60 {
                    return Err("--minutes must be <= 60".to_string());
                }
                args.minutes = v;
            }
            "--poll-secs" => {
                let v: u64 = next_value(&mut it, &a)?
                    .parse()
                    .map_err(|_| "--poll-secs must be an integer".to_string())?;
                if !(1..=60).contains(&v) {
                    return Err("--poll-secs must be 1..=60".to_string());
                }
                args.poll_secs = v;
            }
            "--heartbeat-secs" => {
                let v: u64 = next_value(&mut it, &a)?
                    .parse()
                    .map_err(|_| "--heartbeat-secs must be an integer".to_string())?;
                if !(1..=600).contains(&v) {
                    return Err("--heartbeat-secs must be 1..=600".to_string());
                }
                args.heartbeat_secs = v;
            }
            "--cash-usdt" => {
                let v: f64 = next_value(&mut it, &a)?
                    .parse()
                    .map_err(|_| "--cash-usdt must be a number".to_string())?;
                if !v.is_finite() || v <= 0.0 || v > 1e9 {
                    return Err("--cash-usdt must be finite and in (0, 1e9]".to_string());
                }
                args.starting_cash_usdt = v;
            }
            "--horizon-bars" => {
                let v: u32 = next_value(&mut it, &a)?
                    .parse()
                    .map_err(|_| "--horizon-bars must be an integer".to_string())?;
                if !(1..=60).contains(&v) {
                    return Err("--horizon-bars must be 1..=60".to_string());
                }
                args.horizon_bars = v;
            }
            "--max-hold-bars" => {
                let v: u32 = next_value(&mut it, &a)?
                    .parse()
                    .map_err(|_| "--max-hold-bars must be an integer".to_string())?;
                if !(1..=240).contains(&v) {
                    return Err("--max-hold-bars must be 1..=240".to_string());
                }
                args.max_hold_bars = v;
            }
            "--fee-bps" => {
                let v: f64 = next_value(&mut it, &a)?
                    .parse()
                    .map_err(|_| "--fee-bps must be a number".to_string())?;
                if !v.is_finite() || !(0.0..=100.0).contains(&v) {
                    return Err("--fee-bps must be in [0, 100]".to_string());
                }
                args.fee_bps = Some(v);
            }
            "--slippage-bps" => {
                let v: f64 = next_value(&mut it, &a)?
                    .parse()
                    .map_err(|_| "--slippage-bps must be a number".to_string())?;
                if !v.is_finite() || !(0.0..=100.0).contains(&v) {
                    return Err("--slippage-bps must be in [0, 100]".to_string());
                }
                args.slippage_bps = v;
            }
            "--out-dir" => args.out_dir = Some(PathBuf::from(next_value(&mut it, &a)?)),
            "--id" => args.aras_id = next_value(&mut it, &a)?,
            "-h" | "--help" => {
                println!("{}", usage());
                std::process::exit(0);
            }
            other => return Err(format!("unknown argument {other}\n\n{}", usage())),
        }
    }
    if args.aras_id.trim().is_empty() {
        return Err("--id must be non-empty".to_string());
    }
    Ok(args)
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

fn format_utc_ms(ms: u64) -> String {
    let secs = ms / 1000;
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let (y, mo, d) = civil_from_days(days);
    format!(
        "{y:04}-{mo:02}-{d:02}T{:02}-{:02}-{:02}Z",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

#[derive(Serialize)]
struct LiveBarRecord {
    symbol: String,
    ts_ms: u64,
    action: String,
    reason: String,
    prediction_bps: Option<f64>,
    model_bps: Option<f64>,
    memory_bps: Option<f64>,
    belief_bps: Option<f64>,
    sigma_bps: Option<f64>,
    score: Option<f64>,
    episode_id: Option<u64>,
    fill_id: Option<u64>,
    matured_count: usize,
    equity_micro: i64,
    caps_pressure: f64,
    caps_reserve_target: f64,
    caps_deploy_cap: f64,
    caps_per_coin_cap: f64,
}

fn write_jsonl(path: &Path, lines: impl IntoIterator<Item = String>) -> Result<(), String> {
    let file = File::create(path).map_err(|e| format!("create {}: {e}", path.display()))?;
    let mut w = BufWriter::new(file);
    for line in lines {
        writeln!(w, "{line}").map_err(|e| format!("write {}: {e}", path.display()))?;
    }
    w.flush()
        .map_err(|e| format!("flush {}: {e}", path.display()))
}

fn run() -> Result<(), String> {
    let args = parse_args()?;

    // Only the two testnet variable names are retained from the env file.
    // Live API variables are never loaded or touched.
    let env = EnvFile::load_only(&args.env_file, &[TESTNET_KEY_VAR, TESTNET_SECRET_VAR])
        .map_err(|e| e.to_string())?;
    let creds = TestnetCredentials::from_env(&env).map_err(|e| e.to_string())?;
    let creds_status = format!("{creds:?}");

    let transport = CurlTransport::new(20);
    let client = BinanceTestnetClient::new(transport)
        .with_credentials(creds)
        .with_base_url(TESTNET_BASE_URL);

    client.ping().map_err(|e| e.to_string())?;
    let start_server_ms = client.server_time_ms().map_err(|e| e.to_string())?;
    let account: AccountSnapshot = client
        .account(start_server_ms, 5_000)
        .map_err(|e| e.to_string())?;
    eprintln!(
        "testnet: ping=ok signed_account_read=ok type={} can_trade={} can_withdraw={} funded_assets={} usdt_free={:.4} maker={} taker={}",
        account.account_type,
        account.can_trade,
        account.can_withdraw,
        account.funded_assets,
        account.usdt_free,
        account.maker_commission,
        account.taker_commission
    );

    let registry = match &args.registry_path {
        Some(p) => ScreenedCoinsRegistry::load_from_path(p)?,
        None => ScreenedCoinsRegistry::embedded_v1(),
    };

    // Derive active symbol pool from ScreenedCoinsRegistry (zero hardcoded favorite coins).
    // When `--symbols` is omitted, rank active `TradableGreen` pairs on Testnet by recent 1m quote liquidity.
    let active_symbols: Vec<String> = match &args.symbols {
        Some(explicit) => explicit.clone(),
        None => {
            let mut candidates: Vec<(f64, String)> = Vec::new();
            for sym in registry.tradable_green_symbols() {
                if let Ok(r) = client.symbol_rules(&sym) {
                    if r.status == "TRADING" {
                        if let Ok(bars) = client.klines(&sym, "1m", 5) {
                            let qv: f64 = bars.iter().map(|b| b.close * b.volume).sum();
                            if qv.is_finite() && qv > 0.0 {
                                candidates.push((qv, sym));
                            }
                        }
                    }
                }
            }
            candidates.sort_by(|a, b| {
                b.0.partial_cmp(&a.0)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| a.1.cmp(&b.1))
            });
            candidates
                .into_iter()
                .take(DEFAULT_MAX_GREEN_POOL)
                .map(|(_, s)| s)
                .collect()
        }
    };
    if active_symbols.is_empty() {
        return Err("no active TRADING Screened Coins discovered on testnet".to_string());
    }

    let mut rules: Vec<SymbolRules> = Vec::new();
    let mut screen_decisions: Vec<ScreenDecision> = Vec::new();
    for sym in &active_symbols {
        let r = client.symbol_rules(sym).map_err(|e| e.to_string())?;
        if r.status != "TRADING" {
            return Err(format!(
                "symbol {sym} is not TRADING on testnet (status={})",
                r.status
            ));
        }
        rules.push(r);
        screen_decisions.push(registry.evaluate(sym));
    }

    // Warmup: fetch recent closed 1m bars for each symbol.
    let fetch_limit = (args.warmup_bars + 10).min(1000);
    let mut warmup_by_symbol: BTreeMap<String, Vec<Bar>> = BTreeMap::new();
    for sym in &active_symbols {
        let raw = client
            .klines(sym, "1m", fetch_limit)
            .map_err(|e| e.to_string())?;
        let mut closed: Vec<Bar> = raw
            .into_iter()
            .filter(|b| b.close_time_ms < start_server_ms)
            .collect();
        if closed.len() > args.warmup_bars as usize {
            let excess = closed.len() - args.warmup_bars as usize;
            closed.drain(0..excess);
        }
        if closed.len() < MIN_WARMUP_BARS as usize {
            return Err(format!(
                "symbol {sym} returned only {} closed warmup bars (need >= {})",
                closed.len(),
                MIN_WARMUP_BARS
            ));
        }
        warmup_by_symbol.insert(sym.clone(), closed);
    }

    let mut warmup_bars: Vec<(String, Bar)> = Vec::new();
    for (sym, bars) in &warmup_by_symbol {
        for b in bars {
            warmup_bars.push((sym.clone(), b.clone()));
        }
    }
    warmup_bars.sort_by(|a, b| {
        a.1.close_time_ms
            .cmp(&b.1.close_time_ms)
            .then_with(|| a.1.open_time_ms.cmp(&b.1.open_time_ms))
            .then_with(|| a.0.cmp(&b.0))
    });
    let first_open_ms = warmup_bars
        .first()
        .map(|(_, b)| b.open_time_ms)
        .unwrap_or(start_server_ms);
    let born_ts = first_open_ms.min(start_server_ms);

    let starting_cash_micro = (args.starting_cash_usdt * 1_000_000.0).round() as i64;
    if starting_cash_micro <= 0 {
        return Err("starting cash resolved to <= 0 micro-units".to_string());
    }
    // Cost model: unless overridden, fees come from the verified testnet account
    // commission schedule (bps = commission rate * 10_000); slippage is explicit.
    let (effective_fee_bps, fee_source) = match args.fee_bps {
        Some(v) => (v, "cli_override".to_string()),
        None => (
            (account.taker_commission * 10_000.0).max(0.0),
            "binance_testnet_account_taker_commission".to_string(),
        ),
    };
    if !effective_fee_bps.is_finite() || !(0.0..=100.0).contains(&effective_fee_bps) {
        return Err("effective fee_bps out of range [0, 100]".to_string());
    }
    let mut cfg = ArasConfig::default();
    cfg.horizon_bars = args.horizon_bars;
    cfg.max_hold_bars = args.max_hold_bars;
    cfg.fee_bps = effective_fee_bps;
    cfg.slippage_bps = args.slippage_bps;
    let mut aras = Aras::with_registry(
        &args.aras_id,
        starting_cash_micro,
        cfg.clone(),
        registry.clone(),
        born_ts,
    );

    // The runner uses the paper twin only; make the locked-mode invariant explicit.
    assert_eq!(aras.mode, Mode::Paper);

    let mut events: Vec<ReplayEvent> = Vec::with_capacity(warmup_bars.len() + 200);
    let mut last_close_ts: BTreeMap<String, u64> = BTreeMap::new();
    let mut warmup_action_counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut warmup_last_bar_ts = 0u64;
    for (sym, bar) in &warmup_bars {
        let rep = aras.on_bar(sym, bar.clone());
        events.push(ReplayEvent::Bar {
            symbol: sym.clone(),
            bar: bar.clone(),
        });
        *warmup_action_counts.entry(rep.action).or_insert(0) += 1;
        last_close_ts.insert(sym.clone(), bar.close_time_ms);
        warmup_last_bar_ts = warmup_last_bar_ts.max(bar.close_time_ms);
    }
    let weights_after_warmup = aras.weights().map(|w| w.to_vec());
    let calibration_after_warmup = aras.calibration_summary();
    let outcomes_after_warmup = aras.outcomes_matured;

    // Initial heartbeat after warmup opens the live phase's risk/cap state.
    let mut last_server_ms = client.server_time_ms().map_err(|e| e.to_string())?;
    let hb0 = aras.on_heartbeat(last_server_ms);
    events.push(ReplayEvent::Heartbeat {
        ts_ms: last_server_ms,
    });
    let mut last_hb_ts = last_server_ms;
    let mut last_heartbeat: Option<HeartbeatReport> = Some(hb0);
    let mut heartbeats = 1usize;
    let mut resync_opened = 0usize;
    if let Some(hb) = &last_heartbeat {
        resync_opened += hb.opened_resync.len();
    }

    let live_start = Instant::now();
    let deadline = Duration::from_secs(args.minutes.saturating_mul(60));
    let mut poll_count = 0usize;
    let mut poll_errors = 0usize;
    let mut error_samples: VecDeque<String> = VecDeque::new();
    let mut live_actions: BTreeMap<String, usize> = BTreeMap::new();
    let mut live_records: Vec<LiveBarRecord> = Vec::new();
    let mut last_hb_wall = Instant::now();

    if args.minutes > 0 {
        loop {
            poll_count += 1;
            let server_now = match client.server_time_ms() {
                Ok(t) => t,
                Err(e) => {
                    poll_errors += 1;
                    if error_samples.len() < 12 {
                        error_samples.push_back(format!("time: {e}"));
                    }
                    last_server_ms
                }
            };
            last_server_ms = last_server_ms.max(server_now);

            let mut feeds: Vec<(String, Bar)> = Vec::new();
            for sym in &active_symbols {
                match client.klines(sym, "1m", 3) {
                    Ok(bars) => {
                        for b in bars {
                            let prev = last_close_ts.get(sym).copied().unwrap_or(0);
                            if b.close_time_ms <= server_now && b.close_time_ms > prev {
                                feeds.push((sym.clone(), b));
                            }
                        }
                    }
                    Err(e) => {
                        poll_errors += 1;
                        if error_samples.len() < 12 {
                            error_samples.push_back(format!("klines {sym}: {e}"));
                        }
                    }
                }
            }
            feeds.sort_by(|a, b| {
                a.1.close_time_ms
                    .cmp(&b.1.close_time_ms)
                    .then_with(|| a.0.cmp(&b.0))
            });
            for (sym, bar) in feeds {
                let prev = last_close_ts.get(&sym).copied().unwrap_or(0);
                if bar.close_time_ms <= prev {
                    continue;
                }
                let rep = aras.on_bar(&sym, bar.clone());
                events.push(ReplayEvent::Bar {
                    symbol: sym.clone(),
                    bar: bar.clone(),
                });
                last_close_ts.insert(sym.clone(), bar.close_time_ms);
                *live_actions.entry(rep.action.clone()).or_insert(0) += 1;
                live_records.push(LiveBarRecord {
                    symbol: sym,
                    ts_ms: rep.ts_ms,
                    action: rep.action.clone(),
                    reason: rep.reason.clone(),
                    prediction_bps: rep.prediction_bps,
                    model_bps: rep.model_bps,
                    memory_bps: rep.memory_bps,
                    belief_bps: rep.belief_bps,
                    sigma_bps: rep.sigma_bps,
                    score: rep.score,
                    episode_id: rep.episode_id,
                    fill_id: rep.fill_id,
                    matured_count: rep.matured.len(),
                    equity_micro: rep.equity_micro,
                    caps_pressure: rep.caps.pressure,
                    caps_reserve_target: rep.caps.reserve_target,
                    caps_deploy_cap: rep.caps.deploy_cap,
                    caps_per_coin_cap: rep.caps.per_coin_cap,
                });
                eprintln!(
                    "live bar {} {} close={:.8} action={} reason={}",
                    rep.symbol,
                    format_utc_ms(rep.ts_ms),
                    bar.close,
                    rep.action,
                    rep.reason
                );
            }

            if last_hb_wall.elapsed() >= Duration::from_secs(args.heartbeat_secs)
                && last_server_ms > last_hb_ts
            {
                let hb = aras.on_heartbeat(last_server_ms);
                events.push(ReplayEvent::Heartbeat {
                    ts_ms: last_server_ms,
                });
                resync_opened += hb.opened_resync.len();
                heartbeats += 1;
                last_hb_ts = last_server_ms;
                last_hb_wall = Instant::now();
                last_heartbeat = Some(hb);
            }

            let elapsed = live_start.elapsed();
            if elapsed >= deadline {
                break;
            }
            let sleep_for = Duration::from_secs(args.poll_secs).min(deadline - elapsed);
            if !sleep_for.is_zero() {
                std::thread::sleep(sleep_for);
            }
        }
    }
    let wall_elapsed = live_start.elapsed();

    // Final heartbeat so the persisted cap/state is current at session close.
    if last_server_ms > last_hb_ts {
        let hb = aras.on_heartbeat(last_server_ms);
        events.push(ReplayEvent::Heartbeat {
            ts_ms: last_server_ms,
        });
        resync_opened += hb.opened_resync.len();
        heartbeats += 1;
        last_heartbeat = Some(hb);
    }
    let end_server_ms = last_server_ms;

    // Output directory.
    let out_dir = args.out_dir.clone().unwrap_or_else(|| {
        PathBuf::from("./data/live-sessions")
            .join(format!("{}-{}", format_utc_ms(start_server_ms), args.aras_id))
    });
    fs::create_dir_all(&out_dir)
        .map_err(|e| format!("create out dir {}: {e}", out_dir.display()))?;
    let events_path = out_dir.join("events.jsonl");
    let snapshot_path = out_dir.join("snapshot.slab");
    let journal_path = out_dir.join("journal.jsonl");
    let meta_path = out_dir.join("meta.json");
    let report_path = out_dir.join("report.json");

    // Events JSONL (bars + heartbeats, exact feed order).
    {
        let file = File::create(&events_path)
            .map_err(|e| format!("create {}: {e}", events_path.display()))?;
        let mut w = BufWriter::new(file);
        for ev in &events {
            let line = serde_json::to_string(ev).map_err(|e| format!("serialize event: {e}"))?;
            writeln!(w, "{line}").map_err(|e| format!("write events: {e}"))?;
        }
        w.flush().map_err(|e| format!("flush events: {e}"))?;
    }

    // Transactional CRC32C slab snapshot (with shadow decode + .prev backup).
    let (slab_used_bytes, slab_crc32c) = aras
        .save_slab(&snapshot_path)
        .map_err(|e| e.to_string())?;

    // Journal JSONL.
    write_jsonl(
        &journal_path,
        aras.journal
            .iter()
            .map(|j: &JournalEntry| serde_json::to_string(j).unwrap_or_else(|_| "{}".to_string())),
    )?;

    // Meta (no secrets and no local username/machine paths).
    let meta = json!({
        "schema": "sbta-v2-live-meta-v0.2",
        "aras_id": aras.identity.aras_id,
        "created_wall_utc": format_utc_ms(start_server_ms),
        "exchange": "binance_spot_testnet",
        "base_url": TESTNET_BASE_URL,
        "credentials": {
            "source_env_file": "<redacted_env_path>",
            "loaded_env_names": [TESTNET_KEY_VAR, TESTNET_SECRET_VAR],
            "credential_status": creds_status,
            "testnet_api_key_present": env.has(TESTNET_KEY_VAR),
            "testnet_api_secret_present": env.has(TESTNET_SECRET_VAR),
            "live_api_credentials_loaded": false
        },
        "screened_coins_registry": {
            "registry_id": registry.registry_id,
            "snapshot_crc32c": format!("{:08x}", registry.snapshot_crc32c),
            "total_audited": registry.coins.len(),
            "tradable_green_total": registry.tradable_green_symbols().len(),
            "amber_no_new_entries_total": registry.amber_symbols().len(),
            "red_excluded_total": registry.red_symbols().len(),
            "active_session_decisions": screen_decisions
        },
        "read_only_account_snapshot": account,
        "symbol_rules": rules,
        "cli": {
            "symbols": active_symbols,
            "warmup_bars_requested": args.warmup_bars,
            "minutes": args.minutes,
            "poll_secs": args.poll_secs,
            "heartbeat_secs": args.heartbeat_secs,
            "starting_cash_usdt": args.starting_cash_usdt,
            "starting_cash_micro": starting_cash_micro,
            "horizon_bars": args.horizon_bars,
            "max_hold_bars": args.max_hold_bars,
            "slippage_bps": args.slippage_bps,
            "fee_bps_requested": args.fee_bps
        },
        "cost_model": {
            "fee_bps": effective_fee_bps,
            "fee_source": fee_source,
            "slippage_bps": args.slippage_bps,
            "round_trip_cost_bps": cfg.round_trip_cost_bps(),
            "bar_interval": "1m",
            "note": "paper twin cost model for this testnet session; not a profitability claim"
        },
        "aras_config": cfg,
        "modes": {
            "aras_mode": format!("{:?}", aras.mode),
            "order_execution": "none: paper twin only, zero exchange orders",
            "live_mode_requested": false,
            "live_trading_available_in_core": false
        }
    });
    fs::write(
        &meta_path,
        serde_json::to_string_pretty(&meta).map_err(|e| e.to_string())?,
    )
    .map_err(|e| format!("write {}: {e}", meta_path.display()))?;

    // Replay verification from the persisted event log.
    let events_raw =
        fs::read_to_string(&events_path).map_err(|e| format!("read events: {e}"))?;
    let mut replay_events: Vec<ReplayEvent> = Vec::new();
    for (i, line) in events_raw.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let ev: ReplayEvent = serde_json::from_str(line)
            .map_err(|e| format!("parse events line {}: {e}", i + 1))?;
        replay_events.push(ev);
    }
    let mut replayed = Aras::with_registry(
        &aras.identity.aras_id,
        starting_cash_micro,
        aras.config.clone(),
        registry.clone(),
        aras.born_ts,
    );
    for ev in &replay_events {
        match ev {
            ReplayEvent::Bar { symbol, bar } => {
                replayed.on_bar(symbol, bar.clone());
            }
            ReplayEvent::Heartbeat { ts_ms } => {
                replayed.on_heartbeat(*ts_ms);
            }
        }
    }
    let replay_digest = replayed.state_digest();
    let state_digest = aras.state_digest();
    let replay_digest_match = replay_digest == state_digest && replay_events.len() == events.len();
    let replay_full_equal = replayed == aras;

    let loaded_slab = Aras::load_slab(&snapshot_path).map_err(|e| e.to_string())?;
    let snapshot_roundtrip_equal = loaded_slab.state == aras
        && loaded_slab.format_version == FORMAT_VERSION
        && loaded_slab.crc32c == slab_crc32c;
    let restored_digest_match = loaded_slab.state.state_digest() == state_digest;
    let flow_metrics = aras.flow_metrics();

    // Derived report metrics.
    let equity_micro = aras.paper.equity_micro(&aras.marks_micro);
    let return_bps = (equity_micro as f64 / starting_cash_micro as f64 - 1.0) * 10_000.0;
    let realized_return_bps =
        aras.paper.realized_pnl_micro as f64 / starting_cash_micro as f64 * 10_000.0;
    let fees_paid_usdt = aras.paper.fees_paid_micro as f64 / 1_000_000.0;

    let mut journal_kind_counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut memory_traced_episodes = 0usize;
    let mut memory_nonzero_episodes = 0usize;
    let mut max_abs_memory_bps = 0.0f64;
    for j in &aras.journal {
        *journal_kind_counts.entry(j.kind.clone()).or_insert(0) += 1;
        if j.kind == "episode" {
            if let Some(d) = &j.data {
                if let Some(m) = d.get("memory_bps").and_then(|v| v.as_f64()) {
                    memory_traced_episodes += 1;
                    if m.abs() > 1e-9 {
                        memory_nonzero_episodes += 1;
                    }
                    max_abs_memory_bps = max_abs_memory_bps.max(m.abs());
                }
            }
        }
    }
    let episode_journals: Vec<&JournalEntry> = aras
        .journal
        .iter()
        .filter(|j| j.kind == "episode")
        .collect();
    let _ = episode_journals;

    let intentions_open = aras.intentions.open_items().len();
    let mut intention_status_counts: BTreeMap<String, usize> = BTreeMap::new();
    for item in &aras.intentions.items {
        let k = match item.status {
            sbta_aras::intentions::IntentionStatus::Open => "open",
            sbta_aras::intentions::IntentionStatus::InProgress => "in_progress",
            sbta_aras::intentions::IntentionStatus::Done => "done",
            sbta_aras::intentions::IntentionStatus::Failed => "failed",
            sbta_aras::intentions::IntentionStatus::Expired => "expired",
        };
        *intention_status_counts.entry(k.to_string()).or_insert(0) += 1;
    }

    let param = aras.param_record();
    let param_summary = param.map(|p| {
        json!({
            "id": p.id,
            "kind": p.kind,
            "version": p.version,
            "within_bounds": p.within_bounds(),
            "update_law": p.update_law,
            "learning_rate": p.learning_rate,
            "forgetting_lambda": p.forgetting_lambda,
            "decay_half_life_ms": p.decay_half_life_ms,
            "formula_version": p.formula_version,
            "evidence_ids_count": p.evidence_ids.len(),
            "last_evidence_id": p.evidence_ids.last(),
            "updated_at": p.updated_at,
            "value": p.value,
            "prior": p.prior,
            "bounds": p.bounds,
            "notes": p.notes
        })
    });

    let calibration = aras.calibration_summary();
    let semantic_sample: Vec<Value> = aras
        .memory
        .semantic
        .iter()
        .rev()
        .take(5)
        .map(|s| json!(s))
        .collect();
    let assoc_sample: Vec<Value> = aras
        .memory
        .proto_graph
        .edges
        .values()
        .take(5)
        .map(|e| json!(e))
        .collect();
    let beliefs_sample: Vec<Value> = aras.beliefs.beliefs.values().take(5).map(|b| json!(b)).collect();
    let recent_fills: Vec<Value> = aras
        .paper
        .fills
        .iter()
        .rev()
        .take(20)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .map(|f| json!(f))
        .collect();
    let last_journal: Vec<&JournalEntry> = aras.journal_tail(12).iter().collect();

    let report = json!({
        "schema": "sbta-v2-live-report-v0.1",
        "aras_id": aras.identity.aras_id,
        "session": {
            "start_server_ts_ms": start_server_ms,
            "end_server_ts_ms": end_server_ms,
            "start_utc": format_utc_ms(start_server_ms),
            "end_utc": format_utc_ms(end_server_ms),
            "configured_minutes": args.minutes,
            "wall_elapsed_secs": wall_elapsed.as_secs_f64(),
            "poll_count": poll_count,
            "poll_errors": poll_errors,
            "error_samples": error_samples,
            "heartbeats": heartbeats,
            "warmup_bars_per_symbol": warmup_by_symbol.iter().map(|(s, b)| (s.clone(), b.len())).collect::<BTreeMap<_, _>>(),
            "warmup_bars_total": warmup_bars.len(),
            "warmup_last_bar_ts_ms": warmup_last_bar_ts,
            "live_bars": live_records.len(),
            "events_total": events.len(),
            "warmup_action_counts": warmup_action_counts,
            "live_action_counts": live_actions,
            "resync_intentions_opened": resync_opened
        },
        "connection": {
            "exchange": "binance_spot_testnet",
            "base_url": TESTNET_BASE_URL,
            "ping": "ok",
            "signed_account_read": "ok",
            "credential_status": creds_status,
            "live_api_credentials_loaded": false,
            "orders_placed": 0,
            "order_execution": "none: paper twin only",
            "live_mode": "locked (never requested by runner)",
            "cost_model": {
                "horizon_bars": args.horizon_bars,
                "max_hold_bars": args.max_hold_bars,
                "fee_bps": effective_fee_bps,
                "fee_source": fee_source,
                "slippage_bps": args.slippage_bps,
                "round_trip_cost_bps": cfg.round_trip_cost_bps(),
                "bar_interval": "1m"
            }
        },
        "account_snapshot": account,
        "intelligence": {
            "mode": format!("{:?}", aras.mode),
            "boot_count": aras.identity.boot_count,
            "weights_after_warmup": weights_after_warmup,
            "weights_final": aras.weights(),
            "param_record": param_summary,
            "param_bounds_ok": aras.params.all_within_bounds(),
            "weight_updates": aras.weight_updates.len(),
            "episodes_recorded": aras.episodes_recorded,
            "outcomes_matured": aras.outcomes_matured,
            "outcomes_after_warmup": outcomes_after_warmup,
            "calibration_after_warmup": calibration_after_warmup,
            "calibration": calibration,
            "consolidations": aras.consolidations,
            "flow_metrics": flow_metrics,
            "slab_crc32c": format!("{slab_crc32c:08x}"),
            "slab_used_bytes": slab_used_bytes,
            "memory": {
                "episodes_stored": aras.memory.episodes.len(),
                "semantic_items": aras.memory.semantic.len(),
                "prototype_edges": aras.memory.proto_graph.edges.len(),
                "procedures": aras.memory.procedures,
                "episodes_with_memory_trace": memory_traced_episodes,
                "episodes_with_nonzero_memory_bias": memory_nonzero_episodes,
                "max_abs_memory_bias_bps": max_abs_memory_bps,
                "semantic_sample": semantic_sample,
                "prototype_edge_sample": assoc_sample
            },
            "beliefs": {
                "count": aras.beliefs.len(),
                "sample": beliefs_sample
            },
            "source_reliability": aras.source_reliability,
            "self_model": aras.self_model,
            "drives": aras.drives,
            "dominant_drive": aras.drives.dominant().0,
            "attention_items": aras.attention.items.len(),
            "attention_seen_subjects": aras.attention.seen.len(),
            "intentions": {
                "total": aras.intentions.items.len(),
                "open": intentions_open,
                "by_status": intention_status_counts,
                "sample_last": aras.intentions.items.iter().rev().take(6).collect::<Vec<_>>()
            },
            "caps_final": aras.caps,
            "last_heartbeat": last_heartbeat,
            "hwm_micro": aras.hwm_micro,
            "day_start_equity_micro": aras.day_start_equity_micro,
            "contributed_capital_micro": aras.contributed_capital_micro
        },
        "paper_twin": {
            "initial_cash_micro": aras.paper.initial_cash_micro,
            "cash_micro": aras.paper.cash_micro,
            "equity_micro": equity_micro,
            "realized_pnl_micro": aras.paper.realized_pnl_micro,
            "unrealized_pnl_micro": aras.paper.unrealized_pnl_micro(&aras.marks_micro),
            "fees_paid_micro": aras.paper.fees_paid_micro,
            "fees_paid_usdt": fees_paid_usdt,
            "return_bps": return_bps,
            "realized_return_bps": realized_return_bps,
            "fills": aras.paper.fills.len(),
            "closed_trades": aras.paper.closed_trades,
            "winning_trades": aras.paper.winning_trades,
            "losing_trades": aras.paper.losing_trades,
            "open_positions": aras.paper.positions,
            "open_position_count": aras.paper.positions.len(),
            "recent_fills": recent_fills
        },
        "live_bars": live_records,
        "journal": {
            "entries": aras.journal.len(),
            "by_kind": journal_kind_counts,
            "last_entries": last_journal
        },
        "verification": {
            "replay_events": replay_events.len(),
            "replay_digest_match": replay_digest_match,
            "replay_full_equal": replay_full_equal,
            "replay_digest": replay_digest,
            "state_digest": state_digest,
            "snapshot_roundtrip_equal": snapshot_roundtrip_equal,
            "restored_digest_match": restored_digest_match
        },
        "files": {
            "meta": meta_path.display().to_string(),
            "events": events_path.display().to_string(),
            "snapshot": snapshot_path.display().to_string(),
            "journal": journal_path.display().to_string(),
            "report": report_path.display().to_string()
        }
    });
    fs::write(
        &report_path,
        serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?,
    )
    .map_err(|e| format!("write {}: {e}", report_path.display()))?;

    // Human summary to stdout (no secrets).
    let action_line = |m: &BTreeMap<String, usize>| {
        m.iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join(",")
    };
    println!("SBTA V2 intelligence core live testnet paper session");
    println!(
        "connection: binance_spot_testnet ping=ok signed_account_read=ok account_type={} can_trade={} can_withdraw={} funded_assets={} usdt_free={:.4} order_execution=none",
        account.account_type, account.can_trade, account.can_withdraw, account.funded_assets, account.usdt_free
    );
    println!(
        "credentials: testnet_key={} testnet_secret={} live_credentials_loaded=false ({})",
        env.has(TESTNET_KEY_VAR),
        env.has(TESTNET_SECRET_VAR),
        creds_status
    );
    println!(
        "session: minutes={} poll_secs={} polls={} poll_errors={} heartbeats={} warmup_bars={} live_bars={} events={}",
        args.minutes, args.poll_secs, poll_count, poll_errors, heartbeats, warmup_bars.len(), live_records.len(), events.len()
    );
    println!("warmup actions: {}", action_line(&warmup_action_counts));
    println!("live actions: {}", action_line(&live_actions));
    println!(
        "learning: episodes={} outcomes_matured={} weight_updates={} open_head_atoms={} max_anchor_drift={:.3e} consolidations={} semantic_items={} proto_edges={} bounds_ok={}",
        aras.episodes_recorded,
        aras.outcomes_matured,
        aras.weight_updates.len(),
        flow_metrics.atoms_minted,
        flow_metrics.max_anchor_drift,
        aras.consolidations,
        aras.memory.semantic.len(),
        aras.memory.proto_graph.edges.len(),
        aras.params.all_within_bounds()
    );
    println!("weights_final: {:?}", aras.weights());
    println!(
        "calibration: n={} brier={:.4} ece={:.4} hit_rate={:?} mae_bps={:.2} rmse_bps={:.2}",
        calibration.n, calibration.brier, calibration.ece, calibration.hit_rate, calibration.mae_bps, calibration.rmse_bps
    );
    println!(
        "paper_twin: fills={} closed_trades={} wins={} losses={} fees_usdt={:.4} realized_pnl_usdt={:.4} unrealized_pnl_usdt={:.4} equity_usdt={:.4} return_bps={:.2}",
        aras.paper.fills.len(),
        aras.paper.closed_trades,
        aras.paper.winning_trades,
        aras.paper.losing_trades,
        fees_paid_usdt,
        aras.paper.realized_pnl_micro as f64 / 1_000_000.0,
        aras.paper.unrealized_pnl_micro(&aras.marks_micro) as f64 / 1_000_000.0,
        equity_micro as f64 / 1_000_000.0,
        return_bps
    );
    println!(
        "intentions: total={} open={} resync_opened={} dominant_drive={}",
        aras.intentions.items.len(),
        intentions_open,
        resync_opened,
        aras.drives.dominant().0
    );
    println!(
        "memory trace: episodes_with_memory={} nonzero_memory={} max_abs_memory_bps={:.2}",
        memory_traced_episodes, memory_nonzero_episodes, max_abs_memory_bps
    );
    println!(
        "verification: replay_events={} replay_digest_match={} replay_full_equal={} snapshot_roundtrip_equal={} digest={}",
        replay_events.len(),
        replay_digest_match,
        replay_full_equal,
        snapshot_roundtrip_equal,
        state_digest
    );
    println!("session_dir: {}", out_dir.display());

    if !replay_digest_match || !replay_full_equal || !snapshot_roundtrip_equal || !restored_digest_match {
        return Err(format!(
            "verification failed: replay_digest_match={replay_digest_match} replay_full_equal={replay_full_equal} snapshot_roundtrip_equal={snapshot_roundtrip_equal} restored_digest_match={restored_digest_match} (report at {})",
            report_path.display()
        ));
    }
    Ok(())
}

fn main() {
    if let Err(e) = run() {
        eprintln!("sbta-live error: {e}");
        std::process::exit(1);
    }
}
