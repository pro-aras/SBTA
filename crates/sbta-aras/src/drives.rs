// edit: OpenCode (DeepSeek V4.1 Flash), 2026-12-30 13:16 +0400 — SBTA V2 intelligence core: seven homeostatic drives and appraisal.

use crate::types::{clamp, TsMs};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct DriveState {
    pub compliance: f64,
    pub capital_preservation: f64,
    pub growth: f64,
    pub liquidity: f64,
    pub understanding: f64,
    pub exploration: f64,
    pub coherence: f64,
    pub updated_ts: TsMs,
}

impl DriveState {
    pub fn initial(ts_ms: TsMs) -> Self {
        Self {
            compliance: 0.0,
            capital_preservation: 0.0,
            growth: 0.0,
            liquidity: 0.0,
            understanding: 0.3,
            exploration: 1.0,
            coherence: 0.0,
            updated_ts: ts_ms,
        }
    }

    pub fn dominant(&self) -> (&'static str, f64) {
        let entries: [(&'static str, f64); 7] = [
            ("compliance", self.compliance),
            ("capital_preservation", self.capital_preservation),
            ("growth", self.growth),
            ("liquidity", self.liquidity),
            ("understanding", self.understanding),
            ("exploration", self.exploration),
            ("coherence", self.coherence),
        ];
        let mut best = entries[0];
        for e in entries.iter() {
            if e.1 > best.1 {
                best = *e;
            }
        }
        best
    }

    pub fn max_deficit(&self) -> f64 {
        self.dominant().1
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct DriveInputs {
    pub violations: u32,
    pub drawdown: f64,
    pub equity_micro: i64,
    pub initial_equity_micro: i64,
    pub reserve_ratio: f64,
    pub reserve_target: f64,
    pub mean_abs_error: f64,
    pub error_scale: f64,
    pub outcomes: u64,
    pub stale_symbols: usize,
    pub symbols: usize,
}

pub fn appraise(inputs: &DriveInputs, ts_ms: TsMs) -> DriveState {
    let compliance = if inputs.violations > 0 { 1.0 } else { 0.0 };
    let capital_preservation = clamp(inputs.drawdown / 0.10, 0.0, 1.0);
    let growth = if inputs.initial_equity_micro > 0 && inputs.equity_micro < inputs.initial_equity_micro {
        clamp(
            (inputs.initial_equity_micro - inputs.equity_micro) as f64
                / inputs.initial_equity_micro as f64
                / 0.05,
            0.0,
            1.0,
        )
    } else {
        0.0
    };
    let liquidity = if inputs.reserve_target > 0.0 {
        clamp(
            (inputs.reserve_target - inputs.reserve_ratio) / inputs.reserve_target,
            0.0,
            1.0,
        )
    } else {
        0.0
    };
    let scale = if inputs.error_scale > 0.0 {
        inputs.error_scale
    } else {
        0.01
    };
    let understanding = if inputs.outcomes == 0 {
        0.35
    } else {
        clamp(inputs.mean_abs_error / scale, 0.0, 1.0)
    };
    let exploration = clamp(1.0 - inputs.outcomes as f64 / 50.0, 0.0, 1.0);
    let coherence = if inputs.symbols > 0 {
        clamp(inputs.stale_symbols as f64 / inputs.symbols as f64, 0.0, 1.0)
    } else {
        1.0
    };
    DriveState {
        compliance,
        capital_preservation,
        growth,
        liquidity,
        understanding,
        exploration,
        coherence,
        updated_ts: ts_ms,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drawdown_and_staleness_raise_drives() {
        let calm = DriveInputs {
            violations: 0,
            drawdown: 0.0,
            equity_micro: 100_000_000,
            initial_equity_micro: 100_000_000,
            reserve_ratio: 0.25,
            reserve_target: 0.2,
            mean_abs_error: 0.001,
            error_scale: 0.01,
            outcomes: 10,
            stale_symbols: 0,
            symbols: 10,
        };
        let s_calm = appraise(&calm, 1);
        assert_eq!(s_calm.compliance, 0.0);
        assert_eq!(s_calm.capital_preservation, 0.0);
        assert_eq!(s_calm.coherence, 0.0);
        let mut stressed = calm.clone();
        stressed.drawdown = 0.09;
        stressed.stale_symbols = 5;
        stressed.mean_abs_error = 0.009;
        let s_stress = appraise(&stressed, 2);
        assert!(s_stress.capital_preservation > 0.5);
        assert!(s_stress.coherence > 0.4);
        assert!(s_stress.understanding > s_calm.understanding);
        assert_eq!(s_stress.dominant().0, "capital_preservation");
    }
}
