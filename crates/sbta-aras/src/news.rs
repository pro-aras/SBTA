// SBTA V2 — 3-Scale Zero-LLM Deterministic Event & News Hierarchy.
//   Micro: Raw UTF-8 span extraction, approved Halal ticker linking, numeric magnitude,
//          negation/rumor dampening (0.25x), 64-bit SimHash novelty de-echoing (Hamming <= 6).
//   Meso:  Directed [Actor] -> [Action] -> [Coin] + [Horizon] event graph weighted by
//          iterative directed InDegree / PageRank centrality.
//   Macro: Cross-coin regime cascade conditioned on active OpenFrozenBathAtlas atom ID,
//          updated strictly at outcome maturity net of fees with exponential decay.
//
// Zero pretrained LLM weights, zero Ollama, zero fake cognitive labels.

use crate::beliefs::SourceReliability;
use crate::types::{clamp, TsMs};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const APPROVED_HALAL_TICKERS: [&str; 9] = [
    "BTC", "PAXG", "ETH", "SOL", "LINK", "AVAX", "LTC", "ADA", "NEAR",
];

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ParsedNewsEvent {
    pub event_hash: String,
    pub simhash: u64,
    pub ts_ms: TsMs,
    pub source_id: String,
    pub actor: String,
    pub action_verb: String,
    pub coin: String,
    pub horizon_bars: u32,
    pub polarity: f64,
    pub magnitude: f64,
    pub is_rumor_or_negated: bool,
    pub headline_clean: String,
    pub pagerank_weight: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct MacroCascadeEntry {
    pub atom_id: usize,
    pub coin: String,
    pub effect_ema: f64,
    pub observations: u32,
    pub last_ts_ms: TsMs,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Default)]
pub struct ThreeScaleNewsGraph {
    pub seen_simhashes: Vec<(u64, TsMs)>,
    pub events: Vec<ParsedNewsEvent>,
    pub node_scores: BTreeMap<String, f64>,
    pub edge_counts: BTreeMap<String, f64>,
    pub sources: BTreeMap<String, SourceReliability>,
    pub macro_cascades: BTreeMap<String, MacroCascadeEntry>,
    pub micro_signal_count: u64,
    pub meso_edge_count: u64,
    pub macro_updates: u64,
}

/// Deterministic 64-bit FNV-1a token SimHash for syndication de-echoing.
pub fn compute_simhash(text: &str) -> u64 {
    let mut acc = [0i32; 64];
    for raw_tok in text
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| t.len() >= 2)
    {
        let mut h: u64 = 0xCBF2_9CE4_8422_2325;
        for b in raw_tok.bytes() {
            h ^= b.to_ascii_lowercase() as u64;
            h = h.wrapping_mul(0x0000_0100_0000_01B3);
        }
        for (bit, slot) in acc.iter_mut().enumerate() {
            if ((h >> bit) & 1) == 1 {
                *slot += 1;
            } else {
                *slot -= 1;
            }
        }
    }
    let mut out = 0u64;
    for (bit, &v) in acc.iter().enumerate() {
        if v >= 0 {
            out |= 1u64 << bit;
        }
    }
    out
}

#[inline]
pub fn hamming_distance(a: u64, b: u64) -> u32 {
    (a ^ b).count_ones()
}

fn match_ticker(lower: &str) -> Option<&'static str> {
    if lower.contains("paxg") || lower.contains("pax gold") || lower.contains("gold token") {
        return Some("PAXG");
    }
    if lower.contains("bitcoin") || has_word(lower, "btc") {
        return Some("BTC");
    }
    if lower.contains("ethereum") || has_word(lower, "eth") {
        return Some("ETH");
    }
    if lower.contains("solana") || has_word(lower, "sol") {
        return Some("SOL");
    }
    if lower.contains("chainlink") || has_word(lower, "link") {
        return Some("LINK");
    }
    if lower.contains("avalanche") || has_word(lower, "avax") {
        return Some("AVAX");
    }
    if lower.contains("litecoin") || has_word(lower, "ltc") {
        return Some("LTC");
    }
    if lower.contains("cardano") || has_word(lower, "ada") {
        return Some("ADA");
    }
    if lower.contains("near protocol") || has_word(lower, "near") {
        return Some("NEAR");
    }
    None
}

fn has_word(haystack_lower: &str, needle: &str) -> bool {
    haystack_lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|w| w == needle)
}

fn extract_actor(lower: &str) -> &'static str {
    if lower.contains("etf") || lower.contains("fund") || lower.contains("institution") {
        "Institutions"
    } else if lower.contains("network") || lower.contains("validator") || lower.contains("upgrade")
    {
        "Network"
    } else if lower.contains("central bank") || lower.contains("fed") || lower.contains("treasury")
    {
        "Central Bank"
    } else if lower.contains("exchange") || lower.contains("spot volume") {
        "Spot Market"
    } else {
        "Market Wire"
    }
}

fn extract_action(lower: &str) -> (&'static str, f64, u32) {
    if lower.contains("inflow") || lower.contains("accumulation") || lower.contains("buys") {
        ("accumulates", 0.65, 16)
    } else if lower.contains("outflow") || lower.contains("selloff") || lower.contains("redemption")
    {
        ("reduces", -0.65, 16)
    } else if lower.contains("upgrade") || lower.contains("settlement") || lower.contains("adoption")
    {
        ("expands", 0.50, 96)
    } else if lower.contains("pause") || lower.contains("outage") || lower.contains("delay") {
        ("halts", -0.55, 8)
    } else if lower.contains("rate") || lower.contains("inflation") || lower.contains("yield") {
        ("reprices", -0.25, 32)
    } else {
        ("updates", 0.10, 12)
    }
}

fn extract_magnitude(text: &str) -> f64 {
    let mut mag = 0.5_f64;
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() {
            let start = i;
            while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'.') {
                i += 1;
            }
            if let Ok(val) = text[start..i].parse::<f64>() {
                let suffix = bytes.get(i).copied().unwrap_or(b' ');
                if suffix == b'%' {
                    mag = mag.max(clamp(val / 10.0, 0.25, 1.5));
                } else if suffix == b'B' || suffix == b'b' {
                    mag = mag.max(clamp(0.7 + val * 0.25, 0.5, 1.8));
                } else if suffix == b'M' || suffix == b'm' {
                    mag = mag.max(clamp(0.35 + val / 500.0, 0.25, 1.4));
                }
            }
        }
        i += 1;
    }
    mag
}

fn clean_headline(raw: &str) -> String {
    let cleaned: String = raw
        .replace('\u{2014}', " - ")
        .replace('\u{2013}', " - ")
        .replace('_', " ")
        .chars()
        .filter(|c| c.is_ascii() && (c.is_ascii_graphic() || *c == ' '))
        .collect();
    cleaned.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl ThreeScaleNewsGraph {
    pub fn new() -> Self {
        Self::default()
    }

    /// Ingests raw text headline at the Micro scale, links approved Halal tickers,
    /// de-echoes duplicates (SimHash Hamming <= 6), updates the directed Meso graph,
    /// and recomputes PageRank centrality weights.
    pub fn ingest_headline(
        &mut self,
        ts_ms: TsMs,
        source_id: &str,
        raw_headline: &str,
    ) -> Option<ParsedNewsEvent> {
        let headline = clean_headline(raw_headline);
        if headline.len() < 8 {
            return None;
        }
        let lower = headline.to_lowercase();
        let coin = match_ticker(&lower)?;
        let sh = compute_simhash(&lower);

        // Micro SimHash de-echoing within 24h window.
        let cutoff = ts_ms.saturating_sub(86_400_000);
        self.seen_simhashes.retain(|(_, t)| *t >= cutoff);
        if self
            .seen_simhashes
            .iter()
            .any(|(prev, _)| hamming_distance(*prev, sh) <= 6)
        {
            return None;
        }
        self.seen_simhashes.push((sh, ts_ms));
        if self.seen_simhashes.len() > 256 {
            let excess = self.seen_simhashes.len() - 256;
            self.seen_simhashes.drain(0..excess);
        }

        let is_rumor = lower.contains("rumor")
            || lower.contains("unconfirmed")
            || lower.contains("denies")
            || lower.contains("not ")
            || lower.contains("unlikely");
        let actor = extract_actor(&lower);
        let (action_verb, base_pol, horizon_bars) = extract_action(&lower);
        let mag = extract_magnitude(&headline);
        let rumor_damp = if is_rumor { 0.25 } else { 1.0 };

        let rel = self
            .sources
            .entry(source_id.to_string())
            .or_insert_with(|| SourceReliability::new(source_id));
        let reliability_factor = clamp(rel.mean() * 1.4, 0.25, 1.25);
        let polarity = clamp(base_pol * mag * rumor_damp * reliability_factor, -1.0, 1.0);

        // Meso directed edges: [Actor] -> [Action] -> [Coin]
        let e1 = format!("{actor}->{action_verb}");
        let e2 = format!("{action_verb}->{coin}");
        *self.edge_counts.entry(e1).or_insert(0.0) += 1.0;
        *self.edge_counts.entry(e2).or_insert(0.0) += 1.0;
        self.micro_signal_count = self.micro_signal_count.saturating_add(1);
        self.meso_edge_count = self.edge_counts.len() as u64;

        self.recompute_pagerank();
        let pr = self
            .node_scores
            .get(coin)
            .copied()
            .unwrap_or(0.5)
            .clamp(0.1, 2.0);

        let ev = ParsedNewsEvent {
            event_hash: format!("{sh:016x}"),
            simhash: sh,
            ts_ms,
            source_id: source_id.to_string(),
            actor: actor.to_string(),
            action_verb: action_verb.to_string(),
            coin: coin.to_string(),
            horizon_bars,
            polarity,
            magnitude: mag,
            is_rumor_or_negated: is_rumor,
            headline_clean: headline,
            pagerank_weight: pr,
        };
        self.events.push(ev.clone());
        if self.events.len() > 128 {
            let excess = self.events.len() - 128;
            self.events.drain(0..excess);
        }
        Some(ev)
    }

    /// Iterative directed PageRank / InDegree centrality over the Meso event graph.
    pub fn recompute_pagerank(&mut self) {
        let mut nodes: Vec<String> = Vec::new();
        let mut out_deg: BTreeMap<String, f64> = BTreeMap::new();
        let mut edges: Vec<(String, String, f64)> = Vec::new();

        for (k, &w) in &self.edge_counts {
            if let Some((src, dst)) = k.split_once("->") {
                let s = src.to_string();
                let d = dst.to_string();
                if !nodes.contains(&s) {
                    nodes.push(s.clone());
                }
                if !nodes.contains(&d) {
                    nodes.push(d.clone());
                }
                *out_deg.entry(s.clone()).or_insert(0.0) += w;
                edges.push((s, d, w));
            }
        }
        if nodes.is_empty() {
            return;
        }
        let n = nodes.len() as f64;
        let damp = 0.85;
        let mut rank: BTreeMap<String, f64> = nodes.iter().map(|k| (k.clone(), 1.0 / n)).collect();
        for _ in 0..8 {
            let mut next: BTreeMap<String, f64> = nodes
                .iter()
                .map(|k| (k.clone(), (1.0 - damp) / n))
                .collect();
            for (src, dst, w) in &edges {
                let od = out_deg.get(src).copied().unwrap_or(1.0).max(1e-9);
                let sr = rank.get(src).copied().unwrap_or(0.0);
                *next.entry(dst.clone()).or_insert(0.0) += damp * sr * (*w / od);
            }
            rank = next;
        }
        // Normalize so mean score is ~1.0.
        let mean_r: f64 = rank.values().sum::<f64>() / n;
        for (k, v) in rank {
            self.node_scores.insert(k, v / mean_r.max(1e-9));
        }
    }

    /// Macro-scale outcome update conditioned on active `OpenFrozenBathAtlas` atom ID.
    pub fn record_matured_outcome(
        &mut self,
        source_id: &str,
        atom_id: usize,
        coin: &str,
        predicted_polarity: f64,
        realized_net_bps: f64,
        ts_ms: TsMs,
    ) {
        let hit = (predicted_polarity >= 0.0 && realized_net_bps > 0.0)
            || (predicted_polarity < 0.0 && realized_net_bps <= 0.0);
        let rel = self
            .sources
            .entry(source_id.to_string())
            .or_insert_with(|| SourceReliability::new(source_id));
        rel.record(hit, ts_ms);

        let key = format!("{atom_id}:{coin}");
        let entry = self
            .macro_cascades
            .entry(key)
            .or_insert_with(|| MacroCascadeEntry {
                atom_id,
                coin: coin.to_string(),
                effect_ema: 0.0,
                observations: 0,
                last_ts_ms: ts_ms,
            });
        entry.observations = entry.observations.saturating_add(1);
        let alpha = (1.0 / (entry.observations as f64 + 6.0)).max(0.05);
        entry.effect_ema = (1.0 - alpha) * entry.effect_ema + alpha * clamp(realized_net_bps, -100.0, 100.0);
        entry.last_ts_ms = ts_ms;
        self.macro_updates = self.macro_updates.saturating_add(1);
    }

    pub fn recent_coin_polarity(&self, coin: &str, now_ts_ms: TsMs, max_age_ms: u64) -> f64 {
        let cutoff = now_ts_ms.saturating_sub(max_age_ms);
        let mut w_sum = 0.0;
        let mut p_sum = 0.0;
        for ev in self.events.iter().rev() {
            if ev.ts_ms < cutoff {
                break;
            }
            if ev.coin == coin {
                let w = ev.pagerank_weight.max(0.1);
                w_sum += w;
                p_sum += w * ev.polarity;
            }
        }
        if w_sum > 0.0 {
            clamp(p_sum / w_sum, -1.0, 1.0)
        } else {
            0.0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_scale_news_deechoes_dampens_rumors_and_ranks_meso_graph() {
        let mut g = ThreeScaleNewsGraph::new();
        let e1 = g
            .ingest_headline(
                1_000,
                "wire_a",
                "Bitcoin spot ETF inflows reach $420M across institutions",
            )
            .expect("first headline accepted");
        assert_eq!(e1.coin, "BTC");
        assert_eq!(e1.actor, "Institutions");
        assert!(e1.polarity > 0.2);

        // Near-duplicate echo must be suppressed by SimHash Hamming <= 6.
        let dup = g.ingest_headline(
            2_000,
            "wire_b",
            "Bitcoin spot ETF inflows reach $420M across institutions",
        );
        assert!(dup.is_none());

        // Rumor / negated headline must be dampened 0.25x.
        let rumor = g
            .ingest_headline(
                3_000,
                "wire_a",
                "Unconfirmed rumor claims Solana outage unlikely this week",
            )
            .expect("rumor parsed");
        assert_eq!(rumor.coin, "SOL");
        assert!(rumor.is_rumor_or_negated);
        assert!(rumor.polarity.abs() < 0.25);

        g.record_matured_outcome("wire_a", 3, "BTC", e1.polarity, 18.0, 5_000);
        assert!(g.sources["wire_a"].mean() > 0.5);
        assert_eq!(g.macro_updates, 1);
    }
}
