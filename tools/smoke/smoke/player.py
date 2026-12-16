"""What a smoke game starts from: a player's fresh install, and the differences kept on purpose.

A player's game reads `NVForever.ini` in their home, the file the launcher (or `fnvtool
install`) writes on the first start: `fnv_install::Config::to_ini` with the game folder, the
header and the first-start mark. A smoke launch that names no home of its own used to run
with none, so the engine read and wrote no INI at all (engine/nvf-play/src/settings.rs
`SettingsFile::for_run`): `[Extenders] CompileSource`, `[UI] TileMenus`, the settings
page's stored rows and the first start were never exercised, and mod-file writes stayed
in memory (#7903).

Now every game launch without a home of its own (no `NVFOREVER_HOME`, or an empty one) runs
in a home made for it, `<out>/<launch>.home`, emptied before the launch and holding the
fresh install's INI ([`FRESH_INI`], kept equal to `Config::to_ini` by fnv-install's test
`the_smoke_runs_fresh_ini_is_the_launchers`). The engine treats an unattended run in a
home of its own as a player's run: it reads and writes that INI, keeps mod files and a
pipeline cache there (crates/fnv-install `HOME_ENV`).

A scenario that names its own home (a fixture, a folder of the output folder, a path) keeps
it as written: it set that home up on purpose.

Every way a smoke launch still differs from a player's start is in [`DIFFERENCES`], with why;
the runner adds nothing to a game launch that is not listed there.
"""
from __future__ import annotations

import os
import shutil
import stat
from pathlib import Path

HOME_ENV = "NVFOREVER_HOME"

# The INI a fresh install writes, with an empty `Path=` (the runner fills in the game folder).
FRESH_INI = Path(__file__).resolve().parent.parent / "fixtures" / "fresh-install.ini"

# The generated LOD cache, shared by every launch's home and kept from run to run, as one
# player's is (a cold cache in each launch would bake the distant land again every launch
# on the background threads, changing what each launch measures). Under the output folder;
# in the home, `cache/lod` and the nightly channel's `cache/nightly/lod`
# (fnv_install::EngineHome::cache, NIGHTLY_CACHE) link to it.
SHARED_CACHE = Path("player-cache")
LOD_FOLDERS = (Path("lod"), Path("nightly") / "lod")

# Every intentional difference between a smoke game launch and a player's start: what, and
# why. tools/smoke/tests/test_player_settings.py keeps this list and the runner the same.
DIFFERENCES: tuple[tuple[str, str], ...] = (
    ("--data <Data>",
     "names the game's Data folder on the command line instead of the INI's [Game] Path (the "
     "same install); it also keeps player reports off, which never come from a session's runs"),
    ("--run-seconds <n>",
     "the launch ends by itself (not for the modes that end by themselves: a benchmark, the "
     "settings sweep)"),
    ("--no-messages",
     "for --play without `messages = true`: the add-on packs' OK-only start-up boxes are "
     "answered as the scripts show them and never open (smoke/scenarios.py)"),
    ("NVF_PLAY_TEST_MUTE=1",
     "the game plays silence while every sound still plays and is logged (owner 2026-12-05); "
     "`run --audible` or the scenario's own value leaves it out"),
    ("NVF_PLAY_AIDS_FROM_SCRIPTS=1",
     "for --play: the world aids count from the scripts' first run, so a slow start does not "
     "run them early; a scenario can set 0"),
    ("the scenario's NVF_PLAY_TEST_* aids",
     "make the run unattended (test_aid::Unattended): the desktop's input is left out (unless "
     "--hands-on), script menus and boxes are answered after a while, films and credits are "
     "not played unless asked, crash and load message boxes are logged instead of shown, and a "
     "command-line switch keeps its state over the INI's stored one (settings::GivenSwitches)"),
    ("a home of the launch's own, <out>/<launch>.home",
     "emptied before each launch, holding the fresh install's NVForever.ini: every launch is a "
     "first start, never a returning player's; a scenario that needs stored settings or saves "
     "names a home of its own"),
    ("the generated LOD cache shared under <out>/player-cache",
     "kept warm across launches and runs (as the player's home cache was before #7903), not "
     "cold as a fresh install's"),
    ("the pipeline cache removed after the launch",
     "each launch starts with a cold one, as a fresh install does; removing it keeps the "
     "output folder small"),
    ("the inherited environment without test aids",
     "NVF_PLAY_TEST_*, NVF_PLAY_DEBUG_* and NVF_PLAY_AIDS_* of the shell that started the "
     "runner are not passed on (runner.aid_free_environ)"),
)


def fresh_ini(game_dir: str) -> str:
    """The fresh install's NVForever.ini with `[Game] Path=` set to `game_dir`."""
    text = FRESH_INI.read_text(encoding="utf-8")
    lines = text.splitlines()
    section = ""
    for i, line in enumerate(lines):
        s = line.strip()
        if s.startswith("[") and s.endswith("]"):
            section = s[1:-1].strip().lower()
        elif section == "game" and s.split("=", 1)[0].strip().lower() == "path":
            lines[i] = f"Path={game_dir}"
            return "\n".join(lines) + "\n"
    raise ValueError(f"{FRESH_INI}: no [Game] Path= line")


def game_dir_of(data: str | None) -> str:
    """The game folder (the one holding Data) for `--data`, as the INI's Path names it."""
    if not data:
        return ""
    return str(Path(os.path.abspath(data)).parent)


def needs_home(aids: dict[str, str]) -> bool:
    """Whether a launch with these environment values gets a home made for it: it names
    none, or an empty one."""
    return not aids.get(HOME_ENV)


def _is_link(p: Path) -> bool:
    """A symbolic link, or a Windows junction (a reparse point that is a folder)."""
    try:
        st = os.lstat(p)
    except OSError:
        return False
    if stat.S_ISLNK(st.st_mode):
        return True
    attrs = getattr(st, "st_file_attributes", 0)
    return bool(attrs & getattr(stat, "FILE_ATTRIBUTE_REPARSE_POINT", 0))


def _drop_link(p: Path) -> None:
    """Remove the link `p` only, never what it points at."""
    if not _is_link(p):
        return
    try:
        os.unlink(p)
    except OSError:
        os.rmdir(p)  # a junction


def _link_dir(target: Path, link: Path) -> bool:
    """`link` pointing at the folder `target`: a junction on Windows (no privilege needed),
    a symbolic link elsewhere. False when it cannot be made."""
    try:
        if os.name == "nt":
            import _winapi

            _winapi.CreateJunction(str(target), str(link))
        else:
            os.symlink(target, link, target_is_directory=True)
        return True
    except (OSError, ImportError, AttributeError):
        return False


def launch_home(name: str, out: Path, data: str | None, say=print) -> Path:
    """Make the launch `name`'s own home, `<out>/<name>.home`: emptied, the fresh install's
    INI in it, its `cache/lod` the shared LOD cache. Returns its absolute path."""
    out = Path(out).absolute()
    home = out / f"{name}.home"
    remove_home(home)
    home.mkdir(parents=True)
    (home / "NVForever.ini").write_text(fresh_ini(game_dir_of(data)), encoding="utf-8")
    for folder in LOD_FOLDERS:
        shared = out / SHARED_CACHE / folder
        shared.mkdir(parents=True, exist_ok=True)
        link = home / "cache" / folder
        link.parent.mkdir(parents=True, exist_ok=True)
        if not _link_dir(shared, link):
            say(f"warning: {name}: the shared LOD cache could not be linked into its home; this launch bakes its own")
            break
    return home


def remove_home(home: Path) -> None:
    """Remove a launch's home, the shared LOD cache it links to left alone."""
    for folder in LOD_FOLDERS:
        _drop_link(home / "cache" / folder)
    if home.exists():
        shutil.rmtree(home, ignore_errors=True)


def after_launch(home: Path) -> None:
    """What the launch left that is dropped: the pipeline cache (module notes)."""
    for cache in (home / "cache", home / "cache" / "nightly"):
        shutil.rmtree(cache / "pipelines", ignore_errors=True)
