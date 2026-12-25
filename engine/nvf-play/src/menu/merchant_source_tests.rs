//! Source calls through the real barter request/open systems, with authored data.
use super::*;
use fnv_esm::{raw::{write_subrecords, Subrecord}, Plugin};

fn sub(sig: &[u8; 4], data: Vec<u8>) -> Subrecord { Subrecord { sig: *sig, data, extended: false } }
fn z(text: &str) -> Vec<u8> { [text.as_bytes(), &[0]].concat() }
fn record(sig: &[u8; 4], id: u32, subs: &[Subrecord]) -> Vec<u8> {
    let body = write_subrecords(subs);
    [&sig[..], &(body.len() as u32).to_le_bytes(), &[0; 4], &id.to_le_bytes(), &[0; 4], &15u16.to_le_bytes(), &[0; 2], &body].concat()
}
fn group(label: [u8; 4], kind: i32, body: &[u8]) -> Vec<u8> {
    [&b"GRUP"[..], &((24 + body.len()) as u32).to_le_bytes(), &label, &kind.to_le_bytes(), &[0; 8], body].concat()
}
fn top(sig: &[u8; 4], body: &[u8]) -> Vec<u8> { group(*sig, 0, body) }

fn fixture() -> Vec<u8> {
    let inventory = |item: u32| sub(b"CNTO", [item.to_le_bytes(), 1i32.to_le_bytes()].concat());
    let actor = |sig, id| record(sig, id, &[inventory(0x901)]);
    let list = |sig, id, actor: u32| record(sig, id, &[
        sub(b"LVLD", vec![0]), sub(b"LVLF", vec![0]),
        sub(b"LVLO", [1u16.to_le_bytes().to_vec(), vec![0; 2], actor.to_le_bytes().to_vec(), 1u16.to_le_bytes().to_vec(), vec![0; 2]].concat()),
    ]);
    let placed = |sig, id: u32, base: u32| record(sig, id, &[
        sub(b"EDID", z(&format!("Ref{id:X}"))), sub(b"NAME", base.to_le_bytes().to_vec()),
        sub(b"DATA", vec![0; 24]), sub(b"XMRC", 0x310u32.to_le_bytes().to_vec()),
    ]);
    let refs = [placed(b"ACHR", 0x301, 0x801), placed(b"ACHR", 0x302, 0x811),
        placed(b"ACRE", 0x303, 0x802), placed(b"ACRE", 0x304, 0x812),
        placed(b"REFR", 0x310, 0x820), placed(b"REFR", 0x311, 0x821)].concat();
    let cell = [record(b"CELL", 0x200, &[sub(b"DATA", vec![1])]), group(0x200u32.to_le_bytes(), 6, &group(0x200u32.to_le_bytes(), 8, &refs))].concat();
    let item = |id: u32| record(b"MISC", id, &[sub(b"EDID", z(&format!("Item{id:X}"))), sub(b"FULL", z(&format!("Item {id:X}"))), sub(b"DATA", [5i32.to_le_bytes(), 1f32.to_le_bytes()].concat())]);
    [record(b"TES4", 0, &[sub(b"HEDR", [1.34f32.to_le_bytes(), 0i32.to_le_bytes(), 0x800u32.to_le_bytes()].concat())]),
        top(b"NPC_", &[actor(b"NPC_", FormId::PLAYER_BASE.0), actor(b"NPC_", 0x801)].concat()),
        top(b"CREA", &actor(b"CREA", 0x802)), top(b"LVLN", &list(b"LVLN", 0x811, 0x801)), top(b"LVLC", &list(b"LVLC", 0x812, 0x802)),
        top(b"CONT", &[record(b"CONT", 0x820, &[inventory(0x902)]), record(b"CONT", 0x821, &[inventory(0x903)])].concat()),
        top(b"MISC", &[item(0x901), item(0x902), item(0x903)].concat()),
        top(b"CELL", &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &cell))),
    ].concat()
}

fn source(app: &mut App, text: &str) {
    app.world_mut().resource_scope(|world, mut script: Mut<crate::script::ScriptState>| {
        let mut sim = world.resource_mut::<SimState>();
        crate::script::with_world(script.rt.as_mut().unwrap(), &mut sim, |rt| {
            rt.game.run_query(&format!("Begin Function {{}}\n{text}\nEnd\n"), Default::default()).unwrap();
        });
    });
}

fn open_and_assert(app: &mut App, merchant: u32, stock: u32, item: u32) {
    app.world_mut().resource_mut::<ActiveMenu>().0 = None;
    source(app, &format!("Ref{merchant:X}.ShowBarterMenu 0\n"));
    app.update();
    let active = app.world().resource::<ActiveMenu>();
    let menu = active.0.as_ref().expect("the production request opens barter");
    assert_eq!(menu.mode, Mode::Barter(FormId(merchant)));
    let trade = menu.trade.as_ref().unwrap();
    assert_eq!(trade.stock, FormId(stock));
    // These merchants have no services: the actual stock still reaches the model,
    // whose existing service filter withholds its item rather than offering it.
    assert_eq!(trade.withheld.iter().map(|(id, _)| id.0).collect::<Vec<_>>(), vec![item]);
}

/// #7737: a terminal item's result script calls ShowBarterMenu (the Lucky 38 suite's
/// "Upgrade Suite?"). The request waits while the terminal is up, the terminal closes for
/// it, and the barter menu opens over the world instead of being dropped as "a menu is
/// already open".
#[test]
fn show_barter_menu_from_a_terminal_closes_it_and_opens_barter() {
    use crate::terminal::{Page, Session, TerminalScreen};
    let bytes = fixture();
    let plugins = [Plugin::parse(&bytes, "MerchantSource.esm".into()).unwrap()];
    let mut script = crate::script::ScriptState::over_plugins(&plugins);
    let rt = script.rt.as_mut().unwrap();
    let (forms, refs) = (rt.game.world.forms, rt.game.world.placed);
    let sim = SimState { forms, refs, world: std::mem::replace(&mut rt.game.world, fnv_sim::World::new(forms, refs, Default::default())) };
    let mut app = App::new();
    app.add_plugins(bevy::state::app::StatesPlugin)
        .insert_state(PlayState::Menu)
        .insert_resource(script).insert_resource(sim)
        .insert_resource(TerminalScreen(Some(Session { reference: FormId(0x311), base: FormId(0x821), page: Page::LockedOut([String::new(), String::new()]) })))
        .init_resource::<ActiveMenu>().init_resource::<FreshMenu>()
        .add_message::<OpenContainer>().add_message::<crate::pickpocket::OpenPickpocket>()
        .add_message::<OpenInventory>().add_message::<OpenBarter>()
        .add_systems(Update, (scripts_open_barter, open_menus, crate::terminal::leave_for_barter.run_if(in_state(PlayState::Menu))).chain())
        .add_systems(OnExit(PlayState::Menu), crate::terminal::close);
    app.update();
    assert!(app.world().resource::<TerminalScreen>().0.is_some(), "nothing asked: the terminal stays");

    // The item's result script.
    source(&mut app, "Ref301.ShowBarterMenu 0\n");
    app.update();
    assert!(app.world().resource::<ActiveMenu>().0.is_none(), "not over the terminal");
    assert_eq!(app.world().resource::<crate::script::ScriptState>().rt.as_ref().unwrap().game.barter_requests.len(), 1, "the request waits, not dropped");
    app.update();
    assert!(app.world().resource::<TerminalScreen>().0.is_none(), "the terminal closed");
    let menu = app.world().resource::<ActiveMenu>().0.as_ref().expect("the barter menu opened");
    assert_eq!(menu.mode, Mode::Barter(FormId(0x301)));
}

#[test]
fn source_merchant_clear_and_setter_reach_actual_barter_stock_before_and_after_restore() {
    let bytes = fixture();
    let plugins = [Plugin::parse(&bytes, "MerchantSource.esm".into()).unwrap()];
    let mut script = crate::script::ScriptState::over_plugins(&plugins);
    let rt = script.rt.as_mut().unwrap();
    let forms = rt.game.world.forms;
    let refs = rt.game.world.placed;
    let sim = SimState { forms, refs, world: std::mem::replace(&mut rt.game.world, fnv_sim::World::new(forms, refs, Default::default())) };
    let mut app = App::new();
    app.insert_resource(script).insert_resource(sim)
        .insert_resource(State::new(PlayState::Playing)).init_resource::<NextState<PlayState>>()
        .init_resource::<ActiveMenu>().init_resource::<FreshMenu>()
        .add_message::<OpenContainer>().add_message::<crate::pickpocket::OpenPickpocket>()
        .add_message::<OpenInventory>().add_message::<OpenBarter>()
        .add_systems(Update, (scripts_open_barter, open_menus).chain());

    for merchant in [0x301, 0x302, 0x303, 0x304] {
        open_and_assert(&mut app, merchant, 0x310, 0x902);
        source(&mut app, &format!("RemoveMerchantContainer Ref{merchant:X}\n"));
        open_and_assert(&mut app, merchant, merchant, 0x901);
    }
    source(&mut app, "RemoveMerchantContainer 0\nRemoveMerchantContainer Ref310\n");
    open_and_assert(&mut app, 0x302, 0x302, 0x901);

    app.world_mut().resource_scope(|world, mut script: Mut<crate::script::ScriptState>| {
        let mut sim = world.resource_mut::<SimState>();
        crate::script::with_world(script.rt.as_mut().unwrap(), &mut sim, |rt| {
            let snapshot = rt.game.snapshot();
            let restored_world = fnv_sim::World::restore(forms, refs, &snapshot.sim).unwrap();
            rt.game = fnv_extender::restore(rt.game.data, restored_world, rt.game.cfg, &snapshot).unwrap();
        });
    });
    for merchant in [0x301, 0x302, 0x303, 0x304] {
        open_and_assert(&mut app, merchant, merchant, 0x901);
        source(&mut app, &format!("Ref{merchant:X}.SetMerchantContainer Ref311\n"));
        open_and_assert(&mut app, merchant, 0x311, 0x903);
    }
}

#[test]
fn show_barter_menu_hides_keys_for_misc_vendor_and_jip_item_list() {
    const VENDOR_BASE: u32 = 0x805;
    const VENDOR_REF: u32 = 0x305;
    const STOCK_BASE: u32 = 0x825;
    const STOCK_REF: u32 = 0x315;
    const PLAYER_MISC: u32 = 0x910;
    const VENDOR_MISC: u32 = 0x911;
    const SHOP_KEY: u32 = 0x912;

    let inventory = |item: u32| sub(b"CNTO", [item.to_le_bytes(), 1i32.to_le_bytes()].concat());
    let aidt_misc = sub(b"AIDT", [&[0u8; 8][..], &fnv_game::services::MISC.to_le_bytes(), &[0u8; 8]].concat());
    let misc_item = |id: u32, name: &str| {
        record(b"MISC", id, &[sub(b"EDID", z(name)), sub(b"FULL", z(name)), sub(b"DATA", [10i32.to_le_bytes(), 1f32.to_le_bytes()].concat())])
    };
    let key_item = record(
        b"KEYM",
        SHOP_KEY,
        &[sub(b"EDID", z("ShopKey")), sub(b"FULL", z("Shop Key")), sub(b"DATA", [25i32.to_le_bytes(), 0f32.to_le_bytes()].concat())],
    );
    let refs = [
        record(
            b"ACHR",
            VENDOR_REF,
            &[
                sub(b"EDID", z("MiscVendorRef")),
                sub(b"NAME", VENDOR_BASE.to_le_bytes().to_vec()),
                sub(b"DATA", vec![0; 24]),
                sub(b"XMRC", STOCK_REF.to_le_bytes().to_vec()),
            ],
        ),
        record(b"REFR", STOCK_REF, &[sub(b"EDID", z("MiscStockRef")), sub(b"NAME", STOCK_BASE.to_le_bytes().to_vec()), sub(b"DATA", vec![0; 24])]),
    ]
    .concat();
    let cell = [record(b"CELL", 0x200, &[sub(b"DATA", vec![1])]), group(0x200u32.to_le_bytes(), 6, &group(0x200u32.to_le_bytes(), 8, &refs))].concat();
    let bytes = [
        record(b"TES4", 0, &[sub(b"HEDR", [1.34f32.to_le_bytes(), 0i32.to_le_bytes(), 0x800u32.to_le_bytes()].concat())]),
        top(
            b"NPC_",
            &[
                record(b"NPC_", FormId::PLAYER_BASE.0, &[inventory(PLAYER_MISC), inventory(SHOP_KEY)]),
                record(b"NPC_", VENDOR_BASE, &[aidt_misc, inventory(SHOP_KEY)]),
            ]
            .concat(),
        ),
        top(b"CONT", &record(b"CONT", STOCK_BASE, &[inventory(VENDOR_MISC), inventory(SHOP_KEY)])),
        top(b"MISC", &[misc_item(PLAYER_MISC, "PlayerJunk"), misc_item(VENDOR_MISC, "VendorJunk")].concat()),
        top(b"KEYM", &key_item),
        top(b"CELL", &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &cell))),
    ]
    .concat();

    let plugins = [Plugin::parse(&bytes, "BarterKeys.esm".into()).unwrap()];
    let mut script = crate::script::ScriptState::over_plugins(&plugins);
    let rt = script.rt.as_mut().unwrap();
    let forms = rt.game.world.forms;
    let refs = rt.game.world.placed;
    let sim = SimState { forms, refs, world: std::mem::replace(&mut rt.game.world, fnv_sim::World::new(forms, refs, Default::default())) };
    let mut app = App::new();
    app.insert_resource(script)
        .insert_resource(sim)
        .insert_resource(State::new(PlayState::Playing))
        .init_resource::<NextState<PlayState>>()
        .init_resource::<ActiveMenu>()
        .init_resource::<FreshMenu>()
        .add_message::<OpenContainer>()
        .add_message::<crate::pickpocket::OpenPickpocket>()
        .add_message::<OpenInventory>()
        .add_message::<OpenBarter>()
        .add_systems(Update, (scripts_open_barter, open_menus, publish_jip_menus).chain());

    source(&mut app, "MiscVendorRef.ShowBarterMenu 0\n");
    app.update();

    {
        let active = app.world().resource::<ActiveMenu>();
        let m = active.0.as_ref().expect("barter menu opened");
        assert_eq!(m.list(Side::Player).rows.iter().map(|r| r.item.0).collect::<Vec<_>>(), vec![PLAYER_MISC]);
        assert_eq!(m.list(Side::Container).rows.iter().map(|r| r.item.0).collect::<Vec<_>>(), vec![VENDOR_MISC]);
        assert!(m.trade.as_ref().unwrap().withheld.is_empty(), "keys are excluded directly, not logged as withheld services");
    }

    // Switch both columns to Misc category and verify JIP's BarterMenu item lists also exclude the key.
    app.world_mut().resource_scope(|world, mut active: Mut<ActiveMenu>| {
        let mut sim = world.resource_mut::<SimState>();
        let m = active.0.as_mut().unwrap();
        m.apply(&mut sim.world, Command::SetCategory(Side::Player, model::Category::Misc));
        m.apply(&mut sim.world, Command::SetCategory(Side::Container, model::Category::Misc));
    });
    app.update();

    let active = app.world().resource::<ActiveMenu>();
    let m = active.0.as_ref().unwrap();
    assert_eq!(m.list(Side::Player).rows.iter().map(|r| r.item.0).collect::<Vec<_>>(), vec![PLAYER_MISC]);
    assert_eq!(m.list(Side::Container).rows.iter().map(|r| r.item.0).collect::<Vec<_>>(), vec![VENDOR_MISC]);
    let view = app.world().resource::<crate::script::ScriptState>().rt.as_ref().unwrap().game.other.jip12.item_menus.get(&crate::script::MENU_BARTER).expect("barter item menu view published");
    assert_eq!(view.lists[0].rows.iter().map(|(_, id, _)| id.0).collect::<Vec<_>>(), vec![PLAYER_MISC]);
    assert_eq!(view.lists[1].rows.iter().map(|(_, id, _)| id.0).collect::<Vec<_>>(), vec![VENDOR_MISC]);
}

/// The live Pip-Boy (the glance) is up: a container or a barter request puts it down and opens
/// instead of being ignored as "a menu is already open" (#5198).
#[test]
fn a_container_or_barter_request_puts_the_live_pipboy_down_and_opens() {
    let bytes = fixture();
    let plugins = [Plugin::parse(&bytes, "MerchantSource.esm".into()).unwrap()];
    let mut script = crate::script::ScriptState::over_plugins(&plugins);
    let rt = script.rt.as_mut().unwrap();
    let forms = rt.game.world.forms;
    let refs = rt.game.world.placed;
    let sim = SimState { forms, refs, world: std::mem::replace(&mut rt.game.world, fnv_sim::World::new(forms, refs, Default::default())) };
    let mut app = App::new();
    app.insert_resource(script).insert_resource(sim)
        .insert_resource(State::new(PlayState::Playing)).init_resource::<NextState<PlayState>>()
        .init_resource::<ActiveMenu>().init_resource::<FreshMenu>().init_resource::<LiveMenu>()
        .add_message::<OpenContainer>().add_message::<crate::pickpocket::OpenPickpocket>()
        .add_message::<OpenInventory>().add_message::<OpenBarter>()
        .add_systems(Update, (scripts_open_barter, open_menus).chain());
    let raise_glance = |app: &mut App| {
        let model = app.world_mut().resource_scope(|world, mut sim: Mut<SimState>| {
            let _ = world;
            MenuModel::open_inventory(&mut sim.world).unwrap()
        });
        app.world_mut().resource_mut::<ActiveMenu>().0 = Some(model);
        app.world_mut().resource_mut::<LiveMenu>().0 = true;
    };

    raise_glance(&mut app);
    app.world_mut().write_message(OpenContainer { container: 0x310 });
    app.update();
    let menu = app.world().resource::<ActiveMenu>().0.as_ref().expect("the container opens over the glance");
    assert_eq!(menu.mode, Mode::Container(FormId(0x310)));
    assert!(!app.world().resource::<LiveMenu>().0, "the container is not the live menu");

    app.world_mut().resource_mut::<ActiveMenu>().0 = None;
    raise_glance(&mut app);
    source(&mut app, "Ref301.ShowBarterMenu 0\n");
    app.update();
    let menu = app.world().resource::<ActiveMenu>().0.as_ref().expect("the barter opens over the glance");
    assert_eq!(menu.mode, Mode::Barter(FormId(0x301)));
    assert!(!app.world().resource::<LiveMenu>().0, "the barter is not the live menu");
}

/// A save an earlier build made after Ringo's gift carries Caravan cards as items. Its load
/// moves them into the player's cards (`fnv_game::save_repairs`), so the barter menu lists no
/// row for them, as in the original, where the card scripts take them away.
#[test]
fn caravan_cards_an_old_save_carries_are_no_barter_rows_after_the_load() {
    const VENDOR_BASE: u32 = 0x805;
    const VENDOR_REF: u32 = 0x305;
    const PLAYER_MISC: u32 = 0x910;
    const CARD: u32 = 0x913;

    let inventory = |item: u32, n: i32| sub(b"CNTO", [item.to_le_bytes(), n.to_le_bytes()].concat());
    let aidt_misc = sub(b"AIDT", [&[0u8; 8][..], &fnv_game::services::MISC.to_le_bytes(), &[0u8; 8]].concat());
    let junk = record(b"MISC", PLAYER_MISC, &[sub(b"EDID", z("PlayerJunk")), sub(b"FULL", z("PlayerJunk")), sub(b"DATA", [10i32.to_le_bytes(), 1f32.to_le_bytes()].concat())]);
    let card = record(b"CCRD", CARD, &[sub(b"EDID", z("TestCard")), sub(b"FULL", z("Test Card")), sub(b"INTV", 1u32.to_le_bytes().to_vec()), sub(b"INTV", 8u32.to_le_bytes().to_vec())]);
    let refs = record(b"ACHR", VENDOR_REF, &[sub(b"EDID", z("CardVendorRef")), sub(b"NAME", VENDOR_BASE.to_le_bytes().to_vec()), sub(b"DATA", vec![0; 24])]);
    let cell = [record(b"CELL", 0x200, &[sub(b"DATA", vec![1])]), group(0x200u32.to_le_bytes(), 6, &group(0x200u32.to_le_bytes(), 8, &refs))].concat();
    let bytes = [
        record(b"TES4", 0, &[sub(b"HEDR", [1.34f32.to_le_bytes(), 0i32.to_le_bytes(), 0x800u32.to_le_bytes()].concat())]),
        top(b"NPC_", &[record(b"NPC_", FormId::PLAYER_BASE.0, &[inventory(PLAYER_MISC, 1)]), record(b"NPC_", VENDOR_BASE, &[aidt_misc])].concat()),
        top(b"MISC", &junk),
        top(b"CCRD", &card),
        top(b"CELL", &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &cell))),
    ]
    .concat();

    let plugins = [Plugin::parse(&bytes, "CardsAsItems.esm".into()).unwrap()];
    let mut script = crate::script::ScriptState::over_plugins(&plugins);
    let rt = script.rt.as_mut().unwrap();
    let forms = rt.game.world.forms;
    let refs = rt.game.world.placed;
    let sim = SimState { forms, refs, world: std::mem::replace(&mut rt.game.world, fnv_sim::World::new(forms, refs, Default::default())) };
    let mut app = App::new();
    app.insert_resource(script)
        .insert_resource(sim)
        .insert_resource(State::new(PlayState::Playing))
        .init_resource::<NextState<PlayState>>()
        .init_resource::<ActiveMenu>()
        .init_resource::<FreshMenu>()
        .add_message::<OpenContainer>()
        .add_message::<crate::pickpocket::OpenPickpocket>()
        .add_message::<OpenInventory>()
        .add_message::<OpenBarter>()
        .add_systems(Update, (scripts_open_barter, open_menus).chain());

    // The load's repair, over the world the game plays in.
    app.world_mut().resource_scope(|world, mut script: Mut<crate::script::ScriptState>| {
        let mut sim = world.resource_mut::<SimState>();
        crate::script::with_world(script.rt.as_mut().unwrap(), &mut sim, |rt| {
            // Two of a card in the player's inventory, as a save an earlier build made holds it.
            rt.game.world.add_item(FormId::PLAYER_REF, FormId(CARD), 2).unwrap();
            fnv_game::save_repairs::after_restore(&mut rt.game);
        });
    });
    app.world_mut().resource_scope(|world, mut script: Mut<crate::script::ScriptState>| {
        let mut sim = world.resource_mut::<SimState>();
        crate::script::with_world(script.rt.as_mut().unwrap(), &mut sim, |rt| {
            assert_eq!(rt.game.player.caravan.cards, vec![FormId(CARD)], "the carried card is in the deck list");
            assert_eq!(rt.game.world.item_count(FormId::PLAYER_REF, FormId(CARD)).unwrap(), 0, "and no longer an item");
        });
    });

    source(&mut app, "CardVendorRef.ShowBarterMenu 0\n");
    app.update();
    let active = app.world().resource::<ActiveMenu>();
    let m = active.0.as_ref().expect("barter menu opened");
    assert_eq!(m.list(Side::Player).rows.iter().map(|r| r.item.0).collect::<Vec<_>>(), vec![PLAYER_MISC]);
}
