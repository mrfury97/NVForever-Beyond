"""The plugins smoke fixtures keep as text (smoke/esp.py, #7901)."""
import struct
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))

from smoke import esp, runner  # noqa: E402

HOME = ROOT / "fixtures" / "mods-page-home"
MOD = HOME / "mods" / "NVFModsPage"
# The same four in engine/nvf-play/src/pause/mods_page_smoke_fixture.rs, whose build of the
# texts the engine's tests load: the two builders write the same bytes.
FINGERPRINTS = {
    "NVFModsPage.esp": "2533 5e30fa9cf64d8826",
    "NVFModsPageExt.esp": "1914 2f0321c2185aa2a8",
    "NVFModsPageLate.esp": "1655 8149811b93737a52",
    "NVFModsPageMod.esp": "1645 c70519cb2f2e2290",
}


def records(data: bytes) -> list[tuple[str, int, dict[str, list[bytes]]]]:
    """(type, form id, subrecords) of each record, the groups opened."""
    out, at = [], 0
    while at < len(data):
        sig, size = data[at:at + 4].decode(), struct.unpack_from("<I", data, at + 4)[0]
        if sig == "GRUP":
            at += 24
            continue
        body, subs, i = data[at + 24:at + 24 + size], {}, 0
        while i < len(body):
            n = struct.unpack_from("<H", body, i + 4)[0]
            subs.setdefault(body[i:i + 4].decode(), []).append(body[i + 6:i + 6 + n])
            i += 6 + n
        out.append((sig, struct.unpack_from("<I", data, at + 12)[0], subs))
        at += 24 + size
    return out


class PluginTexts(unittest.TestCase):
    def test_the_fixtures_plugins_are_the_ones_the_engines_tests_load(self):
        built = {p.name.removesuffix(".toml"): esp.fingerprint(esp.build(p.read_text(encoding="utf-8"))) for p in MOD.glob("*.esp.toml")}
        self.assertEqual(built, FINGERPRINTS)

    def test_a_built_plugin_reads_back(self):
        data = esp.build((MOD / "NVFModsPageMod.esp.toml").read_text(encoding="utf-8"))
        got = records(data)
        self.assertEqual([(s, i) for s, i, _ in got], [("TES4", 0), ("MISC", 0x1000801), ("SCPT", 0x1000810), ("QUST", 0x1000811)])
        # The header counts the records and groups after it.
        self.assertEqual(struct.unpack("<fiI", got[0][2]["HEDR"][0])[1:], (6, 0x800))
        script = got[2][2]
        self.assertEqual([v.rstrip(b"\0") for v in script["SCVR"]], [b"fTimer", b"iListed", b"fValue"])
        self.assertEqual([v[16] for v in script["SLSD"]], [0, 1, 0], "only the short is whole")
        self.assertEqual(struct.unpack("<IIIIHH", script["SCHR"][0])[2:5], (len(script["SCDA"][0]), 3, 1))
        self.assertEqual(struct.unpack("<I", got[3][2]["SCRI"][0])[0], 0x1000810)
        self.assertEqual(got[0][2]["MAST"], [b"NVFModsPage.esp\0"])

    def test_a_text_that_cannot_be_built_says_why(self):
        for text, why in [
            ('[[form]]\ntype = "NPC_"\nid = 0x801\nedid = "A"', "is not one of"),
            ('[[form]]\ntype = "FLST"\nid = 1\nedid = "A"', "from 0x800"),
            ('[[form]]\ntype = "MISC"\nid = 0x801\nedid = "A"', "name"),
            ('[[form]]\ntype = "FLST"\nid = 0x801\nedid = "A"\n[[form]]\ntype = "FLST"\nid = 0x801\nedid = "B"', "share one id"),
        ]:
            with self.assertRaisesRegex(esp.PluginError, why):
                esp.build(text)

    def test_the_runner_builds_them_in_the_runs_copy_only(self):
        with tempfile.TemporaryDirectory() as out:
            env = runner.Env(exe=None, data=None, fnvtool=None, repo=ROOT.parents[1], out=Path(out))
            home = Path(runner.fresh_home(str(HOME), env))
            self.assertEqual({p.name for p in home.rglob("*.esp")}, set(FINGERPRINTS))
        self.assertEqual(list(HOME.rglob("*.esp")), [], "the checked-in fixture stays text")


if __name__ == "__main__":
    unittest.main()
