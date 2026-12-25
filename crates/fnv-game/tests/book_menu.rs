//! Integration tests for `ShowBookMenu` and standalone `BookMenu` (`menus::BOOK`, 1026).

use crate::common::{record, sub, tes4, top, z};
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::{
    game::{menus, Game, GameConfig, RunCtx},
    GameData,
};
use fnv_script::{vm::XVal, FunctionTable};
use fnv_sim::{FormId, FormStore, RefTable, World};

const LORE_BOOK: FormId = FormId(0x800);
const SKILL_BOOK: FormId = FormId(0x801);
const LOCKED_BOOK: FormId = FormId(0x802);
const MISC_ITEM: FormId = FormId(0x803);

const LORE_REF: FormId = FormId(0xFF00_0201);
const SKILL_REF: FormId = FormId(0xFF00_0202);
const LOCKED_REF: FormId = FormId(0xFF00_0203);
const MISC_REF: FormId = FormId(0xFF00_0204);

fn book_data(flags: u8, skill: i8, value: i32, weight: f32) -> Vec<u8> {
    let mut b = Vec::with_capacity(10);
    b.push(flags);
    b.push(skill as u8);
    b.extend_from_slice(&value.to_le_bytes());
    b.extend_from_slice(&weight.to_le_bytes());
    b
}

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

impl Fixture {
    fn new() -> Self {
        let bytes = [
            tes4(),
            top(b"NPC_", &record(b"NPC_", 0, 7, &[sub(b"EDID", z("Player"))])),
            top(
                b"BOOK",
                &[
                    record(
                        b"BOOK",
                        0,
                        LORE_BOOK.0,
                        &[
                            sub(b"EDID", z("TestLoreBook")),
                            sub(b"FULL", z("Field Chronicle")),
                            sub(
                                b"DESC",
                                z("<font face=\"1\"><p>Chapter One</p><br>Long story text.</font>"),
                            ),
                            sub(b"DATA", book_data(0, -1, 10, 1.0)),
                        ],
                    ),
                    record(
                        b"BOOK",
                        0,
                        SKILL_BOOK.0,
                        &[
                            sub(b"EDID", z("TestSkillGuns")),
                            sub(b"FULL", z("Marksmanship Manual")),
                            sub(b"DESC", z("Marksmanship Manual")),
                            sub(b"DATA", book_data(0, 9, 50, 2.0)),
                        ],
                    ),
                    record(
                        b"BOOK",
                        0,
                        LOCKED_BOOK.0,
                        &[
                            sub(b"EDID", z("TestLockedBook")),
                            sub(b"FULL", z("Display Scroll")),
                            sub(b"DESC", z("Look, don't touch.")),
                            // bit 0 = Scroll, bit 1 = Can't be Taken
                            sub(b"DATA", book_data(0b11, -1, 0, 0.5)),
                        ],
                    ),
                ]
                .concat(),
            ),
            top(
                b"MISC",
                &record(
                    b"MISC",
                    0,
                    MISC_ITEM.0,
                    &[sub(b"EDID", z("TestTrinket")), sub(b"FULL", z("Test Trinket"))],
                ),
            ),
        ]
        .concat();
        let plugins = [Plugin::parse(&bytes, "BookMenuTest.esm".into()).unwrap()];
        let load = LoadOrder::new(&plugins).unwrap();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
        let schema = Schema::load_dir(root.join("fnv")).unwrap();
        let path = root.join("script/functions.json");
        let catalogue = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let forms = FormStore::build(&load, &schema);
        let refs = RefTable::build(&load, &schema);
        let data = GameData::build(
            &load,
            &schema,
            FunctionTable::load(&path).unwrap(),
            &catalogue,
            &refs,
        );
        Self { data, forms, refs }
    }

    fn game(&self) -> Game<'_> {
        let mut g = fnv_extender::new_game(
            &self.data,
            World::new(&self.forms, &self.refs, Default::default()),
            GameConfig {
                strict: true,
                ..Default::default()
            },
        );
        for (r, base) in [
            (LORE_REF, LORE_BOOK),
            (SKILL_REF, SKILL_BOOK),
            (LOCKED_REF, LOCKED_BOOK),
            (MISC_REF, MISC_ITEM),
        ] {
            g.world.place_as(r, base, None, [0.0; 3], [0.0; 3]).unwrap();
        }
        g
    }
}

fn query(game: &mut Game<'_>, receiver: Option<FormId>, body: &str) -> XVal {
    game.run_query(
        &format!("Begin Function {{}}\n{body}\nEnd"),
        RunCtx {
            self_ref: receiver,
            ..Default::default()
        },
    )
    .unwrap_or_else(|e| panic!("{e}: {body}"))
}

#[test]
fn show_book_menu_opens_menu_1026_with_show_take_0_and_1() {
    let f = Fixture::new();
    let mut g = f.game();

    // showTake = 0: opens BookMenu (1026), hides Take button.
    let res = query(&mut g, Some(LORE_REF), "SetFunctionValue (ShowBookMenu 0)");
    assert_eq!(res, XVal::Num(1.0));
    assert_eq!(g.menu, Some(menus::BOOK));
    assert_eq!(query(&mut g, None, "SetFunctionValue (MenuMode 1026)"), XVal::Num(1.0));
    let open = g.open_book.as_ref().expect("open_book should be populated");
    assert_eq!(open.book, LORE_BOOK);
    assert_eq!(open.reference, Some(LORE_REF));
    assert!(!open.can_take);
    assert!(!open.is_scroll);
    assert_eq!(open.title, "Field Chronicle");
    assert!(open.text.contains("Chapter One"));
    assert!(!g.take_open_book().unwrap(), "take refused when showTake=0");
    assert_eq!(g.world.item_count(FormId::PLAYER_REF, LORE_BOOK).unwrap(), 0);

    // Close cleanly without taking.
    assert_eq!(g.close_menu(), Some(menus::BOOK));
    assert_eq!(g.menu, None);
    assert!(g.open_book.is_none());
    assert_eq!(query(&mut g, None, "SetFunctionValue (MenuMode 1026)"), XVal::Num(0.0));
    assert!(g.world.is_enabled(LORE_REF).unwrap());

    // showTake = 1: opens BookMenu (1026), enables Take, transfers book & disables world ref.
    let res = query(&mut g, Some(LORE_REF), "SetFunctionValue (ShowBookMenu 1)");
    assert_eq!(res, XVal::Num(1.0));
    assert!(g.open_book.as_ref().unwrap().can_take);
    assert!(g.take_open_book().unwrap());
    assert_eq!(g.menu, None);
    assert!(g.open_book.is_none());
    assert_eq!(g.world.item_count(FormId::PLAYER_REF, LORE_BOOK).unwrap(), 1);
    assert!(g.world.get(LORE_REF).unwrap().deleted());

    // Reopening the already-taken reference refuses a duplicate take.
    let res = query(&mut g, Some(LORE_REF), "SetFunctionValue (ShowBookMenu 1)");
    assert_eq!(res, XVal::Num(1.0));
    assert!(!g.open_book.as_ref().unwrap().can_take);
    assert_eq!(g.close_menu(), Some(menus::BOOK));
}

#[test]
fn take_open_book_keeps_menu_and_item_on_pre_pickup_veto() {
    let f = Fixture::new();
    let mut g = f.game();
    assert_eq!(query(&mut g, Some(LORE_REF), "SetFunctionValue (ShowBookMenu 1)"), XVal::Num(1.0));
    g.run_source(r#"SetEventHandler "ITR:OnPrePickUp" (Begin Function {}
SetFunctionValue 0
End)"#, Default::default()).unwrap();

    assert!(!g.take_open_book().unwrap());
    assert_eq!(g.menu, Some(menus::BOOK));
    assert_eq!(g.open_book.as_ref().unwrap().reference, Some(LORE_REF));
    assert_eq!(g.world.item_count(FormId::PLAYER_REF, LORE_BOOK).unwrap(), 0);
    assert!(!g.world.get(LORE_REF).unwrap().deleted());
}

#[test]
fn show_book_menu_supports_explicit_base_form_cant_be_taken_and_rejects_non_books() {
    let f = Fixture::new();
    let mut g = f.game();

    // Explicit base form argument (no world ref) -> opens BookMenu, can_take = false.
    let res = query(&mut g, None, "SetFunctionValue (ShowBookMenu 1 TestLoreBook)");
    assert_eq!(res, XVal::Num(1.0));
    assert_eq!(g.menu, Some(menus::BOOK));
    let open = g.open_book.as_ref().unwrap();
    assert_eq!(open.book, LORE_BOOK);
    assert_eq!(open.reference, None);
    assert!(!open.can_take);
    assert_eq!(g.close_menu(), Some(menus::BOOK));

    // Book with Scroll + Can't be Taken flags -> can_take forced false even with showTake=1.
    let res = query(&mut g, Some(LOCKED_REF), "SetFunctionValue (ShowBookMenu 1)");
    assert_eq!(res, XVal::Num(1.0));
    let open = g.open_book.as_ref().unwrap();
    assert!(open.is_scroll);
    assert!(!open.can_take);
    assert_eq!(g.close_menu(), Some(menus::BOOK));

    // Non-BOOK reference -> returns 0 and does not open BookMenu.
    let res = query(&mut g, Some(MISC_REF), "SetFunctionValue (ShowBookMenu 1)");
    assert_eq!(res, XVal::Num(0.0));
    assert_eq!(g.menu, None);
    assert!(g.open_book.is_none());
}

#[test]
fn show_book_menu_on_skill_book_does_not_double_grant_skill_points() {
    let f = Fixture::new();
    let mut g = f.game();

    // Open and close skill book without taking: zero skill increase, zero books read.
    let before = query(&mut g, Some(FormId::PLAYER_REF), "SetFunctionValue (GetActorValue Guns)");
    assert_eq!(query(&mut g, Some(SKILL_REF), "SetFunctionValue (ShowBookMenu 1)"), XVal::Num(1.0));
    assert_eq!(g.menu, Some(menus::BOOK));
    assert_eq!(g.close_menu(), Some(menus::BOOK));
    assert_eq!(query(&mut g, Some(FormId::PLAYER_REF), "SetFunctionValue (GetActorValue Guns)"), before);
    assert_eq!(g.world.item_count(FormId::PLAYER_REF, SKILL_BOOK).unwrap(), 0);

    // Open and take skill book: added to inventory, still no premature skill grant.
    assert_eq!(query(&mut g, Some(SKILL_REF), "SetFunctionValue (ShowBookMenu 1)"), XVal::Num(1.0));
    assert!(g.take_open_book().unwrap());
    assert_eq!(g.world.item_count(FormId::PLAYER_REF, SKILL_BOOK).unwrap(), 1);
    assert_eq!(query(&mut g, Some(FormId::PLAYER_REF), "SetFunctionValue (GetActorValue Guns)"), before);

    // Reading the skill book from inventory grants skill points once cleanly.
    let read = g.read_book(FormId::PLAYER_REF, SKILL_BOOK).expect("skill book teaches Guns");
    assert_eq!(read.points, 3.0);
}

#[test]
fn show_book_menu_occluded_by_message_box_over_pipboy_does_not_leave_stale_open_book() {
    let f = Fixture::new();
    let mut g = f.game();
    // Simulate a modal message box sitting over the Pip-Boy.
    g.menu = Some(menus::MESSAGE);
    g.menu_under = Some(menus::INVENTORY);
    g.boxes.push(FormId(0x999));

    let res = query(&mut g, Some(LORE_REF), "SetFunctionValue (ShowBookMenu 1)");
    assert_eq!(res, XVal::Num(0.0));
    assert_eq!(g.menu, Some(menus::MESSAGE));
    assert!(g.open_book.is_none());
    assert!(!g.take_open_book().unwrap());
    assert_eq!(g.world.item_count(FormId::PLAYER_REF, LORE_BOOK).unwrap(), 0);
}

#[test]
fn take_open_book_requires_book_menu_to_be_active() {
    let f = Fixture::new();
    let mut g = f.game();

    assert_eq!(query(&mut g, Some(LORE_REF), "SetFunctionValue (ShowBookMenu 1)"), XVal::Num(1.0));
    assert_eq!(g.menu, Some(menus::BOOK));
    assert!(g.open_book.is_some());

    // Another menu taking over (without closing BookMenu through close_menu) must prevent take_open_book.
    g.menu = Some(menus::MESSAGE);
    assert!(!g.take_open_book().unwrap());
    assert_eq!(g.world.item_count(FormId::PLAYER_REF, LORE_BOOK).unwrap(), 0);

    // Restoring BookMenu allows Take to succeed cleanly.
    g.menu = Some(menus::BOOK);
    assert!(g.take_open_book().unwrap());
    assert_eq!(g.menu, None);
    assert!(g.open_book.is_none());
    assert_eq!(g.world.item_count(FormId::PLAYER_REF, LORE_BOOK).unwrap(), 1);
}

#[test]
fn snapshot_and_restore_never_strand_book_menu_without_open_book() {
    let f = Fixture::new();
    let mut g = f.game();
    // Open BookMenu over Pip-Boy Inventory so menu_under is populated.
    g.menu = Some(menus::INVENTORY);
    assert_eq!(query(&mut g, Some(LORE_REF), "SetFunctionValue (ShowBookMenu 1)"), XVal::Num(1.0));
    assert_eq!(g.menu, Some(menus::BOOK));
    assert_eq!(g.menu_under, Some(menus::INVENTORY));
    assert!(g.open_book.is_some());

    let snap = g.snapshot();
    assert_eq!(snap.menu, Some(menus::INVENTORY));
    assert_eq!(snap.menu_under, None);

    let mut restored = fnv_extender::restore(
        &f.data,
        World::new(&f.forms, &f.refs, Default::default()),
        GameConfig { strict: true, ..Default::default() },
        &snap,
    )
    .unwrap();
    assert_eq!(restored.menu, Some(menus::INVENTORY));
    assert_eq!(restored.menu_under, None);
    assert!(restored.open_book.is_none());
    assert_eq!(query(&mut restored, None, "SetFunctionValue (MenuMode 1026)"), XVal::Num(0.0));
}
