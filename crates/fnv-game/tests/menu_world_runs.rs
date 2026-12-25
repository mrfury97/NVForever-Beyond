//! A co-op game where another player is still in play: a menu of this player does not stop
//! game time (`Game::world_runs_in_menu`, `Game::time_held`).

use crate::common;

use common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::game::{Game, GameConfig};
use fnv_game::GameData;
use fnv_script::FunctionTable;
use fnv_sim::{FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;

fn with_game(check: impl FnOnce(&mut Game)) {
    let plugins = vec![Plugin::parse(&tes4(), "Menu.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let schema = Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap();
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json");
    let j: Json = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    let table = FunctionTable::load(&p).unwrap();
    let forms: FormStore = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, table, &j, &refs);
    let world = World::new(&forms, &refs, SimConfig::default());
    let mut g = fnv_extender::new_game(&data, world, GameConfig::default());
    check(&mut g);
}

#[test]
fn a_menu_holds_game_time_unless_another_player_is_in_play() {
    with_game(|g| {
        g.menu = Some(1001);
        assert!(g.in_menu() && g.time_held() && g.paused());
        let t = g.time;
        g.tick();
        assert_eq!(g.time, t, "single player: game time stands still in a menu");

        g.world_runs_in_menu = true;
        assert!(g.in_menu(), "the menu is still open");
        assert!(!g.time_held() && !g.paused());
        g.tick();
        assert!(g.time > t, "co-op, another player in play: game time runs under the menu");

        g.loading = true;
        assert!(g.paused(), "a loading screen holds regardless");
    });
}
