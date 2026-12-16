#!/usr/bin/env python3
"""Generate the procedural WAV asset for the grapple-swing Code Mod example.

Repository guard rules forbid tracking binary .wav files in git, so run this
script locally to synthesize the mechanical grapple-launcher audio cue:

    python examples/codemods/grapple-swing/make_audio.py
"""

from __future__ import annotations

import math
import pathlib
import random
import struct
import wave


SAMPLE_RATE = 22050


def write_mono_wav(path: pathlib.Path, samples: list[float]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    with wave.open(str(path), "wb") as wf:
        wf.setnchannels(1)
        wf.setsampwidth(2)
        wf.setframerate(SAMPLE_RATE)
        frames = bytearray()
        for s in samples:
            clamped = max(-1.0, min(1.0, s))
            frames.extend(struct.pack("<h", int(clamped * 32767.0)))
        wf.writeframes(bytes(frames))


def synth_grapple_fire(duration_s: float = 0.22) -> list[float]:
    rng = random.Random(0x68A9_F15E)
    count = int(SAMPLE_RATE * duration_s)
    out: list[float] = []
    for i in range(count):
        t = i / SAMPLE_RATE
        env = math.exp(-t * 14.0)
        freq = 1200.0 * math.exp(-t * 9.0) + 180.0
        clack = math.sin(2.0 * math.pi * freq * t) * 0.55
        cable = rng.uniform(-1.0, 1.0) * math.exp(-t * 22.0) * 0.45
        out.append((clack + cable) * env)
    return out


def main() -> None:
    audio_dir = pathlib.Path(__file__).resolve().parent / "assets" / "audio"
    write_mono_wav(audio_dir / "grapple_fire.wav", synth_grapple_fire())
    print(f"Generated procedural WAV in {audio_dir}")


if __name__ == "__main__":
    main()
