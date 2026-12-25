//! Trigger volumes for scripts (layer5.md §3.4: OnTriggerEnter / OnTrigger /
//! OnTriggerLeave come from the engine, workstream 5D). A trigger is a scripted
//! reference in a loaded cell whose script has one of those blocks and which carries a
//! placed primitive (`XPRM`, box or sphere): FalloutNV's VCG01VigorTesterTrigger
//! 0x00104C16 is a 216 × 93 × 100 box (half extents) whose OnTriggerEnter sets VCG01
//! stage 60 [observed: `fnvtool esm decode`, `fnvtool script decompile`].
//!
//! A scripted reference whose *model* holds trigger volumes counts too: phantoms
//! (`bhkSimpleShapePhantom`) on the Trigger layer (12), as in the bear trap, the
//! tripwire and the pressure plate (`meshes\traps\beartrap01.nif` node "Trigger": a
//! box 32 × 32 × 8 units half extents) [observed: `fnvtool nif decode`], and phantoms on
//! the Gas Trap layer (24), the gas clouds (`meshes\traps\trapgasfire01.nif`: one
//! sphere, nothing solid [observed]; their scripts set them off when an actor walks in
//! with a flamer, an incinerator or a Shishkebab drawn, or burning; shots and blasts:
//! `crate::gas_traps`, #2687). Each phantom
//! is the box of its shape's bounds in the model, scaled, turned and moved by the
//! reference [hypothesis: the box shapes under a transform shape are what Havok tests;
//! docs/spec-notes/traps.md §1]. The model is read through the physics cell loader's
//! cache ([`crate::phys::PhysState::model_triggers_now`]), at once when the loader has not
//! read it yet, so the volumes never depend on how fast the loader is (#7900). The volumes follow the reference: when a script moves, turns
//! or rescales it (MoveTo, SetPos, SetAngle, SetScale), they are built again at its new
//! pose [design, #1091].
//!
//! Physics does not hold these volumes (`fnv_phys` loads primitives of CollisionMarker
//! references only, as solid collision); the test here is geometric, each frame:
//! - **Who**: every actor in the loaded cells, not only the player [documented: any actor
//!   fires a trigger, a block parameter such as `Begin OnTriggerEnter player` limits it to
//!   that reference; GECK tutorials, docs/spec-notes/level-design.md §11.2 T1]. The
//!   actors are the player and the placed NPCs and creatures (ACHR, ACRE) standing in the
//!   loaded cells now, wherever they were placed and with or without a script of their own
//!   (#9861: the NCR's radio ranger, who has none, walked into the trigger that takes him
//!   out of the world and was never seen by it), that are present and alive, at their physics body's feet (else the
//!   simulation's position, else their placed one). The runtime matches the
//!   block parameter against the subject, which is the actor; the action reference is
//!   the actor too. Non-actors (thrown items, projectiles) do not fire the placed
//!   volumes [hypothesis for the default; the ActorZone / Projectile flags are not read,
//!   T5]. A trap's volumes from its model (a pressure plate, a tripwire, a bear trap; not
//!   a gas cloud) are fired by loose objects too: a dynamic body overlapping the volume
//!   enters it, the object the subject and action reference ([`objects_on_traps`])
//!   [hypothesis, #9035: TTW's Jury Street grocery chains its traps through drums falling
//!   on its second plate].
//! - **How**: the actor's collision capsule against the volume ([`Capsule`],
//!   [`crate::script_events::TriggerShape::touches`]) [documented: a collision check of
//!   the object against the volume, T2; hypothesis: the capsule sizes, the player's
//!   physics capsule and `fnv_phys::CharacterParams::default()` × the reference's scale
//!   now (GetScale's, SetScale's included) for other actors].
//! - **When**: OnTriggerEnter once on the frame an actor first touches the volume, then
//!   OnTrigger every frame it touches it (a frame's OnTrigger runs are the script's
//!   per-frame run for GetSecondsPassed, `Game::trigger_frame`), **the entering frame included, after
//!   OnTriggerEnter** [documented: OnTrigger every frame inside, T3; hypothesis: the order
//!   on the entering frame, open in game, level-design.md §13 question 2]; OnTriggerLeave
//!   once on the first frame it no longer does. A trigger that is disabled is left
//!   without a Leave; an actor that is disabled, dies or leaves the loaded cells leaves
//!   its triggers with one [hypothesis]. A trigger whose cell unloads is left without a
//!   Leave by the actors still in it (they stay inside, the cell only went out of reach),
//!   but **the player** leaves it with one: the cell unloads because the player went
//!   away (fast travel, a door, a script's MoveTo) [design, #2449: the Boomers'
//!   NellisArtilleryScript counts the actors in its field in and out, and a player who
//!   fast-travelled out of the field stayed counted, so the barrage never stopped after
//!   the Boomers took the player in; [`leave_reported`]].
//! - **Away** ([`Triggers::away`], #8724, #9127): those actors are kept as inside while
//!   the trigger's cell is out of reach. When it loads again, each of them leaves it on
//!   that frame with its OnTriggerLeave, run with the package it has by then, and one
//!   still touching the volume is entered again after it, with its OnTriggerEnter
//!   ([`returning`]) [observed: o46a, 2026-12-19, a Paladin undressed in the dormitory
//!   below was dressed again while still standing in its box, once its sleep package
//!   had ended while the cell was away; o43g, the original enters an actor again after a
//!   load; hypothesis: that the Leave comes at the load rather than the unload, when the
//!   package was still on; observer check 8724-trigger-cell-unloads]. Until #9127 one
//!   still touching got neither, and such a Paladin stayed undressed.
//!   Before #8724, the pair was forgotten at the unload and the Leave never ran: Hidden
//!   Valley's HVPaladinLockersScript (trigger 0x000E297E, the Paladins' dormitory) takes
//!   a sleeping Paladin's power armour off in OnTriggerEnter and puts it back on in
//!   OnTriggerLeave once it is no longer on a sleep package, so a Paladin that woke
//!   while the player was on another floor walked the bunker in its underwear for good
//!   [observed: `fnvtool script decompile`, `fnvtool esm decode`; docs/spec-notes/
//!   trigger-occupancy.md]. A trigger disabled or deleted meanwhile is left without one.
//! - **Saves** ([`SAVE_HOOK`], #7353): who is inside which trigger (and who is away,
//!   above) is kept with the save
//!   and put back on load, so an actor saved inside a trigger is not entered into it a
//!   second time on the first frame after the load; one no longer touching it then
//!   leaves it with a Leave [design, not the original's: there a player saved inside
//!   NellisArtilleryActivatorREF before VMS15 read ActorCount 1 before the save and 2
//!   after the load, and still 2 after `SetPos` out past y 124200 (o43g, 2026-12-13,
//!   observed; docs/owner-review.md); NellisArtilleryScript counts
//!   the actors in its field in and out, and a player saved inside it before VMS15 was
//!   counted twice by the load's Enter, so one Leave left the barrage aimed at the player
//!   for good].

use crate::script::Runtime;
use crate::script_events::{trigger_changes, Capsule, TriggerKind, TriggerShape};
use crate::phys::PhysState;
use crate::PlayWorld;
use fnv_game::game::event;
use fnv_phys::CharacterParams;
use fnv_script::vm::Value;
use fnv_sim::FormId;
use fnv_world::transform::ref_rotation;
use std::collections::{BTreeSet, HashMap};

#[derive(Default)]
pub struct Triggers {
    /// Actors that entered a trigger so far (each OnTriggerEnter), for the game digest test
    /// aid (nvforever game_digest.rs).
    pub entered: u64,
    /// The volumes of each candidate, once read (empty: no usable primitive or model
    /// trigger), with the pose they were built at and the script's primitive they were
    /// built from (`Game::script_primitive`): a reference a script moves, turns or
    /// rescales gets them built again at its new pose (#1091), one whose primitive a
    /// script adds or resizes (AddPrimitive, SetPrimitiveBound) with its new bounds (#7547).
    shapes: HashMap<FormId, (Pose, ScriptPrim, Vec<TriggerShape>)>,
    /// Scripts with a trigger block, by SCPT.
    has_blocks: HashMap<FormId, bool>,
    /// Scripts with an OnHit / OnHitWith block, by SCPT (#3662).
    has_hit_blocks: HashMap<FormId, bool>,
    /// Actor references (ACHR, ACRE) placed in each cell, once listed.
    actors_by_cell: HashMap<FormId, Vec<FormId>>,
    /// (trigger, actor) pairs touching after the last frame.
    pub inside: BTreeSet<(FormId, FormId)>,
    /// (trigger, actor) pairs that were inside when the trigger's cell unloaded, the
    /// player's left out: still inside as far as the scripts know, judged again when the
    /// cell loads (module notes, "Away").
    pub away: BTreeSet<(FormId, FormId)>,
    /// A save from before the away pairs were kept was loaded: once the first frame's
    /// triggers have run, actors a lost Leave left undressed are dressed
    /// (`fnv_game::Game::rewear_script_stripped`, #8724).
    pub rewear_pending: bool,
    /// Of the candidates' volumes, those from Gas Trap-layer phantoms: the gas clouds
    /// shots, blasts and guns fired inside set off (`crate::gas_traps`, #2687). Built
    /// and dropped with [`Triggers::shapes`].
    gas: HashMap<FormId, Vec<TriggerShape>>,
    /// Scripted non-actor references in loaded cells checked for a Projectile Zone primitive
    /// (`XPRM` with `XTRI 23`, `fnv_phys::layers::PROJECTILE_ZONE`) (#3662): `Zone` holds
    /// the decoded primitive kind and world-space volume at its last pose, `NotZone` records
    /// that the reference is not on layer 23 keyed by reference alone so pose changes never
    /// re-decode its record. Pruned when cells unload.
    projectile_zones: HashMap<FormId, ProjectileZoneEntry>,
    /// A co-op guest's game: its story triggers are held ([`Triggers::held_for_guest`]).
    guest: bool,
    /// This game has been a co-op guest's (`Game::coop_guest` set) since it joined.
    was_guest: bool,
    /// Candidates whose volumes come from their model's trigger shapes (traps: bear
    /// traps, tripwires, pressure plates), not from a placed primitive.
    from_model: std::collections::HashSet<FormId>,
    /// Number of `XPRM` decodes performed for `projectile_zones` (test aid).
    #[cfg(test)]
    projectile_zone_decodes: u64,
    /// OnTriggerLeave runs so far (test aid, the counterpart of [`Triggers::entered`]).
    #[cfg(test)]
    left: u64,
}

/// Cached Projectile Zone (`XTRI 23`) lookup state for a scripted non-actor reference (#3662).
enum ProjectileZoneEntry {
    /// Reference is not on layer 23 (no `XPRM`, other layer, or unsupported primitive kind);
    /// keyed by reference so pose changes never re-decode its record.
    NotZone,
    /// Reference has a layer-23 primitive; keeps the decoded record primitive kind so pose
    /// or script-bound updates rebuild the world-space volume without re-decoding `XPRM`.
    Zone {
        record_kind: TriggerKind,
        pose: Pose,
        shape: TriggerShape,
    },
}

impl ProjectileZoneEntry {
    fn shape(&self) -> Option<&TriggerShape> {
        match self {
            Self::NotZone => None,
            Self::Zone { shape, .. } => Some(shape),
        }
    }
}

impl Triggers {
    /// Whether this frame's story triggers are held because this game is a co-op guest's
    /// (`fnv_game::Game::coop_guest`). The host's world runs the world's scripts: its
    /// stand-in for the guest is in the host's world there. Held are the placed volumes
    /// (XPRM primitives, the level designers' story triggers); a trap's trigger from its
    /// model still fires here for the guest's own player only, so a guest who steps on a
    /// bear trap is hit [design]; the guest's NPCs follow the host's and fire nothing. A
    /// guest's own copy of a trigger running for its own player locked every control at
    /// Old World Blues' slide show (`DisablePlayerControls` with no quest check, and the
    /// EnablePlayerControls that ends it only comes from the quest the guest's game never
    /// runs) and killed the guest's own Jed at Honest Hearts' ambush, which then showed
    /// "Honest Hearts can't be accessed" [observed: buckallobill, in game, NVForever
    /// co-op]. Nothing is entered, run or left while held, and what was inside is
    /// forgotten, so a game that stops being a guest enters what it stands in afresh (as
    /// after a load).
    ///
    /// `joining`: the host welcomed this game as a guest (`crate::save::KeepSolo`). The
    /// game is flagged a guest only once its own game was kept (`crate::save::SoloBase`),
    /// a moment after the host's world moved its player: before, its player entered its
    /// own copy of a story trigger on that first frame [observed: buckallobill, in game,
    /// NVForever co-op, two windows]. So it is held from the welcome until the flag first
    /// comes, and after that by the flag alone (a game that leaves the host's world runs
    /// its triggers again). Outside co-op both are false and nothing is held.
    pub fn held_for_guest(&mut self, guest: bool, joining: bool) -> bool {
        self.was_guest |= guest;
        let guest = guest || (joining && !self.was_guest);
        if guest != self.guest {
            self.guest = guest;
            if guest {
                bevy::log::info!("script: triggers held: a co-op guest's world is the host's, whose game runs them ({} inside forgotten)", self.inside.len());
            } else {
                bevy::log::info!("script: triggers run again: no longer a co-op guest");
            }
            self.inside.clear();
            self.away.clear();
        }
        guest
    }

    /// Every trigger volume built so far, at the pose it was built at (the collision
    /// view draws them, `crate::collision_view`).
    pub fn volumes(&self) -> impl Iterator<Item = &TriggerShape> {
        self.shapes.values().flat_map(|(_, _, v)| v.iter()).chain(self.projectile_zones.values().filter_map(ProjectileZoneEntry::shape))
    }

    /// A trigger reference's volumes, once built.
    pub fn shapes_of(&self, r: FormId) -> Option<&[TriggerShape]> {
        self.shapes.get(&r).map(|(_, _, v)| v.as_slice())
    }

    /// The gas clouds' volumes built so far, by reference (`crate::gas_traps`); a
    /// reference disabled since is still listed: the caller asks whether it is present.
    pub fn gas_volumes(&self) -> impl Iterator<Item = (FormId, &TriggerShape)> {
        self.gas.iter().flat_map(|(r, v)| v.iter().map(move |s| (*r, s)))
    }

    /// The Projectile Zone (`XTRI 23`) primitive volumes built so far, by reference
    /// (#3662); a reference disabled since is still listed: the caller checks
    /// `Game::present` and `loaded_cells`.
    pub fn projectile_zone_volumes(&self) -> impl Iterator<Item = (FormId, &TriggerShape)> {
        self.projectile_zones.iter().filter_map(|(r, e)| e.shape().map(|s| (*r, s)))
    }

    /// Drop cached Projectile Zone entries whose references are no longer in any loaded
    /// cell (when cells unload or a reference moves to an unloaded cell) (#3662).
    pub(crate) fn prune_unloaded_projectile_zones(&mut self, game: &fnv_game::Game) {
        self.projectile_zones.retain(|r, _| game.cell_of(*r).is_some_and(|c| game.loaded_cells.contains(&c)));
    }
}

const TRIGGER_BLOCKS: [u16; 3] = [event::ON_TRIGGER_ENTER, event::ON_TRIGGER, event::ON_TRIGGER_LEAVE];
const HIT_BLOCKS: [u16; 2] = [event::ON_HIT, event::ON_HIT_WITH];

fn is_actor(sig: &[u8; 4]) -> bool {
    sig == b"ACHR" || sig == b"ACRE"
}

/// A reference's pose as its trigger volumes take it: position, rotation (the reference's
/// angles) and scale.
type Pose = ([f32; 3], [f32; 3], f32);
/// A reference's primitive as the scripts left it (`Game::script_primitive`): whether a
/// sphere, and its half extents; `None` when no script gave or changed one.
type ScriptPrim = Option<(bool, [f32; 3])>;

/// `r`'s pose now: its state's position and rotation (else its placement's) and its
/// scale as GetScale reads it (SetScale's, else the placement's).
fn pose_of(rt: &Runtime, r: FormId) -> Option<Pose> {
    let placed = rt.game.world.placed.get(r)?;
    let (pos, rot) = rt.game.world.peek(r).map_or((placed.pos, placed.rot), |s| (s.pos, s.rot));
    Some((pos, rot, fnv_game::functions::scale_of(&rt.game, r) as f32))
}

/// Where a candidate's volumes come from, once looked up.
enum Lookup {
    /// Its volumes, at its pose when read.
    Shapes(Vec<TriggerShape>),
    /// Its model's trigger volumes, at this pose (position, rotation, scale), once the
    /// model has been read.
    Model(String, [f32; 3], [f32; 9], f32, Pose),
}

/// The trigger volumes of a placed reference at its current pose: its primitive (XPRM),
/// else the Trigger-layer phantoms of its model.
fn lookup(play: &PlayWorld, rt: &Runtime, r: FormId, pose: Pose) -> Lookup {
    let Some(placed) = rt.game.world.placed.get(r) else { return Lookup::Shapes(Vec::new()) };
    let (pos, rot, scale) = pose;
    let rot = ref_rotation(rot);
    // AddPrimitive's and SetPrimitiveBound's (`fnv_extender::nvse_jip14`) before the record's.
    if let Some((sphere, b)) = rt.game.script_primitive(r) {
        let kind = if sphere { TriggerKind::Sphere { radius: b[0].abs() } } else { TriggerKind::Box { half_extents: b.map(f32::abs) } };
        return Lookup::Shapes(vec![TriggerShape { pos, rot, scale, kind }]);
    }
    if let Some(p) = fnv_phys::primitive::primitive(play.lo, play.schema, r.0) {
        let kind = match p.kind {
            fnv_phys::primitive::PrimitiveKind::Box => TriggerKind::Box { half_extents: p.bounds.map(f32::abs) },
            fnv_phys::primitive::PrimitiveKind::Sphere => TriggerKind::Sphere { radius: p.bounds[0].abs() },
            _ => return Lookup::Shapes(Vec::new()),
        };
        return Lookup::Shapes(vec![TriggerShape { pos, rot, scale, kind }]);
    }
    match fnv_world::placed::base_object(play.lo, play.schema, placed.base.0).and_then(|b| b.world_model_path()) {
        Some(path) => Lookup::Model(path, pos, rot, scale, pose),
        None => Lookup::Shapes(Vec::new()),
    }
}

/// Each trigger object of a model at the reference's pose: the bounds of its shape in
/// the model, centred where they are, turned and scaled with the reference; a box, or a
/// sphere for a sphere shape (the gas clouds', #2687).
pub fn model_shapes(objects: &[fnv_collide::CollisionObject], pos: [f32; 3], rot: [f32; 9], scale: f32) -> Vec<TriggerShape> {
    objects
        .iter()
        .filter_map(|o| {
            let b = o.root_bounds();
            if !b.is_valid() {
                return None;
            }
            let c = b.center().map(|v| v * scale);
            let rc = [rot[0] * c[0] + rot[1] * c[1] + rot[2] * c[2], rot[3] * c[0] + rot[4] * c[1] + rot[5] * c[2], rot[6] * c[0] + rot[7] * c[1] + rot[8] * c[2]];
            let half = b.extent().map(|v| v / 2.0);
            let kind = match *o.shape {
                fnv_collide::Shape::Sphere { .. } => TriggerKind::Sphere { radius: half[0].min(half[1]).min(half[2]) },
                _ => TriggerKind::Box { half_extents: half },
            };
            Some(TriggerShape { pos: [pos[0] + rc[0], pos[1] + rc[1], pos[2] + rc[2]], rot, scale, kind })
        })
        .collect()
}

/// The actors that can fire triggers now, with their capsules: the player (its physics
/// capsule, `player`) and the present, living NPCs and creatures of the loaded cells.
fn actors(rt: &mut Runtime, phys: &PhysState, player: Capsule) -> Vec<(FormId, Capsule)> {
    let placed = rt.game.world.placed;
    let mut ids: BTreeSet<FormId> = BTreeSet::new();
    for c in &rt.game.loaded_cells {
        let list = rt.triggers.actors_by_cell.entry(*c).or_insert_with(|| {
            placed.by_cell.get(c).map_or_else(Vec::new, |v| v.iter().copied().filter(|r| placed.get(*r).is_some_and(|p| is_actor(&p.sig))).collect())
        });
        ids.extend(list.iter().copied());
    }
    let g = &rt.game;
    // Actors standing in these cells now who were placed elsewhere: walked in, or moved in
    // by a script, whether or not they have a script of their own (`Game::moved` lists only
    // those that do: #9861).
    let mut here = Vec::new();
    for &c in &g.loaded_cells {
        g.world.changed_in_cell(c, &mut here);
    }
    ids.extend(here.into_iter().filter(|r| placed.get(*r).is_some_and(|p| is_actor(&p.sig))));
    let npc = CharacterParams::default();
    let mut out = vec![(FormId::PLAYER_REF, player)];
    for r in ids {
        if !g.present(r) || g.extra.get(&r).is_some_and(|e| e.dead) || !g.cell_of(r).is_some_and(|c| g.loaded_cells.contains(&c)) {
            continue;
        }
        let Some(p) = placed.get(r) else { continue };
        // The live feet of its physics body, as the player's capsule; else its state's
        // position. Sized by its scale now, SetScale's included (#1091).
        let feet = phys.npcs.get(&r.0).map(|b| b.ch.feet).unwrap_or_else(|| g.world.peek(r).map_or(p.pos, |s| s.pos));
        let k = (fnv_game::functions::scale_of(g, r) as f32).max(0.0);
        out.push((r, Capsule { feet, radius: npc.radius * k, height: npc.height * k }));
    }
    out.extend(coop_players(rt));
    out
}

/// The other players' actors of a co-op host's world with their capsules: present, living
/// and in the loaded cells. They set off only the perk triggers admitted by
/// [`for_this_actor`].
fn coop_players(rt: &Runtime) -> Vec<(FormId, Capsule)> {
    let g = &rt.game;
    let npc = CharacterParams::default();
    g.coop_actors
        .keys()
        .copied()
        .filter(|&r| {
            g.present(r)
                && !g.extra.get(&r).is_some_and(|e| e.dead)
                && g.cell_of(r).is_some_and(|c| g.loaded_cells.contains(&c))
        })
        .filter_map(|r| {
            let feet = g.world.peek(r)?.pos;
            Some((r, Capsule { feet, radius: npc.radius, height: npc.height }))
        })
        .collect()
}

/// Whether actor `a` setting off trigger `t` is a thing that happens: every actor but
/// another player's does; another player's actor sets off only triggers that ask the
/// player's perks (`fnv_game::Game::coop_perk_trigger`) and none else, so random
/// encounters, traps, and story triggers keep their existing behavior and do not fire
/// twice or for the wrong player.
fn for_this_actor(g: &fnv_game::Game, t: FormId, a: FormId) -> bool {
    !g.is_coop_actor(a) || g.coop_perk_trigger(t)
}

/// Decode a reference's Projectile Zone primitive (`XPRM` with `XTRI == PROJECTILE_ZONE`
/// (23)) from the load order (#3662) [documented: xEdit names layer 23 Projectile Zone;
/// GECK wiki Creating Primitives: the Projectile flag is "Used for triggers which can be
/// activated by a projectile"; hypothesis: XTRI 23 stores that flag]. Non-layer-23 or
/// unsupported primitives return `None`.
fn projectile_zone_record_kind(play: &PlayWorld, r: FormId) -> Option<TriggerKind> {
    let p = fnv_phys::primitive::primitive(play.lo, play.schema, r.0)?;
    if p.layer != Some(u32::from(fnv_phys::layers::PROJECTILE_ZONE)) {
        return None;
    }
    match p.kind {
        fnv_phys::primitive::PrimitiveKind::Box => Some(TriggerKind::Box { half_extents: p.bounds.map(f32::abs) }),
        fnv_phys::primitive::PrimitiveKind::Sphere => Some(TriggerKind::Sphere { radius: p.bounds[0].abs() }),
        _ => None,
    }
}

/// Script-overridden primitive bounds (`AddPrimitive` / `SetPrimitiveBound`), if any.
fn script_primitive_kind(game: &fnv_game::Game, r: FormId) -> Option<TriggerKind> {
    game.script_primitive(r).map(|(sphere, b)| {
        if sphere {
            TriggerKind::Sphere { radius: b[0].abs() }
        } else {
            TriggerKind::Box { half_extents: b.map(f32::abs) }
        }
    })
}

/// The Projectile Zone (`XTRI 23`) volumes that shots can cross now: present and in a
/// loaded cell (#3662). Call with the world in the runtime (`crate::script::with_world`).
pub fn projectile_zones(rt: &Runtime) -> Vec<(FormId, TriggerShape)> {
    let g = &rt.game;
    rt.triggers
        .projectile_zone_volumes()
        .filter(|(r, _)| g.present(*r) && g.cell_of(*r).is_some_and(|c| g.loaded_cells.contains(&c)))
        .map(|(r, s)| (r, *s))
        .collect()
}

/// The Projectile Zone volumes crossed by shot segment `from`–`to`, ordered nearest to
/// `from` along the shot direction (ties broken by `FormId`), each at most once (#3662).
pub fn crossed_projectile_zones(vols: &[(FormId, TriggerShape)], from: [f32; 3], to: [f32; 3]) -> Vec<FormId> {
    let d = [to[0] - from[0], to[1] - from[1], to[2] - from[2]];
    let mut hits: Vec<(FormId, f32)> = vols
        .iter()
        .filter(|(_, s)| s.crossed_by(from, to))
        .map(|(r, s)| {
            let v = [s.pos[0] - from[0], s.pos[1] - from[1], s.pos[2] - from[2]];
            (*r, v[0] * d[0] + v[1] * d[1] + v[2] * d[2])
        })
        .collect();
    hits.sort_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.0.0.cmp(&b.0.0)));
    let mut out = Vec::with_capacity(hits.len());
    for (r, _) in hits {
        if !out.contains(&r) {
            out.push(r);
        }
    }
    out
}

/// Test the actors against the triggers of the loaded cells and run the blocks. `player`
/// is the player's capsule; `None` when the player has no position yet: the volumes are
/// looked up but nobody enters or leaves. `assets`: the archives a model not read yet
/// is read from (none: such a model has no volumes).
/// Loose objects (dynamic bodies of references) in a trap's trigger volumes from its model
/// (pressure plates, tripwires, bear traps; not the gas clouds, nor the placed primitives,
/// the level designers' story triggers): (trigger, object) pairs, from the volumes built
/// by the last [`update`] [hypothesis, #9035: a trap's plate is pressed by what falls on
/// it. TTW's Jury Street grocery sets its second plate (0x0A0CC323,
/// `TrapGenericPressurePlateSCRIPT`, whose OnTriggerEnter turns away only creatures with
/// base flag 5, a Light Step perk and the owner) beside drums its swing trap knocks over;
/// drums carried there and dropped did not set it off].
pub fn objects_on_traps(t: &Triggers, game: &fnv_game::Game, phys: &mut PhysState) -> Vec<(FormId, FormId)> {
    if t.guest {
        return Vec::new();
    }
    let traps: Vec<(FormId, TriggerShape)> = t
        .shapes
        .iter()
        .filter(|(r, _)| t.from_model.contains(r) && !t.gas.contains_key(r) && game.present(**r))
        .flat_map(|(r, (_, _, v))| v.iter().map(move |s| (*r, *s)))
        .collect();
    if traps.is_empty() {
        return Vec::new();
    }
    let filter = fnv_phys::world::Filter { no_actors: true, only_dynamic: true, ..Default::default() };
    let q = phys.world.queries();
    let mut out = Vec::new();
    for (trap, s) in traps {
        let k = s.scale_or_one();
        let shape = match s.kind {
            TriggerKind::Box { half_extents: h } => fnv_collide::Shape::Box { half_extents: h.map(|v| v * k) },
            TriggerKind::Sphere { radius } => fnv_collide::Shape::Sphere { radius: radius * k },
        };
        let at = fnv_collide::Iso { translation: s.pos, rotation: s.rot };
        for o in q.overlap(&shape, &at, &filter).unwrap_or_default() {
            if let fnv_phys::world::Owner::Ref { form_id, .. } = o {
                let r = FormId(form_id);
                if r != trap && !out.contains(&(trap, r)) {
                    out.push((trap, r));
                }
            }
        }
    }
    out
}

pub fn update(rt: &mut Runtime, play: &PlayWorld, phys: &PhysState, assets: Option<&nvf_assets::GameData>, player: Option<Capsule>, joining: bool, objects: &[(FormId, FormId)]) {
    rt.game.player.live_capsule = player.map(|c| [c.radius, c.height]);
    let guest = rt.triggers.held_for_guest(rt.game.coop_guest, joining);
    let data = rt.game.data;
    let mut candidates: Vec<FormId> = Vec::new();
    let mut hit_candidates: Vec<FormId> = Vec::new();
    for c in &rt.game.loaded_cells {
        for &r in data.scripted_by_cell.get(c).map_or(&[][..], |v| v.as_slice()) {
            let Some(placed) = rt.game.world.placed.get(r) else { continue };
            let Some(script) = data.script_of_base(placed.base) else { continue };
            let has = *rt.triggers.has_blocks.entry(script).or_insert_with(|| data.script(script).is_some_and(|u| TRIGGER_BLOCKS.iter().any(|&b| u.has_block(b))));
            if has {
                candidates.push(r);
            }
            // Only non-actor references (`REFR`) can carry `XPRM` primitives; skip
            // `ACHR`/`ACRE` up front so moving scripted actors are never probed (#3662).
            if !is_actor(&placed.sig) {
                let has_hit = *rt.triggers.has_hit_blocks.entry(script).or_insert_with(|| data.script(script).is_some_and(|u| HIT_BLOCKS.iter().any(|&b| u.has_block(b))));
                if has_hit {
                    hit_candidates.push(r);
                }
            }
        }
    }
    let mut shapes = Vec::new();
    for r in candidates {
        if !rt.game.present(r) {
            continue;
        }
        let Some(pose) = pose_of(rt, r) else { continue };
        let prim = rt.game.script_primitive(r);
        // Moved, turned or rescaled since its volumes were built: build them again.
        if rt.triggers.shapes.get(&r).is_some_and(|(at, _, _)| *at != pose) {
            rt.triggers.shapes.remove(&r);
            rt.triggers.gas.remove(&r);
            bevy::log::info!("script: trigger {} moved: its volumes follow", rt.game.data.name(r));
        }
        // A script added or resized its primitive (AddPrimitive, SetPrimitiveBound) while
        // it stood still: the new volume from this frame on [documented: SetPrimitiveBound
        // changes the bound, AddPrimitive gives a trigger volume (docs/spec-notes/
        // jip-last-14.md §2); design: the next update after the call, #7547].
        if rt.triggers.shapes.get(&r).is_some_and(|(_, was, _)| *was != prim) {
            rt.triggers.shapes.remove(&r);
            rt.triggers.gas.remove(&r);
            bevy::log::info!("script: trigger {} changed its primitive: its volume follows", rt.game.data.name(r));
        }
        if guest && !rt.triggers.from_model.contains(&r) && rt.triggers.shapes.contains_key(&r) {
            continue;
        }
        if !rt.triggers.shapes.contains_key(&r) {
            match lookup(play, rt, r, pose) {
                Lookup::Shapes(s) => {
                    rt.triggers.from_model.remove(&r);
                    rt.triggers.shapes.insert(r, (pose, prim, s));
                    if guest {
                        continue;
                    }
                }
                // The model's trigger volumes, read now when the cell loader has not read
                // the model yet: a trigger's volumes are known the first frame it is
                // looked at, before its script's GameMode runs, however slow the loader
                // (#2571, #7900). It used to wait for the loader, its script held for up
                // to two seconds, and then ran with no volumes: an actor standing in it
                // got no OnTriggerEnter.
                Lookup::Model(path, pos, rot, scale, at) => {
                    let objects = phys.model_triggers_now(assets, &path);
                    let s = model_shapes(&objects, pos, rot, scale);
                    if !s.is_empty() {
                        bevy::log::info!("script: trigger {} has {} trigger volume(s) in its model", rt.game.data.name(r), s.len());
                    }
                    rt.triggers.from_model.insert(r);
                    let gas: Vec<_> = objects.iter().filter(|o| o.layer == fnv_phys::layers::GAS_TRAP).cloned().collect();
                    let gas = model_shapes(&gas, pos, rot, scale);
                    if !gas.is_empty() {
                        bevy::log::info!("script: {} has {} gas volume(s) in its model", rt.game.data.name(r), gas.len());
                        rt.triggers.gas.insert(r, gas);
                    }
                    rt.triggers.shapes.insert(r, (at, prim, s));
                }
            }
        }
        shapes.extend(rt.triggers.shapes[&r].2.iter().map(|s| (r, *s)));
    }
    rt.triggers.prune_unloaded_projectile_zones(&rt.game);
    for r in hit_candidates {
        if !rt.game.present(r) {
            continue;
        }
        let Some(pose) = pose_of(rt, r) else { continue };
        match rt.triggers.projectile_zones.get_mut(&r) {
            Some(ProjectileZoneEntry::NotZone) => {}
            Some(ProjectileZoneEntry::Zone { record_kind, pose: at, shape }) => {
                let kind = script_primitive_kind(&rt.game, r).unwrap_or(*record_kind);
                if *at != pose || shape.kind != kind {
                    *at = pose;
                    *shape = TriggerShape { pos: pose.0, rot: ref_rotation(pose.1), scale: pose.2, kind };
                }
            }
            None => {
                #[cfg(test)]
                {
                    rt.triggers.projectile_zone_decodes += 1;
                }
                let entry = match projectile_zone_record_kind(play, r) {
                    Some(record_kind) => {
                        bevy::log::info!("script: {} has a Projectile Zone primitive (XTRI 23)", rt.game.data.name(r));
                        let kind = script_primitive_kind(&rt.game, r).unwrap_or(record_kind);
                        let shape = TriggerShape { pos: pose.0, rot: ref_rotation(pose.1), scale: pose.2, kind };
                        ProjectileZoneEntry::Zone { record_kind, pose, shape }
                    }
                    None => ProjectileZoneEntry::NotZone,
                };
                rt.triggers.projectile_zones.insert(r, entry);
            }
        }
    }
    let Some(player) = player else { return };
    let mut now = BTreeSet::new();
    if !shapes.is_empty() {
        // A co-op guest's game: only its own player, in the traps' volumes (above).
        let who = if guest { vec![(FormId::PLAYER_REF, player)] } else { actors(rt, phys, player) };
        for (a, cap) in who {
            for (t, s) in &shapes {
                if s.touches(&cap) && for_this_actor(&rt.game, *t, a) {
                    now.insert((*t, a));
                }
            }
        }
        // Loose objects on the traps' plates ([`objects_on_traps`]).
        if !guest {
            now.extend(objects.iter().copied().filter(|(t, o)| rt.triggers.from_model.contains(t) && rt.game.present(*o)));
        }
    }
    // The pairs kept while their trigger's cell was out of reach: those whose cell is
    // loaded again come back now (below: a Leave, then an Enter for one still touching);
    // the rest still count as inside, so their trigger's cell staying away keeps them.
    let back = returning(&mut rt.triggers.away, |t| trigger_cell_loaded(&rt.game, t));
    let before: BTreeSet<(FormId, FormId)> = rt.triggers.inside.union(&rt.triggers.away).copied().collect();
    let ch = trigger_changes(&before, &now);
    let g = &mut rt.game;
    let who = |g: &fnv_game::Game, a: FormId| if a == FormId::PLAYER_REF { "player".to_string() } else { g.data.name(a) };
    // Each one back gets its OnTriggerLeave first, run with the package it has now, then
    // OnTriggerEnter with the others entering (in `ch.entered`: it was not in `before`)
    // if it still touches the volume [observed: o46a, a Paladin of Hidden Valley dressed
    // again still standing in the dormitory's box once its sleep package ended while the
    // cell was away; o43g, the original enters again after a load; module notes, "Away"].
    // A trigger disabled or deleted meanwhile is left without one.
    for &(t, a) in &back {
        if !g.present(t) {
            continue;
        }
        #[cfg(test)]
        {
            rt.triggers.left += 1;
        }
        bevy::log::info!("script: {} left trigger {}: its cell is loaded again", who(g, a), g.data.name(t));
        g.ref_event(t, event::ON_TRIGGER_LEAVE, Some(Value::Ref(a.0)), Some(a));
    }
    rt.triggers.entered += ch.entered.len() as u64;
    for &(t, a) in &ch.entered {
        bevy::log::info!("script: {} entered trigger {}", who(g, a), g.data.name(t));
        g.ref_event(t, event::ON_TRIGGER_ENTER, Some(Value::Ref(a.0)), Some(a));
    }
    // Each trigger's OnTrigger is its script's run for this frame, once however many
    // actors are inside (`Game::trigger_frame`: GetSecondsPassed counts from it).
    // Co-op: the player's runs wait while a conversation is open that the world runs on
    // behind (`Game::trigger_waits_for_talk`, #6807).
    let inside: Vec<(FormId, FormId)> = ch.inside.iter().copied().filter(|&(t, a)| a != FormId::PLAYER_REF || !g.trigger_waits_for_talk(t)).collect();
    let running: BTreeSet<FormId> = inside.iter().map(|&(t, _)| t).collect();
    for &t in &running {
        g.trigger_frame(t);
    }
    // The runs for the second and later actors inside one trigger come 0 s after its
    // first (`Game::trigger_again`, issue #2455).
    let mut ran = BTreeSet::new();
    for &(t, a) in &inside {
        if !ran.insert(t) {
            g.trigger_again(t);
        }
        g.ref_event(t, event::ON_TRIGGER, Some(Value::Ref(a.0)), Some(a));
    }
    let mut away = BTreeSet::new();
    for &(t, a) in &ch.left {
        let loaded = trigger_cell_loaded(g, t);
        let present = g.present(t);
        if leave_reported(a, present, loaded) {
            #[cfg(test)]
            {
                rt.triggers.left += 1;
            }
            bevy::log::info!("script: {} left trigger {}", who(g, a), g.data.name(t));
            g.ref_event(t, event::ON_TRIGGER_LEAVE, Some(Value::Ref(a.0)), Some(a));
        } else if kept_away(a, present, loaded) {
            if !rt.triggers.away.contains(&(t, a)) {
                bevy::log::info!("script: {} kept inside trigger {} while its cell is not loaded", who(g, a), g.data.name(t));
            }
            away.insert((t, a));
        }
    }
    rt.triggers.inside = now;
    rt.triggers.away = away;
    if std::mem::take(&mut rt.triggers.rewear_pending) {
        let inside: BTreeSet<FormId> = rt.triggers.inside.iter().chain(&rt.triggers.away).map(|&(_, a)| a).collect();
        for (actor, item) in rt.game.rewear_script_stripped(&inside) {
            bevy::log::info!(
                "script: {} wears {} again: a save from before triggers kept who was inside left it taken off (#8724)",
                rt.game.data.name(actor),
                rt.game.data.name(item)
            );
        }
    }
}

/// The (trigger, actor) pairs inside, kept with the save (module notes, #7353).
pub const SAVE_HOOK: crate::save::SaveHook = crate::save::SaveHook {
    key: "triggers_inside",
    save: |w| {
        let rt = w.get_resource::<crate::script::ScriptState>()?.rt.as_ref()?;
        Some(occupancy_to_save(&rt.triggers.inside, &rt.triggers.away))
    },
    load: |w, v| {
        let (inside, away) = occupancy_from_save(v);
        if let Some(rt) = w.get_resource_mut::<crate::script::ScriptState>().and_then(|s| s.into_inner().rt.as_mut()) {
            // The away pairs came with #8724: a save without them may hold an actor whose
            // Leave was lost ([`loading`] asked for the repair; a save with them needs none).
            rt.triggers.rewear_pending = away.is_none();
            rt.triggers.inside = inside;
            rt.triggers.away = away.unwrap_or_default();
            bevy::log::info!(
                "script: {} actor(s) inside triggers put back from the save, {} more in triggers of cells not loaded",
                rt.triggers.inside.len(),
                rt.triggers.away.len()
            );
        }
    },
    // Trigger and actor references by FormID: moved to the current load order, a pair
    // with either one's plugin gone dropped.
    remap: Some(|v, r| {
        let pairs = |a: &mut Vec<serde_json::Value>| {
            *a = a
                .iter()
                .filter_map(|p| {
                    let p = p.as_array()?;
                    let t = r.map(p.first()?.as_u64()? as u32)?;
                    let x = r.map(p.get(1)?.as_u64()? as u32)?;
                    Some(serde_json::json!([t, x]))
                })
                .collect();
        };
        match v {
            serde_json::Value::Array(a) => pairs(a),
            serde_json::Value::Object(o) => {
                for k in ["inside", "away"] {
                    if let Some(a) = o.get_mut(k).and_then(|a| a.as_array_mut()) {
                        pairs(a);
                    }
                }
            }
            _ => {}
        }
    }),
};

/// A save is about to be put back (before its [`SAVE_HOOK`] part, if it has one): nobody
/// is inside or away yet, and a save with no part at all (older than #7353) is repaired
/// as one without the away pairs is ([`Triggers::rewear_pending`]).
pub fn loading(w: &mut bevy::prelude::World) {
    if let Some(rt) = w.get_resource_mut::<crate::script::ScriptState>().and_then(|s| s.into_inner().rt.as_mut()) {
        rt.triggers.inside.clear();
        rt.triggers.away.clear();
        rt.triggers.rewear_pending = true;
    }
}

/// The save's part: `{"inside": [[trigger, actor], …], "away": […]}`. Before #8724 it
/// was the inside pairs alone, as an array, which [`occupancy_from_save`] still reads.
fn occupancy_to_save(inside: &BTreeSet<(FormId, FormId)>, away: &BTreeSet<(FormId, FormId)>) -> serde_json::Value {
    serde_json::json!({ "inside": inside_to_save(inside), "away": inside_to_save(away) })
}

/// The inside pairs of a save's part and its away pairs; `None` for the away pairs of a
/// save made before they were kept (the part is an array).
#[allow(clippy::type_complexity)]
fn occupancy_from_save(v: &serde_json::Value) -> (BTreeSet<(FormId, FormId)>, Option<BTreeSet<(FormId, FormId)>>) {
    let pairs = |v: Option<&serde_json::Value>| -> Option<BTreeSet<(FormId, FormId)>> {
        let p: Vec<[u32; 2]> = serde_json::from_value(v?.clone()).ok()?;
        Some(inside_from_save(&p))
    };
    match v {
        serde_json::Value::Object(o) => (pairs(o.get("inside")).unwrap_or_default(), Some(pairs(o.get("away")).unwrap_or_default())),
        _ => (pairs(Some(v)).unwrap_or_default(), None),
    }
}

fn inside_to_save(inside: &BTreeSet<(FormId, FormId)>) -> Vec<[u32; 2]> {
    inside.iter().map(|&(t, a)| [t.0, a.0]).collect()
}

fn inside_from_save(pairs: &[[u32; 2]]) -> BTreeSet<(FormId, FormId)> {
    pairs.iter().map(|&[t, a]| (FormId(t), FormId(a))).collect()
}

/// Whether trigger `t`'s cell is one of the loaded cells.
fn trigger_cell_loaded(g: &fnv_game::Game, t: FormId) -> bool {
    g.cell_of(t).is_some_and(|c| g.loaded_cells.contains(&c))
}

/// Takes out of `away` the pairs whose trigger's cell `loaded` says is back, and returns
/// them: each is left with an OnTriggerLeave and, if still touching, entered again on
/// this frame (module notes, "Away"); the pairs still away stay kept.
fn returning(away: &mut BTreeSet<(FormId, FormId)>, loaded: impl Fn(FormId) -> bool) -> Vec<(FormId, FormId)> {
    let back: Vec<_> = away.iter().copied().filter(|&(t, _)| loaded(t)).collect();
    for p in &back {
        away.remove(p);
    }
    back
}

/// Whether `actor` leaving trigger `t` runs its OnTriggerLeave (module notes): not when
/// the trigger was disabled or deleted (`present` false); when the trigger's cell is no
/// longer loaded, only for the player, who is the one that went away (#2449).
fn leave_reported(actor: FormId, present: bool, loaded: bool) -> bool {
    present && (loaded || actor == FormId::PLAYER_REF)
}

/// Whether `actor`, no longer touching trigger `t`, is kept as inside it
/// ([`Triggers::away`]): the trigger is still there but its cell is not loaded, and the
/// actor is not the player (who left it with a Leave, [`leave_reported`]).
fn kept_away(actor: FormId, present: bool, loaded: bool) -> bool {
    present && !loaded && actor != FormId::PLAYER_REF
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A co-op guest's game runs no trigger blocks: held while a guest, with
    /// what was inside forgotten, and run again once it is not.
    #[test]
    fn a_guests_triggers_are_held() {
        let mut t = Triggers::default();
        t.inside.insert((FormId(0x0300_326F), FormId::PLAYER_REF));
        assert!(!t.held_for_guest(false, false));
        assert_eq!(t.inside.len(), 1, "solo: as before");
        // Welcomed, not flagged a guest yet: held already.
        assert!(t.held_for_guest(false, true));
        assert!(t.inside.is_empty(), "forgotten: no Leave runs for them");
        t.inside.insert((FormId(0x0200_A7CC), FormId::PLAYER_REF));
        assert!(t.held_for_guest(true, true));
        // Left the host's world: the welcome stays, the flag goes, triggers run again.
        assert!(!t.held_for_guest(false, true));
        assert!(t.inside.is_empty(), "entered afresh after");
    }

    /// #7353: who was inside is put back from a save, so the first frame after a load
    /// enters no one already inside and lets out one that moved off.
    #[test]
    fn occupancy_put_back_from_a_save_enters_no_one_twice() {
        let (field, player, npc) = (FormId(0x0015_A378), FormId::PLAYER_REF, FormId(0x0010_0001));
        let saved = BTreeSet::from([(field, player), (field, npc)]);
        let back = inside_from_save(&inside_to_save(&saved));
        assert_eq!(back, saved);
        let now = BTreeSet::from([(field, player)]);
        let ch = trigger_changes(&back, &now);
        assert!(ch.entered.is_empty(), "no second Enter: {:?}", ch.entered);
        assert_eq!(ch.left, vec![(field, npc)]);
        // Without the save's pairs, the load entered the player again (the bug).
        assert_eq!(trigger_changes(&BTreeSet::new(), &now).entered, vec![(field, player)]);
    }

    /// #2449: the player fast-travelling out of the Boomers' artillery field (its cell
    /// unloads) leaves the trigger with an OnTriggerLeave, so the script counts the
    /// player out; an NPC left behind in an unloaded cell is still inside; a disabled
    /// trigger reports no leave.
    #[test]
    fn the_player_leaves_a_trigger_whose_cell_unloads() {
        let npc = FormId(0x0010_0000);
        assert!(leave_reported(FormId::PLAYER_REF, true, true));
        assert!(leave_reported(npc, true, true));
        assert!(leave_reported(FormId::PLAYER_REF, true, false), "the player went away: the leave runs");
        assert!(!leave_reported(npc, true, false), "an NPC in an unloaded cell stays inside");
        assert!(!leave_reported(FormId::PLAYER_REF, false, true), "a disabled trigger reports none");
        assert!(!leave_reported(FormId::PLAYER_REF, false, false));
    }

    /// #8724, #9127: an NPC inside a trigger whose cell unloads is kept as inside; when
    /// the cell is loaded again every kept one leaves it (its OnTriggerLeave, run with
    /// the package it has by then) and one still touching is entered again after it
    /// (o46a, o43g). The player is not kept (it left with a Leave), nor anyone in a
    /// trigger that was disabled.
    #[test]
    fn an_npc_in_a_trigger_whose_cell_unloads_leaves_and_reenters_when_the_cell_is_back() {
        let (dorm, gone, stays) = (FormId(0x000E_297E), FormId(0x000E_2975), FormId(0x000E_2979));
        let (elsewhere, far) = (FormId(0x0001_0000), FormId(0x0001_0001));
        assert!(kept_away(gone, true, false));
        assert!(!kept_away(gone, true, true), "its cell loaded: it left, with a Leave");
        assert!(!kept_away(gone, false, false), "a disabled trigger keeps no one");
        assert!(!kept_away(FormId::PLAYER_REF, true, false), "the player left it with a Leave");
        for (present, loaded) in [(true, true), (true, false), (false, true), (false, false)] {
            assert!(!(leave_reported(gone, present, loaded) && kept_away(gone, present, loaded)), "never both");
        }
        // The cell unloads with both inside: nobody touches anything, both are kept.
        let inside = BTreeSet::from([(dorm, gone), (dorm, stays)]);
        let ch = trigger_changes(&inside, &BTreeSet::new());
        let mut away: BTreeSet<_> = ch.left.iter().copied().filter(|&(_, a)| kept_away(a, true, false)).collect();
        assert_eq!(away, inside);
        // Another trigger's cell stays away: its pair is kept as it is.
        away.insert((elsewhere, far));
        // The dormitory's cell is back; one walked out meanwhile, the other still stands in it.
        let back = returning(&mut away, |t| t == dorm);
        assert_eq!(back, vec![(dorm, gone), (dorm, stays)], "both are back: both leave, with their Leave");
        assert_eq!(away, BTreeSet::from([(elsewhere, far)]), "the pair of the cell still away is kept");
        let now = BTreeSet::from([(dorm, stays)]);
        let ch = trigger_changes(&away, &now);
        assert_eq!(ch.entered, vec![(dorm, stays)], "the one still touching is entered again after its Leave");
        assert_eq!(ch.left, vec![(elsewhere, far)], "the one still away is judged as before");
        assert!(kept_away(far, true, false), "and stays kept");
        // Until #9127: the pairs counted as inside, so the one still there got neither.
        let ch = trigger_changes(&inside, &now);
        assert!(ch.entered.is_empty());
        assert_eq!(ch.left, vec![(dorm, gone)]);
    }

    /// The save's part holds both sets; the part of a save from before #8724 (the inside
    /// pairs as an array) still reads, with no away pairs: the sign to repair it.
    #[test]
    fn the_saves_part_keeps_the_away_pairs_and_reads_the_old_form() {
        let (dorm, a, b) = (FormId(0x000E_297E), FormId(0x000E_2975), FormId(0x000E_2979));
        let inside = BTreeSet::from([(dorm, a)]);
        let away = BTreeSet::from([(dorm, b)]);
        let v = occupancy_to_save(&inside, &away);
        assert_eq!(occupancy_from_save(&v), (inside.clone(), Some(away)));
        let old = serde_json::json!(inside_to_save(&inside));
        assert_eq!(occupancy_from_save(&old), (inside, None));
        assert_eq!(occupancy_from_save(&serde_json::json!({})), (BTreeSet::new(), Some(BTreeSet::new())));
        // Moved to another load order: both sets' FormIDs go through the remap.
        // Moved to another load order (a plugin now loads first): both sets' FormIDs go
        // through the remap, in the new form and the old.
        let entry = |name: &str| fnv_save::PluginEntry { name: name.into(), size: 0 };
        let order = fnv_save::PluginRemap::new(&[entry("Game.esm")], &[entry("First.esm"), entry("Game.esm")]);
        let up = |f: FormId| FormId(f.0 | 0x0100_0000);
        let remap = SAVE_HOOK.remap.unwrap();
        let mut v = occupancy_to_save(&BTreeSet::from([(dorm, a)]), &BTreeSet::from([(dorm, b)]));
        remap(&mut v, &order);
        assert_eq!(occupancy_from_save(&v), (BTreeSet::from([(up(dorm), up(a))]), Some(BTreeSet::from([(up(dorm), up(b))]))));
        let mut old = serde_json::json!([[dorm.0, a.0]]);
        remap(&mut old, &order);
        assert_eq!(occupancy_from_save(&old), (BTreeSet::from([(up(dorm), up(a))]), None));
    }

    mod projectile_zone_cache_tests {
        use super::*;
        use crate::script::{with_world, ScriptState};
        use crate::sim::SimState;
        use fnv_esm::raw::{write_subrecords, Subrecord};
        use fnv_sim::{SimConfig, World};

        const CELL_A: FormId = FormId(0xA00);
        const CELL_B: FormId = FormId(0xA01);
        const SCPT_HIT: FormId = FormId(0xA10);
        const SCPT_HIT_WITH: FormId = FormId(0xA11);
        const ACTI_BASE: FormId = FormId(0xA20);
        const NPC_BASE: FormId = FormId(0xA21);
        const CREA_BASE: FormId = FormId(0xA22);
        const ZONE_REF: FormId = FormId(0xA30);
        const OTHER_LAYER_REF: FormId = FormId(0xA31);
        const PLAIN_REFR: FormId = FormId(0xA32);
        const NPC_REF: FormId = FormId(0xA33);
        const CREA_REF: FormId = FormId(0xA34);
        const SCPT_TRIG: FormId = FormId(0xA12);
        const ACTI_TRIG_BASE: FormId = FormId(0xA23);
        /// A plain scripted trigger (OnTriggerEnter, an `XPRM` box of half extents 50,
        /// no `XTRI`) far from the other references, for #7547.
        const TRIG_REF: FormId = FormId(0xA35);
        const TRIG_AT: [f32; 3] = [1000.0, -1000.0, 0.0];
        const NO_SCRIPT_BASE: FormId = FormId(0xA24);
        /// An NPC without a script, placed in [`CELL_B`], which is not loaded (#9861).
        const NO_SCRIPT_REF: FormId = FormId(0xA36);

        fn sub(sig: &[u8; 4], data: Vec<u8>) -> Subrecord {
            Subrecord { sig: *sig, data, extended: false }
        }
        fn z(s: &str) -> Vec<u8> {
            [s.as_bytes(), &[0]].concat()
        }
        fn record(sig: &[u8; 4], flags: u32, fid: u32, subs: &[Subrecord]) -> Vec<u8> {
            let payload = write_subrecords(subs);
            [&sig[..], &(payload.len() as u32).to_le_bytes(), &flags.to_le_bytes(), &fid.to_le_bytes(), &[0; 4], &15u16.to_le_bytes(), &[0; 2], &payload].concat()
        }
        fn grup(label: [u8; 4], gtype: i32, body: &[u8]) -> Vec<u8> {
            [&b"GRUP"[..], &((24 + body.len()) as u32).to_le_bytes(), &label, &gtype.to_le_bytes(), &[0; 8], body].concat()
        }
        fn scpt_event(id: FormId, edid: &str, ev: u16) -> Vec<u8> {
            let st = |op: u16, body: &[u8]| [op.to_le_bytes().to_vec(), (body.len() as u16).to_le_bytes().to_vec(), body.to_vec()].concat();
            let end = st(0x11, &[]);
            let mut scda = st(0x1D, &[]);
            scda.extend(st(0x10, &[ev.to_le_bytes().to_vec(), (end.len() as u32).to_le_bytes().to_vec()].concat()));
            scda.extend(end);
            let mut schr = vec![0u8; 4];
            schr.extend(0u32.to_le_bytes());
            schr.extend((scda.len() as u32).to_le_bytes());
            schr.extend(0u32.to_le_bytes());
            schr.extend(0u16.to_le_bytes());
            schr.extend(1u16.to_le_bytes());
            record(b"SCPT", 0, id.0, &[sub(b"EDID", z(edid)), sub(b"SCHR", schr), sub(b"SCDA", scda)])
        }
        fn xprm_box(half: [f32; 3]) -> Subrecord {
            let mut d: Vec<u8> = half.into_iter().flat_map(f32::to_le_bytes).collect();
            d.extend([0.0f32, 1.0, 0.0, 0.35].into_iter().flat_map(f32::to_le_bytes));
            d.extend(1u32.to_le_bytes());
            sub(b"XPRM", d)
        }
        fn placed_rec(sig: &[u8; 4], id: FormId, edid: &str, base: FormId, pos: [f32; 3], half: Option<[f32; 3]>, xtri: Option<u32>) -> Vec<u8> {
            let mut subs = vec![sub(b"EDID", z(edid)), sub(b"NAME", base.0.to_le_bytes().to_vec())];
            if let Some(h) = half {
                subs.push(xprm_box(h));
            }
            if let Some(layer) = xtri {
                subs.push(sub(b"XTRI", layer.to_le_bytes().to_vec()));
            }
            let data: Vec<u8> = pos.into_iter().chain([0.0; 3]).flat_map(f32::to_le_bytes).collect();
            subs.push(sub(b"DATA", data));
            record(sig, 0, id.0, &subs)
        }
        fn cell_entry(id: FormId, edid: &str, refs: &[u8]) -> Vec<u8> {
            let rec = record(b"CELL", 0, id.0, &[sub(b"EDID", z(edid)), sub(b"DATA", vec![1])]);
            if refs.is_empty() {
                return rec;
            }
            let temp = grup(id.0.to_le_bytes(), 9, refs);
            let children = grup(id.0.to_le_bytes(), 6, &temp);
            [rec, children].concat()
        }

        fn build_harness() -> (ScriptState, SimState, PlayWorld, PhysState) {
            let header = record(b"TES4", 1, 0, &[sub(b"HEDR", [1.34f32.to_le_bytes(), 0u32.to_le_bytes(), 0x1000u32.to_le_bytes()].concat())]);
            let player = record(b"NPC_", 0, FormId::PLAYER_BASE.0, &[sub(b"EDID", z("Player")), sub(b"DATA", [100i32.to_le_bytes().to_vec(), vec![5; 7]].concat())]);
            let npc = record(
                b"NPC_",
                0,
                NPC_BASE.0,
                &[sub(b"EDID", z("ScriptedNpc")), sub(b"SCRI", SCPT_HIT.0.to_le_bytes().to_vec()), sub(b"DATA", [100i32.to_le_bytes().to_vec(), vec![5; 7]].concat())],
            );
            let no_script = record(b"NPC_", 0, NO_SCRIPT_BASE.0, &[sub(b"EDID", z("NoScriptNpc")), sub(b"DATA", [100i32.to_le_bytes().to_vec(), vec![5; 7]].concat())]);
            let cell_b_refs = placed_rec(b"ACHR", NO_SCRIPT_REF, "NoScriptRef", NO_SCRIPT_BASE, [0.0; 3], None, None);
            let crea = record(b"CREA", 0, CREA_BASE.0, &[sub(b"EDID", z("ScriptedCrea")), sub(b"SCRI", SCPT_HIT_WITH.0.to_le_bytes().to_vec())]);
            let acti = [
                record(b"ACTI", 0, ACTI_BASE.0, &[sub(b"EDID", z("ScriptedActi")), sub(b"SCRI", SCPT_HIT.0.to_le_bytes().to_vec())]),
                record(b"ACTI", 0, ACTI_TRIG_BASE.0, &[sub(b"EDID", z("TriggerActi")), sub(b"SCRI", SCPT_TRIG.0.to_le_bytes().to_vec())]),
            ]
            .concat();
            let scpts = [
                scpt_event(SCPT_HIT, "HitScript", event::ON_HIT),
                scpt_event(SCPT_HIT_WITH, "HitWithScript", event::ON_HIT_WITH),
                scpt_event(SCPT_TRIG, "TriggerScript", event::ON_TRIGGER_ENTER),
            ]
            .concat();
            let cell_a_refs = [
                placed_rec(b"REFR", ZONE_REF, "ZoneRef", ACTI_BASE, [0.0, 200.0, 64.0], Some([50.0, 50.0, 50.0]), Some(23)),
                placed_rec(b"REFR", OTHER_LAYER_REF, "OtherLayerRef", ACTI_BASE, [100.0, 200.0, 64.0], Some([50.0, 50.0, 50.0]), Some(22)),
                placed_rec(b"REFR", PLAIN_REFR, "PlainRefr", ACTI_BASE, [200.0, 200.0, 64.0], None, None),
                placed_rec(b"ACHR", NPC_REF, "NpcRef", NPC_BASE, [300.0, 200.0, 64.0], None, None),
                placed_rec(b"ACRE", CREA_REF, "CreaRef", CREA_BASE, [400.0, 200.0, 64.0], None, None),
                placed_rec(b"REFR", TRIG_REF, "TriggerRef", ACTI_TRIG_BASE, TRIG_AT, Some([50.0, 50.0, 50.0]), None),
            ]
            .concat();
            let cells_inner = [cell_entry(CELL_A, "CacheCellA", &cell_a_refs), cell_entry(CELL_B, "CacheCellB", &cell_b_refs)].concat();
            let cell_top = grup(*b"CELL", 0, &grup(0i32.to_le_bytes(), 2, &grup(0i32.to_le_bytes(), 3, &cells_inner)));
            let raw = [
                header,
                grup(*b"NPC_", 0, &[player, npc, no_script].concat()),
                grup(*b"CREA", 0, &crea),
                grup(*b"SCPT", 0, &scpts),
                grup(*b"ACTI", 0, &acti),
                cell_top,
            ]
            .concat();
            let plugin = fnv_esm::Plugin::parse(&raw, "ProjZoneCacheTest.esm".into()).unwrap();
            let plugins = Box::leak(vec![plugin].into_boxed_slice());
            let mut state = ScriptState::over_plugins(plugins);
            let (forms, refs) = {
                let game = &state.rt.as_ref().unwrap().game;
                (game.world.forms, game.world.placed)
            };
            let lo = Box::leak(Box::new(fnv_esm::LoadOrder::new(plugins).unwrap()));
            let schema = Box::leak(Box::new(fnv_esm::Schema::load_dir(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/fnv")).unwrap()));
            let mut sim = SimState { forms, refs, world: World::new(forms, refs, SimConfig::default()) };
            let play = PlayWorld(crate::PlayData {
                lo,
                schema,
                index: Box::leak(Box::default()),
                world: 0,
                interior: Some(CELL_A.0),
                eye: [0.0, 0.0, 64.0],
                heading_deg: 0.0,
                pitch_deg: 0.0,
                auto_walk: 0.0,
                start_at_cell_spot: false,
                packages: false,
            });
            let phys = PhysState::default();
            with_world(state.rt.as_mut().unwrap(), &mut sim, |rt| {
                rt.game.world.get(FormId::PLAYER_REF).unwrap().cell = Some(CELL_A);
                rt.game.player_entered(Some(CELL_A));
            });
            (state, sim, play, phys)
        }

        /// #3662 / PR #4101: moving scripted actors (`ACHR`/`ACRE`) and moving non-layer-23
        /// `REFR`s must not re-decode `XPRM` on pose change.
        #[test]
        fn moving_actors_and_non_layer23_refs_do_not_redecode_projectile_zones() {
            let (mut state, mut sim, play, phys) = build_harness();
            let rt = state.rt.as_mut().unwrap();
            // Control: `scripted_by_cell` genuinely includes both actors and non-actor REFRs.
            let cell_scripted = &rt.game.data.scripted_by_cell[&CELL_A];
            assert!(cell_scripted.contains(&NPC_REF), "control: scripted ACHR is in scripted_by_cell");
            assert!(cell_scripted.contains(&CREA_REF), "control: scripted ACRE is in scripted_by_cell");
            assert!(cell_scripted.contains(&OTHER_LAYER_REF));
            assert!(cell_scripted.contains(&PLAIN_REFR));

            with_world(rt, &mut sim, |rt| update(rt, &play, &phys, None, None, false, &[]));
            assert_eq!(rt.triggers.projectile_zone_decodes, 3, "only the 3 non-actor REFRs decode XPRM once; ACHR/ACRE are skipped");
            assert!(!rt.triggers.projectile_zones.contains_key(&NPC_REF), "ACHR is skipped");
            assert!(!rt.triggers.projectile_zones.contains_key(&CREA_REF), "ACRE is skipped");
            assert!(matches!(rt.triggers.projectile_zones.get(&OTHER_LAYER_REF), Some(ProjectileZoneEntry::NotZone)));
            assert!(matches!(rt.triggers.projectile_zones.get(&PLAIN_REFR), Some(ProjectileZoneEntry::NotZone)));

            // Move every actor and non-layer-23 REFR across several frames: zero extra decodes.
            for step in 1..=4 {
                let dx = step as f32 * 25.0;
                for (r, base_x) in [(NPC_REF, 300.0), (CREA_REF, 400.0), (OTHER_LAYER_REF, 100.0), (PLAIN_REFR, 200.0)] {
                    let s = sim.world.get(r).unwrap();
                    s.pos = [base_x + dx, 200.0 + dx, 64.0];
                    s.rot = [0.0, 0.0, step as f32 * 0.25];
                }
                with_world(rt, &mut sim, |rt| update(rt, &play, &phys, None, None, false, &[]));
            }
            assert_eq!(rt.triggers.projectile_zone_decodes, 3, "pose changes on actors and non-layer-23 REFRs must not re-decode XPRM");
        }

        /// #9861: an NPC without a script, placed in a cell that is not loaded, enters a
        /// trigger where it stands now, once, and leaves it when it is gone from there.
        #[test]
        fn an_npc_without_a_script_that_came_from_another_cell_enters_a_trigger() {
            let (mut state, mut sim, play, phys) = build_harness();
            let rt = state.rt.as_mut().unwrap();
            let far = Capsule { feet: [0.0, 5000.0, 0.0], radius: 22.0, height: 128.0 };
            let pair = (TRIG_REF, NO_SCRIPT_REF);
            with_world(rt, &mut sim, |rt| update(rt, &play, &phys, None, Some(far), false, &[]));
            assert!(!rt.triggers.inside.contains(&pair), "still in its own cell");
            with_world(rt, &mut sim, |rt| rt.game.set_actor_place(NO_SCRIPT_REF, Some(CELL_A), TRIG_AT, 0.0).unwrap());
            assert!(!rt.game.moved.contains(&NO_SCRIPT_REF), "control: only scripted references are listed as moved");
            let before = rt.triggers.entered;
            for _ in 0..3 {
                with_world(rt, &mut sim, |rt| update(rt, &play, &phys, None, Some(far), false, &[]));
                assert!(rt.triggers.inside.contains(&pair));
            }
            assert_eq!(rt.triggers.entered, before + 1, "entered once");
            with_world(rt, &mut sim, |rt| rt.game.set_actor_place(NO_SCRIPT_REF, Some(CELL_B), [0.0; 3], 0.0).unwrap());
            with_world(rt, &mut sim, |rt| update(rt, &play, &phys, None, Some(far), false, &[]));
            assert!(!rt.triggers.inside.contains(&pair));
            assert_eq!(rt.triggers.left, 1);
        }

        /// #9861: one already standing in a trigger as its cell loads (a save of the radio
        /// ranger at the gate) enters it on the first frame, once; a disabled one does not,
        /// and an actor both placed in the cell and with a state there is listed once.
        #[test]
        fn an_npc_without_a_script_standing_in_a_trigger_as_its_cell_loads_enters_it() {
            let far = Capsule { feet: [0.0, 5000.0, 0.0], radius: 22.0, height: 128.0 };
            let pair = (TRIG_REF, NO_SCRIPT_REF);
            for disabled in [false, true] {
                let (mut state, mut sim, play, phys) = build_harness();
                let rt = state.rt.as_mut().unwrap();
                with_world(rt, &mut sim, |rt| {
                    rt.game.set_actor_place(NO_SCRIPT_REF, Some(CELL_A), TRIG_AT, 0.0).unwrap();
                    rt.game.set_actor_place(NPC_REF, Some(CELL_A), TRIG_AT, 0.0).unwrap();
                    if disabled {
                        rt.game.world.set_enabled(NO_SCRIPT_REF, false).unwrap();
                    }
                    let listed = actors(rt, &phys, far);
                    assert_eq!(listed.iter().filter(|(a, _)| *a == NPC_REF).count(), 1, "placed there and with a state there: once");
                });
                let before = rt.triggers.entered;
                for _ in 0..3 {
                    with_world(rt, &mut sim, |rt| update(rt, &play, &phys, None, Some(far), false, &[]));
                    assert_eq!(rt.triggers.inside.contains(&pair), !disabled);
                }
                assert_eq!(rt.triggers.entered, before + if disabled { 1 } else { 2 }, "each present one entered once");
            }
        }

        /// A co-op guest's stand-in counts for a trigger only while living: a downed one
        /// (`extra.dead`) lying inside a perk trigger does not set it off on the host, as
        /// `actors` skips any dead actor.
        #[test]
        fn a_downed_coop_stand_in_does_not_set_off_triggers() {
            let (mut state, mut sim, _play, _phys) = build_harness();
            let rt = state.rt.as_mut().unwrap();
            with_world(rt, &mut sim, |rt| {
                rt.game.coop_actors.insert(NPC_REF, "Guest".into());
                let ids = |rt: &Runtime| coop_players(rt).into_iter().map(|(r, _)| r).collect::<Vec<_>>();
                assert_eq!(ids(rt), vec![NPC_REF], "a living stand-in in a loaded cell counts");
                rt.game.extra.entry(NPC_REF).or_default().dead = true;
                assert!(ids(rt).is_empty(), "a downed stand-in does not");
                rt.game.extra.entry(NPC_REF).or_default().dead = false;
                assert_eq!(ids(rt), vec![NPC_REF], "up again: counts again");
            });
        }

        /// `for_this_actor` admits a co-op guest's stand-in only for perk triggers, not
        /// non-perk triggers, while still admitting the host player and regular NPCs.
        #[test]
        fn a_coop_stand_in_is_admitted_only_for_perk_triggers() {
            let (mut state, mut sim, _play, _phys) = build_harness();
            let rt = state.rt.as_mut().unwrap();
            with_world(rt, &mut sim, |rt| {
                rt.game.coop_actors.insert(NPC_REF, "Guest".into());
                assert!(!for_this_actor(&rt.game, PLAIN_REFR, NPC_REF), "a guest stand-in is not admitted to non-perk triggers");
                assert!(for_this_actor(&rt.game, PLAIN_REFR, FormId::PLAYER_REF), "the host player is still admitted");
                assert!(for_this_actor(&rt.game, PLAIN_REFR, CREA_REF), "non-coop actors are still admitted");
            });
        }

        /// #3662 / PR #4101: moving a layer-23 Projectile Zone updates its world-space
        /// volume without re-decoding `XPRM`.
        #[test]
        fn moving_layer23_projectile_zone_updates_pose_without_redecoding() {
            let (mut state, mut sim, play, phys) = build_harness();
            let rt = state.rt.as_mut().unwrap();
            with_world(rt, &mut sim, |rt| update(rt, &play, &phys, None, None, false, &[]));
            assert_eq!(rt.triggers.projectile_zone_decodes, 3);

            let vols = with_world(rt, &mut sim, |rt| projectile_zones(rt));
            assert_eq!(crossed_projectile_zones(&vols, [0.0, 0.0, 64.0], [0.0, 400.0, 64.0]), vec![ZONE_REF]);
            assert!(crossed_projectile_zones(&vols, [600.0, 0.0, 64.0], [600.0, 400.0, 64.0]).is_empty());

            // Move the layer-23 zone to X = 600 and run update again.
            sim.world.get(ZONE_REF).unwrap().pos = [600.0, 200.0, 64.0];
            with_world(rt, &mut sim, |rt| update(rt, &play, &phys, None, None, false, &[]));
            assert_eq!(rt.triggers.projectile_zone_decodes, 3, "moving a cached layer-23 zone updates pose in place without re-decoding XPRM");

            let vols = with_world(rt, &mut sim, |rt| projectile_zones(rt));
            assert!(crossed_projectile_zones(&vols, [0.0, 0.0, 64.0], [0.0, 400.0, 64.0]).is_empty(), "old position no longer crossed");
            assert_eq!(crossed_projectile_zones(&vols, [600.0, 0.0, 64.0], [600.0, 400.0, 64.0]), vec![ZONE_REF], "new position is crossed");
        }

        /// #3662 / PR #4101: unloading a cell prunes its `Triggers::projectile_zones`
        /// entries (both `Zone` and `NotZone`), and re-entering re-discovers them cleanly.
        #[test]
        fn unloading_cell_prunes_projectile_zones_cache() {
            let (mut state, mut sim, play, phys) = build_harness();
            let rt = state.rt.as_mut().unwrap();
            with_world(rt, &mut sim, |rt| update(rt, &play, &phys, None, None, false, &[]));
            assert_eq!(rt.triggers.projectile_zones.len(), 3, "Zone + 2 NotZone entries cached for loaded CELL_A");

            // Unload CELL_A by moving the player into CELL_B; pruning removes all CELL_A entries.
            with_world(rt, &mut sim, |rt| {
                rt.game.world.get(FormId::PLAYER_REF).unwrap().cell = Some(CELL_B);
                rt.game.player_entered(Some(CELL_B));
                rt.triggers.prune_unloaded_projectile_zones(&rt.game);
            });
            assert!(rt.triggers.projectile_zones.is_empty(), "unloading CELL_A must prune all cached projectile_zones entries");

            // Also verify `update()` prunes if `loaded_cells` changed without a direct prune call.
            with_world(rt, &mut sim, |rt| {
                rt.game.world.get(FormId::PLAYER_REF).unwrap().cell = Some(CELL_A);
                rt.game.player_entered(Some(CELL_A));
                update(rt, &play, &phys, None, None, false, &[]);
            });
            assert_eq!(rt.triggers.projectile_zones.len(), 3, "re-entering CELL_A re-populates cache");

            with_world(rt, &mut sim, |rt| {
                rt.game.world.get(FormId::PLAYER_REF).unwrap().cell = Some(CELL_B);
                rt.game.player_entered(Some(CELL_B));
                update(rt, &play, &phys, None, None, false, &[]);
            });
            assert!(rt.triggers.projectile_zones.is_empty(), "update() prunes unloaded cell entries");
        }

        /// The player standing still, its feet 120 units east of the trigger's centre:
        /// outside its 50-unit box, inside once the box reaches 200 on X.
        fn still_player() -> Capsule {
            Capsule { feet: [TRIG_AT[0] + 120.0, TRIG_AT[1], TRIG_AT[2]], radius: 20.0, height: 128.0 }
        }

        /// One update with the player still: the frame's (entered, left) counts.
        fn frame(rt: &mut Runtime, sim: &mut SimState, play: &PlayWorld, phys: &PhysState) -> (u64, u64) {
            let (e, l) = (rt.triggers.entered, rt.triggers.left);
            with_world(rt, sim, |rt| update(rt, play, phys, None, Some(still_player()), false, &[]));
            (rt.triggers.entered - e, rt.triggers.left - l)
        }

        /// The trigger's script calls `name` (`SetPrimitiveBound X 200`, …) through the
        /// script engine, as a script on it would: the value it returns.
        fn on_trigger(rt: &mut Runtime, sim: &mut SimState, call: &str) -> f64 {
            let ctx = fnv_game::game::RunCtx { self_ref: Some(TRIG_REF), ..Default::default() };
            let v = with_world(rt, sim, |rt| rt.game.run_query(&format!("Begin Function {{ }}\nSetFunctionValue ({call})\nEnd\n"), ctx)).unwrap_or_else(|e| panic!("{call}: {e}"));
            match v {
                fnv_script::vm::XVal::Num(x) => x,
                v => panic!("{call}: {v:?}"),
            }
        }

        fn half_x(rt: &Runtime) -> f32 {
            match rt.triggers.shapes_of(TRIG_REF).expect("the trigger's volumes are built") {
                [TriggerShape { kind: TriggerKind::Box { half_extents }, .. }] => half_extents[0],
                v => panic!("one box expected: {v:?}"),
            }
        }

        /// #7547: SetPrimitiveBound on a trigger that does not move, with a player who does
        /// not move either, changes the volume the next update tests (the spec note:
        /// "the setter changes a trigger's volume from the next frame",
        /// docs/spec-notes/jip-last-14.md §2): one enter after it grows over the player,
        /// one leave after it shrinks back, none on the frames between.
        #[test]
        fn set_primitive_bound_on_a_still_trigger_enters_and_leaves_without_movement() {
            let (mut state, mut sim, play, phys) = build_harness();
            let rt = state.rt.as_mut().unwrap();
            // Warm the cache: the player stands outside the record's box, frame after frame.
            for _ in 0..3 {
                assert_eq!(frame(rt, &mut sim, &play, &phys), (0, 0), "outside the 50-unit box");
            }
            assert_eq!(rt.game.player.live_capsule, Some([20.0, 128.0]));
            assert!(!rt.triggers.inside.contains(&(TRIG_REF, FormId::PLAYER_REF)));
            assert_eq!(half_x(rt), 50.0, "the cached volume is the record's");
            assert_eq!(on_trigger(rt, &mut sim, "GetPrimitiveBound X"), 50.0, "the getter reads the record's bound");

            // Grow X over the player; nobody moves.
            assert_eq!(on_trigger(rt, &mut sim, "SetPrimitiveBound X 200"), 200.0);
            assert_eq!(on_trigger(rt, &mut sim, "GetPrimitiveBound X"), 200.0, "the getter reads the new bound at once");
            assert_eq!(frame(rt, &mut sim, &play, &phys), (1, 0), "the next update enters the grown volume");
            assert!(rt.triggers.inside.contains(&(TRIG_REF, FormId::PLAYER_REF)));
            assert_eq!(half_x(rt), 200.0, "the cached volume follows the bound");
            // The cached volume is the one a fresh lookup builds.
            let fresh = with_world(rt, &mut sim, |rt| {
                let pose = pose_of(rt, TRIG_REF).unwrap();
                match lookup(&play, rt, TRIG_REF, pose) {
                    Lookup::Shapes(s) => s,
                    Lookup::Model(..) => panic!("a primitive, not a model"),
                }
            });
            assert_eq!(rt.triggers.shapes_of(TRIG_REF).unwrap(), fresh.as_slice(), "cache = fresh lookup");
            for _ in 0..3 {
                assert_eq!(frame(rt, &mut sim, &play, &phys), (0, 0), "no repeated enter on unchanged frames");
            }

            // Shrink it back; nobody moves.
            assert_eq!(on_trigger(rt, &mut sim, "SetPrimitiveBound X 50"), 50.0);
            assert_eq!(on_trigger(rt, &mut sim, "GetPrimitiveBound X"), 50.0);
            assert_eq!(frame(rt, &mut sim, &play, &phys), (0, 1), "the next update leaves the shrunk volume");
            assert!(!rt.triggers.inside.contains(&(TRIG_REF, FormId::PLAYER_REF)));
            assert_eq!(half_x(rt), 50.0);
            for _ in 0..3 {
                assert_eq!(frame(rt, &mut sim, &play, &phys), (0, 0), "no repeated leave on unchanged frames");
            }
        }

        /// #9127 (o46): an NPC inside the trigger is kept when the trigger's cell unloads
        /// (no Leave, no Enter); when the cell is back it leaves with its Leave, and is
        /// entered again on the same frame when it still stands in the volume, or not
        /// when it was moved out while the cell was away.
        #[test]
        fn a_kept_npc_leaves_and_enters_again_when_the_triggers_cell_is_back() {
            let (mut state, mut sim, play, phys) = build_harness();
            let rt = state.rt.as_mut().unwrap();
            let go = |rt: &mut Runtime, sim: &mut SimState, cell: FormId| {
                with_world(rt, sim, |rt| {
                    rt.game.world.get(FormId::PLAYER_REF).unwrap().cell = Some(cell);
                    rt.game.player_entered(Some(cell));
                });
            };
            sim.world.get(NPC_REF).unwrap().pos = TRIG_AT;
            assert_eq!(frame(rt, &mut sim, &play, &phys), (1, 0), "the NPC enters");
            assert!(rt.triggers.inside.contains(&(TRIG_REF, NPC_REF)));
            assert_eq!(frame(rt, &mut sim, &play, &phys), (0, 0));

            // The player goes to the other cell: the NPC is kept, no Leave.
            go(rt, &mut sim, CELL_B);
            assert_eq!(frame(rt, &mut sim, &play, &phys), (0, 0), "kept as inside, no Leave");
            assert!(rt.triggers.away.contains(&(TRIG_REF, NPC_REF)));
            assert_eq!(frame(rt, &mut sim, &play, &phys), (0, 0), "and kept while the cell is away");

            // Back, the NPC still in the box: a Leave, then an Enter, both on this frame.
            go(rt, &mut sim, CELL_A);
            assert_eq!(frame(rt, &mut sim, &play, &phys), (1, 1), "left and entered again");
            assert!(rt.triggers.away.is_empty());
            assert!(rt.triggers.inside.contains(&(TRIG_REF, NPC_REF)));
            assert_eq!(frame(rt, &mut sim, &play, &phys), (0, 0), "once");

            // Away again; the NPC is moved out meanwhile: back, a Leave and no Enter.
            go(rt, &mut sim, CELL_B);
            assert_eq!(frame(rt, &mut sim, &play, &phys), (0, 0));
            sim.world.get(NPC_REF).unwrap().pos = [300.0, 200.0, 64.0];
            go(rt, &mut sim, CELL_A);
            assert_eq!(frame(rt, &mut sim, &play, &phys), (0, 1), "left, not entered");
            assert!(rt.triggers.away.is_empty() && !rt.triggers.inside.contains(&(TRIG_REF, NPC_REF)));
            assert_eq!(frame(rt, &mut sim, &play, &phys), (0, 0));
        }

        /// #7547 control: the same enter and leave when the box keeps its bounds and the
        /// trigger moves over the still player and back (#1091's path).
        #[test]
        fn moving_a_still_sized_trigger_over_the_player_enters_and_leaves() {
            let (mut state, mut sim, play, phys) = build_harness();
            let rt = state.rt.as_mut().unwrap();
            for _ in 0..3 {
                assert_eq!(frame(rt, &mut sim, &play, &phys), (0, 0));
            }
            sim.world.get(TRIG_REF).unwrap().pos = [TRIG_AT[0] + 120.0, TRIG_AT[1], TRIG_AT[2]];
            assert_eq!(frame(rt, &mut sim, &play, &phys), (1, 0), "moved over the player: one enter");
            assert_eq!(frame(rt, &mut sim, &play, &phys), (0, 0));
            sim.world.get(TRIG_REF).unwrap().pos = TRIG_AT;
            assert_eq!(frame(rt, &mut sim, &play, &phys), (0, 1), "moved back: one leave");
            assert_eq!(frame(rt, &mut sim, &play, &phys), (0, 0));
            assert_eq!(half_x(rt), 50.0, "the bounds never changed");
        }
    }
}
