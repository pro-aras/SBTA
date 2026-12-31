// SBTA V2 — Aras Alive Kernel orchestrating the Unified Open-Head Continuous Flow Core,
// 4-Source Screened Coins Constitutional Gate, Continuous Live Risk-Pressure Caps,
// Strictly Residualized Outcome-Maturity Learning, Integer Paper Twin, and Atomic CRC32C Slabs.

use crate::attention::{Attention, SalienceInput};
use crate::beliefs::{BeliefStore, SourceReliability};
use crate::calibration::{
    CalibrationRuntimeStatus, CalibrationStage, CalibrationStageStep, CalibrationSummary,
    CalibrationTracker, RecalibrationReport,
};
use crate::driver_copy::{
    compose_live_activity_summary, compute_readiness_pct, journal_entry_to_activity_item,
    sanitize_consumer_copy,
};
use crate::drives::{appraise, DriveInputs, DriveState};
use crate::features::{compute_panel_features, FeatureFrame, FEATURE_VERSION, MIN_FEATURE_BARS};
use crate::flow::{
    ContinuousFlowCore, FlowCoreConfig, FlowEpisodeSnapshot, FlowMetricsSummary,
};
use crate::intentions::{IntentionStatus, IntentionStore};
use crate::memory::{EpisodeOutcome, Memory, ProcedureStats};
use crate::paper::{ClosedTrade, PaperBroker};
use crate::params::{ParamRecord, ParamRegistry};
use crate::persist::{load_atomic_slab, save_atomic_slab, LoadReport, PersistError};
use crate::registry::{CoinScreenStatus, ScreenDecision, ScreenedCoinsRegistry};
use crate::risk::{LiveCaps, RiskCoefficients, RiskEngine, RiskInputs};
use crate::self_model::{SelfEditProposal, SelfModel};
use crate::situational::{
    build_full_market_check, build_historical_regime_profile, compute_calibrated_core_edge,
    compute_situational_decision_cycle, evaluate_emergency_floor_protections, sanitize_valid_bars,
    DecisionCycleReport, EmergencyFloorAlert, FullMarketCheck, HistoricalRegimeProfile,
    LiveMicrostructureReading, SituationalCoinInput, DECISION_INTERVAL_SECS, MAX_BARS_1D,
    MAX_BARS_4H, MAX_BARS_5M,
};
use crate::types::{
    canonical_halal_symbol, clamp, halal_coin_name, price_to_micro, ActivityKind, Bar, Fill,
    Identity, JournalEntry, LiveActivityItem, LiveActivitySnapshot, MarketWatchInput, Mode,
    SymbolForecastSnapshot, TsMs, WatchedSymbolStatus, APPROVED_HALAL_SYMBOLS,
};
use crate::weights::WeightUpdate;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::BTreeMap;
use std::path::Path;

const UPDATE_LAW_CFI: &str = "Sherman-Morrison overlap-discounted OU-Kalman readout + Basal/Apical CUSUM OpenFrozenBathAtlas + PermutedWire cross-coin adjacency + Student-t Laplace-RLS calibrator; updated strictly at outcome maturity";
const FORMULA_VERSION: &str = "aras-cfi-v0.4";
const PARAM_ID_DEFAULT: &str = "cfi_readout_w_out";
/// Bounded in-slab ring capacities keeping `ARASCFI2` strictly < 4 MB forever.
/// Full append-only history is persisted durably in SQLite WAL (`sbta-store`).
pub const MAX_IN_SLAB_JOURNAL: usize = 256;
pub const MAX_IN_SLAB_WEIGHT_UPDATES: usize = 128;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ArasConfig {
    pub horizon_bars: u32,
    pub min_history_bars: usize,
    pub max_history_bars: usize,
    pub predictor_id: String,
    pub rls_w_min: f64,
    pub rls_w_max: f64,
    pub predictor_decay_half_life_ms: u64,
    pub belief_half_life_ms: u64,
    pub score_lambda: f64,
    pub max_hold_bars: u32,
    pub fee_bps: f64,
    pub slippage_bps: f64,
    pub min_ticket_micro: i64,
    pub max_episodes: usize,
    pub assoc_half_life_ms: u64,
    pub case_k: usize,
    pub case_bandwidth: f64,
    pub consolidation_every: u32,
    pub consolidation_min_obs: usize,
    pub attention_capacity: usize,
    pub attn_ttl_ms: u64,
    pub stale_after_ms: u64,
    pub intention_ttl_ms: u64,
    pub learning_enabled: bool,
    pub memory_enabled: bool,
    #[serde(default = "default_true")]
    pub atlas_enabled: bool,
    #[serde(default = "default_flow_seed")]
    pub flow_seed: u64,
    #[serde(default)]
    pub yoked_shuffle_seed: Option<u64>,
    pub risk: RiskCoefficients,
    pub feature_version: String,
    pub formula_version: String,
}

fn default_true() -> bool {
    true
}

fn default_flow_seed() -> u64 {
    2026_1230
}

impl Default for ArasConfig {
    fn default() -> Self {
        Self {
            horizon_bars: 3,
            min_history_bars: MIN_FEATURE_BARS,
            max_history_bars: 240,
            predictor_id: PARAM_ID_DEFAULT.to_string(),
            rls_w_min: -45.0,
            rls_w_max: 45.0,
            predictor_decay_half_life_ms: 14 * 24 * 3600 * 1000,
            belief_half_life_ms: 2 * 3600 * 1000,
            score_lambda: 0.25,
            max_hold_bars: 6,
            fee_bps: 3.0,
            slippage_bps: 2.0,
            min_ticket_micro: 6_250_000,
            max_episodes: 512,
            assoc_half_life_ms: 6 * 3600 * 1000,
            case_k: 8,
            case_bandwidth: 0.75,
            consolidation_every: 10,
            consolidation_min_obs: 3,
            attention_capacity: 8,
            attn_ttl_ms: 3600 * 1000,
            stale_after_ms: 5 * 60 * 1000,
            intention_ttl_ms: 24 * 3600 * 1000,
            learning_enabled: true,
            memory_enabled: true,
            atlas_enabled: true,
            flow_seed: default_flow_seed(),
            yoked_shuffle_seed: None,
            risk: RiskCoefficients::default(),
            feature_version: FEATURE_VERSION.to_string(),
            formula_version: FORMULA_VERSION.to_string(),
        }
    }
}

impl ArasConfig {
    pub fn round_trip_cost_bps(&self) -> f64 {
        2.0 * (self.fee_bps.max(0.0) + self.slippage_bps.max(0.0))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct PendingOutcome {
    pub episode_id: u64,
    pub symbol: String,
    pub entry_close: f64,
    pub entry_ts: TsMs,
    pub remaining_bars: u32,
    pub flow_snap: FlowEpisodeSnapshot,
    pub dominant_atom: Option<usize>,
    pub model_pred_bps: f64,
    pub final_pred_bps: f64,
    pub sigma_bps: f64,
    pub p_up_net: f64,
    pub action: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct OutcomeReport {
    pub episode_id: u64,
    pub symbol: String,
    pub ts_ms: TsMs,
    pub realized_gross_bps: f64,
    pub realized_net_bps: f64,
    #[serde(default)]
    pub pred_gross_bps: f64,
    pub model_pred_bps: f64,
    pub final_pred_bps: f64,
    pub sigma_bps: f64,
    #[serde(default = "default_half_prob")]
    pub p_up_net: f64,
    pub model_error_bps: f64,
    pub final_error_bps: f64,
    pub correct_direction: bool,
    pub weighted_update: bool,
    pub predictor_updates: u64,
    pub consolidation_triggered: bool,
}

fn default_half_prob() -> f64 {
    0.5
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct CycleReport {
    pub symbol: String,
    pub ts_ms: TsMs,
    pub bar_index: usize,
    pub action: String,
    pub reason: String,
    pub prediction_bps: Option<f64>,
    pub model_bps: Option<f64>,
    pub memory_bps: Option<f64>,
    pub belief_bps: Option<f64>,
    pub sigma_bps: Option<f64>,
    pub score: Option<f64>,
    pub episode_id: Option<u64>,
    pub fill_id: Option<u64>,
    pub matured: Vec<OutcomeReport>,
    pub equity_micro: i64,
    pub caps: LiveCaps,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct HeartbeatReport {
    pub ts_ms: TsMs,
    pub caps: LiveCaps,
    pub stale_symbols: Vec<String>,
    pub opened_resync: Vec<String>,
    pub drive_dominant: String,
    pub equity_micro: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Default)]
pub struct MemoryTrace {
    pub atlas_residual_bps: f64,
    pub case_bias_bps: f64,
    pub proto_transition_bps: f64,
    pub semantic_bias_bps: f64,
    pub total_bps: f64,
    pub active_atoms: Vec<usize>,
    pub case_ids: Vec<u64>,
    pub proto_matched_edges: usize,
    pub semantic_ids: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ReplayEvent {
    Bar { symbol: String, bar: Bar },
    Heartbeat { ts_ms: TsMs },
}

fn default_flow_core() -> ContinuousFlowCore {
    ContinuousFlowCore::new(FlowCoreConfig::default())
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Aras {
    pub identity: Identity,
    pub config: ArasConfig,
    pub mode: Mode,
    pub kill_switch: bool,
    pub autonomy_paused: bool,
    pub constitution_violations: u64,

    #[serde(default)]
    pub registry: ScreenedCoinsRegistry,
    #[serde(default = "default_flow_core")]
    pub flow: ContinuousFlowCore,
    pub params: ParamRegistry,
    pub beliefs: BeliefStore,
    pub source_reliability: BTreeMap<String, SourceReliability>,
    pub memory: Memory,
    pub attention: Attention,
    pub drives: DriveState,
    pub intentions: IntentionStore,
    pub self_model: SelfModel,
    pub paper: PaperBroker,

    pub marks_micro: BTreeMap<String, i64>,
    pub bars: BTreeMap<String, Vec<Bar>>,
    pub pending: BTreeMap<String, Vec<PendingOutcome>>,
    pub last_bar_ts: BTreeMap<String, TsMs>,
    #[serde(default)]
    pub last_spread_stress: f64,
    #[serde(default)]
    pub live_micro: BTreeMap<String, (f64, f64)>,

    pub journal: Vec<JournalEntry>,
    pub next_journal_seq: u64,
    pub weight_updates: Vec<WeightUpdate>,
    pub calibration: CalibrationTracker,

    pub risk_engine: RiskEngine,
    pub caps: LiveCaps,
    pub hwm_micro: i64,
    pub day_start_equity_micro: i64,
    pub contributed_capital_micro: i64,
    pub day_index: u64,

    pub episodes_recorded: u64,
    pub outcomes_matured: u64,
    pub consolidations: u64,
    pub born_ts: TsMs,
    pub updated_ts: TsMs,

    #[serde(default)]
    pub last_forecasts: BTreeMap<String, SymbolForecastSnapshot>,
    #[serde(default)]
    pub calibration_runtime: CalibrationRuntimeStatus,
    #[serde(default)]
    pub bars_1d: BTreeMap<String, Vec<Bar>>,
    #[serde(default)]
    pub bars_4h: BTreeMap<String, Vec<Bar>>,
    #[serde(default)]
    pub bars_5m: BTreeMap<String, Vec<Bar>>,
    #[serde(default)]
    pub live_micro_detail: BTreeMap<String, LiveMicrostructureReading>,
    #[serde(default)]
    pub next_decision_cycle_id: u64,
    #[serde(default)]
    pub last_decision_cycle: Option<DecisionCycleReport>,
}

struct PredCtx {
    frame: FeatureFrame,
    flow_snap: FlowEpisodeSnapshot,
    dominant_atom: Option<usize>,
    pred_gross_bps: f64,
    model_bps: f64,
    memory_bps: f64,
    final_bps: f64,
    sigma_bps: f64,
    p_up_net: f64,
    score: f64,
    memory_trace: MemoryTrace,
}

impl Aras {
    pub fn new(aras_id: &str, starting_cash_micro: i64, config: ArasConfig, born_ts: TsMs) -> Self {
        Self::with_registry(
            aras_id,
            starting_cash_micro,
            config,
            ScreenedCoinsRegistry::embedded_v1(),
            born_ts,
        )
    }

    pub fn with_registry(
        aras_id: &str,
        starting_cash_micro: i64,
        config: ArasConfig,
        registry: ScreenedCoinsRegistry,
        born_ts: TsMs,
    ) -> Self {
        assert!(
            starting_cash_micro > 0,
            "starting paper cash must be positive"
        );
        let mut flow_cfg = FlowCoreConfig::default();
        flow_cfg.in_dim = crate::features::FEATURE_DIM;
        flow_cfg.seed = config.flow_seed;
        flow_cfg.atlas_enabled = config.atlas_enabled && config.memory_enabled;
        flow_cfg.horizon_bars = config.horizon_bars.max(1);
        let flow = ContinuousFlowCore::new_with_yoked(flow_cfg, config.yoked_shuffle_seed);

        let mut params = ParamRegistry::new();
        let bounds = vec![(config.rls_w_min, config.rls_w_max); flow.psi_dim];
        let mut record = ParamRecord::new(
            &config.predictor_id,
            "cfi_cortical_readout",
            flow.w_out.clone(),
            vec![0.0; flow.psi_dim],
            bounds,
            UPDATE_LAW_CFI,
            flow.cfg.stream_lr,
            0.998,
            config.predictor_decay_half_life_ms,
            born_ts,
            &config.formula_version,
        );
        record.notes =
            "Unified Open-Head Continuous Flow cortical readout over skip + SSM/KDA hidden representation"
                .to_string();
        params.insert(record);

        let mut source_reliability = BTreeMap::new();
        source_reliability.insert(
            "cfi_flow".to_string(),
            SourceReliability::new("cfi_flow"),
        );

        let memory = Memory::new(config.max_episodes);
        let attention = Attention::new(config.attention_capacity);
        let risk_engine = RiskEngine::new(config.risk.clone());
        let caps = risk_engine.compute(&RiskInputs::default(), 0.0, born_ts);

        let init_cal = CalibrationRuntimeStatus::from_stage(
            1,
            "startup",
            CalibrationStage::Ready,
            born_ts,
            born_ts,
            APPROVED_HALAL_SYMBOLS.len(),
            0,
            crate::features::FEATURE_DIM,
            0,
            0,
            true,
            (caps.reserve_target * 100.0).round() as u32,
            (caps.per_coin_cap * 100.0).round() as u32,
        );

        let mut aras = Self {
            identity: Identity {
                aras_id: aras_id.to_string(),
                born_ts_ms: born_ts,
                boot_count: 1,
            },
            config,
            mode: Mode::Paper,
            kill_switch: false,
            autonomy_paused: false,
            constitution_violations: 0,
            registry,
            flow,
            params,
            beliefs: BeliefStore::new(),
            source_reliability,
            memory,
            attention,
            drives: DriveState::initial(born_ts),
            intentions: IntentionStore::new(),
            self_model: SelfModel::new(),
            paper: PaperBroker::new(starting_cash_micro),
            marks_micro: BTreeMap::new(),
            bars: BTreeMap::new(),
            pending: BTreeMap::new(),
            last_bar_ts: BTreeMap::new(),
            last_spread_stress: 0.0,
            live_micro: BTreeMap::new(),
            journal: Vec::new(),
            next_journal_seq: 1,
            weight_updates: Vec::new(),
            calibration: CalibrationTracker::new(),
            risk_engine,
            caps,
            hwm_micro: starting_cash_micro,
            day_start_equity_micro: starting_cash_micro,
            contributed_capital_micro: starting_cash_micro,
            day_index: born_ts / 86_400_000,
            episodes_recorded: 0,
            outcomes_matured: 0,
            consolidations: 0,
            born_ts,
            updated_ts: born_ts,
            last_forecasts: BTreeMap::new(),
            calibration_runtime: init_cal,
            bars_1d: BTreeMap::new(),
            bars_4h: BTreeMap::new(),
            bars_5m: BTreeMap::new(),
            live_micro_detail: BTreeMap::new(),
            next_decision_cycle_id: 1,
            last_decision_cycle: None,
        };

        aras.log_journal(
            born_ts,
            "booted",
            None,
            "Aras Unified Continuous Flow Core initialized in paper mode; live mode locked",
            Some(json!({
                "aras_id": aras.identity.aras_id,
                "mode": aras.mode,
                "registry_id": aras.registry.registry_id,
                "registry_crc32c": format!("{:08x}", aras.registry.snapshot_crc32c),
                "tradable_green_coins": aras.registry.tradable_green_symbols().len(),
                "paper_cash_micro": aras.paper.cash_micro,
                "formula_version": aras.config.formula_version,
                "feature_version": aras.config.feature_version,
                "learning_enabled": aras.config.learning_enabled,
                "memory_enabled": aras.config.memory_enabled,
                "atlas_enabled": aras.config.atlas_enabled
            })),
        );
        aras
    }

    fn log_journal(
        &mut self,
        ts_ms: TsMs,
        kind: &str,
        symbol: Option<&str>,
        message: impl Into<String>,
        data: Option<serde_json::Value>,
    ) -> String {
        let seq = self.next_journal_seq;
        self.next_journal_seq = self.next_journal_seq.saturating_add(1);
        self.journal.push(JournalEntry {
            seq,
            ts_ms,
            kind: kind.to_string(),
            symbol: symbol.map(|s| s.to_string()),
            message: message.into(),
            data,
        });
        if self.journal.len() > MAX_IN_SLAB_JOURNAL {
            let excess = self.journal.len() - MAX_IN_SLAB_JOURNAL;
            self.journal.drain(0..excess);
        }
        format!("ev:{seq}")
    }

    pub fn journal_tail(&self, n: usize) -> &[JournalEntry] {
        let start = self.journal.len().saturating_sub(n);
        &self.journal[start..]
    }

    pub fn journal_since(&self, last_seq: u64) -> Vec<&JournalEntry> {
        self.journal.iter().filter(|e| e.seq > last_seq).collect()
    }

    pub fn weight_updates_since(&self, last_updates: u64) -> Vec<&WeightUpdate> {
        self.weight_updates
            .iter()
            .filter(|w| w.updates > last_updates)
            .collect()
    }

    pub fn state_digest(&self) -> String {
        let bytes = serde_json::to_vec(self).unwrap_or_default();
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for b in bytes {
            h ^= b as u64;
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
        format!("{h:016x}")
    }

    pub fn to_snapshot_json(&self) -> Result<String, String> {
        serde_json::to_string(self).map_err(|e| format!("snapshot serialize: {e}"))
    }

    pub fn from_snapshot_json(json: &str) -> Result<Self, String> {
        serde_json::from_str(json).map_err(|e| format!("snapshot parse: {e}"))
    }

    /// Saves state as a transactional `CRC32C`-verified binary slab (with `.prev` backup).
    pub fn save_snapshot(&self, path: &Path) -> Result<(), String> {
        self.save_slab(path)
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    /// Loads state from either a V2 `CRC32C` slab (with `.prev` fallback) or legacy V1 JSON.
    pub fn load_snapshot(path: &Path) -> Result<Self, String> {
        Self::load_slab(path)
            .map(|r| r.state)
            .map_err(|e| e.to_string())
    }

    pub fn save_slab(&self, path: &Path) -> Result<(usize, u32), PersistError> {
        save_atomic_slab(path, self)
    }

    pub fn load_slab(path: &Path) -> Result<LoadReport<Self>, PersistError> {
        load_atomic_slab(path)
    }

    pub fn boot_after_restore(mut self, ts_ms: TsMs) -> Self {
        self.identity.boot_count = self.identity.boot_count.saturating_add(1);
        self.updated_ts = self.updated_ts.max(ts_ms);
        let expired = self.intentions.expire(ts_ms);
        self.log_journal(
            ts_ms,
            "booted",
            None,
            format!(
                "restored snapshot: boot_count={} atoms={} beliefs={} episodes={} intentions_open={} expired={}",
                self.identity.boot_count,
                self.flow.atlas.atoms.len(),
                self.beliefs.len(),
                self.memory.episodes.len(),
                self.intentions.open_items().len(),
                expired.len()
            ),
            Some(json!({
                "restored": true,
                "boot_count": self.identity.boot_count,
                "open_head_atoms": self.flow.atlas.atoms.len(),
                "beliefs": self.beliefs.len(),
                "episodes": self.memory.episodes.len(),
                "episodes_recorded": self.episodes_recorded,
                "open_intentions": self.intentions.open_items().len(),
                "expired_intentions": expired,
                "paper_cash_micro": self.paper.cash_micro,
            })),
        );
        self
    }

    pub fn attempt_set_mode(&mut self, mode: Mode, ts_ms: TsMs) -> Result<(), String> {
        if mode == Mode::LiveLocked {
            self.constitution_violations = self.constitution_violations.saturating_add(1);
            self.log_journal(
                ts_ms,
                "constitution_reject",
                None,
                "rejected attempt to enter live mode; live is constitutionally locked",
                Some(json!({"attempted_mode": mode, "violations": self.constitution_violations})),
            );
            return Err("live_mode_locked: live trading is constitutionally locked".to_string());
        }
        self.mode = mode;
        self.log_journal(
            ts_ms,
            "mode",
            None,
            format!("mode set to {:?}", self.mode),
            Some(json!({"mode": self.mode})),
        );
        Ok(())
    }

    pub fn set_kill_switch(&mut self, engaged: bool, ts_ms: TsMs) {
        self.kill_switch = engaged;
        self.log_journal(
            ts_ms,
            "kill_switch",
            None,
            if engaged {
                "kill switch engaged: no new paper orders; recording and evaluation continue"
            } else {
                "kill switch released"
            },
            Some(json!({"engaged": engaged})),
        );
    }

    pub fn set_autonomy_paused(&mut self, paused: bool, ts_ms: TsMs) {
        self.autonomy_paused = paused;
        self.log_journal(
            ts_ms,
            "autonomy_paused",
            None,
            if paused {
                "autonomy paused: intention dispatch stopped; data/paper twin continue"
            } else {
                "autonomy resumed"
            },
            Some(json!({"paused": paused})),
        );
    }

    pub fn on_live_microstructure(&mut self, symbol: &str, taker_buy_ratio: f64, trade_burst_z: f64) {
        if taker_buy_ratio.is_finite() && trade_burst_z.is_finite() {
            let tbr = taker_buy_ratio.clamp(0.0, 1.0);
            let tbz = trade_burst_z.clamp(-6.0, 6.0);
            self.live_micro.insert(symbol.to_string(), (tbr, tbz));
            if let Some(canon) = canonical_halal_symbol(symbol) {
                let pair = format!("{canon}USDT");
                self.live_micro.insert(pair.clone(), (tbr, tbz));
                let prev = self.live_micro_detail.get(&pair).cloned().unwrap_or_default();
                self.live_micro_detail.insert(
                    pair,
                    LiveMicrostructureReading {
                        ts_ms: self.updated_ts.max(prev.ts_ms).max(1),
                        taker_buy_ratio: tbr,
                        taker_buy_pct: tbr * 100.0,
                        order_flow_imbalance: (2.0 * tbr - 1.0).clamp(-1.0, 1.0),
                        trade_burst_z: tbz,
                        trade_count: prev.trade_count,
                        spread_pct: prev.spread_pct,
                    },
                );
            }
        }
    }

    /// Enriched live microstructure update recording taker-buy ratio, trade-intensity burst z-score,
    /// trade count, and live bid/ask spread (`spread_pct = (ask - bid) / mid * 100.0`) across approved Halal pairs.
    pub fn on_live_microstructure_detail(
        &mut self,
        symbol: &str,
        taker_buy_ratio: f64,
        trade_burst_z: f64,
        trade_count: u64,
        spread_pct: f64,
        ts_ms: TsMs,
    ) {
        if !taker_buy_ratio.is_finite() || !trade_burst_z.is_finite() || ts_ms == 0 {
            return;
        }
        let tbr = taker_buy_ratio.clamp(0.0, 1.0);
        let tbz = trade_burst_z.clamp(-6.0, 6.0);
        let sp = if spread_pct.is_finite() && spread_pct >= 0.0 {
            Some(spread_pct.clamp(0.0, 5.0))
        } else {
            None
        };
        self.live_micro.insert(symbol.to_string(), (tbr, tbz));
        if let Some(canon) = canonical_halal_symbol(symbol) {
            let pair = format!("{canon}USDT");
            self.live_micro.insert(pair.clone(), (tbr, tbz));
            self.live_micro_detail.insert(
                pair,
                LiveMicrostructureReading {
                    ts_ms,
                    taker_buy_ratio: tbr,
                    taker_buy_pct: tbr * 100.0,
                    order_flow_imbalance: (2.0 * tbr - 1.0).clamp(-1.0, 1.0),
                    trade_burst_z: tbz,
                    trade_count,
                    spread_pct: sp,
                },
            );
        }
    }

    // ---------------------------------------------------------------------
    // Market event processing
    // ---------------------------------------------------------------------

    pub fn on_bar(&mut self, symbol: &str, bar: Bar) -> CycleReport {
        let cfg = self.config.clone();
        let ts = bar.close_time_ms;

        let invalid = !(bar.open.is_finite()
            && bar.high.is_finite()
            && bar.low.is_finite()
            && bar.close.is_finite()
            && bar.volume.is_finite())
            || bar.close <= 0.0
            || bar.open <= 0.0
            || bar.low <= 0.0
            || bar.high < bar.low
            || bar.high < bar.open.max(bar.close) - 1e-9
            || bar.low > bar.open.min(bar.close) + 1e-9
            || bar.volume < 0.0;
        if invalid {
            let caps = self.caps.clone();
            let bar_index = self.bars.get(symbol).map(|h| h.len()).unwrap_or(0);
            self.log_journal(
                ts,
                "bad_bar",
                Some(symbol),
                "skipped invalid OHLCV bar (fail closed for this event)",
                Some(json!({"bar": bar})),
            );
            return CycleReport {
                symbol: symbol.to_string(),
                ts_ms: ts,
                bar_index,
                action: "skipped_bad_bar".to_string(),
                reason: "invalid_ohlcv".to_string(),
                prediction_bps: None,
                model_bps: None,
                memory_bps: None,
                belief_bps: None,
                sigma_bps: None,
                score: None,
                episode_id: None,
                fill_id: None,
                matured: Vec::new(),
                equity_micro: self.paper.equity_micro(&self.marks_micro),
                caps,
            };
        }

        let duplicate = self
            .bars
            .get(symbol)
            .and_then(|h| h.last())
            .map(|b| bar.close_time_ms <= b.close_time_ms)
            .unwrap_or(false);
        if duplicate {
            let caps = self.caps.clone();
            let bar_index = self.bars.get(symbol).map(|h| h.len()).unwrap_or(0);
            self.log_journal(
                ts,
                "duplicate_bar_skipped",
                Some(symbol),
                "bar close_time not newer than stored bar; skipped",
                Some(json!({"close_time_ms": bar.close_time_ms})),
            );
            return CycleReport {
                symbol: symbol.to_string(),
                ts_ms: ts,
                bar_index,
                action: "skipped_duplicate".to_string(),
                reason: "non_increasing_close_time".to_string(),
                prediction_bps: None,
                model_bps: None,
                memory_bps: None,
                belief_bps: None,
                sigma_bps: None,
                score: None,
                episode_id: None,
                fill_id: None,
                matured: Vec::new(),
                equity_micro: self.paper.equity_micro(&self.marks_micro),
                caps,
            };
        }

        let bar_index = {
            let hist = self.bars.entry(symbol.to_string()).or_default();
            hist.push(bar.clone());
            if hist.len() > cfg.max_history_bars {
                let excess = hist.len() - cfg.max_history_bars;
                hist.drain(0..excess);
            }
            hist.len()
        };
        let mark_micro = price_to_micro(bar.close);
        self.marks_micro.insert(symbol.to_string(), mark_micro);
        self.last_bar_ts.insert(symbol.to_string(), ts);
        self.updated_ts = self.updated_ts.max(ts);

        self.close_goal(
            &format!("resync:{symbol}"),
            IntentionStatus::Done,
            "fresh bar arrived",
            ts,
            Some(symbol),
        );

        // Mature outcomes whose declared horizon ends at this bar close.
        let due: Vec<PendingOutcome> = {
            let pend = self.pending.entry(symbol.to_string()).or_default();
            let mut remain = Vec::new();
            let mut due = Vec::new();
            for mut p in std::mem::take(pend) {
                p.remaining_bars = p.remaining_bars.saturating_sub(1);
                if p.remaining_bars == 0 {
                    due.push(p);
                } else {
                    remain.push(p);
                }
            }
            *pend = remain;
            due
        };
        let mut matured_reports = Vec::new();
        for p in due {
            matured_reports.push(self.mature_pending(p, bar.close, ts, &cfg));
        }

        if let Some(pos) = self.paper.positions.get_mut(symbol) {
            pos.bars_held = pos.bars_held.saturating_add(1);
        }

        self.decay_time(ts, &cfg);

        // Constitutional 4-source Screened Coins evaluation BEFORE warmup or new risk!
        let screen: ScreenDecision = self.registry.evaluate(symbol);
        if self.paper.is_long(symbol) && screen.requires_unwind_if_held && !self.kill_switch {
            let unwind_tag = match screen.status {
                CoinScreenStatus::AmberNoNewEntries => "unwind_amber",
                CoinScreenStatus::RedExcluded => "unwind_red",
                CoinScreenStatus::InsufficientCoverage => "unwind_unscreened",
                CoinScreenStatus::TradableGreen => "unwind_policy",
            };
            if let Ok(closed) = self.paper.sell_all(
                ts,
                symbol,
                mark_micro,
                cfg.fee_bps,
                cfg.slippage_bps,
                unwind_tag,
            ) {
                let fid = closed.fill.id;
                self.handle_closed_trade(&closed, ts, &cfg);
                self.log_journal(
                    ts,
                    "shariah_unwind",
                    Some(symbol),
                    format!(
                        "deterministic Screened Coins unwind ({unwind_tag}): status={:?} covered={}/4 registry={}",
                        screen.status, screen.covered_sources, screen.registry_id
                    ),
                    Some(json!({
                        "screen": screen,
                        "fill_id": fid
                    })),
                );
                let post_caps = self.recompute_caps(ts, 0.2, self.last_spread_stress, 30.0, true, &cfg);
                self.refresh_drives(ts, &cfg);
                return CycleReport {
                    symbol: symbol.to_string(),
                    ts_ms: ts,
                    bar_index,
                    action: "sell".to_string(),
                    reason: format!("exit:{unwind_tag}"),
                    prediction_bps: None,
                    model_bps: None,
                    memory_bps: None,
                    belief_bps: None,
                    sigma_bps: None,
                    score: None,
                    episode_id: None,
                    fill_id: Some(fid),
                    matured: matured_reports,
                    equity_micro: self.paper.equity_micro(&self.marks_micro),
                    caps: post_caps,
                };
            }
        }

        // Causal 24-channel physical + intrabar order-flow + cross-coin panel feature frame.
        let frame_opt: Option<FeatureFrame> = if bar_index >= cfg.min_history_bars {
            let micro = self.live_micro.get(symbol).copied();
            compute_panel_features(
                symbol,
                self.bars.get(symbol).map(|h| h.as_slice()).unwrap_or(&[]),
                &self.bars,
                ts,
                micro,
            )
        } else {
            None
        };

        let mut ctx_opt: Option<PredCtx> = None;
        if let Some(frame) = frame_opt {
            self.last_spread_stress = frame.spread_stress;
            let novelty_att = self.attention.novelty_for(symbol, ts, 15 * 60 * 1000);
            let relevance = if self.paper.is_long(symbol) { 1.0 } else { 0.5 };
            self.attention.attend(
                "market",
                symbol,
                SalienceInput {
                    surprise: 0.2,
                    risk: clamp(frame.vol_stress, 0.05, 1.0),
                    novelty: novelty_att,
                    relevance,
                    freshness: 1.0,
                },
                ts,
                cfg.attn_ttl_ms,
            );

            let rt_cost = cfg.round_trip_cost_bps();
            let h_vol = frame.horizon_vol_bps(cfg.horizon_bars);
            let flow_pred = self.flow.step_predict(
                symbol,
                &frame.phi,
                h_vol,
                rt_cost,
                cfg.learning_enabled,
            );

            let dominant_atom = flow_pred.active_atoms.first().map(|&(idx, _)| idx);
            let model_bps = flow_pred.base_gross_bps - rt_cost;

            let (memory_bps, memory_trace) = if cfg.memory_enabled {
                let case = self.memory.recall_cases(
                    &flow_pred.snapshot.ctx,
                    cfg.case_k,
                    cfg.case_bandwidth,
                );
                let (proto_bps, proto_edges) = dominant_atom
                    .map(|a| self.memory.proto_graph.transition_residual_bps(symbol, a))
                    .unwrap_or((0.0, 0));
                let sem = self.memory.semantic_recall(symbol, dominant_atom);
                // Blend open-head atlas residual with strongly shrunk episodic/semantic refinements
                // discounted by Sherman-Morrison cross-coin correlation multiplier (zero double-counting).
                let cross_div = self.flow.cross_correlation_multiplier().max(1.0);
                let aux = (0.03 * case.residual_bps + 0.02 * proto_bps + 0.03 * sem.residual_bps)
                    / cross_div;
                let total_mem = clamp(flow_pred.atlas_residual_bps + aux, -80.0, 80.0);
                (
                    total_mem,
                    MemoryTrace {
                        atlas_residual_bps: flow_pred.atlas_residual_bps,
                        case_bias_bps: case.residual_bps,
                        proto_transition_bps: proto_bps,
                        semantic_bias_bps: sem.residual_bps,
                        total_bps: total_mem,
                        active_atoms: flow_pred.active_atoms.iter().map(|&(i, _)| i).collect(),
                        case_ids: case.case_ids,
                        proto_matched_edges: proto_edges,
                        semantic_ids: sem.ids,
                    },
                )
            } else {
                (0.0, MemoryTrace::default())
            };

            // Strictly residualized net forecast: base cortical net + residual memory (ZERO triple-counting!).
            let final_bps = clamp(model_bps + memory_bps, -220.0, 220.0);
            let pred_gross_bps = final_bps + rt_cost;
            let sigma_bps = flow_pred.sigma_bps;
            let p_up_net = self.flow.calibrated_p_up(
                final_bps,
                sigma_bps,
                &flow_pred.snapshot.x_bar,
                &flow_pred.active_atoms,
                cfg.learning_enabled,
            );
            let score = final_bps - cfg.score_lambda * sigma_bps;

            let mut flow_snap = flow_pred.snapshot;
            flow_snap.pred_gross_bps = pred_gross_bps;
            flow_snap.pred_net_bps = final_bps;

            ctx_opt = Some(PredCtx {
                frame,
                flow_snap,
                dominant_atom,
                pred_gross_bps,
                model_bps,
                memory_bps,
                final_bps,
                sigma_bps,
                p_up_net,
                score,
                memory_trace,
            });
        }

        let vol_stress = ctx_opt
            .as_ref()
            .map(|c| c.frame.vol_stress)
            .unwrap_or(0.2);
        let spread_stress = ctx_opt
            .as_ref()
            .map(|c| c.frame.spread_stress)
            .unwrap_or(self.last_spread_stress);
        let sigma_for_risk = ctx_opt.as_ref().map(|c| c.sigma_bps).unwrap_or(30.0);
        let decision_caps =
            self.recompute_caps(ts, vol_stress, spread_stress, sigma_for_risk, true, &cfg);
        self.refresh_drives(ts, &cfg);

        let mut action = "warming_up".to_string();
        let mut reason = format!(
            "history {}/{} bars",
            bar_index.min(cfg.min_history_bars),
            cfg.min_history_bars
        );
        let mut episode_id: Option<u64> = None;
        let mut fill_id: Option<u64> = None;
        let mut pred_bps_out: Option<f64> = None;
        let mut model_bps_out: Option<f64> = None;
        let mut memory_bps_out: Option<f64> = None;
        let mut belief_bps_out: Option<f64> = None;
        let mut sigma_out: Option<f64> = None;
        let mut score_out: Option<f64> = None;

        if let Some(ctx) = ctx_opt {
            pred_bps_out = Some(ctx.final_bps);
            model_bps_out = Some(ctx.model_bps);
            memory_bps_out = Some(ctx.memory_bps);
            // Reported purely as diagnostic probability-implied shift, never double-added to `final_bps`.
            belief_bps_out = Some(0.0);
            sigma_out = Some(ctx.sigma_bps);
            score_out = Some(ctx.score);

            let long = self.paper.is_long(symbol);
            let bars_held = self
                .paper
                .position(symbol)
                .map(|p| p.bars_held)
                .unwrap_or(0);
            let mut closed_trade: Option<ClosedTrade> = None;
            let mut buy_fill: Option<Fill> = None;
            let mut intended_entry_episode: Option<u64> = None;

            if self.kill_switch {
                action = "blocked_kill".to_string();
                reason = "kill_switch_active".to_string();
            } else if self.autonomy_paused {
                action = "blocked_paused".to_string();
                reason = "autonomy_paused".to_string();
            } else if long {
                let exit = ctx.final_bps <= 0.0 || bars_held >= cfg.max_hold_bars;
                if exit {
                    let exit_reason = if bars_held >= cfg.max_hold_bars {
                        "max_hold"
                    } else {
                        "signal_nonpositive"
                    };
                    match self.paper.sell_all(
                        ts,
                        symbol,
                        mark_micro,
                        cfg.fee_bps,
                        cfg.slippage_bps,
                        exit_reason,
                    ) {
                        Ok(closed) => {
                            fill_id = Some(closed.fill.id);
                            action = "sell".to_string();
                            reason = format!("exit:{exit_reason}");
                            closed_trade = Some(closed);
                        }
                        Err(e) => {
                            action = "hold".to_string();
                            reason = format!("sell_rejected:{e}");
                        }
                    }
                } else {
                    action = "hold".to_string();
                    reason = format!(
                        "long_signal(final={:.2}bps held_bars={})",
                        ctx.final_bps, bars_held
                    );
                }
            } else if !screen.allows_new_buy {
                action = "blocked_screen".to_string();
                reason = screen.reason_code.clone();
            } else if ctx.score > 0.0 {
                let target_notional = self.prospective_buy_notional_micro(
                    ts,
                    &decision_caps,
                    mark_micro,
                    vol_stress,
                    spread_stress,
                    sigma_for_risk,
                    &cfg,
                );
                if target_notional < cfg.min_ticket_micro {
                    action = "abstain".to_string();
                    reason = format!(
                        "below_min_ticket(target_micro={target_notional},min_micro={})",
                        cfg.min_ticket_micro
                    );
                } else {
                    let ep_next = self.memory.next_episode_id;
                    match self.paper.buy(
                        ts,
                        symbol,
                        target_notional,
                        mark_micro,
                        cfg.fee_bps,
                        cfg.slippage_bps,
                        "net_score_positive",
                        ep_next,
                    ) {
                        Ok(fill) => {
                            fill_id = Some(fill.id);
                            action = "buy".to_string();
                            reason = format!("score_positive(score={:.2}bps)", ctx.score);
                            intended_entry_episode = Some(ep_next);
                            buy_fill = Some(fill);
                        }
                        Err(e) => {
                            action = "abstain".to_string();
                            reason = format!("buy_rejected:{e}");
                        }
                    }
                }
            } else {
                action = "abstain".to_string();
                reason = format!(
                    "score_nonpositive(score={:.2},final={:.2},sigma={:.2})",
                    ctx.score, ctx.final_bps, ctx.sigma_bps
                );
            }

            if let Some(closed) = closed_trade {
                self.handle_closed_trade(&closed, ts, &cfg);
            }
            if let Some(fill) = buy_fill {
                let ep = intended_entry_episode.unwrap_or(self.memory.next_episode_id);
                self.handle_buy_fill(symbol, &fill, ep, ts, ctx.final_bps, ctx.score, &cfg);
            }
            if cfg.learning_enabled && (action == "abstain" || action == "blocked_screen") {
                self.self_model.record_abstention("cfi_flow", ts);
            }

            let ep_id = self.memory.record_episode(
                ts,
                symbol,
                ctx.flow_snap.ctx.clone(),
                ctx.frame.phi.clone(),
                ctx.dominant_atom,
                ctx.final_bps,
                ctx.sigma_bps,
                &action,
                &reason,
            );
            if let Some(intended) = intended_entry_episode {
                debug_assert_eq!(intended, ep_id);
            }
            episode_id = Some(ep_id);
            self.episodes_recorded = self.episodes_recorded.saturating_add(1);
            self.last_forecasts.insert(
                symbol.to_string(),
                SymbolForecastSnapshot {
                    ts_ms: ts,
                    close_price: bar.close,
                    final_net_bps: ctx.final_bps,
                    model_net_bps: ctx.model_bps,
                    memory_bps: ctx.memory_bps,
                    sigma_bps: ctx.sigma_bps,
                    p_up_net: ctx.p_up_net,
                    score_bps: ctx.score,
                    vol_stress: ctx.frame.vol_stress,
                    spread_stress: ctx.frame.spread_stress,
                    bar_vol_bps: ctx.frame.bar_vol_bps,
                    last_action: action.clone(),
                },
            );
            if self.last_forecasts.len() > 32 {
                if let Some(first_key) = self
                    .last_forecasts
                    .keys()
                    .find(|k| canonical_halal_symbol(k).is_none())
                    .cloned()
                {
                    self.last_forecasts.remove(&first_key);
                }
            }

            self.pending
                .entry(symbol.to_string())
                .or_default()
                .push(PendingOutcome {
                    episode_id: ep_id,
                    symbol: symbol.to_string(),
                    entry_close: bar.close,
                    entry_ts: ts,
                    remaining_bars: cfg.horizon_bars.max(1),
                    flow_snap: ctx.flow_snap,
                    dominant_atom: ctx.dominant_atom,
                    model_pred_bps: ctx.model_bps,
                    final_pred_bps: ctx.final_bps,
                    sigma_bps: ctx.sigma_bps,
                    p_up_net: ctx.p_up_net,
                    action: action.clone(),
                });

            let focus_keys: Vec<String> = self
                .attention
                .items
                .iter()
                .take(5)
                .map(|i| i.key.clone())
                .collect();
            let _ = ctx.pred_gross_bps;
            self.log_journal(
                ts,
                "episode",
                Some(symbol),
                format!(
                    "pred_net={:.2}bps (base={:.2}, mem={:.2}) p_up={:.3} sigma={:.2} score={:.2} action={} {}",
                    ctx.final_bps,
                    ctx.model_bps,
                    ctx.memory_bps,
                    ctx.p_up_net,
                    ctx.sigma_bps,
                    ctx.score,
                    action,
                    reason
                ),
                Some(json!({
                    "episode_id": ep_id,
                    "registry_id": screen.registry_id,
                    "screen_status": screen.status,
                    "covered_sources": screen.covered_sources,
                    "sources": screen.sources,
                    "prediction_bps": ctx.final_bps,
                    "model_bps": ctx.model_bps,
                    "memory_bps": ctx.memory_bps,
                    "p_up_net": ctx.p_up_net,
                    "sigma_bps": ctx.sigma_bps,
                    "score": ctx.score,
                    "dominant_atom": ctx.dominant_atom,
                    "open_head_atoms": self.flow.atlas.atoms.len(),
                    "memory_trace": ctx.memory_trace,
                    "action": action,
                    "reason": reason,
                    "horizon_bars": cfg.horizon_bars,
                    "decision_caps": {
                        "formula_version": decision_caps.formula_version,
                        "pressure": decision_caps.pressure,
                        "reserve_target": decision_caps.reserve_target,
                        "deploy_cap": decision_caps.deploy_cap,
                        "per_coin_cap": decision_caps.per_coin_cap,
                        "trade_headroom_fraction": decision_caps.trade_headroom_fraction,
                        "binding_constraint": decision_caps.binding_constraint
                    },
                    "focus": focus_keys,
                    "fill_id": fill_id
                })),
            );
        }

        let post_caps =
            self.recompute_caps(ts, vol_stress, spread_stress, sigma_for_risk, true, &cfg);
        self.refresh_drives(ts, &cfg);

        CycleReport {
            symbol: symbol.to_string(),
            ts_ms: ts,
            bar_index,
            action,
            reason,
            prediction_bps: pred_bps_out,
            model_bps: model_bps_out,
            memory_bps: memory_bps_out,
            belief_bps: belief_bps_out,
            sigma_bps: sigma_out,
            score: score_out,
            episode_id,
            fill_id,
            matured: matured_reports,
            equity_micro: self.paper.equity_micro(&self.marks_micro),
            caps: post_caps,
        }
    }

    fn decay_time(&mut self, ts: TsMs, cfg: &ArasConfig) {
        self.attention.expire(ts);
        if cfg.learning_enabled {
            self.beliefs.decay_all(ts);
            if cfg.memory_enabled {
                self.memory
                    .proto_graph
                    .decay_to(ts, cfg.assoc_half_life_ms);
            }
            if cfg.predictor_decay_half_life_ms > 0 && ts > self.updated_ts {
                let dt = (ts - self.updated_ts) as f64;
                let keep = 0.5_f64.powf(dt / (cfg.predictor_decay_half_life_ms as f64));
                if self.flow.decay_toward_prior(keep) {
                    let w = self.flow.w_out.clone();
                    if let Some(rec) = self.params.get_mut(&cfg.predictor_id) {
                        rec.record_decay(w.clone(), ts);
                    }
                    self.log_journal(
                        ts,
                        "weight_decay",
                        None,
                        "CFI readout weights relaxed toward prior without fresh outcomes",
                        Some(json!({"param_id": cfg.predictor_id, "weights": w})),
                    );
                }
            }
        }
    }

    fn mature_pending(
        &mut self,
        p: PendingOutcome,
        close: f64,
        ts: TsMs,
        cfg: &ArasConfig,
    ) -> OutcomeReport {
        let rt_cost = cfg.round_trip_cost_bps();
        let gross_bps = (close / p.entry_close - 1.0) * 10_000.0;
        let net_bps = gross_bps - rt_cost;
        let pred_gross_bps = p.final_pred_bps + rt_cost;
        let base_residual_bps = gross_bps - p.flow_snap.base_gross_bps;
        let model_error = net_bps - p.model_pred_bps;
        let final_error = net_bps - p.final_pred_bps;
        let correct_direction = if net_bps > 0.0 {
            p.final_pred_bps > 0.0
        } else if net_bps < 0.0 {
            p.final_pred_bps < 0.0
        } else {
            p.final_pred_bps == 0.0
        };

        let outcome_ev = self.log_journal(
            ts,
            "outcome",
            Some(&p.symbol),
            format!(
                "matured episode={} horizon={} net={:.2}bps (gross={:.2}) pred_net={:.2} p_up={:.3}",
                p.episode_id, cfg.horizon_bars, net_bps, gross_bps, p.final_pred_bps, p.p_up_net
            ),
            Some(json!({
                "episode_id": p.episode_id,
                "entry_ts": p.entry_ts,
                "matured_ts": ts,
                "entry_close": p.entry_close,
                "matured_close": close,
                "realized_gross_bps": gross_bps,
                "realized_net_bps": net_bps,
                "round_trip_cost_bps": rt_cost,
                "pred_gross_bps": pred_gross_bps,
                "model_pred_bps": p.model_pred_bps,
                "final_pred_bps": p.final_pred_bps,
                "p_up_net": p.p_up_net,
                "sigma_bps": p.sigma_bps,
                "model_error_bps": model_error,
                "correct_direction": correct_direction,
                "action": p.action
            })),
        );

        let mut weighted_update = false;
        let mut predictor_updates = self.flow.plastic_updates;
        let mut consolidation_triggered = false;

        let mut plastic_gross_bps = gross_bps;
        let mut plastic_net_bps = net_bps;
        let mut plastic_base_resid = base_residual_bps;
        let mut plastic_final_err = final_error;
        let mut plastic_correct_dir = correct_direction;

        if cfg.learning_enabled {
            let before_w = self.flow.w_out.clone();
            let observed_gross_opt =
                self.flow
                    .update_on_matured(&p.flow_snap, gross_bps, rt_cost, cfg.learning_enabled);
            if let Some(train_gross_bps) = observed_gross_opt {
                plastic_gross_bps = train_gross_bps;
                plastic_net_bps = plastic_gross_bps - rt_cost;
                plastic_base_resid = plastic_gross_bps - p.flow_snap.base_gross_bps;
                plastic_final_err = plastic_net_bps - p.final_pred_bps;
                plastic_correct_dir = if plastic_net_bps > 0.0 {
                    p.final_pred_bps > 0.0
                } else if plastic_net_bps < 0.0 {
                    p.final_pred_bps < 0.0
                } else {
                    p.final_pred_bps == 0.0
                };
                weighted_update = true;
                predictor_updates = self.flow.plastic_updates;
                let after_w = self.flow.w_out.clone();
                if let Some(rec) = self.params.get_mut(&cfg.predictor_id) {
                    rec.record_update(after_w.clone(), ts, &outcome_ev);
                }
                let upd = WeightUpdate {
                    predictor_id: cfg.predictor_id.clone(),
                    ts_ms: ts,
                    error: plastic_base_resid,
                    prediction_before: p.flow_snap.base_gross_bps,
                    before: before_w,
                    after: after_w.clone(),
                    updates: predictor_updates,
                };
                self.log_journal(
                    ts,
                    "weight_update",
                    Some(&p.symbol),
                    format!(
                        "CFI update on episode={}: base_resid={:.3}bps updates={} atoms={}",
                        p.episode_id,
                        plastic_base_resid,
                        predictor_updates,
                        self.flow.atlas.atoms.len()
                    ),
                    Some(json!({
                        "update": upd,
                        "param_id": cfg.predictor_id,
                        "evidence_id": outcome_ev,
                        "open_head_atoms": self.flow.atlas.atoms.len(),
                        "weights_after": after_w
                    })),
                );
                self.weight_updates.push(upd);
                if self.weight_updates.len() > MAX_IN_SLAB_WEIGHT_UPDATES {
                    let excess = self.weight_updates.len() - MAX_IN_SLAB_WEIGHT_UPDATES;
                    self.weight_updates.drain(0..excess);
                }
            }

            let rel = self
                .source_reliability
                .entry("cfi_flow".to_string())
                .or_insert_with(|| SourceReliability::new("cfi_flow"));
            rel.record(plastic_correct_dir, ts);

            // Update audited belief store with bounded evidence likelihood ratio (never double-added to forecast).
            let llr = if plastic_net_bps > 0.0 { 0.12 } else { -0.12 };
            let _ = self.beliefs.update(
                &p.symbol,
                "up_next",
                llr,
                &outcome_ev,
                ts,
                0.45,
                cfg.belief_half_life_ms,
            );

            self.self_model
                .record_error("cfi_flow", plastic_final_err, plastic_correct_dir, ts);

            let novelty = self.attention.novelty_for(&p.symbol, ts, 15 * 60 * 1000);
            let relevance = if self.paper.is_long(&p.symbol) { 1.0 } else { 0.5 };
            self.attention.attend(
                "outcome",
                &p.symbol,
                SalienceInput {
                    surprise: clamp(plastic_final_err.abs() / p.sigma_bps.max(15.0), 0.0, 1.0),
                    risk: clamp(plastic_net_bps.abs() / 40.0, 0.0, 1.0),
                    novelty,
                    relevance,
                    freshness: 1.0,
                },
                ts,
                cfg.attn_ttl_ms,
            );
        }

        let attached = self.memory.attach_outcome(
            p.episode_id,
            EpisodeOutcome {
                ts_ms: ts,
                realized_gross_bps: plastic_gross_bps,
                realized_net_bps: plastic_net_bps,
                base_residual_bps: plastic_base_resid,
                error_bps: plastic_final_err,
                correct_direction: plastic_correct_dir,
                paper_trade: matches!(p.action.as_str(), "buy" | "hold"),
                trade_pnl_micro: 0,
            },
        );

        if cfg.learning_enabled && cfg.memory_enabled {
            if let Some((sym, Some(atom))) = attached {
                self.memory.proto_graph.record_transition(
                    &sym,
                    atom,
                    plastic_base_resid,
                    ts,
                    p.episode_id,
                );
            }
            self.memory.outcomes_since_consolidation =
                self.memory.outcomes_since_consolidation.saturating_add(1);
            if self.memory.outcomes_since_consolidation >= cfg.consolidation_every.max(1) {
                let rep = self
                    .memory
                    .consolidate(ts, cfg.consolidation_min_obs.max(1));
                self.consolidations = self.consolidations.saturating_add(1);
                consolidation_triggered = true;
                self.log_journal(
                    ts,
                    "consolidation",
                    Some(&p.symbol),
                    format!(
                        "consolidated {} matured episodes across open-head atoms: created={} updated={} semantic_total={}",
                        rep.episodes_considered,
                        rep.items_created,
                        rep.items_updated,
                        self.memory.semantic.len()
                    ),
                    Some(json!({"report": rep, "semantic_total": self.memory.semantic.len()})),
                );
            }
        }

        self.calibration
            .record_with_prob(p.final_pred_bps, p.p_up_net, net_bps);
        self.outcomes_matured = self.outcomes_matured.saturating_add(1);

        OutcomeReport {
            episode_id: p.episode_id,
            symbol: p.symbol,
            ts_ms: ts,
            realized_gross_bps: gross_bps,
            realized_net_bps: net_bps,
            pred_gross_bps,
            model_pred_bps: p.model_pred_bps,
            final_pred_bps: p.final_pred_bps,
            sigma_bps: p.sigma_bps,
            p_up_net: p.p_up_net,
            model_error_bps: model_error,
            final_error_bps: final_error,
            correct_direction,
            weighted_update,
            predictor_updates,
            consolidation_triggered,
        }
    }

    fn handle_buy_fill(
        &mut self,
        symbol: &str,
        fill: &Fill,
        episode_id: u64,
        ts: TsMs,
        final_bps: f64,
        score: f64,
        cfg: &ArasConfig,
    ) {
        let goal = format!("paper_long:{symbol}");
        if let Some(item) = self.intentions.open(
            "drive:exploration",
            &goal,
            Some(symbol),
            0.6,
            ts,
            ts.saturating_add(cfg.intention_ttl_ms),
            "net outcome over declared horizon is positive after costs",
            vec![format!("episode:{episode_id}")],
            "paper-only; live caps enforced per event",
        ) {
            let id = item.id;
            self.log_journal(
                ts,
                "intention",
                Some(symbol),
                format!("opened {goal} (id={id}) to hold a bounded paper position"),
                Some(json!({"intention_id": id, "goal": goal, "origin": "drive:exploration"})),
            );
        }
        self.log_journal(
            ts,
            "paper_fill",
            Some(symbol),
            format!(
                "PAPER BUY fill={} qty_micro={} price_micro={} fee_micro={}",
                fill.id, fill.qty, fill.price_micro, fill.fee_micro
            ),
            Some(json!({
                "fill": fill,
                "episode_id": episode_id,
                "score": score,
                "final_pred_bps": final_bps,
                "caps": self.caps
            })),
        );
    }

    fn handle_closed_trade(&mut self, closed: &ClosedTrade, ts: TsMs, cfg: &ArasConfig) {
        let success = closed.realized_pnl_micro > 0;
        let mut new_proposal: Option<SelfEditProposal> = None;
        let mut procedure: Option<ProcedureStats> = None;
        if cfg.learning_enabled {
            let before = self.self_model.proposals.len();
            self.self_model
                .record_trade_result("cfi_flow", success, ts, 3);
            if self.self_model.proposals.len() > before {
                new_proposal = self.self_model.proposals.last().cloned();
            }
            procedure = Some(self.memory.note_trade("horizon_long_paper", success, ts));
        }
        let status = if success {
            IntentionStatus::Done
        } else {
            IntentionStatus::Failed
        };
        self.close_goal(
            &format!("paper_long:{}", closed.symbol),
            status,
            &format!(
                "closed trade pnl_micro={} bars={}",
                closed.realized_pnl_micro, closed.bars_held
            ),
            ts,
            Some(&closed.symbol),
        );
        self.log_journal(
            ts,
            "paper_trade_closed",
            Some(&closed.symbol),
            format!(
                "PAPER SELL fill={} realized_pnl_micro={} bars_held={} entry_episode={}",
                closed.fill.id, closed.realized_pnl_micro, closed.bars_held, closed.entry_episode_id
            ),
            Some(json!({
                "closed_trade": closed,
                "procedure": procedure,
                "new_self_edit_proposal": new_proposal
            })),
        );
        self.intentions.prune_closed(200);
    }

    fn close_goal(
        &mut self,
        goal: &str,
        status: IntentionStatus,
        resolution: &str,
        ts: TsMs,
        symbol: Option<&str>,
    ) {
        let ids: Vec<u64> = self
            .intentions
            .open_items()
            .iter()
            .filter(|i| i.goal == goal)
            .map(|i| i.id)
            .collect();
        let mut closed_ids = Vec::new();
        for id in ids {
            if self.intentions.close(id, status.clone(), resolution) {
                closed_ids.push(id);
            }
        }
        if !closed_ids.is_empty() {
            self.log_journal(
                ts,
                "intention",
                symbol,
                format!(
                    "closed {goal} status={:?} resolution={}",
                    status, resolution
                ),
                Some(json!({
                    "intention_ids": closed_ids,
                    "goal": goal,
                    "status": status,
                    "resolution": resolution
                })),
            );
        }
    }

    fn simulate_buy_cost_basis_micro(
        &self,
        target_notional_micro: i64,
        mark_price_micro: i64,
        fee_bps: f64,
        slippage_bps: f64,
    ) -> Option<(i64, i64)> {
        if target_notional_micro <= 0 || mark_price_micro <= 0 {
            return None;
        }
        let slip_factor = 1.0 + slippage_bps.max(0.0) / 10_000.0;
        let fill_price = (mark_price_micro as f64 * slip_factor).round().max(1.0) as i64;
        let mut qty =
            ((target_notional_micro as i128) * crate::paper::MICRO / (fill_price as i128)) as i64;
        if qty <= 0 {
            return None;
        }
        let calc_fee = |g: i64| -> i64 {
            let f = (g as f64 * fee_bps.max(0.0) / 10_000.0).round();
            if f.is_finite() {
                f.max(0.0) as i64
            } else {
                0
            }
        };
        let mut gross = ((qty as i128) * (fill_price as i128) / crate::paper::MICRO) as i64;
        for _ in 0..4 {
            let fee = calc_fee(gross);
            let total = gross.saturating_add(fee);
            if total <= target_notional_micro && total <= self.paper.cash_micro {
                break;
            }
            let over = (total as i128) * 10_000
                / (target_notional_micro.min(self.paper.cash_micro).max(1) as i128);
            let shrink = if over > 10_000 { over as i64 } else { 10_001 };
            qty = ((qty as i128) * 10_000 / (shrink.max(10_001) as i128)) as i64;
            if qty <= 0 {
                return None;
            }
            gross = ((qty as i128) * (fill_price as i128) / crate::paper::MICRO) as i64;
        }
        let fee = calc_fee(gross);
        let total = gross.saturating_add(fee);
        if total > self.paper.cash_micro || total > target_notional_micro {
            return None;
        }
        Some((gross, total))
    }

    #[allow(clippy::too_many_arguments)]
    fn prospective_buy_notional_micro(
        &self,
        ts: TsMs,
        decision_caps: &LiveCaps,
        mark_micro: i64,
        vol_stress: f64,
        spread_stress: f64,
        sigma_bps: f64,
        cfg: &ArasConfig,
    ) -> i64 {
        let equity = self.paper.equity_micro(&self.marks_micro).max(1);
        let existing_exposure = self.paper.exposure_micro(&self.marks_micro);
        let existing_max_val = self
            .paper
            .positions
            .values()
            .map(|p| {
                self.marks_micro
                    .get(&p.symbol)
                    .map(|m| p.market_value_micro(*m))
                    .unwrap_or(p.cost_basis_micro)
            })
            .max()
            .unwrap_or(0);
        let target_positions = self.risk_engine.coefficients.target_positions.max(1.0);
        let conc_denom = (1.0 - 1.0 / target_positions).max(1e-6);
        let pre_conc = if existing_exposure > 0 && !self.paper.positions.is_empty() {
            let max_share = existing_max_val as f64 / existing_exposure as f64;
            clamp((max_share - 1.0 / target_positions) / conc_denom, 0.0, 1.0)
        } else {
            0.0
        };

        let stale_count = self.stale_symbols(ts, cfg.stale_after_ms).len();
        let tracked = self.last_bar_ts.len();
        let staleness = if tracked > 0 {
            stale_count as f64 / tracked as f64
        } else {
            0.0
        };
        let model_uncertainty = clamp(sigma_bps / 80.0, 0.0, 1.0);
        let hwm = self.hwm_micro.max(equity).max(1);
        let day_start = if self.day_start_equity_micro > 0 {
            self.day_start_equity_micro
        } else {
            equity
        };

        let mut cand = ((decision_caps.trade_headroom_fraction.max(0.0) * equity as f64).floor()
            as i64)
            .min((decision_caps.per_coin_cap.max(0.0) * equity as f64).floor() as i64)
            .min(self.paper.cash_micro);

        for _ in 0..4 {
            if cand <= 0 {
                return 0;
            }
            let fee_slip =
                ((cand as f64) * (cfg.fee_bps.max(0.0) + cfg.slippage_bps.max(0.0)) / 10_000.0)
                    .ceil() as i64
                    + 10;
            let post_eq = (equity - fee_slip).max(1);
            let post_exp = existing_exposure.saturating_add(cand);
            let max_val = existing_max_val.max(cand);
            let max_share = max_val as f64 / post_exp.max(1) as f64;
            let cand_conc = clamp((max_share - 1.0 / target_positions) / conc_denom, 0.0, 1.0);
            let worst_conc = clamp(pre_conc.max(cand_conc), 0.0, 1.0);

            let post_drawdown = clamp(1.0 - post_eq as f64 / hwm as f64, 0.0, 1.0);
            let post_daily_loss = clamp(
                (day_start - post_eq).max(0) as f64 / day_start as f64,
                0.0,
                1.0,
            );
            let post_profit_cushion = clamp(
                (post_eq - self.contributed_capital_micro).max(0) as f64
                    / self.contributed_capital_micro.max(1) as f64,
                0.0,
                1.0,
            );
            let prospective_inputs = RiskInputs {
                drawdown: post_drawdown,
                daily_loss: post_daily_loss,
                vol_stress: clamp(vol_stress, 0.0, 1.0),
                spread_stress: clamp(spread_stress, 0.0, 1.0),
                concentration: worst_conc,
                model_uncertainty,
                staleness,
                profit_cushion: post_profit_cushion,
            };
            let p_caps = self.risk_engine.compute(
                &prospective_inputs,
                clamp(existing_exposure as f64 / post_eq as f64, 0.0, 1.0),
                ts,
            );
            let max_by_deploy =
                ((0.999 * p_caps.deploy_cap * (post_eq as f64)).floor() as i64) - existing_exposure;
            let max_by_coin = (0.999 * p_caps.per_coin_cap * (post_eq as f64)).floor() as i64;
            cand = cand
                .min(max_by_deploy.max(0))
                .min(max_by_coin.max(0))
                .min(self.paper.cash_micro);
        }

        if cand < cfg.min_ticket_micro {
            return 0;
        }
        if let Some((_gross, total_cost)) =
            self.simulate_buy_cost_basis_micro(cand, mark_micro, cfg.fee_bps, cfg.slippage_bps)
        {
            if total_cost >= cfg.min_ticket_micro {
                cand
            } else {
                0
            }
        } else {
            0
        }
    }

    fn recompute_caps(
        &mut self,
        ts: TsMs,
        vol_stress: f64,
        spread_stress: f64,
        sigma_bps: f64,
        log_change: bool,
        cfg: &ArasConfig,
    ) -> LiveCaps {
        let equity = self.paper.equity_micro(&self.marks_micro).max(1);
        let day = ts / 86_400_000;
        if day != self.day_index {
            self.day_index = day;
            self.day_start_equity_micro = equity;
            self.log_journal(
                ts,
                "day_rollover",
                None,
                format!("UTC day rollover: daily loss reference reset to equity_micro={equity}"),
                Some(json!({"day_index": day, "day_start_equity_micro": equity})),
            );
        }
        if self.day_start_equity_micro <= 0 {
            self.day_start_equity_micro = equity;
        }
        if equity > self.hwm_micro {
            self.hwm_micro = equity;
        }
        let hwm = self.hwm_micro.max(1);
        let day_start = self.day_start_equity_micro.max(1);
        let drawdown = clamp(1.0 - equity as f64 / hwm as f64, 0.0, 1.0);
        let daily_loss = clamp(
            (day_start - equity).max(0) as f64 / day_start as f64,
            0.0,
            1.0,
        );
        let exposure = self.paper.exposure_micro(&self.marks_micro);
        let exposure_fraction = clamp(exposure as f64 / equity as f64, 0.0, 1.0);
        let target_positions = self.risk_engine.coefficients.target_positions.max(1.0);
        let concentration = if exposure > 0 && !self.paper.positions.is_empty() {
            let max_val = self
                .paper
                .positions
                .values()
                .map(|p| {
                    self.marks_micro
                        .get(&p.symbol)
                        .map(|m| p.market_value_micro(*m))
                        .unwrap_or(p.cost_basis_micro)
                })
                .max()
                .unwrap_or(0);
            let max_share = max_val as f64 / exposure as f64;
            let denom = (1.0 - 1.0 / target_positions).max(1e-6);
            clamp((max_share - 1.0 / target_positions) / denom, 0.0, 1.0)
        } else {
            0.0
        };
        let profit_cushion = clamp(
            (equity - self.contributed_capital_micro).max(0) as f64
                / self.contributed_capital_micro.max(1) as f64,
            0.0,
            1.0,
        );
        let stale_count = self.stale_symbols(ts, cfg.stale_after_ms).len();
        let tracked = self.last_bar_ts.len();
        let staleness = if tracked > 0 {
            stale_count as f64 / tracked as f64
        } else {
            0.0
        };
        let model_uncertainty = clamp(sigma_bps / 80.0, 0.0, 1.0);
        let inputs = RiskInputs {
            drawdown,
            daily_loss,
            vol_stress: clamp(vol_stress, 0.0, 1.0),
            spread_stress: clamp(spread_stress, 0.0, 1.0),
            concentration,
            model_uncertainty,
            staleness,
            profit_cushion,
        };
        let new_caps = self.risk_engine.compute(&inputs, exposure_fraction, ts);
        let old = &self.caps;
        let changed = (new_caps.pressure - old.pressure).abs() > 1e-3
            || (new_caps.reserve_target - old.reserve_target).abs() > 1e-3
            || (new_caps.deploy_cap - old.deploy_cap).abs() > 1e-3
            || (new_caps.per_coin_cap - old.per_coin_cap).abs() > 1e-3
            || (new_caps.trade_headroom_fraction - old.trade_headroom_fraction).abs() > 1e-3
            || new_caps.binding_constraint != old.binding_constraint;
        if log_change && changed {
            self.log_journal(
                ts,
                "risk_caps",
                None,
                format!(
                    "live caps recomputed: pressure={:.3} reserve={:.3} deploy={:.3} per_coin={:.3}",
                    new_caps.pressure,
                    new_caps.reserve_target,
                    new_caps.deploy_cap,
                    new_caps.per_coin_cap
                ),
                Some(json!({
                    "caps": new_caps,
                    "equity_micro": equity,
                    "exposure_fraction": exposure_fraction,
                    "hwm_micro": self.hwm_micro,
                    "day_start_equity_micro": self.day_start_equity_micro
                })),
            );
        }
        self.caps = new_caps.clone();
        new_caps
    }

    fn stale_symbols(&self, ts: TsMs, stale_after_ms: u64) -> Vec<String> {
        self.last_bar_ts
            .iter()
            .filter(|(_, t)| ts.saturating_sub(**t) > stale_after_ms)
            .map(|(s, _)| s.clone())
            .collect()
    }

    fn refresh_drives(&mut self, ts: TsMs, cfg: &ArasConfig) {
        let equity = self.paper.equity_micro(&self.marks_micro).max(1);
        let hwm = self.hwm_micro.max(1);
        let drawdown = clamp(1.0 - equity as f64 / hwm as f64, 0.0, 1.0);
        let reserve_ratio = clamp(self.paper.cash_micro as f64 / equity as f64, 0.0, 1.0);
        let stale = self.stale_symbols(ts, cfg.stale_after_ms).len();
        let symbols = self.last_bar_ts.len().max(1);
        let inputs = DriveInputs {
            violations: self.constitution_violations.min(u32::MAX as u64) as u32,
            drawdown,
            equity_micro: equity,
            initial_equity_micro: self.contributed_capital_micro,
            reserve_ratio,
            reserve_target: self.caps.reserve_target,
            mean_abs_error: self.self_model.mae("cfi_flow"),
            error_scale: 20.0,
            outcomes: self.calibration.n,
            stale_symbols: stale,
            symbols,
        };
        self.drives = appraise(&inputs, ts);
    }

    pub fn on_heartbeat(&mut self, ts_ms: TsMs) -> HeartbeatReport {
        let cfg = self.config.clone();
        let stale_symbols = self.stale_symbols(ts_ms, cfg.stale_after_ms);
        self.decay_time(ts_ms, &cfg);
        self.updated_ts = self.updated_ts.max(ts_ms);

        let last_vol = self.caps.inputs.vol_stress;
        let last_spread = self.caps.inputs.spread_stress;
        let sigma = self.flow.global_var_bps2.max(4.0).sqrt();

        let mut opened_resync = Vec::new();
        let pre_caps = self.recompute_caps(ts_ms, last_vol, last_spread, sigma, true, &cfg);
        self.refresh_drives(ts_ms, &cfg);

        if !self.kill_switch && !self.autonomy_paused {
            for sym in &stale_symbols {
                let goal = format!("resync:{sym}");
                let age = ts_ms.saturating_sub(*self.last_bar_ts.get(sym).unwrap_or(&ts_ms));
                if let Some(item) = self.intentions.open(
                    "drive:coherence",
                    &goal,
                    Some(sym),
                    self.drives.coherence.max(0.5),
                    ts_ms,
                    ts_ms.saturating_add(cfg.stale_after_ms.max(1) * 2),
                    "fresh bar arrives from market data polling",
                    vec![format!("stale_for_ms={age}")],
                    "one bounded data-refresh request; no orders",
                ) {
                    let id = item.id;
                    opened_resync.push(sym.clone());
                    self.log_journal(
                        ts_ms,
                        "intention",
                        Some(sym),
                        format!(
                            "opened {goal} (id={id}) from coherence drive for stale data age_ms={age}"
                        ),
                        Some(json!({
                            "intention_id": id,
                            "goal": goal,
                            "origin": "drive:coherence",
                            "coherence_drive": self.drives.coherence,
                            "age_ms": age
                        })),
                    );
                }
            }
            self.intentions.prune_closed(200);
        }

        let caps = self.recompute_caps(ts_ms, last_vol, last_spread, sigma, true, &cfg);
        self.refresh_drives(ts_ms, &cfg);
        let equity_micro = self.paper.equity_micro(&self.marks_micro);
        self.log_journal(
            ts_ms,
            "heartbeat",
            None,
            format!(
                "heartbeat: pressure={:.3} reserve={:.3} deploy={:.3} per_coin={:.3} stale={} atoms={} dominant_drive={}",
                caps.pressure,
                caps.reserve_target,
                caps.deploy_cap,
                caps.per_coin_cap,
                stale_symbols.len(),
                self.flow.atlas.atoms.len(),
                self.drives.dominant().0
            ),
            Some(json!({
                "caps": caps,
                "equity_micro": equity_micro,
                "stale_symbols": stale_symbols,
                "opened_resync": opened_resync,
                "open_head_atoms": self.flow.atlas.atoms.len(),
                "drives": self.drives,
                "hwm_micro": self.hwm_micro,
                "day_start_equity_micro": self.day_start_equity_micro
            })),
        );
        let _ = pre_caps;
        HeartbeatReport {
            ts_ms,
            caps,
            stale_symbols,
            opened_resync,
            drive_dominant: self.drives.dominant().0.to_string(),
            equity_micro,
        }
    }

    // ---------------------------------------------------------------------
    // Verification / snapshots / lesion / replay
    // ---------------------------------------------------------------------

    pub fn reset_predictors_to_prior(&mut self, ts_ms: TsMs) {
        let mut flow_cfg = self.flow.cfg.clone();
        flow_cfg.seed = self.config.flow_seed;
        flow_cfg.atlas_enabled = self.config.atlas_enabled && self.config.memory_enabled;
        flow_cfg.horizon_bars = self.config.horizon_bars.max(1);
        self.flow =
            ContinuousFlowCore::new_with_yoked(flow_cfg, self.config.yoked_shuffle_seed);
        if let Some(rec) = self.params.get_mut(&self.config.predictor_id) {
            rec.value = self.flow.w_out.clone();
            rec.updated_at = ts_ms;
            rec.version = rec.version.saturating_add(1);
            rec.notes = "reset_to_prior".to_string();
        }
        self.log_journal(
            ts_ms,
            "reset_to_prior",
            None,
            "CFI weights and open-head atlas reset to priors",
            None,
        );
    }

    pub fn reset_learning_to_prior(&mut self, ts_ms: TsMs) {
        let cfg = self.config.clone();
        let mut flow_cfg = self.flow.cfg.clone();
        flow_cfg.seed = cfg.flow_seed;
        flow_cfg.atlas_enabled = cfg.atlas_enabled && cfg.memory_enabled;
        flow_cfg.horizon_bars = cfg.horizon_bars.max(1);
        self.flow = ContinuousFlowCore::new_with_yoked(flow_cfg, cfg.yoked_shuffle_seed);
        if let Some(rec) = self.params.get_mut(&cfg.predictor_id) {
            rec.value = self.flow.w_out.clone();
            rec.updated_at = ts_ms;
            rec.version = rec.version.saturating_add(1);
            rec.evidence_ids.clear();
            rec.notes = "reset_learning_to_prior".to_string();
        }
        self.beliefs = BeliefStore::new();
        self.source_reliability = BTreeMap::new();
        self.source_reliability.insert(
            "cfi_flow".to_string(),
            SourceReliability::new("cfi_flow"),
        );
        self.memory = Memory::new(cfg.max_episodes);
        self.attention = Attention::new(cfg.attention_capacity);
        self.self_model = SelfModel::new();
        self.calibration = CalibrationTracker::new();
        self.weight_updates.clear();
        self.pending.clear();
        self.log_journal(
            ts_ms,
            "reset_learning_to_prior",
            None,
            "learned CFI state reset to priors; paper ledger and open positions retained",
            None,
        );
    }

    pub fn calibration_summary(&self) -> CalibrationSummary {
        self.calibration.summary()
    }

    pub fn weights(&self) -> Option<&[f64]> {
        Some(self.flow.w_out.as_slice())
    }

    pub fn param_record(&self) -> Option<&ParamRecord> {
        self.params.get(&self.config.predictor_id)
    }

    /// Deterministic 64-bit hash over all learnable/plastic state across CFI core, beliefs,
    /// source reliability, and consolidated memory (`0`-bit drift when `learning_enabled == false`).
    pub fn param_hash(&self) -> u64 {
        let mut h = self.flow.param_hash();
        h ^= (self.beliefs.len() as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        for b in self.beliefs.beliefs.values() {
            h ^= b.p.to_bits();
            h = h.wrapping_mul(0x0000_0100_0000_01B3);
        }
        for sr in self.source_reliability.values() {
            h ^= sr.alpha.to_bits() ^ sr.beta.to_bits().rotate_left(17);
            h = h.wrapping_mul(0x0000_0100_0000_01B3);
        }
        h ^= (self.memory.semantic.len() as u64).rotate_left(9);
        h ^= (self.memory.proto_graph.edges.len() as u64).rotate_left(23);
        h
    }

    pub fn lesion_learned(&mut self, ts_ms: TsMs) {
        self.flow.lesion_learned();
        self.memory.semantic.clear();
        self.memory.proto_graph = crate::memory::PrototypeGraph::new();
        self.memory.episodes.clear();
        self.pending.clear();
        if let Some(rec) = self.params.get_mut(&self.config.predictor_id) {
            rec.value = self.flow.w_out.clone();
            rec.updated_at = ts_ms;
            rec.version = rec.version.saturating_add(1);
            rec.notes = "lesion_learned".to_string();
        }
        self.log_journal(
            ts_ms,
            "lesion_learned",
            None,
            "post-adaptation learned weights and open-head atlas lesioned for causal control",
            None,
        );
    }

    pub fn used_state_bytes(&self) -> usize {
        serde_json::to_vec(self).map(|b| b.len()).unwrap_or(0)
    }

    pub fn flow_metrics(&self) -> FlowMetricsSummary {
        self.flow.metrics(self.used_state_bytes())
    }

    // ---------------------------------------------------------------------
    // Startup / Manual Non-Destructive Recalibration & Live Activity APIs
    // ---------------------------------------------------------------------

    pub fn calibration_status(&self) -> &CalibrationRuntimeStatus {
        &self.calibration_runtime
    }

    /// Advances and records an intermediate startup or manual calibration stage
    /// (`initializing -> syncing_feeds -> calibrating_priors -> ready`) for live SSE progress
    /// without resetting any learned weights, atoms, or episodes.
    pub fn begin_calibration_stage(
        &mut self,
        trigger: &str,
        stage: CalibrationStage,
        ts_ms: TsMs,
    ) -> CalibrationRuntimeStatus {
        let next_run_id = if stage == CalibrationStage::Initializing || !self.calibration_runtime.active {
            self.calibration_runtime.run_id.saturating_add(1).max(1)
        } else {
            self.calibration_runtime.run_id.max(1)
        };
        let started = if stage == CalibrationStage::Initializing || !self.calibration_runtime.active {
            ts_ms
        } else {
            self.calibration_runtime.started_ts_ms
        };
        let watched = self
            .bars
            .keys()
            .filter(|k| canonical_halal_symbol(k).is_some())
            .count()
            .max(APPROVED_HALAL_SYMBOLS.len());
        let total_bars: usize = self
            .bars
            .iter()
            .filter(|(k, _)| canonical_halal_symbol(k).is_some())
            .map(|(_, v)| v.len())
            .sum();
        let reserve_pct = (self.caps.reserve_target * 100.0).round() as u32;
        let coin_cap_pct = (self.caps.per_coin_cap * 100.0).round() as u32;
        let status = CalibrationRuntimeStatus::from_stage(
            next_run_id,
            trigger,
            stage,
            ts_ms,
            started,
            watched,
            total_bars,
            self.flow.norm.mean.len(),
            self.flow.atlas.atoms.len(),
            self.flow.plastic_updates,
            self.calibration.verify_bounds(),
            reserve_pct,
            coin_cap_pct,
        );
        self.calibration_runtime = status.clone();
        status
    }

    /// Runs a full non-destructive recalibration pass (`initializing -> syncing_feeds -> calibrating_priors -> ready`)
    /// using the latest known engine timestamp (or current wall-clock UTC ms if `updated_ts == 0`).
    /// Re-verifies calibration error bounds, normalizer stability, and regime priors WITHOUT wiping learned weights or history.
    pub fn recalibrate(&mut self, trigger: &str) -> RecalibrationReport {
        let now_ms = if self.updated_ts > 0 {
            self.updated_ts
        } else {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as u64)
                .unwrap_or(self.born_ts)
        };
        self.recalibrate_at(trigger, now_ms)
    }

    /// Deterministic timestamped non-destructive recalibration pass (`initializing -> syncing_feeds -> calibrating_priors -> ready`).
    /// Preserves all learned weights (`w_out`, `w_enc`, `w_h`), KDA fast memory, `OpenFrozenBathAtlas` atoms,
    /// beliefs, and episodic/semantic memory (`0`-bit drift guaranteed when `learning_enabled == false`).
    pub fn recalibrate_at(&mut self, trigger: &str, ts_ms: TsMs) -> RecalibrationReport {
        let cfg = self.config.clone();
        let norm_trigger = if trigger.trim().eq_ignore_ascii_case("manual") {
            "manual"
        } else {
            "startup"
        };
        let run_id = self.calibration_runtime.run_id.saturating_add(1).max(1);
        let watched = self
            .bars
            .keys()
            .filter(|k| canonical_halal_symbol(k).is_some())
            .count()
            .max(APPROVED_HALAL_SYMBOLS.len());
        let total_bars: usize = self
            .bars
            .iter()
            .filter(|(k, _)| canonical_halal_symbol(k).is_some())
            .map(|(_, v)| v.len())
            .sum();

        let weights_before = self.flow.w_out.clone();
        let atoms_before = self.flow.atlas.atoms.len();
        let updates_before = self.flow.plastic_updates;
        let episodes_before = self.memory.episodes.len();

        let mut stages = Vec::with_capacity(4);

        // Stage 1: Initializing
        let s1 = CalibrationRuntimeStatus::from_stage(
            run_id,
            norm_trigger,
            CalibrationStage::Initializing,
            ts_ms,
            ts_ms,
            watched,
            total_bars,
            self.flow.norm.mean.len(),
            atoms_before,
            updates_before,
            true,
            (self.caps.reserve_target * 100.0).round() as u32,
            (self.caps.per_coin_cap * 100.0).round() as u32,
        );
        stages.push(CalibrationStageStep {
            stage: s1.stage,
            stage_label: s1.stage_label.clone(),
            progress_pct: s1.progress_pct,
            headline: s1.headline.clone(),
            detail: s1.detail.clone(),
            ts_ms,
        });

        // Stage 2: SyncingFeeds (expire stale intentions & refresh time-alignment without dropping history)
        self.updated_ts = self.updated_ts.max(ts_ms);
        let _ = self.intentions.expire(ts_ms);
        self.attention.expire(ts_ms);
        let s2 = CalibrationRuntimeStatus::from_stage(
            run_id,
            norm_trigger,
            CalibrationStage::SyncingFeeds,
            ts_ms,
            ts_ms,
            watched,
            total_bars,
            self.flow.norm.mean.len(),
            atoms_before,
            updates_before,
            true,
            (self.caps.reserve_target * 100.0).round() as u32,
            (self.caps.per_coin_cap * 100.0).round() as u32,
        );
        stages.push(CalibrationStageStep {
            stage: s2.stage,
            stage_label: s2.stage_label.clone(),
            progress_pct: s2.progress_pct,
            headline: s2.headline.clone(),
            detail: s2.detail.clone(),
            ts_ms,
        });

        // Stage 3: CalibratingPriors (verify calibration bounds, normalizer stability, regime priors, and live risk caps)
        let cal_summary = self.calibration.summary();
        let tracker_ok = self.calibration.verify_bounds();
        let (healthy_norm, repaired_norm, calibrator_tempered, flow_ok) = self
            .flow
            .verify_and_stabilize_for_recalibration(
                cal_summary.ece,
                cal_summary.n,
                cfg.learning_enabled,
            );
        if cfg.learning_enabled {
            for b in self.beliefs.beliefs.values_mut() {
                if !b.p.is_finite() {
                    b.p = b.prior.clamp(0.001, 0.999);
                } else {
                    b.p = clamp(b.p, 0.001, 0.999);
                }
            }
        }
        let last_vol = self.caps.inputs.vol_stress;
        let last_spread = self.caps.inputs.spread_stress;
        let sigma = self.flow.global_var_bps2.max(4.0).sqrt();
        let new_caps = self.recompute_caps(ts_ms, last_vol, last_spread, sigma, false, &cfg);
        self.refresh_drives(ts_ms, &cfg);

        let reserve_pct = (new_caps.reserve_target * 100.0).round() as u32;
        let coin_cap_pct = (new_caps.per_coin_cap * 100.0).round() as u32;
        let bounds_healthy = tracker_ok && flow_ok && self.params.all_within_bounds();

        let s3 = CalibrationRuntimeStatus::from_stage(
            run_id,
            norm_trigger,
            CalibrationStage::CalibratingPriors,
            ts_ms,
            ts_ms,
            watched,
            total_bars,
            healthy_norm,
            self.flow.atlas.atoms.len(),
            self.flow.plastic_updates,
            bounds_healthy,
            reserve_pct,
            coin_cap_pct,
        );
        stages.push(CalibrationStageStep {
            stage: s3.stage,
            stage_label: s3.stage_label.clone(),
            progress_pct: s3.progress_pct,
            headline: s3.headline.clone(),
            detail: s3.detail.clone(),
            ts_ms,
        });

        // Stage 4: Ready
        let ready_status = CalibrationRuntimeStatus::from_stage(
            run_id,
            norm_trigger,
            CalibrationStage::Ready,
            ts_ms,
            ts_ms,
            watched,
            total_bars,
            healthy_norm,
            self.flow.atlas.atoms.len(),
            self.flow.plastic_updates,
            bounds_healthy,
            reserve_pct,
            coin_cap_pct,
        );
        stages.push(CalibrationStageStep {
            stage: ready_status.stage,
            stage_label: ready_status.stage_label.clone(),
            progress_pct: ready_status.progress_pct,
            headline: ready_status.headline.clone(),
            detail: ready_status.detail.clone(),
            ts_ms,
        });

        let weights_preserved = self.flow.w_out == weights_before
            && self.flow.atlas.atoms.len() == atoms_before
            && self.flow.plastic_updates == updates_before
            && self.memory.episodes.len() == episodes_before;

        self.calibration_runtime = ready_status.clone();
        self.log_journal(
            ts_ms,
            "recalibration",
            None,
            ready_status.headline.clone(),
            Some(json!({
                "run_id": run_id,
                "trigger": norm_trigger,
                "watched_streams": watched,
                "bars_verified": total_bars,
                "normalizer_channels_ok": healthy_norm,
                "normalizer_repaired_channels": repaired_norm,
                "calibrator_tempered": calibrator_tempered,
                "regime_atoms": self.flow.atlas.atoms.len(),
                "plastic_updates": self.flow.plastic_updates,
                "bounds_healthy": bounds_healthy,
                "weights_preserved": weights_preserved,
                "reserve_pct": reserve_pct,
                "coin_cap_pct": coin_cap_pct,
            })),
        );

        RecalibrationReport {
            run_id,
            trigger: norm_trigger.to_string(),
            ts_ms,
            stages,
            status: ready_status,
            calibration_summary: cal_summary,
            weights_preserved,
            normalizer_repaired_channels: repaired_norm,
            calibrator_tempered,
        }
    }

    /// Computes live readiness (`0..=100`, `>= 82` = entry hurdle cleared) for an approved Halal coin.
    pub fn symbol_readiness_pct(&self, symbol: &str) -> u32 {
        let Some(base) = canonical_halal_symbol(symbol) else {
            return 0;
        };
        if let Some(dec) = self
            .last_decision_cycle
            .as_ref()
            .and_then(|cy| cy.coin_decisions.iter().find(|c| c.symbol == base))
        {
            return dec.readiness_pct;
        }
        let pair = format!("{base}USDT");
        let bars_warmed = self
            .bars
            .get(&pair)
            .or_else(|| self.bars.get(base))
            .map(|h| h.len())
            .unwrap_or(0);
        let fc = self
            .last_forecasts
            .get(&pair)
            .or_else(|| self.last_forecasts.get(base));
        if let Some(f) = fc {
            let spread = self
                .live_micro_detail
                .get(&pair)
                .and_then(|m| if m.is_live() { m.spread_pct } else { None });
            let (core_edge, risk_cushion) =
                compute_calibrated_core_edge(f, self.config.round_trip_cost_bps(), spread);
            compute_readiness_pct(
                bars_warmed.max(self.config.min_history_bars),
                self.config.min_history_bars,
                Some(core_edge - risk_cushion),
                Some(10.0),
                0.25,
                0.0,
            )
        } else if bars_warmed > 0 && bars_warmed < self.config.min_history_bars {
            ((bars_warmed * 45) / self.config.min_history_bars.max(1)).clamp(1, 45) as u32
        } else {
            0
        }
    }

    /// Builds `Vec<WatchedSymbolStatus>` covering all actively watched approved Halal streams,
    /// combining Aras's causal readiness and volatility floors with optional live Spot quotes/holdings.
    pub fn watched_symbols_status(
        &self,
        market_inputs: &[MarketWatchInput],
    ) -> Vec<WatchedSymbolStatus> {
        let mut by_sym: BTreeMap<&'static str, &MarketWatchInput> = BTreeMap::new();
        for inp in market_inputs {
            if let Some(canon) = canonical_halal_symbol(&inp.symbol) {
                by_sym.insert(canon, inp);
            }
        }

        let mut out = Vec::with_capacity(APPROVED_HALAL_SYMBOLS.len());
        for &base in &APPROVED_HALAL_SYMBOLS {
            let pair = format!("{base}USDT");
            let hist = self.bars.get(&pair).or_else(|| self.bars.get(base));
            let bars_warmed = hist.map(|h| h.len()).unwrap_or(0);
            let fc = self
                .last_forecasts
                .get(&pair)
                .or_else(|| self.last_forecasts.get(base));
            let mkt = by_sym.get(base).copied();

            let internal_px = fc
                .map(|f| f.close_price)
                .or_else(|| hist.and_then(|h| h.last().map(|b| b.close)))
                .or_else(|| {
                    self.marks_micro
                        .get(&pair)
                        .or_else(|| self.marks_micro.get(base))
                        .map(|m| (*m as f64) / 1_000_000.0)
                })
                .unwrap_or(0.0);

            let price = mkt
                .map(|m| m.price)
                .filter(|p| p.is_finite() && *p > 0.0)
                .unwrap_or(internal_px);

            // Include all 9 approved Halal coins when market_inputs are provided or when bars exist;
            // if completely cold with zero bars and zero market_inputs, still report the 9 watched streams at $0.00 warming up.
            let chg_pct = mkt
                .map(|m| m.chg_pct)
                .filter(|c| c.is_finite())
                .unwrap_or_else(|| {
                    if let Some(h) = hist {
                        if h.len() >= 2 && h[0].close > 0.0 {
                            ((h[h.len() - 1].close / h[0].close) - 1.0) * 100.0
                        } else {
                            0.0
                        }
                    } else {
                        0.0
                    }
                });

            let is_held = mkt
                .map(|m| m.is_held)
                .unwrap_or_else(|| self.paper.is_long(&pair) || self.paper.is_long(base));

            let readiness_pct = if let Some(dec) = self
                .last_decision_cycle
                .as_ref()
                .and_then(|cy| cy.coin_decisions.iter().find(|c| c.symbol == base))
            {
                dec.readiness_pct
            } else if let Some(f) = fc {
                let spread = self
                    .live_micro_detail
                    .get(&pair)
                    .and_then(|m| if m.is_live() { m.spread_pct } else { None });
                let (core_edge, risk_cushion) =
                    compute_calibrated_core_edge(f, self.config.round_trip_cost_bps(), spread);
                compute_readiness_pct(
                    bars_warmed.max(self.config.min_history_bars),
                    self.config.min_history_bars,
                    Some(core_edge - risk_cushion),
                    Some(10.0),
                    0.25,
                    chg_pct,
                )
            } else if bars_warmed > 0 && bars_warmed < self.config.min_history_bars {
                ((bars_warmed * 45) / self.config.min_history_bars.max(1)).clamp(1, 45) as u32
            } else {
                0
            };

            let swing = fc
                .map(|f| (2.2 * f.bar_vol_bps / 10_000.0).clamp(0.008, 0.065))
                .unwrap_or(0.015);
            let floor_price = mkt
                .map(|m| m.floor_price)
                .filter(|p| p.is_finite() && *p > 0.0)
                .unwrap_or_else(|| if price > 0.0 { price * (1.0 - swing) } else { 0.0 });
            let target_price = mkt
                .map(|m| m.target_price)
                .filter(|p| p.is_finite() && *p > 0.0)
                .unwrap_or_else(|| {
                    if price > 0.0 {
                        price * (1.0 + 1.5 * swing)
                    } else {
                        0.0
                    }
                });

            let status_label = if self.calibration_runtime.active {
                "Calibrating".to_string()
            } else if let Some(dec) = self
                .last_decision_cycle
                .as_ref()
                .and_then(|cy| cy.coin_decisions.iter().find(|c| c.symbol == base))
            {
                format!("{} · {}", dec.decision, dec.sub_status)
            } else if is_held {
                if price > 0.0 && floor_price > 0.0 && price <= floor_price * 1.005 {
                    "HOLD · Near Floor".to_string()
                } else {
                    "HOLD · Position".to_string()
                }
            } else if self.kill_switch || self.caps.pressure >= 0.78 {
                "HOLD · Protected".to_string()
            } else if price <= 0.0 && bars_warmed == 0 {
                "HOLD · Awaiting Feed".to_string()
            } else if bars_warmed > 0 && bars_warmed < self.config.min_history_bars {
                format!("HOLD · Warming up {bars_warmed}/{}", self.config.min_history_bars)
            } else if self.autonomy_paused {
                if readiness_pct >= 82 {
                    "HOLD · Setup Ready (Paused)".to_string()
                } else {
                    "HOLD · Paused".to_string()
                }
            } else if readiness_pct >= 82 {
                "BUY · Entry Ready".to_string()
            } else if readiness_pct >= 68 {
                "HOLD · Building Momentum".to_string()
            } else {
                "HOLD · Cash".to_string()
            };

            out.push(WatchedSymbolStatus {
                symbol: base.to_string(),
                name: halal_coin_name(base).to_string(),
                price,
                chg_pct,
                readiness_pct,
                floor_price,
                target_price,
                is_held,
                bars_warmed,
                status_label: sanitize_consumer_copy(&status_label),
            });
        }
        out
    }

    /// Converts one `JournalEntry` into a consumer-clean `LiveActivityItem` (`None` if internal/redundant).
    pub fn journal_entry_activity(&self, entry: &JournalEntry) -> Option<LiveActivityItem> {
        let reserve_pct = (self.caps.reserve_target * 100.0).round() as u32;
        let coin_cap_pct = (self.caps.per_coin_cap * 100.0).round() as u32;
        journal_entry_to_activity_item(entry, reserve_pct, coin_cap_pct)
    }

    /// Returns up to `limit` newest consumer-clean `LiveActivityItem`s from Aras's journal.
    pub fn activity_timeline(&self, limit: usize) -> Vec<LiveActivityItem> {
        let reserve_pct = (self.caps.reserve_target * 100.0).round() as u32;
        let coin_cap_pct = (self.caps.per_coin_cap * 100.0).round() as u32;
        let mut items = Vec::with_capacity(limit.min(self.journal.len()));
        for entry in self.journal.iter().rev() {
            if items.len() >= limit {
                break;
            }
            if let Some(item) = journal_entry_to_activity_item(entry, reserve_pct, coin_cap_pct) {
                items.push(item);
            }
        }
        items
    }

    /// Standalone `LiveActivitySnapshot` derived solely from `Aras` internal state.
    pub fn live_activity_snapshot(
        &self,
        now_ts_ms: TsMs,
        poll_interval_secs: u64,
        bar_interval_secs: u64,
    ) -> LiveActivitySnapshot {
        let last_poll = self.last_bar_ts.values().copied().max().unwrap_or(self.updated_ts);
        let api_connected = !self.bars.is_empty() || !self.paper.positions.is_empty();
        self.live_activity_with_market(
            now_ts_ms,
            last_poll,
            poll_interval_secs,
            bar_interval_secs,
            api_connected,
            &[],
        )
    }

    /// Full `LiveActivitySnapshot` combining `Aras` intelligence state with live Spot quotes & holdings.
    pub fn live_activity_with_market(
        &self,
        now_ts_ms: TsMs,
        last_poll_ts_ms: TsMs,
        poll_interval_secs: u64,
        bar_interval_secs: u64,
        api_connected: bool,
        market_inputs: &[MarketWatchInput],
    ) -> LiveActivitySnapshot {
        let poll_secs = poll_interval_secs.max(1);
        let bar_secs = bar_interval_secs.max(60);
        let bar_ms = bar_secs * 1_000;
        let next_bar_boundary_ms = ((now_ts_ms / bar_ms) + 1) * bar_ms;
        let bar_close_secs = ((next_bar_boundary_ms.saturating_sub(now_ts_ms) + 999) / 1_000)
            .clamp(1, bar_secs);

        let next_check_secs = if last_poll_ts_ms == 0 || now_ts_ms < last_poll_ts_ms {
            poll_secs.min(bar_close_secs)
        } else {
            let elapsed_secs = (now_ts_ms - last_poll_ts_ms) / 1_000;
            if elapsed_secs >= poll_secs {
                1
            } else {
                (poll_secs - elapsed_secs).max(1)
            }
        };

        let watching = self.watched_symbols_status(market_inputs);
        let events = self.activity_timeline(24);
        let recent_trade = events.first().and_then(|ev| {
            if (ev.activity_kind == ActivityKind::TradeBuy
                || ev.activity_kind == ActivityKind::TradeSell)
                && now_ts_ms.saturating_sub(ev.ts_ms) <= 90_000
            {
                ev.focus_symbol
                    .as_deref()
                    .map(|sym| (&ev.activity_kind, sym))
            } else {
                None
            }
        });

        let reserve_pct = (self.caps.reserve_target * 100.0).round() as u32;
        let coin_cap_pct = (self.caps.per_coin_cap * 100.0).round() as u32;
        let (
            activity_kind,
            focus_symbol,
            mut doing_headline,
            mut doing_detail,
            mut next_action_when,
            chips,
        ) = compose_live_activity_summary(
            self.calibration_runtime.active,
            &self.calibration_runtime.headline,
            &self.calibration_runtime.detail,
            self.kill_switch,
            self.caps.pressure,
            self.autonomy_paused,
            api_connected,
            reserve_pct,
            coin_cap_pct,
            next_check_secs,
            bar_close_secs,
            &watching,
            recent_trade,
        );

        if !self.calibration_runtime.active {
            if let Some(cy) = self.latest_decision_cycle(now_ts_ms) {
                let next_10m_txt =
                    crate::driver_copy::format_duration_clean(cy.next_decision_in_secs.max(1));
                next_action_when = sanitize_consumer_copy(&format!(
                    "Next 10m HOLD/BUY/SELL decision in {next_10m_txt} (fast floor check in {next_check_secs}s); enters only at >= 82% readiness within {coin_cap_pct}% coin cap."
                ));
                if doing_detail.len() < 180 {
                    doing_detail = sanitize_consumer_copy(&format!(
                        "{} {}",
                        cy.current_situation_summary, cy.full_market_check.market_posture
                    ));
                }
                if cy.portfolio_decision == "BUY" && !cy.buy_symbols.is_empty() && !self.autonomy_paused && api_connected {
                    doing_headline = sanitize_consumer_copy(&format!(
                        "10m Verdict BUY ({}) and HOLD {} other Halal coins",
                        cy.buy_symbols.join(", "),
                        9usize.saturating_sub(cy.buy_symbols.len())
                    ));
                } else if cy.portfolio_decision == "SELL" && !cy.sell_symbols.is_empty() && !self.autonomy_paused && api_connected {
                    doing_headline = sanitize_consumer_copy(&format!(
                        "10m Verdict SELL ({}) for capital protection; HOLD {} other Halal coins",
                        cy.sell_symbols.join(", "),
                        9usize.saturating_sub(cy.sell_symbols.len())
                    ));
                }
            }
        }

        LiveActivitySnapshot {
            ts_ms: now_ts_ms,
            activity_kind,
            focus_symbol,
            watching,
            headline: doing_headline.clone(),
            doing_headline,
            doing_detail,
            next_check_secs,
            bar_close_secs,
            next_action_when,
            chips,
            events,
        }
    }

    // ---------------------------------------------------------------------
    // 10-Minute (600s) 9-Coin Situational HOLD / BUY / SELL Decision Engine
    // ---------------------------------------------------------------------

    /// Ingests bounded multi-timeframe historical candles (`"1d"` up to 120 bars, `"4h"` up to 192 bars,
    /// `"5m"` up to 144 bars) for an approved Halal coin without mutating `FrozenPlasticity` parameters.
    pub fn ingest_historical_bars(&mut self, symbol: &str, timeframe: &str, bars: &[Bar]) -> usize {
        let Some(canon) = canonical_halal_symbol(symbol) else {
            return 0;
        };
        let pair = format!("{canon}USDT");
        match timeframe.trim().to_ascii_lowercase().as_str() {
            "1d" | "1day" | "daily" => {
                let clean = sanitize_valid_bars(bars, MAX_BARS_1D);
                let n = clean.len();
                self.bars_1d.insert(pair, clean);
                n
            }
            "4h" => {
                let clean = sanitize_valid_bars(bars, MAX_BARS_4H);
                let n = clean.len();
                self.bars_4h.insert(pair, clean);
                n
            }
            "5m" => {
                let clean = sanitize_valid_bars(bars, MAX_BARS_5M);
                let n = clean.len();
                self.bars_5m.insert(pair, clean);
                n
            }
            "15m" => {
                let clean = sanitize_valid_bars(bars, self.config.max_history_bars);
                let n = clean.len();
                if !self.bars.contains_key(&pair) {
                    self.bars.insert(pair, clean);
                }
                n
            }
            _ => 0,
        }
    }

    /// Convenience one-shot ingestion of `90d` (`1d`), `30d` (`4h`), and intraday (`5m`) bars for one coin,
    /// returning its updated `HistoricalRegimeProfile`.
    pub fn ingest_historical_context(
        &mut self,
        symbol: &str,
        bars_1d: &[Bar],
        bars_4h: &[Bar],
        bars_5m: &[Bar],
    ) -> Option<HistoricalRegimeProfile> {
        let canon = canonical_halal_symbol(symbol)?;
        if !bars_1d.is_empty() {
            self.ingest_historical_bars(canon, "1d", bars_1d);
        }
        if !bars_4h.is_empty() {
            self.ingest_historical_bars(canon, "4h", bars_4h);
        }
        if !bars_5m.is_empty() {
            self.ingest_historical_bars(canon, "5m", bars_5m);
        }
        self.historical_regime_profile(canon, None)
    }

    /// Computes `HistoricalRegimeProfile` (`90d` range, drawdown from `90d` high, `30d` trend slope,
    /// volatility regime percentile, support/resistance cushion, and matured memory accuracy) for `symbol`.
    /// Returns `None` for any unknown or non-approved symbol (never silently defaults to `"BTC"`).
    pub fn historical_regime_profile(
        &self,
        symbol: &str,
        current_price_override: Option<f64>,
    ) -> Option<HistoricalRegimeProfile> {
        let canon = canonical_halal_symbol(symbol)?;
        let pair = format!("{canon}USDT");
        let b1d = self.bars_1d.get(&pair).map(Vec::as_slice).unwrap_or(&[]);
        let b4h = self.bars_4h.get(&pair).map(Vec::as_slice).unwrap_or(&[]);
        let b5m = self.bars_5m.get(&pair).map(Vec::as_slice).unwrap_or(&[]);
        let b15m = self.bars.get(&pair).map(Vec::as_slice).unwrap_or(&[]);
        build_historical_regime_profile(
            canon,
            b1d,
            b4h,
            b5m,
            b15m,
            current_price_override,
            &self.memory.episodes,
        )
    }

    /// Computes `FullMarketCheck` across all 9 approved Halal coins (`9/9` breadth, dispersion,
    /// `BTC` leadership vs alts, `PAXG` defensive gold divergence, and live taker order-flow & spread).
    pub fn full_market_check(
        &self,
        now_ts_ms: TsMs,
        coin_inputs: &[SituationalCoinInput],
    ) -> FullMarketCheck {
        let mut chg_map = BTreeMap::new();
        let mut micro_map = BTreeMap::new();
        for &sym in &APPROVED_HALAL_SYMBOLS {
            let pair = format!("{sym}USDT");
            let chg = coin_inputs
                .iter()
                .find(|c| canonical_halal_symbol(&c.symbol) == Some(sym) && c.price > 0.0)
                .map(|c| c.chg_24h_pct)
                .or_else(|| {
                    if let Some(b1d) = self.bars_1d.get(&pair) {
                        if b1d.len() >= 2 && b1d[b1d.len() - 2].close > 0.0 {
                            return Some(
                                ((b1d[b1d.len() - 1].close / b1d[b1d.len() - 2].close) - 1.0)
                                    * 100.0,
                            );
                        }
                    }
                    None
                });
            chg_map.insert(sym.to_string(), chg);
            if let Some(m) = self
                .live_micro_detail
                .get(&pair)
                .or_else(|| self.live_micro_detail.get(sym))
                .filter(|m| m.is_live())
                .cloned()
            {
                micro_map.insert(sym.to_string(), m);
            }
        }
        build_full_market_check(now_ts_ms, &chg_map, &micro_map)
    }

    /// Returns `true` when no 10-minute situational cycle has run yet or `DECISION_INTERVAL_SECS` (`600s`) has elapsed.
    pub fn is_situational_cycle_due(&self, now_ts_ms: TsMs) -> bool {
        match &self.last_decision_cycle {
            None => true,
            Some(prev) => now_ts_ms >= prev.next_decision_at_ms,
        }
    }

    /// Returns the most recent 10-minute `DecisionCycleReport` with `next_decision_in_secs` updated to `now_ts_ms`.
    pub fn latest_decision_cycle(&self, now_ts_ms: TsMs) -> Option<DecisionCycleReport> {
        self.last_decision_cycle
            .as_ref()
            .map(|r| r.with_now(now_ts_ms))
    }

    /// Runs an explicit 10-minute (`600s`) situational `HOLD / BUY / SELL` decision cycle across all 9 Halal coins,
    /// persisting the report on `Aras` and logging a consumer-pure timeline entry (`focus_symbol: None` when multi-coin).
    pub fn evaluate_situational_cycle(
        &mut self,
        now_ts_ms: TsMs,
        api_connected: bool,
        cash_usd: f64,
        equity_usd: f64,
        coin_inputs: &[SituationalCoinInput],
    ) -> DecisionCycleReport {
        let cycle_id = if self.next_decision_cycle_id == 0 {
            1
        } else {
            self.next_decision_cycle_id
        };
        self.next_decision_cycle_id = cycle_id.saturating_add(1);

        // Never substitute synthetic paper cash when wallet balance is zero or unsynced!
        let eff_cash = if cash_usd.is_finite() && cash_usd >= 0.0 {
            cash_usd
        } else {
            0.0
        };
        let eff_eq = if equity_usd.is_finite() && equity_usd > 0.0 {
            equity_usd
        } else {
            0.0
        };

        let derived_inputs: Vec<SituationalCoinInput>;
        let inputs_ref: &[SituationalCoinInput] = if coin_inputs.is_empty() {
            derived_inputs = APPROVED_HALAL_SYMBOLS
                .iter()
                .map(|&sym| {
                    let pair = format!("{sym}USDT");
                    let px = self
                        .marks_micro
                        .get(&pair)
                        .map(|m| (*m as f64) / 1_000_000.0)
                        .or_else(|| self.bars.get(&pair).and_then(|h| h.last().map(|b| b.close)))
                        .or_else(|| self.bars_5m.get(&pair).and_then(|h| h.last().map(|b| b.close)))
                        .or_else(|| self.bars_1d.get(&pair).and_then(|h| h.last().map(|b| b.close)))
                        .unwrap_or(0.0);
                    let pos = self.paper.position(&pair);
                    let qty = pos.map(|p| (p.qty_micro as f64) / 1_000_000.0).unwrap_or(0.0);
                    let avg_px = pos
                        .map(|p| (p.avg_entry_price_micro as f64) / 1_000_000.0)
                        .unwrap_or(0.0);
                    let cost_usd = pos
                        .map(|p| (p.cost_basis_micro as f64) / 1_000_000.0)
                        .unwrap_or(0.0);
                    SituationalCoinInput {
                        symbol: sym.to_string(),
                        price: px,
                        chg_24h_pct: 0.0,
                        is_held: qty > 0.0,
                        held_qty: qty,
                        cost_basis_usd: cost_usd,
                        avg_entry_price: avg_px,
                        floor_price: if px > 0.0 { px * 0.982 } else { 0.0 },
                        target_price: if px > 0.0 { px * 1.028 } else { 0.0 },
                    }
                })
                .collect();
            &derived_inputs
        } else {
            coin_inputs
        };

        let report = compute_situational_decision_cycle(
            cycle_id,
            now_ts_ms,
            api_connected,
            self.autonomy_paused,
            self.kill_switch,
            self.calibration_runtime.active,
            self.config.min_history_bars,
            self.config.round_trip_cost_bps(),
            &self.caps,
            eff_cash,
            eff_eq,
            &self.bars_1d,
            &self.bars_4h,
            &self.bars_5m,
            &self.bars,
            &self.last_forecasts,
            &self.live_micro_detail,
            &self.memory.episodes,
            inputs_ref,
        );

        let single_sym: Option<String> =
            if report.buy_symbols.len() + report.sell_symbols.len() == 1 {
                report
                    .sell_symbols
                    .first()
                    .or_else(|| report.buy_symbols.first())
                    .cloned()
            } else {
                None
            };

        self.log_journal(
            now_ts_ms,
            "situational_cycle",
            single_sym.as_deref(),
            report.current_situation_summary.clone(),
            Some(json!({
                "cycle_id": report.cycle_id,
                "decision_interval_secs": DECISION_INTERVAL_SECS,
                "portfolio_decision": report.portfolio_decision,
                "paused": self.autonomy_paused || !api_connected,
                "buy_symbols": report.buy_symbols,
                "sell_symbols": report.sell_symbols,
                "hold_position_symbols": report.hold_position_symbols,
                "hold_cash_symbols": report.hold_cash_symbols,
                "old_history_summary": report.old_history_summary,
                "full_market_summary": report.full_market_summary,
                "current_situation_summary": report.current_situation_summary,
            })),
        );

        self.last_decision_cycle = Some(report.clone());
        report
    }

    /// Read-only fast 20s between-cycle protective floor-breach check on held Spot positions.
    pub fn peek_emergency_floor_protections(
        &self,
        now_ts_ms: TsMs,
        coin_inputs: &[SituationalCoinInput],
    ) -> Vec<EmergencyFloorAlert> {
        if self.autonomy_paused || self.kill_switch {
            return Vec::new();
        }
        evaluate_emergency_floor_protections(now_ts_ms, coin_inputs)
    }

    /// Fast 20s between-cycle protective floor-breach check that also logs any emergency exit into the timeline.
    pub fn check_emergency_floor_protections(
        &mut self,
        now_ts_ms: TsMs,
        coin_inputs: &[SituationalCoinInput],
    ) -> Vec<EmergencyFloorAlert> {
        let alerts = self.peek_emergency_floor_protections(now_ts_ms, coin_inputs);
        for al in &alerts {
            self.log_journal(
                now_ts_ms,
                "emergency_floor_exit",
                Some(&al.symbol),
                al.reason.clone(),
                Some(json!({
                    "symbol": al.symbol,
                    "price": al.price,
                    "floor_price": al.floor_price,
                    "breach_pct": al.breach_pct,
                    "decision": al.decision,
                })),
            );
        }
        alerts
    }

    pub fn replay(
        aras_id: &str,
        starting_cash_micro: i64,
        config: ArasConfig,
        born_ts: TsMs,
        events: &[ReplayEvent],
    ) -> Self {
        let mut aras = Aras::new(aras_id, starting_cash_micro, config, born_ts);
        for ev in events {
            match ev {
                ReplayEvent::Bar { symbol, bar } => {
                    aras.on_bar(symbol, bar.clone());
                }
                ReplayEvent::Heartbeat { ts_ms } => {
                    aras.on_heartbeat(*ts_ms);
                }
            }
        }
        aras
    }
}
