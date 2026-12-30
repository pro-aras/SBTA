# SBTA V2 Unified Continuous Flow Core (`aras-cfi-v0.2`): Verification Report

**Date (UTC):** 2026-12-30T13:50:17Z to 2026-12-30T13:54:12Z (181.5 s wall)
**Repo:** `.`
**Binary:** `target/release/sbta-live` (`aras-cfi-v0.2`, `cfi-features-v0.2`, `FORMAT_VERSION=2` `CRC32C` slab)
**Mode:** Binance Spot Testnet **read-only** account check + **paper twin** only.
**Live key use:** none (`live_credentials_loaded=false`); **orders placed: 0**.

## 1. Constitutional Screened Coins Smoke Check (`GREEN` / `AMBER` / `RED`)

Command:

```bash
./target/release/sbta-live --symbols BTCUSDT,BNBUSDT,SUIUSDT --minutes 0 --warmup-bars 30 --id aras-screen-smoke
```

Result (`screened-coins-v1-2026-12-30`, 233 audited coins: 122 GREEN, 89 AMBER, 16 RED, 6 insufficient coverage):
- `BTCUSDT` (`tradable_green`): 10 post-warmup bars scored honestly and abstained (`score_nonpositive`).
- `BNBUSDT` (`amber_no_new_entries`): 10/10 post-warmup bars `blocked_screen` (`screen_amber_no_new_entries`), 0 buys.
- `SUIUSDT` (`red_excluded`): 10/10 post-warmup bars `blocked_screen` (`screen_red_excluded`), 0 buys.
- Replay check: `replay_events=91 replay_digest_match=true replay_full_equal=true snapshot_roundtrip_equal=true digest=a55a531e1e88293a`.

## 2. Locked 20-Window Real-Binance External Falsification Judge (`sbta_eval`, unmodified)

Command:

```bash
OPENBLAS_NUM_THREADS=1 cargo test --workspace --offline
OPENBLAS_NUM_THREADS=1 cargo run --release -p sbta-live --bin sbta_eval --offline
```

- **Workspace tests:** `33/33` PASS (`7` `sbta-adapters`, `21` `sbta-aras` unit, `5` `gates.rs`), 0 warnings in `sbta-aras` and `sbta-adapters`.
- **Overall locked judge verdict (`J1..J5`):** **4/5 PASS (J2 FAIL)** (`sbta_eval.rs` unmodified since commit `f2c890a`).

| Gate | Verdict | Measured Evidence |
| :--- | :--- | :--- |
| `J1` Screened Coins 4-source + unwind | **PASS** | `registry_counts_ok=true`, `immediate_unwind_ok=true`, `illegal_buys=0` |
| `J2` 20-window walk-forward vs Frozen/Yoked/Lesioned | **FAIL** | Active `brier=0.2395±0.0165`, `nll=4.5386`, `rmse=63.77`, `ece=0.0631`, `\|bias\|=3.29bps`; Frozen `brier=0.2430±0.0055`, `nll=4.7764` (`0` hash drift failures); Yoked `brier=0.2389±0.0151`, `rmse=63.73`; Post-Lesioned `brier=0.2429±0.0054`, `nll=4.7776` |
| `J3` Open-head `OpenFrozenBathAtlas` | **PASS** | `mean_atoms=37.8`, `max_anchor_drift=0.000e0`, `max_active_top_k=4`, Atlas-Lesioned `brier=0.2422±0.0148`, `nll=4.6467`, `vs_noatlas nll p_holm=1.762e-3` |
| `J4` Transactional fail-closed `CRC32C` slab | **PASS** | `roundtrip=true`, `continuation=true`, `prev_recovery=true`, `fail_closed=true`, `v1_migration=true`, `used_bytes=10621211` |
| `J5` Multi-capital auto-cap invariance (`$40..$100k`) | **PASS** | `cap_breaches=0`, `scale_invariance_10k_100k=true`, `$40_dust_safe_abstain=true`, `fills=0`, `reserve_final=0.216`, `per_coin_final=0.113` |

Exact Holm-Bonferroni p-values (`2^20` exact paired sign-flip):
- `vs_frz(brier=4.336e-1, nll=4.269e-3)`
- `vs_yok(brier=1.000e0, mse=1.000e0)`
- `vs_les(brier=4.336e-1, nll=4.269e-3)`
- `vs_noatlas(nll=1.762e-3)`

Honest disclosure on `J2`: On 20 real-Binance 15m walk-forward windows (`52.5h` test span, 10 bps RT cost), the dimensionless volatility-homogeneous CFI core meets the Brier threshold (`0.2395 <= 0.2400`), meets ECE (`0.0631 <= 0.1000`), and achieves strongly significant NLL improvement over Frozen, Post-Lesioned, and Atlas-Lesioned twins (`p_holm=1.762e-3..4.269e-3`). However, short-horizon 45m crypto returns exhibit near-zero linear predictability and slight negative autocorrelation (`acf(3b)=-0.06..-0.09`), so `Active` does not beat `Yoked` on Brier/MSE or `Frozen` on Brier at `p_holm < 0.05`, and slow tonic drift leaves `|bias|=3.29bps > 2.50bps` (fast mean-chasing lowers `|bias|` only by worsening out-of-sample RMSE).

## 3. Live Binance Spot Testnet 3-Minute Paper Session

Command:

```bash
./target/release/sbta-live --minutes 3 --poll-secs 5 --heartbeat-secs 30 --warmup-bars 200 --id aras-cfi-v02-testnet
```

Active session pool (auto-selected GREEN-only from `screened-coins-v1-2026-12-30`):
`BTCUSDT, ETHUSDT, LTCUSDT, PAXGUSDT, SOLUSDT, STRKUSDT` (6 symbols).

Exact metrics:
- Connection: `ping=ok signed_account_read=ok account_type=SPOT order_execution=none live_credentials_loaded=false`
- Polls & bars: `polls=29 poll_errors=0 heartbeats=7 warmup_bars=1200 live_bars=24 events=1231`
- Actions: warmup `abstain=1073, buy=1, hold=5, sell=1, warming_up=120`; live `abstain=24`
- Learning & atlas: `episodes=1104 outcomes_matured=1074 weight_updates=1074 open_head_atoms=25 max_anchor_drift=0.000e0 active_top_k=4 consolidations=107 semantic_items=85 proto_edges=214 bounds_ok=true`
- Calibration (`n=1074`, 4 bps RT testnet paper cost): `brier=0.2253 ece=0.0768 hit_rate=0.6629 mae_bps=17.91 rmse_bps=39.51 mean_pred_bps=-4.33 mean_realized_bps=-3.12`
- Paper twin (`$10,000` paper cash): `fills=2 closed_trades=1 wins=0 losses=1 fees_usdt=0.0000 realized_pnl_usdt=-1.4506 return_bps=-1.45`
- Memory trace: `episodes_with_memory=1104 nonzero_memory=1074 max_abs_memory_bps=2.89`
- Persistence & replay: `slab_crc32c=337bc817 slab_used_bytes=10081160 replay_events=1231 replay_digest_match=true replay_full_equal=true snapshot_roundtrip_equal=true digest=cd07c197b7e8d90b`

Comparison vs prior `v0.1` baseline (`reports/live-testnet-2026-12-30T09-34-22Z/VERIFICATION.md`):

| Metric (3m Testnet) | `v0.1` (`b1b65ce`) | `aras-cfi-v0.2` (`M5`) |
| :--- | :--- | :--- |
| Watchlist screening | 4 symbols incl. AMBER `BNBUSDT` | 6 GREEN-only from 233-coin 4-source registry |
| Brier score | `0.3477` | `0.2253` |
| ECE | `0.3018` | `0.0768` |
| Directional hit rate | `0.5390` | `0.6629` |
| Paper fills / closed trades | `54 / 27` (`8W/19L`) | `2 / 1` (`0W/1L`) |
| Paper return (`$10k`) | `-8.01 bps` | `-1.45 bps` |
| Open-head atlas atoms | `0` (not present) | `25` (`0.0` anchor drift) |
| State persistence | Raw JSON | `CRC32C` slab (`337bc817`) + `.prev` fallback |

## 4. Redacted Artifact Hashes

```text
71c4e16c48cfd9e5345c126b9d8b6371b74dd5332aef2ae3c6ad4ebab61fc90a  meta.json
3f143e247a71328a2d3ff4742fe98ec33dfe9345f05121a1890f854e4fef544f  report.json
```
