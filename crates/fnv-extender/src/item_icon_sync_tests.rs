//! The icons scripts set and the player's sex, copied to the world for the menus (#9643).
use super::*;
use fnv_game::data::GameData;
use fnv_game::game::{Game, GameConfig};
use fnv_esm::raw::{write_subrecords, Subrecord};
use fnv_esm::{LoadOrder, Schema};
use fnv_script::FunctionTable;
use fnv_sim::{FormStore, RefTable, SimConfig, World};

const HAT: FormId = FormId(0x900);

/// A game over one armour with both icons; `test` gets it with a way to make another.
fn with_game(test: impl FnOnce(&GameData, &FormStore, &RefTable)) {
    let record = |sig: &[u8; 4], id: u32, subs: &[(&[u8; 4], Vec<u8>)]| {
        let subs: Vec<Subrecord> = subs.iter().map(|(sig, data)| Subrecord { sig: **sig, data: data.clone(), extended: false }).collect();
        let body = write_subrecords(&subs);
        [&sig[..], &(body.len() as u32).to_le_bytes(), &[0; 4], &id.to_le_bytes(), &[0; 4], &15u16.to_le_bytes(), &[0; 2], &body].concat()
    };
    let bytes = [
        record(b"TES4", 0, &[(b"HEDR", vec![0; 12])]),
        record(b"ARMO", HAT.0, &[(b"EDID", b"Hat\0".to_vec()), (b"ICON", b"hat_m.dds\0".to_vec()), (b"ICO2", b" hat_f.dds\0".to_vec()), (b"BMDT", vec![0; 8]), (b"DATA", vec![0; 12])]),
    ]
    .concat();
    let plugins = [fnv_esm::Plugin::parse(&bytes, "Icons.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let schema = Schema::load_dir(root.join("fnv")).unwrap();
    let path = root.join("script/functions.json");
    let catalog: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, FunctionTable::load(&path).unwrap(), &catalog, &refs);
    test(&data, &forms, &refs);
}

fn set(g: &mut Game, name: &str, args: &[XVal]) -> XVal {
    call(g, &Default::default(), name, None, args).unwrap().unwrap()
}

fn text(s: &str) -> XVal {
    XVal::Str(s.into())
}

#[test]
fn the_same_path_again_is_no_change() {
    with_game(|data, forms, refs| {
        let mut g = crate::new_game(data, World::new(forms, refs, SimConfig::default()), GameConfig::default());
        assert_eq!(forms.female_icon(HAT), Some("hat_f.dds"));
        g.sync_world_icons();
        assert_eq!(g.world.item_icons().stamp, 0, "nothing set, nothing copied");
        set(&mut g, "settexturepath", &[text("a.dds"), XVal::Ref(HAT.0)]);
        g.sync_world_icons();
        let first = g.world.item_icons().stamp;
        assert_ne!(first, 0);
        // The same path, and a field that is no icon.
        set(&mut g, "settexturepath", &[text("a.dds"), XVal::Ref(HAT.0)]);
        g.field_overrides.insert((HAT, "DATA/weight".into()), XVal::Num(1.0));
        g.sync_world_icons();
        assert_eq!(g.world.item_icons().stamp, first);
        g.field_overrides.remove(&(HAT, "ICON/".into()));
        g.sync_world_icons();
        assert_eq!(g.world.item_icon(HAT).as_deref(), Some("hat_m.dds"));
    });
}

#[test]
fn a_clone_shows_its_original_s_icon_until_it_has_its_own() {
    with_game(|data, forms, refs| {
        let mut g = crate::new_game(data, World::new(forms, refs, SimConfig::default()), GameConfig::default());
        let XVal::Ref(clone) = set(&mut g, "tempcloneform", &[XVal::Ref(HAT.0)]) else { panic!("no clone") };
        let clone = FormId(clone);
        g.sync_world_icons();
        assert_eq!(g.world.item_icon(clone).as_deref(), Some("hat_m.dds"));
        set(&mut g, "settexturepath", &[text("hat2.dds"), XVal::Ref(HAT.0)]);
        g.sync_world_icons();
        assert_eq!(g.world.item_icon(clone).as_deref(), Some("hat2.dds"));
        set(&mut g, "settexturepath", &[text("clone.dds"), XVal::Ref(clone.0)]);
        g.sync_world_icons();
        assert_eq!(g.world.item_icon(clone).as_deref(), Some("clone.dds"));
        assert_eq!(g.world.item_icon(HAT).as_deref(), Some("hat2.dds"));
    });
}

/// A load in the same run of the game keeps the icons (`Game::take_session` carries the
/// base forms' set fields); a save file does not hold them, as it holds no SetName name.
#[test]
fn a_load_keeps_the_icons_for_the_session_only() {
    with_game(|data, forms, refs| {
        let mut g = crate::new_game(data, World::new(forms, refs, SimConfig::default()), GameConfig::default());
        set(&mut g, "settexturepath", &[text("set.dds"), XVal::Ref(HAT.0)]);
        set(&mut g, "setbipediconpathalt", &[text("set_f.dds"), XVal::Num(1.0), XVal::Ref(HAT.0)]);
        g.sex_change(FormId::PLAYER_REF, Some(true), false);
        let saved = g.snapshot();
        let load = || crate::restore(data, World::new(forms, refs, SimConfig::default()), GameConfig::default(), &saved).unwrap();

        let mut later = load();
        later.sync_world_icons();
        assert_eq!(later.world.item_icon(HAT).as_deref(), Some("hat_f.dds"), "a new run: the records'");

        let mut same_run = load();
        same_run.put_session(g.take_session());
        same_run.sync_world_icons();
        assert_eq!(same_run.world.item_icon(HAT).as_deref(), Some("set_f.dds"));
        same_run.sex_change(FormId::PLAYER_REF, Some(false), false);
        same_run.sync_world_icons();
        assert_eq!(same_run.world.item_icon(HAT).as_deref(), Some("set.dds"));
    });
}
