#!/usr/bin/env python3
"""Refreshes what GE-Proton does by itself for each game in
assets/linux/games.json.

    python3 -I tools/linux/build.py PROTON 11-19

PROTON is the file `proton` of that version of GE-Proton:
https://github.com/GloriousEggroll/proton-ge-custom/blob/GE-Proton11-19/proton
It is only read, never run. `since` and `report` are written by hand and stay
as they are; see "Jogos no Linux" in docs/DOCUMENTACAO.md.
"""

import ast
import datetime
import json
import pathlib
import re
import sys

OUT = pathlib.Path(__file__).resolve().parents[2] / "assets/linux/games.json"

# Variable that GE-Proton sets for some games -> what it means here.
KINDS = {
    "PROTON_SONY_DUALSENSE_AS_DUALSHOCK4": "dualshock4",
    "PROTON_SONY_DUALSENSE_EDGE_AS_DUALSENSE": "edge",
    "PROTON_SONY_AUTO_XINPUT": "one_pad",
    "PROTON_SONY_WINDOWS_DEVICE_NAMES": "haptics",
    "PROTON_ENABLE_MHWILDS_USB_AUDIO": "haptics",
    "PROTON_DEATH_STRANDING_CONTROLLER_EFFECTS": "haptics",
}


def rules(source):
    """{appid: {kind}} from every `if appid == "1"` and `if appid in [...]`."""
    found = {}
    for node in ast.walk(ast.parse(source)):
        if not (isinstance(node, ast.If) and isinstance(node.test, ast.Compare)):
            continue
        if not (isinstance(node.test.left, ast.Name) and node.test.left.id == "appid"):
            continue
        appids = [c.value for c in ast.walk(node.test) if isinstance(c, ast.Constant) and re.fullmatch(r"\d+", str(c.value))]
        names = {c.value for line in node.body for c in ast.walk(line) if isinstance(c, ast.Constant)}
        for kind in {KINDS[n] for n in names if n in KINDS}:
            for appid in appids:
                found.setdefault(appid, set()).add(kind)
    return found


def write(data):
    head = {k: v for k, v in data.items() if k != "games"}
    games = sorted(data["games"].items(), key=lambda g: int(g[0]))
    lines = ",\n".join(f"{json.dumps(a)}: {json.dumps(g, ensure_ascii=False)}" for a, g in games)
    OUT.write_text(json.dumps(head, ensure_ascii=False)[:-1] + ', "games": {\n' + lines + "\n}}\n", encoding="utf-8")


def main():
    if len(sys.argv) != 3 or not re.fullmatch(r"\d+-\d+", sys.argv[2]):
        sys.exit(__doc__)
    data = json.loads(OUT.read_text(encoding="utf-8"))
    found = rules(pathlib.Path(sys.argv[1]).read_text(encoding="utf-8"))
    if len(found) < 10:
        sys.exit("Quase nenhuma regra encontrada: o arquivo mudou de formato? Nada foi gravado.")
    for game in data["games"].values():
        game.pop("ge", None)
    for appid, kinds in found.items():
        data["games"].setdefault(appid, {})["ge"] = sorted(kinds)
    data["games"] = {a: g for a, g in data["games"].items() if g}
    data["ge_proton"] = sys.argv[2]
    data["date"] = datetime.date.today().isoformat()
    write(data)
    print(f"{len(found)} jogos com ajuste no GE-Proton, {sum('report' in g for g in data['games'].values())} com relato")


if __name__ == "__main__":
    main()
