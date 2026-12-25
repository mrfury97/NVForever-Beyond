//! Barter lists what a script added with `AddItemHealthPercent` to a merchant's container
//! whose base lacks the Respawns flag (#9609): at once, after a save and load, and after an
//! absence that resets the cell. Through the real barter request and open systems, on a
//! synthetic plugin (no game data). What the container itself keeps:
//! `crates/fnv-game/tests/vendor_added_stock.rs`.
use super::*;
use fnv_esm::{raw::{write_subrecords, Subrecord}, Plugin};

const SHOP: u32 = 0x200;
const ELSEWHERE: u32 = 0x201;
const VENDOR: u32 = 0x301;
const TRUNK: u32 = 0x310;
const VENDOR_BASE: u32 = 0x801;
const TRUNK_BASE: u32 = 0x820;
const ARMOR: u32 = 0x901;
const RIFLE: u32 = 0x902;
/// What the trunk's base holds.
const VEST: u32 = 0x903;

fn sub(sig: &[u8; 4], data: Vec<u8>) -> Subrecord {
    Subrecord { sig: *sig, data, extended: false }
}
fn z(text: &str) -> Vec<u8> {
    [text.as_bytes(), &[0]].concat()
}
fn record(sig: &[u8; 4], id: u32, subs: &[Subrecord]) -> Vec<u8> {
    let body = write_subrecords(subs);
    [&sig[..], &(body.len() as u32).to_le_bytes(), &[0; 4], &id.to_le_bytes(), &[0; 4], &15u16.to_le_bytes(), &[0; 2], &body].concat()
}
fn group(label: [u8; 4], kind: i32, body: &[u8]) -> Vec<u8> {
    [&b"GRUP"[..], &((24 + body.len()) as u32).to_le_bytes(), &label, &kind.to_le_bytes(), &[0; 8], body].concat()
}
fn top(sig: &[u8; 4], body: &[u8]) -> Vec<u8> {
    group(*sig, 0, body)
}

fn plugin() -> Vec<u8> {
    let glob = |id: u32, name: &str, v: f32| record(b"GLOB", id, &[sub(b"EDID", z(name)), sub(b"FNAM", vec![b'f']), sub(b"FLTV", v.to_le_bytes().to_vec())]);
    let globs = [glob(0xA01, "GameYear", 2281.0), glob(0xA02, "GameMonth", 9.0), glob(0xA03, "GameDay", 19.0), glob(0xA04, "GameHour", 9.0), glob(0xA05, "GameDaysPassed", 1.0)].concat();
    // Biped slot bits, general flags (Playable is the absence of bit 6).
    let armor = |id: u32, name: &str| {
        record(b"ARMO", id, &[sub(b"EDID", z(name)), sub(b"FULL", z(name)), sub(b"BMDT", vec![4, 0, 0, 0, 0, 0, 0, 0]), sub(b"DATA", [500i32.to_le_bytes(), 1000i32.to_le_bytes(), 45f32.to_le_bytes()].concat())])
    };
    let rifle = record(b"WEAP", RIFLE, &[sub(b"EDID", z("TestRifle")), sub(b"FULL", z("TestRifle")), sub(b"DATA", [300i32.to_le_bytes().to_vec(), 400i32.to_le_bytes().to_vec(), 12f32.to_le_bytes().to_vec(), vec![0; 3]].concat())]);
    // The vendor sells weapons and armour.
    let services = fnv_game::services::WEAPONS | fnv_game::services::ARMOR;
    let vendor = record(b"NPC_", VENDOR_BASE, &[sub(b"AIDT", [&[0u8; 8][..], &services.to_le_bytes(), &[0u8; 8]].concat())]);
    // DATA: flags (Respawns, bit 1, not set) and weight.
    let trunk = record(b"CONT", TRUNK_BASE, &[sub(b"CNTO", [VEST.to_le_bytes(), 1i32.to_le_bytes()].concat()), sub(b"DATA", vec![0; 5])]);
    let refs = [
        record(b"ACHR", VENDOR, &[sub(b"EDID", z("VendorRef")), sub(b"NAME", VENDOR_BASE.to_le_bytes().to_vec()), sub(b"XMRC", TRUNK.to_le_bytes().to_vec()), sub(b"DATA", vec![0; 24])]),
        record(b"REFR", TRUNK, &[sub(b"EDID", z("TrunkRef")), sub(b"NAME", TRUNK_BASE.to_le_bytes().to_vec()), sub(b"DATA", vec![0; 24])]),
    ]
    .concat();
    let cell = |id: u32, refs: &[u8]| [record(b"CELL", id, &[sub(b"DATA", vec![1])]), group(id.to_le_bytes(), 6, &group(id.to_le_bytes(), 8, refs))].concat();
    let cells = [cell(SHOP, &refs), cell(ELSEWHERE, &[])].concat();
    [
        record(b"TES4", 0, &[sub(b"HEDR", [1.34f32.to_le_bytes(), 0i32.to_le_bytes(), 0x800u32.to_le_bytes()].concat())]),
        top(b"GLOB", &globs),
        top(b"NPC_", &[record(b"NPC_", FormId::PLAYER_BASE.0, &[]), vendor].concat()),
        top(b"ARMO", &[armor(ARMOR, "TestPowerArmor"), armor(VEST, "TestVest")].concat()),
        top(b"WEAP", &rifle),
        top(b"CONT", &trunk),
        top(b"CELL", &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &cells))),
    ]
    .concat()
}

/// `f` on the game with the world in it.
fn with_game<R>(app: &mut App, f: impl FnOnce(&mut fnv_game::Game<'static>) -> R) -> R {
    app.world_mut().resource_scope(|world, mut script: Mut<crate::script::ScriptState>| {
        let mut sim = world.resource_mut::<SimState>();
        crate::script::with_world(script.rt.as_mut().unwrap(), &mut sim, |rt| f(&mut rt.game))
    })
}

fn source(app: &mut App, text: &str) {
    with_game(app, |g| g.run_query(&format!("Begin Function {{}}\n{text}\nEnd\n"), Default::default()).unwrap());
}

/// Open barter with the vendor: its rows as item, count and condition.
fn offered(app: &mut App) -> Vec<(u32, i32, Option<f32>)> {
    app.world_mut().resource_mut::<ActiveMenu>().0 = None;
    source(app, "VendorRef.ShowBarterMenu 0");
    app.update();
    let menu = app.world().resource::<ActiveMenu>().0.as_ref().expect("the request opens barter");
    let trade = menu.trade.as_ref().unwrap();
    assert_eq!(trade.stock, FormId(TRUNK));
    assert!(trade.withheld.is_empty(), "{:?}", trade.withheld);
    let mut rows: Vec<_> = menu.list(Side::Container).rows.iter().map(|r| (r.item.0, r.count, r.condition)).collect();
    rows.sort_by_key(|r| r.0);
    rows
}

#[test]
fn barter_lists_script_added_stock_after_a_load_and_a_cell_reset() {
    let bytes = plugin();
    let plugins = [Plugin::parse(&bytes, "VendorAddedStock.esm".into()).unwrap()];
    let mut script = crate::script::ScriptState::over_plugins(&plugins);
    let rt = script.rt.as_mut().unwrap();
    let (forms, refs) = (rt.game.world.forms, rt.game.world.placed);
    let sim = SimState { forms, refs, world: std::mem::replace(&mut rt.game.world, fnv_sim::World::new(forms, refs, Default::default())) };
    let mut app = App::new();
    app.insert_resource(script).insert_resource(sim)
        .insert_resource(State::new(PlayState::Playing)).init_resource::<NextState<PlayState>>()
        .init_resource::<ActiveMenu>().init_resource::<FreshMenu>()
        .add_message::<OpenContainer>().add_message::<crate::pickpocket::OpenPickpocket>()
        .add_message::<OpenInventory>().add_message::<OpenBarter>()
        .add_systems(Update, (scripts_open_barter, open_menus).chain());
    with_game(&mut app, |g| {
        g.player_entered(Some(FormId(SHOP)));
    });
    assert_eq!(offered(&mut app), vec![(VEST, 1, Some(1.0))], "the base's own stock");

    source(&mut app, "TrunkRef.AddItemHealthPercent TestPowerArmor 1 0.75\nTrunkRef.AddItemHealthPercent TestRifle 2 1.0");
    let all = vec![(ARMOR, 1, Some(0.75)), (RIFLE, 2, Some(1.0)), (VEST, 1, Some(1.0))];
    assert_eq!(offered(&mut app), all);

    with_game(&mut app, |g| {
        let text = serde_json::to_string(&g.checked_snapshot().unwrap()).unwrap();
        let snapshot: fnv_game::game::GameSnapshot = serde_json::from_str(&text).unwrap();
        let world = fnv_sim::World::restore(forms, refs, &snapshot.sim).unwrap();
        *g = fnv_extender::restore(g.data, world, g.cfg, &snapshot).unwrap();
    });
    assert_eq!(offered(&mut app), all, "after a save and load");

    with_game(&mut app, |g| {
        g.player_entered(Some(FormId(ELSEWHERE)));
        g.world.advance_hours(776.3).unwrap();
        g.player_entered(Some(FormId(SHOP)));
        assert_eq!(g.take_cell_resets().len(), 1, "the cell was reset");
    });
    assert_eq!(offered(&mut app), all, "after more than iHoursToRespawnCell away");
}
