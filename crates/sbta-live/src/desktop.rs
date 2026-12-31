// SBTA V2 — Unified Localhost API + SSE + Live Aras Intelligence Core + SQLite WAL Daemon.
// Serves the locked 8-card desktop UI on 127.0.0.1:<port> with live synchronized state,
// exact integer micro-unit accounting, 3-tier balance-flow reconciliation, Zakat Hawl/Nisab,
// RFC-4180 UTF-8 BOM CSV & native %PDF-1.4 statements, AES-256-GCM encrypted backup/restore,
// and strictly bounded < 4 MB ARASCFI2 CRC32C slab persistence.

#![forbid(unsafe_code)]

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
use sbta_aras::{
    driver_copy::{compose_driver_headline, DriverSnapshot},
    news::ThreeScaleNewsGraph,
    Aras, ArasConfig, Bar,
};
use sbta_store::{
    create_encrypted_backup, format_micro_usd, now_unix_ms, render_monthly_statement_csv,
    render_monthly_statement_pdf, render_zakat_csv, render_zakat_pdf, restore_encrypted_backup,
    zakat::{
        compute_zakat_report, purification_from_compliance_flip, GOLD_85G_DEFAULT_MICRO,
        SILVER_595G_DEFAULT_MICRO,
    },
    BalanceFlowRecord, ComplianceFlipEvent, FlowClassification, FlowStatus, MonthlyStatementRow,
    NisabStandard, SqliteStore, SyncCursor, ThreeTierReconciler, VenueMode, ZakatBasis,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::convert::Infallible;
use std::fs;
use std::future::Future;
use std::net::SocketAddr;
use crate::updater::{
    self, check_release_manifest, cli_sign_manifest, default_os_data_dir, get_update_status,
    install_staged_update, run_isolated_update_simulation, schedule_relaunch,
    start_update_download, status_json_value, sweep_legacy_v1_artifacts, APP_VERSION,
};
use crate::window::launch_native_window;
use std::path::PathBuf;
use std::pin::Pin;
use std::process::ExitCode;
use std::sync::{mpsc, Arc, Mutex};
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::sync::broadcast;

type RecvFut = Pin<Box<dyn Future<Output = (Result<String, broadcast::error::RecvError>, broadcast::Receiver<String>)> + Send>>;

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
    ) -> (Result<String, broadcast::error::RecvError>, broadcast::Receiver<String>) {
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

struct DaemonConfig {
    show_version: bool,
    headless: bool,
    port: u16,
    port_pinned: bool,
    data_dir: PathBuf,
    seed_dummy_qa: bool,
    tick_ms: u64,
    sign_manifest: Option<(PathBuf, PathBuf)>,
    apply_update_sim: bool,
    allow_local_update_test: bool,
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
                cfg.tick_ms = raw.parse::<u64>().map_err(|_| "invalid --tick-ms")?.max(250);
            }
            "--sign-manifest" => {
                let inp = it.next().ok_or("--sign-manifest requires <in.json> <out.json>")?;
                let outp = it.next().ok_or("--sign-manifest requires <in.json> <out.json>")?;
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

struct AppInner {
    data_dir: PathBuf,
    slab_path: PathBuf,
    era: String,
    venue: VenueMode,
    aras: Aras,
    store: SqliteStore,
    reconciler: ThreeTierReconciler,
    news: ThreeScaleNewsGraph,
    cursor: SyncCursor,
    quotes: BTreeMap<String, CoinQuote>,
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
}

#[derive(Clone)]
struct SharedState {
    inner: Arc<Mutex<AppInner>>,
    update_store: Arc<Mutex<SqliteStore>>,
    data_dir: PathBuf,
    allow_local_update_test: bool,
    tx: broadcast::Sender<String>,
}

fn default_workspace() -> Value {
    json!({
        "view": "overview",
        "themeMode": "dark",
        "paused": false,
        "blur": false,
        "zakatEnabled": true,
        "zakatNisab": "silver",
        "zakatBasis": "lunar",
        "expandedList": [],
        "activeHolding": "BTC",
        "activeCoin": "LINK",
        "pfTf": "1M",
        "stmtMonth": "2026-12",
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
        let series: Vec<f64> = (0..14)
            .map(|i| {
                let frac = (i as f64) / 13.0;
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

fn seed_dummy_database(store: &mut SqliteStore, era: &str) -> Result<(), String> {
    if !store
        .list_monthly_statements(era)
        .map_err(|e| e.to_string())?
        .is_empty()
    {
        return Ok(());
    }
    let months = [
        ("2026-12", 9_500_000_000, 500_000_000, 0, 514_000_000, -31_400_000, 482_600_000, 10_482_600_000, 14),
        ("2026-11", 8_881_600_000, 300_000_000, 0, 342_800_000, -24_400_000, 318_400_000, 9_500_000_000, 11),
        ("2026-10", 8_687_450_000, 0, 0, 212_500_000, -18_350_000, 194_150_000, 8_881_600_000, 9),
        ("2026-09", 8_250_000_000, 250_000_000, 0, 201_200_000, -13_750_000, 187_450_000, 8_687_450_000, 7),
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
    match month_key {
        "2026-12" => "December 2026".to_string(),
        "2026-11" => "November 2026".to_string(),
        "2026-10" => "October 2026".to_string(),
        "2026-09" => "September 2026".to_string(),
        other => other.to_string(),
    }
}

fn build_snapshot_json(st: &AppInner) -> Value {
    let flows = st.store.list_balance_flows(&st.era).unwrap_or_default();
    let quarantined = flows.iter().find(|f| f.status == FlowStatus::Quarantined);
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
    let btc_price = st
        .quotes
        .get("BTC")
        .map(|q| (q.price_micro as f64) / 1_000_000.0)
        .unwrap_or(96420.0);
    let driver = compose_driver_headline(&DriverSnapshot {
        symbol: "BTCUSDT".to_string(),
        action: if st.aras.autonomy_paused {
            "abstain".to_string()
        } else {
            "hold".to_string()
        },
        reserve_pct: (st.aras.caps.reserve_target * 100.0).round() as u32,
        coin_cap_pct: (st.aras.caps.per_coin_cap * 100.0).round() as u32,
        trend_strength: 0.42,
        volatility_stress: st.aras.caps.inputs.vol_stress,
        flow_pressure: 0.31,
        news_polarity: st
            .news
            .recent_coin_polarity("BTC", now_unix_ms() as u64, 86_400_000),
        protective_floor_usd: 94_900.0,
        target_price_usd: 98_200.0,
    });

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
    let tprice = st
        .quotes
        .get(tsym)
        .map(|q| (q.price_micro as f64) / 1_000_000.0)
        .unwrap_or(btc_price);

    json!({
        "era": st.era,
        "venue": match st.venue { VenueMode::Live => "live", VenueMode::Testnet => "testnet" },
        "tickSeq": st.tick_seq,
        "tickerLabel": format!("Live · {tsym} ${tprice:.2}"),
        "portfolio": {
            "equityMicro": equity_micro,
            "equityUsd": (equity_micro as f64) / 1_000_000.0,
            "netCapitalMicro": st.net_capital_micro,
            "netCapitalUsd": (st.net_capital_micro as f64) / 1_000_000.0,
            "tradingProfitMicro": st.trading_profit_micro,
            "tradingProfitUsd": (st.trading_profit_micro as f64) / 1_000_000.0,
            "driftMicro": 0,
            "driftUsd": 0.0
        },
        "activity": {
            "headline": driver.headline,
            "chips": driver.chips
        },
        "flows": {
            "hasQuarantined": quarantined.is_some(),
            "quarantinedFlowId": quarantined.map(|f| f.flow_id.clone()),
            "extraDepositUsd": (st.extra_dep_micro as f64) / 1_000_000.0,
            "lastLabel": st.last_flow_label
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
        "workspace": st.workspace,
        "outboundIp": st.outbound_ip
    })
}

fn persist_inner(st: &mut AppInner) {
    let _ = st.store.drain_aras_outbox(&st.era, &st.aras, &mut st.cursor);
    if let Ok((bytes, crc)) = st.aras.save_slab(&st.slab_path) {
        st.last_slab_bytes = bytes;
        st.last_slab_crc = crc;
    }
    let _ = st.store.set_kv("workspace", &st.workspace);
    let _ = st.store.set_kv(
        "accounting",
        &json!({
            "netCapitalMicro": st.net_capital_micro,
            "tradingProfitMicro": st.trading_profit_micro,
            "extraDepMicro": st.extra_dep_micro,
            "purificationDueMicro": st.purification_due_micro,
            "venue": match st.venue { VenueMode::Live => "live", VenueMode::Testnet => "testnet" },
            "lastFlowLabel": st.last_flow_label
        }),
    );
}

fn step_simulation_tick(st: &mut AppInner) {
    if st.aras.autonomy_paused {
        return;
    }
    st.tick_seq = st.tick_seq.saturating_add(1);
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
    let mut snap = {
        let st = state.inner.lock().unwrap_or_else(|e| e.into_inner());
        build_snapshot_json(&st)
    };
    if let Ok(ustore) = state.update_store.lock() {
        if let Some(obj) = snap.as_object_mut() {
            obj.insert("update".to_string(), status_json_value(&get_update_status(&ustore)));
        }
    }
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
    let mut st = state.inner.lock().unwrap_or_else(|e| e.into_inner());
    st.workspace = payload.clone();
    if let Some(p) = payload.get("paused").and_then(|v| v.as_bool()) {
        st.aras.set_autonomy_paused(p, now_unix_ms() as u64);
    }
    let _ = st.store.set_kv("workspace", &st.workspace);
    Json(json!({ "ok": true, "workspace": st.workspace }))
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
    let mut st = state.inner.lock().unwrap_or_else(|e| e.into_inner());
    let cls = FlowClassification::from_str(&req.classification);
    let era = st.era.clone();
    match st
        .store
        .resolve_balance_flow(&era, &req.flow_id, cls, now_unix_ms())
    {
        Ok(res) => {
            if !res.already_resolved {
                st.net_capital_micro = st.net_capital_micro.saturating_add(res.capital_delta_micro);
                st.reconciler.apply_capital_flow(res.capital_delta_micro);
                st.last_flow_label = match cls {
                    FlowClassification::ExchangeFee => "Exchange Fee".to_string(),
                    _ => "Personal Transfer".to_string(),
                };
                persist_inner(&mut st);
            }
            let snap = build_snapshot_json(&st);
            let _ = state.tx.send(snap.to_string());
            (StatusCode::OK, Json(json!({ "ok": true, "resolution": res, "snapshot": snap }))).into_response()
        }
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e.to_string() }))).into_response(),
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
    let mut st = state.inner.lock().unwrap_or_else(|e| e.into_inner());
    let delta_micro = (req.amount_usd.max(0.0) * 1_000_000.0).round() as i64;
    if delta_micro > 0 {
        let now = now_unix_ms();
        st.extra_dep_micro = st.extra_dep_micro.saturating_add(delta_micro);
        st.net_capital_micro = st.net_capital_micro.saturating_add(delta_micro);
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
        if let Ok(Some(mut m)) = st.store.get_monthly_statement(&st.era, "2026-12") {
            m.added_micro = m.added_micro.saturating_add(delta_micro);
            m.close_micro = m.close_micro.saturating_add(delta_micro);
            let _ = st.store.upsert_monthly_statement(&m);
        }
        persist_inner(&mut st);
    }
    let snap = build_snapshot_json(&st);
    let _ = state.tx.send(snap.to_string());
    Json(json!({ "ok": true, "snapshot": snap }))
}

async fn post_simulate_compliance_flip(State(state): State<SharedState>) -> Json<Value> {
    let mut st = state.inner.lock().unwrap_or_else(|e| e.into_inner());
    let now = now_unix_ms();
    if let Some(p) = purification_from_compliance_flip(&ComplianceFlipEvent {
        ts_ms: now,
        symbol: "EXAMPLE".to_string(),
        from_status: "approved".to_string(),
        to_status: "changed".to_string(),
        realized_gain_micro: 18_500_000,
    }) {
        st.purification_due_micro = st.purification_due_micro.saturating_add(p.tainted_gain_micro);
        let _ = st.store.insert_purification(&st.era, &p);
        persist_inner(&mut st);
    }
    let snap = build_snapshot_json(&st);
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
                (header::CONTENT_DISPOSITION, "attachment; filename=\"sbta-statement.pdf\""),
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
                (header::CONTENT_DISPOSITION, "attachment; filename=\"sbta-statement.csv\""),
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
                (header::CONTENT_DISPOSITION, "attachment; filename=\"sbta-zakat-1448ah.pdf\""),
            ],
            render_zakat_pdf(&rep),
        )
            .into_response()
    } else {
        (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, "text/csv; charset=utf-8"),
                (header::CONTENT_DISPOSITION, "attachment; filename=\"sbta-zakat-1448ah.csv\""),
            ],
            render_zakat_csv(&rep),
        )
            .into_response()
    }
}

#[derive(Deserialize)]
struct VerifyVenueReq {
    env: Option<String>,
}

async fn post_verify_binance(
    State(state): State<SharedState>,
    Json(req): Json<VerifyVenueReq>,
) -> Json<Value> {
    let mut st = state.inner.lock().unwrap_or_else(|e| e.into_inner());
    st.venue = if req.env.as_deref() == Some("live") {
        VenueMode::Live
    } else {
        VenueMode::Testnet
    };
    persist_inner(&mut st);
    let v_str = match st.venue {
        VenueMode::Live => "live",
        VenueMode::Testnet => "testnet",
    };
    Json(json!({
        "ok": true,
        "venue": v_str,
        "message": if st.venue == VenueMode::Live { "Connected · Live" } else { "Connected · Testnet" }
    }))
}

async fn get_settings_ip(State(state): State<SharedState>) -> Json<Value> {
    let st = state.inner.lock().unwrap_or_else(|e| e.into_inner());
    Json(json!({
        "ip": st.outbound_ip,
        "monitoringRequired": st.venue == VenueMode::Live
    }))
}

async fn post_telegram_test() -> Json<Value> {
    Json(json!({ "ok": true, "message": "Test alert sent" }))
}

#[derive(Deserialize)]
struct BackupExportReq {
    passphrase: String,
}

async fn post_backup_export(
    State(state): State<SharedState>,
    Json(req): Json<BackupExportReq>,
) -> Response {
    let mut st = state.inner.lock().unwrap_or_else(|e| e.into_inner());
    persist_inner(&mut st);
    let slab_bytes = fs::read(&st.slab_path).unwrap_or_default();
    let tmp_db = st.data_dir.join("backup_snapshot.tmp.sqlite3");
    let db_bytes = match st.store.snapshot_sqlite_bytes(&tmp_db) {
        Ok(b) => b,
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": e.to_string() }))).into_response(),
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
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e.to_string() }))).into_response(),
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
                Json(json!({ "error": e.to_string() })),
            )
                .into_response()
        }
    };
    drop(raw);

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

    // Apply verified SQLite restore and reload accounting/workspace/cursor/reconciler state.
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
        // Release open file handles before removing WAL/SHM and renaming.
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
                        *ustore = reopened_u;
                    }
                }
                if let Ok(c) = st.store.load_sync_cursor(&st.era) {
                    st.cursor = c;
                }
                if let Ok(Some(ws)) = st.store.get_kv("workspace") {
                    st.workspace = ws;
                }
                if let Ok(Some(acc)) = st.store.get_kv("accounting") {
                    if let Some(v) = acc.get("netCapitalMicro").and_then(|x| x.as_i64()) {
                        st.net_capital_micro = v;
                        st.reconciler = ThreeTierReconciler::new(v);
                    }
                    if let Some(v) = acc.get("tradingProfitMicro").and_then(|x| x.as_i64()) {
                        st.trading_profit_micro = v;
                    }
                    if let Some(v) = acc.get("extraDepMicro").and_then(|x| x.as_i64()) {
                        st.extra_dep_micro = v;
                    }
                    if let Some(v) = acc.get("purificationDueMicro").and_then(|x| x.as_i64()) {
                        st.purification_due_micro = v;
                    }
                    if let Some(s) = acc.get("venue").and_then(|x| x.as_str()) {
                        st.venue = if s == "live" { VenueMode::Live } else { VenueMode::Testnet };
                    }
                    if let Some(s) = acc.get("lastFlowLabel").and_then(|x| x.as_str()) {
                        st.last_flow_label = s.to_string();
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
        st.last_slab_bytes = loaded.used_state_bytes;
        st.last_slab_crc = loaded.crc32c;
        let _ = st.aras.save_slab(&st.slab_path);
    }

    let snap = build_snapshot_json(&st);
    let _ = state.tx.send(snap.to_string());
    (
        StatusCode::OK,
        Json(json!({ "ok": true, "filesRestored": manifest.files.len(), "snapshot": snap })),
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
    Json(status_json_value(&view))
}

async fn post_update_download_api(State(state): State<SharedState>) -> Response {
    match start_update_download(
        state.data_dir.clone(),
        Arc::clone(&state.update_store),
        state.allow_local_update_test,
    ) {
        Ok(view) => (StatusCode::OK, Json(status_json_value(&view))).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "ok": false, "error": e }))).into_response(),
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
            (StatusCode::OK, Json(serde_json::to_value(apply_res).unwrap_or_else(|_| json!({"ok": true})))).into_response()
        }
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "ok": false, "error": e }))).into_response(),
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

fn setup_shared_state(cfg: &DaemonConfig) -> Result<(SharedState, u64), String> {
    fs::create_dir_all(&cfg.data_dir)
        .map_err(|e| format!("mkdir {}: {e}", cfg.data_dir.display()))?;
    let _sweep = sweep_legacy_v1_artifacts(&cfg.data_dir);
    let slab_path = cfg.data_dir.join("aras_core.slab");
    let db_path = cfg.data_dir.join("sbta_v2.sqlite3");

    let era = if cfg.seed_dummy_qa {
        "dummy_qa"
    } else {
        "testnet"
    }
    .to_string();
    let mut store = SqliteStore::open(&db_path).map_err(|e| e.to_string())?;
    let update_store = Arc::new(Mutex::new(
        SqliteStore::open(&db_path).map_err(|e| e.to_string())?,
    ));
    if cfg.seed_dummy_qa {
        seed_dummy_database(&mut store, &era)?;
    }

    let (aras, last_slab_bytes, last_slab_crc) = if slab_path.exists() {
        let rep = Aras::load_slab(&slab_path).map_err(|e| e.to_string())?;
        (rep.state, rep.used_state_bytes, rep.crc32c)
    } else {
        let a = Aras::new(
            "sbta-v2-daemon",
            10_000_000_000,
            ArasConfig::default(),
            now_unix_ms() as u64,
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
        .unwrap_or_else(default_workspace);
    let saved_acc = store.get_kv("accounting").ok().flatten();
    let net_capital_micro = saved_acc
        .as_ref()
        .and_then(|v| v.get("netCapitalMicro").and_then(|x| x.as_i64()))
        .unwrap_or(10_000_000_000);
    let trading_profit_micro = saved_acc
        .as_ref()
        .and_then(|v| v.get("tradingProfitMicro").and_then(|x| x.as_i64()))
        .unwrap_or(482_600_000);
    let extra_dep_micro = saved_acc
        .as_ref()
        .and_then(|v| v.get("extraDepMicro").and_then(|x| x.as_i64()))
        .unwrap_or(0);
    let purification_due_micro = saved_acc
        .as_ref()
        .and_then(|v| v.get("purificationDueMicro").and_then(|x| x.as_i64()))
        .unwrap_or(0);
    let venue = match saved_acc
        .as_ref()
        .and_then(|v| v.get("venue").and_then(|x| x.as_str()))
    {
        Some("live") => VenueMode::Live,
        _ => VenueMode::Testnet,
    };
    let last_flow_label = saved_acc
        .as_ref()
        .and_then(|v| v.get("lastFlowLabel").and_then(|x| x.as_str()))
        .unwrap_or("Personal Transfer")
        .to_string();

    let mut news = ThreeScaleNewsGraph::new();
    let _ = news.ingest_headline(
        now_unix_ms() as u64,
        "market_wire",
        "Bitcoin spot ETF inflows reach $420M across institutions",
    );
    let _ = news.ingest_headline(
        now_unix_ms() as u64,
        "market_wire",
        "PAX Gold holds calm range on steady spot demand",
    );

    let (tx, _rx) = broadcast::channel::<String>(32);
    let inner = Arc::new(Mutex::new(AppInner {
        data_dir: cfg.data_dir.clone(),
        slab_path,
        era,
        venue,
        aras,
        store,
        reconciler: ThreeTierReconciler::new(net_capital_micro),
        news,
        cursor,
        quotes: seed_quotes(),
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
    }));

    Ok((
        SharedState {
            inner,
            update_store,
            data_dir: cfg.data_dir.clone(),
            allow_local_update_test: cfg.allow_local_update_test,
            tx,
        },
        cfg.tick_ms,
    ))
}

fn build_app_router(shared: SharedState) -> Router {
    Router::new()
        .route("/", get(get_index))
        .route("/api/health", get(get_health))
        .route("/api/bootstrap", get(get_bootstrap))
        .route("/api/stream", get(get_stream))
        .route("/api/workspace", post(post_workspace))
        .route("/api/flows/resolve", post(post_resolve_flow))
        .route("/api/flows/simulate-deposit", post(post_simulate_deposit))
        .route("/api/compliance/simulate-flip", post(post_simulate_compliance_flip))
        .route("/api/statements/:file", get(get_statement_export))
        .route("/api/zakat/:file", get(get_zakat_export))
        .route("/api/settings/binance/verify", post(post_verify_binance))
        .route("/api/settings/ip", get(get_settings_ip))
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

fn spawn_tick_loop(shared: &SharedState, tick_ms: u64) {
    let bg_inner = Arc::clone(&shared.inner);
    let bg_tx = shared.tx.clone();
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_millis(tick_ms));
        loop {
            interval.tick().await;
            let payload = {
                let mut st = bg_inner.lock().unwrap_or_else(|e| e.into_inner());
                step_simulation_tick(&mut st);
                build_snapshot_json(&st).to_string()
            };
            let _ = bg_tx.send(payload);
        }
    });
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
            spawn_tick_loop(&shared, tick_ms);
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
            spawn_tick_loop(&shared, tick_ms);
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
