#!/usr/bin/env python3
"""Generate procedural WAV assets for the dynamic-weather Code Mod example.

Repository guard rules forbid tracking binary .wav files in git, so run this
script locally to synthesize the example's looping wind bed and thunder crack:

    python examples/codemods/dynamic-weather/make_audio.py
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


def synth_dust_wind(duration_s: float = 0.6) -> list[float]:
    rng = random.Random(0xD057_111D)
    count = int(SAMPLE_RATE * duration_s)
    out: list[float] = []
    lp = 0.0
    for i in range(count):
        t = i / SAMPLE_RATE
        white = rng.uniform(-1.0, 1.0)
        lp = lp * 0.92 + white * 0.08
        gust = 0.65 + 0.35 * math.sin(2.0 * math.pi * t / duration_s)
        hum = 0.12 * math.sin(2.0 * math.pi * 110.0 * t)
        out.append((lp * 1.8 + hum) * gust * 0.55)
    return out


def synth_rad_thunder(duration_s: float = 0.52) -> list[float]:
    rng = random.Random(0x5A17_700D)
    count = int(SAMPLE_RATE * duration_s)
    out: list[float] = []
    lp = 0.0
    for i in range(count):
        t = i / SAMPLE_RATE
        env = math.exp(-t * 5.2)
        crack = rng.uniform(-1.0, 1.0) * math.exp(-t * 28.0)
        lp = lp * 0.95 + rng.uniform(-1.0, 1.0) * 0.05
        rumble = 0.45 * math.sin(2.0 * math.pi * 52.0 * t) + lp * 2.4
        out.append((crack * 0.65 + rumble * 0.6) * env)
    return out


def main() -> None:
    audio_dir = pathlib.Path(__file__).resolve().parent / "assets" / "audio"
    write_mono_wav(audio_dir / "dust_wind.wav", synth_dust_wind())
    write_mono_wav(audio_dir / "rad_thunder.wav", synth_rad_thunder())
    print(f"Generated procedural WAVs in {audio_dir}")


if __name__ == "__main__":
    main()
