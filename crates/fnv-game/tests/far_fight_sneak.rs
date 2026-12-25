//! Who fights the player for the sneak word's `[COMBAT]` and the level-up gate
//! (`Game::fights_player`, `Game::hunts_player`, #8268): an actor in Combat with the player
//! in the player's loaded space; not one left in Combat in a cell that is not loaded, nor
//! one in no cell (a persistent Powder Ganger 50,000 units off held the word at Black
//! Mountain). A cell-less actor whose own placement is the player's interior and that
//! stands within reach of the player does fight it (#9285: a script-enabled persistent
//! super mutant of the player's cell fought it "in no cell" and the word stayed
//! `[HIDDEN]`).

use crate::common;

use common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::awareness::{State, Target};
use fnv_game::detection::Band;
use fnv_game::experience;
use fnv_game::game::{Game, GameConfig};
use fnv_game::GameData;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;

const NPC: u32 = 0x800;
/// A fighter in the player's cell, one in a cell that is not loaded, and one whose cell
/// is lost ("in no cell", the report).
const NEAR: FormId = FormId(0x301);
const FAR: FormId = FormId(0x302);
const NOWHERE: FormId = FormId(0x303);
/// A persistent, initially disabled fighter and searcher of the player's cell (the
/// report's two super mutants), and one of the far cell.
const BOSS: FormId = FormId(0x304);
const HENCHMAN: FormId = FormId(0x305);
const ELSEWHERE: FormId = FormId(0x306);
const HERE: u32 = 0x200;
const AWAY: u32 = 0x210;

fn acbs() -> fnv_esm::raw::Subrecord {
    let mut d = 0u32.to_le_bytes().to_vec();
    d.extend([0u8; 16]);
    d.extend(0i16.to_le_bytes());
    d.extend(0u16.to_le_bytes());
    sub(b"ACBS", d)
}

fn npc(fid: u32, edid: &str) -> Vec<u8> {
    record(b"NPC_", 0, fid, &[sub(b"EDID", z(edid)), acbs(), sub(b"DATA", [100i32.to_le_bytes().to_vec(), vec![5; 7]].concat())])
}

fn placed(fid: FormId, x: f32) -> Vec<u8> {
    placed_flagged(fid, x, 0)
}

/// Persistent (0x400) and Initially Disabled (0x800), the report's flags 0xC00.
const PERSISTENT_DISABLED: u32 = 0xC00;

fn placed_flagged(fid: FormId, x: f32, flags: u32) -> Vec<u8> {
    let data = [x, 0.0, 0.0, 0.0, 0.0, 0.0].iter().flat_map(|v| v.to_le_bytes()).collect();
    record(b"ACHR", flags, fid.0, &[sub(b"NAME", NPC.to_le_bytes().to_vec()), sub(b"DATA", data)])
}

fn cell(fid: u32, edid: &str, refs: &[u8]) -> Vec<u8> {
    let c = record(b"CELL", 0, fid, &[sub(b"EDID", z(edid))]);
    [c, group(fid.to_le_bytes(), 6, &group(fid.to_le_bytes(), 9, refs))].concat()
}

fn plugin_bytes() -> Vec<u8> {
    let npcs = [npc(0x7, "Player"), npc(NPC, "TestNpc")].concat();
    let here = cell(
        HERE,
        "TestHere",
        &[placed(NEAR, 300.0), placed(NOWHERE, 600.0), placed_flagged(BOSS, 400.0, PERSISTENT_DISABLED), placed_flagged(HENCHMAN, 500.0, PERSISTENT_DISABLED)].concat(),
    );
    let away = cell(AWAY, "TestAway", &[placed(FAR, 0.0), placed_flagged(ELSEWHERE, 400.0, PERSISTENT_DISABLED)].concat());
    let cells = [here, away].concat();
    [tes4(), top(b"NPC_", &npcs), top(b"CELL", &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &cells)))].concat()
}

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn fixture() -> Fixture {
    let plugins = vec![Plugin::parse(&plugin_bytes(), "FarFight.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let schema = Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap();
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json");
    let j: Json = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    let table = FunctionTable::load(&p).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, table, &j, &refs);
    Fixture { data, forms, refs }
}

/// A game with the player in HERE.
fn game(f: &Fixture) -> Game<'_> {
    let world = World::new(&f.forms, &f.refs, SimConfig::default());
    let mut g = fnv_extender::new_game(&f.data, world, GameConfig::default());
    g.new_game();
    g.player_entered(Some(FormId(HERE)));
    g
}

/// `r` is in Combat with the player, as a StartCombat leaves it before any measurement.
fn fights(g: &mut Game, r: FormId) {
    let a = g.awareness.actors.entry(r).or_default();
    a.state = State::Combat;
    a.fighting = Some(FormId::PLAYER_REF);
    a.targets.insert(FormId::PLAYER_REF, Target { band: Band::Detected, value: 100.0, at: [0.0; 3], detected: Some(0.0), hidden_since: None });
    a.scripted.insert(FormId::PLAYER_REF);
    assert_eq!(g.combat_target_of(r), Some(FormId::PLAYER_REF));
}

#[test]
fn a_fight_out_of_the_loaded_area_is_not_the_players_danger() {
    let f = fixture();
    let mut g = game(&f);
    assert!(g.loaded_cells.contains(&FormId(HERE)) && !g.loaded_cells.contains(&FormId(AWAY)));
    // Far off in a cell that is not loaded: no [COMBAT], no hold on the level-up.
    fights(&mut g, FAR);
    assert!(!g.fights_player(FAR) && !g.hunts_player(FAR));
    assert_eq!(experience::hunters(&g), 0);
    // In no cell at all, 50,000 units off (the report's "in no cell"): though its
    // placement is the player's cell, it does not stand there.
    {
        let n = g.world.get(NOWHERE).unwrap();
        (n.cell, n.pos) = (None, [50_000.0, 0.0, 0.0]);
    }
    fights(&mut g, NOWHERE);
    assert!(!g.fights_player(NOWHERE) && !g.hunts_player(NOWHERE));
    assert_eq!(experience::hunters(&g), 0);
    // One in the player's own cell is a fight.
    fights(&mut g, NEAR);
    assert!(g.fights_player(NEAR) && g.hunts_player(NEAR));
    assert_eq!(experience::hunters(&g), 1);
    // The far one's cell loaded (the player went there): its fight counts again.
    g.player_entered(Some(FormId(AWAY)));
    assert!(g.loaded_cells.contains(&FormId(AWAY)));
    assert!(g.fights_player(FAR));
}

/// A foe PlaceAtMe put beside a player outdoors has the player's cell, which can be none
/// (smoke `hud-sneak-left-behind`): it fights the player when it stands within the loaded
/// reach; one in no cell 50,000 units off (the report's Powder Ganger) still does not.
#[test]
fn a_cellless_foe_beside_a_cellless_player_is_a_fight() {
    let f = fixture();
    let mut g = game(&f);
    {
        let p = g.world.get(FormId::PLAYER_REF).unwrap();
        (p.cell, p.pos) = (None, [0.0; 3]);
    }
    {
        let n = g.world.get(NOWHERE).unwrap();
        (n.cell, n.pos) = (None, [600.0, 0.0, 0.0]);
    }
    fights(&mut g, NOWHERE);
    assert!(g.fights_player(NOWHERE) && g.hunts_player(NOWHERE));
    {
        let r = g.world.get(FAR).unwrap();
        (r.cell, r.pos) = (None, [50_000.0, 0.0, 0.0]);
    }
    fights(&mut g, FAR);
    assert!(!g.fights_player(FAR));
    // A created actor the world in hand does not hold (the engine has lent the live
    // world out): where it stands is unknown, so its fight counts.
    let created = FormId(0xFF00_0000);
    fights(&mut g, created);
    assert!(g.fights_player(created));
}

/// `r` searches for the player (Alert, the player on its target list), as an ally's fight
/// leaves it (#9285's report: "saw an ally fight the player").
fn searches(g: &mut Game, r: FormId) {
    let a = g.awareness.actors.entry(r).or_default();
    a.state = State::Alert;
    a.targets.insert(FormId::PLAYER_REF, Target { band: Band::Noticed, value: -10.0, at: [0.0; 3], detected: Some(0.0), hidden_since: None });
}

/// `r`, enabled by a script, has no game-side cell (#9285's "in no cell"), standing at `x`.
fn enabled_in_no_cell(g: &mut Game, r: FormId, x: f32) {
    assert!(!g.present(r), "{r} starts initially disabled");
    g.world.set_enabled(r, true).unwrap();
    let s = g.world.get(r).unwrap();
    (s.cell, s.pos) = (None, [x, 0.0, 0.0]);
    assert!(g.present(r) && g.cell_of(r).is_none());
}

/// #9285: persistent, initially disabled super mutants of the player's interior, enabled
/// by a script and in no game-side cell: the one fighting the player is its danger
/// (`[DANGER]`), the one searching for it its caution (`[CAUTION]`). One of another
/// interior, in no cell, is neither: its position is in another cell's frame.
#[test]
fn a_cellless_foe_of_the_players_interior_fights_and_searches_it() {
    let f = fixture();
    let mut g = game(&f);
    assert!(g.world.placed.world_of(FormId(HERE)).is_none(), "HERE is an interior");
    let at = 100.0;
    {
        let p = g.world.get(FormId::PLAYER_REF).unwrap();
        (p.cell, p.pos) = (Some(FormId(HERE)), [at, 0.0, 0.0]);
    }
    enabled_in_no_cell(&mut g, BOSS, at + 400.0);
    enabled_in_no_cell(&mut g, HENCHMAN, at + 500.0);
    // Neither yet: [HIDDEN].
    assert!(!g.fights_player(BOSS) && !g.searches_for_player(HENCHMAN));
    fights(&mut g, BOSS);
    assert!(g.fights_player(BOSS) && g.hunts_player(BOSS), "[DANGER] from the cell-less fighter");
    searches(&mut g, HENCHMAN);
    assert!(!g.fights_player(HENCHMAN) && g.searches_for_player(HENCHMAN), "[CAUTION] from the cell-less searcher");
    assert_eq!(experience::hunters(&g), 2);
    // The fighter loses sight and searches (Combat -> Lost): still [CAUTION].
    g.awareness.actors.get_mut(&BOSS).unwrap().state = State::Lost;
    assert!(!g.fights_player(BOSS) && g.searches_for_player(BOSS));

    // Of the far interior, enabled, in no cell and standing at the same coordinates in its
    // own frame: really out of play, it neither fights nor (disabled again) searches.
    enabled_in_no_cell(&mut g, ELSEWHERE, at + 400.0);
    fights(&mut g, ELSEWHERE);
    assert!(!g.fights_player(ELSEWHERE) && !g.hunts_player(ELSEWHERE));
    g.world.set_enabled(ELSEWHERE, false).unwrap();
    searches(&mut g, ELSEWHERE);
    assert!(!g.fights_player(ELSEWHERE) && !g.searches_for_player(ELSEWHERE));
    // The fighter of the player's cell out of reach: its position cannot be beside the
    // player, so its fight does not count either (#8268 kept indoors).
    fights(&mut g, BOSS);
    g.world.get(BOSS).unwrap().pos = [at + 50_000.0, 0.0, 0.0];
    assert!(!g.fights_player(BOSS));
}
