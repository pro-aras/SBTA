// SBTA V2 — Full-Lifecycle Persistent Notification Center & Deterministic Reconciler.
//
// Invariants:
// - Deterministic `dedup_key` upserts repeated events in-place (incrementing `occurrences`
//   and refreshing `updated_ts_ms` / `body` rather than piling up duplicates).
// - Full user action lifecycle (`mark_read`, `mark_all_read`, `dismiss`, `clear_all`, `resolve`)
//   persists durably across page reloads and server restarts.
// - Bidirectional pipeline auto-resolution updates/resolves linked `dedup_key` records in-place
//   whenever calibration completes, exchange keys connect, IP changes are acknowledged,
//   quarantined balance deltas are classified, or pause state changes.
// - Consumer copy sanitizer guarantees zero em-dashes, zero `snake_case`, and zero backend
//   plumbing terms in stored `title` or `body`.

use crate::exports::format_iso_utc_ms;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotificationRecord {
    pub id: i64,
    pub dedup_key: String,
    pub category: String,
    pub severity: String,
    pub title: String,
    pub body: String,
    pub target_view: String,
    pub target_card: String,
    #[serde(rename = "read")]
    pub is_read: bool,
    #[serde(rename = "dismissed")]
    pub is_dismissed: bool,
    #[serde(rename = "resolved")]
    pub is_resolved: bool,
    pub occurrences: i64,
    pub created_ts_ms: i64,
    pub updated_ts_ms: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resolved_ts_ms: Option<i64>,
    pub created_at_utc: String,
    pub updated_at_utc: String,
}

#[derive(Clone, Debug)]
pub struct NotificationUpsert<'a> {
    pub dedup_key: &'a str,
    pub category: &'a str,
    pub severity: &'a str,
    pub title: &'a str,
    pub body: &'a str,
    pub target_view: &'a str,
    pub target_card: &'a str,
    pub resolved: bool,
    /// Set `true` when a distinct event/trigger fires; `false` for intra-run progress stage updates.
    pub increment_occurrence: bool,
    /// Set `true` when a new/recurring event should surface as unread and un-dismissed.
    pub reopen_unread: bool,
    pub now_ms: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum NotificationAction {
    MarkRead {
        id: Option<i64>,
        dedup_key: Option<String>,
    },
    MarkAllRead,
    Dismiss {
        id: Option<i64>,
        dedup_key: Option<String>,
    },
    ClearAll,
    Resolve {
        id: Option<i64>,
        dedup_key: Option<String>,
    },
}

pub fn normalize_dedup_key(raw: &str) -> String {
    raw.trim().to_ascii_lowercase()
}

pub fn normalize_category(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "calibration" | "aras" => "calibration",
        "exchange" | "binance" | "connection" => "exchange",
        "security" | "ip" => "security",
        "accounting" | "flow" | "flows" | "statement" => "accounting",
        "engine" | "trading" | "pause" => "engine",
        "compliance" | "zakat" => "compliance",
        "update" => "update",
        _ => "system",
    }
}

pub fn normalize_severity(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "success" | "ok" | "ready" => "success",
        "warning" | "warn" => "warning",
        "critical" | "error" | "danger" => "critical",
        _ => "info",
    }
}

/// Sanitizes notification titles and bodies so zero backend plumbing, zero em-dashes,
/// and zero `snake_case` ever reach SQLite or UI surfaces.
pub fn clean_notification_copy(raw: &str) -> String {
    let mut s = raw
        .replace('\u{2014}', " · ")
        .replace('\u{2013}', " - ")
        .replace('_', " ");
    for (needle, repl) in [
        ("Auto-Detected", "Verified"),
        ("auto-detected", "verified"),
        ("No manual dropdown", "Automatic venue check"),
        ("no manual dropdown", "automatic venue check"),
        ("SQLite", "local storage"),
        ("sqlite", "local storage"),
        ("CRC32C", "integrity check"),
        ("OU-Kalman", "adaptive model"),
        ("Laplace-RLS", "probability calibrator"),
        ("Brier", "calibration score"),
        ("ECE", "calibration alignment"),
        ("127.0.0.1", "localhost"),
        ("-2015", "key or IP permission notice"),
        ("200 OK", "verified"),
        ("bps", "basis points"),
        ("BPS", "basis points"),
    ] {
        if s.contains(needle) {
            s = s.replace(needle, repl);
        }
    }
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(crate) fn build_notification_record(
    id: i64,
    dedup_key: String,
    category: String,
    severity: String,
    title: String,
    body: String,
    target_view: String,
    target_card: String,
    is_read: bool,
    is_dismissed: bool,
    is_resolved: bool,
    occurrences: i64,
    created_ts_ms: i64,
    updated_ts_ms: i64,
    resolved_ts_ms: Option<i64>,
) -> NotificationRecord {
    NotificationRecord {
        id,
        dedup_key,
        category,
        severity,
        title: clean_notification_copy(&title),
        body: clean_notification_copy(&body),
        target_view,
        target_card,
        is_read,
        is_dismissed,
        is_resolved,
        occurrences: occurrences.max(1),
        created_ts_ms,
        updated_ts_ms,
        resolved_ts_ms,
        created_at_utc: format_iso_utc_ms(created_ts_ms),
        updated_at_utc: format_iso_utc_ms(updated_ts_ms),
    }
}
