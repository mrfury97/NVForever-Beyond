//! Faction disguises read from a load order's outfit scripts (#9674,
//! `fnv_game::coop_disguises`), and what they do for another player with shared faction
//! standing on (`fnv_game::coop_standing`): made-up factions and outfits in a synthetic
//! plugin, their scripts compiled from source by NVForever's compiler. No game data.

use crate::common::{group, record, sub, tes4, top, u32s, z};
use fnv_esm::raw::Subrecord;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::coop_disguises::{all, by_scripts, known, FACTION_OUTFITS, WHITE_GLOVE_FACTION};
use fnv_game::coop_standing::{relation_wearing, worn_of, PLAYER_FACTION};
use fnv_game::game::{Game, GameConfig, RunCtx};
use fnv_game::GameData;
use fnv_script::compile::{compile, Env, FormInfo};
use fnv_script::unit::RefSlot;
use fnv_script::{FunctionTable, VarDecl};
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};

const PLAYER_F: u32 = PLAYER_FACTION.0;
/// Four made-up factions the player's own faction is an enemy of, and two marks.
const REDS: u32 = 0x900;
const REDS_ENEMY: u32 = 0x901;
const BLUES: u32 = 0x902;
const GREENS: u32 = 0x903;
const GREYS: u32 = 0x904;
const REDS_GEAR: u32 = 0x910;
const RED_COAT: u32 = 0xA00;
/// In the gear list, without a script (as the original's ranger helmet).
const RED_HAT: u32 = 0xA01;
const BLUE_MASK: u32 = 0xA02;
const BLUE_SUIT: u32 = 0xA03;
const BLUE_ROBE: u32 = 0xA04;
const GREEN_COAT: u32 = 0xA05;
const GREY_COAT: u32 = 0xA06;
const PLAIN: u32 = 0xA07;
const WG_MASK: u32 = 0xA08;
const WG_FORMAL: u32 = 0xA09;
const WG_ARMOR: u32 = 0xA0A;
const RED_SCRIPT: u32 = 0xB00;
const BLUE_SCRIPT: u32 = 0xB01;
const GREEN_SCRIPT: u32 = 0xB02;
const GREY_SCRIPT: u32 = 0xB03;
const GUARD: u32 = 0x801;
const GUARD_REF: FormId = FormId(0x300);
const GUEST: FormId = FormId(0x301);
const CELL: u32 = 0x200;
const QUEST: u32 = 0xC00;

const ENEMY: i64 = 1;
const FRIEND: i64 = 3;

const NAMES: &[(&str, u32, &[u8; 4])] = &[
    ("player", 0x14, b"REFR"),
    ("PlayerFaction", PLAYER_F, b"FACT"),
    ("TRedsArmorFaction", REDS, b"FACT"),
    ("TRedsMark", REDS_ENEMY, b"FACT"),
    ("TBluesArmorFaction", BLUES, b"FACT"),
    ("TGreensArmorFaction", GREENS, b"FACT"),
    ("TGreysFaction", GREYS, b"FACT"),
    ("TRedsGear", REDS_GEAR, b"FLST"),
    ("TBlueMask", BLUE_MASK, b"ARMO"),
    ("TBlueSuit", BLUE_SUIT, b"ARMO"),
    ("TBlueRobe", BLUE_ROBE, b"ARMO"),
    ("TStory", QUEST, b"QUST"),
];

/// As the original's outfits: friends on, neutral once no piece of the gear list is left;
/// a second faction becomes a friend too when the story says so.
const RED: &str = "scn TRedScript
begin OnEquip Player
  if GetStage TStory >= 10
    SetAlly PlayerFaction TGreysFaction 1 1
  endif
  SetAlly PlayerFaction TRedsArmorFaction 1 1
  player.AddToFaction TRedsMark 0
end
begin OnUnequip Player
  if player.GetEquipped TRedsGear == 0
    SetEnemy PlayerFaction TGreysFaction 1 1
    SetEnemy PlayerFaction TRedsArmorFaction 1 1
    player.RemoveFromFaction TRedsMark
  endif
end
";
/// Two pieces together, and no mark.
const BLUE: &str = "scn TBlueScript
begin OnEquip Player
  if player.GetEquipped TBlueMask && (player.GetEquipped TBlueSuit || player.GetEquipped TBlueRobe)
    SetAlly TBluesArmorFaction PlayerFaction 1 1
  endif
end
begin OnUnequip Player
  SetEnemy TBluesArmorFaction PlayerFaction 1 1
end
";
/// No test of what is worn; an ally while worn, an enemy after.
const GREEN: &str = "scn TGreenScript
begin OnEquip Player
  SetAlly PlayerFaction TGreensArmorFaction
end
begin OnUnequip Player
  SetEnemy PlayerFaction TGreensArmorFaction
end
";
/// Not a disguise: the friendship outlasts the coat.
const GREY: &str = "scn TGreyScript
begin OnEquip Player
  SetAlly PlayerFaction TGreysFaction 1 1
end
";

struct Names;

impl Env for Names {
    fn form(&self, editor_id: &str) -> Option<FormInfo> {
        NAMES.iter().find(|(n, _, _)| n.eq_ignore_ascii_case(editor_id)).map(|(_, f, s)| FormInfo { form: *f, sig: **s })
    }
    fn info(&self, form: u32) -> Option<FormInfo> {
        NAMES.iter().find(|(_, f, _)| *f == form).map(|(_, f, s)| FormInfo { form: *f, sig: **s })
    }
    fn editor_id(&self, form: u32) -> Option<String> {
        NAMES.iter().find(|(_, f, _)| *f == form).map(|(n, _, _)| n.to_string())
    }
    fn local_form(&self, local: u32) -> Option<u32> {
        Some(local)
    }
    fn script_vars(&self, _form: u32) -> Option<Vec<VarDecl>> {
        None
    }
}

fn script(table: &FunctionTable, fid: u32, src: &str) -> Vec<u8> {
    let c = compile(src, table, &Names, None);
    assert!(c.errors().next().is_none(), "{src}: {:?}", c.diags);
    let refs: Vec<u32> = c.refs.iter().filter_map(|r| if let RefSlot::Form(f) = r { Some(*f) } else { None }).collect();
    let schr = [&[0u8; 4][..], &(refs.len() as u32).to_le_bytes(), &(c.bytes.len() as u32).to_le_bytes(), &[0; 4], &0u16.to_le_bytes(), &1u16.to_le_bytes()].concat();
    let edid = src.lines().next().unwrap().trim_start_matches("scn ");
    let mut subs = vec![sub(b"EDID", z(edid)), sub(b"SCHR", schr), sub(b"SCDA", c.bytes.clone())];
    subs.extend(refs.iter().map(|r| sub(b"SCRO", u32s(&[*r]))));
    subs.push(sub(b"SCTX", src.as_bytes().to_vec()));
    record(b"SCPT", 0, fid, &subs)
}

/// A piece of clothing for the biped `slot`.
fn armor(fid: u32, edid: &str, script: Option<u32>, slot: u32) -> Vec<u8> {
    let mut subs: Vec<Subrecord> = vec![sub(b"EDID", z(edid))];
    subs.extend(script.map(|s| sub(b"SCRI", u32s(&[s]))));
    subs.push(sub(b"BMDT", u32s(&[1 << slot, 0])));
    subs.push(sub(b"DATA", [1i32.to_le_bytes(), 100i32.to_le_bytes(), 1f32.to_le_bytes()].concat()));
    record(b"ARMO", 0, fid, &subs)
}

fn faction(fid: u32, edid: &str) -> Vec<u8> {
    record(b"FACT", 0, fid, &[sub(b"EDID", z(edid)), sub(b"DATA", vec![0; 4])])
}

fn plugin(table: &FunctionTable) -> Vec<u8> {
    const HEAD: u32 = 0;
    const BODY: u32 = 2;
    let npc = |fid: u32, edid: &str| record(b"NPC_", 0, fid, &[sub(b"EDID", z(edid)), sub(b"DATA", [100i32.to_le_bytes().to_vec(), vec![5; 7]].concat())]);
    let placed = |fid: FormId| record(b"ACHR", 0, fid.0, &[sub(b"NAME", u32s(&[GUARD])), sub(b"DATA", vec![0; 24])]);
    let factions: Vec<u8> = NAMES.iter().filter(|n| n.2 == b"FACT").flat_map(|(n, f, _)| faction(*f, n)).collect();
    let children = group(CELL.to_le_bytes(), 6, &group(CELL.to_le_bytes(), 9, &[placed(GUARD_REF), placed(GUEST)].concat()));
    let cell = record(b"CELL", 0, CELL, &[sub(b"EDID", z("TCell")), sub(b"DATA", vec![1])]);
    [
        tes4(),
        top(b"FACT", &factions),
        top(b"NPC_", &[npc(0x7, "Player"), npc(GUARD, "TGuard")].concat()),
        top(b"SCPT", &[script(table, RED_SCRIPT, RED), script(table, BLUE_SCRIPT, BLUE), script(table, GREEN_SCRIPT, GREEN), script(table, GREY_SCRIPT, GREY)].concat()),
        top(
            b"ARMO",
            &[
                armor(RED_COAT, "TRedCoat", Some(RED_SCRIPT), BODY),
                armor(RED_HAT, "TRedHat", None, HEAD),
                armor(BLUE_MASK, "TBlueMask", Some(BLUE_SCRIPT), HEAD),
                armor(BLUE_SUIT, "TBlueSuit", Some(BLUE_SCRIPT), BODY),
                armor(BLUE_ROBE, "TBlueRobe", Some(BLUE_SCRIPT), BODY),
                armor(GREEN_COAT, "TGreenCoat", Some(GREEN_SCRIPT), BODY),
                armor(GREY_COAT, "TGreyCoat", Some(GREY_SCRIPT), BODY),
                armor(PLAIN, "TPlainCoat", None, BODY),
                armor(WG_MASK, "VMS18WhiteGloveMask", None, HEAD),
                armor(WG_FORMAL, "OutfitFormalWear", None, BODY),
                armor(WG_ARMOR, "ArmorWhiteGloveSociety", None, BODY),
            ]
            .concat(),
        ),
        top(b"FLST", &record(b"FLST", 0, REDS_GEAR, &[sub(b"EDID", z("TRedsGear")), sub(b"LNAM", u32s(&[RED_COAT])), sub(b"LNAM", u32s(&[RED_HAT]))])),
        top(b"QUST", &record(b"QUST", 0, QUEST, &[sub(b"EDID", z("TStory")), sub(b"DATA", vec![0; 8])])),
        top(b"CELL", &group([0; 4], 2, &group([0; 4], 3, &[cell, children].concat()))),
    ]
    .concat()
}

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn fixture() -> Fixture {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json");
    let j: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    let table = FunctionTable::load(&p).unwrap();
    let plugins = vec![Plugin::parse(&plugin(&table), "Disguises.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let schema = Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, table, &j, &refs);
    Fixture { data, forms, refs }
}

/// A co-op host with shared standing on and one other player.
fn game(f: &Fixture) -> Game<'_> {
    let world = World::new(&f.forms, &f.refs, SimConfig::default());
    let mut g = fnv_extender::new_game(&f.data, world, GameConfig::default());
    g.new_game();
    g.player_entered(Some(FormId(CELL)));
    g.coop_actors.insert(GUEST, "P2".into());
    g.coop_standing.on = true;
    g
}

/// The disguises `items` make, by their armour factions.
fn worn(g: &Game, items: &[u32]) -> Vec<u32> {
    let items: Vec<FormId> = items.iter().map(|i| FormId(*i)).collect();
    let w = worn_of(g, &items);
    g.coop_disguises().iter().enumerate().filter(|(i, _)| w & (1 << i) != 0).map(|(_, d)| d.armor.0).collect()
}

#[test]
fn the_outfit_scripts_name_the_made_up_disguises() {
    let f = fixture();
    let found = by_scripts(&f.data);
    let seen: Vec<_> = found.iter().map(|d| (d.armor.0, d.enemy.map(|e| e.0), d.on, d.off)).collect();
    assert_eq!(
        seen,
        vec![(REDS, Some(REDS_ENEMY), [3, 3], [0, 0]), (BLUES, None, [3, 3], [0, 0]), (GREENS, None, [2, 2], [1, 1])],
        "the friend the story adds is not the outfit's own faction, and a friendship that stays is no disguise"
    );
    let k = known(&f.data);
    assert_eq!(k.iter().map(|d| d.armor).collect::<Vec<_>>(), FACTION_OUTFITS.iter().map(|o| o.1).chain([WHITE_GLOVE_FACTION]).collect::<Vec<_>>());
    assert_eq!(all(&f.data), [k, found].concat(), "the original's keep their places");
}

#[test]
fn a_disguise_needs_what_its_script_asks_for() {
    let f = fixture();
    let g = game(&f);
    assert_eq!(worn(&g, &[]), Vec::<u32>::new());
    assert_eq!(worn(&g, &[PLAIN, GREY_COAT]), Vec::<u32>::new());
    assert_eq!(worn(&g, &[RED_COAT]), vec![REDS]);
    assert_eq!(worn(&g, &[RED_HAT, PLAIN]), vec![REDS], "any piece of the gear list");
    assert_eq!(worn(&g, &[BLUE_MASK]), Vec::<u32>::new());
    assert_eq!(worn(&g, &[BLUE_SUIT]), Vec::<u32>::new());
    assert_eq!(worn(&g, &[BLUE_MASK, BLUE_SUIT]), vec![BLUES]);
    assert_eq!(worn(&g, &[BLUE_MASK, BLUE_ROBE]), vec![BLUES]);
    assert_eq!(worn(&g, &[GREEN_COAT, RED_HAT]), vec![REDS, GREENS]);
}

#[test]
fn the_white_glove_societys_outfit_is_the_mask_with_either_suit() {
    let f = fixture();
    let g = game(&f);
    let society = vec![WHITE_GLOVE_FACTION.0];
    assert_eq!(worn(&g, &[WG_MASK, WG_FORMAL]), society);
    assert_eq!(worn(&g, &[WG_MASK, WG_ARMOR]), society);
    for part in [WG_MASK, WG_FORMAL, WG_ARMOR] {
        assert_eq!(worn(&g, &[part]), Vec::<u32>::new());
    }
    assert_eq!(worn(&g, &[WG_FORMAL, WG_ARMOR]), Vec::<u32>::new());
}

/// The host in a made-up faction's coat, its script run as in play; the other player judged
/// by what it wears itself.
#[test]
fn a_made_up_outfit_covers_only_the_player_who_wears_it() {
    let f = fixture();
    let mut g = game(&f);
    let run = |g: &mut Game, src: &str| g.run_query(&format!("Begin Function {{}}\n{src}\nEnd"), RunCtx::default()).unwrap_or_else(|e| panic!("{src}: {e}"));
    let judged = |g: &Game| {
        let lens = g.standing_lens(GUEST).unwrap_or_else(|| g.host_disguises());
        relation_wearing(g, &[FormId(REDS)], vec![PLAYER_FACTION], lens)
    };
    assert_eq!(g.host_disguises(), 0);
    run(&mut g, "player.AddItem TRedCoat 1\nplayer.EquipItem TRedCoat");
    let red = worn_of(&g, &[FormId(RED_COAT)]);
    assert_eq!(g.host_disguises(), red, "the coat's script made the host a friend");
    assert_eq!(judged(&g), 0, "the guest without one is not covered");
    g.coop_standing.worn.insert(GUEST, vec![FormId(RED_HAT)]);
    assert_eq!(g.standing_lens(GUEST), None, "both disguised");
    assert_eq!(judged(&g), FRIEND);
    run(&mut g, "player.UnequipItem TRedCoat");
    assert_eq!(g.host_disguises(), 0);
    assert_eq!(judged(&g), FRIEND, "the guest's own hat still covers it");
    g.coop_standing.on = false;
    assert_eq!(g.standing_lens(GUEST), None, "row off: as the host's player");
}

#[test]
fn an_outfit_that_leaves_its_wearer_an_enemy_does_so_for_the_other_player() {
    let f = fixture();
    let g = game(&f);
    let green = worn_of(&g, &[FormId(GREEN_COAT)]);
    let to_green = |w| relation_wearing(&g, &[FormId(GREENS)], vec![PLAYER_FACTION], w);
    assert_eq!((to_green(0), to_green(green)), (ENEMY, 2), "as its SetEnemy and SetAlly say");
}
