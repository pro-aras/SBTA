// edit: OpenCode (DeepSeek V4.1 Flash), 2026-12-30 13:16 +0400 — SBTA V2 intelligence core: self-model with per-skill error/calibration tracking and L2 self-edit proposals (never auto-applied to constitution).

use crate::types::TsMs;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct SkillStat {
    pub name: String,
    pub n: u64,
    pub mae_ema: f64,
    pub rmse_ema: f64,
    pub hits: u64,
    pub misses: u64,
    pub abstentions: u64,
    pub trade_wins: u32,
    pub trade_losses: u32,
    pub consecutive_trade_losses: u32,
    pub updated_ts: TsMs,
}

impl SkillStat {
    pub fn new(name: &str) -> Self {
        Self {
            name: name.to_string(),
            n: 0,
            mae_ema: 0.0,
            rmse_ema: 0.0,
            hits: 0,
            misses: 0,
            abstentions: 0,
            trade_wins: 0,
            trade_losses: 0,
            consecutive_trade_losses: 0,
            updated_ts: 0,
        }
    }

    pub fn hit_rate(&self) -> Option<f64> {
        let total = self.hits + self.misses;
        if total == 0 {
            None
        } else {
            Some(self.hits as f64 / total as f64)
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct SelfEditProposal {
    pub id: u64,
    pub created_ts: TsMs,
    pub target: String,
    pub hypothesis: String,
    pub metric: String,
    pub pass_bar: String,
    pub expiry_ts: TsMs,
    pub status: String,
    pub evidence: Vec<String>,
    pub rollback_plan: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct SelfModel {
    pub skills: BTreeMap<String, SkillStat>,
    pub proposals: Vec<SelfEditProposal>,
    pub next_proposal_id: u64,
    pub abstentions_total: u64,
    pub updated_ts: TsMs,
}

impl Default for SelfModel {
    fn default() -> Self {
        Self::new()
    }
}

impl SelfModel {
    pub fn new() -> Self {
        Self {
            skills: BTreeMap::new(),
            proposals: Vec::new(),
            next_proposal_id: 1,
            abstentions_total: 0,
            updated_ts: 0,
        }
    }

    fn skill_mut(&mut self, name: &str) -> &mut SkillStat {
        self.skills
            .entry(name.to_string())
            .or_insert_with(|| SkillStat::new(name))
    }

    pub fn record_error(&mut self, skill: &str, error: f64, correct_direction: bool, ts_ms: TsMs) {
        let s = self.skill_mut(skill);
        let e = if error.is_finite() { error.abs() } else { 0.0 };
        s.n += 1;
        s.mae_ema = if s.n == 1 { e } else { 0.85 * s.mae_ema + 0.15 * e };
        s.rmse_ema = if s.n == 1 {
            e
        } else {
            (0.85 * s.rmse_ema * s.rmse_ema + 0.15 * e * e).sqrt()
        };
        if correct_direction {
            s.hits += 1;
        } else {
            s.misses += 1;
        }
        s.updated_ts = ts_ms;
        self.updated_ts = ts_ms;
    }

    pub fn record_abstention(&mut self, skill: &str, ts_ms: TsMs) {
        let s = self.skill_mut(skill);
        s.abstentions += 1;
        s.updated_ts = ts_ms;
        self.abstentions_total += 1;
        self.updated_ts = ts_ms;
    }

    pub fn record_trade_result(&mut self, skill: &str, success: bool, ts_ms: TsMs, failure_threshold: u32) {
        let (wins, losses, consecutive) = {
            let s = self.skill_mut(skill);
            if success {
                s.trade_wins += 1;
                s.consecutive_trade_losses = 0;
            } else {
                s.trade_losses += 1;
                s.consecutive_trade_losses += 1;
            }
            s.updated_ts = ts_ms;
            (s.trade_wins, s.trade_losses, s.consecutive_trade_losses)
        };
        self.updated_ts = ts_ms;
        if !success && consecutive >= failure_threshold.max(1) {
            let already = self
                .proposals
                .iter()
                .any(|p| p.target == format!("procedure:{skill}") && p.status == "pending_shadow");
            if !already {
                let id = self.next_proposal_id;
                self.next_proposal_id += 1;
                self.proposals.push(SelfEditProposal {
                    id,
                    created_ts: ts_ms,
                    target: format!("procedure:{skill}"),
                    hypothesis: format!(
                        "{skill} is underperforming on matured paper outcomes; reduce its activity within tested bounds"
                    ),
                    metric: "paper fee-adjusted hit rate over next 20 matured outcomes".to_string(),
                    pass_bar: "hit_rate >= 0.50 AND net_pnl >= 0 AND calibration no worse than frozen-weight twin".to_string(),
                    expiry_ts: ts_ms.saturating_add(7 * 24 * 3600 * 1000),
                    status: "pending_shadow".to_string(),
                    evidence: vec![
                        format!("consecutive_paper_losses={consecutive}"),
                        format!("wins={wins},losses={losses}"),
                    ],
                    rollback_plan: "restore previous bounded procedure weight snapshot; auto-rollback on paper degradation".to_string(),
                });
                if self.proposals.len() > 64 {
                    let excess = self.proposals.len() - 64;
                    self.proposals.drain(0..excess);
                }
            }
        }
    }

    pub fn calibration_hit_rate(&self, skill: &str) -> Option<f64> {
        self.skills.get(skill).and_then(|s| s.hit_rate())
    }

    pub fn mae(&self, skill: &str) -> f64 {
        self.skills.get(skill).map(|s| s.mae_ema).unwrap_or(0.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn underperformance_creates_pending_shadow_proposal() {
        let mut sm = SelfModel::new();
        for i in 0..3u64 {
            sm.record_trade_result("online_rls", false, i * 10, 3);
        }
        assert_eq!(sm.proposals.len(), 1);
        let p = &sm.proposals[0];
        assert_eq!(p.status, "pending_shadow");
        assert!(p.pass_bar.contains("hit_rate"));
        assert!(p.expiry_ts > p.created_ts);
        // A fourth loss does not duplicate the pending proposal.
        sm.record_trade_result("online_rls", false, 100, 3);
        assert_eq!(sm.proposals.len(), 1);
    }
}
