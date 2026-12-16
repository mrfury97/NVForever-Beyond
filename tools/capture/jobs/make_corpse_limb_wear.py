"""Emit an original-game live/corpse head-impact capture job."""
import argparse
import json
from pathlib import Path

TARGET = "02E29D"  # WastelanderAM, FalloutNV.esm
WEAPON = "0E3778"  # WeapNV9mmPistol, FalloutNV.esm


def query(field, body, declarations=""):
    prefix = declarations + "\n" if declarations else ""
    return {"label": field, "field": field, "query": prefix + "Begin Function {}\n" + body + "\nEnd"}


def make_target(label):
    yield query(label + "_spawn", f'''let rBase := GetFormFromMod "FalloutNV.esm" "{TARGET}"
player.SetAngle X 0
player.SetAngle Z 0
player.PlaceAtMe rBase 1 175 0
SetFunctionValue 1''', "ref rBase")
    yield {"frames": 120}
    yield query(label + "_prepare", f'''let rBase := GetFormFromMod "FalloutNV.esm" "{TARGET}"
let rA := GetFirstRef 200 1
while rA
  if rA.GetSourceModIndex == 255 && (rA.GetBaseObject) == rBase && (rA.GetDead) == 0 && (rA.GetDisabled) == 0
    let rT := rA
  endif
  let rA := GetNextRef
loop
if rT
  rT.SetRestrained 1
  rT.RemoveAllItems
  rT.SetAV Health 500
  rT.MoveTo player
  let fSpawnY := (player.GetPos Y) + 175
  rT.SetPos Y fSpawnY
  rT.SetAngle Z 0
  player.AuxVarSetRef "*t108_target" rT
endif
SetFunctionValue (ar_List (GetFormIDString rT) (Player.GetDistance rT))''',
                "ref rA\nref rBase\nref rT\nfloat fSpawnY")
    yield {"frames": 90}


def measure(label):
    return query(label, f'''let rT := player.AuxVarGetRef "*t108_target"
if rT
  let sOut := sv_Construct "T108_LIMB|{label}|target=%z|dead=%g|head_av=%.4f|head_gone=%g|hit_location=%g|hit_limb_damage=%.4f|hit_health_damage=%.4f|cripple=%g|sever=%g|explode=%g" (GetFormIDString rT) (rT.GetDead) (rT.GetAV PerceptionCondition) (rT.IsLimbGone 1 2) (rT.GetHitLocation) (rT.GetHitLimbDamage) (rT.GetHitHealthDamage) (rT.GetHitExtendedFlag 5) (rT.GetHitExtendedFlag 3) (rT.GetHitExtendedFlag 4)
  let sOut := sOut + (sv_Construct "|attacker=%z|weapon=%z" (GetFormIDString (rT.GetHitAttacker)) (GetFormIDString (rT.GetHitWeapon)))
  let sOut := sOut + (sv_Construct "|av_head_torso_larm_rarm_lleg_rleg=%.4f,%.4f,%.4f,%.4f,%.4f,%.4f" (rT.GetAV PerceptionCondition) (rT.GetAV EnduranceCondition) (rT.GetAV LeftAttackCondition) (rT.GetAV RightAttackCondition) (rT.GetAV LeftMobilityCondition) (rT.GetAV RightMobilityCondition))
  let sOut := sOut + (sv_Construct "|gone_head_torso_larm_rarm_lleg_rleg=%g,%g,%g,%g,%g,%g" (rT.IsLimbGone 1 2) (rT.IsLimbGone 0) (rT.IsLimbGone 3 4) (rT.IsLimbGone 5 6) (rT.IsLimbGone 7 9) (rT.IsLimbGone 10 12))
  PrintToConsole "%z" sOut
  SetFunctionValue sOut
  sv_Destruct sOut
endif''', "ref rT\nstring_var sOut")


def fire(label, offset):
    yield query(label + "_dismiss", CLOSE_MESSAGE, "int iMenu")
    yield query(label + "_bone", '''let rT := player.AuxVarGetRef "*t108_target"
if rT
  let aBone := rT.GetNifBlockTranslation "Bip01 Head" 1
  let iSize := ar_Size aBone
  if iSize == 3
    player.AuxVarSetFlt "*t108_bone_x" (aBone[0])
    player.AuxVarSetFlt "*t108_bone_y" (aBone[1])
    player.AuxVarSetFlt "*t108_bone_z" (aBone[2])
  endif
  player.AuxVarSetFlt "*t108_bone_ok" iSize
  SetFunctionValue aBone
endif''', "ref rT\narray_var aBone\nint iSize")
    yield query(label + "_aim", f'''let rT := player.AuxVarGetRef "*t108_target"
if rT
  if (player.AuxVarGetFlt "*t108_bone_ok") == 3
    let fX := (player.AuxVarGetFlt "*t108_bone_x") - (player.GetPos X)
    let fY := (player.AuxVarGetFlt "*t108_bone_y") - (player.GetPos Y)
    let fZ := (player.AuxVarGetFlt "*t108_bone_z") - (player.GetPos Z) - 75 + {offset}
    let fDist := player.GetDistance rT
    let fYaw := dATan2 fX fY
    let fPitch := dATan2 fZ fDist
    let fPitch := 0 - fPitch
    player.SetAngle Z fYaw
    player.SetAngle X fPitch
    SetFunctionValue (ar_List fYaw fPitch fDist)
  endif
endif''', "ref rT\nfloat fX\nfloat fY\nfloat fZ\nfloat fDist\nfloat fYaw\nfloat fPitch")
    yield {"frames": 6}
    yield query(label + "_fire", f'''ref rGun = GetFormFromMod "FalloutNV.esm" "{WEAPON}"
int iMenu = GetActiveMenuMode
int iLimb = GetReticleTargetLimb
if iMenu == 0
  Player.FireWeapon rGun
endif
SetFunctionValue (ar_List iMenu iLimb (Player.GetEquipped rGun) (Player.IsWeaponOut))''')
    yield {"frames": 35}
    yield measure(label)


CLOSE_MESSAGE = '''let iMenu := GetActiveMenuMode
if iMenu != 0
  CloseActiveMenu
  con_CloseAllMenus
endif
SetFunctionValue iMenu'''


def build(low_condition=False):
    close_message = query("menu_before_setup", CLOSE_MESSAGE, "int iMenu")
    steps = [
        *[step for _ in range(8) for step in (close_message, {"frames": 12})],
        query("master_count", "SetFunctionValue (GetNumLoadedMods)"),
        {"console": "tgm"},
        {"console": "player.SetLevel 50"},
        {"console": "player.SetAV Guns 45"},
        {"console": "player.RemovePerk 00094EBA"},
        {"console": f"player.AddItem {WEAPON} 1"},
        {"console": "player.AddItem 0008ED03 50"},
        {"console": f"player.EquipItem {WEAPON}"},
        query("draw_weapon", "player.SetWeaponOut 1\nSetFunctionValue (GetActiveMenuMode)"),
        {"frames": 60},
    ]
    steps.extend(step for _ in range(8) for step in (close_message, {"frames": 12}))
    steps.extend(make_target("live"))
    steps.append(measure("live_before"))
    for i, offset in enumerate((0, 12, 24), 1):
        steps.extend(fire(f"live_{i:02d}", offset))
    steps.append(query("remove_live_control", '''let rT := player.AuxVarGetRef "*t108_target"
if rT
  rT.Disable
  rT.MarkForDelete
endif
SetFunctionValue 1''', "ref rT"))
    steps.extend(make_target("corpse"))
    steps.append(query("make_corpse_without_weapon", '''let rT := player.AuxVarGetRef "*t108_target"
if rT
  rT.Kill
  SetFunctionValue 1
endif''', "ref rT"))
    steps.append({"frames": 120})
    if low_condition:
        steps.append(query("prepare_low_condition", '''let rT := player.AuxVarGetRef "*t108_target"
if rT && rT.GetDead
  rT.DamageAV PerceptionCondition 95
  rT.DamageAV EnduranceCondition 95
  rT.DamageAV LeftAttackCondition 95
  rT.DamageAV RightAttackCondition 95
  rT.DamageAV LeftMobilityCondition 95
  rT.DamageAV RightMobilityCondition 95
endif
SetFunctionValue 1''', "ref rT"))
        steps.append({"frames": 12})
    steps.append(measure("corpse_before"))
    for i, offset in enumerate((0, -7, 7, 0, -12, 12), 1):
        steps.extend(fire(f"corpse_{i:02d}", offset))
    return {
        "format": "fnv.capture.steps/1",
        "name": "t108_corpse_limb_low" if low_condition else "t108_corpse_limb",
        "title": "Try controlled head impacts with a stock 9mm pistol on a live actor and a staged intact corpse",
        "start": "Fresh original Fallout: New Vegas with no gameplay plugins, in an open vanilla cell.",
        "steps": steps,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--low-condition", action="store_true")
    args = parser.parse_args()
    args.out.write_text(json.dumps(build(args.low_condition), indent=2) + "\n", encoding="utf8")


if __name__ == "__main__":
    main()
