#!/usr/bin/env python3
"""Generate the procedural V8 engine hum WAV asset for the wasteland-buggy example.

Repository guard rules forbid tracking binary .wav files in git, so run this
script locally to synthesize the looping engine audio clip:

    python examples/codemods/wasteland-buggy/make_audio.py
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


def synth_engine_hum(duration_s: float = 1.0) -> list[float]:
    count = int(SAMPLE_RATE * duration_s)
    base_hz = 55.0
    out: list[float] = []
    for i in range(count):
        t = i / SAMPLE_RATE
        # Seamless loop of warm low-frequency V8 firing harmonics.
        s = (
            0.45 * math.sin(2.0 * math.pi * base_hz * t)
            + 0.28 * math.sin(2.0 * math.pi * (base_hz * 2.0) * t)
            + 0.16 * math.sin(2.0 * math.pi * (base_hz * 3.0) * t)
            + 0.08 * math.sin(2.0 * math.pi * (base_hz * 4.0) * t)
        )
        pulse = 0.85 + 0.15 * math.sin(2.0 * math.pi * 12.0 * t)
        out.append(s * pulse * 0.75)
    return out


def main() -> None:
    audio_dir = pathlib.Path(__file__).resolve().parent / "assets" / "audio"
    write_mono_wav(audio_dir / "engine_hum.wav", synth_engine_hum())
    print(f"Generated procedural WAV in {audio_dir}")


if __name__ == "__main__":
    main()
