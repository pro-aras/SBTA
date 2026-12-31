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

use crate::types::clamp;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const SKIP_DIM: usize = 24;
const NEWBORN_PRIOR_SIGMA_BPS: f64 = 95.0;
const COPRIME_HARMONICS: [f64; 8] = [1.0, 3.0, 7.0, 13.0, 29.0, 53.0, 97.0, 181.0];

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
}

impl AtlasRegimeExpert {
    pub fn new() -> Self {
        Self {
            resid_sum: 0.0,
            vr_sum: 0.0,
            up_sum: 0.0,
            eff_count: 0.0,
            total_routed: 0,
        }
    }

    #[inline]
    pub fn residual_drift_bps(&self) -> f64 {
        // Surprise-gated dendritic plateau expert with disciplined Empirical-Bayes shrinkage.
        clamp(self.resid_sum / (self.eff_count + 60.0), -6.0, 6.0)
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

    pub fn update(&mut self, alpha: f64, e_base: f64, vr_inst: f64, y_up: f64) {
        if !alpha.is_finite() || alpha <= 1e-6 || !e_base.is_finite() || !vr_inst.is_finite() {
            return;
        }
        // Surprise-gated dendritic plateau plasticity (Yaeger & Harnett, Nature 2026):
        // gently amplifies adaptation on structural regime shifts while damping flat noise.
        let plateau_gate = clamp(0.45 + 0.35 * vr_inst.clamp(0.0, 6.0), 0.35, 2.00);
        let a_eff = alpha * plateau_gate;
        let decay = (1.0 - 0.008 * a_eff).clamp(0.96, 1.0);
        self.resid_sum = decay * self.resid_sum + a_eff * e_base;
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
            h = hash_f64_slice(h, &[ex.resid_sum, ex.vr_sum, ex.up_sum, ex.eff_count]);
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
}

impl SymbolStreamState {
    pub fn new(lat_dim: usize, kda_dim: usize) -> Self {
        Self {
            h_ssm: vec![0.0; lat_dim],
            kda_s: vec![0.0; kda_dim * kda_dim],
            prev_z: vec![0.0; lat_dim],
            has_prev: false,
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
    pub x_bar: Vec<f64>,
    pub z: Vec<f64>,
    pub ctx: Vec<f64>,
    pub h: Vec<f64>,
    pub psi: Vec<f64>,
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

    // Out-of-sample global variance, base up-rate & honest zero-prior logistic calibration weights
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
        let p_prior_diag = 0.0006;
        let mut p_cov = vec![0.0; psi_dim * psi_dim];
        p_cov[0] = p_prior_intercept;
        for i in 1..psi_dim {
            p_cov[i * psi_dim + i] = p_prior_diag;
        }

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
            p_prob_diag: vec![1.0 / 160.0; 3 + in_d],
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
            ],
        );
        h = self.atlas.hash(h);
        for st in self.streams.values() {
            h = hash_f64_slice(h, &st.kda_s);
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
        self.atlas.lesion();
        for st in self.streams.values_mut() {
            st.kda_s.fill(0.0);
            st.h_ssm.fill(0.0);
            st.prev_z.fill(0.0);
            st.has_prev = false;
        }
        self.last_active_top_k = 0;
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
        let skip_d = SKIP_DIM.min(in_d);
        let mut psi = Vec::with_capacity(self.psi_dim);
        psi.push(1.0);
        psi.extend_from_slice(&x_bar[..skip_d]);
        psi.extend_from_slice(&h);

        let lin_sharpe = clamp(dot(&self.w_out[1..], &psi[1..]), -1.2, 1.2);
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
            x_bar,
            z,
            ctx,
            h,
            psi,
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
        let z_score = clamp(net_bps / sigma_bps.max(2.0), -6.0, 6.0);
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
        let p_param = sigmoid(
            self.cal_beta * z_score + self.cal_logvol * log_vol_c + self.cal_bias + cond_shift,
        );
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

        // 2. Fast early pseudo-count (0.20) variance initialization transitioning to stationary tail floor
        let e2 = (e_base_raw * e_base_raw).clamp(1.0, 2_000_000.0);
        if self.plastic_updates <= 24 {
            self.early_e2_sum += e2;
            let prior_v = NEWBORN_PRIOR_SIGMA_BPS * NEWBORN_PRIOR_SIGMA_BPS;
            self.global_var_bps2 = (self.early_e2_sum + 0.20 * prior_v)
                / ((self.plastic_updates as f64) + 0.20);
        } else {
            self.global_var_bps2 = 0.996 * self.global_var_bps2 + 0.004 * e2;
        }
        let up_lr = (1.0 / ((self.plastic_updates as f64) + 25.0)).max(0.003);
        self.global_up_rate = (1.0 - up_lr) * self.global_up_rate + up_lr * y_up;

        // 3. Update Open-Head FrozenBathAtlas manifold log-variance & dimensionless variance-ratio experts
        let h_var_snap = snap.horizon_vol_bps.clamp(2.0, 1_500.0).powi(2);
        let vr_inst = (e2 / h_var_snap.max(4.0)).clamp(0.05, 16.0);
        if self.cfg.atlas_enabled {
            self.atlas
                .update_manifold_logvar(&snap.z, e2, snap.sigma_bps * snap.sigma_bps);
            for &(idx, alpha) in &snap.active_atoms {
                if let Some(ex) = self.atlas.experts.get_mut(idx) {
                    ex.update(alpha, e_base, vr_inst, y_up);
                }
            }
        }

        // 4. Two-timescale Huberized regime drift tracker w_out[0] +
        //    overlap-discounted dimensionless volatility-scaled OU-Kalman GLS subspace (1..d)
        let d = self.psi_dim;
        let resid_all = clamp(train_gross_bps - cur_base, -250.0, 250.0);
        let surp_ratio = resid_all / snap.sigma_bps.max(15.0);
        let huber_damp = 1.0 / (1.0 + 0.25 * surp_ratio * surp_ratio);
        let lr_0 = (0.18 / ((self.plastic_updates as f64) + 12.0)).max(0.011) * huber_damp;
        self.w_out[0] = clamp(self.w_out[0] + lr_0 * resid_all, -18.0, 18.0);

        let rho = 0.0008_f64;
        let keep_w = (1.0 - rho).sqrt();
        for i in 1..d {
            self.w_out[i] *= keep_w;
        }
        for i in 0..d {
            let row = i * d;
            for j in 0..d {
                if i == 0 || j == 0 {
                    self.p_cov[row + j] = 0.0;
                } else {
                    let prior_ij = if i == j { self.p_prior_diag } else { 0.0 };
                    self.p_cov[row + j] = (1.0 - rho) * self.p_cov[row + j] + rho * prior_ij;
                }
            }
        }

        // Dimensionless standardized target y_std = (g - w_0) / h_vol with overlap noise discount
        let y_std = clamp((train_gross_bps - self.w_out[0]) / h_vol_snap, -3.5, 3.5);
        let pred_std = dot(&self.w_out[1..], &snap.psi[1..]);
        let e_std = clamp(y_std - pred_std, -4.0, 4.0);
        let r_std = 8.0 * (snap.sigma_bps / h_vol_snap).powi(2).clamp(0.5, 6.0);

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

        for i in 1..d {
            let next_w = self.w_out[i] + k_gain[i] * e_std;
            self.w_out[i] = if next_w.is_finite() {
                clamp(next_w, -0.80, 0.80)
            } else {
                self.w_out[i]
            };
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

        // 5. Honest zero-prior overlap-discounted Diagonal Laplace-RLS for [cal_bias, cal_beta, cal_logvol, w_prob...]
        //    Frozen and Yoked twins receive ZERO hardcoded volatility-hurdle slope prior.
        let z_score = clamp(snap.pred_net_bps / snap.sigma_bps.max(2.0), -6.0, 6.0);
        let log_vol_c = clamp(0.5 * (snap.sigma_bps.max(2.0) / 45.0).ln(), -1.5, 1.5);
        let cond_shift = clamp(dot(&self.w_prob, &snap.x_bar), -0.55, 0.55);
        let p_hat = sigmoid(
            self.cal_beta * z_score + self.cal_logvol * log_vol_c + self.cal_bias + cond_shift,
        );
        let cal_err = y_up - p_hat;

        let wp_len = self.w_prob.len().min(snap.x_bar.len());
        if self.p_prob_diag.len() == 3 + self.w_prob.len() {
            // Discount Hessian for overlapping 6-coin x 3-bar correlation structure.
            let hess = (p_hat * (1.0 - p_hat)).clamp(0.08, 0.25) / 6.0;
            let mut xpx = self.p_prob_diag[0]
                + self.p_prob_diag[1] * z_score * z_score
                + self.p_prob_diag[2] * log_vol_c * log_vol_c;
            for j in 0..wp_len {
                let xj = snap.x_bar[j];
                if xj.is_finite() {
                    xpx += self.p_prob_diag[3 + j] * xj * xj;
                }
            }
            let p_denom = (1.0 + hess * xpx).max(1.0);
            let prior_bias = 1.0 / 90.0;
            let prior_slope = 1.0 / 120.0;
            let prior_feat = 1.0 / 260.0;

            let k0 = self.p_prob_diag[0] / p_denom;
            self.cal_bias = clamp(0.9992 * self.cal_bias + k0 * cal_err, -0.65, 0.65);
            self.p_prob_diag[0] =
                0.9992 * (self.p_prob_diag[0] - hess * k0 * self.p_prob_diag[0]).max(1e-6)
                    + 0.0008 * prior_bias;

            let kb = (self.p_prob_diag[1] * z_score) / p_denom;
            self.cal_beta = clamp(0.9992 * self.cal_beta + kb * cal_err, -0.25, 2.40);
            self.p_prob_diag[1] =
                0.9992 * (self.p_prob_diag[1] - hess * kb * self.p_prob_diag[1] * z_score).max(1e-6)
                    + 0.0008 * prior_slope;

            let kv = (self.p_prob_diag[2] * log_vol_c) / p_denom;
            self.cal_logvol = clamp(0.9992 * self.cal_logvol + kv * cal_err, -0.80, 0.80);
            self.p_prob_diag[2] =
                0.9992 * (self.p_prob_diag[2] - hess * kv * self.p_prob_diag[2] * log_vol_c).max(1e-6)
                    + 0.0008 * prior_slope;

            for j in 0..wp_len {
                let xj = snap.x_bar[j];
                if xj.is_finite() {
                    let pj = self.p_prob_diag[3 + j];
                    let kj = (pj * xj) / p_denom;
                    self.w_prob[j] = clamp(0.9992 * self.w_prob[j] + kj * cal_err, -0.35, 0.35);
                    self.p_prob_diag[3 + j] =
                        0.9992 * (pj - hess * kj * pj * xj).max(1e-6) + 0.0008 * prior_feat;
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
            if !w0.is_finite() || w0.abs() > 18.0 {
                if repair {
                    *w0 = if w0.is_finite() {
                        clamp(*w0, -18.0, 18.0)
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
            && (-0.65..=0.65).contains(&self.cal_bias)
            && self.cal_logvol.is_finite()
            && (-0.80..=0.80).contains(&self.cal_logvol)
            && self.w_prob.iter().all(|w| w.is_finite() && w.abs() <= 0.35);

        if !cal_ok && repair {
            self.cal_beta = if self.cal_beta.is_finite() {
                clamp(self.cal_beta, -0.25, 2.40)
            } else {
                0.0
            };
            self.cal_bias = if self.cal_bias.is_finite() {
                clamp(self.cal_bias, -0.65, 0.65)
            } else {
                0.0
            };
            self.cal_logvol = if self.cal_logvol.is_finite() {
                clamp(self.cal_logvol, -0.80, 0.80)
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
            let pred = core.step_predict("ETHUSDT", &phi, 30.0 + (step % 5) as f64 * 12.0, 8.0, true);
            core.update_on_matured(&pred.snapshot, 12.0, 8.0, true);
        }
        assert!(core.atlas.atoms.len() >= 2);
        assert_eq!(core.atlas.max_drift, 0.0);
    }
}
