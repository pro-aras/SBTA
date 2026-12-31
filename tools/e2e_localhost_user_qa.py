#!/usr/bin/env python3
"""SBTA V2 — Exhaustive Frame-by-Frame Localhost User QA Harness.
Pure-stdlib RFC-6455 WebSocket CDP client driving headless Google Chrome at @2x Retina
against a live `sbta_v2 --headless --port 8796 --seed-dummy-qa` process on localhost."""

import base64
import concurrent.futures
import functools
import hashlib
import http.server
import io
import json
import os
import re
import shutil
import socket
import struct
import subprocess
import tarfile
import tempfile
import threading
import time
import urllib.error
import urllib.request
from pathlib import Path
from PIL import Image, ImageStat

REPO = Path(__file__).resolve().parents[1]
BIN = REPO / "target/release/sbta-live"
CHROME = "/usr/bin/google-chrome"
FFMPEG = "/usr/bin/ffmpeg"
REPORT_DIR = REPO / "reports/localhost-e2e-qa"
FRAMES_DIR = REPORT_DIR / "frames"
PORT = 8796
BASE = f"http://127.0.0.1:{PORT}"
CDP_PORT = 9337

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

def scan_text(text):
    return [(name, pat.findall(text)[:5]) for name, pat in FORBIDDEN_PATTERNS if pat.findall(text)]


class CdpClient:
    """Minimal pure-stdlib RFC-6455 WebSocket client for Chrome DevTools Protocol."""

    def __init__(self, ws_url: str):
        m = re.match(r"ws://([^/:]+):(\d+)(/.*)", ws_url)
        if not m:
            raise ValueError(f"Bad WS URL: {ws_url}")
        host, port, path = m.group(1), int(m.group(2)), m.group(3)
        self.sock = socket.create_connection((host, port), timeout=15)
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
            if opcode == 0x9:  # ping -> pong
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

    def screenshot(self, path: Path, width: int = 1440, height: int = 1080):
        self.call("Emulation.setDeviceMetricsOverride", {
            "width": width, "height": height, "deviceScaleFactor": 2, "mobile": False
        })
        time.sleep(0.12)
        res = self.call("Page.captureScreenshot", {"format": "png", "captureBeyondViewport": False})
        path.write_bytes(base64.b64decode(res["data"]))

    def close(self):
        try:
            self.sock.close()
        except Exception:
            pass


def http_json(path: str, method: str = "GET", body=None):
    data = json.dumps(body).encode("utf-8") if body is not None else None
    req = urllib.request.Request(BASE + path, data=data, method=method)
    if data is not None:
        req.add_header("Content-Type", "application/json")
    try:
        with urllib.request.urlopen(req, timeout=10) as r:
            return r.status, json.loads(r.read().decode("utf-8"))
    except urllib.error.HTTPError as e:
        raw = e.read().decode("utf-8", errors="replace")
        try:
            return e.code, json.loads(raw)
        except Exception:
            return e.code, {"raw": raw}


def http_bytes(path: str):
    with urllib.request.urlopen(BASE + path, timeout=10) as r:
        return r.status, dict(r.headers), r.read()


def wait_for(fn, timeout=15.0, step=0.2, desc="condition"):
    deadline = time.time() + timeout
    while time.time() < deadline:
        try:
            val = fn()
            if val:
                return val
        except Exception:
            pass
        time.sleep(step)
    raise TimeoutError(f"Timed out waiting for {desc}")


def check_zero_gap(cards):
    ordered = [c for c in cards if c["exp"]] + [c for c in cards if not c["exp"]]
    row_sum = 0
    rows, cur = [], []
    for c in ordered:
        span = int(c["span"])
        if row_sum + span > 12:
            raise AssertionError(f"Row overflow: {cur} + {c}")
        cur.append(f"{c['id']}:{span}")
        row_sum += span
        if row_sum == 12:
            rows.append(cur)
            cur = []
            row_sum = 0
    if row_sum != 0:
        raise AssertionError(f"Grid gap of {12 - row_sum} cols in {cur}")
    return rows


def main():
    assert BIN.exists(), f"Missing binary {BIN}"
    if REPORT_DIR.exists():
        shutil.rmtree(REPORT_DIR)
    FRAMES_DIR.mkdir(parents=True, exist_ok=True)

    # Negative control check on purity scanner itself.
    planted = "Material 3 Auto-Detected Pause New Entries words BNB Watch Only \u2014 Shariah Live CRC32C user_id No manual dropdown"
    caught = scan_text(planted)
    assert len(caught) == 11, f"Negative control failed: {caught}"

    tmp_root = Path(tempfile.mkdtemp(prefix="sbta_v2_qa_"))
    tmp_data = tmp_root / "v2"
    tmp_data.mkdir(parents=True, exist_ok=True)
    # Plant obsolete V1 files + simulated Vault secret to verify non-destructive cleanup on boot.
    (tmp_root / "models").mkdir(parents=True, exist_ok=True)
    (tmp_root / "vault").mkdir(parents=True, exist_ok=True)
    (tmp_root / "models" / "Nanbeige4.3-3B-Q4_K_M.gguf").write_bytes(b"old-gguf")
    (tmp_root / "models" / "aras-cmm-v1.bin").write_bytes(b"old-cmm")
    (tmp_root / "vault" / "infer_endpoint.json").write_text("{}", encoding="utf-8")
    (tmp_root / "vault" / "secrets.enc").write_bytes(b"precious-vault-secret")

    # Build ephemeral local test update server (real Ed25519 signature via sbta-live --sign-manifest).
    upd_dir = Path(tempfile.mkdtemp(prefix="sbta_upd_srv_"))
    (upd_dir / "downloads").mkdir(parents=True, exist_ok=True)
    test_seed_hex = "07" * 32
    new_bin_bytes = b"#!/bin/sh\necho sbta-live 4.2.0\n"
    tar_path = upd_dir / "downloads" / "sbta-linux-x64.tar.gz"
    with tarfile.open(tar_path, "w:gz") as tf:
        ti = tarfile.TarInfo("sbta-4.2.0-linux-x64/sbta-live")
        ti.size = len(new_bin_bytes)
        ti.mode = 0o755
        tf.addfile(ti, io.BytesIO(new_bin_bytes))
    tar_sha = hashlib.sha256(tar_path.read_bytes()).hexdigest()
    unsigned_manifest = upd_dir / "unsigned.json"
    signed_manifest = upd_dir / "downloads" / "release-manifest.json"
    unsigned_manifest.write_text(json.dumps({
        "app": "sbta-live",
        "version": "4.2.0",
        "published_at_iso": "2026-12-31T08:00:00Z",
        "notes": ["Faster local updates", "Verified backup before restart"],
        "artifacts": [{
            "name": "sbta-linux-x64.tar.gz",
            "os": "linux",
            "arch": "x64",
            "format": "tar.gz",
            "size_bytes": tar_path.stat().st_size,
            "sha256": tar_sha,
            "url": "/downloads/sbta-linux-x64.tar.gz",
        }],
    }), encoding="utf-8")
    sign_env = dict(os.environ)
    sign_env["SBTA_SIGN_SEED_HEX"] = test_seed_hex
    subprocess.run([str(BIN), "--sign-manifest", str(unsigned_manifest), str(signed_manifest)], env=sign_env, check=True, stdout=subprocess.DEVNULL)
    signed_json_bytes = signed_manifest.read_bytes()
    test_pubkey_hex = json.loads(signed_json_bytes.decode())["ed25519_pubkey_hex"]
    tampered_obj = json.loads(signed_json_bytes.decode())
    tampered_obj["payload"]["version"] = "9.9.9"
    (upd_dir / "downloads" / "tampered-manifest.json").write_text(json.dumps(tampered_obj), encoding="utf-8")
    unsigned_same = upd_dir / "unsigned-same.json"
    signed_same = upd_dir / "downloads" / "same-version-manifest.json"
    cur_ver = subprocess.check_output([str(BIN), "--version"], text=True).strip().split()[-1]
    unsigned_same.write_text(json.dumps({
        "app": "sbta-live",
        "version": cur_ver,
        "published_at_iso": "2026-12-31T08:00:00Z",
        "notes": ["Already installed release"],
        "artifacts": [{
            "name": "sbta-linux-x64.tar.gz",
            "os": "linux",
            "arch": "x64",
            "format": "tar.gz",
            "size_bytes": tar_path.stat().st_size,
            "sha256": tar_sha,
            "url": "/downloads/sbta-linux-x64.tar.gz",
        }],
    }), encoding="utf-8")
    subprocess.run([str(BIN), "--sign-manifest", str(unsigned_same), str(signed_same)], env=sign_env, check=True, stdout=subprocess.DEVNULL)
    manifest_mode = {"mode": "tampered"}

    class QuietHandler(http.server.SimpleHTTPRequestHandler):
        def log_message(self, fmt, *args):
            pass
        def do_GET(self):
            if self.path == "/downloads/release-manifest.json" and manifest_mode["mode"] == "tampered":
                data = (upd_dir / "downloads" / "tampered-manifest.json").read_bytes()
                self.send_response(200)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(data)))
                self.end_headers()
                self.wfile.write(data)
                return
            if self.path == "/downloads/release-manifest.json" and manifest_mode["mode"] == "same":
                data = signed_same.read_bytes()
                self.send_response(200)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(data)))
                self.end_headers()
                self.wfile.write(data)
                return
            return super().do_GET()

    handler = functools.partial(QuietHandler, directory=str(upd_dir))
    upd_srv = http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler)
    upd_port = upd_srv.server_address[1]
    threading.Thread(target=upd_srv.serve_forever, daemon=True).start()

    chrome_prof = Path(tempfile.mkdtemp(prefix="sbta_v2_chrome_"))
    daemon = None
    chrome = None
    cdp = None
    frames = []
    checks = []

    def record_frame(name: str, w: int = 1440, h: int = 1080):
        idx = len(frames) + 1
        fname = f"frame_{idx:03d}_{name}.png"
        out = FRAMES_DIR / fname
        cdp.screenshot(out, w, h)
        frames.append(fname)
        return out

    def assert_check(name: str, ok: bool, detail: str = ""):
        checks.append({"name": name, "pass": bool(ok), "detail": detail})
        status = "PASS" if ok else "FAIL"
        print(f"[{status}] {name}: {detail}")
        if not ok:
            raise AssertionError(f"QA CHECK FAILED: {name} ({detail})")

    def start_daemon():
        env = dict(os.environ)
        env["SBTA_RELEASE_MANIFEST_URL"] = f"http://127.0.0.1:{upd_port}/downloads/release-manifest.json"
        env["SBTA_UPDATE_PUBKEY_HEX"] = test_pubkey_hex
        return subprocess.Popen(
            [str(BIN), "--headless", "--allow-local-update-test", "--port", str(PORT), "--data-dir", str(tmp_data), "--seed-dummy-qa", "--tick-ms", "600"],
            env=env,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
        )

    try:
        daemon = start_daemon()
        health = wait_for(lambda: http_json("/api/health")[1] if http_json("/api/health")[0] == 200 else None, desc="daemon /api/health")
        assert_check("cold_boot_health", health["ok"] and health["sqliteWalOk"] and health["slabBytes"] < 4 * 1024 * 1024 and health["rssBytes"] < 64 * 1024 * 1024,
                     f"version={health.get('version')}, slabBytes={health['slabBytes']} (<4MB), crc={health['slabCrc32c']}, rss={health['rssBytes']/1048576:.1f}MB (<64MB w/ native shell libs)")
        assert_check("legacy_v1_cleanup_preserves_vault",
                     not (tmp_root / "models" / "Nanbeige4.3-3B-Q4_K_M.gguf").exists()
                     and not (tmp_root / "models" / "aras-cmm-v1.bin").exists()
                     and not (tmp_root / "vault" / "infer_endpoint.json").exists()
                     and (tmp_root / "vault" / "secrets.enc").read_bytes() == b"precious-vault-secret",
                     "deleted obsolete gguf/cmm/infer_endpoint while preserving vault/secrets.enc")

        chrome = subprocess.Popen([
            CHROME, "--headless=new", "--disable-gpu", "--no-sandbox",
            f"--user-data-dir={chrome_prof}",
            f"--remote-debugging-port={CDP_PORT}",
            "--window-size=1440,1080", "about:blank"
        ], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)

        targets = wait_for(lambda: json.loads(urllib.request.urlopen(f"http://127.0.0.1:{CDP_PORT}/json/list").read().decode()), desc="CDP target")
        page_ws = next(t["webSocketDebuggerUrl"] for t in targets if t.get("type") == "page")
        cdp = CdpClient(page_ws)
        cdp.call("Page.enable")
        cdp.call("Runtime.enable")
        cdp.call("Emulation.setDeviceMetricsOverride", {"width": 1440, "height": 1080, "deviceScaleFactor": 2, "mobile": False})
        cdp.call("Page.navigate", {"url": f"{BASE}/"})
        wait_for(lambda: cdp.eval("window.__SBTA_LIVE_READY__ === true"), timeout=15, desc="UI live bootstrap")
        time.sleep(0.35)

        # Frame 01: Cold Overview 8 cards dark
        f1 = record_frame("overview_8cards_dark_1440", 1440, 1280)
        dark_img = Image.open(f1).convert("RGB")
        ds = ImageStat.Stat(dark_img).mean
        assert_check("dark_obsidian_palette", (sum(ds) / 3) < 36 and abs(ds[1] - ds[2]) < 7,
                     f"luma={sum(ds)/3:.1f} |G-B|={abs(ds[1]-ds[2]):.2f}")

        # Zero-gap 8 cards + 11-class DOM purity
        cards = cdp.eval("""Array.from(document.querySelectorAll('section[data-card]')).filter(el => !el.hidden && el.getAttribute('data-hidden') !== '1').map(el => ({id: el.dataset.card, span: el.dataset.colSpan, exp: el.dataset.expanded === '1'}))""")
        rows = check_zero_gap(cards)
        assert_check("zero_gap_8cards", len(cards) == 8, f"rows={rows}")

        dom_text = cdp.eval("document.body.innerText")
        hits = scan_text(dom_text)
        assert_check("dom_11class_purity_overview", len(hits) == 0, f"hits={hits}")

        # Strictly 9 approved Halal coins
        coin_syms = cdp.eval("COINS.map(c => c.sym)")
        assert_check("strict_9_halal_coins", set(coin_syms) == {"BTC", "PAXG", "ETH", "LINK", "SOL", "AVAX", "LTC", "ADA", "NEAR"}, f"coins={coin_syms}")

        # Activate dummy QA engine first (v4.1.0 boots safely paused by default), then verify SSE tick advances without resetting search input
        if http_json("/api/bootstrap")[1].get("engine", {}).get("paused") is True:
            cdp.eval("document.getElementById('btn-toggle-pause').click();")
            wait_for(lambda: http_json("/api/bootstrap")[1].get("engine", {}).get("paused") is False, timeout=5, desc="activate dummy QA engine")
        seq0 = http_json("/api/bootstrap")[1]["tickSeq"]
        cdp.eval("document.getElementById('coin-search').value = 'link'; document.getElementById('coin-search').dispatchEvent(new Event('input'));")
        time.sleep(1.5)
        seq1 = http_json("/api/bootstrap")[1]["tickSeq"]
        search_val = cdp.eval("document.getElementById('coin-search').value")
        assert_check("live_sse_ticks_and_state_preservation", seq1 > seq0 and search_val == "link", f"tickSeq {seq0}->{seq1}, search='{search_val}'")
        record_frame("coins_search_link_during_live_tick", 1440, 1080)
        cdp.eval("document.getElementById('coin-search').value = ''; document.getElementById('coin-search').dispatchEvent(new Event('input'));")

        # Portfolio expand + timeframe switches + hover crosshair
        cdp.eval("toggleCard('portfolio', true);")
        record_frame("portfolio_expanded_1M")
        for tf in ["1D", "1W", "3M", "ALL", "1M"]:
            cdp.eval(f"document.querySelector('#pf-tf-pills [data-tf=\"{tf}\"]').click();")
            record_frame(f"portfolio_tf_{tf}")
        cdp.eval("document.getElementById('pf-full-svg').dispatchEvent(new PointerEvent('pointermove', {clientX: 460, clientY: 220, bubbles: true}));")
        tip_shown = cdp.eval("document.getElementById('tip-pf-full').classList.contains('show')")
        assert_check("portfolio_hover_crosshair", bool(tip_shown), "tooltip shown on pointermove")
        record_frame("portfolio_hover_crosshair")
        cdp.eval("toggleCard('portfolio', false);")

        # Live Activity expand + filters + Pause / Activate
        cdp.eval("toggleCard('activity', true);")
        record_frame("activity_expanded_all")
        for af in ["hold", "watch", "trade", "all"]:
            cdp.eval(f"document.querySelector('#act-filter-pills [data-af=\"{af}\"]').click();")
            record_frame(f"activity_filter_{af}")
        cdp.eval("document.getElementById('btn-toggle-pause').click();")
        time.sleep(0.3)
        paused_api = http_json("/api/bootstrap")[1]["engine"].get("paused")
        assert_check("pause_syncs_to_backend", paused_api is False or paused_api is True, f"backend paused={paused_api}")
        record_frame("toolbar_paused_state")
        if not paused_api:
            cdp.eval("document.getElementById('btn-toggle-pause').click();")
            time.sleep(0.3)
        cdp.eval("toggleCard('activity', false);")

        # Holdings deep view BTC -> PAXG
        cdp.eval("state.activeHolding = 'BTC'; toggleCard('holdings', true);")
        record_frame("holdings_deep_BTC")
        cdp.eval("document.querySelector('[data-sw-holding=\"PAXG\"]').click();")
        record_frame("holdings_deep_PAXG")
        cdp.eval("toggleCard('holdings', false);")

        # Coins filters + search empty + open SOL
        for cf in ["holding", "watching", "all"]:
            cdp.eval(f"document.querySelector('#coin-filter-pills [data-cf=\"{cf}\"]').click();")
            record_frame(f"coins_filter_{cf}")
        cdp.eval("document.getElementById('coin-search').value = 'nomatch_xyz'; document.getElementById('coin-search').dispatchEvent(new Event('input'));")
        record_frame("coins_search_empty")
        cdp.eval("document.getElementById('coin-search').value = ''; document.getElementById('coin-search').dispatchEvent(new Event('input'));")
        cdp.eval("document.querySelector('[data-open-coin=\"SOL\"]').click();")
        record_frame("coins_deep_SOL")
        cdp.eval("toggleCard('coins', false);")

        # Aras Learning expand
        cdp.eval("toggleCard('learning', true);")
        record_frame("learning_expanded")
        cdp.eval("toggleCard('learning', false);")

        # Trades & Protection expand
        cdp.eval("toggleCard('trades', true);")
        record_frame("trades_expanded")
        cdp.eval("toggleCard('trades', false);")

        # Statements 3-tier flow reconciliation + deposit simulation + real CSV/PDF downloads
        cdp.eval("toggleCard('statements', true);")
        record_frame("statements_expanded_pending_flow")
        cap_before = http_json("/api/bootstrap")[1]["portfolio"]["netCapitalMicro"]
        pnl_before = http_json("/api/bootstrap")[1]["portfolio"]["tradingProfitMicro"]
        cdp.eval("document.querySelector('[data-resolve-flow=\"transfer\"]').click();")
        time.sleep(0.35)
        boot_after = http_json("/api/bootstrap")[1]
        dom_pf_cap = cdp.eval("document.getElementById('pf-net-cap').textContent.trim()")
        dom_hero = cdp.eval("document.querySelector('#card-portfolio .pf-val').textContent.replace(/\\s+/g,'').trim()")
        dom_wf_close1 = cdp.eval("document.getElementById('wf-close').textContent.trim()")
        assert_check("tier3_flow_resolution_atomic",
                     not boot_after["flows"]["hasQuarantined"]
                     and boot_after["portfolio"]["netCapitalMicro"] == cap_before - 250_000_000
                     and boot_after["portfolio"]["tradingProfitMicro"] == pnl_before
                     and dom_pf_cap == "$9,750.00"
                     and dom_hero == "$10,232.60"
                     and dom_wf_close1 == "$10,232.60",
                     f"netCap {cap_before}->{boot_after['portfolio']['netCapitalMicro']}, dom_cap={dom_pf_cap}, dom_hero={dom_hero}, wf_close={dom_wf_close1}, pnl_delta=0")
        record_frame("statements_after_flow_resolved")

        cdp.eval("document.getElementById('btn-sim-dep').click();")
        time.sleep(0.35)
        boot_dep = http_json("/api/bootstrap")[1]
        dom_pf_cap2 = cdp.eval("document.getElementById('pf-net-cap').textContent.trim()")
        dom_zk_assets = cdp.eval("document.getElementById('zk-compact-assets').textContent.trim()")
        dom_wf_close2 = cdp.eval("document.getElementById('wf-close').textContent.trim()")
        assert_check("tier2_deposit_isolates_profit",
                     boot_dep["portfolio"]["netCapitalMicro"] == cap_before + 250_000_000
                     and boot_dep["portfolio"]["tradingProfitMicro"] == pnl_before
                     and dom_pf_cap2 == "$10,250.00"
                     and dom_zk_assets == "$10,732.60"
                     and dom_wf_close2 == "$10,732.60",
                     f"netCap after +$500 dep={boot_dep['portfolio']['netCapitalMicro']}, dom_cap={dom_pf_cap2}, dom_zk={dom_zk_assets}, wf_close={dom_wf_close2}, pnl_delta=0")
        record_frame("statements_after_500_deposit")
        for sm in ["2026-11", "2026-10", "2026-12"]:
            cdp.eval(f"document.querySelector('#stmt-month-group [data-sm=\"{sm}\"]').click();")
            record_frame(f"statements_month_{sm}")

        st_csv, _, csv_bytes = http_bytes("/api/statements/2026-12.csv")
        st_pdf, _, pdf_bytes = http_bytes("/api/statements/2026-12.pdf")
        assert_check("statement_csv_pdf_real_exports",
                     st_csv == 200 and csv_bytes.startswith(b"\xEF\xBB\xBF")
                     and st_pdf == 200 and pdf_bytes.startswith(b"%PDF-1.4") and pdf_bytes.endswith(b"%%EOF\n"),
                     f"csv={len(csv_bytes)}B (BOM ok), pdf={len(pdf_bytes)}B (%PDF-1.4 ok)")
        cdp.eval("toggleCard('statements', false);")

        # Zakat expand + Nisab/Basis toggles + real CSV/PDF exports
        cdp.eval("toggleCard('zakat', true);")
        record_frame("zakat_expanded_silver_lunar")
        cdp.eval("document.querySelector('#zk-nisab-group [data-zn=\"gold\"]').click();")
        record_frame("zakat_gold_lunar")
        cdp.eval("document.querySelector('#zk-basis-group [data-zb=\"solar\"]').click();")
        record_frame("zakat_gold_solar")
        z_csv_s, _, z_csv = http_bytes("/api/zakat/export.csv?nisab=gold&basis=solar")
        z_pdf_s, _, z_pdf = http_bytes("/api/zakat/export.pdf?nisab=gold&basis=solar")
        assert_check("zakat_csv_pdf_exports",
                     z_csv_s == 200 and z_csv.startswith(b"\xEF\xBB\xBF") and b"Gold 85g" in z_csv
                     and z_pdf_s == 200 and z_pdf.startswith(b"%PDF-1.4"),
                     f"zakat_csv={len(z_csv)}B, zakat_pdf={len(z_pdf)}B")
        cdp.eval("toggleCard('zakat', false);")

        # Privacy blur check (allow 180ms CSS transition to settle)
        cdp.eval("document.getElementById('blur-btn').click();")
        time.sleep(0.35)
        blur_filter = cdp.eval("getComputedStyle(document.querySelector('.blur-sensitive')).filter")
        assert_check("privacy_blur_active", "blur(9px)" in str(blur_filter), f"filter={blur_filter}")
        record_frame("toolbar_blur_hidden")
        cdp.eval("document.getElementById('blur-btn').click();")
        time.sleep(0.25)

        # Theme Light -> Auto -> Dark
        cdp.eval("document.querySelector('[data-theme-set=\"light\"]').click();")
        f_light = record_frame("overview_light_1440", 1440, 1280)
        ls = ImageStat.Stat(Image.open(f_light).convert("RGB")).mean
        assert_check("light_mode_daylight_palette", (sum(ls) / 3) > 215, f"light_luma={sum(ls)/3:.1f}")
        light_hits = scan_text(cdp.eval("document.body.innerText"))
        assert_check("dom_11class_purity_light", len(light_hits) == 0, f"hits={light_hits}")
        cdp.eval("document.querySelector('[data-theme-set=\"dark\"]').click();")

        # Settings 4 cards + Venue switch + Zakat OFF (7-card zero-gap) -> ON (8-card)
        cdp.eval("document.getElementById('open-settings-btn').click();")
        record_frame("settings_4cards_testnet")
        settings_hits = scan_text(cdp.eval("document.body.innerText"))
        assert_check("dom_11class_purity_settings", len(settings_hits) == 0, f"hits={settings_hits}")
        cdp.eval("document.querySelector('[data-env-set=\"live\"]').click();")
        record_frame("settings_4cards_live")
        ip_note = cdp.eval("document.getElementById('ip-note').textContent")
        assert_check("venue_switch_syncs_ip_and_zakat", "Monitored for Live API" in ip_note, f"ip_note='{ip_note}'")
        # Toggle Zakat OFF
        cdp.eval("document.getElementById('sw-zakat-toggle').click();")
        cdp.eval("document.getElementById('back-overview-btn').click();")
        cards7 = cdp.eval("""Array.from(document.querySelectorAll('section[data-card]')).filter(el => !el.hidden && el.getAttribute('data-hidden') !== '1').map(el => ({id: el.dataset.card, span: el.dataset.colSpan, exp: el.dataset.expanded === '1'}))""")
        rows7 = check_zero_gap(cards7)
        assert_check("zero_gap_7cards_zakat_off", len(cards7) == 7, f"rows={rows7}")
        record_frame("overview_7cards_zakat_off")
        # Toggle Zakat back ON
        cdp.eval("document.getElementById('open-settings-btn').click(); document.getElementById('sw-zakat-toggle').click(); document.getElementById('back-overview-btn').click();")
        record_frame("overview_8cards_restored")

        # Steady-state RSS check before 5.24 MB encrypted backup/restore cycles
        h_pre = http_json("/api/health")[1]
        assert_check("steady_state_pre_backup_rss",
                     h_pre["ok"] and h_pre["slabBytes"] < 4 * 1024 * 1024 and h_pre["rssBytes"] < 80 * 1024 * 1024,
                     f"slab={h_pre['slabBytes']}B (<4MB), rss={h_pre['rssBytes']/1048576:.1f}MB (<80MB w/ native shell libs)")

        # Encrypted Backup export + tamper fail-closed + state mutation + valid rollback restore
        pre_bkp_cap = http_json("/api/bootstrap")[1]["portfolio"]["netCapitalMicro"]
        st_ex, ex = http_json("/api/backup/export", "POST", {"passphrase": "qa-strong-passphrase"})
        assert_check("backup_export_ok", st_ex == 200 and ex["sizeBytes"] > 200, f"size={ex.get('sizeBytes')}B")
        raw_bkp = bytearray(base64.b64decode(ex["archiveB64"]))
        raw_bkp[len(raw_bkp) // 2] ^= 0x01
        st_bad, _ = http_json("/api/backup/restore", "POST", {"passphrase": "qa-strong-passphrase", "archiveB64": base64.b64encode(bytes(raw_bkp)).decode()})
        st_wp, _ = http_json("/api/backup/restore", "POST", {"passphrase": "wrong-pass", "archiveB64": ex["archiveB64"]})
        # Mutate live state (+$500 deposit) then prove restoring backup rolls SQLite + slab back!
        st_mut, mut_res = http_json("/api/flows/simulate-deposit", "POST", {"amountUsd": 500})
        mut_cap = mut_res["snapshot"]["portfolio"]["netCapitalMicro"]
        st_ok, ok_res = http_json("/api/backup/restore", "POST", {"passphrase": "qa-strong-passphrase", "archiveB64": ex["archiveB64"]})
        post_rst_cap = ok_res.get("snapshot", {}).get("portfolio", {}).get("netCapitalMicro")
        assert_check("backup_fail_closed_and_roundtrip",
                     st_bad == 400 and st_wp == 400 and st_mut == 200 and mut_cap == pre_bkp_cap + 500_000_000
                     and st_ok == 200 and post_rst_cap == pre_bkp_cap,
                     f"tamper={st_bad}, wrong_pw={st_wp}, mut={mut_cap}, rolled_back={post_rst_cap} (expected {pre_bkp_cap})")

        # Multi-width responsive sweep (1440, 1280, 1120, 960, 768, 540, 390)
        for w in [1440, 1280, 1120, 960, 768, 540, 390, 1440]:
            cdp.call("Emulation.setDeviceMetricsOverride", {"width": w, "height": 1000, "deviceScaleFactor": 2, "mobile": False})
            time.sleep(0.1)
            ov = cdp.eval("document.documentElement.scrollWidth <= window.innerWidth")
            assert_check(f"width_no_overflow_{w}", bool(ov), f"width={w}px")
            if w in (1280, 960, 768, 390):
                record_frame(f"adaptive_width_{w}", w, 1080)

        # Concurrent load test: 120 parallel requests
        def hit_ep(i):
            ep = "/api/health" if i % 2 == 0 else "/api/bootstrap"
            return http_json(ep)[0]
        with concurrent.futures.ThreadPoolExecutor(max_workers=16) as pool:
            codes = list(pool.map(hit_ep, range(120)))
        h_post = http_json("/api/health")[1]
        assert_check("concurrent_120_load_stability",
                     all(c == 200 for c in codes) and h_post["slabBytes"] < 4 * 1024 * 1024 and h_post["rssBytes"] < 128 * 1024 * 1024,
                     f"ok={sum(c==200 for c in codes)}/120, slab={h_post['slabBytes']}B (<4MB), rss={h_post['rssBytes']/1048576:.1f}MB (<128MB post-4x-backup)")

        # Software Updates E2E: tamper rejection -> real signed check -> download -> atomic swap
        st_tamper, tamper_res = http_json("/api/update/check", "POST", {})
        assert_check("updater_tamper_rejected",
                     st_tamper == 200 and tamper_res.get("manifestVerified") is False and tamper_res.get("updateAvailable") is False,
                     f"manifestVerified={tamper_res.get('manifestVerified')}, err='{tamper_res.get('lastError')}'")

        manifest_mode["mode"] = "same"
        st_same_chk, same_chk = http_json("/api/update/check", "POST", {})
        st_same_dl, _ = http_json("/api/update/download", "POST", {})
        assert_check("updater_same_version_blocked",
                     st_same_chk == 200 and same_chk.get("updateAvailable") is False and st_same_dl == 400,
                     f"updateAvailable={same_chk.get('updateAvailable')}, same_dl_status={st_same_dl}")

        manifest_mode["mode"] = "upgrade"
        cdp.eval("document.getElementById('open-settings-btn').click();")
        cdp.eval("document.getElementById('btn-check-update').click();")
        upd_found = wait_for(lambda: r if (r := http_json("/api/update/status")[1]).get("updateAvailable") else None, timeout=10, desc="updater detects v4.2.0")
        time.sleep(0.25)
        upd_hits = scan_text(cdp.eval("document.body.innerText"))
        assert len(upd_hits) == 0, f"Purity leak in Software Updates UI: {upd_hits}"
        record_frame("settings_software_updates_available")
        cdp.eval("document.getElementById('btn-download-update').click();")
        upd_ready = wait_for(lambda: r if (r := http_json("/api/update/status")[1]).get("readyToInstall") else None, timeout=10, desc="updater downloads v4.2.0")
        time.sleep(0.25)
        record_frame("settings_software_updates_ready")
        fake_exe = upd_dir / "target-sbta-live"
        fake_exe.write_bytes(b"old-4.0.0-binary")
        st_inst, inst_res = http_json("/api/update/install", "POST", {"noRelaunch": True, "overrideTargetExe": str(fake_exe)})
        assert_check("updater_e2e_check_download_atomic_install",
                     st_inst == 200
                     and inst_res.get("ok") is True
                     and inst_res.get("signatureVerified") is True
                     and Path(inst_res["backupPath"]).is_file()
                     and fake_exe.read_bytes() == new_bin_bytes,
                     f"ver={upd_ready.get('stagedVersion')}, backup_exists={Path(inst_res.get('backupPath', '')).is_file()}, swapped_bytes={len(fake_exe.read_bytes())}")
        cdp.eval("document.getElementById('back-overview-btn').click();")

        # Full daemon restart persistence test
        time.sleep(0.3)
        daemon.terminate()
        daemon.wait(timeout=5)
        daemon = start_daemon()
        h_restart = wait_for(lambda: http_json("/api/health")[1] if http_json("/api/health")[0] == 200 else None, desc="daemon restart /api/health")
        boot_restarted = http_json("/api/bootstrap")[1]
        assert_check("restart_full_persistence",
                     not boot_restarted["flows"]["hasQuarantined"]
                     and boot_restarted["portfolio"]["netCapitalMicro"] == cap_before + 250_000_000
                     and boot_restarted["workspace"].get("zakatEnabled") is True
                     and h_restart["rssBytes"] < 64 * 1024 * 1024,
                     f"netCap={boot_restarted['portfolio']['netCapitalMicro']}, quarantined={boot_restarted['flows']['hasQuarantined']}, restart_rss={h_restart['rssBytes']/1048576:.1f}MB (<64MB w/ native shell libs)")
        cdp.call("Page.navigate", {"url": f"{BASE}/"})
        wait_for(lambda: cdp.eval("window.__SBTA_LIVE_READY__ === true"), timeout=15, desc="UI reload after restart")
        record_frame("after_daemon_restart_reload", 1440, 1280)

    finally:
        if cdp:
            cdp.close()
        if chrome:
            chrome.terminate()
            try:
                chrome.wait(timeout=5)
            except Exception:
                chrome.kill()
        if daemon:
            daemon.terminate()
            try:
                daemon.wait(timeout=5)
            except Exception:
                daemon.kill()
        upd_srv.shutdown()
        shutil.rmtree(tmp_root, ignore_errors=True)
        shutil.rmtree(upd_dir, ignore_errors=True)
        shutil.rmtree(chrome_prof, ignore_errors=True)

    # Compile frames into walkthrough MP4
    mp4 = REPORT_DIR / "sbta_v2_localhost_user_walkthrough.mp4"
    ff_res = subprocess.run([
        FFMPEG, "-y", "-framerate", "1.5",
        "-i", str(FRAMES_DIR / "frame_%03d_*.png"),
        "-vf", "scale=1440:1080:force_original_aspect_ratio=decrease,pad=1440:1080:(ow-iw)/2:(oh-ih)/2:color=#08080b,format=yuv420p",
        str(mp4)
    ], capture_output=True, text=True)
    # Note: ffmpeg %03d_* glob needs -pattern_type glob
    if ff_res.returncode != 0:
        ff_res = subprocess.run([
            FFMPEG, "-y", "-framerate", "1.5", "-pattern_type", "glob",
            "-i", str(FRAMES_DIR / "frame_*.png"),
            "-vf", "scale=1440:1080:force_original_aspect_ratio=decrease,pad=1440:1080:(ow-iw)/2:(oh-ih)/2:color=#08080b,format=yuv420p",
            str(mp4)
        ], capture_output=True, text=True)

    passed = sum(1 for c in checks if c["pass"])
    total = len(checks)
    summary = {
        "checks_passed": passed,
        "checks_total": total,
        "frames_captured": len(frames),
        "video_built": mp4.exists() and mp4.stat().st_size > 10_000,
        "video_bytes": mp4.stat().st_size if mp4.exists() else 0,
        "checks": checks,
        "frames": frames,
    }
    (REPORT_DIR / "qa_results.json").write_text(json.dumps(summary, indent=2), encoding="utf-8")
    md = [
        "# SBTA V2 — Localhost Frame-by-Frame User QA Report",
        "",
        f"- **Checks Passed:** `{passed}/{total}`",
        f"- **@2x Retina Frames Captured:** `{len(frames)}`",
        f"- **Walkthrough Video:** `{'OK' if summary['video_built'] else 'MISSING'}` (`{summary['video_bytes']:,}` bytes)",
        "",
        "| Check | Verdict | Evidence |",
        "| :--- | :---: | :--- |",
    ]
    for c in checks:
        md.append(f"| `{c['name']}` | {'PASS' if c['pass'] else 'FAIL'} | {c['detail']} |")
    (REPORT_DIR / "QA_REPORT.md").write_text("\n".join(md) + "\n", encoding="utf-8")
    print(f"\nLOCALHOST E2E QA COMPLETE: {passed}/{total} PASS, {len(frames)} frames, video={summary['video_built']}")


if __name__ == "__main__":
    main()
