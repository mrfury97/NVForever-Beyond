use crate::common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::{Game, GameConfig, GameData};
use fnv_script::{vm::XVal, FunctionTable};
use fnv_sim::{FormId, FormStore, RefTable, World};

pub const NPC: FormId = FormId(0x310);
pub const PLAYER: FormId = FormId::PLAYER_REF;

pub fn with_game(test: impl FnOnce(&mut Game<'_>)) {
    let npc = |id, name| record(b"NPC_", 0, id, &[sub(b"EDID", z(name))]);
    let actors = [npc(7, "Player"), npc(0x800, "CombatNPCBase")].concat();
    let placed = record(b"ACHR", 0, NPC.0, &[
        sub(b"EDID", z("CombatNPC")),
        sub(b"NAME", u32s(&[0x800])),
        sub(b"DATA", vec![0; 24]),
    ]);
    let cell = 0x200u32;
    let cell_record = record(b"CELL", 0, cell, &[sub(b"DATA", vec![1])]);
    let children = group(cell.to_le_bytes(), 6, &group(cell.to_le_bytes(), 9, &placed));
    let bytes = [
        tes4(),
        top(b"NPC_", &actors),
        top(b"CELL", &group([0; 4], 2, &group([0; 4], 3, &[cell_record, children].concat()))),
    ].concat();
    let plugins = [Plugin::parse(&bytes, "ItrCombat.esm".into()).unwrap()];
    let load = LoadOrder::new(&plugins).unwrap();
    let schemas = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let schema = Schema::load_dir(schemas.join("fnv")).unwrap();
    let functions = schemas.join("script/functions.json");
    let json = serde_json::from_slice(&std::fs::read(&functions).unwrap()).unwrap();
    let table = FunctionTable::load(&functions).unwrap();
    let forms = FormStore::build(&load, &schema);
    let refs = RefTable::build(&load, &schema);
    let data = GameData::build(&load, &schema, table, &json, &refs);
    let mut game = fnv_extender::new_game(&data, World::new(&forms, &refs, Default::default()), GameConfig { strict: true, ..Default::default() });
    game.world.get(PLAYER).unwrap().cell = Some(FormId(cell));
    game.set_loaded([FormId(cell)].into_iter().collect());
    test(&mut game);
}

pub fn run(game: &mut Game<'_>, body: &str) -> XVal {
    game.run_query(&format!("Begin Function {{}}\n{body}\nEnd"), Default::default())
        .unwrap_or_else(|error| panic!("{body}: {error}"))
}

pub fn listen(game: &mut Game<'_>, event: &str, params: &str, body: &str) {
    assert_eq!(
        run(game, &format!(r#"SetFunctionValue (SetEventHandler "{event}" (Begin Function {{{params}}}
{body}
End))"#)),
        XVal::Num(1.0),
    );
}
