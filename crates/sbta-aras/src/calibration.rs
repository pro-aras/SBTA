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

fn sigmoid(x: f64) -> f64 {
    if x >= 0.0 {
        1.0 / (1.0 + (-x).exp())
    } else {
        let e = x.exp();
        e / (1.0 + e)
    }
}

impl CalibrationTracker {
    pub fn new() -> Self {
        Self::default()
    }

    /// Standard Gaussian-CDF logistic approximation Phi(z) ≈ sigmoid(1.702 * z).
    pub fn p_up(pred_bps: f64, sigma_bps: f64) -> f64 {
        let s = sigma_bps.max(1.0);
        clamp(sigmoid(1.702 * (pred_bps / s)), 0.01, 0.99)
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
}
