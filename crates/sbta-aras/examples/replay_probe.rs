use sbta_aras::{Aras, ArasConfig, ReplayEvent};
use std::env;
use std::fs;

fn run_cfg(events: &[ReplayEvent], cfg: ArasConfig, label: &str) {
    let mut aras = Aras::new("probe", 10_000_000_000, cfg, 1_796_000_000_000);
    let mut actions = std::collections::BTreeMap::new();
    for ev in events {
        match ev {
            ReplayEvent::Bar { symbol, bar } => {
                let r = aras.on_bar(symbol, bar.clone());
                let c = actions.entry(r.action).or_insert(0usize);
                *c += 1;
            }
            ReplayEvent::Heartbeat { ts_ms } => {
                aras.on_heartbeat(*ts_ms);
            }
        }
    }
    let cal = aras.calibration_summary();
    println!(
        "{label}: fills={} closed={} pnl_usdt={:.2} eq={:.2} actions={:?} brier={:.4} hit={:?} mean_pred={:.1} mean_real={:.1} w={:?} sem={} assoc={}",
        aras.paper.fills.len(),
        aras.paper.closed_trades,
        aras.paper.realized_pnl_micro as f64 / 1e6,
        aras.paper.equity_micro(&aras.marks_micro) as f64 / 1e6,
        actions,
        cal.brier,
        cal.hit_rate,
        cal.mean_pred_bps,
        cal.mean_realized_bps,
        aras.weights().unwrap(),
        aras.memory.semantic.len(),
        aras.memory.proto_graph.edges.len()
    );
}

fn main() {
    let path = env::args().nth(1).expect("events path");
    let content = fs::read_to_string(&path).expect("read events");
    let mut events = Vec::new();
    for line in content.lines() {
        if line.trim().is_empty() {
            continue;
        }
        events.push(serde_json::from_str::<ReplayEvent>(line).expect("parse event"));
    }
    println!("events={}", events.len());
    for horizon in [3u32, 5, 10, 15, 20] {
        for (fee, slip) in [(4.0, 2.0), (0.0, 2.0), (1.0, 1.0)] {
            let mut cfg = ArasConfig::default();
            cfg.horizon_bars = horizon;
            cfg.max_hold_bars = (horizon * 2).max(6);
            cfg.fee_bps = fee;
            cfg.slippage_bps = slip;
            run_cfg(&events, cfg, &format!("h={horizon} fee={fee} slip={slip}"));
        }
    }
}
