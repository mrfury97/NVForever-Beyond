"""Generate a matched pair of original-game captures for #3052.

Use only a disposable, isolated staging copy with FalloutNV.esm alone,
FNV 1.4.0.525, xNVSE 6.4.9 and JIP LN 57.30. Follow tools/capture/README.md
on file-writing probes. Record how staging was made. Keep traces private.
Run this generator in an empty private directory. For each arm in a separate
fresh process, use only that arm's Data overlay in the disposable copy.
Start at the main menu without loading a save. After both lines of phase 90,
close only the staged game window normally. The callback stops sampling.
Preserve freeside_schedule.txt from the staging root separately
for each run. Never append to an existing trace. Discard the overlay.
Do not use a profile sharing user settings or saves.

Compare the last sleep and first patrol samples bracketing the transition
near 08:00, by actual game hour, with the nearest samples on either side
of 08:00 in both arms. Check player cell, menu, clock and complete phases
before interpretation. A zero cell is unavailable. No sample proves a
crossing or establishes the trigger. See the Freeside North observer check.
"""
from pathlib import Path

START = """Player.AuxVarSetFlt "*fs_tick" 0
Player.AuxVarSetFlt "*fs_phase" 0
SetGameMainLoopCallback (CompileScript "freeside_schedule.gek") 1 15 3
"""

LOOP = """begin Function {}
 int st = Player.AuxVarGetFlt "*fs_tick"
 int ph = Player.AuxVarGetFlt "*fs_phase"
 int mm = GetActiveMenuMode
 Player.AuxVarSetFlt "*fs_tick" (st + 1)
 if st > 200 || ph > 90
   return
 endif
 if mm == 1013
   if ph > 0
     TapKey 1
   elseif st == 3
     CenterOnCell GSDocMitchellHouse
   endif
   return
 elseif mm != 0 && mm != 1023 && mm != 1002 && mm != 1028
   CloseActiveMenu
   ClickMenuButton "MessageMenu#1"
   return
 endif
 ref rGate = GetFormFromMod "FalloutNV.esm" "116420"
 if ph == 0
   SetInChargen 0
   EnablePlayerControls 1 1 1 1 1 1 1
   Player.SetAngle X 0
 elseif ph == 2
   Set GameHour to 3
@MOVE@ elseif ph == 10
   Set GameHour to 3
   Set TimeScale to 1050
 endif
 ref rA = GetFormFromMod "FalloutNV.esm" "175BA9"
 ref rPlayerCell = Player.GetParentCell
 ref rCell = rA.GetParentCell
 ref rPkg = rA.GetCurrentPackage
 string_var msg = sv_Construct "FS tick %g ph %g menu %g hour %.4f player %i" st ph mm GameHour rPlayerCell
 PrintToConsole "%z" msg
 WriteStringToFile "freeside_schedule.txt" 1 "%z%r" msg
 let msg := sv_Construct "actor %i cell %i pkg %i level %g xyz %.1f %.1f %.1f" rA rCell rPkg (rA.GetActorProcessingLevel) (rA.GetPos X) (rA.GetPos Y) (rA.GetPos Z)
 PrintToConsole "%z" msg
 WriteStringToFile "freeside_schedule.txt" 1 "%z%r" msg
 Player.AuxVarSetFlt "*fs_phase" (ph + 1)
end
"""
MOVE = """ elseif ph == 5
   Player.MoveTo rGate 0 0 15
"""


def generate(root):
    for arm, movement in (("gate", MOVE), ("indoor", "")):
        base = root / arm / "Data/NVSE"
        for path, text in (
            ("Plugins/Scripts/gr_freeside_schedule.txt", START),
            ("user_defined_functions/freeside_schedule.gek", LOOP.replace("@MOVE@", movement)),
        ):
            target = base / path
            target.parent.mkdir(parents=True, exist_ok=True)
            with target.open("x", encoding="ascii", newline="\n") as stream:
                stream.write(text)


if __name__ == "__main__":
    generate(Path.cwd())
