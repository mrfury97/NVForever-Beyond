use fnv_extender::traits::*;
use crate::common::{record, sub, tes4, top, z};
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::GameData;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, World};

#[test]
fn itr_radio_track_distinguishes_paths_stations_and_radio_off() {
    let player = record(b"NPC_", 0, FormId::PLAYER_BASE.0, &[sub(b"EDID", z("Player"))]);
    let bytes = [tes4(), top(b"NPC_", &player)].concat();
    let plugins = [Plugin::parse(&bytes, "ItrRadioTrack.esm".into()).unwrap()];
    let load = LoadOrder::new(&plugins).unwrap();
    let schema = Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap();
    let functions = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/script/functions.json"));
    let catalog = serde_json::from_slice(&std::fs::read(functions).unwrap()).unwrap();
    let forms = FormStore::build(&load, &schema);
    let refs = RefTable::build(&load, &schema);
    let data = GameData::build(&load, &schema, FunctionTable::load(functions).unwrap(), &catalog, &refs);
    let mut g = fnv_extender::new_game(&data, World::new(&forms, &refs, Default::default()), Default::default());
    let track = (FormId(0x801), FormId(0x811), "radio/a.wav", false);
    g.report_itr_radio_track(Some(track));
    assert!(g.console_out.is_empty());
    let handler = r#"SetEventHandler "ITR:OnRadioTrackChange" (Begin Function {string_var file, int injected}
PrintC "%z|%g" file injected
End)"#;
    g.run_source(handler, Default::default()).unwrap();

    g.report_itr_radio_track(Some(track));
    g.report_itr_radio_track(Some(track));
    assert_eq!(g.console_out, ["radio/a.wav|0"]);
    let ordinary = (track.0, track.1, "radio/b.wav", false);
    let injected = (ordinary.0, ordinary.1, ordinary.2, true);
    g.report_itr_radio_track(Some(ordinary));
    g.report_itr_radio_track(Some(injected));
    g.report_itr_radio_track(Some(injected));
    g.report_itr_radio_track(Some((FormId(0x802), injected.1, injected.2, true)));
    g.report_itr_radio_track(None);
    g.report_itr_radio_track(None);
    g.report_itr_radio_track(Some(track));
    assert_eq!(&g.console_out[1..], [
        "radio/b.wav|0", "radio/b.wav|1", "radio/b.wav|1", "|0", "radio/a.wav|0",
    ]);

    let snapshot = g.snapshot();
    let world = World::restore(g.world.forms, g.world.placed, &snapshot.sim).unwrap();
    let mut loaded = fnv_extender::restore(g.data, world, g.cfg, &snapshot).unwrap();
    loaded.put_session(g.take_session());
    // Lambda handlers belong to the old game, so register a fresh listener.
    loaded.run_source(handler, Default::default()).unwrap();
    loaded.report_itr_radio_track(Some(track));
    assert_eq!(loaded.console_out, ["radio/a.wav|0"]);
}
