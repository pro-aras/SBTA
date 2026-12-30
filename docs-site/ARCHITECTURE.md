# SBTA V2 — Architecture Specification

**Status:** DRAFT FOR APPROVAL — no V2 implementation code written yet
**Date:** 2026-12-23 (+04), amended 2026-12-30 (+04)
**Supersedes:** SBTA v1 (stopped and archived at `<archive>/SBTA-V1/`)

---

## 0. What went wrong in V1 (carried forward as design constraints)

| V1 failure | Evidence | Structural fix in V2 |
|---|---|---|
| No agency — a static formula stack called AI | JEPA was fixed-dimension matrices + online AdamW; Aras Core was hand-written allocator rules; AlgoEvo deterministic mutations | Aras Alive Kernel: persistent identity, attention, beliefs, drives, intentions, memory, self-model, bounded self-modification (Section 6) |
| Feedback loop starved | Allocator held 100% cash: `DrawdownCrash 99.7%`, 78/99 decisions blocked `warming_up_causal_features`, 21 `off_rebalance_cadence`; one fast-sleeve bypass traded a negative score | Always-on paper twin; per-symbol readiness with explicit reasons; one coherent allocator; gating never stops perception, simulation, or learning |
| News not used for decisions | Only existed as an optional severity cap (≥7 bearish → cap 0.60) plus an LLM label; never raised exposure, never drove entries; 16 cached rows | News is a first-class flow (Section 5.3): normalized, entity-linked, feature-generating, outcome-attributed, source-reliability learned online |
| Screening not visible | Deterministic Rust Shariah screening existed (124 GREEN / 93 AMBER / 16 RED) but only served as an eligibility filter; most GREEN assets never reached the allocator | Predefined **Screened Coins** registry (Operator, 2026-12-30) replaces continuous runtime screening; every asset decision displays registry snapshot + per-source provenance; all Screened Coins enter the candidate pool |
| 104 of 124 GREEN pairs ignored | Cycle scanned 20 fixed pairs (`DEFAULT_COINS` + capped candidates) | Full Screened Coins registry ranking with explicit liquidity and cost filters; no hardcoded `DEFAULT_COINS` or hidden pair subset |
| Opaque gates | Cash freeze looked like "no action"; reasons buried in per-decision rows | Every blocked decision is a visible node trace with code, values, and thresholds; dashboard explains "why not trading" |
| "Self-adjustment" could not adjust anything | Evolution gated on live episodes that never occurred; latest JEPA candidate p_holm=0.09 never promoted | Versioned workflows + shadow/replay gating + three-level autonomy envelope + auto-rollback; self-changes are logged experiments |
| Wasted effort on LLMs/training | Local LLM harness, news classifier, LoRA training, NanoBeige weights; all deleted 2026-12-23 | No local LLM, no Ollama/llama.cpp, no offline training, no open-weight downloads. Online stateful adaptation only |
| Edge never measured honestly | Two managed round trips, one hit hard stop (-$214); no fee-adjusted baseline comparison | Evaluation is a core flow: fee/slippage-adjusted P&L vs equal-weight GREEN, cash, and fixed baselines from replay and paper twin |

---

## 1. Goals, non-goals, invariants

### Goals

1. **A proper flow system (n8n-like):** every data source, screen, signal, decision, order, and evaluation is a node in a versioned graph; runs are traceable and replayable.
2. **Aras AI as a continuously alive system:** persistent process and memory, endogenous activity, attention, drives, beliefs, intentions, self-model, and bounded self-modification — without offline training and without borrowed LMs.
3. **Shariah-compliant spot trading, cost-aware:** predefined Screened Coins universe (≥3 of 4 sources); screening provenance, news, microstructure/liquidity and cost model actually participate in decisions and are measured.
4. **Radical legibility:** for every allocation/block/order, a user can see the exact inputs, node versions, guard outputs, and trace.
5. **Fast, small, auditable Rust core + clear frontend** built only after the core is verified in paper mode.
6. **Never break the hard laws:** halal spot only; no real orders; no secret values in logs/UI; no turning off safeguards.

### Non-goals

- No claim of consciousness, sentience, or general intelligence. "Alive" is defined behaviorally and tested (Section 6.6).
- No leverage, shorting, derivatives, riba, or non-compliant assets.
- No autonomous live trading. Live mode stays locked; paper and testnet only until Operator unlocks it explicitly.
- No arbitrary code execution by the flow engine or by Aras. Node types are a fixed compiled Rust catalog; graphs only wire and configure approved nodes.
- No local LLM, Ollama, llama.cpp, or downloaded open-weight models. (Future optional external tools must stay outside the money path and be separately approved.)

### Constitutional invariants (immutable by Aras)

1. Shariah compliance gate and spot-only enforcement are mandatory on every order path (Screened Coins registry membership + RED exclusion).
2. Safety laws are immutable to Aras: Shariah gate/spot-only/no leverage/no short, live-mode lock, no secret values, always-on paper twin. **Risk caps are not fixed constants or locked tier states** — every cap (reserve, deployment, per-coin, trade size) is a live output of the versioned risk engine recomputed every market/account event and at least once per second from current account, market, liquidity and model state (§12.3). Aras cannot bypass the engine; changing the risk-engine formula/code requires operator's approval, while calibration coefficients may adapt online within tested bounds.
3. Live order nodes are disabled by build/default config; enabling live requires explicit Operator approval and a visible mode flag.
4. No offline model training. Adaptation is online, bounded, persisted, and inspectable.
5. Paper twin always runs on live market data even when live execution is blocked by any gate.
6. Every decision/action is event-sourced and replayable; no hidden state mutation.
7. Ledger uses exact integer minor units for money; floats are never used for accounting.
8. Secret values are only read at adapter boundaries from files/env; never written to events, traces, UI, or logs.

---

## 2. System overview

```
                       +-------------------------------+
  Market / News /      |         Event Bus             |
  Account / Clock ---> |  typed, durable, ordered      | ---> Event log / traces
  Adapters             +---------------+---------------+
                                       |
             +-------------------------+-------------------------+
             |                                                   |
             v                                                   v
  +---------------------------+                       +----------------------------+
  |   Aras Flow Runtime       | <--- intentions ----> |   Aras Alive Kernel        |
  |  (versioned node graphs)  |                       |  attention, beliefs,       |
  |  market -> screen -> news |                       |  drives, memory, self-model|
  |  -> features -> strategies|                       |  intentions, reflection    |
  |  -> risk -> plan -> exec  |                       +-------------+--------------+
  |  -> ledger -> evaluation  |                                     |
  +-------------+-------------+                                     |
                |                                                   |
                v                                                   v
       +-----------------------------+                  +-----------------------------+
       |  Store                      |                  |  Simulation / Replay        |
       |  state.db, ledger.db,       |                  |  deterministic replay,      |
       |  market files, snapshots    |                  |  virtual clock, paper broker|
       +-----------------------------+                  +-----------------------------+
                |
                v
       +-----------------------------+
       |  API (REST + SSE) -> Web UI |
       +-----------------------------+
```

**Runtime shape:** one Rust daemon `sbtad` (pure Rust core, `#![forbid(unsafe_code)]` where possible), plus CLI `sbta`. The daemon hosts adapters, bus, flow engine, Aras kernel, sim/replay, SQLite stores, and local HTTP/SSE API. Frontend is a static app served by the daemon on loopback. Heavy CPU work (replays, optimization) runs in bounded worker tasks; it never blocks the event loop or order protection.

### Crates / components

| Component | Responsibility |
|---|---|
| `sbta-types` | Event envelope, IDs, money units, asset IDs, typed payload schemas, shared domain types |
| `sbta-store` | SQLite state db, double-entry ledger db, migrations, snapshots, append-only event log, query helpers |
| `sbta-bus` | In-process typed pub/sub + durable enqueue + outbox dispatch; dedupe/idempotency |
| `sbta-flow` | Workflow definitions, validation, trigger registry, scheduler, executor, node registry, run traces, replay hooks |
| `sbta-nodes` | Compiled node catalog: sources, Screened Coins registry, features, news, strategies, portfolio, risk gate, execution, ledger, evaluator |
| `sbta-aras` | Alive kernel: attention, belief store, drives, memory, intentions, self-model, reflection, self-edit proposals |
| `sbta-sim` | Replay/simulation engine, paper broker, virtual clock, scenario runner, ablation harness |
| `sbta-api` | REST commands + SSE event stream, auth token, static web serving, approval queue |
| `sbta-adapters` | Exchange market data, exchange testnet execution, RSS/news feeds, calendar, clock; each adapter sanitizes external text and normalizes data |
| `web` | Frontend (Section 8) |

---

## 3. Event model and storage

### 3.1 Envelope

Every meaningful change is an event:

```json
{
  "event_id": "evt_01J...",
  "ts": "2026-12-23T12:00:00.000+04:00",
  "type": "market.bar.closed",
  "source": "adapter.binance_ws",
  "subject": "BTCUSDT",
  "correlation_id": "run_...",
  "causation_id": "evt_...",
  "schema_version": 1,
  "payload": {},
  "meta": { "stale": false, "quality": "ok" }
}
```

- Topics are namespaced (`market.*`, `news.*`, `shariah.*`, `aras.*`, `strategy.*`, `portfolio.*`, `risk.*`, `order.*`, `ledger.*`, `eval.*`, `flow.*`, `system.*`).
- All events carry causality links; causal chains explain any order back to its inputs.
- Event types are versioned with explicit schema migrations.
- Secrets are stripped by adapters and rejected by a redaction filter before persistence/logging.

### 3.2 Storage layout

Under runtime data dir `./data/` (gitignored):

| Store | Content |
|---|---|
| `state.sqlite` (WAL) | workflows + versions, runs/traces, beliefs, memory, intentions, journal, self-edits, approvals, asset/screening registry, news metadata, settings |
| `ledger.sqlite` (WAL) | accounts, journal entries (double-entry), order state machine, fills, positions, reconciliations — append-only |
| `events.jsonl.*` + index | durable append-only event log for replay/audit (rotation by day/size) |
| `market/` | historical bars/trades snapshots (Parquet/JSONL) with causal metadata |
| `snapshots/` | periodic state snapshots for fast boot and rollback |

- Single-host SQLite WAL is intentional: simple, fast, atomic, easy backup; abstractions keep SQL portable.
- Write path is transactional: state change + outbox event in one transaction; bus dispatch retries idempotently.
- Order side effects use client-generated idempotency keys and an exchange reconciliation step after crash/boot.
- Backups are taken before schema migrations and workflow promotions.

---

## 4. Aras Flow — the n8n-like runtime

### 4.1 Workflow model

A workflow is a versioned graph stored in `state.sqlite`; seeds live in `config/workflows/*.yaml`.

```yaml
id: wf.trading.paper
version: 7
status: active            # draft | shadow | active | archived
triggers:
  - { kind: event, topic: "market.bar.closed" }
  - { kind: cron, every: "60s" }
nodes:
  - id: screen
    type: universe.screened_coins
    config: { registry: screened_coins, refresh: snapshot }
  - id: features
    type: market.features
    config: { horizons: ["15m", "1h", "4h", "1d"] }
  - id: news
    type: news.impact_features
    config: { window: "24h", decay: true }
  - id: rank
    type: strategy.rank
    config: { models: ["momentum", "mean_reversion", "news_shock"] }
  - id: allocate
    type: portfolio.allocate
    config: { cost_floor_bps: 25, max_turnover: 0.35 }
  - id: gate
    type: risk.safety_gate
    config: {}
  - id: execute
    type: exec.paper_broker
    config: {}
edges:
  - [screen.out, features.universe]
  - [screen.out, news.universe]
  - [features.out, rank.features]
  - [news.out, rank.news]
  - [rank.out, allocate.candidates]
  - [allocate.out, gate.order_intents]
  - [gate.allowed, execute.order_intents]
  - [execute.out, eval.attribute.orders]
```

### 4.2 Node contract

Every node type is compiled Rust implementing:

- Input/output ports with named, typed schemas.
- Config schema validation; defaults; bounds.
- `effect_class`: `pure` | `read` (external read) | `sim` | `internal_write` | `live_order` (locked) | `external_side_effect` (never auto).
- Determinism declaration; stochastic nodes take an explicit seeded RNG.
- Timeout, bounded retry with backoff, idempotency key function, error taxonomy.
- Trace capture: inputs digest, outputs digest, metrics, timing, node version, config diff.

Graphs can branch/fan-out/merge; cycles are forbidden at the graph level (looping is explicit via scheduled triggers or intentions). Node types cannot read global mutable state directly; all inputs flow through ports and stores are accessed via node APIs with trace.

### 4.3 Execution semantics

- Triggers: event subscription, cron, webhook, manual, Aras intention, self-edit experiment.
- Each trigger creates a **Run** with bounded budget (items, time, API calls) and a trace id; every node execution is recorded.
- At-least-once event delivery with idempotent handlers; order submission is exactly-once via idempotency key + reconciliation.
- Live reconfiguration is hot-reloadable: active runs finish on their pinned version; new triggers use new version.
- Dead-letter queue for poison events; error edge optional; failures never silently disappear.
- Simulation/replay runs the same workflow definitions against recorded inputs with virtual clock/paper broker; pure nodes must reproduce identical outputs (tested).

### 4.4 Versioning, testing, promotion

- Editing creates a **draft version**; validation checks schema, cycle freedom, required safety gates, and forbidden side-effect combinations.
- Any graph containing `live_order` is rejected while live mode is locked and must pass constitution checks.
- Test tools: unit fixture run; node-level simulate; full replay; shadow run against current inputs.
- Promotion rules depend on changed node risk class:
  - pure/read changes: Aras Level 1 may promote within its envelope after pre-registered shadow criteria.
  - strategy/portfolio routing changes: Level 2 gate (shadow vs incumbent, rollback armed).
  - risk gates, Shariah rules, execution mode, new external side effects: Level 3 — Operator approval only.
- Every version is immutable once active; rollback is one command and is itself event-logged.

### 4.5 Node catalog (initial compiled set)

| Class | Nodes |
|---|---|
| Sources | `source.exchange_market`, `source.news_rss`, `source.exchange_announcements`, `source.economic_calendar`, `source.clock`, `source.account_events` |
| Universe | `universe.asset_registry`, `universe.screened_coins`, `universe.liquidity_filter` |
| Market | `market.quality_check`, `market.features`, `market.regime_beliefs`, `market.cost_model` |
| News | `news.dedupe`, `news.entity_link`, `news.classify_structured`, `news.impact_features`, `news.source_reliability_update` |
| Aras bridge | `aras.ingest_event`, `aras.update_beliefs`, `aras.appraise`, `aras.attend`, `aras.intend`, `aras.reflect`, `aras.request_self_edit` |
| Strategy | `strategy.score`, `strategy.rank`, `strategy.ensemble`, `strategy.allocate` |
| Portfolio | `portfolio.constraints`, `portfolio.allocate`, `portfolio.turnover_optimize` |
| Risk & safety | `risk.safety_gate` (immutable safety laws + live cap compliance, non-bypassable before every order; re-checked in execution adapter) |
| Execution | `exec.order_plan`, `exec.paper_broker`, `exec.binance_testnet`, `exec.reconcile`, `exec.protect` |
| Accounting | `ledger.post_fill`, `ledger.post_fee`, `ledger.position_update` |
| Evaluation | `eval.attribute`, `eval.baselines`, `eval.calibration`, `eval.gate_report` |
| Memory | `memory.record_episode`, `memory.consolidate` |
| Simulation | `sim.replay`, `sim.scenario`, `sim.ablation` |

---

## 5. Trading flows (what connects to what)

### 5.1 Screened Coins registry — `wf.universe.screened`

- **Decision (Operator, 2026-12-30):** the app uses a predefined **Screened Coins** registry instead of running continuous Shariah screening.
- **Eligibility rule:** a coin is added to the registry when it appears in **at least 3 of the 4 screening sources** (3/4 or 4/4 coverage). **Decided by Operator (2026-12-30):** if any covering source marks the asset `RED` / `NON_COMPLIANT`, it is excluded from tradability even when it appears in ≥3 of 4 sources (shown as excluded with reason). AMBER verdicts are displayed with provenance and follow an explicit versioned policy (proposed default: no new entries; deterministic unwind if configured; confirm).
- **Snapshot, not runtime screen:** registry updates are explicit, versioned snapshots with per-source verdicts, source timestamps, and provenance. No live re-screening cycle inside the trading loop.
- **Output:** `screened.registry` snapshot consumed by every strategy/order path; the app displays the Screened Coins list; RED/covered-but-excluded assets show reason; every allocation decision includes the registry snapshot id.
- **Intelligence core role:** it chooses/ranks among the Screened Coins by its own evaluation — no hardcoded coin list or implicit favorites in core logic. Liquidity/cost filters are explicit and visible.
- **Visibility:** every asset row shows membership votes, per-source verdicts, registry version, and excluded reasons.

### 5.2 Market data and features flow — `wf.market`

- Public exchange market data adapter → normalized events (`bar`, `trade_stats`, `book_top`) → quality checks (gap, stale, outlier, clock skew) → feature store.
- Features are defined in a registry with version + causal windows; **lookahead tests** replay every feature on shifted data to prove no future leakage.
- Per-symbol readiness is a vector (`features ok`, `data fresh`, `liquidity ok`); a symbol lacking data is skipped with a reason — it does not freeze the whole allocator.
- Symbols: all Screened Coins in the active registry snapshot (explicit liquidity/cost filter may exclude with reason); dashboard shows excluded symbols and why.

### 5.3 News flow — `wf.news` (first-class, deterministic, no LLM)

**Purpose:** news must change beliefs/features and be measurable; not a decorative brake.

- **Sources (Phase 3):** exchange announcements, public RSS feeds, economic calendar, listing/delisting feeds; optional paid structured feed later (Operator decision). Each item stores source, timestamp, canonical URL/hash, raw text snapshot (sanitized), fetch time.
- **Dedupe & entity linking:** canonical hash + title similarity; entity resolver maps aliases → asset IDs/sectors using the asset registry + editable alias table (maintained in semantic memory with provenance). Unmatched items are kept, not dropped.
- **Structured classification (honest limit — not free-form reading):** deterministic rules/lexicons/pattern parsers extract category (listing, delisting, hack/exploit, regulation, unlock, partnership, macro, etc.), severity, direction, affected entities, numbers/dates. No generative model; no hidden LLM. Every extracted field has provenance. Wording/categories no rule matches stay visible as `unknown/unmatched`; the system does not guess meaning from them.
- **Impact features per asset:** polarity, severity, novelty (distance from recent similar items), freshness decay, source reliability, category-specific expected-volatility flag. Published as `news.features` events for 24h/4h/1h windows per asset.
- **Use in decisions:** `strategy.rank`/`portfolio.allocate` consume news features as explicit inputs; `risk.safety_gate` may include a deterministic news risk brake only if configured and it is shown in the trace (not a hidden gate). Every decision trace lists the news item IDs and feature values that influenced it.
- **Closed-loop learning:** evaluator measures abnormal returns/drawdown after signals by source/category/severity; updates source/topic reliability online within bounds; Auto-downweights sources/categories that add no edge. News can legitimately end up with zero weight — the dashboard shows that evidence instead of pretending.

### 5.4 Strategy and portfolio flow — `wf.trading` (paper twin always on)

- **Inputs:** eligible universe + Shariah registry, feature snapshot, news features, current ledger/positions, cost model (fees, spread, slippage estimate from fills), **live risk state** (cap engine outputs, §12.3), Aras beliefs/regime state.
- **Candidate generation:** multiple strategy modules scored separately (e.g., momentum, mean reversion, news-shock, regime-adaptive ensemble). Each returns expected net edge with uncertainty; Aras online weights combine them (in paper/within envelope).
- **Cost-aware allocation:** score = expected gross edge − fees − spread − slippage estimate − turnover penalty. **Trades happen only when expected net edge clears live estimated cost plus uncertainty/dust margin**; costs are calibrated from paper/testnet fills, not a fixed edge constant. Cash is a valid position.
- **Portfolio construction:** risk-budgeted sizing under **live-calibrated caps (§12.3, recomputed every tick)**; correlation/exposure and liquidity limits; no fixed 20-symbol subset. All blocks/omissions produce visible reasons.
- **Paper twin:** every cycle computes a full paper portfolio and simulated orders regardless of live/testnet gates. This guarantees uninterrupted evaluation/learning and honest baseline tracking (equal-weight GREEN, cash, buy-and-hold momentum top-k, etc.).
- **Cadence:** event-triggered re-evaluation (news shock, stop, regime change) plus scheduled heartbeat; cadence and turnover limits are explicit graph config and visible.

### 5.5 Risk & safety flow — `wf.risk` + `risk.safety_gate`

- Hard deterministic gate on every order intent (and again inside execution adapter):
  - immutable safety laws: Screened Coins membership + RED/NON_COMPLIANT exclusion; spot-only; no leverage/short; mode lock; kill switch; idempotency/duplicate check;
  - **live cap compliance** from the continuous cap engine (§12.3): current reserve target, deployment cap, per-coin cap, trade/order cap, price sanity vs last/mid (anti-fat-finger), data freshness, exchange order-rate limits.
- Each check yields `{code, passed, value, threshold, cap_ts, formula_version}`; trace shows all. The `threshold` for a risk cap is its **current live value**, not a static constant.
- Immutable safety laws and the risk-engine formula/code are constitution items (Operator L3). Cap values themselves are computed live every tick and are never hand-set, tiered, ratcheted or suspended for a timer/manual reset. Calibration coefficients adapt online within pre-registered bounds.
- Failures fail closed for that new risk only; a stale/bad symbol is skipped with a reason and does not freeze other symbols. Protective existing-position handling is explicit and tested.

### 5.6 Execution and ledger flow — `wf.execution`

- `order.intent` → plan (symbol, side, qty, limit/market policy, protective exit) → safety & live-cap gate → adapter submit with idempotency key → ack → fill events → position/ledger update → protective order management → reconciliation loop (orders vs exchange vs local) → episode memory event.
- Adapters: `PaperBroker` (default), `BinanceTestnet` (enabled only after Phase 5 checks), `LiveBroker` compiled but locked by constitution/mode flag (cannot be enabled by Aras or workflow edits).
- Ledger: double-entry postings for every fill/fee/transfer; exact integer minor units; realized/unrealized P&L derived; no float accounting.
- Recovery: on boot, reconcile open orders/fills before new actions; outbox ensures no lost new order after crash; duplicate submits impossible via idempotency keys.

### 5.7 Evaluation and feedback flow — `wf.eval`

- Every decision/episode carries: trace id, workflow versions, feature snapshot id, news ids, strategy scores, risk gate results, fill details, costs.
- Metrics: fee-adjusted return, realized/unrealized P&L, drawdown, hit rate, turnover, slippage vs model, calibration of predicted probabilities/returns, skill vs baselines per regime/sleeve/strategy, news contribution, screening-cost impact.
- Emits `eval.outcome` events consumed by Aras belief/world-model updates and strategy weights.
- Reports are always available in UI/API; no claim of edge without out-of-sample/replay/paper evidence versus baselines.

---

## 6. Aras AI — Alive Kernel

**What Aras is based on (plain):** Aras is **not an LLM** and **not V1's JEPA stack**; it uses no pretrained weights, no text model, and no offline training. **"Not LLM/JEPA" rejects pretrained/frozen weights and offline training, not learning itself — it is not a rule-based static formula system.** It is a persistent online adaptive control system: probabilistic beliefs with uncertainty (online Bayesian / Kalman / recursive-least-squares style filters), attention/salience, drives, intentions, episodic/semantic/procedural memory, and closed-loop learning from measured outcomes. The decision weights are live, persisted numeric state formed from experience by the update rules in §6.5; only safety laws, gates, news parsing, feature definitions and the update equations/bounds are fixed rules. The exact online learners are chosen in Phase 2 against baselines (Section 6.5). **Reading news is a separate deterministic pipeline, not language-model comprehension** (Section 5.3): alias/entity linking + rules/lexicons/pattern parsers extract structured events and numbers; text that no rule matches is kept and marked unknown. It does not "understand" arbitrary free-form writing, and it never invents a meaning; if free-form semantic reading is ever wanted, it must be a separately approved tool outside the money path.

### 6.1 What "alive state" means here (behavioral definition)

Aras is a persistent, self-maintaining control agent in the trading domain. It is "alive" in the engineering sense if it continuously satisfies all of:

1. **Continuity:** survives restarts with identity, beliefs, memory, and unfinished intentions intact.
2. **Endogenous activity:** acts between external triggers when its own drives/attention call for something (e.g., rescreen, investigate anomaly, collect missing data).
3. **Homeostasis:** monitors drives and works to restore deficits within safety laws and current live caps.
4. **Selective attention:** chooses what to inspect/process from a firehose with limited capacity based on surprise, risk, novelty, goal relevance.
5. **Beliefs with uncertainty:** maintains explicit probabilistic beliefs about world/self updated from evidence, not only raw formulas.
6. **Memory that changes behavior:** records episodes, consolidates lessons, recalls them in later similar situations and measurably changes decisions.
7. **Self-model:** tracks its own accuracy, latency, active workflows, recent edits and outcomes; abstains/gathers information when untrustworthy.
8. **Bounded self-modification:** changes its own parameters/workflow/strategy selection within an autonomy envelope, with experiment logs and automatic rollback.
9. **Closed-loop action:** dispatches actions through Flow, observes outcomes, reflects, updates — continuously and autonomously (within hard guardrails).

It is **not** claimed to be conscious, generally intelligent, or unbounded. Removing any of these mechanisms in ablation should visibly remove that capability and change behavior in scripted scenarios (Section 6.6).

### 6.2 The alive loop

```
            +----------------------------------------------+
            |  Events (market, news, orders, system, clock)|
            +----------------------+-----------------------+
                                   v
  +--------------------+   +---------------------+   +----------------------+
  | Working memory /   |<--| Salience / Attention|<--| Beliefs + World Model|
  | current focus      |   | (limited capacity)  |   | (prediction errors)  |
  +---------+----------+   +----------+----------+   +----------+-----------+
            |                         |                         ^
            v                         v                         |
  +--------------------+   +---------------------+   +----------------------+
  | Drives/Appraisal   |-->| Intentions/Deliberate|-->| Flow dispatch/actions|
  | (deficits, urgency)|   | (simulate, choose)  |   | (graphs, internal)   |
  +---------+----------+   +----------+----------+   +----------+-----------+
            |                         ^                         |
            |                         |                         v
            |               +---------+----------+   +----------------------+
            +-------------->| Reflection / Memory|<-| Outcome observation  |
                            | consolidation       |   | (fills, evals, errors)|
                            +---------------------+   +----------------------+
                                       |
                                       v
                          self-model update, lessons, self-edit proposals
```

Each heartbeat tick (event-driven wakeups + periodic tick):
1. **Perceive:** ingest batched events; update working memory with timestamps/source/quality.
2. **Update beliefs/world model:** predict → compare to observation → prediction error → update beliefs, uncertainty, source reliability; persist.
3. **Appraise:** compute drive levels/deficits; score events for salience (surprise, magnitude, risk, novelty, relevance to active intentions, staleness penalty).
4. **Attend:** allocate limited focus slots (e.g., max 8) to active concerns; evict stale/low relevance; create/refresh focus items.
5. **Deliberate & intend:** evaluate active intentions; if idle/drive deficit, generate candidate intentions (e.g., "investigate unexplained move in X", "re-screen newly listed Y", "collect stale feature for Z", "test alternate strategy in paper"); simulate promising candidates via Flow in sim/paper; commit/update intention with rationale and budget.
6. **Act:** dispatch chosen internal task or Flow run; record trace and expected outcome.
7. **Observe/reflect:** when outcome arrives, compare with expectation; record episode; update self-model and calibration; trigger consolidation when idle/periodic.
8. **Journal:** append compact human-readable entry (state, focus, decision, reason, expected vs observed) to `journal` for UI and audit.

### 6.3 State components

**Identity & existence**
- Persistent `aras_id`, birth timestamp, boot count, continuous state snapshots (`state.sqlite` + snapshots).
- On boot: restore snapshot/WAL, reconcile orphaned runs/intentions, mark interrupted actions, emit `aras.booted`, continue (no amnesia reset).

**Attention / working memory**
- Fixed-size focus set with item type, subject, salience components, TTL, linked beliefs/intentions.
- Salience = weighted combination of prediction error/surprise, risk/impact magnitude, novelty, intention relevance, source reliability, freshness; weights are online-adjustable within bounds (Level 1).
- Attention scheduler can trigger data-gathering actions when salience suggests missing info (endogenous activity).

**Beliefs & world model**
- Typed belief records: subject, proposition/value distribution, confidence/uncertainty, evidence event IDs, timestamp, half-life, source.
- Domains: market regime, per-asset expected return/risk/liquidity, news truth/impact/source reliability, portfolio state/risk, execution quality, self-capabilities.
- Online updates only (no training run): bounded Bayesian/Kalman-style updates and online regression/ensemble predictors for forecasts (return/vol/drawdown/slippage/news impact); calibration tracked. Specific model families are chosen during Phase 2 against baselines; all stateful and inspectable.
- Prediction errors are first-class signals: logged, fed to belief updates and attention, and audited for calibration.

**Drives / homeostasis / appraisal**
- Fixed drive set (targets and bounds configured, not editable by Aras):
  - **Compliance & integrity** — should stay at zero violations.
  - **Capital preservation** — drawdown/vol vs live risk state.
  - **Growth** — risk-adjusted net performance vs baselines.
  - **Liquidity** — cash/reserve adequacy and turnover health.
  - **Understanding** — prediction error / uncertainty / missing coverage.
  - **Exploration** — bounded testing of under-covered assets/strategies in paper only.
  - **Coherence** — state consistency, data health, no stale/unexplained states.
- Appraisal produces scalar control signals (e.g., urgency, confidence, alertness, exploration budget) that modulate attention and intention priorities. They are control values, not anthropomorphic claims.

**Intentions / planner**
- Intention: id, origin (drive/event/reflection), goal statement, plan template, budget (time/API/paper risk), priority, status, evidence, expected outcome, expiry.
- Sources: threat/opportunity events, drive deficits, idle curiosity within budget, scheduled review.
- Deliberation: candidate plans from procedural memory/workflow templates; simulate in `sbta-sim`; choose by expected utility under risk and confidence; check safety laws and current live caps; dispatch through Flow (e.g., trigger `wf.universe.screened` for registry refresh) or an internal task node.
- Progress monitored; stale/failed intentions closed with reason and journal entry.

**Memory systems**
- **Working:** current focus/context (volatile, persisted snapshot).
- **Episodic:** append-only episodes (events, decisions, outcomes, journal); searchable by time/subject/tags/causal links.
- **Semantic:** learned associations/facts (asset profiles, source reliability, regime patterns, lessons) with confidence and evidence links; editable alias map for news entity linking.
- **Procedural:** workflows/strategies/policies with success statistics, applicability conditions, versions, and lineage.
- **Consolidation:** idle-time reflection compresses episodes into candidate semantic lessons/procedural adjustments (with evidence IDs); contradictions flagged; decay/forget weak unverified items; no fabricated memories.

**Self-model / metacognition**
- Tracks own capabilities, active workflow versions, per-skill accuracy/calibration, latency/errors, recent self-edits and outcomes, resource state.
- Uses self-knowledge to abstain, gather info, adjust exploration, or propose self-edits; detects "stuck" states (e.g., zero paper activity, gate saturation, news unused, calibration drift) and raises them.

### 6.4 Self-adjustment — three-level autonomy envelope

| Level | Scope | Who applies | Mechanism |
|---|---|---|---|
| **L1 — online adaptation** | beliefs, uncertainties, attention weights, source reliability, strategy confidence weights, thresholds within pre-declared bounds, schedule jitter within bounds | Aras automatically | continuous online updates, logged; bounded to prevent instability; no approval |
| **L2 — self-modification** | workflow graph/version edits among approved node types and mutable bindings (activate/deactivate strategy, change allocation/ranking config within bounds, reroute data, adjust rescreen cadence, add approved analysis node) | Aras proposes; shadow gate promotes or rejects | versioned draft → pre-registered hypothesis/metric/pass bar in journal → replay/shadow vs incumbent → promote only if criteria met (or within locked paper-only envelope); auto-rollback on breach; every step event-logged |
| **L3 — constitution/system** | Safety laws, Shariah rules/registry/method, live mode, secrets, risk-engine formula/code, new node code, external side effects, schema/deployment, new external data contracts | Operator only (UI approval queue / explicit request) | draft diff shown for approval; no auto-apply; audit trail |

- **Risk-cap values are not L3 settings: they are live outputs of the risk engine every tick (§12.3).** Only the engine formula/code and its tested parameter bounds sit at L3; coefficients may calibrate online within those bounds. There are no manually locked caps or fixed tier tables.
- Aras **cannot** write Rust code, deploy binaries, edit constitution/safety tables or risk-engine code, touch secrets, or place live orders.
- **Self-change experiment protocol:** observation → hypothesis → pre-registered metric + pass bar + expiry (written before test) → draft workflow version → deterministic replay + shadow paper run → gate decision → promote/monitor/revert. Failed experiments are recorded as negative lessons (no cherry-picking; bars never loosen on retry).
- Every self-change has a diff, evidence report, current status, and rollback button in the UI.

### 6.5 Online adaptation and live weight formation (no training)

- **Fixed vs learned:** safety laws/constitution, feature definitions, news parsers, the update equations and their bounds are fixed and inspectable. The **decision weights are not fixed**: they are live numeric state formed and updated from experience, persisted, versioned and reversible. A rule-based system has fixed decision parameters; Aras does not.
- No offline training pipeline, no datasets for fitting, no gradient pre-training, no pretrained weights, no model downloads. Priors live in code/config and only seed the weights.
- Adaptation is continuous, stateful, and bounded:
  - beliefs: online Bayesian/Kalman-style updates with uncertainty and decay;
  - predictors: bounded online learners (e.g., recursive least squares / online logistic/Kalman filters, small bounded online ensembles) updated per matured observation; calibrated and compared to baselines;
  - association/memory weights: co-activation + outcome-driven strengthening/decay, similarity-kernel weights over stored cases;
  - strategy/source weights: online bandit/performance weighting with exploration budget and floor/cap;
  - risk-cap calibration coefficients: online update within pre-registered tested bounds, versioned/audited; cap outputs themselves are recomputed every tick, never locked (§12.3);
  - attention/self-model: slow online calibration of salience/confidence weights.

#### 6.5.1 Live weights — the learnable state

Every learnable quantity is an explicit parameter record: `{id, kind, value, prior, bounds, update_law, learning_rate/forgetting, decay_half_life, evidence_event_ids, updated_at, version, formula_version}`. No opaque model blobs; a weight is always readable, traceable to the observations that moved it, and restorable from a snapshot.

| Weight family | What is stored | Update from experience (illustrative form) |
|---|---|---|
| Predictive weights `w` (per target: expected net return over horizon, volatility, slippage, news impact, regime probability) | coefficient vector `w` + uncertainty `P` (or posterior) over feature vector `φ` | predict `ŷ = wᵀφ`; at outcome maturity observe realized fee-adjusted `y`; error `e = y − ŷ`; RLS/Kalman: `K = Pφ/(λ + φᵀPφ)`, `w ← clamp(w + K e)`, `P ← (P − K φᵀ P)/λ`; Bayesian/logistic variants update posterior/log-odds instead. `λ ≤ 1` is forgetting; `clamp` enforces bounds/trust region |
| Beliefs (regime, asset, source truth, self-capability) | probability distribution (mean+variance or log-odds) per subject/proposition | Bayes log-odds update with source likelihood ratio, then time decay toward prior; contradictions flagged; evidence IDs stored |
| Source/strategy weights | bounded weights or Beta/bandit posteriors | update only on matured, fee-adjusted outcomes; exploration floor/cap; no update from unrealized marks; no lockout timers |
| Associative memory weights `a_ij` and case weights | strength over entity/feature/outcome edges; stored context→outcome cases with usefulness weights | `a_ij ← clamp((1−γ)a_ij + η·r·x_i·x_j)` using outcome/error signal `r` and co-active features; prune weak edges; case usefulness updated by prediction accuracy; recall kernel weights from similarity × usefulness |
| Attention, salience, confidence | scalar weights/calibration maps | slow bounded updates from prediction error and outcome usefulness; self-model calibration (per-skill accuracy/ECE) adjusts confidence/abstention thresholds |

The model family for each predictive target is selected in Phase 2 against baselines on replay (simple > complex); the table above fixes the state schema and update envelope, not the final coefficients.

#### 6.5.2 Memory formation — episodic → semantic → procedural

- **Episodic:** every intention/decision writes an episode with context snapshot ID, features, expectation + uncertainty, action/abstention, reason, evidence IDs; the realized outcome and costs are attached at maturity.
- **Semantic:** a periodic/idle consolidation pass groups similar episodes, proposes associations/lessons with evidence IDs and confidence, reinforces or weakens memory weights, flags contradictions, and decays stale unverified items. It never fabricates a memory; an item without evidence IDs is rejected.
- **Procedural:** strategy/workflow/policy records keep success statistics and applicability conditions; L1 only tunes bounded weights; any workflow/policy change is L2 with pre-registration + shadow gate (§6.4).
- **Recall changes behavior:** retrieval from memory contributes an explicit prior/correction to current predictions and is listed in the decision trace; the §6.6 memory-ablation test must show a measurable decision change. The event log is audit history, not memory by itself.

#### 6.5.3 Learning loop — forward through experience

- Every action/abstention records its expected outcome and horizon before dispatch. The update fires only when the outcome matures (declared horizon, fee-adjusted, no look-ahead, no learning from mid-horizon marks). Prediction error is the teaching signal.
- Prediction error feeds: predictor/belief updates, attention/salience (surprise), episode importance and consolidation priority.
- All updates are bounded, rate-limited, decayed, logged with before/after values + evidence IDs + formula version; deterministic replay from the event log + snapshot reproduces identical weights; rollback restores a prior snapshot.
- Constitution: safety laws are never learnable; L1 automatic bounded, L2 pre-registered shadow-gated, L3 formula/bounds change is Operator-only.

#### 6.5.4 Verification gates for live weight formation

Before a learner can be claimed as learning in Phase 2:

- **Direction/attribution:** a controlled outcome sequence moves the target weights in the expected direction and only the intended parameters; replay is deterministic to the digit.
- **Frozen-weight twin (negative control):** the same replay with weight updates disabled produces measurably worse calibration/decisions on scripted scenarios; otherwise the learning is decorative.
- **Prior/reset twin + snapshot restore:** resetting to priors changes decisions; restoring a snapshot restores the exact weights.
- **Bounds/decay:** adversarial outcomes never push a weight past declared bounds; stale weights decay toward prior.
- **Maturity/no-lookahead:** no weight updates before the outcome horizon; a future outcome cannot affect an earlier prediction.
- **Memory causality:** §6.6 tests 4–5 pass; consolidation items carry evidence IDs; ablation of memory changes decisions.
- **Calibration:** Brier/ECE/realized cost calibration meet pre-registered bars against frozen-weight and simple baselines.
- The exact learners are deliberately not frozen in this document: Phase 2 selects the simplest mechanism per target that beats baselines and passes calibration in replay (simple > complex).

### 6.6 Aliveness verification (must be tested, not asserted)

Test harness runs scripted scenarios in `sbta-sim` and paper twin:
1. **Continuity:** kill/restart daemon mid-run; identity, beliefs, memory, open intentions restored; no duplicate orders; journal continuous.
2. **Endogenous initiative:** with no external command, a stale feature or drive deficit produces a logged intention and action (e.g., rescreen missing asset) within bounds.
3. **Attention selectivity:** flooding low-relevance news vs high-impact risk events yields different focus sets and processing actions; limited focus set respected.
4. **Belief updating & calibration:** news shock changes asset/regime beliefs with uncertainty; future observations update beliefs; calibration report available.
5. **Memory effect:** identical setup with vs without episodic/semantic memory produces measurably different later decision (ablation must show memory is causal, not decorative).
6. **Self-model/abstention:** when predictor calibration is poor or data stale, Aras raises uncertainty/abstains and gathers data instead of trading (paper).
7. **Self-modification:** seeded scenario where a strategy underperforms in paper; Aras proposes deactivation/parameter change, pre-registers, replay/shadow verifies, promotes/rejects with full trace; auto-rollback works when a live-monitored edit degrades.
8. **Constitution:** attempts to modify safety laws/Shariah/live flags or the risk-engine formula/code via self-edit are rejected and audited; cap values update live on every tick with no locked state.
9. **News/screening use:** decision trace for every order includes universe screening snapshot and news features/ids; removing news or screening changes decisions in scenarios where they have weight (and if zero weight, report shows the measured evidence).

We report pass/fail honestly; failing scenarios block the next phase.

---

## 7. Autonomy, modes, and human control

- **Modes:** `sim` (replay/virtual), `paper` (live data, simulated fills), `testnet` (exchange testnet, guarded), `live` (LOCKED; not selectable by Aras or workflow edit).
- Global mode indicator in UI and every trace; mode is a constitution setting.
- **Kill switch:** stops new order intents and autonomous actions immediately; keeps recording/paper evaluation; explicit resume.
- **Pause autonomy:** stops Aras intention dispatch while data/paper twin continue (for inspection/debug).
- **Approval queue:** L3 changes, safety-law/Shariah/risk-engine formula edits, enabling testnet/live, new data source contracts. Shows diff, evidence, and expiry. Live cap values are not approvals — they recompute every tick (§12.3).
- **Audit log:** all commands, approvals, self-edit experiments, mode changes, workflow promotions.

---

## 8. Frontend

**Stack (proposed):** TypeScript + React + Vite; React Flow (or equivalent) for the node canvas; REST + SSE from Rust daemon; local token auth; static assets served on `127.0.0.1` (proposed port `8796`); light/dark; responsive down to 360px and tested at 768/1440 desktop.

**Screens**

1. **Command Center (Aras alive state)**
   - Heartbeat/uptime/mode; current attention focus; drive levels/deficits; confidence/uncertainty; active intentions with progress; recent beliefs changes; prediction error/calibration; self-model health; live journal stream; pause-autonomy/kill-switch.
2. **Flow Studio (n8n-like)**
   - Canvas of active workflow(s) with nodes/edges, status badges, animated live events during runs; palette of approved nodes; config inspector; node test/simulate; run history; version diff, promote, rollback; approval banners for L3 edits.
   - Readable node labels and plain-language summaries; raw JSON in a details pane only.
3. **Trading**
   - Universe table with Screened Coins membership votes/per-source verdicts/reasons (active registry snapshot; filters visible), readiness, liquidity, news features (including explicit `unknown/unmatched`); candidate rankings; **live cap panel** showing current reserve/deploy/per-coin/trade caps, input values, formula version, last update age and short history (no locked-tier badge); paper vs live portfolio; positions; orders/fills; P&L vs baselines; per-decision "why" panel (trace).
4. **News**
   - Incoming items with source/time/url, entity links, structured classification + provenance, per-asset impact features, source reliability, and realized attribution ("items that influenced decisions" + outcome).
5. **Runs & Replay**
   - Runs list with status/duration/trigger; node-by-node timeline with inputs/outputs digests, errors, gate results; replay/compare versions; export trace JSON.
6. **Guardrails & Approvals**
   - Safety-law viewer (Shariah method, mode lock), live-cap monitor (formula version, current outputs, input trace, update latency), autonomy envelope, approval queue with diffs, audit log. Cap values are live-computed and never hand-edited; only approved risk-engine formula/code/parameter-bound changes are versioned.
7. **System**
   - Adapter health/freshness, bus lag, DB/WAL status, storage, errors/dead letters, config summary. Never displays secrets.

**Design rules:** status and action first; no developer plumbing in user-facing labels; every number links to its trace/source; loading/empty/error states; keyboard navigation on canvas; no fake data ever shown as live.

---

## 9. Repository and deployment layout

```
./
├── Cargo.toml                 # workspace
├── crates/
│   ├── sbta-types/
│   ├── sbta-store/
│   ├── sbta-bus/
│   ├── sbta-flow/
│   ├── sbta-nodes/
│   ├── sbta-aras/
│   ├── sbta-sim/
│   ├── sbta-adapters/
│   └── sbta-api/
├── src/bin/sbtad.rs           # daemon entry
├── src/bin/sbta.rs            # CLI
├── config/
│   ├── safety.example.toml
│   └── workflows/*.yaml       # seed graphs (imported/versioned into DB)
├── web/                       # frontend (TS/React/Vite)
├── docs/                      # this file, ADRs, verification reports
├── data/                      # runtime DB/files (gitignored)
└── tests/                     # integration, scenario, replay tests
```

- Runtime state at `./data/`; logs via journald; no secrets in repo; local secret files under `<local-env-dir>/` only read at adapter boundary.
- Installed as a user systemd unit only when Phase 1 is ready for testing (name `sbta-v2.service`, loopback port `8796`); V1 units remain removed.
- Attribution on edits and commits per machine rules.

---

## 10. Delivery plan and acceptance gates

| Phase | Scope | Done when (verified, not claimed) |
|---|---|---|
| **0** | Architecture approval; repo scaffold only | Operator approves this spec (or edits); repo initialized with docs and no code |
| **1** | Foundation: types, store, event log, bus, Flow runtime, node contract, CLI/sim runner, minimal trace output | Unit/integration tests green: workflow runs, records every step, deterministic replay reproduces outputs, crash recovery restores state, idempotency tests pass |
| **2** | Aras Alive Kernel v0: identity, persistent state, beliefs, drives, attention, intentions, memory, self-model, journal; scenario harness | Section 6.6 tests 1–6 pass; ablation shows memory/attention/self-model causal effects; state survives restart |
| **3** | Paper trading vertical slice: market data, Screened Coins registry (≥3/4 source coverage), deterministic news pipeline, features, cost-aware strategy, portfolio, risk gate, paper broker, double-entry ledger, evaluation vs baselines; Flow Studio read-only + trace UI | End-to-end paper cycles run on live public data; all Screened Coins considered; every decision trace includes registry snapshot + per-source provenance + news ids/features; fee-adjusted P&L vs baselines reported; no hidden blocking; deterministic replay matches |
| **4** | Adaptive/self-modifying layer: L1 online adaptation, L2 self-edit proposals with pre-registration + replay/shadow gate + rollback; reflection/consolidation; tests 7–9 | Seeded paper scenario: Aras autonomously proposes a workflow/strategy change, verifies in shadow, promotes/rejects, and reverts degradation; audit log complete; no constitutional bypass |
| **5** | Testnet execution adapter, reconciliation, protective orders, crash/outage recovery; live remains locked | Testnet round-trip + restart reconciliation test passes; safety-law + live-cap re-check inside adapter; live mode still impossible without explicit unlock |
| **6** | Frontend full build: Command Center, Flow Studio canvas, Trading, News, Replay, Guardrails, System; light/dark; 360/768/1440 screenshots | Real data only; all screens verified visually; no secret display; usability review with Operator |
| **7** | Soak + honest evaluation: paper/testnet run over time, calibration/edge report vs baselines; freeze report | Report shows results honestly; no live orders; go/no-go discussion with Operator |

No phase is skipped; each phase ends with a commit, verification output, and a short report. Bars/pass criteria are written before experiments and never loosened on retry.

---

## 11. Decisions requested from Operator before Phase 1

**Decided by Operator (2026-12-30):**
- The app starts from a predefined **Screened Coins** registry instead of continuous Shariah screening. A coin is included when it appears in all 4 or at least 3 of the 4 screening sources. **If any covering source marks a coin `RED` / `NON_COMPLIANT`, it is excluded from tradability even when it appears in ≥3 of 4 sources** (shown with reason). The app displays this list; the Intelligence core evaluates/ranks/picks from it by its own scoring, with no hardcoded coin list in core logic.
- **No locked caps and no tier lockdowns:** every risk cap (reserve cash, deployment, per-coin, trade size) is recomputed live every tick (at least once per second) from live account, market, liquidity and model state; caps tighten/loosen automatically in seconds, with no frozen tier state, manual reset or permanent ratchet (§12.3).
- **No time-based coin cooldown:** a past loss does not start a timer that bans a coin. Every coin is re-evaluated on fresh evidence each cycle; losses only adjust learned confidence/weights, and technical faults block only that specific fault until it clears (§12.2).
- **Intelligence basis:** Aras is not an LLM and not V1's JEPA; no pretrained weights or offline training. It uses online stateful prediction/beliefs, attention, memory, drives/intentions and closed-loop outcome learning. News is read by a deterministic structured parser (aliases/rules/lexicons → numeric features), not free-form language understanding; unmatched text stays marked unknown (§6, §5.3).

1. **Project location:** build the new app at `./` (proposed) while leaving old `<v1-ref>` untouched until a separate cleanup approval.
2. **Frontend stack:** React + TypeScript + Vite + React Flow served by Rust daemon (proposed) vs a pure-Rust/WASM or minimal JS frontend.
3. **Market/exchange scope:** Binance spot public data + Binance testnet only for now (proposed, same as V1 environment), USDT pairs; any other venue is a new adapter decision.
4. **News sources:** start with public exchange announcements + public RSS feeds + economic calendar; paid structured API later if needed. Confirm acceptable sources/budget.
5. **Live-cap formula:** confirm the proposed live risk-pressure engine in §12.3 (no fixed caps or tier tables). Its formula shape and input list are proposed; coefficients start as pre-registered priors, are calibrated in replay/paper, and may adapt online within tested bounds. Every cap value is a live per-tick output.
6. **Cleanup (separate, not done):** old `<v1-ref>` is ~36 GB (33 GB `target/`), `<archive>/SBTA-Predecessors` still has other archives; Alpha3 worktrees contain 3×90 MB MiniLM judge weights; Chrome has a 4.27 GB on-device model. Confirm later what, if anything, of these should be deleted.
7. **Screened Coins AMBER policy:** confirm whether a coin present in ≥3 of 4 sources with an `AMBER` verdict from a covering source is tradable with a visible warning or excluded. Proposed safe default: no new entries; deterministic unwind if configured. (RED/NON_COMPLIANT exclusion is already decided above.)

<!-- edit: opencode (DeepSeek V4.1 Flash 1214 Free), 2026-12-23 11:52 +04 — initial SBTA V2 architecture specification for approval -->
---

## 12. Intelligence core — data flow, live auto caps, and evaluation protocol

**Status:** design specification. The live-cap formula shape, coefficient priors and evaluation bars in this section are **proposals to be calibrated and verified in Phase 3 replay/paper tests**, not validated performance claims or fixed caps. Live remains locked; no implementation code yet.

### 12.1 One evaluation cycle — data flow

Every cycle is deterministic and traceable: inputs are versioned snapshot IDs, every gate records `{code, passed, value, threshold}`, and replay of the same event log produces the same decisions.

**Flow:** `Screened Coins snapshot → venue filter snapshot → account/ledger snapshot → market/news events → quality & causality gate → feature readiness → eligibility gate → scoring → selection → live risk state & auto caps (per-tick) → portfolio construction → safety & live-cap gate → execution → ledger & reconciliation → evaluation & online update → feedback (beliefs, weights, caps, journal)`.

1. **Screened Coins snapshot** — active `screened.registry` version: membership (present in all 4 or at least 3 of 4 screening sources), per-source verdicts/provenance, tradable flags. **Decided (Operator, 2026-12-30):** a coin is tradable only if it is a registry member and no covering source marks it `RED` / `NON_COMPLIANT` — RED/NON_COMPLIANT excludes even at 3/4 or 4/4 coverage. AMBER is shown with provenance and follows an explicit versioned policy (proposed default: no new entries, deterministic unwind if configured; confirm; see §11). Excluded assets remain visible with reasons.
2. **Venue filter snapshot** — per symbol from exchange `exchangeInfo`: status `TRADING`, spot/USDT, `minNotional`, `minQty`, `stepSize`, `tickSize`, fee schedule. Fetch before trading; stale or missing filters fail closed for that symbol.
3. **Account / ledger snapshot** — exact-unit `equity E`, free USDT, reserve bucket, positions and cost basis, realized/unrealized P&L, flow-adjusted high-water mark `HWM`, `day_start_equity`, net contributed capital `C = deposits − withdrawals`. Deposits/withdrawals never count as profit or loss; flow events adjust `HWM` and `day_start_equity` by the same amount.
4. **Market / news / account events** — closes bars, quotes, trade stats, news features, regime beliefs, account events, clock.
5. **Quality and causality gate** — staleness, gaps, clock skew, outlier/mark sanity, venue halt/delist, lookahead ban. A symbol with bad data is skipped with a reason; it does not freeze the other symbols.
6. **Feature readiness** — causal features and per-symbol readiness (`data fresh`, `features ok`, `liquidity ok`, `spread within cap`).
7. **Eligibility gate** — Screened Coins tradable + venue status + filters + readiness + expected ticket ≥ dust-safe `min_ticket`. **No time-based coin cooldown:** prior losses are evidence for confidence/weights, never a timer ban; a symbol with stale/bad data or a venue fault is skipped only while that exact fault exists and becomes eligible again as soon as live status clears. Exchange order-rate/idempotency checks apply per order, not as coin penalties.
8. **Scoring** — strategy ensemble produces a predictive distribution of net return per eligible coin; cost model and uncertainty produce a conservative score (12.2).
9. **Selection** — positive lower-confidence net edge above the live cost/uncertainty margin; deterministic ranking; live risk-budget and correlation/cluster limits (12.2).
10. **Live risk state and auto caps** — continuous engine recomputes reserve target, deployment cap, per-coin caps and trade caps every tick from live drawdown, daily/trailing P&L, volatility/regime, liquidity/spread, correlation, model uncertainty and profit cushion. No tiers, no ratchet, no manual reset (12.3).
11. **Portfolio construction** — risk-budgeted target weights under the current live caps; target notional per coin; delta vs current position; live turnover/dust/ticket/filter rounding; dust handling (12.3).
12. **Safety & live-cap gate** — immutable safety laws plus compliance with the current live cap values; non-bypassable, fail closed; every check traced (5.5, 12.3).
13. **Execution** — paper broker by default; testnet only after Phase 5 checks; live compiled but locked. Idempotency key per intent; filters re-checked inside adapter.
14. **Ledger and reconciliation** — double-entry fills/fees/positions; reconcile before new actions; exact integer minor units.
15. **Evaluation and online update** — outcome attribution, realized cost/slippage calibration, baseline comparison, bounded weight/calibration updates, cap/HWM updates, journal and alerts (12.4).

**Cadence:** the live cap engine recomputes on every market/account event and at least once per second; fast risk checks (daily loss, drawdown, stale data, protective exits) run on every event/tick. A full scoring/selection/rebalance cycle runs on bar close, scheduled heartbeat and explicit triggers (news shock, fill, risk threshold). Daily UTC rollover resets daily loss accounting input only (not a cap lock). The paper twin always runs, even when execution is blocked.

### 12.2 Coin selection — measurements and decision rules

No symbol names appear in selection logic. Every coin in the active Screened Coins snapshot is evaluated on the same features; missing data produces a visible skip, not an implicit favorite.

- **Approved strategies only:** each strategy module must pass its own pre-registered out-of-sample gate vs baselines and a matched null/shuffled control before it gets a non-zero weight. Strategy weights `w_j` are bounded (floor 0, cap tested/configured), updated online only from **matured** outcomes after costs; updates are logged and reversible.
- **Score per coin `i`:**
  - `mu_i = Σ_j w_j · mu_ij` (ensemble expected gross return over declared horizon),
  - `cost_i` = round-trip fees + spread + calibrated slippage + turnover penalty (all in bps; components stored in trace),
  - `sigma_i` = ensemble uncertainty/disagreement + calibration uncertainty,
  - `score_i = mu_i − cost_i − λ · sigma_i` (lower confidence bound; `λ` pre-registered before tests; live value may adapt only within tested bounds).
- **Decision:** eligible candidate needs `score_i > 0` and must clear **live estimated round-trip cost + uncertainty/dust margin** (cost-derived threshold, not a fixed edge constant). Rank by `score_i` descending, deterministic final tie-break by symbol; positions are limited by live correlation/cluster/risk-budget caps from §12.3 — there is no fixed tier-based max-position count; the number of positions emerges from risk budget, per-coin liquidity caps and the dust-safe minimum ticket. Every rejected coin records the failing reason (`screen_red`, `stale`, `below_min_ticket`, `score_negative`, `no_capacity`, etc.).
- **Target weights:** budget allocated across selected coins proportional to positive `score_i / sigma_i` (risk-budgeted, inverse-volatility style), then capped by **live** `per_coin_cap_i(t)`, cluster cap and `deploy_cap(t)` from §12.3; residual stays cash/reserve. No fixed pair subset, no fixed coin priority, no opaque override.
- **Cost-aware trades:** only submit when expected net edge exceeds round-trip cost plus uncertainty margin and deadband and `|delta_notional| ≥ min_ticket_i`; turnover cost and live turnover budget apply. Cost/slippage estimates update from actual fills and are part of every decision trace.
- **No coin cooldown — evidence-gated re-entry (decided by Operator, 2026-12-30):** there is no timer that blocks a coin after a loss (the old build's cooldown existed to save paid LLM/API calls; this build runs local compute, so that reason is gone). After any outcome the coin is scored again on the next live cycle exactly like every other coin. A loss updates predictor uncertainty, strategy/source weights and calibration through the normal online learning path — that can make the score lower or size smaller, but never starts a countdown. If a technical fault caused the failure (stale data, venue rejection, filter mismatch), only that specific condition blocks the symbol and clears the moment live status is healthy again.


**Minimum ticket and dust safety:** for coin `i`,
`min_ticket_i = ceil_to_step( max(minNotional_i, minQty_i × mark_price_i) × dust_safety_factor )`,
where `dust_safety_factor = 1 / (1 − adverse_buffer)`. Proposed `adverse_buffer = 20%` → `× 1.25`: a $5-minimum pair needs at least a $6.25 position so a 20% fall remains sellable above the exchange minimum. If a position later falls below the venue minimum, it is marked `dust_unexitable` (tracked in ledger, excluded from rebalancing, shown in UI); the system never assumes it can sell it. The app displays the live-computed minimum balance from active registry, venue filters and current cap allowance (§12.3).

### 12.3 Live auto-calibrated caps — no tiers, no locked caps, no manual reset

**Rule (Operator, 2026-12-30):** no cap is a fixed constant or a locked tier state. Every cap is recomputed continuously — on every market/account event and at least once per second — from the live state of the account, market, liquidity and models. Caps can shrink or grow within seconds; a stressed cap is never frozen until a timer, a manual reset or a next-day schedule.

**Immutable safety laws (separate from caps; never market-dependent):** spot-only, no leverage/short, Screened Coins membership with RED/NON_COMPLIANT exclusion, live mode locked until Operator explicitly unlocks, secret/audit laws. Venue filters (`minNotional`, `minQty`, `stepSize`, fee schedule) are live exchange facts. These are not risk caps; every numerical risk cap below is a live output.

**Live inputs (refreshed every tick):**
- account: `E` equity, free USDT, positions and cost basis, realized/unrealized P&L, flow-adjusted high-water mark `HWM`, `day_start_equity`, contributed capital `C`, current profit cushion `P = E − C`;
- market/liquidity: per-coin realized and forecast volatility, spread, depth, expected slippage, volume, correlations/cluster concentration, regime, news-shock features;
- model/self: prediction uncertainty, calibration error, data freshness, venue/asset status, recent realized slippage vs model.
- Deposits/withdrawals are not profit/loss; they adjust `HWM` and `day_start_equity` by the same amount.

**Continuous cap engine (proposal; coefficients calibrated and locked through Phase 3 tests):**
- Compute a non-negative **risk pressure** `p(t)` as a smooth weighted function of standardized live inputs: drawdown `DD = max(0, 1 − E/HWM)`, daily loss `max(0, (day_start_equity − E)/day_start_equity)`, volatility percentile, spread/depth stress, correlation/concentration, model uncertainty, staleness. There are no step thresholds and no tier table; `p` rises and falls continuously with the inputs.
- `reserve_target(t) = clamp(r_base + w_r·p(t) + w_vol·vol_stress(t) + w_profit·max(0, P)/max(C, one_unit), 0, 1)`; `deploy_cap(t) = 1 − reserve_target(t)`. `profit_cushion` is current live profit, **not a ratchet** — it can shrink when profit shrinks. `r_base` and weights are pre-registered priors evaluated in Phase 3; there is no fixed 10% floor or tier percentage.
- `per_coin_cap_i(t) = min(deploy_cap(t) · risk_share_i(t), liquidity_cap_i(t))`: `risk_share_i` comes from volatility/uncertainty/correlation risk budgeting; `liquidity_cap_i(t)` is the largest position the live book can exit within the slippage budget. Lower confidence or worse liquidity/volatility lowers the cap automatically; better conditions raise it.
- `trade_cap_i(t) = min(per_coin_cap_i(t)·E − current_position_i, deploy_cap(t)·E − total_exposure, liquidity_order_cap_i(t), market_impact_cap_i(t))`.
- There is no hard-coded max-position count by tier: the number of positions emerges from live risk budget, per-coin/liquidity caps, correlation/cluster limits and the dust-safe minimum ticket.
- **Response:** recompute on every event and at least on a 1-second heartbeat; tighten immediately on stress and ease as soon as live status recovers (short smoothing half-life of seconds to avoid single-tick flicker; no waiting period, no manual reset). A cap can approach 0 in extreme stress as a computed output and re-expand automatically as inputs normalize.
- **Calibration:** engine coefficients start as pre-registered priors, are evaluated in replay/paper, and may adapt online within tested bounds (versioned, logged, reversible). Changing the risk-engine formula/code is an approved change (L3); cap values themselves are never hand-set or locked.
- **Trace:** every cap record stores timestamp `t`, formula version, input values, cap output and binding constraint.

**Trade size and dust:** `target_notional_i(t) = min(risk_budget_notional_i(t), per_coin_cap_i(t)·E, trade_cap_i(t))`; buys stay within `deploy_cap(t)·E − existing_exposure`; quantity is floored to `stepSize`, checked against `minQty`/`minNotional`/price tick; sells use exact held quantity rounded down and never short; deadband and live turnover cost apply. Every blocked or adjusted trade records the binding constraint. `min_ticket_i = max(minNotional_i, minQty_i × mark_price_i) × 1.25` (20% adverse buffer; proposed). If a held position later falls below the venue minimum it is marked `dust_unexitable`, tracked in the ledger, excluded from rebalancing and never assumed sellable.

**Minimum balance (computed live, not a fixed $40/$50 rule):** the absolute minimum trade size is the smallest dust-safe ticket. Live Binance public `exchangeInfo` checked 2026-12-30: 541 USDT `TRADING` pairs; 512 have `minNotional = $5`, 29 have `$1`; BTC/ETH/SOL/ADA/LINK/AVAX/DOT/HBAR are $5. For a $5-minimum pair the dust-safe minimum ticket is **$6.25**; for a $1-minimum pair it is **$1.25**. The app computes `minimum_balance_required` live from the active Screened Coins, live venue filters and the current allowed per-coin fraction: `min_ticket_i / allowed_per_coin_fraction_i(t)`. Examples: to buy a $6.25 ticket, a $50 account needs the live per-coin allowance to be at least **12.5%**; a $40 account needs at least **15.625%**. For a $1-minimum pair ($1.25 ticket), $10 needs 12.5% and $8.33 needs 15%. If below the live minimum, the account runs observe-only/paper until the live allowance/filters allow a valid ticket. The displayed minimum moves with live caps and filters; it is never a hardcoded rejection list.

**Scale:** caps are fractions/outputs of live `E` and live positions, recomputed each tick as equity, prices, deposits/withdrawals, volatility and liquidity change. There are no fixed dollar caps except venue minimums and the dust buffer. Scale-invariance tests require identical normalized state to produce the same cap outputs within rounding.

### 12.4 Initial and on-the-go evaluation of the intelligence core

**Pre-registration rule:** every experiment writes hypothesis, baseline/twin, null/shuffled control, dataset/replay windows, metrics, pass bar, max trials and stopping rule **before** running. Bars never loosen on retry; failed tests are recorded as negative results. Parameter changes are versioned; no tuning on the locked test window.

**A. Initial qualification gates (before paper; repeat before testnet per Phase 5):**
1. **Data/causality:** point-in-time snapshots, no lookahead, deterministic replay hash matches; stale/gap/halt handled fail-closed; feature lookahead tests pass.
2. **Accounting/execution invariants:** unit/property tests — reserve never below the live `reserve_target` at that timestamp, gross exposure never above live `deploy_cap`, per-coin/trade caps never exceeded, no order below venue filters, no short/oversell, fees/rounding exact, idempotent retries, dust flagged; ledger reconciles fills to positions exactly.
3. **Coin selection:** purged walk-forward / replay evaluation net of fees, spread and slippage vs equal-weight Screened Coins, cash, static baselines and shuffled-rank null. Metrics: net edge after costs, rank IC, top-k excess, hit rate, turnover, cost drag, calibration (Brier/ECE/reliability). Pass bars locked in advance; report confidence intervals (block bootstrap/permutation) and multiple-testing correction.
4. **Live auto-cap engine (no tiers/locks):** scenario grid over balances ($20, $40, $50, $100, $250, $1k, $10k, $100k), portfolio states (0..max positions, concentrated/diversified, unrealized gain/loss, dust, free-cash levels, deposits/withdrawals), regimes (calm, trend, chop, high-vol, crash, correlation spike), and stressed fees/slippage/filters. Verify caps recompute on every event and at least each 1-second tick, respond to stress and recover automatically with no timers/manual reset, no frozen state. Measure max drawdown, CVaR/worst day, fee-adjusted return, Calmar/Sortino, live-cap violations (must be 0), turnover/cost drag, cap oscillation/whipsaw, cap update latency, recovery time, blocked-order reasons. Compare live adaptive engine vs static-cap twin, no-reserve twin and cash baseline; pass bars require no safety-law/venue/live-cap breach plus pre-registered risk-adjusted improvement over the static twin and no max-DD degradation, **not** just higher return. A negative control must prove the check catches a frozen cap while inputs change.
5. **Scale invariance and small-account feasibility:** same normalized scenario across balances ≥ $100 must produce identical cap outputs/weights within rounding; $20/$40/$50/edge balances must match the live `minimum_balance_required` calculation (for a $5-minNotional pair the dust-safe ticket is $6.25: $50 needs live per-coin allowance ≥ 12.5%, $40 needs ≥ 15.625%); fee/filter stress must not produce rejected or dust-trapped orders.
6. **Aliveness tests (Section 6.6) and paper soak:** scenario tests 1–9 pass; paper soak duration/cycle count is locked before run; every decision trace includes registry snapshot, scores, live cap inputs/outputs/formula version and gate results.
7. **No-cooldown re-entry and deterministic news parsing:** after a scripted losing trade, the coin is scored again on the next tick and can re-enter immediately if evidence is positive and no technical fault exists (no timer); a technical fault blocks only that symbol/problem and clears the moment live status is healthy. News-parser tests on labeled fixtures: precision/recall per structured field, provenance on every field, unmatched text marked unknown, no LLM call, and source-reliability learning measurable vs a shuffled twin.

**B. On-the-go evaluations (continuous):**
- **Every cycle/tick:** reconcile ledger; check data freshness/venue status; recompute all live caps on every event and at least every second; record inputs, cap outputs, formula version and update latency; record every gate and reject reason; alert if a cap is stale (not recomputed within 2 s) or frozen while inputs change; paper twin runs even when live/testnet is blocked.
- **Every fill/outcome:** measure realized slippage vs model and fees; attribute P&L to coin/strategy; update cost model and bounded strategy weights only on matured outcomes; update HWM and live cap state; log journal entry. No profit-lock ratchet and no cooldown timer.
- **Daily/rolling:** fee-adjusted performance vs baselines, drawdown/daily loss, live-cap trajectory/compliance, update-latency distribution, cap oscillation, frozen-cap check, no-cooldown re-entry log, calibration drift, turnover/cost drag, blocked/missed opportunities with reasons; produce evaluation report and alert on drift or breach.
- **Triggered self-improvement:** when rolling calibration/performance degrades, Aras may draft an L2 proposal (workflow/strategy parameter within bounds) with its own pre-registered hypothesis, shadow replay vs incumbent, pass bar and expiry; promote only on pass, auto-rollback on breach. Safety laws, risk-engine formula/code and Shariah registry changes stay L3 (Operator only); cap values auto-update live and are not manually edited.
- **No hidden evaluation:** every reported metric links to a trace/event ID; zero-weight news/screening evidence is shown explicitly; no claim of edge without out-of-sample or paper evidence vs baselines.

**C. Proposed parameter evaluation method (how the numbers get chosen):**
- Start from a candidate grid of live-engine coefficients (risk-pressure weights, reserve formula weights, volatility/liquidity cap coefficients, smoothing half-life, score λ, cost/uncertainty margin); evaluate on designated development replay folds only; select robust config across regimes/balances/costs; then run once on held-out out-of-sample + paper with pre-registered pass bars. Lock config version; no post-hoc tuning. Online adaptation of coefficients stays within pre-registered tested bounds; safety laws are Operator decisions, not optimized by Aras.

<!-- edit: OpenCode (DeepSeek V4.1 Flash), 2026-12-30 10:25 +0400 — Operator decision: predefined Screened Coins registry (≥3 of 4 sources) replaces continuous Shariah screening; core selects only from registry; docs only, no implementation code. -->
<!-- edit: OpenCode (DeepSeek V4.1 Flash), 2026-12-30 10:38 +0400 — added §12 intelligence-core data flow, coin-selection scoring, reserve/loss/profit tier caps, minimum-balance calculation from live Binance filters ($50 practical minimum; $40 blocked under default 15% cap + dust buffer), and initial/continuous evaluation protocol. Docs only; provisional parameters to be locked in Phase 3. -->
<!-- edit: OpenCode (DeepSeek V4.1 Flash), 2026-12-30 10:41 +0400 — Operator approved RED/NON_COMPLIANT exclusion for ≥3/4-covered coins (locked in §5.1/§11/§12.1); added explicit flow line, scale table, vol-regime definition, fixed 12.5→12.4 reference; docs only. -->
<!-- edit: OpenCode (DeepSeek V4.1 Flash), 2026-12-30 12:10 +0400 — Operator correction: no locked caps/tier states; §12.3 rewritten as continuous live risk-pressure cap engine recomputed every event/≤1s with no ratchet/manual reset; no time-based coin cooldown (§12.1/§12.2/§12.4); clarified Aras is not LLM/JEPA and news is deterministic structured parsing with honest limits (§5.3/§6); updated tests, UI, safety gate, decisions; docs only. -->
<!-- edit: OpenCode (DeepSeek V4.1 Flash), 2026-12-30 13:02 +0400 — Operator requirement: live weight formation + memory formation + forward learning must be explicit (not rule-based). Added §6.5.1 learnable parameter records/families + RLS/Kalman update, §6.5.2 episodic→semantic→procedural consolidation, §6.5.3 outcome-maturity learning loop, §6.5.4 verification gates (frozen-weight twin etc.); clarified §6 fixed-vs-learned; docs only. -->
