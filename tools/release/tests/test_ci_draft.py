"""A draft pull request builds nothing (#9641): ci.yml's `changes` job gives `build=false`
for a draft, every job that runs cargo waits on `build`, and marking a draft ready starts
a run. The step's own script is run here against a small repository, so the four cases are
checked as CI would decide them."""

import os
import re
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
CI = (ROOT / ".github" / "workflows" / "ci.yml").read_text(encoding="utf-8")


def jobs() -> dict[str, str]:
    """Each job's text by name."""
    body = CI.split("\njobs:\n", 1)[1]
    parts = re.split(r"(?m)^  ([A-Za-z0-9_-]+):\n", body)
    return dict(zip(parts[1::2], parts[2::2]))


def changes_script() -> str:
    step = jobs()["changes"].split("- name: Which files changed\n", 1)[1]
    lines = step.split("        run: |\n", 1)[1].splitlines()
    return "\n".join(line[10:] for line in lines)


class Workflow(unittest.TestCase):
    def test_marking_a_draft_ready_starts_a_run(self):
        m = re.search(r"(?m)^  pull_request:\n(?:    #.*\n)*    types: \[(.*)\]$", CI)
        self.assertIsNotNone(m, "pull_request has no types list")
        types = [t.strip() for t in m.group(1).split(",")]
        self.assertEqual(sorted(types), ["opened", "ready_for_review", "reopened", "synchronize"])

    def test_every_job_that_runs_cargo_waits_on_build(self):
        gated = "    if: needs.changes.outputs.build == 'true'"
        cargo = [n for n, text in jobs().items() if re.search(r"(?m)^\s+(run: )?cargo (test|clippy|build)\b", text)]
        self.assertIn("core", cargo)
        self.assertIn("windows-play-tests", cargo)
        for name in cargo:
            self.assertIn(gated, jobs()[name], f"{name} runs cargo on a draft")

    def test_the_windows_tests_run_on_main_and_in_a_merge_queue_only(self):
        # #9646: not on pull requests; still one of the jobs `ci` waits for.
        job = jobs()["windows-play-tests"]
        self.assertIn("    if: needs.changes.outputs.build == 'true' && github.event_name != 'pull_request'\n", job)
        self.assertRegex(jobs()["ci"], r"needs: \[.*\bwindows-play-tests\b.*\]")
        self.assertRegex(CI, r"(?m)^  merge_group:$")

    def test_the_required_check_and_the_quick_job_always_run(self):
        for name in ("tools", "ci"):
            self.assertNotIn("outputs.build", jobs()[name].split("    steps:\n", 1)[0], name)


@unittest.skipUnless(shutil.which("bash") and shutil.which("git"), "needs bash and git")
class Decision(unittest.TestCase):
    def run_step(self, changed: str, event: str, draft: str) -> dict[str, str]:
        with tempfile.TemporaryDirectory() as tmp:
            repo = Path(tmp)

            def git(*args: str) -> None:
                subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false", *args],
                               cwd=repo, check=True, capture_output=True)

            git("init", "-q")
            wasm = repo / "tools" / "codemod_wasm"
            wasm.mkdir(parents=True)
            shutil.copy(ROOT / "tools" / "codemod_wasm" / "changes.py", wasm / "changes.py")
            git("add", "-A")
            git("commit", "-q", "-m", "base")
            target = repo / changed
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_text("x\n", encoding="utf-8")
            git("add", "-A")
            git("commit", "-q", "-m", "change")
            out = repo / "out.txt"
            env = {**os.environ, "EVENT_NAME": event, "DRAFT": draft, "BEFORE": "", "GITHUB_OUTPUT": str(out)}
            done = subprocess.run(["bash", "-c", changes_script()], cwd=repo, env=env, capture_output=True, text=True)
            self.assertEqual(done.returncode, 0, done.stderr)
            return dict(line.split("=", 1) for line in out.read_text(encoding="utf-8").split())

    def test_a_draft_builds_nothing(self):
        got = self.run_step("crates/fnv-codemod/assets/x.wasm", "pull_request", "true")
        self.assertEqual(got, {"wasm": "false", "code": "true", "build": "false"})

    def test_a_ready_pull_request_builds(self):
        got = self.run_step("crates/fnv-codemod/assets/x.wasm", "pull_request", "false")
        self.assertEqual(got, {"wasm": "true", "code": "true", "build": "true"})

    def test_a_ready_docs_only_pull_request_builds_nothing(self):
        got = self.run_step("docs/x.md", "pull_request", "false")
        self.assertEqual(got, {"wasm": "false", "code": "false", "build": "false"})

    def test_a_push_to_main_a_run_by_hand_and_a_merge_queue_build(self):
        for event in ("push", "workflow_dispatch", "merge_group"):
            got = self.run_step("docs/x.md", event, "")
            self.assertEqual(got, {"wasm": "true", "code": "true", "build": "true"}, event)


if __name__ == "__main__":
    unittest.main()
