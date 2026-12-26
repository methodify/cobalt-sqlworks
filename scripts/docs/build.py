"""Build cobaltsql.org: the user guide from docs/guide/*.md, and the homepage from docs/guide/_home.html.

    pip install markdown pygments pillow
    python scripts/docs/build.py            build into site/
    python scripts/docs/build.py --serve    build, then serve it on http://localhost:8016

A page is Markdown with `title:`, `tile:` (scripts/docs/tiles.py), and `summary:` lines on top. On top of Markdown:

    ![What it shows](results.webp "Caption")   a picture of site/img; add {.narrow} for a small one
    [text](plans) or [text](plans#findings)    another page of the guide
    {key:query.run}                            a command's default shortcut, from commands.rs
    {commands}                                 every command with its shortcut
    > **Tip:** ...                             a note

It stops on a link, a picture, a tile, or a command that isn't there.
"""
import functools, hashlib, html, http.server, json, pathlib, re, sys

import markdown
from PIL import Image

sys.path.insert(0, str(pathlib.Path(__file__).parent))
from tiles import DRAWINGS, tile

ROOT = pathlib.Path(__file__).resolve().parents[2]
GUIDE, SITE = ROOT / "docs/guide", ROOT / "site"
REPO = "https://github.com/methodify/cobalt-sqlworks"
problems = []


def commands():
    text = (ROOT / "crates/cobalt-workbench/src/commands.rs").read_text(encoding="utf-8")
    found = re.findall(r'CommandInfo \{ cmd: Command::\w+, id: "([^"]+)", label: "((?:[^"\\]|\\.)*)", category: Category::(\w+), default_key: (?:None|Some\("([^"]+)"\)) \}', text)
    return {i: (label, category, key) for i, label, category, key in found}


COMMANDS = commands()
NAMES = {"Backslash": "\\", "Slash": "/", "Comma": ",", "Equals": "=", "Minus": "-", "ArrowUp": "Up", "ArrowDown": "Down", "ArrowLeft": "Left", "ArrowRight": "Right"}


def keys(combo):
    return "<kbd>" + "+".join(NAMES.get(k, k) for k in combo.split("+")) + "</kbd>"


def macros(text, page):
    def key(m):
        c = COMMANDS.get(m[1])
        if not c or not c[2]:
            problems.append(f"{page}: no shortcut for {m[1]}")
            return "?"
        return keys(c[2])

    def table(_):
        out, seen = [], None
        for label, category, combo in sorted(COMMANDS.values(), key=lambda c: list(dict.fromkeys(x[1] for x in COMMANDS.values())).index(c[1])):
            if category != seen:
                out.append(f"\n## {category}\n\n| Command | Shortcut |\n|---|---|")
                seen = category
            out.append(f"| {label} | {keys(combo) if combo else ''} |")
        return "\n".join(out)

    return re.sub(r"\{commands\}", table, re.sub(r"\{key:([\w.]+)\}", key, text))


class Page:
    def __init__(self, name, section):
        self.name, self.section = name, section
        head, _, self.body = (GUIDE / f"{name}.md").read_text(encoding="utf-8").replace("\r\n", "\n").partition("\n---\n")
        meta = dict(line.split(": ", 1) for line in head.splitlines() if ": " in line)
        self.title, self.tile, self.summary = meta["title"], meta["tile"], meta["summary"]
        self.short = meta.get("short", self.title)
        if self.tile not in DRAWINGS:
            problems.append(f"{name}: no tile {self.tile}")
        self.url = f"/docs/{name}/"

    def render(self, pages):
        md = markdown.Markdown(extensions=["extra", "toc", "codehilite", "sane_lists"], extension_configs={"codehilite": {"guess_lang": False}, "toc": {"toc_depth": "2-3"}})
        out = md.convert(macros(self.body, self.name))
        out = re.sub(r"<p>(<img [^>]*>)</p>", lambda m: self.figure(m[1]), out)
        out = re.sub(r"<table>(.*?)</table>", r'<div class="scroll"><table>\1</table></div>', out, flags=re.S)
        out = re.sub(r'href="([^"]*)"', lambda m: f'href="{self.link(m[1], pages)}"', out)
        out = out.replace("<blockquote>", '<aside class="note">').replace("</blockquote>", "</aside>")
        self.ids = set(re.findall(r'id="([^"]+)"', out))
        self.toc = [t for t in md.toc_tokens]
        self.html = out

    def figure(self, img):
        a = dict(re.findall(r'(\w+)="([^"]*)"', img))
        if not a.get("alt"):
            problems.append(f"{self.name}: {a['src']} has no description")
        return picture(a["src"], a.get("alt", ""), a.get("title", ""), a.get("class", ""), self.name)

    def link(self, to, pages):
        if re.match(r"https?:|mailto:|/", to):
            return to
        name, _, part = to.partition("#")
        if name and name not in pages:
            problems.append(f"{self.name}: no page {name}")
        self.links = getattr(self, "links", []) + ([(name or self.name, part)] if part else [])
        return (f"/docs/{name}/" if name else "") + (f"#{part}" if part else "")


def picture(src, alt, caption="", cls="", page="", lazy=True):
    f = SITE / "img" / src
    if not f.exists():
        problems.append(f"{page}: no picture {src}")
        return ""
    w, h = Image.open(f).size
    cap = f"<figcaption>{caption}</figcaption>" if caption else ""
    return f'<figure class="shot {cls}"><a href="/img/{src}" aria-label="Open the picture at full size"><img src="/img/{src}" alt="{alt}" width="{w}" height="{h}"{" loading=lazy" if lazy else ""}></a>{cap}</figure>'


def nav():
    sections = []
    for line in (GUIDE / "nav.txt").read_text(encoding="utf-8").splitlines():
        if not line.strip() or line.startswith("#"):
            continue
        if line.startswith(" "):
            sections[-1][1].append(Page(line.strip(), sections[-1][0]))
        else:
            sections.append((line.strip(), []))
    return sections


def shell(title, summary, body, path, cls="", search=True):
    v = hashlib.sha1((SITE / "site.css").read_bytes() + (SITE / "site.js").read_bytes()).hexdigest()[:8]
    here = lambda p: ' aria-current="true"' if path.startswith(p) else ""
    return f"""<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{html.escape(title)}</title>
<meta name="description" content="{html.escape(summary)}">
<meta property="og:title" content="{html.escape(title)}">
<meta property="og:description" content="{html.escape(summary)}">
<meta property="og:image" content="https://cobaltsql.org/img/card.png">
<meta name="twitter:card" content="summary_large_image">
<meta name="theme-color" content="#eef3fa" media="(prefers-color-scheme: light)">
<meta name="theme-color" content="#0b1a4a" media="(prefers-color-scheme: dark)">
<link rel="canonical" href="https://cobaltsql.org{path}">
<link rel="icon" href="/favicon.png">
<link rel="preload" href="/fonts/commissioner.woff2" as="font" type="font/woff2" crossorigin>
<link rel="stylesheet" href="/site.css?v={v}">
<script src="/site.js?v={v}" defer></script>
</head>
<body class="{cls}">
<a class="skip" href="#main">Skip to content</a>
<header class="top">
<a class="brand" href="/"><img src="/icon-256.png" alt="" width="36" height="36"><span>Cobalt SQL Works</span></a>
<nav aria-label="Site"><a href="/docs/"{here("/docs/")}>User guide</a><a href="/#download">Download</a><a href="{REPO}">GitHub</a></nav>
<button class="find" type="button" data-search><span>Search the guide</span> <kbd>/</kbd></button>
</header>
{body}
<footer class="foot">
<div class="frieze" aria-hidden="true">{"".join(tile(n) for n in ("export", "start", "local", "plan", "help", "key", "fabric", "agent", "notebook", "world", "spark", "grid", "history", "query", "install", "package"))}</div>
<div class="foot-in">
<p>Cobalt SQL Works is free and open source under the MIT and Apache 2.0 licenses. It isn't affiliated with Microsoft.</p>
<p><a href="/docs/">User guide</a> <a href="{REPO}">Source code</a> <a href="{REPO}/issues">Report a problem</a> <a href="{REPO}/blob/main/CHANGELOG.md">Changelog</a> <a href="/docs/privacy/">Privacy</a></p>
</div>
</footer>
<dialog class="search" aria-label="Search the guide"><form method="dialog"><input type="search" placeholder="Search the guide" aria-label="Search the guide" autocomplete="off"><button>Close</button></form><ol role="list"></ol></dialog>
</body>
</html>
"""


def sidebar(sections, at=None):
    out = []
    for name, pages in sections:
        items = "".join(f'<li><a href="{p.url}"{" aria-current=page" if p is at else ""}>{p.short}</a></li>' for p in pages)
        out.append(f"<h2>{name}</h2><ul>{items}</ul>")
    return "".join(out)


def write(path, text):
    f = SITE / path.strip("/") / "index.html"
    f.parent.mkdir(parents=True, exist_ok=True)
    f.write_text(text, encoding="utf-8", newline="\n")


def main():
    sections = nav()
    flat = [p for _, pages in sections for p in pages]
    by_name = {p.name: p for p in flat}
    unlisted = {f.stem for f in GUIDE.glob("*.md")} - set(by_name)
    problems.extend(f"{n}.md isn't in nav.txt" for n in unlisted)
    index = []
    for p in flat:
        p.render(by_name)
    for p in flat:
        for name, part in getattr(p, "links", []):
            if name in by_name and part not in by_name[name].ids:
                problems.append(f"{p.name}: no heading {part} on {name}")
        parts = re.split(r'<h[23] id="([^"]+)">(.*?)</h[23]>', p.html)
        plain = lambda t: re.sub(r"\s+", " ", html.unescape(re.sub(r"<[^>]+>", " ", re.sub(r"<pre>.*?</pre>", " ", t, flags=re.S)))).strip()
        index.append({"u": p.url, "p": p.title, "h": "", "t": p.summary + " " + plain(parts[0])})
        for i in range(1, len(parts), 3):
            index.append({"u": f"{p.url}#{parts[i]}", "p": p.title, "h": plain(parts[i + 1]), "t": plain(parts[i + 2])})
        i = flat.index(p)
        turn = "".join(f'<a class="{c}" href="{q.url}"><span>{w}</span>{q.title}</a>' for c, w, q in (("prev", "Previous", flat[i - 1] if i else None), ("next", "Next", flat[i + 1] if i + 1 < len(flat) else None)) if q)
        toc = "".join(f'<li><a href="#{t["id"]}">{t["name"]}</a></li>' for t in p.toc)
        body = f"""<div class="guide">
<details class="side" open><summary>All pages</summary><nav aria-label="Guide">{sidebar(sections, p)}</nav></details>
<main id="main"><article>
<header class="lead">{tile(p.tile)}<div><h1>{p.title}</h1><p>{p.summary}</p></div></header>
{p.html}
</article><nav class="turn" aria-label="Next pages">{turn}</nav>
<p class="fix">Something wrong or missing? <a href="{REPO}/edit/main/docs/guide/{p.name}.md">Edit this page on GitHub</a>.</p></main>
<nav class="toc" aria-label="On this page">{f"<h2>On this page</h2><ul>{toc}</ul>" if len(p.toc) > 1 else ""}</nav>
</div>"""
        write(p.url, shell(f"{p.title} - Cobalt SQL Works", p.summary, body, p.url, "docs"))
    cards = "".join(f'<section><h2>{name}</h2><ul role="list" class="shelf">' + "".join(f'<li><a href="{p.url}">{tile(p.tile)}<span><strong>{p.title}</strong>{p.summary}</span></a></li>' for p in pages) + "</ul></section>" for name, pages in sections)
    write("/docs/", shell("User guide - Cobalt SQL Works", "Everything Cobalt SQL Works does, and how to use it.", f'<main id="main" class="contents"><h1>User guide</h1><p class="big">Everything Cobalt does, and how to use it. If this is your first time here, begin with <a href="/docs/start/">your first query</a>.</p>{cards}</main>', "/docs/", "docs-home"))
    (SITE / "docs/search.json").write_text(json.dumps(index, ensure_ascii=False, separators=(",", ":")), encoding="utf-8")
    home = (GUIDE / "_home.html").read_text(encoding="utf-8")
    home = re.sub(r"\{tile:(\w+)\}", lambda m: tile(m[1]), home)
    home = re.sub(r"\{img:([\w.-]+)\|([^|}]*)(?:\|([^|}]*))?(?:\|([^}]*))?\}", lambda m: picture(m[1], m[2], m[3] or "", m[4] or "", "home", lazy=not m[1].startswith("home-")), home)
    for to in re.findall(r'href="/docs/([\w-]+)/', home):
        if to not in by_name:
            problems.append(f"home: no page {to}")
    (SITE / "index.html").write_text(shell("Cobalt SQL Works: a fast desktop client for SQL Server, Azure SQL, and Fabric", "A free, open-source desktop SQL client for SQL Server, Azure SQL, and Microsoft Fabric, with PostgreSQL, SQLite, DuckDB, and Kusto. Windows and Linux.", home, "/", "home"), encoding="utf-8", newline="\n")
    urls = ["/", "/docs/"] + [p.url for p in flat]
    (SITE / "sitemap.xml").write_text('<?xml version="1.0" encoding="UTF-8"?>\n<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">' + "".join(f"<url><loc>https://cobaltsql.org{u}</loc></url>" for u in urls) + "</urlset>\n", encoding="utf-8")
    used = set(re.findall(r'/img/([\w.-]+)', "".join(p.html for p in flat) + home + (SITE / "index.html").read_text(encoding="utf-8")))
    for f in sorted((SITE / "img").glob("*")):
        if f.name not in used:
            print("unused picture:", f.name)
    if problems:
        sys.exit("\n".join(problems))
    print(len(flat), "pages")


if __name__ == "__main__":
    main()
    if "--serve" in sys.argv:
        http.server.ThreadingHTTPServer(("127.0.0.1", 8016), functools.partial(http.server.SimpleHTTPRequestHandler, directory=SITE)).serve_forever()
