//! A hit from another game (`RemoteHit`, a co-op guest's on this host's actor) is applied
//! as this game's own would be: the weapon's object effect, the weapon poison the hitter's
//! game used, the push on the body part struck and what the scripts' hit blocks read. The
//! effects come from this game's records, by what the message names. Portable records, no
//! native or scene evidence.
use super::*;
use fnv_combat::data::{AmmoEffect, AmmoStats, ExplosionStats, ProjectileStats, WeaponStats};
use fnv_game::game::RunCtx;
use fnv_script::vm::XVal;
use fnv_sim::{SimConfig, World};

#[path = "../../../test-fixtures/remote_hit_records.rs"]
mod records;
use records::*;

fn query(a: &mut App, body: &str) -> XVal {
    a.world_mut().resource_scope(|world, mut script: Mut<ScriptState>| {
        let mut sim = world.resource_mut::<SimState>();
        with_world(script.rt.as_mut().unwrap(), &mut sim, |rt| {
            rt.game.run_query(&format!("Begin Function {{}}\n{body}\nEnd"), RunCtx::default()).unwrap_or_else(|e| panic!("source {body}: {e}"))
        })
    })
}

fn app() -> App {
    let plugins = Box::leak(vec![plugin()].into_boxed_slice());
    let script = ScriptState::over_plugins(plugins);
    let game = &script.rt.as_ref().unwrap().game;
    let (forms, refs) = (game.world.forms, game.world.placed);
    let lo = Box::leak(Box::new(fnv_esm::LoadOrder::new(plugins).unwrap()));
    let schema = Box::leak(Box::new(fnv_esm::Schema::load_dir(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/fnv")).unwrap()));
    let mut a = App::new();
    a.insert_resource(script)
        .insert_resource(SimState { forms, refs, world: World::new(forms, refs, SimConfig::default()) })
        .insert_resource(PlayWorld(crate::PlayData {
            lo,
            schema,
            index: Box::leak(Box::default()),
            world: 0,
            interior: None,
            eye: [0.0; 3],
            heading_deg: 0.0,
            pitch_deg: 0.0,
            auto_walk: 0.0,
            start_at_cell_spot: false,
            packages: false,
        }))
        .init_resource::<Time>()
        .init_resource::<PhysState>()
        .init_resource::<CombatStats>()
        .init_resource::<HitFeedback>()
        .add_message::<ActorHit>()
        .add_message::<ActorPush>()
        .add_message::<RemoteHit>()
        .add_systems(Startup, init_combat)
        .add_systems(Update, remote_hits);
    a.update();
    a.world_mut().resource_scope(|world, mut script: Mut<ScriptState>| {
        let mut sim = world.resource_mut::<SimState>();
        with_world(script.rt.as_mut().unwrap(), &mut sim, |rt| {
            rt.game.world.get(FormId::PLAYER_REF).unwrap().cell = Some(CELL);
            rt.game.player_entered(Some(CELL));
        });
    });
    query(&mut a, "ref target\nlet target := StringToRef \"00000B46\"\ntarget.SetAV Health 1000");
    a
}

/// The hit of `weapon` that `by`'s game decided on `TARGET` for 10, with `more`.
fn send(a: &mut App, weapon: FormId, more: HitMore) -> Vec<ActorPush> {
    let hit = RelayedHit { target: TARGET, dealt: 10.0, weapon: Some(weapon), location: -1, critical: false, power: false, limb: None, more };
    a.world_mut().write_message(RemoteHit { from_guest: false, by: SHOOTER, hit });
    a.world_mut().resource_mut::<Time>().advance_by(std::time::Duration::from_secs_f64(1.0 / 60.0));
    a.update();
    a.world_mut().resource_mut::<Messages<ActorPush>>().drain().collect()
}

fn applied(a: &App) -> u32 {
    a.world().resource::<CombatStats>().hit_effects.applied
}

#[test]
fn a_hit_with_the_flamer_burns_the_target_by_the_hosts_own_record() {
    let mut a = app();
    send(&mut a, FLAMER, HitMore::default());
    assert_eq!(applied(&a), 1, "the weapon's object effect starts on the target");
    // The hit's own damage came off too.
    let XVal::Num(h) = query(&mut a, "ref t
let t := StringToRef \"00000B46\"
SetFunctionValue (t.GetAV Health)") else { panic!("health") };
    assert!(h < 1000.0, "the hit took health: {h}");
}

#[test]
fn a_hit_with_a_weapon_without_an_object_effect_applies_none() {
    let mut a = app();
    send(&mut a, GUN, HitMore::default());
    assert_eq!(applied(&a), 0);
}

#[test]
fn a_poison_the_hitter_used_goes_on_a_melee_hit_only() {
    let more = HitMore { poison: Some(POISON), ..HitMore::default() };
    let mut melee = app();
    send(&mut melee, CLUB, more);
    assert_eq!(applied(&melee), 1, "a melee weapon takes the poison");
    let mut gun = app();
    send(&mut gun, GUN, more);
    assert_eq!(applied(&gun), 0, "a gun takes none");
    let mut not_poison = app();
    send(&mut not_poison, CLUB, HitMore { poison: Some(STIMPAK), ..HitMore::default() });
    assert_eq!(applied(&not_poison), 0, "a form that is not a poison is left out");
}

#[test]
fn a_hit_with_a_point_and_a_way_pushes_the_body_part_struck() {
    let mut a = app();
    let more = HitMore { hit_pos: Some([1.0, 2.0, 60.0]), hit_dir: Some([0.0, 1.0, 0.0]), ..HitMore::default() };
    let pushes = send(&mut a, GUN, more);
    assert_eq!(pushes.len(), 1);
    assert_eq!((pushes[0].form_id, pushes[0].point), (TARGET.0, [1.0, 2.0, 60.0]));
    assert!(pushes[0].dv[1] > 0.0 && pushes[0].dv[0] == 0.0, "the way the hit went: {:?}", pushes[0].dv);
    // A blow shoves as a blow does, a shot as a shot.
    let blow = send(&mut a, CLUB, more);
    assert!((blow[0].dv[1] - MELEE_PUSH).abs() < 1e-3 && (pushes[0].dv[1] - SHOT_PUSH).abs() < 1e-3);
    // A hit that names no point pushes nothing; a way that has no length is dropped.
    assert!(send(&mut a, GUN, HitMore::default()).is_empty());
    assert!(send(&mut a, GUN, HitMore { hit_pos: Some([0.0; 3]), hit_dir: Some([0.0; 3]), ..HitMore::default() }).is_empty());
}

#[test]
fn a_sneak_attack_reads_as_one_to_the_hit_blocks() {
    let mut a = app();
    send(&mut a, GUN, HitMore { sneak_attack: true, ..HitMore::default() });
    let read = |a: &mut App, flag: u8| query(a, &format!("ref t\nlet t := StringToRef \"00000B46\"\nSetFunctionValue (t.GetHitExtendedFlag {flag})"));
    assert_eq!(read(&mut a, 7), XVal::Num(1.0));
    let mut plain = app();
    send(&mut plain, GUN, HitMore::default());
    assert_eq!(read(&mut plain, 7), XVal::Num(0.0));
}

fn weapon_forms() -> (CombatForms, FormId, FormId, FormId, FormId) {
    let (weap, launcher, ammo_he, ammo_plain) = (FormId(0x100), FormId(0x101), FormId(0x200), FormId(0x201));
    let (proj_he, proj_plain, grenade_proj) = (FormId(0x300), FormId(0x301), FormId(0x302));
    let (expl, ench) = (FormId(0x400), FormId(0x401));
    let mut f = CombatForms::default();
    let exploding = |e: FormId| ProjectileStats { flags: vec!["Explosion".into()], explosion: Some(e), ..Default::default() };
    f.projectiles.insert(proj_he, exploding(expl));
    f.projectiles.insert(proj_plain, ProjectileStats::default());
    f.projectiles.insert(grenade_proj, exploding(expl));
    f.explosions.insert(expl, ExplosionStats { enchantment: Some(ench), ..Default::default() });
    // A launcher that loads a grenade round (explodes) or a plain one; a thrown grenade.
    f.ammo.insert(ammo_he, AmmoStats { projectile: Some(proj_he), projectiles_per_shot: 1, ..Default::default() });
    f.ammo.insert(ammo_plain, AmmoStats { projectile: Some(proj_plain), projectiles_per_shot: 1, ..Default::default() });
    f.form_lists.insert(FormId(0x500), vec![ammo_he, ammo_plain]);
    f.weapons.insert(launcher, WeaponStats { ammo: Some(FormId(0x500)), projectile_count: 1, ..Default::default() });
    f.weapons.insert(weap, WeaponStats { projectile: Some(grenade_proj), projectile_count: 1, ..Default::default() });
    (f, launcher, weap, expl, ench)
}

#[test]
fn a_blasts_effect_is_read_only_for_a_weapon_that_can_set_it_off() {
    let (f, launcher, grenade, expl, ench) = weapon_forms();
    assert_eq!(blast_effect(&f, Some(launcher), expl), Some(ench), "a launcher's round sets it off");
    assert_eq!(blast_effect(&f, Some(grenade), expl), Some(ench), "a grenade has no ammunition and sets it off");
    assert_eq!(blast_effect(&f, Some(launcher), FormId(0x999)), None, "an explosion it cannot set off");
    assert_eq!(blast_effect(&f, None, expl), None, "no weapon");
    assert_eq!(blast_effect(&f, Some(FormId(0x777)), expl), None, "not a weapon");
}

#[test]
fn an_ammunitions_fatigue_is_the_bean_bags_and_only_for_a_weapon_that_loads_it() {
    let (mut f, launcher, _, _, _) = weapon_forms();
    let (bag, plain) = (FormId(0x200), FormId(0x201));
    f.ammo.get_mut(&bag).unwrap().effects = vec![FormId(0x600)];
    f.ammo_effects.insert(FormId(0x600), AmmoEffect::from_numeric(5, 0, 25.0));
    assert!((ammo_fatigue(&f, launcher, bag) - 25.0).abs() < 1e-6);
    assert_eq!(ammo_fatigue(&f, launcher, plain), 0.0, "an ammunition with no Fatigue Mod");
    assert_eq!(ammo_fatigue(&f, launcher, FormId(0x888)), 0.0, "an ammunition the weapon does not load");
    assert_eq!(ammo_fatigue(&f, FormId(0x777), bag), 0.0, "not a weapon");
}

fn shot(point: V3) -> ImpactFx {
    ImpactFx { impact: FormId(0x700), shooter: FormId::PLAYER_REF, point, normal: [0.0, 0.0, 1.0], dir: [0.0, 0.0, -1.0], actor: None, no_spray: false, no_decal: false, splatter: false, shot: None }
}

#[test]
fn impacts_are_kept_for_the_other_games_only_in_a_session_and_within_a_bound() {
    let mut stats = CombatStats::default();
    stats.share_impact(shot([0.0; 3]), false);
    assert!(stats.take_shared_impacts().is_empty(), "outside a session nothing is kept");
    stats.shared_impacts = Some(Vec::new());
    for i in 0..SHARED_IMPACTS_MAX + 10 {
        stats.share_impact(shot([i as f32, 0.0, 0.0]), i == 1);
    }
    let taken = stats.take_shared_impacts();
    assert_eq!(taken.len(), SHARED_IMPACTS_MAX, "bounded");
    assert_eq!(taken[0].fx.point, [0.0; 3], "the oldest first");
    assert!(!taken[0].flown && taken[1].flown, "each keeps whether its flight is sent whole");
    assert!(stats.take_shared_impacts().is_empty(), "a take empties it");
    stats.share_impact(shot([5.0; 3]), false);
    assert_eq!(stats.take_shared_impacts().len(), 1, "and it goes on");
}

#[test]
fn another_games_impact_is_shown_and_sounded_here_with_no_shooter() {
    use crate::sfx::Sfx;
    use fnv_combat::fx::{FxForms, Impact};
    let (ipct, sound) = (FormId(0x700), FormId(0x701));
    let mut forms = FxForms::default();
    forms.impacts.insert(ipct, Impact { sound_1: Some(sound), ..Impact::default() });
    let mut a = app();
    a.insert_resource(Sfx::new(forms)).add_message::<PlaySound>().add_message::<ImpactFx>().add_message::<RemoteImpact>().add_message::<crate::world_sounds::ImpactPicked>().add_systems(Update, remote_impacts);
    let at = [10.0, 20.0, 30.0];
    a.world_mut().write_message(RemoteImpact { impact: ipct, point: at, normal: [0.0, 1.0, 0.0], actor: Some(TARGET.0), no_spray: false, no_decal: true });
    a.update();
    let shown: Vec<ImpactFx> = a.world_mut().resource_mut::<Messages<ImpactFx>>().drain().collect();
    assert_eq!(shown.len(), 1);
    let fx = shown[0];
    assert_eq!((fx.impact, fx.shooter, fx.point, fx.actor, fx.no_decal), (ipct, FormId(0), at, Some(TARGET.0), true), "no shooter, so no detection event");
    assert_eq!(fx.dir, [0.0, -1.0, 0.0], "it came in against the surface");
    let heard: Vec<PlaySound> = a.world_mut().resource_mut::<Messages<PlaySound>>().drain().collect();
    assert_eq!(heard.len(), 1);
    assert_eq!((heard[0].sound, heard[0].at), (sound, Some(at)));
    // Nothing is kept: the same message is not shown again.
    a.update();
    assert!(a.world_mut().resource_mut::<Messages<ImpactFx>>().drain().next().is_none());
}

/// An impact from another game is counted in the world sounds summary as this game's own
/// are, by the material it was chosen by: the actor's for one on a body, the material
/// whose slot holds the IPCT for one on a surface (run n92l: the guest heard the host's
/// 19 flamer impacts, but its summary had none).
#[test]
fn another_games_impact_is_counted_by_material_in_the_world_sounds_summary() {
    use crate::sfx::Sfx;
    use crate::world_sounds::ImpactPicked;
    use fnv_combat::fx::{FxForms, Impact, IMPACT_MATERIALS};
    let (blood, splinters) = (FormId(0x700), FormId(0x702));
    let mut forms = FxForms::default();
    forms.impacts.insert(blood, Impact::default());
    forms.impacts.insert(splinters, Impact::default());
    let mut set = [None; 12];
    set[IMPACT_MATERIALS.iter().position(|m| *m == "wood").unwrap()] = Some(splinters);
    forms.impact_sets.insert(FormId(0x710), set);
    let mut a = app();
    a.insert_resource(Sfx::new(forms)).add_message::<PlaySound>().add_message::<ImpactFx>().add_message::<RemoteImpact>().add_message::<ImpactPicked>().add_systems(Update, remote_impacts);
    a.world_mut().write_message(RemoteImpact { impact: blood, point: [0.0; 3], normal: [0.0, 1.0, 0.0], actor: Some(TARGET.0), no_spray: false, no_decal: false });
    a.world_mut().write_message(RemoteImpact { impact: splinters, point: [5.0; 3], normal: [0.0, 1.0, 0.0], actor: None, no_spray: false, no_decal: false });
    a.update();
    let picked: Vec<ImpactPicked> = a.world_mut().resource_mut::<Messages<ImpactPicked>>().drain().collect();
    let materials: Vec<&str> = picked.iter().map(|p| p.material).collect();
    assert_eq!(materials, ["organic", "wood"], "{picked:?}");
    assert!(picked.iter().all(|p| !p.no_material));
}

/// #6327: a guest's kill landed through a relayed hit gives the guest the kill's whole XP
/// and the host, in the fight too, its share; the credit is whole when the engine takes it.
#[test]
fn a_guests_kill_by_a_relayed_hit_is_credited_with_its_xp() {
    let mut a = app();
    let game = |a: &mut App, f: &mut dyn FnMut(&mut fnv_game::Game<'static>)| {
        a.world_mut().resource_scope(|world, mut script: Mut<ScriptState>| {
            let mut sim = world.resource_mut::<SimState>();
            with_world(script.rt.as_mut().unwrap(), &mut sim, |rt| f(&mut rt.game));
        });
    };
    game(&mut a, &mut |g| {
        g.coop_actors.insert(SHOOTER, "Guest".into());
    });
    let full = std::cell::Cell::new(0.0);
    game(&mut a, &mut |g| {
        g.hit(TARGET, 1.0, HitInfo { attacker: Some(FormId::PLAYER_REF), location: -1, ..HitInfo::default() });
        full.set(g.kill_xp(TARGET));
    });
    assert!(full.get() > 0.0, "the target is worth XP");
    let relay = |a: &mut App, dealt: f32| {
        let hit = RelayedHit { target: TARGET, dealt, weapon: Some(GUN), location: -1, critical: false, power: false, limb: None, more: HitMore::default() };
        a.world_mut().write_message(RemoteHit { from_guest: true, by: SHOOTER, hit });
        a.update();
    };
    // Two hits, as in the report: the first wounds, the second kills.
    relay(&mut a, 400.0);
    game(&mut a, &mut |g| assert!(!g.is_dead(TARGET) && g.take_coop_kill_credits().is_empty()));
    let before = std::cell::Cell::new(0.0);
    game(&mut a, &mut |g| before.set(g.player.xp));
    relay(&mut a, 5000.0);
    game(&mut a, &mut |g| {
        assert!(g.is_dead(TARGET));
        let credits = g.take_coop_kill_credits();
        assert_eq!(credits.len(), 1, "{credits:?}");
        assert!(credits[0].player == SHOOTER && credits[0].killer);
        assert_eq!(credits[0].xp, full.get());
        assert_eq!(g.player.xp - before.get(), fnv_game::coop_kills::share_of(full.get()), "the host's share");
    });
}
