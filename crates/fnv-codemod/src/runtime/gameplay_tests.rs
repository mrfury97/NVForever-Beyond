use super::nvforever::api::{
    actors, forms, globals, inventory, quests, random, refs, script, storage,
};
use super::tests::{fixture, host, MANIFEST};
use super::*;
use fnv_esm::{LoadOrder, Schema};
use fnv_game::{
    game::{GameConfig, RunCtx},
    GameData,
};
use fnv_save::{CodeModRngState, SaveBody, SaveHeader, SaveKind};
use fnv_script::table::{FunctionTable, ENCODINGS_JSON};
use fnv_sim::{
    forms::{ActorBase, BaseData, BaseForm, Entry, Item, ItemKind, LeveledEntry, LeveledList},
    refs::PlacedRef,
    FormId, FormStore, RefTable, SimConfig, World,
};

const GLOBAL: u32 = 0x101;
const ACTOR: u32 = FormId::PLAYER_BASE.0;
const QUEST: u32 = 0x103;
const ITEM: u32 = 0x104;
const CELL: FormId = FormId(0x105);
const PLAYER: u32 = FormId::PLAYER_REF.0;
const COLD_ACTOR: u32 = 0x106;
const LEVELED_ITEMS: FormId = FormId(0x107);
const COLD_ACTOR_BASE: FormId = FormId(0x108);

fn cold_actor() -> PlacedRef {
    PlacedRef {
        id: FormId(COLD_ACTOR),
        sig: *b"ACHR",
        edid: None,
        base: COLD_ACTOR_BASE,
        cell: Some(CELL),
        stored_in: Some(CELL),
        plugin: 0,
        flags: 0,
        in_persistent_group: false,
        pos: [3.0, 4.0, 0.0],
        rot: [0.0, 0.0, 1.0],
        scale: None,
        count: None,
        ammo: None,
        health: None,
        owner: None,
        lock: None,
        teleport: None,
        enable_parent: None,
        linked: None,
        patrol_idle: None,
        patrol_topic: None,
        merchant_container: None,
        marker_reputation: None,
        open_by_default: false,
        primitive: None,
        activate_parents: vec![],
        parent_activate_only: false, ignored_by_sandbox: false,
        prompt: None,
        radiation: None,
        radius: None,
        encounter_zone: None,
        level_modifier: None,
        map_marker: None,
        radio: None,
    }
}

pub(super) struct WorldFixture {
    data: GameData,
    forms: FormStore,
    placed: RefTable,
}

impl WorldFixture {
    pub(super) fn new() -> Self {
        let lo = LoadOrder::new(&[]).unwrap();
        let schema = Schema::default();
        let json = include_str!("../../../../schemas/script/functions.json");
        let table = FunctionTable::from_json(json, ENCODINGS_JSON).unwrap();
        let mut placed = RefTable::default();
        placed.refs.insert(FormId(COLD_ACTOR), cold_actor());
        let mut data = GameData::build(
            &lo,
            &schema,
            table,
            &serde_json::from_str(json).unwrap(),
            &placed,
        );
        data.load_order.push("Synthetic.esm".into());
        data.edids.insert("syntheticitem".into(), FormId(ITEM));
        data.edids.insert("caps001".into(), FormId(ITEM));
        data.full_names
            .insert(FormId(ITEM), "Synthetic item".into());
        data.quests.insert(
            FormId(QUEST),
            fnv_game::quest::QuestDef {
                form: FormId(QUEST),
                ..Default::default()
            },
        );
        let mut forms = FormStore::default();
        forms.globals.insert(FormId(GLOBAL), 1.0);
        for (id, sig, base) in [
            (
                ACTOR,
                *b"NPC_",
                BaseData::Actor(ActorBase {
                    entries: vec![],
                    attributes: Some([5; 7]),
                }),
            ),
            (
                ITEM,
                *b"MISC",
                BaseData::Item(Item {
                    kind: ItemKind::Misc,
                    value: Some(12),
                    weight: Some(2.0),
                    money: None, auto_worth: None,
                    slots: None,
                    projectile: None,
                    health: None,
                    non_playable: false,
                    cant_drop: false,
                    armor_class: Default::default(),
                    power_armor: false,
                    armor_dr: None,
                    armor_dt: None,
                    weapon_damage: None,
                    weight_mods: [0.0; 3],
                    drawable: false,
                    not_for_npcs: false,
                    thrown: false,
                    quest_item: false,
                    icon: None,
                    placed_count: None,
                    teaches: None,
                    cant_be_taken: false,
                    modulates_voice: false,
                    weapon_traits: None,
                }),
            ),
        ] {
            forms.sigs.insert(FormId(id), sig);
            data.sigs.insert(FormId(id), sig);
            forms.bases.insert(
                FormId(id),
                BaseForm {
                    id: FormId(id),
                    sig,
                    edid: None,
                    name: None,
                    script: None,
                    prompt: None,
                    voice_filter: false,
                    data: base,
                },
            );
        }
        let mut cold_base = forms.bases[&FormId(ACTOR)].clone();
        cold_base.id = COLD_ACTOR_BASE;
        cold_base.data = BaseData::Actor(ActorBase {
            entries: vec![Entry::new(LEVELED_ITEMS, 1)],
            attributes: Some([5; 7]),
        });
        data.sigs.insert(COLD_ACTOR_BASE, *b"NPC_");
        forms.sigs.insert(COLD_ACTOR_BASE, *b"NPC_");
        forms.bases.insert(COLD_ACTOR_BASE, cold_base);
        forms.sigs.insert(LEVELED_ITEMS, *b"LVLI");
        forms.bases.insert(
            LEVELED_ITEMS,
            BaseForm {
                id: LEVELED_ITEMS,
                sig: *b"LVLI",
                edid: None,
                name: None,
                script: None,
                prompt: None,
                voice_filter: false,
                data: BaseData::LeveledItem(LeveledList {
                    chance_none: 10,
                    all_levels: true,
                    each: false,
                    use_all: false,
                    global: None,
                    entries: vec![LeveledEntry {
                        level: 1,
                        item: FormId(ITEM),
                        count: 1,
                        condition: None,
                    }],
                }),
            },
        );
        Self {
            data,
            forms,
            placed,
        }
    }

    pub(super) fn combat() -> Self {
        let mut fixture = Self::new();
        fixture.data.actors.insert(
            COLD_ACTOR_BASE,
            fnv_game::data::ActorDef {
                sig: *b"NPC_",
                base_health: 100,
                attributes: Some([5; 7]),
                death_item: Some(FormId(ITEM)),
                ..Default::default()
            },
        );
        fixture
    }

    pub(super) fn game(&self) -> Game<'_> {
        let mut world = World::new(&self.forms, &self.placed, SimConfig::default());
        world.get(FormId(PLAYER)).unwrap().cell = Some(CELL);
        fnv_extender::new_game(&self.data, world, GameConfig::default())
    }
}

fn allowed() -> Manifest {
    Manifest::parse(&format!(
        "{MANIFEST}\npermissions = [\"game.read\", \"game.write\", \"script.functions\", \"save\"]"
    ))
    .unwrap()
}

#[test]
fn gameplay_imports_enforce_permissions_before_linking() {
    for (interface, function, permission) in [
        ("forms", "by-editor-id", "game.read"),
        ("refs", "enable", "game.write"),
        ("script", "register", "script.functions"),
        ("script", "call", "game.write"),
        ("storage", "set", "save"),
    ] {
        let import = format!(
            r#"(import "nvforever:api/{interface}@0.1.0" (instance (export "{function}" (func))))"#
        );
        let component = fixture(&import, "", "", "", "");
        let error = host()
            .load(&Manifest::parse(MANIFEST).unwrap(), &component)
            .unwrap_err();
        assert!(
            error
                .to_string()
                .contains(&format!("requires permission {permission}")),
            "{error:#}"
        );
    }
}

#[test]
fn typed_imports_operate_on_a_real_game_and_enforce_stage_and_budget() {
    let fixture_game = WorldFixture::new();
    let mut game = fixture_game.game();
    let mut host = host();
    host.load(&allowed(), &fixture("", "", "", "", "")).unwrap();
    let mut tier = host.mods[0].gameplay.take().unwrap();
    let bridge = tier.store.data().bridge.clone();
    let data = tier.store.data_mut();
    macro_rules! run {
        ($future:expr) => {
            bridge.drive(&mut host, Some(&mut game), $future).unwrap()
        };
    }

    assert_eq!(
        run!(forms::Host::resolve(data, "synthetic.esm".into(), ITEM)).unwrap(),
        ITEM
    );
    assert_eq!(
        run!(forms::Host::by_editor_id(data, "SyNtHeTiCiTeM".into())),
        Some(ITEM)
    );
    assert_eq!(run!(forms::Host::form_type(data, ITEM)).unwrap(), "MISC");
    assert_eq!(run!(forms::Host::value(data, ITEM)), Some(12));
    assert_eq!(run!(refs::Host::base(data, PLAYER)).unwrap(), ACTOR);
    run!(refs::Host::set_position(
        data,
        PLAYER,
        types::Vec3 {
            x: 2.0,
            y: 3.0,
            z: 4.0
        }
    ))
    .unwrap();
    assert_eq!(run!(refs::Host::position(data, PLAYER)).unwrap().z, 4.0);
    assert_eq!(run!(actors::Host::level(data, PLAYER)).unwrap(), 1);
    assert!(!run!(actors::Host::is_dead(data, PLAYER)));
    run!(inventory::Host::add(data, PLAYER, ITEM, 3, true)).unwrap();
    assert_eq!(run!(inventory::Host::count(data, PLAYER, ITEM)), 3);
    assert!(run!(inventory::Host::items(data, PLAYER))
        .iter()
        .any(|s| s.item == ITEM && s.count == 3));
    run!(inventory::Host::remove(data, PLAYER, ITEM, 1, true)).unwrap();
    assert_eq!(run!(inventory::Host::count(data, PLAYER, ITEM)), 2);
    run!(quests::Host::start(data, QUEST)).unwrap();
    assert!(run!(quests::Host::is_running(data, QUEST)));
    run!(quests::Host::stop(data, QUEST)).unwrap();
    assert!(!run!(quests::Host::is_running(data, QUEST)));
    run!(globals::Host::set(data, GLOBAL, 12.5)).unwrap();
    assert_eq!(run!(globals::Host::get(data, GLOBAL)).unwrap(), 12.5);
    let value = run!(script::Host::call(
        data,
        "GetItemCount".into(),
        Some(PLAYER),
        vec![types::Value::Form(ITEM)]
    ))
    .unwrap();
    assert!(matches!(value, types::Value::Number(2.0)));

    assert!(storage::Host::set(data, "counter".into(), vec![7])
        .unwrap()
        .is_ok());
    assert_eq!(
        storage::Host::get(data, "counter".into()).unwrap(),
        Some(vec![7])
    );
    assert_eq!(storage::Host::keys(data).unwrap(), ["counter"]);
    assert_eq!(
        storage::Host::set(data, "counter".into(), vec![0; MAX_STORAGE_BYTES])
            .unwrap()
            .unwrap_err()
            .code,
        ErrorCode::InvalidArg
    );
    assert_eq!(
        storage::Host::get(data, "counter".into()).unwrap(),
        Some(vec![7])
    );
    storage::Host::remove(data, "counter".into()).unwrap().unwrap();
    assert!(storage::Host::keys(data).unwrap().is_empty());

    let denied = run!(script::Host::register(
        data,
        "Hello_Late".into(),
        vec![],
        script::ParamType::Any
    ))
    .unwrap_err();
    assert_eq!(denied.code, ErrorCode::WrongStage);
    data.init = true;
    assert!(run!(script::Host::register(
        data,
        "Other_Name".into(),
        vec![],
        script::ParamType::Any
    ))
    .is_err());
    assert!(run!(script::Host::register(
        data,
        "Hello_Test".into(),
        vec![],
        script::ParamType::Any
    ))
    .is_ok());
    assert!(run!(script::Host::register(
        data,
        "HELLO_TEST".into(),
        vec![],
        script::ParamType::Any
    ))
    .is_err());
    data.permissions.clear();
    assert_eq!(
        run!(forms::Host::form_type(data, ITEM)).unwrap_err().code,
        ErrorCode::Denied
    );
    assert_eq!(
        run!(refs::Host::enable(data, PLAYER, false))
            .unwrap_err()
            .code,
        ErrorCode::Denied
    );
    assert_eq!(
        run!(script::Host::register(
            data,
            "Hello_Denied".into(),
            vec![],
            script::ParamType::Any
        ))
        .unwrap_err()
        .code,
        ErrorCode::Denied
    );
    assert_eq!(
        storage::Host::set(data, "denied".into(), vec![])
            .unwrap()
            .unwrap_err()
            .code,
        ErrorCode::Denied
    );
}

#[test]
fn cold_gameplay_queries_preserve_serialized_world_and_simulation_rng() {
    let fixture_game = WorldFixture::new();
    let mut game = fixture_game.game();
    let mut host = host();
    host.load(&allowed(), &fixture("", "", "", "", "")).unwrap();
    let mut tier = host.mods[0].gameplay.take().unwrap();
    let bridge = tier.store.data().bridge.clone();
    let data = tier.store.data_mut();
    macro_rules! run {
        ($future:expr) => {
            bridge.drive(&mut host, Some(&mut game), $future).unwrap()
        };
    }
    let cold = COLD_ACTOR;
    let world_bytes = serde_json::to_vec(&game.world.snapshot()).unwrap();
    let rng_bytes = serde_json::to_vec(&game.world.simulation_rng_state()).unwrap();
    assert!(game.world.peek(FormId(cold)).is_none());

    assert_eq!(
        run!(refs::Host::base(data, cold)).unwrap(),
        COLD_ACTOR_BASE.0
    );
    assert_eq!(run!(refs::Host::position(data, cold)).unwrap().x, 3.0);
    assert_eq!(run!(refs::Host::angle(data, cold)).unwrap().z, 1.0);
    assert_eq!(run!(refs::Host::cell(data, cold)).unwrap(), CELL.0);
    assert_eq!(run!(refs::Host::distance(data, cold, PLAYER)).unwrap(), 5.0);
    assert!(!run!(refs::Host::is_disabled(data, cold)));
    run!(refs::Host::is_3d_loaded(data, cold));
    assert!(run!(inventory::Host::items(data, cold)).is_empty());
    assert_eq!(run!(inventory::Host::count(data, cold, ITEM)), 0);
    assert_eq!(
        run!(actors::Host::get_av(data, cold, "InventoryWeight".into())).unwrap(),
        0.0
    );
    assert_eq!(
        run!(actors::Host::get_base_av(data, cold, "Strength".into())).unwrap(),
        5.0
    );
    assert_eq!(run!(actors::Host::level(data, cold)).unwrap(), 1);
    run!(actors::Host::race(data, cold)).unwrap_err();
    assert!(!run!(actors::Host::is_female(data, cold)).unwrap());
    assert!(!run!(actors::Host::is_dead(data, cold)));
    assert_eq!(run!(actors::Host::faction_rank(data, cold, 0)), None);
    assert!(run!(actors::Host::equipped(data, cold)).is_empty());
    assert!(!run!(actors::Host::in_combat(data, cold)));
    assert_eq!(run!(actors::Host::combat_target(data, cold)), None);

    let after = game.world.snapshot();
    assert_eq!(serde_json::to_vec(&after).unwrap(), world_bytes);
    assert_eq!(
        serde_json::to_vec(&game.world.simulation_rng_state()).unwrap(),
        rng_bytes
    );
    assert!(game.world.peek(FormId(cold)).is_none());

    // A materializing access to this same fixture really does roll a leveled list.
    game.world.inventory_mut(FormId(cold)).unwrap();
    assert_ne!(
        serde_json::to_vec(&game.world.simulation_rng_state()).unwrap(),
        rng_bytes
    );
}

#[test]
fn script_call_enforces_capability_and_numeric_targets() {
    let fixture_game = WorldFixture::new();
    let mut game = fixture_game.game();
    let mut host = host();
    host.load(&allowed(), &fixture("", "", "", "", "")).unwrap();
    let mut tier = host.mods[0].gameplay.take().unwrap();
    let bridge = tier.store.data().bridge.clone();
    let data = tier.store.data_mut();
    for name in [
        "Autosave",
        "QuickSave",
        "QuickLoad",
        "SaveGame",
        "save",
        "ForceSave",
        "SystemSave",
        "Load",
        "LoadGame",
        "QuitGame",
        "qQq",
        "ExitGame",
        "EnableLoadingMenu",
        "SetInCharGen",
        "ToggleFlyCam",
        "SetGS",
        "con_save",
        "con_loadgame",
        "con_quitgame",
        "Dumplevlist",
    ] {
        let call = script::Host::call(data, name.into(), Some(PLAYER), vec![]);
        let err = bridge
            .drive(&mut host, Some(&mut game), call)
            .unwrap()
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::Denied, "{name}");
    }
    let before = serde_json::to_vec(&game.snapshot()).unwrap();
    for n in [f64::MAX, f64::INFINITY, f64::NEG_INFINITY, f64::NAN] {
        let call = script::Host::call(
            data,
            "SetPos".into(),
            Some(PLAYER),
            vec![types::Value::Text("X".into()), types::Value::Number(n)],
        );
        assert!(bridge
            .drive(&mut host, Some(&mut game), call)
            .unwrap()
            .is_err());
    }
    for (name, args) in [
        (
            "AddItem",
            vec![
                types::Value::Form(ITEM),
                types::Value::Number(f64::from(i32::MAX) + 1.0),
            ],
        ),
        (
            "AddItem",
            vec![types::Value::Form(ITEM), types::Value::Number(1.5)],
        ),
        (
            "ShowBlackJackMenuParams",
            vec![
                types::Value::Form(ITEM),
                types::Value::Number(f64::from(u32::MAX) + 1.0),
            ],
        ),
        (
            "GetQuestVariable",
            vec![
                types::Value::Form(QUEST),
                types::Value::Number(f64::from(u16::MAX) + 1.0),
            ],
        ),
    ] {
        let call = script::Host::call(data, name.into(), Some(PLAYER), args);
        let err = bridge
            .drive(&mut host, Some(&mut game), call)
            .unwrap()
            .unwrap_err();
        assert!(err.message.contains("invalid argument"), "{name}: {err:?}");
    }
    for name in ["SetFactionRank", "AddToFaction", "AddFac"] {
        for rank in [
            types::Value::Int(128),
            types::Value::Int(-129),
            types::Value::Text("1".into()),
            types::Value::Number(1.5),
            types::Value::Form(1),
            types::Value::None,
        ] {
            let call = script::Host::call(
                data,
                name.into(),
                Some(PLAYER),
                vec![types::Value::Form(QUEST), rank.clone()],
            );
            let err = bridge
                .drive(&mut host, Some(&mut game), call)
                .unwrap()
                .unwrap_err();
            assert!(
                err.message.contains("invalid argument 2"),
                "{name} {rank:?}: {err:?}"
            );
        }
    }
    assert_eq!(serde_json::to_vec(&game.snapshot()).unwrap(), before);

    for name in ["SetFactionRank", "AddToFaction", "AddFac"] {
        for rank in [-128, 127] {
            let call = script::Host::call(
                data,
                name.into(),
                Some(PLAYER),
                vec![types::Value::Form(QUEST), types::Value::Int(rank)],
            );
            bridge
                .drive(&mut host, Some(&mut game), call)
                .unwrap()
                .unwrap();
            assert_eq!(
                fnv_game::functions::faction_rank(&game, FormId(PLAYER), FormId(QUEST)),
                rank,
                "{name}"
            );
        }
    }
}

#[test]
fn read_only_inventory_hides_deleted_references() {
    let fixture_game = WorldFixture::new();
    let mut game = fixture_game.game();
    let holder = FormId(COLD_ACTOR);
    game.world.add_item(holder, FormId(ITEM), 3).unwrap();
    assert!(game.world.inspect_carried_weight(holder).unwrap() > 0.0);
    game.world.set_deleted(holder, true).unwrap();
    let retained = game.world.peek(holder).unwrap().inventory.as_ref().unwrap();
    assert!(retained.count(FormId(ITEM)) >= 3);
    assert!(
        matches!(game.world.inspect_carried_weight(holder), Err(fnv_sim::world::SimError::Deleted(id)) if id == holder)
    );

    let mut host = host();
    host.load(&allowed(), &fixture("", "", "", "", "")).unwrap();
    let mut tier = host.mods[0].gameplay.take().unwrap();
    let bridge = tier.store.data().bridge.clone();
    let data = tier.store.data_mut();
    let before = serde_json::to_vec(&game.world.snapshot()).unwrap();
    assert_eq!(
        bridge
            .drive(
                &mut host,
                Some(&mut game),
                inventory::Host::count(data, COLD_ACTOR, ITEM)
            )
            .unwrap(),
        0
    );
    assert!(bridge
        .drive(
            &mut host,
            Some(&mut game),
            inventory::Host::items(data, COLD_ACTOR)
        )
        .unwrap()
        .is_empty());
    assert!(bridge
        .drive(
            &mut host,
            Some(&mut game),
            actors::Host::equipped(data, COLD_ACTOR)
        )
        .unwrap()
        .is_empty());
    assert_eq!(serde_json::to_vec(&game.world.snapshot()).unwrap(), before);
}

#[test]
fn registration_and_bulk_results_are_bounded() {
    let fixture_game = WorldFixture::new();
    let mut game = fixture_game.game();
    let mut host = host();
    host.load(&allowed(), &fixture("", "", "", "", "")).unwrap();
    let component = fixture("", "", "", "", "");
    let other = Manifest::parse(&format!(
        "{}\npermissions = [\"script.functions\"]",
        MANIFEST.replace("hello", "other")
    ))
    .unwrap();
    host.load(&other, &component).unwrap();
    let mut tier = host.mods[0].gameplay.take().unwrap();
    let bridge = tier.store.data().bridge.clone();
    let data = tier.store.data_mut();
    data.init = true;
    macro_rules! register {
        ($name:expr, $params:expr) => {
            bridge
                .drive(
                    &mut host,
                    Some(&mut game),
                    script::Host::register(data, $name, $params, script::ParamType::Any),
                )
                .unwrap()
        };
    }
    let param = script::Param {
        name: "arg".into(),
        kind: script::ParamType::Number,
        optional: false,
    };
    assert!(register!("Hello_Too_Many".into(), vec![param.clone(); 17]).is_err());
    assert!(register!(format!("Hello_{}", "a".repeat(59)), vec![]).is_err());
    assert!(register!(
        "Hello_Long_Param".into(),
        vec![script::Param {
            name: "a".repeat(65),
            ..param.clone()
        }]
    )
    .is_err());
    assert!(register!("Hello_Full_Signature".into(), vec![param; 16]).is_ok());
    for i in 1..64 {
        assert!(register!(format!("Hello_{i}"), vec![]).is_ok());
    }
    assert!(register!("Hello_Overflow".into(), vec![]).is_err());
    let mut other_tier = host.mods[1].gameplay.take().unwrap();
    other_tier.store.data_mut().init = true;
    let other_bridge = other_tier.store.data().bridge.clone();
    assert!(other_bridge
        .drive(
            &mut host,
            Some(&mut game),
            script::Host::register(
                other_tier.store.data_mut(),
                "Hello_Other".into(),
                vec![],
                script::ParamType::Any,
            )
        )
        .unwrap()
        .is_ok());

    let inv = game.world.inventory_mut(FormId(PLAYER)).unwrap();
    for i in 0..1025 {
        inv.add(FormId(0x1000 + i), 1);
        storage::Host::set(data, format!("key-{i:04}"), vec![])
            .unwrap()
            .unwrap();
    }
    let items = bridge
        .drive(
            &mut host,
            Some(&mut game),
            inventory::Host::items(data, PLAYER),
        )
        .unwrap();
    assert_eq!(items.len(), 1024);
    assert_eq!(
        (items[0].item, items.last().unwrap().item),
        (0x1000, 0x13ff)
    );
    let keys = storage::Host::keys(data).unwrap();
    assert_eq!(keys.len(), 1024);
    assert_eq!(
        (keys[0].as_str(), keys.last().unwrap().as_str()),
        ("key-0000", "key-1023")
    );
    assert!(storage::Host::get(data, "key-1024".into())
        .unwrap()
        .is_some());
}

#[test]
fn snapshot_restores_rng_and_preserves_unloaded_records_deterministically() {
    let scenario = || {
        let fixture_game = WorldFixture::new();
        let mut game = fixture_game.game();
        let mut original = host();
        let mut restored = host();
        let component = fixture("", "", "", "", "");
        let dormant = CodeModSaveState {
            version: "8.7.6".into(),
            storage: BTreeMap::from([("unloaded".into(), vec![9, 0, 255])]),
            rng: CodeModRngState {
                seed: [13; 32],
                stream: 23,
                word_pos: 51,
            },
        };
        original
            .restore(BTreeMap::from([("disabled".into(), dormant.clone())]))
            .unwrap();
        original
            .load_in_game(&allowed(), &component, &mut game)
            .unwrap();
        let ctx = Ctx {
            unit: "determinism test".into(),
            opcode: 0,
            on: Some(FormId(PLAYER)),
            self_ref: None,
            action_ref: None,
            quest: None,
            inst: None,
            in_condition: false,
        };
        let mut counts = Vec::new();
        for count in [2.0, 3.0, 1.0] {
            original
                .call_function(
                    &mut game,
                    "AddItem",
                    &ctx,
                    vec![XVal::Ref(ITEM), XVal::Num(count), XVal::Num(1.0)],
                )
                .unwrap();
            counts.push(
                original
                    .call_function(&mut game, "GetItemCount", &ctx, vec![XVal::Ref(ITEM)])
                    .unwrap(),
            );
        }
        assert_eq!(counts, [XVal::Num(2.0), XVal::Num(5.0), XVal::Num(6.0)]);
        let tier = original.mods[0].gameplay.as_mut().unwrap();
        storage::Host::set(
            tier.store.data_mut(),
            "total".into(),
            6u32.to_le_bytes().to_vec(),
        )
        .unwrap()
        .unwrap();
        let first = random::Host::next_u32(tier.store.data_mut()).unwrap();

        let mut header = SaveHeader::new(SaveKind::Manual);
        header.saved_unix = 12345;
        let mut body = SaveBody::new(
            game.checked_snapshot().unwrap(),
            fnv_save::EngineSnapshot::new(),
        );
        original.write_save(&mut header, &mut body);
        assert_eq!(
            header.codemods,
            [
                ("disabled".into(), "8.7.6".into()),
                ("hello".into(), "1.0.0".into())
            ]
        );
        let snapshot = fnv_save::encode(&header, &[], &serde_json::to_vec(&body).unwrap());
        let decoded =
            fnv_save::decode(std::path::Path::new("determinism.nvfsave"), &snapshot, true).unwrap();
        let restored_body: SaveBody<fnv_game::game::GameSnapshot> =
            serde_json::from_slice(&decoded.body).unwrap();
        let expected =
            random::Host::next_u32(original.mods[0].gameplay.as_mut().unwrap().store.data_mut())
                .unwrap();
        restored.restore(restored_body.codemods).unwrap();
        restored
            .load_in_game(&allowed(), &component, &mut game)
            .unwrap();
        let data = restored.mods[0].gameplay.as_mut().unwrap().store.data_mut();
        assert_eq!(
            storage::Host::get(data, "total".into()).unwrap(),
            Some(6u32.to_le_bytes().to_vec())
        );
        let next = random::Host::next_u32(data).unwrap();
        assert_eq!(expected, next);
        assert_eq!(restored.snapshot()["disabled"], dormant);
        let saved = restored.snapshot();
        for (id, record) in [
            (
                "disabled",
                CodeModSaveState {
                    storage: BTreeMap::from([("x".into(), vec![0; MAX_STORAGE_BYTES])]),
                    ..dormant.clone()
                },
            ),
            (
                "disabled",
                CodeModSaveState {
                    rng: CodeModRngState {
                        word_pos: 1_u128 << 68,
                        ..dormant.rng.clone()
                    },
                    ..dormant.clone()
                },
            ),
            (
                "hello",
                CodeModSaveState {
                    version: "corrupt".into(),
                    ..dormant.clone()
                },
            ),
        ] {
            let mut invalid = saved.clone();
            invalid.insert(id.into(), record);
            assert!(restored.restore(invalid).is_err());
            assert_eq!(
                restored.snapshot(),
                saved,
                "invalid record {id} changed live state"
            );
        }
        (
            serde_json::to_vec(&counts).unwrap(),
            first,
            next,
            snapshot,
            serde_json::to_vec(&restored.snapshot()).unwrap(),
        )
    };
    assert_eq!(scenario(), scenario());
}

/// Exercise the real Rust guest, including the VM entry point and save storage.
pub(super) fn hello_vm_round_trip(bytes: &[u8], manifest: &Manifest) {
    let fixture_game = WorldFixture::new();
    let mut game = fixture_game.game();
    let host = Arc::new(Mutex::new(host()));
    host.lock()
        .unwrap()
        .load_in_game(manifest, bytes, &mut game)
        .unwrap();
    Host::attach_to_game(Arc::clone(&host), &mut game);
    for (x, y) in [(2.0, 3.0), (4.0, 7.0)] {
        let value = game
            .run_function(
                &XVal::Str("hElLo_aDd".into()),
                None,
                vec![XVal::Num(x), XVal::Num(y)],
                None,
                RunCtx::default(),
            )
            .unwrap();
        assert_eq!(value, XVal::Num(x + y));
    }
    let saved = host.lock().unwrap().snapshot();
    assert_eq!(saved["hello"].storage["calls"], 2_u64.to_le_bytes());
    let next = Arc::new(Mutex::new(Host::new(None, 777, Duration::ZERO).unwrap()));
    next.lock().unwrap().restore(saved).unwrap();
    next.lock()
        .unwrap()
        .load_in_game(manifest, bytes, &mut game)
        .unwrap();
    Host::attach_to_game(Arc::clone(&next), &mut game);
    assert_eq!(
        game.run_function(
            &XVal::Str("Hello_Add".into()),
            None,
            vec![XVal::Num(9.0), XVal::Num(2.0)],
            None,
            RunCtx::default(),
        )
        .unwrap(),
        XVal::Num(11.0)
    );
    assert_eq!(
        next.lock().unwrap().snapshot()["hello"].storage["calls"],
        3_u64.to_le_bytes()
    );
}
