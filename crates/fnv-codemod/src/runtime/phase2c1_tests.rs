//! Code-mod API 0.2 Phase 2C.1 2-way parity tests (`Rust == Luau`):
//! `quests-world`, `rpg-economy`, `status-effects`, `terminal-choice`,
//! `effect-tick`, `effect-end`, permission denials, `api == "0.1"` non-leak,
//! lifecycle retirement, and `.nvfsave` `codemod_world_v1` cap enforcement.

use super::{gameplay_tests::WorldFixture, tests::host, *};
use crate::phase2b::{EffectEndReason, EventV02};
use crate::phase2c1::{Phase2c1Action, Phase2c1Command, Phase2c1Host};
use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

const P2C1_WASM: &[u8] =
    include_bytes!("../../tests/fixtures/rust-sdk-v02-p2c1/p2c1_fixture.wasm");
const P2C1_LUAU: &str = include_str!("../../tests/fixtures/rust-sdk-v02-p2c1/p2c1.luau");
const ID: &str = "p2c1-parity";

#[derive(Default)]
struct RecordingPhase2c1Host {
    actions: Mutex<Vec<Phase2c1Action>>,
}

impl RecordingPhase2c1Host {
    fn snapshot(&self) -> Vec<Phase2c1Action> {
        self.actions
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl Phase2c1Host for RecordingPhase2c1Host {
    fn apply_actions(&self, actions: &[Phase2c1Action]) {
        self.actions
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend(actions.iter().cloned());
    }
}

#[derive(Clone, Copy, Debug)]
enum Guest {
    Rust,
    Luau,
}

fn p2c1_package(dir: &Path, id: &str, guest: Guest, permissions: &str) -> Package {
    let runtime = match guest {
        Guest::Rust => {
            fs::write(dir.join("mod.wasm"), P2C1_WASM).unwrap();
            "component = \"mod.wasm\"".to_owned()
        }
        Guest::Luau => {
            fs::write(dir.join("main.luau"), P2C1_LUAU).unwrap();
            "runtime = \"luau\"\nscripts = [\"main.luau\"]".to_owned()
        }
    };
    fs::write(
        dir.join("codemod.toml"),
        format!(
            r#"id = "{id}"
name = "Phase 2C.1 parity"
version = "1.0.0"
api = "0.2"
{runtime}
authors = ["Test"]
license = "MIT"
description = "Phase 2C.1 2-way parity fixture"
permissions = [{permissions}]
function-prefix = "P2c1_"
"#
        ),
    )
    .unwrap();
    Package::open(dir).unwrap()
}

fn normalize_commands(actions: &[Phase2c1Action]) -> Vec<String> {
    actions
        .iter()
        .filter_map(|a| match a {
            Phase2c1Action::Command(cmd) => Some(match cmd {
                Phase2c1Command::RegisterQuest { spec, .. } => {
                    format!("quest:{}:{}:{}", spec.quest_key, spec.title, spec.active)
                }
                Phase2c1Command::SetQuestStage {
                    quest_key,
                    stage,
                    log_entry,
                    ..
                } => format!(
                    "stage:{quest_key}:{stage}:{}",
                    log_entry.as_deref().unwrap_or("")
                ),
                Phase2c1Command::SetQuestObjective {
                    quest_key,
                    obj_id,
                    text,
                    state,
                    ..
                } => format!("obj:{quest_key}:{obj_id}:{text}:{state:?}"),
                Phase2c1Command::RegisterMapMarker { spec, .. } => {
                    format!(
                        "marker:{}:{:08x}:{}:{}",
                        spec.marker_key, spec.worldspace, spec.name, spec.discovered
                    )
                }
                Phase2c1Command::DefineRecipe { spec, .. } => {
                    format!(
                        "recipe:{}:{:?}:{:08x}x{}",
                        spec.recipe_key, spec.station, spec.output.item, spec.output.count
                    )
                }
                Phase2c1Command::RegisterVendor { spec, .. } => {
                    format!("vendor:{:08x}:caps={}:n={}", spec.npc, spec.caps, spec.stock.len())
                }
                Phase2c1Command::OpenBarter { npc, .. } => format!("barter:{npc:08x}"),
                Phase2c1Command::DefineNote { spec, .. } => {
                    format!(
                        "note:{}:{}:{}",
                        spec.note_key,
                        spec.title,
                        spec.audio_asset.as_deref().unwrap_or("")
                    )
                }
                Phase2c1Command::OpenTerminal { spec, .. } => {
                    format!("term_open:{}:{}:{}", spec.page_id, spec.title, spec.entries.len())
                }
                Phase2c1Command::CloseTerminal { .. } => "term_close".to_string(),
                Phase2c1Command::DefineEffect { spec, .. } => {
                    format!(
                        "effect_def:{}:{:?}:mods={}",
                        spec.effect_key,
                        spec.category,
                        spec.modifiers.len()
                    )
                }
                Phase2c1Command::ApplyEffect {
                    actor,
                    effect_key,
                    duration_secs,
                    magnitude,
                    ..
                } => format!("effect_apply:{actor:08x}:{effect_key}:{duration_secs:.0}:{magnitude:.1}"),
                Phase2c1Command::ClearEffect {
                    actor, effect_key, ..
                } => format!("effect_clear:{actor:08x}:{effect_key}"),
            }),
            Phase2c1Action::Scope(_) => None,
        })
        .collect()
}

fn run_guest(guest: Guest) -> (Vec<String>, bool, bool) {
    let dir = tempfile::tempdir().unwrap();
    let pkg = p2c1_package(dir.path(), ID, guest, r#""events", "content.define""#);
    let fixture = WorldFixture::new();
    let mut h = host();
    let rec = Arc::new(RecordingPhase2c1Host::default());
    h.set_phase2c1_host(Arc::clone(&rec) as Arc<dyn Phase2c1Host>)
        .unwrap();
    let mut g = fixture.game();
    h.load_package_in_game(&pkg, dir.path(), None, &mut g)
        .unwrap();

    h.dispatch_event_v02(
        Some(&mut g),
        EventV02::TerminalChoice {
            owner_mod_id: Some(ID.to_string()),
            terminal: 1,
            page_id: "root".to_string(),
            choice_id: "accept".to_string(),
        },
    );
    h.dispatch_event_v02(
        Some(&mut g),
        EventV02::EffectTick {
            owner_mod_id: Some(ID.to_string()),
            actor: 0x14,
            effect_key: "e_overdrive".to_string(),
            magnitude: 1.0,
            remaining_secs: 55.0,
        },
    );
    h.dispatch_event_v02(
        Some(&mut g),
        EventV02::EffectEnd {
            owner_mod_id: Some(ID.to_string()),
            actor: 0x14,
            effect_key: "e_overdrive".to_string(),
            reason: EffectEndReason::Expired,
        },
    );

    let still_loaded = h.mods.iter().any(|m| m.id == ID);

    let _ = h.unload_in_game(ID, &mut g);
    let actions = rec.snapshot();
    let retired = actions
        .iter()
        .any(|a| matches!(a, Phase2c1Action::Scope(ScopeEvent::OwnerRetired { .. })));

    (normalize_commands(&actions), still_loaded, retired)
}

#[test]
fn phase2c1_two_way_rust_luau_parity_and_retirement() {
    let (rust_cmds, rust_ok, rust_ret) = run_guest(Guest::Rust);
    let (luau_cmds, luau_ok, luau_ret) = run_guest(Guest::Luau);

    assert!(!rust_cmds.is_empty());
    assert_eq!(rust_cmds, luau_cmds, "Rust vs Luau Phase 2C.1 command trace mismatch");
    assert!(rust_ok && luau_ok, "both guests must survive v02 event dispatch without trapping");
    assert!(rust_ret && luau_ret, "both guests must emit OwnerRetired on unload");
}

#[test]
fn phase2c1_api_01_does_not_leak_new_globals_and_denies_without_permission() {
    // 1. api = "0.1" Luau must NOT expose quests_world / rpg_economy / status_effects.
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("main.luau"),
        r#"
function on_init()
    assert(quests_world == nil, "quests_world leaked into 0.1")
    assert(rpg_economy == nil, "rpg_economy leaked into 0.1")
    assert(status_effects == nil, "status_effects leaked into 0.1")
end
"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("codemod.toml"),
        r#"id = "v01-luau-noleak"
name = "0.1 noleak"
version = "1.0.0"
api = "0.1"
runtime = "luau"
scripts = ["main.luau"]
authors = ["Test"]
license = "MIT"
description = "0.1 non-leak check"
permissions = []
function-prefix = "Nl_"
"#,
    )
    .unwrap();
    let pkg_luau = Package::open(dir.path()).unwrap();
    let fixture = WorldFixture::new();
    let mut h = host();
    let mut g = fixture.game();
    h.load_package_in_game(&pkg_luau, dir.path(), None, &mut g)
        .unwrap();

    // 2. api = "0.2" without `content.define` must fail permission checks cleanly.
    let dir2 = tempfile::tempdir().unwrap();
    fs::write(
        dir2.path().join("main.luau"),
        r#"
function on_init()
    local h, err = quests_world.register_quest({ quest_key = "q", title = "Q" })
    assert(h == nil and err ~= nil and err.code == "denied", "expected denied")
    local h2, err2 = status_effects.define_effect({ effect_key = "e", name = "E", category = "buff", modifiers = {} })
    assert(h2 == nil and err2 ~= nil and err2.code == "denied", "expected denied")
end
"#,
    )
    .unwrap();
    fs::write(
        dir2.path().join("codemod.toml"),
        r#"id = "v02-perm-deny"
name = "0.2 perm deny"
version = "1.0.0"
api = "0.2"
runtime = "luau"
scripts = ["main.luau"]
authors = ["Test"]
license = "MIT"
description = "permission check"
permissions = []
function-prefix = "Nl_"
"#,
    )
    .unwrap();
    let pkg_deny = Package::open(dir2.path()).unwrap();
    h.load_package_in_game(&pkg_deny, dir2.path(), None, &mut g)
        .unwrap();
}

#[test]
fn codemod_world_v1_rejects_oversized_or_bad_version_payloads() {
    let bad_eff_sec = r#"{"version":1,"active_effects":[{"mod_id":"m","effect_key":"e","actor_ref":0,"magnitude":1.0,"remaining_secs":10.0}]}"#;
    let sec_res: Result<fnv_save::CodemodWorldSection, _> = serde_json::from_str(bad_eff_sec);
    assert!(sec_res.is_err(), "zero actor_ref in CodemodWorldSection must fail");

    let bad_ver = r#"{"format":"nvf.save.body/1","game":{"ok":true},"engine":{"format":"nvf.engine.state/1"},"codemod_world_v1":{"version":99}}"#;
    let body_ver: fnv_save::SaveBody<serde_json::Value> =
        serde_json::from_str(bad_ver).expect("unsupported codemod_world_v1 version drops optional section");
    assert!(body_ver.codemod_world_v1.is_none());
    assert_eq!(body_ver.game["ok"].as_bool(), Some(true));

    let bad_eff = r#"{"format":"nvf.save.body/1","game":{"ok":true},"engine":{"format":"nvf.engine.state/1"},"codemod_world_v1":{"version":1,"active_effects":[{"mod_id":"m","effect_key":"e","actor_ref":0,"magnitude":1.0,"remaining_secs":10.0}]}}"#;
    let body_eff: fnv_save::SaveBody<serde_json::Value> =
        serde_json::from_str(bad_eff).expect("invalid active_effects drops optional section");
    assert!(body_eff.codemod_world_v1.is_none());
    assert_eq!(body_eff.game["ok"].as_bool(), Some(true));
}

#[test]
fn luau_v02_permission_and_input_validation() {
    let fixture = WorldFixture::new();
    let mut h = host();
    let p2c1 = Arc::new(RecordingPhase2c1Host::default());
    h.set_phase2c1_host(p2c1.clone()).unwrap();
    let mut g = fixture.game();

    // 1. Luau api = "0.2" without permissions denies all three Phase 2C.1 namespaces.
    let dir2 = tempfile::tempdir().unwrap();
    fs::write(
        dir2.path().join("main.luau"),
        r#"
function on_init()
    local h1, e1 = quests_world.register_quest({ quest_key = "q", title = "Q" })
    assert(h1 == nil and e1 ~= nil and e1.code == "denied", "expected quest denial")
    local h2, e2 = rpg_economy.define_note({ note_key = "n", title = "N", text = "T" })
    assert(h2 == nil and e2 ~= nil and e2.code == "denied", "expected note denial")
    local h3, e3 = status_effects.define_effect({ effect_key = "e", name = "E", category = "buff", modifiers = {} })
    assert(h3 == nil and e3 ~= nil and e3.code == "denied", "expected effect denial")
end
"#,
    )
    .unwrap();
    fs::write(
        dir2.path().join("codemod.toml"),
        r#"id = "v02-luau-deny"
name = "0.2 luau deny"
version = "1.0.0"
api = "0.2"
runtime = "luau"
scripts = ["main.luau"]
authors = ["Test"]
license = "MIT"
description = "0.2 luau perm deny"
permissions = []
function-prefix = "Ld_"
"#,
    )
    .unwrap();
    let pkg2 = Package::open(dir2.path()).unwrap();
    h.load_package_in_game(&pkg2, dir2.path(), None, &mut g)
        .unwrap();

    // 2. Luau api = "0.2" with permissions rejects out-of-range priority/icon_kind/target
    //    and accepts required_skill.
    let dir3 = tempfile::tempdir().unwrap();
    fs::write(
        dir3.path().join("main.luau"),
        r#"
local function throws_with(fn, needle)
    local ok, err = pcall(fn)
    assert(not ok, "expected adapter rejection containing: " .. needle)
    assert(
        string.find(tostring(err), needle, 1, true),
        "expected " .. needle .. " in: " .. tostring(err)
    )
end

function on_init()
    local qh = assert(quests_world.register_quest({ quest_key = "q_ok", title = "OK" }))
    assert(qh ~= nil)
    -- priority = 300 fails the Luau adapter u8 conversion before the host.
    throws_with(function()
        return quests_world.register_quest({ quest_key = "q_bad", title = "Bad", priority = 300 })
    end, "priority must be in 0..=255")
    -- icon_kind = 99 passes the adapter u8 conversion, reaches the host, and
    -- fails the 0..=14 validator, returning a nil/invalid-arg error pair.
    local mh, merr = quests_world.register_map_marker({
        marker_key = "m_bad",
        worldspace = 0xDA726,
        position = { x = 0, y = 0, z = 0 },
        name = "Bad",
        icon_kind = 99,
    })
    assert(mh == nil and merr ~= nil and merr.code == "invalid-arg", "expected icon_kind host denial")
    assert(
        string.find(tostring(merr.message), "icon-kind must be in 0..=14", 1, true),
        "expected icon-kind range in: " .. tostring(merr.message)
    )
    -- target = -1.5 fails the adapter finite nonnegative-integer check.
    throws_with(function()
        return quests_world.set_quest_objective("q_ok", 1, "Bad", -1.5, "active")
    end, "ref target must be a finite integer in 0..=4294967295")

    assert(rpg_economy.define_recipe({
        recipe_key = "r_snake",
        name = "Snake Skill Recipe",
        station = "workbench",
        ingredients = { { item = 0x00015169, count = 1 } },
        output = { item = 0x00015169, count = 1 },
        required_skill = { av = 37, level = 25 },
    }))
end
"#,
    )
    .unwrap();
    fs::write(
        dir3.path().join("codemod.toml"),
        r#"id = "v02-luau-val"
name = "0.2 luau validation"
version = "1.0.0"
api = "0.2"
runtime = "luau"
scripts = ["main.luau"]
authors = ["Test"]
license = "MIT"
description = "0.2 luau validation"
permissions = ["content.define"]
function-prefix = "Lv_"
"#,
    )
    .unwrap();
    let pkg3 = Package::open(dir3.path()).unwrap();
    h.load_package_in_game(&pkg3, dir3.path(), None, &mut g)
        .unwrap();
    let acts = p2c1.actions.lock().unwrap();
    assert!(
        acts.iter().any(|a| matches!(
            a,
            Phase2c1Action::Command(Phase2c1Command::DefineRecipe { spec, .. })
                if spec.recipe_key == "r_snake" && spec.required_skill == Some((37, 25))
        )),
        "expected required_skill to reach host"
    );
}
