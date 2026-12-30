// edit: OpenCode (DeepSeek V4.1 Flash), 2026-12-30 13:16 +0400 — SBTA V2 intelligence core: intentions / planner records with budget, priority, expiry, expected outcome and resolution.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub enum IntentionStatus {
    Open,
    InProgress,
    Done,
    Failed,
    Expired,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Intention {
    pub id: u64,
    pub origin: String,
    pub goal: String,
    pub symbol: Option<String>,
    pub priority: f64,
    pub status: IntentionStatus,
    pub created_ts: u64,
    pub expiry_ts: u64,
    pub expected: String,
    pub evidence: Vec<String>,
    pub budget: String,
    pub resolution: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct IntentionStore {
    pub next_id: u64,
    pub items: Vec<Intention>,
}

impl Default for IntentionStore {
    fn default() -> Self {
        Self::new()
    }
}

impl IntentionStore {
    pub fn new() -> Self {
        Self {
            next_id: 1,
            items: Vec::new(),
        }
    }

    pub fn has_open_goal(&self, goal: &str) -> bool {
        self.items
            .iter()
            .any(|i| i.goal == goal && matches!(i.status, IntentionStatus::Open | IntentionStatus::InProgress))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn open(
        &mut self,
        origin: &str,
        goal: &str,
        symbol: Option<&str>,
        priority: f64,
        created_ts: u64,
        expiry_ts: u64,
        expected: &str,
        evidence: Vec<String>,
        budget: &str,
    ) -> Option<Intention> {
        if self.has_open_goal(goal) {
            return None;
        }
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        let item = Intention {
            id,
            origin: origin.to_string(),
            goal: goal.to_string(),
            symbol: symbol.map(|s| s.to_string()),
            priority,
            status: IntentionStatus::Open,
            created_ts,
            expiry_ts,
            expected: expected.to_string(),
            evidence,
            budget: budget.to_string(),
            resolution: None,
        };
        self.items.push(item.clone());
        Some(item)
    }

    pub fn close(&mut self, id: u64, status: IntentionStatus, resolution: &str) -> bool {
        for item in self.items.iter_mut() {
            if item.id == id {
                item.status = status;
                item.resolution = Some(resolution.to_string());
                return true;
            }
        }
        false
    }

    pub fn expire(&mut self, ts_ms: u64) -> Vec<u64> {
        let mut expired = Vec::new();
        for item in self.items.iter_mut() {
            if matches!(item.status, IntentionStatus::Open | IntentionStatus::InProgress)
                && item.expiry_ts > 0
                && ts_ms > item.expiry_ts
            {
                item.status = IntentionStatus::Expired;
                item.resolution = Some("expired".to_string());
                expired.push(item.id);
            }
        }
        expired
    }

    pub fn open_items(&self) -> Vec<&Intention> {
        self.items
            .iter()
            .filter(|i| matches!(i.status, IntentionStatus::Open | IntentionStatus::InProgress))
            .collect()
    }

    /// Keep all open/in-progress intentions and only the most recent `keep`
    /// closed ones, so long-running snapshots stay bounded.
    pub fn prune_closed(&mut self, keep: usize) {
        let mut closed_seen = 0usize;
        let mut keep_flags: Vec<bool> = vec![false; self.items.len()];
        for (idx, item) in self.items.iter().enumerate().rev() {
            if matches!(item.status, IntentionStatus::Open | IntentionStatus::InProgress) {
                keep_flags[idx] = true;
            } else if closed_seen < keep {
                keep_flags[idx] = true;
                closed_seen += 1;
            }
        }
        let mut idx = 0usize;
        self.items.retain(|_| {
            let k = keep_flags[idx];
            idx += 1;
            k
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duplicate_open_goal_is_prevented_and_expiry_works() {
        let mut s = IntentionStore::new();
        let a = s.open("drive", "investigate:BTCUSDT", Some("BTCUSDT"), 0.8, 10, 100, "refresh", vec![], "bounded");
        assert!(a.is_some());
        let dup = s.open("drive", "investigate:BTCUSDT", Some("BTCUSDT"), 0.8, 11, 101, "refresh", vec![], "bounded");
        assert!(dup.is_none());
        let exp = s.expire(101);
        assert_eq!(exp.len(), 1);
        assert!(s.open_items().is_empty());
    }
}
