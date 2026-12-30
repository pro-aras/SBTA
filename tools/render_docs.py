#!/usr/bin/env python3
# edit: opencode (DeepSeek V4.1 Flash 1214 Free), 2026-12-23 11:57 +04 — local static HTML renderer for SBTA V2 docs (no external deps)
# edit: OpenCode (DeepSeek V4.1 Flash), 2026-12-30 10:25 +0400 — remove stale hardcoded commit hash from footer
import html
import re
import sys
from pathlib import Path


def inline(text: str) -> str:
    parts = re.split(r"(`[^`]+`)", text)
    out = []
    for part in parts:
        if part.startswith("`") and part.endswith("`") and len(part) >= 2:
            out.append("<code>" + html.escape(part[1:-1]) + "</code>")
        else:
            s = html.escape(part)
            s = re.sub(r"\[([^\]]+)\]\(([^)]+)\)", r'<a href="\2">\1</a>', s)
            s = re.sub(r"\*\*([^*]+)\*\*", r"<strong>\1</strong>", s)
            out.append(s)
    return "".join(out)


def slugify(text: str) -> str:
    s = re.sub(r"[`*]", "", text)
    s = re.sub(r"[^a-zA-Z0-9]+", "-", s).strip("-").lower()
    return s or "section"


def split_row(line: str):
    line = line.strip()
    if line.startswith("|"):
        line = line[1:]
    if line.endswith("|"):
        line = line[:-1]
    return [c.strip() for c in line.split("|")]


def is_table_sep(line: str) -> bool:
    return bool(re.match(r"^\s*\|?\s*:?-{2,}:?\s*(\|\s*:?-{2,}:?\s*)+\|?\s*$", line))


def render_table(lines, start):
    header = split_row(lines[start])
    aligns = []
    for c in split_row(lines[start + 1]):
        c = c.strip()
        if c.startswith(":") and c.endswith(":"):
            aligns.append("center")
        elif c.endswith(":"):
            aligns.append("right")
        else:
            aligns.append("left")
    rows = []
    i = start + 2
    while i < len(lines) and lines[i].strip().startswith("|"):
        rows.append(split_row(lines[i]))
        i += 1
    out = ['<div class="table-wrap"><table><thead><tr>']
    for idx, cell in enumerate(header):
        al = aligns[idx] if idx < len(aligns) else "left"
        out.append(f'<th style="text-align:{al}">{inline(cell)}</th>')
    out.append("</tr></thead><tbody>")
    for row in rows:
        out.append("<tr>")
        for idx, cell in enumerate(row):
            al = aligns[idx] if idx < len(aligns) else "left"
            out.append(f'<td style="text-align:{al}">{inline(cell)}</td>')
        out.append("</tr>")
    out.append("</tbody></table></div>")
    return "".join(out), i


class Item:
    def __init__(self, text, ordered):
        self.text = text
        self.ordered = ordered
        self.children = []


def parse_list_items(raw_lines):
    root = []
    stack = [(-1, root)]
    for line in raw_lines:
        m = re.match(r"^(\s*)([-*]|\d+\.)\s+(.*)$", line)
        if not m:
            continue
        indent = len(m.group(1))
        ordered = m.group(2)[0].isdigit()
        node = Item(m.group(3), ordered)
        while len(stack) > 1 and indent <= stack[-1][0]:
            stack.pop()
        stack[-1][1].append(node)
        stack.append((indent, node.children))
    return root


def render_items(items):
    out = []
    i = 0
    while i < len(items):
        tag = "ol" if items[i].ordered else "ul"
        out.append(f"<{tag}>")
        while i < len(items) and items[i].ordered == (tag == "ol"):
            it = items[i]
            out.append("<li>" + inline(it.text))
            if it.children:
                out.append(render_items(it.children))
            out.append("</li>")
            i += 1
        out.append(f"</{tag}>")
    return "".join(out)


def markdown_to_html(md: str):
    lines = md.splitlines()
    out = []
    toc = []
    i = 0
    n = len(lines)

    while i < n:
        line = lines[i]
        stripped = line.strip()

        # fenced code
        if stripped.startswith("```"):
            lang = stripped[3:].strip() or "text"
            i += 1
            code = []
            while i < n and not lines[i].strip().startswith("```"):
                code.append(lines[i])
                i += 1
            i += 1
            cls = "diagram" if lang not in ("yaml", "json", "rust", "bash", "toml") else f"language-{lang}"
            out.append(
                f'<pre class="{cls}"><code>' + html.escape("\n".join(code)) + "</code></pre>"
            )
            continue

        # blank
        if not stripped:
            i += 1
            continue

        # horizontal rule
        if re.match(r"^-{3,}\s*$", stripped):
            out.append("<hr>")
            i += 1
            continue

        # heading
        m = re.match(r"^(#{1,4})\s+(.*)$", line)
        if m:
            level = len(m.group(1))
            text = m.group(2).strip()
            sid = slugify(text)
            if level == 2:
                toc.append((sid, text))
            out.append(f'<h{level} id="{sid}">{inline(text)}</h{level}>')
            i += 1
            continue

        # table
        if "|" in line and i + 1 < n and is_table_sep(lines[i + 1]):
            table_html, i = render_table(lines, i)
            out.append(table_html)
            continue

        # list block
        if re.match(r"^\s*([-*]|\d+\.)\s+", line):
            block = []
            while i < n and re.match(r"^\s*([-*]|\d+\.)\s+", lines[i]):
                block.append(lines[i])
                i += 1
            out.append(render_items(parse_list_items(block)))
            continue

        # paragraph (collect consecutive ordinary lines)
        para = [line.strip()]
        i += 1
        while (
            i < n
            and lines[i].strip()
            and not lines[i].strip().startswith("```")
            and not re.match(r"^(#{1,4})\s+", lines[i])
            and not re.match(r"^-{3,}\s*$", lines[i])
            and not re.match(r"^\s*([-*]|\d+\.)\s+", lines[i])
            and not ("|" in lines[i] and i + 1 < n and is_table_sep(lines[i + 1]))
        ):
            para.append(lines[i].strip())
            i += 1
        out.append("<p>" + "<br>".join(inline(x) for x in para) + "</p>")

    return "\n".join(out), toc


CSS = r"""
:root {
  --bg: #f4f6f9;
  --surface: #ffffff;
  --surface-2: #eef2f6;
  --ink: #15212c;
  --muted: #5a6b7b;
  --line: #d9e1e9;
  --accent: #0b6f8a;
  --accent-ink: #ffffff;
  --warn-bg: #fff4da;
  --warn-line: #e8b64c;
  --warn-ink: #6b4a05;
  --code-bg: #f1f5f8;
  --diagram-bg: #f7f9fb;
  --shadow: 0 10px 30px rgba(20, 40, 60, .07);
  color-scheme: light;
}
@media (prefers-color-scheme: dark) {
  :root:not([data-theme="light"]) {
    --bg: #0c1219;
    --surface: #131c26;
    --surface-2: #1a2633;
    --ink: #e6eef6;
    --muted: #95a6b8;
    --line: #27384a;
    --accent: #5cc8e8;
    --accent-ink: #06212b;
    --warn-bg: #2b2414;
    --warn-line: #7a6225;
    --warn-ink: #f0d38a;
    --code-bg: #0e171f;
    --diagram-bg: #0b141c;
    --shadow: 0 10px 30px rgba(0, 0, 0, .35);
    color-scheme: dark;
  }
}
:root[data-theme="dark"] {
  --bg: #0c1219;
  --surface: #131c26;
  --surface-2: #1a2633;
  --ink: #e6eef6;
  --muted: #95a6b8;
  --line: #27384a;
  --accent: #5cc8e8;
  --accent-ink: #06212b;
  --warn-bg: #2b2414;
  --warn-line: #7a6225;
  --warn-ink: #f0d38a;
  --code-bg: #0e171f;
  --diagram-bg: #0b141c;
  --shadow: 0 10px 30px rgba(0, 0, 0, .35);
  color-scheme: dark;
}
* { box-sizing: border-box; }
html { scroll-behavior: smooth; }
body {
  margin: 0;
  background: var(--bg);
  color: var(--ink);
  font: 15.5px/1.65 ui-sans-serif, system-ui, -apple-system, "Segoe UI", Roboto, "Helvetica Neue", Arial, sans-serif;
  -webkit-font-smoothing: antialiased;
}
.topbar {
  position: sticky;
  top: 0;
  z-index: 20;
  backdrop-filter: blur(12px);
  background: color-mix(in srgb, var(--bg) 84%, transparent);
  border-bottom: 1px solid var(--line);
}
.topbar-inner {
  max-width: 1280px;
  margin: 0 auto;
  padding: 12px 24px;
  display: flex;
  align-items: center;
  gap: 14px;
  flex-wrap: wrap;
}
.brand { font-weight: 750; letter-spacing: -.01em; font-size: 16px; }
.brand span { color: var(--accent); }
.pill {
  font-size: 11.5px;
  font-weight: 700;
  letter-spacing: .05em;
  text-transform: uppercase;
  padding: 4px 9px;
  border-radius: 999px;
  background: var(--warn-bg);
  color: var(--warn-ink);
  border: 1px solid var(--warn-line);
}
.spacer { flex: 1; }
.top-link, button {
  font: inherit;
  font-size: 13px;
  color: var(--ink);
  background: var(--surface);
  border: 1px solid var(--line);
  border-radius: 8px;
  padding: 6px 11px;
  text-decoration: none;
  cursor: pointer;
}
.top-link:hover, button:hover { border-color: var(--accent); color: var(--accent); }
.layout {
  max-width: 1280px;
  margin: 0 auto;
  padding: 28px 24px 80px;
  display: grid;
  grid-template-columns: 250px minmax(0, 1fr);
  gap: 34px;
}
.toc {
  position: sticky;
  top: 76px;
  align-self: start;
  max-height: calc(100vh - 100px);
  overflow: auto;
  font-size: 13px;
  border: 1px solid var(--line);
  background: var(--surface);
  border-radius: 12px;
  padding: 14px 12px;
  box-shadow: var(--shadow);
}
.toc h2 {
  font-size: 11px;
  letter-spacing: .08em;
  text-transform: uppercase;
  color: var(--muted);
  margin: 0 8px 8px;
  padding: 0;
  border: 0;
}
.toc a {
  display: block;
  color: var(--muted);
  text-decoration: none;
  padding: 5px 8px;
  border-radius: 6px;
  line-height: 1.35;
}
.toc a:hover { color: var(--ink); background: var(--surface-2); }
article {
  min-width: 0;
  background: var(--surface);
  border: 1px solid var(--line);
  border-radius: 16px;
  padding: 34px 42px 50px;
  box-shadow: var(--shadow);
}
h1 { font-size: 30px; line-height: 1.2; letter-spacing: -.025em; margin: 0 0 12px; }
h2 { font-size: 21px; line-height: 1.3; letter-spacing: -.015em; margin: 42px 0 14px; padding-top: 24px; border-top: 1px solid var(--line); }
h3 { font-size: 16.5px; margin: 26px 0 8px; }
h4 { font-size: 14.5px; margin: 20px 0 6px; }
p { margin: 10px 0; }
article > p:first-of-type { color: var(--muted); font-size: 14px; margin-bottom: 18px; }
a { color: var(--accent); text-underline-offset: 2px; }
strong { font-weight: 680; }
hr { border: 0; border-top: 1px solid var(--line); margin: 30px 0; }
code {
  font: 0.88em/1.45 ui-monospace, SFMono-Regular, Menlo, Consolas, "Liberation Mono", monospace;
  background: var(--code-bg);
  padding: 1px 5px;
  border-radius: 5px;
  overflow-wrap: anywhere;
}
pre {
  margin: 14px 0;
  padding: 14px 16px;
  overflow-x: auto;
  background: var(--code-bg);
  border: 1px solid var(--line);
  border-radius: 10px;
  line-height: 1.5;
}
pre.diagram { background: var(--diagram-bg); }
pre code { background: transparent; padding: 0; font-size: 12.8px; overflow-wrap: normal; white-space: pre; }
ul, ol { padding-left: 24px; margin: 10px 0; }
li { margin: 5px 0; }
li > ul, li > ol { margin-top: 5px; }
blockquote { margin: 14px 0; padding: 8px 16px; border-left: 3px solid var(--accent); background: var(--surface-2); color: var(--muted); }
.table-wrap { overflow-x: auto; margin: 14px 0; border: 1px solid var(--line); border-radius: 10px; }
table { width: 100%; border-collapse: collapse; font-size: 13.5px; }
th, td { padding: 8px 11px; border-bottom: 1px solid var(--line); vertical-align: top; }
th { background: var(--surface-2); font-weight: 700; white-space: nowrap; }
tbody tr:last-child td { border-bottom: 0; }
tbody tr:hover { background: color-mix(in srgb, var(--surface-2) 55%, transparent); }
footer.meta { max-width: 1280px; margin: 0 auto; padding: 0 24px 30px; color: var(--muted); font-size: 12.5px; }
@media (max-width: 980px) {
  .layout { display: block; padding: 18px 14px 50px; }
  .toc { position: static; max-height: none; margin-bottom: 18px; }
  article { padding: 24px 20px 34px; }
  .topbar-inner { padding: 10px 14px; }
  h1 { font-size: 25px; }
  footer.meta { padding: 0 14px 24px; }
}
@media print {
  .topbar, .toc, footer.meta { display: none; }
  .layout { display: block; padding: 0; }
  article { border: 0; box-shadow: none; padding: 0; }
  body { background: #fff; color: #000; }
  pre { white-space: pre-wrap; }
}
"""

JS = r"""
(function () {
  var root = document.documentElement;
  var btn = document.getElementById('themeToggle');
  if (!btn) return;
  var stored = null;
  try { stored = localStorage.getItem('sbta-v2-theme'); } catch (e) {}
  if (stored === 'light' || stored === 'dark') root.setAttribute('data-theme', stored);
  function current() {
    var attr = root.getAttribute('data-theme');
    if (attr === 'light' || attr === 'dark') return attr;
    return window.matchMedia && window.matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light';
  }
  function label() { btn.textContent = current() === 'dark' ? 'Light mode' : 'Dark mode'; }
  btn.addEventListener('click', function () {
    var next = current() === 'dark' ? 'light' : 'dark';
    root.setAttribute('data-theme', next);
    try { localStorage.setItem('sbta-v2-theme', next); } catch (e) {}
    label();
  });
  label();
})();
"""


def main():
    src = Path(sys.argv[1])
    dst = Path(sys.argv[2])
    md = src.read_text(encoding="utf-8")
    body, toc = markdown_to_html(md)

    toc_html = "\n".join(f'<a href="#{sid}">{html.escape(text)}</a>' for sid, text in toc)
    page = f"""<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>SBTA V2 — Architecture</title>
<style>{CSS}</style>
</head>
<body>
<header class="topbar">
  <div class="topbar-inner">
    <div class="brand">SBTA <span>V2</span> · Architecture</div>
    <span class="pill">Draft for approval</span>
    <div class="spacer"></div>
    <a class="top-link" href="ARCHITECTURE.md">Raw Markdown</a>
    <button id="themeToggle" type="button">Dark mode</button>
  </div>
</header>
<div class="layout">
  <nav class="toc" aria-label="Contents">
    <h2>Contents</h2>
    {toc_html}
  </nav>
  <article>
{body}
  </article>
</div>
<footer class="meta">
  Rendered from <code>ARCHITECTURE.md</code> · SBTA V2 architecture draft · no implementation yet.
</footer>
<script>{JS}</script>
</body>
</html>
"""
    dst.write_text(page, encoding="utf-8")
    print(f"wrote {dst} ({len(page)} bytes, {len(toc)} sections)")


if __name__ == "__main__":
    main()
