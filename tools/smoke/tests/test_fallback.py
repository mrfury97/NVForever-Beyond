"""The fallback selection of tools/smoke/fallback.toml (#7893): a changed file no
scenario's `paths` match still selects scenarios, and a source file a branch adds is named in
some scenario's `paths`.

Run:  python -m unittest discover -s tools/smoke/tests     (from the repo root)
"""
import io
import subprocess
import sys
import tempfile
import tomllib
import unittest
from contextlib import redirect_stdout
from pathlib import Path

HERE = Path(__file__).resolve().parent.parent  # tools/smoke
REPO = HERE.parent.parent
sys.path.insert(0, str(HERE))

from smoke import cli, fallback  # noqa: E402
from smoke.expect import ScenarioError  # noqa: E402
from smoke.scenarios import load, load_text  # noqa: E402

# Most scenarios the fallback may select for one changed file: it is a small set.
MOST_PER_FILE = 50


def game(name, areas=(), paths=("docs/none.md",)):
    return f"""
[[scenario]]
name = "{name}"
areas = {list(areas)!r}
paths = {list(paths)!r}
args = ["--play"]
run_seconds = 10
""".replace("'", '"')


SUITE = (game("ext-a", ["extender"]) + game("ext-b", ["scripts", "nvse"]) + game("base-lib")
         + game("base-app") + game("by-path", paths=["crates/lib/src/named.rs"]) + game("named"))

FALLBACK = """
[[rule]]
name = "vm"
always = true
paths = ["crates/lib/src/vm.rs"]
areas = ["extender", "nvse"]

[[rule]]
name = "loose"
paths = ["crates/lib/src/loose/"]
scenarios = ["named"]

[[crate]]
dir = "crates/lib"
baseline = ["base-lib"]

[[crate]]
dir = "crates/app"
baseline = ["base-app"]

[[crate]]
dir = "crates/tool"
none = "a program of its own"
"""


class Unit(unittest.TestCase):
    def setUp(self):
        self.scen = load_text(SUITE).scenarios
        self.fb = fallback.parse(tomllib.loads(FALLBACK))
        self.fb.deps = {"crates/lib": set(), "crates/app": {"crates/lib"}, "crates/tool": set()}

    def names(self, files, chosen=()):
        return [s.name for s, _ in fallback.by_changes(self.fb, self.scen, files, set(chosen))]

    def test_source_and_tests(self):
        self.assertTrue(fallback.is_source("crates/a/src/x.rs"))
        for f in ("crates/a/tests/x.rs", "crates/a/src/x_tests.rs", "crates/a/src/tests.rs",
                  "crates/a/examples/x.rs", "engine/vendor/bevy_pbr/src/x.rs", "docs/x.rs", "crates/a/src/x.wesl"):
            self.assertFalse(fallback.is_source(f), f)
        self.assertTrue(fallback.is_build_input("crates/a/Cargo.toml"))
        self.assertTrue(fallback.is_build_input("crates/a/src/s.wesl"))
        self.assertFalse(fallback.is_build_input("crates/a/README.md"))

    def test_crate_baseline_and_dependents(self):
        self.assertEqual(self.names(["crates/lib/src/other.rs"]), ["base-lib", "base-app"])
        self.assertEqual(self.names(["crates/app/src/main.rs"]), ["base-app"])
        self.assertEqual(self.names(["crates/lib/README.md", "crates/lib/tests/t.rs"]), [])

    def test_no_fallback_for_a_file_a_scenario_names(self):
        self.assertEqual(self.names(["crates/lib/src/named.rs"]), [])

    def test_always_rule_adds_to_paths(self):
        self.assertEqual(self.names(["crates/lib/src/vm.rs"]), ["ext-a", "ext-b"])
        # the always rule covers the file: no crate baseline on top
        self.assertNotIn("base-lib", self.names(["crates/lib/src/vm.rs"]))

    def test_loose_rule_and_baseline(self):
        self.assertEqual(self.names(["crates/lib/src/loose/x.rs"]), ["base-lib", "base-app", "named"])

    def test_already_chosen_left_out(self):
        self.assertEqual(self.names(["crates/lib/src/other.rs"], ["base-lib"]), ["base-app"])

    def test_coverage(self):
        files = ["crates/lib/src/named.rs", "crates/lib/src/vm.rs", "crates/lib/src/other.rs",
                 "crates/tool/src/main.rs", "crates/new/src/lib.rs", "crates/lib/tests/t.rs"]
        cov = fallback.coverage(self.fb, self.scen, files)
        self.assertEqual(len(cov.sources), 5)
        self.assertEqual([f for f, _, _ in cov.without],
                         ["crates/lib/src/other.rs", "crates/tool/src/main.rs", "crates/new/src/lib.rs"])
        self.assertEqual(cov.uncovered, ["crates/new/src/lib.rs"])

    def test_problems(self):
        fb = fallback.parse(tomllib.loads(FALLBACK.replace('["base-app"]', '["gone"]')
                                          .replace('"extender", "nvse"', '"extender", "nowhere"')))
        self.assertEqual(fallback.problems(fb, self.scen),
                         ["rule vm: no scenario has area nowhere", "crate crates/app: no scenario gone"])
        many = load_text("".join(game(f"s{i}", ["big"]) for i in range(fallback.MAX_AREA + 1))).scenarios
        fb = fallback.parse(tomllib.loads('[[rule]]\nname = "r"\npaths = ["x"]\nareas = ["big"]\n'))
        self.assertIn("more than a fallback takes", fallback.problems(fb, many)[0])

    def test_parse_errors(self):
        for text in ('[[crate]]\ndir = "a"\n', '[[crate]]\ndir = "a"\nbaseline = ["x"]\nnone = "y"\n',
                     '[[rule]]\nname = "r"\npaths = ["x"]\n', '[[rule]]\nname = "r"\npaths = ["x"]\nscenarios = ["a"]\nwhen = 1\n',
                     'other = 1\n', '[[crate]]\ndir = "a"\nnone = "x"\n[[crate]]\ndir = "a/"\nnone = "y"\n'):
            with self.assertRaises(ScenarioError, msg=text):
                fallback.parse(tomllib.loads(text))

    def test_cargo_deps(self):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            for name, body in (("lib", ""), ("app", 'lib = { path = "../lib" }\nserde = "1"\n'),
                               ("tool", '[target."cfg(windows)".dependencies]\nlib2 = { workspace = true, package = "lib" }\n')):
                (root / "crates" / name).mkdir(parents=True)
                deps = body if body.startswith("[") else "[dependencies]\n" + body
                (root / "crates" / name / "Cargo.toml").write_text(f'[package]\nname = "{name}"\n{deps}')
            got = fallback.cargo_deps(root, ["crates/lib", "crates/app", "crates/tool"])
        self.assertEqual(got, {"crates/lib": set(), "crates/app": {"crates/lib"}, "crates/tool": {"crates/lib"}})

    def test_new_files_against_the_base(self):
        """Only the files a branch adds count against it (#7978's review): renamed ones and
        main's older ones do not; with no base the check says so instead of guessing."""
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)

            def git(*a):
                return subprocess.run(["git", "-C", d, *a], check=True, capture_output=True, text=True).stdout
            git("init", "-q", "-b", "main")
            git("config", "user.email", "t@example.invalid")
            git("config", "user.name", "t")
            (root / "crates" / "lib" / "src").mkdir(parents=True)
            (root / "crates" / "lib" / "src" / "old.rs").write_text("// old\n")
            (root / "crates" / "lib" / "src" / "moved.rs").write_text("// moved, long enough to be a rename\n")
            git("add", "-A")
            git("commit", "-qm", "one")
            base = git("rev-parse", "HEAD").strip()
            self.assertEqual(fallback.base_ref(root, {}),
                             (None, "no origin/main in this checkout and no NVF_SMOKE_BASE"))
            self.assertIsNone(fallback.base_ref(root, {"NVF_SMOKE_BASE": "nope"})[0])
            git("mv", "crates/lib/src/moved.rs", "crates/lib/src/renamed.rs")
            (root / "crates" / "lib" / "src" / "new.rs").write_text("")
            (root / "docs").mkdir()
            (root / "docs" / "new.rs").write_text("")
            git("add", "-A")
            got, where = fallback.base_ref(root, {"NVF_SMOKE_BASE": "HEAD"})
            self.assertEqual((got, where), (base, "NVF_SMOKE_BASE=HEAD"))
            added = fallback.added_since(root, got)
            self.assertEqual(added, ["crates/lib/src/new.rs"])
            git("commit", "-qm", "two")
            git("update-ref", "refs/remotes/origin/main", base)
            self.assertEqual(fallback.base_ref(root, {}), (base, "the merge base with origin/main"))
            cov = fallback.coverage(None, load_text(game("x", paths=["crates/lib/src/old.rs"])).scenarios,
                                    fallback.tracked(root))
            self.assertEqual(cov.new_without(fallback.added_since(root, base)), ["crates/lib/src/new.rs"])

    def test_cli_changed_takes_the_fallback(self):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)

            def git(*a):
                subprocess.run(["git", "-C", d, *a], check=True, capture_output=True)
            git("init", "-q", "-b", "main")
            git("config", "user.email", "t@example.invalid")
            git("config", "user.name", "t")
            (root / "smoke").mkdir()
            (root / "smoke" / "scenarios.toml").write_text(SUITE)
            (root / "smoke" / fallback.FILE).write_text(FALLBACK)
            git("add", "-A")
            git("commit", "-qm", "one")
            git("branch", "base")
            (root / "crates" / "lib" / "src").mkdir(parents=True)
            (root / "crates" / "lib" / "src" / "other.rs").write_text("")
            out = io.StringIO()
            with redirect_stdout(out):
                code = cli.main(["plan", "--scenarios", str(root / "smoke" / "scenarios.toml"), "--repo", d,
                                 "--changed", "base"])
        self.assertEqual(code, 0, out.getvalue())
        self.assertIn("1 more from the fallback", out.getvalue())
        self.assertIn("base-lib: crates/lib/src/other.rs (crate crates/lib)", out.getvalue())


def scenarios_path() -> Path:
    """The scenario file, or the one-file-per-scenario folder of #7965 when it is there."""
    folder = HERE / "scenarios"
    return folder if folder.is_dir() else HERE / "scenarios.toml"


class Repository(unittest.TestCase):
    """The repository's own fallback file against its scenarios and source files."""

    @classmethod
    def setUpClass(cls):
        cls.scen = load(scenarios_path()).scenarios
        cls.fb = fallback.load(HERE / fallback.FILE, REPO)
        try:
            cls.files = fallback.tracked(REPO)
        except (RuntimeError, OSError) as e:
            raise unittest.SkipTest(f"no git checkout: {e}")
        cls.cov = fallback.coverage(cls.fb, cls.scen, cls.files)

    def test_names_and_areas_exist(self):
        self.assertEqual(fallback.problems(self.fb, self.scen), [])

    def test_every_crate_listed(self):
        crates = {"/".join(f.split("/")[:2]) for f in self.files
                  if f.count("/") == 2 and f.endswith("/Cargo.toml") and not f.startswith(fallback.NOT_SOURCE)}
        with_sources = {c for c in crates if any(f.startswith(c + "/") for f in self.cov.sources)}
        self.assertEqual(sorted(with_sources - set(self.fb.crates)), [],
                         "add a [[crate]] with a baseline (or `none`) to tools/smoke/fallback.toml")
        self.assertEqual(sorted(set(self.fb.crates) - crates), [], "a [[crate]] whose folder holds no Cargo.toml")

    def test_every_source_file_selects_something(self):
        self.assertEqual(self.cov.uncovered, [],
                         "no scenario and no fallback: add the file to a scenario's paths, or its crate to fallback.toml")

    def test_files_without_scenario_do_not_grow(self):
        """A source file this branch adds is named in some scenario's `paths` (or an `always`
        rule). The files main already has without one are only counted: a cap on main's total
        went stale with every merge (#7978's review, 2026-12-21). The hard failure for a file
        with nothing at all is test_every_source_file_selects_something."""
        base, where = fallback.base_ref(REPO)
        print(f"\nsmoke coverage: {len(self.cov.without)} of {len(self.cov.sources)} source files match "
              "no scenario's paths (`python tools/smoke plan --uncovered` lists them)", file=sys.stderr)
        if base is None:
            self.skipTest(f"no base to count new files from ({where}); "
                          "fetch origin/main or set NVF_SMOKE_BASE")
        new = self.cov.new_without(fallback.added_since(REPO, base))
        self.maxDiff = None
        self.assertEqual(new, [], f"source files added since {where} ({base[:10]}) that no scenario's "
                         "paths match: name them in the paths of the scenarios that test them")

    def test_fallback_stays_small(self):
        for f in self.cov.sources:
            n = len(fallback.reasons(self.fb, self.scen, f, False))
            self.assertLessEqual(n, MOST_PER_FILE, f"{f}: the fallback selects {n} scenarios")

    def test_issue_cases(self):
        """#7893's examples select what the issue asks for."""
        names = {s.name for s in self.scen}

        def picks(path):
            by_paths = any(fallback.matches(path, s.paths) for s in self.scen)
            return set(fallback.reasons(self.fb, self.scen, path, by_paths))
        extender = {s.name for s in self.scen if {"extender", "nvse"} & set(s.areas)}
        for f in ("crates/fnv-script/src/vm.rs", "crates/fnv-script/src/compile/gen.rs",
                  "crates/fnv-script/src/lib.rs", "crates/fnv-script/src/vm/jip.rs"):
            self.assertLessEqual(extender, picks(f), f)
        self.assertIn("pause-mods-page", picks("crates/fnv-game/src/functions/quest.rs"))
        for f in ("Cargo.lock", "engine/Cargo.lock"):
            self.assertIn("load-phases-goodsprings", picks(f))
        self.assertTrue(picks("crates/fnv-game/src/does_not_exist.rs") <= names)
        self.assertTrue(picks("crates/fnv-game/src/does_not_exist.rs"))


if __name__ == "__main__":
    unittest.main()
