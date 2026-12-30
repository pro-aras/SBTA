// SBTA V2 — 3-Tier Balance-Flow Reconciliation Engine
//   Tier 1: 2-sync consecutive settlement barrier cancels single-snapshot flickers/bounces.
//   Tier 2: Matched exchange deposit/withdrawal/transfer updates Net Capital & rebases TWR shares
//           with 0.00% distortion to trading profit. Distinguishes budget restatements.
//   Tier 3: Quarantines unmatched settled deltas for 1-click user classification.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FlowStatus {
    Quarantined,
    Adjusted,
    Confirmed,
}

impl FlowStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            FlowStatus::Quarantined => "quarantined",
            FlowStatus::Adjusted => "adjusted",
            FlowStatus::Confirmed => "confirmed",
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s {
            "adjusted" => FlowStatus::Adjusted,
            "confirmed" => FlowStatus::Confirmed,
            _ => FlowStatus::Quarantined,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FlowClassification {
    Unmatched,
    MatchedDeposit,
    MatchedWithdrawal,
    InternalTransfer,
    PersonalTransfer,
    ExchangeFee,
}

impl FlowClassification {
    pub fn as_str(&self) -> &'static str {
        match self {
            FlowClassification::Unmatched => "unmatched",
            FlowClassification::MatchedDeposit => "matched_deposit",
            FlowClassification::MatchedWithdrawal => "matched_withdrawal",
            FlowClassification::InternalTransfer => "internal_transfer",
            FlowClassification::PersonalTransfer => "personal_transfer",
            FlowClassification::ExchangeFee => "exchange_fee",
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s {
            "matched_deposit" => FlowClassification::MatchedDeposit,
            "matched_withdrawal" => FlowClassification::MatchedWithdrawal,
            "internal_transfer" => FlowClassification::InternalTransfer,
            "personal_transfer" => FlowClassification::PersonalTransfer,
            "exchange_fee" => FlowClassification::ExchangeFee,
            _ => FlowClassification::Unmatched,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BalanceFlowRecord {
    pub flow_id: String,
    pub era: String,
    pub ts_ms: i64,
    pub delta_micro: i64,
    pub tier: u8,
    pub status: FlowStatus,
    pub classification: FlowClassification,
    pub external_ref: Option<String>,
    pub note: String,
    pub resolved_ts_ms: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlowResolutionResult {
    pub flow_id: String,
    pub classification: FlowClassification,
    pub capital_delta_micro: i64,
    pub fee_delta_micro: i64,
    pub already_resolved: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BalanceSyncSnapshot {
    pub ts_ms: i64,
    pub observed_equity_micro: i64,
    pub expected_equity_micro: i64,
    pub matched_external_flow_micro: i64,
    pub matched_external_ref: Option<String>,
    pub budget_delta_micro: i64,
}

#[derive(Clone, Debug, Default)]
pub struct ThreeTierReconciler {
    pending_delta_micro: Option<i64>,
    pub net_capital_micro: i64,
    pub twr_units_micro: i64,
    pub twr_nav_nano: i64,
    next_flow_seq: u64,
}

impl ThreeTierReconciler {
    pub fn new(initial_capital_micro: i64) -> Self {
        let cap = initial_capital_micro.max(1);
        Self {
            pending_delta_micro: None,
            net_capital_micro: cap,
            twr_units_micro: cap, // 1.000000000 NAV per unit initially
            twr_nav_nano: 1_000_000_000,
            next_flow_seq: 1,
        }
    }

    /// Rebase TWR share units on a real capital deposit/withdrawal so NAV is invariant (0% profit distortion).
    pub fn apply_capital_flow(&mut self, delta_micro: i64) {
        if delta_micro == 0 {
            return;
        }
        let nav = self.twr_nav_nano.max(1) as i128;
        let units_delta = ((delta_micro as i128) * 1_000_000_000i128 / nav) as i64;
        self.net_capital_micro = self.net_capital_micro.saturating_add(delta_micro).max(0);
        self.twr_units_micro = self.twr_units_micro.saturating_add(units_delta).max(1);
    }

    /// Update TWR NAV from market value strictly excluding external capital flows.
    pub fn mark_equity(&mut self, equity_micro: i64) {
        if self.twr_units_micro <= 0 {
            return;
        }
        let nav = ((equity_micro.max(0) as i128) * 1_000_000_000i128
            / (self.twr_units_micro as i128)) as i64;
        self.twr_nav_nano = nav.max(1);
    }

    /// Budget delta without matching portfolio value movement (`same sign` and `|dv| >= 0.5*|dbud|`).
    pub fn is_budget_restatement(equity_delta_micro: i64, budget_delta_micro: i64) -> bool {
        if budget_delta_micro == 0 {
            return false;
        }
        let same_sign = (equity_delta_micro >= 0 && budget_delta_micro >= 0)
            || (equity_delta_micro <= 0 && budget_delta_micro <= 0);
        if !same_sign {
            return true;
        }
        equity_delta_micro.abs().saturating_mul(2) < budget_delta_micro.abs()
    }

    /// Processes a sync snapshot through Tier 1 -> Tier 2 -> Tier 3.
    /// Returns `Some(BalanceFlowRecord)` only when a real settled flow is recorded.
    pub fn process_snapshot(&mut self, era: &str, snap: &BalanceSyncSnapshot) -> Option<BalanceFlowRecord> {
        let residual = snap.observed_equity_micro.saturating_sub(snap.expected_equity_micro);
        if snap.budget_delta_micro != 0
            && Self::is_budget_restatement(residual, snap.budget_delta_micro)
        {
            // Budget restatement only: exclude from TWR returns and do not fabricate a deposit.
            self.pending_delta_micro = None;
            return None;
        }

        // Ignore sub-cent rounding noise (< $0.02 = 20_000 micro).
        let noise_floor = 20_000_i64;
        if residual.abs() < noise_floor && snap.matched_external_flow_micro == 0 {
            self.pending_delta_micro = None;
            self.mark_equity(snap.observed_equity_micro);
            return None;
        }

        // Tier 2: Matched exchange deposit/withdrawal/transfer auto-adjusts immediately.
        if snap.matched_external_flow_micro != 0 {
            let delta = snap.matched_external_flow_micro;
            let pre_eq = snap.observed_equity_micro.saturating_sub(delta);
            self.mark_equity(pre_eq);
            self.apply_capital_flow(delta);
            self.pending_delta_micro = None;
            let class = if delta > 0 {
                FlowClassification::MatchedDeposit
            } else {
                FlowClassification::MatchedWithdrawal
            };
            let id = format!("flw_{}", self.next_flow_seq);
            self.next_flow_seq += 1;
            return Some(BalanceFlowRecord {
                flow_id: id,
                era: era.to_string(),
                ts_ms: snap.ts_ms,
                delta_micro: delta,
                tier: 2,
                status: FlowStatus::Adjusted,
                classification: class,
                external_ref: snap.matched_external_ref.clone(),
                note: "Matched exchange record. Net capital updated; trading profit isolated."
                    .to_string(),
                resolved_ts_ms: Some(snap.ts_ms),
            });
        }

        // Tier 1: Two-sync consecutive settlement barrier cancels single-tick flickers.
        match self.pending_delta_micro {
            None => {
                self.pending_delta_micro = Some(residual);
                None
            }
            Some(prev) => {
                let same_dir = (prev > 0 && residual > 0) || (prev < 0 && residual < 0);
                if !same_dir {
                    // Equal-and-opposite bounce cancelled cleanly at Tier 1.
                    self.pending_delta_micro = None;
                    None
                } else {
                    self.pending_delta_micro = None;
                    let settled = if prev.abs() <= residual.abs() { prev } else { residual };
                    let id = format!("flw_{}", self.next_flow_seq);
                    self.next_flow_seq += 1;
                    // Tier 3: Quarantine for 1-click user classification.
                    Some(BalanceFlowRecord {
                        flow_id: id,
                        era: era.to_string(),
                        ts_ms: snap.ts_ms,
                        delta_micro: settled,
                        tier: 3,
                        status: FlowStatus::Quarantined,
                        classification: FlowClassification::Unmatched,
                        external_ref: None,
                        note: "No matching trade or transfer ID. Needs 1-click confirmation."
                            .to_string(),
                        resolved_ts_ms: None,
                    })
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tier1_cancels_flicker_and_tier2_rebases_twr_zero_distortion() {
        let mut rec = ThreeTierReconciler::new(10_000_000_000);
        // Single-tick flicker ignored.
        let s1 = BalanceSyncSnapshot {
            ts_ms: 1,
            observed_equity_micro: 10_500_000_000,
            expected_equity_micro: 10_000_000_000,
            matched_external_flow_micro: 0,
            matched_external_ref: None,
            budget_delta_micro: 0,
        };
        assert!(rec.process_snapshot("live", &s1).is_none());
        // Bounce back cancels at Tier 1.
        let s2 = BalanceSyncSnapshot {
            ts_ms: 2,
            observed_equity_micro: 10_000_000_000,
            expected_equity_micro: 10_000_000_000,
            matched_external_flow_micro: 0,
            matched_external_ref: None,
            budget_delta_micro: 0,
        };
        assert!(rec.process_snapshot("live", &s2).is_none());

        // Real +$1,000 matched deposit after +$500 trading gain keeps NAV exactly 1.05.
        let nav_before = {
            rec.mark_equity(10_500_000_000);
            rec.twr_nav_nano
        };
        let dep = BalanceSyncSnapshot {
            ts_ms: 3,
            observed_equity_micro: 11_500_000_000,
            expected_equity_micro: 10_500_000_000,
            matched_external_flow_micro: 1_000_000_000,
            matched_external_ref: Some("dep_tx_42".to_string()),
            budget_delta_micro: 0,
        };
        let flw = rec.process_snapshot("live", &dep).expect("matched deposit");
        assert_eq!(flw.tier, 2);
        assert_eq!(rec.net_capital_micro, 11_000_000_000);
        assert!((rec.twr_nav_nano - nav_before).abs() <= 2);

        // Two consecutive unmatched -$250 deltas quarantine at Tier 3.
        let u1 = BalanceSyncSnapshot {
            ts_ms: 4,
            observed_equity_micro: 11_250_000_000,
            expected_equity_micro: 11_500_000_000,
            matched_external_flow_micro: 0,
            matched_external_ref: None,
            budget_delta_micro: 0,
        };
        assert!(rec.process_snapshot("live", &u1).is_none());
        let u2 = BalanceSyncSnapshot { ts_ms: 5, ..u1 };
        let q = rec.process_snapshot("live", &u2).expect("quarantined");
        assert_eq!(q.tier, 3);
        assert_eq!(q.status, FlowStatus::Quarantined);
        assert_eq!(q.delta_micro, -250_000_000);
    }
}
