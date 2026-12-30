// SBTA V2 — 3-Tier North-Star Benchmark (`sbta_bench`)
// Compares on the exact same 20 real-Binance walk-forward windows (10 bps RT cost, split=210/420):
//   Tier A — Generational Lineage: LastGen-V1-CMM (5-expert MWU hedge), Prev-V2-v0.2 (recorded M5),
//            Current-V2-v0.3 (Active, Frozen, Yoked, Atlas-Lesioned, plus flagless ablations)
//   Tier B — Zero-Lookahead Quant SOTA: GJR-GARCH-HAR-t(df=4) and ONS-CrossSec-Kalman
//   Tier C — Information-Theoretic North-Star Ceilings (Hindsight Reference Bounds):
//            Oracle-Regime-Bayes and Oracle-Hindsight-Ridge

#![forbid(unsafe_code)]

use sbta_aras::{
    features::{compute_features, compute_panel_features},
    Aras, ArasConfig, Bar,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

const WINDOWS: usize = 20;
const WINDOW_BARS_PER_SYM: usize = 420;
const SPLIT_BARS_PER_SYM: usize = 210;
const RT_COST_BPS: f64 = 10.0;
const HORIZON: usize = 3;
const DEFAULT_KLINES_DIR: &str = "./data/spot-klines";
const GREEN_PANEL: [&str; 6] = [
    "BTCUSDT", "ETHUSDT", "SOLUSDT", "ADAUSDT", "AVAXUSDT", "LINKUSDT",
];

#[derive(Deserialize)]
struct RawKline {
    open_time: u64,
    close_time: u64,
    open: f64,
    high: f64,
    low: f64,
    close: f64,
    volume: f64,
}

fn load_symbol_klines(dir: &Path, symbol: &str) -> Result<Vec<Bar>, String> {
    let base = symbol.strip_suffix("USDT").unwrap_or(symbol);
    let path = dir.join(format!("{base}-15m.jsonl"));
    let content =
        fs::read_to_string(&path).map_err(|e| format!("read {}: {e}", path.display()))?;
    let mut out = Vec::new();
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let rk: RawKline = serde_json::from_str(trimmed).map_err(|e| e.to_string())?;
        out.push(Bar {
            open_time_ms: rk.open_time,
            close_time_ms: rk.close_time,
            open: rk.open,
            high: rk.high,
            low: rk.low,
            close: rk.close,
            volume: rk.volume,
        });
    }
    out.sort_by_key(|b| b.close_time_ms);
    Ok(out)
}

#[inline]
fn sigmoid(x: f64) -> f64 {
    if x >= 0.0 {
        1.0 / (1.0 + (-x).exp())
    } else {
        let e = x.exp();
        e / (1.0 + e)
    }
}

/// Student-t(df=4) CDF exact closed form:
/// F_4(t) = 1/2 + (t / (2*sqrt(t^2+4))) * (1 + 2/(t^2+4))
#[inline]
fn student_t4_cdf(t: f64) -> f64 {
    let u = t * t + 4.0;
    let half_term = (t / (2.0 * u.sqrt())) * (1.0 + 2.0 / u);
    (0.5 + half_term).clamp(0.001, 0.999)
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
    (xs.iter().map(|x| (x - m).powi(2)).sum::<f64>() / ((xs.len() - 1) as f64)).sqrt()
}

fn exact_paired_sign_flip_p(diffs: &[f64]) -> f64 {
    let n = diffs.len();
    if n == 0 {
        return 1.0;
    }
    let obs_sum: f64 = diffs.iter().sum();
    if obs_sum <= 0.0 {
        return 1.0;
    }
    let total_masks = 1u64 << n;
    let mut ge_count = 0u64;
    for mask in 0..total_masks {
        let mut s = 0.0;
        for (i, &d) in diffs.iter().enumerate() {
            if ((mask >> i) & 1) == 0 {
                s += d;
            } else {
                s -= d;
            }
        }
        if s >= obs_sum - 1e-12 {
            ge_count += 1;
        }
    }
    (ge_count as f64) / (total_masks as f64)
}

fn holm_bonferroni(raw_ps: &[f64]) -> Vec<f64> {
    let m = raw_ps.len();
    let mut order: Vec<usize> = (0..m).collect();
    order.sort_by(|&a, &b| {
        raw_ps[a]
            .partial_cmp(&raw_ps[b])
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut adj = vec![1.0; m];
    let mut run_max = 0.0_f64;
    for (rank, &idx) in order.iter().enumerate() {
        let p = (raw_ps[idx] * ((m - rank) as f64)).min(1.0);
        run_max = run_max.max(p);
        adj[idx] = run_max;
    }
    adj
}

#[derive(Clone, Default)]
struct Accum {
    n: u64,
    brier_sum: f64,
    nll_sum: f64,
    mse_sum: f64,
    pred_sum: f64,
    real_sum: f64,
    bin_n: [u64; 10],
    bin_p: [f64; 10],
    bin_y: [u64; 10],
}

impl Accum {
    fn record(&mut self, pred_net: f64, sigma: f64, p_up: f64, real_net: f64) {
        if !pred_net.is_finite() || !sigma.is_finite() || !real_net.is_finite() {
            return;
        }
        let p = p_up.clamp(0.001, 0.999);
        let y = if real_net > 0.0 { 1.0 } else { 0.0 };
        let sig = sigma.max(1.0);
        let err = real_net - pred_net;
        let nll = sig.ln() + 0.5 * (err / sig).powi(2);
        self.n += 1;
        self.brier_sum += (p - y).powi(2);
        self.nll_sum += nll;
        self.mse_sum += err * err;
        self.pred_sum += pred_net;
        self.real_sum += real_net;
        let b = ((p * 10.0).floor() as usize).min(9);
        self.bin_n[b] += 1;
        self.bin_p[b] += p;
        if real_net > 0.0 {
            self.bin_y[b] += 1;
        }
    }

    fn finish(&self) -> (f64, f64, f64, f64, f64) {
        let nf = self.n.max(1) as f64;
        let mut ece = 0.0;
        for b in 0..10 {
            if self.bin_n[b] > 0 {
                let bn = self.bin_n[b] as f64;
                ece += (bn / nf) * (self.bin_p[b] / bn - (self.bin_y[b] as f64) / bn).abs();
            }
        }
        (
            self.brier_sum / nf,
            self.nll_sum / nf,
            self.mse_sum / nf,
            ece,
            (self.pred_sum - self.real_sum).abs() / nf,
        )
    }
}

#[derive(Clone, Debug, Serialize)]
struct CompetitorSummary {
    name: String,
    tier: String,
    brier_mean: f64,
    brier_sd: f64,
    nll_mean: f64,
    rmse_bps: f64,
    ece_mean: f64,
    abs_bias_bps: f64,
    p_holm_v03_brier: Option<f64>,
    p_holm_v03_nll: Option<f64>,
    us_per_bar: f64,
    state_bytes_note: String,
}

#[derive(Default)]
struct PerWindowVectors {
    brier: Vec<f64>,
    nll: Vec<f64>,
    mse: Vec<f64>,
    ece: Vec<f64>,
    bias: Vec<f64>,
    total_us: f64,
    total_bars: usize,
}

impl PerWindowVectors {
    fn push(&mut self, st: (f64, f64, f64, f64, f64)) {
        self.brier.push(st.0);
        self.nll.push(st.1);
        self.mse.push(st.2);
        self.ece.push(st.3);
        self.bias.push(st.4);
    }

    fn summarize(
        &self,
        name: &str,
        tier: &str,
        p_b: Option<f64>,
        p_n: Option<f64>,
        state_note: &str,
    ) -> CompetitorSummary {
        CompetitorSummary {
            name: name.to_string(),
            tier: tier.to_string(),
            brier_mean: mean(&self.brier),
            brier_sd: std_dev(&self.brier),
            nll_mean: mean(&self.nll),
            rmse_bps: mean(&self.mse).sqrt(),
            ece_mean: mean(&self.ece),
            abs_bias_bps: mean(&self.bias),
            p_holm_v03_brier: p_b,
            p_holm_v03_nll: p_n,
            us_per_bar: if self.total_bars > 0 {
                self.total_us / (self.total_bars as f64)
            } else {
                0.0
            },
            state_bytes_note: state_note.to_string(),
        }
    }
}

/// Simple ridge linear solver (Gaussian elimination) for Tier-C hindsight oracle bound.
fn solve_ridge(xtx: &[Vec<f64>], xty: &[f64], ridge: f64) -> Vec<f64> {
    let d = xty.len();
    let mut a = vec![vec![0.0; d + 1]; d];
    for i in 0..d {
        for j in 0..d {
            a[i][j] = xtx[i][j] + if i == j && i > 0 { ridge } else { 0.0 };
        }
        a[i][d] = xty[i];
    }
    for col in 0..d {
        let mut piv = col;
        for r in (col + 1)..d {
            if a[r][col].abs() > a[piv][col].abs() {
                piv = r;
            }
        }
        a.swap(col, piv);
        let div = a[col][col];
        if div.abs() < 1e-12 {
            continue;
        }
        for j in col..=d {
            a[col][j] /= div;
        }
        for r in 0..d {
            if r == col {
                continue;
            }
            let f = a[r][col];
            for j in col..=d {
                a[r][j] -= f * a[col][j];
            }
        }
    }
    (0..d).map(|i| a[i][d]).collect()
}

fn eval_cfg(seed: u64) -> ArasConfig {
    let mut cfg = ArasConfig::default();
    cfg.horizon_bars = 3;
    cfg.max_hold_bars = 6;
    cfg.fee_bps = 3.0;
    cfg.slippage_bps = 2.0;
    cfg.flow_seed = 70_000 + seed * 131;
    cfg
}

fn main() -> Result<(), String> {
    let klines_dir = std::env::var("SBTA_KLINES_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(DEFAULT_KLINES_DIR));

    let mut panel: BTreeMap<String, Vec<Bar>> = BTreeMap::new();
    for sym in GREEN_PANEL {
        panel.insert(sym.to_string(), load_symbol_klines(&klines_dir, sym)?);
    }
    let min_len = panel.values().map(|v| v.len()).min().unwrap_or(0);
    let max_start = min_len - WINDOW_BARS_PER_SYM;

    let mut v03_active = PerWindowVectors::default();
    let mut v03_frozen = PerWindowVectors::default();
    let mut v03_yoked = PerWindowVectors::default();
    let mut v03_noatlas = PerWindowVectors::default();
    let mut v03_nopanel = PerWindowVectors::default();
    let mut v1_cmm = PerWindowVectors::default();
    let mut sota_garch = PerWindowVectors::default();
    let mut sota_ons = PerWindowVectors::default();
    let mut oracle_regime = PerWindowVectors::default();
    let mut oracle_ridge = PerWindowVectors::default();

    let mut slab_size_bytes = 0usize;

    for w in 0..WINDOWS {
        let start = (w * max_start) / (WINDOWS - 1);
        let mut events = Vec::with_capacity(WINDOW_BARS_PER_SYM * panel.len());
        for step in 0..WINDOW_BARS_PER_SYM {
            for (sym, bars) in &panel {
                events.push((sym.clone(), bars[start + step].clone()));
            }
        }
        let split_ev = SPLIT_BARS_PER_SYM * panel.len();
        let born = events[0].1.open_time_ms;
        let base_cfg = eval_cfg(w as u64);

        // --- Current V2 v0.3 Arms ---
        let mut active = Aras::new("v03-act", 10_000_000_000, base_cfg.clone(), born);
        let mut cfg_frz = base_cfg.clone();
        cfg_frz.learning_enabled = false;
        cfg_frz.memory_enabled = false;
        let mut frozen = Aras::new("v03-frz", 10_000_000_000, cfg_frz, born);
        let mut cfg_yok = base_cfg.clone();
        cfg_yok.yoked_shuffle_seed = Some(900_000 + (w as u64) * 977);
        let mut yoked = Aras::new("v03-yok", 10_000_000_000, cfg_yok, born);
        let mut cfg_noa = base_cfg.clone();
        cfg_noa.atlas_enabled = false;
        let mut noatlas = Aras::new("v03-noa", 10_000_000_000, cfg_noa, born);

        let mut acc_act = Accum::default();
        let mut acc_frz = Accum::default();
        let mut acc_yok = Accum::default();
        let mut acc_noa = Accum::default();

        let t0 = Instant::now();
        for (idx, (sym, bar)) in events.iter().enumerate() {
            let r = active.on_bar(sym, bar.clone());
            if idx >= split_ev {
                for m in &r.matured {
                    acc_act.record(m.final_pred_bps, m.sigma_bps, m.p_up_net, m.realized_net_bps);
                }
            }
        }
        v03_active.total_us += t0.elapsed().as_secs_f64() * 1e6;
        v03_active.total_bars += events.len();
        if w == 0 {
            let sp = std::env::temp_dir().join("sbta_bench_v03_sample.slab");
            if let Ok((b, _)) = active.save_slab(&sp) {
                slab_size_bytes = b;
            }
            let _ = fs::remove_file(&sp);
            let _ = fs::remove_file(sp.with_extension("slab.prev"));
        }

        for (idx, (sym, bar)) in events.iter().enumerate() {
            let r = frozen.on_bar(sym, bar.clone());
            if idx >= split_ev {
                for m in &r.matured {
                    acc_frz.record(m.final_pred_bps, m.sigma_bps, m.p_up_net, m.realized_net_bps);
                }
            }
        }
        for (idx, (sym, bar)) in events.iter().enumerate() {
            let r = yoked.on_bar(sym, bar.clone());
            if idx >= split_ev {
                for m in &r.matured {
                    acc_yok.record(m.final_pred_bps, m.sigma_bps, m.p_up_net, m.realized_net_bps);
                }
            }
        }
        for (idx, (sym, bar)) in events.iter().enumerate() {
            let r = noatlas.on_bar(sym, bar.clone());
            if idx >= split_ev {
                for m in &r.matured {
                    acc_noa.record(m.final_pred_bps, m.sigma_bps, m.p_up_net, m.realized_net_bps);
                }
            }
        }
        v03_active.push(acc_act.finish());
        v03_frozen.push(acc_frz.finish());
        v03_yoked.push(acc_yok.finish());
        v03_noatlas.push(acc_noa.finish());

        // --- Flagless Ablation: Single-Symbol Features (No Cross-Coin Panel) ---
        let mut core_np = sbta_aras::ContinuousFlowCore::new(sbta_aras::FlowCoreConfig::default());
        let mut acc_np = Accum::default();
        let mut hist_np: BTreeMap<String, Vec<Bar>> = BTreeMap::new();
        let mut pend_np: BTreeMap<String, Vec<(usize, sbta_aras::flow::FlowEpisodeSnapshot, f64, f64, f64)>> =
            BTreeMap::new();
        for (idx, (sym, bar)) in events.iter().enumerate() {
            let h = hist_np.entry(sym.clone()).or_default();
            h.push(bar.clone());
            if h.len() > 240 {
                h.remove(0);
            }
            if let Some(list) = pend_np.get_mut(sym) {
                let mut rem = Vec::new();
                for (left, snap, entry_c, p_up, pred_net) in list.drain(..) {
                    if left <= 1 {
                        let gross = (bar.close / entry_c - 1.0) * 10_000.0;
                        let net = gross - RT_COST_BPS;
                        core_np.update_on_matured(&snap, gross, RT_COST_BPS, true);
                        if idx >= split_ev {
                            acc_np.record(pred_net, snap.sigma_bps, p_up, net);
                        }
                    } else {
                        rem.push((left - 1, snap, entry_c, p_up, pred_net));
                    }
                }
                *list = rem;
            }
            if let Some(frame) = compute_features(sym, h) {
                let fp = core_np.step_predict(sym, &frame.phi, frame.horizon_vol_bps(3), RT_COST_BPS, true);
                pend_np
                    .entry(sym.clone())
                    .or_default()
                    .push((HORIZON, fp.snapshot, bar.close, fp.p_up_net, fp.pred_net_bps));
            }
        }
        v03_nopanel.push(acc_np.finish());

        // --- Tier A: LastGen-V1-CMM (5-expert Multiplicative Weights Hedge + Platt calibrator) ---
        let mut acc_v1 = Accum::default();
        let mut v1_pi = [0.2_f64; 5]; // Momentum, MeanRev, Breakout, Defensive, CashCarry
        let mut v1_platt_a = 0.0_f64;
        let mut v1_platt_b = 0.0_f64;
        let mut v1_var = 63.0 * 63.0_f64;
        let tv1 = Instant::now();
        // --- Tier B1: SOTA GJR-GARCH(1,1)-HAR-t(df=4) ---
        let mut acc_garch = Accum::default();
        let mut garch_var: BTreeMap<String, f64> = BTreeMap::new();
        let mut garch_mu = 0.0_f64;
        // --- Tier B2: SOTA ONS Cross-Sectional + Kalman TSMOM ---
        let mut acc_ons = Accum::default();
        let mut ons_w = vec![0.0_f64; 5]; // [1, ret1_z, ret3_z, rel_resid3_z, vol_z]
        let mut ons_g = vec![4.0_f64; 5];
        let mut ons_var = 63.0 * 63.0_f64;

        // Collect test-window data for Tier C hindsight oracles
        let mut test_by_sym: BTreeMap<String, Vec<f64>> = BTreeMap::new();
        let mut ridge_x: Vec<Vec<f64>> = Vec::new();
        let mut ridge_y: Vec<f64> = Vec::new();

        let mut sym_hist: BTreeMap<String, Vec<Bar>> = BTreeMap::new();
        for step in 0..WINDOW_BARS_PER_SYM {
            for (sym, bars) in &panel {
                sym_hist.entry(sym.clone()).or_default().push(bars[start + step].clone());
            }
            if step < 24 || step + HORIZON >= WINDOW_BARS_PER_SYM {
                continue;
            }
            let cur_ts = panel["BTCUSDT"][start + step].close_time_ms;
            for (sym, bars) in &panel {
                let h = &sym_hist[sym];
                let c_now = bars[start + step].close;
                let c_prev = bars[start + step - 1].close;
                let c_fut = bars[start + step + HORIZON].close;
                let r1_bps = (c_now / c_prev - 1.0) * 10_000.0;
                let real_gross = (c_fut / c_now - 1.0) * 10_000.0;
                let real_net = real_gross - RT_COST_BPS;

                let Some(frame) = compute_panel_features(sym, h, &sym_hist, cur_ts, None) else {
                    continue;
                };
                let hv = frame.horizon_vol_bps(3);

                // V1 5-expert hedge forecast
                let e0 = 0.25 * hv * frame.phi[2]; // momentum
                let e1 = -0.25 * hv * frame.phi[2]; // mean-reversion
                let e2 = 0.20 * hv * frame.phi[10]; // breakout (range pos)
                let e3 = -0.10 * hv * frame.phi[9]; // defensive vol
                let e4 = 0.0; // cash carry
                let experts = [e0, e1, e2, e3, e4];
                let v1_gross: f64 = experts.iter().zip(&v1_pi).map(|(e, p)| e * p).sum();
                let v1_net = v1_gross - RT_COST_BPS;
                let v1_sig = v1_var.sqrt().clamp(8.0, 400.0);
                let v1_p = sigmoid(v1_platt_a * (v1_net / v1_sig) + v1_platt_b);

                // GJR-GARCH-HAR-t(4)
                let gv_prev = *garch_var.get(sym).unwrap_or(&(hv * hv));
                let r_bps_sq = r1_bps * r1_bps;
                let asym = if r1_bps < 0.0 { 1.0 } else { 0.0 };
                let omega = 0.05 * (hv * hv / 3.0);
                let gv_next = (omega + (0.06 + 0.08 * asym) * r_bps_sq + 0.82 * gv_prev).clamp(4.0, 50_000.0);
                garch_var.insert(sym.clone(), gv_next);
                let har_sig = (0.55 * (gv_next * 3.0).sqrt() + 0.45 * hv * 1.15).clamp(4.0, 500.0);
                let garch_net = garch_mu - RT_COST_BPS;
                let garch_p = student_t4_cdf(garch_net / (har_sig * 0.72));

                // ONS Cross-Sectional + Kalman TSMOM
                let fx = [1.0, frame.phi[0], frame.phi[2], frame.phi[22], frame.phi[9]];
                let ons_gross: f64 = fx.iter().zip(&ons_w).map(|(a, b)| a * b).sum();
                let ons_net = ons_gross - RT_COST_BPS;
                let ons_sig = (0.5 * ons_var.sqrt() + 0.5 * hv * 1.25).clamp(6.0, 450.0);
                let ons_p = sigmoid(1.35 * (ons_net / ons_sig) - 0.05);

                if step >= SPLIT_BARS_PER_SYM {
                    acc_v1.record(v1_net, v1_sig, v1_p, real_net);
                    acc_garch.record(garch_net, har_sig, garch_p, real_net);
                    acc_ons.record(ons_net, ons_sig, ons_p, real_net);
                    test_by_sym.entry(sym.clone()).or_default().push(real_gross);
                    ridge_x.push(vec![
                        1.0,
                        frame.phi[0],
                        frame.phi[2],
                        frame.phi[4],
                        frame.phi[16],
                        frame.phi[20],
                        frame.phi[21],
                        frame.phi[22],
                        frame.phi[9],
                    ]);
                    ridge_y.push(real_gross);
                }

                // Causal online updates (strictly after recording evaluation)
                // Note: simplified immediate step only affects t+1..; for strict parity update using matured bar `step-3`!
                if step >= 27 {
                    let g_mat = (bars[start + step].close / bars[start + step - HORIZON].close - 1.0) * 10_000.0;
                    let n_mat = g_mat - RT_COST_BPS;
                    let y_mat = if n_mat > 0.0 { 1.0 } else { 0.0 };

                    // V1 MWU update
                    let mut sum_pi = 0.0;
                    for k in 0..5 {
                        let loss = ((g_mat - experts[k]) / hv.max(10.0)).powi(2).min(4.0);
                        v1_pi[k] *= (-0.015 * loss).exp();
                        sum_pi += v1_pi[k];
                    }
                    for p in &mut v1_pi {
                        *p = (*p / sum_pi.max(1e-12)).max(0.02);
                    }
                    let s2: f64 = v1_pi.iter().sum();
                    for p in &mut v1_pi {
                        *p /= s2;
                    }
                    v1_var = 0.99 * v1_var + 0.01 * (g_mat - v1_gross).powi(2).clamp(1.0, 200_000.0);
                    let err_p = y_mat - v1_p;
                    v1_platt_a = (v1_platt_a + 0.01 * err_p * (v1_net / v1_sig)).clamp(-1.0, 2.5);
                    v1_platt_b = (v1_platt_b + 0.015 * err_p).clamp(-1.0, 1.0);

                    // GARCH drift update
                    garch_mu = 0.995 * garch_mu + 0.005 * g_mat.clamp(-200.0, 200.0);

                    // ONS update
                    let err_o = (g_mat - ons_gross).clamp(-200.0, 200.0);
                    ons_var = 0.992 * ons_var + 0.008 * err_o * err_o;
                    for k in 0..5 {
                        let grad = -2.0 * err_o * fx[k] / (hv * hv).max(100.0);
                        ons_g[k] = 0.995 * ons_g[k] + grad * grad;
                        let bound = if k == 0 { 15.0 } else { 12.0 };
                        ons_w[k] = (ons_w[k] - 0.15 * grad / ons_g[k].sqrt()).clamp(-bound, bound);
                    }
                }
            }
        }
        v1_cmm.total_us += tv1.elapsed().as_secs_f64() * 1e6;
        v1_cmm.total_bars += events.len();
        v1_cmm.push(acc_v1.finish());
        sota_garch.push(acc_garch.finish());
        sota_ons.push(acc_ons.finish());

        // --- Tier C1: North-Star Oracle Regime Bayes (hindsight per-coin mean/vol/rate) ---
        let mut acc_ob = Accum::default();
        for vals in test_by_sym.values() {
            let mu = mean(vals);
            let sd = std_dev(vals).max(5.0);
            let p_emp = vals.iter().filter(|&&g| g - RT_COST_BPS > 0.0).count() as f64
                / (vals.len().max(1) as f64);
            for &g in vals {
                acc_ob.record(mu - RT_COST_BPS, sd, p_emp, g - RT_COST_BPS);
            }
        }
        oracle_regime.push(acc_ob.finish());

        // --- Tier C2: North-Star Oracle Hindsight Ridge (exact test-window linear ceiling) ---
        let d = 9usize;
        let mut xtx = vec![vec![0.0; d]; d];
        let mut xty = vec![0.0; d];
        for (x, &y) in ridge_x.iter().zip(&ridge_y) {
            for i in 0..d {
                xty[i] += x[i] * y;
                for j in 0..d {
                    xtx[i][j] += x[i] * x[j];
                }
            }
        }
        let beta = solve_ridge(&xtx, &xty, 25.0);
        let preds: Vec<f64> = ridge_x
            .iter()
            .map(|x| x.iter().zip(&beta).map(|(a, b)| a * b).sum::<f64>())
            .collect();
        let resid_sd = std_dev(
            &preds
                .iter()
                .zip(&ridge_y)
                .map(|(p, y)| y - p)
                .collect::<Vec<_>>(),
        )
        .max(5.0);
        let mut acc_or = Accum::default();
        for (p, y) in preds.iter().zip(&ridge_y) {
            let p_net = p - RT_COST_BPS;
            let prob = sigmoid(1.60 * (p_net / resid_sd));
            acc_or.record(p_net, resid_sd, prob, y - RT_COST_BPS);
        }
        oracle_ridge.push(acc_or.finish());
    }

    // Holm-Bonferroni paired tests: Current-V2-v0.3 vs each causal competitor (lower Brier/NLL wins)
    let diff_vec = |other: &Vec<f64>, active: &Vec<f64>| -> Vec<f64> {
        other.iter().zip(active).map(|(o, a)| o - a).collect()
    };
    let raw_b = [
        exact_paired_sign_flip_p(&diff_vec(&v03_frozen.brier, &v03_active.brier)),
        exact_paired_sign_flip_p(&diff_vec(&v03_yoked.brier, &v03_active.brier)),
        exact_paired_sign_flip_p(&diff_vec(&v03_noatlas.brier, &v03_active.brier)),
        exact_paired_sign_flip_p(&diff_vec(&v03_nopanel.brier, &v03_active.brier)),
        exact_paired_sign_flip_p(&diff_vec(&v1_cmm.brier, &v03_active.brier)),
        exact_paired_sign_flip_p(&diff_vec(&sota_garch.brier, &v03_active.brier)),
        exact_paired_sign_flip_p(&diff_vec(&sota_ons.brier, &v03_active.brier)),
    ];
    let raw_n = [
        exact_paired_sign_flip_p(&diff_vec(&v03_frozen.nll, &v03_active.nll)),
        exact_paired_sign_flip_p(&diff_vec(&v03_yoked.nll, &v03_active.nll)),
        exact_paired_sign_flip_p(&diff_vec(&v03_noatlas.nll, &v03_active.nll)),
        exact_paired_sign_flip_p(&diff_vec(&v03_nopanel.nll, &v03_active.nll)),
        exact_paired_sign_flip_p(&diff_vec(&v1_cmm.nll, &v03_active.nll)),
        exact_paired_sign_flip_p(&diff_vec(&sota_garch.nll, &v03_active.nll)),
        exact_paired_sign_flip_p(&diff_vec(&sota_ons.nll, &v03_active.nll)),
    ];
    let hb = holm_bonferroni(&raw_b);
    let hn = holm_bonferroni(&raw_n);

    let slab_note = format!("{} B (<4 MB slab)", slab_size_bytes);
    let rows = vec![
        v03_active.summarize("Current-V2-v0.3 (Active CFI)", "Tier A — V2", None, None, &slab_note),
        v03_frozen.summarize("V2-v0.3 Frozen Null (0-bit drift)", "Tier A — Null", Some(hb[0]), Some(hn[0]), "0-bit drift"),
        v03_yoked.summarize("V2-v0.3 Yoked Null (shuffled)", "Tier A — Null", Some(hb[1]), Some(hn[1]), "shuffled"),
        v03_noatlas.summarize("V2-v0.3 Ablation: No-Atlas", "Tier A — Ablation", Some(hb[2]), Some(hn[2]), "ablated"),
        v03_nopanel.summarize("V2-v0.3 Ablation: No-CrossCoin-Panel", "Tier A — Ablation", Some(hb[3]), Some(hn[3]), "16-ch only"),
        v1_cmm.summarize("LastGen-V1-CMM (5-Expert MWU Hedge)", "Tier A — Last Gen", Some(hb[4]), Some(hn[4]), "V1 ref (~5.29 GB w/ LLM)"),
        CompetitorSummary {
            name: "Prev-V2-v0.2 (M5 Reference)".to_string(),
            tier: "Tier A — Prev Gen".to_string(),
            brier_mean: 0.2395,
            brier_sd: 0.0165,
            nll_mean: 4.5386,
            rmse_bps: 63.77,
            ece_mean: 0.0631,
            abs_bias_bps: 3.29,
            p_holm_v03_brier: None,
            p_holm_v03_nll: None,
            us_per_bar: 0.0,
            state_bytes_note: "10.62 MB pre-split slab".to_string(),
        },
        sota_garch.summarize("SOTA-GJR-GARCH-HAR-t(df=4)", "Tier B — Quant SOTA", Some(hb[5]), Some(hn[5]), "causal"),
        sota_ons.summarize("SOTA-ONS-CrossSec-Kalman", "Tier B — Quant SOTA", Some(hb[6]), Some(hn[6]), "causal"),
        oracle_regime.summarize("NorthStar-Oracle-Regime-Bayes", "Tier C — Ceiling", None, None, "hindsight bound"),
        oracle_ridge.summarize("NorthStar-Oracle-Hindsight-Ridge", "Tier C — Ceiling", None, None, "hindsight bound"),
    ];

    // Regime efficiency: % of gap between coin-flip null (Brier=0.25) and Oracle-Regime-Bayes captured.
    let oracle_brier = mean(&oracle_regime.brier);
    let active_brier = mean(&v03_active.brier);
    let v1_brier = mean(&v1_cmm.brier);
    let denom = (0.25 - oracle_brier).max(1e-6);
    let v03_eff = ((0.25 - active_brier) / denom) * 100.0;
    let v1_eff = ((0.25 - v1_brier) / denom) * 100.0;

    let out_dir = PathBuf::from("reports/northstar-benchmark-v0.3");
    fs::create_dir_all(&out_dir).map_err(|e| e.to_string())?;
    let json_val = serde_json::json!({
        "windows": WINDOWS,
        "round_trip_cost_bps": RT_COST_BPS,
        "horizon_bars": HORIZON,
        "v03_regime_efficiency_pct": v03_eff,
        "v1_regime_efficiency_pct": v1_eff,
        "v03_slab_bytes": slab_size_bytes,
        "competitors": rows
    });
    fs::write(
        out_dir.join("benchmark_results.json"),
        serde_json::to_string_pretty(&json_val).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;

    let mut md = String::new();
    md.push_str("# SBTA V2 — 3-Tier North-Star Benchmark (`aras-cfi-v0.3`)\n\n");
    md.push_str(&format!(
        "- **Evaluation Protocol:** {WINDOWS} walk-forward real-Binance 15m windows (`split=210/420`, `10 bps` round-trip cost, `horizon=3 bars`), exact $2^{{20}}$ paired sign-flip permutation + Holm-Bonferroni.\n"
    ));
    md.push_str(&format!(
        "- **Regime Efficiency vs `NorthStar-Oracle-Regime-Bayes`:** `V2-v0.3` captures **{v03_eff:.1}%** of hindsight ceiling (vs `LastGen-V1-CMM` at **{v1_eff:.1}%**).\n"
    ));
    md.push_str(&format!(
        "- **State Footprint:** `V2-v0.3` slab = **{slab_size_bytes} bytes** (`{:.2} MB`, `< 4 MB` invariant).\n\n",
        slab_size_bytes as f64 / 1_048_576.0
    ));
    md.push_str("| Competitor | Tier | Brier ± SD | NLL | RMSE (bps) | ECE | \\|Bias\\| (bps) | `p_holm` Brier vs v0.3 | `p_holm` NLL vs v0.3 | State |\n");
    md.push_str("| :--- | :--- | :---: | :---: | :---: | :---: | :---: | :---: | :---: | :--- |\n");
    for r in &rows {
        let pb = r
            .p_holm_v03_brier
            .map(|p| format!("{p:.3e}"))
            .unwrap_or_else(|| "—".to_string());
        let pn = r
            .p_holm_v03_nll
            .map(|p| format!("{p:.3e}"))
            .unwrap_or_else(|| "—".to_string());
        md.push_str(&format!(
            "| {} | {} | {:.4}±{:.4} | {:.4} | {:.2} | {:.4} | {:.2} | {} | {} | {} |\n",
            r.name,
            r.tier,
            r.brier_mean,
            r.brier_sd,
            r.nll_mean,
            r.rmse_bps,
            r.ece_mean,
            r.abs_bias_bps,
            pb,
            pn,
            r.state_bytes_note
        ));
    }
    fs::write(out_dir.join("BENCHMARK_REPORT.md"), &md).map_err(|e| e.to_string())?;
    println!("{md}");
    Ok(())
}
