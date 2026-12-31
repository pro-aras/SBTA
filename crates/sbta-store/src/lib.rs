#![forbid(unsafe_code)]

pub mod exports;
pub mod notifications;
pub mod prefs;
pub mod reconcile;
pub mod v1_migration;
pub mod vault;
pub mod zakat;

use rusqlite::{params, Connection, OptionalExtension};
use sbta_aras::{Aras, JournalEntry};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::path::Path;

pub use exports::{
    format_iso_utc_ms, format_micro_csv, format_micro_usd, render_monthly_statement_csv,
    render_monthly_statement_pdf, render_zakat_csv, render_zakat_pdf,
};
pub use notifications::{
    clean_notification_copy, normalize_category, normalize_dedup_key, normalize_severity,
    NotificationAction, NotificationRecord, NotificationUpsert,
};
pub use prefs::{
    compute_hijri_calendar, compute_hijri_from_ymd, default_card_order_vec, hijri_month_name,
    hijri_occasion, normalize_card_order_lossy, sanitize_collapsed_groups, sanitize_user_name,
    validate_card_order, HijriCalendarInfo, WindowGeometry, WorkspacePrefs, WorkspacePrefsPatch,
    DEFAULT_CARD_ORDER, DEFAULT_WINDOW_HEIGHT, DEFAULT_WINDOW_WIDTH, MAX_WINDOW_HEIGHT,
    MAX_WINDOW_WIDTH, MIN_WINDOW_HEIGHT, MIN_WINDOW_WIDTH,
};
pub use reconcile::{
    BalanceFlowRecord, BalanceSyncSnapshot, FlowClassification, FlowResolutionResult,
    FlowStatus, ThreeTierReconciler,
};
pub use v1_migration::{
    detect_legacy_v1_vault_dirs, has_v1_migrated, migrate_v1_for_data_dir, migrate_v1_to_v2,
    resolve_v1_vault_candidates, subfils_to_usd_micro, subfils_to_usd_micro_with_rate,
    V1MigrationReport, DEFAULT_SUBFILS_PER_USD, V1_MIGRATION_KV_KEY,
};
pub use vault::{
    create_encrypted_backup, load_or_create_local_key, mask_chat_id_hint, mask_secret_hint,
    restore_encrypted_backup, BackupManifest, BackupPayloadFile, BinanceSecretPair,
    CredentialVault, TelegramSecretPair, VaultConnectionSummary, VaultCredentialMeta,
    PROVIDER_BINANCE_LIVE, PROVIDER_BINANCE_TESTNET, PROVIDER_TELEGRAM_BOT,
};
pub use zakat::{
    ComplianceFlipEvent, NisabStandard, PurificationEntry, VenueMode, ZakatBasis, ZakatReport,
};

pub const SCHEMA_VERSION: i64 = 3;
pub const MICRO: i64 = 1_000_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StoreError {
    Db(String),
    Io(String),
    Validation(String),
    NotFound(String),
    Crypto(String),
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StoreError::Db(m) => write!(f, "store_db: {m}"),
            StoreError::Io(m) => write!(f, "store_io: {m}"),
            StoreError::Validation(m) => write!(f, "store_validation: {m}"),
            StoreError::NotFound(m) => write!(f, "store_not_found: {m}"),
            StoreError::Crypto(m) => write!(f, "store_crypto: {m}"),
        }
    }
}

impl std::error::Error for StoreError {}

impl From<rusqlite::Error> for StoreError {
    fn from(e: rusqlite::Error) -> Self {
        StoreError::Db(e.to_string())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct LedgerFillRow {
    pub era: String,
    pub fill_id: u64,
    pub ts_ms: i64,
    pub symbol: String,
    pub side: String,
    pub qty_micro: i64,
    pub price_micro: i64,
    pub gross_micro: i64,
    pub fee_micro: i64,
    pub realized_pnl_micro: i64,
    pub reason: String,
    pub client_order_id: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct EquityPointRow {
    pub era: String,
    pub ts_ms: i64,
    pub equity_micro: i64,
    pub cash_micro: i64,
    pub net_capital_micro: i64,
    pub twr_units_micro: i64,
    pub twr_nav_nano: i64,
    pub btc_mark_micro: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct MonthlyStatementRow {
    pub era: String,
    pub month_utc: String,
    pub open_micro: i64,
    pub added_micro: i64,
    pub outflow_micro: i64,
    pub gross_pnl_micro: i64,
    pub fees_micro: i64,
    pub net_pnl_micro: i64,
    pub close_micro: i64,
    pub drift_micro: i64,
    pub trades_count: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct PortfolioHoldingRow {
    #[serde(rename = "sym")]
    pub sym: String,
    #[serde(rename = "qty")]
    pub qty: f64,
    #[serde(rename = "priceUsd", alias = "price_usd")]
    pub price_usd: f64,
    #[serde(rename = "valueUsd", alias = "value_usd")]
    pub value_usd: f64,
    #[serde(rename = "costBasisUsd", alias = "cost_basis_usd")]
    pub cost_basis_usd: f64,
    #[serde(rename = "pnlUsd", alias = "pnl_usd")]
    pub pnl_usd: f64,
    #[serde(rename = "pnlPct", alias = "pnl_pct")]
    pub pnl_pct: f64,
    #[serde(rename = "allocPct", alias = "alloc_pct")]
    pub alloc_pct: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct NewsEventRow {
    pub event_hash: String,
    pub ts_ms: i64,
    pub source_id: String,
    pub actor: String,
    pub action_verb: String,
    pub symbol: String,
    pub horizon_bars: i64,
    pub polarity: f64,
    pub pagerank_weight: f64,
    pub headline_clean: String,
    pub matured_net_bps: Option<f64>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct SyncCursor {
    pub last_journal_seq: u64,
    pub last_weight_update: u64,
    pub last_fill_id: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct DecisionCycleRow {
    pub era: String,
    pub cycle_id: u64,
    pub decided_ts_ms: i64,
    pub portfolio_decision: String,
    pub old_history_summary: String,
    pub full_market_summary: String,
    pub current_situation_summary: String,
    pub payload_json: String,
}

pub struct SqliteStore {
    conn: Connection,
}

impl SqliteStore {
    /// Opens or creates the indexed SQLite WAL store, running schema migrations once on startup.
    pub fn open(path: &Path) -> Result<Self, StoreError> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)
                    .map_err(|e| StoreError::Io(format!("mkdir {}: {e}", parent.display())))?;
            }
        }
        let conn = Connection::open(path)?;
        let mut store = Self { conn };
        store.init_pragmas_and_schema()?;
        Ok(store)
    }

    /// Opens an isolated in-memory SQLite store (tests/benchmarks only).
    pub fn open_in_memory() -> Result<Self, StoreError> {
        let conn = Connection::open_in_memory()?;
        let mut store = Self { conn };
        store.init_pragmas_and_schema()?;
        Ok(store)
    }

    fn init_pragmas_and_schema(&mut self) -> Result<(), StoreError> {
        self.conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA foreign_keys = ON;
             PRAGMA busy_timeout = 5000;
             PRAGMA cache_size = -1024;
             PRAGMA temp_store = MEMORY;",
        )?;
        let tx = self.conn.transaction()?;
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS schema_migrations (
                version INTEGER PRIMARY KEY,
                applied_ts_ms INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS journal_log (
                era TEXT NOT NULL,
                seq INTEGER NOT NULL,
                ts_ms INTEGER NOT NULL,
                kind TEXT NOT NULL,
                symbol TEXT,
                message TEXT NOT NULL,
                data_json TEXT,
                PRIMARY KEY (era, seq)
            );
            CREATE INDEX IF NOT EXISTS idx_journal_era_ts ON journal_log(era, ts_ms DESC);
            CREATE INDEX IF NOT EXISTS idx_journal_era_kind ON journal_log(era, kind, ts_ms DESC);

            CREATE TABLE IF NOT EXISTS weight_updates_log (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                era TEXT NOT NULL,
                ts_ms INTEGER NOT NULL,
                predictor_id TEXT NOT NULL,
                updates INTEGER NOT NULL,
                error_bps REAL NOT NULL,
                payload_json TEXT NOT NULL,
                UNIQUE (era, predictor_id, updates)
            );

            CREATE TABLE IF NOT EXISTS ledger_fills (
                era TEXT NOT NULL,
                fill_id INTEGER NOT NULL,
                ts_ms INTEGER NOT NULL,
                symbol TEXT NOT NULL,
                side TEXT NOT NULL,
                qty_micro INTEGER NOT NULL,
                price_micro INTEGER NOT NULL,
                gross_micro INTEGER NOT NULL,
                fee_micro INTEGER NOT NULL,
                realized_pnl_micro INTEGER NOT NULL,
                reason TEXT NOT NULL,
                client_order_id TEXT,
                PRIMARY KEY (era, fill_id)
            );
            CREATE INDEX IF NOT EXISTS idx_fills_era_ts ON ledger_fills(era, ts_ms DESC);

            CREATE TABLE IF NOT EXISTS closed_trades (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                era TEXT NOT NULL,
                ts_ms INTEGER NOT NULL,
                symbol TEXT NOT NULL,
                qty_micro INTEGER NOT NULL,
                entry_price_micro INTEGER NOT NULL,
                exit_price_micro INTEGER NOT NULL,
                cost_basis_micro INTEGER NOT NULL,
                proceeds_micro INTEGER NOT NULL,
                fee_total_micro INTEGER NOT NULL,
                realized_pnl_micro INTEGER NOT NULL,
                bars_held INTEGER NOT NULL,
                exit_reason TEXT NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_closed_era_ts ON closed_trades(era, ts_ms DESC);

            CREATE TABLE IF NOT EXISTS balance_flows (
                flow_id TEXT PRIMARY KEY,
                era TEXT NOT NULL,
                ts_ms INTEGER NOT NULL,
                delta_micro INTEGER NOT NULL,
                tier INTEGER NOT NULL,
                status TEXT NOT NULL,
                classification TEXT NOT NULL,
                external_ref TEXT,
                note TEXT NOT NULL,
                resolved_ts_ms INTEGER
            );
            CREATE INDEX IF NOT EXISTS idx_flows_era_ts ON balance_flows(era, ts_ms DESC);

            CREATE TABLE IF NOT EXISTS equity_curve (
                era TEXT NOT NULL,
                ts_ms INTEGER NOT NULL,
                equity_micro INTEGER NOT NULL,
                cash_micro INTEGER NOT NULL,
                net_capital_micro INTEGER NOT NULL,
                twr_units_micro INTEGER NOT NULL,
                twr_nav_nano INTEGER NOT NULL,
                btc_mark_micro INTEGER NOT NULL,
                PRIMARY KEY (era, ts_ms)
            );

            CREATE TABLE IF NOT EXISTS monthly_statements (
                era TEXT NOT NULL,
                month_utc TEXT NOT NULL,
                open_micro INTEGER NOT NULL,
                added_micro INTEGER NOT NULL,
                outflow_micro INTEGER NOT NULL,
                gross_pnl_micro INTEGER NOT NULL,
                fees_micro INTEGER NOT NULL,
                net_pnl_micro INTEGER NOT NULL,
                close_micro INTEGER NOT NULL,
                drift_micro INTEGER NOT NULL,
                trades_count INTEGER NOT NULL,
                PRIMARY KEY (era, month_utc)
            );

            CREATE TABLE IF NOT EXISTS zakat_hawl_state (
                era TEXT PRIMARY KEY,
                hawl_start_ts_ms INTEGER,
                elapsed_lunar_days INTEGER NOT NULL,
                above_nisab INTEGER NOT NULL,
                purification_due_micro INTEGER NOT NULL,
                updated_ts_ms INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS purification_ledger (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                era TEXT NOT NULL,
                ts_ms INTEGER NOT NULL,
                symbol TEXT NOT NULL,
                trigger_reason TEXT NOT NULL,
                tainted_gain_micro INTEGER NOT NULL,
                status TEXT NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_purif_era_ts ON purification_ledger(era, ts_ms DESC);

            CREATE TABLE IF NOT EXISTS news_events (
                event_hash TEXT PRIMARY KEY,
                ts_ms INTEGER NOT NULL,
                source_id TEXT NOT NULL,
                actor TEXT NOT NULL,
                action_verb TEXT NOT NULL,
                symbol TEXT NOT NULL,
                horizon_bars INTEGER NOT NULL,
                polarity REAL NOT NULL,
                pagerank_weight REAL NOT NULL,
                headline_clean TEXT NOT NULL,
                matured_net_bps REAL
            );
            CREATE INDEX IF NOT EXISTS idx_news_ts ON news_events(ts_ms DESC);

            CREATE TABLE IF NOT EXISTS workspace_kv (
                key TEXT PRIMARY KEY,
                value_json TEXT NOT NULL,
                updated_ts_ms INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS workspace_prefs (
                id INTEGER PRIMARY KEY CHECK (id = 1),
                user_name TEXT NOT NULL DEFAULT '',
                card_order_json TEXT NOT NULL,
                collapsed_groups_json TEXT NOT NULL DEFAULT '{}',
                window_width INTEGER,
                window_height INTEGER,
                window_x INTEGER,
                window_y INTEGER,
                updated_ts_ms INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS notifications (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                dedup_key TEXT NOT NULL UNIQUE,
                category TEXT NOT NULL,
                severity TEXT NOT NULL,
                title TEXT NOT NULL,
                body TEXT NOT NULL,
                target_view TEXT NOT NULL DEFAULT 'overview',
                target_card TEXT NOT NULL DEFAULT '',
                is_read INTEGER NOT NULL DEFAULT 0,
                is_dismissed INTEGER NOT NULL DEFAULT 0,
                is_resolved INTEGER NOT NULL DEFAULT 0,
                occurrences INTEGER NOT NULL DEFAULT 1,
                created_ts_ms INTEGER NOT NULL,
                updated_ts_ms INTEGER NOT NULL,
                resolved_ts_ms INTEGER
            );
            CREATE INDEX IF NOT EXISTS idx_notifications_updated
                ON notifications(is_dismissed, updated_ts_ms DESC);

            CREATE TABLE IF NOT EXISTS historical_bars_cache (
                symbol TEXT NOT NULL,
                interval TEXT NOT NULL,
                fetched_ts_ms INTEGER NOT NULL,
                bars_json TEXT NOT NULL,
                PRIMARY KEY (symbol, interval)
            );

            CREATE TABLE IF NOT EXISTS decision_cycles_log (
                era TEXT NOT NULL,
                cycle_id INTEGER NOT NULL,
                decided_ts_ms INTEGER NOT NULL,
                portfolio_decision TEXT NOT NULL,
                old_history_summary TEXT NOT NULL,
                full_market_summary TEXT NOT NULL,
                current_situation_summary TEXT NOT NULL,
                payload_json TEXT NOT NULL,
                PRIMARY KEY (era, cycle_id)
            );
            CREATE INDEX IF NOT EXISTS idx_decision_cycles_era_ts
                ON decision_cycles_log(era, decided_ts_ms DESC);",
        )?;
        let already: Option<i64> = tx
            .query_row(
                "SELECT version FROM schema_migrations WHERE version = ?1",
                params![SCHEMA_VERSION],
                |r| r.get(0),
            )
            .optional()?;
        if already.is_none() {
            tx.execute(
                "INSERT INTO schema_migrations (version, applied_ts_ms) VALUES (?1, ?2)",
                params![SCHEMA_VERSION, now_unix_ms()],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn health_check(&self) -> Result<bool, StoreError> {
        let mode: String = self
            .conn
            .query_row("PRAGMA journal_mode", [], |r| r.get(0))?;
        let one: i64 = self.conn.query_row("SELECT 1", [], |r| r.get(0))?;
        Ok(one == 1 && (mode.eq_ignore_ascii_case("wal") || mode.eq_ignore_ascii_case("memory")))
    }

    pub fn flush_wal_checkpoint(&self) -> Result<(), StoreError> {
        let _ = self
            .conn
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get::<_, i64>(0));
        Ok(())
    }

    /// Drains all journal entries, weight updates, and fills newer than `cursor` from `Aras`
    /// into indexed SQLite WAL tables inside one atomic local transaction.
    pub fn drain_aras_outbox(
        &mut self,
        era: &str,
        aras: &Aras,
        cursor: &mut SyncCursor,
    ) -> Result<(usize, usize, usize), StoreError> {
        let new_j = aras.journal_since(cursor.last_journal_seq);
        let new_w = aras.weight_updates_since(cursor.last_weight_update);
        let new_f = aras.paper.fills_since(cursor.last_fill_id);
        if new_j.is_empty() && new_w.is_empty() && new_f.is_empty() {
            return Ok((0, 0, 0));
        }

        let tx = self.conn.transaction()?;
        let mut j_count = 0usize;
        let mut max_seq = cursor.last_journal_seq;
        {
            let mut stmt = tx.prepare_cached(
                "INSERT OR IGNORE INTO journal_log
                 (era, seq, ts_ms, kind, symbol, message, data_json)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            )?;
            for e in new_j {
                let data_json = e
                    .data
                    .as_ref()
                    .and_then(|v| serde_json::to_string(v).ok());
                stmt.execute(params![
                    era,
                    e.seq as i64,
                    e.ts_ms as i64,
                    e.kind,
                    e.symbol,
                    e.message,
                    data_json
                ])?;
                max_seq = max_seq.max(e.seq);
                j_count += 1;
            }
        }

        let mut w_count = 0usize;
        let mut max_upd = cursor.last_weight_update;
        {
            let mut stmt = tx.prepare_cached(
                "INSERT OR IGNORE INTO weight_updates_log
                 (era, ts_ms, predictor_id, updates, error_bps, payload_json)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )?;
            for w in new_w {
                let payload_json = serde_json::to_string(w).unwrap_or_else(|_| "{}".to_string());
                stmt.execute(params![
                    era,
                    w.ts_ms as i64,
                    w.predictor_id,
                    w.updates as i64,
                    w.error,
                    payload_json
                ])?;
                max_upd = max_upd.max(w.updates);
                w_count += 1;
            }
        }

        let mut f_count = 0usize;
        let mut max_fid = cursor.last_fill_id;
        {
            let mut stmt = tx.prepare_cached(
                "INSERT OR IGNORE INTO ledger_fills
                 (era, fill_id, ts_ms, symbol, side, qty_micro, price_micro, gross_micro, fee_micro, realized_pnl_micro, reason, client_order_id)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, NULL)",
            )?;
            for f in new_f {
                stmt.execute(params![
                    era,
                    f.id as i64,
                    f.ts_ms as i64,
                    f.symbol,
                    f.side,
                    f.qty,
                    f.price_micro,
                    f.gross_micro,
                    f.fee_micro,
                    f.realized_pnl_micro,
                    f.reason
                ])?;
                max_fid = max_fid.max(f.id);
                f_count += 1;
            }
        }

        tx.commit()?;
        cursor.last_journal_seq = max_seq;
        cursor.last_weight_update = max_upd;
        cursor.last_fill_id = max_fid;
        Ok((j_count, w_count, f_count))
    }

    pub fn load_sync_cursor(&self, era: &str) -> Result<SyncCursor, StoreError> {
        let last_journal_seq: i64 = self.conn.query_row(
            "SELECT COALESCE(MAX(seq), 0) FROM journal_log WHERE era = ?1",
            params![era],
            |r| r.get(0),
        )?;
        let last_weight_update: i64 = self.conn.query_row(
            "SELECT COALESCE(MAX(updates), 0) FROM weight_updates_log WHERE era = ?1",
            params![era],
            |r| r.get(0),
        )?;
        let last_fill_id: i64 = self.conn.query_row(
            "SELECT COALESCE(MAX(fill_id), 0) FROM ledger_fills WHERE era = ?1",
            params![era],
            |r| r.get(0),
        )?;
        Ok(SyncCursor {
            last_journal_seq: last_journal_seq.max(0) as u64,
            last_weight_update: last_weight_update.max(0) as u64,
            last_fill_id: last_fill_id.max(0) as u64,
        })
    }

    pub fn count_journal(&self, era: &str) -> Result<i64, StoreError> {
        Ok(self.conn.query_row(
            "SELECT COUNT(*) FROM journal_log WHERE era = ?1",
            params![era],
            |r| r.get(0),
        )?)
    }

    pub fn insert_journal_entry(&self, era: &str, e: &JournalEntry) -> Result<(), StoreError> {
        let data_json = e
            .data
            .as_ref()
            .and_then(|v| serde_json::to_string(v).ok());
        self.conn.execute(
            "INSERT OR IGNORE INTO journal_log
             (era, seq, ts_ms, kind, symbol, message, data_json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![era, e.seq as i64, e.ts_ms as i64, e.kind, e.symbol, e.message, data_json],
        )?;
        Ok(())
    }

    pub fn recent_journal(&self, era: &str, limit: usize) -> Result<Vec<JournalEntry>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT seq, ts_ms, kind, symbol, message, data_json
             FROM journal_log WHERE era = ?1
             ORDER BY seq DESC LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![era, limit as i64], |r| {
            let data_raw: Option<String> = r.get(5)?;
            let data = data_raw.and_then(|s| serde_json::from_str(&s).ok());
            Ok(JournalEntry {
                seq: r.get::<_, i64>(0)?.max(0) as u64,
                ts_ms: r.get::<_, i64>(1)?.max(0) as u64,
                kind: r.get(2)?,
                symbol: r.get(3)?,
                message: r.get(4)?,
                data,
            })
        })?;
        let mut out = Vec::new();
        for item in rows {
            out.push(item?);
        }
        Ok(out)
    }

    pub fn list_outcome_journal(
        &self,
        era: &str,
        limit: usize,
    ) -> Result<Vec<JournalEntry>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT seq, ts_ms, kind, symbol, message, data_json
             FROM journal_log
             WHERE era = ?1 AND kind = 'outcome'
             ORDER BY ts_ms DESC, seq DESC
             LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![era, limit as i64], |r| {
            let data_raw: Option<String> = r.get(5)?;
            let data = data_raw.and_then(|s| serde_json::from_str(&s).ok());
            Ok(JournalEntry {
                seq: r.get::<_, i64>(0)?.max(0) as u64,
                ts_ms: r.get::<_, i64>(1)?.max(0) as u64,
                kind: r.get(2)?,
                symbol: r.get(3)?,
                message: r.get(4)?,
                data,
            })
        })?;
        let mut out = Vec::new();
        for item in rows {
            out.push(item?);
        }
        out.reverse();
        Ok(out)
    }

    pub fn insert_fill(&self, era: &str, row: &LedgerFillRow) -> Result<(), StoreError> {
        self.conn.execute(
            "INSERT OR IGNORE INTO ledger_fills
             (era, fill_id, ts_ms, symbol, side, qty_micro, price_micro, gross_micro, fee_micro, realized_pnl_micro, reason, client_order_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                era,
                row.fill_id as i64,
                row.ts_ms,
                row.symbol,
                row.side,
                row.qty_micro,
                row.price_micro,
                row.gross_micro,
                row.fee_micro,
                row.realized_pnl_micro,
                row.reason,
                row.client_order_id
            ],
        )?;
        Ok(())
    }

    pub fn insert_fill_deduped(&self, era: &str, row: &LedgerFillRow) -> Result<bool, StoreError> {
        if let Some(cid) = row.client_order_id.as_deref() {
            let exists: Option<i64> = self
                .conn
                .query_row(
                    "SELECT 1 FROM ledger_fills WHERE era = ?1 AND client_order_id = ?2 LIMIT 1",
                    params![era, cid],
                    |r| r.get(0),
                )
                .optional()?;
            if exists.is_some() {
                return Ok(false);
            }
        }
        if row.reason.contains("Synced exchange") || row.client_order_id.is_none() {
            let exists: Option<i64> = self
                .conn
                .query_row(
                    "SELECT 1 FROM ledger_fills
                     WHERE era = ?1 AND symbol = ?2 AND side = ?3 AND qty_micro = ?4
                       AND ABS(ts_ms - ?5) <= 15000
                     LIMIT 1",
                    params![era, row.symbol, row.side, row.qty_micro, row.ts_ms],
                    |r| r.get(0),
                )
                .optional()?;
            if exists.is_some() {
                return Ok(false);
            }
        }
        let changes = self.conn.execute(
            "INSERT OR IGNORE INTO ledger_fills
             (era, fill_id, ts_ms, symbol, side, qty_micro, price_micro, gross_micro, fee_micro, realized_pnl_micro, reason, client_order_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                era,
                row.fill_id as i64,
                row.ts_ms,
                row.symbol,
                row.side,
                row.qty_micro,
                row.price_micro,
                row.gross_micro,
                row.fee_micro,
                row.realized_pnl_micro,
                row.reason,
                row.client_order_id
            ],
        )?;
        Ok(changes > 0)
    }

    pub fn dedupe_duplicate_local_fills(&self, era: &str) -> Result<usize, StoreError> {
        let tx = self.conn.unchecked_transaction()?;
        let pairs: Vec<(i64, String, i64, Option<String>)> = {
            let mut stmt = tx.prepare(
                "SELECT l.fill_id, l.client_order_id, e.fill_id, e.client_order_id
                 FROM ledger_fills l
                 JOIN ledger_fills e
                   ON e.era = l.era
                  AND e.symbol = l.symbol
                  AND e.side = l.side
                  AND e.qty_micro = l.qty_micro
                  AND ABS(e.ts_ms - l.ts_ms) <= 15000
                 WHERE l.era = ?1
                   AND l.reason = 'Calibrated Halal Spot execution'
                   AND l.client_order_id IS NOT NULL
                   AND e.reason = 'Synced exchange Spot fill'
                 ORDER BY l.fill_id ASC, ABS(e.ts_ms - l.ts_ms) ASC, e.fill_id ASC",
            )?;
            let rows = stmt.query_map(params![era], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, Option<String>>(3)?,
                ))
            })?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            out
        };

        let mut deleted_local = std::collections::BTreeSet::new();
        let mut assigned_exchange = std::collections::BTreeSet::new();
        let mut deleted = 0usize;
        for (local_fill_id, local_cid, ex_fill_id, ex_cid) in pairs {
            if !deleted_local.insert(local_fill_id) {
                continue;
            }
            if ex_cid.is_none() && assigned_exchange.insert(ex_fill_id) {
                tx.execute(
                    "UPDATE ledger_fills SET client_order_id = ?1
                     WHERE era = ?2 AND fill_id = ?3 AND client_order_id IS NULL",
                    params![local_cid, era, ex_fill_id],
                )?;
            }
            let changes = tx.execute(
                "DELETE FROM ledger_fills WHERE era = ?1 AND fill_id = ?2",
                params![era, local_fill_id],
            )?;
            deleted += changes;
        }
        tx.commit()?;
        Ok(deleted)
    }

    pub fn list_fills(&self, era: &str, limit: usize) -> Result<Vec<LedgerFillRow>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT era, fill_id, ts_ms, symbol, side, qty_micro, price_micro, gross_micro, fee_micro, realized_pnl_micro, reason, client_order_id
             FROM ledger_fills WHERE era = ?1 ORDER BY ts_ms DESC, fill_id DESC LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![era, limit as i64], |r| {
            Ok(LedgerFillRow {
                era: r.get(0)?,
                fill_id: r.get::<_, i64>(1)?.max(0) as u64,
                ts_ms: r.get(2)?,
                symbol: r.get(3)?,
                side: r.get(4)?,
                qty_micro: r.get(5)?,
                price_micro: r.get(6)?,
                gross_micro: r.get(7)?,
                fee_micro: r.get(8)?,
                realized_pnl_micro: r.get(9)?,
                reason: r.get(10)?,
                client_order_id: r.get(11)?,
            })
        })?;
        let mut out = Vec::new();
        for item in rows {
            out.push(item?);
        }
        Ok(out)
    }

    pub fn upsert_equity_point(&self, row: &EquityPointRow) -> Result<(), StoreError> {
        self.conn.execute(
            "INSERT OR REPLACE INTO equity_curve
             (era, ts_ms, equity_micro, cash_micro, net_capital_micro, twr_units_micro, twr_nav_nano, btc_mark_micro)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                row.era,
                row.ts_ms,
                row.equity_micro,
                row.cash_micro,
                row.net_capital_micro,
                row.twr_units_micro,
                row.twr_nav_nano,
                row.btc_mark_micro
            ],
        )?;
        Ok(())
    }

    pub fn list_equity_curve(&self, era: &str, limit: usize) -> Result<Vec<EquityPointRow>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT era, ts_ms, equity_micro, cash_micro, net_capital_micro, twr_units_micro, twr_nav_nano, btc_mark_micro
             FROM (SELECT * FROM equity_curve WHERE era = ?1 ORDER BY ts_ms DESC LIMIT ?2)
             ORDER BY ts_ms ASC",
        )?;
        let rows = stmt.query_map(params![era, limit as i64], |r| {
            Ok(EquityPointRow {
                era: r.get(0)?,
                ts_ms: r.get(1)?,
                equity_micro: r.get(2)?,
                cash_micro: r.get(3)?,
                net_capital_micro: r.get(4)?,
                twr_units_micro: r.get(5)?,
                twr_nav_nano: r.get(6)?,
                btc_mark_micro: r.get(7)?,
            })
        })?;
        let mut out = Vec::new();
        for item in rows {
            out.push(item?);
        }
        Ok(out)
    }

    pub fn upsert_monthly_statement(&self, row: &MonthlyStatementRow) -> Result<(), StoreError> {
        self.conn.execute(
            "INSERT OR REPLACE INTO monthly_statements
             (era, month_utc, open_micro, added_micro, outflow_micro, gross_pnl_micro, fees_micro, net_pnl_micro, close_micro, drift_micro, trades_count)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                row.era,
                row.month_utc,
                row.open_micro,
                row.added_micro,
                row.outflow_micro,
                row.gross_pnl_micro,
                row.fees_micro,
                row.net_pnl_micro,
                row.close_micro,
                row.drift_micro,
                row.trades_count
            ],
        )?;
        Ok(())
    }

    pub fn list_monthly_statements(&self, era: &str) -> Result<Vec<MonthlyStatementRow>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT era, month_utc, open_micro, added_micro, outflow_micro, gross_pnl_micro, fees_micro, net_pnl_micro, close_micro, drift_micro, trades_count
             FROM monthly_statements WHERE era = ?1 ORDER BY month_utc DESC",
        )?;
        let rows = stmt.query_map(params![era], |r| {
            Ok(MonthlyStatementRow {
                era: r.get(0)?,
                month_utc: r.get(1)?,
                open_micro: r.get(2)?,
                added_micro: r.get(3)?,
                outflow_micro: r.get(4)?,
                gross_pnl_micro: r.get(5)?,
                fees_micro: r.get(6)?,
                net_pnl_micro: r.get(7)?,
                close_micro: r.get(8)?,
                drift_micro: r.get(9)?,
                trades_count: r.get(10)?,
            })
        })?;
        let mut out = Vec::new();
        for item in rows {
            out.push(item?);
        }
        Ok(out)
    }

    pub fn get_monthly_statement(
        &self,
        era: &str,
        month_utc: &str,
    ) -> Result<Option<MonthlyStatementRow>, StoreError> {
        let row = self
            .conn
            .query_row(
                "SELECT era, month_utc, open_micro, added_micro, outflow_micro, gross_pnl_micro, fees_micro, net_pnl_micro, close_micro, drift_micro, trades_count
                 FROM monthly_statements WHERE era = ?1 AND month_utc = ?2",
                params![era, month_utc],
                |r| {
                    Ok(MonthlyStatementRow {
                        era: r.get(0)?,
                        month_utc: r.get(1)?,
                        open_micro: r.get(2)?,
                        added_micro: r.get(3)?,
                        outflow_micro: r.get(4)?,
                        gross_pnl_micro: r.get(5)?,
                        fees_micro: r.get(6)?,
                        net_pnl_micro: r.get(7)?,
                        close_micro: r.get(8)?,
                        drift_micro: r.get(9)?,
                        trades_count: r.get(10)?,
                    })
                },
            )
            .optional()?;
        Ok(row)
    }

    pub fn upsert_balance_flow(&self, row: &BalanceFlowRecord) -> Result<(), StoreError> {
        self.conn.execute(
            "INSERT OR REPLACE INTO balance_flows
             (flow_id, era, ts_ms, delta_micro, tier, status, classification, external_ref, note, resolved_ts_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                row.flow_id,
                row.era,
                row.ts_ms,
                row.delta_micro,
                row.tier as i64,
                row.status.as_str(),
                row.classification.as_str(),
                row.external_ref,
                row.note,
                row.resolved_ts_ms
            ],
        )?;
        Ok(())
    }

    pub fn list_balance_flows(&self, era: &str) -> Result<Vec<BalanceFlowRecord>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT flow_id, era, ts_ms, delta_micro, tier, status, classification, external_ref, note, resolved_ts_ms
             FROM balance_flows WHERE era = ?1 ORDER BY ts_ms DESC, flow_id DESC",
        )?;
        let rows = stmt.query_map(params![era], |r| {
            let status_str: String = r.get(5)?;
            let class_str: String = r.get(6)?;
            Ok(BalanceFlowRecord {
                flow_id: r.get(0)?,
                era: r.get(1)?,
                ts_ms: r.get(2)?,
                delta_micro: r.get(3)?,
                tier: r.get::<_, i64>(4)?.clamp(1, 3) as u8,
                status: FlowStatus::from_str(&status_str),
                classification: FlowClassification::from_str(&class_str),
                external_ref: r.get(7)?,
                note: r.get(8)?,
                resolved_ts_ms: r.get(9)?,
            })
        })?;
        let mut out = Vec::new();
        for item in rows {
            out.push(item?);
        }
        Ok(out)
    }

    pub fn resolve_balance_flow(
        &mut self,
        era: &str,
        flow_id: &str,
        classification: FlowClassification,
        resolved_ts_ms: i64,
    ) -> Result<FlowResolutionResult, StoreError> {
        let tx = self.conn.transaction()?;
        let row: Option<(i64, String)> = tx
            .query_row(
                "SELECT delta_micro, status FROM balance_flows WHERE era = ?1 AND flow_id = ?2",
                params![era, flow_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((delta_micro, prev_status)) = row else {
            return Err(StoreError::NotFound(format!("flow {flow_id} in era {era}")));
        };
        let already_resolved = prev_status == FlowStatus::Confirmed.as_str();
        let note = match classification {
            FlowClassification::PersonalTransfer => {
                "Confirmed as personal transfer. Net capital adjusted; trading profit untouched."
            }
            FlowClassification::ExchangeFee => {
                "Confirmed as exchange fee. Applied to fees; net capital untouched."
            }
            FlowClassification::MatchedDeposit => "Matched deposit adjusted cleanly.",
            FlowClassification::MatchedWithdrawal => "Matched withdrawal adjusted cleanly.",
            FlowClassification::InternalTransfer => "Matched internal transfer adjusted cleanly.",
            FlowClassification::Unmatched => "Pending classification.",
        };
        tx.execute(
            "UPDATE balance_flows
             SET status = ?1, classification = ?2, note = ?3, resolved_ts_ms = ?4
             WHERE era = ?5 AND flow_id = ?6",
            params![
                FlowStatus::Confirmed.as_str(),
                classification.as_str(),
                note,
                resolved_ts_ms,
                era,
                flow_id
            ],
        )?;
        let (capital_delta_micro, fee_delta_micro) = if already_resolved {
            (0, 0)
        } else {
            match classification {
                FlowClassification::PersonalTransfer => (delta_micro, 0),
                FlowClassification::ExchangeFee => (0, -delta_micro.abs()),
                _ => (0, 0),
            }
        };
        if !already_resolved {
            // Mirror adjustment into latest monthly statement inside the same atomic transaction.
            let latest_month: Option<String> = tx
                .query_row(
                    "SELECT month_utc FROM monthly_statements WHERE era = ?1 ORDER BY month_utc DESC LIMIT 1",
                    params![era],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(m) = latest_month {
                if capital_delta_micro > 0 {
                    tx.execute(
                        "UPDATE monthly_statements SET added_micro = added_micro + ?1, close_micro = close_micro + ?1 WHERE era = ?2 AND month_utc = ?3",
                        params![capital_delta_micro, era, m],
                    )?;
                } else if capital_delta_micro < 0 {
                    tx.execute(
                        "UPDATE monthly_statements SET outflow_micro = outflow_micro + ?1, close_micro = close_micro + ?1 WHERE era = ?2 AND month_utc = ?3",
                        params![capital_delta_micro, era, m],
                    )?;
                } else if fee_delta_micro != 0 {
                    tx.execute(
                        "UPDATE monthly_statements SET fees_micro = fees_micro + ?1, net_pnl_micro = net_pnl_micro + ?1 WHERE era = ?2 AND month_utc = ?3",
                        params![fee_delta_micro, era, m],
                    )?;
                }
            }
        }
        tx.commit()?;
        Ok(FlowResolutionResult {
            flow_id: flow_id.to_string(),
            classification,
            capital_delta_micro,
            fee_delta_micro,
            already_resolved,
        })
    }

    pub fn insert_purification(&self, era: &str, entry: &PurificationEntry) -> Result<(), StoreError> {
        self.conn.execute(
            "INSERT INTO purification_ledger
             (era, ts_ms, symbol, trigger_reason, tainted_gain_micro, status)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                era,
                entry.ts_ms,
                entry.symbol,
                entry.trigger_reason,
                entry.tainted_gain_micro,
                entry.status
            ],
        )?;
        Ok(())
    }

    pub fn list_purification(&self, era: &str) -> Result<Vec<PurificationEntry>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT ts_ms, symbol, trigger_reason, tainted_gain_micro, status
             FROM purification_ledger WHERE era = ?1 ORDER BY ts_ms DESC",
        )?;
        let rows = stmt.query_map(params![era], |r| {
            Ok(PurificationEntry {
                ts_ms: r.get(0)?,
                symbol: r.get(1)?,
                trigger_reason: r.get(2)?,
                tainted_gain_micro: r.get(3)?,
                status: r.get(4)?,
            })
        })?;
        let mut out = Vec::new();
        for item in rows {
            out.push(item?);
        }
        Ok(out)
    }

    pub fn upsert_zakat_hawl(
        &self,
        era: &str,
        hawl_start_ts_ms: Option<i64>,
        elapsed_lunar_days: u32,
        above_nisab: bool,
        purification_due_micro: i64,
        updated_ts_ms: i64,
    ) -> Result<(), StoreError> {
        self.conn.execute(
            "INSERT OR REPLACE INTO zakat_hawl_state
             (era, hawl_start_ts_ms, elapsed_lunar_days, above_nisab, purification_due_micro, updated_ts_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                era,
                hawl_start_ts_ms,
                elapsed_lunar_days as i64,
                if above_nisab { 1 } else { 0 },
                purification_due_micro,
                updated_ts_ms
            ],
        )?;
        Ok(())
    }

    pub fn load_zakat_hawl(&self, era: &str) -> Result<(Option<i64>, u32, bool, i64), StoreError> {
        let row = self
            .conn
            .query_row(
                "SELECT hawl_start_ts_ms, elapsed_lunar_days, above_nisab, purification_due_micro
                 FROM zakat_hawl_state WHERE era = ?1",
                params![era],
                |r| {
                    Ok((
                        r.get::<_, Option<i64>>(0)?,
                        r.get::<_, i64>(1)?.clamp(0, 354) as u32,
                        r.get::<_, i64>(2)? != 0,
                        r.get::<_, i64>(3)?,
                    ))
                },
            )
            .optional()?;
        Ok(row.unwrap_or((None, 0, false, 0)))
    }

    pub fn upsert_news_event(&self, row: &NewsEventRow) -> Result<(), StoreError> {
        self.conn.execute(
            "INSERT OR REPLACE INTO news_events
             (event_hash, ts_ms, source_id, actor, action_verb, symbol, horizon_bars, polarity, pagerank_weight, headline_clean, matured_net_bps)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                row.event_hash,
                row.ts_ms,
                row.source_id,
                row.actor,
                row.action_verb,
                row.symbol,
                row.horizon_bars,
                row.polarity,
                row.pagerank_weight,
                row.headline_clean,
                row.matured_net_bps
            ],
        )?;
        Ok(())
    }

    pub fn list_news_events(&self, limit: usize) -> Result<Vec<NewsEventRow>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT event_hash, ts_ms, source_id, actor, action_verb, symbol, horizon_bars, polarity, pagerank_weight, headline_clean, matured_net_bps
             FROM news_events ORDER BY ts_ms DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit as i64], |r| {
            Ok(NewsEventRow {
                event_hash: r.get(0)?,
                ts_ms: r.get(1)?,
                source_id: r.get(2)?,
                actor: r.get(3)?,
                action_verb: r.get(4)?,
                symbol: r.get(5)?,
                horizon_bars: r.get(6)?,
                polarity: r.get(7)?,
                pagerank_weight: r.get(8)?,
                headline_clean: r.get(9)?,
                matured_net_bps: r.get(10)?,
            })
        })?;
        let mut out = Vec::new();
        for item in rows {
            out.push(item?);
        }
        Ok(out)
    }

    pub fn set_kv(&self, key: &str, value: &serde_json::Value) -> Result<(), StoreError> {
        let json_str =
            serde_json::to_string(value).map_err(|e| StoreError::Validation(e.to_string()))?;
        self.conn.execute(
            "INSERT OR REPLACE INTO workspace_kv (key, value_json, updated_ts_ms)
             VALUES (?1, ?2, ?3)",
            params![key, json_str, now_unix_ms()],
        )?;
        Ok(())
    }

    pub fn get_kv(&self, key: &str) -> Result<Option<serde_json::Value>, StoreError> {
        let raw: Option<String> = self
            .conn
            .query_row(
                "SELECT value_json FROM workspace_kv WHERE key = ?1",
                params![key],
                |r| r.get(0),
            )
            .optional()?;
        match raw {
            Some(s) => serde_json::from_str(&s)
                .map(Some)
                .map_err(|e| StoreError::Validation(e.to_string())),
            None => Ok(None),
        }
    }

    pub fn save_holdings(
        &self,
        era: &str,
        holdings: &[PortfolioHoldingRow],
    ) -> Result<(), StoreError> {
        let val =
            serde_json::to_value(holdings).map_err(|e| StoreError::Validation(e.to_string()))?;
        self.set_kv(&format!("holdings:{era}"), &val)
    }

    pub fn load_holdings(&self, era: &str) -> Result<Vec<PortfolioHoldingRow>, StoreError> {
        match self.get_kv(&format!("holdings:{era}"))? {
            Some(v) => serde_json::from_value(v).map_err(|e| StoreError::Validation(e.to_string())),
            None => Ok(Vec::new()),
        }
    }

    pub fn shrink_memory(&self) {
        let _ = self.conn.execute_batch("PRAGMA shrink_memory;");
    }

    pub fn snapshot_sqlite_bytes(&self, tmp_backup_path: &Path) -> Result<Vec<u8>, StoreError> {
        let _ = fs::remove_file(tmp_backup_path);
        let escaped = tmp_backup_path
            .to_string_lossy()
            .replace('\'', "''");
        self.conn
            .execute_batch(&format!("VACUUM INTO '{escaped}';"))?;
        if let Ok(tmp_conn) = Connection::open(tmp_backup_path) {
            let _ = tmp_conn.execute_batch(
                "DELETE FROM historical_bars_cache;
                 DELETE FROM decision_cycles_log
                  WHERE rowid NOT IN (
                      SELECT rowid FROM decision_cycles_log
                      ORDER BY decided_ts_ms DESC, cycle_id DESC
                      LIMIT 8
                  );
                 VACUUM;",
            );
        }
        let bytes = fs::read(tmp_backup_path)
            .map_err(|e| StoreError::Io(format!("read sqlite backup: {e}")))?;
        let _ = fs::remove_file(tmp_backup_path);
        self.shrink_memory();
        Ok(bytes)
    }

    // -------------------------------------------------------------------------
    // Workspace Preferences (`workspace_prefs` table) & Window Geometry
    // -------------------------------------------------------------------------

    pub fn load_workspace_prefs(&self) -> Result<WorkspacePrefs, StoreError> {
        let row = self
            .conn
            .query_row(
                "SELECT user_name, card_order_json, collapsed_groups_json,
                        window_width, window_height, window_x, window_y, updated_ts_ms
                 FROM workspace_prefs WHERE id = 1",
                [],
                |r| {
                    let raw_name: String = r.get(0)?;
                    let raw_order: String = r.get(1)?;
                    let raw_groups: String = r.get(2)?;
                    let ww: Option<i64> = r.get(3)?;
                    let wh: Option<i64> = r.get(4)?;
                    let wx: Option<i64> = r.get(5)?;
                    let wy: Option<i64> = r.get(6)?;
                    let upd: i64 = r.get(7)?;
                    Ok((raw_name, raw_order, raw_groups, ww, wh, wx, wy, upd))
                },
            )
            .optional()?;

        if let Some((raw_name, raw_order, raw_groups, ww, wh, wx, wy, upd)) = row {
            let parsed_order: Vec<String> = serde_json::from_str(&raw_order).unwrap_or_default();
            let parsed_groups: BTreeMap<String, bool> =
                serde_json::from_str(&raw_groups).unwrap_or_default();
            let window_geometry = match (ww, wh) {
                (Some(w), Some(h)) if w > 0 && h > 0 => Some(WindowGeometry::clamp_valid(
                    w as u32,
                    h as u32,
                    wx.map(|v| v as i32),
                    wy.map(|v| v as i32),
                )),
                _ => None,
            };
            return Ok(WorkspacePrefs {
                user_name: sanitize_user_name(&raw_name),
                card_order: normalize_card_order_lossy(&parsed_order),
                collapsed_groups: sanitize_collapsed_groups(&parsed_groups),
                window_geometry,
                updated_ts_ms: upd,
            });
        }

        // Backfill seamlessly from any legacy `workspace` KV JSON if present.
        let mut prefs = WorkspacePrefs::default();
        if let Ok(Some(ws)) = self.get_kv("workspace") {
            if let Some(name) = ws
                .get("user_name")
                .or_else(|| ws.get("userName"))
                .and_then(|v| v.as_str())
            {
                prefs.user_name = sanitize_user_name(name);
            }
            if let Some(arr) = ws
                .get("card_order")
                .or_else(|| ws.get("cardOrder"))
                .and_then(|v| v.as_array())
            {
                let items: Vec<String> = arr
                    .iter()
                    .filter_map(|x| x.as_str().map(str::to_string))
                    .collect();
                if !items.is_empty() {
                    prefs.card_order = normalize_card_order_lossy(&items);
                }
            }
            if let Some(obj) = ws
                .get("collapsed_groups")
                .or_else(|| ws.get("collapsedGroups"))
                .and_then(|v| v.as_object())
            {
                let mut map = BTreeMap::new();
                for (k, v) in obj {
                    if let Some(b) = v.as_bool() {
                        map.insert(k.clone(), b);
                    }
                }
                prefs.collapsed_groups = sanitize_collapsed_groups(&map);
            }
        }
        let _ = self.save_workspace_prefs(&prefs);
        Ok(prefs)
    }

    pub fn save_workspace_prefs(&self, prefs: &WorkspacePrefs) -> Result<(), StoreError> {
        let clean_name = sanitize_user_name(&prefs.user_name);
        let clean_order = normalize_card_order_lossy(&prefs.card_order);
        let clean_groups = sanitize_collapsed_groups(&prefs.collapsed_groups);
        let order_json = serde_json::to_string(&clean_order)
            .map_err(|e| StoreError::Validation(e.to_string()))?;
        let groups_json = serde_json::to_string(&clean_groups)
            .map_err(|e| StoreError::Validation(e.to_string()))?;
        let (ww, wh, wx, wy) = match prefs.window_geometry.as_ref() {
            Some(g) => {
                let c = WindowGeometry::clamp_valid(g.width, g.height, g.x, g.y);
                (
                    Some(c.width as i64),
                    Some(c.height as i64),
                    c.x.map(|v| v as i64),
                    c.y.map(|v| v as i64),
                )
            }
            None => (None, None, None, None),
        };
        let ts = if prefs.updated_ts_ms > 0 {
            prefs.updated_ts_ms
        } else {
            now_unix_ms()
        };
        self.conn.execute(
            "INSERT INTO workspace_prefs
             (id, user_name, card_order_json, collapsed_groups_json,
              window_width, window_height, window_x, window_y, updated_ts_ms)
             VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(id) DO UPDATE SET
                user_name = excluded.user_name,
                card_order_json = excluded.card_order_json,
                collapsed_groups_json = excluded.collapsed_groups_json,
                window_width = COALESCE(excluded.window_width, workspace_prefs.window_width),
                window_height = COALESCE(excluded.window_height, workspace_prefs.window_height),
                window_x = COALESCE(excluded.window_x, workspace_prefs.window_x),
                window_y = COALESCE(excluded.window_y, workspace_prefs.window_y),
                updated_ts_ms = excluded.updated_ts_ms",
            params![clean_name, order_json, groups_json, ww, wh, wx, wy, ts],
        )?;
        Ok(())
    }

    pub fn patch_workspace_prefs(
        &self,
        patch: &WorkspacePrefsPatch,
    ) -> Result<WorkspacePrefs, StoreError> {
        let mut cur = self.load_workspace_prefs()?;
        if let Some(ref name) = patch.user_name {
            cur.user_name = sanitize_user_name(name);
        }
        if patch.reset_card_order == Some(true) {
            cur.card_order = default_card_order_vec();
        } else if let Some(ref order) = patch.card_order {
            cur.card_order = validate_card_order(order)?;
        }
        if let Some(ref groups) = patch.collapsed_groups {
            let clean = sanitize_collapsed_groups(groups);
            if patch.replace_collapsed_groups == Some(true) {
                cur.collapsed_groups = clean;
            } else {
                for (k, v) in clean {
                    cur.collapsed_groups.insert(k, v);
                }
                if cur.collapsed_groups.len() > 256 {
                    cur.collapsed_groups = sanitize_collapsed_groups(&cur.collapsed_groups);
                }
            }
        }
        if let Some(ref geom) = patch.window_geometry {
            cur.window_geometry = Some(WindowGeometry::clamp_valid(
                geom.width,
                geom.height,
                geom.x,
                geom.y,
            ));
        }
        cur.updated_ts_ms = now_unix_ms();
        self.save_workspace_prefs(&cur)?;
        Ok(cur)
    }

    pub fn save_window_geometry(&self, geom: &WindowGeometry) -> Result<(), StoreError> {
        let clamped = WindowGeometry::clamp_valid(geom.width, geom.height, geom.x, geom.y);
        let mut cur = self.load_workspace_prefs()?;
        cur.window_geometry = Some(clamped);
        cur.updated_ts_ms = now_unix_ms();
        self.save_workspace_prefs(&cur)
    }

    pub fn load_window_geometry(&self) -> Result<Option<WindowGeometry>, StoreError> {
        Ok(self.load_workspace_prefs()?.window_geometry)
    }

    // -------------------------------------------------------------------------
    // Full-Lifecycle Notification Center (`notifications` table) & Reconciler
    // -------------------------------------------------------------------------

    fn query_notification_by_key(
        &self,
        dedup_key: &str,
    ) -> Result<Option<NotificationRecord>, StoreError> {
        let key = normalize_dedup_key(dedup_key);
        let rec = self
            .conn
            .query_row(
                "SELECT id, dedup_key, category, severity, title, body, target_view, target_card,
                        is_read, is_dismissed, is_resolved, occurrences,
                        created_ts_ms, updated_ts_ms, resolved_ts_ms
                 FROM notifications WHERE dedup_key = ?1",
                params![key],
                |r| {
                    Ok(notifications::build_notification_record(
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                        r.get(6)?,
                        r.get(7)?,
                        r.get::<_, i64>(8)? != 0,
                        r.get::<_, i64>(9)? != 0,
                        r.get::<_, i64>(10)? != 0,
                        r.get(11)?,
                        r.get(12)?,
                        r.get(13)?,
                        r.get(14)?,
                    ))
                },
            )
            .optional()?;
        Ok(rec)
    }

    pub fn upsert_notification(
        &self,
        req: &NotificationUpsert<'_>,
    ) -> Result<NotificationRecord, StoreError> {
        let key = normalize_dedup_key(req.dedup_key);
        if key.is_empty() {
            return Err(StoreError::Validation(
                "Notification dedup key cannot be empty.".to_string(),
            ));
        }
        let category = normalize_category(req.category);
        let severity = normalize_severity(req.severity);
        let title = clean_notification_copy(req.title);
        let body = clean_notification_copy(req.body);
        let target_view = if req.target_view.trim().eq_ignore_ascii_case("settings") {
            "settings"
        } else {
            "overview"
        };
        let target_card = req.target_card.trim().to_ascii_lowercase();
        let ts = if req.now_ms > 0 {
            req.now_ms
        } else {
            now_unix_ms()
        };
        let resolved_int = if req.resolved { 1_i64 } else { 0_i64 };
        let resolved_ts: Option<i64> = if req.resolved { Some(ts) } else { None };

        if let Some(existing) = self.query_notification_by_key(&key)? {
            let next_occ = if req.increment_occurrence {
                existing.occurrences.saturating_add(1)
            } else {
                existing.occurrences.max(1)
            };
            let next_read = if req.reopen_unread {
                0_i64
            } else if existing.is_read {
                1_i64
            } else {
                0_i64
            };
            let next_dismissed = if req.reopen_unread {
                0_i64
            } else if existing.is_dismissed {
                1_i64
            } else {
                0_i64
            };
            self.conn.execute(
                "UPDATE notifications
                 SET category = ?1,
                     severity = ?2,
                     title = ?3,
                     body = ?4,
                     target_view = ?5,
                     target_card = ?6,
                     is_read = ?7,
                     is_dismissed = ?8,
                     is_resolved = ?9,
                     occurrences = ?10,
                     updated_ts_ms = ?11,
                     resolved_ts_ms = ?12
                 WHERE dedup_key = ?13",
                params![
                    category,
                    severity,
                    title,
                    body,
                    target_view,
                    target_card,
                    next_read,
                    next_dismissed,
                    resolved_int,
                    next_occ,
                    ts,
                    resolved_ts,
                    key
                ],
            )?;
        } else {
            self.conn.execute(
                "INSERT INTO notifications
                 (dedup_key, category, severity, title, body, target_view, target_card,
                  is_read, is_dismissed, is_resolved, occurrences, created_ts_ms, updated_ts_ms, resolved_ts_ms)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0, 0, ?8, 1, ?9, ?9, ?10)",
                params![
                    key,
                    category,
                    severity,
                    title,
                    body,
                    target_view,
                    target_card,
                    resolved_int,
                    ts,
                    resolved_ts
                ],
            )?;
        }

        self.query_notification_by_key(&key)?
            .ok_or_else(|| StoreError::NotFound(format!("notification {key}")))
    }

    /// Resolves an existing notification in-place when an internal pipeline resolves a condition.
    pub fn resolve_notification(
        &self,
        dedup_key: &str,
        severity: &str,
        title: &str,
        body: &str,
        mark_read: bool,
        now_ms: i64,
    ) -> Result<Option<NotificationRecord>, StoreError> {
        let key = normalize_dedup_key(dedup_key);
        let Some(existing) = self.query_notification_by_key(&key)? else {
            return Ok(None);
        };
        let ts = if now_ms > 0 { now_ms } else { now_unix_ms() };
        let clean_sev = normalize_severity(severity);
        let clean_title = if title.trim().is_empty() {
            existing.title.clone()
        } else {
            clean_notification_copy(title)
        };
        let clean_body = if body.trim().is_empty() {
            existing.body.clone()
        } else {
            clean_notification_copy(body)
        };
        let next_read = if mark_read || existing.is_read {
            1_i64
        } else {
            0_i64
        };
        self.conn.execute(
            "UPDATE notifications
             SET severity = ?1,
                 title = ?2,
                 body = ?3,
                 is_read = ?4,
                 is_resolved = 1,
                 updated_ts_ms = ?5,
                 resolved_ts_ms = ?5
             WHERE dedup_key = ?6",
            params![clean_sev, clean_title, clean_body, next_read, ts, key],
        )?;
        self.query_notification_by_key(&key)
    }

    pub fn list_notifications(
        &self,
        include_dismissed: bool,
        limit: usize,
    ) -> Result<Vec<NotificationRecord>, StoreError> {
        let lim = limit.clamp(1, 200) as i64;
        let sql = if include_dismissed {
            "SELECT id, dedup_key, category, severity, title, body, target_view, target_card,
                    is_read, is_dismissed, is_resolved, occurrences,
                    created_ts_ms, updated_ts_ms, resolved_ts_ms
             FROM notifications
             ORDER BY updated_ts_ms DESC, id DESC LIMIT ?1"
        } else {
            "SELECT id, dedup_key, category, severity, title, body, target_view, target_card,
                    is_read, is_dismissed, is_resolved, occurrences,
                    created_ts_ms, updated_ts_ms, resolved_ts_ms
             FROM notifications
             WHERE is_dismissed = 0
             ORDER BY updated_ts_ms DESC, id DESC LIMIT ?1"
        };
        let mut stmt = self.conn.prepare(sql)?;
        let rows = stmt.query_map(params![lim], |r| {
            Ok(notifications::build_notification_record(
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
                r.get(7)?,
                r.get::<_, i64>(8)? != 0,
                r.get::<_, i64>(9)? != 0,
                r.get::<_, i64>(10)? != 0,
                r.get(11)?,
                r.get(12)?,
                r.get(13)?,
                r.get(14)?,
            ))
        })?;
        let mut out = Vec::new();
        for item in rows {
            out.push(item?);
        }
        Ok(out)
    }

    pub fn unread_notifications_count(&self) -> Result<usize, StoreError> {
        let cnt: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM notifications WHERE is_dismissed = 0 AND is_read = 0",
            [],
            |r| r.get(0),
        )?;
        Ok(cnt.max(0) as usize)
    }

    pub fn apply_notification_action(
        &mut self,
        action: &NotificationAction,
        now_ms: i64,
    ) -> Result<usize, StoreError> {
        let ts = if now_ms > 0 { now_ms } else { now_unix_ms() };
        let changed = match action {
            NotificationAction::MarkRead { id, dedup_key } => {
                if let Some(nid) = id {
                    self.conn.execute(
                        "UPDATE notifications SET is_read = 1 WHERE id = ?1",
                        params![nid],
                    )?
                } else if let Some(ref k) = dedup_key {
                    self.conn.execute(
                        "UPDATE notifications SET is_read = 1 WHERE dedup_key = ?1",
                        params![normalize_dedup_key(k)],
                    )?
                } else {
                    0
                }
            }
            NotificationAction::MarkAllRead => {
                self.conn.execute(
                    "UPDATE notifications SET is_read = 1 WHERE is_dismissed = 0 AND is_read = 0",
                    [],
                )?
            }
            NotificationAction::Dismiss { id, dedup_key } => {
                if let Some(nid) = id {
                    self.conn.execute(
                        "UPDATE notifications SET is_dismissed = 1, is_read = 1 WHERE id = ?1",
                        params![nid],
                    )?
                } else if let Some(ref k) = dedup_key {
                    self.conn.execute(
                        "UPDATE notifications SET is_dismissed = 1, is_read = 1 WHERE dedup_key = ?1",
                        params![normalize_dedup_key(k)],
                    )?
                } else {
                    0
                }
            }
            NotificationAction::ClearAll => {
                self.conn.execute(
                    "UPDATE notifications SET is_dismissed = 1, is_read = 1 WHERE is_dismissed = 0",
                    [],
                )?
            }
            NotificationAction::Resolve { id, dedup_key } => {
                if let Some(nid) = id {
                    self.conn.execute(
                        "UPDATE notifications SET is_resolved = 1, is_read = 1, resolved_ts_ms = ?1, updated_ts_ms = ?1 WHERE id = ?2",
                        params![ts, nid],
                    )?
                } else if let Some(ref k) = dedup_key {
                    self.conn.execute(
                        "UPDATE notifications SET is_resolved = 1, is_read = 1, resolved_ts_ms = ?1, updated_ts_ms = ?1 WHERE dedup_key = ?2",
                        params![ts, normalize_dedup_key(k)],
                    )?
                } else {
                    0
                }
            }
        };
        Ok(changed)
    }

    /// Deterministic startup notification reconciler:
    /// 1. Deduplicates/normalizes any legacy rows (case/whitespace `dedup_key` collisions & copy hygiene).
    /// 2. Synchronizes `balance_flow:<id>` notifications with `balance_flows` status in `era`.
    /// 3. Synchronizes `binance_connection` and `engine_pause_state` so Notification Center never
    ///    contradicts live vault or engine state.
    pub fn reconcile_notifications_on_startup(
        &mut self,
        era: &str,
        api_key_connected: bool,
        venue_label: &str,
        paused: bool,
        now_ms: i64,
    ) -> Result<usize, StoreError> {
        let ts = if now_ms > 0 { now_ms } else { now_unix_ms() };
        let mut adjustments = 0usize;

        // 1. Clean and merge any legacy duplicate `dedup_key` variants or dirty copy.
        let existing_all = self.list_notifications(true, 200)?;
        let mut by_norm_key: BTreeMap<String, Vec<NotificationRecord>> = BTreeMap::new();
        for row in existing_all {
            by_norm_key
                .entry(normalize_dedup_key(&row.dedup_key))
                .or_default()
                .push(row);
        }
        {
            let tx = self.conn.transaction()?;
            for (norm_key, mut group) in by_norm_key {
                if norm_key.is_empty() {
                    for g in group {
                        tx.execute("DELETE FROM notifications WHERE id = ?1", params![g.id])?;
                        adjustments += 1;
                    }
                    continue;
                }
                group.sort_by(|a, b| b.updated_ts_ms.cmp(&a.updated_ts_ms).then_with(|| b.id.cmp(&a.id)));
                let keeper = &group[0];
                let total_occ: i64 = group.iter().map(|g| g.occurrences.max(1)).sum();
                let clean_t = clean_notification_copy(&keeper.title);
                let clean_b = clean_notification_copy(&keeper.body);
                if group.len() > 1 {
                    for dup in &group[1..] {
                        tx.execute("DELETE FROM notifications WHERE id = ?1", params![dup.id])?;
                        adjustments += 1;
                    }
                }
                if keeper.dedup_key != norm_key
                    || keeper.occurrences != total_occ
                    || keeper.title != clean_t
                    || keeper.body != clean_b
                {
                    tx.execute(
                        "UPDATE notifications
                         SET dedup_key = ?1, occurrences = ?2, title = ?3, body = ?4
                         WHERE id = ?5",
                        params![norm_key, total_occ, clean_t, clean_b, keeper.id],
                    )?;
                    adjustments += 1;
                }
            }
            tx.commit()?;
        }

        // 2. Reconcile `balance_flows` for current `era`.
        let flows = self.list_balance_flows(era)?;
        for flow in flows {
            let dkey = format!("balance_flow:{}", flow.flow_id);
            match flow.status {
                FlowStatus::Quarantined => {
                    if self.query_notification_by_key(&dkey)?.is_none() {
                        let amt = format_micro_usd(flow.delta_micro.abs());
                        let dir = if flow.delta_micro >= 0 {
                            "inflow"
                        } else {
                            "outflow"
                        };
                        self.upsert_notification(&NotificationUpsert {
                            dedup_key: &dkey,
                            category: "accounting",
                            severity: "warning",
                            title: "Balance change awaiting confirmation",
                            body: &format!(
                                "Unmatched {amt} {dir} isolated safely from trading profit. Confirm classification in Statements."
                            ),
                            target_view: "overview",
                            target_card: "statements",
                            resolved: false,
                            increment_occurrence: false,
                            reopen_unread: false,
                            now_ms: flow.ts_ms.max(1),
                        })?;
                        adjustments += 1;
                    }
                }
                FlowStatus::Confirmed | FlowStatus::Adjusted => {
                    if let Some(existing) = self.query_notification_by_key(&dkey)? {
                        if !existing.is_resolved {
                            self.resolve_notification(
                                &dkey,
                                "success",
                                "Balance change classified",
                                "Capital accounting reconciled cleanly with trading profit isolated.",
                                true,
                                flow.resolved_ts_ms.unwrap_or(ts),
                            )?;
                            adjustments += 1;
                        }
                    }
                }
            }
        }

        // 3. Reconcile `binance_connection` if stale state contradicts current vault status.
        if let Some(conn_notif) = self.query_notification_by_key("binance_connection")? {
            if api_key_connected && !conn_notif.is_resolved {
                self.resolve_notification(
                    "binance_connection",
                    "success",
                    &format!("Binance {venue_label} connected"),
                    "Spot permissions verified with withdrawals disabled.",
                    false,
                    ts,
                )?;
                adjustments += 1;
            } else if !api_key_connected && conn_notif.is_resolved && conn_notif.severity == "success" {
                self.upsert_notification(&NotificationUpsert {
                    dedup_key: "binance_connection",
                    category: "exchange",
                    severity: "info",
                    title: "Exchange key disconnected",
                    body: "Execution is paused while passive market observation continues.",
                    target_view: "settings",
                    target_card: "",
                    resolved: true,
                    increment_occurrence: false,
                    reopen_unread: false,
                    now_ms: ts,
                })?;
                adjustments += 1;
            }
        }

        // 4. Reconcile `engine_pause_state` if present.
        if let Some(eng_notif) = self.query_notification_by_key("engine_pause_state")? {
            let expected_title = if paused {
                "Spot execution paused"
            } else {
                "Spot execution active"
            };
            if !eng_notif.is_resolved || eng_notif.title != expected_title {
                self.resolve_notification(
                    "engine_pause_state",
                    if paused { "info" } else { "success" },
                    expected_title,
                    if paused {
                        "No orders will be sent. Live prices and passive observation remain active."
                    } else {
                        "Calibrated 1x Halal Spot protection and reserve limits are active."
                    },
                    true,
                    ts,
                )?;
                adjustments += 1;
            }
        }

        Ok(adjustments)
    }

    /// Losslessly migrates any pre-upgrade desktop `era = 'testnet'` records and KV entries
    /// into canonical `era = 'paper'`, preserving strict `"live"` vs `"paper"` era isolation.
    pub fn normalize_paper_era(&mut self) -> Result<(), StoreError> {
        let tx = self.conn.transaction()?;
        for table in [
            "journal_log",
            "weight_updates_log",
            "ledger_fills",
            "closed_trades",
            "balance_flows",
            "equity_curve",
            "monthly_statements",
            "zakat_hawl_state",
            "purification_ledger",
            "decision_cycles_log",
        ] {
            tx.execute(
                &format!("UPDATE OR IGNORE {table} SET era = 'paper' WHERE era = 'testnet'"),
                [],
            )?;
            tx.execute(
                &format!("DELETE FROM {table} WHERE era = 'testnet'"),
                [],
            )?;
        }

        for prefix in [
            "accounting",
            "holdings",
            "calibration",
            "trade_cursors",
            "holding_baseline_px",
            "held_floors",
            "halted_orders",
        ] {
            let old_key = format!("{prefix}:testnet");
            let new_key = format!("{prefix}:paper");
            let old_val: Option<(String, i64)> = tx
                .query_row(
                    "SELECT value_json, updated_ts_ms FROM workspace_kv WHERE key = ?1",
                    params![old_key],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            if let Some((val_json, upd_ms)) = old_val {
                let has_new: Option<i64> = tx
                    .query_row(
                        "SELECT updated_ts_ms FROM workspace_kv WHERE key = ?1",
                        params![new_key],
                        |r| r.get(0),
                    )
                    .optional()?;
                if has_new.is_none() {
                    tx.execute(
                        "INSERT INTO workspace_kv (key, value_json, updated_ts_ms) VALUES (?1, ?2, ?3)",
                        params![new_key, val_json, upd_ms],
                    )?;
                }
                tx.execute("DELETE FROM workspace_kv WHERE key = ?1", params![old_key])?;
            }
        }

        tx.commit()?;
        Ok(())
    }

    // -------------------------------------------------------------------------
    // Old History Cache (`1d` / `4h` multi-week klines) & 10-Minute Decision Log
    // -------------------------------------------------------------------------

    pub fn save_historical_bars(
        &self,
        symbol: &str,
        interval: &str,
        fetched_ts_ms: i64,
        bars: &[sbta_aras::Bar],
    ) -> Result<(), StoreError> {
        let sym = symbol.trim().to_ascii_uppercase();
        let iv = interval.trim().to_ascii_lowercase();
        let bars_json =
            serde_json::to_string(bars).map_err(|e| StoreError::Validation(e.to_string()))?;
        self.conn.execute(
            "INSERT OR REPLACE INTO historical_bars_cache
             (symbol, interval, fetched_ts_ms, bars_json)
             VALUES (?1, ?2, ?3, ?4)",
            params![sym, iv, fetched_ts_ms, bars_json],
        )?;
        Ok(())
    }

    pub fn load_historical_bars(
        &self,
        symbol: &str,
        interval: &str,
    ) -> Result<Option<(i64, Vec<sbta_aras::Bar>)>, StoreError> {
        let sym = symbol.trim().to_ascii_uppercase();
        let iv = interval.trim().to_ascii_lowercase();
        let row: Option<(i64, String)> = self
            .conn
            .query_row(
                "SELECT fetched_ts_ms, bars_json FROM historical_bars_cache
                 WHERE symbol = ?1 AND interval = ?2",
                params![sym, iv],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        match row {
            Some((ts, raw)) => {
                let bars: Vec<sbta_aras::Bar> = serde_json::from_str(&raw)
                    .map_err(|e| StoreError::Validation(e.to_string()))?;
                Ok(Some((ts, bars)))
            }
            None => Ok(None),
        }
    }

    pub fn load_all_historical_bars(
        &self,
        interval: &str,
    ) -> Result<BTreeMap<String, (i64, Vec<sbta_aras::Bar>)>, StoreError> {
        let iv = interval.trim().to_ascii_lowercase();
        let mut stmt = self.conn.prepare(
            "SELECT symbol, fetched_ts_ms, bars_json
             FROM historical_bars_cache WHERE interval = ?1",
        )?;
        let rows = stmt.query_map(params![iv], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?;
        let mut out = BTreeMap::new();
        for item in rows {
            let (sym, ts, raw) = item?;
            if let Ok(bars) = serde_json::from_str::<Vec<sbta_aras::Bar>>(&raw) {
                out.insert(sym, (ts, bars));
            }
        }
        Ok(out)
    }

    pub fn upsert_decision_cycle(&self, row: &DecisionCycleRow) -> Result<(), StoreError> {
        self.conn.execute(
            "INSERT OR REPLACE INTO decision_cycles_log
             (era, cycle_id, decided_ts_ms, portfolio_decision,
              old_history_summary, full_market_summary, current_situation_summary, payload_json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                row.era,
                row.cycle_id as i64,
                row.decided_ts_ms,
                row.portfolio_decision,
                clean_notification_copy(&row.old_history_summary),
                clean_notification_copy(&row.full_market_summary),
                clean_notification_copy(&row.current_situation_summary),
                row.payload_json
            ],
        )?;
        let _ = self.conn.execute(
            "DELETE FROM decision_cycles_log
              WHERE era = ?1
                AND cycle_id NOT IN (
                    SELECT cycle_id FROM decision_cycles_log
                    WHERE era = ?1
                    ORDER BY decided_ts_ms DESC, cycle_id DESC
                    LIMIT 144
                )",
            params![row.era],
        );
        Ok(())
    }

    pub fn latest_decision_cycle(&self, era: &str) -> Result<Option<DecisionCycleRow>, StoreError> {
        let row = self
            .conn
            .query_row(
                "SELECT era, cycle_id, decided_ts_ms, portfolio_decision,
                        old_history_summary, full_market_summary, current_situation_summary, payload_json
                 FROM decision_cycles_log
                 WHERE era = ?1
                 ORDER BY decided_ts_ms DESC, cycle_id DESC
                 LIMIT 1",
                params![era],
                |r| {
                    Ok(DecisionCycleRow {
                        era: r.get(0)?,
                        cycle_id: r.get::<_, i64>(1)?.max(0) as u64,
                        decided_ts_ms: r.get(2)?,
                        portfolio_decision: r.get(3)?,
                        old_history_summary: r.get(4)?,
                        full_market_summary: r.get(5)?,
                        current_situation_summary: r.get(6)?,
                        payload_json: r.get(7)?,
                    })
                },
            )
            .optional()?;
        Ok(row)
    }

    pub fn list_decision_cycles(
        &self,
        era: &str,
        limit: usize,
    ) -> Result<Vec<DecisionCycleRow>, StoreError> {
        let lim = limit.clamp(1, 200) as i64;
        let mut stmt = self.conn.prepare(
            "SELECT era, cycle_id, decided_ts_ms, portfolio_decision,
                    old_history_summary, full_market_summary, current_situation_summary, payload_json
             FROM decision_cycles_log
             WHERE era = ?1
             ORDER BY decided_ts_ms DESC, cycle_id DESC
             LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![era, lim], |r| {
            Ok(DecisionCycleRow {
                era: r.get(0)?,
                cycle_id: r.get::<_, i64>(1)?.max(0) as u64,
                decided_ts_ms: r.get(2)?,
                portfolio_decision: r.get(3)?,
                old_history_summary: r.get(4)?,
                full_market_summary: r.get(5)?,
                current_situation_summary: r.get(6)?,
                payload_json: r.get(7)?,
            })
        })?;
        let mut out = Vec::new();
        for item in rows {
            out.push(item?);
        }
        Ok(out)
    }
}

pub fn now_unix_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sbta_aras::{ArasConfig, Bar};

    fn synth_bars(n: usize) -> Vec<Bar> {
        let mut out = Vec::with_capacity(n);
        let mut p = 90_000.0_f64;
        for i in 0..n {
            let d = 1.0 + 0.001 * ((i as f64) * 0.27).sin();
            let o = p;
            let c = p * d;
            out.push(Bar {
                open_time_ms: 1_796_000_000_000 + (i as u64) * 60_000,
                close_time_ms: 1_796_000_059_999 + (i as u64) * 60_000,
                open: o,
                high: o.max(c) * 1.001,
                low: o.min(c) * 0.999,
                close: c,
                volume: 120.0 + (i % 13) as f64,
            });
            p = c;
        }
        out
    }

    #[test]
    fn slab_stays_under_4mb_while_sqlite_retains_full_history_and_isolates_eras() {
        let mut store = SqliteStore::open_in_memory().expect("mem db");
        assert!(store.health_check().expect("health"));
        let mut aras = Aras::new("cap-test", 10_000_000_000, ArasConfig::default(), 1_796_000_000_000);
        let mut cursor = SyncCursor::default();
        let bars = synth_bars(2_400);
        for (idx, b) in bars.into_iter().enumerate() {
            aras.on_bar("BTCUSDT", b);
            if idx % 100 == 99 {
                store
                    .drain_aras_outbox("testnet", &aras, &mut cursor)
                    .expect("drain");
            }
        }
        store
            .drain_aras_outbox("testnet", &aras, &mut cursor)
            .expect("final drain");

        let slab_path = std::env::temp_dir().join("sbta_store_slab_cap_test.slab");
        let (slab_bytes, _crc) = aras.save_slab(&slab_path).expect("save slab");
        let _ = fs::remove_file(&slab_path);
        let _ = fs::remove_file(slab_path.with_extension("slab.prev"));
        assert!(
            slab_bytes < 2_500_000,
            "slab must stay strictly bounded (< 2.5 MB), got {slab_bytes}"
        );
        assert!(
            store.count_journal("testnet").expect("cnt") > 2_000,
            "sqlite must retain complete journal history beyond ring cap"
        );
        assert_eq!(
            store.count_journal("live").expect("live cnt"),
            0,
            "era isolation: testnet entries must never leak into live"
        );
    }

    #[test]
    fn kv_roundtrip_and_flow_resolution_atomic() {
        let mut store = SqliteStore::open_in_memory().expect("mem db");
        store
            .set_kv("workspace", &serde_json::json!({"theme": "dark", "zakat": true}))
            .expect("set kv");
        let v = store.get_kv("workspace").expect("get kv").expect("present");
        assert_eq!(v["theme"], "dark");
        assert_eq!(v["zakat"], true);

        store
            .upsert_monthly_statement(&MonthlyStatementRow {
                era: "testnet".to_string(),
                month_utc: "2026-12".to_string(),
                open_micro: 10_000_000_000,
                added_micro: 500_000_000,
                outflow_micro: 0,
                gross_pnl_micro: 300_000_000,
                fees_micro: -20_000_000,
                net_pnl_micro: 280_000_000,
                close_micro: 10_780_000_000,
                drift_micro: 0,
                trades_count: 14,
            })
            .expect("stmt");
        store
            .upsert_balance_flow(&BalanceFlowRecord {
                flow_id: "flw_1".to_string(),
                era: "testnet".to_string(),
                ts_ms: 1_798_000_000_000,
                delta_micro: -250_000_000,
                tier: 3,
                status: FlowStatus::Quarantined,
                classification: FlowClassification::Unmatched,
                external_ref: None,
                note: "Needs 1-click".to_string(),
                resolved_ts_ms: None,
            })
            .expect("flow");
        let res = store
            .resolve_balance_flow(
                "testnet",
                "flw_1",
                FlowClassification::PersonalTransfer,
                1_798_000_010_000,
            )
            .expect("resolve");
        assert_eq!(res.capital_delta_micro, -250_000_000);
        assert_eq!(res.fee_delta_micro, 0);
        let stmt = store
            .get_monthly_statement("testnet", "2026-12")
            .expect("get stmt")
            .expect("exists");
        assert_eq!(stmt.outflow_micro, -250_000_000);
        assert_eq!(stmt.net_pnl_micro, 280_000_000);
    }

    #[test]
    fn workspace_prefs_and_full_notification_lifecycle_dedup_and_reconcile() {
        let mut store = SqliteStore::open_in_memory().expect("mem db");

        // 1. WorkspacePrefs default + patch + persistence + window geometry (360px mobile width).
        let def = store.load_workspace_prefs().expect("default prefs");
        assert_eq!(def.user_name, "");
        assert_eq!(def.card_order.len(), 8);
        assert_eq!(def.card_order[0], "portfolio");

        let mut groups = BTreeMap::new();
        groups.insert("activity.older".to_string(), true);
        let patched = store
            .patch_workspace_prefs(&WorkspacePrefsPatch {
                user_name: Some("  Tariq  ".to_string()),
                card_order: Some(vec![
                    "activity".to_string(),
                    "portfolio".to_string(),
                    "holdings".to_string(),
                    "coins".to_string(),
                    "learning".to_string(),
                    "trades".to_string(),
                    "statements".to_string(),
                    "zakat".to_string(),
                ]),
                reset_card_order: None,
                collapsed_groups: Some(groups),
                replace_collapsed_groups: None,
                window_geometry: Some(WindowGeometry {
                    width: 360,
                    height: 740,
                    x: Some(120),
                    y: Some(80),
                }),
            })
            .expect("patch prefs");
        assert_eq!(patched.user_name, "Tariq");
        assert_eq!(patched.card_order[0], "activity");
        assert_eq!(patched.collapsed_groups.get("activity.older"), Some(&true));
        assert_eq!(
            store
                .load_window_geometry()
                .expect("load geom")
                .expect("geom present")
                .width,
            360
        );

        // 2. Notification dedup_key upserts in-place and increments occurrences rather than duplicating.
        let n1 = store
            .upsert_notification(&NotificationUpsert {
                dedup_key: "aras_calibration",
                category: "calibration",
                severity: "info",
                title: "Initializing Aras Core",
                body: "Checking clock alignment and market history.",
                target_view: "overview",
                target_card: "activity",
                resolved: false,
                increment_occurrence: true,
                reopen_unread: true,
                now_ms: 1_000,
            })
            .expect("insert n1");
        assert_eq!(n1.occurrences, 1);
        assert!(!n1.is_read);
        assert!(!n1.is_resolved);

        // Intra-run progress update does NOT inflate occurrences; completion resolves in-place.
        let n1_stage = store
            .upsert_notification(&NotificationUpsert {
                dedup_key: "aras_calibration",
                category: "calibration",
                severity: "success",
                title: "Aras Core Ready",
                body: "Calibrated across 9 Halal Spot streams.",
                target_view: "overview",
                target_card: "activity",
                resolved: true,
                increment_occurrence: false,
                reopen_unread: false,
                now_ms: 1_500,
            })
            .expect("stage update");
        assert_eq!(n1_stage.id, n1.id);
        assert_eq!(n1_stage.occurrences, 1);
        assert!(n1_stage.is_resolved);

        // Second calibration run increments occurrences in-place on the exact same row!
        let n2 = store
            .upsert_notification(&NotificationUpsert {
                dedup_key: "ARAS_CALIBRATION",
                category: "calibration",
                severity: "info",
                title: "Recalibrating Aras Core",
                body: "Refreshing market feeds.",
                target_view: "overview",
                target_card: "learning",
                resolved: false,
                increment_occurrence: true,
                reopen_unread: true,
                now_ms: 2_000,
            })
            .expect("second run");
        assert_eq!(n2.id, n1.id);
        assert_eq!(n2.occurrences, 2);
        assert_eq!(store.list_notifications(false, 50).expect("list").len(), 1);
        assert_eq!(store.unread_notifications_count().expect("unread"), 1);

        // 3. Startup reconciler links quarantined balance flows and auto-resolves once classified.
        store
            .upsert_balance_flow(&BalanceFlowRecord {
                flow_id: "flw_q1".to_string(),
                era: "paper".to_string(),
                ts_ms: 2_500,
                delta_micro: -125_000_000,
                tier: 3,
                status: FlowStatus::Quarantined,
                classification: FlowClassification::Unmatched,
                external_ref: None,
                note: "Needs confirmation".to_string(),
                resolved_ts_ms: None,
            })
            .expect("upsert q flow");
        store
            .reconcile_notifications_on_startup("paper", false, "Spot Testnet", true, 3_000)
            .expect("reconcile 1");
        assert_eq!(store.list_notifications(false, 50).expect("list").len(), 2);
        assert_eq!(store.unread_notifications_count().expect("unread"), 2);

        // Resolve the flow -> startup/pipeline reconciler auto-resolves & marks read the flow alert!
        store
            .resolve_balance_flow("paper", "flw_q1", FlowClassification::PersonalTransfer, 3_500)
            .expect("resolve flow");
        store
            .reconcile_notifications_on_startup("paper", false, "Spot Testnet", true, 3_600)
            .expect("reconcile 2");
        let list_after_resolve = store.list_notifications(false, 50).expect("list");
        let flow_notif = list_after_resolve
            .iter()
            .find(|n| n.dedup_key == "balance_flow:flw_q1")
            .expect("flow notif");
        assert!(flow_notif.is_resolved);
        assert!(flow_notif.is_read);
        assert_eq!(store.unread_notifications_count().expect("unread"), 1);

        // 4. Mark all read -> unread becomes 0; Dismiss -> leaves active list; ClearAll -> empties active list.
        store
            .apply_notification_action(&NotificationAction::MarkAllRead, 4_000)
            .expect("mark all read");
        assert_eq!(store.unread_notifications_count().expect("unread"), 0);

        store
            .apply_notification_action(
                &NotificationAction::Dismiss {
                    id: Some(n1.id),
                    dedup_key: None,
                },
                4_500,
            )
            .expect("dismiss one");
        assert_eq!(store.list_notifications(false, 50).expect("list").len(), 1);

        store
            .apply_notification_action(&NotificationAction::ClearAll, 5_000)
            .expect("clear all");
        assert_eq!(store.list_notifications(false, 50).expect("list").len(), 0);
    }

    #[test]
    fn historical_bars_cache_and_decision_cycles_log_roundtrip_with_era_isolation() {
        let store = SqliteStore::open_in_memory().expect("mem db");

        let daily_bars: Vec<Bar> = (0..90)
            .map(|i| Bar {
                open_time_ms: 1_700_000_000_000 + i * 86_400_000,
                close_time_ms: 1_700_000_000_000 + (i + 1) * 86_400_000 - 1,
                open: 90_000.0 + (i as f64) * 50.0,
                high: 90_500.0 + (i as f64) * 50.0,
                low: 89_500.0 + (i as f64) * 50.0,
                close: 90_200.0 + (i as f64) * 50.0,
                volume: 1_200.0 + (i as f64),
            })
            .collect();
        store
            .save_historical_bars("BTC", "1d", 1_798_700_000_000, &daily_bars)
            .expect("save 1d bars");
        let (fetched_ts, loaded_1d) = store
            .load_historical_bars("BTC", "1d")
            .expect("load 1d")
            .expect("present");
        assert_eq!(loaded_1d.len(), 90);
        assert_eq!(fetched_ts, 1_798_700_000_000);
        let all_1d = store.load_all_historical_bars("1d").expect("load all 1d");
        assert_eq!(all_1d.get("BTC").map(|(_, b)| b.len()), Some(90));

        // Era isolation between "paper" and "live" 10-minute decision cycles.
        store
            .upsert_decision_cycle(&DecisionCycleRow {
                era: "paper".to_string(),
                cycle_id: 1,
                decided_ts_ms: 1_798_732_800_000,
                portfolio_decision: "HOLD".to_string(),
                old_history_summary: "90-day Spot history loaded across 9 Halal coins.".to_string(),
                full_market_summary: "Balanced Spot breadth across approved Halal pairs.".to_string(),
                current_situation_summary: "Holding cash reserve until readiness threshold clears.".to_string(),
                payload_json: r#"{"cycle_id":1,"portfolio_decision":"HOLD"}"#.to_string(),
            })
            .expect("upsert paper cycle");
        store
            .upsert_decision_cycle(&DecisionCycleRow {
                era: "live".to_string(),
                cycle_id: 1,
                decided_ts_ms: 1_798_732_900_000,
                portfolio_decision: "BUY".to_string(),
                old_history_summary: "90-day Spot history loaded across 9 Halal coins.".to_string(),
                full_market_summary: "Broad Spot strength across approved Halal pairs.".to_string(),
                current_situation_summary: "Entry signal active on BTC within single-coin cap.".to_string(),
                payload_json: r#"{"cycle_id":1,"portfolio_decision":"BUY"}"#.to_string(),
            })
            .expect("upsert live cycle");

        let latest_paper = store
            .latest_decision_cycle("paper")
            .expect("latest paper")
            .expect("paper present");
        let latest_live = store
            .latest_decision_cycle("live")
            .expect("latest live")
            .expect("live present");
        assert_eq!(latest_paper.portfolio_decision, "HOLD");
        assert_eq!(latest_live.portfolio_decision, "BUY");
        assert_eq!(
            store.list_decision_cycles("paper", 10).expect("list").len(),
            1
        );
    }

    #[test]
    fn fill_dedup_and_outcome_journal_preserve_distinct_trades() {
        let mut store = SqliteStore::open_in_memory().expect("mem db");
        let base_ts = 1_798_700_000_000_i64;

        let mk_fill = |era: &str,
                       fill_id: u64,
                       ts_ms: i64,
                       symbol: &str,
                       side: &str,
                       qty_micro: i64,
                       reason: &str,
                       client_order_id: Option<&str>| LedgerFillRow {
            era: era.to_string(),
            fill_id,
            ts_ms,
            symbol: symbol.to_string(),
            side: side.to_string(),
            qty_micro,
            price_micro: 90_000_000_000,
            gross_micro: 90_000_000,
            fee_micro: 90_000,
            realized_pnl_micro: 0,
            reason: reason.to_string(),
            client_order_id: client_order_id.map(str::to_string),
        };

        // 1. insert_fill_deduped
        let local_1 = mk_fill(
            "paper",
            1,
            base_ts,
            "BTC",
            "BUY",
            1_000,
            "Calibrated Halal Spot execution",
            Some("cid-1"),
        );
        assert!(store.insert_fill_deduped("paper", &local_1).expect("insert local"));
        // Duplicate client_order_id skipped.
        let dup_cid = mk_fill(
            "paper",
            2,
            base_ts + 60_000,
            "ETH",
            "BUY",
            5_000,
            "Calibrated Halal Spot execution",
            Some("cid-1"),
        );
        assert!(!store.insert_fill_deduped("paper", &dup_cid).expect("dup cid"));
        // Synced exchange fill within 15s inclusive window skipped.
        let synced_dup = mk_fill(
            "paper",
            3,
            base_ts + 15_000,
            "BTC",
            "BUY",
            1_000,
            "Synced exchange Spot fill",
            None,
        );
        assert!(!store
            .insert_fill_deduped("paper", &synced_dup)
            .expect("synced dup"));
        // Negative case: synced fill with client_order_id None separated by > 15s NOT collapsed.
        let synced_later = mk_fill(
            "paper",
            4,
            base_ts + 15_001,
            "BTC",
            "BUY",
            1_000,
            "Synced exchange Spot fill",
            None,
        );
        assert!(store
            .insert_fill_deduped("paper", &synced_later)
            .expect("synced >15s"));
        // Negative case: synced fill within 15s but different qty_micro NOT collapsed.
        let synced_diff_qty = mk_fill(
            "paper",
            5,
            base_ts + 2_000,
            "BTC",
            "BUY",
            1_500,
            "Synced exchange Spot fill",
            None,
        );
        assert!(store
            .insert_fill_deduped("paper", &synced_diff_qty)
            .expect("synced diff qty"));
        // Era isolation: identical fill allowed in "live".
        let live_fill = mk_fill(
            "live",
            1,
            base_ts,
            "BTC",
            "BUY",
            1_000,
            "Calibrated Halal Spot execution",
            Some("cid-1"),
        );
        assert!(store
            .insert_fill_deduped("live", &live_fill)
            .expect("live fill"));
        assert_eq!(store.list_fills("paper", 20).expect("paper fills").len(), 3);

        // 2. dedupe_duplicate_local_fills (pre-existing duplicate pairs inserted directly)
        store
            .insert_fill(
                "paper",
                &mk_fill(
                    "paper",
                    10,
                    base_ts + 100_000,
                    "SOL",
                    "BUY",
                    2_000,
                    "Calibrated Halal Spot execution",
                    Some("cid-sol-dup"),
                ),
            )
            .expect("sol local");
        store
            .insert_fill(
                "paper",
                &mk_fill(
                    "paper",
                    11,
                    base_ts + 105_000,
                    "SOL",
                    "BUY",
                    2_000,
                    "Synced exchange Spot fill",
                    None,
                ),
            )
            .expect("sol ex");
        // Distinct trade > 15s apart must NOT be collapsed.
        store
            .insert_fill(
                "paper",
                &mk_fill(
                    "paper",
                    12,
                    base_ts + 125_000,
                    "SOL",
                    "BUY",
                    2_000,
                    "Calibrated Halal Spot execution",
                    Some("cid-sol-distinct"),
                ),
            )
            .expect("sol distinct ts");
        // Distinct trade with different qty must NOT be collapsed.
        store
            .insert_fill(
                "paper",
                &mk_fill(
                    "paper",
                    13,
                    base_ts + 106_000,
                    "SOL",
                    "BUY",
                    3_000,
                    "Calibrated Halal Spot execution",
                    Some("cid-sol-qty"),
                ),
            )
            .expect("sol distinct qty");
        // Matching pair in "live" era must not be touched by "paper" cleanup.
        store
            .insert_fill(
                "live",
                &mk_fill(
                    "live",
                    10,
                    base_ts + 100_000,
                    "SOL",
                    "BUY",
                    2_000,
                    "Calibrated Halal Spot execution",
                    Some("cid-live-sol"),
                ),
            )
            .expect("live sol local");
        store
            .insert_fill(
                "live",
                &mk_fill(
                    "live",
                    11,
                    base_ts + 101_000,
                    "SOL",
                    "BUY",
                    2_000,
                    "Synced exchange Spot fill",
                    None,
                ),
            )
            .expect("live sol ex");

        assert_eq!(store.dedupe_duplicate_local_fills("paper").expect("dedupe"), 1);
        assert_eq!(
            store.dedupe_duplicate_local_fills("paper").expect("idempotent"),
            0
        );
        let after = store.list_fills("paper", 50).expect("after");
        assert!(after.iter().all(|f| f.fill_id != 10));
        assert!(after.iter().any(|f| f.fill_id == 12));
        assert!(after.iter().any(|f| f.fill_id == 13));
        let sol_ex = after.iter().find(|f| f.fill_id == 11).expect("sol ex row");
        assert_eq!(sol_ex.client_order_id.as_deref(), Some("cid-sol-dup"));
        assert_eq!(store.list_fills("live", 50).expect("live intact").len(), 3);

        // 3. list_outcome_journal filters kind='outcome' & era, takes latest N, returns ascending.
        let mk_entry = |seq: u64, ts_ms: u64, kind: &str, sym: Option<&str>, msg: &str| {
            JournalEntry {
                seq,
                ts_ms,
                kind: kind.to_string(),
                symbol: sym.map(str::to_string),
                message: msg.to_string(),
                data: Some(serde_json::json!({ "seq": seq })),
            }
        };
        store
            .insert_journal_entry("paper", &mk_entry(1, 100, "outcome", Some("BTC"), "o1"))
            .expect("o1");
        store
            .insert_journal_entry("paper", &mk_entry(2, 200, "info", Some("BTC"), "info"))
            .expect("info");
        store
            .insert_journal_entry("paper", &mk_entry(3, 300, "outcome", Some("ETH"), "o2"))
            .expect("o2");
        store
            .insert_journal_entry("paper", &mk_entry(4, 300, "outcome", Some("SOL"), "o3"))
            .expect("o3");
        store
            .insert_journal_entry("live", &mk_entry(5, 400, "outcome", Some("BTC"), "live_o"))
            .expect("live_o");

        let outcomes = store.list_outcome_journal("paper", 2).expect("outcomes");
        assert_eq!(outcomes.len(), 2);
        assert_eq!(outcomes[0].seq, 3);
        assert_eq!(outcomes[0].message, "o2");
        assert_eq!(outcomes[1].seq, 4);
        assert_eq!(outcomes[1].message, "o3");

        // 4. normalize_paper_era migrates held_floors and halted_orders KV keys.
        store
            .set_kv("held_floors:testnet", &serde_json::json!({ "BTC": 88000 }))
            .expect("set held_floors");
        store
            .set_kv("halted_orders:testnet", &serde_json::json!(["cid-9"]))
            .expect("set halted_orders");
        store.normalize_paper_era().expect("normalize");
        assert!(store.get_kv("held_floors:testnet").expect("old floors").is_none());
        assert!(store
            .get_kv("halted_orders:testnet")
            .expect("old halted")
            .is_none());
        assert_eq!(
            store.get_kv("held_floors:paper").expect("new floors"),
            Some(serde_json::json!({ "BTC": 88000 }))
        );
        assert_eq!(
            store.get_kv("halted_orders:paper").expect("new halted"),
            Some(serde_json::json!(["cid-9"]))
        );
    }
}
