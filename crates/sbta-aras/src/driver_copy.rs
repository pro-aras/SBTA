// SBTA V2 — Deterministic Real Causal Driver-to-Headline & Live Activity Composer.
// Converts real feature contributions, risk caps, calibration stages, and verified news graph nodes into
// plain consumer-clean language (zero LLM, zero backend plumbing, zero em-dashes, zero snake_case).

use crate::types::{
    canonical_halal_symbol, halal_coin_name, ActivityKind, JournalEntry, LiveActivityItem,
    WatchedSymbolStatus,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct DriverSnapshot {
    pub symbol: String,
    pub action: String,
    pub reserve_pct: u32,
    pub coin_cap_pct: u32,
    pub trend_strength: f64,
    pub volatility_stress: f64,
    pub flow_pressure: f64,
    pub news_polarity: f64,
    pub protective_floor_usd: f64,
    pub target_price_usd: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ComposedHeadline {
    pub headline: String,
    pub chips: Vec<String>,
    pub plan_up: String,
    pub plan_down: String,
}

/// Strips em-dashes, en-dashes, and raw underscores from any user-facing string.
pub fn sanitize_consumer_copy(s: &str) -> String {
    let replaced = s
        .replace('\u{2014}', " - ")
        .replace('\u{2013}', " - ")
        .replace('_', " ");
    replaced
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Formats a USD price cleanly across sub-dollar (`ADA`) and multi-thousand (`BTC`, `PAXG`) coins.
pub fn format_usd_clean(price: f64) -> String {
    if !price.is_finite() || price <= 0.0 {
        return "$0.00".to_string();
    }
    if price >= 1_000.0 {
        let whole = price.trunc() as u64;
        let cents = ((price.fract() * 100.0).round() as u64).min(99);
        let s = whole.to_string();
        let mut grouped = String::with_capacity(s.len() + 4);
        for (idx, ch) in s.chars().rev().enumerate() {
            if idx > 0 && idx % 3 == 0 {
                grouped.push(',');
            }
            grouped.push(ch);
        }
        let rev: String = grouped.chars().rev().collect();
        format!("${rev}.{cents:02}")
    } else if price >= 10.0 {
        format!("${price:.2}")
    } else if price >= 1.0 {
        format!("${price:.3}")
    } else {
        format!("${price:.4}")
    }
}

/// Formats seconds as a crisp countdown string (`18s`, `2m 05s`, `14m 30s`).
pub fn format_duration_clean(secs: u64) -> String {
    if secs < 60 {
        format!("{}s", secs.max(1))
    } else {
        let mins = secs / 60;
        let rem = secs % 60;
        format!("{mins}m {rem:02}s")
    }
}

/// Maps real Aras history warmup and risk-adjusted net score (`score = final_net - lambda * sigma`)
/// onto a 0..=100 readiness percentage where `>= 82%` indicates entry hurdle cleared.
pub fn compute_readiness_pct(
    bars_warmed: usize,
    min_history_bars: usize,
    score_bps: Option<f64>,
    sigma_bps: Option<f64>,
    score_lambda: f64,
    fallback_chg_pct: f64,
) -> u32 {
    let min_bars = min_history_bars.max(1);
    if bars_warmed > 0 && bars_warmed < min_bars {
        return ((bars_warmed * 45) / min_bars).clamp(5, 45) as u32;
    }
    if let (Some(score), Some(sigma)) = (score_bps, sigma_bps) {
        if score.is_finite() && sigma.is_finite() {
            let hurdle = (score_lambda.max(0.10) * sigma.max(4.0)).max(2.5);
            let pct = if score >= 0.0 {
                82.0 + 17.0 * (score / hurdle).tanh()
            } else {
                82.0 + 58.0 * (score / (2.0 * hurdle)).tanh()
            };
            return pct.round().clamp(12.0, 99.0) as u32;
        }
    }
    (46.0 + fallback_chg_pct * 2.2).round().clamp(15.0, 76.0) as u32
}

/// Composes a consumer-clean decision headline and 3 causal driver chips directly from live state.
pub fn compose_driver_headline(d: &DriverSnapshot) -> ComposedHeadline {
    let coin_name = halal_coin_name(&d.symbol);

    let mut chips = Vec::with_capacity(3);
    if d.volatility_stress > 0.58 {
        chips.push("Higher swings detected".to_string());
    } else if d.volatility_stress < 0.28 {
        chips.push("Calm trading range".to_string());
    } else {
        chips.push("Normal market swings".to_string());
    }

    if d.flow_pressure > 0.25 {
        chips.push("Steady buying pressure".to_string());
    } else if d.flow_pressure < -0.25 {
        chips.push("Sellers active nearby".to_string());
    } else {
        chips.push("Balanced order flow".to_string());
    }

    if d.news_polarity > 0.18 {
        chips.push("Supportive news flow".to_string());
    } else if d.news_polarity < -0.18 {
        chips.push("Cautious news tone".to_string());
    } else {
        chips.push(format!("{}% cash reserve", d.reserve_pct));
    }

    let headline = match d.action.as_str() {
        "buy" => format!(
            "Entered {coin_name} with a {}% coin limit while keeping {}% cash ready",
            d.coin_cap_pct, d.reserve_pct
        ),
        "sell" => format!(
            "Reduced {coin_name} to protect capital and keep {}% cash ready",
            d.reserve_pct
        ),
        "hold" => {
            if d.trend_strength >= 0.0 {
                format!(
                    "Holding {coin_name} above its protection floor with {}% cash ready",
                    d.reserve_pct
                )
            } else {
                format!(
                    "Monitoring {coin_name} closely near support while keeping {}% cash ready",
                    d.reserve_pct
                )
            }
        }
        _ => format!(
            "Watching {coin_name} patiently and keeping {}% ready cash until reward clears fees",
            d.reserve_pct
        ),
    };

    let plan_up = format!(
        "Hold above {} and review trim if momentum cools near {}.",
        format_usd_clean(d.protective_floor_usd.max(0.01)),
        format_usd_clean(d.target_price_usd.max(0.01))
    );
    let plan_down = format!(
        "Protective exit sits near {} to guard against deeper swings.",
        format_usd_clean(d.protective_floor_usd.max(0.01))
    );

    ComposedHeadline {
        headline: sanitize_consumer_copy(&headline),
        chips: chips.into_iter().map(|c| sanitize_consumer_copy(&c)).collect(),
        plan_up: sanitize_consumer_copy(&plan_up),
        plan_down: sanitize_consumer_copy(&plan_down),
    }
}

/// Converts an internal `JournalEntry` into a consumer-pure `LiveActivityItem`
/// with strict `focus_symbol: None` on system-wide rows and zero backend jargon.
pub fn journal_entry_to_activity_item(
    entry: &JournalEntry,
    reserve_pct: u32,
    coin_cap_pct: u32,
) -> Option<LiveActivityItem> {
    let approved_sym = entry
        .symbol
        .as_deref()
        .and_then(canonical_halal_symbol)
        .map(|s| s.to_string());
    let coin_label = approved_sym
        .as_deref()
        .map(halal_coin_name)
        .unwrap_or("Halal Spot");

    let base_drivers = vec![
        format!("{reserve_pct}% cash reserve"),
        format!("{coin_cap_pct}% single-coin limit"),
    ];

    let (kind, focus_symbol, title, detail, signal, status, drivers) = match entry.kind.as_str() {
        "booted" | "recalibration" | "calibration_stage" => {
            let trig = entry
                .data
                .as_ref()
                .and_then(|d| d.get("trigger"))
                .and_then(|v| v.as_str())
                .unwrap_or("startup");
            let atoms = entry
                .data
                .as_ref()
                .and_then(|d| d.get("open_head_atoms").or_else(|| d.get("regime_atoms")))
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            let t = if entry.kind == "recalibration" && trig == "manual" {
                "Manual Aras recalibration completed".to_string()
            } else {
                "Aras intelligence core calibrated and ready".to_string()
            };
            let det = if atoms > 0 {
                format!(
                    "Verified market normalizers and preserved {atoms} learned regime patterns with {reserve_pct}% cash reserve."
                )
            } else {
                format!(
                    "Verified 9 approved Halal Spot streams with {reserve_pct}% target cash reserve."
                )
            };
            (
                ActivityKind::Calibrating,
                None,
                t,
                det,
                "Calibrated".to_string(),
                "Ready".to_string(),
                base_drivers,
            )
        }
        "paper_fill" | "fill" => {
            let sym = approved_sym?;
            let price_usd = entry
                .data
                .as_ref()
                .and_then(|d| d.get("fill"))
                .and_then(|f| f.get("price_micro"))
                .and_then(|v| v.as_i64())
                .map(|m| (m as f64) / 1_000_000.0)
                .unwrap_or(0.0);
            let px_txt = if price_usd > 0.0 {
                format!(" at {}", format_usd_clean(price_usd))
            } else {
                String::new()
            };
            (
                ActivityKind::TradeBuy,
                Some(sym.clone()),
                format!("Entered {coin_label} ({sym}){px_txt}"),
                format!(
                    "Sized within {coin_cap_pct}% single-coin cap while keeping {reserve_pct}% cash reserve."
                ),
                "Filled".to_string(),
                "Spot Buy".to_string(),
                vec![
                    "1x Halal Spot".to_string(),
                    format!("{coin_cap_pct}% coin cap"),
                    format!("{reserve_pct}% cash reserve"),
                ],
            )
        }
        "paper_trade_closed" => {
            let sym = approved_sym?;
            let pnl_usd = entry
                .data
                .as_ref()
                .and_then(|d| d.get("closed_trade"))
                .and_then(|c| c.get("realized_pnl_micro"))
                .and_then(|v| v.as_i64())
                .map(|m| (m as f64) / 1_000_000.0)
                .unwrap_or(0.0);
            let outcome_txt = if pnl_usd >= 0.0 {
                format!("Closed with +{} net gain", format_usd_clean(pnl_usd))
            } else {
                format!(
                    "Closed with -{} bounded exit",
                    format_usd_clean(pnl_usd.abs())
                )
            };
            (
                ActivityKind::TradeSell,
                Some(sym.clone()),
                format!("Exited {coin_label} ({sym}) position"),
                format!("{outcome_txt} and returned proceeds to cash reserve."),
                "Closed".to_string(),
                "Spot Sell".to_string(),
                base_drivers,
            )
        }
        "shariah_unwind" => (
            ActivityKind::Shield,
            None,
            "Closed non-approved holding under 4-source Halal screen".to_string(),
            "Returned proceeds to cash reserve automatically to maintain strict Halal Spot compliance."
                .to_string(),
            "Protected".to_string(),
            "Protection Shield".to_string(),
            vec![
                "4-source Halal gate".to_string(),
                format!("{reserve_pct}% cash reserve"),
            ],
        ),
        "kill_switch" | "constitution_reject" => (
            ActivityKind::Shield,
            None,
            "Protection shield locked new Spot entries".to_string(),
            "Existing observation and balance protection remain active.".to_string(),
            "Shield".to_string(),
            "Protection Shield".to_string(),
            base_drivers,
        ),
        "autonomy_paused" => {
            let paused = entry
                .data
                .as_ref()
                .and_then(|d| d.get("paused"))
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            if paused {
                (
                    ActivityKind::Paused,
                    None,
                    "Trading paused while passive market watch continues".to_string(),
                    "Aras continues tracking 9 Halal Spot feeds and updating outcome accuracy without placing orders."
                        .to_string(),
                    "Paused".to_string(),
                    "Paused".to_string(),
                    base_drivers,
                )
            } else {
                (
                    ActivityKind::Scanning,
                    None,
                    "Resumed active Halal Spot scanning".to_string(),
                    format!(
                        "Monitoring 9 approved Halal pairs with {reserve_pct}% cash reserve and {coin_cap_pct}% coin cap."
                    ),
                    "Active".to_string(),
                    "Scanning".to_string(),
                    base_drivers,
                )
            }
        }
        "risk_caps" => (
            ActivityKind::Shield,
            None,
            format!("Updated protection limits to {reserve_pct}% cash reserve"),
            format!(
                "Adjusted single-coin limit to {coin_cap_pct}% based on live market volatility and liquidity."
            ),
            format!("{reserve_pct}% reserve"),
            "Protection Shield".to_string(),
            base_drivers,
        ),
        "consolidation" => {
            let total = entry
                .data
                .as_ref()
                .and_then(|d| d.get("semantic_total"))
                .and_then(|v| v.as_u64())
                .unwrap_or(1);
            (
                ActivityKind::Learning,
                None,
                "Consolidated matured market outcomes into memory".to_string(),
                format!(
                    "Updated {total} verified regime memory summaries from completed 45m outcome windows."
                ),
                "Memory".to_string(),
                "Learning".to_string(),
                vec!["Outcome verified".to_string(), "Zero offline pretraining".to_string()],
            )
        }
        "outcome" | "weight_update" => {
            if entry.kind == "weight_update" {
                // Avoid duplicate consecutive rows with `outcome` on the exact same bar; surface `outcome` cleanly.
                return None;
            }
            let correct = entry
                .data
                .as_ref()
                .and_then(|d| d.get("correct_direction"))
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let title = if let Some(ref sym) = approved_sym {
                format!("Scored completed 45m forecast on {coin_label} ({sym})")
            } else {
                "Scored completed 45m market forecast".to_string()
            };
            let detail = if correct {
                "Realized price move matched forecast direction after fees; updated online model weights."
                    .to_string()
            } else {
                "Adjusted online model weights and uncertainty cushion from realized post-fee price move."
                    .to_string()
            };
            (
                ActivityKind::Learning,
                approved_sym,
                title,
                detail,
                if correct {
                    "Direction hit".to_string()
                } else {
                    "Adapted".to_string()
                },
                "Learning".to_string(),
                vec!["Post-fee outcome".to_string(), "Online adaptation".to_string()],
            )
        }
        "heartbeat" => {
            let stale_len = entry
                .data
                .as_ref()
                .and_then(|d| d.get("stale_symbols"))
                .and_then(|v| v.as_array())
                .map(|a| a.len())
                .unwrap_or(0);
            if stale_len > 0 {
                (
                    ActivityKind::Reconciling,
                    None,
                    format!("Refreshing {stale_len} delayed market feed stream(s)"),
                    format!(
                        "Raised protective cash reserve to {reserve_pct}% until fresh 15m candles arrive."
                    ),
                    "Syncing".to_string(),
                    "Reconciling".to_string(),
                    base_drivers,
                )
            } else {
                (
                    ActivityKind::Scanning,
                    None,
                    "Verified feed health across watched Halal Spot streams".to_string(),
                    format!(
                        "All watched streams fresh with {reserve_pct}% cash reserve and {coin_cap_pct}% coin cap."
                    ),
                    "Healthy".to_string(),
                    "Scanning".to_string(),
                    base_drivers,
                )
            }
        }
        "episode" | "decision" => {
            let sym = approved_sym?;
            let act = entry
                .data
                .as_ref()
                .and_then(|d| d.get("action"))
                .and_then(|v| v.as_str())
                .unwrap_or("abstain");
            let score = entry
                .data
                .as_ref()
                .and_then(|d| d.get("score"))
                .and_then(|v| v.as_f64());
            let sigma = entry
                .data
                .as_ref()
                .and_then(|d| d.get("sigma_bps"))
                .and_then(|v| v.as_f64());
            let readiness = compute_readiness_pct(21, 21, score, sigma, 0.25, 0.0);
            match act {
                "buy" => (
                    ActivityKind::TradeBuy,
                    Some(sym.clone()),
                    format!("Entered {coin_label} ({sym}) on confirmed 15m close"),
                    format!(
                        "Readiness reached {readiness}% after trading fees with {reserve_pct}% cash reserve."
                    ),
                    format!("{readiness}% ready"),
                    "Spot Buy".to_string(),
                    base_drivers,
                ),
                "sell" => (
                    ActivityKind::TradeSell,
                    Some(sym.clone()),
                    format!("Exited {coin_label} ({sym}) on 15m signal shift"),
                    format!("Protected capital and restored {reserve_pct}% cash reserve."),
                    "Exited".to_string(),
                    "Spot Sell".to_string(),
                    base_drivers,
                ),
                "hold" => (
                    ActivityKind::Holding,
                    Some(sym.clone()),
                    format!("Holding {coin_label} ({sym}) above protection floor"),
                    format!(
                        "Trend remains constructive at {readiness}% readiness with {reserve_pct}% cash reserve."
                    ),
                    format!("{readiness}% hold"),
                    "Holding".to_string(),
                    base_drivers,
                ),
                "blocked_paused" => (
                    ActivityKind::Paused,
                    None,
                    format!("Observed {coin_label} ({sym}) at {readiness}% readiness while paused"),
                    "No order placed while engine is paused.".to_string(),
                    "Paused".to_string(),
                    "Paused".to_string(),
                    base_drivers,
                ),
                "blocked_kill" | "blocked_screen" => (
                    ActivityKind::Shield,
                    None,
                    "Skipped entry under active protection rules".to_string(),
                    format!("Kept {reserve_pct}% target cash reserve intact."),
                    "Protected".to_string(),
                    "Protection Shield".to_string(),
                    base_drivers,
                ),
                _ => {
                    if readiness >= 82 {
                        (
                            ActivityKind::EntryReady,
                            Some(sym.clone()),
                            format!("{coin_label} ({sym}) reached {readiness}% entry readiness"),
                            format!(
                                "Expected net return cleared fees; sizing checked against {coin_cap_pct}% coin cap."
                            ),
                            format!("{readiness}% ready"),
                            "Entry Ready".to_string(),
                            base_drivers,
                        )
                    } else {
                        (
                            ActivityKind::Scanning,
                            Some(sym.clone()),
                            format!("Evaluated {coin_label} ({sym}) 15m candle at {readiness}% readiness"),
                            "Waiting for stronger post-fee edge (82% readiness needed for entry)."
                                .to_string(),
                            format!("{readiness}%"),
                            "Scanning".to_string(),
                            base_drivers,
                        )
                    }
                }
            }
        }
        "situational_cycle" => {
            let cid = entry
                .data
                .as_ref()
                .and_then(|d| d.get("cycle_id"))
                .and_then(|v| v.as_u64())
                .unwrap_or(1);
            let verdict = entry
                .data
                .as_ref()
                .and_then(|d| d.get("portfolio_decision"))
                .and_then(|v| v.as_str())
                .unwrap_or("HOLD");
            let paused = entry
                .data
                .as_ref()
                .and_then(|d| d.get("paused"))
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let buys: Vec<String> = entry
                .data
                .as_ref()
                .and_then(|d| d.get("buy_symbols"))
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|x| x.as_str().and_then(canonical_halal_symbol))
                        .map(|s| s.to_string())
                        .collect()
                })
                .unwrap_or_default();
            let sells: Vec<String> = entry
                .data
                .as_ref()
                .and_then(|d| d.get("sell_symbols"))
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|x| x.as_str().and_then(canonical_halal_symbol))
                        .map(|s| s.to_string())
                        .collect()
                })
                .unwrap_or_default();
            let holds_pos: Vec<String> = entry
                .data
                .as_ref()
                .and_then(|d| d.get("hold_position_symbols"))
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|x| x.as_str().and_then(canonical_halal_symbol))
                        .map(|s| s.to_string())
                        .collect()
                })
                .unwrap_or_default();

            // Only attach focus_symbol if this 10m decision acted on a single coin; multi-coin reviews keep None!
            let single_focus = if buys.len() + sells.len() == 1 {
                sells.first().or_else(|| buys.first()).cloned()
            } else {
                None
            };
            let kind = if paused {
                ActivityKind::Paused
            } else if !sells.is_empty() {
                ActivityKind::TradeSell
            } else if !buys.is_empty() {
                ActivityKind::EntryReady
            } else if !holds_pos.is_empty() {
                ActivityKind::Holding
            } else {
                ActivityKind::Scanning
            };

            let title = if !sells.is_empty() {
                format!(
                    "10m Decision #{cid}: SELL {} and HOLD {} Halal coins",
                    sells.join(", "),
                    9usize.saturating_sub(sells.len())
                )
            } else if !buys.is_empty() {
                format!(
                    "10m Decision #{cid}: BUY {} and HOLD {} Halal coins",
                    buys.join(", "),
                    9usize.saturating_sub(buys.len())
                )
            } else if !holds_pos.is_empty() {
                format!(
                    "10m Decision #{cid}: HOLD {} active position(s) and cash across 9 Halal coins",
                    holds_pos.len()
                )
            } else {
                format!("10m Decision #{cid}: HOLD cash across all 9 Halal coins")
            };

            let detail = entry
                .data
                .as_ref()
                .and_then(|d| d.get("current_situation_summary"))
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
                .unwrap_or_else(|| entry.message.clone());

            (
                kind,
                single_focus,
                title,
                detail,
                format!("10m {verdict}"),
                kind.display_label().to_string(),
                vec![
                    "90d + 30d history".to_string(),
                    "9-coin breadth + flow".to_string(),
                    format!("{reserve_pct}% cash reserve"),
                ],
            )
        }
        "emergency_floor_exit" => {
            let sym = approved_sym?;
            (
                ActivityKind::Shield,
                Some(sym.clone()),
                format!("Fast 20s floor protection triggered SELL on {coin_label} ({sym})"),
                entry.message.clone(),
                "Floor SELL".to_string(),
                "Protection Shield".to_string(),
                vec![
                    "20s floor guard".to_string(),
                    format!("{reserve_pct}% cash reserve"),
                ],
            )
        }
        _ => return None,
    };

    Some(LiveActivityItem {
        id: format!("act:{}", entry.seq),
        seq: entry.seq,
        ts_ms: entry.ts_ms,
        activity_kind: kind,
        focus_symbol,
        title: sanitize_consumer_copy(&title),
        detail: sanitize_consumer_copy(&detail),
        signal: sanitize_consumer_copy(&signal),
        status: sanitize_consumer_copy(&status),
        drivers: drivers
            .into_iter()
            .map(|d| sanitize_consumer_copy(&d))
            .collect(),
    })
}

/// Composes top-level `(activity_kind, focus_symbol, doing_headline, doing_detail, next_action_when, chips)`
/// from live watched Halal coin statuses, calibration state, pause/shield flags, and countdown timers.
#[allow(clippy::too_many_arguments)]
pub fn compose_live_activity_summary(
    calibrating_active: bool,
    calibrating_headline: &str,
    calibrating_detail: &str,
    kill_switch: bool,
    risk_pressure: f64,
    autonomy_paused: bool,
    api_connected: bool,
    reserve_pct: u32,
    coin_cap_pct: u32,
    next_check_secs: u64,
    bar_close_secs: u64,
    watching: &[WatchedSymbolStatus],
    recent_trade: Option<(&ActivityKind, &str)>,
) -> (
    ActivityKind,
    Option<String>,
    String,
    String,
    String,
    Vec<String>,
) {
    let check_txt = format_duration_clean(next_check_secs);
    let bar_txt = format_duration_clean(bar_close_secs);
    let watched_n = watching.len();
    let held: Vec<&WatchedSymbolStatus> = watching.iter().filter(|w| w.is_held).collect();
    let top_candidate = watching
        .iter()
        .filter(|w| !w.is_held)
        .max_by_key(|w| w.readiness_pct)
        .or_else(|| watching.iter().max_by_key(|w| w.readiness_pct));

    let base_chips = vec![
        "1x Halal Spot".to_string(),
        format!("{reserve_pct}% cash reserve"),
        format!("{coin_cap_pct}% coin limit"),
    ];

    if calibrating_active {
        let hl = if calibrating_headline.trim().is_empty() {
            "Calibrating Aras across approved Halal Spot streams".to_string()
        } else {
            calibrating_headline.to_string()
        };
        let det = if calibrating_detail.trim().is_empty() {
            format!(
                "Verifying 15m candle feeds and preserving learned history with {reserve_pct}% cash reserve."
            )
        } else {
            calibrating_detail.to_string()
        };
        let when = format!(
            "Completes live calibration automatically, then resumes 15m candle checks (next bar close in {bar_txt})."
        );
        return (
            ActivityKind::Calibrating,
            None,
            sanitize_consumer_copy(&hl),
            sanitize_consumer_copy(&det),
            sanitize_consumer_copy(&when),
            base_chips,
        );
    }

    if kill_switch || risk_pressure >= 0.78 {
        let hl = if kill_switch {
            "Protection shield engaged with new Spot entries locked".to_string()
        } else {
            format!(
                "Protection shield raised cash reserve to {reserve_pct}% during elevated market swings"
            )
        };
        let det = format!(
            "Guarding portfolio across {} watched Halal pairs until volatility settles.",
            watched_n.max(1)
        );
        let when = format!(
            "Re-evaluates market swing stress in {check_txt} (15m candle closes in {bar_txt}) before reopening entries."
        );
        return (
            ActivityKind::Shield,
            None,
            sanitize_consumer_copy(&hl),
            sanitize_consumer_copy(&det),
            sanitize_consumer_copy(&when),
            base_chips,
        );
    }

    if let Some((trade_kind, sym)) = recent_trade {
        if let Some(canon) = canonical_halal_symbol(sym) {
            let name = halal_coin_name(canon);
            let is_buy = *trade_kind == ActivityKind::TradeBuy;
            let hl = if is_buy {
                format!("Entered {name} ({canon}) within {coin_cap_pct}% single-coin limit")
            } else {
                format!("Exited {name} ({canon}) and restored {reserve_pct}% cash reserve")
            };
            let det = format!(
                "Continuing to monitor {} Halal Spot streams for the next 15m candle close.",
                watched_n.max(1)
            );
            let when = format!(
                "Next market check in {check_txt}; next 15m candle decision window closes in {bar_txt}."
            );
            return (
                *trade_kind,
                Some(canon.to_string()),
                sanitize_consumer_copy(&hl),
                sanitize_consumer_copy(&det),
                sanitize_consumer_copy(&when),
                base_chips,
            );
        }
    }

    if !api_connected {
        let hl = if watched_n > 0 {
            if let Some(top) = top_candidate {
                format!(
                    "Passively watching {watched_n} Halal Spot pairs (top setup: {} at {}% readiness)",
                    top.symbol, top.readiness_pct
                )
            } else {
                format!("Passively watching {watched_n} approved Halal Spot pairs")
            }
        } else {
            "Waiting for Binance connection to sync Spot balances and live quotes".to_string()
        };
        let det = format!(
            "Connect your Binance API key in Settings to sync balances. Trading stays paused with {reserve_pct}% target cash reserve."
        );
        let when = format!(
            "Next passive quote refresh in {check_txt} (15m candle closes in {bar_txt}); live orders stay off until a key is connected and you hold to resume."
        );
        return (
            ActivityKind::Paused,
            None,
            sanitize_consumer_copy(&hl),
            sanitize_consumer_copy(&det),
            sanitize_consumer_copy(&when),
            vec![
                "1x Halal Spot".to_string(),
                "Withdrawals disabled".to_string(),
                "Paused by default".to_string(),
            ],
        );
    }

    if autonomy_paused {
        let hl = if let Some(top) = top_candidate {
            format!(
                "Paused orders while tracking {watched_n} Halal pairs (closest: {} at {}% readiness)",
                top.symbol, top.readiness_pct
            )
        } else {
            "Paused orders while continuing passive Halal market observation".to_string()
        };
        let det = format!(
            "Aras continues scoring 15m candles and updating accuracy while keeping {reserve_pct}% cash reserve target."
        );
        let when = format!(
            "Next passive feed scan in {check_txt} (15m bar closes in {bar_txt}); press and hold Resume when you want Aras to act on signals."
        );
        return (
            ActivityKind::Paused,
            None,
            sanitize_consumer_copy(&hl),
            sanitize_consumer_copy(&det),
            sanitize_consumer_copy(&when),
            base_chips,
        );
    }

    if !held.is_empty() {
        if held.len() == 1 {
            let h = held[0];
            let hl = format!(
                "Holding {} ({}) at {} above {} protection floor",
                h.name,
                h.symbol,
                format_usd_clean(h.price),
                format_usd_clean(h.floor_price)
            );
            let det = if let Some(top) = top_candidate {
                format!(
                    "Review target {} with {reserve_pct}% cash reserve; also scanning {} other Halal pairs (next closest: {} at {}%).",
                    format_usd_clean(h.target_price),
                    watched_n.saturating_sub(1),
                    top.symbol,
                    top.readiness_pct
                )
            } else {
                format!(
                    "Review target {} while keeping {reserve_pct}% cash reserve ready.",
                    format_usd_clean(h.target_price)
                )
            };
            let when = format!(
                "Next protection check in {check_txt} (15m bar closes in {bar_txt}); trims or exits if {} drops below {} or momentum turns negative.",
                h.symbol,
                format_usd_clean(h.floor_price)
            );
            return (
                ActivityKind::Holding,
                Some(h.symbol.clone()),
                sanitize_consumer_copy(&hl),
                sanitize_consumer_copy(&det),
                sanitize_consumer_copy(&when),
                base_chips,
            );
        } else {
            let held_syms: Vec<&str> = held.iter().take(4).map(|h| h.symbol.as_str()).collect();
            let hl = format!(
                "Holding {} Halal Spot positions ({}) above protection floors",
                held.len(),
                held_syms.join(", ")
            );
            let det = format!(
                "Guarding each position with individual floors and {reserve_pct}% portfolio cash reserve across {watched_n} watched pairs."
            );
            let when = format!(
                "Next portfolio floor check in {check_txt} and full signal review on 15m candle close in {bar_txt}."
            );
            return (
                ActivityKind::Holding,
                None,
                sanitize_consumer_copy(&hl),
                sanitize_consumer_copy(&det),
                sanitize_consumer_copy(&when),
                base_chips,
            );
        }
    }

    if let Some(top) = top_candidate {
        if top.readiness_pct >= 82 {
            let hl = format!(
                "{} ({}) reached {}% entry readiness at {}",
                top.name,
                top.symbol,
                top.readiness_pct,
                format_usd_clean(top.price)
            );
            let det = format!(
                "Protection floor {} and review target {} with {coin_cap_pct}% single-coin limit and {reserve_pct}% cash reserve.",
                format_usd_clean(top.floor_price),
                format_usd_clean(top.target_price)
            );
            let when = format!(
                "Evaluates Spot entry on 15m bar close in {bar_txt} (next feed check in {check_txt}) if {} holds at or above 82% readiness.",
                top.symbol
            );
            return (
                ActivityKind::EntryReady,
                Some(top.symbol.clone()),
                sanitize_consumer_copy(&hl),
                sanitize_consumer_copy(&det),
                sanitize_consumer_copy(&when),
                base_chips,
            );
        }

        let gap = 82u32.saturating_sub(top.readiness_pct);
        let hl = format!(
            "Scanning {watched_n} Halal Spot streams; closest setup is {} ({}) at {}% readiness",
            top.name, top.symbol, top.readiness_pct
        );
        let det = format!(
            "Keeping {reserve_pct}% cash reserve and {coin_cap_pct}% coin cap while waiting for post-fee return to clear swing risk (+{gap}% more readiness needed on {})." ,
            top.symbol
        );
        let when = format!(
            "Next feed check in {check_txt} (15m candle closes in {bar_txt}); enters only when a watched Halal coin reaches 82% readiness."
        );
        return (
            ActivityKind::Scanning,
            None,
            sanitize_consumer_copy(&hl),
            sanitize_consumer_copy(&det),
            sanitize_consumer_copy(&when),
            base_chips,
        );
    }

    let hl = "Scanning approved Halal Spot market streams".to_string();
    let det = format!(
        "Keeping {reserve_pct}% cash reserve and {coin_cap_pct}% single-coin limit while warming up 15m candle history."
    );
    let when = format!(
        "Next feed check in {check_txt} (15m candle closes in {bar_txt}); enters only after 21 bars warm up and readiness reaches 82%."
    );
    (
        ActivityKind::Scanning,
        None,
        sanitize_consumer_copy(&hl),
        sanitize_consumer_copy(&det),
        sanitize_consumer_copy(&when),
        base_chips,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const FORBIDDEN: [&str; 39] = [
        "Material 3",
        "Expressive",
        "Apple HIG",
        "Auto-Detected",
        "Pause New Entries",
        "words",
        "concepts",
        "thoughts",
        "meanings",
        "BNB",
        "SUI",
        "XPL",
        "WLD",
        "Plasma",
        "Watch-Only",
        "Excluded",
        "AMBER",
        "233 audited",
        "\u{2014}",
        "\u{2013}",
        "Shariah Live",
        "Shariah Duet",
        "CRC32C",
        "OU-Kalman",
        "Laplace-RLS",
        "Brier",
        "ECE",
        "SQLite",
        "Redis",
        "Postgres",
        "WebKitGTK",
        "127.0.0.1",
        "200 OK",
        "-2015",
        "bps",
        "GGUF",
        "safetensors",
        "No manual dropdown",
        "OpenFrozenBathAtlas",
    ];

    fn assert_consumer_pure(text: &str) {
        assert!(!text.contains('_'), "snake_case leaked in: {text}");
        for bad in FORBIDDEN {
            assert!(
                !text.to_lowercase().contains(&bad.to_lowercase()),
                "forbidden token '{bad}' leaked in: {text}"
            );
        }
    }

    #[test]
    fn composed_copy_passes_all_11_consumer_purity_checks() {
        for action in ["buy", "sell", "hold", "abstain"] {
            let out = compose_driver_headline(&DriverSnapshot {
                symbol: "BTCUSDT".to_string(),
                action: action.to_string(),
                reserve_pct: 22,
                coin_cap_pct: 18,
                trend_strength: 0.4,
                volatility_stress: 0.35,
                flow_pressure: 0.3,
                news_polarity: 0.25,
                protective_floor_usd: 93_400.0,
                target_price_usd: 98_900.0,
            });
            let full = format!(
                "{} {} {} {}",
                out.headline,
                out.chips.join(" "),
                out.plan_up,
                out.plan_down
            );
            assert_consumer_pure(&full);
        }
    }

    #[test]
    fn non_coin_activities_keep_focus_symbol_none_and_unapproved_unwinds_never_leak_tickers() {
        let unwind = JournalEntry {
            seq: 1,
            ts_ms: 1_700_000_000_000,
            kind: "shariah_unwind".to_string(),
            symbol: Some("BNBUSDT".to_string()),
            message: "deterministic Screened Coins unwind (unwind_amber)".to_string(),
            data: None,
        };
        let item = journal_entry_to_activity_item(&unwind, 21, 14).expect("unwind item");
        assert_eq!(item.activity_kind, ActivityKind::Shield);
        assert_eq!(item.focus_symbol, None);
        assert_consumer_pure(&format!(
            "{} {} {} {} {}",
            item.title,
            item.detail,
            item.signal,
            item.status,
            item.drivers.join(" ")
        ));

        let watch = vec![
            WatchedSymbolStatus {
                symbol: "SOL".to_string(),
                name: "Solana".to_string(),
                price: 192.4,
                chg_pct: 1.8,
                readiness_pct: 71,
                floor_price: 188.0,
                target_price: 199.0,
                is_held: false,
                bars_warmed: 24,
                status_label: "Building momentum".to_string(),
            },
            WatchedSymbolStatus {
                symbol: "PAXG".to_string(),
                name: "PAX Gold".to_string(),
                price: 2650.0,
                chg_pct: 0.4,
                readiness_pct: 58,
                floor_price: 2620.0,
                target_price: 2695.0,
                is_held: false,
                bars_warmed: 24,
                status_label: "Scanning".to_string(),
            },
        ];

        // Scanning all -> focus_symbol MUST be None (never BTC!)
        let (kind, focus, hl, det, when, chips) = compose_live_activity_summary(
            false, "", "", false, 0.2, false, true, 21, 14, 14, 420, &watch, None,
        );
        assert_eq!(kind, ActivityKind::Scanning);
        assert_eq!(focus, None);
        assert!(hl.contains("SOL"));
        assert_consumer_pure(&format!("{hl} {det} {when} {}", chips.join(" ")));

        // Single coin EntryReady (SOL at 88%) -> focus_symbol MUST be Some("SOL")
        let mut ready_watch = watch.clone();
        ready_watch[0].readiness_pct = 88;
        let (kind2, focus2, hl2, det2, when2, _) = compose_live_activity_summary(
            false,
            "",
            "",
            false,
            0.2,
            false,
            true,
            21,
            14,
            14,
            420,
            &ready_watch,
            None,
        );
        assert_eq!(kind2, ActivityKind::EntryReady);
        assert_eq!(focus2, Some("SOL".to_string()));
        assert_consumer_pure(&format!("{hl2} {det2} {when2}"));

        // Learning consolidation -> focus_symbol None
        let cons = JournalEntry {
            seq: 2,
            ts_ms: 1_700_000_100_000,
            kind: "consolidation".to_string(),
            symbol: Some("BTCUSDT".to_string()),
            message: "consolidated".to_string(),
            data: Some(json!({ "semantic_total": 6 })),
        };
        let cons_item = journal_entry_to_activity_item(&cons, 21, 14).expect("consolidation");
        assert_eq!(cons_item.activity_kind, ActivityKind::Learning);
        assert_eq!(cons_item.focus_symbol, None);
        assert_consumer_pure(&format!("{} {}", cons_item.title, cons_item.detail));
    }
}
