//! Creatures' body weapons (docs/design/combat-ai.md §19): a creature fights with the
//! "Embedded Weapon" records it carries (Mister Handy's buzzsaw and flamer, Mister
//! Gutsy's plasma gun and flamer, a protectron's lasers, a fire gecko's flame) and
//! switches between them by its target's distance.
//!
//! - **Which arms** (once per creature, [`attach`]): each embedded weapon in its
//!   inventory (not "Player Only" or "Not Used In Normal Combat", and held by its weapon
//!   list, CREA LNAM: `fnv_game::creature_weapons`, #6656; the golden geckos carry the
//!   fire gecko's breath without a list, and bite) whose stance its
//!   skeleton has (`<prefix>aim.kf` or `holster`, at the folder's root or in its
//!   `specialanims` folder: `weapons::Stance::load`), and its own attack where its folder
//!   has `h2hattack…` clips (a fire gecko's bite). Creatures with a drawable weapon in
//!   hand (`outfits::arm_creatures`) are left to that.
//!   A Melee Only creature with an attack of its own does not use a gun it carries no
//!   ammunition for ([`switch`]) [observed: the original's melee and suicide roboscorpions
//!   fired their stinger with cells and not without, 2026-12-24, #9851; hypothesis: that
//!   it holds for every such creature]. Rounds are not used up.
//! - **Using one**: a body weapon is drawn as a weapon without a model: a
//!   [`WeaponHold`] with its stance (its draw cycle plays the stance's equip, aim and
//!   unequip clips; `alert.rs` draws it in a fight) and a [`BodyWeapon`] on the root, which
//!   `npc_combat` reads as the weapon drawn: a gun fires its projectile, anything else
//!   strikes with the weapon's damage and reach. Its shots leave from the weapon's node
//!   (WEAP NNAM: `ProjectileNode_HeadLaser` for the flamers, `…HeadLaser01` for the
//!   plasma gun; `npc_combat`'s embedded-node rule, as for any embedded gun). Its blows and shots play the stance's
//!   attack clips (`attack_anims`: `1hmattackright_chop.kf`, `1hpattackright.kf`,
//!   `2hlattackspin.kf`). The own attack is the creature's stance (`creature_stance.rs`)
//!   and its own `h2h` attack clips, as before.
//! - **Switching** ([`switch`], the rule: `fnv_combat::body_weapon`): while it fights,
//!   every [`body_weapon::SWITCH_SECONDS`] at most it takes up the arm the rule chooses
//!   for its target's distance; the new arm's equip clip plays and it attacks once that
//!   is drawn. A creature with a flame and an attack of its own (a fire gecko) closes in
//!   and strikes once its target is in that attack's reach
//!   (`npc_combat::fire_closing_in`, #9836). With ITR's SetPreventWeaponSwitch (`Game::prevent_weapon_switch`) the
//!   drawn arm stays and a spent gun reloads; the first arm is still chosen. A gun whose projectile explodes suits no target within its blast (the
//!   rule's `Arm::blast`, `npc_combat` holding fire there), unless the creature's combat
//!   style has Ignore Damaging Self: a sentry bot keeps its minigun inside its missile
//!   launcher's 1000 units (#1621). Its first choice in a fight is made at once (the arm drawn before the fight
//!   was chosen for [`FIRST_DISTANCE`]), so a Mister Handy that fights at its target's
//!   feet takes up its saw rather than stepping back with its flamer; and a creature with
//!   a melee arm ([`BodyMelee`]) does not step back from a target too near
//!   (`npc_combat`, `combat_tactics::BACK_OFF_WITHIN`) [design]: it strikes. A creature
//!   whose combat style is Ranged Only takes up no melee arm while a gun can be used
//!   (`body_weapon::restrict_ranged`, #2351), and so steps back. One whose style is Melee
//!   Only, or whose flame is short (a fire gecko's), fires its gun from afar and at a target it cannot get to, else uses its own
//!   attack (`body_weapon::restrict_melee_first`, #9851, #9836). An arm whose limb (WEAP "Embedded Weapon Actor Value": Mister Handy's
//!   flamer Left Attack, buzzsaw Right Attack) is crippled to 0 is left out
//!   [hypothesis: the wiki's "the condition value affected when the weapon is targeted"];
//!   with none left it fights with the creature's own damage and no clip.
//! - **Where shots leave**: from the node the weapon's NNAM names. Where the skeleton
//!   has it, `npc_combat` finds it there; where a body part's model has it (the
//!   protectron's `ProjectileNode_RHandLaser` in `1hprhandlaser.nif`, hung from
//!   `Bip01 R Forearm` [observed: `fnvtool nif decode`]), [`place_muzzles`] puts the
//!   [`Muzzle`] on that drawn node, moved with each switch of arms (#1535).
//! - **Turns** ([`body_weapon::next_turn`], #2739): a creature that can use more than one
//!   gun arm gives each a magazine of its Clip Size, reload clip or not; once the one in
//!   use is spent it takes up the best other gun that suits its target's distance at
//!   once, instead of reloading (with none, it reloads) [hypothesis: observer check 221,
//!   a sentry bot fires one missile, then its gun, a turn each].
//! - Body weapons do not wear (`nvf_play::combat::wear_weapon`) [design], and slow
//!   nothing (the two-handed run penalty is for weapons in hand). A body gun reloads
//!   (`npc_combat`) only where its creature's folder has the weapon's reload clip
//!   (`fnv_combat::body_weapon::has_magazine` [design, #2739]); elsewhere it has no
//!   magazine.

use crate::actors::ActorWorld;
use crate::creature_stance::{CreatureClips, CreatureStance, NoStance, StanceAttach};
use crate::limbs::ActorRig;
use crate::locomotion::Dying;
use crate::npc_combat::{gun_reach_of, is_gun, Fighters};
use crate::outfits::CreatureArms;
use crate::weapons::{Muzzle, Stance, WeaponHold, WeaponMode};
use bevy::prelude::*;
use fnv_actor::weapon::AnimType;
use fnv_combat::body_weapon::{self, Arm};
use fnv_sim::FormId;
use nvf_assets::actor::{ActorCtx, ActorParts, PreparedPart, PreparedSkeleton};
use nvf_assets::anim_play::BlendPlayer;
use nvf_assets::model::ModelCtx;
use nvf_play::combat::Combat;
use nvf_play::script::{with_world, ScriptState};
use nvf_play::sim::SimState;
use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

pub struct BodyWeaponsPlugin;

impl Plugin for BodyWeaponsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<BodyStats>()
            .add_systems(Update, (attach.after(StanceAttach), switch.after(crate::npc_combat::fight)))
            // Its muzzle may follow a frame late: no order against `npc_combat::fight`, whose
            // place in the schedule other fights depend on (an edge here changed combat-violet).
            .add_systems(Update, place_muzzles)
            .add_systems(Last, report);
    }
}

/// On a creature's root: the body weapon it fights with now (`npc_combat` reads it as
/// the weapon drawn on it).
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub struct BodyWeapon {
    pub reference: u32,
    pub weapon: FormId,
}

/// On a creature's root: the drawn node its body weapon `weapon` fires from, which
/// carries the [`Muzzle`] ([`place_muzzles`]); `tries` frames looked for it so far.
#[derive(Component, Debug)]
struct BodyMuzzle {
    weapon: FormId,
    node: Option<Entity>,
    tries: u16,
}

/// Frames a body weapon's node is looked for among the drawn parts before giving up
/// (its parts are spawned over the first frames) [design].
const MUZZLE_TRIES: u16 = 120;

/// Put the [`Muzzle`] on the node the creature's current body weapon names (WEAP NNAM)
/// among its drawn nodes, body parts included (module notes).
fn place_muzzles(
    mut commands: Commands,
    combat: Option<Res<Combat>>,
    mut armed: Query<(Entity, &BodyWeapon, &ActorRig, Option<&mut BodyMuzzle>)>,
    children: Query<&Children>,
    names: Query<&Name>,
) {
    let Some(combat) = combat else { return };
    for (e, bw, rig, mut bm) in &mut armed {
        if let Some(m) = bm.as_deref_mut() {
            if m.weapon == bw.weapon && (m.node.is_some() || m.tries >= MUZZLE_TRIES) {
                continue;
            }
            if m.weapon != bw.weapon {
                if let Some(old) = m.node.take() {
                    commands.entity(old).try_remove::<Muzzle>();
                }
                (m.weapon, m.tries) = (bw.weapon, 0);
            }
        }
        let Some(node) = combat.forms.weapons.get(&bw.weapon).and_then(|w| stand_in_node(w, &rig.skel.names)) else {
            commands.entity(e).insert(BodyMuzzle { weapon: bw.weapon, node: None, tries: MUZZLE_TRIES });
            continue;
        };
        let found = find_named(e, node, &children, &names);
        if let Some(n) = found {
            commands.entity(n).try_insert(Muzzle { reference: bw.reference });
            info!("body weapons: {:08X} fires {} from its node {node}", bw.reference, combat.forms.weapons.get(&bw.weapon).and_then(|w| w.edid.as_deref()).unwrap_or(""));
        }
        match bm {
            Some(mut m) => {
                m.node = found;
                m.tries += 1;
            }
            None => {
                commands.entity(e).insert(BodyMuzzle { weapon: bw.weapon, node: found, tries: 1 });
            }
        }
    }
}

/// The node body weapon `w` fires from (WEAP NNAM) when [`place_muzzles`] is to give it
/// a [`Muzzle`]: only one not in the creature's skeleton (`names`), i.e. a body part's
/// stand-in ([`spawn_part_projectile_nodes`]). A node of the skeleton (the sentry bot's
/// `ProjectileNode_RGatling`) is `npc_combat`'s embedded weapon's node, drawn from there.
fn stand_in_node<'a>(w: &'a fnv_combat::data::WeaponStats, names: &[Option<String>]) -> Option<&'a str> {
    let node = w.embedded_node.as_deref().filter(|_| w.embedded)?;
    crate::npc_combat::embedded_node_index(names, node).is_none().then_some(node)
}

/// Named stand-ins for the projectile nodes of a creature's body-part model `part`
/// (`ProjectileNode…`, as WEAP NNAM names them), under the skeleton bone the part's root
/// names (its `Prn` string: `1hprhandlaser.nif`'s root `Dummy01_RHandLaser` names
/// `Bip01 R Forearm` [observed]), placed as `weapons::spawn_muzzle` places a weapon's
/// muzzle under the `Weapon` node, for [`place_muzzles`] to find. The drawn part keeps
/// no node entities of its own.
pub fn spawn_part_projectile_nodes(commands: &mut Commands, path: &str, part: &PreparedPart, skel: &PreparedSkeleton, nodes: &[Entity]) {
    if part.projectile_nodes.is_empty() {
        return;
    }
    // The root's Prn (`PreparedPart::prn`).
    let Some(bone) = part.prn.as_deref() else { return };
    let Some(&b) = skel.by_name.get(bone).filter(|&&b| b < nodes.len()) else { return };
    for (name, local) in &part.projectile_nodes {
        let e = commands.spawn((Name::new(name.clone()), Transform::from_matrix(Mat4::from(*local)), Visibility::Inherited)).id();
        commands.entity(nodes[b]).add_child(e);
        debug!("body weapons: {path}: projectile node {name} under {bone} at {:?}", local.translation);
    }
}


/// The first entity under `root` (itself included) named `name`, without regard to case.
fn find_named(root: Entity, name: &str, children: &Query<&Children>, names: &Query<&Name>) -> Option<Entity> {
    let mut stack = vec![root];
    while let Some(e) = stack.pop() {
        if names.get(e).is_ok_and(|n| n.as_str().eq_ignore_ascii_case(name)) {
            return Some(e);
        }
        if let Ok(c) = children.get(e) {
            stack.extend(c.iter());
        }
    }
    None
}

/// On a creature's root when one of its arms is a melee one (`npc_combat`: it does not
/// step back from a target too near; module notes).
#[derive(Component, Clone, Copy, Debug)]
pub struct BodyMelee {
    /// One of them is the creature's own attack: under a Melee Only combat style it fires
    /// its body gun on the way to that attack (`npc_combat`, #9851).
    pub own: bool,
}

/// On a creature's root while it has put its body weapons away: it uses its own attack, or
/// every arm's limb is crippled. `npc_combat` then gives it no embedded gun to fire
/// (#9836: a fire gecko that had taken up its own attack was handed its flame back and
/// went on breathing fire).
#[derive(Component, Clone, Copy, Debug)]
pub struct BodyWeaponsAway;

/// One of a creature's arms.
struct BodyArm {
    /// The body weapon; `None`: its own attack.
    weapon: Option<FormId>,
    name: String,
    stance: Option<Arc<Stance>>,
    /// The limb-condition actor value that disables it at 0.
    limb: Option<u16>,
    /// Its projectile's explosion radius (0: none); the rule's `blast` unless the
    /// creature's combat style ignores damaging itself.
    blast: f32,
    rule: Arm,
}

/// On a creature with body weapons: its arms, the one in use and when it took that up
/// (`None`: not yet in a fight).
#[derive(Component)]
pub struct BodyArms {
    arms: Vec<BodyArm>,
    current: Option<usize>,
    since: Option<f32>,
    /// Its own unarmed stance, given back when it takes up its own attack again.
    own: Option<Arc<CreatureClips>>,
}

/// On a creature [`attach`] has looked at.
#[derive(Component)]
struct BodyChecked;

#[derive(Resource, Default)]
struct BodyStats {
    /// Creatures given body weapons: "name id: arm, arm …".
    armed: BTreeMap<u32, String>,
    /// Switches between arms, by (from, to) arm names.
    switches: BTreeMap<(String, String), usize>,
    /// Arms left out once because their limb was crippled.
    crippled: usize,
    /// Embedded weapons whose stance the skeleton lacks, by "folder prefix".
    no_stance: BTreeMap<String, usize>,
    /// Embedded weapons left out because the creature's weapon list lacks them, by EDID.
    unlisted: BTreeMap<String, usize>,
}

/// The distance the first arm is chosen for, before any fight, units [design: a target
/// at a gun's distance, so a creature with a gun shows it first].
const FIRST_DISTANCE: f32 = 1024.0;

type Fresh<'w> = (Entity, &'w ActorRig, &'w CreatureArms, Option<&'w CreatureStance>, Option<&'w mut BlendPlayer>);
type Unchecked = (Without<BodyChecked>, Without<Dying>, Or<(With<CreatureStance>, With<NoStance>)>);

/// Give each creature its arms, once (module notes).
#[allow(clippy::too_many_arguments)]
fn attach(
    mut commands: Commands,
    world: Option<Res<ActorWorld>>,
    combat: Option<Res<Combat>>,
    sim: Res<SimState>,
    mut parts: ResMut<ActorParts>,
    mut models: ModelCtx,
    mut stats: ResMut<BodyStats>,
    mut own_attacks: Local<Option<std::sync::Arc<OwnAttacks>>>,
    mut stances_asked: Local<HashSet<(String, &'static str)>>,
    script: Option<Res<ScriptState>>,
    mut fresh: Query<Fresh, Unchecked>,
) {
    let (Some(world), Some(combat)) = (world, combat) else { return };
    if world.weapon_mode == WeaponMode::None {
        return;
    }
    // [design] The folders with a creature's own attack clips are listed once, by a look
    // through every file's path. That look ran in the frame the first creature with body
    // weapons was drawn (15-18 ms [observed 2026-11-20, `profile hitch`]); it runs on a
    // read thread from this system's first frame instead, and a creature drawn before it
    // is done (a start's first frames) gets its arms the frame it is.
    let on_read_thread = crate::stream_pace::on_read_threads();
    let own = own_attacks.get_or_insert_with(|| {
        let listed = std::sync::Arc::new(OwnAttacks::default());
        if on_read_thread {
            let (data, out) = ((*models.data).clone(), listed.clone());
            nvf_assets::read_pool::read_pool()
                .spawn(async move {
                    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| own_attack_folders(&data.vfs))) {
                        Ok(folders) => {
                            let _ = out.folders.set(folders);
                        }
                        Err(_) => out.failed.store(true, std::sync::atomic::Ordering::Relaxed),
                    }
                })
                .detach();
        }
        listed
    });
    if fresh.is_empty() {
        return;
    }
    if !on_read_thread || own.failed.load(std::sync::atomic::Ordering::Relaxed) {
        // As before: listed in the frame of the first creature that needs it; also when the
        // read thread's listing panicked, so creatures still get their body weapons.
        own.folders.get_or_init(|| own_attack_folders(&models.data.vfs));
    }
    let Some(own_folders) = own.folders.get() else { return };
    let mut ctx = ActorCtx { cache: &mut parts, models: &mut models };
    for (e, rig, held, own_stance, player) in &mut fresh {
        // A weapon in hand is `outfits::arm_creatures`'.
        if held.weapon.is_some() {
            commands.entity(e).insert(BodyChecked);
            continue;
        }
        let me = FormId(rig.reference);
        // Its inventory once the rules have it.
        let Some(inv) = sim.world.peek(me).and_then(|s| s.inventory.as_ref()) else { continue };
        let Some(player) = player else { continue };
        // [design] A body weapon's stance not loaded yet (a creature of the start's cells,
        // or one the read-ahead did not list) is read on a read thread, and the creature
        // gets its arms the frame the stances are in. Loading them here was 27-38 ms of
        // the frame the first such creature was drawn [observed 2026-11-20, `profile
        // hitch`: `body_weapons::attach`, with the folder list already off this thread].
        if on_read_thread {
            let mut waiting = false;
            for (item, count) in inv.iter() {
                let Some(ws) = combat.forms.weapons.get(&item).filter(|w| w.embedded && count > 0) else { continue };
                let Some(prefix) = ws.anim_type.as_deref().and_then(AnimType::from_name).map(AnimType::prefix) else { continue };
                if world.anims.stance_loaded(&rig.skeleton, prefix) {
                    continue;
                }
                waiting = true;
                if stances_asked.insert((fnv_vfs::normalize(&rig.skeleton), prefix)) {
                    let (anims, data, skeleton, skel) = (world.anims.clone(), (*ctx.models.data).clone(), rig.skeleton.clone(), rig.skel.clone());
                    nvf_assets::read_pool::read_pool()
                        .spawn(async move {
                            anims.stance(&mut nvf_assets::actor::ClipReader::new(data), &skeleton, &skel, prefix);
                        })
                        .detach();
                }
            }
            if waiting {
                continue;
            }
        }
        // Its weapon list (CREA LNAM) as scripts left it (`Game::creature_may_fight_with`,
        // #6656): read once the game is up; with scripts off there is no game, and every
        // embedded weapon is taken as before [design].
        let game = script.as_deref().and_then(|s| s.rt.as_ref()).map(|rt| &rt.game);
        if game.is_none() && script.as_deref().is_some_and(|s| s.off.is_none()) {
            continue;
        }
        let listed = game.and_then(|g| Some((g, sim.base_of(rig.reference)?, sim.pick(g, me))));
        let folder = folder_of(&rig.skeleton);
        let has_own = own_folders.contains(&folder);
        let mut arms = Vec::new();
        for (item, count) in inv.iter() {
            let Some(ws) = combat.forms.weapons.get(&item).filter(|w| w.embedded && count > 0) else { continue };
            if ws.flags.iter().any(|f| f == "Player Only" || f == "Not Used In Normal Combat") || arms.iter().any(|a: &BodyArm| a.weapon == Some(item)) {
                continue;
            }
            if listed.as_ref().is_some_and(|(g, base, (seed, at))| !g.creature_may_fight_with(*base, *seed, *at, item)) {
                let name = ws.edid.clone().unwrap_or_else(|| item.to_string());
                info!("body weapons: {} {:08X} leaves {name} unused: not in its weapon list", rig.skeleton, rig.reference);
                *stats.unlisted.entry(name).or_default() += 1;
                continue;
            }
            let Some(prefix) = ws.anim_type.as_deref().and_then(AnimType::from_name).map(AnimType::prefix) else { continue };
            let gun = is_gun(&combat, ws, item);
            // A stance on a skeleton without a `Weapon` node serves guns only (the
            // protectron's lasers, a turret's gun, #1535/#1537): a melee arm there stays
            // the creature's own attack, as before [design: the change was made for the
            // guns; melee body arms on such skeletons are left as they fought].
            let Some(stance) = world.anims.stance(&mut ctx, &rig.skeleton, &rig.skel, prefix).filter(|s| gun || !s.no_weapon_node) else {
                *stats.no_stance.entry(format!("{folder} {prefix}")).or_default() += 1;
                continue;
            };
            let dps = body_weapon::damage_per_second(ws.base_damage, ws.projectile_count, ws.attack_shots_per_sec, ws.fire_rate);
            let name = ws.edid.clone().unwrap_or_else(|| item.to_string());
            let blast = if gun { gun_reach_of(&combat, item, ws, 1.0).blast } else { 0.0 };
            arms.push(BodyArm { weapon: Some(item), name, stance: Some(stance), limb: ws.embedded_limb, blast, rule: Arm { melee: !gun, min_range: ws.min_range, max_range: ws.max_range, strike: 0.0, blast, dps, usable: true } });
        }
        commands.entity(e).insert(BodyChecked);
        if arms.is_empty() {
            continue;
        }
        // Its own attack, where its folder has clips for it.
        if has_own {
            arms.push(BodyArm { weapon: None, name: "its own attack".into(), stance: None, limb: None, blast: 0.0, rule: Arm { melee: true, min_range: 0.0, max_range: 0.0, strike: 0.0, blast: 0.0, dps: 0.0, usable: true } });
        }
        let rules: Vec<Arm> = arms.iter().map(|a| a.rule).collect();
        let first = body_weapon::choose(&rules, FIRST_DISTANCE, None).unwrap_or(0);
        let list = arms.iter().map(|a| a.name.clone()).collect::<Vec<_>>().join(", ");
        let label = format!("{} {:08X}", rig.skeleton, rig.reference);
        info!("body weapons: {label} fights with {list}; first {}", arms[first].name);
        stats.armed.insert(rig.reference, format!("{:08X}: {list}", rig.reference));
        let melee = arms.iter().any(|a| a.rule.melee);
        let mut body = BodyArms { arms, current: None, since: None, own: own_stance.map(|s| s.clips.clone()) };
        take_up(&mut commands, e, rig, player.into_inner(), &mut body, Some(first), false);
        commands.entity(e).insert(body);
        if melee {
            commands.entity(e).insert(BodyMelee { own: has_own });
        }
    }
}

/// Take up arm `to` (`None`: none at all): its stance and weapon, or the creature's own
/// attack (module notes).
fn take_up(commands: &mut Commands, e: Entity, rig: &ActorRig, player: &mut BlendPlayer, body: &mut BodyArms, to: Option<usize>, drawn: bool) {
    (player.layers[2], player.layers[3]) = (None, None);
    body.current = to;
    let arm = to.and_then(|i| body.arms.get(i));
    match arm.and_then(|a| Some((a.weapon?, a.stance.clone()?))) {
        Some((weapon, stance)) => {
            let parent = rig.skel.parents[stance.weapon_node].unwrap_or(0);
            let mut hold = WeaponHold::new(stance, false, parent);
            hold.body = true;
            hold.drawn = drawn;
            hold.layers(player);
            commands.entity(e).remove::<(CreatureStance, BodyWeaponsAway)>().insert((hold, BodyWeapon { reference: rig.reference, weapon }));
        }
        None => {
            commands.entity(e).remove::<(WeaponHold, BodyWeapon)>().insert(BodyWeaponsAway);
            if let Some(clips) = body.own.clone().filter(|_| arm.is_some()) {
                commands.entity(e).insert(CreatureStance::new(clips, drawn));
            }
        }
    }
}

type Armed<'w> = (Entity, &'w ActorRig, &'w mut BodyArms, &'w mut BlendPlayer, Option<&'w WeaponHold>, Option<&'w CreatureStance>);

/// Switch arms in a fight by the target's distance (module notes).
#[allow(clippy::too_many_arguments)]
fn switch(
    mut commands: Commands,
    time: Res<Time>,
    mut fighters: ResMut<Fighters>,
    mut script: Option<ResMut<ScriptState>>,
    mut sim: ResMut<SimState>,
    combat: Option<Res<Combat>>,
    mut stats: ResMut<BodyStats>,
    mut armed: Query<Armed, Without<Dying>>,
) {
    let now = time.elapsed_secs();
    for (e, rig, mut body, mut player, hold, own) in &mut armed {
        let id = rig.reference;
        let Some(d) = fighters.distance(id) else { continue };
        // A gun that has spent its magazine hands the turn on at once (module notes).
        let spent = fighters.take_spent(id);
        // The first choice in a fight at once, later ones apart (module notes).
        if !spent && body.since.is_some_and(|t| now - t < body_weapon::SWITCH_SECONDS) {
            continue;
        }
        // Arms on a crippled limb are left out; a blast counts unless its combat style
        // ignores damaging itself; a Ranged Only style leaves the melee arms out while a
        // gun can be used (#2351), a Melee Only one is for its own attack first (#9851).
        let guns: Vec<Option<FormId>> = body.arms.iter().map(|a| a.weapon.filter(|_| !a.rule.melee)).collect();
        let mut loaded = vec![true; guns.len()];
        let limbs: Vec<Option<u16>> = body.arms.iter().map(|a| a.limb).collect();
        let (usable, ignores_self, restrictions, held_fast, out_of_reach, range_mult): (Vec<bool>, bool, u32, bool, bool, f32) = match script.as_deref_mut().and_then(|s| s.rt.as_mut()) {
            Some(rt) => with_world(rt, &mut sim, |rt| {
                let usable = limbs.iter().map(|l| l.is_none_or(|code| !rt.game.is_crippled(FormId(id), code))).collect();
                let style = rt.game.combat_style(FormId(id));
                let held_fast = rt.game.prevent_weapon_switch(FormId(id));
                // A Melee Only creature's gun without rounds is none (module notes).
                if style.as_ref().is_some_and(|s| s.weapon_restrictions == 1) {
                    if let (Some(c), Some(inv)) = (combat.as_deref(), rt.game.world.peek(FormId(id)).and_then(|s| s.inventory.as_ref())) {
                        loaded = guns.iter().map(|w| w.is_none_or(|w| c.forms.has_rounds(w, |a| inv.count(a) > 0))).collect();
                    }
                }
                let out_of_reach = rt.game.awareness.tactics.out_of_reach.contains_key(&FormId(id));
                (usable, style.as_ref().is_some_and(|s| s.ignore_damaging_self), style.as_ref().map_or(0, |s| s.weapon_restrictions), held_fast, out_of_reach, style.as_ref().map_or(1.0, |s| s.range_mult.1))
            }),
            None => (vec![true; limbs.len()], false, 0, false, false, 1.0),
        };
        // SetPreventWeaponSwitch: the arm it has drawn stays, a spent gun reloads instead
        // of handing on its turn (`Game::prevent_weapon_switch`, #7379); a creature with
        // no arm chosen yet still takes up its first.
        if held_fast && body.current.is_some() {
            fighters.set_takes_turns(id, false);
            fighters.set_own_attack(id, false);
            fighters.set_melee_first(id, None);
            continue;
        }
        // Which of its guns are flames, and whether short ones (`body_weapon::short_flame`).
        let flames: Vec<Option<bool>> = body
            .arms
            .iter()
            .filter(|a| !a.rule.melee)
            .map(|a| {
                let (w, c) = (a.weapon?, combat.as_deref()?);
                let ws = c.forms.weapons.get(&w)?;
                let mult = if range_mult > 0.0 && !ws.has_flag("Range - Fixed") { range_mult } else { 1.0 };
                gun_reach_of(c, w, ws, 1.0).flame.then(|| body_weapon::short_flame(true, ws.max_range * mult))
            })
            .collect();
        let short_flames = !flames.is_empty() && flames.iter().all(|f| *f == Some(true));
        // One with a longer flame keeps to it near its target too [observed: Gojira, #9836].
        let long_flame = restrictions != 1 && flames.contains(&Some(false));
        let own_strike = fighters.own_strike(id).filter(|_| !long_flame).unwrap_or(0.0);
        for (a, u) in body.arms.iter_mut().zip(usable) {
            if a.rule.usable && !u {
                stats.crippled += 1;
                info!("body weapons: {id:08X} can no longer use {} (its limb is crippled)", a.name);
            }
            a.rule.usable = u;
            a.rule.blast = if ignores_self { 0.0 } else { a.blast };
            if a.weapon.is_none() {
                a.rule.strike = own_strike;
            }
        }
        let mut rules: Vec<Arm> = body.arms.iter().map(|a| a.rule).collect();
        if rules.iter().zip(&body.arms).any(|(r, a)| r.usable && a.weapon.is_none()) {
            for (r, loaded) in rules.iter_mut().zip(&loaded) {
                r.usable &= loaded;
            }
        }
        if restrictions == 2 {
            body_weapon::restrict_ranged(&mut rules);
        }
        let own_attack = body.arms.iter().zip(&rules).any(|(a, r)| a.weapon.is_none() && r.usable);
        // Its own attack first: a Melee Only style, or guns that are all short flames (the
        // fire gecko's) without a Ranged Only one.
        let melee_first = own_attack && (restrictions == 1 || (restrictions != 2 && short_flames));
        let gun = body.arms.iter().zip(&rules).find(|(_, r)| r.usable && !r.melee).and_then(|(a, _)| a.weapon);
        fighters.set_melee_first(id, gun.filter(|_| melee_first));
        if melee_first {
            let since_shot = fighters.melee_first_shot(id).map(|t| now - t);
            body_weapon::restrict_melee_first(&mut rules, d, body.current, since_shot, out_of_reach);
        }
        fighters.set_takes_turns(id, body_weapon::takes_turns(&rules));
        // One that goes for its own attack first closes in (`npc_combat::fire_closing_in`).
        fighters.set_own_attack(id, own_attack);
        let turn = if spent { body_weapon::next_turn(&rules, d, body.current) } else { None };
        let to = turn.or_else(|| body_weapon::choose(&rules, d, body.current));
        if to == body.current {
            body.since.get_or_insert(now);
            continue;
        }
        let name = |i: Option<usize>| i.and_then(|i| body.arms.get(i)).map_or("nothing".to_string(), |a| a.name.clone());
        let (from_name, to_name) = (name(body.current), name(to));
        info!("body weapons: {id:08X} switches from {from_name} to {to_name}, its target {d:.0} units away{}", if turn.is_some() {
            " (its turn: the magazine is spent)"
        } else if body.current.is_some_and(|i| !loaded[i]) {
            " (it carries no ammunition for that)"
        } else {
            ""
        });
        *stats.switches.entry((from_name, to_name)).or_default() += 1;
        let drawn = hold.is_some_and(|h| h.drawn) || own.is_some_and(|s| s.drawn);
        body.since = Some(now);
        take_up(&mut commands, e, rig, &mut player, &mut body, to, drawn);
    }
}

/// [`own_attack_folders`]' list, filled by a read thread; `failed` when that listing
/// panicked, and the frame's thread lists the folders itself.
#[derive(Default)]
struct OwnAttacks {
    folders: std::sync::OnceLock<HashSet<String>>,
    failed: std::sync::atomic::AtomicBool,
}

/// The folder of a skeleton path (`creatures\mistergutsy\skeleton.nif` →
/// `meshes\creatures\mistergutsy`).
/// The folders holding `h2hattack*.kf` clips, a creature's own attack: listed once.
/// [design] #3072: a look through every file for each kind of creature with body weapons
/// when it was first drawn [observed 2026-11-19, `profile hitch`: `attach` 11 ms].
fn own_attack_folders(vfs: &fnv_vfs::Vfs) -> HashSet<String> {
    let is_own = |p: &str| p.ends_with(".kf") && p.rsplit_once('\\').is_some_and(|(_, f)| f.starts_with("h2hattack"));
    vfs.paths(is_own).into_iter().filter_map(|p| p.rsplit_once('\\').map(|(d, _)| d.to_string())).collect()
}

fn folder_of(skeleton: &str) -> String {
    let s = fnv_vfs::normalize(&fnv_actor::resolve::mesh_path(skeleton));
    s.rfind('\\').map_or(String::new(), |i| s[..i].to_string())
}

fn report(mut exit: MessageReader<AppExit>, stats: Res<BodyStats>) {
    if exit.read().next().is_none() {
        return;
    }
    let switches: Vec<String> = stats.switches.iter().map(|((a, b), n)| format!("{a} -> {b} x{n}")).collect();
    info!(
        "body weapons summary: {} creatures armed ({}); {} switches ({}); {} arms lost to crippled limbs; no stance for: {:?}; not in the weapon list: {:?}",
        stats.armed.len(),
        stats.armed.values().cloned().collect::<Vec<_>>().join("; "),
        stats.switches.values().sum::<usize>(),
        switches.join(", "),
        stats.crippled,
        stats.no_stance,
        stats.unlisted,
    );
}

#[cfg(test)]
#[path = "body_weapons/own_attack_tests.rs"]
mod own_attack_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_body_parts_stand_in_gets_a_muzzle() {
        use fnv_combat::data::WeaponStats;
        let names = vec![Some("Bip01".to_string()), Some("ProjectileNode_RGatling".to_string()), None];
        let gun = |node: &str| WeaponStats { embedded: true, embedded_node: Some(node.into()), ..Default::default() };
        // The sentry bot's gatling: its NNAM node is in its skeleton (any case).
        assert_eq!(stand_in_node(&gun("ProjectileNode_RGatling"), &names), None);
        assert_eq!(stand_in_node(&gun("projectilenode_rgatling"), &names), None);
        // The protectron's hand laser: its node is in a body part, not the skeleton.
        assert_eq!(stand_in_node(&gun("ProjectileNode_RHandLaser"), &names), Some("ProjectileNode_RHandLaser"));
        // Not an embedded weapon, or no node: nothing.
        assert_eq!(stand_in_node(&WeaponStats { embedded: false, ..gun("ProjectileNode_RHandLaser") }, &names), None);
        assert_eq!(stand_in_node(&WeaponStats { embedded: true, ..Default::default() }, &names), None);
    }

    #[test]
    fn a_skeletons_folder() {
        assert_eq!(folder_of(r"Creatures\MisterGutsy\Skeleton.nif"), r"meshes\creatures\mistergutsy");
    }
}
