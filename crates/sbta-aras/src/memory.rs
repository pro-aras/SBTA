// SBTA V2 — Episodic, continuous-case, open-head prototype-semantic, and procedural memory.
// Zero hardcoded market string-token buckets (`sig:trend_up` / `out:loss` removed);
// semantic consolidation groups matured episodes by organically discovered 40-D
// `OpenFrozenBathAtlas` prototype atoms with full episode evidence provenance.

use crate::types::{clamp, TsMs};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct EpisodeOutcome {
    pub ts_ms: TsMs,
    pub realized_gross_bps: f64,
    pub realized_net_bps: f64,
    /// Out-of-sample base cortical residual (`realized_gross_bps - base_gross_bps`),
    /// stored so episodic case recall never double-counts the base cortical forecast.
    pub base_residual_bps: f64,
    pub error_bps: f64,
    pub correct_direction: bool,
    pub paper_trade: bool,
    pub trade_pnl_micro: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Episode {
    pub id: u64,
    pub ts_ms: TsMs,
    pub symbol: String,
    pub context: Vec<f64>,
    pub phi: Vec<f64>,
    pub dominant_atom: Option<usize>,
    pub prediction_net_bps: f64,
    pub uncertainty_bps: f64,
    pub action: String,
    pub reason: String,
    pub outcome: Option<EpisodeOutcome>,
}

/// Prototype-to-prototype transition / co-activation edge in continuous latent space.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct PrototypeEdge {
    pub from_atom: usize,
    pub to_atom: usize,
    pub residual_ema_bps: f64,
    pub last_ts: TsMs,
    pub observations: u32,
    pub evidence_episode_ids: Vec<u64>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Default)]
pub struct PrototypeGraph {
    pub edges: BTreeMap<String, PrototypeEdge>,
    pub last_atom_by_symbol: BTreeMap<String, usize>,
}

fn proto_edge_key(from_atom: usize, to_atom: usize) -> String {
    format!("{from_atom}->{to_atom}")
}

impl PrototypeGraph {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn decay_to(&mut self, ts_ms: TsMs, half_life_ms: u64) {
        if half_life_ms == 0 {
            return;
        }
        for e in self.edges.values_mut() {
            if ts_ms > e.last_ts {
                let dt = (ts_ms - e.last_ts) as f64;
                let keep = 0.5_f64.powf(dt / (half_life_ms as f64));
                e.residual_ema_bps *= keep;
                e.last_ts = ts_ms;
            }
        }
    }

    pub fn record_transition(
        &mut self,
        symbol: &str,
        atom: usize,
        base_residual_bps: f64,
        ts_ms: TsMs,
        episode_id: u64,
    ) {
        if let Some(&prev_atom) = self.last_atom_by_symbol.get(symbol) {
            let key = proto_edge_key(prev_atom, atom);
            let edge = self.edges.entry(key).or_insert_with(|| PrototypeEdge {
                from_atom: prev_atom,
                to_atom: atom,
                residual_ema_bps: 0.0,
                last_ts: ts_ms,
                observations: 0,
                evidence_episode_ids: Vec::new(),
            });
            edge.observations = edge.observations.saturating_add(1);
            let eta = (1.0 / ((edge.observations as f64) + 8.0)).max(0.03);
            edge.residual_ema_bps = clamp(
                (1.0 - eta) * edge.residual_ema_bps + eta * base_residual_bps,
                -40.0,
                40.0,
            );
            edge.last_ts = ts_ms;
            edge.evidence_episode_ids.push(episode_id);
            if edge.evidence_episode_ids.len() > 20 {
                let excess = edge.evidence_episode_ids.len() - 20;
                edge.evidence_episode_ids.drain(0..excess);
            }
        }
        self.last_atom_by_symbol.insert(symbol.to_string(), atom);
    }

    pub fn transition_residual_bps(&self, symbol: &str, current_atom: usize) -> (f64, usize) {
        let Some(&prev_atom) = self.last_atom_by_symbol.get(symbol) else {
            return (0.0, 0);
        };
        let key = proto_edge_key(prev_atom, current_atom);
        let Some(edge) = self.edges.get(&key) else {
            return (0.0, 0);
        };
        let shrink = (edge.observations as f64) / ((edge.observations as f64) + 24.0);
        (edge.residual_ema_bps * shrink, 1)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct SemanticItem {
    pub id: String,
    pub subject: String,
    pub symbol: String,
    pub atom_id: usize,
    pub residual_mean_bps: f64,
    pub confidence: f64,
    pub observations: u32,
    pub positive_net: u32,
    pub contradictions: u32,
    pub evidence_episode_ids: Vec<u64>,
    pub created_ts: TsMs,
    pub updated_ts: TsMs,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Default)]
pub struct ConsolidationReport {
    pub ts_ms: TsMs,
    pub episodes_considered: usize,
    pub items_created: usize,
    pub items_updated: usize,
    pub items_decayed: usize,
    pub touched_ids: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Default)]
pub struct CaseRecall {
    pub residual_bps: f64,
    pub case_ids: Vec<u64>,
    pub kernel_sum: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Default)]
pub struct SemanticRecall {
    pub residual_bps: f64,
    pub ids: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ProcedureStats {
    pub name: String,
    pub wins: u32,
    pub losses: u32,
    pub consecutive_losses: u32,
    pub weight: f64,
    pub updated_ts: TsMs,
}

impl ProcedureStats {
    pub fn new(name: &str) -> Self {
        Self {
            name: name.to_string(),
            wins: 0,
            losses: 0,
            consecutive_losses: 0,
            weight: 0.5,
            updated_ts: 0,
        }
    }

    pub fn note(&mut self, success: bool, ts_ms: TsMs) {
        if success {
            self.wins = self.wins.saturating_add(1);
            self.consecutive_losses = 0;
        } else {
            self.losses = self.losses.saturating_add(1);
            self.consecutive_losses = self.consecutive_losses.saturating_add(1);
        }
        let n = (self.wins + self.losses) as f64;
        self.weight = clamp((self.wins as f64 + 1.0) / (n + 2.0), 0.1, 0.9);
        self.updated_ts = ts_ms;
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Memory {
    pub episodes: Vec<Episode>,
    pub next_episode_id: u64,
    pub max_episodes: usize,
    pub proto_graph: PrototypeGraph,
    pub semantic: Vec<SemanticItem>,
    pub next_semantic_id: u64,
    pub procedures: BTreeMap<String, ProcedureStats>,
    pub last_consolidation_ts: TsMs,
    pub outcomes_since_consolidation: u32,
}

impl Memory {
    pub fn new(max_episodes: usize) -> Self {
        Self {
            episodes: Vec::new(),
            next_episode_id: 1,
            max_episodes: max_episodes.max(16),
            proto_graph: PrototypeGraph::new(),
            semantic: Vec::new(),
            next_semantic_id: 1,
            procedures: BTreeMap::new(),
            last_consolidation_ts: 0,
            outcomes_since_consolidation: 0,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn record_episode(
        &mut self,
        ts_ms: TsMs,
        symbol: &str,
        context: Vec<f64>,
        phi: Vec<f64>,
        dominant_atom: Option<usize>,
        prediction_net_bps: f64,
        uncertainty_bps: f64,
        action: &str,
        reason: &str,
    ) -> u64 {
        let id = self.next_episode_id;
        self.next_episode_id = self.next_episode_id.saturating_add(1);
        self.episodes.push(Episode {
            id,
            ts_ms,
            symbol: symbol.to_string(),
            context,
            phi,
            dominant_atom,
            prediction_net_bps,
            uncertainty_bps,
            action: action.to_string(),
            reason: reason.to_string(),
            outcome: None,
        });
        if self.episodes.len() > self.max_episodes {
            let excess = self.episodes.len() - self.max_episodes;
            self.episodes.drain(0..excess);
        }
        id
    }

    pub fn attach_outcome(&mut self, episode_id: u64, outcome: EpisodeOutcome) -> Option<(String, Option<usize>)> {
        for e in self.episodes.iter_mut().rev() {
            if e.id == episode_id {
                let meta = (e.symbol.clone(), e.dominant_atom);
                e.outcome = Some(outcome);
                return Some(meta);
            }
        }
        None
    }

    /// Continuous Gaussian-kernel episodic recall over 40-D flow contexts, returning
    /// shrunk out-of-sample base residuals (never double-counting the base forecast).
    pub fn recall_cases(&self, context: &[f64], k: usize, bandwidth: f64) -> CaseRecall {
        let bw = bandwidth.max(1e-4);
        let mut scored: Vec<(f64, u64, f64)> = Vec::new();
        for e in &self.episodes {
            let Some(out) = &e.outcome else { continue };
            let d = context.len().min(e.context.len());
            if d == 0 {
                continue;
            }
            let mut dist2 = 0.0;
            for i in 0..d {
                let diff = context[i] - e.context[i];
                dist2 += diff * diff;
            }
            dist2 /= d as f64;
            let w = (-dist2 / (2.0 * bw * bw)).exp();
            if w > 1e-4 {
                scored.push((w, e.id, out.base_residual_bps));
            }
        }
        scored.sort_by(|a, b| {
            b.0.partial_cmp(&a.0)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(a.1.cmp(&b.1))
        });
        scored.truncate(k.max(1));
        let kernel_sum: f64 = scored.iter().map(|(w, _, _)| *w).sum();
        // Empirical-Bayes denominator (+ 18.0) ensures noisy neighbors stay strongly shrunk.
        let residual_bps = if kernel_sum > 0.05 {
            scored.iter().map(|(w, _, r)| w * r).sum::<f64>() / (kernel_sum + 18.0)
        } else {
            0.0
        };
        CaseRecall {
            residual_bps: if residual_bps.is_finite() {
                clamp(residual_bps, -15.0, 15.0)
            } else {
                0.0
            },
            case_ids: scored.iter().map(|(_, id, _)| *id).collect(),
            kernel_sum,
        }
    }

    pub fn semantic_recall(&self, symbol: &str, dominant_atom: Option<usize>) -> SemanticRecall {
        let Some(atom_id) = dominant_atom else {
            return SemanticRecall::default();
        };
        let mut bias = 0.0;
        let mut ids = Vec::new();
        for item in &self.semantic {
            if item.symbol == symbol && item.atom_id == atom_id {
                bias += item.residual_mean_bps * item.confidence;
                ids.push(item.id.clone());
            }
        }
        SemanticRecall {
            residual_bps: clamp(bias, -30.0, 30.0),
            ids,
        }
    }

    /// Consolidates matured episodes grouped by `(symbol, dominant_open_head_atom)`.
    /// Every created/updated semantic lesson carries verifiable `evidence_episode_ids`.
    pub fn consolidate(&mut self, ts_ms: TsMs, min_obs: usize) -> ConsolidationReport {
        let mut decayed = 0usize;
        for item in self.semantic.iter_mut() {
            item.confidence = clamp(item.confidence * 0.98, 0.0, 1.0);
            decayed += 1;
        }

        #[derive(Default)]
        struct Group {
            resid_sum: f64,
            pos_net: u32,
            n: u32,
            ids: Vec<u64>,
        }

        let mut groups: BTreeMap<(String, usize), Group> = BTreeMap::new();
        let mut considered = 0usize;
        for e in &self.episodes {
            let (Some(out), Some(atom)) = (&e.outcome, e.dominant_atom) else {
                continue;
            };
            considered += 1;
            let g = groups.entry((e.symbol.clone(), atom)).or_default();
            g.n += 1;
            g.resid_sum += out.base_residual_bps;
            if out.realized_net_bps > 0.0 {
                g.pos_net += 1;
            }
            g.ids.push(e.id);
        }

        let mut created = 0usize;
        let mut updated = 0usize;
        let mut touched_ids = Vec::new();

        for ((symbol, atom_id), g) in groups {
            if (g.n as usize) < min_obs.max(1) {
                continue;
            }
            let subject = format!("{symbol}|atom:{atom_id}");
            let shrunk_mean = clamp(g.resid_sum / ((g.n as f64) + 24.0), -20.0, 20.0);
            let confidence = clamp((g.n as f64) / ((g.n as f64) + 15.0), 0.0, 1.0);

            if let Some(existing) = self.semantic.iter_mut().find(|s| s.subject == subject) {
                if existing.residual_mean_bps * shrunk_mean < -1.0 {
                    existing.contradictions = existing.contradictions.saturating_add(1);
                }
                existing.residual_mean_bps = shrunk_mean;
                existing.confidence = confidence;
                existing.observations = g.n;
                existing.positive_net = g.pos_net;
                existing.updated_ts = ts_ms;
                let mut ev = g.ids;
                if ev.len() > 50 {
                    let excess = ev.len() - 50;
                    ev.drain(0..excess);
                }
                existing.evidence_episode_ids = ev;
                updated += 1;
                touched_ids.push(existing.id.clone());
            } else {
                let id = format!("sem:{}", self.next_semantic_id);
                self.next_semantic_id = self.next_semantic_id.saturating_add(1);
                let mut ev = g.ids;
                if ev.len() > 50 {
                    let excess = ev.len() - 50;
                    ev.drain(0..excess);
                }
                self.semantic.push(SemanticItem {
                    id: id.clone(),
                    subject,
                    symbol,
                    atom_id,
                    residual_mean_bps: shrunk_mean,
                    confidence,
                    observations: g.n,
                    positive_net: g.pos_net,
                    contradictions: 0,
                    evidence_episode_ids: ev,
                    created_ts: ts_ms,
                    updated_ts: ts_ms,
                });
                created += 1;
                touched_ids.push(id);
            }
        }

        self.last_consolidation_ts = ts_ms;
        self.outcomes_since_consolidation = 0;
        ConsolidationReport {
            ts_ms,
            episodes_considered: considered,
            items_created: created,
            items_updated: updated,
            items_decayed: decayed,
            touched_ids,
        }
    }

    pub fn note_trade(&mut self, procedure: &str, success: bool, ts_ms: TsMs) -> ProcedureStats {
        let p = self
            .procedures
            .entry(procedure.to_string())
            .or_insert_with(|| ProcedureStats::new(procedure));
        p.note(success, ts_ms);
        p.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prototype_consolidation_and_case_recall_are_evidence_backed() {
        let mut m = Memory::new(64);
        for i in 0..4u64 {
            let id = m.record_episode(
                i * 10,
                "BTCUSDT",
                vec![0.2, -0.1],
                vec![0.2, -0.1],
                Some(2),
                5.0,
                20.0,
                "abstain",
                "test",
            );
            m.attach_outcome(
                id,
                EpisodeOutcome {
                    ts_ms: i * 10 + 5,
                    realized_gross_bps: 18.0,
                    realized_net_bps: 8.0,
                    base_residual_bps: 12.0,
                    error_bps: 3.0,
                    correct_direction: true,
                    paper_trade: false,
                    trade_pnl_micro: 0,
                },
            );
        }
        let rep = m.consolidate(100, 3);
        assert_eq!(rep.items_created, 1);
        assert_eq!(m.semantic[0].evidence_episode_ids.len(), 4);
        let sem = m.semantic_recall("BTCUSDT", Some(2));
        assert!(sem.residual_bps > 0.0);
        let cr = m.recall_cases(&[0.2, -0.1], 4, 0.5);
        assert!(cr.residual_bps > 0.0);
        assert_eq!(cr.case_ids.len(), 4);
    }
}
