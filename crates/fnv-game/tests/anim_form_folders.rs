//! kNVSE's AnimGroupOverride folders by plugin and form (#7670,
//! docs/spec-notes/knvse-anim-folders.md §1): `AnimGroupOverride\<plugin>\<form ID>\`
//! with `_male` (third person) and `_1stperson` files, no JSON file, for a weapon, the
//! player and a race; and the set for a plugin's forms (#8613): a JSON entry naming a
//! plugin and no form. A made-up Data folder read through a synthetic plugin (no game
//! data). Its own test binary: the Data roots are global to the process.

mod common;

use fnv_extender::traits::*;
use common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::game::{Game, GameConfig};
use fnv_game::GameData;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;

const WEAPON: u32 = 0x800;
const ROOM: u32 = 0x803;
const RACE: u32 = 0x810;
const OTHER_RACE: u32 = 0x811;

fn race(fid: u32, edid: &str) -> Vec<u8> {
    let data = [[0xFF, 0].repeat(7), vec![0; 2], [1f32, 1.0, 1.0, 1.0].iter().flat_map(|f| f.to_le_bytes()).collect(), u32s(&[0])].concat();
    record(b"RACE", 0, fid, &[sub(b"EDID", z(edid)), sub(b"DATA", data)])
}

fn plugin_bytes() -> Vec<u8> {
    let npc_data = [50i32.to_le_bytes().to_vec(), vec![5; 7]].concat();
    let player = record(b"NPC_", 0, 0x7, &[sub(b"EDID", z("Player")), sub(b"RNAM", RACE.to_le_bytes().to_vec()), sub(b"DATA", npc_data)]);
    let weap_data = [&10i32.to_le_bytes()[..], &100i32.to_le_bytes(), &0.5f32.to_le_bytes(), &10i16.to_le_bytes(), &[12u8]].concat();
    let weap = record(b"WEAP", 0, WEAPON, &[sub(b"EDID", z("TestGun")), sub(b"DATA", weap_data)]);
    let races = [race(RACE, "TestRace"), race(OTHER_RACE, "OtherRace")].concat();
    let room = record(b"CELL", 0, ROOM, &[sub(b"EDID", z("TestRoom")), sub(b"DATA", vec![1])]);
    [
        tes4(),
        top(b"RACE", &races),
        top(b"NPC_", &player),
        top(b"WEAP", &weap),
        top(b"CELL", &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &room))),
    ]
    .concat()
}

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn fixture() -> Fixture {
    let plugins = vec![Plugin::parse(&plugin_bytes(), "FormFolders.esm".into()).unwrap()];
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

/// The Data folder: folders by plugin and form (`_Male` and `_male`), one of them with
/// a JSON entry naming it (the entry's condition holds then), one for a plugin that is
/// not loaded and a name that is not a form ID (both left out). Written once for the
/// process (as `anim_folders.rs`, #3172).
fn files() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        use fnv_game::mod_files::{set_roots, Roots};
        let dir = std::env::temp_dir().join(format!("nvf-anim-form-folders-{}", std::process::id()));
        let ago = dir.join("Meshes/AnimGroupOverride");
        for f in [
            // The weapon (its plugin's index dropped, as the documented `8ED0B`).
            "FormFolders.esm/800/_male/2hrAttack3.kf",
            "FormFolders.esm/800/_1stperson/2hrAttack3.kf",
            // The player's reference: third person only, as a power armour set's walk.
            "FormFolders.esm/00000014/_Male/Locomotion/mtforward.kf",
            // The race.
            "FormFolders.esm/810/_male/Locomotion/mtidle.kf",
            "FormFolders.esm/811/_male/Locomotion/mtback.kf",
            // Named by a JSON entry, with a condition.
            "FormFolders.esm/7/_1stperson/mtfastforward.kf",
            // A JSON entry for the plugin's bare-handed actors, as NVAO Melee's Rock_Fists.
            "Fists/_1stperson/h2hattackright.kf",
            // Left out.
            "NotLoaded.esp/800/_male/2hrAttack3.kf",
            "FormFolders.esm/Notes/_male/2hrAttack3.kf",
        ] {
            let p = ago.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, b"kf").unwrap();
        }
        std::fs::write(
            ago.join("fists.json"),
            r#"[{"mod": "FormFolders.esm", "folder": "Fists", "condition": "!(GetEquippedObject 5)"}, {"mod": "NotLoaded.esp", "folder": "Fists"}]"#,
        )
        .unwrap();
        std::fs::write(ago.join("flagged.json"), r#"{"mod": "FormFolders.esm", "form": "7", "folder": "FormFolders.esm\\7", "condition": "GetActorValue Strength == 99"}"#).unwrap();
        set_roots(Roots { read: vec![dir], ..Roots::default() });
    });
}

fn q(g: &mut Game, body: &str) {
    g.run_query(&format!("Begin Function {{ }}\n{body}\nEnd\n"), Default::default()).unwrap_or_else(|e| panic!("{body}: {e}"));
}

fn slash(v: Vec<String>) -> Vec<String> {
    v.into_iter().map(|p| p.replace('\\', "/")).collect()
}

#[test]
fn folders_by_plugin_and_form_reach_both_views() {
    files();
    let f = fixture();
    let world = World::new(&f.forms, &f.refs, SimConfig::default());
    let mut g = fnv_extender::new_game(&f.data, world, GameConfig::default());
    g.player_entered(Some(FormId(ROOM)));
    g.tick();
    // One entry a form folder, before the JSON file's; the plugin not loaded and the
    // name that is not hex are left out, the JSON-named folder is the JSON entry's.
    // The form folders first, then the JSON files' entries in name order; the entry for a plugin that is not loaded is left out.
    let entries: Vec<(String, Vec<FormId>, Vec<u32>, bool)> =
        g.anim_folders.entries.iter().map(|e| (e.folder.replace('\\', "/"), e.forms.clone(), e.plugins.clone(), e.condition.is_some())).collect();
    assert_eq!(
        entries,
        [
            ("FormFolders.esm/00000014".to_string(), vec![FormId::PLAYER_REF], vec![], false),
            ("FormFolders.esm/800".to_string(), vec![FormId(WEAPON)], vec![], false),
            ("FormFolders.esm/810".to_string(), vec![FormId(RACE)], vec![], false),
            ("FormFolders.esm/811".to_string(), vec![FormId(OTHER_RACE)], vec![], false),
            ("Fists".to_string(), vec![], vec![0], true),
            ("FormFolders.esm/7".to_string(), vec![FormId::PLAYER_BASE], vec![], true),
        ]
    );
    // Without the gun: the player's reference folder and its race's in third person; bare-handed, the plugin's Fists entry in first person (#8613).
    g.refresh_anim_folders();
    assert_eq!(
        slash(g.anim_overrides(FormId::PLAYER_REF, false)),
        [
            "AnimGroupOverride/FormFolders.esm/00000014/_Male/Locomotion/mtforward.kf",
            "AnimGroupOverride/FormFolders.esm/810/_male/Locomotion/mtidle.kf"
        ]
    );
    assert_eq!(slash(g.anim_overrides(FormId::PLAYER_REF, true)), ["AnimGroupOverride/Fists/_1stperson/h2hattackright.kf"]);
    // With the gun: its folder's files in both views.
    q(&mut g, "player.AddItem TestGun 1\nplayer.EquipItem TestGun");
    g.refresh_anim_folders();
    assert_eq!(slash(g.anim_overrides(FormId::PLAYER_REF, true)), ["AnimGroupOverride/FormFolders.esm/800/_1stperson/2hrAttack3.kf"]);
    let third = slash(g.anim_overrides(FormId::PLAYER_REF, false));
    assert!(third.contains(&"AnimGroupOverride/FormFolders.esm/800/_male/2hrAttack3.kf".to_string()), "{third:?}");
    assert_eq!(third.len(), 3, "{third:?}");
    // The JSON-named folder follows its entry's condition.
    q(&mut g, "player.SetActorValue Strength 99");
    g.refresh_anim_folders();
    assert_eq!(
        slash(g.anim_overrides(FormId::PLAYER_REF, true)),
        ["AnimGroupOverride/FormFolders.esm/800/_1stperson/2hrAttack3.kf", "AnimGroupOverride/FormFolders.esm/7/_1stperson/mtfastforward.kf"]
    );
}

/// The folders' plugin and form names: hex names of up to eight digits, the plugin's
/// index dropped and its load-order index put in; other names and plugins not loaded
/// left out, in plugin then name order without regard to case.
#[test]
fn form_folder_names_resolve_to_load_order_ids() {
    let order = ["FalloutNV.esm".to_string(), "Titans.esp".to_string()];
    let top = ["b.json", "titans.ESP", "FalloutNV.esm", "Other.esp", "Loose"].map(String::from);
    let got = fnv_extender::nvse_anim_folders::form_folders(&top, &order, |plugin| match plugin {
        "FalloutNV.esm" => ["8ED0B", "readme.txt", "133166", "123456789", ""].map(String::from).to_vec(),
        "titans.ESP" => ["0100ABCD", "zz"].map(String::from).to_vec(),
        _ => panic!("{plugin} is not listed"),
    });
    assert_eq!(
        got,
        [
            ("FalloutNV.esm\\133166".to_string(), FormId(0x0013_3166)),
            ("FalloutNV.esm\\8ED0B".to_string(), FormId(0x0008_ED0B)),
            ("titans.ESP\\0100ABCD".to_string(), FormId(0x0100_ABCD)),
        ]
    );
}
