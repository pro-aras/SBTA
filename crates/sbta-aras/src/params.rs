// edit: OpenCode (DeepSeek V4.1 Flash), 2026-12-30 13:20 +0400 — SBTA V2 intelligence core: explicit learnable parameter records (§6.5.1) with bounds, update law, evidence IDs, version and formula version.

use crate::types::TsMs;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ParamRecord {
    pub id: String,
    pub kind: String,
    pub value: Vec<f64>,
    pub prior: Vec<f64>,
    pub bounds: Vec<(f64, f64)>,
    pub update_law: String,
    pub learning_rate: f64,
    pub forgetting_lambda: f64,
    pub decay_half_life_ms: u64,
    pub evidence_ids: Vec<String>,
    pub updated_at: TsMs,
    pub version: u64,
    pub formula_version: String,
    pub notes: String,
}

impl ParamRecord {
    pub fn new(
        id: &str,
        kind: &str,
        value: Vec<f64>,
        prior: Vec<f64>,
        bounds: Vec<(f64, f64)>,
        update_law: &str,
        learning_rate: f64,
        forgetting_lambda: f64,
        decay_half_life_ms: u64,
        updated_at: TsMs,
        formula_version: &str,
    ) -> Self {
        Self {
            id: id.to_string(),
            kind: kind.to_string(),
            value,
            prior,
            bounds,
            update_law: update_law.to_string(),
            learning_rate,
            forgetting_lambda,
            decay_half_life_ms,
            evidence_ids: Vec::new(),
            updated_at,
            version: 0,
            formula_version: formula_version.to_string(),
            notes: String::new(),
        }
    }

    pub fn record_update(&mut self, value: Vec<f64>, ts_ms: TsMs, evidence_id: &str) {
        self.value = value;
        self.updated_at = ts_ms;
        self.version = self.version.saturating_add(1);
        self.evidence_ids.push(evidence_id.to_string());
        if self.evidence_ids.len() > 256 {
            let excess = self.evidence_ids.len() - 256;
            self.evidence_ids.drain(0..excess);
        }
    }

    pub fn record_decay(&mut self, value: Vec<f64>, ts_ms: TsMs) {
        self.value = value;
        self.updated_at = ts_ms;
        self.version = self.version.saturating_add(1);
    }

    pub fn within_bounds(&self) -> bool {
        if self.value.len() != self.bounds.len() {
            return false;
        }
        self.value
            .iter()
            .zip(self.bounds.iter())
            .all(|(v, (lo, hi))| v.is_finite() && *v >= *lo && *v <= *hi)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Default)]
pub struct ParamRegistry {
    pub params: BTreeMap<String, ParamRecord>,
}

impl ParamRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&mut self, record: ParamRecord) {
        self.params.insert(record.id.clone(), record);
    }

    pub fn get(&self, id: &str) -> Option<&ParamRecord> {
        self.params.get(id)
    }

    pub fn get_mut(&mut self, id: &str) -> Option<&mut ParamRecord> {
        self.params.get_mut(id)
    }

    pub fn len(&self) -> usize {
        self.params.len()
    }

    pub fn is_empty(&self) -> bool {
        self.params.is_empty()
    }

    pub fn all_within_bounds(&self) -> bool {
        self.params.values().all(|p| p.within_bounds())
    }
}
