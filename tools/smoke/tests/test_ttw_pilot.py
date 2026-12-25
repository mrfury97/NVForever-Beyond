"""Unit and catalog-validation tests for TTW Quest Pilot."""

import argparse
import contextlib
import io
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

PILOT_DIR = Path(__file__).resolve().parents[1] / "pilot"
REPO = Path(__file__).resolve().parents[3]
TTW_CHAINS = REPO / "crates" / "fnv-game" / "walkthrough" / "ttw"
sys.path.insert(0, str(PILOT_DIR))

import batch  # noqa: E402
import ttw_catalog  # noqa: E402


def _disk_ttw_stems(*dirs: Path) -> set[str]:
    stems: set[str] = set()
    for d in dirs:
        if d.is_dir():
            for p in d.glob("ttw-*.actions.json"):
                stems.add(p.name.removesuffix(".actions.json"))
    return stems


class CatalogAndScopes(unittest.TestCase):
    def test_catalog_covers_ttw_chains_and_scopes(self):
        expected_all = _disk_ttw_stems(TTW_CHAINS, PILOT_DIR)
        expected_walkthrough = _disk_ttw_stems(TTW_CHAINS)
        self.assertGreater(len(expected_all), 0)
        self.assertGreater(len(expected_walkthrough), 0)

        cat_default = ttw_catalog.build_catalog()
        self.assertEqual(cat_default["total_chains"], len(expected_all))
        self.assertEqual({c["name"] for c in cat_default["chains"]}, expected_all)
        cat = ttw_catalog.build_catalog(TTW_CHAINS)
        self.assertEqual(cat["total_chains"], len(expected_walkthrough))
        self.assertEqual({c["name"] for c in cat["chains"]}, expected_walkthrough)
        for scope in ("main", "fo3-side", "fo3-dlc"):
            self.assertGreater(cat["by_scope"].get(scope, 0), 0, f"missing scope {scope}")

    def test_classify_chain_covers_all_four_scopes_and_rejects_non_ttw(self):
        self.assertTrue(ttw_catalog.is_ttw_chain("ttw-mq01"))
        self.assertTrue(ttw_catalog.is_ttw_chain("ttw-anchorage-pod.actions.json"))
        self.assertFalse(ttw_catalog.is_ttw_chain("beyond-the-beef"))
        self.assertFalse(ttw_catalog.is_ttw_chain("ai-due"))
        self.assertFalse(ttw_catalog.is_ttw_chain("goodsprings-fight"))
        self.assertFalse(ttw_catalog.is_ttw_chain("sshq-stairs"))

        self.assertEqual(ttw_catalog.classify_chain("ttw-mq01"), ("main", "Fallout3.esm"))
        self.assertEqual(ttw_catalog.classify_chain("ttw-ms01"), ("fo3-side", "Fallout3.esm"))
        self.assertEqual(ttw_catalog.classify_chain("ttw-dlc01-pitt"), ("fo3-dlc", "ThePitt.esm"))
        self.assertEqual(ttw_catalog.classify_chain("ttw-anchorage-pod"), ("fo3-dlc", "Anchorage.esm"))
        self.assertEqual(ttw_catalog.classify_chain("ttw-train-dc-to-mojave"), ("train", "TaleOfTwoWastelands.esm"))

        for vanilla in ("beyond-the-beef", "dead-money", "intro", "ai-due", "goodsprings-fight", "sshq-stairs"):
            self.assertIsNone(ttw_catalog.classify_chain(vanilla))

    def test_ttw_only_and_scope_filtering(self):
        expected_all = _disk_ttw_stems(TTW_CHAINS, PILOT_DIR)
        self.assertGreater(len(expected_all), 0)
        all_ttw = batch.chains([], ttw_only=True, ttw_scope="all")
        all_names = [batch.name_of(c) for c in all_ttw]
        self.assertEqual(len(all_ttw), len(expected_all))
        self.assertEqual(set(all_names), expected_all)
        self.assertIn("ttw-anchorage-pod", all_names)
        self.assertTrue(all(ttw_catalog.is_ttw_chain(n) for n in all_names))
        for vanilla in ("ai-due", "goodsprings-fight", "sshq-stairs", "intro", "beyond-the-beef"):
            self.assertNotIn(vanilla, all_names)

        # Passing a mixed directory (tools/smoke/pilot) deduplicates and admits 0 vanilla chains.
        deduped = batch.chains([], extra=[str(PILOT_DIR)], ttw_only=True, ttw_scope="all")
        self.assertEqual([batch.name_of(c) for c in deduped], all_names)

        by_scope = {}
        for sc in ("main", "fo3-side", "fo3-dlc", "train"):
            picked = batch.chains([], ttw_only=True, ttw_scope=sc)
            if sc != "train":
                self.assertTrue(len(picked) > 0, sc)
            by_scope[sc] = {batch.name_of(c) for c in picked}

        # Disjoint & complete partition of all TTW chains
        union = set().union(*by_scope.values())
        self.assertEqual(union, set(all_names))
        self.assertEqual(sum(len(v) for v in by_scope.values()), len(all_ttw))

        # Mixed-directory selection with --ttw-scope fo3-side must NOT select vanilla chains
        with tempfile.TemporaryDirectory() as tmp:
            for stem in ("vanilla-quest", "ttw-ms99-custom", "ttw-train-synthetic"):
                p = Path(tmp) / f"{stem}.actions.json"
                p.write_text(json.dumps({"format": "fnv.script.actions/1", "actions": [{"op": "wait_frames", "frames": 1}]}), encoding="utf-8")
            side_names = [batch.name_of(c) for c in batch.chains([], extra=[tmp], ttw_scope="fo3-side")]
            self.assertIn("ttw-ms99-custom", side_names)
            self.assertNotIn("vanilla-quest", side_names)
            self.assertNotIn("ai-due", side_names)
            train_names = [batch.name_of(c) for c in batch.chains([], extra=[tmp], ttw_only=True, ttw_scope="train")]
            self.assertIn("ttw-train-synthetic", train_names)
            self.assertNotIn("vanilla-quest", train_names)

    def test_validate_all_chains_against_core_load_order(self):
        order = ttw_catalog.read_plugins_file(PILOT_DIR / "ttw-core.plugins.txt")
        self.assertEqual(len(order), 18)
        ttw_data_env = os.environ.get("TTW_DATA_DIR")
        ttw_data = Path(ttw_data_env) if ttw_data_env else None
        data_arg = ttw_data if (ttw_data and ttw_data.is_dir()) else None
        errs = ttw_catalog.validate_catalog(None, order, data_dir=data_arg)
        self.assertEqual(errs, [], f"validation errors: {errs}")

    def test_vanilla_duplicate_chain_names_preserved_and_rejected_by_reuse_process(self):
        with tempfile.TemporaryDirectory() as tmp:
            d1 = Path(tmp) / "d1"
            d2 = Path(tmp) / "d2"
            d1.mkdir()
            d2.mkdir()
            payload = json.dumps({"format": "fnv.script.actions/1", "actions": [{"op": "wait_frames", "frames": 1}]})
            (d1 / "dup-vanilla.actions.json").write_text(payload, encoding="utf-8")
            (d2 / "dup-vanilla.actions.json").write_text(payload, encoding="utf-8")
            picked = batch.chains(["dup-vanilla"], extra=[str(d1), str(d2)])
            self.assertEqual(len(picked), 2)
            with contextlib.redirect_stderr(io.StringIO()) as err, self.assertRaises(SystemExit) as ctx:
                batch.main([
                    "--exe", "nvforever.exe", "--data", tmp, "--fnvtool", "fnvtool.exe",
                    "--home", tmp, "--out", str(Path(tmp) / "out"),
                    "--start=", "--chains-dir", str(d1), "--chains-dir", str(d2),
                    "--only", "dup-vanilla", "--reuse-process", "--dry-run",
                ])
            self.assertNotEqual(ctx.exception.code, 0)
            self.assertIn("--reuse-process requires unique chain names", err.getvalue())

    def test_build_catalog_and_validate_catalog_agree_on_mixed_directory(self):
        order = ttw_catalog.read_plugins_file(PILOT_DIR / "ttw-core.plugins.txt")
        with tempfile.TemporaryDirectory() as tmp:
            mixed = Path(tmp)
            # Vanilla chain with invalid format/op must be ignored by both build_catalog and validate_catalog.
            (mixed / "vanilla-bad.actions.json").write_text(
                json.dumps({"format": "wrong", "actions": []}),
                encoding="utf-8",
            )
            (mixed / "ttw-ms99-valid.actions.json").write_text(
                json.dumps({
                    "format": "fnv.script.actions/1",
                    "plugins": ["FalloutNV.esm", "Fallout3.esm"],
                    "actions": [{"op": "wait_frames", "frames": 1, "label": "ok"}],
                }),
                encoding="utf-8",
            )
            cat = ttw_catalog.build_catalog(mixed)
            self.assertEqual([c["name"] for c in cat["chains"]], ["ttw-ms99-valid"])
            self.assertEqual(ttw_catalog.validate_catalog(mixed, order), [])

            # Invalid TTW chain in the same mixed directory is discovered by both and fails validation.
            (mixed / "ttw-ms98-bad.actions.json").write_text(
                json.dumps({"format": "fnv.script.actions/1", "actions": [{"op": "bogus_op"}]}),
                encoding="utf-8",
            )
            cat2 = ttw_catalog.build_catalog(mixed)
            self.assertEqual([c["name"] for c in cat2["chains"]], ["ttw-ms98-bad", "ttw-ms99-valid"])
            errs = ttw_catalog.validate_catalog(mixed, order)
            self.assertEqual(len(errs), 1)
            self.assertIn("ttw-ms98-bad.actions.json", errs[0])


class LoadOrderRemap(unittest.TestCase):
    def test_for_load_order_remaps_all_chains_to_18_esm_core(self):
        order = ttw_catalog.read_plugins_file(PILOT_DIR / "ttw-core.plugins.txt")
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp)
            for c in batch.chains([], ttw_only=True):
                dst = batch.for_load_order(c, out, order, strict=True)
                obj = json.loads(dst.read_text(encoding="utf-8"))
                self.assertEqual(obj["plugins"], order)

    def test_strict_remap_rejects_missing_referenced_plugin(self):
        with tempfile.TemporaryDirectory() as tmp:
            p = Path(tmp) / "fake.actions.json"
            p.write_text(
                json.dumps({
                    "format": "fnv.script.actions/1",
                    "plugins": ["FalloutNV.esm", "TaleOfTwoWastelands.esm"],
                    "actions": [{"op": "get_quest", "quest": "0x01011FE2", "fields": ["stage"], "label": "x"}],
                }),
                encoding="utf-8",
            )
            with self.assertRaises(ValueError):
                batch.for_load_order(p, Path(tmp) / "out", ["FalloutNV.esm"], strict=True)

    def test_out_of_range_formid_slot_rejected_in_strict_and_preserved_in_permissive(self):
        with tempfile.TemporaryDirectory() as tmp:
            p = Path(tmp) / "undeclared.actions.json"
            p.write_text(
                json.dumps({
                    "format": "fnv.script.actions/1",
                    "plugins": ["FalloutNV.esm", "DeadMoney.esm"],
                    "actions": [{"op": "get_quest", "quest": "0x02001234", "fields": ["stage"], "label": "x"}],
                }),
                encoding="utf-8",
            )
            order = ["FalloutNV.esm", "DeadMoney.esm"]
            with self.assertRaises(ValueError):
                batch.remap_ids("0x02001234", [0, 1], own=order, strict=True)
            with self.assertRaises(ValueError):
                batch.for_load_order(p, Path(tmp) / "out_strict", order, strict=True)

            # Legacy permissive mode (including default for_load_order) preserves undeclared slots.
            self.assertEqual(batch.remap_ids("0x02001234", [0, 1], own=order, strict=False), "0x02001234")
            dst = batch.for_load_order(p, Path(tmp) / "out_legacy", order)
            moved = json.loads(dst.read_text(encoding="utf-8"))
            self.assertEqual(moved["actions"][0]["quest"], "0x02001234")


class BatchOptionsAndSummary(unittest.TestCase):
    def test_resolve_start_ttw_defaults_to_new_game_without_save(self):
        with tempfile.TemporaryDirectory() as tmp:
            args = argparse.Namespace(start=None, ttw_only=True, home=tmp)
            self.assertEqual(batch.resolve_start(args), "")
            saves = Path(tmp) / "saves"
            saves.mkdir()
            (saves / "ttw-after-vault101.nvfsave").write_bytes(b"save")
            self.assertEqual(batch.resolve_start(args), "ttw-after-vault101")

    def test_resolve_known_selects_ttw_differences_when_ttw_only(self):
        args_ttw = argparse.Namespace(known=None, ttw_only=True)
        self.assertEqual(batch.resolve_known(args_ttw), PILOT_DIR / "known-differences-ttw.json")
        args_fnv = argparse.Namespace(known=None, ttw_only=False)
        self.assertEqual(batch.resolve_known(args_fnv), PILOT_DIR / "known-differences.json")

    def test_missing_explicit_known_and_plugins_files_fail_explicitly(self):
        with tempfile.TemporaryDirectory() as tmp:
            missing_known = Path(tmp) / "missing-known.json"
            missing_plugins = Path(tmp) / "missing-plugins.txt"

            with self.assertRaises(FileNotFoundError):
                batch.resolve_known(argparse.Namespace(known=str(missing_known), ttw_only=True))
            with self.assertRaises(FileNotFoundError):
                ttw_catalog.resolve_plugins_order(missing_plugins)

            with contextlib.redirect_stderr(io.StringIO()) as err:
                code = ttw_catalog.main(["--validate", "--plugins-file", str(missing_plugins)])
            self.assertNotEqual(code, 0)
            self.assertIn("plugins file not found", err.getvalue())

            with contextlib.redirect_stderr(io.StringIO()) as err:
                code = batch.main([
                    "--exe", "nvforever.exe", "--data", tmp, "--fnvtool", "fnvtool.exe",
                    "--home", tmp, "--out", str(Path(tmp) / "out1"),
                    "--ttw-only", "--known", str(missing_known), "--dry-run",
                ])
            self.assertNotEqual(code, 0)
            self.assertIn("known-differences file not found", err.getvalue())

            with contextlib.redirect_stderr(io.StringIO()) as err:
                code = batch.main([
                    "--exe", "nvforever.exe", "--data", tmp, "--fnvtool", "fnvtool.exe",
                    "--home", tmp, "--out", str(Path(tmp) / "out2"),
                    "--ttw-only", "--plugins-file", str(missing_plugins), "--dry-run",
                ])
            self.assertNotEqual(code, 0)
            self.assertIn(str(missing_plugins), err.getvalue())

    def test_known_differences_ttw_entries_match_checked_in_chains_and_labels(self):
        known_path = PILOT_DIR / "known-differences-ttw.json"
        entries = json.loads(known_path.read_text(encoding="utf-8"))
        self.assertGreater(len(entries), 0)
        by_name = {batch.name_of(p): p for p in ttw_catalog.discover_ttw_chains()}
        for entry in entries:
            chain_name = entry["chain"]
            label = entry["label"]
            self.assertIn(chain_name, by_name, f"unknown TTW chain in known-differences-ttw.json: {chain_name}")
            chain_obj = json.loads(by_name[chain_name].read_text(encoding="utf-8"))
            labels = {act.get("label") for act in chain_obj.get("actions", []) if act.get("label")}
            self.assertIn(label, labels, f"label {label!r} missing from {chain_name}")

    def test_dry_run_validates_non_empty_and_rejects_empty_or_invalid(self):
        with tempfile.TemporaryDirectory() as tmp:
            disk_stems = _disk_ttw_stems(TTW_CHAINS, PILOT_DIR)
            expected_counts = {
                sc: sum(1 for stem in disk_stems if ttw_catalog.classify_chain(stem)[0] == sc)
                for sc in ("main", "fo3-side", "fo3-dlc")
            }
            for sc, count in expected_counts.items():
                self.assertGreater(count, 0, f"expected non-empty scope {sc}")
                for use_core in (True, False):
                    cmd = [
                        "--exe", "nvforever.exe",
                        "--data", tmp,
                        "--fnvtool", "fnvtool.exe",
                        "--home", tmp,
                        "--out", str(Path(tmp) / "out" / f"{sc}-{use_core}"),
                        "--ttw-only",
                        "--ttw-scope", sc,
                        "--skip-fail",
                        "--dry-run",
                    ]
                    if use_core:
                        cmd.append("--ttw-core")
                    with contextlib.redirect_stdout(io.StringIO()) as out_buf:
                        code = batch.main(cmd)
                    self.assertEqual(code, 0, f"{sc} use_core={use_core}")
                    self.assertIn(f"validated {count} chains", out_buf.getvalue())

            # Empty selection (--ttw-scope train on current main) must exit non-zero.
            with contextlib.redirect_stderr(io.StringIO()) as err:
                code = batch.main([
                    "--exe", "nvforever.exe", "--data", tmp, "--fnvtool", "fnvtool.exe",
                    "--home", tmp, "--out", str(Path(tmp) / "out" / "empty-train"),
                    "--ttw-only", "--ttw-scope", "train", "--ttw-core", "--dry-run",
                ])
            self.assertNotEqual(code, 0)
            self.assertIn("no chains selected", err.getvalue())

            # Synthetic valid train chain passes dry-run; invalid chain fails even without --ttw-core.
            syn_dir = Path(tmp) / "syn"
            syn_dir.mkdir()
            good_chain = syn_dir / "ttw-train-good.actions.json"
            good_chain.write_text(
                json.dumps({
                    "format": "fnv.script.actions/1",
                    "plugins": ["FalloutNV.esm", "TaleOfTwoWastelands.esm"],
                    "actions": [{"op": "wait_frames", "frames": 1, "label": "ok"}],
                }),
                encoding="utf-8",
            )
            with contextlib.redirect_stdout(io.StringIO()) as out_buf:
                code = batch.main([
                    "--exe", "nvforever.exe", "--data", tmp, "--fnvtool", "fnvtool.exe",
                    "--home", tmp, "--out", str(Path(tmp) / "out" / "good-train"),
                    "--chains-dir", str(syn_dir), "--ttw-only", "--ttw-scope", "train", "--dry-run",
                ])
            self.assertEqual(code, 0)
            self.assertIn("validated 1 chains", out_buf.getvalue())

            bad_chain = syn_dir / "ttw-train-bad.actions.json"
            bad_chain.write_text(
                json.dumps({
                    "format": "fnv.script.actions/1",
                    "plugins": ["FalloutNV.esm"],
                    "actions": [{"op": "get_quest", "quest": "0x01001234", "fields": ["stage"], "label": "bad"}],
                }),
                encoding="utf-8",
            )
            with contextlib.redirect_stderr(io.StringIO()) as err:
                code = batch.main([
                    "--exe", "nvforever.exe", "--data", tmp, "--fnvtool", "fnvtool.exe",
                    "--home", tmp, "--out", str(Path(tmp) / "out" / "bad-train"),
                    "--chains-dir", str(syn_dir), "--ttw-only", "--ttw-scope", "train", "--dry-run",
                ])
            self.assertNotEqual(code, 0)
            self.assertIn("validation failed", err.getvalue())

    def test_dry_run_does_not_require_runtime_paths_while_real_run_still_does(self):
        with tempfile.TemporaryDirectory() as tmp:
            with contextlib.redirect_stdout(io.StringIO()) as out_buf:
                code = batch.main([
                    "--out", str(Path(tmp) / "dry-no-paths"),
                    "--ttw-only",
                    "--ttw-core",
                    "--dry-run",
                ])
            self.assertEqual(code, 0)
            self.assertIn("validated ", out_buf.getvalue())

            with contextlib.redirect_stderr(io.StringIO()) as err, self.assertRaises(SystemExit) as ctx:
                batch.main(["--ttw-only", "--ttw-core"])
            self.assertNotEqual(ctx.exception.code, 0)
            for flag in ("--exe", "--data", "--fnvtool", "--home"):
                self.assertIn(flag, err.getvalue())

    def test_schemas_relative_path_resolution_and_cache_invalidation(self):
        with tempfile.TemporaryDirectory() as raw:
            root = Path(raw).resolve()
            chain = root / "ttw-mq01.actions.json"
            chain.write_text(json.dumps({"format": "fnv.script.actions/1", "plugins": ["FalloutNV.esm"], "actions": [{"op": "wait_frames", "frames": 1}]}), encoding="utf-8")
            fnvtool = root / "fnvtool.exe"
            fnvtool.write_bytes(b"tool")
            out = root / "out"
            schemas_a = root / "schemas_a"
            schemas_b = root / "schemas_b"
            schemas_a.mkdir()
            schemas_b.mkdir()
            schema_file_a = schemas_a / "common.json"
            schema_file_a.write_text('{"v": 1}', encoding="utf-8")
            schema_file_b = schemas_b / "common.json"
            schema_file_b.write_text('{"v": 2}', encoding="utf-8")
            # Backdate schemas_b below schemas_a to verify directory switch invalidates even with older mtimes.
            old_ts = schema_file_a.stat().st_mtime - 600
            os.utime(schema_file_b, (old_ts, old_ts))
            os.utime(schemas_b, (old_ts, old_ts))

            seen_schemas: list[str] = []

            def fake_run(cmd, **_kwargs):
                seen_schemas.append(cmd[cmd.index("--schema") + 1])
                res = argparse.Namespace(returncode=0)
                return res

            old_cwd = Path.cwd()
            try:
                os.chdir(root)
                with patch.object(batch.subprocess, "run", side_effect=fake_run):
                    trace1 = batch.headless_trace(chain, out, fnvtool, root, schemas=Path("schemas_a"))
                    self.assertIsNotNone(trace1)
                    self.assertEqual(len(seen_schemas), 1)
                    self.assertTrue(Path(seen_schemas[0]).is_absolute())
                    self.assertEqual(Path(seen_schemas[0]), schemas_a.resolve())

                    # Unchanged inputs hit cache.
                    trace2 = batch.headless_trace(chain, out, fnvtool, root, schemas=Path("schemas_a"))
                    self.assertEqual(trace2, trace1)
                    self.assertEqual(len(seen_schemas), 1)

                    # Updating a schema file inside schemas_a invalidates cache.
                    schema_file_a.write_text('{"v": 1, "changed": true}', encoding="utf-8")
                    future_ts = trace1.stat().st_mtime + 10
                    os.utime(schema_file_a, (future_ts, future_ts))
                    batch.headless_trace(chain, out, fnvtool, root, schemas=Path("schemas_a"))
                    self.assertEqual(len(seen_schemas), 2)

                    # Switching to another schemas dir invalidates cache even with older mtime.
                    batch.headless_trace(chain, out, fnvtool, root, schemas=Path("schemas_b"))
                    self.assertEqual(len(seen_schemas), 3)
                    self.assertEqual(Path(seen_schemas[2]), schemas_b.resolve())
            finally:
                os.chdir(old_cwd)

    def test_summary_includes_scope_and_plugin_for_ttw_and_keeps_vanilla_untouched(self):
        ttw_rows = batch.summarise([{
            "chain": "ttw-train-dc-to-mojave",
            "report": {"steps": [{"step": 0}], "findings": [], "divergences": [], "softlocks": 0, "headless": {}},
        }])
        self.assertEqual(ttw_rows[0]["scope"], "train")
        self.assertEqual(ttw_rows[0]["plugin"], "TaleOfTwoWastelands.esm")
        md_ttw = batch.markdown(ttw_rows)
        self.assertIn("| ttw-train-dc-to-mojave | train | TaleOfTwoWastelands.esm |", md_ttw)

        vanilla_rows = batch.summarise([{
            "chain": "beyond-the-beef",
            "report": {"steps": [{"step": 0}], "findings": [], "divergences": [], "softlocks": 0, "headless": {}},
        }])
        self.assertNotIn("scope", vanilla_rows[0])
        self.assertNotIn("plugin", vanilla_rows[0])
        md_vanilla = batch.markdown(vanilla_rows)
        self.assertIn("| chain | weight | steps |", md_vanilla)
        self.assertNotIn("TaleOfTwoWastelands.esm", md_vanilla)
        self.assertNotIn("fo3-side", md_vanilla)


if __name__ == "__main__":
    unittest.main()
