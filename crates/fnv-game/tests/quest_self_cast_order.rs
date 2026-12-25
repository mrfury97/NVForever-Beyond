use crate::common::*;
use fnv_esm::{LoadOrder, Plugin, Schema, raw::Subrecord};
use fnv_game::game::{Game, GameConfig, InstKey, RunCtx, event, menus};
use fnv_game::GameData;
use fnv_script::compile::{Env, FormInfo, compile};
use fnv_script::unit::{RefSlot, VarDecl};
use fnv_script::{FunctionTable, vm::XVal};
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};

const QUEST: FormId = FormId(0x801);
const QUEST_SCRIPT: FormId = FormId(0x802);
const EFFECT_SCRIPT: u32 = 0x803;
const MAGIC_EFFECT: u32 = 0x804;
const SPELL: u32 = 0x805;
const QUEST_POV: u32 = 0x806;
const EFFECT_POV: u32 = 0x807;
const ORDINARY_SPELL: u32 = 0x808;
const POISON: u32 = 0x809;
const CHEM: u32 = 0x80A;
const NEXT_BLOCK_POV: u32 = 0x80B;

struct ScriptEnv;

impl Env for ScriptEnv {
    fn form(&self, name: &str) -> Option<FormInfo> {
        let (form, sig) = match name.to_ascii_lowercase().as_str() {
            "playerref" => (FormId::PLAYER_REF.0, *b"ACHR"),
            "fixtureselfspell" => (SPELL, *b"SPEL"),
            "questpov" => (QUEST_POV, *b"GLOB"),
            "effectpov" => (EFFECT_POV, *b"GLOB"),
            "nextblockpov" => (NEXT_BLOCK_POV, *b"GLOB"),
            "testspell" => (ORDINARY_SPELL, *b"SPEL"),
            "testpoison" => (POISON, *b"SPEL"),
            "testchem" => (CHEM, *b"ALCH"),
            _ => return None,
        };
        Some(FormInfo { form, sig })
    }

    fn info(&self, form: u32) -> Option<FormInfo> {
        ["PlayerRef", "FixtureSelfSpell", "QuestPov", "EffectPov", "NextBlockPov", "TestSpell", "TestPoison", "TestChem"].iter().filter_map(|name| self.form(name)).find(|info| info.form == form)
    }

    fn editor_id(&self, _: u32) -> Option<String> { None }
    fn local_form(&self, form: u32) -> Option<u32> { Some(form) }
    fn script_vars(&self, _: u32) -> Option<Vec<VarDecl>> { None }
}

fn named(sig: &[u8; 4], id: u32, name: &str, fields: &[Subrecord]) -> Vec<u8> {
    let edid = sub(b"EDID", z(name));
    record(sig, 0, id, &[&[edid], fields].concat())
}

fn scpt(table: &FunctionTable, id: u32, kind: u16, name: &str, source: &str) -> Vec<u8> {
    let compiled = compile(source, table, &ScriptEnv, None);
    assert!(compiled.errors().next().is_none(), "{:?}", compiled.diags);
    let refs: Vec<_> = compiled.refs.iter().map(|r| match r {
        RefSlot::Form(id) => *id,
        other => panic!("Unexpected reference {other:?}"),
    }).collect();
    named(b"SCPT", id, name, &unit(kind, &compiled.bytes, &[], &refs))
}

fn plugin(table: &FunctionTable, item: &str) -> Vec<u8> {
    let cast = format!("PlayerRef.CastImmediateOnSelf {item}\nset QuestPov to IsPC1stPerson");
    let quest_script = scpt(table, QUEST_SCRIPT.0, 1, "QScript",
        &format!("scn QScript\nBegin GameMode\n{cast}\nEnd\nBegin GameMode\nset NextBlockPov to EffectPov\nset QuestPov to QuestPov + 2\nEnd\nBegin MenuMode 1013\n{cast}\nEnd\nBegin MenuMode 1001\nif QuestPov == 0\n{cast}\nendif\nEnd"));
    let effect_script = scpt(table, EFFECT_SCRIPT, 0x100, "EffectScript",
        "scn EffectScript\nBegin ScriptEffectStart\nset EffectPov to QuestPov\nEnd");
    let mut magic_data = vec![0; 72];
    magic_data[8..12].copy_from_slice(&EFFECT_SCRIPT.to_le_bytes());
    magic_data[64..68].copy_from_slice(&(fnv_game::data::ARCHETYPE_SCRIPT as u32).to_le_bytes());
    let global = |id, name| named(b"GLOB", id, name, &[sub(b"FNAM", vec![b'f']), sub(b"FLTV", 0f32.to_le_bytes().to_vec())]);
    let effects = || [
        sub(b"EFID", u32s(&[MAGIC_EFFECT])),
        sub(b"EFIT", u32s(&[0, 0, 1, 0, u32::MAX])),
    ];
    let spell = |id, name, kind| {
        let mut fields = vec![sub(b"SPIT", u32s(&[kind, 0, 0, 0]))];
        fields.extend(effects());
        named(b"SPEL", id, name, &fields)
    };
    [
        tes4(),
        top(b"QUST", &named(b"QUST", QUEST.0, "FixturePovQuest", &[sub(b"SCRI", u32s(&[QUEST_SCRIPT.0]))])),
        top(b"SCPT", &[quest_script, effect_script].concat()),
        top(b"MGEF", &named(b"MGEF", MAGIC_EFFECT, "AnimationEffect", &[sub(b"DATA", magic_data)])),
        top(b"SPEL", &[
            spell(SPELL, "FixtureSelfSpell", 0),
            spell(ORDINARY_SPELL, "TestSpell", 0),
            spell(POISON, "TestPoison", 5),
        ].concat()),
        top(b"ALCH", &named(b"ALCH", CHEM, "TestChem", &effects())),
        top(b"GLOB", &[global(QUEST_POV, "QuestPov"), global(EFFECT_POV, "EffectPov"), global(NEXT_BLOCK_POV, "NextBlockPov")].concat()),
    ].concat()
}

#[test]
fn player_self_cast_effect_waits_until_both_game_mode_blocks_finish() {
    check_cast("FixtureQuests.esp", "FixtureSelfSpell", true, false, 3.0);
    check_cast("FixtureQuests.esp", "FixtureSelfSpell", false, false, 2.0);
    for item in ["TestSpell", "TestPoison", "TestChem"] {
        check_cast("MoreFixtureQuests.esp", item, true, false, 3.0);
    }
}

#[test]
fn start_menu_player_self_cast_remains_synchronous() {
    check_cast("FixtureQuests.esp", "FixtureSelfSpell", true, true, 0.0);
}

#[test]
fn message_menu_player_self_cast_waits_for_gameplay_to_resume() {
    with_cast_fixture("FixtureQuests.esp", "FixtureSelfSpell", |game| {
        game.set_first_person(true);
        game.quest(QUEST).running = true;
        game.quest(QUEST).delay = Some(0.001);
        game.show_box_buttons(FormId(0x901), 1);
        game.show_box_buttons(FormId(0x902), 1);

        game.tick();
        assert_eq!(game.world.global(FormId(QUEST_POV)).unwrap(), 1.0);
        assert!(game.effects.is_empty(), "the quest ran while the box was open");
        assert_eq!(game.open_menu_code(), Some(menus::MESSAGE));

        game.close_menu();
        game.tick();
        assert_eq!(game.open_menu_code(), Some(menus::MESSAGE));
        assert!(game.effects.is_empty(), "another message is still open");

        game.quest(QUEST).running = false;
        game.close_menu();
        assert!(game.effects.is_empty(), "the menu close handler does not apply the cast");
        game.tick();
        assert_eq!(game.world.global(FormId(EFFECT_POV)).unwrap(), 1.0);
        assert_eq!(game.effects.len(), 1);
        assert_eq!(game.next_effect, 2);
        game.tick();
        assert_eq!(game.next_effect, 2, "the queued cast ran only once");
    });
}

fn with_cast_fixture(name: &str, item: &str, run: impl FnOnce(&mut Game<'_>)) {
    let schemas = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let schema = Schema::load_dir(schemas.join("fnv")).unwrap();
    let functions = schemas.join("script/functions.json");
    let catalogue = serde_json::from_slice(&std::fs::read(&functions).unwrap()).unwrap();
    let bytes = plugin(&FunctionTable::load(&functions).unwrap(), item);
    let plugins = [Plugin::parse(&bytes, name.into()).unwrap()];
    let order = LoadOrder::new(&plugins).unwrap();
    let forms = FormStore::build(&order, &schema);
    let refs = RefTable::build(&order, &schema);
    let data = GameData::build(&order, &schema, FunctionTable::load(&functions).unwrap(), &catalogue, &refs);
    let mut game = fnv_extender::new_game(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig { strict: true, ..Default::default() });
    run(&mut game);
}

fn check_cast(name: &str, item: &str, first_person: bool, side_menu: bool, expected: f64) {
    with_cast_fixture(name, item, |game| {
        game.set_first_person(first_person);
        game.run_query("Begin Function {}\nset QuestPov to 1 - IsPC1stPerson\nset EffectPov to -1\nEnd", Default::default()).unwrap();
        if side_menu {
            game.quest(QUEST).running = true;
            game.page_tick(menus::START);
        } else {
            assert!(game.run_event(InstKey::Quest { quest: QUEST }, QUEST_SCRIPT, event::GAME_MODE, None,
                RunCtx { quest: Some(QUEST), ..Default::default() }));
        }
        if !side_menu {
            assert_eq!(game.run_query("Begin Function {}\nSetFunctionValue NextBlockPov\nEnd", Default::default()).unwrap(),
                XVal::Num(-1.0), "the second GameMode block must run before the queued cast");
        }
        assert_eq!(game.run_query("Begin Function {}\nSetFunctionValue EffectPov\nEnd", Default::default()).unwrap(), XVal::Num(expected), "{name} first-person={first_person}");
        assert_eq!(game.effects.len(), 1, "{name} {item} side-menu={side_menu}");
    });
}
