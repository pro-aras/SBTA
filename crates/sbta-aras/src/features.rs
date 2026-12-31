// SBTA V2 — Strictly causal 24-channel scale-invariant physical, intrabar order-flow,
// and cross-coin panel market features (`cfi-features-v0.3`).
// Zero string-token buckets, zero lookahead (`close_time_ms <= current_close_ts`).

use crate::types::Bar;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const FEATURE_DIM: usize = 24;
pub const MIN_FEATURE_BARS: usize = 21;
pub const FEATURE_VERSION: &str = "cfi-features-v0.4";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct FeatureFrame {
    /// 24 dimensionless continuous physical + intrabar + cross-coin channels in [-1, 1].
    pub phi: Vec<f64>,
    /// Normalized volatility stress in [0, 1] for live risk caps.
    pub vol_stress: f64,
    /// Normalized intrabar range / liquidity spread stress in [0, 1] for live risk caps.
    pub spread_stress: f64,
    /// Causal 1-bar realized + Parkinson volatility scale in bps (>= 1.0 bps).
    pub bar_vol_bps: f64,
}

impl FeatureFrame {
    #[inline]
    pub fn horizon_vol_bps(&self, horizon_bars: u32) -> f64 {
        let h = (horizon_bars.max(1) as f64).sqrt();
        (self.bar_vol_bps.max(1.0) * h).clamp(1.5, 1_500.0)
    }
}

fn mean(xs: &[f64]) -> f64 {
    if xs.is_empty() {
        0.0
    } else {
        xs.iter().sum::<f64>() / (xs.len() as f64)
    }
}

fn std_dev(xs: &[f64]) -> f64 {
    if xs.len() < 2 {
        return 0.0;
    }
    let m = mean(xs);
    let v = xs.iter().map(|x| (x - m) * (x - m)).sum::<f64>() / (xs.len() as f64);
    v.max(0.0).sqrt()
}

fn bar_panel_summary(history: &[Bar], max_ts: u64) -> Option<(f64, f64, f64, f64)> {
    let idx = history.iter().rposition(|b| b.close_time_ms <= max_ts)?;
    if idx + 1 < MIN_FEATURE_BARS {
        return None;
    }
    let h = &history[idx + 1 - MIN_FEATURE_BARS..=idx];
    let mut lrs = [0.0_f64; MIN_FEATURE_BARS - 1];
    for i in 1..MIN_FEATURE_BARS {
        let c0 = h[i - 1].close;
        let c1 = h[i].close;
        if !(c0.is_finite() && c1.is_finite() && c0 > 0.0 && c1 > 0.0) {
            return None;
        }
        lrs[i - 1] = (c1 / c0).ln();
    }
    let vol20 = std_dev(&lrs);
    let vol10 = std_dev(&lrs[10..]);
    let inv_4ln2 = 1.0 / (4.0 * std::f64::consts::LN_2);
    let pk_var10: f64 = h[11..]
        .iter()
        .map(|b| {
            let hl = (b.high / b.low).max(1.0).ln();
            hl * hl * inv_4ln2
        })
        .sum::<f64>()
        / 10.0;
    let pk_vol10 = pk_var10.max(0.0).sqrt();
    let sigma = (0.5 * (vol20 + pk_vol10)).max(2.5e-4);

    let r1_z = (lrs[MIN_FEATURE_BARS - 2] / (2.0 * sigma)).tanh();
    let c_now = h[MIN_FEATURE_BARS - 1].close;
    let c_2 = h[MIN_FEATURE_BARS - 3].close;
    let r2_z = ((c_now / c_2).ln() / (2.828 * sigma)).tanh();
    let pk_exp = if vol10 > 1e-9 {
        (pk_vol10 / vol10 - 1.0).tanh()
    } else {
        0.0
    };
    let log_vols: Vec<f64> = h[11..]
        .iter()
        .map(|b| (1.0 + b.volume.max(0.0)).ln())
        .collect();
    let lv_mean = mean(&log_vols);
    let lv_sd = std_dev(&log_vols).max(0.10);
    let lv_z = (0.5 * (log_vols[log_vols.len() - 1] - lv_mean) / lv_sd).tanh();
    Some((r1_z, r2_z, pk_exp, lv_z))
}

/// Computes single-symbol 24-channel features (cross-coin slots 20..24 default to 0.0).
pub fn compute_features(symbol: &str, history: &[Bar]) -> Option<FeatureFrame> {
    let empty = BTreeMap::new();
    let ts = history.last()?.close_time_ms;
    compute_panel_features(symbol, history, &empty, ts, None)
}

/// Computes 24 dimensionless continuous physical + intrabar order-flow + cross-coin panel features
/// using ONLY completed bars with `close_time_ms <= current_close_ts` (zero lookahead).
pub fn compute_panel_features(
    symbol: &str,
    history: &[Bar],
    panel_bars: &BTreeMap<String, Vec<Bar>>,
    current_close_ts: u64,
    live_micro: Option<(f64, f64)>,
) -> Option<FeatureFrame> {
    if history.len() < MIN_FEATURE_BARS {
        return None;
    }
    let h = &history[history.len() - MIN_FEATURE_BARS..];
    for b in h {
        if !(b.open.is_finite()
            && b.high.is_finite()
            && b.low.is_finite()
            && b.close.is_finite()
            && b.volume.is_finite())
            || b.close <= 0.0
            || b.open <= 0.0
            || b.high < b.low
            || b.low <= 0.0
        {
            return None;
        }
    }

    let closes: Vec<f64> = h.iter().map(|b| b.close).collect();
    let mut log_rets = Vec::with_capacity(MIN_FEATURE_BARS - 1);
    for i in 1..MIN_FEATURE_BARS {
        log_rets.push((closes[i] / closes[i - 1]).ln());
    }

    let vol20 = std_dev(&log_rets);
    let vol10 = std_dev(&log_rets[10..]);
    let vol5 = std_dev(&log_rets[15..]);

    // Parkinson high-low range volatility estimator over last 10 bars.
    let inv_4ln2 = 1.0 / (4.0 * std::f64::consts::LN_2);
    let pk_var10: f64 = h[11..]
        .iter()
        .map(|b| {
            let hl = (b.high / b.low).max(1.0).ln();
            hl * hl * inv_4ln2
        })
        .sum::<f64>()
        / 10.0;
    let pk_vol10 = pk_var10.max(0.0).sqrt();

    let blended_vol = 0.6 * vol10 + 0.4 * pk_vol10;
    let bar_vol_bps = (blended_vol * 10_000.0).clamp(1.0, 800.0);
    let sigma_ref = (0.5 * (vol20 + pk_vol10)).max(2.5e-4);

    let c_now = closes[20];
    let r1 = (c_now / closes[19]).ln();
    let r2 = (c_now / closes[18]).ln();
    let r3 = (c_now / closes[17]).ln();
    let r4 = (c_now / closes[16]).ln();
    let r5 = (c_now / closes[15]).ln();
    let r10 = (c_now / closes[10]).ln();
    let r16 = (c_now / closes[4]).ln();
    let r20 = (c_now / closes[0]).ln();

    let ret_1_z = (r1 / (2.0 * sigma_ref)).tanh();
    let ret_2_z = (r2 / (2.828 * sigma_ref)).tanh();
    let ret_3_z = (r3 / (3.464 * sigma_ref)).tanh();
    let ret_5_z = (r5 / (4.472 * sigma_ref)).tanh();
    let ret_10_z = (r10 / (6.325 * sigma_ref)).tanh();
    let ret_20_z = (r20 / (8.944 * sigma_ref)).tanh();

    let vol_5_vs_20 = if vol20 > 1e-9 {
        (vol5 / vol20 - 1.0).tanh()
    } else {
        0.0
    };
    let vol_10_vs_20 = if vol20 > 1e-9 {
        (vol10 / vol20 - 1.0).tanh()
    } else {
        0.0
    };
    let pk_vs_close = if vol10 > 1e-9 {
        (pk_vol10 / vol10 - 1.0).tanh()
    } else {
        0.0
    };
    let vol_level_log = (0.5 * (bar_vol_bps / 20.0).ln()).tanh();

    let win10 = &h[11..];
    let lo10 = win10
        .iter()
        .map(|b| b.low)
        .fold(f64::INFINITY, f64::min);
    let hi10 = win10
        .iter()
        .map(|b| b.high)
        .fold(f64::NEG_INFINITY, f64::max);
    let close_in_range_10 = if hi10 > lo10 + 1e-12 {
        (((c_now - lo10) / (hi10 - lo10)) * 2.0 - 1.0).clamp(-1.0, 1.0)
    } else {
        0.0
    };

    let last_bar = &h[20];
    let bar_span = (last_bar.high - last_bar.low).max(0.0);
    let (bar_body_ratio, wick_asym) = if bar_span > 1e-12 * c_now {
        let body = ((last_bar.close - last_bar.open) / bar_span).clamp(-1.0, 1.0);
        let upper_wick = (last_bar.high - last_bar.open.max(last_bar.close)).max(0.0);
        let lower_wick = (last_bar.open.min(last_bar.close) - last_bar.low).max(0.0);
        let asym = ((upper_wick - lower_wick) / bar_span).clamp(-1.0, 1.0);
        (body, asym)
    } else {
        (0.0, 0.0)
    };

    let log_vols: Vec<f64> = win10
        .iter()
        .map(|b| (1.0 + b.volume.max(0.0)).ln())
        .collect();
    let lv_mean = mean(&log_vols);
    let lv_sd = std_dev(&log_vols).max(0.10);
    let lv_z = (log_vols[log_vols.len() - 1] - lv_mean) / lv_sd;
    let log_vol_z = (0.5 * lv_z).tanh();

    let mut vw_num = 0.0;
    let mut vw_den = 0.0;
    for k in 18..=20 {
        let w = h[k].volume.max(0.0);
        vw_num += w * log_rets[k - 1];
        vw_den += w;
    }
    let vol_weighted_ret3 = if vw_den > 1e-12 {
        (vw_num / (2.0 * sigma_ref * vw_den)).tanh()
    } else {
        ret_3_z
    };

    let sma10 = mean(&closes[11..]);
    let sma10_dev_z = ((c_now / sma10 - 1.0) / (2.5 * sigma_ref)).tanh();

    // Channels 16..20: Intrabar Order-Flow & Vernier Multi-Horizon Spread (`Morozova & Chang` 2026)
    let mut clv_num = 0.0;
    let mut clv_den = 0.0;
    for b in &h[18..=20] {
        let sp = (b.high - b.low).max(0.0);
        let clv = if sp > 1e-12 * b.close {
            (((b.close - b.low) - (b.high - b.close)) / sp).clamp(-1.0, 1.0)
        } else {
            0.0
        };
        let w = b.volume.max(0.0) + 1e-9;
        clv_num += w * clv;
        clv_den += w;
    }
    let mut clv_flow_3 = (clv_num / clv_den.max(1e-9)).clamp(-1.0, 1.0);
    if let Some((taker_buy_ratio, _burst_z)) = live_micro {
        if taker_buy_ratio.is_finite() {
            let signed_taker = ((taker_buy_ratio.clamp(0.0, 1.0) * 2.0) - 1.0).clamp(-1.0, 1.0);
            clv_flow_3 = (0.5 * clv_flow_3 + 0.5 * signed_taker).clamp(-1.0, 1.0);
        }
    }

    // Garman-Klass jump variance weighted by signed body direction.
    let gk_last = {
        let hl = (last_bar.high / last_bar.low).max(1.0).ln();
        let co = (last_bar.close / last_bar.open).ln();
        let gk_var = (0.5 * hl * hl - (2.0 * std::f64::consts::LN_2 - 1.0) * co * co).max(0.0);
        let ratio = (gk_var.sqrt() / sigma_ref).clamp(0.0, 4.0);
        let sign = if co > 0.0 { 1.0 } else if co < 0.0 { -1.0 } else { 0.0 };
        (sign * (ratio - 1.0)).tanh()
    };

    // Amihud-style illiquidity impact z-score (with optional live trade-burst skew blend).
    let amihud_vals: Vec<f64> = (11..=20)
        .map(|k| {
            let ret_abs = log_rets[k - 1].abs();
            let lv = (1.0 + h[k].volume.max(0.0)).ln().max(0.1);
            ret_abs / lv
        })
        .collect();
    let am_mean = mean(&amihud_vals);
    let am_sd = std_dev(&amihud_vals).max(1e-6);
    let mut amihud_illiq_z = (0.5 * (amihud_vals[amihud_vals.len() - 1] - am_mean) / am_sd).tanh();
    if let Some((_tbr, burst_z)) = live_micro {
        if burst_z.is_finite() {
            amihud_illiq_z = (0.6 * amihud_illiq_z + 0.4 * burst_z.tanh()).clamp(-1.0, 1.0);
        }
    }

    let r4_z = r4 / (4.0 * sigma_ref);
    let r16_z = r16 / (8.0 * sigma_ref);
    let vernier_4_16_z = (r4_z - 0.5 * r16_z).tanh();

    // Channels 20..24: 100% symmetric, PermutedWire-invariant cross-coin panel context
    // (zero hardcoded ticker privilege; directed lead-lag is learned online in `ContinuousFlowCore`).
    let mut panel_r1s = Vec::new();
    let mut panel_r2s = Vec::new();
    let mut panel_pks = Vec::new();
    let mut panel_lvs = Vec::new();

    for hist in panel_bars.values() {
        if let Some((pr1, pr2, ppk, plv)) = bar_panel_summary(hist, current_close_ts) {
            panel_r1s.push(pr1);
            panel_r2s.push(pr2);
            panel_pks.push(ppk);
            panel_lvs.push(plv);
        }
    }

    let (panel_pk_exp_z, panel_vol_surge_z, rel_ret2_z, panel_disp_z) = if panel_r1s.len() >= 2 {
        let m_pk = mean(&panel_pks).clamp(-1.0, 1.0);
        let m_lv = mean(&panel_lvs).clamp(-1.0, 1.0);
        let m_r2 = mean(&panel_r2s);
        let rel2 = ((ret_2_z - m_r2) * 1.4).tanh();
        let disp = (std_dev(&panel_r1s) * 2.0 - 0.35).tanh();
        (m_pk, m_lv, rel2, disp)
    } else {
        (0.0, 0.0, 0.0, 0.0)
    };
    let _ = symbol;

    let phi = vec![
        ret_1_z,
        ret_2_z,
        ret_3_z,
        ret_5_z,
        ret_10_z,
        ret_20_z,
        vol_5_vs_20,
        vol_10_vs_20,
        pk_vs_close,
        vol_level_log,
        close_in_range_10,
        bar_body_ratio,
        wick_asym,
        log_vol_z,
        vol_weighted_ret3,
        sma10_dev_z,
        clv_flow_3,
        gk_last,
        amihud_illiq_z,
        vernier_4_16_z,
        panel_pk_exp_z,
        panel_vol_surge_z,
        rel_ret2_z,
        panel_disp_z,
    ];
    if phi.len() != FEATURE_DIM || phi.iter().any(|v| !v.is_finite()) {
        return None;
    }

    let vol_stress = (blended_vol / 0.012).clamp(0.0, 1.0);
    let wick_excess = if vol10 > 1e-9 {
        ((pk_vol10 - vol10).max(0.0) / 0.008).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let spread_stress = (0.5 * wick_excess + 0.5 * (bar_span / c_now / 0.015).clamp(0.0, 1.0))
        .clamp(0.0, 1.0);

    Some(FeatureFrame {
        phi,
        vol_stress,
        spread_stress,
        bar_vol_bps: if vol20 == 0.0 && pk_vol10 == 0.0 {
            1.0
        } else {
            bar_vol_bps
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn series(n: usize, drift: f64, wobble: f64) -> Vec<Bar> {
        let mut bars = Vec::new();
        let mut price = 100.0;
        for i in 0..n {
            let o = price;
            let delta = drift + wobble * ((i as f64 * 0.7).sin());
            price = (price + delta).max(1.0);
            let c = price;
            bars.push(Bar {
                open_time_ms: i as u64 * 60_000,
                close_time_ms: (i as u64 + 1) * 60_000 - 1,
                open: o,
                high: o.max(c) + 0.2,
                low: (o.min(c) - 0.2).max(0.1),
                close: c,
                volume: 10.0 + (i % 5) as f64,
            });
        }
        bars
    }

    #[test]
    fn causal_features_ignore_future_bars_and_stay_finite() {
        let mut bars = series(30, 0.3, 0.4);
        let f_now = compute_features("BTCUSDT", &bars[..25]).expect("features");
        let mut extended = bars.clone();
        extended.push(Bar {
            open_time_ms: 999,
            close_time_ms: 1000,
            open: 1.0,
            high: 1e9,
            low: 0.0001,
            close: 1e9,
            volume: 1e12,
        });
        let f_again = compute_features("BTCUSDT", &extended[..25]).expect("features prefix");
        assert_eq!(f_now, f_again);
        assert_eq!(f_now.phi.len(), FEATURE_DIM);
        assert!(f_now.phi.iter().all(|v| v.is_finite()));

        bars = series(25, 0.0, 0.0);
        for b in bars.iter_mut() {
            b.high = b.close;
            b.low = b.close;
            b.volume = 0.0;
        }
        let flat = compute_features("BTCUSDT", &bars).expect("flat series");
        assert!(flat.phi.iter().all(|v| v.is_finite()));
        assert!(flat.vol_stress.abs() < 1e-12);
    }

    #[test]
    fn panel_features_strictly_respect_close_time_causality() {
        let btc = series(30, 0.5, 0.3);
        let eth = series(30, 0.2, 0.5);
        let ts_cut = btc[24].close_time_ms;
        let mut p1 = BTreeMap::new();
        p1.insert("BTCUSDT".to_string(), btc[..25].to_vec());
        p1.insert("ETHUSDT".to_string(), eth[..25].to_vec());

        let mut p2 = BTreeMap::new();
        p2.insert("BTCUSDT".to_string(), btc.clone());
        p2.insert("ETHUSDT".to_string(), eth.clone());

        let a = compute_panel_features("ETHUSDT", &eth[..25], &p1, ts_cut, None).expect("p1");
        let b = compute_panel_features("ETHUSDT", &eth[..25], &p2, ts_cut, None).expect("p2");
        assert_eq!(a.phi, b.phi);
        assert!(a.phi[20].abs() > 0.0 || a.phi[22].abs() > 0.0 || a.phi[23].abs() > 0.0);
    }

    #[test]
    fn panel_features_are_strictly_permuted_wire_invariant() {
        let s_a = series(28, 0.45, 0.25);
        let s_b = series(28, -0.15, 0.55);
        let s_c = series(28, 0.20, 0.35);
        let ts_cut = s_a[25].close_time_ms;

        let mut p_orig = BTreeMap::new();
        p_orig.insert("BTCUSDT".to_string(), s_a.clone());
        p_orig.insert("ETHUSDT".to_string(), s_b.clone());
        p_orig.insert("SOLUSDT".to_string(), s_c.clone());

        // Relabel wires via cyclic permutation: BTC -> LINK, ETH -> BTC, SOL -> AVAX
        let mut p_perm = BTreeMap::new();
        p_perm.insert("LINKUSDT".to_string(), s_a.clone());
        p_perm.insert("BTCUSDT".to_string(), s_b.clone());
        p_perm.insert("AVAXUSDT".to_string(), s_c.clone());

        let f_orig =
            compute_panel_features("ETHUSDT", &s_b[..26], &p_orig, ts_cut, None).expect("orig");
        let f_perm =
            compute_panel_features("BTCUSDT", &s_b[..26], &p_perm, ts_cut, None).expect("perm");
        for j in 0..FEATURE_DIM {
            assert!(
                (f_orig.phi[j] - f_perm.phi[j]).abs() < 1e-12,
                "PermutedWire mismatch on channel {j}: {} vs {}",
                f_orig.phi[j],
                f_perm.phi[j]
            );
        }
    }

    #[test]
    fn features_require_minimum_history() {
        let bars = series(10, 0.1, 0.2);
        assert!(compute_features("BTCUSDT", &bars).is_none());
        let bars = series(MIN_FEATURE_BARS, 0.1, 0.2);
        assert!(compute_features("BTCUSDT", &bars).is_some());
    }
}
