"""Probe sets for the two extender regressions players report most (#8796).

`mcm-menu`: MCM inside the pause menu (#7901). The job opens the pause menu, clicks MCM's
trigger, reads the mod list, chooses the first mod, reads its option rows by place, flips
one on/off option and flips it back. Load order: the usual eleven plugins, then
"The Mod Configuration Menu.esp" and MOD (an MCM mod the owner has installed; the rows
read whatever page it shows, by place, so another mod's name can stand there).

`knvse-player`: kNVSE's script overrides, scale and a bone's scale on the **player**, in
third and in first person (#7670; the other kNVSE sets ask about a placed NPC). Vanilla
files only.

Neither set has run in the original yet. What is known before the run [observed
2026-11-12, menu-xml.md §10.1, job mcm976*]: with the pause menu open a job's queries
run, `MenuMode 1013` is true, and SetUIFloat of MCM_Trigger's `_clicked` to 1 opened
MCM's window with Mod1 filled in. Everything else below is a question, and three steps are
guesses about how to get there [hypothesis]: that TapKey 1 (Escape) from a job opens the
pause menu; that a list row's `clicked` set by SetUIFloat for two frames chooses the mod
as a pointer click does (MCM reads the click in two frames running, §10.3); that a mod's
script answers `_ActiveOption`, `_Value` and `_NewValue` set by a job as it answers MCM's
own. Each such step is followed by a row that says whether it worked, and by a fallback
row that says whether it was needed, so that a guess that fails shows as a row and the
rows after it still mean something.

Both sets undo what they set: the flipped option is flipped back (the mod's stored
setting ends as it began), MCM's window and the pause menu are closed, the overrides are
switched off, the scales and the view are put back.

Standard library only; jip_probes.py imports this.
"""

MCM = "The Mod Configuration Menu.esp"
MOD = "JustAssortedMods.esp"
PLAYER = "14"
KF_IDLE = "characters\\_male\\locomotion\\mtidle.kf"
KF_H2H = "characters\\_male\\h2hidle.kf"

_H = ("ref rPlayer\nfloat fRes\nfloat fI\nfloat fV\nstring_var sText\narray_var aA\nBegin Function { }\n"
      f'let rPlayer := GetFormFromMod "FalloutNV.esm" "{PLAYER}"\n')
_ROOT = "StartMenu/MCM"
_LIST = _ROOT + "/MCM_ModList"
_TRIGGER = _ROOT + "/MCM_Trigger"
_COLUMN = "StartMenu/NOGLOW_BRANCH/main_container"


def _row(pid, body, text=False):
    return (pid, _H + body, text, None, "")


def _val(pid, expr, text=False):
    return _row(pid, f"SetFunctionValue ({expr})", text)


def _ui(pid, path):
    return _val(pid, f'GetUIFloat "{path}"')


def _settle(prefix, frames):
    """Rows that only let frames pass (one query a frame)."""
    return [_row(f"{prefix}.settle{i}", "SetFunctionValue 1") for i in range(1, frames + 1)]


# The request traits of MCM's rect, read in one row: a mod and MCM's own scripts talk
# through these (mcm.md §2).
_REQUESTS = ('SetFunctionValue (sv_Construct "%g %g %g %g %g" '
             f'(GetUIFloat "{_ROOT}/_Menu") (GetUIFloat "{_ROOT}/_Reset") (GetUIFloat "{_ROOT}/_NewValue") '
             f'(GetUIFloat "{_ROOT}/_ActiveMod") (GetUIFloat "{_ROOT}/_ActiveOption"))')
# The first option row a click would flip: `_enable` 1 and `_type` 4, 5 or 6 (mcm.md
# §2.3). 0 when the page has none.
_FIND_TOGGLE = ("let fI := 1\nlet fRes := 0\nwhile fI <= 36\n"
                '  let fV := GetMCMFloat 1 fI "_type"\n'
                '  if fRes == 0 && (GetMCMFloat 1 fI "_enable") == 1 && fV >= 4 && fV <= 6\n'
                "    let fRes := fI\n  endif\n  let fI += 1\nloop\n")
_OPTION_ROWS = 12


def _option(n):
    return [
        _val(f"mm.option{n}.enable", f'GetMCMFloat 1 {n} "_enable"'),
        _val(f"mm.option{n}.type", f'GetMCMFloat 1 {n} "_type"'),
        _val(f"mm.option{n}.value", f'GetMCMFloat 1 {n} "_value"'),
    ]


def _flip(prefix, value):
    """Ask the chosen mod for a new value of the kept option, as MCM does after a click
    on an on/off row: `_ActiveOption`, `_Value`, `_NewValue` 1 (mcm.md §2.3)."""
    return _row(prefix,
                'let fI := rPlayer.AuxVarGetFlt "*nvfMMo"\n'
                "if fI > 0\n"
                f'  SetUIFloat "{_ROOT}/_ActiveOption" fI\n'
                f'  SetUIFloat "{_ROOT}/_Value" ({value})\n'
                f'  SetUIFloat "{_ROOT}/_NewValue" 1\n'
                "endif\nSetFunctionValue fI")


MCM_MENU_PROBES = (
    [
        _val("mm.loaded.mcm", f'IsModLoaded "{MCM}"'),
        _val("mm.loaded.mod", f'IsModLoaded "{MOD}"'),
        _val("mm.menumode.before", "MenuMode 1013"),
        _ui("mm.mcm.visible.before", f"{_ROOT}/visible"),
        # Escape for one frame [hypothesis: opens the pause menu from a job].
        _row("mm.open", "TapKey 1\nSetFunctionValue 1"),
    ]
    + _settle("mm.open", 30)
    + [
        _val("mm.menumode", "MenuMode 1013"),
        _val("mm.activemenu", "GetActiveMenuMode"),
        _ui("mm.column.childcount", f"{_COLUMN}/childcount"),
        _ui("mm.column.enabled", f"{_COLUMN}/_enabled"),
        _ui("mm.mcm.visible", f"{_ROOT}/visible"),
        _ui("mm.mcm.version", f"{_ROOT}/_MCM"),
        _ui("mm.trigger.enabled", f"{_TRIGGER}/_enabled"),
        _val("mm.trigger.text", f'GetUIString "{_TRIGGER}/text/string"', True),
        _row("mm.requests.closed", _REQUESTS, True),
        # The click that opened MCM's window in the original [observed, §10.1]: the
        # trigger's `_clicked` at 1 for one frame, let go in the next.
        _row("mm.click", f'SetUIFloat "{_TRIGGER}/_clicked" 1\nSetFunctionValue 1'),
        _row("mm.click.release", f'let fRes := GetUIFloat "{_ROOT}/_Menu"\n'
                                 f'SetUIFloat "{_TRIGGER}/_clicked" 0\nSetFunctionValue fRes'),
    ]
    + _settle("mm.click", 5)
    + [
        _ui("mm.click.opened", f"{_ROOT}/_Menu"),
        # Only if the window is still shut: the trigger's native `clicked` for two frames
        # (`_clicked` is computed from it, mcm.md "First visit to Mods"). The row says
        # whether this was needed.
        _row("mm.click.native", f'let fRes := (GetUIFloat "{_ROOT}/_Menu") == 0\nif fRes\n'
                                f'  SetUIFloat "{_TRIGGER}/clicked" 1\nendif\nSetFunctionValue fRes'),
        _row("mm.click.native.hold", "SetFunctionValue 1"),
        _row("mm.click.native.release", f'SetUIFloat "{_TRIGGER}/clicked" 0\nSetFunctionValue 1'),
    ]
    + _settle("mm.window", 10)
    + [
        _row("mm.requests.open", _REQUESTS, True),
        _ui("mm.list.visible", f"{_LIST}/_visible"),
        _ui("mm.list.count", f"{_LIST}/_count"),
        _ui("mm.mod1.enable", f"{_LIST}/Mod1/_enable"),
        _val("mm.mod1.is.mod", f'(GetUIFloat "{_LIST}/Mod1/_modIndex") == (GetModIndex "{MOD}")'),
        _val("mm.mod1.shorthand", f'(GetMCMFloat 5 1 "_modIndex") == (GetUIFloat "{_LIST}/Mod1/_modIndex")'),
        _ui("mm.mod1.value", f"{_LIST}/Mod1/_modIndex2"),
        _val("mm.mod1.text", f'GetUIString "{_LIST}/Mod1/text/string"', True),
        _val("mm.mod1.width", "GetMCMListWidth 1 1"),
        _ui("mm.mod2.enable", f"{_LIST}/Mod2/_enable"),
        _val("mm.options.before", '(GetMCMFloat 1 1 "_enable") + (GetMCMFloat 1 2 "_enable") + (GetMCMFloat 1 3 "_enable")'),
        # Choosing the mod: the row's `clicked` held for two frames [hypothesis, §10.3].
        _row("mm.pick", f'SetUIFloat "{_LIST}/Mod1/clicked" 1\nSetFunctionValue 1'),
        _row("mm.pick.hold", f'SetUIFloat "{_LIST}/Mod1/clicked" 1\nSetFunctionValue (GetUIFloat "{_LIST}/_index")'),
        _row("mm.pick.release", f'SetUIFloat "{_LIST}/Mod1/clicked" 0\nSetFunctionValue 1'),
    ]
    + _settle("mm.pick", 5)
    + [
        _val("mm.pick.chosen", f'(GetUIFloat "{_ROOT}/_ActiveMod") == (GetUIFloat "{_LIST}/Mod1/_modIndex")'),
        # Only if no mod is chosen: what MCM writes on a click, written by the job
        # (`_ActiveMod`, `_ActiveMenu`, `_Reset` 1; mcm.md §2.2). The row says whether
        # this was needed.
        _row("mm.pick.direct",
             f'let fRes := (GetUIFloat "{_ROOT}/_ActiveMod") != (GetUIFloat "{_LIST}/Mod1/_modIndex")\nif fRes\n'
             f'  SetUIFloat "{_ROOT}/_ActiveMod" (GetUIFloat "{_LIST}/Mod1/_modIndex")\n'
             f'  SetUIFloat "{_ROOT}/_ActiveMenu" (GetUIFloat "{_LIST}/Mod1/_modIndex2")\n'
             f'  SetUIFloat "{_ROOT}/_Reset" 1\nendif\nSetFunctionValue fRes'),
    ]
    + _settle("mm.page", 10)
    + [
        _row("mm.requests.page", _REQUESTS, True),
        _val("mm.page.activemod", f'(GetMCMFloat 0 0 "_ActiveMod") == (GetModIndex "{MOD}")'),
        _ui("mm.page.columns", f"{_ROOT}/MCM_Options/_columns"),
        _row("mm.page.shown", "let fI := 1\nlet fRes := 0\nwhile fI <= 36\n"
                              '  if (GetMCMFloat 1 fI "_enable") > 0\n    let fRes += 1\n  endif\n  let fI += 1\nloop\n'
                              "SetFunctionValue fRes"),
    ]
    + [r for n in range(1, _OPTION_ROWS + 1) for r in _option(n)]
    + [
        # The same row three ways: the shorthand, the extender's `*:N` and the names.
        _val("mm.option1.star", f'GetUIFloat "{_ROOT}/*:1/*:1/_enable"'),
        _val("mm.option1.named", f'GetUIFloat "{_ROOT}/MCM_Options/Option1/_enable"'),
        _val("mm.option1.title", f'GetUIString "{_ROOT}/MCM_Options/Option1/title/string"', True),
        _val("mm.option1.valuetext", f'GetUIString "{_ROOT}/MCM_Options/Option1/value/string"', True),
        _val("mm.option3.star", f'GetUIFloat "{_ROOT}/*:1/*:3/_type"'),
        _ui("mm.pointer.option", f"{_ROOT}/MCM_Options/_optionID"),
        # An on/off option, kept by its place and its value for the rows below.
        _row("mm.toggle.find", _FIND_TOGGLE +
             'rPlayer.AuxVarSetFlt "*nvfMMo" fRes\nlet fV := 0\nif fRes > 0\n'
             '  let fV := GetMCMFloat 1 fRes "_value"\nendif\nrPlayer.AuxVarSetFlt "*nvfMMv" fV\n'
             "SetFunctionValue (fRes > 0)"),
        _val("mm.toggle.type", 'GetMCMFloat 1 (rPlayer.AuxVarGetFlt "*nvfMMo") "_type"'),
        _flip("mm.toggle.flip", '1 - (rPlayer.AuxVarGetFlt "*nvfMMv")'),
        _row("mm.toggle.flip.f1", _REQUESTS, True),
        _row("mm.toggle.flip.f2", _REQUESTS, True),
    ]
    + _settle("mm.toggle.flip", 8)
    + [
        _ui("mm.toggle.flip.newvalue", f"{_ROOT}/_NewValue"),
        _ui("mm.toggle.flip.reset", f"{_ROOT}/_Reset"),
        _row("mm.toggle.flip.changed", 'let fI := rPlayer.AuxVarGetFlt "*nvfMMo"\nlet fRes := -1\nif fI > 0\n'
                                       '  let fRes := (GetMCMFloat 1 fI "_value") != (rPlayer.AuxVarGetFlt "*nvfMMv")\n'
                                       "endif\nSetFunctionValue fRes"),
        _flip("mm.toggle.back", 'rPlayer.AuxVarGetFlt "*nvfMMv"'),
    ]
    + _settle("mm.toggle.back", 8)
    + [
        _ui("mm.toggle.back.newvalue", f"{_ROOT}/_NewValue"),
        _row("mm.toggle.back.same", 'let fI := rPlayer.AuxVarGetFlt "*nvfMMo"\nlet fRes := -1\nif fI > 0\n'
                                    '  let fRes := (GetMCMFloat 1 fI "_value") == (rPlayer.AuxVarGetFlt "*nvfMMv")\n'
                                    "endif\nSetFunctionValue fRes"),
        _row("mm.cleanup", 'rPlayer.AuxVarErase "*nvfMMo"\nrPlayer.AuxVarErase "*nvfMMv"\nSetFunctionValue 1'),
        # Escape closes MCM's window, a second one the pause menu [hypothesis].
        _row("mm.close", "TapKey 1\nSetFunctionValue 1"),
    ]
    + _settle("mm.close", 10)
    + [
        _ui("mm.close.menu", f"{_ROOT}/_Menu"),
        _val("mm.close.menumode", "MenuMode 1013"),
        _row("mm.close.again", "let fRes := MenuMode 1013\nif fRes\n  TapKey 1\nendif\nSetFunctionValue fRes"),
    ]
    + _settle("mm.close.again", 10)
    + [_val("mm.menumode.after", "MenuMode 1013")]
)


# --- kNVSE and the scales on the player -------------------------------------------------

_JOIN = ('let fRes := 0\nlet sText := sv_Construct "%g:" (ar_Size aA)\nwhile fRes < (ar_Size aA)\n'
         '  let sText += " " + aA[fRes]\n  let fRes += 1\nloop\nSetFunctionValue sText')
_BYGROUP = "let aA := rPlayer.GetAnimationsByAnimGroup Idle\n" + _JOIN


def _playing(prefix):
    """What the player's Idle is, asked the three ways the NPC sets ask."""
    return [
        _val(f"{prefix}.first", "IsPC1stPerson"),
        _val(f"{prefix}.idle", "rPlayer.IsAnimPlayingAlt Idle"),
        _val(f"{prefix}.mtidle", f'rPlayer.IsAnimSequencePlaying "{KF_IDLE}"'),
        _val(f"{prefix}.h2h", f'rPlayer.IsAnimSequencePlaying "{KF_H2H}"'),
        _row(f"{prefix}.bygroup", _BYGROUP, True),
    ]


def _view(pid, first):
    return _row(pid, f"ToggleFirstPerson {first}\nSetFunctionValue 1")


KNVSE_PLAYER_PROBES = (
    [
        # The view and the scale the save has, kept for the end.
        _row("kp.keep", 'let fRes := IsPC1stPerson\nrPlayer.AuxVarSetFlt "*nvfKPv" fRes\n'
                        'rPlayer.AuxVarSetFlt "*nvfKPs" (rPlayer.GetScale)\nSetFunctionValue fRes'),
        _val("kp.scale", "rPlayer.GetScale"),
        _view("kp.third", 0),
    ]
    + _settle("kp.third", 20)
    + _playing("kp.third.plain")
    # An Idle override for the third-person body (SetActorAnimationPath firstPerson
    # enable path, as the knvse-anim set calls it on an NPC).
    + [_val("kp.third.set", f'rPlayer.SetActorAnimationPath 0 1 "{KF_H2H}"')]
    + _settle("kp.third.set", 30)
    + _playing("kp.third.set")
    # The view changed and changed back: the body's Idle starts again.
    + [_view("kp.first", 1)]
    + _settle("kp.first", 20)
    + _playing("kp.first.thirdset")
    + [_view("kp.third.again", 0)]
    + _settle("kp.third.again", 20)
    + _playing("kp.third.again")
    # The same override for the first-person arms.
    + [_view("kp.first.again", 1)]
    + _settle("kp.first.again", 20)
    + [_val("kp.first.set", f'rPlayer.SetActorAnimationPath 1 1 "{KF_H2H}"')]
    + _settle("kp.first.set", 30)
    + _playing("kp.first.set")
    + [_view("kp.third.both", 0)]
    + _settle("kp.third.both", 20)
    + _playing("kp.third.both")
    # Both switched off.
    + [
        _val("kp.third.off", f'rPlayer.SetActorAnimationPath 0 0 "{KF_H2H}"'),
        _val("kp.first.off", f'rPlayer.SetActorAnimationPath 1 0 "{KF_H2H}"'),
    ]
    + _settle("kp.off", 30)
    + _playing("kp.off.after")
    # The player's scale, in both views.
    + [
        _row("kp.scale.set", "rPlayer.SetScale 1.1\nSetFunctionValue (rPlayer.GetScale)"),
    ]
    + _settle("kp.scale.set", 5)
    + [
        _val("kp.scale.third", "rPlayer.GetScale"),
        _view("kp.scale.first", 1),
    ]
    + _settle("kp.scale.first", 20)
    + [
        _val("kp.scale.first.read", "rPlayer.GetScale"),
        _view("kp.scale.back", 0),
    ]
    + _settle("kp.scale.back", 20)
    + [
        _row("kp.scale.restore", 'rPlayer.SetScale (rPlayer.AuxVarGetFlt "*nvfKPs")\n'
                                 'SetFunctionValue ((rPlayer.GetScale) == (rPlayer.AuxVarGetFlt "*nvfKPs"))'),
        # A bone's scale, in both views (the head, as the nif-blocks set on an NPC).
        _val("kp.bone.third", 'rPlayer.GetNifBlockScale "Bip01 Head"'),
        _val("kp.bone.missing", 'rPlayer.GetNifBlockScale "NVFNone"'),
        _row("kp.bone.set", 'rPlayer.SetNifBlockScale "Bip01 Head" 1.5\n'
                            'SetFunctionValue (rPlayer.GetNifBlockScale "Bip01 Head")'),
    ]
    + _settle("kp.bone.set", 5)
    + [
        _val("kp.bone.third.next", 'rPlayer.GetNifBlockScale "Bip01 Head"'),
        _view("kp.bone.first", 1),
    ]
    + _settle("kp.bone.first", 20)
    + [
        _val("kp.bone.first.read", 'rPlayer.GetNifBlockScale "Bip01 Head"'),
        _view("kp.bone.back", 0),
    ]
    + _settle("kp.bone.back", 20)
    + [
        _val("kp.bone.third.kept", 'rPlayer.GetNifBlockScale "Bip01 Head"'),
        _row("kp.bone.restore", 'rPlayer.SetNifBlockScale "Bip01 Head" 1\n'
                                'SetFunctionValue (rPlayer.GetNifBlockScale "Bip01 Head")'),
        _row("kp.restore", 'ToggleFirstPerson (rPlayer.AuxVarGetFlt "*nvfKPv")\n'
                           'rPlayer.AuxVarErase "*nvfKPv"\nrPlayer.AuxVarErase "*nvfKPs"\nSetFunctionValue 1'),
    ]
    + _settle("kp.restore", 10)
    + [
        _val("kp.restored.view", "IsPC1stPerson"),
        _val("kp.restored.scale", "rPlayer.GetScale"),
    ]
)

SETS = {"mcm-menu": MCM_MENU_PROBES, "knvse-player": KNVSE_PLAYER_PROBES}
WRITING = set(SETS)
# The plugins a set needs after the usual eleven (docs/handoff/probe-sets.md).
LOAD_ORDER_EXTRA = {"mcm-menu": [MCM, MOD]}
