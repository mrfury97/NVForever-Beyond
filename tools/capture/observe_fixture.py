#!/usr/bin/env python3
"""The observer job NVForever's own tests run (crates/fnv-game/tests/observe_job.rs, #8759):
a session job exactly as `observe.py jobs` writes one for the original, for the tests'
synthetic plugin ObserveJob.esm (a cell with two actors). Committed as
crates/fnv-game/tests/data/observe_fixture.steps.json; tests/test_observe_fixture.py fails
when that file is not what this writes, so the engine is always tested on a job of the
current generator.

  observe_fixture.py [-o FILE]     write the jobs (default: the committed paths; the smoke
                                   scenario's job, tools/smoke/fixtures/observe-job.steps.json, too)

Standard library only.
"""
import argparse
import json
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
if HERE not in sys.path:
    sys.path.insert(0, HERE)

import observe  # noqa: E402
import state_job  # noqa: E402

PLUGIN = "ObserveJob.esm"
PATH = os.path.normpath(os.path.join(HERE, "..", "..", "crates", "fnv-game", "tests", "data", "observe_fixture.steps.json"))
# Two tracked actors by FormID (the fixture's ACHR records), the fight events, a sample
# every second game loop, 0.02 game hours.
CAMPAIGN = {
    "format": observe.CAMPAIGN_FORMAT,
    "name": "fixture",
    "defaults": {"every": 2, "settle_frames": 2, "close_menus_after": 0, "events": "fight",
                 "track": ["0x00000300", "0x00000301"]},
    "sessions": [{"name": "near", "hours": 0.02, "go": {"coc": "ObserveJobCell"}}],
}

# The smoke scenario `observe-job` (tools/smoke/scenarios): the actors near the player
# where the game starts, a sample every fifth game loop for 0.03 game hours.
SMOKE_PATH = os.path.normpath(os.path.join(HERE, "..", "smoke", "fixtures", "observe-job.steps.json"))
SMOKE_CAMPAIGN = {
    "format": observe.CAMPAIGN_FORMAT,
    "name": "smoke",
    "defaults": {"every": 5, "settle_frames": 2, "close_menus_after": 0, "events": "fight"},
    "sessions": [{"name": "town", "hours": 0.03}],
}

# The state job the same test file runs (#8767): the generator's own job for a state on
# the synthetic plugin (a quest with stages 10 and 20, a MISC item, a global, the actors).
STATE_PATH = os.path.normpath(os.path.join(HERE, "..", "..", "crates", "fnv-game", "tests", "data", "state_fixture.steps.json"))
STATE = {
    "format": state_job.STATE_FORMAT,
    "name": "fixture",
    "base_save": "none",
    "masters": [PLUGIN],
    "forms": {"quest": f"{PLUGIN}:600", "a": f"{PLUGIN}:300", "item": f"{PLUGIN}:700"},
    "set": [
        {"kind": "quest", "quest": "@quest", "running": True},
        {"kind": "stage", "quest": "@quest", "stage": 10},
        {"kind": "global", "name": "StateJobGlobal", "value": 7},
        {"kind": "add_item", "to": "@a", "item": "@item", "count": 3},
        {"kind": "actor_value", "of": "@a", "av": "Strength", "value": 9},
        {"kind": "enabled", "ref": "0x00000301", "enabled": False},
        {"kind": "script", "run": ["@a.AddItem @item 2 1"],
         "reads": [{"field": "stage", "read": "GetStage @quest", "expect": 10}]},
    ],
    "expect": [{"field": "stage_20_not_done", "read": "GetStageDone @quest 20", "expect": 0}],
}


def state_text():
    return json.dumps(state_job.job(STATE), indent=1) + "\n"


def job(campaign=None, masters=None):
    jobs = observe.campaign_jobs(campaign or CAMPAIGN, masters=masters or [PLUGIN])
    (_, (_, j)), = jobs.items()
    return j


def text(campaign=None, masters=None):
    return json.dumps(job(campaign, masters), indent=1) + "\n"


def smoke_text():
    return text(SMOKE_CAMPAIGN, ["FalloutNV.esm"])


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("-o", help="write the tests' job here only (default: both committed files)")
    args = ap.parse_args(argv)
    for path, body in [(args.o, text())] if args.o else [(PATH, text()), (SMOKE_PATH, smoke_text()), (STATE_PATH, state_text())]:
        with open(path, "w", encoding="utf-8", newline="\n") as f:
            f.write(body)
    return 0


if __name__ == "__main__":
    sys.exit(main())
