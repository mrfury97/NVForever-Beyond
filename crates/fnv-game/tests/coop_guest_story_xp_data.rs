//! A co-op guest leaves the official masters' story quests to the host (`Game::story_plugins`,
//! set from the load order by `Game::new`), over FalloutNV.esm's own records:
//! - `Game::new` with `FalloutNV.esm` populates `story_plugins` with `[0]`;
//! - a replication guest (`coop_guest` and `world_logic_off`) whose own state has `VMQ01` at
//!   stage 50 and receives note `VMQ01JessupNote` (`0x00116FF9`) does not run `VMQ01QuestScript`
//!   itself, so `VMQ01` stays at stage 50 and the guest awards itself no XP;
//! - when the host completes `VMQ01` at stage 100 (and even if that stage is re-fired), the
//!   host's `RewardLedger` emits the reward once and the guest's XP rises by that reward once.
//!
//! Needs the game data, never in the repository: set `FNVLAB_DATA_DIR` to the game's
//! `Data` folder. Without it the test prints why it was skipped and passes.

use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::coop_rewards::{AFTER, SCRIPT_XP, WAIT};
use fnv_game::game::{Game, GameConfig};
use fnv_game::GameData;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;
use std::path::{Path, PathBuf};

/// `VMQ01JessupNote` in `FalloutNV.esm` (`NOTE 0x00116FF9`).
const JESSUP_NOTE: FormId = FormId(0x0011_6FF9);

fn data_dir() -> Option<PathBuf> {
    nvf_test_data::data_dir()
}

struct Loaded {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn load(dir: &Path) -> Loaded {
    let plugins = [Plugin::open(dir.join("FalloutNV.esm")).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let schema = Schema::load_dir(root.join("schemas/fnv")).unwrap();
    let fp = root.join("schemas/script/functions.json");
    let j: Json = serde_json::from_str(&std::fs::read_to_string(&fp).unwrap()).unwrap();
    let table = FunctionTable::load(&fp).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, table, &j, &refs);
    Loaded { data, forms, refs }
}

fn guest(l: &Loaded) -> Game<'_> {
    let world = World::new(&l.forms, &l.refs, SimConfig::default());
    let mut g = fnv_extender::new_game(&l.data, world, GameConfig::default());
    g.new_game();
    g.coop_guest = true;
    g.world_logic_off = true;
    g
}

#[test]
fn a_guest_game_knows_the_official_masters_as_the_story() {
    let Some(dir) = data_dir() else { return };
    let l = load(&dir);
    let g = guest(&l);
    assert_eq!(g.story_plugins, vec![0], "Game::new marks FalloutNV.esm (index 0) as a story plugin");
}

#[test]
fn a_guest_does_not_run_the_story_quest_script_itself() {
    let Some(dir) = data_dir() else { return };
    let l = load(&dir);
    let vmq01 = l.data.by_edid("VMQ01").expect("VMQ01 is in FalloutNV.esm");
    assert_eq!(l.data.by_edid("VMQ01JessupNote"), Some(JESSUP_NOTE), "VMQ01JessupNote matches 0x00116FF9");
    let mut g = guest(&l);
    assert!(g.set_stage(vmq01, 50), "VMQ01 stage 50 is set");
    assert_eq!(g.quest_state(vmq01).stage(), 50);
    let xp0 = g.player.xp;
    assert!(g.file_note(JESSUP_NOTE), "VMQ01JessupNote is filed with the player's notes");
    let delay = l.data.quests[&vmq01].script_delay();
    let frames = ((delay / g.cfg.frame_seconds).ceil() as usize + 5).max(120);
    for _ in 0..frames {
        g.tick();
    }
    assert_eq!(g.quest_state(vmq01).stage(), 50, "the guest does not run VMQ01QuestScript to advance VMQ01");
    assert_eq!(g.player.xp, xp0, "the guest awards itself no XP for VMQ01");
}

#[test]
fn a_host_reward_arrives_once() {
    let Some(dir) = data_dir() else { return };
    let l = load(&dir);
    let vmq01 = l.data.by_edid("VMQ01").expect("VMQ01 is in FalloutNV.esm");

    let mut host = fnv_extender::new_game(&l.data, World::new(&l.forms, &l.refs, SimConfig::default()), GameConfig::default());
    host.new_game();
    host.coop_rewards.on = true;

    let mut g = guest(&l);
    let xp0 = g.player.xp;

    let host_xp0 = host.player.xp;
    assert!(host.set_stage(vmq01, 100), "host sets VMQ01 stage 100");
    assert!(!host.set_stage(vmq01, 100), "re-firing VMQ01 stage 100 is ignored");
    let expected = host.player.xp - host_xp0;
    assert!(expected > 0.0, "VMQ01 stage 100 awards XP on the host");

    let due = host.coop_rewards.due(host.frame + AFTER);
    assert_eq!(due.len(), 1, "host emits one reward for VMQ01: {due:?}");
    assert_eq!(due[0].quest, vmq01);
    assert_eq!(due[0].xp, expected);
    for r in &due {
        if g.coop_takes_quest((r.quest != SCRIPT_XP).then_some(r.quest)) && !g.coop_reward_done_here(r.quest) {
            assert_eq!(g.take_coop_quest_reward(r.quest, r.xp, r.caps).unwrap(), Some(r.xp));
            // A duplicate delivery (e.g. catch-up replay alongside live delivery) lands once.
            assert_eq!(g.take_coop_quest_reward(r.quest, r.xp, r.caps).unwrap(), None);
        }
    }
    assert!(host.coop_rewards.due(host.frame + AFTER + WAIT + 1).is_empty(), "no second reward is due");
    assert_eq!(g.player.xp, xp0 + expected, "guest XP rose by exactly the reward once");

    assert!(g.coop_host_quest_ended(vmq01, false), "host completion notice is accepted once");
    assert!(!g.coop_host_quest_ended(vmq01, false), "repeated host completion notice is ignored");
}
