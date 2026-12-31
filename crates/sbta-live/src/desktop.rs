// SBTA V2 — Unified Localhost API + SSE + Live Aras Intelligence Core + SQLite WAL Daemon.
// Serves the responsive desktop UI on 127.0.0.1:<port> with real Binance Spot Testnet & Live
// synchronization, automatic V1 vault/ledger migration, initial 15m calibration, exact integer
// micro-unit accounting, 3-tier balance-flow reconciliation, Zakat Hawl/Nisab, CSV & PDF exports,
// AES-256-GCM encrypted backup/restore, and bounded < 4 MB ARASCFI2 CRC32C slab persistence.

#![forbid(unsafe_code)]

use crate::updater::{
    self, check_release_manifest, cli_sign_manifest, default_os_data_dir, get_update_status,
    install_staged_update, run_isolated_update_simulation, schedule_relaunch,
    start_update_download, status_json_value, sweep_legacy_v1_artifacts, APP_VERSION,
};
use crate::window::launch_native_window;
use axum::{
    extract::{DefaultBodyLimit, Path as AxumPath, Query, State},
    http::{header, StatusCode},
    response::{
        sse::{Event, KeepAlive, Sse},
        Html, IntoResponse, Response,
    },
    routing::{get, post},
    Json, Router,
};
use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use chrono::{Datelike, TimeZone, Utc};
use sbta_adapters::{
    fetch_all_approved_recent_trades, fetch_approved_market_snapshots, fetch_outbound_ipv4,
    generate_client_order_id, is_approved_halal_pair, send_telegram_alert,
    submit_spot_market_order_idempotent, verify_and_fetch_account, AdapterError,
    ApprovedCoinMarketSnapshot, ExchangeTradeFill, SpotMarketOrderOutcome, SpotMarketOrderRequest,
    VerifiedSpotAccount,
};
use sbta_aras::{
    driver_copy::{compose_driver_headline, DriverSnapshot},
    news::ThreeScaleNewsGraph,
    Aras, ArasConfig, Bar, JournalEntry,
};
use sbta_store::{
    create_encrypted_backup, format_micro_usd, has_v1_migrated, migrate_v1_for_data_dir,
    now_unix_ms, render_monthly_statement_csv, render_monthly_statement_pdf, render_zakat_csv,
    render_zakat_pdf, restore_encrypted_backup,
    zakat::{
        compute_zakat_report, purification_from_compliance_flip, GOLD_85G_DEFAULT_MICRO,
        SILVER_595G_DEFAULT_MICRO,
    },
    BalanceFlowRecord, ComplianceFlipEvent, CredentialVault, EquityPointRow, FlowClassification,
    FlowStatus, LedgerFillRow, MonthlyStatementRow, NisabStandard, PortfolioHoldingRow,
    SqliteStore, SyncCursor, ThreeTierReconciler, VaultConnectionSummary, VenueMode, ZakatBasis,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::convert::Infallible;
use std::fs;
use std::future::Future;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::pin::Pin;
use std::process::ExitCode;
use std::sync::{mpsc, Arc, Mutex};
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::sync::broadcast;

type RecvFut = Pin<
    Box<
        dyn Future<
                Output = (
                    Result<String, broadcast::error::RecvError>,
                    broadcast::Receiver<String>,
                ),
            > + Send,
    >,
>;

struct SseBroadcastStream {
    fut: RecvFut,
}

impl SseBroadcastStream {
    fn new(rx: broadcast::Receiver<String>) -> Self {
        Self {
            fut: Box::pin(Self::next_msg(rx)),
        }
    }

    async fn next_msg(
        mut rx: broadcast::Receiver<String>,
    ) -> (
        Result<String, broadcast::error::RecvError>,
        broadcast::Receiver<String>,
    ) {
        let res = rx.recv().await;
        (res, rx)
    }
}

impl futures_core::Stream for SseBroadcastStream {
    type Item = Result<Event, Infallible>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        match self.fut.as_mut().poll(cx) {
            Poll::Pending => Poll::Pending,
            Poll::Ready((res, rx)) => {
                self.fut = Box::pin(Self::next_msg(rx));
                match res {
                    Ok(msg) => Poll::Ready(Some(Ok(Event::default().event("tick").data(msg)))),
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        cx.waker().wake_by_ref();
                        Poll::Pending
                    }
                    Err(broadcast::error::RecvError::Closed) => Poll::Ready(None),
                }
            }
        }
    }
}

const UI_HTML: &str = include_str!("../ui/app.html");
const APPROVED_COINS: [&str; 9] = [
    "BTC", "PAXG", "ETH", "LINK", "SOL", "AVAX", "LTC", "ADA", "NEAR",
];

pub struct DaemonConfig {
    pub show_version: bool,
    pub headless: bool,
    pub port: u16,
    pub port_pinned: bool,
    pub data_dir: PathBuf,
    pub seed_dummy_qa: bool,
    pub tick_ms: u64,
    pub sign_manifest: Option<(PathBuf, PathBuf)>,
    pub apply_update_sim: bool,
    pub allow_local_update_test: bool,
}

fn parse_args() -> Result<DaemonConfig, String> {
    let mut cfg = DaemonConfig {
        show_version: false,
        headless: false,
        port: 8795,
        port_pinned: false,
        data_dir: default_os_data_dir(),
        seed_dummy_qa: false,
        tick_ms: 1500,
        sign_manifest: None,
        apply_update_sim: false,
        allow_local_update_test: false,
    };
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--version" | "-V" => cfg.show_version = true,
            "--headless" => cfg.headless = true,
            "--seed-dummy-qa" => cfg.seed_dummy_qa = true,
            "--apply-update-sim" => cfg.apply_update_sim = true,
            "--allow-local-update-test" => cfg.allow_local_update_test = true,
            "--port" => {
                let raw = it.next().ok_or("missing --port value")?;
                cfg.port = raw.parse().map_err(|_| "invalid --port")?;
                cfg.port_pinned = true;
            }
            "--data-dir" => {
                let raw = it.next().ok_or("missing --data-dir value")?;
                cfg.data_dir = PathBuf::from(raw);
            }
            "--tick-ms" => {
                let raw = it.next().ok_or("missing --tick-ms value")?;
                cfg.tick_ms = raw
                    .parse::<u64>()
                    .map_err(|_| "invalid --tick-ms")?
                    .max(250);
            }
            "--sign-manifest" => {
                let inp = it
                    .next()
                    .ok_or("--sign-manifest requires <in.json> <out.json>")?;
                let outp = it
                    .next()
                    .ok_or("--sign-manifest requires <in.json> <out.json>")?;
                cfg.sign_manifest = Some((PathBuf::from(inp), PathBuf::from(outp)));
            }
            "--help" | "-h" => {
                println!(
                    "sbta-live {APP_VERSION}\n\
                     Usage: sbta-live [--version] [--headless] [--port <port>] [--data-dir <dir>] [--apply-update-sim]"
                );
                std::process::exit(0);
            }
            other => return Err(format!("unknown arg: {other}")),
        }
    }
    Ok(cfg)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct CoinQuote {
    sym: String,
    name: String,
    price_micro: i64,
    chg_pct: f64,
    signal: u32,
    series: Vec<f64>,
    floor_usd: f64,
    target_usd: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CalibrationState {
    status: String,
    last_calibrated_ms: i64,
    bars_processed: usize,
    reserve_pct: u32,
    per_coin_cap_pct: u32,
    summary: String,
}

impl CalibrationState {
    fn uncalibrated() -> Self {
        Self {
            status: "uncalibrated".to_string(),
            last_calibrated_ms: 0,
            bars_processed: 0,
            reserve_pct: 20,
            per_coin_cap_pct: 15,
            summary: "Connect your Binance API key to sync Spot balances and run initial calibration."
                .to_string(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ActivityEventView {
    ts_ms: i64,
    kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    sym: Option<String>,
    title: String,
    detail: String,
}

struct AppInner {
    data_dir: PathBuf,
    slab_path: PathBuf,
    seed_dummy_qa: bool,
    era: String,
    venue: VenueMode,
    aras: Aras,
    store: SqliteStore,
    reconciler: ThreeTierReconciler,
    news: ThreeScaleNewsGraph,
    cursor: SyncCursor,
    quotes: BTreeMap<String, CoinQuote>,
    holdings: Vec<PortfolioHoldingRow>,
    cash_micro: i64,
    tick_seq: u64,
    last_slab_bytes: usize,
    last_slab_crc: u32,
    extra_dep_micro: i64,
    trading_profit_micro: i64,
    net_capital_micro: i64,
    purification_due_micro: i64,
    elapsed_lunar_days: u32,
    last_flow_label: String,
    workspace: Value,
    outbound_ip: String,
    v1_migrated: bool,
    calibration: CalibrationState,
    last_cycle_ms: i64,
    orders_executed: u64,
    live_confirmed_session: bool,
    activity_events: Vec<ActivityEventView>,
}

#[derive(Clone)]
pub struct SharedState {
    inner: Arc<Mutex<AppInner>>,
    vault: Arc<Mutex<CredentialVault>>,
    update_store: Arc<Mutex<SqliteStore>>,
    calib_gate: Arc<tokio::sync::Mutex<()>>,
    data_dir: PathBuf,
    seed_dummy_qa: bool,
    allow_local_update_test: bool,
    tx: broadcast::Sender<String>,
}

fn current_utc_month_key(ts_ms: i64) -> String {
    if let Some(dt) = Utc.timestamp_millis_opt(ts_ms).single() {
        format!("{:04}-{:02}", dt.year(), dt.month())
    } else {
        "2026-12".to_string()
    }
}

fn era_for_venue(venue: VenueMode, seed_dummy_qa: bool) -> String {
    if seed_dummy_qa {
        "dummy_qa".to_string()
    } else {
        match venue {
            VenueMode::Live => "live".to_string(),
            VenueMode::Testnet => "testnet".to_string(),
        }
    }
}

fn venue_str(venue: VenueMode) -> &'static str {
    match venue {
        VenueMode::Live => "live",
        VenueMode::Testnet => "testnet",
    }
}

fn parse_venue_str(raw: &str) -> Result<VenueMode, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "testnet" | "paper" | "binance_testnet" => Ok(VenueMode::Testnet),
        "live" | "mainnet" | "official" | "binance" => Ok(VenueMode::Live),
        _ => Err("Select either 'testnet' or 'live' as the exchange venue.".to_string()),
    }
}

/// Sanitizes user-facing strings to guarantee zero em-dashes, zero `snake_case`,
/// and zero internal plumbing identifiers in API payloads or DOM text.
fn clean_ui_text(raw: &str) -> String {
    let mut s = raw
        .replace('\u{2014}', " · ")
        .replace('\u{2013}', " - ")
        .replace('_', " ");
    for (needle, repl) in [
        ("bps", "basis points"),
        ("BPS", "basis points"),
        ("SQLite", "local storage"),
        ("sqlite", "local storage"),
        ("CRC32C", "integrity check"),
        ("-2015", "key or IP permission error"),
        ("127.0.0.1", "localhost"),
        ("200 OK", "verified"),
    ] {
        if s.contains(needle) {
            s = s.replace(needle, repl);
        }
    }
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn friendly_adapter_error(err: &AdapterError) -> String {
    match err {
        AdapterError::Config(msg) => clean_ui_text(msg),
        AdapterError::Api { code: -2015, .. } => {
            "Binance rejected this API key or IP permission. Confirm Spot trading is enabled and check your IP restriction settings."
                .to_string()
        }
        AdapterError::Api { code: -2014, .. } => {
            "Binance reported an invalid API key format. Paste the exact key from Binance API Management."
                .to_string()
        }
        AdapterError::Api { code: -1022, .. } => {
            "Binance rejected the API secret signature. Re-enter your API Secret carefully."
                .to_string()
        }
        AdapterError::Api { code: -1021, .. } => {
            "System clock is out of sync with Binance servers. Enable automatic OS network time sync."
                .to_string()
        }
        AdapterError::Api { msg, .. } => {
            let cleaned = clean_ui_text(msg);
            if cleaned.is_empty() {
                "Exchange request was declined by Binance. Verify your API key permissions."
                    .to_string()
            } else {
                format!("Binance notice: {cleaned}")
            }
        }
        AdapterError::Http { status: 401 | 403, .. } => {
            "Access denied by the remote service. Verify your credentials and permissions."
                .to_string()
        }
        AdapterError::Http { status, .. } => {
            format!("Exchange service returned HTTP {status}. Please try again shortly.")
        }
        AdapterError::Transport(_) => {
            "Could not reach the remote service right now. Check your internet connection and try again."
                .to_string()
        }
        AdapterError::Parse(_) => {
            "Received an unexpected response format from the exchange. Please retry."
                .to_string()
        }
        AdapterError::Io(_) | AdapterError::MissingEnv(_) => {
            "Local credential configuration could not be read.".to_string()
        }
    }
}

fn default_workspace(paused: bool, stmt_month: &str) -> Value {
    json!({
        "view": "overview",
        "themeMode": "dark",
        "paused": paused,
        "blur": false,
        "zakatEnabled": true,
        "zakatNisab": "silver",
        "zakatBasis": "lunar",
        "expandedList": [],
        "activeHolding": "BTC",
        "activeCoin": "BTC",
        "pfTf": "1M",
        "stmtMonth": stmt_month,
        "coinFilter": "all",
        "coinSearch": "",
        "actFilter": "all"
    })
}

fn seed_quotes() -> BTreeMap<String, CoinQuote> {
    let defs: [(&str, &str, f64, f64, u32, f64, f64); 9] = [
        ("BTC", "Bitcoin", 96420.00, 2.14, 84, 94900.0, 98200.0),
        ("PAXG", "PAX Gold", 2645.00, 0.84, 78, 2612.0, 2685.0),
        ("LINK", "Chainlink", 22.45, 1.52, 74, 21.60, 23.40),
        ("ETH", "Ethereum", 3392.40, 1.18, 61, 3310.0, 3440.0),
        ("SOL", "Solana", 194.80, -0.64, 24, 188.0, 202.0),
        ("AVAX", "Avalanche", 38.90, -0.42, 38, 37.40, 40.50),
        ("LTC", "Litecoin", 104.20, 0.55, 48, 101.0, 107.0),
        ("ADA", "Cardano", 0.94, 0.91, 52, 0.90, 0.99),
        ("NEAR", "NEAR Protocol", 5.42, -0.38, 32, 5.18, 5.72),
    ];
    let mut map = BTreeMap::new();
    for (sym, name, price, chg, sig, floor, target) in defs {
        let series: Vec<f64> = (0..20)
            .map(|i| {
                let frac = (i as f64) / 19.0;
                price * (1.0 - (chg / 100.0) * (1.0 - frac) + 0.003 * ((i as f64) * 1.1).sin())
            })
            .collect();
        map.insert(
            sym.to_string(),
            CoinQuote {
                sym: sym.to_string(),
                name: name.to_string(),
                price_micro: (price * 1_000_000.0).round() as i64,
                chg_pct: chg,
                signal: sig,
                series,
                floor_usd: floor,
                target_usd: target,
            },
        );
    }
    map
}

fn seed_dummy_holdings() -> Vec<PortfolioHoldingRow> {
    vec![
        PortfolioHoldingRow {
            sym: "BTC".to_string(),
            qty: 0.036,
            price_usd: 96420.0,
            value_usd: 3471.12,
            cost_basis_usd: 3250.0,
            pnl_usd: 221.12,
            pnl_pct: 6.80,
            alloc_pct: 33.11,
        },
        PortfolioHoldingRow {
            sym: "PAXG".to_string(),
            qty: 0.85,
            price_usd: 2645.0,
            value_usd: 2248.25,
            cost_basis_usd: 2110.0,
            pnl_usd: 138.25,
            pnl_pct: 6.55,
            alloc_pct: 21.45,
        },
        PortfolioHoldingRow {
            sym: "LINK".to_string(),
            qty: 72.0,
            price_usd: 22.45,
            value_usd: 1616.40,
            cost_basis_usd: 1493.17,
            pnl_usd: 123.23,
            pnl_pct: 8.25,
            alloc_pct: 15.42,
        },
    ]
}

fn seed_dummy_database(store: &mut SqliteStore, era: &str) -> Result<(), String> {
    if !store
        .list_monthly_statements(era)
        .map_err(|e| e.to_string())?
        .is_empty()
    {
        return Ok(());
    }
    let months = [
        (
            "2026-12",
            9_500_000_000,
            500_000_000,
            0,
            514_000_000,
            -31_400_000,
            482_600_000,
            10_482_600_000,
            14,
        ),
        (
            "2026-11",
            8_881_600_000,
            300_000_000,
            0,
            342_800_000,
            -24_400_000,
            318_400_000,
            9_500_000_000,
            11,
        ),
        (
            "2026-10",
            8_687_450_000,
            0,
            0,
            212_500_000,
            -18_350_000,
            194_150_000,
            8_881_600_000,
            9,
        ),
        (
            "2026-09",
            8_250_000_000,
            250_000_000,
            0,
            201_200_000,
            -13_750_000,
            187_450_000,
            8_687_450_000,
            7,
        ),
    ];
    for (m, open, add, out, gross, fees, net, close, trades) in months {
        store
            .upsert_monthly_statement(&MonthlyStatementRow {
                era: era.to_string(),
                month_utc: m.to_string(),
                open_micro: open,
                added_micro: add,
                outflow_micro: out,
                gross_pnl_micro: gross,
                fees_micro: fees,
                net_pnl_micro: net,
                close_micro: close,
                drift_micro: 0,
                trades_count: trades,
            })
            .map_err(|e| e.to_string())?;
    }
    store
        .upsert_balance_flow(&BalanceFlowRecord {
            flow_id: "flw_pending_250".to_string(),
            era: era.to_string(),
            ts_ms: 1_798_657_920_000,
            delta_micro: -250_000_000,
            tier: 3,
            status: FlowStatus::Quarantined,
            classification: FlowClassification::Unmatched,
            external_ref: None,
            note: "No matching trade or transfer ID. Needs 1-click confirmation.".to_string(),
            resolved_ts_ms: None,
        })
        .map_err(|e| e.to_string())?;
    store
        .upsert_balance_flow(&BalanceFlowRecord {
            flow_id: "flw_dep_500".to_string(),
            era: era.to_string(),
            ts_ms: 1_798_455_720_000,
            delta_micro: 500_000_000,
            tier: 2,
            status: FlowStatus::Adjusted,
            classification: FlowClassification::MatchedDeposit,
            external_ref: Some("dep_tx_dec28".to_string()),
            note: "Matched exchange deposit. Capital updated; profit isolated.".to_string(),
            resolved_ts_ms: Some(1_798_455_720_000),
        })
        .map_err(|e| e.to_string())?;
    store
        .upsert_zakat_hawl(era, Some(1_773_500_000_000), 284, true, 0, now_unix_ms())
        .map_err(|e| e.to_string())?;
    Ok(())
}

fn month_label(month_key: &str) -> String {
    let parts: Vec<&str> = month_key.split('-').collect();
    if parts.len() == 2 {
        let m_name = match parts[1] {
            "01" => Some("January"),
            "02" => Some("February"),
            "03" => Some("March"),
            "04" => Some("April"),
            "05" => Some("May"),
            "06" => Some("June"),
            "07" => Some("July"),
            "08" => Some("August"),
            "09" => Some("September"),
            "10" => Some("October"),
            "11" => Some("November"),
            "12" => Some("December"),
            _ => None,
        };
        if let Some(mn) = m_name {
            return format!("{mn} {}", parts[0]);
        }
    }
    month_key.to_string()
}

fn flow_status_label(st: FlowStatus) -> &'static str {
    match st {
        FlowStatus::Quarantined => "Quarantined",
        FlowStatus::Adjusted => "Adjusted",
        FlowStatus::Confirmed => "Confirmed",
    }
}

fn flow_class_label(cls: FlowClassification) -> &'static str {
    match cls {
        FlowClassification::Unmatched => "Pending Review",
        FlowClassification::MatchedDeposit => "Matched Deposit",
        FlowClassification::MatchedWithdrawal => "Matched Withdrawal",
        FlowClassification::InternalTransfer => "Internal Transfer",
        FlowClassification::PersonalTransfer => "Personal Transfer",
        FlowClassification::ExchangeFee => "Exchange Fee",
    }
}

fn push_activity_event(st: &mut AppInner, kind: &str, title: &str, detail: &str) {
    let norm_kind = match kind.trim().to_ascii_lowercase().as_str() {
        "trade" => "trade",
        "hold" => "hold",
        _ => "watch",
    };
    let sym = APPROVED_COINS
        .iter()
        .find(|&&c| title.contains(c) || detail.contains(c))
        .map(|s| (*s).to_string());
    let ev = ActivityEventView {
        ts_ms: now_unix_ms(),
        kind: norm_kind.to_string(),
        sym,
        title: clean_ui_text(title),
        detail: clean_ui_text(detail),
    };
    st.activity_events.insert(0, ev);
    if st.activity_events.len() > 40 {
        st.activity_events.truncate(40);
    }
}

fn derive_activity_events(st: &AppInner) -> Vec<ActivityEventView> {
    let mut out = st.activity_events.clone();
    if let Ok(fills) = st.store.list_fills(&st.era, 20) {
        for f in fills {
            let base = f.symbol.strip_suffix("USDT").unwrap_or(&f.symbol);
            let side_label = if f.side.eq_ignore_ascii_case("sell") {
                "Sold"
            } else {
                "Bought"
            };
            let qty = (f.qty_micro as f64) / 1_000_000.0;
            let gross = format_micro_usd(f.gross_micro);
            let title = format!("{side_label} {base} ({gross})");
            let detail = clean_ui_text(&format!("Qty {qty:.6} {base} · {}", f.reason));
            if !out.iter().any(|e| e.ts_ms == f.ts_ms && e.title == title) {
                out.push(ActivityEventView {
                    ts_ms: f.ts_ms,
                    kind: "trade".to_string(),
                    sym: Some(base.to_string()),
                    title,
                    detail,
                });
            }
        }
    }
    out.sort_by(|a, b| b.ts_ms.cmp(&a.ts_ms));
    out.truncate(30);
    out
}

fn compute_coin_signal(aras: &Aras, sym: &str, chg_pct: f64, bars: &[Bar]) -> u32 {
    let pair = format!("{sym}USDT");
    let has_pos = aras.paper.is_long(&pair);
    let trend_term = if bars.len() >= 8 {
        let first = bars[bars.len() - 8].close.max(1e-9);
        let last = bars[bars.len() - 1].close;
        ((last - first) / first) * 450.0
    } else {
        chg_pct * 2.2
    };
    let base = 50.0 + trend_term + chg_pct * 1.4 + if has_pos { 8.0 } else { 0.0 };
    base.round().clamp(8.0, 96.0) as u32
}

fn build_engine_json(st: &AppInner, api_key_connected: bool) -> Value {
    let paused = st.aras.autonomy_paused;
    let can_activate = api_key_connected || st.seed_dummy_qa;
    let status_label = if !can_activate {
        "No API Key"
    } else {
        match (st.venue, paused) {
            (VenueMode::Testnet, true) => "Testnet · Paused",
            (VenueMode::Testnet, false) => "Testnet · Active",
            (VenueMode::Live, true) => "Live · Paused",
            (VenueMode::Live, false) => "Live · Active",
        }
    };
    json!({
        "paused": paused,
        "statusLabel": status_label,
        "canActivate": can_activate,
        "lastCycleMs": st.last_cycle_ms,
        "ordersExecuted": st.orders_executed
    })
}

fn build_snapshot_json(
    st: &AppInner,
    vault_summary: &VaultConnectionSummary,
    update_val: Value,
) -> Value {
    let api_key_connected = vault_summary.is_venue_connected(st.venue);
    let masked_key_hint = vault_summary.masked_hint_for_venue(st.venue).to_string();

    let flows = st.store.list_balance_flows(&st.era).unwrap_or_default();
    let quarantined = flows.iter().find(|f| f.status == FlowStatus::Quarantined);
    let flow_items: Vec<Value> = flows
        .iter()
        .take(50)
        .map(|f| {
            json!({
                "flowId": f.flow_id,
                "tsMs": f.ts_ms,
                "deltaMicro": f.delta_micro,
                "deltaUsd": (f.delta_micro as f64) / 1_000_000.0,
                "tier": f.tier,
                "status": flow_status_label(f.status),
                "classification": flow_class_label(f.classification),
                "note": clean_ui_text(&f.note),
                "resolvedTsMs": f.resolved_ts_ms
            })
        })
        .collect();

    let stmts = st.store.list_monthly_statements(&st.era).unwrap_or_default();
    let mut months_map = serde_json::Map::new();
    for s in &stmts {
        months_map.insert(
            s.month_utc.clone(),
            json!({
                "label": month_label(&s.month_utc),
                "open": (s.open_micro as f64) / 1_000_000.0,
                "added": (s.added_micro as f64) / 1_000_000.0,
                "removed": (s.outflow_micro as f64) / 1_000_000.0,
                "gross": (s.gross_pnl_micro as f64) / 1_000_000.0,
                "fees": (s.fees_micro as f64) / 1_000_000.0,
                "close": (s.close_micro as f64) / 1_000_000.0,
                "pnl": (s.net_pnl_micro as f64) / 1_000_000.0,
                "trades": s.trades_count
            }),
        );
    }

    let equity_micro = st.net_capital_micro.saturating_add(st.trading_profit_micro);
    let cash_usd = (st.cash_micro as f64) / 1_000_000.0;

    let coins_json: Vec<Value> = APPROVED_COINS
        .iter()
        .filter_map(|sym| st.quotes.get(*sym))
        .map(|q| {
            let p = (q.price_micro as f64) / 1_000_000.0;
            json!({
                "sym": q.sym,
                "name": q.name,
                "price": p,
                "chgPct": q.chg_pct,
                "signal": q.signal,
                "floor": format_micro_usd((q.floor_usd * 1_000_000.0) as i64),
                "target": format_micro_usd((q.target_usd * 1_000_000.0) as i64),
                "series": q.series
            })
        })
        .collect();

    let (headline, chips) = if !st.seed_dummy_qa && !api_key_connected && equity_micro == 0 {
        (
            "Connect your Binance API key in Account to sync Spot balances and run initial calibration."
                .to_string(),
            vec![
                "1x Halal Spot only".to_string(),
                "Withdrawals disabled".to_string(),
                "Paused by default".to_string(),
            ],
        )
    } else if let Some(btc) = st.quotes.get("BTC") {
        let driver = compose_driver_headline(&DriverSnapshot {
            symbol: "BTCUSDT".to_string(),
            action: if st.aras.autonomy_paused {
                "abstain".to_string()
            } else if st.holdings.iter().any(|h| h.sym == "BTC" && h.qty > 0.0) {
                "hold".to_string()
            } else {
                "abstain".to_string()
            },
            reserve_pct: (st.aras.caps.reserve_target * 100.0).round() as u32,
            coin_cap_pct: (st.aras.caps.per_coin_cap * 100.0).round() as u32,
            trend_strength: (btc.chg_pct / 5.0).clamp(-1.0, 1.0),
            volatility_stress: st.aras.caps.inputs.vol_stress,
            flow_pressure: (btc.chg_pct / 4.0).clamp(-1.0, 1.0),
            news_polarity: st
                .news
                .recent_coin_polarity("BTC", now_unix_ms().max(0) as u64, 86_400_000),
            protective_floor_usd: btc.floor_usd,
            target_price_usd: btc.target_usd,
        });
        (driver.headline, driver.chips)
    } else {
        (
            "Fetching live Halal Spot market quotes from Binance.".to_string(),
            vec![
                format!(
                    "{}% cash reserve",
                    (st.aras.caps.reserve_target * 100.0).round() as u32
                ),
                "1x Spot protection".to_string(),
            ],
        )
    };

    let zakat_nisab = if st.workspace["zakatNisab"] == "gold" {
        NisabStandard::Gold85g
    } else {
        NisabStandard::Silver595g
    };
    let zakat_basis = if st.workspace["zakatBasis"] == "solar" {
        ZakatBasis::Solar
    } else {
        ZakatBasis::Lunar
    };
    let zakat_rep = compute_zakat_report(
        st.venue,
        "1448 AH",
        zakat_nisab,
        zakat_basis,
        equity_micro,
        st.purification_due_micro,
        st.elapsed_lunar_days,
        SILVER_595G_DEFAULT_MICRO,
        GOLD_85G_DEFAULT_MICRO,
    );

    let rot = ["BTC", "LINK", "SOL", "PAXG"];
    let tsym = rot[(st.tick_seq as usize) % rot.len()];
    let ticker_label = if let Some(q) = st.quotes.get(tsym).or_else(|| st.quotes.get("BTC")) {
        let px = (q.price_micro as f64) / 1_000_000.0;
        let prefix = match st.venue {
            VenueMode::Live => "Live",
            VenueMode::Testnet => {
                if st.seed_dummy_qa {
                    "Live"
                } else {
                    "Testnet"
                }
            }
        };
        format!("{prefix} · {} ${px:.2}", q.sym)
    } else {
        match st.venue {
            VenueMode::Live => "Live · Connecting feed".to_string(),
            VenueMode::Testnet => "Testnet · Connecting feed".to_string(),
        }
    };

    let mut ws_out = st.workspace.clone();
    if let Some(obj) = ws_out.as_object_mut() {
        obj.insert("paused".to_string(), Value::Bool(st.aras.autonomy_paused));
    }

    let events = derive_activity_events(st);

    json!({
        "era": st.era,
        "venue": venue_str(st.venue),
        "tickSeq": st.tick_seq,
        "tickerLabel": ticker_label,
        "apiKeyConnected": api_key_connected,
        "hasTestnetKey": vault_summary.has_testnet_key,
        "hasLiveKey": vault_summary.has_live_key,
        "maskedKeyHint": masked_key_hint,
        "testnetMaskedHint": vault_summary.testnet_masked_hint,
        "liveMaskedHint": vault_summary.live_masked_hint,
        "telegramConnected": vault_summary.telegram_connected,
        "telegramChatHint": vault_summary.telegram_chat_hint,
        "calibration": st.calibration,
        "engine": build_engine_json(st, api_key_connected),
        "portfolio": {
            "equityMicro": equity_micro,
            "equityUsd": (equity_micro as f64) / 1_000_000.0,
            "netCapitalMicro": st.net_capital_micro,
            "netCapitalUsd": (st.net_capital_micro as f64) / 1_000_000.0,
            "tradingProfitMicro": st.trading_profit_micro,
            "tradingProfitUsd": (st.trading_profit_micro as f64) / 1_000_000.0,
            "cashMicro": st.cash_micro,
            "cashUsd": cash_usd,
            "driftMicro": 0,
            "driftUsd": 0.0,
            "holdings": st.holdings
        },
        "activity": {
            "headline": headline,
            "chips": chips,
            "events": events
        },
        "flows": {
            "hasQuarantined": quarantined.is_some(),
            "quarantinedFlowId": quarantined.map(|f| f.flow_id.clone()),
            "extraDepositUsd": (st.extra_dep_micro as f64) / 1_000_000.0,
            "lastLabel": clean_ui_text(&st.last_flow_label),
            "items": flow_items
        },
        "coins": coins_json,
        "months": months_map,
        "zakat": zakat_rep,
        "learning": {
            "atoms": st.aras.flow.atlas.atoms.len(),
            "outcomesMatured": st.aras.outcomes_matured,
            "microSignals": st.news.micro_signal_count,
            "mesoEdges": st.news.meso_edge_count,
            "macroUpdates": st.news.macro_updates
        },
        "workspace": ws_out,
        "outboundIp": st.outbound_ip,
        "v1Migrated": st.v1_migrated,
        "update": update_val
    })
}

fn snapshot_and_broadcast(state: &SharedState) -> Value {
    let vault_summary = state
        .vault
        .lock()
        .ok()
        .and_then(|v| v.summary().ok())
        .unwrap_or_default();
    let update_val = state
        .update_store
        .lock()
        .ok()
        .map(|u| status_json_value(&get_update_status(&u)))
        .unwrap_or_else(|| json!({ "ok": false }));
    let snap = {
        let st = state.inner.lock().unwrap_or_else(|e| e.into_inner());
        build_snapshot_json(&st, &vault_summary, update_val)
    };
    let _ = state.tx.send(snap.to_string());
    snap
}

fn persist_inner(st: &mut AppInner) {
    if let Some(obj) = st.workspace.as_object_mut() {
        obj.insert("paused".to_string(), Value::Bool(st.aras.autonomy_paused));
    }
    let _ = st.store.drain_aras_outbox(&st.era, &st.aras, &mut st.cursor);
    if let Ok((bytes, crc)) = st.aras.save_slab(&st.slab_path) {
        st.last_slab_bytes = bytes;
        st.last_slab_crc = crc;
    }
    let _ = st.store.set_kv("workspace", &st.workspace);
    let acc = json!({
        "netCapitalMicro": st.net_capital_micro,
        "tradingProfitMicro": st.trading_profit_micro,
        "cashMicro": st.cash_micro,
        "extraDepMicro": st.extra_dep_micro,
        "purificationDueMicro": st.purification_due_micro,
        "elapsedLunarDays": st.elapsed_lunar_days,
        "venue": venue_str(st.venue),
        "lastFlowLabel": st.last_flow_label,
        "ordersExecuted": st.orders_executed,
        "lastCycleMs": st.last_cycle_ms
    });
    let _ = st.store.set_kv("accounting", &acc);
    let _ = st.store.set_kv(&format!("accounting:{}", st.era), &acc);
    let _ = st.store.save_holdings(&st.era, &st.holdings);
    if let Ok(cal_val) = serde_json::to_value(&st.calibration) {
        let _ = st
            .store
            .set_kv(&format!("calibration:{}", st.era), &cal_val);
    }
}

fn load_era_state_into_inner(st: &mut AppInner, era: &str, venue_has_key: bool) {
    if !venue_has_key && !st.v1_migrated && !st.seed_dummy_qa {
        st.net_capital_micro = 0;
        st.trading_profit_micro = 0;
        st.cash_micro = 0;
        st.extra_dep_micro = 0;
        st.purification_due_micro = 0;
        st.elapsed_lunar_days = 0;
        st.last_flow_label.clear();
        st.holdings.clear();
        st.calibration = CalibrationState::uncalibrated();
        st.reconciler = ThreeTierReconciler::new(1);
        return;
    }

    let era_acc = st
        .store
        .get_kv(&format!("accounting:{era}"))
        .ok()
        .flatten()
        .or_else(|| {
            st.store.get_kv("accounting").ok().flatten().filter(|v| {
                v.get("venue")
                    .and_then(Value::as_str)
                    .map(|s| s == era)
                    .unwrap_or(false)
            })
        });

    if let Some(acc) = era_acc {
        st.net_capital_micro = acc
            .get("netCapitalMicro")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        st.trading_profit_micro = acc
            .get("tradingProfitMicro")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        st.cash_micro = acc.get("cashMicro").and_then(Value::as_i64).unwrap_or(0);
        st.extra_dep_micro = acc
            .get("extraDepMicro")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        st.purification_due_micro = acc
            .get("purificationDueMicro")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        st.elapsed_lunar_days = acc
            .get("elapsedLunarDays")
            .and_then(Value::as_u64)
            .unwrap_or(0) as u32;
        st.last_flow_label = acc
            .get("lastFlowLabel")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        st.orders_executed = acc
            .get("ordersExecuted")
            .and_then(Value::as_u64)
            .unwrap_or(st.orders_executed);
        st.last_cycle_ms = acc
            .get("lastCycleMs")
            .and_then(Value::as_i64)
            .unwrap_or(st.last_cycle_ms);
    } else {
        st.net_capital_micro = 0;
        st.trading_profit_micro = 0;
        st.cash_micro = 0;
        st.extra_dep_micro = 0;
        st.purification_due_micro = 0;
        st.elapsed_lunar_days = 0;
        st.last_flow_label.clear();
    }

    if st.elapsed_lunar_days == 0 {
        if let Ok((_, days, _, purif)) = st.store.load_zakat_hawl(era) {
            st.elapsed_lunar_days = days;
            if st.purification_due_micro == 0 {
                st.purification_due_micro = purif;
            }
        }
    }

    st.holdings = st.store.load_holdings(era).unwrap_or_default();
    st.calibration = st
        .store
        .get_kv(&format!("calibration:{era}"))
        .ok()
        .flatten()
        .and_then(|v| serde_json::from_value::<CalibrationState>(v).ok())
        .unwrap_or_else(CalibrationState::uncalibrated);
    st.cursor = st.store.load_sync_cursor(era).unwrap_or_default();
    st.reconciler = ThreeTierReconciler::new(st.net_capital_micro.max(1));
}

fn step_simulation_tick(st: &mut AppInner) {
    if st.aras.autonomy_paused {
        return;
    }
    st.tick_seq = st.tick_seq.saturating_add(1);
    st.last_cycle_ms = now_unix_ms();
    let ts_ms = now_unix_ms().max(1) as u64;
    let t = st.tick_seq as f64;
    for (idx, sym) in APPROVED_COINS.iter().enumerate() {
        if let Some(q) = st.quotes.get_mut(*sym) {
            let phase = (t * 0.43 + (idx as f64) * 1.17).sin();
            let pct_move = phase * 0.00075;
            let prev = (q.price_micro as f64) / 1_000_000.0;
            let next = (prev * (1.0 + pct_move)).max(0.01);
            q.price_micro = (next * 1_000_000.0).round() as i64;
            q.series.push(next);
            if q.series.len() > 20 {
                q.series.remove(0);
            }
            let bar = Bar {
                open_time_ms: ts_ms.saturating_sub(60_000),
                close_time_ms: ts_ms + st.tick_seq,
                open: prev,
                high: prev.max(next) * 1.0008,
                low: prev.min(next) * 0.9992,
                close: next,
                volume: 85.0 + ((idx * 17) as f64) + (t % 20.0),
            };
            st.aras.on_bar(&format!("{sym}USDT"), bar);
        }
    }
    if st.tick_seq % 5 == 0 {
        persist_inner(st);
    }
}

/// Applies live market snapshots to `AppInner` quotes, feeds strictly new closed `15m` bars
/// into `Aras` (preserving passive observation even while paused!), and marks live holdings.
/// Returns any actionable live Spot signal `(pair, action)` emitted on a newly closed bar when unpaused.
fn apply_market_snapshots_to_inner(
    st: &mut AppInner,
    snaps: &[ApprovedCoinMarketSnapshot],
    warmup_only: bool,
    venue_connected: bool,
) -> Vec<(String, String)> {
    // Collect strictly new closed 15m bars across all approved symbols and sort chronologically.
    let mut new_closed_bars: Vec<(String, Bar)> = Vec::new();
    for snap in snaps {
        let last_seen = st.aras.last_bar_ts.get(&snap.pair).copied().unwrap_or(0);
        for b in &snap.closed_bars {
            if b.close_time_ms > last_seen {
                new_closed_bars.push((snap.pair.clone(), b.clone()));
            }
        }
    }
    new_closed_bars.sort_by(|a, b| {
        a.1.close_time_ms
            .cmp(&b.1.close_time_ms)
            .then_with(|| a.0.cmp(&b.0))
    });

    let was_paused = st.aras.autonomy_paused;
    if warmup_only && !was_paused {
        st.aras.autonomy_paused = true;
    }

    let mut latest_actions: BTreeMap<String, String> = BTreeMap::new();
    for (pair, bar) in new_closed_bars {
        let rep = st.aras.on_bar(&pair, bar);
        if !warmup_only && !was_paused && (rep.action == "buy" || rep.action == "sell") {
            latest_actions.insert(pair, rep.action);
        }
    }

    if warmup_only {
        st.aras.autonomy_paused = was_paused;
    }

    for snap in snaps {
        let sig = compute_coin_signal(&st.aras, &snap.sym, snap.change_24h_pct, &snap.bars);
        st.quotes.insert(
            snap.sym.clone(),
            CoinQuote {
                sym: snap.sym.clone(),
                name: snap.name.clone(),
                price_micro: snap.price_micro,
                chg_pct: snap.change_24h_pct,
                signal: sig,
                series: snap.sparkline_20.clone(),
                floor_usd: snap.protective_floor_usd,
                target_usd: snap.target_price_usd,
            },
        );
    }

    // Re-mark existing Spot holdings to live prices so portfolio value tracks the real market.
    if venue_connected && !st.holdings.is_empty() {
        let mut holdings_val_micro = 0_i64;
        for h in &mut st.holdings {
            if let Some(q) = st.quotes.get(&h.sym) {
                h.price_usd = (q.price_micro as f64) / 1_000_000.0;
                h.value_usd = h.qty * h.price_usd;
                h.pnl_usd = h.value_usd - h.cost_basis_usd;
                h.pnl_pct = if h.cost_basis_usd > 1e-9 {
                    (h.pnl_usd / h.cost_basis_usd) * 100.0
                } else {
                    0.0
                };
            }
            holdings_val_micro =
                holdings_val_micro.saturating_add((h.value_usd * 1_000_000.0).round() as i64);
        }
        let total_eq_micro = st.cash_micro.saturating_add(holdings_val_micro);
        for h in &mut st.holdings {
            h.alloc_pct = if total_eq_micro > 0 {
                ((h.value_usd * 1_000_000.0) / (total_eq_micro as f64)) * 100.0
            } else {
                0.0
            };
        }
        if st.net_capital_micro > 0 {
            st.trading_profit_micro = total_eq_micro.saturating_sub(st.net_capital_micro);
        }
    }

    st.tick_seq = st.tick_seq.saturating_add(1);
    if !was_paused && venue_connected {
        st.last_cycle_ms = now_unix_ms();
    }

    latest_actions.into_iter().collect()
}

fn derive_cost_basis_from_fills(fills: &[LedgerFillRow], pair: &str, target_qty: f64) -> Option<f64> {
    let mut sym_fills: Vec<&LedgerFillRow> =
        fills.iter().filter(|f| f.symbol == pair).collect();
    if sym_fills.is_empty() {
        return None;
    }
    sym_fills.sort_by_key(|f| (f.ts_ms, f.fill_id));

    let mut running_qty = 0.0_f64;
    let mut running_cost_usd = 0.0_f64;
    for f in sym_fills {
        let q = (f.qty_micro.max(0) as f64) / 1_000_000.0;
        let gross = (f.gross_micro.max(0) as f64) / 1_000_000.0;
        let fee = (f.fee_micro.max(0) as f64) / 1_000_000.0;
        if f.side.eq_ignore_ascii_case("buy") {
            running_qty += q;
            running_cost_usd += gross + fee;
        } else if running_qty > 1e-12 {
            let frac = (q / running_qty).clamp(0.0, 1.0);
            running_qty = (running_qty - q).max(0.0);
            running_cost_usd = (running_cost_usd * (1.0 - frac)).max(0.0);
            if running_qty < 1e-9 {
                running_qty = 0.0;
                running_cost_usd = 0.0;
            }
        }
    }

    if running_qty > 1e-9 && (running_qty - target_qty).abs() <= target_qty.max(1e-6) * 0.05 {
        Some(running_cost_usd * (target_qty / running_qty))
    } else {
        None
    }
}

/// Runs full Initial Calibration (120 x `15m` historical bars per approved Halal coin) +
/// live Spot `/api/v3/account` balance & `/api/v3/myTrades` reconciliation without holding
/// any `Mutex` across network I/O.
async fn run_calibration_and_sync(
    state: &SharedState,
    venue: VenueMode,
    preverified_account: Option<VerifiedSpotAccount>,
) -> Result<CalibrationState, String> {
    let _cal_guard = state.calib_gate.lock().await;

    let creds = {
        let v = state
            .vault
            .lock()
            .map_err(|_| "Credential vault lock unavailable.".to_string())?;
        v.load_binance_for_venue(venue)
            .map_err(|e| clean_ui_text(&e.to_string()))?
            .ok_or_else(|| "Connect a Binance API key before running calibration.".to_string())?
    };

    let era = era_for_venue(venue, state.seed_dummy_qa);
    let prev_cursors: BTreeMap<String, u64> = {
        let mut st = state.inner.lock().unwrap_or_else(|e| e.into_inner());
        if st.venue == venue {
            st.calibration.status = "calibrating".to_string();
            st.calibration.summary =
                "Syncing live Spot balances and calibrating on 15m market history.".to_string();
        }
        st.store
            .get_kv(&format!("trade_cursors:{era}"))
            .ok()
            .flatten()
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default()
    };
    let _ = snapshot_and_broadcast(state);

    // Execute all network I/O concurrently with ZERO std Mutex locks held!
    let acc_fut = async {
        match preverified_account {
            Some(acc) => Ok(acc),
            None => verify_and_fetch_account(venue, creds.api_key(), creds.api_secret()).await,
        }
    };
    let mkt_fut = fetch_approved_market_snapshots(venue, 120);
    let trd_fut = fetch_all_approved_recent_trades(
        venue,
        creds.api_key(),
        creds.api_secret(),
        &prev_cursors,
        50,
    );

    let (acc_res, mkt_res, trd_res) = tokio::join!(acc_fut, mkt_fut, trd_fut);

    let verified_acc = match acc_res {
        Ok(a) => a,
        Err(e) => {
            let msg = friendly_adapter_error(&e);
            if let Ok(mut st) = state.inner.lock() {
                if st.venue == venue && st.calibration.status == "calibrating" {
                    st.calibration.status = "uncalibrated".to_string();
                    st.calibration.summary = msg.clone();
                }
            }
            let _ = snapshot_and_broadcast(state);
            return Err(msg);
        }
    };

    let market_snaps = mkt_res.unwrap_or_default();
    let (new_fills, next_cursors): (Vec<ExchangeTradeFill>, BTreeMap<String, u64>) =
        trd_res.unwrap_or_else(|_| (Vec::new(), prev_cursors));

    // Commit reconciled balances, fills, statement, and calibrated Aras state under short local lock.
    let cal_out = {
        let mut st = state.inner.lock().unwrap_or_else(|e| e.into_inner());
        let now_ms = now_unix_ms();

        if !market_snaps.is_empty() {
            let _ = apply_market_snapshots_to_inner(&mut st, &market_snaps, true, true);
        }

        // Persist incremental exchange fills (strictly `id > last_trade_id` already enforced).
        for tf in &new_fills {
            let fee_usd_micro = if tf.commission_asset.eq_ignore_ascii_case("USDT")
                || tf.commission_asset.eq_ignore_ascii_case("USDC")
                || tf.commission_asset.eq_ignore_ascii_case("FDUSD")
            {
                tf.commission_micro
            } else {
                let base = tf.symbol.strip_suffix("USDT").unwrap_or(&tf.symbol);
                let px = st
                    .quotes
                    .get(base)
                    .map(|q| (q.price_micro as f64) / 1_000_000.0)
                    .unwrap_or((tf.price_micro as f64) / 1_000_000.0);
                (((tf.commission_micro as f64) / 1_000_000.0) * px * 1_000_000.0).round() as i64
            };
            let _ = st.store.insert_fill(
                &era,
                &LedgerFillRow {
                    era: era.clone(),
                    fill_id: tf.id,
                    ts_ms: tf.ts_ms as i64,
                    symbol: tf.symbol.clone(),
                    side: if tf.is_buyer {
                        "BUY".to_string()
                    } else {
                        "SELL".to_string()
                    },
                    qty_micro: tf.qty_micro,
                    price_micro: tf.price_micro,
                    gross_micro: tf.quote_qty_micro,
                    fee_micro: fee_usd_micro,
                    realized_pnl_micro: 0,
                    reason: "Synced exchange Spot fill".to_string(),
                    client_order_id: None,
                },
            );
        }
        if let Ok(cur_val) = serde_json::to_value(&next_cursors) {
            let _ = st.store.set_kv(&format!("trade_cursors:{era}"), &cur_val);
        }

        let stored_fills = st.store.list_fills(&era, 500).unwrap_or_default();
        let mut baseline_costs: BTreeMap<String, f64> = st
            .store
            .get_kv(&format!("holding_baseline_px:{era}"))
            .ok()
            .flatten()
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();

        let cash_micro = verified_acc.usdt_total_micro.max(0);
        let mut holdings: Vec<PortfolioHoldingRow> = Vec::new();
        let mut holdings_val_micro = 0_i64;

        // Include ONLY the 9 approved Halal Spot assets in holdings (filtering out Testnet faucet BNB/etc.).
        for bal in &verified_acc.balances {
            if bal.asset == "USDT" || !is_approved_halal_pair(&bal.asset) || bal.total <= 0.0 {
                continue;
            }
            let px_usd = st
                .quotes
                .get(&bal.asset)
                .map(|q| (q.price_micro as f64) / 1_000_000.0)
                .unwrap_or(0.0);
            let val_usd = bal.total * px_usd;
            // Skip dust worth less than 1 cent if price is known.
            if px_usd > 0.0 && val_usd < 0.01 {
                continue;
            }
            let pair = format!("{}USDT", bal.asset);
            let cost_basis_usd = if let Some(cb) =
                derive_cost_basis_from_fills(&stored_fills, &pair, bal.total)
            {
                cb
            } else if px_usd > 0.0 {
                let entry_px = *baseline_costs.entry(bal.asset.clone()).or_insert(px_usd);
                bal.total * entry_px
            } else {
                0.0
            };
            let pnl_usd = val_usd - cost_basis_usd;
            let pnl_pct = if cost_basis_usd > 1e-9 {
                (pnl_usd / cost_basis_usd) * 100.0
            } else {
                0.0
            };
            holdings_val_micro =
                holdings_val_micro.saturating_add((val_usd * 1_000_000.0).round() as i64);
            holdings.push(PortfolioHoldingRow {
                sym: bal.asset.clone(),
                qty: bal.total,
                price_usd: px_usd,
                value_usd: val_usd,
                cost_basis_usd,
                pnl_usd,
                pnl_pct,
                alloc_pct: 0.0,
            });
        }

        // Clean baseline entry prices for any coin no longer held.
        baseline_costs.retain(|sym, _| holdings.iter().any(|h| &h.sym == sym));
        if let Ok(bv) = serde_json::to_value(&baseline_costs) {
            let _ = st.store.set_kv(&format!("holding_baseline_px:{era}"), &bv);
        }

        holdings.sort_by(|a, b| {
            b.value_usd
                .partial_cmp(&a.value_usd)
                .unwrap_or(std::cmp::Ordering::Equal)
        });

        let total_equity_micro = cash_micro.saturating_add(holdings_val_micro);
        for h in &mut holdings {
            h.alloc_pct = if total_equity_micro > 0 {
                ((h.value_usd * 1_000_000.0) / (total_equity_micro as f64)) * 100.0
            } else {
                0.0
            };
        }

        let total_bars: usize = st.aras.bars.values().map(Vec::len).sum();
        let reserve_pct = (st.aras.caps.reserve_target * 100.0).round() as u32;
        let per_coin_cap_pct = (st.aras.caps.per_coin_cap * 100.0).round() as u32;
        let coins_ready = st.quotes.len().max(market_snaps.len());
        let cal = CalibrationState {
            status: "ready".to_string(),
            last_calibrated_ms: now_ms,
            bars_processed: total_bars,
            reserve_pct,
            per_coin_cap_pct,
            summary: format!(
                "Calibrated on {total_bars} recent 15m bars across {coins_ready} Halal Spot coins. Target cash reserve {reserve_pct}% with {per_coin_cap_pct}% single-coin cap."
            ),
        };

        // Reconcile era capital & profit without treating initial wallet funds as fake profit.
        let prev_era_acc = st.store.get_kv(&format!("accounting:{era}")).ok().flatten();
        let existing_net_cap = prev_era_acc
            .as_ref()
            .and_then(|v| v.get("netCapitalMicro").and_then(Value::as_i64))
            .unwrap_or(0);
        let (net_cap_micro, profit_micro) = if existing_net_cap > 0 {
            (
                existing_net_cap,
                total_equity_micro.saturating_sub(existing_net_cap),
            )
        } else {
            (total_equity_micro, 0)
        };

        // Upsert current UTC month statement row for this era.
        let month_utc = current_utc_month_key(now_ms);
        let total_fees_micro: i64 = stored_fills
            .iter()
            .filter(|f| current_utc_month_key(f.ts_ms) == month_utc)
            .fold(0_i64, |acc, f| acc.saturating_sub(f.fee_micro.abs()));
        let month_trades_count = stored_fills
            .iter()
            .filter(|f| current_utc_month_key(f.ts_ms) == month_utc)
            .count() as i64;

        let stmt_row = match st.store.get_monthly_statement(&era, &month_utc) {
            Ok(Some(mut existing)) => {
                existing.close_micro = total_equity_micro;
                existing.fees_micro = total_fees_micro.min(existing.fees_micro);
                existing.trades_count = existing.trades_count.max(month_trades_count);
                existing.net_pnl_micro = existing
                    .close_micro
                    .saturating_sub(existing.open_micro)
                    .saturating_sub(existing.added_micro)
                    .saturating_sub(existing.outflow_micro);
                existing.gross_pnl_micro =
                    existing.net_pnl_micro.saturating_sub(existing.fees_micro);
                existing.drift_micro = 0;
                existing
            }
            _ => MonthlyStatementRow {
                era: era.clone(),
                month_utc: month_utc.clone(),
                open_micro: net_cap_micro,
                added_micro: 0,
                outflow_micro: 0,
                gross_pnl_micro: profit_micro.saturating_sub(total_fees_micro),
                fees_micro: total_fees_micro,
                net_pnl_micro: profit_micro,
                close_micro: total_equity_micro,
                drift_micro: 0,
                trades_count: month_trades_count,
            },
        };
        if total_equity_micro > 0 || month_trades_count > 0 {
            let _ = st.store.upsert_monthly_statement(&stmt_row);
        }

        let btc_mark = st
            .quotes
            .get("BTC")
            .map(|q| q.price_micro)
            .unwrap_or(0);
        let cap_denom = net_cap_micro.max(1);
        let nav_nano =
            ((total_equity_micro.max(0) as i128) * 1_000_000_000_i128 / (cap_denom as i128)) as i64;
        let _ = st.store.upsert_equity_point(&EquityPointRow {
            era: era.clone(),
            ts_ms: now_ms,
            equity_micro: total_equity_micro,
            cash_micro,
            net_capital_micro: net_cap_micro,
            twr_units_micro: cap_denom,
            twr_nav_nano: nav_nano.max(1),
            btc_mark_micro: btc_mark,
        });

        if st.venue == venue {
            st.era = era.clone();
            st.cash_micro = cash_micro;
            st.holdings = holdings;
            st.net_capital_micro = net_cap_micro;
            st.trading_profit_micro = profit_micro;
            st.reconciler = ThreeTierReconciler::new(net_cap_micro.max(1));
            st.calibration = cal.clone();
            if let Some(first_sym) = st.holdings.first().map(|h| h.sym.clone()) {
                if let Some(obj) = st.workspace.as_object_mut() {
                    obj.insert("activeHolding".to_string(), Value::String(first_sym));
                    obj.insert("stmtMonth".to_string(), Value::String(month_utc));
                }
            }
            let holdings_count = st.holdings.len();
            push_activity_event(
                &mut st,
                "sync",
                "Spot calibration and balance sync ready",
                &format!(
                    "Processed {total_bars} historical 15m bars and reconciled {holdings_count} Spot holdings."
                ),
            );
            persist_inner(&mut st);
        } else {
            let _ = st.store.save_holdings(&era, &holdings);
            if let Ok(cal_val) = serde_json::to_value(&cal) {
                let _ = st.store.set_kv(&format!("calibration:{era}"), &cal_val);
            }
            let _ = st.store.set_kv(
                &format!("accounting:{era}"),
                &json!({
                    "netCapitalMicro": net_cap_micro,
                    "tradingProfitMicro": profit_micro,
                    "cashMicro": cash_micro,
                    "extraDepMicro": 0,
                    "purificationDueMicro": 0,
                    "elapsedLunarDays": 0,
                    "venue": venue_str(venue),
                    "lastFlowLabel": ""
                }),
            );
        }

        cal
    };

    let _ = snapshot_and_broadcast(state);
    Ok(cal_out)
}

/// Runs one live market poll (and, ONLY when `!paused` and connected, evaluates calibrated
/// 1x Halal Spot order actions on newly closed 15m bars).
async fn poll_live_market_and_evaluate(state: &SharedState) {
    let (venue, paused, live_armed) = {
        let st = state.inner.lock().unwrap_or_else(|e| e.into_inner());
        (
            st.venue,
            st.aras.autonomy_paused,
            st.live_confirmed_session,
        )
    };
    let creds_opt = state
        .vault
        .lock()
        .ok()
        .and_then(|v| v.load_binance_for_venue(venue).ok().flatten());
    let venue_connected = creds_opt.is_some();

    let Ok(snaps) = fetch_approved_market_snapshots(venue, 30).await else {
        return;
    };

    let (actions, cash_micro, equity_micro, reserve_target, per_coin_cap, current_holdings, era) = {
        let mut st = state.inner.lock().unwrap_or_else(|e| e.into_inner());
        if st.venue != venue {
            return;
        }
        let acts = apply_market_snapshots_to_inner(&mut st, &snaps, false, venue_connected);
        let eq = st.net_capital_micro.saturating_add(st.trading_profit_micro);
        if st.tick_seq % 3 == 0 {
            persist_inner(&mut st);
        }
        (
            acts,
            st.cash_micro,
            eq,
            st.aras.caps.reserve_target,
            st.aras.caps.per_coin_cap,
            st.holdings.clone(),
            st.era.clone(),
        )
    };

    // Strictly zero orders when paused or without verified credentials (or unconfirmed Live).
    if !paused && venue_connected && (venue == VenueMode::Testnet || live_armed) && !actions.is_empty()
    {
        if let Some(creds) = creds_opt {
            for (pair, act) in actions {
                let base_sym = pair.strip_suffix("USDT").unwrap_or(&pair);
                if act == "buy" {
                    if current_holdings.iter().any(|h| h.sym == base_sym && h.qty > 0.0) {
                        continue;
                    }
                    let min_reserve_micro =
                        ((equity_micro.max(0) as f64) * reserve_target.clamp(0.10, 0.90)).round()
                            as i64;
                    let deployable_micro = cash_micro.saturating_sub(min_reserve_micro);
                    let max_coin_micro =
                        ((equity_micro.max(0) as f64) * per_coin_cap.clamp(0.05, 0.35)).round()
                            as i64;
                    let order_micro = deployable_micro.min(max_coin_micro);
                    let quote_usd = (order_micro as f64) / 1_000_000.0;
                    if quote_usd < 12.0 {
                        continue;
                    }
                    let req = SpotMarketOrderRequest {
                        symbol: pair.clone(),
                        side: "BUY".to_string(),
                        quote_order_qty_usd: Some(quote_usd),
                        base_qty: None,
                        client_order_id: generate_client_order_id(),
                    };
                    if let Ok(SpotMarketOrderOutcome::Executed(rec)) =
                        submit_spot_market_order_idempotent(
                            venue,
                            creds.api_key(),
                            creds.api_secret(),
                            &req,
                        )
                        .await
                    {
                        record_executed_order(state, &era, &rec.symbol, "BUY", rec.executed_qty, rec.cumulative_quote_qty, rec.avg_fill_price, rec.fee_usd, &rec.client_order_id);
                        let _ = run_calibration_and_sync(state, venue, None).await;
                    }
                } else if act == "sell" {
                    let Some(held) = current_holdings.iter().find(|h| h.sym == base_sym && h.qty > 0.0) else {
                        continue;
                    };
                    if held.value_usd < 12.0 {
                        continue;
                    }
                    let req = SpotMarketOrderRequest {
                        symbol: pair.clone(),
                        side: "SELL".to_string(),
                        quote_order_qty_usd: None,
                        base_qty: Some(held.qty),
                        client_order_id: generate_client_order_id(),
                    };
                    if let Ok(SpotMarketOrderOutcome::Executed(rec)) =
                        submit_spot_market_order_idempotent(
                            venue,
                            creds.api_key(),
                            creds.api_secret(),
                            &req,
                        )
                        .await
                    {
                        record_executed_order(state, &era, &rec.symbol, "SELL", rec.executed_qty, rec.cumulative_quote_qty, rec.avg_fill_price, rec.fee_usd, &rec.client_order_id);
                        let _ = run_calibration_and_sync(state, venue, None).await;
                    }
                }
            }
        }
    }

    let _ = snapshot_and_broadcast(state);
}

#[allow(clippy::too_many_arguments)]
fn record_executed_order(
    state: &SharedState,
    era: &str,
    symbol: &str,
    side: &str,
    executed_qty: f64,
    quote_qty: f64,
    avg_px: f64,
    fee_usd: f64,
    client_order_id: &str,
) {
    let mut st = state.inner.lock().unwrap_or_else(|e| e.into_inner());
    let now_ms = now_unix_ms();
    st.orders_executed = st.orders_executed.saturating_add(1);
    let fill_id = (now_ms.max(1) as u64)
        .saturating_mul(100)
        .saturating_add(st.orders_executed % 100);
    let _ = st.store.insert_fill(
        era,
        &LedgerFillRow {
            era: era.to_string(),
            fill_id,
            ts_ms: now_ms,
            symbol: symbol.to_string(),
            side: side.to_string(),
            qty_micro: (executed_qty * 1_000_000.0).round() as i64,
            price_micro: (avg_px * 1_000_000.0).round() as i64,
            gross_micro: (quote_qty * 1_000_000.0).round() as i64,
            fee_micro: (fee_usd * 1_000_000.0).round() as i64,
            realized_pnl_micro: 0,
            reason: "Calibrated Halal Spot execution".to_string(),
            client_order_id: Some(client_order_id.to_string()),
        },
    );
    let base = symbol.strip_suffix("USDT").unwrap_or(symbol);
    push_activity_event(
        &mut st,
        "trade",
        &format!("{side} {base} Spot order filled"),
        &format!("Executed {executed_qty:.6} {base} (${quote_qty:.2}) at ${avg_px:.2}."),
    );
    persist_inner(&mut st);
}

fn read_rss_bytes() -> u64 {
    if let Ok(statm) = fs::read_to_string("/proc/self/statm") {
        let mut parts = statm.split_whitespace();
        let _size = parts.next();
        if let Some(res_pages) = parts.next().and_then(|s| s.parse::<u64>().ok()) {
            return res_pages * 4096;
        }
    }
    0
}

async fn get_index() -> Html<&'static str> {
    Html(UI_HTML)
}

async fn get_health(State(state): State<SharedState>) -> Json<Value> {
    let st = state.inner.lock().unwrap_or_else(|e| e.into_inner());
    let db_ok = st.store.health_check().unwrap_or(false);
    Json(json!({
        "ok": db_ok && st.last_slab_bytes < 4 * 1024 * 1024,
        "version": APP_VERSION,
        "era": st.era,
        "slabBytes": st.last_slab_bytes,
        "slabLimitBytes": 4 * 1024 * 1024,
        "slabCrc32c": format!("{:08x}", st.last_slab_crc),
        "sqliteWalOk": db_ok,
        "stateDigest": st.aras.state_digest(),
        "activeAtoms": st.aras.flow.atlas.atoms.len(),
        "tickSeq": st.tick_seq,
        "rssBytes": read_rss_bytes()
    }))
}

async fn get_bootstrap(State(state): State<SharedState>) -> Json<Value> {
    let vault_summary = state
        .vault
        .lock()
        .ok()
        .and_then(|v| v.summary().ok())
        .unwrap_or_default();
    let update_val = state
        .update_store
        .lock()
        .ok()
        .map(|u| status_json_value(&get_update_status(&u)))
        .unwrap_or_else(|| json!({ "ok": false }));
    let snap = {
        let st = state.inner.lock().unwrap_or_else(|e| e.into_inner());
        build_snapshot_json(&st, &vault_summary, update_val)
    };
    Json(snap)
}

async fn get_stream(
    State(state): State<SharedState>,
) -> Sse<impl futures_core::Stream<Item = Result<Event, Infallible>>> {
    let rx = state.tx.subscribe();
    Sse::new(SseBroadcastStream::new(rx)).keep_alive(KeepAlive::default())
}

async fn post_workspace(
    State(state): State<SharedState>,
    Json(payload): Json<Value>,
) -> Json<Value> {
    let venue_connected = {
        let venue = state.inner.lock().unwrap_or_else(|e| e.into_inner()).venue;
        state
            .vault
            .lock()
            .ok()
            .and_then(|v| v.has_binance_for_venue(venue).ok())
            .unwrap_or(false)
    };
    let mut st = state.inner.lock().unwrap_or_else(|e| e.into_inner());
    let current_paused = st.aras.autonomy_paused;
    let mut next_ws = payload;
    let allow_ws_pause_flip = st.seed_dummy_qa;
    if let Some(req_paused) = next_ws.get("paused").and_then(Value::as_bool) {
        if req_paused {
            st.aras
                .set_autonomy_paused(true, now_unix_ms().max(0) as u64);
        } else if allow_ws_pause_flip || (venue_connected && st.venue == VenueMode::Testnet) {
            st.aras
                .set_autonomy_paused(false, now_unix_ms().max(0) as u64);
        } else if let Some(obj) = next_ws.as_object_mut() {
            obj.insert("paused".to_string(), Value::Bool(current_paused));
        }
    } else if let Some(obj) = next_ws.as_object_mut() {
        obj.insert("paused".to_string(), Value::Bool(current_paused));
    }
    st.workspace = next_ws;
    let _ = st.store.set_kv("workspace", &st.workspace);
    Json(json!({ "ok": true, "workspace": st.workspace }))
}

#[derive(Deserialize)]
struct SaveBinanceReq {
    venue: String,
    #[serde(rename = "apiKey")]
    api_key: String,
    #[serde(rename = "apiSecret")]
    api_secret: String,
}

async fn post_save_binance(
    State(state): State<SharedState>,
    Json(req): Json<SaveBinanceReq>,
) -> Response {
    let target_venue = match parse_venue_str(&req.venue) {
        Ok(v) => v,
        Err(msg) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "ok": false, "error": msg })),
            )
                .into_response();
        }
    };

    let verified = match verify_and_fetch_account(target_venue, &req.api_key, &req.api_secret).await
    {
        Ok(acc) => acc,
        Err(err) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "ok": false, "error": friendly_adapter_error(&err) })),
            )
                .into_response();
        }
    };

    let meta = {
        let v = match state.vault.lock() {
            Ok(g) => g,
            Err(_) => {
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(json!({ "ok": false, "error": "Credential vault unavailable." })),
                )
                    .into_response();
            }
        };
        match v.save_binance_for_venue(
            target_venue,
            &req.api_key,
            &req.api_secret,
            verified.spot_only,
            verified.withdrawals_disabled,
            verified.ip_restricted,
        ) {
            Ok(m) => m,
            Err(e) => {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({ "ok": false, "error": clean_ui_text(&e.to_string()) })),
                )
                    .into_response();
            }
        }
    };

    // Switch active venue to `target_venue` (forcing `paused = true` on `Live` or fresh key save).
    {
        let mut st = state.inner.lock().unwrap_or_else(|e| e.into_inner());
        persist_inner(&mut st);
        let prev_venue = st.venue;
        st.venue = target_venue;
        st.era = era_for_venue(target_venue, st.seed_dummy_qa);
        if target_venue == VenueMode::Live || prev_venue != target_venue {
            st.live_confirmed_session = false;
            st.aras
                .set_autonomy_paused(true, now_unix_ms().max(0) as u64);
        }
        let era_copy = st.era.clone();
        load_era_state_into_inner(&mut st, &era_copy, true);
        push_activity_event(
            &mut st,
            "sync",
            &format!(
                "Verified and saved {} API key ({})",
                if target_venue == VenueMode::Live {
                    "Official Live"
                } else {
                    "Spot Testnet"
                },
                meta.masked_hint
            ),
            "Spot-only permissions verified with withdrawals disabled.",
        );
        persist_inner(&mut st);
    }

    let calibration = match run_calibration_and_sync(&state, target_venue, Some(verified)).await {
        Ok(cal) => cal,
        Err(err) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "ok": false, "error": err })),
            )
                .into_response();
        }
    };

    let snap = snapshot_and_broadcast(&state);
    (
        StatusCode::OK,
        Json(json!({
            "ok": true,
            "venue": venue_str(target_venue),
            "maskedKeyHint": meta.masked_hint,
            "calibration": calibration,
            "snapshot": snap
        })),
    )
        .into_response()
}

#[derive(Deserialize)]
struct VenueOnlyReq {
    venue: String,
}

async fn post_disconnect_binance(
    State(state): State<SharedState>,
    Json(req): Json<VenueOnlyReq>,
) -> Response {
    let target_venue = match parse_venue_str(&req.venue) {
        Ok(v) => v,
        Err(msg) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "ok": false, "error": msg })),
            )
                .into_response();
        }
    };

    {
        let v = match state.vault.lock() {
            Ok(g) => g,
            Err(_) => {
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(json!({ "ok": false, "error": "Credential vault unavailable." })),
                )
                    .into_response();
            }
        };
        if let Err(e) = v.delete_binance_for_venue(target_venue) {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "ok": false, "error": clean_ui_text(&e.to_string()) })),
            )
                .into_response();
        }
    }

    {
        let mut st = state.inner.lock().unwrap_or_else(|e| e.into_inner());
        let target_era = era_for_venue(target_venue, st.seed_dummy_qa);
        let _ = st.store.save_holdings(&target_era, &[]);
        let _ = st.store.set_kv(
            &format!("accounting:{target_era}"),
            &json!({
                "netCapitalMicro": 0,
                "tradingProfitMicro": 0,
                "cashMicro": 0,
                "extraDepMicro": 0,
                "purificationDueMicro": 0,
                "elapsedLunarDays": 0,
                "venue": venue_str(target_venue),
                "lastFlowLabel": ""
            }),
        );
        if let Ok(uncal) = serde_json::to_value(CalibrationState::uncalibrated()) {
            let _ = st
                .store
                .set_kv(&format!("calibration:{target_era}"), &uncal);
        }

        if st.venue == target_venue {
            st.live_confirmed_session = false;
            st.aras
                .set_autonomy_paused(true, now_unix_ms().max(0) as u64);
            st.cash_micro = 0;
            st.holdings.clear();
            st.net_capital_micro = 0;
            st.trading_profit_micro = 0;
            st.extra_dep_micro = 0;
            st.purification_due_micro = 0;
            st.elapsed_lunar_days = 0;
            st.calibration = CalibrationState::uncalibrated();
            st.reconciler = ThreeTierReconciler::new(1);
            push_activity_event(
                &mut st,
                "sync",
                "Disconnected Binance API key",
                "Execution paused and runtime Spot balances cleared.",
            );
            persist_inner(&mut st);
        }
    }

    let snap = snapshot_and_broadcast(&state);
    (StatusCode::OK, Json(json!({ "ok": true, "snapshot": snap }))).into_response()
}

async fn post_switch_venue(
    State(state): State<SharedState>,
    Json(req): Json<VenueOnlyReq>,
) -> Response {
    let target_venue = match parse_venue_str(&req.venue) {
        Ok(v) => v,
        Err(msg) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "ok": false, "error": msg })),
            )
                .into_response();
        }
    };

    let target_has_key = state
        .vault
        .lock()
        .ok()
        .and_then(|v| v.has_binance_for_venue(target_venue).ok())
        .unwrap_or(false);

    {
        let mut st = state.inner.lock().unwrap_or_else(|e| e.into_inner());
        persist_inner(&mut st);
        st.venue = target_venue;
        st.era = era_for_venue(target_venue, st.seed_dummy_qa);
        if target_venue == VenueMode::Live || !target_has_key {
            st.live_confirmed_session = false;
            st.aras
                .set_autonomy_paused(true, now_unix_ms().max(0) as u64);
        }
        if !st.seed_dummy_qa {
            if target_has_key {
                let era_copy = st.era.clone();
                load_era_state_into_inner(&mut st, &era_copy, true);
            } else {
                st.cash_micro = 0;
                st.holdings.clear();
                st.net_capital_micro = 0;
                st.trading_profit_micro = 0;
                st.extra_dep_micro = 0;
                st.purification_due_micro = 0;
                st.elapsed_lunar_days = 0;
                st.calibration = CalibrationState::uncalibrated();
                st.reconciler = ThreeTierReconciler::new(1);
            }
        }
        push_activity_event(
            &mut st,
            "sync",
            &format!(
                "Switched venue to {}",
                if target_venue == VenueMode::Live {
                    "Official Live"
                } else {
                    "Spot Testnet"
                }
            ),
            if target_has_key {
                "Saved API key detected. Refreshing live Spot balances and calibration."
            } else {
                "No API key saved for this venue yet. Execution is paused."
            },
        );
        persist_inner(&mut st);
    }

    if target_has_key && !state.seed_dummy_qa {
        let _ = run_calibration_and_sync(&state, target_venue, None).await;
    } else if !state.seed_dummy_qa {
        // Refresh public quotes for the selected venue in background without blocking venue switch.
        let bg = state.clone();
        tokio::spawn(async move {
            poll_live_market_and_evaluate(&bg).await;
        });
    }

    let snap = snapshot_and_broadcast(&state);
    (
        StatusCode::OK,
        Json(json!({
            "ok": true,
            "venue": venue_str(target_venue),
            "apiKeyConnected": target_has_key,
            "snapshot": snap
        })),
    )
        .into_response()
}

async fn post_calibrate(
    State(state): State<SharedState>,
    _body: Option<Json<Value>>,
) -> Response {
    let venue = state.inner.lock().unwrap_or_else(|e| e.into_inner()).venue;
    let has_key = state
        .vault
        .lock()
        .ok()
        .and_then(|v| v.has_binance_for_venue(venue).ok())
        .unwrap_or(false);
    if !has_key {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({
                "ok": false,
                "error": "Connect and verify a Binance API key before running calibration."
            })),
        )
            .into_response();
    }

    match run_calibration_and_sync(&state, venue, None).await {
        Ok(cal) => {
            let snap = snapshot_and_broadcast(&state);
            (
                StatusCode::OK,
                Json(json!({ "ok": true, "calibration": cal, "snapshot": snap })),
            )
                .into_response()
        }
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": err })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct EngineToggleReq {
    paused: bool,
    #[serde(default, rename = "confirmLive")]
    confirm_live: Option<bool>,
}

async fn post_engine_toggle(
    State(state): State<SharedState>,
    Json(req): Json<EngineToggleReq>,
) -> Response {
    let (venue, seed_dummy) = {
        let st = state.inner.lock().unwrap_or_else(|e| e.into_inner());
        (st.venue, st.seed_dummy_qa)
    };
    let api_key_connected = state
        .vault
        .lock()
        .ok()
        .and_then(|v| v.has_binance_for_venue(venue).ok())
        .unwrap_or(false);

    if !req.paused {
        if !api_key_connected && !seed_dummy {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({
                    "ok": false,
                    "error": "Connect and verify a Binance API key before activating Spot execution."
                })),
            )
                .into_response();
        }
        if venue == VenueMode::Live && req.confirm_live != Some(true) {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({
                    "ok": false,
                    "error": "Explicit confirmation is required before activating live Spot orders."
                })),
            )
                .into_response();
        }
    }

    let engine_json = {
        let mut st = state.inner.lock().unwrap_or_else(|e| e.into_inner());
        let now_ms = now_unix_ms();
        st.aras
            .set_autonomy_paused(req.paused, now_ms.max(0) as u64);
        if req.paused {
            st.live_confirmed_session = false;
            push_activity_event(
                &mut st,
                "watch",
                "Spot execution paused",
                "No orders will be sent. Live prices and passive market observation remain active.",
            );
        } else {
            if st.venue == VenueMode::Live && req.confirm_live == Some(true) {
                st.live_confirmed_session = true;
            }
            st.last_cycle_ms = now_ms;
            let venue_title = if st.venue == VenueMode::Live {
                "Official Live"
            } else {
                "Spot Testnet"
            };
            push_activity_event(
                &mut st,
                "hold",
                &format!("Activated {venue_title} 1x Halal Spot engine"),
                "Calibrated risk caps and protective reserve limits are active.",
            );
        }
        persist_inner(&mut st);
        build_engine_json(&st, api_key_connected)
    };

    let snap = snapshot_and_broadcast(&state);
    if !req.paused && !seed_dummy {
        let bg = state.clone();
        tokio::spawn(async move {
            poll_live_market_and_evaluate(&bg).await;
        });
    }

    (
        StatusCode::OK,
        Json(json!({
            "ok": true,
            "paused": req.paused,
            "engine": engine_json,
            "snapshot": snap
        })),
    )
        .into_response()
}

#[derive(Deserialize)]
struct SaveTelegramReq {
    #[serde(rename = "botToken")]
    bot_token: String,
    #[serde(rename = "chatId")]
    chat_id: String,
}

async fn post_telegram_save(
    State(state): State<SharedState>,
    Json(req): Json<SaveTelegramReq>,
) -> Response {
    let summary = {
        let v = match state.vault.lock() {
            Ok(g) => g,
            Err(_) => {
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(json!({ "ok": false, "error": "Credential vault unavailable." })),
                )
                    .into_response();
            }
        };
        if let Err(e) = v.save_telegram(&req.bot_token, &req.chat_id) {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "ok": false, "error": clean_ui_text(&e.to_string()) })),
            )
                .into_response();
        }
        v.summary().unwrap_or_default()
    };

    {
        let mut st = state.inner.lock().unwrap_or_else(|e| e.into_inner());
        push_activity_event(
            &mut st,
            "sync",
            "Saved encrypted Telegram alert settings",
            &format!("Alert destination chat {}.", summary.telegram_chat_hint),
        );
        persist_inner(&mut st);
    }

    let snap = snapshot_and_broadcast(&state);
    (
        StatusCode::OK,
        Json(json!({
            "ok": true,
            "telegramConnected": summary.telegram_connected,
            "telegramChatHint": summary.telegram_chat_hint,
            "snapshot": snap
        })),
    )
        .into_response()
}

async fn post_telegram_disconnect(
    State(state): State<SharedState>,
    _body: Option<Json<Value>>,
) -> Response {
    if let Ok(v) = state.vault.lock() {
        let _ = v.delete_telegram();
    }
    let snap = snapshot_and_broadcast(&state);
    (
        StatusCode::OK,
        Json(json!({ "ok": true, "telegramConnected": false, "snapshot": snap })),
    )
        .into_response()
}

#[derive(Default, Deserialize)]
struct TelegramTestReq {
    #[serde(default, rename = "botToken")]
    bot_token: Option<String>,
    #[serde(default, rename = "chatId")]
    chat_id: Option<String>,
}

async fn post_telegram_test(
    State(state): State<SharedState>,
    body: Option<Json<TelegramTestReq>>,
) -> Response {
    let req = body.map(|b| b.0).unwrap_or_default();
    let inline_creds = match (req.bot_token, req.chat_id) {
        (Some(t), Some(c)) if !t.trim().is_empty() && !c.trim().is_empty() => Some((t, c)),
        _ => None,
    };

    let creds_opt = if let Some(pair) = inline_creds {
        Some(pair)
    } else {
        state
            .vault
            .lock()
            .ok()
            .and_then(|v| v.load_telegram().ok().flatten())
            .map(|p| (p.bot_token().to_string(), p.chat_id().to_string()))
    };

    let Some((tok, cid)) = creds_opt else {
        if state.seed_dummy_qa {
            return (
                StatusCode::OK,
                Json(json!({ "ok": true, "message": "Test alert sent" })),
            )
                .into_response();
        }
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({
                "ok": false,
                "error": "Save your Telegram Bot Token and Chat ID first before sending a test alert."
            })),
        )
            .into_response();
    };

    match send_telegram_alert(
        &tok,
        &cid,
        "SBTA test alert: your encrypted Telegram notification channel is connected.",
    )
    .await
    {
        Ok(()) => (
            StatusCode::OK,
            Json(json!({ "ok": true, "message": "Test alert sent to Telegram." })),
        )
            .into_response(),
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": friendly_adapter_error(&err) })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct ResolveFlowReq {
    #[serde(rename = "flowId")]
    flow_id: String,
    classification: String,
}

async fn post_resolve_flow(
    State(state): State<SharedState>,
    Json(req): Json<ResolveFlowReq>,
) -> Response {
    let res = {
        let mut st = state.inner.lock().unwrap_or_else(|e| e.into_inner());
        let cls = FlowClassification::from_str(&req.classification);
        let era = st.era.clone();
        match st
            .store
            .resolve_balance_flow(&era, &req.flow_id, cls, now_unix_ms())
        {
            Ok(res) => {
                if !res.already_resolved {
                    st.net_capital_micro =
                        st.net_capital_micro.saturating_add(res.capital_delta_micro);
                    st.reconciler.apply_capital_flow(res.capital_delta_micro);
                    st.last_flow_label = match cls {
                        FlowClassification::ExchangeFee => "Exchange Fee".to_string(),
                        _ => "Personal Transfer".to_string(),
                    };
                    persist_inner(&mut st);
                }
                Ok(res)
            }
            Err(e) => Err(clean_ui_text(&e.to_string())),
        }
    };

    match res {
        Ok(resolution) => {
            let snap = snapshot_and_broadcast(&state);
            (
                StatusCode::OK,
                Json(json!({ "ok": true, "resolution": resolution, "snapshot": snap })),
            )
                .into_response()
        }
        Err(msg) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": msg })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct SimDepositReq {
    #[serde(rename = "amountUsd")]
    amount_usd: f64,
}

async fn post_simulate_deposit(
    State(state): State<SharedState>,
    Json(req): Json<SimDepositReq>,
) -> Json<Value> {
    {
        let mut st = state.inner.lock().unwrap_or_else(|e| e.into_inner());
        let delta_micro = (req.amount_usd.max(0.0) * 1_000_000.0).round() as i64;
        if delta_micro > 0 {
            let now = now_unix_ms();
            st.extra_dep_micro = st.extra_dep_micro.saturating_add(delta_micro);
            st.net_capital_micro = st.net_capital_micro.saturating_add(delta_micro);
            st.cash_micro = st.cash_micro.saturating_add(delta_micro);
            st.reconciler.apply_capital_flow(delta_micro);
            let rec = BalanceFlowRecord {
                flow_id: format!("flw_sim_{now}_{}", st.tick_seq),
                era: st.era.clone(),
                ts_ms: now,
                delta_micro,
                tier: 2,
                status: FlowStatus::Adjusted,
                classification: FlowClassification::MatchedDeposit,
                external_ref: Some(format!("sim_dep_{now}")),
                note: "Matched deposit. Capital updated cleanly; profit isolated.".to_string(),
                resolved_ts_ms: Some(now),
            };
            let _ = st.store.upsert_balance_flow(&rec);
            let target_month = if st.seed_dummy_qa {
                "2026-12".to_string()
            } else {
                current_utc_month_key(now)
            };
            if let Ok(Some(mut m)) = st.store.get_monthly_statement(&st.era, &target_month) {
                m.added_micro = m.added_micro.saturating_add(delta_micro);
                m.close_micro = m.close_micro.saturating_add(delta_micro);
                let _ = st.store.upsert_monthly_statement(&m);
            }
            persist_inner(&mut st);
        }
    }
    let snap = snapshot_and_broadcast(&state);
    Json(json!({ "ok": true, "snapshot": snap }))
}

async fn post_simulate_compliance_flip(State(state): State<SharedState>) -> Json<Value> {
    {
        let mut st = state.inner.lock().unwrap_or_else(|e| e.into_inner());
        let now = now_unix_ms();
        if let Some(p) = purification_from_compliance_flip(&ComplianceFlipEvent {
            ts_ms: now,
            symbol: "EXAMPLE".to_string(),
            from_status: "approved".to_string(),
            to_status: "changed".to_string(),
            realized_gain_micro: 18_500_000,
        }) {
            st.purification_due_micro =
                st.purification_due_micro.saturating_add(p.tainted_gain_micro);
            let _ = st.store.insert_purification(&st.era, &p);
            persist_inner(&mut st);
        }
    }
    let snap = snapshot_and_broadcast(&state);
    Json(json!({ "ok": true, "snapshot": snap }))
}

async fn get_statement_export(
    State(state): State<SharedState>,
    AxumPath(file): AxumPath<String>,
) -> Response {
    let (month, is_pdf) = if let Some(m) = file.strip_suffix(".pdf") {
        (m, true)
    } else if let Some(m) = file.strip_suffix(".csv") {
        (m, false)
    } else {
        return (StatusCode::BAD_REQUEST, "invalid format").into_response();
    };
    let st = state.inner.lock().unwrap_or_else(|e| e.into_inner());
    let stmt = match st.store.get_monthly_statement(&st.era, month) {
        Ok(Some(s)) => s,
        _ => return (StatusCode::NOT_FOUND, "statement not found").into_response(),
    };
    let flows = st.store.list_balance_flows(&st.era).unwrap_or_default();
    if is_pdf {
        let bytes = render_monthly_statement_pdf(&stmt, &flows);
        (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, "application/pdf"),
                (
                    header::CONTENT_DISPOSITION,
                    "attachment; filename=\"sbta-statement.pdf\"",
                ),
            ],
            bytes,
        )
            .into_response()
    } else {
        let bytes = render_monthly_statement_csv(&stmt, &flows);
        (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, "text/csv; charset=utf-8"),
                (
                    header::CONTENT_DISPOSITION,
                    "attachment; filename=\"sbta-statement.csv\"",
                ),
            ],
            bytes,
        )
            .into_response()
    }
}

#[derive(Deserialize)]
struct ZakatQuery {
    nisab: Option<String>,
    basis: Option<String>,
}

async fn get_zakat_export(
    State(state): State<SharedState>,
    AxumPath(file): AxumPath<String>,
    Query(q): Query<ZakatQuery>,
) -> Response {
    let is_pdf = if file == "export.pdf" {
        true
    } else if file == "export.csv" {
        false
    } else {
        return (StatusCode::BAD_REQUEST, "invalid format").into_response();
    };
    let st = state.inner.lock().unwrap_or_else(|e| e.into_inner());
    let nisab = if q.nisab.as_deref() == Some("gold") {
        NisabStandard::Gold85g
    } else {
        NisabStandard::Silver595g
    };
    let basis = if q.basis.as_deref() == Some("solar") {
        ZakatBasis::Solar
    } else {
        ZakatBasis::Lunar
    };
    let eq = st.net_capital_micro.saturating_add(st.trading_profit_micro);
    let rep = compute_zakat_report(
        st.venue,
        "1448 AH",
        nisab,
        basis,
        eq,
        st.purification_due_micro,
        st.elapsed_lunar_days,
        SILVER_595G_DEFAULT_MICRO,
        GOLD_85G_DEFAULT_MICRO,
    );
    if is_pdf {
        (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, "application/pdf"),
                (
                    header::CONTENT_DISPOSITION,
                    "attachment; filename=\"sbta-zakat-1448ah.pdf\"",
                ),
            ],
            render_zakat_pdf(&rep),
        )
            .into_response()
    } else {
        (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, "text/csv; charset=utf-8"),
                (
                    header::CONTENT_DISPOSITION,
                    "attachment; filename=\"sbta-zakat-1448ah.csv\"",
                ),
            ],
            render_zakat_csv(&rep),
        )
            .into_response()
    }
}

#[derive(Deserialize)]
struct VerifyVenueReq {
    env: Option<String>,
    venue: Option<String>,
}

async fn post_verify_binance(
    State(state): State<SharedState>,
    Json(req): Json<VerifyVenueReq>,
) -> Json<Value> {
    let raw = req
        .venue
        .as_deref()
        .or(req.env.as_deref())
        .unwrap_or("testnet");
    let target_venue = if raw.eq_ignore_ascii_case("live") {
        VenueMode::Live
    } else {
        VenueMode::Testnet
    };
    let has_key = state
        .vault
        .lock()
        .ok()
        .and_then(|v| v.has_binance_for_venue(target_venue).ok())
        .unwrap_or(false);
    {
        let mut st = state.inner.lock().unwrap_or_else(|e| e.into_inner());
        st.venue = target_venue;
        st.era = era_for_venue(target_venue, st.seed_dummy_qa);
        if target_venue == VenueMode::Live || (!has_key && !st.seed_dummy_qa) {
            st.live_confirmed_session = false;
            st.aras
                .set_autonomy_paused(true, now_unix_ms().max(0) as u64);
        }
        persist_inner(&mut st);
    }
    let _ = snapshot_and_broadcast(&state);
    let v_str = venue_str(target_venue);
    let msg = if has_key || state.seed_dummy_qa {
        if target_venue == VenueMode::Live {
            "Connected · Live"
        } else {
            "Connected · Testnet"
        }
    } else if target_venue == VenueMode::Live {
        "Live selected · No API Key"
    } else {
        "Testnet selected · No API Key"
    };
    Json(json!({
        "ok": true,
        "venue": v_str,
        "apiKeyConnected": has_key,
        "message": msg
    }))
}

async fn get_settings_ip(State(state): State<SharedState>) -> Json<Value> {
    let (cur_ip, venue, dummy) = {
        let st = state.inner.lock().unwrap_or_else(|e| e.into_inner());
        (st.outbound_ip.clone(), st.venue, st.seed_dummy_qa)
    };
    let final_ip = if !dummy && (cur_ip == "Detecting..." || cur_ip == "Unavailable") {
        if let Ok(ip) = fetch_outbound_ipv4().await {
            let mut st = state.inner.lock().unwrap_or_else(|e| e.into_inner());
            st.outbound_ip = ip.clone();
            ip
        } else {
            cur_ip
        }
    } else {
        cur_ip
    };
    Json(json!({
        "ip": final_ip,
        "monitoringRequired": venue == VenueMode::Live
    }))
}

#[derive(Deserialize)]
struct BackupExportReq {
    passphrase: String,
}

async fn post_backup_export(
    State(state): State<SharedState>,
    Json(req): Json<BackupExportReq>,
) -> Response {
    let (slab_bytes, db_bytes_res) = {
        let mut st = state.inner.lock().unwrap_or_else(|e| e.into_inner());
        persist_inner(&mut st);
        let sb = fs::read(&st.slab_path).unwrap_or_default();
        let tmp_db = st.data_dir.join("backup_snapshot.tmp.sqlite3");
        let dbr = st.store.snapshot_sqlite_bytes(&tmp_db);
        (sb, dbr)
    };
    let db_bytes = match db_bytes_res {
        Ok(b) => b,
        Err(e) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": clean_ui_text(&e.to_string()) })),
            )
                .into_response()
        }
    };
    let blob_res = create_encrypted_backup(
        &req.passphrase,
        now_unix_ms(),
        &[("aras_core.slab", &slab_bytes), ("sbta_v2.sqlite3", &db_bytes)],
    );
    drop(slab_bytes);
    drop(db_bytes);
    match blob_res {
        Ok(blob) => {
            let size_bytes = blob.len();
            let b64 = B64.encode(&blob);
            drop(blob);
            (
                StatusCode::OK,
                Json(json!({
                    "ok": true,
                    "sizeBytes": size_bytes,
                    "archiveB64": b64
                })),
            )
                .into_response()
        }
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": clean_ui_text(&e.to_string()) })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct BackupRestoreReq {
    passphrase: String,
    #[serde(rename = "archiveB64")]
    archive_b64: String,
}

async fn post_backup_restore(
    State(state): State<SharedState>,
    Json(req): Json<BackupRestoreReq>,
) -> Response {
    let raw = match B64.decode(&req.archive_b64) {
        Ok(b) => b,
        Err(_) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": "invalid backup encoding" })),
            )
                .into_response()
        }
    };
    let (manifest, files) = match restore_encrypted_backup(&req.passphrase, &raw) {
        Ok(res) => res,
        Err(e) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": clean_ui_text(&e.to_string()) })),
            )
                .into_response()
        }
    };
    drop(raw);

    let files_count = manifest.files.len();
    {
        let mut st = state.inner.lock().unwrap_or_else(|e| e.into_inner());
        let mut pending_slab: Option<Vec<u8>> = None;
        let mut pending_db: Option<Vec<u8>> = None;
        for (name, bytes) in files {
            if name == "aras_core.slab" {
                pending_slab = Some(bytes);
            } else if name == "sbta_v2.sqlite3" {
                pending_db = Some(bytes);
            }
        }

        // Shadow-verify both slab and SQLite database BEFORE swapping live state.
        let verified_aras = if let Some(ref slab_bytes) = pending_slab {
            let tmp_slab = st.data_dir.join("restore_verify.slab");
            if fs::write(&tmp_slab, slab_bytes).is_err() {
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(json!({ "error": "unable to stage slab for verification" })),
                )
                    .into_response();
            }
            let res = Aras::load_slab(&tmp_slab);
            let _ = fs::remove_file(&tmp_slab);
            match res {
                Ok(loaded) => Some(loaded),
                Err(e) => {
                    return (
                        StatusCode::BAD_REQUEST,
                        Json(json!({ "error": format!("invalid slab in backup: {e}") })),
                    )
                        .into_response();
                }
            }
        } else {
            None
        };

        if let Some(ref db_bytes) = pending_db {
            let tmp_db = st.data_dir.join("restore_verify.sqlite3");
            if fs::write(&tmp_db, db_bytes).is_err() {
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(json!({ "error": "unable to stage database for verification" })),
                )
                    .into_response();
            }
            let check = SqliteStore::open(&tmp_db).and_then(|s| s.health_check());
            let _ = fs::remove_file(&tmp_db);
            let _ = fs::remove_file(st.data_dir.join("restore_verify.sqlite3-wal"));
            let _ = fs::remove_file(st.data_dir.join("restore_verify.sqlite3-shm"));
            if !matches!(check, Ok(true)) {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({ "error": "invalid database in backup" })),
                )
                    .into_response();
            }
        }

        if let Some(db_bytes) = pending_db {
            let db_path = st.data_dir.join("sbta_v2.sqlite3");
            let swap_path = st.data_dir.join("restore_swap.sqlite3");
            if fs::write(&swap_path, &db_bytes).is_err() {
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(json!({ "error": "unable to write restored database" })),
                )
                    .into_response();
            }
            if let Ok(mem_store) = SqliteStore::open_in_memory() {
                st.store = mem_store;
            }
            if let Ok(mut ustore) = state.update_store.lock() {
                if let Ok(mem_u) = SqliteStore::open_in_memory() {
                    *ustore = mem_u;
                }
            }
            let _ = fs::remove_file(st.data_dir.join("sbta_v2.sqlite3-wal"));
            let _ = fs::remove_file(st.data_dir.join("sbta_v2.sqlite3-shm"));
            if let Err(e) = fs::rename(&swap_path, &db_path) {
                let _ = fs::remove_file(&swap_path);
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(json!({ "error": format!("database swap failed: {e}") })),
                )
                    .into_response();
            }
            match SqliteStore::open(&db_path) {
                Ok(reopened) => {
                    st.store = reopened;
                    if let Ok(reopened_u) = SqliteStore::open(&db_path) {
                        if let Ok(mut ustore) = state.update_store.lock() {
                            let _ = get_update_status(&reopened_u);
                            *ustore = reopened_u;
                        }
                    }
                    st.v1_migrated = has_v1_migrated(&st.store);
                    if let Ok(Some(ws)) = st.store.get_kv("workspace") {
                        st.workspace = ws;
                    }
                    if let Ok(Some(acc)) = st.store.get_kv("accounting") {
                        if let Some(s) = acc.get("venue").and_then(Value::as_str) {
                            st.venue = if s == "live" {
                                VenueMode::Live
                            } else {
                                VenueMode::Testnet
                            };
                        }
                        st.era = era_for_venue(st.venue, st.seed_dummy_qa);
                        if let Some(v) = acc.get("netCapitalMicro").and_then(Value::as_i64) {
                            st.net_capital_micro = v;
                            st.reconciler = ThreeTierReconciler::new(v.max(1));
                        }
                        if let Some(v) = acc.get("tradingProfitMicro").and_then(Value::as_i64) {
                            st.trading_profit_micro = v;
                        }
                        if let Some(v) = acc.get("cashMicro").and_then(Value::as_i64) {
                            st.cash_micro = v;
                        }
                        if let Some(v) = acc.get("extraDepMicro").and_then(Value::as_i64) {
                            st.extra_dep_micro = v;
                        }
                        if let Some(v) = acc.get("purificationDueMicro").and_then(Value::as_i64) {
                            st.purification_due_micro = v;
                        }
                        if let Some(s) = acc.get("lastFlowLabel").and_then(Value::as_str) {
                            st.last_flow_label = s.to_string();
                        }
                    }
                    if let Ok(c) = st.store.load_sync_cursor(&st.era) {
                        st.cursor = c;
                    }
                    if let Ok(h) = st.store.load_holdings(&st.era) {
                        if !h.is_empty() || !st.seed_dummy_qa {
                            st.holdings = h;
                        }
                    }
                }
                Err(e) => {
                    return (
                        StatusCode::INTERNAL_SERVER_ERROR,
                        Json(json!({ "error": format!("reopen restored database failed: {e}") })),
                    )
                        .into_response();
                }
            }
        }

        if let Some(loaded) = verified_aras {
            st.aras = loaded.state;
            if st.venue == VenueMode::Live {
                st.live_confirmed_session = false;
                st.aras
                    .set_autonomy_paused(true, now_unix_ms().max(0) as u64);
            }
            st.last_slab_bytes = loaded.used_state_bytes;
            st.last_slab_crc = loaded.crc32c;
            let _ = st.aras.save_slab(&st.slab_path);
        }
    }

    let snap = snapshot_and_broadcast(&state);
    (
        StatusCode::OK,
        Json(json!({ "ok": true, "filesRestored": files_count, "snapshot": snap })),
    )
        .into_response()
}

async fn get_update_status_api(State(state): State<SharedState>) -> Json<Value> {
    let view = match state.update_store.lock() {
        Ok(store) => get_update_status(&store),
        Err(_) => {
            return Json(json!({ "ok": false, "lastError": "Update store unavailable." }));
        }
    };
    Json(status_json_value(&view))
}

async fn post_update_check_api(State(state): State<SharedState>) -> Json<Value> {
    let view = check_release_manifest(
        Arc::clone(&state.update_store),
        state.allow_local_update_test,
    )
    .await;
    let _ = snapshot_and_broadcast(&state);
    Json(status_json_value(&view))
}

async fn post_update_download_api(State(state): State<SharedState>) -> Response {
    match start_update_download(
        state.data_dir.clone(),
        Arc::clone(&state.update_store),
        state.allow_local_update_test,
    ) {
        Ok(view) => (StatusCode::OK, Json(status_json_value(&view))).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": e })),
        )
            .into_response(),
    }
}

#[derive(Default, Deserialize)]
struct InstallUpdateReq {
    #[serde(default, rename = "noRelaunch")]
    no_relaunch: bool,
    #[serde(default, rename = "overrideTargetExe")]
    override_target_exe: Option<String>,
}

async fn post_update_install_api(
    State(state): State<SharedState>,
    body: Option<Json<InstallUpdateReq>>,
) -> Response {
    let req = body.map(|b| b.0).unwrap_or_default();
    let allow_override = state.allow_local_update_test;
    let override_path = if allow_override {
        req.override_target_exe
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
    } else {
        None
    };

    let res = {
        let store = match state.update_store.lock() {
            Ok(g) => g,
            Err(_) => {
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(json!({ "ok": false, "error": "Update store unavailable." })),
                )
                    .into_response();
            }
        };
        let st = state.inner.lock().unwrap_or_else(|e| e.into_inner());
        install_staged_update(
            &state.data_dir,
            &store,
            &st.aras,
            allow_override,
            override_path.as_deref(),
        )
    };

    match res {
        Ok((apply_res, plan)) => {
            if let Some(p) = plan {
                if !(allow_override && req.no_relaunch) {
                    schedule_relaunch(state.data_dir.clone(), p);
                }
            }
            let _ = snapshot_and_broadcast(&state);
            (
                StatusCode::OK,
                Json(serde_json::to_value(apply_res).unwrap_or_else(|_| json!({ "ok": true }))),
            )
                .into_response()
        }
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": e })),
        )
            .into_response(),
    }
}

fn build_tokio_runtime() -> Result<tokio::runtime::Runtime, std::io::Error> {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
}

async fn bind_loopback(port: u16, pinned: bool) -> Result<tokio::net::TcpListener, String> {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    match tokio::net::TcpListener::bind(addr).await {
        Ok(l) => Ok(l),
        Err(_e) if !pinned => {
            let fallback = SocketAddr::from(([127, 0, 0, 1], 0));
            tokio::net::TcpListener::bind(fallback)
                .await
                .map_err(|e2| format!("bind fallback {fallback}: {e2}"))
        }
        Err(e) => Err(format!("bind {addr}: {e}")),
    }
}

pub fn setup_shared_state(cfg: &DaemonConfig) -> Result<(SharedState, u64), String> {
    fs::create_dir_all(&cfg.data_dir)
        .map_err(|e| format!("mkdir {}: {e}", cfg.data_dir.display()))?;

    let slab_path = cfg.data_dir.join("aras_core.slab");
    let db_path = cfg.data_dir.join("sbta_v2.sqlite3");

    let vault =
        CredentialVault::open_for_data_dir(&cfg.data_dir).map_err(|e| e.to_string())?;
    let mut store = SqliteStore::open(&db_path).map_err(|e| e.to_string())?;

    // Run V1 vault + ledger migration BEFORE `sweep_legacy_v1_artifacts` in normal mode!
    if !cfg.seed_dummy_qa {
        let _ = migrate_v1_for_data_dir(&cfg.data_dir, &mut store, &vault, None);
    }
    let _sweep = sweep_legacy_v1_artifacts(&cfg.data_dir);

    let update_store_raw = SqliteStore::open(&db_path).map_err(|e| e.to_string())?;
    // Scrub any stale `<= APP_VERSION` staged update metadata immediately on startup.
    let _ = get_update_status(&update_store_raw);
    let update_store = Arc::new(Mutex::new(update_store_raw));

    let now_ms = now_unix_ms();
    let v1_migrated = !cfg.seed_dummy_qa && has_v1_migrated(&store);
    let vault_summary = vault.summary().unwrap_or_default();

    if cfg.seed_dummy_qa {
        let era = "dummy_qa".to_string();
        seed_dummy_database(&mut store, &era)?;
        let (aras, last_slab_bytes, last_slab_crc) = if slab_path.exists() {
            let rep = Aras::load_slab(&slab_path).map_err(|e| e.to_string())?;
            (rep.state, rep.used_state_bytes, rep.crc32c)
        } else {
            let a = Aras::new(
                "sbta-v2-daemon",
                10_000_000_000,
                ArasConfig::default(),
                now_ms.max(1) as u64,
            );
            let (b, c) = a.save_slab(&slab_path).map_err(|e| e.to_string())?;
            (a, b, c)
        };
        let mut cursor = store.load_sync_cursor(&era).map_err(|e| e.to_string())?;
        let _ = store.drain_aras_outbox(&era, &aras, &mut cursor);
        let saved_ws = store
            .get_kv("workspace")
            .ok()
            .flatten()
            .unwrap_or_else(|| default_workspace(false, "2026-12"));
        let saved_acc = store.get_kv("accounting").ok().flatten();
        let net_capital_micro = saved_acc
            .as_ref()
            .and_then(|v| v.get("netCapitalMicro").and_then(Value::as_i64))
            .unwrap_or(10_000_000_000);
        let trading_profit_micro = saved_acc
            .as_ref()
            .and_then(|v| v.get("tradingProfitMicro").and_then(Value::as_i64))
            .unwrap_or(482_600_000);
        let extra_dep_micro = saved_acc
            .as_ref()
            .and_then(|v| v.get("extraDepMicro").and_then(Value::as_i64))
            .unwrap_or(0);
        let purification_due_micro = saved_acc
            .as_ref()
            .and_then(|v| v.get("purificationDueMicro").and_then(Value::as_i64))
            .unwrap_or(0);
        let venue = match saved_acc
            .as_ref()
            .and_then(|v| v.get("venue").and_then(Value::as_str))
        {
            Some("live") => VenueMode::Live,
            _ => VenueMode::Testnet,
        };
        let last_flow_label = saved_acc
            .as_ref()
            .and_then(|v| v.get("lastFlowLabel").and_then(Value::as_str))
            .unwrap_or("Personal Transfer")
            .to_string();

        let mut news = ThreeScaleNewsGraph::new();
        let _ = news.ingest_headline(
            now_ms.max(1) as u64,
            "market_wire",
            "Bitcoin spot ETF inflows reach $420M across institutions",
        );
        let _ = news.ingest_headline(
            now_ms.max(1) as u64,
            "market_wire",
            "PAX Gold holds calm range on steady spot demand",
        );

        let holdings = seed_dummy_holdings();
        let holdings_micro: i64 = holdings
            .iter()
            .map(|h| (h.value_usd * 1_000_000.0).round() as i64)
            .sum();
        let cash_micro = net_capital_micro
            .saturating_add(trading_profit_micro)
            .saturating_sub(holdings_micro)
            .max(0);

        let (tx, _rx) = broadcast::channel::<String>(32);
        let inner = Arc::new(Mutex::new(AppInner {
            data_dir: cfg.data_dir.clone(),
            slab_path,
            seed_dummy_qa: true,
            era,
            venue,
            aras,
            store,
            reconciler: ThreeTierReconciler::new(net_capital_micro.max(1)),
            news,
            cursor,
            quotes: seed_quotes(),
            holdings,
            cash_micro,
            tick_seq: 0,
            last_slab_bytes,
            last_slab_crc,
            extra_dep_micro,
            trading_profit_micro,
            net_capital_micro,
            purification_due_micro,
            elapsed_lunar_days: 284,
            last_flow_label,
            workspace: saved_ws,
            outbound_ip: "94.200.148.22".to_string(),
            v1_migrated: false,
            calibration: CalibrationState {
                status: "ready".to_string(),
                last_calibrated_ms: now_ms,
                bars_processed: 1080,
                reserve_pct: 20,
                per_coin_cap_pct: 15,
                summary: "Calibrated on 1080 recent 15m bars across 9 Halal Spot coins.".to_string(),
            },
            last_cycle_ms: now_ms,
            orders_executed: 0,
            live_confirmed_session: false,
            activity_events: Vec::new(),
        }));

        return Ok((
            SharedState {
                inner,
                vault: Arc::new(Mutex::new(vault)),
                update_store,
                calib_gate: Arc::new(tokio::sync::Mutex::new(())),
                data_dir: cfg.data_dir.clone(),
                seed_dummy_qa: true,
                allow_local_update_test: cfg.allow_local_update_test,
                tx,
            },
            cfg.tick_ms,
        ));
    }

    // Normal real production mode: ZERO fake numbers, ZERO fake news, ZERO fake statements/flows!
    let saved_acc = store.get_kv("accounting").ok().flatten();
    let venue = match saved_acc
        .as_ref()
        .and_then(|v| v.get("venue").and_then(Value::as_str))
    {
        Some("live") => VenueMode::Live,
        Some("testnet") => VenueMode::Testnet,
        _ => {
            if !vault_summary.has_testnet_key && vault_summary.has_live_key {
                VenueMode::Live
            } else {
                VenueMode::Testnet
            }
        }
    };
    let era = era_for_venue(venue, false);
    let active_key_connected = vault_summary.is_venue_connected(venue);
    let cur_month = current_utc_month_key(now_ms);
    let mut saved_ws = store
        .get_kv("workspace")
        .ok()
        .flatten()
        .unwrap_or_else(|| default_workspace(true, &cur_month));

    // HARD SAFETY INVARIANT: Never auto-activate Live trading on boot, and never start unpaused without a key!
    let ws_paused_pref = saved_ws
        .get("paused")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let initial_paused = if venue == VenueMode::Live || !active_key_connected {
        true
    } else {
        ws_paused_pref
    };
    if let Some(obj) = saved_ws.as_object_mut() {
        obj.insert("paused".to_string(), Value::Bool(initial_paused));
    }

    let (mut aras, mut last_slab_bytes, mut last_slab_crc) = if slab_path.exists() {
        let rep = Aras::load_slab(&slab_path).map_err(|e| e.to_string())?;
        (rep.state, rep.used_state_bytes, rep.crc32c)
    } else {
        let a = Aras::new(
            "sbta-v2-daemon",
            10_000_000,
            ArasConfig::default(),
            now_ms.max(1) as u64,
        );
        let (b, c) = a.save_slab(&slab_path).map_err(|e| e.to_string())?;
        (a, b, c)
    };
    if aras.autonomy_paused != initial_paused {
        aras.set_autonomy_paused(initial_paused, now_ms.max(1) as u64);
        if let Ok((b, c)) = aras.save_slab(&slab_path) {
            last_slab_bytes = b;
            last_slab_crc = c;
        }
    }

    let mut cursor = store.load_sync_cursor(&era).map_err(|e| e.to_string())?;
    let _ = store.drain_aras_outbox(&era, &aras, &mut cursor);

    let mut app_inner = AppInner {
        data_dir: cfg.data_dir.clone(),
        slab_path,
        seed_dummy_qa: false,
        era: era.clone(),
        venue,
        aras,
        store,
        reconciler: ThreeTierReconciler::new(1),
        news: ThreeScaleNewsGraph::new(),
        cursor,
        quotes: BTreeMap::new(),
        holdings: Vec::new(),
        cash_micro: 0,
        tick_seq: 0,
        last_slab_bytes,
        last_slab_crc,
        extra_dep_micro: 0,
        trading_profit_micro: 0,
        net_capital_micro: 0,
        purification_due_micro: 0,
        elapsed_lunar_days: 0,
        last_flow_label: String::new(),
        workspace: saved_ws,
        outbound_ip: "Detecting...".to_string(),
        v1_migrated,
        calibration: CalibrationState::uncalibrated(),
        last_cycle_ms: 0,
        orders_executed: 0,
        live_confirmed_session: false,
        activity_events: Vec::new(),
    };
    load_era_state_into_inner(&mut app_inner, &era, active_key_connected);
    if v1_migrated && app_inner.activity_events.is_empty() {
        if let Ok(recent_j) = app_inner.store.recent_journal(&era, 15) {
            for JournalEntry {
                ts_ms,
                kind,
                message,
                ..
            } in recent_j.into_iter().rev()
            {
                if kind == "fill" || kind == "decision" {
                    push_activity_event(
                        &mut app_inner,
                        if kind == "fill" { "trade" } else { "watch" },
                        &message,
                        "Imported from previous SBTA workspace",
                    );
                    if let Some(first) = app_inner.activity_events.first_mut() {
                        first.ts_ms = ts_ms as i64;
                    }
                }
            }
        }
    }

    let (tx, _rx) = broadcast::channel::<String>(32);
    let inner = Arc::new(Mutex::new(app_inner));

    Ok((
        SharedState {
            inner,
            vault: Arc::new(Mutex::new(vault)),
            update_store,
            calib_gate: Arc::new(tokio::sync::Mutex::new(())),
            data_dir: cfg.data_dir.clone(),
            seed_dummy_qa: false,
            allow_local_update_test: cfg.allow_local_update_test,
            tx,
        },
        cfg.tick_ms,
    ))
}

pub fn build_app_router(shared: SharedState) -> Router {
    Router::new()
        .route("/", get(get_index))
        .route("/api/health", get(get_health))
        .route("/api/bootstrap", get(get_bootstrap))
        .route("/api/stream", get(get_stream))
        .route("/api/workspace", post(post_workspace))
        .route("/api/flows/resolve", post(post_resolve_flow))
        .route("/api/flows/simulate-deposit", post(post_simulate_deposit))
        .route(
            "/api/compliance/simulate-flip",
            post(post_simulate_compliance_flip),
        )
        .route("/api/statements/:file", get(get_statement_export))
        .route("/api/zakat/:file", get(get_zakat_export))
        .route("/api/settings/binance/save", post(post_save_binance))
        .route(
            "/api/settings/binance/disconnect",
            post(post_disconnect_binance),
        )
        .route("/api/settings/venue", post(post_switch_venue))
        .route("/api/settings/calibrate", post(post_calibrate))
        .route("/api/engine/toggle", post(post_engine_toggle))
        .route("/api/settings/binance/verify", post(post_verify_binance))
        .route("/api/settings/ip", get(get_settings_ip))
        .route("/api/settings/telegram/save", post(post_telegram_save))
        .route(
            "/api/settings/telegram/disconnect",
            post(post_telegram_disconnect),
        )
        .route("/api/settings/telegram/test", post(post_telegram_test))
        .route("/api/update/status", get(get_update_status_api))
        .route("/api/update/check", post(post_update_check_api))
        .route("/api/update/download", post(post_update_download_api))
        .route("/api/update/install", post(post_update_install_api))
        .route("/api/backup/export", post(post_backup_export))
        .route(
            "/api/backup/restore",
            post(post_backup_restore).layer(DefaultBodyLimit::max(64 * 1024 * 1024)),
        )
        .with_state(shared)
}

pub fn spawn_background_loops(shared: &SharedState, tick_ms: u64) {
    if shared.seed_dummy_qa {
        let bg_state = shared.clone();
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_millis(tick_ms));
            loop {
                interval.tick().await;
                {
                    let mut st = bg_state.inner.lock().unwrap_or_else(|e| e.into_inner());
                    step_simulation_tick(&mut st);
                }
                let _ = snapshot_and_broadcast(&bg_state);
            }
        });
        return;
    }

    // 1. Real Outbound IPv4 Detector (on startup and every 120s).
    {
        let ip_state = shared.clone();
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(120));
            loop {
                interval.tick().await;
                match fetch_outbound_ipv4().await {
                    Ok(ip) => {
                        let mut changed_on_live = false;
                        {
                            let mut st = ip_state.inner.lock().unwrap_or_else(|e| e.into_inner());
                            if st.outbound_ip != "Detecting..."
                                && st.outbound_ip != "Unavailable"
                                && st.outbound_ip != ip
                                && st.venue == VenueMode::Live
                            {
                                changed_on_live = true;
                                push_activity_event(
                                    &mut st,
                                    "watch",
                                    "Outbound IPv4 address changed",
                                    "Update your Binance Live API IP allowlist if IP restriction is enabled.",
                                );
                            }
                            st.outbound_ip = ip.clone();
                        }
                        if changed_on_live {
                            let tg_opt = ip_state
                                .vault
                                .lock()
                                .ok()
                                .and_then(|v| v.load_telegram().ok().flatten())
                                .map(|p| (p.bot_token().to_string(), p.chat_id().to_string()));
                            if let Some((tok, cid)) = tg_opt {
                                let _ = send_telegram_alert(
                                    &tok,
                                    &cid,
                                    "SBTA security notice: your device outbound IPv4 changed while Official Live venue is selected.",
                                )
                                .await;
                            }
                        }
                        let _ = snapshot_and_broadcast(&ip_state);
                    }
                    Err(_) => {
                        let mut updated = false;
                        {
                            let mut st = ip_state.inner.lock().unwrap_or_else(|e| e.into_inner());
                            if st.outbound_ip == "Detecting..." {
                                st.outbound_ip = "Unavailable".to_string();
                                updated = true;
                            }
                        }
                        if updated {
                            let _ = snapshot_and_broadcast(&ip_state);
                        }
                    }
                }
            }
        });
    }

    // 2. Startup Initial Calibration (if active venue already has a saved API key) + 20s Live Market Poller.
    {
        let mkt_state = shared.clone();
        tokio::spawn(async move {
            let startup_venue = mkt_state
                .inner
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .venue;
            let has_key = mkt_state
                .vault
                .lock()
                .ok()
                .and_then(|v| v.has_binance_for_venue(startup_venue).ok())
                .unwrap_or(false);
            if has_key {
                let _ = run_calibration_and_sync(&mkt_state, startup_venue, None).await;
            } else {
                poll_live_market_and_evaluate(&mkt_state).await;
            }

            let mut interval = tokio::time::interval(Duration::from_secs(20));
            // Skip immediate first tick since we just ran startup calibration/poll above.
            interval.tick().await;
            loop {
                interval.tick().await;
                poll_live_market_and_evaluate(&mkt_state).await;
            }
        });
    }

    // 3. Lightweight SSE state pulse so connected browsers receive responsive ticks without synthetic prices.
    {
        let pulse_state = shared.clone();
        let pulse_ms = tick_ms.max(2500);
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_millis(pulse_ms));
            interval.tick().await;
            loop {
                interval.tick().await;
                {
                    let mut st = pulse_state.inner.lock().unwrap_or_else(|e| e.into_inner());
                    st.tick_seq = st.tick_seq.saturating_add(1);
                    if !st.aras.autonomy_paused {
                        st.last_cycle_ms = now_unix_ms();
                    }
                }
                let _ = snapshot_and_broadcast(&pulse_state);
            }
        });
    }
}

pub fn run_main() -> ExitCode {
    let cfg = match parse_args() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::from(2);
        }
    };

    if cfg.show_version {
        println!("sbta-live {APP_VERSION}");
        return ExitCode::SUCCESS;
    }

    if let Some((inp, outp)) = &cfg.sign_manifest {
        let seed_hex = match std::env::var("SBTA_SIGN_SEED_HEX")
            .or_else(|_| std::env::var("SHARIAH_SIGN_SEED_HEX"))
        {
            Ok(s) if !s.trim().is_empty() => s,
            _ => {
                eprintln!("error: SBTA_SIGN_SEED_HEX environment variable is required");
                return ExitCode::from(2);
            }
        };
        if let Err(e) = cli_sign_manifest(inp, outp, &seed_hex) {
            eprintln!("sign-manifest failed: {e}");
            return ExitCode::from(1);
        }
        println!("Signed manifest written to {}", outp.display());
        return ExitCode::SUCCESS;
    }

    if cfg.apply_update_sim {
        match run_isolated_update_simulation() {
            Ok(res) => {
                if let Ok(s) = serde_json::to_string_pretty(&res) {
                    println!("{s}");
                }
                return if res.ok {
                    ExitCode::SUCCESS
                } else {
                    ExitCode::from(1)
                };
            }
            Err(e) => {
                eprintln!("update simulation failed: {e}");
                return ExitCode::from(1);
            }
        }
    }

    let (shared, tick_ms) = match setup_shared_state(&cfg) {
        Ok(pair) => pair,
        Err(e) => {
            eprintln!("startup failed: {e}");
            return ExitCode::from(1);
        }
    };

    let req_port = cfg.port;
    let pinned = cfg.port_pinned;

    if cfg.headless {
        let rt = match build_tokio_runtime() {
            Ok(r) => r,
            Err(e) => {
                eprintln!("tokio runtime failed: {e}");
                return ExitCode::from(1);
            }
        };
        return rt.block_on(async move {
            let listener = match bind_loopback(req_port, pinned).await {
                Ok(l) => l,
                Err(e) => {
                    eprintln!("{e}");
                    return ExitCode::from(1);
                }
            };
            let bound_addr = match listener.local_addr() {
                Ok(a) => a,
                Err(e) => {
                    eprintln!("local_addr failed: {e}");
                    return ExitCode::from(1);
                }
            };
            spawn_background_loops(&shared, tick_ms);
            let app = build_app_router(shared);
            println!("sbta-live {APP_VERSION} listening on http://{bound_addr}");
            if let Err(e) = axum::serve(listener, app).await {
                eprintln!("serve: {e}");
                return ExitCode::from(1);
            }
            ExitCode::SUCCESS
        });
    }

    let (tx_ready, rx_ready) = mpsc::channel::<Result<String, String>>();
    std::thread::spawn(move || {
        let rt = match build_tokio_runtime() {
            Ok(r) => r,
            Err(e) => {
                let _ = tx_ready.send(Err(format!("tokio runtime failed: {e}")));
                return;
            }
        };
        rt.block_on(async move {
            let listener = match bind_loopback(req_port, pinned).await {
                Ok(l) => l,
                Err(e) => {
                    let _ = tx_ready.send(Err(e));
                    return;
                }
            };
            let bound_addr = match listener.local_addr() {
                Ok(a) => a,
                Err(e) => {
                    let _ = tx_ready.send(Err(format!("local_addr failed: {e}")));
                    return;
                }
            };
            spawn_background_loops(&shared, tick_ms);
            let app = build_app_router(shared);
            let url = format!("http://{bound_addr}/");
            println!("sbta-live {APP_VERSION} listening on {url}");
            let _ = tx_ready.send(Ok(url));
            let _ = axum::serve(listener, app).await;
        });
    });

    let url = match rx_ready.recv() {
        Ok(Ok(u)) => u,
        Ok(Err(e)) => {
            eprintln!("{e}");
            return ExitCode::from(1);
        }
        Err(_) => {
            eprintln!("server thread exited before binding");
            return ExitCode::from(1);
        }
    };

    let _ = updater::APP_VERSION;
    match launch_native_window(&url, "SBTA") {
        Ok(_) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::extract::Query as AxumQuery;

    fn make_test_cfg(dir: PathBuf, seed_dummy: bool) -> DaemonConfig {
        DaemonConfig {
            show_version: false,
            headless: true,
            port: 0,
            port_pinned: false,
            data_dir: dir,
            seed_dummy_qa: seed_dummy,
            tick_ms: 1500,
            sign_manifest: None,
            apply_update_sim: false,
            allow_local_update_test: true,
        }
    }

    #[tokio::test]
    async fn fresh_normal_mode_starts_with_zero_dummy_data_and_blocks_keyless_activation() {
        let tmp = std::env::temp_dir().join(format!(
            "sbta_desktop_empty_test_{}_{}",
            std::process::id(),
            rand::random::<u32>()
        ));
        let (shared, _) = setup_shared_state(&make_test_cfg(tmp.clone(), false)).expect("setup");
        let Json(boot) = get_bootstrap(State(shared.clone())).await;

        assert_eq!(boot["venue"], "testnet");
        assert_eq!(boot["apiKeyConnected"], false);
        assert_eq!(boot["hasTestnetKey"], false);
        assert_eq!(boot["hasLiveKey"], false);
        assert_eq!(boot["maskedKeyHint"], "");
        assert_eq!(boot["v1Migrated"], false);
        assert_eq!(boot["outboundIp"], "Detecting...");
        assert_eq!(boot["engine"]["paused"], true);
        assert_eq!(boot["engine"]["canActivate"], false);
        assert_eq!(boot["engine"]["statusLabel"], "No API Key");
        assert_eq!(boot["portfolio"]["equityMicro"], 0);
        assert_eq!(boot["portfolio"]["netCapitalMicro"], 0);
        assert_eq!(boot["portfolio"]["tradingProfitMicro"], 0);
        assert_eq!(boot["portfolio"]["cashUsd"], 0.0);
        assert_eq!(
            boot["portfolio"]["holdings"].as_array().map(Vec::len),
            Some(0)
        );
        assert_eq!(boot["coins"].as_array().map(Vec::len), Some(0));
        assert_eq!(
            boot["months"].as_object().map(serde_json::Map::len),
            Some(0)
        );
        assert_eq!(boot["flows"]["items"].as_array().map(Vec::len), Some(0));
        assert_eq!(boot["calibration"]["status"], "uncalibrated");

        let boot_str = boot.to_string();
        assert!(!boot_str.contains("94.200.148.22"));
        assert!(!boot_str.contains("96420"));
        assert!(!boot_str.contains("482600000"));

        // Attempting to unpause without a saved API key must be rejected with HTTP 400.
        let toggle_resp = post_engine_toggle(
            State(shared.clone()),
            Json(EngineToggleReq {
                paused: false,
                confirm_live: None,
            }),
        )
        .await;
        assert_eq!(toggle_resp.status(), StatusCode::BAD_REQUEST);

        // Attempting to calibrate without a saved API key must be rejected with HTTP 400.
        let cal_resp = post_calibrate(State(shared.clone()), None).await;
        assert_eq!(cal_resp.status(), StatusCode::BAD_REQUEST);

        let _ = fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn full_binance_save_calibrate_toggle_venue_switch_and_disconnect_lifecycle() {
        static MOCK_ENV_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
        let _env_guard = MOCK_ENV_LOCK.lock().await;

        // Spin up an in-process mock Binance REST server serving time, account, restrictions, ticker, klines, and myTrades.
        let mock_app = Router::new()
            .route(
                "/api/v3/time",
                get(|| async { Json(json!({ "serverTime": now_unix_ms() })) }),
            )
            .route(
                "/api/v3/account",
                get(|| async {
                    Json(json!({
                        "accountType": "SPOT",
                        "canTrade": true,
                        "canWithdraw": false,
                        "commissionRates": { "maker": "0.001", "taker": "0.001" },
                        "permissions": ["SPOT"],
                        "balances": [
                            { "asset": "USDT", "free": "4500.00", "locked": "500.00" },
                            { "asset": "BTC", "free": "0.05", "locked": "0.0" },
                            { "asset": "BNB", "free": "1000.0", "locked": "0.0" }
                        ]
                    }))
                }),
            )
            .route(
                "/sapi/v1/account/apiRestrictions",
                get(|| async {
                    Json(json!({
                        "ipRestrict": true,
                        "enableReading": true,
                        "enableSpotAndMarginTrading": true,
                        "enableWithdrawals": true,
                        "enableMargin": false,
                        "enableFutures": false
                    }))
                }),
            )
            .route(
                "/api/v3/ticker/24hr",
                get(|AxumQuery(params): AxumQuery<BTreeMap<String, String>>| async move {
                    let sym = params.get("symbol").cloned().unwrap_or_default();
                    let px = if sym == "BTCUSDT" { "80000.00" } else { "25.00" };
                    Json(json!({
                        "symbol": sym,
                        "lastPrice": px,
                        "priceChangePercent": "1.75"
                    }))
                }),
            )
            .route(
                "/api/v3/klines",
                get(|AxumQuery(params): AxumQuery<BTreeMap<String, String>>| async move {
                    let sym = params.get("symbol").cloned().unwrap_or_default();
                    let base_px = if sym == "BTCUSDT" { 80_000.0 } else { 25.0 };
                    let now = (now_unix_ms().max(1) as u64) - 60_000;
                    let mut rows = Vec::with_capacity(40);
                    for i in 0..40u64 {
                        let close_t = now - (40 - i) * 900_000;
                        let open_t = close_t - 899_999;
                        let p = base_px * (1.0 + (i as f64) * 0.0005);
                        rows.push(json!([
                            open_t,
                            format!("{p:.4}"),
                            format!("{:.4}", p * 1.002),
                            format!("{:.4}", p * 0.998),
                            format!("{p:.4}"),
                            "120.0",
                            close_t,
                            "0",
                            100,
                            "60.0",
                            "0",
                            "0"
                        ]));
                    }
                    Json(Value::Array(rows))
                }),
            )
            .route("/api/v3/myTrades", get(|| async { Json(json!([])) }));

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind mock");
        let mock_addr = listener.local_addr().expect("addr");
        let srv = tokio::spawn(async move {
            let _ = axum::serve(listener, mock_app).await;
        });

        let mock_base = format!("http://{mock_addr}");
        std::env::set_var("SBTA_BINANCE_TESTNET_BASE", &mock_base);
        std::env::set_var("SBTA_BINANCE_MAINNET_BASE", &mock_base);

        let tmp = std::env::temp_dir().join(format!(
            "sbta_desktop_flow_test_{}_{}",
            std::process::id(),
            rand::random::<u32>()
        ));
        let (shared, _) = setup_shared_state(&make_test_cfg(tmp.clone(), false)).expect("setup");

        // 1. Live key with `enableWithdrawals: true` MUST be rejected with HTTP 400.
        let bad_live = post_save_binance(
            State(shared.clone()),
            Json(SaveBinanceReq {
                venue: "live".to_string(),
                api_key: "liveTestKey123456".to_string(),
                api_secret: "liveTestSecret123456".to_string(),
            }),
        )
        .await;
        assert_eq!(bad_live.status(), StatusCode::BAD_REQUEST);

        // 2. Valid Testnet key saves, runs initial calibration, reconciles USDT + BTC, and excludes faucet BNB!
        let ok_test = post_save_binance(
            State(shared.clone()),
            Json(SaveBinanceReq {
                venue: "testnet".to_string(),
                api_key: "testnetKeyAbcd9876".to_string(),
                api_secret: "testnetSecretAbcd9876".to_string(),
            }),
        )
        .await;
        assert_eq!(ok_test.status(), StatusCode::OK);

        let Json(boot1) = get_bootstrap(State(shared.clone())).await;
        assert_eq!(boot1["apiKeyConnected"], true);
        assert_eq!(boot1["hasTestnetKey"], true);
        assert_eq!(boot1["maskedKeyHint"], "****9876");
        assert_eq!(boot1["calibration"]["status"], "ready");
        assert!(
            boot1["calibration"]["barsProcessed"]
                .as_u64()
                .unwrap_or(0)
                >= 9 * 40
        );
        // Cash = $5,000 USDT + 0.05 BTC * $80,000 ($4,000) = $9,000 total equity; BNB excluded!
        assert_eq!(boot1["portfolio"]["cashUsd"], 5000.0);
        assert_eq!(boot1["portfolio"]["equityUsd"], 9000.0);
        let holdings = boot1["portfolio"]["holdings"].as_array().expect("holdings");
        assert_eq!(holdings.len(), 1);
        assert_eq!(holdings[0]["sym"], "BTC");
        assert_eq!(boot1["coins"].as_array().map(Vec::len), Some(9));

        // 3. Activate on Testnet -> status updates to `Testnet · Active`, then Pause -> `Testnet · Paused`.
        let act_resp = post_engine_toggle(
            State(shared.clone()),
            Json(EngineToggleReq {
                paused: false,
                confirm_live: None,
            }),
        )
        .await;
        assert_eq!(act_resp.status(), StatusCode::OK);
        let Json(boot_act) = get_bootstrap(State(shared.clone())).await;
        assert_eq!(boot_act["engine"]["paused"], false);
        assert_eq!(boot_act["engine"]["statusLabel"], "Testnet · Active");

        let pause_resp = post_engine_toggle(
            State(shared.clone()),
            Json(EngineToggleReq {
                paused: true,
                confirm_live: None,
            }),
        )
        .await;
        assert_eq!(pause_resp.status(), StatusCode::OK);

        // 4. Switch venue to Live (where no Live key is saved) -> forces paused=true and $0.00 unconnected state!
        let sw_live = post_switch_venue(
            State(shared.clone()),
            Json(VenueOnlyReq {
                venue: "live".to_string(),
            }),
        )
        .await;
        assert_eq!(sw_live.status(), StatusCode::OK);
        let Json(boot_live) = get_bootstrap(State(shared.clone())).await;
        assert_eq!(boot_live["venue"], "live");
        assert_eq!(boot_live["apiKeyConnected"], false);
        assert_eq!(boot_live["engine"]["paused"], true);
        assert_eq!(boot_live["portfolio"]["equityMicro"], 0);
        assert_eq!(
            boot_live["portfolio"]["holdings"].as_array().map(Vec::len),
            Some(0)
        );

        // 5. Switch back to Testnet -> restores saved Testnet key & $9,000 calibrated portfolio!
        let sw_test = post_switch_venue(
            State(shared.clone()),
            Json(VenueOnlyReq {
                venue: "testnet".to_string(),
            }),
        )
        .await;
        assert_eq!(sw_test.status(), StatusCode::OK);
        let Json(boot_back) = get_bootstrap(State(shared.clone())).await;
        assert_eq!(boot_back["apiKeyConnected"], true);
        assert_eq!(boot_back["portfolio"]["equityUsd"], 9000.0);

        // 6. Disconnect Testnet key -> clears vault key, forces paused=true, resets balances to $0.00.
        let disc = post_disconnect_binance(
            State(shared.clone()),
            Json(VenueOnlyReq {
                venue: "testnet".to_string(),
            }),
        )
        .await;
        assert_eq!(disc.status(), StatusCode::OK);
        let Json(boot_disc) = get_bootstrap(State(shared.clone())).await;
        assert_eq!(boot_disc["apiKeyConnected"], false);
        assert_eq!(boot_disc["engine"]["paused"], true);
        assert_eq!(boot_disc["portfolio"]["equityMicro"], 0);

        std::env::remove_var("SBTA_BINANCE_TESTNET_BASE");
        std::env::remove_var("SBTA_BINANCE_MAINNET_BASE");
        srv.abort();
        let _ = fs::remove_dir_all(&tmp);
    }
}
