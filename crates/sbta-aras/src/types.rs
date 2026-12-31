// edit: OpenCode (DeepSeek V4.1 Flash), 2026-12-30 13:16 +0400 — SBTA V2 intelligence core: shared core types (bars, fills, journal, mode).

use serde::{Deserialize, Serialize};

pub type TsMs = u64;

pub fn clamp(v: f64, lo: f64, hi: f64) -> f64 {
    if v.is_nan() {
        lo
    } else if v < lo {
        lo
    } else if v > hi {
        hi
    } else {
        v
    }
}

pub fn price_to_micro(price: f64) -> i64 {
    if !price.is_finite() || price <= 0.0 {
        return 0;
    }
    (price * 1_000_000.0).round() as i64
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Bar {
    pub open_time_ms: u64,
    pub close_time_ms: u64,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum Mode {
    Sim,
    Paper,
    TestnetReadOnly,
    /// Constitutionally locked; never accepted by `Aras::attempt_set_mode`.
    LiveLocked,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Identity {
    pub aras_id: String,
    pub born_ts_ms: u64,
    pub boot_count: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct JournalEntry {
    pub seq: u64,
    pub ts_ms: u64,
    pub kind: String,
    pub symbol: Option<String>,
    pub message: String,
    #[serde(default)]
    pub data: Option<serde_json::Value>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Fill {
    pub id: u64,
    pub ts_ms: u64,
    pub symbol: String,
    pub side: String,
    pub qty: i64,
    pub price_micro: i64,
    pub gross_micro: i64,
    pub fee_micro: i64,
    pub realized_pnl_micro: i64,
    pub reason: String,
}

/// Strictly approved Halal Spot symbols surfaced in user-facing watchlists and focus badges.
pub const APPROVED_HALAL_SYMBOLS: [&str; 9] = [
    "BTC", "PAXG", "ETH", "SOL", "LINK", "AVAX", "LTC", "ADA", "NEAR",
];

/// Normalizes `"BTC"` or `"BTCUSDT"` to `Some("BTC")` strictly for the 9 approved Halal coins.
/// Returns `None` for any unapproved, system-wide, or empty symbol so non-approved tickers never leak.
pub fn canonical_halal_symbol(raw: &str) -> Option<&'static str> {
    let up = raw.trim().to_ascii_uppercase();
    let base = up.strip_suffix("USDT").unwrap_or(up.as_str());
    match base {
        "BTC" => Some("BTC"),
        "PAXG" => Some("PAXG"),
        "ETH" => Some("ETH"),
        "SOL" => Some("SOL"),
        "LINK" => Some("LINK"),
        "AVAX" => Some("AVAX"),
        "LTC" => Some("LTC"),
        "ADA" => Some("ADA"),
        "NEAR" => Some("NEAR"),
        _ => None,
    }
}

/// Consumer-clean display name for an approved Halal Spot symbol.
pub fn halal_coin_name(sym: &str) -> &'static str {
    match canonical_halal_symbol(sym) {
        Some("BTC") => "Bitcoin",
        Some("PAXG") => "PAX Gold",
        Some("ETH") => "Ethereum",
        Some("SOL") => "Solana",
        Some("LINK") => "Chainlink",
        Some("AVAX") => "Avalanche",
        Some("LTC") => "Litecoin",
        Some("ADA") => "Cardano",
        Some("NEAR") => "NEAR",
        _ => "Halal Spot",
    }
}

/// Ten distinct semantic live activity kinds so UI renders dedicated SVG icons per state
/// and never defaults system-wide rows to a Bitcoin icon.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum ActivityKind {
    Calibrating,
    #[default]
    Scanning,
    Holding,
    EntryReady,
    TradeBuy,
    TradeSell,
    Learning,
    Reconciling,
    Paused,
    Shield,
}

impl ActivityKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ActivityKind::Calibrating => "calibrating",
            ActivityKind::Scanning => "scanning",
            ActivityKind::Holding => "holding",
            ActivityKind::EntryReady => "entry_ready",
            ActivityKind::TradeBuy => "trade_buy",
            ActivityKind::TradeSell => "trade_sell",
            ActivityKind::Learning => "learning",
            ActivityKind::Reconciling => "reconciling",
            ActivityKind::Paused => "paused",
            ActivityKind::Shield => "shield",
        }
    }

    /// Consumer-clean Title Case badge label (zero `snake_case`, zero backend jargon).
    pub fn display_label(self) -> &'static str {
        match self {
            ActivityKind::Calibrating => "Calibrating",
            ActivityKind::Scanning => "Scanning",
            ActivityKind::Holding => "Holding",
            ActivityKind::EntryReady => "Entry Ready",
            ActivityKind::TradeBuy => "Spot Buy",
            ActivityKind::TradeSell => "Spot Sell",
            ActivityKind::Learning => "Learning",
            ActivityKind::Reconciling => "Reconciling",
            ActivityKind::Paused => "Paused",
            ActivityKind::Shield => "Protection Shield",
        }
    }
}

/// Optional live market quote / holding override supplied by `sbta-live` for each watched Halal coin.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct MarketWatchInput {
    pub symbol: String,
    pub price: f64,
    pub chg_pct: f64,
    pub floor_price: f64,
    pub target_price: f64,
    pub is_held: bool,
}

/// Per-symbol live watch row across all actively watched Halal streams.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct WatchedSymbolStatus {
    pub symbol: String,
    pub name: String,
    pub price: f64,
    pub chg_pct: f64,
    pub readiness_pct: u32,
    pub floor_price: f64,
    pub target_price: f64,
    pub is_held: bool,
    pub bars_warmed: usize,
    pub status_label: String,
}

/// Consumer-clean timeline / journal activity item with explicit `activity_kind` and `focus_symbol`.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct LiveActivityItem {
    pub id: String,
    pub seq: u64,
    pub ts_ms: TsMs,
    pub activity_kind: ActivityKind,
    /// `None` for system-wide calibration, multi-coin scanning, reconciling, learning summaries,
    /// pause/resume, or protection shields; `Some(sym)` ONLY when specifically about one approved coin.
    pub focus_symbol: Option<String>,
    pub title: String,
    pub detail: String,
    pub signal: String,
    pub status: String,
    pub drivers: Vec<String>,
}

/// Complete structured Live Activity snapshot for `/api/state` and `/api/stream`.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct LiveActivitySnapshot {
    pub ts_ms: TsMs,
    pub activity_kind: ActivityKind,
    pub focus_symbol: Option<String>,
    pub watching: Vec<WatchedSymbolStatus>,
    pub doing_headline: String,
    pub doing_detail: String,
    pub next_check_secs: u64,
    pub bar_close_secs: u64,
    pub next_action_when: String,
    pub headline: String,
    pub chips: Vec<String>,
    pub events: Vec<LiveActivityItem>,
}

/// Latest deterministic per-symbol forecast snapshot stored on `Aras::on_bar`.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct SymbolForecastSnapshot {
    pub ts_ms: TsMs,
    pub close_price: f64,
    pub final_net_bps: f64,
    pub model_net_bps: f64,
    pub memory_bps: f64,
    pub sigma_bps: f64,
    pub p_up_net: f64,
    pub score_bps: f64,
    pub vol_stress: f64,
    pub spread_stress: f64,
    pub bar_vol_bps: f64,
    pub last_action: String,
}
