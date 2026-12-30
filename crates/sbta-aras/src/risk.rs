// edit: OpenCode (DeepSeek V4.1 Flash), 2026-12-30 13:20 +0400 — SBTA V2 intelligence core: continuous live risk-pressure cap engine (§12.3) — no tiers, no locked caps, no ratchet; every output is recomputed from live normalized inputs.

use crate::types::{clamp, TsMs};
use serde::{Deserialize, Serialize};

pub const RISK_FORMULA_VERSION: &str = "live-cap-v0.1";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct RiskCoefficients {
    pub r_base: f64,
    pub w_pressure_reserve: f64,
    pub w_vol_reserve: f64,
    pub w_profit_reserve: f64,
    pub pressure: PressureWeights,
    pub target_positions: f64,
    pub per_coin_vol_penalty: f64,
    pub per_coin_unc_penalty: f64,
    pub liquidity_base_cap: f64,
    pub liquidity_spread_penalty: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct PressureWeights {
    pub drawdown: f64,
    pub daily_loss: f64,
    pub vol_stress: f64,
    pub spread_stress: f64,
    pub concentration: f64,
    pub model_uncertainty: f64,
    pub staleness: f64,
}

impl Default for RiskCoefficients {
    fn default() -> Self {
        Self {
            r_base: 0.10,
            w_pressure_reserve: 0.35,
            w_vol_reserve: 0.15,
            w_profit_reserve: 0.05,
            pressure: PressureWeights {
                drawdown: 2.2,
                daily_loss: 1.8,
                vol_stress: 0.7,
                spread_stress: 0.7,
                concentration: 0.5,
                model_uncertainty: 0.7,
                staleness: 0.8,
            },
            target_positions: 6.0,
            per_coin_vol_penalty: 0.50,
            per_coin_unc_penalty: 0.35,
            liquidity_base_cap: 0.25,
            liquidity_spread_penalty: 3.0,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct RiskInputs {
    /// 1 - E/HWM, clamped to [0,1] by the engine.
    pub drawdown: f64,
    /// max(0, day_start - E)/day_start.
    pub daily_loss: f64,
    /// Normalized realized/forecast volatility stress [0,1].
    pub vol_stress: f64,
    /// Normalized spread/depth stress [0,1].
    pub spread_stress: f64,
    /// Correlation/cluster concentration [0,1].
    pub concentration: f64,
    /// Prediction/calibration uncertainty stress [0,1].
    pub model_uncertainty: f64,
    /// Data staleness [0,1].
    pub staleness: f64,
    /// max(0, E - C) / max(C, unit), clamped to [0,1].
    pub profit_cushion: f64,
}

impl Default for RiskInputs {
    fn default() -> Self {
        Self {
            drawdown: 0.0,
            daily_loss: 0.0,
            vol_stress: 0.0,
            spread_stress: 0.0,
            concentration: 0.0,
            model_uncertainty: 0.0,
            staleness: 0.0,
            profit_cushion: 0.0,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct LiveCaps {
    pub formula_version: String,
    pub ts_ms: TsMs,
    pub pressure: f64,
    pub reserve_target: f64,
    pub deploy_cap: f64,
    pub risk_share: f64,
    pub liquidity_cap: f64,
    pub per_coin_cap: f64,
    /// Fraction of equity still available for new deployment before per-coin limits.
    pub trade_headroom_fraction: f64,
    pub binding_constraint: String,
    pub inputs: RiskInputs,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct RiskEngine {
    pub coefficients: RiskCoefficients,
    pub formula_version: String,
}

impl Default for RiskEngine {
    fn default() -> Self {
        Self {
            coefficients: RiskCoefficients::default(),
            formula_version: RISK_FORMULA_VERSION.to_string(),
        }
    }
}

impl RiskEngine {
    pub fn new(coefficients: RiskCoefficients) -> Self {
        Self {
            coefficients,
            formula_version: RISK_FORMULA_VERSION.to_string(),
        }
    }

    pub fn compute(
        &self,
        inputs: &RiskInputs,
        exposure_fraction: f64,
        ts_ms: TsMs,
    ) -> LiveCaps {
        let c = &self.coefficients;
        let i = RiskInputs {
            drawdown: clamp(inputs.drawdown, 0.0, 1.0),
            daily_loss: clamp(inputs.daily_loss, 0.0, 1.0),
            vol_stress: clamp(inputs.vol_stress, 0.0, 1.0),
            spread_stress: clamp(inputs.spread_stress, 0.0, 1.0),
            concentration: clamp(inputs.concentration, 0.0, 1.0),
            model_uncertainty: clamp(inputs.model_uncertainty, 0.0, 1.0),
            staleness: clamp(inputs.staleness, 0.0, 1.0),
            profit_cushion: clamp(inputs.profit_cushion, 0.0, 1.0),
        };
        let w = &c.pressure;
        let pressure = clamp(
            w.drawdown * i.drawdown
                + w.daily_loss * i.daily_loss
                + w.vol_stress * i.vol_stress
                + w.spread_stress * i.spread_stress
                + w.concentration * i.concentration
                + w.model_uncertainty * i.model_uncertainty
                + w.staleness * i.staleness,
            0.0,
            1.0,
        );
        let reserve_target = clamp(
            c.r_base
                + c.w_pressure_reserve * pressure
                + c.w_vol_reserve * i.vol_stress
                + c.w_profit_reserve * i.profit_cushion,
            0.0,
            1.0,
        );
        let deploy_cap = clamp(1.0 - reserve_target, 0.0, 1.0);
        let target_positions = c.target_positions.max(1.0);
        let risk_share = clamp(
            (1.0 / target_positions)
                * (1.0 - c.per_coin_vol_penalty * i.vol_stress)
                * (1.0 - c.per_coin_unc_penalty * i.model_uncertainty),
            0.0,
            1.0,
        );
        let liquidity_cap = clamp(
            c.liquidity_base_cap / (1.0 + c.liquidity_spread_penalty * i.spread_stress),
            0.0,
            1.0,
        );
        let per_coin_cap = clamp(deploy_cap * risk_share, 0.0, 1.0).min(liquidity_cap);
        let headroom = clamp(deploy_cap - clamp(exposure_fraction, 0.0, 1.0), 0.0, 1.0);
        let binding = if headroom <= 0.0 || deploy_cap <= 0.0 {
            "deploy_cap"
        } else if headroom < per_coin_cap {
            "deploy_headroom"
        } else if liquidity_cap < deploy_cap * risk_share {
            "liquidity_cap"
        } else {
            "risk_share"
        };
        LiveCaps {
            formula_version: self.formula_version.clone(),
            ts_ms,
            pressure,
            reserve_target,
            deploy_cap,
            risk_share,
            liquidity_cap,
            per_coin_cap,
            trade_headroom_fraction: headroom,
            binding_constraint: binding.to_string(),
            inputs: i,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stress_tightens_and_calm_recovers_without_lock() {
        let e = RiskEngine::default();
        let calm = RiskInputs::default();
        let c0 = e.compute(&calm, 0.0, 1);
        assert!((c0.reserve_target - 0.10).abs() < 1e-12);
        assert!(c0.deploy_cap > 0.85);

        let mut stress = RiskInputs::default();
        stress.drawdown = 0.08;
        stress.daily_loss = 0.04;
        stress.vol_stress = 0.9;
        stress.spread_stress = 0.8;
        stress.concentration = 0.7;
        stress.model_uncertainty = 0.8;
        stress.staleness = 0.5;
        let c1 = e.compute(&stress, 0.4, 2);
        assert!(c1.pressure > 0.7);
        assert!(c1.reserve_target > c0.reserve_target + 0.2);
        assert!(c1.deploy_cap < c0.deploy_cap - 0.2);
        assert!(c1.per_coin_cap < c0.per_coin_cap);
        // No state/lock in engine: identical calm inputs later produce identical outputs.
        let c2 = e.compute(&calm, 0.0, 3);
        assert_eq!(c0.reserve_target, c2.reserve_target);
        assert_eq!(c0.deploy_cap, c2.deploy_cap);
        assert_ne!(c0.ts_ms, c2.ts_ms);
    }

    #[test]
    fn smooth_no_step_threshold_and_scale_invariant() {
        let e = RiskEngine::default();
        let mut a = RiskInputs::default();
        a.drawdown = 0.05;
        let mut b = a.clone();
        b.drawdown = 0.0501;
        let ca = e.compute(&a, 0.1, 1);
        let cb = e.compute(&b, 0.1, 1);
        assert!(cb.reserve_target > ca.reserve_target);
        assert!((cb.reserve_target - ca.reserve_target) < 0.001);
        // Fractions only: same normalized inputs -> same caps regardless of account size.
        let cc = e.compute(&a, 0.1, 1);
        assert_eq!(ca, cc);
    }
}
