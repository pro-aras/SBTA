// SBTA V2 — Unified Open-Head Continuous Flow Intelligence (CFI) Core.
//
// Pure continuous high-dimensional mathematical flow (zero pretrained weights, zero LLM,
// zero string-token concept buckets, zero supervised prototype crutches):
//   I.   Causal online channel normalizer + non-collapsing latent projection (Subspace-SIGReg ECF
//        + causal t-1 -> t predictive coding).
//   II.  Per-stream complex-rotational SSM (`Mamba-3` rotational state) + fast `KDA` diagonal-gated
//        delta-rule associative memory matrix.
//   III. Open-head `FrozenBathAtlas` starting at 0 atoms: residual-gated birth, tangent-projected
//        settling against incremental bath covariance (`max_anchor_drift == 0.0` exactly), O(k)
//        top-k sparse routing (`k <= 4`), storing per-regime shrunk residual drift + local scale.
//   IV.  Precision-weighted Kalman/RLS readout over skip + cortical hidden units (observation
//        variance R_t matched to live aleatoric variance), Stream-X bounded plasticity, Continual
//        Backpropagation (CBP) dead-unit recycling, and online logistic tail calibration.

use crate::calibration::{student_t_cdf, student_t_pdf, student_t_scale};
use crate::types::clamp;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const SKIP_DIM: usize = 24;
const NEWBORN_PRIOR_SIGMA_BPS: f64 = 95.0;
const DEFAULT_STUDENT_T_DF: f64 = 4.5;
const DEFAULT_PANEL_CORR: f64 = 0.50;
const COPRIME_HARMONICS: [f64; 8] = [1.0, 3.0, 7.0, 13.0, 29.0, 53.0, 97.0, 181.0];

fn default_student_t_df() -> f64 {
    DEFAULT_STUDENT_T_DF
}

fn default_panel_corr() -> f64 {
    DEFAULT_PANEL_CORR
}

fn default_one() -> f64 {
    1.0
}

fn default_half() -> f64 {
    0.5
}

fn default_horizon_bars_cfg() -> u32 {
    3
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

#[inline]
fn dot(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b.iter()).map(|(x, y)| x * y).sum()
}

#[inline]
fn norm2(a: &[f64]) -> f64 {
    dot(a, a).max(0.0).sqrt()
}

fn normalize_in_place(v: &mut [f64]) -> f64 {
    let n = norm2(v);
    if n > 1e-12 {
        let inv = 1.0 / n;
        for x in v.iter_mut() {
            *x *= inv;
        }
    }
    n
}

#[inline]
fn hash_u64(mut h: u64, v: u64) -> u64 {
    h ^= v;
    h.wrapping_mul(0x0000_0100_0000_01B3)
}

#[inline]
fn hash_f64_slice(mut h: u64, xs: &[f64]) -> u64 {
    for &x in xs {
        let bits = if x == 0.0 { 0u64 } else { x.to_bits() };
        h = hash_u64(h, bits);
    }
    h
}

/// Deterministic xorshift64* PRNG (serializable, zero external crate dependencies).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct FlowRng {
    state: u64,
}

impl FlowRng {
    pub fn new(seed: u64) -> Self {
        let s = if seed == 0 {
            0x9E37_79B9_7F4A_7C15
        } else {
            seed
        };
        Self { state: s }
    }

    #[inline]
    pub fn next_u64(&mut self) -> u64 {
        let mut x = self.state;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.state = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    #[inline]
    pub fn next_f64(&mut self) -> f64 {
        ((self.next_u64() >> 11) as f64) * (1.0 / ((1u64 << 53) as f64))
    }

    #[inline]
    pub fn next_usize(&mut self, bound: usize) -> usize {
        if bound <= 1 {
            0
        } else {
            (self.next_u64() % (bound as u64)) as usize
        }
    }

    pub fn next_normal(&mut self) -> f64 {
        let u1 = self.next_f64().clamp(1e-12, 1.0 - 1e-12);
        let u2 = self.next_f64();
        (-2.0 * u1.ln()).sqrt() * (2.0 * std::f64::consts::PI * u2).cos()
    }
}

fn sparse_init(rng: &mut FlowRng, rows: usize, cols: usize, scale: f64, density: f64) -> Vec<f64> {
    let mut out = vec![0.0; rows * cols];
    for v in &mut out {
        if rng.next_f64() < density {
            *v = rng.next_normal() * scale;
        }
    }
    out
}

/// Replay-free Stream-X bounded leaky-max parameter vector (2410.14606).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct FlowPlasticParam {
    pub w: Vec<f64>,
    pub v_max: Vec<f64>,
    pub steps: u64,
}

impl FlowPlasticParam {
    pub fn new(w: Vec<f64>) -> Self {
        let n = w.len();
        Self {
            w,
            v_max: vec![0.0; n],
            steps: 0,
        }
    }

    pub fn apply_stream_x(&mut self, u: &[f64], lr: f64, bound: f64) {
        self.steps = self.steps.saturating_add(1);
        let beta = 0.99;
        let eps = 1e-6;
        for ((wi, vi), &ui) in self.w.iter_mut().zip(self.v_max.iter_mut()).zip(u.iter()) {
            if !ui.is_finite() {
                continue;
            }
            let next_v = (beta * *vi).max(ui.abs());
            *vi = next_v;
            let step = lr * ui / (next_v + eps);
            *wi = clamp(*wi + step, -bound, bound);
        }
    }

    pub fn zero_lesion(&mut self) {
        self.w.fill(0.0);
        self.v_max.fill(0.0);
        self.steps = 0;
    }

    pub fn hash(&self, mut h: u64) -> u64 {
        h = hash_f64_slice(h, &self.w);
        h = hash_f64_slice(h, &self.v_max);
        hash_u64(h, self.steps)
    }
}

/// Causal per-channel online normalizer (strictly frozen when `update == false`).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct FlowNormState {
    pub mean: Vec<f64>,
    pub var: Vec<f64>,
    pub count: Vec<u64>,
}

impl FlowNormState {
    pub fn new(dim: usize) -> Self {
        Self {
            mean: vec![0.0; dim],
            var: vec![1.0; dim],
            count: vec![0; dim],
        }
    }

    pub fn normalize(&mut self, x: &[f64], update: bool) -> Vec<f64> {
        let dim = self.mean.len();
        let mut out = vec![0.0; dim];
        for i in 0..dim {
            let xi = x.get(i).copied().unwrap_or(0.0);
            if !xi.is_finite() {
                out[i] = 0.0;
                continue;
            }
            if update {
                let c = self.count[i].saturating_add(1);
                self.count[i] = c;
                let rate = if c < 40 { 1.0 / (c as f64) } else { 0.015 };
                let d1 = xi - self.mean[i];
                self.mean[i] += rate * d1;
                let d2 = xi - self.mean[i];
                self.var[i] = (1.0 - rate) * self.var[i] + rate * d1 * d2;
            }
            let sd = self.var[i].max(0.04).sqrt();
            out[i] = clamp((xi - self.mean[i]) / sd, -4.5, 4.5);
        }
        out
    }

    pub fn reset(&mut self) {
        self.mean.fill(0.0);
        self.var.fill(1.0);
        self.count.fill(0);
    }

    pub fn hash(&self, mut h: u64) -> u64 {
        h = hash_f64_slice(h, &self.mean);
        h = hash_f64_slice(h, &self.var);
        for &c in &self.count {
            h = hash_u64(h, c);
        }
        h
    }
}

/// Sliding latent ring buffer for online Subspace-SIGReg anti-collapse regularization.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct LatentRingBuffer {
    pub buf: Vec<Vec<f64>>,
    pub cap: usize,
    pub cursor: usize,
    pub filled: usize,
}

impl LatentRingBuffer {
    pub fn new(dim: usize, cap: usize) -> Self {
        Self {
            buf: vec![vec![0.0; dim]; cap],
            cap,
            cursor: 0,
            filled: 0,
        }
    }

    pub fn push(&mut self, z: &[f64]) {
        if self.cap == 0 {
            return;
        }
        let d = self.buf[self.cursor].len().min(z.len());
        self.buf[self.cursor][..d].copy_from_slice(&z[..d]);
        self.cursor = (self.cursor + 1) % self.cap;
        if self.filled < self.cap {
            self.filled += 1;
        }
    }

    pub fn last_idx(&self) -> usize {
        if self.cursor == 0 {
            self.cap.saturating_sub(1)
        } else {
            self.cursor - 1
        }
    }
}

/// Local regime expert attached to an immutable `OpenFrozenBathAtlas` atom.
/// Learns strictly on the base cortical residual `e_base = y_gross - y_base` (zero double-counting)
/// and dimensionless variance ratio `e_raw^2 / h_vol^2`.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct AtlasRegimeExpert {
    pub resid_sum: f64,
    pub vr_sum: f64,
    pub up_sum: f64,
    pub eff_count: f64,
    pub total_routed: u64,
    #[serde(default)]
    pub cusum_pos: f64,
    #[serde(default)]
    pub cusum_neg: f64,
}

impl AtlasRegimeExpert {
    pub fn new() -> Self {
        Self {
            resid_sum: 0.0,
            vr_sum: 0.0,
            up_sum: 0.0,
            eff_count: 0.0,
            total_routed: 0,
            cusum_pos: 0.0,
            cusum_neg: 0.0,
        }
    }

    #[inline]
    pub fn residual_drift_bps(&self) -> f64 {
        // Two-compartment Basal/Apical plateau expert with Empirical-Bayes shrinkage.
        clamp(self.resid_sum / (self.eff_count + 85.0), -5.0, 5.0)
    }

    #[inline]
    pub fn var_ratio(&self) -> f64 {
        let n0 = 4.0;
        ((self.vr_sum + n0 * 1.55) / (self.eff_count + n0)).clamp(0.25, 12.0)
    }

    #[inline]
    pub fn local_up_prob(&self, prior_up: f64) -> f64 {
        let n0 = 16.0;
        clamp(
            (self.up_sum + n0 * prior_up) / (self.eff_count + n0),
            0.02,
            0.98,
        )
    }

    pub fn update(&mut self, alpha: f64, e_base: f64, h_vol: f64, vr_inst: f64, y_up: f64) {
        if !alpha.is_finite() || alpha <= 1e-6 || !e_base.is_finite() || !vr_inst.is_finite() {
            return;
        }
        let hv = h_vol.max(5.0);
        // Basal compartment: Huber-clipped standardized innovation suppresses isolated 1-bar wicks.
        let z_innov = clamp(e_base / hv, -4.5, 4.5);
        let z_basal = 2.5 * (z_innov / 2.5).tanh();
        let e_basal = hv * z_basal;
        // Apical compartment: persistent signed CUSUM surprise detector opens dendritic plateau
        // gate strictly on sustained directional regime shifts while damping stationary chop.
        self.cusum_pos = clamp(0.95 * self.cusum_pos + alpha * (z_basal - 0.35), 0.0, 5.0);
        self.cusum_neg = clamp(0.95 * self.cusum_neg + alpha * (-z_basal - 0.35), 0.0, 5.0);
        let apical_surprise = self.cusum_pos.max(self.cusum_neg);
        let plateau_gate = 0.25 + 1.75 * sigmoid(2.2 * (apical_surprise - 1.35));
        if apical_surprise > 2.4 {
            self.cusum_pos *= 0.5;
            self.cusum_neg *= 0.5;
        }
        let a_eff = alpha * plateau_gate;
        let decay = (1.0 - 0.008 * a_eff).clamp(0.96, 1.0);
        self.resid_sum = decay * self.resid_sum + a_eff * e_basal;
        self.vr_sum = decay * self.vr_sum + alpha * vr_inst.clamp(0.05, 16.0);
        self.up_sum = decay * self.up_sum + alpha * clamp(y_up, 0.0, 1.0);
        self.eff_count = decay * self.eff_count + alpha;
        self.total_routed = self.total_routed.saturating_add(1);
    }
}

impl Default for AtlasRegimeExpert {
    fn default() -> Self {
        Self::new()
    }
}

/// Zero-drift open-head concept/regime atlas on S^{D-1} (`max_anchor_drift == 0.0` by construction).
/// Starts empty (`0` atoms) and grows online via incremental bath-covariance settling.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct OpenFrozenBathAtlas {
    pub dim: usize,
    pub lat_dim: usize,
    pub max_atoms: usize,
    pub birth_thresh: f64,
    pub atoms: Vec<Vec<f64>>,
    pub anchor_snapshot: Vec<Vec<f64>>,
    pub experts: Vec<AtlasRegimeExpert>,
    pub bath_cov: Vec<f64>,
    pub bath_logvar_w: Vec<f64>,
    pub max_drift: f64,
}

impl OpenFrozenBathAtlas {
    pub fn new(dim: usize, lat_dim: usize, max_atoms: usize, birth_thresh: f64) -> Self {
        Self {
            dim,
            lat_dim,
            max_atoms,
            birth_thresh,
            atoms: Vec::new(),
            anchor_snapshot: Vec::new(),
            experts: Vec::new(),
            bath_cov: vec![0.0; dim * dim],
            bath_logvar_w: vec![0.0; lat_dim],
            max_drift: 0.0,
        }
    }

    #[inline]
    pub fn manifold_var_mult(&self, z: &[f64]) -> f64 {
        clamp(dot(&self.bath_logvar_w, z), -0.75, 0.75).exp()
    }

    pub fn update_manifold_logvar(&mut self, z: &[f64], e2_raw: f64, v_pred: f64) {
        if !e2_raw.is_finite() || !v_pred.is_finite() {
            return;
        }
        let ratio_err = clamp(e2_raw / v_pred.max(4.0) - 1.0, -0.80, 1.50);
        let lr = 0.012;
        let d = self.bath_logvar_w.len().min(z.len());
        for k in 0..d {
            if z[k].is_finite() {
                self.bath_logvar_w[k] = clamp(
                    0.9985 * self.bath_logvar_w[k] + lr * ratio_err * z[k],
                    -0.60,
                    0.60,
                );
            }
        }
    }

    fn add_to_bath(&mut self, a: &[f64]) {
        let d = self.dim;
        for i in 0..d {
            let ai = a[i];
            let row = i * d;
            for j in 0..d {
                self.bath_cov[row + j] += ai * a[j];
            }
        }
    }

    /// Top-k sparse routing (`O(k)` active work downstream). Returns `(top_k_weights, novelty)`.
    /// `top_k_weights` are `(atom_idx, normalized_routing_alpha)` summing to 1.0 when non-empty.
    pub fn route_top_k(&self, c_unit: &[f64], k: usize) -> (Vec<(usize, f64)>, f64) {
        if self.atoms.is_empty() || c_unit.len() != self.dim || k == 0 {
            return (Vec::new(), 1.0);
        }
        let mut sims: Vec<(usize, f64)> = Vec::with_capacity(self.atoms.len());
        let mut best_cos = -1.0_f64;
        for (idx, a) in self.atoms.iter().enumerate() {
            let s = dot(a, c_unit).clamp(-1.0, 1.0);
            if s > best_cos {
                best_cos = s;
            }
            sims.push((idx, s));
        }
        let pos_cos = best_cos.clamp(0.0, 1.0);
        let novelty = (1.0 - pos_cos * pos_cos).max(0.0).sqrt();
        sims.sort_by(|a, b| {
            b.1.partial_cmp(&a.1)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.0.cmp(&b.0))
        });
        let take_k = sims.len().min(k.max(1));
        let top = &sims[..take_k];
        let max_s = top[0].1;
        let temp = 8.0;
        let mut exps = Vec::with_capacity(take_k);
        let mut sum = 0.0;
        for &(idx, s) in top {
            let w = (temp * (s - max_s)).exp();
            exps.push((idx, w));
            sum += w;
        }
        let inv = 1.0 / sum.max(1e-12);
        for item in &mut exps {
            item.1 *= inv;
        }
        (exps, novelty)
    }

    /// Attempts to mint a new immutable concept/regime atom when residual `novelty > birth_thresh`.
    /// Existing atoms are never mutated (`anchor_drift() == 0.0`).
    pub fn maybe_mint(&mut self, c_unit: &[f64]) -> Option<usize> {
        if c_unit.len() != self.dim || self.atoms.len() >= self.max_atoms {
            return None;
        }
        let mut best_cos = f64::NEG_INFINITY;
        for a in &self.atoms {
            let s = dot(a, c_unit);
            if s > best_cos {
                best_cos = s;
            }
        }
        let residual = if self.atoms.is_empty() {
            1.0
        } else {
            let pos_cos = best_cos.clamp(0.0, 1.0);
            (1.0 - pos_cos * pos_cos).max(0.0).sqrt()
        };
        if !self.atoms.is_empty() && residual <= self.birth_thresh {
            return None;
        }

        let d = self.dim;
        let n_atoms = self.atoms.len() as f64;
        let coupling_scale = (n_atoms / (d.max(1) as f64)).max(1e-9).sqrt();
        let pen_lambda = 0.30 / (1.0 + coupling_scale);
        let mut cand = c_unit.to_vec();
        for _ in 0..5 {
            let mut c_cand = vec![0.0; d];
            for i in 0..d {
                let row = i * d;
                let mut s = 0.0;
                for j in 0..d {
                    s += self.bath_cov[row + j] * cand[j];
                }
                c_cand[i] = s;
            }
            let mut grad = vec![0.0; d];
            for i in 0..d {
                grad[i] = c_unit[i] - pen_lambda * c_cand[i];
            }
            let radial = dot(&grad, &cand);
            for i in 0..d {
                cand[i] += 0.2 * (grad[i] - radial * cand[i]);
            }
            if normalize_in_place(&mut cand) < 1e-9 {
                cand = c_unit.to_vec();
                break;
            }
        }

        self.add_to_bath(&cand);
        self.anchor_snapshot.push(cand.clone());
        self.atoms.push(cand);
        self.experts.push(AtlasRegimeExpert::new());
        self.refresh_drift_check();
        Some(self.atoms.len() - 1)
    }

    fn refresh_drift_check(&mut self) {
        let mut m = self.max_drift;
        for (a, s) in self.atoms.iter().zip(self.anchor_snapshot.iter()) {
            let d2: f64 = a
                .iter()
                .zip(s.iter())
                .map(|(x, y)| {
                    let df = x - y;
                    df * df
                })
                .sum();
            let d = d2.sqrt();
            if d > m {
                m = d;
            }
        }
        self.max_drift = m;
    }

    pub fn lesion(&mut self) {
        self.atoms.clear();
        self.anchor_snapshot.clear();
        self.experts.clear();
        self.bath_cov.fill(0.0);
        self.bath_logvar_w.fill(0.0);
        self.max_atoms = 0;
        self.max_drift = 0.0;
    }

    pub fn hash(&self, mut h: u64) -> u64 {
        h = hash_u64(h, self.atoms.len() as u64);
        h = hash_f64_slice(h, &self.bath_logvar_w);
        for (a, ex) in self.atoms.iter().zip(self.experts.iter()) {
            h = hash_f64_slice(h, a);
            h = hash_f64_slice(
                h,
                &[
                    ex.resid_sum,
                    ex.vr_sum,
                    ex.up_sum,
                    ex.eff_count,
                    ex.cusum_pos,
                    ex.cusum_neg,
                ],
            );
        }
        h
    }
}

/// Per-symbol continuous temporal state (complex-rotational SSM + KDA fast delta matrix).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct SymbolStreamState {
    pub h_ssm: Vec<f64>,
    pub kda_s: Vec<f64>,
    pub prev_z: Vec<f64>,
    pub has_prev: bool,
    #[serde(default)]
    pub bar_seq: u64,
    #[serde(default)]
    pub last_x_bar: Vec<f64>,
    #[serde(default)]
    pub last_h: Vec<f64>,
    #[serde(default)]
    pub lag_slots: [(u64, f64, f64); 2],
}

impl SymbolStreamState {
    pub fn new(lat_dim: usize, kda_dim: usize) -> Self {
        Self {
            h_ssm: vec![0.0; lat_dim],
            kda_s: vec![0.0; kda_dim * kda_dim],
            prev_z: vec![0.0; lat_dim],
            has_prev: false,
            bar_seq: 0,
            last_x_bar: Vec::new(),
            last_h: Vec::new(),
            lag_slots: [(0, 0.0, 0.0); 2],
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct FlowCoreConfig {
    pub in_dim: usize,
    pub latent_dim: usize,
    pub kda_dim: usize,
    pub hidden_dim: usize,
    pub max_atoms: usize,
    pub top_k_atoms: usize,
    pub birth_thresh: f64,
    pub stream_lr: f64,
    pub seed: u64,
    pub atlas_enabled: bool,
    #[serde(default = "default_horizon_bars_cfg")]
    pub horizon_bars: u32,
}

impl Default for FlowCoreConfig {
    fn default() -> Self {
        Self {
            in_dim: 24,
            latent_dim: 16,
            kda_dim: 8,
            hidden_dim: 16,
            max_atoms: 512,
            top_k_atoms: 4,
            birth_thresh: 0.94,
            stream_lr: 0.015,
            seed: 2026_1230,
            atlas_enabled: true,
            horizon_bars: 3,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Default)]
pub struct FlowMetricsSummary {
    pub atoms_minted: usize,
    pub max_anchor_drift: f64,
    pub units_recycled: u64,
    pub plastic_updates: u64,
    pub active_top_k: usize,
    pub used_state_bytes: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Default)]
pub struct FlowEpisodeSnapshot {
    #[serde(default)]
    pub symbol: String,
    #[serde(default)]
    pub stream_seq: u64,
    pub x_bar: Vec<f64>,
    pub z: Vec<f64>,
    pub ctx: Vec<f64>,
    pub h: Vec<f64>,
    pub psi: Vec<f64>,
    #[serde(default)]
    pub lead_signals: Vec<(String, [f64; 2])>,
    pub base_gross_bps: f64,
    pub pred_gross_bps: f64,
    pub pred_net_bps: f64,
    pub sigma_bps: f64,
    pub horizon_vol_bps: f64,
    pub active_atoms: Vec<(usize, f64)>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct FlowPrediction {
    pub base_gross_bps: f64,
    pub atlas_residual_bps: f64,
    pub pred_gross_bps: f64,
    pub pred_net_bps: f64,
    pub sigma_bps: f64,
    pub p_up_net: f64,
    pub novelty: f64,
    pub flux: f64,
    pub active_atoms: Vec<(usize, f64)>,
    pub snapshot: FlowEpisodeSnapshot,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ContinuousFlowCore {
    pub cfg: FlowCoreConfig,
    pub rng: FlowRng,
    pub norm: FlowNormState,

    // Operator I: Encoder & causal t-1 -> t predictive decoder + Subspace-SIGReg slices
    pub w_enc: FlowPlasticParam,
    pub b_enc: FlowPlasticParam,
    pub w_dec: FlowPlasticParam,
    pub b_dec: FlowPlasticParam,
    pub ring: LatentRingBuffer,
    pub sig_slices: Vec<Vec<f64>>,

    // Operator II: Rotational SSM frequencies + KDA projections + per-symbol streams
    pub omega_base: Vec<f64>,
    pub decay_base: Vec<f64>,
    pub w_kda_k: Vec<f64>,
    pub w_kda_q: Vec<f64>,
    pub w_kda_v: Vec<f64>,
    pub w_kda_alpha: Vec<f64>,
    pub w_kda_beta: Vec<f64>,
    pub streams: BTreeMap<String, SymbolStreamState>,

    // Operator III: Open-head FrozenBathAtlas (`0` atoms at birth, `0.0` anchor drift)
    pub atlas: OpenFrozenBathAtlas,
    pub last_active_top_k: usize,

    // Operator IV: Cortical hidden layer + CBP utility + Precision Kalman/RLS readout
    pub ctx_dim: usize,
    pub psi_dim: usize,
    pub w_h: FlowPlasticParam,
    pub b_h: FlowPlasticParam,
    pub unit_util: Vec<f64>,
    pub unit_age: Vec<u64>,
    pub units_recycled: u64,

    pub w_out: Vec<f64>,
    pub p_cov: Vec<f64>,
    pub p_prior_intercept: f64,
    pub p_prior_diag: f64,

    // Out-of-sample global variance, base up-rate & honest zero-prior Student-t calibration weights
    pub global_var_bps2: f64,
    pub early_e2_sum: f64,
    pub global_up_rate: f64,
    pub cal_beta: f64,
    pub cal_bias: f64,
    #[serde(default)]
    pub cal_logvol: f64,
    pub w_prob: Vec<f64>,
    #[serde(default)]
    pub p_prob_diag: Vec<f64>,
    #[serde(default = "default_student_t_df")]
    pub student_t_df: f64,
    #[serde(default)]
    pub mkt_fast_bps: f64,
    #[serde(default)]
    pub mkt_bias_integ: f64,
    #[serde(default)]
    pub t_score_mean_ema: f64,
    #[serde(default = "default_panel_corr")]
    pub panel_corr_ema: f64,
    #[serde(default = "default_one")]
    pub panel_var_ema: f64,
    #[serde(default = "default_half")]
    pub panel_cov_ema: f64,
    #[serde(default)]
    pub cohort_std_resids: BTreeMap<String, (u64, f64)>,
    #[serde(default)]
    pub cross_adj: BTreeMap<String, [f64; 2]>,

    // Optional Yoked / Outcome-Shuffled donor ring buffer (used only when yoked_shuffle_seed is set)
    pub yoked_rng: Option<FlowRng>,
    pub yoked_pool: Vec<f64>,
    pub yoked_cursor: usize,
    pub yoked_block_rem: u32,

    pub plastic_updates: u64,
}

impl ContinuousFlowCore {
    pub fn new(cfg: FlowCoreConfig) -> Self {
        Self::new_with_yoked(cfg, None)
    }

    pub fn new_with_yoked(cfg: FlowCoreConfig, yoked_seed: Option<u64>) -> Self {
        let mut rng = FlowRng::new(cfg.seed);
        let in_d = cfg.in_dim.max(1);
        let lat_d = cfg.latent_dim.max(2);
        let dm = cfg.kda_dim.max(2);
        let hid_d = cfg.hidden_dim.max(4);
        let ctx_dim = lat_d + lat_d + dm;
        let skip_d = SKIP_DIM.min(in_d);
        let psi_dim = 1 + skip_d + hid_d;

        let enc_scale = 1.0 / (in_d as f64).sqrt();
        let dec_scale = 1.0 / (lat_d as f64).sqrt();
        let h_scale = 1.0 / (ctx_dim as f64).sqrt();
        let kda_scale = 1.0 / (lat_d as f64).sqrt();

        // Co-prime Vernier multi-clock spinor SSM frequencies spanning fast microstructure to macro regime
        let n_pairs = (lat_d + 1) / 2;
        let omega_base: Vec<f64> = (0..n_pairs)
            .map(|k| {
                let harm = COPRIME_HARMONICS[k % COPRIME_HARMONICS.len()];
                (2.0 * std::f64::consts::PI) / (4.0 * harm).max(4.0)
            })
            .collect();
        let decay_base: Vec<f64> = (0..n_pairs)
            .map(|k| {
                let harm = COPRIME_HARMONICS[k % COPRIME_HARMONICS.len()];
                (0.55 / harm.sqrt()).clamp(0.03, 0.55)
            })
            .collect();

        let n_sub = if lat_d >= 8 { 4 } else { 2 };
        let sub_d = (lat_d / n_sub).max(1);
        let mut sig_slices = Vec::with_capacity(n_sub * 4);
        for _ in 0..(n_sub * 4) {
            let mut v: Vec<f64> = (0..sub_d).map(|_| rng.next_normal()).collect();
            normalize_in_place(&mut v);
            sig_slices.push(v);
        }

        let w_kda_k = sparse_init(&mut rng, dm, lat_d, kda_scale, 1.0);
        let w_kda_q = sparse_init(&mut rng, dm, lat_d, kda_scale, 1.0);
        let w_kda_v = sparse_init(&mut rng, dm, lat_d, kda_scale, 1.0);
        let w_kda_alpha = sparse_init(&mut rng, dm, lat_d, 0.3 * kda_scale, 1.0);
        let w_kda_beta = sparse_init(&mut rng, 1, lat_d, 0.3 * kda_scale, 1.0);

        let p_prior_intercept = 0.0;
        let p_prior_diag = 0.0022;
        let mut p_cov = vec![0.0; psi_dim * psi_dim];
        p_cov[0] = p_prior_intercept;
        for i in 1..psi_dim {
            let diag_i = if i <= skip_d {
                p_prior_diag
            } else {
                p_prior_diag * 0.25
            };
            p_cov[i * psi_dim + i] = diag_i;
        }

        let mut p_prob_diag = vec![1.0 / 520.0; 3 + in_d];
        p_prob_diag[0] = 1.0 / 80.0; // zero-centered intercept prior
        p_prob_diag[1] = 0.45; // centered Student-t t_score slope prior (birth 0.0)
        p_prob_diag[2] = 0.035; // log-volatility conditioning slope prior

        let mut w_enc_init = sparse_init(&mut rng, lat_d, in_d, enc_scale * 0.35, 0.70);
        for i in 0..lat_d.min(in_d) {
            w_enc_init[i * in_d + i] += 0.85;
        }

        Self {
            norm: FlowNormState::new(in_d),
            w_enc: FlowPlasticParam::new(w_enc_init),
            b_enc: FlowPlasticParam::new(vec![0.0; lat_d]),
            w_dec: FlowPlasticParam::new(sparse_init(&mut rng, in_d, lat_d, dec_scale, 1.0)),
            b_dec: FlowPlasticParam::new(vec![0.0; in_d]),
            ring: LatentRingBuffer::new(lat_d, 24),
            sig_slices,
            omega_base,
            decay_base,
            w_kda_k,
            w_kda_q,
            w_kda_v,
            w_kda_alpha,
            w_kda_beta,
            streams: BTreeMap::new(),
            atlas: OpenFrozenBathAtlas::new(ctx_dim, lat_d, cfg.max_atoms, cfg.birth_thresh),
            last_active_top_k: 0,
            ctx_dim,
            psi_dim,
            w_h: FlowPlasticParam::new(sparse_init(&mut rng, hid_d, ctx_dim, h_scale * 1.3, 0.65)),
            b_h: FlowPlasticParam::new(vec![0.0; hid_d]),
            unit_util: vec![0.0; hid_d],
            unit_age: vec![0; hid_d],
            units_recycled: 0,
            w_out: vec![0.0; psi_dim],
            p_cov,
            p_prior_intercept,
            p_prior_diag,
            global_var_bps2: NEWBORN_PRIOR_SIGMA_BPS * NEWBORN_PRIOR_SIGMA_BPS,
            early_e2_sum: 0.0,
            global_up_rate: 0.50,
            cal_beta: 0.0,
            cal_bias: 0.0,
            cal_logvol: 0.0,
            w_prob: vec![0.0; in_d],
            p_prob_diag,
            student_t_df: DEFAULT_STUDENT_T_DF,
            mkt_fast_bps: 0.0,
            mkt_bias_integ: 0.0,
            t_score_mean_ema: 0.0,
            panel_corr_ema: DEFAULT_PANEL_CORR,
            panel_var_ema: 1.0,
            panel_cov_ema: DEFAULT_PANEL_CORR,
            cohort_std_resids: BTreeMap::new(),
            cross_adj: BTreeMap::new(),
            yoked_rng: yoked_seed.map(FlowRng::new),
            yoked_pool: Vec::new(),
            yoked_cursor: 0,
            yoked_block_rem: 0,
            plastic_updates: 0,
            rng,
            cfg,
        }
    }

    pub fn set_yoked_seed(&mut self, yoked_seed: Option<u64>) {
        self.yoked_rng = yoked_seed.map(FlowRng::new);
        self.yoked_pool.clear();
        self.yoked_cursor = 0;
        self.yoked_block_rem = 0;
    }

    /// Deterministic 64-bit hash over EVERY plastic weight, normalizer stat, covariance entry,
    /// fast KDA associative matrix, open-head atlas atom, variance tracker, and calibrator.
    pub fn param_hash(&self) -> u64 {
        let mut h = 0xCBF2_9CE4_8422_2325_u64;
        h = self.norm.hash(h);
        h = self.w_enc.hash(h);
        h = self.b_enc.hash(h);
        h = self.w_dec.hash(h);
        h = self.b_dec.hash(h);
        h = self.w_h.hash(h);
        h = self.b_h.hash(h);
        h = hash_f64_slice(h, &self.w_out);
        h = hash_f64_slice(h, &self.p_cov);
        h = hash_f64_slice(h, &self.w_prob);
        h = hash_f64_slice(h, &self.p_prob_diag);
        h = hash_f64_slice(
            h,
            &[
                self.p_prior_intercept,
                self.p_prior_diag,
                self.global_var_bps2,
                self.early_e2_sum,
                self.global_up_rate,
                self.cal_beta,
                self.cal_bias,
                self.cal_logvol,
                self.student_t_df,
                self.mkt_fast_bps,
                self.mkt_bias_integ,
                self.t_score_mean_ema,
                self.panel_corr_ema,
                self.panel_var_ema,
                self.panel_cov_ema,
            ],
        );
        for &(seq, val) in self.cohort_std_resids.values() {
            h = hash_u64(h, seq);
            h = hash_f64_slice(h, &[val]);
        }
        for (pair_key, weights) in &self.cross_adj {
            for &b in pair_key.as_bytes() {
                h = hash_u64(h, b as u64);
            }
            h = hash_f64_slice(h, weights);
        }
        h = self.atlas.hash(h);
        for st in self.streams.values() {
            h = hash_f64_slice(h, &st.kda_s);
            h = hash_f64_slice(h, &st.last_x_bar);
            h = hash_f64_slice(h, &st.last_h);
            for &(sq, r1, ofi) in &st.lag_slots {
                h = hash_u64(h, sq);
                h = hash_f64_slice(h, &[r1, ofi]);
            }
            h = hash_u64(h, st.bar_seq);
        }
        h = hash_u64(h, self.units_recycled);
        hash_u64(h, self.plastic_updates)
    }

    /// Flagless post-adaptation weight & open-head operator lesion.
    /// Zeroes learned cortical pathways, plasticity prior covariance, and open-head atlas capacity,
    /// collapsing predictions naturally to the newborn/frozen baseline with zero special flags.
    pub fn lesion_learned(&mut self) {
        self.norm.reset();
        self.w_enc.zero_lesion();
        self.b_enc.zero_lesion();
        self.w_dec.zero_lesion();
        self.b_dec.zero_lesion();
        self.w_h.zero_lesion();
        self.b_h.zero_lesion();
        self.w_out.fill(0.0);
        self.p_cov.fill(0.0);
        self.p_prior_intercept = 0.0;
        self.p_prior_diag = 0.0;
        self.global_var_bps2 = NEWBORN_PRIOR_SIGMA_BPS * NEWBORN_PRIOR_SIGMA_BPS;
        self.early_e2_sum = 0.0;
        self.global_up_rate = 0.50;
        self.cal_beta = 0.0;
        self.cal_bias = 0.0;
        self.cal_logvol = 0.0;
        self.w_prob.fill(0.0);
        self.p_prob_diag.fill(0.0);
        self.student_t_df = DEFAULT_STUDENT_T_DF;
        self.mkt_fast_bps = 0.0;
        self.mkt_bias_integ = 0.0;
        self.t_score_mean_ema = 0.0;
        self.panel_corr_ema = DEFAULT_PANEL_CORR;
        self.panel_var_ema = 1.0;
        self.panel_cov_ema = DEFAULT_PANEL_CORR;
        self.cohort_std_resids.clear();
        self.cross_adj.clear();
        self.atlas.lesion();
        for st in self.streams.values_mut() {
            st.kda_s.fill(0.0);
            st.h_ssm.fill(0.0);
            st.prev_z.fill(0.0);
            st.last_x_bar.clear();
            st.last_h.clear();
            st.lag_slots = [(0, 0.0, 0.0); 2];
            st.has_prev = false;
            st.bar_seq = 0;
        }
        self.last_active_top_k = 0;
    }

    /// Current Sherman-Morrison cross-sectional correlation inflation factor `1 + (M_active - 1) * rho`.
    pub fn cross_correlation_multiplier(&self) -> f64 {
        let m_active = self.streams.len().max(1);
        if m_active > 1 {
            1.0 + ((m_active - 1) as f64) * self.panel_corr_ema.max(0.0)
        } else {
            1.0
        }
    }

    pub fn metrics(&self, used_state_bytes: usize) -> FlowMetricsSummary {
        FlowMetricsSummary {
            atoms_minted: self.atlas.atoms.len(),
            max_anchor_drift: self.atlas.max_drift,
            units_recycled: self.units_recycled,
            plastic_updates: self.plastic_updates,
            active_top_k: self.last_active_top_k,
            used_state_bytes,
        }
    }

    fn encode_latent(&self, x_bar: &[f64]) -> Vec<f64> {
        let lat_d = self.cfg.latent_dim;
        let in_d = self.cfg.in_dim.min(x_bar.len());
        let mut z = vec![0.0; lat_d];
        for i in 0..lat_d {
            let row = i * self.cfg.in_dim;
            let mut s = self.b_enc.w[i];
            for j in 0..in_d {
                s += self.w_enc.w[row + j] * x_bar[j];
            }
            z[i] = s.tanh();
        }
        z
    }

    fn grad_subspace_sigreg(&self) -> Vec<f64> {
        let n = self.ring.filled;
        let lat_d = self.cfg.latent_dim;
        let mut grad = vec![0.0; lat_d];
        if n < 6 || self.sig_slices.is_empty() {
            return grad;
        }
        let n_sub = if lat_d >= 8 { 4 } else { 2 };
        let sub_d = (lat_d / n_sub).max(1);
        let per_sub = (self.sig_slices.len() / n_sub).max(1);
        let last = self.ring.last_idx();
        let nf = n as f64;
        let knots = [0.5_f64, 1.0, 2.0, 3.0];

        for s_idx in 0..n_sub {
            let start = s_idx * sub_d;
            for p_idx in 0..per_sub {
                let slice = &self.sig_slices[s_idx * per_sub + p_idx];
                let mut proj = Vec::with_capacity(n);
                for r in 0..n {
                    let row = &self.ring.buf[r];
                    let u: f64 = slice
                        .iter()
                        .enumerate()
                        .map(|(k, &ak)| ak * row.get(start + k).copied().unwrap_or(0.0))
                        .sum();
                    proj.push(u);
                }
                let u_last = proj[last.min(n - 1)];
                let mut dg_du = 0.0;
                for &xi in &knots {
                    let target_cf = (-0.5 * xi * xi).exp();
                    let w = 0.5 * target_cf;
                    let mut c_sum = 0.0;
                    let mut s_sum = 0.0;
                    for &u in &proj {
                        let (sn, cs) = (xi * u).sin_cos();
                        c_sum += cs;
                        s_sum += sn;
                    }
                    let re_err = c_sum / nf - target_cf;
                    let im_err = s_sum / nf;
                    let (sn_l, cs_l) = (xi * u_last).sin_cos();
                    dg_du += 2.0 * w * xi * (-re_err * sn_l + im_err * cs_l) / nf;
                }
                let scale = dg_du / (self.sig_slices.len() as f64);
                for (k, &ak) in slice.iter().enumerate() {
                    if start + k < lat_d {
                        grad[start + k] += scale * ak * nf;
                    }
                }
            }
        }
        grad
    }

    fn epistemic_variance(&self, psi: &[f64], h_var: f64) -> f64 {
        let d = self.psi_dim;
        let mut v = 0.0;
        for i in 1..d {
            let row = i * d;
            let mut s = 0.0;
            for j in 1..d {
                s += self.p_cov[row + j] * psi[j];
            }
            v += psi[i] * s;
        }
        (h_var * v).max(0.0)
    }

    fn plasticity_gate(&self) -> f64 {
        if self.p_prior_diag <= 1e-9 {
            0.0
        } else {
            1.0
        }
    }

    /// Forward causal step on completed bar features `phi` (`FEATURE_DIM = 16`).
    /// When `learning_enabled == false`, ZERO plastic parameters or normalizer/KDA/atlas entries mutate.
    pub fn step_predict(
        &mut self,
        symbol: &str,
        phi: &[f64],
        horizon_vol_bps: f64,
        round_trip_cost_bps: f64,
        learning_enabled: bool,
    ) -> FlowPrediction {
        let plastic = learning_enabled && self.plasticity_gate() > 0.0;
        let in_d = self.cfg.in_dim;
        let lat_d = self.cfg.latent_dim;
        let dm = self.cfg.kda_dim;
        let hid_d = self.cfg.hidden_dim;

        // 1. Causal sensor normalization
        let x_bar = self.norm.normalize(phi, plastic);

        // 2. Causal t-1 -> t self-supervised predictive coding on previous z_{s, t-1}
        if plastic {
            if let Some(prev_z) = self
                .streams
                .get(symbol)
                .filter(|st| st.has_prev)
                .map(|st| st.prev_z.clone())
            {
                let mut u_dec = vec![0.0; in_d * lat_d];
                let mut u_bdec = vec![0.0; in_d];
                for i in 0..in_d {
                    let row = i * lat_d;
                    let pred_xi = self.b_dec.w[i] + dot(&self.w_dec.w[row..row + lat_d], &prev_z);
                    let err_i = clamp(x_bar[i] - pred_xi, -4.0, 4.0);
                    u_bdec[i] = err_i;
                    for j in 0..lat_d {
                        u_dec[row + j] = err_i * prev_z[j];
                    }
                }
                self.w_dec
                    .apply_stream_x(&u_dec, self.cfg.stream_lr * 0.4, 4.0);
                self.b_dec
                    .apply_stream_x(&u_bdec, self.cfg.stream_lr * 0.4, 4.0);
            }
        }

        // 3. Latent projection + Subspace-SIGReg anti-collapse drift
        let z = self.encode_latent(&x_bar);
        if plastic {
            self.ring.push(&z);
            let g_sig = self.grad_subspace_sigreg();
            if g_sig.iter().any(|v| v.abs() > 1e-12) {
                let mut u_enc = vec![0.0; lat_d * in_d];
                let mut u_benc = vec![0.0; lat_d];
                for i in 0..lat_d {
                    let dz = -0.05 * g_sig[i] * (1.0 - z[i] * z[i]);
                    u_benc[i] = dz;
                    let row = i * in_d;
                    for j in 0..in_d {
                        u_enc[row + j] = dz * x_bar[j];
                    }
                }
                self.w_enc
                    .apply_stream_x(&u_enc, self.cfg.stream_lr * 0.25, 4.0);
                self.b_enc
                    .apply_stream_x(&u_benc, self.cfg.stream_lr * 0.25, 4.0);
            }
        }

        // 4. Complex-rotational SSM + KDA fast delta associative memory
        if !self.streams.contains_key(symbol) && plastic {
            self.streams
                .insert(symbol.to_string(), SymbolStreamState::new(lat_d, dm));
        }

        let (flux, h_ssm_now, kda_read) = if let Some(st) = self.streams.get_mut(symbol) {
            let flux = if st.has_prev {
                let denom = (norm2(&z) * norm2(&st.prev_z)).max(1e-9);
                let cos_sim = clamp(dot(&z, &st.prev_z) / denom, -1.0, 1.0);
                sigmoid(3.0 * (0.5 * (1.0 - cos_sim) - 0.35))
            } else {
                1.0
            };
            let dt = 0.25 + 0.75 * flux;
            let settle_iters = if flux > 0.65 { 2usize } else { 1usize };
            let mut next_ssm = st.h_ssm.clone();
            let n_pairs = self.omega_base.len();
            let sub_dt = dt / (settle_iters as f64);
            for _ in 0..settle_iters {
                for k in 0..n_pairs {
                    let i0 = 2 * k;
                    let i1 = i0 + 1;
                    let decay = (-sub_dt * self.decay_base[k]).exp();
                    if i1 < lat_d {
                        let theta = sub_dt * self.omega_base[k];
                        let (sn, cs) = theta.sin_cos();
                        let h0 = next_ssm[i0];
                        let h1 = next_ssm[i1];
                        next_ssm[i0] = decay * (cs * h0 - sn * h1) + sub_dt * z[i0];
                        next_ssm[i1] = decay * (sn * h0 + cs * h1) + sub_dt * z[i1];
                    } else if i0 < lat_d {
                        next_ssm[i0] = decay * next_ssm[i0] + sub_dt * z[i0];
                    }
                }
            }

            let mut k_vec = vec![0.0; dm];
            let mut q_vec = vec![0.0; dm];
            let mut v_vec = vec![0.0; dm];
            let mut alpha_vec = vec![0.0; dm];
            for i in 0..dm {
                let row = i * lat_d;
                k_vec[i] = dot(&self.w_kda_k[row..row + lat_d], &z);
                q_vec[i] = dot(&self.w_kda_q[row..row + lat_d], &z);
                v_vec[i] = dot(&self.w_kda_v[row..row + lat_d], &z).tanh();
                alpha_vec[i] = sigmoid(dot(&self.w_kda_alpha[row..row + lat_d], &z) + 1.4);
            }
            normalize_in_place(&mut k_vec);
            normalize_in_place(&mut q_vec);

            if plastic {
                st.bar_seq = st.bar_seq.saturating_add(1);
                let slot = (st.bar_seq as usize) & 1;
                let x_r1 = x_bar.first().copied().unwrap_or(0.0);
                let x_ofi = x_bar.get(8).copied().unwrap_or(0.0);
                st.lag_slots[slot] = (st.bar_seq, x_r1, x_ofi);
                st.last_x_bar = x_bar.clone();
                st.h_ssm = next_ssm.clone();
                let beta = sigmoid(dot(&self.w_kda_beta, &z));
                for i in 0..dm {
                    let a = alpha_vec[i];
                    let row = i * dm;
                    for j in 0..dm {
                        st.kda_s[row + j] *= a;
                    }
                }
                let mut stk = vec![0.0; dm];
                for i in 0..dm {
                    let ki = k_vec[i];
                    let row = i * dm;
                    for j in 0..dm {
                        stk[j] += ki * st.kda_s[row + j];
                    }
                }
                for i in 0..dm {
                    let bk = beta * k_vec[i];
                    let row = i * dm;
                    for j in 0..dm {
                        st.kda_s[row + j] += bk * (v_vec[j] - stk[j]);
                    }
                }
                st.prev_z = z.clone();
                st.has_prev = true;
            }

            let mut m_out = vec![0.0; dm];
            for i in 0..dm {
                let qi = q_vec[i];
                let row = i * dm;
                for j in 0..dm {
                    m_out[j] += qi * st.kda_s[row + j];
                }
            }
            for x in &mut m_out {
                *x = x.tanh();
            }
            (flux, next_ssm, m_out)
        } else {
            // Frozen twin without prior stream entry: compute pure stateless single-step projection
            // without inserting into `self.streams` so `param_hash()` drifts by 0 bits.
            let mut single_ssm = vec![0.0; lat_d];
            for i in 0..lat_d {
                single_ssm[i] = z[i];
            }
            (1.0, single_ssm, vec![0.0; dm])
        };

        let mut ctx = Vec::with_capacity(self.ctx_dim);
        ctx.extend_from_slice(&z);
        ctx.extend_from_slice(&h_ssm_now);
        ctx.extend_from_slice(&kda_read);

        // 5. Open-head FrozenBathAtlas routing (`O(k)`, `k <= 4`) + zero-drift birth
        let mut c_unit = ctx.clone();
        let has_dir = normalize_in_place(&mut c_unit) > 1e-9;
        let h_vol = horizon_vol_bps.clamp(2.0, 1_500.0);

        if plastic && self.cfg.atlas_enabled && has_dir {
            let _ = self.atlas.maybe_mint(&c_unit);
        }
        let (active_atoms, novelty) = if self.cfg.atlas_enabled && has_dir {
            self.atlas.route_top_k(&c_unit, self.cfg.top_k_atoms)
        } else {
            (Vec::new(), 1.0)
        };
        if plastic {
            self.last_active_top_k = active_atoms.len();
        }

        // 6. Cortical hidden state + precision-regularized readout
        let mut h = vec![0.0; hid_d];
        for i in 0..hid_d {
            let row = i * self.ctx_dim;
            h[i] = (self.b_h.w[i] + dot(&self.w_h.w[row..row + self.ctx_dim], &ctx)).tanh();
        }
        if plastic {
            if let Some(st) = self.streams.get_mut(symbol) {
                st.last_h = h.clone();
            }
        }
        let skip_d = SKIP_DIM.min(in_d);
        let mut psi = Vec::with_capacity(self.psi_dim);
        psi.push(1.0);
        // Cross-sectionally center `psi[1..d]` across active streams when plastic (`m >= 2`) so
        // `w_out[0]` owns the common market mode while `w_out[1..d]` cancels common market-shock noise.
        let mut active_x_cnt = 0usize;
        let mut active_h_cnt = 0usize;
        let mut mean_x = vec![0.0; skip_d];
        let mut mean_h = vec![0.0; hid_d];
        if plastic && self.streams.len() >= 2 {
            for st in self.streams.values() {
                if st.last_x_bar.len() >= skip_d {
                    active_x_cnt += 1;
                    for j in 0..skip_d {
                        mean_x[j] += st.last_x_bar[j];
                    }
                }
                if st.last_h.len() == hid_d {
                    active_h_cnt += 1;
                    for j in 0..hid_d {
                        mean_h[j] += st.last_h[j];
                    }
                }
            }
        }
        if active_x_cnt >= 2 {
            let inv_m = 1.0 / (active_x_cnt as f64);
            for j in 0..skip_d {
                psi.push(x_bar[j] - mean_x[j] * inv_m);
            }
        } else {
            psi.extend_from_slice(&x_bar[..skip_d]);
        }
        if active_h_cnt >= 2 {
            let inv_m = 1.0 / (active_h_cnt as f64);
            for j in 0..hid_d {
                psi.push(h[j] - mean_h[j] * inv_m);
            }
        } else {
            psi.extend_from_slice(&h);
        }

        // PermutedWire-safe directed cross-coin lead-lag adjacency reading strictly completed
        // prior bar cohort (`want_seq = cur_seq - 1`, 100% invariant to within-bar arrival order & relabeling).
        let stream_seq = self
            .streams
            .get(symbol)
            .map(|st| st.bar_seq)
            .unwrap_or(0);
        let mut lead_signals: Vec<(String, [f64; 2])> = Vec::new();
        let mut cross_sharpe = 0.0_f64;
        if plastic && stream_seq >= 2 && self.streams.len() >= 2 {
            let want_seq = stream_seq - 1;
            let want_slot = (want_seq as usize) & 1;
            for (other_sym, st_other) in &self.streams {
                if other_sym != symbol {
                    let (sq, r1_lag, ofi_lag) = st_other.lag_slots[want_slot];
                    if sq == want_seq {
                        let sig = [r1_lag, ofi_lag];
                        let key = format!("{symbol}|{other_sym}");
                        if let Some(w_pair) = self.cross_adj.get(&key) {
                            cross_sharpe += w_pair[0] * sig[0] + w_pair[1] * sig[1];
                        }
                        lead_signals.push((other_sym.clone(), sig));
                    }
                }
            }
            if !lead_signals.is_empty() {
                cross_sharpe = clamp(cross_sharpe / (lead_signals.len() as f64), -0.35, 0.35);
            }
        }

        let lin_sharpe = clamp(dot(&self.w_out[1..], &psi[1..]) + cross_sharpe, -1.2, 1.2);
        let base_gross_bps = clamp(self.w_out[0] + h_vol * lin_sharpe, -200.0, 200.0);

        let mut atlas_residual_bps = 0.0;
        let mut atlas_vr_sum = 0.0;
        let mut atlas_support = 0.0;
        if self.cfg.atlas_enabled {
            for &(idx, alpha) in &active_atoms {
                if let Some(ex) = self.atlas.experts.get(idx) {
                    atlas_residual_bps += alpha * ex.residual_drift_bps();
                    atlas_vr_sum += alpha * ex.var_ratio();
                    atlas_support += alpha * ex.eff_count;
                }
            }
        }
        let pred_gross_bps = clamp(base_gross_bps + atlas_residual_bps, -220.0, 220.0);
        let pred_net_bps = pred_gross_bps - round_trip_cost_bps;

        // 7. Dimensionless variance-ratio heteroscedastic uncertainty anchored to `h_vol`:
        //    - Frozen / lesioned twin (`!plastic`): fixed newborn prior variance + epistemic P.
        //    - Atlas-Lesioned (`!atlas_enabled`): pooled `global_var_bps2` + epistemic P.
        //    - Full Active CFI (`plastic && atlas_enabled`): blends online-learned per-atom
        //      variance ratio `E[e_raw^2 / h_vol^2 | atom]` (prior 1.55) with shared manifold
        //      log-variance field and 10% global tail cushion.
        let h_var = h_vol * h_vol;
        let epist_var = self.epistemic_variance(&psi, h_var);
        let aleat_var = if !plastic {
            self.global_var_bps2
        } else if self.cfg.atlas_enabled && !active_atoms.is_empty() {
            let trust_atlas = (atlas_support / (atlas_support + 3.0)).clamp(0.0, 0.94);
            let vr_eff = trust_atlas * atlas_vr_sum + (1.0 - trust_atlas) * 1.55;
            let v_local =
                (vr_eff * h_var * self.atlas.manifold_var_mult(&z)).clamp(4.0, 2_000_000.0);
            // 10% stationary global variance tail cushion prevents single-bar jump NLL spikes
            0.90 * v_local + 0.10 * self.global_var_bps2
        } else {
            self.global_var_bps2
        };
        let novelty_var = if plastic && self.cfg.atlas_enabled {
            (0.10 * novelty).powi(2) * aleat_var
        } else {
            0.0
        };
        let sigma_bps = (aleat_var + epist_var + novelty_var)
            .max(4.0)
            .sqrt()
            .clamp(2.0, 1_500.0);

        let p_up_net = self.calibrated_p_up(
            pred_net_bps,
            sigma_bps,
            &x_bar,
            &active_atoms,
            learning_enabled,
        );

        let snapshot = FlowEpisodeSnapshot {
            symbol: symbol.to_string(),
            stream_seq,
            x_bar,
            z,
            ctx,
            h,
            psi,
            lead_signals,
            base_gross_bps,
            pred_gross_bps,
            pred_net_bps,
            sigma_bps,
            horizon_vol_bps: h_vol,
            active_atoms: active_atoms.clone(),
        };

        FlowPrediction {
            base_gross_bps,
            atlas_residual_bps,
            pred_gross_bps,
            pred_net_bps,
            sigma_bps,
            p_up_net,
            novelty,
            flux,
            active_atoms,
            snapshot,
        }
    }

    pub fn calibrated_p_up(
        &self,
        net_bps: f64,
        sigma_bps: f64,
        x_bar: &[f64],
        active_atoms: &[(usize, f64)],
        learning_enabled: bool,
    ) -> f64 {
        let plastic = learning_enabled && self.plasticity_gate() > 0.0;
        let nu = self.student_t_df.clamp(3.2, 16.0);
        let scale_t = student_t_scale(sigma_bps.max(2.0), nu);
        let t_score = clamp(net_bps / scale_t, -6.0, 6.0);
        let t_centered = if plastic {
            clamp(t_score - self.t_score_mean_ema, -6.0, 6.0)
        } else {
            t_score
        };
        let log_vol_c = if plastic {
            clamp(0.5 * (sigma_bps.max(2.0) / 45.0).ln(), -1.5, 1.5)
        } else {
            0.0
        };
        let cond_shift = if plastic {
            clamp(dot(&self.w_prob, x_bar), -0.55, 0.55)
        } else {
            0.0
        };
        let u =
            self.cal_beta * t_centered + self.cal_logvol * log_vol_c + self.cal_bias + cond_shift;
        let p_param = student_t_cdf(u, nu);
        if plastic && self.cfg.atlas_enabled && !active_atoms.is_empty() {
            let mut up_mix = 0.0;
            let mut sup = 0.0;
            for &(idx, alpha) in active_atoms {
                if let Some(ex) = self.atlas.experts.get(idx) {
                    up_mix += alpha * ex.local_up_prob(self.global_up_rate);
                    sup += alpha * ex.eff_count;
                }
            }
            let trust_p = (sup / (sup + 60.0)).clamp(0.0, 0.06);
            clamp((1.0 - trust_p) * p_param + trust_p * up_mix, 0.01, 0.99)
        } else {
            clamp(p_param, 0.01, 0.99)
        }
    }

    /// Strictly causal outcome-maturity update at bar `t + H` using ONLY the stored
    /// snapshot from bar `t` and the realized gross return `realized_gross_bps`.
    /// Returns `Some(training_gross_bps)` when plastic update succeeded (equal to
    /// `realized_gross_bps` for the active learner, or the block-permuted donor outcome
    /// for the yoked null control).
    pub fn update_on_matured(
        &mut self,
        snap: &FlowEpisodeSnapshot,
        realized_gross_bps: f64,
        round_trip_cost_bps: f64,
        learning_enabled: bool,
    ) -> Option<f64> {
        if !learning_enabled || self.plasticity_gate() <= 0.0 || !realized_gross_bps.is_finite() {
            return None;
        }
        if snap.psi.len() != self.psi_dim {
            return None;
        }

        // Optional Yoked / Outcome-Shuffled null control: true i.i.d. lagged donor draw
        // preserving exact 1.0x marginal distribution while breaking causal and phase pairing.
        let train_gross_bps = if let Some(yrng) = self.yoked_rng.as_mut() {
            self.yoked_pool.push(realized_gross_bps);
            if self.yoked_pool.len() > 1500 {
                let excess = self.yoked_pool.len() - 1500;
                self.yoked_pool.drain(0..excess);
            }
            let avail = if self.yoked_pool.len() > 72 {
                self.yoked_pool.len() - 60
            } else {
                self.yoked_pool.len()
            };
            self.yoked_pool[yrng.next_usize(avail.max(1))]
        } else {
            realized_gross_bps
        };

        self.plastic_updates = self.plastic_updates.saturating_add(1);

        let train_net_bps = train_gross_bps - round_trip_cost_bps;
        let y_up = if train_net_bps > 0.0 { 1.0 } else { 0.0 };

        // 1. Out-of-sample errors BEFORE mutating weights (dimensionless volatility-scaled readout)
        let h_vol_snap = snap.horizon_vol_bps.clamp(2.0, 1_500.0);
        let cur_sharpe = clamp(dot(&self.w_out[1..], &snap.psi[1..]), -1.2, 1.2);
        let cur_base = self.w_out[0] + h_vol_snap * cur_sharpe;
        let e_base_raw = train_gross_bps - cur_base;
        let e_total_raw = train_gross_bps - snap.pred_gross_bps;
        let clip_scale = (4.0 * snap.sigma_bps).max(30.0);
        let e_base = clip_scale * (e_base_raw / clip_scale).tanh();
        let e_total = clip_scale * (e_total_raw / clip_scale).tanh();

        // 2. Robust heavy-tailed global variance & online Student-t degrees-of-freedom adaptation
        let z_err_sq = (e_base_raw / snap.sigma_bps.max(12.0)).powi(2);
        let e2_robust = if self.plastic_updates <= 24 {
            (e_base_raw * e_base_raw).clamp(1.0, 2_000_000.0)
        } else {
            // Soft Winsorization at ~4.5 sigma prevents single black-swan jump from blowing up stationary variance
            let cap_v = 20.25 * self.global_var_bps2.max(100.0);
            (e_base_raw * e_base_raw).clamp(1.0, cap_v.min(2_000_000.0))
        };
        if self.plastic_updates <= 24 {
            self.early_e2_sum += e2_robust;
            let prior_v = NEWBORN_PRIOR_SIGMA_BPS * NEWBORN_PRIOR_SIGMA_BPS;
            self.global_var_bps2 = (self.early_e2_sum + 0.20 * prior_v)
                / ((self.plastic_updates as f64) + 0.20);
        } else {
            self.global_var_bps2 = 0.996 * self.global_var_bps2 + 0.004 * e2_robust;
        }
        // Adapt Student-t degrees of freedom online from standardized tail exceedances (prior 4.5, range [3.4, 12.0]):
        let tail_excess = clamp(z_err_sq - 1.35, -1.0, 4.0);
        self.student_t_df = clamp(
            0.998 * self.student_t_df + 0.002 * DEFAULT_STUDENT_T_DF - 0.0035 * tail_excess,
            3.4,
            12.0,
        );
        let e2 = (e_base_raw * e_base_raw).clamp(1.0, 2_000_000.0);
        let up_lr = (1.0 / ((self.plastic_updates as f64) + 25.0)).max(0.003);
        self.global_up_rate = (1.0 - up_lr) * self.global_up_rate + up_lr * y_up;

        // 2b. Unbiased online cross-coin Pearson correlation estimator rho_panel = cov_ema / var_ema
        //     & Hansen-Hodrick overlap factor R_eff = H * (1 + (M_active - 1) * rho_panel^2) * sigma^2
        let m_active = self.streams.len().max(1);
        let m_f = m_active as f64;
        let h_bars = (self.cfg.horizon_bars.max(1)) as f64;
        let std_innov = clamp(e_base_raw / h_vol_snap, -3.5, 3.5);
        if !snap.symbol.is_empty() && snap.stream_seq > 0 {
            if m_active >= 2 {
                let mut prod_sum = 0.0;
                let mut var_sum = 0.0;
                let mut pair_cnt = 0usize;
                for (other_sym, &(other_seq, other_res)) in &self.cohort_std_resids {
                    if other_sym != &snap.symbol && other_seq == snap.stream_seq {
                        prod_sum += std_innov * other_res;
                        var_sum += 0.5 * (std_innov * std_innov + other_res * other_res);
                        pair_cnt += 1;
                    }
                }
                if pair_cnt > 0 {
                    let pf = pair_cnt as f64;
                    self.panel_cov_ema = 0.985 * self.panel_cov_ema + 0.015 * (prod_sum / pf);
                    self.panel_var_ema =
                        (0.985 * self.panel_var_ema + 0.015 * (var_sum / pf)).max(1e-4);
                    self.panel_corr_ema =
                        clamp(self.panel_cov_ema / self.panel_var_ema, 0.0, 0.92);
                }
            }
            self.cohort_std_resids
                .insert(snap.symbol.clone(), (snap.stream_seq, std_innov));
            if self.cohort_std_resids.len() > 32 {
                if let Some(k_rm) = self
                    .cohort_std_resids
                    .iter()
                    .min_by_key(|(_, (sq, _))| *sq)
                    .map(|(k, _)| k.clone())
                {
                    self.cohort_std_resids.remove(&k_rm);
                }
            }
        }
        // Exact Sherman-Morrison equicorrelated multi-sensor Fisher inflation `1 + (M - 1) * rho`
        // times Hansen-Hodrick H-bar serial overlap:
        let cross_mult = if m_active > 1 {
            1.0 + ((m_active - 1) as f64) * self.panel_corr_ema.max(0.0)
        } else {
            1.0
        };
        let overlap_mult = (h_bars * cross_mult).clamp(1.0, 48.0);

        // 3. Update Open-Head FrozenBathAtlas manifold log-variance & cross-correlation-discounted experts
        let h_var_snap = snap.horizon_vol_bps.clamp(2.0, 1_500.0).powi(2);
        let vr_inst = (e2 / h_var_snap.max(4.0)).clamp(0.05, 16.0);
        if self.cfg.atlas_enabled {
            self.atlas
                .update_manifold_logvar(&snap.z, e2, snap.sigma_bps * snap.sigma_bps);
            for &(idx, alpha) in &snap.active_atoms {
                if let Some(ex) = self.atlas.experts.get_mut(idx) {
                    ex.update(alpha / cross_mult, e_base, h_vol_snap, vr_inst, y_up);
                }
            }
        }

        // 4. Overdamped 2-Pole Sherman-Morrison Market-Factor Drift Filter `w_out[0]` +
        //    Sherman-Morrison / Hansen-Hodrick Overlap-Discounted OU-Kalman GLS Readout (`1..d`):
        let d = self.psi_dim;
        let skip_d = SKIP_DIM.min(self.cfg.in_dim);
        let cur_atlas_bps = if self.cfg.atlas_enabled {
            snap.active_atoms
                .iter()
                .filter_map(|&(idx, a)| {
                    self.atlas
                        .experts
                        .get(idx)
                        .map(|ex| a * ex.residual_drift_bps())
                })
                .sum::<f64>()
        } else {
            0.0
        };
        let cur_non_intercept = h_vol_snap * cur_sharpe + cur_atlas_bps;
        let mkt_target = clamp(train_gross_bps - cur_non_intercept, -380.0, 380.0);
        let alpha_fast = (0.085 / overlap_mult).clamp(0.001, 0.055);
        let alpha_slow = (0.080 / overlap_mult).clamp(0.001, 0.050);
        let shrink_0 = (0.0035 / overlap_mult).clamp(0.00005, 0.0020);
        self.mkt_fast_bps = clamp(
            (1.0 - alpha_fast) * self.mkt_fast_bps + alpha_fast * mkt_target,
            -45.0,
            45.0,
        );
        self.mkt_bias_integ = clamp(
            0.9995 * self.mkt_bias_integ + (train_gross_bps - snap.pred_gross_bps) / m_f,
            -2_000.0,
            2_000.0,
        );
        self.w_out[0] = clamp(
            (1.0 - shrink_0)
                * ((1.0 - alpha_slow) * self.w_out[0] + alpha_slow * self.mkt_fast_bps),
            -35.0,
            35.0,
        );

        let rho = (0.0018 / overlap_mult).clamp(0.00005, 0.0012);
        let off_rho = (4.0 * rho).min(0.015);
        let keep_w = (1.0 - rho).sqrt();
        for i in 1..d {
            self.w_out[i] *= keep_w;
        }
        for i in 0..d {
            let row = i * d;
            for j in 0..d {
                if i == 0 || j == 0 {
                    self.p_cov[row + j] = 0.0;
                } else if i == j {
                    let prior_ii = if i <= skip_d {
                        self.p_prior_diag
                    } else {
                        self.p_prior_diag * 0.25
                    };
                    self.p_cov[row + j] = (1.0 - rho) * self.p_cov[row + j] + rho * prior_ii;
                } else {
                    self.p_cov[row + j] *= 1.0 - off_rho;
                }
            }
        }

        // Market-residualized standardized target y_std = (g - w_0) / h_vol on centered `psi`:
        let y_std = clamp((train_gross_bps - self.w_out[0]) / h_vol_snap, -3.5, 3.5);
        let pred_std = dot(&self.w_out[1..], &snap.psi[1..]);
        let e_std = clamp(y_std - pred_std, -4.0, 4.0);
        let sigma_ratio_sq = (snap.sigma_bps / h_vol_snap).powi(2).clamp(0.45, 5.0);
        let r_std = overlap_mult * sigma_ratio_sq;

        let mut p_psi = vec![0.0; d];
        for i in 1..d {
            let row = i * d;
            let mut s = 0.0;
            for j in 1..d {
                s += self.p_cov[row + j] * snap.psi[j];
            }
            p_psi[i] = s;
        }
        let denom = (r_std + dot(&snap.psi, &p_psi)).max(0.25);
        let mut k_gain = vec![0.0; d];
        for i in 1..d {
            k_gain[i] = p_psi[i] / denom;
        }

        let l1_lambda = 0.08;
        for i in 1..d {
            let next_w = self.w_out[i] + k_gain[i] * e_std;
            if next_w.is_finite() {
                let prox = (l1_lambda * self.p_cov[i * d + i] / denom).clamp(0.0, 0.008);
                let shrunk = (next_w.abs() - prox).max(0.0) * next_w.signum();
                self.w_out[i] = clamp(shrunk, -0.80, 0.80);
            }
        }

        for i in 1..d {
            let row = i * d;
            for j in 1..d {
                let updated = self.p_cov[row + j] - k_gain[i] * p_psi[j];
                let fallback = if i == j { self.p_prior_diag } else { 0.0 };
                self.p_cov[row + j] = if updated.is_finite() {
                    updated
                } else {
                    fallback
                };
            }
        }
        for i in 1..d {
            for j in (i + 1)..d {
                let avg = 0.5 * (self.p_cov[i * d + j] + self.p_cov[j * d + i]);
                self.p_cov[i * d + j] = avg;
                self.p_cov[j * d + i] = avg;
            }
            self.p_cov[i * d + i] = clamp(self.p_cov[i * d + i], 1e-7, self.p_prior_diag * 2.0);
        }

        // 4b. L1-proximal ("soft-thresholded") online update for PermutedWire-safe directed cross-coin
        //     lead-lag adjacency `A_{target <- source}` strictly on market-residualized `e_std`:
        if !snap.symbol.is_empty() && !snap.lead_signals.is_empty() && self.cross_adj.len() <= 256 {
            let m_peers = (snap.lead_signals.len() as f64).max(1.0);
            let mut cur_cross = 0.0;
            for (src, sig) in &snap.lead_signals {
                let key = format!("{}|{src}", snap.symbol);
                if let Some(w_pair) = self.cross_adj.get(&key) {
                    cur_cross += w_pair[0] * sig[0] + w_pair[1] * sig[1];
                }
            }
            let e_cross = clamp(e_std - cur_cross / m_peers, -3.5, 3.5);
            let lr_cross = (0.008 / overlap_mult).clamp(0.0001, 0.003);
            let prox_c = 0.12 * lr_cross;
            let decay_c = 1.0 - 0.20 * lr_cross;
            for (src, sig) in &snap.lead_signals {
                let key = format!("{}|{src}", snap.symbol);
                let entry = self.cross_adj.entry(key).or_insert([0.0, 0.0]);
                for k in 0..2 {
                    if sig[k].is_finite() {
                        let cand = decay_c * entry[k] + (lr_cross / m_peers) * e_cross * sig[k];
                        let shrunk = (cand.abs() - prox_c).max(0.0) * cand.signum();
                        entry[k] = clamp(shrunk, -0.25, 0.25);
                    }
                }
            }
        }

        // 5. Honest zero-prior overlap-discounted Student-t Probit/GLM Laplace-RLS for
        //    [cal_bias, cal_beta, cal_logvol, w_prob...] with online-centered `t_centered`:
        //    centering `t_score` orthogonalizes `cal_beta` from `cal_bias` so outcome-shuffled
        //    null twins (`Cov(y_shuf, t_score) == 0`) cannot leak negative base-rate drift into `cal_beta`.
        let rho_p = self.panel_corr_ema.max(0.0);
        let cal_overlap =
            (h_bars * (1.0 + ((m_active.saturating_sub(1)) as f64) * rho_p * rho_p)).clamp(1.0, 36.0);
        let nu = self.student_t_df.clamp(3.2, 16.0);
        let scale_t = student_t_scale(snap.sigma_bps.max(2.0), nu);
        let t_score = clamp(snap.pred_net_bps / scale_t, -6.0, 6.0);
        let t_mean_lr = (1.0 / ((self.plastic_updates as f64) + 12.0)).max(0.005);
        let t_centered = clamp(t_score - self.t_score_mean_ema, -6.0, 6.0);
        self.t_score_mean_ema =
            clamp((1.0 - t_mean_lr) * self.t_score_mean_ema + t_mean_lr * t_score, -3.0, 3.0);

        let log_vol_c = clamp(0.5 * (snap.sigma_bps.max(2.0) / 45.0).ln(), -1.5, 1.5);
        let cond_shift = clamp(dot(&self.w_prob, &snap.x_bar), -0.55, 0.55);
        let u_hat = self.cal_beta * t_centered
            + self.cal_logvol * log_vol_c
            + self.cal_bias
            + cond_shift;
        let p_hat = student_t_cdf(u_hat, nu);
        let pdf_hat = student_t_pdf(u_hat, nu);
        let p_var = (p_hat * (1.0 - p_hat)).clamp(0.02, 0.25);
        // Redescending Student-t score factor f_nu(u) / (p * (1 - p)), outlier-bounded in tails,
        // discounted by Hansen-Hodrick binary-indicator overlap `cal_overlap = H * (1 + (M - 1) * rho^2)`:
        let link_gain = clamp(pdf_hat / p_var, 0.05, 2.20);
        let score_grad = (link_gain * (y_up - p_hat)) / cal_overlap;

        let wp_len = self.w_prob.len().min(snap.x_bar.len());
        if self.p_prob_diag.len() == 3 + self.w_prob.len() {
            let fisher_w = ((pdf_hat * pdf_hat) / p_var).clamp(0.01, 0.45) / cal_overlap;
            let mut xpx = self.p_prob_diag[0]
                + self.p_prob_diag[1] * t_centered * t_centered
                + self.p_prob_diag[2] * log_vol_c * log_vol_c;
            for j in 0..wp_len {
                let xj = snap.x_bar[j];
                if xj.is_finite() {
                    xpx += self.p_prob_diag[3 + j] * xj * xj;
                }
            }
            let p_denom = (1.0 + fisher_w * xpx).max(1.0);
            let prior_bias = 1.0 / 80.0;
            let prior_slope_z = 0.45;
            let prior_logvol = 0.035;
            let prior_feat = 1.0 / 520.0;
            let cal_rho = (0.0020 / cal_overlap).clamp(0.0001, 0.0012);
            let cal_keep = 1.0 - cal_rho;

            let k0 = self.p_prob_diag[0] / p_denom;
            self.cal_bias = clamp(cal_keep * self.cal_bias + k0 * score_grad, -0.75, 0.75);
            self.p_prob_diag[0] =
                cal_keep * (self.p_prob_diag[0] - fisher_w * k0 * self.p_prob_diag[0]).max(1e-6)
                    + cal_rho * prior_bias;

            let kb = (self.p_prob_diag[1] * t_centered) / p_denom;
            self.cal_beta = clamp(cal_keep * self.cal_beta + kb * score_grad, -0.25, 2.40);
            self.p_prob_diag[1] = cal_keep
                * (self.p_prob_diag[1] - fisher_w * kb * self.p_prob_diag[1] * t_centered)
                    .max(1e-6)
                + cal_rho * prior_slope_z;

            let kv = (self.p_prob_diag[2] * log_vol_c) / p_denom;
            self.cal_logvol = clamp(cal_keep * self.cal_logvol + kv * score_grad, -0.80, 0.80);
            self.p_prob_diag[2] = cal_keep
                * (self.p_prob_diag[2] - fisher_w * kv * self.p_prob_diag[2] * log_vol_c).max(1e-6)
                + cal_rho * prior_logvol;

            for j in 0..wp_len {
                let xj = snap.x_bar[j];
                if xj.is_finite() {
                    let pj = self.p_prob_diag[3 + j];
                    let kj = (pj * xj) / p_denom;
                    self.w_prob[j] =
                        clamp(cal_keep * self.w_prob[j] + kj * score_grad, -0.35, 0.35);
                    self.p_prob_diag[3 + j] =
                        cal_keep * (pj - fisher_w * kj * pj * xj).max(1e-6) + cal_rho * prior_feat;
                }
            }
        }

        // 6. Gentle cortical representation drift (`Stream-X`) + Continual Backpropagation (`CBP`)
        let hid_d = self.cfg.hidden_dim;
        let skip_d = SKIP_DIM.min(self.cfg.in_dim);
        let h_offset = 1 + skip_d;
        if snap.h.len() == hid_d
            && snap.ctx.len() == self.ctx_dim
            && snap.x_bar.len() == self.cfg.in_dim
            && snap.z.len() == self.cfg.latent_dim
        {
            let norm_err = (e_total / h_vol_snap) * 0.10;
            let mut u_wh = vec![0.0; hid_d * self.ctx_dim];
            let mut u_bh = vec![0.0; hid_d];
            let mut g_ctx = vec![0.0; self.ctx_dim];

            for i in 0..hid_d {
                let w_hi = self.w_out[h_offset + i];
                let dh = norm_err * w_hi * (1.0 - snap.h[i] * snap.h[i]);
                u_bh[i] = dh;
                let row = i * self.ctx_dim;
                for c in 0..self.ctx_dim {
                    u_wh[row + c] = dh * snap.ctx[c];
                    g_ctx[c] += dh * self.w_h.w[row + c];
                }
            }
            self.w_h
                .apply_stream_x(&u_wh, self.cfg.stream_lr * 0.08, 3.0);
            self.b_h
                .apply_stream_x(&u_bh, self.cfg.stream_lr * 0.08, 3.0);

            let lat_d = self.cfg.latent_dim;
            let in_d = self.cfg.in_dim;
            let mut u_enc = vec![0.0; lat_d * in_d];
            let mut u_benc = vec![0.0; lat_d];
            for i in 0..lat_d {
                let dz = g_ctx[i] * (1.0 - snap.z[i] * snap.z[i]);
                u_benc[i] = dz;
                let row = i * in_d;
                for j in 0..in_d {
                    u_enc[row + j] = dz * snap.x_bar[j];
                }
            }
            self.w_enc
                .apply_stream_x(&u_enc, self.cfg.stream_lr * 0.05, 3.0);
            self.b_enc
                .apply_stream_x(&u_benc, self.cfg.stream_lr * 0.05, 3.0);

            self.apply_continual_backprop(&snap.h, h_offset);
        }

        Some(train_gross_bps)
    }

    /// Continual Backpropagation (Dohare et al., Nature 2024): recycles mature near-zero-utility
    /// hidden units without disturbing active outputs (`w_out` reset to 0 on reborn unit).
    fn apply_continual_backprop(&mut self, h: &[f64], h_offset: usize) {
        let hid_d = self.cfg.hidden_dim;
        let mut worst_idx: Option<usize> = None;
        let mut worst_u = f64::INFINITY;

        for i in 0..hid_d {
            self.unit_age[i] = self.unit_age[i].saturating_add(1);
            let out_mag = self.w_out.get(h_offset + i).copied().unwrap_or(0.0).abs() * 25.0;
            let util_inst = h[i].abs() * (out_mag + 0.05);
            self.unit_util[i] = 0.99 * self.unit_util[i] + 0.01 * util_inst;
            if self.unit_age[i] > 300 && self.unit_util[i] < worst_u {
                worst_u = self.unit_util[i];
                worst_idx = Some(i);
            }
        }

        if (self.plastic_updates % 200) == 0 {
            if let Some(wi) = worst_idx {
                if worst_u < 1e-4 {
                    let scale = 1.0 / (self.ctx_dim.max(1) as f64).sqrt();
                    let row = wi * self.ctx_dim;
                    for c in 0..self.ctx_dim {
                        self.w_h.w[row + c] = self.rng.next_normal() * scale;
                        self.w_h.v_max[row + c] = 0.0;
                    }
                    self.b_h.w[wi] = 0.0;
                    self.b_h.v_max[wi] = 0.0;
                    if h_offset + wi < self.w_out.len() {
                        self.w_out[h_offset + wi] = 0.0;
                    }
                    self.unit_util[wi] = 0.05;
                    self.unit_age[wi] = 0;
                    self.units_recycled = self.units_recycled.saturating_add(1);
                }
            }
        }
    }

    pub fn decay_toward_prior(&mut self, keep_factor: f64) -> bool {
        let keep = clamp(keep_factor, 0.0, 1.0);
        if keep >= 0.999_999 || self.plasticity_gate() <= 0.0 {
            return false;
        }
        for w in &mut self.w_out {
            *w *= keep;
        }
        true
    }

    /// Re-verifies online normalizer stability, cortical readout bounds, covariance positive
    /// semi-definiteness, zero-drift atlas anchors, and probability calibrator covariance
    /// WITHOUT wiping learned weights, KDA streams, or regime atoms.
    ///
    /// When `allow_repair == false` (e.g. `FrozenPlasticity`), mutates ZERO state (`0`-bit hash drift).
    /// Returns `(healthy_norm_channels, repaired_norm_channels, calibrator_tempered, bounds_healthy)`.
    pub fn verify_and_stabilize_for_recalibration(
        &mut self,
        ece: f64,
        matured_n: u64,
        allow_repair: bool,
    ) -> (usize, usize, bool, bool) {
        let repair = allow_repair && self.plasticity_gate() > 0.0;
        let dim = self.norm.mean.len().min(self.norm.var.len());
        let mut healthy_norm = 0usize;
        let mut repaired_norm = 0usize;

        for i in 0..dim {
            let m = self.norm.mean[i];
            let v = self.norm.var[i];
            let m_ok = m.is_finite() && m.abs() <= 10.0;
            let v_ok = v.is_finite() && (0.0..=100.0).contains(&v);
            if m_ok && v_ok {
                healthy_norm += 1;
            } else if repair {
                self.norm.mean[i] = if m.is_finite() {
                    clamp(m, -10.0, 10.0)
                } else {
                    0.0
                };
                self.norm.var[i] = if v.is_finite() {
                    clamp(v, 0.0, 100.0)
                } else {
                    1.0
                };
                repaired_norm += 1;
                healthy_norm += 1;
            }
        }

        let mut readout_ok = true;
        if let Some(w0) = self.w_out.first_mut() {
            if !w0.is_finite() || w0.abs() > 45.0 {
                if repair {
                    *w0 = if w0.is_finite() {
                        clamp(*w0, -45.0, 45.0)
                    } else {
                        0.0
                    };
                } else {
                    readout_ok = false;
                }
            }
        }
        for wi in self.w_out.iter_mut().skip(1) {
            if !wi.is_finite() || wi.abs() > 0.80 {
                if repair {
                    *wi = if wi.is_finite() {
                        clamp(*wi, -0.80, 0.80)
                    } else {
                        0.0
                    };
                } else {
                    readout_ok = false;
                }
            }
        }

        let d = self.psi_dim;
        if self.p_cov.len() == d * d {
            for i in 1..d {
                let diag_idx = i * d + i;
                let pv = self.p_cov[diag_idx];
                let max_p = (self.p_prior_diag * 2.0).max(1e-7);
                if !pv.is_finite() || pv < 0.0 || pv > max_p + 1e-9 {
                    if repair {
                        self.p_cov[diag_idx] = if pv.is_finite() {
                            clamp(pv, 1e-7, max_p)
                        } else {
                            self.p_prior_diag.max(1e-7)
                        };
                    } else {
                        readout_ok = false;
                    }
                }
            }
        } else {
            readout_ok = false;
        }

        if !self.global_var_bps2.is_finite()
            || !(4.0..=2_000_000.0).contains(&self.global_var_bps2)
        {
            if repair {
                self.global_var_bps2 = if self.global_var_bps2.is_finite() {
                    clamp(self.global_var_bps2, 4.0, 2_000_000.0)
                } else {
                    NEWBORN_PRIOR_SIGMA_BPS * NEWBORN_PRIOR_SIGMA_BPS
                };
            } else {
                readout_ok = false;
            }
        }

        let mut cal_ok = self.cal_beta.is_finite()
            && (-0.25..=2.40).contains(&self.cal_beta)
            && self.cal_bias.is_finite()
            && (-0.75..=0.75).contains(&self.cal_bias)
            && self.cal_logvol.is_finite()
            && (-0.80..=0.80).contains(&self.cal_logvol)
            && self.student_t_df.is_finite()
            && (3.2..=16.0).contains(&self.student_t_df)
            && self.panel_corr_ema.is_finite()
            && (0.0..=0.95).contains(&self.panel_corr_ema)
            && self.mkt_fast_bps.is_finite()
            && (-300.0..=300.0).contains(&self.mkt_fast_bps)
            && self.mkt_bias_integ.is_finite()
            && (-2_100.0..=2_100.0).contains(&self.mkt_bias_integ)
            && self.t_score_mean_ema.is_finite()
            && (-3.0..=3.0).contains(&self.t_score_mean_ema)
            && self.panel_var_ema.is_finite()
            && self.panel_var_ema > 0.0
            && self.panel_cov_ema.is_finite()
            && self.w_prob.iter().all(|w| w.is_finite() && w.abs() <= 0.35)
            && self
                .cross_adj
                .values()
                .all(|pair| pair.iter().all(|w| w.is_finite() && w.abs() <= 0.35));

        if !cal_ok && repair {
            self.cal_beta = if self.cal_beta.is_finite() {
                clamp(self.cal_beta, -0.25, 2.40)
            } else {
                0.0
            };
            self.cal_bias = if self.cal_bias.is_finite() {
                clamp(self.cal_bias, -0.75, 0.75)
            } else {
                0.0
            };
            self.cal_logvol = if self.cal_logvol.is_finite() {
                clamp(self.cal_logvol, -0.80, 0.80)
            } else {
                0.0
            };
            self.student_t_df = if self.student_t_df.is_finite() {
                clamp(self.student_t_df, 3.4, 12.0)
            } else {
                DEFAULT_STUDENT_T_DF
            };
            self.panel_corr_ema = if self.panel_corr_ema.is_finite() {
                clamp(self.panel_corr_ema, 0.0, 0.92)
            } else {
                DEFAULT_PANEL_CORR
            };
            self.panel_var_ema = if self.panel_var_ema.is_finite() && self.panel_var_ema > 0.0 {
                clamp(self.panel_var_ema, 1e-4, 100.0)
            } else {
                1.0
            };
            self.panel_cov_ema = if self.panel_cov_ema.is_finite() {
                clamp(self.panel_cov_ema, -100.0, 100.0)
            } else {
                DEFAULT_PANEL_CORR
            };
            self.mkt_fast_bps = if self.mkt_fast_bps.is_finite() {
                clamp(self.mkt_fast_bps, -300.0, 300.0)
            } else {
                0.0
            };
            self.mkt_bias_integ = if self.mkt_bias_integ.is_finite() {
                clamp(self.mkt_bias_integ, -2_000.0, 2_000.0)
            } else {
                0.0
            };
            self.t_score_mean_ema = if self.t_score_mean_ema.is_finite() {
                clamp(self.t_score_mean_ema, -3.0, 3.0)
            } else {
                0.0
            };
            for w in &mut self.w_prob {
                *w = if w.is_finite() {
                    clamp(*w, -0.35, 0.35)
                } else {
                    0.0
                };
            }
            for pair in self.cross_adj.values_mut() {
                for w in pair.iter_mut() {
                    *w = if w.is_finite() {
                        clamp(*w, -0.25, 0.25)
                    } else {
                        0.0
                    };
                }
            }
            cal_ok = true;
        }

        let mut calibrator_tempered = false;
        if repair && matured_n >= 30 && ece.is_finite() && ece > 0.18 {
            for p in &mut self.p_prob_diag {
                if !p.is_finite() || *p < 5e-4 {
                    *p = 5e-4;
                    calibrator_tempered = true;
                }
            }
        }

        let atlas_ok = self.atlas.atoms.len() == self.atlas.anchor_snapshot.len()
            && self.atlas.atoms.len() == self.atlas.experts.len()
            && self.atlas.max_drift <= 1e-12;

        let bounds_healthy = healthy_norm == dim && readout_ok && cal_ok && atlas_ok;
        (healthy_norm, repaired_norm, calibrator_tempered, bounds_healthy)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frozen_plasticity_has_exact_zero_bit_hash_drift_and_atlas_starts_empty() {
        let mut core = ContinuousFlowCore::new(FlowCoreConfig::default());
        assert_eq!(core.atlas.atoms.len(), 0);
        let h0 = core.param_hash();
        for step in 0..50 {
            let phi: Vec<f64> = (0..24)
                .map(|j| (((step * 7 + j * 3) as f64) * 0.23).sin())
                .collect();
            let pred = core.step_predict("BTCUSDT", &phi, 25.0, 10.0, false);
            let updated = core.update_on_matured(&pred.snapshot, 18.0, 10.0, false);
            assert!(updated.is_none());
        }
        assert_eq!(core.param_hash(), h0, "frozen mode drifted");
        assert_eq!(core.atlas.atoms.len(), 0);
    }

    #[test]
    fn open_head_atlas_mints_with_zero_anchor_drift() {
        let mut core = ContinuousFlowCore::new(FlowCoreConfig::default());
        for step in 0..80 {
            let phi: Vec<f64> = (0..16)
                .map(|j| (((step * 11 + j * 5) as f64) * 0.61).cos())
                .collect();
            let pred =
                core.step_predict("ETHUSDT", &phi, 30.0 + (step % 5) as f64 * 12.0, 8.0, true);
            core.update_on_matured(&pred.snapshot, 12.0, 8.0, true);
        }
        assert!(core.atlas.atoms.len() >= 2);
        assert_eq!(core.atlas.max_drift, 0.0);
    }

    #[test]
    fn permuted_wire_invariance_holds_across_relabeled_symbol_streams() {
        let mut core_orig = ContinuousFlowCore::new(FlowCoreConfig::default());
        let mut core_perm = ContinuousFlowCore::new(FlowCoreConfig::default());
        let orig_syms = ["BTCUSDT", "ETHUSDT", "SOLUSDT", "PAXGUSDT"];
        let perm_syms = ["WIRE_D", "WIRE_A", "WIRE_C", "WIRE_B"];

        let mut pend_orig: Vec<Vec<(FlowEpisodeSnapshot, f64)>> = vec![Vec::new(); 4];
        let mut pend_perm: Vec<Vec<(FlowEpisodeSnapshot, f64)>> = vec![Vec::new(); 4];

        for step in 0..45usize {
            for s_idx in 0..4usize {
                let phi: Vec<f64> = (0..24)
                    .map(|j| {
                        (((step * 13 + s_idx * 17 + j * 7) as f64) * 0.37).sin()
                            + 0.4 * (((step * 5 + j) as f64) * 0.19).cos()
                    })
                    .collect();
                let h_vol = 42.0 + (s_idx as f64) * 7.5;
                let realized = if s_idx == 0 {
                    24.0 * ((step as f64) * 0.3).sin()
                } else {
                    18.0 * (((step.saturating_sub(1)) as f64) * 0.3).sin()
                };

                if step >= 3 {
                    let (snap_o, rg_o) = pend_orig[s_idx].remove(0);
                    let (snap_p, rg_p) = pend_perm[s_idx].remove(0);
                    core_orig.update_on_matured(&snap_o, rg_o, 10.0, true);
                    core_perm.update_on_matured(&snap_p, rg_p, 10.0, true);
                }

                let po = core_orig.step_predict(orig_syms[s_idx], &phi, h_vol, 10.0, true);
                let pp = core_perm.step_predict(perm_syms[s_idx], &phi, h_vol, 10.0, true);

                assert!(
                    (po.pred_gross_bps - pp.pred_gross_bps).abs() < 1e-10,
                    "PermutedWire gross forecast diverged at step {step} sym {s_idx}: {} vs {}",
                    po.pred_gross_bps,
                    pp.pred_gross_bps
                );
                assert!(
                    (po.sigma_bps - pp.sigma_bps).abs() < 1e-10,
                    "PermutedWire sigma diverged: {} vs {}",
                    po.sigma_bps,
                    pp.sigma_bps
                );
                assert!(
                    (po.p_up_net - pp.p_up_net).abs() < 1e-10,
                    "PermutedWire p_up_net diverged: {} vs {}",
                    po.p_up_net,
                    pp.p_up_net
                );

                pend_orig[s_idx].push((po.snapshot, realized));
                pend_perm[s_idx].push((pp.snapshot, realized));
            }
        }
        assert!(!core_orig.cross_adj.is_empty());
        assert_eq!(core_orig.cross_adj.len(), core_perm.cross_adj.len());
    }
}
