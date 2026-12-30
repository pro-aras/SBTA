# SBTA

Adaptive Halal spot-finance tracking, plain-language market guidance, monthly statements, and Zakat record-keeping in one calm desktop application.

## Highlights

- **Portfolio & Profit Integrity**: Separates deposits, withdrawals, and exchange transfers from true trading profit so your return curve stays accurate.
- **Live Activity & Plain Explanations**: Shows what is happening across approved Halal coins right now with concise driver reasons and calm pause/resume controls.
- **Holdings & Protective Floors**: Tracks active positions with clear price floors, targets, and next-step plans.
- **Approved Halal Coin Universe**: Focuses strictly on verified approved spot assets (`BTC`, `PAXG`, `ETH`, `LINK`, `SOL`, `AVAX`, `LTC`, `ADA`, `NEAR`) with search, filters, and deep views.
- **Adaptive Learning**: Tracks live forecast accuracy, calibration progress, and matured forecast-versus-reality lessons over time without offline language models.
- **Monthly Statements**: Produces balanced monthly capital-and-profit bridges with one-click resolution for unmatched transfers and downloadable `CSV` and `PDF` records.
- **Optional Zakat Card**: Supports `Silver 595g` and `Gold 85g` Nisab thresholds, `Lunar 2.5%` and `Solar 2.58%` calculation bases, practice preview on Testnet, live Hawl tracking, purification records, and exports. Toggle it on or off anytime from Settings.
- **Adaptive Desktop Interface**: Clean mostly-black obsidian dark mode and crisp daylight light mode, `Light / Dark / Auto` switch, privacy blur, zero-gap card reflow, and encrypted portable local backups.

---

## Developer & Architecture Reference

This section documents the engineering architecture, safety guarantees, reproducible benchmarks, and build/test commands for contributors.

### Safety & Persistence Guarantees
- **Read-Only Live Exchange Mode**: `Mode::LiveLocked` is constitutionally rejected inside `sbta-aras`; no live order placement methods exist in `sbta-adapters`.
- **Transactional Storage Split**: Bounded cognitive/numeric state stays in `ARASCFI2` `CRC32C`-verified slabs (`< 4 MB` invariant; `.tmp -> .prev -> primary` swap, fail-closed double-corrupt fallback), while append-only history, fills, balance flows, monthly rollups, Zakat Hawl state, and workspace preferences live in indexed **SQLite WAL** (`sbta-store`) with strict `era` isolation (`live`, `testnet`, `paper`, `dummy_qa`) and `i64` micro-unit integer money (`1 USD = 1_000_000 micro`).
- **Encrypted Backups**: `.sbta-backup` envelopes use `AES-256-GCM` with PBKDF2-HMAC-SHA256 key derivation and per-file `CRC32C` verification, shadow-validating both the slab and SQLite database before swapping live state.
- **Exchange Hardening (`sbta-adapters::hardening`)**: Venue auto-detection (Testnet vs Live read-only), server clock-skew offset sync, `15 s` feed staleness watchdog, strict `id > last_id` cursor filtering for inclusive `myTrades` APIs, `origClientOrderId` retry guard, and stdin-configured Telegram alerts (bot token never placed in argv).

### Intelligence Core (`aras-cfi-v0.3`) & 3-Tier North-Star Benchmark
Evaluated on 20 walk-forward real-Binance 15m windows (`split = 210/420`, `10 bps` round-trip cost, `horizon = 3 bars`) using the locked unmodified judge (`crates/sbta-live/src/bin/sbta_eval.rs`) and `sbta_bench` with exact `2^20` paired sign-flip permutation and Holm-Bonferroni correction:

- **Locked Judge (`sbta_eval`)**: `4/5 PASS` (`J1` Screened Coins enforcement, `J3` Open-head `OpenFrozenBathAtlas`, `J4` `< 4 MB` `CRC32C` slab persistence at `2.14 MB`, `J5` `$40..$100k` auto-cap invariance). `J2` remains an honest `FAIL` (`Active Brier = 0.2400` vs `Frozen = 0.2500 [p_holm = 8.978e-3]`, `vs Lesion = 0.2500 [p_holm = 8.978e-3]`, `vs Yoked = 0.2412 [p_holm = 3.424e-1]`, `|bias| = 3.13 bps > 2.50 bps`).
- **3-Tier Benchmark (`sbta_bench`)**:
  - `Current-V2-v0.3 (Active CFI)`: `Brier 0.2400±0.0155`, `NLL 4.5557`, `RMSE 63.94 bps`, `ECE 0.0661`, `2.13 MB` slab (**55.6%** of `NorthStar-Oracle-Regime-Bayes` hindsight ceiling).
  - `LastGen-V1-CMM (5-Expert Hedge)`: `Brier 0.2407±0.0166`, `NLL 4.7021` (`v0.3` NLL advantage `p_holm = 6.676e-6`), **51.7%** of hindsight ceiling.
  - `SOTA-GJR-GARCH-HAR-t(4)`: `Brier 0.2425±0.0176`, `NLL 4.6090` (`v0.3` NLL advantage `p_holm = 2.037e-2`).
  - `SOTA-ONS-CrossSec-Kalman`: `Brier 0.2402±0.0120`, `NLL 4.5380`.
  - `NorthStar-Oracle-Regime-Bayes` (hindsight bound): `Brier 0.2320±0.0170`, `NLL 4.4422`.
  - `No-Atlas` ablation: `Brier 0.2407` (`p_holm = 6.676e-6`), `NLL 4.6454` (`p_holm = 3.759e-3`).
  - `No-CrossCoin-Panel` (16-ch) ablation: `Brier 0.2396`, `NLL 4.5435` (honestly noted negative finding).

See [`reports/northstar-benchmark-v0.3/BENCHMARK_REPORT.md`](reports/northstar-benchmark-v0.3/BENCHMARK_REPORT.md) and [`reports/localhost-e2e-qa/QA_REPORT.md`](reports/localhost-e2e-qa/QA_REPORT.md).

### Build, Test & Run Commands

```bash
# Run all workspace unit & structural gate tests
OPENBLAS_NUM_THREADS=1 cargo test --workspace --offline

# Run locked 20-window real-market judge (unmodified)
OPENBLAS_NUM_THREADS=1 cargo run --release --bin sbta_eval

# Run 3-Tier North-Star Benchmark
OPENBLAS_NUM_THREADS=1 cargo run --release --bin sbta_bench

# Build & launch local desktop/web daemon with isolated practice data
OPENBLAS_NUM_THREADS=1 cargo build --release --bin sbta_v2
./target/release/sbta_v2 --headless --port 8796 --data-dir ./data/practice --seed-dummy-qa

# Run frame-by-frame localhost Chrome CDP QA suite
python3 tools/e2e_localhost_user_qa.py

# Build Linux release tarball + SHA256 checksums
bash tools/package_linux.sh
```

## License

MIT License. See [LICENSE](LICENSE).
