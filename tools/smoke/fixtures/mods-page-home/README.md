# The Mods page's own mod (#7901)

An `NVFOREVER_HOME` for the `mods-page-*` smoke scenarios: a stand-in for MCM, two mods with
an MCM page and a stand-in for MCM Extender, so the scenarios need only `FalloutNV.esm` and
run the same whatever mods lie in the machine's Data folder. Everything here is written for
the tests [design], in the shapes [mcm.md](../../../../docs/spec-notes/mcm.md) and
[menu-xml.md](../../../../docs/spec-notes/menu-xml.md) §10 describe; nothing is copied from
the game or a mod.

| File in `mods/NVFModsPage/` | What it is |
|---|---|
| `NVFModsPage.esp.toml` | MCM's quest and list: opens the window, lists the mods, hands over a changed value |
| `NVFModsPageMod.esp.toml` | a mod that joins the list after half a second and remembers it, and its value, in the save |
| `NVFModsPageLate.esp.toml` | the same, joining only once the Mods page is up |
| `NVFModsPageExt.esp.toml` | adds a JSON-style menu (mod index 255) and resets MCM's quest as the menu closes |
| `menus/options/start_menu.xml` | the start menu's shape; lies over a loose one in Data |
| `menus/prefabs/NVFModsPage/MCM.xml` | the window |
| `uio/public/nvf_mods_page.txt` | the UIO list that puts the window in the start menu, with `NVFModsPage.esp` loaded only |

The repository holds no `.esp`, so the plugins are text; the runner builds them in the run's
copy of this folder (`tools/smoke/smoke/esp.py`). `engine/nvf-play/src/pause/mods_page_smoke_fixture.rs`
plays the same files headless in `cargo test`. After changing a plugin's text, put its new
fingerprint in that file and in `tools/smoke/tests/test_esp.py` (either test prints it). The
scenarios click by position: the first mod row at (340, 218), the second at (340, 258), the
first option at (640, 218), in interface units.
