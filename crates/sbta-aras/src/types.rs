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
