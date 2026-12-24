#!/usr/bin/env python3
"""Reference vectors for the audio analysis, made by the Python app.

    python3 tools/dsp_vectors.py <ds5-haptics-manager-v2 folder>

Writes crates/ds5-service/tests/data/dsp_vectors.json. The scenes are
generated again by tests/dsp_vectors.rs with the same formulas, so only the
results are stored.
"""
import array
import json
import math
import sys
from pathlib import Path

sys.dont_write_bytecode = True
sys.path.insert(0, sys.argv[1])

from core.dsp.bands import BandBank  # noqa: E402
from core.dsp.envelope import AutoGain, Envelope  # noqa: E402
from core.dsp.transient import Transient  # noqa: E402

RATE, BLOCK, EVERY = 48000, 512, 40


def shots(first, step, count):
    def scene(t, noise):
        dt = t - first
        n = min(max(int(dt / step), 0), count - 1)
        dt -= n * step
        return 0.01 * noise + (0.6 * noise * math.exp(-dt / 0.03) if dt >= 0 else 0.0)
    return scene


def explosion(t, noise):
    dt = t - 3.0
    boom = 0.8 * (0.7 * math.sin(2 * math.pi * 45 * dt) + 0.3 * noise) * math.exp(-dt / 0.5) if dt >= 0 else 0.0
    return 0.01 * noise + boom


SCENES = {
    "tone": (6, lambda t, n: 0.3 * math.sin(2 * math.pi * 60 * t)),
    "noise": (6, lambda t, n: 0.2 * n),
    "shots": (6, shots(2.0, 0.5, 6)),
    "quiet_shots": (6, lambda t, n, f=shots(2.0, 0.5, 6): f(t, n) / 40),
    "burst": (5, shots(2.0, 0.15, 10)),
    "explosion": (7, explosion),
    "after_silence": (6, lambda t, n: shots(3.0, 0.5, 4)(t, n) if t >= 1.0 else 0.0),
}


def run(seconds, scene):
    envelope, gain = Envelope(rate=RATE), AutoGain()
    transient, bands = Transient(rate=RATE), BandBank(rate=RATE)
    seed, events, samples = 1, [], []
    for b in range(seconds * RATE // BLOCK):
        block = array.array("f")
        for i in range(BLOCK):
            seed = (seed * 1103515245 + 12345) & 0x7FFFFFFF
            block.append(scene((b * BLOCK + i) / RATE, seed / 2**30 - 1.0))
        level = gain.feed(envelope.feed(block))
        strength = transient.feed(envelope.rms_wide, level)
        bands.feed(block)
        if strength > 0 or transient.events > len(events):
            events.append([b, strength])
        if b % EVERY == 0:
            g, t, s = gain.snapshot(), transient.snapshot(), bands.snapshot()
            samples.append([b, level, g["absolute"], envelope.rms, envelope.rms_wide, g["floor"], g["ceiling"],
                            g["confidence"], t["baseline"], t["duration"], s["tilt"], s["low"], s["mid"], s["high"]])
    return {"seconds": seconds, "events": events, "samples": samples}


out = Path(__file__).resolve().parent.parent / "crates/ds5-service/tests/data/dsp_vectors.json"
out.parent.mkdir(parents=True, exist_ok=True)
result = {name: run(*spec) for name, spec in SCENES.items()}
out.write_text(json.dumps(result))
for name, r in result.items():
    print(f"{name}: {len(r['events'])} events")
