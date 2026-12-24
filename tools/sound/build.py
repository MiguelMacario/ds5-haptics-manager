"""The sounds of the app and two alternatives to the connection one, written as layers for the
`sound-effects` skill (github.com/owoevan-dev/sfx-skill, MIT), which renders them.

    python3 tools/sound/build.py project.json
    python3 .../sound-effects/scripts/sfx.py render project.json --output r1
    tools/sound/encode.sh r1/master/pulso_01.wav assets/sounds/connected.ogg

They share one vocabulary: the tap of the pad's actuators (a low sine that
falls) under notes of D major that rise. Synthesis only: no recording.
"""
import json
import sys
def tap(t, hz=150, db=-4):      # the actuator: felt more than heard, with a trace of contact on top
    return [
        {"source": {"type": "osc", "wave": "sine"}, "start": t, "length": 0.11, "pitch": [[0, hz], [0.05, hz * .58]],
         "env": {"attack": 0.002, "decay": 0.108, "curve": "db"}, "drive": 0.25, "gain_db": db},
        {"source": {"type": "noise", "color": "pink"}, "start": t, "length": 0.012,
         "filter": {"type": "bandpass", "cutoff": 1500, "q": 0.8}, "env": {"attack": 0.001, "decay": 0.011, "curve": "db"}, "gain_db": -14}]
def soft(t, hz, length, db):    # a felt mallet: round, a little warmth an octave up, no metal
    return [
        {"source": {"type": "osc", "wave": "sine"}, "start": t, "length": length, "pitch": hz,
         "env": {"attack": 0.004, "decay": length - .004, "curve": "db"}, "gain_db": db},
        {"source": {"type": "osc", "wave": "triangle"}, "start": t, "length": length * .7, "pitch": hz * 1.002,
         "filter": {"type": "lowpass", "cutoff": [[0, hz * 6], [length * .4, hz * 2]]},
         "env": {"attack": 0.003, "decay": length * .7 - .003, "curve": "db"}, "gain_db": db - 5},
        {"source": {"type": "osc", "wave": "sine"}, "start": t, "length": length * .35, "pitch": hz * 2,
         "env": {"attack": 0.002, "decay": length * .35 - .002, "curve": "db"}, "gain_db": db - 15}]
def glass(t, hz, length, db):   # clear, with a short shimmer
    return [
        {"source": {"type": "fm", "ratio": 2.0, "index": [[0, 0.9, "db"], [length * .5, 0.1]]}, "start": t, "length": length, "pitch": hz,
         "env": {"attack": 0.002, "decay": length - .002, "curve": "db"}, "gain_db": db},
        {"source": {"type": "modal", "material": "glass", "modes": 3, "hardness": 0.35}, "start": t, "length": length * .5, "pitch": hz * 2,
         "env": {"attack": 0.001, "decay": length * .5 - .001, "curve": "db"}, "gain_db": db - 13}]
D4, FS4, A4, B4, D5, E5, FS5, A5, D6 = 293.66, 369.99, 440.0, 493.88, 587.33, 659.26, 739.99, 880.0, 1174.66
room = lambda mix, decay: {"size": 0.7, "decay": decay, "mix": mix}
S = lambda i, layers, chain, notes: {"id": i, "category": "ui", "layers": layers, "chain": chain, "variants": 1, "notes": notes}
sounds = [
    # In the app. Rising is good news, falling is an ending; the same note again asks for attention.
    S("desconectado", tap(0, 165, -11) + soft(0, A5, .24, -7) + tap(.13, 130, -9) + soft(.13, D5, .52, -6),
      {"eq": {"low_cut_hz": 60, "high_cut_hz": 7000}, "room": room(.10, .45)}, "o pulso ao contrario: duas notas que descem"),
    S("bateria_baixa", tap(0, 150, -10) + soft(0, B4, .20, -6) + tap(.17, 150, -10) + soft(.17, B4, .20, -6) + tap(.34, 120, -9) + soft(.34, FS4, .60, -5),
      {"eq": {"low_cut_hz": 60, "high_cut_hz": 7000}, "room": room(.08, .40)}, "duas notas iguais e uma que cai"),
    S("carregado", tap(0, 150, -10) + soft(0, D4, .80, -13) + soft(0, D5, .28, -7) + soft(.11, A5, .30, -7) + tap(.22, 170, -12) + soft(.22, D6, .72, -7),
      {"eq": {"low_cut_hz": 60, "high_cut_hz": 9000}, "room": room(.13, .55)}, "o pulso completo: sobe ate a oitava"),
    S("pulso", tap(0, 150, -9) + soft(0, D5, .30, -6) + tap(.13, 165, -10) + soft(.13, A5, .66, -6),
      {"eq": {"low_cut_hz": 60, "high_cut_hz": 9000}, "room": room(.10, .45)}, "dois toques de vibracao, duas notas"),
    # Alternatives to `pulso`, not in the app.
    S("vidro", tap(0, 170, -9) + glass(0, E5, .22, -5) + glass(.11, B4 * 2, .60, -6),
      {"eq": {"low_cut_hz": 90, "high_cut_hz": 11000}, "room": room(.12, .55)}, "duas notas claras"),
    S("chegada", tap(0, 140, -4) + soft(0, D4, .55, -8) + soft(.0, A4, .30, -6) + soft(.10, D5, .36, -6) + soft(.20, FS5, .70, -6),
      {"eq": {"low_cut_hz": 60, "high_cut_hz": 8000}, "room": room(.14, .60)}, "tres notas que abrem um acorde"),
]
json.dump({"schema": "sound-effects/1", "title": "DS5 Haptics Manager", "seed": 5, "variants": 1,
           "level": {"mode": "match", "ceiling_dbtp": -3, "limit_db": 2}, "sounds": sounds}, open(sys.argv[1], "w"), indent=1)
