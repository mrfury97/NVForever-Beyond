//! Actor appearance on a synthetic plugin built in memory and decoded through the
//! repository schemas (no game data).

use fnv_actor::records::template;
use fnv_actor::resolve::{slot, HUMAN_SKELETON};
use fnv_actor::{ActorForms, Resolver};
use fnv_esm::raw::{write_subrecords, Subrecord};
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_sim::{FormId, FormStore};

fn sub(sig: &[u8; 4], data: Vec<u8>) -> Subrecord {
    Subrecord { sig: *sig, data, extended: false }
}

fn z(s: &str) -> Vec<u8> {
    let mut v = s.as_bytes().to_vec();
    v.push(0);
    v
}

fn cat(parts: &[&[u8]]) -> Vec<u8> {
    parts.concat()
}

fn record(sig: &[u8; 4], fid: u32, subs: &[Subrecord]) -> Vec<u8> {
    let payload = write_subrecords(subs);
    cat(&[sig, &(payload.len() as u32).to_le_bytes(), &0u32.to_le_bytes(), &fid.to_le_bytes(), &[0; 4], &15u16.to_le_bytes(), &[0; 2], &payload])
}

fn top(sig: &[u8; 4], body: &[u8]) -> Vec<u8> {
    cat(&[b"GRUP", &((24 + body.len()) as u32).to_le_bytes(), sig, &0i32.to_le_bytes(), &[0; 8], body])
}

fn tes4() -> Vec<u8> {
    let hedr = cat(&[&1.34f32.to_le_bytes(), &0i32.to_le_bytes(), &0x800u32.to_le_bytes()]);
    let payload = write_subrecords(&[sub(b"HEDR", hedr)]);
    cat(&[b"TES4", &(payload.len() as u32).to_le_bytes(), &1u32.to_le_bytes(), &0u32.to_le_bytes(), &[0; 4], &15u16.to_le_bytes(), &[0; 2], &payload])
}

fn fid(x: u32) -> Vec<u8> {
    x.to_le_bytes().to_vec()
}

fn floats(n: usize, v: f32) -> Vec<u8> {
    (0..n).flat_map(|_| v.to_le_bytes()).collect()
}

fn part(index: u32, model: Option<&str>, icon: Option<&str>) -> Vec<Subrecord> {
    let mut v = vec![sub(b"INDX", fid(index))];
    if let Some(m) = model {
        v.push(sub(b"MODL", z(m)));
    }
    if let Some(i) = icon {
        v.push(sub(b"ICON", z(i)));
    }
    v
}

fn acbs(flags: u32, template_flags: u16) -> Subrecord {
    let d = cat(&[
        &flags.to_le_bytes(),
        &[0; 2],
        &[0; 2],
        &1u16.to_le_bytes(),
        &[0; 2],
        &[0; 2],
        &100u16.to_le_bytes(),
        &0f32.to_le_bytes(),
        &0i16.to_le_bytes(),
        &template_flags.to_le_bytes(),
    ]);
    sub(b"ACBS", d)
}

fn armo(id: u32, edid: &str, slots: u32, dt: f32, male: &str, female: Option<&str>) -> Vec<u8> {
    armo_with(b"ARMO", id, edid, slots, dt, male, female, None)
}

#[allow(clippy::too_many_arguments)]
fn armo_with(sig: &[u8; 4], id: u32, edid: &str, slots: u32, dt: f32, male: &str, female: Option<&str>, bipl: Option<u32>) -> Vec<u8> {
    let mut subs = vec![
        sub(b"EDID", z(edid)),
        sub(b"BMDT", cat(&[&slots.to_le_bytes(), &[0u8, 0, 0, 0]])),
        sub(b"MODL", z(male)),
    ];
    if let Some(f) = female {
        subs.push(sub(b"MOD3", z(f)));
    }
    if let Some(l) = bipl {
        subs.push(sub(b"BIPL", fid(l)));
    }
    subs.push(sub(b"DATA", cat(&[&10i32.to_le_bytes(), &50i32.to_le_bytes(), &1f32.to_le_bytes()])));
    subs.push(sub(b"DNAM", cat(&[&0i16.to_le_bytes(), &[0; 2], &dt.to_le_bytes(), &0u16.to_le_bytes(), &[0; 2]])));
    record(sig, id, &subs)
}

const RACE: u32 = 0x100;
const HAIR: u32 = 0x101;
const HAIR_DEFAULT: u32 = 0x102;
const EYES: u32 = 0x103;
const BEARD: u32 = 0x104;
const BROW: u32 = 0x105;
const OUTFIT: u32 = 0x110; // upper body, DT 2
const ARMOR: u32 = 0x111; // upper body, DT 12
const COWBOY_HAT: u32 = 0x112; // hair + headband + hat
const HELMET: u32 = 0x113; // head + hair + hat
const WIG: u32 = 0x114; // hair
const GLOVES: u32 = 0x115; // both hands
const VAULT_SUIT: u32 = 0x116; // upper body; BIPL BARE_HANDS
const PIPBOY_GLOVE: u32 = 0x117; // left hand
const HAND_L: u32 = 0x118; // ARMA, left hand
const HAND_R: u32 = 0x119; // ARMA, right hand
const BARE_HANDS: u32 = 0x11A; // FLST: HAND_R, HAND_L
const DWELLER: u32 = 0x207; // vault suit + Pip-Boy Glove
const LEATHER: u32 = 0x11B; // upper body; BIPL LEATHER_GLOVES
const GLOVE_L: u32 = 0x11C; // ARMA, left hand, a glove model
const LEATHER_GLOVES: u32 = 0x11D; // FLST: GLOVE_L
const RANGER: u32 = 0x208; // leather + Pip-Boy Glove
const FIST_HAND: u32 = 0x11E; // ARMA, right hand, the power fist's metal hand
const FIST_LIST: u32 = 0x11F; // FLST: FIST_HAND
const POWER_FIST: u32 = 0x120; // WEAP, BIPL FIST_LIST
const MITTENS: u32 = 0x121; // ARMA, both hands, one glove model
const MITTEN_LIST: u32 = 0x122; // FLST: MITTENS
const PARKA: u32 = 0x123; // upper body; BIPL MITTEN_LIST
const HOLOGRAM: u32 = 0x124; // head, hair, upper body, both hands on its own record; no BIPL
const GAUNTLET: u32 = 0x125; // ARMA, right hand, the Bladed Gauntlet's only drawn model
const GAUNTLET_LIST: u32 = 0x126; // FLST: GAUNTLET
const BLADED: u32 = 0x127; // WEAP, no MODL, BIPL GAUNTLET_LIST
const BASE: u32 = 0x200; // man: outfit + armour + gloves, beard
const HATTED: u32 = 0x201; // cowboy hat
const HELMETED: u32 = 0x202;
const WIGGED: u32 = 0x203;
const WOMAN: u32 = 0x204; // female, outfit (with a female model), no hair: race default
const TEMPLATED: u32 = 0x205; // traits + model from LVLN -> BASE; own inventory (wig)
const MARKER: u32 = 0x206; // names marker_creature.nif
const LEVELED: u32 = 0x300; // LVLN -> BASE

fn plugin_bytes() -> Vec<u8> {
    let mut race = vec![
        sub(b"EDID", z("TestRace")),
        sub(b"DATA", cat(&[&[0u8; 14], &[0; 2], &1.0f32.to_le_bytes(), &0.95f32.to_le_bytes(), &1f32.to_le_bytes(), &1f32.to_le_bytes(), &0u32.to_le_bytes()])),
        sub(b"DNAM", cat(&[&fid(HAIR_DEFAULT), &fid(HAIR_DEFAULT)])),
        sub(b"NAM0", vec![]),
        sub(b"MNAM", vec![]),
    ];
    race.extend(part(0, Some("Characters\\Head\\HeadHuman.NIF"), Some("Characters\\Male\\HeadHuman.dds")));
    race.extend(part(1, None, Some("Characters\\Head\\EarsHuman.dds")));
    race.extend(part(2, Some("Characters\\Head\\MouthHuman.NIF"), None));
    race.extend(part(6, Some("Characters\\Head\\EyeLeftHuman.NIF"), None));
    race.extend(part(7, Some("Characters\\Head\\EyeRightHuman.NIF"), None));
    race.push(sub(b"FNAM", vec![]));
    race.extend(part(0, Some("Characters\\Head\\HeadFemale.NIF"), Some("Characters\\Female\\HeadHuman.dds")));
    race.push(sub(b"NAM1", vec![]));
    race.push(sub(b"MNAM", vec![]));
    race.extend(part(0, Some("characters\\_Male\\UpperBody.nif"), Some("Characters\\Male\\UpperBodyMale.dds")));
    race.extend(part(1, Some("characters\\_Male\\LeftHand.nif"), None));
    race.extend(part(2, Some("characters\\_Male\\RightHand.nif"), None));
    race.extend(part(3, Some("Characters\\_Male\\UpperBodyHumanMale.egt"), None));
    race.push(sub(b"FNAM", vec![]));
    race.extend(part(0, Some("Characters\\_Male\\FemaleUpperBody.NIF"), None));
    race.push(sub(b"HNAM", cat(&[&fid(HAIR), &fid(HAIR_DEFAULT)])));
    race.push(sub(b"ENAM", fid(EYES)));
    race.push(sub(b"MNAM", vec![]));
    race.push(sub(b"FGGS", floats(50, 0.5)));
    race.push(sub(b"FGGA", floats(30, 0.0)));
    race.push(sub(b"FGTS", floats(50, 0.25)));
    race.push(sub(b"SNAM", vec![0, 0]));
    race.push(sub(b"FNAM", vec![]));
    race.push(sub(b"FGGS", floats(50, -0.5)));
    race.push(sub(b"FGGA", floats(30, 0.0)));
    race.push(sub(b"FGTS", floats(50, 0.0)));
    race.push(sub(b"SNAM", vec![0, 0]));
    let race = record(b"RACE", RACE, &race);

    let hair = cat(&[
        &record(b"HAIR", HAIR, &[sub(b"EDID", z("HairA")), sub(b"MODL", z("Characters\\Hair\\HairA.NIF")), sub(b"ICON", z("Characters\\Hair\\HairA.dds")), sub(b"DATA", vec![1])]),
        &record(b"HAIR", HAIR_DEFAULT, &[sub(b"EDID", z("HairDefault")), sub(b"MODL", z("Characters\\Hair\\HairBase.NIF")), sub(b"ICON", z("Characters\\Hair\\HairBase.dds")), sub(b"DATA", vec![1])]),
    ]);
    let eyes = record(b"EYES", EYES, &[sub(b"EDID", z("EyeBlue")), sub(b"ICON", z("Characters\\Eyes\\EyeBlue.dds")), sub(b"DATA", vec![1])]);
    let hdpt = cat(&[
        &record(b"HDPT", BEARD, &[sub(b"EDID", z("Beard")), sub(b"MODL", z("Characters\\Hair\\Beard.nif")), sub(b"DATA", vec![1]), sub(b"HNAM", fid(BROW))]),
        &record(b"HDPT", BROW, &[sub(b"EDID", z("Brow")), sub(b"MODL", z("Characters\\Hair\\EyebrowM.nif")), sub(b"DATA", vec![1])]),
    ]);
    let armo = cat(&[
        &armo(OUTFIT, "Outfit", slot::UPPER_BODY, 2.0, "armor\\outfit.nif", Some("armor\\outfitF.nif")),
        &armo(ARMOR, "Armor", slot::UPPER_BODY, 12.0, "armor\\metal.nif", None),
        &armo(COWBOY_HAT, "CowboyHat", slot::HAIR | (1 << 9) | slot::HAT, 1.0, "armor\\cowboyhat.nif", None),
        &armo(HELMET, "Helmet", slot::HEAD | slot::HAIR | slot::HAT, 5.0, "armor\\helmet.nif", None),
        &armo(WIG, "Wig", slot::HAIR, 0.0, "armor\\wig.nif", None),
        &armo(GLOVES, "Gloves", slot::LEFT_HAND | slot::RIGHT_HAND, 1.0, "armor\\gloves.nif", None),
        &armo_with(b"ARMO", VAULT_SUIT, "VaultSuit", slot::UPPER_BODY, 0.0, "armor\\vaultsuit.nif", None, Some(BARE_HANDS)),
        &armo(PIPBOY_GLOVE, "PipBoyGlove", slot::LEFT_HAND, 0.0, "characters\\_male\\lefthandpipboyglove.nif", None),
        &armo_with(b"ARMO", LEATHER, "Leather", slot::UPPER_BODY, 3.0, "armor\\leather.nif", None, Some(LEATHER_GLOVES)),
        &armo_with(b"ARMO", PARKA, "Parka", slot::UPPER_BODY, 1.0, "armor\\parka.nif", None, Some(MITTEN_LIST)),
        &armo(HOLOGRAM, "HologramOutfit", slot::HEAD | slot::HAIR | slot::UPPER_BODY | slot::LEFT_HAND | slot::RIGHT_HAND, 0.0, "armor\\hologram.nif", None),
    ]);
    let arma = cat(&[
        &armo_with(b"ARMA", HAND_R, "BaseGloveR", slot::RIGHT_HAND, 0.0, "characters\\_male\\righthand.nif", None, None),
        &armo_with(b"ARMA", HAND_L, "BaseGloveL", slot::LEFT_HAND, 0.0, "characters\\_male\\lefthand.nif", None, None),
        &armo_with(b"ARMA", GLOVE_L, "LeatherGloveL", slot::LEFT_HAND, 0.0, "armor\\leather\\glovel.nif", None, None),
        &armo_with(b"ARMA", FIST_HAND, "ARMAPowerfist", slot::RIGHT_HAND, 0.0, "weapons\\hand2hand\\powerfist.nif", None, None),
        &armo_with(b"ARMA", MITTENS, "ParkaMittens", slot::LEFT_HAND | slot::RIGHT_HAND, 0.0, "armor\\parka\\mittens.nif", None, None),
        &armo_with(b"ARMA", GAUNTLET, "ARMABladedGuantlet", slot::RIGHT_HAND, 0.0, "weapons\\hand2hand\\bladedguantlet.nif", None, None),
    ]);
    let weap = cat(&[
        &record(b"WEAP", POWER_FIST, &[sub(b"EDID", z("WeapPowerFist")), sub(b"MODL", z("weapons\\hand2hand\\powerfistrigid.nif")), sub(b"BIPL", fid(FIST_LIST))]),
        &record(b"WEAP", BLADED, &[sub(b"EDID", z("WeapBladedGauntlet")), sub(b"MOD4", z("weapons\\hand2hand\\bladedgauntlet_GO.NIF")), sub(b"BIPL", fid(GAUNTLET_LIST))]),
    ]);
    let flst = cat(&[
        &record(b"FLST", BARE_HANDS, &[sub(b"EDID", z("BaseHands")), sub(b"LNAM", fid(HAND_R)), sub(b"LNAM", fid(HAND_L))]),
        &record(b"FLST", LEATHER_GLOVES, &[sub(b"EDID", z("LeatherGloves")), sub(b"LNAM", fid(GLOVE_L))]),
        &record(b"FLST", FIST_LIST, &[sub(b"EDID", z("WeaponPowerfist")), sub(b"LNAM", fid(FIST_HAND))]),
        &record(b"FLST", MITTEN_LIST, &[sub(b"EDID", z("ParkaMittens")), sub(b"LNAM", fid(MITTENS))]),
        &record(b"FLST", GAUNTLET_LIST, &[sub(b"EDID", z("WeaponBladedGauntlet")), sub(b"LNAM", fid(GAUNTLET))]),
    ]);
    let cnto = |item: u32| sub(b"CNTO", cat(&[&fid(item), &1i32.to_le_bytes()]));
    let npc = |id: u32, edid: &str, flags: u32, tf: u16, extra: Vec<Subrecord>| {
        let mut subs = vec![
            sub(b"EDID", z(edid)),
            sub(b"MODL", z("Characters\\_Male\\Skeleton.NIF")),
            acbs(flags, tf),
            sub(b"RNAM", fid(RACE)),
            sub(b"ENAM", fid(EYES)),
            sub(b"HCLR", vec![10, 20, 30, 0]),
            sub(b"FGGS", floats(50, 1.0)),
            sub(b"FGGA", floats(30, 0.0)),
            sub(b"FGTS", floats(50, 0.5)),
        ];
        subs.extend(extra);
        record(b"NPC_", id, &subs)
    };
    let npcs = cat(&[
        &npc(BASE, "Base", 0, 0, vec![cnto(OUTFIT), cnto(ARMOR), cnto(GLOVES), sub(b"PNAM", fid(BEARD)), sub(b"HNAM", fid(HAIR)), sub(b"NAM6", 1.05f32.to_le_bytes().to_vec())]),
        &npc(HATTED, "Hatted", 0, 0, vec![cnto(COWBOY_HAT), sub(b"HNAM", fid(HAIR))]),
        &npc(HELMETED, "Helmeted", 0, 0, vec![cnto(HELMET), sub(b"PNAM", fid(BEARD)), sub(b"HNAM", fid(HAIR))]),
        &npc(WIGGED, "Wigged", 0, 0, vec![cnto(WIG), sub(b"HNAM", fid(HAIR))]),
        &npc(WOMAN, "Woman", 1, 0, vec![cnto(OUTFIT)]),
        &npc(DWELLER, "Dweller", 0, 0, vec![cnto(VAULT_SUIT), cnto(PIPBOY_GLOVE), sub(b"HNAM", fid(HAIR))]),
        &npc(RANGER, "Ranger", 0, 0, vec![cnto(LEATHER), cnto(PIPBOY_GLOVE), sub(b"HNAM", fid(HAIR))]),
        &npc(
            TEMPLATED,
            "Templated",
            1,
            template::TRAITS | template::MODEL_ANIMATION,
            vec![sub(b"TPLT", fid(LEVELED)), cnto(WIG), sub(b"NAM6", 0.9f32.to_le_bytes().to_vec())],
        ),
        &record(b"NPC_", MARKER, &[sub(b"EDID", z("Marker")), sub(b"MODL", z("marker_creature.nif")), acbs(0, 0), sub(b"RNAM", fid(RACE))]),
    ]);
    let lvlo = |level: u16, item: u32| sub(b"LVLO", cat(&[&level.to_le_bytes(), &[0; 2], &fid(item), &1u16.to_le_bytes(), &[0; 2]]));
    let lvln = record(b"LVLN", LEVELED, &[sub(b"EDID", z("LvlTest")), sub(b"LVLD", vec![0]), sub(b"LVLF", vec![0]), lvlo(1, BASE)]);
    cat(&[
        &tes4(),
        &top(b"HAIR", &hair),
        &top(b"EYES", &eyes),
        &top(b"HDPT", &hdpt),
        &top(b"RACE", &race),
        &top(b"ARMO", &armo),
        &top(b"ARMA", &arma),
        &top(b"FLST", &flst),
        &top(b"WEAP", &weap),
        &top(b"NPC_", &npcs),
        &top(b"LVLN", &lvln),
    ])
}

fn schema() -> Schema {
    Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap()
}

struct Fixture {
    actors: ActorForms,
    forms: FormStore,
}

fn fixture() -> Fixture {
    let plugins = vec![Plugin::parse(&plugin_bytes(), "Test.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let s = schema();
    Fixture { actors: ActorForms::build(&lo, &s), forms: FormStore::build(&lo, &s) }
}

fn roles(a: &fnv_actor::Appearance) -> Vec<String> {
    a.parts.iter().map(|p| format!("{} {}", p.role, p.model.rsplit('\\').next().unwrap())).collect()
}

#[test]
fn race_sections_load_positionally() {
    let f = fixture();
    assert!(f.actors.issues.is_empty(), "{:?}", f.actors.issues.to_json());
    let r = &f.actors.races[&FormId(RACE)];
    assert_eq!(r.head[0].iter().map(|p| p.index).collect::<Vec<_>>(), vec![0, 1, 2, 6, 7]);
    assert_eq!(r.head[1].len(), 1);
    assert_eq!(r.body[0].iter().map(|p| p.index).collect::<Vec<_>>(), vec![0, 1, 2, 3]);
    assert_eq!(r.body[1].len(), 1);
    assert_eq!(r.head[0][1].model, None);
    assert_eq!(r.head[0][1].icon.as_deref(), Some("Characters\\Head\\EarsHuman.dds"));
    assert_eq!(r.height, [1.0, f64::from(0.95f32)]);
    assert_eq!(r.default_hair, [Some(FormId(HAIR_DEFAULT)), Some(FormId(HAIR_DEFAULT))]);
    let fg = |s: usize| r.facegen[s].as_ref().unwrap();
    assert_eq!((fg(0).fggs.len(), fg(0).fgga.len(), fg(0).fgts.len()), (50, 30, 50));
    assert_eq!((fg(0).fggs[0], fg(1).fggs[0]), (0.5, -0.5));
    assert_eq!(f.actors.head_parts[&FormId(BEARD)].extra, vec![FormId(BROW)]);
}

#[test]
fn best_protection_is_worn_and_covers_race_parts() {
    let f = fixture();
    let r = Resolver { actors: &f.actors, forms: &f.forms };
    let a = r.resolve(FormId(BASE), FormId(0x900)).unwrap();
    assert_eq!(a.worn, vec![FormId(ARMOR), FormId(GLOVES)]);
    assert_eq!(a.skeleton, HUMAN_SKELETON);
    assert!(!a.hat);
    assert_eq!(
        roles(&a),
        vec![
            "head:head headhuman.nif",
            "head:mouth mouthhuman.nif",
            "head:left_eye eyelefthuman.nif",
            "head:right_eye eyerighthuman.nif",
            "head_part beard.nif",
            "head_part eyebrowm.nif",
            "hair haira.nif",
            "armor metal.nif",
            "armor gloves.nif",
        ]
    );
    assert_eq!(a.parts[0].texture.as_deref(), Some("textures\\characters\\male\\headhuman.dds"));
    assert_eq!(a.parts[2].texture.as_deref(), Some("textures\\characters\\eyes\\eyeblue.dds"));
    assert_eq!(a.hair_color, Some([10, 20, 30]));
    assert_eq!(a.body_egt.as_deref(), Some("meshes\\characters\\_male\\upperbodyhumanmale.egt"));
    assert_eq!(a.facegen.as_ref().unwrap().fggs[0], 1.0);
    // The face is shaped by the NPC's values plus the race's for its sex (male: 0.5).
    let shape = a.shape_facegen(true).unwrap();
    assert_eq!((shape.fggs[0], shape.fggs.len(), shape.fgga.len(), shape.fgts.len()), (1.5, 50, 30, 0));
    assert_eq!(a.shape_facegen(false).unwrap().fggs[0], 1.0);
}

#[test]
fn an_addon_gives_way_to_a_worn_item_in_its_slot() {
    // The vault suits' BIPL names the bare hands as addons; the Pip-Boy Glove takes the
    // left hand itself, so only the right bare hand is drawn with the suit (#1067).
    let f = fixture();
    assert!(f.actors.issues.is_empty(), "{:?}", f.actors.issues.to_json());
    assert_eq!(f.actors.armors[&FormId(VAULT_SUIT)].addons, vec![FormId(HAND_R), FormId(HAND_L)]);
    let r = Resolver { actors: &f.actors, forms: &f.forms };
    let a = r.resolve(FormId(DWELLER), FormId(0x904)).unwrap();
    let armor: Vec<String> = roles(&a).into_iter().filter(|p| !p.starts_with("head") && !p.starts_with("hair")).collect();
    assert_eq!(armor, vec!["armor vaultsuit.nif", "armor righthand.nif", "armor lefthandpipboyglove.nif"]);
    // The first-person arms are drawn from the same parts: one left hand, the glove's
    // `1st` model (#1366).
    let (fa, _) = fnv_actor::first_person::appearance(&f.actors, &a, |p| p.ends_with("1st.nif"));
    assert_eq!(roles(&fa), vec!["armor vaultsuit.nif", "armor righthand1st.nif", "armor lefthandpipboyglove1st.nif"]);
    // An outfit's glove is no bare hand: the Pip-Boy Glove gives way to it.
    let a = r.resolve(FormId(RANGER), FormId(0x905)).unwrap();
    let armor: Vec<String> = roles(&a).into_iter().filter(|p| !p.starts_with("head") && !p.starts_with("hair")).collect();
    assert_eq!(armor, vec!["body:right_hand righthand.nif", "armor leather.nif", "armor glovel.nif"]);
}

#[test]
fn a_worn_item_with_more_slots_takes_them_on_its_own_record() {
    // The hologram outfits declare both hands on their own record and list no addon; the
    // Pip-Boy Glove gives way to them, as to an outfit's glove addon, so one left hand is
    // drawn (#1523). Plain gloves on both hands do the same.
    let f = fixture();
    assert!(f.actors.issues.is_empty(), "{:?}", f.actors.issues.to_json());
    assert!(f.actors.armors[&FormId(HOLOGRAM)].addons.is_empty());
    let r = Resolver { actors: &f.actors, forms: &f.forms };
    let a = r.resolve_wearing(FormId(DWELLER), FormId(0x908), Some(&[FormId(HOLOGRAM), FormId(PIPBOY_GLOVE)])).unwrap();
    assert_eq!(roles(&a), vec!["armor hologram.nif"]);
    let a = r.resolve_wearing(FormId(DWELLER), FormId(0x908), Some(&[FormId(PIPBOY_GLOVE), FormId(HOLOGRAM)])).unwrap();
    assert_eq!(roles(&a), vec!["armor hologram.nif"]);
    let body = |a: &fnv_actor::Appearance| roles(a).into_iter().filter(|p| !p.starts_with("head") && !p.starts_with("hair")).collect::<Vec<_>>();
    let a = r.resolve_wearing(FormId(DWELLER), FormId(0x908), Some(&[FormId(VAULT_SUIT), FormId(GLOVES), FormId(PIPBOY_GLOVE)])).unwrap();
    assert_eq!(body(&a), vec!["armor vaultsuit.nif", "armor gloves.nif"]);
    // The glove still stays with an item that does not take its whole slot set.
    let a = r.resolve_wearing(FormId(DWELLER), FormId(0x908), Some(&[FormId(OUTFIT), FormId(PIPBOY_GLOVE)])).unwrap();
    assert_eq!(body(&a), vec!["body:right_hand righthand.nif", "armor outfit.nif", "armor lefthandpipboyglove.nif"]);
}

#[test]
fn a_held_weapons_addon_takes_the_hand() {
    // WEAP BIPL (the power fist's `ARMAPowerfist`, Right Hand): held, its hand model is
    // drawn and the bare right hand is not, whether the race's or a worn addon's (#1586).
    let f = fixture();
    assert!(f.actors.issues.is_empty(), "{:?}", f.actors.issues.to_json());
    assert_eq!(f.actors.weapons[&FormId(POWER_FIST)].addons, vec![FormId(FIST_HAND)]);
    let r = Resolver { actors: &f.actors, forms: &f.forms };
    let body = |a: &fnv_actor::Appearance| roles(a).into_iter().filter(|p| !p.starts_with("head") && !p.starts_with("hair")).collect::<Vec<_>>();
    let a = r.resolve_wearing(FormId(DWELLER), FormId(0x906), Some(&[FormId(VAULT_SUIT), FormId(POWER_FIST)])).unwrap();
    assert_eq!(body(&a), vec!["armor vaultsuit.nif", "armor lefthand.nif", "armor powerfist.nif"]);
    let a = r.resolve_wearing(FormId(RANGER), FormId(0x907), Some(&[FormId(LEATHER), FormId(POWER_FIST)])).unwrap();
    assert_eq!(body(&a), vec!["armor leather.nif", "armor glovel.nif", "armor powerfist.nif"]);
    // Not held: the bare hand as before.
    let a = r.resolve_wearing(FormId(RANGER), FormId(0x907), Some(&[FormId(LEATHER)])).unwrap();
    assert_eq!(body(&a), vec!["body:right_hand righthand.nif", "armor leather.nif", "armor glovel.nif"]);
    // An outfit's addon that covers both hands gives way too, so the right hand is not
    // drawn twice; the race's bare left hand shows in its place.
    let a = r.resolve_wearing(FormId(RANGER), FormId(0x907), Some(&[FormId(PARKA)])).unwrap();
    assert_eq!(body(&a), vec!["armor parka.nif", "armor mittens.nif"]);
    let a = r.resolve_wearing(FormId(RANGER), FormId(0x907), Some(&[FormId(PARKA), FormId(POWER_FIST)])).unwrap();
    assert_eq!(body(&a), vec!["body:left_hand lefthand.nif", "armor parka.nif", "armor powerfist.nif"]);
}

#[test]
fn the_first_person_arms_wear_a_fist_weapons_only_model() {
    // A hand-to-hand weapon with no model of its own (the Bladed Gauntlet: no MODL, no
    // first-person model, BIPL `ARMABladedGuantlet`, Right Hand) is drawn in first person
    // by its addon, as on the third-person body; one with a model (the power fist's rigid
    // gauntlet) is drawn by that model over the arms' bare hand (#3226).
    use fnv_actor::first_person;
    let f = fixture();
    assert!(f.actors.issues.is_empty(), "{:?}", f.actors.issues.to_json());
    assert_eq!(f.actors.weapons[&FormId(BLADED)].model, None);
    assert!(first_person::wears_weapon_addons(&f.actors.weapons[&FormId(BLADED)]));
    assert!(!first_person::wears_weapon_addons(&f.actors.weapons[&FormId(POWER_FIST)]));
    // A weapon whose model is one of its own addons' (the boxing gloves: MODL the left
    // glove, BIPL both gloves) is worn as its addons too (#5859); the power fist's rigid
    // model is not its metal hand's, so it keeps the bare hand.
    let mut gloves = f.actors.weapons[&FormId(BLADED)].clone();
    gloves.model = Some("Weapons/Hand2Hand/BladedGuantlet.NIF".into());
    assert!(!first_person::wears_weapon_addons(&gloves));
    assert!(first_person::model_is_own_addon(&f.actors, &gloves));
    assert!(first_person::wears_weapon_addons_of(&f.actors, &gloves));
    assert!(!first_person::model_is_own_addon(&f.actors, &f.actors.weapons[&FormId(POWER_FIST)]));
    assert!(!first_person::wears_weapon_addons_of(&f.actors, &f.actors.weapons[&FormId(POWER_FIST)]));
    // Any view's model is judged the same way (the third-person body and NPCs, #6595):
    // the addon's model, spelt with other case, slashes and a `meshes\` prefix, is it;
    // the power fist's rigid model and another path are not.
    assert!(first_person::is_own_addon_model(&f.actors, &gloves, r"meshes\weapons\hand2hand\bladedguantlet.nif"));
    let fist = &f.actors.weapons[&FormId(POWER_FIST)];
    assert!(!first_person::is_own_addon_model(&f.actors, fist, fist.model.as_deref().unwrap()));
    assert!(!first_person::is_own_addon_model(&f.actors, &gloves, "Weapons/Hand2Hand/Other.NIF"));
    let r = Resolver { actors: &f.actors, forms: &f.forms };
    // (the first-person rig's parts, the addons it wears)
    let first = |wearing: &[u32]| {
        let wearing: Vec<FormId> = wearing.iter().copied().map(FormId).collect();
        let worn = first_person::first_person_worn(&f.actors, &wearing);
        let a = r.resolve_wearing(FormId(RANGER), FormId(0x909), Some(&worn)).unwrap();
        let (fa, _) = first_person::appearance(&f.actors, &a, |p| p.ends_with("hand1st.nif"));
        let addons: Vec<u32> = first_person::worn_addons(&f.actors, &worn, &fa).into_iter().map(|x| x.0).collect();
        (roles(&fa), addons)
    };
    let parts = |p: &[&str]| p.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    // The gauntlet takes the right hand: the race's bare hand is not drawn under it.
    assert_eq!(first(&[LEATHER, BLADED]), (parts(&["armor leather.nif", "armor glovel.nif", "armor bladedguantlet.nif"]), vec![GLOVE_L, GAUNTLET]));
    // A worn addon on its slot gives way, as on the third-person body: the parka's
    // mittens (both hands) are not drawn, the race's bare left hand is.
    assert_eq!(first(&[PARKA, BLADED]), (parts(&["body:left_hand lefthand1st.nif", "armor parka.nif", "armor bladedguantlet.nif"]), vec![GAUNTLET]));
    // The power fist keeps the bare hand in first person; its addon is the third-person
    // body's only.
    assert_eq!(first(&[LEATHER, POWER_FIST]), (parts(&["body:right_hand righthand1st.nif", "armor leather.nif", "armor glovel.nif"]), vec![GLOVE_L]));
    // Unequipped: the gauntlet is gone and the bare hand back.
    assert_eq!(first(&[LEATHER]), (parts(&["body:right_hand righthand1st.nif", "armor leather.nif", "armor glovel.nif"]), vec![GLOVE_L]));
}

#[test]
fn headgear_rules() {
    let f = fixture();
    let r = Resolver { actors: &f.actors, forms: &f.forms };
    let hatted = r.resolve(FormId(HATTED), FormId(0x901)).unwrap();
    assert!(hatted.hat);
    assert!(roles(&hatted).contains(&"hair haira.nif".to_string()));
    assert!(roles(&hatted).contains(&"body:upper_body upperbody.nif".to_string()));

    let helmeted = r.resolve(FormId(HELMETED), FormId(0x902)).unwrap();
    assert!(roles(&helmeted).iter().all(|p| !p.starts_with("head") && !p.starts_with("hair")), "{:?}", roles(&helmeted));

    let wigged = r.resolve(FormId(WIGGED), FormId(0x903)).unwrap();
    assert!(!wigged.hat);
    assert!(roles(&wigged).iter().all(|p| !p.starts_with("hair")));
    assert!(roles(&wigged).contains(&"armor wig.nif".to_string()));
}

#[test]
fn female_parts_models_and_default_hair() {
    let f = fixture();
    let r = Resolver { actors: &f.actors, forms: &f.forms };
    let a = r.resolve(FormId(WOMAN), FormId(0x904)).unwrap();
    assert!(a.female);
    assert_eq!(a.race_height, f64::from(0.95f32));
    assert_eq!(roles(&a), vec!["head:head headfemale.nif", "hair hairbase.nif", "armor outfitf.nif"]);
}

#[test]
fn templates_follow_their_groups() {
    let f = fixture();
    let r = Resolver { actors: &f.actors, forms: &f.forms };
    let a = r.resolve(FormId(TEMPLATED), FormId(0x905)).unwrap();
    // Traits (sex) and model (hair, head parts) from BASE through the LVLN; the
    // inventory is its own: a wig.
    assert!(!a.female);
    assert_eq!(a.worn, vec![FormId(WIG)]);
    assert!(roles(&a).contains(&"head_part beard.nif".to_string()));
    assert!(roles(&a).iter().all(|p| !p.starts_with("hair")));
    // Height (NAM6) is on the Traits tab: BASE's, not its own 0.9 (#7380).
    assert_eq!(a.height, f64::from(1.05f32));
    assert_eq!(r.resolve(FormId(BASE), FormId(0x906)).unwrap().height, f64::from(1.05f32));
}

#[test]
fn editor_marker_skeleton_falls_back() {
    let f = fixture();
    let r = Resolver { actors: &f.actors, forms: &f.forms };
    let a = r.resolve(FormId(MARKER), FormId(0x906)).unwrap();
    assert_eq!(a.skeleton, HUMAN_SKELETON);
}

fn tes4_with_masters(masters: &[&str]) -> Vec<u8> {
    let hedr = cat(&[&1.34f32.to_le_bytes(), &0i32.to_le_bytes(), &0x800u32.to_le_bytes()]);
    let mut subs = vec![sub(b"HEDR", hedr)];
    for m in masters {
        subs.push(sub(b"MAST", z(m)));
        subs.push(sub(b"DATA", vec![0; 8]));
    }
    let payload = write_subrecords(&subs);
    cat(&[b"TES4", &(payload.len() as u32).to_le_bytes(), &0u32.to_le_bytes(), &0u32.to_le_bytes(), &[0; 4], &15u16.to_le_bytes(), &[0; 2], &payload])
}

fn record_flagged(sig: &[u8; 4], flags: u32, fid: u32, subs: &[Subrecord]) -> Vec<u8> {
    let payload = write_subrecords(subs);
    cat(&[sig, &(payload.len() as u32).to_le_bytes(), &flags.to_le_bytes(), &fid.to_le_bytes(), &[0; 4], &15u16.to_le_bytes(), &[0; 2], &payload])
}

fn race_data(flags: u32) -> Subrecord {
    sub(
        b"DATA",
        cat(&[&[0u8; 16], &1.0f32.to_le_bytes(), &1.0f32.to_le_bytes(), &1.0f32.to_le_bytes(), &1.0f32.to_le_bytes(), &flags.to_le_bytes()]),
    )
}

#[test]
fn multi_plugin_race_hair_and_eye_merge_and_playable_sharing() {
    // Base.esm (plugin 0): Race A (playable), Race B (playable), Race C (non-playable),
    // Hair1 (playable), Eye1 (playable), HairB (playable), EyeB (playable),
    // HairNpcOnly (non-playable), EyeNpcOnly (non-playable), HairDeleted (deleted in Mod2).
    const RACE_A: u32 = 0x0000_0810;
    const RACE_B: u32 = 0x0000_0811;
    const RACE_C: u32 = 0x0000_0812;
    const HAIR_1: u32 = 0x0000_0820;
    const HAIR_B: u32 = 0x0000_0821;
    const HAIR_NPC: u32 = 0x0000_0822;
    const HAIR_DEL: u32 = 0x0000_0823;
    const EYE_1: u32 = 0x0000_0830;
    const EYE_B: u32 = 0x0000_0831;
    const EYE_NPC: u32 = 0x0000_0832;

    // Mod1 (plugin 1) defines local 0x0100_0840 / 0x0100_0850 -> global 0x0100_0840 / 0x0100_0850.
    const HAIR_2_LOCAL: u32 = 0x0100_0840;
    const EYE_2_LOCAL: u32 = 0x0100_0850;
    const HAIR_2: u32 = 0x0100_0840;
    const EYE_2: u32 = 0x0100_0850;

    // Mod2 (plugin 2) defines local 0x0100_0840 / 0x0100_0850 -> global 0x0200_0840 / 0x0200_0850.
    const HAIR_3_LOCAL: u32 = 0x0100_0840;
    const EYE_3_LOCAL: u32 = 0x0100_0850;
    const HAIR_3: u32 = 0x0200_0840;
    const EYE_3: u32 = 0x0200_0850;

    let hair_rec = |id: u32, edid: &str, flags: u8| {
        record(b"HAIR", id, &[sub(b"EDID", z(edid)), sub(b"FULL", z(edid)), sub(b"MODL", z("Characters\\Hair\\Test.nif")), sub(b"DATA", vec![flags])])
    };
    let eye_rec = |id: u32, edid: &str, flags: u8| {
        record(b"EYES", id, &[sub(b"EDID", z(edid)), sub(b"FULL", z(edid)), sub(b"ICON", z("Characters\\Eyes\\Test.dds")), sub(b"DATA", vec![flags])])
    };
    let race_rec = |id: u32, edid: &str, playable: bool, hairs: &[u32], eyes: &[u32]| {
        let hnam: Vec<u8> = hairs.iter().flat_map(|&x| fid(x)).collect();
        let enam: Vec<u8> = eyes.iter().flat_map(|&x| fid(x)).collect();
        record(
            b"RACE",
            id,
            &[sub(b"EDID", z(edid)), sub(b"FULL", z(edid)), race_data(u32::from(playable)), sub(b"HNAM", hnam), sub(b"ENAM", enam)],
        )
    };

    let base_bytes = cat(&[
        &tes4(),
        &top(
            b"HAIR",
            &cat(&[
                &hair_rec(HAIR_1, "Hair1", 1),
                &hair_rec(HAIR_B, "HairB", 1),
                &hair_rec(HAIR_NPC, "HairNpc", 0),
                &hair_rec(HAIR_DEL, "HairDel", 1),
            ]),
        ),
        &top(b"EYES", &cat(&[&eye_rec(EYE_1, "Eye1", 1), &eye_rec(EYE_B, "EyeB", 1), &eye_rec(EYE_NPC, "EyeNpc", 0)])),
        &top(
            b"RACE",
            &cat(&[
                &race_rec(RACE_A, "RaceA", true, &[HAIR_1, HAIR_DEL], &[EYE_1]),
                &race_rec(RACE_B, "RaceB", true, &[HAIR_B], &[EYE_B]),
                &race_rec(RACE_C, "RaceC", false, &[HAIR_NPC], &[EYE_NPC]),
            ]),
        ),
    ]);

    let mod1_bytes = cat(&[
        &tes4_with_masters(&["Base.esm"]),
        &top(b"HAIR", &hair_rec(HAIR_2_LOCAL, "Hair2", 1)),
        &top(b"EYES", &eye_rec(EYE_2_LOCAL, "Eye2", 1)),
        &top(b"RACE", &race_rec(RACE_A, "RaceA", true, &[HAIR_1, HAIR_2_LOCAL], &[EYE_1, EYE_2_LOCAL])),
    ]);

    let mod2_bytes = cat(&[
        &tes4_with_masters(&["Base.esm"]),
        &top(b"HAIR", &cat(&[&hair_rec(HAIR_3_LOCAL, "Hair3", 1), &record_flagged(b"HAIR", 0x20, HAIR_DEL, &[sub(b"EDID", z("HairDel"))])])),
        &top(b"EYES", &eye_rec(EYE_3_LOCAL, "Eye3", 1)),
        &top(b"RACE", &race_rec(RACE_A, "RaceA", true, &[HAIR_1, HAIR_3_LOCAL], &[EYE_1, EYE_3_LOCAL])),
    ]);

    let plugins = vec![
        Plugin::parse(&base_bytes, "Base.esm".into()).unwrap(),
        Plugin::parse(&mod1_bytes, "HairMod1.esp".into()).unwrap(),
        Plugin::parse(&mod2_bytes, "HairMod2.esp".into()).unwrap(),
    ];
    let lo = LoadOrder::new(&plugins).unwrap();
    let s = schema();

    // 1. Default / OFF: vanilla last-winner wins (Hair1 + Hair3, Eye1 + Eye3).
    let vanilla = ActorForms::build(&lo, &s);
    assert_eq!(vanilla.races[&FormId(RACE_A)].hairs, vec![FormId(HAIR_1), FormId(HAIR_3)]);
    assert_eq!(vanilla.races[&FormId(RACE_A)].eyes, vec![FormId(EYE_1), FormId(EYE_3)]);
    assert_eq!(vanilla.races[&FormId(RACE_B)].hairs, vec![FormId(HAIR_B)]);
    assert_eq!(vanilla.races[&FormId(RACE_C)].hairs, vec![FormId(HAIR_NPC)]);

    // 2. Merge ON, Share OFF: Race A unions Base + Mod1 + Mod2 in deterministic order,
    // deduplicating Hair1/Eye1 and filtering deleted HairDel. Race B and Race C stay untouched.
    let merge_only = fnv_actor::RaceHairEyeMerge { merge_overrides: true, share_playable: false };
    let merged = ActorForms::build_with_race_merge(&lo, &s, merge_only);
    assert_eq!(merged.races[&FormId(RACE_A)].hairs, vec![FormId(HAIR_1), FormId(HAIR_2), FormId(HAIR_3)]);
    assert_eq!(merged.races[&FormId(RACE_A)].eyes, vec![FormId(EYE_1), FormId(EYE_2), FormId(EYE_3)]);
    assert_eq!(merged.races[&FormId(RACE_B)].hairs, vec![FormId(HAIR_B)]);
    assert_eq!(merged.races[&FormId(RACE_B)].eyes, vec![FormId(EYE_B)]);
    assert_eq!(merged.races[&FormId(RACE_C)].hairs, vec![FormId(HAIR_NPC)]);

    // Character creator Catalogue reflects the merged lists too.
    let cat_merged = fnv_actor::creator::Catalogue::build(&merged, true);
    let race_a_choice = cat_merged.race(FormId(RACE_A)).unwrap();
    assert_eq!(race_a_choice.hairs[0].iter().map(|c| c.id).collect::<Vec<_>>(), vec![FormId(HAIR_1), FormId(HAIR_2), FormId(HAIR_3)]);
    assert_eq!(race_a_choice.eyes[0].iter().map(|c| c.id).collect::<Vec<_>>(), vec![FormId(EYE_1), FormId(EYE_2), FormId(EYE_3)]);

    // 3. Merge ON + Share Playable ON: Playable Race B keeps its own HairB/EyeB first, then
    // receives all playable hairs/eyes (Hair1, Hair2, Hair3 / Eye1, Eye2, Eye3), excluding
    // non-playable HairNpc/EyeNpc and deleted HairDel; non-playable Race C stays untouched.
    let merge_and_share = fnv_actor::RaceHairEyeMerge { merge_overrides: true, share_playable: true };
    let mut shared = vanilla;
    shared.apply_race_merge(merge_and_share);
    assert_eq!(
        shared.races[&FormId(RACE_B)].hairs,
        vec![FormId(HAIR_B), FormId(HAIR_1), FormId(HAIR_2), FormId(HAIR_3)]
    );
    assert_eq!(
        shared.races[&FormId(RACE_B)].eyes,
        vec![FormId(EYE_B), FormId(EYE_1), FormId(EYE_2), FormId(EYE_3)]
    );
    assert_eq!(shared.races[&FormId(RACE_C)].hairs, vec![FormId(HAIR_NPC)]);
    assert_eq!(shared.races[&FormId(RACE_C)].eyes, vec![FormId(EYE_NPC)]);

    // Turning both switches back off restores exact vanilla winning lists.
    shared.apply_race_merge(fnv_actor::RaceHairEyeMerge::default());
    assert_eq!(shared.races[&FormId(RACE_A)].hairs, vec![FormId(HAIR_1), FormId(HAIR_3)]);
    assert_eq!(shared.races[&FormId(RACE_B)].hairs, vec![FormId(HAIR_B)]);
}
