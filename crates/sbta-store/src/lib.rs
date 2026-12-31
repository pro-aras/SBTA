#![forbid(unsafe_code)]

pub mod exports;
pub mod reconcile;
pub mod v1_migration;
pub mod vault;
pub mod zakat;

use rusqlite::{params, Connection, OptionalExtension};
use sbta_aras::{Aras, JournalEntry};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::fs;
use std::path::Path;

pub use exports::{
    format_iso_utc_ms, format_micro_csv, format_micro_usd, render_monthly_statement_csv,
    render_monthly_statement_pdf, render_zakat_csv, render_zakat_pdf,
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

pub const SCHEMA_VERSION: i64 = 1;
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
             PRAGMA busy_timeout = 5000;",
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
            );",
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

    pub fn snapshot_sqlite_bytes(&self, tmp_backup_path: &Path) -> Result<Vec<u8>, StoreError> {
        let _ = fs::remove_file(tmp_backup_path);
        let escaped = tmp_backup_path
            .to_string_lossy()
            .replace('\'', "''");
        self.conn
            .execute_batch(&format!("VACUUM INTO '{escaped}';"))?;
        let bytes = fs::read(tmp_backup_path)
            .map_err(|e| StoreError::Io(format!("read sqlite backup: {e}")))?;
        let _ = fs::remove_file(tmp_backup_path);
        Ok(bytes)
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
}
