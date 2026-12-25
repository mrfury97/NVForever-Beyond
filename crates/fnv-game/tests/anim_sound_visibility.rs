//! Script visibility of named animation sounds [design, #5656].

mod common;

use common::{record, sub, tes4, top, z};
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::game::{Game, GameConfig};
use fnv_game::GameData;
use fnv_script::vm::XVal;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use std::path::Path;

const SOUND: FormId = FormId(0x900);
const PLAYER: FormId = FormId::PLAYER_REF;
const SILENT: XVal = XVal::Num(0.0);
const PLAYING: XVal = XVal::Num(1.0);

fn query(g: &mut Game, body: &str) -> XVal {
    g.run_query(&format!("Begin Function {{ }}\n{body}\nEnd"), Default::default()).unwrap()
}

fn visible(g: &mut Game, expected: XVal) {
    assert_eq!(query(g, "SetFunctionValue (IsSoundPlaying TestSound)"), expected);
    assert_eq!(query(g, "SetFunctionValue (IsSoundPlaying TestSound player)"), expected);
}

fn players(g: &mut Game) -> XVal {
    query(g, "SetFunctionValue (GetSoundPlayers TestSound)")
}

fn assert_player_array(g: &mut Game) {
    assert!(matches!(players(g), XVal::Array(_)));
    assert_eq!(query(g, "array_var sources\nlet sources := GetSoundPlayers TestSound\nSetFunctionValue ((ar_Size sources == 1) && (sources[0] == player))"), PLAYING);
}

fn stop_looping(g: &mut Game) -> XVal {
    query(g, "SetFunctionValue (StopSoundLooping TestSound)")
}

#[test]
fn named_animation_sound_visibility_is_isolated_from_other_sound_commands() {
    let bytes = [
        tes4(),
        top(b"NPC_", &record(b"NPC_", 0, 7, &[sub(b"EDID", z("Player"))])),
        top(b"SOUN", &record(b"SOUN", 0, SOUND.0, &[sub(b"EDID", z("TestSound"))])),
    ].concat();
    let plugins = [Plugin::parse(&bytes, "AnimSound.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let schema = Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap();
    let functions = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/script/functions.json"));
    let json = serde_json::from_str(&std::fs::read_to_string(functions).unwrap()).unwrap();
    let refs = RefTable::build(&lo, &schema);
    let forms = FormStore::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, FunctionTable::load(functions).unwrap(), &json, &refs);
    let world = World::new(&forms, &refs, SimConfig::default());
    let mut g = fnv_extender::new_game(&data, world, GameConfig { strict: true, ..GameConfig::default() });

    g.frame = 10;
    g.gaps.sounds.engine_played_anim_key(SOUND, PLAYER, g.frame, 0.5);
    visible(&mut g, SILENT);
    g.frame = 11;
    visible(&mut g, SILENT);
    g.frame = 12;
    visible(&mut g, PLAYING);
    assert_eq!(players(&mut g), SILENT);
    assert_eq!(stop_looping(&mut g), SILENT);
    assert!(g.gaps.sounds.stops.is_empty());

    g.frame = 13;
    g.gaps.sounds.tick(0.25, g.frame);
    visible(&mut g, PLAYING);
    g.frame = 14;
    g.gaps.sounds.tick(0.25, g.frame);
    visible(&mut g, SILENT);

    g.gaps.sounds.engine_played_anim_key(SOUND, PLAYER, g.frame, 0.5);
    g.frame = 16;
    visible(&mut g, PLAYING);
    query(&mut g, "StopSound TestSound");
    visible(&mut g, PLAYING);
    assert!(g.gaps.sounds.stops.is_empty());
    g.frame = 17;
    g.gaps.sounds.tick(0.01, g.frame);
    visible(&mut g, SILENT);

    g.gaps.sounds.engine_played(SOUND, PLAYER, g.frame, 0.5);
    g.frame = 19;
    assert_player_array(&mut g);
    g.gaps.sounds.tick(0.5, g.frame);
    assert_eq!(players(&mut g), SILENT);

    query(&mut g, "player.PlaySound3D TestSound");
    let script_id = g.sound_requests.last().unwrap().id;
    g.frame = 21;
    assert_player_array(&mut g);
    assert_eq!(stop_looping(&mut g), PLAYING);
    assert_eq!(g.gaps.sounds.stops, [(SOUND, script_id)]);
    g.frame = 22;
    visible(&mut g, SILENT);
    assert_eq!(players(&mut g), SILENT);

    // When both routes play the same SOUN, a loop stop still leaves the key visible.
    g.gaps.sounds.engine_played_anim_key(SOUND, PLAYER, g.frame, 0.5);
    query(&mut g, "player.PlaySound3D TestSound");
    g.frame = 24;
    assert_eq!(stop_looping(&mut g), PLAYING);
    g.frame = 25;
    visible(&mut g, PLAYING);
    assert_eq!(players(&mut g), SILENT);
    assert_eq!(stop_looping(&mut g), SILENT);
}
