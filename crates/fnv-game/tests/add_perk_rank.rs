//! AddPerk returns the rank the target holds after the call, as the challenge reward
//! scripts use it (the result stored and passed to a ShowMessage naming the rank)
//! [hypothesis, #9168]: a made-up three-rank perk given through a compiled line.
use crate::common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::game::{Game, GameConfig};
use fnv_game::GameData;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};

const RANKED: u32 = 0x800;

fn with_game(test: impl FnOnce(&mut Game)) {
    let perk = record(
        b"PERK",
        0,
        RANKED,
        &[sub(b"EDID", z("TestRankedPerk")), sub(b"FULL", z("Ranked")), sub(b"DATA", vec![0, 1, 3, 1, 0])],
    );
    let bytes = [tes4(), top(b"PERK", &perk)].concat();
    let plugins = [Plugin::parse(&bytes, "AddPerkRank.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let schema = Schema::load_dir(root.join("fnv")).unwrap();
    let functions = root.join("script/functions.json");
    let json = serde_json::from_slice(&std::fs::read(&functions).unwrap()).unwrap();
    let table = FunctionTable::load(&functions).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, table, &json, &refs);
    assert_eq!(data.perks[&FormId(RANKED)].ranks, 3, "the synthetic perk has three ranks");
    let mut g = fnv_extender::new_game(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());
    test(&mut g);
}

fn line(g: &mut Game, src: &str) -> Option<String> {
    g.run_console_line(src, Default::default()).unwrap().value
}

#[test]
fn add_perk_returns_the_rank_now_held() {
    with_game(|g| {
        line(g, "short rank");
        let mut ranks = Vec::new();
        for _ in 0..4 {
            line(g, "set rank to player.AddPerk TestRankedPerk");
            ranks.push(line(g, "rank"));
        }
        let one = |n: &str| Some(n.to_string());
        // Ranks 1, 2, 3, and the last rank again once the perk has no more to give.
        assert_eq!(ranks, [one("1"), one("2"), one("3"), one("3")]);
        assert_eq!(g.player.perks.get(&FormId(RANKED)), Some(&3));
        // HasPerk afterwards still answers whether the perk is held.
        assert_eq!(line(g, "player.HasPerk TestRankedPerk"), one("1"));
    });
}
