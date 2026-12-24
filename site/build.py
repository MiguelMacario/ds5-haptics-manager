#!/usr/bin/env python3
"""Builds the site into a folder.

    python3 site/build.py target/site

`inicio.html` and `guia.md` are written for the site; `codigo.html` comes from
`docs/DOCUMENTACAO.md`. Only the standard library: the Markdown understood here
is what those files use (headings, paragraphs, lists, tables, code, links).
"""
import html
import json
import re
import shutil
import sys
from pathlib import Path

SITE = Path(__file__).resolve().parent
ROOT = SITE.parent
REPO = "https://github.com/MiguelMacario/ds5-haptics-manager"
URL = "https://miguelmacario.github.io/ds5-haptics-manager/"


def slug(text):
    """The anchor GitHub gives a heading, so that links work in both places."""
    return re.sub(r"[^\w\- ]", "", re.sub(r"[`*]", "", text).lower()).strip().replace(" ", "-")


def command(code):
    code = html.escape(code.strip("\n"), quote=False)
    return f'<div class="comando"><pre tabindex="0"><code>{code}</code></pre><button class="botao" type="button">Copiar</button></div>'


def icon(name):
    """One of the app's own icons (Lucide), in the colour of the text."""
    svg = (ROOT / f"assets/icons/ui/{name}.svg").read_text().strip()
    return svg.replace('stroke="#000"', 'stroke="currentColor"').replace("<svg ", '<svg class="icone" aria-hidden="true" ', 1)


def forces(mode, p):
    """How hard a preset resists at each of the ten places of the trigger's
    way, 0 to 8, and how many times a second it beats."""
    if mode == "feedback":
        return [p[1] if i >= p[0] else 0 for i in range(10)], 0
    if mode == "weapon":
        return [p[2] if p[0] <= i <= p[1] else 0 for i in range(10)], 0
    if mode == "bow":
        return [round(p[2] * (i - p[0] + 1) / (p[1] - p[0] + 1), 1) if p[0] <= i <= p[1] else 0 for i in range(10)], 0
    if mode == "machine":
        return [max(p[2], p[3]) if p[0] <= i <= p[1] else 0 for i in range(10)], p[4]
    if mode == "vibration":
        return [p[1] if i >= p[0] else 0 for i in range(10)], p[2]
    if mode == "galloping":  # has no strength of its own: drawn half way
        return [4 if p[0] <= i <= p[1] else 0 for i in range(10)], p[4]
    return [0] * 10, 0


def presets():
    """The choices of the demonstration, from the presets of the app."""
    source = (ROOT / "crates/ds5/src/presets.rs").read_text()
    found = re.findall(r'Preset \{ id: "([^"]+)", label: "([^"]+)", mode: "([^"]+)", params: &\[([^\]]*)\],\s*description: "([^"]+)"', source)
    assert len(found) == source.count("Preset { id:"), "um preset não foi entendido"
    out = []
    for name, label, mode, params, about in found:
        force, beats = forces(mode, [int(n) for n in params.split(",") if n.strip()])
        data = html.escape(json.dumps({"forca": force, "batidas": beats, "sobre": about}, ensure_ascii=False))
        checked = " checked" if name == "weapon" else ""
        out.append(f'<label><input type="radio" name="preset" value="{name}" data-preset="{data}"{checked}><span>{html.escape(label)}</span></label>')
    return "\n".join(out)


def inline(text, base=""):
    kept = []

    def keep(markup):
        kept.append(markup)
        return f"\0{len(kept) - 1}\0"

    def link(m):
        to = m[2]
        if base and not re.match(r"[a-z]+:|#", to):
            path, _, anchor = to.partition("#")
            to = f"{REPO}/blob/main/{(ROOT / base / path).resolve().relative_to(ROOT)}" + (f"#{anchor}" if anchor else "")
        return keep(f'<a href="{html.escape(to)}">') + m[1] + keep("</a>")

    text = re.sub(r"`([^`]+)`", lambda m: keep(f"<code>{html.escape(m[1], quote=False)}</code>"), text)
    text = html.escape(text, quote=False)
    text = re.sub(r"\[([^\]]+)\]\(([^)]+)\)", link, text)
    text = re.sub(r"\*\*(.+?)\*\*", r"<strong>\1</strong>", text)
    text = re.sub(r"(?<![\w*])\*(?!\s)(.+?)(?<!\s)\*(?![\w*])", r"<em>\1</em>", text)
    while "\0" in text:
        text = re.sub(r"\0(\d+)\0", lambda m: kept[int(m[1])], text)
    return text


ITEM = re.compile(r"( *)([-*]|\d+\.) +(.*)")


def cells(line):
    return [c.strip().replace("\\|", "|") for c in re.split(r"(?<!\\)\|", line.strip().strip("|"))]


def markdown(source, base=""):
    """The HTML, and the second-level headings as (anchor, title)."""
    lines, out, heads, i = source.split("\n"), [], [], 0
    while i < len(lines):
        line = lines[i]
        if not line.strip():
            i += 1
        elif line.lstrip().startswith("```"):
            pad, lang, body = len(line) - len(line.lstrip()), line.strip()[3:], []
            i += 1
            while not lines[i].lstrip().startswith("```"):
                body.append(lines[i][pad:])
                i += 1
            i += 1
            out.append(command("\n".join(body)) if lang == "bash" else f'<pre tabindex="0"><code>{html.escape(chr(10).join(body), quote=False)}</code></pre>')
        elif m := re.match(r"(#{1,6}) +(.*)", line):
            level, title = len(m[1]), m[2]
            if level == 2:
                heads.append((slug(title), re.sub(r"[`*]", "", title)))
            anchor = f'<a class="ancora" href="#{slug(title)}" aria-label="Link para este trecho">#</a>' if level > 1 else ""
            out.append(f'<h{level} id="{slug(title)}">{inline(title, base)}{anchor}</h{level}>')
            i += 1
        elif m := re.fullmatch(r"!\[([^\]]*)\]\((img/[^)]+)\)", line):
            out.append(f'<figure><a class="ampliar" href="{m[2]}"><img src="{m[2]}" width="1222" height="856" loading="lazy" alt="{html.escape(m[1])}"></a></figure>')
            i += 1
        elif line.startswith("> "):
            body = []
            while i < len(lines) and lines[i].startswith(">"):
                body.append(lines[i][1:].strip())
                i += 1
            out.append(f'<aside>{icon("info")}<p>{inline(" ".join(body), base)}</p></aside>')
        elif line.startswith("|"):
            rows = []
            while i < len(lines) and lines[i].startswith("|"):
                rows.append(cells(lines[i]))
                i += 1
            head = "".join(f'<th scope="col">{inline(c, base)}</th>' for c in rows[0])
            body = "".join("<tr>" + "".join(f"<td>{inline(c, base)}</td>" for c in r) + "</tr>" for r in rows[2:])
            out.append(f'<div class="rola"><table><thead><tr>{head}</tr></thead><tbody>{body}</tbody></table></div>')
        elif m := ITEM.match(line):
            tag, items = ("ol" if m[2][0].isdigit() else "ul"), []
            while i < len(lines) and (m := ITEM.match(lines[i])) and not m[1]:
                width, body = len(m[2]) + 1, [m[3]]
                i += 1
                # Its own lines are indented; a blank one only counts between them.
                while i < len(lines) and (lines[i].startswith("  ") or (not lines[i].strip() and i + 1 < len(lines) and lines[i + 1].startswith("  "))):
                    body.append(re.sub(rf"^ {{1,{width}}}", "", lines[i]))
                    i += 1
                inner = markdown("\n".join(body), base)[0]
                items.append("<li>" + re.sub(r"^<p>(.*?)</p>", r"\1", inner, count=1, flags=re.S) + "</li>")
            out.append(f"<{tag}>{''.join(items)}</{tag}>")
        else:
            body = []
            while i < len(lines) and lines[i].strip() and not re.match(r"#{1,6} |\||```|> |!\[", lines[i]) and not (body and ITEM.match(lines[i])):
                body.append(lines[i].strip())
                i += 1
            out.append(f"<p>{inline(' '.join(body), base)}</p>")
    return "\n".join(out), heads


def index_of(name, page_title, body):
    """What the search looks through: a piece for each heading."""
    pieces, above = [], ""
    for level, anchor, title, text in re.findall(r'<h([1-4]) id="([^"]*)">(.*?)</h\1>(.*?)(?=<h[1-4] id=|\Z)', body, flags=re.S):
        plain = lambda s: re.sub(r"\s+", " ", html.unescape(re.sub(r"<[^>]+>", " ", re.sub(r"</?(?:strong|em|code|a)\b[^>]*>", "", re.sub(r'<a class="ancora".*?</a>|<button.*?</button>|<svg.*?</svg>', "", s, flags=re.S))))).strip()
        title = plain(title)
        above = title if level == "2" else above
        where = page_title if level in "12" else f"{page_title} › {above}"
        pieces.append({"u": f"{name}#{anchor}", "t": title, "o": where, "x": plain(text)})
    return pieces


def article(source, base=""):
    body, heads = markdown(source, base)
    index = "".join(f'<li><a href="#{a}">{html.escape(t)}</a></li>' for a, t in heads)
    return f'<div class="leitura"><nav class="indice" aria-label="Nesta página"><details open><summary>Nesta página<span></span></summary><ul>{index}</ul></details></nav><article class="artigo">{body}</article></div>'


def page(out, name, title, summary, content, here=""):
    text = (SITE / "modelo.html").read_text()
    parts = {"titulo": title, "resumo": summary, "endereco": URL, "conteudo": content,
             "guia": ' aria-current="page"' if here == "guia" else "", "codigo": ' aria-current="page"' if here == "codigo" else ""}
    for key, value in parts.items():
        text = text.replace("{{" + key + "}}", value)
    text = re.sub(r"\{\{icone:([\w-]+)\}\}", lambda m: icon(m[1]), text.replace("{{repositorio}}", REPO))
    left = re.findall(r"\{\{\w+", text)
    assert not left, f"{name}: {left}"
    (out / name).write_text(text)


def check(out):
    """Every link and picture of the site itself leads somewhere."""
    pages = {p.name: p.read_text() for p in out.glob("*.html")}
    ids = {name: set(re.findall(r'\bid="([^"]+)"', text)) for name, text in pages.items()}
    for name, text in pages.items():
        for to in re.findall(r'(?:href|src)="([^"]+)"', text):
            if re.match(r"[a-z]+:", to):
                continue
            path, _, anchor = html.unescape(to).partition("#")
            path = {"": name, "./": "index.html"}.get(path, path)
            assert (out / path).is_file(), f"{name}: {to} não existe"
            assert not anchor or anchor in ids[path], f"{name}: {to} não tem esse trecho"


def main():
    out = Path(sys.argv[1])
    for folder in ("img", "sons"):
        (out / folder).mkdir(parents=True, exist_ok=True)
    for name in ("estilo.css", "site.js"):
        shutil.copy(SITE / name, out)
    for picture in (ROOT / "docs/imagens").glob("*.png"):
        shutil.copy(picture, out / "img")
    shutil.copy(ROOT / "docs/logo/kit/icone/icone.svg", out / "img/icone.svg")
    for sound in (ROOT / "assets/sounds").glob("*.ogg"):
        shutil.copy(sound, out / "sons")

    start = (SITE / "inicio.html").read_text().replace("{{repositorio}}", REPO).replace("{{controle}}", (SITE / "controle.svg").read_text())
    start = start.replace("{{presets}}", presets())
    start = start.replace("{{sim}}", f'<span class="sim">{icon("check")}Sim</span>').replace("{{nao}}", f'<span class="nao">{icon("x")}Não</span>')
    start = re.sub(r"\{\{cmd:(.*?)\}\}", lambda m: command(m[1]), start)
    page(out, "index.html", "DS5 Haptics Manager: o DualSense completo no Linux",
         "App livre para Linux que ajusta os gatilhos, as luzes e a vibração do DualSense, com um perfil para cada jogo.", start)
    guide = article((SITE / "guia.md").read_text().replace("{{repositorio}}", REPO))
    page(out, "guia.html", "Guia de uso · DS5 Haptics Manager", "Do primeiro uso aos ajustes finos: gatilhos, perfis, vibração pelo som e problemas comuns.",
         guide, "guia")
    # The page has an index of its own, beside the text.
    code = re.sub(r"## Índice\n.*?\n---\n", "", (ROOT / "docs/DOCUMENTACAO.md").read_text(), flags=re.S)
    code = article(code, "docs")
    page(out, "codigo.html", "Documentação do código · DS5 Haptics Manager", "Arquitetura, módulos, protocolos e arquivos do DS5 Haptics Manager.",
         code, "codigo")
    (out / "busca.json").write_text(json.dumps(index_of("guia.html", "Guia", guide) + index_of("codigo.html", "Código", code), ensure_ascii=False))
    check(out)
    print(f"{out}: {sum(1 for p in out.rglob('*') if p.is_file())} arquivos")


if __name__ == "__main__":
    main()
