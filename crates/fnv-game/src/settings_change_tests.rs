//! A game setting changed at run time (SetNumericGameSetting, `setgs`) reaches the
//! settings the game keeps between rounds on their next read, not only after a restart;
//! and the detection thresholds fDetectionViewCone and fSneakSeenMin follow their settings
//! (#7365).

use crate::common::*;
use crate::detection::{Band, Settings};
use crate::game::{Game, GameConfig};
use crate::sight::{in_view, HALF_FIELD_OF_VIEW};
use crate::GameData;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_script::FunctionTable;
use fnv_sim::settings::Setting;
use fnv_sim::{FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;

/// An empty load order whose masters set the settings these tests change.
fn fixture() -> (GameData, FormStore, RefTable) {
    let bytes = tes4();
    let plugins = vec![Plugin::parse(&bytes, "Settings.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let schema = Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap();
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json");
    let j: Json = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    let table = FunctionTable::load(&p).unwrap();
    let mut forms = FormStore::build(&lo, &schema);
    for (name, v) in [
        ("fcombatdetectionlosttime", 5.0),
        ("fcombatfleenormaldistance", 2048.0),
        ("ffriendhittimer", 10.0),
        ("fdetectionviewcone", 190.0),
        ("fsneakseenmin", 0.0),
    ] {
        forms.settings.insert(name.into(), Setting::Float(v));
    }
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, table, &j, &refs);
    (data, forms, refs)
}

fn set(g: &mut Game, name: &str, value: f64) {
    g.run_source(&format!("SetNumericGameSetting \"{name}\" {value}"), Default::default()).unwrap();
}

#[test]
fn each_kept_set_of_settings_reads_a_change_on_its_next_read() {
    let (data, forms, refs) = fixture();
    let mut g = Game::new(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig { strict: true, ..GameConfig::default() });
    // Read once: kept.
    assert_eq!(g.awareness_timers().lost, 5.0);
    assert_eq!(g.group_settings().flee_normal, 2048.0);
    assert_eq!(g.provocation_settings().friend_hit_timer, 10.0);
    assert!(g.awareness.timers.is_some() && g.awareness.tactics.settings.is_some() && g.provocations.settings.is_some());

    // Changed by a script: the next read has it.
    set(&mut g, "fCombatDetectionLostTime", 12.0);
    assert_eq!(g.awareness_timers().lost, 12.0, "awareness timers");
    set(&mut g, "fCombatFleeNormalDistance", 700.0);
    assert_eq!(g.group_settings().flee_normal, 700.0, "combat-group settings");
    set(&mut g, "fFriendHitTimer", 4.0);
    assert_eq!(g.provocation_settings().friend_hit_timer, 4.0, "provocation settings");

    // A change to any setting reads them all again, the values unchanged.
    let before = g.world.settings_generation();
    set(&mut g, "fSneakSeenMin", 1.0);
    assert_ne!(g.world.settings_generation(), before);
    assert_eq!(g.awareness_timers().lost, 12.0);
    assert_eq!(g.group_settings().flee_normal, 700.0);
    assert_eq!(g.provocation_settings().friend_hit_timer, 4.0);
}

#[test]
fn a_value_set_in_place_stays_until_a_setting_changes() {
    // Tests (fnv-ai) put the combat-group settings in place: no change, no new read.
    let (data, forms, refs) = fixture();
    let mut g = Game::new(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());
    g.awareness.tactics.settings = Some(crate::combat_group::GroupSettings { flee_normal: 300.0, ..Default::default() });
    assert_eq!(g.group_settings().flee_normal, 300.0);
    assert_eq!(g.group_settings().flee_normal, 300.0);
    set(&mut g, "fCombatFleeNormalDistance", 900.0);
    assert_eq!(g.group_settings().flee_normal, 900.0);
}

#[test]
fn the_view_cone_and_the_detected_threshold_follow_their_settings() {
    let (data, forms, refs) = fixture();
    let mut g = Game::new(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());
    let s = Settings::read(&g);
    assert_eq!((s.view_cone_half, s.seen_min), (95.0, 0.0));
    assert_eq!(s.band(0.5), Band::Detected);

    set(&mut g, "fDetectionViewCone", 90.0);
    set(&mut g, "fSneakSeenMin", 10.0);
    let s = Settings::read(&g);
    assert_eq!((s.view_cone_half, s.seen_min), (45.0, 10.0));
    assert_eq!(s.band(0.5), Band::Noticed, "at or below fSneakSeenMin: not detected");
    assert_eq!(s.band(10.5), Band::Detected);
    // 60° off straight ahead: out of a 90° cone, in the default 190°.
    let off = [100.0 * 60f32.to_radians().sin(), 100.0 * 60f32.to_radians().cos(), 0.0];
    assert!(!in_view([0.0; 3], [0.0, 1.0], off, s.view_cone_half as f32));
    assert!(in_view([0.0; 3], [0.0, 1.0], off, HALF_FIELD_OF_VIEW));

    // Where the load order has neither: the defaults.
    let bare = Settings::default();
    assert_eq!((bare.view_cone_half, bare.seen_min), (HALF_FIELD_OF_VIEW as f64, 0.0));
}
