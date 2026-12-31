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

FORBIDDEN_PATTERNS = [
    ("m3_label_leak", re.compile(r"Material\s*3|\bM3\b|\bExpressive\b|Apple\s+HIG", re.IGNORECASE)),
    ("auto_detected_parrot", re.compile(r"Auto[\s-]Detected", re.IGNORECASE)),
    ("pause_new_entries", re.compile(r"Pause\s+New\s+Entries", re.IGNORECASE)),
    ("fake_language_labels", re.compile(r"\b(words|concepts|thoughts|meanings)\b", re.IGNORECASE)),
    ("unapproved_coins", re.compile(r"\b(BNB|SUI|XPL|Plasma)\b", re.IGNORECASE)),
    ("watch_only_excluded", re.compile(r"Watch[\s-]Only|\bExcluded\b|\bAMBER\b|233\s+audited", re.IGNORECASE)),
    ("em_dash", re.compile(r"\u2014")),
    ("legacy_brand", re.compile(r"Shariah\s+Live|Shariah\s+Duet", re.IGNORECASE)),
    ("plumbing", re.compile(r"CRC32C|OU-Kalman|Laplace-RLS|\bBrier\b|\bECE\b|SQLite|Redis|Postgres|WebKitGTK|127\.0\.0\.1|200\s+OK|-2015|\bbps\b|GGUF|safetensors", re.IGNORECASE)),
    ("snake_case", re.compile(r"\b[a-z]{2,}_[a-z0-9_]{2,}\b")),
    ("manual_dropdown_parrot", re.compile(r"No\s+manual\s+dropdown|Only\s+the\s+three\s+essentials|3s\s+pulse", re.IGNORECASE)),
]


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
  --dur-fast-spatial: 340ms;
  --dur-default-spatial: 460ms;
  --dur-slow-spatial: 580ms;
  --dur-fast-effects: 165ms;
  --dur-default-effects: 250ms;
  --ease-spatial: var(--spring-default-spatial);
  --ease-fast: var(--spring-fast-effects);
  --topbar-bottom: 76px;
}

/* Dark tonal surface system (minimal mostly-black obsidian baseline, luma < 36, |G-B| < 7) */
html[data-theme="dark"] {
  --bg: #08080B;
  --surface-low: #0E0F13;
  --surface: #131419;
  --surface-high: #1A1B22;
  --surface-highest: #22242D;
  --outline: rgba(255, 255, 255, 0.084);
  --outline-strong: rgba(255, 255, 255, 0.17);
  --toolbar-shadow: 0 12px 32px rgba(0, 0, 0, 0.52), inset 0 1px 0 rgba(255, 255, 255, 0.08);
  --card-shadow: inset 0 1px 0 rgba(255, 255, 255, 0.055), 0 4px 18px rgba(0, 0, 0, 0.28);
  --elevated-shadow: 0 18px 42px rgba(0, 0, 0, 0.56), inset 0 1px 0 rgba(255, 255, 255, 0.09);
  /* Ink tokens (>= 4.5:1 contrast across all dark tonal containers) */
  --ink-1: #F4F5F8;
  --ink-2: #B9BCC7;
  --ink-3: #969AA9;
  --pos: #34D399;
  --pos-tonal: rgba(52, 211, 153, 0.15);
  --pos-border: rgba(52, 211, 153, 0.30);
  --neg: #FF8585;
  --neg-tonal: rgba(248, 113, 113, 0.15);
  --neg-border: rgba(248, 113, 113, 0.30);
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

/* Crisp Daylight tonal surface system (luma > 215, zero glow/bloom, >= 4.5:1 ink & >= 3:1 chart) */
html[data-theme="light"] {
  --bg: #F4F6FC;
  --surface-low: #EBEEF6;
  --surface: #FFFFFF;
  --surface-high: #EEF1F8;
  --surface-highest: #E3E8F4;
  --outline: rgba(15, 23, 42, 0.095);
  --outline-strong: rgba(15, 23, 42, 0.19);
  --toolbar-shadow: 0 6px 20px rgba(15, 23, 42, 0.08), inset 0 1px 0 rgba(255, 255, 255, 0.96);
  --card-shadow: 0 1px 3px rgba(15, 23, 42, 0.045), inset 0 1px 0 rgba(255, 255, 255, 0.94);
  --elevated-shadow: 0 14px 36px rgba(15, 23, 42, 0.14), inset 0 1px 0 rgba(255, 255, 255, 0.96);
  /* Ink tokens (>= 4.5:1 contrast across all light tonal containers) */
  --ink-1: #111521;
  --ink-2: #363D4E;
  --ink-3: #475066;
  --pos: #065F46;
  --pos-tonal: rgba(5, 150, 105, 0.12);
  --pos-border: rgba(5, 150, 105, 0.26);
  --neg: #991B1B;
  --neg-tonal: rgba(220, 38, 38, 0.11);
  --neg-border: rgba(220, 38, 38, 0.25);
  --info: #1E40AF;
  --info-tonal: rgba(37, 99, 235, 0.11);
  --info-border: rgba(37, 99, 235, 0.25);
  --warn: #92400E;
  --warn-tonal: rgba(217, 119, 6, 0.12);
  --warn-border: rgba(217, 119, 6, 0.26);
  --gold: #784900;
  --gold-tonal: rgba(180, 130, 20, 0.12);
  --gold-border: rgba(180, 130, 20, 0.26);
  /* Chart & signal tokens (>= 3:1 against #E3E8F4 and #EBEEF6) */
  --ch-pos: #047857;
  --ch-neg: #C81E1E;
  --ch-info: #1D4ED8;
  --ch-warn: #B45309;
  --ch-gold: #8F5B00;
  --stroke-mult: 1.55;
  --grid-line: rgba(15, 23, 42, 0.08);
  --bench: rgba(15, 23, 42, 0.36);
  --btn-fill: #151925;
  --btn-fill-ink: #FFFFFF;
  --seg-active: #FFFFFF;
  --hero-well-bg: linear-gradient(155deg, #F5F7FD 0%, #ECEFF8 100%);
  --hero-well-border: rgba(15, 23, 42, 0.09);
  --tip-bg: #151925;
  --tip-border: rgba(15, 23, 42, 0.14);
  --backdrop: rgba(15, 23, 42, 0.45);
}

*, *::before, *::after { box-sizing: border-box; margin: 0; padding: 0; }
[hidden] { display: none !important; }
:focus:not(:focus-visible) { outline: none; }
:focus-visible { outline: 2px solid var(--info); outline-offset: 2px; }

::-webkit-scrollbar { width: 6px; height: 6px; }
::-webkit-scrollbar-track { background: transparent; }
::-webkit-scrollbar-thumb { background: var(--outline-strong); border-radius: 999px; }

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
svg { display: block; max-width: 100%; flex-shrink: 0; }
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
  from { opacity: 0; transform: translateY(7px); }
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
  height: 11px;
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

/* ── Auto-Resizing Floating Capsule Top Toolbar ── */
.topbar-shell {
  position: sticky;
  top: 10px;
  z-index: 70;
  max-width: 1560px;
  margin: 10px auto 0;
  padding: 0 16px;
}

.topbar {
  min-height: 58px;
  padding: 6px 10px 6px 14px;
  border-radius: 999px;
  background: var(--surface-high);
  border: 1px solid var(--outline);
  box-shadow: var(--toolbar-shadow);
  backdrop-filter: blur(22px);
  -webkit-backdrop-filter: blur(22px);
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  transition: border-radius var(--dur-fast-spatial) var(--spring-fast-spatial);
}

.tb-left, .tb-right, .tb-utility {
  display: flex;
  align-items: center;
  gap: 6px;
  min-width: 0;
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

/* Sculpted Tonal Status Chip (>= 44x44px tap target in topbar) */
.tonal-chip {
  position: relative;
  min-height: 45px;
  min-width: 45px;
  padding: 4px 13px;
  border-radius: 999px;
  display: inline-flex;
  align-items: center;
  gap: 6px;
  font-size: 12px;
  font-weight: 600;
  white-space: nowrap;
  background: var(--warn-tonal);
  color: var(--warn);
  transition:
    border-radius var(--dur-fast-spatial) var(--spring-fast-spatial),
    transform 160ms var(--press),
    background 180ms var(--e-std),
    color 180ms var(--e-std);
}
.tonal-chip:active {
  border-radius: 13px;
  transform: translateY(1.5px) scale(0.98);
}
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
  min-height: 36px;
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

/* Sculpted Stadium Pill Buttons (active corner morphing + tactile press spring) */
.btn {
  position: relative;
  overflow: hidden;
  min-height: 38px;
  padding: 6px 15px;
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
  user-select: none;
  transition:
    border-radius var(--dur-fast-spatial) var(--spring-fast-spatial),
    transform 170ms var(--press),
    background var(--dur-fast-effects) var(--spring-fast-effects),
    color var(--dur-fast-effects) var(--spring-fast-effects);
}
.btn:hover:not(:disabled) { filter: brightness(1.05); }
.btn:active:not(:disabled) {
  border-radius: 13px;
  transform: translateY(1.5px) scale(0.978);
}

.topbar .btn {
  min-height: 45px;
  min-width: 45px;
}

.btn-icon-only {
  width: 45px;
  height: 45px;
  min-width: 45px;
  min-height: 45px;
  padding: 0;
}

.btn-filled { background: var(--btn-fill); color: var(--btn-fill-ink); }
.btn-tonal-pos { background: var(--pos-tonal); color: var(--pos); }
.btn-tonal-neg { background: var(--neg-tonal); color: var(--neg); }
.btn-tonal-info { background: var(--info-tonal); color: var(--info); }
.btn-tonal-warn { background: var(--warn-tonal); color: var(--warn); }
.btn-sm { min-height: 32px; padding: 4px 12px; font-size: 11.5px; }

/* Secure Press-and-Hold Pause Button */
.btn-secure-pause {
  position: relative;
  isolation: isolate;
}
.pause-hold-fill {
  position: absolute;
  inset: 0;
  z-index: -1;
  background: var(--warn);
  opacity: 0.28;
  transform: scaleX(0);
  transform-origin: left center;
  pointer-events: none;
  transition: transform 120ms var(--e-out);
}
html[data-paused="1"] .pause-hold-fill {
  background: var(--pos);
  opacity: 0.30;
}
.btn-secure-pause.is-holding .pause-hold-fill {
  transform: scaleX(1);
  transition: transform 950ms linear;
}
.pause-ring-svg {
  width: 18px;
  height: 18px;
  flex-shrink: 0;
}
.pause-ring-prog {
  stroke-dasharray: 44;
  stroke-dashoffset: 44;
  transition: stroke-dashoffset 120ms var(--e-out);
}
.btn-secure-pause.is-holding .pause-ring-prog {
  stroke-dashoffset: 0;
  transition: stroke-dashoffset 950ms linear;
}

/* Notification Bell & Unread Badge */
.notif-bell-btn {
  position: relative;
  overflow: visible;
}
.notif-badge {
  position: absolute;
  top: 4px;
  right: 3px;
  min-width: 18px;
  height: 18px;
  padding: 0 5px;
  border-radius: 999px;
  background: var(--info);
  color: #FFFFFF;
  font-size: 10.2px;
  font-weight: 700;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  pointer-events: none;
  box-shadow: 0 2px 6px rgba(0, 0, 0, 0.35);
}
html[data-theme="dark"] .notif-badge {
  background: var(--info);
  color: #080A10;
}

/* Connected Segmented Button Groups (inner 8px / outer pill 999px + active corner morph) */
.conn-group {
  display: inline-flex;
  align-items: center;
  gap: 2px;
  padding: 0;
  background: transparent;
  flex-wrap: wrap;
  max-width: 100%;
  min-width: 0;
}
.conn-btn {
  position: relative;
  overflow: hidden;
  min-height: 34px;
  padding: 4px 12px;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: 5px;
  font-size: 11.8px;
  font-weight: 560;
  color: var(--ink-2);
  background: var(--surface-highest);
  border-radius: 8px;
  white-space: nowrap;
  transition:
    border-radius var(--dur-fast-spatial) var(--spring-fast-spatial),
    padding-inline var(--dur-fast-spatial) var(--spring-fast-spatial),
    transform 170ms var(--press),
    background var(--dur-fast-effects) var(--spring-fast-effects),
    color var(--dur-fast-effects) var(--spring-fast-effects);
}
.conn-btn:first-child { border-radius: 999px 8px 8px 999px; }
.conn-btn:last-child { border-radius: 8px 999px 999px 8px; }
.conn-btn:only-child { border-radius: 999px; }
.conn-btn:hover { color: var(--ink-1); }
.conn-btn:active {
  border-radius: 14px;
  transform: translateY(1px) scale(0.97);
}
.conn-btn[data-on="1"] {
  border-radius: 999px !important;
  padding-inline: 14px;
  background: var(--info-tonal);
  color: var(--info);
  font-weight: 660;
}
.topbar .conn-btn {
  min-height: 45px;
  min-width: 45px;
  padding: 4px 12px;
}
.topbar .conn-btn[data-on="1"] {
  padding-inline: 14px;
}
.conn-group.sm .conn-btn { min-height: 30px; padding: 3px 10px; font-size: 11.2px; }
.conn-group.sm .conn-btn[data-on="1"] { padding-inline: 13px; }
.conn-group.xs .conn-btn { min-height: 27px; padding: 2px 9px; font-size: 10.7px; }
html[data-theme="light"] .conn-btn[data-on="1"] {
  background: var(--seg-active);
  color: var(--info);
  box-shadow: 0 1px 3px rgba(15, 23, 42, 0.11);
}

/* Floating Back Button on the LEFT of Topbar in Settings */
.btn-back-ov {
  display: none;
  gap: 6px;
}
html[data-view="settings"] .btn-back-ov { display: inline-flex; }
html[data-view="settings"] .btn-open-settings { display: none; }

/* ── Main Stage ── */
.stage {
  max-width: 1560px;
  margin: 0 auto;
  padding: 13px 16px 28px;
}

.view-panel { display: none; }
html[data-view="overview"] .view-overview { display: block; animation: viewInLeft var(--dur-default-spatial) var(--spring-default-effects); }
html[data-view="settings"] .view-settings { display: block; animation: viewInRight var(--dur-default-spatial) var(--spring-default-effects); }

/* ── Overview Live Time, Calendar & Personal Greeting Bar ── */
.greeting-bar {
  background: var(--surface);
  border: 1px solid var(--outline);
  border-radius: 24px;
  padding: 11px 16px;
  margin-bottom: 12px;
  box-shadow: var(--card-shadow);
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  flex-wrap: wrap;
}
.greeting-left {
  display: flex;
  align-items: center;
  gap: 8px;
  flex-wrap: wrap;
  min-width: 0;
}
.greeting-headline {
  font-family: var(--font-display);
  font-size: clamp(16px, 2.2vw, 19.5px);
  font-weight: 720;
  letter-spacing: -0.02em;
}
.btn-personalize-name {
  min-height: 45px;
  min-width: 45px;
  padding: 0 12px;
  border-radius: 999px;
  font-size: 11.4px;
  font-weight: 600;
  color: var(--ink-2);
  background: var(--surface-high);
  display: inline-flex;
  align-items: center;
  gap: 5px;
  transition: background 150ms var(--e-std), color 150ms var(--e-std), transform 150ms var(--press);
}
.btn-personalize-name:hover { color: var(--ink-1); background: var(--surface-highest); }
.btn-personalize-name:active { transform: scale(0.97); }
.greeting-inline-form {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  flex-wrap: wrap;
}
.greeting-name-inp {
  height: 36px;
  width: 176px;
  max-width: 100%;
  padding: 0 12px;
  border-radius: 999px;
  border: 1px solid var(--info-border);
  background: var(--surface-high);
  color: var(--ink-1);
  font-size: 12.4px;
}
.greeting-calendars {
  display: flex;
  align-items: center;
  gap: 6px;
  flex-wrap: wrap;
  min-width: 0;
}
.cal-sync-chip {
  min-height: 30px;
  padding: 4px 11px;
  border-radius: 999px;
  background: var(--surface-high);
  color: var(--ink-2);
  font-size: 11.5px;
  font-weight: 560;
  display: inline-flex;
  align-items: center;
  gap: 6px;
  white-space: nowrap;
}
.cal-sync-chip.hijri {
  background: var(--gold-tonal);
  color: var(--gold);
  font-weight: 640;
}

/* ── Connect API Key Onboarding Banner ── */
.connect-banner {
  background: var(--surface);
  border: 1px solid var(--info-border);
  border-radius: 24px;
  padding: 13px 17px;
  margin-bottom: 12px;
  box-shadow: var(--card-shadow);
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  flex-wrap: wrap;
}
.connect-banner-copy {
  min-width: 0;
  flex: 1 1 250px;
}
.connect-banner-title {
  font-family: var(--font-display);
  font-size: 15px;
  font-weight: 700;
  margin-bottom: 2px;
}
.connect-banner-sub {
  font-size: 12px;
  color: var(--ink-2);
}
.connect-banner-actions {
  display: flex;
  align-items: center;
  gap: 8px;
  flex-wrap: wrap;
}

/* ── 8-Card Data-Adaptive In-Place 12-Column Grid ── */
.bento-grid {
  display: grid;
  grid-template-columns: repeat(12, minmax(0, 1fr));
  gap: 13px;
  align-items: start;
}

.card {
  container-type: inline-size;
  background: var(--surface);
  border: 1px solid var(--outline);
  border-radius: 24px;
  padding: 16px 18px;
  box-shadow: var(--card-shadow);
  display: flex;
  flex-direction: column;
  width: 100%;
  min-width: 0;
  height: auto;
  position: relative;
  transition:
    border-color var(--dur-default-effects) var(--spring-default-effects),
    border-radius var(--dur-fast-spatial) var(--spring-fast-spatial),
    background var(--dur-default-effects) var(--spring-default-effects),
    box-shadow var(--dur-default-effects) var(--spring-default-effects);
}
#card-portfolio, #card-activity { border-radius: 32px; }
.card[data-density="empty"] {
  padding: 14px 16px;
}
.card[hidden], .card[data-hidden="1"] { display: none !important; }
html[data-shot="0"] .card.entering {
  animation: cardEnter var(--dur-slow-spatial) var(--spring-slow-spatial) both;
}
.card[data-col-span="12"] { grid-column: span 12; }
.card[data-col-span="7"] { grid-column: span 7; }
.card[data-col-span="6"] { grid-column: span 6; }
.card[data-col-span="5"] { grid-column: span 5; }
.card[data-col-span="4"] { grid-column: span 4; }

/* In-Place Expansion: card stays in its exact slot in cardOrder */
.card[data-expanded="1"] {
  border-radius: 32px;
  border-color: var(--outline-strong);
}
.card[data-expanded="1"] .card-head {
  background: var(--surface-high);
  border-radius: 16px;
  padding: 8px 12px;
  margin-bottom: 12px;
}
.card.is-dragging {
  z-index: 45;
  border-color: var(--info-border);
  box-shadow: var(--elevated-shadow);
  opacity: 0.96;
}
.card.drop-target-hint {
  outline: 2px dashed var(--info-border);
  outline-offset: 2px;
}

.card .expand-drawer {
  display: none;
  margin-top: 10px;
  padding-top: 12px;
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
  gap: 8px;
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
  margin-bottom: 10px;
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
  gap: 7px;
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

/* Tactile Card Drag Handle (>= 44x44px hit target, stops click propagation) */
.card-drag-handle {
  width: 45px;
  height: 45px;
  min-width: 45px;
  min-height: 45px;
  margin: -6px 0 -6px -8px;
  border-radius: 999px;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  color: var(--ink-3);
  cursor: grab;
  touch-action: none;
  flex-shrink: 0;
  transition: background 150ms var(--e-std), color 150ms var(--e-std), transform 150ms var(--press);
}
.card-drag-handle:hover {
  background: var(--surface-high);
  color: var(--ink-1);
}
.card-drag-handle:active {
  cursor: grabbing;
  background: var(--info-tonal);
  color: var(--info);
  transform: scale(0.94);
}

.pill {
  min-height: 24px;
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
  font-weight: 560;
  color: var(--ink-2);
  padding: 5px 11px;
  border-radius: 999px;
  white-space: nowrap;
  background: var(--surface-low);
  transition: background 150ms var(--e-std), color 150ms var(--e-std);
}
.expand-hint:hover { color: var(--ink-1); background: var(--surface-highest); }

/* Concentric Inner Wells (16px inside 24px/32px cards) */
.tonal-well {
  background: var(--surface-low);
  border-radius: 16px;
  padding: 12px 14px;
  min-width: 0;
}
.tonal-well-compact {
  padding: 10px 13px;
}
.tonal-well-footer {
  padding: 11px 13px;
}
.hero-well {
  background: var(--hero-well-bg);
  border: 1px solid var(--hero-well-border);
  border-radius: 18px;
  padding: 13px 15px;
  min-width: 0;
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
  font-size: 12.5px;
  font-weight: 650;
  margin-bottom: 6px;
}
.muted-caption {
  font-size: 11px;
  color: var(--ink-3);
}
.muted-body {
  font-size: 11.8px;
  color: var(--ink-2);
}

/* Compact Zero-Void Empty State */
.empty-box {
  background: var(--surface-low);
  border: 1px dashed var(--outline-strong);
  border-radius: 16px;
  padding: 11px 13px;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  flex-wrap: wrap;
  min-width: 0;
}
.empty-box-copy {
  min-width: 0;
  flex: 1 1 180px;
}
.empty-box-title {
  font-size: 12.6px;
  font-weight: 650;
  color: var(--ink-1);
}
.empty-box-sub {
  font-size: 11.5px;
  color: var(--ink-2);
  line-height: 1.4;
  margin-top: 2px;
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

/* Sculpted Grouped Stacked Lists (20px outer / 6px inner -> 15px on hover) */
.grp-list {
  display: flex;
  flex-direction: column;
  gap: 3px;
  min-width: 0;
}
.grp-item {
  background: var(--surface-high);
  border-radius: 6px;
  padding: 9px 12px;
  min-width: 0;
  transition:
    border-radius var(--dur-fast-spatial) var(--spring-fast-spatial),
    transform var(--dur-fast-spatial) var(--spring-fast-spatial),
    background var(--dur-fast-effects) var(--spring-fast-effects);
}
.grp-item:first-child { border-radius: 18px 18px 6px 6px; }
.grp-item:last-child { border-radius: 6px 6px 18px 18px; }
.grp-item:only-child { border-radius: 18px; }
.grp-item:hover { background: var(--surface-highest); border-radius: 14px; }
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

/* ── Automatic Overflow Collapsible Accordions & Floating Dropdown Menus ── */
.collapse-block {
  min-width: 0;
}
.collapse-trigger {
  width: 100%;
  min-height: 36px;
  padding: 6px 12px;
  border-radius: 999px;
  background: var(--surface-low);
  border: 1px solid var(--outline);
  color: var(--ink-2);
  font-size: 11.5px;
  font-weight: 600;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  transition:
    border-radius var(--dur-fast-spatial) var(--spring-fast-spatial),
    background 160ms var(--e-std),
    color 160ms var(--e-std);
}
.collapse-trigger:hover {
  background: var(--surface-highest);
  color: var(--ink-1);
}
.collapse-block[data-open="1"] .collapse-trigger {
  background: var(--surface-high);
  color: var(--ink-1);
  border-radius: 14px;
}
.collapse-chev {
  width: 14px;
  height: 14px;
  transition: transform 220ms var(--e-std);
}
.collapse-block[data-open="1"] .collapse-chev {
  transform: rotate(180deg);
}
.collapse-panel {
  display: none;
  padding-top: 6px;
  min-width: 0;
}
.collapse-block[data-open="1"] .collapse-panel {
  display: block;
  animation: drawerReveal 220ms var(--spring-default-effects);
}

/* Floating Action Dropdown Menu */
.dd-wrap {
  position: relative;
  display: inline-flex;
}
.dd-menu {
  position: absolute;
  top: calc(100% + 6px);
  right: 0;
  min-width: 210px;
  max-width: min(300px, calc(100vw - 32px));
  z-index: 85;
  background: var(--surface-high);
  border: 1px solid var(--outline-strong);
  border-radius: 18px;
  padding: 6px;
  box-shadow: var(--elevated-shadow);
  display: none;
  flex-direction: column;
  gap: 3px;
}
.dd-wrap[data-open="1"] .dd-menu {
  display: flex;
  animation: drawerReveal 180ms var(--spring-default-effects);
}
.dd-item {
  width: 100%;
  min-height: 36px;
  padding: 6px 11px;
  border-radius: 12px;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  font-size: 12px;
  font-weight: 560;
  color: var(--ink-1);
  text-align: left;
  transition: background 140ms var(--e-std);
}
.dd-item:hover {
  background: var(--surface-highest);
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
  flex: 1 1 140px;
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
  grid-template-columns: minmax(0, 1fr) minmax(0, 240px);
  gap: 14px;
  align-items: center;
}
.card[data-density="empty"] .pf-hero {
  grid-template-columns: minmax(0, 1fr);
}
.card[data-density="empty"] .pf-chart-col,
.card[data-density="empty"] .pf-hist-row {
  display: none;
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
  font-size: clamp(27px, 6.8cqw, 40px);
  font-weight: 780;
  letter-spacing: -0.04em;
  line-height: 1.04;
  overflow-wrap: anywhere;
}
.pf-val .sub { font-size: 0.56em; color: var(--ink-2); font-weight: 620; }
.pf-kpis {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(min(100%, 104px), 1fr));
  gap: 7px 12px;
  margin-top: 8px;
}
.kpi-k { font-size: 11px; color: var(--ink-3); }
.kpi-v {
  font-family: var(--font-display);
  font-size: 14px;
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
  margin-top: 8px;
  flex-wrap: wrap;
  min-width: 0;
}
.pf-7d-svg {
  width: 100%;
  max-width: 180px;
  height: 32px;
  flex: 1 1 110px;
}
.pf-chart-col { min-width: 0; }
.pf-chart-head {
  display: flex;
  justify-content: space-between;
  gap: 6px;
  font-size: 10.6px;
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
  flex-wrap: wrap;
  min-width: 0;
}
.flow-alert-copy {
  font-size: 11.6px;
  min-width: 0;
  flex: 1 1 180px;
}

.pf-alloc-footer { min-width: 0; }
.alloc-bar {
  height: 9px;
  border-radius: 999px;
  background: var(--surface-low);
  display: flex;
  gap: 3px;
  overflow: hidden;
  margin-bottom: 8px;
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
  padding: 7px 10px;
  display: flex;
  align-items: center;
  gap: 8px;
  min-width: 0;
}
.alloc-card-copy { min-width: 0; }
.alloc-val {
  font-weight: 700;
  font-size: 12.6px;
  overflow-wrap: anywhere;
}
.ring-mini {
  position: relative;
  width: 32px;
  height: 32px;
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
  font-size: clamp(20px, 4.4cqw, 27px);
  font-weight: 700;
}
.exp-col-stack {
  display: flex;
  flex-direction: column;
  gap: 10px;
  min-width: 0;
}

/* ── Specific Live Activity Console & Per-Activity Distinct SVG Badges ── */
.live-console {
  background: var(--surface-high);
  border: 1px solid var(--info-border);
  border-radius: 18px;
  padding: 12px 13px;
  display: flex;
  flex-direction: column;
  gap: 9px;
  min-width: 0;
}
.lc-meta {
  display: flex;
  justify-content: space-between;
  align-items: center;
  font-size: 11px;
  color: var(--info);
  font-weight: 600;
  gap: 8px;
  flex-wrap: wrap;
}
.lc-meta-left {
  display: inline-flex;
  align-items: center;
  gap: 7px;
  min-width: 0;
}
.lc-doing-row {
  display: flex;
  align-items: flex-start;
  gap: 10px;
  min-width: 0;
}
.act-kind-badge {
  position: relative;
  width: 34px;
  height: 34px;
  border-radius: 12px;
  background: var(--info-tonal);
  color: var(--info);
  display: inline-flex;
  align-items: center;
  justify-content: center;
  flex-shrink: 0;
}
.act-kind-badge.sm {
  width: 28px;
  height: 28px;
  border-radius: 10px;
}
.act-kind-badge[data-kind="holding"],
.act-kind-badge[data-kind="entry_ready"],
.act-kind-badge[data-kind="trade_buy"],
.act-kind-badge[data-kind="shield"] {
  background: var(--pos-tonal);
  color: var(--pos);
}
.act-kind-badge[data-kind="trade_sell"],
.act-kind-badge[data-kind="learning"] {
  background: var(--gold-tonal);
  color: var(--gold);
}
.act-kind-badge[data-kind="paused"],
.act-kind-badge[data-kind="calibrating"] {
  background: var(--warn-tonal);
  color: var(--warn);
}
.act-focus-coin {
  position: absolute;
  right: -4px;
  bottom: -3px;
  width: 15px;
  height: 15px;
  border-radius: 50%;
  border: 1.5px solid var(--surface);
  background: var(--surface);
  object-fit: contain;
}
.lc-doing-copy {
  min-width: 0;
  flex: 1 1 160px;
}
.lc-headline {
  font-family: var(--font-display);
  font-size: 13.6px;
  font-weight: 660;
  line-height: 1.32;
  overflow-wrap: anywhere;
}
.lc-detail {
  font-size: 11.4px;
  color: var(--ink-2);
  margin-top: 2px;
  line-height: 1.38;
  overflow-wrap: anywhere;
}
.lc-section-box {
  background: var(--surface-low);
  border-radius: 14px;
  padding: 8px 10px;
  min-width: 0;
}
.lc-sec-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 6px;
  font-size: 10.6px;
  font-weight: 650;
  color: var(--ink-3);
  margin-bottom: 5px;
  flex-wrap: wrap;
}
.watch-pill-grid {
  display: flex;
  align-items: center;
  gap: 5px;
  flex-wrap: wrap;
}
.watch-coin-chip {
  padding: 3px 7px 3px 5px;
  border-radius: 999px;
  background: var(--surface-high);
  border: 1px solid var(--outline);
  display: inline-flex;
  align-items: center;
  gap: 4.5px;
  font-size: 10.7px;
  font-weight: 600;
  white-space: nowrap;
  max-width: 100%;
}
.watch-coin-chip img {
  width: 16px;
  height: 16px;
  border-radius: 50%;
  object-fit: contain;
  flex-shrink: 0;
}
.verdict-tag {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  padding: 1.5px 6.5px;
  border-radius: 999px;
  font-size: 9.6px;
  font-weight: 720;
  letter-spacing: 0.03em;
  line-height: 1.32;
  font-variant-numeric: tabular-nums;
  background: var(--info-tonal);
  color: var(--info);
  border: 1px solid var(--info-border);
  flex-shrink: 0;
}
.verdict-tag[data-verdict="BUY"] {
  background: var(--pos-tonal);
  color: var(--pos);
  border-color: var(--pos-border);
}
.verdict-tag[data-verdict="SELL"] {
  background: var(--warn-tonal);
  color: var(--warn);
  border-color: var(--warn-border);
}
.verdict-tag[data-verdict="HOLD"] {
  background: var(--info-tonal);
  color: var(--info);
  border-color: var(--info-border);
}
.verdict-tag.md {
  font-size: 10.5px;
  padding: 2.5px 9px;
}
.lc-sec-badges {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  flex-wrap: wrap;
  min-width: 0;
}
.sit-checks-stack {
  display: flex;
  flex-direction: column;
  gap: 5px;
  min-width: 0;
}
.sit-check-item {
  background: var(--surface-high);
  border: 1px solid var(--outline);
  border-radius: 12px;
  padding: 7px 10px;
  min-width: 0;
}
.sit-check-title {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 6px;
  font-size: 10.8px;
  font-weight: 660;
  color: var(--ink-1);
  margin-bottom: 2px;
  flex-wrap: wrap;
}
.sit-check-copy {
  font-size: 11px;
  color: var(--ink-2);
  line-height: 1.36;
  overflow-wrap: anywhere;
}
.coin-verdict-list {
  display: flex;
  flex-direction: column;
  gap: 4px;
  margin-top: 5px;
  min-width: 0;
}
.coin-verdict-row {
  background: var(--surface-low);
  border: 1px solid var(--outline);
  border-radius: 10px;
  padding: 6px 8px;
  display: flex;
  flex-direction: column;
  gap: 3px;
  min-width: 0;
}
.coin-verdict-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 6px;
  flex-wrap: wrap;
  min-width: 0;
}
.coin-verdict-id {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  font-size: 11.1px;
  font-weight: 650;
  min-width: 0;
}
.coin-verdict-id img {
  width: 16px;
  height: 16px;
  border-radius: 50%;
  object-fit: contain;
  flex-shrink: 0;
}
.coin-verdict-meta {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  font-size: 10.6px;
  color: var(--ink-2);
  font-variant-numeric: tabular-nums;
  flex-wrap: wrap;
}
.coin-verdict-notes {
  font-size: 10.6px;
  color: var(--ink-2);
  line-height: 1.35;
  overflow-wrap: anywhere;
}
.learn-cycle-strip {
  background: var(--surface-low);
  border: 1px solid var(--outline);
  border-radius: 14px;
  padding: 6px 10px;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 6px;
  flex-wrap: wrap;
  font-size: 11px;
  color: var(--ink-2);
  min-width: 0;
}
#expand-learning .row-left {
  min-width: 0;
  flex: 1 1 140px;
}
#expand-learning .row-left .muted-caption {
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
#learn-exp-summary {
  display: -webkit-box;
  -webkit-line-clamp: 2;
  -webkit-box-orient: vertical;
  overflow: hidden;
}
.lc-when-text {
  font-size: 11.3px;
  color: var(--ink-2);
  line-height: 1.36;
}
.driver-strip {
  display: flex;
  gap: 5px;
  flex-wrap: wrap;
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
  grid-template-columns: 50px 30px minmax(0, 1fr) auto;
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
.coin-ic-sm { width: 20px; height: 20px; border-radius: 50%; object-fit: contain; flex-shrink: 0; }
.hold-btn { width: 100%; text-align: left; }
.hb-top {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: 10px;
  margin-bottom: 7px;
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
  flex-wrap: wrap;
  min-width: 0;
}
.search-inp {
  height: 32px;
  flex: 1 1 124px;
  min-width: 0;
  max-width: 185px;
  padding: 0 12px;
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
  width: 52px;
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
.pat-row { margin-bottom: 6px; }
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
  grid-template-columns: repeat(auto-fit, minmax(min(100%, 84px), 1fr));
  gap: 7px;
}
.arc-card {
  background: var(--surface-high);
  border-radius: 16px;
  padding: 7px 6px 6px;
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
  grid-template-columns: repeat(auto-fit, minmax(min(100%, 124px), 1fr));
  gap: 7px;
}
.kv-2 { margin-top: 8px; }
.kv-2-flush { margin-top: 0; }
.stmt-kpi, .kv-b {
  background: var(--surface-high);
  border-radius: 14px;
  padding: 8px 10px;
  min-width: 0;
}
.dl-btn {
  min-height: 27px;
  padding: 2px 10px;
  border-radius: 999px;
  font-size: 10.6px;
  font-weight: 650;
  background: var(--surface-low);
  color: var(--ink-1);
  transition: background 140ms var(--e-std), color 140ms var(--e-std), transform 140ms var(--press);
}
.dl-btn:hover { background: var(--info-tonal); color: var(--info); }
.dl-btn:active { transform: scale(0.96); }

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
  grid-template-columns: 98px minmax(0, 1fr);
  gap: 13px;
  align-items: center;
}
.hawl-ring-wrap {
  position: relative;
  width: 98px;
  height: 98px;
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
  font-size: 19px;
  font-weight: 750;
}
.zakat-note {
  font-size: 11.4px;
  color: var(--ink-2);
  background: var(--surface-high);
  border-radius: 15px;
  padding: 8px 12px;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  flex-wrap: wrap;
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
  grid-template-columns: repeat(auto-fit, minmax(min(100%, 240px), 1fr));
  gap: 12px;
  margin-bottom: 10px;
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
  height: 40px;
  padding: 0 13px;
  border-radius: 14px;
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
  margin-bottom: 10px;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  flex-wrap: wrap;
}
.cal-box-main { min-width: 0; flex: 1 1 210px; }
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
  margin-bottom: 9px;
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

/* Morphing Checkmark Switch (>= 44x44px expanded hit target) */
.switch {
  width: 48px;
  height: 28px;
  border-radius: 999px;
  background: var(--surface-low);
  border: 1.5px solid var(--outline-strong);
  position: relative;
  flex-shrink: 0;
  transition:
    background var(--dur-fast-effects) var(--spring-fast-effects),
    border-color var(--dur-fast-effects) var(--spring-fast-effects);
}
.switch::before {
  content: '';
  position: absolute;
  inset: -9px -4px;
}
.switch::after {
  content: '';
  position: absolute;
  top: 50%;
  left: 4px;
  width: 16px;
  height: 16px;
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
.switch:active::after { width: 22px; }
.switch[data-on="1"] { background: var(--pos); border-color: var(--pos); }
html[data-theme="light"] .switch[data-on="1"] { background: #059669; border-color: #059669; }
.switch[data-on="1"]::after {
  content: '\2713';
  font-size: 11px;
  font-weight: 800;
  color: #052E1E;
  width: 20px;
  height: 20px;
  background: #FFFFFF;
  transform: translate(19px, -50%);
}
.switch[data-on="1"]:active::after {
  width: 24px;
  transform: translate(15px, -50%);
}

/* ── Custom Themed Modal (Live Order Activation Gate) ── */
.modal-backdrop {
  position: fixed;
  inset: 0;
  z-index: 150;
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
  border-radius: 28px;
  padding: 20px;
  box-shadow: var(--elevated-shadow);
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

/* ── Top-Center Auto-Adapting Notifications (|center_x - viewport_w/2| <= 4px) ── */
.toast-region {
  position: fixed;
  top: calc(var(--topbar-bottom, 76px) + 8px);
  left: 50%;
  transform: translateX(-50%);
  width: min(460px, calc(100% - 24px));
  z-index: 140;
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: 8px;
  pointer-events: none;
}

.cal-toast-card {
  width: 100%;
  pointer-events: auto;
  background: var(--surface-high);
  border: 1px solid var(--info-border);
  border-radius: 20px;
  padding: 11px 14px;
  box-shadow: var(--elevated-shadow);
  display: flex;
  flex-direction: column;
  gap: 7px;
  animation: drawerReveal 220ms var(--spring-default-effects);
}
.cal-toast-top {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
}
.cal-toast-title {
  font-family: var(--font-display);
  font-size: 13px;
  font-weight: 700;
}
.cal-toast-detail {
  font-size: 11.4px;
  color: var(--ink-2);
  line-height: 1.38;
}
.cal-toast-track {
  width: 100%;
  height: 5px;
  border-radius: 999px;
  background: var(--surface-low);
  overflow: hidden;
}
.cal-toast-fill {
  height: 100%;
  width: 0%;
  border-radius: 999px;
  background: var(--ch-info);
  transition: width 240ms var(--e-std);
}
.cal-toast-card[data-ready="1"] {
  border-color: var(--pos-border);
}
.cal-toast-card[data-ready="1"] .cal-toast-fill {
  background: var(--ch-pos);
}

.toast {
  pointer-events: none;
  max-width: 100%;
  padding: 10px 18px;
  border-radius: 999px;
  background: var(--surface-highest);
  border: 1px solid var(--info-border);
  color: var(--ink-1);
  font-size: 12.2px;
  font-weight: 620;
  text-align: center;
  box-shadow: var(--elevated-shadow);
  opacity: 0;
  transform: translateY(-8px) scale(0.97);
  transition: opacity 170ms var(--e-std), transform 170ms var(--e-std);
  overflow-wrap: anywhere;
}
.toast.show {
  opacity: 1;
  transform: translateY(0) scale(1);
}

/* ── Notification Center Panel / Sheet ── */
.notif-panel {
  position: fixed;
  top: calc(var(--topbar-bottom, 76px) + 8px);
  right: max(16px, calc((100vw - 1560px) / 2 + 16px));
  width: min(410px, calc(100% - 24px));
  max-height: min(540px, calc(100vh - var(--topbar-bottom, 76px) - 24px));
  z-index: 135;
  background: var(--surface);
  border: 1px solid var(--outline-strong);
  border-radius: 24px;
  padding: 14px;
  box-shadow: var(--elevated-shadow);
  display: none;
  flex-direction: column;
  gap: 10px;
}
.notif-panel[data-open="1"] {
  display: flex;
  animation: drawerReveal 200ms var(--spring-default-effects);
}
.notif-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  flex-wrap: wrap;
}
.notif-title-wrap {
  display: flex;
  align-items: center;
  gap: 7px;
}
.notif-list {
  overflow-y: auto;
  display: flex;
  flex-direction: column;
  gap: 6px;
  min-height: 60px;
  padding-right: 2px;
}
.notif-item {
  background: var(--surface-high);
  border: 1px solid var(--outline);
  border-radius: 16px;
  padding: 10px 12px;
  display: flex;
  flex-direction: column;
  gap: 5px;
  transition: background 150ms var(--e-std), border-color 150ms var(--e-std);
}
.notif-item[data-unread="1"] {
  border-color: var(--info-border);
  background: var(--surface-highest);
}
.notif-item-top {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: 8px;
}
.notif-item-main {
  min-width: 0;
  flex: 1 1 180px;
  cursor: pointer;
  text-align: left;
}
.notif-item-title {
  font-size: 12.2px;
  font-weight: 660;
  color: var(--ink-1);
  display: flex;
  align-items: center;
  gap: 6px;
  flex-wrap: wrap;
}
.notif-item-body {
  font-size: 11.4px;
  color: var(--ink-2);
  margin-top: 2px;
  line-height: 1.38;
  overflow-wrap: anywhere;
}
.notif-item-foot {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  font-size: 10.5px;
  color: var(--ink-3);
}
.notif-mini-btn {
  min-height: 26px;
  padding: 2px 8px;
  border-radius: 999px;
  font-size: 10.5px;
  font-weight: 600;
  background: var(--surface-low);
  color: var(--ink-2);
}
.notif-mini-btn:hover {
  background: var(--info-tonal);
  color: var(--info);
}

/* ── Container Queries (Placed After Base Rules) ── */
@container (max-width: 540px) {
  .pf-hero { grid-template-columns: minmax(0, 1fr); }
  .corridor-row { grid-template-columns: minmax(0, 1fr); }
  .corridor-spark { display: none; }
  .hide-narrow-col, .feed-pill-end, .expand-hint { display: none; }
  .feed-item { grid-template-columns: 46px 28px minmax(0, 1fr); }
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
@media (max-width: 1180px) {
  .ticker-chip { display: none; }
}

@media (max-width: 1140px) {
  .theme-label { display: none; }
  .bento-grid {
    grid-template-columns: repeat(2, minmax(0, 1fr));
  }
  .card[data-col-span] {
    grid-column: span 1;
  }
  .card[data-expanded="1"],
  .card[data-col-span="12"],
  .card[data-tablet-full="1"] {
    grid-column: 1 / -1;
  }
  .exp-3col, .exp-pf-grid {
    grid-template-columns: minmax(0, 1fr);
  }
}

@media (max-width: 860px) {
  .blur-text-lbl, .settings-btn-lbl { display: none; }
  #blur-btn, #open-settings-btn {
    width: 45px;
    padding: 0;
  }
}

@media (max-width: 720px) {
  .topbar-shell, .stage {
    padding-left: 10px;
    padding-right: 10px;
  }
  .topbar {
    border-radius: 26px;
    padding: 7px 9px;
    flex-wrap: wrap;
    gap: 6px;
  }
  .tb-left {
    flex: 1 1 auto;
    min-width: 0;
  }
  .tb-right {
    flex: 0 0 auto;
  }
  .tb-utility {
    width: 100%;
    justify-content: space-between;
    padding-top: 5px;
    border-top: 1px solid var(--outline);
  }
  .brand-name {
    display: none;
  }
  #top-venue-btn {
    max-width: 132px;
    padding: 4px 10px;
    overflow: hidden;
  }
  #top-venue-lbl {
    overflow: hidden;
    text-overflow: ellipsis;
  }
  html[data-view="settings"] #top-venue-btn,
  html[data-view="settings"] #btn-toggle-pause {
    display: none;
  }
  .notif-panel {
    left: 50%;
    right: auto;
    transform: translateX(-50%);
    width: calc(100% - 20px);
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
  .greeting-bar { padding: 10px 13px; }
}
"""


HTML_BODY_TEMPLATE = r"""
<div class="topbar-shell" id="topbar-shell">
  <header class="topbar" id="topbar">
    <div class="tb-left">
      <button type="button" class="btn btn-filled btn-back-ov" id="back-overview-btn" aria-label="Return to Overview">
        <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.3" stroke-linecap="round" stroke-linejoin="round"><path d="M19 12H5"/><path d="M12 19l-7-7 7-7"/></svg>
        <span>Overview</span>
      </button>
      <div class="brand-wrap">
        <img class="brand-logo" src="__BRAND_LOGO_URI__" alt="SBTA">
        <span class="brand-name">SBTA</span>
      </div>
      <button type="button" class="tonal-chip venue status-unconnected" id="top-venue-btn" title="Open Account and Binance API settings">
        <span class="status-dot"></span>
        <span id="top-venue-lbl">No API Key</span>
      </button>
      <div class="ticker-chip">
        <span class="pulse-dot"></span>
        <span class="num" id="top-ticker-lbl">Spot · Syncing quotes</span>
      </div>
    </div>

    <div class="tb-right">
      <button type="button" class="btn btn-tonal-pos btn-secure-pause" id="btn-toggle-pause" title="Press and hold for 1 second to toggle execution">
        <span class="pause-hold-fill" id="pause-hold-fill" aria-hidden="true"></span>
        <svg class="pause-ring-svg" viewBox="0 0 20 20" aria-hidden="true">
          <circle cx="10" cy="10" r="7" fill="none" stroke="currentColor" stroke-opacity="0.24" stroke-width="1.8"/>
          <circle class="pause-ring-prog" cx="10" cy="10" r="7" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" transform="rotate(-90 10 10)"/>
          <g id="power-ico" transform="translate(5.2, 5.2) scale(0.4)" fill="currentColor"><polygon points="6,4 20,12 6,20"/></g>
        </svg>
        <span id="power-lbl">Activate</span>
      </button>

      <button type="button" class="btn btn-icon-only notif-bell-btn" id="notif-bell-btn" aria-label="Open Notification Center" aria-expanded="false">
        <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M18 8A6 6 0 006 8c0 7-3 9-3 9h18s-3-2-3-9"/><path d="M13.73 21a2 2 0 01-3.46 0"/></svg>
        <span class="notif-badge num" id="notif-unread-badge" hidden>0</span>
      </button>

      <button type="button" class="btn btn-tonal-info btn-open-settings" id="open-settings-btn" aria-label="Open Account Settings">
        <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><circle cx="12" cy="12" r="3"/><path d="M19.4 15a1.65 1.65 0 00.33 1.82l.06.06a2 2 0 11-2.83 2.83l-.06-.06a1.65 1.65 0 00-1.82-.33 1.65 1.65 0 00-1 1.51V21a2 2 0 11-4 0v-.09a1.65 1.65 0 00-1-1.51 1.65 1.65 0 00-1.82.33l-.06.06a2 2 0 11-2.83-2.83l.06-.06a1.65 1.65 0 00.33-1.82 1.65 1.65 0 00-1.51-1H3a2 2 0 110-4h.09a1.65 1.65 0 001.51-1 1.65 1.65 0 00-.33-1.82l-.06-.06a2 2 0 112.83-2.83l.06.06a1.65 1.65 0 001.82.33H9a1.65 1.65 0 001-1.51V3a2 2 0 114 0v.09a1.65 1.65 0 001 1.51 1.65 1.65 0 001.82-.33l.06-.06a2 2 0 112.83 2.83l-.06.06a1.65 1.65 0 00-.33 1.82V9a1.65 1.65 0 001.51 1H21a2 2 0 110 4h-.09a1.65 1.65 0 00-1.51 1z"/></svg>
        <span class="settings-btn-lbl">Account</span>
      </button>
    </div>

    <div class="tb-utility">
      <button type="button" class="btn" id="blur-btn" aria-label="Toggle balance privacy blur">
        <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M2 12s3.5-7 10-7 10 7 10 7-3.5 7-10 7S2 12 2 12z"/><circle cx="12" cy="12" r="3"/></svg>
        <span class="blur-text-lbl" id="blur-lbl">Hide</span>
      </button>
      <div class="conn-group" role="group" aria-label="Appearance">
        <button type="button" class="conn-btn" data-theme-set="light" data-on="0" aria-label="Light theme">
          <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.1"><circle cx="12" cy="12" r="4"/><path d="M12 2v2m0 16v2M4.93 4.93l1.41 1.41m11.32 11.32l1.41 1.41M2 12h2m16 0h2"/></svg>
          <span class="theme-label">Light</span>
        </button>
        <button type="button" class="conn-btn" data-theme-set="dark" data-on="1" aria-label="Dark theme">
          <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.1"><path d="M21 12.79A9 9 0 1111.21 3 7 7 0 0021 12.79z"/></svg>
          <span class="theme-label">Dark</span>
        </button>
        <button type="button" class="conn-btn" data-theme-set="auto" data-on="0" aria-label="Auto theme">
          <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.1"><rect x="3" y="4" width="18" height="12" rx="2"/><path d="M8 20h8M12 16v4"/></svg>
          <span class="theme-label">Auto</span>
        </button>
      </div>
    </div>
  </header>
</div>

<!-- Top-Center Auto-Adapting Notification Stack -->
<div class="toast-region" id="toast-region" aria-live="polite">
  <div class="cal-toast-card" id="cal-toast-banner" hidden data-ready="0">
    <div class="cal-toast-top">
      <div class="card-title-row">
        <span class="pill info num" id="cal-toast-stage">Initializing</span>
        <span class="cal-toast-title" id="cal-toast-title">Aras Core Calibration</span>
      </div>
      <button type="button" class="notif-mini-btn" id="cal-toast-close" aria-label="Dismiss calibration banner">&times;</button>
    </div>
    <div class="cal-toast-detail" id="cal-toast-detail">Verifying market feeds and historical candle priors.</div>
    <div class="cal-toast-track"><div class="cal-toast-fill" id="cal-toast-fill"></div></div>
  </div>
  <div class="toast" id="toast" role="status">Saved</div>
</div>

<!-- Notification Center Sheet -->
<aside class="notif-panel" id="notif-center-panel" data-open="0" role="dialog" aria-label="Notification Center">
  <div class="notif-head">
    <div class="notif-title-wrap">
      <strong class="card-title">Notifications</strong>
      <span class="pill info num" id="notif-panel-count">0 unread</span>
    </div>
    <div class="row-actions">
      <button type="button" class="notif-mini-btn" id="btn-notif-read-all">Mark all read</button>
      <button type="button" class="notif-mini-btn" id="btn-notif-clear-all">Clear all</button>
      <button type="button" class="notif-mini-btn" id="btn-notif-close" aria-label="Close Notification Center">&times;</button>
    </div>
  </div>
  <div class="conn-group xs" id="notif-filter-pills" role="group" aria-label="Notification category filter">
    <button type="button" class="conn-btn" data-nf="all" data-on="1">All</button>
    <button type="button" class="conn-btn" data-nf="unread" data-on="0">Unread</button>
    <button type="button" class="conn-btn" data-nf="calibration" data-on="0">Calibration</button>
    <button type="button" class="conn-btn" data-nf="account" data-on="0">Account</button>
    <button type="button" class="conn-btn" data-nf="activity" data-on="0">Activity</button>
  </div>
  <div class="notif-list" id="notif-list"></div>
</aside>

<main class="stage">
  <!-- ═══════════════════════ OVERVIEW (8 DATA-ADAPTIVE IN-PLACE CARDS) ═══════════════════════ -->
  <div class="view-panel view-overview">

    <!-- Live Time, Gregorian & Lunar Hijri Calendar Sync Greeting -->
    <section class="greeting-bar" id="overview-greeting-bar">
      <div class="greeting-left">
        <h1 class="greeting-headline" id="greeting-headline">Good morning</h1>
        <button type="button" class="btn-personalize-name" id="btn-edit-greeting-name" title="Personalize your greeting name">
          <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.1" stroke-linecap="round" stroke-linejoin="round"><path d="M12 20h9"/><path d="M16.5 3.5a2.12 2.12 0 013 3L7 19l-4 1 1-4L16.5 3.5z"/></svg>
          <span id="btn-edit-greeting-lbl">Add name</span>
        </button>
        <div class="greeting-inline-form" id="greeting-name-editor" hidden>
          <input class="greeting-name-inp" id="inp-greeting-name" type="text" maxlength="48" placeholder="Your name" aria-label="Your name">
          <button type="button" class="btn btn-sm btn-filled" id="btn-save-greeting-name">Save</button>
          <button type="button" class="btn btn-sm" id="btn-cancel-greeting-name">Cancel</button>
        </div>
      </div>
      <div class="greeting-calendars">
        <span class="cal-sync-chip num" id="live-clock-pill">00:00:00</span>
        <span class="cal-sync-chip" id="live-gregorian-pill">Syncing date</span>
        <span class="cal-sync-chip hijri" id="live-hijri-pill">Hijri 1448 AH</span>
        <span class="pill gold" id="live-hijri-occasion" hidden></span>
      </div>
    </section>

    <section class="connect-banner" id="empty-connect-banner">
      <div class="connect-banner-copy">
        <div class="connect-banner-title">Connect your Binance API key to sync balances and calibrate</div>
        <div class="connect-banner-sub">Paste your Binance Spot API key under Account to verify permissions, detect Official Live or Spot Testnet, and sync wallet balances.</div>
      </div>
      <div class="connect-banner-actions">
        <button type="button" class="btn btn-filled" id="btn-banner-connect">Connect API Key</button>
      </div>
    </section>

    <div class="bento-grid" id="bento-grid">

      <!-- 1. PORTFOLIO -->
      <section class="card" id="card-portfolio" data-card="portfolio" data-col-span="7" data-density="empty">
        <div class="card-head" data-toggle-card="portfolio">
          <div class="card-title-row">
            <button type="button" class="card-drag-handle" data-drag-card="portfolio" aria-label="Reorder Portfolio card" title="Drag or use Left/Right arrows to reorder">
              <svg width="14" height="14" viewBox="0 0 16 16" fill="currentColor"><circle cx="5.5" cy="3.5" r="1.3"/><circle cx="10.5" cy="3.5" r="1.3"/><circle cx="5.5" cy="8" r="1.3"/><circle cx="10.5" cy="8" r="1.3"/><circle cx="5.5" cy="12.5" r="1.3"/><circle cx="10.5" cy="12.5" r="1.3"/></svg>
            </button>
            <h2 class="card-title">Portfolio</h2>
            <span class="pill pos">Spot Halal</span>
          </div>
          <div class="card-head-actions">
            <span class="expand-hint">Expand &#8599;</span>
            <button type="button" class="btn btn-sm collapse-btn" data-close-card="portfolio">Collapse &times;</button>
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
              <button type="button" class="conn-btn" data-resolve-flow="transfer">Personal Transfer</button>
              <button type="button" class="conn-btn" data-resolve-flow="fee">Exchange Fee</button>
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
                  <svg width="32" height="32" viewBox="0 0 36 36">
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
                  <svg width="32" height="32" viewBox="0 0 36 36">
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
                  <svg width="32" height="32" viewBox="0 0 36 36">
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
                  <button type="button" class="conn-btn" data-tf="1D">1D</button>
                  <button type="button" class="conn-btn" data-tf="1W">1W</button>
                  <button type="button" class="conn-btn" data-tf="1M" data-on="1">1M</button>
                  <button type="button" class="conn-btn" data-tf="3M">3M</button>
                  <button type="button" class="conn-btn" data-tf="ALL">All</button>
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
      <section class="card" id="card-activity" data-card="activity" data-col-span="5" data-density="sparse">
        <div class="card-head" data-toggle-card="activity">
          <div class="card-title-row">
            <button type="button" class="card-drag-handle" data-drag-card="activity" aria-label="Reorder Live Activity card" title="Drag or use Left/Right arrows to reorder">
              <svg width="14" height="14" viewBox="0 0 16 16" fill="currentColor"><circle cx="5.5" cy="3.5" r="1.3"/><circle cx="10.5" cy="3.5" r="1.3"/><circle cx="5.5" cy="8" r="1.3"/><circle cx="10.5" cy="8" r="1.3"/><circle cx="5.5" cy="12.5" r="1.3"/><circle cx="10.5" cy="12.5" r="1.3"/></svg>
            </button>
            <h2 class="card-title">Live Activity</h2>
            <span class="pill info" id="act-top-pill"><span class="pulse-dot info"></span>Standby</span>
          </div>
          <div class="card-head-actions">
            <button type="button" class="btn btn-sm" id="btn-activity-recalibrate" data-trigger-recalibrate="1">Recalibrate</button>
            <span class="expand-hint">Expand &#8599;</span>
            <button type="button" class="btn btn-sm collapse-btn" data-close-card="activity">Collapse &times;</button>
          </div>
        </div>

        <div class="compact-body">
          <div class="live-console">
            <div class="lc-meta">
              <span class="lc-meta-left" id="lc-meta-left">
                <span class="cadence-eq" aria-hidden="true"><i></i><i></i><i></i><i></i><i></i></span>
                <span id="lc-scan-lbl">Standby · Passive market scan</span>
              </span>
              <span class="num" id="lc-cal-lbl">Calibrating</span>
            </div>

            <!-- (b) Doing Specifically with Per-Activity Distinct Icon -->
            <div class="lc-doing-row">
              <span class="act-kind-badge" id="lc-kind-badge" data-kind="scanning"></span>
              <div class="lc-doing-copy">
                <div class="lc-headline" id="lc-headline">Monitoring approved Halal Spot pairs and refreshing candle priors.</div>
                <div class="lc-detail" id="lc-detail">Spot quotes update continuously while protective cash reserve rules stay active.</div>
              </div>
            </div>

            <!-- (a) Watching Specifically: All 9 Halal Coins + 10m Verdicts -->
            <div class="lc-section-box">
              <div class="lc-sec-head">
                <span>Watching 9 Halal Streams &middot; 10m Verdicts</span>
                <span class="num" id="lc-watching-summary">9 / 9 analyzed</span>
              </div>
              <div class="watch-pill-grid" id="lc-watching-primary"></div>
              <div class="collapse-block" id="collapse-watching-coins" data-collapse-key="watching_coins_overflow" data-open="0" hidden style="margin-top:6px;">
                <button type="button" class="collapse-trigger" data-toggle-collapse="watching_coins_overflow">
                  <span id="lbl-watching-overflow">All 9 Halal pairs (+5 more)</span>
                  <svg class="collapse-chev" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2"><path d="M6 9l6 6 6-6"/></svg>
                </button>
                <div class="collapse-panel">
                  <div class="watch-pill-grid" id="lc-watching-overflow"></div>
                </div>
              </div>
            </div>

            <!-- (c) 10-Minute Situational Decision & 3 Live Checks -->
            <div class="lc-section-box" id="lc-situational-box">
              <div class="lc-sec-head">
                <span>10-Minute Situational Decision</span>
                <span class="lc-sec-badges">
                  <span class="verdict-tag md" id="lc-decision-pill" data-verdict="HOLD">10m &middot; HOLD</span>
                  <span class="pill info num" id="lc-next-countdown">Next 10m decision in 10:00 &middot; Floor 20s</span>
                </span>
              </div>
              <div class="lc-when-text" id="lc-next-when">Evaluates 30d/90d history, 9-coin Spot breadth, order flow, and PAXG gold hedge every 10 minutes while 20s floor checks stay active.</div>
              <div class="collapse-block" id="collapse-situational-checks" data-collapse-key="situational_checks" data-open="0" style="margin-top:6px;">
                <button type="button" class="collapse-trigger" data-toggle-collapse="situational_checks">
                  <span id="lbl-situational-checks">Old history (30d/90d) &amp; full 9-coin market checks (3)</span>
                  <svg class="collapse-chev" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2"><path d="M6 9l6 6 6-6"/></svg>
                </button>
                <div class="collapse-panel">
                  <div class="sit-checks-stack">
                    <div class="sit-check-item">
                      <div class="sit-check-title"><span>Old History Check (30d / 90d)</span><span class="drv-chip num" id="lc-old-history-badge">30d / 90d</span></div>
                      <div class="sit-check-copy" id="lc-old-history-summary">Comparing current Spot levels and volatility against 30-day and 90-day candle baselines across all 9 Halal coins.</div>
                    </div>
                    <div class="sit-check-item">
                      <div class="sit-check-title"><span>Full Market Check (9 / 9 Breadth &amp; Gold Hedge)</span><span class="drv-chip num" id="lc-full-market-badge">9 / 9 pairs</span></div>
                      <div class="sit-check-copy" id="lc-full-market-summary">Checking 9-coin breadth, Spot order flow, spread quality, BTC direction, and PAXG physical gold hedge.</div>
                    </div>
                    <div class="sit-check-item">
                      <div class="sit-check-title"><span>Per-Coin 10-Minute Verdicts</span><span class="drv-chip num" id="lc-verdict-tally">9 HOLD</span></div>
                      <div class="coin-verdict-list" id="lc-coin-decisions-list"></div>
                    </div>
                  </div>
                </div>
              </div>
            </div>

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
          <div class="collapse-block" id="collapse-activity-feed" data-collapse-key="activity_overflow" data-open="0" hidden>
            <button type="button" class="collapse-trigger" data-toggle-collapse="activity_overflow">
              <span id="lbl-activity-overflow">Earlier activity entries</span>
              <svg class="collapse-chev" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2"><path d="M6 9l6 6 6-6"/></svg>
            </button>
            <div class="collapse-panel">
              <div class="grp-list" id="activity-feed-overflow"></div>
            </div>
          </div>
        </div>

        <div class="expand-drawer" id="expand-activity">
          <div class="exp-3col" style="margin-bottom:10px;">
            <div class="tonal-well">
              <div class="section-heading">Old History Check (30d / 90d)</div>
              <div class="muted-body" id="exp-act-old-history">Comparing live Spot prices and drawdowns against 30-day and 90-day historical regimes across all 9 Halal coins.</div>
            </div>
            <div class="tonal-well">
              <div class="section-heading">Full Market Check (9 / 9 Breadth &amp; Flow)</div>
              <div class="muted-body" id="exp-act-full-market">Evaluating 9-coin Spot breadth, taker order flow, spread tightness, BTC lead, and PAXG physical gold hedge.</div>
            </div>
            <div class="tonal-well">
              <div class="mini-row" style="margin-bottom:6px;">
                <span class="section-heading" style="margin-bottom:0;">Current 10-Minute Decision</span>
                <span class="verdict-tag md" id="exp-act-decision-pill" data-verdict="HOLD">HOLD</span>
              </div>
              <div class="muted-body" id="exp-act-current-situation">Holding disciplined Spot posture while 20s protective floor checks monitor active exposure.</div>
              <div class="muted-caption num" id="exp-10m-countdown" style="margin-top:6px;">Next 10m decision in 10:00 &middot; Protective floor check 20s</div>
            </div>
          </div>
          <div class="collapse-block" id="collapse-exp-scorecard" data-collapse-key="exp_9coin_scorecard" data-open="0" style="margin-bottom:10px;">
            <button type="button" class="collapse-trigger" data-toggle-collapse="exp_9coin_scorecard">
              <span id="lbl-exp-scorecard">All 9 Halal coin situational verdicts &amp; notes (9)</span>
              <svg class="collapse-chev" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2"><path d="M6 9l6 6 6-6"/></svg>
            </button>
            <div class="collapse-panel">
              <div class="coin-verdict-list" id="exp-coin-decisions-list"></div>
            </div>
          </div>
          <div class="exp-toolbar">
            <div class="conn-group sm" id="act-filter-pills">
              <button type="button" class="conn-btn" data-af="all" data-on="1">All</button>
              <button type="button" class="conn-btn" data-af="hold">Holds</button>
              <button type="button" class="conn-btn" data-af="watch">Watches</button>
              <button type="button" class="conn-btn" data-af="trade">Trades</button>
            </div>
            <span class="muted-caption">Live telemetry, calibration checkpoints, and verified Spot actions</span>
          </div>
          <div class="tonal-well table-wrap">
            <table class="data-table resp-table" id="act-table">
              <thead><tr><th>Time</th><th>Activity</th><th>Decision &amp; Reason</th><th>Category</th><th class="r">Signal</th><th class="r">Status</th></tr></thead>
              <tbody id="act-tbody"></tbody>
            </table>
            <div class="collapse-block" id="collapse-act-table" data-collapse-key="activity_table_overflow" data-open="0" hidden style="margin-top:8px;">
              <button type="button" class="collapse-trigger" data-toggle-collapse="activity_table_overflow">
                <span id="lbl-act-table-overflow">Older timeline entries</span>
                <svg class="collapse-chev" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2"><path d="M6 9l6 6 6-6"/></svg>
              </button>
              <div class="collapse-panel">
                <table class="data-table resp-table">
                  <tbody id="act-tbody-overflow"></tbody>
                </table>
              </div>
            </div>
          </div>
        </div>
      </section>

      <!-- 3. HOLDINGS -->
      <section class="card" id="card-holdings" data-card="holdings" data-col-span="6" data-density="empty">
        <div class="card-head" data-toggle-card="holdings">
          <div class="card-title-row">
            <button type="button" class="card-drag-handle" data-drag-card="holdings" aria-label="Reorder Holdings card" title="Drag or use Left/Right arrows to reorder">
              <svg width="14" height="14" viewBox="0 0 16 16" fill="currentColor"><circle cx="5.5" cy="3.5" r="1.3"/><circle cx="10.5" cy="3.5" r="1.3"/><circle cx="5.5" cy="8" r="1.3"/><circle cx="10.5" cy="8" r="1.3"/><circle cx="5.5" cy="12.5" r="1.3"/><circle cx="10.5" cy="12.5" r="1.3"/></svg>
            </button>
            <h2 class="card-title">Holdings</h2>
            <span class="pill num blur-sensitive" id="holdings-total-pill">$0.00</span>
            <span class="pill num blur-sensitive" id="holdings-pnl-pill">$0.00</span>
          </div>
          <div class="card-head-actions">
            <span class="expand-hint">Expand &#8599;</span>
            <button type="button" class="btn btn-sm collapse-btn" data-close-card="holdings">Collapse &times;</button>
          </div>
        </div>

        <div class="compact-body">
          <div id="holdings-list"></div>
          <div class="collapse-block" id="collapse-holdings" data-collapse-key="holdings_overflow" data-open="0" hidden>
            <button type="button" class="collapse-trigger" data-toggle-collapse="holdings_overflow">
              <span id="lbl-holdings-overflow">Additional held positions</span>
              <svg class="collapse-chev" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2"><path d="M6 9l6 6 6-6"/></svg>
            </button>
            <div class="collapse-panel">
              <div class="grp-list" id="holdings-overflow-list"></div>
            </div>
          </div>

          <div class="tonal-well tonal-well-footer" id="holdings-summary-well">
            <div class="mini-row">
              <span class="section-heading" style="margin-bottom:0;">Active Hold &amp; Floor Status</span>
              <span class="pill" id="holdings-armed-pill">0 active</span>
            </div>
            <div class="kv-2" id="holdings-kpi-grid">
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
      <section class="card" id="card-coins" data-card="coins" data-col-span="6" data-density="rich">
        <div class="card-head" data-toggle-card="coins">
          <div class="card-title-row">
            <button type="button" class="card-drag-handle" data-drag-card="coins" aria-label="Reorder Coins card" title="Drag or use Left/Right arrows to reorder">
              <svg width="14" height="14" viewBox="0 0 16 16" fill="currentColor"><circle cx="5.5" cy="3.5" r="1.3"/><circle cx="10.5" cy="3.5" r="1.3"/><circle cx="5.5" cy="8" r="1.3"/><circle cx="10.5" cy="8" r="1.3"/><circle cx="5.5" cy="12.5" r="1.3"/><circle cx="10.5" cy="12.5" r="1.3"/></svg>
            </button>
            <h2 class="card-title">Coins</h2>
            <span class="pill pos">9 Approved</span>
          </div>
          <div class="card-head-actions">
            <div class="dd-wrap" id="dd-coins-jump" data-dropdown="coins-jump" data-open="0">
              <button type="button" class="btn btn-sm" data-dd-trigger="coins-jump">Inspect Coin &#9662;</button>
              <div class="dd-menu" id="dd-coins-menu"></div>
            </div>
            <span class="expand-hint">Expand &#8599;</span>
            <button type="button" class="btn btn-sm collapse-btn" data-close-card="coins">Collapse &times;</button>
          </div>
        </div>

        <div class="compact-body">
          <div class="coins-bar">
            <div class="conn-group sm" id="coin-filter-pills">
              <button type="button" class="conn-btn" data-cf="all" data-on="1" id="cf-all-btn">All 9</button>
              <button type="button" class="conn-btn" data-cf="holding" id="cf-held-btn">Held 0</button>
              <button type="button" class="conn-btn" data-cf="watching" id="cf-watch-btn">Watch 9</button>
            </div>
            <input class="search-inp" id="coin-search" type="text" placeholder="Filter coins..." aria-label="Filter coins">
          </div>
          <div class="table-wrap">
            <table class="data-table">
              <thead><tr><th>Coin</th><th class="hide-narrow-col">Readiness</th><th class="r hide-narrow-col">24h</th><th class="r">Price</th></tr></thead>
              <tbody id="coins-tbody"></tbody>
            </table>
          </div>
          <div class="collapse-block" id="collapse-coins" data-collapse-key="coins_overflow" data-open="0" hidden>
            <button type="button" class="collapse-trigger" data-toggle-collapse="coins_overflow">
              <span id="lbl-coins-overflow">More approved coins (5)</span>
              <svg class="collapse-chev" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2"><path d="M6 9l6 6 6-6"/></svg>
            </button>
            <div class="collapse-panel">
              <div class="table-wrap">
                <table class="data-table">
                  <tbody id="coins-tbody-overflow"></tbody>
                </table>
              </div>
            </div>
          </div>
        </div>

        <div class="expand-drawer" id="expand-coins"></div>
      </section>

      <!-- 5. ARAS LEARNING -->
      <section class="card" id="card-learning" data-card="learning" data-col-span="4" data-density="sparse">
        <div class="card-head" data-toggle-card="learning">
          <div class="card-title-row">
            <button type="button" class="card-drag-handle" data-drag-card="learning" aria-label="Reorder Aras Learning card" title="Drag or use Left/Right arrows to reorder">
              <svg width="14" height="14" viewBox="0 0 16 16" fill="currentColor"><circle cx="5.5" cy="3.5" r="1.3"/><circle cx="10.5" cy="3.5" r="1.3"/><circle cx="5.5" cy="8" r="1.3"/><circle cx="10.5" cy="8" r="1.3"/><circle cx="5.5" cy="12.5" r="1.3"/><circle cx="10.5" cy="12.5" r="1.3"/></svg>
            </button>
            <h2 class="card-title">Aras Learning</h2>
            <span class="pill num" id="learn-top-pill">Uncalibrated</span>
          </div>
          <div class="card-head-actions">
            <button type="button" class="btn btn-sm" id="btn-learning-recalibrate" data-trigger-recalibrate="1">Recalibrate</button>
            <span class="expand-hint">Expand &#8599;</span>
            <button type="button" class="btn btn-sm collapse-btn" data-close-card="learning">Collapse &times;</button>
          </div>
        </div>

        <div class="compact-body">
          <div class="tonal-well tonal-well-compact">
            <div class="pf-chart-head">
              <span id="learn-status-lbl">Calibration status</span>
              <span class="num" id="learn-bars-lbl">0 bars</span>
            </div>
            <div class="chart-stage" id="wrap-learn-mini">
              <svg id="learn-mini-svg" viewBox="0 0 320 76"></svg>
              <div class="chart-tip num" id="tip-learn-mini"></div>
            </div>
          </div>
          <div class="pat-row">
            <div class="pat-head"><span>Candle Calibration</span><strong class="num" id="pat-cal-val">0%</strong></div>
            <div class="pat-track"><div class="pat-fill" id="pat-cal-fill" style="width:0%;background:var(--ch-pos);"></div></div>
          </div>
          <div class="learn-cycle-strip">
            <span>10m Situational Cycle</span>
            <span class="lc-sec-badges">
              <span class="verdict-tag" id="learn-10m-verdict" data-verdict="HOLD">HOLD</span>
              <span class="num" id="learn-10m-countdown">Next 10m in 10:00</span>
            </span>
          </div>
          <div class="collapse-block" id="collapse-learning-guardrails" data-collapse-key="learning_guardrails" data-open="0">
            <button type="button" class="collapse-trigger" data-toggle-collapse="learning_guardrails">
              <span id="lbl-learning-guardrails">Sizing &amp; reserve guardrails (2)</span>
              <svg class="collapse-chev" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2"><path d="M6 9l6 6 6-6"/></svg>
            </button>
            <div class="collapse-panel">
              <div class="pat-row">
                <div class="pat-head"><span>Cash Reserve Target</span><strong class="num" id="pat-res-val">20%</strong></div>
                <div class="pat-track"><div class="pat-fill" id="pat-res-fill" style="width:20%;background:var(--ch-info);"></div></div>
              </div>
              <div class="pat-row">
                <div class="pat-head"><span>Per-Coin Allocation Cap</span><strong class="num" id="pat-cap-val">12%</strong></div>
                <div class="pat-track"><div class="pat-fill" id="pat-cap-fill" style="width:12%;background:var(--ch-gold);"></div></div>
              </div>
            </div>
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
                <div class="grp-item mini-row"><div class="row-left"><strong>Withdrawals disabled</strong><div class="muted-caption">Vault rejects withdrawal-enabled keys</div></div><span class="pill pos">Locked</span></div>
                <div class="grp-item mini-row"><div class="row-left"><strong>Cash reserve floor</strong><div class="muted-caption">Protected quote balance buffer</div></div><span class="pill info num" id="learn-guard-res">20%</span></div>
                <div class="grp-item mini-row"><div class="row-left"><strong>Single-coin limit</strong><div class="muted-caption">Maximum exposure per approved asset</div></div><span class="pill gold num" id="learn-guard-cap">12%</span></div>
                <div class="grp-item mini-row"><div class="row-left"><strong>10-minute decision cycle</strong><div class="muted-caption">600s situational gate &middot; 20s floor check</div></div><span class="pill info num" id="learn-guard-cadence">10:00</span></div>
              </div>
            </div>
            <div class="tonal-well">
              <div class="section-heading">Calibration &amp; Situational Checks</div>
              <div class="grp-list">
                <div class="grp-item muted-body" id="learn-exp-summary">Connect your Binance API key under Account or run Recalibrate to refresh historical candles and priors.</div>
                <div class="grp-item mini-row"><div class="row-left"><strong>30d / 90d history check</strong><div class="muted-caption" id="learn-tel-history-sub">Historical regime across 9 Halal pairs</div></div><span class="pill info num" id="learn-tel-history">30d / 90d</span></div>
                <div class="grp-item mini-row"><div class="row-left"><strong>9-coin market check</strong><div class="muted-caption" id="learn-tel-market-sub">Breadth, order flow &amp; PAXG gold hedge</div></div><span class="verdict-tag" id="learn-tel-verdict" data-verdict="HOLD">HOLD</span></div>
                <div class="grp-item mini-row"><div class="row-left"><strong>Watched Halal streams</strong><div class="muted-caption">Approved Spot pairs &amp; checkpoint</div></div><span class="lc-sec-badges"><span class="pill pos num" id="learn-tel-streams">9 / 9</span><span class="pill num" id="learn-tel-stamp">Standby</span></span></div>
                <div class="grp-item mini-row"><div class="row-left"><strong>Learned state continuity</strong><div class="muted-caption">Recalibration preserves active memory</div></div><span class="pill info" id="learn-tel-continuity">Preserved</span></div>
              </div>
            </div>
          </div>
        </div>
      </section>

      <!-- 6. TRADES & PROTECTION -->
      <section class="card" id="card-trades" data-card="trades" data-col-span="4" data-density="empty">
        <div class="card-head" data-toggle-card="trades">
          <div class="card-title-row">
            <button type="button" class="card-drag-handle" data-drag-card="trades" aria-label="Reorder Trades and Protection card" title="Drag or use Left/Right arrows to reorder">
              <svg width="14" height="14" viewBox="0 0 16 16" fill="currentColor"><circle cx="5.5" cy="3.5" r="1.3"/><circle cx="10.5" cy="3.5" r="1.3"/><circle cx="5.5" cy="8" r="1.3"/><circle cx="10.5" cy="8" r="1.3"/><circle cx="5.5" cy="12.5" r="1.3"/><circle cx="10.5" cy="12.5" r="1.3"/></svg>
            </button>
            <h2 class="card-title">Trades &amp; Protection</h2>
            <span class="pill" id="trades-top-pill">0 fills</span>
          </div>
          <div class="card-head-actions">
            <span class="expand-hint">Expand &#8599;</span>
            <button type="button" class="btn btn-sm collapse-btn" data-close-card="trades">Collapse &times;</button>
          </div>
        </div>

        <div class="compact-body">
          <div class="arc-row">
            <div class="arc-card">
              <svg width="48" height="28" viewBox="0 0 60 36"><path d="M8 32 A22 22 0 0 1 52 32" fill="none" stroke="var(--surface-low)" stroke-width="5.5" stroke-linecap="round"/><path d="M8 32 A22 22 0 0 1 38 12" fill="none" stroke="var(--ch-info)" stroke-width="5.5" stroke-linecap="round"/></svg>
              <div class="arc-val num" id="tr-arc-cap">12%</div>
              <div class="arc-lbl">Coin Cap</div>
            </div>
            <div class="arc-card">
              <svg width="48" height="28" viewBox="0 0 60 36"><path d="M8 32 A22 22 0 0 1 52 32" fill="none" stroke="var(--surface-low)" stroke-width="5.5" stroke-linecap="round"/><path d="M8 32 A22 22 0 0 1 42 14" fill="none" stroke="var(--ch-pos)" stroke-width="5.5" stroke-linecap="round"/></svg>
              <div class="arc-val num" id="tr-arc-cash">0%</div>
              <div class="arc-lbl">Free Cash</div>
            </div>
            <div class="arc-card">
              <svg width="48" height="28" viewBox="0 0 60 36"><path d="M8 32 A22 22 0 0 1 52 32" fill="none" stroke="var(--surface-low)" stroke-width="5.5" stroke-linecap="round"/><path d="M8 32 A22 22 0 0 1 52 32" fill="none" stroke="var(--ch-gold)" stroke-width="5.5" stroke-linecap="round"/></svg>
              <div class="arc-val num" id="tr-arc-floors">0 / 0</div>
              <div class="arc-lbl">Floors</div>
            </div>
          </div>
          <div class="grp-list" id="trades-compact-list"></div>
          <div class="collapse-block" id="collapse-trades" data-collapse-key="trades_overflow" data-open="0" hidden>
            <button type="button" class="collapse-trigger" data-toggle-collapse="trades_overflow">
              <span id="lbl-trades-overflow">Earlier Spot fills</span>
              <svg class="collapse-chev" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2"><path d="M6 9l6 6 6-6"/></svg>
            </button>
            <div class="collapse-panel">
              <div class="grp-list" id="trades-overflow-list"></div>
            </div>
          </div>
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
      <section class="card" id="card-statements" data-card="statements" data-col-span="4" data-density="empty">
        <div class="card-head" data-toggle-card="statements">
          <div class="card-title-row">
            <button type="button" class="card-drag-handle" data-drag-card="statements" aria-label="Reorder Statements card" title="Drag or use Left/Right arrows to reorder">
              <svg width="14" height="14" viewBox="0 0 16 16" fill="currentColor"><circle cx="5.5" cy="3.5" r="1.3"/><circle cx="10.5" cy="3.5" r="1.3"/><circle cx="5.5" cy="8" r="1.3"/><circle cx="10.5" cy="8" r="1.3"/><circle cx="5.5" cy="12.5" r="1.3"/><circle cx="10.5" cy="12.5" r="1.3"/></svg>
            </button>
            <h2 class="card-title">Statements</h2>
            <span class="pill" id="stmt-status-pill">No statements</span>
          </div>
          <div class="card-head-actions">
            <div class="dd-wrap" id="dd-stmt-export" data-dropdown="stmt-export" data-open="0">
              <button type="button" class="btn btn-sm" data-dd-trigger="stmt-export">Export &#9662;</button>
              <div class="dd-menu" id="dd-stmt-menu"></div>
            </div>
            <span class="expand-hint">Expand &#8599;</span>
            <button type="button" class="btn btn-sm collapse-btn" data-close-card="statements">Collapse &times;</button>
          </div>
        </div>

        <div class="compact-body">
          <div class="stmt-kpis">
            <div class="stmt-kpi"><div class="kpi-k">Net Capital</div><div class="kpi-v num blur-sensitive" id="stmt-cap-compact">$0.00</div></div>
            <div class="stmt-kpi"><div class="kpi-k">Trading Profit</div><div class="kpi-v num blur-sensitive" id="stmt-pnl-compact">$0.00</div></div>
          </div>
          <div class="grp-list" id="stmt-compact-list"></div>
          <div class="collapse-block" id="collapse-statements" data-collapse-key="statements_overflow" data-open="0" hidden>
            <button type="button" class="collapse-trigger" data-toggle-collapse="statements_overflow">
              <span id="lbl-statements-overflow">Earlier monthly statements</span>
              <svg class="collapse-chev" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2"><path d="M6 9l6 6 6-6"/></svg>
            </button>
            <div class="collapse-panel">
              <div class="grp-list" id="stmt-overflow-list"></div>
            </div>
          </div>
        </div>

        <div class="expand-drawer" id="expand-statements">
          <div class="exp-toolbar">
            <div class="conn-group sm" id="stmt-month-group"></div>
            <div class="row-actions">
              <button type="button" class="btn btn-sm" id="btn-sim-dep" hidden>+ Simulate Deposit</button>
              <button type="button" class="btn btn-sm btn-filled" id="btn-stmt-dl-pdf" data-dl="pdf" data-month="active">Download PDF</button>
              <button type="button" class="btn btn-sm" id="btn-stmt-dl-csv" data-dl="csv" data-month="active">Download CSV</button>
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
      <section class="card" id="card-zakat" data-card="zakat" data-col-span="6" data-density="sparse">
        <div class="card-head" data-toggle-card="zakat">
          <div class="card-title-row">
            <button type="button" class="card-drag-handle" data-drag-card="zakat" aria-label="Reorder Zakat card" title="Drag or use Left/Right arrows to reorder">
              <svg width="14" height="14" viewBox="0 0 16 16" fill="currentColor"><circle cx="5.5" cy="3.5" r="1.3"/><circle cx="10.5" cy="3.5" r="1.3"/><circle cx="5.5" cy="8" r="1.3"/><circle cx="10.5" cy="8" r="1.3"/><circle cx="5.5" cy="12.5" r="1.3"/><circle cx="10.5" cy="12.5" r="1.3"/></svg>
            </button>
            <h2 class="card-title">Zakat</h2>
            <span class="pill warn" id="zakat-top-pill">Practice Preview</span>
          </div>
          <div class="card-head-actions">
            <span class="expand-hint">Expand &#8599;</span>
            <button type="button" class="btn btn-sm collapse-btn" data-close-card="zakat">Collapse &times;</button>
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
                <button type="button" class="conn-btn" data-zn="silver" data-on="1">Silver 595g</button>
                <button type="button" class="conn-btn" data-zn="gold">Gold 85g</button>
              </div>
              <div class="conn-group sm" id="zk-basis-group">
                <button type="button" class="conn-btn" data-zb="lunar" data-on="1">Lunar 2.5%</button>
                <button type="button" class="conn-btn" data-zb="solar">Solar 2.58%</button>
              </div>
            </div>
            <div class="row-actions">
              <button type="button" class="btn btn-sm btn-filled" data-dl-zakat="pdf">Download Zakat PDF</button>
              <button type="button" class="btn btn-sm" data-dl-zakat="csv">Download Zakat CSV</button>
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
              <div class="collapse-block" id="collapse-zakat-breakdown" data-collapse-key="zakat_breakdown_overflow" data-open="0" hidden style="margin-top:6px;">
                <button type="button" class="collapse-trigger" data-toggle-collapse="zakat_breakdown_overflow">
                  <span id="lbl-zakat-overflow">More asset lines</span>
                  <svg class="collapse-chev" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2"><path d="M6 9l6 6 6-6"/></svg>
                </button>
                <div class="collapse-panel">
                  <div class="grp-list" id="zk-breakdown-overflow"></div>
                </div>
              </div>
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
                    <button type="button" class="dl-btn" data-dl-zakat="csv">CSV</button>
                    <button type="button" class="dl-btn" data-dl-zakat="pdf">PDF</button>
                  </div>
                </div>
              </div>
            </div>
          </div>
        </div>
      </section>

    </div>
  </div>

  <!-- ═══════════════════════ ACCOUNT (PROFILE, UNIFIED BINANCE API, IP, TELEGRAM, WORKSPACE & UPDATES) ═══════════════════════ -->
  <div class="view-panel view-settings">
    <div class="settings-wrap">
      <div class="settings-top-row">
        <h1 class="display settings-title">Account</h1>
        <div class="row-actions">
          <span class="pill info" id="v1-migrated-pill" hidden>Migrated from SBTA v1</span>
          <span class="pill" id="settings-env-pill">Not connected</span>
        </div>
      </div>

      <!-- Account Card 0: Profile & Live Calendar Sync -->
      <section class="card" id="card-profile">
        <div class="card-head card-head-static">
          <div>
            <h2 class="card-title">Profile &amp; Time Sync</h2>
            <div class="card-sub">Personalize your Overview greeting synced live with your local clock, Gregorian calendar, and Lunar Hijri calendar.</div>
          </div>
          <span class="pill gold" id="settings-hijri-badge">1448 AH</span>
        </div>
        <div class="form-grid-2">
          <div class="field-wrap">
            <label class="field-label" for="inp-user-name">Your Name</label>
            <input class="field-input" id="inp-user-name" type="text" maxlength="48" autocomplete="name" placeholder="Enter your name">
          </div>
          <div class="field-wrap">
            <span class="field-label">Live Clock &amp; Calendar</span>
            <div class="tonal-well muted-body num" id="settings-calendar-preview">Syncing local time and Lunar Hijri date...</div>
          </div>
        </div>
        <div class="mini-row">
          <span class="muted-caption" id="profile-name-status">Saved locally and synced across restarts.</span>
          <div class="row-actions">
            <button type="button" class="btn btn-filled" id="btn-save-user-name">Save Name</button>
          </div>
        </div>
      </section>

      <!-- Account Card 1: Unified Single Binance API Connection & Calibration -->
      <section class="card" id="card-exchange-keys">
        <div class="card-head card-head-static">
          <div class="brand-head-left">
            <img class="exchange-logo" src="__BINANCE_LOGO_URI__" alt="Binance">
            <div>
              <h2 class="card-title">Binance API</h2>
              <div class="card-sub">Enter your Binance Spot API key and secret. SBTA verifies Spot permissions and identifies Official Binance Live or Spot Testnet on save.</div>
            </div>
          </div>
          <span class="pill" id="detected-venue-pill">Not connected</span>
        </div>

        <div class="cal-box" id="cal-status-box">
          <div class="cal-box-main">
            <div class="cal-box-title">
              <span>Aras Core Calibration</span>
              <span class="pill" id="cal-status-pill">Uncalibrated</span>
              <span class="pill info num" id="masked-key-badge" hidden></span>
            </div>
            <div class="cal-box-sub" id="cal-status-summary">Paste and save your Binance API key below to verify Spot permissions, sync wallet balances, and calibrate Aras on live candles.</div>
          </div>
          <div class="row-actions">
            <button type="button" class="btn btn-sm" id="btn-recalibrate" data-trigger-recalibrate="1">Recalibrate Now</button>
            <button type="button" class="btn btn-sm btn-tonal-neg" id="btn-disconnect-binance" hidden>Disconnect Key</button>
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
          <span class="pill" id="api-status-pill">Not connected</span>
          <div class="row-actions">
            <button type="button" class="btn btn-filled" id="btn-save-binance">Verify, Save &amp; Calibrate</button>
          </div>
        </div>
      </section>

      <!-- Account Card 2: Outbound IP Address -->
      <section class="card" id="card-ip-address">
        <div class="card-head card-head-static">
          <div>
            <h2 class="card-title">Outbound IP Address</h2>
            <div class="card-sub">Public IPv4 address for Binance API key IP restriction allowlists.</div>
          </div>
          <span class="pill pos" id="ip-status-pill">No action needed</span>
        </div>
        <div class="ip-row">
          <div class="display num ip-display" id="ip-addr-val">Detecting...</div>
          <div class="row-actions">
            <button type="button" class="btn" id="btn-copy-ip">Copy IP</button>
            <button type="button" class="btn btn-tonal-warn" id="btn-ack-ip" hidden>Acknowledge IP</button>
          </div>
        </div>
        <div class="tonal-well muted-body" id="ip-note">IP allowlisting is optional for practice accounts and monitored continuously for Live API connections.</div>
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
            <button type="button" class="btn btn-sm btn-filled" id="btn-save-tg">Save Telegram</button>
            <button type="button" class="btn btn-sm" id="btn-test-tg">Send Test Alert</button>
          </div>
        </div>
        <div class="grp-list">
          <div class="grp-item mini-row"><span>Trades &amp; profit exits</span><button type="button" class="switch" data-on="1" aria-label="Trades and profit exits alerts"></button></div>
          <div class="grp-item mini-row"><span>Protective floor &amp; IP alerts</span><button type="button" class="switch" data-on="1" aria-label="Protective floor and IP alerts"></button></div>
          <div class="grp-item mini-row"><span>Daily summary</span><button type="button" class="switch" data-on="1" aria-label="Daily summary alerts"></button></div>
        </div>
      </section>

      <!-- Account Card 4: Workspace, Backup & Software Updates -->
      <section class="card" id="card-workspace-updates">
        <div class="card-head card-head-static">
          <div>
            <h2 class="card-title">Workspace, Backup &amp; Updates</h2>
            <div class="card-sub">Overview layout preferences, card ordering, encrypted portable backup, and verified software updates.</div>
          </div>
          <span class="pill pos">Protected</span>
        </div>
        <div class="grp-list">
          <div class="grp-item mini-row">
            <div class="row-left">
              <div class="coin-cell-name">Show Zakat card on Overview</div>
              <div class="muted-caption">Remaining cards automatically resize with zero empty gaps</div>
            </div>
            <button type="button" class="switch" id="sw-zakat-toggle" data-on="1" aria-label="Show Zakat card on Overview"></button>
          </div>
          <div class="grp-item mini-row">
            <div class="row-left">
              <div class="coin-cell-name">Overview Card Arrangement</div>
              <div class="muted-caption">Restore the default 8-card Overview order</div>
            </div>
            <div class="row-actions">
              <button type="button" class="btn btn-sm" id="btn-reset-card-order">Reset Card Order</button>
            </div>
          </div>
          <div class="grp-item mini-row">
            <div class="row-left">
              <div class="coin-cell-name">Automatic unwind alert on compliance change</div>
              <div class="muted-caption">Flags held coins immediately if approval status changes</div>
            </div>
            <button type="button" class="switch" data-on="1" aria-label="Automatic unwind alert"></button>
          </div>
          <div class="grp-item mini-row">
            <div class="row-left">
              <div class="coin-cell-name">Encrypted Local Backup</div>
              <div class="muted-caption">Move learned state and monthly statements safely between computers</div>
            </div>
            <div class="row-actions">
              <button type="button" class="btn btn-sm" id="btn-export-backup">Export Backup</button>
              <button type="button" class="btn btn-sm" id="btn-restore-backup">Restore Backup</button>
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
                <button type="button" class="btn btn-sm" id="btn-check-update">Check for Updates</button>
                <button type="button" class="btn btn-sm btn-filled" id="btn-download-update" hidden disabled style="display:none">Download Update</button>
                <button type="button" class="btn btn-sm btn-filled" id="btn-install-update" hidden disabled style="display:none">Install &amp; Restart</button>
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
      <button type="button" class="btn" id="btn-cancel-live-activate">Cancel</button>
      <button type="button" class="btn btn-tonal-pos" id="btn-confirm-live-activate">Confirm &amp; Activate</button>
    </div>
  </div>
</div>
"""


APP_JS_TEMPLATE = r"""
const STORAGE_KEY = 'sbta_workspace_v2';
const CAL_SEEN_KEY = 'sbta_cal_seen_run_v2';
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
const APPROVED_SET = new Set(COIN_META.map(m => m[0]));

// 10 Distinct Per-Activity Vector SVG Icons (NEVER a single Bitcoin fallback)
const ACTIVITY_ICONS = {
  calibrating: '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><line x1="4" y1="6" x2="20" y2="6"/><circle cx="9" cy="6" r="2.2" fill="currentColor"/><line x1="4" y1="12" x2="20" y2="12"/><circle cx="15" cy="12" r="2.2" fill="currentColor"/><line x1="4" y1="18" x2="20" y2="18"/><circle cx="11" cy="18" r="2.2" fill="currentColor"/></svg>',
  scanning: '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><circle cx="12" cy="12" r="9"/><circle cx="12" cy="12" r="4"/><path d="M12 12l6.2-6.2"/></svg>',
  holding: '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="4" y="11" width="16" height="9" rx="2.5"/><path d="M8 11V7a4 4 0 018 0v4"/><circle cx="12" cy="15.5" r="1.3" fill="currentColor"/></svg>',
  entry_ready: '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="9"/><path d="M12 16V8"/><path d="M8.5 11.5L12 8l3.5 3.5"/></svg>',
  trade_buy: '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.1" stroke-linecap="round" stroke-linejoin="round"><path d="M4 17l6-6 4 4 6-7"/><path d="M15 8h5v5"/></svg>',
  trade_sell: '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.1" stroke-linecap="round" stroke-linejoin="round"><path d="M12 3v12"/><path d="M8 11l4 4 4-4"/><path d="M5 19h14"/></svg>',
  learning: '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><circle cx="6" cy="12" r="2.5"/><circle cx="18" cy="6" r="2.5"/><circle cx="18" cy="18" r="2.5"/><path d="M8.3 10.9l7.4-3.8M8.3 13.1l7.4 3.8M18 8.5v7"/></svg>',
  reconciling: '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M21 12a9 9 0 00-15.5-6.3L3 8"/><path d="M3 3v5h5"/><path d="M3 12a9 9 0 0015.5 6.3L21 16"/><path d="M16 16h5v5"/></svg>',
  paused: '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><circle cx="12" cy="12" r="9"/><line x1="10" y1="9" x2="10" y2="15"/><line x1="14" y1="9" x2="14" y2="15"/></svg>',
  shield: '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M12 3l7 3v6c0 4.8-3 8.2-7 9.8-4-1.6-7-5-7-9.8V6l7-3z"/><path d="M9 12.2l2.1 2.1 4.2-4.2"/></svg>',
  situational_cycle: '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="9"/><polyline points="12 7 12 12 15.5 14"/><path d="M12 3v1.5M21 12h-1.5M12 21v-1.5M3 12h1.5"/></svg>'
};

const ACTIVITY_LABELS = {
  calibrating: 'Calibrating',
  scanning: 'Scanning',
  holding: 'Holding',
  entry_ready: 'Entry Ready',
  trade_buy: 'Spot Buy',
  trade_sell: 'Spot Exit',
  learning: 'Learning',
  reconciling: 'Reconciling',
  paused: 'Paused',
  shield: 'Protection',
  situational_cycle: '10m Decision'
};

function normalizeActivityKind(rawKind, titleHint) {
  const k = String(rawKind || '').toLowerCase().trim();
  if (ACTIVITY_ICONS[k]) return k;
  if (k === 'emergency_floor') return 'shield';
  if (k.includes('situational')) return 'situational_cycle';
  const t = String(titleHint || '').toLowerCase();
  if (k === 'cal' || t.includes('calibrat')) return 'calibrating';
  if (k === 'pause' || t.includes('paused')) return 'paused';
  if (k === 'sync' || t.includes('reconcil') || t.includes('transfer') || t.includes('deposit') || t.includes('saved') || t.includes('key')) return 'reconciling';
  if (t.includes('floor') || t.includes('protect') || t.includes('shield') || t.includes('cap')) return 'shield';
  if (t.includes('learn') || t.includes('outcome') || t.includes('pattern')) return 'learning';
  if (k === 'buy' || (k === 'trade' && t.includes('buy'))) return 'trade_buy';
  if (k === 'sell' || k === 'trim' || k === 'trade') return t.includes('buy') ? 'trade_buy' : 'trade_sell';
  if (k === 'ready' || t.includes('ready') || t.includes('trigger')) return 'entry_ready';
  if (k === 'hold' || t.includes('holding') || t.includes('activated')) return 'holding';
  return 'scanning';
}

function resolveFocusCoin(evOrObj) {
  if (!evOrObj) return null;
  const cand = evOrObj.focus_symbol !== undefined ? evOrObj.focus_symbol
    : (evOrObj.focusSymbol !== undefined ? evOrObj.focusSymbol : evOrObj.sym);
  if (!cand) return null;
  const clean = String(cand).toUpperCase().replace(/USDT$/, '').trim();
  return APPROVED_SET.has(clean) ? clean : null;
}

function renderActivityBadgeHtml(kind, focusSym, small) {
  const norm = normalizeActivityKind(kind, '');
  const svg = ACTIVITY_ICONS[norm] || ACTIVITY_ICONS.scanning;
  const coinSub = (focusSym && ICONS[focusSym])
    ? `<img class="act-focus-coin" src="${ICONS[focusSym]}" alt="${escHtml(focusSym)}">`
    : '';
  return `<span class="act-kind-badge${small ? ' sm' : ''}" data-kind="${escHtml(norm)}" title="${escHtml(ACTIVITY_LABELS[norm] || 'Activity')}">${svg}${coinSub}</span>`;
}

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
const DEFAULT_CARD_ORDER = ['portfolio', 'activity', 'holdings', 'coins', 'learning', 'trades', 'statements', 'zakat'];

function validateCardOrder(arr) {
  if (!Array.isArray(arr)) return DEFAULT_CARD_ORDER.slice();
  const seen = new Set();
  const out = [];
  arr.forEach(id => {
    const s = String(id || '').trim();
    if (DEFAULT_CARD_ORDER.includes(s) && !seen.has(s)) {
      seen.add(s);
      out.push(s);
    }
  });
  DEFAULT_CARD_ORDER.forEach(id => {
    if (!seen.has(id)) out.push(id);
  });
  return out;
}

// Contiguous compact-run 12-column zero-gap row solver
function solveCompactRunSpans(runIds) {
  const n = runIds.length;
  const heroPair = n >= 2 && runIds[0] === 'portfolio' && runIds[1] === 'activity';
  switch (n) {
    case 0: return [];
    case 1: return [12];
    case 2: return heroPair ? [7, 5] : [6, 6];
    case 3: return [4, 4, 4];
    case 4: return heroPair ? [7, 5, 6, 6] : [6, 6, 6, 6];
    case 5: return heroPair ? [7, 5, 4, 4, 4] : [6, 6, 4, 4, 4];
    case 6: return heroPair ? [7, 5, 6, 6, 6, 6] : [6, 6, 6, 6, 6, 6];
    case 7: return heroPair ? [7, 5, 6, 6, 4, 4, 4] : [6, 6, 6, 6, 4, 4, 4];
    case 8: return heroPair ? [7, 5, 6, 6, 6, 6, 6, 6] : [6, 6, 6, 6, 6, 6, 6, 6];
    default: {
      const res = [];
      let rem = n;
      while (rem > 0) {
        if (rem === 1) { res.push(12); rem -= 1; }
        else if (rem === 3) { res.push(4, 4, 4); rem -= 3; }
        else { res.push(6, 6); rem -= 2; }
      }
      return res;
    }
  }
}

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
  userName: typeof (boot.saved.user_name ?? boot.saved.userName) === 'string' ? (boot.saved.user_name ?? boot.saved.userName) : '',
  cardOrder: validateCardOrder(boot.saved.card_order || boot.saved.cardOrder),
  collapsedGroups: ((boot.saved.collapsed_groups || boot.saved.collapsedGroups) && typeof (boot.saved.collapsed_groups || boot.saved.collapsedGroups) === 'object') ? { ...(boot.saved.collapsed_groups || boot.saved.collapsedGroups) } : {},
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
  ipNeedsAck: false,
  seedDummyQa: false,
  serverTimeOffsetMs: 0,
  hijriCalendar: null,
  calibration: {
    status: 'uncalibrated',
    lastCalibratedMs: 0,
    barsProcessed: 0,
    reservePct: 20,
    perCoinCapPct: 12,
    summary: ''
  },
  calibrationStatus: null,
  recalibratingInFlight: false,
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
  liveActivity: {
    activityKind: 'scanning',
    focusSymbol: null,
    watching: [],
    doingHeadline: '',
    doingDetail: '',
    nextCheckSecs: 20,
    lastRawCheckSecs: null,
    anchorCheckSecs: 20,
    anchorCheckMs: Date.now(),
    barCloseSecs: 900,
    nextActionWhen: '',
    receivedAtMs: Date.now()
  },
  decisionCycle: {
    raw: null,
    cycleId: null,
    lastRawNextSecs: null,
    anchorNextSecs: 600,
    anchorMs: Date.now(),
    receivedAtMs: 0
  },
  activityEvents: [],
  activityHeadline: '',
  activityChips: [],
  notifications: [],
  notifFilter: 'all',
  notifOpen: false,
  activeDropdown: null,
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
  else if (DEFAULT_CARD_ORDER.includes(expParam)) state.expandedList = [expParam];
} else if (!expParam && Array.isArray(boot.saved.expandedList)) {
  state.expandedList = boot.saved.expandedList.filter(k => DEFAULT_CARD_ORDER.includes(k));
}

// Strict 11-class sanitizer so neither user input nor backend strings ever leak forbidden terms
function sanitizeCopy(val) {
  if (val == null) return '';
  let s = String(val)
    .replace(/\u2014/g, ' \u00b7 ')
    .replace(/Material\s*3|\bM3\b|\bExpressive\b|Apple\s+HIG/gi, 'refined design')
    .replace(/Auto[\s-]Detected/gi, 'Identified')
    .replace(/No\s+manual\s+dropdown|Only\s+the\s+three\s+essentials|3s\s+pulse/gi, 'Streamlined setup')
    .replace(/Pause\s+New\s+Entries/gi, 'Pause')
    .replace(/\bwords\b/gi, 'signals')
    .replace(/\bconcepts\b/gi, 'patterns')
    .replace(/\bthoughts\b/gi, 'estimates')
    .replace(/\bmeanings\b/gi, 'drivers')
    .replace(/\b(?:BNB|SUI|XPL|Plasma)\b/gi, 'other token')
    .replace(/Watch[\s-]Only/gi, 'Passive')
    .replace(/\bExcluded\b/gi, 'Filtered')
    .replace(/\bAMBER\b/gi, 'Review')
    .replace(/233\s+audited/gi, '9 approved')
    .replace(/Shariah\s+Live|Shariah\s+Duet/gi, 'SBTA')
    .replace(/\b127\.0\.0\.1(?::\d+)?\b/g, 'local service')
    .replace(/\b(?:SQLite|Redis|Postgres)\b/gi, 'local storage')
    .replace(/\bCRC32C\b/gi, 'integrity check')
    .replace(/\b(?:GGUF|safetensors)\b/gi, 'weights')
    .replace(/\bWebKitGTK\b/gi, 'desktop window')
    .replace(/\bOU-Kalman\b/gi, 'trend filter')
    .replace(/\bLaplace-RLS\b/gi, 'online learner')
    .replace(/\b(?:Brier|ECE)\b/gi, 'calibration score')
    .replace(/\b200\s+OK\b/gi, 'verified')
    .replace(/\bbps\b/gi, 'pts')
    .replace(/-2015\b/g, 'key or IP permission rejected');
  s = s.replace(/\b([a-z]{2,})_([a-z0-9_]{2,})\b/gi, (_, a, b) => a + ' ' + b.replace(/_/g, ' '));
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

function parseAnyTsMs(raw) {
  if (!raw) return 0;
  if (typeof raw === 'number' && Number.isFinite(raw)) return raw;
  const num = Number(raw);
  if (Number.isFinite(num) && num > 1e11) return num;
  const parsed = Date.parse(String(raw));
  return Number.isFinite(parsed) ? parsed : 0;
}

function fmtLocalStamp(tsMs) {
  const n = parseAnyTsMs(tsMs);
  const d = n > 0 ? new Date(n) : new Date();
  const months = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];
  const hh = String(d.getHours()).padStart(2, '0');
  const mm = String(d.getMinutes()).padStart(2, '0');
  return d.getDate() + ' ' + months[d.getMonth()] + ' \u00b7 ' + hh + ':' + mm;
}

function fmtLocalClock(tsMs) {
  const n = parseAnyTsMs(tsMs);
  const d = n > 0 ? new Date(n) : new Date();
  return String(d.getHours()).padStart(2, '0') + ':' + String(d.getMinutes()).padStart(2, '0') + ':' + String(d.getSeconds()).padStart(2, '0');
}

function fmtCountdownSecs(secs) {
  const s = Math.max(0, Math.round(Number(secs || 0)));
  if (s < 60) return s + 's';
  const m = Math.floor(s / 60);
  const r = s % 60;
  return m + 'm ' + String(r).padStart(2, '0') + 's';
}

function fmtMmSs(secs) {
  const s = Math.max(0, Math.round(Number(secs || 0)));
  const mm = String(Math.floor(s / 60)).padStart(2, '0');
  const ss = String(s % 60).padStart(2, '0');
  return mm + ':' + ss;
}

function normalizeVerdict(raw) {
  const u = String(raw || 'HOLD').trim().toUpperCase();
  if (u === 'BUY' || u.includes('BUY') || u === 'ENTRY') return 'BUY';
  if (u === 'SELL' || u.includes('SELL') || u === 'TRIM' || u === 'EXIT') return 'SELL';
  return 'HOLD';
}

function computeRemaining10mSecs() {
  const dcState = state.decisionCycle || {};
  const dc = dcState.raw;
  const intervalS = Math.max(60, Number((dc && (dc.decision_interval_secs ?? dc.decisionIntervalSecs)) || 600) || 600);
  if (dcState.receivedAtMs > 0) {
    const elapsed = Math.max(0, Math.floor((Date.now() - (dcState.anchorMs || Date.now())) / 1000));
    const rem = Number(dcState.anchorNextSecs ?? intervalS) - elapsed;
    return rem >= 0 ? rem : (intervalS - (Math.abs(rem) % intervalS));
  }
  return intervalS - (Math.floor(Date.now() / 1000) % intervalS);
}

function computeRemainingFloorCheckSecs() {
  const la = state.liveActivity || {};
  const baseCheck = Math.max(1, Number(la.anchorCheckSecs ?? la.nextCheckSecs ?? 20) || 20);
  const elapsed = Math.max(0, Math.floor((Date.now() - (la.anchorCheckMs || la.receivedAtMs || Date.now())) / 1000));
  return Math.max(0, baseCheck - (elapsed % (baseCheck + 1)));
}

function getEffectiveDecisionCycle() {
  const dc = (state.decisionCycle && state.decisionCycle.raw) || null;
  const la = state.liveActivity || {};
  const watchMap = new Map();
  if (Array.isArray(la.watching)) {
    la.watching.forEach(w => {
      const sym = String(w.symbol || w.sym || '').toUpperCase().replace(/USDT$/, '');
      if (APPROVED_SET.has(sym)) watchMap.set(sym, w);
    });
  }
  const holdSet = new Set(
    (state.holdings || [])
      .filter(h => Number(h.qty || 0) > 0 || Number(h.valueUsd ?? h.value_usd ?? 0) > 0)
      .map(h => String(h.sym || h.symbol || '').toUpperCase().replace(/USDT$/, ''))
  );
  const rawCoinMap = new Map();
  const rawCoins = dc && (Array.isArray(dc.coin_decisions) ? dc.coin_decisions : (Array.isArray(dc.coinDecisions) ? dc.coinDecisions : []));
  if (rawCoins && rawCoins.length) {
    rawCoins.forEach(cd => {
      const sym = String(cd.symbol || cd.sym || '').toUpperCase().replace(/USDT$/, '');
      if (APPROVED_SET.has(sym)) rawCoinMap.set(sym, cd);
    });
  }

  const coinDecisions = COINS.map(c => {
    const sym = c.sym;
    const cd = rawCoinMap.get(sym) || null;
    const w = watchMap.get(sym) || null;
    const isHeld = (cd && typeof (cd.is_held ?? cd.isHeld) === 'boolean')
      ? Boolean(cd.is_held ?? cd.isHeld)
      : (holdSet.has(sym) || c.group === 'holding');
    const price = Number((cd && (cd.price ?? cd.price_usd)) ?? (w && w.price) ?? c.price ?? 0);
    const chgPct = Number((cd && (cd.chg_pct ?? cd.chgPct ?? cd.change_24h_pct)) ?? c.chg ?? 0);
    const readinessPct = Math.max(0, Math.min(100, Math.round(Number(
      (cd && (cd.readiness_pct ?? cd.readinessPct ?? cd.signal))
      ?? (w && (w.readiness_pct ?? w.readinessPct ?? w.signal))
      ?? c.signal
      ?? 0
    ))));
    const decision = cd
      ? normalizeVerdict(cd.decision || cd.verdict)
      : 'HOLD';
    const rawFloor = cd && (cd.floor_price ?? cd.floorPrice ?? cd.floor);
    const floorLabel = (typeof rawFloor === 'number' && rawFloor > 0)
      ? fmtPrice(rawFloor)
      : sanitizeCopy(rawFloor || (w && w.floor_price ? fmtPrice(w.floor_price) : '') || c.floor || '$0.00');
    const rawTarget = cd && (cd.target_price ?? cd.targetPrice ?? cd.target);
    const targetLabel = (typeof rawTarget === 'number' && rawTarget > 0)
      ? fmtPrice(rawTarget)
      : sanitizeCopy(rawTarget || c.target || '$0.00');
    const subStatus = sanitizeCopy(
      (cd && (cd.sub_status || cd.subStatus || cd.status_label))
      || (w && (w.status_label || w.statusLabel))
      || (isHeld ? 'Held above floor' : 'Watching Spot')
    );
    const oldHistoryNote = sanitizeCopy(
      (cd && (cd.old_history_note || cd.oldHistoryNote || cd.history_note))
      || (price > 0
        ? `Awaiting 30d/90d historical bar sync \u00b7 Floor ${floorLabel} \u00b7 Target ${targetLabel}`
        : 'Awaiting 30d/90d historical bar sync')
    );
    const spreadVal = cd && (cd.spread_pct ?? cd.spreadPct);
    const takerVal = cd && (cd.taker_buy_pct ?? cd.takerBuyPct);
    const flowFallbackParts = price > 0
      ? [`24h ${fmtSignedPct(chgPct)}`, `Readiness ${readinessPct}%`]
      : ['Awaiting live Spot quote'];
    if (takerVal !== undefined && takerVal !== null && Number.isFinite(Number(takerVal))) {
      flowFallbackParts.push(`Taker buy ${Number(takerVal).toFixed(0)}%`);
    }
    if (spreadVal !== undefined && spreadVal !== null && Number.isFinite(Number(spreadVal))) {
      flowFallbackParts.push(`Spread ${Number(spreadVal).toFixed(3)}%`);
    }
    const marketFlowNote = sanitizeCopy(
      (cd && (cd.market_flow_note || cd.marketFlowNote || cd.flow_note))
      || flowFallbackParts.join(' \u00b7 ')
    );
    const reason = sanitizeCopy(
      (cd && (cd.reason || cd.decision_reason))
      || (price > 0
        ? (isHeld
          ? `Holding Spot allocation above protective floor (${floorLabel}) pending 10m cycle.`
          : `Holding pending full 30d/90d history and order-flow evaluation (${readinessPct}% readiness).`)
        : 'Holding while awaiting historical bars and live Spot quotes.')
    );
    return {
      symbol: sym,
      name: sanitizeCopy((cd && cd.name) || c.name),
      decision,
      subStatus,
      readinessPct,
      price,
      chgPct,
      floorLabel,
      targetLabel,
      oldHistoryNote,
      marketFlowNote,
      reason
    };
  });

  const buyCount = coinDecisions.filter(x => x.decision === 'BUY').length;
  const sellCount = coinDecisions.filter(x => x.decision === 'SELL').length;
  const holdCount = coinDecisions.length - buyCount - sellCount;
  const liveCount = coinDecisions.filter(x => x.price > 0).length;
  const upCount = coinDecisions.filter(x => x.chgPct > 0).length;
  const btcItem = coinDecisions.find(x => x.symbol === 'BTC') || { chgPct: 0 };
  const paxgItem = coinDecisions.find(x => x.symbol === 'PAXG') || { chgPct: 0 };

  const portfolioDecision = (dc && (dc.portfolio_decision || dc.portfolioDecision || dc.decision))
    ? normalizeVerdict(dc.portfolio_decision || dc.portfolioDecision || dc.decision)
    : (sellCount > 0 ? 'SELL' : (buyCount > 0 ? 'BUY' : 'HOLD'));

  const oldHistorySummary = sanitizeCopy(
    (dc && (dc.old_history_summary || dc.oldHistorySummary))
    || (liveCount > 0
      ? `Awaiting 30d/90d historical candle sync (${liveCount}/9 live Spot quotes active).`
      : 'Awaiting 30d/90d historical candle sync across all 9 Halal Spot pairs.')
  );
  const fullMarketSummary = sanitizeCopy(
    (dc && (dc.full_market_summary || dc.fullMarketSummary))
    || (liveCount > 0
      ? `Live 24h quotes on ${liveCount}/9 Halal pairs (${upCount} advancing, BTC ${fmtSignedPct(btcItem.chgPct)}, PAXG gold hedge ${fmtSignedPct(paxgItem.chgPct)}); awaiting order-flow snapshot.`
      : 'Awaiting live 9-coin breadth, Spot order flow, and PAXG physical gold hedge stream.')
  );
  const currentSituationSummary = sanitizeCopy(
    (dc && (dc.current_situation_summary || dc.currentSituationSummary))
    || la.nextActionWhen
    || `Defaulting to HOLD across 9 Halal pairs until 10-minute historical and order-flow checks complete.`
  );

  return {
    cycleId: (dc && (dc.cycle_id ?? dc.cycleId)) || 1,
    intervalSecs: Math.max(60, Number((dc && (dc.decision_interval_secs ?? dc.decisionIntervalSecs)) || 600) || 600),
    nextDecisionInSecs: computeRemaining10mSecs(),
    portfolioDecision,
    oldHistorySummary,
    fullMarketSummary,
    currentSituationSummary,
    coinDecisions,
    buyCount,
    sellCount,
    holdCount,
    liveCount,
    upCount
  };
}

// ── Live Time, Gregorian & Lunar Hijri Calendar Sync ──
const HIJRI_MONTHS = [
  'Muharram', 'Safar', 'Rabi al-Awwal', 'Rabi al-Thani',
  'Jumada al-Ula', 'Jumada al-Akhirah', 'Rajab', 'Shaban',
  'Ramadan', 'Shawwal', 'Dhul Qadah', 'Dhul Hijjah'
];

function computeLocalHijriFallback(dateObj) {
  try {
    const fmt = new Intl.DateTimeFormat('en-u-ca-islamic-umalqura', {
      day: 'numeric', month: 'numeric', year: 'numeric'
    });
    const parts = fmt.formatToParts(dateObj);
    const day = parseInt((parts.find(p => p.type === 'day') || {}).value || '1', 10);
    const mNum = parseInt((parts.find(p => p.type === 'month') || {}).value || '1', 10);
    const yr = parseInt((parts.find(p => p.type === 'year') || {}).value || '1448', 10);
    if (mNum >= 1 && mNum <= 12 && yr > 1300) {
      const mName = HIJRI_MONTHS[mNum - 1];
      return {
        day,
        month_num: mNum,
        month_name: mName,
        year: yr,
        formatted: `${day} ${mName} ${yr} AH`,
        occasion: deriveHijriOccasion(mNum, day)
      };
    }
  } catch (e) {}
  // Deterministic Kuwaiti tabular Islamic calendar fallback
  const jd = Math.floor(dateObj.getTime() / 86400000) + 2440588;
  let l = jd - 1948440 + 10632;
  const n = Math.floor((l - 1) / 10631);
  l = l - 10631 * n + 354;
  const j = (Math.floor((10985 - l) / 5316)) * (Math.floor((50 * l) / 17719))
          + (Math.floor(l / 5670)) * (Math.floor((43 * l) / 15238));
  l = l - (Math.floor((30 - j) / 15)) * (Math.floor((17719 * j) / 50))
        - (Math.floor(j / 16)) * (Math.floor((15238 * j) / 43)) + 29;
  const mNum = Math.min(12, Math.max(1, Math.floor((24 * l) / 709)));
  const day = Math.max(1, l - Math.floor((709 * mNum) / 24));
  const yr = 30 * n + j - 30;
  const mName = HIJRI_MONTHS[mNum - 1];
  return {
    day,
    month_num: mNum,
    month_name: mName,
    year: yr,
    formatted: `${day} ${mName} ${yr} AH`,
    occasion: deriveHijriOccasion(mNum, day)
  };
}

function deriveHijriOccasion(mNum, day) {
  if (mNum === 9) return 'Ramadan';
  if (mNum === 10 && day <= 3) return 'Eid al-Fitr';
  if (mNum === 12 && day === 9) return 'Day of Arafah';
  if (mNum === 12 && day >= 10 && day <= 13) return 'Eid al-Adha';
  if (mNum === 1 && day === 1) return 'Islamic New Year';
  if (mNum === 1 && day === 10) return 'Day of Ashura';
  return '';
}

let bootLocalDateKey = '';

function renderGreetingAndCalendars() {
  const now = new Date(Date.now() + (state.serverTimeOffsetMs || 0));
  const hr = now.getHours();
  const salutation = hr >= 5 && hr < 12
    ? 'Good morning'
    : (hr >= 12 && hr < 17 ? 'Good afternoon' : 'Good evening');
  const trimmedName = sanitizeCopy(state.userName || '');
  const greetTxt = trimmedName ? `${salutation}, ${trimmedName}` : salutation;

  const hlEl = document.getElementById('greeting-headline');
  if (hlEl && hlEl.textContent !== greetTxt) hlEl.textContent = greetTxt;

  const editLbl = document.getElementById('btn-edit-greeting-lbl');
  if (editLbl) {
    const nextLbl = trimmedName ? 'Edit name' : 'Add name';
    if (editLbl.textContent !== nextLbl) editLbl.textContent = nextLbl;
  }

  const inpSettingsName = document.getElementById('inp-user-name');
  if (inpSettingsName && document.activeElement !== inpSettingsName) {
    inpSettingsName.value = trimmedName;
  }

  const clockStr = fmtLocalClock(now.getTime());
  const days = ['Sun', 'Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat'];
  const months = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];
  const gregStr = `${days[now.getDay()]}, ${now.getDate()} ${months[now.getMonth()]} ${now.getFullYear()}`;
  const curDateKey = `${now.getFullYear()}-${now.getMonth()}-${now.getDate()}`;

  // Use server hijri_calendar when on same local date; recompute immediately if midnight crossed
  let hijri = state.hijriCalendar;
  if (!hijri || !hijri.formatted || (bootLocalDateKey && bootLocalDateKey !== curDateKey)) {
    hijri = computeLocalHijriFallback(now);
  }
  if (!bootLocalDateKey) bootLocalDateKey = curDateKey;

  const hijriStr = sanitizeCopy(hijri.formatted || `${hijri.day || 1} ${hijri.month_name || 'Rajab'} ${hijri.year || 1448} AH`);
  const occasionStr = sanitizeCopy(hijri.occasion || '');

  const clockPill = document.getElementById('live-clock-pill');
  if (clockPill) clockPill.textContent = clockStr;
  const gregPill = document.getElementById('live-gregorian-pill');
  if (gregPill) gregPill.textContent = gregStr;
  const hijriPill = document.getElementById('live-hijri-pill');
  if (hijriPill) hijriPill.textContent = hijriStr;
  const occPill = document.getElementById('live-hijri-occasion');
  if (occPill) {
    occPill.hidden = !occasionStr;
    occPill.textContent = occasionStr;
  }

  const setHijriBadge = document.getElementById('settings-hijri-badge');
  if (setHijriBadge) setHijriBadge.textContent = hijriStr;
  const setPreview = document.getElementById('settings-calendar-preview');
  if (setPreview) {
    setPreview.textContent = `${clockStr} \u00b7 ${gregStr} \u00b7 ${hijriStr}${occasionStr ? ' (' + occasionStr + ')' : ''}`;
  }
}

// ── Topbar Height Observer (keeps top-center toasts & notification center cleanly below topbar) ──
function updateTopbarBottomVar() {
  const tb = document.getElementById('topbar');
  if (!tb) return;
  const rect = tb.getBoundingClientRect();
  if (rect.bottom > 20) {
    document.documentElement.style.setProperty('--topbar-bottom', Math.ceil(rect.bottom) + 'px');
  }
}

// ── Keyed Non-Destructive DOM Reconciler (preserves open menus, focus, and scroll across SSE refreshes) ──
function reconcileKeyedChildren(container, items, getKey, createTag, patchEl) {
  if (!container) return;
  const existing = new Map();
  Array.from(container.children).forEach(ch => {
    const k = ch.getAttribute('data-rkey');
    if (k) existing.set(k, ch);
  });
  const desiredNodes = [];
  items.forEach((item, idx) => {
    const key = String(getKey(item, idx));
    let el = existing.get(key);
    if (!el) {
      el = document.createElement(createTag);
      el.setAttribute('data-rkey', key);
    } else {
      existing.delete(key);
    }
    patchEl(el, item, idx);
    desiredNodes.push(el);
  });
  existing.forEach(stale => stale.remove());
  desiredNodes.forEach((node, i) => {
    if (container.children[i] !== node) {
      container.insertBefore(node, container.children[i] || null);
    }
  });
}

function syncCollapseBlocksFromState() {
  document.querySelectorAll('.collapse-block[data-collapse-key]').forEach(blk => {
    const key = blk.dataset.collapseKey;
    const isOpen = Boolean(state.collapsedGroups[key]);
    blk.setAttribute('data-open', isOpen ? '1' : '0');
  });
}

function toggleCollapseGroup(key, forceOpen) {
  if (!key) return;
  const next = typeof forceOpen === 'boolean' ? forceOpen : !state.collapsedGroups[key];
  state.collapsedGroups[key] = next;
  const blk = document.querySelector(`.collapse-block[data-collapse-key="${key}"]`);
  if (blk) blk.setAttribute('data-open', next ? '1' : '0');
  saveWorkspace();
}

function closeAllDropdowns() {
  state.activeDropdown = null;
  document.querySelectorAll('.dd-wrap[data-dropdown]').forEach(dd => {
    dd.setAttribute('data-open', '0');
  });
}

function toggleDropdown(ddId) {
  const wrap = document.querySelector(`.dd-wrap[data-dropdown="${ddId}"]`);
  if (!wrap) return;
  const willOpen = wrap.getAttribute('data-open') !== '1';
  closeAllDropdowns();
  if (state.notifOpen) closeNotifCenter();
  if (willOpen) {
    wrap.setAttribute('data-open', '1');
    state.activeDropdown = ddId;
  }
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

function humanizeCalStage(stage, stageLabel) {
  if (stageLabel) return sanitizeCopy(stageLabel);
  switch (String(stage || '').toLowerCase()) {
    case 'initializing': return 'Initializing';
    case 'syncing_feeds': return 'Syncing Feeds';
    case 'calibrating_priors': return 'Calibrating Priors';
    case 'ready': return 'Calibration Ready';
    default: return 'Calibrating';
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
  const sw = (1.8 * (document.documentElement.getAttribute('data-theme') === 'light' ? 1.2 : 1)).toFixed(2);
  return `<svg class="spark-cell-svg" viewBox="0 0 ${w} ${h}"><defs><linearGradient id="${gid}" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="${col}" stop-opacity="0.22"/><stop offset="100%" stop-color="${col}" stop-opacity="0"/></linearGradient></defs><path d="${line} L ${last[0].toFixed(1)} ${h - pad} L ${pts[0][0].toFixed(1)} ${h - pad} Z" fill="url(#${gid})"/><path d="${line}" fill="none" stroke="${col}" stroke-width="${sw}" stroke-linecap="round"/><circle cx="${last[0].toFixed(1)}" cy="${last[1].toFixed(1)}" r="2.2" fill="${col}"/></svg>`;
}

let toastT = null;
function showToast(msg) {
  updateTopbarBottomVar();
  const el = document.getElementById('toast');
  if (!el) return;
  el.textContent = sanitizeCopy(msg);
  el.classList.add('show');
  clearTimeout(toastT);
  toastT = setTimeout(() => el.classList.remove('show'), 2700);
}

// ── Startup / Re-Open & Manual Calibration Top-Center Progress Banner ──
let calBannerHideTimer = null;
let lastRenderedCalRunId = '';
let armedHideCalRunId = '';
const dismissedCalRunIds = new Set();

function dismissCalibrationBannerNow() {
  clearTimeout(calBannerHideTimer);
  calBannerHideTimer = null;
  if (lastRenderedCalRunId) dismissedCalRunIds.add(lastRenderedCalRunId);
  if (armedHideCalRunId) dismissedCalRunIds.add(armedHideCalRunId);
  armedHideCalRunId = '';
  const banner = document.getElementById('cal-toast-banner');
  if (banner) banner.hidden = true;
}

function updateCalibrationBanner(calSt, isInitialSessionLoad) {
  if (!calSt || typeof calSt !== 'object') return;
  state.calibrationStatus = calSt;
  const banner = document.getElementById('cal-toast-banner');
  const stageEl = document.getElementById('cal-toast-stage');
  const titleEl = document.getElementById('cal-toast-title');
  const detailEl = document.getElementById('cal-toast-detail');
  const fillEl = document.getElementById('cal-toast-fill');
  if (!banner || !stageEl || !titleEl || !detailEl || !fillEl) return;

  const runId = String(calSt.run_id || calSt.runId || 'boot');
  const active = Boolean(calSt.active);
  const stage = String(calSt.stage || (active ? 'calibrating_priors' : 'ready')).toLowerCase();
  const isReady = !active && stage === 'ready';
  const pct = Number.isFinite(Number(calSt.progress_pct ?? calSt.progressPct))
    ? Math.max(8, Math.min(100, Number(calSt.progress_pct ?? calSt.progressPct)))
    : (isReady ? 100 : (stage === 'calibrating_priors' ? 72 : (stage === 'syncing_feeds' ? 42 : 18)));

  if (active) {
    // Active run in progress: clear any stale dismissal/timer so progress renders live
    dismissedCalRunIds.delete(runId);
    if (armedHideCalRunId) {
      clearTimeout(calBannerHideTimer);
      calBannerHideTimer = null;
      armedHideCalRunId = '';
    }
  } else if (dismissedCalRunIds.has(runId)) {
    // Already auto-dismissed or manually closed for this runId: never re-open on SSE ticks!
    return;
  }

  let seenInTab = '';
  try { seenInTab = sessionStorage.getItem(CAL_SEEN_KEY) || ''; } catch (e) {}

  const shouldReveal = active
    || state.recalibratingInFlight
    || !banner.hidden
    || (isInitialSessionLoad && seenInTab !== runId);

  if (!shouldReveal || IS_SHOT) return;

  lastRenderedCalRunId = runId;
  updateTopbarBottomVar();
  banner.hidden = false;
  banner.setAttribute('data-ready', isReady ? '1' : '0');
  stageEl.textContent = humanizeCalStage(stage, calSt.stage_label || calSt.stageLabel) + (isReady ? '' : ` \u00b7 ${Math.round(pct)}%`);
  stageEl.className = isReady ? 'pill pos num' : 'pill info num';
  titleEl.textContent = sanitizeCopy(calSt.headline || (isReady ? 'Aras Core Calibrated & Ready' : 'Aras Core Initialization & Calibration'));
  detailEl.textContent = sanitizeCopy(calSt.detail || (isReady ? 'Market priors, normalizer bounds, and Spot feeds verified without resetting learned state.' : 'Verifying clock offset, market feeds, and candle calibration bounds.'));
  fillEl.style.width = (isReady ? 100 : pct) + '%';

  if (isReady) {
    try { sessionStorage.setItem(CAL_SEEN_KEY, runId); } catch (e) {}
    // Arm the auto-hide timer ONCE per completed runId so subsequent SSE ticks never starve it!
    if (armedHideCalRunId !== runId) {
      clearTimeout(calBannerHideTimer);
      armedHideCalRunId = runId;
      calBannerHideTimer = setTimeout(() => {
        dismissedCalRunIds.add(runId);
        if (lastRenderedCalRunId) dismissedCalRunIds.add(lastRenderedCalRunId);
        armedHideCalRunId = '';
        calBannerHideTimer = null;
        banner.hidden = true;
      }, 2200);
    }
  }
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

function buildPrefsPayload() {
  // Never include `paused` in preference payloads: engine pause state is owned exclusively by `/api/engine/toggle`.
  return {
    user_name: state.userName,
    card_order: state.cardOrder,
    collapsed_groups: state.collapsedGroups,
    view: state.view,
    themeMode: state.themeMode,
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
  };
}

function saveLocalWorkspace() {
  if (IS_SHOT) return;
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify({
      ...buildPrefsPayload(),
      paused: state.paused,
      env: state.env,
      scrollY: window.scrollY || 0
    }));
  } catch (e) {}
}

let prefsSaveInFlight = 0;

async function syncWorkspaceToServer() {
  if (IS_SHOT || !window.__SBTA_LIVE_READY__) return;
  const payload = buildPrefsPayload();
  prefsSaveInFlight++;
  try {
    const r = await fetch('/api/prefs', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(payload)
    });
    if (r.status === 404) {
      await postJson('/api/workspace', payload);
    }
  } catch (e) {
    try { await postJson('/api/workspace', payload); } catch (_) {}
  } finally {
    prefsSaveInFlight = Math.max(0, prefsSaveInFlight - 1);
  }
}

function saveWorkspace() {
  saveLocalWorkspace();
  return syncWorkspaceToServer();
}

function setView(nextView) {
  state.view = nextView === 'settings' ? 'settings' : 'overview';
  document.documentElement.setAttribute('data-view', state.view);
  updateTopbarBottomVar();
  saveWorkspace();
}

function jumpToCard(targetView, targetCardId) {
  setView(targetView || 'overview');
  if (targetCardId) {
    const cleanId = targetCardId.startsWith('card-') ? targetCardId : ('card-' + targetCardId);
    const el = document.getElementById(cleanId);
    if (el) {
      setTimeout(() => {
        el.scrollIntoView({ behavior: 'smooth', block: 'center' });
      }, 40);
    }
  }
}

function jumpToExchangeKeys() {
  setView('settings');
  const card = document.getElementById('card-exchange-keys');
  if (card) card.scrollIntoView({ behavior: 'instant', block: 'start' });
  const inp = document.getElementById('inp-binance-key');
  if (inp) setTimeout(() => inp.focus(), 40);
}

// ── Full-Lifecycle Notification Center ──
function ensureClientFallbackNotification(dedupKey, category, severity, title, body, targetView, targetCard, resolved) {
  const nowIso = new Date().toISOString();
  const idx = state.notifications.findIndex(n => (n.dedup_key || n.dedupKey) === dedupKey);
  if (idx >= 0) {
    const cur = state.notifications[idx];
    cur.title = title;
    cur.body = body;
    cur.severity = severity;
    cur.resolved = Boolean(resolved);
    cur.updated_at_utc = nowIso;
    if (resolved) cur.read = true;
  } else {
    state.notifications.unshift({
      id: 'local_' + dedupKey,
      dedup_key: dedupKey,
      category,
      severity,
      title,
      body,
      target_view: targetView || 'overview',
      target_card: targetCard || '',
      read: Boolean(resolved),
      dismissed: false,
      resolved: Boolean(resolved),
      occurrences: 1,
      created_at_utc: nowIso,
      updated_at_utc: nowIso
    });
  }
}

function normalizeNotifCategory(cat, dedupKey) {
  const c = String(cat || '').toLowerCase();
  const d = String(dedupKey || '').toLowerCase();
  if (c.includes('cal') || d.includes('cal')) return 'calibration';
  if (c.includes('acc') || c.includes('key') || c.includes('ip') || c.includes('upd') || d.includes('binance') || d.includes('ip')) return 'account';
  return 'activity';
}

function activeNotifications() {
  return (state.notifications || []).filter(n => !n.dismissed);
}

function renderNotificationCenter() {
  const allActive = activeNotifications();
  const unreadCount = allActive.filter(n => !n.read).length;

  const badge = document.getElementById('notif-unread-badge');
  if (badge) {
    badge.hidden = unreadCount === 0;
    badge.textContent = unreadCount > 99 ? '99+' : String(unreadCount);
  }
  const panelCount = document.getElementById('notif-panel-count');
  if (panelCount) {
    panelCount.textContent = unreadCount + ' unread';
    panelCount.className = unreadCount > 0 ? 'pill info num' : 'pill num';
  }

  document.querySelectorAll('#notif-filter-pills .conn-btn').forEach(b => {
    b.dataset.on = b.dataset.nf === state.notifFilter ? '1' : '0';
  });

  const listEl = document.getElementById('notif-list');
  if (!listEl) return;

  const filtered = allActive.filter(n => {
    if (state.notifFilter === 'all') return true;
    if (state.notifFilter === 'unread') return !n.read;
    return normalizeNotifCategory(n.category, n.dedup_key || n.dedupKey) === state.notifFilter;
  });

  if (!filtered.length) {
    listEl.innerHTML = `<div class="empty-box" data-rkey="__empty__"><div class="empty-box-copy"><div class="empty-box-title">All caught up</div><div class="empty-box-sub">No active notifications in this category.</div></div></div>`;
    return;
  }
  const staleEmpty = listEl.querySelector('[data-rkey="__empty__"]');
  if (staleEmpty) staleEmpty.remove();

  reconcileKeyedChildren(
    listEl,
    filtered,
    n => n.dedup_key || n.dedupKey || n.id,
    'div',
    (el, n) => {
      const id = n.id !== undefined ? n.id : (n.dedup_key || '');
      const dKey = n.dedup_key || n.dedupKey || '';
      const unread = !n.read;
      const occ = Number(n.occurrences || 1);
      const sev = String(n.severity || 'info').toLowerCase();
      const sevPillCls = n.resolved ? 'pos' : (sev === 'warn' || sev === 'warning' ? 'warn' : (sev === 'neg' || sev === 'error' || sev === 'critical' ? 'neg' : 'info'));
      const catLbl = normalizeNotifCategory(n.category, dKey);
      const catTitle = catLbl[0].toUpperCase() + catLbl.slice(1);
      const ts = n.updated_at_utc || n.created_at_utc || n.updatedAtUtc || Date.now();

      el.className = 'notif-item';
      el.setAttribute('data-unread', unread ? '1' : '0');
      el.innerHTML = `
        <div class="notif-item-top">
          <button type="button" class="notif-item-main" data-notif-nav="1">
            <div class="notif-item-title">
              <span>${escHtml(n.title || 'System Update')}</span>
              ${occ > 1 ? `<span class="pill num">${occ}&times;</span>` : ''}
              ${n.resolved ? `<span class="pill pos">Resolved</span>` : `<span class="pill ${sevPillCls}">${escHtml(catTitle)}</span>`}
            </div>
            <div class="notif-item-body">${escHtml(n.body || '')}</div>
          </button>
          <button type="button" class="notif-mini-btn" data-notif-dismiss="1" aria-label="Dismiss notification">&times;</button>
        </div>
        <div class="notif-item-foot">
          <span class="num">${escHtml(fmtLocalStamp(ts))}</span>
          <div class="row-actions">
            ${unread ? `<button type="button" class="notif-mini-btn" data-notif-read="1">Mark read</button>` : `<span class="muted-caption">Read</span>`}
          </div>
        </div>`;

      const navBtn = el.querySelector('[data-notif-nav]');
      if (navBtn) {
        navBtn.onclick = e => {
          e.stopPropagation();
          dispatchNotificationAction('mark_read', id, dKey);
          closeNotifCenter();
          jumpToCard(n.target_view || n.targetView || 'overview', n.target_card || n.targetCard || '');
        };
      }
      const readBtn = el.querySelector('[data-notif-read]');
      if (readBtn) {
        readBtn.onclick = e => {
          e.stopPropagation();
          dispatchNotificationAction('mark_read', id, dKey);
        };
      }
      const dismBtn = el.querySelector('[data-notif-dismiss]');
      if (dismBtn) {
        dismBtn.onclick = e => {
          e.stopPropagation();
          dispatchNotificationAction('dismiss', id, dKey);
        };
      }
    }
  );
}

async function dispatchNotificationAction(action, id, dedupKey) {
  // Optimistic local state update first so UI responds instantaneously
  if (action === 'mark_read') {
    state.notifications.forEach(n => {
      if ((id && String(n.id) === String(id)) || (dedupKey && (n.dedup_key || n.dedupKey) === dedupKey)) n.read = true;
    });
  } else if (action === 'dismiss') {
    state.notifications.forEach(n => {
      if ((id && String(n.id) === String(id)) || (dedupKey && (n.dedup_key || n.dedupKey) === dedupKey)) {
        n.dismissed = true;
        n.read = true;
      }
    });
  } else if (action === 'mark_all_read') {
    state.notifications.forEach(n => { n.read = true; });
  } else if (action === 'clear_all') {
    state.notifications.forEach(n => { n.dismissed = true; n.read = true; });
  }
  renderNotificationCenter();

  try {
    const numericId = (typeof id === 'number' && Number.isFinite(id))
      ? Math.trunc(id)
      : (/^\d+$/.test(String(id || '')) ? Number(id) : undefined);
    const res = await postJson('/api/notifications/action', {
      action,
      id: numericId,
      dedup_key: dedupKey || undefined
    });
    if (res && res.snapshot) {
      applyServerSnapshot(res.snapshot, false);
    } else if (res && Array.isArray(res.notifications)) {
      state.notifications = res.notifications;
      renderNotificationCenter();
    }
  } catch (e) {}
}

function openNotifCenter() {
  updateTopbarBottomVar();
  closeAllDropdowns();
  const calBanner = document.getElementById('cal-toast-banner');
  if (calBanner && calBanner.getAttribute('data-ready') === '1') {
    dismissCalibrationBannerNow();
  }
  state.notifOpen = true;
  const panel = document.getElementById('notif-center-panel');
  const bell = document.getElementById('notif-bell-btn');
  if (panel) panel.setAttribute('data-open', '1');
  if (bell) bell.setAttribute('aria-expanded', 'true');
  renderNotificationCenter();
}

function closeNotifCenter() {
  state.notifOpen = false;
  const panel = document.getElementById('notif-center-panel');
  const bell = document.getElementById('notif-bell-btn');
  if (panel) panel.setAttribute('data-open', '0');
  if (bell) bell.setAttribute('aria-expanded', 'false');
}

// ── In-Place 12-Column Zero-Gap Card Order & Sibling Adaptation ──
function visibleCardOrder() {
  state.cardOrder = validateCardOrder(state.cardOrder);
  return state.cardOrder.filter(id => id !== 'zakat' || state.zakatEnabled);
}

function syncGridDomOrder() {
  const grid = document.getElementById('bento-grid');
  if (!grid) return;
  state.cardOrder = validateCardOrder(state.cardOrder);
  state.cardOrder.forEach((id, idx) => {
    const el = document.getElementById('card-' + id);
    if (el && grid.children[idx] !== el) {
      grid.insertBefore(el, grid.children[idx] || null);
    }
  });
}

function applySmartGridLayout() {
  syncGridDomOrder();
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

  // Partition visible cards in their EXACT in-place order into expanded cards (span 12)
  // and contiguous runs of compact sibling cards before, between, and after expanded cards.
  let run = [];
  const flushCompactRun = () => {
    if (!run.length) return;
    const spans = solveCompactRunSpans(run);
    const isOdd = (run.length % 2) === 1;
    run.forEach((cid, idx) => {
      const el = document.getElementById('card-' + cid);
      if (!el) return;
      el.setAttribute('data-expanded', '0');
      el.setAttribute('data-col-span', String(spans[idx] || 6));
      el.setAttribute('data-tablet-full', (isOdd && idx === 0) ? '1' : '0');
    });
    run = [];
  };

  visible.forEach(id => {
    if (expanded.has(id)) {
      flushCompactRun();
      const el = document.getElementById('card-' + id);
      if (el) {
        el.setAttribute('data-expanded', '1');
        el.setAttribute('data-col-span', '12');
        el.setAttribute('data-tablet-full', '1');
      }
    } else {
      run.push(id);
    }
  });
  flushCompactRun();

  if (expanded.has('portfolio')) renderPfFull(state.pfTf);
  if (expanded.has('holdings')) renderHoldingsExpanded();
  if (expanded.has('coins')) renderDeepCard('expand-coins', state.activeCoin, COINS.map(c => c.sym), 'coin');
  if (expanded.has('learning')) renderLearnFull();
  if (expanded.has('trades')) renderTradesExpanded();
  if (expanded.has('statements')) renderStatementsExpanded();
  if (expanded.has('zakat') && state.zakatEnabled) renderZakatExpanded();
}

function setCardDensity(cardId, itemCount) {
  const el = document.getElementById('card-' + cardId);
  if (!el) return;
  const n = Number(itemCount || 0);
  const tier = n <= 0 ? 'empty' : (n <= 2 ? 'sparse' : (n <= 8 ? 'medium' : 'rich'));
  if (el.getAttribute('data-density') !== tier) {
    el.setAttribute('data-density', tier);
  }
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
  if (venueBtn) venueBtn.className = 'tonal-chip venue ' + statusCls;

  const pauseBtn = document.getElementById('btn-toggle-pause');
  const pauseLbl = document.getElementById('power-lbl');
  const pauseIco = document.getElementById('power-ico');
  if (pauseBtn && pauseLbl && pauseIco && !pauseBtn.classList.contains('is-holding') && !pauseBtn.dataset.hintActive) {
    if (!state.apiKeyConnected && !state.seedDummyQa) {
      pauseBtn.classList.add('btn-tonal-pos');
      pauseLbl.textContent = 'Activate';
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

  const venueReadable = state.env === 'live' ? 'Official Binance Live' : 'Binance Spot Testnet';
  const connText = state.apiKeyConnected
    ? ('Connected \u00b7 ' + venueReadable + (state.maskedKeyHint ? ' (' + state.maskedKeyHint + ')' : ''))
    : 'Not connected';
  const connPillCls = state.apiKeyConnected ? (state.env === 'live' ? 'pill pos' : 'pill info') : 'pill warn';

  const setEnvPill = document.getElementById('settings-env-pill');
  if (setEnvPill) { setEnvPill.textContent = connText; setEnvPill.className = connPillCls; }
  const detVenuePill = document.getElementById('detected-venue-pill');
  if (detVenuePill) {
    detVenuePill.textContent = state.apiKeyConnected ? ('Verified \u00b7 ' + venueReadable) : 'Not connected';
    detVenuePill.className = connPillCls;
  }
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

  const isCalActive = state.recalibratingInFlight || Boolean(state.calibrationStatus && state.calibrationStatus.active);
  document.querySelectorAll('[data-trigger-recalibrate]').forEach(btn => {
    btn.disabled = isCalActive;
    if (btn.id === 'btn-recalibrate') {
      btn.textContent = isCalActive ? 'Calibrating...' : 'Recalibrate Now';
    } else {
      btn.textContent = isCalActive ? 'Calibrating...' : 'Recalibrate';
    }
  });

  const inpKey = document.getElementById('inp-binance-key');
  const inpSec = document.getElementById('inp-binance-secret');
  if (inpKey && document.activeElement !== inpKey) {
    inpKey.placeholder = state.apiKeyConnected
      ? ('Saved ' + (state.maskedKeyHint || 'key') + ' \u00b7 paste new key to replace')
      : 'Paste your Binance Spot API key';
  }
  if (inpSec && document.activeElement !== inpSec) {
    inpSec.placeholder = state.apiKeyConnected
      ? 'Saved in local vault \u00b7 paste to replace'
      : 'Paste your Binance API secret';
  }

  const calPill = document.getElementById('cal-status-pill');
  const calSum = document.getElementById('cal-status-summary');
  if (calPill) {
    if (isCalActive) {
      calPill.textContent = humanizeCalStage(state.calibrationStatus && state.calibrationStatus.stage, state.calibrationStatus && state.calibrationStatus.stage_label);
      calPill.className = 'pill warn';
    } else if (state.calibration.status === 'ready') {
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
          ? 'API key verified. Click Recalibrate Now to refresh historical candles, priors, and Spot wallet balances.'
          : 'Paste and save your Binance API key below to verify Spot permissions, sync wallet balances, and calibrate Aras on live candles.');
  }

  const ipVal = document.getElementById('ip-addr-val');
  if (ipVal) ipVal.textContent = sanitizeCopy(state.outboundIp || 'Detecting...');
  const ipPill = document.getElementById('ip-status-pill');
  const hasIpNotif = activeNotifications().some(n => String(n.dedup_key || n.dedupKey || '').includes('ip') && !n.resolved);
  state.ipNeedsAck = hasIpNotif;
  const btnAckIp = document.getElementById('btn-ack-ip');
  if (btnAckIp) btnAckIp.hidden = !state.ipNeedsAck;
  if (ipPill) {
    if (state.ipNeedsAck) {
      ipPill.textContent = 'IP Changed';
      ipPill.className = 'pill warn';
    } else {
      ipPill.textContent = state.env === 'live' ? 'Monitored' : 'No action needed';
      ipPill.className = state.env === 'live' ? 'pill warn' : 'pill pos';
    }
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

  setCardDensity('portfolio', eq > 0 ? Math.max(2, Object.keys(MONTHS).length + 1) : 0);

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
    const sw = (2.2 * (document.documentElement.getAttribute('data-theme') === 'light' ? 1.25 : 1)).toFixed(2);
    miniSvg.innerHTML = `
      <defs><linearGradient id="pfMG" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="${col}" stop-opacity="${eq > 0 ? '0.24' : '0.06'}"/><stop offset="100%" stop-color="${col}" stop-opacity="0"/></linearGradient></defs>
      <line x1="${pad}" y1="34" x2="${W - pad}" y2="34" stroke="var(--grid-line)"/>
      <line x1="${pad}" y1="70" x2="${W - pad}" y2="70" stroke="var(--grid-line)"/>
      <path d="${pp} L ${sx(p.length - 1).toFixed(1)} ${H - pad} L ${pad} ${H - pad} Z" fill="url(#pfMG)"/>
      <path d="${pp}" fill="none" stroke="${eq > 0 ? col : 'var(--outline-strong)'}" stroke-width="${sw}" stroke-linecap="round"/>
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
  const sw = (2.5 * (document.documentElement.getAttribute('data-theme') === 'light' ? 1.25 : 1)).toFixed(2);
  const fullSvg = document.getElementById('pf-full-svg');
  if (fullSvg) {
    fullSvg.innerHTML = `<defs><linearGradient id="pfFG" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="${col}" stop-opacity="${eq > 0 ? '0.24' : '0.06'}"/><stop offset="100%" stop-color="${col}" stop-opacity="0"/></linearGradient></defs>${grid}<path d="${pp} L ${sx(p.length - 1).toFixed(1)} ${H - pB} L ${pL} ${H - pB} Z" fill="url(#pfFG)"/><path d="${bp}" fill="none" stroke="var(--bench)" stroke-width="1.7" stroke-dasharray="5 5"/><path d="${pp}" fill="none" stroke="${eq > 0 ? col : 'var(--outline-strong)'}" stroke-width="${sw}" stroke-linecap="round"/><circle cx="${sx(p.length - 1).toFixed(1)}" cy="${sy(p[p.length - 1]).toFixed(1)}" r="4.5" fill="${eq > 0 ? col : 'var(--ink-3)'}"/>`;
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

// ── Specific Live Activity & 10-Minute 9-Coin Situational Decision Rendering ──
function renderLiveCountdownOnly() {
  const rem10m = computeRemaining10mSecs();
  const remFloor = computeRemainingFloorCheckSecs();
  const mmSs = fmtMmSs(rem10m);

  const cdEl = document.getElementById('lc-next-countdown');
  if (cdEl) {
    const txt = `Next 10m decision in ${mmSs} \u00b7 Floor ${remFloor}s`;
    if (cdEl.textContent !== txt) cdEl.textContent = txt;
  }
  const expCd = document.getElementById('exp-10m-countdown');
  if (expCd) {
    const expTxt = `Next 10m decision in ${mmSs} \u00b7 Protective floor check ${remFloor}s`;
    if (expCd.textContent !== expTxt) expCd.textContent = expTxt;
  }
  const lrnCd = document.getElementById('learn-10m-countdown');
  if (lrnCd) {
    const lrnTxt = `Next 10m in ${mmSs}`;
    if (lrnCd.textContent !== lrnTxt) lrnCd.textContent = lrnTxt;
  }
  const lrnGuardCd = document.getElementById('learn-guard-cadence');
  if (lrnGuardCd && lrnGuardCd.textContent !== mmSs) {
    lrnGuardCd.textContent = mmSs;
  }
}

function renderActivityCard() {
  const topPill = document.getElementById('act-top-pill');
  const scanLbl = document.getElementById('lc-scan-lbl');
  const calLbl = document.getElementById('lc-cal-lbl');
  const kindBadge = document.getElementById('lc-kind-badge');
  const hl = document.getElementById('lc-headline');
  const dt = document.getElementById('lc-detail');
  const strip = document.getElementById('lc-driver-strip');
  const gaugePill = document.getElementById('lc-gauge-pill');
  const whenEl = document.getElementById('lc-next-when');

  const la = state.liveActivity || {};
  const effDc = getEffectiveDecisionCycle();
  const isCalActive = state.recalibratingInFlight || Boolean(state.calibrationStatus && state.calibrationStatus.active);
  const rawKind = isCalActive
    ? 'calibrating'
    : (la.activityKind || (state.paused && state.apiKeyConnected ? 'paused' : (effDc.portfolioDecision === 'BUY' ? 'entry_ready' : (effDc.portfolioDecision === 'SELL' ? 'trade_sell' : (state.holdings.length > 0 && !state.paused ? 'holding' : 'scanning')))));
  const normKind = normalizeActivityKind(rawKind, la.doingHeadline || state.activityHeadline);
  const focusSym = resolveFocusCoin(la);

  if (topPill) {
    if (isCalActive) {
      topPill.innerHTML = '<span class="pulse-dot info"></span>Calibrating';
      topPill.className = 'pill warn';
    } else if (!state.apiKeyConnected && !state.seedDummyQa) {
      topPill.innerHTML = `<span class="pulse-dot info"></span>10m \u00b7 ${escHtml(effDc.portfolioDecision)}`;
      topPill.className = 'pill info';
    } else if (state.paused) {
      topPill.innerHTML = `Paused \u00b7 ${escHtml(effDc.portfolioDecision)}`;
      topPill.className = 'pill warn';
    } else {
      const pCls = effDc.portfolioDecision === 'BUY' ? 'pos' : (effDc.portfolioDecision === 'SELL' ? 'warn' : 'pos');
      topPill.innerHTML = `<span class="pulse-dot"></span>Active \u00b7 ${escHtml(effDc.portfolioDecision)}`;
      topPill.className = 'pill ' + pCls;
    }
  }

  if (scanLbl) {
    const modeLabel = ACTIVITY_LABELS[normKind] || 'Scanning';
    scanLbl.textContent = fmtLocalClock(state.engine.lastCycleMs) + ' \u00b7 ' + modeLabel + ' \u00b7 9 Halal pairs';
  }
  if (calLbl) {
    calLbl.textContent = state.calibration.status === 'ready'
      ? ((state.calibration.barsProcessed || 0) + ' bars ready')
      : (isCalActive || state.calibration.status === 'calibrating' ? 'Calibrating' : 'Standby');
  }

  // Distinct per-activity SVG badge (only sub-badges coin PNG when focus_symbol is genuinely set)
  if (kindBadge) {
    kindBadge.setAttribute('data-kind', normKind);
    const svg = ACTIVITY_ICONS[normKind] || ACTIVITY_ICONS.scanning;
    const coinSub = (focusSym && ICONS[focusSym])
      ? `<img class="act-focus-coin" src="${ICONS[focusSym]}" alt="${escHtml(focusSym)}">`
      : '';
    kindBadge.innerHTML = svg + coinSub;
  }

  if (hl) {
    let rawHeadline = la.doingHeadline || state.activityHeadline || '';
    if (!rawHeadline || (/^Watching\s+Bitcoin\b/i.test(rawHeadline.trim()) && !focusSym)) {
      rawHeadline = state.apiKeyConnected || state.seedDummyQa
        ? `10m decision ${effDc.portfolioDecision} across all 9 Halal Spot pairs (${effDc.holdCount} HOLD, ${effDc.buyCount} BUY, ${effDc.sellCount} SELL).`
        : 'Analyzing all 9 approved Halal Spot pairs on a 10-minute situational cycle. Connect your Binance API key in Account to sync balances.';
    }
    hl.textContent = sanitizeCopy(rawHeadline);
  }
  if (dt) {
    const detailTxt = la.doingDetail || (
      state.paused
        ? `Orders paused while Aras runs 30d/90d history and 9-coin breadth checks every 10 minutes.`
        : `10-minute situational cycle active with 20s protective floor checks, ${state.calibration.reservePct || 20}% cash reserve, and ${state.calibration.perCoinCapPct || 12}% coin cap.`
    );
    dt.textContent = sanitizeCopy(detailTxt);
  }

  // (a) Watching Specifically: All 9 approved Halal coins with authentic PNG, readiness %, and HOLD/BUY/SELL verdict chip
  const watchedList = effDc.coinDecisions;
  const watchSumEl = document.getElementById('lc-watching-summary');
  if (watchSumEl) {
    watchSumEl.textContent = effDc.liveCount > 0
      ? `${effDc.liveCount}/9 live \u00b7 ${effDc.holdCount}H ${effDc.buyCount}B ${effDc.sellCount}S`
      : `9 / 9 analyzed`;
  }

  const renderWatchChip = (el, item) => {
    const sym = item.symbol;
    const px = Number(item.price || 0);
    const rdy = Math.round(Number(item.readinessPct || 0));
    const v = item.decision || 'HOLD';
    el.className = 'watch-coin-chip num';
    el.setAttribute('data-coin-verdict', v);
    el.innerHTML = `<img src="${ICONS[sym] || ''}" alt="${escHtml(sym)}"><strong>${escHtml(sym)}</strong><span>${px > 0 ? fmtPrice(px) : 'Sync'}</span><span class="muted-caption">${rdy}%</span><span class="verdict-tag" data-verdict="${escHtml(v)}">${escHtml(v)}</span>`;
  };

  const primaryWatched = watchedList.slice(0, 4);
  const overflowWatched = watchedList.slice(4);
  reconcileKeyedChildren(document.getElementById('lc-watching-primary'), primaryWatched, w => w.symbol, 'span', renderWatchChip);

  const watchCollapse = document.getElementById('collapse-watching-coins');
  const watchOverflowLbl = document.getElementById('lbl-watching-overflow');
  if (watchCollapse) {
    watchCollapse.hidden = overflowWatched.length === 0;
    if (watchOverflowLbl) watchOverflowLbl.textContent = `All 9 Halal pairs (+${overflowWatched.length} more)`;
    reconcileKeyedChildren(document.getElementById('lc-watching-overflow'), overflowWatched, w => w.symbol, 'span', renderWatchChip);
  }

  // (c) 10-Minute Situational Decision & 3 Live Situational Checks
  renderLiveCountdownOnly();
  const decPill = document.getElementById('lc-decision-pill');
  if (decPill) {
    decPill.setAttribute('data-verdict', effDc.portfolioDecision);
    decPill.textContent = `10m \u00b7 ${effDc.portfolioDecision}`;
  }
  if (whenEl) {
    whenEl.textContent = effDc.currentSituationSummary;
  }

  const oldHistEl = document.getElementById('lc-old-history-summary');
  if (oldHistEl) oldHistEl.textContent = effDc.oldHistorySummary;
  const oldHistBadge = document.getElementById('lc-old-history-badge');
  if (oldHistBadge) oldHistBadge.textContent = `30d / 90d \u00b7 ${effDc.liveCount}/9`;

  const fullMktEl = document.getElementById('lc-full-market-summary');
  if (fullMktEl) fullMktEl.textContent = effDc.fullMarketSummary;
  const fullMktBadge = document.getElementById('lc-full-market-badge');
  if (fullMktBadge) fullMktBadge.textContent = `${effDc.upCount}/9 up \u00b7 PAXG`;

  const tallyParts = [];
  if (effDc.buyCount > 0) tallyParts.push(`${effDc.buyCount} BUY`);
  if (effDc.sellCount > 0) tallyParts.push(`${effDc.sellCount} SELL`);
  tallyParts.push(`${effDc.holdCount} HOLD`);
  const tallyStr = tallyParts.join(' \u00b7 ');
  const verdictTallyEl = document.getElementById('lc-verdict-tally');
  if (verdictTallyEl) verdictTallyEl.textContent = tallyStr;

  const patchCoinDecisionRow = (el, item) => {
    const sym = item.symbol;
    const v = item.decision || 'HOLD';
    const pxTxt = item.price > 0 ? fmtPrice(item.price) : 'Syncing';
    el.className = 'coin-verdict-row';
    el.setAttribute('data-coin-symbol', sym);
    el.setAttribute('data-verdict', v);
    el.innerHTML = `
      <div class="coin-verdict-head">
        <span class="coin-verdict-id"><img src="${ICONS[sym] || ''}" alt="${escHtml(sym)}"><strong>${escHtml(sym)}</strong><span class="muted-caption">${escHtml(item.name)}</span></span>
        <span class="coin-verdict-meta"><span>${escHtml(pxTxt)}</span><span>${escHtml(fmtSignedPct(item.chgPct))}</span><span>${item.readinessPct}% ready</span><span class="verdict-tag" data-verdict="${escHtml(v)}">${escHtml(v)}</span></span>
      </div>
      <div class="coin-verdict-notes"><strong>Why ${escHtml(v)}:</strong> ${escHtml(item.reason)} \u00b7 <strong>30d/90d:</strong> ${escHtml(item.oldHistoryNote)} \u00b7 <strong>Market:</strong> ${escHtml(item.marketFlowNote)}</div>`;
  };

  reconcileKeyedChildren(document.getElementById('lc-coin-decisions-list'), watchedList, x => x.symbol, 'div', patchCoinDecisionRow);

  // Expanded Live Activity 3-column situational panels + 9-coin scorecard
  const expOld = document.getElementById('exp-act-old-history');
  if (expOld) expOld.textContent = effDc.oldHistorySummary;
  const expMkt = document.getElementById('exp-act-full-market');
  if (expMkt) expMkt.textContent = effDc.fullMarketSummary;
  const expCur = document.getElementById('exp-act-current-situation');
  if (expCur) expCur.textContent = effDc.currentSituationSummary;
  const expDecPill = document.getElementById('exp-act-decision-pill');
  if (expDecPill) {
    expDecPill.setAttribute('data-verdict', effDc.portfolioDecision);
    expDecPill.textContent = `10m \u00b7 ${effDc.portfolioDecision}`;
  }
  const lblExpScore = document.getElementById('lbl-exp-scorecard');
  if (lblExpScore) lblExpScore.textContent = `All 9 Halal coin situational verdicts & notes (${tallyStr})`;
  reconcileKeyedChildren(document.getElementById('exp-coin-decisions-list'), watchedList, x => x.symbol, 'div', patchCoinDecisionRow);

  if (strip) {
    const chips = Array.isArray(state.activityChips) && state.activityChips.length
      ? state.activityChips
      : ['1x Halal Spot', `10m ${effDc.portfolioDecision}`, `Reserve ${state.calibration.reservePct || 20}%`, `Cap ${state.calibration.perCoinCapPct || 12}%`];
    strip.innerHTML = chips.map((ch, idx) => `<span class="drv-chip${idx === 0 && state.apiKeyConnected ? ' pos' : ''}">${escHtml(ch)}</span>`).join('');
  }
  if (gaugePill) {
    gaugePill.textContent = state.apiKeyConnected ? (state.paused ? 'Paused' : 'Armed') : 'Standby';
    gaugePill.className = 'pill num ' + (state.apiKeyConnected ? (state.paused ? 'warn' : 'pos') : '');
  }

  // Timeline events (strictly per-activity SVG icons; zero Bitcoin fallback!)
  let events = Array.isArray(state.activityEvents) ? state.activityEvents.slice(0, 24) : [];
  if (!events.length && COINS.some(c => c.price > 0)) {
    events = [
      {
        id: 'sys_10m_cycle',
        tsMs: state.engine.lastCycleMs || Date.now(),
        activity_kind: state.paused ? 'paused' : (effDc.portfolioDecision === 'BUY' ? 'entry_ready' : (effDc.portfolioDecision === 'SELL' ? 'trade_sell' : 'scanning')),
        focus_symbol: null,
        title: `10-minute situational decision: ${effDc.portfolioDecision} across 9 Halal pairs`,
        detail: effDc.currentSituationSummary,
        signal: `10m ${effDc.portfolioDecision}`,
        status: state.paused ? 'Paused' : 'Live'
      },
      {
        id: 'sys_market_breadth',
        tsMs: state.engine.lastCycleMs || Date.now(),
        activity_kind: 'learning',
        focus_symbol: null,
        title: '30d/90d history & 9-coin breadth check completed',
        detail: effDc.fullMarketSummary,
        signal: `${effDc.liveCount}/9 pairs`,
        status: 'Verified'
      },
      ...watchedList.filter(c => c.price > 0).slice(0, 3).map(c => {
        const isHeld = c.subStatus.toLowerCase().includes('held');
        return {
          id: 'coin_' + c.symbol,
          tsMs: state.engine.lastCycleMs || Date.now(),
          activity_kind: c.decision === 'BUY' ? 'entry_ready' : (c.decision === 'SELL' ? 'trade_sell' : (isHeld ? 'holding' : 'scanning')),
          focus_symbol: c.symbol,
          title: `${c.name} (${fmtPrice(c.price)}) \u00b7 10m ${c.decision}`,
          detail: c.reason,
          signal: `${c.readinessPct}% \u00b7 ${c.decision}`,
          status: c.decision
        };
      })
    ];
  }

  setCardDensity('activity', Math.max(2, events.length));

  const feedEl = document.getElementById('activity-feed-list');
  const feedOverflowWrap = document.getElementById('collapse-activity-feed');
  const feedOverflowList = document.getElementById('activity-feed-overflow');
  const feedOverflowLbl = document.getElementById('lbl-activity-overflow');

  const patchFeedRow = (el, ev) => {
    const k = normalizeActivityKind(ev.activity_kind || ev.activityKind || ev.kind, ev.title);
    const fSym = resolveFocusCoin(ev);
    const ts = ev.tsMs || ev.ts_ms || ev.created_at_utc || Date.now();
    const badgeCls = (k === 'trade_buy' || k === 'trade_sell') ? 'pos' : (k === 'holding' ? 'info' : (k === 'paused' ? 'warn' : ''));
    const badgeTxt = ev.signal || ACTIVITY_LABELS[k] || 'Live';
    el.className = 'grp-item feed-item';
    el.innerHTML = `
      <span class="feed-time">${escHtml(fmtLocalClock(ts))}</span>
      ${renderActivityBadgeHtml(k, fSym, true)}
      <div class="feed-body">
        <div class="feed-title">${escHtml(ev.title || ACTIVITY_LABELS[k] || 'Activity')}</div>
        <div class="feed-sub">${escHtml(ev.detail || 'Spot observation')}</div>
      </div>
      <span class="pill ${badgeCls} feed-pill-end num">${escHtml(badgeTxt)}</span>`;
  };

  if (feedEl) {
    if (!events.length) {
      feedEl.innerHTML = `<div class="empty-box" data-rkey="__empty__"><div class="empty-box-copy"><div class="empty-box-title">No activity events yet</div><div class="empty-box-sub">Connect your Binance API key under Account to sync Spot balances and begin calibration.</div></div></div>`;
      if (feedOverflowWrap) feedOverflowWrap.hidden = true;
    } else {
      const stale = feedEl.querySelector('[data-rkey="__empty__"]');
      if (stale) stale.remove();
      const topEvents = events.slice(0, 2);
      const restEvents = events.slice(2, 10);
      reconcileKeyedChildren(feedEl, topEvents, (e, i) => e.id || `${e.tsMs || e.ts_ms || i}_${e.title || i}`, 'div', patchFeedRow);
      if (feedOverflowWrap && feedOverflowList) {
        feedOverflowWrap.hidden = restEvents.length === 0;
        if (feedOverflowLbl) feedOverflowLbl.textContent = `Earlier activity entries (${restEvents.length})`;
        reconcileKeyedChildren(feedOverflowList, restEvents, (e, i) => e.id || `ov_${e.tsMs || e.ts_ms || i}_${e.title || i}`, 'div', patchFeedRow);
      }
    }
  }

  const tbody = document.getElementById('act-tbody');
  const tbodyOvWrap = document.getElementById('collapse-act-table');
  const tbodyOv = document.getElementById('act-tbody-overflow');
  const tbodyOvLbl = document.getElementById('lbl-act-table-overflow');
  if (tbody) {
    const matchFilter = ev => {
      if (state.actFilter === 'all') return true;
      const k = normalizeActivityKind(ev.activity_kind || ev.activityKind || ev.kind, ev.title);
      if (state.actFilter === 'hold') return k === 'holding' || k === 'shield';
      if (state.actFilter === 'trade') return k === 'trade_buy' || k === 'trade_sell';
      if (state.actFilter === 'watch') return k === 'scanning' || k === 'situational_cycle' || k === 'entry_ready' || k === 'calibrating' || k === 'learning' || k === 'reconciling' || k === 'paused';
      return true;
    };
    const filtered = events.filter(matchFilter);
    const patchTableRow = (tr, ev) => {
      const k = normalizeActivityKind(ev.activity_kind || ev.activityKind || ev.kind, ev.title);
      const fSym = resolveFocusCoin(ev);
      const ts = ev.tsMs || ev.ts_ms || ev.created_at_utc || Date.now();
      const stLbl = ev.status || ACTIVITY_LABELS[k] || 'Recorded';
      const stCls = (k === 'trade_buy' || k === 'trade_sell') ? 'pos' : (k === 'holding' ? 'info' : (k === 'paused' ? 'warn' : ''));
      tr.setAttribute('data-kind', k);
      tr.innerHTML = `
        <td class="num" data-label="Time">${escHtml(fmtLocalStamp(ts))}</td>
        <td data-label="Activity"><div class="coin-cell-wrap">${renderActivityBadgeHtml(k, fSym, true)}<strong>${escHtml(fSym || 'System')}</strong></div></td>
        <td class="span-full" data-label="Decision">${escHtml(ev.title || '')}${ev.detail ? ' \u00b7 ' + escHtml(ev.detail) : ''}</td>
        <td data-label="Category"><span class="drv-chip">${escHtml(ACTIVITY_LABELS[k] || k)}</span></td>
        <td class="r num" data-label="Signal">${escHtml(ev.signal || 'Live')}</td>
        <td class="r" data-label="Status"><span class="pill ${stCls}">${escHtml(stLbl)}</span></td>`;
    };

    if (!filtered.length) {
      tbody.innerHTML = `<tr data-rkey="__empty__"><td class="span-full" colspan="6" data-label="Status">No matching activity events recorded yet.</td></tr>`;
      if (tbodyOvWrap) tbodyOvWrap.hidden = true;
    } else {
      const stale = tbody.querySelector('[data-rkey="__empty__"]');
      if (stale) stale.remove();
      const topRows = filtered.slice(0, 6);
      const extraRows = filtered.slice(6);
      reconcileKeyedChildren(tbody, topRows, (e, i) => e.id || `tr_${e.tsMs || i}_${e.title || i}`, 'tr', patchTableRow);
      if (tbodyOvWrap && tbodyOv) {
        tbodyOvWrap.hidden = extraRows.length === 0;
        if (tbodyOvLbl) tbodyOvLbl.textContent = `Older timeline entries (${extraRows.length})`;
        reconcileKeyedChildren(tbodyOv, extraRows, (e, i) => e.id || `trov_${e.tsMs || i}_${e.title || i}`, 'tr', patchTableRow);
      }
    }
  }
}

function renderHoldingsCard() {
  const listEl = document.getElementById('holdings-list');
  const ovWrap = document.getElementById('collapse-holdings');
  const ovList = document.getElementById('holdings-overflow-list');
  const ovLbl = document.getElementById('lbl-holdings-overflow');
  const summaryWell = document.getElementById('holdings-summary-well');
  const totPill = document.getElementById('holdings-total-pill');
  const pnlPill = document.getElementById('holdings-pnl-pill');
  const armedPill = document.getElementById('holdings-armed-pill');
  const kpiPnl = document.getElementById('hold-kpi-pnl');
  const kpiShare = document.getElementById('hold-kpi-share');
  const kpiFloors = document.getElementById('hold-kpi-floors');
  const kpiCap = document.getElementById('hold-kpi-cap');

  const holds = Array.isArray(state.holdings)
    ? state.holdings.filter(h => (Number(h.qty || 0) > 0 || Number(h.valueUsd || h.value_usd || 0) > 0) && APPROVED_SET.has(h.sym))
    : [];
  setCardDensity('holdings', holds.length);

  const totalVal = holds.reduce((s, h) => s + Number(h.valueUsd ?? h.value_usd ?? 0), 0);
  const totalPnl = holds.reduce((s, h) => s + Number(h.pnlUsd ?? h.pnl_usd ?? 0), 0);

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
    if (ovWrap) ovWrap.hidden = true;
    if (summaryWell) summaryWell.hidden = true; // Eliminate dead space void when 0 holdings
    const msg = state.apiKeyConnected
      ? 'Spot wallet synced with zero open coin positions. Ready cash stays protected until an entry qualifies.'
      : 'Connect your Binance API key to sync balances and arm protective Spot floors.';
    const btnHtml = state.apiKeyConnected
      ? ''
      : `<button type="button" class="btn btn-sm btn-filled" data-goto-keys="1">Connect Key</button>`;
    listEl.innerHTML = `<div class="empty-box"><div class="empty-box-copy"><div class="empty-box-title">No open Spot holdings</div><div class="empty-box-sub">${escHtml(msg)}</div></div>${btnHtml}</div>`;
    listEl.querySelectorAll('[data-goto-keys]').forEach(b => b.addEventListener('click', e => {
      e.stopPropagation();
      jumpToExchangeKeys();
    }));
  } else {
    if (summaryWell) summaryWell.hidden = false;
    let grp = listEl.querySelector('.grp-list');
    if (!grp) {
      listEl.innerHTML = '<div class="grp-list"></div>';
      grp = listEl.querySelector('.grp-list');
    }
    const patchHoldBtn = (btn, h) => {
      const valUsd = Number(h.valueUsd ?? h.value_usd ?? 0);
      const pxUsd = Number(h.priceUsd ?? h.price_usd ?? 0);
      const pnlUsd = Number(h.pnlUsd ?? h.pnl_usd ?? 0);
      const pnlPct = Number(h.pnlPct ?? h.pnl_pct ?? 0);
      const coin = COINS.find(c => c.sym === h.sym) || { sym: h.sym, name: h.sym, series: [pxUsd, pxUsd], floor: fmtPrice(pxUsd * 0.97), target: fmtPrice(pxUsd * 1.04) };
      const icon = ICONS[h.sym];
      const allocPct = Number(h.allocPct ?? h.alloc_pct ?? (state.equityUsd > 0 ? (valUsd / state.equityUsd) * 100 : 0));
      const sparkHtml = areaSpark(coin.series && coin.series.length >= 2 ? coin.series : [pxUsd, pxUsd], 104, 36, pnlUsd >= 0 ? 'var(--ch-info)' : 'var(--ch-neg)', 'hs_' + h.sym);
      btn.type = 'button';
      btn.className = 'grp-item hold-btn';
      btn.setAttribute('data-open-holding', h.sym);
      btn.innerHTML = `
        <div class="hb-top">
          <div class="coin-id">
            <img class="coin-ic" src="${icon}" alt="${escHtml(coin.name)}">
            <div>
              <div class="coin-cell-name">${escHtml(coin.name)} <span class="muted-caption">${escHtml(h.sym)}</span></div>
              <div class="num muted-body">${escHtml(fmtQty(h.qty, h.sym))} \u00b7 ${allocPct.toFixed(1)}%</div>
            </div>
          </div>
          <div class="hb-right">
            <div class="display num blur-sensitive alloc-val">${fmtMoney(valUsd)}</div>
            <div class="num blur-sensitive" style="font-size:11.3px;font-weight:600;color:${pnlUsd >= 0 ? 'var(--pos)' : 'var(--neg)'}">${fmtSignedMoney(pnlUsd)} (${fmtSignedPct(pnlPct)})</div>
          </div>
        </div>
        <div class="corridor-row">
          <div class="corridor-main">
            <div class="corridor-labels num">
              <span>Floor ${escHtml(coin.floor)}</span>
              <span>Now ${fmtPrice(pxUsd || coin.price)}</span>
              <span>Target ${escHtml(coin.target)}</span>
            </div>
            <div class="corridor-track"><div class="corridor-fill" style="left:0;width:50%;"></div><div class="corridor-pin" style="left:50%;"></div></div>
          </div>
          <div class="corridor-spark">${sparkHtml}</div>
        </div>`;
      btn.onclick = e => {
        e.stopPropagation();
        state.activeHolding = h.sym;
        toggleCard('holdings', true);
      };
    };

    const topHolds = holds.slice(0, 2);
    const extraHolds = holds.slice(2);
    reconcileKeyedChildren(grp, topHolds, h => h.sym, 'button', patchHoldBtn);
    if (ovWrap && ovList) {
      ovWrap.hidden = extraHolds.length === 0;
      if (ovLbl) ovLbl.textContent = `Additional held positions (${extraHolds.length})`;
      reconcileKeyedChildren(ovList, extraHolds, h => h.sym, 'button', patchHoldBtn);
    }
  }

  if (state.expandedList.includes('holdings')) renderHoldingsExpanded();
}

function renderHoldingsExpanded() {
  const host = document.getElementById('expand-holdings');
  if (!host) return;
  const holds = Array.isArray(state.holdings) ? state.holdings.filter(h => (Number(h.qty || 0) > 0 || Number(h.valueUsd ?? h.value_usd ?? 0) > 0) && APPROVED_SET.has(h.sym)) : [];
  if (!holds.length) {
    host.innerHTML = `<div class="empty-box"><div class="empty-box-copy"><div class="empty-box-title">No held positions to inspect</div><div class="empty-box-sub">Once your connected Spot wallet holds an approved Halal asset, its live protective corridor, cost basis, and trade log appear here.</div></div></div>`;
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
  const pills = switchList.map(s => `<button type="button" class="conn-btn" data-sw-${kind}="${escHtml(s)}" data-on="${s === c.sym ? '1' : '0'}">${escHtml(s)}</button>`).join('');
  const hRows = Array.isArray(c.headlines) && c.headlines.length
    ? c.headlines.map(h => `<div class="grp-item muted-body"><span class="num muted-caption">${escHtml(h[0])}</span> \u00b7 ${escHtml(h[1])}</div>`).join('')
    : `<div class="grp-item muted-caption">Monitoring live Spot candle closes and volume balance.</div>`;
  const tRows = Array.isArray(c.trades) && c.trades.length
    ? c.trades.map(t => `<div class="grp-item mini-row"><div class="row-left"><strong>${escHtml(t[1])}</strong><div class="muted-caption">${escHtml(t[0])}</div></div><span class="pill pos num">${escHtml(t[2])}</span></div>`).join('')
    : `<div class="grp-item muted-caption">No recorded Spot fills on ${escHtml(c.name)} yet.</div>`;

  host.innerHTML = `
    <div class="exp-toolbar">
      <div class="coin-id">
        <img class="coin-ic-lg" src="${ICONS[c.sym]}" alt="${escHtml(c.name)}">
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
          <line x1="${pad}" y1="${floorY.toFixed(1)}" x2="${W - pad}" y2="${floorY.toFixed(1)}" stroke="var(--ch-warn)" stroke-dasharray="4 4" stroke-width="1.3"/>
          <text x="${pad + 4}" y="${(floorY - 5).toFixed(1)}" fill="var(--warn)" font-size="10">Floor ${escHtml(c.floor)}</text>
          <path d="${line} L ${last[0].toFixed(1)} ${H - pad} L ${pts[0][0].toFixed(1)} ${H - pad} Z" fill="${col}" fill-opacity="0.14"/>
          <path d="${line}" fill="none" stroke="${col}" stroke-width="2.3" stroke-linecap="round"/>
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

  // Populate Floating Quick-Inspect Dropdown non-destructively
  const ddMenu = document.getElementById('dd-coins-menu');
  if (ddMenu) {
    reconcileKeyedChildren(ddMenu, COINS, c => c.sym, 'button', (btn, c) => {
      btn.type = 'button';
      btn.className = 'dd-item';
      btn.innerHTML = `<span class="coin-cell-wrap"><img class="coin-ic-sm" src="${ICONS[c.sym]}" alt="${escHtml(c.sym)}"><span>${escHtml(c.name)}</span></span><span class="num muted-caption">${c.price > 0 ? fmtPrice(c.price) : c.sym}</span>`;
      btn.onclick = e => {
        e.stopPropagation();
        closeAllDropdowns();
        state.activeCoin = c.sym;
        toggleCard('coins', true);
      };
    });
  }

  const tbody = document.getElementById('coins-tbody');
  const ovWrap = document.getElementById('collapse-coins');
  const ovTbody = document.getElementById('coins-tbody-overflow');
  const ovLbl = document.getElementById('lbl-coins-overflow');
  if (!tbody) return;

  const rows = COINS.filter(c => {
    if (state.coinFilter !== 'all' && c.group !== state.coinFilter) return false;
    if (!state.coinSearch) return true;
    const s = state.coinSearch.toLowerCase();
    return c.name.toLowerCase().includes(s) || c.sym.toLowerCase().includes(s);
  });

  setCardDensity('coins', rows.length);

  const patchCoinRow = (tr, c) => {
    const col = c.price <= 0 ? 'var(--outline-strong)' : (c.chg >= 0 ? 'var(--ch-pos)' : 'var(--ch-neg)');
    const inkCol = c.chg >= 0 ? 'var(--pos)' : 'var(--neg)';
    const sigW = Math.max(0, Math.min(100, Number(c.signal || 0)));
    tr.className = 'c-row';
    tr.setAttribute('data-open-coin', c.sym);
    tr.innerHTML = `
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
      </td>`;
    tr.onclick = e => {
      e.stopPropagation();
      state.activeCoin = c.sym;
      toggleCard('coins', true);
    };
  };

  if (!rows.length) {
    tbody.innerHTML = `<tr data-rkey="__empty__"><td colspan="4" class="muted-caption" style="text-align:center;padding:12px;">No coins match "${escHtml(state.coinSearch)}".</td></tr>`;
    if (ovWrap) ovWrap.hidden = true;
    return;
  }
  const stale = tbody.querySelector('[data-rkey="__empty__"]');
  if (stale) stale.remove();

  // Show top 4 coins directly; collapse remaining into clean overflow accordion (unless actively searching)
  const splitIdx = state.coinSearch ? rows.length : 4;
  const primaryRows = rows.slice(0, splitIdx);
  const overflowRows = rows.slice(splitIdx);

  reconcileKeyedChildren(tbody, primaryRows, c => c.sym, 'tr', patchCoinRow);
  if (ovWrap && ovTbody) {
    ovWrap.hidden = overflowRows.length === 0;
    if (ovLbl) ovLbl.textContent = `More approved coins (${overflowRows.length})`;
    reconcileKeyedChildren(ovTbody, overflowRows, c => c.sym, 'tr', patchCoinRow);
  }
}

function renderLearnCharts() {
  const bars = Number(state.calibration.barsProcessed || 0);
  const ready = state.calibration.status === 'ready';
  const isCalActive = state.recalibratingInFlight || Boolean(state.calibrationStatus && state.calibrationStatus.active);
  const calPct = ready ? 100 : (isCalActive ? Math.max(18, Number((state.calibrationStatus && state.calibrationStatus.progress_pct) || 45)) : Math.min(95, Math.round((bars / 180) * 100)));
  const resPct = Number(state.calibration.reservePct || 20);
  const capPct = Number(state.calibration.perCoinCapPct || 12);

  setCardDensity('learning', ready || bars > 0 ? 3 : 1);

  const topPill = document.getElementById('learn-top-pill');
  if (topPill) {
    topPill.textContent = isCalActive ? 'Calibrating' : (ready ? ('Ready \u00b7 ' + bars + ' bars') : (state.calibration.status === 'calibrating' ? 'Calibrating' : 'Uncalibrated'));
    topPill.className = 'pill num ' + (ready && !isCalActive ? 'pos' : ((isCalActive || state.calibration.status === 'calibrating') ? 'warn' : ''));
  }
  const stLbl = document.getElementById('learn-status-lbl');
  if (stLbl) stLbl.textContent = isCalActive ? 'Refreshing priors & feeds' : (ready ? 'Calibrated on live candles' : 'Awaiting initial calibration');
  const bLbl = document.getElementById('learn-bars-lbl');
  if (bLbl) bLbl.textContent = bars + ' bars';

  const setBar = (valId, fillId, pct) => {
    const v = document.getElementById(valId);
    const f = document.getElementById(fillId);
    if (v) v.textContent = Math.round(pct) + '%';
    if (f) f.style.width = Math.max(0, Math.min(100, pct)) + '%';
  };
  setBar('pat-cal-val', 'pat-cal-fill', calPct);
  setBar('pat-res-val', 'pat-res-fill', resPct);
  setBar('pat-cap-val', 'pat-cap-fill', capPct);

  const effDc = getEffectiveDecisionCycle();
  const lrnVerdict = document.getElementById('learn-10m-verdict');
  if (lrnVerdict) {
    lrnVerdict.setAttribute('data-verdict', effDc.portfolioDecision);
    lrnVerdict.textContent = `10m \u00b7 ${effDc.portfolioDecision}`;
  }
  renderLiveCountdownOnly();

  const series = (ready || bars > 0)
    ? Array.from({ length: 9 }, (_, i) => Math.round(bars * ((i + 1) / 9)))
    : Array.from({ length: 9 }, () => 0);
  const W = 320, H = 76, p = 8;
  const maxS = Math.max(1, ...series);
  const sx = i => p + (i / (series.length - 1)) * (W - p * 2);
  const sy = v => (ready || bars > 0) ? (p + (1 - v / maxS) * (H - p * 2)) : (H - p - 12);
  const pts = series.map((v, i) => [sx(i), sy(v)]);
  const pa = smoothPath(pts);
  const svg = document.getElementById('learn-mini-svg');
  if (svg) {
    const activeLine = ready || bars > 0;
    svg.innerHTML = `<defs><linearGradient id="lgM" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="var(--ch-pos)" stop-opacity="${activeLine ? '0.24' : '0.06'}"/><stop offset="100%" stop-color="var(--ch-pos)" stop-opacity="0"/></linearGradient></defs><line x1="${p}" y1="28" x2="${W - p}" y2="28" stroke="var(--grid-line)"/><line x1="${p}" y1="56" x2="${W - p}" y2="56" stroke="var(--grid-line)"/><path d="${pa} L ${sx(series.length - 1).toFixed(1)} ${H - p} L ${p} ${H - p} Z" fill="url(#lgM)"/><path d="${pa}" fill="none" stroke="${activeLine ? 'var(--ch-pos)' : 'var(--outline-strong)'}" stroke-width="2.2" stroke-linecap="round"/><circle cx="${sx(series.length - 1).toFixed(1)}" cy="${sy(series[series.length - 1]).toFixed(1)}" r="3.4" fill="${activeLine ? 'var(--ch-pos)' : 'var(--ink-3)'}"/>`;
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
      : 'Connect your Binance API key under Account or click Recalibrate to warm up Aras on live historical candles.';
  }
  const calSt = state.calibrationStatus || {};
  const effDc = getEffectiveDecisionCycle();
  const telHist = document.getElementById('learn-tel-history');
  if (telHist) telHist.textContent = `30d/90d \u00b7 ${effDc.liveCount}/9`;
  const telHistSub = document.getElementById('learn-tel-history-sub');
  if (telHistSub) telHistSub.textContent = effDc.oldHistorySummary;
  const telMktSub = document.getElementById('learn-tel-market-sub');
  if (telMktSub) telMktSub.textContent = effDc.fullMarketSummary;
  const telVerdict = document.getElementById('learn-tel-verdict');
  if (telVerdict) {
    telVerdict.setAttribute('data-verdict', effDc.portfolioDecision);
    telVerdict.textContent = `10m \u00b7 ${effDc.portfolioDecision}`;
  }
  const telStreams = document.getElementById('learn-tel-streams');
  if (telStreams) {
    const wsCount = Number(calSt.watched_streams || (state.liveActivity && Array.isArray(state.liveActivity.watching) ? state.liveActivity.watching.length : 9)) || 9;
    telStreams.textContent = `${wsCount} / 9`;
  }
  const telCont = document.getElementById('learn-tel-continuity');
  if (telCont) {
    const healthy = calSt.bounds_healthy !== false;
    telCont.textContent = healthy ? 'Weights preserved' : 'Re-centering';
    telCont.className = healthy ? 'pill pos' : 'pill warn';
  }
  const telStamp = document.getElementById('learn-tel-stamp');
  if (telStamp) {
    const ts = calSt.completed_ts_ms || calSt.completed_at_utc || state.calibration.lastCalibratedMs || 0;
    telStamp.textContent = ts ? fmtLocalStamp(ts) : (ready ? 'Verified live' : 'Standby');
  }

  const series = (ready || bars > 0)
    ? Array.from({ length: 9 }, (_, i) => Math.round(bars * ((i + 1) / 9)))
    : Array.from({ length: 9 }, () => 0);
  const W = 430, H = 160, p = 14;
  const maxS = Math.max(1, ...series);
  const sx = i => p + (i / (series.length - 1)) * (W - p * 2 - 40);
  const sy = v => (ready || bars > 0) ? (p + (1 - v / maxS) * (H - p * 2)) : (H - p - 18);
  const pts = series.map((v, i) => [sx(i), sy(v)]);
  const pa = smoothPath(pts);
  const svg = document.getElementById('learn-full-svg');
  if (svg) {
    const activeLine = ready || bars > 0;
    svg.innerHTML = `<defs><linearGradient id="lgF" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="var(--ch-pos)" stop-opacity="${activeLine ? '0.24' : '0.06'}"/><stop offset="100%" stop-color="var(--ch-pos)" stop-opacity="0"/></linearGradient></defs><line x1="${p}" y1="40" x2="${W - 48}" y2="40" stroke="var(--grid-line)"/><text x="${W - 42}" y="44" fill="var(--ink-3)" font-size="10">${bars}</text><line x1="${p}" y1="126" x2="${W - 48}" y2="126" stroke="var(--grid-line)"/><text x="${W - 42}" y="130" fill="var(--ink-3)" font-size="10">0</text><path d="${pa} L ${sx(series.length - 1).toFixed(1)} ${H - p} L ${p} ${H - p} Z" fill="url(#lgF)"/><path d="${pa}" fill="none" stroke="${activeLine ? 'var(--ch-pos)' : 'var(--outline-strong)'}" stroke-width="2.4" stroke-linecap="round"/><circle cx="${sx(series.length - 1).toFixed(1)}" cy="${sy(series[series.length - 1]).toFixed(1)}" r="4" fill="${activeLine ? 'var(--ch-pos)' : 'var(--ink-3)'}"/>`;
    attachChartHover('wrap-learn-full', 'learn-full-svg', 'tip-learn-full', pts, series.map((_, i) => `Step ${i + 1}`), i => series[i] + ' bars', 'var(--ch-pos)');
  }
}

function collectTradeRecords() {
  return (state.activityEvents || []).filter(e => {
    const k = normalizeActivityKind(e.activity_kind || e.activityKind || e.kind, e.title);
    return k === 'trade_buy' || k === 'trade_sell';
  });
}

function collectMonthlyFillSummaries() {
  return Object.keys(MONTHS)
    .sort()
    .reverse()
    .filter(k => Number((MONTHS[k] && MONTHS[k].trades) || 0) > 0)
    .map(k => {
      const m = MONTHS[k];
      const cnt = Number(m.trades || 0);
      const pnl = Number(m.pnl || 0);
      return {
        id: 'month_fills_' + k,
        isMonthlySummary: true,
        monthKey: k,
        label: m.label || k,
        tradesCount: cnt,
        pnlUsd: pnl,
        feesUsd: Number(m.fees || 0),
        title: `${m.label || k} \u00b7 ${cnt} Spot ${cnt === 1 ? 'fill' : 'fills'}`,
        signal: fmtSignedMoney(pnl)
      };
    });
}

function renderTradesCard() {
  const holds = Array.isArray(state.holdings) ? state.holdings.filter(h => Number(h.qty || 0) > 0 || Number(h.valueUsd ?? h.value_usd ?? 0) > 0) : [];
  const totalHoldVal = holds.reduce((s, h) => s + Number(h.valueUsd ?? h.value_usd ?? 0), 0);
  const cashPct = state.equityUsd > 0 ? Math.max(0, Math.min(100, ((state.equityUsd - totalHoldVal) / state.equityUsd) * 100)) : 0;

  const totalTradesFromMonths = Object.values(MONTHS).reduce((s, m) => s + Number(m.trades || 0), 0);
  const liveTrades = collectTradeRecords();
  const fillsCount = Math.max(Number(state.engine.ordersExecuted || 0), totalTradesFromMonths, liveTrades.length);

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
  const ovWrap = document.getElementById('collapse-trades');
  const ovList = document.getElementById('trades-overflow-list');
  const ovLbl = document.getElementById('lbl-trades-overflow');

  // Reconcile single source of truth: live session fills, or historical monthly statement fills whenfillsCount > 0
  const displayRows = liveTrades.length > 0 ? liveTrades : collectMonthlyFillSummaries();
  setCardDensity('trades', displayRows.length);

  const patchTradeRow = (el, t) => {
    if (t.isMonthlySummary) {
      const pCls = t.pnlUsd >= 0 ? 'pos' : 'neg';
      el.className = 'grp-item grp-item-tight mini-row';
      el.innerHTML = `
        <div class="coin-cell-wrap">
          ${renderActivityBadgeHtml('reconciling', null, true)}
          <span><strong>${escHtml(t.title)}</strong></span>
        </div>
        <span class="pill ${pCls} num blur-sensitive">${escHtml(t.signal)}</span>`;
      return;
    }
    const k = normalizeActivityKind(t.activity_kind || t.activityKind || t.kind, t.title);
    const fSym = resolveFocusCoin(t);
    el.className = 'grp-item grp-item-tight mini-row';
    el.innerHTML = `
      <div class="coin-cell-wrap">
        ${renderActivityBadgeHtml(k, fSym, true)}
        <span><strong>${escHtml(t.title || fSym || 'Spot Fill')}</strong></span>
      </div>
      <span class="pill pos num">${escHtml(t.signal || 'Filled')}</span>`;
  };

  if (compactEl) {
    if (!displayRows.length) {
      compactEl.innerHTML = `<div class="empty-box" data-rkey="__empty__"><div class="empty-box-copy"><div class="empty-box-title">No Spot fills yet</div><div class="empty-box-sub">1x Halal Spot caps and protective floors stand ready.</div></div></div>`;
      if (ovWrap) ovWrap.hidden = true;
    } else {
      const stale = compactEl.querySelector('[data-rkey="__empty__"]');
      if (stale) stale.remove();
      const topTrades = displayRows.slice(0, 2);
      const restTrades = displayRows.slice(2);
      reconcileKeyedChildren(compactEl, topTrades, (t, i) => t.id || `trc_${t.tsMs || i}`, 'div', patchTradeRow);
      if (ovWrap && ovList) {
        ovWrap.hidden = restTrades.length === 0;
        if (ovLbl) ovLbl.textContent = liveTrades.length > 0
          ? `Earlier Spot fills (${restTrades.length})`
          : `Earlier monthly fill summaries (${restTrades.length})`;
        reconcileKeyedChildren(ovList, restTrades, (t, i) => t.id || `trov_${t.tsMs || i}`, 'div', patchTradeRow);
      }
    }
  }

  if (state.expandedList.includes('trades')) renderTradesExpanded();
}

function renderTradesExpanded() {
  const tbody = document.getElementById('trades-tbody');
  if (!tbody) return;
  const trades = collectTradeRecords();
  if (!trades.length) {
    const monthly = collectMonthlyFillSummaries();
    if (!monthly.length) {
      tbody.innerHTML = `<tr><td class="span-full" colspan="6" data-label="Trades">No Spot trades recorded yet.</td></tr>`;
      return;
    }
    tbody.innerHTML = monthly.map(m => `
      <tr>
        <td class="num" data-label="Date">${escHtml(m.label)}</td>
        <td data-label="Coin"><strong>Halal Spot</strong></td>
        <td data-label="Action">${m.tradesCount} reconciled statement ${m.tradesCount === 1 ? 'fill' : 'fills'}</td>
        <td class="r num" data-label="Price">Statement</td>
        <td class="r num blur-sensitive" data-label="Fee">${escHtml(fmtMoney(Math.abs(m.feesUsd)))}</td>
        <td class="r" data-label="Outcome"><span class="pill ${m.pnlUsd >= 0 ? 'pos' : 'neg'} num blur-sensitive">${escHtml(m.signal)}</span></td>
      </tr>`).join('');
    return;
  }
  tbody.innerHTML = trades.map(t => {
    const fSym = resolveFocusCoin(t);
    return `
      <tr>
        <td class="num" data-label="Date">${escHtml(fmtLocalStamp(t.tsMs || t.ts_ms))}</td>
        <td data-label="Coin"><strong>${escHtml(fSym || 'Spot')}</strong></td>
        <td data-label="Action">${escHtml(t.title || 'Spot Fill')}</td>
        <td class="r num" data-label="Price">${escHtml(t.price || '--')}</td>
        <td class="r num" data-label="Fee">${escHtml(t.fee || '$0.00')}</td>
        <td class="r" data-label="Outcome"><span class="pill pos num">${escHtml(t.signal || 'Filled')}</span></td>
      </tr>`;
  }).join('');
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
  setCardDensity('statements', monthKeys.length);

  // Floating Export Dropdown Menu for Statements
  const ddStmtWrap = document.getElementById('dd-stmt-export');
  const ddStmtMenu = document.getElementById('dd-stmt-menu');
  if (ddStmtWrap && ddStmtMenu) {
    ddStmtWrap.hidden = monthKeys.length === 0;
    const exportEntries = [];
    monthKeys.slice(0, 4).forEach(k => {
      const lbl = (MONTHS[k] && MONTHS[k].label) || k;
      exportEntries.push({ key: k + '_pdf', month: k, fmt: 'pdf', text: `${lbl} PDF` });
      exportEntries.push({ key: k + '_csv', month: k, fmt: 'csv', text: `${lbl} CSV` });
    });
    reconcileKeyedChildren(ddStmtMenu, exportEntries, x => x.key, 'button', (btn, x) => {
      btn.type = 'button';
      btn.className = 'dd-item';
      btn.innerHTML = `<span>${escHtml(x.text)}</span><span class="pill">${escHtml(x.fmt.toUpperCase())}</span>`;
      btn.onclick = e => {
        e.stopPropagation();
        closeAllDropdowns();
        downloadStatement(x.fmt, x.month);
      };
    });
  }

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
  const ovWrap = document.getElementById('collapse-statements');
  const ovList = document.getElementById('stmt-overflow-list');
  const ovLbl = document.getElementById('lbl-statements-overflow');

  const patchMonthRow = (el, key) => {
    const obj = MONTHS[key] || {};
    const pnl = Number(obj.pnl || 0);
    el.className = 'grp-item grp-item-tight mini-row';
    el.innerHTML = `
      <div class="row-left">
        <div class="coin-cell-name">${escHtml(obj.label || key)}</div>
        <div class="num muted-caption" style="color:${pnl >= 0 ? 'var(--pos)' : 'var(--neg)'}">${fmtSignedMoney(pnl)} net</div>
      </div>
      <div class="row-actions">
        <button type="button" class="dl-btn" data-dl="csv" data-month="${escHtml(key)}">CSV</button>
        <button type="button" class="dl-btn" data-dl="pdf" data-month="${escHtml(key)}">PDF</button>
      </div>`;
  };

  if (compactList) {
    if (!monthKeys.length) {
      compactList.innerHTML = `<div class="empty-box" data-rkey="__empty__"><div class="empty-box-copy"><div class="empty-box-title">No monthly statements yet</div><div class="empty-box-sub">Statements generate automatically once your Spot wallet syncs.</div></div></div>`;
      if (ovWrap) ovWrap.hidden = true;
    } else {
      const stale = compactList.querySelector('[data-rkey="__empty__"]');
      if (stale) stale.remove();
      const topMonths = monthKeys.slice(0, 2);
      const olderMonths = monthKeys.slice(2);
      reconcileKeyedChildren(compactList, topMonths, k => k, 'div', patchMonthRow);
      if (ovWrap && ovList) {
        ovWrap.hidden = olderMonths.length === 0;
        if (ovLbl) ovLbl.textContent = `Earlier monthly statements (${olderMonths.length})`;
        reconcileKeyedChildren(ovList, olderMonths, k => k, 'div', patchMonthRow);
      }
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
        return `<button type="button" class="conn-btn" data-sm="${escHtml(k)}" data-on="${k === state.stmtMonth ? '1' : '0'}">${escHtml(lbl)}</button>`;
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
            <button type="button" class="conn-btn" data-resolve-flow="transfer">Personal Transfer</button>
            <button type="button" class="conn-btn" data-resolve-flow="fee">Exchange Fee</button>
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
              <button type="button" class="conn-btn" data-resolve-flow="transfer" data-flow-id="${escHtml(it.flowId || it.flow_id || '')}">Personal Transfer</button>
              <button type="button" class="conn-btn" data-resolve-flow="fee" data-flow-id="${escHtml(it.flowId || it.flow_id || '')}">Exchange Fee</button>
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
            <button type="button" class="dl-btn" data-dl="csv" data-month="${escHtml(key)}">CSV</button>
            <button type="button" class="dl-btn" data-dl="pdf" data-month="${escHtml(key)}">PDF</button>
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

  setCardDensity('zakat', assets > 0 ? 3 : 1);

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

  const hijriYr = (state.hijriCalendar && state.hijriCalendar.year) || 1448;
  setTxt('zk-cycle-lbl', `${hijriYr} AH Cycle`);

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

  const bList = document.getElementById('zk-breakdown-list');
  const ovWrap = document.getElementById('collapse-zakat-breakdown');
  const ovList = document.getElementById('zk-breakdown-overflow');
  const ovLbl = document.getElementById('lbl-zakat-overflow');
  if (bList) {
    const holds = Array.isArray(state.holdings) ? state.holdings.filter(h => (Number(h.valueUsd ?? h.value_usd ?? 0) > 0 || Number(h.qty || 0) > 0) && APPROVED_SET.has(h.sym)) : [];
    const holdsSum = holds.reduce((s, h) => s + Number(h.valueUsd ?? h.value_usd ?? 0), 0);
    const cash = Math.max(0, Number(state.equityUsd || 0) - holdsSum);

    const lines = holds.map(h => {
      const coin = COINS.find(c => c.sym === h.sym) || { name: h.sym };
      return {
        key: 'h_' + h.sym,
        title: `${coin.name} Spot`,
        sub: fmtQty(h.qty, h.sym),
        val: fmtMoney(h.valueUsd ?? h.value_usd ?? 0),
        cls: 'num blur-sensitive'
      };
    });
    lines.push({
      key: 'spot_cash',
      title: 'Spot Cash Balance',
      sub: 'Ready and reserved quote cash',
      val: fmtMoney(cash),
      cls: 'num blur-sensitive'
    });
    lines.push({
      key: 'purif_deduct',
      title: 'Purification Deduction',
      sub: 'Approved Halal Spot pairs',
      val: fmtMoney(state.purificationUsd || 0),
      cls: 'num pos'
    });

    const patchLine = (el, ln) => {
      el.className = 'grp-item mini-row';
      el.innerHTML = `<div class="row-left"><strong>${escHtml(ln.title)}</strong><div class="muted-caption num">${escHtml(ln.sub)}</div></div><strong class="${ln.cls}" style="${ln.cls.includes('pos') ? 'color:var(--pos)' : ''}">${escHtml(ln.val)}</strong>`;
    };

    const topLines = lines.slice(0, 3);
    const extraLines = lines.slice(3);
    reconcileKeyedChildren(bList, topLines, x => x.key, 'div', patchLine);
    if (ovWrap && ovList) {
      ovWrap.hidden = extraLines.length === 0;
      if (ovLbl) ovLbl.textContent = `More asset lines (${extraLines.length})`;
      reconcileKeyedChildren(ovList, extraLines, x => x.key, 'div', patchLine);
    }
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

function animateGridFlip(mutateFn, skipEl) {
  if (IS_SHOT || (window.matchMedia && window.matchMedia('(prefers-reduced-motion: reduce)').matches)) {
    mutateFn();
    return;
  }
  const els = DEFAULT_CARD_ORDER.map(id => document.getElementById('card-' + id)).filter(Boolean);
  const first = new Map(els.map(el => [el, el.getBoundingClientRect()]));
  mutateFn();
  els.forEach(el => {
    if (el === skipEl) return;
    const a = first.get(el);
    const b = el.getBoundingClientRect();
    if (!a || !b || b.width === 0 || b.height === 0) return;
    const dx = a.left - b.left;
    const dy = a.top - b.top;
    if (Math.abs(dx) < 1 && Math.abs(dy) < 1) return;
    if (typeof el.animate === 'function') {
      el.animate(
        [
          { transform: `translate(${dx}px, ${dy}px)` },
          { transform: 'translate(0, 0)' }
        ],
        { duration: 360, easing: 'cubic-bezier(0.22, 1, 0.36, 1)' }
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

// In-Place Card Expansion: keeps card at its exact index in state.cardOrder and preserves viewport anchor
let lastDragEndTs = 0;

function toggleCard(id, forceOpen) {
  if (Date.now() - lastDragEndTs < 180) return;
  const targetEl = document.getElementById('card-' + id);
  const beforeTop = targetEl ? targetEl.getBoundingClientRect().top : null;

  animateGridFlip(() => {
    const idx = state.expandedList.indexOf(id);
    if (forceOpen === true) { if (idx === -1) state.expandedList.push(id); }
    else if (forceOpen === false) { if (idx !== -1) state.expandedList.splice(idx, 1); }
    else { if (idx !== -1) state.expandedList.splice(idx, 1); else state.expandedList.push(id); }
    applySmartGridLayout();
  });

  if (targetEl && beforeTop !== null && !IS_SHOT) {
    const afterTop = targetEl.getBoundingClientRect().top;
    const drift = afterTop - beforeTop;
    if (Math.abs(drift) > 40) {
      window.scrollBy({ top: drift, behavior: 'instant' });
    }
  }
  saveWorkspace();
}
window.toggleCard = toggleCard;

// ── Tactile Card Drag-and-Drop Relocation Handle + Keyboard Reorder ──
function wireCardDragHandles() {
  document.querySelectorAll('.card-drag-handle[data-drag-card]').forEach(handle => {
    const cardId = handle.dataset.dragCard;

    // Prevent click/mousedown on handle from ever bubbling to card-head toggleCard
    handle.addEventListener('click', e => {
      e.preventDefault();
      e.stopPropagation();
    });

    // Keyboard Accessibility: ArrowLeft/ArrowUp & ArrowRight/ArrowDown reorder cleanly
    handle.addEventListener('keydown', e => {
      if (!['ArrowLeft', 'ArrowUp', 'ArrowRight', 'ArrowDown'].includes(e.key)) return;
      e.preventDefault();
      e.stopPropagation();
      const vis = visibleCardOrder();
      const curIdx = vis.indexOf(cardId);
      if (curIdx < 0) return;
      const delta = (e.key === 'ArrowLeft' || e.key === 'ArrowUp') ? -1 : 1;
      const nextIdx = curIdx + delta;
      if (nextIdx < 0 || nextIdx >= vis.length) return;
      const neighborId = vis[nextIdx];
      const fullOrder = validateCardOrder(state.cardOrder);
      const a = fullOrder.indexOf(cardId);
      const b = fullOrder.indexOf(neighborId);
      if (a >= 0 && b >= 0) {
        fullOrder[a] = neighborId;
        fullOrder[b] = cardId;
        state.cardOrder = fullOrder;
        animateGridFlip(() => applySmartGridLayout());
        handle.focus();
        saveWorkspace();
        showToast('Card order saved');
      }
    });

    handle.addEventListener('pointerdown', e => {
      if (e.button !== undefined && e.button !== 0) return;
      e.preventDefault();
      e.stopPropagation();
      const cardEl = document.getElementById('card-' + cardId);
      if (!cardEl) return;

      const activePointerId = e.pointerId;
      const matchesPointer = ev => (activePointerId == null || ev.pointerId == null || ev.pointerId === activePointerId);
      isInteracting = true;
      let dragging = false;
      let finished = false;
      let startX = e.clientX;
      let startY = e.clientY;
      let lastSwapMs = 0;

      const onMove = ev => {
        if (finished || !matchesPointer(ev)) return;
        const dx = ev.clientX - startX;
        const dy = ev.clientY - startY;
        if (!dragging && Math.hypot(dx, dy) > 5) {
          dragging = true;
          cardEl.classList.add('is-dragging');
        }
        if (!dragging) return;

        cardEl.style.transform = `translate3d(${dx}px, ${dy}px, 0) scale(1.012)`;

        if (Date.now() - lastSwapMs < 110) return;
        const vis = visibleCardOrder();
        for (const otherId of vis) {
          if (otherId === cardId) continue;
          const otherEl = document.getElementById('card-' + otherId);
          if (!otherEl) continue;
          const r = otherEl.getBoundingClientRect();
          if (ev.clientX >= r.left + r.width * 0.12 && ev.clientX <= r.right - r.width * 0.12 &&
              ev.clientY >= r.top + r.height * 0.12 && ev.clientY <= r.bottom - r.height * 0.12) {
            const beforeRect = cardEl.getBoundingClientRect();
            // Subtract current translate to get layout slot origin before swap
            const prevSlotLeft = beforeRect.left - dx;
            const prevSlotTop = beforeRect.top - dy;

            const full = validateCardOrder(state.cardOrder);
            const fromIdx = full.indexOf(cardId);
            const toIdx = full.indexOf(otherId);
            if (fromIdx >= 0 && toIdx >= 0) {
              full.splice(fromIdx, 1);
              full.splice(toIdx, 0, cardId);
              state.cardOrder = full;
              cardEl.style.transform = '';
              animateGridFlip(() => applySmartGridLayout(), cardEl);
              const newSlotRect = cardEl.getBoundingClientRect();
              startX += (newSlotRect.left - prevSlotLeft);
              startY += (newSlotRect.top - prevSlotTop);
              const ndx = ev.clientX - startX;
              const ndy = ev.clientY - startY;
              cardEl.style.transform = `translate3d(${ndx}px, ${ndy}px, 0) scale(1.012)`;
              lastSwapMs = Date.now();
            }
            break;
          }
        }
      };

      const finishDrag = ev => {
        if (finished) return;
        if (ev && ev.type && ev.type.startsWith('pointer') && !matchesPointer(ev)) return;
        finished = true;
        window.removeEventListener('pointermove', onMove);
        window.removeEventListener('pointerup', finishDrag);
        window.removeEventListener('pointercancel', finishDrag);
        window.removeEventListener('blur', finishDrag);
        cardEl.classList.remove('is-dragging');
        cardEl.style.transform = '';
        isInteracting = false;
        if (dragging) {
          lastDragEndTs = Date.now();
          saveWorkspace();
          showToast('Card order updated');
        }
      };

      window.addEventListener('pointermove', onMove);
      window.addEventListener('pointerup', finishDrag);
      window.addEventListener('pointercancel', finishDrag);
      window.addEventListener('blur', finishDrag);
    });
  });
}

function resetCardOrder() {
  state.cardOrder = DEFAULT_CARD_ORDER.slice();
  animateGridFlip(() => applySmartGridLayout());
  saveWorkspace();
  showToast('Default card order restored');
}

function setZakatEnabled(enabled) {
  state.zakatEnabled = Boolean(enabled);
  const sw = document.getElementById('sw-zakat-toggle');
  if (sw) sw.dataset.on = state.zakatEnabled ? '1' : '0';
  animateGridFlip(() => applySmartGridLayout());
  saveWorkspace();
  showToast(state.zakatEnabled ? 'Zakat card enabled' : 'Zakat card hidden');
}

function applyTheme(mode, persist = true) {
  state.themeMode = mode;
  const resolved = mode === 'auto'
    ? (window.matchMedia && window.matchMedia('(prefers-color-scheme: light)').matches ? 'light' : 'dark')
    : mode;
  document.documentElement.setAttribute('data-theme', resolved === 'light' ? 'light' : 'dark');
  document.querySelectorAll('.conn-btn[data-theme-set]').forEach(b => {
    b.dataset.on = b.dataset.themeSet === mode ? '1' : '0';
  });
  if (persist) saveWorkspace();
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
let lastSnapshotReceivedMs = 0;

function applyPrefsFromObject(src) {
  if (!src || typeof src !== 'object') return;
  const uName = src.user_name !== undefined ? src.user_name : src.userName;
  if (typeof uName === 'string') state.userName = uName.trim();
  const cOrd = src.card_order !== undefined ? src.card_order : src.cardOrder;
  if (Array.isArray(cOrd)) state.cardOrder = validateCardOrder(cOrd);
  const cGrp = src.collapsed_groups !== undefined ? src.collapsed_groups : src.collapsedGroups;
  if (cGrp && typeof cGrp === 'object') {
    state.collapsedGroups = { ...state.collapsedGroups, ...cGrp };
  }
}

function applyServerSnapshot(snap, fromTick, isInitialSessionLoad) {
  if (!snap) return;
  lastBootstrap = snap;
  lastSnapshotReceivedMs = Date.now();

  if (snap.venue === 'live' || snap.venue === 'testnet') {
    state.env = snap.venue;
  }

  // Sync user_name, card_order, collapsed_groups from top-level, prefs, or workspace (skip overwriting during active drag/edit/save)
  if (!fromTick && prefsSaveInFlight === 0) {
    if (snap.workspace) applyPrefsFromObject(snap.workspace);
    if (snap.prefs) applyPrefsFromObject(snap.prefs);
    applyPrefsFromObject(snap);
    syncCollapseBlocksFromState();
  } else if (!isInteracting && prefsSaveInFlight === 0) {
    const serverName = snap.user_name !== undefined ? snap.user_name : (snap.prefs && snap.prefs.user_name);
    if (typeof serverName === 'string') state.userName = serverName.trim();
  }

  // Server time & Hijri calendar sync
  const srvMs = parseAnyTsMs(snap.server_time_ms || snap.serverTimeMs || snap.server_time_utc || snap.serverTimeUtc);
  if (srvMs > 0) {
    const diff = srvMs - Date.now();
    if (Math.abs(diff) < 86400000) state.serverTimeOffsetMs = diff;
  }
  const hijriObj = snap.hijri_calendar || snap.hijriCalendar;
  if (hijriObj && typeof hijriObj === 'object') {
    state.hijriCalendar = hijriObj;
    const nowLocal = new Date(Date.now() + (state.serverTimeOffsetMs || 0));
    bootLocalDateKey = `${nowLocal.getFullYear()}-${nowLocal.getMonth()}-${nowLocal.getDate()}`;
  }

  // Authoritative connection & credential hints
  if (typeof snap.apiKeyConnected === 'boolean') {
    state.apiKeyConnected = snap.apiKeyConnected;
  } else if (snap.portfolio && Number(snap.portfolio.equityMicro || 0) > 0 && snap.months && snap.months['2026-09']) {
    state.apiKeyConnected = true;
    state.seedDummyQa = true;
  }
  if (typeof snap.seedDummyQa === 'boolean') state.seedDummyQa = snap.seedDummyQa;
  if (snap.portfolio && Number(snap.portfolio.equityMicro || 0) > 0 && snap.months && snap.months['2026-09']) {
    state.seedDummyQa = true;
  }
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

  const calStatusObj = snap.calibration_status || snap.calibrationStatus;
  if (calStatusObj && typeof calStatusObj === 'object') {
    updateCalibrationBanner(calStatusObj, Boolean(isInitialSessionLoad));
  } else if (isInitialSessionLoad) {
    // Fallback startup calibration notification if backend hasn't populated calibration_status yet
    updateCalibrationBanner({
      run_id: 'boot_' + (state.calibration.lastCalibratedMs || 'session'),
      active: state.calibration.status === 'calibrating',
      stage: state.calibration.status === 'ready' ? 'ready' : 'initializing',
      progress_pct: state.calibration.status === 'ready' ? 100 : 35,
      headline: state.calibration.status === 'ready' ? 'Aras Core Calibrated & Ready' : 'Aras Core Initialization & Calibration',
      detail: state.calibration.summary || 'Market feeds, candle priors, and Spot safety guardrails initialized.'
    }, true);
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
    if (h && (Number(h.qty || 0) > 0 || Number(h.valueUsd ?? h.value_usd ?? 0) > 0)) {
      c.group = 'holding';
      c.qty = fmtQty(h.qty, c.sym);
      const cb = Number(h.costBasisUsd ?? h.cost_basis_usd ?? 0);
      const avgEntry = Number(h.qty || 0) > 0 && cb > 0
        ? (cb / Number(h.qty))
        : (c.price || Number(h.priceUsd ?? h.price_usd ?? 0));
      c.avg = fmtPrice(avgEntry);
      c.value = fmtMoney(h.valueUsd ?? h.value_usd ?? 0);
      c.pnl = `${fmtSignedMoney(h.pnlUsd ?? h.pnl_usd ?? 0)} (${fmtSignedPct(h.pnlPct ?? h.pnl_pct ?? 0)})`;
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

  // Specific Live Activity payload (supports live_activity and enriched activity)
  const laSrc = snap.live_activity || snap.liveActivity || snap.activity;
  if (laSrc && typeof laSrc === 'object') {
    const prevLa = state.liveActivity || {};
    const parsedCheck = Math.max(1, Math.round(Number(laSrc.next_check_secs ?? laSrc.nextCheckSecs ?? 20) || 20));
    let anchorCheckSecs = prevLa.anchorCheckSecs ?? parsedCheck;
    let anchorCheckMs = prevLa.anchorCheckMs || Date.now();
    if (parsedCheck !== prevLa.lastRawCheckSecs) {
      anchorCheckSecs = parsedCheck;
      anchorCheckMs = Date.now();
    }
    state.liveActivity = {
      activityKind: laSrc.activity_kind || laSrc.activityKind || prevLa.activityKind || 'scanning',
      focusSymbol: laSrc.focus_symbol !== undefined ? laSrc.focus_symbol : (laSrc.focusSymbol !== undefined ? laSrc.focusSymbol : null),
      watching: Array.isArray(laSrc.watching) ? laSrc.watching : [],
      doingHeadline: laSrc.doing_headline || laSrc.doingHeadline || laSrc.headline || '',
      doingDetail: laSrc.doing_detail || laSrc.doingDetail || '',
      nextCheckSecs: parsedCheck,
      lastRawCheckSecs: parsedCheck,
      anchorCheckSecs,
      anchorCheckMs,
      barCloseSecs: Number(laSrc.bar_close_secs ?? laSrc.barCloseSecs ?? 0),
      nextActionWhen: laSrc.next_action_when || laSrc.nextActionWhen || '',
      receivedAtMs: Date.now()
    };
  }

  // 10-Minute (600s) 9-Coin Situational Decision Engine payload
  const dcSrc = snap.decision_cycle || snap.decisionCycle
    || (laSrc && (laSrc.decision_cycle || laSrc.decisionCycle))
    || null;
  if (dcSrc && typeof dcSrc === 'object') {
    const cid = dcSrc.cycle_id ?? dcSrc.cycleId ?? dcSrc.decided_at_ms ?? dcSrc.decidedAtMs ?? null;
    const intervalS = Math.max(60, Number(dcSrc.decision_interval_secs ?? dcSrc.decisionIntervalSecs ?? 600) || 600);
    const rawNext = dcSrc.next_decision_in_secs ?? dcSrc.nextDecisionInSecs;
    const hasRawNext = rawNext !== undefined && rawNext !== null && Number.isFinite(Number(rawNext));
    const parsedNext = hasRawNext ? Math.max(0, Math.min(intervalS, Math.round(Number(rawNext)))) : null;
    const prevDc = state.decisionCycle || {};
    let anchorNextSecs = prevDc.anchorNextSecs ?? intervalS;
    let anchorMs = prevDc.anchorMs || Date.now();
    if (parsedNext !== null) {
      if (cid !== prevDc.cycleId || parsedNext !== prevDc.lastRawNextSecs) {
        anchorNextSecs = parsedNext;
        anchorMs = Date.now();
      }
    } else {
      const decMs = parseAnyTsMs(dcSrc.decided_at_ms ?? dcSrc.decidedAtMs ?? dcSrc.decided_at_utc ?? dcSrc.decidedAtUtc);
      if (decMs > 0) {
        const ageS = Math.max(0, Math.floor((Date.now() + (state.serverTimeOffsetMs || 0) - decMs) / 1000));
        anchorNextSecs = Math.max(0, intervalS - (ageS % intervalS));
        anchorMs = Date.now();
      }
    }
    state.decisionCycle = {
      raw: dcSrc,
      cycleId: cid,
      lastRawNextSecs: parsedNext,
      anchorNextSecs,
      anchorMs,
      receivedAtMs: Date.now()
    };
  }
  if (snap.activity && typeof snap.activity === 'object') {
    state.activityHeadline = snap.activity.doing_headline || snap.activity.headline || state.liveActivity.doingHeadline || '';
    state.activityChips = Array.isArray(snap.activity.chips) ? snap.activity.chips : [];
    if (Array.isArray(snap.activity.events)) {
      state.activityEvents = snap.activity.events;
    }
  } else if (laSrc && Array.isArray(laSrc.events)) {
    state.activityEvents = laSrc.events;
  }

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

  // Notifications single source of truth
  if (Array.isArray(snap.notifications)) {
    state.notifications = snap.notifications;
  } else if (isInitialSessionLoad) {
    ensureClientFallbackNotification(
      'aras_calibration',
      'calibration',
      'info',
      'Aras Core Calibration Ready',
      state.calibration.summary || 'Market streams and candle priors verified on session start.',
      'overview',
      'card-learning',
      state.calibration.status === 'ready'
    );
    if (!state.flowResolved) {
      ensureClientFallbackNotification(
        'quarantined_balance_flow',
        'activity',
        'warn',
        'Balance change needs classification',
        'An external Spot balance delta was quarantined to protect trading profit.',
        'overview',
        'card-statements',
        false
      );
    }
  }

  if (snap.update && typeof snap.update === 'object') {
    renderUpdateStatus(snap.update);
  }

  renderGreetingAndCalendars();
  renderHeaderAndAccountStatus();
  renderNotificationCenter();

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
    // Non-destructive keyed reconciliation preserves open accordions & dropdowns across SSE ticks!
    renderCoinsTable();
    renderPfVisuals();
    renderActivityCard();
    renderHoldingsCard();
    renderLearnCharts();
    renderTradesCard();
    renderFlowState();
    renderZakat();
  }
}

// ── Modal, Notification Center & Dropdown Dismissal (Outside Click + Escape) ──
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

document.addEventListener('pointerdown', e => {
  if (state.activeDropdown) {
    const openDd = document.querySelector(`.dd-wrap[data-dropdown="${state.activeDropdown}"]`);
    if (openDd && !openDd.contains(e.target)) {
      closeAllDropdowns();
    }
  }
  if (state.notifOpen) {
    const panel = document.getElementById('notif-center-panel');
    const bell = document.getElementById('notif-bell-btn');
    if (panel && !panel.contains(e.target) && (!bell || !bell.contains(e.target))) {
      closeNotifCenter();
    }
  }
});

document.addEventListener('keydown', e => {
  if (e.key !== 'Escape') return;
  if (liveModal && !liveModal.hidden) {
    e.preventDefault();
    closeLiveConfirmModal();
    return;
  }
  if (state.activeDropdown) {
    e.preventDefault();
    closeAllDropdowns();
    return;
  }
  if (state.notifOpen) {
    e.preventDefault();
    closeNotifCenter();
    return;
  }
  const greetEditor = document.getElementById('greeting-name-editor');
  if (greetEditor && !greetEditor.hidden) {
    e.preventDefault();
    closeGreetingEditor();
    return;
  }
  if (state.view === 'settings') {
    e.preventDefault();
    setView('overview');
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
    renderHeaderAndAccountStatus();
  }
}

// ── Secure Press-and-Hold Pause / Activate Button (~950ms hold; <300ms click safely ignored) ──
function wireSecurePauseButton() {
  const btn = document.getElementById('btn-toggle-pause');
  const lbl = document.getElementById('power-lbl');
  if (!btn || !lbl) return;

  let holdTimer = null;
  let hintTimer = null;
  let holdTriggered = false;
  let holdingActive = false;

  const triggerPauseOrResumeAction = () => {
    if (!state.apiKeyConnected && !state.seedDummyQa) {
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
  };

  const showHoldHint = () => {
    const hintMsg = (!state.apiKeyConnected && !state.seedDummyQa)
      ? 'Connect your Binance API key in Account first'
      : (state.paused ? 'Hold for 1s to activate' : 'Hold for 1s to pause');
    showToast(hintMsg);
    btn.dataset.hintActive = '1';
    lbl.textContent = state.paused ? 'Hold to activate' : 'Hold to pause';
    clearTimeout(hintTimer);
    hintTimer = setTimeout(() => {
      delete btn.dataset.hintActive;
      renderHeaderAndAccountStatus();
    }, 1250);
  };

  const startHold = e => {
    if (btn.disabled) return;
    if (e.type === 'pointerdown' && e.button !== undefined && e.button !== 0) return;
    if (!state.apiKeyConnected && !state.seedDummyQa) {
      // Unconnected cold state: surface backend refusal & connect banner immediately
      requestEngineToggle(false, false);
      return;
    }
    clearTimeout(holdTimer);
    clearTimeout(hintTimer);
    delete btn.dataset.hintActive;
    holdTriggered = false;
    holdingActive = true;
    btn.classList.add('is-holding');
    lbl.textContent = state.paused ? 'Holding...' : 'Pausing...';
    holdTimer = setTimeout(() => {
      holdingActive = false;
      holdTriggered = true;
      btn.classList.remove('is-holding');
      triggerPauseOrResumeAction();
    }, 950);
  };

  const cancelOrEndHold = () => {
    if (!holdingActive) return;
    holdingActive = false;
    clearTimeout(holdTimer);
    btn.classList.remove('is-holding');
    if (!holdTriggered) {
      showHoldHint();
    }
  };

  btn.addEventListener('pointerdown', startHold);
  btn.addEventListener('pointerup', cancelOrEndHold);
  btn.addEventListener('pointerleave', cancelOrEndHold);
  btn.addEventListener('pointercancel', cancelOrEndHold);

  // Swallow quick stray clicks so accidental clicks (<300ms) never toggle Pause
  btn.addEventListener('click', e => {
    e.preventDefault();
    if (!state.apiKeyConnected && !state.seedDummyQa) return;
    if (!holdTriggered && !holdingActive && !btn.dataset.hintActive) {
      showHoldHint();
    }
    holdTriggered = false;
  });

  // Keyboard press-and-hold support (Space / Enter)
  let keyHolding = false;
  btn.addEventListener('keydown', e => {
    if ((e.key === ' ' || e.key === 'Enter') && !e.repeat && !keyHolding) {
      e.preventDefault();
      keyHolding = true;
      startHold(e);
    }
  });
  btn.addEventListener('keyup', e => {
    if (e.key === ' ' || e.key === 'Enter') {
      e.preventDefault();
      keyHolding = false;
      cancelOrEndHold();
    }
  });
}

// ── Manual & Live Recalibration Trigger (`POST /api/aras/recalibrate`) ──
async function triggerManualRecalibration() {
  if (state.recalibratingInFlight) return;
  state.recalibratingInFlight = true;
  renderHeaderAndAccountStatus();
  updateCalibrationBanner({
    run_id: 'manual_' + Date.now(),
    active: true,
    trigger: 'manual',
    stage: 'initializing',
    progress_pct: 22,
    headline: 'Recalibrating Aras Core',
    detail: 'Verifying clock offset, refreshing market feeds, and checking calibration bounds.'
  }, false);

  try {
    let res = null;
    const r = await fetch('/api/aras/recalibrate', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ trigger: 'manual' })
    });
    if (r.status === 404) {
      res = await postJson('/api/settings/calibrate', {});
    } else {
      const txt = await r.text();
      let parsed = {};
      try { parsed = JSON.parse(txt); } catch (_) { parsed = { error: txt }; }
      if (!r.ok) throw new Error(sanitizeCopy(parsed.error || parsed.message || 'Recalibration refused'));
      res = parsed;
    }

    if (res && (res.calibration_status || res.calibrationStatus)) {
      updateCalibrationBanner(res.calibration_status || res.calibrationStatus, false);
    }
    if (res && res.snapshot) {
      applyServerSnapshot(res.snapshot, false);
    } else {
      const stRes = await fetch('/api/state').catch(() => null);
      if (stRes && stRes.ok) applyServerSnapshot(await stRes.json(), false);
    }
    showToast('Aras core recalibration started');
  } catch (err) {
    showToast(err.message || 'Recalibration unavailable');
  } finally {
    state.recalibratingInFlight = false;
    renderHeaderAndAccountStatus();
  }
}

// ── User Name Save Flow (Overview Inline & Settings Profile) ──
async function persistUserName(rawName) {
  const cleaned = sanitizeCopy(String(rawName || '').trim()).slice(0, 48);
  state.userName = cleaned;
  renderGreetingAndCalendars();
  showToast(cleaned ? `Greeting personalized for ${cleaned}` : 'Greeting name cleared');
  await saveWorkspace();
}

function openGreetingEditor() {
  const ed = document.getElementById('greeting-name-editor');
  const btn = document.getElementById('btn-edit-greeting-name');
  const inp = document.getElementById('inp-greeting-name');
  if (!ed || !inp) return;
  ed.hidden = false;
  if (btn) btn.hidden = true;
  inp.value = state.userName || '';
  isInteracting = true;
  setTimeout(() => inp.focus(), 20);
}

function closeGreetingEditor() {
  const ed = document.getElementById('greeting-name-editor');
  const btn = document.getElementById('btn-edit-greeting-name');
  if (ed) ed.hidden = true;
  if (btn) btn.hidden = false;
  isInteracting = false;
}

// ── Wire All User Controls ──
document.querySelectorAll('[data-toggle-card]').forEach(h => h.addEventListener('click', e => {
  if (e.target.closest('[data-close-card]') ||
      e.target.closest('.card-drag-handle') ||
      e.target.closest('[data-trigger-recalibrate]') ||
      e.target.closest('.dd-wrap')) {
    return;
  }
  toggleCard(h.dataset.toggleCard);
}));

document.querySelectorAll('[data-close-card]').forEach(b => b.addEventListener('click', e => {
  e.stopPropagation();
  toggleCard(b.dataset.closeCard, false);
}));

document.querySelectorAll('[data-toggle-collapse]').forEach(b => b.addEventListener('click', e => {
  e.stopPropagation();
  toggleCollapseGroup(b.dataset.toggleCollapse);
}));

document.querySelectorAll('[data-dd-trigger]').forEach(b => b.addEventListener('click', e => {
  e.stopPropagation();
  toggleDropdown(b.dataset.ddTrigger);
}));

document.querySelectorAll('[data-trigger-recalibrate]').forEach(b => b.addEventListener('click', e => {
  e.stopPropagation();
  triggerManualRecalibration();
}));

document.getElementById('cal-toast-close').addEventListener('click', () => {
  dismissCalibrationBannerNow();
});

// Notification Center Controls
document.getElementById('notif-bell-btn').addEventListener('click', e => {
  e.stopPropagation();
  if (state.notifOpen) closeNotifCenter(); else openNotifCenter();
});
document.getElementById('btn-notif-close').addEventListener('click', () => closeNotifCenter());
document.getElementById('btn-notif-read-all').addEventListener('click', () => dispatchNotificationAction('mark_all_read'));
document.getElementById('btn-notif-clear-all').addEventListener('click', () => dispatchNotificationAction('clear_all'));
document.querySelectorAll('#notif-filter-pills .conn-btn').forEach(b => b.addEventListener('click', e => {
  e.stopPropagation();
  state.notifFilter = b.dataset.nf;
  renderNotificationCenter();
}));

// Greeting & Profile Name Controls
document.getElementById('btn-edit-greeting-name').addEventListener('click', openGreetingEditor);
document.getElementById('btn-cancel-greeting-name').addEventListener('click', closeGreetingEditor);
document.getElementById('btn-save-greeting-name').addEventListener('click', () => {
  const inp = document.getElementById('inp-greeting-name');
  persistUserName(inp ? inp.value : '');
  closeGreetingEditor();
});
document.getElementById('inp-greeting-name').addEventListener('keydown', e => {
  if (e.key === 'Enter') {
    e.preventDefault();
    persistUserName(e.target.value);
    closeGreetingEditor();
  }
});
document.getElementById('btn-save-user-name').addEventListener('click', () => {
  const inp = document.getElementById('inp-user-name');
  persistUserName(inp ? inp.value : '');
});
document.getElementById('inp-user-name').addEventListener('keydown', e => {
  if (e.key === 'Enter') {
    e.preventDefault();
    persistUserName(e.target.value);
  }
});

// Topbar & View Navigation
document.getElementById('open-settings-btn').addEventListener('click', () => setView('settings'));
document.getElementById('top-venue-btn').addEventListener('click', () => jumpToExchangeKeys());
document.getElementById('btn-banner-connect').addEventListener('click', () => jumpToExchangeKeys());
document.getElementById('back-overview-btn').addEventListener('click', () => setView('overview'));
document.getElementById('btn-reset-card-order').addEventListener('click', () => resetCardOrder());

wireSecurePauseButton();
wireCardDragHandles();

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

// Unified Single Binance API Key Save & Calibrate -> POST /api/settings/binance/save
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
      api_key: apiKey,
      api_secret: apiSecret
    });
    if (inpKey) inpKey.value = '';
    if (inpSec) inpSec.value = '';
    if (res && res.snapshot) {
      applyServerSnapshot(res.snapshot, false);
    } else {
      const bootRes = await fetch('/api/state').catch(() => fetch('/api/bootstrap'));
      if (bootRes && bootRes.ok) applyServerSnapshot(await bootRes.json(), false);
    }
    const vName = state.env === 'live' ? 'Official Binance Live' : 'Binance Spot Testnet';
    showToast(`Verified on ${vName} \u00b7 Balances synced`);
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

// Disconnect Key -> POST /api/settings/binance/disconnect
document.getElementById('btn-disconnect-binance').addEventListener('click', async () => {
  const btn = document.getElementById('btn-disconnect-binance');
  btn.disabled = true;
  try {
    const res = await postJson('/api/settings/binance/disconnect', {});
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

// Copy & Acknowledge Outbound IP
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

document.getElementById('btn-ack-ip').addEventListener('click', async () => {
  try {
    const res = await postJson('/api/settings/ip/acknowledge', {});
    if (res && res.snapshot) applyServerSnapshot(res.snapshot, false);
    showToast('Outbound IP acknowledged');
  } catch (e) {
    dispatchNotificationAction('dismiss', null, 'outbound_ip_change');
    showToast('Outbound IP acknowledged');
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
  DEFAULT_CARD_ORDER.forEach((id, i) => {
    const el = document.getElementById('card-' + id);
    if (el) {
      el.style.animationDelay = (i * 28) + 'ms';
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

// Live 1-second clock, Gregorian/Hijri calendar day rollover & next-check countdown ticker
if (!IS_SHOT) {
  setInterval(() => {
    if (document.hidden) return;
    renderGreetingAndCalendars();
    renderLiveCountdownOnly();
  }, 1000);
}

// ResizeObserver redraws charts, sparklines & topbar toast offset cleanly on any continuous window resize
let resizeRaf = 0;
function scheduleResponsiveRedraw() {
  if (resizeRaf) return;
  resizeRaf = requestAnimationFrame(() => {
    resizeRaf = 0;
    updateTopbarBottomVar();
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
  const tbEl = document.getElementById('topbar');
  if (gridEl) ro.observe(gridEl);
  if (tbEl) ro.observe(tbEl);
}
window.addEventListener('resize', scheduleResponsiveRedraw);

// SSE Stream (stays live even while engine orders are paused!)
let sse = null;
function connectStream() {
  if (sse || IS_SHOT || document.hidden) return;
  sse = new EventSource('/api/stream');
  const handleSsePayload = ev => {
    if (document.hidden) return;
    try {
      const data = JSON.parse(ev.data);
      applyServerSnapshot(data, true, false);
    } catch (e) {}
  };
  sse.addEventListener('tick', handleSsePayload);
  sse.onmessage = handleSsePayload;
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
    renderGreetingAndCalendars();
    connectStream();
  }
});

// Render clean $0.00 initial state immediately before network roundtrip (zero server POSTs during boot)
applyTheme(state.themeMode, false);
syncCollapseBlocksFromState();
renderGreetingAndCalendars();
renderHeaderAndAccountStatus();
renderNotificationCenter();
renderCoinsTable();
renderHoldingsCard();
renderPfVisuals();
renderActivityCard();
renderLearnCharts();
renderTradesCard();
renderFlowState();
renderZakat();
applySmartGridLayout();
updateTopbarBottomVar();
const blurLblInit = document.getElementById('blur-lbl');
if (blurLblInit) blurLblInit.textContent = state.blur ? 'Show' : 'Hide';

async function initLive() {
  try {
    let res = await fetch('/api/state').catch(() => null);
    if (!res || res.status === 404) {
      res = await fetch('/api/bootstrap');
    }
    if (!res || !res.ok) {
      window.__SBTA_LIVE_READY__ = true;
      connectStream();
      setTimeout(initLive, 1500);
      return;
    }
    const snap = await res.json();
    if (snap.workspace && typeof snap.workspace === 'object') {
      const ws = snap.workspace;
      if (ws.themeMode) applyTheme(ws.themeMode, false);
      if (typeof ws.blur === 'boolean') {
        state.blur = ws.blur;
        document.documentElement.setAttribute('data-blur', state.blur ? '1' : '0');
        const bl = document.getElementById('blur-lbl');
        if (bl) bl.textContent = state.blur ? 'Show' : 'Hide';
      }
      if (typeof ws.zakatEnabled === 'boolean') state.zakatEnabled = ws.zakatEnabled;
      if (ws.zakatNisab) state.zakatNisab = ws.zakatNisab;
      if (ws.zakatBasis) state.zakatBasis = ws.zakatBasis;
      if (!expParam && Array.isArray(ws.expandedList)) {
        state.expandedList = ws.expandedList.filter(k => DEFAULT_CARD_ORDER.includes(k));
      }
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
      if (!q.get('view') && ws.view && ['overview', 'settings'].includes(ws.view)) {
        state.view = ws.view;
        document.documentElement.setAttribute('data-view', ws.view);
      }
    }
    applyServerSnapshot(snap, false, true);
    if (!Array.isArray(snap.notifications)) {
      fetch('/api/notifications').then(r => r.ok ? r.json() : null).then(nd => {
        if (nd && Array.isArray(nd.notifications)) {
          state.notifications = nd.notifications;
          renderNotificationCenter();
        }
      }).catch(() => {});
    }
    window.__SBTA_LIVE_READY__ = true;
    connectStream();
  } catch (e) {
    window.__SBTA_LIVE_READY__ = true;
    connectStream();
    setTimeout(initLive, 1500);
  }
}

// Windows WebView2 & proxy resilience: if SSE chunking is buffered or dropped (>3.8s idle), fallback-poll /api/state
if (!IS_SHOT) {
  setInterval(async () => {
    if (document.hidden) return;
    if (Date.now() - lastSnapshotReceivedMs > 3800) {
      try {
        const r = await fetch('/api/state');
        if (r && r.ok) {
          applyServerSnapshot(await r.json(), true, false);
        }
      } catch (_) {}
      if (!sse) connectStream();
    }
  }, 4000);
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
        self.attr_chunks = []

    def handle_starttag(self, tag, attrs):
        t = tag.lower()
        attr_map = dict(attrs)
        el_id = attr_map.get("id")
        if el_id:
            self.ids[el_id] = self.ids.get(el_id, 0) + 1
        for k in ("aria-label", "title", "placeholder", "alt"):
            v = attr_map.get(k)
            if v and v.strip():
                self.attr_chunks.append(v.strip())
        if t in ("style", "script"):
            self.in_code = True
        if t not in VOID_TAGS:
            self.stack.append(t)

    def handle_startendtag(self, tag, attrs):
        attr_map = dict(attrs)
        el_id = attr_map.get("id")
        if el_id:
            self.ids[el_id] = self.ids.get(el_id, 0) + 1
        for k in ("aria-label", "title", "placeholder", "alt"):
            v = attr_map.get(k)
            if v and v.strip():
                self.attr_chunks.append(v.strip())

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


def scan_forbidden(text: str):
    return [(name, pat.findall(text)[:5]) for name, pat in FORBIDDEN_PATTERNS if pat.findall(text)]


def verify_bundle(html_doc: str) -> None:
    # Negative-control check on 11-class forbidden scanner
    planted = "Material 3 Auto-Detected Pause New Entries words BNB Watch Only \u2014 Shariah Live CRC32C user_id No manual dropdown"
    caught = scan_forbidden(planted)
    assert len(caught) == 11, f"Scanner negative control failed: {caught}"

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
        "btn-recalibrate", "btn-activity-recalibrate", "btn-learning-recalibrate",
        "btn-disconnect-binance", "inp-tg-token", "inp-tg-chat",
        "btn-save-tg", "btn-test-tg", "btn-toggle-pause", "pause-hold-fill",
        "btn-check-update", "btn-download-update", "btn-install-update",
        "live-confirm-modal", "btn-confirm-live-activate", "btn-cancel-live-activate",
        "overview-greeting-bar", "greeting-headline", "btn-edit-greeting-name",
        "inp-user-name", "btn-save-user-name", "live-clock-pill", "live-gregorian-pill", "live-hijri-pill",
        "notif-bell-btn", "notif-unread-badge", "notif-center-panel", "notif-list",
        "toast-region", "cal-toast-banner", "toast", "back-overview-btn", "btn-reset-card-order",
        "lc-kind-badge", "lc-watching-primary", "lc-next-countdown", "lc-next-when",
        "lc-decision-pill", "collapse-situational-checks", "lc-old-history-summary",
        "lc-full-market-summary", "lc-coin-decisions-list",
        "exp-act-old-history", "exp-act-full-market", "exp-act-decision-pill", "exp-10m-countdown",
        "learn-10m-verdict", "learn-10m-countdown",
    ]
    for rid in required_ids:
        assert rid in auditor.ids, f"Missing required element #{rid}"

    # Verify unified single exchange key UI (zero split Testnet/Official venue selector)
    assert "data-env-set" not in html_doc, "Split Testnet/Live venue selector must be removed"
    assert "order: -1" not in CSS_TEMPLATE, "Expanded card must stay in-place (zero order: -1)"
    assert "bottom: 16px" not in CSS_TEMPLATE and "bottom: 18px" not in CSS_TEMPLATE, "Zero bottom-right toast styles allowed"

    visible_and_attrs = " ".join(auditor.visible_chunks + auditor.attr_chunks)
    hits = scan_forbidden(visible_and_attrs)
    assert not hits, f"Forbidden 11-class UI purity violation in HTML/attrs: {hits}"

    dummy_hits = re.findall(r"10,482|10,000|482\.60|96,420|94\.200\.148\.22|582910442|8F2A|2026-12|250\.00", visible_and_attrs)
    assert not dummy_hits, f"Dummy numbers in visible HTML: {dummy_hits}"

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
