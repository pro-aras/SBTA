use sbta_aras::{Aras, ArasConfig, Bar};

fn make_series(symbol: &str, n: usize, seed: u64, base_ts: u64) -> Vec<Bar> {
    let mut bars = Vec::new();
    let mut price = 100.0 + seed as f64;
    for i in 0..n {
        let idx = i as u64 + seed * 17;
        let phase = idx % 90;
        let drift = if phase < 45 { 0.0022 } else { -0.0018 };
        let noise = 0.0007
            * (((i * 13 + seed as usize * 7) as f64 * 0.37).sin()
                + 0.5 * ((i * 29 + seed as usize) as f64 * 0.11).cos());
        let ret = drift + noise;
        let o = price;
        let c = (price * (1.0 + ret)).max(1.0);
        let high = o.max(c) * 1.0004;
        let low = o.min(c) * 0.9996;
        let volume = 1000.0 + ((i * 7 + seed as usize * 3) % 200) as f64 * 3.0;
        bars.push(Bar {
            open_time_ms: base_ts + i as u64 * 60_000,
            close_time_ms: base_ts + i as u64 * 60_000 + 59_999,
            open: o,
            high,
            low,
            close: c,
            volume,
        });
        price = c;
    }
    let _ = symbol;
    bars
}

fn main() {
    let mut cfg = ArasConfig::default();
    cfg.consolidation_every = 5;
    let symbols = ["BTCUSDT", "ETHUSDT", "SOLUSDT"];
    let base = 1_796_000_000_000u64;
    let mut by_symbol = std::collections::BTreeMap::new();
    for (si, s) in symbols.iter().enumerate() {
        by_symbol.insert(*s, make_series(s, 140, si as u64, base));
    }
    let mut events = Vec::new();
    for i in 0..140 {
        for s in symbols.iter() {
            events.push((*s, by_symbol[s][i].clone()));
        }
    }
    let mut a = Aras::new("probe", 10_000_000_000, cfg.clone(), base);
    let mut actions = std::collections::BTreeMap::new();
    for (s, bar) in &events {
        let r = a.on_bar(s, bar.clone());
        *actions.entry(r.action.clone()).or_insert(0usize) += 1;
    }
    println!("actions={:?}", actions);
    println!("weights={:?}", a.weights());
    println!("cal={:?}", a.calibration_summary());
    println!("updates={} outcomes={} eps={} cons={} sem={}", a.weight_updates.len(), a.outcomes_matured, a.episodes_recorded, a.consolidations, a.memory.semantic.len());
    println!("paper cash={} equity={} fills={} realized={} closed={} wins={} losses={}", a.paper.cash_micro, a.paper.equity_micro(&a.marks_micro), a.paper.fills.len(), a.paper.realized_pnl_micro, a.paper.closed_trades, a.paper.winning_trades, a.paper.losing_trades);
    println!("self_model={:?}", a.self_model);
    println!("drives={:?}", a.drives);
    println!("beliefs={} proposals={} intentions={}", a.beliefs.len(), a.self_model.proposals.len(), a.intentions.items.len());
    println!("semantic sample={:?}", a.memory.semantic.iter().take(3).collect::<Vec<_>>());
    println!("proto_graph sample={:?}", a.memory.proto_graph.edges.iter().take(2).collect::<Vec<_>>());
    // frozen twin
    let mut cfg_f = cfg.clone();
    cfg_f.learning_enabled = false;
    cfg_f.memory_enabled = false;
    let mut f = Aras::new("probe", 10_000_000_000, cfg_f, base);
    for (s, bar) in &events {
        f.on_bar(s, bar.clone());
    }
    println!("FROZEN cal={:?} weights={:?} fills={}", f.calibration_summary(), f.weights(), f.paper.fills.len());
    // no-memory twin
    let mut cfg_n = cfg.clone();
    cfg_n.memory_enabled = false;
    let mut nm = Aras::new("probe", 10_000_000_000, cfg_n, base);
    let mut actions_nm = std::collections::BTreeMap::new();
    for (s, bar) in &events {
        let r = nm.on_bar(s, bar.clone());
        *actions_nm.entry(r.action.clone()).or_insert(0usize) += 1;
    }
    println!("NOMEM actions={:?} cal={:?} weights={:?}", actions_nm, nm.calibration_summary(), nm.weights());
    // compare actions per event from journals? we can rerun and zip reports
    let mut cfg_m2 = cfg.clone();
    let mut a1 = Aras::new("a1", 10_000_000_000, cfg_m2.clone(), base);
    cfg_m2.memory_enabled = false;
    let mut a2 = Aras::new("a2", 10_000_000_000, cfg_m2, base);
    let mut diffs = 0;
    for (s, bar) in &events {
        let r1 = a1.on_bar(s, bar.clone());
        let r2 = a2.on_bar(s, bar.clone());
        if r1.action != r2.action { diffs += 1; }
    }
    println!("ACTION DIFFS full vs nomem = {diffs}");

    // Reset twin test on 130-bar series, continuation with up regime on AAA.
    let mut by130 = std::collections::BTreeMap::new();
    for (si, s) in symbols.iter().enumerate() {
        by130.insert(*s, make_series(s, 130, si as u64, base));
    }
    let mut events130 = Vec::new();
    for i in 0..130 {
        for s in symbols.iter() {
            events130.push((*s, by130[s][i].clone()));
        }
    }
    let mut cfg2 = cfg.clone();
    cfg2.consolidation_every = 5;
    let mut learned = Aras::new("l", 10_000_000_000, cfg2.clone(), base);
    for (s, bar) in &events130 {
        learned.on_bar(s, bar.clone());
    }
    println!("learned weights end 130={:?}", learned.weights());
    // build next AAA bar i=130 manually matching generator price continuation
    let mut all_aaa = make_series("BTCUSDT", 131, 0, base);
    let next_bar = all_aaa.pop().unwrap();
    let mut learned2 = learned.clone();
    let r_learned = learned2.on_bar("BTCUSDT", next_bar.clone());
    let mut reset = learned.clone();
    reset.reset_learning_to_prior(next_bar.close_time_ms);
    let r_reset = reset.on_bar("BTCUSDT", next_bar.clone());
    println!("continuation AAA: learned action={} reason={} pred={:?} | reset action={} reason={} pred={:?}", r_learned.action, r_learned.reason, r_learned.prediction_bps, r_reset.action, r_reset.reason, r_reset.prediction_bps);
    let snap = learned.to_snapshot_json().unwrap();
    let restored = Aras::from_snapshot_json(&snap).unwrap();
    let snap2 = restored.to_snapshot_json().unwrap();
    let first_diff = snap.as_bytes().iter().zip(snap2.as_bytes()).position(|(a, b)| a != b);
    println!("digest learned={} restored={} reset={} equal_snapshot={} lens={}/{} first_diff={:?}", learned.state_digest(), restored.state_digest(), learned2.state_digest(), restored == learned, snap.len(), snap2.len(), first_diff);
    if let Some(i) = first_diff { let s = i.saturating_sub(60); println!("diff ctx orig={} restored={}", &snap[s..(i+80).min(snap.len())], &snap2[s..(i+80).min(snap2.len())]); }
}
