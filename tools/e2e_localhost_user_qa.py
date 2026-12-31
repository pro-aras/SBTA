#!/usr/bin/env python3
"""SBTA V2 — Exhaustive Frame-by-Frame Localhost User QA Harness.
Pure-stdlib RFC-6455 WebSocket CDP client driving headless Google Chrome at @2x Retina
against a live `sbta-live --headless --port 8796 --seed-dummy-qa` process on localhost."""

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


def check_zero_gap_in_place(cards):
    """Verifies cards pack into exact 12-column rows IN-PLACE (strictly in DOM order without jumping expanded cards)."""
    row_sum = 0
    rows, cur = [], []
    for c in cards:
        span = int(c["span"])
        if row_sum + span > 12:
            raise AssertionError(f"Row overflow in-place: {cur} + {c}")
        cur.append(f"{c['id']}:{span}")
        row_sum += span
        if row_sum == 12:
            rows.append(cur)
            cur = []
            row_sum = 0
    if row_sum != 0:
        raise AssertionError(f"In-place grid gap of {12 - row_sum} cols in {cur}")
    return rows


def hold_pause_button(cdp: CdpClient, hold_sec: float = 1.08):
    cdp.eval("""(() => {
      const b = document.getElementById('btn-toggle-pause');
      b.dispatchEvent(new PointerEvent('pointerdown', { bubbles: true, button: 0 }));
    })()""")
    time.sleep(hold_sec)
    cdp.eval("""(() => {
      const b = document.getElementById('btn-toggle-pause');
      b.dispatchEvent(new PointerEvent('pointerup', { bubbles: true, button: 0 }));
    })()""")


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
    cur_ver = subprocess.check_output([str(BIN), "--version"], text=True).strip().split()[-1]
    ver_parts = [int(x) if x.isdigit() else 0 for x in cur_ver.lstrip("v").split(".")]
    while len(ver_parts) < 3:
        ver_parts.append(0)
    upg_ver = f"{ver_parts[0]}.{ver_parts[1] + 1}.0"
    new_bin_bytes = f"#!/bin/sh\necho sbta-live {upg_ver}\n".encode("utf-8")
    tar_path = upd_dir / "downloads" / "sbta-linux-x64.tar.gz"
    with tarfile.open(tar_path, "w:gz") as tf:
        ti = tarfile.TarInfo(f"sbta-{upg_ver}-linux-x64/sbta-live")
        ti.size = len(new_bin_bytes)
        ti.mode = 0o755
        tf.addfile(ti, io.BytesIO(new_bin_bytes))
    tar_sha = hashlib.sha256(tar_path.read_bytes()).hexdigest()
    unsigned_manifest = upd_dir / "unsigned.json"
    signed_manifest = upd_dir / "downloads" / "release-manifest.json"
    unsigned_manifest.write_text(json.dumps({
        "app": "sbta-live",
        "version": upg_ver,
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
                     f"version={health.get('version')}, slabBytes={health['slabBytes']} (<4MB), crc={health['slabCrc32c']}, rss={health['rssBytes']/1048576:.1f}MB")
        assert_check("legacy_v1_cleanup_preserves_vault",
                     not (tmp_root / "models" / "Nanbeige4.3-3B-Q4_K_M.gguf").exists()
                     and not (tmp_root / "models" / "aras-cmm-v1.bin").exists()
                     and not (tmp_root / "vault" / "infer_endpoint.json").exists()
                     and (tmp_root / "vault" / "secrets.enc").read_bytes() == b"precious-vault-secret",
                     "deleted obsolete gguf/cmm/infer_endpoint while preserving vault/secrets.enc")

        chrome = subprocess.Popen([
            CHROME, "--headless=new", "--disable-gpu", "--no-sandbox",
            "--hide-scrollbars",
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

        # Startup / Session Re-Open Calibration Notification & Top-Center Alignment
        cal_banner_check = cdp.eval("""(() => {
          const b = document.getElementById('cal-toast-banner');
          const tb = document.getElementById('topbar').getBoundingClientRect();
          const r = b.getBoundingClientRect();
          const vw = window.innerWidth;
          return {
            visible: !b.hidden && r.width > 100,
            centerErr: Math.abs((r.left + r.width / 2) - vw / 2),
            belowTopbar: r.top >= tb.bottom - 1,
            title: document.getElementById('cal-toast-title').textContent.trim()
          };
        })()""")
        assert_check("startup_calibration_top_center_banner",
                     cal_banner_check["visible"] and cal_banner_check["centerErr"] <= 4.0 and cal_banner_check["belowTopbar"],
                     f"centerErr={cal_banner_check['centerErr']:.2f}px, belowTopbar={cal_banner_check['belowTopbar']}, title='{cal_banner_check['title']}'")

        # Frame 01: Cold Overview 8 cards dark
        f1 = record_frame("overview_8cards_dark_1440", 1440, 1280)
        dark_img = Image.open(f1).convert("RGB")
        ds = ImageStat.Stat(dark_img).mean
        assert_check("dark_obsidian_palette", (sum(ds) / 3) < 36 and abs(ds[1] - ds[2]) < 7,
                     f"luma={sum(ds)/3:.1f} |G-B|={abs(ds[1]-ds[2]):.2f}")

        # M3E Sculpted Surfaces, Connected Button Group Radii & Springs
        m3e_check = cdp.eval("""(() => {
          const heroR = getComputedStyle(document.getElementById('card-portfolio')).borderRadius;
          const cardR = getComputedStyle(document.getElementById('card-holdings')).borderRadius;
          const wellR = getComputedStyle(document.querySelector('#card-learning .tonal-well')).borderRadius;
          const btns = Array.from(document.querySelectorAll('.topbar .conn-group .conn-btn'));
          const activeBtn = btns.find(b => b.dataset.on === '1');
          const inactiveMid = btns.find(b => b.dataset.on !== '1');
          const spring = getComputedStyle(document.documentElement).getPropertyValue('--spring-default-spatial').trim();
          return {
            heroR, cardR, wellR,
            activeRadius: activeBtn ? getComputedStyle(activeBtn).borderRadius : '',
            inactiveRadius: inactiveMid ? getComputedStyle(inactiveMid).borderRadius : '',
            hasSpring: spring.startsWith('linear(')
          };
        })()""")
        assert_check("m3e_sculpted_radii_and_connected_groups",
                     m3e_check["heroR"] == "32px" and m3e_check["cardR"] == "24px" and m3e_check["wellR"] == "16px"
                     and "999px" in m3e_check["activeRadius"] and "8px" in m3e_check["inactiveRadius"]
                     and m3e_check["hasSpring"],
                     f"radii={m3e_check['heroR']}/{m3e_check['cardR']}/{m3e_check['wellR']}, active={m3e_check['activeRadius']}, inactive={m3e_check['inactiveRadius']}")

        # Zero-gap 8 cards IN-PLACE + Data-Adaptive Void Audit + 11-class DOM purity
        cards = cdp.eval("""Array.from(document.querySelectorAll('section[data-card]')).filter(el => !el.hidden && el.getAttribute('data-hidden') !== '1').map(el => ({id: el.dataset.card, span: el.dataset.colSpan, exp: el.dataset.expanded === '1'}))""")
        rows = check_zero_gap_in_place(cards)
        assert_check("zero_gap_8cards", len(cards) == 8, f"rows={rows}")

        void_audit = cdp.eval("""(() => {
          const cards = Array.from(document.querySelectorAll('section[data-card]')).filter(el => !el.hidden && el.getAttribute('data-hidden') !== '1');
          let maxVoid = 0;
          const details = [];
          for (const c of cards) {
            const cb = c.querySelector('.compact-body');
            if (!cb) continue;
            const cr = c.getBoundingClientRect();
            const children = Array.from(cb.children).filter(x => !x.hidden && getComputedStyle(x).display !== 'none');
            if (!children.length) continue;
            const lastR = children[children.length - 1].getBoundingClientRect();
            const voidPx = cr.bottom - lastR.bottom - 18;
            if (voidPx > maxVoid) maxVoid = voidPx;
            details.push(`${c.dataset.card}:${Math.round(voidPx)}px`);
          }
          return { maxVoid, details };
        })()""")
        assert_check("data_adaptive_zero_empty_voids",
                     void_audit["maxVoid"] <= 70,
                     f"maxVoid={void_audit['maxVoid']:.1f}px (<=70px), cards={void_audit['details']}")

        dom_text = cdp.eval("document.body.innerText")
        hits = scan_text(dom_text)
        assert_check("dom_11class_purity_overview", len(hits) == 0, f"hits={hits}")

        # Strictly 9 approved Halal coins
        coin_syms = cdp.eval("COINS.map(c => c.sym)")
        assert_check("strict_9_halal_coins", set(coin_syms) == {"BTC", "PAXG", "ETH", "LINK", "SOL", "AVAX", "LTC", "ADA", "NEAR"}, f"coins={coin_syms}")

        # User Name Personalization + Live Clock, Gregorian & Lunar Hijri Calendar Sync
        cdp.eval("""(() => {
          document.getElementById('btn-edit-greeting-name').click();
          const inp = document.getElementById('inp-greeting-name');
          inp.value = 'Tariq';
          document.getElementById('btn-save-greeting-name').click();
        })()""")
        time.sleep(0.25)
        greet_info = cdp.eval("""(() => ({
          headline: document.getElementById('greeting-headline').textContent.trim(),
          clock: document.getElementById('live-clock-pill').textContent.trim(),
          greg: document.getElementById('live-gregorian-pill').textContent.trim(),
          hijri: document.getElementById('live-hijri-pill').textContent.trim()
        }))()""")
        prefs_srv = http_json("/api/state")[1]
        srv_name = prefs_srv.get("user_name") or prefs_srv.get("prefs", {}).get("user_name") or prefs_srv.get("workspace", {}).get("userName")
        assert_check("user_name_and_live_hijri_calendar_greeting",
                     "Tariq" in greet_info["headline"]
                     and greet_info["headline"].startswith("Good ")
                     and "AH" in greet_info["hijri"]
                     and len(greet_info["clock"]) == 8
                     and srv_name == "Tariq",
                     f"headline='{greet_info['headline']}', greg='{greet_info['greg']}', hijri='{greet_info['hijri']}', srv_name='{srv_name}'")
        record_frame("overview_personalized_greeting_ahmad")

        # Secure Pause Button: (a) short accidental click (<300ms) MUST NOT toggle, (b) ~1000ms hold MUST toggle!
        paused_before_short = http_json("/api/state")[1].get("engine", {}).get("paused", True)
        cdp.eval("""(() => {
          const b = document.getElementById('btn-toggle-pause');
          b.dispatchEvent(new PointerEvent('pointerdown', { bubbles: true, button: 0 }));
        })()""")
        time.sleep(0.14)
        cdp.eval("""(() => {
          const b = document.getElementById('btn-toggle-pause');
          b.dispatchEvent(new PointerEvent('pointerup', { bubbles: true, button: 0 }));
          b.click();
        })()""")
        time.sleep(0.25)
        paused_after_short = http_json("/api/state")[1].get("engine", {}).get("paused", True)
        short_toast = cdp.eval("document.getElementById('toast').textContent.trim()")
        assert_check("secure_pause_ignores_short_click",
                     paused_after_short == paused_before_short and "Hold" in short_toast,
                     f"paused stayed {paused_after_short}, hint='{short_toast}'")

        # Intentional ~1000ms hold toggles engine pause state (and if now paused, second hold resumes active ticks!)
        expected_toggle = not paused_before_short
        hold_pause_button(cdp, 1.08)
        wait_for(lambda: http_json("/api/state")[1].get("engine", {}).get("paused") is expected_toggle, timeout=5, desc="intentional hold toggles engine")
        assert_check("secure_pause_intentional_hold_toggles", True, f"1.08s hold toggled paused {paused_before_short} -> {expected_toggle}")
        if expected_toggle is True:
            hold_pause_button(cdp, 1.08)
            wait_for(lambda: http_json("/api/state")[1].get("engine", {}).get("paused") is False, timeout=5, desc="intentional hold resumes engine")

        # Automatic Collapsing Menus & Floating Dropdown State Preservation Across Live SSE Ticks
        cdp.eval("""(() => {
          document.querySelector('[data-toggle-collapse="coins_overflow"]').click();
          document.querySelector('[data-toggle-collapse="watching_coins_overflow"]').click();
          document.querySelector('[data-dd-trigger="coins-jump"]').click();
          document.getElementById('coin-search').value = '';
        })()""")
        seq0 = http_json("/api/state")[1]["tickSeq"]
        time.sleep(1.5)
        seq1 = http_json("/api/state")[1]["tickSeq"]
        preserved = cdp.eval("""(() => ({
          coinsAccordionOpen: document.getElementById('collapse-coins').getAttribute('data-open') === '1',
          watchAccordionOpen: document.getElementById('collapse-watching-coins').getAttribute('data-open') === '1',
          floatingDdOpen: document.getElementById('dd-coins-jump').getAttribute('data-open') === '1'
        }))()""")
        # Now press Escape to close floating dropdown while inline accordions stay open
        cdp.eval("document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));")
        dd_closed_esc = cdp.eval("document.getElementById('dd-coins-jump').getAttribute('data-open') === '0'")
        assert_check("collapsible_menus_preserve_state_across_sse_and_escape_closes",
                     seq1 > seq0 and preserved["coinsAccordionOpen"] and preserved["watchAccordionOpen"]
                     and preserved["floatingDdOpen"] and dd_closed_esc,
                     f"tickSeq {seq0}->{seq1}, preserved={preserved}, dd_closed_esc={dd_closed_esc}")

        # Specific Live Activity & Per-Activity Distinct SVG Icons (Zero Bitcoin Fallback!)
        act_audit = cdp.eval("""(() => {
          const watchChips = document.querySelectorAll('#lc-watching-primary .watch-coin-chip, #lc-watching-overflow .watch-coin-chip').length;
          const badgeHasSvg = Boolean(document.querySelector('#lc-kind-badge svg'));
          const countdownTxt = document.getElementById('lc-next-countdown').textContent.trim();
          const whenTxt = document.getElementById('lc-next-when').textContent.trim();
          const feedBadges = Array.from(document.querySelectorAll('#activity-feed-list .act-kind-badge, #activity-feed-overflow .act-kind-badge'));
          const allHaveSvg = feedBadges.length > 0 && feedBadges.every(b => Boolean(b.querySelector('svg')));
          return { watchChips, badgeHasSvg, countdownTxt, whenLen: whenTxt.length, feedCount: feedBadges.length, allHaveSvg };
        })()""")
        assert_check("specific_live_activity_and_distinct_svg_icons",
                     act_audit["watchChips"] == 9 and act_audit["badgeHasSvg"] and act_audit["allHaveSvg"]
                     and "s" in act_audit["countdownTxt"] and act_audit["whenLen"] > 15,
                     f"watched={act_audit['watchChips']}, svgBadges={act_audit['feedCount']}, countdown='{act_audit['countdownTxt']}'")

        # 10-Minute (600s) 9-Coin HOLD / BUY / SELL Situational Decision Engine UI & SSE Preservation
        cdp.eval("""(() => {
          const blk = document.getElementById('collapse-situational-checks');
          if (blk && blk.getAttribute('data-open') !== '1') {
            document.querySelector('[data-toggle-collapse="situational_checks"]').click();
          }
        })()""")
        seq_dc0 = http_json("/api/state")[1]["tickSeq"]
        cd_before = cdp.eval("document.getElementById('lc-next-countdown').textContent.trim()")
        time.sleep(1.35)
        srv_state_dc = http_json("/api/state")[1]
        seq_dc1 = srv_state_dc["tickSeq"]
        srv_dc = srv_state_dc.get("decision_cycle") or {}
        srv_dc_coins = srv_dc.get("coin_decisions") or []
        sit_audit = cdp.eval("""(() => {
          const chips = Array.from(document.querySelectorAll('#lc-watching-primary .watch-coin-chip, #lc-watching-overflow .watch-coin-chip'));
          const chipSyms = chips.map(ch => (ch.querySelector('strong') || {}).textContent || '');
          const allPngs = chips.every(ch => {
            const img = ch.querySelector('img');
            return img && img.getAttribute('src') && img.getAttribute('src').startsWith('data:image/png;base64,');
          });
          const allVerdicts = chips.every(ch => {
            const vt = ch.querySelector('.verdict-tag');
            return vt && ['HOLD', 'BUY', 'SELL'].includes((vt.getAttribute('data-verdict') || '').trim());
          });
          const allReadiness = chips.every(ch => /\\d+%/.test(ch.textContent));
          const decPill = document.getElementById('lc-decision-pill');
          const portfolioVerdict = decPill ? decPill.getAttribute('data-verdict') : '';
          const cdAfter = document.getElementById('lc-next-countdown').textContent.trim();
          const oldHist = document.getElementById('lc-old-history-summary').textContent.trim();
          const fullMkt = document.getElementById('lc-full-market-summary').textContent.trim();
          const curSit = document.getElementById('lc-next-when').textContent.trim();
          const headline = document.getElementById('lc-headline').textContent.trim();
          const rows = Array.from(document.querySelectorAll('#lc-coin-decisions-list .coin-verdict-row'));
          const rowSyms = rows.map(r => r.getAttribute('data-coin-symbol') || '');
          const rowsValid = rows.length === 9 && rows.every(r =>
            ['HOLD', 'BUY', 'SELL'].includes(r.getAttribute('data-verdict') || '')
            && Boolean(r.querySelector('img[src^="data:image/png;base64,"]'))
            && r.textContent.includes('30d/90d:')
            && r.textContent.includes('Market:')
          );
          const sitOpenPreserved = document.getElementById('collapse-situational-checks').getAttribute('data-open') === '1';
          const lrnVerdict = document.getElementById('learn-10m-verdict').getAttribute('data-verdict');
          const lrnCd = document.getElementById('learn-10m-countdown').textContent.trim();
          const hydratedFromBackend = Boolean(state.decisionCycle && state.decisionCycle.raw);
          return {
            chipSyms, allPngs, allVerdicts, allReadiness,
            portfolioVerdict, cdAfter, oldHist, fullMkt, curSit, headline,
            rowSyms, rowsValid, sitOpenPreserved, lrnVerdict, lrnCd, hydratedFromBackend,
            fullSitText: [headline, curSit, oldHist, fullMkt, ...rows.map(r => r.innerText)].join(' ')
          };
        })()""")
        sit_purity_hits = scan_text(sit_audit["fullSitText"])
        expected_9 = {"BTC", "PAXG", "ETH", "LINK", "SOL", "AVAX", "LTC", "ADA", "NEAR"}
        assert_check("ten_minute_9coin_situational_decision_engine",
                     isinstance(srv_dc, dict)
                     and srv_dc.get("decision_interval_secs") == 600
                     and len(srv_dc_coins) == 9
                     and sit_audit["hydratedFromBackend"]
                     and set(sit_audit["chipSyms"]) == expected_9
                     and set(sit_audit["rowSyms"]) == expected_9
                     and sit_audit["allPngs"]
                     and sit_audit["allVerdicts"]
                     and sit_audit["allReadiness"]
                     and sit_audit["portfolioVerdict"] in ("HOLD", "BUY", "SELL")
                     and sit_audit["portfolioVerdict"] == srv_dc.get("portfolio_decision")
                     and sit_audit["lrnVerdict"] in ("HOLD", "BUY", "SELL")
                     and bool(re.search(r"Next 10m decision in \d{2}:\d{2}", sit_audit["cdAfter"]))
                     and bool(re.search(r"\d{2}:\d{2}", sit_audit["lrnCd"]))
                     and sit_audit["cdAfter"] != cd_before
                     and not sit_audit["headline"].lower().startswith("watching bitcoin")
                     and len(sit_audit["oldHist"]) > 20
                     and len(sit_audit["fullMkt"]) > 20
                     and len(sit_audit["curSit"]) > 20
                     and sit_audit["rowsValid"]
                     and sit_audit["sitOpenPreserved"]
                     and seq_dc1 > seq_dc0
                     and len(sit_purity_hits) == 0,
                     f"srv_cycle={srv_dc.get('cycle_id')}, verdict={sit_audit['portfolioVerdict']}, countdown='{cd_before}'->'{sit_audit['cdAfter']}', 9coins_ok={sit_audit['rowsValid']}, purity_hits={sit_purity_hits}")
        record_frame("live_activity_10m_situational_checks_open")
        cdp.eval("document.querySelector('[data-toggle-collapse=\"situational_checks\"]').click();")

        # Manual Recalibrate Button -> POST /api/aras/recalibrate
        cdp.eval("document.getElementById('btn-activity-recalibrate').click();")
        time.sleep(0.45)
        recal_banner = cdp.eval("""(() => {
          const b = document.getElementById('cal-toast-banner');
          return { visible: !b.hidden, stage: document.getElementById('cal-toast-stage').textContent.trim() };
        })()""")
        wait_for(lambda: (http_json("/api/state")[1].get("calibration_status") or {}).get("stage") == "ready", timeout=8, desc="manual recalibration finishes ready")
        assert_check("manual_recalibrate_live_progress",
                     recal_banner["visible"],
                     f"banner_visible={recal_banner['visible']}, stage='{recal_banner['stage']}'")
        record_frame("manual_recalibration_top_center")
        # Regression check (R07): calibration banner MUST auto-dismiss (~2.2s) despite 600ms SSE ticks!
        wait_for(lambda: cdp.eval("document.getElementById('cal-toast-banner').hidden === true"), timeout=5.0, desc="calibration banner auto-dismisses while SSE ticks run")
        assert_check("calibration_banner_auto_dismisses_despite_sse_ticks", True, "cal-toast-banner hidden=True after completion")

        # Regression check: Trades & Protection header pill and body never contradict
        trades_sot = cdp.eval("""(() => ({
          pill: document.getElementById('trades-top-pill').textContent.trim(),
          body: document.getElementById('trades-compact-list').textContent.trim()
        }))()""")
        assert_check("trades_card_single_source_of_truth",
                     not ("41" in trades_sot["pill"] and "No Spot fills" in trades_sot["body"]),
                     f"pill='{trades_sot['pill']}', body='{trades_sot['body'][:60]}'")

        # In-Place Card Expansion: expand middle/lower card ('learning' at index 4) and prove it stays at index 4 + zero 3rd-col void!
        cdp.eval("toggleCard('learning', true);")
        inplace_learn = cdp.eval("""(() => {
          const cards = Array.from(document.querySelectorAll('section[data-card]')).filter(el => !el.hidden && el.getAttribute('data-hidden') !== '1');
          const idx = cards.findIndex(c => c.dataset.card === 'learning');
          const cssOrder = getComputedStyle(document.getElementById('card-learning')).order;
          const wells = Array.from(document.querySelectorAll('#expand-learning .tonal-well')).map(w => Math.round(w.getBoundingClientRect().height));
          return {
            idx,
            cssOrder,
            wells,
            wellDiff: Math.max(...wells) - Math.min(...wells),
            cards: cards.map(el => ({ id: el.dataset.card, span: el.dataset.colSpan, exp: el.dataset.expanded === '1' }))
          };
        })()""")
        rows_learn_exp = check_zero_gap_in_place(inplace_learn["cards"])
        assert_check("inplace_card_expansion_never_jumps_to_top",
                     inplace_learn["idx"] == 4 and inplace_learn["cssOrder"] == "0" and inplace_learn["wellDiff"] <= 110,
                     f"learning stayed at index={inplace_learn['idx']} (order={inplace_learn['cssOrder']}), wells={inplace_learn['wells']}px, rows={rows_learn_exp}")
        record_frame("learning_expanded_in_place")
        cdp.eval("toggleCard('learning', false);")

        # Drag-and-Drop Card Relocation Handle using REAL CDP Input.dispatchMouseEvent (proves Blink DOM reinsertion doesn't drop pointerup!)
        cdp.eval("document.getElementById('card-learning').scrollIntoView({ behavior: 'instant', block: 'center' });")
        time.sleep(0.1)
        coords = cdp.eval("""(() => {
          const handle = document.querySelector('.card-drag-handle[data-drag-card="learning"]');
          const target = document.getElementById('card-coins').getBoundingClientRect();
          const hr = handle.getBoundingClientRect();
          return {
            sx: hr.left + hr.width / 2, sy: hr.top + hr.height / 2,
            tx: target.left + target.width / 2, ty: target.top + target.height / 2,
            w: hr.width, h: hr.height
          };
        })()""")
        cdp.call("Input.dispatchMouseEvent", {"type": "mousePressed", "x": coords["sx"], "y": coords["sy"], "button": "left", "clickCount": 1})
        cdp.call("Input.dispatchMouseEvent", {"type": "mouseMoved", "x": coords["sx"] + 12, "y": coords["sy"] + 12, "button": "left", "buttons": 1})
        cdp.call("Input.dispatchMouseEvent", {"type": "mouseMoved", "x": coords["tx"], "y": coords["ty"], "button": "left", "buttons": 1})
        cdp.call("Input.dispatchMouseEvent", {"type": "mouseReleased", "x": coords["tx"], "y": coords["ty"], "button": "left", "clickCount": 1})
        time.sleep(0.35)
        drag_res = cdp.eval("""(() => {
          const el = document.getElementById('card-learning');
          const ids = Array.from(document.querySelectorAll('section[data-card]')).map(x => x.dataset.card);
          return {
            ids,
            exp: el.getAttribute('data-expanded'),
            stillDragging: el.classList.contains('is-dragging'),
            transformClean: el.style.transform === '',
            interactingReset: isInteracting === false
          };
        })()""")
        srv_order_after_drag = http_json("/api/state")[1].get("card_order", [])
        assert_check("card_drag_and_drop_relocation",
                     drag_res["ids"].index("learning") < drag_res["ids"].index("coins")
                     and srv_order_after_drag == drag_res["ids"]
                     and drag_res["exp"] == "0"
                     and not drag_res["stillDragging"]
                     and drag_res["transformClean"]
                     and drag_res["interactingReset"]
                     and coords["w"] >= 44 and coords["h"] >= 44,
                     f"srv_order={srv_order_after_drag}, clean_release={drag_res['transformClean']}, handle={coords['w']:.1f}x{coords['h']:.1f}")
        record_frame("cards_reordered_via_drag_handle")

        # Portfolio expand + timeframe switches + hover crosshair
        cdp.eval("toggleCard('portfolio', true);")
        record_frame("portfolio_expanded_1M")
        for tf in ["1D", "1W", "3M", "ALL", "1M"]:
            cdp.eval(f"document.querySelector('#pf-tf-pills [data-tf=\"{tf}\"]').click();")
        cdp.eval("document.getElementById('pf-full-svg').dispatchEvent(new PointerEvent('pointermove', {clientX: 460, clientY: 220, bubbles: true}));")
        tip_shown = cdp.eval("document.getElementById('tip-pf-full').classList.contains('show')")
        assert_check("portfolio_hover_crosshair", bool(tip_shown), "tooltip shown on pointermove")
        cdp.eval("toggleCard('portfolio', false);")

        # Live Activity expand + 3-column 10m situational checks + filters + Secure Hold Pause
        cdp.eval("toggleCard('activity', true);")
        exp_act_audit = cdp.eval("""(() => ({
          oldLen: document.getElementById('exp-act-old-history').textContent.trim().length,
          mktLen: document.getElementById('exp-act-full-market').textContent.trim().length,
          curLen: document.getElementById('exp-act-current-situation').textContent.trim().length,
          verdict: document.getElementById('exp-act-decision-pill').getAttribute('data-verdict'),
          cd: document.getElementById('exp-10m-countdown').textContent.trim(),
          scoreRows: document.querySelectorAll('#exp-coin-decisions-list .coin-verdict-row').length
        }))()""")
        assert_check("live_activity_expanded_10m_situational_panels",
                     exp_act_audit["oldLen"] > 20 and exp_act_audit["mktLen"] > 20 and exp_act_audit["curLen"] > 20
                     and exp_act_audit["verdict"] in ("HOLD", "BUY", "SELL")
                     and bool(re.search(r"\d{2}:\d{2}", exp_act_audit["cd"]))
                     and exp_act_audit["scoreRows"] == 9,
                     f"verdict={exp_act_audit['verdict']}, scoreRows={exp_act_audit['scoreRows']}, cd='{exp_act_audit['cd']}'")
        record_frame("live_activity_expanded_10m_engine")
        for af in ["hold", "watch", "trade", "all"]:
            cdp.eval(f"document.querySelector('#act-filter-pills [data-af=\"{af}\"]').click();")
        hold_pause_button(cdp, 1.08)
        wait_for(lambda: http_json("/api/state")[1]["engine"].get("paused") is True, timeout=5, desc="hold pauses engine")
        paused_api = http_json("/api/state")[1]["engine"].get("paused")
        assert_check("pause_syncs_to_backend", paused_api is True, f"backend paused={paused_api}")
        record_frame("toolbar_paused_state")
        cdp.eval("toggleCard('activity', false);")

        # Holdings deep view BTC -> PAXG
        cdp.eval("state.activeHolding = 'BTC'; toggleCard('holdings', true);")
        record_frame("holdings_deep_BTC")
        cdp.eval("document.querySelector('[data-sw-holding=\"PAXG\"]').click();")
        cdp.eval("toggleCard('holdings', false);")

        # Coins filters + search + open SOL
        for cf in ["holding", "watching", "all"]:
            cdp.eval(f"document.querySelector('#coin-filter-pills [data-cf=\"{cf}\"]').click();")
        cdp.eval("document.querySelector('[data-open-coin=\"SOL\"]').click();")
        record_frame("coins_deep_SOL")
        cdp.eval("toggleCard('coins', false);")

        # Statements 3-tier flow reconciliation + deposit simulation + real CSV/PDF downloads
        cdp.eval("toggleCard('statements', true);")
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
                     f"netCap {cap_before}->{boot_after['portfolio']['netCapitalMicro']}, dom_cap={dom_pf_cap}, dom_hero={dom_hero}")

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
                     f"netCap after +$500 dep={boot_dep['portfolio']['netCapitalMicro']}, dom_cap={dom_pf_cap2}")

        st_csv, _, csv_bytes = http_bytes("/api/statements/2026-12.csv")
        st_pdf, _, pdf_bytes = http_bytes("/api/statements/2026-12.pdf")
        assert_check("statement_csv_pdf_real_exports",
                     st_csv == 200 and csv_bytes.startswith(b"\xEF\xBB\xBF")
                     and st_pdf == 200 and pdf_bytes.startswith(b"%PDF-1.4") and pdf_bytes.endswith(b"%%EOF\n"),
                     f"csv={len(csv_bytes)}B, pdf={len(pdf_bytes)}B")
        cdp.eval("toggleCard('statements', false);")

        # Zakat expand + Nisab/Basis toggles + real CSV/PDF exports
        cdp.eval("toggleCard('zakat', true);")
        cdp.eval("document.querySelector('#zk-nisab-group [data-zn=\"gold\"]').click();")
        cdp.eval("document.querySelector('#zk-basis-group [data-zb=\"solar\"]').click();")
        z_csv_s, _, z_csv = http_bytes("/api/zakat/export.csv?nisab=gold&basis=solar")
        z_pdf_s, _, z_pdf = http_bytes("/api/zakat/export.pdf?nisab=gold&basis=solar")
        assert_check("zakat_csv_pdf_exports",
                     z_csv_s == 200 and z_csv.startswith(b"\xEF\xBB\xBF") and b"Gold 85g" in z_csv
                     and z_pdf_s == 200 and z_pdf.startswith(b"%PDF-1.4"),
                     f"zakat_csv={len(z_csv)}B, zakat_pdf={len(z_pdf)}B")
        cdp.eval("toggleCard('zakat', false);")

        # Notification Center Full Lifecycle (open -> mark read -> dismiss -> mark all read -> clear all -> Escape close)
        cdp.eval("document.getElementById('notif-bell-btn').click();")
        time.sleep(0.2)
        notif_open = cdp.eval("document.getElementById('notif-center-panel').getAttribute('data-open') === '1'")
        notif_count_before = cdp.eval("document.querySelectorAll('#notif-list .notif-item').length")
        record_frame("notification_center_open")
        cdp.eval("document.getElementById('btn-notif-read-all').click();")
        time.sleep(0.25)
        badge_hidden = cdp.eval("document.getElementById('notif-unread-badge').hidden === true")
        cdp.eval("document.getElementById('btn-notif-clear-all').click();")
        time.sleep(0.25)
        notif_count_after = cdp.eval("document.querySelectorAll('#notif-list .notif-item').length")
        cdp.eval("document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));")
        notif_closed = cdp.eval("document.getElementById('notif-center-panel').getAttribute('data-open') === '0'")
        assert_check("notification_center_full_lifecycle",
                     notif_open and notif_count_before >= 1 and badge_hidden and notif_count_after == 0 and notif_closed,
                     f"items {notif_count_before}->0, badge_hidden={badge_hidden}, esc_closed={notif_closed}")

        # Regression check (R15): Activate engine, Clear all notifications, reload page -> engine MUST stay Active (unpaused) and 0 resurrected engine_pause_state notifications!
        hold_pause_button(cdp, 1.08)
        wait_for(lambda: http_json("/api/state")[1]["engine"].get("paused") is False, timeout=5, desc="re-activate before reload test")
        http_json("/api/notifications/action", "POST", {"action": "clear_all"})
        cdp.call("Page.navigate", {"url": f"{BASE}/"})
        wait_for(lambda: cdp.eval("window.__SBTA_LIVE_READY__ === true"), timeout=15, desc="reload while engine active")
        time.sleep(0.35)
        st_after_active_reload = http_json("/api/state")[1]
        notifs_after_active_reload = [n for n in st_after_active_reload.get("notifications", []) if not n.get("dismissed")]
        non_cal_resurrected = [n.get("dedup_key") for n in notifs_after_active_reload if n.get("dedup_key") != "aras_calibration"]
        assert_check("reload_preserves_active_engine_and_cleared_notifications",
                     st_after_active_reload["engine"].get("paused") is False and len(non_cal_resurrected) == 0,
                     f"paused={st_after_active_reload['engine'].get('paused')}, resurrected_non_cal={non_cal_resurrected}")
        # Return engine to paused before backup/settings tests
        hold_pause_button(cdp, 1.08)
        wait_for(lambda: http_json("/api/state")[1]["engine"].get("paused") is True, timeout=5, desc="pause after reload test")

        # Privacy blur check
        cdp.eval("document.getElementById('blur-btn').click();")
        time.sleep(0.35)
        blur_filter = cdp.eval("getComputedStyle(document.querySelector('.blur-sensitive')).filter")
        assert_check("privacy_blur_active", "blur(9px)" in str(blur_filter), f"filter={blur_filter}")
        cdp.eval("document.getElementById('blur-btn').click();")
        time.sleep(0.25)

        # Theme Light -> Dark
        cdp.eval("document.querySelector('[data-theme-set=\"light\"]').click();")
        f_light = record_frame("overview_light_1440", 1440, 1280)
        ls = ImageStat.Stat(Image.open(f_light).convert("RGB")).mean
        assert_check("light_mode_daylight_palette", (sum(ls) / 3) > 215, f"light_luma={sum(ls)/3:.1f}")
        light_hits = scan_text(cdp.eval("document.body.innerText"))
        assert_check("dom_11class_purity_light", len(light_hits) == 0, f"hits={light_hits}")
        cdp.eval("document.querySelector('[data-theme-set=\"dark\"]').click();")

        # Settings: Unified Single Exchange Key Form (zero split venue selector) + Left Floating Back Button + Escape Back + Zakat Toggle
        cdp.eval("document.getElementById('open-settings-btn').click();")
        record_frame("settings_unified_key_and_profile")
        settings_hits = scan_text(cdp.eval("document.body.innerText"))
        assert_check("dom_11class_purity_settings", len(settings_hits) == 0, f"hits={settings_hits}")

        settings_ui = cdp.eval("""(() => {
          const splitBtns = document.querySelectorAll('[data-env-set]').length;
          const backBtn = document.getElementById('back-overview-btn');
          const br = backBtn.getBoundingClientRect();
          const exCardW = document.getElementById('card-exchange-keys').getBoundingClientRect().width;
          const profCardW = document.getElementById('card-profile').getBoundingClientRect().width;
          const hasUnifiedKey = Boolean(document.getElementById('inp-binance-key') && document.getElementById('inp-binance-secret'));
          return {
            splitBtns,
            hasUnifiedKey,
            backLeft: br.left < window.innerWidth / 2,
            backW: br.width,
            backH: br.height,
            exCardW,
            profCardW
          };
        })()""")
        assert_check("unified_single_exchange_key_and_left_back_button",
                     settings_ui["splitBtns"] == 0 and settings_ui["hasUnifiedKey"]
                     and settings_ui["backLeft"] and settings_ui["backW"] >= 44 and settings_ui["backH"] >= 44
                     and settings_ui["exCardW"] >= 800 and settings_ui["profCardW"] >= 800,
                     f"splitBtns={settings_ui['splitBtns']}, backLeft={settings_ui['backLeft']}, size={settings_ui['backW']:.0f}x{settings_ui['backH']:.0f}, cardW={settings_ui['exCardW']:.0f}")

        # Escape key from Settings returns to Overview
        cdp.eval("document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));")
        assert_check("settings_escape_returns_to_overview",
                     cdp.eval("document.documentElement.getAttribute('data-view')") == "overview",
                     "Escape navigated settings -> overview")

        # Toggle Zakat OFF -> 7-card in-place zero-gap -> ON -> 8-card
        cdp.eval("document.getElementById('open-settings-btn').click();")
        cdp.eval("document.getElementById('sw-zakat-toggle').click();")
        cdp.eval("document.getElementById('back-overview-btn').click();")
        cards7 = cdp.eval("""Array.from(document.querySelectorAll('section[data-card]')).filter(el => !el.hidden && el.getAttribute('data-hidden') !== '1').map(el => ({id: el.dataset.card, span: el.dataset.colSpan, exp: el.dataset.expanded === '1'}))""")
        rows7 = check_zero_gap_in_place(cards7)
        assert_check("zero_gap_7cards_zakat_off", len(cards7) == 7, f"rows={rows7}")
        record_frame("overview_7cards_zakat_off")
        cdp.eval("document.getElementById('open-settings-btn').click(); document.getElementById('sw-zakat-toggle').click(); document.getElementById('back-overview-btn').click();")

        # Steady-state RSS check before encrypted backup/restore cycles
        h_pre = http_json("/api/health")[1]
        assert_check("steady_state_pre_backup_rss",
                     h_pre["ok"] and h_pre["slabBytes"] < 4 * 1024 * 1024 and h_pre["rssBytes"] < 80 * 1024 * 1024,
                     f"slab={h_pre['slabBytes']}B (<4MB), rss={h_pre['rssBytes']/1048576:.1f}MB")

        # Encrypted Backup export + tamper fail-closed + state mutation + valid rollback restore
        pre_bkp_cap = http_json("/api/bootstrap")[1]["portfolio"]["netCapitalMicro"]
        st_ex, ex = http_json("/api/backup/export", "POST", {"passphrase": "qa-strong-passphrase"})
        assert_check("backup_export_ok", st_ex == 200 and ex["sizeBytes"] > 200, f"size={ex.get('sizeBytes')}B")
        raw_bkp = bytearray(base64.b64decode(ex["archiveB64"]))
        raw_bkp[len(raw_bkp) // 2] ^= 0x01
        st_bad, _ = http_json("/api/backup/restore", "POST", {"passphrase": "qa-strong-passphrase", "archiveB64": base64.b64encode(bytes(raw_bkp)).decode()})
        st_wp, _ = http_json("/api/backup/restore", "POST", {"passphrase": "wrong-pass", "archiveB64": ex["archiveB64"]})
        st_mut, mut_res = http_json("/api/flows/simulate-deposit", "POST", {"amountUsd": 500})
        mut_cap = mut_res["snapshot"]["portfolio"]["netCapitalMicro"]
        st_ok, ok_res = http_json("/api/backup/restore", "POST", {"passphrase": "qa-strong-passphrase", "archiveB64": ex["archiveB64"]})
        post_rst_cap = ok_res.get("snapshot", {}).get("portfolio", {}).get("netCapitalMicro")
        assert_check("backup_fail_closed_and_roundtrip",
                     st_bad == 400 and st_wp == 400 and st_mut == 200 and mut_cap == pre_bkp_cap + 500_000_000
                     and st_ok == 200 and post_rst_cap == pre_bkp_cap,
                     f"tamper={st_bad}, wrong_pw={st_wp}, rolled_back={post_rst_cap}")

        # Multi-width responsive sweep (1440, 1280, 960, 768, 480, 390, 360): overflow, >=44x44 topbar hit targets, & top-center toast alignment!
        for w in [1440, 1280, 960, 768, 480, 390, 360, 1440]:
            cdp.call("Emulation.setDeviceMetricsOverride", {"width": w, "height": 1000, "deviceScaleFactor": 2, "mobile": False})
            time.sleep(0.12)
            resp_audit = cdp.eval("""(() => {
              showToast('Top center responsive verification');
              const noOverflow = document.documentElement.scrollWidth <= window.innerWidth;
              const toastR = document.getElementById('toast').getBoundingClientRect();
              const tbR = document.getElementById('topbar').getBoundingClientRect();
              const centerErr = Math.abs((toastR.left + toastR.width / 2) - window.innerWidth / 2);
              const btns = Array.from(document.querySelectorAll('.topbar button')).filter(b => {
                const s = getComputedStyle(b);
                return !b.hidden && s.display !== 'none' && s.visibility !== 'hidden';
              });
              const minBtn = btns.reduce((acc, b) => {
                const r = b.getBoundingClientRect();
                return Math.min(acc, Math.round(r.width), Math.round(r.height));
              }, 999);
              let overlaps = 0;
              for (let i = 0; i < btns.length; i++) {
                const a = btns[i].getBoundingClientRect();
                for (let j = i + 1; j < btns.length; j++) {
                  const c = btns[j].getBoundingClientRect();
                  const ix = Math.max(0, Math.min(a.right, c.right) - Math.max(a.left, c.left));
                  const iy = Math.max(0, Math.min(a.bottom, c.bottom) - Math.max(a.top, c.top));
                  if (ix > 1 && iy > 1) overlaps++;
                }
              }
              return { noOverflow, centerErr, belowTb: toastR.top >= tbR.bottom - 1, minBtn, overlaps };
            })()""")
            assert_check(f"responsive_topbar_and_toast_{w}",
                         resp_audit["noOverflow"] and resp_audit["centerErr"] <= 4.0
                         and resp_audit["belowTb"] and resp_audit["minBtn"] >= 44 and resp_audit["overlaps"] == 0,
                         f"w={w}px, centerErr={resp_audit['centerErr']:.2f}px, minTap={resp_audit['minBtn']}px, overlaps={resp_audit['overlaps']}")
            if w in (1280, 960, 768, 390, 360):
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
                     f"ok={sum(c==200 for c in codes)}/120, slab={h_post['slabBytes']}B, rss={h_post['rssBytes']/1048576:.1f}MB")

        # Software Updates E2E: tamper rejection -> same-version block -> real signed check -> download -> atomic swap
        st_tamper, tamper_res = http_json("/api/update/check", "POST", {})
        assert_check("updater_tamper_rejected",
                     st_tamper == 200 and tamper_res.get("manifestVerified") is False and tamper_res.get("updateAvailable") is False,
                     f"manifestVerified={tamper_res.get('manifestVerified')}")

        manifest_mode["mode"] = "same"
        st_same_chk, same_chk = http_json("/api/update/check", "POST", {})
        st_same_dl, _ = http_json("/api/update/download", "POST", {})
        assert_check("updater_same_version_blocked",
                     st_same_chk == 200 and same_chk.get("updateAvailable") is False and st_same_dl == 400,
                     f"updateAvailable={same_chk.get('updateAvailable')}, same_dl_status={st_same_dl}")

        manifest_mode["mode"] = "upgrade"
        cdp.eval("document.getElementById('open-settings-btn').click();")
        cdp.eval("document.getElementById('btn-check-update').click();")
        wait_for(lambda: r if (r := http_json("/api/update/status")[1]).get("updateAvailable") else None, timeout=10, desc="updater detects v4.2.0")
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
                     f"ver={upd_ready.get('stagedVersion')}, swapped_bytes={len(fake_exe.read_bytes())}")
        cdp.eval("document.getElementById('back-overview-btn').click();")

        # Re-save user_name + custom cardOrder right after backup restore so we verify SQLite restart persistence of prefs too!
        cdp.eval("persistUserName('Tariq');")
        time.sleep(0.25)
        order_before_restart = cdp.eval("Array.from(document.querySelectorAll('section[data-card]')).map(el => el.dataset.card)")

        # Full daemon restart persistence test (capital, user_name, card_order, zakatEnabled, and session re-open calibration banner!)
        time.sleep(0.3)
        daemon.terminate()
        daemon.wait(timeout=5)
        daemon = start_daemon()
        h_restart = wait_for(lambda: http_json("/api/health")[1] if http_json("/api/health")[0] == 200 else None, desc="daemon restart /api/health")
        boot_restarted = http_json("/api/state")[1]
        restarted_name = boot_restarted.get("user_name") or boot_restarted.get("prefs", {}).get("user_name")
        assert_check("restart_full_persistence",
                     not boot_restarted["flows"]["hasQuarantined"]
                     and boot_restarted["portfolio"]["netCapitalMicro"] == cap_before + 250_000_000
                     and boot_restarted["workspace"].get("zakatEnabled") is True
                     and restarted_name == "Tariq"
                     and h_restart["rssBytes"] < 64 * 1024 * 1024,
                     f"netCap={boot_restarted['portfolio']['netCapitalMicro']}, user_name='{restarted_name}', restart_rss={h_restart['rssBytes']/1048576:.1f}MB")

        cdp.eval("sessionStorage.clear();")
        cdp.call("Page.navigate", {"url": f"{BASE}/"})
        wait_for(lambda: cdp.eval("window.__SBTA_LIVE_READY__ === true"), timeout=15, desc="UI reload after restart")
        time.sleep(0.3)
        reload_check = cdp.eval("""(() => ({
          greet: document.getElementById('greeting-headline').textContent.trim(),
          order: Array.from(document.querySelectorAll('section[data-card]')).map(el => el.dataset.card),
          calBannerVisible: !document.getElementById('cal-toast-banner').hidden
        }))()""")
        assert_check("reload_persists_name_card_order_and_reopen_cal_banner",
                     "Tariq" in reload_check["greet"]
                     and reload_check["order"] == order_before_restart
                     and reload_check["calBannerVisible"],
                     f"greet='{reload_check['greet']}', order_match={reload_check['order'] == order_before_restart}, reopen_cal={reload_check['calBannerVisible']}")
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
    if ff_res.returncode != 0:
        subprocess.run([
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
