// edit: OpenCode (DeepSeek V4.1 Flash), 2026-12-30 13:16 +0400 — SBTA V2 intelligence core: live weight formation via bounded recursive least squares (RLS/Kalman-style online predictor).

use crate::types::{clamp, TsMs};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct WeightUpdate {
    pub predictor_id: String,
    pub ts_ms: TsMs,
    pub error: f64,
    pub prediction_before: f64,
    pub before: Vec<f64>,
    pub after: Vec<f64>,
    pub updates: u64,
}

/// Bounded online RLS predictor. The update equation is fixed and inspectable;
/// the weights `w` and inverse-covariance `P` are live state written by
/// matured outcomes only (no offline training, no backprop).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct RlsPredictor {
    pub id: String,
    pub dim: usize,
    pub w: Vec<f64>,
    pub prior: Vec<f64>,
    pub p: Vec<Vec<f64>>,
    pub lambda: f64,
    pub init_p: f64,
    pub w_min: f64,
    pub w_max: f64,
    pub p_max: f64,
    pub updates: u64,
    pub last_prediction: f64,
    pub last_error: f64,
    pub sse_ema: f64,
    pub updated_ts: TsMs,
}

impl RlsPredictor {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: impl Into<String>,
        dim: usize,
        prior: Vec<f64>,
        lambda: f64,
        init_p: f64,
        w_min: f64,
        w_max: f64,
        p_max: f64,
    ) -> Self {
        assert!(dim > 0, "predictor dim must be > 0");
        let mut prior = prior;
        if prior.len() != dim {
            prior = vec![0.0; dim];
        }
        for v in prior.iter_mut() {
            *v = clamp(*v, w_min, w_max);
        }
        let mut p = vec![vec![0.0; dim]; dim];
        for (i, row) in p.iter_mut().enumerate() {
            row[i] = init_p.max(1e-9).min(p_max);
        }
        Self {
            id: id.into(),
            dim,
            w: prior.clone(),
            prior,
            p,
            lambda: clamp(lambda, 0.90, 1.0),
            init_p,
            w_min,
            w_max,
            p_max,
            updates: 0,
            last_prediction: 0.0,
            last_error: 0.0,
            sse_ema: 0.0,
            updated_ts: 0,
        }
    }

    pub fn predict(&self, phi: &[f64]) -> f64 {
        let mut sum = 0.0;
        for (i, w) in self.w.iter().enumerate() {
            if let Some(x) = phi.get(i) {
                sum += w * x;
            }
        }
        sum
    }

    /// phi^T P phi (>= 0); coefficient-uncertainty term.
    pub fn prediction_variance(&self, phi: &[f64]) -> f64 {
        let d = self.dim;
        let mut p_phi = vec![0.0; d];
        for i in 0..d {
            let mut s = 0.0;
            for j in 0..d {
                s += self.p[i][j] * phi.get(j).copied().unwrap_or(0.0);
            }
            p_phi[i] = s;
        }
        let mut v = 0.0;
        for i in 0..d {
            v += phi.get(i).copied().unwrap_or(0.0) * p_phi[i];
        }
        v.max(0.0)
    }

    pub fn rmse_ema(&self) -> f64 {
        self.sse_ema.max(0.0).sqrt()
    }

    /// One RLS update on a matured outcome. Returns the before/after record.
    pub fn update(&mut self, phi: &[f64], y: f64, ts_ms: TsMs) -> WeightUpdate {
        let d = self.dim;
        let mut phi_v = vec![0.0; d];
        for i in 0..d {
            phi_v[i] = phi.get(i).copied().unwrap_or(0.0);
        }
        let pred = self.predict(&phi_v);
        let error = y - pred;

        // p_phi = P * phi
        let mut p_phi = vec![0.0; d];
        for i in 0..d {
            let mut s = 0.0;
            for j in 0..d {
                s += self.p[i][j] * phi_v[j];
            }
            p_phi[i] = s;
        }
        let denom = self.lambda + phi_v.iter().zip(p_phi.iter()).map(|(a, b)| a * b).sum::<f64>();
        let denom = if !denom.is_finite() || denom.abs() < 1e-12 {
            1e-12
        } else {
            denom
        };
        let k: Vec<f64> = p_phi.iter().map(|v| v / denom).collect();

        let before = self.w.clone();
        for i in 0..d {
            let raw = self.w[i] + k[i] * error;
            self.w[i] = if raw.is_finite() {
                clamp(raw, self.w_min, self.w_max)
            } else {
                self.w[i]
            };
        }

        // P <- (P - k * (phi^T P)) / lambda
        for i in 0..d {
            for j in 0..d {
                let raw = (self.p[i][j] - k[i] * p_phi[j]) / self.lambda;
                self.p[i][j] = if raw.is_finite() { raw } else { 0.0 };
            }
        }
        // Symmetrize and keep diagonal bounded.
        for i in 0..d {
            for j in (i + 1)..d {
                let avg = 0.5 * (self.p[i][j] + self.p[j][i]);
                self.p[i][j] = avg;
                self.p[j][i] = avg;
            }
        }
        for i in 0..d {
            if !self.p[i][i].is_finite() || self.p[i][i] < 1e-12 {
                self.p[i][i] = 1e-12;
            }
            if self.p[i][i] > self.p_max {
                let scale = (self.p_max / self.p[i][i]).sqrt();
                for j in 0..d {
                    self.p[i][j] *= scale;
                    self.p[j][i] *= scale;
                }
                self.p[i][i] = self.p_max;
            }
        }

        self.updates += 1;
        self.last_prediction = pred;
        self.last_error = error;
        let e2 = if error.is_finite() { error * error } else { 0.0 };
        self.sse_ema = if self.updates == 1 {
            e2
        } else {
            0.85 * self.sse_ema + 0.15 * e2
        };
        self.updated_ts = ts_ms;

        WeightUpdate {
            predictor_id: self.id.clone(),
            ts_ms,
            error,
            prediction_before: pred,
            before,
            after: self.w.clone(),
            updates: self.updates,
        }
    }

    /// Snapshot restore helper: return to priors (used by reset-twin tests).
    pub fn reset_to_prior(&mut self) {
        self.w = self.prior.clone();
        for i in 0..self.dim {
            for j in 0..self.dim {
                self.p[i][j] = if i == j { self.init_p.max(1e-9).min(self.p_max) } else { 0.0 };
            }
        }
        self.updates = 0;
        self.sse_ema = 0.0;
        self.last_error = 0.0;
        self.last_prediction = 0.0;
    }

    /// Forgetting without fresh outcomes: stale coefficients relax toward their
    /// prior and diagonal uncertainty relaxes toward `init_p`. Bounded; no-op
    /// inside a half-life or when `half_life_ms == 0`.
    pub fn decay_toward_prior(&mut self, ts_ms: TsMs, half_life_ms: u64) -> bool {
        if ts_ms <= self.updated_ts {
            self.updated_ts = self.updated_ts.max(ts_ms);
            return false;
        }
        if half_life_ms == 0 {
            self.updated_ts = ts_ms;
            return false;
        }
        let dt = (ts_ms - self.updated_ts) as f64;
        let keep = 0.5_f64.powf(dt / half_life_ms as f64);
        let changed = keep < 0.999_999;
        if changed {
            for i in 0..self.dim {
                let raw = self.prior[i] + (self.w[i] - self.prior[i]) * keep;
                self.w[i] = clamp(raw, self.w_min, self.w_max);
                let target_p = self.init_p.max(1e-9).min(self.p_max);
                let relaxed = self.p[i][i] + (target_p - self.p[i][i]) * (1.0 - keep);
                self.p[i][i] = clamp(relaxed, 1e-12, self.p_max);
            }
        }
        self.updated_ts = ts_ms;
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rls_learns_linear_relation_forward_only() {
        // y = 2 * x with mild noise; every update comes from the observation just seen.
        let mut pred = RlsPredictor::new("p", 1, vec![0.0], 0.98, 100.0, -10.0, 10.0, 1e6);
        for t in 0..80u64 {
            let x = ((t % 7) as f64 - 3.0) / 3.0;
            let y = 2.0 * x + 0.01 * ((t % 3) as f64 - 1.0);
            pred.update(&[x], y, t);
        }
        assert!((pred.w[0] - 2.0).abs() < 0.15, "w={} ", pred.w[0]);
        assert_eq!(pred.updates, 80);
    }

    #[test]
    fn rls_respects_bounds_under_adversarial_target() {
        let mut pred = RlsPredictor::new("p", 1, vec![0.0], 1.0, 100.0, -1.0, 1.0, 1e6);
        for t in 0..20u64 {
            pred.update(&[1.0], 1e9, t);
        }
        assert!(pred.w[0] <= 1.0 + 1e-12 && pred.w[0] >= -1.0 - 1e-12);
        assert!(pred.sse_ema.is_finite());
    }
}
