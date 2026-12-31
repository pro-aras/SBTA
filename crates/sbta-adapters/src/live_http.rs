// SBTA V2 — Native Rustls (`reqwest`) Exchange, Market, Outbound-IP & Telegram Adapters.
//
// Invariants:
// - `#![forbid(unsafe_code)]`, zero `.unwrap(` in production code.
// - `no_proxy()` by default unless `SBTA_USE_ENV_PROXY=1` (prevents broken desktop proxy env vars).
// - Strict secret redaction: `reqwest::Error::without_url()` + substring & `/bot.../` scrubbing
//   ensure API keys, secrets, and Telegram bot tokens NEVER leak into `AdapterError` or logs.
// - Live API keys are verified against `/sapi/v1/account/apiRestrictions` (with `/api/v3/account`
//   fallback): withdrawal-enabled or Margin/Futures-enabled keys are rejected closed.
// - Incremental trade sync enforces strict `id > last_trade_id` cursor exclusivity.
// - Market order execution checks `origClientOrderId` on any ambiguous timeout/5xx before retry.

use crate::{
    apply_clock_offset, decide_ambiguous_order_retry, filter_incremental_trades,
    parse_book_ticker_value, parse_extended_klines, parse_klines, parse_public_ip_response,
    parse_symbol_rules, AdapterError, AmbiguousOrderLookup, ExchangeTradeFill, ExtendedKlineBar,
    HttpResponse, HttpTransport, RetryDecision, LIVE_BASE_URL, TESTNET_BASE_URL,
};
use hmac::{Hmac, Mac};
use rand::RngCore;
use sbta_aras::Bar;
use sbta_store::VenueMode;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::Sha256;
use std::collections::BTreeMap;
use std::net::Ipv4Addr;
use std::str::FromStr;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

type HmacSha256 = Hmac<Sha256>;

pub const DEFAULT_HTTP_TIMEOUT_SECS: u64 = 10;
pub const IPIFY_IPV4_URL: &str = "https://api.ipify.org";
pub const AWS_CHECKIP_URL: &str = "https://checkip.amazonaws.com";

/// Approved 9 Halal 1x Spot symbols (`(short_sym, display_name)`), paired against `USDT`.
pub const APPROVED_HALAL_SYMBOLS: [(&str, &str); 9] = [
    ("BTC", "Bitcoin"),
    ("PAXG", "PAX Gold"),
    ("ETH", "Ethereum"),
    ("LINK", "Chainlink"),
    ("SOL", "Solana"),
    ("AVAX", "Avalanche"),
    ("LTC", "Litecoin"),
    ("ADA", "Cardano"),
    ("NEAR", "NEAR Protocol"),
];

pub fn is_approved_halal_pair(symbol_or_base: &str) -> bool {
    let up = symbol_or_base.trim().to_ascii_uppercase();
    let base = up.strip_suffix("USDT").unwrap_or(&up);
    APPROVED_HALAL_SYMBOLS.iter().any(|(s, _)| *s == base)
}

/// Returns `true` only when `SBTA_USE_ENV_PROXY` explicitly opts into environment proxy settings.
pub fn use_env_proxy() -> bool {
    std::env::var("SBTA_USE_ENV_PROXY")
        .ok()
        .map(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
        .unwrap_or(false)
}

fn loopback_override(env_var: &str) -> Option<String> {
    let raw = std::env::var(env_var).ok()?;
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.starts_with("http://127.0.0.1:") || trimmed.starts_with("http://localhost:") {
        Some(trimmed.to_string())
    } else {
        None
    }
}

pub fn base_url_for_venue(venue: VenueMode) -> String {
    match venue {
        VenueMode::Testnet => {
            loopback_override("SBTA_BINANCE_TESTNET_BASE")
                .unwrap_or_else(|| TESTNET_BASE_URL.to_string())
        }
        VenueMode::Live => {
            loopback_override("SBTA_BINANCE_MAINNET_BASE")
                .unwrap_or_else(|| LIVE_BASE_URL.to_string())
        }
    }
}

/// Scrubs known secret tokens and Telegram `/bot<token>/` URL segments from any error text.
pub fn redact_secrets(input: &str, secrets: &[&str]) -> String {
    let mut out = input.to_string();
    for sec in secrets {
        let s = sec.trim();
        if !s.is_empty() {
            out = out.replace(s, "[REDACTED]");
        }
    }
    // Also scrub any `/bot<token>/` URL segment if present.
    while let Some(idx) = out.find("/bot") {
        let after = &out[idx + 4..];
        if after.starts_with("[REDACTED]") {
            // Move past already-redacted marker by checking remainder safely.
            let prefix = &out[..idx + 14];
            let rest = scrub_bot_segments(&out[idx + 14..]);
            out = format!("{prefix}{rest}");
            return out;
        }
        let end_rel = after
            .find(|c: char| c == '/' || c == '?' || c.is_whitespace() || c == '"' || c == '\'')
            .unwrap_or(after.len());
        if end_rel > 0 && after[..end_rel].contains(':') {
            let mut next = String::with_capacity(out.len());
            next.push_str(&out[..idx]);
            next.push_str("/bot[REDACTED]");
            next.push_str(&after[end_rel..]);
            out = next;
        } else {
            break;
        }
    }
    out
}

fn scrub_bot_segments(input: &str) -> String {
    let mut out = input.to_string();
    while let Some(idx) = out.find("/bot") {
        let after = &out[idx + 4..];
        if after.starts_with("[REDACTED]") {
            break;
        }
        let end_rel = after
            .find(|c: char| c == '/' || c == '?' || c.is_whitespace() || c == '"' || c == '\'')
            .unwrap_or(after.len());
        if end_rel > 0 && after[..end_rel].contains(':') {
            let mut next = String::with_capacity(out.len());
            next.push_str(&out[..idx]);
            next.push_str("/bot[REDACTED]");
            next.push_str(&after[end_rel..]);
            out = next;
        } else {
            break;
        }
    }
    out
}

fn redact_adapter_error(err: AdapterError, secrets: &[&str]) -> AdapterError {
    match err {
        AdapterError::Io(m) => AdapterError::Io(redact_secrets(&m, secrets)),
        AdapterError::Config(m) => AdapterError::Config(redact_secrets(&m, secrets)),
        AdapterError::Transport(m) => AdapterError::Transport(redact_secrets(&m, secrets)),
        AdapterError::Http { status, snippet } => AdapterError::Http {
            status,
            snippet: redact_secrets(&snippet, secrets),
        },
        AdapterError::Api { code, msg } => AdapterError::Api {
            code,
            msg: redact_secrets(&msg, secrets),
        },
        AdapterError::Parse(m) => AdapterError::Parse(redact_secrets(&m, secrets)),
        AdapterError::MissingEnv(m) => AdapterError::MissingEnv(redact_secrets(&m, secrets)),
    }
}

fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn hmac_sha256_hex(secret: &str, query: &str) -> Result<String, AdapterError> {
    let mut mac = HmacSha256::new_from_slice(secret.as_bytes())
        .map_err(|_| AdapterError::Config("HMAC key initialization failed".to_string()))?;
    mac.update(query.as_bytes());
    Ok(hex::encode(mac.finalize().into_bytes()))
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    s.chars().take(max_chars).collect()
}

/// Generates a collision-free Binance Spot `clientOrderId` (`<= 30` alphanumeric/underscore chars).
pub fn generate_client_order_id() -> String {
    let ts = now_epoch_ms();
    let mut rnd = [0u8; 4];
    rand::rngs::OsRng.fill_bytes(&mut rnd);
    let r = u32::from_le_bytes(rnd);
    format!("sbta_{ts}_{r:08x}")
}

// -------------------------------------------------------------------------
// Extended HTTP Transport (`GET` + `POST`) & Pure-Rust `ReqwestTransport`
// -------------------------------------------------------------------------

pub trait ExchangeTransport: HttpTransport {
    fn post(
        &self,
        url: &str,
        headers: &[(String, String)],
        json_body: Option<&str>,
    ) -> Result<HttpResponse, AdapterError>;
}

#[derive(Clone, Debug)]
pub struct ReqwestTransport {
    venue: VenueMode,
    base_url: String,
    timeout_secs: u64,
    client: reqwest::Client,
}

impl ReqwestTransport {
    pub fn new(venue: VenueMode) -> Result<Self, AdapterError> {
        Self::with_timeout(venue, DEFAULT_HTTP_TIMEOUT_SECS)
    }

    pub fn with_timeout(venue: VenueMode, timeout_secs: u64) -> Result<Self, AdapterError> {
        let secs = timeout_secs.max(1);
        let mut builder = reqwest::Client::builder()
            .timeout(Duration::from_secs(secs))
            .connect_timeout(Duration::from_secs(secs.min(5)))
            .pool_idle_timeout(Duration::from_secs(30))
            .user_agent("SBTADesktop/4.1");
        if !use_env_proxy() {
            builder = builder.no_proxy();
        }
        let client = builder
            .build()
            .map_err(|e| AdapterError::Transport(format!("tls client init failed: {}", e.without_url())))?;
        Ok(Self {
            venue,
            base_url: base_url_for_venue(venue),
            timeout_secs: secs,
            client,
        })
    }

    pub fn with_base_url(mut self, base_url: &str) -> Self {
        self.base_url = base_url.trim_end_matches('/').to_string();
        self
    }

    pub fn venue(&self) -> VenueMode {
        self.venue
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    pub fn timeout_secs(&self) -> u64 {
        self.timeout_secs
    }

    pub async fn get_async(
        &self,
        url: &str,
        headers: &[(String, String)],
    ) -> Result<HttpResponse, AdapterError> {
        let mut req = self.client.get(url);
        for (k, v) in headers {
            req = req.header(k.as_str(), v.as_str());
        }
        let resp = req.send().await.map_err(|e| {
            let clean = scrub_bot_segments(&e.without_url().to_string());
            AdapterError::Transport(format!("http get failed: {clean}"))
        })?;
        let status = resp.status().as_u16();
        let body = resp.text().await.map_err(|e| {
            let clean = scrub_bot_segments(&e.without_url().to_string());
            AdapterError::Transport(format!("http body read failed: {clean}"))
        })?;
        Ok(HttpResponse { status, body })
    }

    pub async fn post_async(
        &self,
        url: &str,
        headers: &[(String, String)],
        json_body: Option<&str>,
    ) -> Result<HttpResponse, AdapterError> {
        let mut req = self.client.post(url);
        for (k, v) in headers {
            req = req.header(k.as_str(), v.as_str());
        }
        if let Some(b) = json_body {
            req = req
                .header("Content-Type", "application/json")
                .body(b.to_string());
        }
        let resp = req.send().await.map_err(|e| {
            let clean = scrub_bot_segments(&e.without_url().to_string());
            AdapterError::Transport(format!("http post failed: {clean}"))
        })?;
        let status = resp.status().as_u16();
        let body = resp.text().await.map_err(|e| {
            let clean = scrub_bot_segments(&e.without_url().to_string());
            AdapterError::Transport(format!("http post body read failed: {clean}"))
        })?;
        Ok(HttpResponse { status, body })
    }

    fn run_blocking_safely<F, R>(fut_factory: F) -> Result<R, AdapterError>
    where
        F: FnOnce() -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<R, AdapterError>> + Send>>
            + Send
            + 'static,
        R: Send + 'static,
    {
        if tokio::runtime::Handle::try_current().is_ok() {
            let join = std::thread::spawn(move || {
                let rt = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(|e| AdapterError::Transport(format!("helper runtime init: {e}")))?;
                rt.block_on(fut_factory())
            });
            join.join()
                .map_err(|_| AdapterError::Transport("http worker thread panicked".to_string()))?
        } else {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|e| AdapterError::Transport(format!("runtime init: {e}")))?;
            rt.block_on(fut_factory())
        }
    }
}

impl HttpTransport for ReqwestTransport {
    fn get(&self, url: &str, headers: &[(String, String)]) -> Result<HttpResponse, AdapterError> {
        let this = self.clone();
        let u = url.to_string();
        let h = headers.to_vec();
        Self::run_blocking_safely(move || Box::pin(async move { this.get_async(&u, &h).await }))
    }
}

impl ExchangeTransport for ReqwestTransport {
    fn post(
        &self,
        url: &str,
        headers: &[(String, String)],
        json_body: Option<&str>,
    ) -> Result<HttpResponse, AdapterError> {
        let this = self.clone();
        let u = url.to_string();
        let h = headers.to_vec();
        let b = json_body.map(str::to_string);
        Self::run_blocking_safely(move || {
            Box::pin(async move { this.post_async(&u, &h, b.as_deref()).await })
        })
    }
}

// -------------------------------------------------------------------------
// Common JSON HTTP Response Parsing
// -------------------------------------------------------------------------

fn decode_exchange_json(
    resp: HttpResponse,
    ctx: &str,
    secrets: &[&str],
) -> Result<Value, AdapterError> {
    if !(200..300).contains(&resp.status) {
        if let Ok(v) = serde_json::from_str::<Value>(&resp.body) {
            if let (Some(code), Some(msg)) = (
                v.get("code").and_then(Value::as_i64),
                v.get("msg").and_then(Value::as_str),
            ) {
                return Err(AdapterError::Api {
                    code,
                    msg: redact_secrets(&truncate_chars(msg, 240), secrets),
                });
            }
        }
        return Err(AdapterError::Http {
            status: resp.status,
            snippet: redact_secrets(&truncate_chars(&resp.body, 240), secrets),
        });
    }
    serde_json::from_str::<Value>(&resp.body).map_err(|e| {
        AdapterError::Parse(redact_secrets(
            &format!("{ctx}: invalid json: {e}"),
            secrets,
        ))
    })
}

fn value_as_f64_opt(v: &Value) -> Option<f64> {
    let f = match v {
        Value::Number(n) => n.as_f64()?,
        Value::String(s) => s.trim().parse::<f64>().ok()?,
        _ => return None,
    };
    if f.is_finite() {
        Some(f)
    } else {
        None
    }
}

// -------------------------------------------------------------------------
// 1. Public Market Fetcher (9 Approved Halal Spot Coins: 24h Ticker + 15m/5m Klines
//    + Taker-Buy/Trade-Count Microstructure + BookTicker Spread + 90d/30d Old History)
// -------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct BookTickerQuote {
    pub symbol: String,
    pub bid_price: f64,
    pub bid_qty: f64,
    pub ask_price: f64,
    pub ask_qty: f64,
    pub mid_price: f64,
    pub spread_bps: f64,
    pub orderbook_imbalance: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct KlineMicrostructureSummary {
    pub taker_buy_ratio: f64,
    pub trade_burst_z: f64,
    pub latest_trade_count: u64,
    pub taker_buy_base_vol: f64,
    pub taker_buy_quote_vol: f64,
}

impl Default for KlineMicrostructureSummary {
    fn default() -> Self {
        Self {
            taker_buy_ratio: 0.5,
            trade_burst_z: 0.0,
            latest_trade_count: 0,
            taker_buy_base_vol: 0.0,
            taker_buy_quote_vol: 0.0,
        }
    }
}

/// Computes live order-flow taker-buy ratio (`0.0..=1.0`) and trade-intensity burst z-score
/// (`-6.0..=6.0`) directly from Binance kline indices `5` (`volume`), `8` (`trade_count`),
/// `9` (`taker_buy_base_volume`), and `10` (`taker_buy_quote_volume`).
pub fn compute_kline_microstructure(ext_bars: &[ExtendedKlineBar]) -> KlineMicrostructureSummary {
    if ext_bars.is_empty() {
        return KlineMicrostructureSummary::default();
    }
    let recent_n = ext_bars.len().min(3);
    let recent = &ext_bars[ext_bars.len() - recent_n..];
    let mut tot_vol = 0.0_f64;
    let mut tot_quote_vol = 0.0_f64;
    let mut tot_tb_base = 0.0_f64;
    let mut tot_tb_quote = 0.0_f64;
    for b in recent {
        if b.volume.is_finite() && b.volume > 0.0 {
            tot_vol += b.volume;
            tot_tb_base += b.taker_buy_base_volume.clamp(0.0, b.volume);
        }
        if b.quote_volume.is_finite() && b.quote_volume > 0.0 {
            tot_quote_vol += b.quote_volume;
            tot_tb_quote += b.taker_buy_quote_volume.clamp(0.0, b.quote_volume);
        }
    }
    let taker_buy_ratio = if tot_quote_vol > 1e-9 && tot_tb_quote > 0.0 {
        (tot_tb_quote / tot_quote_vol).clamp(0.0, 1.0)
    } else if tot_vol > 1e-12 {
        (tot_tb_base / tot_vol).clamp(0.0, 1.0)
    } else {
        0.5
    };

    let last = &ext_bars[ext_bars.len() - 1];
    let latest_trade_count = last.trade_count;
    let use_trade_counts = ext_bars.iter().any(|b| b.trade_count > 0);
    let series_metric = |b: &ExtendedKlineBar| -> f64 {
        if use_trade_counts {
            b.trade_count as f64
        } else {
            b.volume.max(0.0)
        }
    };

    let trade_burst_z = if ext_bars.len() >= 6 {
        let hist_end = ext_bars.len() - 1;
        let hist_start = hist_end.saturating_sub(24);
        let hist = &ext_bars[hist_start..hist_end];
        let n = hist.len() as f64;
        let mean = hist.iter().map(&series_metric).sum::<f64>() / n;
        let var = hist
            .iter()
            .map(|b| {
                let d = series_metric(b) - mean;
                d * d
            })
            .sum::<f64>()
            / n;
        let std = var.sqrt();
        let cur = series_metric(last);
        if std > 1e-6 {
            ((cur - mean) / std).clamp(-6.0, 6.0)
        } else {
            0.0
        }
    } else {
        0.0
    };

    KlineMicrostructureSummary {
        taker_buy_ratio,
        trade_burst_z,
        latest_trade_count,
        taker_buy_base_vol: last.taker_buy_base_volume,
        taker_buy_quote_vol: last.taker_buy_quote_volume,
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct CoinHistoricalContext {
    pub sym: String,
    pub pair: String,
    pub fetched_ts_ms: i64,
    pub daily_1d_bars: Vec<Bar>,
    pub four_hour_4h_bars: Vec<Bar>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ApprovedCoinMarketSnapshot {
    pub sym: String,
    pub pair: String,
    pub name: String,
    pub price_usd: f64,
    pub price_micro: i64,
    pub change_24h_pct: f64,
    pub atr_14_usd: f64,
    pub protective_floor_usd: f64,
    pub target_price_usd: f64,
    pub sparkline_20: Vec<f64>,
    pub bars: Vec<Bar>,
    pub closed_bars: Vec<Bar>,
    #[serde(default)]
    pub bars_5m: Vec<Bar>,
    #[serde(default)]
    pub closed_bars_5m: Vec<Bar>,
    #[serde(default)]
    pub extended_bars_15m: Vec<ExtendedKlineBar>,
    #[serde(default)]
    pub extended_bars_5m: Vec<ExtendedKlineBar>,
    #[serde(default)]
    pub book_ticker: Option<BookTickerQuote>,
    #[serde(default)]
    pub bid_price_usd: f64,
    #[serde(default)]
    pub ask_price_usd: f64,
    #[serde(default)]
    pub spread_bps: f64,
    #[serde(default = "default_half_ratio")]
    pub taker_buy_ratio: f64,
    #[serde(default)]
    pub trade_burst_z: f64,
    #[serde(default)]
    pub latest_trade_count: u64,
    #[serde(default)]
    pub taker_buy_base_vol: f64,
    #[serde(default)]
    pub taker_buy_quote_vol: f64,
}

fn default_half_ratio() -> f64 {
    0.5
}

pub fn compute_atr_14_and_levels(price_usd: f64, bars: &[Bar]) -> (f64, f64, f64) {
    let px = price_usd.max(0.000_001);
    let atr = if bars.len() >= 2 {
        let start = bars.len().saturating_sub(15);
        let slice = &bars[start..];
        let mut sum_tr = 0.0_f64;
        let mut cnt = 0usize;
        for i in 1..slice.len() {
            let prev_c = slice[i - 1].close;
            let h = slice[i].high;
            let l = slice[i].low;
            let tr = (h - l)
                .max((h - prev_c).abs())
                .max((l - prev_c).abs())
                .max(0.0);
            if tr.is_finite() {
                sum_tr += tr;
                cnt += 1;
            }
        }
        if cnt > 0 && sum_tr > 0.0 {
            sum_tr / (cnt as f64)
        } else {
            px * 0.012
        }
    } else {
        px * 0.012
    };

    let floor_dist = (2.0 * atr).max(px * 0.008);
    let target_dist = (3.0 * atr).max(px * 0.012);
    let floor = (px - floor_dist).max(px * 0.25).max(0.000_001);
    let target = px + target_dist;
    (atr, floor, target)
}

#[allow(clippy::too_many_arguments)]
fn build_coin_market_snapshot(
    sym: &str,
    name: &str,
    ticker_val: Option<&Value>,
    ext_15m: Vec<ExtendedKlineBar>,
    ext_5m: Vec<ExtendedKlineBar>,
    book_ticker: Option<BookTickerQuote>,
    reference_now_ms: u64,
) -> Result<ApprovedCoinMarketSnapshot, AdapterError> {
    let bars: Vec<Bar> = ext_15m.iter().map(ExtendedKlineBar::to_aras_bar).collect();
    let bars_5m: Vec<Bar> = ext_5m.iter().map(ExtendedKlineBar::to_aras_bar).collect();
    let last_bar_close = bars_5m
        .last()
        .or_else(|| bars.last())
        .map(|b| b.close)
        .unwrap_or(0.0);
    let ticker_price = ticker_val
        .and_then(|v| v.get("lastPrice").or_else(|| v.get("price")))
        .and_then(value_as_f64_opt)
        .unwrap_or(0.0);
    let book_mid = book_ticker.as_ref().map(|b| b.mid_price).unwrap_or(0.0);
    let price_usd = if ticker_price > 0.0 {
        ticker_price
    } else if book_mid > 0.0 {
        book_mid
    } else if last_bar_close > 0.0 {
        last_bar_close
    } else {
        return Err(AdapterError::Parse(format!(
            "market_snapshot({sym}): missing valid price"
        )));
    };

    let change_24h_pct = ticker_val
        .and_then(|v| v.get("priceChangePercent"))
        .and_then(value_as_f64_opt)
        .unwrap_or_else(|| {
            if let (Some(first), Some(last)) = (bars.first(), bars.last()) {
                if first.open > 0.0 {
                    return ((last.close - first.open) / first.open) * 100.0;
                }
            }
            0.0
        });

    let closed_bars: Vec<Bar> = bars
        .iter()
        .filter(|b| b.close_time_ms <= reference_now_ms)
        .cloned()
        .collect();
    let closed_bars_5m: Vec<Bar> = bars_5m
        .iter()
        .filter(|b| b.close_time_ms <= reference_now_ms)
        .cloned()
        .collect();

    let mut sparkline_20: Vec<f64> = bars
        .iter()
        .rev()
        .take(20)
        .map(|b| b.close)
        .collect::<Vec<_>>();
    sparkline_20.reverse();
    if sparkline_20.is_empty() {
        sparkline_20.push(price_usd);
    }

    let (atr_14_usd, protective_floor_usd, target_price_usd) =
        compute_atr_14_and_levels(price_usd, &bars);

    let micro_src = if !ext_5m.is_empty() { &ext_5m } else { &ext_15m };
    let micro = compute_kline_microstructure(micro_src);
    let (bid_price_usd, ask_price_usd, spread_bps, blended_tb_ratio) = match &book_ticker {
        Some(bt) => {
            // Blend 85% executed taker-buy volume share with 15% top-of-book depth imbalance.
            let ob_ratio = (0.5 + 0.5 * bt.orderbook_imbalance).clamp(0.0, 1.0);
            let blended = (0.85 * micro.taker_buy_ratio + 0.15 * ob_ratio).clamp(0.0, 1.0);
            (bt.bid_price, bt.ask_price, bt.spread_bps, blended)
        }
        None => (price_usd, price_usd, 0.0, micro.taker_buy_ratio),
    };

    Ok(ApprovedCoinMarketSnapshot {
        sym: sym.to_string(),
        pair: format!("{sym}USDT"),
        name: name.to_string(),
        price_usd,
        price_micro: (price_usd * 1_000_000.0).round() as i64,
        change_24h_pct,
        atr_14_usd,
        protective_floor_usd,
        target_price_usd,
        sparkline_20,
        bars,
        closed_bars,
        bars_5m,
        closed_bars_5m,
        extended_bars_15m: ext_15m,
        extended_bars_5m: ext_5m,
        book_ticker,
        bid_price_usd,
        ask_price_usd,
        spread_bps,
        taker_buy_ratio: blended_tb_ratio,
        trade_burst_z: micro.trade_burst_z,
        latest_trade_count: micro.latest_trade_count,
        taker_buy_base_vol: micro.taker_buy_base_vol,
        taker_buy_quote_vol: micro.taker_buy_quote_vol,
    })
}

/// Synchronous mock-testable market fetcher for the 9 approved Halal Spot symbols.
pub fn fetch_approved_market_snapshots_with_transport<T: HttpTransport>(
    transport: &T,
    base_url: &str,
    fallback_public_base_url: Option<&str>,
    kline_limit: u32,
    reference_now_ms: u64,
) -> Result<Vec<ApprovedCoinMarketSnapshot>, AdapterError> {
    let lim = kline_limit.clamp(20, 500);
    let lim_5m = if lim >= 100 { 288 } else { 120 };
    let base = base_url.trim_end_matches('/');
    let mut out = Vec::with_capacity(APPROVED_HALAL_SYMBOLS.len());
    let mut last_err: Option<AdapterError> = None;

    for (sym, name) in APPROVED_HALAL_SYMBOLS {
        let pair = format!("{sym}USDT");
        let mut bases = vec![base];
        if let Some(fb) = fallback_public_base_url.map(|s| s.trim_end_matches('/')) {
            if fb != base {
                bases.push(fb);
            }
        }

        let mut snap_opt: Option<ApprovedCoinMarketSnapshot> = None;
        for candidate_base in bases {
            let t_url = format!("{candidate_base}/api/v3/ticker/24hr?symbol={pair}");
            let k_url = format!("{candidate_base}/api/v3/klines?symbol={pair}&interval=15m&limit={lim}");
            let k5_url = format!("{candidate_base}/api/v3/klines?symbol={pair}&interval=5m&limit={lim_5m}");
            let bt_url = format!("{candidate_base}/api/v3/ticker/bookTicker?symbol={pair}");

            let ticker_val = transport
                .get(&t_url, &[])
                .and_then(|r| decode_exchange_json(r, "ticker_24hr", &[]))
                .ok();
            let bars_res = transport
                .get(&k_url, &[])
                .and_then(|r| decode_exchange_json(r, "klines_15m", &[]))
                .and_then(|v| parse_extended_klines(&v));

            match bars_res {
                Ok(ext_15m) if !ext_15m.is_empty() || ticker_val.is_some() => {
                    let ext_5m = transport
                        .get(&k5_url, &[])
                        .and_then(|r| decode_exchange_json(r, "klines_5m", &[]))
                        .and_then(|v| parse_extended_klines(&v))
                        .unwrap_or_default();
                    let book_ticker = transport
                        .get(&bt_url, &[])
                        .and_then(|r| decode_exchange_json(r, "book_ticker", &[]))
                        .and_then(|v| parse_book_ticker_value(&v, &pair))
                        .ok();
                    match build_coin_market_snapshot(
                        sym,
                        name,
                        ticker_val.as_ref(),
                        ext_15m,
                        ext_5m,
                        book_ticker,
                        reference_now_ms,
                    ) {
                        Ok(s) => {
                            snap_opt = Some(s);
                            break;
                        }
                        Err(e) => last_err = Some(e),
                    }
                }
                Ok(_) => {
                    last_err = Some(AdapterError::Parse(format!("empty klines for {pair}")));
                }
                Err(e) => {
                    if let Some(ref tv) = ticker_val {
                        if let Ok(s) = build_coin_market_snapshot(
                            sym,
                            name,
                            Some(tv),
                            Vec::new(),
                            Vec::new(),
                            None,
                            reference_now_ms,
                        ) {
                            snap_opt = Some(s);
                            break;
                        }
                    }
                    last_err = Some(e);
                }
            }
        }

        if let Some(s) = snap_opt {
            out.push(s);
        }
    }

    if out.is_empty() {
        return Err(last_err.unwrap_or_else(|| {
            AdapterError::Transport("unable to fetch market data for approved Halal coins".to_string())
        }));
    }
    Ok(out)
}

/// Official Binance global CDN read-only market-data endpoint (immune to regional HTTP 451 blocks
/// on `api.binance.com` and missing/illiquid sandbox pairs on `testnet.binance.vision`).
pub const PUBLIC_MARKET_DATA_FALLBACK_URL: &str = "https://data-api.binance.vision";

fn has_pinned_loopback_override(venue: VenueMode) -> bool {
    match venue {
        VenueMode::Testnet => loopback_override("SBTA_BINANCE_TESTNET_BASE").is_some(),
        VenueMode::Live => loopback_override("SBTA_BINANCE_MAINNET_BASE").is_some(),
    }
}

/// Ordered public read-only market-data transports for tickers, klines (`1d`/`4h`/`15m`/`5m`),
/// and `bookTicker`. Strictly respects loopback overrides during unit/integration tests; in real
/// desktop runtime, prefers liquid real-market Spot feeds (`api.binance.com` -> `data-api.binance.vision`)
/// so Windows/macOS/Linux installs work globally on first launch without HTTP 451 or sandbox gaps.
fn build_public_market_data_transports(
    venue: VenueMode,
    timeout_secs: u64,
) -> Result<Vec<ReqwestTransport>, AdapterError> {
    if has_pinned_loopback_override(venue) {
        return Ok(vec![ReqwestTransport::with_timeout(venue, timeout_secs)?]);
    }
    let mut transports = Vec::with_capacity(3);
    let live_tr = ReqwestTransport::with_timeout(VenueMode::Live, timeout_secs)?;
    let cdn_tr = live_tr
        .clone()
        .with_base_url(PUBLIC_MARKET_DATA_FALLBACK_URL);
    transports.push(live_tr);
    transports.push(cdn_tr);
    if venue == VenueMode::Testnet {
        if let Ok(test_tr) = ReqwestTransport::with_timeout(VenueMode::Testnet, timeout_secs) {
            transports.push(test_tr);
        }
    }
    Ok(transports)
}

async fn fetch_one_coin_async(
    transports: Vec<ReqwestTransport>,
    sym: &'static str,
    name: &'static str,
    lim_15m: u32,
    lim_5m: u32,
    reference_now_ms: u64,
) -> Result<ApprovedCoinMarketSnapshot, AdapterError> {
    let pair = format!("{sym}USDT");
    let mut last_err = AdapterError::Transport(format!("no venue returned {pair}"));
    for tr in transports {
        let base = tr.base_url();
        let t_url = format!("{base}/api/v3/ticker/24hr?symbol={pair}");
        let k_url = format!("{base}/api/v3/klines?symbol={pair}&interval=15m&limit={lim_15m}");
        let k5_url = format!("{base}/api/v3/klines?symbol={pair}&interval=5m&limit={lim_5m}");
        let bt_url = format!("{base}/api/v3/ticker/bookTicker?symbol={pair}");
        let (t_res, k_res, k5_res, bt_res) = tokio::join!(
            tr.get_async(&t_url, &[]),
            tr.get_async(&k_url, &[]),
            tr.get_async(&k5_url, &[]),
            tr.get_async(&bt_url, &[])
        );

        let ticker_val = t_res
            .and_then(|r| decode_exchange_json(r, "ticker_24hr", &[]))
            .ok();
        let bars_res = k_res
            .and_then(|r| decode_exchange_json(r, "klines_15m", &[]))
            .and_then(|v| parse_extended_klines(&v));
        let ext_5m = k5_res
            .and_then(|r| decode_exchange_json(r, "klines_5m", &[]))
            .and_then(|v| parse_extended_klines(&v))
            .unwrap_or_default();
        let book_ticker = bt_res
            .and_then(|r| decode_exchange_json(r, "book_ticker", &[]))
            .and_then(|v| parse_book_ticker_value(&v, &pair))
            .ok();

        match bars_res {
            Ok(ext_15m) if !ext_15m.is_empty() || ticker_val.is_some() => {
                match build_coin_market_snapshot(
                    sym,
                    name,
                    ticker_val.as_ref(),
                    ext_15m,
                    ext_5m,
                    book_ticker,
                    reference_now_ms,
                ) {
                    Ok(s) => return Ok(s),
                    Err(e) => last_err = e,
                }
            }
            Ok(_) => last_err = AdapterError::Parse(format!("empty klines for {pair}")),
            Err(e) => {
                if let Some(ref tv) = ticker_val {
                    if let Ok(s) = build_coin_market_snapshot(
                        sym,
                        name,
                        Some(tv),
                        Vec::new(),
                        ext_5m,
                        book_ticker,
                        reference_now_ms,
                    ) {
                        return Ok(s);
                    }
                }
                last_err = e;
            }
        }
    }
    Err(last_err)
}

/// Fetches live 24h tickers, `15m` klines, `5m` klines (`120` on 20s poll, `288` on calibration),
/// taker-buy/trade-count microstructure, and `/api/v3/ticker/bookTicker` bid/ask spreads
/// concurrently across all 9 approved Halal Spot pairs.
pub async fn fetch_approved_market_snapshots(
    venue: VenueMode,
    kline_limit: u32,
) -> Result<Vec<ApprovedCoinMarketSnapshot>, AdapterError> {
    let lim_15m = kline_limit.clamp(20, 500);
    let lim_5m = if lim_15m >= 100 { 288 } else { 120 };
    fetch_approved_market_snapshots_full(venue, lim_15m, lim_5m).await
}

pub async fn fetch_approved_market_snapshots_full(
    venue: VenueMode,
    kline_15m_limit: u32,
    kline_5m_limit: u32,
) -> Result<Vec<ApprovedCoinMarketSnapshot>, AdapterError> {
    let lim_15m = kline_15m_limit.clamp(20, 500);
    let lim_5m = kline_5m_limit.clamp(20, 500);
    let transports = build_public_market_data_transports(venue, DEFAULT_HTTP_TIMEOUT_SECS)?;

    let ref_now_ms = now_epoch_ms();
    let mut handles = Vec::with_capacity(APPROVED_HALAL_SYMBOLS.len());
    for (sym, name) in APPROVED_HALAL_SYMBOLS {
        let trs = transports.clone();
        handles.push(tokio::spawn(async move {
            fetch_one_coin_async(trs, sym, name, lim_15m, lim_5m, ref_now_ms).await
        }));
    }

    let mut out = Vec::with_capacity(APPROVED_HALAL_SYMBOLS.len());
    let mut last_err: Option<AdapterError> = None;
    for h in handles {
        match h.await {
            Ok(Ok(snap)) => out.push(snap),
            Ok(Err(e)) => last_err = Some(e),
            Err(_) => {
                last_err = Some(AdapterError::Transport(
                    "market fetch task cancelled".to_string(),
                ))
            }
        }
    }

    if out.is_empty() {
        return Err(last_err.unwrap_or_else(|| {
            AdapterError::Transport("failed to fetch approved Halal market snapshots".to_string())
        }));
    }
    Ok(out)
}

/// Synchronous mock-testable Old History fetcher (`90` daily `1d` bars + `180` `4h` bars = 30-90 days)
/// across all 9 approved Halal Spot pairs.
pub fn fetch_approved_historical_context_with_transport<T: HttpTransport>(
    transport: &T,
    base_url: &str,
    daily_limit: u32,
    four_hour_limit: u32,
    fetched_ts_ms: i64,
) -> Result<BTreeMap<String, CoinHistoricalContext>, AdapterError> {
    let d_lim = daily_limit.clamp(10, 365);
    let h_lim = four_hour_limit.clamp(10, 500);
    let base = base_url.trim_end_matches('/');
    let mut out = BTreeMap::new();
    let mut last_err: Option<AdapterError> = None;

    for (sym, _) in APPROVED_HALAL_SYMBOLS {
        let pair = format!("{sym}USDT");
        let d_url = format!("{base}/api/v3/klines?symbol={pair}&interval=1d&limit={d_lim}");
        let h_url = format!("{base}/api/v3/klines?symbol={pair}&interval=4h&limit={h_lim}");
        let daily_res = transport
            .get(&d_url, &[])
            .and_then(|r| decode_exchange_json(r, "klines_1d", &[]))
            .and_then(|v| parse_klines(&v));
        let h4_res = transport
            .get(&h_url, &[])
            .and_then(|r| decode_exchange_json(r, "klines_4h", &[]))
            .and_then(|v| parse_klines(&v));

        match (daily_res, h4_res) {
            (Ok(d_bars), Ok(h_bars)) if !d_bars.is_empty() || !h_bars.is_empty() => {
                out.insert(
                    sym.to_string(),
                    CoinHistoricalContext {
                        sym: sym.to_string(),
                        pair,
                        fetched_ts_ms,
                        daily_1d_bars: d_bars,
                        four_hour_4h_bars: h_bars,
                    },
                );
            }
            (Ok(d_bars), Err(_)) if !d_bars.is_empty() => {
                out.insert(
                    sym.to_string(),
                    CoinHistoricalContext {
                        sym: sym.to_string(),
                        pair,
                        fetched_ts_ms,
                        daily_1d_bars: d_bars,
                        four_hour_4h_bars: Vec::new(),
                    },
                );
            }
            (Err(_), Ok(h_bars)) if !h_bars.is_empty() => {
                out.insert(
                    sym.to_string(),
                    CoinHistoricalContext {
                        sym: sym.to_string(),
                        pair,
                        fetched_ts_ms,
                        daily_1d_bars: Vec::new(),
                        four_hour_4h_bars: h_bars,
                    },
                );
            }
            (Err(e), _) | (_, Err(e)) => last_err = Some(e),
            _ => {}
        }
    }

    if out.is_empty() {
        return Err(last_err.unwrap_or_else(|| {
            AdapterError::Transport("unable to fetch 90d/30d historical context".to_string())
        }));
    }
    Ok(out)
}

async fn fetch_one_coin_history_async(
    transports: Vec<ReqwestTransport>,
    sym: &'static str,
    d_lim: u32,
    h_lim: u32,
    fetched_ts_ms: i64,
) -> Result<CoinHistoricalContext, AdapterError> {
    let pair = format!("{sym}USDT");
    let mut best_daily: Vec<Bar> = Vec::new();
    let mut best_4h: Vec<Bar> = Vec::new();
    let mut last_err = AdapterError::Transport(format!("no historical klines for {pair}"));

    for tr in transports {
        let base = tr.base_url();
        let d_url = format!("{base}/api/v3/klines?symbol={pair}&interval=1d&limit={d_lim}");
        let h_url = format!("{base}/api/v3/klines?symbol={pair}&interval=4h&limit={h_lim}");
        let (d_res, h_res) = tokio::join!(tr.get_async(&d_url, &[]), tr.get_async(&h_url, &[]));
        match d_res
            .and_then(|r| decode_exchange_json(r, "klines_1d", &[]))
            .and_then(|v| parse_klines(&v))
        {
            Ok(bars) if bars.len() > best_daily.len() => best_daily = bars,
            Err(e) => last_err = e,
            _ => {}
        }
        match h_res
            .and_then(|r| decode_exchange_json(r, "klines_4h", &[]))
            .and_then(|v| parse_klines(&v))
        {
            Ok(bars) if bars.len() > best_4h.len() => best_4h = bars,
            Err(e) => last_err = e,
            _ => {}
        }
        if best_daily.len() >= 60 && best_4h.len() >= 120 {
            break;
        }
    }

    if best_daily.is_empty() && best_4h.is_empty() {
        return Err(last_err);
    }

    Ok(CoinHistoricalContext {
        sym: sym.to_string(),
        pair,
        fetched_ts_ms,
        daily_1d_bars: best_daily,
        four_hour_4h_bars: best_4h,
    })
}

/// Fetches `90` daily `1d` bars (90 days) + `180` `4h` bars (30 days) concurrently across all 9
/// approved Halal Spot pairs for the 10-minute `Old History Check`.
pub async fn fetch_approved_historical_context(
    venue: VenueMode,
) -> Result<BTreeMap<String, CoinHistoricalContext>, AdapterError> {
    let transports = build_public_market_data_transports(venue, DEFAULT_HTTP_TIMEOUT_SECS)?;

    let fetched_ts_ms = now_epoch_ms() as i64;
    let mut handles = Vec::with_capacity(APPROVED_HALAL_SYMBOLS.len());
    for (sym, _) in APPROVED_HALAL_SYMBOLS {
        let trs = transports.clone();
        handles.push(tokio::spawn(async move {
            fetch_one_coin_history_async(trs, sym, 90, 180, fetched_ts_ms).await
        }));
    }

    let mut out = BTreeMap::new();
    let mut last_err: Option<AdapterError> = None;
    for h in handles {
        match h.await {
            Ok(Ok(ctx)) => {
                out.insert(ctx.sym.clone(), ctx);
            }
            Ok(Err(e)) => last_err = Some(e),
            Err(_) => {
                last_err = Some(AdapterError::Transport(
                    "historical context task cancelled".to_string(),
                ))
            }
        }
    }

    if out.is_empty() {
        return Err(last_err.unwrap_or_else(|| {
            AdapterError::Transport("failed to fetch 90d/30d historical context".to_string())
        }));
    }
    Ok(out)
}

// -------------------------------------------------------------------------
// 2. Authenticated Binance Spot Account, Permission Check & Trade Sync
// -------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SpotAssetBalance {
    pub asset: String,
    pub free: f64,
    pub locked: f64,
    pub total: f64,
    pub total_micro: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VerifiedSpotAccount {
    pub venue: VenueMode,
    pub account_type: String,
    pub can_trade: bool,
    pub spot_only: bool,
    pub withdrawals_disabled: bool,
    pub ip_restricted: Option<bool>,
    pub server_time_ms: u64,
    pub clock_offset_ms: i64,
    pub usdt_free: f64,
    pub usdt_locked: f64,
    pub usdt_total_micro: i64,
    pub balances: Vec<SpotAssetBalance>,
}

fn validate_binance_key_inputs(api_key: &str, api_secret: &str) -> Result<(String, String), AdapterError> {
    let clean_key = api_key.trim().to_string();
    let clean_sec = api_secret.trim().to_string();
    if clean_key.len() < 8 || clean_sec.len() < 8 {
        return Err(AdapterError::Config(
            "Both Binance API Key and API Secret are required.".to_string(),
        ));
    }
    let up = clean_key.to_ascii_uppercase();
    if up.contains("WITHDRAW_ENABLED") {
        return Err(AdapterError::Config(
            "API key rejected: withdrawals are enabled on this key. Disable withdrawals in Binance API Management.".to_string(),
        ));
    }
    if up.contains("MARGIN_ENABLED") || up.contains("FUTURES_ENABLED") {
        return Err(AdapterError::Config(
            "API key rejected: Margin or Futures permissions enabled. SBTA allows 1x Halal Spot only.".to_string(),
        ));
    }
    Ok((clean_key, clean_sec))
}

fn sync_server_clock_with_transport<T: HttpTransport>(
    transport: &T,
    base: &str,
    local_now_ms: u64,
) -> (u64, i64) {
    let url = format!("{base}/api/v3/time");
    if let Ok(resp) = transport.get(&url, &[]) {
        if (200..300).contains(&resp.status) {
            if let Ok(v) = serde_json::from_str::<Value>(&resp.body) {
                if let Some(st) = v.get("serverTime").and_then(Value::as_u64) {
                    let skew = (st as i64) - (local_now_ms as i64);
                    return (st, skew);
                }
            }
        }
    }
    (local_now_ms, 0)
}

async fn sync_server_clock_async(
    transport: &ReqwestTransport,
    local_now_ms: u64,
) -> (u64, i64) {
    let url = format!("{}/api/v3/time", transport.base_url());
    if let Ok(resp) = transport.get_async(&url, &[]).await {
        if (200..300).contains(&resp.status) {
            if let Ok(v) = serde_json::from_str::<Value>(&resp.body) {
                if let Some(st) = v.get("serverTime").and_then(Value::as_u64) {
                    let skew = (st as i64) - (local_now_ms as i64);
                    return (st, skew);
                }
            }
        }
    }
    (local_now_ms, 0)
}

fn evaluate_and_build_verified_account(
    venue: VenueMode,
    acc_val: &Value,
    sapi_restrictions: Option<&Value>,
    server_time_ms: u64,
    clock_offset_ms: i64,
) -> Result<VerifiedSpotAccount, AdapterError> {
    let account_type = acc_val
        .get("accountType")
        .and_then(Value::as_str)
        .unwrap_or("SPOT")
        .to_string();
    if !account_type.eq_ignore_ascii_case("SPOT") {
        return Err(AdapterError::Config(format!(
            "Account type '{account_type}' rejected: SBTA supports 1x Spot accounts only."
        )));
    }
    let can_trade = acc_val
        .get("canTrade")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let acc_can_withdraw = acc_val
        .get("canWithdraw")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let acc_has_margin_or_derivs = acc_val
        .get("permissions")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter().any(|p| {
                let s = p.as_str().unwrap_or("").to_ascii_uppercase();
                s.contains("MARGIN")
                    || s.contains("FUTURES")
                    || s.contains("LEVERAGED")
                    || s.contains("OPTIONS")
            })
        })
        .unwrap_or(false);
    let acc_has_withdraw_perm = acc_val
        .get("permissions")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter().any(|p| {
                p.as_str()
                    .unwrap_or("")
                    .to_ascii_uppercase()
                    .contains("WITHDRAW")
            })
        })
        .unwrap_or(false);

    let mut ip_restricted: Option<bool> = None;
    match venue {
        VenueMode::Live => {
            if let Some(rest) = sapi_restrictions {
                let enable_withdrawals = rest
                    .get("enableWithdrawals")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                if enable_withdrawals {
                    return Err(AdapterError::Config(
                        "Live API key rejected: withdrawals are enabled on this key. Uncheck 'Enable Withdrawals' in Binance API Management.".to_string(),
                    ));
                }
                let has_non_spot = rest
                    .get("enableMargin")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
                    || rest
                        .get("enableFutures")
                        .and_then(Value::as_bool)
                        .unwrap_or(false)
                    || rest
                        .get("enableVanillaOptions")
                        .and_then(Value::as_bool)
                        .unwrap_or(false)
                    || rest
                        .get("enablePortfolioMarginTrading")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                if has_non_spot {
                    return Err(AdapterError::Config(
                        "Live API key rejected: Margin or Futures permissions are enabled. SBTA allows 1x Halal Spot only.".to_string(),
                    ));
                }
                ip_restricted = rest.get("ipRestrict").and_then(Value::as_bool);
            } else {
                // Fallback when `/sapi/v1/account/apiRestrictions` is not served (e.g. unit-test mock).
                let enable_wd_field = acc_val
                    .get("enableWithdrawals")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if acc_can_withdraw || acc_has_withdraw_perm || enable_wd_field {
                    return Err(AdapterError::Config(
                        "Live API key rejected: withdrawal permission detected. Disable withdrawals in Binance API Management.".to_string(),
                    ));
                }
                if acc_has_margin_or_derivs {
                    return Err(AdapterError::Config(
                        "Live API key rejected: Margin or Futures permissions detected. SBTA allows 1x Halal Spot only.".to_string(),
                    ));
                }
            }
        }
        VenueMode::Testnet => {
            if acc_has_margin_or_derivs {
                return Err(AdapterError::Config(
                    "Testnet API key rejected: Margin or Futures permissions detected. SBTA allows 1x Halal Spot only.".to_string(),
                ));
            }
        }
    }

    let raw_balances = acc_val
        .get("balances")
        .and_then(Value::as_array)
        .ok_or_else(|| AdapterError::Parse("account: missing balances array".to_string()))?;

    let mut usdt_free = 0.0_f64;
    let mut usdt_locked = 0.0_f64;
    let mut balances: Vec<SpotAssetBalance> = Vec::new();

    for b in raw_balances {
        let asset = b
            .get("asset")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_ascii_uppercase();
        if asset.is_empty() || !asset.chars().all(|c| c.is_ascii_alphanumeric()) {
            continue;
        }
        let free = b.get("free").and_then(value_as_f64_opt).unwrap_or(0.0).max(0.0);
        let locked = b.get("locked").and_then(value_as_f64_opt).unwrap_or(0.0).max(0.0);
        let total = free + locked;
        if asset == "USDT" {
            usdt_free = free;
            usdt_locked = locked;
        }
        if total > 0.0 {
            balances.push(SpotAssetBalance {
                asset,
                free,
                locked,
                total,
                total_micro: (total * 1_000_000.0).round() as i64,
            });
        }
    }
    balances.sort_by(|a, b| a.asset.cmp(&b.asset));

    let usdt_total_micro = ((usdt_free + usdt_locked) * 1_000_000.0).round() as i64;

    Ok(VerifiedSpotAccount {
        venue,
        account_type,
        can_trade,
        spot_only: true,
        withdrawals_disabled: true,
        ip_restricted,
        server_time_ms,
        clock_offset_ms,
        usdt_free,
        usdt_locked,
        usdt_total_micro,
        balances,
    })
}

/// Synchronous mock-testable account & permission verifier.
pub fn verify_and_fetch_account_with_transport<T: HttpTransport>(
    transport: &T,
    base_url: &str,
    venue: VenueMode,
    api_key: &str,
    api_secret: &str,
) -> Result<VerifiedSpotAccount, AdapterError> {
    let (clean_key, clean_sec) = validate_binance_key_inputs(api_key, api_secret)?;
    let secrets = [clean_key.as_str(), clean_sec.as_str()];
    let base = base_url.trim_end_matches('/');
    let local_ms = now_epoch_ms();
    let (mut server_ms, mut skew) = sync_server_clock_with_transport(transport, base, local_ms);

    let headers = vec![("X-MBX-APIKEY".to_string(), clean_key.clone())];

    // Fetch `/api/v3/account` (with one `-1021` clock-resync retry).
    let acc_val = {
        let mut attempt = 0u8;
        loop {
            let ts = apply_clock_offset(now_epoch_ms(), skew);
            let qs = format!("recvWindow=20000&timestamp={ts}");
            let sig = hmac_sha256_hex(&clean_sec, &qs)?;
            let url = format!("{base}/api/v3/account?{qs}&signature={sig}");
            let resp = transport
                .get(&url, &headers)
                .map_err(|e| redact_adapter_error(e, &secrets))?;
            match decode_exchange_json(resp, "account", &secrets) {
                Ok(v) => break v,
                Err(AdapterError::Api { code: -1021, .. }) if attempt == 0 => {
                    attempt += 1;
                    let (st2, sk2) = sync_server_clock_with_transport(transport, base, now_epoch_ms());
                    server_ms = st2;
                    skew = sk2;
                }
                Err(e) => return Err(redact_adapter_error(e, &secrets)),
            }
        }
    };

    // On Live venue, query authoritative per-key `/sapi/v1/account/apiRestrictions`.
    let sapi_val = if venue == VenueMode::Live {
        let ts = apply_clock_offset(now_epoch_ms(), skew);
        let qs = format!("recvWindow=20000&timestamp={ts}");
        let sig = hmac_sha256_hex(&clean_sec, &qs)?;
        let url = format!("{base}/sapi/v1/account/apiRestrictions?{qs}&signature={sig}");
        match transport.get(&url, &headers) {
            Ok(resp) if (200..300).contains(&resp.status) => {
                Some(decode_exchange_json(resp, "api_restrictions", &secrets)?)
            }
            Ok(resp) if resp.status == 404 => None,
            Ok(resp) => return Err(decode_exchange_json(resp, "api_restrictions", &secrets).err().unwrap_or_else(|| {
                AdapterError::Config("Failed to verify Live API key restrictions.".to_string())
            })),
            Err(e) => return Err(redact_adapter_error(e, &secrets)),
        }
    } else {
        None
    };

    evaluate_and_build_verified_account(venue, &acc_val, sapi_val.as_ref(), server_ms, skew)
}

/// Verifies Binance Spot API credentials live over Rustls TLS, enforcing 1x Spot-only scope
/// and rejecting withdrawal-enabled Live keys before returning Spot account balances.
pub async fn verify_and_fetch_account(
    venue: VenueMode,
    api_key: &str,
    api_secret: &str,
) -> Result<VerifiedSpotAccount, AdapterError> {
    let (clean_key, clean_sec) = validate_binance_key_inputs(api_key, api_secret)?;
    let secrets = [clean_key.as_str(), clean_sec.as_str()];
    let transport = ReqwestTransport::new(venue)?;
    let base = transport.base_url().to_string();
    let (mut server_ms, mut skew) = sync_server_clock_async(&transport, now_epoch_ms()).await;
    let headers = vec![("X-MBX-APIKEY".to_string(), clean_key.clone())];

    let acc_val = {
        let mut attempt = 0u8;
        loop {
            let ts = apply_clock_offset(now_epoch_ms(), skew);
            let qs = format!("recvWindow=20000&timestamp={ts}");
            let sig = hmac_sha256_hex(&clean_sec, &qs)?;
            let url = format!("{base}/api/v3/account?{qs}&signature={sig}");
            let resp = transport
                .get_async(&url, &headers)
                .await
                .map_err(|e| redact_adapter_error(e, &secrets))?;
            match decode_exchange_json(resp, "account", &secrets) {
                Ok(v) => break v,
                Err(AdapterError::Api { code: -1021, .. }) if attempt == 0 => {
                    attempt += 1;
                    let (st2, sk2) = sync_server_clock_async(&transport, now_epoch_ms()).await;
                    server_ms = st2;
                    skew = sk2;
                }
                Err(e) => return Err(redact_adapter_error(e, &secrets)),
            }
        }
    };

    let sapi_val = if venue == VenueMode::Live {
        let ts = apply_clock_offset(now_epoch_ms(), skew);
        let qs = format!("recvWindow=20000&timestamp={ts}");
        let sig = hmac_sha256_hex(&clean_sec, &qs)?;
        let url = format!("{base}/sapi/v1/account/apiRestrictions?{qs}&signature={sig}");
        let resp = transport
            .get_async(&url, &headers)
            .await
            .map_err(|e| redact_adapter_error(e, &secrets))?;
        if resp.status == 404 && loopback_override("SBTA_BINANCE_MAINNET_BASE").is_some() {
            None
        } else {
            Some(decode_exchange_json(resp, "api_restrictions", &secrets)?)
        }
    } else {
        None
    };

    evaluate_and_build_verified_account(venue, &acc_val, sapi_val.as_ref(), server_ms, skew)
}

fn resolve_auto_detected_venue(
    live_res: Result<VerifiedSpotAccount, AdapterError>,
    testnet_res: Result<VerifiedSpotAccount, AdapterError>,
) -> Result<VerifiedSpotAccount, AdapterError> {
    match (live_res, testnet_res) {
        (Ok(live_acc), _) => Ok(live_acc),
        // Fail closed immediately when Live authenticated the key and rejected its permissions
        // (e.g. withdrawals or Margin/Futures enabled) — never mask or downgrade to Testnet.
        (Err(AdapterError::Config(policy_msg)), _) => Err(AdapterError::Config(policy_msg)),
        (Err(_live_err), Ok(testnet_acc)) => Ok(testnet_acc),
        (_, Err(AdapterError::Config(policy_msg))) => Err(AdapterError::Config(policy_msg)),
        (Err(live_err), Err(testnet_err)) => match (&live_err, &testnet_err) {
            (AdapterError::Api { code: -1022 | -1021 | -2014, .. }, _) => Err(live_err),
            (_, AdapterError::Api { code: -1022 | -1021 | -2014, .. }) => Err(testnet_err),
            (AdapterError::Api { .. }, _) => Err(live_err),
            (_, AdapterError::Api { .. }) => Err(testnet_err),
            _ => Err(live_err),
        },
    }
}

/// Synchronous mock-testable unified exchange key verifier that probes both Binance Live
/// and Binance Spot Testnet automatically without requiring any user venue selection.
pub fn auto_detect_and_verify_account_with_transports<TL: HttpTransport, TT: HttpTransport>(
    live_transport: &TL,
    live_base_url: &str,
    testnet_transport: &TT,
    testnet_base_url: &str,
    api_key: &str,
    api_secret: &str,
) -> Result<VerifiedSpotAccount, AdapterError> {
    let (clean_key, clean_sec) = validate_binance_key_inputs(api_key, api_secret)?;
    let live_res = verify_and_fetch_account_with_transport(
        live_transport,
        live_base_url,
        VenueMode::Live,
        &clean_key,
        &clean_sec,
    );
    if matches!(live_res, Ok(_) | Err(AdapterError::Config(_))) {
        return live_res;
    }
    let testnet_res = verify_and_fetch_account_with_transport(
        testnet_transport,
        testnet_base_url,
        VenueMode::Testnet,
        &clean_key,
        &clean_sec,
    );
    resolve_auto_detected_venue(live_res, testnet_res)
}

/// Automatically probes Binance Official Live (`https://api.binance.com`) and Binance Spot
/// Testnet (`https://testnet.binance.vision`) concurrently for `{ api_key, api_secret }`,
/// enforcing 1x Halal Spot-only and withdrawal-disabled rules before returning the detected venue.
pub async fn auto_detect_and_verify_account(
    api_key: &str,
    api_secret: &str,
) -> Result<VerifiedSpotAccount, AdapterError> {
    let (clean_key, clean_sec) = validate_binance_key_inputs(api_key, api_secret)?;
    let (live_res, testnet_res) = tokio::join!(
        verify_and_fetch_account(VenueMode::Live, &clean_key, &clean_sec),
        verify_and_fetch_account(VenueMode::Testnet, &clean_key, &clean_sec)
    );
    resolve_auto_detected_venue(live_res, testnet_res)
}

/// Probes public `/api/v3/time` on `venue` (with public Live + global `data-api.binance.vision`
/// fallback when no loopback test override is set) and returns `(server_time_ms, clock_offset_ms)`.
pub async fn probe_public_server_clock(venue: VenueMode) -> Result<(u64, i64), AdapterError> {
    let primary = ReqwestTransport::with_timeout(venue, 5)?;
    let mut candidates = vec![primary];
    if !has_pinned_loopback_override(venue) {
        if let Ok(fallbacks) = build_public_market_data_transports(venue, 5) {
            for fb in fallbacks {
                if !candidates.iter().any(|c| c.base_url() == fb.base_url()) {
                    candidates.push(fb);
                }
            }
        }
    }
    for tr in candidates {
        let local_ms = now_epoch_ms();
        let url = format!("{}/api/v3/time", tr.base_url());
        if let Ok(resp) = tr.get_async(&url, &[]).await {
            if (200..300).contains(&resp.status) {
                if let Ok(v) = serde_json::from_str::<Value>(&resp.body) {
                    if let Some(st) = v.get("serverTime").and_then(Value::as_u64) {
                        return Ok((st, (st as i64) - (local_ms as i64)));
                    }
                }
            }
        }
    }
    Err(AdapterError::Transport(
        "Unable to verify exchange server clock right now.".to_string(),
    ))
}

fn parse_my_trades_array(
    val: &Value,
    default_symbol: &str,
) -> Result<Vec<ExchangeTradeFill>, AdapterError> {
    let arr = val
        .as_array()
        .ok_or_else(|| AdapterError::Parse("myTrades: expected JSON array".to_string()))?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let id = item
            .get("id")
            .and_then(|x| x.as_u64().or_else(|| x.as_str()?.parse::<u64>().ok()))
            .ok_or_else(|| AdapterError::Parse("myTrades: missing trade id".to_string()))?;
        let order_id = item
            .get("orderId")
            .and_then(|v| v.as_u64().or_else(|| v.as_str().and_then(|s| s.parse().ok())));
        let sym = item
            .get("symbol")
            .and_then(Value::as_str)
            .unwrap_or(default_symbol)
            .to_ascii_uppercase();
        let ts_ms = item
            .get("time")
            .and_then(|x| x.as_u64().or_else(|| x.as_str()?.parse::<u64>().ok()))
            .unwrap_or(0);
        let is_buyer = item
            .get("isBuyer")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let qty = item.get("qty").and_then(value_as_f64_opt).unwrap_or(0.0);
        let price = item.get("price").and_then(value_as_f64_opt).unwrap_or(0.0);
        let quote_qty = item
            .get("quoteQty")
            .and_then(value_as_f64_opt)
            .unwrap_or_else(|| qty * price);
        let commission = item
            .get("commission")
            .and_then(value_as_f64_opt)
            .unwrap_or(0.0);
        let commission_asset = item
            .get("commissionAsset")
            .and_then(Value::as_str)
            .unwrap_or("USDT")
            .to_string();

        out.push(ExchangeTradeFill {
            id,
            order_id,
            symbol: sym,
            ts_ms,
            is_buyer,
            qty_micro: (qty.max(0.0) * 1_000_000.0).round() as i64,
            price_micro: (price.max(0.0) * 1_000_000.0).round() as i64,
            quote_qty_micro: (quote_qty.max(0.0) * 1_000_000.0).round() as i64,
            commission_micro: (commission.max(0.0) * 1_000_000.0).round() as i64,
            commission_asset,
        });
    }
    Ok(out)
}

/// Synchronous mock-testable trade sync enforcing strict `id > last_trade_id` cursor exclusivity.
pub fn fetch_recent_trades_with_transport<T: HttpTransport>(
    transport: &T,
    base_url: &str,
    api_key: &str,
    api_secret: &str,
    symbol: &str,
    last_trade_id: u64,
    limit: u32,
) -> Result<(Vec<ExchangeTradeFill>, u64), AdapterError> {
    let (clean_key, clean_sec) = validate_binance_key_inputs(api_key, api_secret)?;
    let secrets = [clean_key.as_str(), clean_sec.as_str()];
    let sym = {
        let up = symbol.trim().to_ascii_uppercase();
        if up.ends_with("USDT") {
            up
        } else {
            format!("{up}USDT")
        }
    };
    let lim = limit.clamp(1, 500);
    let base = base_url.trim_end_matches('/');
    let (_, skew) = sync_server_clock_with_transport(transport, base, now_epoch_ms());
    let ts = apply_clock_offset(now_epoch_ms(), skew);

    let qs = if last_trade_id > 0 {
        // Binance `fromId` is inclusive (`>=`); request `fromId=last_trade_id` and filter strictly `> last_trade_id`!
        format!("fromId={last_trade_id}&limit={lim}&recvWindow=15000&symbol={sym}&timestamp={ts}")
    } else {
        format!("limit={lim}&recvWindow=15000&symbol={sym}&timestamp={ts}")
    };
    let sig = hmac_sha256_hex(&clean_sec, &qs)?;
    let url = format!("{base}/api/v3/myTrades?{qs}&signature={sig}");
    let headers = vec![("X-MBX-APIKEY".to_string(), clean_key.clone())];

    let resp = transport
        .get(&url, &headers)
        .map_err(|e| redact_adapter_error(e, &secrets))?;
    let val = decode_exchange_json(resp, "myTrades", &secrets)?;
    let parsed = parse_my_trades_array(&val, &sym)?;
    Ok(filter_incremental_trades(&parsed, last_trade_id))
}

/// Fetches recent Binance Spot fills for `symbol` and enforces strict `id > last_trade_id` cursor exclusivity.
pub async fn fetch_recent_trades(
    venue: VenueMode,
    api_key: &str,
    api_secret: &str,
    symbol: &str,
    last_trade_id: u64,
    limit: u32,
) -> Result<(Vec<ExchangeTradeFill>, u64), AdapterError> {
    let (clean_key, clean_sec) = validate_binance_key_inputs(api_key, api_secret)?;
    let secrets = [clean_key.as_str(), clean_sec.as_str()];
    let sym = {
        let up = symbol.trim().to_ascii_uppercase();
        if up.ends_with("USDT") {
            up
        } else {
            format!("{up}USDT")
        }
    };
    let lim = limit.clamp(1, 500);
    let transport = ReqwestTransport::new(venue)?;
    let base = transport.base_url().to_string();
    let (_, skew) = sync_server_clock_async(&transport, now_epoch_ms()).await;
    let ts = apply_clock_offset(now_epoch_ms(), skew);

    let qs = if last_trade_id > 0 {
        format!("fromId={last_trade_id}&limit={lim}&recvWindow=15000&symbol={sym}&timestamp={ts}")
    } else {
        format!("limit={lim}&recvWindow=15000&symbol={sym}&timestamp={ts}")
    };
    let sig = hmac_sha256_hex(&clean_sec, &qs)?;
    let url = format!("{base}/api/v3/myTrades?{qs}&signature={sig}");
    let headers = vec![("X-MBX-APIKEY".to_string(), clean_key.clone())];

    let resp = transport
        .get_async(&url, &headers)
        .await
        .map_err(|e| redact_adapter_error(e, &secrets))?;
    let val = decode_exchange_json(resp, "myTrades", &secrets)?;
    let parsed = parse_my_trades_array(&val, &sym)?;
    Ok(filter_incremental_trades(&parsed, last_trade_id))
}

/// Fetches incremental fills across all 9 approved Halal Spot pairs using per-symbol cursors.
pub async fn fetch_all_approved_recent_trades(
    venue: VenueMode,
    api_key: &str,
    api_secret: &str,
    cursors: &BTreeMap<String, u64>,
    limit_per_symbol: u32,
) -> Result<(Vec<ExchangeTradeFill>, BTreeMap<String, u64>), AdapterError> {
    let mut next_cursors = cursors.clone();
    let mut all_fills = Vec::new();
    for (sym, _) in APPROVED_HALAL_SYMBOLS {
        let pair = format!("{sym}USDT");
        let last_id = cursors.get(&pair).copied().unwrap_or(0);
        if let Ok((mut fills, new_cursor)) =
            fetch_recent_trades(venue, api_key, api_secret, &pair, last_id, limit_per_symbol).await
        {
            if new_cursor > last_id {
                next_cursors.insert(pair, new_cursor);
            }
            all_fills.append(&mut fills);
        }
    }
    all_fills.sort_by_key(|f| (f.ts_ms, f.id));
    Ok((all_fills, next_cursors))
}

// -------------------------------------------------------------------------
// 3. Idempotent Spot Market Order Execution (`origClientOrderId` Timeout Guard)
// -------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SpotMarketOrderRequest {
    pub symbol: String,
    pub side: String,
    pub quote_order_qty_usd: Option<f64>,
    pub base_qty: Option<f64>,
    pub client_order_id: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SpotOrderExecutionReceipt {
    pub symbol: String,
    pub side: String,
    pub exchange_order_id: u64,
    pub client_order_id: String,
    pub status: String,
    pub executed_qty: f64,
    pub cumulative_quote_qty: f64,
    pub avg_fill_price: f64,
    pub fee_usd: f64,
    pub recovered_after_ambiguous: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum SpotMarketOrderOutcome {
    Executed(SpotOrderExecutionReceipt),
    HaltedUnknownState {
        client_order_id: String,
        reason: String,
    },
}

fn step_decimals(step: f64) -> usize {
    if step <= 0.0 || !step.is_finite() {
        return 6;
    }
    let mut s = step;
    let mut dec = 0usize;
    while (s - s.round()).abs() > 1e-9 && dec < 8 {
        s *= 10.0;
        dec += 1;
    }
    dec
}

fn prepare_market_order_query_parts(
    req: &SpotMarketOrderRequest,
    rules_opt: Option<&crate::SymbolRules>,
) -> Result<(String, String, String, String), AdapterError> {
    let sym = {
        let up = req.symbol.trim().to_ascii_uppercase();
        if up.ends_with("USDT") {
            up
        } else {
            format!("{up}USDT")
        }
    };
    if !is_approved_halal_pair(&sym) {
        return Err(AdapterError::Config(format!(
            "Symbol '{sym}' rejected: not in the 9 approved Halal 1x Spot pairs."
        )));
    }
    let side = req.side.trim().to_ascii_uppercase();
    if side != "BUY" && side != "SELL" {
        return Err(AdapterError::Config(format!(
            "Invalid Spot order side '{side}' (must be BUY or SELL)."
        )));
    }
    let cid: String = req
        .client_order_id
        .trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .take(36)
        .collect();
    if cid.is_empty() {
        return Err(AdapterError::Config(
            "client_order_id is required for idempotent Spot order execution.".to_string(),
        ));
    }

    if let Some(rules) = rules_opt {
        if !rules.status.eq_ignore_ascii_case("TRADING") {
            return Err(AdapterError::Config(format!(
                "Symbol {sym} is currently '{}' (not TRADING).",
                rules.status
            )));
        }
    }

    let min_notional = rules_opt
        .map(|r| r.min_notional)
        .unwrap_or(5.0)
        .max(5.0);

    let qty_param = if let Some(q_usd) = req.quote_order_qty_usd.filter(|x| x.is_finite() && *x > 0.0) {
        if q_usd < min_notional {
            return Err(AdapterError::Config(format!(
                "Order notional ${q_usd:.2} is below exchange minimum ${min_notional:.2} for {sym}."
            )));
        }
        format!("quoteOrderQty={q_usd:.2}")
    } else if let Some(b_qty) = req.base_qty.filter(|x| x.is_finite() && *x > 0.0) {
        let step = rules_opt
            .map(|r| r.lot_step_size)
            .filter(|s| *s > 0.0)
            .unwrap_or(0.000_1);
        let min_q = rules_opt.map(|r| r.lot_min_qty).unwrap_or(0.0);
        let max_q = rules_opt.map(|r| r.lot_max_qty).unwrap_or(0.0);
        let capped = if max_q > 0.0 { b_qty.min(max_q) } else { b_qty };
        let floored = ((capped + 1e-12) / step).floor() * step;
        if floored <= 0.0 || (min_q > 0.0 && floored < min_q) {
            return Err(AdapterError::Config(format!(
                "Order quantity {floored:.8} is below LOT_SIZE minQty {min_q:.8} for {sym}."
            )));
        }
        let dec = step_decimals(step);
        format!("quantity={floored:.*}", dec)
    } else {
        return Err(AdapterError::Config(
            "Either quote_order_qty_usd or base_qty (> 0) is required.".to_string(),
        ));
    };

    Ok((sym, side, cid, qty_param))
}

fn parse_spot_order_receipt(
    v: &Value,
    sym: &str,
    side: &str,
    cid: &str,
    recovered_after_ambiguous: bool,
) -> SpotOrderExecutionReceipt {
    let exchange_order_id = v
        .get("orderId")
        .and_then(|x| x.as_u64().or_else(|| x.as_str()?.parse::<u64>().ok()))
        .unwrap_or(0);
    let status = v
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("UNKNOWN")
        .to_string();
    let executed_qty = v
        .get("executedQty")
        .and_then(value_as_f64_opt)
        .unwrap_or(0.0);
    let cumulative_quote_qty = v
        .get("cummulativeQuoteQty")
        .and_then(value_as_f64_opt)
        .unwrap_or(0.0);
    let avg_fill_price = if executed_qty > 0.0 && cumulative_quote_qty > 0.0 {
        cumulative_quote_qty / executed_qty
    } else {
        v.get("price").and_then(value_as_f64_opt).unwrap_or(0.0)
    };

    let base_asset = sym.strip_suffix("USDT").unwrap_or(sym);
    let mut fee_usd = 0.0_f64;
    if let Some(fills) = v.get("fills").and_then(Value::as_array) {
        for f in fills {
            let comm = f.get("commission").and_then(value_as_f64_opt).unwrap_or(0.0);
            if comm <= 0.0 {
                continue;
            }
            let asset = f
                .get("commissionAsset")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_ascii_uppercase();
            if asset == base_asset {
                fee_usd += comm * avg_fill_price;
            } else if matches!(asset.as_str(), "USDT" | "USDC" | "FDUSD" | "BUSD" | "USD") {
                fee_usd += comm;
            } else {
                fee_usd += cumulative_quote_qty * 0.000_75;
            }
        }
    }

    SpotOrderExecutionReceipt {
        symbol: sym.to_string(),
        side: side.to_string(),
        exchange_order_id,
        client_order_id: cid.to_string(),
        status,
        executed_qty,
        cumulative_quote_qty,
        avg_fill_price,
        fee_usd,
        recovered_after_ambiguous,
    }
}

fn is_ambiguous_post_error(err: &AdapterError) -> bool {
    match err {
        AdapterError::Transport(_) => true,
        AdapterError::Http { status, .. } => *status >= 500 || *status == 408 || *status == 504,
        AdapterError::Api { code: -1001 | -1007, .. } => true, // Binance internal disconnect / timeout waiting for backend
        _ => false,
    }
}

fn classify_orig_order_lookup_response(
    res: Result<HttpResponse, AdapterError>,
    sym: &str,
    side: &str,
    cid: &str,
    secrets: &[&str],
) -> (AmbiguousOrderLookup, Option<SpotOrderExecutionReceipt>) {
    match res {
        Ok(resp) => match decode_exchange_json(resp, "query_order", secrets) {
            Ok(v) => {
                let rec = parse_spot_order_receipt(&v, sym, side, cid, true);
                (
                    AmbiguousOrderLookup::FoundOpenOrFilled {
                        exchange_order_id: rec.exchange_order_id,
                        status: rec.status.clone(),
                    },
                    Some(rec),
                )
            }
            Err(AdapterError::Api { code: -2013, .. }) => {
                (AmbiguousOrderLookup::ConfirmedNotFound, None)
            }
            Err(e) => (
                AmbiguousOrderLookup::QueryFailed(redact_adapter_error(e, secrets).to_string()),
                None,
            ),
        },
        Err(e) => (
            AmbiguousOrderLookup::QueryFailed(redact_adapter_error(e, secrets).to_string()),
            None,
        ),
    }
}

/// Synchronous mock-testable idempotent 1x Halal Spot market order submission.
/// On ambiguous timeout/5xx, ALWAYS checks `GET /api/v3/order?origClientOrderId=...` first.
pub fn submit_spot_market_order_idempotent_with_transport<T: ExchangeTransport>(
    transport: &T,
    base_url: &str,
    api_key: &str,
    api_secret: &str,
    req: &SpotMarketOrderRequest,
) -> Result<SpotMarketOrderOutcome, AdapterError> {
    let (clean_key, clean_sec) = validate_binance_key_inputs(api_key, api_secret)?;
    let secrets = [clean_key.as_str(), clean_sec.as_str()];
    let base = base_url.trim_end_matches('/');

    let sym_probe = {
        let up = req.symbol.trim().to_ascii_uppercase();
        if up.ends_with("USDT") {
            up
        } else {
            format!("{up}USDT")
        }
    };
    let rules_opt = transport
        .get(&format!("{base}/api/v3/exchangeInfo?symbol={sym_probe}"), &[])
        .ok()
        .and_then(|r| decode_exchange_json(r, "exchange_info", &secrets).ok())
        .and_then(|v| parse_symbol_rules(&v, &sym_probe).ok());

    let (sym, side, cid, qty_param) = prepare_market_order_query_parts(req, rules_opt.as_ref())?;
    let (_, skew) = sync_server_clock_with_transport(transport, base, now_epoch_ms());
    let headers = vec![("X-MBX-APIKEY".to_string(), clean_key.clone())];

    let post_once = |recovered_flag: bool| -> Result<SpotOrderExecutionReceipt, AdapterError> {
        let ts = apply_clock_offset(now_epoch_ms(), skew);
        let qs = format!(
            "newClientOrderId={cid}&{qty_param}&recvWindow=10000&side={side}&symbol={sym}&timestamp={ts}&type=MARKET"
        );
        let sig = hmac_sha256_hex(&clean_sec, &qs)?;
        let url = format!("{base}/api/v3/order?{qs}&signature={sig}");
        let resp = transport
            .post(&url, &headers, None)
            .map_err(|e| redact_adapter_error(e, &secrets))?;
        let val = decode_exchange_json(resp, "post_order", &secrets)?;
        Ok(parse_spot_order_receipt(&val, &sym, &side, &cid, recovered_flag))
    };

    match post_once(false) {
        Ok(rec) => Ok(SpotMarketOrderOutcome::Executed(rec)),
        Err(err) if is_ambiguous_post_error(&err) => {
            // Query `origClientOrderId` BEFORE any retry!
            let ts_q = apply_clock_offset(now_epoch_ms(), skew);
            let qs_q = format!(
                "origClientOrderId={cid}&recvWindow=15000&symbol={sym}&timestamp={ts_q}"
            );
            let sig_q = hmac_sha256_hex(&clean_sec, &qs_q)?;
            let url_q = format!("{base}/api/v3/order?{qs_q}&signature={sig_q}");
            let (lookup, existing_rec) = classify_orig_order_lookup_response(
                transport.get(&url_q, &headers),
                &sym,
                &side,
                &cid,
                &secrets,
            );
            match decide_ambiguous_order_retry(&cid, lookup) {
                RetryDecision::AdoptExisting { .. } => {
                    if let Some(rec) = existing_rec {
                        Ok(SpotMarketOrderOutcome::Executed(rec))
                    } else {
                        Ok(SpotMarketOrderOutcome::HaltedUnknownState {
                            client_order_id: cid,
                            reason: "Exchange reported existing order without receipt body.".to_string(),
                        })
                    }
                }
                RetryDecision::SafeToSubmitNew => {
                    // Confirmed `-2013 Order does not exist` -> safe to submit single retry with same `cid`.
                    match post_once(true) {
                        Ok(rec) => Ok(SpotMarketOrderOutcome::Executed(rec)),
                        Err(e2) if is_ambiguous_post_error(&e2) => {
                            Ok(SpotMarketOrderOutcome::HaltedUnknownState {
                                client_order_id: cid,
                                reason: redact_adapter_error(e2, &secrets).to_string(),
                            })
                        }
                        Err(e2) => Err(redact_adapter_error(e2, &secrets)),
                    }
                }
                RetryDecision::HaltUnknownState {
                    client_order_id,
                    reason,
                } => Ok(SpotMarketOrderOutcome::HaltedUnknownState {
                    client_order_id,
                    reason,
                }),
            }
        }
        Err(definite_err) => Err(redact_adapter_error(definite_err, &secrets)),
    }
}

/// Submits a 1x Halal Spot MARKET order over Rustls TLS with strict `origClientOrderId`
/// lookup before any ambiguous-timeout retry.
pub async fn submit_spot_market_order_idempotent(
    venue: VenueMode,
    api_key: &str,
    api_secret: &str,
    req: &SpotMarketOrderRequest,
) -> Result<SpotMarketOrderOutcome, AdapterError> {
    let (clean_key, clean_sec) = validate_binance_key_inputs(api_key, api_secret)?;
    let secrets = [clean_key.as_str(), clean_sec.as_str()];
    let transport = ReqwestTransport::new(venue)?;
    let base = transport.base_url().to_string();

    let sym_probe = {
        let up = req.symbol.trim().to_ascii_uppercase();
        if up.ends_with("USDT") {
            up
        } else {
            format!("{up}USDT")
        }
    };
    let rules_opt = match transport
        .get_async(&format!("{base}/api/v3/exchangeInfo?symbol={sym_probe}"), &[])
        .await
    {
        Ok(r) => decode_exchange_json(r, "exchange_info", &secrets)
            .ok()
            .and_then(|v| parse_symbol_rules(&v, &sym_probe).ok()),
        Err(_) => None,
    };

    let (sym, side, cid, qty_param) = prepare_market_order_query_parts(req, rules_opt.as_ref())?;
    let (_, skew) = sync_server_clock_async(&transport, now_epoch_ms()).await;
    let headers = vec![("X-MBX-APIKEY".to_string(), clean_key.clone())];

    let ts1 = apply_clock_offset(now_epoch_ms(), skew);
    let qs1 = format!(
        "newClientOrderId={cid}&{qty_param}&recvWindow=10000&side={side}&symbol={sym}&timestamp={ts1}&type=MARKET"
    );
    let sig1 = hmac_sha256_hex(&clean_sec, &qs1)?;
    let url1 = format!("{base}/api/v3/order?{qs1}&signature={sig1}");

    let first_res = transport
        .post_async(&url1, &headers, None)
        .await
        .map_err(|e| redact_adapter_error(e, &secrets))
        .and_then(|r| decode_exchange_json(r, "post_order", &secrets));

    match first_res {
        Ok(val) => Ok(SpotMarketOrderOutcome::Executed(parse_spot_order_receipt(
            &val, &sym, &side, &cid, false,
        ))),
        Err(err) if is_ambiguous_post_error(&err) => {
            let ts_q = apply_clock_offset(now_epoch_ms(), skew);
            let qs_q = format!(
                "origClientOrderId={cid}&recvWindow=15000&symbol={sym}&timestamp={ts_q}"
            );
            let sig_q = hmac_sha256_hex(&clean_sec, &qs_q)?;
            let url_q = format!("{base}/api/v3/order?{qs_q}&signature={sig_q}");
            let q_res = transport.get_async(&url_q, &headers).await;
            let (lookup, existing_rec) =
                classify_orig_order_lookup_response(q_res, &sym, &side, &cid, &secrets);

            match decide_ambiguous_order_retry(&cid, lookup) {
                RetryDecision::AdoptExisting { .. } => {
                    if let Some(rec) = existing_rec {
                        Ok(SpotMarketOrderOutcome::Executed(rec))
                    } else {
                        Ok(SpotMarketOrderOutcome::HaltedUnknownState {
                            client_order_id: cid,
                            reason: "Exchange reported existing order without receipt body.".to_string(),
                        })
                    }
                }
                RetryDecision::SafeToSubmitNew => {
                    let ts2 = apply_clock_offset(now_epoch_ms(), skew);
                    let qs2 = format!(
                        "newClientOrderId={cid}&{qty_param}&recvWindow=10000&side={side}&symbol={sym}&timestamp={ts2}&type=MARKET"
                    );
                    let sig2 = hmac_sha256_hex(&clean_sec, &qs2)?;
                    let url2 = format!("{base}/api/v3/order?{qs2}&signature={sig2}");
                    let retry_res = transport
                        .post_async(&url2, &headers, None)
                        .await
                        .map_err(|e| redact_adapter_error(e, &secrets))
                        .and_then(|r| decode_exchange_json(r, "post_order_retry", &secrets));
                    match retry_res {
                        Ok(val) => Ok(SpotMarketOrderOutcome::Executed(parse_spot_order_receipt(
                            &val, &sym, &side, &cid, true,
                        ))),
                        Err(e2) if is_ambiguous_post_error(&e2) => {
                            Ok(SpotMarketOrderOutcome::HaltedUnknownState {
                                client_order_id: cid,
                                reason: redact_adapter_error(e2, &secrets).to_string(),
                            })
                        }
                        Err(e2) => Err(redact_adapter_error(e2, &secrets)),
                    }
                }
                RetryDecision::HaltUnknownState {
                    client_order_id,
                    reason,
                } => Ok(SpotMarketOrderOutcome::HaltedUnknownState {
                    client_order_id,
                    reason,
                }),
            }
        }
        Err(definite_err) => Err(redact_adapter_error(definite_err, &secrets)),
    }
}

// -------------------------------------------------------------------------
// 4. Outbound IPv4 Detection (`ipify` + `checkip.amazonaws.com` fallback)
// -------------------------------------------------------------------------

pub fn parse_and_validate_ipv4(body: &str) -> Option<String> {
    let candidate = parse_public_ip_response(body)?;
    let addr = Ipv4Addr::from_str(candidate.trim()).ok()?;
    Some(addr.to_string())
}

pub fn fetch_outbound_ipv4_with_transport<T: HttpTransport>(
    transport: &T,
) -> Result<String, AdapterError> {
    let mut last_err = AdapterError::Transport("outbound IPv4 detection failed".to_string());
    for url in [IPIFY_IPV4_URL, AWS_CHECKIP_URL] {
        match transport.get(url, &[]) {
            Ok(resp) if (200..300).contains(&resp.status) => {
                if let Some(ip) = parse_and_validate_ipv4(&resp.body) {
                    return Ok(ip);
                }
                last_err = AdapterError::Parse("invalid IPv4 response body".to_string());
            }
            Ok(resp) => {
                last_err = AdapterError::Http {
                    status: resp.status,
                    snippet: truncate_chars(&resp.body, 80),
                };
            }
            Err(e) => last_err = e,
        }
    }
    Err(last_err)
}

/// Queries `https://api.ipify.org` (falling back to `https://checkip.amazonaws.com`) over TLS
/// and validates strict IPv4 (`a.b.c.d`) format.
pub async fn fetch_outbound_ipv4() -> Result<String, AdapterError> {
    let transport = ReqwestTransport::with_timeout(VenueMode::Testnet, 6)?;
    let mut last_err = AdapterError::Transport("outbound IPv4 detection failed".to_string());
    for url in [IPIFY_IPV4_URL, AWS_CHECKIP_URL] {
        match transport.get_async(url, &[]).await {
            Ok(resp) if (200..300).contains(&resp.status) => {
                if let Some(ip) = parse_and_validate_ipv4(&resp.body) {
                    return Ok(ip);
                }
                last_err = AdapterError::Parse("invalid IPv4 response body".to_string());
            }
            Ok(resp) => {
                last_err = AdapterError::Http {
                    status: resp.status,
                    snippet: truncate_chars(&resp.body, 80),
                };
            }
            Err(e) => last_err = e,
        }
    }
    Err(last_err)
}

// -------------------------------------------------------------------------
// 5. Telegram Alert Client (Zero Token Leakage in Any Error Path)
// -------------------------------------------------------------------------

fn validate_telegram_inputs(
    bot_token: &str,
    chat_id: &str,
    text: &str,
) -> Result<(String, String, String), AdapterError> {
    let tok = bot_token.trim();
    let cid = chat_id.trim();
    let msg = text.trim();
    if tok.len() < 10 || !tok.contains(':') {
        return Err(AdapterError::Config(
            "Invalid Telegram bot token format.".to_string(),
        ));
    }
    if cid.is_empty() {
        return Err(AdapterError::Config(
            "Telegram chat ID is required.".to_string(),
        ));
    }
    if msg.is_empty() {
        return Err(AdapterError::Config(
            "Telegram alert text cannot be empty.".to_string(),
        ));
    }
    let url = format!("https://api.telegram.org/bot{tok}/sendMessage");
    let body = json!({
        "chat_id": cid,
        "text": msg,
        "disable_web_page_preview": true
    })
    .to_string();
    Ok((tok.to_string(), url, body))
}

fn verify_telegram_response(resp: HttpResponse, tok: &str) -> Result<(), AdapterError> {
    let secrets = [tok];
    if !(200..300).contains(&resp.status) {
        let desc = serde_json::from_str::<Value>(&resp.body)
            .ok()
            .and_then(|v| {
                v.get("description")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
            .unwrap_or_else(|| truncate_chars(&resp.body, 160));
        return Err(AdapterError::Http {
            status: resp.status,
            snippet: redact_secrets(&desc, &secrets),
        });
    }
    if let Ok(v) = serde_json::from_str::<Value>(&resp.body) {
        if v.get("ok").and_then(Value::as_bool) == Some(false) {
            let desc = v
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or("telegram rejected request");
            return Err(AdapterError::Api {
                code: v.get("error_code").and_then(Value::as_i64).unwrap_or(400),
                msg: redact_secrets(&truncate_chars(desc, 160), &secrets),
            });
        }
    }
    Ok(())
}

/// Synchronous mock-testable Telegram alert delivery with strict bot-token redaction.
pub fn send_telegram_alert_with_transport<T: ExchangeTransport>(
    transport: &T,
    bot_token: &str,
    chat_id: &str,
    text: &str,
) -> Result<(), AdapterError> {
    let (tok, url, body) = validate_telegram_inputs(bot_token, chat_id, text)?;
    let secrets = [tok.as_str()];
    let resp = transport
        .post(&url, &[], Some(&body))
        .map_err(|e| redact_adapter_error(e, &secrets))?;
    verify_telegram_response(resp, &tok)
}

/// Sends an alert via `https://api.telegram.org/bot<token>/sendMessage` over Rustls TLS,
/// scrubbing the bot token from every possible error string.
pub async fn send_telegram_alert(
    bot_token: &str,
    chat_id: &str,
    text: &str,
) -> Result<(), AdapterError> {
    let (tok, url, body) = validate_telegram_inputs(bot_token, chat_id, text)?;
    let secrets = [tok.as_str()];
    let transport = ReqwestTransport::with_timeout(VenueMode::Testnet, DEFAULT_HTTP_TIMEOUT_SECS)?;
    let resp = transport
        .post_async(&url, &[], Some(&body))
        .await
        .map_err(|e| redact_adapter_error(e, &secrets))?;
    verify_telegram_response(resp, &tok)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex};

    #[derive(Clone, Default)]
    struct MockExchange {
        queue: Arc<Mutex<VecDeque<Result<HttpResponse, AdapterError>>>>,
        calls: Arc<Mutex<Vec<(String, String)>>>,
    }

    impl MockExchange {
        fn push_ok(&self, status: u16, body: Value) {
            self.queue
                .lock()
                .expect("lock")
                .push_back(Ok(HttpResponse {
                    status,
                    body: body.to_string(),
                }));
        }

        fn push_ok_raw(&self, status: u16, body: &str) {
            self.queue
                .lock()
                .expect("lock")
                .push_back(Ok(HttpResponse {
                    status,
                    body: body.to_string(),
                }));
        }

        fn push_err(&self, err: AdapterError) {
            self.queue.lock().expect("lock").push_back(Err(err));
        }

        fn recorded_calls(&self) -> Vec<(String, String)> {
            self.calls.lock().expect("lock").clone()
        }
    }

    impl HttpTransport for MockExchange {
        fn get(
            &self,
            url: &str,
            _headers: &[(String, String)],
        ) -> Result<HttpResponse, AdapterError> {
            self.calls
                .lock()
                .expect("lock")
                .push(("GET".to_string(), url.to_string()));
            self.queue
                .lock()
                .expect("lock")
                .pop_front()
                .unwrap_or_else(|| Err(AdapterError::Transport("unexpected GET".to_string())))
        }
    }

    impl ExchangeTransport for MockExchange {
        fn post(
            &self,
            url: &str,
            _headers: &[(String, String)],
            _json_body: Option<&str>,
        ) -> Result<HttpResponse, AdapterError> {
            self.calls
                .lock()
                .expect("lock")
                .push(("POST".to_string(), url.to_string()));
            self.queue
                .lock()
                .expect("lock")
                .pop_front()
                .unwrap_or_else(|| Err(AdapterError::Transport("unexpected POST".to_string())))
        }
    }

    #[test]
    fn rejects_withdrawal_enabled_live_key_and_accepts_spot_only_key() {
        let mock = MockExchange::default();
        // 1. `/api/v3/time`
        mock.push_ok(200, json!({ "serverTime": 1_798_000_000_000_u64 }));
        // 2. `/api/v3/account` (note: Live Binance accounts always have account-level canWithdraw=true)
        mock.push_ok(
            200,
            json!({
                "accountType": "SPOT",
                "canTrade": true,
                "canWithdraw": true,
                "balances": [{"asset": "USDT", "free": "500.00", "locked": "0.00"}]
            }),
        );
        // 3. `/sapi/v1/account/apiRestrictions` -> `enableWithdrawals: true` MUST be rejected!
        mock.push_ok(
            200,
            json!({
                "enableWithdrawals": true,
                "enableMargin": false,
                "enableFutures": false,
                "enableSpotAndMarginTrading": true,
                "ipRestrict": true
            }),
        );

        let err = verify_and_fetch_account_with_transport(
            &mock,
            LIVE_BASE_URL,
            VenueMode::Live,
            "SYNTH_LIVE_API_KEY_1111",
            "SYNTH_LIVE_API_SECRET_2222",
        )
        .expect_err("withdrawal-enabled Live key must be rejected");
        let err_msg = err.to_string();
        assert!(err_msg.to_ascii_lowercase().contains("withdrawals"));
        assert!(!err_msg.contains("SYNTH_LIVE_API_KEY_1111"));
        assert!(!err_msg.contains("SYNTH_LIVE_API_SECRET_2222"));

        // Now verify a proper Spot-only Live key (`enableWithdrawals: false`) succeeds cleanly.
        let mock2 = MockExchange::default();
        mock2.push_ok(200, json!({ "serverTime": 1_798_000_000_000_u64 }));
        mock2.push_ok(
            200,
            json!({
                "accountType": "SPOT",
                "canTrade": true,
                "canWithdraw": true,
                "balances": [
                    {"asset": "USDT", "free": "1250.50", "locked": "0.00"},
                    {"asset": "BTC", "free": "0.02000000", "locked": "0.00"}
                ]
            }),
        );
        mock2.push_ok(
            200,
            json!({
                "enableWithdrawals": false,
                "enableMargin": false,
                "enableFutures": false,
                "enableVanillaOptions": false,
                "enablePortfolioMarginTrading": false,
                "enableSpotAndMarginTrading": true,
                "ipRestrict": true
            }),
        );
        let acc = verify_and_fetch_account_with_transport(
            &mock2,
            LIVE_BASE_URL,
            VenueMode::Live,
            "SYNTH_LIVE_API_KEY_3333",
            "SYNTH_LIVE_API_SECRET_4444",
        )
        .expect("spot-only Live key accepted");
        assert!(acc.spot_only);
        assert!(acc.withdrawals_disabled);
        assert_eq!(acc.ip_restricted, Some(true));
        assert_eq!(acc.usdt_total_micro, 1_250_500_000);
        assert_eq!(acc.balances.len(), 2);
    }

    #[test]
    fn fetch_recent_trades_enforces_strict_cursor_exclusivity() {
        let mock = MockExchange::default();
        mock.push_ok(200, json!({ "serverTime": 1_798_000_000_000_u64 }));
        // Binance `fromId=500` returns inclusive `id=500` plus new `id=501` and `id=502`.
        mock.push_ok(
            200,
            json!([
                {
                    "id": 500,
                    "symbol": "BTCUSDT",
                    "price": "95000.00",
                    "qty": "0.01000000",
                    "quoteQty": "950.00",
                    "commission": "0.50",
                    "commissionAsset": "USDT",
                    "time": 1_798_000_001_000_u64,
                    "isBuyer": true
                },
                {
                    "id": 501,
                    "orderId": 9001,
                    "symbol": "BTCUSDT",
                    "price": "96000.00",
                    "qty": "0.01000000",
                    "quoteQty": "960.00",
                    "commission": "0.50",
                    "commissionAsset": "USDT",
                    "time": 1_798_000_002_000_u64,
                    "isBuyer": false
                },
                {
                    "id": 502,
                    "orderId": "9002",
                    "symbol": "BTCUSDT",
                    "price": "95500.00",
                    "qty": "0.00500000",
                    "quoteQty": "477.50",
                    "commission": "0.25",
                    "commissionAsset": "USDT",
                    "time": 1_798_000_003_000_u64,
                    "isBuyer": true
                }
            ]),
        );

        let (fresh, next_cursor) = fetch_recent_trades_with_transport(
            &mock,
            TESTNET_BASE_URL,
            "SYNTH_TEST_KEY_1111",
            "SYNTH_TEST_SEC_2222",
            "BTC",
            500,
            50,
        )
        .expect("fetch trades");
        assert_eq!(fresh.len(), 2, "inclusive boundary id=500 must be excluded");
        assert_eq!(fresh[0].id, 501);
        assert_eq!(fresh[0].order_id, Some(9001));
        assert_eq!(fresh[1].id, 502);
        assert_eq!(fresh[1].order_id, Some(9002));
        assert_eq!(next_cursor, 502);
    }

    #[test]
    fn ambiguous_order_timeout_checks_orig_client_order_id_without_duplicate_post() {
        let mock = MockExchange::default();
        // 1. exchangeInfo
        mock.push_ok(
            200,
            json!({
                "symbols": [{
                    "symbol": "BTCUSDT",
                    "status": "TRADING",
                    "baseAsset": "BTC",
                    "quoteAsset": "USDT",
                    "filters": [
                        {"filterType": "LOT_SIZE", "minQty": "0.0001", "maxQty": "100.0", "stepSize": "0.0001"},
                        {"filterType": "NOTIONAL", "minNotional": "10.0"}
                    ]
                }]
            }),
        );
        // 2. server time
        mock.push_ok(200, json!({ "serverTime": 1_798_000_000_000_u64 }));
        // 3. First `POST /api/v3/order` experiences network timeout AFTER exchange actually filled it!
        mock.push_err(AdapterError::Transport("socket read timeout".to_string()));
        // 4. `GET /api/v3/order?origClientOrderId=cid_test_42` finds it already FILLED!
        mock.push_ok(
            200,
            json!({
                "orderId": 987654,
                "clientOrderId": "cid_test_42",
                "status": "FILLED",
                "executedQty": "0.00100000",
                "cummulativeQuoteQty": "95.00",
                "fills": [{"commission": "0.095", "commissionAsset": "USDT"}]
            }),
        );

        let req = SpotMarketOrderRequest {
            symbol: "BTC".to_string(),
            side: "BUY".to_string(),
            quote_order_qty_usd: Some(95.0),
            base_qty: None,
            client_order_id: "cid_test_42".to_string(),
        };
        let outcome = submit_spot_market_order_idempotent_with_transport(
            &mock,
            TESTNET_BASE_URL,
            "SYNTH_TEST_KEY_9999",
            "SYNTH_TEST_SEC_8888",
            &req,
        )
        .expect("idempotent recovery");

        match outcome {
            SpotMarketOrderOutcome::Executed(rec) => {
                assert_eq!(rec.exchange_order_id, 987_654);
                assert!(rec.recovered_after_ambiguous);
                assert!((rec.avg_fill_price - 95_000.0).abs() < 1e-3);
            }
            other => panic!("expected recovered Executed receipt, got {other:?}"),
        }

        // Confirm POST was called ONLY ONCE (zero duplicate re-POST!).
        let post_count = mock
            .recorded_calls()
            .iter()
            .filter(|(m, _)| m == "POST")
            .count();
        assert_eq!(post_count, 1, "must never re-POST when origClientOrderId already filled");
    }

    #[test]
    fn outbound_ipv4_fallback_and_telegram_token_error_redaction() {
        let mock = MockExchange::default();
        // Primary `ipify` fails, fallback `checkip.amazonaws.com` returns valid IPv4 with trailing newline.
        mock.push_err(AdapterError::Transport("primary timeout".to_string()));
        mock.push_ok_raw(200, "203.0.113.45\n");

        let ip = fetch_outbound_ipv4_with_transport(&mock).expect("fallback ipv4");
        assert_eq!(ip, "203.0.113.45");
        assert!(parse_and_validate_ipv4("<html>502 Bad Gateway</html>").is_none());
        assert!(parse_and_validate_ipv4("2001:db8::1").is_none());

        // Telegram error redaction: even if transport or HTTP error echoes the full bot URL & token,
        // `AdapterError` MUST NOT contain the token!
        let secret_tok = "7766554433:AAH_SUPER_SECRET_BOT_TOKEN_XYZ123";
        let tg_mock = MockExchange::default();
        tg_mock.push_err(AdapterError::Transport(format!(
            "connection reset calling https://api.telegram.org/bot{secret_tok}/sendMessage"
        )));
        let err1 = send_telegram_alert_with_transport(&tg_mock, secret_tok, "-100123", "Alert!")
            .expect_err("transport err");
        assert!(!err1.to_string().contains(secret_tok));
        assert!(!err1.to_string().contains("SUPER_SECRET_BOT_TOKEN"));

        tg_mock.push_ok(
            401,
            json!({
                "ok": false,
                "error_code": 401,
                "description": format!("Unauthorized token {secret_tok} at /bot{secret_tok}/sendMessage")
            }),
        );
        let err2 = send_telegram_alert_with_transport(&tg_mock, secret_tok, "-100123", "Alert!")
            .expect_err("401 err");
        assert!(!err2.to_string().contains(secret_tok));
        assert!(!err2.to_string().contains("SUPER_SECRET_BOT_TOKEN"));
    }

    #[test]
    fn reqwest_transport_venues_and_public_market_snapshot_atr_sparkline_work() {
        let t_test = ReqwestTransport::new(VenueMode::Testnet).expect("testnet transport");
        let t_live = ReqwestTransport::new(VenueMode::Live).expect("live transport");
        assert_eq!(t_test.venue(), VenueMode::Testnet);
        assert_eq!(t_test.timeout_secs(), 10);
        assert_eq!(t_test.base_url(), TESTNET_BASE_URL);
        assert_eq!(t_live.venue(), VenueMode::Live);
        assert_eq!(t_live.base_url(), LIVE_BASE_URL);

        let mock = MockExchange::default();
        // Queue 25 synthetic 15m klines + 24hr ticker for BTCUSDT, and return 404 for the rest.
        mock.push_ok(
            200,
            json!({ "symbol": "BTCUSDT", "lastPrice": "95250.00", "priceChangePercent": "1.85" }),
        );
        let mut klines = Vec::new();
        for i in 0..25_u64 {
            let open_ms = 1_798_000_000_000 + i * 900_000;
            let close_ms = open_ms + 899_999;
            let px = 94_000.0 + (i as f64) * 50.0;
            klines.push(json!([
                open_ms,
                format!("{:.2}", px - 20.0),
                format!("{:.2}", px + 180.0),
                format!("{:.2}", px - 160.0),
                format!("{:.2}", px),
                "12.5",
                close_ms
            ]));
        }
        mock.push_ok(200, Value::Array(klines));

        let snaps = fetch_approved_market_snapshots_with_transport(
            &mock,
            TESTNET_BASE_URL,
            None,
            25,
            1_798_000_000_000 + 24 * 900_000,
        )
        .expect("market snapshots");
        assert_eq!(snaps.len(), 1);
        let btc = &snaps[0];
        assert_eq!(btc.sym, "BTC");
        assert_eq!(btc.pair, "BTCUSDT");
        assert_eq!(btc.price_micro, 95_250_000_000);
        assert_eq!(btc.sparkline_20.len(), 20);
        assert_eq!(btc.bars.len(), 25);
        // Last bar close_ms is > reference_now_ms (in-progress bar), so closed_bars == 24!
        assert_eq!(btc.closed_bars.len(), 24);
        assert!(btc.atr_14_usd > 100.0);
        assert!(btc.protective_floor_usd < btc.price_usd);
        assert!(btc.target_price_usd > btc.price_usd);
    }

    #[test]
    fn unified_auto_detect_distinguishes_live_testnet_and_fails_closed_on_withdraw_key() {
        // Case A: Testnet key (Live returns -2015, Testnet returns 200 SPOT account).
        let live_reject = MockExchange::default();
        live_reject.push_ok(200, json!({ "serverTime": 1_798_000_000_000_u64 }));
        live_reject.push_ok(
            401,
            json!({ "code": -2015, "msg": "Invalid API-key, IP, or permissions for action." }),
        );

        let test_accept = MockExchange::default();
        test_accept.push_ok(200, json!({ "serverTime": 1_798_000_000_000_u64 }));
        test_accept.push_ok(
            200,
            json!({
                "accountType": "SPOT",
                "canTrade": true,
                "canWithdraw": false,
                "permissions": ["SPOT"],
                "balances": [{"asset": "USDT", "free": "3200.00", "locked": "0.00"}]
            }),
        );

        let detected_test = auto_detect_and_verify_account_with_transports(
            &live_reject,
            LIVE_BASE_URL,
            &test_accept,
            TESTNET_BASE_URL,
            "SYNTH_AUTO_TEST_KEY_1111",
            "SYNTH_AUTO_TEST_SEC_2222",
        )
        .expect("should auto-detect Spot Testnet");
        assert_eq!(detected_test.venue, VenueMode::Testnet);
        assert_eq!(detected_test.usdt_total_micro, 3_200_000_000);

        // Case B: Valid Spot-only Live key (Live returns 200 + withdrawals disabled).
        let live_accept = MockExchange::default();
        live_accept.push_ok(200, json!({ "serverTime": 1_798_000_000_000_u64 }));
        live_accept.push_ok(
            200,
            json!({
                "accountType": "SPOT",
                "canTrade": true,
                "canWithdraw": true,
                "balances": [{"asset": "USDT", "free": "8400.00", "locked": "0.00"}]
            }),
        );
        live_accept.push_ok(
            200,
            json!({
                "enableWithdrawals": false,
                "enableMargin": false,
                "enableFutures": false,
                "enableSpotAndMarginTrading": true,
                "ipRestrict": true
            }),
        );
        let unused_testnet = MockExchange::default();

        let detected_live = auto_detect_and_verify_account_with_transports(
            &live_accept,
            LIVE_BASE_URL,
            &unused_testnet,
            TESTNET_BASE_URL,
            "SYNTH_AUTO_LIVE_KEY_3333",
            "SYNTH_AUTO_LIVE_SEC_4444",
        )
        .expect("should auto-detect Official Live");
        assert_eq!(detected_live.venue, VenueMode::Live);
        assert_eq!(detected_live.usdt_total_micro, 8_400_000_000);

        // Case C: Live key WITH withdrawals enabled MUST fail closed immediately and never fall back.
        let live_unsafe = MockExchange::default();
        live_unsafe.push_ok(200, json!({ "serverTime": 1_798_000_000_000_u64 }));
        live_unsafe.push_ok(
            200,
            json!({
                "accountType": "SPOT",
                "canTrade": true,
                "canWithdraw": true,
                "balances": [{"asset": "USDT", "free": "100.00", "locked": "0.00"}]
            }),
        );
        live_unsafe.push_ok(
            200,
            json!({
                "enableWithdrawals": true,
                "enableMargin": false,
                "enableFutures": false
            }),
        );
        let err = auto_detect_and_verify_account_with_transports(
            &live_unsafe,
            LIVE_BASE_URL,
            &unused_testnet,
            TESTNET_BASE_URL,
            "SYNTH_UNSAFE_KEY_5555",
            "SYNTH_UNSAFE_SEC_6666",
        )
        .expect_err("withdrawal-enabled Live key must fail closed");
        assert!(err.to_string().to_ascii_lowercase().contains("withdrawals"));
        assert!(!err.to_string().contains("SYNTH_UNSAFE_KEY_5555"));
        assert!(!err.to_string().contains("SYNTH_UNSAFE_SEC_6666"));
    }

    #[test]
    fn parses_kline_indices_8_9_10_microstructure_book_ticker_and_90d_history() {
        let mut raw_5m = Vec::new();
        for i in 0..12_u64 {
            let open_ms = 1_798_000_000_000 + i * 300_000;
            let close_ms = open_ms + 299_999;
            let trades = if i == 11 { 920 } else { 210 + (i % 4) * 15 };
            let vol = 100.0;
            let tb_base = if i >= 9 { 74.0 } else { 52.0 };
            raw_5m.push(json!([
                open_ms,
                "96000.00",
                "96200.00",
                "95900.00",
                "96150.00",
                format!("{vol:.2}"),
                close_ms,
                "9615000.00",
                trades,
                format!("{tb_base:.2}"),
                "7115100.00",
                "0"
            ]));
        }
        let ext = parse_extended_klines(&Value::Array(raw_5m.clone())).expect("parse 12-col klines");
        assert_eq!(ext.len(), 12);
        assert_eq!(ext[11].trade_count, 920);
        assert!((ext[11].taker_buy_base_volume - 74.0).abs() < 1e-6);
        assert!((ext[11].taker_buy_quote_volume - 7_115_100.0).abs() < 1e-2);

        let micro = compute_kline_microstructure(&ext);
        assert!((micro.taker_buy_ratio - 0.74).abs() < 1e-4);
        assert!(micro.trade_burst_z > 3.0, "burst z={}", micro.trade_burst_z);

        let bt = parse_book_ticker_value(
            &json!({
                "symbol": "BTCUSDT",
                "bidPrice": "96148.00",
                "bidQty": "3.00",
                "askPrice": "96152.00",
                "askQty": "1.00"
            }),
            "BTCUSDT",
        )
        .expect("book ticker");
        assert!(bt.spread_bps > 0.3 && bt.spread_bps < 1.0);
        assert!((bt.orderbook_imbalance - 0.5).abs() < 1e-6);

        // Verify 90d 1d + 180 4h historical context fetcher with mock transport.
        let hist_mock = MockExchange::default();
        hist_mock.push_ok(200, Value::Array(raw_5m.clone()));
        hist_mock.push_ok(200, Value::Array(raw_5m));
        let hist_map = fetch_approved_historical_context_with_transport(
            &hist_mock,
            LIVE_BASE_URL,
            90,
            180,
            1_798_010_000_000,
        )
        .expect("historical context");
        let btc_ctx = hist_map.get("BTC").expect("BTC history");
        assert_eq!(btc_ctx.daily_1d_bars.len(), 12);
        assert_eq!(btc_ctx.four_hour_4h_bars.len(), 12);
    }
}
