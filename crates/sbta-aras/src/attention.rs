// edit: OpenCode (DeepSeek V4.1 Flash), 2026-12-30 13:16 +0400 — SBTA V2 intelligence core: limited-capacity attention / working memory with salience components and TTL.

use crate::types::{clamp, TsMs};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct SalienceWeights {
    pub surprise: f64,
    pub risk: f64,
    pub novelty: f64,
    pub relevance: f64,
    pub freshness: f64,
}

impl Default for SalienceWeights {
    fn default() -> Self {
        Self {
            surprise: 0.30,
            risk: 0.30,
            novelty: 0.15,
            relevance: 0.15,
            freshness: 0.10,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct SalienceInput {
    pub surprise: f64,
    pub risk: f64,
    pub novelty: f64,
    pub relevance: f64,
    pub freshness: f64,
}

impl SalienceInput {
    pub fn clamped(mut self) -> Self {
        self.surprise = clamp(self.surprise, 0.0, 1.0);
        self.risk = clamp(self.risk, 0.0, 1.0);
        self.novelty = clamp(self.novelty, 0.0, 1.0);
        self.relevance = clamp(self.relevance, 0.0, 1.0);
        self.freshness = clamp(self.freshness, 0.0, 1.0);
        self
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct FocusItem {
    pub key: String,
    pub kind: String,
    pub subject: String,
    pub salience: f64,
    pub surprise: f64,
    pub risk: f64,
    pub novelty: f64,
    pub relevance: f64,
    pub freshness: f64,
    pub created_ts: TsMs,
    pub last_ts: TsMs,
    pub ttl_ms: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Attention {
    pub capacity: usize,
    pub weights: SalienceWeights,
    pub items: Vec<FocusItem>,
    pub seen: BTreeMap<String, TsMs>,
}

impl Attention {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: clamp(capacity as f64, 1.0, 32.0) as usize,
            weights: SalienceWeights::default(),
            items: Vec::new(),
            seen: BTreeMap::new(),
        }
    }

    pub fn score(&self, s: &SalienceInput) -> f64 {
        let w = &self.weights;
        clamp(
            w.surprise * s.surprise
                + w.risk * s.risk
                + w.novelty * s.novelty
                + w.relevance * s.relevance
                + w.freshness * s.freshness,
            0.0,
            1.0,
        )
    }

    pub fn novelty_for(&self, subject: &str, ts_ms: TsMs, window_ms: u64) -> f64 {
        match self.seen.get(subject) {
            None => 1.0,
            Some(last) if ts_ms.saturating_sub(*last) > window_ms => 1.0,
            Some(last) if ts_ms.saturating_sub(*last) < 1 => 0.0,
            Some(_) => 0.1,
        }
    }

    pub fn attend(&mut self, kind: &str, subject: &str, input: SalienceInput, ts_ms: TsMs, ttl_ms: u64) -> FocusItem {
        let s = input.clamped();
        let salience = self.score(&s);
        let key = format!("{kind}:{subject}");
        self.seen.insert(subject.to_string(), ts_ms);
        if let Some(existing) = self.items.iter_mut().find(|i| i.key == key) {
            existing.salience = salience;
            existing.surprise = s.surprise;
            existing.risk = s.risk;
            existing.novelty = s.novelty;
            existing.relevance = s.relevance;
            existing.freshness = s.freshness;
            existing.last_ts = ts_ms;
            existing.ttl_ms = ttl_ms;
        } else {
            self.items.push(FocusItem {
                key: key.clone(),
                kind: kind.to_string(),
                subject: subject.to_string(),
                salience,
                surprise: s.surprise,
                risk: s.risk,
                novelty: s.novelty,
                relevance: s.relevance,
                freshness: s.freshness,
                created_ts: ts_ms,
                last_ts: ts_ms,
                ttl_ms,
            });
        }
        // Keep the highest-salience items within capacity (deterministic tie-break).
        self.items.sort_by(|a, b| {
            b.salience
                .partial_cmp(&a.salience)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(b.last_ts.cmp(&a.last_ts))
                .then(a.key.cmp(&b.key))
        });
        if self.items.len() > self.capacity {
            self.items.truncate(self.capacity);
        }
        self.items
            .iter()
            .find(|i| i.key == key)
            .cloned()
            .unwrap_or_else(|| FocusItem {
                key,
                kind: kind.to_string(),
                subject: subject.to_string(),
                salience,
                surprise: s.surprise,
                risk: s.risk,
                novelty: s.novelty,
                relevance: s.relevance,
                freshness: s.freshness,
                created_ts: ts_ms,
                last_ts: ts_ms,
                ttl_ms,
            })
    }

    pub fn expire(&mut self, ts_ms: TsMs) -> usize {
        let before = self.items.len();
        self.items
            .retain(|i| ts_ms <= i.last_ts.saturating_add(i.ttl_ms));
        before - self.items.len()
    }

    pub fn focus_contains(&self, subject: &str) -> bool {
        self.items.iter().any(|i| i.subject == subject)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn high_impact_event_survives_low_relevance_flood() {
        let mut att = Attention::new(8);
        for i in 0..100u64 {
            att.attend(
                "noise",
                &format!("n{i}"),
                SalienceInput {
                    surprise: 0.05,
                    risk: 0.05,
                    novelty: 0.05,
                    relevance: 0.05,
                    freshness: 0.05,
                },
                i,
                10_000,
            );
        }
        att.attend(
            "risk",
            "BTCUSDT",
            SalienceInput {
                surprise: 0.9,
                risk: 1.0,
                novelty: 0.8,
                relevance: 1.0,
                freshness: 1.0,
            },
            100,
            10_000,
        );
        assert!(att.items.len() <= 8);
        assert!(att.focus_contains("BTCUSDT"));
        assert_eq!(att.items[0].subject, "BTCUSDT");
        att.expire(1_000_000);
        assert!(att.items.is_empty());
    }
}
