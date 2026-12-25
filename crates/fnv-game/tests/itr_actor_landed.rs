use fnv_extender::traits::*;
use crate::common::{record, sub, tes4, top, z};
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::{Game, GameData};
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, World};

fn with_game(test: impl FnOnce(Game<'_>)) {
    let player = record(b"NPC_", 0, FormId::PLAYER_BASE.0, &[sub(b"EDID", z("Player"))]);
    let bytes = [tes4(), top(b"NPC_", &player)].concat();
    let plugins = [Plugin::parse(&bytes, "MovementEvent.esm".into()).unwrap()];
    let load = LoadOrder::new(&plugins).unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let schema = Schema::load_dir(root.join("fnv")).unwrap();
    let functions = root.join("script/functions.json");
    let catalog = serde_json::from_slice(&std::fs::read(&functions).unwrap()).unwrap();
    let forms = FormStore::build(&load, &schema);
    let refs = RefTable::build(&load, &schema);
    let data = GameData::build(&load, &schema, FunctionTable::load(&functions).unwrap(), &catalog, &refs);
    test(fnv_extender::new_game(&data, World::new(&forms, &refs, Default::default()), Default::default()));
}

const HANDLER: &str = r#"SetEventHandler "ITR:OnActorLanded" (Begin Function {ref actor, float elapsed}
ref caller
let caller := GetSelf
PrintC "%i|%.3f|%i" actor elapsed caller
End)"#;

#[test]
fn itr_actor_landed_dispatches_actor_and_air_time_without_saved_events() {
    with_game(|mut game| {
        let actor = FormId::PLAYER_REF;
        let before = serde_json::to_value(game.snapshot()).unwrap();
        game.itr_actor_landed(actor, 0.375);
        assert_eq!(serde_json::to_value(game.snapshot()).unwrap(), before);
        assert!(game.console_out.is_empty());

        game.run_source(HANDLER, Default::default()).unwrap();
        game.itr_actor_landed(actor, 0.375);
        assert_eq!(game.console_out, ["00000014|0.375|00000014"]);

        let snapshot = game.snapshot();
        let world = World::restore(game.world.forms, game.world.placed, &snapshot.sim).unwrap();
        let mut restored = fnv_extender::restore(game.data, world, game.cfg, &snapshot).unwrap();
        restored.put_session(game.take_session());
        restored.run_source(HANDLER, Default::default()).unwrap();
        assert!(restored.console_out.is_empty());
        restored.itr_actor_landed(actor, 0.125);
        assert_eq!(restored.console_out, ["00000014|0.125|00000014"]);
    });
}
