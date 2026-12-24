#!/usr/bin/env python3
"""Builds assets/pcgamingwiki/games.json, the data of the Jogos page.

    python3 -I tools/pcgw/build.py EXPORT.json [LIST.html ...]

EXPORT.json is the wiki's own export; `--query` prints its address. The wiki
answers browsers only: open the address in one, copy the text on the screen
to a file. The lists of touchpad and of microphone control are not in the
export: save those pages as HTML.

The content is from PCGamingWiki, CC BY-NC-SA 3.0, and so is the result; see
assets/pcgamingwiki/LICENSE.md.
"""

import datetime
import html
import json
import pathlib
import re
import sys
import urllib.parse

OUT = pathlib.Path(__file__).resolve().parents[2] / "assets/pcgamingwiki/games.json"
WIKI = "https://www.pcgamingwiki.com/wiki/"

# Column of the export -> field of the wiki's database.
FIELDS = {
    "Page": "Game._pageName",
    "AppID": "Game.Steam_AppID",
    "Systems": "Game.Available_on",
    "Models": "Input.PlayStation_controller_models",
    "Connection": "Input.Playstation_connection_modes",
    "Controller": "Input.Playstation_controller_support",
    "Triggers": "Input.DualSense_adaptive_trigger_support",
    "TriggerModes": "Input.DualSense_adaptive_trigger_support_modes",
    "Haptics": "Input.DualSense_haptic_feedback_support",
    "LightBar": "Input.Playstation_light_bar_support",
    "Motion": "Input.Playstation_motion_sensors",
    "Prompts": "Input.Playstation_prompts",
}
# Column -> name of the feature in the app (`Feature` in games.rs).
FEATURES = {
    "Triggers": "triggers",
    "Haptics": "haptics",
    "LightBar": "light_bar",
    "Motion": "motion",
    "Prompts": "prompts",
    "Controller": "controller",
}
VALUES = {"true": "native", "limited": "limited", "always on": "always_on", "hackable": "manual", "false": "no"}
LIMIT = 5000
# The saved lists are written by hand and use other names for some games.
SAME_GAME = {
    "Death Stranding: Director's Cut": "Death Stranding Director's Cut",
    "Diablo 2: Resurrected": "Diablo II: Resurrected",
    "Final Fantasy XIV": "Final Fantasy XIV: A Realm Reborn",
    "Hunt Showdown": "Hunt: Showdown 1896",
    "Monster Hunter World": "Monster Hunter: World",
    "Star Wars: Squadron": "Star Wars: Squadrons",
    "The Witcher 3": "The Witcher 3: Wild Hunt",
}


def query() -> str:
    some = '("true","limited","hackable","always on")'
    return "https://www.pcgamingwiki.com/w/index.php?" + urllib.parse.urlencode({
        "title": "Special:CargoExport",
        "tables": "Game,Input",
        "join on": "Game._pageID=Input._pageID",
        "fields": ",".join(f"{field}={column}" for column, field in FIELDS.items()),
        "where": " OR ".join(f"{FIELDS[column]} IN {some}" for column in FEATURES),
        "limit": LIMIT,
        "format": "json",
    })


def texts(values) -> list[str]:
    """The non-empty ones, once each: the export writes [""] for none."""
    return list(dict.fromkeys(v for v in values or [] if isinstance(v, str) and v))


def from_export(path: pathlib.Path) -> dict[str, dict]:
    text = path.read_text(encoding="utf-8")
    if "<title>Just a moment" in text:
        sys.exit(f"{path}: é a verificação do site, não os dados; copie o texto da tela.")
    rows = json.loads(text)
    if missing := FIELDS.keys() - rows[0].keys():
        sys.exit(f"{path}: faltam as colunas {', '.join(sorted(missing))}; use o endereço de --query.")
    if len(rows) >= LIMIT:
        sys.exit(f"{path}: {len(rows)} jogos é o limite da consulta, e o resto ficou de fora.")
    games = {}
    for row in rows:
        support = {FEATURES[c]: VALUES.get(str(row[c]).lower()) for c in FEATURES}
        support = {feature: value for feature, value in support.items() if value}
        if support:
            games[html.unescape(row["Page"])] = {
                "support": support,
                "appids": [a for a in row["AppID"] if isinstance(a, int)],
                "systems": texts("macOS" if s == "OS X" else s for s in row["Systems"] or []),
                "models": texts(row["Models"]),
                "connection": texts(row["Connection"]),
                "trigger_modes": texts(row["TriggerModes"]),
            }
    return games


def from_list(path: pathlib.Path) -> tuple[str, dict[str, dict]]:
    """The feature of a saved list, and `{game: {url, support}}`."""
    text = path.read_text(encoding="utf-8")
    title = re.search(r"<title>(.*?)</title>", text, re.S)
    title = title.group(1) if title else ""
    if "support touchpad" in title:
        feature = "touchpad"
        # The part after it is about the Steam Controller.
        text = text[text.index('id="DualShock_4"'):text.index('id="Steam_Controller"')]
    elif "microphone control" in title:
        feature = "microphone"
    else:
        sys.exit(f"{path}: só as listas de touchpad e de microfone são lidas.")
    marks = {"Native support": "native", "Limited native support": "limited", "Always on": "always_on",
             "Hackable": "manual", "Requires manual fix": "manual", "No native support": "no"}
    games = {}
    for row in re.findall(r"<tr.*?</tr>", text, re.S)[1:]:
        cells = re.findall(r"<t[dh][ >].*?</t[dh]>", row, re.S)
        name = html.unescape(re.sub(r"<[^>]+>", "", cells[0])).strip() if cells else ""
        link = re.search(r'href="(?:https://www\.pcgamingwiki\.com)?/wiki/([^"]+)"', cells[0]) if cells else None
        state = "native"
        if feature == "touchpad":
            mark = re.search(r'title="([^"]*)"', cells[1]) if len(cells) > 1 else None
            state = marks.get(mark.group(1)) if mark else None
        if name and state and name != "Game":
            games.setdefault(name, {"url": WIKI + html.unescape(link.group(1)) if link else "", "support": {feature: state}})
    if not games:
        sys.exit(f"{path}: nenhum jogo encontrado; a página mudou de formato?")
    return feature, games


def page_url(name: str) -> str:
    """As `page_url` in games.rs."""
    for a, b in (("%", "%25"), ("?", "%3F"), ("#", "%23"), ('"', "%22"), (" ", "_")):
        name = name.replace(a, b)
    return WIKI + name


def main() -> None:
    if sys.argv[1:] == ["--query"]:
        return print(query())
    if len(sys.argv) < 2 or sys.argv[1].startswith("-"):
        sys.exit(__doc__)
    export = pathlib.Path(sys.argv[1])
    games = from_export(export)
    for path in map(pathlib.Path, sys.argv[2:]):
        for name, game in from_list(path)[1].items():
            if SAME_GAME.get(name) in games:
                name = SAME_GAME[name]
            known = games.setdefault(name, {"support": {}, "url": game["url"]})
            known["support"].update(game["support"])
    lines = []
    for name in sorted(games, key=str.lower):
        game = {"name": name, **{key: value for key, value in games[name].items() if value or key == "url"}}
        # Only when the name does not give it; empty when there is no page.
        if "url" in game and urllib.parse.unquote(game["url"]) == urllib.parse.unquote(page_url(name)):
            del game["url"]
        lines.append(json.dumps(game, ensure_ascii=False, separators=(",", ":")))
    date = datetime.date.fromtimestamp(export.stat().st_mtime).isoformat()
    # A game in each line: git shows what changed.
    OUT.write_text(
        f'{{"source":"https://www.pcgamingwiki.com","license":"CC BY-NC-SA 3.0","date":"{date}","games":[\n' + ",\n".join(lines) + "\n]}\n",
        encoding="utf-8",
    )
    counts = {}
    for game in games.values():
        for feature, value in game["support"].items():
            counts[feature] = counts.get(feature, 0) + (value != "no")
    print(f"{OUT}: {len(games)} jogos, {OUT.stat().st_size // 1024} KB, {date}")
    print(", ".join(f"{feature} {count}" for feature, count in counts.items()))


main()
