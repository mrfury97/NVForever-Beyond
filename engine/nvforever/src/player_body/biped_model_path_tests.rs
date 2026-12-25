use super::*;
use crate::outfits::tests::{appearance_world, game, OTHER};
use fnv_actor::resolve::{slot, Appearance, BipedModels};
use fnv_game::game::Game;
use fnv_script::vm::XVal;
use fnv_sim::{FormStore, RefTable, SimConfig, World};

const PIPBOY: FormId = FormId(0x00015038);
const ADDON: FormId = FormId(4);

fn fixture() -> (ActorWorld, Game<'static>) {
    let mut world = appearance_world();
    let mut pipboy = world.actors.armors.remove(&FormId(1)).unwrap();
    pipboy.slots = slot::PIPBOY;
    pipboy.worn = [Some("devices/wrist.nif".into()), None];
    world.actors.armors.insert(PIPBOY, pipboy);
    let game = game(World::new(
        Box::leak(Box::new(FormStore::default())),
        Box::leak(Box::new(RefTable::default())),
        SimConfig::default(),
    ));
    (world, game)
}

fn set_path(game: &mut Game<'_>, armor: FormId, sex: u8, path: &str) {
    fnv_extender::nvse::call(
        game,
        &Default::default(),
        "setbipedmodelpathalt",
        None,
        &[XVal::Ref(armor.0), XVal::Num(f64::from(sex)), XVal::Str(path.into())],
    )
    .unwrap()
    .unwrap();
}

fn key(world: &ActorWorld, game: &Game<'_>) -> BipedModels {
    equipped_biped_models(&world.actors, &[PIPBOY], |id| game.biped_model_path_overrides(id))
}

fn resolve(world: &ActorWorld, female: bool, models: &BipedModels) -> Appearance {
    world.changes.lock().unwrap().entry(FormId::PLAYER_REF.0).or_default().female = Some(female);
    world.resolve_as_with_biped_models(OTHER.0, FormId::PLAYER_REF.0, Some(&[PIPBOY]), None, models).unwrap()
}

fn model(appearance: &Appearance, id: FormId) -> &str {
    &appearance.parts.iter().find(|p| p.form == id && p.role == "armor").unwrap().model
}

#[test]
fn biped_model_paths_replace_both_sexes_and_follow_first_person_variants() {
    let (mut world, mut game) = fixture();
    // An addon with no authored model must still be able to acquire a worn mesh.
    world.actors.armors.get_mut(&ADDON).unwrap().worn = [None, None];
    set_path(&mut game, ADDON, 0, "devices/pack.nif");
    set_path(&mut game, PIPBOY, 0, "panels/Male.NIF");
    fnv_extender::nvse::call(
        &mut game, &Default::default(), "setbipedmodelpath", None,
        &[XVal::Str(r"Meshes\panels\Female.NIF".into()), XVal::Num(1.0), XVal::Ref(PIPBOY.0)],
    ).unwrap().unwrap();

    let models = key(&world, &game);
    let male = resolve(&world, false, &models);
    let female = resolve(&world, true, &models);
    assert_eq!(model(&male, PIPBOY), r"meshes\panels\male.nif");
    assert_eq!(model(&female, PIPBOY), r"meshes\panels\female.nif");
    assert_eq!(model(&female, ADDON), r"meshes\devices\pack.nif");
    let (first, _) = first_person::appearance(&world.actors, &female, |path| path == r"meshes\panels\female1st.nif");
    assert_eq!(model(&first, PIPBOY), r"meshes\panels\female1st.nif");
    let (first, _) = first_person::appearance(&world.actors, &female, |_| false);
    assert_eq!(model(&first, PIPBOY), r"meshes\panels\female.nif");
}

#[test]
fn biped_model_path_rebuild_key_tracks_effective_worn_paths_and_restores_the_control() {
    let (world, mut game) = fixture();
    let authored = key(&world, &game);
    assert!(authored.is_empty());
    let control = world.resolve_as(OTHER.0, FormId::PLAYER_REF.0, Some(&[PIPBOY]), None).unwrap();
    assert_eq!(model(&control, PIPBOY), r"meshes\devices\wrist.nif");
    assert_eq!(model(&resolve(&world, true, &authored), PIPBOY), r"meshes\devices\wrist.nif");

    set_path(&mut game, PIPBOY, 2, "world/ground.nif");
    set_path(&mut game, FormId(99), 0, "unworn.nif");
    assert_eq!(key(&world, &game), authored);

    set_path(&mut game, PIPBOY, 0, "panels/Male.NIF");
    let changed = key(&world, &game);
    assert_ne!(changed, authored);
    assert_eq!(key(&world, &game), changed);
    set_path(&mut game, PIPBOY, 0, r"Meshes\Panels\male.nif");
    set_path(&mut game, PIPBOY, 1, "");
    assert_eq!(key(&world, &game), changed);
    assert_eq!(model(&resolve(&world, true, &changed), PIPBOY), r"meshes\panels\male.nif");

    set_path(&mut game, PIPBOY, 0, "devices/wrist.nif");
    assert_eq!(key(&world, &game), authored);
    set_path(&mut game, PIPBOY, 0, "");
    let cleared = key(&world, &game);
    assert_eq!(cleared, authored);
    assert_eq!(
        serde_json::to_vec(&resolve(&world, false, &cleared)).unwrap(),
        serde_json::to_vec(&control).unwrap(),
    );
}
