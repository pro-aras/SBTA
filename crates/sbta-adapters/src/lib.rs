// edit: OpenCode (DeepSeek V4.1 Flash), 2026-12-30 13:35 +0400 — SBTA V2 adapters: env-file secret loader (names-only/selective), redacted testnet credentials, curl stdin transport, Binance Spot Testnet read-only client (public data + signed account read; zero order methods).

#![forbid(unsafe_code)]

pub mod hardening;
pub mod live_http;

pub use hardening::{
    apply_clock_offset, auto_detect_venue, decide_ambiguous_order_retry, filter_incremental_trades,
    parse_deposit_history, parse_public_ip_response, parse_withdraw_history, AmbiguousOrderLookup,
    ExchangeTradeFill, ExternalCashFlow, FeedWatchdog, RetryDecision, VenueKind, VerifiedVenue,
    DEFAULT_FEED_STALE_MS, LIVE_BASE_URL,
};
pub use live_http::{
    auto_detect_and_verify_account, auto_detect_and_verify_account_with_transports,
    base_url_for_venue, compute_atr_14_and_levels, compute_kline_microstructure,
    fetch_all_approved_recent_trades, fetch_approved_historical_context,
    fetch_approved_historical_context_with_transport, fetch_approved_market_snapshots,
    fetch_approved_market_snapshots_full, fetch_approved_market_snapshots_with_transport,
    fetch_outbound_ipv4, fetch_outbound_ipv4_with_transport, fetch_recent_trades,
    fetch_recent_trades_with_transport, generate_client_order_id, is_approved_halal_pair,
    parse_and_validate_ipv4, probe_public_server_clock, redact_secrets, send_telegram_alert,
    send_telegram_alert_with_transport, submit_spot_market_order_idempotent,
    submit_spot_market_order_idempotent_with_transport, use_env_proxy, verify_and_fetch_account,
    verify_and_fetch_account_with_transport, ApprovedCoinMarketSnapshot, BookTickerQuote,
    CoinHistoricalContext, ExchangeTransport, KlineMicrostructureSummary, ReqwestTransport,
    SpotAssetBalance, SpotMarketOrderOutcome, SpotMarketOrderRequest, SpotOrderExecutionReceipt,
    VerifiedSpotAccount, APPROVED_HALAL_SYMBOLS, AWS_CHECKIP_URL, DEFAULT_HTTP_TIMEOUT_SECS,
    IPIFY_IPV4_URL,
};

use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::Sha256;
use std::collections::BTreeMap;
use std::fmt;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

pub const TESTNET_BASE_URL: &str = "https://testnet.binance.vision";
pub const TESTNET_KEY_VAR: &str = "BINANCE_TESTNET_KEY";
pub const TESTNET_SECRET_VAR: &str = "BINANCE_TESTNET_SECRET";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AdapterError {
    Io(String),
    Config(String),
    Transport(String),
    Http { status: u16, snippet: String },
    Api { code: i64, msg: String },
    Parse(String),
    MissingEnv(String),
}

impl fmt::Display for AdapterError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AdapterError::Io(m) => write!(f, "io_error: {m}"),
            AdapterError::Config(m) => write!(f, "config_error: {m}"),
            AdapterError::Transport(m) => write!(f, "transport_error: {m}"),
            AdapterError::Http { status, snippet } => {
                write!(f, "http_error status={status} body={snippet}")
            }
            AdapterError::Api { code, msg } => write!(f, "api_error code={code} msg={msg}"),
            AdapterError::Parse(m) => write!(f, "parse_error: {m}"),
            AdapterError::MissingEnv(name) => write!(f, "missing_env: {name} (value not shown)"),
        }
    }
}

impl std::error::Error for AdapterError {}

// -------------------------------------------------------------------------
// Env file loader: values are never logged/serialized; Debug is redacted.
// -------------------------------------------------------------------------

#[derive(Clone)]
pub struct EnvFile {
    entries: BTreeMap<String, String>,
}

impl fmt::Debug for EnvFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EnvFile")
            .field("entries", &format!("<redacted {} keys>", self.entries.len()))
            .finish()
    }
}

fn parse_env_line(line: &str) -> Option<(String, String)> {
    let mut s = line.trim();
    if s.is_empty() || s.starts_with('#') {
        return None;
    }
    if let Some(rest) = s.strip_prefix("export ") {
        s = rest.trim_start();
    }
    let (name, raw) = s.split_once('=')?;
    let name = name.trim();
    if name.is_empty() {
        return None;
    }
    let mut v = raw.trim();
    if v.len() >= 2 {
        let bytes = v.as_bytes();
        if (bytes[0] == b'"' && bytes[v.len() - 1] == b'"')
            || (bytes[0] == b'\'' && bytes[v.len() - 1] == b'\'')
        {
            v = &v[1..v.len() - 1];
        }
    }
    Some((name.to_string(), v.to_string()))
}

impl EnvFile {
    /// Load every entry from an env file (values stay in memory, never printed).
    pub fn load(path: &Path) -> Result<Self, AdapterError> {
        let content = std::fs::read_to_string(path)
            .map_err(|e| AdapterError::Io(format!("read env file {}: {e}", path.display())))?;
        Ok(Self::parse_str(&content))
    }

    /// Parse every entry from env-file text (used by tests).
    pub fn parse_str(content: &str) -> Self {
        let mut entries = BTreeMap::new();
        for line in content.lines() {
            if let Some((k, v)) = parse_env_line(line) {
                entries.insert(k, v);
            }
        }
        Self { entries }
    }

    /// Load only the selected keys, discarding all other values without
    /// storing them. Used by the live runner so only testnet credentials are
    /// ever retained.
    pub fn load_only(path: &Path, keys: &[&str]) -> Result<Self, AdapterError> {
        let content = std::fs::read_to_string(path)
            .map_err(|e| AdapterError::Io(format!("read env file {}: {e}", path.display())))?;
        Ok(Self::parse_only_str(&content, keys))
    }

    pub fn parse_only_str(content: &str, keys: &[&str]) -> Self {
        let mut entries = BTreeMap::new();
        for line in content.lines() {
            if let Some((k, v)) = parse_env_line(line) {
                if keys.contains(&k.as_str()) {
                    entries.insert(k, v);
                }
            }
        }
        Self { entries }
    }

    pub fn has(&self, key: &str) -> bool {
        self.entries.contains_key(key)
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.entries.get(key).map(|s| s.as_str())
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn names(&self) -> Vec<&str> {
        self.entries.keys().map(|s| s.as_str()).collect()
    }
}

// -------------------------------------------------------------------------
// Testnet credentials: redacted Debug, HMAC-SHA256 signing, no Serialize.
// -------------------------------------------------------------------------

#[derive(Clone)]
pub struct TestnetCredentials {
    api_key: String,
    api_secret: String,
}

impl fmt::Debug for TestnetCredentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "TestnetCredentials {{ api_key: <redacted>, api_secret: <redacted>, configured: {} }}",
            self.is_configured()
        )
    }
}

impl TestnetCredentials {
    pub fn from_env(env: &EnvFile) -> Result<Self, AdapterError> {
        Self::from_env_named(env, TESTNET_KEY_VAR, TESTNET_SECRET_VAR)
    }

    pub fn from_env_named(
        env: &EnvFile,
        key_var: &str,
        secret_var: &str,
    ) -> Result<Self, AdapterError> {
        let api_key = env
            .get(key_var)
            .filter(|v| !v.trim().is_empty())
            .ok_or_else(|| AdapterError::MissingEnv(key_var.to_string()))?
            .trim()
            .to_string();
        let api_secret = env
            .get(secret_var)
            .filter(|v| !v.trim().is_empty())
            .ok_or_else(|| AdapterError::MissingEnv(secret_var.to_string()))?
            .trim()
            .to_string();
        Ok(Self {
            api_key,
            api_secret,
        })
    }

    pub fn is_configured(&self) -> bool {
        !self.api_key.is_empty() && !self.api_secret.is_empty()
    }

    fn api_key(&self) -> &str {
        &self.api_key
    }

    /// HMAC-SHA256 hex signature over the exact query string.
    pub fn sign(&self, query: &str) -> String {
        let mut mac = Hmac::<Sha256>::new_from_slice(self.api_secret.as_bytes())
            .expect("HMAC accepts any key length");
        mac.update(query.as_bytes());
        hex::encode(mac.finalize().into_bytes())
    }
}

// -------------------------------------------------------------------------
// Transport
// -------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HttpResponse {
    pub status: u16,
    pub body: String,
}

pub trait HttpTransport {
    fn get(&self, url: &str, headers: &[(String, String)]) -> Result<HttpResponse, AdapterError>;
}

fn curl_quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Build a curl config document. The API key header is placed here and fed to
/// curl on stdin (`--config -`), never in argv or logs.
pub fn build_curl_config(url: &str, headers: &[(String, String)]) -> String {
    let mut cfg = String::new();
    cfg.push_str(&format!("url = {}\n", curl_quote(url)));
    for (k, v) in headers {
        cfg.push_str(&format!("header = {}\n", curl_quote(&format!("{k}: {v}"))));
    }
    cfg
}

fn parse_write_out(stdout: &str) -> Result<(u16, String), AdapterError> {
    let idx = stdout
        .rfind('\n')
        .ok_or_else(|| AdapterError::Transport("curl output missing status line".to_string()))?;
    let code_str = stdout[idx + 1..].trim();
    let status: u16 = code_str
        .parse()
        .map_err(|_| AdapterError::Transport("curl returned non-numeric status".to_string()))?;
    Ok((status, stdout[..idx].to_string()))
}

fn sanitize_stderr(stderr: &str) -> String {
    let line = stderr.lines().next().unwrap_or("").trim();
    line.chars().take(160).collect()
}

#[derive(Clone, Debug)]
pub struct CurlTransport {
    pub timeout_secs: u64,
}

impl Default for CurlTransport {
    fn default() -> Self {
        Self { timeout_secs: 20 }
    }
}

impl CurlTransport {
    pub fn new(timeout_secs: u64) -> Self {
        Self {
            timeout_secs: timeout_secs.max(1),
        }
    }
}

impl HttpTransport for CurlTransport {
    fn get(&self, url: &str, headers: &[(String, String)]) -> Result<HttpResponse, AdapterError> {
        let config = build_curl_config(url, headers);
        let mut cmd = Command::new("curl");
        cmd.arg("--silent")
            .arg("--show-error")
            .arg("--max-time")
            .arg(self.timeout_secs.to_string())
            .arg("--proto")
            .arg("=https")
            .arg("--write-out")
            .arg("\n%{http_code}")
            .arg("--config")
            .arg("-")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = cmd
            .spawn()
            .map_err(|e| AdapterError::Transport(format!("spawn curl: {e}")))?;
        {
            let mut stdin = child
                .stdin
                .take()
                .ok_or_else(|| AdapterError::Transport("curl stdin unavailable".to_string()))?;
            stdin
                .write_all(config.as_bytes())
                .map_err(|e| AdapterError::Transport(format!("write curl config: {e}")))?;
        }
        let output = child
            .wait_with_output()
            .map_err(|e| AdapterError::Transport(format!("wait curl: {e}")))?;
        if !output.status.success() {
            let code = output.status.code().unwrap_or(-1);
            let err = sanitize_stderr(&String::from_utf8_lossy(&output.stderr));
            return Err(AdapterError::Transport(format!(
                "curl exit={code} detail={err}"
            )));
        }
        let stdout = String::from_utf8_lossy(&output.stdout);
        let (status, body) = parse_write_out(&stdout)?;
        Ok(HttpResponse { status, body })
    }
}

// -------------------------------------------------------------------------
// Parsed domain types
// -------------------------------------------------------------------------

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct AccountSnapshot {
    pub account_type: String,
    pub can_trade: bool,
    pub can_withdraw: bool,
    pub maker_commission: f64,
    pub taker_commission: f64,
    pub funded_assets: usize,
    pub usdt_free: f64,
    pub usdt_locked: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct SymbolRules {
    pub symbol: String,
    pub status: String,
    pub base_asset: String,
    pub quote_asset: String,
    pub base_asset_precision: u32,
    pub quote_precision: u32,
    pub lot_step_size: f64,
    pub lot_min_qty: f64,
    pub lot_max_qty: f64,
    pub price_tick_size: f64,
    pub price_min: f64,
    pub price_max: f64,
    pub min_notional: f64,
    pub max_notional: Option<f64>,
    pub order_types: Vec<String>,
}

fn truncate(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

fn value_to_f64(v: &Value, ctx: &str) -> Result<f64, AdapterError> {
    let out = match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse::<f64>().ok(),
        _ => None,
    };
    match out {
        Some(x) if x.is_finite() => Ok(x),
        _ => Err(AdapterError::Parse(format!("{ctx}: invalid number"))),
    }
}

fn value_to_u64(v: &Value, ctx: &str) -> Result<u64, AdapterError> {
    match v {
        Value::Number(n) => n
            .as_u64()
            .ok_or_else(|| AdapterError::Parse(format!("{ctx}: invalid u64"))),
        Value::String(s) => s
            .trim()
            .parse::<u64>()
            .map_err(|_| AdapterError::Parse(format!("{ctx}: invalid u64"))),
        _ => Err(AdapterError::Parse(format!("{ctx}: invalid u64"))),
    }
}

fn validate_symbol(symbol: &str) -> Result<(), AdapterError> {
    if symbol.is_empty()
        || symbol.len() > 32
        || !symbol
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return Err(AdapterError::Config("invalid symbol".to_string()));
    }
    Ok(())
}

fn validate_interval(interval: &str) -> Result<(), AdapterError> {
    if interval.is_empty()
        || !interval
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        return Err(AdapterError::Config("invalid interval".to_string()));
    }
    Ok(())
}

// -------------------------------------------------------------------------
// Binance Spot Testnet read-only client (NO order placement methods)
// -------------------------------------------------------------------------

pub struct BinanceTestnetClient<T: HttpTransport> {
    transport: T,
    base_url: String,
    credentials: Option<TestnetCredentials>,
}

impl<T: HttpTransport> BinanceTestnetClient<T> {
    pub fn new(transport: T) -> Self {
        Self {
            transport,
            base_url: TESTNET_BASE_URL.to_string(),
            credentials: None,
        }
    }

    pub fn with_credentials(mut self, credentials: TestnetCredentials) -> Self {
        self.credentials = Some(credentials);
        self
    }

    pub fn with_base_url(mut self, base_url: &str) -> Self {
        self.base_url = base_url.trim_end_matches('/').to_string();
        self
    }

    pub fn has_credentials(&self) -> bool {
        self.credentials.is_some()
    }

    fn get_json(
        &self,
        path_and_query: &str,
        api_key_header: Option<&str>,
        context: &str,
    ) -> Result<Value, AdapterError> {
        let url = format!("{}{}", self.base_url, path_and_query);
        let mut headers: Vec<(String, String)> = Vec::new();
        if let Some(key) = api_key_header {
            headers.push(("X-MBX-APIKEY".to_string(), key.to_string()));
        }
        let resp = self.transport.get(&url, &headers)?;
        if !(200..300).contains(&resp.status) {
            if let Ok(v) = serde_json::from_str::<Value>(&resp.body) {
                if let (Some(code), Some(msg)) = (
                    v.get("code").and_then(|x| x.as_i64()),
                    v.get("msg").and_then(|x| x.as_str()),
                ) {
                    return Err(AdapterError::Api {
                        code,
                        msg: truncate(msg, 240),
                    });
                }
            }
            return Err(AdapterError::Http {
                status: resp.status,
                snippet: truncate(&resp.body, 240),
            });
        }
        serde_json::from_str::<Value>(&resp.body)
            .map_err(|e| AdapterError::Parse(format!("{context}: invalid json: {e}")))
    }

    pub fn ping(&self) -> Result<(), AdapterError> {
        self.get_json("/api/v3/ping", None, "ping")?;
        Ok(())
    }

    pub fn server_time_ms(&self) -> Result<u64, AdapterError> {
        let v = self.get_json("/api/v3/time", None, "server_time")?;
        let t = v
            .get("serverTime")
            .and_then(|x| x.as_u64())
            .ok_or_else(|| AdapterError::Parse("server_time: missing serverTime".to_string()))?;
        Ok(t)
    }

    pub fn symbol_rules(&self, symbol: &str) -> Result<SymbolRules, AdapterError> {
        validate_symbol(symbol)?;
        let path = format!("/api/v3/exchangeInfo?symbol={symbol}");
        let v = self.get_json(&path, None, "exchange_info")?;
        parse_symbol_rules(&v, symbol)
    }

    pub fn klines(
        &self,
        symbol: &str,
        interval: &str,
        limit: u32,
    ) -> Result<Vec<sbta_aras::Bar>, AdapterError> {
        validate_symbol(symbol)?;
        validate_interval(interval)?;
        if limit == 0 || limit > 1000 {
            return Err(AdapterError::Config(
                "klines limit must be 1..=1000".to_string(),
            ));
        }
        let path = format!("/api/v3/klines?symbol={symbol}&interval={interval}&limit={limit}");
        let v = self.get_json(&path, None, "klines")?;
        parse_klines(&v)
    }

    /// Signed read-only account snapshot. Uses `creds.sign` over the exact
    /// query string; the API secret never leaves this process.
    pub fn account(
        &self,
        timestamp_ms: u64,
        recv_window_ms: u64,
    ) -> Result<AccountSnapshot, AdapterError> {
        let creds = self
            .credentials
            .as_ref()
            .ok_or_else(|| AdapterError::MissingEnv("testnet credentials".to_string()))?;
        let query = format!(
            "recvWindow={}&timestamp={}",
            recv_window_ms.min(60_000),
            timestamp_ms
        );
        let signature = creds.sign(&query);
        let path = format!("/api/v3/account?{query}&signature={signature}");
        let v = self.get_json(&path, Some(creds.api_key()), "account")?;
        parse_account(&v)
    }
}

pub fn parse_account(v: &Value) -> Result<AccountSnapshot, AdapterError> {
    let account_type = v
        .get("accountType")
        .and_then(|x| x.as_str())
        .ok_or_else(|| AdapterError::Parse("account: missing accountType".to_string()))?
        .to_string();
    let can_trade = v
        .get("canTrade")
        .and_then(|x| x.as_bool())
        .ok_or_else(|| AdapterError::Parse("account: missing canTrade".to_string()))?;
    let can_withdraw = v
        .get("canWithdraw")
        .and_then(|x| x.as_bool())
        .ok_or_else(|| AdapterError::Parse("account: missing canWithdraw".to_string()))?;
    let rates = v
        .get("commissionRates")
        .ok_or_else(|| AdapterError::Parse("account: missing commissionRates".to_string()))?;
    let maker_commission = rates
        .get("maker")
        .map(|x| value_to_f64(x, "account.maker"))
        .transpose()?
        .unwrap_or(0.0);
    let taker_commission = rates
        .get("taker")
        .map(|x| value_to_f64(x, "account.taker"))
        .transpose()?
        .unwrap_or(0.0);
    let balances = v
        .get("balances")
        .and_then(|x| x.as_array())
        .ok_or_else(|| AdapterError::Parse("account: missing balances".to_string()))?;
    let mut funded_assets = 0usize;
    let mut usdt_free = 0.0;
    let mut usdt_locked = 0.0;
    for b in balances {
        let asset = b.get("asset").and_then(|x| x.as_str()).unwrap_or("");
        let free = b
            .get("free")
            .map(|x| value_to_f64(x, "account.free"))
            .transpose()?
            .unwrap_or(0.0);
        let locked = b
            .get("locked")
            .map(|x| value_to_f64(x, "account.locked"))
            .transpose()?
            .unwrap_or(0.0);
        if free + locked > 0.0 {
            funded_assets += 1;
        }
        if asset == "USDT" {
            usdt_free = free;
            usdt_locked = locked;
        }
    }
    Ok(AccountSnapshot {
        account_type,
        can_trade,
        can_withdraw,
        maker_commission,
        taker_commission,
        funded_assets,
        usdt_free,
        usdt_locked,
    })
}

pub fn parse_symbol_rules(v: &Value, symbol: &str) -> Result<SymbolRules, AdapterError> {
    let symbols = v
        .get("symbols")
        .and_then(|x| x.as_array())
        .ok_or_else(|| AdapterError::Parse("exchange_info: missing symbols".to_string()))?;
    let s = symbols
        .iter()
        .find(|x| x.get("symbol").and_then(|y| y.as_str()) == Some(symbol))
        .ok_or_else(|| AdapterError::Parse(format!("exchange_info: symbol not found")))?;
    let status = s
        .get("status")
        .and_then(|x| x.as_str())
        .unwrap_or("UNKNOWN")
        .to_string();
    let base_asset = s
        .get("baseAsset")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    let quote_asset = s
        .get("quoteAsset")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    let base_asset_precision = s
        .get("baseAssetPrecision")
        .and_then(|x| x.as_u64())
        .unwrap_or(0) as u32;
    let quote_precision = s
        .get("quotePrecision")
        .or_else(|| s.get("quoteAssetPrecision"))
        .and_then(|x| x.as_u64())
        .unwrap_or(0) as u32;
    let order_types = s
        .get("orderTypes")
        .and_then(|x| x.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str().map(|z| z.to_string()))
                .collect()
        })
        .unwrap_or_default();
    let mut rules = SymbolRules {
        symbol: symbol.to_string(),
        status,
        base_asset,
        quote_asset,
        base_asset_precision,
        quote_precision,
        lot_step_size: 0.0,
        lot_min_qty: 0.0,
        lot_max_qty: 0.0,
        price_tick_size: 0.0,
        price_min: 0.0,
        price_max: 0.0,
        min_notional: 0.0,
        max_notional: None,
        order_types,
    };
    let filters = s
        .get("filters")
        .and_then(|x| x.as_array())
        .ok_or_else(|| AdapterError::Parse("exchange_info: missing filters".to_string()))?;
    let mut min_notional_fallback: Option<f64> = None;
    let mut max_notional_fallback: Option<f64> = None;
    for f in filters {
        let ft = f.get("filterType").and_then(|x| x.as_str()).unwrap_or("");
        match ft {
            "LOT_SIZE" => {
                if let Some(x) = f.get("stepSize") {
                    rules.lot_step_size = value_to_f64(x, "LOT_SIZE.stepSize")?;
                }
                if let Some(x) = f.get("minQty") {
                    rules.lot_min_qty = value_to_f64(x, "LOT_SIZE.minQty")?;
                }
                if let Some(x) = f.get("maxQty") {
                    rules.lot_max_qty = value_to_f64(x, "LOT_SIZE.maxQty")?;
                }
            }
            "PRICE_FILTER" => {
                if let Some(x) = f.get("tickSize") {
                    rules.price_tick_size = value_to_f64(x, "PRICE_FILTER.tickSize")?;
                }
                if let Some(x) = f.get("minPrice") {
                    rules.price_min = value_to_f64(x, "PRICE_FILTER.minPrice")?;
                }
                if let Some(x) = f.get("maxPrice") {
                    rules.price_max = value_to_f64(x, "PRICE_FILTER.maxPrice")?;
                }
            }
            "NOTIONAL" => {
                if let Some(x) = f.get("minNotional") {
                    rules.min_notional = value_to_f64(x, "NOTIONAL.minNotional")?;
                }
                if let Some(x) = f.get("maxNotional") {
                    rules.max_notional =
                        Some(value_to_f64(x, "NOTIONAL.maxNotional")?);
                }
            }
            "MIN_NOTIONAL" => {
                if let Some(x) = f.get("minNotional") {
                    min_notional_fallback = Some(value_to_f64(x, "MIN_NOTIONAL.minNotional")?);
                }
                if let Some(x) = f.get("maxNotional") {
                    max_notional_fallback =
                        Some(value_to_f64(x, "MIN_NOTIONAL.maxNotional")?);
                }
            }
            _ => {}
        }
    }
    if rules.min_notional == 0.0 {
        if let Some(m) = min_notional_fallback {
            rules.min_notional = m;
        }
    }
    if rules.max_notional.is_none() {
        rules.max_notional = max_notional_fallback;
    }
    Ok(rules)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ExtendedKlineBar {
    pub open_time_ms: u64,
    pub close_time_ms: u64,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: f64,
    pub quote_volume: f64,
    pub trade_count: u64,
    pub taker_buy_base_volume: f64,
    pub taker_buy_quote_volume: f64,
}

impl ExtendedKlineBar {
    pub fn to_aras_bar(&self) -> sbta_aras::Bar {
        sbta_aras::Bar {
            open_time_ms: self.open_time_ms,
            close_time_ms: self.close_time_ms,
            open: self.open,
            high: self.high,
            low: self.low,
            close: self.close,
            volume: self.volume,
        }
    }
}

/// Parses Binance `/api/v3/klines` arrays including indices `8` (`trade_count`),
/// `9` (`taker_buy_base_volume`), and `10` (`taker_buy_quote_volume`) when present,
/// while remaining backward-compatible with 7-column test klines.
pub fn parse_extended_klines(v: &Value) -> Result<Vec<ExtendedKlineBar>, AdapterError> {
    let arr = v
        .as_array()
        .ok_or_else(|| AdapterError::Parse("klines: expected array".to_string()))?;
    let mut bars = Vec::with_capacity(arr.len());
    for (i, row) in arr.iter().enumerate() {
        let cols = row
            .as_array()
            .ok_or_else(|| AdapterError::Parse(format!("klines[{i}]: expected array")))?;
        if cols.len() < 7 {
            return Err(AdapterError::Parse(format!(
                "klines[{i}]: expected >=7 columns"
            )));
        }
        let open_time_ms = value_to_u64(&cols[0], "klines.openTime")?;
        let open = value_to_f64(&cols[1], "klines.open")?;
        let high = value_to_f64(&cols[2], "klines.high")?;
        let low = value_to_f64(&cols[3], "klines.low")?;
        let close = value_to_f64(&cols[4], "klines.close")?;
        let volume = value_to_f64(&cols[5], "klines.volume")?.max(0.0);
        let close_time_ms = value_to_u64(&cols[6], "klines.closeTime")?;
        let quote_volume = cols
            .get(7)
            .and_then(|x| value_to_f64(x, "klines.quoteVolume").ok())
            .filter(|q| *q >= 0.0)
            .unwrap_or(volume * close.max(0.0));
        let trade_count = cols
            .get(8)
            .and_then(|x| value_to_u64(x, "klines.tradeCount").ok())
            .unwrap_or(0);
        let taker_buy_base_volume = cols
            .get(9)
            .and_then(|x| value_to_f64(x, "klines.takerBuyBase").ok())
            .filter(|tb| *tb >= 0.0)
            .map(|tb| if volume > 0.0 { tb.min(volume) } else { tb })
            .unwrap_or(volume * 0.5);
        let taker_buy_quote_volume = cols
            .get(10)
            .and_then(|x| value_to_f64(x, "klines.takerBuyQuote").ok())
            .filter(|tq| *tq >= 0.0)
            .map(|tq| {
                if quote_volume > 0.0 {
                    tq.min(quote_volume)
                } else {
                    tq
                }
            })
            .unwrap_or(quote_volume * 0.5);

        bars.push(ExtendedKlineBar {
            open_time_ms,
            close_time_ms,
            open,
            high,
            low,
            close,
            volume,
            quote_volume,
            trade_count,
            taker_buy_base_volume,
            taker_buy_quote_volume,
        });
    }
    Ok(bars)
}

pub fn parse_klines(v: &Value) -> Result<Vec<sbta_aras::Bar>, AdapterError> {
    let ext = parse_extended_klines(v)?;
    Ok(ext.iter().map(ExtendedKlineBar::to_aras_bar).collect())
}

pub fn parse_book_ticker_value(
    v: &Value,
    default_symbol: &str,
) -> Result<BookTickerQuote, AdapterError> {
    let symbol = v
        .get("symbol")
        .and_then(Value::as_str)
        .unwrap_or(default_symbol)
        .trim()
        .to_ascii_uppercase();
    let bid_price = v
        .get("bidPrice")
        .ok_or_else(|| AdapterError::Parse("bookTicker: missing bidPrice".to_string()))
        .and_then(|x| value_to_f64(x, "bookTicker.bidPrice"))?;
    let ask_price = v
        .get("askPrice")
        .ok_or_else(|| AdapterError::Parse("bookTicker: missing askPrice".to_string()))
        .and_then(|x| value_to_f64(x, "bookTicker.askPrice"))?;
    if bid_price <= 0.0 || ask_price <= 0.0 || ask_price < bid_price {
        return Err(AdapterError::Parse(
            "bookTicker: invalid bid/ask prices".to_string(),
        ));
    }
    let bid_qty = v
        .get("bidQty")
        .and_then(|x| value_to_f64(x, "bookTicker.bidQty").ok())
        .unwrap_or(0.0)
        .max(0.0);
    let ask_qty = v
        .get("askQty")
        .and_then(|x| value_to_f64(x, "bookTicker.askQty").ok())
        .unwrap_or(0.0)
        .max(0.0);
    let mid_price = 0.5 * (bid_price + ask_price);
    let spread_bps = if mid_price > 0.0 {
        (((ask_price - bid_price) / mid_price) * 10_000.0).max(0.0)
    } else {
        0.0
    };
    let tot_qty = bid_qty + ask_qty;
    let orderbook_imbalance = if tot_qty > 1e-12 {
        ((bid_qty - ask_qty) / tot_qty).clamp(-1.0, 1.0)
    } else {
        0.0
    };
    Ok(BookTickerQuote {
        symbol,
        bid_price,
        bid_qty,
        ask_price,
        ask_qty,
        mid_price,
        spread_bps,
        orderbook_imbalance,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex};

    #[test]
    fn env_file_parses_and_redacts_values() {
        let env = EnvFile::parse_str(
            "# comment\nA=one\nB = 'two words'\nexport C=\"three=four\"\nEMPTY=\n",
        );
        assert_eq!(env.len(), 4);
        assert_eq!(env.get("A"), Some("one"));
        assert_eq!(env.get("B"), Some("two words"));
        assert_eq!(env.get("C"), Some("three=four"));
        assert_eq!(env.get("EMPTY"), Some(""));
        let dbg = format!("{env:?}");
        assert!(dbg.contains("redacted 4 keys"));
        assert!(!dbg.contains("one"));
        assert!(!dbg.contains("two words"));
        assert!(!dbg.contains("three=four"));

        let only = EnvFile::parse_only_str("A=secretA\nB=secretB\nC=secretC\n", &["B"]);
        assert_eq!(only.len(), 1);
        assert!(only.has("B"));
        assert!(!only.has("A"));
        assert!(!only.has("C"));
        assert_eq!(only.get("B"), Some("secretB"));
    }

    #[test]
    fn credentials_debug_is_redacted_and_signing_is_hmac_sha256() {
        let env = EnvFile::parse_str("K=mykey123\nS=mysecret456\n");
        let creds = TestnetCredentials::from_env_named(&env, "K", "S").unwrap();
        let dbg = format!("{creds:?}");
        assert!(dbg.contains("redacted"));
        assert!(!dbg.contains("mykey123"));
        assert!(!dbg.contains("mysecret456"));
        let sig = creds.sign("recvWindow=5000&timestamp=1700000000000");
        assert_eq!(sig.len(), 64);
        assert!(sig.chars().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(sig, creds.sign("recvWindow=5000&timestamp=1700000000000"));
        assert_ne!(sig, creds.sign("recvWindow=5000&timestamp=1700000000001"));
        let missing = TestnetCredentials::from_env_named(&EnvFile::parse_str("K=x\n"), "K", "S");
        assert!(matches!(missing, Err(AdapterError::MissingEnv(_))));
    }

    #[test]
    fn curl_config_escapes_and_keeps_header_out_of_argv_shape() {
        let cfg = build_curl_config(
            "https://example.test/api?x=1&y=2",
            &[(
                "X-MBX-APIKEY".to_string(),
                "key-a\"b\\c".to_string(),
            )],
        );
        assert!(cfg.contains("url = \"https://example.test/api?x=1&y=2\""));
        assert!(cfg.contains("header = \"X-MBX-APIKEY: key-a\\\"b\\\\c\""));
        assert!(!cfg.contains("--config"));
    }

    #[derive(Clone)]
    struct MockTransport {
        responses: Arc<Mutex<VecDeque<Result<HttpResponse, AdapterError>>>>,
        recorded: Arc<Mutex<Vec<(String, Vec<(String, String)>)>>>,
    }

    impl MockTransport {
        fn new(responses: Vec<Result<HttpResponse, AdapterError>>) -> Self {
            Self {
                responses: Arc::new(Mutex::new(responses.into())),
                recorded: Arc::new(Mutex::new(Vec::new())),
            }
        }
        fn recorded(&self) -> Vec<(String, Vec<(String, String)>)> {
            self.recorded.lock().unwrap().clone()
        }
    }

    impl HttpTransport for MockTransport {
        fn get(
            &self,
            url: &str,
            headers: &[(String, String)],
        ) -> Result<HttpResponse, AdapterError> {
            self.recorded
                .lock()
                .unwrap()
                .push((url.to_string(), headers.to_vec()));
            self.responses
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or_else(|| Err(AdapterError::Transport("no scripted response".into())))
        }
    }

    fn ok(body: &str) -> Result<HttpResponse, AdapterError> {
        Ok(HttpResponse {
            status: 200,
            body: body.to_string(),
        })
    }

    #[test]
    fn signed_account_read_puts_hmac_in_query_and_key_in_header() {
        let env = EnvFile::parse_str("K=key-abc\nS=sec-xyz\n");
        let creds = TestnetCredentials::from_env_named(&env, "K", "S").unwrap();
        let account_json = r#"{
            "accountType":"SPOT","canTrade":true,"canWithdraw":true,
            "commissionRates":{"maker":"0.00000000","taker":"0.00000000"},
            "balances":[
                {"asset":"BTC","free":"0.10000000","locked":"0.00000000"},
                {"asset":"USDT","free":"273056.52831210","locked":"0.00000000"},
                {"asset":"XYZ","free":"0.00000000","locked":"0.00000000"}
            ]
        }"#;
        let mock = MockTransport::new(vec![ok(account_json)]);
        let client = BinanceTestnetClient::new(mock.clone()).with_credentials(creds.clone());
        let snap = client.account(1_700_000_000_000, 5_000).unwrap();
        assert_eq!(snap.account_type, "SPOT");
        assert!(snap.can_trade && snap.can_withdraw);
        assert_eq!(snap.funded_assets, 2);
        assert!((snap.usdt_free - 273056.52831210).abs() < 1e-6);
        let reqs = mock.recorded();
        assert_eq!(reqs.len(), 1);
        let (url, headers) = &reqs[0];
        assert!(url.starts_with("https://testnet.binance.vision/api/v3/account?"));
        let expected_sig = creds.sign("recvWindow=5000&timestamp=1700000000000");
        assert!(url.contains(&format!("recvWindow=5000&timestamp=1700000000000&signature={expected_sig}")));
        assert_eq!(headers.len(), 1);
        assert_eq!(headers[0].0, "X-MBX-APIKEY");
        assert_eq!(headers[0].1, "key-abc");
        // Signature and secret never leak into Debug of response/error types.
        assert!(!format!("{snap:?}").contains("key-abc"));
        assert!(!format!("{snap:?}").contains("sec-xyz"));
    }

    #[test]
    fn api_and_http_errors_are_mapped_without_secret_material() {
        let mock = MockTransport::new(vec![Ok(HttpResponse {
            status: 400,
            body: r#"{"code":-2015,"msg":"Invalid API-key, IP, or permissions for action."}"#
                .to_string(),
        })]);
        let env = EnvFile::parse_str("K=key-abc\nS=sec-xyz\n");
        let creds = TestnetCredentials::from_env_named(&env, "K", "S").unwrap();
        let client = BinanceTestnetClient::new(mock).with_credentials(creds);
        let err = client.account(123, 5000).unwrap_err();
        match &err {
            AdapterError::Api { code, msg } => {
                assert_eq!(*code, -2015);
                assert!(msg.contains("Invalid API-key"));
            }
            other => panic!("unexpected error {other:?}"),
        }
        let text = format!("{err}");
        assert!(!text.contains("key-abc"));
        assert!(!text.contains("sec-xyz"));
        assert!(!text.contains("signature="));

        let mock2 = MockTransport::new(vec![Ok(HttpResponse {
            status: 502,
            body: "bad gateway".to_string(),
        })]);
        let client2 = BinanceTestnetClient::new(mock2);
        let err2 = client2.ping().unwrap_err();
        assert!(matches!(err2, AdapterError::Http { status: 502, .. }));
    }

    #[test]
    fn public_endpoints_parse_time_rules_and_klines() {
        let rules_json = r#"{
            "symbols":[{
                "symbol":"BTCUSDT","status":"TRADING","baseAsset":"BTC","quoteAsset":"USDT",
                "baseAssetPrecision":8,"quotePrecision":8,"quoteAssetPrecision":8,
                "orderTypes":["LIMIT","MARKET"],
                "filters":[
                    {"filterType":"LOT_SIZE","minQty":"0.00001000","maxQty":"9000.00000000","stepSize":"0.00001000"},
                    {"filterType":"PRICE_FILTER","minPrice":"0.01000000","maxPrice":"1000000.00000000","tickSize":"0.01000000"},
                    {"filterType":"NOTIONAL","minNotional":"5.00000000","maxNotional":"9000000.00000000"}
                ]
            }]
        }"#;
        let klines_json = r#"[
            [1700000000000,"100.0","101.5","99.5","101.0","123.45",1700000059999,"12500.0",42,"60.0","6000.0","0"],
            [1700000060000,"101.0","102.0","100.5","101.8","200.0",1700000119999,"20200.0",50,"100.0","10000.0","0"]
        ]"#;
        let mock = MockTransport::new(vec![
            ok(r#"{"serverTime":1700000123456}"#),
            ok(r#"{}"#),
            ok(rules_json),
            ok(klines_json),
        ]);
        let client = BinanceTestnetClient::new(mock.clone());
        assert_eq!(client.server_time_ms().unwrap(), 1700000123456);
        client.ping().unwrap();
        let rules = client.symbol_rules("BTCUSDT").unwrap();
        assert_eq!(rules.status, "TRADING");
        assert_eq!(rules.base_asset, "BTC");
        assert_eq!(rules.quote_asset, "USDT");
        assert!((rules.lot_step_size - 0.00001).abs() < 1e-12);
        assert!((rules.price_tick_size - 0.01).abs() < 1e-12);
        assert!((rules.min_notional - 5.0).abs() < 1e-9);
        assert_eq!(rules.max_notional, Some(9_000_000.0));
        let bars = client.klines("BTCUSDT", "1m", 2).unwrap();
        assert_eq!(bars.len(), 2);
        assert_eq!(bars[0].open_time_ms, 1700000000000);
        assert_eq!(bars[0].close_time_ms, 1700000059999);
        assert_eq!(bars[0].close, 101.0);
        assert_eq!(bars[1].volume, 200.0);
        let reqs = mock.recorded();
        assert_eq!(reqs[0].0, "https://testnet.binance.vision/api/v3/time");
        assert_eq!(reqs[1].0, "https://testnet.binance.vision/api/v3/ping");
        assert_eq!(
            reqs[2].0,
            "https://testnet.binance.vision/api/v3/exchangeInfo?symbol=BTCUSDT"
        );
        assert_eq!(
            reqs[3].0,
            "https://testnet.binance.vision/api/v3/klines?symbol=BTCUSDT&interval=1m&limit=2"
        );
        assert!(reqs.iter().all(|(_, h)| h.is_empty()));
    }

    #[test]
    fn rejects_invalid_inputs_and_missing_credentials() {
        let mock = MockTransport::new(vec![]);
        let client = BinanceTestnetClient::new(mock);
        assert!(client.klines("BTCUSDT", "1m", 0).is_err());
        assert!(client.klines("BTCUSDT", "1m", 1001).is_err());
        assert!(client.klines("../bad", "1m", 2).is_err());
        assert!(client.symbol_rules("A B").is_err());
        let err = client.account(1, 5000).unwrap_err();
        assert!(matches!(err, AdapterError::MissingEnv(_)));
        assert!(!format!("{err}").contains("secret"));
    }
}
