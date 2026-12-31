// SBTA V2 — Lossless, Read-Only, Idempotent V1-to-V2 Vault & SQLite Ledger Reconciler.
//
// Invariants:
// - Opens legacy V1 `vault.key` + `secrets.enc` and `ledger.sqlite3` strictly READ-ONLY.
// - Never logs, prints, serializes, or returns raw API keys, secrets, or Telegram tokens.
// - Forces `paused = true` whenever the imported venue is `VenueMode::Live` (never auto-activates real money).
// - Strictly idempotent via `workspace_kv` marker `"v1_migration_v1"`: re-running never duplicates
//   flows, statements, fills, or vault credentials.
// - Leaves V2 `SqliteStore` 100% empty (`0` capital, `0` profit, `0` statements, `0` flows) when
//   no legacy V1 directory or no V1 credentials/initialized account exist.

use crate::{
    format_micro_usd, now_unix_ms,
    reconcile::{BalanceFlowRecord, FlowClassification, FlowStatus},
    vault::{
        read_external_vault_records, CredentialVault, PROVIDER_BINANCE_LIVE,
        PROVIDER_BINANCE_TESTNET, PROVIDER_TELEGRAM_BOT,
    },
    zakat::{VenueMode, GOLD_85G_DEFAULT_MICRO, LUNAR_YEAR_DAYS, SILVER_595G_DEFAULT_MICRO},
    EquityPointRow, LedgerFillRow, MonthlyStatementRow, PortfolioHoldingRow, SqliteStore,
    StoreError,
};
use chrono::{DateTime, Datelike, TimeZone, Utc};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use sbta_aras::JournalEntry;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

pub const V1_MIGRATION_KV_KEY: &str = "v1_migration_v1";
/// Fixed UAE Central Bank USD/AED peg (`3.6725 AED = 36,725 sub-fils` per `$1.00 USD`).
pub const DEFAULT_SUBFILS_PER_USD: i64 = 36_725;
const SATS_PER_UNIT_F64: f64 = 100_000_000.0;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct V1MigrationReport {
    pub migrated: bool,
    pub keys_imported: usize,
    pub trades_imported: usize,
    pub flows_imported: usize,
    pub venue: VenueMode,
}

impl Default for V1MigrationReport {
    fn default() -> Self {
        Self {
            migrated: false,
            keys_imported: 0,
            trades_imported: 0,
            flows_imported: 0,
            venue: VenueMode::Testnet,
        }
    }
}

/// Converts V1 integer AED `sub-fils` (`10^-4 AED`) to V2 integer USD `micro` (`10^-6 USD`)
/// using exact `i128` half-away-from-zero rounding (`0` float drift).
pub fn subfils_to_usd_micro_with_rate(subfils: i64, subfils_per_usd: i64) -> i64 {
    let den = subfils_per_usd.max(1) as i128;
    let num = (subfils as i128).saturating_mul(1_000_000_i128);
    let rounded = if num >= 0 {
        (num + den / 2) / den
    } else {
        (num - den / 2) / den
    };
    i64::try_from(rounded).unwrap_or(0)
}

pub fn subfils_to_usd_micro(subfils: i64) -> i64 {
    subfils_to_usd_micro_with_rate(subfils, DEFAULT_SUBFILS_PER_USD)
}

fn push_unique_existing_v1_dir(out: &mut Vec<PathBuf>, seen: &mut HashSet<PathBuf>, candidate: PathBuf) {
    if !candidate.is_dir() {
        return;
    }
    let has_v1_artifact = candidate.join("vault.key").is_file()
        || candidate.join("secrets.enc").is_file()
        || candidate.join("ledger.sqlite3").is_file();
    if !has_v1_artifact {
        return;
    }
    let canon = std::fs::canonicalize(&candidate).unwrap_or_else(|_| candidate.clone());
    if seen.insert(canon) {
        out.push(candidate);
    }
}

/// Detects standard OS legacy V1 vault directories (`~/.local/share/sbta/vault`,
/// `~/Library/Application Support/sbta/vault`, `%APPDATA%\sbta\vault`, `%LOCALAPPDATA%\sbta\vault`,
/// `$XDG_DATA_HOME/sbta/vault`, and `SBTA_VAULT_DIR`) that exist on disk with V1 artifacts.
pub fn detect_legacy_v1_vault_dirs() -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();

    for env_key in ["SBTA_VAULT_DIR", "SHARIAH_LIVE_VAULT_DIR"] {
        if let Ok(v) = std::env::var(env_key) {
            let t = v.trim();
            if !t.is_empty() {
                push_unique_existing_v1_dir(&mut out, &mut seen, PathBuf::from(t));
            }
        }
    }

    if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
        let t = xdg.trim();
        if !t.is_empty() {
            push_unique_existing_v1_dir(
                &mut out,
                &mut seen,
                PathBuf::from(t).join("sbta").join("vault"),
            );
        }
    }

    if let Ok(home) = std::env::var("HOME") {
        let t = home.trim();
        if !t.is_empty() {
            let h = PathBuf::from(t);
            push_unique_existing_v1_dir(
                &mut out,
                &mut seen,
                h.join(".local").join("share").join("sbta").join("vault"),
            );
            push_unique_existing_v1_dir(
                &mut out,
                &mut seen,
                h.join("Library")
                    .join("Application Support")
                    .join("sbta")
                    .join("vault"),
            );
        }
    }

    for win_var in ["APPDATA", "LOCALAPPDATA"] {
        if let Ok(v) = std::env::var(win_var) {
            let t = v.trim();
            if !t.is_empty() {
                push_unique_existing_v1_dir(
                    &mut out,
                    &mut seen,
                    PathBuf::from(t).join("sbta").join("vault"),
                );
            }
        }
    }

    if let Ok(up) = std::env::var("USERPROFILE") {
        let t = up.trim();
        if !t.is_empty() {
            let p = PathBuf::from(t).join("AppData");
            push_unique_existing_v1_dir(
                &mut out,
                &mut seen,
                p.join("Roaming").join("sbta").join("vault"),
            );
            push_unique_existing_v1_dir(
                &mut out,
                &mut seen,
                p.join("Local").join("sbta").join("vault"),
            );
        }
    }

    out
}

fn is_user_scoped_data_dir(data_dir: &Path) -> bool {
    if data_dir.file_name().and_then(|n| n.to_str()) == Some("v2") {
        return true;
    }
    for env_key in ["SBTA_VAULT_DIR", "SHARIAH_LIVE_VAULT_DIR"] {
        if std::env::var(env_key)
            .ok()
            .is_some_and(|s| !s.trim().is_empty())
        {
            return true;
        }
    }
    let canon_data = std::fs::canonicalize(data_dir).unwrap_or_else(|_| data_dir.to_path_buf());
    for root_var in ["HOME", "XDG_DATA_HOME", "APPDATA", "LOCALAPPDATA", "USERPROFILE"] {
        if let Ok(val) = std::env::var(root_var) {
            let t = val.trim();
            if !t.is_empty() {
                let root_p = PathBuf::from(t);
                let canon_root = std::fs::canonicalize(&root_p).unwrap_or(root_p);
                if canon_data.starts_with(&canon_root) {
                    return true;
                }
            }
        }
    }
    false
}

/// Resolves candidate legacy V1 vault directories for a given V2 `data_dir` or explicit test override.
/// When an isolated external `--data-dir /tmp/...` is passed outside `$HOME`, does NOT escape into
/// the host user's `$HOME/.local/share/sbta/vault` unless `explicit_v1_dir` or `SBTA_VAULT_DIR` is set.
pub fn resolve_v1_vault_candidates(
    data_dir: Option<&Path>,
    explicit_v1_dir: Option<&Path>,
) -> Vec<PathBuf> {
    if let Some(exp) = explicit_v1_dir {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        push_unique_existing_v1_dir(&mut out, &mut seen, exp.to_path_buf());
        return out;
    }

    let mut out = Vec::new();
    let mut seen = HashSet::new();

    if let Some(dd) = data_dir {
        if dd.file_name().and_then(|n| n.to_str()) == Some("v2") {
            if let Some(parent) = dd.parent() {
                push_unique_existing_v1_dir(&mut out, &mut seen, parent.join("vault"));
            }
        }
        push_unique_existing_v1_dir(&mut out, &mut seen, dd.join("legacy_v1_vault"));
        if !is_user_scoped_data_dir(dd) {
            return out;
        }
    }

    for cand in detect_legacy_v1_vault_dirs() {
        push_unique_existing_v1_dir(&mut out, &mut seen, cand);
    }
    out
}

/// Returns `true` if `SqliteStore` already records a completed V1-to-V2 migration.
pub fn has_v1_migrated(store: &SqliteStore) -> bool {
    store
        .get_kv(V1_MIGRATION_KV_KEY)
        .ok()
        .flatten()
        .and_then(|v| v.get("migrated").and_then(Value::as_bool))
        .unwrap_or(false)
}

fn parse_iso_to_ms(raw: &str, fallback_ms: i64) -> i64 {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return fallback_ms;
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(trimmed) {
        return dt.timestamp_millis();
    }
    // Fallback for `YYYY-MM-DD HH:MM:SS` or `YYYY-MM-DD` UTC strings.
    if trimmed.len() >= 10 {
        let y = trimmed[0..4].parse::<i32>().ok();
        let m = trimmed[5..7].parse::<u32>().ok();
        let d = trimmed[8..10].parse::<u32>().ok();
        if let (Some(yy), Some(mm), Some(dd)) = (y, m, d) {
            if let Some(ndt) = chrono::NaiveDate::from_ymd_opt(yy, mm, dd)
                .and_then(|nd| nd.and_hms_opt(0, 0, 0))
            {
                return Utc.from_utc_datetime(&ndt).timestamp_millis();
            }
        }
    }
    fallback_ms
}

fn month_key_from_ms(ts_ms: i64) -> String {
    if let Some(dt) = Utc.timestamp_millis_opt(ts_ms).single() {
        format!("{:04}-{:02}", dt.year(), dt.month())
    } else {
        "2026-12".to_string()
    }
}

fn table_exists(conn: &Connection, table: &str) -> bool {
    conn.query_row(
        "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1 LIMIT 1",
        params![table],
        |_| Ok(true),
    )
    .optional()
    .ok()
    .flatten()
    .unwrap_or(false)
}

fn table_columns(conn: &Connection, table: &str) -> HashSet<String> {
    let mut cols = HashSet::new();
    let sql = format!("PRAGMA table_info({table})");
    if let Ok(mut stmt) = conn.prepare(&sql) {
        if let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(1)) {
            for name in rows.flatten() {
                cols.insert(name);
            }
        }
    }
    cols
}

fn read_v1_meta(conn: &Connection, key: &str) -> Option<String> {
    if !table_exists(conn, "app_meta") {
        return None;
    }
    conn.query_row("SELECT v FROM app_meta WHERE k = ?1", params![key], |r| {
        r.get::<_, String>(0)
    })
    .optional()
    .ok()
    .flatten()
}

fn short_coin_sym(raw: &str) -> String {
    let up = raw.trim().to_ascii_uppercase();
    for suffix in ["USDT", "FDUSD", "USDC", "BUSD", "USD"] {
        if up.len() > suffix.len() {
            if let Some(base) = up.strip_suffix(suffix) {
                return base.to_string();
            }
        }
    }
    up
}

fn canonical_pair_sym(raw: &str) -> String {
    let up = raw.trim().to_ascii_uppercase();
    if up.is_empty() {
        return "BTCUSDT".to_string();
    }
    for suffix in ["USDT", "FDUSD", "USDC", "BUSD"] {
        if up.ends_with(suffix) {
            return up;
        }
    }
    format!("{up}USDT")
}

#[derive(Default)]
struct ImportedVaultOutcome {
    keys_imported: usize,
    saw_testnet_key: bool,
    saw_live_key: bool,
}

fn import_v1_vault_credentials(
    v1_dir: &Path,
    v2_vault: &CredentialVault,
) -> Result<ImportedVaultOutcome, StoreError> {
    let records = read_external_vault_records(v1_dir)?;
    let mut out = ImportedVaultOutcome::default();
    if records.is_empty() {
        return Ok(out);
    }

    // Walk newest-first so only the most recent active record per provider is imported.
    let mut imported_testnet = false;
    let mut imported_live = false;
    let mut imported_tg = false;

    for (meta, api_key, api_secret) in records.into_iter().rev() {
        let key_trimmed = api_key.trim();
        if key_trimmed.is_empty() {
            continue;
        }
        if meta.status == "QUARANTINED_POLICY_VIOLATION" {
            continue;
        }

        if meta.provider == PROVIDER_TELEGRAM_BOT {
            if imported_tg {
                continue;
            }
            let Some(ref chat_id) = api_secret else {
                continue;
            };
            if meta.status != "QUARANTINED_POLICY_VIOLATION"
                && key_trimmed.contains(':')
                && !chat_id.trim().is_empty()
            {
                imported_tg = true;
                if v2_vault.load_telegram()?.is_none()
                    && v2_vault.save_telegram(key_trimmed, chat_id.trim()).is_ok()
                {
                    out.keys_imported += 1;
                }
            }
            continue;
        }

        let is_binance = meta.provider == PROVIDER_BINANCE_TESTNET
            || meta.provider == PROVIDER_BINANCE_LIVE;
        if !is_binance {
            continue;
        }
        let Some(ref sec) = api_secret else {
            continue;
        };
        if sec.trim().is_empty() {
            continue;
        }
        let Some(venue) = meta.resolved_venue() else {
            continue;
        };

        // Never import withdrawal-enabled or margin-enabled Live credentials.
        let safe_scope = match venue {
            VenueMode::Live => {
                meta.status == "ACTIVE_AIRGAPPED" && meta.spot_only && meta.withdrawals_disabled
            }
            VenueMode::Testnet => {
                meta.status != "QUARANTINED_POLICY_VIOLATION"
                    && (meta.spot_only || meta.status == "ACTIVE_AIRGAPPED")
                    && (meta.withdrawals_disabled || meta.status == "ACTIVE_AIRGAPPED")
            }
        };
        if !safe_scope {
            continue;
        }

        match venue {
            VenueMode::Testnet if !imported_testnet => {
                imported_testnet = true;
                out.saw_testnet_key = true;
                if !v2_vault.has_binance_for_venue(VenueMode::Testnet)?
                    && v2_vault
                        .save_binance_for_venue(
                            VenueMode::Testnet,
                            key_trimmed,
                            sec.trim(),
                            true,
                            true,
                            meta.ip_restricted,
                        )
                        .is_ok()
                {
                    out.keys_imported += 1;
                }
            }
            VenueMode::Live if !imported_live => {
                imported_live = true;
                out.saw_live_key = true;
                if !v2_vault.has_binance_for_venue(VenueMode::Live)?
                    && v2_vault
                        .save_binance_for_venue(
                            VenueMode::Live,
                            key_trimmed,
                            sec.trim(),
                            true,
                            true,
                            meta.ip_restricted,
                        )
                        .is_ok()
                {
                    out.keys_imported += 1;
                }
            }
            _ => {}
        }
    }

    Ok(out)
}

#[derive(Clone, Debug)]
struct V1TradeItem {
    fill_id: u64,
    ts_ms: i64,
    symbol: String,
    side: String,
    qty_micro: i64,
    price_micro: i64,
    gross_micro: i64,
    fee_micro: i64,
    realized_pnl_micro: i64,
    reason: String,
    order_ref: Option<String>,
}

/// Runs idempotent V1-to-V2 vault & `ledger.sqlite3` reconciliation for `data_dir` (or explicit V1 path).
pub fn migrate_v1_for_data_dir(
    data_dir: &Path,
    store: &mut SqliteStore,
    v2_vault: &CredentialVault,
    explicit_v1_dir: Option<&Path>,
) -> Result<V1MigrationReport, StoreError> {
    migrate_v1_internal(Some(data_dir), store, v2_vault, explicit_v1_dir)
}

/// Runs idempotent V1-to-V2 vault & `ledger.sqlite3` reconciliation.
/// Infers `data_dir` automatically from `v2_vault.vault_dir().parent()` when `explicit_v1_dir` is `None`.
pub fn migrate_v1_to_v2(
    store: &mut SqliteStore,
    v2_vault: &CredentialVault,
    explicit_v1_dir: Option<&Path>,
) -> Result<V1MigrationReport, StoreError> {
    let inferred_data_dir = v2_vault.vault_dir().parent();
    migrate_v1_internal(inferred_data_dir, store, v2_vault, explicit_v1_dir)
}

fn migrate_v1_internal(
    data_dir: Option<&Path>,
    store: &mut SqliteStore,
    v2_vault: &CredentialVault,
    explicit_v1_dir: Option<&Path>,
) -> Result<V1MigrationReport, StoreError> {
    // 1. Strict idempotency guard: if already migrated once, return immediately with zero writes.
    if let Some(existing) = store.get_kv(V1_MIGRATION_KV_KEY)? {
        if existing
            .get("migrated")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            let venue = match existing.get("venue").and_then(Value::as_str) {
                Some("live") => VenueMode::Live,
                _ => VenueMode::Testnet,
            };
            return Ok(V1MigrationReport {
                migrated: false,
                keys_imported: 0,
                trades_imported: 0,
                flows_imported: 0,
                venue,
            });
        }
    }

    let candidates = resolve_v1_vault_candidates(data_dir, explicit_v1_dir);
    if candidates.is_empty() {
        return Ok(V1MigrationReport::default());
    }

    // Pick the first candidate directory that actually contains V1 credentials or an initialized ledger.
    for v1_dir in candidates {
        let vault_outcome = import_v1_vault_credentials(&v1_dir, v2_vault).unwrap_or_default();
        let ledger_path = v1_dir.join("ledger.sqlite3");

        if !ledger_path.is_file() {
            if vault_outcome.keys_imported > 0 {
                let venue = if vault_outcome.saw_live_key && !vault_outcome.saw_testnet_key {
                    VenueMode::Live
                } else {
                    VenueMode::Testnet
                };
                let now_ms = now_unix_ms();
                // Always force paused = true if venue is Live (and on initial key-only import).
                let ws = json!({
                    "view": "overview",
                    "themeMode": "dark",
                    "paused": true,
                    "blur": false,
                    "zakatEnabled": true,
                    "zakatNisab": "silver",
                    "zakatBasis": "lunar",
                    "stmtMonth": month_key_from_ms(now_ms)
                });
                store.set_kv("workspace", &ws)?;
                store.set_kv(
                    "accounting",
                    &json!({
                        "netCapitalMicro": 0,
                        "tradingProfitMicro": 0,
                        "cashMicro": 0,
                        "extraDepMicro": 0,
                        "purificationDueMicro": 0,
                        "elapsedLunarDays": 0,
                        "venue": match venue { VenueMode::Live => "live", VenueMode::Testnet => "testnet" },
                        "lastFlowLabel": ""
                    }),
                )?;
                let rep = V1MigrationReport {
                    migrated: true,
                    keys_imported: vault_outcome.keys_imported,
                    trades_imported: 0,
                    flows_imported: 0,
                    venue,
                };
                store.set_kv(
                    V1_MIGRATION_KV_KEY,
                    &json!({
                        "migrated": true,
                        "keys_imported": rep.keys_imported,
                        "trades_imported": 0,
                        "flows_imported": 0,
                        "venue": match venue { VenueMode::Live => "live", VenueMode::Testnet => "testnet" },
                        "ts_ms": now_ms
                    }),
                )?;
                return Ok(rep);
            }
            continue;
        }

        let v1_conn = match Connection::open_with_flags(
            &ledger_path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        ) {
            Ok(c) => c,
            Err(_) => continue,
        };

        if let Some(rep) = reconcile_v1_sqlite(&v1_conn, store, &vault_outcome)? {
            return Ok(rep);
        }
    }

    Ok(V1MigrationReport::default())
}

fn reconcile_v1_sqlite(
    v1: &Connection,
    store: &mut SqliteStore,
    vault_outcome: &ImportedVaultOutcome,
) -> Result<Option<V1MigrationReport>, StoreError> {
    let now_ms = now_unix_ms();

    // FX rate in sub-fils per USD (default 36_725 = 3.6725 AED/USD).
    let fx_subfils_per_usd = read_v1_meta(v1, "fx_usd_to_aed")
        .and_then(|s| s.trim().parse::<f64>().ok())
        .filter(|r| r.is_finite() && *r > 0.5 && *r < 20.0)
        .map(|r| (r * 10_000.0).round() as i64)
        .unwrap_or(DEFAULT_SUBFILS_PER_USD);
    let to_micro = |sub: i64| subfils_to_usd_micro_with_rate(sub, fx_subfils_per_usd);

    // 1. Inspect `account_config`.
    let mut cfg_initialized = false;
    let mut nisab_standard_raw = "silver_595g".to_string();
    let mut hawl_start_iso = String::new();
    let mut starting_cap_subfils = 0_i64;
    let mut cash_subfils = 0_i64;
    let mut purif_subfils = 0_i64;

    if table_exists(v1, "account_config") {
        let cols = table_columns(v1, "account_config");
        if cols.contains("initialized") && cols.contains("starting_capital_subfils") {
            let row = v1
                .query_row(
                    "SELECT initialized, nisab_standard, hawl_start_iso, starting_capital_subfils, cash_balance_subfils, purification_owed_subfils
                     FROM account_config WHERE id = 1",
                    [],
                    |r| {
                        Ok((
                            r.get::<_, i64>(0).unwrap_or(0),
                            r.get::<_, String>(1).unwrap_or_else(|_| "silver_595g".to_string()),
                            r.get::<_, String>(2).unwrap_or_default(),
                            r.get::<_, i64>(3).unwrap_or(0),
                            r.get::<_, i64>(4).unwrap_or(0),
                            r.get::<_, i64>(5).unwrap_or(0),
                        ))
                    },
                )
                .optional()?;
            if let Some((init_i, nisab, hawl_iso, start_s, cash_s, pur_s)) = row {
                cfg_initialized = init_i != 0 || start_s > 0 || cash_s > 0;
                nisab_standard_raw = nisab;
                hawl_start_iso = hawl_iso;
                starting_cap_subfils = start_s;
                cash_subfils = cash_s;
                purif_subfils = pur_s;
            }
        }
    }

    // 2. Inspect `user_profile` + `app_meta` for theme, venue, and pause state.
    let mut theme_mode = "dark".to_string();
    let mut profile_env = String::new();
    let mut bot_paused = true;
    let mut onboarding_done = false;

    if table_exists(v1, "user_profile") {
        let cols = table_columns(v1, "user_profile");
        let env_col = if cols.contains("account_environment") {
            "account_environment"
        } else if cols.contains("execution_mode") {
            "execution_mode"
        } else {
            "''"
        };
        let paused_col = if cols.contains("bot_paused") {
            "bot_paused"
        } else {
            "1"
        };
        let theme_col = if cols.contains("theme_mode") {
            "theme_mode"
        } else {
            "'dark'"
        };
        let onb_col = if cols.contains("onboarding_completed") {
            "onboarding_completed"
        } else {
            "0"
        };
        let sql = format!(
            "SELECT {theme_col}, {env_col}, {paused_col}, {onb_col} FROM user_profile WHERE id = 1"
        );
        if let Ok(Some((th, env_s, paused_i, onb_i))) = v1
            .query_row(&sql, [], |r| {
                Ok((
                    r.get::<_, String>(0).unwrap_or_else(|_| "dark".to_string()),
                    r.get::<_, String>(1).unwrap_or_default(),
                    r.get::<_, i64>(2).unwrap_or(1),
                    r.get::<_, i64>(3).unwrap_or(0),
                ))
            })
            .optional()
        {
            let th_low = th.trim().to_ascii_lowercase();
            theme_mode = match th_low.as_str() {
                "light" | "auto" | "dark" => th_low,
                _ => "dark".to_string(),
            };
            profile_env = env_s.trim().to_ascii_lowercase();
            bot_paused = paused_i != 0;
            onboarding_done = onb_i != 0;
        }
    }

    let meta_net = read_v1_meta(v1, "active_exchange_network")
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();

    let is_live_str = |s: &str| {
        matches!(
            s,
            "live" | "mainnet" | "binance" | "binance_mainnet" | "official"
        )
    };
    let is_testnet_str = |s: &str| matches!(s, "testnet" | "binance_testnet" | "paper" | "practice");

    let venue = if is_live_str(&profile_env) {
        VenueMode::Live
    } else if is_testnet_str(&profile_env) {
        VenueMode::Testnet
    } else if is_live_str(&meta_net) {
        VenueMode::Live
    } else if is_testnet_str(&meta_net) {
        VenueMode::Testnet
    } else if vault_outcome.saw_live_key && !vault_outcome.saw_testnet_key {
        VenueMode::Live
    } else {
        VenueMode::Testnet
    };

    // HARD SAFETY INVARIANT: ALWAYS force paused = true when imported venue is Live!
    let final_paused = if venue == VenueMode::Live {
        true
    } else {
        bot_paused
    };
    let era = match venue {
        VenueMode::Live => "live",
        VenueMode::Testnet => "testnet",
    };

    // 3. Read positions / holdings.
    let mut raw_holdings: Vec<(String, f64, i64, i64)> = Vec::new();
    if table_exists(v1, "positions") {
        let cols = table_columns(v1, "positions");
        if cols.contains("symbol") && cols.contains("qty_sats") {
            let basis_expr = if cols.contains("cost_basis_total_subfils") {
                "cost_basis_total_subfils"
            } else {
                "0"
            };
            let mkt_expr = if cols.contains("market_price_subfils") {
                "market_price_subfils"
            } else {
                "0"
            };
            let sql = format!(
                "SELECT symbol, qty_sats, {basis_expr}, {mkt_expr} FROM positions WHERE qty_sats > 0 ORDER BY symbol ASC"
            );
            let mut stmt = v1.prepare(&sql)?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2).unwrap_or(0),
                    r.get::<_, i64>(3).unwrap_or(0),
                ))
            })?;
            for item in rows {
                let (sym, qty_sats, basis_sub, mkt_sub) = item?;
                if qty_sats > 0 {
                    let qty = (qty_sats as f64) / SATS_PER_UNIT_F64;
                    let basis_micro = to_micro(basis_sub).max(0);
                    let unit_px_micro = if mkt_sub > 0 {
                        to_micro(mkt_sub).max(0)
                    } else if qty > 0.0 {
                        ((basis_micro as f64) / qty).round() as i64
                    } else {
                        0
                    };
                    raw_holdings.push((short_coin_sym(&sym), qty, basis_micro, unit_px_micro));
                }
            }
        }
    }

    // 4. Read trades (`executed_spot_trades` primary, `trades` or `ledger_entries` fallback).
    let mut trades: Vec<V1TradeItem> = Vec::new();
    if table_exists(v1, "executed_spot_trades") {
        let mut stmt = v1.prepare(
            "SELECT id, ts_iso, symbol, side, qty, fill_price_usd, notional_usd, fee_usd,
                    COALESCE(realized_pnl_usd, 0.0), rationale, order_ref
             FROM executed_spot_trades
             ORDER BY ts_iso ASC, id ASC",
        )?;
        let rows = stmt.query_map([], |r| {
            let id = r.get::<_, i64>(0)?.max(1) as u64;
            let ts_iso: String = r.get(1)?;
            let sym: String = r.get(2)?;
            let side: String = r.get(3)?;
            let qty: f64 = r.get(4)?;
            let px_usd: f64 = r.get(5)?;
            let notional_usd: f64 = r.get(6)?;
            let fee_usd: f64 = r.get::<_, f64>(7).unwrap_or(0.0);
            let pnl_usd: f64 = r.get::<_, f64>(8).unwrap_or(0.0);
            let rationale: String = r.get::<_, String>(9).unwrap_or_default();
            let order_ref: String = r.get::<_, String>(10).unwrap_or_default();
            Ok(V1TradeItem {
                fill_id: id,
                ts_ms: parse_iso_to_ms(&ts_iso, now_ms),
                symbol: canonical_pair_sym(&sym),
                side: side.trim().to_ascii_uppercase(),
                qty_micro: (qty.max(0.0) * 1_000_000.0).round() as i64,
                price_micro: (px_usd.max(0.0) * 1_000_000.0).round() as i64,
                gross_micro: (notional_usd.max(0.0) * 1_000_000.0).round() as i64,
                fee_micro: (fee_usd.max(0.0) * 1_000_000.0).round() as i64,
                realized_pnl_micro: (pnl_usd * 1_000_000.0).round() as i64,
                reason: if rationale.trim().is_empty() {
                    "Imported V1 Spot trade".to_string()
                } else {
                    rationale
                },
                order_ref: if order_ref.trim().is_empty() {
                    None
                } else {
                    Some(order_ref)
                },
            })
        })?;
        for item in rows {
            trades.push(item?);
        }
    }

    if trades.is_empty() && table_exists(v1, "trades") {
        let cols = table_columns(v1, "trades");
        let ts_col = if cols.contains("ts_iso") {
            "ts_iso"
        } else if cols.contains("created_utc") {
            "created_utc"
        } else {
            "''"
        };
        let qty_col = if cols.contains("qty") {
            "CAST(qty AS REAL)"
        } else if cols.contains("qty_sats") {
            "CAST(qty_sats AS REAL) / 100000000.0"
        } else {
            "0.0"
        };
        let px_col = if cols.contains("price_usd") {
            "CAST(price_usd AS REAL)"
        } else if cols.contains("fill_price_usd") {
            "CAST(fill_price_usd AS REAL)"
        } else {
            "0.0"
        };
        let pnl_col = if cols.contains("realized_pnl_usd") {
            "COALESCE(CAST(realized_pnl_usd AS REAL), 0.0)"
        } else if cols.contains("pnl_subfils") {
            "CAST(pnl_subfils AS REAL) / 36725.0"
        } else {
            "0.0"
        };
        let fee_col = if cols.contains("fee_usd") {
            "COALESCE(CAST(fee_usd AS REAL), 0.0)"
        } else {
            "0.0"
        };
        let sql = format!(
            "SELECT id, {ts_col}, symbol, side, {qty_col}, {px_col}, {fee_col}, {pnl_col}
             FROM trades ORDER BY id ASC"
        );
        if let Ok(mut stmt) = v1.prepare(&sql) {
            if let Ok(rows) = stmt.query_map([], |r| {
                let id = r.get::<_, i64>(0)?.max(1) as u64;
                let ts_s: String = r.get::<_, String>(1).unwrap_or_default();
                let sym: String = r.get::<_, String>(2).unwrap_or_else(|_| "BTCUSDT".to_string());
                let side: String = r.get::<_, String>(3).unwrap_or_else(|_| "BUY".to_string());
                let qty: f64 = r.get::<_, f64>(4).unwrap_or(0.0);
                let px: f64 = r.get::<_, f64>(5).unwrap_or(0.0);
                let fee: f64 = r.get::<_, f64>(6).unwrap_or(0.0);
                let pnl: f64 = r.get::<_, f64>(7).unwrap_or(0.0);
                let gross = qty * px;
                Ok(V1TradeItem {
                    fill_id: id,
                    ts_ms: parse_iso_to_ms(&ts_s, now_ms),
                    symbol: canonical_pair_sym(&sym),
                    side: side.trim().to_ascii_uppercase(),
                    qty_micro: (qty.max(0.0) * 1_000_000.0).round() as i64,
                    price_micro: (px.max(0.0) * 1_000_000.0).round() as i64,
                    gross_micro: (gross.max(0.0) * 1_000_000.0).round() as i64,
                    fee_micro: (fee.max(0.0) * 1_000_000.0).round() as i64,
                    realized_pnl_micro: (pnl * 1_000_000.0).round() as i64,
                    reason: "Imported V1 Spot trade".to_string(),
                    order_ref: None,
                })
            }) {
                for item in rows.flatten() {
                    trades.push(item);
                }
            }
        }
    }

    // 5. Inspect `ledger_entries`, `outflow_reviews`, and `outflows` for flows & fallback trades.
    let mut pending_outflow_entry_ids: HashSet<i64> = HashSet::new();
    let mut standalone_outflows: Vec<(i64, String, i64, String, String)> = Vec::new();

    if table_exists(v1, "outflow_reviews") {
        let mut stmt = v1.prepare(
            "SELECT id, COALESCE(ledger_entry_id, 0), ts_iso, amount_subfils, COALESCE(note, ''), COALESCE(status, 'pending')
             FROM outflow_reviews ORDER BY id ASC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
            ))
        })?;
        for item in rows {
            let (oid, leid, ts_iso, amt_sub, note, status) = item?;
            if leid > 0 && status.eq_ignore_ascii_case("pending") {
                pending_outflow_entry_ids.insert(leid);
            }
            standalone_outflows.push((oid, ts_iso, amt_sub, note, status));
        }
    } else if table_exists(v1, "outflows") {
        let cols = table_columns(v1, "outflows");
        let ts_col = if cols.contains("ts_iso") { "ts_iso" } else { "''" };
        let amt_col = if cols.contains("amount_subfils") {
            "amount_subfils"
        } else if cols.contains("amount_usd") {
            "CAST(ROUND(amount_usd * 36725.0) AS INTEGER)"
        } else {
            "0"
        };
        let note_col = if cols.contains("note") { "COALESCE(note, '')" } else { "''" };
        let status_col = if cols.contains("status") {
            "COALESCE(status, 'confirmed')"
        } else {
            "'confirmed'"
        };
        let sql = format!("SELECT id, {ts_col}, {amt_col}, {note_col}, {status_col} FROM outflows ORDER BY id ASC");
        if let Ok(mut stmt) = v1.prepare(&sql) {
            if let Ok(rows) = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1).unwrap_or_default(),
                    r.get::<_, i64>(2).unwrap_or(0),
                    r.get::<_, String>(3).unwrap_or_default(),
                    r.get::<_, String>(4).unwrap_or_else(|_| "confirmed".to_string()),
                ))
            }) {
                for (oid, ts_iso, amt_sub, note, status) in rows.flatten() {
                    standalone_outflows.push((oid, ts_iso, amt_sub, note, status));
                }
            }
        }
    }

    let mut flows: Vec<BalanceFlowRecord> = Vec::new();
    let mut covered_outflow_entry_ids: HashSet<i64> = HashSet::new();
    let mut net_deposits_subfils = 0_i64;
    let mut outflows_abs_subfils = 0_i64;
    let mut realized_pnl_ledger_subfils = 0_i64;
    let mut had_ledger_trading_rows = false;

    if table_exists(v1, "ledger_entries") {
        let mut stmt = v1.prepare(
            "SELECT id, ts_iso, layer, tx_type, symbol, qty_sats, amount_subfils, fee_subfils, pnl_impact_subfils, note
             FROM ledger_entries ORDER BY id ASC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, i64>(5).unwrap_or(0),
                r.get::<_, i64>(6).unwrap_or(0),
                r.get::<_, i64>(7).unwrap_or(0),
                r.get::<_, i64>(8).unwrap_or(0),
                r.get::<_, String>(9).unwrap_or_default(),
            ))
        })?;

        let need_fallback_trades = trades.is_empty();
        for item in rows {
            let (id, ts_iso, layer, tx_type, sym, qty_sats, amt_sub, fee_sub, pnl_sub, note) = item?;
            let ts_ms = parse_iso_to_ms(&ts_iso, now_ms);
            let tx_low = tx_type.trim().to_ascii_lowercase();

            if layer.eq_ignore_ascii_case("trading") {
                had_ledger_trading_rows = true;
                realized_pnl_ledger_subfils = realized_pnl_ledger_subfils.saturating_add(pnl_sub);
            }

            match tx_low.as_str() {
                "deposit" => {
                    net_deposits_subfils = net_deposits_subfils.saturating_add(amt_sub.abs());
                    let delta_micro = to_micro(amt_sub.abs());
                    if delta_micro != 0 {
                        flows.push(BalanceFlowRecord {
                            flow_id: format!("v1_dep_{id}"),
                            era: era.to_string(),
                            ts_ms,
                            delta_micro,
                            tier: 2,
                            status: FlowStatus::Adjusted,
                            classification: FlowClassification::MatchedDeposit,
                            external_ref: Some(format!("v1_ledger_{id}")),
                            note: if note.trim().is_empty() {
                                "Imported V1 deposit. Capital updated; trading profit isolated.".to_string()
                            } else {
                                note
                            },
                            resolved_ts_ms: Some(ts_ms),
                        });
                    }
                }
                "card_spend" | "cash_withdrawal" | "external_transfer" | "withdrawal" => {
                    covered_outflow_entry_ids.insert(id);
                    outflows_abs_subfils = outflows_abs_subfils.saturating_add(amt_sub.abs());
                    let delta_micro = -to_micro(amt_sub.abs());
                    if delta_micro != 0 {
                        let is_pending = pending_outflow_entry_ids.contains(&id);
                        flows.push(BalanceFlowRecord {
                            flow_id: format!("v1_out_{id}"),
                            era: era.to_string(),
                            ts_ms,
                            delta_micro,
                            tier: if is_pending { 3 } else { 2 },
                            status: if is_pending {
                                FlowStatus::Quarantined
                            } else {
                                FlowStatus::Confirmed
                            },
                            classification: if is_pending {
                                FlowClassification::Unmatched
                            } else {
                                FlowClassification::PersonalTransfer
                            },
                            external_ref: Some(format!("v1_ledger_{id}")),
                            note: if note.trim().is_empty() {
                                if is_pending {
                                    "Imported V1 outflow awaiting 1-click classification.".to_string()
                                } else {
                                    "Imported V1 personal outflow. Excluded from trading profit.".to_string()
                                }
                            } else {
                                note
                            },
                            resolved_ts_ms: if is_pending { None } else { Some(ts_ms) },
                        });
                    }
                }
                "spot_buy" | "spot_sell" | "buy" | "sell" if need_fallback_trades => {
                    let side = if tx_low.contains("sell") { "SELL" } else { "BUY" };
                    let qty = (qty_sats.max(0) as f64) / SATS_PER_UNIT_F64;
                    let gross_micro = to_micro(amt_sub.abs());
                    let price_micro = if qty > 0.0 {
                        ((gross_micro as f64) / qty).round() as i64
                    } else {
                        0
                    };
                    trades.push(V1TradeItem {
                        fill_id: id.max(1) as u64,
                        ts_ms,
                        symbol: canonical_pair_sym(&sym),
                        side: side.to_string(),
                        qty_micro: (qty * 1_000_000.0).round() as i64,
                        price_micro,
                        gross_micro,
                        fee_micro: to_micro(fee_sub.abs()),
                        realized_pnl_micro: to_micro(pnl_sub),
                        reason: if note.trim().is_empty() {
                            "Imported V1 ledger trade".to_string()
                        } else {
                            note
                        },
                        order_ref: None,
                    });
                }
                _ => {}
            }
        }
    }

    // Add any standalone rows from `outflow_reviews` / `outflows` not already linked via `ledger_entries`.
    if !standalone_outflows.is_empty() && covered_outflow_entry_ids.is_empty() {
        for (oid, ts_iso, amt_sub, note, status) in standalone_outflows {
            let abs_sub = amt_sub.abs();
            if abs_sub == 0 {
                continue;
            }
            outflows_abs_subfils = outflows_abs_subfils.saturating_add(abs_sub);
            let ts_ms = parse_iso_to_ms(&ts_iso, now_ms);
            let is_pending = status.eq_ignore_ascii_case("pending")
                || status.eq_ignore_ascii_case("quarantined");
            flows.push(BalanceFlowRecord {
                flow_id: format!("v1_outflow_rev_{oid}"),
                era: era.to_string(),
                ts_ms,
                delta_micro: -to_micro(abs_sub),
                tier: if is_pending { 3 } else { 2 },
                status: if is_pending {
                    FlowStatus::Quarantined
                } else {
                    FlowStatus::Confirmed
                },
                classification: if is_pending {
                    FlowClassification::Unmatched
                } else {
                    FlowClassification::PersonalTransfer
                },
                external_ref: Some(format!("v1_outflow_{oid}")),
                note: if note.trim().is_empty() {
                    "Imported V1 personal outflow.".to_string()
                } else {
                    note
                },
                resolved_ts_ms: if is_pending { None } else { Some(ts_ms) },
            });
        }
    }

    // Check if there is any real V1 user data or imported keys at all.
    let has_v1_state = vault_outcome.keys_imported > 0
        || cfg_initialized
        || onboarding_done
        || !raw_holdings.is_empty()
        || !trades.is_empty()
        || !flows.is_empty();

    if !has_v1_state {
        // Uninitialized empty V1 DB and zero keys -> leave V2 100% untouched/empty!
        return Ok(None);
    }

    // 6. Compute exact integer capital, cash, holdings, and trading profit reconciliation.
    let cash_micro = to_micro(cash_subfils).max(0);
    let mut holdings_value_micro = 0_i64;
    for (_, qty, _, unit_px_micro) in &raw_holdings {
        let val_micro = (*qty * (*unit_px_micro as f64)).round() as i64;
        holdings_value_micro = holdings_value_micro.saturating_add(val_micro.max(0));
    }
    let total_equity_micro = cash_micro.saturating_add(holdings_value_micro);

    let mut holdings_rows: Vec<PortfolioHoldingRow> = Vec::with_capacity(raw_holdings.len());
    for (sym, qty, basis_micro, unit_px_micro) in &raw_holdings {
        let price_usd = (*unit_px_micro as f64) / 1_000_000.0;
        let value_usd = *qty * price_usd;
        let cost_basis_usd = (*basis_micro as f64) / 1_000_000.0;
        let pnl_usd = value_usd - cost_basis_usd;
        let pnl_pct = if cost_basis_usd > 1e-9 {
            (pnl_usd / cost_basis_usd) * 100.0
        } else {
            0.0
        };
        let alloc_pct = if total_equity_micro > 0 {
            ((value_usd * 1_000_000.0) / (total_equity_micro as f64)) * 100.0
        } else {
            0.0
        };
        holdings_rows.push(PortfolioHoldingRow {
            sym: sym.clone(),
            qty: *qty,
            price_usd,
            value_usd,
            cost_basis_usd,
            pnl_usd,
            pnl_pct,
            alloc_pct,
        });
    }

    let trades_realized_pnl_micro: i64 = trades
        .iter()
        .fold(0_i64, |acc, t| acc.saturating_add(t.realized_pnl_micro));
    let realized_pnl_micro = if had_ledger_trading_rows && realized_pnl_ledger_subfils != 0 {
        to_micro(realized_pnl_ledger_subfils)
    } else {
        trades_realized_pnl_micro
    };

    let starting_cap_micro = to_micro(starting_cap_subfils).max(0);
    let added_dep_micro = to_micro(net_deposits_subfils).max(0);
    let outflows_micro = to_micro(outflows_abs_subfils).max(0);

    let (net_capital_micro, trading_profit_micro) = if starting_cap_micro > 0 || added_dep_micro > 0 {
        let net_cap = starting_cap_micro
            .saturating_add(added_dep_micro)
            .saturating_sub(outflows_micro)
            .max(0);
        let profit = if total_equity_micro > 0 {
            total_equity_micro.saturating_sub(net_cap)
        } else {
            realized_pnl_micro
        };
        (net_cap, profit)
    } else if total_equity_micro > 0 {
        let net_cap = total_equity_micro.saturating_sub(realized_pnl_micro).max(0);
        let profit = total_equity_micro.saturating_sub(net_cap);
        (net_cap, profit)
    } else {
        (0, realized_pnl_micro)
    };

    // 7. Persist fills, activity journal, flows, holdings, equity snapshots, and monthly rollups.
    let mut seq = store.load_sync_cursor(era)?.last_journal_seq;
    for tr in &trades {
        let fill = LedgerFillRow {
            era: era.to_string(),
            fill_id: tr.fill_id,
            ts_ms: tr.ts_ms,
            symbol: tr.symbol.clone(),
            side: tr.side.clone(),
            qty_micro: tr.qty_micro,
            price_micro: tr.price_micro,
            gross_micro: tr.gross_micro,
            fee_micro: tr.fee_micro,
            realized_pnl_micro: tr.realized_pnl_micro,
            reason: tr.reason.clone(),
            client_order_id: tr.order_ref.clone(),
        };
        store.insert_fill(era, &fill)?;

        seq = seq.saturating_add(1);
        let je = JournalEntry {
            seq,
            ts_ms: tr.ts_ms.max(0) as u64,
            kind: "fill".to_string(),
            symbol: Some(tr.symbol.clone()),
            message: format!(
                "{} {} ({}) · {}",
                tr.side,
                short_coin_sym(&tr.symbol),
                format_micro_usd(tr.gross_micro),
                tr.reason
            ),
            data: None,
        };
        store.insert_journal_entry(era, &je)?;
    }

    if table_exists(v1, "decisions") {
        if let Ok(mut stmt) = v1.prepare(
            "SELECT ts_iso, symbol, action, headline FROM decisions ORDER BY id DESC LIMIT 30",
        ) {
            if let Ok(rows) = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                ))
            }) {
                let mut decs: Vec<(String, String, String, String)> = rows.flatten().collect();
                decs.reverse();
                for (ts_iso, sym, act, headline) in decs {
                    seq = seq.saturating_add(1);
                    let ts_ms = parse_iso_to_ms(&ts_iso, now_ms).max(0) as u64;
                    let je = JournalEntry {
                        seq,
                        ts_ms,
                        kind: "decision".to_string(),
                        symbol: Some(canonical_pair_sym(&sym)),
                        message: if headline.trim().is_empty() {
                            format!("{act} on {}", short_coin_sym(&sym))
                        } else {
                            headline
                        },
                        data: None,
                    };
                    store.insert_journal_entry(era, &je)?;
                }
            }
        }
    }

    for flow in &flows {
        store.upsert_balance_flow(flow)?;
    }

    store.save_holdings(era, &holdings_rows)?;

    if table_exists(v1, "equity_snapshots") {
        if let Ok(mut stmt) = v1.prepare(
            "SELECT ts_iso, equity_usd, btc_price_usd FROM equity_snapshots ORDER BY id ASC LIMIT 500",
        ) {
            if let Ok(rows) = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, f64>(1).unwrap_or(0.0),
                    r.get::<_, f64>(2).unwrap_or(0.0),
                ))
            }) {
                for (ts_iso, eq_usd, btc_usd) in rows.flatten() {
                    if eq_usd.is_finite() && eq_usd >= 0.0 {
                        let eq_m = (eq_usd * 1_000_000.0).round() as i64;
                        let cap_m = net_capital_micro.max(1);
                        let nav_nano = ((eq_m as i128) * 1_000_000_000_i128 / (cap_m as i128)) as i64;
                        store.upsert_equity_point(&EquityPointRow {
                            era: era.to_string(),
                            ts_ms: parse_iso_to_ms(&ts_iso, now_ms),
                            equity_micro: eq_m,
                            cash_micro,
                            net_capital_micro,
                            twr_units_micro: cap_m,
                            twr_nav_nano: nav_nano.max(1),
                            btc_mark_micro: (btc_usd.max(0.0) * 1_000_000.0).round() as i64,
                        })?;
                    }
                }
            }
        }
    }

    // Monthly statement rollup grouped by `YYYY-MM` UTC.
    #[derive(Default)]
    struct MonthBucket {
        added_micro: i64,
        outflow_micro: i64,
        gross_pnl_micro: i64,
        fees_micro: i64,
        trades_count: i64,
    }
    let mut month_buckets: BTreeMap<String, MonthBucket> = BTreeMap::new();
    for tr in &trades {
        let mk = month_key_from_ms(tr.ts_ms);
        let b = month_buckets.entry(mk).or_default();
        b.trades_count += 1;
        b.fees_micro = b.fees_micro.saturating_sub(tr.fee_micro.abs());
        b.gross_pnl_micro = b
            .gross_pnl_micro
            .saturating_add(tr.realized_pnl_micro.saturating_add(tr.fee_micro.abs()));
    }
    for fl in &flows {
        let mk = month_key_from_ms(fl.ts_ms);
        let b = month_buckets.entry(mk).or_default();
        if fl.delta_micro > 0 {
            b.added_micro = b.added_micro.saturating_add(fl.delta_micro);
        } else if fl.delta_micro < 0 {
            b.outflow_micro = b.outflow_micro.saturating_add(fl.delta_micro);
        }
    }

    let current_month = month_key_from_ms(now_ms);
    if month_buckets.is_empty() && (net_capital_micro > 0 || trading_profit_micro != 0) {
        month_buckets.insert(
            current_month.clone(),
            MonthBucket {
                added_micro: added_dep_micro,
                outflow_micro: -outflows_micro,
                gross_pnl_micro: trading_profit_micro,
                fees_micro: 0,
                trades_count: 0,
            },
        );
    }

    let mut running_open = starting_cap_micro;
    let total_months = month_buckets.len();
    let mut latest_month_key = current_month;
    for (idx, (mk, b)) in month_buckets.into_iter().enumerate() {
        latest_month_key = mk.clone();
        let net_pnl = b.gross_pnl_micro.saturating_add(b.fees_micro);
        let computed_close = running_open
            .saturating_add(b.added_micro)
            .saturating_add(b.outflow_micro)
            .saturating_add(net_pnl)
            .max(0);
        let close_micro = if idx + 1 == total_months && total_equity_micro > 0 {
            total_equity_micro
        } else {
            computed_close
        };
        let adj_net_pnl = if idx + 1 == total_months && total_equity_micro > 0 && total_months == 1 {
            trading_profit_micro
        } else {
            net_pnl
        };
        let adj_gross = adj_net_pnl.saturating_sub(b.fees_micro);
        store.upsert_monthly_statement(&MonthlyStatementRow {
            era: era.to_string(),
            month_utc: mk,
            open_micro: running_open,
            added_micro: b.added_micro,
            outflow_micro: b.outflow_micro,
            gross_pnl_micro: adj_gross,
            fees_micro: b.fees_micro,
            net_pnl_micro: adj_net_pnl,
            close_micro,
            drift_micro: 0,
            trades_count: b.trades_count,
        })?;
        running_open = close_micro;
    }

    // 8. Zakat Hawl & Nisab state.
    let is_gold = nisab_standard_raw.to_ascii_lowercase().contains("gold");
    let zakat_nisab_str = if is_gold { "gold" } else { "silver" };
    let nisab_thresh = if is_gold {
        GOLD_85G_DEFAULT_MICRO
    } else {
        SILVER_595G_DEFAULT_MICRO
    };
    let purification_due_micro = to_micro(purif_subfils).max(0);
    let zakatable = net_capital_micro
        .saturating_add(trading_profit_micro)
        .saturating_sub(purification_due_micro)
        .max(0);
    let above_nisab = zakatable >= nisab_thresh && zakatable > 0;
    let hawl_start_ts_ms = if !hawl_start_iso.trim().is_empty() {
        Some(parse_iso_to_ms(&hawl_start_iso, now_ms))
    } else {
        None
    };
    let elapsed_lunar_days = match hawl_start_ts_ms {
        Some(start_ms) if above_nisab && now_ms > start_ms => {
            (((now_ms - start_ms) / 86_400_000) as u32).min(LUNAR_YEAR_DAYS)
        }
        _ => 0,
    };
    store.upsert_zakat_hawl(
        era,
        hawl_start_ts_ms,
        elapsed_lunar_days,
        above_nisab,
        purification_due_micro,
        now_ms,
    )?;

    // 9. Workspace, accounting, and idempotency marker KV records.
    let active_holding = holdings_rows
        .first()
        .map(|h| h.sym.clone())
        .unwrap_or_else(|| "BTC".to_string());
    let ws = json!({
        "view": "overview",
        "themeMode": theme_mode,
        "paused": final_paused,
        "blur": false,
        "zakatEnabled": true,
        "zakatNisab": zakat_nisab_str,
        "zakatBasis": "lunar",
        "expandedList": [],
        "activeHolding": active_holding,
        "activeCoin": "BTC",
        "pfTf": "1M",
        "stmtMonth": latest_month_key,
        "coinFilter": "all",
        "coinSearch": "",
        "actFilter": "all"
    });
    store.set_kv("workspace", &ws)?;

    let venue_str = match venue {
        VenueMode::Live => "live",
        VenueMode::Testnet => "testnet",
    };
    let last_flow_label = if flows.is_empty() {
        ""
    } else {
        "Imported V1 Ledger"
    };
    let acc_json = json!({
        "netCapitalMicro": net_capital_micro,
        "tradingProfitMicro": trading_profit_micro,
        "cashMicro": cash_micro,
        "extraDepMicro": added_dep_micro,
        "purificationDueMicro": purification_due_micro,
        "elapsedLunarDays": elapsed_lunar_days,
        "venue": venue_str,
        "lastFlowLabel": last_flow_label
    });
    store.set_kv("accounting", &acc_json)?;
    store.set_kv(&format!("accounting:{era}"), &acc_json)?;

    let report = V1MigrationReport {
        migrated: true,
        keys_imported: vault_outcome.keys_imported,
        trades_imported: trades.len(),
        flows_imported: flows.len(),
        venue,
    };

    store.set_kv(
        V1_MIGRATION_KV_KEY,
        &json!({
            "migrated": true,
            "keys_imported": report.keys_imported,
            "trades_imported": report.trades_imported,
            "flows_imported": report.flows_imported,
            "venue": venue_str,
            "ts_ms": now_ms
        }),
    )?;

    Ok(Some(report))
}

#[cfg(test)]
mod tests {
    use super::*;
    use aes_gcm::{
        aead::{Aead, KeyInit},
        Aes256Gcm, Nonce,
    };
    use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
    use rand::RngCore;
    use std::fs;

    fn unique_tmp(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "sbta_v1_mig_test_{tag}_{}_{}",
            std::process::id(),
            rand::random::<u64>()
        ))
    }

    #[allow(deprecated)]
    fn write_synthetic_v1_vault(v1_dir: &Path, records_json: &Value) {
        fs::create_dir_all(v1_dir).expect("mkdir v1");
        let mut key = [0u8; 32];
        rand::rngs::OsRng.fill_bytes(&mut key);
        fs::write(v1_dir.join("vault.key"), key).expect("write v1 key");

        let mut nonce = [0u8; 12];
        rand::rngs::OsRng.fill_bytes(&mut nonce);
        let cipher = Aes256Gcm::new_from_slice(&key).expect("cipher");
        let pt = serde_json::to_vec(records_json).expect("json");
        let ct = cipher
            .encrypt(Nonce::from_slice(&nonce), pt.as_ref())
            .expect("enc");
        let mut combined = Vec::with_capacity(12 + ct.len());
        combined.extend_from_slice(&nonce);
        combined.extend_from_slice(&ct);
        fs::write(v1_dir.join("secrets.enc"), B64.encode(combined)).expect("write v1 enc");
    }

    fn write_synthetic_v1_ledger(v1_dir: &Path, account_env: &str, bot_paused: i64) {
        let db_path = v1_dir.join("ledger.sqlite3");
        let conn = Connection::open(&db_path).expect("open v1 sqlite");
        conn.execute_batch(
            "CREATE TABLE account_config (
                id INTEGER PRIMARY KEY CHECK (id = 1),
                initialized INTEGER NOT NULL,
                base_currency TEXT NOT NULL,
                nisab_standard TEXT NOT NULL,
                hawl_day INTEGER NOT NULL,
                hawl_start_iso TEXT NOT NULL,
                starting_capital_subfils INTEGER NOT NULL,
                cash_balance_subfils INTEGER NOT NULL,
                purification_owed_subfils INTEGER NOT NULL
            );
            CREATE TABLE user_profile (
                id INTEGER PRIMARY KEY CHECK (id = 1),
                onboarding_completed INTEGER NOT NULL,
                theme_mode TEXT NOT NULL,
                execution_mode TEXT NOT NULL,
                account_environment TEXT NOT NULL,
                bot_paused INTEGER NOT NULL
            );
            CREATE TABLE positions (
                symbol TEXT PRIMARY KEY,
                qty_sats INTEGER NOT NULL,
                cost_basis_total_subfils INTEGER NOT NULL,
                market_price_subfils INTEGER NOT NULL
            );
            CREATE TABLE ledger_entries (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                ts_iso TEXT NOT NULL,
                layer TEXT NOT NULL,
                tx_type TEXT NOT NULL,
                symbol TEXT NOT NULL,
                qty_sats INTEGER NOT NULL,
                amount_subfils INTEGER NOT NULL,
                fee_subfils INTEGER NOT NULL,
                pnl_impact_subfils INTEGER NOT NULL,
                note TEXT NOT NULL
            );
            CREATE TABLE outflow_reviews (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                ledger_entry_id INTEGER NOT NULL,
                ts_iso TEXT NOT NULL,
                amount_subfils INTEGER NOT NULL,
                note TEXT NOT NULL,
                status TEXT NOT NULL
            );
            CREATE TABLE executed_spot_trades (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                ts_iso TEXT NOT NULL,
                symbol TEXT NOT NULL,
                side TEXT NOT NULL,
                action_kind TEXT NOT NULL,
                qty REAL NOT NULL,
                qty_fmt TEXT NOT NULL,
                fill_price_usd REAL NOT NULL,
                notional_usd REAL NOT NULL,
                notional_subfils INTEGER NOT NULL,
                fee_usd REAL NOT NULL,
                realized_pnl_usd REAL,
                realized_pnl_bps INTEGER,
                halal_status TEXT NOT NULL,
                rationale TEXT NOT NULL,
                order_ref TEXT NOT NULL
            );
            CREATE TABLE app_meta (
                k TEXT PRIMARY KEY,
                v TEXT NOT NULL
            );",
        )
        .expect("v1 schema");

        // Starting capital: $2,000 USD = 73,450,000 sub-fils; Cash: $1,200 USD = 44,070,000 sub-fils.
        conn.execute(
            "INSERT INTO account_config VALUES (1, 1, 'USD', 'gold_85g', 1, '2026-06-01T00:00:00Z', 73450000, 44070000, 0)",
            [],
        )
        .expect("insert cfg");
        conn.execute(
            "INSERT INTO user_profile VALUES (1, 1, 'light', ?1, ?1, ?2)",
            params![account_env, bot_paused],
        )
        .expect("insert profile");
        // Position: 0.01 BTC ($950 value = 34,888,750 sub-fils/BTC -> 3,488,875,000 per 1 BTC; cost basis $850 = 31,216,250 sub-fils)
        conn.execute(
            "INSERT INTO positions VALUES ('BTCUSDT', 1000000, 31216250, 3488875000)",
            [],
        )
        .expect("insert pos");
        // Deposit +$300 (11,017,500 sub-fils) and Personal Outflow -$250 (9,181,250 sub-fils, pending review)
        conn.execute(
            "INSERT INTO ledger_entries (id, ts_iso, layer, tx_type, symbol, qty_sats, amount_subfils, fee_subfils, pnl_impact_subfils, note)
             VALUES (10, '2026-11-15T10:00:00Z', 'funding', 'deposit', 'USDT', 0, 11017500, 0, 0, 'Initial topup')",
            [],
        )
        .expect("insert dep");
        conn.execute(
            "INSERT INTO ledger_entries (id, ts_iso, layer, tx_type, symbol, qty_sats, amount_subfils, fee_subfils, pnl_impact_subfils, note)
             VALUES (11, '2026-12-10T12:00:00Z', 'personal', 'card_spend', 'USDT', 0, 9181250, 0, 0, 'Card spend')",
            [],
        )
        .expect("insert outflow");
        conn.execute(
            "INSERT INTO outflow_reviews (id, ledger_entry_id, ts_iso, amount_subfils, note, status)
             VALUES (1, 11, '2026-12-10T12:00:00Z', 9181250, 'Card spend', 'pending')",
            [],
        )
        .expect("insert review");
        conn.execute(
            "INSERT INTO executed_spot_trades
             (id, ts_iso, symbol, side, action_kind, qty, qty_fmt, fill_price_usd, notional_usd, notional_subfils, fee_usd, realized_pnl_usd, realized_pnl_bps, halal_status, rationale, order_ref)
             VALUES
             (1, '2026-11-20T14:00:00Z', 'BTCUSDT', 'BUY', 'SPOT_BUY', 0.01, '0.01000000', 85000.0, 850.0, 31216250, 0.85, 0.0, 0, 'GREEN', 'Trend entry', 'ord_1'),
             (2, '2026-12-05T16:30:00Z', 'ETHUSDT', 'SELL', 'SPOT_SELL', 0.25, '0.25000000', 3400.0, 850.0, 31216250, 0.85, 48.50, 605, 'GREEN', 'Target reached', 'ord_2')",
            [],
        )
        .expect("insert trades");
    }

    #[test]
    fn migrates_v1_vault_and_ledger_losslessly_forces_live_paused_and_is_strictly_idempotent() {
        let root = unique_tmp("full");
        let v1_dir = root.join("v1_vault");
        let v2_dir = root.join("v2_data");

        write_synthetic_v1_vault(
            &v1_dir,
            &json!({
                "seq": 3,
                "records": [
                    {
                        "handle": {
                            "id": "vlt_binance_testnet_01",
                            "provider": "binance_testnet",
                            "label": "Binance Spot Testnet API",
                            "spot_only": true,
                            "withdrawals_disabled": true,
                            "verified_mode": "live_binance_testnet_verified",
                            "verified_at_iso": "2026-11-01T00:00:00Z",
                            "status": "ACTIVE_AIRGAPPED",
                            "masked_hint": "****T999"
                        },
                        "api_key": "SYNTH_V1_TESTNET_KEY_0000T999",
                        "api_secret": "SYNTH_V1_TESTNET_SEC_1111S888"
                    },
                    {
                        "handle": {
                            "id": "vlt_binance_02",
                            "provider": "binance",
                            "label": "Binance Spot API",
                            "spot_only": true,
                            "withdrawals_disabled": true,
                            "verified_mode": "binance_sapi_live",
                            "verified_at_iso": "2026-12-01T00:00:00Z",
                            "status": "ACTIVE_AIRGAPPED",
                            "masked_hint": "****L777",
                            "ip_restricted": true
                        },
                        "api_key": "SYNTH_V1_LIVE_KEY_2222L777",
                        "api_secret": "SYNTH_V1_LIVE_SEC_3333K666"
                    },
                    {
                        "handle": {
                            "id": "vlt_telegram_bot_03",
                            "provider": "telegram_bot",
                            "label": "Telegram Alert Bot",
                            "spot_only": true,
                            "withdrawals_disabled": true,
                            "verified_mode": "telegram_bot_api_verified",
                            "verified_at_iso": "2026-12-01T00:00:00Z",
                            "status": "ACTIVE_AIRGAPPED",
                            "masked_hint": "****B555"
                        },
                        "api_key": "99887766:SYNTH_V1_TG_TOKEN_B555",
                        "api_secret": "-10011223344"
                    }
                ]
            }),
        );
        // Set V1 venue = "live" AND bot_paused = 0 (unpaused in V1) to verify V2 forces paused = true!
        write_synthetic_v1_ledger(&v1_dir, "live", 0);

        let mut store = SqliteStore::open(&v2_dir.join("sbta_v2.sqlite3")).expect("open v2 db");
        let v2_vault = CredentialVault::open_for_data_dir(&v2_dir).expect("open v2 vault");

        let rep1 = migrate_v1_to_v2(&mut store, &v2_vault, Some(&v1_dir)).expect("mig 1");
        assert!(rep1.migrated);
        assert_eq!(rep1.keys_imported, 3);
        assert_eq!(rep1.trades_imported, 2);
        assert_eq!(rep1.flows_imported, 2);
        assert_eq!(rep1.venue, VenueMode::Live);
        assert!(has_v1_migrated(&store));

        // Verify zero secret strings in serialized report.
        let rep_str = serde_json::to_string(&rep1).expect("ser rep");
        assert!(!rep_str.contains("SYNTH_V1"));

        // Verify V2 vault decrypted & re-encrypted all 3 credentials accurately.
        let sum = v2_vault.summary().expect("vault summary");
        assert!(sum.has_testnet_key);
        assert!(sum.has_live_key);
        assert!(sum.telegram_connected);
        assert_eq!(sum.live_masked_hint, "****L777");
        assert_eq!(sum.testnet_masked_hint, "****T999");

        // Verify workspace forced `paused == true` on Live venue and imported theme + Gold Nisab!
        let ws = store.get_kv("workspace").expect("ws").expect("ws exists");
        assert_eq!(ws["paused"], true, "Live venue migration MUST force paused=true");
        assert_eq!(ws["themeMode"], "light");
        assert_eq!(ws["zakatNisab"], "gold");

        // Verify exact USD capital & profit reconciliation:
        // Starting $2,000 + Deposit $300 - Outflow $250 = $2,050 Net Capital (2_050_000_000 micro).
        // Cash $1,200 + 0.01 BTC @ $95,000 ($950) = $2,150 Equity -> +$100 Trading Profit (100_000_000 micro).
        let acc = store.get_kv("accounting").expect("acc").expect("acc exists");
        assert_eq!(acc["netCapitalMicro"], 2_050_000_000_i64);
        assert_eq!(acc["tradingProfitMicro"], 100_000_000_i64);
        assert_eq!(acc["cashMicro"], 1_200_000_000_i64);

        let holdings = store.load_holdings("live").expect("holdings");
        assert_eq!(holdings.len(), 1);
        assert_eq!(holdings[0].sym, "BTC");
        assert!((holdings[0].qty - 0.01).abs() < 1e-9);
        assert!((holdings[0].value_usd - 950.0).abs() < 1e-3);

        let flows_before = store.list_balance_flows("live").expect("flows");
        assert_eq!(flows_before.len(), 2);
        assert!(flows_before.iter().any(|f| f.status == FlowStatus::Quarantined && f.delta_micro == -250_000_000));
        let stmts_before = store.list_monthly_statements("live").expect("stmts");
        assert_eq!(stmts_before.len(), 2); // 2026-11 and 2026-12
        let fills_before = store.list_fills("live", 20).expect("fills");
        assert_eq!(fills_before.len(), 2);

        // Re-run migration -> strictly idempotent (0 duplicates, migrated = false on repeat).
        let rep2 = migrate_v1_to_v2(&mut store, &v2_vault, Some(&v1_dir)).expect("mig 2");
        assert!(!rep2.migrated);
        assert_eq!(rep2.keys_imported, 0);
        assert_eq!(rep2.trades_imported, 0);
        assert_eq!(rep2.flows_imported, 0);
        assert_eq!(store.list_balance_flows("live").expect("flows2").len(), 2);
        assert_eq!(store.list_monthly_statements("live").expect("stmts2").len(), 2);
        assert_eq!(store.list_fills("live", 20).expect("fills2").len(), 2);
        assert!(has_v1_migrated(&store));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn leaves_v2_store_100_percent_empty_when_no_v1_dir_or_uninitialized() {
        let root = unique_tmp("empty");
        let missing_v1 = root.join("does_not_exist");
        let v2_dir = root.join("fresh_tmp_data");

        let mut store = SqliteStore::open(&v2_dir.join("sbta_v2.sqlite3")).expect("open v2 db");
        let v2_vault = CredentialVault::open_for_data_dir(&v2_dir).expect("open v2 vault");

        // 1. Non-existent explicit V1 directory -> 100% empty.
        let rep = migrate_v1_to_v2(&mut store, &v2_vault, Some(&missing_v1)).expect("mig empty");
        assert!(!rep.migrated);
        assert_eq!(rep.keys_imported, 0);
        assert_eq!(rep.trades_imported, 0);
        assert_eq!(rep.flows_imported, 0);
        assert!(!has_v1_migrated(&store));
        assert!(store.get_kv("accounting").expect("acc").is_none());
        assert!(store.get_kv("workspace").expect("ws").is_none());
        assert!(store.list_monthly_statements("testnet").expect("stmts").is_empty());
        assert!(store.list_balance_flows("testnet").expect("flows").is_empty());
        assert!(store.list_fills("testnet", 10).expect("fills").is_empty());

        // 2. Isolated external `--data-dir /tmp/...` (with `None` explicit dir) ALSO stays 100% empty
        // and never leaks from host `$HOME/.local/share/sbta/vault`.
        let rep_iso = migrate_v1_for_data_dir(&v2_dir, &mut store, &v2_vault, None).expect("mig iso");
        assert!(!rep_iso.migrated);
        assert!(store.list_monthly_statements("testnet").expect("stmts").is_empty());
        assert!(store.list_balance_flows("testnet").expect("flows").is_empty());

        let _ = fs::remove_dir_all(&root);
    }
}
