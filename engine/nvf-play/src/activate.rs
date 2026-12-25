//! Part A (docs/design/layer4-play.md §4): crosshair, prompt, activation and keeping
//! render entities in line with the simulation.
//!
//! - `PlaySet::Activation` (while playing): find the target under the crosshair
//!   ([`pick`]: the collision ray, else references' render bounds), then E activates it
//!   through `fnv_sim::World::activate` and its outcome becomes messages
//!   ([`outcome`]): `RefChanged`, `TravelRequest` (travel behind a loading screen,
//!   `crate::loading`), `OpenContainer` or a placeholder line ([`HudMessage`]: logged,
//!   not drawn). The crosshair and the prompt under it are drawn by `crate::reticle`
//!   from [`Target`].
//! - A locked door or container without its key goes to the lockpicking menu
//!   (`crate::lockpick`), which opens or says why not.
//! - While a script has the player's controls off (`control::ControlLocks`,
//!   docs/spec-notes/controls.md §5): with movement off E does nothing.
//! - `PlaySet::Sync`: `RefVisual` entities are hidden while the simulation says their
//!   reference is not in the world, on `RefChanged` and when cells stream in.
//!
//! - E on something the player can hold (`crate::grab`): the activation waits for E to
//!   come up; held longer, the grab picks it up instead.
//!
//! Test aid: `NVF_PLAY_TEST_ACTIVATE=<seconds>[,<seconds>...]` presses E at those times
//! on the world aids' clock (`crate::pause::WorldAidClock`; unattended in-game checks).
//!
//! With Layer 5 scripts running, E goes through `script::activate_by_hand`: a target
//! whose script has an OnActivate block runs it instead of the default action (whose
//! effects then come from the script's own `Activate`, applied by `script.rs`).

pub mod outcome;
pub mod pick;
pub mod see_through;
pub mod touch;
#[cfg(test)]
pub(crate) mod tests;

use fnv_extender::traits::*;
use fnv_util::words::{tr, trf};
use crate::phys::PhysState;
use crate::player::Player;
use crate::sim::SimState;
use crate::visual_root_cache::VisualRootCache;
use crate::loading::TravelRequest;
use crate::{space, OpenContainer, PlaySet, PlayState, PlayWorld, RefChanged, RefVisual, Travel};
use bevy::prelude::*;
use fnv_phys::{layers, Filter, Owner};
use fnv_sim::forms::{BaseData, ItemKind};
use fnv_sim::world::Outcome;
use fnv_sim::FormId;
use outcome::{Action, Effect};
use pick::{Pick, RayHit, Source, REACH};
use std::collections::HashMap;

pub struct ActivatePlugin;

impl Plugin for ActivatePlugin {
    fn build(&self, app: &mut App) {
        crate::visual_root_cache::install(app);
        app.init_resource::<Target>()
            .init_resource::<CrosshairRayCache>()
            .init_resource::<touch::TouchActivation>()
            .init_resource::<HudMessage>()
            .init_resource::<ActivateNext>()
            .insert_resource(AutoActivate::from_env())
            .add_systems(Update, (shift_talks, find_target, crate::quick_loot::follow, activate).chain().in_set(PlaySet::Activation).before(crate::combat::CombatSteps).run_if(in_state(PlayState::Playing)))
            .add_systems(Update, sync_visuals.in_set(PlaySet::Sync));
    }
}

/// The reference under the crosshair, if it can be activated.
#[derive(Resource, Default, Debug)]
pub struct Target(pub Option<Targeted>);

/// Cached result of the long crosshair physics raycast (`RETICLE_REACH`) already cast by
/// [`find_target`] this frame, reused by `crate::hud_target::aim` (`AIM_RANGE`) when the
/// ray origin, direction, and frame match so we don't fire a duplicate 8192u raycast.
#[derive(Resource, Default, Clone, Copy, Debug)]
pub(crate) struct CrosshairRayCache {
    pub(crate) frame: Option<u32>,
    pub(crate) eye: [f32; 3],
    pub(crate) dir: [f32; 3],
    pub(crate) actor: Option<(u32, f32)>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Targeted {
    pub form_id: u32,
    pub name: String,
    pub action: Action,
    pub distance: f32,
    pub source: Source,
    /// Someone else owns it: taking from it, or opening its lock, is a crime
    /// (`crate::crime`); the prompt is drawn in the crime colour.
    pub crime: bool,
    /// A container to open, or a body to search, with nothing in it the menu would list:
    /// the prompt says "[Empty]" under the name ([`holds_nothing`]).
    pub empty: bool,
    /// Picked through this reference's see-through collision (cell bars, a fence: #3233,
    /// [`see_through`]): E only opens the conversation.
    pub through: Option<u32>,
}

impl Targeted {
    /// Whether the crosshair shows it: its prompt is drawn and the crosshair takes its
    /// "something to use" picture. Not for a living hostile actor ([`Action::Hostile`]),
    /// which stays the target only so that E does nothing and the HUD knows who is aimed
    /// at (issue #2536).
    pub fn prompted(&self) -> bool {
        self.action != Action::Hostile
    }
}

/// A reference to activate as the player would, as soon as play resumes, whatever is
/// under the crosshair: a lock just picked or forced (`crate::lockpick`; playtest list 5
/// item 64).
#[derive(Resource, Default, Debug)]
pub struct ActivateNext(pub Option<u32>);

/// The last placeholder line: what the engine has no message of the game's for (an
/// item picked up, a door opened, a kill, a key that does nothing yet). It is logged
/// and kept here for the tests, never drawn: the owner wants no such white text on
/// screen (list 5, items 43 and 50). A line the game itself shows goes to the corner
/// messages (`crate::corner_messages::CornerMessages`).
#[derive(Resource, Default)]
pub struct HudMessage {
    text: String,
}

impl HudMessage {
    /// Note a placeholder line (replacing the last one); it is logged, not drawn.
    pub fn show(&mut self, text: String) {
        debug!("placeholder line, not drawn: {text}");
        self.text = text;
    }

    pub fn text(&self) -> &str {
        &self.text
    }
}

// ---- targeting -------------------------------------------------------------------

/// Name and action of a reference the player can activate now: present in the
/// simulation and of an activatable type. Activators and furniture need a display name
/// (FULL) [hypothesis: unnamed activators are trigger volumes and markers the player is
/// not meant to use; not captured], or an Activation Prompt (XATO) of the reference or
/// the base: then the prompt is offered with no name under it [hypothesis: #2160, Hoover
/// Dam's nameless control panel must be usable; cells-refs.md §3]. So does a door, unless its reference has a teleport
/// destination (XTEL) or an Activation Prompt (XATO): a nameless door with neither gives
/// no prompt [hypothesis: #1598, Mick & Ralph's OffDoorHidden01; a nameless door the
/// player may need to go through, a travel door or one given a prompt, stays offered so
/// no quest is blocked; cells-refs.md §2]. A primitive is never offered (level-design.md
/// §4.1). Placed leveled items and explosives with no weapon to give are not offered.
pub fn describe(sim: &SimState, index: &fnv_world::WorldIndex, form_id: u32) -> Option<(String, Action)> {
    if !sim.present(form_id) {
        return None;
    }
    let id = FormId(form_id);
    let base = sim.world.activation_base(sim.base_of(form_id)?)?;
    let name = sim.name(base.id)?.to_string();
    let state = sim.world.peek(id);
    let placed = sim.refs.get(id);
    // The drinking contest's prop (`fnv_game::drink_table`, an Extra co-op game): the bottle
    // starts the contest ("Drink"), the bill under it is not offered. Made only with the
    // games on; a bar's piece with them off is disabled and never gets here.
    match fnv_game::drink_table::piece_of(id).map(|(_, p)| p) {
        Some(fnv_game::drink_table::Piece::Bottle) => return Some((name, Action::Drink)),
        Some(_) => return None,
        None => {}
    }
    // A primitive (XPRM) is a trigger volume or marker, not an object to use, whatever
    // name its activator has (docs/spec-notes/level-design.md §4.1).
    if placed.is_some_and(|p| p.primitive.is_some()) {
        return None;
    }
    // [design, #2538] Use the same applicable lock as activation, including a load
    // door's partner (`World::lock_of`, docs/spec-notes/cells-refs.md section 6).
    let lock = sim.world.lock_of(id).filter(|l| l.locked).map(|l| (l.level, l.key));
    let carried = |k: FormId| {
        sim.world.peek(FormId::PLAYER_REF).and_then(|p| p.inventory.as_ref()).is_some_and(|inv| inv.count(k) > 0)
    };
    let locked = |unlocked: Action| match lock {
        Some((_, Some(k))) if carried(k) => Action::Unlock,
        Some((level, _)) => Action::Locked { level },
        None => unlocked,
    };
    let action = match &base.data {
        // No prompt for a non-playable weapon; non-playable ammo shows one but cannot be
        // taken (`fnv_sim::World::activate`) [documented: GECK wiki "Unplayable Items"].
        BaseData::Item(it) if it.non_playable && it.kind == ItemKind::Weapon => return None,
        // Nor for a book that can't be taken (docs/spec-notes/skill-books.md §4).
        BaseData::Item(it) if it.cant_be_taken => return None,
        BaseData::Item(_) => Action::Take { count: state.map_or_else(|| sim.forms.placed_count(base.id, placed.and_then(|p| p.count)), |s| s.count) },
        BaseData::Container(_) => locked(Action::Open),
        // A door flagged Inaccessible (REFR header bit 8 [documented: GECK wiki
        // GetFormFlag]) leads nowhere the player may go (cells-refs.md §2).
        BaseData::Door(_) if placed.is_some_and(|p| p.flags & fnv_sim::refs::INACCESSIBLE != 0) => Action::Inaccessible,
        // A door without a name, leading nowhere and given no Activation Prompt, is not
        // for the player (above): no prompt.
        BaseData::Door(_)
            if base.name.as_deref().is_none_or(|n| n.trim().is_empty())
                && placed.is_none_or(|p| p.teleport.is_none() && p.prompt.is_none())
                && base.prompt.is_none() =>
        {
            return None
        }
        BaseData::Door(_) => locked(match placed.and_then(|p| p.teleport) {
            Some(tp) => Action::Travel { to: destination_name(sim, index, tp.door, tp.pos) },
            None if state.is_some_and(|s| s.open) => Action::Close,
            None => Action::Open,
        }),
        BaseData::Actor(_) => Action::Talk,
        BaseData::Activator if &base.sig == b"TERM" => Action::Access,
        // A nameless activator the level designer gave an Activation Prompt is for the
        // player: offered by its prompt alone, no name line (#2160: Hoover Dam's control
        // panel, VHDMainControlPanel1REF, a talking activator with no FULL and the XATO
        // "Activate", where the override chip goes).
        BaseData::Activator | BaseData::Furniture if base.name.is_none() => {
            placed.and_then(|p| p.prompt.as_ref()).or(base.prompt.as_ref())?;
            return Some((String::new(), Action::Activate));
        }
        BaseData::Activator | BaseData::Furniture => Action::Activate,
        BaseData::LeveledItem(_) | BaseData::Projectile { item: None, .. } => return None,
        BaseData::Projectile { item: Some(_), .. } => Action::Disarm,
    };
    Some((name, action))
}

/// Name of the cell a door leads into: the destination door's cell, or for a worldspace
/// the exterior cell holding the destination, by display name, else its worldspace's,
/// else its Editor ID.
fn destination_name(sim: &SimState, index: &fnv_world::WorldIndex, door: FormId, pos: [f32; 3]) -> Option<String> {
    let cell = sim.refs.get(door)?.cell?;
    let cell = sim.refs.exterior_cell_at(cell, pos).unwrap_or(cell);
    let c = index.cells.get(&cell.0)?;
    c.name
        .clone()
        .or_else(|| c.world.and_then(|w| index.worldspaces.get(&w)).and_then(|w| w.name.clone()))
        .or_else(|| c.edid.clone())
}

/// Resolve the body part location (`BodyLocation` enum, 0..=14) for an actor hit under
/// the crosshair (`GetReticleTargetLimb`). Returns `Some(0)` (Torso, default body
/// location [design]) for single-capsule fallback actors (`fnv_phys::actors::WHOLE`) so
/// scripts distinguish hitting an actor from a miss, and returns `None` (`-1` to scripts)
/// for non-actors, misses, and detached gore pieces (`fnv_phys::gore::GORE_PART`).
pub(crate) fn reticle_target_limb(
    owner: Owner,
    parts: Option<&crate::hitvol::ActorParts>,
    combat: Option<&crate::combat::Combat>,
) -> Option<i32> {
    let Owner::Actor { form_id, part, .. } = owner else {
        return None;
    };
    if part == crate::hitvol::WEAPON_PART {
        return Some(14);
    }
    if part == fnv_phys::actors::WHOLE {
        return Some(0);
    }
    if part == fnv_phys::gore::GORE_PART {
        return None;
    }
    let data = parts?.data_of(form_id)?;
    let loc = combat?.forms.body_parts.get(&data)?.parts.get(part as usize)?.location();
    (loc >= 0).then_some(loc)
}

/// [design, #5771] The current place picks keep to while a seamless door holds a second
/// place live (`crate::seamless::Staged`): the crosshair's ([`find_target`]) and the
/// console's and editor's clicks (`crate::console::pick_under`). The staged place is drawn
/// too, under its own root in its own coordinates (an interior about the origin), so its
/// references' render bounds can lie across a pick's ray though nothing of it is there.
/// Only with the row on and a place staged: with the row off every pick is as before.
#[derive(bevy::ecs::system::SystemParam)]
pub struct PickPlace<'w> {
    seamless: Option<Res<'w, crate::seamless::SeamlessSettings>>,
    staged: Option<Res<'w, crate::seamless::Staged>>,
    location: Option<Res<'w, crate::Location>>,
}

impl PickPlace<'_> {
    /// The place picks keep to now: `None` while no place is staged (every reference counts).
    pub fn here(&self) -> Option<crate::Location> {
        let staged = self.seamless.as_deref().is_some_and(|s| s.on) && self.staged.as_deref().is_some_and(|s| s.place.is_some());
        self.location.as_deref().copied().filter(|_| staged)
    }

    /// [`PickPlace::here`], its references' cells read from `sim`.
    pub fn get<'s>(&self, sim: &'s SimState) -> Option<InPlace<'s>> {
        self.here().map(|here| InPlace { here, sim })
    }
}

/// The current place a pick keeps to ([`PickPlace`]).
#[derive(Clone, Copy)]
pub struct InPlace<'s> {
    here: crate::Location,
    sim: &'s SimState,
}

impl InPlace<'_> {
    /// Whether reference `id` stands in the current place (`pick::in_place`): by its cell in
    /// the simulation now (a reference moved or created in play), else where it was placed.
    pub fn holds(&self, id: u32) -> bool {
        let (r, sim) = (FormId(id), self.sim);
        let cell = sim.world.peek(r).map_or_else(|| sim.refs.get(r).and_then(|p| p.cell), |s| s.cell);
        pick::in_place(&self.here, cell.map(|c| c.0), |c| sim.refs.world_of(FormId(c)).map(|w| w.0))
    }
}

/// The collision ray under the crosshair (the player's capsule and trigger volumes
/// ignored), or a door just behind what it hits (`pick::door_behind`), then the
/// render-bounds fallback (`pick`), then someone to talk to behind bars
/// (`see_through`, #3233). In first person it is the eye's
/// view ray; in third person the camera's, through the crosshair over the shoulder
/// (`control::Crosshair`; playtest list 4, item 11).
/// What the last target log line said: the target, its action, two flags and a talker.
type TargetLogged = (u32, Action, bool, bool, Option<u32>);

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(crate) fn find_target(
    player: Option<Res<Player>>,
    mut phys: Option<ResMut<PhysState>>,
    mut sim: ResMut<SimState>,
    play: Res<PlayWorld>,
    visuals: crate::PickVisuals,
    mut target: ResMut<Target>,
    mut script: Option<ResMut<crate::script::ScriptState>>,
    control: Option<Res<crate::control::PlayerControl>>,
    mut talkers: Local<HashMap<u32, (bool, f64)>>,
    (mut touch,cameras,windows,admission,input,time):touch::Context,
    mut logged: Local<Option<TargetLogged>>,
    talk: Option<Res<crate::coop_talk::TalkGuard>>,
    parts: Option<Res<crate::hitvol::ActorParts>>,
    combat: Option<Res<crate::combat::Combat>>,
    place: PickPlace,
    (mut p2b_hooks, p2c, p3b, location, frame, mut ray_cache): (
        Option<ResMut<crate::codemod_p2b::Phase2bEventQueue>>,
        Option<Res<crate::codemod_p2c::Phase2cBridge>>,
        Option<Res<crate::codemod_p3b::Phase3bBridge>>,
        Option<Res<crate::Location>>,
        Option<Res<bevy::diagnostic::FrameCount>>,
        Option<ResMut<CrosshairRayCache>>,
    ),
) {
    let Some(player) = player else { return };
    let crosshair = control.as_deref().and_then(|c| c.crosshair);
    let (eye, dir) = crate::control::Crosshair::ray(crosshair.as_ref(), player.eye(), player.look_dir());
    let mut picker=TargetPicker {phys:phys.as_deref_mut(),sim:&mut sim,play:&play,
        visuals:&visuals,script:script.as_deref_mut(),talkers:&mut talkers,parts:parts.as_deref(),combat:combat.as_deref(),talk:talk.as_deref(),bindings:Some(&*input.bindings),here:place.here(),p2b_hooks:p2b_hooks.as_deref_mut(),far_actor:None};
    let (mut new, note)=picker.at(eye,dir,true);
    if let (Some(cache), Some(frame)) = (ray_cache.as_deref_mut(), frame) {
        if picker.phys.is_some() {
            *cache = CrosshairRayCache { frame: Some(frame.0), eye, dir, actor: picker.far_actor };
        }
    }
    if let Some(touch)=touch.as_deref_mut() {
        if let Some(point)=touch.point() {
            if admission.allows(point.id) && input.virtual_action_allowed(crate::bindings::Control::Activate) {
                let selected=touch::camera_ray(point,&cameras,&windows).and_then(|(camera,direction)|{
                    let view=crate::control::Crosshair {camera,dir:direction,pivot:player.eye(),shoulder:[0.;2]};
                    let (origin,dir)=crate::control::Crosshair::ray(Some(&view),player.eye(),player.look_dir());
                    let target=picker.at(origin,dir,false).0?;
                    let hit=Vec3::from_array(origin)+Vec3::from_array(dir)*target.distance;
                    let delta=hit-Vec3::from_array(player.eye());
                    let distance=delta.length();
                    if !(0.001..=REACH).contains(&distance){return None;}
                    // The camera can peek around cover; the player still needs LOS.
                    let legal=picker.at(player.eye(),(delta/distance).to_array(),false).0?;
                    (legal.form_id==target.form_id).then_some(legal)
                });
                touch.publish(selected,time.as_ref().map_or(0.,|t|t.delta_secs()));
            } else {touch.cancel();}
        }
    }
    let _ = picker;
    if let (Some(ref mut t), Some(ref bridge2c)) = (&mut new, &p2c) {
        let base_id = sim.base_of(t.form_id).map(|f| f.0);
        if let Some(prompt) = bridge2c.activator_prompt(t.form_id, base_id) {
            t.name = prompt.prompt_text;
            t.action = Action::Custom(prompt.verb);
        }
    }
    // Code Mods 0.3 Pillar 2 (`world-builder`): `[E]` Zero-ESP door portals.
    if let Some(ref bridge3b) = p3b {
        let cur_interior = location.as_deref().and_then(|l| l.interior);
        let picked_ref = new.as_ref().map(|t| t.form_id);
        let picked_bridge_ref = picked_ref
            .and_then(|id| p2c.as_deref().map(|b| b.resolve_bridge_ref(id)))
            .filter(|&b| Some(b) != picked_ref);
        if let Some(portal) = bridge3b.find_targeted_portal(
            cur_interior,
            eye,
            dir,
            player.feet,
            picked_ref,
            picked_bridge_ref,
        ) {
            new = Some(Targeted {
                form_id: portal.form_id,
                name: portal.prompt_text,
                action: Action::Custom("Open".into()),
                distance: portal.distance,
                source: Source::Bounds,
                crime: false,
                empty: false,
                through: None,
            });
        }
        // Native targets and portals always win. Check sight from the player, not a shoulder camera.
        if new.is_none() {
            if let (Some(loc), Some(p)) = (place.location.as_deref(), phys.as_deref_mut()) {
                let origin = player.eye();
                if let Some((form_id, name, verb, distance)) =
                    bridge3b.pick_interaction(*loc, eye, dir, REACH, |at| {
                        let delta = Vec3::from_array(at) - Vec3::from_array(origin);
                        let mut filter = p
                            .player
                            .as_ref()
                            .map_or_else(Filter::default, |c| Filter::excluding(c.key()));
                        filter.exclude_layers.insert(layers::TRIGGER);
                        delta.length() <= REACH
                            && p.ray(
                                origin,
                                delta.normalize_or_zero().to_array(),
                                (delta.length() - 0.1).max(0.),
                                filter,
                            )
                            .is_none()
                    })
                {
                    new = Some(Targeted {
                        form_id,
                        name,
                        action: Action::Custom(verb),
                        distance,
                        source: Source::Bounds,
                        crime: false,
                        empty: false,
                        through: None,
                    });
                }
            }
        }
    }
    // Logged when what this pick finds changes (the reference, its action, owned, empty,
    // seen through), not whenever the target differs: co-op's social targeting
    // (`crate::coop_social`) takes back a target this pick finds again every frame.
    let key = new.as_ref().map(|t| (t.form_id, t.action.clone(), t.crime, t.empty, t.through));
    if *logged != key {
        *logged = key;
        if let Some(note) = note {
            info!("{note}");
        }
        match &new {
            Some(t) => info!(
                "target 0x{:08X} {} ({}{}{}) by {:?}{} at {:.0}",
                t.form_id,
                t.name,
                t.action.label(),
                if t.crime { ", owned" } else { "" },
                if t.empty { ", empty" } else { "" },
                t.source,
                t.through.map_or_else(String::new, |b| format!(" through 0x{b:08X}")),
                t.distance
            ),
            None => info!("target none"),
        }
    }
    if target.0 != new {
        target.0 = new;
    }
}

struct TargetPicker<'a,'w,'s>{
    phys:Option<&'a mut PhysState>,sim:&'a mut SimState,play:&'a PlayWorld,
    visuals:&'a crate::PickVisuals<'w,'s>,script:Option<&'a mut crate::script::ScriptState>,
    talkers:&'a mut HashMap<u32,(bool,f64)>,parts:Option<&'a crate::hitvol::ActorParts>,
    combat:Option<&'a crate::combat::Combat>,
    talk:Option<&'a crate::coop_talk::TalkGuard>,
    bindings: Option<&'a crate::bindings::Bindings>,
    /// The place picks keep to ([`PickPlace::here`]).
    here:Option<crate::Location>,
    p2b_hooks: Option<&'a mut crate::codemod_p2b::Phase2bEventQueue>,
    /// Actor hit by the long crosshair ray (`RETICLE_REACH`) on `publish_crosshair` calls.
    far_actor: Option<(u32, f32)>,
}
impl TargetPicker<'_,'_,'_>{
    fn at(&mut self,eye:[f32;3],dir:[f32;3],publish_crosshair:bool)->(Option<Targeted>, Option<String>){
        let mut phys=self.phys.as_deref_mut();
        let sim=&mut *self.sim;
        let play=self.play;
        let visuals=self.visuals;
        let mut script=self.script.as_deref_mut();
        let talkers=&mut *self.talkers;
        let parts=self.parts;
        let combat=self.combat;
        let talk=self.talk;
        let here=self.here;
    // The same ray, far: where PlaceAtReticle puts things (`fnv_game` senses `Reticle`).
    let mut far = None;
    let mut far_ref = None;
    let mut far_limb = None;
    // The node of what the far ray meets (GetReticleNode, `fnv_extender::nvse_jip13`).
    let mut far_node = None;
    let mut behind = None;
    // An actor behind bars or a fence the ray stops on (`see_through::actor_behind`).
    let mut through = None;
    // The first water surface the view meets in reach (#8372): a placed water's reference,
    // else the cell water's type (cell water has no reference).
    // Its reach is counted across the ground ([`water_in_reach`], #9450).
    let water = phys.as_deref().and_then(|p| {
        let (distance, receiver) = p.world.water_on_ray(eye, dir, WATER_REACH).filter(|&(d, _)| water_in_reach(dir, d))?;
        let id = match receiver {
            0 => crate::radiation::cell_water_type(p, play.index, eye[0] + dir[0] * distance, eye[1] + dir[1] * distance)?,
            r => r,
        };
        Some((id, distance))
    });
    let hit = phys.as_deref_mut().and_then(|p| {
        let mut filter = p.player.as_ref().map_or_else(Filter::default, |c| Filter::excluding(c.key()));
        // Trigger volumes do not block the view [hypothesis].
        filter.exclude_layers.insert(layers::TRIGGER);
        // Nor does what the player's grab holds in front of the eye: the crosshair names
        // what is beyond it (#6943).
        filter.exclude.extend(p.world.held_key());
        let far_hit = p.world.queries().ray(eye, dir, fnv_game::functions::senses::RETICLE_REACH, &filter);
        if publish_crosshair {
            self.far_actor = far_hit.as_ref().and_then(|h| match h.owner {
                Owner::Actor { form_id, .. } => Some((form_id, h.distance)),
                _ => None,
            });
        }
        far = far_hit.as_ref().map(|h| h.distance);
        far_limb = far_hit.as_ref().and_then(|h| reticle_target_limb(h.owner, parts, combat));
        far_node = far_hit.as_ref().and_then(|h| match h.owner {
            Owner::Ref { form_id, object, .. } => p.world.object_node(form_id, object).map(str::to_string),
            _ => None,
        });
        far_ref = far_hit.and_then(|h| match h.owner {
            Owner::Ref { form_id, .. } | Owner::Actor { form_id, .. } => Some(form_id),
            _ => None,
        });
        // Invisible walls do not take the crosshair: what stands behind one is activated
        // (#1602: the Gun Runners' kiosk, nv_gunrun_kiosk.nif, is one body on layer 27
        // Invisible Wall, the Vendortron inside it) [documented: GECK wiki "Collision
        // layer": "the player can activate / loot objects through this layer"]. The far
        // ray above (PlaceAtReticle) keeps stopping at them.
        filter.exclude_layers.insert(layers::INVISIBLE_WALL);
        let h = p.world.queries().ray(eye, dir, REACH, &filter)?;
        // A door, closed, hides what is behind it whatever its collision layer.
        let s: &SimState = sim;
        let closed_door = |id: u32| s.base_of(id).and_then(|b| s.forms.get(b)).is_some_and(|f| matches!(f.data, BaseData::Door(_))) && s.world.peek(FormId(id)).is_none_or(|st| !st.open);
        through = see_through::actor_behind(&mut p.world, eye, dir, REACH, &h, &filter, closed_door);
        let owner = |o: Owner| match o {
            // An actor's hit volume (combat C3) targets the actor.
            Owner::Ref { form_id, .. } | Owner::Actor { form_id, .. } => Some(form_id),
            _ => None,
        };
        let first = owner(h.owner);
        // The first other reference within DOOR_SLACK behind it (a door set just
        // behind a building's face, `pick::door_behind`), past the first hit's other faces.
        let mut from = h.distance;
        while behind.is_none() && from < h.distance + pick::DOOR_SLACK {
            let start = [eye[0] + dir[0] * (from + NUDGE), eye[1] + dir[1] * (from + NUDGE), eye[2] + dir[2] * (from + NUDGE)];
            let Some(b) = p.world.queries().ray(start, dir, h.distance + pick::DOOR_SLACK - from - NUDGE, &filter) else { break };
            from += NUDGE + b.distance;
            behind = owner(b.owner).filter(|id| Some(*id) != first).map(|id| RayHit { form_id: Some(id), distance: from });
        }
        Some(RayHit { form_id: first, distance: h.distance })
    });
    // Only a door is looked for behind a face.
    let behind = behind.filter(|b| b.form_id.and_then(|id| sim.base_of(id)).and_then(|base| sim.forms.get(base)).is_some_and(|f| matches!(f.data, BaseData::Door(_))));
    // Render bounds are in Bevy space; distances are game units in both.
    let (o, d) = (space::to_bevy(eye), space::to_bevy(dir));
    // [design, #5771] While a seamless door holds a second place live only the current
    // place's boxes count ([`PickPlace`]); the collision rays above meet only its world.
    let place = here.map(|here| InPlace { here, sim: &*sim });
    // A talking activator without collision is no target (#9466, simulation.md §5).
    let intangible = |id: u32| {
        let talks = sim.base_of(id).and_then(|b| sim.forms.get(b)).is_some_and(|f| f.sig == *b"TACT");
        talks && phys.as_deref().is_some_and(|p| !p.world.ref_has_body(id))
    };
    let bounds = visuals.iter().filter(|(r, _, _, v)| v.get() && place.is_none_or(|p| p.holds(r.0))).filter_map(|(r, aabb, gt, _)| {
        let t = gt.affine();
        let (c, h) = (Vec3::from(aabb.center), Vec3::from(aabb.half_extents));
        let (sc, sr) = pick::bounding_sphere(&t, c, h);
        if sc.distance(o) - sr > REACH {
            return None;
        }
        let (entry, exit) = pick::ray_box_span(o, d, &t, c, h)?;
        // Asked last: only of the few boxes the ray enters.
        (!intangible(r.0)).then_some((r.0, entry, exit))
    });
    // An actor's box is rough (`pick::choose_precise_first`, #3125).
    let bounds: Vec<pick::BoxSpan> = bounds.map(|(id, entry, exit)| (id, entry, exit, sim.is_actor(id))).collect();
    // The crosshair reference and its prompt preview, published (OnCrosshairOff/On run)
    // only once the prompt's target is known below, so a handler's
    // GetIsActivationPromptShown answers for this frame's target, not the last frame's
    // [hypothesis: Dynamic Interaction Prompts' `DIP_HandlerUDF.gek` (Nexus #91449) gates
    // its prompt on `GetIsActivationPromptShown` inside its OnCrosshairOn handler, which
    // only works if the original has the answer ready then. design: with the events first,
    // a look from nothing to a door read last frame's 0 and the mod's prompt never showed].
    let mut publish: Option<(Option<FormId>, Option<fnv_game::ui_hud::CrosshairPromptPreview>)> = None;
    if let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()).filter(|_| publish_crosshair) {
        rt.game.senses.reticle = Some(fnv_game::functions::senses::Reticle { start: eye, dir, hit: far, limb: far_limb });
        if rt.game.other.jip13.reticle_node != far_node {
            rt.game.set_reticle_node(far_node);
        }
        // GetCrosshairRef: what is in activation reach; GetCrosshairRefEx: at any range.
        let now = hit.as_ref().and_then(|h| h.form_id).map(FormId);
        // Use the event's collision reference, even when the prompt picker below
        // promotes a different reference. Avoid formatting on steady frames.
        let preview = now.filter(|_| now != rt.game.senses.crosshair_ref).and_then(|id| {
            let (mut name, mut action) = describe(sim, play.index, id.0)?;
            if action == Action::Activate && is_bed(&rt.game, sim, id.0) {
                action = Action::Sleep;
            }
            if matches!(action, Action::Talk) {
                if let Some(shown) = sim.ref_shown_name(Some(&rt.game), id.0) {
                    name = shown.to_string();
                }
            }
            let crime = owned_by_other(Some(&rt.game), sim, id.0, &action);
            let empty = holds_nothing(Some(&rt.game), sim, id.0, &action);
            let targeted = Targeted {
                form_id: id.0,
                name,
                action: action.clone(),
                distance: hit.as_ref().map_or(0.0, |h| h.distance),
                source: Source::Collision,
                crime,
                empty,
                through: None,
            };
            let prompt = crate::reticle::Prompt::bound(&targeted, sim, self.bindings);
            let locked = matches!(action, Action::Locked { .. } | Action::UsePassword);
            let lock_text = match action {
                Action::Locked { level } => format!("[Locked - {}]", outcome::lock_text(level)),
                Action::UsePassword => "[Locked - Use Password]".into(),
                _ => "Locked".into(),
            };
            let verb = if locked { "Open".into() } else { prompt.action.clone() };
            Some(fnv_game::ui_hud::CrosshairPromptPreview {
                name: prompt.name.clone(),
                verb,
                key: prompt.key_text().to_string(),
                lock_text,
                figures: prompt.figures,
            })
        });
        publish = Some((now, preview));
        rt.game.senses.crosshair_far = far_ref.map(FormId);
        if let Some(q) = self.p2b_hooks.as_deref_mut() {
            q.record_crosshair_change(now);
        }
    }
    // Beds an actor lies on among the candidates, and who (`pick::to_occupant`, #3231):
    // the bed markers are IDs 1 to 9 (`fnv_game::functions::furniture`). Looked up only
    // when furniture is under the crosshair.
    let is_furniture = |id: u32| sim.base_of(id).and_then(|b| sim.forms.get(b)).is_some_and(|b| matches!(b.data, BaseData::Furniture));
    let furniture_seen = hit.and_then(|h| h.form_id).into_iter().chain(bounds.iter().map(|b| b.0)).any(is_furniture);
    // Beds among the boxes (FURN marker flags with Sleep, bit 31, furniture.md §1) may
    // yield to what lies in them (`pick::set_aside_enclosing`, #3323).
    // The containers among the boxes give way to what lies inside them (#3351), activators
    // to an item lying in their box (the note on a radio, #3937), nothing else
    // (`pick::choose_inside`).
    let of_kind = |kind: fn(&BaseData) -> bool| -> std::collections::HashSet<u32> {
        bounds.iter().map(|b| b.0).chain(hit.and_then(|h| h.form_id)).filter(|&id| sim.base_of(id).and_then(|b| sim.world.activation_base(b)).is_some_and(|f| kind(&f.data))).collect()
    };
    let containers = of_kind(|d| matches!(d, BaseData::Container(_)));
    let activators = of_kind(|d| matches!(d, BaseData::Activator));
    let items = of_kind(|d| matches!(d, BaseData::Item(_)));
    let yields = |outer: u32, inner: u32| containers.contains(&outer) || (activators.contains(&outer) && items.contains(&inner));
    let beds: std::collections::HashSet<u32> = match script.as_deref().and_then(|s| s.rt.as_ref()) {
        Some(rt) if furniture_seen => {
            bounds.iter().map(|b| b.0).filter(|&id| is_bed(&rt.game, sim, id)).collect()
        }
        _ => Default::default(),
    };
    let sleepers: HashMap<u32, u32> = match script.as_deref().and_then(|s| s.rt.as_ref()) {
        Some(rt) if furniture_seen => rt
            .game
            .extra
            .iter()
            .filter(|(a, _)| **a != FormId::PLAYER_REF)
            .filter_map(|(a, e)| e.furniture.filter(|u| (1..=9).contains(&u.marker_id)).map(|u| (u.reference.0, a.0)))
            .collect(),
        _ => HashMap::new(),
    };
    // The placed doors, read through the run's tables (`pick::to_load_twin`, #2528).
    let (refs, forms) = (sim.refs, sim.forms);
    let is_door = move |id: u32| refs.get(FormId(id)).and_then(|p| forms.get(p.base)).is_some_and(|f| matches!(f.data, BaseData::Door(_)));
    let mut described: HashMap<u32, Option<(String, Action)>> = HashMap::new();
    // A dead actor is searched rather than talked to (combat C5); a living one is talked
    // to only when it may be ([`actor_action`]). Actors are named by their template's
    // name where the template supplies it (playtest list 4, item 20). A destroyed door
    // or activator gives no rollover text (`fnv_game::Game::activation_refused`).
    let mut rt = script.as_deref_mut().and_then(|s| s.rt.as_mut());
    let mut describe_once = |id: u32| {
        described
            .entry(id)
            .or_insert_with(|| {
                // A body culled by its critical stage (turned to ash or goo) is gone.
                // Nor a form type or reference scripts closed to the player
                // (SetInteractionDisabledType, SetInteractionDisabled).
                if rt.as_deref().is_some_and(|rt| rt.game.activation_refused(FormId(id)) || rt.game.culled(FormId(id)) || rt.game.player_interaction_disabled(FormId(id))) {
                    return None;
                }
                let pile = rt.as_deref().is_some_and(|rt| rt.game.ash_pile_source(FormId(id)).is_some());
                describe(sim, play.index, id).map(|(n, a)| match a {
                    // An ash or goo pile is searched as the body was (ash-piles.md §3).
                    Action::Activate if pile => (n, Action::Search),
                    Action::Activate if rt.as_deref().is_some_and(|rt| is_bed(&rt.game, sim, id)) => (n, Action::Sleep),
                    Action::Activate if rt.as_deref().is_some_and(|rt| rt.game.drink_water(FormId(id)).is_some()) => {
                        // The player's tweak: the prompt says the H2O a drink takes off [design: docs/design/tweaks.md].
                        let h2o = rt.as_deref_mut().filter(|rt| rt.game.tweaks.water_shows_h2o).and_then(|rt| {
                            let spell = rt.game.drink_water(FormId(id)).and_then(|w| rt.game.water_effect(w))?;
                            crate::script::with_world(rt, sim, |rt| rt.game.aid_preview(FormId::PLAYER_REF, spell)).into_iter().find(|(c, _)| *c == fnv_game::aid::DEHYDRATION).map(|(_, a)| a)
                        });
                        (water_label(&n, h2o), Action::Drink)
                    }
                    Action::Talk => {
                        // An actor's shown name, never its base's Editor ID (#3445): one with no
                        // name in its template chain is prompted for without one.
                        let name = sim.ref_shown_name(rt.as_deref().map(|rt| &rt.game), id).unwrap_or_default().to_string();
                        // The player's tweak marks someone not yet spoken to [design: docs/design/tweaks.md].
                        let unspoken = rt.as_deref().is_some_and(|rt| rt.game.tweaks.mark_unspoken && !rt.game.extra.get(&FormId(id)).is_some_and(|e| e.talked_to_pc));
                        let name = if unspoken { format!("{name} *") } else { name };
                        // The player's tweak: no name for someone who has not spoken to the
                        // player (a body is named still, as Search) [design: docs/design/tweaks.md].
                        let unknown = rt.as_deref().is_some_and(|rt| rt.game.tweaks.hide_unknown_names && !rt.game.extra.get(&FormId(id)).is_some_and(|e| e.talked_to_pc));
                        let name = if unknown { String::new() } else { name };
                        let action = match actor_action(rt.as_deref_mut(), sim, id, talkers) {
                            // Another player talks to it: wait for that one, by name
                            // (`crate::coop_talk`).
                            Action::HostOnly { host } => Action::HostOnly { host: talk.and_then(|t| t.talkers.get(&id).cloned()).unwrap_or(host) },
                            a => a,
                        };
                        (name, action)
                    }
                    Action::Access => (n, terminal_action(rt.as_deref_mut(), sim, id)),
                    // An interior a script renamed (Fallout 3's SetCellFullName,
                    // `fnv_game::functions::fo3`) is offered by its new name.
                    Action::Travel { to } => {
                        let cell = sim.refs.get(FormId(id)).and_then(|p| p.teleport).and_then(|tp| sim.refs.get(tp.door)?.cell);
                        let renamed = rt.as_deref().zip(cell).and_then(|(rt, c)| rt.game.script_name(c));
                        // The player's tweak marks a place never visited [design: docs/design/tweaks.md].
                        let unseen = rt.as_deref().zip(cell).is_some_and(|(rt, c)| rt.game.tweaks.mark_unvisited_doors && !rt.game.forms.visited_cells.contains(&c));
                        let to = renamed.map(str::to_string).or(to).map(|t| if unseen { format!("{t} *") } else { t });
                        (n, Action::Travel { to })
                    }
                    a => (n, a),
                })
            })
            .clone()
    };
    // A bed's box does not hide the suitcase lying in it (`pick::set_aside_enclosing`,
    // #3323), cut off at the raw first hit, not a door promoted from behind it.
    let kept = pick::set_aside_enclosing(hit, &bounds, REACH, |id| beds.contains(&id), |id| describe_once(id).is_some());
    // `NVF_PLAY_TEST_PICK_LOG`: what the pick was made from, logged with each new target.
    let note = pick_log().then(|| {
        let aside: Vec<String> = bounds.iter().filter(|b| !kept.iter().any(|k| k.0 == b.0)).map(|b| format!("0x{:08X}", b.0)).collect();
        let boxes: Vec<String> = bounds.iter().map(|b| format!("0x{:08X} {:.1}-{:.1}{}{}", b.0, b.1, b.2, if b.3 { " rough" } else { "" }, if beds.contains(&b.0) { " bed" } else { "" })).collect();
        format!("pick: raw hit {:?}; boxes [{}]; set aside [{}]", hit.map(|h| (h.form_id.map(|id| format!("0x{id:08X}")), h.distance)), boxes.join(", "), aside.join(", "))
    });
    let raw_hit = hit;
    // Not through a barricade standing before the door: only a door inside the first
    // hit's render box is promoted (#9056).
    let hit = pick::door_behind(hit, behind, pick::box_exit(hit.and_then(|h| h.form_id), &bounds), |id| describe_once(id).is_some());
    // What is inside a container wins over it (an open locker's shelves, #3351), an item
    // over the activator it lies on (#3937), among the boxes the bed rule kept. When only
    // rough actor boxes remain, prefer the actor whose posed body segments are nearest the
    // crosshair ray (#3664).
    let kept: Vec<pick::BoxSpan> = bounds.iter().filter(|b| kept.iter().any(|k| k.0 == b.0)).copied().collect();
    // As far as what the ray hits, and past the reach (`pick::BODY_RAY`).
    let body_ray = hit.map_or(pick::BODY_RAY, |h| h.distance + pick::SURFACE_SLACK);
    let ray_origin = Vec3::from_array(eye);
    let ray_dir = Vec3::from_array(dir);
    let body_ray_distance = |actor: u32| {
        crate::hitvol::ray_miss(&parts?.by_ref.get(&actor)?.segments, ray_origin, ray_dir, body_ray)
    };
    let picked = pick::choose_inside_with_body(hit, raw_hit, kept, REACH, yields, body_ray_distance, |id| describe_once(id).is_some());
    // How far the sleeper's body is from the eye: its posed bones (`crate::hitvol::ActorParts`,
    // which follow the lying body), else its render boxes (rough: the bind pose).
    let body_distance = |actor: u32| {
        let posed = parts.and_then(|p| p.by_ref.get(&actor)).filter(|p| !p.segments.is_empty());
        if let Some(posed) = posed {
            let e = Vec3::from_array(eye);
            return posed.segments.iter().map(|s| pick::segment_distance(e, Vec3::from_array(s.a), Vec3::from_array(s.b))).reduce(f32::min);
        }
        visuals
            .iter()
            .filter(|(r, _, _, v)| r.0 == actor && v.get())
            .filter_map(|(_, aabb, gt, _)| pick::box_distance(o, &gt.affine(), Vec3::from(aabb.center), Vec3::from(aabb.half_extents)))
            .reduce(f32::min)
    };
    let picked = pick::to_occupant(picked, |id| sleepers.get(&id).and_then(|&a| Some((a, body_distance(a)?))), REACH, |id| describe_once(id).is_some());
    // A door leading nowhere yields to a load door standing in its place: the Hoover Dam
    // helipad's ladder pair (`pick::to_load_twin`, #2528).
    let plain = |id: u32| is_door(id) && refs.get(FormId(id)).is_some_and(|p| p.teleport.is_none());
    let twin = |id: u32| {
        let p = refs.get(FormId(id))?;
        let doors = refs.by_cell.get(&p.cell?)?.iter().filter_map(|&d| {
            let q = refs.get(d)?;
            Some((d.0, Vec3::from_array(q.pos), q.teleport.is_some() && is_door(d.0)))
        });
        pick::load_twin(id, Vec3::from_array(p.pos), doors)
    };
    let picked = pick::to_load_twin(picked, plain, twin, |id| describe_once(id).is_some());
    // Nothing offered and the ray stopped on bars: talk to whoever stands behind them
    // (#3233). Only Talk passes; GetCrosshairRef (above) stays the first collision hit.
    let (picked, through) = see_through::talk_through(picked, through, REACH, |id| matches!(describe_once(id), Some((_, Action::Talk))));
    let chosen = picked.and_then(|p| describe_once(p.form_id).map(|d| (p, d)));
    let game = script.as_deref().and_then(|s| s.rt.as_ref()).map(|rt| &rt.game);
    let chosen = chosen.map(|(Pick { form_id, distance, source }, (name, action))| {
        let crime = owned_by_other(game, sim, form_id, &action);
        let empty = holds_nothing(game, sim, form_id, &action);
        Targeted { form_id, name, action, distance, source, crime, empty, through }
    });
    // Open water met before anything solid, and nearer than the target picked, is drunk
    // from (#8372): what floats above the surface or stands in front of it keeps the
    // crosshair [hypothesis: the original's crosshair can be on cell water, GECK wiki
    // GetCrosshairRefEx; that something sunk under the surface yields to the water is
    // ours]. GetCrosshairRef stays the collision hit above.
    let chosen = match (water, script.as_deref_mut().and_then(|s| s.rt.as_mut())) {
        (Some((id, distance)), Some(rt)) if raw_hit.is_none_or(|h| distance < h.distance) && chosen.as_ref().is_none_or(|c| distance < c.distance) => {
            water_target(rt, sim, id, distance).or(chosen)
        }
        _ => chosen,
    };
    if publish_crosshair {
        if let Some(rt) = script.and_then(|s| s.rt.as_mut()) {
            // [design, #6869] Track whether the HUD actually shows a prompt for the
            // resolved target (covering promoted targets like door_behind/boxes/beds
            // and excluding refused, culled, interaction-disabled, or hostile targets).
            rt.game.senses.activation_prompt_shown = Some(chosen.as_ref().is_some_and(Targeted::prompted));
            // The events after the flag (see `publish` above).
            if let Some((now, preview)) = publish {
                rt.game.set_crosshair_ref_with_prompt(now, preview.as_ref());
            }
        }
    }
    (chosen, note)
    }
}

/// How far along the view open water can be met at all ([`water_in_reach`]): twice the
/// activation reach [design, #9450].
const WATER_REACH: f32 = 2.0 * REACH;

/// Whether open water met `distance` along the view (`dir`, a unit vector) is in reach:
/// the point met lies within the activation reach across the ground, and within
/// [`WATER_REACH`] along the view. The eye stands about 120 units over the feet, so
/// water at the player's feet is more than the reach of 150 away at an ordinary downward
/// look [observed #9450: wading in Megaton's bomb pool (TTW, MegatonPlaza XCLW 11674),
/// the eye 110.8 above the surface met it 156.7 along a 45° look, so Drink was never
/// offered unless looking almost straight down]. Counted across the ground, water
/// at the feet is in reach, and the far shore of a pool is not [hypothesis: the original
/// offers Drink on water the player stands at; its reach rule for water is not observed].
fn water_in_reach(dir: [f32; 3], distance: f32) -> bool {
    let across = distance * dir[0].hypot(dir[1]);
    across <= REACH && distance <= WATER_REACH
}

/// The crosshair's target on open water `id` (a placed water's reference, or a water type
/// for cell water), `distance` along the view: Drink, when it is water with an actor
/// effect the player may use ([`fnv_game::Game::open_water`]).
///
/// Its name is our own word, "Water" [design]: a placeable water has no name of its own
/// (PWAT has no FULL [documented: xEdit PWAT]) and a water type's FULL is left unshown, as
/// several are leftover test names ("TestGrantWater") [observed: FalloutNV.esm,
/// Fallout3.esm, issue #8372]. What the original's name line says is observer check
/// 8372-open-water-drink.
fn water_target(rt: &mut crate::script::Runtime, sim: &mut SimState, id: u32, distance: f32) -> Option<Targeted> {
    let target = FormId(id);
    if !rt.game.open_water(target) || rt.game.player_interaction_disabled(target) {
        return None;
    }
    // The player's tweak: the prompt says the H2O a drink takes off [design: docs/design/tweaks.md].
    let h2o = rt.game.tweaks.water_shows_h2o.then(|| {
        let spell = rt.game.drink_water(target).and_then(|w| rt.game.water_effect(w))?;
        crate::script::with_world(rt, sim, |rt| rt.game.aid_preview(FormId::PLAYER_REF, spell)).into_iter().find(|(c, _)| *c == fnv_game::aid::DEHYDRATION).map(|(_, a)| a)
    });
    let crime = owned_by_other(Some(&rt.game), sim, id, &Action::Drink);
    Some(Targeted {
        form_id: id,
        name: water_label(tr("Water"), h2o.flatten()),
        action: Action::Drink,
        distance,
        source: Source::Water,
        crime,
        empty: false,
        through: None,
    })
}

/// How far past a surface the ray behind it starts, game units.
const NUDGE: f32 = 0.5;

/// Whether `NVF_PLAY_TEST_PICK_LOG` is on: each new target logs the raw first collision
/// hit, every render box the view ray enters (reference, entry and exit, rough, bed) and
/// the boxes set aside (`pick::set_aside_enclosing`, #3323).
fn pick_log() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("NVF_PLAY_TEST_PICK_LOG").is_ok_and(|v| !matches!(v.trim(), "" | "0" | "off" | "false")))
}

/// Seconds a creature's "has something to say" answer is kept before it is asked again.
const TALKER_SECONDS: f64 = 2.0;
/// The corner line when the player has no Stimpak to revive a companion with (the
/// Revive Unconscious Companions tweak) [design: our own words].
const REVIVE_NEEDS_STIMPAK: &str = "You need a Stimpak to revive them.";

/// What E does to a living or dead actor (playtest list 4, item 19): a dead one is
/// searched (combat C5); one hostile to the player (it would attack the player, or is
/// fighting the player) shows no prompt at all ([`Action::Hostile`], issue #2536: players
/// saw the name come up each time the crosshair crossed an enemy in a fight, which the
/// original does not do [observed: the player's report; not captured]); a creature is talked to only when it has a
/// greeting it can say now ([`fnv_game::Game::has_greeting`]), else shows only its name;
/// any other NPC is talked to [hypothesis: the game offers Talk on creatures that have
/// dialogue, such as Rex and ED-E, and not on animals; an NPC without a line keeps the
/// prompt and says nothing, as before]. Without the scripts: Talk.
fn actor_action(rt: Option<&mut crate::script::Runtime>, sim: &mut SimState, id: u32, talkers: &mut HashMap<u32, (bool, f64)>) -> Action {
    let Some(rt) = rt else { return Action::Talk };
    // By the base for a reference made at run time, which has no placement (#3124).
    let creature = sim.is_creature(id);
    crate::script::with_world(rt, sim, |rt| actor_action_in(&mut rt.game, creature, id, talkers))
}

/// Whether `id`, shown by name only ([`Action::Name`]), is so because this co-op guest has
/// nothing to trade, play or change with them ([`actor_action_in`]): a living person
/// (not a creature, not another player) in a guest's game without Party mode. The default action is silent after any OnActivate script.
fn guest_cannot_talk(g: Option<&fnv_game::Game>, sim: &SimState, id: u32) -> bool {
    g.is_some_and(|g| g.coop_guest && !g.party.remote && !g.is_coop_actor(FormId(id)) && !g.is_dead(FormId(id))) && sim.is_actor(id) && !sim.is_creature(id)
}

/// The player's Talk While Sneaking tweak: Shift held while sneaking talks instead of
/// picking a pocket [design: docs/design/tweaks.md]. Set each frame by [`shift_talks`].
static SHIFT_TALKS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn shift_talks(keys: Res<ButtonInput<KeyCode>>, tweaks: Option<Res<crate::tweaks::TweakSettings>>, mut sim: ResMut<SimState>) {
    let shift = keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);
    let on = tweaks.as_ref().is_some_and(|t| t.shift_talks_sneaking) && shift;
    SHIFT_TALKS.store(on, std::sync::atomic::Ordering::Relaxed);
    // The player's tweak: with Shift the lock is picked though the player has its key [design: docs/design/tweaks.md].
    sim.world.set_player_ignores_keys(tweaks.is_some_and(|t| t.pick_locks_with_key) && shift);
}

fn actor_action_in(g: &mut fnv_game::Game, creature: bool, id: u32, talkers: &mut HashMap<u32, (bool, f64)>) -> Action {
    let r = FormId(id);
    // Another player of a co-op game: only its name (there is no one to talk to).
    if g.is_coop_actor(r) {
        return Action::Name;
    }
    // The player's tweak: a knocked-out companion is revived [design: docs/design/tweaks.md].
    if g.can_revive(r) {
        return Action::ReviveCompanion;
    }
    // The player's tweak lets an unconscious actor be searched as a dead one is [design: docs/design/tweaks.md].
    if g.is_dead(r) || (g.tweaks.loot_unconscious && g.knockout(r).is_some()) {
        return Action::Search;
    }
    let fighting_player = g.awareness.get(r).is_some_and(|a| a.state.in_combat() && a.targets.contains_key(&FormId::PLAYER_REF));
    // On a co-op guest, the host's verdict (`Game::would_attack_player_in_view`, as the
    // compass reads it): the host's quest stages turn people hostile (VMS16 stage 70's
    // SetEnemy) in its world, which the guest's own factions don't know [observed:
    // buckallobill, in game, NVForever co-op: the Powder Gangers fighting in Goodsprings
    // offered Talk on the guest], and its scripts make factions neutral the guest's table
    // keeps hostile (Hidden Valley's Brotherhood, #8264).
    if fighting_player || g.would_attack_player_in_view(r) {
        return Action::Hostile;
    }
    // In a conversation with another player (co-op): no second one, "Wait for <them>"
    // (`fnv_game::Game::in_another_players_talk`; `find_target` puts the talker's name).
    if g.in_another_players_talk(r) {
        return Action::HostOnly { host: tr("the other player").into() };
    }
    // A co-op guest talks only to trade, to play and to change chips at a cashier
    // (`fnv_game::Game::guest_lines`); the host's world runs the rest [design].
    if g.coop_guest && !g.party.remote {
        let now = g.time;
        let talks = match talkers.get(&id) {
            Some(&(t, at)) if (now - at).abs() < TALKER_SECONDS => t,
            _ => {
                let t = g.guest_can_talk(r);
                talkers.insert(id, (t, now));
                t
            }
        };
        // Its own scripts asked it to talk and the talk is the host's (`Game::host_holds_talk`):
        // E says to wait for the host, not nothing (#7518).
        if !talks && g.host_holds_talk(r) {
            return Action::HostOnly { host: tr("the host").into() };
        }
        return if talks { Action::Talk } else { Action::Name };
    }
    // Sneaking, the player picks pockets instead (`crate::pickpocket`); one that caught
    // the player before still shows Steal and says so on E.
    let shift = SHIFT_TALKS.load(std::sync::atomic::Ordering::Relaxed);
    if !shift && g.is_sneaking(FormId::PLAYER_REF) && g.pickpocket_refusal(r) != Some(fnv_game::pickpocket::Refusal::NotAllowed) {
        return Action::Steal;
    }
    if !creature {
        return Action::Talk;
    }
    let now = g.time;
    let talks = match talkers.get(&id) {
        Some(&(t, at)) if (now - at).abs() < TALKER_SECONDS => t,
        _ => {
            // A creature is talked to when it is flagged Allow PC Dialogue and has a
            // greeting to say (docs/spec-notes/actor-flags.md §4) [hypothesis: both].
            let t = g.allows_pc_dialogue(r) && g.has_greeting(r);
            talkers.insert(id, (t, now));
            t
        }
    };
    if talks {
        Action::Talk
    } else {
        Action::Name
    }
}

/// What E does to a terminal: one that must still be hacked (or refuses, or is locked
/// out) is prompted as a lock of its difficulty, "Locked (Easy)" (the owner,
/// 2026-10-22; `fnv_game::terminal::still_locked`); one that opens at its menu is
/// accessed. Without the scripts: Access.
fn terminal_action(rt: Option<&mut crate::script::Runtime>, sim: &mut SimState, id: u32) -> Action {
    let (Some(rt), Some(base)) = (rt, sim.base_of(id)) else { return Action::Access };
    // The player's tweak: a locked terminal the note opens says so [design: docs/design/tweaks.md].
    if crate::script::with_world(rt, sim, |rt| fnv_game::terminal::opens_by_password(&mut rt.game, FormId(id), base)) {
        return Action::UsePassword;
    }
    let lock = crate::script::with_world(rt, sim, |rt| fnv_game::terminal::still_locked(&mut rt.game, FormId(id), base));
    lock.map_or(Action::Access, |d| Action::Locked { level: outcome::terminal_lock_level(d.code()) })
}

/// Whether acting on the target is a crime: an item to take, a container to open or a
/// lock to pick (a terminal to hack among them) that someone other than the player owns
/// (`fnv_game::crime`). A dead actor's inventory is not [hypothesis].
///
/// A water source to drink from (`Action::Drink`) shows as owned when its own owner, not its
/// cell's, is someone other than the player (#5911; `Game::own_owner_in`): the case seen in
/// the original (the Kings' valve), and the one the engine judges as a theft
/// (`Game::player_drinks_owned_water`).
///
/// A bed (`Action::Sleep`) shows as owned when it would refuse the player for its owner
/// (`fnv_game::rest::bed_owned_by_another`) [observed: red over a bed GoodspringsFaction
/// owns, amber over one nobody or PlayerFaction owns, captures `o50g_bed_prompt_9607` and
/// `o50m_bed_prompt_9607`, crime-karma.md §3.8]; not under the player's Sleep in Owned Beds
/// tweak, which lets them sleep in it [design]. Every other activator (Activate, talk,
/// doors, other furniture, terminals, bodies) is not marked, as using it is no crime in
/// the engine; whether the original shows them red is open [hypothesis, observer check 5911].
pub(crate) fn owned_by_other(game: Option<&fnv_game::Game>, sim: &SimState, form_id: u32, action: &Action) -> bool {
    // Picking a pocket is theft: the prompt shows as a crime's does [design: the
    // original's steal prompt is red].
    if *action == Action::Steal {
        return true;
    }
    let Some(g) = game else { return false };
    if *action == Action::Drink {
        return g.own_owner_in(&sim.world, FormId(form_id)).is_some();
    }
    if *action == Action::Sleep {
        return !g.tweaks.sleep_in_owned_beds && fnv_game::rest::bed_owned_by_another_in(g, &sim.world, FormId(form_id)).is_some();
    }
    let container = sim.base_of(form_id).and_then(|b| sim.forms.get(b)).is_some_and(|b| matches!(b.data, BaseData::Container(_)));
    let judged = match action {
        Action::Take { .. } | Action::Locked { .. } => true,
        Action::Open | Action::Unlock => container,
        _ => false,
    };
    judged && g.ownership_in(&sim.world, FormId(form_id)).is_some_and(|o| !g.counts_as_owner(FormId::PLAYER_REF, &o))
}

/// Whether a reference is furniture to sleep in (FURN marker flags).
fn is_bed(game: &fnv_game::Game, sim: &SimState, form_id: u32) -> bool {
    sim.base_of(form_id).and_then(|b| game.data.furniture.get(&b)).is_some_and(|f| f & fnv_game::package::furniture::SLEEP != 0)
}

/// Whether the target, a container to open or a body (or its ash pile) to search, holds
/// nothing the container menu would list (`menu::model::listing`: non-playable items are
/// not) [owner 2026-10-27: such a prompt says "[Empty]"]. A container's contents are
/// rolled here if it has not been touched yet, as opening it would roll them; a locked
/// one is not looked into. A body's weapon lying beside it (`World::dropped_beside`) is
/// listed in its loot menu, so it counts too (#1032).
pub(crate) fn holds_nothing(game: Option<&fnv_game::Game>, sim: &mut SimState, form_id: u32, action: &Action) -> bool {
    let holder = match action {
        Action::Search => game.and_then(|g| g.ash_pile_source(FormId(form_id))).unwrap_or(FormId(form_id)),
        Action::Open if sim.base_of(form_id).and_then(|b| sim.forms.get(b)).is_some_and(|b| matches!(b.data, BaseData::Container(_))) => FormId(form_id),
        _ => return false,
    };
    let forms = sim.forms;
    let unlisted = |item: FormId| !crate::menu::model::shown(forms, item, false);
    let Ok(s) = sim.world.get(holder) else { return false };
    if !s.inventory.as_ref().is_none_or(|inv| inv.iter().all(|(item, _)| unlisted(item))) {
        return false;
    }
    sim.world.dropped_beside(holder).into_iter().all(|r| sim.world.peek(r).is_none_or(|d| unlisted(d.base)))
}

/// Test aid: times (seconds on the world aids' clock, `crate::pause::WorldAidClock`) at
/// which E counts as pressed.
#[derive(Resource, Default)]
pub(crate) struct AutoActivate {
    times: Vec<f32>,
}

impl AutoActivate {
    /// Schedule an E press after a diagnostic replays its successful view [design: #2528,
    /// test_aid/activation_sweep.rs]. This still activates the current Target.
    pub(crate) fn test_press_at(&mut self, at: f32) {
        self.times.push(at);
    }

    fn from_env() -> AutoActivate {
        let times = std::env::var("NVF_PLAY_TEST_ACTIVATE")
            .map(|v| v.split(',').filter_map(|t| t.trim().parse().ok()).collect())
            .unwrap_or_default();
        AutoActivate { times }
    }

    /// Whether a time has come since the last call (each fires once).
    fn fire(&mut self, now: f32) -> bool {
        let before = self.times.len();
        self.times.retain(|&t| t > now);
        self.times.len() < before
    }
}

/// A water source's prompt name with the H2O a drink takes off (the player's Water Sources
/// Show H2O tweak): "Faucet (H2O -15)" [design: our own words, as the Pip-Boy's figures].
pub fn water_label(name: &str, h2o: Option<f64>) -> String {
    match h2o.filter(|a| a.abs() >= 0.5) {
        Some(a) => format!("{name} (H2O {:+.0})", a),
        None => name.to_string(),
    }
}

/// How long E is held to act under the player's Hold to Activate tweak, seconds [design].
pub const HOLD_ACTIVATE: f32 = 0.5;

/// Seconds between two sips from a water source (#5896) [hypothesis: the original paces
/// drinking, about one sip a second; observer check 5896-drinking-pace].
pub const SIP_SECONDS: f32 = 1.0;

/// The pace of drinking from water sources (#5896): a press drinks once, and no sooner
/// than [`SIP_SECONDS`] after the last sip, so tapping faster drinks no faster; Activate
/// held on the same water source drinks again every [`SIP_SECONDS`]. Before, every press
/// was a whole drink (presses 0.09 s apart in a report) and holding did nothing.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct SipPace {
    /// The water source of the last sip and when it was taken (seconds of `Time`).
    last: Option<(u32, f32)>,
}

impl SipPace {
    /// Whether the player drinks from `source` now: `pressed` Activate was pressed this
    /// frame, `down` it is held; `now` in seconds. A sip taken is remembered.
    pub fn sip(&mut self, source: u32, pressed: bool, down: bool, now: f32) -> bool {
        let ready = self.last.is_none_or(|(_, at)| now - at >= SIP_SECONDS);
        let held_on = down && self.last.is_some_and(|(id, _)| id == source);
        let drink = ready && (pressed || held_on);
        if drink {
            self.last = Some((source, now));
        }
        drink
    }

    /// Activate let go or the crosshair off the water: a hold no longer goes on drinking.
    pub fn release(&mut self) {
        if let Some((_, at)) = self.last {
            // Keeps the time, so a fresh press waits out the sip in progress.
            self.last = Some((u32::MAX, at));
        }
    }
}

/// Starts the next hold of Activate on water: the drink crime of the hold that ended counts
/// no more (`Game::end_drink_hold`, #5911).
fn end_drink_hold(script: &mut Option<bevy::prelude::ResMut<crate::script::ScriptState>>) {
    if let Some(rt) = script.as_mut().and_then(|s| s.rt.as_mut()) {
        rt.game.end_drink_hold();
    }
}

/// The kinds of target the player's Hold to Activate tweak asks E to be held on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HoldKinds {
    pub containers: bool,
    pub furniture: bool,
    pub water: bool,
}

impl HoldKinds {
    pub fn of(t: &fnv_game::tweaks::Tweaks) -> HoldKinds {
        HoldKinds { containers: t.hold_activate && t.hold_containers, furniture: t.hold_activate && t.hold_furniture, water: t.hold_activate && t.hold_water }
    }

    /// Whether E must be held on `t`: a container or a body to search, furniture, water.
    pub fn needs(&self, sim: &SimState, t: &Targeted) -> bool {
        let form = sim.base_of(t.form_id).and_then(|b| sim.forms.get(b));
        let base = form.as_deref().map(|b| &b.data);
        match &t.action {
            Action::Search => self.containers,
            Action::Open => self.containers && matches!(base, Some(BaseData::Container(_))),
            Action::Activate | Action::Sleep => self.furniture && matches!(base, Some(BaseData::Furniture)),
            Action::Drink => self.water,
            _ => false,
        }
    }
}

/// The clocks of the activate aid: time, the stopped-clock time and the world aids' clock
/// (each absent in tests that build without them).
pub(crate) type AidClocks<'w> = (Option<Res<'w, Time>>, Option<Res<'w, crate::pause::PlayClock>>, Option<Res<'w, crate::pause::WorldAidClock>>);

/// What E acts on: the target, a queued activation, VATS mode or the weapon wheel holding
/// the keys, the grab.
type ActivateFrom<'w> = (Res<'w, Target>, Option<ResMut<'w, ActivateNext>>, (Option<Res<'w, crate::vats_mode::VatsMode>>, Option<Res<'w, crate::weapon_wheel::WeaponWheel>>), Option<ResMut<'w, crate::grab::GrabState>>, Option<ResMut<'w, touch::TouchActivation>>);

fn recipe_request_count(script: Option<&crate::script::ScriptState>) -> usize {
    script.and_then(|s| s.rt.as_ref()).map_or(0, |rt| rt.game.recipe_requests.len())
}

/// [design] Classify refused activations in run logs so recipe menu requests and
/// pre-activation vetoes on scripted targets are reported accurately without masking
/// genuine destroyed-reference refusals.
fn log_refused_activation(target: &Targeted, script: Option<&mut crate::script::ScriptState>, sim: &mut SimState, recipes_before: usize) {
    let recipe_queued = recipe_request_count(script.as_deref()) > recipes_before;
    let id = FormId(target.form_id);
    let (destroyed, intercepted) = script.and_then(|s| s.rt.as_mut()).map_or((false, false), |rt| {
        crate::script::with_world(rt, sim, |rt| {
            let game = &rt.game;
            let destroyed = game.activation_refused(id);
            // For a reference with an OnActivate block, the other refusal is a
            // pre-activation veto. The callback may replay Activate on a later frame.
            let intercepted = !destroyed && !game.parent_activate_only(id)
                && game.ref_script(id).and_then(|s| game.data.script(s)).is_some_and(|u| u.has_block(fnv_game::game::event::ON_ACTIVATE));
            (destroyed, intercepted)
        })
    });
    if destroyed {
        info!("activate 0x{:08X} {}: destroyed or prevented, it cannot be activated", target.form_id, target.name);
        if recipe_queued {
            info!("activate 0x{:08X} {}: a script also queued a recipe menu request", target.form_id, target.name);
        }
    } else if recipe_queued {
        info!("activate 0x{:08X} {}: a script requested the recipe menu", target.form_id, target.name);
    } else if intercepted {
        info!("activate 0x{:08X} {}: a pre-activation script intercepted the default action", target.form_id, target.name);
    } else {
        info!("activate 0x{:08X} {}: default action refused", target.form_id, target.name);
    }
}

/// The seamless doors' state, the place the player is in, the staged place's physics world,
/// the crossing's clock, real time, and its hold on the controls (`crate::seamless`; absent
/// in tests that build without them).
type SeamlessDoor<'w> = (Option<ResMut<'w, crate::seamless::Staged>>, Option<Res<'w, crate::Location>>, Option<Res<'w, crate::phys::StagedPhys>>, Option<Res<'w, Time<Real>>>, Option<Res<'w, crate::seamless::fade::Held>>, Option<Res<'w, crate::control::IdleHold>>);

/// Activate (E) activates the target; the outcome's effects go out as messages.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(crate) fn activate(
    input: crate::bindings::ControlInput,
    (time, clock, world): AidClocks,
    auto: Option<ResMut<AutoActivate>>,
    (target, next, (vats, wheel), mut grab, mut touched): ActivateFrom,
    mut sim: ResMut<SimState>,
    play: Res<PlayWorld>,
    mut hud: ResMut<HudMessage>,
    mut travel: MessageWriter<TravelRequest>,
    mut open: MessageWriter<OpenContainer>,
    mut changed: MessageWriter<RefChanged>,
    (mut sit, mut sounds, mut terminals, mut lockpicks): (
        MessageWriter<crate::furniture::UseFurniture>,
        MessageWriter<crate::world_sounds::Activated>,
        MessageWriter<crate::terminal::OpenTerminal>,
        MessageWriter<crate::lockpick::OpenLockpick>,
    ),
    (mut seat, mut steal, mut ui, mut screen): (ResMut<crate::furniture::PlayerSeat>, MessageWriter<crate::pickpocket::OpenPickpocket>, MessageWriter<crate::ui_sounds::UiSound>, Option<ResMut<crate::loading::Loading>>),
    script: Option<ResMut<crate::script::ScriptState>>,
    locks: Option<Res<crate::control::ControlLocks>>,
    stats: Option<ResMut<crate::control::LockStats>>,
    (mut mines, mut disarm_rolls, mut hold, mut used, (match_tables, match_extra, p2c, p3b, player), mut bottles, mut sips, (mut staged, location, staged_phys, real, crossing_hold, idle_hold)): (Option<ResMut<crate::mines::Mines>>, Local<u64>, Local<Option<(u32, f32, bool)>>, Option<ResMut<Messages<crate::ItemUsed>>>, (Option<Res<crate::coop_tables::Tables>>, Option<Res<crate::extra_games::ExtraGames>>, Option<Res<crate::codemod_p2c::Phase2cBridge>>, Option<Res<crate::codemod_p3b::Phase3bBridge>>, Option<Res<Player>>), Option<MessageWriter<crate::drink_world::BottleUsed>>, Local<SipPace>, SeamlessDoor),
) {
    // A reference queued by a lock just opened, or by the perks' choice list answered
    // with the default action: activated as if E were pressed on it.
    let mut script = script;
    let touched=touched.as_deref_mut().and_then(|t|t.take_ready(&input))
        .filter(|_|!input.just_pressed(crate::bindings::Control::Activate));
    let again = script.as_mut().and_then(|s| s.rt.as_mut()).and_then(|rt| rt.activate_again.take()).map(|f| (f.0, "the perks' choice list chose its default action"));
    let queued = next.and_then(|mut n| n.0.take()).map(|id| (id, "its lock was just opened")).or(again).and_then(|(id, why)| {
        let (name, action) = describe(&sim, play.index, id)?;
        info!("activate 0x{id:08X} {name}: {why}");
        Some(Targeted { form_id: id, name, action, distance: 0.0, source: Source::Bounds, crime: false, empty: false, through: None })
    });
    // A press held off because the target can be held (`crate::grab`): activated now
    // that E came up before the hold picked it up.
    let tapped = grab.as_mut().and_then(|g| g.released_tap(input.pressed(crate::bindings::Control::Activate)));
    let queued = queued.or(tapped);
    let hold_dt = time.as_ref().map_or(0.0, |t| t.delta_secs());
    let elapsed = time.as_ref().map_or(0.0, |t| t.elapsed_secs());
    let fired = match (auto, time.as_ref()) {
        // The aids' clock goes on while a menu holds the picture (`crate::pause`); a world
        // aid, it waits for the scripts with NVF_PLAY_AIDS_FROM_SCRIPTS (`WorldAidClock`).
        (Some(mut a), Some(t)) => {
            let now = t.elapsed_secs() + clock.map_or(0.0, |c| c.stopped_secs());
            world.map_or(Some(now), |w| w.at(now)).is_some_and(|now| a.fire(now))
        }
        _ => false,
    };
    // The player's Hold to Activate tweak: on the kinds it names E must be held
    // [`HOLD_ACTIVATE`] before it acts [design: docs/design/tweaks.md].
    let kinds = script.as_ref().and_then(|s| s.rt.as_ref()).map(|rt| HoldKinds::of(&rt.game.tweaks)).unwrap_or_default();
    let needs_hold = target.0.as_ref().filter(|t| kinds.needs(&sim, t));
    let mut pressed_now = input.just_pressed(crate::bindings::Control::Activate);
    if let Some(t) = needs_hold {
        let dt = hold_dt;
        let down = input.pressed(crate::bindings::Control::Activate);
        pressed_now = false;
        match hold.as_mut() {
            Some((id, secs, done)) if *id == t.form_id && down => {
                *secs += dt;
                if !*done && *secs >= HOLD_ACTIVATE {
                    *done = true;
                    pressed_now = true;
                    info!("activate 0x{:08X} {}: held {:.2} s (tweak)", t.form_id, t.name, *secs);
                }
            }
            _ if input.just_pressed(crate::bindings::Control::Activate) => *hold = Some((t.form_id, 0.0, false)),
            _ => *hold = None,
        }
    } else {
        *hold = None;
    }
    // Drinking is paced, and goes on while Activate is held on the water ([`SipPace`],
    // #5896). After the Hold to Activate tweak: its completed hold is the press.
    match target.0.as_ref().filter(|t| t.action == Action::Drink && queued.is_none() && touched.is_none() && !fired) {
        Some(t) => {
            let down = input.pressed(crate::bindings::Control::Activate);
            let now = elapsed;
            let pressed = pressed_now;
            pressed_now = sips.sip(t.form_id, pressed, down && needs_hold.is_none(), now);
            if pressed && !pressed_now {
                debug!("activate 0x{:08X} {}: still drinking ({SIP_SECONDS} s a sip)", t.form_id, t.name);
            } else if pressed_now && !pressed {
                info!("activate 0x{:08X} {}: Activate held, the player drinks again", t.form_id, t.name);
            }
            // A new press, or Activate let go, ends the hold whose crime was counted.
            if pressed || !down {
                end_drink_hold(&mut script);
            }
            if !down {
                sips.release();
            }
        }
        None => {
            end_drink_hold(&mut script);
            sips.release();
        }
    }
    // Quick Loot has Activate while its list shows (it takes); its Wait asks for the
    // full menu, activated here as Activate would (`crate::quick_loot`) [design,
    // #2933].
    let full = crate::quick_loot::take_full_request();
    if full || crate::quick_loot::holds_input() {
        pressed_now = full;
        *hold = None;
    }
    if !pressed_now && !fired && queued.is_none() && touched.is_none() {
        return;
    }
    // VATS mode has Activate for itself (it fires the marks, docs/design/vats-mode.md §11.5).
    if vats.is_some_and(|v| v.holds_input()) {
        return;
    }
    // Nor while the weapon wheel is open (docs/design/weapon-wheel.md §5).
    if wheel.is_some_and(|w| w.holds_input()) {
        return;
    }
    // A seamless door is moving the player (`crate::seamless`): nothing is activated
    // until the crossing is over [design, #5771]. Before the scripts' locks: the crossing
    // holds the movement group too (`seamless::fade::HELD`), and E then is not a script's
    // lock turning it down, nor counted as one.
    if staged.as_deref().is_some_and(|s| s.crossing()) {
        info!("activate: ignored, a seamless door is moving the player");
        return;
    }
    // Scripts turned the player's movement off: world objects cannot be activated
    // [documented: GECK wiki DisablePlayerControls, MovementFlag]. The crossing's hold may
    // outlast it by a frame; that is the crossing's, not a script's (#5771).
    if locks.is_some_and(|l| l.movement) {
        let by = crate::seamless::fade::lock_holder(crossing_hold.as_deref(), idle_hold.as_deref(), crate::control::group::MOVEMENT);
        info!("activate: ignored, {} (movement)", by.why());
        if let (Some(mut s), crate::seamless::fade::LockHolder::Script) = (stats, by) {
            s.held[crate::control::group::MOVEMENT] += 1;
        }
        return;
    }
    let Some(t) = queued.as_ref().or(touched.as_ref()).or(target.0.as_ref()) else {
        // On furniture with nothing under the crosshair (lying on a bed, the bed is out
        // of view): Activate gets up [design].
        // (Not under the player's Activate Doesn't Stand Up tweak, docs/design/tweaks.md.)
        seat.leave |= seat.hold.is_some() && !crate::tweaks::SEAT_KEEPS_ON_ACTIVATE.load(std::sync::atomic::Ordering::Relaxed);
        return;
    };
    // A code mod's own prompt (a mod vehicle's seat or trunk): no reference to activate,
    // the mod takes the key itself.
    if t.source == Source::Mod {
        return;
    }
    // E pressed on something the player can hold: a tap activates it when E comes up,
    // a hold picks it up (`crate::grab`, docs/spec-notes/grab.md §2).
    // With a controller and Grab (Hold) on a binding of its own (`crate::bindings::SPLITS`),
    // Activate activates at once and that binding grabs [design: the split holds].
    if queued.is_none() && touched.is_none() && !fired && !full && !input.bindings.split_moved(crate::bindings::Control::ActivateGrab) {
        if let Some(g) = grab.as_mut().filter(|g| g.holdable(t.form_id) && g.tap.is_none()) {
            let candidate = g.candidate.expect("holdable has a candidate");
            g.tap = Some(crate::grab::Tap { target: Some(t.clone()), candidate, held: 0.0 });
            return;
        }
    }
    // A downed co-op player: the revive takes E (`nvforever`'s `coop.rs`).
    if matches!(t.action, Action::Revive { .. }) {
        return;
    }
    // Another player (co-op): the interaction wheel takes E (`crate::coop_social`).
    if t.action == Action::Player {
        return;
    }
    // Code Mods 0.3 Pillar 2 (`world-builder`): `[E]` Zero-ESP door portal transition.
    if let Some(ref bridge3b) = p3b {
        if (fnv_codemod::phase3b::CODEMOD_DOOR_PORTAL_FORM_BASE
            ..fnv_codemod::phase3b::CODEMOD_DOOR_PORTAL_FORM_END)
            .contains(&t.form_id)
        {
            let loc = location.as_deref().copied().unwrap_or(crate::Location {
                world: 0x000D_A726,
                interior: None,
            });
            if let Some(p) = player.as_deref() {
                if bridge3b.activate_interaction(t.form_id, loc, p.eye(), REACH) {
                    return;
                }
            }
            let (feet, heading_deg) = player
                .as_deref()
                .map(|p| (p.feet, p.heading.to_degrees()))
                .unwrap_or(([0.0; 3], 0.0));
            if let Some(dest_travel) =
                bridge3b.activate_portal(t.form_id, loc, feet, heading_deg)
            {
                travel.write(TravelRequest(dest_travel));
            }
            return;
        }
    }
    // Code Mods 0.2 Phase 2C: custom `[E]` activator prompts & programmatic dialogue roots.
    if let Some(ref bridge2c) = p2c {
        let base_id = sim.base_of(t.form_id).map(|f| f.0);
        let guest_ref_id = bridge2c.resolve_bridge_ref(t.form_id);
        if let Some(prompt) = bridge2c.activator_prompt(t.form_id, base_id) {
            if let Some(rt) = script.as_mut().and_then(|s| s.rt.as_mut()) {
                crate::codemods::dispatch_custom_activate(
                    rt,
                    &mut sim,
                    prompt.owner.mod_id.to_string(),
                    guest_ref_id,
                    FormId::PLAYER_REF.0,
                );
            }
            return;
        }
        if let Some(root) = bridge2c.find_dialogue_root(t.form_id, base_id, None) {
            if let Some(rt) = script.as_mut().and_then(|s| s.rt.as_mut()) {
                let speaker_name = sim
                    .base_of(t.form_id)
                    .and_then(|b| sim.name(b))
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| t.name.clone());
                let evaluated = crate::script::with_world(rt, &mut sim, |rt| {
                    root.choices
                        .iter()
                        .map(|c| crate::codemod_p2c::evaluate_dialogue_choice(c, &mut rt.game))
                        .collect::<Vec<_>>()
                });
                bridge2c.set_active_dialogue(Some(crate::codemod_p2c::ActiveCodemodDialogue {
                    owner_mod_id: root.owner.mod_id.to_string(),
                    root_token: Some(root.token.get()),
                    npc: guest_ref_id,
                    speaker_name,
                    node_id: root.node_id,
                    line_text: Some(root.greeting),
                    line_remaining: 0.0,
                    choices: evaluated,
                    selected: 0,
                    close_after_line: false,
                }));
            }
            return;
        }
    }
    if let Action::HostOnly { host } = &t.action {
        info!("activate 0x{:08X} {}: in another player's conversation, or its talk is the host's: wait for {host}", t.form_id, t.name);
        hud.show(trf("Wait for {host}", &[("host", host)]));
        return;
    }
    // An actor shown by name only (hostile, or a creature with nothing to say): E does
    // nothing (playtest list 4, item 19) except:
    // - open the perks' choices, if they offer any on it now (Robotics Expert's, #3479);
    // - for a non-hostile creature shown by name only (`Action::Name`) whose script has
    //   an OnActivate block (e.g. CRBrahminScript brahmin pushing, #3669), run its
    //   OnActivate block while keeping the default activation behind it "nothing".
    // Hostile actors keep #2536's rule.
    if matches!(t.action, Action::Name | Action::Hostile) {
        if crate::script::choices_by_hand(script.as_deref_mut(), &mut sim, t.form_id) {
            return;
        }
        if t.action == Action::Name {
            let recipes_before = recipe_request_count(script.as_deref());
            if let Some(done) = crate::script::script_activate_by_hand(script.as_deref_mut(), &mut sim, t.form_id) {
                match done {
                    Ok(crate::script::ByHand::Script) => {
                        sounds.write(crate::world_sounds::Activated { reference: t.form_id });
                        info!("activate 0x{:08X} {} ({}): its script's OnActivate ran", t.form_id, t.name, t.action.label());
                    }
                    Ok(crate::script::ByHand::Refused) => {
                        log_refused_activation(t, script.as_deref_mut(), &mut sim, recipes_before);
                    }
                    Ok(crate::script::ByHand::Talk(_)) => {
                        info!("activate 0x{:08X} {} ({}): a conversation started", t.form_id, t.name, t.action.label());
                    }
                    Ok(crate::script::ByHand::Greeted) => {
                        info!("activate 0x{:08X} {} ({}): it said its greeting, no conversation", t.form_id, t.name, t.action.label());
                    }
                    Ok(crate::script::ByHand::Woken(_)) => {
                        info!("activate 0x{:08X} {} ({}): asleep, it wakes and gets up before talking", t.form_id, t.name, t.action.label());
                    }
                    Ok(crate::script::ByHand::Wheel) => {
                        info!("activate 0x{:08X} {} ({}): the companion wheel opened", t.form_id, t.name, t.action.label());
                    }
                    Ok(_) => {}
                    Err(e) => {
                        warn!("activate 0x{:08X} {}: {e}", t.form_id, t.name);
                        hud.show(format!("{}: {e}", t.name));
                    }
                }
                return;
            }
        }
        // [design, #7757] Keep scripted activation even when the guest has no conversation.
        if t.action == Action::Name && guest_cannot_talk(script.as_deref_mut().and_then(|s| s.rt.as_mut()).map(|rt| &rt.game), &sim, t.form_id) {
            info!("activate 0x{:08X} {}: a co-op guest has nothing to trade or use with them: nothing to do", t.form_id, t.name);
            return;
        }
        info!("activate 0x{:08X} {}: nothing to do ({})", t.form_id, t.name, if t.action == Action::Hostile { "hostile" } else { "name only" });
        return;
    }
    if t.action == Action::Steal {
        let refusal = script.as_deref_mut().and_then(|s| s.rt.as_mut()).map(|rt| crate::script::with_world(rt, &mut sim, |rt| rt.game.pickpocket_refusal(FormId(t.form_id))));
        match refusal {
            Some(None) => {
                info!("activate 0x{:08X} {} (Steal): its pocket opens", t.form_id, t.name);
                steal.write(crate::pickpocket::OpenPickpocket { victim: t.form_id });
            }
            Some(Some(fnv_game::pickpocket::Refusal::CaughtBefore)) => {
                let line = crate::pickpocket::caught_before_line(&sim, &t.name);
                info!("activate 0x{:08X} {} (Steal): refused, {line}", t.form_id, t.name);
                hud.show(line);
            }
            _ => info!("activate 0x{:08X} {} (Steal): it cannot be pickpocketed now", t.form_id, t.name),
        }
        return;
    }
    if t.action == Action::Inaccessible {
        info!("activate 0x{:08X} {}: nothing to do (an inaccessible door)", t.form_id, t.name);
        return;
    }
    // A darts board, a Five Finger Fillet knife or a pool table in a co-op session with the
    // extra games on: the co-op match opens on the activation (`crate::minigames`,
    // `crate::pool`), the mod's own script is left alone. Single player never gets here.
    if crate::coop_tables::native_on(match_tables.as_deref(), match_extra.as_deref()) && crate::minigames::claims(&sim, t.form_id) {
        sounds.write(crate::world_sounds::Activated { reference: t.form_id });
        info!("activate 0x{:08X} {}: a co-op match table, played natively", t.form_id, t.name);
        return;
    }
    // A drinking contest's bottle: the contest's stake page (`crate::drink_world`), never taken
    // or drunk from.
    if fnv_game::drink_table::bar_of_bottle(FormId(t.form_id)).is_some() {
        info!("activate 0x{:08X} {}: a drinking contest's bottle", t.form_id, t.name);
        if let Some(b) = bottles.as_mut() {
            b.write(crate::drink_world::BottleUsed { bottle: t.form_id });
        }
        return;
    }
    // The player's tweak: a Stimpak gets a knocked-out companion up [design: docs/design/tweaks.md].
    if t.action == Action::ReviveCompanion {
        let done = script.as_deref_mut().and_then(|s| s.rt.as_mut()).map(|rt| crate::script::with_world(rt, &mut sim, |rt| rt.game.revive(FormId(t.form_id))));
        match done {
            Some(Ok(())) => info!("activate 0x{:08X} {} (Revive): a Stimpak used, they get up (tweak)", t.form_id, t.name),
            Some(Err(fnv_game::unconscious::ReviveRefusal::NoStimpak)) => {
                info!("activate 0x{:08X} {} (Revive): no Stimpak (tweak)", t.form_id, t.name);
                hud.show(REVIVE_NEEDS_STIMPAK.to_string());
            }
            _ => info!("activate 0x{:08X} {} (Revive): they cannot be revived now", t.form_id, t.name),
        }
        return;
    }
    // The player's tweak: a mine's disarm is a roll on the player's skill against the
    // mine's skill requirement, and a failed one may set it off [design: docs/design/tweaks.md].
    if t.action == Action::Disarm {
        let item = sim.base_of(t.form_id).and_then(|b| sim.forms.get(b)).and_then(|b| match b.data {
            BaseData::Projectile { item, .. } => item,
            _ => None,
        });
        let chances = item.zip(script.as_deref_mut().and_then(|s| s.rt.as_mut())).and_then(|(item, rt)| crate::script::with_world(rt, &mut sim, |rt| rt.game.disarm_chances(item)));
        if let Some((disarm, explode)) = chances {
            let mut roll = || {
                *disarm_rolls = disarm_rolls.wrapping_add(0x9E37_79B9_7F4A_7C15 ^ u64::from(t.form_id));
                let mut z = *disarm_rolls;
                z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
                z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
                ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64 * 100.0
            };
            if roll() >= disarm {
                if roll() < explode {
                    info!("activate 0x{:08X} {}: the disarm fails and sets it off ({disarm:.0} % to disarm, {explode:.0} % to go off; tweak)", t.form_id, t.name);
                    if let Some(m) = mines.as_mut() {
                        m.set_off.push(FormId(t.form_id));
                    }
                } else {
                    info!("activate 0x{:08X} {}: the disarm fails ({disarm:.0} % to disarm; tweak)", t.form_id, t.name);
                    hud.show(crate::tweaks::DISARM_FAILED_LINE.to_string());
                }
                return;
            }
        }
    }
    // The actor's place before, to put back if a teleport cannot be followed.
    let before = sim.world.peek(FormId::PLAYER_REF).map(|p| (p.cell, p.pos, p.rot));
    // The player's Quick Use tweak: Shift held as an item is taken [design: docs/design/tweaks.md].
    let quick = script.as_ref().and_then(|s| s.rt.as_ref()).is_some_and(|rt| rt.game.tweaks.quick_use) && input.keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);
    // Picked through bars or a fence (#3233, [`see_through`]): E only opens the
    // conversation; no OnActivate block, perks' choices, companion wheel or waking.
    if let Some(bars) = t.through {
        match crate::script::talk_by_hand(script.map(|s| s.into_inner()), &mut sim, t.form_id) {
            Ok(crate::script::ByHand::Talk(_)) => info!("activate 0x{:08X} {} (Talk through 0x{bars:08X}): a conversation started", t.form_id, t.name),
            Ok(crate::script::ByHand::Greeted) => info!("activate 0x{:08X} {} (Talk through 0x{bars:08X}): it said its greeting, no conversation", t.form_id, t.name),
            Ok(_) => info!("activate 0x{:08X} {} (Talk through 0x{bars:08X}): no conversation", t.form_id, t.name),
            Err(e) => {
                info!("activate 0x{:08X} {} (Talk through 0x{bars:08X}): no conversation: {e}", t.form_id, t.name);
                hud.show(format!("{} has nothing to say", t.name));
            }
        }
        return;
    }
    let mut script = script.map(|s| s.into_inner());
    // With seamless doors on (`crate::seamless`) a load door goes through with no loading
    // screen [design, #5771]: one whose far side can be staged with its teleport deferred
    // (the crossing moves the player: a cut when its far side is ready, else the black held
    // until it is), any other behind black, as is one into a place the renderer does not
    // draw ahead (`Staged::declined`).
    let way = match (staged.as_deref().filter(|s| s.on), location.as_deref()) {
        (Some(s), Some(here)) => crate::seamless::stage::stageable(&sim, &play, *here, t.form_id)
            .map(|w| w.and_then(|l| if s.declined.contains(&l.dest) { Err("the renderer does not draw its far side ahead") } else { Ok(l) })),
        _ => None,
    };
    let deferred = matches!(way, Some(Ok(_)));
    let recipes_before = recipe_request_count(script.as_deref());
    let done = if deferred {
        crate::script::activate_by_hand_deferred(script.as_deref_mut(), &mut sim, t.form_id)
    } else {
        crate::script::activate_by_hand(script.as_deref_mut(), &mut sim, t.form_id)
    };
    let a = match done {
        Ok(crate::script::ByHand::Default(a)) => {
            // Locked: nothing opened, so no open or activation sound; the lock's own
            // sound comes from the lockpicking menu (#6980).
            if !matches!(a.outcome, Outcome::Locked { .. }) {
                sounds.write(crate::world_sounds::Activated { reference: t.form_id });
            }
            if t.action == Action::Drink {
                info!("activate 0x{:08X} {}: the player drinks from it", t.form_id, t.name);
            }
            a
        }
        Ok(crate::script::ByHand::Script) => {
            sounds.write(crate::world_sounds::Activated { reference: t.form_id });
            info!("activate 0x{:08X} {} ({}): its script's OnActivate ran", t.form_id, t.name, t.action.label());
            return;
        }
        Ok(crate::script::ByHand::Talk(_)) => {
            // The dialogue screen opens (`crate::dialogue`).
            info!("activate 0x{:08X} {} ({}): a conversation started", t.form_id, t.name, t.action.label());
            return;
        }
        Ok(crate::script::ByHand::Woken(_)) => {
            info!("activate 0x{:08X} {} ({}): asleep, it wakes and gets up before talking", t.form_id, t.name, t.action.label());
            return;
        }
        Ok(crate::script::ByHand::Wheel) => {
            info!("activate 0x{:08X} {} ({}): the companion wheel opened", t.form_id, t.name, t.action.label());
            return;
        }
        Ok(crate::script::ByHand::Choices) => {
            info!("activate 0x{:08X} {} ({}): the perks' choice list opened", t.form_id, t.name, t.action.label());
            return;
        }
        Ok(crate::script::ByHand::Refused) => {
            log_refused_activation(t, script.as_deref_mut(), &mut sim, recipes_before);
            return;
        }
        Ok(crate::script::ByHand::Greeted) => {
            // Heard and shown like a SayTo line; the player stays free.
            info!("activate 0x{:08X} {} ({}): it said its greeting, no conversation", t.form_id, t.name, t.action.label());
            return;
        }
        Err(e) => {
            warn!("activate 0x{:08X} {}: {e}", t.form_id, t.name);
            hud.show(format!("{}: {e}", t.name));
            return;
        }
    };
    info!("activate 0x{:08X} {} ({}): {:?}", t.form_id, t.name, t.action.label(), a);
    // Quick Use: a weapon taken goes in hand, an aid item is used, apparel but armour goes
    // on, as its hotkey would (`crate::hotkeys::use_slot`) [design: docs/design/tweaks.md].
    if let (true, Outcome::PickedUp { item, .. }) = (quick, &a.outcome) {
        let armour = sim.forms.item(*item).is_some_and(|i| i.kind == ItemKind::Armor && i.armor_dt.is_some_and(|dt| dt > 0.0));
        if !armour {
            let allowed = match script.as_deref_mut().and_then(|s| s.rt.as_mut()).filter(|rt| rt.game.has_pre_activate_inventory_handlers()) {
                Some(rt) => crate::script::with_world(rt, &mut sim, |rt| rt.game.pre_activate_inventory_item(FormId::PLAYER_REF, *item, 0, true)),
                None => true,
            };
            if allowed {
                let r = crate::hotkeys::use_live_slot(&mut sim, script, Some(crate::hotkeys::Slot::new(item.0, 0)));
                if let crate::hotkeys::Used::UsedUp(u) = r {
                    if let Some(m) = used.as_mut() {
                        m.write(crate::ItemUsed { item: u.0, limb: None });
                    }
                }
                info!("activate 0x{:08X} {}: quick use: {} (tweak)", t.form_id, t.name, r.describe(&t.name));
            } else {
                info!("activate 0x{:08X} {}: quick use prevented by script", t.form_id, t.name);
            }
        }
    }
    // Opened with the player's key: the lock's opening sound, as a picked lock's
    // (`crate::lockpick`) [owner 2026-10-27; hypothesis: the original's sound for a key].
    if a.unlocked_with.is_some() {
        info!("activate 0x{:08X} {}: unlocked with the key, the unlock sound plays", t.form_id, t.name);
        ui.write(crate::ui_sounds::UiSound { menu: crate::ui_sounds::UiMenu::Lockpick, event: crate::ui_sounds::UiEvent::Unlocked });
    }
    // Furniture's default activation: the player uses it (`crate::furniture`).
    let furniture = sim.base_of(t.form_id).and_then(|b| sim.forms.get(b)).is_some_and(|b| matches!(b.data, BaseData::Furniture));
    if furniture && matches!(a.outcome, Outcome::Activated) {
        sit.write(crate::furniture::UseFurniture { reference: t.form_id });
        return;
    }
    // A terminal's default activation: its screen opens (`crate::terminal`).
    let terminal = sim.base_of(t.form_id).and_then(|b| sim.forms.get(b)).is_some_and(|b| &b.sig == b"TERM");
    if terminal && matches!(a.outcome, Outcome::Activated) {
        terminals.write(crate::terminal::OpenTerminal { reference: t.form_id });
        return;
    }
    // Locked, without the key: the lockpicking menu, or a line saying why not
    // (`crate::lockpick`, docs/spec-notes/lockpicking.md §4).
    if matches!(a.outcome, Outcome::Locked { .. }) {
        lockpicks.write(crate::lockpick::OpenLockpick { reference: t.form_id });
        return;
    }
    let name_of = |id: FormId| sim.name(id).map_or_else(|| id.to_string(), std::borrow::Cow::into_owned);
    let mut effects = outcome::effects(&a, t.form_id, &t.name, play.index, name_of);
    if t.action == Action::Drink {
        outcome::drank(&mut effects);
    }
    // Deferred through a seamless door: the crossing moves the player, so no travel and
    // no loading screen, and the pose stays as it was until then.
    let crossing = deferred && matches!(a.outcome, Outcome::Teleported { .. });
    if crossing {
        effects.retain(|e| !matches!(e, Effect::Travel { .. }));
    }
    let travels = effects.iter().any(|e| matches!(e, Effect::Travel { .. }));
    if matches!(a.outcome, Outcome::Teleported { .. }) && !travels {
        if let (Some((cell, pos, rot)), Ok(p)) = (before, sim.world.get(FormId::PLAYER_REF)) {
            (p.cell, p.pos, p.rot) = (cell, pos, rot);
        }
    }
    match (way, staged.as_deref_mut()) {
        (Some(Ok(link)), Some(s)) if crossing => {
            // A building's other door into the place staged and ready: a cut through it too
            // when the staging holds its arrival (`Staged::pass_to`).
            let physics = staged_phys.as_deref().and_then(|p| p.0.as_deref()).is_some_and(|p| p.ready_around(link.arrival.0));
            s.pass_to(&link, physics);
            match s.cross(link, real.as_ref().map_or(0.0, |clock| clock.elapsed_secs())) {
                crate::seamless::SwapMode::Cut => info!("seamless: door 0x{:08X} cuts to {:?}", t.form_id, link.dest),
                crate::seamless::SwapMode::Held => info!("seamless: door 0x{:08X} holds black into {:?} ({})", t.form_id, link.dest, s.why_held(t.form_id, link.dest)),
            }
        }
        (Some(Err(why)), _) if travels => {
            if let Some(s) = screen.as_deref_mut() {
                s.black_next = true;
            }
            info!("seamless: door 0x{:08X} travels behind black ({why})", t.form_id);
        }
        _ => {}
    }
    for e in effects {
        match e {
            Effect::RefChanged(form_id) => {
                let change = match &a.outcome {
                    Outcome::PickedUp { item, count, .. } if form_id == t.form_id => RefChanged {
                        transfer: Some((*item, *count)),
                        ..RefChanged::picked_up(form_id, FormId::PLAYER_REF.0)
                    },
                    _ => RefChanged::new(form_id),
                };
                changed.write(change);
            }
            Effect::Travel { world, interior, feet, heading_deg } => {
                let to = match (interior, world) {
                    (Some(c), _) => format!("interior 0x{c:08X}"),
                    (None, Some(w)) => format!("worldspace 0x{w:08X}"),
                    (None, None) => "the worldspace".to_string(),
                };
                info!("travel to {to} at {feet:?} heading {heading_deg:.1}");
                // The player's own trip through a load door (`Loading::arriving`).
                if let Some(s) = screen.as_deref_mut() {
                    s.arriving = true;
                }
                travel.write(TravelRequest(Travel { world, interior, feet, heading_deg, pitch_deg: None }));
            }
            Effect::OpenContainer(container) => {
                open.write(OpenContainer { container });
            }
            Effect::Message(m) => {
                info!("message: {m}");
                hud.show(m);
            }
        }
    }
}

// ---- visual sync -----------------------------------------------------------------

type NewVisuals<'w, 's> = Query<'w, 's, (&'static RefVisual, &'static mut Visibility), Added<RefVisual>>;
type AllVisuals<'w, 's> = Query<'w, 's, (&'static RefVisual, &'static mut Visibility)>;

/// Whether a reference is drawn: present in the simulation ([`SimState::present`]) and not
/// culled by its critical stage (GooEnd, DisintegrateEnd: `fnv_game::Game::culled`). A
/// hidden actor has no hit volume (`crate::hitvol`) and its corpse leaves the physics world
/// (nvforever `ragdoll.rs`): "cull its 3D, and remove its Havok data" [documented: GECK
/// wiki SetCriticalStage].
pub fn drawn(sim: &SimState, script: Option<&crate::script::ScriptState>, id: u32) -> bool {
    sim.present(id) && !script.and_then(|s| s.rt.as_ref()).is_some_and(|rt| rt.game.culled(FormId(id)))
}

/// Whether a `RefChanged` entry should emit its own `info!` line: always for live
/// changes (`!all_restored`) and for any restored reference that actually updated drawn
/// render entities (`updated > 0`). Restored references in unloaded cells (`updated == 0`)
/// are counted into a single summary `info!` line so loading a mature save does not flood
/// the log with tens of thousands of no-op lines.
fn log_ref_change_individually(all_restored: bool, updated: usize) -> bool {
    !all_restored || updated > 0
}

/// Hide or show `RefVisual` entities from the simulation's state ([`drawn`]): every entity
/// of a reference named by `RefChanged`, and new entities as cells stream in (a taken item
/// must not come back when its cell reloads).
pub fn sync_visuals(
    sim: Res<SimState>,
    script: Option<Res<crate::script::ScriptState>>,
    mut changes: MessageReader<RefChanged>,
    mut visuals: ParamSet<(NewVisuals, AllVisuals)>,
    index: Option<Res<VisualRootCache>>,
    mut present: Local<HashMap<u32, bool>>,
    mut changed: Local<HashMap<u32, (usize, bool)>>,
) {
    let script = script.as_deref();
    {
        let mut p0 = visuals.p0();
        if !p0.is_empty() {
            present.clear();
            for (r, mut v) in &mut p0 {
                if !*present.entry(r.0).or_insert_with(|| drawn(&sim, script, r.0)) {
                    v.set_if_neq(Visibility::Hidden);
                }
            }
        }
    }
    if changes.is_empty() {
        return;
    }
    changed.clear();
    for m in changes.read() {
        changed
            .entry(m.form_id)
            .and_modify(|(_, all_restored)| *all_restored &= m.restored)
            .or_insert((0, m.restored));
    }
    if changed.is_empty() {
        return;
    }
    let mut all = visuals.p1();
    if let Some(index) = index {
        for (&id, (n, _)) in &mut *changed {
            let target = if drawn(&sim, script, id) { Visibility::Inherited } else { Visibility::Hidden };
            for &entity in index.entities(id) {
                let Ok((visual, mut visibility)) = all.get_mut(entity) else { continue };
                if visual.0 == id {
                    visibility.set_if_neq(target);
                    *n += 1;
                }
            }
        }
    } else {
        // Standalone callers can run this system without the activation plugin.
        for (r, mut v) in &mut all {
            if let Some((n, _)) = changed.get_mut(&r.0) {
                v.set_if_neq(if drawn(&sim, script, r.0) { Visibility::Inherited } else { Visibility::Hidden });
                *n += 1;
            }
        }
    }
    let mut restored_unloaded = 0usize;
    for (&id, &(n, all_restored)) in &*changed {
        let how = if !sim.present(id) {
            "gone"
        } else if drawn(&sim, script, id) {
            "present"
        } else {
            "culled (critical stage)"
        };
        if log_ref_change_individually(all_restored, n) {
            info!("reference 0x{id:08X} {how}: {n} render entities updated");
        } else {
            restored_unloaded += 1;
            debug!("reference 0x{id:08X} {how}: 0 render entities updated");
        }
    }
    if restored_unloaded > 0 {
        info!("references restored from save: {restored_unloaded} not drawn (0 render entities updated)");
    }
}

#[cfg(test)]
mod guest_talk_tests {
    use super::*;
    use crate::script::ScriptState;
    use fnv_esm::raw::{write_subrecords, Subrecord};
    use fnv_sim::{SimConfig, World};

    const GUEST_CELL: u32 = 0x200;
    const GUEST_NPC_BASE: u32 = 0x171;
    const GUEST_NPC_REF: u32 = 0x30C;
    const GUEST_CREA_BASE: u32 = 0x172;
    const GUEST_CREA_REF: u32 = 0x30D;

    fn sub(sig: &[u8; 4], data: impl Into<Vec<u8>>) -> Subrecord {
        Subrecord { sig: *sig, data: data.into(), extended: false }
    }

    fn record(sig: &[u8; 4], id: u32, flags: u32, subs: &[Subrecord]) -> Vec<u8> {
        let body = write_subrecords(subs);
        [&sig[..], &(body.len() as u32).to_le_bytes(), &flags.to_le_bytes(), &id.to_le_bytes(), &[0; 4], &15u16.to_le_bytes(), &[0; 2], &body].concat()
    }

    fn grup(label: [u8; 4], gtype: i32, body: &[u8]) -> Vec<u8> {
        [&b"GRUP"[..], &((24 + body.len()) as u32).to_le_bytes(), &label, &gtype.to_le_bytes(), &[0; 8], body].concat()
    }

    #[test]
    fn guest_cannot_talk_respects_party_mode_and_actor_kind() {
        let hedr = [1.34f32.to_le_bytes(), 0u32.to_le_bytes(), 0x2000u32.to_le_bytes()].concat();
        let mut bytes = record(b"TES4", 0, 1, &[sub(b"HEDR", hedr)]);
        bytes.extend(grup(*b"NPC_", 0, &record(b"NPC_", GUEST_NPC_BASE, 0, &[sub(b"EDID", *b"TestGuestNpc\0"), sub(b"FULL", *b"Townsperson\0"), sub(b"ACBS", [0u8; 24])])));
        bytes.extend(grup(*b"CREA", 0, &record(b"CREA", GUEST_CREA_BASE, 0, &[sub(b"EDID", *b"TestGuestCrea\0"), sub(b"FULL", *b"Critter\0"), sub(b"ACBS", [0u8; 24])])));
        let cell_rec = record(b"CELL", GUEST_CELL, 0, &[sub(b"EDID", *b"GuestNpcCell\0"), sub(b"DATA", [1u8])]);
        let achr = record(b"ACHR", GUEST_NPC_REF, 0x0400, &[sub(b"NAME", GUEST_NPC_BASE.to_le_bytes()), sub(b"DATA", [0u8; 24])]);
        let acre = record(b"ACRE", GUEST_CREA_REF, 0x0400, &[sub(b"NAME", GUEST_CREA_BASE.to_le_bytes()), sub(b"DATA", [0u8; 24])]);
        let cell_children = grup(GUEST_CELL.to_le_bytes(), 6, &grup(GUEST_CELL.to_le_bytes(), 8, &[achr, acre].concat()));
        bytes.extend(grup(*b"CELL", 0, &grup(0u32.to_le_bytes(), 2, &grup(0u32.to_le_bytes(), 3, &[cell_rec, cell_children].concat()))));

        let mut script = ScriptState::over_plugins(&[fnv_esm::Plugin::parse(&bytes, "GuestGuardTest.esm".into()).unwrap()]);
        let g = &mut script.rt.as_mut().unwrap().game;
        let sim = SimState { forms: g.world.forms, refs: g.world.placed, world: World::new(g.world.forms, g.world.placed, SimConfig::default()) };

        g.coop_guest = true;
        g.party.remote = false;
        assert!(guest_cannot_talk(Some(g), &sim, GUEST_NPC_REF), "non-party guest on living NPC");
        assert!(!guest_cannot_talk(Some(g), &sim, GUEST_CREA_REF), "creatures are excluded");

        g.party.remote = true;
        assert!(!guest_cannot_talk(Some(g), &sim, GUEST_NPC_REF), "party mode guest can talk");

        g.party.remote = false;
        g.coop_guest = false;
        assert!(!guest_cannot_talk(Some(g), &sim, GUEST_NPC_REF), "host or single-player is excluded");

        g.coop_guest = true;
        g.extra.entry(FormId(GUEST_NPC_REF)).or_default().dead = true;
        assert!(!guest_cannot_talk(Some(g), &sim, GUEST_NPC_REF), "dead NPCs are excluded");
    }

    #[test]
    fn terminal_action_after_auto_unlock_stays_access_when_note_is_later_acquired() {
        let hedr = [1.34f32.to_le_bytes(), 0u32.to_le_bytes(), 0x2000u32.to_le_bytes()].concat();
        let note_id = 0x180u32;
        let term_id = 0x181u32;
        let cell_id = 0x210u32;
        let auto_ref = 0x320u32;
        let sibling_ref = 0x321u32;
        let refused_ref = 0x322u32;

        let mut bytes = record(b"TES4", 0, 1, &[sub(b"HEDR", hedr)]);
        bytes.extend(grup(*b"NOTE", 0, &record(b"NOTE", note_id, 0, &[sub(b"EDID", *b"TermNote\0")])));
        bytes.extend(grup(
            *b"TERM",
            0,
            &record(
                b"TERM",
                term_id,
                0,
                &[
                    sub(b"EDID", *b"TestTerm\0"),
                    sub(b"DNAM", [1u8, 0, 0, 0]),
                    sub(b"PNAM", note_id.to_le_bytes()),
                ],
            ),
        ));
        let cell_rec = record(b"CELL", cell_id, 0, &[sub(b"EDID", *b"TermCell\0"), sub(b"DATA", [1u8])]);
        let make_ref = |id: u32| record(b"REFR", id, 0x0400, &[sub(b"NAME", term_id.to_le_bytes()), sub(b"DATA", [0u8; 24])]);
        let cell_children = grup(
            cell_id.to_le_bytes(),
            6,
            &grup(cell_id.to_le_bytes(), 8, &[make_ref(auto_ref), make_ref(sibling_ref), make_ref(refused_ref)].concat()),
        );
        bytes.extend(grup(*b"CELL", 0, &grup(0u32.to_le_bytes(), 2, &grup(0u32.to_le_bytes(), 3, &[cell_rec, cell_children].concat()))));

        let mut script = ScriptState::over_plugins(&[fnv_esm::Plugin::parse(&bytes, "TermAutoUnlockTest.esm".into()).unwrap()]);
        let rt = script.rt.as_mut().unwrap();
        let mut sim = SimState {
            forms: rt.game.world.forms,
            refs: rt.game.world.placed,
            world: World::new(rt.game.world.forms, rt.game.world.placed, SimConfig::default()),
        };
        rt.game.tweaks.auto_unlock_terminals = true;
        rt.game.tweaks.terminal_password_prompt = true;

        assert_eq!(
            crate::script::with_world(rt, &mut sim, |rt| fnv_game::terminal::opening(&mut rt.game, FormId(refused_ref), FormId(term_id), 0.0)),
            Some(fnv_game::terminal::Opening::Refused(fnv_game::hacking::Refusal::Science { needed: 25.0 }))
        );
        assert_eq!(
            crate::script::with_world(rt, &mut sim, |rt| fnv_game::terminal::opening(&mut rt.game, FormId(auto_ref), FormId(term_id), 25.0)),
            Some(fnv_game::terminal::Opening::Menu)
        );

        rt.game.file_note(FormId(note_id));
        assert_eq!(terminal_action(Some(rt), &mut sim, auto_ref), Action::Access);
        assert_eq!(terminal_action(Some(rt), &mut sim, sibling_ref), Action::UsePassword);
        assert_eq!(terminal_action(Some(rt), &mut sim, refused_ref), Action::UsePassword);
    }
}
