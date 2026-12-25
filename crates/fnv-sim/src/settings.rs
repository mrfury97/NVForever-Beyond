//! Game settings (GMST): named engine constants authored in the plugins.
//!
//! GMST DATA is a union decided by the first letter of the Editor ID: `f` → f32,
//! `i` → i32, `s` → NUL-terminated string [documented: xEdit wbDefinitionsFNV.pas GMST;
//! observed: all 459 `f` and 61 `i` settings in the masters are 4 bytes]. The schema
//! keeps DATA as bytes (schema v1 has no unions) and this module interprets them.

use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(untagged)]
pub enum Setting {
    Float(f32),
    Int(i32),
    Str(String),
    /// A prefix or size the rule above does not cover (reported by the loader).
    Raw(Vec<u8>),
}

/// Built-in engine-default GMSTs that may be absent from loaded ESM/ESP records while
/// still readable and mutable at run time (`SetGameSetting`/`setgs`, `con_SetGameSetting`,
/// `GetNumericGameSetting`, `SetNumericGameSetting`, `ModNumericGameSetting`,
/// `GetGameSetting`) [docs/spec-notes/builtin-gmst-defaults.md].
///
/// Precedence in [`crate::World`]: live session override (`setting_changes`) > load-order
/// `GMST` record (`FormStore::settings`) > this table [design].
pub const BUILTIN_DEFAULTS: &[(&str, Setting)] = &[
    // [documented: https://geckwiki.com/index.php?title=FCombatEnvironmentBloodChance,
    // "Default = 0.7500"; docs/spec-notes/impact-decals.md §4a].
    ("fCombatEnvironmentBloodChance", Setting::Float(0.75)),
    // [documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings,
    // "iDismemberBloodDecalCount, 10.000000"].
    ("iDismemberBloodDecalCount", Setting::Int(10)),
    // [documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings,
    // "fGunWobbleChaseDriftTime, 0.750000"].
    ("fGunWobbleChaseDriftTime", Setting::Float(0.75)),
    // [documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings,
    // "fIronSightsFOVTimeChange, 0.250000"].
    ("fIronSightsFOVTimeChange", Setting::Float(0.25)),
    // [documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings,
    // "fCharacterDefaultTurningSpeed, 90.000000"; setting name also on
    // https://geckwiki.com/index.php?title=Settings, docs/spec-notes/actors.md §8.9].
    ("FCharacterDefaultTurningSpeed", Setting::Float(90.0)),
    // [documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings,
    // "iAntiCheatDuration, 60.000000"].
    ("iAntiCheatDuration", Setting::Int(60)),
    // [documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings,
    // "fSeenDataUpdateRadius, 1024.000000"].
    ("fSeenDataUpdateRadius", Setting::Float(1024.0)),
    // [design: matches nvf_play::flashlight::HOLD_SECONDS (1.0s) so unmodded vanilla hold
    // stays 1.0s while plugin/mod/INI overrides of fPlayerPipBoyLightTimer still apply].
    ("fPlayerPipBoyLightTimer", Setting::Float(1.0)),
    // [documented: GECK Complete List of GameSettings / Unused Game Settings]
    // Sandbox defaults, including those that may be absent from a plugin.
    ("fSandboxDurationBase", Setting::Float(10.0)),
    ("fSandboxDurationRangeMult", Setting::Float(0.25)),
    ("fSandboxDurationMultEating", Setting::Float(0.75)),
    ("fSandboxDurationMultFurniture", Setting::Float(3.0)),
    ("fSandboxDurationMultIdleMarker", Setting::Float(1.5)),
    ("fSandboxDurationMultWandering", Setting::Float(0.5)),
    ("iMinSandboxRescanSeconds", Setting::Int(3)),
    ("iMaxSandboxRescanSeconds", Setting::Int(6)),
    // [documented: GECK Complete List of GameSettings, as cited in #5552] Sandbox energy
    // defaults; what each means is [hypothesis] (docs/spec-notes/sandbox-game-settings.md).
    ("fAIEnergyLevelBase", Setting::Float(0.0)),
    ("fSandboxEnergyMult", Setting::Float(0.05)),
    ("fSandboxEnergyMultEating", Setting::Float(-0.05)),
    ("fSandboxEnergyMultFurniture", Setting::Float(-0.10)),
    ("fSandboxEnergyMultIdleMarker", Setting::Float(0.05)),
    ("fSandboxEnergyMultWandering", Setting::Float(0.20)),
    // Weapon condition jam curve slots 5..10 (slots 1..4 are in FalloutNV.esm,
    // docs/spec-notes/combat-rules.md §17; 4 fWeaponConditionJam1..4 and 0
    // fWeaponConditionJam5..10 / fWeaponConditionReloadJam1..10 GMST records
    // [observed: 2026-12-07, fnvtool esm inventory FalloutNV.esm]). These 16
    // defaults were not live-probed in the running original [hypothesis].
    // [documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings,
    // "fWeaponConditionJam5, 0.000000"].
    ("fWeaponConditionJam5", Setting::Float(0.0)),
    // [documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings,
    // "fWeaponConditionJam6, 0.000000"].
    ("fWeaponConditionJam6", Setting::Float(0.0)),
    // [documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings,
    // "fWeaponConditionJam7, 0.000000"].
    ("fWeaponConditionJam7", Setting::Float(0.0)),
    // [documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings,
    // "fWeaponConditionJam8, 0.000000"].
    ("fWeaponConditionJam8", Setting::Float(0.0)),
    // [documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings,
    // "fWeaponConditionJam9, 0.000000"].
    ("fWeaponConditionJam9", Setting::Float(0.0)),
    // [documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings,
    // "fWeaponConditionJam10, 0.000000"].
    ("fWeaponConditionJam10", Setting::Float(0.0)),
    // [documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings,
    // "fWeaponConditionReloadJam1, 1.000000"].
    ("fWeaponConditionReloadJam1", Setting::Float(1.0)),
    // [documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings,
    // "fWeaponConditionReloadJam2, 0.750000"].
    ("fWeaponConditionReloadJam2", Setting::Float(0.75)),
    // [documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings,
    // "fWeaponConditionReloadJam3, 0.500000"].
    ("fWeaponConditionReloadJam3", Setting::Float(0.5)),
    // [documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings,
    // "fWeaponConditionReloadJam4, 0.250000"].
    ("fWeaponConditionReloadJam4", Setting::Float(0.25)),
    // [documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings,
    // "fWeaponConditionReloadJam5, 0.100000"].
    ("fWeaponConditionReloadJam5", Setting::Float(0.1)),
    // [documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings,
    // "fWeaponConditionReloadJam6, 0.000000"].
    ("fWeaponConditionReloadJam6", Setting::Float(0.0)),
    // [documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings,
    // "fWeaponConditionReloadJam7, 0.000000"].
    ("fWeaponConditionReloadJam7", Setting::Float(0.0)),
    // [documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings,
    // "fWeaponConditionReloadJam8, 0.000000"].
    ("fWeaponConditionReloadJam8", Setting::Float(0.0)),
    // [documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings,
    // "fWeaponConditionReloadJam9, 0.000000"].
    ("fWeaponConditionReloadJam9", Setting::Float(0.0)),
    // [documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings,
    // "fWeaponConditionReloadJam10, 0.000000"].
    ("fWeaponConditionReloadJam10", Setting::Float(0.0)),
    // Activation, combat search, stealth, and weapon sound defaults absent from
    // FalloutNV.esm (all 11 absent while the 11 other fSneak* GMSTs are present
    // [observed: 2026-12-07, fnvtool esm inventory FalloutNV.esm]). These 11
    // defaults were not live-probed in the running original [hypothesis].
    // [documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings,
    // "iActivatePickLength, 150.000000"].
    ("iActivatePickLength", Setting::Int(150)),
    // [documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings,
    // "fCombatSearchSightRadius, 1536.000000"].
    ("fCombatSearchSightRadius", Setting::Float(1536.0)),
    // [documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings,
    // "fDetectionSneakLightMod, 0.000000"].
    ("fDetectionSneakLightMod", Setting::Float(0.0)),
    // [documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings,
    // "fSneakAlertMod, 0.200000"].
    ("fSneakAlertMod", Setting::Float(0.2)),
    // [documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings,
    // "fSneakLightMoveMult, 0.010000"].
    ("fSneakLightMoveMult", Setting::Float(0.01)),
    // [documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings,
    // "fSneakLightRunMult, 0.200000"].
    ("fSneakLightRunMult", Setting::Float(0.2)),
    // [documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings,
    // "fSneakLostMin, -20.000000"].
    ("fSneakLostMin", Setting::Float(-20.0)),
    // [documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings,
    // "fSneakSleepBonus, -0.200000"].
    ("fSneakSleepBonus", Setting::Float(-0.2)),
    // [documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings,
    // "fSneakSoundsMult, 1.600000"].
    ("fSneakSoundsMult", Setting::Float(1.6)),
    // [documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings,
    // "iSoundLevelLoud, 100.000000"].
    ("iSoundLevelLoud", Setting::Int(100)),
    // [documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings,
    // "iSoundLevelNormal, 50.000000"].
    ("iSoundLevelNormal", Setting::Int(50)),
    // Terminal hacking word-count bounds omitted from FalloutNV.esm (0
    // iHackingMinWords / iHackingMaxWords GMST records [observed: 2026-12-07,
    // fnvtool esm inventory FalloutNV.esm]). These 2 defaults were not
    // live-probed in the running original [hypothesis].
    // [documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings,
    // "iHackingMinWords, 5.000000"].
    ("iHackingMinWords", Setting::Int(5)),
    // [documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings,
    // "iHackingMaxWords, 20.000000"].
    ("iHackingMaxWords", Setting::Int(20)),
    // The XP the second level needs: FalloutNV.esm has no iXPBase GMST [observed:
    // docs/spec-notes/experience.md §3], yet the original reads 200 and takes
    // `SetNumericGameSetting "iXPBase" 1000` (SetLevel 6 then sets XP 6500)
    // [observed: observer batch o37 on #6977;
    // documented: GECK wiki Experience Settings, default 200].
    ("iXPBase", Setting::Int(200)),
    // The weekdays merchants restock on (0 Sunday): no master defines either
    // [observed: 2026-12-09, no such string in the six FalloutNV masters]; Ringo's box
    // restocked on days 0 and 3 modulo 7 [observed: docs/spec-notes/simulation.md §3]
    // (#7070).
    // [documented: GECK wiki Merchant Restocking, "iMerchantRespawnDay1 ... Default = 0"].
    ("iMerchantRespawnDay1", Setting::Int(0)),
    // [documented: GECK wiki Merchant Restocking, "iMerchantRespawnDay2 ... Default = 3"].
    ("iMerchantRespawnDay2", Setting::Int(3)),
    // Stealth, detection and combat-search defaults absent from FalloutNV.esm (#7030
    // reports all 16 absent while the other fSneak* GMSTs are present). Values [observed:
    // issue #7030 probe w7_s1_01_gmst_defaults, ORIG line, Fallout: New Vegas 1.4.0.525,
    // reporter jojokengly, 2026-12-13] and the same as the Rust fallbacks in
    // crates/fnv-game detection.rs / awareness.rs, which the engine reads through
    // World::setting_f32; the probe itself is not committed, so these are not re-runnable
    // here [hypothesis].
    ("fSneakDistanceAttenuationExponent", Setting::Float(2.0)),
    ("fDetectionNightEyeBonus", Setting::Float(3.0)),
    ("fSneakPerceptionSkillMin", Setting::Float(10.0)),
    ("fSneakPerceptionSkillMax", Setting::Float(90.0)),
    ("fSneakCombatMod", Setting::Float(-0.4)),
    ("iSneakLevelBonus", Setting::Int(5)),
    ("iSneakStartBonus", Setting::Int(50)),
    ("iSneakStartBonusLevelPenatly", Setting::Int(10)),
    ("iMediumArmorStealthPenalty", Setting::Int(10)),
    ("iHeavyArmorStealthPenalty", Setting::Int(20)),
    ("fSneakNoticedMin", Setting::Float(-20.0)),
    ("fCombatDetectionLostTime", Setting::Float(15.0)),
    ("fCombatTargetLostRemoveTime", Setting::Float(30.0)),
    ("fCombatSearchTargetHiddenRemoveTime", Setting::Float(10.0)),
    ("fCombatSearchTargetHiddenMaxTime", Setting::Float(20.0)),
    ("fDetectionEventExpireTime", Setting::Float(10.0)),
    // How near a hostile actor refuses Wait, Sleep and fast travel, outdoors and indoors
    // (docs/spec-notes/wait-menu.md §9 rule 5; #8957). No master has a record for either.
    // [documented: https://geckwiki.com/index.php?title=Complete_List_of_GameSettings,
    // "fHostileActorExteriorDistance, 3000.000000" / "fHostileActorInteriorDistance,
    // 2000.000000"; observed: probe w6d10_45, GetNumericGameSetting in the running game
    // at GSDocMitchellHouse, Fallout: New Vegas 1.4.0.525, 2026-11-25, `hosE=3000`,
    // `hosI=2000` (docs/spec-notes/builtin-gmst-defaults.md, Wave 6D-10)].
    ("fHostileActorExteriorDistance", Setting::Float(3000.0)),
    ("fHostileActorInteriorDistance", Setting::Float(2000.0)),
];

/// Look up a built-in engine-default GMST by Editor ID (ASCII case-insensitive).
pub fn builtin_default(edid: &str) -> Option<&'static Setting> {
    static BUILTIN_STRING_DEFAULTS: std::sync::LazyLock<Vec<(&'static str, Setting)>> = std::sync::LazyLock::new(|| {
        vec![
            // English Pip-Boy level label. The English masters omit its GMST
            // [observed: docs/spec-notes/pipboy.md].
            ("sLevelAbbrev", Setting::Str("Level".into())),
            // Pause menu button label [observed: on-screen text in running FalloutNV.exe
            // 1.4.0.525, 2026-12-08, GSDocMitchellHouse, pure-vanilla FalloutNV.esm + BSAs,
            // 1280x720 windowed, isolated staging copy, zero GetStringSetting/memory reads];
            // EditorID mapping [hypothesis].
            ("sHelp", Setting::Str("Help".into())),
            // Crosshair prompt action word on NPC [observed: on-screen text in running
            // FalloutNV.exe 1.4.0.525, 2026-12-08, GSDocMitchellHouse, pure-vanilla
            // FalloutNV.esm + BSAs, 1280x720 windowed, isolated staging copy, zero
            // GetStringSetting/memory reads]; EditorID mapping [hypothesis].
            ("sTargetTypeTalk", Setting::Str("Talk".into())),
            // Crosshair prompt action word on door [observed: on-screen text in running
            // FalloutNV.exe 1.4.0.525, 2026-12-08, GSDocMitchellHouse, pure-vanilla
            // FalloutNV.esm + BSAs, 1280x720 windowed, isolated staging copy, zero
            // GetStringSetting/memory reads]; EditorID mapping [hypothesis].
            ("sTargetTypeOpen", Setting::Str("Open".into())),
            // Crosshair prompt action word on world object [observed: on-screen text in
            // running FalloutNV.exe 1.4.0.525, 2026-12-08, GSDocMitchellHouse, pure-vanilla
            // FalloutNV.esm + BSAs, 1280x720 windowed, isolated staging copy, zero
            // GetStringSetting/memory reads]; EditorID mapping [hypothesis].
            ("sTargetTypeActivate", Setting::Str("Activate".into())),
            // Crouch HUD indicator when hidden [observed: on-screen text in running
            // FalloutNV.exe 1.4.0.525, 2026-12-08, GSDocMitchellHouse, pure-vanilla
            // FalloutNV.esm + BSAs, 1280x720 windowed, isolated staging copy, zero
            // GetStringSetting/memory reads]; EditorID mapping [hypothesis].
            ("sSneakHidden", Setting::Str("[HIDDEN]".into())),
            // Crouch HUD indicator when seen [observed: on-screen text in running
            // FalloutNV.exe 1.4.0.525, 2026-12-08, GSDocMitchellHouse, pure-vanilla
            // FalloutNV.esm + BSAs, 1280x720 windowed, isolated staging copy, zero
            // GetStringSetting/memory reads]; EditorID mapping [hypothesis].
            ("sSneakDetected", Setting::Str("[DETECTED]".into())),
        ]
    });

    BUILTIN_DEFAULTS
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(edid))
        .map(|(_, value)| value)
        .or_else(|| {
            BUILTIN_STRING_DEFAULTS
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case(edid))
                .map(|(_, value)| value)
        })
}

impl Setting {
    /// Interpret DATA bytes for a setting with this Editor ID.
    pub fn from_bytes(edid: &str, data: &[u8]) -> Setting {
        match (edid.as_bytes().first().map(u8::to_ascii_lowercase), data.len()) {
            (Some(b'f'), 4) => Setting::Float(f32::from_le_bytes(data.try_into().expect("4 bytes"))),
            (Some(b'i'), 4) => Setting::Int(i32::from_le_bytes(data.try_into().expect("4 bytes"))),
            (Some(b's'), _) => Setting::Str(fnv_util::text::decode_z(data)),
            _ => Setting::Raw(data.to_vec()),
        }
    }

    pub fn as_f32(&self) -> Option<f32> {
        match *self {
            Setting::Float(v) => Some(v),
            Setting::Int(v) => Some(v as f32),
            _ => None,
        }
    }
}

/// Parse the lower-case hex the schema decoder prints for `bytes` fields.
pub fn unhex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn union_by_prefix() {
        assert_eq!(Setting::from_bytes("fAVDCarryWeightsBase", &150f32.to_le_bytes()), Setting::Float(150.0));
        assert_eq!(Setting::from_bytes("FCharacterDefaultTurningSpeed", &90f32.to_le_bytes()), Setting::Float(90.0));
        assert_eq!(Setting::from_bytes("iLevelCap", &30i32.to_le_bytes()), Setting::Int(30));
        assert_eq!(Setting::from_bytes("IAntiCheatDuration", &60i32.to_le_bytes()), Setting::Int(60));
        assert_eq!(Setting::from_bytes("sOk", b"Ok\0"), Setting::Str("Ok".into()));
        assert_eq!(Setting::from_bytes("SOk", b"Ok\0"), Setting::Str("Ok".into()));
        assert_eq!(Setting::from_bytes("bX", &[1]), Setting::Raw(vec![1]));
        assert_eq!(Setting::from_bytes("fShort", &[0, 0]), Setting::Raw(vec![0, 0]));
        assert_eq!(unhex("00001643"), Some(vec![0, 0, 0x16, 0x43]));
        assert_eq!(unhex("0"), None);
        assert_eq!(unhex("zz"), None);
        assert_eq!(Setting::Int(3).as_f32(), Some(3.0));
    }

    #[test]
    fn builtin_defaults_match_prefixes_and_ignore_case() {
        let mut seen = std::collections::HashSet::new();
        for (name, value) in BUILTIN_DEFAULTS {
            assert!(seen.insert(name.to_ascii_lowercase()), "duplicate builtin GMST {name}");
            match (name.as_bytes()[0].to_ascii_lowercase(), value) {
                (b'f', Setting::Float(_)) | (b'i', Setting::Int(_)) | (b's', Setting::Str(_)) => {}
                _ => panic!("prefix mismatch for {name}: {value:?}"),
            }
            assert_eq!(builtin_default(name), Some(value));
            assert_eq!(builtin_default(&name.to_ascii_lowercase()), Some(value));
            assert_eq!(builtin_default(&name.to_ascii_uppercase()), Some(value));
        }
        assert_eq!(builtin_default("fCombatEnvironmentBloodChance"), Some(&Setting::Float(0.75)));
        assert_eq!(builtin_default("iDismemberBloodDecalCount"), Some(&Setting::Int(10)));
        assert_eq!(builtin_default("fGunWobbleChaseDriftTime"), Some(&Setting::Float(0.75)));
        assert_eq!(builtin_default("fIronSightsFOVTimeChange"), Some(&Setting::Float(0.25)));
        assert_eq!(builtin_default("fKnockbackForceMax"), None);
        assert_eq!(builtin_default("FCharacterDefaultTurningSpeed"), Some(&Setting::Float(90.0)));
        assert_eq!(builtin_default("fCharacterDefaultTurningSpeed"), Some(&Setting::Float(90.0)));
        assert_eq!(builtin_default("iAntiCheatDuration"), Some(&Setting::Int(60)));
        assert_eq!(builtin_default("fSeenDataUpdateRadius"), Some(&Setting::Float(1024.0)));
        assert_eq!(builtin_default("fHostileActorExteriorDistance"), Some(&Setting::Float(3000.0)));
        assert_eq!(builtin_default("fhostileactorinteriordistance"), Some(&Setting::Float(2000.0)));
        assert_eq!(builtin_default("fWeaponConditionJam5"), Some(&Setting::Float(0.0)));
        assert_eq!(builtin_default("fweaponconditionjam6"), Some(&Setting::Float(0.0)));
        assert_eq!(builtin_default("FWEAPONCONDITIONJAM7"), Some(&Setting::Float(0.0)));
        assert_eq!(builtin_default("fWeaponConditionJam8"), Some(&Setting::Float(0.0)));
        assert_eq!(builtin_default("fWeaponConditionJam9"), Some(&Setting::Float(0.0)));
        assert_eq!(builtin_default("fWeaponConditionJam10"), Some(&Setting::Float(0.0)));
        assert_eq!(builtin_default("fWeaponConditionReloadJam1"), Some(&Setting::Float(1.0)));
        assert_eq!(builtin_default("fweaponconditionreloadjam2"), Some(&Setting::Float(0.75)));
        assert_eq!(builtin_default("FWEAPONCONDITIONRELOADJAM3"), Some(&Setting::Float(0.5)));
        assert_eq!(builtin_default("fWeaponConditionReloadJam4"), Some(&Setting::Float(0.25)));
        assert_eq!(builtin_default("fWeaponConditionReloadJam5"), Some(&Setting::Float(0.1)));
        assert_eq!(builtin_default("fWeaponConditionReloadJam6"), Some(&Setting::Float(0.0)));
        assert_eq!(builtin_default("fweaponconditionreloadjam7"), Some(&Setting::Float(0.0)));
        assert_eq!(builtin_default("FWEAPONCONDITIONRELOADJAM8"), Some(&Setting::Float(0.0)));
        assert_eq!(builtin_default("fWeaponConditionReloadJam9"), Some(&Setting::Float(0.0)));
        assert_eq!(builtin_default("fWeaponConditionReloadJam10"), Some(&Setting::Float(0.0)));
        assert_eq!(builtin_default("iActivatePickLength"), Some(&Setting::Int(150)));
        assert_eq!(builtin_default("iactivatepicklength"), Some(&Setting::Int(150)));
        assert_eq!(builtin_default("fCombatSearchSightRadius"), Some(&Setting::Float(1536.0)));
        assert_eq!(builtin_default("fDetectionSneakLightMod"), Some(&Setting::Float(0.0)));
        assert_eq!(builtin_default("fSneakAlertMod"), Some(&Setting::Float(0.2)));
        assert_eq!(builtin_default("fSneakLightMoveMult"), Some(&Setting::Float(0.01)));
        assert_eq!(builtin_default("fSneakLightRunMult"), Some(&Setting::Float(0.2)));
        assert_eq!(builtin_default("fSneakLostMin"), Some(&Setting::Float(-20.0)));
        assert_eq!(builtin_default("fSneakSleepBonus"), Some(&Setting::Float(-0.2)));
        assert_eq!(builtin_default("fSneakSoundsMult"), Some(&Setting::Float(1.6)));
        assert_eq!(builtin_default("iSoundLevelLoud"), Some(&Setting::Int(100)));
        assert_eq!(builtin_default("isoundlevelnormal"), Some(&Setting::Int(50)));
        assert_eq!(builtin_default("iHackingMinWords"), Some(&Setting::Int(5)));
        assert_eq!(builtin_default("ihackingminwords"), Some(&Setting::Int(5)));
        assert_eq!(builtin_default("IHACKINGMINWORDS"), Some(&Setting::Int(5)));
        assert_eq!(builtin_default("iHackingMaxWords"), Some(&Setting::Int(20)));
        assert_eq!(builtin_default("ihackingmaxwords"), Some(&Setting::Int(20)));
        assert_eq!(builtin_default("IHACKINGMAXWORDS"), Some(&Setting::Int(20)));
        assert_eq!(builtin_default("sLevelAbbrev"), Some(&Setting::Str("Level".into())));
        // #7030: the 16 built-in stealth / detection / combat-search defaults the running
        // game reports and FalloutNV.esm omits as GMST records.
        assert_eq!(builtin_default("fSneakDistanceAttenuationExponent"), Some(&Setting::Float(2.0)));
        assert_eq!(builtin_default("fDetectionNightEyeBonus"), Some(&Setting::Float(3.0)));
        assert_eq!(builtin_default("fSneakPerceptionSkillMin"), Some(&Setting::Float(10.0)));
        assert_eq!(builtin_default("fSneakPerceptionSkillMax"), Some(&Setting::Float(90.0)));
        assert_eq!(builtin_default("fSneakCombatMod"), Some(&Setting::Float(-0.4)));
        assert_eq!(builtin_default("iSneakLevelBonus"), Some(&Setting::Int(5)));
        assert_eq!(builtin_default("iSneakStartBonus"), Some(&Setting::Int(50)));
        assert_eq!(builtin_default("iSneakStartBonusLevelPenatly"), Some(&Setting::Int(10)));
        assert_eq!(builtin_default("iMediumArmorStealthPenalty"), Some(&Setting::Int(10)));
        assert_eq!(builtin_default("iHeavyArmorStealthPenalty"), Some(&Setting::Int(20)));
        assert_eq!(builtin_default("fSneakNoticedMin"), Some(&Setting::Float(-20.0)));
        assert_eq!(builtin_default("fCombatDetectionLostTime"), Some(&Setting::Float(15.0)));
        assert_eq!(builtin_default("fCombatTargetLostRemoveTime"), Some(&Setting::Float(30.0)));
        assert_eq!(builtin_default("fCombatSearchTargetHiddenRemoveTime"), Some(&Setting::Float(10.0)));
        assert_eq!(builtin_default("fCombatSearchTargetHiddenMaxTime"), Some(&Setting::Float(20.0)));
        assert_eq!(builtin_default("fDetectionEventExpireTime"), Some(&Setting::Float(10.0)));
        assert_eq!(builtin_default("uSyntheticUnknownSetting"), None);
        assert_eq!(builtin_default("fOwnedUnknownSetting"), None);
    }

    #[test]
    fn weapon_condition_jam_defaults_yield_to_plugin_overrides() {
        let mut forms = crate::FormStore::default();
        let refs = crate::RefTable::default();
        let world = crate::World::new(&forms, &refs, crate::SimConfig::default());
        for slot in 5..=10 {
            let name = format!("fWeaponConditionJam{slot}");
            assert_eq!(world.setting_value(&name), Some(&Setting::Float(0.0)));
            assert_eq!(world.setting_value(&name.to_ascii_lowercase()), Some(&Setting::Float(0.0)));
            assert_eq!(world.setting_value(&name.to_ascii_uppercase()), Some(&Setting::Float(0.0)));
        }

        forms.settings.insert("fweaponconditionjam5".into(), Setting::Float(0.15));
        let overridden = crate::World::new(&forms, &refs, crate::SimConfig::default());
        assert_eq!(overridden.setting_value("fWeaponConditionJam5"), Some(&Setting::Float(0.15)));
        assert_eq!(overridden.setting_value("fweaponconditionjam5"), Some(&Setting::Float(0.15)));
        assert_eq!(overridden.setting_value("fWeaponConditionJam6"), Some(&Setting::Float(0.0)));
    }

    #[test]
    fn weapon_condition_reload_jam_defaults_yield_to_plugin_overrides() {
        let mut forms = crate::FormStore::default();
        let refs = crate::RefTable::default();
        let world = crate::World::new(&forms, &refs, crate::SimConfig::default());
        let expected = [
            (1, 1.0),
            (2, 0.75),
            (3, 0.5),
            (4, 0.25),
            (5, 0.1),
            (6, 0.0),
            (7, 0.0),
            (8, 0.0),
            (9, 0.0),
            (10, 0.0),
        ];
        for (slot, val) in expected {
            let name = format!("fWeaponConditionReloadJam{slot}");
            assert_eq!(world.setting_value(&name), Some(&Setting::Float(val)));
            assert_eq!(world.setting_value(&name.to_ascii_lowercase()), Some(&Setting::Float(val)));
            assert_eq!(world.setting_value(&name.to_ascii_uppercase()), Some(&Setting::Float(val)));
        }

        forms.settings.insert("fweaponconditionreloadjam1".into(), Setting::Float(0.8));
        forms.settings.insert("fweaponconditionreloadjam6".into(), Setting::Float(0.05));
        let overridden = crate::World::new(&forms, &refs, crate::SimConfig::default());
        assert_eq!(overridden.setting_value("fWeaponConditionReloadJam1"), Some(&Setting::Float(0.8)));
        assert_eq!(overridden.setting_value("fWeaponConditionReloadJam6"), Some(&Setting::Float(0.05)));
        assert_eq!(overridden.setting_value("fWeaponConditionReloadJam7"), Some(&Setting::Float(0.0)));
    }

    #[test]
    fn stealth_and_activation_defaults_resolve_via_world_and_yield_to_plugin_overrides() {
        let mut forms = crate::FormStore::default();
        let refs = crate::RefTable::default();
        let world = crate::World::new(&forms, &refs, crate::SimConfig::default());
        assert_eq!(world.setting_value("iActivatePickLength"), Some(&Setting::Int(150)));
        assert_eq!(world.setting_value("iactivatepicklength"), Some(&Setting::Int(150)));
        assert_eq!(world.setting_value("fCombatSearchSightRadius"), Some(&Setting::Float(1536.0)));
        assert_eq!(world.setting_value("fDetectionSneakLightMod"), Some(&Setting::Float(0.0)));
        assert_eq!(world.setting_value("fSneakAlertMod"), Some(&Setting::Float(0.2)));
        assert_eq!(world.setting_value("fSneakLightMoveMult"), Some(&Setting::Float(0.01)));
        assert_eq!(world.setting_value("fSneakLightRunMult"), Some(&Setting::Float(0.2)));
        assert_eq!(world.setting_value("fSneakLostMin"), Some(&Setting::Float(-20.0)));
        assert_eq!(world.setting_value("fSneakSleepBonus"), Some(&Setting::Float(-0.2)));
        assert_eq!(world.setting_value("fSneakSoundsMult"), Some(&Setting::Float(1.6)));
        assert_eq!(world.setting_value("iSoundLevelLoud"), Some(&Setting::Int(100)));
        assert_eq!(world.setting_value("iSoundLevelNormal"), Some(&Setting::Int(50)));

        forms.settings.insert("iactivatepicklength".into(), Setting::Int(200));
        forms.settings.insert("fsneaksoundsmult".into(), Setting::Float(2.5));
        forms.settings.insert("isoundlevelnormal".into(), Setting::Int(65));
        let overridden = crate::World::new(&forms, &refs, crate::SimConfig::default());
        assert_eq!(overridden.setting_value("iActivatePickLength"), Some(&Setting::Int(200)));
        assert_eq!(overridden.setting_value("fSneakSoundsMult"), Some(&Setting::Float(2.5)));
        assert_eq!(overridden.setting_value("iSoundLevelNormal"), Some(&Setting::Int(65)));
        // Unoverridden siblings continue to resolve from BUILTIN_DEFAULTS.
        assert_eq!(overridden.setting_value("iSoundLevelLoud"), Some(&Setting::Int(100)));
    }

    #[test]
    fn hacking_word_defaults_yield_to_plugin_overrides() {
        let mut forms = crate::FormStore::default();
        let refs = crate::RefTable::default();
        let world = crate::World::new(&forms, &refs, crate::SimConfig::default());
        assert_eq!(world.setting_value("iHackingMinWords"), Some(&Setting::Int(5)));
        assert_eq!(world.setting_value("ihackingminwords"), Some(&Setting::Int(5)));
        assert_eq!(world.setting_value("iHackingMaxWords"), Some(&Setting::Int(20)));
        assert_eq!(world.setting_value("IHACKINGMAXWORDS"), Some(&Setting::Int(20)));

        forms.settings.insert("ihackingminwords".into(), Setting::Int(3));
        forms.settings.insert("ihackingmaxwords".into(), Setting::Int(12));
        let overridden = crate::World::new(&forms, &refs, crate::SimConfig::default());
        assert_eq!(overridden.setting_value("iHackingMinWords"), Some(&Setting::Int(3)));
        assert_eq!(overridden.setting_value("ihackingminwords"), Some(&Setting::Int(3)));
        assert_eq!(overridden.setting_value("iHackingMaxWords"), Some(&Setting::Int(12)));
        assert_eq!(overridden.setting_value("IHACKINGMAXWORDS"), Some(&Setting::Int(12)));
    }

    #[test]
    fn apply_setting_override_accepts_builtin_defaults_and_enforces_kind() {
        let mut forms = crate::FormStore::default();
        assert!(!forms.apply_setting_override("sLevelAbbrev", Setting::Int(1)));
        assert!(!forms.apply_setting_override("sLevelAbbrev", Setting::Float(1.0)));
        assert!(forms.apply_setting_override("sLevelAbbrev", Setting::Str("Lvl".into())));
        assert_eq!(forms.settings.get("slevelabbrev"), Some(&Setting::Str("Lvl".into())));

        assert!(!forms.apply_setting_override("iAntiCheatDuration", Setting::Float(30.0)));
        assert!(forms.apply_setting_override("iAntiCheatDuration", Setting::Int(30)));
        assert_eq!(forms.settings.get("ianticheatduration"), Some(&Setting::Int(30)));

        assert!(!forms.apply_setting_override("fOwnedUnknownSetting", Setting::Float(1.0)));
        assert!(!forms.settings.contains_key("fownedunknownsetting"));
    }

    #[test]
    fn plugin_gmst_record_overrides_builtin_default() {
        let mut forms = crate::FormStore::default();
        forms.settings.insert("slevelabbrev".into(), Setting::Str("LVL".into()));
        let refs = crate::RefTable::default();
        let world = crate::World::new(&forms, &refs, crate::SimConfig::default());
        assert_eq!(world.setting_value("sLevelAbbrev"), Some(&Setting::Str("LVL".into())));
        assert_eq!(world.setting_value("iAntiCheatDuration"), Some(&Setting::Int(60)));
    }

    #[test]
    fn onscreen_string_gmst_defaults_resolve_and_yield_to_plugin_and_session_overrides() {
        let expected = [
            ("sHelp", "Help"),
            ("sTargetTypeTalk", "Talk"),
            ("sTargetTypeOpen", "Open"),
            ("sTargetTypeActivate", "Activate"),
            ("sSneakHidden", "[HIDDEN]"),
            ("sSneakDetected", "[DETECTED]"),
        ];
        let mut forms = crate::FormStore::default();
        let refs = crate::RefTable::default();
        let mut world = crate::World::new(&forms, &refs, crate::SimConfig::default());
        for (name, val) in expected {
            assert_eq!(world.setting_value(name), Some(&Setting::Str(val.into())));
            assert_eq!(world.setting_value(&name.to_ascii_lowercase()), Some(&Setting::Str(val.into())));
            assert_eq!(world.setting_value(&name.to_ascii_uppercase()), Some(&Setting::Str(val.into())));
        }
        // Un-screenshotted sibling string GMSTs remain unseeded.
        for absent in ["sTargetTypeTake", "sTargetTypeDrink", "sTargetTypeCrown", "sSneakCaution", "sSneakDanger"] {
            assert_eq!(world.setting_value(absent), None, "{absent} must stay unseeded");
        }
        // Runtime session override (`change_setting`) wins over built-in default.
        world.change_setting("sHelp", Setting::Str("Guide".into())).unwrap();
        assert_eq!(world.setting_value("sHelp"), Some(&Setting::Str("Guide".into())));
        // Wrong-kind override is rejected.
        assert!(!forms.apply_setting_override("sTargetTypeOpen", Setting::Int(1)));
        // Plugin-authored GMST record wins over built-in default (including empty string).
        forms.settings.insert("stargettypetalk".into(), Setting::Str("Converse".into()));
        forms.settings.insert("ssneakhidden".into(), Setting::Str(String::new()));
        let overridden = crate::World::new(&forms, &refs, crate::SimConfig::default());
        assert_eq!(overridden.setting_value("sTargetTypeTalk"), Some(&Setting::Str("Converse".into())));
        assert_eq!(overridden.setting_value("sSneakHidden"), Some(&Setting::Str(String::new())));
        assert_eq!(overridden.setting_value("sSneakDetected"), Some(&Setting::Str("[DETECTED]".into())));
    }
}
