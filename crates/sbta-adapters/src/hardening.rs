// SBTA V2 — Exchange Sync & Reliability Guards (Read-Only Safe; Zero Order Placement Methods).
// - Venue auto-detection (Testnet vs Live read-only)
// - Server clock-skew offset sync (prevents Binance -1021)
// - 15s feed staleness watchdog
// - Strict `id > last_id` filter for inclusive `myTrades` `fromId` cursors
// - Ambiguous order retry idempotency state machine (`origClientOrderId` check first)
// - Deposit / withdrawal / transfer read-only parsers (exact integer micro-units)
// - Outbound IP check & stdin-config Telegram alerting (token never in argv or logs)

use crate::{AdapterError, BinanceTestnetClient, HttpTransport, TestnetCredentials, TESTNET_BASE_URL};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::io::Write;
use std::process::{Command, Stdio};

pub const LIVE_BASE_URL: &str = "https://api.binance.com";
pub const DEFAULT_FEED_STALE_MS: u64 = 15_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VenueKind {
    Testnet,
    LiveReadOnly,
}

impl VenueKind {
    pub fn base_url(&self) -> &'static str {
        match self {
            VenueKind::Testnet => TESTNET_BASE_URL,
            VenueKind::LiveReadOnly => LIVE_BASE_URL,
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            VenueKind::Testnet => "Testnet",
            VenueKind::LiveReadOnly => "Live",
        }
    }

    pub fn requires_ip_monitoring(&self) -> bool {
        matches!(self, VenueKind::LiveReadOnly)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VerifiedVenue {
    pub venue: VenueKind,
    pub clock_offset_ms: i64,
    pub can_trade: bool,
    pub can_withdraw: bool,
    pub funded_assets: usize,
}

/// Automatically detects whether credentials belong to Binance Spot Testnet or Live (read-only probe only).
pub fn auto_detect_venue<T: HttpTransport + Clone>(
    transport: T,
    creds: TestnetCredentials,
    local_now_ms: u64,
) -> Result<VerifiedVenue, AdapterError> {
    let mut last_err = AdapterError::Config("no venue responded".to_string());
    for venue in [VenueKind::Testnet, VenueKind::LiveReadOnly] {
        let client = BinanceTestnetClient::new(transport.clone())
            .with_base_url(venue.base_url())
            .with_credentials(creds.clone());
        let server_ms = match client.server_time_ms() {
            Ok(t) => t,
            Err(e) => {
                last_err = e;
                continue;
            }
        };
        let skew = server_ms as i64 - local_now_ms as i64;
        let synced_ts = apply_clock_offset(local_now_ms, skew);
        match client.account(synced_ts, 5_000) {
            Ok(acc) => {
                return Ok(VerifiedVenue {
                    venue,
                    clock_offset_ms: skew,
                    can_trade: acc.can_trade,
                    can_withdraw: acc.can_withdraw,
                    funded_assets: acc.funded_assets,
                });
            }
            Err(e) => last_err = e,
        }
    }
    Err(last_err)
}

#[inline]
pub fn apply_clock_offset(local_ms: u64, offset_ms: i64) -> u64 {
    if offset_ms >= 0 {
        local_ms.saturating_add(offset_ms as u64)
    } else {
        local_ms.saturating_sub(offset_ms.unsigned_abs())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FeedWatchdog {
    pub stale_threshold_ms: u64,
    pub last_message_ms: u64,
}

impl FeedWatchdog {
    pub fn new(stale_threshold_ms: u64, start_ms: u64) -> Self {
        Self {
            stale_threshold_ms: stale_threshold_ms.max(1_000),
            last_message_ms: start_ms,
        }
    }

    pub fn record_message(&mut self, now_ms: u64) {
        self.last_message_ms = self.last_message_ms.max(now_ms);
    }

    pub fn is_stale(&self, now_ms: u64) -> bool {
        now_ms.saturating_sub(self.last_message_ms) > self.stale_threshold_ms
    }

    pub fn age_ms(&self, now_ms: u64) -> u64 {
        now_ms.saturating_sub(self.last_message_ms)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExchangeTradeFill {
    pub id: u64,
    #[serde(default)]
    pub order_id: Option<u64>,
    pub symbol: String,
    pub ts_ms: u64,
    pub is_buyer: bool,
    pub qty_micro: i64,
    pub price_micro: i64,
    pub quote_qty_micro: i64,
    pub commission_micro: i64,
    pub commission_asset: String,
}

/// Strict `id > last_trade_id` filter protecting against inclusive `fromId` exchange APIs
/// so the last fill is never re-folded into cost basis.
pub fn filter_incremental_trades(
    incoming: &[ExchangeTradeFill],
    last_trade_id: u64,
) -> (Vec<ExchangeTradeFill>, u64) {
    let mut out: Vec<ExchangeTradeFill> = incoming
        .iter()
        .filter(|t| t.id > last_trade_id)
        .cloned()
        .collect();
    out.sort_by_key(|t| (t.ts_ms, t.id));
    let new_cursor = out
        .iter()
        .map(|t| t.id)
        .max()
        .unwrap_or(last_trade_id);
    (out, new_cursor)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AmbiguousOrderLookup {
    ConfirmedNotFound,
    FoundOpenOrFilled { exchange_order_id: u64, status: String },
    QueryFailed(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RetryDecision {
    SafeToSubmitNew,
    AdoptExisting { exchange_order_id: u64, status: String },
    HaltUnknownState { client_order_id: String, reason: String },
}

/// Idempotency guard prohibiting blind re-POST of ambiguous/timed-out orders.
/// Must always inspect `origClientOrderId` lookup result first.
pub fn decide_ambiguous_order_retry(
    client_order_id: &str,
    lookup: AmbiguousOrderLookup,
) -> RetryDecision {
    match lookup {
        AmbiguousOrderLookup::ConfirmedNotFound => RetryDecision::SafeToSubmitNew,
        AmbiguousOrderLookup::FoundOpenOrFilled {
            exchange_order_id,
            status,
        } => RetryDecision::AdoptExisting {
            exchange_order_id,
            status,
        },
        AmbiguousOrderLookup::QueryFailed(reason) => RetryDecision::HaltUnknownState {
            client_order_id: client_order_id.to_string(),
            reason,
        },
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExternalCashFlow {
    pub external_ref: String,
    pub ts_ms: u64,
    pub asset: String,
    pub delta_micro: i64,
    pub kind: String,
}

fn decimal_str_to_micro(v: &Value) -> Option<i64> {
    let f = match v {
        Value::String(s) => s.trim().parse::<f64>().ok()?,
        Value::Number(n) => n.as_f64()?,
        _ => return None,
    };
    if !f.is_finite() {
        return None;
    }
    Some((f * 1_000_000.0).round() as i64)
}

pub fn parse_deposit_history(v: &Value) -> Vec<ExternalCashFlow> {
    let Some(arr) = v.as_array() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in arr {
        let status = item.get("status").and_then(|x| x.as_i64()).unwrap_or(-1);
        // Binance deposit status 1 == success.
        if status != 1 {
            continue;
        }
        let Some(amount_micro) = item.get("amount").and_then(decimal_str_to_micro) else {
            continue;
        };
        let asset = item
            .get("coin")
            .and_then(|x| x.as_str())
            .unwrap_or("USDT")
            .to_string();
        let tx_id = item
            .get("txId")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string();
        let ts_ms = item.get("insertTime").and_then(|x| x.as_u64()).unwrap_or(0);
        out.push(ExternalCashFlow {
            external_ref: if tx_id.is_empty() {
                format!("dep:{ts_ms}:{asset}")
            } else {
                format!("dep:{tx_id}")
            },
            ts_ms,
            asset,
            delta_micro: amount_micro.abs(),
            kind: "deposit".to_string(),
        });
    }
    out
}

pub fn parse_withdraw_history(v: &Value) -> Vec<ExternalCashFlow> {
    let Some(arr) = v.as_array() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in arr {
        let status = item.get("status").and_then(|x| x.as_i64()).unwrap_or(-1);
        // Binance withdraw status 6 == completed.
        if status != 6 {
            continue;
        }
        let Some(amount_micro) = item.get("amount").and_then(decimal_str_to_micro) else {
            continue;
        };
        let fee_micro = item
            .get("transactionFee")
            .and_then(decimal_str_to_micro)
            .unwrap_or(0)
            .abs();
        let asset = item
            .get("coin")
            .and_then(|x| x.as_str())
            .unwrap_or("USDT")
            .to_string();
        let id = item
            .get("id")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string();
        let ts_ms = item
            .get("applyTime")
            .and_then(|x| x.as_u64())
            .unwrap_or(0);
        out.push(ExternalCashFlow {
            external_ref: if id.is_empty() {
                format!("wd:{ts_ms}:{asset}")
            } else {
                format!("wd:{id}")
            },
            ts_ms,
            asset,
            delta_micro: -(amount_micro.abs().saturating_add(fee_micro)),
            kind: "withdrawal".to_string(),
        });
    }
    out
}

pub fn parse_public_ip_response(body: &str) -> Option<String> {
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(v) = serde_json::from_str::<Value>(trimmed) {
        if let Some(ip) = v.get("ip").and_then(|x| x.as_str()) {
            return Some(ip.trim().to_string());
        }
    }
    if trimmed.len() <= 64 && trimmed.chars().all(|c| c.is_ascii_hexdigit() || c == '.' || c == ':') {
        return Some(trimmed.to_string());
    }
    None
}

/// Sends a Telegram alert via `curl --config -` stdin so the bot token never enters process argv.
pub fn send_telegram_alert(bot_token: &str, chat_id: &str, message: &str) -> Result<(), AdapterError> {
    let tok = bot_token.trim();
    let cid = chat_id.trim();
    if tok.is_empty() || cid.is_empty() {
        return Err(AdapterError::Config(
            "telegram bot token and chat id required".to_string(),
        ));
    }
    let url = format!("https://api.telegram.org/bot{tok}/sendMessage");
    let body = serde_json::json!({
        "chat_id": cid,
        "text": message,
        "disable_web_page_preview": true
    })
    .to_string();
    let cfg = format!(
        "url = \"{}\"\nheader = \"Content-Type: application/json\"\nrequest = POST\n",
        url.replace('\\', "\\\\").replace('"', "\\\"")
    );
    let mut cmd = Command::new("curl");
    cmd.arg("--silent")
        .arg("--show-error")
        .arg("--max-time")
        .arg("10")
        .arg("--proto")
        .arg("=https")
        .arg("--config")
        .arg("-")
        .arg("--data-binary")
        .arg(body)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd
        .spawn()
        .map_err(|e| AdapterError::Transport(format!("spawn curl: {e}")))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(cfg.as_bytes())
            .map_err(|e| AdapterError::Transport(format!("write telegram curl config: {e}")))?;
    }
    let out = child
        .wait_with_output()
        .map_err(|e| AdapterError::Transport(format!("wait telegram curl: {e}")))?;
    if !out.status.success() {
        return Err(AdapterError::Transport(
            "telegram delivery failed (credentials redacted)".to_string(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_skew_and_feed_watchdog_work() {
        assert_eq!(apply_clock_offset(1_000_000, -500), 999_500);
        assert_eq!(apply_clock_offset(1_000_000, 1_250), 1_001_250);

        let mut wd = FeedWatchdog::new(DEFAULT_FEED_STALE_MS, 100_000);
        assert!(!wd.is_stale(114_999));
        assert!(wd.is_stale(115_001));
        wd.record_message(115_001);
        assert!(!wd.is_stale(120_000));
    }

    #[test]
    fn incremental_trade_filter_is_strictly_greater_than_cursor() {
        let trades = vec![
            ExchangeTradeFill {
                id: 100,
                order_id: None,
                symbol: "BTCUSDT".to_string(),
                ts_ms: 10,
                is_buyer: true,
                qty_micro: 1_000,
                price_micro: 90_000_000_000,
                quote_qty_micro: 90_000_000,
                commission_micro: 0,
                commission_asset: "USDT".to_string(),
            },
            ExchangeTradeFill {
                id: 101,
                order_id: None,
                symbol: "BTCUSDT".to_string(),
                ts_ms: 20,
                is_buyer: true,
                qty_micro: 2_000,
                price_micro: 91_000_000_000,
                quote_qty_micro: 182_000_000,
                commission_micro: 0,
                commission_asset: "USDT".to_string(),
            },
        ];
        let (fresh, next_cursor) = filter_incremental_trades(&trades, 100);
        assert_eq!(fresh.len(), 1);
        assert_eq!(fresh[0].id, 101);
        assert_eq!(next_cursor, 101);
    }

    #[test]
    fn ambiguous_order_retry_guard_prevents_duplicates() {
        assert_eq!(
            decide_ambiguous_order_retry("cid-1", AmbiguousOrderLookup::ConfirmedNotFound),
            RetryDecision::SafeToSubmitNew
        );
        assert!(matches!(
            decide_ambiguous_order_retry(
                "cid-1",
                AmbiguousOrderLookup::FoundOpenOrFilled {
                    exchange_order_id: 42,
                    status: "FILLED".to_string(),
                }
            ),
            RetryDecision::AdoptExisting { exchange_order_id: 42, .. }
        ));
        assert!(matches!(
            decide_ambiguous_order_retry(
                "cid-1",
                AmbiguousOrderLookup::QueryFailed("timeout".to_string())
            ),
            RetryDecision::HaltUnknownState { .. }
        ));
    }

    #[test]
    fn deposit_and_withdraw_parsers_extract_integer_micro_units() {
        let deps = serde_json::json!([
            {"coin":"USDT","amount":"500.25","status":1,"txId":"tx1","insertTime":1000},
            {"coin":"USDT","amount":"99.00","status":0,"txId":"pending","insertTime":1001}
        ]);
        let parsed_d = parse_deposit_history(&deps);
        assert_eq!(parsed_d.len(), 1);
        assert_eq!(parsed_d[0].delta_micro, 500_250_000);

        let wds = serde_json::json!([
            {"coin":"USDT","amount":"120.00","transactionFee":"1.00","status":6,"id":"w1","applyTime":2000}
        ]);
        let parsed_w = parse_withdraw_history(&wds);
        assert_eq!(parsed_w.len(), 1);
        assert_eq!(parsed_w[0].delta_micro, -121_000_000);
    }
}
