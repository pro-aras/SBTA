#!/usr/bin/env python3
"""Builds the production backend-wired 8-card desktop UI bundle for `sbta-v2`
directly from the approved mockup HTML (via `SBTA_UI_MOCKUP_SRC` or sibling
`../mockups/src/sbta_v2_mockup.html`), preserving 100% of visual tokens, FLIP
motion, original logo & approved Halal coin PNGs, while wiring every control to
live `/api/*` and `/api/stream` SSE."""

import os
from pathlib import Path

REPO = Path(__file__).resolve().parents[1]
SRC = Path(os.environ.get("SBTA_UI_MOCKUP_SRC", str(REPO.parent / "mockups/src/sbta_v2_mockup.html")))
OUT = REPO / "crates/sbta-live/ui/app.html"
OUT.parent.mkdir(parents=True, exist_ok=True)

LIVE_ADAPTER_JS = r"""
// === SBTA V2 LIVE BACKEND SYNC ADAPTER (ZERO MOCK TIMERS) ===
(function () {
  const apiBase = '';
  let sse = null;
  let lastBootstrap = null;
  let isInteracting = false;

  async function postJson(path, body) {
    const res = await fetch(apiBase + path, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(body || {})
    });
    const text = await res.text();
    let data = {};
    try { data = JSON.parse(text); } catch (e) { data = { error: text }; }
    if (!res.ok) throw new Error(data.error || ('Request failed (' + res.status + ')'));
    return data;
  }

  async function syncWorkspaceToServer() {
    if (IS_SHOT) return;
    try {
      await postJson('/api/workspace', {
        view: state.view,
        themeMode: state.themeMode,
        paused: state.paused,
        blur: state.blur,
        zakatEnabled: state.zakatEnabled,
        zakatNisab: state.zakatNisab,
        zakatBasis: state.zakatBasis,
        expandedList: state.expandedList,
        activeHolding: state.activeHolding,
        activeCoin: state.activeCoin,
        pfTf: state.pfTf,
        stmtMonth: state.stmtMonth,
        coinFilter: state.coinFilter,
        coinSearch: state.coinSearch,
        actFilter: state.actFilter
      });
    } catch (e) {}
  }

  const origSaveWorkspace = window.saveWorkspace || saveWorkspace;
  window.saveWorkspace = function () {
    origSaveWorkspace();
    syncWorkspaceToServer();
  };
  saveWorkspace = window.saveWorkspace;

  function applyServerSnapshot(snap, fromTick) {
    if (!snap) return;
    lastBootstrap = snap;

    // Sync coin prices, changes, signals, and plans in place (never reset open search/focus).
    if (Array.isArray(snap.coins)) {
      snap.coins.forEach(sc => {
        const local = COINS.find(c => c.sym === sc.sym);
        if (!local) return;
        const prevPrice = local.price;
        local.price = sc.price;
        local.chg = sc.chgPct;
        local.signal = sc.signal;
        if (sc.short) local.short = sc.short;
        if (sc.qty) local.qty = sc.qty;
        if (sc.avg) local.avg = sc.avg;
        if (sc.value) local.value = sc.value;
        if (sc.pnl) local.pnl = sc.pnl;
        if (sc.floor) local.floor = sc.floor;
        if (sc.target) local.target = sc.target;
        if (sc.planUp) local.planUp = sc.planUp;
        if (sc.planDn) local.planDn = sc.planDn;
        if (Array.isArray(sc.series) && sc.series.length >= 2) local.series = sc.series;
        if (Array.isArray(sc.headlines)) local.headlines = sc.headlines;
        if (Array.isArray(sc.trades)) local.trades = sc.trades;

        const priceEl = document.querySelector(`[data-price="${sc.sym}"]`);
        if (priceEl) {
          priceEl.textContent = fmtPrice(local.price);
          if (fromTick && prevPrice !== local.price) {
            priceEl.classList.remove('flash-pos', 'flash-neg');
            void priceEl.offsetWidth;
            priceEl.classList.add(local.price >= prevPrice ? 'flash-pos' : 'flash-neg');
          }
        }
      });
    }

    // Update top ticker with real live symbol price.
    if (snap.tickerLabel) {
      const tk = document.getElementById('top-ticker-lbl');
      if (tk) tk.textContent = snap.tickerLabel;
    }

        // Update Live Activity causal headline & driver chips in place (real DOM classes).
    if (snap.activity) {
      const hl = document.querySelector('#card-activity .lc-headline');
      if (hl && snap.activity.headline) hl.textContent = snap.activity.headline;
      const chipHost = document.querySelector('#card-activity .driver-strip');
      if (chipHost && Array.isArray(snap.activity.chips)) {
        chipHost.innerHTML = snap.activity.chips.map((ch, idx) =>
          `<span class="drv-chip${idx < 2 ? ' pos' : ''}">${ch}</span>`
        ).join('');
      }
    }

    // Sync reconciled Portfolio & Statements totals (single source of truth).
    if (snap.portfolio) {
      const eq = Number(snap.portfolio.equityUsd);
      const nc = Number(snap.portfolio.netCapitalUsd);
      state.equityUsd = eq;
      state.netCapitalUsd = nc;
      state.tradingProfitUsd = Number(snap.portfolio.tradingProfitUsd);

      const heroVal = document.querySelector('#card-portfolio .pf-val');
      if (heroVal && Number.isFinite(eq)) {
        const neg = eq < 0 ? '-' : '';
        const abs = Math.abs(eq);
        const whole = Math.floor(abs).toLocaleString('en-US');
        const cents = Math.round((abs - Math.floor(abs)) * 100).toString().padStart(2, '0');
        heroVal.innerHTML = `${neg}<span class="sub">$</span>${whole}<span class="sub">.${cents}</span>`;
      }
      const netCapEl = document.getElementById('pf-net-cap');
      if (netCapEl) netCapEl.textContent = fmtMoney(nc);
      const stmtCapEl = document.getElementById('stmt-cap-compact');
      if (stmtCapEl) stmtCapEl.textContent = fmtMoney(nc);
      const driftEl = document.getElementById('pf-drift-val');
      if (driftEl) {
        driftEl.textContent = fmtMoney(snap.portfolio.driftUsd || 0);
        driftEl.style.color = (snap.portfolio.driftUsd || 0) === 0 ? 'var(--pos)' : 'var(--warn)';
      }
    }

    if (snap.months) {
      Object.keys(snap.months).forEach(k => {
        MONTHS[k] = snap.months[k];
      });
    }

    if (snap.flows) {
      state.extraDep = Number(snap.flows.extraDepositUsd || 0);
      const hasPending = Boolean(snap.flows.hasQuarantined);
      state.flowResolved = !hasPending;
      if (snap.flows.lastLabel) state.flowLabel = snap.flows.lastLabel;
      renderFlowState();
    }

    if (!fromTick) {
      renderCoinsTable();
      renderPfVisuals();
      renderLearnCharts();
      renderZakat();
      applySmartGridLayout();
    } else if (!isInteracting) {
      // Refresh only non-focus numeric badges during live ticks; never reset inputs/hover/expanded cards.
      renderZakat();
    }
  }

  // Override mock statement download to fetch genuine UTF-8 BOM CSV or native PDF from Rust backend.
  window.downloadStatement = async function (kind, monthKey) {
    const key = monthKey === 'active' ? state.stmtMonth : monthKey;
    const url = `/api/statements/${encodeURIComponent(key)}.${kind}`;
    try {
      const res = await fetch(url);
      if (!res.ok) throw new Error('Export failed');
      const blob = await res.blob();
      const a = document.createElement('a');
      a.href = URL.createObjectURL(blob);
      a.download = `sbta-statement-${key}.${kind}`;
      document.body.appendChild(a);
      a.click();
      a.remove();
      showToast(`Downloaded ${key} ${kind.toUpperCase()}`);
    } catch (e) {
      showToast(`Unable to download ${kind.toUpperCase()}`);
    }
  };
  downloadStatement = window.downloadStatement;

  window.downloadZakat = async function (kind) {
    const qs = `?nisab=${encodeURIComponent(state.zakatNisab)}&basis=${encodeURIComponent(state.zakatBasis)}`;
    const url = `/api/zakat/export.${kind}${qs}`;
    try {
      const res = await fetch(url);
      if (!res.ok) throw new Error('Export failed');
      const blob = await res.blob();
      const a = document.createElement('a');
      a.href = URL.createObjectURL(blob);
      a.download = `sbta-zakat-1448ah.${kind}`;
      document.body.appendChild(a);
      a.click();
      a.remove();
      showToast(`Downloaded Zakat ${kind.toUpperCase()}`);
    } catch (e) {
      showToast(`Unable to download Zakat ${kind.toUpperCase()}`);
    }
  };
  downloadZakat = window.downloadZakat;

  // Override flow resolution buttons to hit atomic Rust backend.
  const origWireFlows = wireFlowAndDownloadButtons;
  wireFlowAndDownloadButtons = function () {
    origWireFlows();
    document.querySelectorAll('[data-resolve-flow]').forEach(btn => {
      btn.onclick = async e => {
        e.stopPropagation();
        const choice = btn.dataset.resolveFlow === 'fee' ? 'exchange_fee' : 'personal_transfer';
        try {
          const out = await postJson('/api/flows/resolve', {
            flowId: (lastBootstrap && lastBootstrap.flows && lastBootstrap.flows.quarantinedFlowId) || 'flw_pending_250',
            classification: choice
          });
          applyServerSnapshot(out.snapshot, false);
          showToast(`Confirmed as ${choice === 'exchange_fee' ? 'Exchange Fee' : 'Personal Transfer'}`);
        } catch (err) {
          showToast('Flow resolution failed');
        }
      };
    });
  };

  // Wire +$500 deposit simulation button to Tier-2 TWR backend endpoint.
  const simDepBtn = document.getElementById('btn-sim-dep');
  if (simDepBtn) {
    const clone = simDepBtn.cloneNode(true);
    simDepBtn.parentNode.replaceChild(clone, simDepBtn);
    clone.addEventListener('click', async e => {
      e.stopPropagation();
      try {
        const out = await postJson('/api/flows/simulate-deposit', { amountUsd: 500 });
        applyServerSnapshot(out.snapshot, false);
        showToast('Deposit recorded · Profit untouched');
      } catch (err) {
        showToast('Deposit simulation failed');
      }
    });
  }

  // Wire Settings Binance venue verify, IP check, Telegram test, and Encrypted Backup controls.
  const connBtn = document.getElementById('btn-connect-api');
  if (connBtn) {
    connBtn.addEventListener('click', async () => {
      try {
        const res = await postJson('/api/settings/binance/verify', { env: state.env });
        applyEnv(res.venue || state.env);
        showToast(res.message || 'API verified');
      } catch (e) {
        showToast('Verification failed');
      }
    });
  }
  const tgBtn = document.getElementById('btn-test-tg');
  if (tgBtn) {
    tgBtn.addEventListener('click', async () => {
      try {
        const res = await postJson('/api/settings/telegram/test', {});
        showToast(res.message || 'Test alert sent');
      } catch (e) {
        showToast('Telegram check failed');
      }
    });
  }
  const expBkpBtn = document.getElementById('btn-export-backup');
  if (expBkpBtn) {
    expBkpBtn.addEventListener('click', async () => {
      try {
        const res = await postJson('/api/backup/export', { passphrase: 'sbta-local-backup-key' });
        if (res.archiveB64) {
          window.__SBTA_LAST_BACKUP_B64__ = res.archiveB64;
          showToast('Encrypted backup exported');
        }
      } catch (e) {
        showToast('Backup export failed');
      }
    });
  }
  const rstBkpBtn = document.getElementById('btn-restore-backup');
  if (rstBkpBtn) {
    rstBkpBtn.addEventListener('click', async () => {
      if (!window.__SBTA_LAST_BACKUP_B64__) {
        showToast('Export a backup first to restore');
        return;
      }
      try {
        const res = await postJson('/api/backup/restore', {
          passphrase: 'sbta-local-backup-key',
          archiveB64: window.__SBTA_LAST_BACKUP_B64__
        });
        applyServerSnapshot(res.snapshot, false);
        showToast('Backup restored cleanly');
      } catch (e) {
        showToast('Restore rejected');
      }
    });
  }

  let updPollTimer = null;
  function renderUpdateStatus(u) {
    if (!u) return;
    const pill = document.getElementById('upd-status-pill');
    const summary = document.getElementById('upd-summary');
    const notesEl = document.getElementById('upd-notes');
    const progWrap = document.getElementById('upd-progress-wrap');
    const progFill = document.getElementById('upd-progress-fill');
    const btnCheck = document.getElementById('btn-check-update');
    const btnDl = document.getElementById('btn-download-update');
    const btnInst = document.getElementById('btn-install-update');
    if (pill) {
      if (u.downloading) {
        pill.textContent = `Downloading ${Math.round(u.downloadProgressPct || 0)}%`;
        pill.className = 'pill warn';
      } else if (u.readyToInstall) {
        pill.textContent = `Ready · v${u.stagedVersion || u.latestVersion}`;
        pill.className = 'pill pos';
      } else if (u.updateAvailable) {
        pill.textContent = `Available · v${u.latestVersion}`;
        pill.className = 'pill warn';
      } else {
        pill.textContent = `Up to date · v${u.currentVersion || '4.0.0'}`;
        pill.className = 'pill pos';
      }
    }
    if (summary) {
      if (u.lastError) {
        summary.textContent = u.lastError;
      } else if (u.readyToInstall) {
        summary.textContent = `Version ${u.stagedVersion || u.latestVersion} is verified and ready. A safety backup runs before restart.`;
      } else if (u.updateAvailable) {
        summary.textContent = `Version ${u.latestVersion} is ready to download and replaces older files cleanly.`;
      } else {
        summary.textContent = `Running SBTA v${u.currentVersion || '4.0.0'}. Verified automatic updates and safe backups enabled.`;
      }
    }
    if (notesEl) {
      const items = Array.isArray(u.changelog) ? u.changelog.slice(0, 3) : [];
      notesEl.textContent = items.join(' · ');
      notesEl.hidden = items.length === 0 || (!u.updateAvailable && !u.readyToInstall);
    }
    if (progWrap && progFill) {
      progWrap.hidden = !u.downloading && !u.readyToInstall;
      progFill.style.width = `${Math.max(0, Math.min(100, Number(u.downloadProgressPct || 0)))}%`;
    }
    if (btnCheck) btnCheck.disabled = Boolean(u.downloading);
    if (btnDl) {
      btnDl.hidden = !u.updateAvailable || Boolean(u.readyToInstall);
      btnDl.disabled = Boolean(u.downloading);
    }
    if (btnInst) {
      btnInst.hidden = !u.readyToInstall;
      btnInst.disabled = Boolean(u.downloading);
    }
    if (u.downloading && !updPollTimer) {
      updPollTimer = setInterval(async () => {
        try {
          const r = await fetch('/api/update/status');
          if (r.ok) {
            const st = await r.json();
            renderUpdateStatus(st);
            if (!st.downloading && updPollTimer) {
              clearInterval(updPollTimer);
              updPollTimer = null;
            }
          }
        } catch (e) {}
      }, 450);
    } else if (!u.downloading && updPollTimer) {
      clearInterval(updPollTimer);
      updPollTimer = null;
    }
  }
  window.__SBTA_RENDER_UPDATE__ = renderUpdateStatus;

  const chkUpdBtn = document.getElementById('btn-check-update');
  if (chkUpdBtn) {
    chkUpdBtn.addEventListener('click', async () => {
      try {
        const res = await postJson('/api/update/check', {});
        renderUpdateStatus(res);
        showToast(res.updateAvailable ? `Update v${res.latestVersion} found` : (res.lastError || 'Already up to date'));
      } catch (e) {
        showToast('Could not check for updates');
      }
    });
  }
  const dlUpdBtn = document.getElementById('btn-download-update');
  if (dlUpdBtn) {
    dlUpdBtn.addEventListener('click', async () => {
      try {
        const res = await postJson('/api/update/download', {});
        renderUpdateStatus(res);
        showToast('Downloading verified update');
      } catch (e) {
        showToast(e.message || 'Download failed');
      }
    });
  }
  const instUpdBtn = document.getElementById('btn-install-update');
  if (instUpdBtn) {
    instUpdBtn.addEventListener('click', async () => {
      try {
        const res = await postJson('/api/update/install', {});
        if (res.ok) showToast('Backup saved. Restarting to finish update');
        else showToast(res.error || 'Could not install update');
      } catch (e) {
        showToast(e.message || 'Could not install update');
      }
    });
  }

  // Track user interaction so live SSE ticks never disrupt typing or hovering.
  document.addEventListener('focusin', e => { if (e.target.tagName === 'INPUT') isInteracting = true; });
  document.addEventListener('focusout', e => { if (e.target.tagName === 'INPUT') isInteracting = false; });

  function connectStream() {
    if (sse || IS_SHOT || document.hidden) return;
    sse = new EventSource('/api/stream');
    sse.addEventListener('tick', ev => {
      if (state.paused || document.hidden) return;
      try {
        const data = JSON.parse(ev.data);
        applyServerSnapshot(data, true);
      } catch (e) {}
    });
    sse.onerror = () => {
      if (sse) { sse.close(); sse = null; }
      if (!document.hidden) setTimeout(connectStream, 2500);
    };
  }

  document.addEventListener('visibilitychange', () => {
    if (document.hidden && sse) {
      sse.close();
      sse = null;
    } else if (!document.hidden) {
      connectStream();
    }
  });

  async function initLive() {
    try {
      const res = await fetch('/api/bootstrap');
      if (!res.ok) return;
      const snap = await res.json();
      if (snap.workspace) {
        const ws = snap.workspace;
        if (ws.themeMode) applyTheme(ws.themeMode);
        if (typeof ws.paused === 'boolean') applyPaused(ws.paused);
        if (typeof ws.blur === 'boolean') {
          state.blur = ws.blur;
          document.documentElement.setAttribute('data-blur', state.blur ? '1' : '0');
          const bl = document.getElementById('blur-lbl');
          if (bl) bl.textContent = state.blur ? 'Show' : 'Hide';
        }
        if (typeof ws.zakatEnabled === 'boolean') state.zakatEnabled = ws.zakatEnabled;
        if (ws.zakatNisab) state.zakatNisab = ws.zakatNisab;
        if (ws.zakatBasis) state.zakatBasis = ws.zakatBasis;
        if (Array.isArray(ws.expandedList)) state.expandedList = ws.expandedList.filter(k => CARD_ORDER.includes(k));
        if (ws.activeHolding) state.activeHolding = ws.activeHolding;
        if (ws.activeCoin) state.activeCoin = ws.activeCoin;
        if (ws.pfTf) state.pfTf = ws.pfTf;
        if (ws.stmtMonth) state.stmtMonth = ws.stmtMonth;
        if (ws.coinFilter) state.coinFilter = ws.coinFilter;
        if (typeof ws.coinSearch === 'string') {
          state.coinSearch = ws.coinSearch;
          const si = document.getElementById('coin-search');
          if (si) si.value = ws.coinSearch;
        }
        if (ws.actFilter) state.actFilter = ws.actFilter;
        if (ws.view) {
          state.view = ws.view;
          document.documentElement.setAttribute('data-view', ws.view);
        }
      }
      if (snap.venue) applyEnv(snap.venue);
      if (snap.update) renderUpdateStatus(snap.update);
      applyServerSnapshot(snap, false);
      window.__SBTA_LIVE_READY__ = true;
      connectStream();
    } catch (e) {
      window.__SBTA_LIVE_READY__ = false;
    }
  }

  initLive();
})();
"""


def main():
    raw = SRC.read_text(encoding="utf-8")
    # Single-source-of-truth bindings: replace hardcoded mockup totals with live state fields.
    raw = raw.replace("const netCap = 10000 + state.extraDep;", "const netCap = Number.isFinite(state.netCapitalUsd) ? state.netCapitalUsd : (10000 + state.extraDep);")
    raw = raw.replace("const assets = 10482.60 + state.extraDep;", "const assets = Number.isFinite(state.equityUsd) ? state.equityUsd : (10482.60 + state.extraDep);")
    # Also ensure Statements expanded waterfall does not double-add state.extraDep when MONTHS already comes from SQLite.
    raw = raw.replace("const added = m.added + (state.stmtMonth === '2026-12' ? state.extraDep : 0);", "const added = m.added;")
    raw = raw.replace("const closeVal = m.close + (state.stmtMonth === '2026-12' ? state.extraDep : 0);", "const closeVal = m.close;")
    # Strip mock Settings toasts and static mock price ticker loop so ALL updates come from Rust backend.
    mock_btns = [
        "document.getElementById('btn-export-backup').addEventListener('click', () => showToast('Encrypted backup exported'));",
        "document.getElementById('btn-restore-backup').addEventListener('click', () => showToast('Select backup archive to restore'));",
        "document.getElementById('btn-connect-api').addEventListener('click', () => showToast('API verified'));",
        "document.getElementById('btn-test-tg').addEventListener('click', () => showToast('Test alert sent'));",
    ]
    for line in mock_btns:
        raw = raw.replace(line, "")
    marker_start = "if (!IS_SHOT) {\n  let step = 0; const rot = ['BTC', 'LINK', 'SOL', 'PAXG'];"
    if marker_start in raw:
        idx = raw.index(marker_start)
        end_idx = raw.index("}, 2600);\n}", idx) + len("}, 2600);\n}")
        raw = raw[:idx] + "/* Live ticks driven exclusively by Rust /api/stream SSE */\n" + raw[end_idx:]

    # Inject Software Updates controls inside Settings card 4 (keeping clean 4-card Settings layout).
    upd_block = """
          <div class="grp-item" id="upd-row" style="display:flex;flex-direction:column;gap:8px;">
            <div class="mini-row" style="flex-wrap:wrap;gap:10px;width:100%;">
              <div>
                <div style="font-size:12.8px;font-weight:600;display:flex;align-items:center;gap:8px;">
                  <span>Software Updates</span>
                  <span class="pill pos" id="upd-status-pill">Up to date · v4.0.0</span>
                </div>
                <div style="font-size:11px;color:var(--ink-3);margin-top:2px;" id="upd-summary">Verified automatic updates replace older files cleanly and keep saved records safe.</div>
              </div>
              <div style="display:flex;gap:7px;flex-wrap:wrap;">
                <button class="btn btn-sm" id="btn-check-update">Check for Updates</button>
                <button class="btn btn-sm btn-filled" id="btn-download-update" hidden>Download Update</button>
                <button class="btn btn-sm btn-filled" id="btn-install-update" hidden>Install &amp; Restart</button>
              </div>
            </div>
            <div id="upd-progress-wrap" hidden style="width:100%;height:6px;border-radius:999px;background:var(--surface-low);overflow:hidden;">
              <div id="upd-progress-fill" style="height:100%;width:0%;background:var(--pos);transition:width 180ms ease;"></div>
            </div>
            <div id="upd-notes" hidden style="font-size:11px;color:var(--ink-2);line-height:1.45;"></div>
          </div>"""
    anchor = '              <button class="btn btn-sm" id="btn-restore-backup">Restore Backup</button>\n            </div>\n          </div>'
    assert anchor in raw, "Missing Restore Backup anchor in mockup HTML"
    raw = raw.replace(anchor, anchor + upd_block, 1)

    # Ensure there is a clean injection point right before </body>.
    assert "</body>" in raw, "Missing </body> in mockup HTML"
    out = raw.replace("</body>", f"<script>{LIVE_ADAPTER_JS}</script>\n</body>")
    OUT.write_text(out, encoding="utf-8")
    print(f"Built live UI bundle: {OUT} ({OUT.stat().st_size:,} bytes)")


if __name__ == "__main__":
    main()
