//! #5795: a container's lid sequence, reported by the engine, counts for IsAnimPlaying.
//! Owned record/instance/session fixture; no process-wide roots, environment or modes
//! are changed, so this belongs in the combined integration binary.
use crate::common;
use common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::{GameData, anims::OPEN_GROUP, game::{Game, GameConfig}};
use fnv_script::{FunctionTable, vm::XVal};
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};

#[test]
fn a_container_whose_lid_plays_answers_is_anim_playing() {
    let base = record(b"CONT",0,0x800,&[sub(b"EDID",z("OwnTrunk"))]);
    let reference = record(b"REFR",0x400,0x804,&[sub(b"EDID",z("OwnTrunkRef")),sub(b"NAME",0x800u32.to_le_bytes().to_vec()),sub(b"DATA",vec![0;24])]);
    let cell = record(b"CELL",0,0x805,&[sub(b"EDID",z("OwnCell")),sub(b"DATA",vec![1])]);
    let placed = group(0x805u32.to_le_bytes(),6,&group(0x805u32.to_le_bytes(),9,&reference));
    let bytes = [tes4(),top(b"CONT",&base),top(b"CELL",&group(0i32.to_le_bytes(),2,&group(0i32.to_le_bytes(),3,&[cell,placed].concat())))].concat();
    let plugins = vec![Plugin::parse(&bytes,"Own.esm".into()).unwrap()];
    let order = LoadOrder::new(&plugins).unwrap();
    let schema = Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"),"/../../schemas/fnv")).unwrap();
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json");
    let json = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let forms = FormStore::build(&order,&schema);
    let refs = RefTable::build(&order,&schema);
    let data = GameData::build(&order,&schema,FunctionTable::load(&path).unwrap(),&json,&refs);
    let mut game = fnv_extender::new_game(&data,World::new(&forms,&refs,SimConfig::default()),GameConfig {strict:true,..Default::default()});
    let query = |game: &mut Game<'_>| game.run_query("ref absent\nBegin Function {}\nSetFunctionValue OwnTrunkRef.IsAnimPlaying\nEnd",Default::default()).unwrap();
    assert_eq!(query(&mut game),XVal::Num(0.0),"a closed trunk plays nothing");
    // nvf-play's container_anim reports the lid's Open while it plays.
    let open = game.anim_group_code("Open").unwrap_or(OPEN_GROUP);
    game.anims.set_playing(FormId(0x804),Some(open));
    assert_eq!(query(&mut game),XVal::Num(1.0),"the lid's Open plays");
    game.anims.set_playing(FormId(0x804),None);
    assert_eq!(query(&mut game),XVal::Num(0.0),"the Open has ended");
}
