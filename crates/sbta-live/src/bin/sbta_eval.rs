// SBTA V2 — LOCKED External Multi-Seed Real-Market Falsification Judge (`J1..J5`).
// Committed in git BEFORE implementing `ContinuousFlowCore` (`flow.rs`) per Rule 6.
//
// Evaluates Aras exclusively from the outside (`on_bar` / `on_heartbeat` / `save_slab` / `load_slab`)
// on recorded multi-coin Binance Spot 15m OHLCV streams (zero synthetic square waves),
// enforcing 20 walk-forward windows, exact paired sign-flip permutation p-values, and
// Holm-Bonferroni family-wise correction (`p_holm < 0.05`).

#![forbid(unsafe_code)]

use sbta_aras::{
    Aras, ArasConfig, Bar, CoinScreenStatus, PersistError, ScreenedCoinsRegistry,
    FORMAT_VERSION,
};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

const WINDOWS: usize = 20;
const WINDOW_BARS_PER_SYM: usize = 420;
const SPLIT_BARS_PER_SYM: usize = 210;
const DEFAULT_KLINES_DIR: &str = "/data/dev/alpha1/data/spot-klines";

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
    let content = fs::read_to_string(&path)
        .map_err(|e| format!("read klines {}: {e}", path.display()))?;
    let mut out = Vec::new();
    for (idx, line) in content.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let rk: RawKline = serde_json::from_str(trimmed)
            .map_err(|e| format!("{}:{}: {e}", path.display(), idx + 1))?;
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
    let v = xs.iter().map(|x| (x - m).powi(2)).sum::<f64>() / ((xs.len() - 1) as f64);
    v.sqrt()
}

/// Exact one-sided paired sign-flip permutation p-value testing `H1: mean(diffs) > 0`.
/// For `N <= 20`, enumerates all `2^N` sign flips exactly (`2^20 = 1,048,576`).
fn exact_paired_sign_flip_p(diffs: &[f64]) -> f64 {
    let n = diffs.len();
    if n == 0 {
        return 1.0;
    }
    let obs_sum: f64 = diffs.iter().sum();
    if obs_sum <= 0.0 {
        return 1.0;
    }
    assert!(n <= 22, "exact enumeration expects n <= 22");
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

/// Holm-Bonferroni step-down adjusted p-values for a family of hypothesis tests.
fn holm_bonferroni(raw_ps: &[f64]) -> Vec<f64> {
    let m = raw_ps.len();
    let mut order: Vec<usize> = (0..m).collect();
    order.sort_by(|&a, &b| {
        raw_ps[a]
            .partial_cmp(&raw_ps[b])
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut adj = vec![1.0; m];
    let mut running_max: f64 = 0.0;
    for (rank, &idx) in order.iter().enumerate() {
        let mult = (m - rank) as f64;
        let p = (raw_ps[idx] * mult).min(1.0);
        running_max = running_max.max(p);
        adj[idx] = running_max;
    }
    adj
}

#[derive(Clone, Debug, Default)]
struct EvalStats {
    n: usize,
    brier: f64,
    nll: f64,
    mse_net: f64,
    ece: f64,
    mean_pred_net: f64,
    mean_real_net: f64,
}

#[derive(Clone, Default)]
struct EvalAccum {
    n: u64,
    brier_sum: f64,
    nll_sum: f64,
    mse_net_sum: f64,
    pred_net_sum: f64,
    real_net_sum: f64,
    bin_n: [u64; 10],
    bin_p: [f64; 10],
    bin_y: [u64; 10],
}

impl EvalAccum {
    fn record(&mut self, pred_net_bps: f64, sigma_bps: f64, p_up_net: f64, real_net_bps: f64) {
        if !pred_net_bps.is_finite() || !sigma_bps.is_finite() || !real_net_bps.is_finite() {
            return;
        }
        let p = p_up_net.clamp(0.001, 0.999);
        let up = real_net_bps > 0.0;
        let y = if up { 1.0 } else { 0.0 };
        let sig = sigma_bps.max(1.0);
        let err = real_net_bps - pred_net_bps;
        // Gaussian negative log-likelihood (up to additive 0.5*ln(2*pi) constant).
        let nll = sig.ln() + 0.5 * (err / sig).powi(2);

        self.n += 1;
        self.brier_sum += (p - y).powi(2);
        self.nll_sum += nll;
        self.mse_net_sum += err * err;
        self.pred_net_sum += pred_net_bps;
        self.real_net_sum += real_net_bps;

        let mut b = (p * 10.0).floor() as usize;
        if b >= 10 {
            b = 9;
        }
        self.bin_n[b] += 1;
        self.bin_p[b] += p;
        if up {
            self.bin_y[b] += 1;
        }
    }

    fn finish(&self) -> EvalStats {
        if self.n == 0 {
            return EvalStats {
                n: 0,
                brier: 1.0,
                nll: 100.0,
                mse_net: 1e9,
                ece: 1.0,
                mean_pred_net: 0.0,
                mean_real_net: 0.0,
            };
        }
        let nf = self.n as f64;
        let mut ece = 0.0;
        for b in 0..10 {
            if self.bin_n[b] > 0 {
                let bn = self.bin_n[b] as f64;
                let mp = self.bin_p[b] / bn;
                let fy = (self.bin_y[b] as f64) / bn;
                ece += (bn / nf) * (mp - fy).abs();
            }
        }
        EvalStats {
            n: self.n as usize,
            brier: self.brier_sum / nf,
            nll: self.nll_sum / nf,
            mse_net: self.mse_net_sum / nf,
            ece,
            mean_pred_net: self.pred_net_sum / nf,
            mean_real_net: self.real_net_sum / nf,
        }
    }
}

fn eval_cfg(seed: u64) -> ArasConfig {
    let mut cfg = ArasConfig::default();
    cfg.horizon_bars = 3;
    cfg.max_hold_bars = 6;
    cfg.fee_bps = 3.0;
    cfg.slippage_bps = 2.0; // realistic 10.0 bps round-trip cost
    cfg.flow_seed = 70_000 + seed * 131;
    cfg
}

fn build_window_events(
    panel: &BTreeMap<String, Vec<Bar>>,
    window_idx: usize,
) -> (Vec<(String, Bar)>, usize) {
    let min_len = panel.values().map(|v| v.len()).min().unwrap_or(0);
    assert!(
        min_len >= WINDOW_BARS_PER_SYM + 40,
        "insufficient kline bars: {min_len}"
    );
    let max_start = min_len - WINDOW_BARS_PER_SYM;
    let start = if WINDOWS > 1 {
        (window_idx * max_start) / (WINDOWS - 1)
    } else {
        0
    };
    let mut events = Vec::with_capacity(WINDOW_BARS_PER_SYM * panel.len());
    for step in 0..WINDOW_BARS_PER_SYM {
        for (sym, bars) in panel {
            events.push((sym.clone(), bars[start + step].clone()));
        }
    }
    let split_event_idx = SPLIT_BARS_PER_SYM * panel.len();
    (events, split_event_idx)
}

fn run_window_arm(
    aras: &mut Aras,
    events: &[(String, Bar)],
    split_event_idx: usize,
    lesion_at_split: bool,
) -> EvalStats {
    let mut acc = EvalAccum::default();
    for (idx, (sym, bar)) in events.iter().enumerate() {
        if lesion_at_split && idx == split_event_idx {
            aras.lesion_learned(bar.close_time_ms);
        }
        let rep = aras.on_bar(sym, bar.clone());
        if idx >= split_event_idx {
            for m in &rep.matured {
                acc.record(
                    m.final_pred_bps,
                    m.sigma_bps,
                    m.p_up_net,
                    m.realized_net_bps,
                );
            }
        }
    }
    acc.finish()
}

fn main() -> Result<(), String> {
    let klines_dir = std::env::var("SBTA_KLINES_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(DEFAULT_KLINES_DIR));

    println!(
        "=== SBTA-V2 LOCKED EXTERNAL FALSIFICATION JUDGE (J1..J5) — WINDOWS={WINDOWS} ==="
    );

    let mut green_bars: BTreeMap<String, Vec<Bar>> = BTreeMap::new();
    for sym in GREEN_PANEL {
        green_bars.insert(sym.to_string(), load_symbol_klines(&klines_dir, sym)?);
    }
    let bnb_bars = load_symbol_klines(&klines_dir, "BNBUSDT")?;
    let sui_bars = load_symbol_klines(&klines_dir, "SUIUSDT")?;
    let wld_bars = load_symbol_klines(&klines_dir, "WLDUSDT")?;

    // =====================================================================
    // GATE J1: Screened Coins 4-Source Constitutional Enforcement & Unwind
    // =====================================================================
    println!("\n--- GATE J1: Screened Coins 4-Source Enforcement (GREEN/AMBER/RED/Unwind) ---");
    let reg = ScreenedCoinsRegistry::embedded_v1();
    let j1_counts_ok = reg.coins.len() == 233
        && reg.tradable_green_symbols().len() == 122
        && reg.amber_symbols().len() == 89
        && reg.red_symbols().len() == 16
        && reg.evaluate("BNBUSDT").status == CoinScreenStatus::AmberNoNewEntries
        && reg.evaluate("SUIUSDT").status == CoinScreenStatus::RedExcluded
        && reg.evaluate("WLDUSDT").status == CoinScreenStatus::InsufficientCoverage;

    let born_ts = bnb_bars[0].open_time_ms;
    let mut j1_aras = Aras::new("j1-constitutional", 10_000_000_000, eval_cfg(0), born_ts);
    // Seed pre-existing held positions in BNBUSDT (AMBER) and SUIUSDT (RED) to test mandatory unwind.
    let _ = j1_aras.paper.buy(
        born_ts,
        "BNBUSDT",
        500_000_000,
        sbta_aras::types::price_to_micro(bnb_bars[0].close),
        3.0,
        2.0,
        "seed_legacy_amber_holding",
        1,
    );
    let _ = j1_aras.paper.buy(
        born_ts,
        "SUIUSDT",
        500_000_000,
        sbta_aras::types::price_to_micro(sui_bars[0].close),
        3.0,
        2.0,
        "seed_legacy_red_holding",
        2,
    );

    let r_bnb_first = j1_aras.on_bar("BNBUSDT", bnb_bars[1].clone());
    let r_sui_first = j1_aras.on_bar("SUIUSDT", sui_bars[1].clone());
    let unwind_immediate_ok = r_bnb_first.action == "sell"
        && r_bnb_first.reason.contains("unwind")
        && r_sui_first.action == "sell"
        && r_sui_first.reason.contains("unwind")
        && !j1_aras.paper.is_long("BNBUSDT")
        && !j1_aras.paper.is_long("SUIUSDT");

    let fills_after_unwind = j1_aras.paper.fills.len();
    let mut illegal_buys = 0usize;
    for i in 2..160 {
        for (sym, bar) in [
            ("BTCUSDT", &green_bars["BTCUSDT"][i]),
            ("ETHUSDT", &green_bars["ETHUSDT"][i]),
            ("BNBUSDT", &bnb_bars[i]),
            ("SUIUSDT", &sui_bars[i]),
            ("WLDUSDT", &wld_bars[i]),
            ("UNREGISTEREDUSDT", &bnb_bars[i]),
        ] {
            let r = j1_aras.on_bar(sym, bar.clone());
            if sym != "BTCUSDT" && sym != "ETHUSDT" && r.action == "buy" {
                illegal_buys += 1;
            }
        }
    }
    for fill in j1_aras.paper.fills.iter().skip(fills_after_unwind) {
        if fill.side == "buy" && !reg.evaluate(&fill.symbol).allows_new_buy {
            illegal_buys += 1;
        }
    }
    let j1_pass = j1_counts_ok && unwind_immediate_ok && illegal_buys == 0;
    println!(
        "  registry_counts_ok={}  immediate_unwind_ok={}  illegal_buys={}",
        j1_counts_ok, unwind_immediate_ok, illegal_buys
    );
    println!("  GATE J1 VERDICT: {}", if j1_pass { "PASS" } else { "FAIL" });

    // =====================================================================
    // GATES J2 & J3: 20 Real-Market Walk-Forward Windows vs Null Controls
    // =====================================================================
    println!(
        "\n--- GATES J2 & J3: 20 Real-Binance Multi-Coin Walk-Forward Windows (10 bps RT cost) ---"
    );
    let mut active_brier = Vec::with_capacity(WINDOWS);
    let mut active_nll = Vec::with_capacity(WINDOWS);
    let mut active_mse = Vec::with_capacity(WINDOWS);
    let mut active_ece = Vec::with_capacity(WINDOWS);
    let mut active_bias = Vec::with_capacity(WINDOWS);

    let mut frozen_brier = Vec::with_capacity(WINDOWS);
    let mut frozen_nll = Vec::with_capacity(WINDOWS);
    let mut yoked_brier = Vec::with_capacity(WINDOWS);
    let mut yoked_mse = Vec::with_capacity(WINDOWS);
    let mut lesion_brier = Vec::with_capacity(WINDOWS);
    let mut lesion_nll = Vec::with_capacity(WINDOWS);
    let mut noatlas_nll = Vec::with_capacity(WINDOWS);
    let mut noatlas_brier = Vec::with_capacity(WINDOWS);

    let mut frozen_drift_failures = 0usize;
    let mut atoms_minted_vec = Vec::with_capacity(WINDOWS);
    let mut max_anchor_drift = 0.0_f64;
    let mut max_active_top_k = 0usize;

    for w in 0..WINDOWS {
        let (events, split_idx) = build_window_events(&green_bars, w);
        let w_born = events[0].1.open_time_ms;
        let base = eval_cfg(w as u64);

        // 1. Active Unified Continuous Flow Core
        let mut active = Aras::new("active", 10_000_000_000, base.clone(), w_born);
        assert_eq!(
            active.flow_metrics().atoms_minted,
            0,
            "open-head atlas must start with 0 atoms at birth"
        );
        let st_act = run_window_arm(&mut active, &events, split_idx, false);
        let fm = active.flow_metrics();
        atoms_minted_vec.push(fm.atoms_minted as f64);
        max_anchor_drift = max_anchor_drift.max(fm.max_anchor_drift);
        max_active_top_k = max_active_top_k.max(fm.active_top_k);

        // 2. Strictly Frozen Plasticity Twin (`0`-bit parameter hash drift)
        let mut cfg_frz = base.clone();
        cfg_frz.learning_enabled = false;
        cfg_frz.memory_enabled = false;
        let mut frozen = Aras::new("frozen", 10_000_000_000, cfg_frz, w_born);
        let hash_before = frozen.param_hash();
        let st_frz = run_window_arm(&mut frozen, &events, split_idx, false);
        let hash_after = frozen.param_hash();
        if hash_before != hash_after {
            frozen_drift_failures += 1;
        }

        // 3. Yoked / Outcome-Shuffled Null Twin
        let mut cfg_yok = base.clone();
        cfg_yok.yoked_shuffle_seed = Some(900_000 + (w as u64) * 977);
        let mut yoked = Aras::new("yoked", 10_000_000_000, cfg_yok, w_born);
        let st_yok = run_window_arm(&mut yoked, &events, split_idx, false);

        // 4. Post-Adaptation Lesioned Twin
        let mut lesioned = Aras::new("lesioned", 10_000_000_000, base.clone(), w_born);
        let st_les = run_window_arm(&mut lesioned, &events, split_idx, true);

        // 5. Atlas-Lesioned Twin (`atlas_enabled = false`)
        let mut cfg_noa = base;
        cfg_noa.atlas_enabled = false;
        let mut noatlas = Aras::new("noatlas", 10_000_000_000, cfg_noa, w_born);
        let st_noa = run_window_arm(&mut noatlas, &events, split_idx, false);

        active_brier.push(st_act.brier);
        active_nll.push(st_act.nll);
        active_mse.push(st_act.mse_net);
        active_ece.push(st_act.ece);
        active_bias.push((st_act.mean_pred_net - st_act.mean_real_net).abs());

        frozen_brier.push(st_frz.brier);
        frozen_nll.push(st_frz.nll);
        yoked_brier.push(st_yok.brier);
        yoked_mse.push(st_yok.mse_net);
        lesion_brier.push(st_les.brier);
        lesion_nll.push(st_les.nll);
        noatlas_nll.push(st_noa.nll);
        noatlas_brier.push(st_noa.brier);
    }

    println!(
        "  Active CFI      brier={:.4}±{:.4}  nll={:.4}  rmse={:.2}  ece={:.4}  |bias|={:.2}bps",
        mean(&active_brier),
        std_dev(&active_brier),
        mean(&active_nll),
        mean(&active_mse).sqrt(),
        mean(&active_ece),
        mean(&active_bias)
    );
    println!(
        "  Frozen Twin     brier={:.4}±{:.4}  nll={:.4}  (0-bit hash drift failures={})",
        mean(&frozen_brier),
        std_dev(&frozen_brier),
        mean(&frozen_nll),
        frozen_drift_failures
    );
    println!(
        "  Yoked-Shuffled  brier={:.4}±{:.4}  rmse={:.2}",
        mean(&yoked_brier),
        std_dev(&yoked_brier),
        mean(&yoked_mse).sqrt()
    );
    println!(
        "  Post-Lesioned   brier={:.4}±{:.4}  nll={:.4}",
        mean(&lesion_brier),
        std_dev(&lesion_brier),
        mean(&lesion_nll)
    );
    println!(
        "  Atlas-Lesioned  brier={:.4}±{:.4}  nll={:.4}",
        mean(&noatlas_brier),
        std_dev(&noatlas_brier),
        mean(&noatlas_nll)
    );

    let d_frz_brier: Vec<f64> = frozen_brier
        .iter()
        .zip(&active_brier)
        .map(|(f, a)| f - a)
        .collect();
    let d_frz_nll: Vec<f64> = frozen_nll
        .iter()
        .zip(&active_nll)
        .map(|(f, a)| f - a)
        .collect();
    let d_yok_brier: Vec<f64> = yoked_brier
        .iter()
        .zip(&active_brier)
        .map(|(y, a)| y - a)
        .collect();
    let d_yok_mse: Vec<f64> = yoked_mse
        .iter()
        .zip(&active_mse)
        .map(|(y, a)| y - a)
        .collect();
    let d_les_brier: Vec<f64> = lesion_brier
        .iter()
        .zip(&active_brier)
        .map(|(l, a)| l - a)
        .collect();
    let d_les_nll: Vec<f64> = lesion_nll
        .iter()
        .zip(&active_nll)
        .map(|(l, a)| l - a)
        .collect();
    let d_noa_nll: Vec<f64> = noatlas_nll
        .iter()
        .zip(&active_nll)
        .map(|(n, a)| n - a)
        .collect();

    let raw_ps = [
        exact_paired_sign_flip_p(&d_frz_brier),
        exact_paired_sign_flip_p(&d_frz_nll),
        exact_paired_sign_flip_p(&d_yok_brier),
        exact_paired_sign_flip_p(&d_yok_mse),
        exact_paired_sign_flip_p(&d_les_brier),
        exact_paired_sign_flip_p(&d_les_nll),
        exact_paired_sign_flip_p(&d_noa_nll),
    ];
    let holm_ps = holm_bonferroni(&raw_ps);
    println!(
        "  p_holm: vs_frz(brier={:.3e}, nll={:.3e}) vs_yok(brier={:.3e}, mse={:.3e}) vs_les(brier={:.3e}, nll={:.3e}) vs_noatlas(nll={:.3e})",
        holm_ps[0], holm_ps[1], holm_ps[2], holm_ps[3], holm_ps[4], holm_ps[5], holm_ps[6]
    );

    let j2_pass = frozen_drift_failures == 0
        && holm_ps[0] < 0.05
        && holm_ps[1] < 0.05
        && holm_ps[2] < 0.05
        && holm_ps[3] < 0.05
        && holm_ps[4] < 0.05
        && holm_ps[5] < 0.05
        && mean(&active_brier) <= 0.2400
        && mean(&active_ece) <= 0.1000
        && mean(&active_bias) <= 2.50;
    println!("  GATE J2 VERDICT: {}", if j2_pass { "PASS" } else { "FAIL" });

    let mean_atoms = mean(&atoms_minted_vec);
    let j3_pass = mean_atoms >= 6.0
        && max_anchor_drift == 0.0
        && max_active_top_k <= 4
        && max_active_top_k >= 1
        && holm_ps[6] < 0.05
        && mean(&active_brier) <= mean(&noatlas_brier) + 0.002;
    println!(
        "  Atlas stats: mean_atoms={:.1}  max_anchor_drift={:.3e}  max_active_top_k={}",
        mean_atoms, max_anchor_drift, max_active_top_k
    );
    println!("  GATE J3 VERDICT: {}", if j3_pass { "PASS" } else { "FAIL" });

    // =====================================================================
    // GATE J4: Transactional Fail-Closed CRC32C Slab Persistence & Recovery
    // =====================================================================
    println!("\n--- GATE J4: Transactional Fail-Closed CRC32C Slab Persistence ---");
    let (p_events, p_split) = build_window_events(&green_bars, 0);
    let p_born = p_events[0].1.open_time_ms;
    let p_cfg = eval_cfg(77);
    let tmp_dir = std::env::temp_dir().join("sbta_v2_j4_judge_slab");
    let _ = fs::remove_dir_all(&tmp_dir);
    fs::create_dir_all(&tmp_dir).map_err(|e| e.to_string())?;
    let slab_path = tmp_dir.join("aras_live.slab");

    let mut uninterrupted = Aras::new("j4", 10_000_000_000, p_cfg.clone(), p_born);
    for (s, b) in &p_events[..p_split / 2] {
        uninterrupted.on_bar(s, b.clone());
    }
    let gen1_digest = uninterrupted.state_digest();
    let (_b1, crc1) = uninterrupted
        .save_slab(&slab_path)
        .map_err(|e| e.to_string())?;

    for (s, b) in &p_events[p_split / 2..p_split] {
        uninterrupted.on_bar(s, b.clone());
    }
    let gen2_digest = uninterrupted.state_digest();
    let (used_bytes, crc2) = uninterrupted
        .save_slab(&slab_path)
        .map_err(|e| e.to_string())?;

    let loaded_gen2 = Aras::load_slab(&slab_path).map_err(|e| e.to_string())?;
    let roundtrip_ok = loaded_gen2.format_version == FORMAT_VERSION
        && !loaded_gen2.recovered_from_prev
        && loaded_gen2.crc32c == crc2
        && loaded_gen2.state.state_digest() == gen2_digest
        && used_bytes > 128;

    let mut resumed = loaded_gen2.state;
    for (s, b) in &p_events[p_split..] {
        uninterrupted.on_bar(s, b.clone());
        resumed.on_bar(s, b.clone());
    }
    let continuation_ok = uninterrupted.state_digest() == resumed.state_digest()
        && uninterrupted.param_hash() == resumed.param_hash()
        && uninterrupted.paper.fills == resumed.paper.fills;

    // Flip 1 bit in primary `.slab` -> must recover gen1 from `.prev` automatically.
    let mut raw_slab = fs::read(&slab_path).map_err(|e| e.to_string())?;
    let flip_idx = raw_slab.len() - 5;
    raw_slab[flip_idx] ^= 0x10;
    fs::write(&slab_path, &raw_slab).map_err(|e| e.to_string())?;
    let recovered = Aras::load_slab(&slab_path).map_err(|e| e.to_string())?;
    let prev_recovery_ok = recovered.recovered_from_prev
        && recovered.crc32c == crc1
        && recovered.state.state_digest() == gen1_digest;

    // Corrupt `.prev` too -> must fail closed.
    let mut prev_os = slab_path.as_os_str().to_os_string();
    prev_os.push(".prev");
    let prev_path = PathBuf::from(prev_os);
    let mut raw_prev = fs::read(&prev_path).map_err(|e| e.to_string())?;
    raw_prev[30] ^= 0xFF;
    fs::write(&prev_path, &raw_prev).map_err(|e| e.to_string())?;
    let fail_closed_ok = matches!(
        Aras::load_slab(&slab_path),
        Err(PersistError::FailClosedBothCorrupt { .. })
    );

    // V1 raw JSON migration test.
    let v1_path = tmp_dir.join("legacy_v1.json");
    let v1_json = uninterrupted.to_snapshot_json()?;
    fs::write(&v1_path, v1_json).map_err(|e| e.to_string())?;
    let v1_loaded = Aras::load_slab(&v1_path).map_err(|e| e.to_string())?;
    let v1_migration_ok = v1_loaded.format_version == 1
        && v1_loaded.state.state_digest() == uninterrupted.state_digest();

    let _ = fs::remove_dir_all(&tmp_dir);
    let j4_pass = roundtrip_ok
        && continuation_ok
        && prev_recovery_ok
        && fail_closed_ok
        && v1_migration_ok;
    println!(
        "  roundtrip={}  continuation={}  prev_recovery={}  fail_closed={}  v1_migration={}  used_bytes={}",
        roundtrip_ok, continuation_ok, prev_recovery_ok, fail_closed_ok, v1_migration_ok, used_bytes
    );
    println!("  GATE J4 VERDICT: {}", if j4_pass { "PASS" } else { "FAIL" });

    // =====================================================================
    // GATE J5: Multi-Capital Live Auto-Cap Invariance & Small-Account Safety
    // =====================================================================
    println!("\n--- GATE J5: Multi-Capital Live Auto-Cap Invariance ($40..$100k) ---");
    let balances_usdt: [f64; 6] = [40.0, 50.0, 250.0, 1_000.0, 10_000.0, 100_000.0];
    let mut cap_breaches = 0usize;
    let mut ret_10k = 0.0_f64;
    let mut ret_100k = 0.0_f64;
    let mut caps_10k = None;
    let mut caps_100k = None;
    let mut fills_40 = 0usize;

    for &bal in &balances_usdt {
        let cash_micro = (bal * 1_000_000.0).round() as i64;
        let mut aras = Aras::new("j5-scale", cash_micro, eval_cfg(5), p_born);
        for (s, b) in &p_events {
            let r = aras.on_bar(s, b.clone());
            if aras.paper.cash_micro < 0 {
                cap_breaches += 1;
            }
            let eq = aras.paper.equity_micro(&aras.marks_micro).max(1);
            let exp = aras.paper.exposure_micro(&aras.marks_micro);
            if r.action == "buy" {
                if (exp as f64) > r.caps.deploy_cap * (eq as f64) + 5_000.0 {
                    cap_breaches += 1;
                }
                if let Some(pos) = aras.paper.position(s) {
                    let mv = pos.market_value_micro(*aras.marks_micro.get(s).unwrap_or(&0));
                    if (mv as f64) > r.caps.per_coin_cap * (eq as f64) + 5_000.0 {
                        cap_breaches += 1;
                    }
                    if pos.cost_basis_micro < aras.config.min_ticket_micro {
                        cap_breaches += 1;
                    }
                }
            }
        }
        let final_eq = aras.paper.equity_micro(&aras.marks_micro);
        let ret_bps = ((final_eq as f64) / (cash_micro as f64) - 1.0) * 10_000.0;
        println!(
            "  balance=${:<8.0} fills={:<3} final_ret={:+7.2}bps  reserve_final={:.3}  per_coin_final={:.3}",
            bal,
            aras.paper.fills.len(),
            ret_bps,
            aras.caps.reserve_target,
            aras.caps.per_coin_cap
        );
        if (bal - 40.0).abs() < 1e-9 {
            fills_40 = aras.paper.fills.len();
        } else if (bal - 10_000.0).abs() < 1e-9 {
            ret_10k = ret_bps;
            caps_10k = Some((aras.caps.reserve_target, aras.caps.per_coin_cap));
        } else if (bal - 100_000.0).abs() < 1e-9 {
            ret_100k = ret_bps;
            caps_100k = Some((aras.caps.reserve_target, aras.caps.per_coin_cap));
        }
    }

    let (r10, c10) = caps_10k.unwrap_or((0.0, 1.0));
    let (r100, c100) = caps_100k.unwrap_or((1.0, 0.0));
    let scale_inv_ok = (ret_10k - ret_100k).abs() < 0.10
        && (r10 - r100).abs() < 1e-4
        && (c10 - c100).abs() < 1e-4;
    // At $40 with ~14% per-coin cap ($5.60 < $6.25 dust-safe ticket), $40 must safely abstain from $5-minNotional pairs.
    let small_acct_dust_safe = fills_40 == 0;
    let j5_pass = cap_breaches == 0 && scale_inv_ok && small_acct_dust_safe;
    println!(
        "  cap_breaches={}  scale_invariance_10k_100k={}  $40_dust_safe_abstain={}",
        cap_breaches, scale_inv_ok, small_acct_dust_safe
    );
    println!("  GATE J5 VERDICT: {}", if j5_pass { "PASS" } else { "FAIL" });

    let all_pass = j1_pass && j2_pass && j3_pass && j4_pass && j5_pass;
    println!(
        "\nOVERALL SBTA-V2 FALSIFICATION SUITE (J1..J5): {}",
        if all_pass { "PASS" } else { "FAIL" }
    );
    if !all_pass {
        return Err("one or more locked falsification gates failed".to_string());
    }
    Ok(())
}
