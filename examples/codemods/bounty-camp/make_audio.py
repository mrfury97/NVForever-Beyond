#!/usr/bin/env python3
"""Generate the procedural briefing WAV asset for the bounty-camp Code Mod example.

Repository guard rules forbid tracking binary .wav files in git, so run this
script locally to synthesize the holotape briefing audio clip:

    python examples/codemods/bounty-camp/make_audio.py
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


def synth_bounty_briefing(duration_s: float = 0.80) -> list[float]:
    count = int(SAMPLE_RATE * duration_s)
    out: list[float] = []
    for i in range(count):
        t = i / SAMPLE_RATE
        # Two-tone radio chime followed by a soft carrier pulse.
        fade = min(1.0, t * 20.0) * min(1.0, (duration_s - t) * 16.0)
        freq = 660.0 if t < 0.28 else 880.0
        beep = math.sin(2.0 * math.pi * freq * t) * math.exp(-((t % 0.28) * 6.0))
        carrier = 0.22 * math.sin(2.0 * math.pi * 210.0 * t) * (0.5 + 0.5 * math.sin(2.0 * math.pi * 4.0 * t))
        out.append((0.55 * beep + carrier) * fade)
    return out


def main() -> None:
    audio_dir = pathlib.Path(__file__).resolve().parent / "assets" / "audio"
    write_mono_wav(audio_dir / "bounty_briefing.wav", synth_bounty_briefing())
    print(f"Generated procedural WAV in {audio_dir}")


if __name__ == "__main__":
    main()
