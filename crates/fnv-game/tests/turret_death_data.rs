//! The actors of the masters that blow up when shot dead (`Game::blows_up_on_death`, #8149,
//! #9129, docs/spec-notes/turret-death.md §2-3): the creatures whose records carry a
//! destruction stage, the turrets' one 0 % stage with `EyebotExplosion` and
//! `RobotGoreBits01`. Needs the game data,
//! which is never in the repository: set `FNVLAB_DATA_DIR` (the parity lab's `data_dir`) to
//! the game's `Data` folder. Without it, or without the ten masters there, the test prints
//! why it was skipped and passes.

use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::game::GameConfig;
use fnv_game::GameData;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;
use std::collections::BTreeSet;
use std::path::Path;

const MASTERS: [&str; 10] = [
    "FalloutNV.esm",
    "DeadMoney.esm",
    "HonestHearts.esm",
    "OldWorldBlues.esm",
    "LonesomeRoad.esm",
    "GunRunnersArsenal.esm",
    "ClassicPack.esm",
    "MercenaryPack.esm",
    "TribalPack.esm",
    "CaravanPack.esm",
];

/// Every placed actor of the masters that blows up on death is a creature with a destruction
/// stage; the turrets have one 0 % stage that disables them, with `EyebotExplosion` 0x7078A
/// and 3 (ceiling, Mark II/IV) or 5 (Mark VI) `RobotGoreBits01` 0xB8FF4, Hidden Valley's
/// `NVCrTurret03Steel` `HVTurretExplosion` 0xCDA77; the Mark IV whose `DEST` has no stage
/// does not blow up [observed: batch o46, turret-death.md §2].
#[test]
fn the_masters_actors_that_blow_up_are_their_destruction_stages() {
    let Some(dir) = nvf_test_data::data_dir_with(&MASTERS) else { return };
    let plugins: Vec<Plugin> = MASTERS.iter().map(|m| Plugin::open(dir.join(m)).unwrap()).collect();
    let lo = LoadOrder::new(&plugins).unwrap();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let schema = Schema::load_dir(root.join("schemas/fnv")).unwrap();
    let fp = root.join("schemas/script/functions.json");
    let j: Json = serde_json::from_str(&std::fs::read_to_string(&fp).unwrap()).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, FunctionTable::load(&fp).unwrap(), &j, &refs);
    let world = World::new(&forms, &refs, SimConfig::default());
    let mut g = fnv_extender::new_game(&data, world, GameConfig::default());
    g.new_game();

    let placed: Vec<FormId> = refs.refs.keys().copied().collect();
    let bases: BTreeSet<String> = placed.into_iter().filter(|&r| g.blows_up_on_death(r)).map(|r| data.name(refs.refs[&r].base)).collect();
    println!("{} bases blow up on death: {bases:?}", bases.len());
    assert!(bases.iter().any(|b| b.to_ascii_lowercase().contains("turret")), "the turrets");

    const EYEBOT_EXPLOSION: FormId = FormId(0x0007_078A);
    const HV_EXPLOSION: FormId = FormId(0x000C_DA77);
    const ROBOT_GORE_BITS: FormId = FormId(0x000B_8FF4);
    let stage = |edid: &str| {
        let base = data.by_edid(edid).unwrap_or_else(|| panic!("{edid}"));
        let def = g.destruction(base).unwrap_or_else(|| panic!("{edid} has destruction data"));
        assert_eq!(def.stages.len(), 1, "{edid}: one stage");
        let s = def.stages[0].clone();
        assert_eq!((s.health_percent, s.flags & 2), (0, 2), "{edid}: at 0 %, Disable");
        (s.explosion, s.debris, s.debris_count)
    };
    for (edid, explosion, count) in [
        ("CrTurretCeiling01", EYEBOT_EXPLOSION, 3),
        ("CrTurret01", EYEBOT_EXPLOSION, 3),
        ("CrTurret02", EYEBOT_EXPLOSION, 3),
        ("CrTurret03", EYEBOT_EXPLOSION, 5),
        ("NVCrTurret03Steel", HV_EXPLOSION, 5),
    ] {
        assert_eq!(stage(edid), (Some(explosion), Some(ROBOT_GORE_BITS), count), "{edid}");
    }
    let steel = data.by_edid("CrTurret02Steel").expect("CrTurret02Steel");
    assert!(g.destruction(steel).is_some_and(|d| d.stages.is_empty()), "CrTurret02Steel: a DEST with no stage");

    let helios = refs.by_edid("VHeliosTurret2REF").expect("HELIOS One's ceiling turret");
    assert!(g.blows_up_on_death(helios), "HELIOS One's ceiling turret (a templated CREA with no DEST of its own: its template's)");
    let def = g.death_stages(helios).expect("its stage");
    assert_eq!((def.stages[0].explosion, def.stages[0].debris, def.stages[0].debris_count), (Some(EYEBOT_EXPLOSION), Some(ROBOT_GORE_BITS), 3));
    // Shot dead, its stage goes off through its template's data (its base is a leveled
    // creature with no DEST of its own).
    let hit = g.hit(helios, 5000.0, fnv_game::combat::HitInfo { attacker: Some(FormId::PLAYER_REF), location: 0, ..Default::default() });
    assert!(hit.died, "HELIOS One's ceiling turret shot dead");
    let c = g.blow_up(helios).expect("its stage goes off");
    assert_eq!((c.explosions, c.debris, c.disabled), (vec![EYEBOT_EXPLOSION], vec![(ROBOT_GORE_BITS, 3)], true));
}
