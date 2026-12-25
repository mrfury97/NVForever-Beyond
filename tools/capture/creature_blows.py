#!/usr/bin/env python3
"""Creatures' blows on the player in the original: the pace, the damage of each hit and
the damage a second (issues #9452 and #9454), from the observer outputs of
observe/creature_blows.campaign.json.

  creature_blows.py OUT.jsonl [...] [--json rows.json]

One row per session (the runs of a session taken together):
- a **blow** is the creature's GetAnimAction entering 2 or 3 from anything else
  [documented: GECK wiki GetAnimAction, 2 attack, 3 follow-through]; the **gap** is the
  time from one blow's start to the next one's, in seconds (GameHour over the timescale);
- a **hit** is a fall of the player's Health between two samples; an OnHit on the player
  without a fall is counted apart;
- the **rate** counts from the first blow to the last, so the creature's way to the player
  is left out.

Standard library only; the outputs are only read.
"""
import argparse
import json
import statistics
import sys

import observe

ATTACK = (2, 3)


def spread(xs):
    """n, least, median, mean, most of a list (None when it is empty)."""
    if not xs:
        return None
    return {"n": len(xs), "min": round(min(xs), 2), "median": round(statistics.median(xs), 2),
            "mean": round(statistics.mean(xs), 2), "max": round(max(xs), 2)}


def run_of(ob, mods):
    """One observation as {blows: [t], lengths: [s], hits: [(t, damage)], events, header}."""
    fields = ob["fields"]
    header = [n for n, _ in fields["header"]]
    out = {"blows": [], "lengths": [], "hits": [], "distances": [], "events": 0, "powers": 0, "header": None}
    t0 = was = php = began = None
    for s in ob["samples"]:
        head = dict(zip(header, s["header"]))
        hours = observe.game_time(head)
        if hours is None:
            continue
        t0 = hours if t0 is None else t0
        t = (hours - t0) * 3600 / (head.get("timescale") or observe.DEFAULT_TIMESCALE)
        out["header"] = out["header"] or head
        now = head.get("php")
        if isinstance(now, (int, float)):
            if php is not None and now < php - 0.001:
                out["hits"].append((t, php - now))
            php = now
        recs = [observe.decode_subject(p, fields["parts"], mods) for p in s["groups"].get("nearby") or []]
        fighter = next((r for r in recs if r.get("in_combat") and not r.get("dead")), None)
        if fighter is None:
            continue
        act = fighter.get("anim_action")
        if act in ATTACK and was not in ATTACK:
            out["blows"].append(t)
            out["distances"].append(fighter.get("dist") or 0.0)
            began = t
        elif act not in ATTACK and was in ATTACK and began is not None:
            out["lengths"].append(t - began)
        was = act
    out["events"] = sum(1 for e in ob.get("events", []) if e.get("name") == "OnHit"
                        and str(e.get("value")).split("|")[0].lower() in ("14", "00000014", "0x00000014"))
    return out


def row_of(name, runs):
    gaps = [b - a for r in runs for a, b in zip(r["blows"], r["blows"][1:])]
    seconds = sum(r["blows"][-1] - r["blows"][0] for r in runs if len(r["blows"]) > 1)
    damage = [d for r in runs for _, d in r["hits"]]
    blows = sum(len(r["blows"]) for r in runs)
    kinds = {}
    for d in damage:
        kinds[round(d, 1)] = kinds.get(round(d, 1), 0) + 1
    head = next((r["header"] for r in runs if r["header"]), {})
    return {"session": name, "runs": len(runs), "blows": blows, "hits": len(damage), "on_hit": sum(r["events"] for r in runs),
            "gap": spread(gaps), "gap_per_run": [round(statistics.median([b - a for a, b in zip(r["blows"], r["blows"][1:])]), 2)
                                                 for r in runs if len(r["blows"]) > 1],
            "length": spread([x for r in runs for x in r["lengths"]]), "distance": spread([x for r in runs for x in r["distances"]]),
            "damage": spread(damage), "damage_counts": dict(sorted(kinds.items())), "seconds": round(seconds, 1),
            "blows_per_second": round((blows - len(runs)) / seconds, 3) if seconds else None,
            "damage_per_second": round(sum(damage) / seconds, 2) if seconds else None,
            "dt": head.get("pdt"), "dr": head.get("pdr"), "difficulty": head.get("difficulty"), "player_level": head.get("plevel")}


def rows(paths):
    found = {}
    for path in paths:
        with open(path, encoding="utf-8") as f:
            mods, observations = observe.read_samples(f, path)
        for ob in observations:
            found.setdefault(ob["label"], []).append(run_of(ob, mods))
    return [row_of(name, runs) for name, runs in found.items()]


def text(table):
    show = lambda s, unit="": "-" if s is None else f"{s['median']}{unit} ({s['min']}-{s['max']})"
    out = ["| Session | Blows | Hits | Gap, s: median (range) | Attack, s | Damage a hit | Blows/s | Damage/s |",
           "|---|---|---|---|---|---|---|---|"]
    for r in table:
        out.append(f"| {r['session']} | {r['blows']} | {r['hits']} | {show(r['gap'])} | {show(r['length'])} | {show(r['damage'])} "
                   f"| {r['blows_per_second']} | {r['damage_per_second']} |")
    return "\n".join(out)


def main(argv=None):
    ap = argparse.ArgumentParser(prog="creature_blows.py", description=__doc__.split("\n\n")[0])
    ap.add_argument("outputs", nargs="+")
    ap.add_argument("--json", help="also write the rows here")
    args = ap.parse_args(argv)
    table = rows(args.outputs)
    if args.json:
        with open(args.json, "w", encoding="utf-8", newline="\n") as f:
            json.dump(table, f, indent=1)
            f.write("\n")
    print(text(table))
    return 0


if __name__ == "__main__":
    sys.exit(main())
