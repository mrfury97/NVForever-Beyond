//! Code-mod API 0.2 Phase 2C 2-way parity tests (`Rust == Luau`):
//! `content` (`content.define`), `ai-patrols` (`ai.control`), `dialogue-audio`
//! (`dialogue.write`), `custom-activate`, `on-dialogue-choice`, permission
//! denials, `api == "0.1"` non-leak, lifecycle retirement, and `.nvfsave`
//! `runtime_forms_v1` round-trip + uninstall-tombstone proof.

use super::{gameplay_tests::WorldFixture, tests::host, *};
use crate::phase2c::{
    DialogueChoiceEvent, DialogueResponse, Phase2cAction, Phase2cCommand, Phase2cHost,
    RecordingPhase2cHost, CODEMOD_RUNTIME_FORM_BASE, CODEMOD_RUNTIME_FORM_END,
};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;
use std::sync::Arc;

const P2C_WASM: &[u8] =
    include_bytes!("../../tests/fixtures/rust-sdk-v02-p2c/p2c_fixture.wasm");
const P2C_LUAU: &str = include_str!("../../tests/fixtures/rust-sdk-v02-p2c/p2c.luau");
const ID: &str = "p2c-parity";

#[derive(Clone, Copy, Debug)]
enum Guest {
    Rust,
    Luau,
}

fn p2c_package(dir: &Path, id: &str, guest: Guest, permissions: &str) -> Package {
    let runtime = match guest {
        Guest::Rust => {
            fs::write(dir.join("mod.wasm"), P2C_WASM).unwrap();
            "component = \"mod.wasm\"".to_owned()
        }
        Guest::Luau => {
            fs::write(dir.join("main.luau"), P2C_LUAU).unwrap();
            "runtime = \"luau\"\nscripts = [\"main.luau\"]".to_owned()
        }
    };
    fs::write(
        dir.join("codemod.toml"),
        format!(
            r#"id = "{id}"
name = "Phase 2C parity"
version = "1.0.0"
api = "0.2"
{runtime}
authors = ["Test"]
license = "MIT"
description = "Phase 2C 2-way parity fixture"
permissions = [{permissions}]
function-prefix = "P2c_"
"#
        ),
    )
    .unwrap();
    Package::open(dir).unwrap()
}

fn normalize_commands(actions: &[Phase2cAction]) -> Vec<String> {
    actions
        .iter()
        .filter_map(|a| match a {
            Phase2cAction::Command(cmd) => Some(match cmd {
                Phase2cCommand::DefineRuntimeForm { form_id, spec, .. } => {
                    format!("define:{:08x}:{}:{}", form_id, spec.kind().as_str(), spec.key())
                }
                Phase2cCommand::SpawnWorldRef { ref_id, spec, .. } => {
                    format!("spawn:{:08x}:base={:08x}", ref_id, spec.base)
                }
                Phase2cCommand::InjectLeveledItem {
                    list_id,
                    item,
                    level,
                    count,
                    ..
                } => format!("lvli:{:08x}:{:08x}:{level}:{count}", list_id, item),
                Phase2cCommand::InjectLeveledActor {
                    list_id,
                    actor_base,
                    level,
                    count,
                    ..
                } => format!("lvln:{:08x}:{:08x}:{level}:{count}", list_id, actor_base),
                Phase2cCommand::PatchFormLayer {
                    form_id,
                    name,
                    patch,
                    ..
                } => format!(
                    "patch:{:08x}:{}:dmg={:?}:model={:?}",
                    form_id,
                    name.as_str(),
                    patch.damage,
                    patch.model
                ),
                Phase2cCommand::ClearFormLayer { name, .. } => {
                    format!("clear-layer:{}", name.as_str())
                }
                Phase2cCommand::SetAiOrder { actor, .. } => format!("ai-order:{:08x}", actor),
                Phase2cCommand::ClearAiOrders { actor, .. } => {
                    format!("clear-ai:{:08x}", actor)
                }
                Phase2cCommand::SetCompanion { actor, enabled, .. } => {
                    format!("companion:{:08x}:{enabled}", actor)
                }
                Phase2cCommand::SetAggressionLayer { actor, value, .. } => {
                    format!("aggression:{:08x}:{value}", actor)
                }
                Phase2cCommand::SetConfidenceLayer { actor, value, .. } => {
                    format!("confidence:{:08x}:{value}", actor)
                }
                Phase2cCommand::RegisterEncounterSpawner { spec, .. } => {
                    format!("spawner:{}", spec.name)
                }
                Phase2cCommand::RegisterDialogueRoot { node_id, choices, .. } => {
                    format!("dlg-root:{node_id}:choices={}", choices.len())
                }
                Phase2cCommand::OpenDialogue { npc, node_id, .. } => {
                    format!("open-dlg:{:08x}:{node_id}", npc)
                }
                Phase2cCommand::RegisterActivatorPrompt {
                    prompt_text, verb, ..
                } => format!("activator:{verb}:{prompt_text}"),
                Phase2cCommand::SayLine {
                    actor,
                    text,
                    audio_asset,
                    ..
                } => format!("say:{:08x}:{text}:{:?}", actor, audio_asset),
            }),
            Phase2cAction::Scope(_) => None,
        })
        .collect()
}

fn run_parity_guest(guest: Guest) -> (Vec<String>, DialogueResponse, DialogueResponse) {
    let dir = tempfile::tempdir().unwrap();
    let pkg = p2c_package(
        dir.path(),
        ID,
        guest,
        "\"events\", \"content.define\", \"ai.control\", \"dialogue.write\"",
    );
    let world = WorldFixture::new();
    let mut game = world.game();
    let p2c = RecordingPhase2cHost::new();
    let mut h = host();
    h.set_phase2c_host(Arc::clone(&p2c) as Arc<dyn Phase2cHost>)
        .unwrap();
    h.load_package_in_game(&pkg, dir.path(), None, &mut game).unwrap();

    let trace = normalize_commands(&p2c.actions());
    assert_eq!(trace.len(), 13, "expected 13 Phase 2C commands from {guest:?}");

    let pass_resp = h
        .run_dialogue_choice(
            ID,
            Some(&mut game),
            &DialogueChoiceEvent {
                npc: 0xFF00_1000,
                node_id: "root".into(),
                choice_id: "speech_join".into(),
                check_passed: true,
            },
        )
        .expect("on-dialogue-choice pass response");
    let fail_resp = h
        .run_dialogue_choice(
            ID,
            Some(&mut game),
            &DialogueChoiceEvent {
                npc: 0xFF00_1000,
                node_id: "root".into(),
                choice_id: "speech_join".into(),
                check_passed: false,
            },
        )
        .expect("on-dialogue-choice fail response");

    // Unload must emit OwnerRetired cleaning up all handles & layers.
    p2c.clear();
    let _ = h.unload_in_game(ID, &mut game);
    assert!(
        p2c.actions()
            .iter()
            .any(|a| matches!(a, Phase2cAction::Scope(ScopeEvent::OwnerRetired { .. }))),
        "unload must retire Phase 2C owner for {guest:?}"
    );

    (trace, pass_resp, fail_resp)
}

#[test]
fn phase2c_two_way_parity_rust_luau() {
    let (rust_trace, rust_pass, rust_fail) = run_parity_guest(Guest::Rust);
    let (luau_trace, luau_pass, luau_fail) = run_parity_guest(Guest::Luau);

    assert_eq!(rust_trace, luau_trace, "Rust vs Luau Phase 2C command parity");
    assert_eq!(rust_pass, luau_pass, "Rust vs Luau dialogue pass parity");
    assert_eq!(rust_fail, luau_fail, "Rust vs Luau dialogue fail parity");

    assert!(!rust_pass.close);
    assert_eq!(rust_pass.next_node_id, "joined");
    assert_eq!(rust_pass.audio_asset.as_deref(), Some("assets/vera_hello.wav"));
    assert!(rust_fail.close);
}

#[test]
fn phase2c_permission_denial_and_v01_non_leak() {
    // Missing `content.define`, `ai.control`, `dialogue.write` must deny calls cleanly.
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("main.luau"),
        r#"
local r, err = content.define_misc({ key = "denied_item", name = "Denied" })
assert(r == nil and err.code == "denied", "expected denied for content.define")
local h, err2 = ai_patrols.order_follow(0x14, 0x14, 100.0)
assert(h == nil and err2.code == "denied", "expected denied for ai.control")
local d, err3 = dialogue_audio.say_line(0x14, "hi", nil, 1.0)
assert(d == nil and err3.code == "denied", "expected denied for dialogue.write")
"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("codemod.toml"),
        r#"id = "p2c-denied"
name = "Denied test"
version = "1.0.0"
api = "0.2"
runtime = "luau"
scripts = ["main.luau"]
authors = ["Test"]
license = "MIT"
description = "Permission denial test"
permissions = []
function-prefix = "P2cD_"
"#,
    )
    .unwrap();
    let pkg = Package::open(dir.path()).unwrap();
    let world = WorldFixture::new();
    let mut game = world.game();
    let mut h = host();
    h.load_package_in_game(&pkg, dir.path(), None, &mut game).unwrap();

    // API 0.1 Luau must NOT expose `content`, `ai_patrols`, or `dialogue_audio`.
    let dir01 = tempfile::tempdir().unwrap();
    fs::write(
        dir01.path().join("main.luau"),
        r#"
assert(content == nil, "content must not leak to 0.1")
assert(ai_patrols == nil, "ai_patrols must not leak to 0.1")
assert(dialogue_audio == nil, "dialogue_audio must not leak to 0.1")
"#,
    )
    .unwrap();
    fs::write(
        dir01.path().join("codemod.toml"),
        r#"id = "p2c-v01-noleak"
name = "0.1 non-leak"
version = "1.0.0"
api = "0.1"
runtime = "luau"
scripts = ["main.luau"]
authors = ["Test"]
license = "MIT"
description = "0.1 non-leak test"
permissions = []
function-prefix = "P2c01_"
"#,
    )
    .unwrap();
    let pkg01 = Package::open(dir01.path()).unwrap();
    let mut h01 = host();
    h01.load_package_in_game(&pkg01, dir01.path(), None, &mut game).unwrap();
}

#[test]
fn runtime_forms_v1_save_roundtrip_rebind_and_uninstall_tombstone() {
    use fnv_save::{
        rebind_runtime_forms_json, EngineSnapshot, PluginEntry, PluginRemap, Remapped,
        RuntimeFormBinding, RuntimeFormsSection, SaveBody, SaveHeader,
    };

    let form_weapon = CODEMOD_RUNTIME_FORM_BASE;
    let form_npc = CODEMOD_RUNTIME_FORM_BASE + 1;
    assert!(form_npc < CODEMOD_RUNTIME_FORM_END);

    // 1. Build a save body referencing both runtime forms (inventory item + world ref).
    let game_json = serde_json::json!({
        "sim": {
            "refs": {
                "0xFF001000": { "base": format!("0x{form_npc:08X}"), "pos": [10.0, 20.0, 30.0] },
                "0x00000014": {
                    "base": "0x00000007",
                    "inventory": [
                        { "item": format!("0x{form_weapon:08X}"), "count": 1 },
                        { "item": "0x0000000F", "count": 250 }
                    ]
                }
            }
        }
    });
    let mut body = SaveBody::new(game_json, EngineSnapshot::new());
    body.runtime_forms_v1 = Some(RuntimeFormsSection::new(vec![
        RuntimeFormBinding {
            mod_id: "wasteland-companion".into(),
            content_key: "plasma_carbine".into(),
            kind: "weapon".into(),
            form_id: form_weapon,
            fallback_name: Some("Plasma Carbine".into()),
            fallback_base: Some(0x0000_4344),
        },
        RuntimeFormBinding {
            mod_id: "wasteland-companion".into(),
            content_key: "scout_vera".into(),
            kind: "npc".into(),
            form_id: form_npc,
            fallback_name: Some("Scout Vera".into()),
            fallback_base: Some(0x0010_4C51),
        },
    ]));

    // 2. Encode & decode `.nvfsave` binary container cleanly.
    let mut header = SaveHeader::new(fnv_save::SaveKind::Manual);
    header.plugins = vec![PluginEntry {
        name: "FalloutNV.esm".into(),
        size: 1024,
    }];
    let bytes = fnv_save::encode(&header, &[], &serde_json::to_vec(&body).unwrap());
    let decoded = fnv_save::decode(Path::new("p2c_roundtrip.nvfsave"), &bytes, true).unwrap();
    let restored: SaveBody<serde_json::Value> = serde_json::from_slice(&decoded.body).unwrap();
    let section = restored.runtime_forms_v1.as_ref().expect("runtime_forms_v1 preserved");
    assert_eq!(section.version, 1);
    assert_eq!(section.bindings.len(), 2);

    // PluginRemap must treat runtime FormIDs as Kept (not Gone) even when load order shifts.
    let remap = PluginRemap::from_names(&header.plugins, &["FalloutNV.esm".into()]);
    assert_eq!(remap.form(form_weapon), Remapped::Kept(form_weapon));
    assert!(!fnv_save::is_gone(form_weapon));

    // 3. Reload WITH mod active (simulating shifted live FormIDs): rebinds cleanly!
    let shifted_weapon = CODEMOD_RUNTIME_FORM_BASE + 10;
    let shifted_npc = CODEMOD_RUNTIME_FORM_BASE + 11;
    let mut rebound_game = restored.game.clone();
    let rebind = BTreeMap::from([(form_weapon, shifted_weapon), (form_npc, shifted_npc)]);
    let rep_active = rebind_runtime_forms_json(&mut rebound_game, &rebind, &BTreeSet::new());
    assert_eq!(rep_active.rebound_ids, 2);
    assert_eq!(rep_active.tombstoned_forms, 0);
    assert_eq!(
        rebound_game["sim"]["refs"]["0xFF001000"]["base"],
        format!("0x{shifted_npc:08X}")
    );
    assert_eq!(
        rebound_game["sim"]["refs"]["0x00000014"]["inventory"][0]["item"],
        format!("0x{shifted_weapon:08X}")
    );

    // 4. Reload AFTER uninstalling mod: missing runtime forms become inert tombstones!
    let mut uninstalled_game = restored.game.clone();
    let tombstones = BTreeSet::from([form_weapon, form_npc]);
    let rep_uninstalled =
        rebind_runtime_forms_json(&mut uninstalled_game, &BTreeMap::new(), &tombstones);
    assert_eq!(rep_uninstalled.tombstoned_forms, 2);
    assert_eq!(rep_uninstalled.dropped_refs, 1);
    assert_eq!(rep_uninstalled.dropped_items, 1);
    assert!(uninstalled_game["sim"]["refs"].get("0xFF001000").is_none());
    let player_inv = uninstalled_game["sim"]["refs"]["0x00000014"]["inventory"]
        .as_array()
        .unwrap();
    assert_eq!(player_inv.len(), 1);
    assert_eq!(player_inv[0]["item"], "0x0000000F");
}

#[test]
fn clear_form_layer_preserves_same_named_weather_layer() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("main.luau"),
        r#"
local layer = { name = "shared-name", priority = 10, weight = 1.0, mode = "override" }
assert(weather.set_layer(layer, { fog_density = 0.5 }))
assert(content.patch_form_layer(0x00004344, layer, { damage = 70.0 }))
assert(content.clear_form_layer("shared-name") == true)
-- Clearing the form layer must NOT remove the same-named weather layer!
assert(weather.clear_layer("shared-name") == true)
"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("codemod.toml"),
        r#"id = "p2c-layer-iso"
name = "Layer isolation test"
version = "1.0.0"
api = "0.2"
runtime = "luau"
scripts = ["main.luau"]
authors = ["Test"]
license = "MIT"
description = "Verify clear-form-layer only clears content.form:* targets"
permissions = ["weather.write", "content.define"]
function-prefix = "P2cL_"
"#,
    )
    .unwrap();
    let pkg = Package::open(dir.path()).unwrap();
    let world = WorldFixture::new();
    let mut game = world.game();
    let mut h = host();
    h.load_package_in_game(&pkg, dir.path(), None, &mut game)
        .unwrap();
}

#[test]
fn phase2c_validation_rejects_bad_nif_paths_and_zero_form_ids() {
    use crate::phase2c::{
        validate_optional_model_path, validate_runtime_form_spec, FactionDef, FactionDisposition,
        FactionRelation, NpcDef, NpcFactionRank, RuntimeFormSpec, WeaponDef,
    };

    assert!(validate_optional_model_path(Some("meshes\\clutter\\crate01.nif")).is_ok());
    assert!(validate_optional_model_path(Some("meshes\\bad\x07ctrl.nif")).is_err());
    assert!(validate_optional_model_path(Some("meshes\\bad:drive.nif")).is_err());
    assert!(validate_optional_model_path(Some(&format!("meshes\\{}.nif", "a".repeat(260)))).is_err());

    assert!(validate_runtime_form_spec(&RuntimeFormSpec::Weapon(WeaponDef {
        key: "w".into(),
        clone_from: Some(0),
        name: "W".into(),
        model: None,
        damage: None,
        fire_rate: None,
        spread: None,
        clip_size: None,
        ammo: None,
        value: None,
        weight: None,
    }))
    .is_err());

    assert!(validate_runtime_form_spec(&RuntimeFormSpec::Weapon(WeaponDef {
        key: "w".into(),
        clone_from: None,
        name: "W".into(),
        model: None,
        damage: None,
        fire_rate: None,
        spread: None,
        clip_size: None,
        ammo: Some(0),
        value: None,
        weight: None,
    }))
    .is_err());

    assert!(validate_runtime_form_spec(&RuntimeFormSpec::Faction(FactionDef {
        key: "f".into(),
        name: "F".into(),
        hidden: false,
        relations: vec![FactionRelation {
            other: 0,
            disposition: FactionDisposition::Ally,
        }],
    }))
    .is_err());

    assert!(validate_runtime_form_spec(&RuntimeFormSpec::Npc(NpcDef {
        key: "n".into(),
        clone_from: None,
        name: "N".into(),
        race: Some(0),
        female: false,
        level: 1,
        health: None,
        factions: Vec::new(),
        inventory: Vec::new(),
    }))
    .is_err());

    assert!(validate_runtime_form_spec(&RuntimeFormSpec::Npc(NpcDef {
        key: "n".into(),
        clone_from: None,
        name: "N".into(),
        race: None,
        female: false,
        level: 1,
        health: None,
        factions: vec![NpcFactionRank { faction: 0, rank: 0 }],
        inventory: Vec::new(),
    }))
    .is_err());
}

#[test]
fn quota_rejection_does_not_leak_runtime_form_or_world_ref_ids() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("main.luau"),
        r#"
local form_errs = 0
for i = 1, 270 do
    local res, err = content.define_misc({ key = "m_" .. tostring(i), name = "M" })
    if res == nil then
        form_errs = form_errs + 1
    end
end
assert(form_errs == 14, "expected 14 form quota rejections, got " .. tostring(form_errs))

local ref_errs = 0
for i = 1, 270 do
    local res, err = content.spawn_world_ref({
        base = 0x0000000F,
        position = { x = 0, y = 0, z = 0 },
        rotation = { x = 0, y = 0, z = 0 },
        scale = 1.0,
    })
    if res == nil then
        ref_errs = ref_errs + 1
    end
end
assert(ref_errs == 14, "expected 14 ref quota rejections, got " .. tostring(ref_errs))
"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("codemod.toml"),
        r#"id = "p2c-quota-check"
name = "Quota Check"
version = "1.0.0"
api = "0.2"
runtime = "luau"
scripts = ["main.luau"]
authors = ["Test"]
license = "MIT"
description = "Quota pre-check test"
permissions = ["content.define"]
function-prefix = "P2cQ_"
"#,
    )
    .unwrap();
    let pkg = Package::open(dir.path()).unwrap();
    let world = WorldFixture::new();
    let mut game = world.game();
    let p2c = RecordingPhase2cHost::new();
    let mut h = host();
    h.set_phase2c_host(Arc::clone(&p2c) as Arc<dyn Phase2cHost>)
        .unwrap();
    h.load_package_in_game(&pkg, dir.path(), None, &mut game)
        .unwrap();

    assert!(
        p2c.resolve_runtime_form("p2c-quota-check", "m_256").is_some(),
        "256th runtime form should be allocated"
    );
    assert!(
        p2c.resolve_runtime_form("p2c-quota-check", "m_257").is_none(),
        "quota-rejected define_misc calls must never allocate past 256 FormIDs"
    );
    let next_ref = p2c.allocate_world_ref(1).unwrap();
    assert_eq!(
        next_ref,
        0xFF00_1000 + 256,
        "quota-rejected spawn_ref calls must never allocate past 256 world refs"
    );
}
