"""scene: one named scenario of the profiling campaign (tools/profile/campaign.toml),
run as a stress test so `compare scene` can repeat it across two builds
(docs/design/stress-comparisons.md).

The scenario's own arguments and test aids are the campaign's (`campaign.launch_args`):
the scene is defined once, in `tools/profile/campaign.toml`, and a stress comparison
uses the same launch the audit's campaign does, minus the span profile. Stationary
scenes (`group = "stand"`, e.g. `goodsprings-noon`, `repconn-rocket-lab`), interiors,
crowds and the moving scenes all launch the same way; the free-camera scenes
(`play = false`: `fly-mojave`, `fly-strip`) do not: they run without `--play`, which
the stress launcher always passes, so a comparison refuses them.
"""
from __future__ import annotations

import re
from pathlib import Path

import tomllib

from . import battle, lib, tour

CAMPAIGN = lib.REPO / "tools" / "profile" / "campaign.toml"
# A line that shows the launch is alive: the engine's own stress samples.
PROGRESS = re.compile(r"stress sample|frame time:")


def load(path: Path | str = CAMPAIGN) -> tuple[dict, dict[str, dict]]:
    """The campaign's defaults and its scenarios by name."""
    with open(path, "rb") as f:
        doc = tomllib.load(f)
    return doc.get("defaults", {}), {s["name"]: s for s in doc.get("scenario", [])}


def launch_args(defaults: dict, sc: dict, seconds: float | None = None) -> tuple[list[str], dict[str, str], float]:
    """The scenario's nvforever arguments, test aids and run length, as the profiling
    campaign builds them (`tools/profile/campaign.py:launch_args`), without the span
    profile aid; `seconds` overrides the scenario's own run length."""
    every = sc.get("every", defaults.get("every", 5))
    args = list(sc.get("args", [])) + ["--size", defaults.get("size", "1920x1080"),
                                       "--graphics", defaults.get("graphics", "enhanced"),
                                       "--no-voice", "--log-frame-times", f"{every:g}"]
    aids = {"NVF_PLAY_TEST_SAMPLE": f"{every:g}",
            **{k: str(v) for k, v in sc.get("aids", {}).items()}}
    if b := sc.get("battle"):
        aid, player = battle.layout(int(b["per_side"]), int(b.get("third", 0)), battle.CENTRE, 3000.0)
        args = ["--cell", "Goodsprings", f"--pos={player[0]:g},{player[1]:g},9000", "--heading", "0", "--hour", "12"] + args
        aids["NVF_PLAY_TEST_BATTLE"] = aid
    length = float(sc.get("seconds", defaults.get("seconds", 60))) if seconds is None else float(seconds)
    return args, aids, length


def check(name: str, campaign: Path | str = CAMPAIGN) -> None:
    """Refuse a scene that does not exist or cannot run under the stress launcher,
    before any output folder or launch is made."""
    _, scenes = load(campaign)
    if name not in scenes:
        raise SystemExit(f"no scene {name!r} in {campaign}: {', '.join(sorted(scenes))}")
    if scenes[name].get("play", True) is False:
        raise SystemExit(f"scene {name!r} is a free-camera scene (play = false): the stress launcher always "
                         "passes --play, so it cannot run it")


def run(ctx: lib.Ctx, name: str, seconds: float | None = None, aids: dict[str, str] | None = None,
        campaign: Path | str = CAMPAIGN) -> dict:
    """One launch of the named campaign scenario. `aids`: further test aids (`--aid`)."""
    check(name, campaign)
    defaults, scenes = load(campaign)
    sc = scenes[name]
    args, scenario_aids, length = launch_args(defaults, sc, seconds)
    launch = lib.Launch(name, args, {**scenario_aids, **(aids or {})}, run_seconds=length,
                        progress=PROGRESS, hang_seconds=180, memory_every=5)
    r = lib.run(ctx, launch)
    samples = tour.tag_laps(r.lines)
    tour.add_memory(samples, r.memory)
    tour.write_csv(ctx.out / "samples.csv", samples)
    frames = next((tour.FRAMES.search(ln) for ln in reversed(r.lines) if tour.FRAMES.search(ln)), None)
    prefix = name if name.isalnum() else "scene"
    return {
        "test": "scene",
        "scene": name,
        "group": sc.get("group", ""),
        "seconds": length,
        "status": r.status,
        "frames": None if not frames else {"count": int(frames.group(1)), "mean_ms": float(frames.group(2)),
                                           "low1_ms": float(frames.group(3)), "low1_fps": float(frames.group(4)),
                                           "worst_ms": float(frames.group(5))},
        "samples": len(samples),
        "peak": {k: max((s[k] for s in samples if k in s), default=None)
                 for k in ("working set", "private bytes", "entities", "actors")},
        "machine": lib.machine_load(r.cpu, r.cpu_skipped),
        "session_lock_checks": list(r.lock_checks),
        "profile_hitches": lib.profile_hitches(r.lines),
        "crash_groups": lib.group_crashes([(prefix, c) for c in r.crashes]),
        "stray_commands": lib.stray_commands(r.lines),
        "log": str(r.log),
        "tail": r.tail(15) if r.status != "ok" else [],
    }


def report(res: dict) -> list[str]:
    out = ["# Stress test: scene", "",
           f"Scene {res['scene']} ({res.get('group', '')}) for {res['seconds']:g} s: status {res['status']}."]
    if res["frames"]:
        f = res["frames"]
        out.append(f"Frames: mean {f['mean_ms']} ms, 1% low {f['low1_ms']} ms ({f['low1_fps']} fps), "
                   f"worst {f['worst_ms']} ms over {f['count']} frames.")
    peaks = ", ".join(f"{k} {lib.mb(v) if 'set' in k or 'bytes' in k else f'{v:g}'}"
                      for k, v in res["peak"].items() if v is not None)
    if peaks:
        out += ["", f"Peaks: {peaks}."]
    out += lib.load_report(res.get("machine"))
    out += lib.locked_report(res.get("session_lock_checks"))
    out += lib.profile_hitch_report(res.get("profile_hitches", []))
    if res["crash_groups"]:
        out += ["", "## Crashes", ""] + [f"- {g['message']} at {g['location']}" for g in res["crash_groups"]]
    out += lib.stray_report(res.get("stray_commands", {"count": 0}))
    if res["tail"]:
        out += ["", "## Last log lines", "", "```", *res["tail"], "```"]
    return out
