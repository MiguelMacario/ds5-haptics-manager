#!/usr/bin/env python3
"""The controller picture of the Início page, at the size it is used.

    python3 tools/controller_image.py

Shown at 230 px, the 1467 px original came out with broken outlines: the
renderer reads only a few pixels of an image it shrinks. Here it is softened
just enough for that and saved at twice the shown size. Needs Pillow, numpy.
"""
from pathlib import Path

import numpy as np
from PIL import Image

PACK = Path(__file__).resolve().parent.parent / "assets/gamepad-pack"
SIZE, SOFTEN = (460, 256), 2.9

pixels = np.asarray(Image.open(PACK / "dualsense-midnight.png").convert("RGBA"), dtype=np.float32)
alpha = pixels[..., 3:] / 255


def shrink(channel):
    """Pillow only blurs 8 bits, which tints the faint pixels of the edge:
    two passes of 1-D convolution in floating point instead."""
    reach = int(SOFTEN * 3)
    kernel = np.exp(-0.5 * (np.arange(-reach, reach + 1) / SOFTEN) ** 2)
    kernel /= kernel.sum()
    for axis in (0, 1):
        channel = np.apply_along_axis(lambda row: np.convolve(np.pad(row, reach), kernel, "valid"), axis, channel)
    return np.asarray(Image.fromarray(channel.astype(np.float32)).resize(SIZE, Image.BICUBIC))


# Colours weighted by opacity, so the transparent part does not bleed in.
small_alpha = np.clip(shrink(alpha[..., 0]), 0, 1)
colours = [shrink(pixels[..., i] * alpha[..., 0]) / np.maximum(small_alpha, 1e-3) for i in range(3)]
result = np.stack([*colours, small_alpha * 255], axis=-1)
Image.fromarray(np.clip(result, 0, 255).round().astype(np.uint8), "RGBA").save(PACK / "dualsense-midnight-460.png", optimize=True)
