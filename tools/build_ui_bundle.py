#!/usr/bin/env python3
"""Builds the production backend-wired 8-card desktop & responsive UI bundle for
`sbta-live` (`crates/sbta-live/ui/app.html`).

Extracts the authentic embedded typography (`Figtree` + `Inter` woff2), original
SBTA brand mark PNG, exchange mark PNG, and 9 approved Halal coin PNGs from
`SBTA_UI_MOCKUP_SRC` (or existing `app.html` fallback), and emits a clean,
zero-dummy-data, responsive Dark/Light UI wired 100% to live `/api/*` endpoints
and `/api/stream` SSE.
"""

from html.parser import HTMLParser
import json
import os
from pathlib import Path
import re

REPO = Path(__file__).resolve().parents[1]
DEFAULT_MOCKUP = REPO.parent / "mockups/src/sbta_v2_mockup.html"
SRC = Path(os.environ.get("SBTA_UI_MOCKUP_SRC", str(DEFAULT_MOCKUP)))
OUT = REPO / "crates/sbta-live/ui/app.html"
OUT.parent.mkdir(parents=True, exist_ok=True)

VOID_TAGS = {
    "area", "base", "br", "col", "embed", "hr", "img", "input",
    "link", "meta", "param", "source", "track", "wbr",
}


def extract_assets() -> tuple[str, str, str, str]:
    asset_src = SRC if SRC.is_file() else OUT
    if not asset_src.is_file():
        raise FileNotFoundError(f"Asset source not found at {SRC} or {OUT}")
    raw = asset_src.read_text(encoding="utf-8")

    fonts = re.findall(r"@font-face\s*\{[^}]+\}", raw)
    if len(fonts) < 2:
        raise RuntimeError("Failed to extract embedded @font-face declarations")
    font_css = "\n".join(fonts)

    m_brand = re.search(
        r'<img\s+class="brand-logo"\s+src="(data:image/png;base64,[^"]+)"',
        raw,
    )
    if not m_brand:
        raise RuntimeError("Failed to extract original SBTA brand-logo PNG")
    brand_uri = m_brand.group(1)

    m_bin = re.search(
        r'<img[^>]*class="exchange-logo"[^>]*src="(data:image/png;base64,[^"]+)"'
        r'|<div style="display:flex;align-items:center;gap:11px;">\s*<img\s+src="(data:image/png;base64,[^"]+)"',
        raw,
    )
    if not m_bin:
        raise RuntimeError("Failed to extract Binance mark PNG")
    binance_uri = m_bin.group(1) or m_bin.group(2)

    m_icons = re.search(r"const ICONS = (\{.*?\});", raw)
    if not m_icons:
        raise RuntimeError("Failed to extract 9-coin ICONS map")
    icons_obj = json.loads(m_icons.group(1))
    expected_coins = {"BTC", "PAXG", "ETH", "LINK", "SOL", "AVAX", "LTC", "ADA", "NEAR"}
    if set(icons_obj.keys()) != expected_coins:
        raise RuntimeError(f"Unexpected coin icon keys: {set(icons_obj.keys())}")
    icons_json = json.dumps(icons_obj, separators=(",", ":"))
    return font_css, brand_uri, binance_uri, icons_json


CSS_TEMPLATE = r"""
:root {
  --font-display: 'Figtree', 'Inter', -apple-system, BlinkMacSystemFont, sans-serif;
  --font-ui: 'Inter', -apple-system, BlinkMacSystemFont, sans-serif;
  --e-in: cubic-bezier(0.05, 0.7, 0.1, 1);
  --e-out: cubic-bezier(0.3, 0, 0.8, 0.15);
  --e-std: cubic-bezier(0.2, 0, 0, 1);
  --press: cubic-bezier(0.2, 0.9, 0.3, 1.2);
  --spring-fast-spatial: linear(0, 0.09 2.5%, 0.34 6.5%, 0.68 12%, 0.93 18%, 1.032 25%, 1.018 33%, 0.997 46%, 1 100%);
  --spring-default-spatial: linear(0, 0.06 2.5%, 0.25 6.8%, 0.58 13%, 0.87 20%, 1.028 28%, 1.022 36%, 0.995 52%, 1 100%);
  --spring-slow-spatial: linear(0, 0.05 2.5%, 0.22 7%, 0.52 13.5%, 0.84 21%, 1.022 30%, 1.014 40%, 0.996 58%, 1 100%);
  --spring-fast-effects: cubic-bezier(0.22, 1, 0.36, 1);
  --spring-default-effects: cubic-bezier(0.22, 1, 0.36, 1);
  --dur-fast-spatial: 320ms;
  --dur-default-spatial: 450ms;
  --dur-slow-spatial: 580ms;
  --dur-fast-effects: 160ms;
  --dur-default-effects: 240ms;
  --ease-spatial: var(--spring-default-spatial);
  --ease-fast: var(--spring-fast-effects);
}

/* Dark tonal surface system (minimal mostly-black obsidian baseline) */
html[data-theme="dark"] {
  --bg: #08080B;
  --surface-low: #0F1014;
  --surface: #131419;
  --surface-high: #1A1B21;
  --surface-highest: #22242C;
  --outline: rgba(255, 255, 255, 0.085);
  --outline-strong: rgba(255, 255, 255, 0.17);
  --toolbar-shadow: 0 10px 28px rgba(0, 0, 0, 0.48), inset 0 1px 0 rgba(255, 255, 255, 0.08);
  --card-shadow: inset 0 1px 0 rgba(255, 255, 255, 0.055), 0 4px 18px rgba(0, 0, 0, 0.28);
  /* Ink tokens (>= 4.5:1 contrast) */
  --ink-1: #F4F5F8;
  --ink-2: #B9BCC7;
  --ink-3: #9498A8;
  --pos: #34D399;
  --pos-tonal: rgba(52, 211, 153, 0.15);
  --pos-border: rgba(52, 211, 153, 0.28);
  --neg: #F87171;
  --neg-tonal: rgba(248, 113, 113, 0.15);
  --neg-border: rgba(248, 113, 113, 0.28);
  --info: #7CB2FF;
  --info-tonal: rgba(124, 178, 255, 0.16);
  --info-border: rgba(124, 178, 255, 0.30);
  --warn: #FBBF24;
  --warn-tonal: rgba(251, 191, 36, 0.15);
  --warn-border: rgba(251, 191, 36, 0.30);
  --gold: #E9C46A;
  --gold-tonal: rgba(233, 196, 106, 0.15);
  --gold-border: rgba(233, 196, 106, 0.30);
  /* Chart & signal tokens (>= 3:1 against card ground) */
  --ch-pos: #34D399;
  --ch-neg: #F87171;
  --ch-info: #7CB2FF;
  --ch-warn: #FBBF24;
  --ch-gold: #E9C46A;
  --stroke-mult: 1;
  --grid-line: rgba(255, 255, 255, 0.065);
  --bench: rgba(243, 245, 251, 0.36);
  --btn-fill: #E9EEFA;
  --btn-fill-ink: #0B0D14;
  --seg-active: #2E354A;
  --hero-well-bg: linear-gradient(155deg, rgba(255, 255, 255, 0.048) 0%, rgba(255, 255, 255, 0.018) 100%);
  --hero-well-border: rgba(255, 255, 255, 0.085);
  --tip-bg: #1E2028;
  --tip-border: rgba(255, 255, 255, 0.16);
  --backdrop: rgba(4, 5, 8, 0.72);
}

/* Crisp Daylight tonal surface system (zero glow/bloom, compensated chart stroke weight) */
html[data-theme="light"] {
  --bg: #F3F5FB;
  --surface-low: #EBEEF6;
  --surface: #FFFFFF;
  --surface-high: #EEF1F8;
  --surface-highest: #E2E7F3;
  --outline: rgba(15, 23, 42, 0.095);
  --outline-strong: rgba(15, 23, 42, 0.19);
  --toolbar-shadow: 0 6px 20px rgba(15, 23, 42, 0.08), inset 0 1px 0 rgba(255, 255, 255, 0.95);
  --card-shadow: 0 1px 3px rgba(15, 23, 42, 0.04), inset 0 1px 0 rgba(255, 255, 255, 0.92);
  /* Ink tokens (>= 4.5:1 contrast on light surfaces) */
  --ink-1: #111521;
  --ink-2: #3B4254;
  --ink-3: #525A70;
  --pos: #047857;
  --pos-tonal: rgba(5, 150, 105, 0.12);
  --pos-border: rgba(5, 150, 105, 0.26);
  --neg: #B91C1C;
  --neg-tonal: rgba(220, 38, 38, 0.11);
  --neg-border: rgba(220, 38, 38, 0.24);
  --info: #1D4ED8;
  --info-tonal: rgba(37, 99, 235, 0.11);
  --info-border: rgba(37, 99, 235, 0.25);
  --warn: #B45309;
  --warn-tonal: rgba(217, 119, 6, 0.12);
  --warn-border: rgba(217, 119, 6, 0.26);
  --gold: #8F5B00;
  --gold-tonal: rgba(180, 130, 20, 0.12);
  --gold-border: rgba(180, 130, 20, 0.26);
  /* Chart & signal tokens (>= 3:1 against #EBEEF6) */
  --ch-pos: #059669;
  --ch-neg: #DC2626;
  --ch-info: #2563EB;
  --ch-warn: #D97706;
  --ch-gold: #CA8A04;
  --stroke-mult: 1.45;
  --grid-line: rgba(15, 23, 42, 0.08);
  --bench: rgba(15, 23, 42, 0.34);
  --btn-fill: #151925;
  --btn-fill-ink: #FFFFFF;
  --seg-active: #FFFFFF;
  --hero-well-bg: linear-gradient(155deg, #F4F6FC 0%, #ECEFF8 100%);
  --hero-well-border: rgba(15, 23, 42, 0.09);
  --tip-bg: #151925;
  --tip-border: rgba(15, 23, 42, 0.14);
  --backdrop: rgba(15, 23, 42, 0.45);
}

*, *::before, *::after { box-sizing: border-box; margin: 0; padding: 0; }
[hidden] { display: none !important; }
:focus:not(:focus-visible) { outline: none; }
:focus-visible { outline: 2px solid var(--info); outline-offset: 2px; }

html, body {
  min-height: 100%;
  background: var(--bg);
  color: var(--ink-1);
  font-family: var(--font-ui);
  font-size: 13.4px;
  line-height: 1.42;
  -webkit-font-smoothing: antialiased;
  overflow-x: clip;
}

html[data-shot="1"] *, html[data-shot="1"] *::before, html[data-shot="1"] *::after {
  transition-duration: 0.001ms !important;
  animation-duration: 0.001ms !important;
  animation-play-state: paused !important;
}

button, input, a, [data-toggle-card] {
  -webkit-tap-highlight-color: transparent;
}
button, input {
  font-family: inherit;
  color: inherit;
}
button {
  background: none;
  border: 0;
  cursor: pointer;
}
button:disabled {
  opacity: 0.52;
  cursor: not-allowed;
}
img { display: block; max-width: 100%; }
svg { display: block; max-width: 100%; }
.num { font-variant-numeric: tabular-nums; }
.display { font-family: var(--font-display); font-variant-numeric: tabular-nums; }
.break-any { overflow-wrap: anywhere; word-break: break-word; }

html[data-blur="1"] .blur-sensitive { filter: blur(9px); user-select: none; }
.blur-sensitive { transition: filter 180ms var(--e-std); }

@keyframes flashPos { 0% { color: var(--pos); } 100% { color: inherit; } }
@keyframes flashNeg { 0% { color: var(--neg); } 100% { color: inherit; } }
@keyframes waveFlow { from { transform: translateX(0); } to { transform: translateX(-28px); } }
@keyframes cardEnter {
  from { opacity: 0; transform: translateY(12px) scale(0.986); }
  to { opacity: 1; transform: translateY(0) scale(1); }
}
@keyframes drawerReveal {
  from { opacity: 0; transform: translateY(6px); }
  to { opacity: 1; transform: translateY(0); }
}
@keyframes viewInRight {
  from { opacity: 0; transform: translateX(14px); }
  to { opacity: 1; transform: translateX(0); }
}
@keyframes viewInLeft {
  from { opacity: 0; transform: translateX(-14px); }
  to { opacity: 1; transform: translateX(0); }
}
@keyframes rippleGrow {
  from { transform: translate(-50%, -50%) scale(0); opacity: 0.30; }
  to { transform: translate(-50%, -50%) scale(2.6); opacity: 0; }
}
@keyframes wfBarRise {
  from { transform: scaleY(0.15); opacity: 0.3; }
  to { transform: scaleY(1); opacity: 1; }
}
@keyframes pulseRing {
  0% { transform: scale(0.7); opacity: 0.55; }
  85%, 100% { transform: scale(1.7); opacity: 0; }
}
@keyframes eqBeat {
  0%, 100% { transform: scaleY(0.55); opacity: 0.7; }
  50% { transform: scaleY(1); opacity: 1; }
}

.flash-pos { animation: flashPos 700ms var(--spring-default-effects); }
.flash-neg { animation: flashNeg 700ms var(--spring-default-effects); }

.ripple-wave {
  position: absolute;
  border-radius: 50%;
  background: currentColor;
  pointer-events: none;
  animation: rippleGrow 480ms var(--spring-default-effects) forwards;
}

.wavy-track {
  width: 100%;
  height: 12px;
  overflow: hidden;
  border-radius: 999px;
  display: block;
}
.wavy-flow { animation: waveFlow 1.8s linear infinite; }
html[data-paused="1"] .wavy-flow { animation-play-state: paused; }

@media (prefers-reduced-motion: reduce) {
  *, *::before, *::after {
    animation-duration: 0.001ms !important;
    animation-iteration-count: 1 !important;
    transition-duration: 0.001ms !important;
  }
}

/* ── Floating Capsule Top Toolbar ── */
.topbar-shell {
  position: sticky;
  top: 10px;
  z-index: 60;
  max-width: 1560px;
  margin: 10px auto 0;
  padding: 0 18px;
}

.topbar {
  min-height: 56px;
  padding: 8px 12px 8px 16px;
  border-radius: 999px;
  background: var(--surface-high);
  border: 1px solid var(--outline);
  box-shadow: var(--toolbar-shadow);
  backdrop-filter: blur(22px);
  -webkit-backdrop-filter: blur(22px);
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  flex-wrap: wrap;
}

.tb-left, .tb-right {
  display: flex;
  align-items: center;
  gap: 8px;
  min-width: 0;
  flex-wrap: wrap;
}

.brand-wrap {
  display: inline-flex;
  align-items: center;
  gap: 8px;
  flex-shrink: 0;
}
.brand-logo {
  width: 30px;
  height: 30px;
  object-fit: contain;
}
.brand-name {
  font-family: var(--font-display);
  font-size: 16px;
  font-weight: 700;
  letter-spacing: -0.02em;
}

.tonal-chip {
  min-height: 32px;
  padding: 4px 12px;
  border-radius: 999px;
  display: inline-flex;
  align-items: center;
  gap: 6px;
  font-size: 12px;
  font-weight: 600;
  white-space: nowrap;
  background: var(--warn-tonal);
  color: var(--warn);
  transition: transform 160ms var(--press), background 160ms var(--e-std), color 160ms var(--e-std);
}
.tonal-chip:active { transform: translateY(1px) scale(0.985); }
.tonal-chip.status-unconnected { background: var(--surface-highest); color: var(--ink-2); }
.tonal-chip.status-testnet-paused { background: var(--warn-tonal); color: var(--warn); }
.tonal-chip.status-testnet-active { background: var(--info-tonal); color: var(--info); }
.tonal-chip.status-live-paused { background: var(--warn-tonal); color: var(--warn); }
.tonal-chip.status-live-active { background: var(--pos-tonal); color: var(--pos); }

.status-dot {
  width: 7px;
  height: 7px;
  border-radius: 50%;
  background: currentColor;
  flex-shrink: 0;
}

.ticker-chip {
  min-height: 32px;
  padding: 4px 12px;
  border-radius: 999px;
  display: inline-flex;
  align-items: center;
  gap: 7px;
  font-size: 12px;
  font-weight: 500;
  color: var(--ink-2);
  background: var(--surface-highest);
  white-space: nowrap;
}

.pulse-dot {
  width: 8px;
  height: 8px;
  border-radius: 50%;
  background: var(--pos);
  position: relative;
  flex-shrink: 0;
}
.pulse-dot.info { background: var(--info); }
html[data-theme="dark"] .pulse-dot::after {
  content: '';
  position: absolute;
  inset: 0;
  border-radius: 50%;
  border: 1.5px solid currentColor;
  opacity: 0.35;
  animation: pulseRing 2.4s ease-out infinite;
}

/* Stadium Pill Buttons */
.btn {
  position: relative;
  overflow: hidden;
  min-height: 34px;
  padding: 6px 14px;
  border-radius: 999px;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: 6px;
  font-size: 12.4px;
  font-weight: 600;
  white-space: nowrap;
  max-width: 100%;
  background: var(--surface-highest);
  color: var(--ink-1);
  transition:
    transform 160ms var(--press),
    background var(--dur-fast-effects) var(--spring-fast-effects),
    color var(--dur-fast-effects) var(--spring-fast-effects);
}
.btn:hover:not(:disabled) { filter: brightness(1.05); }
.btn:active:not(:disabled) { transform: translateY(1.5px) scale(0.982); }

.btn-filled { background: var(--btn-fill); color: var(--btn-fill-ink); }
.btn-tonal-pos { background: var(--pos-tonal); color: var(--pos); }
.btn-tonal-neg { background: var(--neg-tonal); color: var(--neg); }
.btn-tonal-info { background: var(--info-tonal); color: var(--info); }
.btn-tonal-warn { background: var(--warn-tonal); color: var(--warn); }
.btn-sm { min-height: 29px; padding: 4px 11px; font-size: 11.4px; }

/* Connected Segmented Button Groups (fluid wrap on narrow containers) */
.conn-group {
  display: inline-flex;
  align-items: center;
  gap: 3px;
  padding: 2px;
  border-radius: 18px;
  background: var(--surface-low);
  flex-wrap: wrap;
  max-width: 100%;
  min-width: 0;
}
.conn-btn {
  position: relative;
  overflow: hidden;
  min-height: 30px;
  padding: 4px 11px;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: 5px;
  font-size: 11.8px;
  font-weight: 550;
  color: var(--ink-2);
  background: transparent;
  border-radius: 999px;
  white-space: nowrap;
  transition:
    transform 160ms var(--press),
    background var(--dur-fast-effects) var(--spring-fast-effects),
    color var(--dur-fast-effects) var(--spring-fast-effects);
}
.conn-btn:hover { color: var(--ink-1); }
.conn-btn:active { transform: translateY(1px) scale(0.98); }
.conn-btn[data-on="1"] {
  background: var(--info-tonal);
  color: var(--info);
  font-weight: 650;
}
.conn-group.sm .conn-btn { min-height: 26px; padding: 3px 10px; font-size: 11.2px; }
.conn-group.xs .conn-btn { min-height: 24px; padding: 2px 9px; font-size: 10.6px; }
html[data-theme="light"] .conn-btn[data-on="1"] {
  background: var(--seg-active);
  color: var(--info);
  box-shadow: 0 1px 3px rgba(15, 23, 42, 0.10);
}

/* ── Main Stage ── */
.stage {
  max-width: 1560px;
  margin: 0 auto;
  padding: 14px 18px 28px;
}

.view-panel { display: none; }
html[data-view="overview"] .view-overview { display: block; animation: viewInLeft var(--dur-default-spatial) var(--spring-default-effects); }
html[data-view="settings"] .view-settings { display: block; animation: viewInRight var(--dur-default-spatial) var(--spring-default-effects); }
.btn-back-ov { display: none; }
html[data-view="settings"] .btn-back-ov { display: inline-flex; }
html[data-view="settings"] .btn-open-settings { display: none; }

/* ── Connect API Key Onboarding Banner ── */
.connect-banner {
  background: var(--surface);
  border: 1px solid var(--info-border);
  border-radius: 24px;
  padding: 14px 18px;
  margin-bottom: 13px;
  box-shadow: var(--card-shadow);
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  flex-wrap: wrap;
}
.connect-banner-copy {
  min-width: 0;
  flex: 1 1 260px;
}
.connect-banner-title {
  font-family: var(--font-display);
  font-size: 15px;
  font-weight: 700;
  margin-bottom: 2px;
}
.connect-banner-sub {
  font-size: 12.1px;
  color: var(--ink-2);
}
.connect-banner-actions {
  display: flex;
  align-items: center;
  gap: 8px;
  flex-wrap: wrap;
}

/* ── 8-Card Smart Zero-Gap 12-Column Grid ── */
.bento-grid {
  display: grid;
  grid-template-columns: repeat(12, minmax(0, 1fr));
  grid-auto-flow: dense;
  gap: 13px;
  align-items: stretch;
}

.card {
  container-type: inline-size;
  background: var(--surface);
  border: 1px solid var(--outline);
  border-radius: 26px;
  padding: 17px 19px;
  box-shadow: var(--card-shadow);
  display: flex;
  flex-direction: column;
  min-width: 0;
  height: 100%;
  transition:
    border-color var(--dur-default-effects) var(--spring-default-effects),
    background var(--dur-default-effects) var(--spring-default-effects);
}
#card-portfolio, #card-activity { border-radius: 30px; }
.card[hidden], .card[data-hidden="1"] { display: none !important; }
html[data-shot="0"] .card.entering {
  animation: cardEnter var(--dur-slow-spatial) var(--spring-slow-spatial) both;
}
.card[data-col-span="12"] { grid-column: span 12; }
.card[data-col-span="7"] { grid-column: span 7; }
.card[data-col-span="6"] { grid-column: span 6; }
.card[data-col-span="5"] { grid-column: span 5; }
.card[data-col-span="4"] { grid-column: span 4; }
.card[data-expanded="1"] {
  border-radius: 30px;
  border-color: var(--outline-strong);
  order: -1;
}
.card[data-expanded="1"] .card-head {
  background: var(--surface-high);
  border-radius: 18px;
  padding: 10px 13px;
  margin-bottom: 13px;
}

.card .expand-drawer {
  display: none;
  margin-top: 12px;
  padding-top: 13px;
  border-top: 1px solid var(--outline);
  min-width: 0;
}
.card[data-expanded="1"] .expand-drawer {
  display: block;
  animation: drawerReveal var(--dur-default-spatial) var(--spring-default-effects);
}
.card .compact-body {
  display: flex;
  flex-direction: column;
  flex: 1;
  min-height: 0;
  min-width: 0;
}
.card[data-expanded="1"] .compact-body { display: none; }
.card .collapse-btn { display: none; }
.card[data-expanded="1"] .collapse-btn { display: inline-flex; }
.card[data-expanded="1"] .expand-hint { display: none; }

.card-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  margin-bottom: 12px;
  cursor: pointer;
  flex-wrap: wrap;
  min-width: 0;
}
.card-head-static {
  cursor: default;
}
.card-title-row {
  display: flex;
  align-items: center;
  gap: 8px;
  min-width: 0;
  flex-wrap: wrap;
}
.card-head-actions {
  display: flex;
  gap: 6px;
  align-items: center;
  flex-wrap: wrap;
}
.card-title {
  font-family: var(--font-display);
  font-size: 16px;
  font-weight: 700;
  letter-spacing: -0.02em;
}
.card-sub {
  font-size: 11.8px;
  color: var(--ink-2);
}

.pill {
  min-height: 23px;
  padding: 2px 9px;
  border-radius: 999px;
  display: inline-flex;
  align-items: center;
  gap: 5px;
  font-size: 11px;
  font-weight: 600;
  white-space: nowrap;
  max-width: 100%;
  background: var(--surface-high);
  color: var(--ink-2);
}
.pill.pos { color: var(--pos); background: var(--pos-tonal); }
.pill.neg { color: var(--neg); background: var(--neg-tonal); }
.pill.info { color: var(--info); background: var(--info-tonal); }
.pill.warn { color: var(--warn); background: var(--warn-tonal); }
.pill.gold { color: var(--gold); background: var(--gold-tonal); }

.expand-hint {
  font-size: 11.4px;
  font-weight: 550;
  color: var(--ink-3);
  padding: 4px 10px;
  border-radius: 999px;
  white-space: nowrap;
  background: var(--surface-low);
}
.expand-hint:hover { color: var(--ink-1); background: var(--surface-highest); }

.tonal-well {
  background: var(--surface-low);
  border-radius: 20px;
  padding: 13px 15px;
  min-width: 0;
}
.tonal-well-compact {
  padding: 10px 13px;
  margin-bottom: 9px;
}
.tonal-well-footer {
  margin-top: auto;
  padding: 11px 14px;
}
.hero-well {
  background: var(--hero-well-bg);
  border: 1px solid var(--hero-well-border);
  border-radius: 22px;
  padding: 14px 16px;
  min-width: 0;
  margin-bottom: 10px;
}
.chart-stage {
  position: relative;
  min-width: 0;
  width: 100%;
}
.chart-stage svg, .responsive-svg {
  width: 100%;
  height: auto;
  display: block;
}
.chart-stage svg { cursor: crosshair; }
.chart-tip {
  position: absolute;
  top: 6px;
  left: 0;
  pointer-events: none;
  padding: 4px 10px;
  border-radius: 999px;
  background: var(--tip-bg);
  border: 1px solid var(--tip-border);
  color: #F4F5F8;
  font-size: 11px;
  font-weight: 650;
  white-space: nowrap;
  box-shadow: 0 8px 20px rgba(0, 0, 0, 0.35);
  opacity: 0;
  transform: translate(-50%, 0);
  transition: opacity 120ms var(--e-std);
  z-index: 10;
}
.chart-tip.show { opacity: 1; }

.section-heading {
  font-size: 12.6px;
  font-weight: 650;
  margin-bottom: 7px;
}
.muted-caption {
  font-size: 11px;
  color: var(--ink-3);
}
.muted-body {
  font-size: 11.8px;
  color: var(--ink-2);
}

/* Empty state block inside cards */
.empty-box {
  background: var(--surface-low);
  border: 1px dashed var(--outline-strong);
  border-radius: 18px;
  padding: 16px 15px;
  display: flex;
  flex-direction: column;
  align-items: flex-start;
  gap: 8px;
  min-width: 0;
  margin-bottom: 9px;
}
.empty-box-title {
  font-size: 13px;
  font-weight: 650;
  color: var(--ink-1);
}
.empty-box-sub {
  font-size: 11.8px;
  color: var(--ink-2);
  line-height: 1.45;
}

/* Signal cadence equalizer bars */
.cadence-eq {
  display: inline-flex;
  align-items: flex-end;
  gap: 2px;
  height: 12px;
  flex-shrink: 0;
}
.cadence-eq i {
  display: block;
  width: 2.5px;
  border-radius: 99px;
  background: var(--info);
  animation: eqBeat 1.25s ease-in-out infinite;
}
.cadence-eq i:nth-child(1) { height: 5px; animation-delay: 0s; }
.cadence-eq i:nth-child(2) { height: 10px; animation-delay: 0.18s; }
.cadence-eq i:nth-child(3) { height: 7px; animation-delay: 0.34s; }
.cadence-eq i:nth-child(4) { height: 12px; animation-delay: 0.52s; }
.cadence-eq i:nth-child(5) { height: 6px; animation-delay: 0.68s; }
html[data-paused="1"] .cadence-eq i { animation-play-state: paused; opacity: 0.5; }

/* Grouped Stacked Lists */
.grp-list {
  display: flex;
  flex-direction: column;
  gap: 4px;
  min-width: 0;
}
.grp-item {
  background: var(--surface-high);
  border-radius: 10px;
  padding: 10px 13px;
  min-width: 0;
  transition: background var(--dur-fast-effects) var(--spring-fast-effects);
}
.grp-item:first-child { border-radius: 18px 18px 10px 10px; }
.grp-item:last-child { border-radius: 10px 10px 18px 18px; }
.grp-item:only-child { border-radius: 18px; }
.grp-item-tight { padding: 8px 11px; }
.grp-item-warn {
  background: var(--warn-tonal);
  border: 1px solid var(--warn-border);
}
.grp-item-col {
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.mini-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  flex-wrap: wrap;
  min-width: 0;
}
.mini-row-top {
  align-items: flex-start;
}
.row-left {
  min-width: 0;
  flex: 1 1 150px;
}
.row-actions {
  display: flex;
  align-items: center;
  gap: 6px;
  flex-wrap: wrap;
}

/* ── Portfolio Card ── */
.pf-hero {
  display: grid;
  grid-template-columns: minmax(0, 1fr) minmax(0, 248px);
  gap: 14px;
  align-items: center;
}
.pf-hero-head {
  display: flex;
  align-items: baseline;
  gap: 9px;
  flex-wrap: wrap;
  min-width: 0;
}
.pf-val {
  font-family: var(--font-display);
  font-size: clamp(28px, 7cqw, 42px);
  font-weight: 780;
  letter-spacing: -0.04em;
  line-height: 1.04;
  overflow-wrap: anywhere;
}
.pf-val .sub { font-size: 0.56em; color: var(--ink-2); font-weight: 620; }
.pf-kpis {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(min(100%, 108px), 1fr));
  gap: 8px 12px;
  margin-top: 9px;
}
.kpi-k { font-size: 11px; color: var(--ink-3); }
.kpi-v {
  font-family: var(--font-display);
  font-size: 14.2px;
  font-weight: 650;
  overflow-wrap: anywhere;
}
.kpi-v.pos { color: var(--pos); }
.kpi-v.neg { color: var(--neg); }
.kpi-v.warn { color: var(--warn); }
.kpi-v.gold { color: var(--gold); }

.pf-hist-row {
  display: flex;
  align-items: center;
  gap: 10px;
  margin-top: 9px;
  flex-wrap: wrap;
  min-width: 0;
}
.pf-7d-svg {
  width: 100%;
  max-width: 180px;
  height: 34px;
  flex: 1 1 110px;
}
.pf-chart-col { min-width: 0; }
.pf-chart-head {
  display: flex;
  justify-content: space-between;
  gap: 6px;
  font-size: 10.5px;
  color: var(--ink-3);
  margin-bottom: 4px;
  flex-wrap: wrap;
}

.flow-alert-bar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  padding: 9px 12px;
  border-radius: 16px;
  background: var(--warn-tonal);
  border: 1px solid var(--warn-border);
  margin-bottom: 10px;
  flex-wrap: wrap;
  min-width: 0;
}
.flow-alert-copy {
  font-size: 11.6px;
  min-width: 0;
  flex: 1 1 180px;
}

.pf-alloc-footer { margin-top: auto; min-width: 0; }
.alloc-bar {
  height: 10px;
  border-radius: 999px;
  background: var(--surface-low);
  display: flex;
  gap: 3px;
  overflow: hidden;
  margin-bottom: 9px;
}
.seg-coins { background: var(--ch-info); border-radius: 999px 4px 4px 999px; }
.seg-ready { background: var(--ch-pos); border-radius: 4px; }
.seg-reserve { background: var(--ch-warn); border-radius: 4px 999px 999px 4px; opacity: 0.92; }

.alloc-grid {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(min(100%, 88px), 1fr));
  gap: 7px;
}
.alloc-card {
  background: var(--surface-high);
  border-radius: 16px;
  padding: 8px 10px;
  display: flex;
  align-items: center;
  gap: 8px;
  min-width: 0;
}
.alloc-card-copy { min-width: 0; }
.alloc-val {
  font-weight: 700;
  font-size: 12.8px;
  overflow-wrap: anywhere;
}
.ring-mini {
  position: relative;
  width: 34px;
  height: 34px;
  flex-shrink: 0;
}
.ring-mini span {
  position: absolute;
  inset: 0;
  display: flex;
  align-items: center;
  justify-content: center;
  font-size: 8.5px;
  font-weight: 700;
}

.exp-toolbar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  margin-bottom: 11px;
  flex-wrap: wrap;
  min-width: 0;
}
.exp-hero-row {
  display: flex;
  align-items: baseline;
  gap: 9px;
  flex-wrap: wrap;
  min-width: 0;
}
.exp-hero-val {
  font-size: clamp(21px, 4.5cqw, 28px);
  font-weight: 700;
}
.exp-col-stack {
  display: flex;
  flex-direction: column;
  gap: 10px;
  min-width: 0;
}

/* ── Live Activity ── */
.live-console {
  background: var(--surface-high);
  border: 1px solid var(--info-border);
  border-radius: 20px;
  padding: 12px 14px;
  margin-bottom: 9px;
  min-width: 0;
}
.lc-meta {
  display: flex;
  justify-content: space-between;
  align-items: center;
  font-size: 11px;
  color: var(--info);
  font-weight: 600;
  margin-bottom: 5px;
  gap: 8px;
  flex-wrap: wrap;
}
.lc-meta-left {
  display: inline-flex;
  align-items: center;
  gap: 7px;
  min-width: 0;
}
.lc-headline {
  font-family: var(--font-display);
  font-size: 13.8px;
  font-weight: 650;
  line-height: 1.35;
  margin-bottom: 7px;
  overflow-wrap: anywhere;
}
.driver-strip {
  display: flex;
  gap: 5px;
  flex-wrap: wrap;
  margin-bottom: 8px;
}
.drv-chip {
  font-size: 10.5px;
  padding: 2px 8px;
  border-radius: 999px;
  background: var(--surface-low);
  color: var(--ink-2);
  font-variant-numeric: tabular-nums;
}
.drv-chip.pos { color: var(--pos); background: var(--pos-tonal); }
.drv-chip.neg { color: var(--neg); background: var(--neg-tonal); }
.fc-gauge-wrap {
  display: grid;
  grid-template-columns: auto minmax(0, 1fr) auto auto;
  gap: 7px;
  align-items: center;
  font-size: 10.4px;
  color: var(--ink-3);
  min-width: 0;
}

.feed-item {
  display: grid;
  grid-template-columns: 50px 22px minmax(0, 1fr) auto;
  gap: 8px;
  align-items: center;
}
.feed-body { min-width: 0; overflow: hidden; }
.feed-time { font-size: 10.5px; color: var(--ink-3); font-variant-numeric: tabular-nums; }
.feed-title { font-size: 12px; font-weight: 600; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
.feed-sub { font-size: 11px; color: var(--ink-2); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }

/* ── Holdings ── */
.coin-ic { width: 30px; height: 30px; border-radius: 50%; object-fit: contain; flex-shrink: 0; }
.coin-ic-lg { width: 36px; height: 36px; border-radius: 50%; object-fit: contain; flex-shrink: 0; }
.coin-ic-sm { width: 21px; height: 21px; border-radius: 50%; object-fit: contain; flex-shrink: 0; }
.hold-btn { width: 100%; text-align: left; }
.hb-top {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: 10px;
  margin-bottom: 8px;
  flex-wrap: wrap;
}
.hb-right { text-align: right; margin-left: auto; }
.coin-id {
  display: flex;
  align-items: center;
  gap: 9px;
  min-width: 0;
}
.corridor-row {
  display: grid;
  grid-template-columns: minmax(0, 1fr) 104px;
  gap: 12px;
  align-items: center;
}
.corridor-main { min-width: 0; }
.corridor-spark { min-width: 0; width: 100%; max-width: 108px; }
.corridor-labels {
  display: flex;
  justify-content: space-between;
  gap: 6px;
  font-size: 10.4px;
  color: var(--ink-3);
  margin-bottom: 4px;
  flex-wrap: wrap;
}
.corridor-track {
  position: relative;
  height: 8px;
  border-radius: 999px;
  background: var(--surface-low);
}
.corridor-fill {
  position: absolute;
  top: 0;
  bottom: 0;
  border-radius: 999px;
  background: linear-gradient(90deg, var(--ch-warn), var(--ch-info), var(--ch-pos));
  opacity: 0.82;
}
.corridor-pin {
  position: absolute;
  top: 50%;
  width: 12px;
  height: 12px;
  border-radius: 50%;
  transform: translate(-50%, -50%);
  background: var(--ink-1);
  border: 2.5px solid var(--ch-info);
}

/* ── Coins & Responsive Data Tables ── */
.coins-bar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  margin-bottom: 8px;
  flex-wrap: wrap;
  min-width: 0;
}
.search-inp {
  height: 30px;
  flex: 1 1 128px;
  min-width: 0;
  max-width: 185px;
  padding: 0 11px;
  border-radius: 999px;
  border: 1px solid var(--outline);
  background: var(--surface-high);
  color: var(--ink-1);
  font-size: 11.6px;
}
.search-inp::placeholder { color: var(--ink-3); }

.table-wrap { min-width: 0; width: 100%; }
.data-table { width: 100%; border-collapse: collapse; table-layout: auto; }
.data-table th {
  font-size: 10.6px;
  font-weight: 600;
  color: var(--ink-3);
  text-align: left;
  padding: 2px 6px 6px;
  border-bottom: 1px solid var(--outline);
}
.data-table th.r, .data-table td.r { text-align: right; }
.data-table td {
  padding: 5px 6px;
  border-bottom: 1px solid var(--outline);
  vertical-align: middle;
  min-width: 0;
}
.data-table tr:last-child td { border-bottom: 0; }
.c-row { cursor: pointer; }
.c-row:hover { background: var(--surface-high); }
.coin-cell-wrap {
  display: flex;
  align-items: center;
  gap: 7px;
  min-width: 0;
}
.coin-cell-text { min-width: 0; }
.coin-cell-name { font-weight: 600; font-size: 12.2px; }
.coin-cell-sub { font-size: 10.3px; color: var(--ink-3); overflow-wrap: anywhere; }
.sig-meter {
  width: 54px;
  height: 6px;
  border-radius: 999px;
  background: var(--surface-low);
  overflow: hidden;
  display: inline-block;
  vertical-align: middle;
}
.sig-fill { display: block; height: 100%; border-radius: 999px; }
.spark-cell-svg { width: 56px; height: 22px; margin-left: auto; }

/* ── Learning, Trades, Statements, Zakat ── */
.pat-row { margin-bottom: 7px; }
.pat-row:last-child { margin-bottom: 0; }
.pat-head {
  display: flex;
  justify-content: space-between;
  font-size: 11.2px;
  margin-bottom: 3px;
  gap: 6px;
  flex-wrap: wrap;
}
.pat-track { height: 6px; border-radius: 999px; background: var(--surface-low); overflow: hidden; }
.pat-fill { height: 100%; border-radius: 999px; }

.arc-row {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(min(100%, 86px), 1fr));
  gap: 7px;
  margin-bottom: 9px;
}
.arc-card {
  background: var(--surface-high);
  border-radius: 16px;
  padding: 8px 6px 7px;
  display: flex;
  flex-direction: column;
  align-items: center;
  text-align: center;
  min-width: 0;
}
.arc-val { font-family: var(--font-display); font-size: 12px; font-weight: 700; }
.arc-lbl { font-size: 10.1px; color: var(--ink-3); }

.stmt-kpis, .zakat-kpis, .kv-2 {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(min(100%, 130px), 1fr));
  gap: 7px;
}
.stmt-kpis { margin-bottom: 9px; }
.kv-2 { margin-top: 9px; }
.kv-2-flush { margin-top: 0; }
.stmt-kpi, .kv-b {
  background: var(--surface-high);
  border-radius: 15px;
  padding: 9px 11px;
  min-width: 0;
}
.dl-btn {
  min-height: 25px;
  padding: 2px 9px;
  border-radius: 999px;
  font-size: 10.6px;
  font-weight: 650;
  background: var(--surface-low);
  color: var(--ink-1);
  transition: background 140ms var(--e-std), color 140ms var(--e-std);
}
.dl-btn:hover { background: var(--info-tonal); color: var(--info); }

.exp-3col {
  display: grid;
  grid-template-columns: minmax(0, 1.3fr) minmax(0, 1fr) minmax(0, 1fr);
  gap: 13px;
  align-items: start;
}
.exp-pf-grid {
  display: grid;
  grid-template-columns: minmax(0, 1.6fr) minmax(0, 1fr);
  gap: 13px;
  align-items: start;
}

.zakat-hero {
  display: grid;
  grid-template-columns: 104px minmax(0, 1fr);
  gap: 14px;
  align-items: center;
}
.hawl-ring-wrap {
  position: relative;
  width: 104px;
  height: 104px;
  flex-shrink: 0;
}
.hawl-ring-center {
  position: absolute;
  inset: 0;
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  text-align: center;
  line-height: 1.08;
}
.hawl-days-num {
  font-size: 20px;
  font-weight: 750;
}
.zakat-note {
  font-size: 11.4px;
  color: var(--ink-2);
  background: var(--surface-high);
  border-radius: 16px;
  padding: 9px 12px;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  flex-wrap: wrap;
  margin-top: auto;
}
.zakat-note.preview {
  background: var(--warn-tonal);
  border: 1px solid var(--warn-border);
  color: var(--ink-1);
}

/* ── Account (Settings) View ── */
.settings-wrap {
  max-width: 980px;
  margin: 4px auto 0;
  display: flex;
  flex-direction: column;
  gap: 13px;
}
.settings-top-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  flex-wrap: wrap;
}
.settings-title {
  font-size: clamp(22px, 4vw, 26px);
  font-weight: 700;
  letter-spacing: -0.025em;
}
.brand-head-left {
  display: flex;
  align-items: center;
  gap: 11px;
  min-width: 0;
}
.exchange-logo {
  width: 32px;
  height: 32px;
  border-radius: 9px;
  object-fit: contain;
  flex-shrink: 0;
}
.tg-icon-box {
  width: 32px;
  height: 32px;
  border-radius: 10px;
  background: var(--info-tonal);
  color: var(--info);
  display: flex;
  align-items: center;
  justify-content: center;
  flex-shrink: 0;
}
.form-grid-2 {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(min(100%, 250px), 1fr));
  gap: 12px;
  margin-bottom: 12px;
}
.field-wrap { min-width: 0; }
.field-label {
  display: block;
  font-size: 11.6px;
  font-weight: 600;
  color: var(--ink-2);
  margin-bottom: 5px;
}
.field-input {
  width: 100%;
  min-width: 0;
  height: 38px;
  padding: 0 13px;
  border-radius: 13px;
  border: 1px solid var(--outline);
  background: var(--surface-high);
  color: var(--ink-1);
  font-size: 13px;
}
.field-input::placeholder { color: var(--ink-3); }
.field-input:focus { border-color: var(--info); }

.cal-box {
  background: var(--surface-low);
  border: 1px solid var(--outline);
  border-radius: 16px;
  padding: 10px 13px;
  margin-bottom: 12px;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  flex-wrap: wrap;
}
.cal-box-main { min-width: 0; flex: 1 1 220px; }
.cal-box-title {
  font-size: 12.2px;
  font-weight: 650;
  display: flex;
  align-items: center;
  gap: 7px;
  flex-wrap: wrap;
}
.cal-box-sub {
  font-size: 11.3px;
  color: var(--ink-2);
  margin-top: 2px;
}

.ip-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  margin-bottom: 10px;
  flex-wrap: wrap;
}
.ip-display {
  font-size: clamp(20px, 4.5vw, 27px);
  font-weight: 700;
  overflow-wrap: anywhere;
}

.upd-progress-track {
  width: 100%;
  height: 6px;
  border-radius: 999px;
  background: var(--surface-low);
  overflow: hidden;
}
.upd-progress-bar {
  height: 100%;
  width: 0%;
  background: var(--ch-pos);
  transition: width 180ms var(--e-std);
}
.upd-notes-text {
  font-size: 11.2px;
  color: var(--ink-2);
  line-height: 1.45;
}

.switch {
  width: 46px;
  height: 26px;
  border-radius: 999px;
  background: var(--surface-low);
  border: 1.5px solid var(--outline-strong);
  position: relative;
  flex-shrink: 0;
  transition: background var(--dur-fast-effects) var(--spring-fast-effects), border-color var(--dur-fast-effects) var(--spring-fast-effects);
}
.switch::after {
  content: '';
  position: absolute;
  top: 50%;
  left: 4px;
  width: 15px;
  height: 15px;
  border-radius: 999px;
  background: var(--ink-2);
  transform: translateY(-50%);
  display: flex;
  align-items: center;
  justify-content: center;
  transition:
    transform var(--dur-fast-spatial) var(--spring-fast-spatial),
    width var(--dur-fast-spatial) var(--spring-fast-spatial),
    height var(--dur-fast-spatial) var(--spring-fast-spatial),
    background var(--dur-fast-effects) var(--spring-fast-effects);
}
.switch[data-on="1"] { background: var(--pos); border-color: var(--pos); }
.switch[data-on="1"]::after {
  content: '\2713';
  font-size: 10.5px;
  font-weight: 800;
  color: #052E1E;
  width: 19px;
  height: 19px;
  background: #FFFFFF;
  transform: translate(18px, -50%);
}

/* ── Custom Themed Modal (Live Order Activation Gate) ── */
.modal-backdrop {
  position: fixed;
  inset: 0;
  z-index: 120;
  background: var(--backdrop);
  backdrop-filter: blur(8px);
  -webkit-backdrop-filter: blur(8px);
  padding: 16px;
  display: flex;
  align-items: center;
  justify-content: center;
}
.modal-card {
  width: min(100%, 440px);
  background: var(--surface);
  border: 1px solid var(--outline-strong);
  border-radius: 26px;
  padding: 20px;
  box-shadow: 0 20px 48px rgba(0, 0, 0, 0.45);
  display: flex;
  flex-direction: column;
  gap: 12px;
}
.modal-title {
  font-family: var(--font-display);
  font-size: 18px;
  font-weight: 700;
}
.modal-body {
  font-size: 12.6px;
  color: var(--ink-2);
  line-height: 1.48;
}
.modal-actions {
  display: grid;
  grid-template-columns: 1fr 1fr;
  gap: 10px;
  align-items: start;
  margin-top: 4px;
}

.toast {
  position: fixed;
  right: 16px;
  bottom: 16px;
  max-width: calc(100vw - 32px);
  z-index: 130;
  padding: 10px 16px;
  border-radius: 18px;
  background: var(--surface-highest);
  border: 1px solid var(--pos-border);
  font-size: 12.2px;
  font-weight: 600;
  box-shadow: 0 14px 34px rgba(0, 0, 0, 0.45);
  opacity: 0;
  pointer-events: none;
  transform: translateY(8px);
  transition: opacity 170ms var(--e-std), transform 170ms var(--e-std);
  overflow-wrap: anywhere;
}
.toast.show { opacity: 1; transform: translateY(0); }

/* ── Container Queries (Placed After Base Rules) ── */
@container (max-width: 540px) {
  .pf-hero { grid-template-columns: minmax(0, 1fr); }
  .corridor-row { grid-template-columns: minmax(0, 1fr); }
  .corridor-spark { display: none; }
  .hide-narrow-col, .feed-pill-end, .expand-hint { display: none; }
  .feed-item { grid-template-columns: 46px 20px minmax(0, 1fr); }
}

@container (max-width: 450px) {
  .zakat-hero { grid-template-columns: minmax(0, 1fr); }
  .hawl-ring-wrap { width: 88px; height: 88px; margin: 0 auto; }
  .alloc-card { flex-direction: column; text-align: center; gap: 4px; padding: 8px 6px; }
  .search-inp { max-width: 100%; flex-basis: 100%; }
}

@container (max-width: 820px) {
  .exp-3col, .exp-pf-grid { grid-template-columns: minmax(0, 1fr); }
}

/* ── Viewport Media Queries (Placed Physically After All Base Rules) ── */
@media (max-width: 1140px) {
  .ticker-chip, .theme-label { display: none; }
  .bento-grid {
    grid-template-columns: repeat(2, minmax(0, 1fr));
  }
  .card[data-col-span] {
    grid-column: span 1;
  }
  .card[data-expanded="1"],
  .card[data-col-span="12"],
  .bento-grid[data-compact-odd="1"] .card[data-first-compact="1"] {
    grid-column: 1 / -1;
  }
  .exp-3col, .exp-pf-grid {
    grid-template-columns: minmax(0, 1fr);
  }
}

@media (max-width: 880px) {
  .topbar {
    border-radius: 22px;
    padding: 8px 12px;
  }
}

@media (max-width: 720px) {
  .topbar-shell, .stage {
    padding-left: 12px;
    padding-right: 12px;
  }
  .bento-grid {
    grid-template-columns: minmax(0, 1fr);
    gap: 11px;
  }
  .card,
  #card-portfolio,
  #card-activity,
  .card[data-col-span],
  .card[data-expanded="1"] {
    grid-column: 1 / -1 !important;
    border-radius: 22px;
    padding: 14px 15px;
  }
  /* Responsive stacked cards for wide 6-column drawers (< 720px) */
  .resp-table thead { display: none; }
  .resp-table, .resp-table tbody { display: block; width: 100%; }
  .resp-table tr {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 6px 10px;
    padding: 10px 12px;
    margin-bottom: 6px;
    border-radius: 14px;
    background: var(--surface-high);
  }
  .resp-table tr:last-child { margin-bottom: 0; }
  .resp-table td, .resp-table td.r {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    text-align: left;
    padding: 0;
    border: 0;
    min-width: 0;
    overflow-wrap: anywhere;
  }
  .resp-table td.span-full {
    grid-column: 1 / -1;
  }
  .resp-table td[data-label]::before {
    content: attr(data-label);
    font-size: 10px;
    font-weight: 600;
    color: var(--ink-3);
    margin-bottom: 1px;
  }
}

@media (max-width: 520px) {
  .hide-xs { display: none; }
  .modal-actions { grid-template-columns: minmax(0, 1fr); }
}
"""


HTML_BODY_TEMPLATE = r"""
<div class="topbar-shell">
  <header class="topbar">
    <div class="tb-left">
      <div class="brand-wrap">
        <img class="brand-logo" src="__BRAND_LOGO_URI__" alt="SBTA">
        <span class="brand-name">SBTA</span>
      </div>
      <button class="tonal-chip venue status-unconnected" id="top-venue-btn" title="Open Account and Exchange Keys">
        <span class="status-dot"></span>
        <span id="top-venue-lbl">No API Key</span>
      </button>
      <div class="ticker-chip">
        <span class="pulse-dot"></span>
        <span class="num" id="top-ticker-lbl">Spot · Syncing quotes</span>
      </div>
    </div>

    <div class="tb-right">
      <button class="btn btn-tonal-pos" id="btn-toggle-pause">
        <svg id="power-ico" width="12" height="12" viewBox="0 0 24 24" fill="currentColor"><polygon points="6,4 20,12 6,20"/></svg>
        <span id="power-lbl">Connect Key to Activate</span>
      </button>
      <button class="btn" id="blur-btn" aria-label="Toggle balance privacy blur">
        <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M2 12s3.5-7 10-7 10 7 10 7-3.5 7-10 7S2 12 2 12z"/><circle cx="12" cy="12" r="3"/></svg>
        <span class="hide-xs" id="blur-lbl">Hide</span>
      </button>
      <div class="conn-group" role="group" aria-label="Appearance">
        <button class="conn-btn" data-theme-set="light" data-on="0" aria-label="Light theme">
          <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.1"><circle cx="12" cy="12" r="4"/><path d="M12 2v2m0 16v2M4.93 4.93l1.41 1.41m11.32 11.32l1.41 1.41M2 12h2m16 0h2"/></svg>
          <span class="theme-label">Light</span>
        </button>
        <button class="conn-btn" data-theme-set="dark" data-on="1" aria-label="Dark theme">
          <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.1"><path d="M21 12.79A9 9 0 1111.21 3 7 7 0 0021 12.79z"/></svg>
          <span class="theme-label">Dark</span>
        </button>
        <button class="conn-btn" data-theme-set="auto" data-on="0" aria-label="Auto theme">
          <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.1"><rect x="3" y="4" width="18" height="12" rx="2"/><path d="M8 20h8M12 16v4"/></svg>
          <span class="theme-label">Auto</span>
        </button>
      </div>
      <button class="btn btn-tonal-info btn-open-settings" id="open-settings-btn">
        <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><circle cx="12" cy="12" r="3"/><path d="M19.4 15a1.65 1.65 0 00.33 1.82l.06.06a2 2 0 11-2.83 2.83l-.06-.06a1.65 1.65 0 00-1.82-.33 1.65 1.65 0 00-1 1.51V21a2 2 0 11-4 0v-.09a1.65 1.65 0 00-1-1.51 1.65 1.65 0 00-1.82.33l-.06.06a2 2 0 11-2.83-2.83l.06-.06a1.65 1.65 0 00.33-1.82 1.65 1.65 0 00-1.51-1H3a2 2 0 110-4h.09a1.65 1.65 0 001.51-1 1.65 1.65 0 00-.33-1.82l-.06-.06a2 2 0 112.83-2.83l.06.06a1.65 1.65 0 001.82.33H9a1.65 1.65 0 001-1.51V3a2 2 0 114 0v.09a1.65 1.65 0 001 1.51 1.65 1.65 0 001.82-.33l.06-.06a2 2 0 112.83 2.83l-.06.06a1.65 1.65 0 00-.33 1.82V9a1.65 1.65 0 001.51 1H21a2 2 0 110 4h-.09a1.65 1.65 0 00-1.51 1z"/></svg>
        <span>Account</span>
      </button>
      <button class="btn btn-filled btn-back-ov" id="back-overview-btn">&larr; Overview</button>
    </div>
  </header>
</div>

<main class="stage">
  <!-- ═══════════════════════ OVERVIEW (8 CARDS + TOGGLEABLE ZAKAT) ═══════════════════════ -->
  <div class="view-panel view-overview">

    <section class="connect-banner" id="empty-connect-banner">
      <div class="connect-banner-copy">
        <div class="connect-banner-title">Connect your Binance API key to sync balances and calibrate</div>
        <div class="connect-banner-sub">Paste your Spot Testnet or Official Binance Live API key under Account to sync real Spot balances and run initial candle calibration.</div>
      </div>
      <div class="connect-banner-actions">
        <button class="btn btn-filled" id="btn-banner-connect">Connect API Key</button>
      </div>
    </section>

    <div class="bento-grid" id="bento-grid" data-compact-odd="0">

      <!-- 1. PORTFOLIO -->
      <section class="card" id="card-portfolio" data-card="portfolio" data-col-span="7">
        <div class="card-head" data-toggle-card="portfolio">
          <div class="card-title-row">
            <h2 class="card-title">Portfolio</h2>
            <span class="pill pos">Spot Halal</span>
          </div>
          <div class="card-head-actions">
            <span class="expand-hint">Expand &#8599;</span>
            <button class="btn btn-sm collapse-btn" data-close-card="portfolio">Collapse &times;</button>
          </div>
        </div>

        <div class="compact-body">
          <div class="hero-well">
            <div class="pf-hero">
              <div>
                <div class="pf-hero-head">
                  <span class="pf-val num blur-sensitive" id="pf-hero-val"><span class="sub">$</span>0<span class="sub">.00</span></span>
                  <span class="pill num blur-sensitive" id="pf-return-pill">0.00%</span>
                </div>
                <div class="pf-kpis">
                  <div><div class="kpi-k">Spot Cash</div><div class="kpi-v num blur-sensitive" id="pf-cash-val">$0.00</div></div>
                  <div><div class="kpi-k">Trading Profit</div><div class="kpi-v num blur-sensitive" id="pf-profit-val">$0.00</div></div>
                  <div><div class="kpi-k">Net Capital</div><div class="kpi-v num blur-sensitive" id="pf-net-cap">$0.00</div></div>
                </div>
                <div class="pf-hist-row">
                  <span class="muted-caption">Recent P&amp;L</span>
                  <svg class="pf-7d-svg" id="pf-7d-bars" viewBox="0 0 180 34"></svg>
                </div>
              </div>
              <div class="pf-chart-col">
                <div class="pf-chart-head">
                  <span>Equity Curve</span>
                  <span class="num" id="pf-chart-pct">0.00%</span>
                </div>
                <div class="chart-stage" id="wrap-pf-mini">
                  <svg id="pf-mini-svg" viewBox="0 0 262 104"></svg>
                  <div class="chart-tip num" id="tip-pf-mini"></div>
                </div>
              </div>
            </div>
          </div>

          <div class="flow-alert-bar" id="pf-flow-alert" hidden>
            <div class="flow-alert-copy" id="pf-flow-copy">
              Unmatched Spot balance change detected. Trading profit remains protected.
            </div>
            <div class="conn-group xs">
              <button class="conn-btn" data-resolve-flow="transfer">Personal Transfer</button>
              <button class="conn-btn" data-resolve-flow="fee">Exchange Fee</button>
            </div>
          </div>

          <div class="pf-alloc-footer">
            <div class="alloc-bar">
              <div class="seg-coins" id="alloc-seg-coins" style="width:0%"></div>
              <div class="seg-ready" id="alloc-seg-ready" style="width:0%"></div>
              <div class="seg-reserve" id="alloc-seg-reserve" style="width:0%"></div>
            </div>
            <div class="alloc-grid">
              <div class="alloc-card">
                <div class="ring-mini">
                  <svg width="34" height="34" viewBox="0 0 36 36">
                    <circle cx="18" cy="18" r="14" fill="none" stroke="var(--surface-low)" stroke-width="3.5"/>
                    <circle id="ring-coins-arc" cx="18" cy="18" r="14" fill="none" stroke="var(--ch-info)" stroke-width="3.5" stroke-dasharray="88" stroke-dashoffset="88" stroke-linecap="round" transform="rotate(-90 18 18)"/>
                  </svg>
                  <span id="ring-coins-pct">0%</span>
                </div>
                <div class="alloc-card-copy">
                  <div class="muted-caption">In Coins</div>
                  <div class="num blur-sensitive alloc-val" id="alloc-coins-val">$0.00</div>
                </div>
              </div>
              <div class="alloc-card">
                <div class="ring-mini">
                  <svg width="34" height="34" viewBox="0 0 36 36">
                    <circle cx="18" cy="18" r="14" fill="none" stroke="var(--surface-low)" stroke-width="3.5"/>
                    <circle id="ring-ready-arc" cx="18" cy="18" r="14" fill="none" stroke="var(--ch-pos)" stroke-width="3.5" stroke-dasharray="88" stroke-dashoffset="88" stroke-linecap="round" transform="rotate(-90 18 18)"/>
                  </svg>
                  <span id="ring-ready-pct">0%</span>
                </div>
                <div class="alloc-card-copy">
                  <div class="muted-caption">Ready Cash</div>
                  <div class="num blur-sensitive alloc-val" id="alloc-ready-val">$0.00</div>
                </div>
              </div>
              <div class="alloc-card">
                <div class="ring-mini">
                  <svg width="34" height="34" viewBox="0 0 36 36">
                    <circle cx="18" cy="18" r="14" fill="none" stroke="var(--surface-low)" stroke-width="3.5"/>
                    <circle id="ring-res-arc" cx="18" cy="18" r="14" fill="none" stroke="var(--ch-warn)" stroke-width="3.5" stroke-dasharray="88" stroke-dashoffset="88" stroke-linecap="round" transform="rotate(-90 18 18)"/>
                  </svg>
                  <span id="ring-res-pct">0%</span>
                </div>
                <div class="alloc-card-copy">
                  <div class="muted-caption">Reserved</div>
                  <div class="num blur-sensitive alloc-val" id="alloc-res-val">$0.00</div>
                </div>
              </div>
            </div>
          </div>
        </div>

        <div class="expand-drawer" id="expand-portfolio">
          <div class="exp-pf-grid">
            <div class="tonal-well">
              <div class="exp-toolbar">
                <div class="exp-hero-row">
                  <span class="display blur-sensitive exp-hero-val" id="pf-exp-val">$0.00</span>
                  <span class="pill num" id="pf-exp-ret-pill">Portfolio 0.00%</span>
                  <span class="pill num" id="pf-exp-btc-pill">BTC 0.00%</span>
                </div>
                <div class="conn-group sm" id="pf-tf-pills">
                  <button class="conn-btn" data-tf="1D">1D</button>
                  <button class="conn-btn" data-tf="1W">1W</button>
                  <button class="conn-btn" data-tf="1M" data-on="1">1M</button>
                  <button class="conn-btn" data-tf="3M">3M</button>
                  <button class="conn-btn" data-tf="ALL">All</button>
                </div>
              </div>
              <div class="chart-stage" id="wrap-pf-full">
                <svg id="pf-full-svg" viewBox="0 0 800 220"></svg>
                <div class="chart-tip num" id="tip-pf-full"></div>
              </div>
            </div>
            <div class="exp-col-stack">
              <div class="tonal-well">
                <div class="section-heading">Two-Layer Profit Integrity</div>
                <div class="grp-list">
                  <div class="grp-item mini-row"><span>Gross trading gain</span><strong class="num blur-sensitive" id="pf-exp-gross">$0.00</strong></div>
                  <div class="grp-item mini-row"><span>Fees &amp; spread</span><strong class="num blur-sensitive" id="pf-exp-fees">$0.00</strong></div>
                  <div class="grp-item mini-row"><span><strong>Pure trading profit</strong></span><strong class="num blur-sensitive" id="pf-exp-pure">$0.00</strong></div>
                  <div class="grp-item mini-row"><span>Reconciliation drift</span><strong class="num" id="pf-drift-val">$0.00</strong></div>
                </div>
              </div>
              <div class="tonal-well">
                <div class="section-heading">Period Breakdown</div>
                <svg class="responsive-svg" id="pf-exp-bars" viewBox="0 0 360 86"></svg>
              </div>
            </div>
          </div>
        </div>
      </section>

      <!-- 2. LIVE ACTIVITY -->
      <section class="card" id="card-activity" data-card="activity" data-col-span="5">
        <div class="card-head" data-toggle-card="activity">
          <div class="card-title-row">
            <h2 class="card-title">Live Activity</h2>
            <span class="pill info" id="act-top-pill"><span class="pulse-dot info"></span>Standby</span>
          </div>
          <div class="card-head-actions">
            <span class="expand-hint">Expand &#8599;</span>
            <button class="btn btn-sm collapse-btn" data-close-card="activity">Collapse &times;</button>
          </div>
        </div>

        <div class="compact-body">
          <div class="live-console">
            <div class="lc-meta">
              <span class="lc-meta-left" id="lc-meta-left">
                <span class="cadence-eq" aria-hidden="true"><i></i><i></i><i></i><i></i><i></i></span>
                <span id="lc-scan-lbl">Standby · Passive market scan</span>
              </span>
              <span class="num" id="lc-cal-lbl">Uncalibrated</span>
            </div>
            <div class="lc-headline" id="lc-headline">Connect your Binance API key in Account to sync Spot balances and run initial calibration.</div>
            <div class="driver-strip" id="lc-driver-strip">
              <span class="drv-chip">1x Halal Spot</span>
              <span class="drv-chip">Withdrawals disabled</span>
            </div>
            <div class="fc-gauge-wrap">
              <span class="num">Floor</span>
              <svg class="wavy-track" viewBox="0 0 240 16" preserveAspectRatio="xMidYMid slice" aria-label="Live scan wave">
                <line x1="0" y1="8" x2="240" y2="8" stroke="var(--surface-low)" stroke-width="3" stroke-linecap="round"/>
                <g clip-path="url(#waveClipLive)">
                  <path class="wavy-flow" d="M 0 8 Q 7 2 14 8 T 28 8 T 42 8 T 56 8 T 70 8 T 84 8 T 98 8 T 112 8 T 126 8 T 140 8 T 154 8 T 168 8 T 182 8 T 196 8 T 210 8 T 224 8 T 238 8 T 252 8 T 266 8" fill="none" stroke="var(--ch-info)" stroke-width="2.6" stroke-linecap="round"/>
                </g>
                <defs><clipPath id="waveClipLive"><rect x="40" y="0" width="160" height="16" rx="4"/></clipPath></defs>
                <line x1="120" y1="2" x2="120" y2="14" stroke="var(--outline-strong)" stroke-width="1.5"/>
              </svg>
              <span class="num">Target</span>
              <span class="pill num" id="lc-gauge-pill">Standby</span>
            </div>
          </div>

          <div class="grp-list" id="activity-feed-list"></div>
        </div>

        <div class="expand-drawer" id="expand-activity">
          <div class="exp-toolbar">
            <div class="conn-group sm" id="act-filter-pills">
              <button class="conn-btn" data-af="all" data-on="1">All</button>
              <button class="conn-btn" data-af="hold">Holds</button>
              <button class="conn-btn" data-af="watch">Watches</button>
              <button class="conn-btn" data-af="trade">Trades</button>
            </div>
            <span class="muted-caption">Live Aras telemetry, calibration checkpoints, and verified Spot actions</span>
          </div>
          <div class="tonal-well table-wrap">
            <table class="data-table resp-table" id="act-table">
              <thead><tr><th>Time</th><th>Coin</th><th>Decision &amp; Reason</th><th>Drivers</th><th class="r">Signal</th><th class="r">Status</th></tr></thead>
              <tbody id="act-tbody"></tbody>
            </table>
          </div>
        </div>
      </section>

      <!-- 3. HOLDINGS -->
      <section class="card" id="card-holdings" data-card="holdings" data-col-span="6">
        <div class="card-head" data-toggle-card="holdings">
          <div class="card-title-row">
            <h2 class="card-title">Holdings</h2>
            <span class="pill num blur-sensitive" id="holdings-total-pill">$0.00</span>
            <span class="pill num blur-sensitive" id="holdings-pnl-pill">$0.00</span>
          </div>
          <div class="card-head-actions">
            <span class="expand-hint">Expand &#8599;</span>
            <button class="btn btn-sm collapse-btn" data-close-card="holdings">Collapse &times;</button>
          </div>
        </div>

        <div class="compact-body">
          <div id="holdings-list"></div>
          <div class="tonal-well tonal-well-footer">
            <div class="mini-row">
              <span class="section-heading">Active Hold &amp; Floor Status</span>
              <span class="pill" id="holdings-armed-pill">0 active</span>
            </div>
            <div class="kv-2">
              <div class="kv-b"><div class="kpi-k">Unrealized P&amp;L</div><div class="kpi-v num blur-sensitive" id="hold-kpi-pnl">$0.00</div></div>
              <div class="kv-b"><div class="kpi-k">Portfolio Share</div><div class="kpi-v num" id="hold-kpi-share">0.0% Spot</div></div>
              <div class="kv-b"><div class="kpi-k">Protective Floors</div><div class="kpi-v num" id="hold-kpi-floors">Standby</div></div>
              <div class="kv-b"><div class="kpi-k">Per-Coin Cap</div><div class="kpi-v num" id="hold-kpi-cap">12% max</div></div>
            </div>
          </div>
        </div>

        <div class="expand-drawer" id="expand-holdings"></div>
      </section>

      <!-- 4. COINS -->
      <section class="card" id="card-coins" data-card="coins" data-col-span="6">
        <div class="card-head" data-toggle-card="coins">
          <div class="card-title-row">
            <h2 class="card-title">Coins</h2>
            <span class="pill pos">9 Approved</span>
          </div>
          <div class="card-head-actions">
            <span class="expand-hint">Expand &#8599;</span>
            <button class="btn btn-sm collapse-btn" data-close-card="coins">Collapse &times;</button>
          </div>
        </div>

        <div class="compact-body">
          <div class="coins-bar">
            <div class="conn-group sm" id="coin-filter-pills">
              <button class="conn-btn" data-cf="all" data-on="1" id="cf-all-btn">All 9</button>
              <button class="conn-btn" data-cf="holding" id="cf-held-btn">Held 0</button>
              <button class="conn-btn" data-cf="watching" id="cf-watch-btn">Watch 9</button>
            </div>
            <input class="search-inp" id="coin-search" type="text" placeholder="Filter coins..." aria-label="Filter coins">
          </div>
          <div class="table-wrap">
            <table class="data-table">
              <thead><tr><th>Coin</th><th class="hide-narrow-col">Readiness</th><th class="r hide-narrow-col">24h</th><th class="r">Price</th></tr></thead>
              <tbody id="coins-tbody"></tbody>
            </table>
          </div>
        </div>

        <div class="expand-drawer" id="expand-coins"></div>
      </section>

      <!-- 5. ARAS LEARNING -->
      <section class="card" id="card-learning" data-card="learning" data-col-span="4">
        <div class="card-head" data-toggle-card="learning">
          <div class="card-title-row">
            <h2 class="card-title">Aras Learning</h2>
            <span class="pill num" id="learn-top-pill">Uncalibrated</span>
          </div>
          <div class="card-head-actions">
            <span class="expand-hint">Expand &#8599;</span>
            <button class="btn btn-sm collapse-btn" data-close-card="learning">Collapse &times;</button>
          </div>
        </div>

        <div class="compact-body">
          <div class="tonal-well tonal-well-compact">
            <div class="pf-chart-head">
              <span id="learn-status-lbl">Calibration status</span>
              <span class="num" id="learn-bars-lbl">0 bars</span>
            </div>
            <div class="chart-stage" id="wrap-learn-mini">
              <svg id="learn-mini-svg" viewBox="0 0 320 82"></svg>
              <div class="chart-tip num" id="tip-learn-mini"></div>
            </div>
          </div>
          <div class="pat-row">
            <div class="pat-head"><span>Candle Calibration</span><strong class="num" id="pat-cal-val">0%</strong></div>
            <div class="pat-track"><div class="pat-fill" id="pat-cal-fill" style="width:0%;background:var(--ch-pos);"></div></div>
          </div>
          <div class="pat-row">
            <div class="pat-head"><span>Cash Reserve Target</span><strong class="num" id="pat-res-val">20%</strong></div>
            <div class="pat-track"><div class="pat-fill" id="pat-res-fill" style="width:20%;background:var(--ch-info);"></div></div>
          </div>
          <div class="pat-row">
            <div class="pat-head"><span>Per-Coin Allocation Cap</span><strong class="num" id="pat-cap-val">12%</strong></div>
            <div class="pat-track"><div class="pat-fill" id="pat-cap-fill" style="width:12%;background:var(--ch-gold);"></div></div>
          </div>
        </div>

        <div class="expand-drawer" id="expand-learning">
          <div class="exp-3col">
            <div class="tonal-well">
              <div class="section-heading" id="learn-exp-heading">Online Calibration &amp; Pattern Memory</div>
              <div class="chart-stage" id="wrap-learn-full">
                <svg id="learn-full-svg" viewBox="0 0 430 160"></svg>
                <div class="chart-tip num" id="tip-learn-full"></div>
              </div>
              <div class="kv-2">
                <div class="kv-b"><div class="kpi-k">Status</div><div class="kpi-v num" id="learn-kv-status">Uncalibrated</div></div>
                <div class="kv-b"><div class="kpi-k">Bars Processed</div><div class="kpi-v num" id="learn-kv-bars">0</div></div>
                <div class="kv-b"><div class="kpi-k">Active Patterns</div><div class="kpi-v num" id="learn-kv-atoms">0</div></div>
                <div class="kv-b"><div class="kpi-k">Matured Outcomes</div><div class="kpi-v num" id="learn-kv-outcomes">0</div></div>
              </div>
            </div>
            <div class="tonal-well">
              <div class="section-heading">Risk &amp; Sizing Guardrails</div>
              <div class="grp-list">
                <div class="grp-item mini-row"><div class="row-left"><strong>Spot-only execution</strong><div class="muted-caption">Zero leverage, margin, or shorting</div></div><span class="pill pos">Enforced</span></div>
                <div class="grp-item mini-row"><div class="row-left"><strong>Cash reserve floor</strong><div class="muted-caption">Protected quote balance buffer</div></div><span class="pill info num" id="learn-guard-res">20%</span></div>
                <div class="grp-item mini-row"><div class="row-left"><strong>Single-coin limit</strong><div class="muted-caption">Maximum exposure per approved asset</div></div><span class="pill gold num" id="learn-guard-cap">12%</span></div>
              </div>
            </div>
            <div class="tonal-well">
              <div class="section-heading">Calibration Summary</div>
              <div class="grp-list">
                <div class="grp-item muted-body" id="learn-exp-summary">Connect your Binance API key under Account to warm up Aras on live historical candles and sync your Spot wallet.</div>
              </div>
            </div>
          </div>
        </div>
      </section>

      <!-- 6. TRADES & PROTECTION -->
      <section class="card" id="card-trades" data-card="trades" data-col-span="4">
        <div class="card-head" data-toggle-card="trades">
          <div class="card-title-row">
            <h2 class="card-title">Trades &amp; Protection</h2>
            <span class="pill" id="trades-top-pill">0 fills</span>
          </div>
          <div class="card-head-actions">
            <span class="expand-hint">Expand &#8599;</span>
            <button class="btn btn-sm collapse-btn" data-close-card="trades">Collapse &times;</button>
          </div>
        </div>

        <div class="compact-body">
          <div class="arc-row">
            <div class="arc-card">
              <svg width="52" height="30" viewBox="0 0 60 36"><path d="M8 32 A22 22 0 0 1 52 32" fill="none" stroke="var(--surface-low)" stroke-width="5.5" stroke-linecap="round"/><path d="M8 32 A22 22 0 0 1 38 12" fill="none" stroke="var(--ch-info)" stroke-width="5.5" stroke-linecap="round"/></svg>
              <div class="arc-val num" id="tr-arc-cap">12%</div>
              <div class="arc-lbl">Coin Cap</div>
            </div>
            <div class="arc-card">
              <svg width="52" height="30" viewBox="0 0 60 36"><path d="M8 32 A22 22 0 0 1 52 32" fill="none" stroke="var(--surface-low)" stroke-width="5.5" stroke-linecap="round"/><path d="M8 32 A22 22 0 0 1 42 14" fill="none" stroke="var(--ch-pos)" stroke-width="5.5" stroke-linecap="round"/></svg>
              <div class="arc-val num" id="tr-arc-cash">0%</div>
              <div class="arc-lbl">Free Cash</div>
            </div>
            <div class="arc-card">
              <svg width="52" height="30" viewBox="0 0 60 36"><path d="M8 32 A22 22 0 0 1 52 32" fill="none" stroke="var(--surface-low)" stroke-width="5.5" stroke-linecap="round"/><path d="M8 32 A22 22 0 0 1 52 32" fill="none" stroke="var(--ch-gold)" stroke-width="5.5" stroke-linecap="round"/></svg>
              <div class="arc-val num" id="tr-arc-floors">0 / 0</div>
              <div class="arc-lbl">Floors</div>
            </div>
          </div>
          <div class="grp-list" id="trades-compact-list"></div>
        </div>

        <div class="expand-drawer" id="expand-trades">
          <div class="tonal-well table-wrap">
            <table class="data-table resp-table" id="trades-table">
              <thead><tr><th>Date</th><th>Coin</th><th>Action</th><th class="r">Price</th><th class="r">Fee</th><th class="r">Outcome</th></tr></thead>
              <tbody id="trades-tbody"></tbody>
            </table>
          </div>
        </div>
      </section>

      <!-- 7. STATEMENTS & CAPITAL FLOWS -->
      <section class="card" id="card-statements" data-card="statements" data-col-span="4">
        <div class="card-head" data-toggle-card="statements">
          <div class="card-title-row">
            <h2 class="card-title">Statements</h2>
            <span class="pill" id="stmt-status-pill">No statements</span>
          </div>
          <div class="card-head-actions">
            <span class="expand-hint">Expand &#8599;</span>
            <button class="btn btn-sm collapse-btn" data-close-card="statements">Collapse &times;</button>
          </div>
        </div>

        <div class="compact-body">
          <div class="stmt-kpis">
            <div class="stmt-kpi"><div class="kpi-k">Net Capital</div><div class="kpi-v num blur-sensitive" id="stmt-cap-compact">$0.00</div></div>
            <div class="stmt-kpi"><div class="kpi-k">Trading Profit</div><div class="kpi-v num blur-sensitive" id="stmt-pnl-compact">$0.00</div></div>
          </div>
          <div class="grp-list" id="stmt-compact-list"></div>
        </div>

        <div class="expand-drawer" id="expand-statements">
          <div class="exp-toolbar">
            <div class="conn-group sm" id="stmt-month-group"></div>
            <div class="row-actions">
              <button class="btn btn-sm" id="btn-sim-dep" hidden>+ Simulate Deposit</button>
              <button class="btn btn-sm btn-filled" id="btn-stmt-dl-pdf" data-dl="pdf" data-month="active">Download PDF</button>
              <button class="btn btn-sm" id="btn-stmt-dl-csv" data-dl="csv" data-month="active">Download CSV</button>
            </div>
          </div>

          <div class="exp-3col">
            <div class="tonal-well">
              <div class="section-heading" id="wf-title">Monthly Capital &amp; Profit Bridge</div>
              <svg class="responsive-svg" id="stmt-waterfall-svg" viewBox="0 0 430 168"></svg>
              <div class="kv-2">
                <div class="kv-b"><div class="kpi-k">Opening Balance</div><div class="kpi-v num blur-sensitive" id="wf-open">$0.00</div></div>
                <div class="kv-b"><div class="kpi-k">Closing Balance</div><div class="kpi-v num blur-sensitive" id="wf-close">$0.00</div></div>
                <div class="kv-b"><div class="kpi-k">Pure Trading Profit</div><div class="kpi-v num blur-sensitive" id="wf-pnl">$0.00</div></div>
                <div class="kv-b"><div class="kpi-k">Accounting Drift</div><div class="kpi-v num pos" id="wf-drift">$0.00</div></div>
              </div>
            </div>

            <div class="tonal-well">
              <div class="mini-row">
                <span class="section-heading">Detected Balance Changes</span>
                <span class="pill pos" id="flow-pending-badge">All reconciled</span>
              </div>
              <div class="grp-list" id="flow-log-list"></div>
            </div>

            <div class="tonal-well">
              <div class="section-heading">Monthly Statements Archive</div>
              <div class="grp-list" id="stmt-archive-list"></div>
            </div>
          </div>
        </div>
      </section>

      <!-- 8. ZAKAT -->
      <section class="card" id="card-zakat" data-card="zakat" data-col-span="6">
        <div class="card-head" data-toggle-card="zakat">
          <div class="card-title-row">
            <h2 class="card-title">Zakat</h2>
            <span class="pill warn" id="zakat-top-pill">Practice Preview</span>
          </div>
          <div class="card-head-actions">
            <span class="expand-hint">Expand &#8599;</span>
            <button class="btn btn-sm collapse-btn" data-close-card="zakat">Collapse &times;</button>
          </div>
        </div>

        <div class="compact-body">
          <div class="hero-well">
            <div class="zakat-hero">
              <div class="hawl-ring-wrap">
                <svg width="100%" height="100%" viewBox="0 0 112 112" aria-label="Lunar Hawl progress">
                  <circle cx="56" cy="56" r="46" fill="none" stroke="var(--surface-highest)" stroke-width="10"/>
                  <circle id="hawl-arc" cx="56" cy="56" r="46" fill="none" stroke="var(--ch-gold)" stroke-width="10" stroke-linecap="round" stroke-dasharray="289.03" stroke-dashoffset="289.03" transform="rotate(-90 56 56)"/>
                </svg>
                <div class="hawl-ring-center">
                  <span class="display num hawl-days-num" id="hawl-days-lbl">0d</span>
                  <span class="muted-caption">of 354</span>
                </div>
              </div>
              <div class="zakat-kpis">
                <div class="stmt-kpi"><div class="kpi-k">Zakatable Assets</div><div class="kpi-v num blur-sensitive" id="zk-compact-assets">$0.00</div></div>
                <div class="stmt-kpi"><div class="kpi-k" id="zk-compact-due-lbl">Est. 2.5% Due</div><div class="kpi-v num blur-sensitive gold" id="zk-compact-due">$0.00</div></div>
                <div class="stmt-kpi"><div class="kpi-k" id="zk-compact-nisab-lbl">Silver Nisab (595g)</div><div class="kpi-v num pos" id="zk-compact-nisab">$714.00</div></div>
                <div class="stmt-kpi"><div class="kpi-k">Purification</div><div class="kpi-v num pos" id="zk-compact-purif">$0.00</div></div>
              </div>
            </div>
          </div>
          <div class="zakat-note preview" id="zakat-venue-note">
            <span id="zakat-venue-note-text">Practice balance preview · Live Hawl activates with Live key</span>
            <span class="pill" id="zk-compact-status">Below threshold</span>
          </div>
        </div>

        <div class="expand-drawer" id="expand-zakat">
          <div class="exp-toolbar">
            <div class="row-actions">
              <div class="conn-group sm" id="zk-nisab-group">
                <button class="conn-btn" data-zn="silver" data-on="1">Silver 595g</button>
                <button class="conn-btn" data-zn="gold">Gold 85g</button>
              </div>
              <div class="conn-group sm" id="zk-basis-group">
                <button class="conn-btn" data-zb="lunar" data-on="1">Lunar 2.5%</button>
                <button class="conn-btn" data-zb="solar">Solar 2.58%</button>
              </div>
            </div>
            <div class="row-actions">
              <button class="btn btn-sm btn-filled" data-dl-zakat="pdf">Download Zakat PDF</button>
              <button class="btn btn-sm" data-dl-zakat="csv">Download Zakat CSV</button>
            </div>
          </div>
          <div class="exp-3col">
            <div class="tonal-well">
              <div class="section-heading">Lunar Hawl &amp; Nisab Cushion</div>
              <div class="chart-stage" id="wrap-zakat-full">
                <svg id="zakat-full-svg" viewBox="0 0 430 162"></svg>
                <div class="chart-tip num" id="tip-zakat-full"></div>
              </div>
              <div class="kv-2">
                <div class="kv-b"><div class="kpi-k">Threshold</div><div class="kpi-v num" id="zk-exp-nisab">$714.00</div></div>
                <div class="kv-b"><div class="kpi-k">Cushion</div><div class="kpi-v num blur-sensitive" id="zk-exp-cushion">-$714.00</div></div>
                <div class="kv-b"><div class="kpi-k">Rate Applied</div><div class="kpi-v num" id="zk-exp-rate">2.50% Lunar</div></div>
                <div class="kv-b"><div class="kpi-k">Estimated Due</div><div class="kpi-v num blur-sensitive gold" id="zk-exp-due">$0.00</div></div>
              </div>
            </div>
            <div class="tonal-well">
              <div class="section-heading">Zakatable Spot Breakdown</div>
              <div class="grp-list" id="zk-breakdown-list"></div>
            </div>
            <div class="tonal-well">
              <div class="section-heading">Annual Zakat Export</div>
              <div class="grp-list">
                <div class="grp-item mini-row">
                  <div class="row-left">
                    <div class="coin-cell-name" id="zk-cycle-lbl">1448 AH Cycle</div>
                    <div class="muted-caption num" id="zk-cycle-sub">Day 0 of 354 · Below threshold</div>
                  </div>
                  <div class="row-actions">
                    <button class="dl-btn" data-dl-zakat="csv">CSV</button>
                    <button class="dl-btn" data-dl-zakat="pdf">PDF</button>
                  </div>
                </div>
              </div>
            </div>
          </div>
        </div>
      </section>

    </div>
  </div>

  <!-- ═══════════════════════ ACCOUNT (EXCHANGE KEYS, IP, TELEGRAM, WORKSPACE & UPDATES) ═══════════════════════ -->
  <div class="view-panel view-settings">
    <div class="settings-wrap">
      <div class="settings-top-row">
        <h1 class="display settings-title">Account</h1>
        <div class="row-actions">
          <span class="pill info" id="v1-migrated-pill" hidden>Migrated from SBTA v1</span>
          <span class="pill" id="settings-env-pill">Not connected · Testnet</span>
        </div>
      </div>

      <!-- Account Card 1: Exchange Keys & Calibration -->
      <section class="card" id="card-exchange-keys">
        <div class="card-head card-head-static">
          <div class="brand-head-left">
            <img class="exchange-logo" src="__BINANCE_LOGO_URI__" alt="Binance">
            <div>
              <h2 class="card-title">Exchange Keys</h2>
              <div class="card-sub">Spot balance sync, initial candle calibration, and 1x Halal Spot execution. Withdrawals disabled.</div>
            </div>
          </div>
          <div class="conn-group sm" id="env-switch" role="group" aria-label="Trading venue">
            <button class="conn-btn" data-env-set="testnet" data-on="1">Binance Spot Testnet</button>
            <button class="conn-btn" data-env-set="live" data-on="0">Official Binance Live</button>
          </div>
        </div>

        <div class="cal-box" id="cal-status-box">
          <div class="cal-box-main">
            <div class="cal-box-title">
              <span>Initial Calibration</span>
              <span class="pill" id="cal-status-pill">Uncalibrated</span>
              <span class="pill info num" id="masked-key-badge" hidden></span>
            </div>
            <div class="cal-box-sub" id="cal-status-summary">Paste and save your API key below to verify Spot permissions, sync wallet balances, and calibrate Aras on live candles.</div>
          </div>
          <div class="row-actions">
            <button class="btn btn-sm" id="btn-recalibrate" disabled>Recalibrate Now</button>
            <button class="btn btn-sm btn-tonal-neg" id="btn-disconnect-binance" hidden>Disconnect Key</button>
          </div>
        </div>

        <div class="form-grid-2">
          <div class="field-wrap">
            <label class="field-label" for="inp-binance-key">API Key</label>
            <input class="field-input num" id="inp-binance-key" type="text" autocomplete="off" spellcheck="false" value="" placeholder="Paste your Binance Spot API key">
          </div>
          <div class="field-wrap">
            <label class="field-label" for="inp-binance-secret">API Secret</label>
            <input class="field-input num" id="inp-binance-secret" type="password" autocomplete="new-password" spellcheck="false" value="" placeholder="Paste your Binance API secret">
          </div>
        </div>

        <div class="mini-row">
          <span class="pill" id="api-status-pill">Not connected · Testnet</span>
          <div class="row-actions">
            <button class="btn btn-filled" id="btn-save-binance">Verify, Save &amp; Calibrate</button>
          </div>
        </div>
      </section>

      <!-- Account Card 2: Outbound IP Address -->
      <section class="card" id="card-ip-address">
        <div class="card-head card-head-static">
          <div>
            <h2 class="card-title">Outbound IP Address</h2>
            <div class="card-sub">Detected public IPv4 address for Binance API key IP restriction allowlists.</div>
          </div>
          <span class="pill pos" id="ip-status-pill">No action needed</span>
        </div>
        <div class="ip-row">
          <div class="display num ip-display" id="ip-addr-val">Detecting...</div>
          <button class="btn" id="btn-copy-ip">Copy IP</button>
        </div>
        <div class="tonal-well muted-body" id="ip-note">Not required on Testnet. Your connection stays active automatically if your internet IP changes.</div>
      </section>

      <!-- Account Card 3: Telegram Alerts -->
      <section class="card" id="card-telegram">
        <div class="card-head card-head-static">
          <div class="brand-head-left">
            <div class="tg-icon-box">
              <svg width="16" height="16" viewBox="0 0 24 24" fill="currentColor"><path d="M21.9 4.2l-3.2 15.1c-.2 1.1-.9 1.4-1.8.8l-5-3.7-2.4 2.3c-.3.3-.5.5-1 .5l.3-5.1 9.3-8.4c.4-.4-.1-.6-.6-.2L6.1 12.7l-4.9-1.5c-1.1-.3-1.1-1.1.2-1.6L20.5 2.7c.9-.3 1.7.2 1.4 1.5z"/></svg>
            </div>
            <div>
              <h2 class="card-title">Telegram Alerts</h2>
              <div class="card-sub">Instant notifications for Spot fills, protective floors, and Live IP changes.</div>
            </div>
          </div>
          <span class="pill" id="tg-status-pill">Not configured</span>
        </div>
        <div class="form-grid-2">
          <div class="field-wrap">
            <label class="field-label" for="inp-tg-token">Bot Token</label>
            <input class="field-input num" id="inp-tg-token" type="password" autocomplete="new-password" spellcheck="false" value="" placeholder="Paste Telegram Bot Token">
          </div>
          <div class="field-wrap">
            <label class="field-label" for="inp-tg-chat">Chat ID</label>
            <input class="field-input num" id="inp-tg-chat" type="text" autocomplete="off" spellcheck="false" value="" placeholder="Enter Telegram Chat ID">
          </div>
        </div>
        <div class="mini-row" style="margin-bottom:10px;">
          <span class="muted-caption" id="tg-hint-lbl">Credentials are encrypted locally and cleared from this form on save.</span>
          <div class="row-actions">
            <button class="btn btn-sm btn-filled" id="btn-save-tg">Save Telegram</button>
            <button class="btn btn-sm" id="btn-test-tg">Send Test Alert</button>
          </div>
        </div>
        <div class="grp-list">
          <div class="grp-item mini-row"><span>Trades &amp; profit exits</span><button class="switch" data-on="1" aria-label="Trades and profit exits alerts"></button></div>
          <div class="grp-item mini-row"><span>Protective floor &amp; IP alerts</span><button class="switch" data-on="1" aria-label="Protective floor and IP alerts"></button></div>
          <div class="grp-item mini-row"><span>Daily summary</span><button class="switch" data-on="1" aria-label="Daily summary alerts"></button></div>
        </div>
      </section>

      <!-- Account Card 4: Workspace, Backup & Software Updates -->
      <section class="card" id="card-workspace-updates">
        <div class="card-head card-head-static">
          <div>
            <h2 class="card-title">Workspace, Backup &amp; Updates</h2>
            <div class="card-sub">Overview layout preferences, encrypted portable backup, and verified software updates.</div>
          </div>
          <span class="pill pos">Protected</span>
        </div>
        <div class="grp-list">
          <div class="grp-item mini-row">
            <div class="row-left">
              <div class="coin-cell-name">Show Zakat card on Overview</div>
              <div class="muted-caption">Remaining cards automatically resize with zero empty gaps</div>
            </div>
            <button class="switch" id="sw-zakat-toggle" data-on="1" aria-label="Show Zakat card on Overview"></button>
          </div>
          <div class="grp-item mini-row">
            <div class="row-left">
              <div class="coin-cell-name">Automatic unwind alert on compliance change</div>
              <div class="muted-caption">Flags held coins immediately if approval status changes</div>
            </div>
            <button class="switch" data-on="1" aria-label="Automatic unwind alert"></button>
          </div>
          <div class="grp-item mini-row">
            <div class="row-left">
              <div class="coin-cell-name">Encrypted Local Backup</div>
              <div class="muted-caption">Move learned state and monthly statements safely between computers</div>
            </div>
            <div class="row-actions">
              <button class="btn btn-sm" id="btn-export-backup">Export Backup</button>
              <button class="btn btn-sm" id="btn-restore-backup">Restore Backup</button>
            </div>
          </div>
          <div class="grp-item grp-item-col" id="upd-row">
            <div class="mini-row">
              <div class="row-left">
                <div class="cal-box-title">
                  <span>Software Updates</span>
                  <span class="pill pos" id="upd-status-pill">Up to date</span>
                </div>
                <div class="muted-caption" id="upd-summary">Verified automatic updates replace older files cleanly and keep saved records safe.</div>
              </div>
              <div class="row-actions">
                <button class="btn btn-sm" id="btn-check-update">Check for Updates</button>
                <button class="btn btn-sm btn-filled" id="btn-download-update" hidden disabled style="display:none">Download Update</button>
                <button class="btn btn-sm btn-filled" id="btn-install-update" hidden disabled style="display:none">Install &amp; Restart</button>
              </div>
            </div>
            <div class="upd-progress-track" id="upd-progress-wrap" hidden>
              <div class="upd-progress-bar" id="upd-progress-fill"></div>
            </div>
            <div class="upd-notes-text" id="upd-notes" hidden></div>
          </div>
        </div>
      </section>
    </div>
  </div>
</main>

<!-- Custom Themed Live Activation Confirmation Modal -->
<div class="modal-backdrop" id="live-confirm-modal" hidden role="dialog" aria-modal="true" aria-labelledby="live-modal-title">
  <div class="modal-card">
    <div class="card-title-row">
      <span class="pill warn">Official Binance Live</span>
      <h2 class="modal-title" id="live-modal-title">Activate Live Halal Spot Trading?</h2>
    </div>
    <p class="modal-body">
      Confirming will arm real 1x Halal Spot orders on your Official Binance Live account using your calibrated protective floors, cash reserve target, and per-coin allocation cap. Margin, leverage, shorting, and withdrawals are strictly disabled.
    </p>
    <div class="modal-actions">
      <button class="btn" id="btn-cancel-live-activate">Cancel</button>
      <button class="btn btn-tonal-pos" id="btn-confirm-live-activate">Confirm &amp; Activate</button>
    </div>
  </div>
</div>

<div class="toast" id="toast" role="status" aria-live="polite">Saved</div>
"""


APP_JS_TEMPLATE = r"""
const STORAGE_KEY = 'sbta_workspace_v2';
const IS_SHOT = document.documentElement.getAttribute('data-shot') === '1';
const ICONS = __ICONS_JSON__;

const COIN_META = [
  ['BTC', 'Bitcoin'],
  ['PAXG', 'PAX Gold'],
  ['ETH', 'Ethereum'],
  ['LINK', 'Chainlink'],
  ['SOL', 'Solana'],
  ['AVAX', 'Avalanche'],
  ['LTC', 'Litecoin'],
  ['ADA', 'Cardano'],
  ['NEAR', 'NEAR Protocol']
];

const COINS = COIN_META.map(([sym, name]) => ({
  sym,
  name,
  group: 'watching',
  price: 0,
  chg: 0,
  signal: 0,
  sigCol: 'var(--ch-info)',
  short: 'Awaiting market sync',
  qty: '0 ' + sym,
  avg: 'No position',
  value: '$0.00',
  pnl: 'No position',
  floor: '$0.00',
  target: '$0.00',
  planUp: 'Passive observation active until calibrated.',
  planDn: 'Protective Spot floor arms automatically on entry.',
  headlines: [],
  trades: [],
  series: []
}));

const MONTHS = {};

const CARD_ORDER = ['portfolio', 'activity', 'holdings', 'coins', 'learning', 'trades', 'statements', 'zakat'];
const SPAN_PLANS = {
  8: [7, 5, 6, 6, 6, 6, 6, 6],
  7: [7, 5, 6, 6, 4, 4, 4],
  6: [6, 6, 6, 6, 6, 6],
  5: [6, 6, 4, 4, 4],
  4: [6, 6, 6, 6],
  3: [4, 4, 4],
  2: [6, 6],
  1: [12],
  0: []
};

const boot = window.__SBTA_BOOT__ || { saved: {}, q: new URLSearchParams(), themeChoice: 'dark', zakatEnabled: true };
const q = boot.q;
const expParam = q.get('expand');

function currentUtcMonthKey() {
  const d = new Date();
  return d.getUTCFullYear() + '-' + String(d.getUTCMonth() + 1).padStart(2, '0');
}

const state = {
  view: document.documentElement.getAttribute('data-view') || 'overview',
  themeMode: boot.themeChoice || 'dark',
  env: document.documentElement.getAttribute('data-env') || 'testnet',
  paused: true,
  apiKeyConnected: false,
  hasTestnetKey: false,
  hasLiveKey: false,
  maskedKeyHint: '',
  telegramConnected: false,
  telegramChatHint: '',
  v1Migrated: false,
  outboundIp: 'Detecting...',
  seedDummyQa: false,
  calibration: {
    status: 'uncalibrated',
    lastCalibratedMs: 0,
    barsProcessed: 0,
    reservePct: 20,
    perCoinCapPct: 12,
    summary: ''
  },
  engine: {
    paused: true,
    statusLabel: 'No API Key',
    canActivate: false,
    lastCycleMs: 0,
    ordersExecuted: 0
  },
  learning: {
    atoms: 0,
    outcomesMatured: 0,
    microSignals: 0,
    mesoEdges: 0,
    macroUpdates: 0
  },
  equityUsd: 0,
  netCapitalUsd: 0,
  tradingProfitUsd: 0,
  cashUsd: 0,
  driftUsd: 0,
  purificationUsd: 0,
  elapsedLunarDays: 0,
  holdings: [],
  flowItems: [],
  activityEvents: [],
  activityHeadline: '',
  activityChips: [],
  zakatReport: null,
  blur: document.documentElement.getAttribute('data-blur') === '1',
  zakatEnabled: typeof boot.zakatEnabled === 'boolean' ? boot.zakatEnabled : true,
  zakatNisab: q.get('zn') || boot.saved.zakatNisab || 'silver',
  zakatBasis: q.get('zb') || boot.saved.zakatBasis || 'lunar',
  expandedList: [],
  activeHolding: boot.saved.activeHolding || 'BTC',
  activeCoin: boot.saved.activeCoin || 'BTC',
  pfTf: boot.saved.pfTf || '1M',
  stmtMonth: boot.saved.stmtMonth || currentUtcMonthKey(),
  flowResolved: true,
  quarantinedFlowId: '',
  quarantinedDeltaUsd: 0,
  flowLabel: 'Personal Transfer',
  coinFilter: boot.saved.coinFilter || 'all',
  coinSearch: boot.saved.coinSearch || '',
  actFilter: boot.saved.actFilter || 'all',
  extraDep: 0
};

if (expParam && expParam !== 'none') {
  if (expParam.startsWith('holding-')) { state.expandedList = ['holdings']; state.activeHolding = expParam.slice(8); }
  else if (expParam.startsWith('coin-')) { state.expandedList = ['coins']; state.activeCoin = expParam.slice(5); }
  else if (CARD_ORDER.includes(expParam)) state.expandedList = [expParam];
} else if (!expParam && Array.isArray(boot.saved.expandedList)) {
  state.expandedList = boot.saved.expandedList.filter(k => CARD_ORDER.includes(k));
}

function sanitizeCopy(val) {
  if (val == null) return '';
  let s = String(val)
    .replace(/\u2014/g, ' \u00b7 ')
    .replace(/\b127\.0\.0\.1(?::\d+)?\b/g, 'local service')
    .replace(/\bSQLite\b/gi, 'local storage')
    .replace(/\bCRC32C\b/gi, 'checksum')
    .replace(/\bGGUF\b/gi, 'model')
    .replace(/\bsafetensors\b/gi, 'weights')
    .replace(/\bWebKitGTK\b/gi, 'desktop window')
    .replace(/\bOU-Kalman\b/gi, 'trend filter')
    .replace(/\bLaplace-RLS\b/gi, 'online learner')
    .replace(/\bbps\b/gi, 'pts')
    .replace(/-2015\b/g, 'key or IP permission rejected');
  s = s.replace(/\b([a-z]{2,})_([a-z0-9_]{2,})\b/g, (_, a, b) => a + ' ' + b.replace(/_/g, ' '));
  return s.trim();
}

function escHtml(val) {
  return sanitizeCopy(val)
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;');
}

function fmtPrice(p) {
  const n = Number(p || 0);
  if (!Number.isFinite(n) || n <= 0) return '$0.00';
  if (n >= 1000) return '$' + n.toLocaleString('en-US', { minimumFractionDigits: 2, maximumFractionDigits: 2 });
  if (n < 1) return '$' + n.toFixed(4);
  return '$' + n.toFixed(2);
}

function fmtMoney(v) {
  const n = Number(v || 0);
  if (!Number.isFinite(n)) return '$0.00';
  const s = n < 0 ? '-' : '';
  return s + '$' + Math.abs(n).toLocaleString('en-US', { minimumFractionDigits: 2, maximumFractionDigits: 2 });
}

function fmtSignedMoney(v) {
  const n = Number(v || 0);
  if (!Number.isFinite(n) || Math.abs(n) < 0.005) return '$0.00';
  return (n > 0 ? '+' : '-') + '$' + Math.abs(n).toLocaleString('en-US', { minimumFractionDigits: 2, maximumFractionDigits: 2 });
}

function fmtSignedPct(v) {
  const n = Number(v || 0);
  if (!Number.isFinite(n) || Math.abs(n) < 0.005) return '0.00%';
  return (n > 0 ? '+' : '') + n.toFixed(2) + '%';
}

function fmtQty(qty, sym) {
  const n = Number(qty || 0);
  if (!Number.isFinite(n) || n <= 0) return '0 ' + sym;
  const digits = n >= 100 ? 2 : (n >= 1 ? 4 : 5);
  return n.toFixed(digits) + ' ' + sym;
}

function fmtLocalStamp(tsMs) {
  const n = Number(tsMs || 0);
  const d = n > 0 ? new Date(n) : new Date();
  const months = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];
  const hh = String(d.getHours()).padStart(2, '0');
  const mm = String(d.getMinutes()).padStart(2, '0');
  return d.getDate() + ' ' + months[d.getMonth()] + ' \u00b7 ' + hh + ':' + mm;
}

function fmtLocalClock(tsMs) {
  const n = Number(tsMs || 0);
  const d = n > 0 ? new Date(n) : new Date();
  return String(d.getHours()).padStart(2, '0') + ':' + String(d.getMinutes()).padStart(2, '0') + ':' + String(d.getSeconds()).padStart(2, '0');
}

function humanizeFlowClass(cls) {
  switch (String(cls || '').toLowerCase()) {
    case 'matched_deposit': return 'Matched Deposit';
    case 'matched_withdrawal': return 'Matched Withdrawal';
    case 'internal_transfer': return 'Internal Transfer';
    case 'personal_transfer': return 'Personal Transfer';
    case 'exchange_fee': return 'Exchange Fee';
    default: return 'Unmatched Change';
  }
}

function cmpSemver(a, b) {
  const pa = String(a || '0.0.0').replace(/^v/i, '').split('.').map(x => parseInt(x, 10) || 0);
  const pb = String(b || '0.0.0').replace(/^v/i, '').split('.').map(x => parseInt(x, 10) || 0);
  for (let i = 0; i < 3; i++) {
    if ((pa[i] || 0) > (pb[i] || 0)) return 1;
    if ((pa[i] || 0) < (pb[i] || 0)) return -1;
  }
  return 0;
}

function smoothPath(pts) {
  if (!pts || pts.length < 2) return '';
  let d = `M ${pts[0][0].toFixed(1)} ${pts[0][1].toFixed(1)}`;
  for (let i = 0; i < pts.length - 1; i++) {
    const p0 = pts[i - 1] || pts[i], p1 = pts[i], p2 = pts[i + 1], p3 = pts[i + 2] || p2;
    d += ` C ${(p1[0] + (p2[0] - p0[0]) / 6).toFixed(1)} ${(p1[1] + (p2[1] - p0[1]) / 6).toFixed(1)}, ${(p2[0] - (p3[0] - p1[0]) / 6).toFixed(1)} ${(p2[1] - (p3[1] - p1[1]) / 6).toFixed(1)}, ${p2[0].toFixed(1)} ${p2[1].toFixed(1)}`;
  }
  return d;
}

function areaSpark(vals, w, h, col, gid) {
  const clean = Array.isArray(vals) && vals.length >= 2 ? vals.map(Number).filter(Number.isFinite) : [0, 0];
  const arr = clean.length >= 2 ? clean : [0, 0];
  const pad = 2.5, minV = Math.min(...arr), maxV = Math.max(...arr);
  const flat = Math.abs(maxV - minV) < 1e-9;
  const pts = arr.map((v, i) => [
    pad + (i / (arr.length - 1)) * (w - pad * 2),
    flat ? (h / 2) : (pad + (1 - (v - minV) / (maxV - minV)) * (h - pad * 2))
  ]);
  const line = smoothPath(pts), last = pts[pts.length - 1];
  return `<svg class="spark-cell-svg" viewBox="0 0 ${w} ${h}"><defs><linearGradient id="${gid}" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="${col}" stop-opacity="0.22"/><stop offset="100%" stop-color="${col}" stop-opacity="0"/></linearGradient></defs><path d="${line} L ${last[0].toFixed(1)} ${h - pad} L ${pts[0][0].toFixed(1)} ${h - pad} Z" fill="url(#${gid})"/><path d="${line}" fill="none" stroke="${col}" stroke-width="1.8" stroke-linecap="round"/><circle cx="${last[0].toFixed(1)}" cy="${last[1].toFixed(1)}" r="2.2" fill="${col}"/></svg>`;
}

let toastT = null;
function showToast(msg) {
  const el = document.getElementById('toast');
  if (!el) return;
  el.textContent = sanitizeCopy(msg);
  el.classList.add('show');
  clearTimeout(toastT);
  toastT = setTimeout(() => el.classList.remove('show'), 2600);
}

async function postJson(path, body) {
  const res = await fetch(path, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(body || {})
  });
  const text = await res.text();
  let data = {};
  try { data = JSON.parse(text); } catch (e) { data = { error: text }; }
  if (!res.ok) {
    throw new Error(sanitizeCopy(data.error || data.message || ('Request refused (' + res.status + ')')));
  }
  return data;
}

function saveLocalWorkspace() {
  if (IS_SHOT) return;
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify({
      view: state.view,
      themeMode: state.themeMode,
      env: state.env,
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
      actFilter: state.actFilter,
      scrollY: window.scrollY || 0
    }));
  } catch (e) {}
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

function saveWorkspace() {
  saveLocalWorkspace();
  syncWorkspaceToServer();
}

function jumpToExchangeKeys() {
  state.view = 'settings';
  document.documentElement.setAttribute('data-view', 'settings');
  saveWorkspace();
  const card = document.getElementById('card-exchange-keys');
  if (card) card.scrollIntoView({ behavior: 'instant', block: 'start' });
  const inp = document.getElementById('inp-binance-key');
  if (inp) setTimeout(() => inp.focus(), 40);
}

function visibleCardOrder() {
  return CARD_ORDER.filter(id => id !== 'zakat' || state.zakatEnabled);
}

function applySmartGridLayout() {
  const zakatEl = document.getElementById('card-zakat');
  if (zakatEl) {
    zakatEl.hidden = !state.zakatEnabled;
    zakatEl.setAttribute('data-hidden', state.zakatEnabled ? '0' : '1');
  }
  const swZ = document.getElementById('sw-zakat-toggle');
  if (swZ) swZ.dataset.on = state.zakatEnabled ? '1' : '0';

  if (!state.zakatEnabled) {
    state.expandedList = state.expandedList.filter(id => id !== 'zakat');
  }
  const visible = visibleCardOrder();
  const expanded = new Set(state.expandedList.filter(id => visible.includes(id)));
  const compact = visible.filter(id => !expanded.has(id));
  const plan = SPAN_PLANS[compact.length] || [];
  const grid = document.getElementById('bento-grid');
  if (grid) {
    grid.dataset.compactOdd = (compact.length % 2 === 1) ? '1' : '0';
  }

  visible.forEach(id => {
    const el = document.getElementById('card-' + id);
    if (!el) return;
    if (expanded.has(id)) {
      el.setAttribute('data-expanded', '1');
      el.setAttribute('data-col-span', '12');
      el.setAttribute('data-first-compact', '0');
    } else {
      const cIdx = compact.indexOf(id);
      el.setAttribute('data-expanded', '0');
      el.setAttribute('data-col-span', String(plan[cIdx] || 6));
      el.setAttribute('data-first-compact', cIdx === 0 ? '1' : '0');
    }
  });

  if (expanded.has('portfolio')) renderPfFull(state.pfTf);
  if (expanded.has('holdings')) renderHoldingsExpanded();
  if (expanded.has('coins')) renderDeepCard('expand-coins', state.activeCoin, COINS.map(c => c.sym), 'coin');
  if (expanded.has('learning')) renderLearnFull();
  if (expanded.has('trades')) renderTradesExpanded();
  if (expanded.has('statements')) renderStatementsExpanded();
  if (expanded.has('zakat') && state.zakatEnabled) renderZakatExpanded();
}

function attachChartHover(wrapId, svgId, tipId, pts, labels, fmtFn, color) {
  const wrap = document.getElementById(wrapId);
  const svg = document.getElementById(svgId);
  const tip = document.getElementById(tipId);
  if (!wrap || !svg || !tip || !pts || !pts.length || IS_SHOT) return;
  let guide = svg.querySelector('.hover-guide');
  let dot = svg.querySelector('.hover-dot');
  if (!guide) {
    guide = document.createElementNS('http://www.w3.org/2000/svg', 'line');
    guide.setAttribute('class', 'hover-guide');
    guide.setAttribute('stroke', 'var(--outline-strong)');
    guide.setAttribute('stroke-dasharray', '3 3');
    guide.style.opacity = '0';
    svg.appendChild(guide);
  }
  if (!dot) {
    dot = document.createElementNS('http://www.w3.org/2000/svg', 'circle');
    dot.setAttribute('class', 'hover-dot');
    dot.setAttribute('r', '4.2');
    dot.setAttribute('fill', color || 'var(--ch-pos)');
    dot.setAttribute('stroke', 'var(--surface)');
    dot.setAttribute('stroke-width', '2');
    dot.style.opacity = '0';
    svg.appendChild(dot);
  }
  const vb = (svg.getAttribute('viewBox') || '0 0 300 100').split(/\s+/).map(Number);
  svg.onpointermove = e => {
    const r = svg.getBoundingClientRect();
    const mx = ((e.clientX - r.left) / Math.max(1, r.width)) * vb[2];
    let best = 0, bd = Infinity;
    for (let i = 0; i < pts.length; i++) {
      const d = Math.abs(pts[i][0] - mx);
      if (d < bd) { bd = d; best = i; }
    }
    const [px, py] = pts[best];
    guide.setAttribute('x1', px.toFixed(1));
    guide.setAttribute('x2', px.toFixed(1));
    guide.setAttribute('y1', '6');
    guide.setAttribute('y2', String(vb[3] - 6));
    guide.style.opacity = '1';
    dot.setAttribute('cx', px.toFixed(1));
    dot.setAttribute('cy', py.toFixed(1));
    dot.style.opacity = '1';
    const pct = Math.min(86, Math.max(14, (px / vb[2]) * 100));
    tip.style.left = pct + '%';
    tip.textContent = `${labels[best]} \u00b7 ${fmtFn(best)}`;
    tip.classList.add('show');
  };
  svg.onpointerleave = () => {
    guide.style.opacity = '0';
    dot.style.opacity = '0';
    tip.classList.remove('show');
  };
}

function renderHeaderAndAccountStatus() {
  document.documentElement.setAttribute('data-env', state.env);
  document.documentElement.setAttribute('data-paused', state.paused ? '1' : '0');

  const venueBtn = document.getElementById('top-venue-btn');
  const venueLbl = document.getElementById('top-venue-lbl');
  let headerStatus = 'No API Key';
  let statusCls = 'status-unconnected';
  if (state.apiKeyConnected) {
    if (state.env === 'live') {
      headerStatus = state.paused ? 'Live \u00b7 Paused' : 'Live \u00b7 Active';
      statusCls = state.paused ? 'status-live-paused' : 'status-live-active';
    } else {
      headerStatus = state.paused ? 'Testnet \u00b7 Paused' : 'Testnet \u00b7 Active';
      statusCls = state.paused ? 'status-testnet-paused' : 'status-testnet-active';
    }
  }
  if (venueLbl) venueLbl.textContent = headerStatus;
  if (venueBtn) {
    venueBtn.className = 'tonal-chip venue ' + statusCls;
  }

  const pauseBtn = document.getElementById('btn-toggle-pause');
  const pauseLbl = document.getElementById('power-lbl');
  const pauseIco = document.getElementById('power-ico');
  if (pauseBtn && pauseLbl && pauseIco) {
    if (!state.apiKeyConnected) {
      pauseBtn.classList.add('btn-tonal-pos');
      pauseLbl.textContent = 'Connect Key to Activate';
      pauseIco.innerHTML = '<polygon points="6,4 20,12 6,20"/>';
    } else if (state.paused) {
      pauseBtn.classList.add('btn-tonal-pos');
      pauseLbl.textContent = 'Activate';
      pauseIco.innerHTML = '<polygon points="6,4 20,12 6,20"/>';
    } else {
      pauseBtn.classList.remove('btn-tonal-pos');
      pauseLbl.textContent = 'Pause';
      pauseIco.innerHTML = '<rect x="6" y="4" width="4" height="16" rx="1"/><rect x="14" y="4" width="4" height="16" rx="1"/>';
    }
  }

  const banner = document.getElementById('empty-connect-banner');
  if (banner) {
    banner.hidden = Boolean(state.apiKeyConnected) || state.equityUsd > 0;
  }

  const envName = state.env === 'live' ? 'Live' : 'Testnet';
  const connText = state.apiKeyConnected
    ? ('Connected \u00b7 ' + envName + (state.maskedKeyHint ? ' (' + state.maskedKeyHint + ')' : ''))
    : ('Not connected \u00b7 ' + envName);
  const connPillCls = state.apiKeyConnected ? (state.env === 'live' ? 'pill pos' : 'pill info') : 'pill warn';

  const setEnvPill = document.getElementById('settings-env-pill');
  if (setEnvPill) { setEnvPill.textContent = connText; setEnvPill.className = connPillCls; }
  const apiPill = document.getElementById('api-status-pill');
  if (apiPill) { apiPill.textContent = connText; apiPill.className = connPillCls; }

  const v1Pill = document.getElementById('v1-migrated-pill');
  if (v1Pill) v1Pill.hidden = !state.v1Migrated;

  const maskBadge = document.getElementById('masked-key-badge');
  if (maskBadge) {
    const showMask = Boolean(state.apiKeyConnected && state.maskedKeyHint);
    maskBadge.hidden = !showMask;
    maskBadge.textContent = showMask ? ('Key ' + state.maskedKeyHint) : '';
  }

  const btnDisc = document.getElementById('btn-disconnect-binance');
  if (btnDisc) btnDisc.hidden = !state.apiKeyConnected;

  const btnRecal = document.getElementById('btn-recalibrate');
  if (btnRecal) btnRecal.disabled = !state.apiKeyConnected || state.calibration.status === 'calibrating';

  const inpKey = document.getElementById('inp-binance-key');
  const inpSec = document.getElementById('inp-binance-secret');
  if (inpKey && document.activeElement !== inpKey) {
    inpKey.placeholder = state.apiKeyConnected
      ? ('Saved ' + (state.maskedKeyHint || 'key') + ' \u00b7 paste to replace')
      : ('Paste Binance Spot ' + envName + ' API key');
  }
  if (inpSec && document.activeElement !== inpSec) {
    inpSec.placeholder = state.apiKeyConnected
      ? 'Saved in local vault \u00b7 paste to replace'
      : 'Paste Binance API secret';
  }

  const calPill = document.getElementById('cal-status-pill');
  const calSum = document.getElementById('cal-status-summary');
  if (calPill) {
    if (state.calibration.status === 'ready') {
      calPill.textContent = 'Ready \u00b7 ' + (state.calibration.barsProcessed || 0) + ' bars';
      calPill.className = 'pill pos';
    } else if (state.calibration.status === 'calibrating') {
      calPill.textContent = 'Calibrating...';
      calPill.className = 'pill warn';
    } else {
      calPill.textContent = 'Uncalibrated';
      calPill.className = 'pill';
    }
  }
  if (calSum) {
    calSum.textContent = state.calibration.summary
      ? sanitizeCopy(state.calibration.summary)
      : (state.apiKeyConnected
          ? 'API key verified. Click Recalibrate Now to refresh historical candles and Spot wallet balances.'
          : 'Paste and save your API key below to verify Spot permissions, sync wallet balances, and calibrate Aras on live candles.');
  }

  const ipVal = document.getElementById('ip-addr-val');
  if (ipVal) ipVal.textContent = sanitizeCopy(state.outboundIp || 'Detecting...');
  const ipPill = document.getElementById('ip-status-pill');
  if (ipPill) {
    ipPill.textContent = state.env === 'live' ? 'Monitored' : 'No action needed';
    ipPill.className = state.env === 'live' ? 'pill warn' : 'pill pos';
  }
  const ipNote = document.getElementById('ip-note');
  if (ipNote) {
    ipNote.textContent = state.env === 'live'
      ? 'Monitored for Live API. Add this outbound IPv4 address to your Binance API key restriction list. Telegram alerts notify you immediately if your IP changes.'
      : 'Not required on Testnet. Your connection stays active automatically if your internet IP changes.';
  }

  const tgPill = document.getElementById('tg-status-pill');
  if (tgPill) {
    tgPill.textContent = state.telegramConnected
      ? ('Connected' + (state.telegramChatHint ? ' \u00b7 ' + sanitizeCopy(state.telegramChatHint) : ''))
      : 'Not configured';
    tgPill.className = state.telegramConnected ? 'pill pos' : 'pill';
  }
  const inpTgChat = document.getElementById('inp-tg-chat');
  if (inpTgChat && document.activeElement !== inpTgChat && !inpTgChat.value && state.telegramChatHint) {
    inpTgChat.placeholder = 'Saved chat ' + sanitizeCopy(state.telegramChatHint) + ' \u00b7 enter new ID to replace';
  }

  document.querySelectorAll('[data-env-set]').forEach(b => {
    b.dataset.on = b.dataset.envSet === state.env ? '1' : '0';
  });
}

function buildEquitySeries(count) {
  const eq = Number(state.equityUsd || 0);
  const nc = Number(state.netCapitalUsd || 0);
  const keys = Object.keys(MONTHS).sort();
  if (keys.length >= 2) {
    const pts = [];
    keys.forEach((k, idx) => {
      const m = MONTHS[k];
      if (idx === 0) pts.push(Number(m.open || 0));
      pts.push(Number(m.close || 0));
    });
    pts[pts.length - 1] = eq;
    return pts;
  }
  if (eq <= 0 && nc <= 0) {
    return Array.from({ length: count }, () => 0);
  }
  const start = nc > 0 ? nc : eq;
  return Array.from({ length: count }, (_, i) => start + (eq - start) * (i / Math.max(1, count - 1)));
}

function renderPfVisuals() {
  const eq = Number(state.equityUsd || 0);
  const nc = Number(state.netCapitalUsd || 0);
  const tp = Number(state.tradingProfitUsd || 0);
  const retPct = nc > 0 ? (tp / nc) * 100 : 0;

  const heroVal = document.getElementById('pf-hero-val');
  if (heroVal) {
    const neg = eq < 0 ? '-' : '';
    const abs = Math.abs(eq);
    const whole = Math.floor(abs).toLocaleString('en-US');
    const cents = Math.round((abs - Math.floor(abs)) * 100).toString().padStart(2, '0');
    heroVal.innerHTML = `${neg}<span class="sub">$</span>${whole}<span class="sub">.${cents}</span>`;
  }

  const retPill = document.getElementById('pf-return-pill');
  if (retPill) {
    if (!state.apiKeyConnected && eq <= 0) {
      retPill.textContent = 'No API Key';
      retPill.className = 'pill num';
    } else {
      retPill.textContent = fmtSignedPct(retPct);
      retPill.className = 'pill num blur-sensitive ' + (retPct > 0.005 ? 'pos' : (retPct < -0.005 ? 'neg' : ''));
    }
  }

  const holdingsVal = state.holdings.reduce((s, h) => s + Number(h.valueUsd || 0), 0);
  const totalCash = Number.isFinite(state.cashUsd) && state.cashUsd >= 0
    ? (state.cashUsd > 0 || eq <= 0 ? state.cashUsd : Math.max(0, eq - holdingsVal))
    : Math.max(0, eq - holdingsVal);

  const cashEl = document.getElementById('pf-cash-val');
  if (cashEl) cashEl.textContent = fmtMoney(totalCash);

  const profEl = document.getElementById('pf-profit-val');
  if (profEl) {
    profEl.textContent = nc > 0 && Math.abs(tp) >= 0.005
      ? `${fmtSignedMoney(tp)} (${fmtSignedPct(retPct)})`
      : fmtSignedMoney(tp);
    profEl.className = 'kpi-v num blur-sensitive' + (tp > 0.005 ? ' pos' : (tp < -0.005 ? ' neg' : ''));
  }

  const netCapEl = document.getElementById('pf-net-cap');
  if (netCapEl) netCapEl.textContent = fmtMoney(nc);

  const chartPctEl = document.getElementById('pf-chart-pct');
  if (chartPctEl) {
    chartPctEl.textContent = fmtSignedPct(retPct);
    chartPctEl.style.color = retPct > 0.005 ? 'var(--pos)' : (retPct < -0.005 ? 'var(--neg)' : 'var(--ink-3)');
  }

  // Allocation breakdown
  let coinsPct = 0, readyPct = 0, resPct = 0;
  let reservedUsd = 0, readyUsd = 0;
  if (eq > 0) {
    const resTarget = Math.min(0.8, Math.max(0, Number(state.calibration.reservePct || 20) / 100));
    reservedUsd = Math.min(totalCash, eq * resTarget);
    readyUsd = Math.max(0, totalCash - reservedUsd);
    coinsPct = Math.max(0, Math.min(100, (holdingsVal / eq) * 100));
    resPct = Math.max(0, Math.min(100 - coinsPct, (reservedUsd / eq) * 100));
    readyPct = Math.max(0, 100 - coinsPct - resPct);
  }
  const setRing = (segId, arcId, pctId, valId, pct, usd) => {
    const seg = document.getElementById(segId);
    const arc = document.getElementById(arcId);
    const pl = document.getElementById(pctId);
    const vl = document.getElementById(valId);
    if (seg) seg.style.width = pct.toFixed(1) + '%';
    if (arc) arc.setAttribute('stroke-dashoffset', (88 * (1 - pct / 100)).toFixed(1));
    if (pl) pl.textContent = Math.round(pct) + '%';
    if (vl) vl.textContent = fmtMoney(usd);
  };
  setRing('alloc-seg-coins', 'ring-coins-arc', 'ring-coins-pct', 'alloc-coins-val', coinsPct, holdingsVal);
  setRing('alloc-seg-ready', 'ring-ready-arc', 'ring-ready-pct', 'alloc-ready-val', readyPct, readyUsd);
  setRing('alloc-seg-reserve', 'ring-res-arc', 'ring-res-pct', 'alloc-res-val', resPct, reservedUsd);

  // Recent P&L bars from monthly statements or current trading profit
  const mKeys = Object.keys(MONTHS).sort().slice(-7);
  const barVals = mKeys.length
    ? mKeys.map(k => Number(MONTHS[k].pnl || 0))
    : [0, 0, 0, 0, 0, 0, tp];
  while (barVals.length < 7) barVals.unshift(0);
  const maxBar = Math.max(1, ...barVals.map(v => Math.abs(v)));
  const barsSvg = document.getElementById('pf-7d-bars');
  if (barsSvg) {
    barsSvg.innerHTML = barVals.map((v, i) => {
      const h = Math.abs(v) < 0.005 ? 3 : Math.max(4, (Math.abs(v) / maxBar) * 20);
      const y = v >= 0 ? 24 - h : 24;
      const fill = Math.abs(v) < 0.005 ? 'var(--outline-strong)' : (v > 0 ? 'var(--ch-pos)' : 'var(--ch-neg)');
      return `<rect x="${i * 25 + 4}" y="${y.toFixed(1)}" width="16" height="${h.toFixed(1)}" rx="4" fill="${fill}" opacity="${i === 6 ? '1' : '0.8'}"/>`;
    }).join('') + `<line x1="0" y1="24" x2="180" y2="24" stroke="var(--outline-strong)"/>`;
  }

  // Mini equity curve
  const p = buildEquitySeries(12);
  const W = 262, H = 104, pad = 8;
  const minP = Math.min(...p), maxP = Math.max(...p);
  const flat = Math.abs(maxP - minP) < 1e-6;
  const sx = i => pad + (i / (p.length - 1)) * (W - pad * 2);
  const sy = v => flat ? (H * 0.56) : (pad + (1 - (v - minP) / (maxP - minP)) * (H - pad * 2));
  const pfPts = p.map((v, i) => [sx(i), sy(v)]);
  const pp = smoothPath(pfPts);
  const miniSvg = document.getElementById('pf-mini-svg');
  if (miniSvg) {
    const col = tp < -0.005 ? 'var(--ch-neg)' : 'var(--ch-pos)';
    miniSvg.innerHTML = `
      <defs><linearGradient id="pfMG" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="${col}" stop-opacity="${eq > 0 ? '0.24' : '0.06'}"/><stop offset="100%" stop-color="${col}" stop-opacity="0"/></linearGradient></defs>
      <line x1="${pad}" y1="34" x2="${W - pad}" y2="34" stroke="var(--grid-line)"/>
      <line x1="${pad}" y1="70" x2="${W - pad}" y2="70" stroke="var(--grid-line)"/>
      <path d="${pp} L ${sx(p.length - 1).toFixed(1)} ${H - pad} L ${pad} ${H - pad} Z" fill="url(#pfMG)"/>
      <path d="${pp}" fill="none" stroke="${eq > 0 ? col : 'var(--outline-strong)'}" stroke-width="2.2" stroke-linecap="round"/>
      <circle cx="${sx(p.length - 1).toFixed(1)}" cy="${sy(p[p.length - 1]).toFixed(1)}" r="3.6" fill="${eq > 0 ? col : 'var(--ink-3)'}"/>`;
    attachChartHover('wrap-pf-mini', 'pf-mini-svg', 'tip-pf-mini', pfPts, p.map((_, i) => `Pt ${i + 1}`), i => fmtMoney(p[i]), col);
  }

  if (state.expandedList.includes('portfolio')) renderPfFull(state.pfTf);
}

function renderPfFull(tf) {
  const eq = Number(state.equityUsd || 0);
  const nc = Number(state.netCapitalUsd || 0);
  const tp = Number(state.tradingProfitUsd || 0);
  const retPct = nc > 0 ? (tp / nc) * 100 : 0;
  const btc = COINS.find(c => c.sym === 'BTC');
  const btcChg = btc ? Number(btc.chg || 0) : 0;

  const expVal = document.getElementById('pf-exp-val');
  if (expVal) expVal.textContent = fmtMoney(eq);
  const expRet = document.getElementById('pf-exp-ret-pill');
  if (expRet) {
    expRet.textContent = 'Portfolio ' + fmtSignedPct(retPct);
    expRet.className = 'pill num ' + (retPct > 0.005 ? 'pos' : (retPct < -0.005 ? 'neg' : ''));
  }
  const expBtc = document.getElementById('pf-exp-btc-pill');
  if (expBtc) expBtc.textContent = 'BTC ' + fmtSignedPct(btcChg);

  const mList = Object.values(MONTHS);
  const grossSum = mList.length ? mList.reduce((s, m) => s + Number(m.gross || 0), 0) : Math.max(0, tp);
  const feesSum = mList.length ? mList.reduce((s, m) => s + Number(m.fees || 0), 0) : 0;

  const gEl = document.getElementById('pf-exp-gross');
  if (gEl) { gEl.textContent = fmtSignedMoney(grossSum); gEl.style.color = grossSum > 0.005 ? 'var(--pos)' : 'var(--ink-1)'; }
  const fEl = document.getElementById('pf-exp-fees');
  if (fEl) fEl.textContent = fmtSignedMoney(feesSum);
  const pEl = document.getElementById('pf-exp-pure');
  if (pEl) { pEl.textContent = fmtSignedMoney(tp); pEl.style.color = tp > 0.005 ? 'var(--pos)' : (tp < -0.005 ? 'var(--neg)' : 'var(--ink-1)'); }
  const dEl = document.getElementById('pf-drift-val');
  if (dEl) {
    dEl.textContent = fmtMoney(state.driftUsd || 0);
    dEl.style.color = Math.abs(state.driftUsd || 0) < 0.005 ? 'var(--pos)' : 'var(--warn)';
  }

  const countMap = { '1D': 10, '1W': 10, '1M': 14, '3M': 15, 'ALL': 16 };
  const p = buildEquitySeries(countMap[tf] || 14);
  const btcSeries = (btc && Array.isArray(btc.series) && btc.series.length >= 2) ? btc.series : null;
  const baseVal = p[0] > 0 ? p[0] : (eq > 0 ? eq : 0);
  const b = p.map((_, i) => {
    if (!btcSeries || baseVal <= 0) return baseVal;
    const idx = Math.min(btcSeries.length - 1, Math.round((i / Math.max(1, p.length - 1)) * (btcSeries.length - 1)));
    return baseVal * (btcSeries[idx] / Math.max(0.0001, btcSeries[0]));
  });

  const W = 800, H = 220, pL = 10, pR = 68, pT = 16, pB = 24;
  const allVals = [...p, ...b];
  let minV = Math.min(...allVals), maxV = Math.max(...allVals);
  const flat = Math.abs(maxV - minV) < 1e-6;
  if (flat) {
    minV = Math.max(0, minV - 10);
    maxV = maxV + 10;
  } else {
    const padSpan = (maxV - minV) * 0.08;
    minV = Math.max(0, minV - padSpan);
    maxV = maxV + padSpan;
  }
  const sx = i => pL + (i / (p.length - 1)) * (W - pL - pR);
  const sy = v => flat && eq <= 0 ? (H - pB - 20) : (pT + (1 - (v - minV) / Math.max(1e-6, maxV - minV)) * (H - pT - pB));
  const pfFullPts = p.map((v, i) => [sx(i), sy(v)]);
  const pp = smoothPath(pfFullPts), bp = smoothPath(b.map((v, i) => [sx(i), sy(v)]));

  let grid = '';
  for (let i = 0; i < 4; i++) {
    const val = eq <= 0 && flat ? 0 : (minV + ((maxV - minV) * (3 - i)) / 3);
    const y = pT + (i / 3) * (H - pT - pB);
    const lbl = val >= 1000 ? ('$' + (val / 1000).toFixed(2) + 'k') : fmtMoney(val);
    grid += `<line x1="${pL}" y1="${y.toFixed(1)}" x2="${W - pR}" y2="${y.toFixed(1)}" stroke="var(--grid-line)"/><text x="${W - pR + 6}" y="${(y + 4).toFixed(1)}" fill="var(--ink-3)" font-size="10.5">${lbl}</text>`;
  }

  const col = tp < -0.005 ? 'var(--ch-neg)' : 'var(--ch-pos)';
  const fullSvg = document.getElementById('pf-full-svg');
  if (fullSvg) {
    fullSvg.innerHTML = `<defs><linearGradient id="pfFG" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="${col}" stop-opacity="${eq > 0 ? '0.24' : '0.06'}"/><stop offset="100%" stop-color="${col}" stop-opacity="0"/></linearGradient></defs>${grid}<path d="${pp} L ${sx(p.length - 1).toFixed(1)} ${H - pB} L ${pL} ${H - pB} Z" fill="url(#pfFG)"/><path d="${bp}" fill="none" stroke="var(--bench)" stroke-width="1.6" stroke-dasharray="5 5"/><path d="${pp}" fill="none" stroke="${eq > 0 ? col : 'var(--outline-strong)'}" stroke-width="2.5" stroke-linecap="round"/><circle cx="${sx(p.length - 1).toFixed(1)}" cy="${sy(p[p.length - 1]).toFixed(1)}" r="4.5" fill="${eq > 0 ? col : 'var(--ink-3)'}"/>`;
    attachChartHover('wrap-pf-full', 'pf-full-svg', 'tip-pf-full', pfFullPts, p.map((_, i) => `${tf} #${i + 1}`), i => fmtMoney(p[i]), col);
  }

  const mEntries = Object.entries(MONTHS).sort((a, b) => a[0].localeCompare(b[0])).slice(-5);
  const bars = mEntries.length
    ? mEntries.map(([k, m]) => [k, Number(m.pnl || 0)])
    : [['Now', tp]];
  const maxB = Math.max(1, ...bars.map(d => Math.abs(d[1])));
  const expBars = document.getElementById('pf-exp-bars');
  if (expBars) {
    const stepW = Math.floor(330 / Math.max(1, bars.length));
    expBars.innerHTML = bars.map((d, i) => {
      const h = Math.abs(d[1]) < 0.005 ? 4 : Math.max(6, (Math.abs(d[1]) / maxB) * 44);
      const y = d[1] >= 0 ? 56 - h : 56;
      const x = 18 + i * stepW;
      const fill = Math.abs(d[1]) < 0.005 ? 'var(--outline-strong)' : (d[1] > 0 ? 'var(--ch-pos)' : 'var(--ch-neg)');
      return `<rect x="${x}" y="${y.toFixed(1)}" width="34" height="${h.toFixed(1)}" rx="7" fill="${fill}"/><text x="${x + 17}" y="76" text-anchor="middle" fill="var(--ink-3)" font-size="10.2">${escHtml(d[0])}</text>`;
    }).join('') + `<line x1="0" y1="56" x2="360" y2="56" stroke="var(--outline-strong)"/>`;
  }
}

function renderActivityCard() {
  const topPill = document.getElementById('act-top-pill');
  const scanLbl = document.getElementById('lc-scan-lbl');
  const calLbl = document.getElementById('lc-cal-lbl');
  const hl = document.getElementById('lc-headline');
  const strip = document.getElementById('lc-driver-strip');
  const gaugePill = document.getElementById('lc-gauge-pill');

  if (topPill) {
    if (!state.apiKeyConnected) {
      topPill.innerHTML = '<span class="pulse-dot info"></span>Passive Scan';
      topPill.className = 'pill info';
    } else if (state.paused) {
      topPill.innerHTML = 'Paused';
      topPill.className = 'pill warn';
    } else {
      topPill.innerHTML = '<span class="pulse-dot"></span>Active';
      topPill.className = 'pill pos';
    }
  }
  if (scanLbl) {
    scanLbl.textContent = fmtLocalClock(state.engine.lastCycleMs) + ' \u00b7 ' + (
      !state.apiKeyConnected ? 'Passive market scan' : (state.paused ? 'Orders paused \u00b7 Quotes live' : 'Scanning Halal Spot')
    );
  }
  if (calLbl) {
    calLbl.textContent = state.calibration.status === 'ready'
      ? ((state.calibration.barsProcessed || 0) + ' bars ready')
      : (state.calibration.status === 'calibrating' ? 'Calibrating' : 'Uncalibrated');
  }
  if (hl) {
    hl.textContent = state.activityHeadline
      ? sanitizeCopy(state.activityHeadline)
      : (state.apiKeyConnected
          ? 'Spot balances synced. Monitoring approved Halal pairs with protective floors.'
          : 'Connect your Binance API key in Account to sync Spot balances and run initial calibration.');
  }
  if (strip) {
    const chips = Array.isArray(state.activityChips) && state.activityChips.length
      ? state.activityChips
      : ['1x Halal Spot', 'Reserve ' + (state.calibration.reservePct || 20) + '%', 'Cap ' + (state.calibration.perCoinCapPct || 12) + '%'];
    strip.innerHTML = chips.map((ch, idx) => `<span class="drv-chip${idx === 0 && state.apiKeyConnected ? ' pos' : ''}">${escHtml(ch)}</span>`).join('');
  }
  if (gaugePill) {
    gaugePill.textContent = state.apiKeyConnected ? (state.paused ? 'Paused' : 'Armed') : 'Standby';
    gaugePill.className = 'pill num ' + (state.apiKeyConnected ? (state.paused ? 'warn' : 'pos') : '');
  }

  // Feed items from backend activity events or live quotes
  const feedEl = document.getElementById('activity-feed-list');
  const tbody = document.getElementById('act-tbody');
  let events = Array.isArray(state.activityEvents) ? state.activityEvents.slice(0, 12) : [];

  if (!events.length && COINS.some(c => c.price > 0)) {
    events = COINS.filter(c => c.price > 0).slice(0, 4).map(c => {
      const isHeld = c.group === 'holding';
      return {
        tsMs: Date.now(),
        kind: isHeld ? 'hold' : 'watch',
        sym: c.sym,
        title: (isHeld ? 'Holding ' : 'Watching ') + c.name + ' (' + fmtPrice(c.price) + ')',
        detail: 'Floor ' + c.floor + ' \u00b7 Target ' + c.target,
        signal: fmtSignedPct(c.chg),
        status: isHeld ? 'Active hold' : 'Watching'
      };
    });
  }

  if (feedEl) {
    if (!events.length) {
      feedEl.innerHTML = `<div class="empty-box"><div class="empty-box-title">No activity events yet</div><div class="empty-box-sub">Connect your Binance API key under Account to sync balances and begin live calibration.</div></div>`;
    } else {
      feedEl.innerHTML = events.slice(0, 4).map(ev => {
        const sym = COIN_META.some(m => m[0] === ev.sym) ? ev.sym : 'BTC';
        const kind = String(ev.kind || 'watch').toLowerCase();
        const badgeCls = kind === 'trade' ? 'pos' : (kind === 'hold' ? 'info' : '');
        const badgeTxt = ev.signal || (kind === 'trade' ? 'Filled' : (kind === 'hold' ? 'Hold' : 'Watch'));
        return `<div class="grp-item feed-item">
          <span class="feed-time">${escHtml(fmtLocalClock(ev.tsMs))}</span>
          <img class="coin-ic-sm" src="${ICONS[sym]}" alt="${escHtml(sym)}">
          <div class="feed-body">
            <div class="feed-title">${escHtml(ev.title || sym)}</div>
            <div class="feed-sub">${escHtml(ev.detail || 'Spot observation')}</div>
          </div>
          <span class="pill ${badgeCls} feed-pill-end num">${escHtml(badgeTxt)}</span>
        </div>`;
      }).join('');
    }
  }

  if (tbody) {
    const filtered = events.filter(ev => state.actFilter === 'all' || String(ev.kind || 'watch').toLowerCase() === state.actFilter);
    if (!filtered.length) {
      tbody.innerHTML = `<tr><td class="span-full" colspan="6" data-label="Status">No matching activity events recorded yet.</td></tr>`;
    } else {
      tbody.innerHTML = filtered.map(ev => {
        const kind = String(ev.kind || 'watch').toLowerCase();
        const sym = ev.sym || 'SPOT';
        const stLbl = ev.status || (kind === 'trade' ? 'Verified' : (kind === 'hold' ? 'Active hold' : 'Watching'));
        const stCls = kind === 'trade' ? 'pos' : (kind === 'hold' ? 'info' : '');
        return `<tr data-kind="${escHtml(kind)}">
          <td class="num" data-label="Time">${escHtml(fmtLocalStamp(ev.tsMs))}</td>
          <td data-label="Coin"><strong>${escHtml(sym)}</strong></td>
          <td class="span-full" data-label="Decision">${escHtml(ev.title || '')}${ev.detail ? ' \u00b7 ' + escHtml(ev.detail) : ''}</td>
          <td data-label="Type"><span class="drv-chip">${escHtml(kind.toUpperCase())}</span></td>
          <td class="r num" data-label="Signal">${escHtml(ev.signal || 'Live')}</td>
          <td class="r" data-label="Status"><span class="pill ${stCls}">${escHtml(stLbl)}</span></td>
        </tr>`;
      }).join('');
    }
  }
}

function renderHoldingsCard() {
  const listEl = document.getElementById('holdings-list');
  const totPill = document.getElementById('holdings-total-pill');
  const pnlPill = document.getElementById('holdings-pnl-pill');
  const armedPill = document.getElementById('holdings-armed-pill');
  const kpiPnl = document.getElementById('hold-kpi-pnl');
  const kpiShare = document.getElementById('hold-kpi-share');
  const kpiFloors = document.getElementById('hold-kpi-floors');
  const kpiCap = document.getElementById('hold-kpi-cap');

  const holds = Array.isArray(state.holdings) ? state.holdings.filter(h => Number(h.qty || 0) > 0 || Number(h.valueUsd || 0) > 0) : [];
  const totalVal = holds.reduce((s, h) => s + Number(h.valueUsd || 0), 0);
  const totalPnl = holds.reduce((s, h) => s + Number(h.pnlUsd || 0), 0);

  if (totPill) totPill.textContent = fmtMoney(totalVal);
  if (pnlPill) {
    pnlPill.textContent = fmtSignedMoney(totalPnl);
    pnlPill.className = 'pill num blur-sensitive ' + (totalPnl > 0.005 ? 'pos' : (totalPnl < -0.005 ? 'neg' : ''));
  }
  if (armedPill) {
    armedPill.textContent = holds.length + ' active';
    armedPill.className = holds.length ? 'pill pos' : 'pill';
  }
  if (kpiPnl) {
    kpiPnl.textContent = fmtSignedMoney(totalPnl);
    kpiPnl.className = 'kpi-v num blur-sensitive' + (totalPnl > 0.005 ? ' pos' : (totalPnl < -0.005 ? ' neg' : ''));
  }
  const sharePct = state.equityUsd > 0 ? Math.min(100, (totalVal / state.equityUsd) * 100) : 0;
  if (kpiShare) kpiShare.textContent = sharePct.toFixed(1) + '% Spot';
  if (kpiFloors) kpiFloors.textContent = holds.length ? (holds.length + ' / ' + holds.length + ' armed') : 'Standby';
  if (kpiCap) kpiCap.textContent = (state.calibration.perCoinCapPct || 12) + '% max';

  if (!listEl) return;
  if (!holds.length) {
    const msg = state.apiKeyConnected
      ? 'Spot wallet synced with zero open coin positions. Ready cash remains protected until an entry qualifies.'
      : 'No Spot holdings yet. Connect your Binance API key to sync balances and run initial calibration.';
    const btnHtml = state.apiKeyConnected
      ? ''
      : `<button class="btn btn-sm btn-filled" data-goto-keys="1">Connect API Key</button>`;
    listEl.innerHTML = `<div class="empty-box"><div class="empty-box-title">No Spot holdings yet</div><div class="empty-box-sub">${escHtml(msg)}</div>${btnHtml}</div>`;
    listEl.querySelectorAll('[data-goto-keys]').forEach(b => b.addEventListener('click', e => {
      e.stopPropagation();
      jumpToExchangeKeys();
    }));
  } else {
    listEl.innerHTML = `<div class="grp-list">` + holds.map(h => {
      const coin = COINS.find(c => c.sym === h.sym) || { sym: h.sym, name: h.sym, series: [h.priceUsd, h.priceUsd], floor: fmtPrice(h.priceUsd * 0.97), target: fmtPrice(h.priceUsd * 1.04) };
      const icon = ICONS[h.sym] || ICONS.BTC;
      const pnlUsd = Number(h.pnlUsd || 0);
      const pnlPct = Number(h.pnlPct || 0);
      const allocPct = Number(h.allocPct || (state.equityUsd > 0 ? (Number(h.valueUsd || 0) / state.equityUsd) * 100 : 0));
      const sparkHtml = areaSpark(coin.series && coin.series.length >= 2 ? coin.series : [h.priceUsd, h.priceUsd], 104, 36, pnlUsd >= 0 ? 'var(--ch-info)' : 'var(--ch-neg)', 'hs_' + h.sym);
      return `<button class="grp-item hold-btn" data-open-holding="${escHtml(h.sym)}">
        <div class="hb-top">
          <div class="coin-id">
            <img class="coin-ic" src="${icon}" alt="${escHtml(coin.name)}">
            <div>
              <div class="coin-cell-name">${escHtml(coin.name)} <span class="muted-caption">${escHtml(h.sym)}</span></div>
              <div class="num muted-body">${escHtml(fmtQty(h.qty, h.sym))} \u00b7 ${allocPct.toFixed(1)}%</div>
            </div>
          </div>
          <div class="hb-right">
            <div class="display num blur-sensitive alloc-val">${fmtMoney(h.valueUsd)}</div>
            <div class="num blur-sensitive" style="font-size:11.3px;font-weight:600;color:${pnlUsd >= 0 ? 'var(--pos)' : 'var(--neg)'}">${fmtSignedMoney(pnlUsd)} (${fmtSignedPct(pnlPct)})</div>
          </div>
        </div>
        <div class="corridor-row">
          <div class="corridor-main">
            <div class="corridor-labels num">
              <span>Floor ${escHtml(coin.floor)}</span>
              <span>Now ${fmtPrice(h.priceUsd || coin.price)}</span>
              <span>Target ${escHtml(coin.target)}</span>
            </div>
            <div class="corridor-track"><div class="corridor-fill" style="left:0;width:50%;"></div><div class="corridor-pin" style="left:50%;"></div></div>
          </div>
          <div class="corridor-spark">${sparkHtml}</div>
        </div>
      </button>`;
    }).join('') + `</div>`;
    listEl.querySelectorAll('[data-open-holding]').forEach(b => b.addEventListener('click', e => {
      e.stopPropagation();
      state.activeHolding = b.dataset.openHolding;
      toggleCard('holdings', true);
    }));
  }

  if (state.expandedList.includes('holdings')) renderHoldingsExpanded();
}

function renderHoldingsExpanded() {
  const host = document.getElementById('expand-holdings');
  if (!host) return;
  const holds = Array.isArray(state.holdings) ? state.holdings.filter(h => Number(h.qty || 0) > 0 || Number(h.valueUsd || 0) > 0) : [];
  if (!holds.length) {
    host.innerHTML = `<div class="empty-box"><div class="empty-box-title">No held positions to inspect</div><div class="empty-box-sub">Once your connected Spot wallet holds an approved Halal asset, its live protective corridor, cost basis, and trade log appear here.</div></div>`;
    return;
  }
  const syms = holds.map(h => h.sym);
  if (!syms.includes(state.activeHolding)) state.activeHolding = syms[0];
  renderDeepCard('expand-holdings', state.activeHolding, syms, 'holding');
}

function renderDeepCard(targetId, sym, switchList, kind) {
  const host = document.getElementById(targetId);
  if (!host) return;
  const c = COINS.find(x => x.sym === sym) || COINS[0];
  const W = 430, H = 148, pad = 14;
  const rawSeries = Array.isArray(c.series) && c.series.length >= 2 ? c.series : [c.price || 0, c.price || 0];
  const minS = Math.min(...rawSeries), maxS = Math.max(...rawSeries);
  const flat = Math.abs(maxS - minS) < 1e-9;
  const minV = flat ? minS - 1 : minS * 0.996;
  const maxV = flat ? maxS + 1 : maxS * 1.004;
  const pts = rawSeries.map((v, i) => [
    pad + (i / (rawSeries.length - 1)) * (W - pad * 2),
    flat ? (H * 0.52) : (pad + (1 - (v - minV) / (maxV - minV)) * (H - pad * 2))
  ]);
  const line = smoothPath(pts), last = pts[pts.length - 1];
  const col = c.chg >= 0 ? 'var(--ch-pos)' : 'var(--ch-neg)';
  const floorY = H * 0.72;
  const pills = switchList.map(s => `<button class="conn-btn" data-sw-${kind}="${escHtml(s)}" data-on="${s === c.sym ? '1' : '0'}">${escHtml(s)}</button>`).join('');
  const hRows = Array.isArray(c.headlines) && c.headlines.length
    ? c.headlines.map(h => `<div class="grp-item muted-body"><span class="num muted-caption">${escHtml(h[0])}</span> \u00b7 ${escHtml(h[1])}</div>`).join('')
    : `<div class="grp-item muted-caption">Monitoring live Spot candle closes and volume balance.</div>`;
  const tRows = Array.isArray(c.trades) && c.trades.length
    ? c.trades.map(t => `<div class="grp-item mini-row"><div class="row-left"><strong>${escHtml(t[1])}</strong><div class="muted-caption">${escHtml(t[0])}</div></div><span class="pill pos num">${escHtml(t[2])}</span></div>`).join('')
    : `<div class="grp-item muted-caption">No recorded Spot fills on ${escHtml(c.name)} yet.</div>`;

  host.innerHTML = `
    <div class="exp-toolbar">
      <div class="coin-id">
        <img class="coin-ic-lg" src="${ICONS[c.sym] || ICONS.BTC}" alt="${escHtml(c.name)}">
        <div>
          <strong class="display exp-hero-val">${escHtml(c.name)} (${escHtml(c.sym)})</strong>
          <div class="muted-body num">${fmtPrice(c.price)} \u00b7 <span style="color:${c.chg >= 0 ? 'var(--pos)' : 'var(--neg)'}">${fmtSignedPct(c.chg)}</span> \u00b7 Floor ${escHtml(c.floor)}</div>
        </div>
      </div>
      <div class="conn-group sm">${pills}</div>
    </div>
    <div class="exp-3col">
      <div class="tonal-well">
        <svg class="responsive-svg" viewBox="0 0 ${W} ${H}">
          <line x1="${pad}" y1="${floorY.toFixed(1)}" x2="${W - pad}" y2="${floorY.toFixed(1)}" stroke="var(--ch-warn)" stroke-dasharray="4 4" stroke-width="1.2"/>
          <text x="${pad + 4}" y="${(floorY - 5).toFixed(1)}" fill="var(--warn)" font-size="10">Floor ${escHtml(c.floor)}</text>
          <path d="${line} L ${last[0].toFixed(1)} ${H - pad} L ${pts[0][0].toFixed(1)} ${H - pad} Z" fill="${col}" fill-opacity="0.14"/>
          <path d="${line}" fill="none" stroke="${col}" stroke-width="2.2" stroke-linecap="round"/>
          <circle cx="${last[0].toFixed(1)}" cy="${last[1].toFixed(1)}" r="3.8" fill="${col}"/>
        </svg>
        <div class="kv-2">
          <div class="kv-b"><div class="kpi-k">Quantity</div><div class="kpi-v num">${escHtml(c.qty)}</div></div>
          <div class="kv-b"><div class="kpi-k">Avg Entry</div><div class="kpi-v num blur-sensitive">${escHtml(c.avg)}</div></div>
          <div class="kv-b"><div class="kpi-k">Value</div><div class="kpi-v num blur-sensitive">${escHtml(c.value)}</div></div>
          <div class="kv-b"><div class="kpi-k">P&amp;L</div><div class="kpi-v num blur-sensitive">${escHtml(c.pnl)}</div></div>
        </div>
      </div>
      <div class="tonal-well">
        <div class="section-heading">Protective Plan &amp; Telemetry</div>
        <div class="grp-list">
          <div class="grp-item muted-body"><strong style="color:var(--pos)">Target corridor:</strong> ${escHtml(c.target)} \u00b7 ${escHtml(c.planUp)}</div>
          <div class="grp-item muted-body"><strong style="color:var(--warn)">Protective floor:</strong> ${escHtml(c.floor)} \u00b7 ${escHtml(c.planDn)}</div>
          ${hRows}
        </div>
      </div>
      <div class="tonal-well">
        <div class="section-heading">Trades &amp; P&amp;L</div>
        <div class="grp-list">${tRows}</div>
      </div>
    </div>`;

  host.querySelectorAll(`[data-sw-${kind}]`).forEach(btn => btn.addEventListener('click', e => {
    e.stopPropagation();
    const val = btn.dataset['sw' + kind[0].toUpperCase() + kind.slice(1)];
    if (kind === 'holding') state.activeHolding = val; else state.activeCoin = val;
    renderDeepCard(targetId, val, switchList, kind);
    saveWorkspace();
  }));
}

function renderCoinsTable() {
  const heldCount = COINS.filter(c => c.group === 'holding').length;
  const cfAll = document.getElementById('cf-all-btn');
  const cfHeld = document.getElementById('cf-held-btn');
  const cfWatch = document.getElementById('cf-watch-btn');
  if (cfAll) cfAll.textContent = 'All ' + COINS.length;
  if (cfHeld) cfHeld.textContent = 'Held ' + heldCount;
  if (cfWatch) cfWatch.textContent = 'Watch ' + (COINS.length - heldCount);

  const tbody = document.getElementById('coins-tbody');
  if (!tbody) return;
  const rows = COINS.filter(c => {
    if (state.coinFilter !== 'all' && c.group !== state.coinFilter) return false;
    if (!state.coinSearch) return true;
    const s = state.coinSearch.toLowerCase();
    return c.name.toLowerCase().includes(s) || c.sym.toLowerCase().includes(s);
  });
  tbody.innerHTML = rows.map(c => {
    const col = c.price <= 0 ? 'var(--outline-strong)' : (c.chg >= 0 ? 'var(--ch-pos)' : 'var(--ch-neg)');
    const inkCol = c.chg >= 0 ? 'var(--pos)' : 'var(--neg)';
    const sigW = Math.max(0, Math.min(100, Number(c.signal || 0)));
    return `<tr class="c-row" data-open-coin="${escHtml(c.sym)}">
      <td>
        <div class="coin-cell-wrap">
          <img class="coin-ic-sm" src="${ICONS[c.sym]}" alt="${escHtml(c.name)}">
          <div class="coin-cell-text">
            <div class="coin-cell-name">${escHtml(c.name)}</div>
            <div class="coin-cell-sub">${escHtml(c.short)}</div>
          </div>
        </div>
      </td>
      <td class="hide-narrow-col"><span class="sig-meter"><span class="sig-fill" data-sig="${escHtml(c.sym)}" style="width:${sigW}%;background:${c.sigCol};"></span></span></td>
      <td class="r hide-narrow-col">${areaSpark(c.series, 56, 22, col, 'sp_' + c.sym)}</td>
      <td class="r">
        <div class="num coin-cell-name" data-price="${escHtml(c.sym)}">${fmtPrice(c.price)}</div>
        <div class="num muted-caption" data-chg="${escHtml(c.sym)}" style="color:${c.price > 0 ? inkCol : 'var(--ink-3)'}">${c.price > 0 ? fmtSignedPct(c.chg) : 'Syncing'}</div>
      </td>
    </tr>`;
  }).join('') || `<tr><td colspan="4" class="muted-caption" style="text-align:center;padding:14px;">No coins match "${escHtml(state.coinSearch)}".</td></tr>`;

  tbody.querySelectorAll('[data-open-coin]').forEach(tr => tr.addEventListener('click', e => {
    e.stopPropagation();
    state.activeCoin = tr.dataset.openCoin;
    toggleCard('coins', true);
  }));
}

function renderLearnCharts() {
  const bars = Number(state.calibration.barsProcessed || 0);
  const ready = state.calibration.status === 'ready';
  const calPct = ready ? 100 : Math.min(95, Math.round((bars / 180) * 100));
  const resPct = Number(state.calibration.reservePct || 20);
  const capPct = Number(state.calibration.perCoinCapPct || 12);

  const topPill = document.getElementById('learn-top-pill');
  if (topPill) {
    topPill.textContent = ready ? ('Ready \u00b7 ' + bars + ' bars') : (state.calibration.status === 'calibrating' ? 'Calibrating' : 'Uncalibrated');
    topPill.className = 'pill num ' + (ready ? 'pos' : (state.calibration.status === 'calibrating' ? 'warn' : ''));
  }
  const stLbl = document.getElementById('learn-status-lbl');
  if (stLbl) stLbl.textContent = ready ? 'Calibrated on live candles' : 'Awaiting initial calibration';
  const bLbl = document.getElementById('learn-bars-lbl');
  if (bLbl) bLbl.textContent = bars + ' bars';

  const setBar = (valId, fillId, pct) => {
    const v = document.getElementById(valId);
    const f = document.getElementById(fillId);
    if (v) v.textContent = pct + '%';
    if (f) f.style.width = Math.max(0, Math.min(100, pct)) + '%';
  };
  setBar('pat-cal-val', 'pat-cal-fill', calPct);
  setBar('pat-res-val', 'pat-res-fill', resPct);
  setBar('pat-cap-val', 'pat-cap-fill', capPct);

  const series = ready
    ? Array.from({ length: 9 }, (_, i) => Math.round(bars * ((i + 1) / 9)))
    : Array.from({ length: 9 }, () => 0);
  const W = 320, H = 82, p = 8;
  const maxS = Math.max(1, ...series);
  const sx = i => p + (i / (series.length - 1)) * (W - p * 2);
  const sy = v => ready ? (p + (1 - v / maxS) * (H - p * 2)) : (H - p - 12);
  const pts = series.map((v, i) => [sx(i), sy(v)]);
  const pa = smoothPath(pts);
  const svg = document.getElementById('learn-mini-svg');
  if (svg) {
    svg.innerHTML = `<defs><linearGradient id="lgM" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="var(--ch-pos)" stop-opacity="${ready ? '0.24' : '0.06'}"/><stop offset="100%" stop-color="var(--ch-pos)" stop-opacity="0"/></linearGradient></defs><line x1="${p}" y1="30" x2="${W - p}" y2="30" stroke="var(--grid-line)"/><line x1="${p}" y1="60" x2="${W - p}" y2="60" stroke="var(--grid-line)"/><path d="${pa} L ${sx(series.length - 1).toFixed(1)} ${H - p} L ${p} ${H - p} Z" fill="url(#lgM)"/><path d="${pa}" fill="none" stroke="${ready ? 'var(--ch-pos)' : 'var(--outline-strong)'}" stroke-width="2.2" stroke-linecap="round"/><circle cx="${sx(series.length - 1).toFixed(1)}" cy="${sy(series[series.length - 1]).toFixed(1)}" r="3.4" fill="${ready ? 'var(--ch-pos)' : 'var(--ink-3)'}"/>`;
    attachChartHover('wrap-learn-mini', 'learn-mini-svg', 'tip-learn-mini', pts, series.map((_, i) => `Step ${i + 1}`), i => series[i] + ' bars', 'var(--ch-pos)');
  }

  if (state.expandedList.includes('learning')) renderLearnFull();
}

function renderLearnFull() {
  const bars = Number(state.calibration.barsProcessed || 0);
  const ready = state.calibration.status === 'ready';
  const kvSt = document.getElementById('learn-kv-status');
  if (kvSt) kvSt.textContent = ready ? 'Ready' : (state.calibration.status === 'calibrating' ? 'Calibrating' : 'Uncalibrated');
  const kvBars = document.getElementById('learn-kv-bars');
  if (kvBars) kvBars.textContent = String(bars);
  const kvAtoms = document.getElementById('learn-kv-atoms');
  if (kvAtoms) kvAtoms.textContent = String(state.learning.atoms || 0);
  const kvOut = document.getElementById('learn-kv-outcomes');
  if (kvOut) kvOut.textContent = String(state.learning.outcomesMatured || 0);
  const gRes = document.getElementById('learn-guard-res');
  if (gRes) gRes.textContent = (state.calibration.reservePct || 20) + '%';
  const gCap = document.getElementById('learn-guard-cap');
  if (gCap) gCap.textContent = (state.calibration.perCoinCapPct || 12) + '%';
  const sumEl = document.getElementById('learn-exp-summary');
  if (sumEl) {
    sumEl.textContent = state.calibration.summary
      ? sanitizeCopy(state.calibration.summary)
      : 'Connect your Binance API key under Account to warm up Aras on live historical candles and sync your Spot wallet.';
  }

  const series = ready
    ? Array.from({ length: 9 }, (_, i) => Math.round(bars * ((i + 1) / 9)))
    : Array.from({ length: 9 }, () => 0);
  const W = 430, H = 160, p = 14;
  const maxS = Math.max(1, ...series);
  const sx = i => p + (i / (series.length - 1)) * (W - p * 2 - 40);
  const sy = v => ready ? (p + (1 - v / maxS) * (H - p * 2)) : (H - p - 18);
  const pts = series.map((v, i) => [sx(i), sy(v)]);
  const pa = smoothPath(pts);
  const svg = document.getElementById('learn-full-svg');
  if (svg) {
    svg.innerHTML = `<defs><linearGradient id="lgF" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="var(--ch-pos)" stop-opacity="${ready ? '0.24' : '0.06'}"/><stop offset="100%" stop-color="var(--ch-pos)" stop-opacity="0"/></linearGradient></defs><line x1="${p}" y1="40" x2="${W - 48}" y2="40" stroke="var(--grid-line)"/><text x="${W - 42}" y="44" fill="var(--ink-3)" font-size="10">${bars}</text><line x1="${p}" y1="126" x2="${W - 48}" y2="126" stroke="var(--grid-line)"/><text x="${W - 42}" y="130" fill="var(--ink-3)" font-size="10">0</text><path d="${pa} L ${sx(series.length - 1).toFixed(1)} ${H - p} L ${p} ${H - p} Z" fill="url(#lgF)"/><path d="${pa}" fill="none" stroke="${ready ? 'var(--ch-pos)' : 'var(--outline-strong)'}" stroke-width="2.4" stroke-linecap="round"/><circle cx="${sx(series.length - 1).toFixed(1)}" cy="${sy(series[series.length - 1]).toFixed(1)}" r="4" fill="${ready ? 'var(--ch-pos)' : 'var(--ink-3)'}"/>`;
    attachChartHover('wrap-learn-full', 'learn-full-svg', 'tip-learn-full', pts, series.map((_, i) => `Step ${i + 1}`), i => series[i] + ' bars', 'var(--ch-pos)');
  }
}

function collectTradeRecords() {
  const tradeEvents = (state.activityEvents || []).filter(e => String(e.kind || '').toLowerCase() === 'trade');
  return tradeEvents;
}

function renderTradesCard() {
  const holds = Array.isArray(state.holdings) ? state.holdings.filter(h => Number(h.qty || 0) > 0 || Number(h.valueUsd || 0) > 0) : [];
  const totalHoldVal = holds.reduce((s, h) => s + Number(h.valueUsd || 0), 0);
  const cashPct = state.equityUsd > 0 ? Math.max(0, Math.min(100, ((state.equityUsd - totalHoldVal) / state.equityUsd) * 100)) : 0;

  const totalTradesFromMonths = Object.values(MONTHS).reduce((s, m) => s + Number(m.trades || 0), 0);
  const fillsCount = Math.max(Number(state.engine.ordersExecuted || 0), totalTradesFromMonths);

  const topPill = document.getElementById('trades-top-pill');
  if (topPill) {
    topPill.textContent = fillsCount + (fillsCount === 1 ? ' fill' : ' fills');
    topPill.className = fillsCount > 0 ? 'pill pos' : 'pill';
  }
  const arcCap = document.getElementById('tr-arc-cap');
  if (arcCap) arcCap.textContent = (state.calibration.perCoinCapPct || 12) + '%';
  const arcCash = document.getElementById('tr-arc-cash');
  if (arcCash) arcCash.textContent = cashPct.toFixed(0) + '%';
  const arcFloors = document.getElementById('tr-arc-floors');
  if (arcFloors) arcFloors.textContent = holds.length + ' / ' + holds.length;

  const compactEl = document.getElementById('trades-compact-list');
  const trades = collectTradeRecords();
  if (compactEl) {
    if (!trades.length) {
      compactEl.innerHTML = `<div class="empty-box"><div class="empty-box-title">No Spot fills recorded yet</div><div class="empty-box-sub">Per-coin caps, cash reserves, and protective floors enforce 1x Halal Spot discipline automatically.</div></div>`;
    } else {
      compactEl.innerHTML = trades.slice(0, 3).map(t => {
        const sym = COIN_META.some(m => m[0] === t.sym) ? t.sym : 'BTC';
        return `<div class="grp-item grp-item-tight mini-row">
          <div class="coin-cell-wrap">
            <img class="coin-ic-sm" src="${ICONS[sym]}" alt="${escHtml(sym)}">
            <span><strong>${escHtml(t.title || sym)}</strong></span>
          </div>
          <span class="pill pos num">${escHtml(t.signal || 'Filled')}</span>
        </div>`;
      }).join('');
    }
  }

  if (state.expandedList.includes('trades')) renderTradesExpanded();
}

function renderTradesExpanded() {
  const tbody = document.getElementById('trades-tbody');
  if (!tbody) return;
  const trades = collectTradeRecords();
  if (!trades.length) {
    tbody.innerHTML = `<tr><td class="span-full" colspan="6" data-label="Trades">No Spot trades recorded yet.</td></tr>`;
    return;
  }
  tbody.innerHTML = trades.map(t => `
    <tr>
      <td class="num" data-label="Date">${escHtml(fmtLocalStamp(t.tsMs))}</td>
      <td data-label="Coin"><strong>${escHtml(t.sym || 'SPOT')}</strong></td>
      <td data-label="Action">${escHtml(t.title || 'Spot Fill')}</td>
      <td class="r num" data-label="Price">${escHtml(t.price || '--')}</td>
      <td class="r num" data-label="Fee">${escHtml(t.fee || '$0.00')}</td>
      <td class="r" data-label="Outcome"><span class="pill pos num">${escHtml(t.signal || 'Filled')}</span></td>
    </tr>`).join('');
}

function renderFlowState() {
  const nc = Number(state.netCapitalUsd || 0);
  const tp = Number(state.tradingProfitUsd || 0);
  const netCapEl = document.getElementById('pf-net-cap');
  if (netCapEl) netCapEl.textContent = fmtMoney(nc);
  const stmtCapEl = document.getElementById('stmt-cap-compact');
  if (stmtCapEl) stmtCapEl.textContent = fmtMoney(nc);
  const stmtPnlEl = document.getElementById('stmt-pnl-compact');
  if (stmtPnlEl) {
    stmtPnlEl.textContent = fmtSignedMoney(tp);
    stmtPnlEl.className = 'kpi-v num blur-sensitive' + (tp > 0.005 ? ' pos' : (tp < -0.005 ? ' neg' : ''));
  }

  const flowAlert = document.getElementById('pf-flow-alert');
  const flowCopy = document.getElementById('pf-flow-copy');
  const hasPending = !state.flowResolved;
  if (flowAlert) flowAlert.hidden = !hasPending;
  if (flowCopy && hasPending) {
    const amtTxt = state.quarantinedDeltaUsd ? (escHtml(fmtSignedMoney(state.quarantinedDeltaUsd)) + ' ') : '';
    flowCopy.innerHTML = `<strong style="color:var(--warn);">${amtTxt}Spot balance change outside trades</strong> <span class="muted-body">\u00b7 Trading profit stays protected. Classify below:</span>`;
  }

  const monthKeys = Object.keys(MONTHS).sort().reverse();
  const pill = document.getElementById('stmt-status-pill');
  if (pill) {
    if (hasPending) {
      pill.textContent = '1 review';
      pill.className = 'pill warn';
    } else if (!monthKeys.length) {
      pill.textContent = 'No statements';
      pill.className = 'pill';
    } else {
      pill.textContent = 'Balanced';
      pill.className = 'pill pos';
    }
  }

  const badge = document.getElementById('flow-pending-badge');
  if (badge) {
    badge.textContent = hasPending ? '1 needs input' : 'All reconciled';
    badge.className = hasPending ? 'pill warn' : 'pill pos';
  }

  const compactList = document.getElementById('stmt-compact-list');
  if (compactList) {
    if (!monthKeys.length) {
      compactList.innerHTML = `<div class="empty-box"><div class="empty-box-title">No monthly statements yet</div><div class="empty-box-sub">Statements generate automatically once your Spot wallet syncs.</div></div>`;
    } else {
      compactList.innerHTML = monthKeys.slice(0, 3).map(key => {
        const obj = MONTHS[key];
        const pnl = Number(obj.pnl || 0);
        return `<div class="grp-item grp-item-tight mini-row">
          <div class="row-left">
            <div class="coin-cell-name">${escHtml(obj.label || key)}</div>
            <div class="num muted-caption" style="color:${pnl >= 0 ? 'var(--pos)' : 'var(--neg)'}">${fmtSignedMoney(pnl)} net</div>
          </div>
          <div class="row-actions">
            <button class="dl-btn" data-dl="csv" data-month="${escHtml(key)}">CSV</button>
            <button class="dl-btn" data-dl="pdf" data-month="${escHtml(key)}">PDF</button>
          </div>
        </div>`;
      }).join('');
    }
  }

  wireFlowAndDownloadButtons();
  if (state.expandedList.includes('statements')) renderStatementsExpanded();
}

function renderStatementsExpanded() {
  const monthKeys = Object.keys(MONTHS).sort().reverse();
  if (monthKeys.length && !MONTHS[state.stmtMonth]) {
    state.stmtMonth = monthKeys[0];
  }

  const monthGroup = document.getElementById('stmt-month-group');
  if (monthGroup) {
    if (!monthKeys.length) {
      monthGroup.innerHTML = `<span class="pill">No closed or active months</span>`;
    } else {
      monthGroup.innerHTML = monthKeys.map(k => {
        const lbl = MONTHS[k].label || k;
        return `<button class="conn-btn" data-sm="${escHtml(k)}" data-on="${k === state.stmtMonth ? '1' : '0'}">${escHtml(lbl)}</button>`;
      }).join('');
      monthGroup.querySelectorAll('[data-sm]').forEach(b => b.addEventListener('click', e => {
        e.stopPropagation();
        state.stmtMonth = b.dataset.sm;
        renderStatementsExpanded();
        saveWorkspace();
      }));
    }
  }

  const simBtn = document.getElementById('btn-sim-dep');
  if (simBtn) {
    simBtn.hidden = !(state.seedDummyQa || (state.env === 'testnet' && monthKeys.includes('2026-09')));
  }
  const dlPdf = document.getElementById('btn-stmt-dl-pdf');
  const dlCsv = document.getElementById('btn-stmt-dl-csv');
  if (dlPdf) dlPdf.disabled = monthKeys.length === 0;
  if (dlCsv) dlCsv.disabled = monthKeys.length === 0;

  const m = MONTHS[state.stmtMonth] || {
    label: state.stmtMonth || 'Current Period',
    open: 0, added: 0, removed: 0, gross: 0, fees: 0, close: 0, pnl: 0, trades: 0
  };
  const added = Number(m.added || 0);
  const closeVal = Number(m.close || 0);
  const openVal = Number(m.open || 0);
  const removedVal = Number(m.removed || 0);
  const grossVal = Number(m.gross || 0);
  const feesVal = Number(m.fees || 0);
  const pnlVal = Number(m.pnl || 0);

  const wfTitle = document.getElementById('wf-title');
  if (wfTitle) wfTitle.textContent = `${sanitizeCopy(m.label || state.stmtMonth)} Capital & Profit Bridge`;
  const wfOpen = document.getElementById('wf-open');
  if (wfOpen) wfOpen.textContent = fmtMoney(openVal);
  const wfClose = document.getElementById('wf-close');
  if (wfClose) wfClose.textContent = fmtMoney(closeVal);
  const wfPnl = document.getElementById('wf-pnl');
  if (wfPnl) {
    wfPnl.textContent = fmtSignedMoney(pnlVal);
    wfPnl.className = 'kpi-v num blur-sensitive' + (pnlVal > 0.005 ? ' pos' : (pnlVal < -0.005 ? ' neg' : ''));
  }
  const wfDrift = document.getElementById('wf-drift');
  if (wfDrift) wfDrift.textContent = fmtMoney(state.driftUsd || 0);

  const steps = [
    ['Open', openVal, 'var(--ch-info)', true],
    ['Added', added, 'var(--ch-pos)', false],
    ['Outflow', removedVal, 'var(--ch-warn)', false],
    ['Gross', grossVal, 'var(--ch-pos)', false],
    ['Fees', feesVal, 'var(--ch-neg)', false],
    ['Close', closeVal, 'var(--ch-info)', true]
  ];
  let run = 0;
  const peak = Math.max(closeVal, openVal + Math.max(0, added) + Math.max(0, grossVal));
  const maxVal = peak > 0 ? peak * 1.08 : 100;
  const minVal = peak > 0 ? Math.max(0, Math.min(openVal, closeVal) * 0.88) : 0;
  const sy = v => peak <= 0 ? 132 : (14 + (1 - (v - minVal) / Math.max(1e-6, maxVal - minVal)) * 120);
  let bars = '';
  steps.forEach((st, i) => {
    const x = 14 + i * 67;
    let yTop, h;
    if (peak <= 0) {
      yTop = 132;
      h = 6;
    } else if (st[3]) {
      yTop = sy(st[1]);
      h = Math.max(6, 138 - yTop);
      if (i === 0) run = st[1];
    } else {
      const next = run + st[1];
      yTop = sy(Math.max(run, next));
      h = Math.max(6, Math.abs(sy(run) - sy(next)));
      run = next;
    }
    bars += `<rect style="transform-origin:center 138px;${IS_SHOT ? '' : 'animation:wfBarRise 380ms var(--spring-default-effects) both;animation-delay:' + (i * 35) + 'ms'}" x="${x}" y="${yTop.toFixed(1)}" width="48" height="${h.toFixed(1)}" rx="7" fill="${peak > 0 ? st[2] : 'var(--outline-strong)'}" opacity="0.9"/>`;
    bars += `<text x="${x + 24}" y="157" text-anchor="middle" fill="var(--ink-3)" font-size="10.2">${st[0]}</text>`;
  });
  const wfSvg = document.getElementById('stmt-waterfall-svg');
  if (wfSvg) {
    wfSvg.innerHTML = `<line x1="6" y1="138" x2="424" y2="138" stroke="var(--outline-strong)"/>${bars}`;
  }

  // Flow log from backend items
  const flowList = document.getElementById('flow-log-list');
  if (flowList) {
    const items = Array.isArray(state.flowItems) ? state.flowItems : [];
    if (!items.length && state.flowResolved) {
      flowList.innerHTML = `<div class="grp-item muted-caption">No external balance changes detected.</div>`;
    } else {
      let html = '';
      if (!state.flowResolved && !items.some(it => String(it.status || '').toLowerCase() === 'quarantined')) {
        html += `<div class="grp-item grp-item-warn">
          <div class="mini-row"><strong style="color:var(--warn);">Unmatched Spot balance change</strong><span class="pill warn">Needs 1-click</span></div>
          <div class="muted-caption" style="margin:5px 0 7px;">Classify so Net Capital updates without distorting trading profit.</div>
          <div class="conn-group xs">
            <button class="conn-btn" data-resolve-flow="transfer">Personal Transfer</button>
            <button class="conn-btn" data-resolve-flow="fee">Exchange Fee</button>
          </div>
        </div>`;
      }
      html += items.map(it => {
        const st = String(it.status || '').toLowerCase();
        const deltaUsd = typeof it.deltaUsd === 'number'
          ? it.deltaUsd
          : (typeof it.delta_micro === 'number' ? it.delta_micro / 1e6 : (typeof it.deltaMicro === 'number' ? it.deltaMicro / 1e6 : 0));
        const ts = it.tsMs || it.ts_ms || 0;
        if (st === 'quarantined') {
          return `<div class="grp-item grp-item-warn">
            <div class="mini-row"><strong style="color:var(--warn);">${escHtml(fmtLocalStamp(ts))} \u00b7 ${fmtSignedMoney(deltaUsd)}</strong><span class="pill warn">Needs 1-click</span></div>
            <div class="muted-caption" style="margin:5px 0 7px;">${escHtml(it.note || 'Unmatched balance delta. Confirm classification below.')}</div>
            <div class="conn-group xs">
              <button class="conn-btn" data-resolve-flow="transfer" data-flow-id="${escHtml(it.flowId || it.flow_id || '')}">Personal Transfer</button>
              <button class="conn-btn" data-resolve-flow="fee" data-flow-id="${escHtml(it.flowId || it.flow_id || '')}">Exchange Fee</button>
            </div>
          </div>`;
        }
        const clsLabel = humanizeFlowClass(it.classification);
        return `<div class="grp-item">
          <div class="mini-row"><strong>${escHtml(fmtLocalStamp(ts))} \u00b7 ${fmtSignedMoney(deltaUsd)}</strong><span class="pill pos">${escHtml(clsLabel)}</span></div>
          <div class="muted-caption">${escHtml(it.note || 'Net Capital reconciled; trading profit isolated.')}</div>
        </div>`;
      }).join('');
      flowList.innerHTML = html || `<div class="grp-item muted-caption">No external balance changes detected.</div>`;
    }
  }

  const archList = document.getElementById('stmt-archive-list');
  if (archList) {
    if (!monthKeys.length) {
      archList.innerHTML = `<div class="grp-item muted-caption">Monthly PDF and CSV exports appear here once statements are recorded.</div>`;
    } else {
      archList.innerHTML = monthKeys.map(key => {
        const obj = MONTHS[key];
        const pnl = Number(obj.pnl || 0);
        return `<div class="grp-item mini-row">
          <div class="row-left">
            <div class="coin-cell-name">${escHtml(obj.label || key)}</div>
            <div class="num muted-caption">${Number(obj.trades || 0)} trades \u00b7 <span style="color:${pnl >= 0 ? 'var(--pos)' : 'var(--neg)'}">${fmtSignedMoney(pnl)}</span></div>
          </div>
          <div class="row-actions">
            <button class="dl-btn" data-dl="csv" data-month="${escHtml(key)}">CSV</button>
            <button class="dl-btn" data-dl="pdf" data-month="${escHtml(key)}">PDF</button>
          </div>
        </div>`;
      }).join('');
    }
  }

  wireFlowAndDownloadButtons();
}

async function downloadStatement(kind, monthKey) {
  const keys = Object.keys(MONTHS).sort().reverse();
  const key = monthKey === 'active' ? (MONTHS[state.stmtMonth] ? state.stmtMonth : (keys[0] || '')) : monthKey;
  if (!key) {
    showToast('No monthly statement available yet');
    return;
  }
  const url = `/api/statements/${encodeURIComponent(key)}.${kind}`;
  try {
    const res = await fetch(url);
    if (!res.ok) throw new Error('Export unavailable');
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
}

async function downloadZakat(kind) {
  const qs = `?nisab=${encodeURIComponent(state.zakatNisab)}&basis=${encodeURIComponent(state.zakatBasis)}`;
  const url = `/api/zakat/export.${kind}${qs}`;
  try {
    const res = await fetch(url);
    if (!res.ok) throw new Error('Export unavailable');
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
}

function wireFlowAndDownloadButtons() {
  document.querySelectorAll('[data-resolve-flow]').forEach(btn => {
    btn.onclick = async e => {
      e.stopPropagation();
      const choice = btn.dataset.resolveFlow === 'fee' ? 'exchange_fee' : 'personal_transfer';
      const flowId = btn.dataset.flowId || state.quarantinedFlowId || 'flw_pending_250';
      try {
        const out = await postJson('/api/flows/resolve', { flowId, classification: choice });
        if (out && out.snapshot) applyServerSnapshot(out.snapshot, false);
        showToast(`Confirmed as ${choice === 'exchange_fee' ? 'Exchange Fee' : 'Personal Transfer'}`);
      } catch (err) {
        showToast(err.message || 'Flow resolution failed');
      }
    };
  });
  document.querySelectorAll('[data-dl]').forEach(btn => {
    btn.onclick = e => {
      e.stopPropagation();
      downloadStatement(btn.dataset.dl, btn.dataset.month);
    };
  });
}

function renderZakat() {
  const assets = Math.max(0, Number(state.equityUsd || 0) - Number(state.purificationUsd || 0));
  const nisab = state.zakatNisab === 'gold' ? 8215.25 : 714.00;
  const nisabLbl = state.zakatNisab === 'gold' ? 'Gold Nisab (85g)' : 'Silver Nisab (595g)';
  const rate = state.zakatBasis === 'solar' ? 0.02577 : 0.025;
  const above = assets >= nisab;
  const due = above ? assets * rate : 0;
  const days = above ? Math.min(354, Number(state.elapsedLunarDays || 0)) : 0;
  const rem = Math.max(0, 354 - days);

  const hawlArc = document.getElementById('hawl-arc');
  if (hawlArc) {
    const circ = 289.03;
    hawlArc.setAttribute('stroke-dashoffset', (circ * (1 - days / 354)).toFixed(2));
  }
  const daysLbl = document.getElementById('hawl-days-lbl');
  if (daysLbl) daysLbl.textContent = days + 'd';

  const topPill = document.getElementById('zakat-top-pill');
  const note = document.getElementById('zakat-venue-note');
  const noteTxt = document.getElementById('zakat-venue-note-text');
  if (state.env === 'live') {
    if (topPill) { topPill.textContent = `Day ${days} of 354`; topPill.className = 'pill gold'; }
    if (note) note.className = 'zakat-note';
    if (noteTxt) {
      noteTxt.textContent = above
        ? `Above ${state.zakatNisab === 'gold' ? 'Gold' : 'Silver'} Nisab (${fmtMoney(nisab)}) \u00b7 ${rem} lunar days until due date`
        : `Below ${state.zakatNisab === 'gold' ? 'Gold' : 'Silver'} Nisab (${fmtMoney(nisab)}) \u00b7 Hawl pauses below threshold`;
    }
  } else {
    if (topPill) { topPill.textContent = 'Practice Preview'; topPill.className = 'pill warn'; }
    if (note) note.className = 'zakat-note preview';
    if (noteTxt) noteTxt.textContent = 'Practice balance preview \u00b7 Live Hawl activates with Live key';
  }

  const setTxt = (id, t) => { const el = document.getElementById(id); if (el) el.textContent = t; };
  setTxt('zk-compact-assets', fmtMoney(assets));
  setTxt('zk-compact-due-lbl', `Est. ${state.zakatBasis === 'solar' ? '2.58%' : '2.5%'} Due`);
  setTxt('zk-compact-due', fmtMoney(due));
  setTxt('zk-compact-nisab-lbl', nisabLbl);
  setTxt('zk-compact-nisab', fmtMoney(nisab));
  setTxt('zk-compact-purif', fmtMoney(state.purificationUsd || 0));

  const stPill = document.getElementById('zk-compact-status');
  if (stPill) {
    stPill.textContent = above ? 'Above threshold' : 'Below threshold';
    stPill.className = above ? 'pill gold' : 'pill';
  }

  document.querySelectorAll('#zk-nisab-group .conn-btn').forEach(b => b.dataset.on = b.dataset.zn === state.zakatNisab ? '1' : '0');
  document.querySelectorAll('#zk-basis-group .conn-btn').forEach(b => b.dataset.on = b.dataset.zb === state.zakatBasis ? '1' : '0');
  if (state.expandedList.includes('zakat') && state.zakatEnabled) renderZakatExpanded();
}

function renderZakatExpanded() {
  const assets = Math.max(0, Number(state.equityUsd || 0) - Number(state.purificationUsd || 0));
  const nisab = state.zakatNisab === 'gold' ? 8215.25 : 714.00;
  const rate = state.zakatBasis === 'solar' ? 0.02577 : 0.025;
  const cushion = assets - nisab;
  const due = cushion >= 0 ? assets * rate : 0;
  const days = cushion >= 0 ? Math.min(354, Number(state.elapsedLunarDays || 0)) : 0;

  const setTxt = (id, t) => { const el = document.getElementById(id); if (el) el.textContent = t; };
  setTxt('zk-exp-nisab', fmtMoney(nisab));
  const cEl = document.getElementById('zk-exp-cushion');
  if (cEl) {
    cEl.textContent = fmtSignedMoney(cushion);
    cEl.style.color = cushion >= 0 ? 'var(--pos)' : 'var(--warn)';
  }
  setTxt('zk-exp-rate', state.zakatBasis === 'solar' ? '2.58% Solar' : '2.50% Lunar');
  setTxt('zk-exp-due', fmtMoney(due));
  setTxt('zk-cycle-sub', `Day ${days} of 354 \u00b7 ${cushion >= 0 ? 'Above threshold' : 'Below threshold'}`);

  // Dynamic breakdown from real holdings & cash
  const bList = document.getElementById('zk-breakdown-list');
  if (bList) {
    const holds = Array.isArray(state.holdings) ? state.holdings.filter(h => Number(h.valueUsd || 0) > 0 || Number(h.qty || 0) > 0) : [];
    const holdsSum = holds.reduce((s, h) => s + Number(h.valueUsd || 0), 0);
    const cash = Math.max(0, Number(state.equityUsd || 0) - holdsSum);
    let rowsHtml = holds.map(h => {
      const coin = COINS.find(c => c.sym === h.sym) || { name: h.sym };
      return `<div class="grp-item mini-row"><div class="row-left"><strong>${escHtml(coin.name)} Spot</strong><div class="muted-caption num">${escHtml(fmtQty(h.qty, h.sym))}</div></div><strong class="num blur-sensitive">${fmtMoney(h.valueUsd)}</strong></div>`;
    }).join('');
    rowsHtml += `<div class="grp-item mini-row"><div class="row-left"><strong>Spot Cash Balance</strong><div class="muted-caption">Ready and reserved quote cash</div></div><strong class="num blur-sensitive">${fmtMoney(cash)}</strong></div>`;
    rowsHtml += `<div class="grp-item mini-row"><div class="row-left"><strong>Purification Deduction</strong><div class="muted-caption">Approved Halal Spot pairs</div></div><strong class="num" style="color:var(--pos)">${fmtMoney(state.purificationUsd || 0)}</strong></div>`;
    bList.innerHTML = rowsHtml;
  }

  const vals = buildEquitySeries(12).map(v => Math.max(0, v - Number(state.purificationUsd || 0)));
  vals[vals.length - 1] = assets;
  const labels = vals.map((_, i) => i === vals.length - 1 ? 'Now' : `M${i + 1}`);
  const W = 430, H = 162, pL = 10, pR = 56, pT = 16, pB = 22;
  const minV = Math.max(0, Math.min(...vals, nisab) * 0.82);
  const maxV = Math.max(100, Math.max(...vals, nisab) * 1.08);
  const sx = i => pL + (i / (vals.length - 1)) * (W - pL - pR);
  const sy = v => pT + (1 - (v - minV) / Math.max(1e-6, maxV - minV)) * (H - pT - pB);
  const pts = vals.map((v, i) => [sx(i), sy(v)]);
  const line = smoothPath(pts);
  const last = pts[pts.length - 1];
  const ny = sy(nisab);
  const svg = document.getElementById('zakat-full-svg');
  if (svg) {
    svg.innerHTML = `
      <defs><linearGradient id="zkFG" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="var(--ch-gold)" stop-opacity="0.26"/><stop offset="100%" stop-color="var(--ch-gold)" stop-opacity="0"/></linearGradient></defs>
      <line x1="${pL}" y1="${ny.toFixed(1)}" x2="${W - pR}" y2="${ny.toFixed(1)}" stroke="var(--ch-pos)" stroke-dasharray="5 4" stroke-width="1.4"/>
      <text x="${W - pR + 5}" y="${(ny + 4).toFixed(1)}" fill="var(--pos)" font-size="9.6">${state.zakatNisab === 'gold' ? 'Gold' : 'Silver'}</text>
      <path d="${line} L ${last[0].toFixed(1)} ${H - pB} L ${pL} ${H - pB} Z" fill="url(#zkFG)"/>
      <path d="${line}" fill="none" stroke="var(--ch-gold)" stroke-width="2.4" stroke-linecap="round"/>
      <circle cx="${last[0].toFixed(1)}" cy="${last[1].toFixed(1)}" r="4.2" fill="var(--ch-gold)"/>
      <text x="${pL}" y="${H - 5}" fill="var(--ink-3)" font-size="9.5">Start</text>
      <text x="${(W - pR) / 2}" y="${H - 5}" text-anchor="middle" fill="var(--ink-3)" font-size="9.5">Lunar Hawl 354d</text>
      <text x="${W - pR}" y="${H - 5}" text-anchor="end" fill="var(--ink-3)" font-size="9.5">Day ${days}</text>`;
    attachChartHover('wrap-zakat-full', 'zakat-full-svg', 'tip-zakat-full', pts, labels, i => fmtMoney(vals[i]), 'var(--ch-gold)');
  }
}

function animateGridFlip(mutateFn) {
  if (IS_SHOT || (window.matchMedia && window.matchMedia('(prefers-reduced-motion: reduce)').matches)) {
    mutateFn();
    return;
  }
  const els = CARD_ORDER.map(id => document.getElementById('card-' + id)).filter(Boolean);
  const first = new Map(els.map(el => [el, el.getBoundingClientRect()]));
  mutateFn();
  els.forEach(el => {
    const a = first.get(el);
    const b = el.getBoundingClientRect();
    if (!a || !b || b.width === 0 || b.height === 0) return;
    const dx = a.left - b.left;
    const dy = a.top - b.top;
    const sx = a.width / b.width;
    const sy = a.height / b.height;
    if (Math.abs(dx) < 1 && Math.abs(dy) < 1 && Math.abs(sx - 1) < 0.01 && Math.abs(sy - 1) < 0.01) return;
    if (typeof el.animate === 'function') {
      el.animate(
        [
          { transformOrigin: 'top left', transform: `translate(${dx}px, ${dy}px) scale(${sx}, ${sy})` },
          { transformOrigin: 'top left', transform: 'translate(0, 0) scale(1, 1)' }
        ],
        { duration: 420, easing: 'cubic-bezier(0.22, 1, 0.36, 1)' }
      );
    }
  });
}

function spawnRipple(e) {
  if (IS_SHOT) return;
  const host = e.currentTarget;
  const r = host.getBoundingClientRect();
  const sz = Math.max(r.width, r.height);
  const wave = document.createElement('span');
  wave.className = 'ripple-wave';
  wave.style.width = sz + 'px';
  wave.style.height = sz + 'px';
  wave.style.left = (e.clientX - r.left) + 'px';
  wave.style.top = (e.clientY - r.top) + 'px';
  host.appendChild(wave);
  wave.addEventListener('animationend', () => wave.remove());
}

function toggleCard(id, forceOpen) {
  animateGridFlip(() => {
    const idx = state.expandedList.indexOf(id);
    if (forceOpen === true) { if (idx === -1) state.expandedList.push(id); }
    else if (forceOpen === false) { if (idx !== -1) state.expandedList.splice(idx, 1); }
    else { if (idx !== -1) state.expandedList.splice(idx, 1); else state.expandedList.push(id); }
    applySmartGridLayout();
  });
  saveWorkspace();
}
window.toggleCard = toggleCard;

function setZakatEnabled(enabled) {
  state.zakatEnabled = Boolean(enabled);
  const sw = document.getElementById('sw-zakat-toggle');
  if (sw) sw.dataset.on = state.zakatEnabled ? '1' : '0';
  animateGridFlip(() => applySmartGridLayout());
  saveWorkspace();
  showToast(state.zakatEnabled ? 'Zakat card enabled' : 'Zakat card hidden');
}

function applyTheme(mode) {
  state.themeMode = mode;
  const resolved = mode === 'auto'
    ? (window.matchMedia && window.matchMedia('(prefers-color-scheme: light)').matches ? 'light' : 'dark')
    : mode;
  document.documentElement.setAttribute('data-theme', resolved === 'light' ? 'light' : 'dark');
  document.querySelectorAll('.conn-btn[data-theme-set]').forEach(b => {
    b.dataset.on = b.dataset.themeSet === mode ? '1' : '0';
  });
  saveWorkspace();
}

// ── Software Updates UI (Strict Re-Download Guard) ──
let updPollTimer = null;
function hideActionBtn(btn) {
  if (!btn) return;
  btn.hidden = true;
  btn.style.display = 'none';
  btn.disabled = true;
}
function showActionBtn(btn) {
  if (!btn) return;
  btn.hidden = false;
  btn.style.display = '';
  btn.disabled = false;
}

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

  const curVer = String(u.currentVersion || '').trim();
  const latVer = String(u.latestVersion || '').trim();
  const stgVer = String(u.stagedVersion || u.latestVersion || '').trim();

  const isSameOrOlderLatest = Boolean(curVer && latVer && (curVer === latVer || cmpSemver(latVer, curVer) <= 0));
  const isSameOrOlderStaged = Boolean(!stgVer || (curVer && (stgVer === curVer || cmpSemver(stgVer, curVer) <= 0)));

  const effectiveReady = Boolean(u.readyToInstall) && !isSameOrOlderStaged;
  const effectiveAvailable = Boolean(u.updateAvailable) && !isSameOrOlderLatest && !effectiveReady;
  const isDownloading = Boolean(u.downloading);

  if (pill) {
    if (isDownloading) {
      pill.textContent = `Downloading ${Math.round(Number(u.downloadProgressPct || 0))}%`;
      pill.className = 'pill warn';
    } else if (effectiveReady) {
      pill.textContent = `Ready \u00b7 v${sanitizeCopy(stgVer)}`;
      pill.className = 'pill pos';
    } else if (effectiveAvailable) {
      pill.textContent = `Available \u00b7 v${sanitizeCopy(latVer)}`;
      pill.className = 'pill warn';
    } else {
      pill.textContent = curVer ? `Up to date \u00b7 v${sanitizeCopy(curVer)}` : 'Up to date';
      pill.className = 'pill pos';
    }
  }

  if (summary) {
    if (u.lastError) {
      summary.textContent = sanitizeCopy(u.lastError);
    } else if (effectiveReady) {
      summary.textContent = `Version ${sanitizeCopy(stgVer)} is verified and ready. A safety backup runs before restart.`;
    } else if (effectiveAvailable) {
      summary.textContent = `Version ${sanitizeCopy(latVer)} is ready to download and replaces older files cleanly.`;
    } else {
      summary.textContent = curVer
        ? `Running SBTA v${sanitizeCopy(curVer)}. Verified automatic updates and safe backups enabled.`
        : 'Verified automatic updates and safe backups enabled.';
    }
  }

  if (notesEl) {
    const items = Array.isArray(u.changelog) ? u.changelog.slice(0, 3).map(sanitizeCopy).filter(Boolean) : [];
    notesEl.textContent = items.join(' \u00b7 ');
    notesEl.hidden = items.length === 0 || (!effectiveAvailable && !effectiveReady);
  }

  if (progWrap && progFill) {
    progWrap.hidden = !isDownloading && !effectiveReady;
    progFill.style.width = `${Math.max(0, Math.min(100, Number(u.downloadProgressPct || (effectiveReady ? 100 : 0))))}%`;
  }

  if (btnCheck) btnCheck.disabled = isDownloading;

  // Strict re-download & install visibility enforcement
  if (!u.updateAvailable || u.readyToInstall || isDownloading || curVer === latVer || !effectiveAvailable) {
    hideActionBtn(btnDl);
  } else {
    showActionBtn(btnDl);
  }

  if (!effectiveReady || isDownloading) {
    hideActionBtn(btnInst);
  } else {
    showActionBtn(btnInst);
  }

  if (isDownloading && !updPollTimer) {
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
  } else if (!isDownloading && updPollTimer) {
    clearInterval(updPollTimer);
    updPollTimer = null;
  }
}
window.__SBTA_RENDER_UPDATE__ = renderUpdateStatus;

// ── Live Snapshot Application ──
let isInteracting = false;
let lastBootstrap = null;

function applyServerSnapshot(snap, fromTick) {
  if (!snap) return;
  lastBootstrap = snap;

  if (snap.venue === 'live' || snap.venue === 'testnet') {
    state.env = snap.venue;
  }

  // Authoritative connection & credential hints
  if (typeof snap.apiKeyConnected === 'boolean') {
    state.apiKeyConnected = snap.apiKeyConnected;
  } else if (snap.portfolio && Number(snap.portfolio.equityMicro || 0) > 0 && snap.months && snap.months['2026-09']) {
    // Legacy --seed-dummy-qa fallback when key flags are omitted
    state.apiKeyConnected = true;
    state.seedDummyQa = true;
  }
  if (typeof snap.seedDummyQa === 'boolean') state.seedDummyQa = snap.seedDummyQa;
  if (typeof snap.hasTestnetKey === 'boolean') state.hasTestnetKey = snap.hasTestnetKey;
  if (typeof snap.hasLiveKey === 'boolean') state.hasLiveKey = snap.hasLiveKey;
  if (typeof snap.maskedKeyHint === 'string') state.maskedKeyHint = snap.maskedKeyHint;
  if (typeof snap.telegramConnected === 'boolean') state.telegramConnected = snap.telegramConnected;
  if (typeof snap.telegramChatHint === 'string') state.telegramChatHint = snap.telegramChatHint;
  if (typeof snap.v1Migrated === 'boolean') state.v1Migrated = snap.v1Migrated;
  if (typeof snap.outboundIp === 'string' && snap.outboundIp.trim()) state.outboundIp = snap.outboundIp.trim();

  if (snap.calibration && typeof snap.calibration === 'object') {
    state.calibration = {
      status: snap.calibration.status || 'uncalibrated',
      lastCalibratedMs: Number(snap.calibration.lastCalibratedMs || 0),
      barsProcessed: Number(snap.calibration.barsProcessed || 0),
      reservePct: Number(snap.calibration.reservePct || 20),
      perCoinCapPct: Number(snap.calibration.perCoinCapPct || 12),
      summary: snap.calibration.summary || ''
    };
  }

  if (snap.engine && typeof snap.engine === 'object') {
    state.engine = {
      paused: typeof snap.engine.paused === 'boolean' ? snap.engine.paused : state.paused,
      statusLabel: snap.engine.statusLabel || '',
      canActivate: Boolean(snap.engine.canActivate),
      lastCycleMs: Number(snap.engine.lastCycleMs || 0),
      ordersExecuted: Number(snap.engine.ordersExecuted || 0)
    };
    state.paused = state.engine.paused;
  } else if (snap.workspace && typeof snap.workspace.paused === 'boolean') {
    state.paused = snap.workspace.paused;
  }

  if (snap.learning && typeof snap.learning === 'object') {
    state.learning = {
      atoms: Number(snap.learning.atoms || 0),
      outcomesMatured: Number(snap.learning.outcomesMatured || 0),
      microSignals: Number(snap.learning.microSignals || 0),
      mesoEdges: Number(snap.learning.mesoEdges || 0),
      macroUpdates: Number(snap.learning.macroUpdates || 0)
    };
  }

  if (snap.portfolio && typeof snap.portfolio === 'object') {
    state.equityUsd = Number(snap.portfolio.equityUsd || 0);
    state.netCapitalUsd = Number(snap.portfolio.netCapitalUsd || 0);
    state.tradingProfitUsd = Number(snap.portfolio.tradingProfitUsd || 0);
    state.cashUsd = typeof snap.portfolio.cashUsd === 'number' ? snap.portfolio.cashUsd : Math.max(0, state.equityUsd);
    state.driftUsd = Number(snap.portfolio.driftUsd || 0);
    if (Array.isArray(snap.portfolio.holdings)) {
      state.holdings = snap.portfolio.holdings;
    } else if (!state.seedDummyQa) {
      state.holdings = [];
    }
  }

  // Sync holdings into COINS metadata
  const holdMap = new Map((state.holdings || []).map(h => [h.sym, h]));

  if (Array.isArray(snap.coins)) {
    snap.coins.forEach(sc => {
      const local = COINS.find(c => c.sym === sc.sym);
      if (!local) return;
      const prevPrice = local.price;
      local.price = Number(sc.price || 0);
      local.chg = Number(sc.chgPct || 0);
      local.signal = Number(sc.signal || 0);
      local.sigCol = local.signal >= 70 ? 'var(--ch-pos)' : (local.signal >= 45 ? 'var(--ch-info)' : 'var(--ink-3)');
      if (sc.floor) local.floor = sanitizeCopy(sc.floor);
      if (sc.target) local.target = sanitizeCopy(sc.target);
      if (Array.isArray(sc.series) && sc.series.length >= 2) local.series = sc.series.map(Number);
      if (Array.isArray(sc.headlines)) local.headlines = sc.headlines;
      if (Array.isArray(sc.trades)) local.trades = sc.trades;

      const priceEl = document.querySelector(`[data-price="${sc.sym}"]`);
      if (priceEl) {
        priceEl.textContent = fmtPrice(local.price);
        if (fromTick && prevPrice > 0 && prevPrice !== local.price) {
          priceEl.classList.remove('flash-pos', 'flash-neg');
          void priceEl.offsetWidth;
          priceEl.classList.add(local.price >= prevPrice ? 'flash-pos' : 'flash-neg');
        }
      }
      const chgEl = document.querySelector(`[data-chg="${sc.sym}"]`);
      if (chgEl && local.price > 0) {
        chgEl.textContent = fmtSignedPct(local.chg);
        chgEl.style.color = local.chg >= 0 ? 'var(--pos)' : 'var(--neg)';
      }
      const sigEl = document.querySelector(`[data-sig="${sc.sym}"]`);
      if (sigEl) {
        sigEl.style.width = Math.max(0, Math.min(100, local.signal)) + '%';
        sigEl.style.background = local.sigCol;
      }
    });
  }

  COINS.forEach(c => {
    const h = holdMap.get(c.sym);
    if (h && (Number(h.qty || 0) > 0 || Number(h.valueUsd || 0) > 0)) {
      c.group = 'holding';
      c.qty = fmtQty(h.qty, c.sym);
      const avgEntry = Number(h.qty || 0) > 0 && Number(h.costBasisUsd || 0) > 0
        ? (Number(h.costBasisUsd) / Number(h.qty))
        : (c.price || Number(h.priceUsd || 0));
      c.avg = fmtPrice(avgEntry);
      c.value = fmtMoney(h.valueUsd);
      c.pnl = `${fmtSignedMoney(h.pnlUsd || 0)} (${fmtSignedPct(h.pnlPct || 0)})`;
      c.short = c.floor && c.floor !== '$0.00' ? ('Held \u00b7 floor ' + c.floor) : 'Held in Spot';
      c.planUp = 'Hold above protective floor; trim near ' + (c.target || 'target') + '.';
      c.planDn = 'Exit to quote cash if price closes beneath ' + (c.floor || 'floor') + '.';
    } else {
      c.group = 'watching';
      c.qty = '0 ' + c.sym;
      c.avg = 'No position';
      c.value = '$0.00';
      c.pnl = 'Watching';
      c.short = c.price > 0 ? ('Floor ' + c.floor) : 'Syncing market...';
      c.planUp = 'Observe Spot demand and candle confirmation.';
      c.planDn = 'Keep quote cash protected while momentum cools.';
    }
  });

  // Update top ticker without dummy fallback
  const tk = document.getElementById('top-ticker-lbl');
  if (tk) {
    const btc = COINS.find(c => c.sym === 'BTC');
    if (snap.tickerLabel && (!btc || btc.price > 0)) {
      tk.textContent = sanitizeCopy(snap.tickerLabel);
    } else if (btc && btc.price > 0) {
      tk.textContent = (state.env === 'live' ? 'Live' : 'Testnet') + ' \u00b7 BTC ' + fmtPrice(btc.price);
    } else {
      tk.textContent = 'Spot \u00b7 Syncing quotes';
    }
  }

  if (snap.activity && typeof snap.activity === 'object') {
    state.activityHeadline = snap.activity.headline || '';
    state.activityChips = Array.isArray(snap.activity.chips) ? snap.activity.chips : [];
    if (Array.isArray(snap.activity.events)) {
      state.activityEvents = snap.activity.events;
    }
  }

  // Replace MONTHS atomically so disconnected/empty state has zero stale months
  Object.keys(MONTHS).forEach(k => { delete MONTHS[k]; });
  if (snap.months && typeof snap.months === 'object') {
    Object.keys(snap.months).forEach(k => {
      MONTHS[k] = snap.months[k];
    });
  }

  if (snap.flows && typeof snap.flows === 'object') {
    state.extraDep = Number(snap.flows.extraDepositUsd || 0);
    const hasPending = Boolean(snap.flows.hasQuarantined);
    state.flowResolved = !hasPending;
    state.quarantinedFlowId = snap.flows.quarantinedFlowId || '';
    if (snap.flows.lastLabel) state.flowLabel = sanitizeCopy(snap.flows.lastLabel);
    state.flowItems = Array.isArray(snap.flows.items) ? snap.flows.items : [];
    const qItem = state.flowItems.find(it => String(it.status || '').toLowerCase() === 'quarantined');
    state.quarantinedDeltaUsd = qItem
      ? (typeof qItem.deltaUsd === 'number' ? qItem.deltaUsd : (Number(qItem.delta_micro || qItem.deltaMicro || 0) / 1e6))
      : 0;
  }

  if (snap.zakat && typeof snap.zakat === 'object') {
    state.zakatReport = snap.zakat;
    if (typeof snap.zakat.purification_due_micro === 'number') {
      state.purificationUsd = snap.zakat.purification_due_micro / 1e6;
    }
    if (typeof snap.zakat.elapsed_lunar_days === 'number') {
      state.elapsedLunarDays = snap.zakat.elapsed_lunar_days;
    }
  }

  if (snap.update && typeof snap.update === 'object') {
    renderUpdateStatus(snap.update);
  }

  renderHeaderAndAccountStatus();

  if (!fromTick) {
    renderCoinsTable();
    renderHoldingsCard();
    renderPfVisuals();
    renderActivityCard();
    renderLearnCharts();
    renderTradesCard();
    renderFlowState();
    renderZakat();
    applySmartGridLayout();
  } else if (!isInteracting) {
    renderPfVisuals();
    renderActivityCard();
    renderHoldingsCard();
    renderLearnCharts();
    renderTradesCard();
    renderFlowState();
    renderZakat();
  }
}

// ── Modal Lifecycle (Outside Click + Escape + Authoritative Attribute) ──
const liveModal = document.getElementById('live-confirm-modal');
function openLiveConfirmModal() {
  if (!liveModal) return;
  liveModal.hidden = false;
  liveModal.setAttribute('data-open', '1');
  isInteracting = true;
}
function closeLiveConfirmModal() {
  if (!liveModal) return;
  liveModal.hidden = true;
  liveModal.setAttribute('data-open', '0');
  isInteracting = false;
}
if (liveModal) {
  liveModal.addEventListener('click', e => {
    if (e.target === liveModal) closeLiveConfirmModal();
  });
}
document.addEventListener('keydown', e => {
  if (e.key === 'Escape' && liveModal && !liveModal.hidden) {
    closeLiveConfirmModal();
  }
});

async function requestEngineToggle(targetPaused, confirmLive) {
  const btn = document.getElementById('btn-toggle-pause');
  if (btn) btn.disabled = true;
  try {
    const body = { paused: Boolean(targetPaused) };
    if (confirmLive) body.confirmLive = true;
    const res = await postJson('/api/engine/toggle', body);
    if (res && res.snapshot) {
      applyServerSnapshot(res.snapshot, false);
    } else if (typeof res.paused === 'boolean') {
      state.paused = res.paused;
      state.engine.paused = res.paused;
      renderHeaderAndAccountStatus();
      renderActivityCard();
    }
    showToast(state.paused ? 'Orders paused \u00b7 Live quotes active' : ((state.env === 'live' ? 'Live' : 'Testnet') + ' Spot active'));
  } catch (err) {
    showToast(err.message || 'Connect your Binance API key in Account before activating');
    if (!state.apiKeyConnected) {
      const banner = document.getElementById('empty-connect-banner');
      if (banner) banner.hidden = false;
    }
  } finally {
    if (btn) btn.disabled = false;
  }
}

// ── Wire All User Controls ──
document.querySelectorAll('[data-toggle-card]').forEach(h => h.addEventListener('click', e => {
  if (!e.target.closest('[data-close-card]')) toggleCard(h.dataset.toggleCard);
}));
document.querySelectorAll('[data-close-card]').forEach(b => b.addEventListener('click', e => {
  e.stopPropagation();
  toggleCard(b.dataset.closeCard, false);
}));

document.getElementById('open-settings-btn').addEventListener('click', () => {
  state.view = 'settings';
  document.documentElement.setAttribute('data-view', 'settings');
  saveWorkspace();
});
document.getElementById('top-venue-btn').addEventListener('click', () => jumpToExchangeKeys());
document.getElementById('btn-banner-connect').addEventListener('click', () => jumpToExchangeKeys());
document.getElementById('back-overview-btn').addEventListener('click', () => {
  state.view = 'overview';
  document.documentElement.setAttribute('data-view', 'overview');
  saveWorkspace();
});

document.getElementById('btn-toggle-pause').addEventListener('click', () => {
  if (!state.apiKeyConnected) {
    // Hit authoritative backend so HTTP 400 refusal is genuine and surfaced cleanly
    requestEngineToggle(false, false);
    return;
  }
  if (state.paused) {
    if (state.env === 'live') {
      openLiveConfirmModal();
      return;
    }
    requestEngineToggle(false, false);
  } else {
    requestEngineToggle(true, false);
  }
});

document.getElementById('btn-cancel-live-activate').addEventListener('click', () => closeLiveConfirmModal());
document.getElementById('btn-confirm-live-activate').addEventListener('click', async () => {
  closeLiveConfirmModal();
  await requestEngineToggle(false, true);
});

document.getElementById('blur-btn').addEventListener('click', () => {
  state.blur = !state.blur;
  document.documentElement.setAttribute('data-blur', state.blur ? '1' : '0');
  const bl = document.getElementById('blur-lbl');
  if (bl) bl.textContent = state.blur ? 'Show' : 'Hide';
  saveWorkspace();
});

document.querySelectorAll('[data-theme-set]').forEach(b => b.addEventListener('click', () => applyTheme(b.dataset.themeSet)));

// Venue segmented switcher -> POST /api/settings/venue
document.querySelectorAll('[data-env-set]').forEach(b => b.addEventListener('click', async () => {
  const targetVenue = b.dataset.envSet === 'live' ? 'live' : 'testnet';
  try {
    const res = await postJson('/api/settings/venue', { venue: targetVenue });
    if (res && res.snapshot) {
      applyServerSnapshot(res.snapshot, false);
    } else {
      state.env = targetVenue;
      if (targetVenue === 'live') state.paused = true;
      renderHeaderAndAccountStatus();
      renderZakat();
    }
    showToast(targetVenue === 'live' ? 'Switched to Official Binance Live' : 'Switched to Binance Spot Testnet');
  } catch (err) {
    showToast(err.message || 'Unable to switch venue');
  }
}));

// Save & Calibrate Binance API Key -> POST /api/settings/binance/save
document.getElementById('btn-save-binance').addEventListener('click', async () => {
  const inpKey = document.getElementById('inp-binance-key');
  const inpSec = document.getElementById('inp-binance-secret');
  const btn = document.getElementById('btn-save-binance');
  const apiKey = (inpKey ? inpKey.value : '').trim();
  const apiSecret = (inpSec ? inpSec.value : '').trim();
  if (!apiKey || !apiSecret) {
    showToast('Paste both your API Key and API Secret first');
    if (inpKey && !apiKey) inpKey.focus();
    else if (inpSec) inpSec.focus();
    return;
  }
  const origLabel = btn.textContent;
  btn.disabled = true;
  btn.textContent = 'Verifying & Calibrating...';
  state.calibration.status = 'calibrating';
  renderHeaderAndAccountStatus();
  try {
    const res = await postJson('/api/settings/binance/save', {
      venue: state.env,
      apiKey,
      apiSecret
    });
    // Immediately clear secrets from DOM so credentials never linger
    if (inpKey) inpKey.value = '';
    if (inpSec) inpSec.value = '';
    if (res && res.snapshot) {
      applyServerSnapshot(res.snapshot, false);
    } else {
      const bootRes = await fetch('/api/bootstrap');
      if (bootRes.ok) applyServerSnapshot(await bootRes.json(), false);
    }
    showToast('API key verified, balances synced, and calibration ready');
  } catch (err) {
    if (inpSec) inpSec.value = '';
    state.calibration.status = state.apiKeyConnected ? 'ready' : 'uncalibrated';
    renderHeaderAndAccountStatus();
    showToast(err.message || 'API verification failed');
  } finally {
    btn.disabled = false;
    btn.textContent = origLabel;
  }
});

// Recalibrate Now -> POST /api/settings/calibrate
document.getElementById('btn-recalibrate').addEventListener('click', async () => {
  const btn = document.getElementById('btn-recalibrate');
  if (!state.apiKeyConnected) {
    showToast('Connect your Binance API key first');
    return;
  }
  const orig = btn.textContent;
  btn.disabled = true;
  btn.textContent = 'Calibrating...';
  try {
    const res = await postJson('/api/settings/calibrate', {});
    if (res && res.snapshot) applyServerSnapshot(res.snapshot, false);
    showToast('Calibration and Spot wallet sync complete');
  } catch (err) {
    showToast(err.message || 'Calibration failed');
  } finally {
    btn.disabled = !state.apiKeyConnected;
    btn.textContent = orig;
  }
});

// Disconnect Key -> POST /api/settings/binance/disconnect
document.getElementById('btn-disconnect-binance').addEventListener('click', async () => {
  const btn = document.getElementById('btn-disconnect-binance');
  btn.disabled = true;
  try {
    const res = await postJson('/api/settings/binance/disconnect', { venue: state.env });
    const inpKey = document.getElementById('inp-binance-key');
    const inpSec = document.getElementById('inp-binance-secret');
    if (inpKey) inpKey.value = '';
    if (inpSec) inpSec.value = '';
    if (res && res.snapshot) {
      applyServerSnapshot(res.snapshot, false);
    } else {
      state.apiKeyConnected = false;
      state.maskedKeyHint = '';
      state.paused = true;
      state.equityUsd = 0;
      state.netCapitalUsd = 0;
      state.tradingProfitUsd = 0;
      state.cashUsd = 0;
      state.holdings = [];
      renderHeaderAndAccountStatus();
      renderPfVisuals();
      renderHoldingsCard();
    }
    showToast('API key disconnected');
  } catch (err) {
    showToast(err.message || 'Unable to disconnect key');
  } finally {
    btn.disabled = false;
  }
});

// Copy Outbound IP
document.getElementById('btn-copy-ip').addEventListener('click', async () => {
  const ip = state.outboundIp || '';
  if (!ip || ip === 'Detecting...') {
    showToast('Outbound IP is still detecting');
    return;
  }
  try {
    if (navigator.clipboard && navigator.clipboard.writeText) {
      await navigator.clipboard.writeText(ip);
    }
    showToast('Outbound IP address copied');
  } catch (e) {
    showToast('Outbound IP ready to copy');
  }
});

// Telegram Save & Test
document.getElementById('btn-save-tg').addEventListener('click', async () => {
  const inpTok = document.getElementById('inp-tg-token');
  const inpChat = document.getElementById('inp-tg-chat');
  const botToken = (inpTok ? inpTok.value : '').trim();
  const chatId = (inpChat ? inpChat.value : '').trim();
  if (!botToken || !chatId) {
    showToast('Enter both Telegram Bot Token and Chat ID');
    return;
  }
  const btn = document.getElementById('btn-save-tg');
  btn.disabled = true;
  try {
    const res = await postJson('/api/settings/telegram/save', { botToken, chatId });
    if (inpTok) inpTok.value = '';
    if (inpChat) inpChat.value = '';
    if (res && res.snapshot) {
      applyServerSnapshot(res.snapshot, false);
    } else {
      state.telegramConnected = true;
      renderHeaderAndAccountStatus();
    }
    showToast('Telegram credentials encrypted and saved');
  } catch (err) {
    if (inpTok) inpTok.value = '';
    showToast(err.message || 'Unable to save Telegram settings');
  } finally {
    btn.disabled = false;
  }
});

document.getElementById('btn-test-tg').addEventListener('click', async () => {
  const btn = document.getElementById('btn-test-tg');
  btn.disabled = true;
  try {
    const res = await postJson('/api/settings/telegram/test', {});
    showToast(res.message || 'Test alert sent to Telegram');
  } catch (err) {
    showToast(err.message || 'Telegram test alert failed');
  } finally {
    btn.disabled = false;
  }
});

// Portfolio timeframe pills
document.querySelectorAll('#pf-tf-pills .conn-btn').forEach(b => b.addEventListener('click', e => {
  e.stopPropagation();
  state.pfTf = b.dataset.tf;
  document.querySelectorAll('#pf-tf-pills .conn-btn').forEach(x => x.dataset.on = x === b ? '1' : '0');
  renderPfFull(state.pfTf);
  saveWorkspace();
}));

// Coins filter & search
document.querySelectorAll('#coin-filter-pills .conn-btn').forEach(b => b.addEventListener('click', e => {
  e.stopPropagation();
  state.coinFilter = b.dataset.cf;
  document.querySelectorAll('#coin-filter-pills .conn-btn').forEach(x => x.dataset.on = x === b ? '1' : '0');
  renderCoinsTable();
  saveWorkspace();
}));
const coinSearchInp = document.getElementById('coin-search');
if (coinSearchInp) {
  coinSearchInp.value = state.coinSearch;
  coinSearchInp.addEventListener('input', e => {
    state.coinSearch = e.target.value.trim();
    renderCoinsTable();
    saveWorkspace();
  });
}

// Activity filter pills
document.querySelectorAll('#act-filter-pills .conn-btn').forEach(b => b.addEventListener('click', e => {
  e.stopPropagation();
  state.actFilter = b.dataset.af;
  document.querySelectorAll('#act-filter-pills .conn-btn').forEach(x => x.dataset.on = x === b ? '1' : '0');
  renderActivityCard();
  saveWorkspace();
}));

// Practice deposit button (active only in seeded QA mode)
const simDepBtn = document.getElementById('btn-sim-dep');
if (simDepBtn) {
  simDepBtn.addEventListener('click', async e => {
    e.stopPropagation();
    try {
      const out = await postJson('/api/flows/simulate-deposit', { amountUsd: 500 });
      if (out && out.snapshot) applyServerSnapshot(out.snapshot, false);
      showToast('Deposit recorded \u00b7 Profit untouched');
    } catch (err) {
      showToast(err.message || 'Deposit simulation unavailable');
    }
  });
}

// Zakat controls
document.querySelectorAll('#zk-nisab-group .conn-btn').forEach(b => b.addEventListener('click', e => {
  e.stopPropagation();
  state.zakatNisab = b.dataset.zn;
  renderZakat();
  saveWorkspace();
}));
document.querySelectorAll('#zk-basis-group .conn-btn').forEach(b => b.addEventListener('click', e => {
  e.stopPropagation();
  state.zakatBasis = b.dataset.zb;
  renderZakat();
  saveWorkspace();
}));
document.querySelectorAll('[data-dl-zakat]').forEach(b => b.addEventListener('click', e => {
  e.stopPropagation();
  downloadZakat(b.dataset.dlZakat);
}));

// Switches
document.querySelectorAll('.switch').forEach(sw => sw.addEventListener('click', () => {
  if (sw.id === 'sw-zakat-toggle') {
    setZakatEnabled(!state.zakatEnabled);
    return;
  }
  sw.dataset.on = sw.dataset.on === '1' ? '0' : '1';
  showToast('Preference saved');
}));

// Backup Export & Restore
document.getElementById('btn-export-backup').addEventListener('click', async () => {
  try {
    const res = await postJson('/api/backup/export', { passphrase: 'sbta-local-backup-key' });
    if (res.archiveB64) {
      window.__SBTA_LAST_BACKUP_B64__ = res.archiveB64;
      showToast('Encrypted backup exported');
    }
  } catch (e) {
    showToast(e.message || 'Backup export failed');
  }
});
document.getElementById('btn-restore-backup').addEventListener('click', async () => {
  if (!window.__SBTA_LAST_BACKUP_B64__) {
    showToast('Export a backup first to restore');
    return;
  }
  try {
    const res = await postJson('/api/backup/restore', {
      passphrase: 'sbta-local-backup-key',
      archiveB64: window.__SBTA_LAST_BACKUP_B64__
    });
    if (res && res.snapshot) applyServerSnapshot(res.snapshot, false);
    showToast('Backup restored cleanly');
  } catch (e) {
    showToast(e.message || 'Restore rejected');
  }
});

// Software Updates Controls
document.getElementById('btn-check-update').addEventListener('click', async () => {
  const btn = document.getElementById('btn-check-update');
  btn.disabled = true;
  try {
    const res = await postJson('/api/update/check', {});
    renderUpdateStatus(res);
    const curVer = String(res.currentVersion || '').trim();
    const latVer = String(res.latestVersion || '').trim();
    const hasNewer = Boolean(res.updateAvailable) && curVer !== latVer && (!curVer || !latVer || cmpSemver(latVer, curVer) > 0);
    showToast(hasNewer ? `Update v${latVer} available` : (res.lastError || 'Already up to date'));
  } catch (e) {
    showToast(e.message || 'Could not check for updates');
  } finally {
    btn.disabled = false;
  }
});

document.getElementById('btn-download-update').addEventListener('click', async () => {
  try {
    const res = await postJson('/api/update/download', {});
    renderUpdateStatus(res);
    showToast('Downloading verified update');
  } catch (e) {
    showToast(e.message || 'Update download unavailable');
  }
});

document.getElementById('btn-install-update').addEventListener('click', async () => {
  try {
    const res = await postJson('/api/update/install', {});
    if (res.ok) showToast('Safety backup saved. Restarting to finish update');
    else showToast(res.error || 'Could not install update');
  } catch (e) {
    showToast(e.message || 'Could not install update');
  }
});

document.querySelectorAll('.btn, .conn-btn, .dl-btn').forEach(el => el.addEventListener('pointerdown', spawnRipple));
if (!IS_SHOT) {
  CARD_ORDER.forEach((id, i) => {
    const el = document.getElementById('card-' + id);
    if (el) {
      el.style.animationDelay = (i * 32) + 'ms';
      el.classList.add('entering');
    }
  });
}

// Track input focus so live SSE ticks never disrupt typing
document.addEventListener('focusin', e => {
  if (e.target && (e.target.tagName === 'INPUT' || e.target.tagName === 'TEXTAREA')) isInteracting = true;
});
document.addEventListener('focusout', e => {
  if (e.target && (e.target.tagName === 'INPUT' || e.target.tagName === 'TEXTAREA')) {
    if (!liveModal || liveModal.hidden) isInteracting = false;
  }
});

// ResizeObserver redraws charts & sparklines cleanly on any continuous window resize
let resizeRaf = 0;
function scheduleResponsiveRedraw() {
  if (resizeRaf) return;
  resizeRaf = requestAnimationFrame(() => {
    resizeRaf = 0;
    renderPfVisuals();
    renderLearnCharts();
    renderZakat();
    if (state.expandedList.includes('holdings')) renderHoldingsExpanded();
    if (state.expandedList.includes('coins')) renderDeepCard('expand-coins', state.activeCoin, COINS.map(c => c.sym), 'coin');
    if (state.expandedList.includes('statements')) renderStatementsExpanded();
  });
}
if (typeof ResizeObserver === 'function') {
  const ro = new ResizeObserver(() => scheduleResponsiveRedraw());
  const gridEl = document.getElementById('bento-grid');
  if (gridEl) ro.observe(gridEl);
}
window.addEventListener('resize', scheduleResponsiveRedraw);

// SSE Stream (stays live even while engine orders are paused!)
let sse = null;
function connectStream() {
  if (sse || IS_SHOT || document.hidden) return;
  sse = new EventSource('/api/stream');
  sse.addEventListener('tick', ev => {
    if (document.hidden) return;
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

// Render clean $0.00 initial state immediately before network roundtrip
applyTheme(state.themeMode);
renderHeaderAndAccountStatus();
renderCoinsTable();
renderHoldingsCard();
renderPfVisuals();
renderActivityCard();
renderLearnCharts();
renderTradesCard();
renderFlowState();
renderZakat();
applySmartGridLayout();
const blurLblInit = document.getElementById('blur-lbl');
if (blurLblInit) blurLblInit.textContent = state.blur ? 'Show' : 'Hide';

async function initLive() {
  try {
    const res = await fetch('/api/bootstrap');
    if (!res.ok) {
      window.__SBTA_LIVE_READY__ = true;
      return;
    }
    const snap = await res.json();
    if (snap.workspace && typeof snap.workspace === 'object') {
      const ws = snap.workspace;
      if (ws.themeMode) applyTheme(ws.themeMode);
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
      if (ws.view && ['overview', 'settings'].includes(ws.view)) {
        state.view = ws.view;
        document.documentElement.setAttribute('data-view', ws.view);
      }
    }
    applyServerSnapshot(snap, false);
    window.__SBTA_LIVE_READY__ = true;
    connectStream();
  } catch (e) {
    window.__SBTA_LIVE_READY__ = false;
  }
}

initLive();
window.addEventListener('beforeunload', saveLocalWorkspace);
"""


BOOT_HEAD_JS = r"""(function(){
  const KEY = 'sbta_workspace_v2';
  const q = new URLSearchParams(location.search);
  const h = document.documentElement;
  let saved = {};
  if (q.get('shot') !== '1') {
    try { saved = JSON.parse(localStorage.getItem(KEY) || '{}') || {}; } catch (e) { saved = {}; }
  }
  const view = q.get('view') || saved.view || 'overview';
  const env = q.get('env') || saved.env || 'testnet';
  const blurred = q.has('blur') ? q.get('blur') : (saved.blur ? '1' : '0');
  const zakatParam = q.has('zakat') ? q.get('zakat') !== '0' : (typeof saved.zakatEnabled === 'boolean' ? saved.zakatEnabled : true);
  const themeChoice = q.get('theme') || saved.themeMode || 'dark';
  const resolved = themeChoice === 'auto'
    ? (window.matchMedia && window.matchMedia('(prefers-color-scheme: light)').matches ? 'light' : 'dark')
    : themeChoice;
  if (q.get('shot') === '1') h.setAttribute('data-shot', '1');
  h.setAttribute('data-view', ['overview', 'settings'].includes(view) ? view : 'overview');
  h.setAttribute('data-env', ['testnet', 'live'].includes(env) ? env : 'testnet');
  h.setAttribute('data-paused', '1');
  h.setAttribute('data-blur', blurred === '1' ? '1' : '0');
  h.setAttribute('data-theme', resolved === 'light' ? 'light' : 'dark');
  window.__SBTA_BOOT__ = { saved, q, themeChoice, zakatEnabled: zakatParam };
})();"""


class TagAndIdAuditor(HTMLParser):
    def __init__(self):
        super().__init__()
        self.stack = []
        self.ids = {}
        self.in_code = False
        self.visible_chunks = []

    def handle_starttag(self, tag, attrs):
        t = tag.lower()
        attr_map = dict(attrs)
        el_id = attr_map.get("id")
        if el_id:
            self.ids[el_id] = self.ids.get(el_id, 0) + 1
        if t in ("style", "script"):
            self.in_code = True
        if t not in VOID_TAGS:
            self.stack.append(t)

    def handle_startendtag(self, tag, attrs):
        attr_map = dict(attrs)
        el_id = attr_map.get("id")
        if el_id:
            self.ids[el_id] = self.ids.get(el_id, 0) + 1

    def handle_endtag(self, tag):
        t = tag.lower()
        if t in ("style", "script"):
            self.in_code = False
        if t in VOID_TAGS:
            return
        if not self.stack or self.stack[-1] != t:
            raise AssertionError(f"HTML tag mismatch on </{t}>; open stack={self.stack[-5:]}")
        self.stack.pop()

    def handle_data(self, data):
        if not self.in_code and data.strip():
            self.visible_chunks.append(data.strip())


def verify_bundle(html_doc: str) -> None:
    head_bytes = html_doc.encode("utf-8")[:512]
    assert b'<meta charset="utf-8">' in head_bytes, "<meta charset> must appear within first 512 bytes"
    assert b'<meta name="viewport"' in head_bytes, "<meta viewport> must appear within first 512 bytes"

    auditor = TagAndIdAuditor()
    auditor.feed(html_doc)
    assert not auditor.stack, f"Unclosed HTML tags: {auditor.stack}"
    dup_ids = {k: v for k, v in auditor.ids.items() if v > 1}
    assert not dup_ids, f"Duplicate DOM IDs found: {dup_ids}"

    required_ids = [
        "inp-binance-key", "inp-binance-secret", "btn-save-binance",
        "btn-recalibrate", "btn-disconnect-binance", "inp-tg-token",
        "inp-tg-chat", "btn-save-tg", "btn-test-tg", "btn-toggle-pause",
        "btn-check-update", "btn-download-update", "btn-install-update",
        "live-confirm-modal", "btn-confirm-live-activate", "btn-cancel-live-activate",
    ]
    for rid in required_ids:
        assert rid in auditor.ids, f"Missing required element #{rid}"

    visible_text = " ".join(auditor.visible_chunks)
    forbidden_visible = [
        ("em_dash", re.compile(r"\u2014")),
        ("snake_case", re.compile(r"\b[a-z]{2,}_[a-z0-9_]{2,}\b")),
        ("dummy_numbers", re.compile(r"10,482|10,000|482\.60|96,420|94\.200\.148\.22|582910442|8F2A|2026-12|250\.00")),
        ("plumbing", re.compile(r"Material\s*3|Apple\s+HIG|CRC32C|OU-Kalman|Laplace-RLS|\bBrier\b|\bECE\b|SQLite|Redis|Postgres|WebKitGTK|127\.0\.0\.1|GGUF|safetensors|Shariah\s+Live|Shariah\s+Duet", re.I)),
    ]
    for name, pat in forbidden_visible:
        hits = pat.findall(visible_text)
        assert not hits, f"Forbidden visible pattern '{name}' in HTML: {hits}"

    # Verify zero hardcoded dummy numbers in JS too
    assert "10482" not in html_doc, "Dummy 10482 leaked in bundle"
    assert "96420" not in html_doc, "Dummy 96420 leaked in bundle"
    assert "94.200.148.22" not in html_doc, "Dummy IP leaked in bundle"
    assert "582910442" not in html_doc, "Dummy Telegram Chat ID leaked in bundle"


def main() -> None:
    font_css, brand_uri, binance_uri, icons_json = extract_assets()
    body_html = (
        HTML_BODY_TEMPLATE
        .replace("__BRAND_LOGO_URI__", brand_uri)
        .replace("__BINANCE_LOGO_URI__", binance_uri)
    )
    app_js = APP_JS_TEMPLATE.replace("__ICONS_JSON__", icons_json)

    doc = (
        '<!doctype html>\n'
        '<html lang="en" data-theme="dark" data-view="overview" data-env="testnet" data-paused="1" data-blur="0" data-shot="0">\n'
        '<head>\n'
        '<meta charset="utf-8">\n'
        '<meta name="viewport" content="width=device-width, initial-scale=1">\n'
        '<title>SBTA</title>\n'
        f'<script>{BOOT_HEAD_JS}</script>\n'
        f'<style>\n{font_css}\n{CSS_TEMPLATE}\n</style>\n'
        '</head>\n'
        '<body>\n'
        f'{body_html}\n'
        f'<script>\n{app_js}\n</script>\n'
        '</body>\n'
        '</html>\n'
    )

    verify_bundle(doc)
    OUT.write_text(doc, encoding="utf-8")
    print(f"Built & verified live UI bundle: {OUT} ({OUT.stat().st_size:,} bytes)")


if __name__ == "__main__":
    main()
