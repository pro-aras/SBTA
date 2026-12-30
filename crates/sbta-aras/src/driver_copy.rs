// SBTA V2 — Deterministic Real Causal Driver-to-Headline Composer.
// Converts real feature contributions, risk caps, and verified news graph nodes into
// plain consumer-clean language (zero LLM, zero backend plumbing, zero em-dashes).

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

fn sanitize_consumer_copy(s: &str) -> String {
    s.replace('\u{2014}', " - ")
        .replace('\u{2013}', " - ")
        .replace('_', " ")
        .trim()
        .to_string()
}

/// Composes a consumer-clean decision headline and 3 causal driver chips directly from live state.
pub fn compose_driver_headline(d: &DriverSnapshot) -> ComposedHeadline {
    let coin_name = match d.symbol.trim_end_matches("USDT") {
        "BTC" => "Bitcoin",
        "PAXG" => "PAX Gold",
        "ETH" => "Ethereum",
        "SOL" => "Solana",
        "LINK" => "Chainlink",
        "AVAX" => "Avalanche",
        "LTC" => "Litecoin",
        "ADA" => "Cardano",
        "NEAR" => "NEAR",
        other => other,
    };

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
        "Hold above ${:.0} and review trim if momentum cools near ${:.0}.",
        d.protective_floor_usd.max(1.0),
        d.target_price_usd.max(1.0)
    );
    let plan_down = format!(
        "Protective exit sits near ${:.0} to guard against deeper swings.",
        d.protective_floor_usd.max(1.0)
    );

    ComposedHeadline {
        headline: sanitize_consumer_copy(&headline),
        chips: chips.into_iter().map(|c| sanitize_consumer_copy(&c)).collect(),
        plan_up: sanitize_consumer_copy(&plan_up),
        plan_down: sanitize_consumer_copy(&plan_down),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn composed_copy_passes_all_11_consumer_purity_checks() {
        let forbidden = [
            "Material 3", "Expressive", "Apple HIG", "Auto-Detected", "Pause New Entries",
            "words", "concepts", "thoughts", "meanings", "BNB", "SUI", "XPL", "Plasma",
            "Watch-Only", "Excluded", "AMBER", "233 audited", "\u{2014}", "Shariah Live",
            "Shariah Duet", "CRC32C", "OU-Kalman", "Laplace-RLS", "Brier", "ECE", "SQLite",
            "Redis", "Postgres", "WebKitGTK", "127.0.0.1", "200 OK", "-2015", "bps",
            "GGUF", "safetensors", "No manual dropdown",
        ];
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
            let full = format!("{} {} {} {}", out.headline, out.chips.join(" "), out.plan_up, out.plan_down);
            assert!(!full.contains('_'), "snake_case leaked in {full}");
            for bad in forbidden {
                assert!(
                    !full.to_lowercase().contains(&bad.to_lowercase()),
                    "forbidden token '{bad}' leaked in: {full}"
                );
            }
        }
    }
}
