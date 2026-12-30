// edit: OpenCode (DeepSeek V4.1 Flash), 2026-12-30 13:16 +0400 — SBTA V2 intelligence core: probabilistic beliefs with uncertainty, decay, evidence IDs and source reliability (Beta posteriors).

use crate::types::{clamp, TsMs};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

fn logit(p: f64) -> f64 {
    let p = clamp(p, 0.001, 0.999);
    (p / (1.0 - p)).ln()
}

fn sigmoid(x: f64) -> f64 {
    if x >= 0.0 {
        1.0 / (1.0 + (-x).exp())
    } else {
        let e = x.exp();
        e / (1.0 + e)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Belief {
    pub key: String,
    pub subject: String,
    pub proposition: String,
    pub prior: f64,
    pub p: f64,
    pub half_life_ms: u64,
    pub updated_ts: TsMs,
    pub evidence_ids: Vec<String>,
    pub contradictions: u32,
    pub last_direction: i8,
}

impl Belief {
    pub fn new(subject: &str, proposition: &str, prior: f64, ts_ms: TsMs, half_life_ms: u64) -> Self {
        let prior = clamp(prior, 0.001, 0.999);
        Self {
            key: format!("{subject}|{proposition}"),
            subject: subject.to_string(),
            proposition: proposition.to_string(),
            prior,
            p: prior,
            half_life_ms,
            updated_ts: ts_ms,
            evidence_ids: Vec::new(),
            contradictions: 0,
            last_direction: 0,
        }
    }

    pub fn decay(&mut self, ts_ms: TsMs) {
        if ts_ms <= self.updated_ts || self.half_life_ms == 0 {
            self.updated_ts = self.updated_ts.max(ts_ms);
            return;
        }
        let dt = (ts_ms - self.updated_ts) as f64;
        let keep = 0.5_f64.powf(dt / self.half_life_ms as f64);
        self.p = clamp(self.prior + (self.p - self.prior) * keep, 0.001, 0.999);
        self.updated_ts = ts_ms;
    }

    pub fn apply_log_lr(&mut self, log_lr: f64, evidence_id: &str, ts_ms: TsMs) {
        self.decay(ts_ms);
        let dir = if log_lr > 0.0 { 1 } else if log_lr < 0.0 { -1 } else { 0 };
        if dir != 0 && self.last_direction != 0 && dir != self.last_direction {
            self.contradictions = self.contradictions.saturating_add(1);
        }
        if dir != 0 {
            self.last_direction = dir;
        }
        let ll = clamp(logit(self.p) + clamp(log_lr, -4.0, 4.0), -7.0, 7.0);
        self.p = clamp(sigmoid(ll), 0.001, 0.999);
        self.updated_ts = ts_ms;
        self.evidence_ids.push(evidence_id.to_string());
        if self.evidence_ids.len() > 64 {
            let excess = self.evidence_ids.len() - 64;
            self.evidence_ids.drain(0..excess);
        }
    }

    pub fn confidence(&self) -> f64 {
        (2.0 * self.p - 1.0).abs()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Default)]
pub struct BeliefStore {
    pub beliefs: BTreeMap<String, Belief>,
}

impl BeliefStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get_or_create(
        &mut self,
        subject: &str,
        proposition: &str,
        prior: f64,
        ts_ms: TsMs,
        half_life_ms: u64,
    ) -> &mut Belief {
        let key = format!("{subject}|{proposition}");
        self.beliefs.entry(key).or_insert_with(|| {
            Belief::new(subject, proposition, prior, ts_ms, half_life_ms)
        })
    }

    pub fn update(
        &mut self,
        subject: &str,
        proposition: &str,
        log_lr: f64,
        evidence_id: &str,
        ts_ms: TsMs,
        prior: f64,
        half_life_ms: u64,
    ) -> Belief {
        let b = self.get_or_create(subject, proposition, prior, ts_ms, half_life_ms);
        b.apply_log_lr(log_lr, evidence_id, ts_ms);
        b.clone()
    }

    pub fn decay_all(&mut self, ts_ms: TsMs) {
        for b in self.beliefs.values_mut() {
            b.decay(ts_ms);
        }
    }

    pub fn p(&self, subject: &str, proposition: &str) -> Option<f64> {
        self.beliefs
            .get(&format!("{subject}|{proposition}"))
            .map(|b| b.p)
    }

    pub fn len(&self) -> usize {
        self.beliefs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.beliefs.is_empty()
    }
}

/// Online Beta-Bernoulli reliability for a source/signal. Updated only on
/// matured outcomes; produces a bounded likelihood ratio for beliefs.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct SourceReliability {
    pub source: String,
    pub alpha: f64,
    pub beta: f64,
    pub observations: u64,
    pub updated_ts: TsMs,
}

impl SourceReliability {
    pub fn new(source: &str) -> Self {
        Self {
            source: source.to_string(),
            alpha: 2.0,
            beta: 2.0,
            observations: 0,
            updated_ts: 0,
        }
    }

    pub fn mean(&self) -> f64 {
        self.alpha / (self.alpha + self.beta)
    }

    pub fn record(&mut self, hit: bool, ts_ms: TsMs) {
        if hit {
            self.alpha += 1.0;
        } else {
            self.beta += 1.0;
        }
        self.observations += 1;
        self.updated_ts = ts_ms;
    }

    /// Log likelihood ratio for a binary hit/miss, bounded to +/- 1.5.
    pub fn log_lr_outcome(&self, hit: bool) -> f64 {
        let raw = (self.alpha / self.beta).ln();
        let lr = clamp(raw, -1.5, 1.5);
        if hit {
            lr
        } else {
            -lr
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn belief_moves_with_evidence_and_decays_to_prior() {
        let mut store = BeliefStore::new();
        let b = store.update("BTCUSDT", "edge_positive", 1.0, "e1", 1000, 0.5, 10_000);
        assert!(b.p > 0.5, "p={}", b.p);
        let after = store.update("BTCUSDT", "edge_positive", 1.0, "e2", 2000, 0.5, 10_000);
        assert!(after.p > b.p);
        // After many half lives with no evidence, probability returns near prior.
        store.decay_all(2000 + 10_000 * 20);
        assert!((store.p("BTCUSDT", "edge_positive").unwrap() - 0.5).abs() < 0.01);
        assert!(after.evidence_ids.len() >= 2);
    }

    #[test]
    fn source_reliability_learns() {
        let mut r = SourceReliability::new("s");
        assert!((r.log_lr_outcome(true)).abs() < 1e-9);
        for i in 0..10 {
            r.record(true, i);
        }
        assert!(r.mean() > 0.8);
        let lr = r.log_lr_outcome(true);
        assert!(lr > 0.0 && lr <= 1.5);
    }
}
