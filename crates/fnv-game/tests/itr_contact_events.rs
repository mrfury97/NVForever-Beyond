use std::collections::BTreeSet;

use fnv_game::{itr_contacts::{Channel, Contact, Counterpart}, GameData};
use fnv_sim::{FormId, FormStore, RefTable, World};

#[test]
fn itr_contact_events_track_filtered_edges_and_clear_watches_on_load() {
    let plugins = [fnv_esm::Plugin::parse(&crate::common::tes4(), "Contacts.esm".into()).unwrap()];
    let load = fnv_esm::LoadOrder::new(&plugins).unwrap();
    let schemas = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let schema = fnv_esm::Schema::load_dir(schemas.join("fnv")).unwrap();
    let functions = schemas.join("script/functions.json");
    let table = fnv_script::FunctionTable::load(&functions).unwrap();
    let json = serde_json::from_slice(&std::fs::read(&functions).unwrap()).unwrap();
    let mut forms = FormStore::build(&load, &schema);
    let player_base = FormId::PLAYER_BASE;
    forms.bases.insert(player_base, fnv_sim::forms::BaseForm {
        id: player_base, sig: *b"NPC_", edid: Some("Player".into()), name: None,
        script: None, prompt: None, voice_filter: false,
        data: fnv_sim::forms::BaseData::Actor(fnv_sim::forms::ActorBase { entries: Vec::new(), attributes: None }),
    });
    let refs = RefTable::build(&load, &schema);
    let data = GameData::build(&load, &schema, table, &json, &refs);
    let mut game = fnv_extender::new_game(&data, World::new(&forms, &refs, Default::default()), Default::default());
    let player = FormId::PLAYER_REF;
    game.world.get(player).unwrap();
    assert!(game.itr_contact_watches().is_none());
    game.run_source("Player.SetOnContactWatch 1", Default::default()).unwrap();
    assert!(game.itr_contact_watches().is_none());
    game.run_source(r#"SetEventHandlerAlt "ITR:OnContactBegin" (begin function {ref rOther, int iChannel}
ref rWatched
let rWatched := GetSelfAlt
PrintC "begin %i %i %g" rWatched rOther iChannel
end) 0::Player 2::1
SetEventHandler "ITR:OnContactEnd" (begin function {ref rOther, int iChannel}
PrintC "end %i %g" rOther iChannel
end)"#, Default::default()).unwrap();
    let touching = BTreeSet::from([Contact { watched: player, other: Counterpart::Static { collider: (0, 0), reference: None }, channel: Channel::CharacterProxy }]);
    assert_eq!(game.itr_contact_watches(), Some(&BTreeSet::from([player])));
    game.update_itr_contacts(touching.clone());
    game.update_itr_contacts(touching.clone());
    assert_eq!(game.console_out, ["begin 00000014 00000000 1"]);
    game.update_itr_contacts(BTreeSet::new());
    game.update_itr_contacts(BTreeSet::new());
    assert_eq!(game.console_out, ["begin 00000014 00000000 1", "end 00000000 1"]);
    game.update_itr_contacts(touching.clone());
    game.run_source("Player.SetOnContactWatch 0
Player.SetOnContactWatch 1", Default::default()).unwrap();
    game.update_itr_contacts(touching);
    assert_eq!(&game.console_out[2..], ["begin 00000014 00000000 1", "begin 00000014 00000000 1"]);

    let snapshot = game.snapshot();
    let mut loaded = fnv_extender::restore(&data, World::restore(&forms, &refs, &snapshot.sim).unwrap(), Default::default(), &snapshot).unwrap();
    loaded.put_session(game.take_session());
    assert!(loaded.other.itr.contact_watch.is_empty());
    assert!(loaded.itr_contact_watches().is_none());
}
