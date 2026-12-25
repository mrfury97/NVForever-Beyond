//! Clean-room tests for the JIP LN Companions Command & Control (`CCC*`) HUD bridge,
//! cold-load HUD prefab re-injection, and `avatar_<stem>.dds` portrait path resolution.

use crate::common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::game::{Game, GameConfig};
use fnv_game::GameData;
use fnv_script::vm::XVal;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use fnv_ui::MemSource;
use serde_json::Value as Json;

const COMP_BASE: u32 = 0x810;
const UNLISTED_BASE: u32 = 0x811;
const CELL: u32 = 0x200;
const OTHER_CELL: u32 = 0x201;
const COMP_REF: u32 = 0x300;
const UNLISTED_REF: u32 = 0x301;
const FAC_TASK: u32 = 0x820;
const FAC_FOLLOW: u32 = 0x821;

fn acbs(flags: u32, health: u16) -> Vec<u8> {
    let mut b = vec![0u8; 24];
    b[0..4].copy_from_slice(&flags.to_le_bytes());
    b[4..6].copy_from_slice(&health.to_le_bytes());
    b
}

fn placed(sig: &[u8; 4], fid: u32, edid: &str, base: u32) -> Vec<u8> {
    record(sig, 0, fid, &[sub(b"EDID", z(edid)), sub(b"NAME", base.to_le_bytes().to_vec()), sub(b"DATA", vec![0; 24])])
}

fn plugin_bytes() -> Vec<u8> {
    let facs = [
        record(b"FACT", 0, FAC_TASK, &[sub(b"EDID", z("JIPCCCCurrentTask"))]),
        record(b"FACT", 0, FAC_FOLLOW, &[sub(b"EDID", z("JIPCCCFollowState"))]),
    ]
    .concat();
    let npcs = [
        record(b"NPC_", 0, 0x7, &[sub(b"EDID", z("Player")), sub(b"ACBS", acbs(0, 100))]),
        record(b"NPC_", 0, COMP_BASE, &[sub(b"EDID", z("CompBase")), sub(b"FULL", z("Boone")), sub(b"ACBS", acbs(0, 200))]),
        record(b"NPC_", 0, UNLISTED_BASE, &[sub(b"EDID", z("UnlistedCompBase")), sub(b"FULL", z("Raider")), sub(b"ACBS", acbs(0, 80))]),
    ]
    .concat();
    let cell = record(b"CELL", 0, CELL, &[sub(b"EDID", z("TestCell")), sub(b"DATA", vec![1])]);
    let refs = [
        placed(b"ACHR", COMP_REF, "CompRef", COMP_BASE),
        placed(b"ACHR", UNLISTED_REF, "UnlistedCompRef", UNLISTED_BASE),
    ]
    .concat();
    let children = group(CELL.to_le_bytes(), 6, &group(CELL.to_le_bytes(), 9, &refs));
    [
        tes4(),
        top(b"FACT", &facs),
        top(b"NPC_", &npcs),
        top(b"CELL", &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &[cell, children].concat()))),
    ]
    .concat()
}

const HUD_XML: &str = r#"<menu name="HUDMainMenu">
  <rect name="SneakMeter"><y>100</y></rect>
  <rect name="QuestReminder"><x>20</x></rect>
  <rect name="XPMeter"><x>300</x></rect>
  <rect name="Info"><y>200</y></rect>
  <rect name="EnemyHealth"><y>240</y></rect>
  <rect name="JIPCCCHUDDisplay">
    <_AltStyle>0</_AltStyle>
    <_SelectMode>0</_SelectMode>
    <_Adjust>0</_Adjust>
    <rect name="AvatarsBar">
      <_TotalAvatars>0</_TotalAvatars>
      <_NumHired>0</_NumHired>
      <_Layout>0</_Layout>
      <_Size>100</_Size>
      <_Anchor>0</_Anchor>
      <_Selected>0</_Selected>
      <visible>0</visible>
      <rect name="AvatarBox0">
        <_HealthFill>0</_HealthFill>
        <_Distance>0</_Distance>
        <_Action>0</_Action>
        <image name="CompAvatar"><filename></filename></image>
        <text name="CompName"><string></string></text>
      </rect>
    </rect>
    <rect name="CommandsBar">
      <_Size>100</_Size>
      <_Selected>0</_Selected>
      <_Anchor>0</_Anchor>
      <_IsWaiting>0</_IsWaiting>
      <_IsFollowingLong>0</_IsFollowingLong>
      <_IsUsingMelee>0</_IsUsingMelee>
      <_IsAggressive>0</_IsAggressive>
      <_LabelsON>1</_LabelsON>
      <x>380</x>
      <rect name="Command0"><_CmdType>0</_CmdType></rect>
      <text name="CommandLabel"><string></string></text>
    </rect>
    <rect name="SettingsMenu">
      <_Menu>0</_Menu>
      <_Selected>0</_Selected>
      <_HasHome>0</_HasHome>
      <rect name="SettingsMain">
        <rect name="Setting0"><_Value>0</_Value></rect>
        <rect name="Setting1"><_Value>0</_Value></rect>
        <rect name="Setting2"><_Value>0</_Value></rect>
        <text name="Remove"><string></string></text>
      </rect>
      <rect name="SettingsStats">
        <text name="CompLevel"><string></string></text>
        <text name="CompDTREnc"><string></string></text>
        <image name="STRBar"><_Value>0</_Value></image>
        <rect name="HeadLimb"><_Value>0</_Value></rect>
        <image name="CompLocation"><text name="LocText"><string></string></text></image>
      </rect>
    </rect>
    <text name="Crosshair"><_Targeting>0</_Targeting><string></string></text>
    <rect name="Help"><text name="HelpText"><string></string></text></rect>
  </rect>
</menu>"#;

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn fixture() -> Fixture {
    let plugins = vec![Plugin::parse(&plugin_bytes(), "CccTest.esm".into()).unwrap()];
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

fn game(f: &Fixture) -> Game<'_> {
    let world = World::new(&f.forms, &f.refs, SimConfig::default());
    let mut g = fnv_extender::new_game(&f.data, world, GameConfig::default());
    g.world.get(FormId::PLAYER_REF).unwrap().cell = Some(FormId(CELL));
    g.player_entered(Some(FormId(CELL)));
    let src = MemSource::default().with("menus\\main\\hud_main_menu.xml", HUD_XML);
    g.ui_tree.load_menu(&src, "menus\\main\\hud_main_menu.xml").unwrap();
    g.ui_tree.update();
    g
}

fn query(g: &mut Game<'_>, body: &str) -> XVal {
    g.run_query(&format!("Begin Function {{ }}\n{body}\nEnd\n"), Default::default()).unwrap_or_else(|e| panic!("{body}: {e}"))
}

#[test]
fn ccc_hud_bridge_drives_avatar_bar_commands_settings_and_crosshair_tiles() {
    let f = fixture();
    let mut g = game(&f);

    // Seed config/ccc_avatars.ini and run CCCOnLoad.
    assert!(g.mod_files.write_bytes("config\\ccc_avatars.ini", b"; avatars\nBoone=boone\n"));
    query(&mut g, "CCCOnLoad");

    // Configure bar layout and visibility -> AvatarsBar\visible becomes 1.
    query(&mut g, "CCCSetFloat 1 1\nCCCSetFloat 3 1\nCCCSetFloat 4 1\nCCCSetFloat 9 1");
    assert_eq!(g.ui_tree.get_float("HUDMainMenu\\JIPCCCHUDDisplay\\_SelectMode"), Some(1.0));
    assert_eq!(g.ui_tree.get_float("HUDMainMenu\\JIPCCCHUDDisplay\\AvatarsBar\\_TotalAvatars"), Some(1.0));
    assert_eq!(g.ui_tree.get_float("HUDMainMenu\\JIPCCCHUDDisplay\\AvatarsBar\\_NumHired"), Some(1.0));
    assert_eq!(g.ui_tree.get_float("HUDMainMenu\\JIPCCCHUDDisplay\\AvatarsBar\\visible"), Some(1.0));

    // Companion identity (CCCSetTrait 40 slot) and dynamic health/distance/action (CCCSetTrait 0 slot).
    // Without an active task (7..=13) or combat (5), CCCSetTrait 0 leaves _Action unchanged,
    // and CCCSetFollowState returns 0 cleanly without modifying _Action.
    query(&mut g, "CCCSetFloat 30 99\nCompRef.CCCSetTrait 40 0");
    assert_eq!(query(&mut g, "SetFunctionValue (CompRef.CCCSetFollowState 0)"), XVal::Num(0.0));
    query(&mut g, "CompRef.CCCSetTrait 0 0");
    assert_eq!(g.ui_tree.get_string("HUDMainMenu\\JIPCCCHUDDisplay\\AvatarsBar\\AvatarBox0\\CompName\\string").as_deref(), Some("Boone"));
    assert_eq!(
        g.ui_tree.get_string("HUDMainMenu\\JIPCCCHUDDisplay\\AvatarsBar\\AvatarBox0\\CompAvatar\\filename").as_deref(),
        Some("jazzisparis\\ccc\\avatar_boone.dds")
    );
    assert_eq!(g.ui_tree.get_float("HUDMainMenu\\JIPCCCHUDDisplay\\AvatarsBar\\AvatarBox0\\_HealthFill"), Some(64.0));
    assert_eq!(g.ui_tree.get_float("HUDMainMenu\\JIPCCCHUDDisplay\\AvatarsBar\\AvatarBox0\\_Distance"), Some(0.0));
    assert_eq!(g.ui_tree.get_float("HUDMainMenu\\JIPCCCHUDDisplay\\AvatarsBar\\AvatarBox0\\_Action"), Some(99.0));

    // Companion in combat writes _Action = 5.0; task rank 7..=13 takes precedence and updates _Action.
    g.start_combat(FormId(COMP_REF), FormId(UNLISTED_REF));
    query(&mut g, "CompRef.CCCSetTrait 0 0");
    assert_eq!(g.ui_tree.get_float("HUDMainMenu\\JIPCCCHUDDisplay\\AvatarsBar\\AvatarBox0\\_Action"), Some(5.0));

    query(&mut g, "CompRef.SetFactionRank JIPCCCCurrentTask 7\nCompRef.CCCSetTrait 0 0");
    assert_eq!(g.ui_tree.get_float("HUDMainMenu\\JIPCCCHUDDisplay\\AvatarsBar\\AvatarBox0\\_Action"), Some(7.0));

    // Companion in a different cell writes _Distance = 1.0.
    g.world.get(FormId::PLAYER_REF).unwrap().cell = Some(FormId(OTHER_CELL));
    query(&mut g, "CompRef.CCCSetTrait 0 0");
    assert_eq!(g.ui_tree.get_float("HUDMainMenu\\JIPCCCHUDDisplay\\AvatarsBar\\AvatarBox0\\_Distance"), Some(1.0));
    g.world.get(FormId::PLAYER_REF).unwrap().cell = Some(FormId(CELL));

    // Dead actor writes _HealthFill = 0.0.
    query(&mut g, "CompRef.Kill\nCompRef.CCCSetTrait 0 0");
    assert_eq!(g.ui_tree.get_float("HUDMainMenu\\JIPCCCHUDDisplay\\AvatarsBar\\AvatarBox0\\_HealthFill"), Some(0.0));

    // CommandsBar slot, formatted Crosshair string, SettingsStats values, and plain HUDMainMenu tiles (114..=118).
    query(&mut g, "CCCSetTrait 69 0 7\nCCCSetString 74 \"Attack Target\"\nCCCSetFloat 111 4\nCCCSetString 112 \"Attack %n (%g ft.)\" CompRef 15");
    query(&mut g, "CCCSetFloat 84 8\nCCCSetFloat 104 95\nCCCSetString 82 \"%g\" 12\nCCCSetFloat 114 150");
    query(&mut g, "CCCSetFloat 115 2115\nCCCSetFloat 116 2116\nCCCSetFloat 117 2117\nCCCSetFloat 118 2118");
    assert_eq!(g.ui_tree.get_float("HUDMainMenu\\JIPCCCHUDDisplay\\CommandsBar\\Command0\\_CmdType"), Some(7.0));
    assert_eq!(g.ui_tree.get_string("HUDMainMenu\\JIPCCCHUDDisplay\\CommandsBar\\CommandLabel\\string").as_deref(), Some("Attack Target"));
    assert_eq!(g.ui_tree.get_float("HUDMainMenu\\JIPCCCHUDDisplay\\Crosshair\\_Targeting"), Some(4.0));
    assert_eq!(g.ui_tree.get_string("HUDMainMenu\\JIPCCCHUDDisplay\\Crosshair\\string").as_deref(), Some("Attack Boone (15 ft.)"));
    assert_eq!(g.ui_tree.get_float("HUDMainMenu\\JIPCCCHUDDisplay\\SettingsMenu\\SettingsStats\\STRBar\\_Value"), Some(8.0));
    assert_eq!(g.ui_tree.get_float("HUDMainMenu\\JIPCCCHUDDisplay\\SettingsMenu\\SettingsStats\\HeadLimb\\_Value"), Some(95.0));
    assert_eq!(g.ui_tree.get_string("HUDMainMenu\\JIPCCCHUDDisplay\\SettingsMenu\\SettingsStats\\CompLevel\\string").as_deref(), Some("12"));
    assert_eq!(g.ui_tree.get_float("HUDMainMenu\\SneakMeter\\y"), Some(150.0));
    assert_eq!(g.ui_tree.get_float("HUDMainMenu\\QuestReminder\\x"), Some(2115.0));
    assert_eq!(g.ui_tree.get_float("HUDMainMenu\\XPMeter\\x"), Some(2116.0));
    assert_eq!(g.ui_tree.get_float("HUDMainMenu\\Info\\y"), Some(2117.0));
    assert_eq!(g.ui_tree.get_float("HUDMainMenu\\EnemyHealth\\y"), Some(2118.0));
}

#[test]
fn ccc_cold_load_reinjects_hud_prefab_and_resolves_avatar_textures() {
    const BASE_HUD_XML: &str = r#"<menu name="HUDMainMenu">
  <rect name="SneakMeter"><y>100</y></rect>
</menu>"#;
    const CCC_PREFAB_XML: &str = r#"<rect name="JIPCCCHUDDisplay">
  <rect name="AvatarsBar">
    <_TotalAvatars>0</_TotalAvatars>
    <visible>0</visible>
    <rect name="AvatarBox0">
      <_HealthFill>0</_HealthFill>
      <_Distance>0</_Distance>
      <_Action>0</_Action>
      <image name="CompAvatar"><filename></filename></image>
      <text name="CompName"><string></string></text>
    </rect>
    <rect name="AvatarBox1">
      <_HealthFill>0</_HealthFill>
      <_Distance>0</_Distance>
      <_Action>0</_Action>
      <image name="CompAvatar"><filename></filename></image>
      <text name="CompName"><string></string></text>
    </rect>
  </rect>
</rect>"#;

    let f = fixture();
    let world = World::new(&f.forms, &f.refs, SimConfig::default());
    let mut g = fnv_extender::new_game(&f.data, world, GameConfig::default());
    g.player_entered(Some(FormId(CELL)));
    let src = MemSource::default()
        .with("menus\\main\\hud_main_menu.xml", BASE_HUD_XML)
        .with("menus\\prefabs\\jazzisparis\\cccHUD.xml", CCC_PREFAB_XML);
    g.ui_tree.load_menu(&src, "menus\\main\\hud_main_menu.xml").unwrap();
    g.ui_tree.update();
    g.ui_files = Some(Box::new(src));
    assert!(g.mod_files.write_bytes("config\\ccc_avatars.ini", b"Boone=boone\nED-E=eyebot\n"));

    // Before any CCC* call (vanilla or cold-load start), prefab is not injected and INI is untouched.
    assert!(!g.ui_tree.is_loaded("HUDMainMenu\\JIPCCCHUDDisplay"));
    assert!(!g.other.ccc.avatars_loaded);

    // Simulate cold save load where JIPCCCMain calls CCCSetFloat / CCCSetTrait without
    // first calling InjectUIXML or CCCOnLoad.
    query(&mut g, "CCCSetFloat 3 1\nCCCSetFloat 9 1\nCompRef.CCCSetTrait 40 0\nUnlistedCompRef.CCCSetTrait 40 1");
    assert!(g.ui_tree.is_loaded("HUDMainMenu\\JIPCCCHUDDisplay"));
    assert!(g.other.ccc.avatars_loaded);
    assert_eq!(g.ui_tree.get_float("HUDMainMenu\\JIPCCCHUDDisplay\\AvatarsBar\\visible"), Some(1.0));
    assert_eq!(
        g.ui_tree.get_string("HUDMainMenu\\JIPCCCHUDDisplay\\AvatarsBar\\AvatarBox0\\CompAvatar\\filename").as_deref(),
        Some("jazzisparis\\ccc\\avatar_boone.dds")
    );
    // Unlisted companion falls back to avatar_male.dds.
    assert_eq!(
        g.ui_tree.get_string("HUDMainMenu\\JIPCCCHUDDisplay\\AvatarsBar\\AvatarBox1\\CompAvatar\\filename").as_deref(),
        Some("jazzisparis\\ccc\\avatar_male.dds")
    );

    // Calling CCCOnLoad when already loaded is a clean idempotent refresh.
    query(&mut g, "CCCOnLoad");
    assert!(g.ui_tree.is_loaded("HUDMainMenu\\JIPCCCHUDDisplay"));
}
