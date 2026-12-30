// SBTA V2 — Exact Integer Zakat Hawl/Nisab & Compliance-Flip Purification Engine.

use serde::{Deserialize, Serialize};

pub const LUNAR_YEAR_DAYS: u32 = 354;
/// Default Nisab thresholds in USD micro-units (refreshable from live spot metal prices).
pub const SILVER_595G_DEFAULT_MICRO: i64 = 714_000_000; // $714.00
pub const GOLD_85G_DEFAULT_MICRO: i64 = 8_215_250_000; // $8,215.25

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NisabStandard {
    Silver595g,
    Gold85g,
}

impl NisabStandard {
    pub fn label(&self) -> &'static str {
        match self {
            NisabStandard::Silver595g => "Silver 595g",
            NisabStandard::Gold85g => "Gold 85g",
        }
    }

    pub fn threshold_micro(&self, silver_595g_micro: i64, gold_85g_micro: i64) -> i64 {
        match self {
            NisabStandard::Silver595g => silver_595g_micro.max(1),
            NisabStandard::Gold85g => gold_85g_micro.max(1),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ZakatBasis {
    Lunar,
    Solar,
}

impl ZakatBasis {
    pub fn rate_ppm(&self) -> i128 {
        match self {
            ZakatBasis::Lunar => 25_000, // 2.500%
            ZakatBasis::Solar => 25_770, // 2.577%
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            ZakatBasis::Lunar => "2.50% Lunar",
            ZakatBasis::Solar => "2.58% Solar",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VenueMode {
    Testnet,
    Live,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PurificationEntry {
    pub ts_ms: i64,
    pub symbol: String,
    pub trigger_reason: String,
    pub tainted_gain_micro: i64,
    pub status: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComplianceFlipEvent {
    pub ts_ms: i64,
    pub symbol: String,
    pub from_status: String,
    pub to_status: String,
    pub realized_gain_micro: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ZakatReport {
    pub venue: VenueMode,
    pub cycle_label: String,
    pub nisab_standard: NisabStandard,
    pub nisab_usd_micro: i64,
    pub basis: ZakatBasis,
    pub rate_label: String,
    pub zakatable_assets_micro: i64,
    pub purification_due_micro: i64,
    pub cushion_micro: i64,
    pub above_nisab: bool,
    pub elapsed_lunar_days: u32,
    pub remaining_lunar_days: u32,
    pub estimated_due_micro: i64,
    pub venue_badge: String,
    pub venue_note: String,
}

pub fn compute_zakat_report(
    venue: VenueMode,
    cycle_label: &str,
    nisab_standard: NisabStandard,
    basis: ZakatBasis,
    gross_assets_micro: i64,
    purification_due_micro: i64,
    elapsed_lunar_days: u32,
    silver_595g_micro: i64,
    gold_85g_micro: i64,
) -> ZakatReport {
    let nisab_micro = nisab_standard.threshold_micro(silver_595g_micro, gold_85g_micro);
    let zakatable = gross_assets_micro
        .saturating_sub(purification_due_micro.max(0))
        .max(0);
    let cushion = zakatable.saturating_sub(nisab_micro);
    let above_nisab = cushion >= 0;
    let estimated_due = if above_nisab {
        ((zakatable as i128) * basis.rate_ppm() / 1_000_000i128) as i64
    } else {
        0
    };
    let clamped_days = if above_nisab {
        elapsed_lunar_days.min(LUNAR_YEAR_DAYS)
    } else {
        0
    };
    let remaining = LUNAR_YEAR_DAYS.saturating_sub(clamped_days);
    let (venue_badge, venue_note) = match venue {
        VenueMode::Testnet => (
            "Practice Preview".to_string(),
            "Practice balance preview. Live Hawl activates when connected to Live.".to_string(),
        ),
        VenueMode::Live => (
            format!("Day {clamped_days} of {LUNAR_YEAR_DAYS}"),
            if above_nisab {
                format!("Above {} threshold. {remaining} lunar days until due date.", nisab_standard.label())
            } else {
                format!("Below {} threshold. Hawl pauses below threshold.", nisab_standard.label())
            },
        ),
    };

    ZakatReport {
        venue,
        cycle_label: cycle_label.to_string(),
        nisab_standard,
        nisab_usd_micro: nisab_micro,
        basis,
        rate_label: basis.label().to_string(),
        zakatable_assets_micro: zakatable,
        purification_due_micro: purification_due_micro.max(0),
        cushion_micro: cushion,
        above_nisab,
        elapsed_lunar_days: clamped_days,
        remaining_lunar_days: remaining,
        estimated_due_micro: estimated_due,
        venue_badge,
        venue_note,
    }
}

/// Evaluates a compliance status transition (`GREEN -> non-GREEN`). Only positive post-flip gains
/// are isolated as purification due; losses never produce negative purification.
pub fn purification_from_compliance_flip(ev: &ComplianceFlipEvent) -> Option<PurificationEntry> {
    if ev.realized_gain_micro <= 0 {
        return None;
    }
    Some(PurificationEntry {
        ts_ms: ev.ts_ms,
        symbol: ev.symbol.clone(),
        trigger_reason: format!("Compliance change unwind for {}", ev.symbol),
        tainted_gain_micro: ev.realized_gain_micro,
        status: "pending".to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_integer_zakat_math_and_purification_exclusion() {
        let rep = compute_zakat_report(
            VenueMode::Live,
            "1448 AH",
            NisabStandard::Silver595g,
            ZakatBasis::Lunar,
            10_482_600_000,
            0,
            284,
            SILVER_595G_DEFAULT_MICRO,
            GOLD_85G_DEFAULT_MICRO,
        );
        assert!(rep.above_nisab);
        assert_eq!(rep.remaining_lunar_days, 70);
        // 10,482.60 * 0.025 = 262.065 -> 262_065_000 micro
        assert_eq!(rep.estimated_due_micro, 262_065_000);

        let solar = compute_zakat_report(
            VenueMode::Live,
            "1448 AH",
            NisabStandard::Gold85g,
            ZakatBasis::Solar,
            8_000_000_000,
            0,
            284,
            SILVER_595G_DEFAULT_MICRO,
            GOLD_85G_DEFAULT_MICRO,
        );
        assert!(!solar.above_nisab);
        assert_eq!(solar.estimated_due_micro, 0);
        assert_eq!(solar.elapsed_lunar_days, 0);

        let p = purification_from_compliance_flip(&ComplianceFlipEvent {
            ts_ms: 100,
            symbol: "EXAMPLE".to_string(),
            from_status: "green".to_string(),
            to_status: "changed".to_string(),
            realized_gain_micro: 12_340_000,
        })
        .expect("positive gain purified");
        assert_eq!(p.tainted_gain_micro, 12_340_000);
    }
}
