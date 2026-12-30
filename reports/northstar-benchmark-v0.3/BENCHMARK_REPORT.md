# SBTA V2 — 3-Tier North-Star Benchmark (`aras-cfi-v0.3`)

- **Evaluation Protocol:** 20 walk-forward real-Binance 15m windows (`split=210/420`, `10 bps` round-trip cost, `horizon=3 bars`), exact $2^{20}$ paired sign-flip permutation + Holm-Bonferroni.
- **Regime Efficiency vs `NorthStar-Oracle-Regime-Bayes`:** `V2-v0.3` captures **55.6%** of hindsight ceiling (vs `LastGen-V1-CMM` at **51.7%**).
- **State Footprint:** `V2-v0.3` slab = **2234539 bytes** (`2.13 MB`, `< 4 MB` invariant).

| Competitor | Tier | Brier ± SD | NLL | RMSE (bps) | ECE | \|Bias\| (bps) | `p_holm` Brier vs v0.3 | `p_holm` NLL vs v0.3 | State |
| :--- | :--- | :---: | :---: | :---: | :---: | :---: | :---: | :---: | :--- |
| Current-V2-v0.3 (Active CFI) | Tier A — V2 | 0.2400±0.0155 | 4.5557 | 63.94 | 0.0661 | 3.13 | — | — | 2234539 B (<4 MB slab) |
| V2-v0.3 Frozen Null (0-bit drift) | Tier A — Null | 0.2500±0.0000 | 4.7765 | 63.43 | 0.1112 | 4.62 | 1.010e-2 | 7.868e-3 | 0-bit drift |
| V2-v0.3 Yoked Null (shuffled) | Tier A — Null | 0.2412±0.0138 | 4.6072 | 63.65 | 0.0678 | 5.58 | 6.848e-1 | 1.179e-1 | shuffled |
| V2-v0.3 Ablation: No-Atlas | Tier A — Ablation | 0.2407±0.0149 | 4.6454 | 63.76 | 0.0710 | 3.39 | 6.676e-6 | 3.759e-3 | ablated |
| V2-v0.3 Ablation: No-CrossCoin-Panel | Tier A — Ablation | 0.2396±0.0156 | 4.5435 | 63.91 | 0.0652 | 2.94 | 1.000e0 | 1.000e0 | 16-ch only |
| LastGen-V1-CMM (5-Expert MWU Hedge) | Tier A — Last Gen | 0.2407±0.0166 | 4.7021 | 64.10 | 0.0699 | 4.10 | 6.848e-1 | 6.676e-6 | V1 ref (~5.29 GB w/ LLM) |
| Prev-V2-v0.2 (M5 Reference) | Tier A — Prev Gen | 0.2395±0.0165 | 4.5386 | 63.77 | 0.0631 | 3.29 | — | — | 10.62 MB pre-split slab |
| SOTA-GJR-GARCH-HAR-t(df=4) | Tier B — Quant SOTA | 0.2425±0.0176 | 4.6090 | 64.11 | 0.0734 | 2.74 | 1.373e-1 | 2.037e-2 | causal |
| SOTA-ONS-CrossSec-Kalman | Tier B — Quant SOTA | 0.2402±0.0120 | 4.5380 | 63.87 | 0.0602 | 3.85 | 8.264e-1 | 1.000e0 | causal |
| NorthStar-Oracle-Regime-Bayes | Tier C — Ceiling | 0.2320±0.0170 | 4.4422 | 62.97 | 0.0000 | 0.00 | — | — | hindsight bound |
| NorthStar-Oracle-Hindsight-Ridge | Tier C — Ceiling | 0.2345±0.0130 | 4.5216 | 62.16 | 0.0554 | 0.00 | — | — | hindsight bound |
