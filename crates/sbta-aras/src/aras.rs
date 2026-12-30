// SBTA V2 — Aras Alive Kernel orchestrating the Unified Open-Head Continuous Flow Core,
// 4-Source Screened Coins Constitutional Gate, Continuous Live Risk-Pressure Caps,
// Strictly Residualized Outcome-Maturity Learning, Integer Paper Twin, and Atomic CRC32C Slabs.

use crate::attention::{Attention, SalienceInput};
use crate::beliefs::{BeliefStore, SourceReliability};
use crate::calibration::{CalibrationSummary, CalibrationTracker};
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
use crate::types::{clamp, price_to_micro, Bar, Fill, Identity, JournalEntry, Mode, TsMs};
use crate::weights::WeightUpdate;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::BTreeMap;
use std::path::Path;

const UPDATE_LAW_CFI: &str = "Huberized regime drift + overlap-discounted OU-Kalman readout + plateau-gated OpenFrozenBathAtlas + zero-prior Laplace-RLS calibrator; updated strictly at outcome maturity";
const FORMULA_VERSION: &str = "aras-cfi-v0.3";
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
            rls_w_min: -25.0,
            rls_w_max: 25.0,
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
            self.live_micro.insert(
                symbol.to_string(),
                (taker_buy_ratio.clamp(0.0, 1.0), trade_burst_z.clamp(-6.0, 6.0)),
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
                // without ever exceeding the residualized envelope.
                let aux = 0.03 * case.residual_bps + 0.02 * proto_bps + 0.03 * sem.residual_bps;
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
