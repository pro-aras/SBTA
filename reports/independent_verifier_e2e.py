#!/usr/bin/env python3
"""SBTA V2 — Independent End-to-End 15-Requirement Verifier.

Owned by @verifier. Never modifies crates/** or tools/**.
Runs all 15 user & architectural verification suites with built-in negative controls
against a real compiled `sbta_v2` backend + real headless Chromium via RFC-6455 CDP
across 390px, 768px, 960px, 1280px, and 1440px in BOTH Dark and Light modes.
"""

import argparse
import base64
import hashlib
import io
import json
import math
import os
import re
import shutil
import socket
import struct
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request
from pathlib import Path
from PIL import Image, ImageStat

REPO = Path(__file__).resolve().parents[1]
IMPROVING_DOC = REPO.parent / "IMPROVING_ARAS_INTELLIGENCE_CORE.md"
REPORT_DIR = REPO / "reports"
JSON_REPORT = REPORT_DIR / "independent_verifier_report.json"
MD_REPORT = REPORT_DIR / "INDEPENDENT_VERIFIER_REPORT.md"
BRAIN_DIR = Path(os.environ.get("SBTA_VERIFIER_FRAMES_DIR", str(REPO / "reports" / "verifier-frames")))

CHROME = "/usr/bin/google-chrome"
PORT_POP = 18821
PORT_SPARSE = 18822
PORT_LIVE_OBS = 18823
CDP_PORT = 19421

APPROVED_HALAL_SET = {"BTC", "PAXG", "ETH", "SOL", "LINK", "AVAX", "LTC", "ADA", "NEAR"}
EXPECTED_CARDS = ["portfolio", "activity", "holdings", "coins", "learning", "trades", "statements", "zakat"]
EXPECTED_ACTIVITY_KINDS = [
    "calibrating", "scanning", "holding", "entry_ready", "trade_buy",
    "trade_sell", "learning", "reconciling", "paused", "shield",
]

FORBIDDEN_PATTERNS = [
    ("m3_label_leak", re.compile(r"Material\s*3|\bM3\b|\bExpressive\b|Apple\s+HIG", re.IGNORECASE)),
    ("auto_detected_parrot", re.compile(r"Auto[\s-]Detected", re.IGNORECASE)),
    ("pause_new_entries", re.compile(r"Pause\s+New\s+Entries", re.IGNORECASE)),
    ("fake_language_labels", re.compile(r"\b(words|concepts|thoughts|meanings)\b", re.IGNORECASE)),
    ("unapproved_coins", re.compile(r"\b(BNB|SUI|XPL|Plasma)\b", re.IGNORECASE)),
    ("watch_only_excluded", re.compile(r"Watch[\s-]Only|\bExcluded\b|\bAMBER\b|233\s+audited", re.IGNORECASE)),
    ("em_dash", re.compile(r"\u2014")),
    ("legacy_brand", re.compile(r"Shariah\s+Live|Shariah\s+Duet", re.IGNORECASE)),
    ("plumbing", re.compile(
        r"CRC32C|OU-Kalman|Laplace-RLS|\bBrier\b|\bECE\b|SQLite|Redis|Postgres|WebKitGTK|"
        r"127\.0\.0\.1|200\s+OK|-2015|\bbps\b|GGUF|safetensors",
        re.IGNORECASE,
    )),
    ("snake_case", re.compile(r"\b[a-z]{2,}_[a-z0-9_]{2,}\b")),
    ("manual_dropdown_parrot", re.compile(r"No\s+manual\s+dropdown|Only\s+the\s+three\s+essentials|3s\s+pulse", re.IGNORECASE)),
]


def scan_text(text: str):
    return [(name, pat.findall(text)[:5]) for name, pat in FORBIDDEN_PATTERNS if pat.findall(text)]


# ---------------------------------------------------------------------------
# Color & WCAG Contrast Math (with Alpha Compositing)
# ---------------------------------------------------------------------------

def srgb_channel_to_linear(c255: float) -> float:
    c = max(0.0, min(1.0, c255 / 255.0))
    return c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4


def relative_luminance(rgb) -> float:
    r, g, b = rgb[0], rgb[1], rgb[2]
    return (
        0.2126 * srgb_channel_to_linear(r)
        + 0.7152 * srgb_channel_to_linear(g)
        + 0.0722 * srgb_channel_to_linear(b)
    )


def contrast_ratio(rgb1, rgb2) -> float:
    l1 = relative_luminance(rgb1)
    l2 = relative_luminance(rgb2)
    hi, lo = (l1, l2) if l1 >= l2 else (l2, l1)
    return (hi + 0.05) / (lo + 0.05)


def composite_over(fg_rgba, bg_rgb):
    """Composite fg (r,g,b,a in 0..1) over opaque bg (r,g,b in 0..255)."""
    a = max(0.0, min(1.0, fg_rgba[3]))
    return (
        fg_rgba[0] * a + bg_rgb[0] * (1.0 - a),
        fg_rgba[1] * a + bg_rgb[1] * (1.0 - a),
        fg_rgba[2] * a + bg_rgb[2] * (1.0 - a),
    )


def parse_css_color(raw: str):
    if not raw:
        return None
    s = raw.strip().lower()
    if s in ("transparent", "none", "initial", "inherit"):
        return (0.0, 0.0, 0.0, 0.0)
    if s.startswith("#"):
        h = s[1:]
        if len(h) == 3:
            return (int(h[0] * 2, 16), int(h[1] * 2, 16), int(h[2] * 2, 16), 1.0)
        if len(h) == 6:
            return (int(h[0:2], 16), int(h[2:4], 16), int(h[4:6], 16), 1.0)
        if len(h) == 8:
            return (int(h[0:2], 16), int(h[2:4], 16), int(h[4:6], 16), int(h[6:8], 16) / 255.0)
    if s.startswith("color(srgb"):
        inner = s[len("color(srgb"):].rstrip(")").strip()
        if "/" in inner:
            cpart, apart = inner.split("/", 1)
            alpha = float(apart.strip().rstrip("%")) / (100.0 if "%" in apart else 1.0)
        else:
            cpart, alpha = inner, 1.0
        vals = [float(x) * 255.0 for x in cpart.split() if x]
        if len(vals) >= 3:
            return (vals[0], vals[1], vals[2], alpha)
    m = re.match(r"rgba?\(([^)]+)\)", s)
    if m:
        inner = m.group(1).strip()
        if "/" in inner:
            cpart, apart = inner.split("/", 1)
            parts = [p.strip() for p in re.split(r"[\s,]+", cpart.strip()) if p.strip()]
            a_str = apart.strip()
            alpha = float(a_str.rstrip("%")) / (100.0 if "%" in a_str else 1.0)
        else:
            parts = [p.strip() for p in re.split(r"[\s,]+", inner) if p.strip()]
            alpha = 1.0
            if len(parts) >= 4:
                a_str = parts[3]
                alpha = float(a_str.rstrip("%")) / (100.0 if "%" in a_str else 1.0)
        if len(parts) >= 3:
            rgb = []
            for p in parts[:3]:
                if p.endswith("%"):
                    rgb.append(float(p[:-1]) * 2.55)
                else:
                    rgb.append(float(p))
            return (rgb[0], rgb[1], rgb[2], alpha)
    return None


# ---------------------------------------------------------------------------
# Geometry & Negative-Controlled Audit Helpers
# ---------------------------------------------------------------------------

def detect_box_overlaps(boxes, min_overlap_px: float = 1.5):
    """boxes: list of dicts {id, left, top, right, bottom}."""
    overlaps = []
    for i in range(len(boxes)):
        a = boxes[i]
        for j in range(i + 1, len(boxes)):
            b = boxes[j]
            ix = min(a["right"], b["right"]) - max(a["left"], b["left"])
            iy = min(a["bottom"], b["bottom"]) - max(a["top"], b["top"])
            if ix > min_overlap_px and iy > min_overlap_px:
                overlaps.append((a["id"], b["id"], round(ix, 1), round(iy, 1)))
    return overlaps


def verify_inplace_slot(initial_ids, after_cards, expanded_id: str):
    """Asserts expanded_id stayed at its exact index in initial_ids (never jumped to 0)."""
    after_ids = [c["id"] for c in after_cards]
    if expanded_id not in initial_ids or expanded_id not in after_ids:
        return False, f"{expanded_id} missing from card list ({after_ids})"
    idx_before = initial_ids.index(expanded_id)
    idx_after = after_ids.index(expanded_id)
    if idx_before != idx_after:
        return False, f"Card '{expanded_id}' jumped slot {idx_before} -> {idx_after} (order={after_ids})"
    if after_ids != initial_ids:
        return False, f"Sibling card order mutated on expand: {initial_ids} -> {after_ids}"
    return True, f"Card '{expanded_id}' stayed in-place at index {idx_after}/{len(after_ids)-1}"


def detect_card_dead_voids(card_metrics, max_void_px: float = 70.0):
    """card_metrics: list of dicts {id, height, padBottom, contentSpanBottom, deadVoidPx}."""
    bad = []
    for c in card_metrics:
        if c["deadVoidPx"] > max_void_px:
            bad.append((c["id"], round(c["deadVoidPx"], 1), round(c["height"], 1)))
    return bad


def check_toast_top_center(rect, viewport_w: int, tol_px: float = 4.0):
    """rect: {left, top, width, height}."""
    if not rect or rect.get("width", 0) <= 0:
        return False, "Toast not visible or zero width"
    center_x = rect["left"] + rect["width"] / 2.0
    delta_x = abs(center_x - (viewport_w / 2.0))
    top_ok = 0 <= rect["top"] <= 165
    ok = delta_x <= tol_px and top_ok
    return ok, f"center_x={center_x:.1f} vs vp/2={viewport_w/2.0:.1f} (|dx|={delta_x:.2f}px, top={rect['top']:.1f}px, w={rect['width']:.1f}px)"


def validate_decision_cycle_payload(dc: dict):
    """Validates 10-minute (600s) 9-coin HOLD/BUY/SELL decision_cycle payload."""
    if not isinstance(dc, dict) or not dc:
        return False, "decision_cycle missing or not an object"
    interval = dc.get("decision_interval_secs") if "decision_interval_secs" in dc else dc.get("decisionIntervalSecs")
    if interval != 600:
        return False, f"decision_interval_secs={interval} != 600"
    next_in = dc.get("next_decision_in_secs") if "next_decision_in_secs" in dc else dc.get("nextDecisionInSecs")
    if not isinstance(next_in, (int, float)) or not (0 <= next_in <= 605):
        return False, f"next_decision_in_secs={next_in} out of [0, 605]"
    p_dec = str(dc.get("portfolio_decision") or dc.get("portfolioDecision") or "").upper()
    if p_dec not in ("HOLD", "BUY", "SELL"):
        return False, f"invalid portfolio_decision='{p_dec}'"
    old_h = str(dc.get("old_history_summary") or dc.get("oldHistorySummary") or "").strip()
    full_m = str(dc.get("full_market_summary") or dc.get("fullMarketSummary") or "").strip()
    cur_s = str(dc.get("current_situation_summary") or dc.get("currentSituationSummary") or "").strip()
    if len(old_h) < 12 or len(full_m) < 12 or len(cur_s) < 12:
        return False, f"empty/short summaries: old={len(old_h)}, market={len(full_m)}, cur={len(cur_s)}"

    c_list = dc.get("coin_decisions") if "coin_decisions" in dc else dc.get("coinDecisions")
    if not isinstance(c_list, list) or len(c_list) != 9:
        return False, f"coin_decisions count={len(c_list) if isinstance(c_list, list) else 'none'} != 9"

    seen_syms = set()
    purity_chunks = [old_h, full_m, cur_s]
    for item in c_list:
        if not isinstance(item, dict):
            return False, "non-dict item in coin_decisions"
        sym = str(item.get("symbol") or "").upper().replace("USDT", "")
        seen_syms.add(sym)
        c_dec = str(item.get("decision") or "").upper()
        if c_dec not in ("HOLD", "BUY", "SELL"):
            return False, f"{sym} invalid decision='{c_dec}'"
        oh_note = str(item.get("old_history_note") or item.get("oldHistoryNote") or "").strip()
        mf_note = str(item.get("market_flow_note") or item.get("marketFlowNote") or "").strip()
        reason = str(item.get("reason") or "").strip()
        rd = item.get("readiness_pct") if "readiness_pct" in item else item.get("readinessPct")
        if len(oh_note) < 6 or len(mf_note) < 6 or len(reason) < 6 or not isinstance(rd, (int, float)):
            return False, f"{sym} incomplete notes/readiness (oh={len(oh_note)}, mf={len(mf_note)}, r={len(reason)}, rd={rd})"
        purity_chunks.extend([oh_note, mf_note, reason, str(item.get("sub_status") or item.get("subStatus") or "")])

    if seen_syms != APPROVED_HALAL_SET:
        return False, f"coin_decisions symbols={sorted(seen_syms)} != {sorted(APPROVED_HALAL_SET)}"

    leaks = scan_text(" ".join(purity_chunks))
    if leaks:
        return False, f"purity leaks in decision_cycle copy: {leaks}"

    return True, f"cycle={dc.get('cycle_id') or dc.get('cycleId')}, portfolio={p_dec}, next={next_in}s/600s, 9/9 Halal coins verified"


def run_negative_controls():
    results = []

    # 1. 11-class forbidden text negative control
    planted = (
        "Material 3 Auto-Detected Pause New Entries words BNB Watch Only "
        "\u2014 Shariah Live CRC32C user_id No manual dropdown"
    )
    caught = scan_text(planted)
    ok1 = len(caught) == 11
    results.append(("neg_ctrl_11class_purity", ok1, f"caught {len(caught)}/11 classes: {[c[0] for c in caught]}"))

    # 2. Contrast & alpha-compositing negative/known-answer controls
    c_bw = contrast_ratio((0, 0, 0), (255, 255, 255))
    comp_30 = composite_over(parse_css_color("rgba(0, 0, 0, 0.30)"), (255, 255, 255))
    c_30 = contrast_ratio(comp_30, (255, 255, 255))
    comp_srgb = parse_css_color("color(srgb 0 0 0 / 0.3)")
    c_srgb = contrast_ratio(composite_over(comp_srgb, (255, 255, 255)), (255, 255, 255))
    ok2 = abs(c_bw - 21.0) < 0.02 and abs(c_30 - 2.11) < 0.03 and abs(c_srgb - 2.11) < 0.03
    results.append((
        "neg_ctrl_contrast_known_answers",
        ok2,
        f"black/white={c_bw:.2f} (exp 21.00), 30%-alpha-black/white={c_30:.2f} (exp 2.11), color(srgb)={c_srgb:.2f}",
    ))

    # 3. Button overlap negative control
    ov = detect_box_overlaps([
        {"id": "btnA", "left": 10, "top": 8, "right": 64, "bottom": 52},
        {"id": "btnB", "left": 52, "top": 10, "right": 104, "bottom": 52},
    ])
    ok3 = len(ov) == 1 and ov[0][0] == "btnA" and ov[0][1] == "btnB"
    results.append(("neg_ctrl_overlap_detector", ok3, f"caught synthetic overlap: {ov}"))

    # 4. In-place card expansion slot-jump negative control
    init_order = EXPECTED_CARDS[:]
    sabotaged_after = [{"id": "learning"}] + [{"id": x} for x in init_order if x != "learning"]
    slot_ok, slot_msg = verify_inplace_slot(init_order, sabotaged_after, "learning")
    ok4 = slot_ok is False and "4 -> 0" in slot_msg
    results.append(("neg_ctrl_inplace_slot_jump", ok4, f"caught index-0 jump: {slot_msg}"))

    # 5. Internal card dead-void negative control
    voids = detect_card_dead_voids([{"id": "holdings", "height": 320, "padBottom": 20, "contentSpanBottom": 180, "deadVoidPx": 120.0}])
    ok5 = len(voids) == 1 and voids[0][0] == "holdings"
    results.append(("neg_ctrl_dead_void_detector", ok5, f"caught >70px void: {voids}"))

    # 6. Bottom-right toast negative control
    t_ok, t_msg = check_toast_top_center({"left": 1080, "top": 920, "width": 320, "height": 56}, 1440)
    ok6 = t_ok is False
    results.append(("neg_ctrl_bottom_right_toast_rejected", ok6, f"rejected bottom-right toast: {t_msg}"))

    # 7. 10-minute 9-coin decision cycle validator negative control
    dc_ok, dc_msg = validate_decision_cycle_payload({
        "decision_interval_secs": 60,
        "next_decision_in_secs": 50,
        "portfolio_decision": "MAYBE",
        "old_history_summary": "short",
        "full_market_summary": "short",
        "current_situation_summary": "short",
        "coin_decisions": [{"symbol": "BTC", "decision": "HOLD"}],
    })
    results.append(("neg_ctrl_10m_decision_cycle_validator", dc_ok is False, f"rejected bad decision_cycle: {dc_msg}"))

    return results


# ---------------------------------------------------------------------------
# Pure-Stdlib RFC-6455 CDP Client
# ---------------------------------------------------------------------------

class CdpClient:
    def __init__(self, ws_url: str):
        m = re.match(r"ws://([^/:]+):(\d+)(/.*)", ws_url)
        if not m:
            raise ValueError(f"Bad WS URL: {ws_url}")
        host, port, path = m.group(1), int(m.group(2)), m.group(3)
        self.sock = socket.create_connection((host, port), timeout=20)
        key = base64.b64encode(os.urandom(16)).decode("ascii")
        req = (
            f"GET {path} HTTP/1.1\r\n"
            f"Host: {host}:{port}\r\n"
            f"Upgrade: websocket\r\n"
            f"Connection: Upgrade\r\n"
            f"Sec-WebSocket-Key: {key}\r\n"
            f"Sec-WebSocket-Version: 13\r\n\r\n"
        )
        self.sock.sendall(req.encode("ascii"))
        resp = b""
        while b"\r\n\r\n" not in resp:
            chunk = self.sock.recv(4096)
            if not chunk:
                raise RuntimeError("WS handshake failed")
            resp += chunk
        self.buf = resp.split(b"\r\n\r\n", 1)[1]
        self.next_id = 1

    def _recv_exact(self, n: int) -> bytes:
        while len(self.buf) < n:
            chunk = self.sock.recv(65536)
            if not chunk:
                raise RuntimeError("WS closed unexpectedly")
            self.buf += chunk
        out, self.buf = self.buf[:n], self.buf[n:]
        return out

    def _send_text(self, text: str):
        payload = text.encode("utf-8")
        mask = os.urandom(4)
        hdr = bytearray([0x81])
        length = len(payload)
        if length < 126:
            hdr.append(0x80 | length)
        elif length < 65536:
            hdr.append(0x80 | 126)
            hdr.extend(struct.pack("!H", length))
        else:
            hdr.append(0x80 | 127)
            hdr.extend(struct.pack("!Q", length))
        hdr.extend(mask)
        masked = bytes(b ^ mask[i % 4] for i, b in enumerate(payload))
        self.sock.sendall(bytes(hdr) + masked)

    def _recv_text(self) -> str:
        chunks = []
        while True:
            b1, b2 = self._recv_exact(2)
            opcode = b1 & 0x0F
            fin = (b1 & 0x80) != 0
            masked = (b2 & 0x80) != 0
            length = b2 & 0x7F
            if length == 126:
                length = struct.unpack("!H", self._recv_exact(2))[0]
            elif length == 127:
                length = struct.unpack("!Q", self._recv_exact(8))[0]
            mask = self._recv_exact(4) if masked else None
            data = self._recv_exact(length)
            if mask:
                data = bytes(b ^ mask[i % 4] for i, b in enumerate(data))
            if opcode == 0x8:
                raise RuntimeError("WS close frame")
            if opcode == 0x9:
                self.sock.sendall(b"\x8A\x00")
                continue
            if opcode in (0x1, 0x0):
                chunks.append(data)
                if fin:
                    return b"".join(chunks).decode("utf-8", errors="replace")

    def call(self, method: str, params=None):
        cid = self.next_id
        self.next_id += 1
        self._send_text(json.dumps({"id": cid, "method": method, "params": params or {}}))
        while True:
            msg = json.loads(self._recv_text())
            if msg.get("id") == cid:
                if "error" in msg:
                    raise RuntimeError(f"CDP error {method}: {msg['error']}")
                return msg.get("result", {})

    def eval(self, expr: str):
        res = self.call("Runtime.evaluate", {"expression": expr, "returnByValue": True, "awaitPromise": True})
        if "exceptionDetails" in res:
            raise RuntimeError(f"JS exception: {res['exceptionDetails']}")
        return res.get("result", {}).get("value")

    def set_viewport(self, width: int, height: int = 1040, dpr: int = 2):
        self.call("Emulation.setDeviceMetricsOverride", {
            "width": width, "height": height, "deviceScaleFactor": dpr, "mobile": False,
        })
        time.sleep(0.18)
        iw = self.eval("window.innerWidth")
        if iw != width:
            raise RuntimeError(f"Viewport clamp detected: requested {width}, got innerWidth={iw}")

    def screenshot(self, path: Path, width: int, height: int = 1040):
        self.set_viewport(width, height, dpr=2)
        time.sleep(0.15)
        res = self.call("Page.captureScreenshot", {"format": "png", "captureBeyondViewport": False})
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(base64.b64decode(res["data"]))
        return path

    def mouse_move(self, x: float, y: float, buttons: int = 0):
        self.call("Input.dispatchMouseEvent", {
            "type": "mouseMoved", "x": float(x), "y": float(y), "button": "left" if buttons else "none", "buttons": buttons,
        })

    def mouse_down(self, x: float, y: float):
        self.mouse_move(x, y, 0)
        self.call("Input.dispatchMouseEvent", {
            "type": "mousePressed", "x": float(x), "y": float(y), "button": "left", "buttons": 1, "clickCount": 1,
        })

    def mouse_up(self, x: float, y: float):
        self.call("Input.dispatchMouseEvent", {
            "type": "mouseReleased", "x": float(x), "y": float(y), "button": "left", "buttons": 0, "clickCount": 1,
        })

    def click_at(self, x: float, y: float, hold_sec: float = 0.04):
        self.mouse_down(x, y)
        time.sleep(hold_sec)
        self.mouse_up(x, y)

    def press_escape(self):
        self.call("Input.dispatchKeyEvent", {
            "type": "keyDown", "key": "Escape", "code": "Escape", "windowsVirtualKeyCode": 27, "nativeVirtualKeyCode": 27,
        })
        self.call("Input.dispatchKeyEvent", {
            "type": "keyUp", "key": "Escape", "code": "Escape", "windowsVirtualKeyCode": 27, "nativeVirtualKeyCode": 27,
        })

    def close(self):
        try:
            self.sock.close()
        except Exception:
            pass


def http_json(base_url: str, path: str, method: str = "GET", body=None, timeout: float = 12.0):
    data = json.dumps(body).encode("utf-8") if body is not None else None
    req = urllib.request.Request(base_url + path, data=data, method=method)
    if data is not None:
        req.add_header("Content-Type", "application/json")
    try:
        with urllib.request.urlopen(req, timeout=timeout) as r:
            return r.status, json.loads(r.read().decode("utf-8"))
    except urllib.error.HTTPError as e:
        raw = e.read().decode("utf-8", errors="replace")
        try:
            return e.code, json.loads(raw)
        except Exception:
            return e.code, {"raw": raw}


def http_text(base_url: str, path: str) -> str:
    with urllib.request.urlopen(base_url + path, timeout=10) as r:
        return r.read().decode("utf-8", errors="replace")


def wait_for(fn, timeout=18.0, step=0.15, desc="condition"):
    deadline = time.time() + timeout
    last_err = None
    while time.time() < deadline:
        try:
            val = fn()
            if val:
                return val
        except Exception as e:
            last_err = e
        time.sleep(step)
    raise TimeoutError(f"Timed out waiting for {desc} (last_err={last_err})")


# ---------------------------------------------------------------------------
# Reusable JS Inspection Snippets
# ---------------------------------------------------------------------------

JS_CARD_INK_VOIDS = r"""
(() => {
  const isVis = (el) => {
    while (el && el !== document.documentElement) {
      if (el.hidden || el.getAttribute('data-hidden') === '1') return false;
      const cs = getComputedStyle(el);
      if (cs.display === 'none' || cs.visibility === 'hidden' || parseFloat(cs.opacity) === 0) return false;
      el = el.parentElement;
    }
    return true;
  };
  const cards = Array.from(document.querySelectorAll('section[data-card]')).filter(isVis);
  return cards.map(card => {
    const cr = card.getBoundingClientRect();
    const cs = getComputedStyle(card);
    const padB = parseFloat(cs.paddingBottom) || 0;
    let maxInkBottom = cr.top;
    const tw = document.createTreeWalker(card, NodeFilter.SHOW_TEXT);
    let n;
    while ((n = tw.nextNode())) {
      if (!n.nodeValue || !n.nodeValue.trim()) continue;
      const p = n.parentElement;
      if (!p || ['SCRIPT','STYLE','NOSCRIPT'].includes(p.tagName) || !isVis(p)) continue;
      const range = document.createRange();
      range.selectNodeContents(n);
      const rr = range.getBoundingClientRect();
      if (rr.width > 0 && rr.height > 0 && rr.bottom <= cr.bottom + 2) {
        maxInkBottom = Math.max(maxInkBottom, rr.bottom);
      }
    }
    for (const el of card.querySelectorAll('svg, canvas, img, button, input, select, [role="switch"], [role="progressbar"]')) {
      if (!isVis(el)) continue;
      const er = el.getBoundingClientRect();
      if (er.width > 0 && er.height > 0 && er.bottom <= cr.bottom + 2) {
        maxInkBottom = Math.max(maxInkBottom, er.bottom);
      }
    }
    const innerBottom = cr.bottom - padB;
    const deadVoidPx = Math.max(0, innerBottom - maxInkBottom);
    return { id: card.dataset.card, height: cr.height, padBottom: padB, contentSpanBottom: maxInkBottom - cr.top, deadVoidPx };
  });
})()
"""

JS_VISIBLE_TEXT_WALK = r"""
(() => {
  const isVisible = (el) => {
    while (el && el !== document.documentElement) {
      if (el.hidden || el.getAttribute('aria-hidden') === 'true' || el.getAttribute('data-hidden') === '1') return false;
      const cs = getComputedStyle(el);
      if (cs.display === 'none' || cs.visibility === 'hidden' || parseFloat(cs.opacity) === 0) return false;
      el = el.parentElement;
    }
    return true;
  };
  const chunks = [];
  const tw = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
  let n;
  while ((n = tw.nextNode())) {
    const p = n.parentElement;
    if (!p) continue;
    const tag = p.tagName;
    if (tag === 'SCRIPT' || tag === 'STYLE' || tag === 'NOSCRIPT') continue;
    if (!isVisible(p)) continue;
    const t = n.nodeValue.trim();
    if (t) chunks.push(t);
  }
  for (const el of document.querySelectorAll('[placeholder],[title],[aria-label]')) {
    if (!isVisible(el)) continue;
    for (const attr of ['placeholder', 'title', 'aria-label']) {
      const v = (el.getAttribute(attr) || '').trim();
      if (v) chunks.push(v);
    }
  }
  return chunks.join(' ');
})()
"""

JS_CONTRAST_SAMPLES = r"""
(() => {
  const isVisible = (el) => {
    while (el && el !== document.documentElement) {
      if (el.hidden || el.getAttribute('data-hidden') === '1') return false;
      const cs = getComputedStyle(el);
      if (cs.display === 'none' || cs.visibility === 'hidden' || parseFloat(cs.opacity) < 0.15) return false;
      if (cs.filter && cs.filter.includes('blur(')) return false;
      el = el.parentElement;
    }
    return true;
  };
  const out = { text: [], charts: [], rootBg: getComputedStyle(document.body).backgroundColor || getComputedStyle(document.documentElement).backgroundColor };
  const tw = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
  let n;
  while ((n = tw.nextNode())) {
    const t = n.nodeValue.trim();
    if (!t) continue;
    const el = n.parentElement;
    if (!el || ['SCRIPT','STYLE','NOSCRIPT','TITLE'].includes(el.tagName)) continue;
    if (!isVisible(el)) continue;
    const r = el.getBoundingClientRect();
    if (r.width < 2 || r.height < 2) continue;
    const cs = getComputedStyle(el);
    const bgLayers = [];
    let hasGrad = false;
    let cur = el;
    while (cur && cur !== document.documentElement) {
      const ccs = getComputedStyle(cur);
      if (ccs.backgroundImage && ccs.backgroundImage !== 'none') hasGrad = true;
      bgLayers.push(ccs.backgroundColor);
      cur = cur.parentElement;
    }
    bgLayers.push(getComputedStyle(document.documentElement).backgroundColor);
    const fw = parseInt(cs.fontWeight, 10) || 400;
    const fs = parseFloat(cs.fontSize) || 14;
    const isLarge = fs >= 24 || (fs >= 18.66 && fw >= 700);
    out.text.push({
      sample: t.slice(0, 42),
      tag: el.tagName.toLowerCase(),
      id: el.id || el.className || '',
      fg: cs.color,
      bgLayers,
      hasGrad,
      isLarge,
      disabled: el.disabled || el.getAttribute('aria-disabled') === 'true',
      rect: { left: r.left, top: r.top, width: r.width, height: r.height }
    });
  }
  for (const svgEl of document.querySelectorAll('svg path[stroke], svg polyline[stroke], svg line[stroke], svg circle[stroke]')) {
    if (!isVisible(svgEl)) continue;
    const r = svgEl.getBoundingClientRect();
    if (r.width < 6 && r.height < 6) continue;
    const rawStroke = (svgEl.getAttribute('stroke') || '').trim();
    const cls = (svgEl.getAttribute('class') || '') + ' ' + ((svgEl.closest('svg') && svgEl.closest('svg').getAttribute('class')) || '');
    const op = parseFloat(svgEl.getAttribute('stroke-opacity') || getComputedStyle(svgEl).strokeOpacity || '1');
    // Skip inactive background groove tracks (--surface-*), subtle gridlines (--grid-line), outlines, or benchmark reference dashes
    if (op < 0.45 || /--surface|--grid|--outline|--bench|pause-ring-prog/i.test(rawStroke + ' ' + cls) || /grid|track|axis|guide|hairline|bg/i.test(cls)) continue;
    const stroke = getComputedStyle(svgEl).stroke;
    if (!stroke || stroke === 'none' || stroke.startsWith('url(')) continue;
    const bgLayers = [];
    let cur = svgEl.parentElement;
    while (cur && cur !== document.documentElement) {
      bgLayers.push(getComputedStyle(cur).backgroundColor);
      cur = cur.parentElement;
    }
    bgLayers.push(getComputedStyle(document.documentElement).backgroundColor);
    out.charts.push({
      cls: cls.trim().slice(0, 40),
      stroke,
      bgLayers,
      rect: { left: r.left, top: r.top, width: r.width, height: r.height }
    });
  }
  return out;
})()
"""


def audit_contrast_samples(samples_obj, is_light: bool):
    default_ground = (246.0, 247.0, 251.0) if is_light else (8.0, 8.0, 11.0)
    root_parsed = parse_css_color(samples_obj.get("rootBg", ""))
    if root_parsed and root_parsed[3] > 0.9:
        default_ground = (root_parsed[0], root_parsed[1], root_parsed[2])

    def resolve_bg(layers):
        bg = default_ground
        for raw in reversed(layers):
            c = parse_css_color(raw)
            if c and c[3] > 0.001:
                bg = composite_over(c, bg)
        return bg

    low_text = []
    checked_text = 0
    for item in samples_obj.get("text", []):
        if item.get("disabled"):
            continue
        fg_c = parse_css_color(item["fg"])
        if not fg_c or fg_c[3] < 0.2:
            continue
        bg_rgb = resolve_bg(item["bgLayers"])
        fg_rgb = composite_over(fg_c, bg_rgb)
        cr = contrast_ratio(fg_rgb, bg_rgb)
        checked_text += 1
        thresh = 3.0 if item.get("isLarge") else 4.5
        if cr + 0.05 < thresh:
            low_text.append({
                "sample": item["sample"],
                "id": str(item["id"])[:36],
                "cr": round(cr, 2),
                "thresh": thresh,
                "fg": item["fg"],
                "bg": [round(x, 1) for x in bg_rgb],
            })

    low_charts = []
    checked_charts = 0
    for ch in samples_obj.get("charts", []):
        st_c = parse_css_color(ch["stroke"])
        if not st_c or st_c[3] < 0.45:
            continue
        bg_rgb = resolve_bg(ch["bgLayers"])
        st_rgb = composite_over(st_c, bg_rgb)
        cr = contrast_ratio(st_rgb, bg_rgb)
        checked_charts += 1
        if cr + 0.05 < 3.0:
            low_charts.append({
                "cls": ch["cls"],
                "cr": round(cr, 2),
                "stroke": ch["stroke"],
                "bg": [round(x, 1) for x in bg_rgb],
            })

    return checked_text, low_text, checked_charts, low_charts


# ---------------------------------------------------------------------------
# Main 15-Requirement Verification Runner
# ---------------------------------------------------------------------------

class VerifierRunner:
    def __init__(self, skip_cargo: bool = False):
        self.skip_cargo = skip_cargo
        self.checks = []
        self.screenshots = []

    def record(self, req_num: int, name: str, passed: bool, detail: str):
        entry = {"req": req_num, "name": name, "pass": bool(passed), "detail": detail}
        self.checks.append(entry)
        tag = "PASS" if passed else "FAIL"
        print(f"[R{req_num:02d}][{tag}] {name}: {detail}", flush=True)
        return bool(passed)

    def snap(self, cdp: CdpClient, filename: str, caption: str, width: int, height: int = 1040) -> Path:
        out = BRAIN_DIR / filename
        cdp.screenshot(out, width, height)
        words = caption.strip().split()
        if len(words) > 10:
            caption = " ".join(words[:10])
        self.screenshots.append({"path": str(out), "caption": caption, "width": width, "height": height})
        print(f"Screenshot: {out} | {caption}", flush=True)
        return out

    def run_all(self):
        REPORT_DIR.mkdir(parents=True, exist_ok=True)
        BRAIN_DIR.mkdir(parents=True, exist_ok=True)

        # Step 0: Run built-in Negative Controls first!
        for nc_name, nc_ok, nc_detail in run_negative_controls():
            self.record(0, nc_name, nc_ok, nc_detail)

        # Requirement 1: cargo test --workspace --offline (isolated target dir to avoid ETXTBSY on release bins)
        bin_path = REPO / "target/release/sbta-live"
        if not bin_path.exists():
            bin_path = REPO / "target/release/sbta_v2"
        if not self.skip_cargo:
            tmp_cargo = Path(tempfile.mkdtemp(prefix="sbta_ver_cargo_"))
            t0 = time.time()
            try:
                res_test = subprocess.run(
                    ["cargo", "test", "--workspace", "--offline", "--target-dir", str(tmp_cargo)],
                    cwd=str(REPO), capture_output=True, text=True, timeout=600,
                )
                test_tail = " | ".join(
                    [ln.strip() for ln in res_test.stdout.splitlines() if "test result:" in ln]
                )
                self.record(
                    1, "cargo_test_workspace_offline",
                    res_test.returncode == 0 and "FAILED" not in res_test.stdout,
                    f"rc={res_test.returncode} in {time.time()-t0:.1f}s ({test_tail or res_test.stderr[-240:]})",
                )
            finally:
                shutil.rmtree(tmp_cargo, ignore_errors=True)

            self.record(
                1, "release_binary_present_and_executable",
                bin_path.exists() and os.access(bin_path, os.X_OK),
                f"bin={bin_path} ({bin_path.stat().st_size if bin_path.exists() else 0:,} bytes)",
            )
        else:
            if not bin_path.exists():
                bin_path = REPO / "target/release/sbta-live"
            self.record(1, "cargo_skipped_using_existing_bin", bin_path.exists(), f"bin={bin_path}")

        if not bin_path.exists():
            return self.write_reports()

        # Run sparse/empty check (Req 6), populated E2E check (Reqs 2..16), live public observe check (Req 16), and PC install check
        self.verify_sparse_empty_daemon(bin_path)
        self.verify_populated_e2e(bin_path)
        self.verify_live_public_10m_decision_engine()
        self.verify_improving_doc_and_local_install(bin_path)
        return self.write_reports()

    # -----------------------------------------------------------------------
    # Requirement 6A: Empty / Sparse Daemon (Zero > 70px Dead Voids)
    # -----------------------------------------------------------------------
    def verify_sparse_empty_daemon(self, bin_path: Path):
        tmp_sparse = Path(tempfile.mkdtemp(prefix="sbta_ver_sparse_"))
        chrome_prof = Path(tempfile.mkdtemp(prefix="sbta_chr_sparse_"))
        base = f"http://127.0.0.1:{PORT_SPARSE}"
        daemon = None
        chrome = None
        cdp = None
        try:
            clean_env = dict(os.environ)
            clean_env["HOME"] = str(tmp_sparse / "clean_home")
            clean_env["XDG_DATA_HOME"] = str(tmp_sparse / "clean_xdg")
            (tmp_sparse / "clean_home").mkdir(parents=True, exist_ok=True)
            (tmp_sparse / "clean_xdg").mkdir(parents=True, exist_ok=True)
            daemon = subprocess.Popen(
                [str(bin_path), "--headless", "--port", str(PORT_SPARSE), "--data-dir", str(tmp_sparse / "v2"), "--tick-ms", "1000"],
                env=clean_env, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
            )
            wait_for(lambda: http_json(base, "/api/health")[0] == 200, timeout=15, desc="sparse /api/health")
            chrome = subprocess.Popen([
                CHROME, "--headless=new", "--disable-gpu", "--no-sandbox",
                f"--user-data-dir={chrome_prof}", f"--remote-debugging-port={CDP_PORT}",
                "--window-size=1440,1040", "about:blank",
            ], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            targets = wait_for(lambda: json.loads(urllib.request.urlopen(f"http://127.0.0.1:{CDP_PORT}/json/list").read().decode()), desc="sparse CDP")
            page_ws = next(t["webSocketDebuggerUrl"] for t in targets if t.get("type") == "page")
            cdp = CdpClient(page_ws)
            cdp.call("Page.enable")
            cdp.call("Runtime.enable")
            cdp.set_viewport(1440, 1040)
            cdp.call("Page.navigate", {"url": f"{base}/"})
            wait_for(lambda: cdp.eval("window.__SBTA_LIVE_READY__ === true"), timeout=15, desc="sparse UI ready")
            time.sleep(0.45)

            self.snap(cdp, "v2_sparse_empty_overview_1440.png", "Empty sparse state compact data-adaptive cards at 1440px", 1440, 1040)

            void_metrics = cdp.eval(JS_CARD_INK_VOIDS)
            bad_voids = detect_card_dead_voids(void_metrics, 70.0)
            heights_summary = ", ".join(f"{m['id']}:h={m['height']:.0f}/void={m['deadVoidPx']:.0f}" for m in void_metrics)
            self.record(
                6, "sparse_empty_zero_dead_voids_1440",
                len(void_metrics) >= 7 and len(bad_voids) == 0,
                f"bad_voids={bad_voids} | {heights_summary}",
            )
            self.sparse_heights = {m["id"]: m["height"] for m in void_metrics}

            # Also check purity on sparse/empty state
            sparse_hits = scan_text(cdp.eval(JS_VISIBLE_TEXT_WALK))
            self.record(2, "dom_11class_purity_sparse_empty", len(sparse_hits) == 0, f"hits={sparse_hits}")

        except Exception as e:
            self.record(6, "sparse_empty_daemon_run", False, f"exception: {e}")
            self.sparse_heights = {}
        finally:
            if cdp:
                cdp.close()
            for proc in (chrome, daemon):
                if proc:
                    proc.terminate()
                    try:
                        proc.wait(timeout=5)
                    except Exception:
                        proc.kill()
            shutil.rmtree(tmp_sparse, ignore_errors=True)
            shutil.rmtree(chrome_prof, ignore_errors=True)

    # -----------------------------------------------------------------------
    # Requirements 2..15: Populated Live Runtime + Multi-Width + Dual-Theme
    # -----------------------------------------------------------------------
    def verify_populated_e2e(self, bin_path: Path):
        tmp_pop = Path(tempfile.mkdtemp(prefix="sbta_ver_pop_"))
        chrome_prof = Path(tempfile.mkdtemp(prefix="sbta_chr_pop_"))
        base = f"http://127.0.0.1:{PORT_POP}"
        daemon = None
        chrome = None
        cdp = None

        def start_pop_daemon():
            return subprocess.Popen(
                [str(bin_path), "--headless", "--port", str(PORT_POP), "--data-dir", str(tmp_pop / "v2"), "--seed-dummy-qa", "--tick-ms", "650"],
                stdout=subprocess.PIPE, stderr=subprocess.PIPE,
            )

        try:
            daemon = start_pop_daemon()
            wait_for(lambda: http_json(base, "/api/health")[0] == 200, timeout=15, desc="populated /api/health")

            # Req 1 check: embedded app.html matches crates/sbta-live/ui/app.html on disk
            disk_html = (REPO / "crates/sbta-live/ui/app.html").read_text(encoding="utf-8")
            served_html = http_text(base, "/")
            self.record(
                1, "served_ui_matches_built_app_html",
                hashlib.sha256(disk_html.encode()).hexdigest() == hashlib.sha256(served_html.encode()).hexdigest(),
                f"disk_len={len(disk_html)}, served_len={len(served_html)}",
            )

            # Check GET /api/state alias + core fields
            st_code, st_json = http_json(base, "/api/state")
            self.record(
                4, "api_state_endpoint_live",
                st_code == 200 and isinstance(st_json, dict) and ("hijri_calendar" in st_json or "hijriCalendar" in st_json),
                f"status={st_code}, keys={sorted(list(st_json.keys()))[:16]}",
            )

            chrome = subprocess.Popen([
                CHROME, "--headless=new", "--disable-gpu", "--no-sandbox",
                f"--user-data-dir={chrome_prof}", f"--remote-debugging-port={CDP_PORT}",
                "--window-size=1440,1080", "about:blank",
            ], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            targets = wait_for(lambda: json.loads(urllib.request.urlopen(f"http://127.0.0.1:{CDP_PORT}/json/list").read().decode()), desc="pop CDP")
            page_ws = next(t["webSocketDebuggerUrl"] for t in targets if t.get("type") == "page")
            cdp = CdpClient(page_ws)
            cdp.call("Page.enable")
            cdp.call("Runtime.enable")
            cdp.set_viewport(1440, 1080)
            cdp.call("Page.navigate", {"url": f"{base}/"})
            wait_for(lambda: cdp.eval("window.__SBTA_LIVE_READY__ === true"), timeout=15, desc="pop UI ready")
            time.sleep(0.35)

            # Req 7: Startup calibration notification appears automatically at top-center & logs in Notification Center
            self.check_req7_startup_calibration(cdp, base)

            # Req 2: Dark 1440 overview screenshot + pixel audit + M3E tokens + contrast + 11-class purity
            shot_dark = self.snap(cdp, "v2_overview_dark_1440.png", "Expressive dark overview eight data-adaptive cards at 1440px", 1440, 1180)
            self.check_req2_purity_palette_m3e(cdp, shot_dark, is_light=False)

            # Req 6B: Populated card void & growth check vs sparse heights
            self.check_req6_populated_growth(cdp)

            # Req 13: Specific Live Activity (watching 9 Halal coins, doing headline/detail, next check countdown/when, 10 distinct icons, zero BTC fallback)
            self.check_req13_live_activity(cdp, base)

            # Req 5: In-place card expansion (middle & lower cards stay at exact index, zero jump to top, zero orphan gaps)
            self.check_req5_inplace_expansion(cdp)

            # Req 14: Secure Pause button (< 300ms short click ignored, ~1000ms press-and-hold toggles engine active for live SSE tick tests!)
            self.check_req14_secure_pause(cdp, base)

            # Req 12: Automatic collapsing dropdowns / accordions (open state preserved across live SSE refreshes + Escape / outside click)
            self.check_req12_collapsible_dropdowns(cdp, base)

            # Req 11 & Req 15A: Manual Recalibrate button + Top-center toast alignment across 1440, 768, 390
            self.check_req11_and_top_center_toasts(cdp, base)

            # Req 15B: Notification Center full lifecycle (dedup -> read -> dismiss -> mark all read -> pipeline auto-resolve -> clear all -> reload)
            self.check_req15_notification_center(cdp, base)

            # Req 10: Unified single auto-detecting Exchange Key section in Settings
            self.check_req10_unified_exchange_key(cdp, base)

            # Req 4: Profile Name + live Time & Calendar (Gregorian + Lunar Hijri) greeting + reload persistence
            self.check_req4_profile_and_calendar_greeting(cdp, base)

            # Req 9: Drag-and-drop card relocation handle (reorders smoothly without expansion, persists across reload)
            reordered_expected = self.check_req9_card_drag_and_drop(cdp, base)

            # Req 3 & Req 8: Multi-width sweep (390, 768, 960, 1280, 1440) in BOTH Dark and Light modes + Settings Floating Back button
            self.check_req3_req8_multiwidth_both_themes(cdp)

            # Req 4 & Req 9 & Req 7 & Req 15: Server Restart Persistence & Session Re-Open Calibration Notification
            daemon.terminate()
            daemon.wait(timeout=6)
            daemon = start_pop_daemon()
            wait_for(lambda: http_json(base, "/api/health")[0] == 200, timeout=15, desc="restarted /api/health")
            cdp.set_viewport(1440, 1080)
            cdp.call("Page.navigate", {"url": f"{base}/"})
            wait_for(lambda: cdp.eval("window.__SBTA_LIVE_READY__ === true"), timeout=15, desc="UI ready after restart")
            time.sleep(0.4)
            self.check_post_restart_persistence(cdp, base, reordered_expected)

        except Exception as e:
            import traceback
            self.record(0, "populated_e2e_unhandled_exception", False, f"{e} | {traceback.format_exc()[-400:]}")
        finally:
            if cdp:
                cdp.close()
            for proc in (chrome, daemon):
                if proc:
                    proc.terminate()
                    try:
                        proc.wait(timeout=5)
                    except Exception:
                        proc.kill()
            shutil.rmtree(tmp_pop, ignore_errors=True)
            shutil.rmtree(chrome_prof, ignore_errors=True)

    # -----------------------------------------------------------------------
    # Individual Requirement Implementations
    # -----------------------------------------------------------------------

    def check_req7_startup_calibration(self, cdp: CdpClient, base: str):
        _, st = http_json(base, "/api/state")
        cal = st.get("calibration_status") or st.get("calibrationStatus") or {}
        has_cal_api = bool(cal) and cal.get("stage") in ("initializing", "syncing_feeds", "calibrating_priors", "ready")
        self.record(
            7, "startup_calibration_api_status",
            has_cal_api,
            f"calibration_status={json.dumps(cal)[:240]}",
        )

        # Wait briefly if needed to observe toast or calibration banner at top-center
        toast_info = cdp.eval(r"""
        (() => {
          const sels = [
            '#cal-toast-banner', '#toast-region', '#toast-host', '#toast-stack', '#top-toast-host',
            '.toast-host', '.top-notif-host', '[data-calibration-toast]', '[data-toast]', '.cal-toast', '.notif-toast', '.toast'
          ];
          for (const s of sels) {
            for (const el of document.querySelectorAll(s)) {
              const cs = getComputedStyle(el);
              if (el.hidden || cs.display === 'none' || cs.visibility === 'hidden' || parseFloat(cs.opacity) < 0.05) continue;
              const r = el.getBoundingClientRect();
              if (r.width > 40 && r.height > 16) {
                return { found: true, sel: s, text: el.innerText.trim().slice(0, 140), rect: { left: r.left, top: r.top, width: r.width, height: r.height } };
              }
            }
          }
          return { found: false };
        })()
        """)
        if toast_info.get("found"):
            tc_ok, tc_msg = check_toast_top_center(toast_info["rect"], 1440)
            self.snap(cdp, "v2_startup_calibration_top_center_1440.png", "Startup Aras calibration notification centered at top", 1440, 1040)
        else:
            tc_ok, tc_msg = False, f"No visible startup calibration toast found on cold open ({toast_info})"

        self.record(7, "startup_calibration_top_center_toast", tc_ok, f"{tc_msg} | text='{toast_info.get('text', '')}'")

        # Verify startup calibration toast auto-dismisses cleanly within ~3.8s (must NOT stay stuck forever across SSE ticks!)
        if toast_info.get("found"):
            auto_hidden = False
            try:
                wait_for(
                    lambda: cdp.eval("""(() => { const b = document.getElementById('cal-toast-banner'); return !b || b.hidden || getComputedStyle(b).display === 'none'; })()"""),
                    timeout=4.0, step=0.2, desc="cal-toast-banner auto-hide",
                )
                auto_hidden = True
            except TimeoutError:
                auto_hidden = False
            self.record(
                7, "startup_calibration_toast_auto_dismisses_cleanly",
                auto_hidden,
                f"auto_hidden_within_4s={auto_hidden} (must not starve auto-hide timer on SSE ticks)",
            )

        # Check logged in notifications list
        _, notifs_resp = http_json(base, "/api/notifications")
        nlist = notifs_resp if isinstance(notifs_resp, list) else (notifs_resp.get("notifications") or st.get("notifications") or [])
        cal_notifs = [n for n in nlist if "calibrat" in str(n.get("dedup_key", "")).lower() or "calibrat" in str(n.get("title", "")).lower()]
        self.record(
            7, "startup_calibration_logged_in_notification_center",
            len(cal_notifs) >= 1,
            f"cal_notifs_count={len(cal_notifs)}, sample={json.dumps(cal_notifs[:1])[:200]}",
        )

    def check_req2_purity_palette_m3e(self, cdp: CdpClient, shot_path: Path, is_light: bool):
        mode = "light" if is_light else "dark"
        img = Image.open(shot_path).convert("RGB")
        mean_rgb = ImageStat.Stat(img).mean
        luma = sum(mean_rgb) / 3.0
        gb_diff = abs(mean_rgb[1] - mean_rgb[2])
        gr_diff = mean_rgb[1] - mean_rgb[0]
        if not is_light:
            self.record(
                2, "dark_obsidian_palette_pixels",
                luma < 36.0 and gb_diff < 7.0 and gr_diff < 6.0,
                f"R={mean_rgb[0]:.1f} G={mean_rgb[1]:.1f} B={mean_rgb[2]:.1f} luma={luma:.1f} (<36) |G-B|={gb_diff:.2f} (<7)",
            )
        else:
            self.record(
                2, "light_daylight_palette_pixels",
                luma > 215.0,
                f"R={mean_rgb[0]:.1f} G={mean_rgb[1]:.1f} B={mean_rgb[2]:.1f} luma={luma:.1f} (>215)",
            )

        # Visible DOM text 11-class purity
        vis_text = cdp.eval(JS_VISIBLE_TEXT_WALK)
        hits = scan_text(vis_text)
        self.record(2, f"dom_11class_purity_overview_{mode}", len(hits) == 0, f"hits={hits}")

        # Contrast check
        c_samples = cdp.eval(JS_CONTRAST_SAMPLES)
        n_txt, low_txt, n_ch, low_ch = audit_contrast_samples(c_samples, is_light=is_light)
        self.record(
            2, f"ink_contrast_ge_4_5_{mode}",
            n_txt > 15 and len(low_txt) == 0,
            f"checked={n_txt} text nodes, failures={len(low_txt)} ({low_txt[:4]})",
        )
        self.record(
            2, f"chart_signal_contrast_ge_3_0_{mode}",
            len(low_ch) == 0,
            f"checked={n_ch} chart strokes, failures={len(low_ch)} ({low_ch[:4]})",
        )

        if not is_light:
            # Verify M3E tokens, sculpted tonal surfaces, concentric radii, connected button groups, morphing switches, 9 Halal coins, zero alert/confirm/prompt
            m3e_probe = cdp.eval(r"""
            (() => {
              const rootCs = getComputedStyle(document.documentElement);
              const springSpatial = rootCs.getPropertyValue('--spring-default-spatial').trim();
              const springEffects = rootCs.getPropertyValue('--spring-fast-effects').trim();
              const card = document.querySelector('section[data-card]');
              const cardRad = card ? parseFloat(getComputedStyle(card).borderTopLeftRadius) : 0;
              const cardBg = card ? getComputedStyle(card).backgroundColor : '';
              const bodyBg = getComputedStyle(document.body).backgroundColor;
              const segBtns = Array.from(document.querySelectorAll('[data-theme-set], #pf-tf-pills button, .seg-group button, .m3e-seg button'));
              const switchEl = document.getElementById('sw-zakat-toggle') || document.querySelector('[role="switch"], .m3-switch, .m3e-switch');
              const themeModes = Array.from(document.querySelectorAll('[data-theme-set]')).map(b => b.dataset.themeSet);
              const scripts = Array.from(document.scripts).map(s => s.textContent).join('\n');
              const hasNativeDialogs = /\b(window\.)?(alert|confirm|prompt)\s*\(/.test(scripts);
              const coins = (typeof COINS !== 'undefined' && Array.isArray(COINS)) ? COINS.map(c => c.sym || c.symbol) : [];
              return {
                springSpatial, springEffects, cardRad, cardBg, bodyBg,
                tonalDistinct: cardBg !== bodyBg && cardBg !== 'rgba(0, 0, 0, 0)',
                segCount: segBtns.length,
                hasSwitch: !!switchEl,
                themeModes,
                hasNativeDialogs,
                coins
              };
            })()
            """)
            self.record(
                2, "m3e_design_language_and_springs_restored",
                bool(m3e_probe["springSpatial"])
                and bool(m3e_probe["springEffects"])
                and m3e_probe["cardRad"] >= 22
                and m3e_probe["tonalDistinct"]
                and m3e_probe["segCount"] >= 3
                and m3e_probe["hasSwitch"]
                and set(m3e_probe["themeModes"]) >= {"light", "dark", "auto"}
                and not m3e_probe["hasNativeDialogs"],
                f"rad={m3e_probe['cardRad']}px, tonalDistinct={m3e_probe['tonalDistinct']}, segBtns={m3e_probe['segCount']}, switch={m3e_probe['hasSwitch']}, themes={m3e_probe['themeModes']}, nativeDialogs={m3e_probe['hasNativeDialogs']}",
            )
            self.record(
                2, "strict_9_approved_halal_coins",
                set(m3e_probe["coins"]) == APPROVED_HALAL_SET,
                f"coins={m3e_probe['coins']}",
            )

    def check_req6_populated_growth(self, cdp: CdpClient):
        pop_metrics = cdp.eval(JS_CARD_INK_VOIDS)
        bad_voids = detect_card_dead_voids(pop_metrics, 70.0)
        grew_cards = []
        for m in pop_metrics:
            sh = getattr(self, "sparse_heights", {}).get(m["id"])
            if sh is not None and m["height"] > sh + 12:
                grew_cards.append(f"{m['id']}:{sh:.0f}->{m['height']:.0f}")
        self.record(
            6, "populated_adaptive_growth_and_zero_voids",
            len(bad_voids) == 0 and len(grew_cards) >= 2,
            f"bad_voids={bad_voids}, grew_vs_sparse={grew_cards}",
        )

    def check_req13_live_activity(self, cdp: CdpClient, base: str):
        _, st = http_json(base, "/api/state")
        la = st.get("live_activity") or st.get("liveActivity") or st.get("activity") or {}
        watching = la.get("watching") or []
        watched_syms = {w.get("symbol", "").replace("USDT", "") for w in watching if isinstance(w, dict)}
        doing_h = str(la.get("doing_headline") or la.get("doingHeadline") or "").strip()
        doing_d = str(la.get("doing_detail") or la.get("doingDetail") or "").strip()
        next_when = str(la.get("next_action_when") or la.get("nextActionWhen") or "").strip()
        next_secs = la.get("next_check_secs") if "next_check_secs" in la else la.get("nextCheckSecs")
        act_kind = la.get("activity_kind") or la.get("activityKind")

        self.record(
            13, "live_activity_api_specificity",
            watched_syms == APPROVED_HALAL_SET
            and len(doing_h) >= 10
            and len(doing_d) >= 10
            and len(next_when) >= 10
            and isinstance(next_secs, (int, float))
            and act_kind in EXPECTED_ACTIVITY_KINDS,
            f"kind={act_kind}, watched={sorted(watched_syms)}, next_secs={next_secs}, headline='{doing_h[:60]}', when='{next_when[:60]}'",
        )

        # Expand Live Activity card to inspect timeline icons and watched streams in real DOM
        cdp.eval("if (typeof toggleCard === 'function') toggleCard('activity', true);")
        time.sleep(0.35)
        self.snap(cdp, "v2_live_activity_specific_icons_1440.png", "Live Activity watched coins countdown and distinct SVG icons", 1440, 1140)

        icon_audit = cdp.eval(r"""
        (() => {
          const card = document.getElementById('card-activity') || document.querySelector('section[data-card="activity"]');
          if (!card) return { found: false };
          const text = card.innerText;
          const svgs = Array.from(card.querySelectorAll('.act-kind-badge svg, [data-activity-kind] svg, .act-icon svg, .act-row svg, tbody tr svg')).map(s => s.innerHTML.trim());
          const uniqueRenderedSvgs = new Set(svgs.filter(Boolean)).size;

          let nonBtcWithBtcIcon = 0;
          let systemRowsChecked = 0;
          for (const row of card.querySelectorAll('tbody tr, .act-tl-item, .act-row, [data-activity-kind]')) {
            const rowTxt = row.textContent || '';
            const focusSym = (row.getAttribute('data-focus-symbol') || '').trim();
            const isBtcRow = focusSym === 'BTC' || /\bBitcoin\b|\(BTC\)/i.test(rowTxt);
            if (!isBtcRow) {
              systemRowsChecked++;
              for (const im of row.querySelectorAll('img')) {
                const alt = (im.getAttribute('alt') || '').toUpperCase();
                if (alt === 'BTC' || alt === 'BITCOIN') nonBtcWithBtcIcon++;
              }
            }
          }

          const kinds = ['calibrating','scanning','holding','entry_ready','trade_buy','trade_sell','learning','reconciling','paused','shield'];
          let helperDistinct = 0;
          const iconMap = (typeof ACTIVITY_ICONS !== 'undefined' && ACTIVITY_ICONS) ? ACTIVITY_ICONS : (window.ACTIVITY_ICONS || null);
          if (iconMap && typeof iconMap === 'object') {
            helperDistinct = new Set(kinds.map(k => String(iconMap[k] || '').trim()).filter(s => s.includes('<svg'))).size;
          }
          return {
            found: true,
            cardTextLen: text.length,
            uniqueRenderedSvgs,
            systemRowsChecked,
            nonBtcWithBtcIcon,
            helperDistinct
          };
        })()
        """)
        act_purity = scan_text(cdp.eval(JS_VISIBLE_TEXT_WALK))
        self.record(
            13, "live_activity_distinct_svg_icons_zero_btc_default",
            icon_audit.get("found") is True
            and icon_audit.get("nonBtcWithBtcIcon", 99) == 0
            and icon_audit.get("helperDistinct", 0) == 10
            and icon_audit.get("uniqueRenderedSvgs", 0) >= 2
            and icon_audit.get("systemRowsChecked", 0) >= 2
            and len(act_purity) == 0,
            f"helperDistinct={icon_audit.get('helperDistinct')}/10, renderedDistinctSvgs={icon_audit.get('uniqueRenderedSvgs')}, systemRowsChecked={icon_audit.get('systemRowsChecked')}, nonBtcWithBtcIcon={icon_audit.get('nonBtcWithBtcIcon')}, purityHits={act_purity}",
        )
        # Req 16 UI check: 10-minute HOLD/BUY/SELL decision chips across all 9 coins + Old History (30d/90d) + Full Market Check + 10m countdown
        dc = st.get("decision_cycle") or st.get("decisionCycle") or la.get("decision_cycle") or la.get("decisionCycle") or {}
        dc_ok, dc_msg = validate_decision_cycle_payload(dc)
        self.record(16, "populated_10m_decision_cycle_api_9coins", dc_ok, dc_msg)

        ui_10m_probe = cdp.eval(r"""
        (() => {
          const card = document.getElementById('card-activity') || document.querySelector('section[data-card="activity"]');
          if (!card) return { found: false };
          // Expand any watching/decision collapse blocks inside Live Activity to inspect all 9 coins & 3 situational checks
          for (const blk of card.querySelectorAll('[data-collapse-key]')) {
            if (blk.getAttribute('data-open') !== '1') {
              blk.querySelector('[data-toggle-collapse]')?.click();
            }
          }
          const txt = card.innerText;
          const allCoinsFound = ['BTC','PAXG','ETH','SOL','LINK','AVAX','LTC','ADA','NEAR'].filter(sym => new RegExp('\\b' + sym + '\\b').test(txt));
          const hasVerdicts = /\b(HOLD|BUY|SELL)\b/.test(txt);
          const hasHistoryCheck = /history|90d|30d/i.test(txt);
          const hasMarketCheck = /market|breadth|order[\s-]flow|PAXG|gold/i.test(txt);
          const has10mCountdown = /10m|10-minute|decision\s+in|\b[0-9]{1,2}:[0-5][0-9]\b|\b[1-9][0-9]{0,2}s\b/i.test(txt);
          return {
            found: true,
            coinsCount: allCoinsFound.length,
            coins: allCoinsFound,
            hasVerdicts,
            hasHistoryCheck,
            hasMarketCheck,
            has10mCountdown
          };
        })()
        """)
        self.snap(cdp, "v2_10m_decision_engine_9coins_1440.png", "Live 10-minute 9-coin HOLD BUY SELL situational engine", 1440, 1180)
        # Re-collapse Live Activity accordions we opened so Overview Row 0 returns to compact height
        cdp.eval(r"""
        (() => {
          const card = document.getElementById('card-activity');
          if (!card) return;
          for (const blk of card.querySelectorAll('[data-collapse-key]')) {
            if (blk.getAttribute('data-open') === '1') {
              blk.querySelector('[data-toggle-collapse]')?.click();
            }
          }
        })()
        """)
        self.record(
            16, "ui_10m_decision_engine_9coins_and_3checks_rendered",
            bool(ui_10m_probe.get("found"))
            and ui_10m_probe.get("coinsCount") == 9
            and bool(ui_10m_probe.get("hasVerdicts"))
            and bool(ui_10m_probe.get("hasHistoryCheck"))
            and bool(ui_10m_probe.get("hasMarketCheck"))
            and bool(ui_10m_probe.get("has10mCountdown")),
            f"probe={ui_10m_probe}",
        )

        cdp.eval("if (typeof toggleCard === 'function') toggleCard('activity', false);")
        time.sleep(0.3)

    def check_req5_inplace_expansion(self, cdp: CdpClient):
        cdp.set_viewport(1440, 1180)
        initial_cards = cdp.eval("""Array.from(document.querySelectorAll('section[data-card]')).filter(el => !el.hidden && el.getAttribute('data-hidden') !== '1').map(el => el.dataset.card)""")

        for target_id in ["activity", "holdings", "coins", "learning", "trades", "statements", "zakat"]:
            if target_id not in initial_cards:
                continue
            cdp.eval(f"toggleCard('{target_id}', true);")
            time.sleep(0.35)
            after_cards = cdp.eval("""
            Array.from(document.querySelectorAll('section[data-card]')).filter(el => !el.hidden && el.getAttribute('data-hidden') !== '1').map(el => {
              const r = el.getBoundingClientRect();
              return { id: el.dataset.card, span: parseInt(el.dataset.colSpan || '12', 10), exp: el.dataset.expanded === '1', top: r.top, left: r.left, width: r.width, height: r.height };
            })
            """)
            slot_ok, slot_msg = verify_inplace_slot(initial_cards, after_cards, target_id)

            # Check visual non-jump: expanded middle/lower card must NOT be visually above index 0!
            c0 = after_cards[0]
            ct = next(c for c in after_cards if c["id"] == target_id)
            visual_order_ok = ct["top"] >= c0["top"] - 1.0 and not (initial_cards.index(target_id) > 0 and ct["top"] == c0["top"] and ct["left"] < c0["left"])

            # Check zero orphan gaps across 12-col desktop grid rows in exact DOM order!
            row_sum = 0
            row_gaps = []
            cur_row = []
            for c in after_cards:
                sp = c["span"]
                if row_sum + sp > 12:
                    row_gaps.append((cur_row[:], 12 - row_sum))
                    cur_row = [f"{c['id']}:{sp}"]
                    row_sum = sp
                else:
                    cur_row.append(f"{c['id']}:{sp}")
                    row_sum += sp
                    if row_sum == 12:
                        cur_row = []
                        row_sum = 0
            if row_sum != 0:
                row_gaps.append((cur_row[:], 12 - row_sum))

            # Purity check while expanded
            exp_hits = scan_text(cdp.eval(JS_VISIBLE_TEXT_WALK))
            if target_id == "learning":
                cdp.eval("document.getElementById('card-learning')?.scrollIntoView({ block: 'center', behavior: 'instant' });")
                time.sleep(0.15)
                self.snap(cdp, "v2_inplace_expand_learning_1440.png", "Aras Learning expanded in-place without jumping to top", 1440, 1180)
                cdp.eval("window.scrollTo({ top: 0, behavior: 'instant' });")
                # Also verify Trades & Protection badge vs body consistency
                trades_consistency = cdp.eval(r"""
                (() => {
                  const pill = (document.getElementById('trades-top-pill')?.textContent || '').trim();
                  const body = (document.getElementById('trades-compact-list')?.textContent || '').trim();
                  const m = pill.match(/^(\d+)\s+fill/i);
                  const count = m ? parseInt(m[1], 10) : 0;
                  const contradicts = count > 0 && /no spot fills yet/i.test(body);
                  return { pill, bodySample: body.slice(0, 80), contradicts };
                })()
                """)
                self.record(
                    6, "trades_card_badge_and_body_single_source_of_truth",
                    not trades_consistency["contradicts"],
                    f"pill='{trades_consistency['pill']}', body='{trades_consistency['bodySample']}'",
                )

            self.record(
                5, f"inplace_expand_zero_gap_{target_id}",
                slot_ok and visual_order_ok and len(row_gaps) == 0 and len(exp_hits) == 0,
                f"{slot_msg}, visual_ok={visual_order_ok}, row_gaps={row_gaps}, purity_hits={exp_hits}",
            )
            cdp.eval(f"toggleCard('{target_id}', false);")
            time.sleep(0.3)

    def check_req12_collapsible_dropdowns(self, cdp: CdpClient, base: str):
        cdp.set_viewport(1440, 1080)
        # 1. Test overflow accordion ([data-toggle-collapse] inside [data-collapse-key]) preserves open state across >= 2 live SSE ticks
        seq_before = http_json(base, "/api/state")[1].get("tickSeq", 0)
        acc_open = cdp.eval(r"""
        (() => {
          const allAcc = Array.from(document.querySelectorAll('[data-collapse-key]')).filter(el => !el.hidden && getComputedStyle(el).display !== 'none');
          if (!allAcc.length) return { count: 0, opened: false };
          const wrap = allAcc[0];
          const key = wrap.getAttribute('data-collapse-key');
          const btn = wrap.querySelector('[data-toggle-collapse]');
          if (wrap.getAttribute('data-open') !== '1' && btn) btn.click();
          return { count: allAcc.length, key, opened: wrap.getAttribute('data-open') === '1' };
        })()
        """)
        wait_for(lambda: http_json(base, "/api/state")[1].get("tickSeq", 0) >= seq_before + 2, timeout=8, desc="2 SSE ticks while accordion open")
        time.sleep(0.2)
        acc_still_open = cdp.eval(f"""document.querySelector('[data-collapse-key="{acc_open.get("key", "")}"]')?.getAttribute('data-open') === '1'""")
        seq_after = http_json(base, "/api/state")[1].get("tickSeq", 0)

        self.record(
            12, "collapsible_accordion_preserves_open_across_sse_ticks",
            acc_open.get("count", 0) >= 2 and bool(acc_open.get("opened")) and bool(acc_still_open),
            f"visible_accordions={acc_open.get('count')}, key='{acc_open.get('key')}', tickSeq {seq_before}->{seq_after}, still_open={acc_still_open}",
        )

        # 2. Test floating dropdown ([data-dd-trigger] inside [data-dropdown]): preserves open across SSE tick, closes on Escape, closes on outside click!
        dd_seq0 = http_json(base, "/api/state")[1].get("tickSeq", 0)
        dd_open = cdp.eval(r"""
        (() => {
          const wrap = Array.from(document.querySelectorAll('.dd-wrap[data-dropdown], [data-dropdown]')).find(el => !el.hidden && getComputedStyle(el).display !== 'none' && el.getBoundingClientRect().width > 0);
          if (!wrap) return { found: false };
          const id = wrap.getAttribute('data-dropdown');
          const trig = wrap.querySelector('[data-dd-trigger]') || wrap.querySelector('button');
          if (wrap.getAttribute('data-open') !== '1' && trig) trig.click();
          return { found: true, id, opened: wrap.getAttribute('data-open') === '1' };
        })()
        """)
        wait_for(lambda: http_json(base, "/api/state")[1].get("tickSeq", 0) >= dd_seq0 + 1, timeout=6, desc="SSE tick while floating dropdown open")
        dd_preserved = cdp.eval(f"""document.querySelector('[data-dropdown="{dd_open.get("id", "")}"]')?.getAttribute('data-open') === '1'""")
        cdp.press_escape()
        time.sleep(0.2)
        dd_esc_closed = cdp.eval(f"""document.querySelector('[data-dropdown="{dd_open.get("id", "")}"]')?.getAttribute('data-open') === '0'""")

        # Re-open and click outside
        cdp.eval(f"""document.querySelector('[data-dropdown="{dd_open.get("id", "")}"] [data-dd-trigger]')?.click()""")
        time.sleep(0.2)
        dd_reopened = cdp.eval(f"""document.querySelector('[data-dropdown="{dd_open.get("id", "")}"]')?.getAttribute('data-open') === '1'""")
        cdp.click_at(8, 300)
        time.sleep(0.2)
        dd_outside_closed = cdp.eval(f"""document.querySelector('[data-dropdown="{dd_open.get("id", "")}"]')?.getAttribute('data-open') === '0'""")

        self.record(
            12, "floating_dropdown_sse_preserve_escape_and_outside_close",
            bool(dd_open.get("found")) and bool(dd_open.get("opened")) and bool(dd_preserved) and bool(dd_esc_closed) and bool(dd_reopened) and bool(dd_outside_closed),
            f"dd='{dd_open.get('id')}', sse_preserved={dd_preserved}, esc_closed={dd_esc_closed}, reopened={dd_reopened}, outside_closed={dd_outside_closed}",
        )

    def check_req14_secure_pause(self, cdp: CdpClient, base: str):
        cdp.set_viewport(1440, 1040)
        cdp.eval("window.scrollTo({ top: 0, behavior: 'instant' });")
        time.sleep(0.1)
        btn_rect = cdp.eval(r"""
        (() => {
          const b = document.getElementById('btn-toggle-pause') || document.querySelector('[data-pause-btn], [data-secure-pause]');
          if (!b) return null;
          const r = b.getBoundingClientRect();
          return { x: r.left + r.width / 2, y: r.top + r.height / 2, w: r.width, h: r.height };
        })()
        """)
        if not btn_rect:
            self.record(14, "secure_pause_button_present", False, "Pause button not found")
            return

        paused_initial = http_json(base, "/api/state")[1].get("engine", {}).get("paused")

        # 1. Short accidental click (< 300ms: 110ms) -> MUST NOT change paused state!
        cdp.mouse_down(btn_rect["x"], btn_rect["y"])
        time.sleep(0.11)
        cdp.mouse_up(btn_rect["x"], btn_rect["y"])
        time.sleep(0.35)
        paused_after_short = http_json(base, "/api/state")[1].get("engine", {}).get("paused")
        self.record(
            14, "secure_pause_ignores_short_accidental_click",
            paused_after_short == paused_initial,
            f"110ms click: paused {paused_initial} -> {paused_after_short} (must stay {paused_initial})",
        )

        # 2. Intentional press-and-hold (~1150ms) -> MUST toggle paused state!
        cdp.mouse_down(btn_rect["x"], btn_rect["y"])
        time.sleep(1.18)
        cdp.mouse_up(btn_rect["x"], btn_rect["y"])
        flipped = False
        try:
            wait_for(
                lambda: http_json(base, "/api/state")[1].get("engine", {}).get("paused") != paused_initial,
                timeout=4.0, desc="secure pause hold flip",
            )
            flipped = True
        except TimeoutError:
            flipped = False
        paused_after_hold = http_json(base, "/api/state")[1].get("engine", {}).get("paused")
        self.record(
            14, "secure_pause_activates_on_1000ms_hold",
            flipped and (paused_after_hold is not paused_initial),
            f"1180ms hold: paused {paused_initial} -> {paused_after_hold}",
        )

        # If currently paused, hold again so engine is active for live tests
        if paused_after_hold is True:
            btn_rect2 = cdp.eval("""(() => { const b = document.getElementById('btn-toggle-pause') || document.querySelector('[data-pause-btn]'); const r = b.getBoundingClientRect(); return {x: r.left+r.width/2, y: r.top+r.height/2}; })()""")
            cdp.mouse_down(btn_rect2["x"], btn_rect2["y"])
            time.sleep(1.18)
            cdp.mouse_up(btn_rect2["x"], btn_rect2["y"])
            time.sleep(0.35)

    def check_req11_and_top_center_toasts(self, cdp: CdpClient, base: str):
        _, st_before = http_json(base, "/api/state")
        cal_before = st_before.get("calibration_status") or st_before.get("calibrationStatus") or {}
        run_before = cal_before.get("run_id") or cal_before.get("runId") or 0
        learn_before = (st_before.get("learning") or {}).get("atomsMinted", (st_before.get("learning") or {}).get("atoms_minted", 0))

        # Click manual Recalibrate button in UI
        clicked_recal = cdp.eval(r"""
        (() => {
          const btn = document.getElementById('btn-activity-recalibrate')
            || document.getElementById('btn-learning-recalibrate')
            || document.getElementById('btn-recalibrate')
            || document.querySelector('[data-recalibrate], [data-action="recalibrate"]')
            || Array.from(document.querySelectorAll('button')).find(b => /recalibrate/i.test(b.textContent));
          if (!btn) return { found: false };
          btn.click();
          return { found: true, id: btn.id || btn.textContent.trim() };
        })()
        """)
        if not clicked_recal.get("found"):
            # Check inside Settings or expanded Live Activity
            cdp.eval("toggleCard('activity', true);")
            time.sleep(0.25)
            clicked_recal = cdp.eval(r"""
            (() => {
              const btn = document.getElementById('btn-recalibrate')
                || document.querySelector('[data-recalibrate], [data-action="recalibrate"]')
                || Array.from(document.querySelectorAll('button')).find(b => /recalibrate/i.test(b.textContent));
              if (!btn) return { found: false };
              btn.click();
              return { found: true, id: btn.id || btn.textContent.trim() };
            })()
            """)

        time.sleep(0.18)
        _, st_mid = http_json(base, "/api/state")
        cal_mid = st_mid.get("calibration_status") or st_mid.get("calibrationStatus") or {}
        run_mid = cal_mid.get("run_id") or cal_mid.get("runId") or 0

        self.record(
            11, "manual_recalibrate_button_triggers_api_and_progress",
            bool(clicked_recal.get("found")) and (run_mid > run_before or cal_mid.get("trigger") == "manual"),
            f"btn={clicked_recal}, run_id {run_before}->{run_mid}, trigger={cal_mid.get('trigger')}, stage={cal_mid.get('stage')}",
        )

        # Wait for recalibration to reach ready
        try:
            wait_for(
                lambda: (http_json(base, "/api/state")[1].get("calibration_status") or {}).get("stage") == "ready",
                timeout=10.0, desc="manual recalibrate ready",
            )
        except TimeoutError:
            pass

        _, st_after_recal = http_json(base, "/api/state")
        learn_after = (st_after_recal.get("learning") or {}).get("atomsMinted", (st_after_recal.get("learning") or {}).get("atoms_minted", 0))
        self.record(
            11, "manual_recalibrate_preserves_learned_state",
            learn_after >= learn_before,
            f"atomsMinted {learn_before} -> {learn_after} (never wiped)",
        )

        # Req 15A: Verify top-center toast alignment across 1440, 768, 390 AND zero bottom-right toasts!
        for w in [1440, 768, 390]:
            cdp.set_viewport(w, 960)
            # Trigger recalibrate so live top-center toast is actively visible at this width
            http_json(base, "/api/aras/recalibrate", "POST", {"trigger": "manual"})
            time.sleep(0.25)
            t_probe = cdp.eval(r"""
            (() => {
              let bottomRight = [];
              for (const el of document.querySelectorAll('[class*="toast"], [id*="toast"], [data-toast], [role="status"], [role="alert"]')) {
                const cs = getComputedStyle(el);
                if (cs.position === 'fixed') {
                  const r = el.getBoundingClientRect();
                  if (r.height > 8 && r.top > window.innerHeight * 0.55 && r.right > window.innerWidth * 0.65) {
                    bottomRight.push({ id: el.id || el.className, top: r.top, left: r.left });
                  }
                }
              }
              const sels = ['#cal-toast-banner', '#toast-region', '[data-calibration-toast]', '[data-toast]', '.notif-toast', '.cal-toast', '.toast-card', '.toast', '#toast-host', '#top-toast-host'];
              for (const s of sels) {
                for (const el of document.querySelectorAll(s)) {
                  const cs = getComputedStyle(el);
                  if (el.hidden || cs.display === 'none' || cs.visibility === 'hidden' || parseFloat(cs.opacity) < 0.05) continue;
                  const r = el.getBoundingClientRect();
                  if (r.width > 60 && r.height > 20) {
                    return { found: true, sel: s, rect: { left: r.left, top: r.top, width: r.width, height: r.height }, bottomRight };
                  }
                }
              }
              return { found: false, bottomRight };
            })()
            """)
            tc_ok, tc_msg = check_toast_top_center(t_probe.get("rect"), w, tol_px=4.0)
            br = t_probe.get("bottomRight") or []
            self.record(
                15, f"top_center_toast_alignment_{w}px",
                tc_ok and len(br) == 0,
                f"{tc_msg}, bottom_right_toasts={br}",
            )

        cdp.set_viewport(1440, 1080)
        cdp.eval("if (typeof toggleCard === 'function') toggleCard('activity', false);")
        time.sleep(0.25)

    def check_req15_notification_center(self, cdp: CdpClient, base: str):
        cdp.set_viewport(1440, 1080)

        # 1. Dedup check: after startup + multiple manual recalibrations, `aras_calibration` must exist once with occurrences >= 2!
        _, n_resp = http_json(base, "/api/notifications")
        nlist = n_resp if isinstance(n_resp, list) else (n_resp.get("notifications") or [])
        cal_rows = [n for n in nlist if n.get("dedup_key") == "aras_calibration" or n.get("dedupKey") == "aras_calibration"]
        self.record(
            15, "notification_dedup_in_place_occurrences",
            len(cal_rows) == 1 and int(cal_rows[0].get("occurrences", 1)) >= 2,
            f"aras_calibration rows={len(cal_rows)}, occurrences={cal_rows[0].get('occurrences') if cal_rows else None}",
        )

        # 2. Open Notification Center bell -> test Escape closes -> reopen -> outside click closes -> reopen
        bell_open = cdp.eval(r"""
        (() => {
          const b = document.getElementById('notif-bell-btn') || document.getElementById('btn-notifications')
            || document.querySelector('[data-notif-toggle], [data-open-notifications], [aria-label*="Notification" i]');
          if (!b) return { found: false };
          b.click();
          return { found: true, id: b.id || b.className };
        })()
        """)
        time.sleep(0.25)

        def is_nc_open():
            return bool(cdp.eval(r"""
            (() => {
              const p = document.getElementById('notif-center-panel') || document.getElementById('notif-center')
                || document.getElementById('notification-center') || document.getElementById('notif-panel')
                || document.querySelector('[data-notif-panel], .notif-panel, .notif-drawer, .notif-sheet');
              if (!p || p.hidden || p.getAttribute('data-hidden') === '1') return false;
              const cs = getComputedStyle(p);
              return cs.display !== 'none' && cs.visibility !== 'hidden' && parseFloat(cs.opacity) > 0.1 && p.getBoundingClientRect().width > 80;
            })()
            """))

        opened_1 = bell_open.get("found") and is_nc_open()
        if opened_1:
            self.snap(cdp, "v2_notification_center_open_1440.png", "Notification Center open with deduplicated lifecycle controls", 1440, 1080)
            nc_hits = scan_text(cdp.eval(JS_VISIBLE_TEXT_WALK))
        else:
            nc_hits = [("notif_center_not_open", [])]

        cdp.press_escape()
        time.sleep(0.25)
        closed_on_esc = not is_nc_open()

        # Re-open and click outside (top-left neutral margin at x=12, y=300)
        cdp.eval("""(document.getElementById('notif-bell-btn') || document.getElementById('btn-notifications') || document.querySelector('[data-notif-toggle], [data-open-notifications], [aria-label*="Notification" i]'))?.click()""")
        time.sleep(0.25)
        opened_2 = is_nc_open()
        cdp.click_at(8, 420)
        time.sleep(0.25)
        closed_on_outside = not is_nc_open()

        self.record(
            15, "notification_center_open_escape_outside_click_and_purity",
            opened_1 and closed_on_esc and opened_2 and closed_on_outside and len(nc_hits) == 0,
            f"open1={opened_1}, esc_close={closed_on_esc}, open2={opened_2}, outside_close={closed_on_outside}, purity={nc_hits}",
        )

        # 3. Pipeline Auto-Resolve test: resolve quarantined flow in Statements -> check linked notification auto-resolves!
        _, st_pre_flow = http_json(base, "/api/state")
        if st_pre_flow.get("flows", {}).get("hasQuarantined"):
            cdp.eval("toggleCard('statements', true);")
            time.sleep(0.25)
            cdp.eval("""document.querySelector('[data-resolve-flow="transfer"]')?.click()""")
            time.sleep(0.35)
            cdp.eval("toggleCard('statements', false);")
            time.sleep(0.2)
        _, n_after_flow = http_json(base, "/api/notifications")
        nlist_af = n_after_flow if isinstance(n_after_flow, list) else (n_after_flow.get("notifications") or [])
        resolved_any = any(n.get("resolved") is True for n in nlist_af)
        self.record(
            15, "notification_pipeline_auto_resolve",
            resolved_any,
            f"resolved_notifications={[n.get('dedup_key') or n.get('title') for n in nlist_af if n.get('resolved')]}",
        )

        # 4. Mark single read -> Mark all read -> Dismiss -> Clear all -> Reload persistence
        active_notifs = [n for n in nlist_af if not n.get("dismissed")]
        if len(active_notifs) < 2:
            # Trigger a recalibrate + pause/resume or simulated deposit so we have >= 2 active notifications
            http_json(base, "/api/flows/simulate-deposit", "POST", {"amountUsd": 250})
            http_json(base, "/api/aras/recalibrate", "POST", {"trigger": "manual"})
            time.sleep(0.4)
            _, n_after_flow = http_json(base, "/api/notifications")
            nlist_af = n_after_flow if isinstance(n_after_flow, list) else (n_after_flow.get("notifications") or [])
            active_notifs = [n for n in nlist_af if not n.get("dismissed")]

        target_n = active_notifs[0] if active_notifs else {}
        nid = target_n.get("id")
        ndedup = target_n.get("dedup_key") or target_n.get("dedupKey")

        # Mark read via UI or endpoint + verify DOM sync
        st_mr, _ = http_json(base, "/api/notifications/action", "POST", {"action": "mark_read", "id": nid, "dedup_key": ndedup})
        _, n_mr = http_json(base, "/api/notifications")
        nl_mr = n_mr if isinstance(n_mr, list) else (n_mr.get("notifications") or [])
        mr_ok = st_mr == 200 and any((n.get("id") == nid or n.get("dedup_key") == ndedup) and n.get("read") is True for n in nl_mr)

        # Dismiss single
        st_dm, _ = http_json(base, "/api/notifications/action", "POST", {"action": "dismiss", "id": nid, "dedup_key": ndedup})
        _, n_dm = http_json(base, "/api/notifications")
        nl_dm = n_dm if isinstance(n_dm, list) else (n_dm.get("notifications") or [])
        dm_ok = st_dm == 200 and all(n.get("dismissed") is True for n in nl_dm if (n.get("id") == nid and nid is not None))

        # Mark all read via UI button inside Notification Center (or API fallback check)
        cdp.eval("""(document.getElementById('notif-bell-btn') || document.getElementById('btn-notifications') || document.querySelector('[data-notif-toggle], [data-open-notifications], [aria-label*="Notification" i]'))?.click()""")
        time.sleep(0.25)
        clicked_mar = cdp.eval(r"""
        (() => {
          const b = document.querySelector('[data-notif-action="mark_all_read"], #btn-notif-mark-all, #notif-mark-all')
            || Array.from(document.querySelectorAll('button')).find(el => /mark all read/i.test(el.textContent));
          if (b) { b.click(); return true; }
          return false;
        })()
        """)
        if not clicked_mar:
            http_json(base, "/api/notifications/action", "POST", {"action": "mark_all_read"})
        time.sleep(0.3)
        _, n_mar = http_json(base, "/api/notifications")
        nl_mar = n_mar if isinstance(n_mar, list) else (n_mar.get("notifications") or [])
        mar_ok = all(n.get("read") is True for n in nl_mar if not n.get("dismissed"))

        # Clear all via UI button inside Notification Center
        clicked_ca = cdp.eval(r"""
        (() => {
          const b = document.querySelector('[data-notif-action="clear_all"], #btn-notif-clear-all, #notif-clear-all')
            || Array.from(document.querySelectorAll('button')).find(el => /clear all/i.test(el.textContent));
          if (b) { b.click(); return true; }
          return false;
        })()
        """)
        if not clicked_ca:
            http_json(base, "/api/notifications/action", "POST", {"action": "clear_all"})
        time.sleep(0.3)

        # Reload page and verify cleared items STAY gone across reload AND active engine is NOT silently paused!
        paused_pre_reload = http_json(base, "/api/state")[1].get("engine", {}).get("paused")
        cdp.call("Page.reload", {})
        wait_for(lambda: cdp.eval("window.__SBTA_LIVE_READY__ === true"), timeout=15, desc="reload after clear_all")
        time.sleep(0.35)
        st_post_reload = http_json(base, "/api/state")[1]
        paused_post_reload = st_post_reload.get("engine", {}).get("paused")
        _, n_after_reload = http_json(base, "/api/notifications")
        nl_rel = n_after_reload if isinstance(n_after_reload, list) else (n_after_reload.get("notifications") or [])
        remaining_active = [n for n in nl_rel if not n.get("dismissed") and n.get("dedup_key") != "aras_calibration"]

        self.record(
            14, "page_reload_preserves_active_engine_pause_state",
            paused_post_reload == paused_pre_reload,
            f"paused across reload: {paused_pre_reload} -> {paused_post_reload}",
        )

        self.record(
            15, "notification_lifecycle_read_dismiss_markall_clearall_reload",
            mr_ok and dm_ok and mar_ok and clicked_mar and clicked_ca and len(remaining_active) == 0,
            f"mark_read={mr_ok}, dismiss={dm_ok}, mark_all_ui={clicked_mar}/{mar_ok}, clear_all_ui={clicked_ca}, post_reload_undismissed={len(remaining_active)} ({[n.get('dedup_key') for n in remaining_active]})",
        )

    def check_req10_unified_exchange_key(self, cdp: CdpClient, base: str):
        cdp.eval("""(document.getElementById('open-settings-btn') || document.querySelector('[data-open-settings]'))?.click()""")
        time.sleep(0.3)
        self.snap(cdp, "v2_settings_unified_key_1440.png", "Settings with profile name floating back and unified API key", 1440, 1080)

        key_audit = cdp.eval(r"""
        (() => {
          const settingsRoot = document.getElementById('view-settings') || document.querySelector('[data-view="settings"]') || document.body;
          const isVis = (el) => {
            while (el && el !== document.documentElement) {
              if (el.hidden || el.getAttribute('data-hidden') === '1') return false;
              const cs = getComputedStyle(el);
              if (cs.display === 'none' || cs.visibility === 'hidden') return false;
              el = el.parentElement;
            }
            return true;
          };
          const venueSelectors = Array.from(settingsRoot.querySelectorAll('[data-env-set], select[name*="venue" i], input[name*="venue" i], [data-venue-select]')).filter(isVis);
          const splitButtons = Array.from(settingsRoot.querySelectorAll('button, [role="tab"], label')).filter(el => isVis(el) && /\b(spot\s+testnet|official\s+live|testnet\s+vs)\b/i.test(el.textContent.trim()) && el.tagName !== 'P');
          const inputs = Array.from(settingsRoot.querySelectorAll('input')).filter(el => isVis(el) && /key|secret/i.test((el.id || '') + ' ' + (el.placeholder || '') + ' ' + (el.name || '') + ' ' + (el.getAttribute('aria-label') || '')));
          return {
            venueSelectorsCount: venueSelectors.length,
            splitButtons: splitButtons.map(b => b.textContent.trim().slice(0, 40)),
            keyInputsCount: inputs.length,
            keyInputIds: inputs.map(i => i.id || i.name || i.placeholder)
          };
        })()
        """)
        settings_hits = scan_text(cdp.eval(JS_VISIBLE_TEXT_WALK))

        # Test backend unified endpoint without passing `venue`
        st_save, save_res = http_json(
            base, "/api/settings/binance/save", "POST",
            {"apiKey": "invalid_verifier_probe_key_0000", "apiSecret": "invalid_verifier_probe_sec_0000"},
        )
        res_text = json.dumps(save_res)
        save_purity = scan_text(res_text)
        no_venue_required_err = "missing field `venue`" not in res_text and "venue is required" not in res_text.lower()

        self.record(
            10, "unified_exchange_key_ui_and_auto_detect_backend",
            key_audit["venueSelectorsCount"] == 0
            and len(key_audit["splitButtons"]) == 0
            and key_audit["keyInputsCount"] == 2
            and len(settings_hits) == 0
            and no_venue_required_err
            and len(save_purity) == 0,
            f"venueSelectors={key_audit['venueSelectorsCount']}, splitBtns={key_audit['splitButtons']}, keyInputs={key_audit['keyInputIds']}, api_status={st_save}, no_venue_err={no_venue_required_err}, purity={settings_hits + save_purity}",
        )

    def check_req4_profile_and_calendar_greeting(self, cdp: CdpClient, base: str):
        # We are currently in Settings; find Profile Name input, enter "Tariq", save!
        set_name = cdp.eval(r"""
        (() => {
          const inp = document.getElementById('inp-user-name') || document.getElementById('input-user-name')
            || document.getElementById('user-name-input') || document.getElementById('pref-user-name')
            || document.querySelector('input[data-user-name], input[name="user_name"], input[placeholder*="name" i]');
          if (!inp) return { found: false };
          inp.focus();
          inp.value = 'Tariq';
          inp.dispatchEvent(new Event('input', { bubbles: true }));
          inp.dispatchEvent(new Event('change', { bubbles: true }));
          const saveBtn = document.getElementById('btn-save-user-name') || document.getElementById('btn-save-name')
            || document.getElementById('btn-save-profile') || document.querySelector('[data-save-name], [data-save-profile]');
          if (saveBtn) saveBtn.click();
          inp.blur();
          return { found: true, id: inp.id || inp.placeholder, clickedSave: !!saveBtn };
        })()
        """)
        time.sleep(0.35)

        # Return to Overview via Floating Back Button
        cdp.eval("""(document.getElementById('floating-back-btn') || document.getElementById('back-overview-btn') || document.querySelector('[data-back-overview]'))?.click()""")
        time.sleep(0.3)

        _, st = http_json(base, "/api/state")
        hijri = st.get("hijri_calendar") or st.get("hijriCalendar") or {}
        hijri_month = str(hijri.get("month_name") or hijri.get("monthName") or "")
        hijri_year = str(hijri.get("year") or "")

        greet_probe = cdp.eval(r"""
        (() => {
          const txt = document.body.innerText;
          const hasSalutation = /Good\s+(morning|afternoon|evening),\s*Tariq/i.test(txt);
          const hasGregorian = /\b202\d\b/.test(txt);
          const hasHijri = /\b144\d\b|\bAH\b|Muharram|Safar|Rabi|Jumada|Rajab|Sha|Ramadan|Shawwal|Qi'dah|Qadah|Hijjah/i.test(txt);
          return { hasSalutation, hasGregorian, hasHijri };
        })()
        """)
        self.record(
            4, "profile_name_and_live_gregorian_hijri_greeting",
            bool(set_name.get("found"))
            and greet_probe["hasSalutation"]
            and greet_probe["hasGregorian"]
            and greet_probe["hasHijri"]
            and bool(hijri_month) and bool(hijri_year),
            f"input={set_name}, greet={greet_probe}, api_hijri='{hijri.get('formatted', hijri_month + ' ' + hijri_year)}'",
        )

        # Reload page and verify "Tariq" persists immediately!
        cdp.call("Page.reload", {})
        wait_for(lambda: cdp.eval("window.__SBTA_LIVE_READY__ === true"), timeout=15, desc="reload after name save")
        time.sleep(0.3)
        persisted_reload = cdp.eval("""/Good\\s+(morning|afternoon|evening),\\s*Tariq/i.test(document.body.innerText)""")
        self.record(4, "profile_name_persists_across_reload", bool(persisted_reload), f"persisted_on_reload={persisted_reload}")

    def check_req9_card_drag_and_drop(self, cdp: CdpClient, base: str):
        cdp.set_viewport(1440, 1180)
        cdp.eval("window.scrollTo({ top: 0, behavior: 'instant' });")
        time.sleep(0.1)
        order_before = cdp.eval("""Array.from(document.querySelectorAll('section[data-card]')).filter(el => !el.hidden && el.getAttribute('data-hidden') !== '1').map(el => el.dataset.card)""")

        handles = cdp.eval(r"""
        (() => {
          const cards = Array.from(document.querySelectorAll('section[data-card]')).filter(el => !el.hidden && el.getAttribute('data-hidden') !== '1');
          return cards.map(c => {
            const h = c.querySelector('.card-drag-handle, [data-drag-card], [data-drag-handle], .drag-handle, [aria-label*="drag" i], [aria-label*="reorder" i]');
            if (!h) return null;
            const r = h.getBoundingClientRect();
            const cr = c.getBoundingClientRect();
            // Check ::before / ::after hit target if visual icon is smaller
            const b4 = getComputedStyle(h, '::before');
            const hitW = Math.max(r.width, parseFloat(b4.width) || 0);
            const hitH = Math.max(r.height, parseFloat(b4.height) || 0);
            return {
              card: c.dataset.card,
              expanded: c.dataset.expanded === '1',
              hx: r.left + r.width / 2,
              hy: r.top + r.height / 2,
              hitW, hitH,
              cx: cr.left + cr.width / 2,
              cy: cr.top + cr.height / 2
            };
          });
        })()
        """)
        if not handles or any(h is None for h in handles) or len(handles) < 4:
            self.record(9, "card_drag_handles_present", False, f"Missing drag handles on cards: {handles}")
            return order_before

        min_hit = min(min(h["hitW"], h["hitH"]) for h in handles)
        self.record(9, "card_drag_handle_hit_target_ge_44", min_hit >= 43.5, f"min_handle_hit={min_hit:.1f}px across {len(handles)} cards")

        # 1. Click drag handle without moving -> MUST NOT expand card!
        src = handles[2]  # e.g., holdings
        dst = handles[0]  # e.g., portfolio
        cdp.click_at(src["hx"], src["hy"], hold_sec=0.05)
        time.sleep(0.2)
        exp_after_click = cdp.eval(f"""document.querySelector('section[data-card="{src["card"]}"]')?.dataset.expanded === '1'""")

        # 2. Drag card[2] handle smoothly onto card[0] center via pointer/mouse drag sequence
        cdp.mouse_down(src["hx"], src["hy"])
        time.sleep(0.08)
        steps = 14
        for i in range(1, steps + 1):
            t = i / steps
            mx = src["hx"] + (dst["cx"] - src["hx"]) * t
            my = src["hy"] + (dst["cy"] - src["hy"]) * t
            cdp.mouse_move(mx, my, buttons=1)
            time.sleep(0.025)
        time.sleep(0.08)
        cdp.mouse_up(dst["cx"], dst["cy"])
        time.sleep(0.45)

        order_after = cdp.eval("""Array.from(document.querySelectorAll('section[data-card]')).filter(el => !el.hidden && el.getAttribute('data-hidden') !== '1').map(el => el.dataset.card)""")
        # If HTML5 dragstart/drop is used instead of pointermove, test HTML5 DataTransfer fallback ONLY if mouse drag didn't fire HTML5 dragstart in headless CDP
        drag_method = "pointer_mouse"
        if order_after == order_before:
            cdp.eval(f"""
            (() => {{
              const srcH = document.querySelector('section[data-card="{src["card"]}"] [data-drag-handle], section[data-card="{src["card"]}"] .card-drag-handle, section[data-card="{src["card"]}"] .drag-handle');
              const srcCard = document.querySelector('section[data-card="{src["card"]}"]');
              const dstCard = document.querySelector('section[data-card="{dst["card"]}"]');
              if (!srcH || !dstCard) return;
              const dt = new DataTransfer();
              (srcH.draggable ? srcH : srcCard).dispatchEvent(new DragEvent('dragstart', {{ bubbles: true, cancelable: true, dataTransfer: dt }}));
              dstCard.dispatchEvent(new DragEvent('dragover', {{ bubbles: true, cancelable: true, dataTransfer: dt, clientX: {dst["cx"]}, clientY: {dst["cy"]} }}));
              dstCard.dispatchEvent(new DragEvent('drop', {{ bubbles: true, cancelable: true, dataTransfer: dt, clientX: {dst["cx"]}, clientY: {dst["cy"]} }}));
              (srcH.draggable ? srcH : srcCard).dispatchEvent(new DragEvent('dragend', {{ bubbles: true, cancelable: true, dataTransfer: dt }}));
            }})()
            """)
            time.sleep(0.4)
            order_after = cdp.eval("""Array.from(document.querySelectorAll('section[data-card]')).filter(el => !el.hidden && el.getAttribute('data-hidden') !== '1').map(el => el.dataset.card)""")
            drag_method = "html5_dragevent"

        exp_after_drag = cdp.eval(f"""document.querySelector('section[data-card="{src["card"]}"]')?.dataset.expanded === '1'""")
        still_dragging_cls = cdp.eval(f"""document.querySelector('section[data-card="{src["card"]}"]')?.classList.contains('is-dragging')""")
        reordered_ok = (
            order_after != order_before
            and set(order_after) == set(order_before)
            and order_after.index(src["card"]) < order_before.index(src["card"])
            and not exp_after_click
            and not exp_after_drag
            and not still_dragging_cls
        )
        self.snap(cdp, "v2_drag_reordered_cards_1440.png", "Cards reordered via drag handle without accidental expansion", 1440, 1180)
        self.record(
            9, "card_drag_reorders_without_accidental_expansion",
            reordered_ok,
            f"method={drag_method}, {src['card']} moved {order_before.index(src['card'])}->{order_after.index(src['card']) if src['card'] in order_after else -1}, exp_click={exp_after_click}, exp_drag={exp_after_drag}, stuck_dragging={still_dragging_cls}, order={order_after}",
        )

        # Reload page -> verify custom order persists!
        cdp.call("Page.reload", {})
        wait_for(lambda: cdp.eval("window.__SBTA_LIVE_READY__ === true"), timeout=15, desc="reload after card drag")
        time.sleep(0.35)
        order_reloaded = cdp.eval("""Array.from(document.querySelectorAll('section[data-card]')).filter(el => !el.hidden && el.getAttribute('data-hidden') !== '1').map(el => el.dataset.card)""")
        self.record(
            9, "card_drag_order_persists_across_reload",
            order_reloaded == order_after and order_reloaded != order_before,
            f"reloaded_order={order_reloaded}",
        )
        return order_reloaded

    def check_req3_req8_multiwidth_both_themes(self, cdp: CdpClient):
        widths = [390, 768, 960, 1280, 1440]

        for theme in ["dark", "light"]:
            # Switch theme ONLY via the page's real theme toggle button!
            cdp.set_viewport(1440, 1080)
            clicked_theme = cdp.eval(f"""
            (() => {{
              const b = document.querySelector('[data-theme-set="{theme}"]');
              if (!b) return false;
              b.click();
              return true;
            }})()
            """)
            time.sleep(0.35)
            if theme == "light":
                shot_light = self.snap(cdp, "v2_overview_light_1440.png", "Crisp daylight light mode switched via page toggle", 1440, 1180)
                self.check_req2_purity_palette_m3e(cdp, shot_light, is_light=True)

            for w in widths:
                cdp.set_viewport(w, 1020)
                time.sleep(0.22)

                # Audit Overview at width w
                ov_audit = cdp.eval(r"""
                (() => {
                  const docOverflow = document.documentElement.scrollWidth > document.documentElement.clientWidth + 1
                    || document.body.scrollWidth > document.documentElement.clientWidth + 1;
                  const topBar = document.querySelector('header, .topbar, .app-topbar, #topbar, [data-topbar]');
                  const floatingPills = Array.from(document.querySelectorAll('.floating-pill, [data-floating-pill], nav.pill-bar, .top-pill')).filter(el => {
                    const cs = getComputedStyle(el);
                    return !el.hidden && cs.display !== 'none' && cs.visibility !== 'hidden';
                  });
                  const chromeRoots = Array.from(new Set([topBar, ...floatingPills].filter(Boolean)));
                  const topBarOverflow = chromeRoots.length === 0 ? true : chromeRoots.some(rEl => rEl.scrollWidth > rEl.clientWidth + 1.5 || rEl.getBoundingClientRect().right > window.innerWidth + 1.5 || rEl.getBoundingClientRect().left < -1.5);

                  // Collect visible interactive controls inside topbar & floating pill(s)
                  const ctrlSet = new Set();
                  for (const root of (chromeRoots.length ? chromeRoots : [document.body])) {
                    for (const el of root.querySelectorAll('button, a, [role="button"], [role="tab"]')) ctrlSet.add(el);
                  }
                  const ctrls = Array.from(ctrlSet).filter(el => {
                    if (el.hidden) return false;
                    let cur = el;
                    while (cur && cur !== document.documentElement) {
                      const cs = getComputedStyle(cur);
                      if (cur.hidden || cs.display === 'none' || cs.visibility === 'hidden' || parseFloat(cs.opacity) === 0) return false;
                      cur = cur.parentElement;
                    }
                    const r = el.getBoundingClientRect();
                    return r.width > 1 && r.height > 1;
                  });
                  const boxes = ctrls.map((el, i) => {
                    const r = el.getBoundingClientRect();
                    const b4 = getComputedStyle(el, '::before');
                    const af = getComputedStyle(el, '::after');
                    const hitW = Math.max(r.width, parseFloat(b4.width) || 0, parseFloat(af.width) || 0);
                    const hitH = Math.max(r.height, parseFloat(b4.height) || 0, parseFloat(af.height) || 0);
                    return {
                      id: el.id || el.getAttribute('data-theme-set') || el.getAttribute('aria-label') || el.textContent.trim().slice(0,18) || ('btn'+i),
                      left: r.left, top: r.top, right: r.right, bottom: r.bottom,
                      w: r.width, h: r.height, hitW, hitH,
                      outOfBounds: r.left < -1 || r.right > window.innerWidth + 1.5
                    };
                  });
                  return {
                    innerW: window.innerWidth,
                    scrollW: document.documentElement.scrollWidth,
                    docOverflow,
                    topBarOverflow,
                    boxes
                  };
                })()
                """)
                overlaps = detect_box_overlaps(ov_audit["boxes"])
                oob = [b["id"] for b in ov_audit["boxes"] if b["outOfBounds"]]
                small_hits = [(b["id"], round(b["hitW"], 1), round(b["hitH"], 1)) for b in ov_audit["boxes"] if b["hitW"] < 43.5 or b["hitH"] < 43.5]
                purity_w = scan_text(cdp.eval(JS_VISIBLE_TEXT_WALK))

                if w == 390 and theme == "dark":
                    self.snap(cdp, "v2_mobile_overview_dark_390.png", "Mobile 390px overview floating pill zero overflow", 390, 960)
                elif w == 768 and theme == "dark":
                    self.snap(cdp, "v2_tablet_overview_dark_768.png", "Tablet 768px adaptive grid layout in dark mode", 768, 1020)

                req_num = 3 if w == 390 else 2
                self.record(
                    req_num, f"overview_layout_pill_hitareas_{theme}_{w}px",
                    clicked_theme
                    and ov_audit["innerW"] == w
                    and not ov_audit["docOverflow"]
                    and not ov_audit["topBarOverflow"]
                    and len(overlaps) == 0
                    and len(oob) == 0
                    and len(small_hits) == 0
                    and len(purity_w) == 0,
                    f"scrollW={ov_audit['scrollW']}/{w}, topOverflow={ov_audit['topBarOverflow']}, overlaps={overlaps}, oob={oob}, smallHits(<44px)={small_hits}, purity={purity_w}",
                )

                # Req 8: Open Settings at width w -> verify Floating Back button + top bar + click Back navigates to Overview!
                cdp.eval("""(document.getElementById('open-settings-btn') || document.querySelector('[data-open-settings]'))?.click()""")
                time.sleep(0.25)

                back_audit = cdp.eval(r"""
                (() => {
                  const backBtn = document.getElementById('floating-back-btn') || document.getElementById('back-overview-btn')
                    || document.querySelector('[data-back-overview], .floating-back-btn');
                  if (!backBtn) return { found: false };
                  const cs = getComputedStyle(backBtn);
                  if (backBtn.hidden || cs.display === 'none' || cs.visibility === 'hidden') return { found: false };
                  const r = backBtn.getBoundingClientRect();
                  const b4 = getComputedStyle(backBtn, '::before');
                  const hitW = Math.max(r.width, parseFloat(b4.width) || 0);
                  const hitH = Math.max(r.height, parseFloat(b4.height) || 0);
                  const docOverflow = document.documentElement.scrollWidth > document.documentElement.clientWidth + 1;
                  return {
                    found: true,
                    left: r.left, top: r.top, right: r.right, bottom: r.bottom,
                    hitW, hitH,
                    onLeftSide: r.left >= 0 && (r.left + r.width / 2) < window.innerWidth * 0.5,
                    docOverflow
                  };
                })()
                """)
                if w == 390 and theme == "dark":
                    self.snap(cdp, "v2_mobile_settings_back_390.png", "Mobile 390px Settings floating Back pill and unified key", 390, 960)

                if back_audit.get("found"):
                    cdp.click_at(
                        (back_audit["left"] + back_audit["right"]) / 2.0,
                        (back_audit["top"] + back_audit["bottom"]) / 2.0,
                    )
                    time.sleep(0.25)
                on_overview_after_back = cdp.eval(r"""
                (() => {
                  const ov = document.getElementById('view-overview') || document.querySelector('[data-view="overview"]') || document.querySelector('section[data-card]');
                  if (!ov) return false;
                  const cs = getComputedStyle(ov);
                  return !ov.hidden && cs.display !== 'none' && ov.getBoundingClientRect().height > 40;
                })()
                """)

                self.record(
                    8, f"settings_floating_back_nav_{theme}_{w}px",
                    bool(back_audit.get("found"))
                    and back_audit.get("hitW", 0) >= 43.5
                    and back_audit.get("hitH", 0) >= 43.5
                    and bool(back_audit.get("onLeftSide"))
                    and not back_audit.get("docOverflow")
                    and bool(on_overview_after_back),
                    f"back={back_audit}, navigated_back={on_overview_after_back}",
                )

        # Also test Escape key navigates back from Settings to Overview, and restore Dark mode
        cdp.set_viewport(1440, 1040)
        cdp.eval("""document.querySelector('[data-theme-set="dark"]')?.click()""")
        time.sleep(0.2)
        cdp.eval("""(document.getElementById('open-settings-btn') || document.querySelector('[data-open-settings]'))?.click()""")
        time.sleep(0.25)
        cdp.press_escape()
        time.sleep(0.25)
        esc_back_ok = cdp.eval("""!!document.querySelector('section[data-card]') && getComputedStyle(document.querySelector('section[data-card]')).display !== 'none'""")
        self.record(8, "settings_escape_key_returns_to_overview", bool(esc_back_ok), f"esc_returned_to_overview={esc_back_ok}")

    def check_post_restart_persistence(self, cdp: CdpClient, base: str, expected_card_order):
        _, st = http_json(base, "/api/state")
        name_api = st.get("user_name") or st.get("userName") or (st.get("prefs") or {}).get("user_name")
        greet_dom = cdp.eval("""/Good\\s+(morning|afternoon|evening),\\s*Tariq/i.test(document.body.innerText)""")
        order_dom = cdp.eval("""Array.from(document.querySelectorAll('section[data-card]')).filter(el => !el.hidden && el.getAttribute('data-hidden') !== '1').map(el => el.dataset.card)""")
        cal = st.get("calibration_status") or st.get("calibrationStatus") or {}

        self.record(
            4, "server_restart_persists_profile_name_and_greeting",
            name_api == "Tariq" and bool(greet_dom),
            f"api_user_name='{name_api}', dom_greeting_user={greet_dom}",
        )
        self.record(
            9, "server_restart_persists_custom_card_order",
            order_dom == expected_card_order,
            f"order_after_restart={order_dom}",
        )
        self.record(
            7, "session_reopen_after_restart_runs_calibration",
            bool(cal) and cal.get("stage") in ("initializing", "syncing_feeds", "calibrating_priors", "ready"),
            f"reopen_calibration={json.dumps(cal)[:200]}",
        )

    # -----------------------------------------------------------------------
    # Requirement 16: Live Public-Market `sbta-live` 10-Minute 9-Coin Engine
    # -----------------------------------------------------------------------
    def verify_live_public_10m_decision_engine(self):
        sbta_live_bin = Path.home() / ".local/bin/sbta-live"
        if not sbta_live_bin.exists():
            sbta_live_bin = REPO / "target/release/sbta-live"
        tmp_obs = Path(tempfile.mkdtemp(prefix="sbta_ver_liveobs_"))
        base = f"http://127.0.0.1:{PORT_LIVE_OBS}"
        daemon = None
        try:
            clean_env = dict(os.environ)
            clean_env["HOME"] = str(tmp_obs / "clean_home")
            clean_env["XDG_DATA_HOME"] = str(tmp_obs / "clean_xdg")
            (tmp_obs / "clean_home").mkdir(parents=True, exist_ok=True)
            (tmp_obs / "clean_xdg").mkdir(parents=True, exist_ok=True)

            daemon = subprocess.Popen(
                [str(sbta_live_bin), "--headless", "--port", str(PORT_LIVE_OBS), "--data-dir", str(tmp_obs / "v2"), "--tick-ms", "1000"],
                env=clean_env, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
            )
            wait_for(lambda: http_json(base, "/api/health")[0] == 200, timeout=15, desc="live observe /api/health")

            # Wait up to 25s for initial startup calibration + real 9-coin 90d/30d history + microstructure poll to complete
            def ready_with_decision():
                code, st = http_json(base, "/api/state")
                if code != 200:
                    return None
                cal = st.get("calibration_status") or st.get("calibrationStatus") or {}
                dc = st.get("decision_cycle") or st.get("decisionCycle") or (st.get("live_activity") or {}).get("decision_cycle")
                if cal.get("stage") == "ready" and isinstance(dc, dict) and len(dc.get("coin_decisions") or dc.get("coinDecisions") or []) == 9:
                    return st
                return None

            st1 = wait_for(ready_with_decision, timeout=28.0, step=0.5, desc="live public 9-coin calibration + 10m decision_cycle")
            dc1 = st1.get("decision_cycle") or st1.get("decisionCycle") or (st1.get("live_activity") or {}).get("decision_cycle") or {}
            dc_ok, dc_msg = validate_decision_cycle_payload(dc1)
            self.record(16, "live_public_sbta_live_9coin_10m_decision_cycle", dc_ok, f"bin={sbta_live_bin} | {dc_msg}")

            # Check live countdown advances across 2.2s on real running instance
            t0 = dc1.get("next_decision_in_secs") if "next_decision_in_secs" in dc1 else dc1.get("nextDecisionInSecs")
            time.sleep(2.2)
            _, st2 = http_json(base, "/api/state")
            dc2 = st2.get("decision_cycle") or st2.get("decisionCycle") or (st2.get("live_activity") or {}).get("decision_cycle") or {}
            t1 = dc2.get("next_decision_in_secs") if "next_decision_in_secs" in dc2 else dc2.get("nextDecisionInSecs")
            la2 = st2.get("live_activity") or st2.get("liveActivity") or {}
            watched2 = la2.get("watching") or []
            positive_prices = sum(1 for w in watched2 if isinstance(w, dict) and float(w.get("price") or 0) > 0)
            c_decs2 = dc2.get("coin_decisions") or dc2.get("coinDecisions") or []
            micro_wired = (
                bool(dc2.get("live_microstructure") or dc2.get("liveMicrostructure") or dc2.get("full_market_check") or dc2.get("fullMarketCheck"))
                or any(isinstance(c, dict) and ("taker_buy_pct" in c or "takerBuyPct" in c or "spread_pct" in c or "spreadPct" in c) for c in c_decs2)
                or all(len(str(c.get("market_flow_note") or c.get("marketFlowNote") or "")) >= 8 for c in c_decs2)
            )

            self.record(
                16, "live_public_10m_countdown_ticks_and_9_live_prices_and_microstructure",
                isinstance(t0, (int, float)) and isinstance(t1, (int, float)) and (t1 < t0 or (t0 <= 2 and t1 > 590)) and positive_prices == 9 and micro_wired,
                f"next_decision_in_secs {t0} -> {t1}, live_positive_prices={positive_prices}/9, micro_wired={micro_wired}",
            )
        except Exception as e:
            self.record(16, "live_public_sbta_live_10m_engine_run", False, f"exception: {e}")
        finally:
            if daemon:
                daemon.terminate()
                try:
                    daemon.wait(timeout=5)
                except Exception:
                    daemon.kill()
            shutil.rmtree(tmp_obs, ignore_errors=True)

    # -----------------------------------------------------------------------
    # Requirement 3 (native window.rs), Requirement 15C & 16D (IMPROVING doc + local install)
    # -----------------------------------------------------------------------
    def verify_improving_doc_and_local_install(self, bin_path: Path):
        # Native window min width check (`window.rs` <= 360.0)
        win_rs = (REPO / "crates/sbta-live/src/window.rs").read_text(encoding="utf-8")
        m_min = re.search(r"with_min_inner_size\(LogicalSize::new\(([0-9.]+)", win_rs)
        min_w = float(m_min.group(1)) if m_min else 999.0
        self.record(
            3, "native_window_allows_mobile_360px_resize",
            min_w <= 360.0,
            f"window.rs min_inner_size width={min_w}px (required <= 360.0px)",
        )

        # Audit ../IMPROVING_ARAS_INTELLIGENCE_CORE.md
        if not IMPROVING_DOC.exists():
            self.record(15, "improving_aras_intelligence_core_doc_audit", False, f"MISSING {IMPROVING_DOC}")
        else:
            doc = IMPROVING_DOC.read_text(encoding="utf-8")
            required_topics = [
                ("certainty_tags", r"\[Certain\]"),
                ("current_core_files", r"flow\.rs[\s\S]*calibration\.rs[\s\S]*beliefs\.rs|beliefs\.rs[\s\S]*flow\.rs"),
                ("news_and_driver_copy", r"news\.rs[\s\S]*driver_copy\.rs|driver_copy\.rs[\s\S]*news\.rs"),
                ("j1_to_j5_evidence", r"(?=[\s\S]*\bJ1\b)(?=[\s\S]*\bJ2\b)(?=[\s\S]*\bJ3\b)(?=[\s\S]*\bJ4\b)(?=[\s\S]*\bJ5\b)"),
                ("j2_honest_verdict", r"yoked|Yoked"),
                ("phase1_efference_timing", r"t\s*-\s*1|efference"),
                ("phase1_multiclock_ssm", r"1m.*5m.*15m.*1h.*4h|co-prime"),
                ("phase1_cross_coin_paxg", r"PAXG"),
                ("phase2_event_graph", r"Actor.*Action|event\s+graph|Beta"),
                ("phase3_crc32c_columns", r"CRC32C"),
                ("holm_bonferroni_gates", r"Holm-Bonferroni|p_holm\s*<\s*0\.05"),
                ("null_controls_6arm", r"(?i)frozen[\s\S]*yoked[\s\S]*lesion[\s\S]*(ABAB|reversal)"),
                ("live_10m_situational_engine_documented", r"(?i)(600|10-minute|10\s*min)[\s\S]*(HOLD[\s/]+BUY[\s/]+SELL|evaluate_situational_cycle|HistoricalRegimeProfile)"),
                ("heuristic_overlay_honest_label", r"(?i)heuristic"),
            ]
            em_count = doc.count("\u2014")
            missing_topics = [name for name, pat in required_topics if not re.search(pat, doc)]
            self.record(
                15, "improving_aras_intelligence_core_doc_audit",
                len(doc) >= 4500 and len(missing_topics) == 0 and em_count == 0,
                f"bytes={len(doc)}, lines={len(doc.splitlines())}, em_dashes={em_count}, missing_topics={missing_topics}",
            )

        # Req 16E: Situational Honesty (#32) & Ambiguous-Order Halt Safety (#31) Static + Invariant Check
        sit_path = REPO / "crates/sbta-aras/src/situational.rs"
        desk_path = REPO / "crates/sbta-live/src/desktop.rs"
        win_path = REPO / "crates/sbta-live/src/window.rs"
        iss_path = REPO / "packaging/windows/sbta-setup.iss"
        rel_yml_path = REPO / ".github/workflows/release.yml"
        sit_src = sit_path.read_text(encoding="utf-8") if sit_path.exists() else ""
        desk_src = desk_path.read_text(encoding="utf-8") if desk_path.exists() else ""
        win_src = win_path.read_text(encoding="utf-8") if win_path.exists() else ""
        iss_src = iss_path.read_text(encoding="utf-8") if iss_path.exists() else ""
        rel_yml_src = rel_yml_path.read_text(encoding="utf-8") if rel_yml_path.exists() else ""

        no_btc_fallback = 'unwrap_or("BTC")' not in sit_src
        no_fake_90d_envelope = "latest_px * 1.04" not in sit_src and "latest_px * 0.96" not in sit_src
        no_fake_1000_equity = "\n        1_000.0\n" not in sit_src
        awaits_micro_when_unseeded = "awaiting" in sit_src.lower()
        handles_unknown_order_halt = "HaltedUnknownState" in desk_src and "order_unknown_state" in desk_src
        has_sigma64_non_paralysis_test = ("64.0" in sit_src or "sigma_bps" in sit_src) and ('"BUY"' in sit_src and '"SELL"' in sit_src)

        self.record(
            16, "situational_honesty_non_paralysis_and_ambiguous_order_halt_guards",
            bool(sit_src)
            and no_btc_fallback
            and no_fake_90d_envelope
            and no_fake_1000_equity
            and awaits_micro_when_unseeded
            and handles_unknown_order_halt
            and has_sigma64_non_paralysis_test,
            f"no_btc_fallback={no_btc_fallback}, no_fake_90d={no_fake_90d_envelope}, no_fake_1000_eq={no_fake_1000_equity}, awaits_copy={awaits_micro_when_unseeded}, halted_unknown_state_guard={handles_unknown_order_halt}, realistic_buy_sell_test={has_sigma64_non_paralysis_test}",
        )

        # Req 16F (#37 & #41): Windows packaging/windows/sbta-setup.iss, release.yml, WebView2 writable WebContext, v4.2.0 bump & release-notes purity
        cargo_toml_src = (REPO / "Cargo.toml").read_text(encoding="utf-8")
        build_pkg_src = (REPO / "packaging/build_packages.sh").read_text(encoding="utf-8")
        iss_ok = (
            'Source: "..\\..\\target\\release\\sbta-live.exe"' in iss_src
            and 'SetupIconFile=..\\..\\assets\\sbta-logo.ico' in iss_src
            and 'OutputBaseFilename=SBTA-{#MyAppVersion}-Windows-x64-Setup' in iss_src
            and '"4.2.0"' in iss_src
        )
        cargo_v420 = 'version = "4.2.0"' in cargo_toml_src
        rel_yml_ok = (
            "x86_64-pc-windows-msvc" in rel_yml_src
            and "packaging\\windows\\sbta-setup.iss" in rel_yml_src
            and "/DMyAppVersion=$ver" in rel_yml_src
        )
        wv2_writable_ctx = "WebContext" in win_src
        notes_m = re.search(r'"notes"\s*:\s*\[([\s\S]*?)\]', build_pkg_src)
        notes_txt = notes_m.group(1) if notes_m else ""
        notes_purity = scan_text(notes_txt)
        self.record(
            16, "windows_installer_iss_release_yml_v420_and_webview2_context_ready",
            iss_ok and cargo_v420 and rel_yml_ok and wv2_writable_ctx and bool(notes_txt) and len(notes_purity) == 0,
            f"cargo_v420={cargo_v420}, iss_v420_ok={iss_ok}, release_yml_ok={rel_yml_ok}, webview2_WebContext={wv2_writable_ctx}, notes_purity={notes_purity}",
        )

        # Req 16D: Verify ~/.local/bin/sbta-live & ../packages/ are built, synced, and runnable!
        release_sbta_live = REPO / "target/release/sbta-live"
        local_bin = Path.home() / ".local/bin/sbta-live"
        desktop_file = Path.home() / ".local/share/applications/sbta-live.desktop"
        packages_root = (REPO.parent / "packages")

        rel_sha = hashlib.sha256(release_sbta_live.read_bytes()).hexdigest()[:16] if release_sbta_live.exists() else "MISSING_REL"
        loc_exists = local_bin.exists() and os.access(local_bin, os.X_OK)
        loc_sha = hashlib.sha256(local_bin.read_bytes()).hexdigest()[:16] if loc_exists else "MISSING"
        ver_rc, ver_out = -1, ""
        if loc_exists:
            vr = subprocess.run([str(local_bin), "--version"], capture_output=True, text=True, timeout=10)
            ver_rc, ver_out = vr.returncode, vr.stdout.strip()

        pkg_files = sorted([str(p.relative_to(packages_root)) for p in packages_root.rglob("*") if p.is_file()]) if packages_root.exists() else []
        has_linux_pkg = any(f.endswith(".tar.gz") or f.endswith(".deb") for f in pkg_files)

        desk_txt = desktop_file.read_text(encoding="utf-8") if desktop_file.exists() else ""
        desk_ok = str(local_bin) in desk_txt and "Shariah Live" not in desk_txt

        self.install_audit_summary = (
            f"release_sha={rel_sha}, ~/.local/bin/sbta-live={loc_sha} (ver='{ver_out}', rc={ver_rc}), "
            f"desktop_ok={desk_ok}, packages={pkg_files}"
        )
        self.record(
            16, "local_pc_sbta_live_binary_and_packages_installed_and_runnable",
            loc_exists and loc_sha == rel_sha and ver_rc == 0 and has_linux_pkg and desk_ok,
            self.install_audit_summary,
        )

    def write_reports(self):
        passed = sum(1 for c in self.checks if c["pass"])
        total = len(self.checks)
        failed = [c for c in self.checks if not c["pass"]]
        report = {
            "timestamp_utc": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
            "all_passed": len(failed) == 0,
            "passed_count": passed,
            "total_count": total,
            "failed_count": len(failed),
            "install_audit": getattr(self, "install_audit_summary", ""),
            "screenshots": self.screenshots,
            "checks": self.checks,
            "failures": failed,
        }
        JSON_REPORT.write_text(json.dumps(report, indent=2), encoding="utf-8")

        lines = [
            "# SBTA V2 — Independent 15-Requirement Verification Report",
            "",
            f"- **Verdict:** `{'ALL PASS' if len(failed) == 0 else 'FAILURES DETECTED'}` (`{passed}/{total}` checks passed)",
            f"- **Screenshots Saved (Brain Dir):** `{len(self.screenshots)}` full-window @2x captures in `{BRAIN_DIR}`",
            f"- **Local PC Install Audit:** `{getattr(self, 'install_audit_summary', 'n/a')}`",
            "",
            "| Req | Check | Verdict | Measured Evidence |",
            "| :---: | :--- | :---: | :--- |",
        ]
        for c in self.checks:
            v = "PASS" if c["pass"] else "**FAIL**"
            d = str(c["detail"]).replace("|", "\\|").replace("\n", " ")
            lines.append(f"| R{c['req']:02d} | `{c['name']}` | {v} | {d} |")
        MD_REPORT.write_text("\n".join(lines) + "\n", encoding="utf-8")

        print(f"\n=== VERIFIER SUMMARY: {passed}/{total} PASS ({len(failed)} FAIL) ===", flush=True)
        for f in failed:
            print(f"  -> FAIL [R{f['req']:02d}] {f['name']}: {f['detail']}", flush=True)
        return 0 if len(failed) == 0 else 1


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--self-test", action="store_true", help="Run built-in negative controls only")
    ap.add_argument("--skip-cargo", action="store_true", help="Skip cargo test/build and use existing release binary")
    args = ap.parse_args()

    if args.self_test:
        ncs = run_negative_controls()
        all_ok = True
        for name, ok, detail in ncs:
            print(f"[{'PASS' if ok else 'FAIL'}] {name}: {detail}")
            all_ok = all_ok and ok
        sys.exit(0 if all_ok else 1)

    runner = VerifierRunner(skip_cargo=args.skip_cargo)
    sys.exit(runner.run_all())


if __name__ == "__main__":
    main()
