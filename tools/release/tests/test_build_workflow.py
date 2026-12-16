"""release.yml and nightly.yml build through one shared workflow, build.yml (#7914).

The nightly's build jobs were once a hand copy of the release's, with nothing keeping them
in step, and the copy had lost the signing step. Now both call build.yml; these tests fail
when either caller builds anything itself again, passes build.yml something it does not
declare, leaves out a required input or a signing secret, or hands the secrets on in bulk.
Standard library only (no YAML parser), like tools/release/check_workflows.py.
"""

import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
WORKFLOWS = ROOT / ".github" / "workflows"
CALLERS = ("release.yml", "nightly.yml")
SHARED = "./.github/workflows/build.yml"
# What only build.yml may do: build, sign, hold to the glibc floor and pack.
BUILD_MARKS = ("cargo build", "signtool", "Linux glibc floor", "third_party_licenses.py",
               "7z a", "tar -C dist", "name: bin-", "name: archive-")


def read(name: str) -> str:
    return (WORKFLOWS / name).read_text(encoding="utf-8")


def jobs(text: str) -> dict[str, str]:
    """The workflow's jobs by name, each the text under its `  name:` line."""
    body = text.split("\njobs:\n", 1)[1]
    parts = re.split(r"^  ([A-Za-z0-9_-]+):\n", body, flags=re.M)
    return dict(zip(parts[1::2], parts[2::2]))


def block(job: str, key: str) -> dict[str, str]:
    """The `key:` mapping directly under a job (`with:`, `secrets:`), key to value."""
    m = re.search(rf"^    {key}:\n((?:      .*\n?)*)", job, re.M)
    if not m:
        return {}
    out = {}
    for line in m.group(1).splitlines():
        k, _, v = line.strip().partition(":")
        out[k] = v.strip()
    return out


def declared(text: str, kind: str) -> dict[str, str]:
    """build.yml's workflow_call `inputs` or `secrets`, name to its definition text."""
    call = text.split("\n  workflow_call:\n", 1)[1].split("\n\n", 1)[0]
    m = re.search(rf"^    {kind}:\n((?:      .*\n?)*)", call, re.M)
    parts = re.split(r"^      ([A-Za-z0-9_]+):\n", m.group(1), flags=re.M)
    return dict(zip(parts[1::2], parts[2::2]))


def problems(caller: str, text: str, build: str) -> list[str]:
    """How workflow `caller` (its text) breaks the shared build's rules."""
    out = []
    callers = [n for n, j in jobs(text).items() if re.search(rf"^    uses: {re.escape(SHARED)}\s*$", j, re.M)]
    if len(callers) != 1:
        return [f"{caller}: {len(callers)} jobs call {SHARED}, not one"]
    name = callers[0]
    job = jobs(text)[name]
    for other, body in jobs(text).items():
        for mark in BUILD_MARKS:
            if mark in body:
                out.append(f"{caller}: job {other} has {mark!r}; the build belongs in build.yml")
    inputs = declared(build, "inputs")
    passed = block(job, "with")
    for k in passed:
        if k not in inputs:
            out.append(f"{caller}: passes input {k}, which build.yml does not declare")
    for k, d in inputs.items():
        if "required: true" in d and k not in passed:
            out.append(f"{caller}: does not pass the required input {k}")
    if re.search(r"^    secrets:\s*inherit\s*$", job, re.M):
        out.append(f"{caller}: hands build.yml every secret (secrets: inherit); name them")
    secrets = block(job, "secrets")
    for k in declared(build, "secrets"):
        if secrets.get(k) != f"${{{{ secrets.{k} }}}}":
            out.append(f"{caller}: does not pass the secret {k} as itself")
    for k in secrets:
        if k not in declared(build, "secrets"):
            out.append(f"{caller}: passes secret {k}, which build.yml does not declare")
    publish = jobs(text).get("publish", "")
    if not re.search(rf"^    needs: (?:{name}|\[.*\b{name}\b.*\])\s*$", publish, re.M):
        out.append(f"{caller}: the publish job does not wait for {name}")
    if "pattern: archive-*" not in publish:
        out.append(f"{caller}: the publish job does not download build.yml's archive-* artifacts")
    return out


class SharedBuild(unittest.TestCase):
    BUILD = read("build.yml")

    def test_both_callers_use_the_shared_build(self):
        for name in CALLERS:
            self.assertEqual(problems(name, read(name), self.BUILD), [], name)

    def test_build_yml_is_only_called(self):
        on = self.BUILD.split("\non:\n", 1)[1].split("\n\n", 1)[0]
        self.assertEqual(re.findall(r"^  ([a-z_]+):", on, re.M), ["workflow_call"])

    def test_build_yml_has_the_three_build_jobs_and_no_publish(self):
        self.assertEqual(list(jobs(self.BUILD)), ["tools", "engine", "package"])
        for mark in ("action-gh-release", "gh release", "GH_TOKEN", "contents: write"):
            self.assertNotIn(mark, self.BUILD)

    def test_the_signing_secrets_reach_the_signing_step_alone(self):
        # The build jobs run every dependency's build script (#1999).
        for name, job in jobs(self.BUILD).items():
            refs = re.findall(r"secrets\.([A-Z0-9_]+)", job)
            if name != "package":
                self.assertEqual(refs, [], name)
        package = jobs(self.BUILD)["package"]
        step = package.split("- name: Sign the Windows programs\n", 1)[1].split("\n      - ", 1)[0]
        self.assertEqual(sorted(re.findall(r"secrets\.([A-Z0-9_]+)", package)),
                         sorted(re.findall(r"secrets\.([A-Z0-9_]+)", step)))
        self.assertEqual(sorted(set(re.findall(r"secrets\.([A-Z0-9_]+)", step))), sorted(declared(self.BUILD, "secrets")))

    def test_identity_reaches_both_cargo_builds(self):
        for name in ("tools", "engine"):
            job = jobs(self.BUILD)[name]
            for var, inp in (("NVF_CHANNEL", "channel"), ("NVF_BUILD_ID", "build_id"), ("NVF_GIT_COMMIT", "git_commit")):
                self.assertIn(f"{var}: ${{{{ inputs.{inp} }}}}", job, name)
        engine = jobs(self.BUILD)["engine"]
        self.assertIn('NVF_OFFICIAL_BUILD: "1"', engine)

    def test_every_job_checks_out_the_asked_commit(self):
        for name, job in jobs(self.BUILD).items():
            self.assertEqual(job.count("actions/checkout@"), 1, name)
            self.assertIn("uses: actions/checkout@v7\n        with:\n          ref: ${{ inputs.ref }}\n", job, name)

    def test_a_copied_build_job_is_caught(self):
        text = read("nightly.yml")
        copied = text.replace("\n  publish:\n", "\n  tools:\n    runs-on: ubuntu-24.04\n    steps:\n"
                              "      - run: cargo build --release --locked -p fnvtool\n\n  publish:\n", 1)
        self.assertIn("nightly.yml: job tools has 'cargo build'; the build belongs in build.yml",
                      problems("nightly.yml", copied, self.BUILD))

    def test_a_dropped_secret_or_unknown_input_is_caught(self):
        text = read("nightly.yml")
        no_secret = re.sub(r"^      WINDOWS_CERT_PASSWORD: .*\n", "", text, count=1, flags=re.M)
        self.assertEqual(problems("nightly.yml", no_secret, self.BUILD),
                         ["nightly.yml: does not pass the secret WINDOWS_CERT_PASSWORD as itself"])
        inherit = re.sub(r"^    secrets:\n(?:      .*\n)+", "    secrets: inherit\n", text, count=1, flags=re.M)
        self.assertIn("nightly.yml: hands build.yml every secret (secrets: inherit); name them",
                      problems("nightly.yml", inherit, self.BUILD))
        extra = text.replace("      channel: nightly\n", "      channel: nightly\n      flavour: x\n", 1)
        self.assertEqual(problems("nightly.yml", extra, self.BUILD),
                         ["nightly.yml: passes input flavour, which build.yml does not declare"])
        release = read("release.yml")
        no_name = re.sub(r"^      archive_name: .*\n", "", release, count=1, flags=re.M)
        self.assertEqual(problems("release.yml", no_name, self.BUILD),
                         ["release.yml: does not pass the required input archive_name"])

    def test_the_archive_names_keep_their_forms(self):
        # The launcher finds a release's archive by name (docs/design/launcher.md).
        self.assertIn("      archive_name: NVForever-${{ inputs.tag || github.ref_name }}\n", read("release.yml"))
        self.assertIn("      archive_name: NVForever-nightly-${{ needs.gate.outputs.build_id }}\n", read("nightly.yml"))
        self.assertIn('name="${ARCHIVE_NAME}-${{ matrix.target }}"', self.BUILD)


if __name__ == "__main__":
    unittest.main()
