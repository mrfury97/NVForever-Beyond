#!/usr/bin/env python3
"""Generate the procedural voice-cue WAV asset for the wasteland-companion Code Mod example.

Repository guard rules forbid tracking binary .wav files in git, so run this
script locally to synthesize the companion dialogue voice clip:

    python examples/codemods/wasteland-companion/make_audio.py
"""

from __future__ import annotations

import math
import pathlib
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


def synth_vera_hello(duration_s: float = 0.65) -> list[float]:
    count = int(SAMPLE_RATE * duration_s)
    out: list[float] = []
    for i in range(count):
        t = i / SAMPLE_RATE
        # Two-syllable warm vocal chime envelope for lip-sync amplitude modulation.
        syllable = 0.5 + 0.5 * math.sin(2.0 * math.pi * 3.1 * t)
        fade = min(1.0, t * 18.0) * min(1.0, (duration_s - t) * 14.0)
        f0 = 240.0 + 35.0 * math.sin(2.0 * math.pi * 2.4 * t)
        tone = (
            0.50 * math.sin(2.0 * math.pi * f0 * t)
            + 0.25 * math.sin(2.0 * math.pi * (f0 * 2.0) * t)
            + 0.12 * math.sin(2.0 * math.pi * (f0 * 3.0) * t)
        )
        out.append(tone * syllable * fade * 0.75)
    return out


def main() -> None:
    assets_dir = pathlib.Path(__file__).resolve().parent / "assets"
    write_mono_wav(assets_dir / "vera_hello.wav", synth_vera_hello())
    print(f"Generated procedural WAV in {assets_dir}")


if __name__ == "__main__":
    main()
