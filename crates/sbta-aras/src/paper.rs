// edit: OpenCode (DeepSeek V4.1 Flash), 2026-12-30 13:20 +0400 — SBTA V2 intelligence core: paper broker with exact-unit fills, fees, slippage, one long spot position per symbol, no shorting.

use crate::types::{Fill, TsMs};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Fixed-point units used by the paper twin:
/// - cash / notional in quote micro-units (1e-6 USDT)
/// - qty in base micro-units (1e-6 base asset)
/// - price in quote micro-units per 1 base asset (1e-6 USDT)
pub const MICRO: i128 = 1_000_000;
/// Bounded in-slab fill ring buffer; full history lives in SQLite WAL (`sbta-store`).
pub const MAX_IN_SLAB_FILLS: usize = 256;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Position {
    pub symbol: String,
    pub qty_micro: i64,
    /// Total quote spent to open, including entry fee.
    pub cost_basis_micro: i64,
    pub avg_entry_price_micro: i64,
    pub opened_ts: TsMs,
    pub bars_held: u32,
    pub entry_episode_id: u64,
}

impl Position {
    pub fn market_value_micro(&self, mark_price_micro: i64) -> i64 {
        ((self.qty_micro as i128) * (mark_price_micro as i128) / MICRO) as i64
    }

    pub fn unrealized_pnl_micro(&self, mark_price_micro: i64) -> i64 {
        self.market_value_micro(mark_price_micro) - self.cost_basis_micro
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ClosedTrade {
    pub symbol: String,
    pub fill: Fill,
    pub realized_pnl_micro: i64,
    pub cost_basis_micro: i64,
    pub entry_episode_id: u64,
    pub bars_held: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct PaperBroker {
    pub initial_cash_micro: i64,
    pub cash_micro: i64,
    pub positions: BTreeMap<String, Position>,
    pub fills: Vec<Fill>,
    pub next_fill_id: u64,
    pub realized_pnl_micro: i64,
    pub fees_paid_micro: i64,
    pub closed_trades: u32,
    pub winning_trades: u32,
    pub losing_trades: u32,
}

fn bps_up(price_micro: i64, bps: f64) -> i64 {
    let factor = 1.0 + bps.max(0.0) / 10_000.0;
    (price_micro as f64 * factor).round().max(1.0) as i64
}

fn bps_down(price_micro: i64, bps: f64) -> i64 {
    let factor = 1.0 - bps.max(0.0) / 10_000.0;
    (price_micro as f64 * factor.max(0.0)).round().max(1.0) as i64
}

fn fee_micro(gross_micro: i64, fee_bps: f64) -> i64 {
    let fee = (gross_micro as f64 * fee_bps.max(0.0) / 10_000.0).round();
    if fee.is_finite() {
        fee.max(0.0) as i64
    } else {
        0
    }
}

impl PaperBroker {
    pub fn new(initial_cash_micro: i64) -> Self {
        Self {
            initial_cash_micro,
            cash_micro: initial_cash_micro,
            positions: BTreeMap::new(),
            fills: Vec::new(),
            next_fill_id: 1,
            realized_pnl_micro: 0,
            fees_paid_micro: 0,
            closed_trades: 0,
            winning_trades: 0,
            losing_trades: 0,
        }
    }

    pub fn position(&self, symbol: &str) -> Option<&Position> {
        self.positions.get(symbol)
    }

    pub fn is_long(&self, symbol: &str) -> bool {
        self.positions.contains_key(symbol)
    }

    pub fn exposure_micro(&self, marks: &BTreeMap<String, i64>) -> i64 {
        self.positions
            .values()
            .map(|p| {
                marks
                    .get(&p.symbol)
                    .map(|m| p.market_value_micro(*m))
                    .unwrap_or(p.cost_basis_micro)
            })
            .sum()
    }

    pub fn equity_micro(&self, marks: &BTreeMap<String, i64>) -> i64 {
        self.cash_micro + self.exposure_micro(marks)
    }

    pub fn unrealized_pnl_micro(&self, marks: &BTreeMap<String, i64>) -> i64 {
        self.positions
            .values()
            .map(|p| {
                marks
                    .get(&p.symbol)
                    .map(|m| p.unrealized_pnl_micro(*m))
                    .unwrap_or(0)
            })
            .sum()
    }

    /// Open a long spot paper position. Sizing is capped by the caller (live
    /// risk caps). Adverse slippage and fees are applied on entry.
    #[allow(clippy::too_many_arguments)]
    pub fn buy(
        &mut self,
        ts_ms: TsMs,
        symbol: &str,
        target_notional_micro: i64,
        mark_price_micro: i64,
        fee_bps: f64,
        slippage_bps: f64,
        reason: &str,
        entry_episode_id: u64,
    ) -> Result<Fill, String> {
        if self.positions.contains_key(symbol) {
            return Err("already_long".to_string());
        }
        if target_notional_micro <= 0 || mark_price_micro <= 0 {
            return Err("invalid_notional_or_price".to_string());
        }
        let fill_price = bps_up(mark_price_micro, slippage_bps);
        // qty = target_notional / fill_price in micro units
        let mut qty = ((target_notional_micro as i128) * MICRO / (fill_price as i128)) as i64;
        if qty <= 0 {
            return Err("zero_qty".to_string());
        }
        let mut gross = ((qty as i128) * (fill_price as i128) / MICRO) as i64;
        // Ensure gross + fee fits inside target notional and available cash.
        for _ in 0..4 {
            let fee = fee_micro(gross, fee_bps);
            let total = gross.saturating_add(fee);
            if total <= target_notional_micro && total <= self.cash_micro {
                break;
            }
            let over = (total as i128) * 10_000 / (target_notional_micro.min(self.cash_micro).max(1) as i128);
            let shrink = if over > 10_000 { over as i64 } else { 10_001 };
            qty = ((qty as i128) * 10_000 / (shrink.max(10_001) as i128)) as i64;
            if qty <= 0 {
                return Err("insufficient_cash".to_string());
            }
            gross = ((qty as i128) * (fill_price as i128) / MICRO) as i64;
        }
        let fee = fee_micro(gross, fee_bps);
        let total = gross.saturating_add(fee);
        if total > self.cash_micro || total > target_notional_micro {
            return Err("insufficient_cash".to_string());
        }
        self.cash_micro -= total;
        self.fees_paid_micro = self.fees_paid_micro.saturating_add(fee);
        let pos = Position {
            symbol: symbol.to_string(),
            qty_micro: qty,
            cost_basis_micro: total,
            avg_entry_price_micro: fill_price,
            opened_ts: ts_ms,
            bars_held: 0,
            entry_episode_id,
        };
        self.positions.insert(symbol.to_string(), pos);
        let fill = Fill {
            id: self.next_fill_id,
            ts_ms,
            symbol: symbol.to_string(),
            side: "buy".to_string(),
            qty,
            price_micro: fill_price,
            gross_micro: gross,
            fee_micro: fee,
            realized_pnl_micro: 0,
            reason: reason.to_string(),
        };
        self.next_fill_id += 1;
        self.fills.push(fill.clone());
        if self.fills.len() > MAX_IN_SLAB_FILLS {
            let excess = self.fills.len() - MAX_IN_SLAB_FILLS;
            self.fills.drain(0..excess);
        }
        Ok(fill)
    }

    /// Close the full long position. Never sells more than held; no shorting.
    pub fn sell_all(
        &mut self,
        ts_ms: TsMs,
        symbol: &str,
        mark_price_micro: i64,
        fee_bps: f64,
        slippage_bps: f64,
        reason: &str,
    ) -> Result<ClosedTrade, String> {
        let pos = self
            .positions
            .remove(symbol)
            .ok_or_else(|| "no_position".to_string())?;
        if mark_price_micro <= 0 {
            return Err("invalid_price".to_string());
        }
        let fill_price = bps_down(mark_price_micro, slippage_bps);
        let gross = ((pos.qty_micro as i128) * (fill_price as i128) / MICRO) as i64;
        let fee = fee_micro(gross, fee_bps);
        let net = gross - fee;
        let realized = net - pos.cost_basis_micro;
        self.cash_micro = self.cash_micro.saturating_add(net);
        self.fees_paid_micro = self.fees_paid_micro.saturating_add(fee);
        self.realized_pnl_micro = self.realized_pnl_micro.saturating_add(realized);
        self.closed_trades = self.closed_trades.saturating_add(1);
        if realized > 0 {
            self.winning_trades = self.winning_trades.saturating_add(1);
        } else {
            self.losing_trades = self.losing_trades.saturating_add(1);
        }
        let fill = Fill {
            id: self.next_fill_id,
            ts_ms,
            symbol: symbol.to_string(),
            side: "sell".to_string(),
            qty: pos.qty_micro,
            price_micro: fill_price,
            gross_micro: gross,
            fee_micro: fee,
            realized_pnl_micro: realized,
            reason: reason.to_string(),
        };
        self.next_fill_id += 1;
        self.fills.push(fill.clone());
        if self.fills.len() > MAX_IN_SLAB_FILLS {
            let excess = self.fills.len() - MAX_IN_SLAB_FILLS;
            self.fills.drain(0..excess);
        }
        Ok(ClosedTrade {
            symbol: symbol.to_string(),
            fill,
            realized_pnl_micro: realized,
            cost_basis_micro: pos.cost_basis_micro,
            entry_episode_id: pos.entry_episode_id,
            bars_held: pos.bars_held,
        })
    }

    pub fn increment_holding_bars(&mut self) {
        for p in self.positions.values_mut() {
            p.bars_held = p.bars_held.saturating_add(1);
        }
    }

    pub fn fills_since(&self, last_fill_id: u64) -> Vec<&Fill> {
        self.fills
            .iter()
            .filter(|f| f.id > last_fill_id)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::price_to_micro;

    fn marks(pairs: &[(&str, i64)]) -> BTreeMap<String, i64> {
        pairs.iter().map(|(s, p)| (s.to_string(), *p)).collect()
    }

    #[test]
    fn buy_then_sell_reconciles_cash_equity_and_pnl() {
        let mut b = PaperBroker::new(10_000 * 1_000_000);
        let price = price_to_micro(50_000.0);
        let fill = b
            .buy(1, "BTCUSDT", 1_000 * 1_000_000, price, 10.0, 5.0, "test", 7)
            .unwrap();
        assert!(fill.qty > 0);
        assert_eq!(b.cash_micro + b.fees_paid_micro, b.initial_cash_micro - fill.gross_micro);
        assert!(b.position("BTCUSDT").is_some());
        let m = marks(&[("BTCUSDT", price)]);
        let eq_before = b.equity_micro(&m);
        // Price flat: equity is below start by entry fee + slippage.
        assert!(eq_before < b.initial_cash_micro);

        let higher = price_to_micro(51_000.0);
        let m2 = marks(&[("BTCUSDT", higher)]);
        assert!(b.equity_micro(&m2) > eq_before);

        let closed = b
            .sell_all(2, "BTCUSDT", higher, 10.0, 5.0, "exit")
            .unwrap();
        assert_eq!(closed.entry_episode_id, 7);
        assert!(closed.realized_pnl_micro > 0);
        assert!(b.positions.is_empty());
        assert_eq!(b.cash_micro, b.equity_micro(&BTreeMap::new()));
        // Realized P&L is net of both fees, so cash == initial + realized.
        assert_eq!(b.cash_micro, b.initial_cash_micro + b.realized_pnl_micro);
        assert_eq!(b.fills.len(), 2);
    }

    #[test]
    fn no_short_and_no_overdraft() {
        let mut b = PaperBroker::new(100 * 1_000_000);
        let price = price_to_micro(10.0);
        assert!(b.sell_all(1, "X", price, 0.0, 0.0, "x").is_err());
        let fill = b
            .buy(1, "X", 50 * 1_000_000, price, 0.0, 0.0, "x", 1)
            .unwrap();
        assert!(fill.qty > 0);
        assert!(b
            .buy(2, "X", 10 * 1_000_000, price, 0.0, 0.0, "x", 2)
            .is_err());
        let over = b.buy(2, "Y", 500 * 1_000_000, price, 0.0, 0.0, "x", 3);
        // Oversized target is shrunk to available cash, never an overdraft.
        assert!(b.cash_micro >= 0);
        if let Ok(fill) = over {
            assert!(fill.gross_micro <= 60 * 1_000_000);
        }
        assert!(b.cash_micro >= 0);
    }
}
