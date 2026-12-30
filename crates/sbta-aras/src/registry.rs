// SBTA V2 — Predefined 4-source Screened Coins Registry (§5.1 / §11 / §12.1).
// Constitutional rules:
// 1. Coin must be covered in >= 3 of the 4 Shariah screening sources (IFG, CryptoHalal, Musaffa, AAOIFI).
// 2. Any covering source marking the coin NON_COMPLIANT / RED excludes it from tradability even at 3/4 or 4/4.
// 3. AMBER / GREY verdicts (at >= 3/4 coverage and zero RED) remain visible with full 4-source provenance,
//    block all new buys, and trigger deterministic unwind if held.
// 4. Unregistered symbols fail closed (no new buys, unwind if held).

use crate::persist::crc32c;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

const EMBEDDED_V1_JSON: &str = include_str!("../../../config/screened_coins_v1.json");

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SourceVerdict {
    Compliant,
    Grey,
    NonCompliant,
    Unlisted,
}

impl SourceVerdict {
    pub fn is_covered(self) -> bool {
        self != SourceVerdict::Unlisted
    }

    pub fn is_red(self) -> bool {
        self == SourceVerdict::NonCompliant
    }

    pub fn is_amber(self) -> bool {
        self == SourceVerdict::Grey
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct FourSourceVerdicts {
    pub ifg: SourceVerdict,
    pub cryptohalal: SourceVerdict,
    pub musaffa: SourceVerdict,
    pub aaoifi: SourceVerdict,
}

impl FourSourceVerdicts {
    pub fn as_array(&self) -> [SourceVerdict; 4] {
        [self.ifg, self.cryptohalal, self.musaffa, self.aaoifi]
    }

    pub fn covered_count(&self) -> u8 {
        self.as_array().iter().filter(|v| v.is_covered()).count() as u8
    }

    pub fn has_red(&self) -> bool {
        self.as_array().iter().any(|v| v.is_red())
    }

    pub fn has_amber(&self) -> bool {
        self.as_array().iter().any(|v| v.is_amber())
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CoinScreenStatus {
    TradableGreen,
    AmberNoNewEntries,
    RedExcluded,
    InsufficientCoverage,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ScreenedCoin {
    pub symbol: String,
    pub name: String,
    pub covered_sources: u8,
    pub status: CoinScreenStatus,
    pub sources: FourSourceVerdicts,
    pub rationale: String,
    #[serde(default)]
    pub source_checked_utc: String,
}

impl ScreenedCoin {
    /// Re-derives the constitutional status directly from the 4 source verdicts
    /// (and never loosens a declared RED/AMBER status in the snapshot).
    pub fn canonical_status(&self) -> (u8, CoinScreenStatus) {
        let cov = self.sources.covered_count();
        let derived = if self.sources.has_red() || self.status == CoinScreenStatus::RedExcluded {
            CoinScreenStatus::RedExcluded
        } else if cov < 3 {
            CoinScreenStatus::InsufficientCoverage
        } else if self.sources.has_amber() || self.status == CoinScreenStatus::AmberNoNewEntries {
            CoinScreenStatus::AmberNoNewEntries
        } else {
            CoinScreenStatus::TradableGreen
        };
        (cov, derived)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct RawRegistryDoc {
    registry_id: String,
    coins: Vec<ScreenedCoin>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ScreenDecision {
    pub symbol: String,
    pub registry_id: String,
    pub snapshot_crc32c: u32,
    pub status: CoinScreenStatus,
    pub covered_sources: u8,
    pub allows_new_buy: bool,
    pub requires_unwind_if_held: bool,
    pub reason_code: String,
    pub sources: Option<FourSourceVerdicts>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ScreenedCoinsRegistry {
    pub registry_id: String,
    pub snapshot_crc32c: u32,
    pub coins: BTreeMap<String, ScreenedCoin>,
}

impl Default for ScreenedCoinsRegistry {
    fn default() -> Self {
        Self::embedded_v1()
    }
}

impl ScreenedCoinsRegistry {
    pub fn embedded_v1() -> Self {
        Self::load_from_json_str(EMBEDDED_V1_JSON)
            .expect("embedded config/screened_coins_v1.json must be valid")
    }

    pub fn load_from_path(path: &Path) -> Result<Self, String> {
        let raw = fs::read_to_string(path)
            .map_err(|e| format!("read registry {}: {e}", path.display()))?;
        Self::load_from_json_str(&raw)
    }

    pub fn load_from_json_str(raw: &str) -> Result<Self, String> {
        let doc: RawRegistryDoc =
            serde_json::from_str(raw).map_err(|e| format!("parse registry json: {e}"))?;
        if doc.registry_id.trim().is_empty() {
            return Err("registry_id must be non-empty".to_string());
        }
        let digest = crc32c(raw.as_bytes());
        let mut coins = BTreeMap::new();
        for mut c in doc.coins {
            c.symbol = c.symbol.trim().to_ascii_uppercase();
            if c.symbol.is_empty() {
                continue;
            }
            let (cov, canonical) = c.canonical_status();
            c.covered_sources = cov;
            c.status = canonical;
            coins.insert(c.symbol.clone(), c);
        }
        Ok(Self {
            registry_id: doc.registry_id,
            snapshot_crc32c: digest,
            coins,
        })
    }

    pub fn tradable_green_symbols(&self) -> Vec<String> {
        self.coins
            .values()
            .filter(|c| c.status == CoinScreenStatus::TradableGreen)
            .map(|c| c.symbol.clone())
            .collect()
    }

    pub fn amber_symbols(&self) -> Vec<String> {
        self.coins
            .values()
            .filter(|c| c.status == CoinScreenStatus::AmberNoNewEntries)
            .map(|c| c.symbol.clone())
            .collect()
    }

    pub fn red_symbols(&self) -> Vec<String> {
        self.coins
            .values()
            .filter(|c| c.status == CoinScreenStatus::RedExcluded)
            .map(|c| c.symbol.clone())
            .collect()
    }

    /// Constitutional pre-trade and hold evaluation for `symbol` (fail-closed if unknown).
    pub fn evaluate(&self, symbol: &str) -> ScreenDecision {
        let norm = symbol.trim().to_ascii_uppercase();
        let Some(coin) = self.coins.get(&norm) else {
            return ScreenDecision {
                symbol: norm,
                registry_id: self.registry_id.clone(),
                snapshot_crc32c: self.snapshot_crc32c,
                status: CoinScreenStatus::InsufficientCoverage,
                covered_sources: 0,
                allows_new_buy: false,
                requires_unwind_if_held: true,
                reason_code: "screen_unregistered_symbol".to_string(),
                sources: None,
            };
        };

        let (cov, status) = coin.canonical_status();
        let (allows_new_buy, requires_unwind_if_held, reason_code) = match status {
            CoinScreenStatus::TradableGreen => (true, false, "screen_green_3of4_pass"),
            CoinScreenStatus::AmberNoNewEntries => (false, true, "screen_amber_no_new_entries"),
            CoinScreenStatus::RedExcluded => (false, true, "screen_red_excluded"),
            CoinScreenStatus::InsufficientCoverage => (false, true, "screen_below_3of4_coverage"),
        };

        ScreenDecision {
            symbol: norm,
            registry_id: self.registry_id.clone(),
            snapshot_crc32c: self.snapshot_crc32c,
            status,
            covered_sources: cov,
            allows_new_buy,
            requires_unwind_if_held,
            reason_code: reason_code.to_string(),
            sources: Some(coin.sources.clone()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_v1_enforces_3of4_red_and_amber_rules() {
        let reg = ScreenedCoinsRegistry::embedded_v1();
        assert_eq!(reg.coins.len(), 233);
        assert_eq!(reg.tradable_green_symbols().len(), 122);
        assert_eq!(reg.amber_symbols().len(), 89);
        assert_eq!(reg.red_symbols().len(), 16);

        // BTC, ETH, SOL, ADA, LINK are 4/4 GREEN.
        for sym in ["BTCUSDT", "ETHUSDT", "SOLUSDT", "ADAUSDT", "LINKUSDT"] {
            let d = reg.evaluate(sym);
            assert_eq!(d.status, CoinScreenStatus::TradableGreen, "{sym}");
            assert!(d.allows_new_buy);
            assert!(!d.requires_unwind_if_held);
            assert!(d.covered_sources >= 3);
        }

        // BNBUSDT is 3/4 GREY (AMBER): visible with provenance, blocks new buys, unwinds if held.
        let bnb = reg.evaluate("BNBUSDT");
        assert_eq!(bnb.status, CoinScreenStatus::AmberNoNewEntries);
        assert_eq!(bnb.covered_sources, 3);
        assert!(!bnb.allows_new_buy);
        assert!(bnb.requires_unwind_if_held);
        assert!(bnb.sources.is_some());

        // SUIUSDT & AAVEUSDT are 3/4+ covered with NON_COMPLIANT -> RED excluded!
        for sym in ["SUIUSDT", "AAVEUSDT", "TRXUSDT", "XPLUSDT"] {
            let r = reg.evaluate(sym);
            assert_eq!(r.status, CoinScreenStatus::RedExcluded, "{sym}");
            assert!(!r.allows_new_buy);
            assert!(r.requires_unwind_if_held);
        }

        // UNIUSDT & WLDUSDT have only 2/4 coverage -> excluded for insufficient coverage!
        for sym in ["UNIUSDT", "WLDUSDT"] {
            let u = reg.evaluate(sym);
            assert_eq!(u.status, CoinScreenStatus::InsufficientCoverage, "{sym}");
            assert_eq!(u.covered_sources, 2);
            assert!(!u.allows_new_buy);
            assert!(u.requires_unwind_if_held);
        }

        // Unknown symbol fails closed.
        let unk = reg.evaluate("FAKECOINUSDT");
        assert!(!unk.allows_new_buy);
        assert!(unk.requires_unwind_if_held);
    }
}
