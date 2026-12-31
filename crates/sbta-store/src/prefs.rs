// SBTA V2 — Persistent Workspace Preferences (`user_name`, `card_order`, `collapsed_groups`,
// `window_geometry`) & Offline-First Deterministic Gregorian + Lunar Hijri Calendar Sync.

use crate::{now_unix_ms, StoreError};
use chrono::{Datelike, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

pub const DEFAULT_CARD_ORDER: [&str; 8] = [
    "portfolio",
    "activity",
    "holdings",
    "coins",
    "learning",
    "trades",
    "statements",
    "zakat",
];

pub const MIN_WINDOW_WIDTH: u32 = 360;
pub const MIN_WINDOW_HEIGHT: u32 = 480;
pub const DEFAULT_WINDOW_WIDTH: u32 = 1420;
pub const DEFAULT_WINDOW_HEIGHT: u32 = 900;
pub const MAX_WINDOW_WIDTH: u32 = 7680;
pub const MAX_WINDOW_HEIGHT: u32 = 4320;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowGeometry {
    pub width: u32,
    pub height: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub x: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub y: Option<i32>,
}

impl Default for WindowGeometry {
    fn default() -> Self {
        Self {
            width: DEFAULT_WINDOW_WIDTH,
            height: DEFAULT_WINDOW_HEIGHT,
            x: None,
            y: None,
        }
    }
}

impl WindowGeometry {
    pub fn clamp_valid(width: u32, height: u32, x: Option<i32>, y: Option<i32>) -> Self {
        let clean_x = x.filter(|v| (-16_000..=32_000).contains(v));
        let clean_y = y.filter(|v| (-16_000..=32_000).contains(v));
        Self {
            width: width.clamp(MIN_WINDOW_WIDTH, MAX_WINDOW_WIDTH),
            height: height.clamp(MIN_WINDOW_HEIGHT, MAX_WINDOW_HEIGHT),
            x: clean_x,
            y: clean_y,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspacePrefs {
    pub user_name: String,
    pub card_order: Vec<String>,
    pub collapsed_groups: BTreeMap<String, bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub window_geometry: Option<WindowGeometry>,
    pub updated_ts_ms: i64,
}

impl Default for WorkspacePrefs {
    fn default() -> Self {
        Self {
            user_name: String::new(),
            card_order: default_card_order_vec(),
            collapsed_groups: BTreeMap::new(),
            window_geometry: None,
            updated_ts_ms: now_unix_ms(),
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct WorkspacePrefsPatch {
    #[serde(default, alias = "userName")]
    pub user_name: Option<String>,
    #[serde(default, alias = "cardOrder")]
    pub card_order: Option<Vec<String>>,
    #[serde(default, alias = "resetCardOrder")]
    pub reset_card_order: Option<bool>,
    #[serde(default, alias = "collapsedGroups")]
    pub collapsed_groups: Option<BTreeMap<String, bool>>,
    #[serde(default, alias = "replaceCollapsedGroups")]
    pub replace_collapsed_groups: Option<bool>,
    #[serde(default, alias = "windowGeometry")]
    pub window_geometry: Option<WindowGeometry>,
}

pub fn default_card_order_vec() -> Vec<String> {
    DEFAULT_CARD_ORDER.iter().map(|s| (*s).to_string()).collect()
}

/// Trims and sanitizes a user display name (zero control characters, zero em-dashes, zero underscores).
pub fn sanitize_user_name(raw: &str) -> String {
    let cleaned = raw
        .chars()
        .filter(|c| !c.is_control())
        .collect::<String>()
        .replace('\u{2014}', "-")
        .replace('\u{2013}', "-")
        .replace('_', " ");
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    collapsed.chars().take(64).collect()
}

/// Validates that `candidate` is an exact 8-card permutation of `DEFAULT_CARD_ORDER`.
/// Passing an empty slice resets to `DEFAULT_CARD_ORDER`.
pub fn validate_card_order(candidate: &[String]) -> Result<Vec<String>, StoreError> {
    if candidate.is_empty() {
        return Ok(default_card_order_vec());
    }
    if candidate.len() != DEFAULT_CARD_ORDER.len() {
        return Err(StoreError::Validation(format!(
            "Card order must list all {} overview cards.",
            DEFAULT_CARD_ORDER.len()
        )));
    }
    let allowed: HashSet<&str> = DEFAULT_CARD_ORDER.iter().copied().collect();
    let mut seen: HashSet<String> = HashSet::with_capacity(DEFAULT_CARD_ORDER.len());
    let mut out: Vec<String> = Vec::with_capacity(DEFAULT_CARD_ORDER.len());
    for item in candidate {
        let norm = item.trim().to_ascii_lowercase();
        if !allowed.contains(norm.as_str()) {
            return Err(StoreError::Validation(format!(
                "Unknown card identifier '{norm}' in card order."
            )));
        }
        if !seen.insert(norm.clone()) {
            return Err(StoreError::Validation(format!(
                "Duplicate card identifier '{norm}' in card order."
            )));
        }
        out.push(norm);
    }
    Ok(out)
}

/// Lossless normalization for stored/legacy card order arrays: preserves valid unique card IDs
/// in their stored sequence and appends any missing canonical cards at the end.
pub fn normalize_card_order_lossy(candidate: &[String]) -> Vec<String> {
    let allowed: HashSet<&str> = DEFAULT_CARD_ORDER.iter().copied().collect();
    let mut seen: HashSet<String> = HashSet::with_capacity(DEFAULT_CARD_ORDER.len());
    let mut out: Vec<String> = Vec::with_capacity(DEFAULT_CARD_ORDER.len());
    for item in candidate {
        let norm = item.trim().to_ascii_lowercase();
        if allowed.contains(norm.as_str()) && seen.insert(norm.clone()) {
            out.push(norm);
        }
    }
    for &def in &DEFAULT_CARD_ORDER {
        if seen.insert(def.to_string()) {
            out.push(def.to_string());
        }
    }
    out
}

pub fn sanitize_collapsed_groups(raw: &BTreeMap<String, bool>) -> BTreeMap<String, bool> {
    let mut out = BTreeMap::new();
    for (k, v) in raw {
        let key: String = k
            .trim()
            .chars()
            .filter(|c| !c.is_control())
            .take(96)
            .collect();
        if !key.is_empty() {
            out.insert(key, *v);
        }
        if out.len() >= 256 {
            break;
        }
    }
    out
}

// -------------------------------------------------------------------------
// Deterministic Offline-Capable Lunar Hijri Calendar Sync
// -------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HijriCalendarInfo {
    pub day: u32,
    pub month_num: u32,
    pub month_name: String,
    pub year: i32,
    pub formatted: String,
    pub occasion: String,
}

pub fn hijri_month_name(month_num: u32) -> &'static str {
    match month_num {
        1 => "Muharram",
        2 => "Safar",
        3 => "Rabi al-Awwal",
        4 => "Rabi al-Thani",
        5 => "Jumada al-Ula",
        6 => "Jumada al-Akhirah",
        7 => "Rajab",
        8 => "Sha'ban",
        9 => "Ramadan",
        10 => "Shawwal",
        11 => "Dhul Qa'dah",
        12 => "Dhul Hijjah",
        _ => "Muharram",
    }
}

pub fn hijri_occasion(month_num: u32, day: u32) -> &'static str {
    match (month_num, day) {
        (1, 1) => "Islamic New Year",
        (1, 10) => "Day of Ashura",
        (1, _) => "Sacred Month of Muharram",
        (7, _) => "Sacred Month of Rajab",
        (8, 15) => "Mid-Sha'ban",
        (9, 21..=30) => "Last Ten Days of Ramadan",
        (9, _) => "Blessed Month of Ramadan",
        (10, 1..=3) => "Eid al-Fitr",
        (11, _) => "Sacred Month of Dhul Qa'dah",
        (12, 1..=8) => "First Days of Dhul Hijjah",
        (12, 9) => "Day of Arafah",
        (12, 10..=13) => "Eid al-Adha",
        (12, _) => "Sacred Month of Dhul Hijjah",
        _ => "",
    }
}

/// Deterministic tabular Islamic civil calendar conversion from UTC epoch milliseconds.
/// Works 100% offline with zero network dependency and exact integer JDN arithmetic.
pub fn compute_hijri_calendar(ts_ms: i64) -> HijriCalendarInfo {
    let dt = Utc
        .timestamp_millis_opt(ts_ms)
        .single()
        .unwrap_or_else(|| Utc.with_ymd_and_hms(2026, 12, 31, 0, 0, 0).unwrap());
    compute_hijri_from_ymd(dt.year(), dt.month() as i32, dt.day() as i32)
}

pub fn compute_hijri_from_ymd(gy: i32, gm: i32, gd: i32) -> HijriCalendarInfo {
    // Gregorian date -> Julian Day Number (Fliegel-Van Flandern integer algorithm).
    let a = (14 - gm) / 12;
    let y = gy + 4800 - a;
    let m = gm + 12 * a - 3;
    let jdn = gd + (153 * m + 2) / 5 + 365 * y + y / 4 - y / 100 + y / 400 - 32045;

    // Julian Day Number -> Civil Tabular Hijri (Epoch: Friday 16 July 622 Julian = JDN 1948440).
    let mut l = jdn - 1_948_440 + 10_632;
    let n = (l - 1) / 10_631;
    l = l - 10_631 * n + 354;
    let j = ((10_985 - l) / 5_316) * ((50 * l) / 17_719)
        + (l / 5_670) * ((43 * l) / 15_238);
    l = l
        - ((30 - j) / 15) * ((17_719 * j) / 50)
        - (j / 16) * ((15_238 * j) / 43)
        + 29;
    let month_i = ((24 * l) / 709).clamp(1, 12);
    let day_i = (l - (709 * month_i) / 24).clamp(1, 30);
    let year_i = 30 * n + j - 30;

    let month_num = month_i as u32;
    let day = day_i as u32;
    let m_name = hijri_month_name(month_num);
    let formatted = format!("{day} {m_name} {year_i} AH");
    let occasion = hijri_occasion(month_num, day).to_string();

    HijriCalendarInfo {
        day,
        month_num,
        month_name: m_name.to_string(),
        year: year_i,
        formatted,
        occasion,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_card_order_permutations_and_sanitizes_user_name() {
        assert_eq!(sanitize_user_name("  Tariq   Al\u{2014}Mansoor_Jr \n"), "Tariq Al-Mansoor Jr");

        let custom = vec![
            "zakat".to_string(),
            "portfolio".to_string(),
            "activity".to_string(),
            "holdings".to_string(),
            "coins".to_string(),
            "learning".to_string(),
            "trades".to_string(),
            "statements".to_string(),
        ];
        let validated = validate_card_order(&custom).expect("valid permutation");
        assert_eq!(validated[0], "zakat");
        assert_eq!(validated.len(), 8);

        // Empty slice resets cleanly to canonical 8-card order.
        assert_eq!(
            validate_card_order(&[]).expect("empty resets"),
            default_card_order_vec()
        );

        // Duplicate or unknown card identifiers must fail validation.
        let mut dup = custom.clone();
        dup[1] = "zakat".to_string();
        assert!(validate_card_order(&dup).is_err());

        let mut bad = custom;
        bad[2] = "unknown_card".to_string();
        assert!(validate_card_order(&bad).is_err());
    }

    #[test]
    fn deterministic_hijri_calendar_matches_known_dates_and_purity() {
        // 17 June 2026 -> 1 Muharram 1448 AH (Islamic New Year)
        let muh = compute_hijri_from_ymd(2026, 6, 17);
        assert_eq!(muh.year, 1448);
        assert_eq!(muh.month_num, 1);
        assert_eq!(muh.day, 1);
        assert_eq!(muh.month_name, "Muharram");
        assert_eq!(muh.occasion, "Islamic New Year");

        // 31 December 2026 -> 21 Rajab 1448 AH (Sacred Month of Rajab)
        let dec31 = compute_hijri_from_ymd(2026, 12, 31);
        assert_eq!(dec31.year, 1448);
        assert_eq!(dec31.month_num, 7);
        assert_eq!(dec31.day, 21);
        assert_eq!(dec31.month_name, "Rajab");
        assert_eq!(dec31.formatted, "21 Rajab 1448 AH");
        assert_eq!(dec31.occasion, "Sacred Month of Rajab");
        assert!(!dec31.formatted.contains('\u{2014}'));
        assert!(!dec31.formatted.contains('_'));
        assert!(!dec31.occasion.contains('_'));
    }

    #[test]
    fn window_geometry_allows_360px_mobile_form_factor_without_clamping_to_390() {
        let g = WindowGeometry::clamp_valid(360, 640, Some(40), Some(60));
        assert_eq!(g.width, 360);
        assert_eq!(g.height, 640);
        assert_eq!(g.x, Some(40));
        assert_eq!(g.y, Some(60));

        let tiny = WindowGeometry::clamp_valid(200, 300, Some(-99_999), None);
        assert_eq!(tiny.width, MIN_WINDOW_WIDTH);
        assert_eq!(tiny.height, MIN_WINDOW_HEIGHT);
        assert_eq!(tiny.x, None);
    }
}
