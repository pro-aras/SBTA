// SBTA V2 — Calibration metrics (Brier, ECE, directional hit rate, MAE/RMSE) tracked strictly on matured outcomes.

use crate::types::clamp;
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
