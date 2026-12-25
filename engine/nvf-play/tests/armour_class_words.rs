//! #3399 (player report R-ARRJ3U7E): an armour's class on the item card in the chosen
//! language, on the hand-built card and on the menu file's. Every menu that shows the card
//! (the Pip-Boy, containers, barter) reads the one `info_of`. The chosen language and the
//! load order's settings are the process's, so this is a test program of its own with one
//! test. No game data: made-up armour.

use fnv_sim::forms::{ArmorClass, BaseData, BaseForm, FormStore, Item, ItemKind};
use fnv_sim::refs::RefTable;
use fnv_sim::settings::Setting;
use fnv_sim::world::{SimConfig, World};
use fnv_sim::FormId;
use fnv_ui::{MemSource, Ui};
use fnv_util::words;
use nvf_play::menu::model::Row;
use nvf_play::pipboy::items::{info_of, info_tiles};
use nvf_play::pipboy::labels;
use nvf_play::sim::SimState;
use nvf_play::tiles::item_card;
use std::path::Path;

const CLASSES: [(u32, ArmorClass); 3] = [(0xA01, ArmorClass::Light), (0xA02, ArmorClass::Medium), (0xA03, ArmorClass::Heavy)];

fn armour(id: u32, armor_class: ArmorClass) -> BaseForm {
    let item = Item {
        kind: ItemKind::Armor,
        value: Some(1),
        money: None,
        auto_worth: None,
        weight: Some(1.0),
        slots: None,
        projectile: None,
        health: Some(100),
        non_playable: false,
        cant_drop: false,
        armor_class,
        power_armor: false,
        armor_dr: None,
        armor_dt: None,
        weapon_damage: None,
        weight_mods: [0.0; 3],
        drawable: true,
        not_for_npcs: false,
        thrown: false,
        quest_item: false,
        icon: None,
        placed_count: None,
        teaches: None,
        cant_be_taken: false,
        modulates_voice: false,
        weapon_traits: None,
    };
    BaseForm { id: FormId(id), sig: *b"ARMO", edid: None, name: None, script: None, prompt: None, voice_filter: false, data: BaseData::Item(item) }
}

fn row(id: u32) -> Row {
    Row { item: FormId(id), at: None, name: "Thing".into(), count: 1, weight: None, value: None, kind: Some(ItemKind::Armor), equipped: false, quest: false, condition: Some(1.0), icon: None, price: None, bartered: false, loaded: false, dim: false, mods: 0, mods_value: 0, folder: None, reference: None, live: false, source: None, ysi: None }
}

/// The word of each class on the hand-built card and on the menu file's, checked to agree.
fn shown(sim: &mut SimState) -> [String; 3] {
    CLASSES.map(|(id, _)| {
        let info = info_of(&row(id), None, sim, None, None);
        let xml = r#"<menu name="M"><rect name="D"><user1>40</user1><rect name="AmmoInfo"><_Title></_Title><_Value></_Value><visible>0</visible></rect></rect></menu>"#;
        let mut ui = Ui::new();
        ui.load_menu(&MemSource::default().with("m.xml", xml), "m.xml").unwrap();
        ui.update();
        item_card::write(&mut ui, "M/D", Some(&info));
        ui.update();
        let tile = item_card::describe(&ui, "M/D");
        let native: Vec<String> = info_tiles(&info).into_iter().map(|t| t.title).collect();
        assert!(native.contains(&tile), "{}: {tile:?} on the file's card, {native:?} on the hand-built one", words::language());
        tile
    })
}

#[test]
fn the_armour_class_shows_in_the_chosen_language_on_both_cards() {
    let mut forms = FormStore::default();
    for (id, class) in CLASSES {
        forms.bases.insert(FormId(id), armour(id, class));
        forms.sigs.insert(FormId(id), *b"ARMO");
    }
    let forms: &'static FormStore = Box::leak(Box::new(forms));
    let refs: &'static RefTable = Box::leak(Box::default());
    let mut sim = SimState { forms, refs, world: World::new(forms, refs, SimConfig::default()) };

    let problems = words::load(&[Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lang")]);
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(shown(&mut sim), ["Light", "Medium", "Heavy"]);

    let want = [
        ("de", ["Leicht", "Mittel", "Schwer"]),
        ("es", ["Ligera", "Media", "Pesada"]),
        ("fr", ["Légère", "Moyenne", "Lourde"]),
        ("it", ["Leggera", "Media", "Pesante"]),
        ("ko", ["경장갑", "중형 장갑", "중장갑"]),
        ("pt-br", ["Leve", "Média", "Pesada"]),
        ("ru", ["Лёгкая", "Средняя", "Тяжёлая"]),
        ("zh", ["轻型", "中型", "重型"]),
    ];
    let mut ids: Vec<&str> = words::languages().into_iter().map(|(id, _)| id).filter(|id| *id != words::ENGLISH).collect();
    ids.sort_unstable();
    assert_eq!(ids, want.map(|(id, _)| id), "every shipped language is checked");
    for (id, classes) in want {
        assert!(words::set_language(id));
        assert_eq!(shown(&mut sim), classes, "{id}");
        assert_ne!(classes[0], words::tr("Light"), "{id}: a lamp's light");
    }

    // The load order's own word wins, and only where it has one.
    assert!(words::set_language("ru"));
    labels::set(&[("sarmorweightlight".to_string(), Setting::Str("Xyzzy".into()))].into());
    assert_eq!(shown(&mut sim), ["Xyzzy", "Средняя", "Тяжёлая"]);
    assert!(words::set_language(words::ENGLISH));
    assert_eq!(shown(&mut sim), ["Xyzzy", "Medium", "Heavy"]);
}
