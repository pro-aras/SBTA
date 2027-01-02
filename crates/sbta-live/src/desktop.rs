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
use crate::window::launch_native_window_with_geometry_and_data_dir;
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
    auto_detect_and_verify_account, fetch_all_approved_recent_trades,
    fetch_approved_historical_context, fetch_approved_market_snapshots_full, fetch_outbound_ipv4,
    generate_client_order_id,
    is_approved_halal_pair, probe_public_server_clock, send_telegram_alert,
    submit_spot_market_order_idempotent, verify_and_fetch_account, AdapterError,
    ApprovedCoinMarketSnapshot, ExchangeTradeFill, SpotMarketOrderOutcome, SpotMarketOrderRequest,
    VerifiedSpotAccount,
};
use sbta_aras::{
    canonical_halal_symbol, news::ThreeScaleNewsGraph, ActivityKind, Aras, ArasConfig, Bar,
    CalibrationRuntimeStatus, CalibrationStage, DecisionCycleReport, EmergencyFloorAlert,
    JournalEntry, MarketWatchInput, SituationalCoinInput, DECISION_INTERVAL_SECS,
};
use sbta_store::{
    compute_hijri_calendar, create_encrypted_backup, format_iso_utc_ms, format_micro_usd,
    has_v1_migrated, migrate_v1_for_data_dir, now_unix_ms, render_monthly_statement_csv,
    render_monthly_statement_pdf, render_zakat_csv, render_zakat_pdf, restore_encrypted_backup,
    validate_card_order,
    zakat::{
        compute_zakat_report, purification_from_compliance_flip, GOLD_85G_DEFAULT_MICRO,
        SILVER_595G_DEFAULT_MICRO,
    },
    BalanceFlowRecord, ComplianceFlipEvent, CredentialVault, DecisionCycleRow, EquityPointRow,
    FlowClassification, FlowStatus, LedgerFillRow, MonthlyStatementRow, NisabStandard,
    NotificationAction, NotificationUpsert, PortfolioHoldingRow, SqliteStore, SyncCursor,
    ThreeTierReconciler, VaultConnectionSummary, VenueMode, WindowGeometry, WorkspacePrefs,
    WorkspacePrefsPatch, ZakatBasis, DEFAULT_CARD_ORDER,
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
    id: String,
    ts_ms: i64,
    kind: String,
    activity_kind: ActivityKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    sym: Option<String>,
    title: String,
    detail: String,
    signal: String,
    status: String,
    drivers: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct HaltedOrderRecord {
    symbol: String,
    side: String,
    client_order_id: String,
    halted_ts_ms: i64,
    reason: String,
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
    prefs: WorkspacePrefs,
    outbound_ip: String,
    v1_migrated: bool,
    calibration: CalibrationState,
    last_cycle_ms: i64,
    last_market_poll_ms: i64,
    last_history_refresh_ms: i64,
    last_clock_offset_ms: i64,
    orders_executed: u64,
    live_confirmed_session: bool,
    activity_events: Vec<ActivityEventView>,
    /// Anchored protective floors for held Spot positions (ratchet up only, never follow price down).
    held_floors: BTreeMap<String, f64>,
    /// Per-symbol fail-closed execution halt set whenever an order outcome is ambiguous/failed,
    /// blocking any repeat `BUY`/`SELL` on that symbol until a clean account + trade sync reconciles it.
    halted_order_symbols: BTreeMap<String, HaltedOrderRecord>,
}

#[derive(Clone)]
pub struct SharedState {
    inner: Arc<Mutex<AppInner>>,
    vault: Arc<Mutex<CredentialVault>>,
    update_store: Arc<Mutex<SqliteStore>>,
    calib_gate: Arc<tokio::sync::Mutex<()>>,
    /// Serializes live market polls so overlapping polls can never double-submit Spot orders.
    poll_gate: Arc<tokio::sync::Mutex<()>>,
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
            VenueMode::Testnet => "paper".to_string(),
        }
    }
}

fn venue_display_label(venue: VenueMode) -> &'static str {
    match venue {
        VenueMode::Live => "Live",
        VenueMode::Testnet => "Spot Testnet",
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
        _ => Err("Provide a valid Binance Spot API key and secret.".to_string()),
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
        ("Auto-Detected", "Verified"),
        ("auto-detected", "verified"),
        ("No manual dropdown", "Automatic venue check"),
        ("no manual dropdown", "automatic venue check"),
        ("bps", "basis points"),
        ("BPS", "basis points"),
        ("SQLite", "local storage"),
        ("sqlite", "local storage"),
        ("CRC32C", "integrity check"),
        ("OU-Kalman", "adaptive model"),
        ("Laplace-RLS", "probability calibrator"),
        ("Brier", "calibration score"),
        ("ECE", "calibration alignment"),
        ("-2015", "key or IP permission notice"),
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
    let card_order: Vec<&str> = DEFAULT_CARD_ORDER.to_vec();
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
        "actFilter": "all",
        "user_name": "",
        "userName": "",
        "card_order": card_order,
        "cardOrder": card_order,
        "collapsed_groups": {},
        "collapsedGroups": {}
    })
}

fn mirror_prefs_into_workspace(ws: &mut Value, prefs: &WorkspacePrefs, paused: bool) {
    if !ws.is_object() {
        *ws = default_workspace(paused, &current_utc_month_key(now_unix_ms()));
    }
    if let Some(obj) = ws.as_object_mut() {
        obj.insert("paused".to_string(), Value::Bool(paused));
        obj.insert("user_name".to_string(), Value::String(prefs.user_name.clone()));
        obj.insert("userName".to_string(), Value::String(prefs.user_name.clone()));
        if let Ok(order_val) = serde_json::to_value(&prefs.card_order) {
            obj.insert("card_order".to_string(), order_val.clone());
            obj.insert("cardOrder".to_string(), order_val);
        }
        if let Ok(groups_val) = serde_json::to_value(&prefs.collapsed_groups) {
            obj.insert("collapsed_groups".to_string(), groups_val.clone());
            obj.insert("collapsedGroups".to_string(), groups_val);
        }
    }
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

fn legacy_kind_for_activity(ak: ActivityKind) -> &'static str {
    match ak {
        ActivityKind::TradeBuy | ActivityKind::TradeSell => "trade",
        ActivityKind::Holding => "hold",
        _ => "watch",
    }
}

fn push_activity_event_typed(
    st: &mut AppInner,
    activity_kind: ActivityKind,
    focus_symbol: Option<&str>,
    title: &str,
    detail: &str,
    drivers: Vec<String>,
) {
    let ts = now_unix_ms();
    let canon_sym = focus_symbol
        .and_then(canonical_halal_symbol)
        .map(str::to_string);
    let clean_title = clean_ui_text(title);
    let clean_detail = clean_ui_text(detail);
    let clean_drivers: Vec<String> = drivers.iter().map(|d| clean_ui_text(d)).collect();
    let ev = ActivityEventView {
        id: format!("ev_{ts}_{}", st.activity_events.len() + 1),
        ts_ms: ts,
        kind: legacy_kind_for_activity(activity_kind).to_string(),
        activity_kind,
        sym: canon_sym,
        title: clean_title,
        detail: clean_detail,
        signal: activity_kind.display_label().to_string(),
        status: activity_kind.display_label().to_string(),
        drivers: clean_drivers,
    };
    st.activity_events.insert(0, ev);
    if st.activity_events.len() > 40 {
        st.activity_events.truncate(40);
    }
}

fn push_activity_event(st: &mut AppInner, kind: &str, title: &str, detail: &str) {
    let ak = match kind.trim().to_ascii_lowercase().as_str() {
        "trade_buy" => ActivityKind::TradeBuy,
        "trade_sell" => ActivityKind::TradeSell,
        "trade" => {
            if title.to_ascii_lowercase().contains("sell") || title.to_ascii_lowercase().contains("sold") {
                ActivityKind::TradeSell
            } else {
                ActivityKind::TradeBuy
            }
        }
        "hold" => ActivityKind::Holding,
        "calibrating" => ActivityKind::Calibrating,
        "sync" | "reconciling" => ActivityKind::Reconciling,
        "paused" => ActivityKind::Paused,
        "shield" => ActivityKind::Shield,
        "learning" => ActivityKind::Learning,
        _ => ActivityKind::Scanning,
    };
    // Only attach a focus coin on single-coin trade/holding items — never on system-wide sync/calibration/pause!
    let focus_sym = match ak {
        ActivityKind::TradeBuy
        | ActivityKind::TradeSell
        | ActivityKind::Holding
        | ActivityKind::EntryReady => APPROVED_COINS
            .iter()
            .copied()
            .find(|&c| title.split_whitespace().any(|w| w.trim_matches(|ch: char| !ch.is_ascii_alphabetic()) == c)),
        _ => None,
    };
    push_activity_event_typed(st, ak, focus_sym, title, detail, Vec::new());
}

fn build_calibration_status_json(cs: &CalibrationRuntimeStatus, clock_offset_ms: i64) -> Value {
    let started_utc = if cs.started_ts_ms > 0 {
        Value::String(format_iso_utc_ms(cs.started_ts_ms as i64))
    } else {
        Value::Null
    };
    let completed_utc = cs
        .completed_ts_ms
        .filter(|t| *t > 0)
        .map(|t| Value::String(format_iso_utc_ms(t as i64)))
        .unwrap_or(Value::Null);
    let headline = clean_ui_text(&cs.headline);
    let detail = clean_ui_text(&cs.detail);
    let stage_label = clean_ui_text(&cs.stage_label);
    json!({
        "run_id": cs.run_id,
        "runId": cs.run_id,
        "active": cs.active,
        "trigger": cs.trigger,
        "stage": cs.stage.as_str(),
        "stage_label": stage_label,
        "stageLabel": stage_label,
        "progress_pct": cs.progress_pct,
        "progressPct": cs.progress_pct,
        "headline": headline,
        "detail": detail,
        "started_at_utc": started_utc,
        "startedAtUtc": started_utc,
        "completed_at_utc": completed_utc,
        "completedAtUtc": completed_utc,
        "watched_streams": cs.watched_streams,
        "bars_verified": cs.bars_verified,
        "regime_atoms_preserved": cs.regime_atoms_preserved,
        "learned_updates_preserved": cs.learned_updates_preserved,
        "clock_offset_ms": clock_offset_ms
    })
}

fn build_live_activity_json(st: &AppInner, api_key_connected: bool, now_ms: i64) -> Value {
    let market_inputs: Vec<MarketWatchInput> = APPROVED_COINS
        .iter()
        .filter_map(|sym| {
            st.quotes.get(*sym).map(|q| MarketWatchInput {
                symbol: (*sym).to_string(),
                price: (q.price_micro as f64) / 1_000_000.0,
                chg_pct: q.chg_pct,
                floor_price: q.floor_usd,
                target_price: q.target_usd,
                is_held: st.holdings.iter().any(|h| h.sym == *sym && h.qty > 0.0),
            })
        })
        .collect();

    let poll_secs = if st.seed_dummy_qa { 3 } else { 20 };
    let last_poll = if st.last_market_poll_ms > 0 {
        st.last_market_poll_ms as u64
    } else {
        st.last_cycle_ms.max(0) as u64
    };
    let live_snap = st.aras.live_activity_with_market(
        now_ms.max(1) as u64,
        last_poll,
        poll_secs,
        900,
        api_key_connected || st.seed_dummy_qa,
        &market_inputs,
    );

    let watching_json: Vec<Value> = live_snap
        .watching
        .iter()
        .map(|w| {
            let status_clean = clean_ui_text(&w.status_label);
            json!({
                "symbol": w.symbol,
                "sym": w.symbol,
                "name": w.name,
                "price": w.price,
                "chg_pct": w.chg_pct,
                "chgPct": w.chg_pct,
                "readiness_pct": w.readiness_pct,
                "readinessPct": w.readiness_pct,
                "floor_price": w.floor_price,
                "floorPrice": w.floor_price,
                "target_price": w.target_price,
                "targetPrice": w.target_price,
                "is_held": w.is_held,
                "isHeld": w.is_held,
                "bars_warmed": w.bars_warmed,
                "status_label": status_clean,
                "statusLabel": status_clean
            })
        })
        .collect();

    // Combine Aras timeline items, daemon operational events, and settled ledger fills.
    let mut combined_events: Vec<(i64, String, Value)> = Vec::new();
    let mut push_unique_event = |ts_ms: i64, dedup_sig: String, val: Value| {
        if !combined_events.iter().any(|(_, sig, _)| sig == &dedup_sig) {
            combined_events.push((ts_ms, dedup_sig, val));
        }
    };

    for item in &live_snap.events {
        let ts = item.ts_ms as i64;
        let utc = format_iso_utc_ms(ts);
        let title = clean_ui_text(&item.title);
        let detail = clean_ui_text(&item.detail);
        let sig = clean_ui_text(&item.signal);
        let status = clean_ui_text(&item.status);
        let drivers: Vec<String> = item.drivers.iter().map(|d| clean_ui_text(d)).collect();
        let focus = item
            .focus_symbol
            .as_deref()
            .and_then(canonical_halal_symbol)
            .map(str::to_string);
        push_unique_event(
            ts,
            format!("{ts}:{title}"),
            json!({
                "id": item.id,
                "ts_ms": ts,
                "tsMs": ts,
                "created_at_utc": utc,
                "createdAtUtc": utc,
                "kind": legacy_kind_for_activity(item.activity_kind),
                "activity_kind": item.activity_kind.as_str(),
                "activityKind": item.activity_kind.as_str(),
                "kind_label": item.activity_kind.display_label(),
                "focus_symbol": focus,
                "focusSymbol": focus,
                "sym": focus,
                "title": title,
                "detail": detail,
                "signal": sig,
                "status": status,
                "drivers": drivers
            }),
        );
    }

    for ev in &st.activity_events {
        let utc = format_iso_utc_ms(ev.ts_ms);
        let title = clean_ui_text(&ev.title);
        let detail = clean_ui_text(&ev.detail);
        let focus = ev
            .sym
            .as_deref()
            .and_then(canonical_halal_symbol)
            .map(str::to_string);
        push_unique_event(
            ev.ts_ms,
            format!("{}:{title}", ev.ts_ms),
            json!({
                "id": ev.id,
                "ts_ms": ev.ts_ms,
                "tsMs": ev.ts_ms,
                "created_at_utc": utc,
                "createdAtUtc": utc,
                "kind": ev.kind,
                "activity_kind": ev.activity_kind.as_str(),
                "activityKind": ev.activity_kind.as_str(),
                "kind_label": ev.activity_kind.display_label(),
                "focus_symbol": focus,
                "focusSymbol": focus,
                "sym": focus,
                "title": title,
                "detail": detail,
                "signal": clean_ui_text(&ev.signal),
                "status": clean_ui_text(&ev.status),
                "drivers": ev.drivers
            }),
        );
    }

    if let Ok(fills) = st.store.list_fills(&st.era, 20) {
        for f in fills {
            let Some(base) = canonical_halal_symbol(&f.symbol) else {
                continue;
            };
            let is_sell = f.side.eq_ignore_ascii_case("sell");
            let ak = if is_sell {
                ActivityKind::TradeSell
            } else {
                ActivityKind::TradeBuy
            };
            let side_label = if is_sell { "Sold" } else { "Bought" };
            let qty = (f.qty_micro as f64) / 1_000_000.0;
            let gross = format_micro_usd(f.gross_micro);
            let title = clean_ui_text(&format!("{side_label} {base} ({gross})"));
            let detail = clean_ui_text(&format!("Qty {qty:.6} {base} · {}", f.reason));
            let utc = format_iso_utc_ms(f.ts_ms);
            push_unique_event(
                f.ts_ms,
                format!("{}:{title}", f.ts_ms),
                json!({
                    "id": format!("fill_{}_{}", st.era, f.fill_id),
                    "ts_ms": f.ts_ms,
                    "tsMs": f.ts_ms,
                    "created_at_utc": utc,
                    "createdAtUtc": utc,
                    "kind": "trade",
                    "activity_kind": ak.as_str(),
                    "activityKind": ak.as_str(),
                    "kind_label": ak.display_label(),
                    "focus_symbol": base,
                    "focusSymbol": base,
                    "sym": base,
                    "title": title,
                    "detail": detail,
                    "signal": gross,
                    "status": "Filled",
                    "drivers": ["1x Halal Spot"]
                }),
            );
        }
    }

    if let Ok(recent_j) = st.store.recent_journal(&st.era, 20) {
        for j in &recent_j {
            if let Some(item) = st.aras.journal_entry_activity(j) {
                let ts = item.ts_ms as i64;
                let utc = format_iso_utc_ms(ts);
                let title = clean_ui_text(&item.title);
                let detail = clean_ui_text(&item.detail);
                let focus = item
                    .focus_symbol
                    .as_deref()
                    .and_then(canonical_halal_symbol)
                    .map(str::to_string);
                let drivers: Vec<String> = item.drivers.iter().map(|d| clean_ui_text(d)).collect();
                push_unique_event(
                    ts,
                    format!("{ts}:{title}"),
                    json!({
                        "id": item.id,
                        "ts_ms": ts,
                        "tsMs": ts,
                        "created_at_utc": utc,
                        "createdAtUtc": utc,
                        "kind": legacy_kind_for_activity(item.activity_kind),
                        "activity_kind": item.activity_kind.as_str(),
                        "activityKind": item.activity_kind.as_str(),
                        "kind_label": item.activity_kind.display_label(),
                        "focus_symbol": focus,
                        "focusSymbol": focus,
                        "sym": focus,
                        "title": title,
                        "detail": detail,
                        "signal": clean_ui_text(&item.signal),
                        "status": clean_ui_text(&item.status),
                        "drivers": drivers
                    }),
                );
            }
        }
    }

    combined_events.sort_by(|a, b| b.0.cmp(&a.0));
    combined_events.truncate(36);
    let events_json: Vec<Value> = combined_events.into_iter().map(|(_, _, v)| v).collect();

    let focus_sym = live_snap
        .focus_symbol
        .as_deref()
        .and_then(canonical_halal_symbol)
        .map(str::to_string);
    let doing_headline = clean_ui_text(&live_snap.doing_headline);
    let doing_detail = clean_ui_text(&live_snap.doing_detail);
    let next_action_when = clean_ui_text(&live_snap.next_action_when);
    let chips: Vec<String> = live_snap.chips.iter().map(|c| clean_ui_text(c)).collect();
    let updated_utc = format_iso_utc_ms(now_ms);

    json!({
        "activity_kind": live_snap.activity_kind.as_str(),
        "activityKind": live_snap.activity_kind.as_str(),
        "activity_label": live_snap.activity_kind.display_label(),
        "focus_symbol": focus_sym,
        "focusSymbol": focus_sym,
        "watching": watching_json,
        "doing_headline": doing_headline,
        "doingHeadline": doing_headline,
        "doing_detail": doing_detail,
        "doingDetail": doing_detail,
        "headline": doing_headline,
        "chips": chips,
        "next_check_secs": live_snap.next_check_secs,
        "nextCheckSecs": live_snap.next_check_secs,
        "bar_close_secs": live_snap.bar_close_secs,
        "barCloseSecs": live_snap.bar_close_secs,
        "next_action_when": next_action_when,
        "nextActionWhen": next_action_when,
        "updated_at_utc": updated_utc,
        "updatedAtUtc": updated_utc,
        "events": events_json
    })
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

const HISTORY_REFRESH_INTERVAL_MS: i64 = 30 * 60 * 1_000;

fn build_situational_coin_inputs(st: &AppInner) -> Vec<SituationalCoinInput> {
    APPROVED_COINS
        .iter()
        .map(|&sym| {
            let (price, chg_24h_pct, floor_price, target_price) = match st.quotes.get(sym) {
                Some(q) => (
                    (q.price_micro as f64) / 1_000_000.0,
                    q.chg_pct,
                    q.floor_usd,
                    q.target_usd,
                ),
                None => (0.0, 0.0, 0.0, 0.0),
            };
            let held = st.holdings.iter().find(|h| h.sym == sym && h.qty > 0.0);
            let held_qty = held.map(|h| h.qty).unwrap_or(0.0);
            let cost_basis_usd = held.map(|h| h.cost_basis_usd).unwrap_or(0.0);
            let avg_entry_price = if held_qty > 1e-12 && cost_basis_usd > 0.0 {
                cost_basis_usd / held_qty
            } else {
                price
            };
            SituationalCoinInput {
                symbol: sym.to_string(),
                price,
                chg_24h_pct,
                is_held: held_qty > 0.0,
                held_qty,
                cost_basis_usd,
                avg_entry_price,
                floor_price,
                target_price,
            }
        })
        .collect()
}

fn build_decision_cycle_json(rep: &DecisionCycleReport, now_ms: i64) -> Value {
    let live = rep.with_now(now_ms.max(1) as u64);
    let decided_utc = format_iso_utc_ms(live.decided_at_ms as i64);
    let next_utc = format_iso_utc_ms(live.next_decision_at_ms as i64);
    let old_hist_clean = clean_ui_text(&live.old_history_summary);
    let full_mkt_clean = clean_ui_text(&live.full_market_summary);
    let cur_sit_clean = clean_ui_text(&live.current_situation_summary);

    let mut fmc_clean = live.full_market_check.clone();
    fmc_clean.market_posture = clean_ui_text(&fmc_clean.market_posture);
    fmc_clean.summary = clean_ui_text(&fmc_clean.summary);

    let mut profiles_clean = BTreeMap::new();
    for (k, mut p) in live.historical_profiles.clone() {
        p.regime_label = clean_ui_text(&p.regime_label);
        p.old_history_note = clean_ui_text(&p.old_history_note);
        profiles_clean.insert(k, p);
    }

    let coin_decisions_clean: Vec<Value> = live
        .coin_decisions
        .iter()
        .map(|c| {
            let sub = clean_ui_text(&c.sub_status);
            let hist_note = clean_ui_text(&c.old_history_note);
            let flow_note = clean_ui_text(&c.market_flow_note);
            let reason = clean_ui_text(&c.reason);
            json!({
                "symbol": c.symbol,
                "sym": c.symbol,
                "name": c.name,
                "decision": c.decision,
                "sub_status": sub,
                "subStatus": sub,
                "readiness_pct": c.readiness_pct,
                "readinessPct": c.readiness_pct,
                "price": c.price,
                "chg_pct": c.chg_pct,
                "chgPct": c.chg_pct,
                "is_held": c.is_held,
                "isHeld": c.is_held,
                "floor_price": c.floor_price,
                "floorPrice": c.floor_price,
                "target_price": c.target_price,
                "targetPrice": c.target_price,
                "spread_pct": c.spread_pct,
                "spreadPct": c.spread_pct,
                "taker_buy_pct": c.taker_buy_pct,
                "takerBuyPct": c.taker_buy_pct,
                "old_history_note": hist_note,
                "oldHistoryNote": hist_note,
                "market_flow_note": flow_note,
                "marketFlowNote": flow_note,
                "reason": reason
            })
        })
        .collect();

    let mut m = serde_json::Map::with_capacity(32);
    m.insert("cycle_id".to_string(), json!(live.cycle_id));
    m.insert("cycleId".to_string(), json!(live.cycle_id));
    m.insert(
        "decision_interval_secs".to_string(),
        json!(live.decision_interval_secs.max(DECISION_INTERVAL_SECS)),
    );
    m.insert(
        "decisionIntervalSecs".to_string(),
        json!(live.decision_interval_secs.max(DECISION_INTERVAL_SECS)),
    );
    m.insert("decided_at_ms".to_string(), json!(live.decided_at_ms));
    m.insert("decidedAtMs".to_string(), json!(live.decided_at_ms));
    m.insert("decided_at_utc".to_string(), json!(decided_utc));
    m.insert("decidedAtUtc".to_string(), json!(decided_utc));
    m.insert("next_decision_at_ms".to_string(), json!(live.next_decision_at_ms));
    m.insert("nextDecisionAtMs".to_string(), json!(live.next_decision_at_ms));
    m.insert("next_decision_at_utc".to_string(), json!(next_utc));
    m.insert("nextDecisionAtUtc".to_string(), json!(next_utc));
    m.insert(
        "next_decision_in_secs".to_string(),
        json!(live.next_decision_in_secs),
    );
    m.insert(
        "nextDecisionInSecs".to_string(),
        json!(live.next_decision_in_secs),
    );
    m.insert("portfolio_decision".to_string(), json!(live.portfolio_decision));
    m.insert("portfolioDecision".to_string(), json!(live.portfolio_decision));
    m.insert("buy_symbols".to_string(), json!(live.buy_symbols));
    m.insert("sell_symbols".to_string(), json!(live.sell_symbols));
    m.insert(
        "hold_position_symbols".to_string(),
        json!(live.hold_position_symbols),
    );
    m.insert(
        "hold_cash_symbols".to_string(),
        json!(live.hold_cash_symbols),
    );
    m.insert("old_history_summary".to_string(), json!(old_hist_clean));
    m.insert("oldHistorySummary".to_string(), json!(old_hist_clean));
    m.insert("full_market_summary".to_string(), json!(full_mkt_clean));
    m.insert("fullMarketSummary".to_string(), json!(full_mkt_clean));
    m.insert("current_situation_summary".to_string(), json!(cur_sit_clean));
    m.insert("currentSituationSummary".to_string(), json!(cur_sit_clean));
    m.insert("full_market_check".to_string(), json!(fmc_clean));
    m.insert("fullMarketCheck".to_string(), json!(fmc_clean));
    m.insert("live_microstructure".to_string(), json!(live.live_microstructure));
    m.insert("liveMicrostructure".to_string(), json!(live.live_microstructure));
    m.insert("historical_profiles".to_string(), json!(profiles_clean));
    m.insert("historicalProfiles".to_string(), json!(profiles_clean));
    m.insert("coin_decisions".to_string(), Value::Array(coin_decisions_clean.clone()));
    m.insert("coinDecisions".to_string(), Value::Array(coin_decisions_clean));
    Value::Object(m)
}

fn hydrate_cached_history_into_aras(store: &SqliteStore, aras: &mut Aras) -> i64 {
    let mut min_ts: Option<i64> = None;
    let mut d1_count = 0usize;
    if let Ok(all_1d) = store.load_all_historical_bars("1d") {
        for (sym, (ts, bars)) in all_1d {
            if !bars.is_empty() && aras.ingest_historical_bars(&sym, "1d", &bars) > 0 {
                d1_count += 1;
                min_ts = Some(min_ts.map_or(ts, |prev| prev.min(ts)));
            }
        }
    }
    if let Ok(all_4h) = store.load_all_historical_bars("4h") {
        for (sym, (ts, bars)) in all_4h {
            if !bars.is_empty() && aras.ingest_historical_bars(&sym, "4h", &bars) > 0 {
                min_ts = Some(min_ts.map_or(ts, |prev| prev.min(ts)));
            }
        }
    }
    if d1_count >= APPROVED_COINS.len() {
        min_ts.unwrap_or(0)
    } else {
        0
    }
}

fn seed_dummy_historical_and_microstructure(
    store: &SqliteStore,
    aras: &mut Aras,
    quotes: &BTreeMap<String, CoinQuote>,
    now_ms: i64,
) {
    let ts_ms = now_ms.max(1) as u64;
    let was_paused = aras.autonomy_paused;
    aras.autonomy_paused = true;

    for (idx, &sym) in APPROVED_COINS.iter().enumerate() {
        let Some(q) = quotes.get(sym) else {
            continue;
        };
        let px = ((q.price_micro as f64) / 1_000_000.0).max(0.05);
        let drift_daily = (q.chg_pct / 100.0) * 0.22;

        // 90 daily (`1d`) bars of real-scale 90d history.
        let mut bars_1d = Vec::with_capacity(90);
        for d in 0..90_u64 {
            let rem = 90 - d;
            let close_t = ts_ms.saturating_sub(rem * 86_400_000);
            let wave = (((d as f64) * 0.19 + (idx as f64) * 0.7).sin()) * 0.035;
            let trend = -drift_daily * (rem as f64) * 0.35;
            let c = (px * (1.0 + trend + wave)).max(0.02);
            let o = (c * (1.0 - drift_daily * 0.2)).max(0.02);
            bars_1d.push(Bar {
                open_time_ms: close_t.saturating_sub(86_399_999),
                close_time_ms: close_t,
                open: o,
                high: o.max(c) * 1.014,
                low: o.min(c) * 0.986,
                close: c,
                volume: 950.0 + (idx as f64) * 140.0 + (d as f64) * 4.5,
            });
        }

        // 180 `4h` bars (~30 days of medium-horizon regime structure).
        let mut bars_4h = Vec::with_capacity(180);
        for h in 0..180_u64 {
            let rem = 180 - h;
            let close_t = ts_ms.saturating_sub(rem * 14_400_000);
            let wave = (((h as f64) * 0.14 + (idx as f64) * 0.5).sin()) * 0.016;
            let trend = -(q.chg_pct / 100.0) * (rem as f64) * 0.012;
            let c = (px * (1.0 + trend + wave)).max(0.02);
            let o = (c * 0.9985).max(0.02);
            bars_4h.push(Bar {
                open_time_ms: close_t.saturating_sub(14_399_999),
                close_time_ms: close_t,
                open: o,
                high: o.max(c) * 1.006,
                low: o.min(c) * 0.994,
                close: c,
                volume: 240.0 + (idx as f64) * 35.0 + (h % 24) as f64 * 3.0,
            });
        }

        // 120 `5m` bars (10 hours of fine intrabar cycle structure: `10m = 2 x 5m`).
        let mut bars_5m = Vec::with_capacity(120);
        for m in 0..120_u64 {
            let rem = 120 - m;
            let close_t = ts_ms.saturating_sub(rem * 300_000);
            let wave = (((m as f64) * 0.27 + (idx as f64) * 0.9).sin()) * 0.0022;
            let c = (px * (1.0 - (q.chg_pct / 100.0) * (rem as f64 / 288.0) + wave)).max(0.02);
            let o = (c * 0.9996).max(0.02);
            bars_5m.push(Bar {
                open_time_ms: close_t.saturating_sub(299_999),
                close_time_ms: close_t,
                open: o,
                high: o.max(c) * 1.0014,
                low: o.min(c) * 0.9986,
                close: c,
                volume: 42.0 + (idx as f64) * 9.0 + (m % 12) as f64 * 2.0,
            });
        }

        let _ = store.save_historical_bars(sym, "1d", now_ms, &bars_1d);
        let _ = store.save_historical_bars(sym, "4h", now_ms, &bars_4h);
        let _ = aras.ingest_historical_context(sym, &bars_1d, &bars_4h, &bars_5m);

        let pair = format!("{sym}USDT");
        if aras.bars.get(&pair).map(Vec::len).unwrap_or(0) < 24 {
            for k in 0..32_u64 {
                let rem = 32 - k;
                let close_t = ts_ms.saturating_sub(rem * 900_000);
                let wave = (((k as f64) * 0.29 + (idx as f64) * 0.6).sin()) * 0.0028;
                let c = (px * (1.0 - (q.chg_pct / 100.0) * (rem as f64 / 96.0) + wave)).max(0.02);
                aras.on_bar(
                    &pair,
                    Bar {
                        open_time_ms: close_t.saturating_sub(899_999),
                        close_time_ms: close_t,
                        open: c * 0.9994,
                        high: c * 1.0016,
                        low: c * 0.9984,
                        close: c,
                        volume: 115.0 + (idx as f64) * 14.0 + (k as f64) * 2.5,
                    },
                );
            }
        }

        let tbr = (0.50 + (q.chg_pct * 0.028)).clamp(0.34, 0.68);
        let tbz = (q.chg_pct * 0.42).clamp(-2.2, 2.6);
        let spread_pct = if sym == "BTC" || sym == "ETH" || sym == "PAXG" {
            0.01
        } else {
            0.03
        };
        let trades = 420_u64 + (idx as u64) * 65;
        aras.on_live_microstructure_detail(&pair, tbr, tbz, trades, spread_pct, ts_ms);
    }

    aras.autonomy_paused = was_paused;
}

/// Computes `(wallet_equity_micro, conservative_cap_equity_micro)` where `wallet_equity_micro`
/// is real Spot wallet cash + marked Halal holdings, and `conservative_cap_equity_micro` is
/// `min(wallet_equity_micro, accounting_equity_micro)` whenever accounting equity is non-zero
/// (preventing quarantined inflows or unclassified outflows from inflating reserve/per-coin caps).
fn wallet_and_conservative_equity_micro(st: &AppInner) -> (i64, i64) {
    let holdings_micro: i64 = st
        .holdings
        .iter()
        .filter(|h| h.qty > 0.0 && h.value_usd.is_finite() && h.value_usd > 0.0)
        .map(|h| (h.value_usd * 1_000_000.0).round() as i64)
        .fold(0_i64, i64::saturating_add);
    let wallet_eq = st.cash_micro.max(0).saturating_add(holdings_micro);
    let accounting_eq = st
        .net_capital_micro
        .saturating_add(st.trading_profit_micro)
        .max(0);
    let conservative_eq = if accounting_eq > 0 && wallet_eq > 0 {
        wallet_eq.min(accounting_eq)
    } else {
        wallet_eq
    };
    (wallet_eq, conservative_eq)
}

/// Evaluates an explicit 10-minute (`600s`) situational `HOLD / BUY / SELL` cycle across all 9
/// Halal coins and commits the cycle row + journal + slab to SQLite WAL BEFORE any network I/O.
fn run_situational_decision_cycle_on_inner(
    st: &mut AppInner,
    api_connected: bool,
    now_ms: i64,
) -> DecisionCycleReport {
    let coin_inputs = build_situational_coin_inputs(st);
    let cash_usd = (st.cash_micro.max(0) as f64) / 1_000_000.0;
    let (_, equity_micro) = wallet_and_conservative_equity_micro(st);
    let equity_usd = (equity_micro.max(0) as f64) / 1_000_000.0;
    let rep = st.aras.evaluate_situational_cycle(
        now_ms.max(1) as u64,
        api_connected,
        cash_usd,
        equity_usd,
        &coin_inputs,
    );
    for cd in &rep.coin_decisions {
        if let Some(q) = st.quotes.get_mut(&cd.symbol) {
            q.signal = cd.readiness_pct;
            if cd.floor_price > 0.0 {
                q.floor_usd = cd.floor_price;
            }
            if cd.target_price > 0.0 {
                q.target_usd = cd.target_price;
            }
        }
    }
    let payload_raw = serde_json::to_string(&rep).unwrap_or_default();
    let _ = st.store.upsert_decision_cycle(&DecisionCycleRow {
        era: st.era.clone(),
        cycle_id: rep.cycle_id,
        decided_ts_ms: rep.decided_at_ms as i64,
        portfolio_decision: rep.portfolio_decision.clone(),
        old_history_summary: clean_ui_text(&rep.old_history_summary),
        full_market_summary: clean_ui_text(&rep.full_market_summary),
        current_situation_summary: clean_ui_text(&rep.current_situation_summary),
        payload_json: payload_raw,
    });
    persist_inner(st);
    rep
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

    let now_ms = now_unix_ms();
    let server_time_utc = format_iso_utc_ms(now_ms);
    let hijri = compute_hijri_calendar(now_ms);
    let hijri_cycle_label = format!("{} AH", hijri.year);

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
        &hijri_cycle_label,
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
        let px_fmt = format_micro_usd(q.price_micro);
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
        format!("{prefix} · {} {px_fmt}", q.sym)
    } else {
        match st.venue {
            VenueMode::Live => "Live · Connecting feed".to_string(),
            VenueMode::Testnet => "Testnet · Connecting feed".to_string(),
        }
    };

    let mut ws_out = st.workspace.clone();
    mirror_prefs_into_workspace(&mut ws_out, &st.prefs, st.aras.autonomy_paused);

    let live_activity_json = build_live_activity_json(st, api_key_connected, now_ms);
    let cal_status_json =
        build_calibration_status_json(st.aras.calibration_status(), st.last_clock_offset_ms);
    let decision_cycle_json = st
        .aras
        .latest_decision_cycle(now_ms.max(1) as u64)
        .map(|rep| build_decision_cycle_json(&rep, now_ms))
        .or_else(|| {
            st.store
                .latest_decision_cycle(&st.era)
                .ok()
                .flatten()
                .and_then(|row| serde_json::from_str::<DecisionCycleReport>(&row.payload_json).ok())
                .map(|rep| build_decision_cycle_json(&rep, now_ms))
        })
        .unwrap_or(Value::Null);
    let notifications_list = st.store.list_notifications(false, 80).unwrap_or_default();
    let unread_count = st.store.unread_notifications_count().unwrap_or(0);

    let portfolio_val = json!({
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
    });
    let flows_val = json!({
        "hasQuarantined": quarantined.is_some(),
        "quarantinedFlowId": quarantined.map(|f| f.flow_id.clone()),
        "extraDepositUsd": (st.extra_dep_micro as f64) / 1_000_000.0,
        "lastLabel": clean_ui_text(&st.last_flow_label),
        "items": flow_items
    });
    let atoms_count = st.aras.flow.atlas.atoms.len();
    let learning_val = json!({
        "atoms": atoms_count,
        "atomsMinted": atoms_count,
        "atoms_minted": atoms_count,
        "outcomesMatured": st.aras.outcomes_matured,
        "outcomes_matured": st.aras.outcomes_matured,
        "plasticUpdates": st.aras.flow.plastic_updates,
        "plastic_updates": st.aras.flow.plastic_updates,
        "microSignals": st.news.micro_signal_count,
        "mesoEdges": st.news.meso_edge_count,
        "macroUpdates": st.news.macro_updates
    });

    let mut root = serde_json::Map::with_capacity(48);
    root.insert("era".to_string(), json!(st.era));
    root.insert("venue".to_string(), json!(venue_str(st.venue)));
    root.insert("tickSeq".to_string(), json!(st.tick_seq));
    root.insert("tickerLabel".to_string(), json!(ticker_label));
    root.insert("server_time_utc".to_string(), json!(server_time_utc));
    root.insert("serverTimeUtc".to_string(), json!(server_time_utc));
    root.insert("server_time_ms".to_string(), json!(now_ms));
    root.insert("serverTimeMs".to_string(), json!(now_ms));
    root.insert("hijri_calendar".to_string(), json!(hijri));
    root.insert("hijriCalendar".to_string(), json!(hijri));
    root.insert("user_name".to_string(), json!(st.prefs.user_name));
    root.insert("userName".to_string(), json!(st.prefs.user_name));
    root.insert("card_order".to_string(), json!(st.prefs.card_order));
    root.insert("cardOrder".to_string(), json!(st.prefs.card_order));
    root.insert("collapsed_groups".to_string(), json!(st.prefs.collapsed_groups));
    root.insert("collapsedGroups".to_string(), json!(st.prefs.collapsed_groups));
    root.insert("prefs".to_string(), json!(st.prefs));
    root.insert("apiKeyConnected".to_string(), json!(api_key_connected));
    root.insert("hasTestnetKey".to_string(), json!(vault_summary.has_testnet_key));
    root.insert("hasLiveKey".to_string(), json!(vault_summary.has_live_key));
    root.insert("maskedKeyHint".to_string(), json!(masked_key_hint));
    root.insert("testnetMaskedHint".to_string(), json!(vault_summary.testnet_masked_hint));
    root.insert("liveMaskedHint".to_string(), json!(vault_summary.live_masked_hint));
    root.insert("ipMonitoringRequired".to_string(), json!(st.venue == VenueMode::Live));
    root.insert("telegramConnected".to_string(), json!(vault_summary.telegram_connected));
    root.insert("telegramChatHint".to_string(), json!(vault_summary.telegram_chat_hint));
    root.insert("calibration".to_string(), json!(st.calibration));
    root.insert("calibration_status".to_string(), cal_status_json.clone());
    root.insert("calibrationStatus".to_string(), cal_status_json);
    root.insert("decision_cycle".to_string(), decision_cycle_json.clone());
    root.insert("decisionCycle".to_string(), decision_cycle_json);
    root.insert("engine".to_string(), build_engine_json(st, api_key_connected));
    root.insert("portfolio".to_string(), portfolio_val);
    root.insert("live_activity".to_string(), live_activity_json.clone());
    root.insert("liveActivity".to_string(), live_activity_json.clone());
    root.insert("activity".to_string(), live_activity_json);
    root.insert("notifications".to_string(), json!(notifications_list));
    root.insert("unread_notifications_count".to_string(), json!(unread_count));
    root.insert("unreadNotificationsCount".to_string(), json!(unread_count));
    root.insert("flows".to_string(), flows_val);
    root.insert("coins".to_string(), Value::Array(coins_json));
    // Real equity history series from SQLite WAL (downsampled evenly up to 48 points, preserving first & last).
    let raw_eq = st.store.list_equity_curve(&st.era, 600).unwrap_or_default();
    let equity_curve_json: Vec<Value> = if raw_eq.len() > 48 {
        let step = (raw_eq.len() - 1) as f64 / 47.0;
        (0..48)
            .map(|i| {
                let idx = ((i as f64) * step).round() as usize;
                let r = &raw_eq[idx.min(raw_eq.len() - 1)];
                json!({
                    "tsMs": r.ts_ms,
                    "equityUsd": (r.equity_micro as f64) / 1_000_000.0,
                    "netCapitalUsd": (r.net_capital_micro as f64) / 1_000_000.0
                })
            })
            .collect()
    } else {
        raw_eq
            .iter()
            .map(|r| {
                json!({
                    "tsMs": r.ts_ms,
                    "equityUsd": (r.equity_micro as f64) / 1_000_000.0,
                    "netCapitalUsd": (r.net_capital_micro as f64) / 1_000_000.0
                })
            })
            .collect()
    };

    // Real rolling forecast calibration history from SQLite `journal_log` (consumer-safe keys, no plumbing labels).
    let raw_outcomes = st.store.list_outcome_journal(&st.era, 180).unwrap_or_default();
    let mut parsed_out: Vec<(i64, f64, f64, f64, f64, bool)> = Vec::with_capacity(raw_outcomes.len());
    for entry in &raw_outcomes {
        if let Some(v) = entry.data.as_ref() {
            let rn = v.get("realized_net_bps").and_then(|x| x.as_f64());
            let pn = v.get("final_pred_bps").and_then(|x| x.as_f64());
            let pu = v.get("p_up_net").and_then(|x| x.as_f64());
            if let (Some(rn), Some(pn), Some(pu)) = (rn, pn, pu) {
                let y = if rn > 0.0 { 1.0 } else { 0.0 };
                let score = (pu - y) * (pu - y);
                let err_abs = (pn - rn).abs();
                let dir_ok = v
                    .get("correct_direction")
                    .and_then(|x| x.as_bool())
                    .unwrap_or((pn > 0.0) == (rn > 0.0));
                parsed_out.push((entry.ts_ms as i64, rn, pn, score, err_abs, dir_ok));
            }
        }
    }
    let out_n = parsed_out.len();
    let pos_forecasts = parsed_out.iter().filter(|x| x.2 > 0.0).count();
    let hit_count = parsed_out.iter().filter(|x| x.5).count();
    let pos_realized = parsed_out.iter().filter(|x| x.1 > 0.0).count();
    let base_rate = if out_n > 0 { pos_realized as f64 / out_n as f64 } else { 0.5 };
    let base_align = if out_n > 0 {
        parsed_out
            .iter()
            .map(|x| {
                let y = if x.1 > 0.0 { 1.0 } else { 0.0 };
                (base_rate - y) * (base_rate - y)
            })
            .sum::<f64>()
            / out_n as f64
    } else {
        0.25
    };
    let avg_align = if out_n > 0 {
        parsed_out.iter().map(|x| x.3).sum::<f64>() / out_n as f64
    } else {
        0.25
    };
    let avg_err_abs = if out_n > 0 {
        parsed_out.iter().map(|x| x.4).sum::<f64>() / out_n as f64
    } else {
        0.0
    };
    let win = 16usize;
    let rolling_all: Vec<Value> = (0..out_n)
        .map(|i| {
            let lo = i.saturating_sub(win - 1);
            let slice = &parsed_out[lo..=i];
            let m = slice.len().max(1) as f64;
            let a = slice.iter().map(|x| x.3).sum::<f64>() / m;
            let e = slice.iter().map(|x| x.4).sum::<f64>() / m;
            json!({
                "idx": i + 1,
                "tsMs": parsed_out[i].0,
                "alignmentScore": (a * 10000.0).round() / 10000.0,
                "errorAbs": (e * 100.0).round() / 100.0
            })
        })
        .collect();
    let rolling_sampled: Vec<Value> = if rolling_all.len() > 28 {
        let step = (rolling_all.len() - 1) as f64 / 27.0;
        (0..28)
            .map(|i| rolling_all[((i as f64) * step).round() as usize].clone())
            .collect()
    } else {
        rolling_all
    };
    let learning_history_json = json!({
        "count": out_n,
        "positiveForecasts": pos_forecasts,
        "hitRatePct": if out_n > 0 { (hit_count as f64 / out_n as f64 * 1000.0).round() / 10.0 } else { 0.0 },
        "avgAlignmentScore": (avg_align * 10000.0).round() / 10000.0,
        "baseAlignmentScore": (base_align * 10000.0).round() / 10000.0,
        "avgErrorAbs": (avg_err_abs * 100.0).round() / 100.0,
        "rolling": rolling_sampled
    });

    // Deduped fills list for single-source-of-truth Trades badge & rows
    let raw_fills = st.store.list_fills(&st.era, 40).unwrap_or_default();
    let recent_fills_json: Vec<Value> = raw_fills
        .iter()
        .map(|f| {
            let base = f.symbol.strip_suffix("USDT").unwrap_or(&f.symbol);
            json!({
                "fillId": f.fill_id,
                "tsMs": f.ts_ms,
                "sym": base,
                "side": f.side,
                "qty": (f.qty_micro as f64) / 1_000_000.0,
                "price": (f.price_micro as f64) / 1_000_000.0,
                "usd": (f.gross_micro as f64) / 1_000_000.0,
                "feeUsd": (f.fee_micro as f64) / 1_000_000.0,
                "reason": clean_ui_text(&f.reason),
                "isCurrentSession": f.client_order_id.is_some()
                    || f.reason.starts_with("Calibrated Halal")
                    || f.reason.starts_with("Synced exchange")
            })
        })
        .collect();

    root.insert("equityCurve".to_string(), Value::Array(equity_curve_json));
    root.insert("learningHistory".to_string(), learning_history_json);
    root.insert("recentFills".to_string(), Value::Array(recent_fills_json));
    root.insert("months".to_string(), Value::Object(months_map));
    root.insert("zakat".to_string(), json!(zakat_rep));
    root.insert("learning".to_string(), learning_val);
    root.insert("workspace".to_string(), ws_out);
    root.insert("outboundIp".to_string(), json!(st.outbound_ip));
    root.insert("v1Migrated".to_string(), json!(st.v1_migrated));
    root.insert("update".to_string(), update_val);
    Value::Object(root)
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
    mirror_prefs_into_workspace(&mut st.workspace, &st.prefs, st.aras.autonomy_paused);
    let _ = st.store.save_workspace_prefs(&st.prefs);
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
    if let Ok(floors_val) = serde_json::to_value(&st.held_floors) {
        let _ = st.store.set_kv(&format!("held_floors:{}", st.era), &floors_val);
    }
    if let Ok(halted_val) = serde_json::to_value(&st.halted_order_symbols) {
        let _ = st
            .store
            .set_kv(&format!("halted_orders:{}", st.era), &halted_val);
    }
    if let Ok(cal_val) = serde_json::to_value(&st.calibration) {
        let _ = st
            .store
            .set_kv(&format!("calibration:{}", st.era), &cal_val);
    }
}

fn load_era_state_into_inner(st: &mut AppInner, era: &str, venue_has_key: bool) {
    if st.aras.bars_1d.is_empty() {
        let cached_ts = hydrate_cached_history_into_aras(&st.store, &mut st.aras);
        if cached_ts > 0 {
            st.last_history_refresh_ms = cached_ts;
        }
    }

    if !venue_has_key && !st.v1_migrated && !st.seed_dummy_qa {
        st.net_capital_micro = 0;
        st.trading_profit_micro = 0;
        st.cash_micro = 0;
        st.extra_dep_micro = 0;
        st.purification_due_micro = 0;
        st.elapsed_lunar_days = 0;
        st.last_flow_label.clear();
        st.holdings.clear();
        st.held_floors.clear();
        st.halted_order_symbols.clear();
        st.calibration = CalibrationState::uncalibrated();
        st.reconciler = ThreeTierReconciler::new(1);
        let _ = run_situational_decision_cycle_on_inner(st, false, now_unix_ms());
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
    st.held_floors = st
        .store
        .get_kv(&format!("held_floors:{era}"))
        .ok()
        .flatten()
        .and_then(|v| serde_json::from_value::<BTreeMap<String, f64>>(v).ok())
        .unwrap_or_default();
    st.halted_order_symbols = st
        .store
        .get_kv(&format!("halted_orders:{era}"))
        .ok()
        .flatten()
        .and_then(|v| serde_json::from_value::<BTreeMap<String, HaltedOrderRecord>>(v).ok())
        .unwrap_or_default();
    if let Some(saved_cycle) = st
        .store
        .latest_decision_cycle(era)
        .ok()
        .flatten()
        .and_then(|row| serde_json::from_str::<DecisionCycleReport>(&row.payload_json).ok())
    {
        st.aras.next_decision_cycle_id = st
            .aras
            .next_decision_cycle_id
            .max(saved_cycle.cycle_id.saturating_add(1));
        st.aras.last_decision_cycle = Some(saved_cycle);
    } else {
        let _ = run_situational_decision_cycle_on_inner(
            st,
            venue_has_key || st.seed_dummy_qa,
            now_unix_ms(),
        );
    }
}

fn step_simulation_tick(st: &mut AppInner) {
    let ts_ms = now_unix_ms().max(1) as u64;
    let t_obs = (st.tick_seq.saturating_add(1)) as f64;
    for (idx, sym) in APPROVED_COINS.iter().enumerate() {
        let pair = format!("{sym}USDT");
        let chg = st.quotes.get(*sym).map(|q| q.chg_pct).unwrap_or(0.0);
        let tbr = (0.50 + chg * 0.025 + (t_obs * 0.21 + idx as f64).sin() * 0.04).clamp(0.28, 0.72);
        let tbz = (chg * 0.35 + (t_obs * 0.17 + idx as f64 * 0.8).cos() * 0.55).clamp(-3.0, 3.0);
        let spread_pct = if *sym == "BTC" || *sym == "ETH" || *sym == "PAXG" {
            0.01
        } else {
            0.03
        };
        let trade_cnt = 390_u64 + (idx as u64) * 58 + ((st.tick_seq % 19) * 7);
        st.aras
            .on_live_microstructure_detail(&pair, tbr, tbz, trade_cnt, spread_pct, ts_ms);
    }

    if st.aras.autonomy_paused {
        if st.aras.is_situational_cycle_due(ts_ms) {
            let _ = run_situational_decision_cycle_on_inner(st, true, ts_ms as i64);
        }
        return;
    }
    st.tick_seq = st.tick_seq.saturating_add(1);
    st.last_cycle_ms = now_unix_ms();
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
    if st.aras.is_situational_cycle_due(ts_ms) {
        let _ = run_situational_decision_cycle_on_inner(st, true, ts_ms as i64);
    } else if st.tick_seq % 5 == 0 {
        persist_inner(st);
    }
}

/// Applies live market snapshots to `AppInner` quotes, feeds live order-flow & spread microstructure
/// (`on_live_microstructure_detail`) plus `5m` and strictly new closed `15m` bars into `Aras`
/// across all 9 approved Halal coins (preserving passive observation even while paused!), and marks live holdings.
fn apply_market_snapshots_to_inner(
    st: &mut AppInner,
    snaps: &[ApprovedCoinMarketSnapshot],
    warmup_only: bool,
    venue_connected: bool,
) {
    let now_poll = now_unix_ms();
    let ts_u64 = now_poll.max(1) as u64;

    // 1. Feed live microstructure (`taker_buy_ratio`, `trade_burst_z`, `trade_count`, `spread_pct`)
    // and `5m` intrabar klines across all 9 approved Halal coins on every 20s poll.
    for snap in snaps {
        let spread_pct = (snap.spread_bps / 100.0).clamp(0.0, 5.0);
        st.aras.on_live_microstructure_detail(
            &snap.pair,
            snap.taker_buy_ratio,
            snap.trade_burst_z,
            snap.latest_trade_count,
            spread_pct,
            ts_u64,
        );
        let bars_5m_src = if !snap.closed_bars_5m.is_empty() {
            &snap.closed_bars_5m
        } else {
            &snap.bars_5m
        };
        if !bars_5m_src.is_empty() {
            st.aras.ingest_historical_bars(&snap.sym, "5m", bars_5m_src);
        }
    }

    // 2. Collect strictly new closed 15m bars across all approved symbols and sort chronologically.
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

    for (pair, bar) in new_closed_bars {
        let _ = st.aras.on_bar(&pair, bar);
    }

    if warmup_only {
        st.aras.autonomy_paused = was_paused;
    }

    for snap in snaps {
        let sig = st
            .aras
            .last_decision_cycle
            .as_ref()
            .and_then(|cy| cy.coin_decisions.iter().find(|c| c.symbol == snap.sym))
            .map(|c| c.readiness_pct)
            .unwrap_or_else(|| {
                compute_coin_signal(&st.aras, &snap.sym, snap.change_24h_pct, &snap.bars)
            });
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

    // Anchor protective floors for held Spot positions: first floor = market-derived ATR floor at
    // the time the position is first seen, then ratchet up only (never follow a falling price down).
    {
        let held_syms: Vec<String> = st
            .holdings
            .iter()
            .filter(|h| h.qty > 0.0)
            .map(|h| h.sym.clone())
            .collect();
        st.held_floors.retain(|sym, _| held_syms.contains(sym));
        for sym in &held_syms {
            let Some(q) = st.quotes.get(sym) else {
                continue;
            };
            let market_floor = q.floor_usd;
            if !(market_floor.is_finite() && market_floor > 0.0) {
                continue;
            }
            let anchored = match st.held_floors.get(sym).copied() {
                Some(prev) if prev > 0.0 => prev.max(market_floor),
                _ => market_floor,
            };
            st.held_floors.insert(sym.clone(), anchored);
            if let Some(qm) = st.quotes.get_mut(sym) {
                qm.floor_usd = anchored;
            }
        }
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
    st.last_market_poll_ms = now_poll;
    if !was_paused && venue_connected {
        st.last_cycle_ms = now_poll;
    }
}

/// Refreshes 90-day (`1d`) and 30-day (`4h`) Old History across all 9 approved Halal coins
/// on startup/calibration and every 30 minutes without holding any `Mutex` across network I/O.
async fn refresh_historical_context_if_needed(
    state: &SharedState,
    venue: VenueMode,
    force: bool,
) {
    let needs_fetch = {
        let mut st = state.inner.lock().unwrap_or_else(|e| e.into_inner());
        if st.seed_dummy_qa {
            return;
        }
        if st.aras.bars_1d.is_empty() {
            let inner_ref: &mut AppInner = &mut st;
            let cached_ts =
                hydrate_cached_history_into_aras(&inner_ref.store, &mut inner_ref.aras);
            if cached_ts > 0 {
                st.last_history_refresh_ms = cached_ts;
            }
        }
        let now_ms = now_unix_ms();
        force
            || st.aras.bars_1d.len() < APPROVED_COINS.len()
            || st.aras.bars_4h.len() < APPROVED_COINS.len()
            || st.last_history_refresh_ms <= 0
            || now_ms.saturating_sub(st.last_history_refresh_ms) >= HISTORY_REFRESH_INTERVAL_MS
    };

    if !needs_fetch {
        return;
    }

    if let Ok(contexts) = fetch_approved_historical_context(venue).await {
        let mut st = state.inner.lock().unwrap_or_else(|e| e.into_inner());
        let now_ms = now_unix_ms();
        for ctx in contexts.values() {
            if !ctx.daily_1d_bars.is_empty() {
                let _ = st.store.save_historical_bars(
                    &ctx.sym,
                    "1d",
                    ctx.fetched_ts_ms,
                    &ctx.daily_1d_bars,
                );
                st.aras
                    .ingest_historical_bars(&ctx.sym, "1d", &ctx.daily_1d_bars);
            }
            if !ctx.four_hour_4h_bars.is_empty() {
                let _ = st.store.save_historical_bars(
                    &ctx.sym,
                    "4h",
                    ctx.fetched_ts_ms,
                    &ctx.four_hour_4h_bars,
                );
                st.aras
                    .ingest_historical_bars(&ctx.sym, "4h", &ctx.four_hour_4h_bars);
            }
        }
        if !contexts.is_empty() {
            st.last_history_refresh_ms = now_ms;
        }
    }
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
        if st.venue == venue && st.calibration.status != "ready" {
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
    let mkt_fut = fetch_approved_market_snapshots_full(venue, 120, 288);
    let hist_fut = refresh_historical_context_if_needed(state, venue, false);
    let trd_fut = fetch_all_approved_recent_trades(
        venue,
        creds.api_key(),
        creds.api_secret(),
        &prev_cursors,
        50,
    );

    let (acc_res, mkt_res, _, trd_res) = tokio::join!(acc_fut, mkt_fut, hist_fut, trd_fut);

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
    let trades_reconciled_cleanly = trd_res.is_ok();
    let (new_fills, next_cursors): (Vec<ExchangeTradeFill>, BTreeMap<String, u64>) =
        trd_res.unwrap_or_else(|_| (Vec::new(), prev_cursors));

    // Commit reconciled balances, fills, statement, and calibrated Aras state under short local lock.
    let cal_out = {
        let mut st = state.inner.lock().unwrap_or_else(|e| e.into_inner());
        let now_ms = now_unix_ms();

        if !market_snaps.is_empty() {
            apply_market_snapshots_to_inner(&mut st, &market_snaps, true, true);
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
            let _ = st.store.insert_fill_deduped(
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
            if trades_reconciled_cleanly && !st.halted_order_symbols.is_empty() {
                let cleared_syms: Vec<String> = st.halted_order_symbols.keys().cloned().collect();
                st.halted_order_symbols.clear();
                for sym in cleared_syms {
                    let _ = st.store.resolve_notification(
                        &format!("order_unknown_state:{sym}"),
                        "success",
                        &format!("{sym} Spot order status reconciled"),
                        "Exchange balances and trade history verified cleanly; protective execution resumed.",
                        true,
                        now_ms,
                    );
                }
            }
            push_activity_event(
                &mut st,
                "sync",
                "Spot calibration and balance sync ready",
                &format!(
                    "Processed {total_bars} historical 15m bars and reconciled {holdings_count} Spot holdings."
                ),
            );
            let _ = run_situational_decision_cycle_on_inner(&mut st, true, now_ms);
        } else {
            if trades_reconciled_cleanly {
                if let Some(prev_halted) = st
                    .store
                    .get_kv(&format!("halted_orders:{era}"))
                    .ok()
                    .flatten()
                    .and_then(|v| {
                        serde_json::from_value::<BTreeMap<String, HaltedOrderRecord>>(v).ok()
                    })
                {
                    for sym in prev_halted.keys() {
                        let _ = st.store.resolve_notification(
                            &format!("order_unknown_state:{sym}"),
                            "success",
                            &format!("{sym} Spot order status reconciled"),
                            "Exchange balances and trade history verified cleanly; protective execution resumed.",
                            true,
                            now_ms,
                        );
                    }
                }
                let _ = st.store.set_kv(&format!("halted_orders:{era}"), &json!({}));
            }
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

/// Runs one 20s live market poll across all 9 approved Halal coins:
/// 1. Refreshes 90d (`1d`) + 30d (`4h`) Old History every 30 minutes (cached in SQLite).
/// 2. Updates live quotes, `5m`/`15m` klines, and live order-flow & spread microstructure (`on_live_microstructure_detail`).
/// 3. Checks fast 20s emergency protective floor stops on held Spot positions.
/// 4. Every 10 minutes (`600s`), evaluates the full 9-coin `HOLD / BUY / SELL` situational decision cycle,
///    committing SQLite WAL BEFORE any fail-closed idempotent 1x Halal Spot order execution.
async fn poll_live_market_and_evaluate(state: &SharedState) {
    // Skip (never queue) when another poll is already in flight: prevents duplicate order submission.
    let Ok(_poll_guard) = state.poll_gate.try_lock() else {
        return;
    };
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

    let (_, snaps_res) = tokio::join!(
        refresh_historical_context_if_needed(state, venue, false),
        fetch_approved_market_snapshots_full(venue, 30, 120)
    );
    let Ok(snaps) = snaps_res else {
        return;
    };

    let can_execute_orders =
        !paused && venue_connected && (venue == VenueMode::Testnet || live_armed);

    let (
        sell_symbols,
        buy_symbols,
        cash_micro,
        equity_micro,
        reserve_target,
        per_coin_cap,
        current_holdings,
        era,
        periodic_sync_due,
    ) = {
        let mut st = state.inner.lock().unwrap_or_else(|e| e.into_inner());
        if st.venue != venue {
            return;
        }
        apply_market_snapshots_to_inner(&mut st, &snaps, false, venue_connected);
        let now_ms = now_unix_ms();
        let now_ts = now_ms.max(1) as u64;

        let mut sells: Vec<String> = Vec::new();
        let mut buys: Vec<String> = Vec::new();

        // Fast 20s between-cycle protective floor-stop check on held Spot positions.
        if can_execute_orders && !st.holdings.is_empty() {
            let coin_inputs = build_situational_coin_inputs(&st);
            let floor_alerts: Vec<EmergencyFloorAlert> =
                st.aras.check_emergency_floor_protections(now_ts, &coin_inputs);
            for al in floor_alerts {
                if !st.halted_order_symbols.contains_key(&al.symbol) && !sells.contains(&al.symbol)
                {
                    sells.push(al.symbol);
                }
            }
        }

        // Explicit 10-minute (`600s`) situational `HOLD / BUY / SELL` evaluation across all 9 coins
        // (and immediate promotion whenever a cold-boot `$0.00` placeholder cycle receives real quotes/history!).
        // Commits `DecisionCycleRow` + Aras journal + slab to SQLite WAL BEFORE releasing lock!
        let prev_cycle_was_unwarmed = st
            .aras
            .last_decision_cycle
            .as_ref()
            .map(|cy| {
                cy.coin_decisions.iter().any(|c| c.price <= 0.0)
                    || (!st.aras.bars_1d.is_empty()
                        && cy
                            .historical_profiles
                            .values()
                            .all(|p| p.daily_bars_count == 0))
            })
            .unwrap_or(true);
        if st.aras.is_situational_cycle_due(now_ts)
            || (!st.quotes.is_empty() && prev_cycle_was_unwarmed)
        {
            let rep = run_situational_decision_cycle_on_inner(&mut st, venue_connected, now_ms);
            if can_execute_orders {
                for sym in rep.sell_symbols {
                    if !st.halted_order_symbols.contains_key(&sym) && !sells.contains(&sym) {
                        sells.push(sym);
                    }
                }
                for sym in rep.buy_symbols {
                    if !st.halted_order_symbols.contains_key(&sym)
                        && !sells.contains(&sym)
                        && !buys.contains(&sym)
                    {
                        buys.push(sym);
                    }
                }
            }
        } else if !sells.is_empty() || st.tick_seq % 3 == 0 {
            persist_inner(&mut st);
        }

        let (wallet_eq, eq) = wallet_and_conservative_equity_micro(&st);
        // Keep SQLite equityCurve continuously up-to-date on live price marks & holdings changes.
        if venue_connected && !st.seed_dummy_qa && wallet_eq > 0 {
            let last_pt = st
                .store
                .list_equity_curve(&st.era, 1)
                .ok()
                .and_then(|mut v| v.pop());
            let should_record = match last_pt {
                None => true,
                Some(prev) => {
                    now_ms.saturating_sub(prev.ts_ms) >= 300_000
                        || (wallet_eq.saturating_sub(prev.equity_micro)).abs() >= 50_000
                }
            };
            if should_record {
                let btc_mark = st.quotes.get("BTC").map(|q| q.price_micro).unwrap_or(0);
                let cap_denom = st.net_capital_micro.max(1);
                let nav_nano = ((wallet_eq.max(0) as i128) * 1_000_000_000_i128
                    / (cap_denom as i128)) as i64;
                let _ = st.store.upsert_equity_point(&EquityPointRow {
                    era: st.era.clone(),
                    ts_ms: now_ms,
                    equity_micro: wallet_eq,
                    cash_micro: st.cash_micro,
                    net_capital_micro: st.net_capital_micro,
                    twr_units_micro: cap_denom,
                    twr_nav_nano: nav_nano.max(1),
                    btc_mark_micro: btc_mark,
                });
            }
        }
        let periodic_sync_due = venue_connected
            && !st.seed_dummy_qa
            && now_ms.saturating_sub(st.calibration.last_calibrated_ms) >= 180_000;
        (
            sells,
            buys,
            st.cash_micro,
            eq,
            st.aras.caps.reserve_target,
            st.aras.caps.per_coin_cap,
            st.holdings.clone(),
            st.era.clone(),
            periodic_sync_due,
        )
    };

    let mut synced_after_order = false;

    // Strictly zero orders when paused or without verified credentials (or unconfirmed Live).
    if can_execute_orders && (!sell_symbols.is_empty() || !buy_symbols.is_empty()) {
        if let Some(creds) = creds_opt {
            let mut running_cash_micro = cash_micro;

            // 1. Execute protective / 10m SELL decisions first so freed quote cash reconciles cleanly.
            for base_sym in sell_symbols {
                let already_halted = state
                    .inner
                    .lock()
                    .map(|st| st.halted_order_symbols.contains_key(&base_sym))
                    .unwrap_or(true);
                if already_halted {
                    continue;
                }
                let Some(held) = current_holdings
                    .iter()
                    .find(|h| h.sym == base_sym && h.qty > 0.0)
                else {
                    continue;
                };
                if held.value_usd < 12.0 {
                    continue;
                }
                let pair = format!("{base_sym}USDT");
                let cid = generate_client_order_id();
                let req = SpotMarketOrderRequest {
                    symbol: pair,
                    side: "SELL".to_string(),
                    quote_order_qty_usd: None,
                    base_qty: Some(held.qty),
                    client_order_id: cid.clone(),
                };
                match submit_spot_market_order_idempotent(
                    venue,
                    creds.api_key(),
                    creds.api_secret(),
                    &req,
                )
                .await
                {
                    Ok(SpotMarketOrderOutcome::Executed(rec)) => {
                        running_cash_micro = running_cash_micro.saturating_add(
                            (rec.cumulative_quote_qty * 1_000_000.0).round() as i64,
                        );
                        record_executed_order(
                            state,
                            &era,
                            &rec.symbol,
                            "SELL",
                            rec.executed_qty,
                            rec.cumulative_quote_qty,
                            rec.avg_fill_price,
                            rec.fee_usd,
                            &rec.client_order_id,
                        );
                        let _ = snapshot_and_broadcast(state);
                        if run_calibration_and_sync(state, venue, None).await.is_ok() {
                            synced_after_order = true;
                        }
                    }
                    Ok(SpotMarketOrderOutcome::HaltedUnknownState {
                        client_order_id,
                        reason,
                    }) => {
                        record_halted_unknown_order(
                            state,
                            &era,
                            &base_sym,
                            "SELL",
                            &client_order_id,
                            &reason,
                        );
                    }
                    Err(err) => {
                        let msg = friendly_adapter_error(&err);
                        record_halted_unknown_order(
                            state,
                            &era,
                            &base_sym,
                            "SELL",
                            &cid,
                            &msg,
                        );
                    }
                }
            }

            // 2. Execute 10-minute BUY decisions respecting `reserve_target`, `per_coin_cap`, and `$12` minimum notional.
            let min_reserve_micro =
                ((equity_micro.max(0) as f64) * reserve_target.clamp(0.10, 0.90)).round() as i64;
            let max_coin_micro =
                ((equity_micro.max(0) as f64) * per_coin_cap.clamp(0.05, 0.35)).round() as i64;

            for base_sym in buy_symbols {
                let already_halted = state
                    .inner
                    .lock()
                    .map(|st| st.halted_order_symbols.contains_key(&base_sym))
                    .unwrap_or(true);
                if already_halted {
                    continue;
                }
                if current_holdings
                    .iter()
                    .any(|h| h.sym == base_sym && h.qty > 0.0)
                {
                    continue;
                }
                let deployable_micro = running_cash_micro.saturating_sub(min_reserve_micro);
                let order_micro = deployable_micro.min(max_coin_micro);
                let quote_usd = (order_micro as f64) / 1_000_000.0;
                if quote_usd < 12.0 {
                    continue;
                }
                let pair = format!("{base_sym}USDT");
                let cid = generate_client_order_id();
                let req = SpotMarketOrderRequest {
                    symbol: pair,
                    side: "BUY".to_string(),
                    quote_order_qty_usd: Some(quote_usd),
                    base_qty: None,
                    client_order_id: cid.clone(),
                };
                match submit_spot_market_order_idempotent(
                    venue,
                    creds.api_key(),
                    creds.api_secret(),
                    &req,
                )
                .await
                {
                    Ok(SpotMarketOrderOutcome::Executed(rec)) => {
                        running_cash_micro = running_cash_micro.saturating_sub(order_micro);
                        record_executed_order(
                            state,
                            &era,
                            &rec.symbol,
                            "BUY",
                            rec.executed_qty,
                            rec.cumulative_quote_qty,
                            rec.avg_fill_price,
                            rec.fee_usd,
                            &rec.client_order_id,
                        );
                        let _ = snapshot_and_broadcast(state);
                        if run_calibration_and_sync(state, venue, None).await.is_ok() {
                            synced_after_order = true;
                        }
                    }
                    Ok(SpotMarketOrderOutcome::HaltedUnknownState {
                        client_order_id,
                        reason,
                    }) => {
                        record_halted_unknown_order(
                            state,
                            &era,
                            &base_sym,
                            "BUY",
                            &client_order_id,
                            &reason,
                        );
                    }
                    Err(err) => {
                        let msg = friendly_adapter_error(&err);
                        record_halted_unknown_order(
                            state,
                            &era,
                            &base_sym,
                            "BUY",
                            &cid,
                            &msg,
                        );
                    }
                }
            }
        }
    }

    // Periodic silent live account & trade sync so Portfolio balances, holdings, and fills never drift stale.
    if periodic_sync_due && !synced_after_order {
        let _ = run_calibration_and_sync(state, venue, None).await;
    }

    let _ = snapshot_and_broadcast(state);
}

/// Fail-closed per-symbol execution halt whenever a Spot order outcome is ambiguous or errors.
/// Persists the halt in SQLite WAL (`halted_orders:<era>`), logs a Shield timeline item, and
/// upserts `critical` notification `dedup_key = "order_unknown_state:<SYM>"` (auto-resolved once
/// a clean `/api/v3/account` + `/api/v3/myTrades` sync reconciles actual exchange state).
fn record_halted_unknown_order(
    state: &SharedState,
    era: &str,
    base_sym: &str,
    side: &str,
    client_order_id: &str,
    raw_reason: &str,
) {
    let mut st = state.inner.lock().unwrap_or_else(|e| e.into_inner());
    let now_ms = now_unix_ms();
    let canon = canonical_halal_symbol(base_sym)
        .unwrap_or(base_sym)
        .to_ascii_uppercase();
    let clean_reason = clean_ui_text(raw_reason);
    let rec = HaltedOrderRecord {
        symbol: canon.clone(),
        side: side.to_ascii_uppercase(),
        client_order_id: client_order_id.to_string(),
        halted_ts_ms: now_ms,
        reason: clean_reason.clone(),
    };
    if st.era == era {
        st.halted_order_symbols.insert(canon.clone(), rec);
    } else {
        let mut map = st
            .store
            .get_kv(&format!("halted_orders:{era}"))
            .ok()
            .flatten()
            .and_then(|v| serde_json::from_value::<BTreeMap<String, HaltedOrderRecord>>(v).ok())
            .unwrap_or_default();
        map.insert(canon.clone(), rec);
        if let Ok(val) = serde_json::to_value(&map) {
            let _ = st.store.set_kv(&format!("halted_orders:{era}"), &val);
        }
    }
    let body = format!(
        "Paused repeat {side} orders on {canon} after an unconfirmed exchange response ({clean_reason}). Orders on {canon} remain blocked until balance and trade sync confirms status."
    );
    let _ = st.store.upsert_notification(&NotificationUpsert {
        dedup_key: &format!("order_unknown_state:{canon}"),
        category: "engine",
        severity: "critical",
        title: &format!("{canon} order verification required"),
        body: &body,
        target_view: "overview",
        target_card: "trades",
        resolved: false,
        increment_occurrence: true,
        reopen_unread: true,
        now_ms,
    });
    push_activity_event_typed(
        &mut st,
        ActivityKind::Shield,
        Some(&canon),
        &format!("{canon} order paused pending verification"),
        &body,
        vec![
            "Duplicate-order guard".to_string(),
            "Awaiting balance sync".to_string(),
        ],
    );
    persist_inner(&mut st);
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
    let _ = st.store.insert_fill_deduped(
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
    let prev_receivers = state.tx.receiver_count();
    let rx = state.tx.subscribe();

    // When all sessions were closed (`prev_receivers == 0`) and the user re-opens a session,
    // run a non-blocking session re-open calibration pass if not already active or just completed.
    if prev_receivers == 0 {
        let should_reopen_cal = {
            let st = state.inner.lock().unwrap_or_else(|e| e.into_inner());
            let cs = st.aras.calibration_status();
            let now_ms = now_unix_ms().max(1) as u64;
            let last_done = cs.completed_ts_ms.unwrap_or(0);
            !cs.active && (cs.run_id == 0 || now_ms.saturating_sub(last_done) > 800)
        };
        if should_reopen_cal {
            let _ = start_nonblocking_aras_calibration(&state, "startup");
        } else {
            let _ = snapshot_and_broadcast(&state);
        }
    }

    Sse::new(SseBroadcastStream::new(rx)).keep_alive(KeepAlive::default())
}

fn apply_prefs_and_workspace_payload(
    st: &mut AppInner,
    venue_connected: bool,
    payload: Value,
) -> Result<(), String> {
    if let Ok(patch) = serde_json::from_value::<WorkspacePrefsPatch>(payload.clone()) {
        if patch.user_name.is_some()
            || patch.card_order.is_some()
            || patch.reset_card_order.is_some()
            || patch.collapsed_groups.is_some()
            || patch.window_geometry.is_some()
        {
            if let Some(ref order) = patch.card_order {
                validate_card_order(order).map_err(|e| clean_ui_text(&e.to_string()))?;
            }
            let next_prefs = st
                .store
                .patch_workspace_prefs(&patch)
                .map_err(|e| clean_ui_text(&e.to_string()))?;
            st.prefs = next_prefs;
        }
    }

    let current_paused = st.aras.autonomy_paused;
    let allow_ws_pause_flip = st.seed_dummy_qa;
    if let Some(obj) = payload.as_object() {
        if !st.workspace.is_object() {
            st.workspace = default_workspace(current_paused, &current_utc_month_key(now_unix_ms()));
        }
        if let Some(ws_obj) = st.workspace.as_object_mut() {
            for (k, v) in obj {
                if matches!(
                    k.as_str(),
                    "user_name"
                        | "userName"
                        | "card_order"
                        | "cardOrder"
                        | "reset_card_order"
                        | "resetCardOrder"
                        | "collapsed_groups"
                        | "collapsedGroups"
                        | "replace_collapsed_groups"
                        | "replaceCollapsedGroups"
                        | "window_geometry"
                        | "windowGeometry"
                        | "paused"
                ) {
                    continue;
                }
                ws_obj.insert(k.clone(), v.clone());
            }
        }
        if let Some(req_paused) = obj.get("paused").and_then(Value::as_bool) {
            if req_paused != current_paused {
                let now_ms = now_unix_ms();
                if req_paused {
                    st.aras
                        .set_autonomy_paused(true, now_ms.max(0) as u64);
                } else if allow_ws_pause_flip || (venue_connected && st.venue == VenueMode::Testnet)
                {
                    st.aras
                        .set_autonomy_paused(false, now_ms.max(0) as u64);
                }
                if st.aras.autonomy_paused != current_paused {
                    let is_p = st.aras.autonomy_paused;
                    let _ = st.store.upsert_notification(&NotificationUpsert {
                        dedup_key: "engine_pause_state",
                        category: "engine",
                        severity: if is_p { "info" } else { "success" },
                        title: if is_p {
                            "Spot execution paused"
                        } else {
                            "Spot execution active"
                        },
                        body: if is_p {
                            "No orders will be sent. Live prices and passive observation remain active."
                        } else {
                            "Calibrated 1x Halal Spot protection and reserve limits are active."
                        },
                        target_view: "overview",
                        target_card: "activity",
                        resolved: true,
                        increment_occurrence: true,
                        reopen_unread: true,
                        now_ms,
                    });
                }
            }
        }
    }

    mirror_prefs_into_workspace(&mut st.workspace, &st.prefs, st.aras.autonomy_paused);
    let _ = st.store.set_kv("workspace", &st.workspace);
    Ok(())
}

async fn get_prefs(State(state): State<SharedState>) -> Json<Value> {
    let prefs = {
        let st = state.inner.lock().unwrap_or_else(|e| e.into_inner());
        st.prefs.clone()
    };
    Json(json!({
        "ok": true,
        "user_name": prefs.user_name,
        "card_order": prefs.card_order,
        "collapsed_groups": prefs.collapsed_groups,
        "prefs": prefs
    }))
}

async fn post_prefs(
    State(state): State<SharedState>,
    Json(payload): Json<Value>,
) -> Response {
    let venue_connected = {
        let venue = state.inner.lock().unwrap_or_else(|e| e.into_inner()).venue;
        state
            .vault
            .lock()
            .ok()
            .and_then(|v| v.has_binance_for_venue(venue).ok())
            .unwrap_or(false)
    };
    let res = {
        let mut st = state.inner.lock().unwrap_or_else(|e| e.into_inner());
        apply_prefs_and_workspace_payload(&mut st, venue_connected, payload)
            .map(|()| (st.prefs.clone(), st.workspace.clone()))
    };
    match res {
        Ok((prefs, ws)) => {
            let snap = snapshot_and_broadcast(&state);
            (
                StatusCode::OK,
                Json(json!({
                    "ok": true,
                    "user_name": prefs.user_name,
                    "card_order": prefs.card_order,
                    "collapsed_groups": prefs.collapsed_groups,
                    "prefs": prefs,
                    "workspace": ws,
                    "snapshot": snap
                })),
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

async fn post_workspace(
    State(state): State<SharedState>,
    Json(payload): Json<Value>,
) -> Response {
    post_prefs(State(state), Json(payload)).await
}

/// Starts a real non-blocking 4-stage Aras calibration pass:
/// `initializing -> syncing_feeds -> calibrating_priors -> ready`.
/// Commits Stage 1 and `dedup_key = "aras_calibration"` to SQLite BEFORE any network I/O,
/// then verifies exchange clock offset, refreshes Halal market feeds, and runs non-destructive
/// `Aras::recalibrate_at` (preserving 100% of learned weights, regime atoms, and memory).
fn start_nonblocking_aras_calibration(
    state: &SharedState,
    trigger: &str,
) -> CalibrationRuntimeStatus {
    let norm_trigger = if trigger.trim().eq_ignore_ascii_case("manual") {
        "manual"
    } else {
        "startup"
    };

    let (initial_status, already_active) = {
        let mut st = state.inner.lock().unwrap_or_else(|e| e.into_inner());
        if st.aras.calibration_status().active && norm_trigger == "startup" {
            (st.aras.calibration_status().clone(), true)
        } else {
            let now_ms = now_unix_ms();
            let s1 = st.aras.begin_calibration_stage(
                norm_trigger,
                CalibrationStage::Initializing,
                now_ms.max(1) as u64,
            );
            let _ = st.store.upsert_notification(&NotificationUpsert {
                dedup_key: "aras_calibration",
                category: "calibration",
                severity: "info",
                title: &s1.headline,
                body: &s1.detail,
                target_view: "overview",
                target_card: "activity",
                resolved: false,
                increment_occurrence: true,
                reopen_unread: true,
                now_ms,
            });
            (s1, false)
        }
    };

    let _ = snapshot_and_broadcast(state);
    if already_active {
        return initial_status;
    }

    let bg = state.clone();
    let trig = norm_trigger.to_string();
    let expected_run_id = initial_status.run_id;
    tokio::spawn(async move {
        let _guard = bg.calib_gate.lock().await;
        let (venue, seed_dummy) = {
            let st = bg.inner.lock().unwrap_or_else(|e| e.into_inner());
            (st.venue, st.seed_dummy_qa)
        };

        // Stage 1: Verify clock offset (zero DB locks held across network I/O).
        if seed_dummy {
            tokio::time::sleep(Duration::from_millis(220)).await;
        } else {
            match probe_public_server_clock(venue).await {
                Ok((_, skew_ms)) => {
                    let mut st = bg.inner.lock().unwrap_or_else(|e| e.into_inner());
                    st.last_clock_offset_ms = skew_ms;
                }
                Err(_) => {
                    tokio::time::sleep(Duration::from_millis(180)).await;
                }
            }
        }

        // Stage 2: Syncing Halal market feeds.
        {
            let mut st = bg.inner.lock().unwrap_or_else(|e| e.into_inner());
            let now_ms = now_unix_ms();
            let mut s2 = st.aras.begin_calibration_stage(
                &trig,
                CalibrationStage::SyncingFeeds,
                now_ms.max(1) as u64,
            );
            s2.run_id = expected_run_id;
            let _ = st.store.upsert_notification(&NotificationUpsert {
                dedup_key: "aras_calibration",
                category: "calibration",
                severity: "info",
                title: &s2.headline,
                body: &s2.detail,
                target_view: "overview",
                target_card: "activity",
                resolved: false,
                increment_occurrence: false,
                reopen_unread: false,
                now_ms,
            });
        }
        let _ = snapshot_and_broadcast(&bg);

        if seed_dummy {
            {
                let mut st = bg.inner.lock().unwrap_or_else(|e| e.into_inner());
                let now_ms = now_unix_ms();
                if st.aras.bars_1d.len() < APPROVED_COINS.len() || st.aras.bars.is_empty() {
                    let quotes_clone = st.quotes.clone();
                    let inner_ref: &mut AppInner = &mut st;
                    seed_dummy_historical_and_microstructure(
                        &inner_ref.store,
                        &mut inner_ref.aras,
                        &quotes_clone,
                        now_ms,
                    );
                    st.last_history_refresh_ms = now_ms;
                    st.last_market_poll_ms = now_ms;
                }
            }
            tokio::time::sleep(Duration::from_millis(220)).await;
        } else {
            let force_hist = trig == "manual";
            let (_, snaps_res) = tokio::join!(
                refresh_historical_context_if_needed(&bg, venue, force_hist),
                fetch_approved_market_snapshots_full(venue, 120, 288)
            );
            if let Ok(snaps) = snaps_res {
                let venue_connected = bg
                    .vault
                    .lock()
                    .ok()
                    .and_then(|v| v.has_binance_for_venue(venue).ok())
                    .unwrap_or(false);
                let mut st = bg.inner.lock().unwrap_or_else(|e| e.into_inner());
                if st.venue == venue {
                    apply_market_snapshots_to_inner(&mut st, &snaps, true, venue_connected);
                }
            }
        }

        // Stage 3: Calibrating priors & verifying bounds.
        {
            let mut st = bg.inner.lock().unwrap_or_else(|e| e.into_inner());
            let now_ms = now_unix_ms();
            let mut s3 = st.aras.begin_calibration_stage(
                &trig,
                CalibrationStage::CalibratingPriors,
                now_ms.max(1) as u64,
            );
            s3.run_id = expected_run_id;
            let _ = st.store.upsert_notification(&NotificationUpsert {
                dedup_key: "aras_calibration",
                category: "calibration",
                severity: "info",
                title: &s3.headline,
                body: &s3.detail,
                target_view: "overview",
                target_card: "learning",
                resolved: false,
                increment_occurrence: false,
                reopen_unread: false,
                now_ms,
            });
        }
        let _ = snapshot_and_broadcast(&bg);
        tokio::time::sleep(Duration::from_millis(220)).await;

        // Stage 4: Complete non-destructive recalibration, auto-resolve notification,
        // and immediately evaluate a fresh 10-minute (`600s`) 9-coin `HOLD / BUY / SELL` cycle!
        {
            let venue_connected = bg
                .vault
                .lock()
                .ok()
                .and_then(|v| v.has_binance_for_venue(venue).ok())
                .unwrap_or(false);
            let mut st = bg.inner.lock().unwrap_or_else(|e| e.into_inner());
            let now_ms = now_unix_ms();
            let rep = st.aras.recalibrate_at(&trig, now_ms.max(1) as u64);
            let _ = st.store.upsert_notification(&NotificationUpsert {
                dedup_key: "aras_calibration",
                category: "calibration",
                severity: "success",
                title: &rep.status.headline,
                body: &rep.status.detail,
                target_view: "overview",
                target_card: "learning",
                resolved: true,
                increment_occurrence: false,
                reopen_unread: false,
                now_ms,
            });
            let api_ok = venue_connected || st.seed_dummy_qa;
            let _ = run_situational_decision_cycle_on_inner(&mut st, api_ok, now_ms);
        }
        let _ = snapshot_and_broadcast(&bg);
    });

    initial_status
}

#[derive(Default, Deserialize)]
struct ArasRecalibrateReq {
    #[serde(default)]
    trigger: Option<String>,
}

async fn post_aras_recalibrate(
    State(state): State<SharedState>,
    body: Option<Json<ArasRecalibrateReq>>,
) -> Response {
    let trig = body
        .and_then(|b| b.0.trigger)
        .unwrap_or_else(|| "manual".to_string());
    let cs = start_nonblocking_aras_calibration(&state, &trig);
    let clock_skew = state
        .inner
        .lock()
        .map(|s| s.last_clock_offset_ms)
        .unwrap_or(0);
    let cal_json = build_calibration_status_json(&cs, clock_skew);
    let snap = snapshot_and_broadcast(&state);
    (
        StatusCode::OK,
        Json(json!({
            "ok": true,
            "calibration_status": cal_json,
            "calibrationStatus": cal_json,
            "snapshot": snap
        })),
    )
        .into_response()
}

async fn get_notifications(State(state): State<SharedState>) -> Json<Value> {
    let (items, unread) = {
        let st = state.inner.lock().unwrap_or_else(|e| e.into_inner());
        let list = st.store.list_notifications(false, 100).unwrap_or_default();
        let cnt = st.store.unread_notifications_count().unwrap_or(0);
        (list, cnt)
    };
    Json(json!({
        "ok": true,
        "notifications": items,
        "unread_notifications_count": unread,
        "unreadNotificationsCount": unread
    }))
}

#[derive(Deserialize)]
struct NotificationActionReq {
    action: String,
    #[serde(default)]
    id: Option<i64>,
    #[serde(default, alias = "dedupKey")]
    dedup_key: Option<String>,
}

async fn post_notifications_action(
    State(state): State<SharedState>,
    Json(req): Json<NotificationActionReq>,
) -> Response {
    let parsed_action = match req.action.trim().to_ascii_lowercase().as_str() {
        "mark_read" | "markread" | "read" => NotificationAction::MarkRead {
            id: req.id,
            dedup_key: req.dedup_key.clone(),
        },
        "mark_all_read" | "markallread" | "read_all" => NotificationAction::MarkAllRead,
        "dismiss" | "archive" => NotificationAction::Dismiss {
            id: req.id,
            dedup_key: req.dedup_key.clone(),
        },
        "clear_all" | "clearall" => NotificationAction::ClearAll,
        "resolve" | "acknowledge" => NotificationAction::Resolve {
            id: req.id,
            dedup_key: req.dedup_key.clone(),
        },
        _ => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "ok": false, "error": "Unsupported notification action." })),
            )
                .into_response();
        }
    };

    let res = {
        let mut st = state.inner.lock().unwrap_or_else(|e| e.into_inner());
        st.store
            .apply_notification_action(&parsed_action, now_unix_ms())
            .map(|changed| {
                let items = st.store.list_notifications(false, 100).unwrap_or_default();
                let unread = st.store.unread_notifications_count().unwrap_or(0);
                (changed, items, unread)
            })
            .map_err(|e| clean_ui_text(&e.to_string()))
    };

    match res {
        Ok((changed, items, unread)) => {
            let snap = snapshot_and_broadcast(&state);
            (
                StatusCode::OK,
                Json(json!({
                    "ok": true,
                    "changed": changed,
                    "notifications": items,
                    "unread_notifications_count": unread,
                    "unreadNotificationsCount": unread,
                    "snapshot": snap
                })),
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

#[derive(Default, Deserialize)]
struct SaveBinanceReq {
    #[serde(default)]
    venue: Option<String>,
    #[serde(default, alias = "apiKey")]
    api_key: String,
    #[serde(default, alias = "apiSecret")]
    api_secret: String,
}

async fn post_save_binance(
    State(state): State<SharedState>,
    Json(req): Json<SaveBinanceReq>,
) -> Response {
    let explicit_venue_opt = match req
        .venue
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("auto"))
    {
        Some(raw) => match parse_venue_str(raw) {
            Ok(v) => Some(v),
            Err(msg) => {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({ "ok": false, "error": msg })),
                )
                    .into_response();
            }
        },
        None => None,
    };

    let verify_res = match explicit_venue_opt {
        Some(v) => verify_and_fetch_account(v, &req.api_key, &req.api_secret).await,
        None => auto_detect_and_verify_account(&req.api_key, &req.api_secret).await,
    };

    let verified = match verify_res {
        Ok(acc) => acc,
        Err(err) => {
            let msg = friendly_adapter_error(&err);
            {
                let st = state.inner.lock().unwrap_or_else(|e| e.into_inner());
                let _ = st.store.upsert_notification(&NotificationUpsert {
                    dedup_key: "binance_connection",
                    category: "exchange",
                    severity: "warning",
                    title: "Exchange key check declined",
                    body: &msg,
                    target_view: "settings",
                    target_card: "",
                    resolved: false,
                    increment_occurrence: true,
                    reopen_unread: true,
                    now_ms: now_unix_ms(),
                });
            }
            let _ = snapshot_and_broadcast(&state);
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "ok": false, "error": msg })),
            )
                .into_response();
        }
    };

    let target_venue = verified.venue;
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

    // Commit SQLite WAL updates (venue, strict `"live"` vs `"paper"` era isolation, Zakat mode,
    // IP monitoring state, and `dedup_key = "binance_connection"`) BEFORE calibration network I/O!
    let target_era = {
        let mut st = state.inner.lock().unwrap_or_else(|e| e.into_inner());
        let now_ms = now_unix_ms();
        persist_inner(&mut st);
        let prev_venue = st.venue;
        st.venue = target_venue;
        st.era = era_for_venue(target_venue, st.seed_dummy_qa);
        st.last_clock_offset_ms = verified.clock_offset_ms;
        if target_venue == VenueMode::Live || prev_venue != target_venue {
            st.live_confirmed_session = false;
            st.aras
                .set_autonomy_paused(true, now_ms.max(0) as u64);
        }
        let era_copy = st.era.clone();
        load_era_state_into_inner(&mut st, &era_copy, true);

        let v_label = venue_display_label(target_venue);
        let _ = st.store.upsert_notification(&NotificationUpsert {
            dedup_key: "binance_connection",
            category: "exchange",
            severity: "success",
            title: &format!("Binance {v_label} connected"),
            body: &format!(
                "Verified 1x Halal Spot permissions ({}) with withdrawals disabled.",
                meta.masked_hint
            ),
            target_view: "settings",
            target_card: "",
            resolved: true,
            increment_occurrence: true,
            reopen_unread: true,
            now_ms,
        });
        if target_venue == VenueMode::Testnet {
            let _ = st.store.resolve_notification(
                "outbound_ip_change",
                "info",
                "Outbound IP monitoring inactive on Spot Testnet",
                "Practice keys do not require Live IP allowlist monitoring.",
                true,
                now_ms,
            );
        }

        push_activity_event_typed(
            &mut st,
            ActivityKind::Reconciling,
            None,
            &format!("Connected Binance {v_label} key ({})", meta.masked_hint),
            "Verified 1x Halal Spot permissions with withdrawals disabled.",
            vec!["1x Halal Spot".to_string(), "Withdrawals disabled".to_string()],
        );
        persist_inner(&mut st);
        era_copy
    };

    if target_venue == VenueMode::Live && !state.seed_dummy_qa {
        let ip_bg = state.clone();
        tokio::spawn(async move {
            if let Ok(ip) = fetch_outbound_ipv4().await {
                {
                    let mut st = ip_bg.inner.lock().unwrap_or_else(|e| e.into_inner());
                    st.outbound_ip = ip;
                }
                let _ = snapshot_and_broadcast(&ip_bg);
            }
        });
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
            "era": target_era,
            "ipMonitoringRequired": target_venue == VenueMode::Live,
            "maskedKeyHint": meta.masked_hint,
            "calibration": calibration,
            "snapshot": snap
        })),
    )
        .into_response()
}

#[derive(Default, Deserialize)]
struct DisconnectBinanceReq {
    #[serde(default)]
    venue: Option<String>,
}

#[derive(Deserialize)]
struct VenueOnlyReq {
    venue: String,
}

async fn post_disconnect_binance(
    State(state): State<SharedState>,
    body: Option<Json<DisconnectBinanceReq>>,
) -> Response {
    let req_venue_opt = body.and_then(|b| b.0.venue);
    let active_venue = state.inner.lock().unwrap_or_else(|e| e.into_inner()).venue;
    let target_venue = match req_venue_opt
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("auto") && !s.eq_ignore_ascii_case("active"))
    {
        Some(raw) => match parse_venue_str(raw) {
            Ok(v) => v,
            Err(msg) => {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({ "ok": false, "error": msg })),
                )
                    .into_response();
            }
        },
        None => active_venue,
    };

    let delete_both = req_venue_opt.is_none();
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
        if delete_both {
            let other = if target_venue == VenueMode::Live {
                VenueMode::Testnet
            } else {
                VenueMode::Live
            };
            let _ = v.delete_binance_for_venue(other);
        }
    }

    {
        let mut st = state.inner.lock().unwrap_or_else(|e| e.into_inner());
        let now_ms = now_unix_ms();
        let target_era = era_for_venue(target_venue, st.seed_dummy_qa);
        let _ = st.store.save_holdings(&target_era, &[]);
        let _ = st.store.set_kv(&format!("held_floors:{target_era}"), &json!({}));
        let _ = st
            .store
            .set_kv(&format!("halted_orders:{target_era}"), &json!({}));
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

        if st.venue == target_venue || delete_both {
            st.live_confirmed_session = false;
            st.aras
                .set_autonomy_paused(true, now_ms.max(0) as u64);
            st.cash_micro = 0;
            st.holdings.clear();
            st.held_floors.clear();
            let cleared_halted: Vec<String> = st.halted_order_symbols.keys().cloned().collect();
            st.halted_order_symbols.clear();
            for sym in cleared_halted {
                let _ = st.store.resolve_notification(
                    &format!("order_unknown_state:{sym}"),
                    "info",
                    &format!("{sym} order halt cleared on disconnect"),
                    "Exchange key disconnected and runtime Spot execution paused.",
                    true,
                    now_ms,
                );
            }
            st.net_capital_micro = 0;
            st.trading_profit_micro = 0;
            st.extra_dep_micro = 0;
            st.purification_due_micro = 0;
            st.elapsed_lunar_days = 0;
            st.calibration = CalibrationState::uncalibrated();
            st.reconciler = ThreeTierReconciler::new(1);
            let _ = st.store.upsert_notification(&NotificationUpsert {
                dedup_key: "binance_connection",
                category: "exchange",
                severity: "info",
                title: "Exchange key disconnected",
                body: "Spot execution paused and runtime balances cleared.",
                target_view: "settings",
                target_card: "",
                resolved: true,
                increment_occurrence: true,
                reopen_unread: false,
                now_ms,
            });
            push_activity_event_typed(
                &mut st,
                ActivityKind::Paused,
                None,
                "Disconnected Binance API key",
                "Execution paused and runtime Spot balances cleared.",
                Vec::new(),
            );
            let _ = run_situational_decision_cycle_on_inner(&mut st, false, now_ms);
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
                st.held_floors.clear();
                st.halted_order_symbols.clear();
                st.net_capital_micro = 0;
                st.trading_profit_micro = 0;
                st.extra_dep_micro = 0;
                st.purification_due_micro = 0;
                st.elapsed_lunar_days = 0;
                st.calibration = CalibrationState::uncalibrated();
                st.reconciler = ThreeTierReconciler::new(1);
                let _ = run_situational_decision_cycle_on_inner(&mut st, false, now_unix_ms());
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
            let _ = st.store.upsert_notification(&NotificationUpsert {
                dedup_key: "engine_pause_state",
                category: "engine",
                severity: "info",
                title: "Spot execution paused",
                body: "No orders will be sent. Live prices and passive market observation remain active.",
                target_view: "overview",
                target_card: "activity",
                resolved: true,
                increment_occurrence: true,
                reopen_unread: true,
                now_ms,
            });
            push_activity_event_typed(
                &mut st,
                ActivityKind::Paused,
                None,
                "Spot execution paused",
                "No orders will be sent. Live prices and passive market observation remain active.",
                Vec::new(),
            );
        } else {
            if st.venue == VenueMode::Live && req.confirm_live == Some(true) {
                st.live_confirmed_session = true;
            }
            st.last_cycle_ms = now_ms;
            let venue_title = venue_display_label(st.venue);
            let _ = st.store.upsert_notification(&NotificationUpsert {
                dedup_key: "engine_pause_state",
                category: "engine",
                severity: "success",
                title: &format!("Activated {venue_title} 1x Halal Spot engine"),
                body: "Calibrated risk caps and protective reserve limits are active.",
                target_view: "overview",
                target_card: "activity",
                resolved: true,
                increment_occurrence: true,
                reopen_unread: true,
                now_ms,
            });
            push_activity_event_typed(
                &mut st,
                ActivityKind::Scanning,
                None,
                &format!("Activated {venue_title} 1x Halal Spot engine"),
                "Calibrated risk caps and protective reserve limits are active.",
                Vec::new(),
            );
        }
        let api_ok = api_key_connected || st.seed_dummy_qa;
        let _ = run_situational_decision_cycle_on_inner(&mut st, api_ok, now_ms);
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
        let now_ms = now_unix_ms();
        match st
            .store
            .resolve_balance_flow(&era, &req.flow_id, cls, now_ms)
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
                    let flow_label = st.last_flow_label.clone();
                    let _ = st.store.resolve_notification(
                        &format!("balance_flow:{}", req.flow_id),
                        "success",
                        "Balance change classified",
                        &format!(
                            "Confirmed as {flow_label}. Capital accounting updated with trading profit isolated."
                        ),
                        true,
                        now_ms,
                    );
                    push_activity_event_typed(
                        &mut st,
                        ActivityKind::Reconciling,
                        None,
                        &format!("Classified balance flow as {flow_label}"),
                        "Capital accounting updated cleanly with trading profit isolated.",
                        Vec::new(),
                    );
                    persist_inner(&mut st);
                } else {
                    let _ = st.store.resolve_notification(
                        &format!("balance_flow:{}", req.flow_id),
                        "success",
                        "Balance change classified",
                        "Capital accounting reconciled cleanly.",
                        true,
                        now_ms,
                    );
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
            let amt_label = format_micro_usd(delta_micro);
            let _ = st.store.upsert_notification(&NotificationUpsert {
                dedup_key: "balance_deposit",
                category: "accounting",
                severity: "success",
                title: &format!("Matched {amt_label} deposit reconciled"),
                body: "Net capital rebased cleanly without distorting trading profit.",
                target_view: "overview",
                target_card: "statements",
                resolved: true,
                increment_occurrence: true,
                reopen_unread: true,
                now_ms: now,
            });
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
            let purif_str = format_micro_usd(p.tainted_gain_micro);
            let _ = st.store.upsert_notification(&NotificationUpsert {
                dedup_key: "compliance_purification",
                category: "compliance",
                severity: "warning",
                title: "Purification amount isolated for Zakat review",
                body: &format!(
                    "Isolated {purif_str} from zakatable assets following a compliance status change."
                ),
                target_view: "overview",
                target_card: "zakat",
                resolved: false,
                increment_occurrence: true,
                reopen_unread: true,
                now_ms: now,
            });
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

#[derive(Default, Deserialize)]
struct VerifyVenueReq {
    #[serde(default)]
    env: Option<String>,
    #[serde(default)]
    venue: Option<String>,
    #[serde(default, alias = "apiKey")]
    api_key: Option<String>,
    #[serde(default, alias = "apiSecret")]
    api_secret: Option<String>,
}

async fn post_verify_binance(
    State(state): State<SharedState>,
    Json(req): Json<VerifyVenueReq>,
) -> Response {
    if let (Some(k), Some(sec)) = (
        req.api_key.as_deref().filter(|s| !s.trim().is_empty()),
        req.api_secret.as_deref().filter(|s| !s.trim().is_empty()),
    ) {
        match auto_detect_and_verify_account(k, sec).await {
            Ok(acc) => {
                let v_str = venue_str(acc.venue);
                let label = venue_display_label(acc.venue);
                return (
                    StatusCode::OK,
                    Json(json!({
                        "ok": true,
                        "venue": v_str,
                        "era": era_for_venue(acc.venue, state.seed_dummy_qa),
                        "ipMonitoringRequired": acc.venue == VenueMode::Live,
                        "spotOnly": acc.spot_only,
                        "withdrawalsDisabled": acc.withdrawals_disabled,
                        "message": format!("Verified · {label}")
                    })),
                )
                    .into_response();
            }
            Err(err) => {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({ "ok": false, "error": friendly_adapter_error(&err) })),
                )
                    .into_response();
            }
        }
    }

    let raw = req
        .venue
        .as_deref()
        .or(req.env.as_deref())
        .unwrap_or("auto");
    let target_venue = if raw.eq_ignore_ascii_case("live") {
        VenueMode::Live
    } else if raw.eq_ignore_ascii_case("testnet") {
        VenueMode::Testnet
    } else {
        state.inner.lock().unwrap_or_else(|e| e.into_inner()).venue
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
        "Live · No API Key"
    } else {
        "Testnet · No API Key"
    };
    (
        StatusCode::OK,
        Json(json!({
            "ok": true,
            "venue": v_str,
            "apiKeyConnected": has_key,
            "message": msg
        })),
    )
        .into_response()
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

async fn post_acknowledge_ip(
    State(state): State<SharedState>,
    _body: Option<Json<Value>>,
) -> Json<Value> {
    let ip = {
        let st = state.inner.lock().unwrap_or_else(|e| e.into_inner());
        let cur_ip = st.outbound_ip.clone();
        let _ = st.store.resolve_notification(
            "outbound_ip_change",
            "info",
            "Outbound IPv4 address confirmed",
            &format!("Current device outbound IP ({cur_ip}) acknowledged."),
            true,
            now_unix_ms(),
        );
        cur_ip
    };
    let snap = snapshot_and_broadcast(&state);
    Json(json!({ "ok": true, "ip": ip, "snapshot": snap }))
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
        // Strip transient regenerable public multi-timeframe candles from the exported backup slab
        // (leaving live `st.aras` untouched in RAM) so backup archives stay compact (< 1.5 MB).
        let tmp_slab = st.data_dir.join("backup_export.tmp.slab");
        let sb = {
            let mut slim = st.aras.clone();
            slim.bars_1d.clear();
            slim.bars_4h.clear();
            slim.bars_5m.clear();
            let res = slim
                .save_slab(&tmp_slab)
                .ok()
                .and_then(|_| fs::read(&tmp_slab).ok());
            let _ = fs::remove_file(&tmp_slab);
            let _ = fs::remove_file(st.data_dir.join("backup_export.tmp.slab.prev"));
            res.unwrap_or_else(|| fs::read(&st.slab_path).unwrap_or_default())
        };
        let tmp_db = st.data_dir.join("backup_snapshot.tmp.sqlite3");
        let dbr = st.store.snapshot_sqlite_bytes(&tmp_db);
        st.store.shrink_memory();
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
                    let _ = st.store.normalize_paper_era();
                    st.v1_migrated = has_v1_migrated(&st.store);
                    if let Ok(Some(ws)) = st.store.get_kv("workspace") {
                        st.workspace = ws;
                    }
                    st.prefs = st.store.load_workspace_prefs().unwrap_or_default();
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
            if st.aras.bars_1d.is_empty() {
                if st.seed_dummy_qa {
                    let now_ms = now_unix_ms();
                    let quotes_clone = st.quotes.clone();
                    let inner_ref: &mut AppInner = &mut st;
                    seed_dummy_historical_and_microstructure(
                        &inner_ref.store,
                        &mut inner_ref.aras,
                        &quotes_clone,
                        now_ms,
                    );
                    st.last_history_refresh_ms = now_ms;
                } else {
                    st.last_history_refresh_ms = 0;
                    let bg = state.clone();
                    let restore_venue = st.venue;
                    tokio::spawn(async move {
                        refresh_historical_context_if_needed(&bg, restore_venue, true).await;
                    });
                }
            }
            if let Ok((b, c)) = st.aras.save_slab(&st.slab_path) {
                st.last_slab_bytes = b;
                st.last_slab_crc = c;
            }
        }
        st.store.shrink_memory();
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
        let _ = store.normalize_paper_era();
        let _ = store.dedupe_duplicate_local_fills("paper");
        let _ = store.dedupe_duplicate_local_fills("live");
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
        let mut saved_ws = store
            .get_kv("workspace")
            .ok()
            .flatten()
            .unwrap_or_else(|| default_workspace(false, "2026-12"));
        let prefs = store.load_workspace_prefs().unwrap_or_default();
        mirror_prefs_into_workspace(&mut saved_ws, &prefs, aras.autonomy_paused);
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

        let _ = store.reconcile_notifications_on_startup(
            &era,
            true,
            venue_display_label(venue),
            aras.autonomy_paused,
            now_ms,
        );

        let (tx, _rx) = broadcast::channel::<String>(32);
        let dummy_quotes = seed_quotes();
        let mut dummy_aras = aras;
        seed_dummy_historical_and_microstructure(&store, &mut dummy_aras, &dummy_quotes, now_ms);
        let mut dummy_inner = AppInner {
            data_dir: cfg.data_dir.clone(),
            slab_path,
            seed_dummy_qa: true,
            era,
            venue,
            aras: dummy_aras,
            store,
            reconciler: ThreeTierReconciler::new(net_capital_micro.max(1)),
            news,
            cursor,
            quotes: dummy_quotes,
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
            prefs,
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
            last_market_poll_ms: now_ms,
            last_history_refresh_ms: now_ms,
            last_clock_offset_ms: 0,
            orders_executed: 0,
            live_confirmed_session: false,
            activity_events: Vec::new(),
            held_floors: BTreeMap::new(),
            halted_order_symbols: BTreeMap::new(),
        };
        let _ = run_situational_decision_cycle_on_inner(&mut dummy_inner, true, now_ms);
        let inner = Arc::new(Mutex::new(dummy_inner));

        return Ok((
            SharedState {
                inner,
                vault: Arc::new(Mutex::new(vault)),
                update_store,
                calib_gate: Arc::new(tokio::sync::Mutex::new(())),
                poll_gate: Arc::new(tokio::sync::Mutex::new(())),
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
    let prefs = store.load_workspace_prefs().unwrap_or_default();
    mirror_prefs_into_workspace(&mut saved_ws, &prefs, initial_paused);
    let _ = store.reconcile_notifications_on_startup(
        &era,
        active_key_connected,
        venue_display_label(venue),
        aras.autonomy_paused,
        now_ms,
    );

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
        prefs,
        outbound_ip: "Detecting...".to_string(),
        v1_migrated,
        calibration: CalibrationState::uncalibrated(),
        last_cycle_ms: 0,
        last_market_poll_ms: 0,
        last_history_refresh_ms: 0,
        last_clock_offset_ms: 0,
        orders_executed: 0,
        live_confirmed_session: false,
        activity_events: Vec::new(),
        held_floors: BTreeMap::new(),
        halted_order_symbols: BTreeMap::new(),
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
            poll_gate: Arc::new(tokio::sync::Mutex::new(())),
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
        .route("/api/state", get(get_bootstrap))
        .route("/api/bootstrap", get(get_bootstrap))
        .route("/api/stream", get(get_stream))
        .route("/api/prefs", get(get_prefs).post(post_prefs))
        .route("/api/workspace", post(post_workspace))
        .route("/api/aras/recalibrate", post(post_aras_recalibrate))
        .route("/api/notifications", get(get_notifications))
        .route("/api/notifications/action", post(post_notifications_action))
        .route("/api/flows/resolve", post(post_resolve_flow))
        .route("/api/flows/simulate-deposit", post(post_simulate_deposit))
        .route(
            "/api/compliance/simulate-flip",
            post(post_simulate_compliance_flip),
        )
        .route("/api/statements/:file", get(get_statement_export))
        .route("/api/zakat/:file", get(get_zakat_export))
        .route("/api/settings/binance/save", post(post_save_binance))
        .route("/api/exchange/key", post(post_save_binance))
        .route(
            "/api/settings/binance/disconnect",
            post(post_disconnect_binance),
        )
        .route("/api/settings/venue", post(post_switch_venue))
        .route("/api/settings/calibrate", post(post_calibrate))
        .route("/api/engine/toggle", post(post_engine_toggle))
        .route("/api/settings/binance/verify", post(post_verify_binance))
        .route("/api/settings/ip", get(get_settings_ip))
        .route("/api/settings/ip/acknowledge", post(post_acknowledge_ip))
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
    // Run non-blocking startup calibration (`initializing -> syncing_feeds -> calibrating_priors -> ready`)
    // on every app/server boot so top-center progress and Notification Center update live.
    let _ = start_nonblocking_aras_calibration(shared, "startup");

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
                                let _ = st.store.upsert_notification(&NotificationUpsert {
                                    dedup_key: "outbound_ip_change",
                                    category: "security",
                                    severity: "warning",
                                    title: "Outbound IPv4 address changed",
                                    body: &format!(
                                        "New device IP {ip} detected. Update your Binance Live API IP allowlist if IP restriction is enabled."
                                    ),
                                    target_view: "settings",
                                    target_card: "",
                                    resolved: false,
                                    increment_occurrence: true,
                                    reopen_unread: true,
                                    now_ms: now_unix_ms(),
                                });
                                push_activity_event_typed(
                                    &mut st,
                                    ActivityKind::Shield,
                                    None,
                                    "Outbound IPv4 address changed",
                                    "Update your Binance Live API IP allowlist if IP restriction is enabled.",
                                    Vec::new(),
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

    // 2. Startup Initial Calibration (sequenced cleanly after boot calibration gate to avoid
    // cold-boot 72-socket bursts on Windows) + fast 3s cold-boot retry + steady 20s Live Market Poller.
    {
        let mkt_state = shared.clone();
        tokio::spawn(async move {
            // Yield briefly so `start_nonblocking_aras_calibration` acquires `calib_gate` first
            // and populates `1d`/`4h`/`15m`/`5m` history + initial 9-coin decision cycle cleanly.
            tokio::time::sleep(Duration::from_millis(80)).await;
            {
                let _wait_boot_cal = mkt_state.calib_gate.lock().await;
            }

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
                let quotes_ready = mkt_state
                    .inner
                    .lock()
                    .map(|st| st.quotes.len() >= APPROVED_COINS.len())
                    .unwrap_or(false);
                if !quotes_ready {
                    poll_live_market_and_evaluate(&mkt_state).await;
                }
            }

            // Fast 3s cold-boot retries if Windows DNS/Firewall delayed initial socket warmup.
            for _ in 0..3 {
                let quotes_ready = mkt_state
                    .inner
                    .lock()
                    .map(|st| st.quotes.len() >= APPROVED_COINS.len())
                    .unwrap_or(false);
                if quotes_ready {
                    break;
                }
                tokio::time::sleep(Duration::from_secs(3)).await;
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

    let initial_geom: Option<WindowGeometry> = shared
        .inner
        .lock()
        .ok()
        .and_then(|st| st.store.load_window_geometry().ok().flatten());
    let geom_inner = Arc::clone(&shared.inner);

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
    let webview_data_dir = Some(
        cfg.data_dir
            .parent()
            .map(|p| p.join("webview"))
            .unwrap_or_else(|| updater::sbta_user_root_dir().join("webview")),
    );
    match launch_native_window_with_geometry_and_data_dir(
        &url,
        "SBTA",
        initial_geom,
        webview_data_dir,
        move |geom| {
            if let Ok(mut st) = geom_inner.lock() {
                st.prefs.window_geometry = Some(geom.clone());
                let _ = st.store.save_window_geometry(&geom);
            }
        },
    ) {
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

    static MOCK_ENV_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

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
                venue: Some("live".to_string()),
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
                venue: Some("testnet".to_string()),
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
            Some(Json(DisconnectBinanceReq {
                venue: Some("testnet".to_string()),
            })),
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

    #[tokio::test]
    async fn unified_auto_detect_key_isolates_live_vs_paper_eras_and_dedups_connection_notification() {
        use axum::http::HeaderMap;
        let _env_guard = MOCK_ENV_LOCK.lock().await;

        // Share the same env-var lock via sequential inline mock setup on distinct loopback servers.
        let make_klines = || {
            let now = (now_unix_ms().max(1) as u64) - 60_000;
            let mut rows = Vec::with_capacity(28);
            for i in 0..28_u64 {
                let close_t = now - (28 - i) * 900_000;
                let open_t = close_t - 899_999;
                let p = 90_000.0 * (1.0 + (i as f64) * 0.0004);
                rows.push(json!([
                    open_t,
                    format!("{p:.2}"),
                    format!("{:.2}", p * 1.001),
                    format!("{:.2}", p * 0.999),
                    format!("{p:.2}"),
                    "95.0",
                    close_t
                ]));
            }
            Value::Array(rows)
        };

        // Mock Official Live server: accepts ONLY `liveOnlyKey7777` (with withdrawals disabled), rejects others with `-2015`.
        let live_app = Router::new()
            .route(
                "/api/v3/time",
                get(|| async { Json(json!({ "serverTime": now_unix_ms() })) }),
            )
            .route(
                "/api/v3/account",
                get(|headers: HeaderMap| async move {
                    let k = headers
                        .get("X-MBX-APIKEY")
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("");
                    if k == "liveOnlyKey7777" {
                        (
                            StatusCode::OK,
                            Json(json!({
                                "accountType": "SPOT",
                                "canTrade": true,
                                "canWithdraw": true,
                                "permissions": ["SPOT"],
                                "balances": [
                                    { "asset": "USDT", "free": "12000.00", "locked": "0.00" }
                                ]
                            })),
                        )
                    } else {
                        (
                            StatusCode::UNAUTHORIZED,
                            Json(json!({ "code": -2015, "msg": "Invalid API-key, IP, or permissions for action." })),
                        )
                    }
                }),
            )
            .route(
                "/sapi/v1/account/apiRestrictions",
                get(|| async {
                    Json(json!({
                        "ipRestrict": true,
                        "enableReading": true,
                        "enableSpotAndMarginTrading": true,
                        "enableWithdrawals": false,
                        "enableMargin": false,
                        "enableFutures": false
                    }))
                }),
            )
            .route(
                "/api/v3/ticker/24hr",
                get(|AxumQuery(params): AxumQuery<BTreeMap<String, String>>| async move {
                    let sym = params.get("symbol").cloned().unwrap_or_default();
                    Json(json!({ "symbol": sym, "lastPrice": "90000.00", "priceChangePercent": "1.20" }))
                }),
            )
            .route("/api/v3/klines", get(move || async move { Json(make_klines()) }))
            .route("/api/v3/myTrades", get(|| async { Json(json!([])) }));

        // Mock Spot Testnet server: accepts ONLY `testOnlyKey3333`, rejects others with `-2015`.
        let test_app = Router::new()
            .route(
                "/api/v3/time",
                get(|| async { Json(json!({ "serverTime": now_unix_ms() })) }),
            )
            .route(
                "/api/v3/account",
                get(|headers: HeaderMap| async move {
                    let k = headers
                        .get("X-MBX-APIKEY")
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("");
                    if k == "testOnlyKey3333" {
                        (
                            StatusCode::OK,
                            Json(json!({
                                "accountType": "SPOT",
                                "canTrade": true,
                                "canWithdraw": false,
                                "permissions": ["SPOT"],
                                "balances": [
                                    { "asset": "USDT", "free": "2500.00", "locked": "0.00" }
                                ]
                            })),
                        )
                    } else {
                        (
                            StatusCode::UNAUTHORIZED,
                            Json(json!({ "code": -2015, "msg": "Invalid API-key, IP, or permissions for action." })),
                        )
                    }
                }),
            )
            .route(
                "/api/v3/ticker/24hr",
                get(|AxumQuery(params): AxumQuery<BTreeMap<String, String>>| async move {
                    let sym = params.get("symbol").cloned().unwrap_or_default();
                    Json(json!({ "symbol": sym, "lastPrice": "90000.00", "priceChangePercent": "1.20" }))
                }),
            )
            .route("/api/v3/klines", get(move || async move { Json(make_klines()) }))
            .route("/api/v3/myTrades", get(|| async { Json(json!([])) }));

        let l_live = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind live");
        let addr_live = l_live.local_addr().expect("live addr");
        let srv_live = tokio::spawn(async move {
            let _ = axum::serve(l_live, live_app).await;
        });

        let l_test = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind test");
        let addr_test = l_test.local_addr().expect("test addr");
        let srv_test = tokio::spawn(async move {
            let _ = axum::serve(l_test, test_app).await;
        });

        std::env::set_var("SBTA_BINANCE_MAINNET_BASE", format!("http://{addr_live}"));
        std::env::set_var("SBTA_BINANCE_TESTNET_BASE", format!("http://{addr_test}"));

        let tmp = std::env::temp_dir().join(format!(
            "sbta_unified_autodetect_test_{}_{}",
            std::process::id(),
            rand::random::<u32>()
        ));
        let (shared, _) = setup_shared_state(&make_test_cfg(tmp.clone(), false)).expect("setup");

        // 1. Unified `{ api_key, api_secret }` with NO `venue` auto-detects Testnet (`era == "paper"`).
        let r_test = post_save_binance(
            State(shared.clone()),
            Json(SaveBinanceReq {
                venue: None,
                api_key: "testOnlyKey3333".to_string(),
                api_secret: "testOnlySecret3333".to_string(),
            }),
        )
        .await;
        assert_eq!(r_test.status(), StatusCode::OK);
        let Json(s_paper) = get_bootstrap(State(shared.clone())).await;
        assert_eq!(s_paper["venue"], "testnet");
        assert_eq!(s_paper["era"], "paper");
        assert_eq!(s_paper["ipMonitoringRequired"], false);
        assert_eq!(s_paper["zakat"]["venue_badge"], "Practice Preview");
        assert_eq!(s_paper["portfolio"]["cashUsd"], 2500.0);

        // 2. Unified `{ api_key, api_secret }` with NO `venue` auto-detects Live (`era == "live"`, paused=true!).
        let r_live = post_save_binance(
            State(shared.clone()),
            Json(SaveBinanceReq {
                venue: None,
                api_key: "liveOnlyKey7777".to_string(),
                api_secret: "liveOnlySecret7777".to_string(),
            }),
        )
        .await;
        assert_eq!(r_live.status(), StatusCode::OK);
        let Json(s_live) = get_bootstrap(State(shared.clone())).await;
        assert_eq!(s_live["venue"], "live");
        assert_eq!(s_live["era"], "live");
        assert_eq!(s_live["engine"]["paused"], true, "Live must NEVER auto-activate");
        assert_eq!(s_live["ipMonitoringRequired"], true);
        assert_eq!(s_live["portfolio"]["cashUsd"], 12000.0, "strict live vs paper era isolation");

        // `dedup_key = "binance_connection"` updated in-place (occurrences == 2, single row!).
        let notifs = s_live["notifications"].as_array().expect("notifications");
        let conn_rows: Vec<&Value> = notifs
            .iter()
            .filter(|n| n["dedup_key"] == "binance_connection")
            .collect();
        assert_eq!(conn_rows.len(), 1);
        assert_eq!(conn_rows[0]["occurrences"], 2);
        assert_eq!(conn_rows[0]["resolved"], true);

        // 3. Unified disconnect with empty body disconnects cleanly and pauses.
        let r_disc = post_disconnect_binance(State(shared.clone()), None).await;
        assert_eq!(r_disc.status(), StatusCode::OK);
        let Json(s_disc) = get_bootstrap(State(shared.clone())).await;
        assert_eq!(s_disc["apiKeyConnected"], false);
        assert_eq!(s_disc["portfolio"]["equityMicro"], 0);

        std::env::remove_var("SBTA_BINANCE_MAINNET_BASE");
        std::env::remove_var("SBTA_BINANCE_TESTNET_BASE");
        srv_live.abort();
        srv_test.abort();
        let _ = fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn prefs_hijri_recalibrate_live_activity_and_notifications_full_lifecycle() {
        let tmp = std::env::temp_dir().join(format!(
            "sbta_full_lifecycle_test_{}_{}",
            std::process::id(),
            rand::random::<u32>()
        ));
        let (shared, tick_ms) = setup_shared_state(&make_test_cfg(tmp.clone(), true)).expect("setup dummy qa");
        spawn_background_loops(&shared, tick_ms);

        // 1. Immediately after boot, `calibration_status` starts non-blocking startup calibration
        // and `aras_calibration` + `balance_flow:flw_pending_250` exist in Notification Center!
        let Json(initial_state) = get_bootstrap(State(shared.clone())).await;
        assert!(initial_state["server_time_utc"].as_str().unwrap_or("").ends_with('Z'));
        assert!(initial_state["hijri_calendar"]["year"].as_i64().unwrap_or(0) >= 1447);
        assert!(!initial_state["hijri_calendar"]["formatted"].as_str().unwrap_or("").is_empty());

        // Wait for non-blocking startup calibration to reach `stage == "ready"`.
        for _ in 0..30 {
            let st_now = get_bootstrap(State(shared.clone())).await.0;
            if st_now["calibration_status"]["stage"] == "ready" {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let Json(ready_state) = get_bootstrap(State(shared.clone())).await;
        assert_eq!(ready_state["calibration_status"]["stage"], "ready");
        assert_eq!(ready_state["calibration_status"]["active"], false);
        assert_eq!(ready_state["calibration_status"]["progress_pct"], 100);
        assert_eq!(
            ready_state["live_activity"]["watching"].as_array().map(Vec::len),
            Some(9)
        );
        // System-wide scanning/calibrated state must NEVER force `focus_symbol = "BTC"` when not single-coin!
        let act_kind = ready_state["live_activity"]["activity_kind"].as_str().unwrap_or("");
        assert!(!act_kind.is_empty());

        // 2. Save user_name, card_order permutation, and collapsed_groups via `POST /api/prefs`.
        let custom_order = vec![
            "activity", "portfolio", "coins", "holdings", "learning", "trades", "zakat", "statements",
        ];
        let prefs_resp = post_prefs(
            State(shared.clone()),
            Json(json!({
                "user_name": "  Tariq  ",
                "card_order": custom_order,
                "collapsed_groups": { "activity.older": true, "coins.overflow": true }
            })),
        )
        .await;
        assert_eq!(prefs_resp.status(), StatusCode::OK);

        // Invalid card_order permutation must fail validation cleanly with HTTP 400.
        let bad_prefs = post_prefs(
            State(shared.clone()),
            Json(json!({ "card_order": ["portfolio", "bogus_card"] })),
        )
        .await;
        assert_eq!(bad_prefs.status(), StatusCode::BAD_REQUEST);

        // 3. Trigger manual recalibration (`POST /api/aras/recalibrate`) -> preserves learned state & dedups `aras_calibration`.
        // Pause first so the simulated market feed cannot legitimately learn during the measurement window.
        let pause_resp = post_engine_toggle(
            State(shared.clone()),
            Json(EngineToggleReq {
                paused: true,
                confirm_live: None,
            }),
        )
        .await;
        assert_eq!(pause_resp.status(), StatusCode::OK);
        let hash_before = shared.inner.lock().expect("lock").aras.param_hash();
        let recal_resp = post_aras_recalibrate(
            State(shared.clone()),
            Some(Json(ArasRecalibrateReq {
                trigger: Some("manual".to_string()),
            })),
        )
        .await;
        assert_eq!(recal_resp.status(), StatusCode::OK);
        for _ in 0..30 {
            let st_now = get_bootstrap(State(shared.clone())).await.0;
            if st_now["calibration_status"]["stage"] == "ready"
                && st_now["calibration_status"]["trigger"] == "manual"
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let hash_after = shared.inner.lock().expect("lock").aras.param_hash();
        assert_eq!(hash_before, hash_after, "recalibrate must never wipe learned weights");

        // 4. Resolve quarantined balance flow `flw_pending_250` -> linked notification auto-resolves!
        let flow_resp = post_resolve_flow(
            State(shared.clone()),
            Json(ResolveFlowReq {
                flow_id: "flw_pending_250".to_string(),
                classification: "personal_transfer".to_string(),
            }),
        )
        .await;
        assert_eq!(flow_resp.status(), StatusCode::OK);

        let Json(notifs_res) = get_notifications(State(shared.clone())).await;
        let items = notifs_res["notifications"].as_array().expect("notifs array");
        let cal_notif = items
            .iter()
            .find(|n| n["dedup_key"] == "aras_calibration")
            .expect("aras_calibration present");
        assert!(cal_notif["occurrences"].as_i64().unwrap_or(0) >= 2);
        assert_eq!(cal_notif["resolved"], true);

        let flow_notif = items
            .iter()
            .find(|n| n["dedup_key"] == "balance_flow:flw_pending_250")
            .expect("flow notif present");
        assert_eq!(flow_notif["resolved"], true);
        assert_eq!(flow_notif["read"], true);

        // 5. Notification Center user actions: mark_all_read -> unread == 0; dismiss -> count - 1; clear_all -> 0.
        let r_read_all = post_notifications_action(
            State(shared.clone()),
            Json(NotificationActionReq {
                action: "mark_all_read".to_string(),
                id: None,
                dedup_key: None,
            }),
        )
        .await;
        assert_eq!(r_read_all.status(), StatusCode::OK);
        assert_eq!(
            get_notifications(State(shared.clone())).await.0["unread_notifications_count"],
            0
        );

        let r_dismiss = post_notifications_action(
            State(shared.clone()),
            Json(NotificationActionReq {
                action: "dismiss".to_string(),
                id: None,
                dedup_key: Some("aras_calibration".to_string()),
            }),
        )
        .await;
        assert_eq!(r_dismiss.status(), StatusCode::OK);

        let r_clear = post_notifications_action(
            State(shared.clone()),
            Json(NotificationActionReq {
                action: "clear_all".to_string(),
                id: None,
                dedup_key: None,
            }),
        )
        .await;
        assert_eq!(r_clear.status(), StatusCode::OK);
        assert_eq!(
            get_notifications(State(shared.clone())).await.0["notifications"]
                .as_array()
                .map(Vec::len),
            Some(0)
        );

        let _ = fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn ten_minute_decision_engine_90d_history_live_microstructure_and_fast_floor_stop_work() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let _env_guard = MOCK_ENV_LOCK.lock().await;

        let orders_posted = Arc::new(AtomicUsize::new(0));
        let orders_counter = Arc::clone(&orders_posted);
        let btc_crash = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let btc_crash_ticker = Arc::clone(&btc_crash);
        let btc_crash_book = Arc::clone(&btc_crash);

        let mock_app = Router::new()
            .route(
                "/api/v3/time",
                get(|| async { Json(json!({ "serverTime": now_unix_ms() })) }),
            )
            .route(
                "/api/v3/exchangeInfo",
                get(|AxumQuery(params): AxumQuery<BTreeMap<String, String>>| async move {
                    let sym = params.get("symbol").cloned().unwrap_or_else(|| "BTCUSDT".to_string());
                    let base = sym.strip_suffix("USDT").unwrap_or("BTC");
                    Json(json!({
                        "symbols": [{
                            "symbol": sym,
                            "status": "TRADING",
                            "baseAsset": base,
                            "quoteAsset": "USDT",
                            "baseAssetPrecision": 8,
                            "quotePrecision": 8,
                            "orderTypes": ["LIMIT", "MARKET"],
                            "filters": [
                                { "filterType": "LOT_SIZE", "minQty": "0.00010000", "maxQty": "9000.00000000", "stepSize": "0.00010000" },
                                { "filterType": "NOTIONAL", "minNotional": "10.00000000" }
                            ]
                        }]
                    }))
                }),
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
                            { "asset": "USDT", "free": "6000.00", "locked": "0.0" },
                            { "asset": "BTC", "free": "0.05", "locked": "0.0" }
                        ]
                    }))
                }),
            )
            .route(
                "/api/v3/ticker/24hr",
                get(move |AxumQuery(params): AxumQuery<BTreeMap<String, String>>| {
                    let crashed = btc_crash_ticker.load(Ordering::SeqCst);
                    async move {
                        let sym = params.get("symbol").cloned().unwrap_or_default();
                        let (px, chg) = if sym == "BTCUSDT" {
                            if crashed {
                                ("70000.00", "-12.50")
                            } else {
                                ("80000.00", "2.40")
                            }
                        } else if sym == "PAXGUSDT" {
                            ("2650.00", "1.10")
                        } else {
                            ("28.00", "1.45")
                        };
                        Json(json!({
                            "symbol": sym,
                            "lastPrice": px,
                            "priceChangePercent": chg
                        }))
                    }
                }),
            )
            .route(
                "/api/v3/ticker/bookTicker",
                get(move |AxumQuery(params): AxumQuery<BTreeMap<String, String>>| {
                    let crashed = btc_crash_book.load(Ordering::SeqCst);
                    async move {
                        let sym = params.get("symbol").cloned().unwrap_or_default();
                        let (bid, ask) = if sym == "BTCUSDT" {
                            if crashed {
                                ("69995.00", "70005.00")
                            } else {
                                ("79996.00", "80004.00")
                            }
                        } else {
                            ("27.99", "28.01")
                        };
                        Json(json!({
                            "symbol": sym,
                            "bidPrice": bid,
                            "bidQty": "2.5",
                            "askPrice": ask,
                            "askQty": "2.2"
                        }))
                    }
                }),
            )
            .route(
                "/api/v3/klines",
                get(|AxumQuery(params): AxumQuery<BTreeMap<String, String>>| async move {
                    let sym = params.get("symbol").cloned().unwrap_or_default();
                    let interval = params
                        .get("interval")
                        .cloned()
                        .unwrap_or_else(|| "15m".to_string());
                    let limit: u64 = params
                        .get("limit")
                        .and_then(|s| s.parse().ok())
                        .unwrap_or(60)
                        .min(300);
                    let step_ms: u64 = match interval.as_str() {
                        "1d" => 86_400_000,
                        "4h" => 14_400_000,
                        "5m" => 300_000,
                        _ => 900_000,
                    };
                    let base_px = if sym == "BTCUSDT" {
                        80_000.0
                    } else if sym == "PAXGUSDT" {
                        2_650.0
                    } else {
                        28.0
                    };
                    let now = (now_unix_ms().max(1) as u64) - 60_000;
                    let mut rows = Vec::with_capacity(limit as usize);
                    for i in 0..limit {
                        let close_t = now - (limit - i) * step_ms;
                        let open_t = close_t.saturating_sub(step_ms - 1);
                        let p = base_px * (0.94 + (i as f64 / limit.max(1) as f64) * 0.06);
                        let vol = 150.0 + (i % 11) as f64 * 12.0;
                        let quote_vol = vol * p;
                        let tb_base = vol * 0.58;
                        let tb_quote = quote_vol * 0.58;
                        let trades = 320_u64 + (i % 17) * 25;
                        rows.push(json!([
                            open_t,
                            format!("{p:.4}"),
                            format!("{:.4}", p * 1.004),
                            format!("{:.4}", p * 0.996),
                            format!("{p:.4}"),
                            format!("{vol:.4}"),
                            close_t,
                            format!("{quote_vol:.4}"),
                            trades,
                            format!("{tb_base:.4}"),
                            format!("{tb_quote:.4}"),
                            "0"
                        ]));
                    }
                    Json(Value::Array(rows))
                }),
            )
            .route("/api/v3/myTrades", get(|| async { Json(json!([])) }))
            .route(
                "/api/v3/order",
                post(move |AxumQuery(params): AxumQuery<BTreeMap<String, String>>| {
                    let cnt = Arc::clone(&orders_counter);
                    async move {
                        cnt.fetch_add(1, Ordering::SeqCst);
                        let sym = params.get("symbol").cloned().unwrap_or_else(|| "BTCUSDT".to_string());
                        let _side = params.get("side").cloned().unwrap_or_else(|| "SELL".to_string());
                        let cid = params
                            .get("newClientOrderId")
                            .cloned()
                            .unwrap_or_else(|| "cid_1".to_string());
                        Json(json!({
                            "symbol": sym,
                            "orderId": 987654,
                            "clientOrderId": cid,
                            "status": "FILLED",
                            "executedQty": "0.05000000",
                            "cummulativeQuoteQty": "3500.00000000",
                            "fills": [
                                { "price": "70000.00", "qty": "0.05000000", "commission": "3.50", "commissionAsset": "USDT" }
                            ]
                        }))
                        .into_response()
                    }
                }),
            );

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
            "sbta_10m_situational_test_{}_{}",
            std::process::id(),
            rand::random::<u32>()
        ));
        let (shared, _) = setup_shared_state(&make_test_cfg(tmp.clone(), false)).expect("setup");

        // 1. Save Testnet key -> runs initial calibration, caches 90d `1d` + 180 `4h` history in SQLite,
        // wires `on_live_microstructure_detail` across all 9 Halal coins, and persists `decision_cycle`.
        let save_res = post_save_binance(
            State(shared.clone()),
            Json(SaveBinanceReq {
                venue: Some("testnet".to_string()),
                api_key: "testnetSituationalKey1234".to_string(),
                api_secret: "testnetSituationalSec1234".to_string(),
            }),
        )
        .await;
        assert_eq!(save_res.status(), StatusCode::OK);

        // Run one 20s poll while still PAUSED -> updates live_micro across all 9 coins, ZERO orders sent!
        poll_live_market_and_evaluate(&shared).await;
        assert_eq!(orders_posted.load(Ordering::SeqCst), 0);

        {
            let st = shared.inner.lock().expect("lock");
            assert_eq!(st.aras.bars_1d.len(), 9, "all 9 coins must have 90d 1d history");
            assert_eq!(st.aras.bars_4h.len(), 9, "all 9 coins must have 30d 4h history");
            assert_eq!(st.aras.bars_5m.len(), 9, "all 9 coins must have 5m history");
            assert!(
                st.aras.live_micro_detail.len() >= 9,
                "on_live_microstructure_detail must populate all 9 Halal coins"
            );
            let btc_1d = st
                .store
                .load_historical_bars("BTC", "1d")
                .expect("load 1d")
                .expect("cached in sqlite");
            assert_eq!(btc_1d.1.len(), 90);
            let persisted_cycle = st
                .store
                .latest_decision_cycle("paper")
                .expect("query cycle")
                .expect("persisted decision cycle");
            assert!(persisted_cycle.cycle_id >= 1);
        }

        let Json(snap) = get_bootstrap(State(shared.clone())).await;
        let dc = &snap["decision_cycle"];
        assert_eq!(dc["decision_interval_secs"], 600);
        let countdown = dc["next_decision_in_secs"].as_u64().unwrap_or(999);
        assert!(countdown <= 600 && countdown > 0);
        let coin_decs = dc["coin_decisions"].as_array().expect("9 coin_decisions");
        assert_eq!(coin_decs.len(), 9);
        for cd in coin_decs {
            let verdict = cd["decision"].as_str().unwrap_or("");
            assert!(
                matches!(verdict, "HOLD" | "BUY" | "SELL"),
                "verdict must be HOLD/BUY/SELL, got {verdict}"
            );
            assert!(!cd["old_history_note"].as_str().unwrap_or("").is_empty());
            assert!(!cd["market_flow_note"].as_str().unwrap_or("").is_empty());
            assert!(!cd["reason"].as_str().unwrap_or("").is_empty());
            // Ensure zero forbidden tokens / em-dashes in user-facing summaries & reasons.
            for txt in [
                cd["reason"].as_str().unwrap_or(""),
                cd["old_history_note"].as_str().unwrap_or(""),
                cd["market_flow_note"].as_str().unwrap_or(""),
                dc["old_history_summary"].as_str().unwrap_or(""),
                dc["full_market_summary"].as_str().unwrap_or(""),
                dc["current_situation_summary"].as_str().unwrap_or(""),
            ] {
                assert!(!txt.contains('\u{2014}'), "em-dash forbidden in: {txt}");
                assert!(!txt.contains("bps"), "bps forbidden in: {txt}");
                assert!(!txt.contains("SQLite"), "SQLite forbidden in: {txt}");
                assert!(!txt.contains("OU-Kalman"), "OU-Kalman forbidden in: {txt}");
            }
        }

        // 2. Crash BTC below protective floor while STILL PAUSED -> fail-closed: ZERO orders!
        btc_crash.store(true, Ordering::SeqCst);
        poll_live_market_and_evaluate(&shared).await;
        assert_eq!(
            orders_posted.load(Ordering::SeqCst),
            0,
            "must never place orders while paused even on floor breach"
        );

        // The held BTC floor is anchored (ratchets up only) and must NOT follow the crashed mark down.
        let anchored_floor = {
            let st = shared.inner.lock().expect("lock");
            let f = st.held_floors.get("BTC").copied().unwrap_or(0.0);
            let px = st
                .quotes
                .get("BTC")
                .map(|q| (q.price_micro as f64) / 1_000_000.0)
                .unwrap_or(0.0);
            assert!((px - 70_000.0).abs() < 1.0, "crashed mark applied, got {px}");
            f
        };
        assert!(
            anchored_floor > 70_000.0,
            "anchored floor {anchored_floor} must stay above crashed $70k mark"
        );

        // 3. Unpause on Testnet -> next fast 20s poll executes ONE immediate protective Spot SELL
        // without waiting for the 10-minute cycle (no BUY: cycle just ran at activation and is not due).
        let unpause_res = post_engine_toggle(
            State(shared.clone()),
            Json(EngineToggleReq {
                paused: false,
                confirm_live: None,
            }),
        )
        .await;
        assert_eq!(unpause_res.status(), StatusCode::OK);
        poll_live_market_and_evaluate(&shared).await;
        // The activation handler also spawns a background poll; whichever poll wins the gate sells.
        for _ in 0..60 {
            if orders_posted.load(Ordering::SeqCst) >= 1 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(
            orders_posted.load(Ordering::SeqCst),
            1,
            "exactly one protective floor SELL expected"
        );
        {
            let st = shared.inner.lock().expect("lock");
            let fills = st.store.list_fills("paper", 10).expect("fills");
            assert!(fills.iter().any(|f| f.side == "SELL" && f.symbol == "BTCUSDT"));
        }

        std::env::remove_var("SBTA_BINANCE_TESTNET_BASE");
        std::env::remove_var("SBTA_BINANCE_MAINNET_BASE");
        srv.abort();
        let _ = fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn ambiguous_order_halt_persists_blocks_duplicate_retries_and_auto_resolves_on_sync() {
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        let _env_guard = MOCK_ENV_LOCK.lock().await;

        let post_order_calls = Arc::new(AtomicUsize::new(0));
        let post_order_counter = Arc::clone(&post_order_calls);
        let query_order_calls = Arc::new(AtomicUsize::new(0));
        let query_order_counter = Arc::clone(&query_order_calls);
        let btc_crash = Arc::new(AtomicBool::new(false));
        let btc_crash_ticker = Arc::clone(&btc_crash);

        let mock_app = Router::new()
            .route(
                "/api/v3/time",
                get(|| async { Json(json!({ "serverTime": now_unix_ms() })) }),
            )
            .route(
                "/api/v3/exchangeInfo",
                get(|AxumQuery(params): AxumQuery<BTreeMap<String, String>>| async move {
                    let sym = params
                        .get("symbol")
                        .cloned()
                        .unwrap_or_else(|| "BTCUSDT".to_string());
                    let base = sym.strip_suffix("USDT").unwrap_or("BTC");
                    Json(json!({
                        "symbols": [{
                            "symbol": sym,
                            "status": "TRADING",
                            "baseAsset": base,
                            "quoteAsset": "USDT",
                            "baseAssetPrecision": 8,
                            "quotePrecision": 8,
                            "orderTypes": ["LIMIT", "MARKET"],
                            "filters": [
                                { "filterType": "LOT_SIZE", "minQty": "0.00010000", "maxQty": "9000.00000000", "stepSize": "0.00010000" },
                                { "filterType": "NOTIONAL", "minNotional": "10.00000000" }
                            ]
                        }]
                    }))
                }),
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
                            { "asset": "USDT", "free": "2000.00", "locked": "0.0" },
                            { "asset": "BTC", "free": "0.05", "locked": "0.0" }
                        ]
                    }))
                }),
            )
            .route(
                "/api/v3/ticker/24hr",
                get(move |AxumQuery(params): AxumQuery<BTreeMap<String, String>>| {
                    let crashed = btc_crash_ticker.load(Ordering::SeqCst);
                    async move {
                        let sym = params.get("symbol").cloned().unwrap_or_default();
                        let px = if sym == "BTCUSDT" {
                            if crashed {
                                "70000.00"
                            } else {
                                "80000.00"
                            }
                        } else {
                            "28.00"
                        };
                        Json(json!({
                            "symbol": sym,
                            "lastPrice": px,
                            "priceChangePercent": "1.20"
                        }))
                    }
                }),
            )
            .route(
                "/api/v3/klines",
                get(|AxumQuery(params): AxumQuery<BTreeMap<String, String>>| async move {
                    let sym = params.get("symbol").cloned().unwrap_or_default();
                    let base_px = if sym == "BTCUSDT" { 80_000.0 } else { 28.0 };
                    let now = (now_unix_ms().max(1) as u64) - 60_000;
                    let mut rows = Vec::with_capacity(40);
                    for i in 0..40_u64 {
                        let close_t = now - (40 - i) * 900_000;
                        let open_t = close_t - 899_999;
                        let p = base_px * (0.98 + (i as f64 / 40.0) * 0.02);
                        rows.push(json!([
                            open_t,
                            format!("{p:.4}"),
                            format!("{:.4}", p * 1.003),
                            format!("{:.4}", p * 0.997),
                            format!("{p:.4}"),
                            "120.0",
                            close_t,
                            "9600000.0",
                            240,
                            "70.0",
                            "5600000.0",
                            "0"
                        ]));
                    }
                    Json(Value::Array(rows))
                }),
            )
            .route("/api/v3/myTrades", get(|| async { Json(json!([])) }))
            .route(
                "/api/v3/order",
                post(move || {
                    let cnt = Arc::clone(&post_order_counter);
                    async move {
                        cnt.fetch_add(1, Ordering::SeqCst);
                        // Ambiguous 504 Gateway Timeout on POST /api/v3/order!
                        (
                            StatusCode::GATEWAY_TIMEOUT,
                            Json(json!({ "code": -1007, "msg": "Timeout waiting for response from backend server. Send status unknown." })),
                        )
                    }
                })
                .get(move || {
                    let qcnt = Arc::clone(&query_order_counter);
                    async move {
                        qcnt.fetch_add(1, Ordering::SeqCst);
                        // Ambiguous 504 on `origClientOrderId` lookup -> adapter returns `HaltedUnknownState`!
                        (
                            StatusCode::GATEWAY_TIMEOUT,
                            Json(json!({ "code": -1007, "msg": "Timeout querying order status." })),
                        )
                    }
                }),
            );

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
            "sbta_ambiguous_halt_test_{}_{}",
            std::process::id(),
            rand::random::<u32>()
        ));
        let (shared, _) = setup_shared_state(&make_test_cfg(tmp.clone(), false)).expect("setup");

        // 1. Connect Testnet key -> anchors BTC protective floor around ~$78.9k on $80k mark.
        let save_res = post_save_binance(
            State(shared.clone()),
            Json(SaveBinanceReq {
                venue: Some("testnet".to_string()),
                api_key: "testnetAmbiguousKey12345".to_string(),
                api_secret: "testnetAmbiguousSec12345".to_string(),
            }),
        )
        .await;
        assert_eq!(save_res.status(), StatusCode::OK);
        poll_live_market_and_evaluate(&shared).await;

        // Verify conservative wallet-vs-accounting equity cap basis (`min(wallet, accounting)`).
        {
            let mut st = shared.inner.lock().expect("lock");
            // Wallet equity = $2,000 cash + 0.05 * $80,000 ($4,000) = $6,000.
            // Inflate accounting net_capital_micro artificially to $20,000 (simulating an unclassified $14k outflow).
            st.net_capital_micro = 20_000_000_000;
            st.trading_profit_micro = 0;
            let (wallet_eq, conservative_eq) = wallet_and_conservative_equity_micro(&st);
            assert_eq!(wallet_eq, 6_000_000_000);
            assert_eq!(
                conservative_eq, 6_000_000_000,
                "cap basis must clamp down to real wallet equity when accounting equity is higher"
            );
        }

        // 2. Unpause on Testnet, then crash BTC below protective floor while `/api/v3/order` returns ambiguous 504.
        let unpause_res = post_engine_toggle(
            State(shared.clone()),
            Json(EngineToggleReq {
                paused: false,
                confirm_live: None,
            }),
        )
        .await;
        assert_eq!(unpause_res.status(), StatusCode::OK);
        tokio::time::sleep(Duration::from_millis(200)).await;

        btc_crash.store(true, Ordering::SeqCst);
        poll_live_market_and_evaluate(&shared).await;

        assert_eq!(
            post_order_calls.load(Ordering::SeqCst),
            1,
            "first floor breach attempts exactly 1 POST /api/v3/order"
        );
        assert_eq!(
            query_order_calls.load(Ordering::SeqCst),
            1,
            "adapter checked origClientOrderId once before halting"
        );

        // Verify per-symbol halt persisted in AppInner, SQLite, and critical Notification Center row!
        {
            let st = shared.inner.lock().expect("lock");
            assert!(
                st.halted_order_symbols.contains_key("BTC"),
                "BTC must be halted after HaltedUnknownState"
            );
            let persisted = st
                .store
                .get_kv("halted_orders:paper")
                .expect("kv")
                .expect("persisted halted_orders:paper");
            assert!(persisted.get("BTC").is_some());
            let notifs = st.store.list_notifications(false, 50).expect("notifs");
            let crit = notifs
                .iter()
                .find(|n| n.dedup_key == "order_unknown_state:btc")
                .expect("critical order_unknown_state:btc notification");
            assert_eq!(crit.severity, "critical");
            assert!(!crit.is_resolved);
        }

        // 3. Subsequent 20s market polls (and even a full daemon restart on the same SQLite dir!)
        // MUST NOT submit a second duplicate SELL order for BTC!
        poll_live_market_and_evaluate(&shared).await;
        poll_live_market_and_evaluate(&shared).await;
        assert_eq!(
            post_order_calls.load(Ordering::SeqCst),
            1,
            "zero duplicate orders allowed on subsequent 20s polls while BTC is halted"
        );

        let (restarted_shared, _) =
            setup_shared_state(&make_test_cfg(tmp.clone(), false)).expect("restart setup");
        assert!(
            restarted_shared
                .inner
                .lock()
                .expect("lock")
                .halted_order_symbols
                .contains_key("BTC"),
            "per-symbol order halt must survive daemon restart from SQLite"
        );
        poll_live_market_and_evaluate(&restarted_shared).await;
        assert_eq!(
            post_order_calls.load(Ordering::SeqCst),
            1,
            "zero duplicate orders allowed after restart before account sync"
        );

        // 4. Clean account + trade reconciliation (`run_calibration_and_sync`) clears the per-symbol halt
        // and auto-resolves `order_unknown_state:btc` in SQLite Notification Center!
        run_calibration_and_sync(&shared, VenueMode::Testnet, None)
            .await
            .expect("clean sync");
        {
            let st = shared.inner.lock().expect("lock");
            assert!(
                st.halted_order_symbols.is_empty(),
                "clean account+trade sync must clear halted_order_symbols"
            );
            let notifs = st.store.list_notifications(false, 50).expect("notifs");
            let resolved_notif = notifs
                .iter()
                .find(|n| n.dedup_key == "order_unknown_state:btc")
                .expect("notification present");
            assert!(resolved_notif.is_resolved);
            assert_eq!(resolved_notif.severity, "success");
        }

        std::env::remove_var("SBTA_BINANCE_TESTNET_BASE");
        std::env::remove_var("SBTA_BINANCE_MAINNET_BASE");
        srv.abort();
        let _ = fs::remove_dir_all(&tmp);
    }
}
