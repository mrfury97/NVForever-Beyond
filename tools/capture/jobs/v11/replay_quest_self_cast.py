"""Replay the quest self-cast timing fixture in NVForever."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess


GLOBALS = (
    "Phase", "Marker", "GameInline", "GameSaw", "GameCount", "GameBlock",
    "GameNext", "MenuInline", "MenuSaw", "MenuCount",
)
SAMPLE_LABELS = ("before", "message_open", "message_held", "dismissed")


def script_steps():
    steps = ["7:start:NVFTimingQuest", "7:call:-:SetQuestDelay:NVFTimingQuest:0.1"]
    for name in ("GameBlock", "GameSaw", "GameNext", "MenuSaw", "Marker"):
        steps.append(f"8:call:-:SetGlobalVariable:NVFTiming{name}:-1")
    for when in (6, 9, 11, 18):
        steps.append(f"{when}:call:-:GetActiveMenuMode")
        steps.extend(f"{when}:call:-:GetGlobalVariable:NVFTiming{name}" for name in GLOBALS)
    return ",".join(steps)


def read_samples(log):
    samples = []
    value = None
    for line in log:
        result = re.search(r"test aid calls (?:GetActiveMenuMode|GetGlobalVariable) = Num\(([^)]+)\)", line)
        if result:
            value = int(float(result[1]))
        if 'Call("-", "GetActiveMenuMode", [])' in line:
            samples.append({"active_menu": value})
        field = re.search(r'Call\("-", "GetGlobalVariable", \["NVFTiming(\w+)"\]\)', line)
        if field:
            samples[-1][field[1]] = value
    if ([sample["active_menu"] for sample in samples] != [0, 1001, 1001, 0] or
            any(set(sample) != {"active_menu", *GLOBALS} for sample in samples)):
        raise ValueError("Incomplete observer readings or unexpected message-box state")
    return dict(zip(SAMPLE_LABELS, samples, strict=True))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--exe", type=Path, required=True, help="NVForever executable")
    parser.add_argument("--data", type=Path, required=True, help="Isolated Data with NVFQuestTiming.esp")
    parser.add_argument("--save", type=Path, required=True, help="Private vanilla save used for the original run")
    parser.add_argument("--output", type=Path, required=True, help="New directory for logs, samples and screenshots")
    args = parser.parse_args()
    exe, data, save, out = (p.resolve() for p in (args.exe, args.data, args.save, args.output))
    fixture = data / "NVFQuestTiming.esp"
    for path in (exe, save, fixture, data / "FalloutNV.esm"):
        if not path.is_file():
            parser.error(f"Missing input: {path}")
    out.mkdir(parents=True)

    env = {key: value for key, value in os.environ.items() if not key.startswith("NVF_PLAY_")}
    env.update(
        NVFOREVER_HOME=str(out / "home"),
        NVF_PLAY_TEST_START_FOS=str(save),
        NVF_PLAY_TEST_CONSOLE="6:close",
        NVF_PLAY_TEST_SCRIPT=script_steps(),
        NVF_PLAY_TEST_SCRIPT_MENUS="5",
        NVF_PLAY_TEST_SHOTS=f"10:{out / 'message-held.png'},19:{out / 'message-dismissed.png'}",
    )
    cmd = [
        str(exe), "--data", str(data), "--play", "--graphics", "vanilla",
        "--size", "1280x720", "--no-voice", "--no-lodgen", "--console",
        "--hour", "12", "--pitch", "0", "--run-seconds", "29",
        "--plugins", "FalloutNV.esm", "NVFQuestTiming.esp",
    ]
    log = out / "launch.log"
    with log.open("w", encoding="utf-8") as stream:
        subprocess.run(cmd, env=env, stdout=stream, stderr=subprocess.STDOUT, timeout=300, check=True)
    with log.open(encoding="utf-8", errors="replace") as stream:
        report = {"samples": read_samples(stream)}
    for name, path in (("executable_sha256", exe), ("fixture_sha256", fixture)):
        with path.open("rb") as stream:
            report[name] = hashlib.file_digest(stream, "sha256").hexdigest()
    (out / "values.json").write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()
