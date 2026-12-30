# SBTA V2 Intelligence core — live testnet paper session verification

**Date (UTC):** 2026-12-30T09:34:22Z → 2026-12-30T09:37:24Z (181.0 s wall)
**Host:** linux-x86_64 · **Repo:** `.` · **Binary:** `target/release/sbta-live`
**Mode:** Binance Spot Testnet **read-only** account check + **paper twin** only.
**Live key use:** none (`live_credentials_loaded=false`); **orders placed: 0**.

## Command

```bash
cd .
./target/release/sbta-live --minutes 3 --poll-secs 5 --heartbeat-secs 30 --warmup-bars 200
```

Default watchlist (research-only, not a Shariah Screened Coins registry):
`BTCUSDT, ETHUSDT, BNBUSDT, SOLUSDT`. Stored session dir:
`./data/live-sessions/2026-12-30T09-34-22Z-aras-live-paper/`
(gitignored; the small `events.jsonl`, `meta.json`, `report.json` copies are in this folder).

## Cost/config declaration for this run

- bars: 1m closed klines; warmup 200/symbol (800 total), live 12 bars (3 minutes × 4 symbols)
- horizon: 5 bars; max hold: 10 bars
- fees: 0 bps derived from the verified testnet account `commissionRates` (maker=0, taker=0)
- slippage: 2 bps adverse per side → round-trip cost 4 bps
- starting paper cash: 10,000 USDT
- This is a research testnet session, **not** a profitability claim and **not** production
  Shariah Screened Coins selection.

## Exact stdout

```text
testnet: ping=ok signed_account_read=ok type=SPOT can_trade=true can_withdraw=true funded_assets=117 usdt_free=273056.5283 maker=0 taker=0
SBTA V2 intelligence core live testnet paper session
connection: binance_spot_testnet ping=ok signed_account_read=ok account_type=SPOT can_trade=true can_withdraw=true funded_assets=117 usdt_free=273056.5283 order_execution=none
credentials: testnet_key=true testnet_secret=true live_credentials_loaded=false (TestnetCredentials { api_key: <redacted>, api_secret: <redacted>, configured: true })
session: minutes=3 poll_secs=5 polls=31 poll_errors=0 heartbeats=7 warmup_bars=800 live_bars=12 events=819
warmup actions: abstain=595,buy=27,hold=71,sell=27,warming_up=80
live actions: abstain=12
learning: episodes=732 outcomes_matured=712 weight_updates=712 consolidations=71 semantic_items=12 assoc_edges=41 bounds_ok=true
weights_final: Some([-15.527102694060268, -4.308588609038302, 7.369553668076811, -27.746841123367336, -19.935474849807395, -9.07467703024358, -4.94084674975599, 25.20650167172839])
calibration: n=712 brier=0.3477 ece=0.3018 hit_rate=Some(0.5390173410404624) mae_bps=17.26 rmse_bps=21.46
paper_twin: fills=54 closed_trades=27 wins=8 losses=19 fees_usdt=0.0000 realized_pnl_usdt=-8.0083 unrealized_pnl_usdt=0.0000 equity_usdt=9991.9917 return_bps=-8.01
intentions: total=27 open=0 resync_opened=0 dominant_drive=understanding
memory trace: episodes_with_memory=732 nonzero_memory=712 max_abs_memory_bps=26.45
verification: replay_events=819 replay_digest_match=true replay_full_equal=true snapshot_roundtrip_equal=true digest=a4959e046633af98
session_dir: ./data/live-sessions/2026-12-30T09-34-22Z-aras-live-paper
```

## What the live session verified

- **Testnet public + signed read:** `/api/v3/ping`, `/api/v3/time`,
  `/api/v3/exchangeInfo?symbol=…` (TRADING, LOT_SIZE/PRICE_FILTER/NOTIONAL parsed),
  `/api/v3/klines?interval=1m` and signed `/api/v3/account` succeeded.
  Credentials loaded selectively from `<local-secrets-env>` (only
  `BINANCE_TESTNET_KEY` / `BINANCE_TESTNET_SECRET` retained; names only in meta; values redacted).
- **Live market ingestion:** 31 polls, **0 poll errors**, 12 new closed 1m bars fed in
  real time (3 minute boundaries × 4 symbols), 7 heartbeats with per-event live cap recompute.
- **Live weight formation:** predictor weights moved between warmup and session close
  (`weights_after_warmup` → `weights_final` in `report.json`); 712 matured outcomes,
  712 RLS updates (parameter record version 744 = 712 updates + 32 time-decay relaxations),
  evidence IDs capped at 256 on the single persisted parameter record, all weights in bounds.
- **Memory formation:** 12 semantic items, 41 association edges, 712 episodes with nonzero
  memory contribution (max |memory bias| 26.45 bps), 71 consolidations, 27 paper-hold intentions
  opened/closed with outcomes. One L2 self-edit proposal was created from consecutive paper losses.
- **Paper twin:** 54 fills (buy/sell), 27 closed paper trades (8 wins, 19 losses), no open position
  at close, realized −8.0083 USDT (−8.01 bps) on 10,000 USDT paper cash, fees 0 (testnet commission).
  All trades occurred during the 200-bar/symbol real testnet warmup feed; the 12 live bars were
  scored negative after costs and correctly abstained (no forced trades).
- **Deterministic replay:** replaying the persisted 819 events from scratch reproduces the final
  state digest `a4959e046633af98` exactly (`replay_digest_match=true`, `replay_full_equal=true`);
  snapshot JSON round-trip is identical (`snapshot_roundtrip_equal=true`).
- **Safety:** no order-placement methods exist in `sbta-adapters`; runner never requests
  `LiveLocked`; `Aras::attempt_set_mode(LiveLocked)` is tested to fail with audit; kill switch
  blocks paper orders; live API credential names are never loaded.

## Honest caveats

- **Calibration is poor in this short sample**: Brier 0.348, ECE 0.302, directional hit rate 0.539
  with mean predicted −11.3 bps vs realized −3.2 bps (the model over-extrapolates low-frequency
  features after only 700 outcomes). The core records this honestly; no tuning was done post-hoc
  to make metrics look better.
- 4-symbol watchlist is a research watchlist; production must consume the real Screened Coins
  registry (≥3/4 sources, RED/NON_COMPLIANT excluded).
- This is a testnet paper test only; live mode remains locked, no real orders, no production keys.
- Open architecture decisions remain: AMBER policy, live-cap coefficient priors, remote linking,
  frontend stack, news source budget, cleanup.

## Artifact hashes

```text
038dfaf9baa445d182c51d5ba9ebc447aa9aefc37879676931a28bc0e679ff26  events.jsonl
fc8ea9bee977d82018d5f7f73dc2e77dcc02a2992c3837029e8fda3e9f3c211a  meta.json
8ff237e14ccdd1bdb448048fcc20c6d0f53d384559577a0d3696656c8a9ff95d  report.json
```

<!-- edit: OpenCode (DeepSeek V4.1 Flash), 2026-12-30 13:40 +0400 — record live testnet paper session verification. -->
