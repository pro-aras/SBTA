// SBTA V2 — Aras Alive Kernel & Unified Open-Head Continuous Flow Intelligence Core.
#![forbid(unsafe_code)]

pub mod aras;
pub mod attention;
pub mod beliefs;
pub mod calibration;
pub mod driver_copy;
pub mod drives;
pub mod features;
pub mod flow;
pub mod intentions;
pub mod memory;
pub mod news;
pub mod paper;
pub mod params;
pub mod persist;
pub mod registry;
pub mod risk;
pub mod self_model;
pub mod types;
pub mod weights;

pub use aras::{
    Aras, ArasConfig, CycleReport, HeartbeatReport, MemoryTrace, OutcomeReport, PendingOutcome,
    ReplayEvent,
};
pub use flow::{ContinuousFlowCore, FlowCoreConfig, FlowMetricsSummary, FlowPrediction};
pub use persist::{
    crc32c, load_atomic_slab, save_atomic_slab, LoadReport, PersistError, FORMAT_VERSION,
};
pub use registry::{
    CoinScreenStatus, FourSourceVerdicts, ScreenDecision, ScreenedCoin, ScreenedCoinsRegistry,
    SourceVerdict,
};
pub use types::{Bar, Fill, Identity, JournalEntry, Mode, TsMs};
