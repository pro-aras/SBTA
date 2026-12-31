// SBTA V2 — 10-Minute (600s) 9-Coin Situational HOLD / BUY / SELL Decision Engine.
// Combines:
//   1. Old History Check (`HistoricalRegimeProfile`: 90d `1d` + 30d `4h` + `5m`/`15m` intraday + matured memory hit rate)
//   2. Full Market & Microstructure Check (`FullMarketCheck`: 9/9 Halal breadth, cross-coin dispersion,
//      BTC vs alt leadership, PAXG physical-gold defensive rotation, live taker-buy order-flow & spread)
//   3. Situational `HOLD / BUY / SELL` Cycle (`DECISION_INTERVAL_SECS = 600`) across all 9 approved Halal coins
//      plus fast between-cycle emergency floor-breach protection.
//
// NOTE ON OVERLAY HONESTY: The additive regime/breadth/microstructure overlay weights (`hist_adj`,
// `mkt_adj`, `micro_adj`) layered over `ContinuousFlowCore::score_bps` are currently fixed,
// hand-tuned heuristic guardrails (not learned weights, and not yet validated by a 20-window
// paired `p_holm < 0.05` J-gate ablation). Every missing data source (`1d`/`4h` history, live
// `ts_ms > 0` microstructure, wallet equity, or `ContinuousFlowCore` forecast) is surfaced as
// `None` / explicit `"Awaiting ..."` copy and forces `"HOLD"` (never fabricates fallback numbers
// and never emits `"BUY"` without a real `ContinuousFlowCore` forecast and positive wallet balance).

use crate::driver_copy::{
    compute_readiness_pct, format_duration_clean, format_usd_clean, sanitize_consumer_copy,
};
use crate::memory::Episode;
use crate::risk::LiveCaps;
use crate::types::{
    canonical_halal_symbol, clamp, halal_coin_name, Bar, SymbolForecastSnapshot, TsMs,
    APPROVED_HALAL_SYMBOLS,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Explicit 10-minute (`600s`) situational portfolio evaluation cadence.
pub const DECISION_INTERVAL_SECS: u64 = 600;
pub const MAX_BARS_1D: usize = 120;
pub const MAX_BARS_4H: usize = 192;
pub const MAX_BARS_5M: usize = 144;

/// Live order-book and intrabar trade-flow reading per approved Halal symbol.
/// `ts_ms == 0` denotes an unmeasured / empty default slot and is never treated as a live reading.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct LiveMicrostructureReading {
    pub ts_ms: TsMs,
    pub taker_buy_ratio: f64,
    pub taker_buy_pct: f64,
    pub order_flow_imbalance: f64,
    pub trade_burst_z: f64,
    pub trade_count: u64,
    #[serde(default)]
    pub spread_pct: Option<f64>,
}

impl Default for LiveMicrostructureReading {
    fn default() -> Self {
        Self {
            ts_ms: 0,
            taker_buy_ratio: 0.0,
            taker_buy_pct: 0.0,
            order_flow_imbalance: 0.0,
            trade_burst_z: 0.0,
            trade_count: 0,
            spread_pct: None,
        }
    }
}

impl LiveMicrostructureReading {
    pub fn is_live(&self) -> bool {
        self.ts_ms > 0 && self.taker_buy_ratio.is_finite()
    }
}

/// Multi-timeframe (`90d` daily + `30d` 4h + `5m`/`15m` intraday + matured memory) regime profile per coin.
/// All `*_90d` and `*_30d` fields remain `None` until real `1d` or `4h` historical candles are ingested.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct HistoricalRegimeProfile {
    pub symbol: String,
    pub name: String,
    pub history_window: String,
    pub daily_bars_count: usize,
    pub h4_bars_count: usize,
    pub intraday_bars_count: usize,
    #[serde(default)]
    pub high_90d: Option<f64>,
    #[serde(default)]
    pub low_90d: Option<f64>,
    #[serde(default)]
    pub range_90d_pct: Option<f64>,
    #[serde(default)]
    pub drawdown_from_90d_high_pct: Option<f64>,
    #[serde(default)]
    pub trend_30d_slope_pct: Option<f64>,
    #[serde(default)]
    pub vol_regime_pct: Option<f64>,
    #[serde(default)]
    pub support_price: Option<f64>,
    #[serde(default)]
    pub resistance_price: Option<f64>,
    #[serde(default)]
    pub support_cushion_pct: Option<f64>,
    #[serde(default)]
    pub resistance_headroom_pct: Option<f64>,
    pub memory_matured_count: u32,
    #[serde(default)]
    pub memory_hit_rate_pct: Option<f64>,
    pub regime_label: String,
    pub old_history_note: String,
}

/// Cross-sectional 9-coin Halal market breadth, `BTC` leadership, `PAXG` gold divergence, and microstructure check.
/// Microstructure averages are computed strictly over coins with `ts_ms > 0` (`None` when `0` coins have reported).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct FullMarketCheck {
    pub ts_ms: TsMs,
    pub watched_coins: usize,
    #[serde(default)]
    pub quoted_coins: usize,
    #[serde(default)]
    pub microstructure_coins_reporting: usize,
    pub advancing_count: usize,
    pub declining_count: usize,
    pub flat_count: usize,
    pub breadth_ratio: f64,
    pub dispersion_pct: f64,
    pub btc_change_pct: f64,
    pub alt_mean_change_pct: f64,
    pub btc_leadership_spread_pct: f64,
    pub paxg_change_pct: f64,
    pub paxg_gold_divergence_pct: f64,
    pub defensive_gold_active: bool,
    #[serde(default)]
    pub mean_taker_buy_pct: Option<f64>,
    #[serde(default)]
    pub mean_order_flow_imbalance: Option<f64>,
    #[serde(default)]
    pub mean_trade_burst_z: Option<f64>,
    #[serde(default)]
    pub mean_spread_pct: Option<f64>,
    pub market_posture: String,
    pub summary: String,
}

/// Live quote and Spot holding context supplied for each coin when evaluating a 10m decision cycle.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct SituationalCoinInput {
    pub symbol: String,
    pub price: f64,
    pub chg_24h_pct: f64,
    pub is_held: bool,
    pub held_qty: f64,
    pub cost_basis_usd: f64,
    pub avg_entry_price: f64,
    pub floor_price: f64,
    pub target_price: f64,
}

/// Explicit 10-minute `HOLD / BUY / SELL` decision record for one approved Halal coin.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct CoinSituationalDecision {
    pub symbol: String,
    pub name: String,
    /// Strictly `"HOLD"`, `"BUY"`, or `"SELL"`.
    pub decision: String,
    pub sub_status: String,
    pub readiness_pct: u32,
    pub price: f64,
    pub chg_pct: f64,
    pub is_held: bool,
    pub floor_price: f64,
    pub target_price: f64,
    #[serde(default)]
    pub spread_pct: Option<f64>,
    #[serde(default)]
    pub taker_buy_pct: Option<f64>,
    pub old_history_note: String,
    pub market_flow_note: String,
    pub reason: String,
}

/// Complete 10-minute (`600s`) situational decision cycle report across all 9 approved Halal coins.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct DecisionCycleReport {
    pub cycle_id: u64,
    pub decision_interval_secs: u64,
    pub decided_at_ms: TsMs,
    pub next_decision_at_ms: TsMs,
    pub next_decision_in_secs: u64,
    /// Portfolio-level action summary: `"HOLD"`, `"BUY"`, or `"SELL"`.
    pub portfolio_decision: String,
    pub buy_symbols: Vec<String>,
    pub sell_symbols: Vec<String>,
    pub hold_position_symbols: Vec<String>,
    pub hold_cash_symbols: Vec<String>,
    pub old_history_summary: String,
    pub full_market_summary: String,
    pub current_situation_summary: String,
    pub full_market_check: FullMarketCheck,
    pub live_microstructure: BTreeMap<String, LiveMicrostructureReading>,
    pub historical_profiles: BTreeMap<String, HistoricalRegimeProfile>,
    pub coin_decisions: Vec<CoinSituationalDecision>,
}

impl DecisionCycleReport {
    /// Returns a copy with `next_decision_in_secs` recomputed live against `now_ts_ms`.
    pub fn with_now(&self, now_ts_ms: TsMs) -> Self {
        let mut out = self.clone();
        out.next_decision_in_secs = compute_countdown_secs(now_ts_ms, self.next_decision_at_ms);
        out
    }
}

/// Fast between-cycle (`20s` poll) emergency protective floor-breach alert for held Spot positions.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct EmergencyFloorAlert {
    pub symbol: String,
    pub name: String,
    pub ts_ms: TsMs,
    pub price: f64,
    pub floor_price: f64,
    pub breach_pct: f64,
    pub decision: String,
    pub reason: String,
}

pub fn compute_countdown_secs(now_ts_ms: TsMs, next_at_ms: TsMs) -> u64 {
    if next_at_ms <= now_ts_ms {
        0
    } else {
        ((next_at_ms - now_ts_ms + 999) / 1_000).min(DECISION_INTERVAL_SECS)
    }
}

pub fn sanitize_valid_bars(bars: &[Bar], cap: usize) -> Vec<Bar> {
    let mut clean: Vec<Bar> = bars
        .iter()
        .filter(|b| {
            b.open.is_finite()
                && b.high.is_finite()
                && b.low.is_finite()
                && b.close.is_finite()
                && b.volume.is_finite()
                && b.open > 0.0
                && b.high > 0.0
                && b.low > 0.0
                && b.close > 0.0
                && b.high >= b.low
                && b.volume >= 0.0
        })
        .cloned()
        .collect();
    clean.sort_by_key(|b| b.close_time_ms);
    clean.dedup_by_key(|b| b.close_time_ms);
    if clean.len() > cap {
        let excess = clean.len() - cap;
        clean.drain(0..excess);
    }
    clean
}

fn log_linear_slope_pct(bars: &[Bar]) -> Option<f64> {
    if bars.len() < 2 {
        return None;
    }
    let n = bars.len() as f64;
    let t_mean = 0.5 * (n - 1.0);
    let logs: Vec<f64> = bars.iter().map(|b| b.close.max(1e-9).ln()).collect();
    let y_mean = logs.iter().sum::<f64>() / n;
    let mut num = 0.0;
    let mut den = 0.0;
    for (i, &ly) in logs.iter().enumerate() {
        let dt = (i as f64) - t_mean;
        num += dt * (ly - y_mean);
        den += dt * dt;
    }
    if den <= 1e-12 {
        return Some(0.0);
    }
    let b = num / den;
    let total_log = clamp(b * (n - 1.0), -2.5, 1.4);
    Some(clamp((total_log.exp() - 1.0) * 100.0, -92.0, 300.0))
}

fn rolling_bar_vol_percentile(bars: &[Bar], recent_window: usize) -> Option<f64> {
    if bars.len() < 4 {
        return None;
    }
    let inv_4ln2 = 1.0 / (4.0 * std::f64::consts::LN_2);
    let mut vols = Vec::with_capacity(bars.len() - 1);
    for i in 1..bars.len() {
        let r = (bars[i].close.max(1e-9) / bars[i - 1].close.max(1e-9)).ln();
        let hl = (bars[i].high.max(bars[i].low) / bars[i].low.max(1e-9)).ln();
        let v = (0.5 * r * r + 0.5 * inv_4ln2 * hl * hl).max(0.0).sqrt();
        vols.push(v);
    }
    if vols.is_empty() {
        return None;
    }
    let rw = recent_window.max(1).min(vols.len());
    let recent = vols[vols.len() - rw..].iter().sum::<f64>() / (rw as f64);
    let le = vols.iter().filter(|&&v| v <= recent + 1e-12).count();
    Some(clamp((le as f64 / vols.len() as f64) * 100.0, 1.0, 99.0))
}

/// Computes swing support and resistance strictly from real historical `1d` or `4h` bars (`None` when absent).
fn swing_support_resistance(bars: &[Bar], current_price: f64) -> Option<(f64, f64)> {
    if current_price <= 0.0 || bars.len() < 3 {
        return None;
    }
    let win = &bars[bars.len().saturating_sub(24)..];
    let mut lows: Vec<f64> = win
        .iter()
        .map(|b| b.low)
        .filter(|v| v.is_finite() && *v > 0.0)
        .collect();
    let mut highs: Vec<f64> = win
        .iter()
        .map(|b| b.high)
        .filter(|v| v.is_finite() && *v > 0.0)
        .collect();
    if lows.is_empty() || highs.is_empty() {
        return None;
    }
    lows.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    highs.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));

    let sup_idx = (lows.len() / 5).min(lows.len() - 1);
    let res_idx = ((highs.len() * 4) / 5).min(highs.len() - 1);
    let support = lows[sup_idx].min(current_price);
    let resistance = highs[res_idx].max(current_price);
    Some((support, resistance))
}

/// Computes `HistoricalRegimeProfile` for an approved Halal coin (`None` for any unknown/unapproved symbol).
/// Never fabricates `*_90d` or `*_30d` metrics from zero bars or intraday-only bars.
#[allow(clippy::too_many_arguments)]
pub fn build_historical_regime_profile(
    base_sym: &str,
    bars_1d: &[Bar],
    bars_4h: &[Bar],
    bars_5m: &[Bar],
    bars_15m: &[Bar],
    current_price_opt: Option<f64>,
    episodes: &[Episode],
) -> Option<HistoricalRegimeProfile> {
    let canon = canonical_halal_symbol(base_sym)?;
    let name = halal_coin_name(canon).to_string();

    let d90 = &bars_1d[bars_1d.len().saturating_sub(90)..];
    let h4_30d = &bars_4h[bars_4h.len().saturating_sub(180)..];
    let intraday_count = bars_5m.len() + bars_15m.len();
    let has_macro_history = !d90.is_empty() || !h4_30d.is_empty();

    let latest_px = current_price_opt
        .filter(|p| p.is_finite() && *p > 0.0)
        .or_else(|| bars_5m.last().map(|b| b.close))
        .or_else(|| bars_15m.last().map(|b| b.close))
        .or_else(|| h4_30d.last().map(|b| b.close))
        .or_else(|| d90.last().map(|b| b.close))
        .unwrap_or(0.0);

    let history_window = if !d90.is_empty() {
        format!("{}d daily", d90.len())
    } else if !h4_30d.is_empty() {
        format!("{}x4h candles", h4_30d.len())
    } else if intraday_count > 0 {
        "intraday_only".to_string()
    } else {
        "awaiting".to_string()
    };

    // Only populate `*_90d` and `*_30d` fields when real `1d` or `4h` macro bars exist!
    let macro_bars: &[Bar] = if !d90.is_empty() { d90 } else { h4_30d };
    let (high_90d, low_90d, range_90d_pct, drawdown_from_90d_high_pct) =
        if !macro_bars.is_empty() && latest_px > 0.0 {
            let mut hi = latest_px;
            let mut lo = latest_px;
            for b in macro_bars {
                if b.high > hi {
                    hi = b.high;
                }
                if b.low > 0.0 && b.low < lo {
                    lo = b.low;
                }
            }
            let range_pct = if hi > lo + 1e-12 {
                Some(clamp(((latest_px - lo) / (hi - lo)) * 100.0, 0.0, 100.0))
            } else {
                Some(0.0)
            };
            let dd_pct = if hi > 1e-12 {
                Some(clamp((1.0 - latest_px / hi) * 100.0, 0.0, 100.0))
            } else {
                Some(0.0)
            };
            (Some(hi), Some(lo), range_pct, dd_pct)
        } else {
            (None, None, None, None)
        };

    let trend_30d_slope_pct = if d90.len() >= 5 {
        log_linear_slope_pct(&d90[d90.len().saturating_sub(30)..])
    } else if h4_30d.len() >= 8 {
        log_linear_slope_pct(h4_30d)
    } else {
        None
    };

    let vol_regime_pct = if d90.len() >= 6 {
        rolling_bar_vol_percentile(d90, 5)
    } else if h4_30d.len() >= 12 {
        rolling_bar_vol_percentile(h4_30d, 18)
    } else {
        None
    };

    let sr_bars: &[Bar] = if h4_30d.len() >= 6 {
        h4_30d
    } else if d90.len() >= 3 {
        d90
    } else {
        &[]
    };
    let (support_price, resistance_price, support_cushion_pct, resistance_headroom_pct) =
        if let Some((sup, res)) = swing_support_resistance(sr_bars, latest_px) {
            let cush = clamp(((latest_px - sup).max(0.0) / latest_px) * 100.0, 0.0, 99.0);
            let head = clamp(((res - latest_px).max(0.0) / latest_px) * 100.0, 0.0, 200.0);
            (Some(sup), Some(res), Some(cush), Some(head))
        } else {
            (None, None, None, None)
        };

    let mut matured_count = 0u32;
    let mut matured_hits = 0u32;
    for ep in episodes {
        if canonical_halal_symbol(&ep.symbol) == Some(canon) {
            if let Some(ref out) = ep.outcome {
                matured_count = matured_count.saturating_add(1);
                if out.correct_direction {
                    matured_hits = matured_hits.saturating_add(1);
                }
            }
        }
    }
    let memory_hit_rate_pct = if matured_count > 0 {
        Some((matured_hits as f64 / matured_count as f64) * 100.0)
    } else {
        None
    };

    let regime_label = if !has_macro_history {
        if intraday_count > 0 {
            "Awaiting 30d and 90d History".to_string()
        } else {
            "Awaiting Historical Sync".to_string()
        }
    } else {
        let r90 = range_90d_pct.unwrap_or(50.0);
        let t30 = trend_30d_slope_pct.unwrap_or(0.0);
        let dd = drawdown_from_90d_high_pct.unwrap_or(0.0);
        let vpct = vol_regime_pct.unwrap_or(50.0);
        let head = resistance_headroom_pct.unwrap_or(5.0);
        if r90 >= 93.0 && head < 1.8 {
            "Extended Near 90d High".to_string()
        } else if t30 >= 3.0 && (22.0..=88.0).contains(&r90) {
            "Constructive 30d Uptrend".to_string()
        } else if r90 <= 24.0 && dd >= 12.0 {
            "Deep 90d Value Zone".to_string()
        } else if t30 <= -5.0 {
            "30d Corrective Pullback".to_string()
        } else if vpct >= 80.0 {
            "Elevated Swing Regime".to_string()
        } else {
            "Balanced 90d Range".to_string()
        }
    };

    let mem_clause = match (matured_count, memory_hit_rate_pct) {
        (n, Some(hr)) if n >= 3 => format!(", {hr:.0}% outcome accuracy ({n} checks)"),
        _ => String::new(),
    };

    let old_history_note = if has_macro_history {
        let win_lbl = if !d90.is_empty() {
            format!("{}d range", d90.len())
        } else {
            format!("{}x4h range", h4_30d.len())
        };
        let r_txt = range_90d_pct
            .map(|r| format!("{r:.0}% of {win_lbl}"))
            .unwrap_or_else(|| format!("{win_lbl} loaded"));
        let dd_txt = drawdown_from_90d_high_pct
            .map(|d| format!(" ({d:.1}% below high)"))
            .unwrap_or_default();
        let tr_txt = trend_30d_slope_pct
            .map(|t| format!(", 30d trend {t:+.1}%"))
            .unwrap_or_default();
        let vol_txt = vol_regime_pct
            .map(|v| format!(", {v:.0}th-pct volatility"))
            .unwrap_or_default();
        let sup_txt = support_cushion_pct
            .map(|s| format!(", {s:.1}% support cushion"))
            .unwrap_or_default();
        format!("{regime_label}: {r_txt}{dd_txt}{tr_txt}{vol_txt}{sup_txt}{mem_clause}")
    } else if intraday_count > 0 {
        format!(
            "Awaiting 30d and 90d historical candle sync ({intraday_count} intraday candles buffered{mem_clause})"
        )
    } else {
        "Awaiting 30d and 90d historical candle sync".to_string()
    };

    Some(HistoricalRegimeProfile {
        symbol: canon.to_string(),
        name,
        history_window,
        daily_bars_count: d90.len(),
        h4_bars_count: h4_30d.len(),
        intraday_bars_count: intraday_count,
        high_90d,
        low_90d,
        range_90d_pct,
        drawdown_from_90d_high_pct,
        trend_30d_slope_pct,
        vol_regime_pct,
        support_price,
        resistance_price,
        support_cushion_pct,
        resistance_headroom_pct,
        memory_matured_count: matured_count,
        memory_hit_rate_pct,
        regime_label: sanitize_consumer_copy(&regime_label),
        old_history_note: sanitize_consumer_copy(&old_history_note),
    })
}

/// Evaluates all 9 approved Halal coins together for breadth, dispersion, `BTC` leadership,
/// `PAXG` defensive gold rotation, and live order-flow / spread health.
/// Excludes any coin lacking live microstructure (`ts_ms == 0`) from microstructure averages.
pub fn build_full_market_check(
    ts_ms: TsMs,
    coin_changes: &BTreeMap<String, Option<f64>>,
    micro: &BTreeMap<String, LiveMicrostructureReading>,
) -> FullMarketCheck {
    let mut changes_quoted = Vec::with_capacity(APPROVED_HALAL_SYMBOLS.len());
    let mut alt_changes = Vec::with_capacity(7);
    let mut crypto_changes = Vec::with_capacity(8);

    let mut advancing = 0usize;
    let mut declining = 0usize;
    let mut flat = 0usize;
    let mut btc_chg = 0.0_f64;
    let mut has_btc = false;
    let mut paxg_chg = 0.0_f64;
    let mut has_paxg = false;

    let mut micro_reporting = 0usize;
    let mut taker_sum = 0.0_f64;
    let mut ofi_sum = 0.0_f64;
    let mut burst_sum = 0.0_f64;
    let mut spread_reporting = 0usize;
    let mut spread_sum = 0.0_f64;

    for &sym in &APPROVED_HALAL_SYMBOLS {
        if let Some(Some(chg)) = coin_changes.get(sym) {
            if chg.is_finite() {
                changes_quoted.push(*chg);
                if *chg > 0.15 {
                    advancing += 1;
                } else if *chg < -0.15 {
                    declining += 1;
                } else {
                    flat += 1;
                }
                if sym == "BTC" {
                    btc_chg = *chg;
                    has_btc = true;
                    crypto_changes.push(*chg);
                } else if sym == "PAXG" {
                    paxg_chg = *chg;
                    has_paxg = true;
                } else {
                    alt_changes.push(*chg);
                    crypto_changes.push(*chg);
                }
            }
        }

        if let Some(m) = micro.get(sym).filter(|m| m.is_live()) {
            micro_reporting += 1;
            taker_sum += m.taker_buy_pct;
            ofi_sum += m.order_flow_imbalance;
            burst_sum += m.trade_burst_z;
            if let Some(sp) = m.spread_pct.filter(|v| v.is_finite() && *v >= 0.0) {
                spread_reporting += 1;
                spread_sum += sp;
            }
        }
    }

    let n = APPROVED_HALAL_SYMBOLS.len();
    let quoted_n = changes_quoted.len();
    let breadth_ratio = if quoted_n > 0 {
        advancing as f64 / (quoted_n as f64)
    } else {
        0.0
    };

    let dispersion_pct = if quoted_n >= 2 {
        let qf = quoted_n as f64;
        let mean_q = changes_quoted.iter().sum::<f64>() / qf;
        let var_q = changes_quoted
            .iter()
            .map(|c| (c - mean_q) * (c - mean_q))
            .sum::<f64>()
            / qf;
        var_q.max(0.0).sqrt()
    } else {
        0.0
    };

    let alt_mean = if alt_changes.is_empty() {
        0.0
    } else {
        alt_changes.iter().sum::<f64>() / (alt_changes.len() as f64)
    };
    let crypto_mean = if crypto_changes.is_empty() {
        0.0
    } else {
        crypto_changes.iter().sum::<f64>() / (crypto_changes.len() as f64)
    };
    let btc_spread = if has_btc && !alt_changes.is_empty() {
        btc_chg - alt_mean
    } else {
        0.0
    };
    let paxg_div = if has_paxg && !crypto_changes.is_empty() {
        paxg_chg - crypto_mean
    } else {
        0.0
    };
    let defensive_gold_active = has_paxg
        && !crypto_changes.is_empty()
        && paxg_chg >= -0.10
        && crypto_mean <= -0.55
        && paxg_div >= 0.60;

    let (mean_taker_buy_pct, mean_ofi, mean_burst) = if micro_reporting > 0 {
        let mf = micro_reporting as f64;
        (
            Some(taker_sum / mf),
            Some(ofi_sum / mf),
            Some(burst_sum / mf),
        )
    } else {
        (None, None, None)
    };
    let mean_spread = if spread_reporting > 0 {
        Some(spread_sum / (spread_reporting as f64))
    } else {
        None
    };

    let market_posture = if quoted_n == 0 {
        "Awaiting Market Quotes".to_string()
    } else if defensive_gold_active {
        "Defensive Gold Rotation".to_string()
    } else if advancing >= 6 && mean_taker_buy_pct.map_or(true, |t| t >= 51.0) {
        "Broad Halal Advance".to_string()
    } else if declining >= 6 && mean_taker_buy_pct.map_or(true, |t| t <= 49.0) {
        "Broad Market Pullback".to_string()
    } else if has_btc && btc_chg > 0.35 && btc_spread >= 0.75 {
        "Bitcoin Led Selective Market".to_string()
    } else if advancing >= 5 {
        "Constructive Selective Breadth".to_string()
    } else {
        "Balanced Market Consolidation".to_string()
    };

    let summary = if quoted_n == 0 {
        "Awaiting live Halal Spot quotes and order-flow snapshot across 9 coins.".to_string()
    } else {
        let paxg_clause = if !has_paxg {
            "PAXG awaiting quote".to_string()
        } else if defensive_gold_active {
            format!(
                "PAXG gold hedge {:+.2}% outperforming crypto ({:+.2}%)",
                paxg_chg, crypto_mean
            )
        } else {
            format!("PAXG gold {:+.2}%", paxg_chg)
        };
        let flow_clause = match (mean_taker_buy_pct, mean_spread) {
            (Some(tb), Some(sp)) => format!(
                "buyer flow {tb:.1}% ({micro_reporting}/{n} streams), avg spread {sp:.3}%"
            ),
            (Some(tb), None) => format!(
                "buyer flow {tb:.1}% ({micro_reporting}/{n} streams), awaiting bid-ask spread"
            ),
            _ => "awaiting live order-flow snapshot".to_string(),
        };
        format!(
            "{}: {}/{} Halal coins advancing, {}/{} declining (dispersion {:.2}%), BTC {:+.2}% vs alts {:+.2}%, {}, {}.",
            market_posture,
            advancing,
            quoted_n,
            declining,
            quoted_n,
            dispersion_pct,
            btc_chg,
            alt_mean,
            paxg_clause,
            flow_clause
        )
    };

    FullMarketCheck {
        ts_ms,
        watched_coins: n,
        quoted_coins: quoted_n,
        microstructure_coins_reporting: micro_reporting,
        advancing_count: advancing,
        declining_count: declining,
        flat_count: flat,
        breadth_ratio,
        dispersion_pct,
        btc_change_pct: btc_chg,
        alt_mean_change_pct: alt_mean,
        btc_leadership_spread_pct: btc_spread,
        paxg_change_pct: paxg_chg,
        paxg_gold_divergence_pct: paxg_div,
        defensive_gold_active,
        mean_taker_buy_pct,
        mean_order_flow_imbalance: mean_ofi,
        mean_trade_burst_z: mean_burst,
        mean_spread_pct: mean_spread,
        market_posture: sanitize_consumer_copy(&market_posture),
        summary: sanitize_consumer_copy(&summary),
    }
}

/// Dimensionless post-fee core signal from `ContinuousFlowCore` (`SymbolForecastSnapshot`) that avoids
/// double-subtracting full `10 bps` round-trip cost AND `0.25 * sigma_bps` (`~16..24 bps` when real
/// Binance 45m `sigma_bps ~ 64..95`), calibrating shrunk gross forecasts + `p_up_net` against realistic
/// Spot holding costs and live bid-ask spread.
pub fn compute_calibrated_core_edge(
    f: &SymbolForecastSnapshot,
    round_trip_cost_bps: f64,
    live_spread_pct: Option<f64>,
) -> (f64, f64) {
    let rt_cost = round_trip_cost_bps.clamp(2.0, 60.0);
    let pred_gross_bps = f.final_net_bps + rt_cost;
    // Live round-trip execution cost combines exchange fee floor with live spread when measured.
    let fee_only_rt = (rt_cost * 0.60).clamp(4.0, 30.0);
    let live_rt_cost_bps = match live_spread_pct {
        Some(sp) if sp.is_finite() && sp >= 0.0 => (fee_only_rt + sp * 100.0).clamp(5.0, 80.0),
        _ => rt_cost,
    };
    // Amortized per-horizon cost hurdle for multi-bar Spot holds + shrunk forecast scale (`0.12 * sigma`).
    let scale_bps = (0.12 * f.sigma_bps.max(15.0)).max(2.5);
    let net_shrunk_z = (pred_gross_bps - 0.45 * live_rt_cost_bps) / scale_bps;
    let prob_edge = (f.p_up_net - 0.50) * 32.0;
    let core_edge = clamp(1.80 * net_shrunk_z + prob_edge, -14.0, 14.0);
    let risk_cushion = 1.15 + 2.20 * f.vol_stress.clamp(0.0, 1.0);
    (core_edge, risk_cushion)
}

/// Evaluates the complete 10-minute (`600s`) situational `HOLD / BUY / SELL` cycle across all 9 approved Halal coins.
/// Strict honesty invariants:
/// - Never fabricates wallet balance when `equity_usd <= 0.0` (returns `HOLD` + `"Awaiting wallet balance"`).
/// - Never emits `BUY` or synthetic readiness when `ContinuousFlowCore` forecast `fc` is absent (`fc.is_none()`).
/// - Never emits fake `50.0%` taker-buy or `0.04%` spread when live microstructure (`ts_ms > 0`) is absent.
#[allow(clippy::too_many_arguments)]
pub fn compute_situational_decision_cycle(
    cycle_id: u64,
    now_ts_ms: TsMs,
    api_connected: bool,
    autonomy_paused: bool,
    kill_switch: bool,
    calibrating_active: bool,
    min_history_bars: usize,
    round_trip_cost_bps: f64,
    caps: &LiveCaps,
    cash_usd: f64,
    equity_usd: f64,
    bars_1d: &BTreeMap<String, Vec<Bar>>,
    bars_4h: &BTreeMap<String, Vec<Bar>>,
    bars_5m: &BTreeMap<String, Vec<Bar>>,
    bars_15m: &BTreeMap<String, Vec<Bar>>,
    forecasts: &BTreeMap<String, SymbolForecastSnapshot>,
    micro_map: &BTreeMap<String, LiveMicrostructureReading>,
    episodes: &[Episode],
    coin_inputs: &[SituationalCoinInput],
) -> DecisionCycleReport {
    let mut input_by_sym: BTreeMap<&'static str, &SituationalCoinInput> = BTreeMap::new();
    for ci in coin_inputs {
        if let Some(canon) = canonical_halal_symbol(&ci.symbol) {
            input_by_sym.insert(canon, ci);
        }
    }

    let mut profiles: BTreeMap<String, HistoricalRegimeProfile> = BTreeMap::new();
    let mut micro_out: BTreeMap<String, LiveMicrostructureReading> = BTreeMap::new();
    let mut blended_changes: BTreeMap<String, Option<f64>> = BTreeMap::new();
    let mut prices_by_sym: BTreeMap<&'static str, f64> = BTreeMap::new();

    for &sym in &APPROVED_HALAL_SYMBOLS {
        let pair = format!("{sym}USDT");
        let b1d = bars_1d
            .get(&pair)
            .or_else(|| bars_1d.get(sym))
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let b4h = bars_4h
            .get(&pair)
            .or_else(|| bars_4h.get(sym))
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let b5m = bars_5m
            .get(&pair)
            .or_else(|| bars_5m.get(sym))
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let b15m = bars_15m
            .get(&pair)
            .or_else(|| bars_15m.get(sym))
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let fc = forecasts.get(&pair).or_else(|| forecasts.get(sym));
        let ci = input_by_sym.get(sym).copied();

        let px = ci
            .map(|c| c.price)
            .filter(|p| p.is_finite() && *p > 0.0)
            .or_else(|| fc.map(|f| f.close_price))
            .or_else(|| b5m.last().map(|b| b.close))
            .or_else(|| b15m.last().map(|b| b.close))
            .or_else(|| b4h.last().map(|b| b.close))
            .or_else(|| b1d.last().map(|b| b.close))
            .unwrap_or(0.0);
        prices_by_sym.insert(sym, px);

        if let Some(prof) =
            build_historical_regime_profile(sym, b1d, b4h, b5m, b15m, Some(px), episodes)
        {
            profiles.insert(sym.to_string(), prof);
        }

        let intra_chg_opt = if b5m.len() >= 3 && b5m[b5m.len() - 3].close > 0.0 {
            Some(((b5m[b5m.len() - 1].close / b5m[b5m.len() - 3].close) - 1.0) * 100.0)
        } else if b15m.len() >= 2 && b15m[b15m.len() - 2].close > 0.0 {
            Some(((b15m[b15m.len() - 1].close / b15m[b15m.len() - 2].close) - 1.0) * 100.0)
        } else {
            None
        };

        let chg_24h_opt = ci
            .filter(|c| c.price > 0.0 && c.chg_24h_pct.is_finite())
            .map(|c| c.chg_24h_pct)
            .or_else(|| {
                if b1d.len() >= 2 && b1d[b1d.len() - 2].close > 0.0 {
                    Some(((b1d[b1d.len() - 1].close / b1d[b1d.len() - 2].close) - 1.0) * 100.0)
                } else {
                    intra_chg_opt
                }
            });

        let blended_opt = match (chg_24h_opt, intra_chg_opt) {
            (Some(c24), Some(ci_chg)) => Some(0.65 * c24 + 0.35 * (ci_chg * 3.0)),
            (Some(c24), None) => Some(c24),
            (None, Some(ci_chg)) => Some(ci_chg),
            (None, None) => None,
        };
        blended_changes.insert(sym.to_string(), blended_opt);

        if let Some(live_m) = micro_map
            .get(&pair)
            .or_else(|| micro_map.get(sym))
            .filter(|m| m.is_live())
            .cloned()
        {
            micro_out.insert(sym.to_string(), live_m);
        }
    }

    let full_market = build_full_market_check(now_ts_ms, &blended_changes, &micro_out);
    let reserve_pct = (caps.reserve_target * 100.0).round() as u32;
    let coin_cap_pct = (caps.per_coin_cap * 100.0).round() as u32;

    let has_wallet_balance =
        equity_usd.is_finite() && equity_usd > 0.0 && cash_usd.is_finite() && cash_usd >= 0.0;
    let can_execute_orders = api_connected
        && has_wallet_balance
        && !autonomy_paused
        && !kill_switch
        && !calibrating_active
        && caps.pressure < 0.78;

    let min_reserve_usd = if has_wallet_balance {
        equity_usd * caps.reserve_target
    } else {
        0.0
    };
    let mut remaining_deployable_usd = if has_wallet_balance {
        (cash_usd - min_reserve_usd).max(0.0)
    } else {
        0.0
    };
    let single_coin_limit_usd = if has_wallet_balance {
        (equity_usd * caps.per_coin_cap).max(0.0)
    } else {
        0.0
    };

    struct ScoredDraft {
        sym: &'static str,
        price: f64,
        chg_pct: f64,
        is_held: bool,
        avg_entry: f64,
        floor_price: f64,
        target_price: f64,
        has_forecast: bool,
        b15m_len: usize,
        spread_pct: Option<f64>,
        taker_buy_pct: Option<f64>,
        ofi: Option<f64>,
        situational_score: Option<f64>,
        hurdle: f64,
        readiness_pct: u32,
        old_history_note: String,
        market_flow_note: String,
        trend_30d: Option<f64>,
        range_90d: Option<f64>,
    }

    let mut drafts: Vec<ScoredDraft> = Vec::with_capacity(APPROVED_HALAL_SYMBOLS.len());
    for &sym in &APPROVED_HALAL_SYMBOLS {
        let pair = format!("{sym}USDT");
        let prof = &profiles[sym];
        let micro_opt = micro_out.get(sym);
        let fc = forecasts.get(&pair).or_else(|| forecasts.get(sym));
        let ci = input_by_sym.get(sym).copied();
        let b15m_len = bars_15m
            .get(&pair)
            .or_else(|| bars_15m.get(sym))
            .map(Vec::len)
            .unwrap_or(0);

        let price = prices_by_sym[sym];
        let chg_pct = ci
            .filter(|c| c.price > 0.0 && c.chg_24h_pct.is_finite())
            .map(|c| c.chg_24h_pct)
            .or_else(|| blended_changes.get(sym).and_then(|v| *v))
            .unwrap_or(0.0);
        let is_held = ci.map(|c| c.is_held && c.held_qty > 0.0).unwrap_or(false);
        let avg_entry = ci.map(|c| c.avg_entry_price).unwrap_or(0.0);

        let floor_price = ci
            .map(|c| c.floor_price)
            .filter(|p| p.is_finite() && *p > 0.0)
            .or_else(|| {
                if price <= 0.0 {
                    None
                } else if let Some(sup) = prof.support_price {
                    Some(sup.min(price * 0.994))
                } else if let Some(f) = fc {
                    let sw = (2.2 * f.bar_vol_bps / 10_000.0).clamp(0.008, 0.065);
                    Some(price * (1.0 - sw))
                } else {
                    None
                }
            })
            .unwrap_or(0.0);

        let target_price = ci
            .map(|c| c.target_price)
            .filter(|p| p.is_finite() && *p > 0.0)
            .or_else(|| {
                if price <= 0.0 {
                    None
                } else if let Some(res) = prof.resistance_price {
                    Some(res.max(price * 1.008))
                } else if let Some(f) = fc {
                    let sw = (2.2 * f.bar_vol_bps / 10_000.0).clamp(0.008, 0.065);
                    Some(price * (1.0 + 1.6 * sw))
                } else {
                    None
                }
            })
            .unwrap_or(0.0);

        let spread_pct = micro_opt.and_then(|m| m.spread_pct);
        let taker_buy_pct = micro_opt.map(|m| m.taker_buy_pct);
        let ofi = micro_opt.map(|m| m.order_flow_imbalance);

        // Compute score & readiness ONLY when a real `ContinuousFlowCore` forecast `fc` exists!
        let (has_forecast, situational_score, hurdle, readiness_pct) = if let Some(f) = fc {
            let (core_edge, risk_cushion) =
                compute_calibrated_core_edge(f, round_trip_cost_bps, spread_pct);

            // Unvalidated heuristic overlay adjustments (applied strictly when underlying real data exists):
            let mut hist_adj = 0.0_f64;
            if let (Some(t30), Some(r90)) = (prof.trend_30d_slope_pct, prof.range_90d_pct) {
                if t30 >= 2.5 && (18.0..=86.0).contains(&r90) {
                    hist_adj += clamp(1.4 + 0.12 * t30, 1.4, 2.8);
                } else if r90 <= 25.0
                    && prof.support_cushion_pct.unwrap_or(10.0) <= 5.0
                    && ofi.unwrap_or(0.0) > 0.04
                {
                    hist_adj += 1.9;
                }
                if r90 >= 94.0 && prof.resistance_headroom_pct.unwrap_or(5.0) < 1.5 {
                    hist_adj -= 4.6;
                }
                if t30 <= -6.0 && ofi.unwrap_or(0.0) < 0.0 {
                    hist_adj -= 3.4;
                }
            }
            if let Some(vpct) = prof.vol_regime_pct {
                if vpct >= 85.0 {
                    hist_adj -= 1.8;
                }
            }
            if let Some(hr) = prof.memory_hit_rate_pct {
                if prof.memory_matured_count >= 5 {
                    hist_adj += clamp((hr - 50.0) * 0.08, -1.8, 1.8);
                }
            }

            let mkt_adj = if full_market.quoted_coins == 0 {
                0.0
            } else if sym == "PAXG" && full_market.defensive_gold_active {
                2.8
            } else if sym != "PAXG" && full_market.declining_count >= 7 {
                -3.0
            } else if full_market.advancing_count >= 6
                && full_market.mean_taker_buy_pct.map_or(true, |t| t >= 50.5)
            {
                1.6
            } else if full_market.advancing_count >= 5
                && full_market.mean_taker_buy_pct.map_or(true, |t| t >= 50.5)
            {
                1.0
            } else {
                0.0
            };

            let micro_adj = if let Some(m) = micro_opt {
                let flow_boost = m.order_flow_imbalance
                    * 6.5
                    * (1.0 + 0.12 * m.trade_burst_z.clamp(0.0, 3.0));
                let spread_pen = match m.spread_pct {
                    Some(sp) if sp > 0.10 => clamp((sp - 0.10) * 28.0, 0.0, 10.0),
                    _ => 0.0,
                };
                flow_boost - spread_pen
            } else {
                0.0
            };

            let s_score = core_edge + hist_adj + mkt_adj + micro_adj - risk_cushion;
            let eff_bars = b15m_len.max(min_history_bars);
            // `hurdle` in normalized situational units (~2.5): `s_score >= 0.0` <=> `readiness_pct >= 82`.
            let norm_sigma = 10.0_f64;
            let r_pct = compute_readiness_pct(
                eff_bars,
                min_history_bars,
                Some(s_score),
                Some(norm_sigma),
                0.25,
                chg_pct,
            );
            (true, Some(s_score), 2.5, r_pct)
        } else {
            // No ContinuousFlowCore forecast yet: report honest warmup % (0..=45%) and never synthesize base_score!
            let min_b = min_history_bars.max(1);
            let warmup_pct = if b15m_len == 0 || b15m_len >= min_b {
                0
            } else {
                ((b15m_len * 45) / min_b).clamp(1, 45) as u32
            };
            (false, None, 7.0, warmup_pct)
        };

        let market_flow_note = if let Some(m) = micro_opt {
            let flow_tone = if m.taker_buy_pct >= 53.0 {
                "net buyer absorption"
            } else if m.taker_buy_pct <= 47.0 {
                "seller pressure"
            } else {
                "balanced two-way flow"
            };
            let sp_clause = match m.spread_pct {
                Some(sp) => format!("spread {sp:.3}%"),
                None => "awaiting bid-ask spread".to_string(),
            };
            let br_clause = if full_market.quoted_coins > 0 {
                format!(
                    "market breadth {}/{} advancing",
                    full_market.advancing_count, full_market.quoted_coins
                )
            } else {
                "awaiting market breadth".to_string()
            };
            sanitize_consumer_copy(&format!(
                "Taker buyers {:.1}% ({flow_tone}), {sp_clause}, {br_clause}",
                m.taker_buy_pct
            ))
        } else if full_market.quoted_coins > 0 {
            sanitize_consumer_copy(&format!(
                "Awaiting live order-flow and bid-ask spread snapshot (market breadth {}/{} advancing)",
                full_market.advancing_count, full_market.quoted_coins
            ))
        } else {
            "Awaiting live order-flow and bid-ask spread snapshot".to_string()
        };

        drafts.push(ScoredDraft {
            sym,
            price,
            chg_pct,
            is_held,
            avg_entry,
            floor_price,
            target_price,
            has_forecast,
            b15m_len,
            spread_pct,
            taker_buy_pct,
            ofi,
            situational_score,
            hurdle,
            readiness_pct,
            old_history_note: prof.old_history_note.clone(),
            market_flow_note,
            trend_30d: prof.trend_30d_slope_pct,
            range_90d: prof.range_90d_pct,
        });
    }

    // Rank unheld entry candidates: STRICTLY requires `has_forecast` (`fc.is_some()`), warmed 15m bars,
    // positive price, `readiness_pct >= 82`, and reasonable spread when spread is measured.
    let mut buy_eligible_order: Vec<usize> = drafts
        .iter()
        .enumerate()
        .filter(|(_, d)| {
            !d.is_held
                && d.has_forecast
                && d.b15m_len >= min_history_bars.max(1)
                && d.price > 0.0
                && d.readiness_pct >= 82
                && d.spread_pct.map_or(true, |sp| sp <= 0.25)
        })
        .map(|(idx, _)| idx)
        .collect();
    buy_eligible_order.sort_by(|&a, &b| {
        drafts[b]
            .readiness_pct
            .cmp(&drafts[a].readiness_pct)
            .then_with(|| {
                drafts[b]
                    .situational_score
                    .unwrap_or(f64::NEG_INFINITY)
                    .partial_cmp(&drafts[a].situational_score.unwrap_or(f64::NEG_INFINITY))
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
    });

    let mut approved_buy_indices = Vec::new();
    if can_execute_orders && single_coin_limit_usd >= 12.0 {
        for idx in buy_eligible_order {
            let slice = remaining_deployable_usd.min(single_coin_limit_usd);
            if slice >= 12.0 && approved_buy_indices.len() < 2 {
                approved_buy_indices.push(idx);
                remaining_deployable_usd = (remaining_deployable_usd - slice).max(0.0);
            }
        }
    }

    let mut coin_decisions = Vec::with_capacity(drafts.len());
    let mut buy_symbols = Vec::new();
    let mut sell_symbols = Vec::new();
    let mut hold_position_symbols = Vec::new();
    let mut hold_cash_symbols = Vec::new();

    for (idx, d) in drafts.iter().enumerate() {
        let name = halal_coin_name(d.sym).to_string();
        let (decision, sub_status, reason) = if d.is_held {
            let floor_breach = d.floor_price > 0.0 && d.price > 0.0 && d.price <= d.floor_price;
            let profit_trim = d.target_price > 0.0
                && d.price >= d.target_price
                && (d.ofi.map_or(false, |o| o < -0.05)
                    || d.situational_score.map_or(false, |s| s < 0.0));
            let trend_exit = d.situational_score.map_or(false, |s| s < -(0.60 * d.hurdle))
                && d.trend_30d.map_or(false, |t| t < -3.0)
                && d.ofi.map_or(false, |o| o < -0.08);

            let pnl_clause = if d.avg_entry > 0.0 && d.price > 0.0 {
                let pnl_pct = ((d.price / d.avg_entry) - 1.0) * 100.0;
                format!(" ({pnl_pct:+.2}% vs entry)")
            } else {
                String::new()
            };

            if !autonomy_paused && !kill_switch && api_connected && floor_breach {
                sell_symbols.push(d.sym.to_string());
                (
                    "SELL".to_string(),
                    "Floor Protection".to_string(),
                    format!(
                        "Price {} touched protection floor {}{}; exiting to cash reserve.",
                        format_usd_clean(d.price),
                        format_usd_clean(d.floor_price),
                        pnl_clause
                    ),
                )
            } else if !autonomy_paused && !kill_switch && api_connected && profit_trim {
                sell_symbols.push(d.sym.to_string());
                let flow_txt = d
                    .taker_buy_pct
                    .map(|tb| format!(" with cooling buyer flow ({tb:.1}%)"))
                    .unwrap_or_default();
                (
                    "SELL".to_string(),
                    "Profit Protection".to_string(),
                    format!(
                        "Reached target {}{}{}; locking in Spot gain.",
                        format_usd_clean(d.target_price),
                        flow_txt,
                        pnl_clause
                    ),
                )
            } else if !autonomy_paused && !kill_switch && api_connected && trend_exit {
                sell_symbols.push(d.sym.to_string());
                (
                    "SELL".to_string(),
                    "Momentum Exit".to_string(),
                    format!(
                        "30d trend ({:+.1}%) and live seller flow ({:.1}% buyers) weakened{}; rotating to cash.",
                        d.trend_30d.unwrap_or(0.0),
                        d.taker_buy_pct.unwrap_or(0.0),
                        pnl_clause
                    ),
                )
            } else {
                hold_position_symbols.push(d.sym.to_string());
                let sub = if !api_connected || autonomy_paused {
                    if floor_breach {
                        "Floor Alert (Paused)"
                    } else {
                        "Hold Position (Paused)"
                    }
                } else {
                    "Hold Position"
                };
                let floor_txt = if d.price > 0.0 && d.floor_price > 0.0 && d.price > d.floor_price {
                    let cushion_pct = ((d.price - d.floor_price) / d.price) * 100.0;
                    format!(
                        " ({cushion_pct:.1}% above {} protection floor)",
                        format_usd_clean(d.floor_price)
                    )
                } else {
                    String::new()
                };
                (
                    "HOLD".to_string(),
                    sub.to_string(),
                    format!(
                        "Holding Spot position at {}{}{}.",
                        format_usd_clean(d.price),
                        pnl_clause,
                        floor_txt
                    ),
                )
            }
        } else if approved_buy_indices.contains(&idx) {
            buy_symbols.push(d.sym.to_string());
            let range_txt = d
                .range_90d
                .map(|r| format!("{r:.0}% of 90d range"))
                .unwrap_or_else(|| "awaiting 90d range".to_string());
            let flow_txt = d
                .taker_buy_pct
                .map(|tb| format!(", {tb:.1}% buyer flow"))
                .unwrap_or_default();
            (
                "BUY".to_string(),
                "Spot Entry".to_string(),
                format!(
                    "Readiness {}% cleared post-fee hurdle at {} ({}{}) within {}% coin cap.",
                    d.readiness_pct,
                    format_usd_clean(d.price),
                    range_txt,
                    flow_txt,
                    coin_cap_pct
                ),
            )
        } else {
            hold_cash_symbols.push(d.sym.to_string());
            let (sub, rsn) = if d.price <= 0.0 {
                (
                    "Awaiting Feed",
                    "Awaiting live Spot quote and historical candles before scoring entry."
                        .to_string(),
                )
            } else if !d.has_forecast {
                let min_b = min_history_bars.max(1);
                (
                    "Awaiting Model Forecast",
                    format!(
                        "Awaiting Aras 15m model forecast ({}/{} candles warmed); holding cash.",
                        d.b15m_len.min(min_b),
                        min_b
                    ),
                )
            } else if !api_connected {
                (
                    "Hold Cash (Standby)",
                    format!(
                        "Readiness {}% at {}; connect Binance key in Settings to enable Spot execution.",
                        d.readiness_pct,
                        format_usd_clean(d.price)
                    ),
                )
            } else if !has_wallet_balance {
                (
                    "Awaiting Wallet Balance",
                    format!(
                        "Readiness {}% at {}; awaiting synced Spot wallet balance before sizing entries.",
                        d.readiness_pct,
                        format_usd_clean(d.price)
                    ),
                )
            } else if autonomy_paused {
                if d.readiness_pct >= 82 {
                    (
                        "Entry Ready (Paused)",
                        format!(
                            "Readiness {}% cleared post-fee hurdle at {}, holding cash while trading is paused.",
                            d.readiness_pct,
                            format_usd_clean(d.price)
                        ),
                    )
                } else {
                    (
                        "Hold Cash (Paused)",
                        format!(
                            "Readiness {}% (82% needed) while engine is paused; keeping {}% cash reserve.",
                            d.readiness_pct, reserve_pct
                        ),
                    )
                }
            } else if kill_switch || caps.pressure >= 0.78 {
                (
                    "Protected Cash",
                    format!(
                        "Protection shield active during elevated market stress; preserving {}% cash reserve.",
                        reserve_pct
                    ),
                )
            } else if d.readiness_pct >= 82 && d.spread_pct.map_or(false, |sp| sp > 0.25) {
                (
                    "Spread Guard",
                    format!(
                        "Readiness {}% but live spread ({:.2}%) is wide; holding cash to avoid slippage.",
                        d.readiness_pct,
                        d.spread_pct.unwrap_or(0.0)
                    ),
                )
            } else if d.readiness_pct >= 82 {
                (
                    "Reserve Protected",
                    format!(
                        "Readiness {}% qualified, holding cash so portfolio stays above {}% cash reserve target.",
                        d.readiness_pct, reserve_pct
                    ),
                )
            } else if d.range_90d.map_or(false, |r| r >= 94.0) {
                (
                    "Hold Cash",
                    format!(
                        "Extended at {:.0}% of 90d range (readiness {}%); avoiding top chase near resistance.",
                        d.range_90d.unwrap_or(95.0),
                        d.readiness_pct
                    ),
                )
            } else {
                let gap = 82u32.saturating_sub(d.readiness_pct);
                (
                    "Hold Cash",
                    format!(
                        "Readiness {}% (+{}% needed to clear trading fees and swing cushion); holding cash.",
                        d.readiness_pct, gap
                    ),
                )
            };
            ("HOLD".to_string(), sub.to_string(), rsn)
        };

        coin_decisions.push(CoinSituationalDecision {
            symbol: d.sym.to_string(),
            name,
            decision,
            sub_status: sanitize_consumer_copy(&sub_status),
            readiness_pct: d.readiness_pct,
            price: d.price,
            chg_pct: d.chg_pct,
            is_held: d.is_held,
            floor_price: d.floor_price,
            target_price: d.target_price,
            spread_pct: d.spread_pct,
            taker_buy_pct: d.taker_buy_pct,
            old_history_note: d.old_history_note.clone(),
            market_flow_note: d.market_flow_note.clone(),
            reason: sanitize_consumer_copy(&reason),
        });
    }

    let portfolio_decision = if !sell_symbols.is_empty() {
        "SELL".to_string()
    } else if !buy_symbols.is_empty() {
        "BUY".to_string()
    } else {
        "HOLD".to_string()
    };

    let macro_ready: Vec<&HistoricalRegimeProfile> = profiles
        .values()
        .filter(|p| p.range_90d_pct.is_some())
        .collect();
    let max_d_bars = profiles
        .values()
        .map(|p| p.daily_bars_count)
        .max()
        .unwrap_or(0);
    let max_h4_bars = profiles
        .values()
        .map(|p| p.h4_bars_count)
        .max()
        .unwrap_or(0);

    let old_history_summary = sanitize_consumer_copy(&if !macro_ready.is_empty() {
        let ready_n = macro_ready.len();
        let uptrend_cnt = macro_ready
            .iter()
            .filter(|p| p.trend_30d_slope_pct.unwrap_or(0.0) >= 2.0)
            .count();
        let value_cnt = macro_ready
            .iter()
            .filter(|p| p.range_90d_pct.unwrap_or(50.0) <= 30.0)
            .count();
        let extended_cnt = macro_ready
            .iter()
            .filter(|p| p.range_90d_pct.unwrap_or(50.0) >= 88.0)
            .count();
        let mean_range = macro_ready
            .iter()
            .filter_map(|p| p.range_90d_pct)
            .sum::<f64>()
            / (ready_n as f64);
        format!(
            "Checked {}d daily and {}x4h candles across {}/9 Halal coins: {}/{} in 30d uptrends, {}/{} in lower value zone, {}/{} near 90d highs (mean range {:.0}%).",
            max_d_bars, max_h4_bars, ready_n, uptrend_cnt, ready_n, value_cnt, ready_n, extended_cnt, ready_n, mean_range
        )
    } else {
        "Awaiting 30d and 90d historical candle sync across 9 Halal coins.".to_string()
    });

    let next_at_ms = now_ts_ms.saturating_add(DECISION_INTERVAL_SECS * 1_000);
    let forecasted_cnt = drafts.iter().filter(|d| d.has_forecast).count();
    let top_watch = coin_decisions
        .iter()
        .zip(drafts.iter())
        .filter(|(c, d)| !c.is_held && d.has_forecast)
        .map(|(c, _)| c)
        .max_by_key(|c| c.readiness_pct);
    let top_txt = if let Some(c) = top_watch {
        format!("top setup {} at {}% readiness", c.symbol, c.readiness_pct)
    } else if forecasted_cnt == 0 {
        "awaiting 15m model forecasts".to_string()
    } else {
        "all 9 streams monitored".to_string()
    };

    let current_situation_summary = sanitize_consumer_copy(&match portfolio_decision.as_str() {
        "SELL" => format!(
            "10m verdict SELL ({}) to protect capital and restore {}% cash reserve; {} other Halal pairs on HOLD. Next 10m review in {} with 20s floor checks active.",
            sell_symbols.join(", "),
            reserve_pct,
            9usize.saturating_sub(sell_symbols.len()),
            format_duration_clean(DECISION_INTERVAL_SECS)
        ),
        "BUY" => format!(
            "10m verdict BUY ({}) within {}% coin cap while keeping {}% cash reserve; {} other Halal pairs on HOLD. Next 10m review in {} with 20s floor checks active.",
            buy_symbols.join(", "),
            coin_cap_pct,
            reserve_pct,
            9usize.saturating_sub(buy_symbols.len()),
            format_duration_clean(DECISION_INTERVAL_SECS)
        ),
        _ => {
            if !hold_position_symbols.is_empty() {
                format!(
                    "10m verdict HOLD across all 9 Halal coins: holding {} active position(s) ({}) above protection floors and keeping {}% cash reserve ({}). Next 10m decision in {}.",
                    hold_position_symbols.len(),
                    hold_position_symbols.join(", "),
                    reserve_pct,
                    top_txt,
                    format_duration_clean(DECISION_INTERVAL_SECS)
                )
            } else if !api_connected {
                format!(
                    "10m verdict HOLD across all 9 Halal coins while awaiting Binance key connection ({}; {}% target cash reserve). Next 10m situational check in {}.",
                    top_txt,
                    reserve_pct,
                    format_duration_clean(DECISION_INTERVAL_SECS)
                )
            } else if !has_wallet_balance {
                format!(
                    "10m verdict HOLD across all 9 Halal coins while awaiting synced Spot wallet balance ({}). Next 10m situational check in {}.",
                    top_txt,
                    format_duration_clean(DECISION_INTERVAL_SECS)
                )
            } else if autonomy_paused {
                format!(
                    "10m verdict HOLD across all 9 Halal coins while trading is paused ({}; {}% target cash reserve). Next 10m situational check in {}.",
                    top_txt,
                    reserve_pct,
                    format_duration_clean(DECISION_INTERVAL_SECS)
                )
            } else {
                format!(
                    "10m verdict HOLD cash across all 9 Halal coins ({}; 82% needed to clear fees and swing risk with {}% cash reserve). Next 10m decision in {}.",
                    top_txt,
                    reserve_pct,
                    format_duration_clean(DECISION_INTERVAL_SECS)
                )
            }
        }
    });

    DecisionCycleReport {
        cycle_id,
        decision_interval_secs: DECISION_INTERVAL_SECS,
        decided_at_ms: now_ts_ms,
        next_decision_at_ms: next_at_ms,
        next_decision_in_secs: DECISION_INTERVAL_SECS,
        portfolio_decision,
        buy_symbols,
        sell_symbols,
        hold_position_symbols,
        hold_cash_symbols,
        old_history_summary,
        full_market_summary: full_market.summary.clone(),
        current_situation_summary,
        full_market_check: full_market,
        live_microstructure: micro_out,
        historical_profiles: profiles,
        coin_decisions,
    }
}

/// Fast 20s between-cycle protective floor check on held Spot positions.
pub fn evaluate_emergency_floor_protections(
    now_ts_ms: TsMs,
    coins: &[SituationalCoinInput],
) -> Vec<EmergencyFloorAlert> {
    let mut alerts = Vec::new();
    for c in coins {
        let Some(canon) = canonical_halal_symbol(&c.symbol) else {
            continue;
        };
        if c.is_held
            && c.held_qty > 0.0
            && c.price > 0.0
            && c.floor_price > 0.0
            && c.price <= c.floor_price
        {
            let breach_pct =
                clamp(((c.floor_price - c.price) / c.floor_price) * 100.0, 0.0, 100.0);
            let name = halal_coin_name(canon).to_string();
            let reason = sanitize_consumer_copy(&format!(
                "Fast floor protection: {} ({}) at {} crossed below {} floor ({:.2}% breach); immediate protective SELL.",
                name,
                canon,
                format_usd_clean(c.price),
                format_usd_clean(c.floor_price),
                breach_pct
            ));
            alerts.push(EmergencyFloorAlert {
                symbol: canon.to_string(),
                name,
                ts_ms: now_ts_ms,
                price: c.price,
                floor_price: c.floor_price,
                breach_pct,
                decision: "SELL".to_string(),
                reason,
            });
        }
    }
    alerts
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::risk::{RiskEngine, RiskInputs};

    fn make_series(
        n: usize,
        start_px: f64,
        step_pct: f64,
        step_ms: u64,
        base_ts: u64,
    ) -> Vec<Bar> {
        let mut out = Vec::with_capacity(n);
        let mut px = start_px;
        for i in 0..n {
            let o = px;
            px = (px * (1.0 + step_pct)).max(0.05);
            let c = px;
            out.push(Bar {
                open_time_ms: base_ts + (i as u64) * step_ms,
                close_time_ms: base_ts + (i as u64 + 1) * step_ms - 1,
                open: o,
                high: o.max(c) * 1.008,
                low: o.min(c) * 0.992,
                close: c,
                volume: 500.0 + (i as f64) * 3.0,
            });
        }
        out
    }

    #[test]
    fn situational_cycle_scores_all_9_coins_detects_paxg_gold_hedge_and_stays_consumer_pure() {
        let ts = 1_798_700_000_000_u64;
        let mut b1d = BTreeMap::new();
        let mut b4h = BTreeMap::new();
        let mut b5m = BTreeMap::new();
        let mut b15m = BTreeMap::new();
        let mut micro = BTreeMap::new();
        let mut forecasts = BTreeMap::new();
        let mut inputs = Vec::new();

        for (idx, &sym) in APPROVED_HALAL_SYMBOLS.iter().enumerate() {
            let pair = format!("{sym}USDT");
            let is_paxg = sym == "PAXG";
            let drift_1d = if is_paxg { 0.0022 } else { -0.0025 };
            let chg_24h = if is_paxg {
                1.45
            } else {
                -1.85 - (idx as f64) * 0.1
            };
            b1d.insert(
                pair.clone(),
                make_series(90, 100.0, drift_1d, 86_400_000, ts - 91 * 86_400_000),
            );
            b4h.insert(
                pair.clone(),
                make_series(180, 100.0, drift_1d / 4.0, 14_400_000, ts - 181 * 14_400_000),
            );
            b5m.insert(
                pair.clone(),
                make_series(60, 105.0, drift_1d / 12.0, 300_000, ts - 61 * 300_000),
            );
            b15m.insert(
                pair.clone(),
                make_series(30, 105.0, drift_1d / 8.0, 900_000, ts - 31 * 900_000),
            );
            let tbr = if is_paxg { 0.64 } else { 0.43 };
            micro.insert(
                pair.clone(),
                LiveMicrostructureReading {
                    ts_ms: ts,
                    taker_buy_ratio: tbr,
                    taker_buy_pct: tbr * 100.0,
                    order_flow_imbalance: 2.0 * tbr - 1.0,
                    trade_burst_z: if is_paxg { 1.5 } else { 0.2 },
                    trade_count: 1400,
                    spread_pct: Some(0.025),
                },
            );
            let last_px = if is_paxg {
                2685.0
            } else {
                100.0 + (idx as f64) * 10.0
            };
            forecasts.insert(
                pair,
                SymbolForecastSnapshot {
                    ts_ms: ts,
                    close_price: last_px,
                    final_net_bps: if is_paxg { 14.0 } else { -8.0 },
                    model_net_bps: if is_paxg { 12.0 } else { -7.0 },
                    memory_bps: if is_paxg { 2.0 } else { -1.0 },
                    sigma_bps: 18.0,
                    p_up_net: if is_paxg { 0.64 } else { 0.39 },
                    score_bps: if is_paxg { 9.5 } else { -12.5 },
                    vol_stress: 0.2,
                    spread_stress: 0.1,
                    bar_vol_bps: 12.0,
                    last_action: "abstain".to_string(),
                },
            );
            inputs.push(SituationalCoinInput {
                symbol: sym.to_string(),
                price: last_px,
                chg_24h_pct: chg_24h,
                is_held: false,
                held_qty: 0.0,
                cost_basis_usd: 0.0,
                avg_entry_price: 0.0,
                floor_price: last_px * 0.98,
                target_price: last_px * 1.03,
            });
        }

        let caps = RiskEngine::default().compute(&RiskInputs::default(), 0.0, ts);
        let rep = compute_situational_decision_cycle(
            1,
            ts,
            true,
            false,
            false,
            false,
            21,
            10.0,
            &caps,
            5_000.0,
            5_000.0,
            &b1d,
            &b4h,
            &b5m,
            &b15m,
            &forecasts,
            &micro,
            &[],
            &inputs,
        );

        assert_eq!(rep.decision_interval_secs, 600);
        assert_eq!(rep.coin_decisions.len(), 9);
        assert!(rep.full_market_check.defensive_gold_active);
        assert_eq!(rep.portfolio_decision, "BUY");
        assert_eq!(rep.buy_symbols, vec!["PAXG".to_string()]);

        let paxg_dec = rep
            .coin_decisions
            .iter()
            .find(|c| c.symbol == "PAXG")
            .expect("paxg");
        assert_eq!(paxg_dec.decision, "BUY");
        assert!(paxg_dec.readiness_pct >= 82);

        for c in &rep.coin_decisions {
            assert!(matches!(c.decision.as_str(), "HOLD" | "BUY" | "SELL"));
            let combined = format!(
                "{} {} {} {} {}",
                c.sub_status,
                c.old_history_note,
                c.market_flow_note,
                c.reason,
                rep.current_situation_summary
            );
            assert!(!combined.contains('_'), "snake_case leaked: {combined}");
            assert!(!combined.contains('\u{2014}'), "em-dash leaked: {combined}");
            assert!(
                !combined.to_lowercase().contains("bps"),
                "bps leaked: {combined}"
            );
        }

        let later = rep.with_now(ts + 180_000);
        assert_eq!(later.next_decision_in_secs, 420);

        let mut breach_in = inputs.clone();
        breach_in[0].is_held = true;
        breach_in[0].held_qty = 0.05;
        breach_in[0].floor_price = 105.0;
        breach_in[0].price = 103.5;
        let alerts = evaluate_emergency_floor_protections(ts + 20_000, &breach_in);
        assert_eq!(alerts.len(), 1);
        assert_eq!(alerts[0].symbol, "BTC");
        assert_eq!(alerts[0].decision, "SELL");
    }

    #[test]
    fn honesty_audit_no_fabricated_btc_90d_micro_wallet_or_forecastless_buy() {
        let ts = 1_798_710_000_000_u64;
        let caps = RiskEngine::default().compute(&RiskInputs::default(), 0.0, ts);

        // 1. Unknown or unapproved symbols return None (never silently become BTC!).
        assert!(build_historical_regime_profile("FAKECOIN", &[], &[], &[], &[], Some(50.0), &[]).is_none());
        assert!(build_historical_regime_profile("BNBUSDT", &[], &[], &[], &[], Some(600.0), &[]).is_none());

        // 2. Zero bars (with live price) -> all *_90d / *_30d / support / resistance fields are None + "Awaiting".
        let empty_prof =
            build_historical_regime_profile("ETH", &[], &[], &[], &[], Some(3200.0), &[])
                .expect("eth");
        assert_eq!(empty_prof.history_window, "awaiting");
        assert!(empty_prof.high_90d.is_none());
        assert!(empty_prof.low_90d.is_none());
        assert!(empty_prof.range_90d_pct.is_none());
        assert!(empty_prof.drawdown_from_90d_high_pct.is_none());
        assert!(empty_prof.trend_30d_slope_pct.is_none());
        assert!(empty_prof.vol_regime_pct.is_none());
        assert!(empty_prof.support_price.is_none());
        assert!(empty_prof.resistance_price.is_none());
        assert!(empty_prof.old_history_note.to_lowercase().contains("awaiting"));

        // Intraday-only bars -> *_90d and *_30d remain None (never stuffed with intraday numbers!).
        let intra = make_series(30, 3200.0, 0.001, 900_000, ts - 31 * 900_000);
        let intra_prof =
            build_historical_regime_profile("ETH", &[], &[], &[], &intra, Some(3290.0), &[])
                .expect("eth intra");
        assert_eq!(intra_prof.history_window, "intraday_only");
        assert!(intra_prof.high_90d.is_none());
        assert!(intra_prof.range_90d_pct.is_none());
        assert!(intra_prof.trend_30d_slope_pct.is_none());
        assert!(intra_prof.old_history_note.to_lowercase().contains("awaiting"));

        // 3. Missing microstructure (`ts_ms == 0` / empty) -> excluded from averages, `None` fields, "awaiting" copy.
        let mut stale_micro = BTreeMap::new();
        stale_micro.insert("BTCUSDT".to_string(), LiveMicrostructureReading::default()); // ts_ms == 0!
        let inputs: Vec<SituationalCoinInput> = APPROVED_HALAL_SYMBOLS
            .iter()
            .map(|&s| SituationalCoinInput {
                symbol: s.to_string(),
                price: 100.0,
                chg_24h_pct: 5.0,
                is_held: false,
                held_qty: 0.0,
                cost_basis_usd: 0.0,
                avg_entry_price: 0.0,
                floor_price: 97.0,
                target_price: 105.0,
            })
            .collect();

        let rep_missing = compute_situational_decision_cycle(
            1,
            ts,
            true,
            false,
            false,
            false,
            21,
            10.0,
            &caps,
            5_000.0,
            5_000.0,
            &BTreeMap::new(),
            &BTreeMap::new(),
            &BTreeMap::new(),
            &BTreeMap::new(),
            &BTreeMap::new(),
            &stale_micro,
            &[],
            &inputs,
        );
        assert_eq!(rep_missing.full_market_check.microstructure_coins_reporting, 0);
        assert!(rep_missing.full_market_check.mean_taker_buy_pct.is_none());
        assert!(rep_missing.full_market_check.mean_spread_pct.is_none());
        assert!(rep_missing
            .full_market_summary
            .to_lowercase()
            .contains("awaiting live order-flow"));
        for c in &rep_missing.coin_decisions {
            assert_eq!(c.decision, "HOLD");
            assert!(c.taker_buy_pct.is_none());
            assert!(c.spread_pct.is_none());
            assert!(!c.market_flow_note.contains("50.0%"));
            assert!(!c.market_flow_note.contains("0.040%"));
            assert!(c.market_flow_note.to_lowercase().contains("awaiting"));
        }

        // 4 & 5. Populate full 90d bars, live micro, and strong forecasts -> verify:
        //    (a) With `forecasts` empty (`fc.is_none()`), NEVER BUYS even with +12% rally & $10k equity!
        //    (b) With `forecasts` strong (`score_bps = +22.0`), `equity_usd = 0.0` NEVER BUYS and says "awaiting"!
        let mut b1d = BTreeMap::new();
        let mut b15m = BTreeMap::new();
        let mut live_micro = BTreeMap::new();
        let mut strong_fc = BTreeMap::new();
        for &sym in &APPROVED_HALAL_SYMBOLS {
            let pair = format!("{sym}USDT");
            b1d.insert(
                pair.clone(),
                make_series(90, 100.0, 0.002, 86_400_000, ts - 91 * 86_400_000),
            );
            b15m.insert(
                pair.clone(),
                make_series(30, 115.0, 0.001, 900_000, ts - 31 * 900_000),
            );
            live_micro.insert(
                pair.clone(),
                LiveMicrostructureReading {
                    ts_ms: ts,
                    taker_buy_ratio: 0.66,
                    taker_buy_pct: 66.0,
                    order_flow_imbalance: 0.32,
                    trade_burst_z: 1.4,
                    trade_count: 900,
                    spread_pct: Some(0.02),
                },
            );
            strong_fc.insert(
                pair,
                SymbolForecastSnapshot {
                    ts_ms: ts,
                    close_price: 120.0,
                    final_net_bps: 28.0,
                    model_net_bps: 25.0,
                    memory_bps: 3.0,
                    sigma_bps: 16.0,
                    p_up_net: 0.72,
                    score_bps: 24.0,
                    vol_stress: 0.2,
                    spread_stress: 0.1,
                    bar_vol_bps: 12.0,
                    last_action: "abstain".to_string(),
                },
            );
        }

        // 5. No forecast -> strictly HOLD + "Awaiting Aras 15m model forecast"
        let rep_no_fc = compute_situational_decision_cycle(
            2,
            ts,
            true,
            false,
            false,
            false,
            21,
            10.0,
            &caps,
            10_000.0,
            10_000.0,
            &b1d,
            &BTreeMap::new(),
            &BTreeMap::new(),
            &b15m,
            &BTreeMap::new(),
            &live_micro,
            &[],
            &inputs,
        );
        assert_eq!(rep_no_fc.portfolio_decision, "HOLD");
        assert!(rep_no_fc.buy_symbols.is_empty());
        for c in &rep_no_fc.coin_decisions {
            assert_eq!(c.decision, "HOLD");
            assert_eq!(c.readiness_pct, 0);
            assert!(c.reason.to_lowercase().contains("awaiting"));
        }

        // 4. Zero wallet equity (`equity_usd = 0.0`) with strong forecast -> strictly HOLD + "awaiting synced Spot wallet balance"
        let rep_zero_eq = compute_situational_decision_cycle(
            3,
            ts,
            true,
            false,
            false,
            false,
            21,
            10.0,
            &caps,
            0.0,
            0.0,
            &b1d,
            &BTreeMap::new(),
            &BTreeMap::new(),
            &b15m,
            &strong_fc,
            &live_micro,
            &[],
            &inputs,
        );
        assert_eq!(rep_zero_eq.portfolio_decision, "HOLD");
        assert!(rep_zero_eq.buy_symbols.is_empty());
        assert!(rep_zero_eq
            .current_situation_summary
            .to_lowercase()
            .contains("awaiting synced spot wallet balance"));
        for c in &rep_zero_eq.coin_decisions {
            assert_eq!(c.decision, "HOLD");
            assert!(c.reason.to_lowercase().contains("awaiting synced spot wallet balance"));
        }
    }

    #[test]
    fn realistic_crypto_sigma_64_breaks_abstain_deadlock_buys_strong_sells_weak_holds_chop() {
        let ts = 1_798_720_000_000_u64;
        let caps = RiskEngine::default().compute(&RiskInputs::default(), 0.0, ts);

        let mut b1d = BTreeMap::new();
        let mut b4h = BTreeMap::new();
        let mut b15m = BTreeMap::new();
        let mut micro = BTreeMap::new();
        let mut forecasts = BTreeMap::new();
        let mut inputs = Vec::new();

        for &sym in &APPROVED_HALAL_SYMBOLS {
            let pair = format!("{sym}USDT");
            // Realistic multi-coin regime:
            // - ETH: realistic shrunk bullish setup (`sigma_bps = 64.0`, `pred_gross = +8.5 bps` -> `final_net = -1.5 bps`,
            //        where raw `score_bps = -17.5 bps` previously deadlocked, `p_up_net = 0.535`, 30d uptrend, 56% buyers) -> MUST BUY!
            // - SOL: held position with 30d breakdown (-9% trend), 41% buyer flow, bearish forecast (`final_net = -15.0 bps`) -> MUST SELL!
            // - All other 7 coins: realistic noisy chop (`sigma_bps = 64.0`, `pred_gross = +1.2 bps` -> `final_net = -8.8 bps`,
            //        `p_up_net = 0.495`, 50.2% buyers) -> MUST HOLD!
            let (drift_1d, chg_24h, tbr, final_net, p_up, is_held) = match sym {
                "ETH" => (0.0024, 2.4, 0.56, -1.5, 0.535, false),
                "SOL" => (-0.0038, -3.6, 0.41, -15.0, 0.43, true),
                _ => (0.0002, 0.15, 0.502, -8.8, 0.495, false),
            };
            let series_1d = make_series(90, 100.0, drift_1d, 86_400_000, ts - 91 * 86_400_000);
            let last_px = series_1d.last().map(|b| b.close).unwrap_or(100.0);
            // Put ETH comfortably inside 62% of its 90d range (not at 100% top) by adding an earlier spike 70d ago
            let mut adj_1d = series_1d;
            if sym == "ETH" {
                adj_1d[10].high = last_px * 1.12;
            }
            b1d.insert(pair.clone(), adj_1d);
            b4h.insert(
                pair.clone(),
                make_series(180, 100.0, drift_1d / 4.0, 14_400_000, ts - 181 * 14_400_000),
            );
            b15m.insert(
                pair.clone(),
                make_series(32, last_px * 0.99, drift_1d / 10.0, 900_000, ts - 33 * 900_000),
            );
            micro.insert(
                pair.clone(),
                LiveMicrostructureReading {
                    ts_ms: ts,
                    taker_buy_ratio: tbr,
                    taker_buy_pct: tbr * 100.0,
                    order_flow_imbalance: 2.0 * tbr - 1.0,
                    trade_burst_z: if sym == "ETH" { 1.1 } else { 0.1 },
                    trade_count: 1100,
                    spread_pct: Some(0.02),
                },
            );
            // Real Binance 45m `sigma_bps = 64.0`: note raw `score_bps = final_net - 0.25 * 64.0 = -17.5` on ETH!
            forecasts.insert(
                pair,
                SymbolForecastSnapshot {
                    ts_ms: ts,
                    close_price: last_px,
                    final_net_bps: final_net,
                    model_net_bps: final_net,
                    memory_bps: 0.0,
                    sigma_bps: 64.0,
                    p_up_net: p_up,
                    score_bps: final_net - 0.25 * 64.0,
                    vol_stress: 0.25,
                    spread_stress: 0.10,
                    bar_vol_bps: 37.0,
                    last_action: "abstain".to_string(),
                },
            );
            inputs.push(SituationalCoinInput {
                symbol: sym.to_string(),
                price: last_px,
                chg_24h_pct: chg_24h,
                is_held,
                held_qty: if is_held { 4.0 } else { 0.0 },
                cost_basis_usd: if is_held { last_px * 4.0 * 1.03 } else { 0.0 },
                avg_entry_price: if is_held { last_px * 1.03 } else { 0.0 },
                floor_price: last_px * 0.96,
                target_price: last_px * 1.05,
            });
        }

        let rep = compute_situational_decision_cycle(
            1,
            ts,
            true,
            false,
            false,
            false,
            21,
            10.0,
            &caps,
            5_000.0,
            5_500.0,
            &b1d,
            &b4h,
            &BTreeMap::new(),
            &b15m,
            &forecasts,
            &micro,
            &[],
            &inputs,
        );

        let eth = rep.coin_decisions.iter().find(|c| c.symbol == "ETH").expect("eth");
        let sol = rep.coin_decisions.iter().find(|c| c.symbol == "SOL").expect("sol");
        let btc = rep.coin_decisions.iter().find(|c| c.symbol == "BTC").expect("btc");

        assert_eq!(
            eth.decision, "BUY",
            "ETH with realistic sigma=64 shrunk bullish edge must break HOLD paralysis (got readiness={}%, reason={})",
            eth.readiness_pct, eth.reason
        );
        assert!(eth.readiness_pct >= 82);
        assert_eq!(sol.decision, "SELL", "SOL with 30d breakdown & seller flow must SELL");
        assert_eq!(btc.decision, "HOLD", "Choppy neutral BTC must HOLD cash");
        assert!(btc.readiness_pct < 82);
    }
}
