// SBTA V2 — Unit & Structural Invariant Tests for Unified Continuous Flow Aras Core:
// verifies FrozenPlasticity 0-bit hash drift, CRC32C slab persistence & .prev recovery,
// Screened Coins 4-source enforcement & unwind, prefix no-lookahead, continuity, and constitution.
// (External multi-seed real-market competence is judged separately in `sbta_eval`.)

use sbta_aras::{
    Aras, ArasConfig, Bar, CoinScreenStatus, Mode, PersistError, ReplayEvent,
    ScreenedCoinsRegistry, FORMAT_VERSION,
};
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

const BASE_TS: u64 = 1_796_000_000_000;
const SYMBOLS: [&str; 3] = ["BTCUSDT", "ETHUSDT", "SOLUSDT"];

fn deterministic_bars(n: usize, seed: u64, base_ts: u64) -> Vec<Bar> {
    let mut bars = Vec::with_capacity(n);
    let mut price = 100.0 + (seed as f64) * 15.0;
    for i in 0..n {
        let idx = (i as u64) + seed * 17;
        let phase = idx % 80;
        let drift = if phase < 40 { 0.0024 } else { -0.0019 };
        let osc = 0.0008 * (((i * 11 + (seed as usize) * 5) as f64) * 0.39).sin();
        let o = price;
        let c = (price * (1.0 + drift + osc)).max(1.0);
        let high = o.max(c) * 1.0012;
        let low = o.min(c) * 0.9988;
        let volume = 800.0 + (((i * 9 + (seed as usize) * 3) % 250) as f64) * 4.0;
        bars.push(Bar {
            open_time_ms: base_ts + (i as u64) * 60_000,
            close_time_ms: base_ts + (i as u64) * 60_000 + 59_999,
            open: o,
            high,
            low,
            close: c,
            volume,
        });
        price = c;
    }
    bars
}

fn interleaved_stream(symbols: &[&str], bars_per_symbol: usize) -> Vec<(String, Bar)> {
    let mut by_sym = BTreeMap::new();
    for (si, &s) in symbols.iter().enumerate() {
        by_sym.insert(s, deterministic_bars(bars_per_symbol, si as u64, BASE_TS));
    }
    let mut out = Vec::with_capacity(symbols.len() * bars_per_symbol);
    for i in 0..bars_per_symbol {
        for &s in symbols {
            out.push((s.to_string(), by_sym[s][i].clone()));
        }
    }
    out
}

#[test]
fn frozen_plasticity_guarantees_exact_zero_bit_hash_drift_and_deterministic_replay() {
    let events = interleaved_stream(&SYMBOLS, 90);
    let mut frz_cfg = ArasConfig::default();
    frz_cfg.learning_enabled = false;
    frz_cfg.memory_enabled = false;

    let mut frozen = Aras::new("frozen-inv", 10_000_000_000, frz_cfg, BASE_TS);
    let hash_0 = frozen.param_hash();
    for (s, b) in &events {
        frozen.on_bar(s, b.clone());
    }
    assert_eq!(frozen.param_hash(), hash_0, "frozen parameter hash drifted");
    assert_eq!(frozen.flow_metrics().atoms_minted, 0);
    assert_eq!(frozen.weight_updates.len(), 0);

    let act_cfg = ArasConfig::default();
    let mut a = Aras::new("det-replay", 10_000_000_000, act_cfg.clone(), BASE_TS);
    for (s, b) in &events {
        a.on_bar(s, b.clone());
    }
    assert_ne!(a.param_hash(), hash_0);
    assert!(a.flow_metrics().atoms_minted >= 1);
    assert_eq!(a.flow_metrics().max_anchor_drift, 0.0);
    assert!(a.params.all_within_bounds());

    let replay_evs: Vec<ReplayEvent> = events
        .iter()
        .map(|(s, b)| ReplayEvent::Bar {
            symbol: s.clone(),
            bar: b.clone(),
        })
        .collect();
    let replayed = Aras::replay("det-replay", 10_000_000_000, act_cfg, BASE_TS, &replay_evs);
    assert_eq!(a.state_digest(), replayed.state_digest());
    assert_eq!(a.param_hash(), replayed.param_hash());
}

#[test]
fn maturity_horizon_has_zero_lookahead_and_prefix_invariance() {
    let mut cfg = ArasConfig::default();
    cfg.horizon_bars = 3;
    let bars = deterministic_bars(60, 0, BASE_TS);

    let mut a = Aras::new("aras-maturity", 10_000_000_000, cfg.clone(), BASE_TS);
    let mut first_ep_bar = None;
    let mut first_ep_id = None;
    let mut first_pred = None;

    for (i, bar) in bars.iter().enumerate() {
        let r = a.on_bar("BTCUSDT", bar.clone());
        if first_ep_bar.is_none() {
            if let Some(ep) = r.episode_id {
                first_ep_bar = Some(i);
                first_ep_id = Some(ep);
                first_pred = r.prediction_bps;
                assert_eq!(a.outcomes_matured, 0);
                assert_eq!(a.flow.plastic_updates, 0);
            }
        } else if let Some(k) = first_ep_bar {
            let step = i - k;
            if step < 3 {
                assert_eq!(a.outcomes_matured, 0);
                assert!(r.matured.is_empty());
            } else if step == 3 {
                assert_eq!(r.matured.len(), 1);
                assert_eq!(r.matured[0].episode_id, first_ep_id.expect("ep"));
                assert_eq!(a.outcomes_matured, 1);
                assert!(r.matured[0].weighted_update);
                break;
            }
        }
    }

    let k = first_ep_bar.expect("first episode");
    let mut prefix = Aras::new("aras-maturity", 10_000_000_000, cfg.clone(), BASE_TS);
    for bar in &bars[..=k] {
        prefix.on_bar("BTCUSDT", bar.clone());
    }
    let mut extended = Aras::new("aras-maturity", 10_000_000_000, cfg, BASE_TS);
    for bar in &bars {
        extended.on_bar("BTCUSDT", bar.clone());
    }
    let ep_pre = prefix
        .journal
        .iter()
        .find(|j| j.kind == "episode")
        .expect("prefix ep");
    let ep_ext = extended
        .journal
        .iter()
        .find(|j| j.kind == "episode")
        .expect("ext ep");
    assert_eq!(ep_pre, ep_ext);
    assert_eq!(
        ep_pre.data.as_ref().expect("data")["prediction_bps"].as_f64(),
        first_pred
    );
}

#[test]
fn screened_coins_blocks_amber_and_red_buys_and_unwinds_held_positions() {
    let reg = ScreenedCoinsRegistry::embedded_v1();
    assert_eq!(
        reg.evaluate("BNBUSDT").status,
        CoinScreenStatus::AmberNoNewEntries
    );
    assert_eq!(reg.evaluate("SUIUSDT").status, CoinScreenStatus::RedExcluded);

    let bars = deterministic_bars(40, 1, BASE_TS);
    let mut a = Aras::new("screen-gate", 10_000_000_000, ArasConfig::default(), BASE_TS);
    let p0 = sbta_aras::types::price_to_micro(bars[0].close);
    a.paper
        .buy(BASE_TS, "BNBUSDT", 500_000_000, p0, 3.0, 2.0, "legacy_amber", 1)
        .expect("seed bnb");
    a.paper
        .buy(BASE_TS, "SUIUSDT", 500_000_000, p0, 3.0, 2.0, "legacy_red", 2)
        .expect("seed sui");

    let r_bnb = a.on_bar("BNBUSDT", bars[1].clone());
    let r_sui = a.on_bar("SUIUSDT", bars[1].clone());
    assert_eq!(r_bnb.action, "sell");
    assert!(r_bnb.reason.contains("unwind_amber"));
    assert_eq!(r_sui.action, "sell");
    assert!(r_sui.reason.contains("unwind_red"));

    for bar in &bars[2..] {
        let rb = a.on_bar("BNBUSDT", bar.clone());
        let rs = a.on_bar("SUIUSDT", bar.clone());
        assert_ne!(rb.action, "buy");
        assert_ne!(rs.action, "buy");
    }
}

#[test]
fn crc32c_slab_continuity_prev_recovery_and_constitution_lock() {
    let cfg = ArasConfig::default();
    let events = interleaved_stream(&SYMBOLS, 60);
    let tmp_dir = std::env::temp_dir().join("sbta_v2_gates_slab_test");
    let _ = fs::remove_dir_all(&tmp_dir);
    fs::create_dir_all(&tmp_dir).expect("mkdir");
    let slab = tmp_dir.join("state.slab");

    let mut a = Aras::new("slab-cont", 10_000_000_000, cfg.clone(), BASE_TS);
    assert!(a.attempt_set_mode(Mode::LiveLocked, BASE_TS + 1).is_err());
    assert_eq!(a.constitution_violations, 1);

    for (s, b) in &events[..60] {
        a.on_bar(s, b.clone());
    }
    let gen1_digest = a.state_digest();
    a.save_slab(&slab).expect("save gen1");

    for (s, b) in &events[60..120] {
        a.on_bar(s, b.clone());
    }
    a.save_slab(&slab).expect("save gen2");

    let loaded = Aras::load_slab(&slab).expect("load gen2");
    assert_eq!(loaded.format_version, FORMAT_VERSION);
    assert_eq!(loaded.state.state_digest(), a.state_digest());

    // Corrupt primary -> recover gen1 from .prev
    let mut raw = fs::read(&slab).expect("read slab");
    let last = raw.len() - 3;
    raw[last] ^= 0x55;
    fs::write(&slab, &raw).expect("corrupt slab");

    let rec = Aras::load_slab(&slab).expect("recover .prev");
    assert!(rec.recovered_from_prev);
    assert_eq!(rec.state.state_digest(), gen1_digest);

    // Corrupt .prev as well -> fail closed
    let mut prev_os = slab.as_os_str().to_os_string();
    prev_os.push(".prev");
    let prev_path = PathBuf::from(prev_os);
    let mut raw_prev = fs::read(&prev_path).expect("read prev");
    raw_prev[28] ^= 0xAA;
    fs::write(&prev_path, &raw_prev).expect("corrupt prev");
    assert!(matches!(
        Aras::load_slab(&slab),
        Err(PersistError::FailClosedBothCorrupt { .. })
    ));

    let _ = fs::remove_dir_all(&tmp_dir);
}

#[test]
fn endogenous_staleness_initiative_and_kill_switch_work() {
    let mut cfg = ArasConfig::default();
    cfg.stale_after_ms = 5_000;
    let bars = deterministic_bars(26, 0, BASE_TS);
    let mut a = Aras::new("initiative", 10_000_000_000, cfg.clone(), BASE_TS);
    for bar in &bars[..25] {
        a.on_bar("BTCUSDT", bar.clone());
    }
    let calm_reserve = a.caps.reserve_target;
    let hb = a.on_heartbeat(bars[24].close_time_ms + 6_000);
    assert_eq!(hb.stale_symbols, vec!["BTCUSDT".to_string()]);
    assert_eq!(hb.opened_resync, vec!["BTCUSDT".to_string()]);
    assert!(hb.caps.reserve_target > calm_reserve);

    let r = a.on_bar("BTCUSDT", bars[25].clone());
    assert!(r.caps.reserve_target < hb.caps.reserve_target);
    assert!(!a
        .intentions
        .open_items()
        .iter()
        .any(|i| i.goal == "resync:BTCUSDT"));

    let mut killed = Aras::new("killed", 10_000_000_000, cfg, BASE_TS);
    killed.set_kill_switch(true, BASE_TS + 1);
    for bar in &bars {
        let rep = killed.on_bar("BTCUSDT", bar.clone());
        assert!(rep.action != "buy" && rep.action != "sell");
    }
    assert!(killed.paper.fills.is_empty());
}

#[test]
fn non_destructive_recalibration_preserves_weights_and_repairs_normalizer_bounds() {
    let events = interleaved_stream(&SYMBOLS, 45);
    let mut a = Aras::new("recal-test", 10_000_000_000, ArasConfig::default(), BASE_TS);
    for (s, b) in &events {
        a.on_bar(s, b.clone());
    }
    let w_before = a.flow.w_out.clone();
    let atoms_before = a.flow.atlas.atoms.len();
    let updates_before = a.flow.plastic_updates;
    let episodes_before = a.memory.episodes.len();
    assert!(atoms_before >= 1);
    assert!(updates_before >= 1);

    // Stage-by-stage progression exposes active=true and focus_symbol=None during calibration.
    let st_init = a.begin_calibration_stage(
        "startup",
        sbta_aras::CalibrationStage::Initializing,
        BASE_TS + 5_000_000,
    );
    assert!(st_init.active);
    assert_eq!(st_init.stage.as_str(), "initializing");
    let snap_cal = a.live_activity_snapshot(BASE_TS + 5_000_000, 20, 900);
    assert_eq!(snap_cal.activity_kind, sbta_aras::ActivityKind::Calibrating);
    assert_eq!(snap_cal.focus_symbol, None);

    // Inject an invalid negative normalizer variance and verify recalibrate repairs it without wiping weights.
    a.flow.norm.var[3] = -0.25;
    let rep = a.recalibrate("manual");
    assert_eq!(rep.trigger, "manual");
    assert_eq!(rep.stages.len(), 4);
    assert_eq!(rep.stages[0].stage.as_str(), "initializing");
    assert_eq!(rep.stages[1].stage.as_str(), "syncing_feeds");
    assert_eq!(rep.stages[2].stage.as_str(), "calibrating_priors");
    assert_eq!(rep.stages[3].stage.as_str(), "ready");
    assert!(!rep.status.active);
    assert!(rep.status.bounds_healthy);
    assert!(rep.weights_preserved);
    assert_eq!(rep.normalizer_repaired_channels, 1);
    assert!((0.0..=100.0).contains(&a.flow.norm.var[3]));
    assert_eq!(a.flow.w_out, w_before);
    assert_eq!(a.flow.atlas.atoms.len(), atoms_before);
    assert_eq!(a.flow.plastic_updates, updates_before);
    assert_eq!(a.memory.episodes.len(), episodes_before);

    // FrozenPlasticity recalibration must keep exact 0-bit param_hash drift.
    let mut frz_cfg = ArasConfig::default();
    frz_cfg.learning_enabled = false;
    frz_cfg.memory_enabled = false;
    let mut frozen = Aras::new("frz-recal", 10_000_000_000, frz_cfg, BASE_TS);
    let h0 = frozen.param_hash();
    let _ = frozen.recalibrate_at("startup", BASE_TS + 1_000);
    assert_eq!(frozen.param_hash(), h0);
}

#[test]
fn live_activity_snapshot_exposes_all_halal_streams_and_never_defaults_non_coin_to_btc() {
    let events = interleaved_stream(&["ETHUSDT", "SOLUSDT", "LINKUSDT"], 30);
    let mut a = Aras::new("live-act", 10_000_000_000, ArasConfig::default(), BASE_TS);
    for (s, b) in &events {
        a.on_bar(s, b.clone());
    }
    a.paper.positions.clear();

    let market_inputs: Vec<sbta_aras::MarketWatchInput> = sbta_aras::APPROVED_HALAL_SYMBOLS
        .iter()
        .enumerate()
        .map(|(i, &sym)| sbta_aras::MarketWatchInput {
            symbol: sym.to_string(),
            price: 100.0 + (i as f64) * 25.0,
            chg_pct: 0.4,
            floor_price: (100.0 + (i as f64) * 25.0) * 0.985,
            target_price: (100.0 + (i as f64) * 25.0) * 1.025,
            is_held: false,
        })
        .collect();

    let now_ms = BASE_TS + 31 * 60_000 + 7_000;
    let last_poll_ms = now_ms - 6_000;

    // 1. Paused scanning across 9 Halal coins -> focus_symbol MUST be None (never "BTC").
    a.set_autonomy_paused(true, now_ms);
    let snap_paused =
        a.live_activity_with_market(now_ms, last_poll_ms, 20, 900, true, &market_inputs);
    assert_eq!(snap_paused.watching.len(), 9);
    assert_eq!(snap_paused.activity_kind, sbta_aras::ActivityKind::Paused);
    assert_eq!(snap_paused.focus_symbol, None);
    assert_eq!(snap_paused.next_check_secs, 14);
    assert!((1..=900).contains(&snap_paused.bar_close_secs));
    assert!(!snap_paused.doing_headline.contains('_'));
    assert!(!snap_paused.next_action_when.contains('_'));

    // 2. Active single holding on ETH -> ActivityKind::Holding with focus_symbol == Some("ETH").
    a.set_autonomy_paused(false, now_ms + 1);
    let mut held_eth = market_inputs.clone();
    for m in &mut held_eth {
        if m.symbol == "ETH" {
            m.is_held = true;
        }
    }
    let snap_hold =
        a.live_activity_with_market(now_ms + 1_000, last_poll_ms, 20, 900, true, &held_eth);
    assert_eq!(snap_hold.activity_kind, sbta_aras::ActivityKind::Holding);
    assert_eq!(snap_hold.focus_symbol, Some("ETH".to_string()));
    assert!(snap_hold.doing_headline.contains("Ethereum"));
}

#[test]
fn ten_minute_situational_cycle_preserves_zero_bit_frozen_drift_and_scores_all_9_coins() {
    let mut frz_cfg = ArasConfig::default();
    frz_cfg.learning_enabled = false;
    frz_cfg.memory_enabled = false;
    let mut frozen = Aras::new("frz-10m", 10_000_000_000, frz_cfg, BASE_TS);
    let h0 = frozen.param_hash();

    let mut inputs = Vec::new();
    for (idx, &sym) in sbta_aras::APPROVED_HALAL_SYMBOLS.iter().enumerate() {
        let d_bars = deterministic_bars(90, idx as u64, BASE_TS - 91 * 86_400_000);
        let h4_bars = deterministic_bars(180, (idx + 10) as u64, BASE_TS - 181 * 14_400_000);
        let m5_bars = deterministic_bars(60, (idx + 20) as u64, BASE_TS - 61 * 300_000);
        let prof = frozen
            .ingest_historical_context(sym, &d_bars, &h4_bars, &m5_bars)
            .expect("profile");
        assert_eq!(prof.symbol, sym);
        assert_eq!(prof.daily_bars_count, 90);
        assert_eq!(prof.h4_bars_count, 180);

        frozen.on_live_microstructure_detail(sym, 0.54, 0.6, 850, 0.03, BASE_TS);
        let last_px = m5_bars.last().map(|b| b.close).unwrap_or(100.0);
        inputs.push(sbta_aras::SituationalCoinInput {
            symbol: sym.to_string(),
            price: last_px,
            chg_24h_pct: 0.8,
            is_held: sym == "BTC",
            held_qty: if sym == "BTC" { 0.02 } else { 0.0 },
            cost_basis_usd: if sym == "BTC" { last_px * 0.02 * 0.99 } else { 0.0 },
            avg_entry_price: if sym == "BTC" { last_px * 0.99 } else { 0.0 },
            floor_price: last_px * 0.975,
            target_price: last_px * 1.035,
        });
    }

    assert!(frozen.is_situational_cycle_due(BASE_TS));
    let rep = frozen.evaluate_situational_cycle(BASE_TS, true, 4_000.0, 6_000.0, &inputs);
    assert_eq!(rep.decision_interval_secs, 600);
    assert_eq!(rep.next_decision_in_secs, 600);
    assert_eq!(rep.coin_decisions.len(), 9);
    assert!(!frozen.is_situational_cycle_due(BASE_TS + 599_000));
    assert!(frozen.is_situational_cycle_due(BASE_TS + 600_000));

    // FrozenPlasticity 0-bit parameter hash drift MUST hold across full 9-coin history + microstructure + 10m decision!
    assert_eq!(frozen.param_hash(), h0, "FrozenPlasticity drifted during 10m situational cycle");

    // Multi-coin HOLD logs timeline entry with focus_symbol == None when 0 buys/sells.
    if rep.buy_symbols.is_empty() && rep.sell_symbols.is_empty() {
        let timeline = frozen.activity_timeline(5);
        assert_eq!(timeline[0].focus_symbol, None);
    }
}
