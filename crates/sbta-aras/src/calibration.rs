// SBTA V2 — Calibration metrics (Brier, ECE, directional hit rate, MAE/RMSE) tracked strictly on matured outcomes.

use crate::types::{clamp, TsMs};
use serde::{Deserialize, Serialize};

const BINS: usize = 10;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Default)]
pub struct CalibrationBin {
    pub lo: f64,
    pub hi: f64,
    pub n: u64,
    pub p_sum: f64,
    pub up_count: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct CalibrationTracker {
    pub n: u64,
    pub brier_sum: f64,
    pub sse_bps: f64,
    pub abs_err_bps_sum: f64,
    pub pred_sum_bps: f64,
    pub realized_sum_bps: f64,
    pub direction_hits: u64,
    pub direction_misses: u64,
    pub flat_predictions: u64,
    pub bins: Vec<CalibrationBin>,
}

impl Default for CalibrationTracker {
    fn default() -> Self {
        let mut bins = Vec::with_capacity(BINS);
        for b in 0..BINS {
            bins.push(CalibrationBin {
                lo: b as f64 / BINS as f64,
                hi: (b + 1) as f64 / BINS as f64,
                n: 0,
                p_sum: 0.0,
                up_count: 0,
            });
        }
        Self {
            n: 0,
            brier_sum: 0.0,
            sse_bps: 0.0,
            abs_err_bps_sum: 0.0,
            pred_sum_bps: 0.0,
            realized_sum_bps: 0.0,
            direction_hits: 0,
            direction_misses: 0,
            flat_predictions: 0,
            bins,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct CalibrationSummary {
    pub n: u64,
    pub brier: f64,
    pub ece: f64,
    pub hit_rate: Option<f64>,
    pub mae_bps: f64,
    pub rmse_bps: f64,
    pub mean_pred_bps: f64,
    pub mean_realized_bps: f64,
    pub up_rate: Option<f64>,
}

/// Lanczos log-Gamma approximation (`g = 7, n = 9`), accurate to `< 2e-15` for `z > 0`.
pub fn ln_gamma(z: f64) -> f64 {
    const COEFFS: [f64; 9] = [
        0.999_999_999_999_809_9,
        676.520_368_121_885_1,
        -1_259.139_216_722_402_8,
        771.323_428_777_653_1,
        -176.615_029_162_140_6,
        12.507_343_278_686_905,
        -0.138_571_095_265_720_12,
        9.984_369_578_019_572e-6,
        1.505_632_735_149_311_6e-7,
    ];
    let zc = z.max(1e-9);
    if zc < 0.5 {
        let sin_pi = (std::f64::consts::PI * zc).sin().abs().max(1e-300);
        return std::f64::consts::PI.ln() - sin_pi.ln() - ln_gamma(1.0 - zc);
    }
    let zm1 = zc - 1.0;
    let mut x = COEFFS[0];
    for (i, &c) in COEFFS.iter().enumerate().skip(1) {
        x += c / (zm1 + (i as f64));
    }
    let t = zm1 + 7.5;
    0.5 * (2.0 * std::f64::consts::PI).ln() + (zm1 + 0.5) * t.ln() - t + x.max(1e-300).ln()
}

fn betacf(a: f64, b: f64, x: f64) -> f64 {
    const MAX_IT: usize = 120;
    const EPS: f64 = 3.0e-14;
    const FPMIN: f64 = 1.0e-300;
    let qab = a + b;
    let qap = a + 1.0;
    let qam = a - 1.0;
    let mut c = 1.0;
    let mut d = 1.0 - qab * x / qap;
    if d.abs() < FPMIN {
        d = FPMIN;
    }
    d = 1.0 / d;
    let mut h = d;
    for m in 1..=MAX_IT {
        let mf = m as f64;
        let m2 = 2.0 * mf;
        let aa1 = mf * (b - mf) * x / ((qam + m2) * (a + m2));
        d = 1.0 + aa1 * d;
        if d.abs() < FPMIN {
            d = FPMIN;
        }
        c = 1.0 + aa1 / c;
        if c.abs() < FPMIN {
            c = FPMIN;
        }
        d = 1.0 / d;
        h *= d * c;

        let aa2 = -(a + mf) * (qab + mf) * x / ((a + m2) * (qap + m2));
        d = 1.0 + aa2 * d;
        if d.abs() < FPMIN {
            d = FPMIN;
        }
        c = 1.0 + aa2 / c;
        if c.abs() < FPMIN {
            c = FPMIN;
        }
        d = 1.0 / d;
        let del = d * c;
        h *= del;
        if (del - 1.0).abs() < EPS {
            break;
        }
    }
    h
}

/// Regularized incomplete beta `I_x(a, b)` for `x in [0, 1]`, `a > 0, b > 0`.
pub fn reg_inc_beta(x: f64, a: f64, b: f64) -> f64 {
    if !x.is_finite() || x <= 0.0 {
        return 0.0;
    }
    if x >= 1.0 {
        return 1.0;
    }
    let ln_bt = ln_gamma(a + b) - ln_gamma(a) - ln_gamma(b) + a * x.ln() + b * (1.0 - x).ln();
    let bt = if ln_bt < -700.0 { 0.0 } else { ln_bt.exp() };
    let split = (a + 1.0) / (a + b + 2.0);
    if x < split {
        clamp(bt * betacf(a, b, x) / a, 0.0, 1.0)
    } else {
        clamp(1.0 - bt * betacf(b, a, 1.0 - x) / b, 0.0, 1.0)
    }
}

/// Variance-matched Student-t scale `s = sigma * sqrt((nu - 2) / nu)` so total predictive SD equals `sigma`.
#[inline]
pub fn student_t_scale(sigma_bps: f64, nu: f64) -> f64 {
    let df = nu.clamp(2.2, 100.0);
    let sig = sigma_bps.max(1.0);
    (sig * ((df - 2.0) / df).sqrt()).max(0.5)
}

/// Standard Student-t(`nu`) cumulative distribution function `F_nu(t)` (`F_nu(0) == 0.5`).
pub fn student_t_cdf(t: f64, nu: f64) -> f64 {
    if !t.is_finite() {
        return 0.5;
    }
    if t.abs() < 1e-15 {
        return 0.5;
    }
    let df = nu.clamp(2.2, 100.0);
    let x = df / (df + t * t);
    let ib = reg_inc_beta(x, 0.5 * df, 0.5);
    if t > 0.0 {
        clamp(1.0 - 0.5 * ib, 1e-6, 1.0 - 1e-6)
    } else {
        clamp(0.5 * ib, 1e-6, 1.0 - 1e-6)
    }
}

/// Standard Student-t(`nu`) probability density function `f_nu(t) = d/dt F_nu(t)`.
pub fn student_t_pdf(t: f64, nu: f64) -> f64 {
    if !t.is_finite() {
        return 0.0;
    }
    let df = nu.clamp(2.2, 100.0);
    let ln_c = ln_gamma(0.5 * (df + 1.0))
        - ln_gamma(0.5 * df)
        - 0.5 * (std::f64::consts::PI * df).ln();
    let ln_k = -0.5 * (df + 1.0) * (1.0 + (t * t) / df).ln();
    (ln_c + ln_k).exp().max(0.0)
}

/// Heavy-tailed Student-t(`nu`) negative log-likelihood for residual `err_bps` at predictive SD `sigma_bps`.
pub fn student_t_nll(err_bps: f64, sigma_bps: f64, nu: f64) -> f64 {
    let df = nu.clamp(2.2, 100.0);
    let scale = student_t_scale(sigma_bps, df);
    let t = clamp(err_bps / scale, -50.0, 50.0);
    let ln_c = ln_gamma(0.5 * (df + 1.0))
        - ln_gamma(0.5 * df)
        - 0.5 * (std::f64::consts::PI * df).ln();
    let ln_k = -0.5 * (df + 1.0) * (1.0 + (t * t) / df).ln();
    scale.ln() - (ln_c + ln_k)
}

impl CalibrationTracker {
    pub fn new() -> Self {
        Self::default()
    }

    /// Heavy-tailed Student-t (`nu = 4.5`) tail probability P(R_net > 0 | pred_bps, sigma_bps).
    pub fn p_up(pred_bps: f64, sigma_bps: f64) -> f64 {
        Self::p_up_student_t(pred_bps, sigma_bps, 4.5)
    }

    /// Variance-matched Student-t(`nu`) tail probability `P(R_net > 0)`.
    pub fn p_up_student_t(pred_bps: f64, sigma_bps: f64, nu: f64) -> f64 {
        let scale = student_t_scale(sigma_bps.max(1.0), nu);
        clamp(student_t_cdf(pred_bps / scale, nu), 0.01, 0.99)
    }

    pub fn record(&mut self, pred_bps: f64, sigma_bps: f64, realized_net_bps: f64) {
        let p = Self::p_up(pred_bps, sigma_bps);
        self.record_with_prob(pred_bps, p, realized_net_bps);
    }

    pub fn record_with_prob(&mut self, pred_bps: f64, p_up: f64, realized_net_bps: f64) {
        if !pred_bps.is_finite() || !p_up.is_finite() || !realized_net_bps.is_finite() {
            return;
        }
        let p = clamp(p_up, 0.005, 0.995);
        let up = realized_net_bps > 0.0;
        let y = if up { 1.0 } else { 0.0 };
        let err = realized_net_bps - pred_bps;
        self.n += 1;
        self.brier_sum += (p - y) * (p - y);
        self.sse_bps += err * err;
        self.abs_err_bps_sum += err.abs();
        self.pred_sum_bps += pred_bps;
        self.realized_sum_bps += realized_net_bps;
        if pred_bps > 0.0 {
            if up {
                self.direction_hits += 1;
            } else {
                self.direction_misses += 1;
            }
        } else if pred_bps < 0.0 {
            if !up {
                self.direction_hits += 1;
            } else {
                self.direction_misses += 1;
            }
        } else {
            self.flat_predictions += 1;
        }
        let mut idx = (p * BINS as f64).floor() as usize;
        if idx >= BINS {
            idx = BINS - 1;
        }
        let bin = &mut self.bins[idx];
        bin.n += 1;
        bin.p_sum += p;
        if up {
            bin.up_count += 1;
        }
    }

    pub fn summary(&self) -> CalibrationSummary {
        let n = self.n;
        if n == 0 {
            return CalibrationSummary {
                n: 0,
                brier: 0.0,
                ece: 0.0,
                hit_rate: None,
                mae_bps: 0.0,
                rmse_bps: 0.0,
                mean_pred_bps: 0.0,
                mean_realized_bps: 0.0,
                up_rate: None,
            };
        }
        let nf = n as f64;
        let mut ece = 0.0;
        for b in &self.bins {
            if b.n > 0 {
                let mean_p = b.p_sum / b.n as f64;
                let freq = b.up_count as f64 / b.n as f64;
                ece += (b.n as f64 / nf) * (mean_p - freq).abs();
            }
        }
        let dir_total = self.direction_hits + self.direction_misses;
        CalibrationSummary {
            n,
            brier: self.brier_sum / nf,
            ece,
            hit_rate: if dir_total == 0 {
                None
            } else {
                Some(self.direction_hits as f64 / dir_total as f64)
            },
            mae_bps: self.abs_err_bps_sum / nf,
            rmse_bps: (self.sse_bps / nf).sqrt(),
            mean_pred_bps: self.pred_sum_bps / nf,
            mean_realized_bps: self.realized_sum_bps / nf,
            up_rate: Some(self.bins.iter().map(|b| b.up_count).sum::<u64>() as f64 / nf),
        }
    }

    /// Verifies mathematical integrity of accumulated outcome calibration statistics
    /// without mutating or resetting historical tracking bins.
    pub fn verify_bounds(&self) -> bool {
        if !self.brier_sum.is_finite()
            || self.brier_sum < 0.0
            || !self.sse_bps.is_finite()
            || self.sse_bps < 0.0
            || !self.abs_err_bps_sum.is_finite()
            || self.abs_err_bps_sum < 0.0
            || !self.pred_sum_bps.is_finite()
            || !self.realized_sum_bps.is_finite()
            || self.bins.len() != BINS
        {
            return false;
        }
        let bin_total: u64 = self.bins.iter().map(|b| b.n).sum();
        if bin_total != self.n {
            return false;
        }
        for b in &self.bins {
            if !b.p_sum.is_finite() || b.p_sum < 0.0 || b.up_count > b.n {
                return false;
            }
        }
        if self.n > 0 {
            let s = self.summary();
            if !s.brier.is_finite()
                || !(0.0..=1.0).contains(&s.brier)
                || !s.ece.is_finite()
                || !(0.0..=1.0).contains(&s.ece)
                || !s.mae_bps.is_finite()
                || !s.rmse_bps.is_finite()
            {
                return false;
            }
        }
        true
    }
}

/// Ordered startup and manual recalibration stages (`initializing -> syncing_feeds -> calibrating_priors -> ready`).
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum CalibrationStage {
    #[default]
    Initializing,
    SyncingFeeds,
    CalibratingPriors,
    Ready,
}

impl CalibrationStage {
    pub fn as_str(self) -> &'static str {
        match self {
            CalibrationStage::Initializing => "initializing",
            CalibrationStage::SyncingFeeds => "syncing_feeds",
            CalibrationStage::CalibratingPriors => "calibrating_priors",
            CalibrationStage::Ready => "ready",
        }
    }

    /// Consumer-clean Title Case stage label (zero `snake_case`, zero backend jargon).
    pub fn stage_label(self) -> &'static str {
        match self {
            CalibrationStage::Initializing => "Initializing Core",
            CalibrationStage::SyncingFeeds => "Syncing Halal Feeds",
            CalibrationStage::CalibratingPriors => "Verifying Calibration",
            CalibrationStage::Ready => "Calibrated",
        }
    }

    pub fn default_progress_pct(self) -> u8 {
        match self {
            CalibrationStage::Initializing => 18,
            CalibrationStage::SyncingFeeds => 52,
            CalibrationStage::CalibratingPriors => 84,
            CalibrationStage::Ready => 100,
        }
    }

    pub fn ordered_stages() -> [CalibrationStage; 4] {
        [
            CalibrationStage::Initializing,
            CalibrationStage::SyncingFeeds,
            CalibrationStage::CalibratingPriors,
            CalibrationStage::Ready,
        ]
    }
}

/// Individual recorded step during a startup or manual calibration pass.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct CalibrationStageStep {
    pub stage: CalibrationStage,
    pub stage_label: String,
    pub progress_pct: u8,
    pub headline: String,
    pub detail: String,
    pub ts_ms: TsMs,
}

/// Live calibration status tracked on `Aras` for `/api/state` and `/api/stream`.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct CalibrationRuntimeStatus {
    pub run_id: u64,
    pub active: bool,
    pub trigger: String,
    pub stage: CalibrationStage,
    pub stage_label: String,
    pub progress_pct: u8,
    pub headline: String,
    pub detail: String,
    pub started_ts_ms: TsMs,
    pub completed_ts_ms: Option<TsMs>,
    pub watched_streams: usize,
    pub bars_verified: usize,
    pub normalizer_channels_ok: usize,
    pub regime_atoms_preserved: usize,
    pub learned_updates_preserved: u64,
    pub bounds_healthy: bool,
}

impl Default for CalibrationRuntimeStatus {
    fn default() -> Self {
        Self {
            run_id: 0,
            active: false,
            trigger: "startup".to_string(),
            stage: CalibrationStage::Ready,
            stage_label: CalibrationStage::Ready.stage_label().to_string(),
            progress_pct: 100,
            headline: "Aras intelligence core ready".to_string(),
            detail: "9 approved Halal Spot streams armed with protective cash reserve limits."
                .to_string(),
            started_ts_ms: 0,
            completed_ts_ms: Some(0),
            watched_streams: 9,
            bars_verified: 0,
            normalizer_channels_ok: 24,
            regime_atoms_preserved: 0,
            learned_updates_preserved: 0,
            bounds_healthy: true,
        }
    }
}

impl CalibrationRuntimeStatus {
    #[allow(clippy::too_many_arguments)]
    pub fn from_stage(
        run_id: u64,
        trigger: &str,
        stage: CalibrationStage,
        ts_ms: TsMs,
        started_ts_ms: TsMs,
        watched_streams: usize,
        bars_verified: usize,
        normalizer_channels_ok: usize,
        regime_atoms_preserved: usize,
        learned_updates_preserved: u64,
        bounds_healthy: bool,
        reserve_pct: u32,
        coin_cap_pct: u32,
    ) -> Self {
        let norm_trigger = if trigger.trim().eq_ignore_ascii_case("manual") {
            "manual"
        } else {
            "startup"
        };
        let streams = watched_streams.max(1);
        let (headline, detail) = match stage {
            CalibrationStage::Initializing => (
                if norm_trigger == "manual" {
                    "Starting manual Aras recalibration".to_string()
                } else {
                    "Initializing Aras intelligence core".to_string()
                },
                format!(
                    "Checking local session state and preserving {} learned market updates.",
                    learned_updates_preserved
                ),
            ),
            CalibrationStage::SyncingFeeds => (
                format!("Syncing {} approved Halal Spot market feeds", streams),
                format!(
                    "Verifying 15m candle continuity across {} historical bars without resetting learned history.",
                    bars_verified
                ),
            ),
            CalibrationStage::CalibratingPriors => (
                "Verifying calibration bounds and risk cushions".to_string(),
                format!(
                    "Checked {} feature channels and {} market regime patterns; target reserve {}% with {}% coin limit.",
                    normalizer_channels_ok, regime_atoms_preserved, reserve_pct, coin_cap_pct
                ),
            ),
            CalibrationStage::Ready => (
                if norm_trigger == "manual" {
                    format!(
                        "Aras recalibrated across {} Halal Spot pairs",
                        streams
                    )
                } else {
                    format!(
                        "Aras core calibrated and watching {} Halal Spot pairs",
                        streams
                    )
                },
                format!(
                    "Preserved {} learned updates and {} regime patterns; keeping {}% cash reserve and {}% single-coin limit.",
                    learned_updates_preserved, regime_atoms_preserved, reserve_pct, coin_cap_pct
                ),
            ),
        };
        let is_ready = stage == CalibrationStage::Ready;
        Self {
            run_id,
            active: !is_ready,
            trigger: norm_trigger.to_string(),
            stage,
            stage_label: stage.stage_label().to_string(),
            progress_pct: stage.default_progress_pct(),
            headline,
            detail,
            started_ts_ms,
            completed_ts_ms: if is_ready { Some(ts_ms) } else { None },
            watched_streams: streams,
            bars_verified,
            normalizer_channels_ok,
            regime_atoms_preserved,
            learned_updates_preserved,
            bounds_healthy,
        }
    }
}

/// Complete report returned by `Aras::recalibrate` / `Aras::recalibrate_at`.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct RecalibrationReport {
    pub run_id: u64,
    pub trigger: String,
    pub ts_ms: TsMs,
    pub stages: Vec<CalibrationStageStep>,
    pub status: CalibrationRuntimeStatus,
    pub calibration_summary: CalibrationSummary,
    pub weights_preserved: bool,
    pub normalizer_repaired_channels: usize,
    pub calibrator_tempered: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calibrated_predictions_score_better_than_noisy_ones() {
        let mut good = CalibrationTracker::new();
        let mut bad = CalibrationTracker::new();
        for i in 0..200 {
            let up = (i * 7 % 10) < 7;
            let y = if up { 8.0 } else { -8.0 };
            good.record(2.0, 3.5, y);
            let bad_up = i % 5 < 1;
            bad.record(10.0, 1.0, if bad_up { 8.0 } else { -8.0 });
        }
        let sg = good.summary();
        let sb = bad.summary();
        assert!(sg.brier < 0.25, "brier={}", sg.brier);
        assert!(sg.hit_rate.expect("hits") > 0.65);
        assert!(sb.brier > 0.5);
        assert!(sg.ece < sb.ece);
    }

    #[test]
    fn student_t_cdf_and_pdf_match_closed_form_df4_and_symmetry() {
        assert!((student_t_cdf(0.0, 4.0) - 0.5).abs() < 1e-14);
        for &z in &[-3.5_f64, -1.2, -0.35, 0.35, 1.2, 3.5] {
            let u = z * z + 4.0;
            let exact_df4 = 0.5 + (z / (2.0 * u.sqrt())) * (1.0 + 2.0 / u);
            let got = student_t_cdf(z, 4.0);
            assert!(
                (got - exact_df4).abs() < 1e-11,
                "z={z} got={got} exact={exact_df4}"
            );
            assert!((student_t_cdf(z, 5.5) + student_t_cdf(-z, 5.5) - 1.0).abs() < 1e-12);
            let exact_pdf4 = 0.375 * (1.0 + 0.25 * z * z).powf(-2.5);
            assert!((student_t_pdf(z, 4.0) - exact_pdf4).abs() < 1e-11);
        }
        assert!(student_t_nll(250.0, 50.0, 4.0) < student_t_nll(250.0, 50.0, 40.0));
    }
}
